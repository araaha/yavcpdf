//! Keyboard and pointer input.
use std::time::Instant;

use egui::{CursorIcon, Event, MouseWheelUnit, PointerButton, Pos2, Response, Sense};

use crate::app::{App, Bar, BarKind, ChoiceState, Landing, Mode, Selection, TocState, Tool, VisualState, markup_style};
use crate::block::Reach;
use crate::chrome::ListLayout;
use crate::field::{Edit, Field};
use crate::form::{Move, clamp_selected, keep_visible, wheel_step};
use crate::hint::{HintState, Purpose};
use crate::keymap::{Action, Sequence, Stroke};
use crate::menu::{Menu, Outcome};
use crate::panel::Picker;
use crate::repeat;
use crate::search::Search;
use crate::select::Shape;
use crate::store::HighlightStyle;
use crate::textobj::{self, Object, Selected};
use crate::view::Anchor;
use crate::visual::{self, Motion, Pos};

/// How long after a click another one is its double click, and how far from it: egui's own.
const DOUBLE_CLICK_DELAY: f64 = 0.3;
const DOUBLE_CLICK_DISTANCE: f32 = 6.0;

/// The characters a label or a mark can be typed with.
fn typed_char(stroke: &Stroke) -> Option<char> {
    stroke.text().filter(|c| *c != ' ')
}

/// The count after a stroke, if the stroke is a digit of one: 1 to 9 start or extend it, and 0 only extends it, being
/// a key of its own at the start.
fn counted(count: Option<u32>, stroke: &Stroke) -> Option<u32> {
    let digit = stroke.text()?.to_digit(10).filter(|d| *d != 0 || count.is_some())?;
    Some(count.unwrap_or(0).saturating_mul(10).saturating_add(digit))
}

/// The motion of a visual-mode action.
fn visual_motion(action: Action) -> Option<Motion> {
    Some(match action {
        Action::VisualLeft => Motion::Left,
        Action::VisualRight => Motion::Right,
        Action::VisualDown => Motion::Down,
        Action::VisualUp => Motion::Up,
        Action::VisualWord => Motion::WordForward,
        Action::VisualBack => Motion::WordBack,
        Action::VisualEnd => Motion::WordEnd,
        Action::VisualLineStart => Motion::LineStart,
        Action::VisualLineEnd => Motion::LineEnd,
        Action::VisualParagraphEnd => Motion::ParagraphEnd,
        Action::VisualParagraphStart => Motion::ParagraphStart,
        Action::VisualSentenceEnd => Motion::SentenceEnd,
        Action::VisualSentenceStart => Motion::SentenceStart,
        _ => return None,
    })
}

/// The text object of a visual-mode action.
fn visual_object(action: Action) -> Option<Object> {
    Some(match action {
        Action::VisualInsideParagraph => Object::Paragraph,
        Action::VisualInsideSentence => Object::Sentence,
        Action::VisualInsideBrackets => Object::Brackets,
        Action::VisualInsideSquareBrackets => Object::SquareBrackets,
        Action::VisualInsideQuotes => Object::Quotes,
        Action::VisualAroundBrackets => Object::AroundBrackets,
        Action::VisualAroundSquareBrackets => Object::AroundSquareBrackets,
        Action::VisualAroundQuotes => Object::AroundQuotes,
        _ => return None,
    })
}

/// The actions that mean something in visual mode.
const VISUAL_ACTIONS: [Action; 33] = [
    Action::VisualLeft,
    Action::VisualRight,
    Action::VisualDown,
    Action::VisualUp,
    Action::VisualWord,
    Action::VisualBack,
    Action::VisualEnd,
    Action::VisualLineStart,
    Action::VisualLineEnd,
    Action::VisualSwap,
    Action::VisualHighlight,
    Action::VisualUnderline,
    Action::VisualStrike,
    Action::VisualComment,
    Action::VisualHint,
    Action::VisualYankImage,
    Action::VisualSaveImage,
    Action::Yank,
    Action::Visual,
    Action::VisualLine,
    // Last, so that a key the user bound to an older action keeps doing that.
    Action::VisualInsideParagraph,
    Action::VisualParagraphEnd,
    Action::VisualParagraphStart,
    Action::VisualInsideSentence,
    Action::VisualSentenceEnd,
    Action::VisualSentenceStart,
    Action::VisualInsideBrackets,
    Action::VisualInsideSquareBrackets,
    Action::VisualInsideQuotes,
    Action::VisualAroundBrackets,
    Action::VisualAroundSquareBrackets,
    Action::VisualAroundQuotes,
    Action::Repeat,
];

/// The keys that move the active corner of a block, the way on screen (x right, y down) and how far.
const BLOCK_MOVES: [(Action, [f32; 2], Reach); 11] = [
    (Action::BlockLeft, [-1.0, 0.0], Reach::Step),
    (Action::BlockRight, [1.0, 0.0], Reach::Step),
    (Action::BlockUp, [0.0, -1.0], Reach::Step),
    (Action::BlockDown, [0.0, 1.0], Reach::Step),
    (Action::BlockJumpRight, [1.0, 0.0], Reach::Jump),
    (Action::BlockJumpLeft, [-1.0, 0.0], Reach::Jump),
    (Action::BlockJumpDown, [0.0, 1.0], Reach::Jump),
    (Action::BlockJumpUp, [0.0, -1.0], Reach::Jump),
    (Action::BlockHalfRight, [1.0, 0.0], Reach::Half),
    (Action::BlockEdgeLeft, [-1.0, 0.0], Reach::Edge),
    (Action::BlockEdgeRight, [1.0, 0.0], Reach::Edge),
];

/// How the menu's highlight moves for a key: Up and Ctrl-p back, Down and Ctrl-n forward.
fn menu_move(stroke: &Stroke) -> Option<isize> {
    if stroke.is("down") || stroke.is_ctrl("n") {
        Some(1)
    } else if stroke.is("up") || stroke.is_ctrl("p") {
        Some(-1)
    } else {
        None
    }
}

/// Half a page in the menu: Ctrl-d and PageDown (`true`) go down, Ctrl-u and PageUp up.
fn menu_page(stroke: &Stroke) -> Option<bool> {
    if stroke.is_ctrl("d") || stroke.is("pagedown") {
        Some(true)
    } else if stroke.is_ctrl("u") || stroke.is("pageup") {
        Some(false)
    } else {
        None
    }
}

/// Whether a half-page key goes to the menu before the edit bindings: only in the `:` bar, while
/// the menu is shown, where Ctrl-u and Ctrl-d win over `edit_erase_to_start`.
fn menu_page_wins(kind: BarKind, menu_shown: bool, stroke: &Stroke) -> bool {
    kind == BarKind::Command && menu_shown && menu_page(stroke).is_some()
}

/// Whether an edit works in this bar: the history keys only in the `/` and `?` bars, so that in the
/// `:` bar Ctrl-n and Ctrl-p keep moving the menu.
fn edit_applies(kind: BarKind, edit: Edit) -> bool {
    !matches!(edit, Edit::HistoryPrev | Edit::HistoryNext) || matches!(kind, BarKind::Search { .. })
}

/// The stroke behind a clipboard event: the window system's layer turns control-c and control-x
/// into these, and no key event comes with them.
fn clipboard_stroke(event: &Event) -> Option<Stroke> {
    let key = match event {
        Event::Copy => "c",
        Event::Cut => "x",
        _ => return None,
    };
    Some(Stroke { ctrl: true, ..Stroke::plain(key) })
}

/// What a key does to the choice panel as a whole.
enum ChoiceKey {
    Stay,
    Close,
    Choose,
}

