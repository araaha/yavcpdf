//! How much of a page the thing a place names takes up: a heading, caption or footnote of several lines, or an equation in
//! many pieces.
use crate::smart::{
    Line, caption_title, item_number, line_box, lines_of, opens_with_label, opens_with_named_number, opens_with_number, statement_label,
};
use crate::text::PageText;

/// Type larger than the page's text by more than this is a heading's.
const HEADING: f32 = 1.15;

/// A line of text written across its page. Parts of an equation, such as a fraction's numerator, are lines of their own.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    /// `[x0, y0, x1, y1]`, in page points.
    pub rect: [f32; 4],
    /// The size of most of its type: its box is taller when it has superscripts.
    pub size: f32,
    /// Whether it starts in smaller type, as with the raised number of a footnote.
    pub raised: bool,
    /// Its box without the number of an equation at its end, if it has both.
    pub unnumbered: Option<[f32; 4]>,
    /// The box of the label it starts with, if it starts a theorem, a remark or the like, or of the number of an exercise.
    pub label: Option<[f32; 4]>,
}

impl Piece {
    /// The box of what it names: its label, or else all of it.
    pub fn named(&self) -> [f32; 4] {
        self.label.unwrap_or(self.rect)
    }
}

/// The lines of `text` that are written across the page.
pub fn pieces(text: &PageText) -> Vec<Piece> {
    let piece = |line: Line| {
        let (rect, _) = line_box(text, &line).filter(|(_, direction)| *direction == [1.0, 0.0])?;
        let heights: Vec<f32> = line.glyphs.iter().filter_map(|g| text.glyph(*g)).map(|g| g.rect[3] - g.rect[1]).collect();
        let first = *heights.first()?;
        let size = median(heights)?;
        let unnumbered = before_number(text, &line, size);
        let named = statement_label(&line.text).or_else(|| item_number(&line.text)).and_then(|range| line.glyphs.get(range));
        let label = named.and_then(|glyphs| glyphs.iter().filter_map(|g| text.glyph(*g)).map(|g| g.rect).reduce(union));
        Some(Piece { text: line.text, rect, size, raised: first < 0.85 * size, unnumbered, label })
    };
    lines_of(text).into_iter().filter_map(piece).collect()
}

/// The box of what comes before the equation number at the end of `line`, well apart from it. `f(2)` does not end in one.
fn before_number(text: &PageText, line: &Line, size: f32) -> Option<[f32; 4]> {
    let (before, key) = line.text.trim_end().strip_suffix(')')?.rsplit_once('(')?;
    if !is_number_key(key) && !(!key.is_empty() && key.chars().all(is_mark)) {
        return None;
    }
    let number = text.glyph(*line.glyphs.get(before.chars().count())?)?.rect;
    let inked = before.chars().zip(&line.glyphs).filter(|(c, _)| !c.is_whitespace());
    let all = inked.filter_map(|(_, g)| text.glyph(*g)).map(|g| g.rect).reduce(union)?;
    (number[0] - all[2] >= 0.6 * size).then_some(all)
}

fn median(mut values: Vec<f32>) -> Option<f32> {
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied()
}

/// Whether two boxes share some of the page's width.
fn stacked(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2]
}

pub fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The heading or caption that is the first text below `y`, for a place in the blank space above what it names, as a
/// chapter's often is. `None` when other text comes first, as a figure's label, the other column or the page number can.
pub fn next_below(pieces: &[Piece], y: f32) -> Option<&Piece> {
    let below = pieces.iter().filter(|p| p.rect[1] >= y && !p.text.trim().is_empty());
    let first = below.min_by(|a, b| a.rect[1].total_cmp(&b.rect[1]))?;
    let larger = body_size(pieces).is_some_and(|body| first.size > 1.1 * body);
    (larger || opens_with_label(&first.text)).then_some(first)
}

/// The box of `first` and the lines of the same type that follow it closely, up to one that is not part of what it starts:
/// `ends` is given the box so far, the last line in it and the one in question.
fn lines_from(pieces: &[Piece], first: &Piece, ends: impl Fn(&[f32; 4], &Piece, &Piece) -> bool) -> [f32; 4] {
    let (mut all, mut last) = (first.rect, first);
    // The widest space that can be between two of the lines, then little more than they have.
    let mut room = 0.5 * first.size;
    loop {
        let alike = |p: &&Piece| (0.9..1.1).contains(&(p.size / first.size)) && stacked(&p.rect, &all);
        let under = pieces.iter().filter(alike).filter(|p| p.rect[1] >= last.rect[3] - 0.3 * last.size);
        let Some(next) = under.min_by(|a, b| a.rect[1].total_cmp(&b.rect[1])) else { return all };
        let space = next.rect[1] - last.rect[3];
        if space > room || ends(&all, last, next) {
            return all;
        }
        room = room.min(space.max(0.0) + 0.25 * first.size);
        all = union(all, next.rect);
        last = next;
    }
}

