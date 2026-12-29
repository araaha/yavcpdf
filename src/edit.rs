//! Editing a placed annotation: moving, resizing and recolouring it, and the one undo step a whole session makes.

use crate::app::{App, Edit, Entry, EntryKind, Mode};
use crate::fraction::Fraction;
use crate::hint::{keep_inside, page_direction};
use crate::keymap::{Action, Sequence, Stroke, notation_of};
use crate::layout::Layout;
use crate::select::{Lines, Run, Shape, covered};
use crate::store::{Annotation, note_corner};
use crate::text::PageText;
use crate::visual::{self, Motion};

/// An annotation being edited. The annotation itself lives in the sidecar and changes as keys are pressed; `original` is what it
/// was when the session began, which leaving turns into one undo step.
#[derive(Clone, Debug)]
pub struct EditState {
    pub original: Annotation,
    /// The annotation where the user last put it, before it was slid onto the page to fit: resizing starts from this, so growing
    /// beside an edge and shrinking again returns it to where it was. Moves and drags set it; resizes do not.
    pub chosen: Annotation,
    /// The digits typed so far, a count for the next move.
    pub count: Option<u32>,
    /// The keys typed so far of a binding of several.
    pub pending: Vec<Stroke>,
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

/// The smallest size of typed text and of a mark, in points; the largest is what still fits the page.
const MIN_SIZE: f32 = 4.0;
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

/// The annotation moved so that its box, text as wide as `measure` says, lies on a page of `page` points.
fn kept_on_page(annotation: Annotation, page: [f32; 2], measure: &impl Fn(&str, f32) -> f32) -> Annotation {
    let shift = keep_inside([0.0, 0.0], annotation.bounds_with(measure), page);
    if shift == [0.0, 0.0] { annotation } else { translated(&annotation, shift) }
}

/// The annotation at `size`, text broken again for it as `relaid` does, so its box is what it covers once stored.
fn at_size(annotation: &Annotation, size: f32, page: [f32; 2], measure: &impl Fn(&str, f32) -> f32) -> Annotation {
    let mut out = annotation.clone();
    set_size(&mut out, size);
    relaid(out, page, |piece| measure(piece, size))
}

/// Whether the box of the annotation, text as wide as `measure` says, is no bigger than a page of `page` points.
pub fn fits_page(annotation: &Annotation, page: [f32; 2], measure: &impl Fn(&str, f32) -> f32) -> bool {
    let [l, t, r, b] = annotation.bounds_with(measure);
    r - l <= page[0] && b - t <= page[1]
}

/// The annotation moved by `delta` page points and kept on the page; none for a highlight, which sits on its text. A note, its icon
/// `note_side` points on a side, moves from where it is shown, which near an edge is not where it was put.
pub fn moved(annotation: &Annotation, delta: [f32; 2], page: [f32; 2], note_side: f32, measure: &impl Fn(&str, f32) -> f32) -> Option<Annotation> {
    if matches!(annotation, Annotation::Highlight { .. }) {
        return None;
    }
    if let Annotation::Note { at, .. } = annotation {
        let from = note_corner(*at, note_side, page);
        let to = keep_inside([from[0] + delta[0], from[1] + delta[1]], [0.0, 0.0, note_side, note_side], page);
        return Some(translated(annotation, [to[0] - at[0], to[1] - at[1]]));
    }
    Some(kept_on_page(translated(annotation, delta), page, measure))
}

/// What one step larger or smaller comes to.
#[derive(Debug, PartialEq)]
pub enum Resize {
    /// `shown` is kept on the page; `free` is what the step made of the annotation before that, which the next step starts from.
    Resized { shown: Annotation, free: Annotation },
    /// Growing would not fit the page; the size is that of text or a mark, which a signature has not.
    Refused(Option<f32>),
}

/// The annotation one step larger or smaller, from what the user chose and not from where it was slid to on the page: the size
/// of text and marks, the pen of ink, the whole of a signature. None for what has no size to change.
pub fn resized_from(chosen: &Annotation, larger: bool, page: [f32; 2], measure: &impl Fn(&str, f32) -> f32) -> Option<Resize> {
    let mut out = chosen.clone();
    match &mut out {
        Annotation::Text { size, .. } | Annotation::Mark { size, .. } => {
            let to = (*size + if larger { 1.0 } else { -1.0 }).max(MIN_SIZE);
            let before = *size;
            *size = to;
            let shown = at_size(&out, to, page, measure);
            if larger && !fits_page(&shown, page, measure) {
                return Some(Resize::Refused(Some(before)));
            }
            return Some(Resize::Resized { shown: kept_on_page(shown, page, measure), free: out });
        }
        Annotation::Stroke { width, .. } => *width = (*width + if larger { WIDTH_STEP } else { -WIDTH_STEP }).clamp(WIDTHS.0, WIDTHS.1),
        Annotation::Signature { strokes, width, .. } => {
            let [l, t, r, b] = chosen.bounds_with(measure);
            let (cx, cy) = ((l + r) / 2.0, (t + b) / 2.0);
            let wanted = if larger { SIGNATURE_SCALE } else { 1.0 / SIGNATURE_SCALE };
            let (w, h) = (r - l, b - t);
            let fits = if larger { w * wanted <= page[0] && h * wanted <= page[1] } else { w.max(h) * wanted >= SIGNATURE_MIN };
            if !fits && larger {
                return Some(Resize::Refused(None));
            }
            let factor = if fits { wanted } else { 1.0 };
            strokes.iter_mut().flatten().for_each(|p| *p = [cx + (p[0] - cx) * factor, cy + (p[1] - cy) * factor]);
            // The pen is kept as it comes to and only the copy on the page is clamped, so that shrinking again restores it.
            *width *= factor;
            let mut shown = kept_on_page(out.clone(), page, measure);
            if let Annotation::Signature { width, .. } = &mut shown {
                *width = width.clamp(WIDTHS.0, WIDTHS.1);
            }
            return Some(Resize::Resized { shown, free: out });
        }
        _ => return None,
    }
    Some(Resize::Resized { shown: kept_on_page(out.clone(), page, measure), free: out })
}

/// The two ends of the highlight over `rects`, if the text under it is the `stored` text of the highlight, whitespace aside: stored as
/// `y` copies it (with its fractions inline). The ends are the first and last glyph in layout order whose centres lie in `rects`, and
/// the stream between them must be those glyphs and no others, not counting blanks. A rectangle is first taken to cover the glyphs of
/// the line it lies mostly on, so that a tall glyph, whose box reaches over the next line, does not draw that line's glyphs in; if
/// that finds nothing, any glyph under it counts.
pub fn highlight_span(layout: &Layout, text: &PageText, fractions: &[Fraction], rects: &[[f32; 4]], stored: &str) -> Option<(usize, usize)> {
    let words = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let stored = words(stored);
    let inked = |&i: &usize| text.glyph(i).is_some_and(|g| !g.text.trim().is_empty());
    let area = |a: &[f32; 4], b: &[f32; 4]| (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let own_line: Vec<Option<usize>> = rects
        .iter()
        .map(|r| (0..layout.lines.len()).max_by(|&a, &b| area(r, &layout.lines[a].rect).total_cmp(&area(r, &layout.lines[b].rect))))
        .collect();
    let own_line = &own_line;
    let under = |own: bool| {
        move |&i: &usize| {
            let Some(g) = text.glyph(i) else { return false };
            let (x, y) = ((g.rect[0] + g.rect[2]) / 2.0, (g.rect[1] + g.rect[3]) / 2.0);
            rects
                .iter()
                .zip(own_line.iter())
                .any(|(r, line)| (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y) && (!own || *line == layout.line_of(i)))
        }
    };
    let find = |own: bool| {
        let covered: Vec<usize> = layout.order.iter().copied().filter(inked).filter(under(own)).collect();
        let (&first, &last) = covered.first().zip(covered.last())?;
        let stream = layout.order.get(layout.slot_of(first)?..=layout.slot_of(last)?)?;
        let matches = |fractions: &[Fraction]| words(&Lines::new(layout, text, stream, fractions).plain().0) == stored;
        (stream.iter().copied().filter(inked).eq(covered.iter().copied()) && (matches(&[]) || matches(fractions))).then_some((first, last))
    };
    find(true).or_else(|| find(false))
}

/// The highlight over the glyphs of `run`, with the rectangles and the text of what is there now, with fractions inline, as `y` copies
/// it; none for what is no highlight or when no text is under it.
pub fn rehighlighted(annotation: &Annotation, text: &PageText, run: &Run, fractions: &[Fraction]) -> Option<Annotation> {
    let Annotation::Highlight { id, page, color, comment, style, .. } = annotation else { return None };
    let rects = run.rects(text);
    (!rects.is_empty()).then(|| Annotation::Highlight {
        id: *id,
        page: *page,
        rects,
        color: *color,
        text: Lines::new(&run.layout, text, run.glyphs(), fractions).plain().0,
        comment: comment.clone(),
        style: *style,
    })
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

/// Sets the size of text or a mark.
fn set_size(annotation: &mut Annotation, to: f32) {
    if let Annotation::Text { size, .. } | Annotation::Mark { size, .. } = annotation {
        *size = to;
    }
}

/// The annotation with the corner `corner` of its box dragged to `to`, the opposite corner staying; the size follows the distance
/// along the diagonal, within the limits of `resized`, and it is kept on the page. None for what has no size.
pub fn resized_to(annotation: &Annotation, corner: usize, to: [f32; 2], page: [f32; 2], measure: &impl Fn(&str, f32) -> f32) -> Option<Annotation> {
    if !is_sized(annotation) {
        return None;
    }
    let b = annotation.bounds_with(measure);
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
        Annotation::Text { size, .. } | Annotation::Mark { size, .. } => {
            let (from, wanted) = (*size, (*size * factor).max(MIN_SIZE));
            // Whether the box at `size`, grown from the corner that stays, lies on the page.
            let fits = |size: f32| {
                let [l, t, r, bt] = at_size(annotation, size, page, measure).bounds_with(measure);
                let (w, h) = (r - l, bt - t);
                let (x, y) = (if d[0] >= 0.0 { o[0] } else { o[0] - w }, if d[1] >= 0.0 { o[1] } else { o[1] - h });
                x >= 0.0 && y >= 0.0 && x + w <= page[0] && y + h <= page[1]
            };
            let mut best = wanted;
            if factor > 1.0 && !fits(wanted) {
                // Dragged past what fits: the largest size that does, found between the size it had and the one asked for.
                let (mut low, mut high) = (from, wanted);
                for _ in 0..30 {
                    let mid = (low + high) / 2.0;
                    if fits(mid) {
                        low = mid;
                    } else {
                        high = mid;
                    }
                }
                best = low;
            }
            out = at_size(annotation, best, page, measure);
        }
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
        let nb = out.bounds_with(measure);
        let new = [[nb[0], nb[1]], [nb[2], nb[1]], [nb[2], nb[3]], [nb[0], nb[3]]][(corner + 2) % 4];
        out = translated(&out, [o[0] - new[0], o[1] - new[1]]);
    }
    Some(kept_on_page(out, page, measure))
}

/// The annotation as a drag that began at `start` on `base` has it with the pointer at `now` (page points).
pub fn dragged(
    base: &Annotation,
    kind: DragKind,
    start: [f32; 2],
    now: [f32; 2],
    page: [f32; 2],
    note_side: f32,
    measure: &impl Fn(&str, f32) -> f32,
) -> Option<Annotation> {
    match kind {
        DragKind::Move => moved(base, [now[0] - start[0], now[1] - start[1]], page, note_side, measure),
        DragKind::Corner(corner) => resized_to(base, corner, now, page, measure),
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

/// The highlight, underline or strike-through with another comment, an empty one taking it away; none for what carries no comment.
pub fn with_comment(annotation: &Annotation, new: &str) -> Option<Annotation> {
    let mut out = annotation.clone();
    match &mut out {
        Annotation::Highlight { comment, .. } => *comment = new.to_owned(),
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
    /// `centred` re-centres the view on it; pointer paths pass false so the page stays under the pointer.
    pub fn start_edit(&mut self, id: u64, centred: bool) {
        if self.locked {
            return;
        }
        let Some(annotation) = self.side.annotations.iter().find(|a| a.id() == id).cloned() else { return };
        if self.layout_page(annotation.page()).is_none() {
            return;
        }
        let (page, bounds) = (annotation.page(), self.annotation_bounds(&annotation));
        self.view.reveal(&self.doc.layout, page, bounds, centred);
        self.mode =
            Mode::Edit(EditState { chosen: annotation.clone(), original: annotation, count: None, pending: Vec::new(), ends: None, drag: None });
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
    fn change_edited(&mut self, why: &str, change: impl FnOnce(&Self, &Annotation) -> Option<Annotation>) -> bool {
        let Some(current) = self.editing() else { return false };
        let Some(changed) = change(self, current) else {
            self.say(format!("{} has no {why}", with_article(label(current))));
            return false;
        };
        self.put_edited(changed);
        true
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

    /// Scrolls to the annotation, which keys may have moved off the screen; `centred` re-centres the view on it.
    fn show_edited(&mut self, centred: bool) {
        let Some((page, bounds)) = self.editing().map(|a| (a.page(), self.annotation_bounds(a))) else { return };
        self.view.reveal(&self.doc.layout, page, bounds, centred);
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
        if let Some(digit) = stroke.text().and_then(|c| c.to_digit(10)).filter(|_| state.pending.is_empty()) {
            if has_color(&state.original) {
                self.recolor_edited(digit);
            } else if let Some(count) = counted(count, digit) {
                state.count = Some(count);
            }
            return;
        }
        state.pending.push(stroke.clone());
        let found = |wanted| Action::edit_actions().find(|a| self.keymap.sequence(&state.pending, *a) == wanted);
        let action = found(Sequence::Exact);
        if action.is_none() && found(Sequence::Prefix).is_some() {
            return;
        }
        state.count = None;
        let typed = std::mem::take(&mut state.pending);
        match action {
            Some(action) => self.edit_act(action, count.unwrap_or(1)),
            None => self.say(format!("{} is not an edit key", notation_of(&typed))),
        }
    }

    /// The `digit`th colour of the hotbar, if there is one.
    fn recolor_edited(&mut self, digit: u32) {
        let Some(color) = (digit as usize).checked_sub(1).and_then(|i| self.config.hotbar.colors.get(i)).map(|c| c.rgb()) else { return };
        self.change_edited("colour", |_, a| recolored(a, color));
        // The colour is no part of where the user put it, so the chosen annotation takes it too and the next resize keeps it.
        if let Mode::Edit(state) = &mut self.mode {
            state.chosen = recolored(&state.chosen, color).unwrap_or_else(|| state.chosen.clone());
        }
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
                self.resize_edited(larger);
            }
            Action::AnnotationText => self.edit_text(),
            Action::AnnotationDelete => self.delete_edited(),
            _ => self.edit_ends(action, count),
        }
    }

    /// One step larger or smaller, from where the user put the annotation rather than from where it was slid to on the page.
    fn resize_edited(&mut self, larger: bool) {
        let Mode::Edit(state) = &self.mode else { return };
        let chosen = state.chosen.clone();
        let Some(page) = self.layout_page(chosen.page()) else { return };
        let (shown, free) = match resized_from(&chosen, larger, page, &|l, s| self.text_page_width(l, s)) {
            None => {
                self.say(format!("{} has no size", with_article(label(&chosen))));
                return;
            }
            Some(Resize::Refused(size)) => {
                self.say(match size {
                    Some(size) => format!("size {size:.1}: the largest that fits the page"),
                    None => format!("{} is the largest that fits the page", with_article(label(&chosen))),
                });
                return;
            }
            Some(Resize::Resized { shown, free }) => (shown, free),
        };
        self.put_edited(shown);
        if let Mode::Edit(state) = &mut self.mode {
            state.chosen = free;
        }
        self.show_edited(false);
    }

    /// Takes what is stored as the place the user chose, after a move or a drag.
    fn choose_shown(&mut self) {
        let shown = self.editing().cloned();
        if let (Mode::Edit(state), Some(shown)) = (&mut self.mode, shown) {
            state.chosen = shown;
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
        let layout = self.layouts.borrow_mut().get(page, &text);
        let fractions = self.page_fractions(page);
        let Mode::Edit(state) = &self.mode else { return };
        let Some((anchor, mut caret)) = state.ends.or_else(|| highlight_span(&layout, &text, &fractions, &rects, &stored)) else {
            let label = self.editing().map_or("highlight", label);
            self.say(format!("the text under the {label} is not what it was made from"));
            return;
        };
        let motion = match action {
            Action::AnnotationWordForward => Some(Motion::WordForward),
            Action::AnnotationWordBack => Some(Motion::WordBack),
            Action::AnnotationWordEnd => Some(Motion::WordEnd),
            Action::AnnotationWordEndBack => Some(Motion::WordEndBack),
            _ => None,
        };
        match motion {
            Some(motion) => {
                let (to, _) = visual::step_n(&self.doc.text, self.layouts.get_mut(), (page, caret), motion, None, count);
                let now = match motion {
                    _ if to.0 == page => to.1,
                    // The page's first glyph ends no word, so the end stays where it is.
                    Motion::WordEndBack => caret,
                    Motion::WordBack => layout.order.first().copied().unwrap_or(0),
                    _ => layout.order.last().copied().unwrap_or(0),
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
        let runs = covered(&self.doc.text, self.layouts.get_mut(), (page, anchor), (page, caret), Shape::Stream, |_| true);
        if let Some(changed) = self.editing().zip(runs.first()).and_then(|(a, run)| rehighlighted(a, &text, run, &fractions)) {
            self.put_edited(changed);
            self.choose_shown();
            self.show_edited(self.config.view.follow_centred);
        }
    }

    /// What a press at `at` on `page` would drag: a corner of what has a size, or else the annotation, but not a highlight.
    fn edit_grab(&self, page: usize, at: [f32; 2]) -> Option<(DragKind, Annotation)> {
        let current = self.editing().filter(|a| a.page() == page).cloned()?;
        let b = self.annotation_bounds(&current);
        let reach = (6.0 / self.view.zoom).min((b[2] - b[0]).max(b[3] - b[1]) / 3.0);
        let kind = match corner_near(b, at, reach) {
            Some(corner) if is_sized(&current) => DragKind::Corner(corner),
            _ if !matches!(current, Annotation::Highlight { .. }) && self.annotation_hit(&current, at, 4.0 / self.view.zoom) => DragKind::Move,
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
            state.pending.clear();
            state.drag = Some(Drag { kind, start: at, base });
        }
    }

    /// Carries the drag to the pointer at `p` on the screen.
    pub fn drag_edited(&mut self, p: egui::Pos2) {
        let Mode::Edit(EditState { drag: Some(drag), .. }) = &self.mode else { return };
        let page = drag.base.page();
        let Some(size) = self.layout_page(page) else { return };
        let now = self.view.transform(&self.doc.layout, page).to_page(p);
        if let Some(changed) =
            dragged(&drag.base, drag.kind, drag.start, now, size, self.config.view.note_icon_size, &|l, s| self.text_page_width(l, s))
        {
            self.put_edited(changed);
            self.choose_shown();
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
        let changed = self.change_edited("position to move", |app, a| {
            let page = app.layout_page(a.page())?;
            let dir = page_direction(rotation, page, dir);
            moved(a, [dir[0] * step, dir[1] * step], page, app.config.view.note_icon_size, &|l, s| app.text_page_width(l, s))
        });
        if changed {
            self.show_edited(self.config.view.follow_centred);
        }
        self.choose_shown();
    }

    /// Opens the bar with the text of a note or of typed text, or the comment of a highlight. The session ends first, with what it changed.
    fn edit_text(&mut self) {
        let Some(current) = self.editing().cloned() else { return };
        let (kind, page, at, text) = match &current {
            Annotation::Note { page, at, text, .. } => (EntryKind::Note, *page, *at, text.clone()),
            Annotation::Text { page, at, text, .. } => (EntryKind::Text, *page, *at, text.clone()),
            Annotation::Highlight { page, comment, .. } => (EntryKind::Comment, *page, [0.0; 2], comment.clone()),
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
    use crate::store::{MarkKind, NOTE_SIDE};

    const PAGE: [f32; 2] = [200.0, 300.0];

    fn helvetica(line: &str, size: f32) -> f32 {
        crate::store::fitted_width(line, size, 0.0)
    }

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
    fn a_big_note_put_near_the_edge_moves_at_once_from_where_it_shows() {
        let side = NOTE_SIDE * 3.0;
        let at = [PAGE[0] - NOTE_SIDE, 50.0];
        let note = Annotation::Note { id: 1, page: 0, at, color: [0; 3], text: String::new() };
        let shown = note_corner(at, side, PAGE);
        let Some(Annotation::Note { at: now, .. }) = moved(&note, [-5.0, 0.0], PAGE, side, &helvetica) else { panic!("a note moves") };
        assert!(now[0] < shown[0] && now[0] >= shown[0] - 5.01, "{shown:?} {now:?}");
    }

    #[test]
    fn a_moved_item_stays_on_the_page() {
        for item in items() {
            for delta in [[-500.0, -500.0], [500.0, 500.0], [-500.0, 500.0], [500.0, -500.0]] {
                let moved = moved(&item, delta, PAGE, NOTE_SIDE, &helvetica).expect("movable");
                assert!(inside(&moved), "{} left the page", label(&item));
                assert_ne!(moved, item, "{} did not move", label(&item));
            }
        }
    }

    #[test]
    fn text_moved_to_the_right_edge_ends_where_the_clamp_takes_it_to_end() {
        let text = Annotation::Text { id: 1, page: 0, at: [10.0, 10.0], size: 12.0, text: "awesome".to_owned(), lines: vec![] };
        let Some(Annotation::Text { at, .. }) = moved(&text, [5000.0, 0.0], PAGE, NOTE_SIDE, &helvetica) else { panic!("text moves") };
        let fitted = crate::store::fitted_width("awesome", 12.0, 0.0);
        assert!(at[0] + fitted >= PAGE[0] - 0.01, "stopped short of the edge, so the drawing does not pin it there");
    }

    #[test]
    fn text_wider_on_screen_than_in_helvetica_is_moved_to_end_on_the_edge() {
        // Stands for CJK or a wide interface font, which Helvetica's metrics undercount.
        let wide = |line: &str, size: f32| helvetica(line, size) * 1.8;
        let text = Annotation::Text { id: 1, page: 0, at: [10.0, 10.0], size: 12.0, text: "awesome".to_owned(), lines: vec![] };
        let Some(moved) = moved(&text, [5000.0, 0.0], PAGE, NOTE_SIDE, &wide) else { panic!("text moves") };
        let Annotation::Text { at, .. } = &moved else { panic!("still text") };
        let measured = wide("awesome", 12.0);
        assert!(at[0] + measured <= PAGE[0] + 0.01, "ends past the page");
        assert!(at[0] + measured >= PAGE[0] - 0.01, "stops short of the edge");
        assert!(moved.bounds_with(wide)[2] >= at[0] + measured - 0.01, "the bounds are narrower than the text");
        assert!(moved.bounds_with(wide)[2] > moved.bounds()[2], "the bounds ignore the measure");
    }

    #[test]
    fn a_highlight_does_not_move() {
        let highlight = Annotation::Highlight {
            id: 1,
            page: 0,
            rects: vec![[1.0, 1.0, 20.0, 9.0]],
            color: [0; 3],
            text: String::new(),
            comment: String::new(),
            style: Default::default(),
        };
        assert_eq!(moved(&highlight, [5.0, 5.0], PAGE, NOTE_SIDE, &helvetica), None);
    }

    /// One step as the session takes it: what is shown and what the next step starts from; a refused step changes nothing.
    fn step(chosen: &Annotation, larger: bool, page: [f32; 2]) -> Option<(Annotation, Annotation)> {
        match resized_from(chosen, larger, page, &helvetica)? {
            Resize::Resized { shown, free } => Some((shown, free)),
            Resize::Refused(_) => Some((kept_on_page(chosen.clone(), page, &helvetica), chosen.clone())),
        }
    }

    /// What is shown after one step.
    fn resized(annotation: &Annotation, larger: bool, page: [f32; 2], _measure: &impl Fn(&str, f32) -> f32) -> Option<Annotation> {
        step(annotation, larger, page).map(|(shown, _)| shown)
    }

    #[test]
    fn growing_never_leaves_the_page() {
        for item in items() {
            let (mut grown, mut free) = (item.clone(), item.clone());
            for _ in 0..200 {
                if let Some(next) = step(&free, true, PAGE) {
                    (grown, free) = next;
                }
            }
            assert!(inside(&grown) || matches!(grown, Annotation::Text { .. }), "{}", label(&item));
        }
        assert_eq!(resized(&items()[0], true, PAGE, &helvetica), None, "a note has one size");
    }

    #[test]
    fn a_mark_grows_past_72_while_it_fits_the_page_and_no_further() {
        let page = [1000.0, 1000.0];
        let mark = Annotation::Mark { id: 1, page: 0, at: [500.0, 500.0], size: 72.0, mark: MarkKind::Check };
        let (mut grown, mut free) = (mark.clone(), mark.clone());
        for _ in 0..2000 {
            (grown, free) = step(&free, true, page).expect("a step");
        }
        let Annotation::Mark { size, .. } = grown else { panic!("a mark") };
        assert!(size > 72.0, "it grew past 72");
        assert!(fits_page(&grown, page, &helvetica), "it still fits the page");
        let again = resized(&grown, true, page, &helvetica).expect("a step");
        assert_eq!(again, grown, "one more step would not fit");
    }

    #[test]
    fn dragging_a_corner_of_text_or_a_mark_far_out_stops_at_the_page_instead_of_leaving_it() {
        let page = [300.0, 300.0];
        let text = Annotation::Text { id: 1, page: 0, at: [100.0, 100.0], size: 12.0, text: "some words".to_owned(), lines: vec![] };
        let mark = Annotation::Mark { id: 2, page: 0, at: [100.0, 100.0], size: 12.0, mark: MarkKind::Check };
        for item in [text, mark] {
            let b = item.bounds_with(helvetica);
            let area = |[l, t, r, bt]: [f32; 4]| (r - l) * (bt - t);
            for corner in 0..4 {
                let corners = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]];
                let (c, o) = (corners[corner], corners[(corner + 2) % 4]);
                let out = [c[0] + (c[0] - o[0]) * 500.0, c[1] + (c[1] - o[1]) * 500.0];
                let dragged = resized_to(&item, corner, out, page, &helvetica).expect("sized");
                assert!(fits_page(&dragged, page, &helvetica), "{} corner {corner}", label(&item));
                let [l, t, r, bt] = dragged.bounds_with(helvetica);
                assert!(l >= -0.01 && t >= -0.01 && r <= page[0] + 0.01 && bt <= page[1] + 0.01, "{} corner {corner}", label(&item));
                assert!(area([l, t, r, bt]) > area(b), "{} corner {corner} grew", label(&item));
                let after = [[l, t], [r, t], [r, bt], [l, bt]][(corner + 2) % 4];
                assert!((after[0] - o[0]).abs() < 0.01 && (after[1] - o[1]).abs() < 0.01, "{} corner {corner}: {after:?} is not {o:?}", label(&item));
                let touches = l <= 1.0 || t <= 1.0 || r >= page[0] - 1.0 || bt >= page[1] - 1.0;
                assert!(touches, "{} corner {corner} reaches a page edge", label(&item));
            }
        }
    }

    #[test]
    fn text_that_would_not_fit_the_page_once_broken_again_does_not_grow_by_key_or_drag_and_still_shrinks() {
        // Wider than the page in one line, and two lines of it are taller than the page.
        let page = [60.0, 40.0];
        let text = Annotation::Text { id: 1, page: 0, at: [0.0, 5.0], size: 20.0, text: "a rather long line".to_owned(), lines: vec![] };
        let Some(Annotation::Text { size, .. }) = resized(&text, true, page, &helvetica) else { panic!("text") };
        assert_eq!(size, 20.0, "no growing while it does not fit");
        assert_eq!(resized_from(&text, true, page, &helvetica), Some(Resize::Refused(Some(20.0))), "the refusal is told");
        let Some(Annotation::Text { size, .. }) = resized(&text, false, page, &helvetica) else { panic!("text") };
        assert!(size < 20.0, "shrinking works");
        let b = text.bounds_with(helvetica);
        let Some(Annotation::Text { size, .. }) = resized_to(&text, 2, [b[2] + 100.0, b[3] + 100.0], page, &helvetica) else { panic!("text") };
        assert!(size <= 20.0, "no growing by drag either");
    }

    #[test]
    fn text_wider_than_the_page_in_one_line_grows_while_it_fits_broken_again() {
        let page = [60.0, 300.0];
        let text = Annotation::Text { id: 1, page: 0, at: [0.0, 20.0], size: 20.0, text: "a rather long line".to_owned(), lines: vec![] };
        let Some(Annotation::Text { size, lines, .. }) = resized(&text, true, page, &helvetica) else { panic!("text") };
        assert!(size > 20.0, "grown, as typing it would allow");
        assert!(lines.len() > 1, "broken again for the new size");
    }

    #[test]
    fn a_signature_stays_within_the_page_and_above_the_least_size() {
        let sig = items().into_iter().find(|a| matches!(a, Annotation::Signature { .. })).expect("a signature");
        let (mut big, mut small) = (sig.clone(), sig.clone());
        let (mut big_free, mut small_free) = (sig.clone(), sig);
        for _ in 0..200 {
            (big, big_free) = step(&big_free, true, PAGE).expect("a step");
            (small, small_free) = step(&small_free, false, PAGE).expect("a step");
        }
        assert_eq!(resized_from(&big_free, true, PAGE, &helvetica), Some(Resize::Refused(None)), "a signature at its largest says so");
        let [l, t, r, b] = big.bounds();
        assert!(r - l <= PAGE[0] + 0.01 && b - t <= PAGE[1] + 0.01);
        let [l, t, r, b] = small.bounds();
        assert!((r - l).max(b - t) >= SIGNATURE_MIN - 0.01);
    }

    #[test]
    fn growing_beside_an_edge_and_shrinking_again_returns_to_where_it_was() {
        let text = Annotation::Text { id: 1, page: 0, at: [170.0, 20.0], size: 12.0, text: "word".to_owned(), lines: vec![] };
        let mark = Annotation::Mark { id: 2, page: 0, at: [193.0, 20.0], size: 12.0, mark: MarkKind::Dot };
        let sig = Annotation::Signature { id: 3, page: 0, strokes: vec![vec![[120.0, 10.0], [190.0, 40.0]]], width: 0.6 };
        for start in [text, mark, sig] {
            // The session keeps the chosen annotation; the page shows it slid inside.
            let (mut shown, mut chosen) = (start.clone(), start.clone());
            let mut crossed = false;
            for larger in std::iter::repeat_n(true, 8).chain(std::iter::repeat_n(false, 8)) {
                (shown, chosen) = step(&chosen, larger, PAGE).expect("sized");
                assert!(inside(&shown), "{} left the page", label(&start));
                crossed |= larger && shown.bounds()[2] >= PAGE[0] - 0.01;
            }
            assert!(crossed, "{} never reached the edge", label(&start));
            if let (Annotation::Signature { width: back, .. }, Annotation::Signature { width: was, .. }) = (&chosen, &start) {
                assert!((back - was).abs() < 0.001, "the pen did not come back: {back} {was}");
            }
            let (a, b) = (shown.bounds(), start.bounds());
            assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01), "{} did not come back: {a:?} {b:?}", label(&start));
        }
    }

    #[test]
    fn text_that_wraps_when_grown_unwraps_to_its_lines_when_shrunk_again() {
        let page = [120.0, 300.0];
        let text = "one two three four".to_owned();
        let at = [60.0, 40.0];
        let start = Annotation::Text { id: 1, page: 0, at, size: 8.0, text, lines: vec![] };
        let (mut shown, mut chosen) = (start.clone(), start.clone());
        let mut wrapped = false;
        for larger in std::iter::repeat_n(true, 10).chain(std::iter::repeat_n(false, 10)) {
            (shown, chosen) = step(&chosen, larger, page).expect("text");
            wrapped |= matches!(&shown, Annotation::Text { lines, .. } if lines.len() > 1);
        }
        assert!(wrapped, "it wrapped on the way up");
        let (Annotation::Text { size, lines, at: back, .. }, Some(Annotation::Text { lines: first, at: was, .. })) =
            (&shown, Some(kept_on_page(at_size(&start, 8.0, page, &helvetica), page, &helvetica)))
        else {
            panic!("text")
        };
        assert_eq!(*size, 8.0);
        assert_eq!(lines, &first, "the lines are those of the original size");
        assert!((back[0] - was[0]).abs() < 0.01 && (back[1] - was[1]).abs() < 0.01, "back where it was: {back:?} {was:?}");
    }

    #[test]
    fn a_session_is_one_step_and_one_undo_restores_the_original() {
        let original = items().remove(2);
        let mut current = original.clone();
        for dir in [[4.0, 0.0], [0.0, 4.0], [-400.0, 0.0]] {
            current = moved(&current, dir, PAGE, NOTE_SIDE, &helvetica).unwrap_or(current);
        }
        current = resized(&current, true, PAGE, &helvetica).unwrap_or(current);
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
                let (mut grown, mut free) = (item.clone(), item.clone());
                for _ in 0..4 {
                    (grown, free) = step(&free, true, PAGE).unwrap_or((grown, free));
                    assert!(inside(&grown), "{} left the page at {at:?}", label(&item));
                }
            }
        }
    }

    #[test]
    fn undoing_a_session_that_ends_in_deleting_restores_the_original() {
        let original = items().remove(2);
        let moved_then = moved(&original, [30.0, 0.0], PAGE, NOTE_SIDE, &helvetica).unwrap();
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
            glyphs.push(crate::text::TextGlyph::new(
                ch.to_string(),
                [x, 0.0, x + 10.0, 10.0],
                [[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]],
                [1.0, 0.0],
            ));
        }
        let space_before = line.chars().enumerate().map(|(c, _)| c > 0 && line.chars().nth(c - 1) == Some(' ')).collect();
        let n = glyphs.len();
        PageText::from_parts(glyphs, vec![0; n], space_before)
    }

    /// What lies between glyphs `a` and `b` of `page`, in layout order.
    fn between(page: &PageText, a: usize, b: usize) -> Run {
        let texts = [Some(std::sync::Arc::new(page.clone()))];
        covered(&texts, &mut Default::default(), (0, a), (0, b), Shape::Stream, |_| true).remove(0)
    }

    fn width_of(r: &[[f32; 4]]) -> f32 {
        r.iter().map(|r| r[2] - r[0]).sum()
    }

    fn rects_and_text(a: Option<Annotation>) -> (Vec<[f32; 4]>, String) {
        let Some(Annotation::Highlight { rects, text, .. }) = a else { panic!("a highlight") };
        (rects, text)
    }

    #[test]
    fn moving_the_ends_of_a_highlight_keeps_its_comment() {
        let page = line_page("ab cd ef");
        let Annotation::Highlight { id, page: at, rects, color, text, style, .. } = highlight_of("ab") else { panic!("a highlight") };
        let commented = Annotation::Highlight { id, page: at, rects, color, text, comment: "why".to_owned(), style };
        let Some(Annotation::Highlight { comment, .. }) = rehighlighted(&commented, &page, &between(&page, 0, 4), &[]) else { panic!("a highlight") };
        assert_eq!(comment, "why");
    }

    #[test]
    fn commenting_on_a_mark_and_clearing_the_comment_leaves_the_mark_as_it_was() {
        let mark = highlight_of("ab");
        let commented = with_comment(&mark, "why").unwrap();
        assert_eq!((commented.id(), commented.page(), commented.bounds()), (mark.id(), mark.page(), mark.bounds()));
        assert_ne!(commented, mark);
        let cleared = with_comment(&commented, "").unwrap();
        assert_eq!(cleared, mark, "the colour, style, rectangles and text are as they were");
        assert!(with_comment(&items()[0], "x").is_none(), "a note has no comment");
    }

    #[test]
    fn re_extending_an_underline_keeps_it_an_underline() {
        let page = line_page("ab cd ef");
        let Annotation::Highlight { id, page: at, rects, color, text, .. } = highlight_of("ab") else { panic!("a highlight") };
        let under =
            Annotation::Highlight { id, page: at, rects, color, text, comment: String::new(), style: crate::store::HighlightStyle::Underline };
        let Some(Annotation::Highlight { style, .. }) = rehighlighted(&under, &page, &between(&page, 0, 4), &[]) else { panic!("a highlight") };
        assert_eq!(style, crate::store::HighlightStyle::Underline);
    }

    #[test]
    fn extending_a_highlight_with_word_forward_updates_its_rects_and_text() {
        let page = line_page("ab cd ef");
        let texts = [Some(std::sync::Arc::new(line_page("ab cd ef")))];
        let (rects, text) = rects_and_text(rehighlighted(&highlight_of("ab"), &page, &between(&page, 0, 1), &[]));
        let (to, _) = visual::step_n(&texts, &mut Default::default(), (0, 1), Motion::WordForward, None, 1);
        assert!(to.1 > 1, "the caret moved forward");
        let (wider, longer) = rects_and_text(rehighlighted(&highlight_over(&rects, &text), &page, &between(&page, 0, to.1), &[]));
        assert!(width_of(&wider) > width_of(&rects), "the rectangles grew");
        assert!(longer.len() > text.len() && longer.starts_with("ab"), "{longer:?}");
        assert!(longer.contains('c') && !longer.contains("ef"), "{longer:?}");
        let span = highlight_span(&Layout::of(&page), &page, &[], &rects, &text).expect("text under it");
        assert!(span.1 > span.0, "the span covers the highlighted glyphs");
    }

    #[test]
    fn a_highlight_is_found_again_only_over_the_text_it_was_made_from() {
        let page = line_page("ab cd ef");
        let layout = Layout::of(&page);
        let rects = [[0.0, 0.0, 20.0, 10.0]];
        assert_eq!(highlight_span(&layout, &page, &[], &rects, "ab"), Some((0, 1)));
        assert!(highlight_span(&layout, &page, &[], &rects, "something else").is_none(), "other text is refused");
        assert!(highlight_span(&layout, &page, &[], &[[500.0, 500.0, 600.0, 600.0]], "ab").is_none(), "no text under it");
    }

    #[test]
    fn shrinking_a_highlight_with_word_back_updates_its_rects_and_text() {
        let page = line_page("ab cd ef");
        let texts = [Some(std::sync::Arc::new(line_page("ab cd ef")))];
        let (rects, text) = rects_and_text(rehighlighted(&highlight_of("ab cd"), &page, &between(&page, 0, 4), &[]));
        let (to, _) = visual::step_n(&texts, &mut Default::default(), (0, 4), Motion::WordBack, None, 1);
        assert!(to.1 < 4, "the caret moved back");
        let (narrower, shorter) = rects_and_text(rehighlighted(&highlight_over(&rects, &text), &page, &between(&page, 0, to.1), &[]));
        assert!(width_of(&narrower) < width_of(&rects), "the rectangles shrank");
        assert!(shorter.len() < text.len() && shorter.starts_with("ab"), "{shorter:?}");
    }

    #[test]
    fn a_highlight_over_a_line_with_a_tall_glyph_is_found_again() {
        // A line with a tall bracket in it, whose box reaches over the glyphs of the line below.
        let mut page = line_page("ab(cd");
        let below = line_page("efghi");
        let n = page.len();
        page.set_rect(2, [20.0, -2.0, 30.0, 22.0]);
        for (c, g) in below.glyphs().enumerate() {
            let [x0, x1] = [g.rect[0], g.rect[2]];
            let quad = [[x0, 24.0], [x1, 24.0], [x1, 14.0], [x0, 14.0]];
            page.push(crate::text::TextGlyph::new(g.text, [x0, 14.0, x1, 24.0], quad, g.direction()));
            page.line_of.push(1);
            page.space_before.push(c == 0);
        }
        page.space_before.set(n, false);
        let layout = Layout::of(&page);
        assert_eq!(layout.lines.len(), 2, "two lines");
        let run = between(&page, 0, n - 1);
        let Some(Annotation::Highlight { rects, text, .. }) = rehighlighted(&highlight_of("ab"), &page, &run, &[]) else { panic!("a highlight") };
        assert_eq!(highlight_span(&layout, &page, &[], &rects, &text), Some((0, n - 1)));
    }

    /// A table read column by column: the labels "a" and "b", then their values "1" and "2".
    fn table_page() -> PageText {
        let mut page = line_page("a");
        for (n, (ch, x, y)) in [("b", 0.0, 12.0), ("1", 200.0, 0.0), ("2", 200.0, 12.0)].into_iter().enumerate() {
            let glyph =
                crate::text::TextGlyph::new(ch, [x, y, x + 10.0, y + 10.0], [[x, y], [x + 10.0, y], [x + 10.0, y + 10.0], [x, y + 10.0]], [1.0, 0.0]);
            page.push(glyph);
            page.line_of.push(n as u32 + 1);
            page.space_before.push(false);
        }
        page
    }

    #[test]
    fn a_highlight_of_a_row_is_kept_as_a_row_when_its_ends_move_and_is_found_again() {
        let page = table_page();
        let layout = Layout::of(&page);
        let Some(Annotation::Highlight { rects, text, .. }) = rehighlighted(&highlight_of("a"), &page, &between(&page, 0, 2), &[]) else {
            panic!("a highlight")
        };
        assert_eq!(text, "a\t1", "the row, as y copies it, and not the label and the label below it");
        assert_eq!(rects.len(), 1, "a rectangle for the row");
        assert_eq!(highlight_span(&layout, &page, &[], &rects, &text), Some((0, 2)));
        assert_eq!(highlight_span(&layout, &page, &[], &rects, "a b 1 2"), None, "not what the highlight was made from");
    }

    fn highlight_of(text: &str) -> Annotation {
        Annotation::Highlight {
            id: 1,
            page: 0,
            rects: vec![[0.0, 0.0, 20.0, 10.0]],
            color: [0; 3],
            text: text.to_owned(),
            comment: String::new(),
            style: Default::default(),
        }
    }

    fn highlight_over(rects: &[[f32; 4]], text: &str) -> Annotation {
        Annotation::Highlight {
            id: 1,
            page: 0,
            rects: rects.to_vec(),
            color: [0; 3],
            text: text.to_owned(),
            comment: String::new(),
            style: Default::default(),
        }
    }

    #[test]
    fn a_dragged_item_stays_on_the_page() {
        for item in items() {
            for now in [[-500.0, -500.0], [900.0, 900.0], [-500.0, 900.0], [900.0, -500.0]] {
                let moved = dragged(&item, DragKind::Move, [20.0, 20.0], now, PAGE, NOTE_SIDE, &helvetica).expect("movable");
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
                let grown =
                    dragged(&item, DragKind::Corner(i), c, [o[0] + (c[0] - o[0]) * 2.0, o[1] + (c[1] - o[1]) * 2.0], PAGE, NOTE_SIDE, &helvetica);
                let grown = grown.expect("sized");
                assert!(inside(&grown) || matches!(grown, Annotation::Text { .. }), "{} left the page", label(&item));
                let [gl, gt, gr, gb] = grown.bounds();
                assert!((gr - gl) * (gb - gt) > (r - l) * (b - t), "{} did not grow", label(&item));
            }
        }
        assert_eq!(dragged(&items()[0], DragKind::Corner(0), [0.0; 2], [5.0, 5.0], PAGE, NOTE_SIDE, &helvetica), None, "a note has no size");
    }

    #[test]
    fn a_corner_is_found_only_near_it() {
        assert_eq!(corner_near([10.0, 10.0, 50.0, 40.0], [48.0, 39.0], 5.0), Some(2));
        assert_eq!(corner_near([10.0, 10.0, 50.0, 40.0], [30.0, 25.0], 5.0), None);
    }
}
