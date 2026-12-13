//! Visual mode: moving a caret over the page text and the selection it makes, without a window.

use std::sync::Arc;

use crate::text::PageText;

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

fn y_centre(text: &PageText, i: usize) -> f32 {
    text.glyphs.get(i).map_or(0.0, |g| (g.rect[1] + g.rect[3]) / 2.0)
}

/// The glyph of `first..=last` whose centre is nearest to `x`.
fn nearest(text: &PageText, (first, last): (usize, usize), x: f32) -> usize {
    (first..=last).min_by(|&a, &b| (x_centre(text, a) - x).abs().total_cmp(&(x_centre(text, b) - x).abs())).unwrap_or(first)
}

/// The caret moved on the first page after (or before) `page` that has a word, picking a word with `pick` from the words in the
/// order the caret goes over them.
fn word_on_other_page(
    texts: &Texts,
    cache: &mut Cache,
    page: usize,
    forward: bool,
    pick: impl Fn(&[(usize, usize)]) -> Option<usize>,
) -> Option<Pos> {
    pages_from(texts, page, forward).into_iter().find_map(|p| {
        let mut all = words(loaded(texts, p)?);
        let pg = cache.walk(texts, p)?;
        let rank = |g: usize| pg.at(g).and_then(|r| Some((r, pg.row(r)?.iter().position(|&x| x >= g)?)));
        all.sort_by_key(|w| rank(w.0));
        Some((p, pick(&all)?))
    })
}

/// What the steps of the caret keep: the rows of the pages it has been on (see `select::Pages`).
pub type Cache = crate::select::Pages;

/// The glyph one step right (or left) of glyph `i` on page `page`: the next glyph along its row, left to right; at its end, the first
/// (last) glyph of the next (previous) row. The rows are in reading order, each one the glyphs level with each other (see
/// `select::Page`), so a walk passes every glyph once. `None` at the end of the page.
fn visual_step(cache: &mut Cache, texts: &Texts, page: usize, i: usize, forward: bool) -> Option<usize> {
    let pg = cache.walk(texts, page)?;
    let at = pg.at(i).unwrap_or(0);
    let row = pg.row(at).map_or(&[][..], Vec::as_slice);
    let place = row.iter().position(|&g| g == i);
    let next = match (place, forward) {
        (Some(p), true) => row.get(p + 1).copied(),
        (Some(p), false) => p.checked_sub(1).and_then(|p| row.get(p)).copied(),
        // A blank: the first glyph after it on its row.
        (None, true) => row.iter().copied().find(|&g| g > i),
        (None, false) => row.iter().copied().rev().find(|&g| g < i),
    };
    if next.is_some() {
        return next;
    }
    let row = if forward { pg.row(at + 1) } else { at.checked_sub(1).and_then(|r| pg.row(r)) };
    if forward { row?.first().copied() } else { row?.last().copied() }
}

fn horizontal(texts: &Texts, (page, i): Pos, forward: bool, cache: &mut Cache) -> Pos {
    if let Some(g) = visual_step(cache, texts, page, i, forward) {
        return (page, g);
    }
    // On to the first (last) glyph the caret goes over on the next (previous) page that has text.
    let entered = pages_from(texts, page, forward).first().and_then(|&p| {
        let pg = cache.walk(texts, p)?;
        let row = if forward { pg.row(0) } else { pg.rows().checked_sub(1).and_then(|r| pg.row(r)) };
        let glyph = row.and_then(|row| if forward { row.first() } else { row.last() });
        // A page of blanks has no row: its first (last) glyph.
        Some((p, glyph.copied().unwrap_or(if forward { 0 } else { loaded(texts, p)?.glyphs.len() - 1 })))
    });
    entered.unwrap_or((page, i))
}

/// `vertical_raw`, and `k` that undoes `j`: `k` goes to the line, of those `vertical_raw` finds and of the previous row `l` walks, that
/// `j` goes down to the caret's line from (a label that sits between the rows of its group: `j` leaves it for the next row `l` walks),
/// the one nearest the column `x`; with none, where `vertical_raw` goes.
fn vertical(texts: &Texts, at: Pos, text: &PageText, down: bool, x: f32, cache: &mut Cache) -> Pos {
    let to = vertical_raw(texts, at, text, down, x, cache);
    if to.0 != at.0 {
        return to;
    }
    let to = walk_next(texts, at, text, to, down, x, cache).unwrap_or(to);
    if down {
        return to;
    }
    up_from_where_down_comes(texts, at, text, to, x, cache).unwrap_or(to)
}

/// The glyph of row `row` of the page's walk that `j` or `k` goes to: of those level with its first (last, going up) line, the
/// nearest the column `x`.
fn on_row(pg: &crate::select::Walk, text: &PageText, row: usize, down: bool, x: f32) -> Option<usize> {
    let glyphs = pg.row(row)?;
    let lines = &pg.page.lines;
    let line = lines[crate::select::line_of(lines, if down { *glyphs.first()? } else { *glyphs.last()? })?];
    let level = |g: &&usize| crate::select::line_of(lines, **g).is_some_and(|k| crate::select::same_row(&lines[k].rect, &line.rect));
    glyphs.iter().filter(level).min_by(|&&a, &&b| (x_centre(text, a) - x).abs().total_cmp(&(x_centre(text, b) - x).abs())).copied()
}