impl App {
    pub fn keys(&mut self, ctx: &egui::Context, events: &[Event]) {
        // A chord, and shift-space, also arrive as text: only the key event counts.
        let mut skip_text = false;
        // The key that the text after it comes from.
        let mut pressed_key = None;
        for event in events {
            match event {
                Event::Key { key, pressed: true, repeat, modifiers, .. } => {
                    // The corner of a block glides for this key already.
                    if *repeat && self.block_glide.holds(*key) {
                        skip_text = true;
                        continue;
                    }
                    pressed_key = Some(*key);
                    let stroke = Stroke::from_key(*key, *modifiers);
                    // Holding the key must not flip the presentation back and forth.
                    if *repeat && stroke.as_ref().is_some_and(|s| self.keymap.is(s, Action::TogglePresentation)) {
                        continue;
                    }
                    skip_text = modifiers.alt || stroke.as_ref().is_some_and(|s| s.key == "space");
                    if let Some(stroke) = stroke {
                        self.key_stroke(ctx, stroke, pressed_key);
                    }
                }
                Event::Key { key, pressed: false, .. } => self.block_glide.release(*key),
                // The release of a key still down goes to another window.
                Event::WindowFocused(false) => self.block_glide.clear(),
                Event::Text(text) if !skip_text => {
                    for c in text.chars() {
                        self.key_stroke(ctx, Stroke::from_char(c), pressed_key);
                    }
                }
                Event::Paste(text) => self.paste(text),
                other => {
                    if let Some(stroke) = clipboard_stroke(other) {
                        self.on_stroke(ctx, stroke);
                    }
                }
            }
        }
    }

    /// A stroke from `key`: the glide while the key stays down, if it moves the corner of a block, and what else it does.
    fn key_stroke(&mut self, ctx: &egui::Context, stroke: Stroke, key: Option<egui::Key>) {
        let glides = matches!(self.mode, Mode::Block(_)) && self.config.hints.block_speed > 0.0;
        if glides
            && self.slows_block(&stroke)
            && let Some(key) = key
        {
            self.block_glide.press_slow(key);
        }
        let dir = glides.then(|| self.block_move(&stroke)).flatten().filter(|(_, reach)| *reach == Reach::Step).map(|(dir, _)| dir);
        // With a count the press is that many steps and no more; the keyboard's repeat, which has no count, starts the glide.
        let counted = matches!(&self.mode, Mode::Block(block) if block.count.is_some());
        if let (Some(dir), Some(key), false) = (dir, key, counted) {
            self.block_glide.press(key, dir, Instant::now());
        }
        self.on_stroke(ctx, stroke);
    }

    /// Whether `stroke` is the slow key of a block. Any other block action bound to the same key wins, so that a binding made
    /// before there was a slow key keeps working.
    fn slows_block(&self, stroke: &Stroke) -> bool {
        let others = [Action::BlockYank, Action::BlockYankImage, Action::BlockSaveImage, Action::BlockPortal, Action::BlockSwap];
        self.keymap.is(stroke, Action::BlockSlow)
            && self.block_move(stroke).is_none()
            && !others.into_iter().any(|action| self.keymap.is(stroke, action))
    }

    /// The way and how far `stroke` moves the active corner of a block, if it is a key for that.
    fn block_move(&self, stroke: &Stroke) -> Option<([f32; 2], Reach)> {
        BLOCK_MOVES.into_iter().find(|(action, _, _)| self.keymap.is(stroke, *action)).map(|(_, dir, reach)| (dir, reach))
    }

    fn on_stroke(&mut self, ctx: &egui::Context, stroke: Stroke) {
        if self.presentation.is_some() {
            return self.presentation_key(ctx, &stroke);
        }
        self.return_to = None;
        match &self.mode {
            Mode::Normal => self.normal_key(ctx, stroke),
            Mode::Bar(_) => self.bar_key(ctx, &stroke),
            Mode::Hint(_) => self.hint_key(ctx, &stroke),
            Mode::Place(_) => self.place_key(&stroke),
            Mode::Visual(_) => self.visual_key(ctx, &stroke),
            Mode::Block(_) => self.block_key(ctx, &stroke),
            Mode::Edit(_) => self.edit_key(&stroke),
            Mode::Toc(_) => self.toc_key(&stroke),
            Mode::Bookmarks(_) => self.picker_key(Picker::Bookmarks, &stroke),
            Mode::Annotations(_) => self.picker_key(Picker::Annotations, &stroke),
            Mode::Recent(_) => self.recent_key(ctx, &stroke),
            Mode::Info(_) => self.info_key(ctx, &stroke),
            Mode::Choice(_) => self.choice_key(&stroke),
            Mode::Sign(_) => self.sign_key(&stroke),
            Mode::Password(_) => self.password_key(ctx, &stroke),
            Mode::AwaitMark(op) => {
                let op = *op;
                self.mode = Mode::Normal;
                if let Some(c) = typed_char(&stroke) {
                    self.mark_key(op, c);
                }
            }
        }
    }

    fn normal_key(&mut self, ctx: &egui::Context, stroke: Stroke) {
        if self.keymap.cancels(&stroke) {
            self.escape();
            return;
        }
        // With a tool in hand, digits pick its colour.
        if self.tool.is_some() {
            let colors = self.config.hotbar.colors.len() as u32;
            if let Some(digit) = stroke.text().and_then(|c| c.to_digit(10)).filter(|d| (1..=colors).contains(d)) {
                self.color = digit as usize - 1;
                return;
            }
        }
        if let Some((bound, count)) = self.pending.feed(&self.keymap, stroke) {
            self.run_bound(ctx, bound, count);
        }
    }

    /// Cancel takes back one thing at a time, most recent first.
    pub fn escape(&mut self) {
        if !self.pending.display().is_empty() {
            self.pending.clear();
        } else if self.overview.take().is_some() || self.shown_note.take().is_some() || self.shown_own_note.take().is_some() {
            // That is all it takes back.
        } else if self.smart.take().is_some() {
            self.say("jump cancelled");
        } else if std::mem::take(&mut self.toc_waiting) {
            // The contents are still read, for `{chapter}`, but don't open.
        } else if self.pending_portal.take().is_some() {
            self.say("portal cancelled");
        } else if self.stroke.is_some() || self.selection.is_some() {
            self.stroke = None;
            self.selection = None;
        } else if self.tool.is_some() {
            self.set_tool(None);
        } else {
            self.search = None;
        }
    }

    // The bar.

    /// Every printable key types into the password, `u` included; Enter tries it and Ctrl+Z clears it.
    fn password_key(&mut self, ctx: &egui::Context, stroke: &Stroke) {
        let Mode::Password(state) = &mut self.mode else { return };
        if self.keymap.cancels(stroke) {
            self.password_cancel(ctx);
        } else if stroke.is("cr") {
            self.password_submit(ctx);
        } else if let Some(edit) = self.keymap.edit(stroke) {
            if edit == Edit::Undo {
                state.field.clear();
            } else {
                state.field.apply(edit);
            }
        } else if let Some(c) = stroke.text() {
            state.field.insert(c.encode_utf8(&mut [0; 4]));
        }
    }

    fn paste(&mut self, text: &str) {
        if let Mode::Password(state) = &mut self.mode {
            state.field.insert(text.lines().next().unwrap_or(""));
            return;
        }
        let Mode::Bar(bar) = &mut self.mode else { return };
        bar.field.insert(text.lines().next().unwrap_or(""));
        let kind = bar.kind;
        self.bar_changed(kind);
        self.refresh_menu();
    }

    /// Restarts a search as its text changes, from where the bar opened.
    fn bar_changed(&mut self, kind: BarKind) {
        let BarKind::Search { forward } = kind else { return };
        let Mode::Bar(bar) = &self.mode else { return };
        let (text, origin) = (bar.field.text.clone(), bar.origin);
        // The view stays until the search settles, so that it does not jump back and forth as the text changes.
        let previous = self.search.take();
        if text.is_empty() {
            self.view.go_to(&self.doc.layout, origin);
            return;
        }
        let (pages, left) = (self.doc.layout.len(), self.view.anchor(&self.doc.layout));
        let search = Search::new(text, forward, self.config.view.smartcase, pages, (origin.page, origin.y));
        let layout = &self.doc.layout;
        let shown = crate::search::shown_top_left(layout);
        let search = search.following(previous.as_ref(), (layout.rotation != 0).then_some(&shown as _), Instant::now());
        self.search = Some(search.replacing(origin, left, previous));
    }

    fn bar_cancel(&mut self, bar: Bar) {
        if matches!(bar.kind, BarKind::Search { .. }) {
            self.view.go_to(&self.doc.layout, bar.origin);
            self.search = bar.previous.map(Search::renewed);
        }
        self.comment_on = None;
        self.mode = Mode::Normal;
    }