/// The box of the caption whose first line is `first`, with the lines it wraps to but not the table or text under it.
pub fn caption_block(pieces: &[Piece], first: &Piece) -> [f32; 4] {
    let label_alone = caption_title(&first.text).is_some_and(str::is_empty);
    // A table or a listing can be right under its caption, so there a line has to fill most of the column to go on.
    let is_figure = first.text.trim_start().get(..3).is_some_and(|start| start.eq_ignore_ascii_case("fig"));
    let least = if is_figure { 0.0 } else { 0.8 * column_width(pieces, first) };
    lines_from(pieces, first, |all, last, next| {
        // A line wraps when the next word does not fit on it. Maths can have split it into pieces.
        let row = pieces.iter().filter(|p| level(p, last) && stacked(&p.rect, all)).fold(last.rect, |row, p| union(row, p.rect));
        let filled = width(&row) + first_word_width(next) >= least.max(0.9 * width(all));
        let wraps = (label_alone && last == first) || (filled && width(&next.rect) <= 1.2 * width(all));
        // The cells of a table.
        let beside = |p: &Piece| p != next && p.size > 0.9 * next.size && level(p, next) && stacked(&p.rect, all) && !stacked(&p.rect, &next.rect);
        !wraps || caption_title(&next.text).is_some() || (!is_figure && pieces.iter().any(beside))
    })
}

fn width(rect: &[f32; 4]) -> f32 {
    rect[2] - rect[0]
}

/// Whether the middle of `p` is between the top and bottom of `line`.
fn level(p: &Piece, line: &Piece) -> bool {
    (line.rect[1]..=line.rect[3]).contains(&((p.rect[1] + p.rect[3]) / 2.0))
}

/// About how wide the first word of a line is.
fn first_word_width(line: &Piece) -> f32 {
    let text = line.text.trim();
    let word = text.split_whitespace().next().unwrap_or_default();
    width(&line.rect) * word.chars().count() as f32 / text.chars().count().max(1) as f32
}

/// How wide the lines of text above and below `line` are, or all there is on the page when it has none.
fn column_width(pieces: &[Piece], line: &Piece) -> f32 {
    let text = pieces.iter().filter(|p| *p != line && is_prose(&p.text) && stacked(&p.rect, &line.rect));
    let page = || pieces.iter().fold(line.rect, |all, p| union(all, p.rect));
    median(text.map(|p| width(&p.rect)).collect()).unwrap_or_else(|| width(&page()))
}

/// The caption a place is in when that is not at its start: one with the line `line` in it, or that ends at `y`, as a link
/// to a figure can point at the foot of it, caption and all. Of captions side by side, the one nearest to `x`.
pub fn caption_around(pieces: &[Piece], line: Option<[f32; 4]>, x: Option<f32>, y: f32) -> Option<[f32; 4]> {
    let captions = pieces.iter().filter(|p| caption_title(&p.text).is_some()).map(|p| (caption_block(pieces, p), p.size));
    // A line that only comes after `y` is further from it than a caption that ends there.
    let line = line.filter(|line| line[1] <= y);
    let holds = |(all, size): &([f32; 4], f32)| match line {
        Some(line) => union(*all, line) == *all,
        None => (all[3] - y).abs() <= 0.25 * size,
    };
    let aside = |all: &[f32; 4]| x.map_or(0.0, |x| (all[0] - x).max(x - all[2]).max(0.0));
    captions.filter(holds).map(|(all, _)| all).min_by(|a, b| aside(a).total_cmp(&aside(b)))
}

/// The box of the footnote marked `mark`, such as `4` or `∗`, whose first line is at about `y`: all its lines on the page.
pub fn footnote_block(pieces: &[Piece], mark: &str, y: f32) -> Option<[f32; 4]> {
    let body = body_size(pieces)?;
    // Whether `mark` starts a line: `1` does not mark the footnote 12.
    let marked = |p: &Piece, mark: &str| {
        let rest = p.text.trim_start().strip_prefix(mark);
        rest.is_some_and(|rest| !rest.trim().is_empty() && !rest.starts_with(|c: char| c.is_ascii_digit() || mark.ends_with(c)))
    };
    let off = |p: &Piece| (p.rect[1] - y).abs();
    let near = pieces.iter().filter(|p| p.size < 0.95 * body && off(p) <= 1.5 * p.size && marked(p, mark));
    let first = near.min_by(|a, b| off(a).total_cmp(&off(b)))?;
    // Numbers can follow symbols.
    let next = mark.parse::<u32>().map_or(1, |n| n.saturating_add(1)).to_string();
    let opens = |p: &Piece| {
        let text = p.text.trim_start();
        if first.raised {
            return p.raised && text.starts_with(|c: char| c.is_ascii_digit() || is_mark(c));
        }
        // A line of the footnote can start with a number too, but not with the next one and as far in. A mark with one
        // more digit can start further out.
        let as_far_in = (-0.7 * first.size..=3.0).contains(&(p.rect[0] - first.rect[0]));
        as_far_in && (text.starts_with(is_mark) || marked(p, &next))
    };
    Some(lines_from(pieces, first, |_, _, next| opens(next)))
}

