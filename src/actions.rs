//! What bound keys and commands do.
use std::collections::HashSet;
use std::fmt::Write;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use crate::text::PageText;
use egui::Pos2;
use pdfcraft_render::{Link, LinkTarget};

use crate::app::{
    After, App, Bar, BarKind, Edit, Entry, EntryKind, FieldSign, FillItem, Fit, Landing, MarkOp, MarkedText, Mode, NewMarks, PasswordState,
    PendingPortal, PlaceItem, PlaceState, Selection, SignPad, SignPlace, Tool, markup_style,
};
use crate::block::{self, Block, Reach};
use crate::config::{Theme, expand_home};
use crate::doc::{Spot, dest_spot};
use crate::field::Field;
use crate::form::Report;
use crate::hint::{self, HintState, Purpose, Target, TargetKind};
use crate::image::{self, Goal, Source};
use crate::keymap::{Action, Bound};
use crate::loading::Task;
use crate::overview::{Band, text_place};
use crate::panel::Picker;
use crate::protect::{Job, Security};
use crate::repeat::{self, Deed, Plan, Repeat};
use crate::search::{Match, Search};
use crate::select::{Lines, Run, Shape, covered, has_stacked};
use crate::sentence::sentence_block;
use crate::smart::{
    Kind, Line, LinkCheck, Reference, Written, caption_on, check_link, definitions_on, dotted_number, entry_box, entry_on, equation_on,
    find_definitions, heading_named, is_redirectable, is_unlabelled_number, line_box, line_boxes, lines_of, mentioned, numbers_item, places_of,
    reference_under, references_in, snap_line, statements_on, touches,
};
use crate::store::{self, Annotation, HighlightStyle, MarkKind, Portal, Sidecar};
use crate::textobj::{self, Selected};
use crate::view::{Anchor, Layout, normalize_rotation};
use crate::whole::{
    block_at, caption_around, caption_block, equation_block, footnote_block, is_mark, next_below, numbered_after, numbered_near, pieces,
};

/// What picking a place to sign comes to.
#[derive(Debug, PartialEq)]
enum SignChoice {
    /// Not done, and why.
    Refuse(&'static str),
    /// There is no saved signature: draw one, then sign at the place.
    OpenPad(SignPlace),
    /// Sign at the place.
    Sign(SignPlace),
    /// Sign at the place, swapping the signature with this id for the new one.
    Replace(u64, SignPlace),
}

/// Decides what to do: `signed` is whether the PDF has signed the field, `saved` the saved
/// signature and `existing` the id of a signature of the user's already in the field.
fn sign_choice(signed: bool, saved: Option<&store::Strokes>, existing: Option<u64>, place: SignPlace) -> SignChoice {
    match (signed, saved, existing) {
        (true, ..) => SignChoice::Refuse("this field is already signed"),
        (false, None, _) => SignChoice::OpenPad(place),
        (false, Some(_), None) => SignChoice::Sign(place),
        (false, Some(_), Some(old)) => SignChoice::Replace(old, place),
    }
}

/// Whether the point lies in the box `b` or within `reach` of it.
fn within(b: [f32; 4], at: [f32; 2], reach: f32) -> bool {
    (b[0] - reach..=b[2] + reach).contains(&at[0]) && (b[1] - reach..=b[3] + reach).contains(&at[1])
}

/// The box a signature in the field `rect` covers, pen included, relative to the place chosen for it: the field's bottom left
/// corner is where it stands with no offset.
pub fn field_sign_extent(saved: &store::Strokes, rect: [f32; 4], fill_size: f32) -> [f32; 4] {
    let (_, strokes, width) = sign_strokes(saved, SignPlace::Field(0, rect), fill_size, [0.0, 0.0]);
    let pen = width / 2.0;
    match store::signature_extent(&strokes) {
        Some([l, t, r, b]) => [l - pen - rect[0], t - pen - rect[3], r + pen - rect[0], b + pen - rect[3]],
        None => [0.0; 4],
    }
}

/// The box a signature put freely covers at `size`, pen included, relative to the place it is put at; without a saved signature, the
/// room one is taken to need.
pub fn free_sign_extent(saved: Option<&store::Strokes>, size: f32) -> [f32; 4] {
    let free = |signature| sign_strokes(signature, SignPlace::At(0, [0.0, 0.0]), size, [0.0, 0.0]).1;
    // The pen is wider than the points it follows: half of it shows beyond them.
    let pen = size / 10.0 / 2.0;
    let grown = |[l, t, r, b]: [f32; 4]| [l - pen, t - pen, r + pen, b + pen];
    saved.and_then(|s| store::signature_extent(&free(s))).map_or([0.0, -size, size * 12.5, size], grown)
}

/// Where a signature placed at `at` on `page` is signed, and how far its strokes move from there: for a field, from the field's
/// bottom left corner. `at` is where the preview is shown, which is where Enter signs.
pub fn sign_target(page: usize, at: [f32; 2], field: Option<FieldSign>) -> (SignPlace, [f32; 2]) {
    match field {
        Some(field) => (SignPlace::Field(page, field.rect), field.offset(at)),
        None => (SignPlace::At(page, at), [0.0, 0.0]),
    }
}

/// The page, strokes and pen width of a signature at `place`, the strokes moved by `offset`
/// (the preview moved from where a field puts it). A signature is never wider than a free one
/// at `fill_size`, which a field shrinks further to fit.
pub fn sign_strokes(saved: &store::Strokes, place: SignPlace, fill_size: f32, offset: [f32; 2]) -> (usize, store::Strokes, f32) {
    // A signature runs about twelve times as wide as the text beside it is tall.
    let max_width = fill_size * 12.5;
    match place {
        SignPlace::At(page, at) => (page, store::place_signature(saved, at, max_width), fill_size / 10.0),
        SignPlace::Field(page, rect) => {
            let mut strokes = store::fit_signature(saved, rect, max_width);
            let width = store::field_pen_width(&strokes);
            for p in strokes.iter_mut().flatten() {
                *p = [p[0] + offset[0], p[1] + offset[1]];
            }
            (page, strokes, width)
        }
    }
}

/// What placing the item of a `PlaceState` does: where it is shown, which is where Enter puts it, not the place chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placing {
    /// Sign at `place`, the strokes moved by `offset`, swapping the signature `old` if given.
    Sign { place: SignPlace, offset: [f32; 2], old: Option<u64> },
    /// Place `item` at `at` on `page`.
    Item { page: usize, at: [f32; 2], item: PlaceItem },
}

/// `placing` for `state`, whose item covers `extent` relative to its place, on a page of `page_size` if there is one.
pub fn placing(state: PlaceState, extent: [f32; 4], page_size: Option<[f32; 2]>) -> Placing {
    let shown = page_size.map_or(state.at, |size| hint::shown_place(state.at, extent, size));
    match state.field {
        Some(field) => {
            let (place, offset) = sign_target(state.page, shown, Some(field));
            Placing::Sign { place, offset, old: field.old }
        }
        None => Placing::Item { page: state.page, at: shown, item: state.item },
    }
}

/// The annotations after signing at `place` with the annotation `id`, and the edit that makes
/// it: one step that swaps `old` for the new signature, or a plain addition.
fn signing(annotations: &[Annotation], id: u64, page: usize, strokes: store::Strokes, width: f32, old: Option<u64>) -> (Edit, Vec<Annotation>) {
    let signed = Annotation::Signature { id, page, strokes, width };
    let mut list = annotations.to_vec();
    let removed = old.and_then(|old| list.iter().position(|a| a.id() == old)).map(|index| list.remove(index));
    list.push(signed.clone());
    let edit = match removed {
        Some(removed) => Edit::Group(vec![Edit::Removed(vec![removed]), Edit::Added(vec![signed])]),
        None => Edit::Added(vec![signed]),
    };
    (edit, list)
}

/// Applies a change to `annotations`, returning its opposite. A change to something else is
/// given to `other`.
/// Points of page kept visible around the placement preview.
const PREVIEW_MARGIN: f32 = 24.0;

pub fn apply_annotation_edit(annotations: &mut Vec<Annotation>, edit: Edit, other: &mut dyn FnMut(Edit) -> Edit) -> Edit {
    match edit {
        Edit::Added(items) => {
            annotations.retain(|a| !items.iter().any(|i| i.id() == a.id()));
            Edit::Removed(items)
        }
        Edit::Removed(items) => {
            annotations.extend(items.iter().cloned());
            Edit::Added(items)
        }
        Edit::Replaced { before, after } => {
            if let Some(slot) = annotations.iter_mut().find(|a| a.id() == after.id()) {
                *slot = before.clone();
            }
            Edit::Replaced { before: after, after: before }
        }
        // Undone in the opposite order, so that the opposite redoes them in the first.
        Edit::Group(steps) => {
            let mut opposite = Vec::with_capacity(steps.len());
            for step in steps.into_iter().rev() {
                opposite.push(apply_annotation_edit(annotations, step, other));
            }
            Edit::Group(opposite)
        }
        edit => other(edit),
    }
}

/// Whether `action` changes or writes the document, which the blank page has none of.
fn edits_document(action: Action) -> bool {
    use Action::*;
    matches!(
        action,
        Portal
            | SetMark
            | AddBookmark
            | DeletePortal
            | EditPortal
            | HintForm
            | ToolHighlight
            | ToolUnderline
            | ToolStrike
            | HighlightSelection
            | UnderlineSelection
            | StrikeSelection
            | CommentSelection
            | ToolDraw
            | ToolErase
            | ToolNote
            | ToolFill
            | FillText
            | FillDate
            | FillCheck
            | FillCross
            | FillDot
            | FillLine
            | FillSign
            | PlaceNote
            | PlaceText
            | PlaceDate
            | PlaceCheck
            | PlaceCross
            | PlaceDot
            | PlaceLine
            | PlaceSign
            | DeleteAnnotation
            | EditAnnotation
            | Undo
            | Redo
            | RotateCw
            | RotateCcw
            | ToggleTwoPage
            | ToggleCover
            | Reload
            | Protect
            | Unprotect
    )
}

/// What the status bar says while `gr` waits for the text of every page.
const READING_TEXT: &str = "reading the text of the pages…";

impl App {
    pub fn run(&mut self, ctx: &egui::Context, action: Action, count: Option<u32>) {
        if self.blank && edits_document(action) {
            self.say("no document open");
            return;
        }
        if self.overview_action(action, count) {
            return;
        }
        let before = (self.view.x, self.view.y, self.view.zoom);
        let handled =
            self.run_motion(action, count) || self.run_zoom(action, count) || self.run_navigation(action, count) || self.run_modes(ctx, action);
        if !handled {
            self.run_marking(action);
            self.run_portal(action);
            self.run_toggle(ctx, action);
        }
        // A view left past the end of the document, as by toggling the status bar, stays until it is moved.
        if before != (self.view.x, self.view.y, self.view.zoom) {
            self.view.clamp(&self.doc.layout);
        }
    }

    fn run_motion(&mut self, action: Action, count: Option<u32>) -> bool {
        let n = count.unwrap_or(1) as f32;
        let zoom = self.view.zoom;
        let step = self.config.view.scroll_step / zoom * n;
        let height = self.view.rect.height() / zoom;
        let span = self.doc.layout.max_width - self.view.rect.width() / zoom;
        match action {
            Action::ScrollDown => self.view.y += step,
            Action::ScrollUp => self.view.y -= step,
            Action::ScrollLeft => self.view.x -= step,
            Action::ScrollRight => self.view.x += step,
            Action::HalfDown => self.view.y += height / 2.0 * n,
            Action::HalfUp => self.view.y -= height / 2.0 * n,
            Action::ScreenDown => self.view.y += height * n,
            Action::ScreenUp => self.view.y -= height * n,
            Action::EdgeLeft => self.view.x = -span.max(0.0) / 2.0,
            Action::EdgeRight => self.view.x = span.max(0.0) / 2.0,
            Action::Center => self.view.x = 0.0,
            _ => return false,
        }
        true
    }

    fn run_zoom(&mut self, action: Action, count: Option<u32>) -> bool {
        let times = count.unwrap_or(1).min(64) as i32;
        match action {
            Action::ZoomIn => self.zoom_by(self.config.view.zoom_step.powi(times)),
            Action::ZoomOut => self.zoom_by(self.config.view.zoom_step.powi(-times)),
            Action::FitWidth => self.set_fit(Fit::Width),
            Action::FitHeight => self.set_fit(Fit::Height),
            Action::RotateCw => self.rotate_by(90 * i64::from(times)),
            Action::RotateCcw => self.rotate_by(-90 * i64::from(times)),
            Action::ToggleTwoPage => self.set_two_page(!self.two_page_on()),
            Action::ToggleCover => self.set_cover(!self.cover_on()),
            Action::ToggleRecolor => self.set_recolor(!self.recolor_on()),
            _ => return false,
        }
        true
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom_at(factor, None);
    }

    /// Zooms holding still what is at `at`, or what zooming was holding still.
    pub fn zoom_at(&mut self, factor: f32, at: Option<Pos2>) {
        let zoom = (self.view.zoom * factor).clamp(self.config.view.min_zoom, self.config.view.max_zoom);
        self.view.zoom_around(zoom, at, &self.doc.layout);
        self.zoom_changed = Instant::now();
        self.fit = None;
        self.mark_dirty();
    }

    /// Turns the pages by `degrees` clockwise.
    pub fn rotate_by(&mut self, degrees: i64) {
        self.rotate_to(i64::from(self.doc.layout.rotation) + degrees);
    }

    /// Shows the pages turned to `degrees` clockwise, from the top of the current page, under the
    /// fit that is on. Rasters are of the unturned page, so nothing is rendered again.
    pub fn rotate_to(&mut self, degrees: i64) {
        let (from, to) = (self.doc.layout.rotation, normalize_rotation(degrees));
        if from == to {
            return;
        }
        let page = self.view.current_page(&self.doc.layout);
        self.turn_stored_anchors(from, to);
        self.doc.layout.set_rotation(degrees);
        let top = self.doc.layout.row_anchor(page, 0.0);
        self.view.go_to(&self.doc.layout, top);
        self.view.zoom_hold = None;
        self.apply_fit();
        self.view.zoom_hold = None;
        let top = self.doc.layout.row_anchor(page, 0.0);
        self.view.go_to(&self.doc.layout, top);
        // What was picked out or being drawn is where the page was.
        self.clear_selection();
        self.transient.stroke = None;
        self.hover = None;
        self.overview = None;
        self.mark_dirty();
    }

    /// Turns what is kept as anchors from the rotation `from` to `to`, so they stay where they were.
    fn turn_stored_anchors(&mut self, from: u16, to: u16) {
        turn_anchors(&self.doc.layout, from, to, &mut self.jumps, &mut self.side, self.transient.pending_portal.as_mut());
        // A search still waiting to jump starts from a place in the old rotation.
        if let Some(search) = self.search.as_mut() {
            search.turn(|a| self.doc.layout.turn_anchor(a, from, to));
        }
    }

    /// `:rotate`: with no argument a quarter turn clockwise, or to 0, 90, 180 or 270 degrees, or
    /// `cw` or `ccw` a quarter turn.
    fn command_rotate(&mut self, ctx: &egui::Context, argument: &str) {
        match argument {
            "" | "cw" => self.run(ctx, Action::RotateCw, None),
            "ccw" => self.run(ctx, Action::RotateCcw, None),
            _ => match argument.parse::<i64>() {
                Ok(_) if self.blank => self.say("no document open"),
                Ok(degrees) if degrees % 90 == 0 && degrees.abs() <= 360 => {
                    let to = normalize_rotation(degrees);
                    if to == self.doc.layout.rotation {
                        self.say(format!("already at {to}°"));
                    } else {
                        self.rotate_to(degrees);
                    }
                }
                _ => self.say("usage: :rotate [90|180|270|0|cw|ccw]"),
            },
        }
    }

    /// Whether pages are shown in pairs: the document's own setting, else the config's.
    pub fn two_page_on(&self) -> bool {
        self.side.two_page.unwrap_or(self.config.view.two_page)
    }

    /// Whether the first page sits alone in two-page mode.
    pub fn cover_on(&self) -> bool {
        self.side.cover_alone.unwrap_or(self.config.view.cover_alone)
    }

    fn set_two_page(&mut self, on: bool) {
        self.side.two_page = Some(on);
        self.refresh_pages();
        self.say(if on { "two pages" } else { "one page" });
    }

    fn set_cover(&mut self, alone: bool) {
        self.side.cover_alone = Some(alone);
        if self.two_page_on() {
            self.refresh_pages();
        } else {
            self.mark_dirty();
        }
        let applies = if self.two_page_on() { "" } else { ", applies in two-page mode" };
        self.say(format!("{}{applies}", if alone { "cover alone" } else { "cover paired" }));
    }

    /// Arranges the pages as the settings say, staying on the same page under the fit that is on.
    pub fn refresh_pages(&mut self) {
        let (on, cover) = (self.two_page_on(), self.cover_on());
        let layout = &self.doc.layout;
        if (layout.two_page, layout.cover_alone) == (on, cover) {
            self.mark_dirty();
            return;
        }
        let mut anchor = self.view.anchor(layout);
        // x is from the spine in two-page mode and the column in one-page mode: keep the offset
        // from the centre of the page being read.
        let offset = self.view.x - layout.centre_of(anchor.page);
        self.doc.layout.set_two_page(on, cover);
        anchor.x = self.doc.layout.centre_of(anchor.page) + offset;
        self.view.go_to(&self.doc.layout, anchor);
        self.view.zoom_hold = None;
        self.apply_fit();
        self.view.zoom_hold = None;
        if self.fit.is_some() {
            self.view.x = 0.0;
        }
        self.view.go_to(&self.doc.layout, Anchor { x: self.view.x, ..anchor });
        // What was picked out or being drawn is where the page was.
        self.clear_selection();
        self.transient.stroke = None;
        self.hover = None;
        self.overview = None;
        self.mark_dirty();
    }

    /// `:twopage` and `:cover`: `on`, `off`, or with no argument a switch.
    fn command_flag(&mut self, argument: &str, current: bool, name: &str) -> Option<bool> {
        let flag = parse_flag(argument, current);
        if flag.is_none() {
            self.say(format!("usage: :{name} [on|off]"));
        }
        flag
    }

    /// Whether pages are recoloured: the choice made with `toggle_recolor`, else the theme's.
    pub fn recolor_on(&self) -> bool {
        effective_recolor(self.recolor, self.config.active_theme().recolor)
    }

    /// The active theme as the pages are rendered in it.
    pub fn render_theme(&self) -> Theme {
        Theme { recolor: self.recolor_on(), ..self.config.active_theme().clone() }
    }

    /// Recolours the pages or not, whatever the theme says, until the next toggle.
    fn set_recolor(&mut self, on: bool) {
        self.recolor = Some(on);
        self.doc.apply_theme(&self.render_theme());
        self.reset_rendering();
        self.say(if on { "recolor on" } else { "recolor off" });
    }

    fn set_fit(&mut self, fit: Fit) {
        self.fit = Some(fit);
        self.apply_fit();
        self.view.x = 0.0;
        self.mark_dirty();
    }

    /// Remembers where the view is before a long jump.
    pub fn record_jump(&mut self) {
        let here = self.view.anchor(&self.doc.layout);
        self.jumps.truncate(self.jump_index);
        if self.jumps.last() != Some(&here) {
            self.jumps.push(here);
        }
        (self.jumps, self.jump_index) = store::capped_jumps(&self.jumps, self.jumps.len());
        self.mark_dirty();
    }

    /// Goes to a place, as a jump that `jump_back` can undo.
    pub fn jump_to(&mut self, anchor: Anchor) {
        let x = self.doc.layout.x_for(anchor.page, anchor.x, self.view.rect.width() / self.view.zoom);
        self.jump_to_exact(Anchor { x, ..anchor });
    }

    /// `jump_to` with the anchor's x as it is.
    pub(crate) fn jump_to_exact(&mut self, anchor: Anchor) {
        self.record_jump();
        self.view.go_to(&self.doc.layout, anchor);
        self.mark_dirty();
    }

    /// Goes to a point, with it at `view.jump_position` of the window height.
    pub fn jump_to_point(&mut self, anchor: Anchor) {
        let span = self.view.rect.height() / self.view.zoom;
        let y = view_top(anchor.y, self.config.view.jump_position, span);
        self.jump_to(Anchor { y, ..anchor });
    }

    pub fn jump_to_page(&mut self, page: usize) {
        let layout = &self.doc.layout;
        let page = page.min(layout.len() - 1);
        let x = layout.x_for(page, self.view.x, self.view.rect.width() / self.view.zoom);
        self.jump_to_exact(layout.row_anchor(page, x));
    }

    /// Opens the document that was open before this one; `install` makes the one left the next alternate.
    fn alternate_file(&mut self, ctx: &egui::Context) {
        let Some(path) = self.previous.clone() else { return self.say("no previous document") };
        if self.unpark(ctx, &path) {
            return;
        }
        self.open(ctx, &path, After::Command);
    }

    fn jump_history(&mut self, back: bool, count: u32) {
        for _ in 0..count {
            let here = self.view.anchor(&self.doc.layout);
            if back {
                if self.jump_index == 0 {
                    break;
                }
                // Leaving the newest place: remember it so jump_forward can return.
                if self.jump_index == self.jumps.len() {
                    self.jumps.push(here);
                    (self.jumps, self.jump_index) = store::capped_jumps(&self.jumps, self.jump_index);
                }
                self.jump_index -= 1;
            } else {
                if self.jump_index + 1 >= self.jumps.len() {
                    break;
                }
                self.jump_index += 1;
            }
            self.view.go_to(&self.doc.layout, self.jumps[self.jump_index]);
        }
        self.mark_dirty();
    }

