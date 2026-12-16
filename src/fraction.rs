//! Stacked fractions: a numerator above a horizontal rule and a denominator below it, found from the rules the page draws, copied
//! as one inline `numerator/denominator`.

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use crate::text::PageText;
use pdfcraft_cos::Document;
use pdfcraft_measure::snap;
use pdfcraft_render::PageInfo;

use crate::select::{Page, Part};

/// A rule is at most this many points off level, and at least this many long, to be a fraction bar.
const LEVEL: f64 = 0.2;
const MIN_LENGTH: f32 = 3.0;
/// A part sits within this many heights of its line of the bar: a subscript is a small glyph, a long way down the line.
const NEAR_BAR: f32 = 1.2;
/// What joins terms or factors, so that an operand with one outside parentheses is wrapped in them.
const OPERATORS: &str = "+-\u{2212}\u{00B1}\u{2213}\u{00D7}\u{00B7}\u{00F7}/*=";
/// A bar is as wide as its parts, give or take this fraction of a glyph height; and a part has no gap in it wider than one.
const SLACK: f32 = 0.5;
/// The bar is within this many glyph heights of the foot of the numerator and of the head of the denominator.
const CLOSE: f32 = 0.6;
/// Text within this many glyph heights of a part's ends, on its rows, goes on from it, past a space.
const NEIGHBOUR: f32 = 1.0;
/// The numerator may reach this many glyph heights down past the head of the denominator: scripts and descenders do.
const OVERLAP: f32 = 0.3;
/// Text whose centre is within this many glyph heights of the bar is on its line, beside the fraction.
const AXIS: f32 = 0.5;
/// A part is at most this many words.
const MAX_WORDS: usize = 4;

/// A horizontal rule on a page, in view space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
}

/// A fraction on a page: the glyphs above its bar and the glyphs below it, in reading order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fraction {
    pub numerator: Vec<usize>,
    pub denominator: Vec<usize>,
}

impl Fraction {
    fn glyphs(&self) -> impl Iterator<Item = usize> + '_ {
        self.numerator.iter().chain(&self.denominator).copied()
    }
}

/// The level rules among `segments` (in view space).
pub fn bars(segments: impl IntoIterator<Item = [[f32; 2]; 2]>) -> Vec<Bar> {
    let mut bars: Vec<Bar> = segments
        .into_iter()
        .filter(|[a, b]| f64::from((a[1] - b[1]).abs()) <= LEVEL && (a[0] - b[0]).abs() >= MIN_LENGTH)
        .map(|[a, b]| Bar { x0: a[0].min(b[0]), x1: a[0].max(b[0]), y: (a[1] + b[1]) / 2.0 })
        .collect();
    bars.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x0.total_cmp(&b.x0)));
    bars
}

/// The document `bytes` opened to read its bars. None when it can't be read.
pub fn open(bytes: &Arc<Vec<u8>>, password: Option<&str>) -> Option<Document> {
    Document::open_with_password(bytes.clone(), password).ok()
}

/// The bars of page `page` of `doc`, whose geometry is `info`, in view space. Empty when its page can't be read.
pub fn bars_of_page(doc: &Document, info: &PageInfo, page: usize) -> Vec<Bar> {
    let Ok(geometry) = snap::geometry(doc, page) else { return Vec::new() };
    let view = |p: [f64; 2]| {
        let v = info.user_to_view_f64(p[0], p[1]);
        [v[0] as f32, v[1] as f32]
    };
    bars(geometry.segments().map(|[a, b]| [view(a), view(b)]))
}

/// The fractions of the pages copied from, kept while the text of a page is what they were found in: finding them reads the page's
/// drawing, which a copy of a selection should not do again for every frame or key.
#[derive(Default)]
pub struct Cache {
    slots: Vec<(usize, Weak<PageText>, Rc<Vec<Fraction>>)>,
}

/// The pages kept at once.
const KEPT_PAGES: usize = 8;

