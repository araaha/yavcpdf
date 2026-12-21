//! What a selection covers and what copying it gives: the glyphs of the page layouts (see `layout`) between its two ends.

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use crate::fraction::{Fraction, inlined};
use crate::layout::{Layout, Layouts, ROW_OVERLAP};
use crate::reflow::{self, Row, gap_and_size, spaced};
use crate::text::PageText;
use crate::visual::{Pos, Texts};

/// A gap between two glyphs of a line this many times the size of the glyphs, or wider, is a tab when copied: it is a gap between
/// cells.
const CELL_GAP: f32 = 1.0;

/// How many line heights wide a line is at most to be a part of a stacked fraction.
const SHORT_LINE: f32 = 15.0;

/// How many line heights apart lines stacked as a fraction's parts are at most.
const STACKED_ROWS: f32 = 2.0;

/// What lies between the two ends of a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// The glyphs between the ends in layout order, both ends included.
    Stream,
    /// The stream widened to the first glyph of the line the earlier end is on and the last of the line the later end is on.
    Lines,
}

/// The glyphs a selection covers on one page: the slots `slots` of the page's layout.
pub struct Run {
    pub page: usize,
    pub layout: Rc<Layout>,
    pub slots: Range<usize>,
}

impl Run {
    /// The glyphs, in layout order.
    pub fn glyphs(&self) -> &[usize] {
        self.layout.order.get(self.slots.clone()).unwrap_or_default()
    }

    /// The rectangles that show it, one for each line it has glyphs on.
    pub fn rects(&self, text: &PageText) -> Vec<[f32; 4]> {
        let mut out: Vec<(Option<usize>, [f32; 4])> = Vec::new();
        for &i in self.glyphs() {
            let Some(g) = text.glyph(i) else { continue };
            let line = self.layout.line_of(i);
            match out.last_mut() {
                Some((on, r)) if *on == line => *r = [r[0].min(g.rect[0]), r[1].min(g.rect[1]), r[2].max(g.rect[2]), r[3].max(g.rect[3])],
                _ => out.push((line, g.rect)),
            }
        }
        out.into_iter().map(|(_, r)| r).collect()
    }
}

/// Where glyph `at` is in the order of the document: its page and its place in the page's layout. `None` when the page's text has not
/// arrived or has no such glyph.
pub fn key(texts: &Texts, layouts: &mut Layouts, (page, i): Pos) -> Option<(usize, usize)> {
    let text = texts.get(page)?.as_ref()?;
    Some((page, layouts.get(page, text).slot_of(i)?))
}

/// What `shape` covers from `a` to `b`, whichever comes first in the document, on each page `wanted` takes from the first to the last:
/// all of a page between the ends, and its part of it at an end. Pages whose text has not arrived have nothing. Nothing at all when
/// an end is not a glyph of a page whose text has arrived.
pub fn covered(texts: &Texts, layouts: &mut Layouts, a: Pos, b: Pos, shape: Shape, wanted: impl Fn(usize) -> bool) -> Vec<Run> {
    let (Some(a), Some(b)) = (key(texts, layouts, a), key(texts, layouts, b)) else { return Vec::new() };
    let (first, last) = if a <= b { (a, b) } else { (b, a) };
    let mut out = Vec::new();
    for page in first.0..=last.0 {
        let Some(text) = texts.get(page).and_then(Option::as_ref).filter(|_| wanted(page)) else { continue };
        let layout = layouts.get(page, text);
        let Some(end) = layout.order.len().checked_sub(1) else { continue };
        let (mut lo, mut hi) = (if page == first.0 { first.1 } else { 0 }, if page == last.0 { last.1 } else { end });
        if shape == Shape::Lines {
            if page == first.0 {
                lo = layout.line_slots(lo).map_or(lo, |l| l.0);
            }
            if page == last.0 {
                hi = layout.line_slots(hi).map_or(hi, |l| l.1);
            }
        }
        out.push(Run { page, layout, slots: lo..hi + 1 });
    }
    out
}

/// A mark of a page, as `mark_under` takes it: its id, its page and its rectangles.
pub type MarkRects<'a> = (u64, usize, &'a [[f32; 4]]);