    fn run_navigation(&mut self, action: Action, count: Option<u32>) -> bool {
        let n = count.unwrap_or(1) as usize;
        let layout = &self.doc.layout;
        let page = self.view.anchor(layout).page;
        match action {
            Action::NextPage => {
                let target = layout.page_by_rows(page, n.min(isize::MAX as usize) as isize);
                self.view.go_to(&self.doc.layout, layout.row_anchor(target, self.view.x));
            }
            Action::PrevPage => {
                let target = layout.page_by_rows(page, -(n.min(isize::MAX as usize) as isize));
                self.view.go_to(&self.doc.layout, layout.row_anchor(target, self.view.x));
            }
            Action::GotoFirst => self.jump_to_page(count.map_or(0, |c| c.saturating_sub(1) as usize)),
            Action::GotoLast => match count {
                Some(c) => self.jump_to_page(c.saturating_sub(1) as usize),
                None => {
                    let end = Anchor { page: layout.len() - 1, y: f32::MAX / 4.0, x: self.view.x };
                    self.jump_to(end);
                }
            },
            Action::JumpBack => self.jump_history(true, count.unwrap_or(1)),
            Action::JumpForward => self.jump_history(false, count.unwrap_or(1)),
            Action::SearchNext => self.search_step(false),
            Action::SearchPrev => self.search_step(true),
            _ => return false,
        }
        self.mark_dirty();
        true
    }

    fn search_step(&mut self, reverse: bool) {
        let Some(search) = self.search.as_mut() else {
            self.say("no search yet");
            return;
        };
        let target = {
            let layout = &self.doc.layout;
            let shown = crate::search::shown_top_left(layout);
            search.advance(reverse, (layout.rotation != 0).then_some(&shown as _)).map(|m| (m.page, m.rects.first().copied()))
        };
        match target {
            Some((page, Some(rect))) => {
                self.record_jump();
                self.view.reveal(&self.doc.layout, page, rect, self.config.view.follow_centred);
            }
            _ => {
                let status = {
                    let layout = &self.doc.layout;
                    let shown = crate::search::shown_top_left(layout);
                    self.search.as_ref().map(|s| s.status((layout.rotation != 0).then_some(&shown as _))).unwrap_or_default()
                };
                self.say(status);
            }
        }
    }

    fn open_bar(&mut self, kind: BarKind) {
        let previous = if matches!(kind, BarKind::Search { .. }) { self.search.clone() } else { None };
        let origin = self.view.anchor(&self.doc.layout);
        self.history.stop();
        self.mode = Mode::Bar(Bar { kind, field: Field::default(), origin, previous, menu: None });
        self.refresh_menu();
    }