impl Cache {
    /// The fractions of page `number`, whose text is `text`: `find` is called when they are not kept.
    pub fn get(&mut self, number: usize, text: &Arc<PageText>, find: impl FnOnce() -> Vec<Fraction>) -> Rc<Vec<Fraction>> {
        let weak = Arc::downgrade(text);
        if let Some((_, _, found)) = self.slots.iter().find(|(n, w, _)| *n == number && Weak::ptr_eq(w, &weak)) {
            return found.clone();
        }
        let found = Rc::new(find());
        self.slots.retain(|(n, _, _)| *n != number);
        if self.slots.len() >= KEPT_PAGES {
            self.slots.remove(0);
        }
        self.slots.push((number, weak, found.clone()));
        found
    }
}

/// The fractions of `text` that `bars` make: glyphs over a bar and glyphs under it, together as wide as the bar, each in one piece.
/// A table's rules are as wide as the table and have cells side by side over and under them, a footnote rule or an underline has
/// lines of prose beside its ends: they are not fractions.
pub fn fractions(text: &PageText, bars: &[Bar]) -> Vec<Fraction> {
    let mut found: Vec<Fraction> = Vec::new();
    if bars.is_empty() {
        return found;
    }
    let layout = crate::layout::Layout::of(text);
    for bar in bars {
        let height_of = |i: usize| {
            layout
                .line_of(i)
                .map_or(text.glyphs[i].rect[3] - text.glyphs[i].rect[1], |k| (layout.lines[k].rect[3] - layout.lines[k].rect[1]).max(0.1))
        };
        let candidate = |g: &crate::text::TextGlyph| {
            let across = (g.rect[0] + g.rect[2]) / 2.0;
            !g.text.trim().is_empty() && g.direction()[0] > 0.9 && across >= bar.x0 && across <= bar.x1
        };
        let centre_of = |g: &crate::text::TextGlyph| (g.rect[1] + g.rect[3]) / 2.0;
        // A script is a small glyph a long way down its line: what is near the bar is measured by the tallest line of what is near it.
        let tallest = text
            .glyphs
            .iter()
            .enumerate()
            .filter(|&(i, g)| candidate(g) && (centre_of(g) - bar.y).abs() <= height_of(i) * NEAR_BAR)
            .map(|(i, _)| height_of(i))
            .fold(0.0f32, f32::max);
        let (mut above, mut below) = (Vec::new(), Vec::new());
        for (i, g) in text.glyphs.iter().enumerate() {
            if candidate(g) && (centre_of(g) - bar.y).abs() <= tallest * NEAR_BAR {
                if centre_of(g) < bar.y { above.push(i) } else { below.push(i) }
            }
        }
        if above.is_empty() || below.is_empty() || !fits(text, bar, &above, &below) {
            continue;
        }
        let fraction = Fraction { numerator: above, denominator: below };
        // Glyphs belong to one fraction: a second one over some of the same would overwrite the first's text.
        if !found.iter().any(|f| f.glyphs().any(|g| fraction.glyphs().any(|h| h == g))) {
            found.push(fraction);
        }
    }
    found
}

/// The extent of `glyphs` across the page, their tallest height, and the extent down it.
fn extent(text: &PageText, glyphs: &[usize]) -> ([f32; 2], f32, [f32; 2]) {
    let mut across = [f32::INFINITY, f32::NEG_INFINITY];
    let mut down = [f32::INFINITY, f32::NEG_INFINITY];
    let mut tallest = 0.0f32;
    for &i in glyphs {
        let r = text.glyphs[i].rect;
        across = [across[0].min(r[0]), across[1].max(r[2])];
        down = [down[0].min(r[1]), down[1].max(r[3])];
        tallest = tallest.max(r[3] - r[1]);
    }
    (across, tallest, down)
}

/// Whether a part has no gap in it wider than `gap`: it is one piece.
fn whole(text: &PageText, glyphs: &[usize], gap: f32) -> bool {
    let mut spans: Vec<(f32, f32)> = glyphs.iter().map(|&i| (text.glyphs[i].rect[0], text.glyphs[i].rect[2])).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut covered = f32::NEG_INFINITY;
    spans.iter().all(|&(x0, x1)| {
        let joined = !covered.is_finite() || x0 - covered <= gap;
        covered = covered.max(x1);
        joined
    })
}