    fn bar_submit(&mut self, ctx: &egui::Context, bar: Bar) {
        self.mode = Mode::Normal;
        match bar.kind {
            BarKind::Command => self.command(ctx, &bar.field.text),
            BarKind::Entry(entry) => self.entry_done(entry, &bar.field.text),
            BarKind::Form => self.form_entry_done(&bar.field.text),
            BarKind::Search { forward } => {
                self.history = crate::store::remember_search(&bar.field.text);
                // An empty search repeats the last one, as in vim.
                if bar.field.is_empty()
                    && let Some(mut previous) = bar.previous
                {
                    previous.forward = forward;
                    self.search = Some(previous.renewed());
                    self.run(ctx, crate::keymap::Action::SearchNext, None);
                    return;
                }
                let here = self.view.anchor(&self.doc.layout);
                self.view.go_to(&self.doc.layout, bar.origin);
                self.record_jump();
                self.view.go_to(&self.doc.layout, here);
                self.mark_dirty();
            }
        }
    }

    fn bar_key(&mut self, ctx: &egui::Context, stroke: &Stroke) {
        let rows = self.menu_rows();
        let Mode::Bar(bar) = &mut self.mode else { return };
        let kind = bar.kind;
        let tab = stroke.key == "tab" && !stroke.ctrl && !stroke.alt;
        if self.keymap.cancels(stroke) {
            let bar = bar.clone();
            self.bar_cancel(bar);
        } else if stroke.is("cr") {
            self.bar_enter(ctx);
            return;
        } else if menu_page_wins(kind, bar.menu.as_ref().is_some_and(|m| m.is_shown()), stroke)
            && let Some(menu) = bar.menu.as_mut()
            && let Some(down) = menu_page(stroke)
        {
            // Fixed keys, like Up and Down; they win over the edit bindings here.
            if let Some(text) = menu.move_page(down, rows) {
                bar.field.replace_before_cursor(&text);
            }
        } else if let Some(edit) = self.keymap.edit(stroke).filter(|e| edit_applies(kind, *e)) {
            if matches!(edit, Edit::HistoryPrev | Edit::HistoryNext) {
                let found = if edit == Edit::HistoryPrev { self.history.prev(&bar.field.text) } else { self.history.next() };
                if let Some(text) = found {
                    bar.field = Field::new(text);
                    self.bar_changed(kind);
                }
            } else if edit == Edit::Backspace && bar.field.is_empty() {
                let bar = bar.clone();
                self.bar_cancel(bar);
            } else if bar.field.apply(edit) {
                self.history.stop();
                self.bar_changed(kind);
            }
        } else if let Some(menu) = bar.menu.as_mut().filter(|_| kind == BarKind::Command)
            && let Some(delta) = menu_move(stroke)
        {
            // These keys are fixed, not under `[keys]`.
            // The field shows the choice, as with Tab.
            if let Some(text) = menu.move_by(delta, rows) {
                bar.field.replace_before_cursor(&text);
            }
        } else if tab && kind == BarKind::Command {
            // The field shows the choice; the menu keeps the entries of what was typed.
            if let Some(text) = bar.menu.as_mut().and_then(|menu| menu.tab(stroke.shift, rows)) {
                bar.field.replace_before_cursor(&text);
            }
        } else if let Some(c) = stroke.text() {
            bar.field.insert(c.encode_utf8(&mut [0; 4]));
            self.history.stop();
            self.bar_changed(kind);
        }
        self.refresh_menu();
    }

    /// Enter in a bar. In the `:` bar it does what the menu's highlighted entry says.
    pub fn bar_enter(&mut self, ctx: &egui::Context) {
        let Mode::Bar(bar) = &mut self.mode else { return };
        let outcome = match (&bar.menu, bar.kind) {
            (Some(menu), BarKind::Command) => menu.enter(),
            _ => Outcome::Typed,
        };
        match outcome {
            Outcome::Typed => {
                let bar = bar.clone();
                self.bar_submit(ctx, bar);
            }
            Outcome::Fill(text) => {
                bar.field.replace_before_cursor(&text);
                // The text may be what Tab left in the field, which the menu would keep.
                self.make_menu(true);
            }
            Outcome::Run(action) => {
                self.mode = Mode::Normal;
                self.run(ctx, action, None);
            }
            Outcome::Command(line) => {
                self.mode = Mode::Normal;
                self.command(ctx, &line);
            }
        }
    }

    /// Makes the `:` bar's menu again when its text has changed since.
    pub fn refresh_menu(&mut self) {
        self.make_menu(false);
    }

    /// The menu is made from the text before the cursor, which is what Tab completes. The directory
    /// the last one read is passed on, so typing in a folder does not read it again.
    fn make_menu(&mut self, always: bool) {
        let Mode::Bar(bar) = &mut self.mode else { return };
        if bar.kind != BarKind::Command {
            return;
        }
        let (before, tail) = (bar.field.before_cursor(), !bar.field.at_end());
        if !always && let Some(menu) = bar.menu.as_mut().filter(|m| m.is_for(before)) {
            menu.set_tail(tail);
            return;
        }
        let cache = bar.menu.as_mut().map(|m| m.take_cache()).unwrap_or_default();
        let themes: Vec<String> = self.config.themes.keys().cloned().collect();
        let mut menu = Menu::with_cache(before, &self.config.keys, &themes, &crate::config::home(), cache);
        menu.set_tail(tail);
        bar.menu = Some(Box::new(menu));
    }

    // The signature pad.

    fn sign_key(&mut self, stroke: &Stroke) {
        let Mode::Sign(pad) = &mut self.mode else { return };
        if self.keymap.cancels(stroke) {
            self.mode = Mode::Normal;
        } else if stroke.is("cr") {
            let pad = pad.clone();
            self.sign_done(&pad);
        } else if self.keymap.is(stroke, Action::Undo) {
            pad.undo_stroke();
        }
    }

    // Placing an item with the keys.

    fn place_key(&mut self, stroke: &Stroke) {
        if self.keymap.cancels(stroke) {
            self.mode = Mode::Normal;
        } else if stroke.is("cr") {
            self.finish_placing();
        } else if let Some(dir) = self.place_direction(stroke) {
            self.move_preview(dir);
        } else if self.keymap.is(stroke, Action::ToolWidthDown) {
            self.resize_fill(false);
        } else if self.keymap.is(stroke, Action::ToolWidthUp) {
            self.resize_fill(true);
        }
    }

    /// The way the preview moves for a key, as (x, y) in page points, y growing downwards.
    fn place_direction(&self, stroke: &Stroke) -> Option<[f32; 2]> {
        [(Action::PlaceLeft, [-1.0, 0.0]), (Action::PlaceRight, [1.0, 0.0]), (Action::PlaceUp, [0.0, -1.0]), (Action::PlaceDown, [0.0, 1.0])]
            .into_iter()
            .find(|(action, _)| self.keymap.is(stroke, *action))
            .map(|(_, dir)| dir)
    }

    // Visual mode.

    /// Forgets the selection, and visual mode with it, which would point at glyphs that are not there.
    pub fn clear_selection(&mut self) {
        self.selection = None;
        self.copied.set(None);
        if matches!(self.mode, Mode::Visual(_) | Mode::Block(_)) || matches!(&self.mode, Mode::Hint(h) if h.purpose == Purpose::Block) {
            self.mode = Mode::Normal;
        }
    }

    /// `visual` and `visual_line`: from the selection there is, else from a word or a line picked with hints.
    pub fn start_visual(&mut self, linewise: bool) {
        if let Some(selection) = self.selection {
            let (anchor, caret) = selection.ends();
            self.enter_visual(anchor, caret, if linewise { Shape::Lines } else { Shape::Stream });
            self.update_selection();
        } else {
            let purpose = if linewise { Purpose::VisualLine } else { Purpose::Visual };
            self.mode = Mode::Hint(HintState::new(purpose));
        }
    }

    pub fn enter_visual(&mut self, anchor: Pos, caret: Pos, shape: Shape) {
        self.mode = Mode::Visual(VisualState { anchor, caret, shape, goal_x: None, count: None, pending: Vec::new(), made: None, grown: None });
        self.sync_visual();
    }

