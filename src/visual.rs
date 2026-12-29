//! Visual mode: moving a caret over the page text in the order of its layout (see `layout`), without a window.

use std::rc::Rc;
use std::sync::Arc;

use crate::hint::{Target, TargetKind, intersects, union};
use crate::layout::{Layout, Layouts};
use crate::text::PageText;
use crate::textobj::{self, Units};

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
    WordEndBack,
    LineStart,
    LineEnd,
    ParagraphEnd,
    ParagraphStart,
    SentenceEnd,
    SentenceStart,
}

/// The most steps one counted motion takes.
const MAX_COUNT: u32 = 10_000;

pub type Texts = [Option<Arc<PageText>>];

/// The text of `page` when it has arrived and has glyphs.
fn loaded(texts: &Texts, page: usize) -> Option<&Arc<PageText>> {
    texts.get(page)?.as_ref().filter(|t| !t.is_empty())
}

/// The text and the layout of `page`, when its text has arrived and has glyphs.
pub fn laid_out<'a>(texts: &'a Texts, layouts: &mut Layouts, page: usize) -> Option<(&'a PageText, Rc<Layout>)> {
    let text = loaded(texts, page)?;
    Some((text, layouts.get(page, text)))
}

/// The pages after (or before) `page` that have glyphs, nearest first, up to the first page whose text has not arrived.
pub fn pages_from(texts: &Texts, page: usize, forward: bool) -> Vec<usize> {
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
    while i < text.len() {
        if text.at(i).text.trim().is_empty() {
            i += 1;
            continue;
        }
        let Some((first, last)) = text.word_at(i) else { break };
        i = last.max(i) + 1;
        if text.range(first..=last).any(|g| g.text.chars().any(char::is_alphanumeric)) {
            out.push((first, last));
        }
    }
    out
}

/// The words of a page as the first and last slot of their glyphs in the layout, in layout order.
fn word_slots(text: &PageText, layout: &Layout) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = words(text)
        .into_iter()
        .filter_map(|(first, last)| {
            let (a, b) = (layout.slot_of(first)?, layout.slot_of(last)?);
            Some((a.min(b), a.max(b)))
        })
        .collect();
    out.sort_unstable();
    out
}

fn x_centre(text: &PageText, i: usize) -> f32 {
    text.glyph(i).map_or(0.0, |g| (g.rect[0] + g.rect[2]) / 2.0)
}

/// The glyph of line `line` whose centre is nearest to `x`, a blank only when the line has nothing else.
fn on_line(text: &PageText, layout: &Layout, line: usize, x: f32) -> Option<usize> {
    let glyphs = &layout.lines.get(line)?.glyphs;
    let inked = |&&i: &&usize| text.glyph(i).is_some_and(|g| !g.text.trim().is_empty());
    let by_distance = |&a: &usize, &b: &usize| (x_centre(text, a) - x).abs().total_cmp(&(x_centre(text, b) - x).abs());
    glyphs.iter().filter(inked).copied().min_by(by_distance).or_else(|| glyphs.iter().copied().min_by(by_distance))
}

/// The first (last) glyph of the next (previous) page that has text.
fn page_edge(texts: &Texts, layouts: &mut Layouts, page: usize, forward: bool) -> Option<Pos> {
    let p = *pages_from(texts, page, forward).first()?;
    let (_, layout) = laid_out(texts, layouts, p)?;
    let glyph = if forward { layout.order.first() } else { layout.order.last() };
    glyph.map(|&g| (p, g))
}

/// One glyph on in layout order, or back: across a lane's end to the next lane, and across a page's end to the next page.
fn horizontal(texts: &Texts, layouts: &mut Layouts, (page, i): Pos, forward: bool) -> Pos {
    let Some((_, layout)) = laid_out(texts, layouts, page) else { return (page, i) };
    let next = layout.slot_of(i).and_then(|s| if forward { s.checked_add(1) } else { s.checked_sub(1) });
    match next.and_then(|s| layout.order.get(s)) {
        Some(&g) => (page, g),
        None => page_edge(texts, layouts, page, forward).unwrap_or((page, i)),
    }
}