    fn run_modes(&mut self, ctx: &egui::Context, action: Action) -> bool {
        match action {
            Action::SearchForward => self.open_bar(BarKind::Search { forward: true }),
            Action::SearchBackward => self.open_bar(BarKind::Search { forward: false }),
            Action::Command => self.open_bar(BarKind::Command),
            Action::AlternateFile => self.alternate_file(ctx),
            Action::SetMark => self.mode = Mode::AwaitMark(MarkOp::Set),
            Action::GotoMark => self.mode = Mode::AwaitMark(MarkOp::Goto),
            Action::Cancel => self.escape(),
            // With something to place, hints choose where.
            Action::HintSelect if matches!(self.tool, Some(Tool::Note | Tool::Fill)) => self.mode = Mode::Hint(HintState::new(Purpose::Place)),
            Action::HintSelect => self.mode = Mode::Hint(HintState::new(Purpose::Select)),
            Action::Visual => self.start_visual(false),
            Action::VisualLine => self.start_visual(true),
            Action::Block => {
                self.selection = None;
                self.mode = Mode::Hint(HintState::new(Purpose::Block));
            }
            Action::SmartJump => self.mode = Mode::Hint(HintState::new(Purpose::Smart)),
            Action::SmartReferences => self.mode = Mode::Hint(HintState::new(Purpose::References)),
            Action::Overview => self.mode = Mode::Hint(HintState::new(Purpose::Overview)),
            Action::HintLink => self.mode = Mode::Hint(HintState::new(Purpose::Link)),
            Action::HintForm => self.mode = Mode::Hint(HintState::new(Purpose::Form)),
            Action::DeleteAnnotation => self.mode = Mode::Hint(HintState::new(Purpose::DeleteAnnotation)),
            Action::EditAnnotation => self.mode = Mode::Hint(HintState::new(Purpose::EditAnnotation)),
            Action::ToggleToc => self.open_toc(),
            Action::ShowBookmarks => self.open_bookmarks(),
            Action::ShowAnnotations => self.open_annotations(),
            Action::AddBookmark => {
                self.open_bar(BarKind::Command);
                if let Mode::Bar(bar) = &mut self.mode {
                    bar.field = Field::new("bookmark ".to_owned());
                }
                self.refresh_menu();
            }
            Action::Open => self.choose_file(ctx),
            Action::Protect => self.command_protect(Job::Protect, "", false),
            Action::Unprotect => self.command_protect(Job::Unprotect, "", false),
            Action::Quit => ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close),
            _ => return false,
        }
        true
    }

    fn open_toc(&mut self) {
        // Not "this document has no table of contents" when it couldn't be read.
        if !self.finish_structure() {
            return;
        }
        if self.doc.contents_waiting() {
            self.transient.toc_waiting = true;
            self.say("reading the contents pages");
            return;
        }
        self.open_picker(Picker::Contents);
    }

    /// Reads the printed contents once their text has arrived.
    pub fn pump_contents(&mut self) {
        if self.doc.contents_ready() {
            self.doc.read_contents();
        }
        // They can come long after they were asked for, and then wait for what is being typed.
        let busy = self.holds_load() || matches!(self.mode, Mode::Password(_));
        if self.transient.toc_waiting && !self.doc.contents_waiting() && !busy {
            self.transient.toc_waiting = false;
            self.open_toc();
        }
    }

    /// Runs a mark key.
    pub fn mark_key(&mut self, op: MarkOp, key: char) {
        match op {
            MarkOp::Set => {
                let here = self.view.anchor(&self.doc.layout);
                self.side.marks.insert(key, here);
                self.mark_dirty();
                self.say(format!("mark {key} set"));
            }
            MarkOp::Goto if key == '\'' || key == '`' => self.jump_history(true, 1),
            MarkOp::Goto => match self.side.marks.get(&key).copied() {
                Some(anchor) => self.jump_to(anchor),
                None => self.say(format!("no mark {key}")),
            },
        }
    }

    // Selections, highlights and drawings.

    /// The glyphs the selection covers on each page it touches that `wanted` takes.
    pub fn selection_runs(&self, wanted: impl Fn(usize) -> bool) -> Vec<Run> {
        let Some(selection) = self.selection else { return Vec::new() };
        covered(&self.doc.text, &mut self.layouts.borrow_mut(), selection.start, selection.end, selection.shape, wanted)
    }

    /// The text of the glyphs of `run` as copying and notes take it, a stacked fraction in it inline.
    fn run_lines(&self, run: &Run) -> Option<Lines<'_>> {
        let text = self.doc.text.get(run.page)?.as_deref()?;
        Some(Lines::new(&run.layout, text, run.glyphs(), &self.page_fractions(run.page)))
    }

    /// The stacked fractions on `page`. They are found once, and only when it has lines stacked over one another.
    pub fn page_fractions(&self, page: usize) -> Rc<Vec<crate::fraction::Fraction>> {
        let Some(text) = self.doc.text.get(page).and_then(Option::as_ref) else { return Rc::default() };
        self.fractions.borrow_mut().get(page, text, || {
            let layout = self.layouts.borrow_mut().get(page, text);
            let (Some(info), true) = (self.doc.info.pages.get(page), has_stacked(&layout, text)) else { return Vec::new() };
            let Some(doc) = self.doc.drawing() else { return Vec::new() };
            crate::fraction::fractions(text, &crate::fraction::bars_of_page(doc, info, page))
        })
    }

    /// The number of characters `y` copies for the selection, kept while the selection is the same.
    pub fn copied_chars(&self) -> usize {
        let Some(selection) = self.selection else { return 0 };
        let reflow = self.config.view.copy_reflow;
        let arrived = self.doc.text.iter().filter(|t| t.is_some()).count();
        if let Some((kept, kept_reflow, kept_arrived, n)) = self.copied.get()
            && (kept, kept_reflow, kept_arrived) == (selection, reflow, arrived)
        {
            return n;
        }
        let n = self.copied_selection().chars().count();
        self.copied.set(Some((selection, reflow, arrived, n)));
        n
    }

    /// The selected text as `yank` copies it: as laid out, or reflowed by `copy_reflow`.
    fn copied_selection(&self) -> String {
        let runs = self.selection_runs(|_| true);
        let pages: Vec<Lines> = runs.iter().filter_map(|run| self.run_lines(run)).collect();
        crate::select::copy(&pages, self.config.view.copy_reflow)
    }

    /// Copies the selected text, and says whether there was any.
    fn yank(&mut self, ctx: &egui::Context) -> bool {
        let text = self.copied_selection();
        if text.is_empty() {
            self.clear_selection();
            self.say("nothing selected");
            return false;
        }
        let chars = text.chars().count();
        ctx.copy_text(text);
        self.clear_selection();
        self.say(format!("copied {chars} characters"));
        true
    }

    /// Runs what a key sequence is bound to. A web search takes no count.
    pub fn run_bound(&mut self, ctx: &egui::Context, bound: Bound, count: Option<u32>) {
        match bound {
            Bound::Action(action) => self.run(ctx, action, count),
            Bound::Web(site) => self.web_search(&site),
        }
    }

    /// Searches the selected text on the website `site` of `[web_search]`, in the browser.
    pub fn web_search(&mut self, site: &str) {
        let Some(site_config) = self.config.web_search.get(site) else {
            self.say(format!("no web search \"{site}\""));
            return;
        };
        let text = self.copied_selection();
        let Some(query) = crate::websearch::query(&text) else {
            self.say("nothing selected");
            return;
        };
        let url = crate::websearch::search_url(&site_config.url, &query);
        match launch_uri(&url) {
            Ok(()) => self.say(format!("searching {site} for \"{}\"", crate::websearch::shortened(&query, 40))),
            Err(message) => self.error(message),
        }
    }

    fn current_color(&self) -> [u8; 3] {
        self.config.hotbar.colors[self.color.min(self.config.hotbar.colors.len() - 1)].rgb()
    }

    /// What a mark of each page of `runs` is made of: the page, the rectangles of the text and the text.
    fn run_marks(&self, runs: &[Run]) -> Vec<MarkedText> {
        let mut marks = Vec::new();
        for run in runs {
            let Some((text, lines)) = self.doc.text[run.page].clone().zip(self.run_lines(run).map(|lines| lines.plain().0)) else { continue };
            let rects = run.rects(&text);
            if !rects.is_empty() {
                marks.push((run.page, rects, lines));
            }
        }
        marks
    }

    /// Turns the selection into highlights, underlines or strike-throughs, and says whether there was anything to mark.
    pub fn highlight_selection(&mut self, style: HighlightStyle) -> bool {
        let color = self.current_color();
        let marks = self.run_marks(&self.selection_runs(|_| true));
        self.clear_selection();
        let added = self.new_marks(marks, color, style, "");
        let marked = !added.is_empty();
        self.add_annotations(added);
        marked
    }

    /// Highlights, underlines or strike-throughs of `marks`, with `comment` on the first.
    fn new_marks(&mut self, marks: Vec<MarkedText>, color: [u8; 3], style: HighlightStyle, comment: &str) -> Vec<Annotation> {
        let mut comment = Some(comment.to_owned());
        marks
            .into_iter()
            .map(|(page, rects, text)| Annotation::Highlight {
                id: self.side.take_id(),
                page,
                rects,
                color,
                text,
                comment: comment.take().unwrap_or_default(),
                style,
            })
            .collect()
    }

    /// Opens the comment bar for the selection: on the mark under it if there is one, else on highlights to make when the comment is
    /// entered. What it goes on is settled now, so that nothing done while typing can change it.
    pub fn comment_selection(&mut self) {
        if self.selection.is_none() {
            return self.say("nothing selected");
        }
        let runs = self.selection_runs(|_| true);
        let marks = self.side.annotations.iter().filter_map(|a| match a {
            Annotation::Highlight { id, page, rects, .. } => Some((*id, *page, rects.as_slice())),
            _ => None,
        });
        let under = crate::select::mark_under(&self.doc.text, &runs, marks);
        let new = self.run_marks(&runs);
        let existing = under.and_then(|id| self.side.annotations.iter().find(|a| a.id() == id)).cloned();
        let (entry, text) = match existing {
            Some(Annotation::Highlight { id, page, comment, .. }) => {
                (Entry { kind: EntryKind::Comment, page, at: [0.0; 2], editing: Some(id), merge: false }, comment)
            }
            _ => {
                let Some(page) = new.first().map(|m| m.0) else { return self.say("nothing selected") };
                self.transient.comment_on = Some(NewMarks { color: self.current_color(), marks: new });
                (Entry { kind: EntryKind::Comment, page, at: [0.0; 2], editing: None, merge: false }, String::new())
            }
        };
        self.clear_selection();
        self.open_entry(entry, text);
    }

    /// Puts the comment typed in the bar on the mark it was opened for, or on new highlights; an empty one takes a comment away
    /// and makes no highlight.
    fn comment_done(&mut self, entry: Entry, text: String) {
        let new = self.transient.comment_on.take();
        match (entry.editing, new) {
            (Some(id), _) => self.replace_comment(id, text, entry.merge),
            (None, Some(new)) if !text.is_empty() => {
                let added = self.new_marks(new.marks, new.color, HighlightStyle::Highlight, &text);
                self.add_annotations(added);
            }
            (None, _) => {}
        }
    }

    fn replace_comment(&mut self, id: u64, new: String, merge: bool) {
        let Some(before) = self.side.annotations.iter().find(|a| a.id() == id).cloned() else { return self.say("the mark is gone") };
        let Some(after) = crate::edit::with_comment(&before, &new) else { return };
        self.replace_annotation(before, after, merge);
    }

    /// `deed`, to be kept for `repeat` once it is done to the selection: with visual mode's text object, if that made it.
    fn to_repeat(&self, deed: Deed) -> Repeat {
        let object = match &self.mode {
            Mode::Visual(state) => repeat::object_of(state.grown, self.selection),
            _ => None,
        };
        Repeat { deed, object }
    }

    /// Marks the selection, and keeps that for `repeat` if it marked anything.
    pub fn mark_and_keep(&mut self, style: HighlightStyle) {
        let done = self.to_repeat(Deed::Mark(style));
        if self.highlight_selection(style) {
            self.last_repeat = Some(done);
        }
    }

    /// Copies the selection, and keeps that for `repeat` if there was text.
    fn yank_and_keep(&mut self, ctx: &egui::Context) {
        let done = self.to_repeat(Deed::Copy);
        if self.yank(ctx) {
            self.last_repeat = Some(done);
        }
    }

    /// `repeat`: the last action again, on the selection there is, else on a word picked with hints.
    fn repeat(&mut self, ctx: &egui::Context) {
        match repeat::plan(self.last_repeat, self.selection.is_some()) {
            Plan::Nothing => self.say("nothing to repeat yet"),
            Plan::Selection(deed) => self.redo_deed(ctx, deed),
            Plan::Pick(last) => self.mode = Mode::Hint(HintState::new(Purpose::Repeat(last))),
        }
    }

    fn redo_deed(&mut self, ctx: &egui::Context, deed: Deed) {
        match deed {
            Deed::Mark(style) => {
                self.highlight_selection(style);
            }
            Deed::Copy => {
                self.yank(ctx);
            }
        }
    }

    /// The repeat on the word picked: its text object is applied from a bare caret on the word, else the word is what is selected.
    fn repeat_on_word(&mut self, ctx: &egui::Context, last: Repeat, word: (usize, usize, usize)) {
        self.mode = Mode::Normal;
        let (anchor, caret) = crate::visual::word_ends(&self.doc.text, self.layouts.get_mut(), word, word);
        let selected = match last.object {
            None => Some(Selected { anchor, caret, shape: Shape::Stream }),
            Some((object, count, shape)) => {
                let mut from = |glyph| {
                    let at = Selected { anchor: glyph, caret: glyph, shape };
                    textobj::select(&self.doc.text, self.layouts.get_mut(), at, object, Some(count), None)
                };
                // A bracket may be glued to the word, as in "shown[4]": its last glyph is tried as well.
                match from(anchor).or_else(|why| from(caret).map_err(|_| why)) {
                    Ok(selected) => selected,
                    Err(why) => return self.say(why),
                }
            }
        };
        let Some(to) = selected else { return self.say("nothing selected") };
        self.selection = Some(Selection::new(to.anchor, to.caret, to.shape));
        self.redo_deed(ctx, last.deed);
    }

    /// Marks the selection made in normal mode, or says there is none.
    fn mark_selection(&mut self, style: HighlightStyle) {
        if self.selection.is_none() {
            return self.say("nothing selected");
        }
        self.mark_and_keep(style);
    }

    pub fn commit_stroke(&mut self) {
        let Some((page, points)) = self.transient.stroke.take() else { return };
        let stroke = Annotation::Stroke { id: self.side.take_id(), page, points, color: self.current_color(), width: self.stroke_width };
        self.add_annotations(vec![stroke]);
    }

    fn add_annotations(&mut self, added: Vec<Annotation>) {
        if added.is_empty() {
            return;
        }
        self.side.annotations.extend(added.iter().cloned());
        self.undo.push(Edit::Added(added));
        self.redo.clear();
        self.mark_dirty();
    }

    /// Removes an annotation, as a change `undo` can take back.
    pub fn remove_annotation(&mut self, id: u64) {
        let Some(index) = self.side.annotations.iter().position(|a| a.id() == id) else { return };
        let removed = self.side.annotations.remove(index);
        self.forget_gone_note();
        self.undo.push(Edit::Removed(vec![removed]));
        self.redo.clear();
        self.mark_dirty();
    }

    /// Applies a change, returning its opposite.
    fn apply_edit(&mut self, edit: Edit) -> Edit {
        // The form and hidden changes leave the annotations alone, so they can be taken out.
        let mut annotations = std::mem::take(&mut self.side.annotations);
        let opposite = apply_annotation_edit(&mut annotations, edit, &mut |other| match other {
            Edit::Form(changes) => self.apply_form_edit(changes),
            Edit::Hidden(changes) => self.apply_hidden_edit(changes),
            other => other,
        });
        self.side.annotations = annotations;
        self.forget_gone_note();
        opposite
    }

    /// Unpins the note shown by `F` once it no longer exists.
    fn forget_gone_note(&mut self) {
        if self.transient.shown_own_note.is_some_and(|id| !self.side.annotations.iter().any(|a| a.id() == id)) {
            self.transient.shown_own_note = None;
        }
    }

    fn undo_redo(&mut self, undo: bool) {
        // The pad is modal: undo takes off a stroke and redo does nothing, whatever asked.
        if let Mode::Sign(pad) = &mut self.mode {
            if undo {
                pad.undo_stroke();
            }
            return;
        }
        let source = if undo { &mut self.undo } else { &mut self.redo };
        let Some(edit) = source.pop() else {
            self.say(if undo { "nothing to undo" } else { "nothing to redo" });
            return;
        };
        let opposite = self.apply_edit(edit);
        if undo {
            self.redo.push(opposite)
        } else {
            self.undo.push(opposite)
        }
        self.mark_dirty();
    }

    pub fn set_tool(&mut self, tool: Option<Tool>) {
        if tool.is_some() {
            self.hotbar.tool_picked();
        } else {
            self.hotbar.tool_dropped();
        }
        self.tool = tool;
        self.transient.stroke = None;
    }

    fn pick_tool(&mut self, tool: Tool) {
        // A selection made first is marked at once.
        if let Some(style) = markup_style(tool).filter(|_| self.selection.is_some()) {
            self.highlight_selection(style);
            return;
        }
        self.set_tool(if self.tool == Some(tool) { None } else { Some(tool) });
    }

    /// Takes up the fill & sign tool with `item`.
    pub fn pick_fill(&mut self, item: FillItem) {
        if self.blank {
            self.say("no document open");
            return;
        }
        if self.locked {
            return;
        }
        self.set_tool(Some(Tool::Fill));
        self.fill = item;
        if item == FillItem::Sign && self.signature.is_none() {
            self.mode = Mode::Sign(SignPad::default());
        }
    }

    /// Makes what fill & sign writes, and so the preview of what is being placed, smaller or larger.
    pub fn resize_fill(&mut self, larger: bool) {
        if matches!(&self.mode, Mode::Bar(Bar { kind: BarKind::Entry(Entry { kind: EntryKind::Text, editing: Some(_), .. }), .. })) {
            return self.say("text being edited keeps its own size");
        }
        let (item, page) = self.sizing_target();
        let Some(page_size) = self.doc.layout.page_sizes.get(page).copied() else { return };
        // Never beyond the page's longer side, for items whose box does not grow with the size.
        let fits = |size: f32| size <= page_size[0].max(page_size[1]) && hint::fits_page(self.sizing_extent(item, size), page_size);
        let before = self.fill_size;
        match hint::stepped_size(before, larger, 4.0, fits) {
            Some(size) => {
                let in_field = matches!(&self.mode, Mode::Place(PlaceState { field: Some(_), .. }));
                let limited = in_field && larger && self.sizing_extent(item, size) == self.sizing_extent(item, before);
                if limited {
                    return self.say(format!("size {before}: the signature is as large as its field allows"));
                }
                self.fill_size = size;
                self.say(format!("size {size}"));
            }
            None => self.say(format!("size {}: the largest that fits the page", self.fill_size)),
        }
    }

    /// What the size keys resize now and the page it is on: the item being placed, else the one the fill tool puts.
    fn sizing_target(&self) -> (PlaceItem, usize) {
        match &self.mode {
            Mode::Place(state) => (state.item, state.page),
            Mode::Bar(Bar { kind: BarKind::Entry(entry), .. }) if entry.kind == EntryKind::Text => (PlaceItem::Fill(FillItem::Text), entry.page),
            _ => (PlaceItem::Fill(self.fill), self.view.anchor(&self.doc.layout).page),
        }
    }

    /// The box the thing the size keys resize covers at `size`: for a signature in a field, where the field puts it; for text being
    /// typed, the typed text laid out.
    fn sizing_extent(&self, item: PlaceItem, size: f32) -> [f32; 4] {
        match &self.mode {
            Mode::Place(PlaceState { field: Some(field), .. }) if self.signature.is_some() => {
                self.signature.as_ref().map_or([0.0; 4], |saved| field_sign_extent(saved, field.rect, size))
            }
            Mode::Bar(Bar { kind: BarKind::Entry(entry), field, .. }) if entry.kind == EntryKind::Text && !field.text.trim().is_empty() => {
                let (_, lines) = self.text_layout_sized(entry.page, entry.at, field.text.trim(), size);
                let widest = lines.iter().map(|l| self.text_page_width(l, size)).fold(0.0, f32::max);
                [0.0, 0.0, widest, store::text_height(lines.len(), size)]
            }
            _ => self.place_extent_at(item, size),
        }
    }

    /// Where the preview of `state` is shown, and where Enter places it: the place chosen, moved in from the page edges so the
    /// item fits. The chosen place itself is kept, so growing an item and shrinking it again brings it back.
    pub fn shown_place(&self, state: &PlaceState) -> [f32; 2] {
        match self.doc.layout.page_sizes.get(state.page) {
            Some(size) => hint::shown_place(state.at, self.state_extent(state), *size),
            None => state.at,
        }
    }

    /// Makes the tool's line, or what fill & sign writes, thinner or thicker.
    fn change_width(&mut self, thicker: bool) {
        if self.tool == Some(Tool::Fill) {
            self.resize_fill(thicker);
        } else {
            self.stroke_width = (self.stroke_width + if thicker { 0.5 } else { -0.5 }).clamp(0.5, 20.0);
        }
    }

    fn run_marking(&mut self, action: Action) {
        match action {
            Action::ToolHighlight => self.pick_tool(Tool::Highlight),
            Action::ToolUnderline => self.pick_tool(Tool::Underline),
            Action::ToolStrike => self.pick_tool(Tool::Strike),
            Action::HighlightSelection => self.mark_selection(HighlightStyle::Highlight),
            Action::UnderlineSelection => self.mark_selection(HighlightStyle::Underline),
            Action::StrikeSelection => self.mark_selection(HighlightStyle::StrikeOut),
            Action::CommentSelection => self.comment_selection(),
            Action::ToolDraw => self.pick_tool(Tool::Draw),
            Action::ToolErase => self.pick_tool(Tool::Erase),
            Action::ToolNote => self.pick_tool(Tool::Note),
            Action::ToolFill => self.pick_tool(Tool::Fill),
            Action::FillText => self.pick_fill(FillItem::Text),
            Action::FillDate => self.pick_fill(FillItem::Date),
            Action::FillCheck => self.pick_fill(FillItem::Check),
            Action::FillCross => self.pick_fill(FillItem::Cross),
            Action::FillDot => self.pick_fill(FillItem::Dot),
            Action::FillLine => self.pick_fill(FillItem::Line),
            Action::FillSign => self.pick_fill(FillItem::Sign),
            Action::PlaceNote
            | Action::PlaceText
            | Action::PlaceDate
            | Action::PlaceCheck
            | Action::PlaceCross
            | Action::PlaceDot
            | Action::PlaceLine
            | Action::PlaceSign => self.start_grid(action),
            Action::ToolWidthDown => self.change_width(false),
            Action::ToolWidthUp => self.change_width(true),
            Action::Undo => self.undo_redo(true),
            Action::Redo => self.undo_redo(false),
            _ => {}
        }
    }

    // Notes and fill & sign.

    pub fn open_entry(&mut self, entry: Entry, text: String) {
        let origin = self.view.anchor(&self.doc.layout);
        self.mode = Mode::Bar(Bar { kind: BarKind::Entry(entry), field: Field::new(text), origin, previous: None, menu: None });
    }

    /// Opens a note for editing.
    pub fn edit_note(&mut self, id: u64) {
        let note = self.side.annotations.iter().find(|a| a.id() == id);
        if let Some(Annotation::Note { page, at, text, .. }) = note {
            let entry = Entry { kind: EntryKind::Note, page: *page, at: *at, editing: Some(id), merge: false };
            let text = text.clone();
            self.open_entry(entry, text);
        }
    }

    pub fn date_text(&self) -> String {
        let mut text = String::new();
        // `format` fails on a bad pattern, and `to_string` would panic on that.
        if write!(text, "{}", chrono::Local::now().format(&self.config.hotbar.date_format)).is_err() {
            text = chrono::Local::now().format("%Y-%m-%d").to_string();
        }
        text
    }

    fn add_mark(&mut self, page: usize, at: [f32; 2], mark: MarkKind) {
        let id = self.side.take_id();
        self.add_annotations(vec![Annotation::Mark { id, page, at, size: self.fill_size, mark }]);
    }

    fn add_text(&mut self, page: usize, at: [f32; 2], text: String) {
        let (at, lines) = self.text_layout(page, at, &text);
        let id = self.side.take_id();
        self.add_annotations(vec![Annotation::Text { id, page, at, size: self.fill_size, text, lines }]);
    }

    /// Signs at the place, or asks for a signature first. `signed` is whether the PDF itself has
    /// signed the field.
    pub fn add_signature(&mut self, place: SignPlace, signed: bool) {
        if self.locked {
            return;
        }
        // Without a saved signature its extent is only a guess: the place is kept as it is (also in the pad) and moved in once it is drawn.
        let place = match (place, &self.signature) {
            (SignPlace::At(page, at), Some(_)) => {
                SignPlace::At(page, self.keep_on_page(page, at, self.place_extent(PlaceItem::Fill(FillItem::Sign))))
            }
            (place, _) => place,
        };
        let old = match place {
            SignPlace::Field(page, rect) => store::signature_in(&self.side.annotations, page, rect),
            SignPlace::At(..) => None,
        };
        match sign_choice(signed, self.signature.as_ref(), old, place) {
            SignChoice::Refuse(why) => self.say(why),
            SignChoice::OpenPad(place) => self.mode = Mode::Sign(SignPad { place: Some(place), ..Default::default() }),
            SignChoice::Sign(place) => self.sign_or_preview(place, None),
            SignChoice::Replace(old, place) => self.sign_or_preview(place, Some(old)),
        }
    }

    /// A field's signature is previewed first, to be moved and resized; a point is signed at once.
    fn sign_or_preview(&mut self, place: SignPlace, old: Option<u64>) {
        match place {
            SignPlace::Field(page, rect) => {
                let field = Some(FieldSign { rect, old });
                self.mode = Mode::Place(PlaceState { page, at: [rect[0], rect[3]], item: PlaceItem::Fill(FillItem::Sign), field });
            }
            SignPlace::At(..) => self.sign_now(place, [0.0, 0.0], old),
        }
    }

    /// Signs at the place, its strokes moved by `offset`, swapping the signature `old` if given.
    fn sign_now(&mut self, place: SignPlace, offset: [f32; 2], old: Option<u64>) {
        let (Some(signature), id) = (self.signature.as_ref(), self.side.take_id()) else { return };
        let (page, strokes, width) = sign_strokes(signature, place, self.fill_size, offset);
        let (edit, annotations) = signing(&self.side.annotations, id, page, strokes, width, old);
        self.side.annotations = annotations;
        self.undo.push(edit);
        self.redo.clear();
        self.mark_dirty();
    }

    /// How wide `text` is on the page at the size in hand, as it is drawn on screen and as the export writes it.
    pub fn text_page_width(&self, text: &str, size: f32) -> f32 {
        // Measured large and scaled, so the answer does not depend on the zoom.
        const PROBE: f32 = 16.0;
        // egui has no fonts before its first pass; the Helvetica width alone stands until then.
        let measured = if self.ctx.cumulative_pass_nr() == 0 {
            0.0
        } else {
            self.ctx.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), egui::FontId::proportional(PROBE), egui::Color32::WHITE).size().x)
        };
        store::fitted_width(text, size, measured / PROBE * size)
    }

    /// The top left of the icon of a note put at `at` on `page`, as shown: see `store::note_corner`.
    pub fn note_corner(&self, page: usize, at: [f32; 2]) -> [f32; 2] {
        let size = self.doc.layout.page_sizes.get(page);
        size.map_or(at, |size| store::note_corner(at, self.config.view.note_icon_size, *size))
    }

    /// The box around `a` in page points as it is shown: text as wide as it is drawn on screen (see `Annotation::bounds_with`), a note
    /// with its icon's size.
    pub fn annotation_bounds(&self, a: &Annotation) -> [f32; 4] {
        if let Annotation::Note { page, at, .. } = a {
            let ([x, y], side) = (self.note_corner(*page, *at), self.config.view.note_icon_size);
            return [x, y, x + side, y + side];
        }
        a.bounds_with(|line, size| self.text_page_width(line, size))
    }

    /// Whether the point touches `a`, as it is shown, within `reach`.
    pub fn annotation_hit(&self, a: &Annotation, at: [f32; 2], reach: f32) -> bool {
        if let Annotation::Note { .. } = a {
            return within(self.annotation_bounds(a), at, reach);
        }
        a.hit(at, reach, |line, size| self.text_page_width(line, size))
    }

    /// The icons of the comments on `page`: the id of the highlight and the top left of the icon's box, in page points.
    pub fn comment_icons(&self, page: usize) -> Vec<(u64, [f32; 2])> {
        let Some(size) = self.doc.layout.page_sizes.get(page) else { return Vec::new() };
        store::comment_icons(&self.side.annotations, page, *size, self.config.view.note_icon_size)
    }

    /// The highlight whose comment icon touches the point (page points) within `reach`; the one drawn last of those that do.
    pub fn comment_icon_at(&self, page: usize, at: [f32; 2], reach: f32) -> Option<u64> {
        let touches = |corner: &[f32; 2]| within(store::note_ink(*corner, self.config.view.note_icon_size), at, reach);
        self.comment_icons(page).iter().rfind(|(_, corner)| touches(corner)).map(|(id, _)| *id)
    }

    /// Where `text` put at `at` on `page` starts, and the lines it is in: see `store::text_layout`.
    pub fn text_layout(&self, page: usize, at: [f32; 2], text: &str) -> ([f32; 2], Vec<String>) {
        self.text_layout_sized(page, at, text, self.fill_size)
    }

    /// The size text typed in `entry` is shown and placed at: that of the text annotation being edited, else the fill size.
    pub fn entry_text_size(&self, entry: &Entry) -> f32 {
        let own = entry.editing.and_then(|id| self.side.annotations.iter().find(|a| a.id() == id));
        match own {
            Some(Annotation::Text { size, .. }) => *size,
            _ => self.fill_size,
        }
    }

    /// `text_layout` for text of `size`.
    pub fn text_layout_sized(&self, page: usize, at: [f32; 2], text: &str, size: f32) -> ([f32; 2], Vec<String>) {
        let Some(page_size) = self.doc.layout.page_sizes.get(page) else { return (at, vec![text.to_owned()]) };
        store::text_layout(at, text, size, *page_size, |piece| self.text_page_width(piece, size))
    }

    /// `at` moved so the box `extent` (relative to it) lies on the page.
    fn keep_on_page(&self, page: usize, at: [f32; 2], extent: [f32; 4]) -> [f32; 2] {
        match self.doc.layout.page_sizes.get(page) {
            Some(size) => hint::keep_inside(at, extent, *size),
            None => at,
        }
    }

    /// The box an item covers, relative to the place `place_item` is given for it.
    fn place_extent(&self, item: PlaceItem) -> [f32; 4] {
        self.place_extent_at(item, self.fill_size)
    }

    /// The box the item being placed covers, relative to its chosen place: for a signature in a field, where the field puts it.
    pub fn state_extent(&self, state: &PlaceState) -> [f32; 4] {
        match (state.field, &self.signature) {
            (Some(field), Some(saved)) => field_sign_extent(saved, field.rect, self.fill_size),
            _ => self.place_extent(state.item),
        }
    }

    /// `place_extent` for an item of `size`.
    fn place_extent_at(&self, item: PlaceItem, size: f32) -> [f32; 4] {
        let half = self.config.view.note_icon_size / 2.0;
        if let Some(mark) = item.mark() {
            return store::mark_ink(mark, size);
        }
        match item {
            PlaceItem::Note => store::note_ink([-half, -half], 2.0 * half),
            // Its width is not known until it is typed, and it moves left, then wraps, at the page's edge: room for a wide glyph is kept.
            PlaceItem::Fill(FillItem::Text) => [0.0, -size * 0.6, self.text_page_width("W", size), size * 0.6],
            PlaceItem::Fill(FillItem::Date) => [0.0, -size * 0.6, self.text_page_width(&self.date_text(), size), size * 0.6],
            PlaceItem::Fill(FillItem::Sign) => free_sign_extent(self.signature.as_ref(), size),
            PlaceItem::Fill(_) => [0.0; 4],
        }
    }

    /// Text starts level with the place it was put at, rather than below it.
    pub fn text_top(&self, at: [f32; 2]) -> [f32; 2] {
        [at[0], at[1] - self.fill_size * 0.6]
    }

    fn note_at(&self, page: usize, at: [f32; 2]) -> Option<u64> {
        let is_note = |a: &&Annotation| matches!(a, Annotation::Note { .. }) && a.page() == page && self.annotation_hit(a, at, 0.0);
        self.side.annotations.iter().rfind(is_note).map(Annotation::id)
    }

    /// What the tool in hand does at a place on a page.
    pub fn place_at(&mut self, page: usize, at: [f32; 2]) {
        match (self.tool, self.fill) {
            (Some(Tool::Note), _) => self.place_item(page, at, PlaceItem::Note),
            (Some(Tool::Fill), item) => self.place_item(page, at, PlaceItem::Fill(item)),
            _ => {}
        }
    }

    /// Makes the fill size the largest, up to what it is, at which `item` fits `page`: a size grown on a large page may be too big
    /// for a smaller one. Items whose box does not depend on the size are left alone.
    fn shrink_to_page(&mut self, page: usize, item: PlaceItem) {
        let Some(page_size) = self.doc.layout.page_sizes.get(page).copied() else { return };
        if item == PlaceItem::Note || self.place_extent_at(item, self.fill_size) == [0.0; 4] {
            return;
        }
        let fits = |size: f32| hint::fits_page(self.place_extent_at(item, size), page_size);
        let size = hint::largest_fitting(self.fill_size, 4.0, fits);
        let fitting = fits(size);
        if size < self.fill_size {
            self.fill_size = size;
            self.say(if fitting {
                format!("size {size}: the largest that fits this page")
            } else {
                format!("size {size}: it does not fit this page even at the smallest size")
            });
        }
    }

    /// Puts an item at a place on a page, as a click with its tool would.
    pub fn place_item(&mut self, page: usize, at: [f32; 2], item: PlaceItem) {
        if self.locked {
            return;
        }
        self.shrink_to_page(page, item);
        let kept = |app: &Self| app.keep_on_page(page, at, app.place_extent(item));
        if let Some(mark) = item.mark() {
            return self.add_mark(page, kept(self), mark);
        }
        match item {
            PlaceItem::Note => match self.note_at(page, kept(self)) {
                Some(id) => self.edit_note(id),
                None => {
                    let at = kept(self);
                    let half = self.config.view.note_icon_size / 2.0;
                    let corner = [at[0] - half, at[1] - half];
                    self.open_entry(Entry { kind: EntryKind::Note, page, at: corner, editing: None, merge: false }, String::new());
                }
            },
            PlaceItem::Fill(FillItem::Text) => {
                let at = kept(self);
                let top = self.text_top(at);
                self.open_entry(Entry { kind: EntryKind::Text, page, at: top, editing: None, merge: false }, String::new());
            }
            PlaceItem::Fill(FillItem::Date) => self.add_text(page, self.text_top(kept(self)), self.date_text()),
            PlaceItem::Fill(FillItem::Sign) => self.add_signature(SignPlace::At(page, at), false),
            PlaceItem::Fill(_) => {}
        }
    }

    /// Starts the hints of a grid over the page, for the item `action` places.
    fn start_grid(&mut self, action: Action) {
        if self.locked {
            return;
        }
        let fill = |item| Some(PlaceItem::Fill(item));
        let item = match action {
            Action::PlaceNote => Some(PlaceItem::Note),
            Action::PlaceText => fill(FillItem::Text),
            Action::PlaceDate => fill(FillItem::Date),
            Action::PlaceCheck => fill(FillItem::Check),
            Action::PlaceCross => fill(FillItem::Cross),
            Action::PlaceDot => fill(FillItem::Dot),
            Action::PlaceLine => fill(FillItem::Line),
            Action::PlaceSign => fill(FillItem::Sign),
            _ => None,
        };
        if let Some(item) = item {
            self.mode = Mode::Hint(HintState::new(Purpose::Grid(item)));
        }
    }

    /// Moves the preview of the item being placed one step in a direction.
    pub fn move_preview(&mut self, dir: [f32; 2]) {
        let Mode::Place(state) = &self.mode else { return };
        let Some(size) = self.doc.layout.page_sizes.get(state.page) else { return };
        let dir = hint::page_direction(self.doc.layout.rotation, *size, dir);
        let page_size = *size;
        // Steps start from where the preview is shown, so a press at an edge moves it at once.
        let next = hint::next_place(state.at, self.state_extent(state), page_size, dir, self.config.hints.place_step);
        let Mode::Place(state) = &mut self.mode else { return };
        state.at = next;
        let Mode::Place(state) = &self.mode else { return };
        let (page, at) = (state.page, self.shown_place(state));
        let before = (self.view.x, self.view.y);
        self.view.keep_in_view(&self.doc.layout, page, at, PREVIEW_MARGIN, self.config.view.follow_centred);
        if before != (self.view.x, self.view.y) {
            self.mark_dirty();
        }
    }

    /// Places the item being placed, where its preview is.
    pub fn finish_placing(&mut self) {
        let Mode::Place(state) = &self.mode else { return };
        let placing = placing(*state, self.state_extent(state), self.doc.layout.page_sizes.get(state.page).copied());
        self.mode = Mode::Normal;
        match placing {
            Placing::Sign { place, offset, old } => self.sign_now(place, offset, old),
            Placing::Item { page, at, item } => self.place_item(page, at, item),
        }
    }

    /// Makes what was typed in the bar.
    pub fn entry_done(&mut self, entry: Entry, text: &str) {
        let text = text.trim().to_owned();
        if entry.kind == EntryKind::Comment {
            return self.comment_done(entry, text);
        }
        if text.is_empty() {
            return;
        }
        let Entry { kind, page, at, editing, merge } = entry;
        match (kind, editing) {
            (EntryKind::Note, Some(id)) => self.replace_note(id, text, merge),
            (EntryKind::Note, None) => {
                let (id, color) = (self.side.take_id(), self.current_color());
                self.add_annotations(vec![Annotation::Note { id, page, at, color, text }]);
            }
            (EntryKind::Text, Some(id)) => self.replace_text(id, text, merge),
            (EntryKind::Text, None) => self.add_text(page, at, text),
            (EntryKind::Comment, _) => {}
        }
    }

    fn replace_text(&mut self, id: u64, new: String, merge: bool) {
        let Some(before) = self.side.annotations.iter().find(|a| a.id() == id).cloned() else { return };
        let Some(changed) = crate::edit::with_text(&before, &new) else { return };
        let after = self.relaid_text(changed);
        self.replace_annotation(before, after, merge);
    }

    fn replace_note(&mut self, id: u64, new: String, merge: bool) {
        let Some(before) = self.side.annotations.iter().find(|a| a.id() == id).cloned() else { return };
        let mut after = before.clone();
        if let Annotation::Note { text, .. } = &mut after {
            *text = new;
        }
        self.replace_annotation(before, after, merge);
    }

    /// Puts `after` in place of `before` as one undo step; with `merge`, joined to the step just before if that
    /// one changed the same annotation to `before`.
    fn replace_annotation(&mut self, mut before: Annotation, after: Annotation, merge: bool) {
        let id = after.id();
        if let Some(slot) = self.side.annotations.iter_mut().find(|a| a.id() == id) {
            *slot = after.clone();
        }
        if merge
            && let Some(Edit::Replaced { before: first, after: last }) = self.undo.last()
            && last.id() == id
            && *last == before
        {
            before = first.clone();
            self.undo.pop();
        }
        if before != after {
            self.undo.push(Edit::Replaced { before, after });
            self.redo.clear();
            self.mark_dirty();
        }
    }

    /// Keeps a drawn signature, and signs where it was asked for.
    pub fn sign_done(&mut self, pad: &SignPad) {
        self.mode = Mode::Normal;
        if self.locked {
            return;
        }
        let Some(signature) = store::normalize_signature(&pad.strokes) else {
            self.say("nothing drawn");
            return;
        };
        if let Err(e) = store::save_signature(&store::data_dir(), &signature) {
            self.error(format!("couldn't keep the signature: {e}"));
        }
        self.signature = Some(signature);
        if let Some(place) = pad.place {
            self.add_signature(place, false);
        }
    }

    fn command_export(&mut self, argument: &str, force: bool) {
        if self.blank {
            return self.say("no document open");
        }
        debug_assert!(!self.locked);
        let path = match crate::export::target(&self.doc.source, argument, "export", crate::export::default_path) {
            Ok(path) => path,
            Err(refusal) => return self.say(refusal),
        };
        if let Some(refusal) = crate::export::refusal(self.doc.path(), &path, force, "export") {
            self.say(refusal);
            return;
        }
        let (bytes, pages) = (self.doc.bytes.clone(), &self.doc.info.pages);
        let additions = crate::export::Additions {
            annotations: &self.side.annotations,
            note_side: self.config.view.note_icon_size,
            form: &self.side.form,
            hidden: &self.side.hidden,
        };
        let result = crate::export::export(bytes, self.doc.password(), pages, &additions, &path, force);
        match result {
            Ok(report) => self.say(exported_message(self.side.annotations.len(), report, &path)),
            Err(e) => self.error(format!("export failed: {e}")),
        }
    }

    /// Sends the document, or the pages `argument` names, to the print command on a thread.
    fn command_print(&mut self, ctx: &egui::Context, argument: &str, original: bool) {
        if self.blank {
            return self.say("no document open");
        }
        debug_assert!(!self.locked);
        if self.printing.is_some() {
            return self.say("still sending the last print job");
        }
        let pages = match crate::print::parse_pages(argument, self.doc.info.pages.len()) {
            Ok(pages) => pages,
            Err(refusal) => return self.say(refusal),
        };
        let job = crate::print::Job {
            command: self.config.print_command.clone(),
            pages,
            original,
            name: self.doc.source.name(),
            bytes: self.doc.bytes.clone(),
            password: self.doc.password().map(str::to_owned),
            geometry: self.doc.info.pages.clone(),
            annotations: self.side.annotations.clone(),
            note_side: self.config.view.note_icon_size,
            form: self.side.form.clone(),
            hidden: self.side.hidden.clone(),
        };
        let repaint = ctx.clone();
        let control = Arc::new(crate::print::Control::default());
        let shared = control.clone();
        match Task::spawn(control, Instant::now(), move || job.run(&shared), move || repaint.request_repaint()) {
            Ok(task) => {
                self.printing = Some(task);
                self.say("sending to the printer...");
            }
            Err(e) => self.error(format!("print failed: {e}")),
        }
    }

    /// Says how the print job went, once it has, and returns why when it failed.
    pub fn pump_print(&mut self) -> Option<String> {
        let (_, outcome) = Task::poll(&mut self.printing)?;
        match outcome.unwrap_or_else(|_| Err("print failed: the printing thread stopped".to_owned())) {
            Ok(sent) => {
                let what = sent.pages.map_or_else(String::new, |pages| format!("pages {pages} of "));
                let notes = sent.report.map_or_else(String::new, report_notes);
                self.say(format!("sent {what}{} to the printer{notes}", sent.name));
                None
            }
            Err(e) => {
                self.error(e.clone());
                Some(e)
            }
        }
    }

    /// On quitting: gives a print job a few seconds to be handed over, then stops it, as a command
    /// whose input ends in the middle may print part of the document. Says on standard error when
    /// the job is lost.
    pub fn finish_print(&mut self) {
        self.await_print(std::time::Duration::from_secs(5));
        match &self.printing {
            Some(task) if task.data.cancel() => eprintln!("yavcpdf: stopped the print job: it was still being sent on quitting"),
            // The command has ended, and what it left behind is waited for briefly.
            Some(_) => self.await_print(std::time::Duration::from_secs(2)),
            None => {}
        }
    }

    /// Waits up to `limit` for the print job to end.
    fn await_print(&mut self, limit: std::time::Duration) {
        let began = Instant::now();
        while self.printing.is_some() && began.elapsed() < limit {
            if let Some(why) = self.pump_print() {
                eprintln!("yavcpdf: {why}");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Starts a protected or unprotected copy of the document: asks for what is needed first.
    fn command_protect(&mut self, job: Job, argument: &str, force: bool) {
        if self.blank {
            return self.say("no document open");
        }
        debug_assert!(!self.locked);
        let path = match crate::export::target(&self.doc.source, argument, job.command(), |p| crate::protect::default_path(p, job)) {
            Ok(path) => path,
            Err(refusal) => return self.say(refusal),
        };
        if let Some(refusal) = crate::export::refusal(self.doc.path(), &path, force, job.command()) {
            self.say(refusal);
            return;
        }
        let secured = match crate::protect::security(self.doc.bytes.clone(), self.doc.password()) {
            Ok(secured) => secured,
            Err(e) => {
                self.error(format!("{} failed: {e}", job.command()));
                return;
            }
        };
        match (job, secured) {
            (Job::Unprotect, Security::None) => self.say("not password protected"),
            (Job::Unprotect, Security::Owner) => self.write_copy(job, &path, force, None, ""),
            (_, Security::UserOnly) => self.mode = Mode::Password(PasswordState::owner(self.doc.source.clone(), job, path, force)),
            (Job::Protect, _) => self.mode = Mode::Password(PasswordState::new_password(path, force, None, None)),
        }
    }

    /// Writes the copy at `path`, with `password` as its password when it is protected, and keeps
    /// the annotations and form values of the document for it.
    pub fn write_copy(&mut self, job: Job, path: &Path, force: bool, owner: Option<&str>, password: &str) {
        debug_assert!(!self.locked);
        self.mode = Mode::Normal;
        // The file may have appeared while the passwords were typed.
        if let Some(refusal) = crate::export::refusal(self.doc.path(), path, force, job.command()) {
            self.say(refusal);
            return;
        }
        let (bytes, open) = (self.doc.bytes.clone(), self.doc.password());
        let made = match job {
            Job::Protect => crate::protect::random_seed().and_then(|seed| crate::protect::protect(bytes.clone(), open, owner, password, seed)),
            Job::Unprotect => crate::protect::unprotect(bytes.clone(), open, owner),
        };
        let written = made.and_then(|copy| crate::export::write_atomic(path, &copy, force, self.document_mode()).map(|()| copy));
        let copy = match written {
            Ok(copy) => copy,
            Err(e) => {
                self.error(format!("{} failed: {e}", job.command()));
                return;
            }
        };
        let signed = crate::protect::is_signed(bytes, self.doc.password());
        let side = self.live_side();
        let kept = crate::protect::copy_sidecar(self.locked, &self.store, &copy, path, &side);
        let unkept = kept.err();
        let failed = unkept.is_some();
        let message = copy_message(job, path, signed, unkept);
        if failed {
            self.warn(message);
        } else {
            self.say(message);
        }
    }

    /// The permission bits of the open document, for a copy of it to have as well.
    #[cfg(unix)]
    fn document_mode(&self) -> Option<u32> {
        use std::os::unix::fs::PermissionsExt;
        self.doc.path().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.permissions().mode() & 0o777)
    }

    #[cfg(not(unix))]
    fn document_mode(&self) -> Option<u32> {
        None
    }

    // Smart jump.

    /// Follows a reference, once the text of every page is in.
    /// `from` is the page and the point on it where the reference is written.
    pub fn smart_follow(&mut self, reference: Reference, from: (usize, [f32; 2]), landing: Landing) {
        self.say(format!("looking for {}", reference.describe()));
        self.transient.smart = Some((reference, from, landing));
    }

    /// Looks up the waiting reference if the text has arrived.
    pub fn pump_smart(&mut self) {
        if self.transient.smart.is_none() {
            return;
        }
        let Some(pages) = self.doc.all_lines() else { return };
        let Some((reference, from, landing)) = self.transient.smart.take() else { return };
        let mut places = find_definitions(&reference, pages);
        self.doc.printed.put_first(&reference, from, &mut places);
        if places.is_empty() {
            self.say(format!("nothing found for {}", reference.describe()));
            return;
        }
        self.say(reference.describe());
        self.land_on(&reference, &places, landing);
    }

    /// Goes to the first of `places` (a jump), or lists them (the overview).
    fn land_on(&mut self, reference: &Reference, places: &[(usize, [f32; 2])], landing: Landing) {
        let Some(&(page, point)) = places.first() else { return };
        match landing {
            // At `view.jump_position`, with a jump back to here.
            Landing::Jump => {
                let y = self.doc.layout.shown_dest_y(page, Some(point[0]), Some(point[1]));
                self.jump_to_point(Anchor { page, y, x: self.view.x })
            }
            // Each place is the top of a line, which may be only the start of an entry or a heading, or the number of an equation.
            Landing::Overview => {
                let shown = places.iter().map(|place| self.whole_place(reference, *place)).collect();
                self.open_overview(reference.describe(), shown)
            }
        }
    }

    /// The place in the overview of what `reference` names, with all of it marked. It starts at a point on a page.
    fn whole_place(&self, reference: &Reference, (page, [x, y]): (usize, [f32; 2])) -> (usize, f32, Option<Band>) {
        let found = match reference {
            Reference::Citation(_) => self.entry_at(page, [x, y]),
            Reference::Labelled { kind: Kind::Equation, .. } => self.equation_at(page, [x, y]),
            _ => None,
        };
        found.unwrap_or_else(|| self.spot_place(page, &Spot { x: Some(x), y: Some(y), rect: None }))
    }

    /// The first place the overview shows for a reference written at `from`. Needs the text of every page.
    pub fn reference_place(&self, reference: &Reference, from: (usize, [f32; 2])) -> Option<(usize, f32, Option<Band>)> {
        let mut places = find_definitions(reference, self.doc.all_lines()?);
        self.doc.printed.put_first(reference, from, &mut places);
        places.first().map(|place| self.whole_place(reference, *place))
    }

    /// The first place the overview shows for a link.
    pub fn overview_link_place(&self, index: usize) -> Option<(usize, f32, Option<Band>)> {
        if let Some((_, LinkCheck::Redirect { reference, places })) = self.corrected_link(index) {
            return places.first().map(|place| self.whole_place(&reference, *place));
        }
        self.marked_link_place(index)
    }

    /// The text of a link's page and the glyphs of it whose centres lie inside the link's rectangle, if the text is in.
    fn glyphs_under(&self, link: &Link) -> Option<(&PageText, HashSet<usize>)> {
        let (a, b) = {
            let page = self.doc.info.pages.get(link.page)?;
            (page.user_to_view(link.rect[0], link.rect[1]), page.user_to_view(link.rect[2], link.rect[3]))
        };
        let rect = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
        let text = self.doc.text.get(link.page)?.as_ref()?;
        let inside = |g: &[f32; 4]| {
            let (x, y) = ((g[0] + g[2]) / 2.0, (g[1] + g[3]) / 2.0);
            rect[0] <= x && x < rect[2] && rect[1] <= y && y < rect[3]
        };
        let under = text.glyphs().enumerate().filter(|(_, g)| inside(&g.rect)).map(|(i, _)| i).collect();
        Some((text, under))
    }

    /// Where a link really points when the text under it names something that its destination page lacks but another page has.
    /// Never waits: with any page's text still missing, `None`, and the link is followed as it is.
    fn corrected_link(&self, index: usize) -> Option<(usize, LinkCheck)> {
        let link = self.doc.info.links.get(index)?;
        let LinkTarget::Page(to, _) = &link.target else { return None };
        let (text, under) = self.glyphs_under(link)?;
        // Cheap checks first: the whole text is looked through only for a link that names a reference.
        if under.is_empty() {
            return None;
        }
        let pages = self.doc.all_lines()?;
        let reference = reference_under(&lines_of(text), &under)?;
        if !is_redirectable(&reference) {
            return None;
        }
        match check_link(Some(pages), link.page, &under, *to) {
            LinkCheck::Keep => None,
            fix => Some((*to, fix)),
        }
    }

    /// Follows or lists a link that points at the wrong page, and says so. False when the link is fine.
    fn follow_corrected(&mut self, index: usize, landing: Landing) -> bool {
        let Some((to, LinkCheck::Redirect { reference, places })) = self.corrected_link(index) else { return false };
        self.say(format!("link points to p. {}; going to {} on p. {}", to + 1, reference.describe(), places[0].0 + 1));
        self.land_on(&reference, &places, landing);
        true
    }

    /// Where a link points, if that is a place in the document.
    fn link_place(&self, index: usize) -> Option<(usize, f32, Option<Band>)> {
        let link = self.doc.info.links.get(index)?;
        let LinkTarget::Page(page, dest) = &link.target else { return None };
        let spot = dest_spot(self.doc.info.pages.get(*page)?, *dest);
        if spot.y.is_some() || spot.rect.is_some() {
            return Some(self.spot_place(*page, &spot));
        }
        // A destination that names only a page: mark what the link's text names there, or else nothing.
        Some(self.named_place(link, *page).unwrap_or_else(|| (*page, self.spot_y(*page, &spot), Some(Band::Unmarked))))
    }

    /// The heading on `page` that the text under `link` names, if the text of both pages is in and one clearly matches.
    fn named_place(&self, link: &Link, page: usize) -> Option<(usize, f32, Option<Band>)> {
        let (text, under) = self.glyphs_under(link)?;
        let covered = |line: Line| line.text.chars().zip(&line.glyphs).filter(|(_, g)| under.contains(g)).map(|(c, _)| c).collect::<String>();
        let entry: Vec<String> = lines_of(text).into_iter().map(covered).filter(|l| !l.trim().is_empty()).collect();
        let target = self.doc.text.get(page)?.as_ref()?;
        let boxed = |line: Line| line_box(target, &line).map(|(rect, direction)| (line.text, rect, direction));
        // On the link's own page the text under the link reads as it does, and is not what it names.
        let elsewhere = |line: &Line| page != link.page || !line.glyphs.iter().any(|g| under.contains(g));
        let lines: Vec<_> = lines_of(target).into_iter().filter(elsewhere).filter_map(boxed).collect();
        let (rect, _) = heading_named(&entry, &lines)?;
        Some(self.marked(page, rect))
    }

    /// The footnote a link points to, all its lines on the page, when the link is on a raised mark such as `4` or `∗`. Such a
    /// link can point a little above its footnote, at the end of the one before.
    fn footnote_place(&self, index: usize) -> Option<(usize, f32, Option<Band>)> {
        let link = self.doc.info.links.get(index)?;
        let LinkTarget::Page(page, dest) = &link.target else { return None };
        let y = dest_spot(self.doc.info.pages.get(*page)?, *dest).y?;
        let (text, under) = self.glyphs_under(link)?;
        let line = lines_of(text).into_iter().find(|line| line.glyphs.iter().any(|g| under.contains(g)))?;
        let covered = line.text.chars().zip(&line.glyphs).filter(|(_, g)| under.contains(g));
        let mark: String = covered.map(|(c, _)| c).filter(|c| !c.is_whitespace()).collect();
        let is_number = mark.len() <= 3 && mark.chars().all(|c| c.is_ascii_digit());
        if mark.is_empty() || !(is_number || mark.chars().all(is_mark)) {
            return None;
        }
        let height = |g: &usize| text.glyph(*g).map_or(0.0, |g| g.rect[3] - g.rect[1]);
        let tallest = |heights: &mut dyn Iterator<Item = f32>| heights.fold(0.0, f32::max);
        // A page number in a table of contents is as large as the rest of its line.
        if tallest(&mut under.iter().map(height)) > 0.85 * tallest(&mut line.glyphs.iter().map(height)) {
            return None;
        }
        let pieces = pieces(self.doc.text.get(*page)?.as_ref()?);
        Some(self.marked(*page, footnote_block(&pieces, &mark, y)?))
    }

    /// The caption of the figure, table, algorithm or listing a link's text names, all its lines, if it is on the page the
    /// link points to. Needs the text of those two pages only.
    fn caption_place(&self, index: usize) -> Option<(usize, f32, Option<Band>)> {
        let link = self.doc.info.links.get(index)?;
        let LinkTarget::Page(page, _) = &link.target else { return None };
        let (text, under) = self.glyphs_under(link)?;
        let reference = reference_under(&lines_of(text), &under)?;
        // The band is over the caption's own box: snapping to its corner again can take an overlapping line above.
        let text = self.doc.text.get(*page)?.as_ref()?;
        let lines = lines_of(text);
        let line = caption_on(&reference, &lines)?;
        let (rect, _) = line_box(text, line)?;
        let pieces = pieces(text);
        let whole = pieces.iter().find(|p| p.rect == rect && p.text == line.text).map_or(rect, |first| caption_block(&pieces, first));
        Some(self.marked(*page, whole))
    }

    /// The theorem, lemma, definition or the like a link's text names, up to the end of its first sentence, if it is close to
    /// the spot the link points at, or anywhere on the page when the link names only that. Needs the text of those two pages only.
    fn statement_place(&self, index: usize) -> Option<(usize, f32, Option<Band>)> {
        let link = self.doc.info.links.get(index)?;
        let LinkTarget::Page(page, dest) = &link.target else { return None };
        let (text, under) = self.glyphs_under(link)?;
        let reference = reference_under(&lines_of(text), &under)?;
        let spot = dest_spot(self.doc.info.pages.get(*page)?, *dest);
        let text = self.doc.text.get(*page)?.as_ref()?;
        // On the link's own page, the line with the link itself is not what it names.
        let elsewhere = |line: &Line| *page != link.page || !line.glyphs.iter().any(|g| under.contains(g));
        let lines: Vec<Line> = lines_of(text).into_iter().filter(elsewhere).collect();
        let boxes = statements_on(&reference, &lines).into_iter().filter_map(|line| line_box(text, line)).map(|(rect, _)| rect);
        let off = |rect: &[f32; 4]| spot.y.map_or(0.0, |y| (rect[1] - y).abs());
        // As far as a spot snaps to a line below it.
        let near = boxes.filter(|rect| off(rect) <= 3.0 * (rect[3] - rect[1]));
        let rect = near.min_by(|a, b| off(a).total_cmp(&off(b)))?;
        let pieces = pieces(text);
        let whole = pieces.iter().find(|p| p.rect == rect).map_or(rect, |first| sentence_block(&pieces, first));
        Some(self.marked(*page, whole))
    }

    /// The page, and the point on it, of the first line of the bibliography entry a link's text cites, if it is on the page the
    /// link points to: the spot such a link gives can be more than a line above its entry. Needs the text of those two pages only.
    fn cited_line(&self, index: usize) -> Option<(usize, [f32; 2])> {
        self.named_line(index, entry_on)
    }

    /// The page a link points to, and the point on it of the line `find` picks there for the reference in the link's text.
    fn named_line(&self, index: usize, find: impl for<'a> Fn(&Reference, &'a [Line]) -> Option<&'a Line>) -> Option<(usize, [f32; 2])> {
        let link = self.doc.info.links.get(index)?;
        let LinkTarget::Page(page, _) = &link.target else { return None };
        let (text, under) = self.glyphs_under(link)?;
        let reference = reference_under(&lines_of(text), &under)?;
        let text = self.doc.text.get(*page)?.as_ref()?;
        // On the link's own page, the line with the link itself is not what it names.
        let elsewhere = |line: &Line| *page != link.page || !line.glyphs.iter().any(|g| under.contains(g));
        let lines: Vec<Line> = lines_of(text).into_iter().filter(elsewhere).collect();
        let line = find(&reference, &lines)?;
        Some((*page, [line.x, line.y]))
    }

    /// The bibliography entry whose first line is at the point `at` of `page`, all of it that is on the page. One written down
    /// the page has only its first line marked.
    fn entry_at(&self, page: usize, at: [f32; 2]) -> Option<(usize, f32, Option<Band>)> {
        let text = self.doc.text.get(page)?.as_ref()?;
        let lines = lines_of(text);
        let first = lines.iter().position(|line| [line.x, line.y] == at)?;
        let (rect, direction) = line_box(text, &lines[first])?;
        let rect = if direction == [1.0, 0.0] {
            entry_box(lines[first..].iter().filter_map(|line| Some((line.text.as_str(), line_box(text, line)?.0))))?
        } else {
            rect
        };
        Some(self.marked(page, rect))
    }

    /// The place of the text in `rect` on `page`, marked.
    fn marked(&self, page: usize, rect: [f32; 4]) -> (usize, f32, Option<Band>) {
        let (y, band) = text_place(&self.doc.layout, page, rect);
        (page, y, Some(band))
    }

    /// The equation a link's text names by its number, if it is on the page the link points to. `None` if the link points at
    /// the item of a list with that number instead. Needs the text of those two pages only.
    fn linked_equation(&self, index: usize) -> Option<(usize, f32, Option<Band>)> {
        let LinkTarget::Page(page, dest) = &self.doc.info.links.get(index)?.target else { return None };
        let spot = self.doc.info.pages.get(*page).map(|info| dest_spot(info, *dest))?;
        let target = self.spot_line(*page, &spot);
        let text = self.doc.text.get(*page)?.as_ref()?;
        let item = lines_of(text).into_iter().find(|line| target.is_some() && line_box(text, line).map(|(rect, _)| rect) == target);
        let (page, at) = self.named_line(index, |reference, lines| {
            let line = equation_on(reference, lines)?;
            let is_item = item.as_ref().is_some_and(|item| item.text != line.text && numbers_item(reference, &item.text));
            (!is_item).then_some(line)
        })?;
        self.equation_at(page, at)
    }

    /// What starts with the number a link's text names, such as `2.17`, close to the spot the link points at. A spot at the
    /// foot of a page can be for what starts the next one. Needs the text of those pages only.
    fn numbered_place(&self, index: usize) -> Option<(usize, f32, Option<Band>)> {
        let link = self.doc.info.links.get(index)?;
        let LinkTarget::Page(page, dest) = &link.target else { return None };
        let y = dest_spot(self.doc.info.pages.get(*page)?, *dest).y?;
        let (text, under) = self.glyphs_under(link)?;
        let linked: Vec<Line> = lines_of(text).into_iter().filter(|line| line.glyphs.iter().any(|g| under.contains(g))).collect();
        let covered = |line: &Line| line.text.chars().zip(&line.glyphs).filter(|(_, g)| under.contains(g)).map(|(c, _)| c).collect::<String>();
        let covered = linked.iter().map(covered).collect::<Vec<_>>().join(" ");
        let number = dotted_number(&covered)?;
        let pieces_on = |page: usize| Some(pieces(self.doc.text.get(page)?.as_ref()?));
        let mut here = pieces_on(*page)?;
        if *page == link.page {
            // The line with the link itself is not what it names.
            let own: Vec<[f32; 4]> = linked.iter().filter_map(|line| line_box(text, line)).map(|(rect, _)| rect).collect();
            here.retain(|p| !own.contains(&p.rect));
        }
        if let Some(rect) = numbered_near(&here, number, y) {
            return Some(self.marked(*page, rect));
        }
        let rect = numbered_after(&here, &pieces_on(page + 1)?, number, y)?;
        Some(self.marked(page + 1, rect))
    }

    /// The equation whose number is in the line at the point `at` of `page`, all its parts.
    fn equation_at(&self, page: usize, at: [f32; 2]) -> Option<(usize, f32, Option<Band>)> {
        let text = self.doc.text.get(page)?.as_ref()?;
        let line = lines_of(text).into_iter().find(|line| [line.x, line.y] == at)?;
        let (rect, _) = line_box(text, &line)?;
        let pieces = pieces(text);
        let whole = pieces.iter().find(|p| p.rect == rect && p.text == line.text).map_or(rect, |number| equation_block(&pieces, number));
        Some(self.marked(page, whole))
    }

    /// Where a destination lands: its y as shown, at the top of the line of text it points at when the page's text is loaded.
    fn spot_y(&self, page: usize, spot: &Spot) -> f32 {
        match self.spot_line(page, spot) {
            Some(rect) => self.marked(page, rect).1,
            None => self.doc.layout.shown_spot_y(page, spot.x, spot.y, spot.rect),
        }
    }

    /// The box of the line a destination snaps to, if the page's text is loaded and it does.
    fn spot_line(&self, page: usize, spot: &Spot) -> Option<[f32; 4]> {
        let (Some(y), None) = (spot.y, spot.rect) else { return None };
        let lines = line_boxes(self.doc.text.get(page)?.as_ref()?);
        snap_line(&lines, spot.x, y).map(|i| lines[i].0)
    }

    /// The text a destination points at, marked: the line it snaps to or else the next one below it, and the rest of the
    /// heading, caption or equation that line is part of. Unlike a jump, which shows the blank space a chapter's link often points at.
    fn spot_place(&self, page: usize, spot: &Spot) -> (usize, f32, Option<Band>) {
        let pieces = self.doc.text.get(page).and_then(|t| t.as_ref()).map(|t| pieces(t)).unwrap_or_default();
        let line = self.spot_line(page, spot);
        let caption = spot.y.filter(|_| spot.rect.is_none()).and_then(|y| caption_around(&pieces, line, spot.x, y));
        if let Some(caption) = caption {
            return self.marked(page, caption);
        }
        let first = match (line, spot.rect) {
            (Some(rect), _) => pieces.iter().find(|p| p.rect == rect),
            (None, Some([x0, y0, x1, y1])) => {
                let inside = pieces.iter().filter(|p| p.rect[0] < x1 && p.rect[2] > x0 && p.rect[1] < y1 && p.rect[3] > y0);
                inside.filter(|p| !p.text.trim().is_empty()).min_by(|a, b| a.rect[1].total_cmp(&b.rect[1]))
            }
            (None, None) => spot.y.and_then(|y| next_below(&pieces, y)),
        };
        match first.map(|first| block_at(&pieces, first)).or(line) {
            Some(rect) => self.marked(page, rect),
            // The blank space at the foot of a page of text. A page with no text to mark, or none yet, gets a strip.
            None => (page, self.spot_y(page, spot), (!pieces.is_empty()).then_some(Band::Unmarked)),
        }
    }

    /// Shows where a link points in the overview.
    fn overview_link(&mut self, index: usize) {
        if self.follow_corrected(index, Landing::Overview) {
            return;
        }
        match self.marked_link_place(index) {
            Some(place) => self.open_overview("link".to_owned(), vec![place]),
            None => self.say("this link doesn't lead to a place in the document"),
        }
    }

    /// The place a link points to, with what it names there marked.
    fn marked_link_place(&self, index: usize) -> Option<(usize, f32, Option<Band>)> {
        self.caption_place(index)
            .or_else(|| self.statement_place(index))
            .or_else(|| self.cited_line(index).and_then(|(page, at)| self.entry_at(page, at)))
            .or_else(|| self.linked_equation(index))
            .or_else(|| self.numbered_place(index))
            .or_else(|| self.footnote_place(index))
            .or_else(|| self.link_place(index))
    }

    /// What a middle or right click does: follows a link, or else the reference written there.
    pub fn follow_at(&mut self, ctx: &egui::Context, p: Pos2, landing: Landing) {
        let Some((page, at)) = self.view.page_under(&self.doc.layout, p) else { return };
        // A link not read yet would fall through to the reference written under it.
        self.finish_structure();
        if let Some(link) = self.link_at(page, at) {
            match landing {
                Landing::Jump => self.follow_link(ctx, link),
                Landing::Overview => self.overview_link(link),
            }
            return;
        }
        let Some(text) = self.doc.text.get(page).and_then(|t| t.clone()) else { return };
        let glyph = text.nearest(at[0], at[1]).filter(|g| text.glyph(*g).is_some_and(|g| touches(g.rect, at)));
        let Some(glyph) = glyph else {
            self.say("no reference here");
            return;
        };
        let lines = lines_of(&text);
        let found = lines.iter().find_map(|line| {
            let at = line.glyphs.iter().position(|g| *g == glyph)?;
            references_in(&line.text).into_iter().find(|f| f.range.contains(&at))
        });
        match found {
            Some(found) => self.smart_follow(found.reference, (page, at), landing),
            None => self.say("no reference here"),
        }
    }

    // Portals.

    /// The portal nearest the middle of the view, and which of its ends is near, if one is within a screen of it.
    pub fn closest_portal(&self) -> Option<(&Portal, End)> {
        let span = self.view.rect.height() / self.view.zoom;
        nearest_portal(&self.side.portals, &self.doc.layout.tops, self.view.y + span / 2.0, span)
    }

    /// Why no portal is at hand: none made yet, or none near.
    fn no_portal(&mut self) {
        self.say(if self.side.portals.is_empty() { "no portals" } else { "no portal here" });
    }

    /// The middle of the view: where a portal starts, and where it ends.
    pub(crate) fn portal_anchor(&self) -> Anchor {
        let layout = &self.doc.layout;
        let middle = self.view.y + self.view.rect.height() / self.view.zoom / 2.0;
        let page = layout.page_near(middle.max(0.0), self.view.x, self.view.rect.width() / self.view.zoom);
        Anchor { page, y: middle - layout.tops[page], x: self.view.x }
    }

    /// The first press starts a portal here; the second ends it at the place reached, and goes
    /// back to the source with the target showing beside it.
    fn portal_key(&mut self) {
        let Some(pending) = self.transient.pending_portal.take() else {
            let source = self.portal_anchor();
            self.transient.pending_portal = Some(PendingPortal { source, replacing: None });
            return;
        };
        let target = self.portal_anchor();
        self.end_portal(pending, target, None);
    }

    /// `p` in block mode: the block is the end of the portal being made, or, with none, the portal starts at the middle of the block.
    pub(crate) fn portal_from_block(&mut self) {
        let Mode::Block(block) = &self.mode else { return };
        let (page, rect) = (block.page, block.rect());
        self.mode = Mode::Normal;
        let middle = self.doc.layout.rect_anchor(page, rect);
        // A box with no size, two corners at one point, is that point.
        let sized = (rect[2] - rect[0]).min(rect[3] - rect[1]) >= MIN_PORTAL_BOX;
        let Some(pending) = self.transient.pending_portal.take() else {
            // It starts at the middle of the box.
            self.transient.pending_portal = Some(PendingPortal { source: middle, replacing: None });
            self.say("portal started at the box: go to the target, press p");
            return;
        };
        self.end_portal(pending, middle, sized.then_some(rect));
    }

    /// Ends the portal being made at `target`, a point or the middle of the box `target_rect`, and goes back to its source with
    /// the target showing beside it.
    pub(crate) fn end_portal(&mut self, pending: PendingPortal, target: Anchor, target_rect: Option<[f32; 4]>) {
        match pending.replacing.and_then(|id| self.side.portals.iter_mut().find(|p| p.id == id)) {
            Some(portal) => (portal.target, portal.target_rect) = (target, target_rect),
            None => {
                let id = self.side.take_id();
                self.side.portals.push(Portal { id, source: pending.source, target, target_rect });
            }
        }
        self.view.go_to(&self.doc.layout, top_of_view(self, pending.source));
        self.portal_window = true;
        self.mark_dirty();
        self.say("portal made");
    }

    fn run_portal(&mut self, action: Action) {
        match action {
            Action::Portal => self.portal_key(),
            // From a source, go to the target; from a target, back to the source. A point lands at `view.jump_position`, as a
            // link's target does; a box in the middle, so it shows whole.
            Action::GotoPortal => {
                match self.closest_portal().map(|(p, end)| if end == End::Source { (p.target, p.target_rect.is_some()) } else { (p.source, false) }) {
                    Some((there, true)) => self.jump_to(top_of_view(self, there)),
                    Some((there, false)) => self.jump_to_point(there),
                    None => self.no_portal(),
                }
            }
            Action::DeletePortal => match self.closest_portal().map(|(p, _)| p.id) {
                Some(id) => {
                    self.side.portals.retain(|p| p.id != id);
                    self.mark_dirty();
                    self.say("portal deleted");
                }
                None => self.no_portal(),
            },
            // From either end the target is re-aimed from the current view; the source stays.
            Action::EditPortal => match self.closest_portal().map(|(p, _)| p.clone()) {
                Some(portal) => {
                    self.transient.pending_portal = Some(PendingPortal { source: portal.source, replacing: Some(portal.id) });
                    let top = top_of_view(self, portal.target);
                    self.view.go_to(&self.doc.layout, top);
                }
                None => self.no_portal(),
            },
            Action::TogglePortalWindow => {
                if self.blank {
                    self.portal_window = false;
                    self.say("no document open");
                    return;
                }
                self.portal_window = !self.portal_window;
                if self.portal_window && self.side.portals.is_empty() {
                    self.say("no portals yet: press p, go to the target, press p");
                }
            }
            _ => {}
        }
    }

    fn run_toggle(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::ToggleStatusbar => self.statusbar_visible = !self.statusbar_visible,
            Action::ToggleHotbar => self.hotbar.toggle(self.tool.is_some()),
            Action::ToggleTheme => self.next_theme(),
            Action::SwapTheme => self.swap_theme(),
            Action::ToggleLinks => self.links_shown = !self.links_shown,
            Action::ToggleFields => self.fields_shown = !self.fields_shown,
            Action::ToggleFullscreen => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            Action::TogglePresentation => self.toggle_presentation(ctx),
            Action::Reload => {
                let Some(path) = self.doc.path().map(Path::to_owned) else {
                    return self.say("a document read from standard input can't be reloaded");
                };
                self.open(ctx, &path, After::Reload);
            }
            Action::Yank => self.yank_and_keep(ctx),
            Action::Repeat => self.repeat(ctx),
            _ => {}
        }
    }

    fn set_theme(&mut self, name: &str) {
        self.config.theme = name.to_owned();
        self.doc.apply_theme(&self.render_theme());
        self.reset_rendering();
    }

    fn swap_theme(&mut self) {
        match self.config.swap_target().map(str::to_owned) {
            Ok(name) => {
                self.set_theme(&name);
                self.say(format!("theme {name}"));
            }
            Err(e) => self.error(e),
        }
    }

    fn next_theme(&mut self) {
        let names: Vec<String> = self.config.themes.keys().cloned().collect();
        let at = names.iter().position(|n| *n == self.config.theme).unwrap_or(0);
        let next = names[(at + 1) % names.len()].clone();
        self.set_theme(&next);
        self.say(format!("theme {next}"));
    }

    // Hints.

    /// What hints are shown on, in page points: the current page only, and the part of it showing.
    fn visible_areas(&self) -> Vec<(usize, [f32; 4])> {
        let (page, area) = self.view.current_area(&self.doc.layout);
        if area[2] <= area[0] || area[3] <= area[1] { Vec::new() } else { vec![(page, area)] }
    }

    fn grid_targets(&self, areas: &[(usize, [f32; 4])]) -> Vec<Target> {
        let size = self.config.hints.grid_size;
        areas.iter().flat_map(|(page, area)| hint::grid_targets(*page, *area, size)).collect()
    }

    fn link_targets(&self, areas: &[(usize, [f32; 4])]) -> Vec<Target> {
        let info = &self.doc.info;
        let mut out = Vec::new();
        for (index, link) in info.links.iter().enumerate() {
            let Some((_, area)) = areas.iter().find(|(page, _)| *page == link.page) else { continue };
            let Some(page) = info.pages.get(link.page) else { continue };
            let (a, b) = (page.user_to_view(link.rect[0], link.rect[1]), page.user_to_view(link.rect[2], link.rect[3]));
            let rect = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
            if hint::intersects(rect, *area) {
                out.push(Target { label: String::new(), page: link.page, rect, kind: TargetKind::Link(index) });
            }
        }
        let notes =
            self.doc.notes.iter().enumerate().filter(|(_, n)| areas.iter().any(|(page, area)| *page == n.page && hint::intersects(n.rect, *area)));
        out.extend(notes.map(|(index, n)| Target { label: String::new(), page: n.page, rect: n.rect, kind: TargetKind::PdfNote(index) }));
        out.extend(self.annotation_targets(areas).into_iter().filter_map(|t| self.own_note_target(t, areas)));
        out
    }

    /// The target again as a pinnable note, if the annotation it names is a sticky note or a markup with a comment.
    fn own_note_target(&self, target: Target, areas: &[(usize, [f32; 4])]) -> Option<Target> {
        let TargetKind::Annotation(id) = target.kind else { return None };
        let own = self.side.annotations.iter().find(|a| a.id() == id)?;
        match own {
            Annotation::Note { .. } => Some(Target { kind: TargetKind::Note(id), ..target }),
            // A comment is labelled at its icon, when that is in view.
            Annotation::Highlight { .. } => {
                let (_, corner) = self.comment_icons(target.page).into_iter().find(|(icon, _)| *icon == id)?;
                let shown = |rect: [f32; 4]| areas.iter().any(|(page, area)| *page == target.page && hint::intersects(rect, *area));
                let icon = store::note_ink(corner, self.config.view.note_icon_size);
                // The icon if it is in view, else the markup, else nothing to label.
                let rect = if shown(icon) { icon } else { Some(target.rect).filter(|r| shown(*r))? };
                Some(Target { kind: TargetKind::Note(id), rect, ..target })
            }
            _ => None,
        }
    }

    fn annotation_targets(&self, areas: &[(usize, [f32; 4])]) -> Vec<Target> {
        let shown = |a: &&Annotation| areas.iter().any(|(page, area)| *page == a.page() && hint::intersects(self.annotation_bounds(a), *area));
        let target =
            |a: &Annotation| Target { label: String::new(), page: a.page(), rect: self.annotation_bounds(a), kind: TargetKind::Annotation(a.id()) };
        self.side.annotations.iter().filter(shown).map(target).collect()
    }

    fn word_targets(&self, areas: &[(usize, [f32; 4])]) -> Vec<Target> {
        let text_of = |&(page, area): &(usize, [f32; 4])| self.doc.text[page].as_ref().map(|t| hint::word_targets(t, page, area));
        areas.iter().filter_map(text_of).flatten().collect()
    }

    /// The lines of the text in view, to start line-wise visual mode on one.
    fn line_targets(&self, areas: &[(usize, [f32; 4])]) -> Vec<Target> {
        let text_of = |&(page, area): &(usize, [f32; 4])| self.doc.text[page].as_ref().map(|t| crate::visual::line_targets(t, page, area));
        areas.iter().filter_map(text_of).flatten().collect()
    }

    /// Where a tool can put things: by the words, and on the notes it can edit.
    fn place_targets(&self, areas: &[(usize, [f32; 4])]) -> Vec<Target> {
        let mut targets = self.word_targets(areas);
        if self.tool == Some(Tool::Note) {
            let notes = self.annotation_targets(areas).into_iter();
            let is_note = |t: &Target| matches!(t.kind, TargetKind::Annotation(id) if self.side.annotations.iter().any(|a| a.id() == id && matches!(a, Annotation::Note { .. })));
            targets.extend(notes.filter(is_note));
        }
        targets
    }

    /// The references written on the current page, and the links to places in the document. A
    /// reference that is a link already goes by the link, which needs no guessing.
    fn smart_targets(&self, areas: &[(usize, [f32; 4])]) -> (Vec<Target>, Vec<Reference>) {
        let is_internal =
            |t: &Target| matches!(t.kind, TargetKind::Link(i) if matches!(self.doc.info.links.get(i).map(|l| &l.target), Some(LinkTarget::Page(..))));
        let mut targets: Vec<Target> = self.link_targets(areas).into_iter().filter(is_internal).collect();
        let links = targets.clone();
        let mut references = Vec::new();
        let labelled = self.labelled_equations();
        for (page, area) in areas {
            let Some(text) = self.doc.text[*page].as_ref() else { continue };
            for line in lines_of(text) {
                for found in references_in(&line.text) {
                    if labelled.is_some_and(|set| is_unlabelled_number(&line.text, &found, set)) {
                        continue;
                    }
                    let Some(rect) = span_rect(text, &line, found.range.clone()) else { continue };
                    if hint::intersects(rect, *area) && !links.iter().any(|l| l.page == *page && hint::intersects(l.rect, rect)) {
                        targets.push(Target { label: String::new(), page: *page, rect, kind: TargetKind::Reference(references.len()) });
                        references.push(found.reference);
                    }
                }
            }
        }
        (targets, references)
    }

    /// The equation numbers the document labels, once the text of every page is in. Never waited for: until then (or when the
    /// text is not read ahead) a bare `(N)` is hinted as it is.
    fn labelled_equations(&self) -> Option<&std::collections::HashSet<String>> {
        self.doc.text.iter().all(Option::is_some).then_some(&self.doc.equations)
    }

    /// The captions, headings, equation numbers and bibliography entries on the current page, which
    /// need the text of every page to be told from the bibliography's entries, and the references
    /// written on it, so that the places referring to "see [3.5]" are listed from where it is read.
    fn definition_targets(&self, areas: &[(usize, [f32; 4])]) -> (Vec<Target>, Vec<Reference>) {
        let (mut targets, mut references) = (Vec::new(), Vec::new());
        let Some(pages) = self.doc.all_lines() else { return (targets, references) };
        let seen = mentioned(pages, &self.doc.written);
        let labelled = self.labelled_equations();
        for (page, area) in areas {
            let Some(text) = self.doc.text[*page].as_ref() else { continue };
            let mut defined = Vec::new();
            for definition in definitions_on(pages, *page) {
                let Some(rect) = pages[*page].get(definition.line).and_then(|line| span_rect(text, line, definition.range.clone())) else { continue };
                defined.push(rect);
                if hint::intersects(rect, *area) && seen.contains(&definition.reference) {
                    targets.push(Target { label: String::new(), page: *page, rect, kind: TargetKind::Reference(references.len()) });
                    references.push(definition.reference);
                }
            }
            for Written { line, found } in &self.doc.written[*page] {
                let line = &pages[*page][*line];
                if labelled.is_some_and(|set| is_unlabelled_number(&line.text, found, set)) {
                    continue;
                }
                let Some(rect) = span_rect(text, line, found.range.clone()) else { continue };
                if hint::intersects(rect, *area) && !defined.iter().any(|d| hint::intersects(*d, rect)) {
                    targets.push(Target { label: String::new(), page: *page, rect, kind: TargetKind::Reference(references.len()) });
                    references.push(found.reference.clone());
                }
            }
        }
        targets.sort_by(|a, b| (a.page, a.rect[1], a.rect[0]).partial_cmp(&(b.page, b.rect[1], b.rect[0])).unwrap_or(std::cmp::Ordering::Equal));
        (targets, references)
    }

    /// Shows every place that refers to `reference` as a set to step through with `n` and `N`, and
    /// goes to the first one after here.
    fn list_references(&mut self, reference: &Reference) {
        // The labels were shown once every page's text was in, and it stays.
        let Some(pages) = self.doc.all_lines() else { return };
        let matches: Vec<Match> = places_of(pages, &self.doc.written, reference)
            .into_iter()
            .filter_map(|m| {
                let line = pages.get(m.page)?.get(m.line)?;
                let rect = span_rect(self.doc.text.get(m.page)?.as_ref()?, line, m.range.clone())?;
                let start = *line.glyphs.get(m.range.start)?;
                let end = line.glyphs.get(m.range.end.checked_sub(1)?)? + 1;
                Some(Match { page: m.page, start, end, rects: vec![rect] })
            })
            .collect();
        let here = self.view.anchor(&self.doc.layout);
        let mut search = Search::references(reference.describe(), matches, self.doc.layout.len(), (here.page, here.y));
        let (first, status) = {
            let layout = &self.doc.layout;
            let shown = crate::search::shown_top_left(layout);
            let place = (layout.rotation != 0).then_some(&shown as _);
            let first = search.resolve_jump(place).and_then(|m| Some((m.page, *m.rects.first()?)));
            let first = first.map(|(page, rect)| (page, layout.shown_dest_y(page, Some(rect[0]), Some(rect[1]))));
            (first, search.status(place))
        };
        self.search = Some(search);
        self.say(status);
        if let Some((page, y)) = first {
            self.jump_to_point(Anchor { page, y, x: self.view.x });
        }
    }

    /// Labels the targets once what they need has arrived. Esc ends the wait, and with it the reading of the pages.
    pub fn prepare_hints(&mut self) {
        let Mode::Hint(state) = &self.mode else { return };
        if state.ready {
            return;
        }
        let purpose = state.purpose;
        let areas = self.visible_areas();
        let needs_text = purpose.needs_text();
        // The form is read in the background: the labels wait for it.
        if (purpose == Purpose::Form && !self.doc.form.ready) || needs_text && areas.iter().any(|(page, _)| self.doc.text[*page].is_none())
            // Telling a bibliography's entries apart takes the text of every page.
            || purpose == Purpose::References && self.doc.text.iter().any(Option::is_none)
        {
            if purpose == Purpose::References {
                self.say(READING_TEXT);
            }
            return;
        }
        if self.message() == READING_TEXT {
            self.message = None;
        }
        let read = !matches!(purpose, Purpose::Link | Purpose::Smart | Purpose::Overview) || self.finish_structure();
        let targets = match purpose {
            Purpose::Select | Purpose::Visual | Purpose::VisualCaret | Purpose::Repeat(_) => self.word_targets(&areas),
            Purpose::VisualLine => self.line_targets(&areas),
            Purpose::Place => self.place_targets(&areas),
            Purpose::Grid(_) | Purpose::Block => self.grid_targets(&areas),
            Purpose::Link => self.link_targets(&areas),
            Purpose::Form => self.form_targets(&areas),
            Purpose::DeleteAnnotation | Purpose::EditAnnotation => self.annotation_targets(&areas),
            Purpose::Smart | Purpose::Overview | Purpose::References => {
                let (targets, references) = if purpose == Purpose::References { self.definition_targets(&areas) } else { self.smart_targets(&areas) };
                self.hint_references = references;
                targets
            }
        };
        if targets.is_empty() {
            self.mode = match &mut self.mode {
                Mode::Hint(state) => state.resume.take().map_or(Mode::Normal, Mode::Visual),
                _ => Mode::Normal,
            };
            self.update_selection();
            // When the links couldn't be read, the warning that says so stays.
            if !read {
                return;
            }
            self.say(match purpose {
                Purpose::Select | Purpose::Visual | Purpose::VisualLine | Purpose::VisualCaret | Purpose::Repeat(_) | Purpose::Place => {
                    "no text here"
                }
                Purpose::Link => "no links or notes here",
                Purpose::Form => "no form fields here",
                Purpose::DeleteAnnotation | Purpose::EditAnnotation => "no annotations here",
                Purpose::Smart | Purpose::Overview => "no references here",
                Purpose::References => "nothing here that is referred to",
                Purpose::Grid(_) | Purpose::Block => "nothing in view",
            });
            return;
        }
        let alphabet: Vec<char> = self.config.hints.alphabet.chars().collect();
        if let Mode::Hint(state) = &mut self.mode {
            state.assign(targets, &alphabet);
        }
    }

    /// Ends a selection at the word given, or at the first word again.
    pub fn finish_selection(&mut self, end: (usize, usize, usize)) {
        let Mode::Hint(state) = &self.mode else { return };
        let Some(start) = state.start else { return };
        let (a, b) = crate::visual::word_ends(&self.doc.text, self.layouts.get_mut(), start, end);
        self.selection = Some(Selection::new(a, b, Shape::Stream));
        self.mode = Mode::Normal;
        if let Some(style) = self.tool.and_then(markup_style) {
            self.highlight_selection(style);
        }
    }

    /// Back in visual mode with the caret on the word given, the anchor where it was.
    fn move_caret_to_word(&mut self, page: usize, first: usize, last: usize) {
        let Mode::Hint(hints) = &mut self.mode else { return };
        let Some(mut state) = hints.resume.take() else {
            self.mode = Mode::Normal;
            self.selection = None;
            return;
        };
        state.grown = None;
        state.caret = crate::visual::caret_for_word(&self.doc.text, self.layouts.get_mut(), state.anchor, page, first, last);
        state.goal_x = None;
        self.mode = Mode::Visual(state);
        self.sync_visual();
    }

    /// The cell `target` of the grid is where the block starts: both corners go at the centre of the cell's label, and the second is
    /// the active one.
    fn pick_block_corner(&mut self, ctx: &egui::Context, target: &Target) {
        let at = self.label_centre(ctx, target);
        let size = self.doc.layout.page_sizes.get(target.page).copied().unwrap_or_default();
        self.mode = Mode::Block(Block::new(target.page, size, at, at));
        self.reveal_block_corner();
    }

    /// Scrolls to the active corner of the block.
    pub fn reveal_block_corner(&mut self) {
        let Mode::Block(block) = &self.mode else { return };
        let [x, y] = block.corner(block.active);
        self.view.reveal(&self.doc.layout, block.page, [x - 1.0, y - 1.0, x + 1.0, y + 1.0], self.config.view.follow_centred);
    }

    /// Moves the active corner of the block `count` times (once if none) by `reach` on screen in `dir`.
    pub fn nudge_block(&mut self, dir: [f32; 2], reach: Reach, count: Option<u32>) {
        let Mode::Block(block) = &mut self.mode else { return };
        let hints = &self.config.hints;
        block.nudge(self.doc.layout.rotation, dir, reach.distance(hints.block_step, hints.block_jump, count, block.size));
        self.reveal_block_corner();
    }

    /// Glides the active corner of the block for the keys held down since the last frame.
    pub fn glide_block(&mut self, ctx: &egui::Context) {
        let Mode::Block(block) = &mut self.mode else { return self.block_glide.clear() };
        if self.block_glide.is_idle() {
            return;
        }
        let hints = &self.config.hints;
        // The config may have been reloaded with a key held.
        if hints.block_speed <= 0.0 {
            return self.block_glide.clear();
        }
        let moves = self.block_glide.advance(hints.block_speed, hints.block_slow_speed, Instant::now());
        for (dir, distance) in &moves {
            block.nudge(self.doc.layout.rotation, *dir, *distance);
        }
        if !moves.is_empty() {
            self.reveal_block_corner();
        }
        ctx.request_repaint();
    }

    /// Copies the text inside the block and leaves it, or says why there is nothing to copy.
    pub fn yank_block(&mut self, ctx: &egui::Context) {
        let Mode::Block(block) = &self.mode else { return };
        let Some(text) = self.doc.text.get(block.page).and_then(Option::as_ref).cloned() else {
            self.say("the text of this page is not read yet");
            return;
        };
        let layout = self.layouts.get_mut().get(block.page, &text);
        let copied = block::block_text(&text, &layout, &block::glyphs_inside(&text, &layout, block.rect()));
        if copied.is_empty() {
            self.say("no text in the block");
            return;
        }
        let lines = copied.lines().count();
        ctx.copy_text(copied);
        self.mode = Mode::Normal;
        self.say(format!("copied {lines} {}", if lines == 1 { "line" } else { "lines" }));
    }

    /// What an image is of in the current mode, as its source with its page and box in points, or says why there is none.
    fn image_target(&mut self) -> Option<(Source, usize, [f32; 4])> {
        match &self.mode {
            Mode::Block(block) => Some((Source::Block { page: block.page, rect: block.rect() }, block.page, block.rect())),
            Mode::Visual(_) => {
                let selection = self.selection?;
                let pages: Vec<(usize, Vec<[f32; 4]>)> = self
                    .selection_runs(|_| true)
                    .iter()
                    .map(|run| (run.page, self.doc.text.get(run.page).and_then(|t| t.as_deref()).map(|t| run.rects(t)).unwrap_or_default()))
                    .collect();
                match image::selection_box(&pages) {
                    Ok((page, rect)) => Some((Source::Selection(selection), page, rect)),
                    Err(why) => {
                        self.say(why);
                        None
                    }
                }
            }
            _ => None,
        }
    }

    /// Copies an image of the marked block or the box round the selection, in the frame of this key press, which the clipboard needs:
    /// the render is waited for a moment, and when it takes longer it is kept for the next press.
    pub fn yank_image(&mut self, ctx: &egui::Context) {
        let Some((next, source, plan, wanted)) = self.image_request() else { return };
        self.start_image(next, source, plan, &wanted, Goal::Copy);
        if next.waits() {
            let began = Instant::now();
            while self.image.ready.is_none() && self.image.job.is_some() && began.elapsed() < image::IMAGE_WAIT {
                self.poll_image();
                std::thread::sleep(image::IMAGE_POLL);
            }
        } else {
            self.poll_image();
        }
        if self.image.ready.is_some() {
            self.send_image(ctx);
        } else if self.image.job.is_some() {
            self.say("rendering the image...");
        }
    }

    /// What a press of a key for an image has to do: with the state of the images, the source, the plan and the key of the image of the
    /// marked block or selection. It says why when there is none, or the document is not ready for it.
    fn image_request(&mut self) -> Option<(image::Next, Source, image::Plan, image::Key)> {
        if !self.doc.form.ready {
            self.say("the document is still being read, press the key again");
            return None;
        }
        if self.form.pending() {
            self.say("the form is still updating, press the key again");
            return None;
        }
        let (source, page, rect) = self.image_target()?;
        let size = self.doc.layout.page_sizes.get(page).copied()?;
        let plan = match image::plan(size, rect, self.config.view.image_dpi) {
            Ok(plan) => plan,
            Err(why) => {
                self.say(why);
                return None;
            }
        };
        let wanted =
            image::Key { page, tile: plan.tile, scale: plan.scale, rotation: self.doc.layout.rotation, bytes: self.doc.render_bytes.clone() };
        let next = image::next(self.image.ready.as_ref().map(|r| &r.key), self.image.job.as_ref().map(|j| &j.key), &wanted);
        Some((next, source, plan, wanted))
    }

    /// Starts the render when `next` says so, and for one that is being rendered already, or is rendered, makes `purpose` what it is for.
    fn start_image(&mut self, next: image::Next, source: Source, plan: image::Plan, wanted: &image::Key, purpose: Goal) {
        match next {
            image::Next::Start => {
                let job = image::Job::start(self.doc.render_bytes.clone(), self.doc.password(), wanted.page, plan, wanted.rotation, source, purpose);
                self.image.job = Some(job);
                self.image.ready = None;
            }
            image::Next::Wait => {
                // The selection can have changed without its box changing.
                if let Some(job) = self.image.job.as_mut() {
                    (job.source, job.purpose) = (source, purpose);
                }
            }
            image::Next::Copy => {
                if let Some(ready) = self.image.ready.as_mut() {
                    (ready.source, ready.purpose) = (source, purpose);
                }
            }
        }
    }

    /// Saves an image of the marked block or the box round the selection as a PNG file in `view.image_dir`, and leaves the mode. A
    /// render that is not done is left to the frames, which save it when it is: a file does not need the frame of the key press.
    pub fn save_image(&mut self) {
        if self.image.saving.is_some() {
            self.say("still saving the image");
            return;
        }
        let Some((next, source, plan, wanted)) = self.image_request() else { return };
        self.start_image(next, source, plan, &wanted, Goal::Save);
        if next == image::Next::Copy {
            self.write_image();
        } else {
            self.say("rendering the image...");
        }
    }

    /// Starts writing the rendered image to a file; `pump_image` says how it went.
    fn write_image(&mut self) {
        let Some(ready) = self.image.ready.take() else { return };
        let stem = self.doc.source.path().and_then(Path::file_stem).map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        // As private as the document, but a file the user can write.
        let mode = self.document_mode().map(|m| m & 0o666 | 0o600);
        self.image.saving = Some(image::Saving::start(ready, expand_home(&self.config.view.image_dir), stem, mode));
        self.say("saving the image...");
    }

    /// Says how the file written for an image went. The mode it was of is left when it is still what is marked,
    /// unless a copy of the image was asked for since: that still needs it.
    fn finish_saving(&mut self, ctx: &egui::Context) {
        let Some(saving) = self.image.saving.as_ref() else { return };
        let Some(result) = saving.poll() else {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
            return;
        };
        let Some(saving) = self.image.saving.take() else { return };
        match result {
            Ok(path) => {
                let [w, h] = saving.size;
                let dpi = if saving.plan.lowered { format!(", lowered to {} dpi", saving.plan.dpi()) } else { String::new() };
                let copying = self.image.job.is_some() || self.image.ready.is_some();
                if !copying && self.still_marked(&saving.key, saving.source) {
                    self.mode = Mode::Normal;
                    self.selection = None;
                }
                self.say(format!("saved {} ({w}\u{d7}{h}{dpi})", path.display()));
            }
            Err(why) => self.error(format!("could not save the image: {why}")),
        }
    }

    /// What is marked now, as the source of an image.
    fn marked_source(&self) -> Option<Source> {
        match &self.mode {
            Mode::Block(block) => Some(Source::Block { page: block.page, rect: block.rect() }),
            Mode::Visual(_) => self.selection.map(Source::Selection),
            _ => None,
        }
    }

    /// Whether an image of `source` with `key` is still of what is marked.
    fn still_marked(&self, key: &image::Key, source: Source) -> bool {
        image::still_marked(key, source, self.marked_source(), self.doc.layout.rotation, &self.doc.render_bytes)
    }

    /// On quitting: finishes an image that is to be saved, for a few seconds at most, and says on standard error when it is lost.
    pub fn finish_image(&mut self) {
        let limit = std::time::Duration::from_secs(2);
        let began = Instant::now();
        while self.image.job.as_ref().is_some_and(|j| j.purpose == Goal::Save) && began.elapsed() < limit {
            self.poll_image();
            std::thread::sleep(image::IMAGE_POLL);
        }
        if self.image.job.as_ref().is_some_and(|j| j.purpose == Goal::Save) {
            eprintln!("yavcpdf: the image was not saved: it was still being rendered");
        }
        if self.image.saving.is_none() && self.image.ready.as_ref().is_some_and(|r| r.purpose == Goal::Save) {
            self.write_image();
        }
        if let Some(Err(why)) = self.image.saving.as_ref().map(|s| s.wait(limit)) {
            eprintln!("yavcpdf: could not save the image: {why}");
        }
    }

    /// Takes in the image if it is rendered, or says why it could not be.
    fn poll_image(&mut self) {
        let Some(job) = self.image.job.as_ref() else { return };
        match job.poll() {
            None => {}
            Some(Ok(image)) => {
                if let Some(job) = self.image.job.take() {
                    self.image.ready = Some(image::Ready { key: job.key.clone(), source: job.source, plan: job.plan, purpose: job.purpose, image });
                }
            }
            Some(Err(why)) => {
                self.image.job = None;
                self.error(format!("could not render the image: {why}"));
            }
        }
    }

    /// Hands the rendered image to the clipboard, and leaves the mode it was of.
    fn send_image(&mut self, ctx: &egui::Context) {
        let Some(ready) = self.image.ready.take() else { return };
        let [w, h] = ready.image.size;
        let dpi = if ready.plan.lowered { format!(", lowered to {} dpi", ready.plan.dpi()) } else { String::new() };
        ctx.copy_image(ready.image);
        self.mode = Mode::Normal;
        self.selection = None;
        self.say(format!("image sent to the clipboard ({w}\u{d7}{h}{dpi})"));
    }

    /// Each frame: drops an image or a render that is not of what is marked now, and takes in a render that is done.
    pub fn pump_image(&mut self, ctx: &egui::Context) {
        self.finish_saving(ctx);
        if self.image.job.is_none() && self.image.ready.is_none() {
            return;
        }
        let mut dropped_save = false;
        if let Some(job) = self.image.job.as_ref().filter(|j| !self.still_marked(&j.key, j.source)) {
            dropped_save |= job.purpose == Goal::Save;
            self.image.job = None;
        }
        if let Some(ready) = self.image.ready.as_ref().filter(|r| !self.still_marked(&r.key, r.source)) {
            dropped_save |= ready.purpose == Goal::Save;
            self.image.ready = None;
        }
        if dropped_save {
            self.say(if self.marked_source().is_some() { "image not saved: the box changed" } else { "image not saved" });
        }
        if self.image.job.is_some() {
            self.poll_image();
            if self.image.ready.as_ref().is_some_and(|r| r.purpose == Goal::Save) {
                self.write_image();
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
            } else if self.image.ready.is_some() {
                self.say("image ready, press the key again to copy it");
            } else if self.image.job.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
            }
        }
    }

    /// Acts on a chosen label.
    pub fn hint_chosen(&mut self, ctx: &egui::Context, target: &Target) {
        let purpose = if let Mode::Hint(state) = &self.mode { state.purpose } else { Purpose::Select };
        let placing = purpose == Purpose::Place;
        if let (Purpose::Grid(item), TargetKind::Cell) = (purpose, target.kind) {
            // The centre of the cell's label, moved in so the item is where it is shown.
            let at = self.label_centre(ctx, target);
            // Before the preview is shown, so that placing it does not change the size behind it.
            if item == PlaceItem::Fill(FillItem::Text) && self.fill_size != self.config.hotbar.fill_size {
                self.fill_size = self.config.hotbar.fill_size;
                self.say(format!("size {}", self.fill_size));
            }
            self.shrink_to_page(target.page, item);
            let mut state = PlaceState { page: target.page, at, item, field: None };
            state.at = self.shown_place(&state);
            self.mode = Mode::Place(state);
            return;
        }
        if let (Purpose::Block, TargetKind::Cell) = (purpose, target.kind) {
            self.pick_block_corner(ctx, target);
            return;
        }
        if let (Purpose::Visual | Purpose::VisualLine, TargetKind::Word(first, last)) = (purpose, target.kind) {
            let word = (target.page, first, last);
            let (anchor, caret) = crate::visual::word_ends(&self.doc.text, self.layouts.get_mut(), word, word);
            self.enter_visual(anchor, caret, if purpose == Purpose::VisualLine { Shape::Lines } else { Shape::Stream });
            return;
        }
        if let (Purpose::Repeat(last_done), TargetKind::Word(first, last)) = (purpose, target.kind) {
            self.repeat_on_word(ctx, last_done, (target.page, first, last));
            return;
        }
        if let (Purpose::VisualCaret, TargetKind::Word(first, last)) = (purpose, target.kind) {
            self.move_caret_to_word(target.page, first, last);
            return;
        }
        let landing = if purpose == Purpose::Overview { Landing::Overview } else { Landing::Jump };
        match target.kind {
            TargetKind::Link(index) if landing == Landing::Overview => {
                self.mode = Mode::Normal;
                self.overview_link(index);
            }
            TargetKind::Word(..) if placing => {
                self.mode = Mode::Normal;
                // Just after the word: in a form, that is the blank it labels.
                let [_, top, right, bottom] = target.rect;
                self.place_at(target.page, [right + 4.0, (top + bottom) / 2.0]);
            }
            TargetKind::Annotation(id) if placing => {
                self.mode = Mode::Normal;
                self.edit_note(id);
            }
            TargetKind::Annotation(id) if purpose == Purpose::EditAnnotation => {
                self.mode = Mode::Normal;
                self.start_edit(id, self.config.view.follow_centred);
            }
            TargetKind::Reference(index) if purpose == Purpose::References => {
                self.mode = Mode::Normal;
                if let Some(reference) = self.hint_references.get(index).cloned() {
                    self.list_references(&reference);
                }
            }
            TargetKind::Reference(index) => {
                self.mode = Mode::Normal;
                if let Some(reference) = self.hint_references.get(index).cloned() {
                    self.smart_follow(reference, (target.page, target.middle()), landing);
                }
            }
            TargetKind::Word(first, last) => {
                let picked = (target.page, first, last);
                let start = if let Mode::Hint(state) = &mut self.mode {
                    state.typed.clear();
                    state.start
                } else {
                    None
                };
                if start.is_some() {
                    self.finish_selection(picked);
                } else if let Mode::Hint(state) = &mut self.mode {
                    state.start = Some(picked);
                }
            }
            TargetKind::Link(index) => {
                self.mode = Mode::Normal;
                self.follow_link(ctx, index);
            }
            TargetKind::Annotation(id) => {
                self.mode = Mode::Normal;
                self.remove_annotation(id);
            }
            TargetKind::PdfNote(index) => {
                self.mode = Mode::Normal;
                self.transient.shown_note = Some(index);
            }
            TargetKind::Note(id) => {
                self.mode = Mode::Normal;
                self.transient.shown_own_note = Some(id);
            }
            TargetKind::Cell => self.mode = Mode::Normal,
            TargetKind::Widget(field, widget) => {
                self.mode = Mode::Normal;
                self.form_activate(field, widget);
            }
        }
    }

    pub fn follow_link(&mut self, _ctx: &egui::Context, index: usize) {
        if self.follow_corrected(index, Landing::Jump) {
            return;
        }
        if let Some((page, [x, y])) = self.cited_line(index) {
            let y = self.spot_y(page, &Spot { x: Some(x), y: Some(y), rect: None });
            self.jump_to_point(Anchor { page, y, x: self.view.x });
            return;
        }
        let Some(link) = self.doc.info.links.get(index) else { return };
        match &link.target {
            LinkTarget::Page(page, dest) => {
                let (page, dest) = (*page, *dest);
                let Some(info) = self.doc.info.pages.get(page) else { return };
                let spot = dest_spot(info, dest);
                let y = self.spot_y(page, &spot);
                let anchor = Anchor { page, y, x: self.view.x };
                if spot.y.is_some() { self.jump_to_point(anchor) } else { self.jump_to(anchor) }
            }
            LinkTarget::Uri(uri) => {
                let uri = uri.clone();
                self.open_uri(&uri);
            }
            _ => self.say("this kind of link isn't supported"),
        }
    }

    pub fn open_uri(&mut self, uri: &str) {
        match launch_uri(uri) {
            Ok(()) => self.say(format!("opened {uri}")),
            Err(message) => self.error(message),
        }
    }

    // The command line.

    /// Runs what was typed after `:`.
    pub fn command(&mut self, ctx: &egui::Context, line: &str) {
        let line = line.trim();
        let (name, argument) = line.split_once(char::is_whitespace).map_or((line, ""), |(n, a)| (n, a.trim()));
        if let Ok(page) = name.parse::<usize>() {
            self.jump_to_page(page.saturating_sub(1));
            return;
        }
        match name {
            "" => {}
            "q" | "quit" | "q!" | "wq" | "x" => ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close),
            "w" | "write" if self.blank => self.say("no document open"),
            "w" | "write" => {
                self.save();
                self.say("saved");
            }
            "open" if argument.is_empty() => self.choose_file(ctx),
            "e" | "edit" | "open" => self.command_open(ctx, argument),
            "noh" | "nohlsearch" => self.search = None,
            "theme" => self.command_theme(argument),
            "swap-theme" => self.swap_theme(),
            "zoom" => self.command_zoom(argument),
            "label" => self.command_label(argument),
            "offset" if self.blank => self.say("no document open"),
            "offset" => self.command_offset(argument),
            "reload" => self.run(ctx, Action::Reload, None),
            "rotate" => self.command_rotate(ctx, argument),
            "twopage" | "cover" if self.blank => self.say("no document open"),
            "twopage" => {
                if let Some(on) = self.command_flag(argument, self.two_page_on(), "twopage") {
                    self.set_two_page(on);
                }
            }
            "recolor" => {
                if let Some(on) = self.command_flag(argument, self.recolor_on(), "recolor") {
                    self.set_recolor(on);
                }
            }
            "cover" => {
                if let Some(alone) = self.command_flag(argument, self.cover_on(), "cover") {
                    self.set_cover(alone);
                }
            }
            "toc" => self.open_toc(),
            "recent" => self.open_recent(),
            "info" if self.blank => self.say("no document open"),
            "info" => self.open_info(),
            "messages" => self.open_messages(),
            "bookmark" | "bm" => self.command_bookmark(argument),
            "bookmarks" => self.open_bookmarks(),
            "annotations" => self.open_annotations(),
            "hotbar" => self.hotbar.toggle(self.tool.is_some()),
            "present" => self.toggle_presentation(ctx),
            "print" => self.command_print(ctx, argument, false),
            "print!" => self.command_print(ctx, argument, true),
            "export" => self.command_export(argument, false),
            "export!" => self.command_export(argument, true),
            "export-notes" => self.command_export_notes(argument, false),
            "export-notes!" => self.command_export_notes(argument, true),
            "protect" => self.command_protect(Job::Protect, argument, false),
            "protect!" => self.command_protect(Job::Protect, argument, true),
            "unprotect" => self.command_protect(Job::Unprotect, argument, false),
            "unprotect!" => self.command_protect(Job::Unprotect, argument, true),
            "clearform" => self.clear_form(),
            "sign" if self.blank => self.say("no document open"),
            "sign" => self.mode = Mode::Sign(SignPad::default()),
            "marks" => {
                let marks: String = self.side.marks.keys().collect();
                let count = self.side.bookmarks.len();
                let bookmarks = if count == 0 { String::new() } else { format!("; {count} bookmark{}", if count == 1 { "" } else { "s" }) };
                self.say(if marks.is_empty() { format!("no marks{bookmarks}") } else { format!("marks: {marks}{bookmarks}") });
            }
            // An action by its `:` command name (see `config::key_name` for the config spelling). The commands above come first.
            other => match Action::from_name(other).filter(|a| a.is_listed()) {
                Some(action) => self.command_action(ctx, action, argument),
                None => self.say(format!("unknown command: {other}")),
            },
        }
    }

    /// An action named in a command. The one argument it may have is a count, as when typed before
    /// the keys of the action.
    fn command_action(&mut self, ctx: &egui::Context, action: Action, argument: &str) {
        if argument.is_empty() {
            self.run(ctx, action, None);
        } else if let Some(count) = count_argument(argument) {
            self.run(ctx, action, Some(count));
        } else {
            self.say(format!("{} takes no argument (a count is allowed)", action.name()));
        }
    }

    fn command_open(&mut self, ctx: &egui::Context, argument: &str) {
        if argument.is_empty() {
            self.say("usage: :e <file>");
            return;
        }
        let path = expand_home(argument);
        let path = std::fs::canonicalize(&path).map_or(path, crate::strip_verbatim);
        self.open(ctx, &path, After::Command);
    }

    /// Asks the desktop's file chooser for a document, through its portal when it has one. That
    /// can stay open for as long as it likes, so it has a thread of its own.
    fn choose_file(&mut self, ctx: &egui::Context) {
        if self.chooser.is_some() {
            self.say("the file chooser is already open");
            return;
        }
        let (send, receive) = std::sync::mpsc::channel();
        let folder = self.doc.path().and_then(Path::parent).map(Path::to_owned);
        let repaint = ctx.clone();
        let choose = move || {
            let dialog = rfd::FileDialog::new().set_title("Open a PDF").add_filter("PDF", &["pdf", "PDF"]);
            let dialog = match folder {
                Some(folder) => dialog.set_directory(folder),
                None => dialog,
            };
            // The viewer may have closed by now, with nothing left to tell.
            let _ = send.send(dialog.pick_file());
            repaint.request_repaint();
        };
        match std::thread::Builder::new().name("file chooser".to_owned()).spawn(choose) {
            Ok(_) => self.chooser = Some(receive),
            Err(e) => self.error(format!("file chooser: {e}")),
        }
    }

    /// Opens what the file chooser picked, once it has. It doesn't say whether it was cancelled or
    /// couldn't open at all, so neither does this.
    pub fn pump_chooser(&mut self, ctx: &egui::Context) {
        let Some(chooser) = &self.chooser else { return };
        let answer = match chooser.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.chooser = None;
                self.error("the file chooser failed");
                return;
            }
        };
        self.chooser = None;
        match answer {
            Some(path) => self.open(ctx, &path, After::Command),
            None => self.say("no file chosen"),
        }
    }

    fn command_theme(&mut self, name: &str) {
        if self.config.themes.contains_key(name) {
            self.set_theme(name);
        } else {
            let names: Vec<&str> = self.config.themes.keys().map(String::as_str).collect();
            self.say(format!("themes: {}", names.join(", ")));
        }
    }

    fn command_label(&mut self, argument: &str) {
        self.finish_structure();
        let here = self.view.current_page(&self.doc.layout);
        let labels: Vec<&str> = self.doc.info.pages.iter().map(|p| p.label.as_str()).collect();
        if argument.is_empty() {
            let label = labels.get(here).copied().unwrap_or_default();
            self.say(format!("page {} is labelled \"{label}\"", here + 1));
        } else if let Some(page) = page_with_label(&labels, argument, here) {
            self.jump_to_page(page);
        } else {
            self.say(format!("no page labelled \"{argument}\""));
        }
    }

    fn command_offset(&mut self, argument: &str) {
        let pages = self.doc.info.pages.len();
        if argument.is_empty() {
            let message = match self.side.label_offset {
                0 => "no page offset; the labels are the document's own".to_owned(),
                n => format!("page offset {n}: {}", offset_effect(n, pages)),
            };
            self.say(message);
        } else if let Ok(offset) = argument.parse::<usize>() {
            if self.side.label_offset != offset {
                self.side.label_offset = offset;
                self.doc.set_label_offset(offset);
                self.mark_dirty();
            }
            self.say(if offset == 0 { "the labels are the document's own".to_owned() } else { offset_effect(offset, pages) });
        } else {
            self.say("usage: :offset <pages>");
        }
    }

    fn command_zoom(&mut self, argument: &str) {
        match argument.trim_end_matches('%').parse::<f32>() {
            Ok(percent) if percent > 0.0 => self.zoom_by(percent / 100.0 / self.view.zoom),
            _ => self.say("usage: :zoom <percent>"),
        }
    }
}

