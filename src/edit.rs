//! Editing a placed annotation: moving, resizing and recolouring it, and the one undo step a whole session makes.

use crate::app::{App, Edit, Entry, EntryKind, Mode};
use crate::hint::{keep_inside, page_direction};
use crate::keymap::{Action, Stroke, notation_of};
use crate::store::Annotation;

/// An annotation being edited. The annotation itself lives in the sidecar and changes as keys are pressed; `original` is what it
/// was when the session began, which leaving turns into one undo step.
#[derive(Clone, Debug)]
pub struct EditState {
    pub original: Annotation,
    /// The digits typed so far, a count for the next move.
    pub count: Option<u32>,
}

/// The keys that mean something while editing, besides digits and the key that cancels.
const EDIT_ACTIONS: [Action; 8] = [
    Action::AnnotationLeft,
    Action::AnnotationRight,
    Action::AnnotationUp,
    Action::AnnotationDown,
    Action::AnnotationSmaller,
    Action::AnnotationLarger,
    Action::AnnotationText,
    Action::AnnotationDelete,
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
        Annotation::Highlight { .. } => "highlight",
        Annotation::Stroke { .. } => "ink",
        Annotation::Note { .. } => "note",
        Annotation::Text { .. } => "text",
        Annotation::Mark { .. } => "mark",
        Annotation::Signature { .. } => "signature",
    }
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
        self.mode = Mode::Edit(EditState { original: annotation, count: None });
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
            self.say(format!("a {} has no {why}", label(current)));
            return;
        };
        let changed = self.relaid_text(changed);
        let id = changed.id();
        if let Some(slot) = self.side.annotations.iter_mut().find(|a| a.id() == id) {
            *slot = changed;
        }
        self.mark_dirty();
        self.show_edited();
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
            _ => {}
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
        let highlight = Annotation::Highlight { id: 1, page: 0, rects: vec![[1.0, 1.0, 20.0, 9.0]], color: [0; 3], text: String::new() };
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
}