/// `to`, unless it passes over rows `l` walks, a label among them (or `at` is on one): then the next row. A label of a group of rows
/// stands level with later rows than the ones the page has next to it, and `j` and `k` reach it, and go on from it, as `l` does.
fn walk_next(texts: &Texts, (page, i): Pos, text: &PageText, to: Pos, down: bool, x: f32, cache: &mut Cache) -> Option<Pos> {
    let pg = cache.walk(texts, page)?;
    let (here, there) = (pg.at(i)?, pg.at(to.1)?);
    let next = if down { here.checked_add(1)? } else { here.checked_sub(1)? };
    let passed = if down { next..there } else { there + 1..next + 1 };
    // Down a column of a table, a label is passed when it stands between the two on the page, not when it is read between them and
    // stands somewhere else: the walk reads a table's cells out of their order on the page.
    let (from_y, to_y) = (y_centre(text, i), y_centre(text, to.1));
    let column =
        crate::select::line_of(&pg.page.lines, i).zip(crate::select::line_of(&pg.page.lines, to.1)).is_some_and(|(a, b)| pg.page.in_one_column(a, b));
    let between = |w: usize| {
        let g = pg.row(w).and_then(|row| row.first()).copied();
        // One on the row of where the step goes is no more passed than the other cells of that row.
        let level = g.is_some_and(|g| [i, to.1].iter().any(|&e| crate::select::same_row(&text.glyphs[g].rect, &text.glyphs[e].rect)));
        !column || g.is_some_and(|g| !level && y_centre(text, g) > from_y.min(to_y) && y_centre(text, g) < from_y.max(to_y))
    };
    if passed.is_empty() || !(pg.is_label(here) || passed.into_iter().any(|w| pg.is_label(w) && between(w))) {
        return None;
    }
    let g = on_row(&pg, text, next, down, x)?;
    // A row of cells, read after a label and standing above it, would take `j` back to where it has been, round a table's column.
    let back = if down { y_centre(text, g) <= from_y } else { y_centre(text, g) >= from_y };
    let cells = crate::select::line_of(&pg.page.lines, g).is_some_and(|k| pg.page.lines[k].gaps > 0);
    (!(back && cells)).then_some((page, g))
}

fn up_from_where_down_comes(texts: &Texts, (page, i): Pos, text: &PageText, to: Pos, x: f32, cache: &mut Cache) -> Option<Pos> {
    let pg = cache.walk(texts, page)?;
    let here = crate::select::line_of(&pg.page.lines, i)?;
    let previous = pg.row(pg.at(i)?.checked_sub(1)?)?;
    let mut comes_back = |g: usize| {
        let down = vertical_raw(texts, (page, g), text, true, x, cache);
        down.0 == page && crate::select::line_of(&pg.page.lines, down.1) == Some(here)
    };
    let mut lines: Vec<usize> = previous.iter().filter_map(|&g| crate::select::line_of(&pg.page.lines, g)).collect();
    lines.dedup();
    let heads = lines.into_iter().map(|k| nearest(text, (pg.page.lines[k].first, pg.page.lines[k].last), x));
    let mut best: Option<usize> = None;
    for g in std::iter::once(to.1).chain(heads) {
        let nearer = best.is_none_or(|b| (x_centre(text, g) - x).abs() < (x_centre(text, b) - x).abs());
        if nearer && comes_back(g) {
            best = Some(g);
        }
    }
    best.map(|g| (page, g))
}

/// Whether the walk, from its row `c`, goes on in another column before it reaches line `to`, the one under (over) line `from`:
/// its next (previous) row stands across a gutter of the page from `from` and wholly above (below) it, at the head (foot) of the next
/// (previous) column; or across a gutter from `to`, and either not past it, as the first column under a heading across the page
/// is beside the second, or on the side of `from`, the caret's column.
fn turns_column(pg: &crate::select::Walk, c: usize, down: bool, from: usize, to: usize) -> bool {
    let lines = &pg.page.lines;
    let row = if down { c.checked_add(1) } else { c.checked_sub(1) }.and_then(|r| pg.row(r));
    let glyph = row.and_then(|row| if down { row.first() } else { row.last() });
    let Some(k) = glyph.and_then(|&g| crate::select::line_of(lines, g)) else { return false };
    let (next, here, there) = (lines[k].rect, lines[from].rect, lines[to].rect);
    let turns = if down { next[3] <= here[1] } else { next[1] >= here[3] };
    let level = if down { next[1] < there[3] } else { next[3] > there[1] };
    (turns && pg.page.across_gutter(from, k)) || ((level || pg.page.across_gutter(from, to)) && pg.page.across_gutter(k, to))
}

