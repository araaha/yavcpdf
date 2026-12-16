//! A page's text in lanes and lines by position: the glyphs that share a row of the page, cut where a column's gutter runs between
//! them, in the order a reader takes them. The gutters are found from the page's white space, and the order from where the lines lie.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use crate::text::{PageText, TextGlyph};

/// Two glyphs share a row when they overlap across the writing direction by this fraction of the shorter one: a script joins the
/// line of its base, the lines of a paragraph, apart by their leading, do not.
pub const ROW_OVERLAP: f32 = 0.3;
/// A glyph this many times taller than the usual one (a drop cap, a bracket) joins a row without shaping it.
const TALL: f32 = 1.8;
/// White this many line heights wide between two glyphs of a row cuts it into pieces, and a gutter is never narrower.
const GUTTER_EMS: f32 = 1.0;
/// A gutter runs down at least this many line heights of text...
const COLUMN_LINES: f32 = 3.0;
/// ...the text on each side of it is this many line heights wide on average, as a table's cells are not...
const COLUMN_EMS: f32 = 8.0;
/// ...the text on its two sides lies beside each other over at least this many line heights, as a display between two paragraphs
/// does not...
const BESIDE_LINES: f32 = 2.0;
/// ...and on each side comes in runs of this many lines on average, as the terms of a description list do not.
const RUN_LINES: f32 = 2.0;
/// Lines more than this many line heights apart are not one run: the white that sets a running head, a footer or a figure apart.
const GAP_LINES: f32 = 2.0;
/// Lines with more than this many line heights of white more between them than the least white between two lines of that side of a
/// gutter are in different blocks of it: the cells of a table's rows, the groups of lines of a listing, the paragraphs of a text (the
/// leading of lines is less, however loose)...
const BLOCK_GAP: f32 = 0.5;
/// ...a block on one side and a block on the other begin and end this many line heights from each other when they are one row of cells...
const ALIGNED: f32 = 0.5;
/// ...at least this many such pairs of blocks, which are more than half of the blocks of each side and of which every one has at most
/// this many lines on both sides, are the cells of a table or the comments of a listing, not columns of text, whose paragraphs are
/// longer or do not agree so.
const CELL_PAIRS: usize = 3;
const MAX_CELL_LINES: usize = 3;
/// Ink narrower than this many line heights beside a gutter is a label, an icon or a fragment of a formula, not a line of text: it
/// does not count as one of the lines that make a side a column.
const LABEL_EMS: f32 = 2.0;
/// A side that is as wide as a column only in the ink it holds, not on average, is one unless it is ragged and paired: fewer than
/// half of its pieces are this fraction of the widest or more (most lines of a text are nearly as long as the longest, the cells
/// of a table and the code of a listing are not), and fewer than half stand this many line heights from the gutter (the lines of a
/// margin or a figure's labels begin at it)...
const FULL: f32 = 0.75;
const FLUSH_EMS: f32 = 2.0;
/// ...and at least this fraction of its pieces have one of the other side at their height, as the code of a listing has its
/// comments and a table's first column its second.
const PAIRED: f32 = 0.9;
/// A glyph is written along the page's rows when its direction has at least this much of its length along them.
const HORIZONTAL: f32 = 0.9;
/// A blank glyph looks at this many rows, nearest first, for the one it sits in.
const BLANK_REACH: usize = 8;

/// The glyphs of a page that share a row and a gutter's side, sorted along the writing direction (reversed for right to left).
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub glyphs: Vec<usize>,
    /// The box of its ink (blank glyphs left out, unless it has nothing else): [x0, y0, x1, y1].
    pub rect: [f32; 4],
    /// The direction most of its glyphs are written in, as a unit vector.
    pub direction: [f32; 2],
}

/// The lines between two gutters of a band, top to bottom, or turned text that stands by itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    /// The box of its lines: [x0, y0, x1, y1].
    pub rect: [f32; 4],
    pub lines: Vec<usize>,
}

/// The lines and lanes of a page and the order they put its glyphs in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub lines: Vec<Line>,
    /// In layout order.
    pub lanes: Vec<Lane>,
    /// Every glyph, in layout order.
    pub order: Vec<usize>,
    /// The index in `order` of each glyph.
    slot: Vec<u32>,
    line: Vec<u32>,
    /// The lane of each line.
    lane: Vec<u32>,
}

/// The glyphs of the lines of one lane, as they are before the layout numbers them.
struct Raw {
    lines: Vec<Vec<usize>>,
}

/// A row of the page: the glyphs that share it, and the span they cover across the writing direction. `lo` and `hi` are the mean of
/// the spans of its glyphs, which an outlier hardly moves; `reach` is the farthest any of them goes.
struct Row {
    lo: f32,
    hi: f32,
    reach: f32,
    n: f32,
    glyphs: Vec<usize>,
}

impl Row {
    fn new(i: usize, lo: f32, hi: f32) -> Row {
        Row { lo, hi, reach: hi, n: 1.0, glyphs: vec![i] }
    }

    fn span(&self) -> (f32, f32) {
        (self.lo, self.hi)
    }

    fn add(&mut self, i: usize, lo: f32, hi: f32) {
        self.n += 1.0;
        self.lo += (lo - self.lo) / self.n;
        self.hi += (hi - self.hi) / self.n;
        self.reach = self.reach.max(hi);
        self.glyphs.push(i);
    }
}

/// A stretch of a row with ink all along it, and no gap as wide as a gutter: [x0, y0, x1, y1].
type Piece = [f32; 4];

/// White from `lo` to `hi` on every row from `first` to `last`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gutter {
    lo: f32,
    hi: f32,
    first: usize,
    last: usize,
}

impl Gutter {
    fn middle(&self) -> f32 {
        (self.lo + self.hi) / 2.0
    }
}

/// The glyphs of a row between two of its gutters (`seg` counts the gutters to their left), and the box of their ink.
struct Part {
    row: usize,
    seg: usize,
    glyphs: Vec<usize>,
    rect: [f32; 4],
}

impl Layout {
    /// The layout of `text`.
    pub fn of(text: &PageText) -> Layout {
        let (across, turned): (Vec<usize>, Vec<usize>) = (0..text.glyphs.len()).partition(|&i| text.glyphs[i].direction()[0].abs() >= HORIZONTAL);
        let rows = rows_of(text, &across, [1.0, 0.0]);
        let em = em(text, &across);
        let pieces: Vec<Vec<Piece>> = rows.iter().map(|r| pieces(text, r, em)).collect();
        let gutters = if em > 0.0 { columns(&pieces, find(&pieces, em), em) } else { Vec::new() };
        let mut at: Vec<Vec<usize>> = vec![Vec::new(); rows.len()];
        for (k, g) in gutters.iter().enumerate() {
            (g.first..=g.last).for_each(|r| at[r].push(k));
        }
        let mut parts = parts(text, &rows, &at, &gutters);
        let order = order(&parts, &at, &rtl_gutters(text, &parts, &at, gutters.len()));
        let mut bands = bands(&mut parts, &at, &order);
        let spans: Vec<(f32, f32)> = bands.iter().map(|b| y_range(text, b.iter().flat_map(|l| l.lines.iter().flatten().copied()))).collect();
        let (mut head, mut tail) = (Vec::new(), Vec::new());
        let first = spans.iter().map(|s| s.0).fold(f32::MAX, f32::min);
        for lane in turned_lanes(text, &turned) {
            let (top, bottom) = y_range(text, lane.lines.iter().flatten().copied());
            match place(&spans, top, bottom) {
                Some(b) => bands[b].push(lane),
                None if bands.is_empty() => tail.push(lane),
                None if bottom <= first => head.push(lane),
                None => bands[0].push(lane),
            }
        }
        bands.insert(0, head);
        bands.push(tail);
        Layout::finish(text, bands.into_iter().flatten().collect())
    }
    /// The layout of `raws`, lane after lane.
    fn finish(text: &PageText, raws: Vec<Raw>) -> Layout {
        let n = text.glyphs.len();
        let mut layout = Layout { line: vec![u32::MAX; n], slot: vec![u32::MAX; n], ..Layout::default() };
        for raw in raws {
            let mut lane = Lane { rect: [0.0; 4], lines: Vec::new() };
            for mut glyphs in raw.lines {
                let d = heading(text, &glyphs);
                let along = |i: usize| {
                    let r = text.glyphs[i].rect;
                    (r[0] + r[2]) * d[0] + (r[1] + r[3]) * d[1]
                };
                glyphs.sort_by(|&a, &b| along(a).total_cmp(&along(b)));
                if d[0] >= HORIZONTAL && is_rtl(text, &glyphs) {
                    glyphs.reverse();
                    keep_left_to_right_runs(text, &mut glyphs);
                }
                for &i in &glyphs {
                    layout.line[i] = layout.lines.len() as u32;
                    layout.slot[i] = layout.order.len() as u32;
                    layout.order.push(i);
                }
                lane.lines.push(layout.lines.len());
                layout.lines.push(Line { rect: ink(text, &glyphs), direction: d, glyphs });
            }
            lane.rect = lane.lines.iter().map(|&k| layout.lines[k].rect).reduce(union).unwrap_or_default();
            layout.lane.extend(lane.lines.iter().map(|_| layout.lanes.len() as u32));
            layout.lanes.push(lane);
        }
        layout
    }

    /// The index in `lines` of the line glyph `i` is on.
    pub fn line_of(&self, i: usize) -> Option<usize> {
        self.line.get(i).filter(|&&k| k != u32::MAX).map(|&k| k as usize)
    }

    /// The index in `order` of glyph `i`.
    pub fn slot_of(&self, i: usize) -> Option<usize> {
        self.slot.get(i).filter(|&&k| k != u32::MAX).map(|&k| k as usize)
    }

    /// The index in `lanes` of the lane line `line` is in.
    pub fn lane_of_line(&self, line: usize) -> Option<usize> {
        self.lane.get(line).map(|&k| k as usize)
    }

    /// The first and last index in `order` of the line holding the glyph in slot `slot`: its glyphs follow one another there.
    pub fn line_slots(&self, slot: usize) -> Option<(usize, usize)> {
        let line = &self.lines[self.line_of(*self.order.get(slot)?)?];
        Some((self.slot_of(*line.glyphs.first()?)?, self.slot_of(*line.glyphs.last()?)?))
    }
}

/// The layouts of the pages the caret and the selection are on, kept while the text of a page is what they were made from.
#[derive(Default)]
pub struct Layouts {
    slots: Vec<(usize, Weak<PageText>, Rc<Layout>)>,
    /// The pages asked to be kept at once, if more than `KEPT_PAGES`.
    wanted: usize,
}