/// The id of the mark that lies under the glyphs of `runs`, the one with most of them under it (the first on a tie); none when no mark has
/// any. A glyph is under a mark when its centre is inside one of the mark's rectangles and it is not blank: the boxes of neighbouring
/// lines can touch, so a box that merely meets a rectangle is not under it.
pub fn mark_under<'a>(texts: &Texts, runs: &[Run], marks: impl IntoIterator<Item = MarkRects<'a>>) -> Option<u64> {
    let mut best: Option<(u64, usize)> = None;
    for (id, page, rects) in marks {
        let covered: usize = runs
            .iter()
            .filter(|run| run.page == page)
            .filter_map(|run| Some((run, texts.get(page)?.as_ref()?)))
            .map(|(run, text)| {
                let under = |&&i: &&usize| {
                    let Some(g) = text.glyph(i).filter(|g| !g.text.trim().is_empty()) else { return false };
                    let (x, y) = ((g.rect[0] + g.rect[2]) / 2.0, (g.rect[1] + g.rect[3]) / 2.0);
                    rects.iter().any(|r| (r[0]..r[2]).contains(&x) && (r[1]..r[3]).contains(&y))
                };
                run.glyphs().iter().filter(under).count()
            })
            .sum();
        if covered > best.map_or(0, |(_, n)| n) {
            best = Some((id, covered));
        }
    }
    best.map(|(id, _)| id)
}

/// The glyphs of one line of a copy.
struct Group {
    glyphs: Vec<usize>,
    lane: usize,
    /// Whether the line is written up or down the page.
    vertical: bool,
}

/// The lines of the text of some glyphs of a page, as copying takes them.
pub struct Lines<'a> {
    text: Cow<'a, PageText>,
    groups: Vec<Group>,
}

impl<'a> Lines<'a> {
    /// The lines of `glyphs` (in layout order) of the page `text`, which has the layout `layout`. A stacked fraction of `fractions`
    /// with glyphs of both its parts among them is one inline `numerator/denominator`, read on the line of the text beside it.
    pub fn new(layout: &Layout, text: &'a PageText, glyphs: &[usize], fractions: &[Fraction]) -> Self {
        let (text, hosts) = match inlined(text, glyphs, fractions) {
            Some(copy) => (Cow::Owned(copy.text), copy.hosts),
            None => (Cow::Borrowed(text), Vec::new()),
        };
        let mut items: Vec<(usize, usize)> = glyphs.iter().filter_map(|&g| Some((g, layout.line_of(g)?))).collect();
        for (host, beside) in hosts {
            if let Some(line) = beside.and_then(|b| layout.line_of(b)) {
                move_to_line(&mut items, &text, host, line);
            }
        }
        let mut groups: Vec<(usize, Group)> = Vec::new();
        for (g, line) in items {
            match groups.last_mut() {
                Some((on, group)) if *on == line => group.glyphs.push(g),
                _ => {
                    let lane = layout.lane_of_line(line).unwrap_or_default();
                    let direction = layout.lines.get(line).map_or([1.0, 0.0], |l| l.direction);
                    groups.push((line, Group { glyphs: vec![g], lane, vertical: direction[1].abs() > direction[0].abs() }));
                }
            }
        }
        Lines { text, groups: groups.into_iter().map(|(_, g)| g).collect() }
    }

    /// The text, with a line break between lines, a blank line between lanes, and a tab where a line has a gap as wide as one between
    /// cells; and whether it has such a tab.
    pub fn plain(&self) -> (String, bool) {
        let mut out = String::new();
        let mut tabbed = false;
        let mut lane = None;
        for group in &self.groups {
            let (line, tab) = self.line_text(group);
            if line.is_empty() {
                continue;
            }
            tabbed |= tab;
            if let Some(previous) = lane {
                out.push_str(if previous == group.lane { "\n" } else { "\n\n" });
            }
            lane = Some(group.lane);
            out.push_str(&line);
        }
        (out, tabbed)
    }

    /// The text of one line, and whether it has a tab.
    fn line_text(&self, group: &Group) -> (String, bool) {
        let mut s = String::new();
        let mut tab = false;
        let mut previous: Option<crate::text::Glyph> = None;
        for &i in &group.glyphs {
            let Some(g) = self.text.glyph(i).filter(|g| !g.text.is_empty()) else { continue };
            if let Some(p) = previous {
                let (gap, size) = gap_and_size(p, g, group.vertical);
                if size > 0.0 && gap >= CELL_GAP * size {
                    s.truncate(s.trim_end_matches(' ').len());
                    s.push('\t');
                    tab = true;
                } else if spaced(&self.text, i, p, g, group.vertical) && !s.ends_with(char::is_whitespace) {
                    s.push(' ');
                }
            }
            s.push_str(g.text);
            previous = Some(g);
        }
        (s, tab)
    }

