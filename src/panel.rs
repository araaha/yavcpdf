//! The list panels: the pickers of the contents, the bookmarks and the annotations, and the keys, wheel and clicks they share with `:info`.
use std::ops::Range;

use egui::{CursorIcon, Pos2, Response};

use crate::app::{App, Mode};
use crate::chrome::{ListLayout, ListView};
use crate::field::Field;
use crate::form::{clamp_selected, keep_visible, scrolled, wheel_step};
use crate::info::Line;
use crate::keymap::{Action, Keymap, Sequence, Stroke};
use crate::store;
use crate::view::Anchor;

/// The state of a picker, shared by the contents, the bookmarks and the annotations.
#[derive(Clone, Debug, Default)]
pub struct PickerState {
    /// The highlighted row, as an index into the list the picker shows.
    pub selected: usize,
    /// The first row shown, as a place in the rows the filter lets through.
    pub first: usize,
    /// The part of a row the wheel has moved the list by and not yet scrolled.
    pub wheel_rest: f32,
    pub filter: Field,
    pub filtering: bool,
}

impl PickerState {
    /// Whether the filter row is shown: while typing in it, and while it holds something.
    pub fn filter_shown(&self) -> bool {
        self.filtering || !self.filter.is_empty()
    }

    /// What the picker shows, given the rows the filter lets through.
    pub fn view(&self, rows: &[usize]) -> ListView<'_> {
        let at = rows.iter().position(|r| *r >= self.selected).unwrap_or(0);
        ListView { header: None, filter: self.filter_shown().then_some(&self.filter), len: rows.len(), at, first: Some(self.first) }
    }
}

/// What a key does to the open picker, beyond changing its state.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    None,
    /// Go to the row at this index of the list.
    Jump(usize),
    /// Delete the row at this index.
    Delete(usize),
    /// Edit the row at this index, in the annotations.
    Edit(usize),
    Close,
}

/// Moves the highlight to the next row left at or after it, or the last one.
pub fn settle(rows: &[usize], state: &mut PickerState) {
    if let Some(row) = rows.iter().find(|r| **r >= state.selected).or(rows.last()) {
        state.selected = *row;
    }
}

/// Applies a key to `state`, given the rows (as indices) that a filter lets through. A deletion is left to the caller, which then settles.
pub fn key_step(rows_for: &dyn Fn(&str) -> Vec<usize>, state: &mut PickerState, stroke: &Stroke, keymap: &Keymap) -> Outcome {
    let rows = rows_for(&state.filter.text);
    let at = rows.iter().position(|r| *r >= state.selected).unwrap_or(0);
    let last = rows.len().saturating_sub(1);
    let here = rows.get(at).copied();
    let mut moved = None;
    if keymap.cancels(stroke) {
        if !state.filtering {
            return Outcome::Close;
        }
        state.filtering = false;
        state.filter = Field::default();
    } else if stroke.is("cr") {
        return here.map_or(Outcome::None, Outcome::Jump);
    } else if stroke.is_ctrl("n") || stroke.is("down") {
        moved = Some((at + 1).min(last));
    } else if stroke.is_ctrl("p") || stroke.is("up") {
        moved = Some(at.saturating_sub(1));
    } else if stroke.is_ctrl("d") {
        moved = Some((at + 10).min(last));
    } else if stroke.is_ctrl("u") {
        moved = Some(at.saturating_sub(10));
    } else if state.filtering {
        // Delete and a typed `d` edit the field here.
        if let Some(edit) = keymap.edit(stroke) {
            state.filter.apply(edit);
        } else if let Some(c) = stroke.text() {
            state.filter.insert(c.encode_utf8(&mut [0; 4]));
        }
    } else if stroke.is("del") {
        return here.map_or(Outcome::None, Outcome::Delete);
    } else {
        match stroke.text() {
            Some('j') => moved = Some((at + 1).min(last)),
            Some('k') => moved = Some(at.saturating_sub(1)),
            Some('g') => moved = Some(0),
            Some('G') => moved = Some(last),
            Some('/') => state.filtering = true,
            Some('d') => return here.map_or(Outcome::None, Outcome::Delete),
            Some('l') => return here.map_or(Outcome::None, Outcome::Jump),
            Some('e') => return here.map_or(Outcome::None, Outcome::Edit),
            Some('q') => return Outcome::Close,
            _ => {}
        }
    }
    // The rows may have changed (a filter edit): the highlight moves to the next one left.
    let rows = rows_for(&state.filter.text);
    if let Some(row) = moved.and_then(|m| rows.get(m)) {
        state.selected = *row;
    }
    settle(&rows, state);
    Outcome::None
}

/// The first row shown after a key, so that the highlight is in view.
pub fn keep_highlight(state: &PickerState, rows: &[usize], fits: usize) -> usize {
    let at = rows.iter().position(|r| *r == state.selected).unwrap_or(0);
    keep_visible(state.first, at, fits, rows.len())
}

/// The wheel's step on a list of `len` rows, from the first row `layout` shows and the unspent `rest`.
pub fn scroll_wheel(layout: &ListLayout, rest: f32, pixels_y: f32, len: usize) -> (usize, f32) {
    wheel_step(layout.first, rest, pixels_y, layout.row_height, layout.fits, len)
}