/// Which page an offset makes page 1, without overflowing for any offset.
fn offset_effect(offset: usize, pages: usize) -> String {
    if offset >= pages { format!("all {pages} pages are front matter") } else { format!("page {} is labelled 1", offset + 1) }
}

/// What writing a protected or unprotected copy says for itself.
fn copy_message(job: Job, path: &Path, signed: bool, unkept: Option<String>) -> String {
    let what = match job {
        Job::Protect => "a password-protected copy",
        Job::Unprotect => "a copy without a password",
    };
    let signatures = if signed { "; its signatures no longer verify" } else { "" };
    let sidecar = unkept.map_or_else(String::new, |e| format!("; couldn't keep its annotations: {e}"));
    format!("wrote {what} to {}{signatures}{sidecar}", path.display())
}

/// What an export says for itself.
fn exported_message(annotations: usize, report: Report, path: &Path) -> String {
    let filled = if report.filled > 0 { format!(" and {} filled-in fields", report.filled) } else { String::new() };
    format!("exported {annotations} annotations{filled} to {}{}", path.display(), report_notes(report))
}

/// What could not be done to the form in a copy, to follow the message about the copy.
fn report_notes(report: Report) -> String {
    let skipped = if report.skipped > 0 { format!(" ({} fields couldn't be filled in)", report.skipped) } else { String::new() };
    let recalc = report.recalc.map_or_else(String::new, |why| format!(" (the calculated fields couldn't be recalculated: {why})"));
    format!("{skipped}{recalc}")
}

