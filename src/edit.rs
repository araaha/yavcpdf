//! Editing a placed annotation: moving, resizing and recolouring it, and the one undo step a whole session makes.

use crate::app::{App, Edit, Entry, EntryKind, Mode};
use crate::hint::{keep_inside, page_direction};
use crate::keymap::{Action, Stroke, notation_of};
use crate::store::Annotation;
use crate::visual::{self, Motion};
use pdfcraft_render::PageText;

/// An annotation being edited. The annotation itself lives in the sidecar and changes as keys are pressed; `original` is what it
/// was when the session began, which leaving turns into one undo step.
#[derive(Clone, Debug)]
pub struct EditState {
    pub original: Annotation,
    /// The digits typed so far, a count for the next move.
    pub count: Option<u32>,
    /// The glyphs of a highlight's fixed and moving end, once a key has taken them from what the highlight covers.
    pub ends: Option<(usize, usize)>,
    /// The mouse drag under way, if any.
    pub drag: Option<Drag>,
}

/// What a drag with the mouse does to the annotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragKind {
    Move,
    /// Resizes by a corner of the box: 0 top left, 1 top right, 2 bottom right, 3 bottom left.
    Corner(usize),
}

/// A drag with the mouse: it always starts from the annotation as it was at the press, so the drag is one change.
#[derive(Clone, Debug)]
pub struct Drag {
    pub kind: DragKind,
    /// Where the press was, in page points.
    pub start: [f32; 2],
    pub base: Annotation,
}

/// The keys that mean something while editing, besides digits and the key that cancels.
const EDIT_ACTIONS: [Action; 12] = [
    Action::AnnotationLeft,
    Action::AnnotationRight,
    Action::AnnotationUp,
    Action::AnnotationDown,
    Action::AnnotationSmaller,
    Action::AnnotationLarger,
    Action::AnnotationText,
    Action::AnnotationDelete,
    Action::AnnotationWordForward,
    Action::AnnotationWordBack,
    Action::AnnotationWordEnd,
    Action::AnnotationSwapEnd,
];

/// The smallest and largest size of typed text and of a mark, in points.
const SIZES: (f32, f32) = (4.0, 72.0);
/// The thinnest and thickest ink, in points, and how much a key changes it.
const WIDTHS: (f32, f32) = (0.5, 20.0);
const WIDTH_STEP: f32 = 0.5;
/// How much a signature grows or shrinks with a key.
const SIGNATURE_SCALE: f32 = 1.1;
/// The least a signature may shrink to, in points along its longer side.
const SIGNATURE_MIN: f32 = 10.0;

/// What the annotation is called in the status bar.
pub fn label(annotation: &Annotation) -> &'static str {
    match annotation {
        Annotation::Highlight { style, .. } => style.label(),
        Annotation::Stroke { .. } => "ink",
        Annotation::Note { .. } => "note",
        Annotation::Text { .. } => "text",
        Annotation::Mark { .. } => "mark",
        Annotation::Signature { .. } => "signature",
    }
}

/// The label with "a" or "an" before it.
fn with_article(label: &str) -> String {
    let article = if label.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
    format!("{article} {label}")
}

/// Whether the annotation has a colour of its own, which the digits then choose.
pub fn has_color(annotation: &Annotation) -> bool {
    matches!(annotation, Annotation::Highlight { .. } | Annotation::Stroke { .. } | Annotation::Note { .. })
}

/// The annotation moved by `delta` page points, with nothing kept on the page.
fn translated(annotation: &Annotation, delta: [f32; 2]) -> Annotation {
    let shift = |p: [f32; 2]| [p[0] + delta[0], p[1] + delta[1]];
    let mut out = annotation.clone();
    match &mut out {
        Annotation::Highlight { rects, .. } => {
            for r in rects {
                *r = [r[0] + delta[0], r[1] + delta[1], r[2] + delta[0], r[3] + delta[1]];
            }
        }
        Annotation::Stroke { points, .. } => points.iter_mut().for_each(|p| *p = shift(*p)),
        Annotation::Note { at, .. } | Annotation::Text { at, .. } | Annotation::Mark { at, .. } => *at = shift(*at),
        Annotation::Signature { strokes, .. } => strokes.iter_mut().flatten().for_each(|p| *p = shift(*p)),
    }
    out
}

/// The annotation moved so that its box lies on a page of `page` points.
fn kept_on_page(annotation: Annotation, page: [f32; 2]) -> Annotation {
    let shift = keep_inside([0.0, 0.0], annotation.bounds(), page);
    if shift == [0.0, 0.0] { annotation } else { translated(&annotation, shift) }
}