/// The wheel over a picker scrolls its list, and when it moved, the highlight is moved into view.
pub fn wheel(state: &mut PickerState, layout: &ListLayout, rows: &[usize], pixels_y: f32) {
    let before = layout.first;
    (state.first, state.wheel_rest) = scroll_wheel(layout, state.wheel_rest, pixels_y, rows.len());
    if state.first != before {
        let at = rows.iter().position(|r| *r >= state.selected).unwrap_or(0);
        let at = clamp_selected(at, state.first, layout.fits, rows.len());
        state.selected = rows.get(at).copied().unwrap_or(state.selected);
    }
}

/// Where the `:info` panel is: the highlighted row and the first display line shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InfoPlace {
    pub selected: usize,
    pub first: usize,
}

/// What a key does to the `:info` panel.
#[derive(Debug, PartialEq)]
pub enum InfoStep {
    Close,
    /// Copy the highlighted row's value.
    Yank,
    /// Where the panel is afterwards.
    To(InfoPlace),
}

/// The display lines of a row, which follow one another.
pub fn row_span(lines: &[Line], row: usize) -> Range<usize> {
    let start = lines.partition_point(|l| l.row < row);
    start..lines.partition_point(|l| l.row <= row)
}

/// The first line shown, moved as little as shows all of a row on the lines `span`. A row taller than the `fits`
/// lines is entered at its top from above and at its bottom from below.
pub fn reveal(first: usize, span: Range<usize>, fits: usize, len: usize) -> usize {
    let bottom = span.end.saturating_sub(fits);
    first.clamp(span.start.min(bottom), span.start.max(bottom)).min(len.saturating_sub(fits))
}

/// A step down (or up): through the rest of a highlighted row that is taller than the panel and runs off that
/// side, else to the next row. At the last (or first) row, what is cut off of it is brought into view.
fn info_move(place: InfoPlace, down: bool, fits: usize, lines: &[Line]) -> InfoPlace {
    let span = row_span(lines, place.selected);
    let hidden = if down { span.end > place.first + fits } else { span.start < place.first };
    if span.len() > fits && hidden {
        let by = if down { 1 } else { -1 };
        return InfoPlace { first: scrolled(place.first, by, fits, lines.len()), ..place };
    }
    let last = lines.last().map_or(0, |l| l.row);
    let selected = if down { (place.selected + 1).min(last) } else { place.selected.saturating_sub(1) };
    InfoPlace { selected, first: reveal(place.first, row_span(lines, selected), fits, lines.len()) }
}

/// The last row highlighted: shown from its top when it is taller than the panel, else all of it.
fn info_end(first: usize, fits: usize, lines: &[Line]) -> InfoPlace {
    let selected = lines.last().map_or(0, |l| l.row);
    let span = row_span(lines, selected);
    let first = if span.len() > fits { span.start } else { reveal(first, span, fits, lines.len()) };
    InfoPlace { selected, first }
}

/// Feeds a key to the `yank` bindings, after the `pending` ones: whether it completes one (`Exact`), is held as
/// the start of one (`Prefix`) or is no part of one. A key that does not continue those held drops them and
/// counts on its own.
fn yank_keys(pending: &mut Vec<Stroke>, stroke: &Stroke, keymap: &Keymap) -> Sequence {
    pending.push(stroke.clone());
    let mut found = keymap.sequence(pending, Action::Yank);
    if found == Sequence::Unbound {
        pending.clear();
        pending.push(stroke.clone());
        found = keymap.sequence(pending, Action::Yank);
    }
    if found != Sequence::Prefix {
        pending.clear();
    }
    found
}

/// A key that moves in the `:info` panel, applied; any other leaves it where it is.
fn info_navigate(place: InfoPlace, fits: usize, lines: &[Line], stroke: &Stroke) -> InfoPlace {
    if stroke.is_ctrl("n") || stroke.is("down") || stroke.text() == Some('j') {
        info_move(place, true, fits, lines)
    } else if stroke.is_ctrl("p") || stroke.is("up") || stroke.text() == Some('k') {
        info_move(place, false, fits, lines)
    } else if stroke.text() == Some('g') {
        InfoPlace { selected: 0, first: 0 }
    } else if stroke.text() == Some('G') {
        info_end(place.first, fits, lines)
    } else {
        place
    }
}

/// Applies a key to the `:info` panel, which shows `fits` of the `lines`. The keys that close it come first, even
/// in the middle of a sequence, then those of the `yank` bindings, held in `pending`, then those that move.
pub fn info_step(place: InfoPlace, fits: usize, lines: &[Line], pending: &mut Vec<Stroke>, stroke: &Stroke, keymap: &Keymap) -> InfoStep {
    if keymap.cancels(stroke) || stroke.is_ctrl("c") || stroke.text() == Some('q') {
        pending.clear();
        return InfoStep::Close;
    }
    match yank_keys(pending, stroke, keymap) {
        Sequence::Exact => InfoStep::Yank,
        Sequence::Prefix => InfoStep::To(place),
        Sequence::Unbound => InfoStep::To(info_navigate(place, fits, lines, stroke)),
    }
}

/// The highlight after the wheel scrolled: it stays while any of its row is in view, else it goes to the row of the
/// nearest line shown.
pub fn info_follow(place: InfoPlace, fits: usize, lines: &[Line]) -> usize {
    let span = row_span(lines, place.selected);
    let nearest = if span.end <= place.first {
        lines.get(place.first)
    } else if span.start >= place.first + fits {
        lines.get((place.first + fits).min(lines.len()).saturating_sub(1))
    } else {
        None
    };
    nearest.map_or(place.selected, |l| l.row)
}