/// Down or up to the nearest line of the page under or over the caret's line (see `select::line_beside`) that `l` passes after
/// (`h`: before) the caret's, or, within a column of a table, any such line; with none, to the next or previous row `l` walks, which
/// carries on into the next block or column, then the next page. Outside a table's column `j` only ever goes forward in the order
/// `l` walks, and never round in a loop.
fn vertical_raw(texts: &Texts, (page, i): Pos, text: &PageText, down: bool, x: f32, cache: &mut Cache) -> Pos {
    if let Some(pg) = cache.walk(texts, page) {
        // A blank is in no row, and the walk counts it in the row before it: on a line of its own, it is in that line's row.
        let blank = text.glyphs[i].text.trim().is_empty();
        let own = crate::select::line_of(&pg.page.lines, i).map(|k| pg.page.lines[k]).and_then(|l| (l.first..=l.last).filter_map(|g| pg.at(g)).max());
        let cur = own.filter(|_| blank).or_else(|| pg.at(i));
        let ahead = |g: usize| match (pg.at(g), cur) {
            (Some(s), Some(c)) => {
                if down {
                    s >= c
                } else {
                    s <= c
                }
            }
            _ => true,
        };
        // Over the seam of a float and its paragraph, the walk goes to the next row, and not to what is below on the page.
        let seam = cur.is_some_and(|c| pg.crosses_seam(c, down));
        let from = crate::select::line_of(&pg.page.lines, i).filter(|_| !seam);
        // Behind in the walk is as good within a column of a table, which the walk does not read from top to bottom.
        let reachable = |k: usize| {
            let l = pg.page.lines[k];
            ahead(nearest(text, (l.first, l.last), x)) || from.is_some_and(|f| pg.page.in_one_column(f, k))
        };
        let beside = from.and_then(|f| pg.page.line_beside(f, down, x, &reachable).map(|k| (f, k)));
        // Past the foot (head) of a column, or under (over) a line across the page, the line under (over) it may be read after the
        // whole of another column: the walk's next row, in that column, comes first.
        let turn = beside.zip(cur).is_some_and(|((f, k), c)| {
            let line = pg.page.lines[k];
            let skips = pg.at(nearest(text, (line.first, line.last), x)).is_some_and(|n| if down { n > c + 1 } else { n + 1 < c });
            skips && !pg.page.in_one_column(f, k) && turns_column(&pg, c, down, f, k)
        });
        if let Some((_, next)) = beside.filter(|_| !turn) {
            let line = pg.page.lines[next];
            return (page, nearest(text, (line.first, line.last), x));
        }
        let row = cur.and_then(|c| if down { c.checked_add(1) } else { c.checked_sub(1) }).and_then(|r| pg.row(r));
        if let Some(&first) = row.and_then(|row| if down { row.first() } else { row.last() }) {
            // The glyph nearest the column on the row's first (last) line.
            let line = crate::select::line_of(&pg.page.lines, first).map(|k| pg.page.lines[k]);
            let on_line = |g: &&usize| {
                line.is_none_or(|l| {
                    crate::select::line_of(&pg.page.lines, **g).is_some_and(|k| crate::select::same_row(&pg.page.lines[k].rect, &l.rect))
                })
            };
            let best =
                row.into_iter().flatten().filter(on_line).min_by(|&&a, &&b| (x_centre(text, a) - x).abs().total_cmp(&(x_centre(text, b) - x).abs()));
            return (page, best.copied().unwrap_or(first));
        }
    }
    // On to the first (last) row `l` walks on the next (previous) page, at the glyph nearest the column.
    for p in pages_from(texts, page, down).into_iter().take(1) {
        let Some(other) = loaded(texts, p) else { continue };
        if let Some(pg) = cache.walk(texts, p) {
            let row = if down { pg.row(0) } else { pg.rows().checked_sub(1).and_then(|r| pg.row(r)) };
            let line = row.and_then(|r| r.first()).and_then(|&g| crate::select::line_of(&pg.page.lines, g)).map(|k| pg.page.lines[k]);
            let on_line = |g: &&usize| {
                line.is_none_or(|l| {
                    crate::select::line_of(&pg.page.lines, **g).is_some_and(|k| crate::select::same_row(&pg.page.lines[k].rect, &l.rect))
                })
            };
            let best = row
                .into_iter()
                .flatten()
                .filter(on_line)
                .min_by(|&&a, &&b| (x_centre(other, a) - x).abs().total_cmp(&(x_centre(other, b) - x).abs()));
            if let Some(&g) = best {
                return (p, g);
            }
        }
        let edge = if down { 0 } else { other.glyphs.len() - 1 };
        if let Some(l) = other.line_at(edge) {
            return (p, nearest(other, l, x));
        }
    }
    (page, i)
}

/// Walks from glyph `i` as `h` or `l` does until `stop` holds of the glyph, which is not `i`. `None` at the end of the page.
fn walk_to(cache: &mut Cache, texts: &Texts, page: usize, text: &PageText, i: usize, forward: bool, stop: impl Fn(usize) -> bool) -> Option<usize> {
    let mut at = i;
    // One step goes to another glyph, so the walk passes each glyph at most once; the bound is for a page that is not what it claims.
    for _ in 0..text.glyphs.len() {
        let next = visual_step(cache, texts, page, at, forward).filter(|&g| g != at)?;
        if stop(next) {
            return Some(next);
        }
        at = next;
    }
    None
}

