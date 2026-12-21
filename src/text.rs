//! The text of a page as it is kept: PdfCraft's, made compact once it arrives, as every page of a long document is kept.

/// The glyphs of a page in reading order, with the line each is on and whether a word break comes before it. The texts of all glyphs
/// are one string, the boxes one list, and the em boxes of the few turned glyphs a short table, so a glyph costs about what its box does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageText {
    /// The text of every glyph, one after the other.
    chars: String,
    /// Where each glyph's text starts in `chars`, and where the last ends: one more than there are glyphs (none for an empty page).
    starts: Vec<u32>,
    /// The box of each glyph in page view space (points, y down): [x0, y0, x1, y1]. The bounding box of its em box.
    rects: Vec<[f32; 4]>,
    /// The glyphs whose em box is not the upright box their rect makes or that are not written left to right, by glyph index.
    turned: Vec<(u32, Turned)>,
    /// For each glyph: its line index (lines are in reading order, top to bottom). May be shorter than the glyphs.
    pub line_of: Vec<u32>,
    /// `true` when a word break precedes the glyph on the same line. May be shorter than the glyphs.
    pub space_before: Flags,
}

/// A list of flags, one bit each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flags {
    bits: Vec<u64>,
    len: usize,
}

impl Flags {
    /// The flag at `i`, `None` past the end.
    pub fn get(&self, i: usize) -> Option<bool> {
        (i < self.len).then(|| (self.bits[i / 64] >> (i % 64)) & 1 == 1)
    }

    /// Adds a flag at the end.
    pub fn push(&mut self, flag: bool) {
        if self.len.is_multiple_of(64) {
            self.bits.push(0);
        }
        self.len += 1;
        self.set(self.len - 1, flag);
    }

    /// Sets the flag at `i`; nothing past the end.
    pub fn set(&mut self, i: usize, flag: bool) {
        let Some(word) = self.bits.get_mut(i / 64).filter(|_| i < self.len) else { return };
        let bit = 1u64 << (i % 64);
        if flag { *word |= bit } else { *word &= !bit }
    }

    /// The flags as a list.
    pub fn to_vec(&self) -> Vec<bool> {
        (0..self.len).map(|i| self.get(i) == Some(true)).collect()
    }
}

impl FromIterator<bool> for Flags {
    fn from_iter<I: IntoIterator<Item = bool>>(flags: I) -> Self {
        let mut out = Self::default();
        for flag in flags {
            out.push(flag);
        }
        out.bits.shrink_to_fit();
        out
    }
}

/// One glyph of a page: a view into it. Its text is a character, or a few for a ligature.
#[derive(Clone, Copy, Debug)]
pub struct Glyph<'a> {
    pub text: &'a str,
    /// Box in page view space (points, y down): [x0, y0, x1, y1]. The bounding box of `quad`.
    pub rect: [f32; 4],
    turned: Option<&'a Turned>,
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

impl Glyph<'_> {
    /// The em box in page view space, as it is drawn: the start and end of its edge towards the next line, then the end and start
    /// of the opposite edge. `quad[0]` → `quad[1]` runs in the writing direction.
    pub fn quad(&self) -> [[f32; 2]; 4] {
        self.turned.map_or_else(|| upright(self.rect), |t| t.quad)
    }

    /// Unit vector of the writing direction in page view space (`[1, 0]`: left to right).
    pub fn direction(&self) -> [f32; 2] {
        self.turned.map_or(LEFT_TO_RIGHT, |t| t.direction)
    }
}

/// A glyph to put on a page, for tests to build pages from.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub struct TextGlyph {
    pub text: String,
    pub rect: [f32; 4],
    quad: [[f32; 2]; 4],
    direction: [f32; 2],
}

#[cfg(test)]
impl TextGlyph {
    /// A glyph with em box `quad` (see [`Glyph::quad`]) written in `direction`.
    pub fn new(text: impl AsRef<str>, rect: [f32; 4], quad: [[f32; 2]; 4], direction: [f32; 2]) -> Self {
        Self { text: text.as_ref().to_owned(), rect, quad, direction }
    }
}

impl PageText {
    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    /// How many glyphs there are.
    pub fn len(&self) -> usize {
        self.rects.len()
    }

