//! A block of a page marked with two corners, how its corners move, and the text inside it as lines.

use std::time::{Duration, Instant};

use crate::hint::{moved, page_direction};
use crate::layout::Layout;
use crate::text::PageText;

/// A gap between two glyphs of a line wider than this many median glyph widths is a space.
const SPACE: f32 = 0.25;

/// A line written along the page's rows, left to right, has at least this much of its direction along x.
const ACROSS: f32 = 0.9;

/// The least width a glyph counts for, so that a tiny one cannot turn an offset into a huge indent.
const MIN_WIDTH: f32 = 0.1;

/// The most columns a line is indented.
const MAX_INDENT: f32 = 200.0;

/// The most steps a count asks for, so that a huge count stays a finite distance.
const MAX_COUNT: u32 = 10_000;

/// The furthest a corner glides in one frame, in page points: across any page, and finite.
const MAX_GLIDE: f32 = 100_000.0;

/// The least time a key counts as held, so that a tap shorter than a frame still moves the corner.
const TAP: Duration = Duration::from_millis(16);

/// A key held down to move the active corner.
#[derive(Clone, Copy, Debug)]
struct Held {
    key: egui::Key,
    /// The way on screen, x right and y down.
    dir: [f32; 2],
    /// Up to when the corner has been moved for it.
    moved: Instant,
    /// Whether the corner has been moved for it at all.
    started: bool,
    /// Let go before the corner was moved for it, which is still to be done once.
    released: bool,
}

/// The keys held down to glide the active corner; two at once go diagonally.
#[derive(Debug, Default)]
pub struct Glide {
    held: Vec<Held>,
    /// The key held down to glide slowly.
    slow: Option<egui::Key>,
}

impl Glide {
    pub fn press(&mut self, key: egui::Key, dir: [f32; 2], now: Instant) {
        self.held.retain(|h| h.key != key);
        self.held.push(Held { key, dir, moved: now, started: false, released: false });
    }

    /// Glides slowly while `key` is held.
    pub fn press_slow(&mut self, key: egui::Key) {
        self.slow = Some(key);
    }

    /// Whether a key held down moves the corner towards `dir`.
    pub fn goes(&self, dir: [f32; 2]) -> bool {
        self.held.iter().any(|h| h.dir == dir && !h.released)
    }

    pub fn release(&mut self, key: egui::Key) {
        self.held.retain(|h| h.key != key || !h.started);
        self.held.iter_mut().filter(|h| h.key == key).for_each(|h| h.released = true);
        self.slow = self.slow.filter(|k| *k != key);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn holds(&self, key: egui::Key) -> bool {
        self.slow == Some(key) || self.held.iter().any(|h| h.key == key && !h.released)
    }

    /// Whether no key moves the corner.
    pub fn is_idle(&self) -> bool {
        self.held.is_empty()
    }

    /// How far each held key moves the corner from the last call to `now` at `speed` points per second, or at `slow_speed`
    /// with the slow key held, with its way on screen. Two keys for the same way count once.
    pub fn advance(&mut self, speed: f32, slow_speed: f32, now: Instant) -> Vec<([f32; 2], f32)> {
        let speed = if self.slow.is_some() { slow_speed } else { speed };
        let step = |h: &mut Held| {
            let time = now.saturating_duration_since(h.moved).max(if h.released { TAP } else { Duration::ZERO });
            h.moved = now;
            h.started = true;
            (h.dir, (speed * time.as_secs_f32()).min(MAX_GLIDE))
        };
        let mut moves: Vec<([f32; 2], f32)> = Vec::new();
        for (dir, distance) in self.held.iter_mut().map(step) {
            if distance > 0.0 && moves.iter().all(|(other, _)| *other != dir) {
                moves.push((dir, distance));
            }
        }
        self.held.retain(|h| !h.released);
        moves
    }
}

/// How far a key moves the active corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// `hints.block_step`.
    Step,
    /// `hints.block_jump`.
    Jump,
    /// Half of `hints.block_jump`.
    Half,
    /// To the edge of the page, whatever the count.
    Edge,
}

impl Reach {
    /// The distance in page points of `count` (1 if none) moves of this reach, for a page of `size`. Always finite.
    pub fn distance(self, step: f32, jump: f32, count: Option<u32>, size: [f32; 2]) -> f32 {
        let times = count.unwrap_or(1).clamp(1, MAX_COUNT) as f32;
        // Far enough to cross the page whatever the settings, and small enough to stay finite.
        let past = size[0] + size[1] + 1.0;
        match self {
            Self::Step => (step * times).min(past),
            Self::Jump => (jump * times).min(past),
            Self::Half => (jump / 2.0 * times).min(past),
            Self::Edge => past,
        }
    }
}