/// The annotation moved by `delta` page points and kept on the page; none for a highlight, which sits on its text.
pub fn moved(annotation: &Annotation, delta: [f32; 2], page: [f32; 2]) -> Option<Annotation> {
    if matches!(annotation, Annotation::Highlight { .. }) {
        return None;
    }
    Some(kept_on_page(translated(annotation, delta), page))
}

/// The annotation one step larger or smaller, kept on the page: the size of text and marks, the pen of ink, the whole of a
/// signature. None for what has no size to change.
pub fn resized(annotation: &Annotation, larger: bool, page: [f32; 2]) -> Option<Annotation> {
    let mut out = annotation.clone();
    match &mut out {
        Annotation::Text { size, .. } | Annotation::Mark { size, .. } => *size = (*size + if larger { 1.0 } else { -1.0 }).clamp(SIZES.0, SIZES.1),
        Annotation::Stroke { width, .. } => *width = (*width + if larger { WIDTH_STEP } else { -WIDTH_STEP }).clamp(WIDTHS.0, WIDTHS.1),
        Annotation::Signature { strokes, width, .. } => {
            let [l, t, r, b] = annotation.bounds();
            let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
            let wanted = if larger { SIGNATURE_SCALE } else { 1.0 / SIGNATURE_SCALE };
            let (w, h) = (r - l, b - t);
            let fits = if larger { w * wanted <= page[0] && h * wanted <= page[1] } else { w.max(h) * wanted >= SIGNATURE_MIN };
            let factor = if fits { wanted } else { 1.0 };
            strokes.iter_mut().flatten().for_each(|p| *p = [cx + (p[0] - cx) * factor, cy + (p[1] - cy) * factor]);
            *width = (*width * factor).clamp(WIDTHS.0, WIDTHS.1);
        }
        _ => return None,
    }
    Some(kept_on_page(out, page))
}

/// The first and last glyph of the longest run of glyphs in a row whose centres lie in one of `rects`, so that a stray glyph
/// elsewhere on the page does not stretch it.
pub fn glyph_span(text: &PageText, rects: &[[f32; 4]]) -> Option<(usize, usize)> {
    let covered = |g: &pdfcraft_render::TextGlyph| {
        let (x, y) = ((g.rect[0] + g.rect[2]) / 2.0, (g.rect[1] + g.rect[3]) / 2.0);
        rects.iter().any(|r| (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y))
    };
    let mut best: Option<(usize, usize)> = None;
    let mut run: Option<(usize, usize)> = None;
    for (i, g) in text.glyphs.iter().enumerate() {
        run = match (covered(g), run) {
            (true, Some((first, _))) => Some((first, i)),
            (true, None) => Some((i, i)),
            (false, _) => None,
        };
        if let Some((first, last)) = run
            && best.is_none_or(|(f, l)| last - first > l - f)
        {
            best = run;
        }
    }
    best
}

/// `glyph_span` of the rectangles, if the text under it is the `stored` text of the highlight, whitespace aside.
pub fn highlight_span(text: &PageText, rects: &[[f32; 4]], stored: &str) -> Option<(usize, usize)> {
    let (first, last) = glyph_span(text, rects)?;
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    (words(&text.text_of(first..last + 1)) == words(stored)).then_some((first, last))
}

/// The highlight over the glyphs between its two ends, both included, with the rectangles and the text of what is there now;
/// none for what is no highlight or when no text is under the ends.
pub fn rehighlighted(annotation: &Annotation, text: &PageText, (anchor, caret): (usize, usize)) -> Option<Annotation> {
    let Annotation::Highlight { id, page, color, style, .. } = annotation else { return None };
    let last = text.glyphs.len().checked_sub(1)?;
    let range = anchor.min(caret).min(last)..anchor.max(caret).min(last) + 1;
    let rects = text.line_rects(range.clone());
    (!rects.is_empty()).then(|| Annotation::Highlight { id: *id, page: *page, rects, color: *color, text: text.text_of(range), style: *style })
}

