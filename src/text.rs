//! The text of a page as it is kept: PdfCraft's, made compact once it arrives, as every page of a long document is kept.
use smol_str::SmolStr;

/// The glyphs of a page in reading order, with the line each is on and whether a word break comes before it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageText {
    pub glyphs: Vec<TextGlyph>,
    /// For each glyph: its line index (lines are in reading order, top to bottom).
    pub line_of: Vec<u32>,
    /// `true` when a word break precedes the glyph on the same line.
    pub space_before: Vec<bool>,
}

/// One glyph. Its text (a character, or a few for a ligature) is held inline, and its em box only when it is not the upright
/// box its `rect` makes, which is nearly every glyph of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct TextGlyph {
    pub text: SmolStr,
    /// Box in page view space (points, y down): [x0, y0, x1, y1]. The bounding box of `quad`.
    pub rect: [f32; 4],
    turned: Option<Box<Turned>>,
}

/// The em box and writing direction of a glyph that is rotated, skewed, mirrored or not written left to right.
#[derive(Clone, Debug, PartialEq)]
struct Turned {
    quad: [[f32; 2]; 4],
    direction: [f32; 2],
}

/// The em box of an upright glyph written left to right with bounding box `rect`: the edge towards the next line (its bottom,
/// as y grows down) from left to right, then the top from right to left.
fn upright([x0, y0, x1, y1]: [f32; 4]) -> [[f32; 2]; 4] {
    [[x0, y1], [x1, y1], [x1, y0], [x0, y0]]
}

const LEFT_TO_RIGHT: [f32; 2] = [1.0, 0.0];

impl TextGlyph {
    /// A glyph with em box `quad` (see [`TextGlyph::quad`]) written in `direction`.
    pub fn new(text: impl AsRef<str>, rect: [f32; 4], quad: [[f32; 2]; 4], direction: [f32; 2]) -> Self {
        let turned = (quad != upright(rect) || direction != LEFT_TO_RIGHT).then(|| Box::new(Turned { quad, direction }));
        Self { text: SmolStr::new(text), rect, turned }
    }

    /// The em box in page view space, as it is drawn: the start and end of its edge towards the next line, then the end and start
    /// of the opposite edge. `quad[0]` → `quad[1]` runs in the writing direction.
    pub fn quad(&self) -> [[f32; 2]; 4] {
        self.turned.as_ref().map_or_else(|| upright(self.rect), |t| t.quad)
    }

    /// Unit vector of the writing direction in page view space (`[1, 0]`: left to right).
    pub fn direction(&self) -> [f32; 2] {
        self.turned.as_ref().map_or(LEFT_TO_RIGHT, |t| t.direction)
    }
}

impl PageText {
    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }

    /// The text of glyphs `range`: a glyph on a new line starts with a line break, a glyph after a word gap with a space.
    pub fn text_of(&self, range: std::ops::Range<usize>) -> String {
        let mut out = String::new();
        let mut line = None;
        for i in range {
            let (Some(g), Some(&on)) = (self.glyphs.get(i), self.line_of.get(i)) else { break };
            match line {
                Some(previous) if previous != on => out.push('\n'),
                Some(_) if self.space_before.get(i).copied().unwrap_or(false) => out.push(' '),
                _ => {}
            }
            out.push_str(&g.text);
            line = Some(on);
        }
        out
    }

    /// The first and last glyph of the word glyph `i` is in. A word ends at a word gap, a line end or a blank glyph.
    pub fn word_at(&self, i: usize) -> Option<(usize, usize)> {
        self.glyphs.get(i)?;
        let blank = |k: usize| self.glyphs.get(k).is_none_or(|g| g.text.trim().is_empty());
        // No word gap or line change parts glyph `k` from glyph `k - 1`.
        let touching = |k: usize| k > 0 && self.space_before.get(k) == Some(&false) && self.line_of.get(k - 1) == self.line_of.get(k);
        // Back over glyphs that touch the one after them, and forward over those that touch the one before; neither takes a
        // blank glyph in.
        let first = (1..=i).rev().take_while(|&k| touching(k) && !blank(k - 1)).last().map_or(i, |k| k - 1);
        let last = (i + 1..).take_while(|&k| touching(k) && !blank(k)).last().unwrap_or(i);
        Some((first, last))
    }

    /// The first and last glyph of the line glyph `i` is on (the glyphs of a line follow one another).
    pub fn line_at(&self, i: usize) -> Option<(usize, usize)> {
        self.glyphs.get(i)?;
        let line = *self.line_of.get(i)?;
        // The line starts after the last glyph before `i` on another line, and ends before the first one after it.
        let first = self.line_of[..i].iter().rposition(|&l| l != line).map_or(0, |k| k + 1);
        let last = self.line_of[i..].iter().position(|&l| l != line).map_or(self.line_of.len(), |n| i + n) - 1;
        Some((first, last))
    }

    /// The boxes of glyphs `range` joined into one rectangle for each line they are on, to highlight them.
    pub fn line_rects(&self, range: std::ops::Range<usize>) -> Vec<[f32; 4]> {
        let mut out: Vec<(u32, [f32; 4])> = Vec::new();
        for i in range {
            let (Some(g), Some(&line)) = (self.glyphs.get(i), self.line_of.get(i)) else { break };
            match out.last_mut() {
                Some((on, r)) if *on == line => *r = [r[0].min(g.rect[0]), r[1].min(g.rect[1]), r[2].max(g.rect[2]), r[3].max(g.rect[3])],
                _ => out.push((line, g.rect)),
            }
        }
        out.into_iter().map(|(_, r)| r).collect()
    }

    /// The glyph nearest a point in page view space, as PdfCraft finds it ([`pdfcraft_render::PageText::nearest`]).
    pub fn nearest(&self, x: f32, y: f32) -> Option<usize> {
        self.expanded().nearest(x, y)
    }

    /// The glyph ranges where `needle` occurs, by PdfCraft's rules ([`pdfcraft_render::PageText::find_opts`]).
    pub fn find_opts(&self, needle: &str, case_sensitive: bool, whole_words: bool) -> Vec<std::ops::Range<usize>> {
        self.expanded().find_opts(needle, case_sensitive, whole_words)
    }

    /// The text of `glyphs` laid out as on the page, cells parted by tabs ([`pdfcraft_render::PageText::column_text`]).
    pub fn column_text(&self, glyphs: &[usize]) -> String {
        self.column_texts(&[glyphs]).pop().unwrap_or_default()
    }

    /// [`PageText::column_text`] of each of `groups`, the page rebuilt once for all of them.
    pub fn column_texts(&self, groups: &[&[usize]]) -> Vec<String> {
        if groups.is_empty() {
            return Vec::new();
        }
        let expanded = self.expanded();
        groups.iter().map(|glyphs| expanded.column_text(glyphs)).collect()
    }

    /// PdfCraft's form of this text, for those of its methods whose rules are not ours to repeat. It is built for the call and
    /// dropped after it: these run on a click, on each pointer move of a drag selection, on a copy of turned or right-to-left
    /// text, and once per page for each search.
    fn expanded(&self) -> pdfcraft_render::PageText {
        let glyphs = self
            .glyphs
            .iter()
            .map(|g| pdfcraft_render::TextGlyph { text: g.text.to_string(), rect: g.rect, quad: g.quad(), direction: g.direction() })
            .collect();
        pdfcraft_render::PageText { glyphs, line_of: self.line_of.clone(), space_before: self.space_before.clone(), truncated: false }
    }
}