/// One of the two corners of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    First,
    Second,
}

/// A box on one page, kept as its two corners in the page's points (the space of `TextGlyph::rect`), so that zoom and scroll leave
/// it be. One of the corners is the active one, which the motion keys move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub page: usize,
    /// The page's size, which the corners stay inside.
    pub size: [f32; 2],
    pub first: [f32; 2],
    pub second: [f32; 2],
    pub active: Corner,
    /// The count typed so far, for the next motion.
    pub count: Option<u32>,
}

impl Block {
    /// A block on `page` of `size` between two points, brought onto the page. The second corner is the active one.
    pub fn new(page: usize, size: [f32; 2], first: [f32; 2], second: [f32; 2]) -> Self {
        let on_page = |p: [f32; 2]| crate::view::clamp_to_page(p, size);
        Self { page, size, first: on_page(first), second: on_page(second), active: Corner::Second, count: None }
    }

    /// The block as `[x0, y0, x1, y1]`, whichever way its corners lie.
    pub fn rect(&self) -> [f32; 4] {
        from_corners(self.first, self.second)
    }

    /// Where the corner `which` is.
    pub fn corner(&self, which: Corner) -> [f32; 2] {
        if which == Corner::First { self.first } else { self.second }
    }

    /// Makes the other corner the active one.
    pub fn swap(&mut self) {
        self.active = if self.active == Corner::First { Corner::Second } else { Corner::First };
    }

    /// Moves the active corner `step` points towards `dir` on screen (x right, y down) for a page shown turned by `rotation`, and
    /// never off the page.
    pub fn nudge(&mut self, rotation: u16, dir: [f32; 2], step: f32) {
        let dir = page_direction(rotation, self.size, dir);
        let to = moved(self.corner(self.active), dir, step, self.size);
        match self.active {
            Corner::First => self.first = to,
            Corner::Second => self.second = to,
        }
    }
}

/// The box with the points `a` and `b` for opposite corners, as `[x0, y0, x1, y1]`.
pub fn from_corners(a: [f32; 2], b: [f32; 2]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
}

/// The glyphs of `text` whose centre is inside `rect`, in the order of the page's layout.
pub fn glyphs_inside(text: &PageText, layout: &Layout, rect: [f32; 4]) -> Vec<usize> {
    let inside = |i: &usize| {
        text.glyph(*i).is_some_and(|g| {
            let (x, y) = ((g.rect[0] + g.rect[2]) / 2.0, (g.rect[1] + g.rect[3]) / 2.0);
            x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
        })
    };
    layout.order.iter().copied().filter(inside).collect()
}

fn blank(text: &PageText, i: usize) -> bool {
    text.glyph(i).is_none_or(|g| g.text.trim().is_empty())
}

/// The median width of the glyphs with ink among `glyphs`, or 1 if there is none.
fn median_width(text: &PageText, glyphs: &[usize]) -> f32 {
    let mut widths: Vec<f32> = glyphs.iter().filter(|&&i| !blank(text, i)).map(|&i| text.at(i).rect[2] - text.at(i).rect[0]).collect();
    widths.sort_by(f32::total_cmp);
    widths.get(widths.len() / 2).copied().filter(|w| *w > 0.0).unwrap_or(1.0).max(MIN_WIDTH)
}

/// The text of `glyphs` (in reading order, as `glyphs_inside` gives them) as the page's lines hold it: a line to each line of the
/// layout, a space at each gap, and each line indented by how far its left edge is from the leftmost line's, in median glyph
/// widths. Nothing is joined and no hyphen is undone. Lines without ink are left out.
pub fn block_lines(text: &PageText, layout: &Layout, glyphs: &[usize]) -> Vec<String> {
    let width = median_width(text, glyphs);
    // Each line with whether it is written left to right along the page's rows, and the left edge of its ink.
    let mut lines: Vec<(Option<usize>, bool, f32, String)> = Vec::new();
    let mut previous: Option<usize> = None;
    let mut gap = false;
    for &i in glyphs {
        let Some(glyph) = text.glyph(i) else { continue };
        let line = layout.line_of(i);
        if lines.last().is_none_or(|(on, _, _, _)| *on != line || line.is_none()) {
            let direction = line.and_then(|k| layout.lines.get(k)).map_or_else(|| glyph.direction(), |l| l.direction);
            lines.push((line, direction[0] >= ACROSS, f32::MAX, String::new()));
            previous = None;
            gap = false;
        }
        if blank(text, i) {
            gap = true;
            continue;
        }
        let Some((_, across, left, out)) = lines.last_mut() else { continue };
        if let Some(before) = previous.and_then(|p| text.glyph(p)) {
            let apart = (glyph.rect[0] - before.rect[2]).max(before.rect[0] - glyph.rect[2]);
            if gap || text.has_space_before(i) || (*across && apart > SPACE * width) {
                out.push(' ');
            }
        }
        out.push_str(glyph.text);
        *left = left.min(glyph.rect[0]);
        previous = Some(i);
        gap = false;
    }
    lines.retain(|(_, _, _, out)| !out.is_empty());
    let margin = lines.iter().filter(|(_, across, _, _)| *across).map(|(_, _, left, _)| *left).fold(f32::MAX, f32::min);
    lines
        .into_iter()
        .map(|(_, across, left, out)| {
            let indent = if across { ((left - margin) / width).round().clamp(0.0, MAX_INDENT) as usize } else { 0 };
            format!("{}{out}", " ".repeat(indent))
        })
        .collect()
}