/// The corner of `bounds` within `reach` of `at`, as `DragKind::Corner` numbers them; the nearest if several.
pub fn corner_near(bounds: [f32; 4], at: [f32; 2], reach: f32) -> Option<usize> {
    let corners = [[bounds[0], bounds[1]], [bounds[2], bounds[1]], [bounds[2], bounds[3]], [bounds[0], bounds[3]]];
    let distance = |c: &[f32; 2]| (c[0] - at[0]).hypot(c[1] - at[1]);
    let (nearest, far) = corners.iter().enumerate().map(|(i, c)| (i, distance(c))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    (far <= reach).then_some(nearest)
}

/// Whether the annotation has a size that dragging a corner changes.
pub fn is_sized(annotation: &Annotation) -> bool {
    matches!(annotation, Annotation::Text { .. } | Annotation::Mark { .. } | Annotation::Signature { .. })
}

/// The annotation with the corner `corner` of its box dragged to `to`, the opposite corner staying; the size follows the distance
/// along the diagonal, within the limits of `resized`, and it is kept on the page. None for what has no size.
pub fn resized_to(annotation: &Annotation, corner: usize, to: [f32; 2], page: [f32; 2]) -> Option<Annotation> {
    if !is_sized(annotation) {
        return None;
    }
    let b = annotation.bounds();
    let corners = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]];
    let (c, o) = (corners[corner % 4], corners[(corner + 2) % 4]);
    let d = [c[0] - o[0], c[1] - o[1]];
    let length = d[0] * d[0] + d[1] * d[1];
    if length <= 0.0 {
        return None;
    }
    let factor = (((to[0] - o[0]) * d[0] + (to[1] - o[1]) * d[1]) / length).max(0.001);
    let mut out = annotation.clone();
    match &mut out {
        Annotation::Text { size, .. } | Annotation::Mark { size, .. } => *size = (*size * factor).clamp(SIZES.0, SIZES.1),
        Annotation::Signature { strokes, width, .. } => {
            let (w, h) = ((b[2] - b[0]).max(0.001), (b[3] - b[1]).max(0.001));
            let most = (page[0] / w).min(page[1] / h);
            let factor = factor.min(most).max((SIGNATURE_MIN / w.max(h)).min(most));
            strokes.iter_mut().flatten().for_each(|p| *p = [o[0] + (p[0] - o[0]) * factor, o[1] + (p[1] - o[1]) * factor]);
            *width = (*width * factor).clamp(WIDTHS.0, WIDTHS.1);
        }
        _ => return None,
    }
    if matches!(out, Annotation::Text { .. } | Annotation::Mark { .. }) {
        let nb = out.bounds();
        let new = [[nb[0], nb[1]], [nb[2], nb[1]], [nb[2], nb[3]], [nb[0], nb[3]]][(corner + 2) % 4];
        out = translated(&out, [o[0] - new[0], o[1] - new[1]]);
    }
    Some(kept_on_page(out, page))
}

/// The annotation as a drag that began at `start` on `base` has it with the pointer at `now` (page points).
pub fn dragged(base: &Annotation, kind: DragKind, start: [f32; 2], now: [f32; 2], page: [f32; 2]) -> Option<Annotation> {
    match kind {
        DragKind::Move => moved(base, [now[0] - start[0], now[1] - start[1]], page),
        DragKind::Corner(corner) => resized_to(base, corner, now, page),
    }
}

/// The annotation in another colour; none for what has no colour.
pub fn recolored(annotation: &Annotation, rgb: [u8; 3]) -> Option<Annotation> {
    let mut out = annotation.clone();
    match &mut out {
        Annotation::Highlight { color, .. } | Annotation::Stroke { color, .. } | Annotation::Note { color, .. } => *color = rgb,
        _ => return None,
    }
    Some(out)
}

/// The annotation with other text; none for what carries none.
pub fn with_text(annotation: &Annotation, new: &str) -> Option<Annotation> {
    let mut out = annotation.clone();
    match &mut out {
        Annotation::Note { text, .. } | Annotation::Text { text, .. } => *text = new.to_owned(),
        _ => return None,
    }
    Some(out)
}

/// Typed text broken again for its size, as `store::text_layout` does for text just put on a page; anything else as it is.
pub fn relaid(annotation: Annotation, page: [f32; 2], measure: impl Fn(&str) -> f32) -> Annotation {
    match annotation {
        Annotation::Text { id, page: number, at, size, text, .. } => {
            let (at, lines) = crate::store::text_layout(at, &text, size, page, measure);
            Annotation::Text { id, page: number, at, size, text, lines }
        }
        other => other,
    }
}

/// The undo step of a whole session, if it changed anything: one replacement of `original` by what it came to.
pub fn finish(original: &Annotation, current: &Annotation) -> Option<Edit> {
    (original != current).then(|| Edit::Replaced { before: original.clone(), after: current.clone() })
}

/// A digit typed as a count, given the count so far; a leading zero is no count.
fn counted(count: Option<u32>, digit: u32) -> Option<u32> {
    (digit != 0 || count.is_some()).then(|| count.unwrap_or(0).saturating_mul(10).saturating_add(digit))
}