/// The line `j` (`k`) goes to from `line` of `layout`: the next (previous) of its lane, else the first (last) of the next (previous)
/// lane. `None` at the end (start) of the page.
fn adjacent_line(layout: &Layout, line: usize, down: bool) -> Option<usize> {
    let lane = layout.lane_of_line(line)?;
    let lines = &layout.lanes.get(lane)?.lines;
    let place = lines.iter().position(|&k| k == line)?;
    let beside = if down { place.checked_add(1) } else { place.checked_sub(1) }.and_then(|p| lines.get(p));
    if let Some(&k) = beside {
        return Some(k);
    }
    let other = if down { lane.checked_add(1) } else { lane.checked_sub(1) }.and_then(|l| layout.lanes.get(l))?;
    if down { other.lines.first() } else { other.lines.last() }.copied()
}

/// `j` and `k`: to the glyph nearest the column `x` on the line below (above) in the same lane; at the foot (head) of a lane, to the
/// head (foot) of the next (previous) lane, and then of the next (previous) page.
fn vertical(texts: &Texts, layouts: &mut Layouts, (page, i): Pos, down: bool, x: f32) -> Pos {
    let Some((text, layout)) = laid_out(texts, layouts, page) else { return (page, i) };
    let Some(line) = layout.line_of(i) else { return (page, i) };
    if let Some(g) = adjacent_line(&layout, line, down).and_then(|k| on_line(text, &layout, k, x)) {
        return (page, g);
    }
    let Some(&p) = pages_from(texts, page, down).first() else { return (page, i) };
    let Some((other, layout)) = laid_out(texts, layouts, p) else { return (page, i) };
    let lane = if down { layout.lanes.first() } else { layout.lanes.last() };
    let edge = lane.and_then(|l| if down { l.lines.first() } else { l.lines.last() });
    edge.and_then(|&k| on_line(other, &layout, k, x)).map_or((page, i), |g| (p, g))
}

/// `w`, `b`, `e`, `ge`, `}`, `{`, `)` and `(`: to the next start or end of a unit (a word, a paragraph, a sentence) of the units `units`
/// gives, `at_end` for their ends, or back to the previous one, in layout order. It goes `n` edges on, or as far as there are any,
/// and asks for the units of each page once.
fn unit_motion(texts: &Texts, layouts: &mut Layouts, (page, i): Pos, units: Units, forward: bool, at_end: bool, n: usize) -> Pos {
    let Some((_, layout)) = laid_out(texts, layouts, page) else { return (page, i) };
    let mut from = Some(layout.slot_of(i).unwrap_or(0));
    let (mut to, mut left) = ((page, i), n);
    let further = std::iter::once_with(|| pages_from(texts, page, forward)).flatten();
    for p in std::iter::once(page).chain(further) {
        let Some((text, layout)) = laid_out(texts, layouts, p) else { continue };
        let mut edges: Vec<usize> = units(text, &layout).into_iter().map(|u| if at_end { u.1 } else { u.0 }).collect();
        edges.retain(|&s| from.is_none_or(|from| if forward { s > from } else { s < from }));
        edges.sort_unstable();
        edges.dedup();
        if !forward {
            edges.reverse();
        }
        for &g in edges.into_iter().filter_map(|s| layout.order.get(s)).take(left) {
            (to, left) = ((p, g), left - 1);
        }
        if left == 0 {
            break;
        }
        from = None;
    }
    to
}

/// The first (last) glyph of the line the caret is on.
fn line_edge(texts: &Texts, layouts: &mut Layouts, (page, i): Pos, last: bool) -> Pos {
    let Some((_, layout)) = laid_out(texts, layouts, page) else { return (page, i) };
    let glyphs = layout.line_of(i).and_then(|k| layout.lines.get(k)).map(|l| &l.glyphs);
    (page, glyphs.and_then(|g| if last { g.last() } else { g.first() }).copied().unwrap_or(i))
}