/// `block_lines` joined by line breaks.
pub fn block_text(text: &PageText, layout: &Layout, glyphs: &[usize]) -> String {
    block_lines(text, layout, glyphs).join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextGlyph;

    fn glyph(s: &str, x: f32, y: f32) -> TextGlyph {
        let rect = [x, y, x + 6.0, y + 8.0];
        TextGlyph::new(s, rect, [[x, y + 8.0], [x + 6.0, y + 8.0], [x + 6.0, y], [x, y]], [1.0, 0.0])
    }

    /// Lines of letters, each starting at the x of `(x, text)`, 12 points apart from y 0.
    fn page(lines: &[(f32, &str)]) -> (PageText, Layout) {
        let mut glyphs = Vec::new();
        for (row, (x, line)) in lines.iter().enumerate() {
            glyphs.extend(line.chars().enumerate().map(|(k, c)| glyph(&c.to_string(), x + k as f32 * 6.0, row as f32 * 12.0)));
        }
        let n = glyphs.len();
        let text = PageText::from_parts(glyphs, vec![0; n], vec![false; n]);
        let layout = Layout::of(&text);
        (text, layout)
    }

    const WHOLE: [f32; 4] = [-1000.0, -1000.0, 1000.0, 1000.0];

    #[test]
    fn only_glyphs_inside_the_box_are_copied_and_a_larger_box_copies_more() {
        let (text, layout) = page(&[(0.0, "abcdef"), (0.0, "ghijkl"), (0.0, "mnopqr")]);
        let small = [5.0, 10.0, 25.0, 30.0];
        let large = [-1.0, 5.0, 40.0, 30.0];
        let (inside_small, inside_large) = (glyphs_inside(&text, &layout, small), glyphs_inside(&text, &layout, large));
        assert!(!inside_small.is_empty());
        for &i in &inside_small {
            let g = text.at(i).rect;
            let (x, y) = ((g[0] + g[2]) / 2.0, (g[1] + g[3]) / 2.0);
            assert!(x >= small[0] && x <= small[2] && y >= small[1] && y <= small[3], "glyph {i} is outside");
            assert!(inside_large.contains(&i), "the larger box lost glyph {i}");
        }
        assert!(inside_large.len() > inside_small.len());
        assert!(inside_large.len() < text.len());
        let copied = block_text(&text, &layout, &inside_small);
        assert!(!copied.contains('a') && !copied.contains('r'), "{copied}");
    }

    #[test]
    fn lines_stay_lines_and_a_gap_is_a_space() {
        let (mut text, _) = page(&[(0.0, "ab"), (0.0, "cd")]);
        text.push(glyph("e", 40.0, 0.0));
        text.line_of.push(0);
        text.space_before.push(false);
        let layout = Layout::of(&text);
        let lines = block_lines(&text, &layout, &glyphs_inside(&text, &layout, WHOLE));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines.iter().any(|l| l.contains(' ')), "{lines:?}");
    }

    #[test]
    fn a_line_set_further_right_is_indented_more() {
        let near = block_lines_of(&[(0.0, "abc"), (6.0, "def"), (0.0, "ghi")]);
        let far = block_lines_of(&[(0.0, "abc"), (30.0, "def"), (0.0, "ghi")]);
        let indent = |lines: &[String]| lines[1].len() - lines[1].trim_start().len();
        assert_eq!(near.len(), 3);
        assert!(indent(&far) > indent(&near));
        assert_eq!(far[0], "abc", "the leftmost line is not indented");
    }

    fn block_lines_of(lines: &[(f32, &str)]) -> Vec<String> {
        let (text, layout) = page(lines);
        block_lines(&text, &layout, &glyphs_inside(&text, &layout, WHOLE))
    }

    #[test]
    fn turned_lines_are_not_indented_and_a_huge_offset_does_not_panic() {
        let turned = |s: &str, x: f32, y: f32, d: [f32; 2]| {
            TextGlyph::new(s, [x, y, x + 6.0, y + 8.0], [[x, y + 8.0], [x + 6.0, y + 8.0], [x + 6.0, y], [x, y]], d)
        };
        for d in [[0.0, 1.0], [0.0, -1.0]] {
            let mut glyphs = Vec::new();
            for (k, c) in ["a", "b", "c", "d"].iter().enumerate() {
                glyphs.push(turned(c, k as f32 * 20.0, 0.0, d));
                glyphs.push(turned(c, k as f32 * 20.0, 10.0, d));
            }
            let n = glyphs.len();
            let text = PageText::from_parts(glyphs, vec![0; n], vec![false; n]);
            let layout = Layout::of(&text);
            let lines = block_lines(&text, &layout, &glyphs_inside(&text, &layout, WHOLE));
            assert!(!lines.is_empty());
            assert!(lines.iter().all(|l| !l.starts_with(' ')), "{d:?} {lines:?}");
        }
        let (mut text, _) = page(&[(0.0, "ab")]);
        text.push(TextGlyph::new("c", [1.0e9, 20.0, 1.0e9 + 0.001, 28.0], [[0.0; 2]; 4], [1.0, 0.0]));
        text.line_of.push(0);
        text.space_before.push(false);
        let layout = Layout::of(&text);
        let lines = block_lines(&text, &layout, &glyphs_inside(&text, &layout, [-1.0e10, -1.0e10, 1.0e10, 1.0e10]));
        assert!(lines.iter().all(|l| l.len() < 1000), "{lines:?}");
    }

    #[test]
    fn nothing_inside_gives_no_lines() {
        let (text, layout) = page(&[(0.0, "abc")]);
        assert!(block_lines(&text, &layout, &glyphs_inside(&text, &layout, [500.0, 500.0, 600.0, 600.0])).is_empty());
    }

    #[test]
    fn nudging_never_leaves_the_page_at_any_rotation() {
        let size = [100.0, 60.0];
        for rotation in [0, 90, 180, 270] {
            for dir in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
                for active in [Corner::First, Corner::Second] {
                    let mut block = Block::new(0, size, [10.0, 10.0], [90.0, 50.0]);
                    block.active = active;
                    for _ in 0..40 {
                        block.nudge(rotation, dir, 7.0);
                        for c in [block.first, block.second] {
                            assert!((0.0..=size[0]).contains(&c[0]) && (0.0..=size[1]).contains(&c[1]), "{rotation} {dir:?} {c:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_nudge_goes_the_way_of_the_key_on_the_shown_page() {
        use crate::view::rotate_point;
        let size = [100.0, 60.0];
        for rotation in [0, 90, 180, 270] {
            for (dir, axis) in [([1.0, 0.0], 0), ([-1.0, 0.0], 0), ([0.0, 1.0], 1), ([0.0, -1.0], 1)] {
                let mut block = Block::new(0, size, [10.0, 10.0], [50.0, 30.0]);
                let before = rotate_point(rotation, size, block.second);
                block.nudge(rotation, dir, 3.0);
                let after = rotate_point(rotation, size, block.second);
                assert!((after[axis] - before[axis]) * dir[axis] > 0.0, "{rotation} {dir:?}");
            }
        }
    }

    #[test]
    fn the_edge_keys_reach_the_shown_edges_and_leave_the_other_axis() {
        use crate::view::rotate_point;
        let size = [100.0, 60.0];
        for rotation in [0, 90, 180, 270] {
            for (dir, want) in [([-1.0, 0.0], 0.0), ([1.0, 0.0], 1.0)] {
                let mut block = Block::new(0, size, [30.0, 20.0], [30.0, 20.0]);
                let before = rotate_point(rotation, size, block.second);
                block.nudge(rotation, dir, Reach::Edge.distance(4.0, 40.0, Some(3), size));
                let after = rotate_point(rotation, size, block.second);
                let (a, b) = (rotate_point(rotation, size, [0.0, 0.0]), rotate_point(rotation, size, size));
                let edge = a[0].min(b[0]) + want * (a[0].max(b[0]) - a[0].min(b[0]));
                assert!((after[0] - edge).abs() < 0.01, "{rotation} {dir:?}: {after:?}");
                assert!((after[1] - before[1]).abs() < 0.01, "{rotation} {dir:?}");
            }
        }
    }

    #[test]
    fn a_jump_goes_further_than_half_a_jump_and_a_count_further_than_none_without_leaving_the_page() {
        let size = [100.0, 60.0];
        let far = |reach: Reach, count: Option<u32>| {
            let mut block = Block::new(0, size, [10.0, 10.0], [10.0, 10.0]);
            block.nudge(0, [1.0, 0.0], reach.distance(4.0, 20.0, count, size));
            block.second[0]
        };
        assert!(far(Reach::Jump, None) > far(Reach::Half, None));
        assert!(far(Reach::Half, None) > far(Reach::Step, None));
        assert!(far(Reach::Step, Some(3)) > far(Reach::Step, None));
        assert!(far(Reach::Jump, Some(u32::MAX)) <= size[0]);
        assert!(Reach::Jump.distance(4.0, 20.0, Some(u32::MAX), size).is_finite());
    }

    /// How far a key held for `ms` milliseconds glides the corner, with a frame every `frame` milliseconds.
    fn glided(speed: f32, ms: u64, frame: usize) -> f32 {
        let start = Instant::now();
        let mut glide = Glide::default();
        glide.press(egui::Key::L, [1.0, 0.0], start);
        let frames = (0..=ms).step_by(frame).chain([ms]);
        frames.flat_map(|at| glide.advance(speed, speed, start + Duration::from_millis(at))).map(|(_, distance)| distance).sum()
    }

    #[test]
    fn a_key_glides_from_the_press_on_and_as_far_at_any_frame_rate() {
        assert!(glided(100.0, 20, 10) > 0.0);
        let (smooth, rough) = (glided(100.0, 1500, 7), glided(100.0, 1500, 400));
        assert!(smooth > 0.0 && (smooth - rough).abs() < 0.1, "{smooth} {rough}");
        assert!(glided(200.0, 1500, 7) > smooth);
        assert!(glided(f32::MAX, 5000, 2500).is_finite());
    }

    #[test]
    fn a_tap_shorter_than_a_frame_moves_once() {
        let now = Instant::now();
        let mut glide = Glide::default();
        glide.press(egui::Key::L, [1.0, 0.0], now);
        glide.release(egui::Key::L);
        assert!(glide.advance(100.0, 20.0, now)[0].1 > 0.0);
        assert!(glide.is_idle());
    }

    #[test]
    fn two_keys_for_one_way_glide_no_faster_than_one_and_two_ways_both_count() {
        let start = Instant::now();
        let mut glide = Glide::default();
        glide.press(egui::Key::L, [1.0, 0.0], start);
        glide.press(egui::Key::ArrowRight, [1.0, 0.0], start);
        glide.press(egui::Key::J, [0.0, 1.0], start);
        let moves = glide.advance(100.0, 20.0, start + Duration::from_secs(1));
        assert_eq!(moves.iter().map(|(dir, _)| *dir).collect::<Vec<_>>(), [[1.0, 0.0], [0.0, 1.0]]);
    }

    #[test]
    fn the_slow_key_slows_the_glide_until_it_is_let_go() {
        let mut now = Instant::now();
        let mut glide = Glide::default();
        glide.press(egui::Key::L, [1.0, 0.0], now);
        let mut second = |glide: &mut Glide| {
            now += Duration::from_secs(1);
            glide.advance(100.0, 20.0, now)[0].1
        };
        let before = second(&mut glide);
        glide.press_slow(egui::Key::S);
        let slow = second(&mut glide);
        glide.release(egui::Key::S);
        assert!(slow > 0.0 && slow < before, "{slow} {before}");
        assert_eq!(second(&mut glide), before);
    }

    #[test]
    fn swapping_twice_changes_nothing_and_once_picks_the_other_corner() {
        let mut block = Block::new(0, [100.0, 100.0], [10.0, 10.0], [50.0, 50.0]);
        let before = block;
        block.swap();
        assert_ne!(block.active, before.active);
        block.nudge(0, [1.0, 0.0], 5.0);
        assert_eq!(block.second, before.second, "the corner left alone stays");
        assert_ne!(block.first, before.first);
        block.swap();
        assert_eq!(block.active, before.active);
    }

    #[test]
    fn corners_are_kept_on_the_page() {
        let block = Block::new(0, [100.0, 60.0], [-5.0, 70.0], [120.0, 10.0]);
        assert_eq!(block.rect(), [0.0, 10.0, 100.0, 60.0]);
    }
}