impl App {
    /// Starts editing the annotation `id`.
    pub fn start_edit(&mut self, id: u64) {
        if self.locked {
            return;
        }
        let Some(annotation) = self.side.annotations.iter().find(|a| a.id() == id).cloned() else { return };
        if self.layout_page(annotation.page()).is_none() {
            return;
        }
        let (page, bounds) = (annotation.page(), annotation.bounds());
        self.view.reveal(&self.doc.layout, page, bounds);
        self.mode = Mode::Edit(EditState { original: annotation, count: None, ends: None, drag: None });
    }

    /// The annotation being edited, as it is now.
    pub fn editing(&self) -> Option<&Annotation> {
        let Mode::Edit(state) = &self.mode else { return None };
        self.side.annotations.iter().find(|a| a.id() == state.original.id())
    }

    fn layout_page(&self, page: usize) -> Option<[f32; 2]> {
        self.doc.layout.page_sizes.get(page).copied()
    }

    /// Leaves editing, keeping the changes as one step that undo takes back.
    pub fn leave_edit(&mut self) -> bool {
        let Mode::Edit(state) = std::mem::replace(&mut self.mode, Mode::Normal) else { return false };
        let current = self.side.annotations.iter().find(|a| a.id() == state.original.id());
        if let Some(edit) = current.and_then(|current| finish(&state.original, current)) {
            self.undo.push(edit);
            self.redo.clear();
            self.mark_dirty();
            return true;
        }
        false
    }

    /// Takes the annotation away, as a change undo takes back to what it was before the session.
    fn delete_edited(&mut self) {
        let Mode::Edit(state) = std::mem::replace(&mut self.mode, Mode::Normal) else { return };
        let id = state.original.id();
        self.side.annotations.retain(|a| a.id() != id);
        self.undo.push(Edit::Removed(vec![state.original]));
        self.redo.clear();
        self.mark_dirty();
        self.say("deleted");
    }

    /// Replaces the annotation being edited by what `change` makes of it, if it makes anything.
    fn change_edited(&mut self, why: &str, change: impl FnOnce(&Self, &Annotation) -> Option<Annotation>) {
        let Some(current) = self.editing() else { return };
        let Some(changed) = change(self, current) else {
            self.say(format!("{} has no {why}", with_article(label(current))));
            return;
        };
        self.put_edited(changed);
        self.show_edited();
    }

    /// Stores `changed` in place of the annotation of the same id.
    fn put_edited(&mut self, changed: Annotation) {
        let changed = self.relaid_text(changed);
        let id = changed.id();
        if let Some(slot) = self.side.annotations.iter_mut().find(|a| a.id() == id) {
            *slot = changed;
        }
        self.mark_dirty();
    }

    /// Text broken again for the page it is on.
    pub fn relaid_text(&self, annotation: Annotation) -> Annotation {
        let Annotation::Text { page, size, .. } = &annotation else { return annotation };
        let (page, size) = (*page, *size);
        match self.layout_page(page) {
            Some(page_size) => relaid(annotation, page_size, |piece| self.text_page_width(piece, size)),
            None => annotation,
        }
    }

    /// Scrolls to the annotation, which keys may have moved off the screen.
    fn show_edited(&mut self) {
        let Some((page, bounds)) = self.editing().map(|a| (a.page(), a.bounds())) else { return };
        self.view.reveal(&self.doc.layout, page, bounds);
    }

    pub fn edit_key(&mut self, stroke: &Stroke) {
        if self.keymap.cancels(stroke) {
            self.leave_edit();
            return;
        }
        let Mode::Edit(state) = &mut self.mode else { return };
        // A key changes what the drag was based on, so the drag ends.
        state.drag = None;
        let count = state.count;
        if let Some(digit) = stroke.text().and_then(|c| c.to_digit(10)) {
            if has_color(&state.original) {
                self.recolor_edited(digit);
            } else if let Some(count) = counted(count, digit) {
                state.count = Some(count);
            }
            return;
        }
        state.count = None;
        match EDIT_ACTIONS.into_iter().find(|a| self.keymap.is(stroke, *a)) {
            Some(action) => self.edit_act(action, count.unwrap_or(1)),
            None => self.say(format!("{} is not an edit key", notation_of(std::slice::from_ref(stroke)))),
        }
    }

    /// The `digit`th colour of the hotbar, if there is one.
    fn recolor_edited(&mut self, digit: u32) {
        let Some(color) = (digit as usize).checked_sub(1).and_then(|i| self.config.hotbar.colors.get(i)).map(|c| c.rgb()) else { return };
        self.change_edited("colour", |_, a| recolored(a, color));
    }