    fn leave_visual(&mut self) {
        self.mode = Mode::Normal;
        self.selection = None;
    }

    /// Makes the selection what the caret and the anchor span.
    pub fn update_selection(&mut self) {
        let Mode::Visual(state) = &self.mode else { return };
        self.selection = Some(Selection::new(state.anchor, state.caret, state.shape));
    }

    /// Updates the selection and scrolls to the caret, which has moved.
    pub fn sync_visual(&mut self) {
        self.update_selection();
        let Mode::Visual(state) = &self.mode else { return };
        let (page, glyph) = state.caret;
        let rect = self.doc.text.get(page).and_then(Option::as_ref).and_then(|t| t.glyph(glyph)).map(|g| g.rect);
        if let Some(rect) = rect.filter(|_| page < self.doc.layout.len()) {
            self.view.reveal(&self.doc.layout, page, rect, self.config.view.follow_centred);
        }
    }

    fn visual_key(&mut self, ctx: &egui::Context, stroke: &Stroke) {
        let Mode::Visual(state) = &mut self.mode else { return };
        if self.keymap.cancels(stroke) {
            self.leave_visual();
        } else if !state.pending.is_empty() {
            self.visual_sequence(ctx, stroke);
        } else if let Some(count) = counted(state.count, stroke) {
            state.count = Some(count);
        } else {
            match VISUAL_ACTIONS.into_iter().find(|a| self.keymap.is(stroke, *a)) {
                Some(action) => {
                    let count = state.count.take();
                    self.visual_act(ctx, action, count);
                }
                None => self.visual_sequence(ctx, stroke),
            }
        }
    }

    /// A key of a sequence: a text object, or a web search, which runs on the selection, which stays. The count typed before the
    /// sequence is kept until it ends.
    fn visual_sequence(&mut self, ctx: &egui::Context, stroke: &Stroke) {
        let Mode::Visual(state) = &mut self.mode else { return };
        state.pending.push(stroke.clone());
        let objects = VISUAL_ACTIONS.into_iter().filter(|a| visual_object(*a).is_some());
        let (mut object, mut waits) = (None, false);
        for action in objects {
            match self.keymap.sequence(&state.pending, action) {
                Sequence::Exact => object = Some(action),
                Sequence::Prefix => waits = true,
                Sequence::Unbound => {}
            }
        }
        let (found, site) = self.keymap.web_sequence(&state.pending);
        let site = site.map(str::to_owned);
        if object.is_none() && (waits || found == Sequence::Prefix) {
            return;
        }
        let typed = crate::keymap::notation_of(&state.pending);
        state.pending.clear();
        let count = state.count.take();
        match (object, site) {
            (Some(action), _) => self.visual_act(ctx, action, count),
            (None, Some(site)) => self.web_search(&site),
            (None, None) => self.say(format!("{typed} is not a visual-mode key")),
        }
    }

    fn visual_select(&mut self, object: Object, count: Option<u32>) {
        let Mode::Visual(state) = &mut self.mode else { return };
        state.goal_x = None;
        let at = Selected { anchor: state.anchor, caret: state.caret, shape: state.shape };
        match textobj::select(&self.doc.text, self.layouts.get_mut(), at, object, count, state.made) {
            Ok(Some(to)) => {
                (state.anchor, state.caret, state.shape) = (to.anchor, to.caret, to.shape);
                state.made = Some((object, to));
                state.grown = Some(repeat::grown(state.grown, at, object, count, to));
                self.sync_visual();
            }
            Ok(None) => {}
            Err(why) => self.say(why),
        }
    }

    fn visual_act(&mut self, ctx: &egui::Context, action: Action, count: Option<u32>) {
        if let Some(object) = visual_object(action) {
            return self.visual_select(object, count);
        }
        let Mode::Visual(state) = &mut self.mode else { return };
        match action {
            Action::Yank | Action::Repeat => self.run(ctx, action, None),
            Action::VisualYankImage => self.yank_image(ctx),
            Action::VisualSaveImage => self.save_image(),
            Action::VisualHighlight => self.mark_and_keep(HighlightStyle::Highlight),
            Action::VisualUnderline => self.mark_and_keep(HighlightStyle::Underline),
            Action::VisualStrike => self.mark_and_keep(HighlightStyle::StrikeOut),
            Action::VisualComment => self.comment_selection(),
            Action::Visual if state.shape == Shape::Stream => self.leave_visual(),
            Action::VisualLine if state.shape == Shape::Lines => self.leave_visual(),
            Action::Visual | Action::VisualLine => {
                state.shape = if action == Action::Visual { Shape::Stream } else { Shape::Lines };
                state.grown = None;
                self.update_selection();
            }
            Action::VisualHint => {
                let mut hints = HintState::new(Purpose::VisualCaret);
                hints.resume = Some(state.clone());
                self.mode = Mode::Hint(hints);
            }
            Action::VisualSwap => {
                (state.anchor, state.caret) = (state.caret, state.anchor);
                state.goal_x = None;
                state.grown = None;
                self.sync_visual();
            }
            _ => {
                let Some(motion) = visual_motion(action) else { return };
                state.grown = None;
                let caret = (state.caret, state.goal_x);
                (state.caret, state.goal_x) = visual::step_n(&self.doc.text, self.layouts.get_mut(), caret.0, motion, caret.1, count.unwrap_or(1));
                self.sync_visual();
            }
        }
    }

    // A block of a page.

    fn block_key(&mut self, ctx: &egui::Context, stroke: &Stroke) {
        let slows = self.slows_block(stroke);
        let Mode::Block(block) = &mut self.mode else { return };
        if self.keymap.cancels(stroke) {
            self.mode = Mode::Normal;
            return;
        }
        if let Some(count) = counted(block.count, stroke) {
            block.count = Some(count);
            return;
        }
        // It only changes how the others glide, so a count typed before it stays.
        if slows {
            if self.config.hints.block_speed <= 0.0 {
                self.say("set hints.block_speed to glide, and slow it with this key");
            }
            return;
        }
        let count = block.count.take();
        if self.keymap.is(stroke, Action::BlockYank) {
            self.yank_block(ctx);
        } else if self.keymap.is(stroke, Action::BlockYankImage) {
            self.yank_image(ctx);
        } else if self.keymap.is(stroke, Action::BlockSaveImage) {
            self.save_image();
        } else if self.keymap.is(stroke, Action::BlockPortal) {
            self.portal_from_block();
        } else if self.keymap.is(stroke, Action::BlockSwap) {
            block.swap();
            self.reveal_block_corner();
        } else if let Some((dir, reach)) = self.block_move(stroke) {
            // A key that glides takes no whole step as well.
            if reach != Reach::Step || count.is_some() || !self.block_glide.goes(dir) {
                self.nudge_block(dir, reach, count);
            }
        } else if [Action::VisualHighlight, Action::VisualUnderline, Action::VisualStrike, Action::VisualComment]
            .into_iter()
            .any(|a| self.keymap.is(stroke, a))
        {
            self.say("a block has no highlight");
        }
    }

    // Hints.

    fn hint_key(&mut self, ctx: &egui::Context, stroke: &Stroke) {
        let Mode::Hint(state) = &mut self.mode else { return };
        if self.keymap.cancels(stroke) {
            self.mode = state.resume.take().map_or(Mode::Normal, Mode::Visual);
            self.update_selection();
        } else if stroke.is("bs") {
            state.typed.pop();
        } else if stroke.is("cr") {
            // Enter after the first word selects just that word.
            // Enter also takes a link's number that starts a longer one: 1 when there is a 12.
            if let Some(start) = state.start {
                self.finish_selection(start);
            } else if let Some(target) = state.chosen().cloned() {
                self.hint_chosen(ctx, &target);
            }
        } else if let Some(c) = typed_char(stroke) {
            state.typed.push(c);
            if !state.matches() {
                state.typed.pop();
            } else if let Some(target) = state.settled().cloned() {
                self.hint_chosen(ctx, &target);
            }
        }
    }

    // The table of contents.

    /// The entries the filter lets through, as indices.
    pub fn toc_rows(&self, state: &TocState) -> Vec<usize> {
        let filter = state.filter.text.to_lowercase();
        let shown = |(_, e): &(usize, &crate::doc::TocEntry)| e.title.to_lowercase().contains(&filter);
        self.doc.toc.iter().enumerate().filter(shown).map(|(i, _)| i).collect()
    }