impl From<&pdfcraft_render::TextGlyph> for TextGlyph {
    fn from(g: &pdfcraft_render::TextGlyph) -> Self {
        Self::new(&g.text, g.rect, g.quad, g.direction)
    }
}

impl From<&pdfcraft_render::PageText> for PageText {
    fn from(text: &pdfcraft_render::PageText) -> Self {
        Self { glyphs: text.glyphs.iter().map(TextGlyph::from).collect(), line_of: text.line_of.clone(), space_before: text.space_before.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::{PageText, TextGlyph};

    fn glyph(rect: [f32; 4], quad: [[f32; 2]; 4], direction: [f32; 2]) -> pdfcraft_render::TextGlyph {
        pdfcraft_render::TextGlyph { text: "g".to_owned(), rect, quad, direction }
    }

    #[test]
    fn every_glyph_keeps_its_em_box_and_direction() {
        let rect = [10.0, 20.0, 18.0, 32.0];
        let glyphs = [
            // Upright, left to right.
            glyph(rect, [[10.0, 32.0], [18.0, 32.0], [18.0, 20.0], [10.0, 20.0]], [1.0, 0.0]),
            // Upright box, written right to left.
            glyph(rect, [[18.0, 32.0], [10.0, 32.0], [10.0, 20.0], [18.0, 20.0]], [-1.0, 0.0]),
            // Turned a quarter: written down the page.
            glyph(rect, [[10.0, 20.0], [10.0, 32.0], [18.0, 32.0], [18.0, 20.0]], [0.0, 1.0]),
            // Skewed: its box is not its bounding box.
            glyph(rect, [[10.0, 32.0], [16.0, 32.0], [18.0, 20.0], [12.0, 20.0]], [1.0, 0.0]),
            // The upright box with a zero-width rect, as a combining mark has, written left to right and right to left.
            glyph([5.0, 20.0, 5.0, 32.0], [[5.0, 32.0], [5.0, 32.0], [5.0, 20.0], [5.0, 20.0]], [1.0, 0.0]),
            glyph([5.0, 20.0, 5.0, 32.0], [[5.0, 32.0], [5.0, 32.0], [5.0, 20.0], [5.0, 20.0]], [-1.0, 0.0]),
        ];
        let page = pdfcraft_render::PageText {
            line_of: vec![0; glyphs.len()],
            space_before: vec![false; glyphs.len()],
            glyphs: glyphs.to_vec(),
            truncated: false,
        };
        assert_eq!(PageText::from(&page).expanded(), page, "expanded() gives back the page that came in");
        for g in &glyphs {
            let kept = TextGlyph::from(g);
            assert_eq!((kept.quad(), kept.direction(), kept.rect, kept.text.as_str()), (g.quad, g.direction, g.rect, g.text.as_str()));
        }
    }

    /// Glyphs with the given texts, each 10 wide on a row of its line, and their line and word-gap flags.
    fn page(glyphs: &[(&str, u32, bool)]) -> pdfcraft_render::PageText {
        let glyphs_out = glyphs
            .iter()
            .enumerate()
            .map(|(i, (text, line, _))| {
                let (x, y) = (i as f32 * 10.0, *line as f32 * 20.0 + (i % 2) as f32);
                let rect = [x, y, x + 10.0, y + 12.0];
                glyph_text(text, rect)
            })
            .collect();
        pdfcraft_render::PageText {
            glyphs: glyphs_out,
            line_of: glyphs.iter().map(|g| g.1).collect(),
            space_before: glyphs.iter().map(|g| g.2).collect(),
            truncated: false,
        }
    }

    fn glyph_text(text: &str, rect: [f32; 4]) -> pdfcraft_render::TextGlyph {
        let [x0, y0, x1, y1] = rect;
        pdfcraft_render::TextGlyph { text: text.to_owned(), rect, quad: [[x0, y1], [x1, y1], [x1, y0], [x0, y0]], direction: [1.0, 0.0] }
    }

    /// The methods we repeat give what PdfCraft's give, over every index and range of pages with word gaps, blank glyphs, ligatures,
    /// several lines and a line that comes back (so the same line number is not always one run).
    #[test]
    fn methods_we_repeat_agree_with_pdfcrafts() {
        let pages = [
            page(&[]),
            page(&[("a", 0, false)]),
            page(&[(" ", 0, false)]),
            page(&[("a", 0, false), ("b", 0, false), ("c", 0, true), ("d", 0, false), (" ", 0, false), ("e", 0, false), ("f", 0, true)]),
            page(&[
                ("f", 0, false),
                ("fi", 0, false),
                ("x", 1, false),
                ("y", 1, true),
                ("z", 1, false),
                ("p", 2, true),
                ("q", 2, false),
                ("r", 3, false),
            ]),
            // A glyph that starts a line carries a word gap flag, or not; both are read the same.
            page(&[("a", 0, true), ("b", 1, true), ("c", 1, false), ("d", 2, false), ("e", 0, false), ("f", 0, true)]),
            page(&[("", 0, false), ("a", 0, false), ("\u{a0}", 0, false), ("b", 0, false), ("\t", 1, false), ("c", 1, false)]),
        ];
        for theirs in &pages {
            let ours = PageText::from(theirs);
            let n = theirs.glyphs.len();
            assert_eq!(ours.is_empty(), theirs.is_empty());
            // Past the end as well as within it.
            for i in 0..n + 3 {
                assert_eq!(ours.word_at(i), theirs.word_at(i), "word_at({i}) of {theirs:?}");
                assert_eq!(ours.line_at(i), theirs.line_at(i), "line_at({i}) of {theirs:?}");
                for j in 0..n + 3 {
                    let range = i..j;
                    assert_eq!(ours.text_of(range.clone()), theirs.text_of(range.clone()), "text_of({range:?}) of {theirs:?}");
                    assert_eq!(ours.line_rects(range.clone()), theirs.line_rects(range.clone()), "line_rects({range:?}) of {theirs:?}");
                }
            }
        }
    }

    /// Our words and lines do not panic or differ when the per-glyph vectors are shorter than the glyphs, as PdfCraft's do not.
    #[test]
    fn words_and_lines_agree_when_the_flags_are_short() {
        let mut theirs = page(&[("a", 0, false), ("b", 0, false), ("c", 0, false), ("d", 1, false)]);
        theirs.space_before.truncate(2);
        theirs.line_of.truncate(3);
        let ours = PageText::from(&theirs);
        for i in 0..6 {
            assert_eq!(ours.word_at(i), theirs.word_at(i), "word_at({i})");
            assert_eq!(ours.line_at(i), theirs.line_at(i), "line_at({i})");
        }
    }

    /// What `expanded` gives back is what came in, so the delegated methods see the page PdfCraft found.
    #[test]
    fn delegated_methods_match_pdfcrafts_on_the_page_they_came_from() {
        let theirs = page(&[("t", 0, false), ("h", 0, false), ("e", 0, false), ("t", 0, true), ("h", 0, false), ("e", 1, false), ("n", 1, false)]);
        let ours = PageText::from(&theirs);
        assert_eq!(ours.find_opts("the", false, false), theirs.find_opts("the", false, false));
        assert_eq!(ours.find_opts("THE", true, true), theirs.find_opts("THE", true, true));
        assert!(!ours.find_opts("the", false, false).is_empty());
        for (x, y) in [(5.0, 5.0), (-10.0, -10.0), (500.0, 21.0), (35.0, 40.0)] {
            assert_eq!(ours.nearest(x, y), theirs.nearest(x, y), "nearest({x}, {y})");
        }
        let all: Vec<usize> = (0..7).collect();
        assert_eq!(ours.column_text(&all), theirs.column_text(&all));
        assert_eq!(PageText::default().nearest(1.0, 1.0), None);
    }
}
