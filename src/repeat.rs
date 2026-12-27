//! What `repeat` does again: the last action on a selection, with the text object that made the selection, without a window.

use crate::app::Selection;
use crate::select::Shape;
use crate::store::HighlightStyle;
use crate::textobj::{Object, Selected};

/// The actions that can be repeated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    /// Highlight, underline or strike through.
    Mark(HighlightStyle),
    /// Copy the text.
    Copy,
}

/// A text object, how much it took and the shape of the selection it made.
pub type Recorded = (Object, u32, Shape);

/// The last action that was done, and the text object with its count, if one made the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repeat {
    pub deed: Deed,
    pub object: Option<Recorded>,
}

/// The text object that shaped visual mode's selection last: how much it has taken and the selection it made. Unlike
/// `textobj::Made`, it is forgotten once anything else shapes the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grown {
    object: Object,
    count: u32,
    made: Selected,
}

/// What is kept after `object` turned the selection `at` into `to`. Pressing the same object again adds to its count.
pub fn grown(before: Option<Grown>, at: Selected, object: Object, count: Option<u32>, to: Selected) -> Grown {
    let earlier = before.filter(|g| g.object == object && g.made == at).map_or(0, |g| g.count);
    Grown { object, count: earlier.saturating_add(count.unwrap_or(1).max(1)), made: to }
}

/// The text object to record with an action on `selection`: none if the selection is no longer the one it made.
pub fn object_of(grown: Option<Grown>, selection: Option<Selection>) -> Option<Recorded> {
    let made = |g: &Grown| Some(Selection::new(g.made.anchor, g.made.caret, g.made.shape)) == selection;
    grown.filter(made).map(|g| (g.object, g.count, g.made.shape))
}

/// What `repeat` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plan {
    /// There is nothing to do again.
    Nothing,
    /// The action, on the selection there is.
    Selection(Deed),
    /// A word is picked first.
    Pick(Repeat),
}

pub fn plan(last: Option<Repeat>, selected: bool) -> Plan {
    match last {
        None => Plan::Nothing,
        Some(last) if selected => Plan::Selection(last.deed),
        Some(last) => Plan::Pick(last),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upto(glyph: usize) -> Selected {
        Selected { anchor: (0, 0), caret: (0, glyph), shape: Shape::Stream }
    }

    #[test]
    fn presses_of_one_object_add_up_while_nothing_else_shapes_the_selection() {
        let first = grown(None, upto(0), Object::Paragraph, None, upto(5));
        let second = grown(Some(first), upto(5), Object::Paragraph, Some(2), upto(9));
        let selection = |s: Selected| Some(Selection::new(s.anchor, s.caret, s.shape));
        assert_eq!(object_of(Some(second), selection(upto(9))), Some((Object::Paragraph, 3, Shape::Stream)));
        assert_eq!(object_of(Some(second), selection(upto(8))), None, "another selection, as from the mouse");
        assert_eq!(grown(Some(first), upto(5), Object::Sentence, None, upto(9)).count, 1, "another object");
        assert_eq!(grown(Some(first), upto(6), Object::Paragraph, None, upto(9)).count, 1, "the selection had changed");
    }
}