    fn toc_go(&mut self, entry: usize) {
        self.mode = Mode::Normal;
        if let Some(e) = self.doc.toc.get(entry) {
            let anchor = Anchor { page: e.page, y: self.doc.layout.shown_spot_y(e.page, e.x, e.point.then_some(e.y), e.rect), x: self.view.x };
            if e.point { self.jump_to_point(anchor) } else { self.jump_to(anchor) }
        }
    }

    fn toc_key(&mut self, stroke: &Stroke) {
        let Mode::Toc(state) = &self.mode else { return };
        let mut state = state.clone();
        let rows = self.toc_rows(&state);
        let at = rows.iter().position(|r| *r >= state.selected).unwrap_or(0);
        let last = rows.len().saturating_sub(1);
        let mut moved = None;
        if self.keymap.cancels(stroke) {
            if state.filtering {
                state.filtering = false;
                state.filter = Field::default();
            } else {
                self.mode = Mode::Normal;
                return;
            }
        } else if stroke.is("cr") {
            if let Some(row) = rows.get(at) {
                self.toc_go(*row);
            }
            return;
        } else if stroke.is_ctrl("n") || stroke.is("down") {
            moved = Some((at + 1).min(last));
        } else if stroke.is_ctrl("p") || stroke.is("up") {
            moved = Some(at.saturating_sub(1));
        } else if stroke.is_ctrl("d") {
            moved = Some((at + 10).min(last));
        } else if stroke.is_ctrl("u") {
            moved = Some(at.saturating_sub(10));
        } else if state.filtering {
            if let Some(edit) = self.keymap.edit(stroke) {
                state.filter.apply(edit);
            } else if let Some(c) = stroke.text() {
                state.filter.insert(c.encode_utf8(&mut [0; 4]));
            }
        } else {
            match stroke.text() {
                Some('j') => moved = Some((at + 1).min(last)),
                Some('k') => moved = Some(at.saturating_sub(1)),
                Some('g') => moved = Some(0),
                Some('G') => moved = Some(last),
                Some('/') => state.filtering = true,
                Some('l') => {
                    if let Some(row) = rows.get(at) {
                        self.toc_go(*row);
                    }
                    return;
                }
                Some('q') => {
                    self.mode = Mode::Normal;
                    return;
                }
                None if stroke.is("tab") => {
                    self.mode = Mode::Normal;
                    return;
                }
                _ => {}
            }
        }
        if let Some(row) = moved.and_then(|m| rows.get(m)) {
            state.selected = *row;
        }
        self.mode = Mode::Toc(state);
    }

    // The choice panel of a combo or list box.

    /// How a stroke moves the highlight, in the panel and the contents alike.
    fn choice_move(stroke: &Stroke) -> Option<Move> {
        if stroke.is_ctrl("n") || stroke.is("down") {
            Some(Move::Next)
        } else if stroke.is_ctrl("p") || stroke.is("up") {
            Some(Move::Previous)
        } else if stroke.is_ctrl("d") {
            Some(Move::PageDown)
        } else if stroke.is_ctrl("u") {
            Some(Move::PageUp)
        } else {
            None
        }
    }

    /// What the plain keys do while the panel is not being filtered.
    fn choice_plain(state: &mut ChoiceState, stroke: &Stroke) -> ChoiceKey {
        match stroke.text() {
            Some('j') => state.go(Move::Next),
            Some('k') => state.go(Move::Previous),
            Some('g') => state.go(Move::First),
            Some('G') => state.go(Move::Last),
            Some('/') => state.filtering = true,
            Some(' ') => {
                if let Some(row) = state.highlighted() {
                    state.toggle(row);
                }
            }
            Some('l') if !state.nothing_to_choose() => return ChoiceKey::Choose,
            Some('q') => return ChoiceKey::Close,
            None if stroke.is("tab") => return ChoiceKey::Close,
            _ => {}
        }
        ChoiceKey::Stay
    }

    /// What a stroke does to the filter while it is being typed.
    fn choice_filter(&self, state: &mut ChoiceState, stroke: &Stroke) {
        if let Some(edit) = self.keymap.edit(stroke) {
            state.refilter(|s| {
                s.filter.apply(edit);
            });
        } else if let Some(c) = stroke.text() {
            state.refilter(|s| s.filter.insert(c.encode_utf8(&mut [0; 4])));
        }
    }

    fn choice_key(&mut self, stroke: &Stroke) {
        let Mode::Choice(state) = &self.mode else { return };
        let mut state = state.clone();
        let mut key = ChoiceKey::Stay;
        if self.keymap.cancels(stroke) {
            if state.filtering {
                state.refilter(|s| {
                    s.filtering = false;
                    s.filter = Field::default();
                });
            } else {
                key = ChoiceKey::Close;
            }
        } else if stroke.is("cr") {
            if !state.nothing_to_choose() {
                key = ChoiceKey::Choose;
            }
        } else if let Some(by) = Self::choice_move(stroke) {
            state.go(by);
        } else if state.filtering {
            self.choice_filter(&mut state, stroke);
        } else {
            key = Self::choice_plain(&mut state, stroke);
        }
        match key {
            ChoiceKey::Stay => {
                self.keep_choice_visible(&mut state);
                self.mode = Mode::Choice(state);
            }
            ChoiceKey::Close => self.mode = Mode::Normal,
            ChoiceKey::Choose => {
                let value = state.commit(state.highlighted());
                self.mode = Mode::Choice(state);
                self.choice_done(value);
            }
        }
    }

    /// The panel's layout for `state`, as drawn.
    fn choice_layout(&self, state: &ChoiceState) -> ListLayout {
        self.list_layout(true, state.filtering || !state.filter.is_empty(), state.rows().len(), state.selected, Some(state.first))
    }

    /// Scrolls the panel, if need be, to show the highlight.
    fn keep_choice_visible(&self, state: &mut ChoiceState) {
        let fits = self.choice_layout(state).fits;
        state.first = keep_visible(state.first, state.selected, fits, state.rows().len());
    }

    /// The wheel over the open panel scrolls its list; elsewhere it does nothing.
    fn wheel_choice(&mut self, pixels_y: f32, at: Option<Pos2>) {
        let Mode::Choice(state) = &self.mode else { return };
        let layout = self.choice_layout(state);
        if !at.is_some_and(|p| layout.rect.contains(p)) {
            return;
        }
        let len = state.rows().len();
        if let Mode::Choice(state) = &mut self.mode {
            let before = layout.first;
            (state.first, state.wheel_rest) = wheel_step(before, state.wheel_rest, pixels_y, layout.row_height, layout.fits, len);
            if state.first != before {
                state.selected = clamp_selected(state.selected, state.first, layout.fits, len);
            }
        }
    }

    /// A click on a row chooses it, or toggles it in a multi-select list; one outside the panel
    /// cancels. The page underneath gets no clicks while the panel is open.
    fn pointer_choice(&mut self, ctx: &egui::Context, response: &Response) {
        ctx.set_cursor_icon(CursorIcon::Default);
        let Some(at) = response.interact_pointer_pos().filter(|_| response.clicked()) else { return };
        let Mode::Choice(state) = &self.mode else { return };
        let mut state = state.clone();
        let len = state.rows().len();
        let layout = self.choice_layout(&state);
        let closed = Some((ctx.input(|i| i.time), at));
        let guarded = self
            .choice_opened
            .is_some_and(|(time, from)| ctx.input(|i| i.time) - time <= DOUBLE_CLICK_DELAY && at.distance(from) <= DOUBLE_CLICK_DISTANCE);
        if guarded {
            return;
        }
        self.choice_opened = None;
        if !layout.rect.contains(at) {
            self.mode = Mode::Normal;
            self.choice_closed = closed;
            return;
        }
        let hit = (layout.first..len).take(layout.fits).find(|&i| Self::list_row_rect(&layout, i).contains(at));
        let Some(i) = hit else { return };
        let value = state.click(i);
        let multi = state.multi;
        self.mode = Mode::Choice(state);
        if !multi {
            self.choice_done(value);
            self.choice_closed = closed;
        }
    }