/// Whether `c` is a symbol that footnotes are marked with.
pub fn is_mark(c: char) -> bool {
    "*∗†‡§¶".contains(c)
}

/// The size of most of the text.
fn body_size(pieces: &[Piece]) -> Option<f32> {
    median(pieces.iter().flat_map(|p| std::iter::repeat_n(p.size, p.text.chars().count())).collect())
}

/// The box of what the line `first` is part of: a caption, an equation with a number beside it, even one such as `(∗)`, a
/// heading, or the label of a theorem or the like. Just the line itself when it starts none of them.
pub fn block_at(pieces: &[Piece], first: &Piece) -> [f32; 4] {
    if caption_title(&first.text).is_some() {
        return caption_block(pieces, first);
    }
    if first.unnumbered.is_some() && !is_prose(&first.text) {
        return equation_block(pieces, first);
    }
    let [_, top, right, bottom] = first.rect;
    let is_number = |text: &str| {
        let inner = text.trim().strip_prefix('(').and_then(|t| t.strip_suffix(')'));
        inner.is_some_and(|key| (1..=8).contains(&key.chars().count()) && !key.contains(char::is_whitespace))
    };
    let level = |p: &&Piece| p.rect[1] < bottom + 0.6 * p.size && p.rect[3] > top - 0.6 * p.size;
    let numbers = pieces.iter().filter(|p| p.rect[0] >= right && is_number(&p.text)).filter(level);
    let number = numbers.min_by(|a, b| (a.rect[1] - top).abs().total_cmp(&(b.rect[1] - top).abs())).filter(|_| !is_prose(&first.text));
    // The limits of an integral, such as `(0,t)`, look like a number but are part of the equation.
    let whole = |number: &Piece| {
        let equation = equation_block(pieces, number);
        if number.text.contains(',') { union(equation, number.rect) } else { equation }
    };
    // A number in another column is not this line's.
    let equation = number.map(whole).filter(|all| union(*all, first.rect) == *all);
    let larger = body_size(pieces).is_some_and(|body| first.size > HEADING * body);
    equation.unwrap_or_else(|| if larger { heading_block(pieces, first) } else { first.named() })
}

/// The box of what starts with `number` close to `y`, no further off than a spot snaps to a line below it: the nearest line
/// that goes on with a word, or else the nearest. `None` when one there has a name before the number, as "Conjecture 1.2"
/// can have under the heading 1.2.
pub fn numbered_near(pieces: &[Piece], number: &str, y: f32) -> Option<[f32; 4]> {
    let off = |p: &&Piece| (p.rect[1] - y).abs();
    let close: Vec<&Piece> = pieces.iter().filter(|p| off(p) <= 3.0 * (p.rect[3] - p.rect[1])).collect();
    if close.iter().any(|p| opens_with_named_number(&p.text, number)) {
        return None;
    }
    let titled = |p: &Piece| p.text.trim_start().trim_start_matches(|c: char| c.is_ascii_digit() || ". ".contains(c)).starts_with(char::is_uppercase);
    let numbered = close.into_iter().filter(|p| opens_with_number(&p.text, number));
    let first = numbered.min_by(|a, b| titled(b).cmp(&titled(a)).then(off(a).total_cmp(&off(b))))?;
    Some(block_at(pieces, first))
}

/// How many rows the lines are in: a header can have its parts side by side.
fn rows<'a>(pieces: impl Iterator<Item = &'a Piece>) -> usize {
    let mut spans: Vec<(f32, f32)> = pieces.map(|p| (p.rect[1], p.rect[3])).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    spans.dedup_by(|next, last| next.0 < (last.0 + last.1) / 2.0);
    spans.len()
}

/// The same at the top of the page `next`, for a `y` at the foot of the page `here`: each can have a header or a footer.
pub fn numbered_after(here: &[Piece], next: &[Piece], number: &str, y: f32) -> Option<[f32; 4]> {
    let at_foot = here.iter().any(|p| p.rect[1] <= y) && rows(here.iter().filter(|p| p.rect[1] > y)) <= 2;
    let at_top = |p: &&Piece| rows(next.iter().filter(|other| other.rect[3] <= p.rect[1])) <= 1;
    // The lower of two is the heading, under a running header that repeats it.
    let numbered = next.iter().filter(|p| at_foot && opens_with_number(&p.text, number)).filter(at_top);
    numbered.max_by(|a, b| a.rect[1].total_cmp(&b.rect[1])).map(|first| block_at(next, first))
}

