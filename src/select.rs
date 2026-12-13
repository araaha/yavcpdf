//! What a text selection covers: the glyphs between its two ends as the page shows them, row by row, where reading order would
//! wander off (a table read column by column, a caption read in the middle of it); reading order everywhere else.

use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use crate::text::{PageText, TextGlyph};

use crate::app::Selection;

/// Two lines share a row when they overlap vertically by this fraction of the shorter one's height: a fraction's numerator and
/// denominator share the row of the cells beside them, the lines of a paragraph, apart by their leading, do not.
const ROW_OVERLAP: f32 = 0.3;
/// Columns of running text are looked for this many line heights above and below the selection, so that a selection of one or
/// two lines still sees them.
const GUTTER_ROWS: f32 = 4.0;
/// A gutter between columns is at least this many line heights wide: word gaps are narrower, and do not line up across lines.
const GUTTER_WIDTH: f32 = 1.0;
/// Beside a line, a gutter can be as narrow as this many line heights, as the one between a figure set into a paragraph and the
/// paragraph is: a strip no line crosses for `GUTTER_ROWS` above and below, with running text beside it, is no gap between words.
const NARROW_GUTTER: f32 = 0.6;
/// How many lines in a row, from the top, `page_gutters` looks at together for the places a gutter may be.
const GUTTER_WINDOW: usize = 8;
/// A column of running text has at least this many lines beside a gutter...
const COLUMN_LINES: usize = 3;
/// ...at least this many line heights wide...
const COLUMN_EMS: f32 = 8.0;
/// ...most of them starting, and most of them ending, within this fraction of its width from its edges.
const COLUMN_RAG: f32 = 0.2;
/// A line spans columns only across lines narrower than this fraction of its own width.
const SPANNED_SHARE: f32 = 0.75;
/// `j` and `k` take the rows within this many line heights of the nearest one as one row, and pick from it the line nearest the
/// caret's column: a label beside a fraction is on the fraction's row.
const NEXT_ROW: f32 = 0.8;
/// `j` and `k` look no further than this many line heights from the caret's line: beyond that they leave it to reading order, which
/// carries on into the next column or page, rather than jump over a column's end to a footer or a header.
const NEAR_LINES: f32 = 2.0;
/// A line with a cell beside it (in a table's row) is a row of a table: `j` and `k` look this many line heights from it, for a
/// row above or below that has several lines, or room, rather than leave a table's row to reading order, which may go back.
const TABLE_LINES: f32 = 6.0;
/// Lines are cells of one column of a table when they share this much of the width of the narrower.
const COLUMN_SHARE: f32 = 0.5;
/// A line is a superscript, subscript or limit of another when it is shorter than this fraction of its height...
const SCRIPT_HEIGHT: f32 = 0.75;
/// ...and it overlaps its base by this fraction of its own height at least: a line that only touches the foot of another is below it.
const SCRIPT_OVERLAP: f32 = 0.2;
/// A line more than twice as tall as wide and more than this many times as tall as another is turned (a plot's axis label) next to it:
/// it is no base of a script and no cell beside the line.
const TURNED_BASE: f32 = 2.5;
/// A line carries on the line above it, as a cell that wraps does, when it starts under it, no further right than this many line
/// heights from its start, and no more than this fraction of its height below the foot of it: the lines of a paragraph, apart by
/// their leading, and the rows of a table, are further apart than lines wrapped in a cell. A line of several cells (it has gaps
/// as wide as those between cells) may be carried on under any of them.
const WRAP_INDENT: f32 = 3.0;
const WRAP_GAP: f32 = 0.1;
/// Glyphs this many line heights apart on a line are in different cells (a label and what it labels): a word gap is about a third
/// of one, and a justified line spreads them a little.
const CELL_GAP: f32 = 1.0;
/// The parts of a stack are centred within this many line heights of one another.
const STACK_CENTRE: f32 = 0.5;
/// A cell wraps onto at most this many lines under its first.
const WRAP_LINES: usize = 6;
/// A row lies level with the top of a turned label when its bottom is no more than this many line heights below it.
const HEADER_SLACK: f32 = 0.25;
/// How many line heights above the top of a turned label a row may start and still be read before it.
const HEADER_ABOVE: f32 = 3.0;
/// A label spanning rows has the row above its first of them in its group when that reaches this fraction of its height up to it...
const LABEL_SLACK: f32 = 0.25;
/// ...or, when the rows beside it are together taller than this many times its height (a cell that wraps: the label is not
/// centred on its group, but stands beside part of it), the rows above that follow on from the group with a gap of less than their own height.
const LABEL_TALL: f32 = 1.5;
/// A label spanning rows is at most this many line heights left of them.
const LABEL_REACH: f32 = 8.0;
/// How high a gap across a page is, in line heights, to part blocks of text above and below it: more than a paragraph's leading.
const BLOCK_GAP: f32 = 1.0;
/// A gap between two rows of text this many line heights high, or higher, is a break between paragraphs (see `paragraph_start`).
const PARAGRAPH_GAP: f32 = 0.4;
/// The narrowest gap, in line heights, between two pieces of text as wide as a column that keeps them apart (see `split_beside`).
const BESIDE_GAP: f32 = 0.5;
/// A line starts a paragraph when it is indented this many line heights more than the line above it, or in a font this much larger.
const PARAGRAPH_INDENT: f32 = 0.5;
const HEADING_SIZE: f32 = 1.1;
/// A line narrower than this many line heights is a label, not a line of running text.
const LABEL_EMS: f32 = 12.0;
/// How far, in line heights, a line must reach past a divider on both sides to end it.
const DIVIDER_REACH: f32 = 3.0;
/// A figure that a paragraph wraps round to its end, with no wider text below, is at most this fraction of the width of the text.
const SIDE_FIGURE: f32 = 0.75;

/// The glyphs of one page a selection covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// A run of reading order.
    Range(Range<usize>),
    /// Glyphs picked by rows on the page, in ascending order, when reading order between the ends strays from them.
    Rows(Vec<usize>),
    /// Rows picked from a selection that began in the float of `Page::floats` (a figure the paragraph wraps round), which is read
    /// before the paragraph: the glyphs, and the float whose own text is copied first.
    Wrapped(Vec<usize>, usize),
}

impl Part {
    /// The rows `between_with` picked, as a part.
    pub fn picked(rows: Vec<usize>, wrapped: Option<usize>) -> Self {
        match wrapped {
            Some(pair) => Self::Wrapped(rows, pair),
            None => Self::Rows(rows),
        }
    }

    /// The rectangles that show it, one per run of a line of `page`: a run stops where the text gives one line but the page has two
    /// (a paragraph and the caption beside it, see `lines`), so that no rectangle reaches across the gutter between them.
    pub fn rects(&self, text: &PageText, page: &Page) -> Vec<[f32; 4]> {
        match self {
            Self::Range(range) => line_runs(text, page, range.clone()),
            Self::Rows(glyphs) | Self::Wrapped(glyphs, _) => line_runs(text, page, glyphs.iter().copied()),
        }
    }

    /// Its glyphs, in ascending order.
    pub fn glyphs(&self) -> Vec<usize> {
        match self {
            Self::Range(range) => range.clone().collect(),
            Self::Rows(glyphs) | Self::Wrapped(glyphs, _) => glyphs.clone(),
        }
    }

    /// The range of glyph indexes it lies in.
    pub fn span(&self) -> Range<usize> {
        match self {
            Self::Range(range) => range.clone(),
            Self::Rows(glyphs) | Self::Wrapped(glyphs, _) => glyphs.first().copied().unwrap_or(0)..glyphs.last().map_or(0, |l| l + 1),
        }
    }

    /// The text with only its glyphs left in it: the others have no text, so reading the text's lines reads this part alone.
    pub fn masked(&self, text: &PageText) -> PageText {
        let mut masked = text.clone();
        if let Self::Rows(glyphs) | Self::Wrapped(glyphs, _) = self {
            let keep: std::collections::HashSet<usize> = glyphs.iter().copied().collect();
            for (i, g) in masked.glyphs.iter_mut().enumerate() {
                if !keep.contains(&i) {
                    g.text = Default::default();
                }
            }
        }
        masked
    }

    /// Whether it is laid out as a table (see `is_table`): the text of its rows is a table's, and not running text.
    pub fn is_table(&self, text: &PageText) -> bool {
        matches!(self, Self::Rows(glyphs) | Self::Wrapped(glyphs, _) if is_table(text, glyphs))
    }

    /// Its text: reading order with its line breaks, or by rows with a tab between the cells of one (see `row_text`).
    pub fn text(&self, text: &PageText, page: &Page) -> String {
        match self {
            Self::Range(range) => text.text_of(range.clone()),
            Self::Rows(glyphs) => row_text(text, page, glyphs),
            Self::Wrapped(glyphs, pair) => row_text_with(text, page, glyphs, Some(*pair)),
        }
    }
}

/// One rectangle per run of consecutive glyphs of `glyphs` (ascending) on one line of `page`.
fn line_runs(text: &PageText, page: &Page, glyphs: impl IntoIterator<Item = usize>) -> Vec<[f32; 4]> {
    let mut out: Vec<(Option<usize>, usize, [f32; 4])> = Vec::new();
    for i in glyphs {
        let Some(g) = text.glyphs.get(i) else { break };
        let line = line_of(&page.lines, i);
        match out.last_mut() {
            Some((l, last, r)) if *l == line && last.checked_add(1) == Some(i) => {
                *last = i;
                *r = union(*r, g.rect);
            }
            _ => out.push((line, i, g.rect)),
        }
    }
    out.into_iter().map(|(_, _, r)| r).collect()
}

/// A line of the page text: its first and last glyph and the box of its ink (blank glyphs left out, unless it has nothing else).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub first: usize,
    pub last: usize,
    pub rect: [f32; 4],
    /// The gaps in it as wide as those between cells (see `CELL_GAP`): a line that is one cell has none.
    pub gaps: usize,
    /// Most of its glyphs are letters: words, not the numbers of a table or a plot.
    pub words: bool,
}

impl Line {
    fn centre_y(&self) -> f32 {
        (self.rect[1] + self.rect[3]) / 2.0
    }

    pub fn height(&self) -> f32 {
        (self.rect[3] - self.rect[1]).max(0.1)
    }

    fn contains(&self, glyph: usize) -> bool {
        (self.first..=self.last).contains(&glyph)
    }
}

/// The lines of `text` in reading order. A line's glyphs are consecutive.
pub fn lines(text: &PageText) -> Vec<Line> {
    let mut whole = Vec::new();
    let mut i = 0;
    while let Some((first, last)) = text.line_at(i) {
        push_line(text, first, last, &mut whole);
        i = last + 1;
    }
    let mut out = Vec::with_capacity(whole.len());
    for line in &whole {
        for (first, last) in split_beside(text, line, &whole, &out) {
            if (first, last) == (line.first, line.last) {
                out.push(*line);
            } else {
                push_line(text, first, last, &mut out);
            }
        }
    }
    out
}

/// The parts of `line`: split where a gap at least `BESIDE_GAP` line heights wide has text as wide as a column of text
/// (`COLUMN_EMS`) on both sides, and another of `lines`, or of the lines `split` from them so far, near it ends or starts where the
/// gap does: a paragraph and the caption beside it that the text gives as one line. The cells of a table are narrower, and its rows stay whole.
fn split_beside(text: &PageText, line: &Line, lines: &[Line], split: &[Line]) -> Vec<(usize, usize)> {
    let height = line.height();
    if line.rect[2] - line.rect[0] < 2.0 * height * COLUMN_EMS {
        return vec![(line.first, line.last)];
    }
    let inked: Vec<usize> = (line.first..=line.last).filter(|&g| !text.glyphs[g].text.trim().is_empty()).collect();
    let near: Vec<&Line> =
        lines.iter().chain(split).filter(|o| o != &line && (o.centre_y() - line.centre_y()).abs() <= height * NEAR_LINES * 2.0).collect();
    let edge = |x: f32, side: usize| near.iter().any(|o| (o.rect[side] - x).abs() <= height * LABEL_SLACK);
    let wide = |x0: f32, x1: f32| x1 - x0 >= height * COLUMN_EMS;
    // Wider than the line's gaps between words, twice over.
    let mut words: Vec<f32> =
        inked.windows(2).map(|w| text.glyphs[w[1]].rect[0] - text.glyphs[w[0]].rect[2]).filter(|&g| g > height * WRAP_GAP).collect();
    words.sort_by(f32::total_cmp);
    let narrowest = (height * BESIDE_GAP).max(words.get(words.len() / 2).map_or(0.0, |g| 2.0 * g));
    let mut parts = Vec::new();
    let (mut from, mut from_x) = (line.first, line.rect[0]);
    for w in inked.windows(2) {
        let (l, r) = (&text.glyphs[w[0]].rect, &text.glyphs[w[1]].rect);
        if r[0] - l[2] >= narrowest && wide(from_x, l[2]) && wide(r[0], line.rect[2]) && (edge(l[2], 2) || edge(r[0], 0)) {
            parts.push((from, w[1] - 1));
            (from, from_x) = (w[1], r[0]);
        }
    }
    parts.push((from, line.last));
    parts
}

fn push_line(text: &PageText, first: usize, last: usize, out: &mut Vec<Line>) {
    {
        let glyphs = &text.glyphs[first..=last];
        let inked = glyphs.iter().filter(|g| !g.text.trim().is_empty()).map(|g| g.rect).reduce(union);
        if let Some(rect) = inked.or_else(|| glyphs.iter().map(|g| g.rect).reduce(union)) {
            let height = (rect[3] - rect[1]).max(0.1);
            let inked: Vec<&TextGlyph> = glyphs.iter().filter(|g| !g.text.trim().is_empty()).collect();
            let gaps = inked.windows(2).filter(|w| w[1].rect[0] - w[0].rect[2] >= CELL_GAP * height).count();
            let letters = inked.iter().filter(|g| g.text.chars().all(char::is_alphabetic)).count();
            out.push(Line { first, last, rect, gaps, words: letters * 4 >= inked.len() * 3 });
        }
    }
}

/// The index in `lines` of the line glyph `i` is on.
pub fn line_of(lines: &[Line], i: usize) -> Option<usize> {
    let k = lines.partition_point(|l| l.last < i);
    lines.get(k).filter(|l| l.contains(i)).map(|_| k)
}

/// The lines of `text` as rows see them: each line that carries on the line above it (see `wrap_heads`) with the box of the whole
/// cell, so that a wrapped cell is on the rows of the cells beside it, and not a row of its own.
fn row_lines(text: &PageText) -> Vec<Line> {
    let mut lines = lines(text);
    let heads = wrap_heads(&lines);
    let mut boxes: Vec<[f32; 4]> = lines.iter().map(|l| l.rect).collect();
    for (k, &head) in heads.iter().enumerate() {
        boxes[head] = union(boxes[head], lines[k].rect);
    }
    for (k, &head) in heads.iter().enumerate() {
        lines[k].rect = boxes[head];
    }
    lines
}

/// For each line, the first line of the cell it belongs to: the line itself, or the line above that it carries on, as a cell that
/// wraps does (see `WRAP_GAP`), and that one's own in turn.
fn wrap_heads(lines: &[Line]) -> Vec<usize> {
    heads_of(lines, &wrap_parents(lines))
}

/// For each line, the line above that it carries on (see `wrap_heads`), or a stack's upper part, if any.
fn wrap_parents(lines: &[Line]) -> Vec<Option<usize>> {
    let above = |k: usize| -> Option<usize> {
        let e = &lines[k];
        let h = e.height();
        if is_script(lines, k) {
            return None;
        }
        lines
            .iter()
            .enumerate()
            .filter(|(m, p)| {
                *m != k
                    && p.centre_y() < e.centre_y()
                    && e.rect[1] - p.rect[3] <= h * WRAP_GAP
                    && !same_row(&p.rect, &e.rect)
                    && ((e.rect[0] >= p.rect[0] - h
                        && (e.rect[0] <= p.rect[0] + h * WRAP_INDENT || (p.gaps > 0 && e.rect[0] < p.rect[2]))
                        && e.rect[2] <= p.rect[2] + h)
                        || stacked(p, e))
                    && h.min(p.height()) >= h.max(p.height()) * SCRIPT_HEIGHT
            })
            .max_by(|a, b| a.1.rect[3].total_cmp(&b.1.rect[3]))
            .map(|(m, _)| m)
    };
    (0..lines.len()).map(above).collect()
}

/// For each line, the first line of its cell, given the line each carries on.
fn heads_of(lines: &[Line], direct: &[Option<usize>]) -> Vec<usize> {
    let mut beside: Vec<Option<bool>> = vec![None; lines.len()];
    (0..lines.len())
        .map(|k| {
            let mut head = k;
            // The lines above are higher on the page, so this ends; the bound is for a page that is not what it claims.
            for _ in 0..lines.len() {
                match direct[head] {
                    Some(m) => head = m,
                    None => break,
                }
            }
            // A cell that wraps has others beside its first line: a paragraph does not.
            if head != k && *beside[head].get_or_insert_with(|| has_cell_beside(lines, head)) { head } else { k }
        })
        .collect()
}

/// Whether `under` is the lower part of a stack with `over`: one of them short, centred on one another, as a fraction's numerator and
/// denominator are, and not as a cell's wrapped lines are, which start at its left.
fn stacked(over: &Line, under: &Line) -> bool {
    let h = under.height();
    let narrow = (over.rect[2] - over.rect[0]).min(under.rect[2] - under.rect[0]);
    let centre = |l: &Line| (l.rect[0] + l.rect[2]) / 2.0;
    narrow < h * SHORT_LINE && (centre(over) - centre(under)).abs() <= h * STACK_CENTRE
}

/// Whether line `k` has a cell beside it: a line on its row, clear of it, that is cells itself (it has gaps as wide as those between
/// cells) or is in the same column of running text. The lines of a paragraph, where leading is tight, are wrapped by the page and
/// not by a cell: nothing is beside them, or only the lines of the next column.
fn has_cell_beside(lines: &[Line], k: usize) -> bool {
    let line = &lines[k];
    let beside: Vec<&Line> = lines
        .iter()
        .enumerate()
        .filter(|(m, o)| {
            *m != k
                && same_row(&o.rect, &line.rect)
                && overlap(o.rect, line.rect) <= 0.0
                && !is_script(lines, *m)
                && !is_turned_for(o, line)
                && !text_beside_labels(o, line, lines)
        })
        .map(|(_, o)| o)
        .collect();
    if beside.iter().any(|o| o.gaps > 0) {
        return true;
    }
    if beside.is_empty() {
        return false;
    }
    let reach = line.height() * GUTTER_ROWS;
    let columns = column_gutters(lines, line.rect[1] - reach, line.rect[3] + reach, line.height());
    let column_of = |l: &Line| columns.iter().filter(|g| g.1 <= (l.rect[0] + l.rect[2]) / 2.0).count();
    beside.iter().any(|o| column_of(o) == column_of(line))
}

/// The lines of a page as visual motion sees them: the lines, the same with the boxes of whole cells (see `row_lines`), and for each
/// line the first of its cell.
pub struct Page {
    pub lines: Vec<Line>,
    rows: Vec<Line>,
    heads: Vec<usize>,
    chains: Vec<Vec<usize>>,
    /// Every non-blank glyph is in exactly one of these, in the order the caret walks them: by blocks, then top to bottom (see
    /// `order_rows`, `place_labels`, `order_blocks`).
    pub sequence: Vec<Vec<usize>>,
    sequence_of: Vec<usize>,
    /// The figures that paragraphs wrap round (see `Float`).
    pub floats: Vec<Float>,
    /// The first glyph of each row that is the label of a group of rows (see `label_order`).
    labels: Vec<usize>,
    /// Where blocks of text stand side by side (see `Divider`).
    dividers: Vec<Divider>,
    /// The gutters that run down the page (see `page_gutters`).
    gutters: Vec<Gutter>,
}

/// A figure that a paragraph wraps round: the paragraph's lines, beside it and below it, then the figure's own text (its plot and
/// its caption) follow one another in `Page::sequence`, as ranges of it. A selection that began in the figure reads it before the
/// paragraph (see `Page::flip_of`), the others the paragraph first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Float {
    pub paragraph: Range<usize>,
    pub text: Range<usize>,
}

/// The columns of running text around a row, and the lines that run across them (see `column_gutters`, `spanning_lines`).
struct Columns {
    gutters: Vec<(f32, f32)>,
    spanning: Vec<Line>,
}

impl Columns {
    /// The columns among `lines` within `GUTTER_ROWS` line heights (of `reach`) of `rect`, with gutters `height` wide at least, and
    /// the gutters of the page (`page`) that run alongside `rect`.
    fn around(lines: &[Line], page: &[Gutter], rect: [f32; 4], reach: f32, height: f32) -> Self {
        let reach = reach * GUTTER_ROWS;
        let mut gutters = column_gutters(lines, rect[1] - reach, rect[3] + reach, height);
        let beside: Vec<&Gutter> = page.iter().filter(|g| g.top <= rect[1] && rect[3] <= g.bottom).collect();
        // The gutter of the page is the part of the gap that no line crosses along the whole strip, which may be narrower than the local gap
        // but does not take in the start of an indented line beside it.
        gutters.retain(|o| !beside.iter().any(|g| o.0 < g.right && g.left < o.1));
        gutters.extend(beside.iter().map(|g| (g.left, g.right)));
        gutters.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut spanning = spanning_lines(lines, rect[1] - reach, rect[3] + reach, height);
        spanning.retain(|l| gutters.iter().any(|g| l.rect[0] < g.0 && l.rect[2] > g.1));
        Self { gutters, spanning }
    }

    fn column_of(&self, x: f32) -> usize {
        self.gutters.iter().filter(|g| g.1 <= x).count()
    }

    fn spans(&self, line: &Line) -> bool {
        self.spanning.contains(line)
    }
}

impl Page {
    pub fn new(text: &PageText) -> Self {
        let lines = lines(text);
        let heads = wrap_heads(&lines);
        let rows = row_lines(text);
        let dividers = dividers(&lines);
        let gutters = page_gutters(&rows);
        let mut chains = vec![Vec::new(); lines.len()];
        for (m, &h) in heads.iter().enumerate() {
            chains[h].push(m);
        }
        let mut page = Self {
            lines,
            rows,
            heads,
            chains,
            sequence: Vec::new(),
            sequence_of: vec![usize::MAX; text.glyphs.len()],
            floats: Vec::new(),
            labels: Vec::new(),
            dividers,
            gutters,
        };
        for i in 0..text.glyphs.len() {
            if page.sequence_of[i] != usize::MAX || text.glyphs[i].text.trim().is_empty() {
                continue;
            }
            let mut row = page.row(text, i);
            row.retain(|&g| page.sequence_of[g] == usize::MAX);
            if !row.contains(&i) {
                row.insert(0, i);
            }
            for &g in &row {
                page.sequence_of[g] = page.sequence.len();
            }
            page.sequence.push(row);
        }
        page.order_rows(text);
        page.place_labels(text);
        page.order_blocks(text);
        page
    }

    /// Puts the rows in the order of the blocks of the page (see `block_order`), so that text beside other text, as a paragraph
    /// beside a caption or the panels of a figure, is passed to its end before the text beside it.
    fn order_blocks(&mut self, text: &PageText) {
        let boxes: Vec<[f32; 4]> =
            self.sequence.iter().map(|row| row.iter().map(|&g| text.glyphs[g].rect).reduce(union).unwrap_or_default()).collect();
        let mut heights: Vec<f32> = self.lines.iter().map(Line::height).collect();
        heights.sort_by(f32::total_cmp);
        let Some(&height) = heights.get(heights.len() / 2) else { return };
        let mut found = Vec::new();
        let sizes: Vec<f32> = self.sequence.iter().map(|row| row.iter().map(|&g| em_size(&text.glyphs[g])).fold(0.0, f32::max)).collect();
        let order = block_order_with(&boxes, &sizes, by_dividers(&boxes, &self.dividers), height, &mut found, &self.dividers);
        let place = |ids: &[usize]| {
            order.iter().enumerate().filter(|(_, r)| ids.contains(r)).map(|(k, _)| k).fold((usize::MAX, 0), |(lo, hi), k| (lo.min(k), hi.max(k + 1)))
        };
        self.floats = found
            .iter()
            .map(|(paragraph, figure)| Float { paragraph: place(paragraph).0..place(paragraph).1, text: place(figure).0..place(figure).1 })
            .collect();
        if order.iter().enumerate().all(|(k, &r)| k == r) {
            return;
        }
        let mut sequence = Vec::with_capacity(order.len());
        for (k, &r) in order.iter().enumerate() {
            for &g in &self.sequence[r] {
                self.sequence_of[g] = k;
            }
            sequence.push(std::mem::take(&mut self.sequence[r]));
        }
        self.sequence = sequence;
    }

    /// Puts the labels that span rows where the table has them (see `label_order`), and notes them in `labels`.
    fn place_labels(&mut self, text: &PageText) {
        let boxes: Vec<[f32; 4]> =
            self.sequence.iter().map(|row| row.iter().map(|&g| text.glyphs[g].rect).reduce(union).unwrap_or_default()).collect();
        let mut columns: Vec<Option<Columns>> = (0..boxes.len()).map(|_| None).collect();
        let (order, grouped) = label_order(&boxes, |label, row| {
            let columns = columns[label].get_or_insert_with(|| {
                let b = boxes[label];
                let height = (b[3] - b[1]).max(0.1);
                Columns::around(&self.rows, &self.gutters, b, height, height)
            });
            let x = |b: &[f32; 4]| (b[0] + b[2]) / 2.0;
            columns.column_of(x(&boxes[label])) == columns.column_of(x(&boxes[row]))
        });
        self.labels = grouped.iter().filter_map(|&r| self.sequence[r].first().copied()).collect();
        if order.iter().enumerate().all(|(k, &r)| k == r) {
            return;
        }
        let mut sequence = Vec::with_capacity(order.len());
        for (k, &r) in order.iter().enumerate() {
            for &g in &self.sequence[r] {
                self.sequence_of[g] = k;
            }
            sequence.push(std::mem::take(&mut self.sequence[r]));
        }
        self.sequence = sequence;
    }

    /// Puts a row that reading order lists too late where the page has it: a label in the middle of a table that the text layer
    /// reads after the table's caption, or a column of cells that it reads after the one beside it. A row moves up past the rows
    /// before it that lie below it, to just above the topmost of them in its column of running text.
    fn order_rows(&mut self, text: &PageText) {
        let boxes: Vec<[f32; 4]> =
            self.sequence.iter().map(|row| row.iter().map(|&g| text.glyphs[g].rect).reduce(union).unwrap_or_default()).collect();
        let centre = |b: &[f32; 4]| (b[1] + b[3]) / 2.0;
        let mut order: Vec<usize> = Vec::with_capacity(boxes.len());
        for r in 0..boxes.len() {
            let mut at = order.len();
            let mut columns: Option<Columns> = None;
            let mut lands = at;
            while at > 0 {
                let p = order[at - 1];
                if !(centre(&boxes[r]) < centre(&boxes[p]) && !same_row(&boxes[r], &boxes[p])) {
                    break;
                }
                at -= 1;
                if self.same_region(&mut columns, text, &boxes[r], r, p) {
                    lands = at;
                }
            }
            order.insert(lands, r);
        }
        if order.iter().enumerate().all(|(k, &r)| k == r) {
            return;
        }
        let mut sequence = Vec::with_capacity(order.len());
        for (k, &r) in order.iter().enumerate() {
            for &g in &self.sequence[r] {
                self.sequence_of[g] = k;
            }
            sequence.push(std::mem::take(&mut self.sequence[r]));
        }
        self.sequence = sequence;
    }

    /// Whether rows `r` (box `rect`) and `p` of `sequence` are in one column of running text, or one runs across the columns.
    fn same_region(&self, columns: &mut Option<Columns>, text: &PageText, rect: &[f32; 4], r: usize, p: usize) -> bool {
        let columns = columns
            .get_or_insert_with(|| Columns::around(&self.rows, &self.gutters, *rect, (rect[3] - rect[1]).max(0.1), (rect[3] - rect[1]).max(0.1)));
        let (Some(&first_r), Some(&first_p)) = (self.sequence[r].first(), self.sequence[p].first()) else { return false };
        let line = |g: usize| line_of(&self.lines, g).map(|k| &self.rows[k]);
        let spans = |g: usize| line(g).is_some_and(|l| columns.spans(l));
        spans(first_r) || spans(first_p) || columns.column_of(centre_x(&text.glyphs[first_r])) == columns.column_of(centre_x(&text.glyphs[first_p]))
    }

    /// `line_beside` for the lines of this page, with its rows, among the lines `keep` accepts.
    pub fn line_beside(&self, from: usize, down: bool, x: f32, keep: &dyn Fn(usize) -> bool) -> Option<usize> {
        line_beside_in(&self.lines, &self.rows, from, down, x, keep)
    }

    /// Whether lines `a` and `b` stand in two columns of the page: a gutter of the page (see `page_gutters`) runs between them,
    /// alongside each.
    pub fn across_gutter(&self, a: usize, b: usize) -> bool {
        let (a, b) = (self.lines[a].rect, self.lines[b].rect);
        let (left, right) = if a[0] < b[0] { (a, b) } else { (b, a) };
        let between = |g: &&Gutter| left[2] <= g.left && g.right <= right[0];
        let alongside = |r: [f32; 4]| self.gutters.iter().filter(between).any(|g| g.top < r[3] && r[1] < g.bottom);
        alongside(a) && alongside(b)
    }

    /// Whether lines `a` and `b` are cells of one column of a table: both are rows of several cells (they have gaps in them), and
    /// they share at least half the width of the narrower. The walk reads a table's cells in an order that is not top to bottom (the
    /// labels, then the values), so `j` and `k` go between the lines of a column whatever their place in it.
    pub fn in_one_column(&self, a: usize, b: usize) -> bool {
        let (x, y) = (&self.lines[a], &self.lines[b]);
        let narrow = (x.rect[2] - x.rect[0]).min(y.rect[2] - y.rect[0]);
        overlap(x.rect, y.rect) >= narrow * COLUMN_SHARE && x.gaps > 0 && y.gaps > 0
    }

    /// The index in `sequence` of the row glyph `i` is in, or the nearest one before it when `i` is blank.
    pub fn sequence_at(&self, i: usize) -> Option<usize> {
        (0..=i.min(self.sequence_of.len().checked_sub(1)?)).rev().find_map(|g| Some(self.sequence_of[g]).filter(|&r| r != usize::MAX))
    }

    /// The float a selection that began at glyph `origin` reads its own text first: the one whose text holds the glyph.
    pub fn flip_of(&self, origin: usize) -> Option<usize> {
        let r = self.sequence_at(origin)?;
        self.floats.iter().position(|f| f.text.contains(&r))
    }

    /// Where row `r` of `sequence` is in the order the caret walks: `sequence`'s, but with the text of float `flip` before its
    /// paragraph. The two are next to one another there, so the walk is `sequence` with the two swapped.
    pub fn rank(&self, r: usize, flip: Option<usize>) -> usize {
        let Some(f) = flip.and_then(|k| self.floats.get(k)) else { return r };
        let (paragraph, text) = (f.paragraph.len(), f.text.len());
        if f.paragraph.contains(&r) {
            r + text
        } else if f.text.contains(&r) {
            r - paragraph
        } else {
            r
        }
    }

    /// The row of `sequence` at place `w` of the walk: `rank` the other way.
    fn unrank(&self, w: usize, flip: Option<usize>) -> usize {
        let Some(f) = flip.and_then(|k| self.floats.get(k)) else { return w };
        let (paragraph, text) = (f.paragraph.len(), f.text.len());
        if (f.paragraph.start..f.paragraph.start + text).contains(&w) {
            w + paragraph
        } else if (f.paragraph.start + text..f.text.end).contains(&w) {
            w - text
        } else {
            w
        }
    }

    /// The place in the walk where the unit of a paragraph and the float it wraps round, that holds the row at place `w`, goes
    /// from its first part to its second (the paragraph's text to the figure's, or the other way for a selection that began in the
    /// figure).
    pub fn seam(&self, w: usize, flip: Option<usize>) -> Option<usize> {
        let r = self.unrank(w, flip);
        let (k, f) = self.floats.iter().enumerate().find(|(_, f)| (f.paragraph.start..f.text.end).contains(&r))?;
        Some(f.paragraph.start + if flip == Some(k) { f.text.len() } else { f.paragraph.len() })
    }

    /// The row at place `w` of the walk (see `rank`).
    pub fn walk_row(&self, w: usize, flip: Option<usize>) -> Option<&Vec<usize>> {
        self.sequence.get(self.unrank(w, flip))
    }

    /// The place in the walk of the row glyph `i` is in, or the nearest one before it when `i` is blank.
    pub fn walk_at(&self, i: usize, flip: Option<usize>) -> Option<usize> {
        self.sequence_at(i).map(|r| self.rank(r, flip))
    }