/// The pages kept at once, unless more are asked for.
const KEPT_PAGES: usize = 8;

impl Layouts {
    /// Keeps at least `pages` layouts at once, so that a frame that goes over more pages than that does not lay out each of them
    /// again every time. It does not shrink again.
    pub fn keep_at_least(&mut self, pages: usize) {
        self.wanted = self.wanted.max(pages);
    }

    /// The layout of page `number`, whose text is `text`.
    pub fn get(&mut self, number: usize, text: &Arc<PageText>) -> Rc<Layout> {
        let weak = Arc::downgrade(text);
        if let Some((_, _, found)) = self.slots.iter().find(|(n, w, _)| *n == number && Weak::ptr_eq(w, &weak)) {
            return found.clone();
        }
        let found = Rc::new(Layout::of(text));
        self.slots.retain(|(n, _, _)| *n != number);
        if self.slots.len() >= self.wanted.max(KEPT_PAGES) {
            self.slots.remove(0);
        }
        self.slots.push((number, weak, found.clone()));
        found
    }
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The box of the ink of `glyphs`: all of it, or all of the blanks if there is nothing else.
fn ink(text: &PageText, glyphs: &[usize]) -> [f32; 4] {
    let rects = |inked: bool| glyphs.iter().map(|&i| &text.glyphs[i]).filter(move |g| blank(g) != inked).map(|g| g.rect);
    rects(true).reduce(union).or_else(|| rects(false).reduce(union)).unwrap_or_default()
}

/// The top and bottom of the glyphs `glyphs`.
fn y_range(text: &PageText, glyphs: impl Iterator<Item = usize>) -> (f32, f32) {
    glyphs.fold((f32::MAX, f32::MIN), |(top, bottom), i| (top.min(text.glyphs[i].rect[1]), bottom.max(text.glyphs[i].rect[3])))
}

/// The band a lane that spans `top` to `bottom` is read after: the last one it overlaps, or else the last that starts above its middle.
fn place(spans: &[(f32, f32)], top: f32, bottom: f32) -> Option<usize> {
    spans.iter().rposition(|s| s.0 < bottom && s.1 > top).or_else(|| spans.iter().rposition(|s| s.0 <= (top + bottom) / 2.0))
}

/// The direction most of `glyphs` are written in, as a unit vector.
fn heading(text: &PageText, glyphs: &[usize]) -> [f32; 2] {
    let sum = glyphs.iter().fold([0.0f32; 2], |s, &i| {
        let d = text.glyphs[i].direction();
        [s[0] + d[0], s[1] + d[1]]
    });
    let length = sum[0].hypot(sum[1]);
    if length < 1e-3 { [1.0, 0.0] } else { [sum[0] / length, sum[1] / length] }
}

fn blank(g: &TextGlyph) -> bool {
    g.text.trim().is_empty()
}

/// Whether `c` is a letter of a script written right to left.
fn is_rtl_char(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// Puts back in reading order the runs of digits and Latin letters (and what lies between two of them) of the glyphs of a line that
/// were reversed whole, so that "2024" in a line of Arabic does not read "4202".
fn keep_left_to_right_runs(text: &PageText, glyphs: &mut [usize]) {
    let text_of = |i: usize| text.glyphs[i].text.chars();
    let ltr = |i: usize| text_of(i).any(|c| c.is_alphanumeric() && !is_rtl_char(c));
    let rtl = |i: usize| text_of(i).any(is_rtl_char);
    let mut at = 0;
    while at < glyphs.len() {
        if !ltr(glyphs[at]) {
            at += 1;
            continue;
        }
        let mut end = at;
        for (k, &i) in glyphs.iter().enumerate().skip(at + 1) {
            if rtl(i) {
                break;
            }
            if ltr(i) {
                end = k;
            }
        }
        glyphs[at..=end].reverse();
        at = end + 1;
    }
}

/// Whether most of the ink of `glyphs` is written right to left: by its direction, or by the script of its letters.
fn is_rtl(text: &PageText, glyphs: &[usize]) -> bool {
    let inked: Vec<&TextGlyph> = glyphs.iter().map(|&i| &text.glyphs[i]).filter(|g| !blank(g)).collect();
    let right_to_left = inked.iter().filter(|g| g.direction()[0] < -HORIZONTAL || g.text.chars().any(is_rtl_char)).count();
    right_to_left * 2 > inked.len()
}

/// Whether two spans across the writing direction are one row: they overlap enough (a point inside the other overlaps it fully).
fn same_row(a: (f32, f32), b: (f32, f32)) -> bool {
    overlap(a, b) >= (a.1 - a.0).min(b.1 - b.0) * ROW_OVERLAP
}

fn overlap(a: (f32, f32), b: (f32, f32)) -> f32 {
    a.1.min(b.1) - a.0.max(b.0)
}

/// How well two spans fit: their overlap, and for a tie the nearer middles.
fn fit(a: (f32, f32), b: (f32, f32)) -> f32 {
    overlap(a, b) - ((a.0 + a.1) - (b.0 + b.1)).abs() * 1e-3
}

/// The span glyph `i` covers across the writing direction `u` (a unit vector that points right, or down).
fn span(g: &TextGlyph, u: [f32; 2]) -> (f32, f32) {
    if u == [1.0, 0.0] {
        return (g.rect[1], g.rect[3]);
    }
    let across = g.quad().map(|p| p[1] * u[0] - p[0] * u[1]);
    (across.into_iter().fold(f32::MAX, f32::min), across.into_iter().fold(f32::MIN, f32::max))
}

/// The usual span across the writing direction of `spans`: the median.
fn usual(spans: &[(usize, f32, f32)]) -> f32 {
    let mut heights: Vec<f32> = spans.iter().map(|s| s.2 - s.1).collect();
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 2).copied().unwrap_or(0.0)
}

/// The rows of `spans` (glyph, start and end across the writing direction), sorted by start: each glyph joins the active row whose
/// span it fits best, else starts a row.
fn sweep(spans: Vec<(usize, f32, f32)>) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    for (i, lo, hi) in spans {
        active.retain(|&r| rows[r].reach >= lo);
        let best = active
            .iter()
            .copied()
            .filter(|&r| same_row(rows[r].span(), (lo, hi)))
            .max_by(|&a, &b| fit(rows[a].span(), (lo, hi)).total_cmp(&fit(rows[b].span(), (lo, hi))));
        if let Some(r) = best {
            rows[r].add(i, lo, hi);
        } else {
            active.push(rows.len());
            rows.push(Row::new(i, lo, hi));
        }
    }
    rows
}

/// Puts glyph `i` in the row it fits best, among the few that end where it does, without changing the row's span.
fn attach(rows: &mut [Row], i: usize, lo: f32, hi: f32) -> bool {
    let end = rows.partition_point(|r| r.lo <= hi);
    let best = (0..end)
        .rev()
        .take(BLANK_REACH)
        .filter(|&r| same_row(rows[r].span(), (lo, hi)))
        .max_by(|&a, &b| fit(rows[a].span(), (lo, hi)).total_cmp(&fit(rows[b].span(), (lo, hi))));
    best.map(|r| rows[r].glyphs.push(i)).is_some()
}

/// The rows of `glyphs`, written along `u`, top to bottom: the inked glyphs are swept in order of their tops and each joins the row
/// it fits best (a glyph much taller than the others joins one without shaping it), and the blank glyphs sit in the row they fit,
/// or by themselves.
fn rows_of(text: &PageText, glyphs: &[usize], u: [f32; 2]) -> Vec<Row> {
    let spans = |blanks: bool| {
        let mut found: Vec<(usize, f32, f32)> = glyphs
            .iter()
            .filter(|&&i| blank(&text.glyphs[i]) == blanks)
            .map(|&i| (i, span(&text.glyphs[i], u).0, span(&text.glyphs[i], u).1))
            .collect();
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
        found
    };
    let (mut inked, mut blanks) = (spans(false), spans(true));
    if inked.is_empty() {
        std::mem::swap(&mut inked, &mut blanks);
    }
    let cap = usual(&inked) * TALL;
    let (tall, normal): (Vec<_>, Vec<_>) = inked.into_iter().partition(|s| cap > 0.0 && s.2 - s.1 > cap);
    let by_start = |a: &Row, b: &Row| a.lo.total_cmp(&b.lo);
    let mut rows = sweep(normal);
    rows.sort_by(by_start);
    let loose: Vec<_> = tall.into_iter().filter(|&(i, lo, hi)| !attach(&mut rows, i, lo, hi)).collect();
    rows.extend(sweep(loose));
    rows.sort_by(by_start);
    let alone: Vec<Row> = blanks.into_iter().filter(|&(i, lo, hi)| !attach(&mut rows, i, lo, hi)).map(|(i, lo, hi)| Row::new(i, lo, hi)).collect();
    rows.extend(alone);
    rows.sort_by(by_start);
    rows
}

/// The usual height of the inked glyphs of `glyphs` that have one: the height of the page's lines.
fn em(text: &PageText, glyphs: &[usize]) -> f32 {
    let mut heights: Vec<f32> =
        glyphs.iter().map(|&i| &text.glyphs[i]).filter(|g| !blank(g)).map(|g| g.rect[3] - g.rect[1]).filter(|&h| h > 0.0).collect();
    heights.sort_by(f32::total_cmp);
    heights.get(heights.len() / 2).copied().unwrap_or(0.0)
}

/// The pieces of a row, left to right: its inked glyphs, cut where the white between two of them is as wide as a gutter (by the
/// row's own height when it is taller than the page's lines).
fn pieces(text: &PageText, row: &Row, em: f32) -> Vec<Piece> {
    let gap = GUTTER_EMS * em.max(row.hi - row.lo);
    let mut rects: Vec<[f32; 4]> = row.glyphs.iter().map(|&i| &text.glyphs[i]).filter(|g| !blank(g)).map(|g| g.rect).collect();
    rects.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<Piece> = Vec::new();
    for r in rects {
        match out.last_mut() {
            Some(p) if r[0] - p[2] < gap => *p = union(*p, r),
            _ => out.push(r),
        }
    }
    out
}

