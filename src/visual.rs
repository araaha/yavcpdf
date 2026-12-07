//! Visual mode: moving a caret over the page text and the selection it makes, without a window.

use std::sync::Arc;

use pdfcraft_render::PageText;

use crate::app::Selection;
use crate::hint::{Target, TargetKind, intersects, union};

/// A glyph of the document: its page and its index in that page's text.
pub type Pos = (usize, usize);

/// One step of the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Down,
    Up,
    WordForward,
    WordBack,
    WordEnd,
    LineStart,
    LineEnd,
}

/// The most steps one counted motion takes.
const MAX_COUNT: u32 = 10_000;

type Texts = [Option<Arc<PageText>>];

/// The text of `page` when it has arrived and has glyphs.
fn loaded(texts: &Texts, page: usize) -> Option<&PageText> {
    texts.get(page)?.as_deref().filter(|t| !t.is_empty())
}

/// The pages after (or before) `page` that have glyphs, nearest first, up to the first page whose text has not arrived.
fn pages_from(texts: &Texts, page: usize, forward: bool) -> Vec<usize> {
    let arrived = |p: &usize| texts.get(*p).is_some_and(Option::is_some);
    if forward {
        (page.saturating_add(1)..texts.len()).take_while(arrived).filter(|&p| loaded(texts, p).is_some()).collect()
    } else {
        (0..page.min(texts.len())).rev().take_while(arrived).filter(|&p| loaded(texts, p).is_some()).collect()
    }
}

/// The words of a page as first and last glyph: not blanks, not runs of separators such as "·".
fn words(text: &PageText) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.glyphs.len() {
        if text.glyphs[i].text.trim().is_empty() {
            i += 1;
            continue;
        }
        let Some((first, last)) = text.word_at(i) else { break };
        i = last.max(i) + 1;
        if text.glyphs[first..=last].iter().any(|g| g.text.chars().any(char::is_alphanumeric)) {
            out.push((first, last));
        }
    }
    out
}

fn x_centre(text: &PageText, i: usize) -> f32 {
    text.glyphs.get(i).map_or(0.0, |g| (g.rect[0] + g.rect[2]) / 2.0)
}

/// The glyph of `first..=last` whose centre is nearest to `x`.
fn nearest(text: &PageText, (first, last): (usize, usize), x: f32) -> usize {
    (first..=last).min_by(|&a, &b| (x_centre(text, a) - x).abs().total_cmp(&(x_centre(text, b) - x).abs())).unwrap_or(first)
}

/// The caret moved on the first page after (or before) `page` that has a word, picking a word with `pick`.
fn word_on_other_page(texts: &Texts, page: usize, forward: bool, pick: impl Fn(&[(usize, usize)]) -> Option<usize>) -> Option<Pos> {
    pages_from(texts, page, forward).into_iter().find_map(|p| {
        let all = words(loaded(texts, p)?);
        Some((p, pick(&all)?))
    })
}

fn horizontal(texts: &Texts, (page, i): Pos, text: &PageText, forward: bool) -> Pos {
    if forward && i + 1 < text.glyphs.len() {
        return (page, i + 1);
    }
    if !forward && i > 0 {
        return (page, i - 1);
    }
    match pages_from(texts, page, forward).first().and_then(|&p| Some((p, loaded(texts, p)?.glyphs.len()))) {
        Some((p, len)) => (p, if forward { 0 } else { len - 1 }),
        None => (page, i),
    }
}

fn vertical(texts: &Texts, (page, i): Pos, text: &PageText, down: bool, x: f32) -> Pos {
    let Some((first, last)) = text.line_at(i) else { return (page, i) };
    if down && last + 1 < text.glyphs.len() {
        return text.line_at(last + 1).map_or((page, i), |l| (page, nearest(text, l, x)));
    }
    if !down && first > 0 {
        return text.line_at(first - 1).map_or((page, i), |l| (page, nearest(text, l, x)));
    }
    for p in pages_from(texts, page, down).into_iter().take(1) {
        let Some(other) = loaded(texts, p) else { continue };
        let edge = if down { 0 } else { other.glyphs.len() - 1 };
        if let Some(l) = other.line_at(edge) {
            return (p, nearest(other, l, x));
        }
    }
    (page, i)
}