/// Which end of a portal is meant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Source,
    Target,
}

/// The portal nearest `centre`, a height down the document, and the end that is, among those ends no further from it than `reach`.
/// A source within reach wins over any target, even a nearer one.
pub(crate) fn nearest_portal<'a>(portals: &'a [Portal], tops: &[f32], centre: f32, reach: f32) -> Option<(&'a Portal, End)> {
    let distance = |anchor: &Anchor| (tops.get(anchor.page).copied().unwrap_or(0.0) + anchor.y - centre).abs();
    let nearest = |end: End| {
        let at = |p: &Portal| distance(if end == End::Source { &p.source } else { &p.target });
        portals.iter().filter(|p| at(p) <= reach).min_by(|a, b| at(a).total_cmp(&at(b))).map(|p| (p, end))
    };
    let source = nearest(End::Source);
    // A short portal has both ends in reach: the nearer is where you are, so it counts as that end.
    if let Some((portal, _)) = source
        && distance(&portal.target) <= reach
        && distance(&portal.target) < distance(&portal.source)
    {
        return Some((portal, End::Target));
    }
    source.or_else(|| nearest(End::Target))
}

/// The least width and height, in page points, of a box kept as a portal's end: a smaller one is kept as its middle.
const MIN_PORTAL_BOX: f32 = 2.0;