/// Where a click on a panel landed.
#[derive(Debug, PartialEq)]
pub enum Click {
    Outside,
    /// On this row, as a place in the rows.
    Row(usize),
    /// In the panel but on no row.
    Inside,
}

/// Where a click at `at` landed on a panel of `len` rows.
pub fn click(layout: &ListLayout, len: usize, at: Pos2) -> Click {
    if !layout.rect.contains(at) {
        return Click::Outside;
    }
    let hit = (layout.first..len).take(layout.fits).find(|&i| App::list_row_rect(layout, i).contains(at));
    hit.map_or(Click::Inside, Click::Row)
}

/// The three pickers, which differ in the list they show and what they do with a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picker {
    Contents,
    Bookmarks,
    Annotations,
}

impl Picker {
    fn state(self, mode: &Mode) -> Option<&PickerState> {
        match (self, mode) {
            (Picker::Contents, Mode::Toc(state)) | (Picker::Bookmarks, Mode::Bookmarks(state)) | (Picker::Annotations, Mode::Annotations(state)) => {
                Some(state)
            }
            _ => None,
        }
    }

    fn state_mut(self, mode: &mut Mode) -> Option<&mut PickerState> {
        match (self, mode) {
            (Picker::Contents, Mode::Toc(state)) | (Picker::Bookmarks, Mode::Bookmarks(state)) | (Picker::Annotations, Mode::Annotations(state)) => {
                Some(state)
            }
            _ => None,
        }
    }

    fn mode(self, state: PickerState) -> Mode {
        match self {
            Picker::Contents => Mode::Toc(state),
            Picker::Bookmarks => Mode::Bookmarks(state),
            Picker::Annotations => Mode::Annotations(state),
        }
    }

    /// The rows the filter lets through, as indices.
    fn rows(self, app: &App, filter: &str) -> Vec<usize> {
        match self {
            Picker::Contents => app.toc_rows(filter),
            Picker::Bookmarks => store::bookmark_rows(&app.side.bookmarks, filter),
            Picker::Annotations => crate::annotations::rows(&crate::annotations::items(&app.side.annotations), filter),
        }
    }

    fn len(self, app: &App) -> usize {
        match self {
            Picker::Contents => app.doc.toc.len(),
            Picker::Bookmarks => app.side.bookmarks.len(),
            Picker::Annotations => app.side.annotations.len(),
        }
    }

    /// The row to highlight on opening: the last at or before `page`.
    fn initial(self, app: &App, page: usize) -> usize {
        match self {
            Picker::Contents => app.doc.toc.iter().rposition(|e| e.page <= page).unwrap_or(0),
            Picker::Bookmarks => app.side.bookmarks.iter().rposition(|b| b.anchor.page <= page).unwrap_or(0),
            Picker::Annotations => crate::annotations::items(&app.side.annotations).iter().rposition(|i| i.page <= page).unwrap_or(0),
        }
    }

    fn nothing(self) -> &'static str {
        match self {
            Picker::Contents => "this document has no table of contents",
            Picker::Bookmarks => "no bookmarks",
            Picker::Annotations => "no annotations",
        }
    }

    fn go(self, app: &mut App, index: usize) {
        app.mode = Mode::Normal;
        match self {
            Picker::Contents => app.toc_go(index),
            Picker::Bookmarks => {
                if let Some(b) = app.side.bookmarks.get(index) {
                    app.jump_to(b.anchor);
                }
            }
            Picker::Annotations => {
                if let Some(item) = crate::annotations::items(&app.side.annotations).get(index) {
                    app.jump_to_point(Anchor { page: item.page, y: item.bounds[1], x: app.view.x });
                }
            }
        }
    }

    /// Edits the annotation of the row at `index`, which closes the list; the other lists have nothing to edit.
    fn edit(self, app: &mut App, index: usize) {
        if self != Picker::Annotations {
            return;
        }
        if let Some(item) = crate::annotations::items(&app.side.annotations).get(index) {
            let id = item.id;
            app.mode = Mode::Normal;
            app.start_edit(id, app.config.view.follow_centred);
        }
    }

    /// Deletes the row at `index`, saying so. Whether anything was deleted.
    fn delete(self, app: &mut App, index: usize) -> bool {
        match self {
            Picker::Contents => return false,
            Picker::Bookmarks => {
                let Some(gone) = store::remove_bookmark(&mut app.side.bookmarks, index) else { return false };
                app.mark_dirty();
                app.say(format!("bookmark {} deleted", gone.name));
            }
            Picker::Annotations => {
                let list = crate::annotations::items(&app.side.annotations);
                let Some(item) = list.get(index) else { return false };
                app.remove_annotation(item.id);
                app.say(format!("{} deleted", item.kind));
            }
        }
        true
    }
}