/// The words of a part: prose is not a fraction's part. A space beside an operator is not between two words.
fn words(text: &PageText, glyphs: &[usize]) -> usize {
    let operator = |i: usize| text.glyphs[i].text.chars().next().is_some_and(|c| OPERATORS.contains(c));
    1 + glyphs.windows(2).filter(|w| text.space_before.get(w[1]).copied().unwrap_or(false) && !operator(w[0]) && !operator(w[1])).count()
}

/// Whether text goes on at the sides of a part, along its rows: it is a piece of a longer line, cut by the rule.
fn clipped(text: &PageText, glyphs: &[usize], across: [f32; 2], down: [f32; 2], height: f32, bar: &Bar) -> bool {
    let reach = height * NEIGHBOUR;
    text.glyphs.iter().enumerate().any(|(i, g)| {
        let centre = (g.rect[1] + g.rect[3]) / 2.0;
        !g.text.trim().is_empty()
            && !glyphs.contains(&i)
            // What sits on the bar's line (a sign before the fraction) is beside the whole fraction, not a piece of a line of this part.
            && (centre - bar.y).abs() > height * AXIS
            && centre > down[0]
            && centre < down[1]
            && g.rect[2] > across[0] - reach
            && g.rect[0] < across[1] + reach
    })
}

fn fits(text: &PageText, bar: &Bar, above: &[usize], below: &[usize]) -> bool {
    let (up, up_height, up_down) = extent(text, above);
    let (down, down_height, down_down) = extent(text, below);
    let height = up_height.max(down_height);
    let slack = height * SLACK;
    let width = bar.x1 - bar.x0;
    let centre = (bar.x0 + bar.x1) / 2.0;
    // Each part within the bar's ends and centred on it, the wider as wide as the bar, with the bar close to both.
    let inside = |s: [f32; 2]| s[0] >= bar.x0 - slack && s[1] <= bar.x1 + slack && ((s[0] + s[1]) / 2.0 - centre).abs() <= slack;
    let close = bar.y - up_down[1] <= height * CLOSE && down_down[0] - bar.y <= height * CLOSE && up_down[1] - down_down[0] <= height * OVERLAP;
    let widest = (up[1] - up[0]).max(down[1] - down[0]);
    inside(up)
        && inside(down)
        && (width - widest).abs() <= slack
        && close
        && words(text, above) <= MAX_WORDS
        && words(text, below) <= MAX_WORDS
        && whole(text, above, slack * 2.0)
        && whole(text, below, slack * 2.0)
        && !clipped(text, above, up, up_down, height, bar)
        && !clipped(text, below, down, down_down, height, bar)
}

/// The text of `glyphs` with each of `fractions` that has glyphs of both its parts among them as `numerator/denominator`, its other
/// glyphs blank. The text sits where reading order has the fraction: after the text on its row that comes before it. `None` when
/// none has.
pub fn inlined(text: &PageText, glyphs: &[usize], fractions: &[Fraction]) -> Option<PageText> {
    let selected: HashSet<usize> = glyphs.iter().copied().collect();
    let touched = |parts: &[usize]| parts.iter().any(|g| selected.contains(g));
    let mut inside = fractions.iter().filter(|f| touched(&f.numerator) && touched(&f.denominator)).peekable();
    inside.peek()?;
    let mut copy = text.clone();
    for fraction in inside {
        let all: Vec<usize> = fraction.glyphs().collect();
        let (across, tallest, down) = extent(text, &all);
        let own: HashSet<usize> = all.iter().copied().collect();
        let first = host(text, fraction, &selected, across);
        copy.glyphs[first].text = format!("{}/{}", operand(text, &fraction.numerator), operand(text, &fraction.denominator)).into();
        // It sits on the row of what is beside the fraction: it takes that text's line and height, and the fraction's width. A box as
        // tall as the fraction would read as a line of another size. With nothing beside it, it is the fraction's box.
        let beside = beside(text, &own, across, down, tallest * NEIGHBOUR);
        let [top, bottom] = beside.map_or([down[0], down[1]], |i| [text.glyphs[i].rect[1], text.glyphs[i].rect[3]]);
        copy.glyphs[first].rect = [across[0], top, across[1], bottom];
        if let Some(i) = beside {
            if let Some(&line) = text.line_of.get(i) {
                copy.line_of[first] = line;
            }
            if text.glyphs[i].rect[2] <= across[0] && across[0] - text.glyphs[i].rect[2] > (bottom - top) * 0.2 {
                copy.space_before[first] = true;
            }
        }
        for &i in all.iter().filter(|&&i| i != first) {
            copy.glyphs[i].text = Default::default();
        }
    }
    Some(copy)
}