    /// Where the caret passes glyph `i`: its place in the walk (see `rank`), its place in the row, and whether it is on the row (a
    /// blank is placed before the first glyph after it).
    fn position(&self, i: usize, flip: Option<usize>) -> Option<(usize, usize, bool)> {
        let r = self.sequence_at(i)?;
        let row = &self.sequence[r];
        let w = self.rank(r, flip);
        Some(match row.iter().position(|&g| g == i) {
            Some(at) => (w, at, true),
            None => (w, row.iter().position(|&g| g > i).unwrap_or(row.len()), false),
        })
    }

    /// Whether a divider stands between lines `a` and `b`: they are level with it, one on each side.
    fn apart(&self, a: usize, b: usize) -> bool {
        let (a, b) = (&self.lines[a], &self.lines[b]);
        self.dividers.iter().any(|d| d.holds(a) && d.holds(b) && d.left_of(a) != d.left_of(b))
    }

    /// Where line `l` goes on its row when it stands under part of another line of the row (see `on_row`), as a fraction's
    /// denominator does under a numerator that the text layer gives in the line beside it ("x = sin x" over "cos x"): the x of the
    /// last glyph (that `wanted` keeps) over it. Its middle is below that line's foot, which a subscript's is not, and the glyphs over
    /// it span half its width at least, which they do not over a root set low in a gap of the line ("f(x) = √(1 − 2 cos² x).").
    fn under_part_of(&self, text: &PageText, l: usize, on_row: &dyn Fn(usize) -> bool, wanted: &dyn Fn(usize) -> bool) -> Option<f32> {
        let line = &self.lines[l];
        let slack = line.height() * STACK_CENTRE;
        let over: Vec<[f32; 4]> = self
            .lines
            .iter()
            .enumerate()
            .filter(|&(o, over)| {
                o != l && over.rect[3] < line.centre_y() && over.rect[0] - slack <= line.rect[0] && line.rect[2] <= over.rect[2] + slack && on_row(o)
            })
            .flat_map(|(_, over)| over.first..=over.last)
            .filter(|&j| wanted(j))
            .map(|j| text.glyphs[j].rect)
            .filter(|r| (line.rect[0]..=line.rect[2]).contains(&((r[0] + r[2]) / 2.0)))
            .collect();
        let left = over.iter().map(|r| r[0]).min_by(f32::total_cmp)?;
        let right = over.iter().map(|r| r[2]).max_by(f32::total_cmp)?;
        (right - left >= (line.rect[2] - line.rect[0]) / 2.0).then(|| over.iter().map(|r| (r[0] + r[2]) / 2.0).fold(f32::MIN, f32::max))
    }

    /// The glyphs of the row glyph `i` is on, in the order the caret goes over them: left to right by position; a cell that wraps
    /// is one stop, its lines one after the other, and so is a line under part of another (see `under_part_of`), after it. A row
    /// stays in its column of running text. Blank glyphs are left out.
    pub fn row(&self, text: &PageText, i: usize) -> Vec<usize> {
        let Some(k) = line_of(&self.lines, i) else { return vec![i] };
        let row = self.rows[k];
        let columns = Columns::around(&self.rows, &self.gutters, row.rect, row.height(), row.height());
        let spans = |l: usize| columns.spans(&self.rows[l]);
        let caret_column = text.glyphs.get(i).map_or(0, |g| columns.column_of(centre_x(g)));
        // Whether the glyphs of line `l` may be on the row: a line is on it or not, whatever its glyphs.
        let on_row = |l: usize| {
            let (a, b) = (&self.lines[l], &self.lines[k]);
            same_row(&self.rows[l].rect, &row.rect)
                && spans(l) == spans(k)
                && !beside(a, b, &self.lines)
                && !self.apart(l, k)
                && !is_turned_for(a, b)
                && !is_turned_for(b, a)
                && !text_beside_labels(a, b, &self.lines)
        };
        let wanted = |j: usize| {
            let g = &text.glyphs[j];
            !g.text.trim().is_empty() && (spans(k) || columns.column_of(centre_x(g)) == caret_column)
        };
        let by_x = |glyphs: &mut Vec<usize>| glyphs.sort_by(|&a, &b| centre_x(&text.glyphs[a]).total_cmp(&centre_x(&text.glyphs[b])).then(a.cmp(&b)));
        let mut units: Vec<(f32, Vec<usize>)> = Vec::new();
        for (l, line) in self.lines.iter().enumerate() {
            if self.heads[l] != l {
                continue;
            }
            let chain = &self.chains[l];
            if chain.len() > 1 {
                let mut block = Vec::new();
                let mut members: Vec<usize> = chain.iter().copied().filter(|&m| on_row(m)).collect();
                members.sort_by(|&a, &b| self.lines[a].rect[1].total_cmp(&self.lines[b].rect[1]));
                for m in members {
                    let mut glyphs: Vec<usize> = (self.lines[m].first..=self.lines[m].last).filter(|&j| wanted(j)).collect();
                    by_x(&mut glyphs);
                    block.extend(glyphs);
                }
                if !block.is_empty() {
                    units.push((line.rect[0], block));
                }
            } else if on_row(l) && text.glyphs.get(line.first).is_some_and(|g| !left_to_right(g)) {
                // A turned line is one stop, its glyphs in the order of the text layer: sorted by x, a label set a little askew reverses.
                let glyphs: Vec<usize> = (line.first..=line.last).filter(|&j| wanted(j)).collect();
                if !glyphs.is_empty() {
                    units.push(((line.rect[0] + line.rect[2]) / 2.0, glyphs));
                }
            } else if on_row(l) {
                let glyphs = (line.first..=line.last).filter(|&j| wanted(j));
                match self.under_part_of(text, l, &on_row, &wanted) {
                    // After the glyphs over it, as one stop, so that they are not interleaved.
                    Some(after) => {
                        let mut glyphs: Vec<usize> = glyphs.collect();
                        by_x(&mut glyphs);
                        if !glyphs.is_empty() {
                            units.push((after.next_up(), glyphs));
                        }
                    }
                    None => units.extend(glyphs.map(|j| (centre_x(&text.glyphs[j]), vec![j]))),
                }
            }
        }
        units.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1[0].cmp(&b.1[0])));
        units.into_iter().flat_map(|u| u.1).collect()
    }
}

/// A vertical line between two blocks of text that stand side by side (two tables with their captions, say), at `x`, from `top` to
/// `bottom`: the lines on either side of it are not on one row, and each side is read to its end before the other.
#[derive(Clone, Debug, PartialEq)]
struct Divider {
    x: f32,
    top: f32,
    bottom: f32,
}

impl Divider {
    /// Whether the middle of `line` is level with the divider.
    fn holds(&self, line: &Line) -> bool {
        (self.top..=self.bottom).contains(&line.centre_y())
    }

    fn left_of(&self, line: &Line) -> bool {
        (line.rect[0] + line.rect[2]) / 2.0 < self.x
    }
}

/// The dividers between tables that stand `beside` one another (by their captions, say): in the middle of the gap, down from the
/// higher of the two to the first line that reaches `DIVIDER_REACH` line heights past it on both sides (a paragraph under them), or
/// to the page's end. A table's header that reaches a little past it does not end it.
fn dividers(lines: &[Line]) -> Vec<Divider> {
    let mut out: Vec<Divider> = Vec::new();
    for (i, a) in lines.iter().enumerate() {
        for b in &lines[i + 1..] {
            let (a, b) = if a.rect[0] <= b.rect[0] { (a, b) } else { (b, a) };
            if overlap(a.rect, b.rect) > 0.0 || a.rect[3] < b.rect[1] || b.rect[3] < a.rect[1] || !beside(a, b, lines) {
                continue;
            }
            let (x, top) = ((a.rect[2] + b.rect[0]) / 2.0, a.rect[1].min(b.rect[1]));
            let reach = a.height().max(b.height()) * DIVIDER_REACH;
            let bottom = lines
                .iter()
                .filter(|l| l.rect[1] > a.rect[3].max(b.rect[3]) && l.rect[0] < x - reach && l.rect[2] > x + reach)
                .map(|l| l.rect[1])
                .fold(f32::INFINITY, f32::min);
            // Tables, not columns of text: rows of cells stand on both sides.
            let divider = Divider { x, top, bottom };
            let cells = |left: bool| lines.iter().any(|l| l.gaps > 0 && divider.holds(l) && divider.left_of(l) == left);
            if !cells(true) || !cells(false) {
                continue;
            }
            if !out.iter().any(|d| (d.x - x).abs() < reach && d.top <= top && bottom <= d.bottom) {
                out.push(divider);
            }
        }
    }
    out
}

/// The indexes of `boxes` in order, except that the rows level with a divider are in the places of those rows, but top to bottom
/// within each side of it: the tables stand side by side, whatever order their rows came in.
fn by_dividers(boxes: &[[f32; 4]], dividers: &[Divider]) -> Vec<usize> {
    let mut ids: Vec<usize> = (0..boxes.len()).collect();
    for d in dividers {
        let level = |r: &usize| (d.top..=d.bottom).contains(&((boxes[*r][1] + boxes[*r][3]) / 2.0));
        let places: Vec<usize> = (0..ids.len()).filter(|&k| level(&ids[k])).collect();
        let mut rows: Vec<usize> = places.iter().map(|&k| ids[k]).collect();
        rows.sort_by(|&p, &q| {
            let left = |r: usize| (boxes[r][0] + boxes[r][2]) / 2.0 < d.x;
            left(q).cmp(&left(p)).then(boxes[p][1].total_cmp(&boxes[q][1]))
        });
        for (&k, r) in places.iter().zip(rows) {
            ids[k] = r;
        }
    }
    ids
}

/// The rows of a block that a divider cuts in two, left of it and then right of it, when all its rows are level with it and some
/// are on each side.
fn side_by_side(boxes: &[[f32; 4]], rows: &[usize], dividers: &[Divider]) -> Option<Vec<Vec<usize>>> {
    dividers.iter().find_map(|d| {
        let level = |r: &usize| (d.top..=d.bottom).contains(&((boxes[*r][1] + boxes[*r][3]) / 2.0));
        let left = |r: &usize| (boxes[*r][0] + boxes[*r][2]) / 2.0 < d.x;
        if !rows.iter().all(level) {
            return None;
        }
        let (a, b): (Vec<usize>, Vec<usize>) = rows.iter().partition(|r| left(r));
        let by_y = |mut side: Vec<usize>| {
            side.sort_by(|&p, &q| boxes[p][1].total_cmp(&boxes[q][1]));
            side
        };
        (!a.is_empty() && !b.is_empty()).then(|| vec![by_y(a), by_y(b)])
    })
}

/// Whether row `cur` starts a paragraph after the row `prev` above it: after a gap wider than `PARAGRAPH_GAP` of a line height, as an
/// indented first line, or as a heading (in a larger font).
fn starts_paragraph(boxes: &[[f32; 4]], sizes: &[f32], prev: usize, cur: usize, height: f32) -> bool {
    let (a, b) = (boxes[prev], boxes[cur]);
    b[1] - a[3] > height * PARAGRAPH_GAP || b[0] - a[0] > height * PARAGRAPH_INDENT || sizes[cur] > sizes[prev] * HEADING_SIZE
}

/// Where the last paragraph of `rows` (top to bottom) starts: at the last row that starts one (see `starts_paragraph`).
fn paragraph_start(boxes: &[[f32; 4]], sizes: &[f32], rows: &[usize], height: f32) -> usize {
    rows.windows(2).rposition(|w| starts_paragraph(boxes, sizes, w[0], w[1], height)).map_or(0, |p| p + 1)
}

/// The rows (indexes into the boxes) of text and of a figure it wraps round, which `Page::floats` tells apart.
type Wrapped = (Vec<usize>, Vec<usize>);

fn centre_y(b: &[f32; 4]) -> f32 {
    (b[1] + b[3]) / 2.0
}

/// The rows of `rows` that are on the line of row `seed`.
fn line_rows(boxes: &[[f32; 4]], rows: &[usize], seed: usize) -> Vec<usize> {
    rows.iter().copied().filter(|&r| same_row(&boxes[r], &boxes[seed])).collect()
}

/// The caption of a figure among its rows `rows`: the lines that run up from the lowest, one under another with no more than a
/// paragraph's gap between them, and starting at one left edge. Top to bottom, the pieces of a line left to right.
fn caption_lines(boxes: &[[f32; 4]], rows: &[usize]) -> Vec<Vec<usize>> {
    let height = |l: &[usize]| l.iter().map(|&r| boxes[r][3] - boxes[r][1]).fold(0.0, f32::max);
    let top = |l: &[usize]| l.iter().map(|&r| boxes[r][1]).fold(f32::INFINITY, f32::min);
    let left = |l: &[usize]| l.iter().map(|&r| boxes[r][0]).fold(f32::INFINITY, f32::min);
    let Some(&lowest) = rows.iter().max_by(|&&a, &&b| boxes[a][3].total_cmp(&boxes[b][3])) else { return Vec::new() };
    let mut lines = vec![line_rows(boxes, rows, lowest)];
    loop {
        let last = &lines[lines.len() - 1];
        let taken: Vec<usize> = lines.iter().flatten().copied().collect();
        let above =
            rows.iter().copied().filter(|r| !taken.contains(r) && boxes[*r][1] < top(last)).max_by(|&a, &b| boxes[a][3].total_cmp(&boxes[b][3]));
        let Some(next) = above.map(|c| line_rows(boxes, rows, c)) else { break };
        let gap = top(last) - next.iter().map(|&r| boxes[r][3]).fold(f32::NEG_INFINITY, f32::max);
        if gap > height(last) * PARAGRAPH_GAP || (left(&next) - left(last)).abs() > height(last) * LABEL_SLACK {
            break;
        }
        lines.push(next);
    }
    lines.reverse();
    for l in &mut lines {
        l.sort_by(|&a, &b| boxes[a][0].total_cmp(&boxes[b][0]));
    }
    lines
}

/// Whether the lines `lines` (each the rows on it) are a paragraph set flush (see `is_flush_text`): a figure's caption is, the cells
/// of a table's rows are not.
fn flush_lines(boxes: &[[f32; 4]], lines: &[Vec<usize>], height: f32) -> bool {
    let rects: Vec<[f32; 4]> = lines.iter().filter_map(|l| l.iter().map(|&r| boxes[r]).reduce(union)).collect();
    is_flush(&rects, height)
}

/// The text of a paragraph that carries on below a band, past a figure that its first lines wrap round: the rows under `last`, the
/// lowest row of the paragraph beside the figure, that carry on its paragraph at full width. Nothing when the first of them does
/// not run across `x`, the line down the page between the paragraph and the figure.
fn paragraph_tail(boxes: &[[f32; 4]], sizes: &[f32], rows: &[usize], last: usize, x: f32, height: f32) -> Vec<usize> {
    let mut below: Vec<usize> = rows.iter().copied().filter(|&r| centre_y(&boxes[r]) > centre_y(&boxes[last])).collect();
    below.sort_by(|&a, &b| boxes[a][1].total_cmp(&boxes[b][1]).then(boxes[a][0].total_cmp(&boxes[b][0])));
    let (mut tail, mut prev): (Vec<usize>, usize) = (Vec::new(), last);
    for r in below {
        if !tail.is_empty() && same_row(&boxes[r], &boxes[prev]) {
            tail.push(r);
            continue;
        }
        let (a, b) = (boxes[prev], boxes[r]);
        let aligned = (b[0] - boxes[last][0]).abs() <= height * LABEL_SLACK;
        let first_wide = !tail.is_empty() || (b[0] < x && b[2] > x);
        if !aligned || !first_wide || starts_paragraph(boxes, sizes, prev, r, height) || b[1] - a[3] > height * PARAGRAPH_GAP {
            break;
        }
        tail.push(r);
        prev = r;
    }
    tail
}

/// Whether `rows` (top to bottom) are the lines of one paragraph set flush: at least two, the lines but the last ending at one right
/// edge and those but the first starting at one left edge, as running text does and the cells of a table do not.
fn is_flush_text(boxes: &[[f32; 4]], rows: &[usize], height: f32) -> bool {
    let rects: Vec<[f32; 4]> = rows.iter().map(|&r| boxes[r]).collect();
    is_flush(&rects, height)
}

/// `is_flush_text` for the boxes of the lines.
fn is_flush(boxes: &[[f32; 4]], height: f32) -> bool {
    let slack = height * LABEL_SLACK;
    let right = boxes.iter().map(|b| b[2]).fold(f32::NEG_INFINITY, f32::max);
    let left = boxes.iter().skip(1).map(|b| b[0]).fold(f32::INFINITY, f32::min);
    boxes.len() >= 2 && boxes[..boxes.len() - 1].iter().all(|b| right - b[2] <= slack) && boxes.iter().skip(1).all(|b| b[0] - left <= slack)
}

/// Whether the paragraph that ends at row `last` of `running` ends beside the figure `figure`, which is at most `SIDE_FIGURE` of the
/// text's width: a figure the paragraph wraps round to its end, with nothing wider below, not a column of two.
fn ends_beside(boxes: &[[f32; 4]], running: &[usize], figure: &[usize], last: usize) -> bool {
    let span = |rows: &[usize], i: usize| {
        (rows.iter().map(|&r| boxes[r][i]).fold(f32::INFINITY, f32::min), rows.iter().map(|&r| boxes[r][i + 2]).fold(f32::NEG_INFINITY, f32::max))
    };
    let (text, side) = (span(running, 0), span(figure, 0));
    let (top, bottom) = span(figure, 1);
    side.1 - side.0 <= (text.1 - text.0) * SIDE_FIGURE && (top..=bottom).contains(&centre_y(&boxes[last]))
}

/// A figure with the paragraph that wraps round it, found from two rows `l` and `r` of `rows` that are side by side (`r` right of
/// `l`), wherever they are in `rows`: the rows in the order they are read when the selection did not begin in the figure, the
/// paragraphs above that of the band (left of the figure), the paragraph beside the figure's last line and below, the figure's
/// plot and its caption. The band runs between the rows that run across the gap between `l` and `r`; the paragraph carries on below
/// it, wider (else it is no figure wrapped round: two columns, a table). `None` when it does not.
fn float_around(boxes: &[[f32; 4]], sizes: &[f32], rows: &[usize], height: f32, l: usize, r: usize) -> Option<(Vec<usize>, Wrapped)> {
    let x = (boxes[l][2] + boxes[r][0]) / 2.0;
    let clear = |r: &usize| boxes[*r][2] <= x || boxes[*r][0] >= x;
    let y = centre_y(&boxes[l]);
    let top = rows.iter().filter(|r| !clear(r) && centre_y(&boxes[**r]) < y).map(|&r| boxes[r][3]).fold(f32::NEG_INFINITY, f32::max);
    let bottom = rows.iter().filter(|r| !clear(r) && centre_y(&boxes[**r]) > y).map(|&r| boxes[r][1]).fold(f32::INFINITY, f32::min);
    let band: Vec<usize> = rows.iter().copied().filter(|r| clear(r) && (top..bottom).contains(&centre_y(&boxes[*r]))).collect();
    let (running, figure): (Vec<usize>, Vec<usize>) = band.iter().partition(|&&r| boxes[r][2] <= x);
    let mut by_y = running.clone();
    by_y.sort_by(|&a, &b| centre_y(&boxes[a]).total_cmp(&centre_y(&boxes[b])).then(boxes[a][0].total_cmp(&boxes[b][0])));
    let (&last, start) = (by_y.last()?, paragraph_start(boxes, sizes, &by_y, height));
    let tail = paragraph_tail(boxes, sizes, &rows.iter().copied().filter(|r| !band.contains(r)).collect::<Vec<_>>(), last, x, height);
    if running.len() < 2 || !is_flush_text(boxes, &by_y[start..], height) {
        return None;
    }
    let (above, paragraph) = (by_y[..start].to_vec(), by_y[start..].to_vec());
    let lines = caption_lines(boxes, &figure);
    let caption: Vec<usize> = lines.iter().flatten().copied().collect();
    let plot: Vec<usize> = figure.iter().copied().filter(|r| !caption.contains(r)).collect();
    if plot.is_empty() || (tail.is_empty() && !(flush_lines(boxes, &lines, height) && ends_beside(boxes, &running, &figure, last))) {
        return None;
    }
    let taken: Vec<usize> = above.iter().chain(&paragraph).chain(&tail).chain(&plot).chain(&caption).copied().collect();
    Some((taken, ([paragraph, tail].concat(), [plot, caption].concat())))
}

/// `rows` without the figures that paragraphs wrap round (see `float_around`), and for each, where in `rows` it began and its rows in
/// reading order, all of them but with the paragraph's and the figure's apart in `found`.
fn take_floats(boxes: &[[f32; 4]], sizes: &[f32], rows: &[usize], height: f32, found: &mut Vec<Wrapped>) -> (Vec<usize>, Vec<(usize, Vec<usize>)>) {
    let (mut rest, mut units) = (rows.to_vec(), Vec::new());
    let wide = |b: &[f32; 4]| b[2] - b[0] >= height * COLUMN_EMS;
    'search: loop {
        for (i, &a) in rest.iter().enumerate() {
            for &b in &rest[i + 1..] {
                let (left, right) = if boxes[a][0] <= boxes[b][0] { (a, b) } else { (b, a) };
                if !same_row(&boxes[a], &boxes[b]) || boxes[right][0] - boxes[left][2] < height * BESIDE_GAP || !wide(&boxes[a]) || !wide(&boxes[b]) {
                    continue;
                }
                if let Some((taken, wrapped)) = float_around(boxes, sizes, &rest, height, left, right) {
                    let at = rows.iter().position(|r| taken.contains(r)).unwrap_or(0);
                    rest.retain(|r| !taken.contains(r));
                    found.push(wrapped);
                    units.push((at, taken));
                    continue 'search;
                }
            }
        }
        return (rest, units);
    }
}

/// `rows` with the figures that paragraphs wrap round put where their paragraph is, and each run of them that lies on both sides of
/// a line down the page, where two of them are beside each other on one row (at least `BESIDE_GAP` line heights apart), in two: the
/// rows left of it, then those right of it. Text beside text with no gap running down the whole page between them are each passed to
/// their end before the other.
fn beside_runs(boxes: &[[f32; 4]], sizes: &[f32], rows: Vec<usize>, height: f32, found: &mut Vec<Wrapped>) -> Vec<usize> {
    let (rest, units) = take_floats(boxes, sizes, &rows, height, found);
    let mut keyed: Vec<(usize, usize)> =
        beside_pairs(boxes, rest, height).into_iter().map(|r| (rows.iter().position(|&o| o == r).unwrap_or(0), r)).collect();
    for (at, taken) in units {
        let place = keyed.iter().position(|(k, _)| *k > at).unwrap_or(keyed.len());
        keyed.splice(place..place, taken.into_iter().map(|r| (at, r)));
    }
    keyed.into_iter().map(|(_, r)| r).collect()
}

/// `rows` with each run of them that lies on both sides of a line down the page, where two of them are beside each other on one row
/// (see `beside_runs`), in two.
fn beside_pairs(boxes: &[[f32; 4]], mut rows: Vec<usize>, height: f32) -> Vec<usize> {
    let mut k = 0;
    while k + 1 < rows.len() {
        let (a, b) = (boxes[rows[k]], boxes[rows[k + 1]]);
        let (left, right) = if a[0] <= b[0] { (a, b) } else { (b, a) };
        let wide = |b: &[f32; 4]| b[2] - b[0] >= height * COLUMN_EMS;
        if !same_row(&a, &b) || right[0] - left[2] < height * BESIDE_GAP || !wide(&a) || !wide(&b) {
            k += 1;
            continue;
        }
        let x = (left[2] + right[0]) / 2.0;
        let clear = |r: &usize| boxes[*r][2] <= x || boxes[*r][0] >= x;
        let start = rows[..k].iter().rposition(|r| !clear(r)).map_or(0, |p| p + 1);
        let end = rows[k..].iter().position(|r| !clear(r)).map_or(rows.len(), |p| k + p);
        let (mut run, after): (Vec<usize>, Vec<usize>) = rows[start..end].iter().partition(|&&r| boxes[r][2] <= x);
        run.extend(after);
        rows.splice(start..end, run);
        k = end;
    }
    rows
}

/// Whether one of lines `a` and `b` is a line of running text (wide, in a paragraph, with no gap as wide as a cell's, mostly
/// letters) and the other is not: a few labels or numbers (a plot's) with the text of a paragraph that wraps round them is not a row
/// of cells, but the numbers of a table's rows are neither of them text.
fn text_beside_labels(a: &Line, b: &Line, lines: &[Line]) -> bool {
    let prose = |l: &Line| l.gaps == 0 && l.words && l.rect[2] - l.rect[0] >= l.height() * COLUMN_EMS && in_paragraph(l, lines);
    let label = |l: &Line| l.rect[2] - l.rect[0] < l.height() * LABEL_EMS;
    // A label to the left of the line it stands level with is that line's (the label of a row), and shares its row.
    let (before_a, before_b) = (b.rect[2] <= a.rect[0], a.rect[2] <= b.rect[0]);
    (prose(a) && !prose(b) && label(b) && !before_a) || (prose(b) && !prose(a) && label(a) && !before_b)
}

/// Whether lines `a` and `b` are text beside other text, not the cells of one row: both as wide as a column of text, lines of a
/// paragraph (see `in_paragraph`), and apart by at least `BESIDE_GAP` line heights.
fn beside(a: &Line, b: &Line, lines: &[Line]) -> bool {
    let height = a.height().min(b.height());
    let wide = |l: &Line| l.rect[2] - l.rect[0] >= height * COLUMN_EMS;
    wide(a)
        && wide(b)
        && (b.rect[0] - a.rect[2]).max(a.rect[0] - b.rect[2]) >= height * BESIDE_GAP
        && in_paragraph(a, lines)
        && in_paragraph(b, lines)
}

/// Whether `line` is a line of a paragraph: another line starts where it does, close above or below it (within `BESIDE_GAP` line
/// heights). The cells of a table's rows are further apart.
fn in_paragraph(line: &Line, lines: &[Line]) -> bool {
    let height = line.height();
    lines.iter().any(|o| {
        let apart = (o.rect[1] - line.rect[3]).max(line.rect[1] - o.rect[3]);
        o != line && (o.rect[0] - line.rect[0]).abs() <= height * LABEL_SLACK && apart >= -height * 0.5 && apart <= height * BESIDE_GAP
    })
}

/// Moves each turned row (the label of a plot's axis) after the upright rows that follow it at once, lie above its top or level
/// with it and no further to its side than its own width (the tick that heads its panel), and no higher than three lines above its top:
/// a label is not read before the rows just beside it that start above it. It works within one block of rows (the rows `order` of
/// `beside_runs`), never across blocks. Indexes into `boxes`.
fn after_headers(boxes: &[[f32; 4]], mut order: Vec<usize>, height: f32) -> Vec<usize> {
    let mut k = 0;
    while k < order.len() {
        let label = boxes[order[k]];
        if turned(&label, height) {
            let reach = label[2] - label[0];
            let above = order[k + 1..]
                .iter()
                .take_while(|&&r| {
                    let b = boxes[r];
                    !turned(&b, height)
                        && b[3] <= label[1] + height * HEADER_SLACK
                        && b[1] >= label[1] - height * HEADER_ABOVE
                        && b[0] - label[2] <= reach
                        && label[0] - b[2] <= reach
                })
                .count();
            order[k..=k + above].rotate_left(1);
            k += above;
        }
        k += 1;
    }
    order
}

/// Whether a row box is turned: much taller than wide, and tall for text. It makes no gap of its own and hides none.
fn turned(b: &[f32; 4], height: f32) -> bool {
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    h > w * 2.0 && h > height * 2.0
}

/// The gutters between columns among the rows `rows`, as (left, right) edges: gaps at least `GUTTER_WIDTH` line heights wide with
/// `COLUMN_LINES` rows on each side, that no row crosses but, at most, one (a page number or a caption across the columns).
fn row_gutters(boxes: &[[f32; 4]], rows: &[usize], height: f32) -> Vec<(f32, f32)> {
    let mut sorted: Vec<usize> = rows.iter().copied().filter(|&r| !turned(&boxes[r], height)).collect();
    sorted.sort_by(|&p, &q| boxes[p][0].total_cmp(&boxes[q][0]));
    let mut found = Vec::new();
    for skip in std::iter::once(None).chain(sorted.iter().map(|&r| Some(r))) {
        let total = sorted.len() - usize::from(skip.is_some());
        let mut covered = f32::NEG_INFINITY;
        for (k, &r) in sorted.iter().filter(|&&r| Some(r) != skip).enumerate() {
            let b = boxes[r];
            if covered.is_finite() && b[0] - covered >= height * GUTTER_WIDTH && k >= COLUMN_LINES && total - k >= COLUMN_LINES {
                found.push((covered, b[0]));
            }
            covered = covered.max(b[2]);
        }
    }
    found
}

/// Whether columns carry on across a cut at `at` (down the page): a gutter on both sides of it, at the same place (see
/// `side_gutters`). A row across the columns, as a page number, then does not cut them in two.
fn columns_carry_on(boxes: &[[f32; 4]], rows: &[usize], at: f32, height: f32) -> bool {
    let (above, below): (Vec<usize>, Vec<usize>) = rows.iter().partition(|&&r| boxes[r][1] <= at);
    let above_gutters = side_gutters(boxes, &above, height, false);
    if above_gutters.is_empty() {
        return false;
    }
    let below_gutters = side_gutters(boxes, &below, height, true);
    above_gutters.iter().any(|a| below_gutters.iter().any(|b| a.0 < b.1 && b.0 < a.1))
}

/// The gutters of the rows `rows` on one side of a cut (`below` it or above), as `row_gutters` finds them; with none, those of the
/// rows short of the gap across them all furthest from the cut, at least `BLOCK_GAP` line heights high: the lines of a footer (a
/// header) across the page do not hide the columns beside the cut, unless one side of a gutter is labels in a margin (see `labels_on`).
fn side_gutters(boxes: &[[f32; 4]], rows: &[usize], height: f32, below: bool) -> Vec<(f32, f32)> {
    let found = row_gutters(boxes, rows, height);
    let far: Vec<(f32, f32)> = gaps(boxes, rows, height, 1).into_iter().filter(|g| g.1 >= height * BLOCK_GAP).collect();
    let Some(&gap) = (if below { far.last() } else { far.first() }).filter(|_| found.is_empty()) else { return found };
    let near: Vec<usize> = rows.iter().copied().filter(|&r| if below { boxes[r][1] <= gap.0 } else { boxes[r][1] >= gap.0 + gap.1 }).collect();
    let mut gutters = row_gutters(boxes, &near, height);
    gutters.retain(|g| [true, false].into_iter().all(|left| !labels_on(boxes, &near, height, g, left)));
    gutters
}

/// Whether the rows `rows` on one side of the gutter `gutter` (`left` of it or right) are labels in a margin: each group of them
/// (rows one under the next, closer than `BLOCK_GAP` line heights, `height`) is shorter than a column (`COLUMN_LINES`) and starts
/// level with a row on the other side that starts a block there, as a paragraph's first line does. Labels beside their paragraphs
/// are no column: each is read with its paragraph.
fn labels_on(boxes: &[[f32; 4]], rows: &[usize], height: f32, gutter: &(f32, f32), left: bool) -> bool {
    let by_y = |left: bool| {
        let mut side: Vec<usize> = rows.iter().copied().filter(|&r| if left { boxes[r][2] <= gutter.0 } else { boxes[r][0] >= gutter.1 }).collect();
        side.sort_by(|&a, &b| boxes[a][1].total_cmp(&boxes[b][1]));
        side
    };
    // Where each group starts among `rows` (sorted down the page): the first row, and each with a gap of `BLOCK_GAP` over it.
    let groups = |rows: &[usize]| -> Vec<usize> {
        (0..rows.len()).filter(|&k| k == 0 || boxes[rows[k]][1] - boxes[rows[k - 1]][3] >= height * BLOCK_GAP).collect()
    };
    let (side, other) = (by_y(left), by_y(!left));
    let (heads, starts) = (groups(&side), groups(&other));
    let short = heads.iter().zip(heads.iter().skip(1).chain([&side.len()])).all(|(a, b)| b - a < COLUMN_LINES);
    let beside = |h: usize| starts.iter().any(|&o| boxes[other[o]][1] < boxes[h][3] && boxes[h][1] < boxes[other[o]][3]);
    !side.is_empty() && short && heads.iter().all(|&k| beside(side[k]))
}

/// Whether a heading stands alone under the gap `gap` (down the page, as `gaps` gives it) among `rows`: the first row under it, with
/// nothing level with it, in a font larger (by `HEADING_SIZE`) than the rows' own, and a gap across them all under it too. Where two
/// columns each start a section under a heading in one of them, the columns above the heading are read before it.
fn heading_under(boxes: &[[f32; 4]], sizes: &[f32], rows: &[usize], gap: (f32, f32), height: f32) -> bool {
    let end = gap.0 + gap.1;
    let mut under: Vec<usize> = rows.iter().copied().filter(|&r| boxes[r][1] >= end && !turned(&boxes[r], height)).collect();
    under.sort_by(|&a, &b| boxes[a][1].total_cmp(&boxes[b][1]));
    let Some((&h, rest)) = under.split_first() else { return false };
    let level = rows.iter().any(|&r| r != h && boxes[r][1] < boxes[h][3] && boxes[h][1] < boxes[r][3]);
    let next = rest.iter().map(|&r| boxes[r][1]).fold(f32::INFINITY, f32::min);
    let mut text: Vec<f32> = rows.iter().map(|&r| sizes[r]).collect();
    text.sort_by(f32::total_cmp);
    let size = text[text.len() / 2];
    !level && sizes[h] > size * HEADING_SIZE && next - boxes[h][3] >= height * BLOCK_GAP
}