    /// Appends the lines to `rows`, to be reflowed.
    fn rows(&self, rows: &mut Vec<Row>) {
        let glyphs = self.groups.iter().enumerate().flat_map(|(n, g)| g.glyphs.iter().map(move |&i| (i, n as u32)));
        reflow::rows_of(&self.text, glyphs, rows);
    }
}

/// Moves the glyph `host` of `items` (glyphs with their lines) into line `line`, among its glyphs by where it stands across the page.
/// With none of that line among them it stays where it is, on its own line.
fn move_to_line(items: &mut Vec<(usize, usize)>, text: &PageText, host: usize, line: usize) {
    let Some(from) = items.iter().position(|&(g, _)| g == host) else { return };
    let centre = |g: usize| text.glyph(g).map_or(0.0, |g| (g.rect[0] + g.rect[2]) / 2.0);
    let (_, own) = items.remove(from);
    let on: Vec<usize> = (0..items.len()).filter(|&k| items[k].1 == line && text.glyph(items[k].0).is_some_and(|g| !g.text.is_empty())).collect();
    let at = match on.iter().rfind(|&&k| centre(items[k].0) <= centre(host)) {
        Some(&k) => k + 1,
        None => on.first().copied().unwrap_or_else(|| from.min(items.len())),
    };
    items.insert(at, (host, if on.is_empty() { own } else { line }));
}

/// The text of `pages` as copying gives it: each page's, one after another with a line break between. Reflowed (see `reflow`) when
/// `reflow`, unless some line has a gap between cells, which reflowing would run together.
pub fn copy(pages: &[Lines], reflow: bool) -> String {
    let plain: Vec<(String, bool)> = pages.iter().map(Lines::plain).collect();
    if !reflow || plain.iter().any(|(_, tabbed)| *tabbed) {
        return plain.into_iter().map(|(text, _)| text).collect::<Vec<_>>().join("\n");
    }
    let mut rows = Vec::new();
    pages.iter().for_each(|page| page.rows(&mut rows));
    reflow::reflow(&rows)
}