/// A portal's ends mark the middle of the view: the top of the view that puts one there.
fn top_of_view(app: &App, anchor: Anchor) -> Anchor {
    let span = app.view.rect.height() / app.view.zoom;
    Anchor { y: view_top(anchor.y, 50.0, span), ..anchor }
}

/// The top of a view `span` points tall that puts `y` at `percent` of its height: 0 is the bottom edge, 100 the top.
pub(crate) fn view_top(y: f32, percent: f32, span: f32) -> f32 {
    y - (1.0 - percent / 100.0) * span
}

/// The count in `:zoom_in 3`: a positive whole number, saturating when it is too big for one.
fn count_argument(argument: &str) -> Option<u32> {
    let digits = !argument.is_empty() && argument.bytes().all(|b| b.is_ascii_digit());
    let count = if digits { argument.parse().unwrap_or(u32::MAX) } else { 0 };
    (count > 0).then_some(count)
}

/// Hands `uri` to the desktop's opener. Only http, https and mailto are opened.
fn launch_uri(uri: &str) -> Result<(), String> {
    let lower = uri.to_lowercase();
    if !["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s)) {
        return Err(format!("not opening {uri}"));
    }
    // The URI is one argument, never parsed by a shell.
    #[cfg(windows)]
    const OPENER: &str = "explorer.exe";
    #[cfg(target_os = "macos")]
    const OPENER: &str = "open";
    #[cfg(not(any(windows, target_os = "macos")))]
    const OPENER: &str = "xdg-open";
    let mut child = std::process::Command::new(OPENER).arg(uri).spawn().map_err(|e| format!("{OPENER}: {e}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Turns the anchors that are kept, the jump history, marks, bookmarks, portals and the portal being
/// made, from the rotation `from` to `to`.
fn turn_anchors(layout: &Layout, from: u16, to: u16, jumps: &mut [Anchor], side: &mut Sidecar, pending: Option<&mut PendingPortal>) {
    let turn = |a: &mut Anchor| *a = layout.turn_anchor(*a, from, to);
    jumps.iter_mut().for_each(turn);
    side.marks.values_mut().for_each(turn);
    side.bookmarks.iter_mut().for_each(|b| turn(&mut b.anchor));
    side.bookmarks.sort_by(|a, b| a.anchor.page.cmp(&b.anchor.page).then(a.anchor.y.total_cmp(&b.anchor.y)));
    for portal in &mut side.portals {
        turn(&mut portal.source);
        turn(&mut portal.target);
    }
    if let Some(pending) = pending {
        turn(&mut pending.source);
    }
}

/// `on`, `off`, or with no argument the opposite of `current`; anything else is `None`.
fn parse_flag(argument: &str, current: bool) -> Option<bool> {
    match argument {
        "" => Some(!current),
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// Whether pages are recoloured: the override if there is one, else the theme's setting.
pub fn effective_recolor(over: Option<bool>, theme: bool) -> bool {
    over.unwrap_or(theme)
}

/// The page whose label is `wanted`, ignoring case and surrounding whitespace: the first one
/// after `here`, wrapping around to `here` itself last.
fn page_with_label(labels: &[&str], wanted: &str, here: usize) -> Option<usize> {
    let wanted = wanted.trim().to_lowercase();
    (1..=labels.len()).map(|step| (here + step) % labels.len()).find(|&page| labels[page].trim().to_lowercase() == wanted)
}

/// The part of a page that the characters `range` of `line` take up.
fn span_rect(text: &PageText, line: &Line, range: Range<usize>) -> Option<[f32; 4]> {
    let glyphs = range.filter_map(|i| line.glyphs.get(i)).filter_map(|g| text.glyph(*g));
    glyphs.map(|g| g.rect).reduce(hint::union)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_label_is_found_ignoring_case_and_whitespace() {
        let labels = ["i", "ii", "XII", "1", "2"];
        assert_eq!(page_with_label(&labels, " xii ", 0), Some(2));
        assert_eq!(page_with_label(&labels, "II", 4), Some(1));
        assert_eq!(page_with_label(&labels, "iii", 0), None);
        assert_eq!(page_with_label(&[], "1", 0), None);
    }

    #[test]
    fn a_repeated_label_goes_to_the_next_page_and_wraps() {
        let labels = ["a", "1", "b", "1", "c"];
        assert_eq!(page_with_label(&labels, "1", 0), Some(1));
        assert_eq!(page_with_label(&labels, "1", 1), Some(3));
        assert_eq!(page_with_label(&labels, "1", 3), Some(1));
        assert_eq!(page_with_label(&labels, "a", 0), Some(0));
    }

    use super::{
        End, PendingPortal, Portal, count_argument, edits_document, effective_recolor, nearest_portal, page_with_label, parse_flag, turn_anchors,
        view_top,
    };
    use crate::keymap::Action;
    use crate::view::{Anchor, Layout, View};
    use egui::{Rect, pos2, vec2};

    use crate::store::{Bookmark, Sidecar};

    #[test]
    fn a_jump_puts_its_target_at_the_asked_height() {
        assert_eq!(view_top(500.0, 100.0, 200.0), 500.0);
        assert_eq!(view_top(500.0, 50.0, 200.0), 400.0);
        assert_eq!(view_top(500.0, 0.0, 200.0), 300.0);
        assert_eq!(view_top(500.0, 25.0, 200.0), 350.0);
    }

    #[test]
    fn an_action_takes_a_positive_whole_number_as_its_count() {
        assert_eq!(count_argument("3"), Some(3));
        assert_eq!(count_argument("007"), Some(7));
        assert_eq!(count_argument("99999999999999999999"), Some(u32::MAX));
        for bad in ["", "0", "00", "-1", "+1", "1.5", "x", "3 4", "٣"] {
            assert_eq!(count_argument(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn view_top_edges_fractions_and_huge_spans() {
        assert_eq!(view_top(500.0, 0.0, 200.0), 300.0);
        assert_eq!(view_top(500.0, 50.0, 200.0), 400.0);
        assert_eq!(view_top(500.0, 100.0, 200.0), 500.0);
        assert!((view_top(500.0, 33.3, 300.0) - (500.0 - 0.667 * 300.0)).abs() < 1e-3);
        assert!((view_top(10.0, 0.1, 1000.0) - (10.0 - 0.999 * 1000.0)).abs() < 1e-2);
        assert_eq!(view_top(500.0, 50.0, 0.0), 500.0);
        assert_eq!(view_top(0.0, 50.0, 1e30), -5e29);
        let huge = view_top(1.0, 0.0, f32::MAX);
        assert!(huge.is_finite() && huge < 0.0, "{huge}");
        assert_eq!(view_top(1.0, 100.0, f32::MAX), 1.0);
    }

    /// The jump path: `jump_to_point`'s anchor, then `View::go_to` with its clamping.
    fn landed(layout: &Layout, page: usize, y: f32, percent: f32, window: f32) -> f32 {
        let mut view = View::new();
        view.rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, window));
        let span = view.rect.height() / view.zoom;
        view.go_to(layout, Anchor { page, y: view_top(y, percent, span), x: 0.0 });
        view.y
    }

    #[test]
    fn a_jump_through_go_to_centres_clamps_at_the_ends() {
        let layout = Layout::new(vec![[600.0, 800.0]; 5], 10.0);
        // 5 pages: tops 0, 810, 1620, 2430, 3240; total 4040.
        assert_eq!(layout.total, 4040.0);
        // Mid-document: page 2, y 100 -> centred in an 800 window: top = 1620+100-400.
        assert_eq!(landed(&layout, 2, 100.0, 50.0, 800.0), 1320.0);
        assert_eq!(landed(&layout, 2, 100.0, 100.0, 800.0), 1720.0);
        assert_eq!(landed(&layout, 2, 100.0, 0.0, 800.0), 920.0);
        // Near the start: would be negative, clamped to 0.
        assert_eq!(landed(&layout, 0, 100.0, 50.0, 800.0), 0.0);
        // Near the end: clamped to total - window.
        assert_eq!(landed(&layout, 4, 750.0, 50.0, 800.0), 3240.0);
        // A negative anchor on a later page reaches into the previous one rather than failing.
        assert_eq!(landed(&layout, 1, 50.0, 50.0, 800.0), 810.0 + 50.0 - 400.0);
        // A document shorter than the window is centred whatever the percent.
        let short = Layout::new(vec![[600.0, 300.0]], 10.0);
        assert_eq!(landed(&short, 0, 100.0, 50.0, 800.0), -250.0);
    }

    #[test]
    fn the_blank_page_refuses_exactly_the_editing_actions() {
        use Action::*;
        let editing = [
            SetMark,
            AddBookmark,
            Portal,
            DeletePortal,
            EditPortal,
            HintForm,
            ToolHighlight,
            ToolUnderline,
            ToolStrike,
            HighlightSelection,
            UnderlineSelection,
            StrikeSelection,
            CommentSelection,
            ToolDraw,
            ToolErase,
            ToolNote,
            ToolFill,
            FillText,
            FillDate,
            FillCheck,
            FillCross,
            FillDot,
            FillLine,
            FillSign,
            PlaceNote,
            PlaceText,
            PlaceDate,
            PlaceCheck,
            PlaceCross,
            PlaceDot,
            PlaceLine,
            PlaceSign,
            DeleteAnnotation,
            EditAnnotation,
            Undo,
            Redo,
            RotateCw,
            RotateCcw,
            ToggleTwoPage,
            ToggleCover,
            Reload,
            Protect,
            Unprotect,
        ];
        for action in editing {
            assert!(edits_document(action), "{}", action.name());
        }
        for action in Action::ALL.into_iter().filter(|a| !editing.contains(a)) {
            assert!(!edits_document(action), "{} should work on the blank page", action.name());
        }
        for view in [ZoomIn, ZoomOut, ScrollDown, NextPage, Quit, Open, Command, SearchForward, ToggleToc, ToggleFullscreen, Cancel] {
            assert!(!edits_document(view), "{}", view.name());
        }
    }

    #[test]
    fn the_recolor_override_beats_the_theme() {
        assert!(effective_recolor(None, true) && !effective_recolor(None, false));
        assert!(!effective_recolor(Some(false), true) && effective_recolor(Some(true), false));
        // A toggle flips what is in effect, and sticks whatever the theme says afterwards.
        let on = parse_flag("", effective_recolor(None, true)).unwrap();
        assert!(!on);
        assert!(!effective_recolor(Some(on), true) && !effective_recolor(Some(on), false));
    }

    #[test]
    fn a_flag_is_on_off_or_a_switch() {
        assert_eq!(parse_flag("on", true), Some(true));
        assert_eq!(parse_flag("off", false), Some(false));
        assert_eq!(parse_flag("", true), Some(false));
        assert_eq!(parse_flag("", false), Some(true));
        assert_eq!(parse_flag("maybe", true), None);
    }

    #[test]
    fn a_flag_ignores_the_current_state_for_on_off_and_rejects_near_misses() {
        assert_eq!(parse_flag("on", false), Some(true));
        assert_eq!(parse_flag("off", true), Some(false));
        for bad in ["ON", "Off", " on", "on ", "1", "true", "toggle"] {
            assert_eq!(parse_flag(bad, true), None, "{bad:?}");
            assert_eq!(parse_flag(bad, false), None, "{bad:?}");
        }
    }

    #[test]
    fn repeated_recolor_toggles_alternate_and_an_explicit_override_survives_theme_changes() {
        let mut over = None;
        let mut seen = vec![];
        for _ in 0..3 {
            let on = parse_flag("", effective_recolor(over, false)).unwrap();
            over = Some(on);
            seen.push(effective_recolor(over, false));
        }
        assert_eq!(seen, [true, false, true]);
        for theme in [true, false] {
            assert!(effective_recolor(Some(true), theme) && !effective_recolor(Some(false), theme));
        }
    }

    #[test]
    fn only_a_portal_within_reach_is_at_hand_and_the_nearest_of_those() {
        let at = |page, y| Anchor { page, y, x: 0.0 };
        let portal = |id, source| Portal { id, source, target: at(0, 0.0), target_rect: None };
        let tops = [0.0, 1000.0, 2000.0];
        let far = [portal(1, at(2, 900.0))];
        assert!(nearest_portal(&far, &tops, 1500.0, 400.0).is_none());
        let both = [portal(1, at(0, 100.0)), portal(2, at(1, 50.0)), portal(3, at(2, 900.0))];
        assert_eq!(nearest_portal(&both, &tops, 900.0, 800.0).map(|(p, end)| (p.id, end)), Some((2, End::Source)));
    }

    #[test]
    fn a_source_in_reach_beats_a_nearer_target_and_a_target_is_used_without_one() {
        let at = |page, y| Anchor { page, y, x: 0.0 };
        let tops = [0.0, 1000.0, 2000.0];
        let portals = [
            Portal { id: 1, source: at(0, 100.0), target: at(1, 400.0), target_rect: None },
            Portal { id: 2, source: at(0, 900.0), target: at(2, 900.0), target_rect: None },
        ];
        // The target of 1 is nearer, but the source of 2 is in reach too, and wins.
        assert_eq!(nearest_portal(&portals, &tops, 1380.0, 500.0).map(|(p, end)| (p.id, end)), Some((2, End::Source)));
        // Only a target in reach.
        assert_eq!(nearest_portal(&portals, &tops, 2800.0, 300.0).map(|(p, end)| (p.id, end)), Some((2, End::Target)));
        assert!(nearest_portal(&portals, &tops, 2800.0, 50.0).is_none());
    }

    #[test]
    fn a_short_portal_with_both_ends_in_reach_counts_as_the_nearer_end() {
        let at = |page, y| Anchor { page, y, x: 0.0 };
        let tops = [0.0, 1000.0];
        let portals = [Portal { id: 1, source: at(1, 0.0), target: at(1, 500.0), target_rect: None }];
        let end = |centre| nearest_portal(&portals, &tops, centre, 800.0).map(|(_, end)| end);
        // Gone from the start to the end: the start is still in reach, and the way on is back.
        assert_eq!(end(1500.0), Some(End::Target));
        assert_eq!(end(1000.0), Some(End::Source));
    }

    #[test]
    fn turning_the_pages_turns_every_kept_anchor() {
        let mut layout = Layout::new(vec![[600.0, 800.0], [600.0, 800.0]], 8.0);
        let at = |page, y, x| Anchor { page, y, x };
        let mut jumps = vec![at(0, 100.0, 0.0)];
        let mut side = Sidecar::default();
        side.marks.insert('a', at(1, 100.0, 0.0));
        side.bookmarks = vec![Bookmark { name: "a".into(), anchor: at(0, 700.0, 0.0) }, Bookmark { name: "b".into(), anchor: at(0, 50.0, 0.0) }];
        side.portals = vec![Portal { id: 1, source: at(0, 100.0, 0.0), target: at(1, 100.0, 0.0), target_rect: None }];
        let mut pending = PendingPortal { source: at(0, 100.0, 0.0), replacing: None };
        turn_anchors(&layout, 0, 90, &mut jumps, &mut side, Some(&mut pending));
        // A quarter turn: the point [300, 100] of the page is at [700, 300] on the turned one, whose width is 800.
        let turned = at(0, 300.0, 700.0 - 400.0);
        assert_eq!(jumps, [turned]);
        assert_eq!(pending.source, turned);
        assert_eq!(side.portals[0].source, turned);
        assert_eq!(side.marks[&'a'], Anchor { page: 1, ..turned });
        assert_eq!(side.portals[0].target, Anchor { page: 1, ..turned });
        // Re-sorted by the turned y: the first bookmark was at [300, 700] -> y 300, the second [300, 50] -> y 300; both are in order of page then y.
        assert!(side.bookmarks.windows(2).all(|w| (w[0].anchor.page, w[0].anchor.y) <= (w[1].anchor.page, w[1].anchor.y)));
        // And back again.
        layout.set_rotation(90);
        turn_anchors(&layout, 90, 0, &mut jumps, &mut side, Some(&mut pending));
        assert_eq!(jumps, [at(0, 100.0, 0.0)]);
        let marks: Vec<_> = side.bookmarks.iter().map(|b| (b.name.as_str(), b.anchor.y)).collect();
        assert_eq!(marks, [("b", 50.0), ("a", 700.0)]);
    }

    #[test]
    fn a_bookmark_list_is_sorted_again_after_a_turn() {
        let layout = Layout::new(vec![[600.0, 800.0]], 8.0);
        // At 0 the order is a (y 100), b (y 200). At 180 the y's flip, so b comes first.
        let mut side = Sidecar {
            bookmarks: vec![
                Bookmark { name: "a".into(), anchor: Anchor { page: 0, y: 100.0, x: 0.0 } },
                Bookmark { name: "b".into(), anchor: Anchor { page: 0, y: 200.0, x: 0.0 } },
            ],
            ..Default::default()
        };
        turn_anchors(&layout, 0, 180, &mut [], &mut side, None);
        assert_eq!(side.bookmarks.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["b", "a"]);
    }
}

#[cfg(test)]
mod turn_anchor_tests {
    use super::{PendingPortal, Portal, turn_anchors};
    use crate::store::{Bookmark, Sidecar};
    use crate::view::{Anchor, Layout};

    fn at(page: usize, y: f32, x: f32) -> Anchor {
        Anchor { page, y, x }
    }

    #[test]
    fn empty_collections_and_no_pending_portal_are_fine() {
        let layout = Layout::new(vec![[600.0, 800.0]], 8.0);
        let mut side = Sidecar::default();
        turn_anchors(&layout, 0, 90, &mut [], &mut side, None);
        assert_eq!(side, Sidecar::default());
        let empty = Layout::default();
        turn_anchors(&empty, 0, 90, &mut [], &mut side, None);
        assert_eq!(side, Sidecar::default());
    }

    #[test]
    fn an_anchor_past_the_last_page_is_left_alone_everywhere() {
        let layout = Layout::new(vec![[600.0, 800.0]], 8.0);
        let stray = at(5, 10.0, 4.0);
        let mut jumps = vec![stray];
        let mut side = Sidecar::default();
        side.marks.insert('a', stray);
        side.bookmarks.push(Bookmark { name: "b".into(), anchor: stray });
        side.portals.push(Portal { id: 1, source: stray, target: stray, target_rect: None });
        let mut pending = PendingPortal { source: stray, replacing: None };
        turn_anchors(&layout, 0, 90, &mut jumps, &mut side, Some(&mut pending));
        assert_eq!(jumps, [stray]);
        assert_eq!(side.marks[&'a'], stray);
        assert_eq!(side.bookmarks[0].anchor, stray);
        assert_eq!((side.portals[0].source, side.portals[0].target), (stray, stray));
        assert_eq!(pending.source, stray);
    }

    #[test]
    fn bookmarks_are_resorted_by_page_then_height_and_a_round_trip_restores_them() {
        let layout = Layout::new(vec![[600.0, 800.0], [600.0, 800.0]], 8.0);
        let mut side = Sidecar::default();
        // At 0 degrees these are in order; turned 180 the heights on page 0 reverse.
        for (i, y) in [100.0, 700.0].into_iter().enumerate() {
            side.bookmarks.push(Bookmark { name: format!("p0-{i}"), anchor: at(0, y, 0.0) });
        }
        side.bookmarks.push(Bookmark { name: "p1".into(), anchor: at(1, 50.0, 0.0) });
        let before = side.bookmarks.clone();
        turn_anchors(&layout, 0, 180, &mut [], &mut side, None);
        let names: Vec<_> = side.bookmarks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["p0-1", "p0-0", "p1"]);
        assert_eq!(side.bookmarks[0].anchor.y, 100.0);
        turn_anchors(&layout, 180, 0, &mut [], &mut side, None);
        assert_eq!(side.bookmarks, before);
    }

    #[test]
    fn nan_heights_do_not_panic_the_sort() {
        let layout = Layout::new(vec![[600.0, 800.0]], 8.0);
        let mut side = Sidecar::default();
        for y in [f32::NAN, 1.0, f32::INFINITY, -f32::INFINITY] {
            side.bookmarks.push(Bookmark { name: "n".into(), anchor: at(0, y, 0.0) });
        }
        turn_anchors(&layout, 0, 90, &mut [], &mut side, None);
        assert_eq!(side.bookmarks.len(), 4);
    }
}

#[cfg(test)]
mod sign_tests {
    use super::{
        FieldSign, Placing, SignChoice, apply_annotation_edit, field_sign_extent, free_sign_extent, placing, sign_choice, sign_strokes, sign_target,
    };
    use crate::app::Edit;
    use crate::app::SignPlace;
    use crate::app::{FillItem, PlaceItem, PlaceState};
    use crate::store::Annotation;

    fn signing(
        annotations: &[Annotation],
        id: u64,
        saved: &crate::store::Strokes,
        place: SignPlace,
        fill_size: f32,
        old: Option<u64>,
    ) -> (Edit, Vec<Annotation>) {
        let (page, strokes, width) = sign_strokes(saved, place, fill_size, [0.0, 0.0]);
        super::signing(annotations, id, page, strokes, width, old)
    }

    const FIELD: SignPlace = SignPlace::Field(0, [0.0, 0.0, 100.0, 40.0]);

    fn saved() -> crate::store::Strokes {
        vec![vec![[0.0, 0.0], [1.0, 0.5]], vec![[0.2, 0.1]]]
    }

    #[test]
    fn a_field_signature_with_no_offset_is_the_capped_aligned_fit() {
        let rect = [30.0, 50.0, 530.0, 150.0];
        let (page, strokes, _) = sign_strokes(&saved(), SignPlace::Field(2, rect), 10.0, [0.0, 0.0]);
        assert_eq!(page, 2);
        assert_eq!(strokes, crate::store::fit_signature(&saved(), rect, 125.0));
        let [l, _, r, b] = crate::store::signature_extent(&strokes).unwrap();
        assert!((r - l - 125.0).abs() < 1e-3, "capped at twelve and a half times the size");
        assert!((l - 34.0).abs() < 1e-3 && (b - 146.0).abs() < 1e-3, "left aligned on the bottom with a margin");
    }

    #[test]
    fn a_tall_free_signature_kept_on_the_page_by_its_own_extent_lies_inside_it() {
        // Twice as tall as wide, so its height, not its width, decides where the page's edge is.
        let tall = vec![vec![[0.0, 0.0], [0.5, 1.0]], vec![[0.25, 0.5]]];
        let (size, page) = (10.0, [300.0, 200.0]);
        let extent = free_sign_extent(Some(&tall), size);
        assert!(crate::hint::fits_page(extent, page));
        for chosen in [[299.0, 199.0], [0.0, 0.0], [150.0, 100.0]] {
            let at = crate::hint::keep_inside(chosen, extent, page);
            let (_, strokes, pen) = sign_strokes(&tall, SignPlace::At(0, at), size, [0.0, 0.0]);
            let [l, t, r, b] = crate::store::signature_extent(&strokes).expect("strokes");
            let half = pen / 2.0;
            assert!(l - half >= -1e-3 && t - half >= -1e-3 && r + half <= page[0] + 1e-3 && b + half <= page[1] + 1e-3, "{chosen:?}");
        }
    }

    #[test]
    fn placing_a_field_signature_chosen_at_a_page_edge_signs_it_where_it_is_shown_on_the_page() {
        let (rect, page, size) = ([10.0, 10.0, 200.0, 60.0], [300.0, 400.0], 12.0);
        let extent = field_sign_extent(&saved(), rect, size);
        // Whether the strokes, `pen` wide, lie on the page.
        let on_page = |strokes: &crate::store::Strokes, pen: f32| {
            let [l, t, r, b] = crate::store::signature_extent(strokes).expect("strokes");
            let half = pen / 2.0;
            l - half >= -1e-3 && t - half >= -1e-3 && r + half <= page[0] + 1e-3 && b + half <= page[1] + 1e-3
        };
        // Two places at the page's corners, which the chosen place itself would leave, and the field's own corner.
        for (chosen, at_edge) in [([299.0, 399.0], true), ([0.0, 0.0], true), ([rect[0], rect[3]], false)] {
            let field = Some(FieldSign { rect, old: Some(7) });
            let state = PlaceState { page: 0, at: chosen, item: PlaceItem::Fill(FillItem::Sign), field };
            let Placing::Sign { place, offset, old } = placing(state, extent, Some(page)) else { panic!("a signature") };
            assert_eq!(old, Some(7));
            let (_, strokes, width) = sign_strokes(&saved(), place, size, offset);
            assert!(on_page(&strokes, width), "{chosen:?}: Enter's strokes, pen included, lie on the page");
            if at_edge {
                let (place, offset) = sign_target(0, chosen, field);
                let (_, unshown, _) = sign_strokes(&saved(), place, size, offset);
                assert!(!on_page(&unshown, 0.0), "{chosen:?}: the chosen place itself would leave it");
            }
        }
    }

    #[test]
    fn a_field_offset_shifts_every_point_by_exactly_that_offset() {
        let rect = [30.0, 50.0, 130.0, 90.0];
        let (_, base, _) = sign_strokes(&saved(), SignPlace::Field(0, rect), 12.0, [0.0, 0.0]);
        let (_, moved, _) = sign_strokes(&saved(), SignPlace::Field(0, rect), 12.0, [7.0, -3.0]);
        assert_eq!(base.len(), moved.len());
        for (a, b) in base.iter().flatten().zip(moved.iter().flatten()) {
            assert!((b[0] - a[0] - 7.0).abs() < 1e-3 && (b[1] - a[1] + 3.0).abs() < 1e-3);
        }
    }

    #[test]
    fn the_pen_width_is_the_same_for_the_preview_and_the_signing() {
        let (_, strokes, width) = sign_strokes(&saved(), FIELD, 12.0, [0.0, 0.0]);
        assert_eq!(width, crate::store::field_pen_width(&strokes));
        let (_, _, moved) = sign_strokes(&saved(), FIELD, 12.0, [9.0, 9.0]);
        assert_eq!(width, moved, "moving the preview does not change the pen");
        let (_, _, free) = sign_strokes(&saved(), SignPlace::At(0, [5.0, 5.0]), 12.0, [0.0, 0.0]);
        assert_eq!(free, 1.2, "a free signature's pen is a tenth of the size");
    }

    #[test]
    fn signing_over_an_old_one_is_one_group_and_otherwise_a_plain_addition() {
        let old = Annotation::Signature { id: 1, page: 0, strokes: vec![vec![[0.0, 0.0]]], width: 1.0 };
        let (edit, _) = super::signing(std::slice::from_ref(&old), 2, 0, saved(), 1.0, Some(1));
        let Edit::Group(steps) = edit else { panic!("one group") };
        assert!(matches!(&steps[..], [Edit::Removed(r), Edit::Added(a)] if r[0].id() == 1 && a[0].id() == 2));
        let (edit, list) = super::signing(std::slice::from_ref(&old), 2, 0, saved(), 1.0, None);
        assert!(matches!(&edit, Edit::Added(a) if a.len() == 1 && a[0].id() == 2));
        assert_eq!(list.len(), 2);
        // An old id that is not in the list is also a plain addition.
        let (edit, _) = super::signing(&[old], 3, 0, saved(), 1.0, Some(99));
        assert!(matches!(edit, Edit::Added(_)));
    }

    #[test]
    fn signing_is_decided_by_what_is_signed_saved_and_there() {
        let saved = vec![vec![[0.0, 0.0], [1.0, 0.5]]];
        let at = SignPlace::At(2, [5.0, 6.0]);
        assert!(matches!(sign_choice(true, Some(&saved), None, FIELD), SignChoice::Refuse(_)));
        assert!(matches!(sign_choice(true, None, Some(3), FIELD), SignChoice::Refuse(_)));
        assert_eq!(sign_choice(false, None, None, FIELD), SignChoice::OpenPad(FIELD), "the pad remembers the field");
        assert_eq!(sign_choice(false, None, None, at), SignChoice::OpenPad(at), "and the point");
        assert_eq!(sign_choice(false, None, Some(3), FIELD), SignChoice::OpenPad(FIELD));
        assert_eq!(sign_choice(false, Some(&saved), None, FIELD), SignChoice::Sign(FIELD));
        assert_eq!(sign_choice(false, Some(&saved), None, at), SignChoice::Sign(at));
        assert_eq!(sign_choice(false, Some(&saved), Some(3), FIELD), SignChoice::Replace(3, FIELD));
    }

    #[test]
    fn a_finished_pad_signs_into_the_field_it_remembers() {
        // What the pad does once done is `sign_choice` with a saved signature, now there.
        let saved = vec![vec![[0.0, 0.0], [1.0, 0.5]]];
        let SignChoice::Sign(place) = sign_choice(false, Some(&saved), None, FIELD) else { panic!("signs") };
        let (_, list) = signing(&[], 1, &saved, place, 12.0, None);
        let Annotation::Signature { strokes, .. } = &list[0] else { panic!("a signature") };
        let xs = strokes.iter().flatten().map(|p| p[0]);
        assert!(xs.clone().all(|x| (0.0..=100.0).contains(&x)), "inside the field, not at a point");
    }

    #[test]
    fn the_pen_follows_the_fit_for_a_field_and_not_for_a_point() {
        let saved = vec![vec![[0.0, 0.0], [1.0, 0.5]]];
        let width = |place| match &signing(&[], 1, &saved, place, 12.0, None).1[0] {
            Annotation::Signature { width, .. } => *width,
            _ => panic!("a signature"),
        };
        assert!(width(SignPlace::Field(0, [0.0, 0.0, 400.0, 200.0])) > width(SignPlace::Field(0, [0.0, 0.0, 40.0, 20.0])));
        assert_eq!(width(SignPlace::At(0, [0.0, 0.0])), 1.2);
    }

    #[test]
    fn a_field_signature_is_capped_by_the_fill_size_and_moves_with_the_offset() {
        let saved = vec![vec![[0.0, 0.0], [1.0, 0.5]]];
        let field = SignPlace::Field(0, [0.0, 0.0, 1000.0, 500.0]);
        let width = |size: f32, offset| {
            let (_, strokes, _) = sign_strokes(&saved, field, size, offset);
            let xs: Vec<f32> = strokes.iter().flatten().map(|p| p[0]).collect();
            (xs.iter().cloned().fold(f32::MAX, f32::min), xs.iter().cloned().fold(f32::MIN, f32::max))
        };
        let (l, r) = width(10.0, [0.0, 0.0]);
        assert!((r - l - 125.0).abs() < 1e-3, "at most twelve and a half times the size");
        assert!(width(20.0, [0.0, 0.0]).1 - width(20.0, [0.0, 0.0]).0 > r - l, "larger when the size grows");
        let (l2, _) = width(10.0, [30.0, 0.0]);
        assert!((l2 - l - 30.0).abs() < 1e-3, "the offset moves it");
    }

    #[test]
    fn signing_over_a_signature_undoes_and_redoes_as_one_step() {
        let saved = vec![vec![[0.0, 0.0], [1.0, 0.5]]];
        let sig = |id| Annotation::Signature { id, page: 0, strokes: vec![vec![[10.0, 10.0], [60.0, 30.0]]], width: 1.0 };
        let note = Annotation::Signature { id: 9, page: 1, strokes: vec![vec![[0.0, 0.0]]], width: 1.0 };
        let before = vec![note.clone(), sig(1)];
        let ids = |list: &[Annotation]| list.iter().map(Annotation::id).collect::<Vec<_>>();
        let (edit, mut list) = signing(&before, 2, &saved, FIELD, 12.0, Some(1));
        assert_eq!(ids(&list), [9, 2], "the old one is swapped for the new");
        let mut keep = |e| e;
        let undone = apply_annotation_edit(&mut list, edit, &mut keep);
        assert_eq!(ids(&list), [9, 1], "one undo brings the old one back");
        apply_annotation_edit(&mut list, undone, &mut keep);
        assert_eq!(ids(&list), [9, 2], "redo signs again");
        // Without one there, it is a plain addition.
        let (edit, mut list) = signing(&before, 3, &saved, FIELD, 12.0, None);
        assert_eq!(ids(&list), [9, 1, 3]);
        apply_annotation_edit(&mut list, edit, &mut keep);
        assert_eq!(ids(&list), [9, 1]);
    }

    #[test]
    fn a_group_is_applied_last_step_first_and_hands_back_the_opposite_group() {
        let sig = |id| Annotation::Signature { id, page: 0, strokes: vec![vec![[0.0, 0.0]]], width: 1.0 };
        let mut keep = |e| e;
        // Added then Removed of the same item: undone last step first, the item is added back and then taken out again.
        let mut list = vec![sig(1)];
        let opposite = apply_annotation_edit(&mut list, Edit::Group(vec![Edit::Added(vec![sig(1)]), Edit::Removed(vec![sig(1)])]), &mut keep);
        assert_eq!(list.iter().map(Annotation::id).collect::<Vec<_>>(), Vec::<u64>::new(), "steps run in reverse");
        let Edit::Group(steps) = opposite else { panic!("a group comes back") };
        assert!(matches!(steps[0], Edit::Added(_)) && matches!(steps[1], Edit::Removed(_)), "the opposite is in the order the steps were undone");
    }
}