/// The order of the rows `rows` (indexes into `boxes`, in the order they are passed) by blocks: split where a gap at least
/// `GUTTER_WIDTH` line heights (`height`) wide runs down between them all, the blocks left to right; else at the widest gap at least
/// `BLOCK_GAP` line heights high that runs across them all, top block first; each block in turn the same way. Rows that no gap
/// splits keep their order. A row of a table runs across its cells, so a table is not split into its columns.
#[cfg(test)]
fn block_order(boxes: &[[f32; 4]], rows: Vec<usize>, height: f32) -> Vec<usize> {
    let sizes: Vec<f32> = boxes.iter().map(|b| b[3] - b[1]).collect();
    block_order_with(boxes, &sizes, rows, height, &mut Vec::new(), &[])
}

/// The gaps along one axis (`a`: 0 across, 1 down) between the rows `rows`, as (where the gap starts, how wide it is).
fn gaps(boxes: &[[f32; 4]], rows: &[usize], height: f32, a: usize) -> Vec<(f32, f32)> {
    let mut sorted: Vec<usize> = rows.iter().copied().filter(|&r| !turned(&boxes[r], height)).collect();
    sorted.sort_by(|&p, &q| boxes[p][a].total_cmp(&boxes[q][a]));
    let mut found = Vec::new();
    let mut covered = f32::NEG_INFINITY;
    for &r in &sorted {
        let b = boxes[r];
        if covered.is_finite() && b[a] > covered {
            found.push((covered, b[a] - covered));
        }
        covered = covered.max(b[a + 2]);
    }
    found
}

/// The starts of the gutters `gutters` (see `gaps`).
fn starts(gutters: &[(f32, f32)]) -> Vec<f32> {
    gutters.iter().map(|g| g.0).collect()
}

/// Whether the gutter `gutter` (start, width) runs down on both sides of the cut at `at`: the rows above it and those below it
/// each have a gap across the middle of it.
fn gutter_both_sides(boxes: &[[f32; 4]], rows: &[usize], at: f32, height: f32, gutter: &(f32, f32)) -> bool {
    let middle = gutter.0 + gutter.1 / 2.0;
    let (above, below): (Vec<usize>, Vec<usize>) = rows.iter().partition(|&&r| boxes[r][1] <= at);
    let open = |side: &[usize]| gaps(boxes, side, height, 0).iter().any(|g| g.0 < middle && middle < g.0 + g.1);
    open(&above) && open(&below)
}

/// Where the rows `rows` are cut top from bottom (the gaps, as `gaps` gives them): every gap as wide as the widest at once (so evenly spaced rows are not peeled off
/// one level at a time) that runs across all the rows, at least `BLOCK_GAP` line heights high and not refused. When the widest are
/// refused (columns carry on across them, and no heading stands alone under them: see `heading_under`), the next widest are tried.
fn row_cuts(boxes: &[[f32; 4]], sizes: &[f32], rows: &[usize], height: f32) -> Vec<(f32, f32)> {
    let down: Vec<(f32, f32)> = gaps(boxes, rows, height, 1).into_iter().filter(|g| g.1 >= height * BLOCK_GAP).collect();
    let mut widths: Vec<f32> = down.iter().map(|g| g.1).collect();
    widths.sort_by(|a, b| b.total_cmp(a));
    for &widest in &widths {
        let at: Vec<(f32, f32)> = down
            .iter()
            .filter(|g| (g.1 - widest).abs() <= height * 0.01)
            .filter(|g| !columns_carry_on(boxes, rows, g.0, height) || heading_under(boxes, sizes, rows, **g, height))
            .copied()
            .collect();
        if !at.is_empty() {
            return at;
        }
    }
    Vec::new()
}

/// `block_order`, with each text that is passed before the text beside it added to `found`. `sizes` is the font size of each row.
fn block_order_with(boxes: &[[f32; 4]], sizes: &[f32], rows: Vec<usize>, height: f32, found: &mut Vec<Wrapped>, dividers: &[Divider]) -> Vec<usize> {
    if rows.len() < 2 {
        return rows;
    }
    let split = |a: usize, at: &[f32]| -> Vec<Vec<usize>> {
        let mut blocks = vec![Vec::new(); at.len() + 1];
        for &r in &rows {
            blocks[at.iter().filter(|&&c| boxes[r][a] > c).count()].push(r);
        }
        blocks
    };
    let mut across: Vec<(f32, f32)> = gaps(boxes, &rows, height, 0).into_iter().filter(|g| g.1 >= height * GUTTER_WIDTH).collect();
    // A block narrower than a column of text (labels beside a table's rows, line numbers, a margin note) is not one of its own.
    // Measured in the block's largest font where that is larger than the page's text: a big label is wider than a margin note is.
    let width = |block: &[usize]| {
        block.iter().map(|&r| boxes[r][2]).fold(f32::NEG_INFINITY, f32::max) - block.iter().map(|&r| boxes[r][0]).fold(f32::INFINITY, f32::min)
    };
    let em = |block: &[usize]| block.iter().filter(|&&r| !turned(&boxes[r], height)).map(|&r| sizes[r]).fold(height, f32::max);
    while !across.is_empty() {
        let Some(narrow) = split(0, &starts(&across)).iter().position(|b| width(b) < em(b) * COLUMN_EMS) else { break };
        across.remove(narrow.min(across.len() - 1));
    }
    // A band across the whole page splits top from bottom before any columns: what is above it is read before what is below it,
    // unless a gutter runs down on both sides of it, as between two panels that each carry on below the band, and no heading stands
    // alone under it.
    let mut cuts = row_cuts(boxes, sizes, &rows, height);
    cuts.retain(|&cut| heading_under(boxes, sizes, &rows, cut, height) || !across.iter().any(|g| gutter_both_sides(boxes, &rows, cut.0, height, g)));
    let cuts = starts(&cuts);
    let blocks = if !cuts.is_empty() {
        split(1, &cuts)
    } else if across.is_empty() {
        if let Some(blocks) = side_by_side(boxes, &rows, dividers) {
            return blocks.into_iter().flat_map(|b| block_order_with(boxes, sizes, b, height, found, dividers)).collect();
        }
        return after_headers(boxes, beside_runs(boxes, sizes, rows, height, found), height);
    } else {
        split(0, &starts(&across))
    };
    blocks.into_iter().flat_map(|b| block_order_with(boxes, sizes, b, height, found, dividers)).collect()
}

/// The order of rows with the boxes `boxes`, as listed top to bottom, when a label that stands beside a group of rows (a table cell
/// that spans them) is put before the first row of its group, as the cell spans its rows: a row of its own, short, that lies beside
/// rows to its right and overlaps them in height. The group starts at the first of those rows, or higher: the rows just above it
/// (not by more than `LABEL_SLACK` of the label's height; or, for a label beside rows taller than `LABEL_TALL` times its height,
/// those that follow on from the group) to the right of the label, that an earlier label has not taken, are its too, unless a cell
/// stands to their left on their row (a label of their own). A label has at least two rows in its group, and only rows in its column
/// of running text (`same_column`: a margin note is not a label of the lines it stands beside). Indexes into `boxes`.
fn label_order(boxes: &[[f32; 4]], mut same_column: impl FnMut(usize, usize) -> bool) -> (Vec<usize>, Vec<usize>) {
    let mut grouped = Vec::new();
    let centre = |b: &[f32; 4]| (b[1] + b[3]) / 2.0;
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    let mut taken = vec![false; boxes.len()];
    let mut labels: Vec<usize> = (0..boxes.len()).collect();
    labels.sort_by(|&a, &b| centre(&boxes[a]).total_cmp(&centre(&boxes[b])));
    for r in labels {
        let b = boxes[r];
        let height = (b[3] - b[1]).max(0.1);
        if b[2] - b[0] > height * COLUMN_EMS {
            continue;
        }
        let from = order.iter().position(|&q| q == r).unwrap_or(0);
        order.remove(from);
        let beside = |q: usize| {
            let o = &boxes[q];
            o[0] >= b[2] && o[0] - b[2] <= height * LABEL_REACH && o[3].min(b[3]) > o[1].max(b[1])
        };
        let besides: Vec<usize> = (0..order.len()).filter(|&p| beside(order[p]) && same_column(r, order[p])).collect();
        let mut at = from;
        if let (Some(&place), Some(&last)) = (besides.first(), besides.last()) {
            let mut first = place.min(from);
            let beside_top = besides.iter().map(|&p| boxes[order[p]][1]).fold(f32::MAX, f32::min);
            let beside_bottom = besides.iter().map(|&p| boxes[order[p]][3]).fold(f32::MIN, f32::max);
            let tall = beside_bottom - beside_top > height * LABEL_TALL;
            while first > 0 {
                let q = order[first - 1];
                let reaches =
                    if tall { boxes[order[first]][1] - boxes[q][3] < boxes[q][3] - boxes[q][1] } else { boxes[q][3] > b[1] - height * LABEL_SLACK };
                if taken[q] || boxes[q][0] < b[2] || centre(&boxes[q]) > centre(&b) || !reaches || !same_column(r, q) {
                    break;
                }
                let labelled =
                    (0..boxes.len()).any(|o| o != r && o != q && boxes[o][2] <= boxes[q][0] && same_row(&boxes[o], &boxes[q]) && same_column(r, o));
                if labelled {
                    break;
                }
                first -= 1;
            }
            if last + 1 - first >= 2 {
                at = first;
                grouped.push(r);
                for &q in &order[at..=last.max(at)] {
                    taken[q] = true;
                }
            }
        }
        order.insert(at, r);
    }
    (order, grouped)
}

/// A cell of `row_text`: the runs of glyphs on its lines, and the box of the first.
struct Cell {
    runs: Vec<Vec<usize>>,
    line: usize,
    rect: [f32; 4],
    /// Whether a line that wraps goes on in it: not the lower part of a stack, which a fraction's denominator is.
    wraps: bool,
}

/// The cells `glyphs` make as the page lays them out, top to bottom: the cell of a line that carries on the one above it (see
/// `wrap_heads`) goes on in that one's cell.
fn cells_of(text: &PageText, glyphs: &[usize]) -> Vec<Cell> {
    let lines = lines(text);
    let parents = wrap_parents(&lines);
    let heads = heads_of(&lines, &parents);
    let mut cells: Vec<Cell> = Vec::new();
    let mut previous: Option<&TextGlyph> = None;
    for &i in glyphs {
        let (Some(g), Some(k)) = (text.glyphs.get(i), line_of(&lines, i)) else { continue };
        let apart = previous.is_some_and(|p| g.rect[0] - p.rect[2] >= CELL_GAP * (p.rect[3] - p.rect[1]).max(g.rect[3] - g.rect[1]));
        previous = Some(g);
        match cells.last_mut() {
            Some(c) if c.line == k && !apart => {
                if let Some(run) = c.runs.last_mut() {
                    run.push(i);
                }
                c.rect = union(c.rect, g.rect);
            }
            _ => cells.push(Cell { runs: vec![vec![i]], line: k, rect: g.rect, wraps: false }),
        }
    }
    // A cell on a line that carries on another goes on in the cell of that line it lies under, when it is among the glyphs.
    let mut kept: Vec<Cell> = Vec::new();
    for cell in cells {
        let head = heads[cell.line];
        let host = (head != cell.line)
            .then(|| kept.iter_mut().filter(|c| c.line == head).max_by(|a, b| overlap(a.rect, cell.rect).total_cmp(&overlap(b.rect, cell.rect))))
            .flatten();
        match host {
            Some(host) => {
                host.runs.extend(cell.runs);
                host.wraps |= !parents[cell.line].is_some_and(|p| stacked(&lines[p], &lines[cell.line]));
            }
            None => kept.push(cell),
        }
    }
    kept.sort_by(|a, b| ((a.rect[1] + a.rect[3]) / 2.0).total_cmp(&((b.rect[1] + b.rect[3]) / 2.0)));
    kept
}

/// `cells` by rows: those that share a row of the page, left to right.
fn cell_rows(cells: &[Cell]) -> Vec<Vec<&Cell>> {
    let mut rows: Vec<([f32; 4], Vec<&Cell>)> = Vec::new();
    for cell in cells {
        match rows.last_mut() {
            Some((rect, members)) if same_row(rect, &cell.rect) => {
                *rect = union(*rect, cell.rect);
                members.push(cell);
            }
            _ => rows.push((cell.rect, vec![cell])),
        }
    }
    rows.into_iter()
        .map(|(_, mut members)| {
            members.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
            members
        })
        .collect()
}

/// Whether `glyphs` are laid out as a table, which joining their lines would spoil: cells side by side on a row, or several cells
/// that wrap. Running text with its scripts is not.
pub fn is_table(text: &PageText, glyphs: &[usize]) -> bool {
    if glyphs.iter().any(|&i| text.glyphs.get(i).is_none_or(|g| !left_to_right(g))) {
        return false;
    }
    let cells = cells_of(text, glyphs);
    cell_rows(&cells).iter().any(|row| row.len() > 1) || cells.iter().filter(|c| c.wraps).count() > 1
}

/// The text of `glyphs` (in ascending order) as the page lays it out: a line to a row, top to bottom, the pieces side by side on one
/// row (table cells) apart by a tab. A line that carries on the one above it (a cell that wraps) goes on in its cell, after a
/// space. Turned and right-to-left text is `PageText::column_text`.
pub fn row_text(text: &PageText, page: &Page, glyphs: &[usize]) -> String {
    row_text_with(text, page, glyphs, None)
}

/// `row_text` with the text of the float `flip` of `Page::floats` copied before its paragraph.
pub fn row_text_with(text: &PageText, page: &Page, glyphs: &[usize], flip: Option<usize>) -> String {
    let turned = |run: &[usize]| run.iter().any(|&i| text.glyphs.get(i).is_none_or(|g| !left_to_right(g)));
    if !turned(glyphs) {
        return level_text(text, page, glyphs, flip);
    }
    // Turned text (the labels of a plot) is the text's own, but never joined to the other side of a float: each stretch of one side
    // in the order the caret passes them is copied alone.
    let side = |g: usize| {
        page.sequence_of.get(g).copied().filter(|&r| r != usize::MAX).and_then(|r| {
            page.floats.iter().position(|f| f.paragraph.contains(&r) || f.text.contains(&r)).map(|k| (k, page.floats[k].paragraph.contains(&r)))
        })
    };
    if !glyphs.iter().any(|&g| side(g).is_some()) {
        return text.column_text(&in_row_order(text, page, glyphs.to_vec(), flip));
    }
    // A blank is in no row: it is walked with the line it is on, after the glyph before it, and is on the side of that glyph.
    let row_of = |g: usize| page.sequence_of.get(g).copied().filter(|&r| r != usize::MAX);
    let mut line_ranks: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for &g in glyphs {
        if let (Some(r), Some(line)) = (row_of(g), line_of(&page.lines, g)) {
            line_ranks.entry(line).or_insert_with(|| page.rank(r, flip));
        }
    }
    let mut at: (Option<usize>, Option<usize>) = (None, None);
    let mut walked: Vec<(Option<usize>, Option<usize>, usize)> = glyphs
        .iter()
        .map(|&g| {
            if let Some(r) = row_of(g) {
                at = (Some(page.rank(r, flip)), page.sequence[r].iter().position(|&x| x == g));
            } else if let Some(&own) = line_of(&page.lines, g).and_then(|l| line_ranks.get(&l)) {
                at.0 = Some(own);
            }
            (at.0, at.1, g)
        })
        .collect();
    walked.sort();
    let mut stretches: Vec<(Side, Vec<usize>)> = Vec::new();
    for (_, _, g) in walked {
        let s = if row_of(g).is_some() { side(g) } else { stretches.last().and_then(|(k, _)| *k) };
        match stretches.last_mut() {
            Some((k, members)) if *k == s => members.push(g),
            _ => stretches.push((s, vec![g])),
        }
    }
    let text_of = |mut run: Vec<usize>| {
        run.sort_unstable();
        if !turned(&run) {
            return level_text(text, page, &run, flip);
        }
        // The rows of a plot are given one at a time, in the order of the page's rows.
        let mut rows: Vec<(Option<usize>, Vec<usize>)> = Vec::new();
        let mut last: Option<usize> = None;
        for &g in &run {
            // A blank is in no row: it stays with the glyph before it.
            if let Some(r) = page.sequence_of.get(g).copied().filter(|&r| r != usize::MAX) {
                last = Some(page.rank(r, flip));
            }
            let r = last;
            match rows.iter_mut().find(|(k, _)| *k == r) {
                Some((_, members)) => members.push(g),
                None => rows.push((r, vec![g])),
            }
        }
        rows.sort_by_key(|(r, _)| *r);
        for (_, members) in &mut rows {
            *members = in_row_order(text, page, std::mem::take(members), flip);
        }
        // Rows that are not turned run together, as they do beside the plot.
        let mut groups: Vec<(bool, Vec<usize>)> = Vec::new();
        for (_, members) in rows {
            let turned = turned(&members);
            match groups.last_mut() {
                Some((t, group)) if !turned && !*t => group.extend(members),
                _ => groups.push((turned, members)),
            }
        }
        let turned_groups: Vec<&[usize]> = groups.iter().filter(|(t, _)| *t).map(|(_, members)| members.as_slice()).collect();
        let mut turned_texts = text.column_texts(&turned_groups).into_iter();
        let piece = |(t, members): &(bool, Vec<usize>)| {
            if *t {
                turned_texts.next().unwrap_or_default()
            } else {
                let mut members = members.clone();
                members.sort_unstable();
                level_text(text, page, &members, flip)
            }
        };
        groups.iter().map(piece).collect::<Vec<_>>().join("\n")
    };
    stretches.into_iter().map(|(_, run)| text_of(run)).collect::<Vec<_>>().join("\n")
}

/// `glyphs` in the order the caret passes them: the rows in the order of `Page::sequence` as `rank` has them, within a row the lines
/// in the order the row has them (a turned label reads from its foot, whatever order the text layer lists its lines in), and within a
/// line the order of the text layer (not where `Page::row` put its glyphs: for vertical text that is noise). Glyphs that are in no
/// row (blanks) stay next to the glyphs before them by index.
fn in_row_order(text: &PageText, page: &Page, mut glyphs: Vec<usize>, flip: Option<usize>) -> Vec<usize> {
    glyphs.sort_unstable();
    let row_of = |g: usize| page.sequence_of.get(g).copied().filter(|&r| r != usize::MAX);
    let mut first: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for &g in &glyphs {
        if let (Some(r), Some(&line)) = (row_of(g), text.line_of.get(g)) {
            let at = page.sequence[r].iter().position(|&x| x == g).unwrap_or(0);
            first.entry(line).and_modify(|f| *f = (*f).min(at)).or_insert(at);
        }
    }
    let mut ranks: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for &g in &glyphs {
        if let (Some(r), Some(line)) = (row_of(g), line_of(&page.lines, g)) {
            ranks.entry(line).or_insert_with(|| page.rank(r, flip));
        }
    }
    let mut rank: Option<usize> = None;
    let mut keyed: Vec<(Option<usize>, usize, usize)> = glyphs
        .iter()
        .map(|&g| {
            if let Some(r) = row_of(g) {
                rank = Some(page.rank(r, flip));
            } else if let Some(&own) = line_of(&page.lines, g).and_then(|l| ranks.get(&l)) {
                rank = Some(own);
            }
            (rank, text.line_of.get(g).and_then(|l| first.get(l)).copied().unwrap_or(0), g)
        })
        .collect();
    keyed.sort();
    keyed.into_iter().map(|(_, _, g)| g).collect()
}

/// `row_text_with` of glyphs that are all left to right and level.
fn level_text(text: &PageText, page: &Page, glyphs: &[usize], flip: Option<usize>) -> String {
    let piece = |run: &[usize]| {
        let mut s = String::new();
        let mut prev: Option<usize> = None;
        for &i in run {
            if prev.is_some() && (text.space_before.get(i).copied().unwrap_or(false) || prev.and_then(|p| p.checked_add(1)) != Some(i)) {
                s.push(' ');
            }
            s.push_str(&text.glyphs[i].text);
            prev = Some(i);
        }
        s
    };
    let cells = cells_by_side(text, page, glyphs);
    // The rows in the order the caret passes them (`Page::rank`), so that what is copied and what is walked agree.
    let rank = |g: usize| {
        page.sequence_of.get(g).filter(|&&r| r != usize::MAX).map(|&r| (page.rank(r, flip), page.sequence[r].iter().position(|&x| x == g)))
    };
    let rows: Vec<SidedRow> = cells
        .iter()
        .flat_map(|group| split_besides(page, cell_rows(group), |g| page.sequence_of.get(g).copied().filter(|&r| r != usize::MAX)))
        .collect();
    let mut keys: Vec<Option<(usize, Option<usize>)>> =
        rows.iter().map(|(_, members)| members.iter().flat_map(|c| c.runs.iter().flatten()).filter_map(|&g| rank(g)).min()).collect();
    // A row of blanks stays after the row before it.
    let mut last = None;
    for key in &mut keys {
        *key = key.or(last);
        last = *key;
    }
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by_cached_key(|&r| keys[r]);
    let rows: Vec<&Vec<&Cell>> = rows.iter().map(|(_, members)| members).collect();
    order
        .into_iter()
        .map(|r| rows[r])
        .map(|members| members.iter().map(|c| c.runs.iter().map(|r| piece(r)).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\t"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `cells_of` for each side of a float on its own (its paragraph, its figure, the rest of the page): the text can give a line of the
/// paragraph and a line of the figure beside it as one line, and no cell may hold both. Each side is a group of cells to lay out on
/// its own, as are the blocks that stand side by side (see `Divider`).
fn cells_by_side(text: &PageText, page: &Page, glyphs: &[usize]) -> Vec<Vec<Cell>> {
    let side = |g: usize| {
        let r = page.sequence_of.get(g).copied().filter(|&r| r != usize::MAX)?;
        page.floats.iter().position(|f| f.paragraph.contains(&r) || f.text.contains(&r)).map(|p| (p, page.floats[p].paragraph.contains(&r)))
    };
    // The blocks that stand side by side (see `Divider`) are cells on their own too.
    let divided = |g: usize| {
        let line = &page.lines[line_of(&page.lines, g)?];
        page.dividers.iter().position(|d| d.holds(line)).map(|k| (k, page.dividers[k].left_of(line)))
    };
    let mut sides: Vec<((Side, Side), Vec<usize>)> = Vec::new();
    // A blank is in no row: it is on the side of the glyph before it, so that it stays in that glyph's line.
    let mut before: Side = None;
    for &g in glyphs {
        if page.sequence_of.get(g).is_some_and(|&r| r != usize::MAX) {
            before = side(g);
        }
        let s = (before, divided(g));
        match sides.iter_mut().find(|(k, _)| *k == s) {
            Some((_, members)) => members.push(g),
            None => sides.push((s, vec![g])),
        }
    }
    if sides.len() < 2 {
        return vec![cells_of(text, glyphs)];
    }
    sides.iter().map(|(_, members)| cells_of(text, members)).collect()
}

/// The float (of `Page::floats`) a row is in, and whether in its paragraph (else its figure); `None` for the rest of the page.
type Side = Option<(usize, bool)>;

/// A row of `cell_rows` split by the float whose paragraph or text its cells are in.
type SidedRow<'a> = ((Side, Option<(usize, bool)>), Vec<&'a Cell>);

/// A paragraph and the figure it wraps round share rows of the page without sharing a line: the rows are split by the side of each
/// float their cells are on, so that a side is not tab-joined to the other. `rank` is the row of `Page::sequence` a glyph is in.
fn split_besides<'a>(page: &Page, rows: Vec<Vec<&'a Cell>>, rank: impl Fn(usize) -> Option<usize>) -> Vec<SidedRow<'a>> {
    let side = |c: &Cell| {
        let r = c.runs.first()?.first().and_then(|&g| rank(g))?;
        page.floats.iter().position(|f| f.paragraph.contains(&r) || f.text.contains(&r)).map(|p| (p, page.floats[p].paragraph.contains(&r)))
    };
    // Blocks that stand side by side (see `Divider`) are no more tab-joined than a float's two sides.
    let divided = |c: &Cell| {
        let at = ((c.rect[1] + c.rect[3]) / 2.0, (c.rect[0] + c.rect[2]) / 2.0);
        page.dividers.iter().position(|d| (d.top..=d.bottom).contains(&at.0)).map(|k| (k, at.1 < page.dividers[k].x))
    };
    let mut out: Vec<SidedRow> = Vec::new();
    for row in rows {
        let from = out.len();
        for cell in row {
            let s = (side(cell), divided(cell));
            match out[from..].iter_mut().find(|(k, _)| *k == s) {
                Some((_, members)) => members.push(cell),
                None => out.push((s, vec![cell])),
            }
        }
    }
    out
}

/// Whether some short lines of `text` stand over one another, close, as the parts of a stacked fraction do. A page without them has
/// no fractions to look for: lines of prose are long.
pub fn has_stacked(text: &PageText) -> bool {
    let lines = lines(text);
    lines.iter().enumerate().any(|(k, a)| {
        let reach = a.height() * STACKED_ROWS;
        let short = |l: &Line| l.rect[2] - l.rect[0] < l.height() * SHORT_LINE;
        lines.iter().skip(k + 1).any(|b| {
            short(a)
                && short(b)
                && !same_row(&a.rect, &b.rect)
                && overlap(a.rect, b.rect) > 0.0
                && (b.rect[1] - a.rect[3]).abs().min((a.rect[1] - b.rect[3]).abs()) < reach
        })
    })
}

/// How far `a` and `b` overlap across the page.
fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    a[2].min(b[2]) - a[0].max(b[0])
}

/// How many line heights wide a line is at most to be a part of a stacked fraction.
const SHORT_LINE: f32 = 15.0;

/// How many line heights apart lines stacked as a fraction's parts are at most.
const STACKED_ROWS: f32 = 2.0;

/// Whether two lines sit on one row of the page.
pub fn same_row(a: &[f32; 4], b: &[f32; 4]) -> bool {
    let overlap = a[3].min(b[3]) - a[1].max(b[1]);
    let shorter = (a[3] - a[1]).min(b[3] - b[1]).max(0.1);
    overlap >= shorter * ROW_OVERLAP
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The font size of a glyph: the side of its em box across the writing direction.
fn em_size(g: &TextGlyph) -> f32 {
    (g.quad()[3][0] - g.quad()[0][0]).hypot(g.quad()[3][1] - g.quad()[0][1])
}

fn centre_x(g: &TextGlyph) -> f32 {
    (g.rect[0] + g.rect[2]) / 2.0
}

/// Whether a glyph runs left to right along the page, where rows mean what they show: not turned or vertical text, nor a
/// right-to-left script.
fn left_to_right(g: &TextGlyph) -> bool {
    let rtl = |c: char| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF);
    g.direction()[0] > 0.9 && !g.text.chars().any(rtl)
}

/// The pages' rows, kept while the text of a page is what they were made from: building them costs more than a key press may.
#[derive(Default)]
pub struct Pages {
    slots: Vec<(usize, Weak<PageText>, Rc<Page>)>,
    /// The glyph the selection being walked began at: which text beside a figure is read first (see `Page::flip_of`).
    pub origin: Option<(usize, usize)>,
}

/// The rows of a page in the order the caret walks them: `Page::sequence`, the text of a float before its paragraph where the
/// selection's origin is in it.
pub struct Walk {
    pub page: Rc<Page>,
    flip: Option<usize>,
}

impl Walk {
    /// The number of rows.
    pub fn rows(&self) -> usize {
        self.page.sequence.len()
    }

    /// The row at place `w` of the walk.
    pub fn row(&self, w: usize) -> Option<&Vec<usize>> {
        self.page.walk_row(w, self.flip)
    }

    /// Whether a step down (up) from the row at place `w` goes over the seam of a float and its paragraph (see `Page::seam`).
    pub fn crosses_seam(&self, w: usize, down: bool) -> bool {
        self.page.seam(w, self.flip).is_some_and(|s| if down { w + 1 == s } else { w == s })
    }

    /// Whether the row at place `w` is the label of a group of rows (the name of a table's rows, beside them).
    pub fn is_label(&self, w: usize) -> bool {
        self.row(w).and_then(|row| row.first()).is_some_and(|g| self.page.labels.contains(g))
    }

    /// The place of the row of glyph `i`.
    pub fn at(&self, i: usize) -> Option<usize> {
        self.page.walk_at(i, self.flip)
    }
}

/// The pages kept at once: the one the caret is on and its neighbours.
const KEPT_PAGES: usize = 8;

impl Pages {
    /// The rows of page `number`, whose text is `text`: made again when the text of that page is not the one they were made from
    /// (by identity: the weak handles keep the allocations, not the text, so an address cannot be reused while they are held).
    pub fn get(&mut self, number: usize, text: &Arc<PageText>) -> Rc<Page> {
        let weak = Arc::downgrade(text);
        if let Some((_, _, page)) = self.slots.iter().find(|(n, w, _)| *n == number && Weak::ptr_eq(w, &weak)) {
            return page.clone();
        }
        let page = Rc::new(Page::new(text));
        self.slots.retain(|(n, _, _)| *n != number);
        if self.slots.len() >= KEPT_PAGES {
            self.slots.remove(0);
        }
        self.slots.push((number, weak, page.clone()));
        page
    }

    /// `get` for the text of page `number` among `texts`; none when it has not arrived.
    pub fn page(&mut self, texts: &[Option<Arc<PageText>>], number: usize) -> Option<Rc<Page>> {
        let text = texts.get(number)?.as_ref()?;
        Some(self.get(number, text))
    }

    /// The rows of page `number` in the order the caret walks them from `origin`.
    pub fn walk(&mut self, texts: &[Option<Arc<PageText>>], number: usize) -> Option<Walk> {
        let page = self.page(texts, number)?;
        let flip = self.origin.filter(|o| o.0 == number).and_then(|o| page.flip_of(o.1));
        Some(Walk { page, flip })
    }
}

/// What `selection` covers on each page it touches. On one page, rows are picked when they differ from reading order between the
/// ends; across pages, and in writing that does not run left to right, it is reading order.
pub fn parts_in(texts: &[Option<Arc<PageText>>], pages: &mut Pages, selection: &Selection) -> Vec<(usize, Part)> {
    let mut parts = Vec::new();
    for page in selection.start.0..=selection.end.0 {
        let Some(text) = texts.get(page).and_then(|t| t.as_deref()) else { continue };
        let first = if page == selection.start.0 { selection.start.1 } else { 0 };
        let last = if page == selection.end.0 { selection.end.1 + 1 } else { text.glyphs.len() };
        parts.push((page, Part::Range(first..last.min(text.glyphs.len()))));
    }
    // Which text beside a figure is read first depends on where the selection began, whichever end that is.
    let flip_on = |rows: &Page, page: usize| Some(selection.origin).filter(|o| o.0 == page).and_then(|o| rows.flip_of(o.1));
    if parts.len() > 1 {
        let (first, last) = (selection.start.0, selection.end.0);
        for (page, part) in &mut parts {
            // The first page from the start to its end, the last from its beginning to the end, in the order the caret walks the page.
            let ends = |rows: &Page, flip: Option<usize>| {
                let (head, tail) = (rows.walk_row(0, flip), rows.walk_row(rows.sequence.len().checked_sub(1)?, flip));
                match (*page == first, *page == last) {
                    (true, false) => tail.and_then(|r| r.last()).map(|&end| (selection.start.1, end)),
                    (false, true) => head.and_then(|r| r.first()).map(|&start| (start, selection.end.1)),
                    _ => None,
                }
            };
            let Some(text) = texts.get(*page).and_then(|t| t.as_deref()) else { continue };
            if let Some(rows) = pages.page(texts, *page)
                && let flip = flip_on(&rows, *page)
                && let Some((a, b)) = ends(&rows, flip)
                && let Some((picked, wrapped)) = between_with(text, &rows, a, b, false, flip)
                && let Part::Range(range) = &*part
                && (wrapped.is_some() || !plain(&rows, &picked, range))
            {
                *part = Part::picked(picked, wrapped);
            }
        }
    }
    if let [(page, Part::Range(range))] = parts.as_slice()
        && let Some(text) = texts.get(*page).and_then(|t| t.as_deref())
    {
        let ((pa, a), (pb, b)) = selection.ends();
        if pa == *page
            && pb == *page
            && let Some(rows) = pages.page(texts, *page)
            && let Some((picked, wrapped)) = between_with(text, &rows, a, b, selection.linewise, flip_on(&rows, *page))
            && (wrapped.is_some() || !plain(&rows, &picked, range))
            && let part = Part::picked(picked, wrapped)
        {
            return vec![(*page, part)];
        }
    }
    parts
}

