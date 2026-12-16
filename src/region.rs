//! A region of a page marked with two corners, and the text inside it as lines.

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

/// One of the two corners of a region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    First,
    Second,
}

/// A box on one page, kept as its two corners in the page's points (the space of `TextGlyph::rect`), so that zoom and scroll leave
/// it be. One of the corners is the active one, which the nudge keys move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub page: usize,
    /// The page's size, which the corners stay inside.
    pub size: [f32; 2],
    pub first: [f32; 2],
    pub second: [f32; 2],
    pub active: Corner,
}

impl Region {
    /// A region on `page` of `size` between two points, brought onto the page. The second corner is the active one.
    pub fn new(page: usize, size: [f32; 2], first: [f32; 2], second: [f32; 2]) -> Self {
        let on_page = |p: [f32; 2]| crate::view::clamp_to_page(p, size);
        Self { page, size, first: on_page(first), second: on_page(second), active: Corner::Second }
    }

    /// The region as `[x0, y0, x1, y1]`, whichever way its corners lie.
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

/// The corner of grid cell `cell` that is farthest from `first` along each axis (the near edge on the side of `first` the cell's
/// centre lies on), so that a region from `first` to it always holds the whole cell: the last cell of a row or a column reaches the
/// page's far edge.
pub fn far_corner(first: [f32; 2], cell: [f32; 4]) -> [f32; 2] {
    let pick = |from: f32, low: f32, high: f32| if (low + high) / 2.0 >= from { high } else { low };
    [pick(first[0], cell[0], cell[2]), pick(first[1], cell[1], cell[3])]
}

/// The glyphs of `text` whose centre is inside `rect`, in the order of the page's layout.
pub fn glyphs_inside(text: &PageText, layout: &Layout, rect: [f32; 4]) -> Vec<usize> {
    let inside = |i: &usize| {
        text.glyphs.get(*i).is_some_and(|g| {
            let (x, y) = ((g.rect[0] + g.rect[2]) / 2.0, (g.rect[1] + g.rect[3]) / 2.0);
            x >= rect[0] && x <= rect[2] && y >= rect[1] && y <= rect[3]
        })
    };
    layout.order.iter().copied().filter(inside).collect()
}

fn blank(text: &PageText, i: usize) -> bool {
    text.glyphs.get(i).is_none_or(|g| g.text.trim().is_empty())
}

/// The median width of the glyphs with ink among `glyphs`, or 1 if there is none.
fn median_width(text: &PageText, glyphs: &[usize]) -> f32 {
    let mut widths: Vec<f32> = glyphs.iter().filter(|&&i| !blank(text, i)).map(|&i| text.glyphs[i].rect[2] - text.glyphs[i].rect[0]).collect();
    widths.sort_by(f32::total_cmp);
    widths.get(widths.len() / 2).copied().filter(|w| *w > 0.0).unwrap_or(1.0).max(MIN_WIDTH)
}

/// The text of `glyphs` (in reading order, as `glyphs_inside` gives them) as the page's lines hold it: a line to each line of the
/// layout, a space at each gap, and each line indented by how far its left edge is from the leftmost line's, in median glyph
/// widths. Nothing is joined and no hyphen is undone. Lines without ink are left out.
pub fn region_lines(text: &PageText, layout: &Layout, glyphs: &[usize]) -> Vec<String> {
    let width = median_width(text, glyphs);
    // Each line with whether it is written left to right along the page's rows, and the left edge of its ink.
    let mut lines: Vec<(Option<usize>, bool, f32, String)> = Vec::new();
    let mut previous: Option<usize> = None;
    let mut gap = false;
    for &i in glyphs {
        let Some(glyph) = text.glyphs.get(i) else { continue };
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
        if let Some(before) = previous.and_then(|p| text.glyphs.get(p)) {
            let apart = (glyph.rect[0] - before.rect[2]).max(before.rect[0] - glyph.rect[2]);
            if gap || text.space_before.get(i).copied().unwrap_or(false) || (*across && apart > SPACE * width) {
                out.push(' ');
            }
        }
        out.push_str(&glyph.text);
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

/// `region_lines` joined by line breaks.
pub fn region_text(text: &PageText, layout: &Layout, glyphs: &[usize]) -> String {
    region_lines(text, layout, glyphs).join("\n")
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
        let text = PageText { glyphs, line_of: vec![0; n], space_before: vec![false; n] };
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
            let g = text.glyphs[i].rect;
            let (x, y) = ((g[0] + g[2]) / 2.0, (g[1] + g[3]) / 2.0);
            assert!(x >= small[0] && x <= small[2] && y >= small[1] && y <= small[3], "glyph {i} is outside");
            assert!(inside_large.contains(&i), "the larger box lost glyph {i}");
        }
        assert!(inside_large.len() > inside_small.len());
        assert!(inside_large.len() < text.glyphs.len());
        let copied = region_text(&text, &layout, &inside_small);
        assert!(!copied.contains('a') && !copied.contains('r'), "{copied}");
    }

    #[test]
    fn lines_stay_lines_and_a_gap_is_a_space() {
        let (mut text, _) = page(&[(0.0, "ab"), (0.0, "cd")]);
        text.glyphs.push(glyph("e", 40.0, 0.0));
        text.line_of.push(0);
        text.space_before.push(false);
        let layout = Layout::of(&text);
        let lines = region_lines(&text, &layout, &glyphs_inside(&text, &layout, WHOLE));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines.iter().any(|l| l.contains(' ')), "{lines:?}");
    }