/// The glyph of `fraction` among `selected` that carries its text. Reading order has the numerator, then the text beside the
/// fraction that is read between its parts (a label to its left), then the denominator: the text goes where that label has ended.
fn host(text: &PageText, fraction: &Fraction, selected: &HashSet<usize>, across: [f32; 2]) -> usize {
    let mut own: Vec<usize> = fraction.glyphs().filter(|g| selected.contains(g)).collect();
    own.sort_unstable();
    let (Some(&lowest), Some(&highest)) = (own.first(), own.last()) else { return fraction.numerator.first().copied().unwrap_or(0) };
    let own_all: HashSet<usize> = fraction.glyphs().collect();
    let left_end = (lowest..=highest)
        .filter(|i| !own_all.contains(i) && selected.contains(i))
        .filter(|&i| text.glyphs.get(i).is_some_and(|g| !g.text.trim().is_empty() && g.rect[2] <= across[0] + 1.0))
        .max();
    left_end.and_then(|end| own.iter().copied().find(|&g| g > end)).unwrap_or(lowest)
}

/// The glyph of the text beside a fraction, on its rows, nearest to its sides: the one whose line the fraction is read with.
fn beside(text: &PageText, own: &HashSet<usize>, across: [f32; 2], down: [f32; 2], reach: f32) -> Option<usize> {
    let gap = |g: &crate::text::TextGlyph| (across[0] - g.rect[2]).max(g.rect[0] - across[1]).max(0.0);
    text.glyphs
        .iter()
        .enumerate()
        .filter(|&(i, g)| {
            let centre = (g.rect[1] + g.rect[3]) / 2.0;
            !own.contains(&i) && !g.text.trim().is_empty() && centre > down[0] && centre < down[1] && gap(g) <= reach
        })
        .min_by(|a, b| gap(a.1).total_cmp(&gap(b.1)))
        .map(|(i, _)| i)
}

/// The text of `part` as copying and notes take it: with its stacked fractions inline when it has some, else as `Part::text`.
pub fn part_text(text: &PageText, page: &Page, part: &Part, fractions: &[Fraction]) -> String {
    with_fractions(text, page, part, fractions).unwrap_or_else(|| part.text(text, page))
}

/// The text of `part` as copying takes it with its stacked fractions inline: reading order for a range, rows for rows. `None` when
/// it has none.
pub fn with_fractions(text: &PageText, page: &Page, part: &Part, fractions: &[Fraction]) -> Option<String> {
    let copy = inlined(text, &part.glyphs(), fractions)?;
    Some(match part {
        Part::Rows(glyphs) | Part::Wrapped(glyphs, _) => {
            let kept: Vec<usize> = glyphs.iter().copied().filter(|&i| copy.glyphs.get(i).is_some_and(|g| !g.text.is_empty())).collect();
            // The rows are those of the text as it is laid out, not of the copy with its fractions inline.
            let pair = if let Part::Wrapped(_, pair) = part { Some(*pair) } else { None };
            crate::select::row_text_with(&copy, page, &kept, pair)
        }
        Part::Range(range) => text_of(&copy, range.clone()),
    })
}