/// What lies between glyphs `a` and `b` of one page: rows when they differ from reading order (see `between`), else the range.
pub fn part_between(text: &PageText, page: &Page, a: usize, b: usize, whole: bool) -> Part {
    let last = text.glyphs.len().saturating_sub(1);
    let range = a.min(b).min(last)..a.max(b).min(last) + 1;
    // The selection began at `a`.
    match between_with(text, page, a, b, whole, page.flip_of(a)) {
        Some((rows, wrapped)) if wrapped.is_some() || !plain(page, &rows, &range) => Part::picked(rows, wrapped),
        _ => Part::Range(range),
    }
}

/// `parts_in` with no rows kept.
#[cfg(test)]
pub fn parts(texts: &[Option<Arc<PageText>>], selection: &Selection) -> Vec<(usize, Part)> {
    parts_in(texts, &mut Pages::default(), selection)
}

/// The parts of the last selection asked for, kept while the selection and the text of its pages stay the same: they are asked for
/// on every frame the selection is shown. With them, the number of characters `y` copies, which costs more to find.
#[derive(Default)]
pub struct PartsCache {
    key: Option<(Selection, Vec<Option<Weak<PageText>>>)>,
    parts: Vec<(usize, Part)>,
    copied: Option<(bool, usize)>,
}

impl PartsCache {
    /// `parts_in(texts, pages, selection)`, recomputed when `selection` or the text of a page it touches (by identity) is not what it was.
    pub fn get(&mut self, texts: &[Option<Arc<PageText>>], pages: &mut Pages, selection: &Selection) -> Vec<(usize, Part)> {
        // Weak handles keep the allocations (not the text) alive, so an address cannot be reused by another text while they are held.
        let identity: Vec<Option<Weak<PageText>>> =
            (selection.start.0..=selection.end.0).map(|p| texts.get(p).and_then(Option::as_ref).map(Arc::downgrade)).collect();
        let same = |a: &[Option<Weak<PageText>>], b: &[Option<Weak<PageText>>]| {
            a.len() == b.len()
                && a.iter().zip(b).all(|(x, y)| match (x, y) {
                    (Some(x), Some(y)) => Weak::ptr_eq(x, y),
                    (None, None) => true,
                    _ => false,
                })
        };
        if self.key.as_ref().is_none_or(|(s, i)| s != selection || s.origin != selection.origin || !same(i, &identity)) {
            self.parts = parts_in(texts, pages, selection);
            self.key = Some((*selection, identity));
            self.copied = None;
        }
        self.parts.clone()
    }

    /// The number of characters copied for the selection `get` was last asked about, when `reflow` is as it was when it was counted.
    pub fn copied(&self, reflow: bool) -> Option<usize> {
        self.copied.filter(|(r, _)| *r == reflow).map(|(_, n)| n)
    }

    /// Keeps the number of characters copied for the selection `get` was last asked about.
    pub fn set_copied(&mut self, reflow: bool, chars: usize) {
        self.copied = Some((reflow, chars));
    }
}

/// Whether the glyphs `rows` are what reading order gives for `range`, in the order the caret passes them: the same glyphs, and none of
/// them in a figure with the paragraph that wraps round it, whose order is the page's rather than the text's.
fn plain(page: &Page, rows: &[usize], range: &Range<usize>) -> bool {
    let in_float = |g: &usize| page.sequence_of.get(*g).is_some_and(|r| page.floats.iter().any(|f| f.paragraph.contains(r) || f.text.contains(r)));
    // Blocks side by side (see `Divider`) are read one after the other, whatever order the text has them in.
    let in_order = page.dividers.is_empty() || {
        let at: Vec<usize> = rows.iter().filter_map(|&g| page.sequence_of.get(g).copied().filter(|&r| r != usize::MAX)).collect();
        at.windows(2).all(|w| w[0] <= w[1])
    };
    same_glyphs(rows, range) && in_order && !rows.iter().any(in_float)
}

fn same_glyphs(rows: &[usize], range: &Range<usize>) -> bool {
    // Rows are ascending and distinct, so the same length and ends make the same glyphs.
    rows.len() == range.len() && rows.first() == Some(&range.start) && rows.last().map(|l| l + 1) == Some(range.end)
}

/// The glyphs between glyphs `a` and `b` as the caret passes them (`Page::sequence`): from the upper end to the end of its row, the
/// rows between, and the lower row up to the lower end, a cell that wraps one stop whose lines go one after the other; when `whole`,
/// the rows of both ends from one side to the other. So the selection is what `l` goes over from one end to the other, and what `h`
/// goes over coming back. `None` when an end is not a glyph of the page. Turned text is passed in the order the caret does.
#[cfg(test)]
pub fn between(text: &PageText, page: &Page, a: usize, b: usize, whole: bool) -> Option<Vec<usize>> {
    between_with(text, page, a, b, whole, page.flip_of(a)).map(|(rows, _)| rows)
}

/// `between` with the text of the float `flip` read before its paragraph (see `Page::rank`), and that float, if the glyphs picked
/// are of both its paragraph and its text: the order they are copied in is not reading order then.
pub fn between_with(text: &PageText, page: &Page, a: usize, b: usize, whole: bool, flip: Option<usize>) -> Option<(Vec<usize>, Option<usize>)> {
    text.glyphs.get(a.max(b))?;
    let (at_a, at_b) = (page.position(a, flip)?, page.position(b, flip)?);
    let ends = |at: (usize, usize, bool)| (!whole).then_some(at.1);
    let after = |at: (usize, usize, bool)| (!whole).then_some(at.1 + usize::from(at.2));
    let (upper, lower) = if at_a <= at_b { (at_a, at_b) } else { (at_b, at_a) };
    let (from, to) = (ends(upper), after(lower));
    let mut picked = Vec::new();
    for w in upper.0..=lower.0 {
        let row = page.walk_row(w, flip).map(Vec::as_slice).unwrap_or_default();
        let start = if w == upper.0 { from } else { None };
        let end = if w == lower.0 { to } else { None }.unwrap_or(row.len()).max(start.unwrap_or(0));
        picked.extend(row.get(start.unwrap_or(0)..end).unwrap_or_default());
    }
    picked.extend([a, b]);
    picked.sort_unstable();
    picked.dedup();
    // Both the paragraph's rows and the text's: the walk's first rows of the float are its text.
    let mixed = flip.and_then(|k| page.floats.get(k)).is_some_and(|f| {
        let first = f.paragraph.start + f.text.len();
        upper.0 < first && lower.0 >= first
    });
    Some((with_blanks(text, picked), flip.filter(|_| mixed)))
}

/// `glyphs` (ascending) with the blank glyphs between two of them with nothing else between: the spaces of the text they make.
fn with_blanks(text: &PageText, glyphs: Vec<usize>) -> Vec<usize> {
    let blank = |i: usize| text.glyphs.get(i).is_none_or(|g| g.text.trim().is_empty());
    let mut out = Vec::with_capacity(glyphs.len());
    for (k, &g) in glyphs.iter().enumerate() {
        out.push(g);
        if let Some(&next) = glyphs.get(k + 1)
            && (g + 1..next).all(blank)
        {
            out.extend(g + 1..next);
        }
    }
    out
}

/// The two glyphs `between` takes rows from for two words (each as its first and last glyph in reading order) picked in turn:
/// the upper word's first and the lower word's last, in the order the caret walks the page for a selection begun at the first word.
#[cfg(test)]
pub fn word_ends(text: &PageText, unit: (usize, usize), to: (usize, usize)) -> (usize, usize) {
    let page = Page::new(text);
    word_ends_with(&page, page.flip_of(unit.0), unit, to)
}

/// `word_ends` with the text of the float `flip` read before its paragraph (see `Page::rank`): the same order `between_with` uses
/// to tell the upper end from the lower, so that both words are whole whichever way round and whichever block they are in.
pub fn word_ends_with(page: &Page, flip: Option<usize>, unit: (usize, usize), to: (usize, usize)) -> (usize, usize) {
    // A word's first and last glyphs where the caret passes them.
    let extent = |(i, j): (usize, usize)| {
        let at = |g: usize| page.position(g, flip).map(|p| (p, g));
        let places = (i.min(j)..=i.max(j)).filter_map(at);
        places.clone().min().zip(places.max())
    };
    match (extent(unit), extent(to)) {
        (Some(u), Some(t)) if t.0 < u.0 => (t.0.1, u.1.1),
        (Some(u), Some(t)) => (u.0.1, t.1.1),
        _ if to.0 > unit.0 => (unit.0, to.1),
        _ => (to.0, unit.1),
    }
}

/// The gutters between columns of running text among the lines that reach between `top` and `bottom`, left to right, as their
/// left and right edges. A gutter is a strip no glyph of those lines crosses, at least `GUTTER_WIDTH` line heights wide, with a
/// column of running text on one side or both: the gaps between table cells have short cells, or several to a row, beside them.
fn column_gutters(lines: &[Line], top: f32, bottom: f32, height: f32) -> Vec<(f32, f32)> {
    let within: Vec<&Line> = lines.iter().filter(|l| l.rect[3] >= top && l.rect[1] <= bottom).collect();
    // A header, a footer or a wide caption runs across the gutter and would cover it.
    let near: Vec<&Line> = within.iter().copied().filter(|l| !spans_columns(l, &within, height)).collect();
    let gaps = x_gaps(&near, height);
    let stretches = stretches_of(&near, &gaps);
    // A gap, when a stretch beside it is a column of running text and not the cells of a table (see `flanked`).
    let column = |j: usize| {
        let side = |j: Option<usize>| j.and_then(|j| stretches.get(j)).map(Vec::as_slice);
        running_text(&stretches[j]) && !flanked(&stretches[j], side(j.checked_sub(1)), side(Some(j + 1)))
    };
    (0..gaps.len()).filter(|&k| column(k) || column(k + 1)).map(|k| gaps[k]).collect()
}

/// The gaps between the horizontal extents of `lines`, left to right, at least `NARROW_GUTTER` line heights wide: lines joining cells
/// on one baseline cover the gaps between them.
fn x_gaps(lines: &[&Line], height: f32) -> Vec<(f32, f32)> {
    let mut spans: Vec<(f32, f32)> = lines.iter().map(|l| (l.rect[0], l.rect[2])).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut gaps = Vec::new();
    let mut covered = f32::NEG_INFINITY;
    for (x0, x1) in spans {
        if covered.is_finite() && x0 - covered >= height * NARROW_GUTTER {
            gaps.push((covered, x0));
        }
        covered = covered.max(x1);
    }
    gaps
}

/// The stretches between `gaps`, left to right: the lines of one, none crossing a gap.
fn stretches_of<'a>(lines: &[&'a Line], gaps: &[(f32, f32)]) -> Vec<Vec<&'a Line>> {
    let stretch = |j: usize| -> Vec<&'a Line> {
        let from = if j == 0 { f32::NEG_INFINITY } else { gaps[j - 1].1 };
        let to = gaps.get(j).map_or(f32::INFINITY, |g| g.0);
        lines.iter().copied().filter(|l| l.rect[0] >= from && l.rect[2] <= to).collect()
    };
    (0..=gaps.len()).map(stretch).collect()
}

/// A gutter that runs down a stretch of the page, between `left` and `right`, from `top` to `bottom` (see `page_gutters`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gutter {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

/// The gutters of the page, found down its height and not within a few lines of a row: each is a strip at least `NARROW_GUTTER`
/// line heights wide that no line crosses, with a paragraph on each side of it somewhere (see `paragraph_beside`: a paragraph
/// beside a figure is no column) and no table's wrapped column on a side (see `flanked`). A line that crosses a strip ends it, and
/// the strip may start again below (a figure or a heading across the page), as a header or a footer does. Where two columns each
/// switch between paragraphs and tables, a row in a table has no paragraph near it to tell the gutter from a gap between cells;
/// the rest of the strip does.
fn page_gutters(lines: &[Line]) -> Vec<Gutter> {
    let mut heights: Vec<f32> = lines.iter().map(Line::height).collect();
    heights.sort_by(f32::total_cmp);
    let Some(&height) = heights.get(heights.len() / 2) else { return Vec::new() };
    let mut kept: Vec<&Line> = lines.iter().collect();
    kept.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    let mut found: Vec<Gutter> = Vec::new();
    for (left, right) in strip_candidates(&kept, height) {
        for (from, to, segment) in strip_segments(&kept, left, right) {
            for g in chunk_gutters(&segment, height) {
                let g = Gutter { top: g.top.max(from), bottom: g.bottom.min(to), ..g };
                let same = |o: &Gutter| o.left < g.right && g.left < o.right && o.top < g.bottom && g.top < o.bottom;
                if g.left < right && left < g.right && !found.iter().any(same) {
                    found.push(Gutter { left: g.left.max(left), right: g.right.min(right), ..g });
                }
            }
        }
    }
    found
}

/// The gaps among `GUTTER_WINDOW` lines in a row (`kept`, from the top), the ones that overlap one another merged as the stretch
/// they share: the places a gutter may be.
fn strip_candidates(kept: &[&Line], height: f32) -> Vec<(f32, f32)> {
    let mut found: Vec<(f32, f32)> = Vec::new();
    for window in kept.windows(GUTTER_WINDOW.min(kept.len()).max(1)) {
        for (left, right) in x_gaps(window, height) {
            let shared = |o: &(f32, f32)| o.1.min(right) - o.0.max(left) >= height * NARROW_GUTTER;
            match found.iter_mut().find(|o| shared(o)) {
                Some(o) => *o = (o.0.max(left), o.1.min(right)),
                None => found.push((left, right)),
            }
        }
    }
    found
}

/// The lines of `kept` (from the top) that are beside the strip from `left` to `right`, in the stretches of the page between those
/// that cross it, each with the top and the bottom of the stretch: the stretches of the strip.
fn strip_segments<'a>(kept: &[&'a Line], left: f32, right: f32) -> Vec<(f32, f32, Vec<&'a Line>)> {
    let mut segments = Vec::new();
    let (mut from, mut inside): (f32, Vec<&'a Line>) = (f32::NEG_INFINITY, Vec::new());
    for &l in kept {
        if l.rect[0] < right && l.rect[2] > left {
            // A line that starts above the bottom of the one before it leaves no stretch between them.
            let taken = std::mem::take(&mut inside);
            if !taken.is_empty() && from < l.rect[1] {
                segments.push((from, l.rect[1], taken));
            }
            from = from.max(l.rect[3]);
        } else {
            inside.push(l);
        }
    }
    if !inside.is_empty() {
        segments.push((from, f32::INFINITY, inside));
    }
    segments
}

/// The gutters among `lines`, a stretch of the page that no line crosses the strip of a gutter in (see `page_gutters`).
fn chunk_gutters(lines: &[&Line], height: f32) -> Vec<Gutter> {
    let gaps = x_gaps(lines, height);
    let stretches = stretches_of(lines, &gaps);
    let top = lines.iter().map(|l| l.rect[1]).fold(f32::INFINITY, f32::min);
    let bottom = lines.iter().map(|l| l.rect[3]).fold(f32::NEG_INFINITY, f32::max);
    let column = |j: usize| {
        let side = |j: Option<usize>| j.and_then(|j| stretches.get(j)).map(Vec::as_slice);
        paragraph_beside(&stretches[j]) && !flanked(&stretches[j], side(j.checked_sub(1)), side(Some(j + 1)))
    };
    (0..gaps.len()).filter(|&k| column(k) && column(k + 1)).map(|k| Gutter { left: gaps[k].0, right: gaps[k].1, top, bottom }).collect()
}

/// Whether some of `lines`, one to a row and not cells, are a paragraph: a run of lines close together that is running text.
fn paragraph_beside(lines: &[&Line]) -> bool {
    let mut by_y: Vec<&Line> = lines.to_vec();
    by_y.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    let mut cells = vec![false; by_y.len()];
    for k in 0..by_y.len() {
        cells[k] |= by_y[k].gaps > 0;
        for j in k + 1..by_y.len() {
            if by_y[j].rect[1] >= by_y[k].rect[3] {
                break;
            }
            if same_row(&by_y[j].rect, &by_y[k].rect) {
                cells[j] = true;
                cells[k] = true;
            }
        }
    }
    let alone: Vec<&Line> = by_y.iter().zip(&cells).filter(|(_, c)| !**c).map(|(l, _)| *l).collect();
    let mut start = 0;
    (1..=alone.len()).any(|k| {
        if k < alone.len() && alone[k].rect[1] - alone[k - 1].rect[3] <= alone[k].height() * BLOCK_GAP {
            return false;
        }
        let run = &alone[start..k];
        start = k;
        running_text(run)
    })
}

/// The lines reaching between `top` and `bottom` that run across a gutter (see `spans_columns`).
fn spanning_lines(lines: &[Line], top: f32, bottom: f32, height: f32) -> Vec<Line> {
    let within: Vec<&Line> = lines.iter().filter(|l| l.rect[3] >= top && l.rect[1] <= bottom).collect();
    within.iter().copied().filter(|l| spans_columns(l, &within, height)).copied().collect()
}

/// Whether `line` runs across a gutter: among the narrower lines it overlaps, and that are not on its row, two with a gap between
/// them that it covers. Wide lines are left out, so that a header and a footer do not hide each other's gutter.
fn spans_columns(line: &Line, among: &[&Line], height: f32) -> bool {
    let width = line.rect[2] - line.rect[0];
    let mut beside: Vec<(f32, f32)> = among
        .iter()
        .filter(|o| o.rect[0] < line.rect[2] && o.rect[2] > line.rect[0] && (o.rect[2] - o.rect[0]) < width * SPANNED_SHARE)
        .filter(|o| !same_row(&o.rect, &line.rect))
        .map(|o| (o.rect[0], o.rect[2]))
        .collect();
    beside.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut covered = f32::NEG_INFINITY;
    for (x0, x1) in beside {
        if covered.is_finite() && x0 - covered >= height * GUTTER_WIDTH && line.rect[0] < covered && line.rect[2] > x0 {
            return true;
        }
        covered = covered.max(x1);
    }
    false
}

/// Whether most of `column` has a short cell on its row on both sides, in the stretches `left` and `right` of the lines beyond its
/// neighbouring gutters (none: the margin, which has no cells): a column of a table's cells that wrap (a formula between a label
/// and a value), and not a column of running text, whose neighbours are other columns, which are no cells, or the margin. The lines
/// close under a flanked one carry on its cell and are flanked with it, when they are at most `WRAP_LINES` and another line follows
/// them, not so close: a cell ends, where a paragraph beside a heading goes on.
fn flanked(column: &[&Line], left: Option<&[&Line]>, right: Option<&[&Line]>) -> bool {
    let (left, right) = (left.filter(|side| !running_text(side)), right.filter(|side| !running_text(side)));
    let cells = |side: Option<&[&Line]>, l: &Line| side.is_some_and(|side| side.iter().any(|o| same_row(&o.rect, &l.rect)));
    let mut sorted: Vec<&&Line> = column.iter().collect();
    sorted.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    let tight = |k: usize| sorted[k + 1].rect[1] - sorted[k].rect[3] <= sorted[k + 1].height() * WRAP_GAP;
    let mut flanks = 0;
    let mut k = 0;
    while k < sorted.len() {
        if !(cells(left, sorted[k]) && cells(right, sorted[k])) {
            k += 1;
            continue;
        }
        let mut end = k;
        while end + 1 < sorted.len() && tight(end) && end - k < WRAP_LINES {
            end += 1;
        }
        // The cell ends before the next line, which is not close under it.
        let ended = end + 1 < sorted.len() && !tight(end);
        let taken = if ended { end } else { k };
        flanks += taken - k + 1;
        k = taken + 1;
    }
    flanks * 2 > column.len()
}

/// Whether `lines` are a column of running text: enough of them, one to a row, wide, and most aligned at both edges.
fn running_text(lines: &[&Line]) -> bool {
    if lines.len() < COLUMN_LINES {
        return false;
    }
    let (x0, x1) = lines.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), l| (a.min(l.rect[0]), b.max(l.rect[2])));
    let width = x1 - x0;
    let tallest = lines.iter().map(|l| l.height()).fold(0.0, f32::max);
    let starts = lines.iter().filter(|l| l.rect[0] <= x0 + width * COLUMN_RAG).count();
    let ends = lines.iter().filter(|l| l.rect[2] >= x1 - width * COLUMN_RAG).count();
    // Lines of a paragraph follow one another closely; the labels of a table's rows are a row apart, whatever they line up with.
    let mut by_y: Vec<&&Line> = lines.iter().collect();
    by_y.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]));
    let close = by_y.windows(2).filter(|w| w[1].rect[1] - w[0].rect[3] <= w[1].height() * BLOCK_GAP).count();
    // The checks that cost most come last.
    width >= tallest * COLUMN_EMS
        && starts * 2 >= lines.len()
        && ends * 2 >= lines.len()
        && close * 2 >= by_y.len() - 1
        && lines.iter().enumerate().all(|(k, a)| lines.iter().skip(k + 1).all(|b| !same_row(&a.rect, &b.rect)))
}

/// Whether `o` is a turned line (a plot's axis label) next to `l`: much taller than wide, and taller than `TURNED_BASE` lines like `l`.
/// It has no text beside it, and it is no base of the text level with it.
fn is_turned_for(o: &Line, l: &Line) -> bool {
    o.height() > (o.rect[2] - o.rect[0]) * 2.0 && o.height() > l.height() * TURNED_BASE
}

/// Whether line `k` is a superscript, subscript or limit: shorter than a line it touches and overlaps in height, and not as wide as
/// a column of text (the next line of a paragraph, beside a line made tall by a formula, is not). It is no row of its own to stop at.
fn is_script(lines: &[Line], k: usize) -> bool {
    let l = &lines[k];
    if l.rect[2] - l.rect[0] >= l.height() * COLUMN_EMS {
        return false;
    }
    lines.iter().enumerate().any(|(m, o)| {
        let overlap = l.rect[3].min(o.rect[3]) - l.rect[1].max(o.rect[1]);
        let apart = (l.rect[0].max(o.rect[0]) - l.rect[2].min(o.rect[2])).max(0.0);
        // A turned line (a plot's axis label) is no base: the text level with it is not its script.
        m != k && l.height() < o.height() * SCRIPT_HEIGHT && overlap > l.height() * SCRIPT_OVERLAP && apart <= o.height() && !is_turned_for(o, l)
    })
}

/// The line `j` (`down`) or `k` goes to from line `from`, as an index in `lines`: on the nearest row below or above, within
/// `NEAR_LINES` line heights, among the lines that share some width with it or reach the caret's column `x`, the one nearest `x`.
/// A line in a table's row (it has a cell beside it) looks `TABLE_LINES` line heights far, for the row of a table above or below
/// that is tall. Superscripts and the like are not rows. `None` when there is none.
#[cfg(test)]
pub fn line_beside(lines: &[Line], from: usize, down: bool, x: f32) -> Option<usize> {
    line_beside_in(lines, lines, from, down, x, &|_| true)
}

/// `line_beside` with `rows`, the lines with the boxes of their whole cells (see `row_lines`): a line in a row of a cell beside the
/// nearest one is one to pick from, though its own line is a little further.
fn line_beside_in(lines: &[Line], rows: &[Line], from: usize, down: bool, x: f32, keep: &dyn Fn(usize) -> bool) -> Option<usize> {
    beside_within(lines, rows, from, down, x, NEAR_LINES, keep).or_else(|| {
        let cells = has_cell_beside(lines, from);
        cells.then(|| beside_within(lines, rows, from, down, x, TABLE_LINES, keep)).flatten()
    })
}