    fn edit_act(&mut self, action: Action, count: u32) {
        let direction = match action {
            Action::AnnotationLeft => Some([-1.0, 0.0]),
            Action::AnnotationRight => Some([1.0, 0.0]),
            Action::AnnotationUp => Some([0.0, -1.0]),
            Action::AnnotationDown => Some([0.0, 1.0]),
            _ => None,
        };
        if let Some(dir) = direction {
            return self.move_edited(dir, count);
        }
        match action {
            Action::AnnotationSmaller | Action::AnnotationLarger => {
                let larger = action == Action::AnnotationLarger;
                self.change_edited("size", |app, a| resized(a, larger, app.layout_page(a.page())?));
            }
            Action::AnnotationText => self.edit_text(),
            Action::AnnotationDelete => self.delete_edited(),
            _ => self.edit_ends(action, count),
        }
    }

    /// Moves an end of a highlight as visual mode moves the caret, and makes the highlight cover the text between the ends.
    fn edit_ends(&mut self, action: Action, count: u32) {
        let Some(Annotation::Highlight { page, rects, text: stored, .. }) = self.editing().cloned() else {
            let label = self.editing().map_or("", label);
            self.say(format!("{} has no ends to move", with_article(label)));
            return;
        };
        let Some(text) = self.doc.text.get(page).cloned().flatten() else {
            self.say("the text of the page has not arrived");
            return;
        };
        let Mode::Edit(state) = &self.mode else { return };
        let Some((anchor, mut caret)) = state.ends.or_else(|| highlight_span(&text, &rects, &stored)) else {
            let label = self.editing().map_or("highlight", label);
            self.say(format!("the text under the {label} is not what it was made from"));
            return;
        };
        let motion = match action {
            Action::AnnotationWordForward => Some(Motion::WordForward),
            Action::AnnotationWordBack => Some(Motion::WordBack),
            Action::AnnotationWordEnd => Some(Motion::WordEnd),
            _ => None,
        };
        match motion {
            Some(motion) => {
                let (to, _) = visual::step_n(&self.doc.text, (page, caret), motion, None, count);
                let forward = motion != Motion::WordBack;
                let now = match (to.0 == page, forward) {
                    (true, _) => to.1,
                    (false, true) => text.glyphs.len().saturating_sub(1),
                    (false, false) => 0,
                };
                if now == caret {
                    let label = self.editing().map_or("highlight", label);
                    self.say(format!("the {label} cannot go further on its page"));
                    return;
                }
                caret = now;
            }
            None => {
                if let Mode::Edit(state) = &mut self.mode {
                    state.ends = Some((caret, anchor));
                }
                return;
            }
        }
        if let Mode::Edit(state) = &mut self.mode {
            state.ends = Some((anchor, caret));
        }
        if let Some(changed) = self.editing().and_then(|a| rehighlighted(a, &text, (anchor, caret))) {
            self.put_edited(changed);
            self.show_edited();
        }
    }

    /// What a press at `at` on `page` would drag: a corner of what has a size, or else the annotation, but not a highlight.
    fn edit_grab(&self, page: usize, at: [f32; 2]) -> Option<(DragKind, Annotation)> {
        let current = self.editing().filter(|a| a.page() == page).cloned()?;
        let b = current.bounds();
        let reach = (6.0 / self.view.zoom).min((b[2] - b[0]).max(b[3] - b[1]) / 3.0);
        let kind = match corner_near(b, at, reach) {
            Some(corner) if is_sized(&current) => DragKind::Corner(corner),
            _ if !matches!(current, Annotation::Highlight { .. }) && current.hit(at, 4.0 / self.view.zoom) => DragKind::Move,
            _ => return None,
        };
        Some((kind, current))
    }

    /// The cursor for the pointer at `p` while editing: a resize arrow over a corner, a hand over what a drag moves.
    pub fn edit_cursor(&self, p: egui::Pos2) -> egui::CursorIcon {
        let Some((page, at)) = self.view.page_under(&self.doc.layout, p) else { return egui::CursorIcon::Default };
        match self.edit_grab(page, at) {
            Some((DragKind::Corner(0 | 2), _)) => egui::CursorIcon::ResizeNwSe,
            Some((DragKind::Corner(_), _)) => egui::CursorIcon::ResizeNeSw,
            Some((DragKind::Move, _)) => egui::CursorIcon::Grab,
            None => egui::CursorIcon::Default,
        }
    }

    /// Begins a drag with the mouse that pressed at `at` on `page`.
    pub fn begin_edit_drag(&mut self, page: usize, at: [f32; 2]) {
        let Some((kind, base)) = self.edit_grab(page, at) else { return };
        if let Mode::Edit(state) = &mut self.mode {
            state.drag = Some(Drag { kind, start: at, base });
        }
    }