impl App {
    /// Opens the picker, with the highlight on the last row at or before the view.
    pub fn open_picker(&mut self, picker: Picker) {
        let len = picker.len(self);
        if len == 0 {
            self.say(picker.nothing());
            return;
        }
        let page = self.view.current_page(&self.doc.layout);
        let selected = picker.initial(self, page);
        let mut state = PickerState { selected, ..Default::default() };
        state.first = match picker {
            // The contents open with the current entry in the middle.
            Picker::Contents => self.list_layout(false, false, len, selected, None).first,
            _ => keep_visible(0, selected, self.picker_layout(&state, len).fits, len),
        };
        self.mode = picker.mode(state);
    }

    /// The layout of a picker showing `len` rows for `state`, as drawn.
    pub fn picker_layout(&self, state: &PickerState, len: usize) -> ListLayout {
        self.list_layout(false, state.filter_shown(), len, 0, Some(state.first))
    }

    pub fn picker_key(&mut self, picker: Picker, stroke: &Stroke) {
        let Some(state) = picker.state(&self.mode) else { return };
        // Tab, which opens the contents, closes them too.
        if picker == Picker::Contents && !state.filtering && stroke.is("tab") {
            self.mode = Mode::Normal;
            return;
        }
        let mut state = state.clone();
        let rows = match key_step(&|filter| picker.rows(self, filter), &mut state, stroke, &self.keymap) {
            Outcome::Close => {
                self.mode = Mode::Normal;
                return;
            }
            Outcome::Jump(row) => {
                picker.go(self, row);
                return;
            }
            Outcome::Edit(row) => {
                picker.edit(self, row);
                return;
            }
            Outcome::Delete(row) => {
                if picker.delete(self, row) && picker.len(self) == 0 {
                    self.mode = Mode::Normal;
                    return;
                }
                let rows = picker.rows(self, &state.filter.text);
                settle(&rows, &mut state);
                rows
            }
            Outcome::None => picker.rows(self, &state.filter.text),
        };
        state.first = keep_highlight(&state, &rows, self.picker_layout(&state, rows.len()).fits);
        self.mode = picker.mode(state);
    }

    /// The wheel over the open picker scrolls its list; elsewhere it does nothing.
    pub fn picker_wheel(&mut self, picker: Picker, pixels_y: f32, at: Option<Pos2>) {
        let Some(state) = picker.state(&self.mode) else { return };
        let rows = picker.rows(self, &state.filter.text);
        let layout = self.picker_layout(state, rows.len());
        if !at.is_some_and(|p| layout.rect.contains(p)) {
            return;
        }
        if let Some(state) = picker.state_mut(&mut self.mode) {
            wheel(state, &layout, &rows, pixels_y);
        }
    }

    /// A click on a row jumps to it; one outside the panel closes it. The page gets no clicks meanwhile.
    pub fn picker_pointer(&mut self, picker: Picker, ctx: &egui::Context, response: &Response) {
        ctx.set_cursor_icon(CursorIcon::Default);
        let Some(at) = response.interact_pointer_pos().filter(|_| response.clicked()) else { return };
        let Some(state) = picker.state(&self.mode) else { return };
        let rows = picker.rows(self, &state.filter.text);
        let layout = self.picker_layout(state, rows.len());
        match click(&layout, rows.len(), at) {
            Click::Outside => {
                self.mode = Mode::Normal;
                self.transient.choice_closed = Some((ctx.input(|i| i.time), at));
            }
            Click::Row(i) => {
                picker.go(self, rows[i]);
                // Jumped by a click: its double click must not land on the page.
                self.transient.choice_closed = Some((ctx.input(|i| i.time), at));
            }
            Click::Inside => {}
        }
    }

    pub fn info_key(&mut self, ctx: &egui::Context, stroke: &Stroke) {
        let Mode::Info(state) = &self.mode else { return };
        let fits = self.info_layout(state.lines.len(), state.first).fits;
        let Mode::Info(state) = &mut self.mode else { return };
        let place = InfoPlace { selected: state.selected, first: state.first };
        match info_step(place, fits, &state.lines, &mut state.pending, stroke, &self.keymap) {
            InfoStep::Close => self.mode = Mode::Normal,
            InfoStep::Yank => self.copy_info_value(ctx),
            InfoStep::To(to) => {
                if let Mode::Info(state) = &mut self.mode {
                    (state.selected, state.first) = (to.selected, to.first);
                }
            }
        }
    }

    /// Copies the highlighted value; the panel stays open.
    fn copy_info_value(&mut self, ctx: &egui::Context) {
        let Mode::Info(state) = &self.mode else { return };
        let Some(text) = state.selected_value().map(str::to_owned) else { return };
        let chars = text.chars().count();
        ctx.copy_text(text);
        self.say(format!("copied {chars} characters"));
    }

    /// The wheel scrolls the panel, and when it moved, the highlight is moved into view.
    pub fn info_wheel(&mut self, pixels_y: f32) {
        let Mode::Info(state) = &self.mode else { return };
        let layout = self.info_layout(state.lines.len(), state.first);
        if let Mode::Info(state) = &mut self.mode {
            (state.first, state.wheel_rest) = scroll_wheel(&layout, state.wheel_rest, pixels_y, state.lines.len());
            if state.first != layout.first {
                state.pending.clear();
                let place = InfoPlace { selected: state.selected, first: state.first };
                state.selected = info_follow(place, layout.fits, &state.lines);
            }
        }
    }