/// What a row leaves of the white from `lo` to `hi`: the one stretch of it at least `min` wide that its pieces leave free, or none
/// when they cover it or stand inside it (a ragged edge narrows a gutter, a heading over it ends it).
fn free(row: &[Piece], lo: f32, hi: f32, min: f32) -> Option<(f32, f32)> {
    let (mut stretches, mut last, mut at) = (0, (lo, hi), lo);
    for p in row[row.partition_point(|p| p[2] <= lo)..].iter().take_while(|p| p[0] < hi) {
        if p[0] > at {
            stretches += 1;
            last = (at, p[0]);
        }
        at = at.max(p[2]);
    }
    if at < hi {
        stretches += 1;
        last = (at, hi);
    }
    (stretches == 1 && last.1 - last.0 >= min).then_some(last)
}

/// The white between the pieces of a row, at least `min` wide.
fn gaps(row: &[Piece], min: f32) -> impl Iterator<Item = (f32, f32)> + '_ {
    row.windows(2).map(|w| (w[0][2], w[1][0])).filter(move |g| g.1 - g.0 >= min)
}

/// The white at least `min` wide between the pieces of two rows taken together, where neither row has white of its own: the lines
/// of two columns whose baselines are offset alternate rather than share a row.
fn pair_gaps(a: &[Piece], b: &[Piece], min: f32) -> Vec<(f32, f32)> {
    let mut both: Vec<Piece> = a.iter().chain(b).copied().collect();
    both.sort_by(|p, q| p[0].total_cmp(&q[0]));
    let (mut found, mut end) = (Vec::new(), f32::MIN);
    for (k, p) in both.iter().enumerate() {
        if k > 0 && p[0] - end >= min {
            found.push((end, p[0]));
        }
        end = end.max(p[2]);
    }
    let own = |row: &[Piece], g: (f32, f32)| gaps(row, 0.0).any(|h| h.0 < g.1 && h.1 > g.0);
    found.retain(|&g| !own(a, g) && !own(b, g));
    found
}

/// Whether one of `active` (sorted by their left edges) lies within `gap`.
fn hosts(active: &[Gutter], gap: (f32, f32)) -> bool {
    active.get(active.partition_point(|g| g.lo < gap.0)).is_some_and(|g| g.hi <= gap.1)
}

/// A gutter from the white `gap` of row `r`, grown up over the rows above it as far as they leave white in it.
fn grow_up(pieces: &[Vec<Piece>], gap: (f32, f32), r: usize, min: f32) -> Gutter {
    let mut g = Gutter { lo: gap.0, hi: gap.1, first: r, last: r };
    while let Some((lo, hi)) = g.first.checked_sub(1).and_then(|above| free(&pieces[above], g.lo, g.hi, min)) {
        (g.lo, g.hi, g.first) = (lo, hi, g.first - 1);
    }
    g
}

/// The gutters of `active` narrowed to the white row `r` leaves them, sorted by their left edges, one of each; the ones it ends go to
/// `done`.
fn narrow(active: Vec<Gutter>, row: &[Piece], r: usize, min: f32, done: &mut Vec<Gutter>) -> Vec<Gutter> {
    let mut still = Vec::with_capacity(active.len());
    for mut g in active {
        match free(row, g.lo, g.hi, min) {
            Some((lo, hi)) => {
                (g.lo, g.hi, g.last) = (lo, hi, r);
                still.push(g);
            }
            None => done.push(g),
        }
    }
    still.sort_by(|a, b| a.lo.total_cmp(&b.lo).then(a.hi.total_cmp(&b.hi)).then(a.first.cmp(&b.first)));
    still.dedup_by(|b, a| a.lo == b.lo && a.hi == b.hi);
    still
}

/// The stretches of white that run down the page: each starts from the white between the pieces of a row, or of two rows one after
/// the other, and runs up and down as far as the rows leave white in it, narrowed by the ragged edges beside it.
fn find(pieces: &[Vec<Piece>], em: f32) -> Vec<Gutter> {
    let min = GUTTER_EMS * em;
    let (mut done, mut active) = (Vec::new(), Vec::new());
    for r in 0..pieces.len() {
        active = narrow(active, &pieces[r], r, min, &mut done);
        let next = pieces.get(r + 1).map_or(Vec::new(), |b| pair_gaps(&pieces[r], b, min));
        for gap in gaps(&pieces[r], min).chain(next) {
            if !hosts(&active, gap) {
                let g = grow_up(pieces, gap, r, min);
                active.insert(active.partition_point(|a: &Gutter| a.lo < g.lo), g);
            }
        }
    }
    done.extend(active);
    done
}

/// The nearest pieces of a row on the left of a gutter and on its right.
fn beside(row: &[Piece], g: &Gutter) -> (Option<Piece>, Option<Piece>) {
    let k = row.partition_point(|p| p[2] <= g.lo);
    (k.checked_sub(1).map(|k| row[k]), row.get(k).copied())
}

/// A gutter without the rows at its ends that have ink on one side of it only and stand a gap apart from the rest: a running head
/// or a footer it runs past. None if no row has ink on both sides.
fn trim(pieces: &[Vec<Piece>], g: &Gutter, em: f32) -> Option<Gutter> {
    let mut groups: Vec<(usize, usize, bool, bool)> = Vec::new();
    let mut bottom = f32::MIN;
    for (r, row) in pieces.iter().enumerate().take(g.last + 1).skip(g.first) {
        let (left, right) = beside(row, g);
        let Some(rect) = left.into_iter().chain(right).reduce(union) else { continue };
        match groups.last_mut() {
            Some(group) if rect[1] - bottom <= GAP_LINES * em => *group = (group.0, r, group.2 || left.is_some(), group.3 || right.is_some()),
            _ => groups.push((r, r, left.is_some(), right.is_some())),
        }
        bottom = bottom.max(rect[3]);
    }
    // A running head can have ink on both sides too, but it is a single row set apart.
    let both = |group: &&(usize, usize, bool, bool)| group.2 && group.3;
    let solid = |group: &&(usize, usize, bool, bool)| both(group) && group.1 > group.0;
    let start = groups.iter().find(solid).or_else(|| groups.iter().find(both))?.0;
    let end = groups.iter().rfind(solid).or_else(|| groups.iter().rfind(both))?.1;
    Some(Gutter { first: start, last: end, ..*g })
}

/// The runs of the pieces of one side of a gutter, top to bottom: the top and bottom of each.
fn runs(side: &[Piece], em: f32) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for p in side {
        match out.last_mut() {
            Some(run) if p[1] - run.1 <= GAP_LINES * em => run.1 = run.1.max(p[3]),
            _ => out.push((p[1], p[3])),
        }
    }
    out
}

/// Whether the pieces of one side of a gutter are as wide as a column's lines: on average (`.0`), or in the ink they hold when at
/// least `COLUMN_LINES` of them are lines and, when it is ragged, a piece of the `other` side stands at the height of fewer than
/// `PAIRED` of them (a margin of notes with figure labels among them; not the code of a listing with comments) (`.1`).
fn wide(side: &[Piece], other: &[Piece], em: f32, away: impl Fn(&Piece) -> f32) -> (bool, bool) {
    let n = side.len() as f32;
    let width = |p: &Piece| p[2] - p[0];
    let (sum, squares) = (side.iter().map(width).sum::<f32>(), side.iter().map(|p| width(p) * width(p)).sum::<f32>());
    let lines = side.iter().filter(|p| width(p) >= LABEL_EMS * em).count() as f32;
    let widest = side.iter().map(width).fold(0.0, f32::max);
    let paired = side.iter().filter(|p| other.iter().any(|q| (p[1] - q[1]).abs() <= ALIGNED * em)).count() as f32;
    let flush = side.iter().filter(|p| away(p) <= FLUSH_EMS * em).count() as f32;
    let full = side.iter().filter(|p| width(p) >= FULL * widest).count() as f32;
    let ragged = full * 2.0 < n && flush * 2.0 < n && paired >= PAIRED * n;
    (sum >= COLUMN_EMS * em * n, squares >= COLUMN_EMS * em * sum && lines >= COLUMN_LINES && !ragged)
}

/// Whether the pieces of one side of a gutter come in runs of lines.
fn column(side: &[Piece], runs: &[(f32, f32)]) -> bool {
    !side.is_empty() && side.len() as f32 >= RUN_LINES * runs.len() as f32
}