    /// Glyph `i`, `None` past the end.
    pub fn glyph(&self, i: usize) -> Option<Glyph<'_>> {
        let rect = *self.rects.get(i)?;
        let text = self.chars.get(*self.starts.get(i)? as usize..*self.starts.get(i + 1)? as usize).unwrap_or_default();
        let turned = u32::try_from(i).ok().and_then(|k| self.turned.binary_search_by_key(&k, |t| t.0).ok()).map(|at| &self.turned[at].1);
        Some(Glyph { text, rect, turned })
    }

    /// Glyph `i`, which must exist as with indexing a list.
    pub fn at(&self, i: usize) -> Glyph<'_> {
        let turned = u32::try_from(i).ok().and_then(|k| self.turned.binary_search_by_key(&k, |t| t.0).ok()).map(|at| &self.turned[at].1);
        Glyph { text: &self.chars[self.starts[i] as usize..self.starts[i + 1] as usize], rect: self.rects[i], turned }
    }

    /// The glyphs in order.
    pub fn glyphs(&self) -> impl Iterator<Item = Glyph<'_>> {
        (0..self.len()).filter_map(|i| self.glyph(i))
    }

    /// The glyphs of `range`, those that exist.
    pub fn range(&self, range: std::ops::RangeInclusive<usize>) -> impl Iterator<Item = Glyph<'_>> {
        range.filter_map(|i| self.glyph(i))
    }

    /// Whether a word break precedes glyph `i`.
    pub fn has_space_before(&self, i: usize) -> bool {
        self.space_before.get(i) == Some(true)
    }

    /// Gives glyph `i` the box `rect`. A turned glyph keeps its em box; an upright glyph's em box follows the rect.
    pub fn set_rect(&mut self, i: usize, rect: [f32; 4]) {
        if let Some(r) = self.rects.get_mut(i) {
            *r = rect;
        }
    }

    /// Gives the glyphs `(index, text)` those texts.
    pub fn set_texts(&mut self, edits: impl IntoIterator<Item = (usize, String)>) {
        if self.is_empty() {
            return;
        }
        let edits: std::collections::HashMap<usize, String> = edits.into_iter().collect();
        let mut chars = String::with_capacity(self.chars.len());
        let mut starts = Vec::with_capacity(self.starts.len());
        for i in 0..self.len() {
            starts.push(chars.len() as u32);
            chars.push_str(edits.get(&i).map(String::as_str).or_else(|| self.glyph(i).map(|g| g.text)).unwrap_or_default());
        }
        starts.push(chars.len() as u32);
        (self.chars, self.starts) = (chars, starts);
    }

    /// Adds a glyph at the end.
    fn push_parts(&mut self, text: &str, rect: [f32; 4], quad: [[f32; 2]; 4], direction: [f32; 2]) {
        if self.starts.is_empty() {
            self.starts.push(0);
        }
        if quad != upright(rect) || direction != LEFT_TO_RIGHT {
            self.turned.push((self.rects.len() as u32, Turned { quad, direction }));
        }
        self.chars.push_str(text);
        self.starts.push(self.chars.len() as u32);
        self.rects.push(rect);
    }

    /// Adds a glyph at the end; the caller pushes the glyph's line and word gap.
    #[cfg(test)]
    pub fn push(&mut self, g: TextGlyph) {
        self.push_parts(&g.text, g.rect, g.quad, g.direction);
    }

    /// A page of these glyphs.
    #[cfg(test)]
    pub fn from_parts(glyphs: Vec<TextGlyph>, line_of: Vec<u32>, space_before: Vec<bool>) -> Self {
        let mut page = Self { line_of, space_before: space_before.into_iter().collect(), ..Self::default() };
        for g in glyphs {
            page.push(g);
        }
        page
    }

    /// The first and last glyph of the word glyph `i` is in. A word ends at a word gap, a line end or a blank glyph.
    pub fn word_at(&self, i: usize) -> Option<(usize, usize)> {
        self.glyph(i)?;
        let blank = |k: usize| self.glyph(k).is_none_or(|g| g.text.trim().is_empty());
        // No word gap or line change parts glyph `k` from glyph `k - 1`.
        let touching = |k: usize| k > 0 && self.space_before.get(k) == Some(false) && self.line_of.get(k - 1) == self.line_of.get(k);
        // Back over glyphs that touch the one after them, and forward over those that touch the one before; neither takes a
        // blank glyph in.
        let first = (1..=i).rev().take_while(|&k| touching(k) && !blank(k - 1)).last().map_or(i, |k| k - 1);
        let last = (i + 1..).take_while(|&k| touching(k) && !blank(k)).last().unwrap_or(i);
        Some((first, last))
    }

    /// The first and last glyph of the line glyph `i` is on (the glyphs of a line follow one another).
    pub fn line_at(&self, i: usize) -> Option<(usize, usize)> {
        self.glyph(i)?;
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
            let (Some(g), Some(&line)) = (self.glyph(i), self.line_of.get(i)) else { break };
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

    /// PdfCraft's form of this text, for those of its methods whose rules are not ours to repeat. It is built for the call and
    /// dropped after it: these run on a click, on each pointer move of a drag selection, on a copy of turned or right-to-left
    /// text, and once per page for each search.
    fn expanded(&self) -> pdfcraft_render::PageText {
        let glyphs = self
            .glyphs()
            .map(|g| pdfcraft_render::TextGlyph { text: g.text.to_owned(), rect: g.rect, quad: g.quad(), direction: g.direction() })
            .collect();
        pdfcraft_render::PageText { glyphs, line_of: self.line_of.clone(), space_before: self.space_before.to_vec(), truncated: false }
    }
}