/// Moves the caret one step. Returns the new position and the column (`goal_x`) up and down aim for: they keep it, taking it from the
/// caret when it is `None`, and every other motion forgets it. Motions cross pages that have text; with nowhere to go the caret stays.
/// The paragraph and sentence motions go `n` edges at once.
fn step(texts: &Texts, layouts: &mut Layouts, at: Pos, motion: Motion, goal_x: Option<f32>, n: usize) -> (Pos, Option<f32>) {
    let Some(text) = loaded(texts, at.0) else { return (at, None) };
    let at = (at.0, at.1.min(text.len() - 1));
    let to = match motion {
        Motion::Left => horizontal(texts, layouts, at, false),
        Motion::Right => horizontal(texts, layouts, at, true),
        Motion::Down | Motion::Up => {
            let x = goal_x.unwrap_or_else(|| x_centre(text, at.1));
            return (vertical(texts, layouts, at, motion == Motion::Down, x), Some(x));
        }
        Motion::WordForward => unit_motion(texts, layouts, at, word_slots, true, false, 1),
        Motion::WordBack => unit_motion(texts, layouts, at, word_slots, false, false, 1),
        Motion::WordEnd => unit_motion(texts, layouts, at, word_slots, true, true, 1),
        Motion::WordEndBack => unit_motion(texts, layouts, at, word_slots, false, true, 1),
        Motion::ParagraphEnd => unit_motion(texts, layouts, at, textobj::paragraphs, true, true, n),
        Motion::ParagraphStart => unit_motion(texts, layouts, at, textobj::paragraphs, false, false, n),
        Motion::SentenceEnd => unit_motion(texts, layouts, at, textobj::sentences, true, true, n),
        Motion::SentenceStart => unit_motion(texts, layouts, at, textobj::sentences, false, false, n),
        Motion::LineStart => line_edge(texts, layouts, at, false),
        Motion::LineEnd => line_edge(texts, layouts, at, true),
    };
    (to, None)
}

/// The first and last glyph of the word `first..=last` of `page` in layout order, each with its slot.
fn word_extent(texts: &Texts, layouts: &mut Layouts, page: usize, first: usize, last: usize) -> Option<((usize, usize), (usize, usize))> {
    let (_, layout) = laid_out(texts, layouts, page)?;
    let slots = (first..=last).filter_map(|g| Some((layout.slot_of(g)?, g)));
    slots.clone().min().zip(slots.max())
}

/// Where the caret goes to take in the word `first..=last` of `page`: its far end if the word is after `anchor` in the layout order,
/// else its near end.
pub fn caret_for_word(texts: &Texts, layouts: &mut Layouts, anchor: Pos, page: usize, first: usize, last: usize) -> Pos {
    let Some(((near, early), (_, late))) = word_extent(texts, layouts, page, first, last) else { return (page, last) };
    match crate::select::key(texts, layouts, anchor) {
        Some(anchor) if anchor > (page, near) => (page, early),
        _ => (page, late),
    }
}

/// The ends of the selection of two words, each given as its page and first and last glyph: the first glyph of the one that comes
/// first in layout order and the last of the other, so that both are whole.
pub fn word_ends(texts: &Texts, layouts: &mut Layouts, a: (usize, usize, usize), b: (usize, usize, usize)) -> (Pos, Pos) {
    let extent = |(page, first, last): (usize, usize, usize), layouts: &mut Layouts| {
        word_extent(texts, layouts, page, first, last)
            .map(|((near, early), (far, late))| (((page, near), (page, early)), ((page, far), (page, late))))
    };
    match (extent(a, layouts), extent(b, layouts)) {
        (Some(x), Some(y)) if y.0.0 < x.0.0 => (y.0.1, x.1.1),
        (Some(x), Some(y)) => (x.0.1, y.1.1),
        _ if (b.0, b.1) < (a.0, a.1) => ((b.0, b.1), (a.0, a.2)),
        _ => ((a.0, a.1), (b.0, b.2)),
    }
}

/// `step` applied `count` times (0 counts as 1, at most `MAX_COUNT`), stopping when a step leaves the caret where it was.
pub fn step_n(texts: &Texts, layouts: &mut Layouts, at: Pos, motion: Motion, goal_x: Option<f32>, count: u32) -> (Pos, Option<f32>) {
    let count = count.clamp(1, MAX_COUNT) as usize;
    // Paragraphs and sentences take their count in one step, so that no page is analysed twice.
    let counted = matches!(motion, Motion::ParagraphEnd | Motion::ParagraphStart | Motion::SentenceEnd | Motion::SentenceStart);
    let (steps, edges) = if counted { (1, count) } else { (count, 1) };
    let mut now = (at, goal_x);
    for _ in 0..steps {
        let next = step(texts, layouts, now.0, motion, now.1, edges);
        let stuck = next.0 == now.0;
        now = next;
        if stuck {
            break;
        }
    }
    now
}