/// `w`, `b` and `e`: to the start of the next word, the start of this or the previous one, or the end of this or the next one, going
/// the way `l` and `h` go.
fn word_motion(texts: &Texts, (page, i): Pos, text: &PageText, motion: Motion, cache: &mut Cache) -> Pos {
    let all = words(text);
    let found = match motion {
        Motion::WordForward => walk_to(cache, texts, page, text, i, true, |g| all.iter().any(|w| w.0 == g)),
        Motion::WordEnd => walk_to(cache, texts, page, text, i, true, |g| all.iter().any(|w| w.1 == g)),
        _ => walk_to(cache, texts, page, text, i, false, |g| all.iter().any(|w| w.0 == g)),
    };
    if let Some(g) = found {
        return (page, g);
    }
    let other = match motion {
        Motion::WordForward => word_on_other_page(texts, cache, page, true, |w| w.first().map(|w| w.0)),
        Motion::WordEnd => word_on_other_page(texts, cache, page, true, |w| w.first().map(|w| w.1)),
        _ => word_on_other_page(texts, cache, page, false, |w| w.last().map(|w| w.0)),
    };
    other.unwrap_or((page, i))
}

/// The row of the page the glyph at `at` is in, in the order the caret goes over it.
fn row_of(cache: &mut Cache, texts: &Texts, (page, i): Pos) -> Option<Vec<usize>> {
    let pg = cache.walk(texts, page)?;
    pg.row(pg.at(i).unwrap_or(0)).cloned()
}

/// Moves the caret one step. Returns the new position and the column (`goal_x`) up and down aim for: they keep it, taking it from the
/// caret when it is `None`, and every other motion forgets it. Motions cross pages that have text; with nowhere to go the caret stays.
#[cfg(test)]
pub fn step(texts: &Texts, at: Pos, motion: Motion, goal_x: Option<f32>) -> (Pos, Option<f32>) {
    step_cached(texts, at, motion, goal_x, &mut Cache::default())
}

fn step_cached(texts: &Texts, at: Pos, motion: Motion, goal_x: Option<f32>, cache: &mut Cache) -> (Pos, Option<f32>) {
    let Some(text) = loaded(texts, at.0) else { return (at, None) };
    let at = (at.0, at.1.min(text.glyphs.len() - 1));
    let to = match motion {
        Motion::Left => horizontal(texts, at, false, cache),
        Motion::Right => horizontal(texts, at, true, cache),
        Motion::Down | Motion::Up => {
            let x = goal_x.unwrap_or_else(|| x_centre(text, at.1));
            return (vertical(texts, at, text, motion == Motion::Down, x, cache), Some(x));
        }
        Motion::WordForward | Motion::WordBack | Motion::WordEnd => word_motion(texts, at, text, motion, cache),
        Motion::LineStart => (at.0, row_of(cache, texts, at).and_then(|row| row.first().copied()).unwrap_or(at.1)),
        Motion::LineEnd => (at.0, row_of(cache, texts, at).and_then(|row| row.last().copied()).unwrap_or(at.1)),
    };
    (to, None)
}

/// Where the caret goes to take in the word `first..=last` of `page`: its end if the word is after `anchor`, else its start.
pub fn caret_for_word(anchor: Pos, page: usize, first: usize, last: usize) -> Pos {
    if (page, first) >= anchor { (page, last) } else { (page, first) }
}

/// `step` applied `count` times (0 counts as 1, at most `MAX_COUNT`), stopping when a step leaves the caret where it was.
/// `origin` is the glyph the selection began at, which decides what the caret passes first beside a figure (see `Page::flip_of`).
pub fn step_n(texts: &Texts, at: Pos, motion: Motion, goal_x: Option<f32>, count: u32, origin: Option<Pos>, cache: &mut Cache) -> (Pos, Option<f32>) {
    cache.origin = origin;
    let mut now = (at, goal_x);
    for _ in 0..count.clamp(1, MAX_COUNT) {
        let next = step_cached(texts, now.0, motion, now.1, cache);
        let stuck = next.0 == now.0;
        now = next;
        if stuck {
            break;
        }
    }
    cache.origin = None;
    now
}

/// The glyphs a run of ups and downs left, each with the step that left it, latest last: a step the other way goes back to the glyph the
/// last one left, so `j` then `k` always returns, also where the lines below are not the lines above the way back. Any other motion,
/// or the caret set by other means, forgets it.
pub type Trail = Vec<(Motion, Pos)>;

/// `step_n` for the caret `(position, goal_x)`, keeping `trail`: up and down retrace the steps the other way it holds before they move
/// on, and other motions clear it.
pub fn step_retracing(
    texts: &Texts,
    (at, goal_x): (Pos, Option<f32>),
    motion: Motion,
    count: u32,
    origin: Option<Pos>,
    cache: &mut Cache,
    trail: &mut Trail,
) -> (Pos, Option<f32>) {
    let back = match motion {
        Motion::Down => Motion::Up,
        Motion::Up => Motion::Down,
        _ => {
            trail.clear();
            return step_n(texts, at, motion, goal_x, count, origin, cache);
        }
    };
    let mut now = (at, goal_x);
    for _ in 0..count.clamp(1, MAX_COUNT) {
        if let Some(&(step, left)) = trail.last()
            && step == back
        {
            trail.pop();
            now.0 = left;
            continue;
        }
        let next = step_n(texts, now.0, motion, now.1, 1, origin, cache);
        if next.0 == now.0 {
            break;
        }
        trail.push((motion, now.0));
        now = next;
    }
    now
}