/// Whether a page has parts of a stacked fraction: some short lines standing over one another, close, or, where a fraction sits in a
/// line of text and the layout has made one line of all of it, some glyphs of one line stacked so. A page without them has no
/// fractions to look for: lines of prose are long, and their glyphs side by side.
pub fn has_stacked(layout: &Layout, text: &PageText) -> bool {
    let height = |rect: &[f32; 4]| (rect[3] - rect[1]).max(0.1);
    let short = |rect: &[f32; 4]| rect[2] - rect[0] < height(rect) * SHORT_LINE;
    let stacked = |a: &[f32; 4], b: &[f32; 4]| {
        let level = a[3].min(b[3]) - a[1].max(b[1]) >= height(a).min(height(b)) * ROW_OVERLAP;
        !level && a[2].min(b[2]) - a[0].max(b[0]) > 0.0 && (b[1] - a[3]).abs().min((a[1] - b[3]).abs()) < height(a) * STACKED_ROWS
    };
    layout.lines.iter().enumerate().any(|(k, a)| {
        let rects: Vec<[f32; 4]> = a.glyphs.iter().filter_map(|&i| text.glyph(i)).filter(|g| !g.text.trim().is_empty()).map(|g| g.rect).collect();
        (short(&a.rect) && layout.lines.iter().skip(k + 1).any(|b| short(&b.rect) && stacked(&a.rect, &b.rect)))
            || rects.iter().enumerate().any(|(m, r)| rects.iter().skip(m + 1).any(|q| stacked(r, q)))
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::text::TextGlyph;

    /// A page of lines of glyphs 6 by 8, one `(x, y, text)` per line, a glyph every 6 along `x`; a gap of `gap` after each glyph of 6.
    fn page(lines: &[(f32, f32, &str)], gap: f32) -> PageText {
        let mut glyphs = Vec::new();
        for &(x, y, s) in lines {
            for (c, ch) in s.chars().enumerate() {
                let x = x + c as f32 * (6.0 + gap);
                glyphs.push(TextGlyph::new(
                    ch.to_string(),
                    [x, y, x + 6.0, y + 8.0],
                    [[x, y + 8.0], [x + 6.0, y + 8.0], [x + 6.0, y], [x, y]],
                    [1.0, 0.0],
                ));
            }
        }
        let n = glyphs.len();
        PageText::from_parts(glyphs, vec![0; n], vec![false; n])
    }

    /// Two columns of four lines of twenty glyphs: the left's glyphs are 0..80, the right's 80..160.
    fn two_columns() -> PageText {
        let row = "abcdefghijklmnopqrst";
        let lines: Vec<(f32, f32, &str)> = [0.0, 200.0].iter().flat_map(|&x| (0..4).map(move |r| (x, r as f32 * 12.0, row))).collect();
        page(&lines, 0.0)
    }

    fn texts(pages: Vec<PageText>) -> Vec<Option<Arc<PageText>>> {
        pages.into_iter().map(|p| Some(Arc::new(p))).collect()
    }

    fn glyphs_of(runs: &[Run]) -> Vec<(usize, usize)> {
        runs.iter().flat_map(|r| r.glyphs().iter().map(|&g| (r.page, g))).collect()
    }

    fn cover(texts: &Texts, a: Pos, b: Pos, shape: Shape) -> Vec<(usize, usize)> {
        let mut found = glyphs_of(&covered(texts, &mut Layouts::default(), a, b, shape, |_| true));
        found.sort_unstable();
        found
    }

    #[test]
    fn the_same_two_ends_cover_the_same_glyphs_whichever_was_the_anchor() {
        let pages = texts(vec![page(&[(0.0, 0.0, "abcdef"), (0.0, 12.0, "ghijkl")], 0.0), page(&[(0.0, 0.0, "mnopqr")], 0.0)]);
        for shape in [Shape::Stream, Shape::Lines] {
            for (a, b) in [((0, 2), (0, 8)), ((0, 8), (1, 3)), ((0, 4), (0, 4))] {
                assert_eq!(cover(&pages, a, b, shape), cover(&pages, b, a, shape), "{shape:?} {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn a_stream_never_leaves_the_lanes_between_its_ends() {
        let pages = texts(vec![two_columns()]);
        // From the second line of the left column to the second of the right: the rest of the left one and the head of the right.
        let found = cover(&pages, (0, 20), (0, 100), Shape::Stream);
        assert!(found.iter().all(|&(_, g)| (20..=100).contains(&g)), "{found:?}");
        assert_eq!(found.len(), 81, "every glyph between them in reading order, and no other");
    }

    #[test]
    fn lines_in_one_column_take_none_of_the_other_columns_text() {
        let pages = texts(vec![two_columns()]);
        let found = cover(&pages, (0, 25), (0, 45), Shape::Lines);
        assert_eq!(found, (20..60).map(|g| (0, g)).collect::<Vec<_>>(), "whole lines 1 and 2 of the left column");
    }

    #[test]
    fn lines_widen_to_whole_lines_at_both_ends_and_across_pages() {
        let pages = texts(vec![page(&[(0.0, 0.0, "abcd"), (0.0, 12.0, "efgh")], 0.0), page(&[(0.0, 0.0, "ijkl"), (0.0, 12.0, "mnop")], 0.0)]);
        let stream = cover(&pages, (0, 6), (1, 1), Shape::Stream);
        let lines = cover(&pages, (0, 6), (1, 1), Shape::Lines);
        assert!(stream.iter().all(|g| lines.contains(g)) && lines.len() > stream.len());
        assert_eq!(lines, (4..8).map(|g| (0, g)).chain((0..4).map(|g| (1, g))).collect::<Vec<_>>());
    }

    #[test]
    fn pages_whose_text_has_not_arrived_and_ends_out_of_range_cover_nothing_more() {
        let mut pages = texts(vec![page(&[(0.0, 0.0, "ab")], 0.0), page(&[(0.0, 0.0, "cd")], 0.0), page(&[(0.0, 0.0, "ef")], 0.0)]);
        pages[1] = None;
        assert_eq!(cover(&pages, (0, 0), (2, 1), Shape::Stream), vec![(0, 0), (0, 1), (2, 0), (2, 1)]);
        assert!(cover(&pages, (0, 0), (0, 99), Shape::Stream).is_empty(), "no such glyph");
        assert!(cover(&pages, (0, 0), (1, 0), Shape::Lines).is_empty(), "page 1 has no text yet");
        assert!(cover(&pages, (5, 0), (0, 0), Shape::Stream).is_empty(), "no such page");
        let only_last = covered(&pages, &mut Layouts::default(), (0, 0), (2, 1), Shape::Stream, |p| p == 2);
        assert_eq!(glyphs_of(&only_last), vec![(2, 0), (2, 1)]);
    }

    fn copied(text: &PageText, a: usize, b: usize, shape: Shape, reflow: bool) -> String {
        let pages = texts(vec![text.clone()]);
        let runs = covered(&pages, &mut Layouts::default(), (0, a), (0, b), shape, |_| true);
        let lines: Vec<Lines> = runs.iter().map(|r| Lines::new(&r.layout, pages[0].as_deref().unwrap(), r.glyphs(), &[])).collect();
        copy(&lines, reflow)
    }

    #[test]
    fn a_cell_gap_copies_as_a_tab_a_word_gap_as_a_space_and_lines_as_lines() {
        let table = page(&[(0.0, 0.0, "ab"), (0.0, 12.0, "cd")], 0.0);
        let mut wide = table.clone();
        let r = wide.at(1).rect;
        wide.set_rect(1, [r[0] + 20.0, r[1], r[2] + 20.0, r[3]]);
        let wide_text = copied(&wide, 0, 3, Shape::Stream, false);
        assert!(wide_text.contains("a\tb"), "{wide_text:?}");
        let mut words = table.clone();
        let r = words.at(1).rect;
        words.set_rect(1, [r[0] + 3.0, r[1], r[2] + 3.0, r[3]]);
        let words_text = copied(&words, 0, 3, Shape::Stream, false);
        assert!(words_text.contains("a b") && !words_text.contains('\t'), "{words_text:?}");
        assert!(words_text.contains("\ncd"), "a line break between the lines: {words_text:?}");
    }

    #[test]
    fn lanes_are_apart_by_a_blank_line_and_a_tab_keeps_a_copy_from_being_reflowed() {
        let columns = two_columns();
        let text = copied(&columns, 0, 159, Shape::Stream, false);
        assert!(text.contains("\n\n"), "{text:?}");
        let mut tabbed = page(&[(0.0, 0.0, "ab"), (0.0, 12.0, "cd")], 0.0);
        let r = tabbed.at(1).rect;
        tabbed.set_rect(1, [r[0] + 20.0, r[1], r[2] + 20.0, r[3]]);
        assert_eq!(copied(&tabbed, 0, 3, Shape::Stream, true), copied(&tabbed, 0, 3, Shape::Stream, false), "no reflow over a tab");
    }

    /// A table of three rows of three cells of two glyphs, cells 60 apart: the gaps are wide but the cells short.
    fn table() -> PageText {
        let mut glyphs = Vec::new();
        for r in 0..3 {
            for c in 0..3 {
                let cell = page(&[(c as f32 * 60.0, r as f32 * 12.0, "xy")], 0.0);
                glyphs.extend(cell.glyphs().map(|g| TextGlyph::new(g.text, g.rect, g.quad(), g.direction())));
            }
        }
        let n = glyphs.len();
        PageText::from_parts(glyphs, vec![0; n], vec![false; n])
    }

    #[test]
    fn a_table_row_is_one_line_and_copies_with_tabs_whether_or_not_reflow_is_on() {
        let text = table();
        let layout = Layout::of(&text);
        assert_eq!(layout.lines.len(), 3, "a row of short cells with wide gaps is one line");
        for reflow in [false, true] {
            let copy = copied(&text, 0, 17, Shape::Stream, reflow);
            let rows: Vec<&str> = copy.lines().collect();
            assert_eq!(rows.len(), 3, "{copy:?}");
            assert!(rows.iter().all(|r| r.matches('\t').count() == 2), "{copy:?}");
        }
    }

    #[test]
    fn what_copy_returns_is_the_text_of_what_covered_selects() {
        let text = two_columns();
        let pages = texts(vec![text.clone()]);
        for shape in [Shape::Stream, Shape::Lines] {
            for (a, b) in [(5, 130), (25, 45), (90, 90), (150, 3)] {
                let runs = covered(&pages, &mut Layouts::default(), (0, a), (0, b), shape, |_| true);
                let want: String = runs.iter().flat_map(|r| r.glyphs().to_vec()).map(|g| text.at(g).text.to_string()).collect();
                let got: String = copied(&text, a, b, shape, false).chars().filter(|c| !c.is_whitespace()).collect();
                assert_eq!(got, want, "{shape:?} {a}..{b}");
            }
        }
    }

    #[test]
    fn a_page_without_text_covers_and_copies_nothing_and_does_not_panic() {
        let empty = PageText::default();
        let pages = texts(vec![empty.clone()]);
        for shape in [Shape::Stream, Shape::Lines] {
            assert!(cover(&pages, (0, 0), (0, 0), shape).is_empty());
        }
        let layout = Layout::of(&empty);
        assert_eq!(copy(&[Lines::new(&layout, &empty, &[], &[])], true), "");
        let two = page(&[(0.0, 0.0, "ab")], 0.0);
        let lines = Lines::new(&Layout::of(&two), &two, &[0, 99], &[]);
        assert_eq!(copy(&[lines], false), "a", "a glyph that is not on the page is left out");
    }

    #[test]
    fn touching_glyphs_of_no_size_are_not_apart_by_tabs() {
        let mut flat = page(&[(0.0, 0.0, "abc")], 0.0);
        for i in 0..flat.len() {
            let r = flat.at(i).rect;
            flat.set_rect(i, [r[0], r[1], r[2], r[1]]);
        }
        let text = copied(&flat, 0, 2, Shape::Stream, false);
        assert_eq!(text, "abc");
    }

    #[test]
    fn short_lines_close_over_one_another_are_stacked_and_long_lines_are_not() {
        let stacked = page(&[(0.0, 0.0, "ab"), (0.0, 10.0, "cd")], 0.0);
        assert!(has_stacked(&Layout::of(&stacked), &stacked));
        let prose = page(&[(0.0, 0.0, "abcdefghijklmnopqrstuvwxyz"), (0.0, 10.0, "abcdefghijklmnopqrstuvwxyz")], 0.0);
        assert!(!has_stacked(&Layout::of(&prose), &prose));
        assert!(!has_stacked(&Layout::of(&PageText::default()), &PageText::default()));
    }

    #[test]
    fn a_fraction_in_a_long_line_of_prose_is_stacked_and_the_prose_is_not() {
        // Sixty glyphs of prose with a text-size numerator over a denominator in the middle, all one line to the layout.
        let mut text = page(&[(0.0, 0.0, &"abcdefghijklmnopqrst".repeat(3))], 0.0);
        let prose = text.clone();
        for i in 30..32 {
            let g = text.at(i).rect;
            text.set_rect(i, [g[0], g[1] - 5.0, g[2], g[3] - 5.0]);
        }
        for i in 32..34 {
            let g = text.at(i).rect;
            text.set_rect(i, [g[0] - 12.0, g[1] + 5.0, g[2] - 12.0, g[3] + 5.0]);
        }
        let layout = Layout::of(&text);
        assert_eq!(layout.lines.len(), 1, "the fraction is a part of the line");
        assert!(has_stacked(&layout, &text));
        assert!(!has_stacked(&Layout::of(&prose), &prose));
    }

    #[test]
    fn the_mark_under_a_selection_is_the_one_over_most_of_its_glyphs_and_a_mark_on_the_next_line_is_not_under_it() {
        // Lines 0..8 and 8..16 touch; glyphs are 6 wide.
        let pages = texts(vec![page(&[(0.0, 0.0, "abcdef"), (0.0, 8.0, "ghijkl")], 0.0)]);
        let runs = covered(&pages, &mut Layouts::default(), (0, 0), (0, 5), Shape::Stream, |_| true);
        let next_line = [[0.0, 8.0, 36.0, 16.0]];
        assert_eq!(mark_under(&pages, &runs, [(1, 0, &next_line[..])]), None, "touching rectangles are not under it");
        let (small, large) = ([[0.0, 0.0, 12.0, 8.0]], [[0.0, 0.0, 30.0, 8.0]]);
        assert_eq!(mark_under(&pages, &runs, [(1, 0, &small[..]), (2, 0, &large[..]), (3, 0, &next_line[..])]), Some(2));
        assert_eq!(mark_under(&pages, &runs, [(1, 1, &large[..])]), None, "a mark on another page");
        let partly = [[24.0, 0.0, 80.0, 8.0]];
        assert_eq!(mark_under(&pages, &runs, [(4, 0, &partly[..])]), Some(4), "a partial overlap counts");
    }
}