/// `line_beside` with the lines at most `reach` line heights from the foot (head) of line `from`, and only those `keep` accepts.
fn beside_within(lines: &[Line], rows: &[Line], from: usize, down: bool, x: f32, reach: f32, keep: &dyn Fn(usize) -> bool) -> Option<usize> {
    let cur = lines.get(from)?;
    let ahead = |l: &Line| if down { l.centre_y() > cur.centre_y() } else { l.centre_y() < cur.centre_y() };
    let gap = |l: &Line| if down { l.rect[1] - cur.rect[3] } else { cur.rect[1] - l.rect[3] };
    let overlaps = |l: &Line| (l.rect[0] < cur.rect[2] && cur.rect[0] < l.rect[2]) || (l.rect[0]..=l.rect[2]).contains(&x);
    let candidates: Vec<(usize, f32)> = lines
        .iter()
        .enumerate()
        .filter(|(k, l)| *k != from && ahead(l) && overlaps(l) && !same_row(&l.rect, &cur.rect) && gap(l) <= cur.height() * reach)
        .filter(|(k, _)| keep(*k) && !is_script(lines, *k))
        .map(|(k, l)| (k, (l.centre_y() - cur.centre_y()).abs()))
        .collect();
    let nearest = candidates.iter().map(|c| c.1).fold(f32::INFINITY, f32::min);
    // The cell beside the nearest line, on the row of its cell, but not under or over it: its row, whatever its own lines.
    let first = candidates.iter().find(|c| c.1 == nearest).map(|c| c.0);
    let beside_first = |k: usize| {
        first
            .is_some_and(|f| same_row(&rows[k].rect, &rows[f].rect) && (lines[k].rect[2] <= lines[f].rect[0] || lines[k].rect[0] >= lines[f].rect[2]))
    };
    let dx = |l: &Line| {
        if x < l.rect[0] { l.rect[0] - x } else { (x - l.rect[2]).max(0.0) }
    };
    candidates
        .into_iter()
        .filter(|c| c.1 <= nearest + cur.height() * NEXT_ROW || beside_first(c.0))
        .min_by(|a, b| dx(&lines[a.0]).total_cmp(&dx(&lines[b.0])).then(a.1.total_cmp(&b.1)))
        .map(|c| c.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page from pieces of text, each `(text, x, y)` its own line in the order given, glyphs 6 wide and 8 tall.
    fn page(pieces: &[(&str, f32, f32)]) -> PageText {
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
        PageText { glyphs, line_of, space_before }
    }

    /// A table read column by column, as pdfcraft reads Table 4 of the KAN paper: the label column, the caption, then the
    /// value column. Row "b" has a cell that wraps onto a second line, and row "a" a fraction beside its label.
    fn table() -> PageText {
        page(&[
            ("a", 0.0, 10.0),
            ("num", 30.0, 7.0),
            ("den", 30.0, 13.0),
            ("b first", 0.0, 30.0),
            ("wrapped", 12.0, 40.0),
            ("c", 0.0, 60.0),
            ("Table 1: a caption under the table", 0.0, 90.0),
            ("1.5", 200.0, 10.0),
            ("2.5", 200.0, 30.0),
            ("3.5", 200.0, 60.0),
        ])
    }

    /// A table like the formulas of a paper: a column of labels a row apart, a column of formulas that wrap onto two or three
    /// lines, and a column of accuracies, with the labels of two groups between their rows. Read column by column, the
    /// accuracies after the caption.
    fn wrapped_formulas() -> PageText {
        let formula = "formula with some terms in it..";
        let mut pieces: Vec<(&str, f32, f32)> =
            vec![("Text above the table.", 0.0, -30.0), ("System Origin Formula Accuracy", 0.0, 10.0), ("GAAM", 0.0, 68.0), ("MAAM", 0.0, 190.0)];
        let rows = [(40.0, 2), (80.0, 3), (120.0, 2), (160.0, 3), (200.0, 2), (240.0, 3)];
        pieces.extend(rows.iter().map(|&(y, _)| ("KAN man (n)", 45.0, y)));
        for &(y, lines) in &rows {
            pieces.extend((0..lines).map(|n| (formula, 140.0, y + n as f32 * 8.5)));
        }
        pieces.push(("Table 5: Formulas of two systems", 0.0, 290.0));
        pieces.extend(rows.iter().map(|&(y, _)| ("97.7%", 340.0, y)));
        page(&pieces)
    }

    /// The first glyph of the label of the `n`th row of `wrapped_formulas`, and of its accuracy.
    fn row_of_wrapped_formulas(text: &PageText, n: usize) -> (usize, usize) {
        let first = |s: &str| (0..text.glyphs.len()).filter(|&g| text.glyphs[g].text == s).nth(n).unwrap();
        (first("K"), first("%"))
    }

    /// Table 5 of 2404.19756 (page 28) as the PDF lays it out: each piece of text with its rectangle on the page, in the order of the text layer.
    fn table_5() -> PageText {
        rects(&[
            ("Sys", [115.2, 75.8, 135.8, 82.8]),                                                                  // k0
            ("GAAM", [114.8, 94.5, 136.2, 101.5]),                                                                // k1
            ("Ori", [172.0, 75.8, 190.2, 82.8]),                                                                  // k2
            ("The", [171.0, 89.1, 191.2, 96.1]),                                                                  // k3
            ("KANau", [166.6, 101.9, 195.6, 108.9]),                                                              // k4
            ("The", [171.0, 115.2, 191.2, 122.2]),                                                                // k5
            ("KANau", [166.6, 128.2, 195.6, 135.2]),                                                              // k6
            ("MobilityEdg", [225.4, 75.8, 291.4, 82.8]),                                                          // k7
            ("αE+2λ−2=0", [225.4, 89.1, 276.5, 96.1]),                                                            // k8
            ("1.52E2+21.06αE+0.66E+3.55α2+0.xxxxx", [226.1, 101.3, 433.2, 109.1]),                                // k9
            ("E+exp(p)−λcos", [225.4, 115.4, 301.4, 122.4]),                                                      // k10
            ("13.99sin(0.28sin(0.87λ+2.22)−0xxxxxxxxxx", [225.4, 128.4, 464.2, 135.4]),                           // k11
            ("0.13)−8.14)−16.74+43.08exp(−0.xxxxxxxxxx", [225.4, 135.2, 464.2, 143.1]),                           // k12
            ("0.63arctan(0.54λ−0", [225.4, 142.9, 333.7, 150.7]),                                                 // k13
            ("KANman(step2", [145.4, 156.5, 216.8, 163.5]),                                                       // k14
            ("4.19(0.28sin(0.97λ+2.17)−0.77axxxxxxxxxx", [225.4, 156.8, 464.2, 163.7]),                           // k15
            ("0.35)2−28.93+39.27exp(−0.6(0.2xxxxxxxxxx", [225.4, 164.0, 464.2, 172.5]),                           // k16
            ("0.51)+0.83arctan(0.54λ", [225.4, 172.3, 357.4, 180.1]),                                             // k17
            ("KANman(step3", [145.4, 185.9, 216.8, 192.9]),                                                       // k18
            ("−4.63E−10.25(−0.94sin(0.97λ−6.xxxxxxxxxx", [225.4, 185.3, 464.2, 193.1]),                           // k19
            ("11.78sin(0.76p−1.41)+22.49arctxx", [225.4, 193.8, 416.4, 200.8]),                                   // k20
            ("KANman(step4A)6.92E−6.23(−0.92xxxxxxxxxxxxxxxxxxxxxx", [152.6, 206.0, 464.2, 213.8]),               // k21
            ("12.96cosh2(0.53p+0.", [225.4, 214.1, 337.4, 222.5]),                                                // k22
            ("KANman(step4B)7.25E−8.81(−0.83xxxxxxxxxxxxxxxxxxxxxx", [152.8, 227.7, 464.2, 235.6]),               // k23
            ("0.86)2+10", [225.4, 235.4, 281.0, 243.2]),                                                          // k24
            ("Table5:Symbolicformulasfortwosxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", [108.0, 251.5, 504.0, 260.4]), // k25
            ("one", [108.0, 261.4, 126.7, 270.4]),                                                                // k26
            ("Accu", [472.8, 75.8, 499.5, 82.8]),                                                                 // k27
            ("99.", [477.2, 89.1, 495.2, 96.1]),                                                                  // k28
            ("99.", [477.2, 102.1, 495.2, 109.1]),                                                                // k29
            ("98.", [477.2, 115.4, 495.2, 122.4]),                                                                // k30
            ("97.", [477.2, 128.4, 495.2, 135.4]),                                                                // k31
            ("MAAM", [114.2, 146.9, 136.8, 153.9]),                                                               // k32
            ("97.", [477.2, 156.8, 495.2, 163.7]),                                                                // k33
            ("97.", [477.2, 186.2, 495.2, 193.1]),                                                                // k34
            ("96.", [477.2, 206.8, 495.2, 213.8]),                                                                // k35
            ("95.", [477.2, 228.6, 495.2, 235.6]),                                                                // k36
        ])
    }

    #[test]
    fn an_accuracy_beside_a_wrapped_formula_is_in_the_row_of_its_label_and_not_after_the_caption() {
        let text = table_5();
        let page = Page::new(&text);
        let first_at = |y: f32| (0..text.glyphs.len()).find(|&g| (text.glyphs[g].rect[1] - y).abs() < 0.5).unwrap();
        let caption = page.sequence_at(first_at(251.5)).unwrap();
        // The labels KAN man (step 2) to (step 4B), each with the accuracy that stands level with the first line of its formula.
        for (label, accuracy) in [(156.5, 156.7), (185.9, 186.2), (206.0, 206.8), (227.7, 228.6)] {
            let row = page.sequence_at(first_at(label)).unwrap();
            let x = (0..text.glyphs.len()).find(|&g| (text.glyphs[g].rect[1] - accuracy).abs() < 0.5 && text.glyphs[g].rect[0] > 470.0).unwrap();
            assert_eq!(page.sequence_at(x), Some(row), "the accuracy level with the label at y {label} is in its row");
            assert!(row < caption, "the row at y {label} comes before the caption");
        }
    }

    #[test]
    fn a_selection_from_a_table_row_up_to_the_text_above_is_only_the_slice_between_them() {
        let text = wrapped_formulas();
        let page = Page::new(&text);
        let (label, _) = row_of_wrapped_formulas(&text, 2);
        let above = glyph(&text, "Text");
        let row = page.sequence_at(label).unwrap();
        let texts = [Some(Arc::new(text.clone()))];
        // The anchor is in the row, the caret above the table: the order the glyphs are in the text layer is not the walk order.
        let mut selection = Selection::new((0, above), (0, label));
        selection.origin = (0, label);
        let parts = parts_in(&texts, &mut Pages::default(), &selection);
        let picked: Vec<usize> = parts.iter().flat_map(|(_, p)| p.glyphs()).collect();
        assert!(picked.contains(&above) && picked.contains(&label));
        for &g in &picked {
            assert!(page.sequence_at(g).is_some_and(|r| r <= row), "glyph {g} is below the anchor's row");
        }
        let below = row_of_wrapped_formulas(&text, 5).0;
        assert!(!picked.contains(&below));
    }

    #[test]
    fn a_selection_from_a_table_row_to_the_page_before_is_only_the_slice_between_them() {
        let table = wrapped_formulas();
        let rows = Page::new(&table);
        let (label, _) = row_of_wrapped_formulas(&table, 2);
        let row = rows.sequence_at(label).unwrap();
        let before = page(&[("The end of the page before.", 0.0, 0.0)]);
        let end = before.glyphs.len() - 1;
        let texts = [Some(Arc::new(before)), Some(Arc::new(table.clone()))];
        let mut selection = Selection::new((0, end), (1, label));
        selection.origin = (1, label);
        let parts = parts_in(&texts, &mut Pages::default(), &selection);
        let picked: Vec<usize> = parts.iter().filter(|(p, _)| *p == 1).flat_map(|(_, p)| p.glyphs()).collect();
        assert!(picked.contains(&label));
        for &g in &picked {
            assert!(rows.sequence_at(g).is_some_and(|r| r <= row), "glyph {g} is below the anchor's row");
        }
        assert!(!picked.contains(&row_of_wrapped_formulas(&table, 5).0));
    }

    #[test]
    fn parts_are_recomputed_for_a_new_text_in_the_place_of_an_old_one() {
        let selection = Selection::new((0, 0), (0, 1));
        let mut cache = PartsCache::default();
        let first = Arc::new(page(&[("ab", 0.0, 0.0)]));
        let glyphs = |parts: &[(usize, Part)]| parts.iter().map(|(_, p)| p.glyphs().len()).sum::<usize>();
        assert_eq!(glyphs(&cache.get(&[Some(first.clone())], &mut Pages::default(), &selection)), 2);
        drop(first);
        let second = Arc::new(page(&[("x", 0.0, 0.0)]));
        assert_eq!(glyphs(&cache.get(&[Some(second)], &mut Pages::default(), &selection)), 1);
    }

    fn between(text: &PageText, a: usize, b: usize, whole: bool) -> Option<Vec<usize>> {
        super::between(text, &Page::new(text), a, b, whole)
    }

    /// Whether the selection from `a` to `b` is the range of reading order between them.
    fn is_reading_order(text: &PageText, a: usize, b: usize) -> bool {
        part_between(text, &Page::new(text), a, b, false) == Part::Range(a.min(b)..a.max(b) + 1)
    }

    fn glyph(text: &PageText, s: &str) -> usize {
        let chars: Vec<char> = s.chars().collect();
        (0..text.glyphs.len())
            .find(|&i| chars.iter().enumerate().all(|(k, c)| text.glyphs.get(i + k).is_some_and(|g| g.text == c.to_string())))
            .unwrap()
    }

    fn picked_text(text: &PageText, rows: &[usize]) -> String {
        rows.iter().map(|&i| text.glyphs[i].text.as_str()).collect()
    }

    #[test]
    fn from_one_row_to_another_takes_the_rows_between_and_not_what_reading_order_puts_there() {
        let text = table();
        let (a, c) = (glyph(&text, "a"), glyph(&text, "c"));
        let rows = between(&text, a, c, false).unwrap();
        let got = picked_text(&text, &rows);
        for inside in ["num", "den", "b first", "wrapped", "1.5", "2.5"] {
            assert!(got.contains(inside), "{inside} missing from {got}");
        }
        assert!(!got.contains("caption"), "the caption is below the lower end: {got}");
        assert!(!got.contains("3.5"), "3.5 is right of the lower end: {got}");
        // Reading order from a to c would take the caption and miss the value column.
        let range = a.min(c)..a.max(c) + 1;
        assert!(!same_glyphs(&rows, &range));
    }

    #[test]
    fn whole_rows_take_both_end_rows_from_side_to_side() {
        let text = table();
        let rows = between(&text, glyph(&text, "first"), glyph(&text, "first"), true).unwrap();
        let got = picked_text(&text, &rows);
        assert!(got.contains("b first") && got.contains("2.5"), "{got}");
        assert!(!got.contains("wrapped"), "the wrapped line is a row of its own: {got}");
        let rows = between(&text, glyph(&text, "a"), glyph(&text, "a"), true).unwrap();
        let got = picked_text(&text, &rows);
        assert!(got.contains("num") && got.contains("den") && got.contains("1.5"), "a fraction is on its label's row: {got}");
    }

    /// The glyphs on each line of [`two_columns`].
    const LINE: usize = 33;

    /// Two columns of running text, eight lines of `LINE` glyphs each, read the left one first.
    fn two_columns() -> PageText {
        let mut pieces = Vec::new();
        let texts: Vec<String> = (0..8).map(|n| format!("left column line number {n} of text")).collect();
        let rights: Vec<String> = (0..8).map(|n| format!("right column line number {n} of 1")).collect();
        for (n, s) in texts.iter().enumerate() {
            pieces.push((s.as_str(), 0.0, n as f32 * 12.0));
        }
        for (n, s) in rights.iter().enumerate() {
            pieces.push((s.as_str(), 260.0, n as f32 * 12.0));
        }
        page(&pieces)
    }

    #[test]
    fn running_text_in_one_column_selects_as_reading_order() {
        let text = two_columns();
        let s = Selection::new((0, 3), (0, 3 * LINE + 5));
        assert_eq!(parts(&[Some(Arc::new(text))], &s), vec![(0, Part::Range(3..3 * LINE + 6))]);
    }

    #[test]
    fn from_one_column_of_running_text_into_the_next_follows_reading_order() {
        let text = two_columns();
        let (a, b) = (7 * LINE + 2, 8 * LINE + 4);
        assert!(is_reading_order(&text, a, b), "from the end of one column to the start of the next is one stretch of text");
    }

    #[test]
    fn rows_stay_in_their_column_of_running_text() {
        let text = two_columns();
        let rows = between(&text, 2 * LINE, 2 * LINE, true).unwrap();
        assert!(!rows.is_empty() && rows.iter().all(|&i| i < 8 * LINE), "the right column's line beside it is not on the row");
    }

    #[test]
    fn j_goes_down_a_table_row_by_row_and_k_comes_back() {
        let text = table();
        let lines = lines(&text);
        let at = |s: &str| line_of(&lines, glyph(&text, s)).unwrap();
        let x = 3.0;
        assert_eq!(line_beside(&lines, at("a"), true, x), Some(at("b first")));
        assert_eq!(line_beside(&lines, at("b first"), true, x), Some(at("wrapped")));
        assert_eq!(line_beside(&lines, at("wrapped"), true, x), Some(at("c")));
        assert_eq!(line_beside(&lines, at("b first"), false, x), Some(at("a")), "the label, not the fraction beside it");
        assert_eq!(line_beside(&lines, at("1.5"), true, 203.0), Some(at("2.5")), "down the value column, not into the caption");
    }

    #[test]
    fn the_ends_may_come_in_either_order_on_the_page() {
        let text = table();
        let (a, c) = (glyph(&text, "a"), glyph(&text, "c"));
        assert_eq!(between(&text, a, c, false), between(&text, c, a, false));
        // Two words picked by hints, the second above and left of the first: rows run between the outer ends.
        let (first, second) = (glyph(&text, "wrapped"), glyph(&text, "b"));
        let mut s = Selection::new((0, first.min(second)), (0, first.max(second)));
        s.outer = Some(((0, first), (0, second)));
        let rows = between(&text, first, second, false).unwrap();
        assert_eq!(parts(&[Some(Arc::new(text))], &s), vec![(0, Part::Rows(rows))]);
    }

    #[test]
    fn across_pages_it_is_reading_order() {
        let texts = [Some(Arc::new(table())), Some(Arc::new(table()))];
        let s = Selection::new((0, 3), (1, 5));
        let got = parts(&texts, &s);
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|(_, p)| matches!(p, Part::Range(_))), "{got:?}");
    }

    #[test]
    fn turned_and_right_to_left_writing_is_selected_as_the_caret_passes_it() {
        let mut text = table();
        let (a, c) = (glyph(&text, "a"), glyph(&text, "c"));
        let g = &text.glyphs[c];
        text.glyphs[c] = TextGlyph::new(g.text.clone(), g.rect, g.quad(), [0.0, 1.0]);
        let rows = between(&text, a, c, false).unwrap();
        assert!(rows.contains(&a) && rows.contains(&c), "vertical text");
        let g = &text.glyphs[c];
        text.glyphs[c] = TextGlyph::new(g.text.clone(), g.rect, g.quad(), [1.0, 0.0]);
        text.glyphs[c].text = "\u{05D0}".into();
        let rows = between(&text, a, c, false).unwrap();
        assert!(rows.contains(&a) && rows.contains(&c), "Hebrew");
    }

    #[test]
    fn a_page_without_text_or_an_end_off_the_page_selects_nothing_by_rows() {
        let empty = page(&[]);
        assert!(between(&empty, 0, 0, false).is_none());
        let text = table();
        assert!(between(&text, 0, text.glyphs.len(), false).is_none());
        assert!(parts(&[Some(Arc::new(empty))], &Selection::new((0, 0), (0, 0))).iter().all(|(_, p)| matches!(p, Part::Range(_))));
        assert!(parts(&[None], &Selection::new((0, 0), (0, 0))).is_empty());
    }

    #[test]
    fn a_table_beside_running_text_does_not_pull_the_prose_into_its_rows() {
        let prose: Vec<String> = (0..8).map(|n| format!("running prose line number {n} of text")).collect();
        let mut pieces: Vec<(&str, f32, f32)> = prose.iter().enumerate().map(|(n, s)| (s.as_str(), 0.0, n as f32 * 12.0)).collect();
        let cells = [("ab", "1.5"), ("cd", "2.5"), ("ef", "3.5"), ("gh", "4.5")];
        for (n, (label, _)) in cells.iter().enumerate() {
            pieces.push((label, 300.0, n as f32 * 24.0));
        }
        for (n, (_, value)) in cells.iter().enumerate() {
            pieces.push((value, 340.0, n as f32 * 24.0));
        }
        let text = page(&pieces);
        let rows = between(&text, glyph(&text, "ab"), glyph(&text, "ef"), true).unwrap();
        let got = picked_text(&text, &rows);
        assert!(got.contains("1.5") && got.contains("3.5") && got.contains("cd"), "{got}");
        assert!(!got.contains("prose"), "{got}");
    }

    #[test]
    fn k_and_j_find_nothing_at_the_edge_of_a_column_so_the_caller_falls_back() {
        let text = two_columns();
        let lines = lines(&text);
        assert_eq!(line_beside(&lines, 7, true, 3.0), None, "the bottom of the left column");
        assert_eq!(line_beside(&lines, 0, false, 3.0), None, "the top of the left column");
        assert_eq!(line_beside(&lines, 8, false, 263.0), None, "the top of the right column");
    }

    /// [`two_columns`] with a header across both columns above them and a footer under them.
    fn framed_columns() -> PageText {
        let header = "a running header that stretches across the whole width of both of the columns below it, and then some";
        let footer = "a footer that stretches across the whole width of both of the columns above it, and then some";
        let lefts: Vec<String> = (0..8).map(|n| format!("left column line number {n} of text")).collect();
        let rights: Vec<String> = (0..8).map(|n| format!("right column line number {n} of 1")).collect();
        let mut pieces = vec![(header, 0.0, -30.0)];
        pieces.extend(lefts.iter().enumerate().map(|(n, s)| (s.as_str(), 0.0, n as f32 * 12.0)));
        pieces.extend(rights.iter().enumerate().map(|(n, s)| (s.as_str(), 260.0, n as f32 * 12.0)));
        pieces.push((footer, 0.0, 112.0));
        page(&pieces)
    }

    #[test]
    fn a_full_width_header_and_footer_do_not_merge_the_columns() {
        let text = framed_columns();
        let (bottom_left, top_right) = (glyph(&text, "left column line number 7") + 3, glyph(&text, "right column line number 0") + 3);
        assert!(is_reading_order(&text, bottom_left, top_right), "reading order goes from one column into the next");
        let rows = between(&text, glyph(&text, "left column line number 2"), glyph(&text, "left column line number 4"), true).unwrap();
        assert!(picked_text(&text, &rows).contains("number 3 of text") && !picked_text(&text, &rows).contains("right"));
    }

    #[test]
    fn rows_on_a_full_width_header_take_all_of_it_not_one_column() {
        let text = framed_columns();
        let first = glyph(&text, "a running header");
        let header_len = "a running header that stretches across the whole width of both of the columns below it, and then some".chars().count();
        let rows = between(&text, first + 3, first + 3, true).unwrap();
        assert_eq!(rows, (first..first + header_len).collect::<Vec<_>>());
        // From the header down into a column is reading order.
        assert!(is_reading_order(&text, first, glyph(&text, "left column line number 2")));
    }

    #[test]
    fn j_and_k_leave_a_columns_ends_to_reading_order_whatever_is_far_off() {
        let text = framed_columns();
        let lines = lines(&text);
        let at = |s: &str| line_of(&lines, glyph(&text, s)).unwrap();
        assert_eq!(line_beside(&lines, at("left column line number 7"), true, 3.0), None, "the footer is not next to it");
        assert_eq!(line_beside(&lines, at("right column line number 0"), false, 263.0), None, "the header is not next to it");
        assert_eq!(line_beside(&lines, at("left column line number 3"), true, 3.0), Some(at("left column line number 4")));
    }

    #[test]
    fn a_line_of_superscripts_is_not_a_row_to_stop_at() {
        let mut text = page(&[("above and so on and so on", 0.0, 0.0), ("limit", 0.0, 11.0), ("sum body", 36.0, 14.0), ("below", 36.0, 34.0)]);
        for g in text.glyphs.iter_mut().filter(|g| g.rect[0] < 30.0 && g.rect[1] == 11.0) {
            g.rect[3] = g.rect[1] + 4.0;
        }
        let lines = lines(&text);
        let at = |s: &str| line_of(&lines, glyph(&text, s)).unwrap();
        assert_eq!(line_beside(&lines, at("above"), true, 3.0), Some(at("sum body")));
        assert_eq!(line_beside(&lines, at("sum body"), false, 39.0), Some(at("above")));
    }

    #[test]
    fn a_tall_line_on_the_rows_of_both_ends_is_taken_whole() {
        let mut text = page(&[("ab", 0.0, 0.0), ("cd", 0.0, 20.0), ("tall", 40.0, 2.0)]);
        for g in text.glyphs.iter_mut().filter(|g| g.rect[0] >= 40.0) {
            g.rect[3] = g.rect[1] + 24.0;
        }
        let rows = between(&text, glyph(&text, "ab"), glyph(&text, "cd"), false).unwrap();
        assert!(picked_text(&text, &rows).contains("tall"));
    }

    #[test]
    fn two_words_a_little_off_a_row_are_taken_whole_whichever_is_upper() {
        // The second word is slightly lower but to the left: the same row for a reader, so the left word comes first.
        let text = page(&[("aaaa", 100.0, 0.0), ("bbbb", 0.0, 5.0)]);
        let (ends_a, ends_b) = (word_ends(&text, (0, 3), (4, 7)), word_ends(&text, (4, 7), (0, 3)));
        assert_eq!(ends_a, ends_b);
        let rows = between(&text, ends_a.0, ends_a.1, false).unwrap();
        assert_eq!(rows.len(), 8, "both words, whole");
    }

    #[test]
    fn ends_on_another_page_than_the_range_are_reading_order() {
        let text = table();
        let (a, c) = (glyph(&text, "a"), glyph(&text, "c"));
        let mut s = Selection::new((0, a.min(c)), (0, a.max(c)));
        s.outer = Some(((1, a), (0, c)));
        assert!(matches!(parts(&[Some(Arc::new(text))], &s)[..], [(0, Part::Range(_))]));
    }

    #[test]
    fn a_wrapped_cell_is_one_cell_of_its_row_in_the_copied_text() {
        // Reading order lists the wrapped line after the cell beside it.
        let wrapped = |y: f32| page(&[("B", 0.0, 0.0), ("long cell", 20.0, 0.0), ("[3]", 120.0, 0.0), ("wrapped", 20.0, y)]);
        let copy = |text: &PageText| row_text(text, &Page::new(text), &(0..text.glyphs.len()).collect::<Vec<_>>());
        let joined = copy(&wrapped(8.4));
        assert_eq!(joined.lines().count(), 1);
        assert!(joined.split_whitespace().collect::<Vec<_>>().join(" ").contains("long cell wrapped"), "{joined:?}");
        assert_eq!(joined.matches('\t').count(), 2);
        // A line with room above it is a row of its own.
        assert_eq!(copy(&wrapped(20.0)).lines().count(), 2);
    }

    #[test]
    fn walking_rows_visits_each_glyph_once_with_the_cells_of_a_row_together() {
        // Cells listed column by column, as a table reads.
        let text = page(&[("System", 0.0, 0.0), ("GAAM", 0.0, 30.0), ("Origin", 100.0, 0.0), ("KAN", 100.0, 30.0)]);
        let rows = Page::new(&text).sequence;
        let mut all: Vec<usize> = rows.iter().flatten().copied().collect();
        all.sort();
        assert_eq!(all, (0..text.glyphs.len()).collect::<Vec<_>>());
        let at = |g: usize| rows.iter().position(|r| r.contains(&g)).unwrap();
        assert_eq!(at(0), at(10));
        assert_eq!(at(6), at(16));
        assert!(at(0) < at(6));
        assert!(rows[at(0)].iter().position(|&g| g == 5) < rows[at(0)].iter().position(|&g| g == 10));
    }

    /// The glyphs the caret passes going `motion` from `start`, `start` included.
    fn walked(text: &PageText, start: usize, motion: crate::visual::Motion) -> Vec<usize> {
        let texts = vec![Some(Arc::new(text.clone()))];
        let mut cache = Pages::default();
        let mut passed = vec![start];
        loop {
            let at = (0, *passed.last().unwrap());
            let next = crate::visual::step_n(&texts, at, motion, None, 1, None, &mut cache).0;
            if next == at || passed.len() > text.glyphs.len() {
                return passed;
            }
            passed.push(next.1);
        }
    }

    /// Checks that, from `start`, the selection up to each glyph `l` (or `h`) goes over is exactly the glyphs it has passed.
    fn selection_is_what_the_caret_passed(text: &PageText, start: usize, motion: crate::visual::Motion) {
        let texts = vec![Some(Arc::new(text.clone()))];
        let mut pages = Pages::default();
        let passed = walked(text, start, motion);
        for k in 0..passed.len() {
            let selection = Selection::new((0, start), (0, passed[k]));
            let got: std::collections::BTreeSet<usize> = parts_in(&texts, &mut pages, &selection).iter().flat_map(|(_, p)| p.glyphs()).collect();
            let want: std::collections::BTreeSet<usize> = passed[..=k].iter().copied().collect();
            let blank = |i: &&usize| text.glyphs[**i].text.trim().is_empty();
            let (missing, extra): (Vec<_>, Vec<_>) =
                (want.difference(&got).filter(|i| !blank(i)).collect(), got.difference(&want).filter(|i| !blank(i)).collect());
            assert!(missing.is_empty() && extra.is_empty(), "start {start} to {}: missing {missing:?}, extra {extra:?}", passed[k]);
        }
    }

    #[test]
    fn a_selection_is_what_l_and_h_passed_over_in_a_table_with_a_wrapped_cell_and_a_label_read_late() {
        use crate::visual::Motion;
        // The caption comes before the last label in reading order, as a table's rows with a label read after its caption do.
        let text = page(&[
            ("a", 0.0, 10.0),
            ("1.5", 200.0, 10.0),
            ("b first", 0.0, 30.0),
            ("wrapped", 12.0, 40.0),
            ("2.5", 200.0, 30.0),
            ("Table 1: a caption under the table", 0.0, 90.0),
            ("c", 0.0, 60.0),
            ("3.5", 200.0, 60.0),
        ]);
        for start in 0..text.glyphs.len() {
            selection_is_what_the_caret_passed(&text, start, Motion::Right);
            selection_is_what_the_caret_passed(&text, start, Motion::Left);
        }
    }

    #[test]
    fn a_row_read_after_the_caption_is_passed_in_its_place_above_it() {
        use crate::visual::Motion;
        let text = page(&[("x", 0.0, 10.0), ("y", 0.0, 30.0), ("Table 1: a caption under the table", 0.0, 90.0), ("z", 0.0, 60.0)]);
        let passed = walked(&text, glyph(&text, "y"), Motion::Right);
        let (z, caption) = (glyph(&text, "z"), glyph(&text, "Table"));
        assert!(passed.iter().position(|&g| g == z) < passed.iter().position(|&g| g == caption), "{passed:?}");
    }

    #[test]
    fn a_glyph_of_tight_running_text_is_selected_alone() {
        // Two columns whose leading is tighter than a wrapped cell's: a line does not carry on the one above it.
        let lefts: Vec<String> = (0..6).map(|n| format!("left column line number {n} of text")).collect();
        let rights: Vec<String> = (0..6).map(|n| format!("right column line number {n} of 1")).collect();
        let mut pieces: Vec<(&str, f32, f32)> = lefts.iter().enumerate().map(|(n, s)| (s.as_str(), 0.0, n as f32 * 8.5)).collect();
        pieces.extend(rights.iter().enumerate().map(|(n, s)| (s.as_str(), 260.0, n as f32 * 8.5)));
        let text = page(&pieces);
        let lines = lines(&text);
        assert_eq!(wrap_heads(&lines), (0..lines.len()).collect::<Vec<_>>(), "no line carries on another");
        let g = glyph(&text, "left column line number 2") + 5;
        assert_eq!(between(&text, g, g, false).unwrap(), vec![g]);
        assert_eq!(parts(&[Some(Arc::new(text))], &Selection::new((0, g), (0, g))), vec![(0, Part::Range(g..g + 1))]);
    }

    #[test]
    fn a_selection_ending_inside_a_wrapped_cell_has_all_the_cells_lines_before_the_end() {
        let text = table();
        let (first, wrapped) = (glyph(&text, "b first"), glyph(&text, "wrapped") + 2);
        let rows = between(&text, first, wrapped, false).unwrap();
        assert!((first..first + 7).all(|g| rows.contains(&g)), "the cell's first line, whole");
        assert!(rows.contains(&wrapped));
    }

    #[test]
    fn rows_are_a_table_only_with_cells_side_by_side_or_several_wrapped_cells() {
        let text = table();
        assert!(is_table(&text, &(0..text.glyphs.len()).collect::<Vec<_>>()));
        let prose = page(&[("one line of prose", 0.0, 0.0), ("another line of prose", 0.0, 12.0)]);
        assert!(!is_table(&prose, &(0..prose.glyphs.len()).collect::<Vec<_>>()));
    }

    #[test]
    fn a_page_without_lines_over_one_another_has_no_stacked_fractions_to_look_for() {
        assert!(!has_stacked(&page(&[
            ("one line of prose that goes on and on", 0.0, 0.0),
            ("another line of prose that goes on and on", 0.0, 12.0)
        ])));
        assert!(has_stacked(&page(&[("ab", 30.0, 4.0), ("cd", 30.0, 14.0)])));
    }

    /// Two groups of rows with a label each, read column by column: the first label is centred on its rows, the second is not.
    fn labelled_groups() -> PageText {
        page(&[
            ("Theory", 40.0, 0.0),
            ("KAN", 40.0, 14.0),
            ("Theory2", 40.0, 28.0),
            ("KAN2", 40.0, 42.0),
            ("GAAM", 0.0, 7.0),
            ("MAAM", 0.0, 36.0),
            ("1", 100.0, 0.0),
            ("2", 100.0, 14.0),
            ("3", 100.0, 28.0),
            ("4", 100.0, 42.0),
        ])
    }

    #[test]
    fn a_label_beside_a_group_of_rows_is_passed_before_the_first_row_of_the_group() {
        let text = labelled_groups();
        let page = Page::new(&text);
        let at = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert!(at("GAAM") < at("Theory"), "centred on its rows");
        assert!(at("MAAM") < at("Theory2"), "beside the last of its rows");
        assert!(at("KAN") < at("MAAM"), "the rows of the first group stay before the second label");
    }

    #[test]
    fn a_label_beside_a_group_of_rows_is_copied_before_the_first_row_of_the_group() {
        let text = labelled_groups();
        let copied = row_text(&text, &Page::new(&text), &(0..text.glyphs.len()).collect::<Vec<_>>());
        let line = |s: &str| copied.lines().position(|l| l.contains(s)).unwrap();
        assert!(line("GAAM") < line("Theory"), "{copied}");
        assert!(line("MAAM") < line("Theory2"), "{copied}");
        assert!(line("KAN\t") < line("MAAM"), "{copied}");
    }

    #[test]
    fn a_stacked_fraction_in_a_row_is_one_stop_before_the_cell_to_its_right() {
        use crate::visual::Motion;
        // The numerator is read first, then the denominator, which is on the row of the cells beside it but not of the numerator.
        let text = page(&[
            ("ab", 40.0, 0.0),
            ("cdefgh", 28.0, 8.0),
            ("E", 0.0, 4.0),
            ("Disc", 100.0, 4.0),
            ("G", 0.0, 40.0),
            ("xyz", 40.0, 40.0),
            ("Disc2", 100.0, 40.0),
        ]);
        let passed = walked(&text, glyph(&text, "E"), Motion::Right);
        // The stops each part of the row is passed at.
        let stops = |s: &str| -> Vec<usize> {
            let first = glyph(&text, s);
            (first..first + s.chars().count()).map(|g| passed.iter().position(|&p| p == g).unwrap()).collect()
        };
        let before = |a: &[usize], b: &[usize]| a.iter().max() < b.iter().min();
        let (label, num, den, next) = (stops("E"), stops("ab"), stops("cdefgh"), stops("Disc"));
        assert!(before(&label, &num), "{passed:?}");
        assert!(before(&num, &den), "the numerator is passed whole, then the denominator: {passed:?}");
        assert!(before(&den, &next), "the denominator is passed whole, then the cell beside: {passed:?}");
        for start in 0..text.glyphs.len() {
            selection_is_what_the_caret_passed(&text, start, Motion::Right);
            selection_is_what_the_caret_passed(&text, start, Motion::Left);
        }
    }

    #[test]
    fn a_line_wrapped_under_the_second_cell_of_a_line_is_in_its_row() {
        // "lab" and the start of a formula are one line of the text layer; the formula goes on under itself, not under the label.
        let text = page(&[
            ("lab        formula", 0.0, 0.0),
            ("rest", 66.0, 8.0),
            ("99%", 200.0, 0.0),
            ("lab2       formula2", 0.0, 60.0),
            ("88%", 200.0, 60.0),
        ]);
        let page = Page::new(&text);
        let row = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert_eq!(row("lab"), row("rest"));
        assert_eq!(row("lab"), row("99%"));
        assert_ne!(row("lab"), row("lab2"));
    }

    #[test]
    fn cells_that_wrap_between_a_label_and_a_value_are_cells_of_the_row_and_not_a_column_of_running_text() {
        // Four rows, a column of long lines between short cells, each row read column by column.
        let labels: Vec<String> = (0..4).map(|n| format!("K{n}")).collect();
        let formulas: Vec<String> = (0..4).map(|n| format!("f{n}=aaaaaaaaaaaaaaaaaaaaaaaaaaaa")).collect();
        let values: Vec<String> = (0..4).map(|n| format!("v{n}")).collect();
        let mut pieces: Vec<(&str, f32, f32)> = Vec::new();
        pieces.extend(labels.iter().enumerate().map(|(n, s)| (s.as_str(), 0.0, n as f32 * 14.0)));
        pieces.extend(formulas.iter().enumerate().map(|(n, s)| (s.as_str(), 60.0, n as f32 * 14.0)));
        pieces.extend(values.iter().enumerate().map(|(n, s)| (s.as_str(), 260.0, n as f32 * 14.0)));
        let text = page(&pieces);
        let page = Page::new(&text);
        for n in 0..4 {
            let row = |s: String| page.sequence_at(glyph(&text, &s)).unwrap();
            assert_eq!(row(format!("K{n}")), row(format!("f{n}")), "label and formula");
            assert_eq!(row(format!("K{n}")), row(format!("v{n}")), "label and value");
        }
    }

    /// Two columns of running text with the numbers of their lines in the margins on both sides, `leading` apart.
    fn numbered_columns(leading: f32) -> PageText {
        let lefts: Vec<String> = (0..8).map(|n| format!("left column line number {n} of text")).collect();
        let rights: Vec<String> = (0..8).map(|n| format!("right column line number {n} of 1")).collect();
        let numbers: Vec<String> = (0..8).map(|n| n.to_string()).collect();
        let mut pieces: Vec<(&str, f32, f32)> = Vec::new();
        pieces.extend(lefts.iter().enumerate().map(|(n, s)| (s.as_str(), 30.0, n as f32 * leading)));
        pieces.extend(rights.iter().enumerate().map(|(n, s)| (s.as_str(), 300.0, n as f32 * leading)));
        pieces.extend(numbers.iter().enumerate().map(|(n, s)| (s.as_str(), 0.0, n as f32 * leading)));
        pieces.extend(numbers.iter().enumerate().map(|(n, s)| (s.as_str(), 540.0, n as f32 * leading)));
        page(&pieces)
    }

    #[test]
    fn line_numbers_in_the_margins_of_two_columns_do_not_join_the_columns_in_a_row() {
        for leading in [8.5, 12.0] {
            let text = numbered_columns(leading);
            let page = Page::new(&text);
            for n in 0..8 {
                let at = |s: String| page.sequence_at(glyph(&text, &s)).unwrap();
                assert_ne!(at(format!("left column line number {n}")), at(format!("right column line number {n}")), "leading {leading}, line {n}");
            }
            assert!(page.sequence.len() > 8, "leading {leading}: {} rows", page.sequence.len());
        }
    }

    #[test]
    fn one_short_line_beside_a_tightly_led_column_does_not_make_the_column_cells() {
        // A column of running text, led tighter than a wrapped cell, with one short line on the row of its first line.
        let lines: Vec<String> = (0..20).map(|n| format!("left column line number {n} of text")).collect();
        let mut pieces: Vec<(&str, f32, f32)> = lines.iter().enumerate().map(|(n, s)| (s.as_str(), 60.0, n as f32 * 8.2)).collect();
        pieces.extend([("hd", 0.0, 0.0), ("hd", 400.0, 0.0)]);
        let text = page(&pieces);
        let page = Page::new(&text);
        let rows: std::collections::BTreeSet<usize> =
            (0..20).map(|n| page.sequence_at(glyph(&text, &format!("left column line number {n}"))).unwrap()).collect();
        assert_eq!(rows.len(), 20, "every line of the column is a row of its own");
    }

    #[test]
    fn a_margin_note_stays_next_to_the_row_it_is_read_beside() {
        let lines: Vec<String> = (0..12).map(|n| format!("body line number {n} of the running text")).collect();
        let mut pieces: Vec<(&str, f32, f32)> = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            pieces.push((line.as_str(), 60.0, n as f32 * 12.0));
            if n == 8 {
                pieces.push(("note", 0.0, n as f32 * 12.0));
            }
        }
        let text = page(&pieces);
        let page = Page::new(&text);
        let at = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert!(at("body line number 8") <= at("note") && at("note") <= at("body line number 9"), "the note stays in its place");
        assert!(at("note") > at("body line number 0"));
    }

    #[test]
    fn a_label_off_centre_beside_a_group_of_rows_is_passed_before_the_first_row_of_the_group() {
        // The label stands beside the second and third of five rows, nearer the top than the middle, and is read after all of them.
        let text = page(&[("r0", 40.0, 0.0), ("r1", 40.0, 12.0), ("r2", 40.0, 24.0), ("r3", 40.0, 36.0), ("r4", 40.0, 48.0), ("L", 0.0, 18.0)]);
        let page = Page::new(&text);
        let at = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert!(at("L") < at("r0"), "before the first row of its group");
        assert!(at("r4") > at("r3"), "the rows keep their order");
    }

    #[test]
    fn a_line_of_another_column_on_the_row_above_does_not_stop_a_label_from_taking_it() {
        // A table in the right column of two, its label beside the second and third of four rows; the line of the left column
        // on the first row's row is no label of that row.
        let mut rows: Vec<(&str, f32, f32)> = Vec::new();
        let left = ["left column prose one", "left column prose two", "left column prose three", "left column prose four", "left column prose five"];
        for (k, l) in left.iter().enumerate() {
            rows.push((l, 0.0, 12.0 * k as f32));
        }
        rows.extend([("r0", 300.0, 0.0), ("r1", 300.0, 12.0), ("r2", 300.0, 24.0), ("r3", 300.0, 36.0), ("L", 270.0, 18.0)]);
        let text = page(&rows);
        let page = Page::new(&text);
        let at = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert!(at("L") < at("r0"), "before the first row of its group");
    }

    #[test]
    fn a_label_does_not_climb_above_a_caption_centred_over_its_rows() {
        // A short caption centred above the group of rows a label stands beside, read first.
        let text = page(&[("Caption", 40.0, 0.0), ("L", 0.0, 26.0), ("one", 40.0, 20.0), ("two", 40.0, 32.0), ("three", 40.0, 44.0)]);
        let page = Page::new(&text);
        let at = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert!(at("Caption") < at("L"));
        assert!(at("L") <= at("one"));
    }

    #[test]
    fn what_is_copied_has_the_rows_in_the_order_the_caret_passes_them() {
        use crate::visual::Motion;
        // "MAAM" is passed before "Theory2" (it stands beside the last of its rows); the two rows alone in a selection are too.
        let text = labelled_groups();
        let passed = walked(&text, 0, Motion::Right);
        let stop = |s: &str| passed.iter().position(|&g| g == glyph(&text, s)).unwrap();
        assert!(stop("MAAM") < stop("Theory2"));
        let glyphs: Vec<usize> = ["MAAM", "Theory2", "3"].iter().flat_map(|s| glyph(&text, s)..glyph(&text, s) + s.chars().count()).collect();
        let mut glyphs = glyphs;
        glyphs.sort();
        let copied = row_text(&text, &Page::new(&text), &glyphs);
        let line = |s: &str| copied.lines().position(|l| l.contains(s)).unwrap();
        assert!(line("MAAM") < line("Theory2"), "{copied}");
    }

    #[test]
    fn prose_with_two_display_fractions_is_not_a_table() {
        // The labels beside the fractions are not selected; a fraction's two parts are no cell that wraps.
        let text = page(&[
            ("one line of prose that goes on and on and on", 0.0, 0.0),
            ("x=", 0.0, 14.0),
            ("ab", 40.0, 12.0),
            ("cd", 40.0, 20.5),
            ("another line of prose that goes on and on", 0.0, 40.0),
            ("y=", 0.0, 54.0),
            ("ef", 40.0, 52.0),
            ("gh", 40.0, 60.5),
            ("a last line of prose that goes on and on", 0.0, 80.0),
        ]);
        let (x, y) = (glyph(&text, "x="), glyph(&text, "y="));
        let selected: Vec<usize> = (0..text.glyphs.len()).filter(|g| ![x, x + 1, y, y + 1].contains(g)).collect();
        assert!(!is_table(&text, &selected));
        assert!(has_stacked(&text));
    }

    #[test]
    fn k_goes_up_to_a_tall_row_of_a_table_beyond_the_near_lines_and_j_comes_back() {
        use crate::visual::{Motion, step};
        // Row D wraps over three lines; E and F have one line each, their cells in the same columns. The text layer reads F's value
        // before E's, so the line before E's value in reading order is below it.
        let text = page(&[
            ("D", 0.0, 0.0),
            ("a long formula a", 30.0, 0.0),
            ("a long formula b", 30.0, 8.4),
            ("a long formula c", 30.0, 16.8),
            ("dval", 200.0, 0.0),
            ("E", 0.0, 36.0),
            ("a formula e", 30.0, 36.0),
            ("F", 0.0, 52.0),
            ("a formula f", 30.0, 52.0),
            ("fval", 200.0, 52.0),
            ("eval", 200.0, 36.0),
        ]);
        let texts = vec![Some(Arc::new(text.clone()))];
        let line_of_glyph = |g: usize| text.line_at(g).unwrap();
        let (eval, fval, dval) = (glyph(&text, "eval") + 1, glyph(&text, "fval") + 1, glyph(&text, "dval"));
        let at = |from: usize, motion| step(&texts, (0, from), motion, None).0.1;
        assert_eq!(line_of_glyph(at(eval, Motion::Up)), line_of_glyph(dval), "k from E goes up to D");
        assert_eq!(line_of_glyph(at(eval, Motion::Down)), line_of_glyph(fval), "j from E goes down to F");
        assert_eq!(line_of_glyph(at(fval, Motion::Up)), line_of_glyph(eval), "k from F goes up to E");
        assert_eq!(line_of_glyph(at(dval, Motion::Down)), line_of_glyph(eval), "j from D goes down to E");
    }

    #[test]
    fn rows_and_the_copied_count_are_kept_for_one_text_and_one_selection() {
        let text = Arc::new(page(&[("ab", 0.0, 0.0)]));
        let mut pages = Pages::default();
        assert!(Rc::ptr_eq(&pages.get(0, &text), &pages.get(0, &text)), "the same text has its rows kept");
        let other = Arc::new(page(&[("ab", 0.0, 0.0)]));
        assert!(!Rc::ptr_eq(&pages.get(0, &text), &pages.get(0, &other)), "another text has its own");
        let texts = [Some(text)];
        let mut cache = PartsCache::default();
        cache.get(&texts, &mut pages, &Selection::new((0, 0), (0, 1)));
        cache.set_copied(true, 2);
        assert_eq!(cache.copied(true), Some(2));
        assert_eq!(cache.copied(false), None, "reflowed or not changes what is copied");
        cache.get(&texts, &mut pages, &Selection::new((0, 0), (0, 0)));
        assert_eq!(cache.copied(true), None, "another selection is counted again");
    }

    #[test]
    fn text_beside_other_text_is_passed_to_its_end_before_the_text_beside_it() {
        // Two panels side by side, each a question and an answer, read across the panels as a figure's text often is.
        let text = page(&[
            ("Date heading", 0.0, 0.0),
            ("Sports heading", 120.0, 0.0),
            ("Q the concert was", 0.0, 10.0),
            ("on the first day", 0.0, 19.0),
            ("Q is the sentence", 120.0, 10.0),
            ("plausible at all", 120.0, 19.0),
            ("A one day after it", 0.0, 40.0),
            ("so the answer is", 0.0, 49.0),
            ("A the player is a", 120.0, 40.0),
            ("soccer player so", 120.0, 49.0),
        ]);
        let page = Page::new(&text);
        let at = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert!(at("so the answer") < at("Sports"), "the left panel's answer comes before the right panel");
        assert!(at("Q the concert") < at("A one day"));
        assert!(at("Sports") < at("A the player"));
    }

    #[test]
    fn j_from_a_label_with_nothing_near_below_goes_on_and_does_not_come_back() {
        // The label is read before the table's header and has nothing close below it, so reading order would take `j` up to the
        // header, from where the label is the nearest line down.
        let text = page(&[
            ("System", 0.0, -14.0),
            ("GAAM", 0.0, 6.0),
            ("Origin", 40.0, -14.0),
            ("Theory", 40.0, 0.0),
            ("KAN", 40.0, 14.0),
            ("MAAM", 0.0, 50.0),
            ("Theory2", 40.0, 43.0),
            ("KAN2", 40.0, 57.0),
        ]);
        // `j` keeps the column it started in, as visual mode does.
        let texts = vec![Some(Arc::new(text.clone()))];
        let mut cache = Pages::default();
        let (mut at, mut goal) = ((0, glyph(&text, "GAAM") + 3), None);
        let mut passed = vec![at.1];
        for _ in 0..text.glyphs.len() {
            let (next, x) = crate::visual::step_n(&texts, at, crate::visual::Motion::Down, goal, 1, None, &mut cache);
            if next == at {
                break;
            }
            (at, goal) = (next, x);
            passed.push(at.1);
        }
        let mut seen = passed.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), passed.len(), "j went round in a loop: {passed:?}");
        assert!(passed.len() > 2, "j went on down the table: {passed:?}");
    }

    #[test]
    fn a_paragraph_given_as_one_line_with_the_caption_beside_it_is_passed_before_the_caption() {
        let lefts: Vec<String> = (0..6).map(|n| format!("paragraph line {n} of the body text")).collect();
        let rights: Vec<String> = (0..6).map(|n| format!("caption line {n} of the figure")).collect();
        let mut pieces: Vec<(&str, f32, f32)> = Vec::new();
        for n in 0..6 {
            pieces.push((lefts[n].as_str(), 0.0, n as f32 * 10.0));
            pieces.push((rights[n].as_str(), 220.0, n as f32 * 10.0 + 1.0));
        }
        let mut text = page(&pieces);
        // The text gives the lines of the paragraph beside the caption and the caption lines as one line each.
        for g in 0..text.glyphs.len() {
            if text.line_of[g] % 2 == 1 && text.line_of[g] > 4 {
                text.line_of[g] -= 1;
            }
        }
        let page = Page::new(&text);
        let at = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert_ne!(at("paragraph line 2"), at("caption line 2"), "the paragraph and the caption are not one row");
        assert!(at("paragraph line 5") < at("caption line 0"), "the paragraph is passed to its end before the caption");
        assert!(at("caption line 0") < at("caption line 5"));
    }

    /// A paragraph of six lines and the caption of six lines beside it, which the text gives line by line, the lines in turn. Lines
    /// of the full width of the page are above and below them, so no gutter runs down the page between them.
    fn paragraph_and_caption() -> PageText {
        let wide = "a line of text that runs across the whole width of the page and over the caption's place";
        let lefts: Vec<String> = (0..6).map(|n| format!("paragraph line {n} of the body text")).collect();
        let rights: Vec<String> = (0..6).map(|n| format!("caption line {n} of the figure")).collect();
        let mut pieces: Vec<(&str, f32, f32)> = (0..3).map(|n| (wide, 0.0, n as f32 * 10.0 - 44.0)).collect();
        for n in 0..6 {
            pieces.push((lefts[n].as_str(), 0.0, n as f32 * 10.0));
            pieces.push((rights[n].as_str(), 220.0, n as f32 * 10.0 + 1.0));
        }
        pieces.extend((0..2).map(|n| (wide, 0.0, n as f32 * 10.0 + 60.0)));
        // The plot over the caption, which starts further right.
        pieces.push(("plot", 260.0, -10.0));
        let mut text = page(&pieces);
        // The text gives the caption lines from the fourth on as part of the line of the paragraph beside it, as with a figure the prose wraps round.
        for g in 0..text.glyphs.len() {
            if text.line_of[g].is_multiple_of(2) && (10..=14).contains(&text.line_of[g]) {
                text.line_of[g] -= 1;
            }
        }
        text
    }

    /// The lines (`paragraph line n`, `caption line n`) a selection from `anchor` to `head` takes, whichever of them is first in the text.
    fn taken(text: &PageText, anchor: &str, head: &str) -> (Vec<usize>, Vec<usize>) {
        let (a, h) = (glyph(text, anchor), glyph(text, head));
        let selection = Selection::new((0, a), (0, h));
        let glyphs: Vec<usize> = parts(&[Some(Arc::new(text.clone()))], &selection).iter().flat_map(|(_, p)| p.glyphs()).collect();
        let lines_of = |name: &str| (0..6).filter(|n| glyphs.contains(&glyph(text, &format!("{name} line {n}")))).collect();
        (lines_of("paragraph"), lines_of("caption"))
    }

    #[test]
    fn from_the_paragraph_into_the_caption_beside_it_takes_the_rest_of_the_paragraph_then_the_caption_from_its_start() {
        let text = paragraph_and_caption();
        let (paragraph, caption) = taken(&text, "paragraph line 2", "caption line 2");
        assert_eq!(paragraph, vec![2, 3, 4, 5], "the paragraph to its end");
        assert_eq!(caption, vec![0, 1, 2], "the caption from its start to the end picked");
    }

    #[test]
    fn from_the_caption_into_the_paragraph_beside_it_takes_the_rest_of_the_caption_then_the_paragraph_from_its_start() {
        let text = paragraph_and_caption();
        let (paragraph, caption) = taken(&text, "caption line 3", "paragraph line 2");
        assert_eq!(caption, vec![3, 4, 5], "the caption to its end");
        assert_eq!(paragraph, vec![0, 1, 2], "the paragraph from its start to the end picked");
        let above = glyph(&text, "a line of text");
        let selection = Selection::new((0, glyph(&text, "caption line 3")), (0, glyph(&text, "paragraph line 2")));
        let glyphs: Vec<usize> = parts(&[Some(Arc::new(text))], &selection).iter().flat_map(|(_, p)| p.glyphs()).collect();
        assert!(!glyphs.contains(&above), "the paragraph before it is not taken");
    }

    #[test]
    fn the_text_copied_from_a_paragraph_and_the_caption_beside_it_is_the_paragraph_then_the_caption_not_joined_by_tabs() {
        let text = paragraph_and_caption();
        let copied = |anchor: &str, head: &str| {
            let selection = Selection::new((0, glyph(&text, anchor)), (0, glyph(&text, head)));
            let texts = [Some(Arc::new(text.clone()))];
            parts(&texts, &selection).iter().map(|(_, p)| p.text(&text, &Page::new(&text))).collect::<Vec<_>>().join("\n")
        };
        let check = |copied: String, first: &str, second: &str| {
            let lines: Vec<&str> = copied.lines().collect();
            assert!(lines.iter().all(|l| !(l.contains("paragraph") && l.contains("caption"))), "no line has both: {copied:?}");
            let last = |name: &str| lines.iter().rposition(|l| l.contains(name)).unwrap();
            let start = |name: &str| lines.iter().position(|l| l.contains(name)).unwrap();
            assert!(last(first) < start(second), "{first} is all copied before {second}: {copied:?}");
        };
        check(copied("paragraph line 2", "caption line 2"), "paragraph", "caption");
        check(copied("caption line 3", "paragraph line 2"), "caption", "paragraph");
        check(copied("caption line 3", "paragraph line 5"), "caption", "paragraph");
    }

    #[test]
    fn linewise_on_a_caption_line_takes_that_line_and_none_of_the_paragraph_beside_it() {
        let text = paragraph_and_caption();
        let at = (0, glyph(&text, "caption line 4"));
        let texts = [Some(Arc::new(text.clone()))];
        let selection = crate::visual::selection(&texts, at, at, true);
        let glyphs: Vec<usize> = parts(&texts, &selection).iter().flat_map(|(_, p)| p.glyphs()).collect();
        assert!(glyphs.contains(&glyph(&text, "caption line 4")));
        assert!(!glyphs.iter().any(|&g| (0..6).any(|n| glyph(&text, &format!("paragraph line {n}")) == g)), "no paragraph glyph");
    }

    #[test]
    fn a_highlight_from_the_caption_into_the_paragraph_beside_it_is_found_again() {
        let text = paragraph_and_caption();
        let page = Page::new(&text);
        let (a, h) = (glyph(&text, "caption line 3"), glyph(&text, "paragraph line 2"));
        let part = part_between(&text, &page, a, h, false);
        assert!(matches!(part, Part::Wrapped(..)));
        let (rects, stored) = (part.rects(&text, &page), part.text(&text, &page));
        let ends = crate::edit::highlight_span(&text, &page, &[], &rects, &stored);
        assert_eq!(ends, Some((a, h)), "the anchor in the caption, the head in the paragraph");
        assert_eq!(crate::edit::highlight_span(&text, &page, &[], &rects, "something else"), None);
    }

    /// A figure that paragraphs wrap round, as a list of pieces `(text, x, y)` named by their first letters: `W` full-width lines above,
    /// `A` a paragraph beside the plot, `P` the next one beside the plot and the caption (`indent` starts it with an indented line
    /// where it would else start after a gap), `T` its full-width lines below the figure (`tail`, else `N`, a line of the left column),
    /// `plot`, `C` the caption, `H` and `Z` full-width lines after.
    fn wrapped_pieces(indent: bool, tail: bool) -> Vec<(String, f32, f32)> {
        let pad = |label: &str, n: usize| format!("{label}{}", ".".repeat(n - label.len()));
        let mut pieces: Vec<(String, f32, f32)> = (0..2).map(|n| (pad(&format!("W{n}"), 36), 0.0, n as f32 * 10.0)).collect();
        pieces.extend((0..2).map(|n| (pad(&format!("A{n}"), 20), 0.0, 20.0 + n as f32 * 10.0)));
        let (first, x, rows) = if indent { (40.0, 8.0, 5) } else { (47.0, 0.0, 4) };
        pieces.extend(
            (0..rows).map(|n| (pad(&format!("P{n}"), if n == 0 && indent { 19 } else { 20 }), if n == 0 { x } else { 0.0 }, first + n as f32 * 10.0)),
        );
        pieces.extend((0..3).map(|n| (pad(&format!("plot{n}"), 10), 162.0, 20.0 + n as f32 * 10.0)));
        pieces.extend((0..3).map(|n| (pad(&format!("C{n}"), 14), 150.0, 56.0 + n as f32 * 10.0)));
        let below = first + rows as f32 * 10.0;
        if tail {
            pieces.extend((0..2).map(|n| (pad(&format!("T{n}"), 36), 0.0, below + n as f32 * 10.0)));
        } else {
            pieces.push((pad("N0", 20), 0.0, below));
        }
        pieces.extend((0..2).map(|n| (pad(&format!("{}0", ["H", "Z"][n]), 36), 0.0, below + 30.0 + n as f32 * 10.0)));
        pieces
    }

    /// The text of `pieces` given in the order `order` (indexes into it), and the name of the piece each glyph is in.
    fn wrapped_text(pieces: &[(String, f32, f32)], order: &[usize]) -> (PageText, Vec<String>) {
        let ordered: Vec<&(String, f32, f32)> = order.iter().map(|&i| &pieces[i]).collect();
        let text = page(&ordered.iter().map(|p| (p.0.as_str(), p.1, p.2)).collect::<Vec<_>>());
        let names = ordered.iter().flat_map(|p| p.0.chars().map(|_| p.0.trim_end_matches('.').to_string())).collect();
        (text, names)
    }

    /// Orders of the `n` pieces: as they are, reversed, even ones then odd ones, and rotated.
    fn orders(n: usize) -> Vec<Vec<usize>> {
        vec![(0..n).collect(), (0..n).rev().collect(), (0..n).step_by(2).chain((1..n).step_by(2)).collect(), (0..n).map(|i| (i + 7) % n).collect()]
    }

    /// The names of the pieces in the order the caret walks the page of `text` (see `Page::walk_row`) for a selection begun in `origin`.
    fn figure_walk(text: &PageText, names: &[String], origin: usize) -> Vec<String> {
        let page = Page::new(text);
        let flip = page.flip_of(origin);
        let mut out: Vec<String> = Vec::new();
        for w in 0..page.sequence.len() {
            let name = names[page.walk_row(w, flip).unwrap()[0]].clone();
            if out.last() != Some(&name) {
                out.push(name);
            }
        }
        out
    }

    fn position_of(order: &[String], name: &str) -> usize {
        order.iter().position(|n| n == name).unwrap_or_else(|| panic!("{name} is not figure_walk"))
    }

    fn piece_of(names: &[String], name: &str) -> usize {
        names.iter().position(|n| n == name).unwrap()
    }

    #[test]
    fn a_figure_with_a_paragraph_wrapped_round_it_is_found_whatever_order_the_text_gives_its_lines_in() {
        for indent in [false, true] {
            let pieces = wrapped_pieces(indent, true);
            for order in orders(pieces.len()) {
                let (text, names) = wrapped_text(&pieces, &order);
                let page = Page::new(&text);
                assert_eq!(page.floats.len(), 1, "order {order:?}");
                let rows_of = |range: &Range<usize>| -> Vec<String> {
                    let mut v: Vec<String> = page.sequence[range.clone()].iter().map(|r| names[r[0]].clone()).collect();
                    v.sort();
                    v.dedup();
                    v
                };
                // The paragraph is the one beside the figure's last line, with the full-width lines that carry it on and no more.
                let p = rows_of(&page.floats[0].paragraph);
                assert!(p.iter().all(|n| n.starts_with('P') || n.starts_with('T')), "{p:?}");
                assert!(p.iter().any(|n| n.starts_with('P')) && p.iter().any(|n| n.starts_with('T')), "{p:?}");
                assert!(rows_of(&page.floats[0].text).iter().all(|n| n.starts_with("plot") || n.starts_with('C')));
            }
        }
    }

    #[test]
    fn no_figure_is_found_in_two_columns_or_where_the_paragraph_does_not_carry_on_wider_below() {
        let pieces = wrapped_pieces(false, false);
        for order in orders(pieces.len()) {
            let (text, _) = wrapped_text(&pieces, &order);
            assert!(Page::new(&text).floats.is_empty(), "order {order:?}");
        }
        // Two columns of running text.
        let left: Vec<String> = (0..6).map(|n| format!("L{n}{}", ".".repeat(18))).collect();
        let right: Vec<String> = (0..6).map(|n| format!("R{n}{}", ".".repeat(18))).collect();
        let mut two: Vec<(&str, f32, f32)> = Vec::new();
        for n in 0..6 {
            two.push((left[n].as_str(), 0.0, n as f32 * 10.0));
            two.push((right[n].as_str(), 150.0, n as f32 * 10.0));
        }
        two.push(("a full width line that crosses over both columns", 0.0, 80.0));
        assert!(Page::new(&page(&two)).floats.is_empty());
    }

    #[test]
    fn the_paragraphs_above_come_first_and_the_text_after_comes_last_in_either_order() {
        let pieces = wrapped_pieces(false, true);
        for order in orders(pieces.len()) {
            let (text, names) = wrapped_text(&pieces, &order);
            for origin in ["A0", "P1", "C1", "Z0"] {
                let walk = figure_walk(&text, &names, piece_of(&names, origin));
                for before in ["W0", "W1", "A0", "A1"] {
                    for inside in ["P0", "T1", "plot0", "C2"] {
                        assert!(position_of(&walk, before) < position_of(&walk, inside), "{before} before {inside}, from {origin}, order {order:?}");
                    }
                }
                for inside in ["P0", "T1", "plot0", "C2"] {
                    assert!(position_of(&walk, inside) < position_of(&walk, "H0"), "{inside} before H0, from {origin}");
                }
            }
        }
    }

    #[test]
    fn the_figure_is_walked_before_its_paragraph_only_when_the_selection_began_in_it() {
        let pieces = wrapped_pieces(false, true);
        for order in orders(pieces.len()) {
            let (text, names) = wrapped_text(&pieces, &order);
            for origin in ["W0", "A1", "P0", "T1", "H0"] {
                let walk = figure_walk(&text, &names, piece_of(&names, origin));
                assert!(
                    position_of(&walk, "T1") < position_of(&walk, "plot0") && position_of(&walk, "plot0") < position_of(&walk, "C0"),
                    "from {origin}: {walk:?}"
                );
            }
            for origin in ["plot1", "C2"] {
                let walk = figure_walk(&text, &names, piece_of(&names, origin));
                assert!(
                    position_of(&walk, "plot0") < position_of(&walk, "C0") && position_of(&walk, "C2") < position_of(&walk, "P0"),
                    "from {origin}: {walk:?}"
                );
                assert!(position_of(&walk, "P0") < position_of(&walk, "T1"));
            }
        }
    }

    #[test]
    fn j_and_k_cross_from_the_figure_to_its_paragraph_and_back_when_the_selection_began_in_the_figure() {
        let pieces = wrapped_pieces(false, true);
        let (text, names) = wrapped_text(&pieces, &(0..pieces.len()).collect::<Vec<_>>());
        let walk = figure_walk(&text, &names, piece_of(&names, "C2"));
        let after = &walk[position_of(&walk, "C2") + 1];
        let texts = [Some(Arc::new(text.clone()))];
        let at = (0, piece_of(&names, "C2"));
        let mut cache = crate::select::Pages::default();
        let origin = Some(at);
        let x = text.glyphs[at.1].rect[0];
        let (down, _) = crate::visual::step_n(&texts, (0, last_glyph_of(&names, "C2")), crate::visual::Motion::Down, Some(x), 1, origin, &mut cache);
        assert_eq!(&names[down.1], after, "down from the figure's last line goes on to the walk's next row");
        let (back, _) = crate::visual::step_n(&texts, down, crate::visual::Motion::Up, Some(x), 1, origin, &mut cache);
        assert_eq!(names[back.1], "C2", "and up returns to it");
    }

    fn last_glyph_of(names: &[String], name: &str) -> usize {
        names.iter().rposition(|n| n == name).unwrap()
    }

    /// The names of the pieces that `text` copies for a selection from `from` to `to`, begun at `from`, in the order they are copied.
    fn copied_pieces(text: &PageText, names: &[String], from: &str, to: &str) -> Vec<String> {
        let selection = Selection::new((0, piece_of(names, from)), (0, piece_of(names, to)));
        let texts = [Some(Arc::new(text.clone()))];
        let page = Page::new(text);
        let copied: String = parts(&texts, &selection).iter().map(|(_, p)| p.text(text, &page)).collect::<Vec<_>>().join("\n");
        copied.lines().map(|l| l.trim_end_matches('.').to_string()).collect()
    }

    #[test]
    fn the_text_copied_has_the_lines_of_the_figure_and_of_the_paragraph_never_mixed() {
        let pieces = wrapped_pieces(false, true);
        for order in orders(pieces.len()) {
            let (text, names) = wrapped_text(&pieces, &order);
            let place = |lines: &[String], n: &str| {
                lines.iter().position(|l| l.starts_with(n)).unwrap_or_else(|| panic!("{n} not copied: {lines:?} order {order:?}"))
            };
            for (from, to) in [("A1", "H0"), ("P1", "H0"), ("H0", "A1"), ("H0", "P1")] {
                let lines = copied_pieces(&text, &names, from, to);
                assert!(
                    place(&lines, "P3") < place(&lines, "T1") && place(&lines, "T1") < place(&lines, "plot0"),
                    "{from}-{to}: {lines:?} order {order:?}"
                );
                assert!(place(&lines, "plot2") < place(&lines, "C0"));
            }
            // From the figure, it is read first: the caption to its end, then the paragraph from its start.
            let lines = copied_pieces(&text, &names, "C1", "H0");
            assert!(place(&lines, "C2") < place(&lines, "P0") && place(&lines, "P0") < place(&lines, "T1"), "{lines:?} order {order:?}");
            assert!(!lines.iter().any(|l| l.starts_with("plot")), "the plot is before where it began: {lines:?}");
            // From after both, the paragraph is read first, so what is between is the caption's end.
            let lines = copied_pieces(&text, &names, "H0", "C1");
            assert!(!lines.iter().any(|l| l.starts_with('P') || l.starts_with('T')), "{lines:?} order {order:?}");
            for line in copied_pieces(&text, &names, "A1", "H0") {
                let (para, fig) = (line.contains('P') || line.contains('T'), line.contains('C') || line.contains("plot"));
                assert!(!(para && fig), "a line of both: {line}");
            }
        }
    }

    #[test]
    fn swapping_the_ends_of_a_selection_with_o_changes_neither_its_order_nor_what_it_covers() {
        let pieces = wrapped_pieces(false, true);
        let (text, names) = wrapped_text(&pieces, &(0..pieces.len()).collect::<Vec<_>>());
        let texts = [Some(Arc::new(text))];
        for (from, to) in [("P1", "C1"), ("C1", "P1"), ("A0", "Z0"), ("plot1", "H0")] {
            let (a, b) = ((0, piece_of(&names, from)), (0, piece_of(&names, to)));
            let mut forward = Selection::new(a, b);
            let mut swapped = Selection::new(b, a);
            forward.origin = a;
            swapped.origin = a;
            assert_eq!(parts(&texts, &forward), parts(&texts, &swapped), "{from}-{to}");
        }
    }

    #[test]
    fn stepping_back_passes_what_stepping_forward_passed_in_the_other_direction() {
        use crate::visual::{Motion, step_n};
        let pieces = wrapped_pieces(false, true);
        let (text, names) = wrapped_text(&pieces, &(0..pieces.len()).collect::<Vec<_>>());
        let texts = [Some(Arc::new(text))];
        for (start, end) in [("A0", "H0"), ("plot0", "H0")] {
            let (a, z) = ((0, piece_of(&names, start)), (0, piece_of(&names, end)));
            let walk = |from: (usize, usize), motion: Motion, until: (usize, usize)| {
                let mut cache = crate::select::Pages::default();
                let (mut at, mut seen) = (from, vec![names[from.1].clone()]);
                for _ in 0..2000 {
                    at = step_n(&texts, at, motion, None, 1, Some(a), &mut cache).0;
                    if seen.last() != Some(&names[at.1]) {
                        seen.push(names[at.1].clone());
                    }
                    if at == until {
                        break;
                    }
                }
                seen
            };
            let forward = walk(a, Motion::Right, z);
            let mut backward = walk(z, Motion::Left, a);
            backward.reverse();
            assert_eq!(forward, backward, "{start}-{end}");
        }
    }

    #[test]
    fn parts_are_made_again_when_only_the_direction_of_the_selection_changes() {
        let text = paragraph_and_caption();
        let (a, b) = ((0, glyph(&text, "caption line 3")), (0, glyph(&text, "paragraph line 2")));
        let texts = [Some(Arc::new(text))];
        let (mut cache, mut pages) = (PartsCache::default(), Pages::default());
        let forward = cache.get(&texts, &mut pages, &Selection::new(a, b));
        let backward = cache.get(&texts, &mut pages, &Selection::new(b, a));
        assert_ne!(forward, backward);
        assert_eq!(backward, parts(&texts, &Selection::new(b, a)));
    }

    #[test]
    fn within_the_paragraph_or_the_caption_beside_it_a_selection_stays_there() {
        let text = paragraph_and_caption();
        assert_eq!(taken(&text, "paragraph line 4", "paragraph line 1"), (vec![1, 2, 3, 4], vec![]));
        assert_eq!(taken(&text, "caption line 1", "caption line 4"), (vec![], vec![1, 2, 3, 4]));
    }

    #[test]
    fn ragged_panels_side_by_side_are_not_joined_into_rows() {
        let lefts = [
            "the user wants it",
            "something to eat that is not a fruit",
            "a bar is not one",
            "so bring me",
            "the user an energy bar",
            "plan one two",
        ];
        let rights = [
            "take the last letters",
            "of the words given",
            "the last letter of the first is y",
            "and of the next is a",
            "concatenating them is ya",
            "so the answer",
        ];
        let mut pieces: Vec<(&str, f32, f32)> = Vec::new();
        for n in 0..6 {
            pieces.push((lefts[n], 0.0, n as f32 * 9.0));
            pieces.push((rights[n], 240.0, n as f32 * 9.0));
        }
        let text = page(&pieces);
        let page = Page::new(&text);
        let at = |s: &str| page.sequence_at(glyph(&text, s)).unwrap();
        assert_ne!(at("the user an energy"), at("concatenating"), "a line of one panel is not on a row with the other's");
        assert!(at("plan one") < at("take the last"), "one panel is passed to its end before the other");
    }

    /// Rows 10 high in pitch 12 from `y`: `n` of a left column and `n` of a right one, with a gutter between.
    fn column(left: bool, y: f32, n: usize) -> Vec<[f32; 4]> {
        let x = if left { 0.0 } else { 120.0 };
        (0..n).map(|k| [x, y + k as f32 * 12.0, x + 100.0, y + k as f32 * 12.0 + 10.0]).collect()
    }

    #[test]
    fn a_denominator_under_the_end_of_a_line_is_read_after_the_numerator_over_it() {
        // Stewart, page 101, exercise 13: "13. tan x = sin x / cos x", where the text layer gives the numerator in the line of
        // "13. tan x =" and the denominator as a line of its own under it.
        let text = joined(&[
            &[("13.tanx=", [335.4, 410.0, 383.8, 419.0]), ("sinx", [388.6, 403.7, 410.2, 412.7])],
            &[("cosx", [387.8, 416.3, 411.0, 425.3])],
        ]);
        let page = Page::new(&text);
        let row = &page.sequence[row_of(&text, &page, "1")];
        let read: String = row.iter().map(|&g| text.glyphs[g].text.as_str()).collect();
        assert_eq!(read, "13.tanx=sinxcosx", "the row reads the line, then the numerator, then the denominator, not interleaved");
    }

    #[test]
    fn a_line_under_a_gap_in_the_line_above_is_not_read_after_the_glyph_past_the_gap() {
        // Stewart, page 229, exercise 58: "58. Let f(x) = x / √(1 − cos 2x)." The text layer gives the denominator first, set lower
        // than the line, in the gap between its "=" and its full stop, then the line from a mark ";" in the margin. (The numerator
        // is on a row of its own.)
        let text = joined(&[
            &[("s1cos2x", [401.8, 491.3, 449.0, 500.6])],
            &[(";", [329.0, 485.2, 338.5, 494.2]), ("58.Letf(x)=", [341.4, 484.0, 397.7, 493.0]), (".", [451.7, 484.0, 453.9, 493.0])],
        ]);
        let page = Page::new(&text);
        let row = &page.sequence[row_of(&text, &page, "5")];
        let read: String = row.iter().map(|&g| text.glyphs[g].text.as_str()).collect();
        assert!(read.contains("s1cos2x") && read.ends_with("x."), "the full stop after the denominator ends the row, but it reads {read:?}");
    }

    #[test]
    fn the_columns_over_a_heading_alone_in_one_of_them_are_read_before_it() {
        // Two columns, a heading in a larger font at the head of the left one with nothing beside it, then two columns again.
        let mut boxes = column(true, 0.0, 5);
        boxes.extend(column(false, 0.0, 5));
        boxes.push([0.0, 72.0, 50.0, 84.0]);
        boxes.extend(column(true, 96.0, 5));
        boxes.extend(column(false, 96.0, 5));
        let order = block_order(&boxes, (0..boxes.len()).collect(), 10.0);
        let pos = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!(pos(9) < pos(10), "the right column above the heading is read before it");
        assert!(pos(10) < pos(11), "the heading is read before the columns under it");
    }

    #[test]
    fn a_footer_across_the_page_does_not_hide_the_columns_above_it() {
        // Two columns with a gap across both, then a footer of two lines across the whole page.
        let mut boxes = column(true, 0.0, 5);
        boxes.extend(column(false, 0.0, 5));
        boxes.extend(column(true, 78.0, 5));
        boxes.extend(column(false, 78.0, 5));
        boxes.push([0.0, 150.0, 220.0, 160.0]);
        boxes.push([0.0, 162.0, 220.0, 172.0]);
        let order = block_order(&boxes, (0..boxes.len()).collect(), 10.0);
        let pos = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!(pos(14) < pos(5), "the left column is read to its end before the right column starts");
    }

    #[test]
    fn labels_in_the_margin_over_a_footer_are_read_each_with_its_paragraph() {
        // Stewart, page 18: a label of a line or two in the margin beside each paragraph, one set on the first line of its
        // paragraph, then a footer of two lines across the whole page. (The start of each row's text, with its box.)
        let pieces = [
            ("xviPreface", [35.3, 34.4, 108.2, 44.4]),
            ("2.7and2.8dea", [188.3, 63.7, 539.3, 73.7]),
            ("numerically)", [188.3, 75.7, 539.3, 85.7]),
            ("plesandexerc", [188.3, 87.7, 539.3, 97.7]),
            ("tivesareintr", [188.3, 99.7, 328.7, 109.7]),
            ("3Differentia", [80.8, 126.2, 175.9, 135.7]),
            ("Allthebasicf", [188.3, 126.6, 539.2, 136.6]),
            ("functions,ar", [188.3, 138.6, 539.2, 148.6]),
            ("studentsarea", [188.3, 150.6, 539.2, 160.6]),
            ("coveredinthi", [188.3, 162.6, 282.3, 172.6]),
            ("4Application", [40.7, 189.1, 175.9, 198.6]),
            ("Thebasicfact", [188.3, 189.5, 539.2, 199.5]),
            ("MeanValueThe", [188.3, 201.5, 539.2, 211.5]),
            ("calculusandc", [188.3, 213.5, 539.2, 223.5]),
            ("zationproble", [188.3, 225.5, 539.3, 235.5]),
            ("head42°tosee", [188.3, 237.5, 336.7, 247.5]),
            ("5IntegralsTh", [129.6, 264.0, 539.2, 274.4]),
            ("sigmanotatio", [188.3, 276.4, 539.3, 286.4]),
            ("AppendixE.)E", [188.3, 288.4, 539.3, 298.4]),
            ("contextsando", [188.3, 300.4, 442.7, 310.4]),
            ("6Application", [55.1, 326.9, 175.9, 336.4]),
            ("HereIpresent", [188.3, 327.3, 539.3, 337.3]),
            ("canreasonabl", [188.3, 339.3, 539.3, 349.3]),
            ("areemphasize", [188.3, 351.3, 539.3, 361.3]),
            ("estimatewith", [188.3, 363.3, 461.3, 373.3]),
            ("7Techniqueso", [60.1, 389.8, 175.9, 399.3]),
            ("Allthestanda", [188.3, 390.2, 539.3, 400.2]),
            ("recognizewhi", [188.3, 402.2, 539.3, 412.2]),
            ("Ipresentastr", [188.3, 414.2, 539.3, 424.2]),
            ("Section7.6.", [188.3, 426.2, 236.0, 436.2]),
            ("Herearetheap", [188.3, 453.1, 539.3, 463.1]),
            ("8FurtherAppl", [81.6, 453.8, 176.3, 463.3]),
            ("usefultohave", [188.3, 465.1, 539.2, 475.1]),
            ("ofIntegratio", [119.3, 465.8, 176.3, 475.3]),
            ("ogy,economic", [188.3, 477.1, 539.3, 487.1]),
            ("includedasec", [188.3, 489.1, 539.2, 499.1]),
            ("becoveredina", [188.3, 501.1, 539.3, 511.1]),
            ("studentsandf", [188.3, 513.1, 418.9, 523.1]),
            ("9Differentia", [75.9, 539.6, 175.9, 549.1]),
            ("Modelingisth", [188.3, 540.0, 539.3, 550.0]),
            ("Directionfie", [188.3, 552.0, 539.2, 562.0]),
            ("solvedexplic", [188.3, 564.0, 539.2, 574.0]),
            ("consideratio", [188.3, 576.0, 539.3, 586.0]),
            ("forpopulatio", [188.3, 588.0, 539.2, 598.0]),
            ("introduction", [188.3, 600.0, 539.3, 610.0]),
            ("preymodelsto", [188.3, 612.0, 422.2, 622.0]),
            ("Thischapteri", [188.3, 638.9, 539.3, 648.9]),
            ("10Parametric", [73.5, 639.6, 176.3, 649.1]),
            ("tothem.Param", [188.3, 650.9, 539.2, 660.9]),
            ("andPolarCoor", [84.8, 651.6, 176.3, 661.1]),
            ("involvefamil", [188.3, 662.9, 539.3, 672.9]),
            ("coordinatesp", [188.3, 674.9, 441.6, 684.9]),
            ("Copyright201", [79.3, 700.7, 530.9, 705.7]),
            ("Editorialrev", [70.0, 707.8, 540.3, 712.8]),
        ];
        let text = rects(&pieces);
        let page = Page::new(&text);
        let row = |start: &str| {
            let k = pieces.iter().position(|p| p.0 == start).unwrap();
            page.sequence_at(pieces[..k].iter().map(|p| p.0.chars().count()).sum()).unwrap()
        };
        for (paragraph_above, label) in [("coveredinthi", "4Application"), ("contextsando", "6Application"), ("Section7.6.", "8FurtherAppl")] {
            assert!(row(paragraph_above) < row(label), "the paragraph above the label {label:?} is read before it");
        }
    }

    #[test]
    fn a_row_across_the_gutter_does_not_cut_two_columns_that_carry_on_below_it() {
        // Listed as the text layer does: the whole left column, then the whole right one; a page number across the gutter between.
        let mut boxes = column(true, 0.0, 5);
        boxes.extend(column(true, 100.0, 5));
        boxes.extend(column(false, 0.0, 5));
        boxes.extend(column(false, 100.0, 5));
        boxes.push([90.0, 75.0, 130.0, 85.0]);
        let order = block_order(&boxes, (0..boxes.len()).collect(), 10.0);
        let pos = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!(pos(9) < pos(10), "the left column is read to its end before the right column starts");
    }

    #[test]
    fn a_cut_that_is_refused_does_not_stop_the_next_widest_from_being_tried() {
        // A heading above two columns, a gap under it (the narrower), and a row across the gutter far below the columns' first rows,
        // so that the widest gap (above that row) is refused as the columns carry on across it.
        let mut boxes = vec![[0.0, -20.0, 220.0, -10.0]];
        boxes.extend(column(true, 0.0, 5));
        boxes.extend(column(true, 100.0, 5));
        boxes.extend(column(false, 0.0, 5));
        boxes.extend(column(false, 100.0, 5));
        boxes.push([90.0, 75.0, 130.0, 85.0]);
        // The heading is listed last, as the text layer may list it.
        boxes.rotate_left(1);
        let heading = boxes.len() - 1;
        let order = block_order(&boxes, (0..boxes.len()).collect(), 10.0);
        let pos = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!(pos(heading) < pos(0), "the heading is read before the columns under it");
        assert!(pos(4) < pos(10), "and the left column is read to its end before the right one starts");
    }

    #[test]
    fn a_label_in_a_big_font_beside_its_rows_is_not_cut_off_from_them() {
        // Two labels 40 high and 100 wide, left of rows of text 10 high, and listed after the rows.
        let mut boxes = column(false, 0.0, 8);
        boxes.push([0.0, 0.0, 100.0, 40.0]);
        boxes.push([0.0, 60.0, 100.0, 100.0]);
        let order = block_order(&boxes, (0..boxes.len()).collect(), 10.0);
        let pos = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!(pos(0) < pos(9), "the second label is not read before the rows it stands beside");
    }

    #[test]
    fn a_turned_row_neither_makes_nor_blocks_a_gap() {
        // Two columns with a tall turned row (a margin stamp) running down across the gutter.
        let mut boxes = column(true, 0.0, 10);
        boxes.extend(column(false, 0.0, 10));
        boxes.push([105.0, 0.0, 115.0, 200.0]);
        // Listed right column first, as the text layer may: the cut puts the left one first.
        let order = block_order(&boxes, (10..21).chain(0..10).collect(), 10.0);
        let pos = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!(pos(9) < pos(10), "the left column is read before the right column despite the turned row");
    }

    #[test]
    fn a_band_across_the_page_splits_top_from_bottom_before_the_columns_above_it() {
        // Two columns, then a gap, then a paragraph under the left column only: the gutter runs down all the rows, but what is
        // above the gap is read before what is below it. Listed as the text layer does: left column, the paragraph, right column.
        let mut boxes = column(true, 0.0, 5);
        boxes.extend(column(true, 120.0, 3));
        boxes.extend(column(false, 0.0, 5));
        let order = block_order(&boxes, (0..boxes.len()).collect(), 10.0);
        let pos = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!(pos(12) < pos(5), "the right column is read before the paragraph under the band");
        assert!(pos(4) < pos(8), "and the left column is read to its end before the right one");
    }

    #[test]
    fn a_tall_row_in_a_small_font_keeps_its_gutter() {
        // A wrapped cell 100 wide and 100 high in a font of 10, left of a column of rows, listed after them: the gutter between
        // them stands, as the cell is wide for its font; it is not as narrow as a label.
        let mut boxes = column(false, 0.0, 8);
        boxes.push([0.0, 0.0, 100.0, 100.0]);
        let mut sizes = vec![10.0; 8];
        sizes.push(10.0);
        let mut found = Vec::new();
        let order = block_order_with(&boxes, &sizes, (0..boxes.len()).collect(), 10.0, &mut found, &[]);
        let pos = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!(pos(8) < pos(0), "the cell is read before the column to the right of it");
        assert!(found.is_empty(), "the two are blocks of their own and not text beside other text");
    }

    /// A page of glyphs with the rectangles given, one line each: `(text, rect)`, a glyph the width of the rect.
    fn rects(pieces: &[(&str, [f32; 4])]) -> PageText {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, (s, r)) in pieces.iter().enumerate() {
            let w = (r[2] - r[0]) / s.chars().count() as f32;
            for (c, ch) in s.chars().enumerate() {
                let x = r[0] + c as f32 * w;
                glyphs.push(TextGlyph::new(ch.to_string(), [x, r[1], x + w, r[3]], [[x, r[1]], [x + w, r[1]], [x + w, r[3]], [x, r[3]]], [1.0, 0.0]));
                line_of.push(n as u32);
                space_before.push(false);
            }
        }
        PageText { glyphs, line_of, space_before }
    }

    #[test]
    fn a_line_is_a_script_of_a_taller_one_it_overlaps_but_not_of_a_turned_label_or_when_it_only_touches() {
        let text = rects(&[
            ("base text", [0.0, 0.0, 54.0, 8.0]),
            ("2", [54.0, 0.0, 58.0, 3.0]),
            ("T", [100.0, 0.0, 108.0, 80.0]),
            ("qrs", [112.0, 30.0, 130.0, 38.0]),
            ("under", [200.0, 0.0, 230.0, 8.0]),
            ("z", [230.0, 7.9, 234.0, 11.0]),
        ]);
        let lines = lines(&text);
        let at = |c: &str| line_of(&lines, text.glyphs.iter().position(|g| g.text == c).unwrap()).unwrap();
        assert!(is_script(&lines, at("2")), "a small line level with the end of a line is its exponent");
        assert!(!is_script(&lines, at("q")), "the text beside a turned label is not its script");
        assert!(!is_script(&lines, at("z")), "a line that only touches the one beside it by a sliver is a row of its own");
    }

    #[test]
    fn a_line_of_a_paragraph_beside_a_line_made_tall_by_a_formula_is_a_row_of_its_own() {
        // 2305.18290 page 7: the line with a formula in it reaches down over the top of the next line of the paragraph.
        let text = rects(&[
            ("algorithms learn a policy from a dataset of prompts", [108.0, 401.3, 504.0, 417.5]),
            ("sentiment generation, x is a prefix of a movie review", [108.0, 415.0, 504.3, 425.0]),
            ("must generate y with positive sentiment of the review", [108.0, 425.9, 504.0, 435.9]),
        ]);
        let lines = lines(&text);
        let at = |c: &str| line_of(&lines, text.glyphs.iter().position(|g| g.text == c).unwrap()).unwrap();
        assert!(!is_script(&lines, at("x")), "a line as wide as a column of text is not a script of the line above");
        let page = Page::new(&text);
        assert_eq!(page.line_beside(at("l"), true, 150.0, &|_| true), Some(at("x")), "down from the tall line goes to the next line, not past it");
    }

    #[test]
    fn a_row_of_a_table_looks_further_for_the_row_below_it_than_a_line_of_text_does() {
        // The rows of a table with a label for each, 3.5 line heights apart: further than the next line of a paragraph is.
        let rows = rects(&[
            ("first row", [100.0, 200.0, 160.0, 210.0]),
            ("11.1  38.7", [300.0, 200.0, 360.0, 210.0]),
            ("second row", [100.0, 245.0, 160.0, 255.0]),
            ("12.6  32.8", [300.0, 245.0, 360.0, 255.0]),
        ]);
        let found = lines(&rows);
        let at = |c: &str| line_of(&found, rows.glyphs.iter().position(|g| g.text == c).unwrap()).unwrap();
        assert_eq!(line_beside(&found, at("1"), true, 320.0), Some(at("2")), "the row below is found past the reach of a paragraph's");
        let alone = rects(&[("11.1  38.7", [300.0, 200.0, 360.0, 210.0]), ("12.6  32.8", [300.0, 245.0, 360.0, 255.0])]);
        let found = lines(&alone);
        assert_eq!(line_beside(&found, 0, true, 320.0), None, "a line with no cell beside it does not look that far");
    }

    #[test]
    fn line_beside_leaves_out_the_lines_the_filter_does_not_accept() {
        let text = page(&[("alpha one", 0.0, 0.0), ("bravo two", 0.0, 12.0), ("charlie three", 0.0, 24.0)]);
        let page = Page::new(&text);
        let at = |c: &str| line_of(&page.lines, text.glyphs.iter().position(|g| g.text == c).unwrap()).unwrap();
        let (first, second, third) = (at("a"), at("b"), at("c"));
        assert_eq!(page.line_beside(first, true, 3.0, &|_| true), Some(second));
        assert_eq!(page.line_beside(first, true, 3.0, &|k| k != second), Some(third), "the line the filter refuses is passed over");
        assert_eq!(page.line_beside(third, false, 3.0, &|k| k != second), Some(first));
    }

    /// Two tables side by side, each with its caption: the second's header level with the last line of the first's caption.
    fn tables_side_by_side() -> PageText {
        page(&[
            ("Table 1: the first table has a", 0.0, 0.0),
            ("caption of three lines that is long a", 0.0, 10.0),
            ("and its last line is here and more", 0.0, 20.0),
            ("Table 2: the second table has a", 224.0, 0.0),
            ("caption that goes on a little", 224.0, 10.0),
            ("Name              Value", 0.0, 45.0),
            ("a                 1", 0.0, 57.0),
            ("b                 2", 0.0, 69.0),
            ("Item              Count", 224.0, 45.0),
            ("c                 3", 224.0, 57.0),
            ("d                 4", 224.0, 69.0),
        ])
    }

    #[test]
    fn the_rows_of_tables_side_by_side_are_read_one_table_after_the_other_and_never_merged() {
        let text = tables_side_by_side();
        let page = Page::new(&text);
        let of_first = |g: usize| matches!(text.line_of[g], 0..=2 | 5..=7);
        let first = |row: &Vec<usize>| row.iter().all(|&g| of_first(g));
        assert!(page.sequence.iter().all(|row| first(row) || row.iter().all(|&g| !of_first(g))), "no row holds both tables");
        let body = |lines: std::ops::RangeInclusive<u32>| {
            let at: Vec<usize> = (0..text.glyphs.len())
                .filter(|&g| lines.contains(&text.line_of[g]))
                .map(|g| page.sequence_of[g])
                .filter(|&r| r != usize::MAX)
                .collect();
            (*at.iter().min().unwrap(), *at.iter().max().unwrap())
        };
        let (first_body, second_body) = (body(5..=7), body(8..=10));
        assert!(first_body.1 < second_body.0, "the first table's rows are all read before the second's");
    }

    /// `rects` with several pieces on one line of the text layer: for each line, each piece `(text, rect)`, a glyph as wide as the others
    /// of its piece. A space in the text is a gap of 2.5 between words, a tab one of 10.5 between cells, and neither is a glyph.
    fn joined(lines: &[&[(&str, [f32; 4])]]) -> PageText {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, pieces) in lines.iter().enumerate() {
            for (s, r) in pieces.iter() {
                let gap = |c: char| match c {
                    ' ' => 2.5,
                    '\t' => 10.5,
                    _ => 0.0,
                };
                let (gaps, glyphs_in) = (s.chars().map(gap).sum::<f32>(), s.chars().filter(|&c| gap(c) == 0.0).count() as f32);
                let w = (r[2] - r[0] - gaps) / glyphs_in;
                let mut x = r[0];
                for ch in s.chars() {
                    if gap(ch) > 0.0 {
                        x += gap(ch);
                        continue;
                    }
                    glyphs.push(TextGlyph::new(
                        ch.to_string(),
                        [x, r[1], x + w, r[3]],
                        [[x, r[1]], [x + w, r[1]], [x + w, r[3]], [x, r[3]]],
                        [1.0, 0.0],
                    ));
                    line_of.push(n as u32);
                    space_before.push(false);
                    x += w;
                }
            }
        }
        PageText { glyphs, line_of, space_before }
    }

    /// The row of `sequence` that the glyph `first` is in.
    fn row_of(text: &PageText, page: &Page, first: &str) -> usize {
        page.sequence_at(glyph(text, first)).unwrap()
    }

    /// Table 12 of 2201.11903 (page 28), the part with the labels SVAMP and ASDiv: the text layer reads the labels and the
    /// continuation lines of the examples, a wide line, and later the first lines of the examples, which stand on the labels' rows.
    fn table_12() -> PageText {
        rects(&[
            ("SVAMP", [111.0, 453.0, 144.0, 463.0]),
            ("pack.Howmuchdoyouhavetopaytobuyeachpack?", [232.0, 465.0, 430.0, 474.0]),
            ("ASDiv", [111.0, 480.0, 139.0, 490.0]),
            ("Ellenhave?", [232.0, 492.0, 274.0, 501.0]),
            ("AQuA254Acarisbeingdriven,inastraightlineandatauniformspeed,towardsthebase", [111.0, 507.0, 513.0, 517.0]),
            ("ofaverticaltower.Thetopofthetowerisobservedfromthecarand,inthe", [232.0, 519.0, 513.0, 528.0]),
            ("MAWPS:SingleEq508Bennyboughtasoftdrinkfor2dollarsand5candybars.Hespentatotalof27", [111.0, 593.0, 513.0, 603.0]),
            ("MAWPS:MultiArith600", [111.0, 647.0, 221.0, 657.0]),
            ("Theschoolcafeteriaordered42redapplesand7greenapplesforstudents", [232.0, 648.0, 513.0, 657.0]),
            ("1,000Eachpackofdvdscosts76dollars.Ifthereisadiscountof25dollarsoneach", [203.0, 453.0, 513.0, 463.0]),
            ("2,096EllenhassixmoreballsthanMarin.Marinhasnineballs.Howmanyballsdoes", [203.0, 480.0, 513.0, 490.0]),
        ])
    }

    #[test]
    fn the_first_line_of_an_example_read_late_is_put_back_on_the_row_of_its_label_past_labels_of_other_rows() {
        let text = table_12();
        let page = Page::new(&text);
        for (label, first_line, continued) in [("SVAMP", "1,000", "pack."), ("ASDiv", "2,096", "Ellen")] {
            let (label, first_line, continued) = (row_of(&text, &page, label), row_of(&text, &page, first_line), row_of(&text, &page, continued));
            assert!(label < first_line && first_line < continued, "the example's first line is read after its label and before its other lines");
        }
    }

    /// The table of the sample responses of 2305.18290 (page 21): the prompts in the left column and the responses in the right, in
    /// the order of the text layer, which reads some lines of the right column after the whole page.
    fn two_columns_with_late_lines() -> PageText {
        let left = |y: f32| [115.0, y, 299.0, y + 10.0];
        let right = |y: f32| [310.0, y, 495.0, y + 10.0];
        rects(&[
            ("Prompt", [115.0, 75.0, 147.0, 85.0]),
            ("SUBREDDIT:r/relationshipsandsomething", left(91.0)),
            ("TITLE:Thegirlandtheboyhavebeenseeing", left(102.0)),
            ("A1whenwhenwhenwhenwhenwhenwhenwhenwhen", right(102.0)),
            ("seeingforamonthdidnotrespondtomeatall", left(113.0)),
            ("A2whenwhenwhenwhenwhenwhenwhenwhenwhen", right(113.0)),
            ("yesterdaywhilehangingoutwithafriendish", left(124.0)),
            ("A3whenwhenwhenwhenwhenwhenwhenwhenwhen", right(124.0)),
            ("POST:Shegetsterribleservicewhileatheri", left(146.0)),
            ("A5whenwhenwhenwhenwhenwhenwhenwhenwhen", right(146.0)),
            ("house,butItextedher3timesyesterday,4-5", left(157.0)),
            ("A6whenwhenwhenwhenwhenwhenwhenwhenwhen", right(157.0)),
            ("Response", [311.0, 75.0, 351.0, 85.0]),
            ("A0girlwhenwhenwhenwhenwhenwhenwhenwhen", [311.0, 91.0, 495.0, 101.0]),
            ("A4whenwhenwhenwhenwhenwhenwhenwhenwhen", [310.0, 135.0, 495.0, 145.0]),
        ])
    }

    #[test]
    fn lines_of_a_column_read_after_the_other_column_are_put_back_among_the_lines_of_their_column() {
        let text = two_columns_with_late_lines();
        let page = Page::new(&text);
        let at = |s: &str| row_of(&text, &page, s);
        assert!(at("Response") < at("A0") && at("A0") < at("A1"), "the head of the column is read first");
        assert!(at("A3") < at("A4") && at("A4") < at("A5"), "the line at y 135 is read between the lines above and below it");
    }
    /// Table 6 of 2201.11903 (page 22), without its caption: the labels in the left column, which the text layer reads (some with the
    /// first values that stand on their rows) before the rest of the value column.
    fn table_6() -> PageText {
        joined(&[
            &[("Table 6: Ablation and robustness results for arithmetic reasoning datasets. Chain of thought generally", [108.0, 78.0, 504.0, 88.0])],
            &[("outperforms ablations by a large amount. Equation only performs in between standard prompting", [108.0, 89.0, 504.0, 99.0])],
            &[("and chain of thought prompting, as it allows for intermediate reasoning steps via equations but does", [108.0, 100.0, 504.0, 110.0])],
            &[("not leverage natural language. Chain of thought prompting has variance when used", [108.0, 110.0, 504.0, 120.0])],
            &[("with prompts written by different annotators or when using other exemplars, but still outperforms", [108.0, 121.0, 504.0, 131.0])],
            &[("standard prompting by a large margin. Standard deviation shown is for different order of few-shot", [108.0, 132.0, 504.0, 142.0])],
            &[("prompting exemplars, with five different random seeds. Results here are shown for LaMDA 137B, as", [108.0, 143.0, 504.0, 153.0])],
            &[("additional queries for GPT-3 and PaLM are both limited and expensive.", [108.0, 154.0, 393.0, 164.0])],
            &[("GSM8KSVAMPASDivMAWPS", [283.56, 168.50, 458.56, 178.46])],
            &[("Standard prompting", [150.95, 184.41, 230.37, 194.37])],
            &[
                ("Chain of thought prompting", [150.95, 195.32, 262.48, 205.28]),
                ("14.3 ± 0.4\t36.7 ± 0.4\t46.6 ± 0.7\t57.9 ± 1.5", [282.45, 195.32, 458.56, 205.28]),
            ],
            &[("Ablations", [150.95, 214.73, 189.69, 224.69])],
            &[("· equation only", [150.95, 225.64, 210.72, 235.60])],
            &[("· variable compute only", [150.95, 236.55, 245.05, 246.51])],
            &[("· reasoning after answer", [150.95, 247.46, 246.39, 257.42])],
            &[("Robustness", [150.95, 266.87, 196.14, 276.83])],
            &[("· different annotator (B)", [150.95, 277.78, 246.15, 287.74])],
            &[("· different annotator (C)", [150.95, 288.69, 246.15, 298.65])],
            &[
                ("· intentionally concise style", [150.95, 299.60, 260.25, 309.56]),
                ("11.1 ± 0.3\t38.7 ± 0.8\t48.0 ± 0.3\t59.6 ± 0.7", [282.45, 299.60, 458.56, 309.56]),
            ],
            &[
                ("· exemplars from GSM8K (α)", [150.95, 310.51, 270.50, 320.47]),
                ("12.6 ± 0.6\t32.8 ± 1.1\t44.1 ± 0.9\t53.9 ± 1.1", [282.45, 310.51, 458.56, 320.47]),
            ],
            &[
                ("· exemplars from GSM8K (β)", [150.95, 321.41, 270.25, 331.38]),
                ("12.7 ± 0.5\t34.8 ± 1.1\t46.9 ± 0.6\t60.9 ± 0.8", [282.45, 321.41, 458.56, 331.38]),
            ],
            &[
                ("· exemplars from GSM8K (γ)", [150.95, 332.32, 269.80, 342.29]),
                ("12.6 ± 0.7\t35.6 ± 0.5\t44.4 ± 2.6\t54.2 ± 4.7", [282.45, 332.32, 458.56, 342.29]),
            ],
            &[("6.5 ± 0.4\t29.5 ± 0.6\t40.1 ± 0.6\t43.2 ± 0.9", [287.43, 184.41, 458.56, 194.37])],
            &[("5.4 ± 0.2\t35.1 ± 0.4\t45.9 ± 0.6\t50.1 ± 1.0", [287.43, 225.64, 458.56, 235.60])],
            &[("6.4 ± 0.3\t28.0 ± 0.6\t39.4 ± 0.4\t41.3 ± 1.1", [287.43, 236.55, 458.56, 246.51])],
            &[("6.1 ± 0.4\t30.7 ± 0.9\t38.6 ± 0.6\t43.6 ± 1.0", [287.43, 247.46, 458.56, 257.42])],
            &[("15.5 ± 0.6\t35.2 ± 0.4\t46.5 ± 0.4\t58.2 ± 1.0", [282.45, 277.78, 458.56, 287.74])],
            &[("17.6 ± 1.0\t37.5 ± 2.0\t48.7 ± 0.7\t60.1 ± 2.0", [282.45, 288.69, 458.56, 298.65])],
        ])
    }

    /// The first glyph of the value in the column of the table at the top `y`.
    fn value_at(text: &PageText, y: f32) -> usize {
        (0..text.glyphs.len()).find(|&g| (text.glyphs[g].rect[1] - y).abs() < 0.1 && text.glyphs[g].rect[0] > 280.0).unwrap()
    }

    #[test]
    fn k_from_the_first_of_a_group_of_labels_goes_to_the_label_above_not_to_a_value() {
        let text = table_6();
        let texts = vec![Some(Arc::new(text.clone()))];
        let mut cache = Pages::default();
        let from = (0..text.glyphs.len()).find(|&g| (text.glyphs[g].rect[1] - 310.51).abs() < 0.1).unwrap();
        let to = crate::visual::step_n(&texts, (0, from), crate::visual::Motion::Up, None, 1, None, &mut cache).0;
        assert_eq!(text.glyphs[to.1].rect[1], 299.60, "k goes to the label of the row above");
        assert!(text.glyphs[to.1].rect[0] < 280.0, "and not to its value");
    }

    #[test]
    fn j_goes_down_a_column_of_values_read_in_two_parts_and_k_comes_back() {
        let text = table_6();
        let texts = vec![Some(Arc::new(text.clone()))];
        let mut cache = Pages::default();
        let mut step = |from: usize, motion: crate::visual::Motion| {
            let to = crate::visual::step_n(&texts, (0, from), motion, None, 1, None, &mut cache).0;
            text.glyphs[to.1].rect[1]
        };
        assert_eq!(step(value_at(&text, 225.64), crate::visual::Motion::Down), 236.55, "j goes to the next value, not to the label beside it");
        assert_eq!(step(value_at(&text, 236.55), crate::visual::Motion::Up), 225.64, "k goes to the value above, not to the labels at the foot");
    }

    /// A caption set into a paragraph across a gutter narrower than a line is high (Figure 6 of 2201.11903, page 6, in our own words):
    /// its lines are lines of their own, and not one cell that wraps.
    #[test]
    fn the_lines_of_a_caption_set_into_a_paragraph_across_a_narrow_gutter_are_rows_of_their_own() {
        // One line of the paragraph, ending in a hyphen, leaves a gutter of 8, less than a line is high.
        let mut pieces: Vec<(&str, [f32; 4])> = (0..9)
            .map(|n| {
                (
                    "wordsofaparagraphthatwrapsroundafigure",
                    [108.0, 522.0 + n as f32 * 11.0, if n == 5 { 337.0 } else { 335.0 }, 532.0 + n as f32 * 11.0],
                )
            })
            .collect();
        let caption = ["Figure9:acaptionthatruns", "onoverseverallinesbeside", "theparagraphtotheleftof", "itandendsonashortline", "atlast."];
        for (n, line) in caption.iter().enumerate() {
            let right = if n == caption.len() - 1 { 400.0 } else { 505.0 };
            pieces.push((line, [345.0, 565.0 + n as f32 * 11.0, right, 575.0 + n as f32 * 11.0]));
        }
        pieces.push(("andtheparagraphgoesonbelowthecaptionacrossthewholewidthofthepage", [108.0, 626.0, 505.0, 636.0]));
        pieces.push(("andendsonthislinebelowit", [108.0, 637.0, 300.0, 647.0]));
        let text = rects(&pieces);
        let page = Page::new(&text);
        let firsts: Vec<usize> = (0..text.glyphs.len()).filter(|&g| g == 0 || text.line_of[g] != text.line_of[g - 1]).collect();
        let rows: Vec<usize> = (9..9 + caption.len()).map(|n| page.sequence_at(firsts[n]).unwrap()).collect();
        assert!(rows.windows(2).all(|w| w[0] < w[1]), "each line of the caption is a row of its own, top to bottom: {rows:?}");
    }

    /// The plot of Figure 4 of 2201.11903 (page 5), as its text layer lists it: a paragraph beside it, the legend, LaMDA GPT PaLM,
    /// the tick at the top, then the turned label of the axis, in two lines side by side (the unit before the name), and the ticks below.
    fn figure_4() -> PageText {
        let paragraph: Vec<(&str, [f32; 4])> = (0..10)
            .map(|n| ("Thetextofaparagraphthatrunsonbesidethefigure,wrappedinlines", [108.0, 74.0 + n as f32 * 10.8, 297.0, 84.0 + n as f32 * 10.8]))
            .collect();
        let mut text = rects(&[
            paragraph[0],
            paragraph[1],
            paragraph[2],
            paragraph[3],
            paragraph[4],
            paragraph[5],
            paragraph[6],
            paragraph[7],
            paragraph[8],
            paragraph[9],
            ("Standardprompting", [392.0, 79.0, 464.0, 88.0]),
            ("Chain-of-thoughtprompting", [392.0, 90.0, 494.0, 99.0]),
            ("Priorsupervisedbest", [392.0, 102.0, 468.0, 111.0]),
            ("LaMDAGPTPaLM", [354.0, 122.0, 488.0, 131.0]),
            ("60", [333.0, 133.0, 342.0, 142.0]),
        ]);
        let n = text.line_of.len() as u32;
        let mut turned = |s: &str, x: [f32; 2], y: [f32; 2], line: u32| {
            let h = (y[1] - y[0]) / s.chars().count() as f32;
            for (k, ch) in s.chars().enumerate() {
                let top = y[1] - (k + 1) as f32 * h;
                text.glyphs.push(TextGlyph::new(
                    ch.to_string(),
                    [x[0], top, x[1], top + h],
                    [[x[0], top + h], [x[0], top], [x[1], top], [x[1], top + h]],
                    [0.0, -1.0],
                ));
                text.line_of.push(n + line);
                text.space_before.push(false);
            }
        };
        turned("solverate(%)", [322.6, 331.5], [141.9, 192.1], 0);
        turned("GSM8K", [312.6, 321.6], [151.8, 182.2], 1);
        let ticks = rects(&[("40", [333.0, 153.0, 342.0, 162.0]), ("20", [333.0, 173.0, 342.0, 181.0]), ("0", [338.0, 192.0, 342.0, 201.0])]);
        for (g, line) in ticks.glyphs.into_iter().zip(ticks.line_of) {
            text.glyphs.push(g);
            text.line_of.push(n + 2 + line);
            text.space_before.push(false);
        }
        text
    }

    #[test]
    fn a_turned_label_is_read_after_the_rows_above_its_top_and_from_its_foot() {
        let text = figure_4();
        let page = Page::new(&text);
        let (legend, lamda, label, tick_above, tick_below) = (
            row_of(&text, &page, "Standard"),
            row_of(&text, &page, "LaMDA"),
            row_of(&text, &page, "GSM8K"),
            row_of(&text, &page, "60"),
            row_of(&text, &page, "40"),
        );
        assert!(legend < lamda && lamda < tick_above, "the legend, then the plot's header");
        assert!(
            tick_above < label,
            "the tick level with the top of the label is read before it: {:?}",
            page.sequence.iter().map(|r| picked_text(&text, r)).collect::<Vec<_>>()
        );
        assert!(
            label < tick_below,
            "the ticks below its top are read after it: {:?}",
            page.sequence.iter().map(|r| picked_text(&text, r)).collect::<Vec<_>>()
        );
        let (foot, head) = (glyph(&text, "GSM8K"), glyph(&text, "solve"));
        let row = &page.sequence[label];
        assert!(
            matches!((row.iter().position(|&g| g == foot), row.iter().position(|&g| g == head)), (Some(a), Some(b)) if a < b),
            "the row starts at the foot of the label"
        );
        let mut all: Vec<usize> = row.clone();
        all.sort_unstable();
        let copied = row_text(&text, &page, &all);
        assert!(matches!((copied.find("GSM8K"), copied.find("solve")), (Some(a), Some(b)) if a < b), "copied from its foot: {copied}");
    }

    #[test]
    fn a_turned_label_set_slightly_askew_is_copied_in_the_order_of_its_text() {
        // Each glyph of the label sits a little left of the one before it, as at 90.1 degrees: sorted by x they would come out reversed.
        let mut text = figure_4();
        let label = glyph(&text, "GSM8K");
        for k in 0..5 {
            for x in [0, 2] {
                text.glyphs[label + k].rect[x] -= 0.3 * k as f32;
            }
        }
        let page = Page::new(&text);
        let walked: Vec<usize> = page.sequence.iter().flatten().copied().filter(|g| (label..label + 5).contains(g)).collect();
        assert_eq!(walked, (label..label + 5).collect::<Vec<_>>(), "the caret walks the label along its text");
        let mut all: Vec<usize> = (label..label + 5).collect();
        all.sort_unstable();
        let copied = row_text(&text, &page, &all);
        assert_eq!(copied.trim(), "GSM8K", "read along the text, not across it: {copied}");
    }

    #[test]
    fn a_turned_label_keeps_its_place_before_rows_far_above_or_far_aside() {
        let label = [100.0, 200.0, 109.0, 250.0];
        let boxes = [label, [95.0, 100.0, 120.0, 110.0], [160.0, 192.0, 180.0, 201.0], [95.0, 192.0, 120.0, 201.0]];
        // Row 1 is above its top by far (HEADER_ABOVE), row 2 is level with its top but beside it by more than its width: both stay
        // after it. The last is just beside it.
        assert_eq!(after_headers(&boxes, vec![0, 1], 10.0), vec![0, 1], "a row far above is not a header of the label");
        assert_eq!(after_headers(&boxes, vec![0, 2], 10.0), vec![0, 2], "a row further aside than its width is not either");
        assert_eq!(after_headers(&boxes, vec![0, 3], 10.0), vec![3, 0], "a row just beside it, level with its top, is read first");
    }

    #[test]
    fn a_turned_label_is_not_moved_after_the_rows_of_the_next_block() {
        // Two columns, the left with a turned label by the gutter, and a row of the right column just beside it, level with its top.
        let mut boxes: Vec<[f32; 4]> = (0..5).map(|n| [0.0, n as f32 * 12.0, 90.0, n as f32 * 12.0 + 10.0]).collect();
        boxes.push([80.0, 60.0, 90.0, 110.0]);
        boxes.extend((0..6).map(|n| [100.0, n as f32 * 12.0 + 40.0, 200.0, n as f32 * 12.0 + 50.0]));
        let order = block_order(&boxes, (0..boxes.len()).collect(), 10.0);
        let at = |r: usize| order.iter().position(|&o| o == r).unwrap();
        assert!((6..12).all(|r| at(5) < at(r)), "the label is read with its own column, before the right one: {order:?}");
    }

    #[test]
    fn a_blank_that_starts_a_line_is_ranked_with_its_own_line_not_the_glyph_before_it_in_the_text() {
        // The text gives the lower row first, then the upper row, which starts with a blank.
        let text = page(&[("bb", 0.0, 20.0), (" aa", 0.0, 0.0)]);
        let page = Page::new(&text);
        let order = in_row_order(&text, &page, (0..5).collect(), None);
        assert_eq!(picked_text(&text, &order), " aabb", "the blank is read with the row it starts");
    }

    #[test]
    fn the_blanks_of_a_paragraph_are_picked_in_place_with_the_figure_beside_it() {
        let mut pieces = wrapped_pieces(false, true);
        for piece in pieces.iter_mut().filter(|p| p.0.starts_with("P1")) {
            piece.0 = format!("P1 aa bb{}", ".".repeat(12));
        }
        for order in orders(pieces.len()) {
            let (text, names) = wrapped_text(&pieces, &order);
            let selection = Selection::new((0, piece_of(&names, "A1")), (0, piece_of(&names, "H0")));
            let picked: Vec<usize> = parts(&[Some(Arc::new(text.clone()))], &selection).iter().flat_map(|(_, p)| p.glyphs()).collect();
            let start = piece_of(&names, "P1 aa bb");
            // The blank after "P1" and the one after "aa", each between two picked glyphs of its line.
            for blank in [start + 2, start + 5] {
                assert_eq!(text.glyphs[blank].text, " ");
                assert!(picked.contains(&blank), "blank {blank} is picked: order {order:?}");
            }
            let page = Page::new(&text);
            let copied: String =
                parts(&[Some(Arc::new(text.clone()))], &selection).iter().map(|(_, p)| p.text(&text, &page)).collect::<Vec<_>>().join("\n");
            assert!(
                copied.split_whitespace().collect::<Vec<_>>().join(" ").contains("P1 aa bb"),
                "the blanks are copied between their words: {copied:?}, order {order:?}"
            );
        }
    }

    /// The glyphs a selection of the word at glyph `from` to the word at glyph `to` takes, as `finish_selection` makes it.
    fn word_selection(text: &PageText, from: usize, to: usize) -> (Vec<usize>, Vec<(usize, usize)>) {
        let words = (text.word_at(from).unwrap(), text.word_at(to).unwrap());
        let (first, last) = if words.1.0 < words.0.0 { (words.1, words.0) } else { words };
        let mut selection = Selection::new((0, first.0), (0, last.1));
        let page = Page::new(text);
        let (a, b) = word_ends_with(&page, page.flip_of(words.0.0), words.0, words.1);
        selection.outer = Some(((0, a), (0, b)));
        selection.origin = (0, words.0.0);
        let glyphs = parts(&[Some(Arc::new(text.clone()))], &selection).iter().flat_map(|(_, p)| p.glyphs()).collect();
        (glyphs, vec![words.0, words.1])
    }

    #[test]
    fn two_words_picked_by_hints_are_whole_whichever_is_read_first_and_whichever_block_they_are_in() {
        let text = paragraph_and_caption();
        let pairs = [
            ("paragraph line 2", "caption line 2"),
            ("paragraph line 1 of", "caption line 4 of"),
            ("paragraph line 4", "caption line 1"),
            ("paragraph line 1", "paragraph line 4 of"),
            ("caption line 1", "caption line 4 of"),
            ("caption line 5", "paragraph line 2"),
        ];
        for (from, to) in pairs {
            // The first and last word of each phrase: its first glyph, and its last letter.
            let (a, b) = (glyph(&text, from), glyph(&text, to) + to.chars().count() - 1);
            for (x, y) in [(a, b), (b, a)] {
                let (glyphs, words) = word_selection(&text, x, y);
                for (first, last) in words {
                    assert!((first..=last).all(|g| glyphs.contains(&g)), "{from} to {to}, from {x} to {y}: the word {first}..{last} is whole");
                }
            }
        }
    }

    /// A run of a line: `(left, right, top, bottom, text)`.
    type Run = (i16, i16, i16, i16, &'static str);

    /// A real page (page index 4 of arXiv 2201.11903): each line the text layer gives, as its runs. From the line "that coincidentally"
    /// on, the text gives each line of the Figure 4 caption in the same line as the paragraph's line beside it. A run's letters are
    /// spread evenly over it, a space half as wide as a letter; the text of a run that is taller than wide is turned and reads upwards.
    const CHAIN_PAGE: &[&[Run]] = &[
        &[(108, 296, 74, 84, "Second, chain-of-thought prompting has larger")],
        &[(108, 298, 85, 95, "performance gains for more-complicated prob-")],
        &[(108, 296, 96, 106, "lems. For instance, for GSM8K (the dataset")],
        &[(108, 298, 107, 117, "with the lowest baseline performance), perfor-")],
        &[(108, 296, 118, 128, "mance more than doubled for the largest GPT")],
        &[(108, 298, 129, 139, "and PaLM models. On the other hand, for Sin-")],
        &[(108, 296, 139, 149, "gleOp, the easiest subset of MAWPS which only")],
        &[(108, 298, 150, 160, "requires a single step to solve, performance im-")],
        &[(108, 296, 161, 171, "provements were either negative or very small")],
        &[(108, 203, 172, 182, "(see Appendix Table 3).")],
        &[(108, 296, 189, 199, "Third, chain-of-thought prompting via GPT-3")],
        &[(107, 296, 199, 209, "175B and PaLM 540B compares favorably to")],
        &[(108, 296, 210, 220, "prior state of the art, which typically finetunes a")],
        &[(108, 298, 221, 231, "task-specific model on a labeled training dataset.")],
        &[(108, 298, 232, 242, "Figure 4 shows how PaLM 540B uses chain-of-")],
        &[(108, 296, 243, 253, "thought prompting to achieve new state of the art")],
        &[(108, 296, 254, 264, "on GSM8K, SVAMP, and MAWPS (though note")],
        &[(108, 296, 265, 275, "that standard prompting already passed the prior")],
        &[(108, 297, 276, 286, "best for SVAMP). On the other two datasets,")],
        &[(108, 296, 287, 297, "AQuA and ASDiv, PaLM with chain-of-thought")],
        &[(108, 296, 298, 308, "prompting reaches within 2% of the state of the")],
        &[(108, 201, 309, 319, "art (Appendix Table 2).")],
        &[(108, 296, 325, 335, "To better understand why chain-of-thought")],
        &[(108, 298, 336, 346, "prompting works, we manually examined model-")],
        &[(108, 296, 347, 357, "generated chains of thought by LaMDA 137B")],
        &[(108, 296, 358, 368, "for GSM8K. Of 50 random examples where the")],
        &[(108, 296, 369, 379, "model returned the correct final answer, all of")],
        &[(108, 298, 379, 389, "the generated chains of thought were also log-")],
        &[(108, 296, 390, 400, "ically and mathematically correct except two")],
        &[
            (108, 296, 401, 411, "that coincidentally arrived at the correct answer"),
            (306, 344, 399, 409, "Figure 4:"),
            (354, 504, 399, 409, "Chain-of-thought prompting enables"),
        ],
        &[
            (108, 296, 412, 422, "(see Appendix D.1, and Table 8 for examples"),
            (306, 504, 410, 420, "large language models to solve challenging math"),
        ],
        &[
            (108, 298, 423, 433, "of correct model-generated chains of thought)."),
            (306, 504, 421, 431, "problems. Notably, chain-of-thought reasoning"),
        ],
        &[
            (108, 298, 434, 444, "We also randomly examined 50 random sam-"),
            (306, 506, 432, 442, "is an emergent ability of increasing model scale."),
        ],
        &[
            (108, 298, 445, 455, "ples for which the model gave the wrong answer."),
            (306, 505, 443, 453, "Prior best numbers are from Cobbe et al. (2021)"),
        ],
        &[
            (108, 296, 456, 466, "The summary of this analysis is that 46% of the"),
            (306, 504, 454, 464, "for GSM8K, Jie et al. (2022) for SVAMP, and Lan"),
        ],
        &[(108, 296, 467, 477, "chains of thought were almost correct, barring"), (306, 409, 465, 475, "et al. (2021) for MAWPS.")],
        &[(108, 298, 478, 488, "minor mistakes (calculator error, symbol map-")],
        &[(108, 504, 489, 499, "ping error, or one reasoning step missing), and that the other 54% of the chains of thought had major")],
        &[(108, 504, 499, 509, "errors in semantic understanding or coherence (see Appendix D.2). To provide a small insight into")],
        &[(108, 504, 510, 520, "why scaling improves chain-of-thought reasoning ability, we performed a similar analysis of errors")],
        &[(108, 504, 521, 531, "made by PaLM 62B and whether those errors were fixed by scaling to PaLM 540B. The summary")],
        &[(108, 504, 532, 542, "is that scaling PaLM to 540B fixes a large portion of one-step missing and semantic understanding")],
        &[(108, 286, 543, 553, "errors in the 62B model (see Appendix A.1).")],
        &[(108, 120, 573, 583, "3.3"), (130, 195, 573, 583, "Ablation Study")],
        &[(392, 464, 79, 88, "Standard prompting")],
        &[(392, 494, 90, 99, "Chain-of-thought prompting")],
        &[(392, 468, 102, 111, "Prior supervised best")],
        &[(354, 384, 122, 131, "LaMDA"), (414, 431, 122, 131, "GPT"), (465, 488, 122, 131, "PaLM")],
        &[(333, 342, 133, 142, "60")],
        &[(323, 332, 142, 192, "solverate(%)")],
        &[(313, 322, 152, 182, "GSM8K")],
        &[(333, 342, 153, 162, "40")],
        &[(333, 342, 173, 181, "20")],
        &[(338, 342, 192, 201, "0")],
        &[(333, 342, 211, 220, "80")],
        &[(313, 322, 231, 261, "SVAMP")],
        &[(323, 332, 221, 271, "solverate(%)")],
        &[(333, 342, 226, 235, "60")],
        &[(333, 342, 242, 250, "40")],
        &[(333, 342, 257, 266, "20")],
        &[(338, 342, 272, 281, "0")],
        &[(327, 341, 290, 299, "100")],
        &[(321, 330, 300, 350, "solverate(%)")],
        &[(332, 341, 305, 314, "75")],
        &[(311, 320, 309, 341, "MAWPS")],
        &[(332, 341, 321, 330, "50")],
        &[(332, 341, 337, 346, "25")],
        &[(336, 341, 352, 361, "0")],
        &[
            (346, 358, 362, 371, "0.4"),
            (366, 390, 362, 371, "8 137"),
            (399, 444, 362, 371, "0.4 7 175"),
            (454, 458, 362, 371, "8"),
            (469, 498, 362, 371, "62 540"),
        ],
        &[(356, 492, 377, 386, "Model scale (# parameters in billions)")],
        &[(108, 504, 595, 605, "The observed benefits of using chain-of-thought prompting raises the natural question of whether the")],
        &[(108, 504, 606, 616, "same performance improvements can be conferred via other types of prompting. Figure 5 shows an")],
        &[(108, 396, 617, 627, "ablation study with three variations of chain of thought described below.")],
        &[(108, 504, 634, 643, "Equation only. One reason for why chain-of-thought prompting might help is that it produces the")],
        &[(108, 504, 644, 654, "mathematical equation to be evaluated, and so we test a variation where the model is prompted")],
        &[(108, 504, 655, 665, "to output only a mathematical equation before giving the answer. Figure 5 shows that equation")],
        &[(108, 504, 666, 676, "only prompting does not help much for GSM8K, which implies that the semantics of the questions")],
        &[(108, 504, 677, 687, "in GSM8K are too challenging to directly translate into an equation without the natural language")],
        &[(108, 504, 688, 698, "reasoning steps in chain of thought. For datasets of one-step or two-step problems, however, we find")],
        &[(108, 504, 699, 709, "that equation only prompting does improve performance, since the equation can be easily derived")],
        &[(108, 276, 710, 720, "from the question (see Appendix Table 6).")],
        &[(304, 308, 742, 752, "5")],
    ];

    fn chain_page() -> PageText {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, line) in CHAIN_PAGE.iter().enumerate() {
            for (run, &(left, right, top, bottom, s)) in line.iter().enumerate() {
                // A run taller than it is wide is turned: it reads upwards from its bottom. A space is half a letter.
                let up = bottom - top > right - left;
                let weights: Vec<f32> = s.chars().map(|ch| if ch == ' ' { 0.5 } else { 1.0 }).collect();
                let unit = (if up { bottom - top } else { right - left }) as f32 / weights.iter().sum::<f32>();
                for (c, ch) in s.chars().enumerate().filter(|(_, ch)| *ch != ' ') {
                    let (at, cell) = (weights[..c].iter().sum::<f32>() * unit, unit);
                    let rect = if up {
                        [left as f32, bottom as f32 - at - cell, right as f32, bottom as f32 - at]
                    } else {
                        [left as f32 + at, top as f32, left as f32 + at + cell, bottom as f32]
                    };
                    let quad = [[rect[0], rect[1]], [rect[2], rect[1]], [rect[2], rect[3]], [rect[0], rect[3]]];
                    glyphs.push(TextGlyph::new(ch.to_string(), rect, quad, if up { [0.0, -1.0] } else { [1.0, 0.0] }));
                    line_of.push(n as u32);
                    space_before.push(if c == 0 { run > 0 } else { s.chars().nth(c - 1) == Some(' ') });
                }
            }
        }
        PageText { glyphs, line_of, space_before }
    }

    /// The text copied for the words at `from` and `to` picked in turn by hints, as `finish_selection` makes the selection.
    fn chain_copy(text: &PageText, from: &str, to: &str, origin: &str) -> String {
        let words = (text.word_at(glyph(text, from)).unwrap(), text.word_at(glyph(text, to)).unwrap());
        let page = Page::new(text);
        let (first, last) = if words.1.0 < words.0.0 { (words.1, words.0) } else { words };
        let origin = text.word_at(glyph(text, origin)).unwrap().0;
        let (a, b) = word_ends_with(&page, page.flip_of(origin), words.0, words.1);
        let mut selection = Selection::new((0, first.0), (0, last.1));
        selection.outer = Some(((0, a), (0, b)));
        selection.origin = (0, origin);
        let texts = [Some(Arc::new(text.clone()))];
        parts(&texts, &selection).iter().map(|(_, p)| p.text(text, &page)).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn two_words_picked_by_hints_from_the_paragraph_and_the_caption_beside_it_are_whole_on_the_real_page() {
        let text = chain_page();
        let (paragraph, caption) = ("Wealso", "Notably,");
        for origin in [paragraph, caption] {
            for (from, to) in [(paragraph, caption), (caption, paragraph)] {
                let copied = chain_copy(&text, from, to, origin);
                // The paragraph is read first, unless the selection began in the figure.
                let (first, last) = if origin == paragraph { ("We also", "Notably,") } else { ("Notably,", "We") };
                assert!(copied.starts_with(first) && copied.ends_with(last), "from {from} to {to}, began at {origin}: {copied:?}");
            }
        }
    }

    /// `chain_page` with a blank glyph between "We" and "also", as the text layer has one for some spaces; and the glyphs of the first
    /// letter of "Standard prompting" (in the figure's plot), of the "W" of "We", and of the "o" of "also".
    fn chain_page_with_a_blank() -> (PageText, [usize; 3]) {
        let text = chain_page();
        let (plot, w) = (glyph(&text, "Standardprompting"), glyph(&text, "Wealso"));
        let (text, _) = with_a_blank_at(text, w + 2);
        (text, [plot + 1, w, w + 6])
    }

    /// `text` with a blank glyph inserted at `at`, between the glyphs at `at - 1` and `at`.
    fn with_a_blank_at(mut text: PageText, at: usize) -> (PageText, usize) {
        let (left, right) = (text.glyphs[at - 1].rect[2], text.glyphs[at].rect[0]);
        let (top, bottom) = (text.glyphs[at].rect[1], text.glyphs[at].rect[3]);
        let rect = [left, top, right, bottom];
        let blank = TextGlyph::new(" ", rect, [[left, top], [right, top], [right, bottom], [left, bottom]], [1.0, 0.0]);
        text.line_of.insert(at, text.line_of[at]);
        text.glyphs.insert(at, blank);
        text.space_before.insert(at, false);
        (text, at)
    }

    fn blank_lines(text: &PageText, from: usize, to: usize, origin: usize) -> Vec<String> {
        let page = Page::new(text);
        let mut selection = Selection::new((0, from), (0, to));
        selection.origin = (0, origin);
        let copied: Vec<String> = parts(&[Some(Arc::new(text.clone()))], &selection).iter().map(|(_, p)| p.text(text, &page)).collect();
        copied.join("\n").split('\n').filter(|l| l.trim().is_empty()).map(str::to_owned).collect()
    }

    #[test]
    fn a_blank_in_the_caption_is_copied_in_its_line_when_the_plot_labels_are_turned_too() {
        // The text layer joins "We also" and "Notably," in one line; the blank belongs to the caption's row, not the paragraph's.
        for word in ["Notably,", "isanemergent"] {
            let base = chain_page();
            let (plot, w, notably) = (glyph(&base, "Standardprompting"), glyph(&base, "Wealso"), glyph(&base, word));
            let (text, _) = with_a_blank_at(base, notably + 3);
            for (from, to, origin) in [(w, plot, w), (w, plot, plot), (plot, notably + 8, plot), (plot, notably + 8, notably + 8)] {
                assert_eq!(blank_lines(&text, from, to, origin), Vec::<String>::new(), "{word}: from {from} to {to}, began at {origin}");
            }
        }
    }

    #[test]
    fn a_blank_in_the_caption_is_ranked_with_the_caption_not_the_paragraph_joined_to_it_in_the_text_layer() {
        let base = chain_page();
        let (w, notably) = (glyph(&base, "Wealso"), glyph(&base, "isanemergent"));
        let (text, blank) = with_a_blank_at(base, notably + 3);
        let page = Page::new(&text);
        let order = in_row_order(&text, &page, (w..blank + 3).collect(), None);
        let at = |g: usize| order.iter().position(|&o| o == g).unwrap();
        assert_eq!(at(blank), at(blank - 1) + 1, "the blank follows the glyph before it: {order:?}");
    }

    #[test]
    fn a_blank_in_the_paragraph_is_copied_in_its_line_when_the_plot_labels_are_turned_too() {
        let (text, [plot, w, o]) = chain_page_with_a_blank();
        for (from, to, origin) in [(w, plot, w), (w, plot, plot), (plot, o, plot), (plot, o, o)] {
            assert_eq!(blank_lines(&text, from, to, origin), Vec::<String>::new(), "from {from} to {to}, began at {origin}");
        }
    }

    #[test]
    fn a_blank_in_a_line_beside_a_figure_is_copied_in_its_line() {
        let (text, [_, w, o]) = chain_page_with_a_blank();
        assert_eq!(blank_lines(&text, w, o, w), Vec::<String>::new());
    }

    fn overlaps(a: &[f32; 4], b: &[f32; 4]) -> bool {
        a[0] < b[2] - 0.01 && b[0] < a[2] - 0.01 && a[1] < b[3] - 0.01 && b[1] < a[3] - 0.01
    }

    #[test]
    fn the_highlight_between_the_figure_caption_and_the_paragraph_beside_it_keeps_to_each_block_and_paints_nothing_twice() {
        let text = chain_page();
        let page = Page::new(&text);
        let texts = [Some(Arc::new(text.clone()))];
        // Where the paragraph (x up to 298) and the caption (from x 306) stand level, down to the last line of the caption.
        let beside = |r: &[f32; 4]| r[1] < 476.0 && r[3] > 399.0;
        let caption = ["Figure4:", "largelanguage", "problems.Notably,", "isanemergent", "Priorbest", "forGSM8K,Jie", "etal.(2021)"];
        let paragraph = [
            "thatcoincidentally",
            "(seeAppendixD.1",
            "ofcorrectmodel",
            "Wealso",
            "plesforwhich",
            "Thesummary",
            "chainsofthoughtwere",
            "minormistakes",
        ];
        for (c, p) in caption.iter().flat_map(|c| paragraph.iter().map(move |p| (c, p))) {
            let (c, p) = (glyph(&text, c), glyph(&text, p));
            for (from, to) in [(c, p), (p, c)] {
                let mut selection = Selection::new((0, from), (0, to));
                selection.origin = (0, from);
                for (_, part) in parts(&texts, &selection) {
                    let rects = part.rects(&text, &page);
                    for (i, r) in rects.iter().enumerate() {
                        assert!(!beside(r) || r[2] <= 300.0 || r[0] >= 300.0, "from {from} to {to}: the rectangle {r:?} is across the gutter");
                        assert!(rects[i + 1..].iter().all(|q| !overlaps(r, q)), "from {from} to {to}: the rectangle {r:?} is painted over another");
                    }
                }
            }
        }
    }
    /// Down then up, by the same count, comes back to the glyph it left, also where the line up from where down lands is another
    /// (the plot of Figure 4 and Table 5); and a motion that is not up or down forgets the way back.
    #[test]
    fn up_after_down_retraces_the_steps_down_to_the_glyph_they_left() {
        use crate::visual::{Motion, Trail, step_n, step_retracing};
        let mut elsewhere = 0;
        for text in [figure_4(), table_5()] {
            let texts = vec![Some(std::sync::Arc::new(text))];
            let text = texts[0].as_deref().unwrap();
            let firsts =
                (0..text.glyphs.len()).filter(|&g| (g == 0 || text.line_of[g] != text.line_of[g - 1]) && !text.glyphs[g].text.trim().is_empty());
            for g in firsts {
                for (there, back) in [(Motion::Down, Motion::Up), (Motion::Up, Motion::Down)] {
                    for count in 1..=3 {
                        let (mut cache, mut trail) = (Pages::default(), Trail::new());
                        let gone = step_retracing(&texts, ((0, g), None), there, count, None, &mut cache, &mut trail);
                        if trail.len() != count as usize {
                            continue; // the edge of the page came first
                        }
                        let plain = step_n(&texts, gone.0, back, gone.1, count, None, &mut cache).0;
                        elsewhere += usize::from(plain != (0, g));
                        let came = step_retracing(&texts, gone, back, count, None, &mut cache, &mut trail);
                        assert_eq!(came.0, (0, g), "{count} {there:?} then {count} {back:?} from glyph {g}");
                        assert!(trail.is_empty());
                    }
                }
            }
            let (mut cache, mut trail) = (Pages::default(), Trail::new());
            let down = step_retracing(&texts, ((0, 0), None), Motion::Down, 1, None, &mut cache, &mut trail);
            let right = step_retracing(&texts, down, Motion::Right, 1, None, &mut cache, &mut trail);
            assert!(trail.is_empty(), "a step right forgets the way back");
            let up = step_retracing(&texts, right, Motion::Up, 1, None, &mut cache, &mut trail);
            assert_eq!(up.0, step_n(&texts, right.0, Motion::Up, right.1, 1, None, &mut Pages::default()).0);
        }
        assert!(elsewhere > 0, "up without the way back returns elsewhere somewhere, or the fixtures test nothing");
    }

    /// Two columns of exercises as a textbook sets them, each switching between a short paragraph and a table: a table's cells have
    /// gaps in them as wide as the gutter, so near a table no row shows which gap is the gutter. The two tables at the bottom stand at
    /// one height.
    fn columns_of_paragraphs_and_tables() -> PageText {
        let mut pieces: Vec<(&str, [f32; 4])> = Vec::new();
        let long = "Thetextofaparagraphinacolumnofexercisesthatrunsonwrappedinlinesfullwidth";
        let paragraph = |pieces: &mut Vec<(&'static str, [f32; 4])>, x: f32, y: f32, lines: usize| {
            for n in 0..lines {
                let right = if n == lines - 1 { x + 150.0 } else { x + 260.0 };
                pieces.push((long, [x, y + n as f32 * 11.0, right, y + 9.0 + n as f32 * 11.0]));
            }
        };
        let table = |pieces: &mut Vec<(&'static str, [f32; 4])>, x: f32, y: f32, rows: usize| {
            for n in 0..rows {
                let y = y + n as f32 * 11.0;
                pieces.push(("Femurlength", [x + 4.0, y, x + 70.0, y + 9.0]));
                pieces.push(("Height", [x + 190.0, y, x + 230.0, y + 9.0]));
            }
        };
        paragraph(&mut pieces, 36.0, 60.0, 4);
        paragraph(&mut pieces, 330.0, 60.0, 4);
        table(&mut pieces, 36.0, 115.0, 3);
        paragraph(&mut pieces, 330.0, 115.0, 3);
        paragraph(&mut pieces, 36.0, 170.0, 4);
        table(&mut pieces, 330.0, 170.0, 3);
        table(&mut pieces, 36.0, 225.0, 3);
        table(&mut pieces, 330.0, 225.0, 3);
        rects(&pieces)
    }

    /// A single column that is one tall table: a narrow column of labels and, beside it, a wide column of wrapped running text, with
    /// a gap between them as wide as a gutter and no line across it.
    #[test]
    fn the_gap_beside_the_labels_of_a_tall_table_is_no_gutter_of_the_page() {
        let long = "Thetextofanexampleinthetablethatrunsonwrappedinlinesofrunningtextfullwidth";
        let labels = ["SVAMP", "ASDiv", "AQuA", "MAWPS", "GSM8K", "CSQA", "StrategyQA", "Date"];
        let mut pieces: Vec<(&str, [f32; 4])> = Vec::new();
        for (n, label) in labels.iter().enumerate() {
            let y = 100.0 + n as f32 * 60.0;
            pieces.push((label, [111.0, y, 144.0, y + 10.0]));
            for k in 0..3 {
                let right = if k == 2 { 400.0 } else { 513.0 };
                pieces.push((long, [232.0, y + k as f32 * 11.0, right, y + 9.0 + k as f32 * 11.0]));
            }
        }
        let text = rects(&pieces);
        let page = Page::new(&text);
        assert!(page.gutters.is_empty(), "the gap between the labels and their text is no gutter between columns");
        let rows: Vec<usize> = labels.iter().map(|l| row_of(&text, &page, l)).collect();
        assert!(rows.windows(2).all(|w| w[0] < w[1]), "the labels are read down the table, not one side of a gutter after the other");
    }

    #[test]
    fn columns_that_switch_between_paragraphs_and_tables_are_read_one_after_the_other() {
        let text = columns_of_paragraphs_and_tables();
        let page = Page::new(&text);
        let centre = |g: usize| centre_x(&text.glyphs[g]);
        let gutter = 315.0;
        for row in &page.sequence {
            assert!(
                row.iter().all(|&g| centre(g) < gutter) || row.iter().all(|&g| centre(g) > gutter),
                "a row holds glyphs of one column only: {}",
                picked_text(&text, row)
            );
        }
        let at = |left: bool| {
            (0..text.glyphs.len())
                .filter(|&g| (centre(g) < gutter) == left)
                .filter_map(|g| page.sequence_at(g))
                .fold((usize::MAX, 0), |(lo, hi), r| (lo.min(r), hi.max(r)))
        };
        assert!(at(true).1 < at(false).0, "the left column is read to its end before the right one");
    }
}