/// The selection between `anchor` and `caret`, inclusive; when `linewise`, the whole lines of both ends, and on one page the whole
/// rows.
pub fn selection(texts: &Texts, anchor: Pos, caret: Pos, linewise: bool) -> Selection {
    let mut sel = Selection::new(anchor, caret);
    sel.linewise = linewise;
    if linewise {
        // The lines as the rows are made of them: text beside other text (a caption by a paragraph) the text gives as one line is two.
        let widen = |at: &mut (usize, usize), end: bool| {
            let Some(text) = loaded(texts, at.0) else { return };
            let lines = crate::select::lines(text);
            if let Some(l) = crate::select::line_of(&lines, at.1).map(|k| lines[k]) {
                at.1 = if end { l.last } else { l.first };
            }
        };
        widen(&mut sel.start, false);
        widen(&mut sel.end, true);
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
    use crate::text::TextGlyph;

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
        Some(Arc::new(PageText { glyphs, line_of, space_before }))
    }

    /// A page from pieces of text at (x, y), glyphs 6 wide and 8 high.
    fn placed(pieces: &[(&str, f32, f32)]) -> Option<Arc<PageText>> {
        placed_high(pieces, 8.0)
    }

    /// `placed` with glyphs `high` tall.
    fn placed_high(pieces: &[(&str, f32, f32)], high: f32) -> Option<Arc<PageText>> {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, (s, x, y)) in pieces.iter().enumerate() {
            for (c, ch) in s.chars().enumerate() {
                let x = x + c as f32 * 6.0;
                glyphs.push(TextGlyph::new(
                    ch.to_string(),
                    [x, *y, x + 6.0, y + high],
                    [[x, *y], [x + 6.0, *y], [x + 6.0, y + high], [x, y + high]],
                    [1.0, 0.0],
                ));
                line_of.push(n as u32);
                space_before.push(c > 0 && s.chars().nth(c - 1) == Some(' '));
            }
        }
        Some(Arc::new(PageText { glyphs, line_of, space_before }))
    }

    /// A page from rows of cells: each row is one line of the text layer, its cells at (text, x), glyphs 6 wide and 8 high, at `y`.
    fn lined(rows: &[(f32, &[(&str, f32)])]) -> Option<Arc<PageText>> {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, (y, cells)) in rows.iter().enumerate() {
            for (s, x) in cells.iter() {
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
        }
        Some(Arc::new(PageText { glyphs, line_of, space_before }))
    }

    /// The glyph of `rows` (see `lined`) at the start of the cell `cell` of the row at `y`, and the page.
    fn cell_at(rows: &[(f32, &[(&str, f32)])], y: f32, cell: usize) -> (Vec<Option<Arc<PageText>>>, usize) {
        let texts = vec![lined(rows)];
        let text = texts[0].as_deref().unwrap();
        let first = text.glyphs.iter().position(|g| g.rect[1] == y).unwrap();
        let mut at = first;
        for _ in 0..cell {
            at = (at..text.glyphs.len()).find(|&g| text.glyphs[g].rect[1] == y && text.glyphs[g].rect[0] > text.glyphs[at].rect[2] + 20.0).unwrap();
        }
        (texts, at)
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

    #[test]
    fn j_at_the_foot_of_a_column_goes_to_the_head_of_the_next_and_k_comes_back() {
        let texts = [two_columns_over_a_footer()];
        let text = texts[0].as_deref().unwrap();
        // The first glyph of the left column's last line.
        let foot = (0..text.glyphs.len()).find(|&g| text.glyphs[g].rect[0] < 280.0 && text.glyphs[g].rect[1] == 40.0 + 7.0 * 12.0).unwrap();
        let (to, x) = step(&texts, (0, foot), Motion::Down, None);
        let top = text.glyphs[to.1].rect;
        assert!(top[0] > 280.0 && top[1] < text.glyphs[foot].rect[1], "j went to the head of the right column, not past it: {top:?}");
        let (back, _) = step(&texts, to, Motion::Up, x);
        assert_eq!(text.glyphs[back.1].rect[1], text.glyphs[foot].rect[1], "k went back to the foot of the left column");
    }

    #[test]
    fn j_from_a_heading_over_two_columns_goes_to_the_head_of_the_first_whatever_the_column_it_aims_for() {
        let texts = [two_columns_over_a_footer()];
        let text = texts[0].as_deref().unwrap();
        let heading = (0..text.glyphs.len()).find(|&g| text.glyphs[g].rect[1] == 26.0 && text.glyphs[g].rect[0] > 300.0).unwrap();
        let (to, _) = step(&texts, (0, heading), Motion::Down, None);
        let top = text.glyphs[to.1].rect;
        assert!(top[0] < 280.0 && top[1] == 40.0, "j went to the head of the left column, read first, not the right one: {top:?}");
    }

    #[test]
    fn j_from_a_blank_that_starts_a_line_goes_on_down_its_column() {
        // A blank is counted in the row before it: at the start of a line, the walk puts it at the end of the line above.
        for column in [40.0, 300.0] {
            let words = "the walk reads this column to its foot";
            let mut pieces: Vec<(&str, f32, f32)> = Vec::new();
            for x in [40.0, 300.0] {
                pieces.extend((0..8).map(|n| (if x == column && n == 7 { " the walk reads this column" } else { words }, x, 40.0 + n as f32 * 12.0)));
            }
            pieces.push(("a footer that runs across the whole width of the page below both of the columns", 40.0, 40.0 + 7.0 * 12.0 + 14.0));
            let texts = [placed(&pieces)];
            let text = texts[0].as_deref().unwrap();
            let blank = (0..text.glyphs.len()).find(|&g| text.glyphs[g].rect[0] == column && text.glyphs[g].rect[1] == 40.0 + 7.0 * 12.0).unwrap();
            let (to, _) = step(&texts, (0, blank), Motion::Down, None);
            let below = text.glyphs[to.1].rect;
            let next = if column < 280.0 { below[0] > 280.0 && below[1] < 40.0 + 7.0 * 12.0 } else { below[1] > 40.0 + 7.0 * 12.0 };
            assert!(next, "j from the blank in the column at {column} went to the next line read, not elsewhere: {below:?}");
        }
    }

    #[test]
    fn j_aiming_at_the_next_column_from_a_gap_in_its_own_goes_on_down_its_own() {
        // The left column has a gap under its fifth line, so the right column's next line is nearer below it than its own.
        let words = "the walk reads this column to its foot";
        let mut pieces: Vec<(&str, f32, f32)> = Vec::new();
        pieces.extend((0..10).map(|n| (words, 40.0, 40.0 + n as f32 * 12.0 + if n > 4 { 8.0 } else { 0.0 })));
        pieces.extend((0..10).map(|n| (words, 300.0, 40.0 + n as f32 * 12.0)));
        let texts = [placed(&pieces)];
        let text = texts[0].as_deref().unwrap();
        let start = (0..text.glyphs.len()).find(|&g| text.glyphs[g].rect[0] < 280.0 && text.glyphs[g].rect[1] == 88.0).unwrap();
        let (to, _) = step(&texts, (0, start), Motion::Down, Some(400.0));
        let rect = text.glyphs[to.1].rect;
        assert!(rect[0] < 280.0 && rect[1] == 108.0, "j went to the next line of the left column, not across: {rect:?}");
    }

    #[test]
    fn j_goes_down_a_column_of_cells_to_a_row_the_walk_reads_before_it() {
        // Each row is one line of cells; the label standing on the second row is read before the row above it.
        let rows: Vec<(f32, &[(&str, f32)])> = vec![
            (84.0, &[("r2", 60.0), ("v2", 200.0)]),
            (64.0, &[("r1", 60.0), ("v1", 200.0)]),
            (48.0, &[("r0", 60.0), ("v0", 200.0)]),
            (104.0, &[("r3", 60.0), ("v3", 200.0)]),
            (60.0, &[("LB", 40.0)]),
            (144.0, &[("r5", 60.0), ("v5", 200.0)]),
            (124.0, &[("r4", 60.0), ("v4", 200.0)]),
        ];
        let (texts, start) = cell_at(&rows, 48.0, 0);
        let text = texts[0].as_deref().unwrap();
        let (to, _) = step(&texts, (0, start), Motion::Down, Some(text.glyphs[start].rect[0]));
        assert_eq!(text.glyphs[to.1].rect[1], 64.0, "j went to the row r1 just below, not past it");
    }

    #[test]
    fn k_goes_up_a_column_of_cells_to_a_row_the_walk_reads_after_it() {
        let rows: Vec<(f32, &[(&str, f32)])> = vec![
            (90.0, &[("LB", 40.0)]),
            (60.0, &[("r1", 60.0), ("v1", 200.0)]),
            (84.0, &[("r2", 60.0), ("v2", 200.0)]),
            (45.0, &[("LB", 0.0)]),
            (48.0, &[("r0", 60.0), ("v0", 200.0)]),
        ];
        let (texts, start) = cell_at(&rows, 60.0, 0);
        let text = texts[0].as_deref().unwrap();
        let (to, _) = step(&texts, (0, start), Motion::Up, Some(text.glyphs[start].rect[0]));
        assert!(text.glyphs[to.1].rect[1] < text.glyphs[start].rect[1], "k stayed or went down");
    }

    #[test]
    fn j_does_not_stop_at_a_label_read_between_the_rows_but_standing_elsewhere() {
        // The label at y 128 is read between row 1 and row 2 but stands below row 2, so j does not stop at it; the one at y 90 is read after.
        let rows: Vec<(f32, &[(&str, f32)])> = vec![
            (44.0, &[("r0", 60.0), ("v0", 200.0)]),
            (60.0, &[("r1", 60.0), ("v1", 200.0)]),
            (128.0, &[("LB", 40.0)]),
            (90.0, &[("LB", 0.0)]),
            (84.0, &[("r2", 60.0), ("v2", 200.0)]),
        ];
        let (texts, start) = cell_at(&rows, 60.0, 0);
        let text = texts[0].as_deref().unwrap();
        let (to, _) = step(&texts, (0, start), Motion::Down, Some(text.glyphs[start].rect[0]));
        assert!(text.glyphs[to.1].text != "L" && text.glyphs[to.1].text != "B", "j stopped at a label that is not between");
    }

    #[test]
    fn j_never_lands_on_a_row_of_cells_above_the_caret() {
        let rows: Vec<(f32, &[(&str, f32)])> = vec![
            (86.0, &[("LB", 40.0)]),
            (68.0, &[("r1", 60.0), ("v1", 200.0)]),
            (80.0, &[("r2", 60.0), ("v2", 200.0)]),
            (40.0, &[("r0", 60.0), ("v0", 200.0)]),
            (100.0, &[("LB", 40.0)]),
        ];
        let (texts, start) = cell_at(&rows, 86.0, 0);
        let text = texts[0].as_deref().unwrap();
        let (to, _) = step(&texts, (0, start), Motion::Down, Some(text.glyphs[start].rect[0]));
        assert!(text.glyphs[to.1].rect[1] >= text.glyphs[start].rect[1], "j went up");
    }

    #[test]
    fn up_goes_back_to_the_line_down_came_from_in_a_table_with_labels_between_its_rows() {
        let formula = "formula with some terms in it..";
        let mut pieces: Vec<(&str, f32, f32)> = vec![("System Origin Formula Accuracy", 0.0, 10.0), ("GAAM", 0.0, 68.0), ("MAAM", 0.0, 190.0)];
        let rows = [(40.0, 2), (80.0, 3), (120.0, 2), (160.0, 3), (200.0, 2), (240.0, 3)];
        pieces.extend(rows.iter().map(|&(y, _)| ("KAN man (n)", 45.0, y)));
        for &(y, lines) in &rows {
            pieces.extend((0..lines).map(|n| (formula, 140.0, y + n as f32 * 8.5)));
        }
        pieces.push(("Table 5: Formulas of two systems", 0.0, 290.0));
        pieces.extend(rows.iter().map(|&(y, _)| ("97.7%", 340.0, y)));
        let texts = vec![placed(&pieces)];
        let text = texts[0].as_deref().unwrap();
        let lines = crate::select::Page::new(text).lines;
        let mut moved = 0;
        for line in 0..lines.len() {
            let Some(first) = (0..text.glyphs.len()).find(|&g| crate::select::line_of(&lines, g) == Some(line)) else { continue };
            let x = text.glyphs[first].rect[0];
            let (down, _) = step(&texts, (0, first), Motion::Down, Some(x));
            if down == (0, first) || down.0 != 0 {
                continue;
            }
            let (back, _) = step(&texts, down, Motion::Up, Some(x));
            moved += 1;
            assert_eq!(crate::select::line_of(&lines, back.1), Some(line), "up from {down:?} does not return to line {line}");
        }
        assert!(moved > 10);
    }

    #[test]
    fn j_and_k_stop_at_a_row_label_between_the_rows_of_a_table_and_k_then_j_returns_to_it() {
        // Table 5 of 2404.19756 (page 28): where each piece of text stands on the page, in the order of the text layer.
        let pieces: Vec<(&str, f32, f32)> = vec![
            ("Sys", 115.2, 75.8),
            ("GAAM", 114.8, 94.5),
            ("Ori", 172.0, 75.8),
            ("The", 171.0, 89.1),
            ("KANau", 166.6, 101.9),
            ("The", 171.0, 115.2),
            ("KANau", 166.6, 128.2),
            ("MobilityEdg", 225.4, 75.8),
            ("αE+2λ−2=0", 225.4, 89.1),
            ("1.52E2+21.06αE+0.66E+3.55α2+0.xxxxx", 226.1, 101.3),
            ("E+exp(p)−λcos", 225.4, 115.4),
            ("13.99sin(0.28sin(0.87λ+2.22)−0xxxxxxxxxx", 225.4, 128.4),
            ("0.13)−8.14)−16.74+43.08exp(−0.xxxxxxxxxx", 225.4, 135.2),
            ("0.63arctan(0.54λ−0", 225.4, 142.9),
            ("KANman(step2", 145.4, 156.5),
            ("4.19(0.28sin(0.97λ+2.17)−0.77axxxxxxxxxx", 225.4, 156.8),
            ("0.35)2−28.93+39.27exp(−0.6(0.2xxxxxxxxxx", 225.4, 164.0),
            ("0.51)+0.83arctan(0.54λ", 225.4, 172.3),
            ("KANman(step3", 145.4, 185.9),
            ("−4.63E−10.25(−0.94sin(0.97λ−6.xxxxxxxxxx", 225.4, 185.3),
            ("11.78sin(0.76p−1.41)+22.49arctxx", 225.4, 193.8),
            ("KANman(step4A)6.92E−6.23(−0.92xxxxxxxxxxxxxxxxxxxxxx", 152.6, 206.0),
            ("12.96cosh2(0.53p+0.", 225.4, 214.1),
            ("KANman(step4B)7.25E−8.81(−0.83xxxxxxxxxxxxxxxxxxxxxx", 152.8, 227.7),
            ("0.86)2+10", 225.4, 235.4),
            ("Table5:Symbolicformulasfortwosxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", 108.0, 251.5),
            ("one", 108.0, 261.4),
            ("Accu", 472.8, 75.8),
            ("99.", 477.2, 89.1),
            ("99.", 477.2, 102.1),
            ("98.", 477.2, 115.4),
            ("97.", 477.2, 128.4),
            ("MAAM", 114.2, 146.9),
            ("97.", 477.2, 156.8),
            ("97.", 477.2, 186.2),
            ("96.", 477.2, 206.8),
            ("95.", 477.2, 228.6),
        ];
        let texts = vec![placed_high(&pieces, 7.0)];
        let text = texts[0].as_deref().unwrap();
        let at = |x: f32, y: f32| text.glyphs.iter().position(|g| (g.rect[0] - x).abs() < 0.5 && (g.rect[1] - y).abs() < 0.5).unwrap();
        let maam = at(114.2, 146.9);
        let line = |g: usize| text.glyphs[g].rect[1];
        // Down from the first KANauto, the row above the one MAAM labels, the text reads MAAM next: j stops at it.
        let mut here = (0, at(166.6, 101.9));
        let mut seen = false;
        for _ in 0..4 {
            here = step(&texts, here, Motion::Down, Some(166.6)).0;
            seen |= line(here.1) == line(maam);
        }
        assert!(seen, "j never stops at the label MAAM");
        let (up, _) = step(&texts, (0, maam), Motion::Up, Some(166.6));
        let (down, _) = step(&texts, up, Motion::Down, Some(166.6));
        assert_eq!(line(down.1), line(maam), "k then j returns to the label");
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
        assert_eq!(step_n(&texts, (0, 0), Motion::Right, None, u32::MAX, None, &mut Cache::default()).0, (1, 1));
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
    fn linewise_across_pages_takes_the_whole_line_at_each_end_and_nothing_of_the_lines_outside_them() {
        let texts = vec![page(&["abc", "def", "ghi"]), page(&["jkl", "mno"])];
        // From the middle of "def" to the middle of "jkl": reading order across pages takes no rows, so the ends are the lines'.
        let s = selection(&texts, (0, 4), (1, 1), true);
        assert_eq!((s.start, s.end), ((0, 3), (1, 2)), "def to jkl, whole");
        let back = selection(&texts, (1, 1), (0, 4), true);
        assert_eq!(s, back, "whichever end is first");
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
        assert_eq!(step_n(&texts, (0, 0), Motion::Right, None, 0, None, &mut Cache::default()), once);
        assert!(step_n(&texts, (0, 0), Motion::Right, None, 3, None, &mut Cache::default()).0.1 > once.0.1);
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

    /// Pieces of text, `(text, x, y)` each its own line in the order given, glyphs 6 wide and 8 tall.
    fn pieces(pieces: &[(&str, f32, f32)]) -> PageText {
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
                space_before.push(false);
            }
        }
        PageText { glyphs, line_of, space_before }
    }

    #[test]
    fn l_follows_a_table_row_across_cells_and_h_comes_back_the_same_way() {
        // Reading order lists the cells column by column: System, GAAM, then Origin, KAN.
        let texts = vec![Some(Arc::new(pieces(&[("Sys", 0.0, 0.0), ("GA", 0.0, 30.0), ("Ori", 100.0, 0.0), ("KA", 100.0, 30.0)])))];
        let mut at = (0, 0);
        let mut seen = vec![at.1];
        for _ in 0..20 {
            let next = step(&texts, at, Motion::Right, None).0;
            if next == at {
                break;
            }
            at = next;
            seen.push(at.1);
        }
        // The row of System, Origin, then the next row; every glyph once.
        assert_eq!(seen, [0, 1, 2, 5, 6, 7, 3, 4, 8, 9]);
        for pair in seen.windows(2).rev() {
            assert_eq!(step(&texts, (0, pair[1]), Motion::Left, None).0, (0, pair[0]));
        }
        assert_eq!(step(&texts, (0, 1), Motion::LineEnd, None).0, (0, 7));
        assert_eq!(step(&texts, (0, 6), Motion::LineStart, None).0, (0, 0));
    }

    #[test]
    fn entering_a_page_goes_to_where_the_caret_starts_or_ends_on_it_and_not_to_its_first_or_last_glyph() {
        // Reading order lists the caption (glyphs 0..=2) before the row above it (glyph 3): the caret passes "z" first, "Cap" last.
        let texts = vec![page(&["ab"]), Some(Arc::new(pieces(&[("Cap", 0.0, 90.0), ("z", 0.0, 60.0)]))), page(&["cd"])];
        assert_eq!(step(&texts, (0, 1), Motion::Right, None).0, (1, 3));
        assert_eq!(step(&texts, (2, 0), Motion::Left, None).0, (1, 2));
        assert_eq!(step(&texts, (0, 0), Motion::WordForward, None).0, (1, 3));
        assert_eq!(step(&texts, (2, 0), Motion::WordBack, None).0, (1, 0));
    }
}