fn word_motion(texts: &Texts, (page, i): Pos, text: &PageText, motion: Motion) -> Pos {
    let all = words(text);
    let found = match motion {
        Motion::WordForward => all.iter().find(|w| w.0 > i).map(|w| w.0),
        Motion::WordEnd => all.iter().find(|w| w.1 > i).map(|w| w.1),
        _ => all.iter().rev().find(|w| w.0 < i).map(|w| w.0),
    };
    if let Some(g) = found {
        return (page, g);
    }
    let other = match motion {
        Motion::WordForward => word_on_other_page(texts, page, true, |w| w.first().map(|w| w.0)),
        Motion::WordEnd => word_on_other_page(texts, page, true, |w| w.first().map(|w| w.1)),
        _ => word_on_other_page(texts, page, false, |w| w.last().map(|w| w.0)),
    };
    other.unwrap_or((page, i))
}

/// Moves the caret one step. Returns the new position and the column (`goal_x`) up and down aim for: they keep it, taking it from the
/// caret when it is `None`, and every other motion forgets it. Motions cross pages that have text; with nowhere to go the caret stays.
pub fn step(texts: &Texts, at: Pos, motion: Motion, goal_x: Option<f32>) -> (Pos, Option<f32>) {
    let Some(text) = loaded(texts, at.0) else { return (at, None) };
    let at = (at.0, at.1.min(text.glyphs.len() - 1));
    let to = match motion {
        Motion::Left => horizontal(texts, at, text, false),
        Motion::Right => horizontal(texts, at, text, true),
        Motion::Down | Motion::Up => {
            let x = goal_x.unwrap_or_else(|| x_centre(text, at.1));
            return (vertical(texts, at, text, motion == Motion::Down, x), Some(x));
        }
        Motion::WordForward | Motion::WordBack | Motion::WordEnd => word_motion(texts, at, text, motion),
        Motion::LineStart => (at.0, text.line_at(at.1).map_or(at.1, |l| l.0)),
        Motion::LineEnd => (at.0, text.line_at(at.1).map_or(at.1, |l| l.1)),
    };
    (to, None)
}

/// Where the caret goes to take in the word `first..=last` of `page`: its end if the word is after `anchor`, else its start.
pub fn caret_for_word(anchor: Pos, page: usize, first: usize, last: usize) -> Pos {
    if (page, first) >= anchor { (page, last) } else { (page, first) }
}

/// `step` applied `count` times (0 counts as 1, at most `MAX_COUNT`), stopping when a step leaves the caret where it was.
pub fn step_n(texts: &Texts, at: Pos, motion: Motion, goal_x: Option<f32>, count: u32) -> (Pos, Option<f32>) {
    let mut now = (at, goal_x);
    for _ in 0..count.clamp(1, MAX_COUNT) {
        let next = step(texts, now.0, motion, now.1);
        if next.0 == now.0 {
            return next;
        }
        now = next;
    }
    now
}

/// The selection between `anchor` and `caret`, inclusive; when `linewise`, the whole lines of both ends.
pub fn selection(texts: &Texts, anchor: Pos, caret: Pos, linewise: bool) -> Selection {
    let mut sel = Selection::new(anchor, caret);
    if linewise {
        if let Some(l) = loaded(texts, sel.start.0).and_then(|t| t.line_at(sel.start.1)) {
            sel.start.1 = l.0;
        }
        if let Some(l) = loaded(texts, sel.end.0).and_then(|t| t.line_at(sel.end.1)) {
            sel.end.1 = l.1;
        }
    }
    sel
}