    #[test]
    fn a_line_set_further_right_is_indented_more() {
        let near = region_lines_of(&[(0.0, "abc"), (6.0, "def"), (0.0, "ghi")]);
        let far = region_lines_of(&[(0.0, "abc"), (30.0, "def"), (0.0, "ghi")]);
        let indent = |lines: &[String]| lines[1].len() - lines[1].trim_start().len();
        assert_eq!(near.len(), 3);
        assert!(indent(&far) > indent(&near));
        assert_eq!(far[0], "abc", "the leftmost line is not indented");
    }

    fn region_lines_of(lines: &[(f32, &str)]) -> Vec<String> {
        let (text, layout) = page(lines);
        region_lines(&text, &layout, &glyphs_inside(&text, &layout, WHOLE))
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
            let text = PageText { glyphs, line_of: vec![0; n], space_before: vec![false; n] };
            let layout = Layout::of(&text);
            let lines = region_lines(&text, &layout, &glyphs_inside(&text, &layout, WHOLE));
            assert!(!lines.is_empty());
            assert!(lines.iter().all(|l| !l.starts_with(' ')), "{d:?} {lines:?}");
        }
        let (mut text, _) = page(&[(0.0, "ab")]);
        text.glyphs.push(TextGlyph::new("c", [1.0e9, 20.0, 1.0e9 + 0.001, 28.0], [[0.0; 2]; 4], [1.0, 0.0]));
        text.line_of.push(0);
        text.space_before.push(false);
        let layout = Layout::of(&text);
        let lines = region_lines(&text, &layout, &glyphs_inside(&text, &layout, [-1.0e10, -1.0e10, 1.0e10, 1.0e10]));
        assert!(lines.iter().all(|l| l.len() < 1000), "{lines:?}");
    }

    #[test]
    fn nothing_inside_gives_no_lines() {
        let (text, layout) = page(&[(0.0, "abc")]);
        assert!(region_lines(&text, &layout, &glyphs_inside(&text, &layout, [500.0, 500.0, 600.0, 600.0])).is_empty());
    }

    #[test]
    fn nudging_never_leaves_the_page_at_any_rotation() {
        let size = [100.0, 60.0];
        for rotation in [0, 90, 180, 270] {
            for dir in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
                for active in [Corner::First, Corner::Second] {
                    let mut region = Region::new(0, size, [10.0, 10.0], [90.0, 50.0]);
                    region.active = active;
                    for _ in 0..40 {
                        region.nudge(rotation, dir, 7.0);
                        for c in [region.first, region.second] {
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
                let mut region = Region::new(0, size, [10.0, 10.0], [50.0, 30.0]);
                let before = rotate_point(rotation, size, region.second);
                region.nudge(rotation, dir, 3.0);
                let after = rotate_point(rotation, size, region.second);
                assert!((after[axis] - before[axis]) * dir[axis] > 0.0, "{rotation} {dir:?}");
            }
        }
    }

    #[test]
    fn swapping_twice_changes_nothing_and_once_picks_the_other_corner() {
        let mut region = Region::new(0, [100.0, 100.0], [10.0, 10.0], [50.0, 50.0]);
        let before = region;
        region.swap();
        assert_ne!(region.active, before.active);
        region.nudge(0, [1.0, 0.0], 5.0);
        assert_eq!(region.second, before.second, "the corner left alone stays");
        assert_ne!(region.first, before.first);
        region.swap();
        assert_eq!(region.active, before.active);
    }

    #[test]
    fn the_far_corner_holds_the_cell_and_the_last_cell_reaches_the_edge() {
        let first = [50.0, 50.0];
        for cell in [[100.0, 100.0, 150.0, 150.0], [0.0, 0.0, 50.0, 50.0], [100.0, 0.0, 150.0, 50.0], [0.0, 100.0, 50.0, 150.0]] {
            let region = from_corners(first, far_corner(first, cell));
            assert!(region[0] <= cell[0] && region[1] <= cell[1] && region[2] >= cell[2] && region[3] >= cell[3], "{cell:?}");
        }
        assert_eq!(far_corner([0.0, 0.0], [90.0, 90.0, 100.0, 100.0]), [100.0, 100.0]);
    }

    #[test]
    fn corners_are_kept_on_the_page() {
        let region = Region::new(0, [100.0, 60.0], [-5.0, 70.0], [120.0, 10.0]);
        assert_eq!(region.rect(), [0.0, 10.0, 100.0, 60.0]);
    }
}