impl From<&pdfcraft_render::PageText> for PageText {
    fn from(text: &pdfcraft_render::PageText) -> Self {
        let mut page = Self::default();
        page.chars.reserve(text.glyphs.iter().map(|g| g.text.len()).sum());
        page.rects.reserve(text.glyphs.len());
        page.starts.reserve(text.glyphs.len() + 1);
        for g in &text.glyphs {
            page.push_parts(&g.text, g.rect, g.quad, g.direction);
        }
        page.line_of = text.line_of.clone();
        page.space_before = text.space_before.iter().copied().collect();
        page.chars.shrink_to_fit();
        page.starts.shrink_to_fit();
        page.rects.shrink_to_fit();
        page.turned.shrink_to_fit();
        page.line_of.shrink_to_fit();
        page
    }
}

#[cfg(test)]
mod tests {
    use super::PageText;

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
        let kept = PageText::from(&page);
        assert_eq!(kept.len(), glyphs.len());
        for (i, g) in glyphs.iter().enumerate() {
            let k = kept.at(i);
            assert_eq!((k.quad(), k.direction(), k.rect, k.text), (g.quad, g.direction, g.rect, g.text.as_str()));
        }
    }

    /// Texts of every kind (a ligature, an empty text, a mark) and every turn, each kept apart from its neighbours.
    #[test]
    fn texts_and_turns_are_kept_with_the_glyph_they_belong_to() {
        let rect = [10.0, 20.0, 18.0, 32.0];
        let upright = [[10.0, 32.0], [18.0, 32.0], [18.0, 20.0], [10.0, 20.0]];
        let down = [[10.0, 20.0], [10.0, 32.0], [18.0, 32.0], [18.0, 20.0]];
        let texts = ["a", "fi", "", "\u{5d0}", "b", "ffl", "", "c"];
        let glyphs: Vec<_> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let (quad, direction) = match i % 3 {
                    0 => (upright, [1.0, 0.0]),
                    1 => (down, [0.0, 1.0]),
                    _ => (upright, [-1.0, 0.0]),
                };
                pdfcraft_render::TextGlyph { text: (*t).to_owned(), rect, quad, direction }
            })
            .collect();
        let theirs = pdfcraft_render::PageText { line_of: vec![0; 8], space_before: vec![false; 8], glyphs: glyphs.clone(), truncated: false };
        let kept = PageText::from(&theirs);
        for (i, g) in glyphs.iter().enumerate() {
            let k = kept.at(i);
            assert_eq!((k.text, k.rect, k.quad(), k.direction()), (g.text.as_str(), g.rect, g.quad, g.direction), "glyph {i}");
        }
        assert_eq!(kept.expanded(), theirs);
        assert!(kept.glyph(glyphs.len()).is_none());
        let empty = page(&[]);
        assert_eq!(PageText::from(&empty).expanded(), empty, "an empty page");
    }

    /// The word gaps are kept one by one over several words of the list, whichever the pattern, and a list shorter than the glyphs
    /// stays so.
    #[test]
    fn flags_round_trip_across_words_of_the_bit_list() {
        let n = 130;
        let flags = |len: usize| (0..len).map(|i| i % 3 == 0 || i == 64 || i == 129).collect::<Vec<_>>();
        for len in [0, 1, 63, 64, 65, 128, 130] {
            let theirs = pdfcraft_render::PageText {
                glyphs: (0..n).map(|i| glyph_text("x", [i as f32, 0.0, i as f32 + 1.0, 1.0])).collect(),
                line_of: (0..n as u32).collect(),
                space_before: flags(len),
                truncated: false,
            };
            let ours = PageText::from(&theirs);
            assert_eq!(ours.expanded(), theirs, "{len} flags");
            for i in 0..n + 2 {
                assert_eq!(ours.has_space_before(i), theirs.space_before.get(i).copied().unwrap_or(false), "flag {i} of {len}");
                assert_eq!(ours.word_at(i), theirs.word_at(i), "word_at({i}) with {len} flags");
            }
        }
    }

    /// Setting a flag, a box or a text changes that glyph and no other.
    #[test]
    fn editing_one_glyph_leaves_the_others() {
        let theirs = page(&[("a", 0, false), ("fi", 0, false), ("b", 0, true), ("c", 1, false)]);
        let mut ours = PageText::from(&theirs);
        ours.set_texts([(1, String::new()), (2, "xyz".to_owned())]);
        ours.set_rect(0, [1.0, 2.0, 3.0, 4.0]);
        let mut empty = PageText::default();
        empty.set_texts([(0, "x".to_owned())]);
        assert_eq!(empty, PageText::default());
        ours.space_before.set(3, true);
        let texts: Vec<&str> = ours.glyphs().map(|g| g.text).collect();
        assert_eq!(texts, ["a", "", "xyz", "c"]);
        assert_eq!(ours.at(0).rect, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(ours.at(3).rect, theirs.glyphs[3].rect);
        assert_eq!((0..4).map(|i| ours.has_space_before(i)).collect::<Vec<_>>(), [false, false, true, true]);
    }

    /// A box set on an upright glyph moves its em box; on a turned glyph the em box stays.
    #[test]
    fn a_new_box_moves_the_em_box_of_an_upright_glyph_only() {
        let (r, turned) = ([0.0, 0.0, 10.0, 10.0], [[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]]);
        let mut page = PageText::default();
        page.push(super::TextGlyph::new("a", r, super::upright(r), super::LEFT_TO_RIGHT));
        page.push(super::TextGlyph::new("b", r, turned, [0.0, 1.0]));
        let moved = [20.0, 20.0, 30.0, 30.0];
        page.set_rect(0, moved);
        page.set_rect(1, moved);
        assert_eq!(page.at(0).quad(), super::upright(moved));
        assert_eq!(page.at(1).quad(), turned);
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
        assert_eq!(PageText::default().nearest(1.0, 1.0), None);
    }

    /// A small deterministic xorshift generator, as the crate has no property-testing dependency.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    /// A page of random glyphs: texts of one to four bytes a character, ligatures, empty and blank texts; turned, mirrored and
    /// right-to-left glyphs scattered among upright ones (or none, or all); lines that come back; and flag lists that may be short.
    fn random_page(rng: &mut Rng) -> pdfcraft_render::PageText {
        const TEXTS: [&str; 14] = ["a", "B", "é", "ß", "中", "日本", "\u{1f600}", "e\u{301}", "ﬁ", "ffl", "", " ", "\u{5d0}", "Ω"];
        let n = rng.below(40);
        let turned_odds = [0, 1, 4, 8][rng.below(4)];
        let mut line = 0u32;
        let mut glyphs = Vec::with_capacity(n);
        let mut line_of = Vec::with_capacity(n);
        for i in 0..n {
            if rng.below(6) == 0 {
                line = if rng.below(4) == 0 { line.saturating_sub(1) } else { line + 1 };
            }
            let (x, y) = (i as f32 * 7.0 + rng.below(3) as f32, line as f32 * 14.0 + rng.below(2) as f32);
            let rect = [x, y, x + 6.0 + rng.below(4) as f32, y + 10.0];
            let [x0, y0, x1, y1] = rect;
            let (quad, direction) = if rng.below(8) < turned_odds {
                match rng.below(3) {
                    0 => ([[x1, y1], [x0, y1], [x0, y0], [x1, y0]], [-1.0, 0.0]),
                    1 => ([[x0, y0], [x0, y1], [x1, y1], [x1, y0]], [0.0, 1.0]),
                    _ => ([[x0, y1], [x1 - 1.0, y1], [x1, y0], [x0 + 1.0, y0]], [1.0, 0.0]),
                }
            } else {
                ([[x0, y1], [x1, y1], [x1, y0], [x0, y0]], [1.0, 0.0])
            };
            glyphs.push(pdfcraft_render::TextGlyph { text: TEXTS[rng.below(TEXTS.len())].to_owned(), rect, quad, direction });
            line_of.push(line);
        }
        let mut space_before: Vec<bool> = (0..n).map(|_| rng.below(4) == 0).collect();
        if rng.below(5) == 0 {
            space_before.truncate(rng.below(n + 1));
        }
        if rng.below(5) == 0 {
            line_of.truncate(rng.below(n + 1));
        }
        pdfcraft_render::PageText { glyphs, line_of, space_before, truncated: false }
    }

    /// On random pages of many-byte texts and scattered turned glyphs, every glyph reads back as it came in, and every method gives
    /// what PdfCraft's gives on the page it came from.
    #[test]
    fn random_pages_read_back_as_pdfcraft_gave_them() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for round in 0..300 {
            let theirs = random_page(&mut rng);
            let ours = PageText::from(&theirs);
            let n = theirs.glyphs.len();
            assert_eq!(ours.expanded(), theirs, "round {round}");
            assert_eq!(ours.len(), n);
            for i in 0..n + 2 {
                let (got, want) = (ours.glyph(i), theirs.glyphs.get(i));
                assert_eq!(got.map(|g| (g.text, g.rect, g.quad(), g.direction())), want.map(|g| (g.text.as_str(), g.rect, g.quad, g.direction)));
                assert_eq!(ours.has_space_before(i), theirs.space_before.get(i) == Some(&true), "round {round}, flag {i}");
                assert_eq!(ours.word_at(i), theirs.word_at(i), "round {round}, word_at({i})");
                assert_eq!(ours.line_at(i), theirs.line_at(i), "round {round}, line_at({i})");
                for j in [i, i + 1, i + 5, n, n + 2] {
                    assert_eq!(ours.line_rects(i..j), theirs.line_rects(i..j), "round {round}, line_rects({i}..{j})");
                    let want: Vec<&str> = (i..=j).filter_map(|k| theirs.glyphs.get(k)).map(|g| g.text.as_str()).collect();
                    assert_eq!(ours.range(i..=j).map(|g| g.text).collect::<Vec<_>>(), want, "round {round}, range({i}..={j})");
                }
            }
            for _ in 0..4 {
                let (x, y) = (rng.below(320) as f32 - 20.0, rng.below(120) as f32 - 10.0);
                assert_eq!(ours.nearest(x, y), theirs.nearest(x, y), "round {round}, nearest({x}, {y})");
            }
            if n > 0 {
                let from = rng.below(n);
                let needle: String = theirs.glyphs[from..(from + 1 + rng.below(3)).min(n)].iter().map(|g| g.text.as_str()).collect();
                for (case, whole) in [(false, false), (true, false), (false, true), (true, true)] {
                    assert_eq!(ours.find_opts(&needle, case, whole), theirs.find_opts(&needle, case, whole), "round {round}, {needle:?}");
                }
            }
        }
    }

    /// Text edits that make glyphs longer, shorter or empty change those glyphs alone, keep every box, turn and flag, take the last
    /// of two edits to one glyph (as setting it twice would), and pass over glyphs that do not exist.
    #[test]
    fn random_text_edits_change_only_the_glyphs_they_name() {
        let mut rng = Rng(0x2545_f491_4f6c_dd1d);
        let replacements = ["", "x", "ñandú", "½", "\u{1f600}\u{1f600}", "1/2"];
        for round in 0..300 {
            let mut want = random_page(&mut rng);
            let mut ours = PageText::from(&want);
            let n = want.glyphs.len();
            let edits: Vec<(usize, String)> = (0..rng.below(8)).map(|_| (rng.below(n + 3), replacements[rng.below(6)].to_owned())).collect();
            for (i, text) in &edits {
                if let Some(g) = want.glyphs.get_mut(*i) {
                    g.text.clone_from(text);
                }
            }
            ours.set_texts(edits);
            assert_eq!(ours.expanded(), want, "round {round}");
            assert_eq!(ours.glyphs().map(|g| g.text).collect::<String>(), want.glyphs.iter().map(|g| g.text.as_str()).collect::<String>());
            // A flag set past the end changes nothing.
            let before = ours.space_before.clone();
            ours.space_before.set(before.to_vec().len() + 1, true);
            assert_eq!(ours.space_before, before, "round {round}");
        }
    }
}