    /// Whether this click is the second of a double click whose first closed the panel: it
    /// must not land on the form widget that was under the panel.
    fn swallowed_after_choice(&mut self, ctx: &egui::Context, response: &Response) -> bool {
        let Some((time, at)) = self.choice_closed else { return false };
        let Some(now) = response.interact_pointer_pos().filter(|_| response.clicked()) else {
            if ctx.input(|i| i.time) - time > DOUBLE_CLICK_DELAY {
                self.choice_closed = None;
            }
            return false;
        };
        self.choice_closed = None;
        ctx.input(|i| i.time) - time <= DOUBLE_CLICK_DELAY && now.distance(at) <= DOUBLE_CLICK_DISTANCE
    }

    // The pointer.

    pub fn wheel(&mut self, ctx: &egui::Context, events: &[Event]) {
        for event in events {
            let Event::MouseWheel { unit, delta, modifiers, .. } = event else { continue };
            if self.presentation.is_some() {
                self.presentation_wheel(ctx, *unit, delta.y);
                continue;
            }
            self.return_to = None;
            let pixels = match unit {
                MouseWheelUnit::Point => *delta,
                MouseWheelUnit::Line => *delta * self.config.view.scroll_step,
                MouseWheelUnit::Page => *delta * self.view.rect.height(),
            };
            let at = ctx.input(|i| i.pointer.hover_pos());
            if matches!(self.mode, Mode::Password(_)) {
                continue;
            }
            if matches!(self.mode, Mode::Info(_)) {
                self.info_wheel(pixels.y);
            } else if matches!(self.mode, Mode::Choice(_)) {
                self.wheel_choice(pixels.y, at);
            } else if matches!(self.mode, Mode::Bookmarks(_)) {
                self.picker_wheel(Picker::Bookmarks, pixels.y, at);
            } else if matches!(self.mode, Mode::Annotations(_)) {
                self.picker_wheel(Picker::Annotations, pixels.y, at);
            } else if at.is_some_and(|p| self.over_menu(p)) {
                self.scroll_menu(-pixels.y);
            } else if modifiers.ctrl {
                // The overview keeps its top, so a new zoom would leave its band off the place, as for the zoom keys.
                self.overview = None;
                self.zoom_at((pixels.y / 200.0).exp(), at);
            } else if at.is_some_and(|p| self.over_overview(p)) {
                self.scroll_overview(-pixels.y);
            } else {
                let (dx, dy) = if modifiers.shift { (pixels.y, pixels.x) } else { (pixels.x, pixels.y) };
                self.view.x -= dx / self.view.zoom;
                self.view.y -= dy / self.view.zoom;
                self.view.clamp(&self.doc.layout);
                self.mark_dirty();
            }
            ctx.request_repaint();
        }
    }

    /// The menu under the `:` bar, if it is open.
    pub fn open_menu(&self) -> Option<&Menu> {
        match &self.mode {
            Mode::Bar(bar) => bar.menu.as_deref().filter(|m| bar.kind == BarKind::Command && m.is_shown()),
            _ => None,
        }
    }

    fn over_menu(&self, at: Pos2) -> bool {
        self.open_menu().is_some_and(|menu| self.menu_rect(menu).contains(at))
    }

    fn scroll_menu(&mut self, pixels: f32) {
        let (rows, row_height) = (self.menu_rows(), crate::chrome::bar_height(&self.config));
        if let Mode::Bar(bar) = &mut self.mode
            && let Some(menu) = bar.menu.as_mut()
        {
            menu.scroll_pixels(pixels, row_height, rows);
        }
    }