/// The box of the heading whose first line is `first`: the lines it wraps to, and the title under a "Chapter 1". Just the
/// line itself when it is not in larger type than the page's text.
fn heading_block(pieces: &[Piece], first: &Piece) -> [f32; 4] {
    let body = body_size(pieces).unwrap_or(first.size);
    let (mut all, mut last) = (first.rect, first);
    while last.size > HEADING * body {
        let under = pieces.iter().filter(|p| p.rect[1] >= last.rect[3] - 0.3 * last.size && stacked(&p.rect, &all));
        let Some(next) = under.min_by(|a, b| a.rect[1].total_cmp(&b.rect[1])) else { break };
        // A title is larger than the "Chapter 1" above it, and further from it than the lines of one heading are apart.
        let room = if next.size > 1.1 * last.size { 2.0 } else { 0.6 };
        let apart = next.rect[1] - last.rect[3] > room * last.size;
        // One that starts with a number is the next heading, as a section's right under its chapter's, unless it is larger.
        let numbered = next.size <= 1.1 * last.size && next.text.trim_start().starts_with(|c: char| c.is_ascii_digit());
        if apart || next.size < 0.9 * last.size || numbered {
            break;
        }
        all = union(all, next.rect);
        last = next;
    }
    all
}

/// Whether most of `text` is words, as in a sentence and unlike in an equation.
fn is_prose(text: &str) -> bool {
    let letters: usize = text.split(|c: char| !c.is_alphabetic()).map(|word| word.chars().count()).filter(|n| *n >= 3).sum();
    2 * letters >= text.chars().filter(|c| !c.is_whitespace()).count()
}

/// Whether a line ends or starts with the number of an equation, such as `(5.1)`.
fn has_number(text: &str) -> bool {
    let text = text.trim();
    let last = text.strip_suffix(')').and_then(|t| t.rsplit_once('(')).is_some_and(|(_, key)| is_number_key(key));
    last || text.strip_prefix('(').and_then(|t| t.split_once(')')).is_some_and(|(key, _)| is_number_key(key))
}

/// Whether `key` can be the number of an equation, such as `5.1` or `A.2`.
fn is_number_key(key: &str) -> bool {
    key.contains(|c: char| c.is_ascii_digit()) && key.chars().all(|c| c.is_alphanumeric() || ".-–".contains(c))
}

/// The left and right of the column of text that the equation number in `label` is at the edge of, or of the whole page.
fn column_of(pieces: &[Piece], label: &[f32; 4]) -> (f32, f32) {
    let beside = |p: &&Piece| is_prose(&p.text) && (aligned(p.rect[2], label[2]) || aligned(p.rect[0], label[0]));
    // In ragged text no line may end where the number does, but the long ones reach it.
    let reaches = |p: &&Piece| is_prose(&p.text) && stacked(&p.rect, label);
    let edges = |lines: Vec<&Piece>| {
        let edge = |side: usize| median(lines.iter().map(|p| p.rect[side]).collect());
        edge(0).zip(edge(2))
    };
    let found = edges(pieces.iter().filter(beside).collect()).or_else(|| edges(pieces.iter().filter(reaches).collect()));
    // The number can be further out than the text.
    found.map_or((f32::MIN, f32::MAX), |(left, right)| (left.min(label[0]), right.max(label[2])))
}

/// Whether two lines have the same edge.
fn aligned(a: f32, b: f32) -> bool {
    (a - b).abs() <= 3.0
}