/// The lines of `text` crossing `area` (page points) as targets without labels yet; lines without a letter or digit are skipped.
pub fn line_targets(text: &PageText, page: usize, area: [f32; 4]) -> Vec<Target> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some((first, last)) = text.line_at(i) {
        i = last + 1;
        if !text.range(first..=last).any(|g| g.text.chars().any(char::is_alphanumeric)) {
            continue;
        }
        let Some(rect) = text.range(first..=last).map(|g| g.rect).reduce(union) else { continue };
        if intersects(rect, area) {
            out.push(Target { label: String::new(), page, rect, kind: TargetKind::Word(first, last) });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextGlyph;

    fn step(texts: &Texts, at: Pos, motion: Motion, goal_x: Option<f32>) -> (Pos, Option<f32>) {
        step_n(texts, &mut Layouts::default(), at, motion, goal_x, 1)
    }

    /// A page from lines of words: glyphs 10 wide, lines 12 apart, a gap of one glyph between words.
    fn page(lines: &[&str]) -> Option<Arc<PageText>> {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, line) in lines.iter().enumerate() {
            for (c, ch) in line.chars().enumerate() {
                let (x, y) = (c as f32 * 10.0, n as f32 * 12.0);
                glyphs.push(TextGlyph::new(
                    ch.to_string(),
                    [x, y, x + 10.0, y + 10.0],
                    [[x, y], [x + 10.0, y], [x + 10.0, y + 10.0], [x, y + 10.0]],
                    [1.0, 0.0],
                ));
                line_of.push(n as u32);
                space_before.push(c > 0 && line.chars().nth(c - 1) == Some(' '));
            }
        }
        Some(Arc::new(PageText::from_parts(glyphs, line_of, space_before)))
    }

    /// A page from pieces of text at (x, y), glyphs 6 wide and 8 high.
    fn placed(pieces: &[(&str, f32, f32)]) -> Option<Arc<PageText>> {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, (s, x, y)) in pieces.iter().enumerate() {
            for (c, ch) in s.chars().enumerate() {
                let x = x + c as f32 * 6.0;
                glyphs.push(TextGlyph::new(
                    ch.to_string(),
                    [x, *y, x + 6.0, y + 8.0],
                    [[x, *y], [x + 6.0, *y], [x + 6.0, y + 8.0], [x, y + 8.0]],
                    [1.0, 0.0],
                ));
                line_of.push(n as u32);
                space_before.push(c > 0 && s.chars().nth(c - 1) == Some(' '));
            }
        }
        Some(Arc::new(PageText::from_parts(glyphs, line_of, space_before)))
    }

    /// Two columns of eight lines of running text, a heading across both just over them, and a footer across both just under them.
    fn two_columns_over_a_footer() -> Option<Arc<PageText>> {
        let words = "the walk reads this column to its foot";
        let mut pieces: Vec<(&str, f32, f32)> =
            vec![("a heading that runs across the whole width of the page above both of the columns", 40.0, 26.0)];
        for x in [40.0, 300.0] {
            pieces.extend((0..8).map(|n| (words, x, 40.0 + n as f32 * 12.0)));
        }
        pieces.push(("a footer that runs across the whole width of the page below both of the columns", 40.0, 40.0 + 7.0 * 12.0 + 14.0));
        placed(&pieces)
    }

    /// The first glyph at `x` below `limit` (left of it when `left`) on the line at `y`.
    fn glyph_at(text: &PageText, left: bool, y: f32) -> usize {
        (0..text.len()).find(|&g| (text.at(g).rect[0] < 280.0) == left && text.at(g).rect[1] == y).unwrap()
    }

    #[test]
    fn the_caret_goes_to_the_far_side_of_a_word_so_it_is_selected() {
        let texts = vec![page(&["abcdefghijklmno"]), page(&["abcdef"])];
        let anchor = (0, 5);
        for (page, first, last) in [(0, 7, 9), (1, 0, 3), (0, 1, 3)] {
            let caret = caret_for_word(&texts, &mut Layouts::default(), anchor, page, first, last);
            let (lo, hi) = if anchor <= caret { (anchor, caret) } else { (caret, anchor) };
            assert!(lo <= (page, first) && (page, last) <= hi, "{page} {first}..{last}: {caret:?}");
            assert_eq!(caret > anchor, (page, first) > anchor, "{page} {first}..{last}");
        }
    }

    #[test]
    fn j_at_the_foot_of_a_column_goes_to_the_head_of_the_next_and_k_comes_back() {
        let texts = [two_columns_over_a_footer()];
        let text = texts[0].as_deref().unwrap();
        let foot = glyph_at(text, true, 40.0 + 7.0 * 12.0);
        let (to, x) = step(&texts, (0, foot), Motion::Down, None);
        let top = text.at(to.1).rect;
        assert!(top[0] > 280.0 && top[1] < text.at(foot).rect[1], "j went to the head of the right column, not past it: {top:?}");
        let (back, _) = step(&texts, to, Motion::Up, x);
        assert_eq!(text.at(back.1).rect[1], text.at(foot).rect[1], "k went back to the foot of the left column");
    }

    #[test]
    fn j_stays_in_its_column_where_the_other_column_has_a_line_level_with_it() {
        let texts = [two_columns_over_a_footer()];
        let text = texts[0].as_deref().unwrap();
        let line = glyph_at(text, true, 40.0 + 2.0 * 12.0);
        // Aiming at the right column's x from the left one does not leave the column.
        let (to, _) = step(&texts, (0, line), Motion::Down, Some(320.0));
        assert!(text.at(to.1).rect[0] < 280.0, "{:?}", text.at(to.1).rect);
        assert!(text.at(to.1).rect[1] > text.at(line).rect[1]);
    }

    #[test]
    fn j_from_the_foot_of_a_page_goes_to_the_head_of_the_next_and_k_comes_back() {
        let texts = vec![page(&["abc", "def"]), page(&["ghi", "jkl"])];
        let (to, x) = step(&texts, (0, 4), Motion::Down, None);
        assert_eq!(to, (1, 1), "the glyph of the first line of the next page under the caret's column");
        assert_eq!(step(&texts, to, Motion::Up, x).0, (0, 4));
    }

    #[test]
    fn left_and_right_cross_from_one_column_to_the_next() {
        let texts = [two_columns_over_a_footer()];
        let text = texts[0].as_deref().unwrap();
        let last_left = (0..text.len()).rfind(|&g| text.at(g).rect[0] < 280.0 && text.at(g).rect[1] == 40.0 + 7.0 * 12.0).unwrap();
        let (to, _) = step(&texts, (0, last_left), Motion::Right, None);
        assert!(text.at(to.1).rect[0] > 280.0 && text.at(to.1).rect[1] == 40.0, "the head of the right column");
        assert_eq!(step(&texts, to, Motion::Left, None).0, (0, last_left));
    }

    #[test]
    fn line_start_and_end_are_the_ends_of_the_line_in_layout_order() {
        let texts = vec![page(&["abc def", "ghi"])];
        assert_eq!(step(&texts, (0, 5), Motion::LineStart, None).0, (0, 0));
        assert_eq!(step(&texts, (0, 1), Motion::LineEnd, None).0, (0, 6));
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
    fn paragraph_and_sentence_motions_go_to_the_near_edge_then_on_across_pages() {
        let texts = vec![page(&["Ab cd. Ef gh."]), page(&["Ij kl."]), None, page(&["Mn."])];
        for (forward, back) in [(Motion::SentenceEnd, Motion::SentenceStart), (Motion::ParagraphEnd, Motion::ParagraphStart)] {
            let go = |at, m, n| step_n(&texts, &mut Layouts::default(), at, m, None, n).0;
            let first = go((0, 1), forward, 1);
            assert!(first > (0, 1) && first.0 == 0, "{forward:?}: {first:?}");
            assert_eq!(go((0, 1), back, 1), (0, 0), "{back:?} from inside goes to the start");
            let next = go(first, forward, 1);
            assert!(next > first, "{forward:?} from an end goes to the next one");
            assert_eq!(go((0, 1), forward, 2), next, "a count repeats");
            let last = go((0, 1), forward, u32::MAX);
            assert_eq!(last, (1, 5), "{forward:?} stops before the page that has not arrived");
            assert_eq!(go((3, 0), back, 1), (3, 0), "{back:?} stops there too");
            assert_eq!(go((1, 0), back, 1).0, 0, "{back:?} crosses to the page before");
        }
    }

    #[test]
    fn a_huge_count_stops_at_the_last_glyph() {
        let texts = vec![page(&["abc def"]), page(&["gh"])];
        assert_eq!(step_n(&texts, &mut Layouts::default(), (0, 0), Motion::Right, None, u32::MAX).0, (1, 1));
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
    fn k_after_j_returns_to_the_same_glyph_wherever_j_went_including_into_another_column() {
        let texts = [two_columns_over_a_footer()];
        let n = texts[0].as_deref().unwrap().len();
        let mut moved = 0;
        for g in 0..n {
            // A blank is never a stop of j or k, so it cannot be come back to.
            if texts[0].as_deref().unwrap().at(g).text.trim().is_empty() {
                continue;
            }
            let (down, goal) = step(&texts, (0, g), Motion::Down, None);
            if down == (0, g) {
                continue;
            }
            moved += 1;
            // Going up from the line below comes back to the line it left; sideways it is the glyph nearest the column it left.
            let (back, _) = step(&texts, down, Motion::Up, goal);
            let text = texts[0].as_deref().unwrap();
            assert_eq!(text.at(back.1).rect[1], text.at(g).rect[1], "glyph {g} came back on another line");
            assert_eq!(back, (0, g), "glyph {g} came back to another glyph");
        }
        assert!(moved > n / 2);
    }

    #[test]
    fn a_motion_on_a_page_without_text_keeps_the_caret_and_a_huge_count_ends() {
        let texts = vec![page(&[])];
        for m in [Motion::Left, Motion::Right, Motion::Down, Motion::Up, Motion::WordForward, Motion::WordBack, Motion::WordEnd] {
            assert_eq!(step_n(&texts, &mut Layouts::default(), (0, 0), m, None, u32::MAX).0, (0, 0), "{m:?}");
        }
        let texts = vec![page(&["abc", "def", "ghi"])];
        let down = step_n(&texts, &mut Layouts::default(), (0, 0), Motion::Down, None, u32::MAX).0;
        assert_eq!(down, (0, 6), "the last line, in the column it left");
        assert_eq!(step_n(&texts, &mut Layouts::default(), down, Motion::Up, None, u32::MAX).0, (0, 0));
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
    fn word_motions_cross_lines_and_land_on_word_edges() {
        let texts = vec![page(&["ab cd", "ef gh"])];
        let at = |g, m| step(&texts, (0, g), m, None).0.1;
        assert_eq!(at(3, Motion::WordForward), 5, "last word of a line to the first of the next");
        assert_eq!(at(1, Motion::WordBack), 0, "from inside a word to its start");
        assert_eq!(at(3, Motion::WordBack), 0, "from a word start to the previous start");
        assert_eq!(at(1, Motion::WordEnd), 4, "from a word end to the next word end");
        assert_eq!(at(0, Motion::WordEnd), 1);
        assert_eq!(at(6, Motion::WordEndBack), 4, "from inside a word to the end of the one before, across lines");
        assert_eq!(at(4, Motion::WordEndBack), 1, "from a word end to the previous word end");
        assert_eq!(at(1, Motion::WordEndBack), 1, "no word before the first");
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
        assert_eq!(step_n(&texts, &mut Layouts::default(), (0, 0), Motion::Right, None, 0), once);
        assert!(step_n(&texts, &mut Layouts::default(), (0, 0), Motion::Right, None, 3).0.1 > once.0.1);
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
        assert_eq!(step(&texts, (0, 99), Motion::LineStart, None).0, (0, 0));
        let mut layouts = Layouts::default();
        let _ = caret_for_word(&texts, &mut layouts, (9, 9), 0, 5, 99);
        let _ = word_ends(&texts, &mut layouts, (9, 1, 2), (1, 0, 3));
    }

    #[test]
    fn two_words_are_taken_whole_whichever_comes_first() {
        let texts = vec![page(&["ab cd ef"])];
        let mut layouts = Layouts::default();
        assert_eq!(word_ends(&texts, &mut layouts, (0, 0, 1), (0, 6, 7)), ((0, 0), (0, 7)));
        assert_eq!(word_ends(&texts, &mut layouts, (0, 6, 7), (0, 0, 1)), ((0, 0), (0, 7)));
    }
}