    /// A click on a menu entry does what Enter does on it. Returns whether the pointer belongs to
    /// the menu, which then takes it from the document: when a press started in the menu, or the
    /// pointer is over it with no button down. A drag that started on the page goes on over the
    /// menu and finishes as it began.
    fn pointer_menu(&mut self, ctx: &egui::Context, response: &Response) -> bool {
        let gesture = response.id.with("menu_press");
        let (pressed, down, released) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.any_down(), i.pointer.any_released()));
        if pressed {
            let inside = ctx.input(|i| i.pointer.press_origin().or_else(|| i.pointer.interact_pos())).is_some_and(|p| self.over_menu(p));
            ctx.data_mut(|d| d.insert_temp(gesture, inside));
        } else if !down && !released {
            ctx.data_mut(|d| d.remove_temp::<bool>(gesture));
        }
        let started_in = ctx.data(|d| d.get_temp::<bool>(gesture));
        let at = response.hover_pos().or_else(|| response.interact_pointer_pos());
        let claimed = match started_in {
            Some(inside) => inside,
            None => at.is_some_and(|p| self.over_menu(p)),
        };
        if !claimed {
            return false;
        }
        ctx.set_cursor_icon(CursorIcon::Default);
        let Some(at) = at.filter(|_| response.clicked()) else { return true };
        let rows = self.menu_rows();
        let hit = self.open_menu().and_then(|menu| self.menu_row_rects(menu).into_iter().find(|(_, r)| r.contains(at)));
        if let Some((index, _)) = hit {
            let mut filled = false;
            if let Mode::Bar(bar) = &mut self.mode
                && let Some(menu) = bar.menu.as_mut()
                && let Some(text) = menu.select(index, rows)
            {
                // With text after the cursor a click only fills, as Tab does; Enter runs the text.
                if !bar.field.at_end() {
                    bar.field.replace_before_cursor(&text);
                    filled = true;
                }
            }
            if filled {
                self.refresh_menu();
            } else {
                self.bar_enter(ctx);
            }
        }
        true
    }

    pub fn pointer(&mut self, ui: &egui::Ui) {
        let was_choice = matches!(self.mode, Mode::Choice(_));
        self.pointer_view(ui);
        if !was_choice && matches!(self.mode, Mode::Choice(_)) {
            // Opened by a click: its double click must not pick a row.
            self.choice_opened = ui.input(|i| i.pointer.interact_pos()).map(|at| (ui.input(|i| i.time), at));
        }
    }

    fn pointer_view(&mut self, ui: &egui::Ui) {
        let response = ui.interact(self.view.rect, ui.scope_id().with("view"), Sense::click_and_drag());
        self.hover = response.hover_pos();
        if matches!(self.mode, Mode::Password(_)) {
            // The page underneath gets nothing while the password is asked for.
            self.hover = None;
            ui.ctx().set_cursor_icon(CursorIcon::Default);
            return;
        }
        if matches!(self.mode, Mode::Edit(_)) {
            // Keys edit the annotation; a drag with the mouse moves it or resizes it by a corner.
            self.hover = None;
            self.pointer_edit(&response);
            return;
        }
        if matches!(self.mode, Mode::Place(_) | Mode::Visual(_) | Mode::Block(_)) {
            // The keys place the item, or move the caret; the pointer does nothing meanwhile.
            self.hover = None;
            return;
        }
        if matches!(self.mode, Mode::Sign(_)) {
            self.pointer_pad(ui.ctx(), &response);
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            return;
        }
        if matches!(self.mode, Mode::Choice(_)) {
            self.pointer_choice(ui.ctx(), &response);
            return;
        }
        if matches!(self.mode, Mode::Bookmarks(_)) {
            self.hover = None;
            self.picker_pointer(Picker::Bookmarks, ui.ctx(), &response);
            return;
        }
        if matches!(self.mode, Mode::Info(_)) {
            self.hover = None;
            self.info_pointer(ui.ctx(), &response);
            return;
        }
        if matches!(self.mode, Mode::Annotations(_)) {
            self.hover = None;
            self.picker_pointer(Picker::Annotations, ui.ctx(), &response);
            return;
        }
        if matches!(self.mode, Mode::Recent(_)) {
            self.hover = None;
            self.pointer_recent(ui.ctx(), &response);
            return;
        }
        if self.swallowed_after_choice(ui.ctx(), &response) {
            return;
        }
        if self.pointer_menu(ui.ctx(), &response) {
            return;
        }
        // A click beside the overview only closes it.
        if response.clicked() && self.overview.take().is_some() {
            return;
        }
        let landing = match (response.clicked_by(PointerButton::Middle), response.secondary_clicked()) {
            (true, _) => Some(Landing::Jump),
            (_, true) => Some(Landing::Overview),
            _ => None,
        };
        if let (Some(landing), Some(p)) = (landing, response.interact_pointer_pos()) {
            self.follow_at(ui.ctx(), p, landing);
        }
        match self.tool {
            Some(Tool::Draw) => self.pointer_draw(ui.ctx(), &response),
            Some(Tool::Erase) => self.pointer_erase(&response),
            Some(Tool::Note | Tool::Fill) => self.pointer_place(&response),
            _ => self.pointer_select(ui.ctx(), &response),
        }
        let icon = match self.tool {
            Some(Tool::Draw | Tool::Erase | Tool::Note | Tool::Fill) => CursorIcon::Crosshair,
            Some(Tool::Highlight | Tool::Underline | Tool::Strike) => CursorIcon::Text,
            None => self.hover_icon(&response),
        };
        ui.ctx().set_cursor_icon(icon);
    }

    /// The PDF's own note under a place on a page.
    pub fn pdf_note_at(&self, page: usize, at: [f32; 2]) -> Option<usize> {
        crate::doc::note_at(&self.doc.notes, page, at)
    }

    pub fn link_at(&self, page: usize, at: [f32; 2]) -> Option<usize> {
        let info = self.doc.info.pages.get(page)?;
        self.doc.info.links.iter().position(|link| {
            let (a, b) = (info.user_to_view(link.rect[0], link.rect[1]), info.user_to_view(link.rect[2], link.rect[3]));
            let inside = (a[0].min(b[0])..=a[0].max(b[0])).contains(&at[0]) && (a[1].min(b[1])..=a[1].max(b[1])).contains(&at[1]);
            link.page == page && inside
        })
    }

    fn hover_icon(&self, response: &Response) -> CursorIcon {
        let over = response.hover_pos().and_then(|p| self.view.page_under(&self.doc.layout, p));
        match over {
            Some((page, at)) if self.link_at(page, at).is_some() || self.widget_at(page, at).is_some() => CursorIcon::PointingHand,
            _ => CursorIcon::Default,
        }
    }

    /// The glyph nearest a screen position.
    fn glyph_at(&self, p: egui::Pos2) -> Option<(usize, usize)> {
        let (page, at) = self.view.page_under(&self.doc.layout, p)?;
        let text = self.doc.text.get(page)?.as_ref()?;
        Some((page, text.nearest(at[0], at[1])?))
    }

    fn pointer_select(&mut self, ctx: &egui::Context, response: &Response) {
        if response.drag_started() {
            let origin = ctx.input(|i| i.pointer.press_origin());
            if self.grab_annotation(origin) {
                return;
            }
            self.drag_anchor = origin.and_then(|p| self.glyph_at(p));
        }
        if response.dragged()
            && let (Some(anchor), Some(p)) = (self.drag_anchor, response.interact_pointer_pos())
            && let Some(glyph) = self.glyph_at(p)
        {
            self.selection = Some(Selection::new(anchor, glyph, Shape::Stream));
        }
        if response.drag_stopped() {
            self.drag_anchor = None;
            if let Some(style) = self.tool.and_then(markup_style) {
                self.highlight_selection(style);
            }
        }
        if response.clicked() {
            self.selection = None;
            // Links and the PDF's notes are what a click opens.
            self.finish_structure();
            let under = response.interact_pointer_pos().and_then(|p| self.view.page_under(&self.doc.layout, p));
            let field = under.filter(|_| matches!(self.mode, Mode::Normal)).and_then(|(page, at)| self.widget_at(page, at));
            self.shown_note = None;
            self.shown_own_note = None;
            // A comment's icon is drawn over the page, so with no tool in hand it wins over a link or a note under it.
            let icon = under
                .filter(|_| self.tool.is_none() && matches!(self.mode, Mode::Normal))
                .and_then(|(page, at)| self.comment_icon_at(page, at, 4.0 / self.view.zoom));
            if field.is_none() && icon.is_some() {
                return self.click_annotation(under);
            }
            let link = under.and_then(|(page, at)| self.link_at(page, at));
            let note = under.and_then(|(page, at)| self.pdf_note_at(page, at));
            match click_target(field, link, note) {
                Some(ClickTarget::Widget(field, widget)) => self.form_activate(field, widget),
                Some(ClickTarget::Link(link)) => self.follow_link(ctx, link),
                Some(ClickTarget::Note(note)) => self.shown_note = Some(note),
                None => self.click_annotation(under),
            }
        }
    }

    /// Whether a press at `origin` on an annotation with no tool in hand starts moving it. A highlight is not taken, so that
    /// the drag selects the text under it.
    fn grab_annotation(&mut self, origin: Option<egui::Pos2>) -> bool {
        let (None, Mode::Normal, Some((page, at))) = (self.tool, &self.mode, origin.and_then(|p| self.view.page_under(&self.doc.layout, p))) else {
            return false;
        };
        let reach = 4.0 / self.view.zoom;
        if self.comment_icon_at(page, at, reach).is_some() {
            return false;
        }
        let hit = self.side.annotations.iter().rfind(|a| a.page() == page && self.annotation_hit(a, at, reach));
        let Some(id) = hit.filter(|a| !matches!(a, crate::store::Annotation::Highlight { .. })).map(crate::store::Annotation::id) else {
            return false;
        };
        self.start_edit(id, false);
        // Starting may have scrolled, so the press is placed again.
        let at = origin.map_or(at, |p| self.view.transform(&self.doc.layout, page).to_page(p));
        self.begin_edit_drag(page, at);
        matches!(self.mode, Mode::Edit(_))
    }

    /// The pointer while an annotation is edited: a drag moves it, or resizes it by a corner.
    fn pointer_edit(&mut self, response: &Response) {
        if response.drag_started()
            && let Some(p) = response.ctx.input(|i| i.pointer.press_origin())
            && let Some((page, at)) = self.view.page_under(&self.doc.layout, p)
        {
            self.begin_edit_drag(page, at);
        }
        if let Some(p) = response.hover_pos() {
            response.ctx.set_cursor_icon(self.edit_cursor(p));
        }
        if response.dragged()
            && let Some(p) = response.interact_pointer_pos()
        {
            self.drag_edited(p);
        }
        if response.drag_stopped() {
            self.end_edit_drag();
        }
    }

    /// A click on an annotation with no tool in hand edits it.
    fn click_annotation(&mut self, under: Option<(usize, [f32; 2])>) {
        let (Some((page, at)), None, Mode::Normal) = (under, self.tool, &self.mode) else { return };
        let reach = 4.0 / self.view.zoom;
        let hit = self.side.annotations.iter().rfind(|a| a.page() == page && self.annotation_hit(a, at, reach)).map(crate::store::Annotation::id);
        // A comment's icon is drawn over the page, so it is taken before what lies under it.
        if let Some(id) = self.comment_icon_at(page, at, reach).or(hit) {
            self.start_edit(id, false);
        }
    }

    fn pointer_draw(&mut self, ctx: &egui::Context, response: &Response) {
        if !response.is_pointer_button_down_on() {
            self.commit_stroke();
            return;
        }
        for p in pointer_path(ctx, response) {
            match &mut self.stroke {
                Some((page, points)) => {
                    let at = crate::view::clamp_to_page(self.view.transform(&self.doc.layout, *page).to_page(p), self.doc.layout.page_sizes[*page]);
                    if points.last() != Some(&at) {
                        points.push(at);
                    }
                }
                None => {
                    if let Some((page, at)) = self.view.page_under(&self.doc.layout, p) {
                        self.stroke = Some((page, vec![at]));
                    }
                }
            }
        }
    }

    fn pointer_place(&mut self, response: &Response) {
        if !response.clicked() {
            return;
        }
        let under = response.interact_pointer_pos().and_then(|p| self.view.page_under(&self.doc.layout, p));
        if let Some((page, at)) = under {
            self.place_at(page, at);
        }
    }

    fn pointer_pad(&mut self, ctx: &egui::Context, response: &Response) {
        let rect = self.pad_rect();
        let Mode::Sign(pad) = &mut self.mode else { return };
        if !response.is_pointer_button_down_on() {
            pad.drawing = false;
            pad.wait_for_release = false;
            return;
        }
        if pad.wait_for_release {
            return;
        }
        for p in pointer_path(ctx, response) {
            if !rect.contains(p) {
                pad.drawing = false;
                continue;
            }
            if !pad.drawing {
                pad.drawing = true;
                pad.strokes.push(Vec::new());
            }
            let at = [(p.x - rect.left()) / rect.width(), (p.y - rect.top()) / rect.width()];
            if let Some(stroke) = pad.strokes.last_mut().filter(|s| s.last() != Some(&at)) {
                stroke.push(at);
            }
        }
    }

    fn pointer_erase(&mut self, response: &Response) {
        if !response.is_pointer_button_down_on() {
            return;
        }
        let under = response.interact_pointer_pos().and_then(|p| self.view.page_under(&self.doc.layout, p));
        let Some((page, at)) = under else { return };
        let reach = 4.0 / self.view.zoom;
        let hit = self.side.annotations.iter().rfind(|a| a.page() == page && self.annotation_hit(a, at, reach)).map(crate::store::Annotation::id);
        // Erasing a comment's icon erases its markup, as erasing the markup does. Only a press takes the icon: icons move up as
        // others go, and a held eraser must not take the next one that slides under it.
        let pressed = response.ctx.input(|i| i.pointer.primary_pressed());
        let icon = if pressed { self.comment_icon_at(page, at, reach) } else { None };
        if let Some(id) = icon.or(hit) {
            self.remove_annotation(id);
        }
    }
}