    /// Carries the drag to the pointer at `p` on the screen.
    pub fn drag_edited(&mut self, p: egui::Pos2) {
        let Mode::Edit(EditState { drag: Some(drag), .. }) = &self.mode else { return };
        let page = drag.base.page();
        let Some(size) = self.layout_page(page) else { return };
        let now = self.view.transform(&self.doc.layout, page).to_page(p);
        if let Some(changed) = dragged(&drag.base, drag.kind, drag.start, now, size) {
            self.put_edited(changed);
        }
    }

    /// Ends the drag; what it did stays part of the session's one undo step.
    pub fn end_edit_drag(&mut self) {
        if let Mode::Edit(state) = &mut self.mode {
            state.drag = None;
        }
    }

    /// Moves it `count` steps of `hints.place_step` in a direction on screen.
    fn move_edited(&mut self, dir: [f32; 2], count: u32) {
        let step = self.config.hints.place_step * count as f32;
        let rotation = self.doc.layout.rotation;
        self.change_edited("position to move", |app, a| {
            let page = app.layout_page(a.page())?;
            let dir = page_direction(rotation, page, dir);
            moved(a, [dir[0] * step, dir[1] * step], page)
        });
    }

    /// Opens the bar with the text of a note or of typed text. The session ends first, with what it changed.
    fn edit_text(&mut self) {
        let Some(current) = self.editing().cloned() else { return };
        let (kind, page, at, text) = match &current {
            Annotation::Note { page, at, text, .. } => (EntryKind::Note, *page, *at, text.clone()),
            Annotation::Text { page, at, text, .. } => (EntryKind::Text, *page, *at, text.clone()),
            other => {
                self.say(format!("a {} has no text", label(other)));
                return;
            }
        };
        let merge = self.leave_edit();
        self.open_entry(Entry { kind, page, at, editing: Some(current.id()), merge }, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::apply_annotation_edit;
    use crate::store::MarkKind;

    const PAGE: [f32; 2] = [200.0, 300.0];

    fn inside(a: &Annotation) -> bool {
        let [l, t, r, b] = a.bounds();
        l >= 0.0 && t >= 0.0 && r <= PAGE[0] && b <= PAGE[1]
    }

    fn items() -> Vec<Annotation> {
        vec![
            Annotation::Note { id: 1, page: 0, at: [10.0, 10.0], color: [1, 2, 3], text: "n".to_owned() },
            Annotation::Text { id: 2, page: 0, at: [10.0, 10.0], size: 12.0, text: "t".to_owned(), lines: vec![] },
            Annotation::Mark { id: 3, page: 0, at: [100.0, 100.0], size: 12.0, mark: MarkKind::Dot },
            Annotation::Stroke { id: 4, page: 0, points: vec![[5.0, 5.0], [50.0, 50.0]], color: [0; 3], width: 2.0 },
            Annotation::Signature { id: 5, page: 0, strokes: vec![vec![[10.0, 10.0], [60.0, 30.0]]], width: 1.0 },
        ]
    }

    #[test]
    fn a_moved_item_stays_on_the_page() {
        for item in items() {
            for delta in [[-500.0, -500.0], [500.0, 500.0], [-500.0, 500.0], [500.0, -500.0]] {
                let moved = moved(&item, delta, PAGE).expect("movable");
                assert!(inside(&moved), "{} left the page", label(&item));
                assert_ne!(moved, item, "{} did not move", label(&item));
            }
        }
    }

    #[test]
    fn a_highlight_does_not_move() {
        let highlight = Annotation::Highlight {
            id: 1,
            page: 0,
            rects: vec![[1.0, 1.0, 20.0, 9.0]],
            color: [0; 3],
            text: String::new(),
            style: Default::default(),
        };
        assert_eq!(moved(&highlight, [5.0, 5.0], PAGE), None);
    }

    #[test]
    fn growing_never_leaves_the_page() {
        for item in items() {
            let mut grown = item.clone();
            for _ in 0..200 {
                if let Some(next) = resized(&grown, true, PAGE) {
                    grown = next;
                }
            }
            assert!(inside(&grown) || matches!(grown, Annotation::Text { .. }), "{}", label(&item));
        }
        assert_eq!(resized(&items()[0], true, PAGE), None, "a note has one size");
    }

    #[test]
    fn a_signature_stays_within_the_page_and_above_the_least_size() {
        let sig = items().into_iter().find(|a| matches!(a, Annotation::Signature { .. })).expect("a signature");
        let (mut big, mut small) = (sig.clone(), sig);
        for _ in 0..200 {
            big = resized(&big, true, PAGE).unwrap_or(big);
            small = resized(&small, false, PAGE).unwrap_or(small);
        }
        let [l, t, r, b] = big.bounds();
        assert!(r - l <= PAGE[0] + 0.01 && b - t <= PAGE[1] + 0.01);
        let [l, t, r, b] = small.bounds();
        assert!((r - l).max(b - t) >= SIGNATURE_MIN - 0.01);
    }

    #[test]
    fn a_session_is_one_step_and_one_undo_restores_the_original() {
        let original = items().remove(2);
        let mut current = original.clone();
        for dir in [[4.0, 0.0], [0.0, 4.0], [-400.0, 0.0]] {
            current = moved(&current, dir, PAGE).unwrap_or(current);
        }
        current = resized(&current, true, PAGE).unwrap_or(current);
        assert_ne!(current, original);
        let step = finish(&original, &current).expect("it changed");
        let mut list = vec![current];
        apply_annotation_edit(&mut list, step, &mut |other| other);
        assert_eq!(list, vec![original], "one undo is all it takes");
    }

    #[test]
    fn resizing_beside_the_page_edge_keeps_every_item_on_the_page() {
        let near = |at: [f32; 2]| {
            vec![
                Annotation::Mark { id: 1, page: 0, at, size: 12.0, mark: MarkKind::Dot },
                Annotation::Stroke { id: 2, page: 0, points: vec![at, [at[0] - 5.0, at[1] - 5.0]], color: [0; 3], width: 2.0 },
                Annotation::Signature { id: 3, page: 0, strokes: vec![vec![[at[0] - 20.0, at[1] - 10.0], at]], width: 1.0 },
            ]
        };
        for at in [[195.0, 295.0], [10.0, 10.0], [195.0, 10.0]] {
            for item in near(at) {
                if !inside(&item) {
                    continue;
                }
                let mut grown = item.clone();
                for _ in 0..4 {
                    grown = resized(&grown, true, PAGE).unwrap_or(grown);
                    assert!(inside(&grown), "{} left the page at {at:?}", label(&item));
                }
            }
        }
    }

    #[test]
    fn undoing_a_session_that_ends_in_deleting_restores_the_original() {
        let original = items().remove(2);
        let moved_then = moved(&original, [30.0, 0.0], PAGE).unwrap();
        // What delete_edited records: the original, though the stored item had moved.
        let mut list: Vec<Annotation> = vec![];
        assert_ne!(moved_then, original);
        let undo = apply_annotation_edit(&mut list, Edit::Removed(vec![original.clone()]), &mut |other| other);
        assert_eq!(list, vec![original.clone()]);
        apply_annotation_edit(&mut list, undo, &mut |other| other);
        assert!(list.is_empty(), "redo deletes again");
    }

    #[test]
    fn an_unchanged_session_makes_no_step() {
        let item = items().remove(0);
        assert_eq!(finish(&item, &item), None);
    }

    /// A page of one line: glyphs 10 wide with a gap of one glyph between words.
    fn line_page(line: &str) -> PageText {
        let mut glyphs = Vec::new();
        for (c, ch) in line.chars().enumerate() {
            let x = c as f32 * 10.0;
            glyphs.push(pdfcraft_render::TextGlyph {
                text: ch.to_string(),
                rect: [x, 0.0, x + 10.0, 10.0],
                quad: [[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]],
                direction: [1.0, 0.0],
            });
        }
        let space_before = line.chars().enumerate().map(|(c, _)| c > 0 && line.chars().nth(c - 1) == Some(' ')).collect();
        PageText { line_of: vec![0; glyphs.len()], glyphs, space_before, truncated: false }
    }

    fn width_of(r: &[[f32; 4]]) -> f32 {
        r.iter().map(|r| r[2] - r[0]).sum()
    }

    fn rects_and_text(a: Option<Annotation>) -> (Vec<[f32; 4]>, String) {
        let Some(Annotation::Highlight { rects, text, .. }) = a else { panic!("a highlight") };
        (rects, text)
    }

    #[test]
    fn re_extending_an_underline_keeps_it_an_underline() {
        let page = line_page("ab cd ef");
        let Annotation::Highlight { id, page: at, rects, color, text, .. } = highlight_of("ab") else { panic!("a highlight") };
        let under = Annotation::Highlight { id, page: at, rects, color, text, style: crate::store::HighlightStyle::Underline };
        let Some(Annotation::Highlight { style, .. }) = rehighlighted(&under, &page, (0, 4)) else { panic!("a highlight") };
        assert_eq!(style, crate::store::HighlightStyle::Underline);
    }

    #[test]
    fn extending_a_highlight_with_word_forward_updates_its_rects_and_text() {
        let page = line_page("ab cd ef");
        let texts = [Some(std::sync::Arc::new(line_page("ab cd ef")))];
        let (rects, text) = rects_and_text(rehighlighted(&highlight_of("ab"), &page, (0, 1)));
        let (to, _) = visual::step_n(&texts, (0, 1), Motion::WordForward, None, 1);
        assert!(to.1 > 1, "the caret moved forward");
        let (wider, longer) = rects_and_text(rehighlighted(&highlight_over(&rects, &text), &page, (0, to.1)));
        assert!(width_of(&wider) > width_of(&rects), "the rectangles grew");
        assert!(longer.len() > text.len() && longer.starts_with("ab"), "{longer:?}");
        assert!(longer.contains('c') && !longer.contains("ef"), "{longer:?}");
        let span = glyph_span(&page, &rects).expect("text under it");
        assert!(span.1 > span.0, "the span covers the highlighted glyphs");
    }

    #[test]
    fn a_stray_covered_glyph_does_not_stretch_the_span() {
        let mut page = line_page("ab cd ef");
        let rects = [[0.0, 0.0, 20.0, 10.0]];
        // A glyph late in reading order, such as a watermark, whose centre lies in the rectangle too.
        let mut stray = page.glyphs[0].clone();
        stray.text = "x".to_owned();
        page.glyphs.push(stray);
        page.line_of.push(1);
        page.space_before.push(false);
        let (first, last) = glyph_span(&page, &rects).expect("text under it");
        assert!(last < page.glyphs.len() - 1, "the stray glyph is left out");
        assert!(first <= last && last < 3);
        assert!(highlight_span(&page, &rects, "ab").is_some());
        assert!(highlight_span(&page, &rects, "something else").is_none(), "other text is refused");
    }

    #[test]
    fn shrinking_a_highlight_with_word_back_updates_its_rects_and_text() {
        let page = line_page("ab cd ef");
        let texts = [Some(std::sync::Arc::new(line_page("ab cd ef")))];
        let (rects, text) = rects_and_text(rehighlighted(&highlight_of("ab cd"), &page, (0, 4)));
        let (to, _) = visual::step_n(&texts, (0, 4), Motion::WordBack, None, 1);
        assert!(to.1 < 4, "the caret moved back");
        let (narrower, shorter) = rects_and_text(rehighlighted(&highlight_over(&rects, &text), &page, (0, to.1)));
        assert!(width_of(&narrower) < width_of(&rects), "the rectangles shrank");
        assert!(shorter.len() < text.len() && shorter.starts_with("ab"), "{shorter:?}");
    }

    fn highlight_of(text: &str) -> Annotation {
        Annotation::Highlight { id: 1, page: 0, rects: vec![[0.0, 0.0, 20.0, 10.0]], color: [0; 3], text: text.to_owned(), style: Default::default() }
    }

    fn highlight_over(rects: &[[f32; 4]], text: &str) -> Annotation {
        Annotation::Highlight { id: 1, page: 0, rects: rects.to_vec(), color: [0; 3], text: text.to_owned(), style: Default::default() }
    }

    #[test]
    fn a_dragged_item_stays_on_the_page() {
        for item in items() {
            for now in [[-500.0, -500.0], [900.0, 900.0], [-500.0, 900.0], [900.0, -500.0]] {
                let moved = dragged(&item, DragKind::Move, [20.0, 20.0], now, PAGE).expect("movable");
                assert!(inside(&moved), "{} left the page", label(&item));
                assert_ne!(moved, item, "{} did not move", label(&item));
            }
        }
    }

    #[test]
    fn dragging_a_corner_resizes_within_the_page() {
        for item in items().into_iter().filter(is_sized) {
            let [l, t, r, b] = item.bounds();
            let corners = [[l, t], [r, t], [r, b], [l, b]];
            for (i, c) in corners.into_iter().enumerate() {
                let o = corners[(i + 2) % 4];
                let grown = dragged(&item, DragKind::Corner(i), c, [o[0] + (c[0] - o[0]) * 2.0, o[1] + (c[1] - o[1]) * 2.0], PAGE);
                let grown = grown.expect("sized");
                assert!(inside(&grown) || matches!(grown, Annotation::Text { .. }), "{} left the page", label(&item));
                let [gl, gt, gr, gb] = grown.bounds();
                assert!((gr - gl) * (gb - gt) > (r - l) * (b - t), "{} did not grow", label(&item));
            }
        }
        assert_eq!(dragged(&items()[0], DragKind::Corner(0), [0.0; 2], [5.0, 5.0], PAGE), None, "a note has no size");
    }

    #[test]
    fn a_corner_is_found_only_near_it() {
        assert_eq!(corner_near([10.0, 10.0, 50.0, 40.0], [48.0, 39.0], 5.0), Some(2));
        assert_eq!(corner_near([10.0, 10.0, 50.0, 40.0], [30.0, 25.0], 5.0), None);
    }
}