/// The box of the whole equation whose number is in `label`, without that number: every piece of it, but no line of the text
/// around it and none of the next numbered equation. Just the number if there is nothing else.
pub fn equation_block(pieces: &[Piece], label: &Piece) -> [f32; 4] {
    if is_prose(&label.text) {
        return label.unnumbered.unwrap_or(label.rect);
    }
    let (left, right) = column_of(pieces, &label.rect);
    let middle = |p: &Piece| (p.rect[1] + p.rect[3]) / 2.0;
    let inside = |p: &&Piece| (left..=right).contains(&((p.rect[0] + p.rect[2]) / 2.0));
    let in_column: Vec<&Piece> = pieces.iter().filter(inside).collect();
    // The lines of the text: sentences, and justified lines that are mostly symbols.
    let is_text = |p: &Piece| {
        let (starts, ends) = (aligned(p.rect[0], left), aligned(p.rect[2], right));
        // The end of a sentence can be short and mostly symbols, but starts with a word.
        let word = p.text.trim_start().chars().take_while(|c| c.is_alphabetic()).count() >= 4;
        p != label && ((is_prose(&p.text) && (starts || p.rect[2] - p.rect[0] > 0.6 * (right - left))) || (starts && (ends || word)))
    };
    let (text, rest): (Vec<&Piece>, Vec<&Piece>) = in_column.into_iter().partition(|p| is_text(p));
    // Halfway to the numbers of the equations above and below, where no text between keeps them apart.
    let edge = |p: &Piece| aligned(p.rect[2], label.rect[2]) || aligned(p.rect[0], label.rect[0]);
    let apart = |p: &Piece| text.iter().any(|t| (middle(t) > middle(p)) != (middle(t) > middle(label)));
    let numbers = rest.iter().filter(|p| **p != label && edge(p) && has_number(&p.text) && !apart(p));
    let halves = numbers.map(|p| (middle(p) + middle(label)) / 2.0);
    let (above, below): (Vec<f32>, Vec<f32>) = halves.partition(|y| *y < middle(label));
    let (top, bottom) = (above.into_iter().fold(f32::MIN, f32::max), below.into_iter().fold(f32::MAX, f32::min));
    // A superscript of a line of text is a piece of its own too, as are the parts of a small fraction at either end of it.
    let in_text = |p: &Piece| {
        text.iter().any(|t| {
            let beside = (p.rect[0] - t.rect[2]).max(t.rect[0] - p.rect[2]);
            let touches = p.rect[1].max(t.rect[1]) - p.rect[3].min(t.rect[3]) < 0.1 * p.size;
            if beside < 0.0 { (t.rect[1]..=t.rect[3]).contains(&middle(p)) } else { touches && beside < p.size }
        })
    };
    let mut left_out: Vec<&Piece> = rest.into_iter().filter(|p| *p != label && (top..=bottom).contains(&middle(p)) && !in_text(p)).collect();
    // The pieces are next to the number or to each other, but the number is not part of what is returned.
    let (mut all, mut equation) = (label.rect, label.unnumbered);
    loop {
        let joins = |p: &&Piece| {
            let space = (p.rect[1] - all[3]).max(all[1] - p.rect[3]);
            // Words in an equation, such as "if n is even", are level with it; on their own they are text.
            space <= if is_prose(&p.text) { -0.5 * p.size } else { 0.6 * label.size }
        };
        let (joined, others): (Vec<&Piece>, Vec<&Piece>) = left_out.into_iter().partition(joins);
        if joined.is_empty() {
            return equation.unwrap_or(label.rect);
        }
        for p in joined {
            all = union(all, p.rect);
            equation = Some(equation.map_or(p.rect, |equation| union(equation, p.rect)));
        }
        left_out = others;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line 10 tall unless `size` says otherwise.
    fn piece(text: &str, x: [f32; 2], y: f32, size: f32) -> Piece {
        Piece { text: text.to_owned(), rect: [x[0], y, x[1], y + size], size, raised: false, unnumbered: None, label: None }
    }

    fn contains(all: &[f32; 4], p: &Piece) -> bool {
        all[0] <= p.rect[0] && all[1] <= p.rect[1] && p.rect[2] <= all[2] && p.rect[3] <= all[3]
    }

    /// Asserts that the block holds the pieces `inside` and is clear of all the others.
    fn holds(all: [f32; 4], pieces: &[Piece], inside: std::ops::Range<usize>) {
        for (i, p) in pieces.iter().enumerate() {
            if inside.contains(&i) {
                assert!(contains(&all, p), "{all:?} misses {p:?}");
            } else {
                assert!(p.rect[3] <= all[1] || p.rect[1] >= all[3] || !stacked(&all, &p.rect), "{all:?} touches {p:?}");
            }
        }
    }

    #[test]
    fn a_heading_takes_in_its_title_and_wrapped_lines_but_not_what_follows() {
        let text = "a line of the text of the chapter, which is most of the page";
        let chapter = [
            piece("Chapter 4", [50.0, 140.0], 136.0, 20.0),
            piece("Cubic Curves over Finite", [50.0, 320.0], 182.0, 24.0),
            piece("Fields", [50.0, 120.0], 211.0, 24.0),
            piece("4.1 Rational Points", [50.0, 250.0], 278.0, 14.0),
            piece(text, [50.0, 390.0], 306.0, 10.0),
            piece(text, [50.0, 390.0], 318.0, 10.0),
        ];
        // The link points at the top margin.
        let first = next_below(&chapter, 55.0).unwrap();
        holds(heading_block(&chapter, first), &chapter, 0..3);
        holds(heading_block(&chapter, &chapter[3]), &chapter, 3..4);
        holds(heading_block(&chapter, &chapter[4]), &chapter, 4..5);
        // A title can start with a digit.
        let digit = [chapter[0].clone(), piece("3D Reconstruction", [50.0, 300.0], 182.0, 24.0), chapter[4].clone(), chapter[5].clone()];
        holds(heading_block(&digit, &digit[0]), &digit, 0..2);
        // A heading of the same size right below is another one.
        let close = [piece("4 Results", [50.0, 140.0], 100.0, 14.0), piece("4.1 Setup", [50.0, 140.0], 118.0, 14.0), chapter[4].clone()];
        holds(heading_block(&close, &close[0]), &close, 0..1);
    }

    #[test]
    fn a_caption_takes_in_the_lines_it_wraps_to_but_not_the_text_or_table_below() {
        let text = "a line of the text below, which is as wide as the column of the page";
        let page = [
            piece("Figure 2.2: A cubic curve with one real component, drawn", [70.0, 370.0], 266.0, 10.0),
            piece("for two values of the discriminant", [70.0, 250.0], 278.0, 10.0),
            piece(text, [50.0, 389.0], 300.0, 10.0),
            piece("Figure 2.3 shows more of them, as does the rest of the text", [50.0, 389.0], 312.0, 10.0),
        ];
        holds(caption_block(&page, &page[0]), &page, 0..2);
        // A link can point at the foot of the caption, but the foot of a sentence is no caption's.
        holds(caption_around(&page, Some(page[2].rect), None, 288.5).unwrap(), &page, 0..2);
        assert_eq!(caption_around(&page, None, None, 322.0), None);
        // Or in its last line.
        holds(caption_around(&page, Some(page[1].rect), None, 284.0).unwrap(), &page, 0..2);
        // A caption that is not full does not go on, however close the next line is.
        let table = [piece("Table 1: Sizes", [150.0, 250.0], 100.0, 10.0), piece("Name Width Height Depth", [50.0, 389.0], 113.0, 10.0)];
        holds(caption_block(&table, &table[0]), &table, 0..1);
        let label = [piece("Table 1", [200.0, 240.0], 100.0, 10.0), piece("Sizes of the parts", [150.0, 290.0], 112.0, 10.0)];
        holds(caption_block(&label, &label[0]), &label, 0..2);
    }

    #[test]
    fn a_caption_right_above_a_table_leaves_the_table_out() {
        let text = "a line of the text below, which is as wide as the column of the page";
        let caption = piece("Table 1: Comparison of all the methods used", [110.0, 330.0], 100.0, 10.0);
        // Rows narrower than the caption, each as one line or as its cells.
        let rows = [caption.clone(), piece("Name Width Height", [150.0, 290.0], 113.0, 10.0), piece("bolt 1 2", [150.0, 280.0], 125.0, 10.0)];
        let cells = [caption, piece("Name", [110.0, 140.0], 113.0, 10.0), piece("Width", [200.0, 230.0], 113.0, 10.0)];
        for mut page in [rows, cells].map(Vec::from) {
            page.push(piece(text, [50.0, 389.0], 160.0, 10.0));
            page.push(piece(text, [50.0, 389.0], 172.0, 10.0));
            holds(caption_block(&page, &page[0]), &page, 0..1);
        }
        // A caption as wide as the column does go on to its next line, and stops there.
        let wrapped = [
            piece("Table 1: Comparison of all the methods used, and of the ones", [50.0, 385.0], 100.0, 10.0),
            piece("that were not", [50.0, 120.0], 112.0, 10.0),
            piece("Name Width Height", [150.0, 290.0], 125.0, 10.0),
            piece(text, [50.0, 389.0], 160.0, 10.0),
        ];
        holds(caption_block(&wrapped, &wrapped[0]), &wrapped, 0..2);
    }

    #[test]
    fn a_caption_goes_on_past_maths_in_it() {
        let page = [
            piece("Figure 1: The approximation of a function by means of", [50.0, 380.0], 100.0, 10.0),
            piece("sums: G(x) =", [50.0, 130.0], 113.0, 10.0),
            piece("a + b, and of other ones, which have the same", [145.0, 379.0], 113.5, 10.0),
            piece("limit.", [50.0, 75.0], 126.0, 10.0),
            piece("A line of the text below", [50.0, 389.0], 160.0, 10.0),
        ];
        holds(caption_block(&page, &page[0]), &page, 0..4);
    }

    #[test]
    fn of_captions_side_by_side_the_one_a_link_points_at_is_taken() {
        let page = [piece("Figure 1: A curve", [60.0, 180.0], 100.0, 10.0), piece("Figure 2: A line", [310.0, 420.0], 100.0, 10.0)];
        holds(caption_around(&page, None, Some(305.0), 111.0).unwrap(), &page, 1..2);
        holds(caption_around(&page, None, Some(55.0), 111.0).unwrap(), &page, 0..1);
    }

    #[test]
    fn blank_space_stands_for_the_heading_below_it_and_no_other_text() {
        let text = "a line of the text of the page, which has most of its letters";
        let page =
            [piece(text, [50.0, 290.0], 100.0, 10.0), piece("3 Results", [310.0, 400.0], 300.0, 14.0), piece("15", [290.0, 300.0], 700.0, 10.0)];
        assert_eq!(next_below(&page, 20.0), None);
        assert_eq!(next_below(&page, 200.0), Some(&page[1]));
        assert_eq!(next_below(&page, 400.0), None);
    }

    #[test]
    fn a_footnote_ends_where_one_with_a_longer_number_or_another_kind_of_mark_starts() {
        let text = "a line of the text of the page, which has most of its letters";
        let page = |first: &str, x: f32, goes_on: &str, next: &str, next_x: f32, raised: bool| {
            let marked = |text: &str, x: f32, y: f32| Piece { raised, ..piece(text, [x, 250.0], y, 9.0) };
            let ends = piece(goes_on, [53.0, 200.0], 511.0, 9.0);
            let text = [piece(text, [53.0, 389.0], 100.0, 11.0), piece(text, [53.0, 389.0], 114.0, 11.0)];
            [vec![marked(first, x, 500.0), ends, marked(next, next_x, 522.0)], text.to_vec()].concat()
        };
        for raised in [false, true] {
            // The marks are aligned at their right.
            let longer = page("9See the first", 70.0, "book.", "10See the second", 65.5, raised);
            holds(footnote_block(&longer, "9", 498.0).unwrap(), &longer, 0..2);
            let symbol = page("†Also at the", 63.0, "institute.", "1The code is online", 63.0, raised);
            holds(footnote_block(&symbol, "†", 498.0).unwrap(), &symbol, 0..2);
            // A line that starts with a year is not footnote 2.
            let year = page("1See the one of", 53.0, "2019, by others.", "2See the second", 53.0, raised);
            holds(footnote_block(&year, "1", 498.0).unwrap(), &year, 0..2);
        }
    }

    #[test]
    fn a_footnote_takes_in_its_lines_up_to_the_next_one() {
        let text = "a line of the text of the page, which has most of its letters";
        let page = [
            piece(text, [50.0, 389.0], 440.0, 11.0),
            piece(text, [50.0, 389.0], 454.0, 11.0),
            piece(text, [50.0, 389.0], 468.0, 11.0),
            piece("4Diophantus wrote the Arithmetica, a treatise in", [70.0, 389.0], 497.0, 9.0),
            piece("5 or more volumes, of which some have survived.", [53.0, 371.0], 508.0, 9.0),
            piece("5In the first edition we noted that the theorem", [70.0, 389.0], 519.0, 9.0),
            piece("was a conjecture.", [53.0, 150.0], 530.0, 9.0),
            piece("15", [378.0, 389.0], 548.0, 9.0),
        ];
        // The links point a little above the footnotes, so the second one's is at the end of the first.
        holds(footnote_block(&page, "4", 494.0).unwrap(), &page, 3..5);
        holds(footnote_block(&page, "5", 516.0).unwrap(), &page, 5..7);
        assert_eq!(footnote_block(&page, "6", 516.0), None);
    }

    #[test]
    fn an_equation_takes_in_all_its_pieces_and_no_line_of_text() {
        let page = [
            piece("than q, so we obtain the fundamental lower bound", [50.0, 336.0], 82.0, 14.0),
            piece("1", [102.0, 106.0], 91.0, 8.0),
            piece("(5.7)", [368.0, 389.0], 116.0, 10.0),
            // A fraction's parts and its exponents.
            piece("p1 p2", [192.0, 268.0], 101.0, 10.0),
            piece("F(t) q1 , q2 ≥ q", [159.0, 286.0], 114.0, 14.0),
            piece("if n is even", [295.0, 345.0], 117.0, 10.0),
            piece("1", [253.0, 257.0], 133.0, 8.0),
            piece("To find a bound from above, we turn to the theorem and", [69.0, 389.0], 143.0, 10.0),
            piece("then to the lemma, which is the other half of the proof", [50.0, 389.0], 155.0, 10.0),
            piece("and which is all that is left to prove for this theorem", [50.0, 389.0], 167.0, 10.0),
        ];
        holds(equation_block(&page, &page[2]), &page, 3..7);
    }

    #[test]
    fn an_equation_of_many_rows_reaches_up_to_the_text_below_the_numbered_one_before() {
        let page = [
            piece("a + b", [160.0, 250.0], 100.0, 10.0),
            piece("(1)", [375.0, 389.0], 100.0, 10.0),
            piece("To find a bound from above, we turn to the theorem and", [50.0, 389.0], 116.0, 10.0),
            piece("quence 1, 1, 1, . . . , i.e.,", [50.0, 160.0], 128.0, 10.0),
            piece("F(t) ≤ c + d", [60.0, 250.0], 140.0, 14.0),
            piece("≤ c + e", [130.0, 250.0], 158.0, 14.0),
            piece("≤ c + f", [130.0, 250.0], 176.0, 14.0),
            piece("≤ 1", [130.0, 250.0], 194.0, 14.0),
            piece("(2)", [375.0, 389.0], 196.0, 10.0),
        ];
        holds(equation_block(&page, &page[8]), &page, 4..8);
    }

    #[test]
    fn an_equation_leaves_out_a_fraction_at_the_end_of_the_text_above() {
        let page = [
            piece("the theorem holds for every rational number", [50.0, 366.0], 400.0, 10.0),
            piece("p", [369.0, 375.0], 393.0, 10.0),
            piece("q,", [369.0, 378.0], 409.0, 10.0),
            piece("x + 1", [200.0, 260.0], 423.0, 10.0),
            piece("y + 2", [200.0, 260.0], 436.0, 10.0),
            piece("(3)", [375.0, 389.0], 430.0, 10.0),
            piece("a line of the text below, which is as wide as the column", [50.0, 389.0], 460.0, 10.0),
            piece("and another line of it, which is as wide as the column", [50.0, 389.0], 472.0, 10.0),
        ];
        let all = equation_block(&page, &page[5]);
        assert!(page[3..5].iter().all(|p| contains(&all, p)) && ![0, 1, 2, 5].iter().any(|i| contains(&all, &page[*i])), "{all:?}");
    }

    #[test]
    fn a_line_of_an_equation_with_a_symbol_for_a_number_stands_for_all_of_it() {
        let page = [
            piece("finitely many numbers p/q satisfying the inequality", [50.0, 314.0], 509.0, 10.0),
            piece("∣p − β∣ ≤ C", [189.0, 249.0], 529.0, 12.0),
            piece("q", [194.0, 199.0], 542.0, 10.0),
            piece("(∗)", [375.0, 389.0], 538.0, 10.0),
            piece("Comparing the two, we do not seem to have learned anything", [50.0, 389.0], 567.0, 10.0),
        ];
        holds(block_at(&page, &page[1]), &page, 1..3);
        // What looks like a number can be the limits of an integral instead.
        let limits = [page[0].clone(), page[1].clone(), Piece { text: "(0,t)".to_owned(), ..page[3].clone() }, page[4].clone()];
        holds(block_at(&limits, &limits[1]), &limits, 1..3);
        // The text above it is not part of it.
        holds(block_at(&page, &page[0]), &page, 0..1);
    }

    #[test]
    fn an_equation_leaves_out_the_next_numbered_one_and_the_column_beside_it() {
        let text = "a line of the text of this paper, set in a column";
        let page = [
            piece("a + b", [360.0, 420.0], 100.0, 10.0),
            piece("(1)", [535.0, 550.0], 100.0, 10.0),
            piece("c + d", [360.0, 420.0], 114.0, 10.0),
            piece("(2)", [535.0, 550.0], 114.0, 10.0),
            piece(text, [310.0, 550.0], 130.0, 10.0),
            piece(text, [310.0, 550.0], 142.0, 10.0),
            piece("x = 1", [100.0, 160.0], 114.0, 10.0),
            piece(text, [50.0, 290.0], 100.0, 10.0),
        ];
        holds(equation_block(&page, &page[1]), &page, 0..1);
        holds(equation_block(&page, &page[3]), &page, 2..3);
        // Nor does it take in the other column where the text is ragged, so that none of its lines ends where the number does.
        let ragged = [
            piece("a + b", [360.0, 420.0], 100.0, 10.0),
            piece("(1)", [535.0, 550.0], 100.0, 10.0),
            piece(text, [310.0, 541.0], 130.0, 10.0),
            piece(text, [310.0, 544.0], 142.0, 10.0),
            piece(text, [50.0, 280.0], 100.0, 10.0),
        ];
        holds(equation_block(&ragged, &ragged[1]), &ragged, 0..1);
    }

    #[test]
    fn a_number_is_found_where_a_link_points_or_at_the_top_of_the_next_page() {
        let wide = [50.0, 400.0];
        let here = [
            piece("2.16 Lemma. Another one.", wide, 100.0, 10.0),
            piece("2.17 shows the same again.", wide, 560.0, 10.0),
            piece("The last line of the page.", wide, 600.0, 10.0),
        ];
        let next = [
            piece("Sec. 2", [50.0, 80.0], 30.0, 10.0),
            piece("Made Up", [180.0, 250.0], 30.0, 10.0),
            piece("12", [380.0, 400.0], 30.0, 10.0),
            piece("2.17 Theorem. This is it.", wide, 60.0, 10.0),
            piece("2.18 Remark. So is this.", wide, 80.0, 10.0),
        ];
        assert!(numbered_near(&here, "2.16", 85.0).is_some_and(|all| contains(&all, &here[0])));
        assert!(numbered_near(&here, "2.16", 300.0).is_none(), "too far off");
        assert!(numbered_near(&here, "2.17", 562.0).is_none(), "a sentence");
        assert!(numbered_after(&here, &next, "2.17", 602.0).is_some_and(|all| contains(&all, &next[3])));
        assert!(numbered_after(&here, &next, "2.17", 50.0).is_none(), "the link is not to the foot of the page");
        // A heading over a statement with the same number is not what a link to the statement names.
        let named = [piece("1.2 Main results", wide, 100.0, 10.0), piece("Conjecture 1.2. Every one is.", wide, 120.0, 10.0)];
        assert!(numbered_near(&named, "1.2", 118.0).is_none());
        assert!(numbered_near(&named[..1], "1.2", 118.0).is_some());
        // Nor is a running header its heading.
        let headed = [piece("2.17. MADE UP", wide, 30.0, 10.0), piece("2.17 Made Up", wide, 60.0, 10.0)];
        assert!(numbered_after(&here, &headed, "2.17", 602.0).is_some_and(|all| contains(&all, &headed[1])));
        assert!(numbered_after(&here, &next, "2.18", 602.0).is_none(), "not what the next page starts with");
    }
}