    /// A click on a row highlights it; one outside the panel closes it. The page gets no clicks meanwhile.
    pub fn info_pointer(&mut self, ctx: &egui::Context, response: &Response) {
        ctx.set_cursor_icon(CursorIcon::Default);
        let Some(at) = response.interact_pointer_pos().filter(|_| response.clicked()) else { return };
        if let Mode::Info(state) = &mut self.mode {
            state.pending.clear();
        }
        let Mode::Info(state) = &self.mode else { return };
        let layout = self.info_layout(state.lines.len(), state.first);
        match click(&layout, state.lines.len(), at) {
            Click::Outside => {
                self.mode = Mode::Normal;
                self.transient.choice_closed = Some((ctx.input(|i| i.time), at));
            }
            Click::Row(i) => {
                if let Mode::Info(state) = &mut self.mode {
                    state.selected = state.lines.get(i).map_or(state.selected, |l| l.row);
                }
            }
            Click::Inside => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use egui::{Rect, pos2, vec2};

    fn keymap() -> Keymap {
        Keymap::new(&Config::load_str("").unwrap().keys, &Default::default()).0
    }

    fn key(name: &str) -> Stroke {
        crate::keymap::parse_sequence(name).unwrap().remove(0)
    }

    /// A layout whose rows are 10 high from y = 20, three of them fitting, the first being `first`.
    fn layout(first: usize) -> ListLayout {
        ListLayout { rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 60.0)), top: 20.0, row_height: 10.0, first, fits: 3 }
    }

    #[test]
    fn keep_highlight_scrolls_to_the_highlighted_row() {
        let rows: Vec<usize> = (0..10).collect();
        let state = PickerState { selected: 5, first: 0, ..Default::default() };
        assert_eq!(keep_highlight(&state, &rows, 3), 3);
        let state = PickerState { selected: 1, first: 4, ..Default::default() };
        assert_eq!(keep_highlight(&state, &rows, 3), 1);
        let state = PickerState { selected: 9, first: 0, ..Default::default() };
        assert_eq!(keep_highlight(&state, &[], 3), 0, "no rows: nothing to scroll");
    }

    #[test]
    fn the_wheel_scrolls_and_moves_the_highlight_into_view() {
        let rows: Vec<usize> = (0..10).collect();
        let mut state = PickerState::default();
        // Two rows down: the highlight on row 0 follows to the first row shown.
        wheel(&mut state, &layout(0), &rows, -20.0);
        assert_eq!((state.first, state.selected), (2, 2));
        // A highlight already in view stays.
        let mut state = PickerState { selected: 4, first: 2, ..Default::default() };
        wheel(&mut state, &layout(2), &rows, -10.0);
        assert_eq!((state.first, state.selected), (3, 4));
        // Up to the top.
        wheel(&mut state, &layout(3), &rows, 100.0);
        assert_eq!((state.first, state.selected), (0, 2));
    }

    #[test]
    fn the_wheel_that_does_not_scroll_leaves_the_highlight() {
        let rows: Vec<usize> = (0..10).collect();
        let mut state = PickerState { selected: 7, ..Default::default() };
        wheel(&mut state, &layout(0), &rows, 5.0);
        assert_eq!((state.first, state.selected), (0, 7));
        assert_eq!(state.wheel_rest, 0.0, "stopped at the top: no rest kept");
    }

    /// Display lines for rows taking these many lines each.
    fn info_lines(heights: &[usize]) -> Vec<Line> {
        let line = |row| Line { row, name: String::new(), value: String::new() };
        heights.iter().enumerate().flat_map(|(row, &height)| std::iter::repeat_n(row, height).map(line)).collect()
    }

    fn at(selected: usize, first: usize) -> InfoPlace {
        InfoPlace { selected, first }
    }

    /// Presses `name` over and over, returning the place after each press.
    fn pressed(mut place: InfoPlace, lines: &[Line], name: &str, times: usize) -> Vec<(usize, usize)> {
        let k = keymap();
        let press = |_| {
            let InfoStep::To(to) = info_step(place, 3, lines, &mut Vec::new(), &key(name), &k) else { panic!("{name} did not move") };
            place = to;
            (to.selected, to.first)
        };
        (0..times).map(press).collect()
    }

    /// One key on its own, with no sequence held.
    fn step(place: InfoPlace, fits: usize, lines: &[Line], name: &str, keymap: &Keymap) -> InfoStep {
        info_step(place, fits, lines, &mut Vec::new(), &key(name), keymap)
    }

    #[test]
    fn info_keys_close_or_move_the_highlight() {
        let k = keymap();
        let lines = info_lines(&[1; 10]);
        for name in ["<esc>", "<c-c>", "q"] {
            assert_eq!(step(at(2, 2), 3, &lines, name, &k), InfoStep::Close, "{name}");
        }
        for name in ["j", "<c-n>", "<down>"] {
            assert_eq!(step(at(4, 2), 3, &lines, name, &k), InfoStep::To(at(5, 3)), "{name}");
            assert_eq!(step(at(2, 2), 3, &lines, name, &k), InfoStep::To(at(3, 2)), "{name}: in view, no scroll");
        }
        for name in ["k", "<c-p>", "<up>"] {
            assert_eq!(step(at(2, 2), 3, &lines, name, &k), InfoStep::To(at(1, 1)), "{name}");
            assert_eq!(step(at(4, 2), 3, &lines, name, &k), InfoStep::To(at(3, 2)), "{name}: in view, no scroll");
        }
        assert_eq!(step(at(4, 2), 3, &lines, "g", &k), InfoStep::To(at(0, 0)));
        assert_eq!(step(at(4, 2), 3, &lines, "G", &k), InfoStep::To(at(9, 7)));
        assert_eq!(step(at(2, 2), 3, &lines, "x", &k), InfoStep::To(at(2, 2)));
    }