/// The lines of `text` crossing `area` (page points) as targets without labels yet; lines without a letter or digit are skipped.
pub fn line_targets(text: &PageText, page: usize, area: [f32; 4]) -> Vec<Target> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some((first, last)) = text.line_at(i) {
        i = last + 1;
        let glyphs = &text.glyphs[first..=last];
        if !glyphs.iter().any(|g| g.text.chars().any(char::is_alphanumeric)) {
            continue;
        }
        let Some(rect) = glyphs.iter().map(|g| g.rect).reduce(union) else { continue };
        if intersects(rect, area) {
            out.push(Target { label: String::new(), page, rect, kind: TargetKind::Word(first, last) });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfcraft_render::TextGlyph;

    #[test]
    fn the_caret_goes_to_the_far_side_of_a_word_so_it_is_selected() {
        let anchor = (1, 10);
        for (page, first, last) in [(1, 14, 18), (1, 10, 14), (2, 0, 3), (1, 2, 6), (0, 20, 25)] {
            let caret = caret_for_word(anchor, page, first, last);
            let (lo, hi) = if anchor <= caret { (anchor, caret) } else { (caret, anchor) };
            assert!(lo <= (page, first) && (page, last) <= hi);
            assert_eq!(caret > anchor, (page, first) >= anchor);
        }
    }

    /// A page from lines of words: glyphs 10 wide, lines 12 apart, a gap of one glyph between words.
    fn page(lines: &[&str]) -> Option<Arc<PageText>> {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, line) in lines.iter().enumerate() {
            for (c, ch) in line.chars().enumerate() {
                let (x, y) = (c as f32 * 10.0, n as f32 * 12.0);
                glyphs.push(TextGlyph {
                    text: ch.to_string(),
                    rect: [x, y, x + 10.0, y + 10.0],
                    quad: [[x, y], [x + 10.0, y], [x + 10.0, y + 10.0], [x, y + 10.0]],
                    direction: [1.0, 0.0],
                });
                line_of.push(n as u32);
                space_before.push(c > 0 && line.chars().nth(c - 1) == Some(' '));
            }
        }
        Some(Arc::new(PageText { glyphs, line_of, space_before, truncated: false }))
    }

    #[test]
    fn a_motion_skips_empty_pages_but_stops_at_a_page_whose_text_has_not_arrived() {
        let texts = vec![page(&["ab cd"]), page(&[]), page(&["ef gh"])];
        assert_eq!(step(&texts, (0, 3), Motion::WordForward, None).0, (2, 0));
        assert_eq!(step(&texts, (2, 0), Motion::WordBack, None).0, (0, 3));
        let texts = vec![page(&["ab cd"]), None, page(&["ef gh"])];
        assert_eq!(step(&texts, (0, 3), Motion::WordForward, None).0, (0, 3));
        assert_eq!(step(&texts, (2, 0), Motion::WordBack, None).0, (2, 0));
        assert_eq!(step(&texts, (0, 4), Motion::Right, None).0, (0, 4));
    }

    #[test]
    fn a_huge_count_stops_at_the_last_glyph() {
        let texts = vec![page(&["abc def"]), page(&["gh"])];
        assert_eq!(step_n(&texts, (0, 0), Motion::Right, None, u32::MAX).0, (1, 1));
    }

    #[test]
    fn down_then_up_returns_across_a_short_line() {
        let texts = vec![page(&["abcdefgh", "ab", "abcdefgh"])];
        let (mid, goal) = step(&texts, (0, 6), Motion::Down, None);
        let (back, _) = step(&texts, mid, Motion::Up, goal);
        assert_eq!(back, (0, 6));
        let (below, goal) = step(&texts, mid, Motion::Down, goal);
        assert_eq!(below, (0, 16));
        assert!(goal.is_some());
    }

    #[test]
    fn a_motion_with_nowhere_to_go_keeps_the_caret() {
        let texts = vec![page(&["ab"])];
        for m in [Motion::Left, Motion::Up, Motion::WordBack] {
            assert_eq!(step(&texts, (0, 0), m, None).0, (0, 0));
        }
        for m in [Motion::Right, Motion::Down, Motion::WordForward, Motion::WordEnd] {
            assert_eq!(step(&texts, (0, 1), m, None).0, (0, 1));
        }
    }

    #[test]
    fn linewise_covers_the_whole_lines_of_both_ends_in_either_order() {
        let texts = vec![page(&["abc", "def", "ghi"])];
        let a = selection(&texts, (0, 1), (0, 4), true);
        let b = selection(&texts, (0, 4), (0, 1), true);
        assert_eq!(a, b);
        assert!(a.start.1 == 0 && a.end.1 == 5);
    }

    #[test]
    fn word_motions_cross_lines_and_land_on_word_edges() {
        let texts = vec![page(&["ab cd", "ef gh"])];
        let at = |g, m| step(&texts, (0, g), m, None).0.1;
        assert_eq!(at(3, Motion::WordForward), 5, "last word of a line to the first of the next");
        assert_eq!(at(1, Motion::WordBack), 0, "from inside a word to its start");
        assert_eq!(at(3, Motion::WordBack), 0, "from a word start to the previous start");
        assert_eq!(at(1, Motion::WordEnd), 4, "from a word end to the next word end");
        assert_eq!(at(0, Motion::WordEnd), 1);
    }

    #[test]
    fn left_and_right_cross_to_the_neighbouring_loaded_page() {
        let texts = vec![page(&["abc"]), page(&["de"])];
        assert_eq!(step(&texts, (1, 0), Motion::Left, None).0, (0, 2));
        assert_eq!(step(&texts, (0, 2), Motion::Right, None).0, (1, 0));
    }

    #[test]
    fn a_count_of_zero_moves_once_and_a_count_repeats() {
        let texts = vec![page(&["abcdef"])];
        let once = step(&texts, (0, 0), Motion::Right, None);
        assert_eq!(step_n(&texts, (0, 0), Motion::Right, None, 0), once);
        assert!(step_n(&texts, (0, 0), Motion::Right, None, 3).0.1 > once.0.1);
    }

    #[test]
    fn a_selection_is_never_backwards() {
        let texts = vec![page(&["abc", "def"]), page(&["gh"])];
        for linewise in [false, true] {
            for (a, c) in [((0, 4), (0, 1)), ((1, 0), (0, 5)), ((0, 2), (0, 2))] {
                let s = selection(&texts, a, c, linewise);
                assert!(s.start <= s.end, "{a:?} {c:?} {linewise}");
            }
        }
    }

    #[test]
    fn line_targets_skip_lines_outside_the_area() {
        let text = page(&["ab", "cd", "ef"]).unwrap();
        // Lines are at y 0..10, 12..22 and 24..34.
        let t = line_targets(&text, 0, [0.0, 11.0, 100.0, 23.0]);
        assert_eq!(t.len(), 1);
        assert!(matches!(t[0].kind, TargetKind::Word(2, 3)));
        assert!(line_targets(&text, 0, [0.0, 100.0, 50.0, 200.0]).is_empty());
    }

    #[test]
    fn out_of_range_positions_do_not_panic() {
        let texts = vec![page(&["ab"]), None];
        let all = [
            Motion::Left,
            Motion::Right,
            Motion::Down,
            Motion::Up,
            Motion::WordForward,
            Motion::WordBack,
            Motion::WordEnd,
            Motion::LineStart,
            Motion::LineEnd,
        ];
        for m in all {
            for at in [(0, 99), (1, 0), (7, 0)] {
                let _ = step(&texts, at, m, None);
            }
        }
        let _ = selection(&texts, (9, 9), (0, 99), true);
        assert_eq!(step(&texts, (0, 99), Motion::LineStart, None).0, (0, 0));
    }
}