/// `PageText::text_of` for text with blank glyphs, which leave no space and no line break of their own.
fn text_of(text: &PageText, range: Range<usize>) -> String {
    let mut s = String::new();
    let mut previous: Option<u32> = None;
    for i in range {
        let Some(g) = text.glyphs.get(i).filter(|g| !g.text.is_empty()) else { continue };
        let line = text.line_of.get(i).copied();
        if let Some(p) = previous {
            if Some(p) != line {
                s.push('\n');
            } else if text.space_before.get(i).copied().unwrap_or(false) {
                s.push(' ');
            }
        }
        s.push_str(&g.text);
        previous = line;
    }
    s
}

/// One side of a fraction as an operand: in parentheses when it is more than one term or factor.
fn operand(text: &PageText, glyphs: &[usize]) -> String {
    let mut s = String::new();
    let mut previous: Option<usize> = None;
    for &i in glyphs {
        if previous.is_some() && text.space_before.get(i).copied().unwrap_or(false) {
            s.push(' ');
        }
        s.push_str(&text.glyphs[i].text);
        previous = Some(i);
    }
    let s = s.replace("( ", "(").replace(" )", ")");
    if is_atom(&s) { s } else { format!("({s})") }
}

/// Whether `s` reads as one operand: no space or operator, other than a sign in front, outside parentheses.
fn is_atom(s: &str) -> bool {
    let mut depth = 0usize;
    for (n, c) in s.chars().enumerate() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if depth == 0 && n > 0 && (c.is_whitespace() || OPERATORS.contains(c)) => return false,
            _ => {}
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextGlyph;

    /// A page from pieces of text, `(text, x, y)` each its own line, glyphs 6 wide and 8 tall.
    fn page(pieces: &[(&str, f32, f32)]) -> PageText {
        sized(&pieces.iter().map(|&(s, x, y)| (s, x, y, 8.0)).collect::<Vec<_>>())
    }

    /// Like `page`, with the size of each piece: its glyphs are that tall and three quarters of it wide.
    fn sized(pieces: &[(&str, f32, f32, f32)]) -> PageText {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, (s, x, y, size)) in pieces.iter().enumerate() {
            for (c, ch) in s.chars().enumerate() {
                let x = x + c as f32 * size * 0.75;
                let (w, h) = (size * 0.75, *size);
                glyphs.push(TextGlyph::new(ch.to_string(), [x, *y, x + w, y + h], [[x, *y], [x + w, *y], [x + w, y + h], [x, y + h]], [1.0, 0.0]));
                line_of.push(n as u32);
                space_before.push(c > 0 && s.chars().nth(c - 1) == Some(' '));
            }
        }
        PageText { glyphs, line_of, space_before }
    }

    /// A label, then a fraction beside it: `ab` over `c+d` with a bar as wide as the denominator.
    fn row() -> (PageText, Vec<Bar>) {
        (page(&[("A", 0.0, 10.0), ("ab", 30.0, 4.0), ("c+d", 24.0, 14.0)]), vec![Bar { x0: 24.0, x1: 42.0, y: 13.0 }])
    }

    #[test]
    fn a_stacked_fraction_copies_inline_with_a_many_term_part_in_parentheses() {
        let (text, bars) = row();
        let found = fractions(&text, &bars);
        assert_eq!(found, [Fraction { numerator: vec![1, 2], denominator: vec![3, 4, 5] }]);
        let all: Vec<usize> = (0..text.glyphs.len()).collect();
        let copied = with_fractions(&text, &Page::new(&text), &Part::Rows(all), &found).unwrap();
        assert!(copied.contains("ab/(c+d)"), "{copied:?}");
        assert!(copied.starts_with('A') && !copied.contains('\n'), "the fraction stays on its label's row: {copied:?}");
    }

    #[test]
    fn a_fraction_with_some_of_each_part_selected_still_copies_inline() {
        let (text, bars) = row();
        let found = fractions(&text, &bars);
        // `b` of the numerator and `d` of the denominator, as a selection cut by position leaves them.
        let copied = with_fractions(&text, &Page::new(&text), &Part::Rows(vec![2, 5]), &found).unwrap();
        assert!(copied.contains('/'), "{copied:?}");
        // Only one of its parts is not a fraction.
        assert!(!with_fractions(&text, &Page::new(&text), &Part::Rows(vec![1, 2]), &found).is_some_and(|t| t.contains('/')));
    }

    #[test]
    fn a_fraction_read_before_its_label_is_copied_after_it() {
        // Reading order puts the numerator before the label to its left, and the denominator after it.
        let text = page(&[("ab", 30.0, 4.0), ("Vn =", 0.0, 10.0), ("c+d", 24.0, 14.0)]);
        let found = fractions(&text, &[Bar { x0: 24.0, x1: 42.0, y: 13.0 }]);
        assert_eq!(found.len(), 1);
        let copied = with_fractions(&text, &Page::new(&text), &Part::Range(0..text.glyphs.len()), &found).unwrap();
        assert!(copied.find("Vn").unwrap() < copied.find("ab/(c+d)").unwrap(), "{copied:?}");
    }

    #[test]
    fn a_range_keeps_reading_order_with_the_fraction_in_place() {
        // Two columns: the left one's text, a fraction at its end, then the right column, read after it.
        let text = page(&[("left", 0.0, 0.0), ("ab", 30.0, 24.0), ("c+d", 24.0, 34.0), ("right", 200.0, 0.0)]);
        let found = fractions(&text, &[Bar { x0: 24.0, x1: 42.0, y: 33.0 }]);
        assert_eq!(found.len(), 1);
        let all: Vec<usize> = (0..text.glyphs.len()).collect();
        assert_eq!(with_fractions(&text, &Page::new(&text), &Part::Range(0..text.glyphs.len()), &found).as_deref(), Some("left\nab/(c+d)\nright"));
        assert!(with_fractions(&text, &Page::new(&text), &Part::Rows(all), &found).unwrap().contains("left\t"), "rows are by position");
    }

    #[test]
    fn an_underlined_word_is_not_a_numerator_over_the_next_line() {
        // A word underlined, and the line below it, which runs on past the underline at both ends.
        let text = page(&[("word", 30.0, 4.0), ("the next line runs on", 6.0, 14.0)]);
        assert!(fractions(&text, &[Bar { x0: 30.0, x1: 54.0, y: 13.0 }]).is_empty());
    }

    #[test]
    fn a_footnote_rule_is_not_a_bar_between_prose_above_and_below() {
        let text = page(&[("some text of the body above", 0.0, 0.0), ("1 a footnote under the rule", 0.0, 14.0)]);
        assert!(fractions(&text, &[Bar { x0: 0.0, x1: 60.0, y: 13.0 }]).is_empty());
        // A rule wider than the parts, or with a gap above it, is no bar either.
        let narrow = page(&[("ab", 30.0, 4.0), ("cd", 30.0, 14.0)]);
        assert!(fractions(&narrow, &[Bar { x0: 0.0, x1: 90.0, y: 13.0 }]).is_empty());
        assert!(fractions(&narrow, &[Bar { x0: 30.0, x1: 42.0, y: 13.0 }]).len() == 1);
        let apart = page(&[("ab", 30.0, 0.0), ("cd", 30.0, 14.0)]);
        assert!(fractions(&apart, &[Bar { x0: 30.0, x1: 42.0, y: 13.0 }]).is_empty());
    }

    #[test]
    fn fractions_that_share_glyphs_are_taken_once() {
        let (text, _) = row();
        let found = fractions(&text, &[Bar { x0: 24.0, x1: 42.0, y: 13.0 }, Bar { x0: 24.0, x1: 42.0, y: 13.2 }]);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_fraction_only_partly_selected_is_left_as_it_is() {
        let (text, bars) = row();
        assert_eq!(with_fractions(&text, &Page::new(&text), &Part::Rows(vec![0, 1, 2]), &fractions(&text, &bars)), None);
    }

    #[test]
    fn a_rule_as_wide_as_a_table_is_not_a_fraction_bar() {
        let (text, _) = row();
        assert!(fractions(&text, &[Bar { x0: 0.0, x1: 300.0, y: 13.0 }]).is_empty());
        // Cells side by side over and under a rule, as in a table's header.
        let table = page(&[("one", 0.0, 4.0), ("two", 60.0, 4.0), ("three", 0.0, 14.0), ("four", 60.0, 14.0)]);
        assert!(fractions(&table, &[Bar { x0: 0.0, x1: 84.0, y: 13.0 }]).is_empty());
    }

    #[test]
    fn only_level_rules_of_some_length_are_bars() {
        let got = bars([[[0.0, 5.0], [20.0, 5.0]], [[0.0, 5.0], [20.0, 9.0]], [[0.0, 5.0], [1.0, 5.0]], [[7.0, 1.0], [7.0, 30.0]]]);
        assert_eq!(got, [Bar { x0: 0.0, x1: 20.0, y: 5.0 }]);
    }

    #[test]
    fn a_part_is_in_parentheses_when_it_is_more_than_one_term_or_factor() {
        for (s, atom) in
            [("λµr", true), ("(µ2r+µ2i)", true), ("-3", true), ("a+b", false), ("2.9−2.9(1−x)2", false), ("a b", false), ("(a)+(b)", false)]
        {
            assert_eq!(is_atom(s), atom, "{s}");
        }
    }

    #[test]
    fn a_fraction_in_prose_reflows_as_one_paragraph() {
        // Prose on both sides of a fraction that is as tall as two lines of it, as the reading order gives it: before, the parts, after.
        let text = page(&[("see", 20.0, 9.0), ("ab", 46.0, 4.0), ("c+d", 40.0, 14.0), ("holds", 60.0, 9.0)]);
        let found = fractions(&text, &[Bar { x0: 40.0, x1: 58.0, y: 13.0 }]);
        assert_eq!(found.len(), 1);
        let all: Vec<usize> = (0..text.glyphs.len()).collect();
        let copy = inlined(&text, &all, &found).unwrap();
        let mut rows = Vec::new();
        crate::reflow::rows_of(&copy, 0..copy.glyphs.len(), &mut rows);
        assert_eq!(crate::reflow::reflow(&rows), "see ab/(c+d) holds");
    }

    #[test]
    fn a_sign_beside_a_smaller_fraction_does_not_make_it_a_piece_of_a_line() {
        // The `=` is a taller glyph, whose box is centred a little above the bar, inside the numerator's.
        let text = sized(&[("x=", 10.0, 5.5, 10.0), ("ab", 30.0, 5.0, 7.0), ("cd", 30.0, 14.0, 7.0)]);
        assert_eq!(fractions(&text, &[Bar { x0: 30.0, x1: 40.5, y: 13.0 }]).len(), 1);
    }

    #[test]
    fn a_script_in_a_numerator_is_part_of_it() {
        // x, a small raised 2, and +1 over yzw.
        let text = sized(&[("x", 10.0, 10.0, 8.0), ("2", 16.0, 9.0, 4.0), ("+1", 19.0, 10.0, 8.0), ("yzw", 11.0, 22.0, 8.0)]);
        let found = fractions(&text, &[Bar { x0: 10.0, x1: 31.0, y: 20.0 }]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].numerator.len(), 4);
    }

    #[test]
    fn a_sum_of_three_terms_is_not_too_many_words_and_a_script_is_not_a_space() {
        // `(a + b + c)` over n: the spaces are beside the signs.
        let mut text = page(&[("(a+b+c)", 0.0, 0.0), ("n", 30.0, 14.0)]);
        for i in [3, 4, 5, 6] {
            text.space_before[i] = true;
        }
        let numerator: Vec<usize> = (0..7).collect();
        assert!(words(&text, &numerator) <= MAX_WORDS);
        // x and its script, with a glyph of another part between them in the index: no space.
        let script = page(&[("x", 0.0, 0.0), ("y", 0.0, 14.0), ("2", 6.0, 0.0)]);
        assert_eq!(operand(&script, &[0, 2]), "x2");
        assert_eq!(words(&script, &[0, 2]), 1);
    }
}