    #[test]
    fn a_tall_value_is_scrolled_through_line_by_line_before_the_next_row() {
        // Row 1 takes lines 1..6, and three fit.
        let lines = info_lines(&[1, 5, 1, 1]);
        assert_eq!(pressed(at(0, 0), &lines, "j", 5), [(1, 1), (1, 2), (1, 3), (2, 4), (3, 5)]);
        assert_eq!(pressed(at(3, 5), &lines, "k", 5), [(2, 5), (1, 3), (1, 2), (1, 1), (0, 0)]);
    }

    #[test]
    fn tall_first_and_last_rows_are_scrolled_to_their_far_ends() {
        // Two rows of four lines, and three fit: there is no row beyond either to move on to.
        let lines = info_lines(&[4, 4]);
        assert_eq!(pressed(at(0, 0), &lines, "j", 4), [(0, 1), (1, 4), (1, 5), (1, 5)]);
        assert_eq!(pressed(at(1, 5), &lines, "k", 4), [(1, 4), (0, 1), (0, 0), (0, 0)]);
    }

    #[test]
    fn g_and_shift_g_show_the_top_of_a_tall_row() {
        let k = keymap();
        let lines = info_lines(&[5, 1, 6]);
        assert_eq!(step(at(1, 4), 3, &lines, "G", &k), InfoStep::To(at(2, 6)));
        assert_eq!(step(at(2, 9), 3, &lines, "g", &k), InfoStep::To(at(0, 0)));
    }

    #[test]
    fn revealing_shows_a_short_row_whole_and_keeps_the_place_inside_a_tall_one() {
        // Fewer lines fit than before: the row at the bottom comes back into view.
        assert_eq!(reveal(0, 4..6, 3, 10), 3);
        assert_eq!(reveal(4, 2..9, 3, 10), 4);
        // More lines fit: no blank space is left past the end.
        assert_eq!(reveal(7, 8..9, 6, 10), 4);
    }

    #[test]
    fn the_info_highlight_follows_the_wheel_only_once_its_row_is_out_of_view() {
        let lines = info_lines(&[1, 4, 1, 1, 1, 1]);
        // Some line of row 1 (lines 1..5) is shown.
        assert_eq!(info_follow(at(1, 4), 3, &lines), 1);
        // Scrolled past it: the row on the first line shown.
        assert_eq!(info_follow(at(1, 5), 3, &lines), 2);
        // Scrolled back above row 5: the row on the last line shown, here the tall one.
        assert_eq!(info_follow(at(5, 0), 3, &lines), 1);
    }

    #[test]
    fn a_short_row_cut_off_by_the_wheel_is_not_scrolled_through_first() {
        // Row 2 (lines 2..4) is cut off below: down goes on to row 3.
        let lines = info_lines(&[1, 1, 2, 1, 1]);
        assert_eq!(pressed(at(2, 0), &lines, "j", 1), [(3, 2)]);
        // Row 1 (lines 1..3) is cut off above: up goes on to row 0.
        let lines = info_lines(&[1, 2, 1, 1]);
        assert_eq!(pressed(at(1, 2), &lines, "k", 1), [(0, 0)]);
        // With no row further on, the one cut off comes into view whole.
        assert_eq!(pressed(at(3, 1), &info_lines(&[1, 1, 1, 2]), "j", 1), [(3, 2)]);
        assert_eq!(pressed(at(0, 1), &info_lines(&[2, 1, 1, 1]), "k", 1), [(0, 0)]);
    }