/// How far down the page two lists of runs, each top to bottom, overlap.
fn shared(a: &[(f32, f32)], b: &[(f32, f32)]) -> f32 {
    let (mut i, mut j, mut sum) = (0, 0, 0.0);
    while i < a.len() && j < b.len() {
        sum += overlap(a[i], b[j]).max(0.0);
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    sum
}

/// The blocks of the pieces of one side of a gutter, top to bottom: the top, the bottom and the number of lines of each.
fn blocks(side: &[Piece], em: f32) -> Vec<(f32, f32, usize)> {
    let mut out: Vec<(f32, f32, usize)> = Vec::new();
    let least = side.windows(2).map(|w| w[1][1] - w[0][3]).filter(|g| *g >= 0.0).fold(f32::INFINITY, f32::min);
    for p in side {
        match out.last_mut() {
            Some(b) if p[1] - b.1 <= least + BLOCK_GAP * em => (b.1, b.2) = (b.1.max(p[3]), b.2 + 1),
            _ => out.push((p[1], p[3], 1)),
        }
    }
    out
}

/// Whether the two sides of a gutter are the cells of the rows of a table, or the comments beside the lines of a listing: short blocks
/// that begin and end together, and are more than half of the blocks on both sides.
fn cells(left: &[(f32, f32, usize)], right: &[(f32, f32, usize)], em: f32) -> bool {
    let near = |a: f32, b: f32| (a - b).abs() <= ALIGNED * em;
    let pairs: Vec<_> = left.iter().filter_map(|l| right.iter().find(|r| near(l.0, r.0) && near(l.1, r.1)).map(|r| (l, r))).collect();
    pairs.len() >= CELL_PAIRS
        && pairs.iter().all(|(l, r)| l.2 <= MAX_CELL_LINES && r.2 <= MAX_CELL_LINES)
        && pairs.len() * 2 > left.len()
        && pairs.len() * 2 > right.len()
}

/// The ink of each row of a gutter on its left and on its right, read two ways: the nearest piece of each row, and, when a side is at
/// least `COLUMN_LINES` lines tall, the cells of each of its rows as one piece, out to the nearest gutter on that side that runs
/// along all the rows of this one with ink on both sides (or to the edge of the page): the halves of a page that are tables of items, or a margin of notes and
/// tables. A gutter on each side of a strip of line numbers or bullets stops at the other and so holds only the strip: that one is
/// read by its nearest pieces.
fn sides(pieces: &[Vec<Piece>], g: &Gutter, found: &[Gutter]) -> [(Vec<Piece>, Vec<Piece>); 2] {
    let both = |row: &Vec<Piece>| matches!(beside(row, g), (Some(_), Some(_)));
    let first = (g.first..=g.last).find(|&r| both(&pieces[r])).unwrap_or(g.first);
    let last = (g.first..=g.last).rfind(|&r| both(&pieces[r])).unwrap_or(g.last);
    let along: Vec<&Gutter> = found.iter().filter(|f| f.first <= first && last <= f.last).collect();
    let stop_left = along.iter().filter(|f| f.hi <= g.lo).map(|f| f.hi).fold(f32::MIN, f32::max);
    let stop_right = along.iter().filter(|f| f.lo >= g.hi).map(|f| f.lo).fold(f32::MAX, f32::min);
    let (mut near_left, mut near_right) = (Vec::new(), Vec::new());
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for row in &pieces[g.first..=g.last] {
        let k = row.partition_point(|p| p[2] <= g.lo);
        near_left.extend(k.checked_sub(1).map(|k| row[k]));
        near_right.extend(row.get(k).copied());
        left.extend(row[..k].iter().rev().take_while(|p| p[0] >= stop_left).copied().reduce(union));
        right.extend(row[k..].iter().take_while(|p| p[2] <= stop_right).copied().reduce(union));
    }
    let tall = COLUMN_LINES as usize;
    [
        (if left.len() >= tall { left } else { near_left.clone() }, if right.len() >= tall { right } else { near_right.clone() }),
        (near_left, near_right),
    ]
}

/// Whether the rows of a gutter hold ink `COLUMN_LINES` line heights tall: a bound of what `separates` asks of its two sides.
fn tall(pieces: &[Vec<Piece>], g: &Gutter, em: f32) -> bool {
    let rows = pieces[g.first..=g.last].iter().flatten();
    let (top, bottom) = rows.fold((f32::MAX, f32::MIN), |(t, b), p| (t.min(p[1]), b.max(p[3])));
    bottom - top >= COLUMN_LINES * em
}

/// Whether the two sides of a gutter read as columns: see the constants. Only the cells read as one piece (`weighted`) may be as wide
/// in the ink they hold as on average: the nearest pieces of a table's rows are dominated by one wide header.
fn read(left: &[Piece], right: &[Piece], g: &Gutter, weighted: bool, em: f32) -> bool {
    let all = left.iter().chain(right).copied().reduce(union).unwrap_or_default();
    let (a, b) = (runs(left, em), runs(right, em));
    let (l, r) = (wide(left, right, em, |p| g.lo - p[2]), wide(right, left, em, |p| p[0] - g.hi));
    all[3] - all[1] >= COLUMN_LINES * em
        && (l.0 || l.1 && weighted)
        && (r.0 || r.1 && weighted)
        && (l.0 || r.0)
        && column(left, &a)
        && column(right, &b)
        && shared(&a, &b) >= BESIDE_LINES * em
        && !cells(&blocks(left, em), &blocks(right, em), em)
}

/// Whether a gutter separates two columns: either reading of its sides is two columns.
fn separates(pieces: &[Vec<Piece>], g: &Gutter, found: &[Gutter], em: f32) -> bool {
    tall(pieces, g, em) && sides(pieces, g, found).iter().zip([true, false]).any(|((left, right), weighted)| read(left, right, g, weighted, em))
}

/// The gutters of `found` that separate columns, trimmed, sorted by their middles, without the ones another accounts for: one that
/// lies within it over all its rows puts the same lines on each side.
fn columns(pieces: &[Vec<Piece>], found: Vec<Gutter>, em: f32) -> Vec<Gutter> {
    let mut kept: Vec<Gutter> = found.iter().filter_map(|g| trim(pieces, g, em)).filter(|g| separates(pieces, g, &found, em)).collect();
    kept.sort_by(|a, b| a.middle().total_cmp(&b.middle()));
    let within = |b: &Gutter, a: &Gutter| a.lo <= b.lo && b.hi <= a.hi && b.first <= a.first && a.last <= b.last;
    let spare: Vec<bool> =
        (0..kept.len()).map(|i| (0..kept.len()).any(|j| j != i && within(&kept[j], &kept[i]) && (kept[j] != kept[i] || j < i))).collect();
    kept.into_iter().zip(spare).filter(|(_, spare)| !spare).map(|(g, _)| g).collect()
}

/// The rows cut at the middles of the gutters that run past them (`at`, for each row, sorted by their middles).
fn parts(text: &PageText, rows: &[Row], at: &[Vec<usize>], gutters: &[Gutter]) -> Vec<Part> {
    let mut out = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let mut segs: Vec<Vec<usize>> = vec![Vec::new(); at[r].len() + 1];
        for &i in &row.glyphs {
            let x = (text.glyphs[i].rect[0] + text.glyphs[i].rect[2]) / 2.0;
            segs[at[r].iter().filter(|&&k| gutters[k].middle() < x).count()].push(i);
        }
        let found = segs.into_iter().enumerate().filter(|(_, glyphs)| !glyphs.is_empty());
        out.extend(found.map(|(seg, glyphs)| Part { row: r, seg, rect: ink(text, &glyphs), glyphs }));
    }
    out
}

/// For each of `n` gutters, whether most of the parts beside it are written right to left, so that its right side is read first.
fn rtl_gutters(text: &PageText, parts: &[Part], at: &[Vec<usize>], n: usize) -> Vec<bool> {
    let mut count = vec![(0, 0); n];
    for part in parts {
        let rtl = usize::from(is_rtl(text, &part.glyphs));
        for &k in &at[part.row] {
            count[k] = (count[k].0 + rtl, count[k].1 + 1);
        }
    }
    count.into_iter().map(|(rtl, all)| rtl * 2 > all).collect()
}

/// The parts in reading order: a part comes after the parts above it that it lies under, and the parts on the left of a gutter (on
/// its right, for right to left) before those on its other side; otherwise the topmost first.
fn order(parts: &[Part], at: &[Vec<usize>], rtl: &[bool]) -> Vec<usize> {
    let n = parts.len();
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n + rtl.len()];
    above(parts, &mut next);
    for (p, part) in parts.iter().enumerate() {
        for (k, &g) in at[part.row].iter().enumerate() {
            if (part.seg <= k) != rtl[g] {
                next[p].push(n + g);
            } else {
                next[n + g].push(p);
            }
        }
    }
    sorted(parts, &next)
}

/// Links each part, in `next`, from the parts above it that it lies under and nothing lies between: the parts are taken row by row,
/// over a skyline of the ones seen so far by their extent across the page.
fn above(parts: &[Part], next: &mut [Vec<usize>]) {
    let mut sky: Vec<(f32, f32, usize)> = Vec::new();
    for (p, part) in parts.iter().enumerate() {
        let (x0, x1) = (part.rect[0], part.rect[2].max(part.rect[0] + 1e-3));
        let a = sky.partition_point(|s| s.1 <= x0);
        let b = sky.partition_point(|s| s.0 < x1).max(a);
        let mut under: Vec<usize> = sky[a..b].iter().map(|s| s.2).collect();
        under.sort_unstable();
        under.dedup();
        under.into_iter().for_each(|q| next[q].push(p));
        let mut put = Vec::with_capacity(3);
        if let Some(s) = sky[a..b].first().filter(|s| s.0 < x0) {
            put.push((s.0, x0, s.2));
        }
        put.push((x0, x1, p));
        if let Some(s) = sky[a..b].last().filter(|s| s.1 > x1) {
            put.push((x1, s.1, s.2));
        }
        sky.splice(a..b, put);
    }
}

/// The parts in an order that keeps the links of `next` (where the gutters, numbered after the parts, are passed as soon as they
/// can be), the topmost part that is free first. A loop of links goes through gutters whose sides are read in opposite directions:
/// it is broken at a gutter, whose sides are then read in either order, or failing that at the topmost part.
fn sorted(parts: &[Part], next: &[Vec<usize>]) -> Vec<usize> {
    let n = parts.len();
    let mut by_top: Vec<usize> = (0..n).collect();
    by_top.sort_by(|&a, &b| parts[a].rect[1].total_cmp(&parts[b].rect[1]).then(parts[a].rect[0].total_cmp(&parts[b].rect[0])));
    let mut rank = vec![0; next.len()];
    by_top.iter().enumerate().for_each(|(k, &p)| rank[p] = k + 1);
    let mut needs = vec![0usize; next.len()];
    next.iter().flatten().for_each(|&q| needs[q] += 1);
    let mut ready: BinaryHeap<Reverse<(usize, usize)>> = (0..next.len()).filter(|&v| needs[v] == 0).map(|v| Reverse((rank[v], v))).collect();
    let (mut done, mut out) = (vec![false; next.len()], Vec::with_capacity(n));
    while out.len() < n {
        let v = match ready.pop() {
            Some(Reverse((_, v))) => v,
            None => match (n..next.len()).chain(by_top.iter().copied()).find(|&v| !done[v]) {
                Some(v) => v,
                None => break,
            },
        };
        if std::mem::replace(&mut done[v], true) {
            continue;
        }
        if v < n {
            out.push(v);
        }
        for &w in &next[v] {
            needs[w] -= 1;
            if needs[w] == 0 {
                ready.push(Reverse((rank[w], w)));
            }
        }
    }
    out
}

/// The lanes of the parts in `order`, in bands: a lane goes on while each part is on a row below the one before it and between the
/// same gutters, a band while its lanes are between the same gutters.
fn bands(parts: &mut [Part], at: &[Vec<usize>], order: &[usize]) -> Vec<Vec<Raw>> {
    let mut bands: Vec<Vec<Raw>> = Vec::new();
    let mut last: Option<usize> = None;
    for &p in order {
        let row = parts[p].row;
        let same = last.is_some_and(|l| at[l] == at[row]);
        if !same {
            bands.push(Vec::new());
        }
        let Some(band) = bands.last_mut() else { continue };
        if !(same && last.is_some_and(|l| row > l)) {
            band.push(Raw { lines: Vec::new() });
        }
        if let Some(lane) = band.last_mut() {
            lane.lines.push(std::mem::take(&mut parts[p].glyphs));
        }
        last = Some(row);
    }
    bands
}