/// Every position since the last frame, so fast strokes keep their shape.
fn pointer_path(ctx: &egui::Context, response: &Response) -> Vec<Pos2> {
    let moved = |e: &Event| if let Event::PointerMoved(p) = e { Some(*p) } else { None };
    let mut path: Vec<Pos2> = ctx.input(|i| i.events.iter().filter_map(moved).collect());
    path.extend(response.interact_pointer_pos());
    path
}

/// What a click on a page lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClickTarget {
    Widget(usize, usize),
    Link(usize),
    Note(usize),
}

/// A form widget wins over a link, and a link over a note (a markup note's rect may cover a link).
fn click_target(widget: Option<(usize, usize)>, link: Option<usize>, note: Option<usize>) -> Option<ClickTarget> {
    widget.map(|(field, widget)| ClickTarget::Widget(field, widget)).or(link.map(ClickTarget::Link)).or(note.map(ClickTarget::Note))
}

#[cfg(test)]
mod tests {
    use super::{ClickTarget, click_target, clipboard_stroke, counted, edit_applies, menu_page, menu_page_wins};
    use crate::app::BarKind;
    use crate::field::Edit;
    use crate::keymap::parse_sequence;
    use egui::Event;

    #[test]
    fn zero_is_a_key_until_a_count_has_started() {
        let key = |k: &str| crate::keymap::Stroke::plain(k);
        assert_eq!(counted(None, &key("0")), None);
        assert_eq!(counted(None, &key("3")), Some(3));
        assert_eq!(counted(Some(3), &key("0")), Some(30));
        assert_eq!(counted(Some(3), &key("w")), None);
    }

    #[test]
    fn a_click_prefers_a_widget_then_a_link_then_a_note() {
        assert_eq!(click_target(Some((1, 2)), Some(3), Some(4)), Some(ClickTarget::Widget(1, 2)));
        assert_eq!(click_target(None, Some(3), Some(4)), Some(ClickTarget::Link(3)));
        assert_eq!(click_target(None, None, Some(4)), Some(ClickTarget::Note(4)));
        assert_eq!(click_target(None, None, None), None);
    }

    #[test]
    fn control_c_reaches_the_bindings_though_it_comes_as_a_copy_event() {
        assert_eq!(clipboard_stroke(&Event::Copy).as_ref(), parse_sequence("<C-c>").unwrap().first());
        assert_eq!(clipboard_stroke(&Event::Cut).as_ref(), parse_sequence("<C-x>").unwrap().first());
        assert_eq!(clipboard_stroke(&Event::Text("c".to_owned())), None);
    }

    #[test]
    fn history_keys_apply_in_the_search_bars_only() {
        let history = [Edit::HistoryPrev, Edit::HistoryNext];
        for edit in history {
            assert!(edit_applies(BarKind::Search { forward: true }, edit));
            assert!(edit_applies(BarKind::Search { forward: false }, edit));
            assert!(!edit_applies(BarKind::Command, edit));
            assert!(!edit_applies(BarKind::Form, edit));
        }
        assert!(edit_applies(BarKind::Command, Edit::Left));
    }

    #[test]
    fn half_page_keys_map_and_beat_the_edit_keys_only_in_the_command_bar() {
        let key = |n: &str| parse_sequence(n).unwrap().first().cloned().unwrap();
        assert_eq!(menu_page(&key("<C-d>")), Some(true));
        assert_eq!(menu_page(&key("<pagedown>")), Some(true));
        assert_eq!(menu_page(&key("<C-u>")), Some(false));
        assert_eq!(menu_page(&key("<pageup>")), Some(false));
        assert_eq!(menu_page(&key("<C-n>")), None);
        let ctrl_u = key("<C-u>");
        assert!(menu_page_wins(BarKind::Command, true, &ctrl_u));
        assert!(!menu_page_wins(BarKind::Command, false, &ctrl_u));
        assert!(!menu_page_wins(BarKind::Search { forward: true }, true, &ctrl_u), "search keeps erasing");
    }

    #[test]
    fn the_choice_panel_keys_and_moves() {
        use super::{App, ChoiceKey};
        use crate::app::ChoiceState;
        use crate::form::ChoiceRow;
        let key = |n: &str| parse_sequence(n).unwrap().first().cloned().unwrap();
        let mk = |n: usize| ChoiceState {
            name: "x".into(),
            title: "x".into(),
            options: (0..n).map(|i| (format!("e{i}"), format!("O{i}"))).collect(),
            multi: true,
            editable: false,
            marked: vec![],
            initial: vec![],
            strangers: vec![],
            selected: 0,
            first: 0,
            wheel_rest: 0.0,
            filter: crate::field::Field::default(),
            filtering: false,
        };
        let mut s = mk(30);
        assert!(matches!(App::choice_plain(&mut s, &key("G")), ChoiceKey::Stay));
        assert_eq!(s.selected, 29);
        App::choice_plain(&mut s, &key("g"));
        assert_eq!(s.selected, 0);
        App::choice_plain(&mut s, &key("j"));
        App::choice_plain(&mut s, &key("<space>"));
        assert_eq!(s.marked, vec!["e1".to_owned()]);
        App::choice_plain(&mut s, &key("<space>"));
        assert!(s.marked.is_empty());
        assert!(!s.filtering);
        App::choice_plain(&mut s, &key("/"));
        assert!(s.filtering);
        assert!(matches!(App::choice_plain(&mut s, &key("l")), ChoiceKey::Choose));
        s.filter = crate::field::Field::new("zzz".to_owned());
        assert!(matches!(App::choice_plain(&mut s, &key("l")), ChoiceKey::Stay), "nothing matches: stays open");
        s.filter = crate::field::Field::default();
        assert!(matches!(App::choice_plain(&mut s, &key("q")), ChoiceKey::Close));
        assert!(matches!(App::choice_plain(&mut s, &key("<tab>")), ChoiceKey::Close));
        assert!(matches!(App::choice_plain(&mut s, &key("z")), ChoiceKey::Stay));
        // space with nothing highlighted must not panic
        let mut e = mk(0);
        App::choice_plain(&mut e, &key("<space>"));
        assert_eq!(e.highlighted(), None::<ChoiceRow>);
        use crate::form::Move;
        assert_eq!(App::choice_move(&key("<C-n>")), Some(Move::Next));
        assert_eq!(App::choice_move(&key("<down>")), Some(Move::Next));
        assert_eq!(App::choice_move(&key("<C-p>")), Some(Move::Previous));
        assert_eq!(App::choice_move(&key("<up>")), Some(Move::Previous));
        assert_eq!(App::choice_move(&key("<C-d>")), Some(Move::PageDown));
        assert_eq!(App::choice_move(&key("<C-u>")), Some(Move::PageUp));
        assert_eq!(App::choice_move(&key("j")), None);
    }
}