    /// Types `keys` into `:info` on row 1 of four, with `config` merged over the defaults.
    fn typed(config: &str, keys: &str) -> Vec<InfoStep> {
        let (k, errors) = Keymap::new(&Config::load_str(config).unwrap().keys, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
        let (lines, mut pending) = (info_lines(&[1; 4]), Vec::new());
        let strokes = crate::keymap::parse_sequence(keys).unwrap();
        strokes.iter().map(|s| info_step(at(1, 0), 4, &lines, &mut pending, s, &k)).collect()
    }

    /// A key that left the highlight where it was, or moved it to `row`.
    fn to(row: usize) -> InfoStep {
        InfoStep::To(at(row, 0))
    }

    #[test]
    fn info_copies_with_the_yank_binding() {
        assert_eq!(typed("", "y"), [InfoStep::Yank]);
        assert_eq!(typed("[keys]\nyank = [\"x\"]", "yx"), [to(1), InfoStep::Yank]);
        assert_eq!(typed("[keys]\nyank = []", "y"), [to(1)]);
    }

    #[test]
    fn a_yank_sequence_is_held_until_it_completes_or_breaks() {
        let yy = "[keys]\nyank = [\"yy\"]";
        assert_eq!(typed(yy, "yyyy"), [to(1), InfoStep::Yank, to(1), InfoStep::Yank]);
        // The key that breaks it moves, and nothing of the sequence is left.
        assert_eq!(typed(yy, "yjy"), [to(1), to(2), to(1)]);
        // The key that breaks it can start the sequence again.
        assert_eq!(typed("[keys]\nyank = [\"ab\"]", "aab"), [to(1), to(1), InfoStep::Yank]);
        // A whole binding copies at once, though a longer one starts with it.
        assert_eq!(typed("[keys]\nyank = [\"y\", \"yy\"]", "yy"), [InfoStep::Yank, InfoStep::Yank]);
    }

    #[test]
    fn in_info_closing_beats_yanking_which_beats_moving() {
        for name in ["q", "<c-c>", "<esc>"] {
            assert_eq!(typed(&format!("[keys]\nyank = [\"{name}\"]"), name), [InfoStep::Close], "{name}");
            assert_eq!(typed(&format!("[keys]\nyank = [\"y{name}\"]"), &format!("y{name}")), [to(1), InfoStep::Close], "{name}");
        }
        assert_eq!(typed("[keys]\nyank = [\"j\"]", "j<down>"), [InfoStep::Yank, to(2)]);
        // `g` begins the binding, so it no longer goes to the first row.
        assert_eq!(typed("[keys]\nyank = [\"gy\"]", "gy"), [to(1), InfoStep::Yank]);
    }

    #[test]
    fn a_click_is_outside_on_a_row_or_inside() {
        let l = layout(2);
        assert_eq!(click(&l, 10, pos2(200.0, 30.0)), Click::Outside);
        // The first row shown (row 2) is at y = 20..30.
        assert_eq!(click(&l, 10, pos2(50.0, 25.0)), Click::Row(2));
        assert_eq!(click(&l, 10, pos2(50.0, 45.0)), Click::Row(4));
        // The header area above the rows.
        assert_eq!(click(&l, 10, pos2(50.0, 5.0)), Click::Inside);
        // The margin at the side of a row.
        assert_eq!(click(&l, 10, pos2(0.5, 25.0)), Click::Inside);
        // Below the last row there is.
        assert_eq!(click(&l, 4, pos2(50.0, 45.0)), Click::Inside);
        assert_eq!(click(&l, 0, pos2(50.0, 25.0)), Click::Inside);
    }

    #[test]
    fn the_view_shows_the_filter_only_when_it_is_in_use() {
        let rows = [3, 5, 8];
        let mut state = PickerState { selected: 4, first: 1, ..Default::default() };
        let view = state.view(&rows);
        assert!(view.filter.is_none());
        assert_eq!((view.len, view.at, view.first), (3, 1, Some(1)));
        state.filtering = true;
        assert!(state.view(&rows).filter.is_some());
    }

    fn texts(texts: &[(u64, f32, &str)]) -> Vec<crate::store::Annotation> {
        texts
            .iter()
            .map(|(id, y, text)| crate::store::Annotation::Text {
                id: *id,
                page: 0,
                at: [5.0, *y],
                size: 12.0,
                text: (*text).to_owned(),
                lines: vec![],
            })
            .collect()
    }

    /// Three notes, stored out of document order: sorted they are Ada (id 30), Bob (id 20), Cab (id 10).
    fn stored() -> Vec<crate::store::Annotation> {
        texts(&[(10, 90.0, "Cab"), (20, 60.0, "Bob"), (30, 30.0, "Ada")])
    }

    #[test]
    fn the_annotation_picker_filters_by_text_and_deletes_by_the_sorted_index() {
        let k = keymap();
        let items = crate::annotations::items(&stored());
        assert_eq!(items.iter().map(|i| i.id).collect::<Vec<_>>(), [30, 20, 10]);
        let rows_for = |filter: &str| crate::annotations::rows(&items, filter);
        let mut state = PickerState::default();
        assert_eq!(key_step(&rows_for, &mut state, &key("/"), &k), Outcome::None);
        assert!(state.filtering);
        assert_eq!(key_step(&rows_for, &mut state, &key("a"), &k), Outcome::None);
        // "a" lets Ada and Cab through, not Bob; the highlight stays on the first.
        assert_eq!(rows_for("a"), [0, 2]);
        assert_eq!(state.selected, 0);
        // Down moves to the second row shown, which is the third item.
        assert_eq!(key_step(&rows_for, &mut state, &key("<down>"), &k), Outcome::None);
        assert_eq!(state.selected, 2);
        // Enter and Delete outside the filter act on the item's index in the whole list.
        assert_eq!(key_step(&rows_for, &mut state, &key("<cr>"), &k), Outcome::Jump(2));
        state.filtering = false;
        assert_eq!(key_step(&rows_for, &mut state, &key("d"), &k), Outcome::Delete(2));
        assert_eq!(key_step(&rows_for, &mut state, &key("<del>"), &k), Outcome::Delete(2));
        assert_eq!(key_step(&rows_for, &mut state, &key("l"), &k), Outcome::Jump(2));
        // Escape clears the filter first, then closes.
        assert_eq!(key_step(&rows_for, &mut state, &key("<esc>"), &k), Outcome::Close);
        state.filtering = true;
        assert_eq!(key_step(&rows_for, &mut state, &key("<esc>"), &k), Outcome::None);
        assert!(!state.filtering && state.filter.is_empty());
    }

    #[test]
    fn e_edits_the_row_by_its_index_in_the_whole_list_and_only_outside_the_filter() {
        let k = keymap();
        let items = crate::annotations::items(&stored());
        let rows_for = |filter: &str| crate::annotations::rows(&items, filter);
        let mut state = PickerState { selected: 1, ..PickerState::default() };
        assert_eq!(key_step(&rows_for, &mut state, &key("e"), &k), Outcome::Edit(1));
        state.filtering = true;
        assert_ne!(key_step(&rows_for, &mut state, &key("e"), &k), Outcome::Edit(1), "typed into the filter");
    }

    #[test]
    fn deleting_an_annotation_then_settling_keeps_the_highlight_on_a_row_left() {
        let k = keymap();
        let mut list = stored();
        let mut state = PickerState { selected: 2, ..Default::default() };
        let rows_for = |list: &[crate::store::Annotation], filter: &str| crate::annotations::rows(&crate::annotations::items(list), filter);
        let Outcome::Delete(row) = key_step(&|f| rows_for(&list, f), &mut state, &key("d"), &k) else { panic!("not a delete") };
        let gone = crate::annotations::items(&list)[row].id;
        assert_eq!(gone, 10);
        list.retain(|a| a.id() != gone);
        settle(&rows_for(&list, ""), &mut state);
        assert_eq!(state.selected, 1);
    }

    #[test]
    fn the_wheel_maps_the_highlight_through_the_rows_the_filter_lets_through() {
        // Five rows shown out of ten; three fit.
        let rows = [1, 4, 6, 8, 9];
        let mut state = PickerState { selected: 1, ..Default::default() };
        wheel(&mut state, &layout(0), &rows, -20.0);
        // Two places down: the highlight (place 0) follows to place 2, which is item 6.
        assert_eq!((state.first, state.selected), (2, 6));
        // A highlight between the rows shown counts as the next one left, place 1 (item 4), and is clamped to place 2.
        let mut state = PickerState { selected: 3, ..Default::default() };
        wheel(&mut state, &layout(0), &rows, -20.0);
        assert_eq!((state.first, state.selected), (2, 6));
        // Back up to the top: the highlight on place 4 is pulled up to the last place in view, place 2 (item 6).
        let mut state = PickerState { selected: 9, first: 2, ..Default::default() };
        wheel(&mut state, &layout(2), &rows, 20.0);
        assert_eq!((state.first, state.selected), (0, 6));
    }

    #[test]
    fn a_click_on_a_shared_boundary_lands_on_the_upper_row() {
        let l = layout(2);
        // Rows 2, 3, 4 are at y = 20..30, 30..40, 40..50; the one past them (5) is not shown.
        assert_eq!(click(&l, 10, pos2(50.0, 20.0)), Click::Row(2));
        assert_eq!(click(&l, 10, pos2(50.0, 29.9)), Click::Row(2));
        assert_eq!(click(&l, 10, pos2(50.0, 30.0)), Click::Row(2), "the boundary is on both rows; the upper one is found first");
        assert_eq!(click(&l, 10, pos2(50.0, 30.1)), Click::Row(3));
        assert_eq!(click(&l, 10, pos2(50.0, 49.9)), Click::Row(4));
        assert_eq!(click(&l, 10, pos2(50.0, 50.1)), Click::Inside, "row 5 does not fit");
        assert_eq!(click(&l, 10, pos2(50.0, 60.1)), Click::Outside);
    }

    #[test]
    fn a_click_in_the_header_or_the_filter_row_is_inside_and_on_no_row() {
        let l = layout(0);
        assert_eq!(click(&l, 10, pos2(50.0, 0.0)), Click::Inside);
        assert_eq!(click(&l, 10, pos2(50.0, 12.0)), Click::Inside);
        assert_eq!(click(&l, 10, pos2(50.0, 19.9)), Click::Inside);
        assert_eq!(click(&l, 10, pos2(100.5, 25.0)), Click::Outside);
        assert_eq!(click(&l, 10, pos2(-0.5, 25.0)), Click::Outside);
    }

    #[test]
    fn info_keys_that_mean_nothing_leave_the_panel_as_it_was() {
        let k = keymap();
        let lines = info_lines(&[1; 10]);
        for name in ["<cr>", "<c-d>"] {
            assert_eq!(step(at(4, 4), 3, &lines, name, &k), InfoStep::To(at(4, 4)), "{name}");
        }
        // Closing keys close wherever the panel is scrolled to.
        for name in ["<c-c>", "q", "<esc>"] {
            assert_eq!(step(at(0, 0), 3, &info_lines(&[1; 3]), name, &k), InfoStep::Close, "{name}");
        }
    }

    #[test]
    fn info_moving_stops_at_both_ends() {
        let k = keymap();
        let lines = info_lines(&[1; 10]);
        for name in ["<up>", "<c-p>"] {
            assert_eq!(step(at(0, 0), 3, &lines, name, &k), InfoStep::To(at(0, 0)), "{name}");
        }
        for name in ["<down>", "<c-n>"] {
            assert_eq!(step(at(9, 7), 3, &lines, name, &k), InfoStep::To(at(9, 7)), "{name}");
        }
        // Everything fits: the highlight moves without scrolling.
        assert_eq!(step(at(0, 0), 5, &info_lines(&[1; 3]), "j", &k), InfoStep::To(at(1, 0)));
        assert_eq!(step(at(0, 0), 5, &[], "j", &k), InfoStep::To(at(0, 0)));
    }
}