/// The lanes of the turned glyphs: for each direction, each row across it is a lane of its own. Opposite directions share their
/// rows, but each line is read along the way its own glyphs are written.
fn turned_lanes(text: &PageText, turned: &[usize]) -> Vec<Raw> {
    let unit = |i: usize| {
        let d = text.glyphs[i].direction();
        if d[0] < -1e-3 || (d[0].abs() <= 1e-3 && d[1] < 0.0) { [-d[0], -d[1]] } else { d }
    };
    let key = |i: usize| (unit(i)[0] * 10.0).round() as i32 * 100 + (unit(i)[1] * 10.0).round() as i32;
    let mut sorted = turned.to_vec();
    sorted.sort_by_key(|&i| key(i));
    let mut out = Vec::new();
    for group in sorted.chunk_by(|&a, &b| key(a) == key(b)) {
        let mut raws: Vec<Raw> = rows_of(text, group, unit(group[0])).into_iter().map(|row| Raw { lines: vec![row.glyphs] }).collect();
        raws.sort_by(|a, b| text.glyphs[a.lines[0][0]].rect[0].total_cmp(&text.glyphs[b.lines[0][0]].rect[0]));
        out.append(&mut raws);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;

    /// A glyph of 6 by 8 at `(x, y)`, written along `direction`.
    fn glyph(s: &str, x: f32, y: f32, direction: [f32; 2]) -> TextGlyph {
        let rect = [x, y, x + 6.0, y + 8.0];
        TextGlyph::new(s, rect, [[x, y + 8.0], [x + 6.0, y + 8.0], [x + 6.0, y], [x, y]], direction)
    }

    fn text(glyphs: Vec<TextGlyph>) -> PageText {
        let n = glyphs.len();
        PageText { glyphs, line_of: vec![0; n], space_before: vec![false; n] }
    }

    /// `count` glyphs in a row from `x`, at height `y`.
    fn run(out: &mut Vec<TextGlyph>, x: f32, y: f32, count: usize, direction: [f32; 2]) {
        out.extend((0..count).map(|c| glyph("a", x + c as f32 * 6.0, y, direction)));
    }

    /// Two columns of `rows` lines of 20 glyphs, the left one's glyphs first.
    fn columns(rows: usize, direction: [f32; 2]) -> Vec<TextGlyph> {
        let mut out = Vec::new();
        for x in [0.0, 200.0] {
            (0..rows).for_each(|r| run(&mut out, x, r as f32 * 12.0, 20, direction));
        }
        out
    }

    #[test]
    fn two_columns_are_two_lanes_read_one_after_the_other() {
        let page = text(columns(4, [1.0, 0.0]));
        let layout = Layout::of(&page);
        assert_eq!(layout.lanes.len(), 2);
        let lane_of = |i: usize| layout.lanes.iter().position(|l| l.lines.contains(&layout.line_of(i).unwrap())).unwrap();
        let (left, right): (Vec<usize>, Vec<usize>) = ((0..80).collect(), (80..160).collect());
        assert!(left.iter().all(|&i| lane_of(i) == 0) && right.iter().all(|&i| lane_of(i) == 1));
    }

    #[test]
    fn a_tables_cells_do_not_make_columns() {
        let mut glyphs = Vec::new();
        for r in 0..4 {
            for c in 0..4 {
                run(&mut glyphs, c as f32 * 60.0, r as f32 * 12.0, 2, [1.0, 0.0]);
            }
        }
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lines.len(), 4);
        assert!(layout.lines.iter().all(|l| l.glyphs.len() == 8));
    }

    #[test]
    fn a_heading_over_two_columns_is_a_band_of_its_own_and_comes_first() {
        let mut glyphs = columns(4, [1.0, 0.0]);
        let heading = glyphs.len();
        run(&mut glyphs, 0.0, -20.0, 40, [1.0, 0.0]);
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 3);
        let first = &layout.lines[layout.lanes[0].lines[0]];
        assert!(first.glyphs.iter().all(|&i| i >= heading) && first.glyphs.len() == 40);
    }

    #[test]
    fn a_script_joins_its_line_and_the_next_paragraph_line_does_not() {
        let mut glyphs = vec![glyph("x", 0.0, 0.0, [1.0, 0.0])];
        let rect = [6.0, -3.0, 10.0, 3.0];
        glyphs.push(TextGlyph::new("2", rect, [[6.0, 3.0], [10.0, 3.0], [10.0, -3.0], [6.0, -3.0]], [1.0, 0.0]));
        glyphs.push(glyph("y", 0.0, 12.0, [1.0, 0.0]));
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lines.len(), 2);
        assert_eq!(layout.line_of(0), layout.line_of(1));
        assert_ne!(layout.line_of(0), layout.line_of(2));
    }

    #[test]
    fn right_to_left_lanes_and_lines_run_from_the_right() {
        let page = text(columns(4, [-1.0, 0.0]));
        let layout = Layout::of(&page);
        assert_eq!(layout.lanes.len(), 2);
        let first = &layout.lines[layout.lanes[0].lines[0]];
        assert!(page.glyphs[first.glyphs[0]].rect[0] > 200.0, "the right column is read first");
        assert!(page.glyphs[first.glyphs[0]].rect[0] > page.glyphs[*first.glyphs.last().unwrap()].rect[0]);
    }

    #[test]
    fn digits_and_latin_letters_in_a_right_to_left_line_keep_their_order() {
        // Left to right on the page: three Hebrew letters, "2 0 2 4", two Hebrew letters.
        let glyphs: Vec<TextGlyph> =
            ["א", "ב", "ג", "2", "0", "2", "4", "ד", "ה"].iter().enumerate().map(|(c, s)| glyph(s, c as f32 * 6.0, 0.0, [1.0, 0.0])).collect();
        let page = text(glyphs);
        let layout = Layout::of(&page);
        let read: String = layout.order.iter().map(|&i| page.glyphs[i].text.to_string()).collect();
        assert_eq!(read, "הד2024גבא");
    }

    #[test]
    fn more_pages_than_the_default_are_kept_when_asked_for() {
        let pages: Vec<Arc<PageText>> = (0..12).map(|_| Arc::new(text(columns(1, [1.0, 0.0])))).collect();
        let touch = |layouts: &mut Layouts| -> Vec<Rc<Layout>> { pages.iter().enumerate().map(|(n, p)| layouts.get(n, p)).collect() };
        let kept = |layouts: &mut Layouts| touch(layouts).iter().zip(touch(layouts)).all(|(a, b)| Rc::ptr_eq(a, &b));
        assert!(!kept(&mut Layouts::default()), "the default keeps fewer pages than that, one after another");
        let mut layouts = Layouts::default();
        layouts.keep_at_least(pages.len());
        assert!(kept(&mut layouts), "each page is laid out once");
    }

    #[test]
    fn turned_text_is_a_lane_after_the_band_it_sits_in() {
        let mut glyphs = columns(4, [1.0, 0.0]);
        let label = glyphs.len();
        for c in 0..5 {
            let y = 30.0 - c as f32 * 6.0;
            let rect = [-20.0, y, -12.0, y + 6.0];
            glyphs.push(TextGlyph::new("a", rect, [[-12.0, y + 6.0], [-12.0, y], [-20.0, y], [-20.0, y + 6.0]], [0.0, -1.0]));
        }
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 3);
        let last = &layout.lanes[2];
        assert!(last.lines.iter().all(|&k| layout.lines[k].glyphs.iter().all(|&i| i >= label)));
        assert_eq!(layout.lines[last.lines[0]].glyphs.len(), 5);
    }

    #[test]
    fn every_glyph_is_on_one_line_of_one_lane() {
        let mut glyphs = columns(4, [1.0, 0.0]);
        run(&mut glyphs, 0.0, -20.0, 10, [1.0, 0.0]);
        glyphs.push(glyph(" ", 100.0, 0.0, [1.0, 0.0]));
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        let mut seen: Vec<usize> = layout.lanes.iter().flat_map(|l| &l.lines).flat_map(|&k| layout.lines[k].glyphs.clone()).collect();
        seen.sort();
        assert_eq!(seen, (0..n).collect::<Vec<_>>());
        assert!((0..n).all(|i| layout.line_of(i).is_some_and(|k| layout.lines[k].glyphs.contains(&i))));
    }

    /// A glyph written upwards, 8 wide and 6 tall, at `(x, y)`.
    fn upward(s: &str, x: f32, y: f32) -> TextGlyph {
        let rect = [x, y, x + 8.0, y + 6.0];
        TextGlyph::new(s, rect, [[x + 8.0, y + 6.0], [x + 8.0, y], [x, y], [x, y + 6.0]], [0.0, -1.0])
    }

    fn lane_of(layout: &Layout, i: usize) -> usize {
        layout.lanes.iter().position(|l| l.lines.contains(&layout.line_of(i).unwrap())).unwrap()
    }

    #[test]
    fn upward_text_is_read_from_its_bottom_and_comes_after_the_band_beside_it() {
        let mut glyphs = columns(4, [1.0, 0.0]);
        let label = glyphs.len();
        glyphs.extend((0..5).map(|c| upward("a", -20.0, 30.0 - c as f32 * 6.0)));
        run(&mut glyphs, 0.0, 100.0, 40, [1.0, 0.0]);
        let heading = label + 5;
        let layout = Layout::of(&text(glyphs));
        assert!(lane_of(&layout, label) > lane_of(&layout, 159), "after the columns it sits beside");
        assert!(lane_of(&layout, label) < lane_of(&layout, heading), "before the band below");
        assert!((label..label + 4).all(|i| layout.slot[i] < layout.slot[i + 1]), "the bottom glyph is read first");
        assert!(layout.lines[layout.line_of(label).unwrap()].direction[1] < 0.0);
    }

    #[test]
    fn a_line_that_overlaps_another_by_less_than_a_script_does_stays_apart() {
        let glyphs = vec![glyph("x", 0.0, 0.0, [1.0, 0.0]), glyph("z", 20.0, 6.4, [1.0, 0.0])];
        let layout = Layout::of(&text(glyphs));
        assert_ne!(layout.line_of(0), layout.line_of(1));
    }

    #[test]
    fn hebrew_in_two_columns_is_read_from_the_right() {
        let mut glyphs = Vec::new();
        for x in [0.0, 200.0] {
            for r in 0..4 {
                glyphs.extend((0..20).map(|c| glyph("\u{5d0}", x + c as f32 * 6.0, r as f32 * 12.0, [1.0, 0.0])));
            }
        }
        let page = text(glyphs);
        let layout = Layout::of(&page);
        assert_eq!(layout.lanes.len(), 2);
        let first = &layout.lines[layout.lanes[0].lines[0]];
        assert!(page.glyphs[first.glyphs[0]].rect[0] > 200.0);
        assert!(page.glyphs[first.glyphs[0]].rect[0] > page.glyphs[first.glyphs[19]].rect[0]);
    }

    #[test]
    fn tall_glyphs_beside_three_lines_do_not_merge_them() {
        let mut glyphs = Vec::new();
        for c in 0..10 {
            let x = c as f32 * 4.0;
            glyphs.push(TextGlyph::new("[", [x, 0.0, x + 4.0, 36.0], [[x, 36.0], [x + 4.0, 36.0], [x + 4.0, 0.0], [x, 0.0]], [1.0, 0.0]));
        }
        (0..3).for_each(|r| run(&mut glyphs, 50.0, r as f32 * 12.0, 10, [1.0, 0.0]));
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lines.len(), 3);
    }

    #[test]
    fn columns_half_a_line_apart_with_tight_leading_are_still_two_lanes() {
        let mut glyphs = Vec::new();
        for (x, offset) in [(0.0, 0.0), (200.0, 6.0)] {
            for r in 0..4 {
                for c in 0..20 {
                    let rect = [x + c as f32 * 6.0, r as f32 * 12.0 + offset, x + c as f32 * 6.0 + 6.0, r as f32 * 12.0 + offset + 11.07];
                    glyphs.push(TextGlyph::new(
                        "a",
                        rect,
                        [[rect[0], rect[3]], [rect[2], rect[3]], [rect[2], rect[1]], [rect[0], rect[1]]],
                        [1.0, 0.0],
                    ));
                }
            }
        }
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(lane_of(&layout, 0) < lane_of(&layout, 80));
    }

    #[test]
    fn a_short_line_above_a_gutter_does_not_hide_it() {
        let mut glyphs = Vec::new();
        run(&mut glyphs, 0.0, 0.0, 4, [1.0, 0.0]);
        run(&mut glyphs, 0.0, 12.0, 2, [1.0, 0.0]);
        run(&mut glyphs, 30.0, 12.0, 15, [1.0, 0.0]);
        (2..6).for_each(|r| run(&mut glyphs, 0.0, r as f32 * 12.0, 20, [1.0, 0.0]));
        let right = glyphs.len();
        (0..6).for_each(|r| run(&mut glyphs, 200.0, r as f32 * 12.0, 20, [1.0, 0.0]));
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(lane_of(&layout, 0) < lane_of(&layout, right));
    }

    #[test]
    fn the_order_has_every_glyph_once_and_the_slots_invert_it() {
        let mut glyphs = columns(4, [1.0, 0.0]);
        run(&mut glyphs, 0.0, -20.0, 10, [1.0, 0.0]);
        glyphs.extend((0..3).map(|c| upward("a", -20.0, 30.0 - c as f32 * 6.0)));
        glyphs.push(glyph(" ", 100.0, 0.0, [1.0, 0.0]));
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        let mut sorted = layout.order.clone();
        sorted.sort();
        assert_eq!(sorted, (0..n).collect::<Vec<_>>());
        assert!(layout.order.iter().enumerate().all(|(k, &i)| layout.slot[i] as usize == k));
    }

    #[test]
    fn a_glyph_with_no_height_inside_a_column_does_not_break_the_columns() {
        let mut glyphs = columns(4, [1.0, 0.0]);
        let rect = [20.0, 16.0, 26.0, 16.0];
        glyphs.push(TextGlyph::new("a", rect, [[20.0, 16.0], [26.0, 16.0], [26.0, 16.0], [20.0, 16.0]], [1.0, 0.0]));
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
    }

    #[test]
    fn a_matrix_of_digits_stays_one_line_per_row() {
        let mut glyphs = Vec::new();
        (0..100).for_each(|r| (0..100).for_each(|c| glyphs.push(glyph("1", c as f32 * 16.0, r as f32 * 12.0, [1.0, 0.0]))));
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lines.len(), 100);
        assert!(layout.lines.iter().all(|l| l.glyphs.len() == 100));
    }

    #[test]
    fn rows_of_zero_height_words_make_no_columns() {
        let mut glyphs = Vec::new();
        for r in 0..5 {
            for c in 0..3 {
                let (x, y) = (c as f32 * 60.0, r as f32 * 12.0);
                glyphs.push(TextGlyph::new("a", [x, y, x + 6.0, y], [[x, y], [x + 6.0, y], [x + 6.0, y], [x, y]], [1.0, 0.0]));
            }
        }
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lines.len(), 5);
        assert!(layout.lines.iter().all(|l| l.glyphs.len() == 3));
    }

    #[test]
    fn turned_text_above_every_band_is_read_first() {
        let mut glyphs = columns(4, [1.0, 0.0]);
        let label = glyphs.len();
        for c in 0..3 {
            glyphs.push(upward("a", -30.0, -60.0 + c as f32 * 6.0));
        }
        let layout = Layout::of(&text(glyphs));
        let first = &layout.lines[layout.lanes[0].lines[0]];
        assert!(first.glyphs.iter().all(|&i| i >= label));
    }

    /// Whether every glyph of `a` is read before every glyph of `b`.
    fn before(layout: &Layout, a: Range<usize>, b: Range<usize>) -> bool {
        a.clone().all(|i| b.clone().all(|j| layout.slot[i] < layout.slot[j]))
    }

    #[test]
    fn a_gap_in_the_left_column_keeps_both_columns_one_lane_each() {
        let mut glyphs = Vec::new();
        for r in [0, 1, 2, 5, 6, 7] {
            run(&mut glyphs, 0.0, r as f32 * 12.0, 20, [1.0, 0.0]);
        }
        run(&mut glyphs, 60.0, 4.0 * 12.0, 4, [1.0, 0.0]);
        let left = glyphs.len();
        (0..8).for_each(|r| run(&mut glyphs, 200.0, r as f32 * 12.0, 20, [1.0, 0.0]));
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(before(&layout, 0..left, left..n));
    }

    #[test]
    fn columns_with_offset_baselines_are_read_column_by_column() {
        let mut glyphs = Vec::new();
        (0..6).for_each(|r| run(&mut glyphs, 0.0, r as f32 * 12.0, 20, [1.0, 0.0]));
        let left = glyphs.len();
        (0..6).for_each(|r| run(&mut glyphs, 200.0, r as f32 * 12.0 + 6.0, 20, [1.0, 0.0]));
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(before(&layout, 0..left, left..n));
    }

    #[test]
    fn a_single_column_is_one_band_of_lines_from_top_to_bottom() {
        let mut glyphs = Vec::new();
        for (r, count) in [20, 20, 5, 20, 8, 20].into_iter().enumerate() {
            run(&mut glyphs, 0.0, r as f32 * 12.0, count, [1.0, 0.0]);
        }
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 1);
        let tops: Vec<f32> = layout.lines.iter().map(|l| l.rect[1]).collect();
        assert!(tops.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_heading_between_two_column_blocks_makes_two_bands() {
        let mut glyphs = columns(4, [1.0, 0.0]);
        let first = glyphs.len();
        run(&mut glyphs, 0.0, 60.0, 40, [1.0, 0.0]);
        let second = glyphs.len();
        for x in [0.0, 200.0] {
            (0..4).for_each(|r| run(&mut glyphs, x, 84.0 + r as f32 * 12.0, 20, [1.0, 0.0]));
        }
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 5);
        assert!(before(&layout, 0..first, first..second) && before(&layout, first..second, second..n));
    }

    #[test]
    fn a_left_column_that_starts_lower_is_still_read_before_the_right() {
        let mut glyphs = Vec::new();
        (3..8).for_each(|r| run(&mut glyphs, 0.0, r as f32 * 12.0, 20, [1.0, 0.0]));
        let left = glyphs.len();
        (0..8).for_each(|r| run(&mut glyphs, 200.0, r as f32 * 12.0, 20, [1.0, 0.0]));
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(before(&layout, 0..left, left..n));
    }

    #[test]
    fn rows_with_ink_on_one_side_alone_make_no_gutter() {
        let mut glyphs = Vec::new();
        (0..5).for_each(|r| run(&mut glyphs, 200.0, r as f32 * 12.0, 20, [1.0, 0.0]));
        assert_eq!(Layout::of(&text(glyphs.clone())).lanes.len(), 1);
        run(&mut glyphs, 0.0, -12.0, 20, [1.0, 0.0]);
        assert_eq!(Layout::of(&text(glyphs)).lanes.len(), 1);
    }

    /// Glyphs of the rows `rows` of 20 glyphs at `x`.
    fn block(out: &mut Vec<TextGlyph>, x: f32, rows: impl Iterator<Item = usize>) {
        rows.for_each(|r| run(out, x, r as f32 * 12.0, 20, [1.0, 0.0]));
    }

    fn reads_top_to_bottom(layout: &Layout) -> bool {
        layout.lanes.len() == 1 && layout.lines.windows(2).all(|w| w[0].rect[1] < w[1].rect[1])
    }

    #[test]
    fn a_blank_row_of_the_middle_column_does_not_cut_the_gutters() {
        let mut glyphs = Vec::new();
        let mut ends = Vec::new();
        for (x, skip) in [(0.0, 99), (150.0, 3), (300.0, 99)] {
            block(&mut glyphs, x, (0..8).filter(|&r| r != skip));
            ends.push(glyphs.len());
        }
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 3);
        assert!(before(&layout, 0..ends[0], ends[0]..ends[1]) && before(&layout, ends[0]..ends[1], ends[1]..ends[2]));
    }

    #[test]
    fn a_right_aligned_line_between_short_lines_makes_no_gutter() {
        let mut glyphs = Vec::new();
        run(&mut glyphs, 0.0, 0.0, 16, [1.0, 0.0]);
        run(&mut glyphs, 250.0, 12.0, 24, [1.0, 0.0]);
        run(&mut glyphs, 0.0, 24.0, 20, [1.0, 0.0]);
        assert!(reads_top_to_bottom(&Layout::of(&text(glyphs))));
    }

    #[test]
    fn a_centred_equation_between_prose_lines_makes_no_gutter() {
        let mut glyphs = Vec::new();
        run(&mut glyphs, 0.0, 0.0, 20, [1.0, 0.0]);
        run(&mut glyphs, 0.0, 12.0, 16, [1.0, 0.0]);
        run(&mut glyphs, 150.0, 24.0, 16, [1.0, 0.0]);
        run(&mut glyphs, 0.0, 36.0, 20, [1.0, 0.0]);
        assert!(reads_top_to_bottom(&Layout::of(&text(glyphs))));
    }

    #[test]
    fn a_description_list_with_wrapped_descriptions_is_not_two_columns() {
        let mut glyphs = Vec::new();
        for entry in 0..3 {
            let y = entry as f32 * 36.0;
            run(&mut glyphs, 0.0, y, 14, [1.0, 0.0]);
            run(&mut glyphs, 102.0, y, 49, [1.0, 0.0]);
            run(&mut glyphs, 102.0, y + 12.0, 49, [1.0, 0.0]);
            run(&mut glyphs, 102.0, y + 24.0, 30, [1.0, 0.0]);
        }
        let layout = Layout::of(&text(glyphs));
        assert!(reads_top_to_bottom(&layout) && layout.lines.len() == 9);
    }

    #[test]
    fn a_table_with_two_line_cells_is_read_row_by_row() {
        let mut glyphs = Vec::new();
        for row in 0..5 {
            let y = row as f32 * 36.0;
            for x in [0.0, 200.0, 400.0] {
                run(&mut glyphs, x, y, 20, [1.0, 0.0]);
                run(&mut glyphs, x, y + 12.0, 16, [1.0, 0.0]);
            }
        }
        assert!(reads_top_to_bottom(&Layout::of(&text(glyphs))));
    }

    #[test]
    fn a_listing_with_right_aligned_comments_is_read_row_by_row() {
        let mut glyphs = Vec::new();
        // Groups of code lines of varied lengths, a blank row apart, each with a comment at the right edge.
        let mut top = 0.0;
        for (group, lines) in [2usize, 1, 2, 2, 1].into_iter().enumerate() {
            for l in 0..lines {
                let y = top + l as f32 * 12.0;
                run(&mut glyphs, 0.0, y, 14 + 3 * l + group, [1.0, 0.0]);
                run(&mut glyphs, 300.0, y, 20, [1.0, 0.0]);
            }
            top += lines as f32 * 12.0 + 12.0;
        }
        assert!(reads_top_to_bottom(&Layout::of(&text(glyphs))));
    }

    #[test]
    fn aligned_paragraphs_of_two_columns_are_still_two_columns() {
        let mut glyphs = Vec::new();
        for x in [0.0, 200.0] {
            block(&mut glyphs, x, 0..5);
            block(&mut glyphs, x, 6..12);
            block(&mut glyphs, x, 13..19);
        }
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(before(&layout, 0..340, 340..680));
    }

    #[test]
    fn two_short_aligned_paragraphs_of_two_columns_are_still_two_columns() {
        let mut glyphs = Vec::new();
        for x in [0.0, 200.0] {
            block(&mut glyphs, x, 0..3);
            block(&mut glyphs, x, 4..7);
        }
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(before(&layout, 0..n / 2, n / 2..n));
    }

    #[test]
    fn a_running_head_and_a_footer_set_apart_stay_out_of_the_columns() {
        let mut glyphs = Vec::new();
        block(&mut glyphs, 0.0, 0..8);
        let left = glyphs.len();
        block(&mut glyphs, 200.0, 0..8);
        let right = glyphs.len();
        run(&mut glyphs, 248.0, -40.0, 12, [1.0, 0.0]);
        let head = glyphs.len();
        run(&mut glyphs, 0.0, 140.0, 12, [1.0, 0.0]);
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert!(before(&layout, right..head, 0..left) && before(&layout, 0..left, left..right) && before(&layout, left..right, head..n));
    }

    #[test]
    fn an_unbalanced_last_page_is_still_two_columns() {
        let mut glyphs = Vec::new();
        block(&mut glyphs, 0.0, 0..4);
        let left = glyphs.len();
        block(&mut glyphs, 200.0, 0..12);
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(before(&layout, 0..left, left..n));
    }

    #[test]
    fn a_row_of_ink_with_no_height_between_rows_does_not_split_the_columns() {
        let mut glyphs = columns(6, [1.0, 0.0]);
        let rect = [20.0, 22.0, 26.0, 22.0];
        glyphs.push(TextGlyph::new("a", rect, [[20.0, 22.0], [26.0, 22.0], [26.0, 22.0], [20.0, 22.0]], [1.0, 0.0]));
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(before(&layout, 0..120, 120..240));
    }

    /// Two columns of `rows` lines `lead` apart, `height` tall, the right one `offset` lower.
    fn offset_columns(height: f32, lead: f32, offset: f32, rows: usize) -> (Vec<TextGlyph>, usize) {
        let mut glyphs = Vec::new();
        let tall = |x: f32, y: f32| {
            (0..20).map(move |c| {
                let rect = [x + c as f32 * 6.0, y, x + c as f32 * 6.0 + 6.0, y + height];
                TextGlyph::new("a", rect, [[rect[0], rect[3]], [rect[2], rect[3]], [rect[2], rect[1]], [rect[0], rect[1]]], [1.0, 0.0])
            })
        };
        (0..rows).for_each(|r| glyphs.extend(tall(0.0, r as f32 * lead)));
        let left = glyphs.len();
        (0..rows).for_each(|r| glyphs.extend(tall(200.0, r as f32 * lead + offset)));
        (glyphs, left)
    }

    #[test]
    fn offset_columns_with_loose_leading_are_two_lanes_read_column_by_column() {
        for (height, lead, offset) in [(8.0, 16.0, 8.0), (10.0, 20.0, 12.0), (8.0, 16.0, 0.0), (10.0, 20.0, 0.0)] {
            let (glyphs, left) = offset_columns(height, lead, offset, 8);
            let n = glyphs.len();
            let layout = Layout::of(&text(glyphs));
            assert_eq!(layout.lanes.len(), 2, "{height} {lead} {offset}");
            assert!(before(&layout, 0..left, left..n));
        }
    }

    #[test]
    fn two_columns_with_a_gap_they_share_and_few_rows_below_it_keep_their_gutter() {
        let mut glyphs = Vec::new();
        block(&mut glyphs, 0.0, (0..9).filter(|r| !(4..7).contains(r)));
        let left = glyphs.len();
        block(&mut glyphs, 200.0, (0..9).filter(|r| !(4..7).contains(r)));
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        let side = |i: usize| usize::from(i >= left);
        assert!(layout.lines.iter().all(|l| l.glyphs.iter().all(|&i| side(i) == side(l.glyphs[0]))));
        assert!(before(&layout, 0..left, left..n));
        let top = |r: usize| r * 20..r * 20 + 20;
        assert!(before(&layout, top(0), top(5)) && before(&layout, left + top(0).start..left + top(0).end, left + top(5).start..left + top(5).end));
    }

    #[test]
    fn a_two_sided_row_before_offset_one_sided_rows_counts_as_much_as_after_them() {
        let mut glyphs = Vec::new();
        run(&mut glyphs, 0.0, 0.0, 20, [1.0, 0.0]);
        run(&mut glyphs, 200.0, 0.0, 20, [1.0, 0.0]);
        run(&mut glyphs, 0.0, 12.0, 20, [1.0, 0.0]);
        run(&mut glyphs, 200.0, 18.0, 20, [1.0, 0.0]);
        assert_eq!(Layout::of(&text(glyphs)).lanes.len(), 2);
    }

    #[test]
    fn a_wide_row_over_many_cells_and_many_lines_below_it_lays_out() {
        let mut glyphs = Vec::new();
        for r in 0..3 {
            (0..100).for_each(|c| glyphs.push(glyph("a", c as f32 * 20.0, r as f32 * 12.0, [1.0, 0.0])));
        }
        (3..1000).for_each(|r| glyphs.push(glyph("a", 0.0, r as f32 * 12.0, [1.0, 0.0])));
        let layout = Layout::of(&text(glyphs));
        assert!(layout.lines.len() >= 1000 && layout.order.len() == 1297);
    }

    /// Columns of rows `0..n` at each of `xs`, without the rows `skip` says, of 20 glyphs (or `width` of row and column); the range of
    /// glyphs of each column.
    fn columns_of(
        xs: &[f32],
        n: usize,
        skip: impl Fn(usize, usize) -> bool,
        width: impl Fn(usize, usize) -> usize,
    ) -> (Vec<TextGlyph>, Vec<Range<usize>>) {
        let (mut glyphs, mut ranges) = (Vec::new(), Vec::new());
        for (k, &x) in xs.iter().enumerate() {
            let start = glyphs.len();
            (0..n).filter(|&r| !skip(k, r)).for_each(|r| run(&mut glyphs, x, r as f32 * 12.0, width(k, r), [1.0, 0.0]));
            ranges.push(start..glyphs.len());
        }
        (glyphs, ranges)
    }

    fn column_by_column(layout: &Layout, ranges: &[Range<usize>]) -> bool {
        ranges.windows(2).all(|w| before(layout, w[0].clone(), w[1].clone()))
    }

    #[test]
    fn three_ragged_columns_with_a_blank_row_in_the_middle_one_are_read_column_by_column() {
        let ragged = |k: usize, r: usize| match (k, r) {
            (0, 1 | 7) => 12,
            (0, 8) => 19,
            _ => 20,
        };
        let (mut glyphs, ranges) = columns_of(&[0.0, 150.0, 300.0], 10, |k, r| k == 1 && r == 4, ragged);
        let layout = Layout::of(&text(glyphs.clone()));
        assert_eq!(layout.lanes.len(), 3);
        assert!(column_by_column(&layout, &ranges));
        for g in glyphs[ranges[0].clone()].iter_mut().filter(|g| g.rect[1] > 50.0) {
            let r = [g.rect[0] + 0.3, g.rect[1], g.rect[2] + 0.3, g.rect[3]];
            *g = TextGlyph::new("a", r, [[r[0], r[3]], [r[2], r[3]], [r[2], r[1]], [r[0], r[1]]], [1.0, 0.0]);
        }
        assert!(column_by_column(&Layout::of(&text(glyphs)), &ranges), "the left column's edge moves below the blank row");
    }

    #[test]
    fn a_short_middle_column_keeps_both_gutters() {
        let (glyphs, ranges) = columns_of(&[0.0, 150.0, 300.0], 12, |k, r| k == 1 && r >= 4, |_, _| 20);
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 3);
        assert!(column_by_column(&layout, &ranges));
    }

    #[test]
    fn a_short_heading_over_a_gutter_is_one_line_read_first() {
        let mut glyphs = Vec::new();
        run(&mut glyphs, 160.0, 0.0, 3, [1.0, 0.0]);
        run(&mut glyphs, 394.0, 12.0, 1, [1.0, 0.0]);
        let columns = glyphs.len();
        for x in [0.0, 200.0] {
            block(&mut glyphs, x, 2..7);
        }
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert!((0..3).all(|i| layout.line_of(i) == layout.line_of(0)));
        assert!(before(&layout, 0..3, columns..n));
        assert!(before(&layout, columns..columns + 100, columns + 100..n), "the columns are still read one after the other");
    }

    #[test]
    fn offset_columns_with_a_figure_gap_they_share_are_read_column_by_column() {
        let mut glyphs = Vec::new();
        let rows = || (0..14).filter(|r| !(5..9).contains(r));
        rows().for_each(|r| run(&mut glyphs, 0.0, r as f32 * 16.0, 20, [1.0, 0.0]));
        let left = glyphs.len();
        rows().for_each(|r| run(&mut glyphs, 200.0, r as f32 * 16.0 + 8.0, 20, [1.0, 0.0]));
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert_eq!(layout.lanes.len(), 2);
        assert!(before(&layout, 0..left, left..n));
    }

    #[test]
    fn a_figure_in_the_left_column_does_not_end_it() {
        let (glyphs, ranges) = columns_of(&[0.0, 200.0], 14, |k, r| k == 0 && (3..9).contains(&r), |_, _| 20);
        let layout = Layout::of(&text(glyphs));
        assert!(column_by_column(&layout, &ranges));
    }

    #[test]
    fn a_display_of_two_lines_between_two_paragraphs_is_not_a_column() {
        let mut glyphs = Vec::new();
        for (r, (x, count)) in [(0.0, 20), (0.0, 16), (150.0, 16), (150.0, 16), (0.0, 20), (0.0, 20)].into_iter().enumerate() {
            run(&mut glyphs, x, r as f32 * 12.0, count, [1.0, 0.0]);
        }
        assert!(reads_top_to_bottom(&Layout::of(&text(glyphs))));
    }

    #[test]
    fn a_running_head_with_ink_on_both_sides_of_the_gutter_is_read_before_the_columns() {
        let mut glyphs = Vec::new();
        run(&mut glyphs, 0.0, -30.0, 30, [1.0, 0.0]);
        run(&mut glyphs, 330.0, -30.0, 13, [1.0, 0.0]);
        let head = glyphs.len();
        block(&mut glyphs, 0.0, 0..10);
        let left = glyphs.len();
        block(&mut glyphs, 200.0, 0..10);
        let n = glyphs.len();
        let layout = Layout::of(&text(glyphs));
        assert!(before(&layout, 0..head, head..n) && before(&layout, head..left, left..n));
    }

    #[test]
    fn glyphs_with_no_width_far_across_the_page_lay_out() {
        let (mut glyphs, _) = columns_of(&[0.0, 200.0], 2, |_, _| false, |_, _| 20);
        for y in [100.0, 112.0] {
            let r = [40000.0, y, 40000.0, y + 8.0];
            glyphs.push(TextGlyph::new("a", r, [[r[0], r[3]], [r[2], r[3]], [r[2], r[1]], [r[0], r[1]]], [1.0, 0.0]));
        }
        let n = glyphs.len();
        assert_eq!(Layout::of(&text(glyphs)).order.len(), n);
    }

    #[test]
    fn gutters_read_in_opposite_directions_still_keep_a_column_whole() {
        let parts: Vec<Part> = (0..4)
            .flat_map(|row| (0..3).map(move |seg| (row, seg)))
            .map(|(row, seg)| Part {
                row,
                seg,
                glyphs: Vec::new(),
                rect: [seg as f32 * 100.0, row as f32 * 12.0, seg as f32 * 100.0 + 80.0, row as f32 * 12.0 + 8.0],
            })
            .collect();
        let order = order(&parts, &[vec![0, 1], vec![0, 1], vec![0, 1], vec![0, 1]], &[false, true]);
        assert_eq!(order.len(), parts.len());
        assert!(order[..4].iter().all(|&p| parts[p].seg == parts[order[0]].seg), "one column is read whole before the others");
    }

    /// Asserts that no line holds glyphs of both `left` and `right`, and that they are in different lanes.
    fn assert_apart(layout: &Layout, left: Range<usize>, right: Range<usize>) {
        let holds = |line: &Line, side: &Range<usize>| line.glyphs.iter().any(|g| side.contains(g));
        assert!(layout.lines.iter().all(|l| !(holds(l, &left) && holds(l, &right))), "a line joins the two sides");
        assert_ne!(lane_of(layout, left.start), lane_of(layout, right.start));
    }

    /// `rows` lines of 25 glyphs, the body that the tests below put something beside.
    fn body(rows: usize) -> Vec<TextGlyph> {
        let mut out = Vec::new();
        (0..rows).for_each(|r| run(&mut out, 0.0, r as f32 * 12.0, 25, [1.0, 0.0]));
        out
    }

    #[test]
    fn a_margin_note_beside_the_body_across_a_narrow_gutter_is_a_lane() {
        let mut glyphs = body(12);
        let left = glyphs.len();
        (0..6).for_each(|r| run(&mut glyphs, 160.0, r as f32 * 12.0, 14, [1.0, 0.0]));
        let n = glyphs.len();
        assert_apart(&Layout::of(&text(glyphs)), 0..left, left..n);
    }

    #[test]
    fn a_margin_with_figure_labels_among_its_notes_is_a_lane() {
        let mut glyphs = body(12);
        let left = glyphs.len();
        (0..6).for_each(|r| run(&mut glyphs, 160.0, r as f32 * 12.0, 14, [1.0, 0.0]));
        for r in 6..12 {
            run(&mut glyphs, 170.0, r as f32 * 12.0, 1, [1.0, 0.0]);
            run(&mut glyphs, 210.0, r as f32 * 12.0, 1, [1.0, 0.0]);
        }
        let n = glyphs.len();
        assert_apart(&Layout::of(&text(glyphs)), 0..left, left..n);
    }

    #[test]
    fn a_page_of_two_columns_of_items_in_two_columns_keeps_its_halves_apart() {
        let mut glyphs = Vec::new();
        for r in 0..6 {
            for x in [0.0, 70.0] {
                run(&mut glyphs, x, r as f32 * 12.0, 5, [1.0, 0.0]);
            }
        }
        (6..12).for_each(|r| run(&mut glyphs, 0.0, r as f32 * 12.0, 16, [1.0, 0.0]));
        let left = glyphs.len();
        for r in 0..12 {
            let icon = r % 3 == 0;
            if icon {
                run(&mut glyphs, 160.0, r as f32 * 12.0, 1, [1.0, 0.0]);
            }
            run(&mut glyphs, if icon { 180.0 } else { 166.0 }, r as f32 * 12.0, 25, [1.0, 0.0]);
        }
        let n = glyphs.len();
        assert_apart(&Layout::of(&text(glyphs)), 0..left, left..n);
    }

    #[test]
    fn a_paragraph_beside_a_figure_of_short_labels_is_a_lane() {
        let mut glyphs = body(12);
        let left = glyphs.len();
        for (r, count) in [14, 14, 14, 14, 12, 12, 12, 12, 4, 4, 4, 4].into_iter().enumerate() {
            run(&mut glyphs, 170.0, r as f32 * 12.0, count, [1.0, 0.0]);
        }
        let n = glyphs.len();
        assert_apart(&Layout::of(&text(glyphs)), 0..left, left..n);
    }

    /// Rows of the left text (33 glyphs wide) and of the right text, with `marks` of them (the glyphs of a mark, its x) between.
    fn text_with_marks(rows: usize, every: usize, mark: (usize, f32)) -> (Vec<TextGlyph>, usize, usize) {
        let mut glyphs = Vec::new();
        (0..rows).for_each(|r| run(&mut glyphs, 0.0, r as f32 * 12.0, 33, [1.0, 0.0]));
        let left = glyphs.len();
        for r in 0..rows {
            if r % every == 0 {
                run(&mut glyphs, mark.1, r as f32 * 12.0, mark.0, [1.0, 0.0]);
            }
        }
        let marks = glyphs.len();
        (0..rows).for_each(|r| run(&mut glyphs, 234.0, r as f32 * 12.0, 33, [1.0, 0.0]));
        (glyphs, left, marks)
    }

    #[test]
    fn line_numbers_between_two_columns_keep_them_apart() {
        let (glyphs, left, marks) = text_with_marks(30, 5, (2, 212.0));
        let n = glyphs.len();
        assert_apart(&Layout::of(&text(glyphs)), 0..left, marks..n);
    }

    #[test]
    fn bullets_hung_between_two_columns_keep_them_apart() {
        let (glyphs, left, marks) = text_with_marks(30, 3, (1, 218.0));
        let n = glyphs.len();
        assert_apart(&Layout::of(&text(glyphs)), 0..left, marks..n);
    }

    #[test]
    fn a_header_spanning_the_number_columns_of_a_table_does_not_split_it() {
        let mut glyphs = Vec::new();
        run(&mut glyphs, 130.0, 0.0, 29, [1.0, 0.0]);
        for r in 1..9 {
            run(&mut glyphs, 2.0, r as f32 * 12.0, 18, [1.0, 0.0]);
            [130.0, 180.0, 230.0, 280.0].into_iter().for_each(|x| run(&mut glyphs, x, r as f32 * 12.0, 4, [1.0, 0.0]));
        }
        assert_eq!(Layout::of(&text(glyphs)).lanes.len(), 1);
    }

    #[test]
    fn a_listing_with_ragged_code_and_trailing_comments_is_not_two_columns() {
        let mut glyphs = Vec::new();
        for (r, count) in [15, 5, 20, 1, 10, 1, 17, 4].into_iter().enumerate() {
            run(&mut glyphs, 0.0, r as f32 * 12.0, count, [1.0, 0.0]);
            run(&mut glyphs, 220.0, r as f32 * 12.0, 14, [1.0, 0.0]);
        }
        assert_eq!(Layout::of(&text(glyphs)).lanes.len(), 1);
    }

    #[test]
    fn a_single_spaced_table_of_ragged_cells_is_not_two_columns() {
        let mut glyphs = Vec::new();
        for (r, count) in [5, 7, 15, 17, 4, 5, 16].into_iter().enumerate() {
            run(&mut glyphs, 0.0, r as f32 * 12.0, count, [1.0, 0.0]);
            run(&mut glyphs, 200.0, r as f32 * 12.0, 25, [1.0, 0.0]);
        }
        assert_eq!(Layout::of(&text(glyphs)).lanes.len(), 1);
    }
}
