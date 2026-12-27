//! Visual mode's text objects: a page's paragraphs and sentences, and what brackets and quotes hold, without a window.

use std::ops::Range;

use crate::layout::{Layout, Layouts};
use crate::reflow::{self, Join, spaced};
use crate::select::Shape;
use crate::text::{Glyph, PageText};
use crate::visual::{Pos, Texts, laid_out, pages_from};

/// The narrower of two columns is at least this much of the wider one for a paragraph to run from one into the next...
const SIMILAR_WIDTH: f32 = 0.8;
/// ...and the last line of the first ends this close to its right edge, as a share of its width.
const NEAR_EDGE: f32 = 0.15;
/// The most units one counted text object takes.
const MAX_COUNT: u32 = 10_000;

/// Words whose full stop does not end a sentence. "et al." is told apart from other words ending in "al.".
const ABBREVIATIONS: [&str; 21] = [
    "fig.", "figs.", "eq.", "eqs.", "sec.", "sect.", "ref.", "tab.", "thm.", "p.", "pp.", "e.g.", "i.e.", "cf.", "vs.", "dr.", "mr.", "mrs.",
    "prof.", "approx.", "resp.",
];

/// What a text object selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    Paragraph,
    Sentence,
    Brackets,
    SquareBrackets,
    Quotes,
    /// The brackets and what is inside them; `Brackets` is only the inside. The same for the two below.
    AroundBrackets,
    AroundSquareBrackets,
    AroundQuotes,
}

impl Object {
    fn noun(self) -> &'static str {
        match self {
            Object::Paragraph => "paragraph",
            Object::Sentence => "sentence",
            Object::Brackets | Object::AroundBrackets => "brackets",
            Object::SquareBrackets | Object::AroundSquareBrackets => "square brackets",
            Object::Quotes | Object::AroundQuotes => "quotes",
        }
    }

    /// Whether the delimiters are selected too.
    fn around(self) -> bool {
        matches!(self, Object::AroundBrackets | Object::AroundSquareBrackets | Object::AroundQuotes)
    }
}

/// A selection of visual mode: its two ends and its shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selected {
    pub anchor: Pos,
    pub caret: Pos,
    pub shape: Shape,
}

/// What the last text object made: the object and the selection. It counts only while the selection is still that one.
pub type Made = Option<(Object, Selected)>;

/// A page and a slot of its layout.
type Key = (usize, usize);
/// The first and last key of a paragraph, a sentence or a selection.
type Span = (Key, Key);
/// The units of a page as inclusive slot ranges, in order.
pub type Units = fn(&PageText, &Layout) -> Vec<(usize, usize)>;

/// One line of the layout: its number and the first and last slot of its ink.
struct LineSpan {
    line: usize,
    ink: Option<(usize, usize)>,
}

/// The lines of the page as `reflow::rows_of` cuts them: one for each run of glyphs with text on the same line.
fn line_spans(text: &PageText, layout: &Layout) -> (Vec<(usize, u32)>, Vec<LineSpan>) {
    let (mut glyphs, mut spans): (Vec<(usize, u32)>, Vec<LineSpan>) = (Vec::new(), Vec::new());
    for (slot, &i) in layout.order.iter().enumerate() {
        let Some(glyph) = text.glyph(i).filter(|g| !g.text.is_empty()) else { continue };
        let line = layout.line_of(i).unwrap_or(0);
        glyphs.push((i, line as u32));
        if spans.last().is_none_or(|s| s.line != line) {
            spans.push(LineSpan { line, ink: None });
        }
        if let Some(span) = spans.last_mut().filter(|_| !glyph.text.trim().is_empty()) {
            span.ink = Some((span.ink.map_or(slot, |ink| ink.0), slot));
        }
    }
    (glyphs, spans)
}

/// Whether a paragraph can run on from line `from` to line `to`: within one lane, or into a column of a similar width after a line
/// that reaches the edge of its own.
fn runs_on(layout: &Layout, from: usize, to: usize) -> bool {
    let (Some(a), Some(b)) = (layout.lane_of_line(from), layout.lane_of_line(to)) else { return false };
    if a == b {
        return true;
    }
    let (Some(left), Some(right), Some(last)) = (layout.lanes.get(a), layout.lanes.get(b), layout.lines.get(from)) else { return false };
    let (w, v) = (left.rect[2] - left.rect[0], right.rect[2] - right.rect[0]);
    w.min(v) >= SIMILAR_WIDTH * w.max(v) && last.rect[2] >= left.rect[2] - NEAR_EDGE * w
}

/// The paragraphs of a page. A heading and a list item are each a paragraph of their own.
pub fn paragraphs(text: &PageText, layout: &Layout) -> Vec<(usize, usize)> {
    let (glyphs, spans) = line_spans(text, layout);
    let mut rows = Vec::new();
    reflow::rows_of(text, glyphs, &mut rows);
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut before = None;
    for (span, join) in spans.iter().zip(reflow::joins(&rows)) {
        let (Some(join), Some((first, last))) = (join, span.ink) else { continue };
        let starts = match join {
            Join::Attached => false,
            Join::Line => before.is_some_and(|line| !runs_on(layout, line, span.line)),
            Join::Item | Join::Paragraph => true,
        };
        match out.last_mut().filter(|_| !starts) {
            Some(paragraph) => paragraph.1 = last,
            None => out.push((first, last)),
        }
        if join != Join::Attached {
            before = Some(span.line);
        }
    }
    out
}

/// The characters of the slots `first..=last`, each with its slot, with a space between lines and between words.
fn characters(text: &PageText, layout: &Layout, (first, last): (usize, usize)) -> Vec<(char, usize)> {
    let mut out = Vec::new();
    let mut previous: Option<(Option<usize>, Glyph)> = None;
    for slot in first..=last {
        let Some(&i) = layout.order.get(slot) else { break };
        let Some(glyph) = text.glyph(i).filter(|g| !g.text.is_empty()) else { continue };
        let line = layout.line_of(i);
        let vertical = glyph.direction()[1].abs() > glyph.direction()[0].abs();
        // A blank glyph that ends a line is the space already.
        let apart = previous.is_some_and(|(on, p)| on != line || spaced(text, i, p, glyph, vertical));
        if apart && out.last().is_some_and(|&(c, _): &(char, usize)| !c.is_whitespace()) {
            out.push((' ', slot));
        }
        previous = Some((line, glyph));
        out.extend(glyph.text.chars().map(|c| (c, slot)));
    }
    out
}

fn is_cjk_stop(c: char) -> bool {
    matches!(c, '。' | '！' | '？')
}

fn is_stop(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…') || is_cjk_stop(c)
}

/// Whether `c` closes a quote or a bracket, and so stays with the sentence it follows.
fn is_closer(c: char) -> bool {
    matches!(c, ')' | ']' | '}' | '"' | '\'' | '”' | '’' | '»' | '」' | '』' | '）' | '］')
}

/// The word that ends at `end`, without what opens it, and the index it starts at.
fn word_before(chars: &[(char, usize)], end: usize) -> (String, usize) {
    let start = chars[..end].iter().rposition(|c| c.0.is_whitespace()).map_or(0, |k| k + 1);
    let word: String = chars[start..=end].iter().map(|c| c.0).collect();
    (word.trim_start_matches(|c: char| !c.is_alphanumeric()).to_owned(), start)
}

/// Whether the full stop at `at` belongs to an abbreviation or an initial.
fn abbreviates(chars: &[(char, usize)], at: usize) -> bool {
    let (word, start) = word_before(chars, at);
    let initial = word.chars().count() == 2 && word.starts_with(char::is_uppercase);
    let et_al = word.eq_ignore_ascii_case("al.") && start >= 2 && word_before(chars, start - 2).0.eq_ignore_ascii_case("et");
    // "No." is a word of its own unless a number follows it.
    let number = word.eq_ignore_ascii_case("no.") && chars[at + 1..].iter().find(|c| !c.0.is_whitespace()).is_some_and(|c| c.0.is_ascii_digit());
    initial || et_al || number || ABBREVIATIONS.iter().any(|a| word.eq_ignore_ascii_case(a))
}

/// The index after the citation marks at `end`: numbers, lists and ranges of them, and groups in square brackets.
fn after_citations(chars: &[(char, usize)], mut end: usize) -> usize {
    while let Some(&(c, _)) = chars.get(end) {
        let marks = |c: char| c.is_numeric() || matches!(c, ',' | '-' | '–');
        let length = match c {
            '[' => chars[end..].iter().position(|c| c.0 == ']').map(|k| k + 1),
            c if c.is_numeric() => Some(chars[end..].iter().take_while(|c| marks(c.0)).count()),
            _ => None,
        };
        let Some(length) = length else { break };
        end += length;
    }
    end
}

/// Where the sentence that the stop at `at` may end is over: after the stops, closers and citation marks that follow it, if it ends
/// there at all.
fn sentence_break(chars: &[(char, usize)], at: usize) -> Option<usize> {
    let mut end = at + 1;
    let mut cjk = is_cjk_stop(chars[at].0);
    while let Some(&(c, _)) = chars.get(end).filter(|c| is_stop(c.0) || is_closer(c.0)) {
        cjk |= is_cjk_stop(c);
        end += 1;
    }
    if cjk {
        return Some(end);
    }
    // Bare numbers are not stepped over after a digit, so that a decimal stays whole; a bracket cannot be part of one.
    let worded = at > 0 && (chars[at - 1].0.is_alphabetic() || is_closer(chars[at - 1].0));
    if worded || chars.get(end).is_some_and(|c| c.0 == '[') {
        end = after_citations(chars, end);
        if chars[end - 1].0 == ']' {
            end += chars[end..].iter().take_while(|c| is_closer(c.0)).count();
        }
    }
    let spaced = chars.get(end).is_none_or(|c| c.0.is_whitespace());
    let next = chars[end..].iter().find(|c| !c.0.is_whitespace());
    let goes_on = next.is_some_and(|c| c.0.is_lowercase());
    (spaced && !goes_on && !(chars[at].0 == '.' && abbreviates(chars, at))).then_some(end)
}

/// The first and last slot of the characters that are not blank.
fn ink(chars: &[(char, usize)]) -> Option<(usize, usize)> {
    let mut slots = chars.iter().filter(|c| !c.0.is_whitespace()).map(|c| c.1);
    let first = slots.next()?;
    Some((first, slots.next_back().unwrap_or(first)))
}

/// The sentences of a page, each inside one paragraph.
pub fn sentences(text: &PageText, layout: &Layout) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for paragraph in paragraphs(text, layout) {
        let chars = characters(text, layout, paragraph);
        let (mut start, mut at) = (0, 0);
        while at < chars.len() {
            match is_stop(chars[at].0).then(|| sentence_break(&chars, at)).flatten() {
                Some(end) => {
                    out.extend(ink(&chars[start..end]));
                    (start, at) = (end, end);
                }
                None => at += 1,
            }
        }
        out.extend(ink(&chars[start..]));
    }
    out
}

/// What a selection covers, and whether the caret is its earlier end.
struct Covered {
    span: Span,
    backward: bool,
}

fn covered(texts: &Texts, layouts: &mut Layouts, anchor: Pos, caret: Pos, shape: Shape) -> Option<Covered> {
    let a = crate::select::key(texts, layouts, anchor)?;
    let c = crate::select::key(texts, layouts, caret)?;
    let (mut lo, mut hi) = (a.min(c), a.max(c));
    if shape == Shape::Lines {
        lo.1 = laid_out(texts, layouts, lo.0).and_then(|(_, l)| l.line_slots(lo.1)).map_or(lo.1, |l| l.0);
        hi.1 = laid_out(texts, layouts, hi.0).and_then(|(_, l)| l.line_slots(hi.1)).map_or(hi.1, |l| l.1);
    }
    Some(Covered { span: (lo, hi), backward: c < a })
}

/// The selection from the start of `span` to its end, with the caret on the end it was on.
fn ends(texts: &Texts, layouts: &mut Layouts, span: Span, backward: bool, shape: Shape) -> Option<Selected> {
    let mut pos = |(page, slot): Key| Some((page, *laid_out(texts, layouts, page)?.1.order.get(slot)?));
    let (first, last) = (pos(span.0)?, pos(span.1)?);
    let (anchor, caret) = if backward { (last, first) } else { (first, last) };
    Some(Selected { anchor, caret, shape })
}

fn page_units(texts: &Texts, layouts: &mut Layouts, page: usize, units: Units) -> Vec<Span> {
    let Some((text, layout)) = laid_out(texts, layouts, page) else { return Vec::new() };
    units(text, &layout).into_iter().map(|(a, b)| ((page, a), (page, b))).collect()
}

/// The `n`th unit wholly past `from`, or the farthest there is; `None` when there is none, or `n` is 0.
fn beyond(texts: &Texts, layouts: &mut Layouts, units: Units, from: Key, forward: bool, n: usize) -> Option<Span> {
    std::iter::once(from.0)
        .chain(pages_from(texts, from.0, forward))
        .flat_map(|page| {
            let mut all = page_units(texts, layouts, page, units);
            if !forward {
                all.reverse();
            }
            all
        })
        .filter(|u| if forward { u.0 > from } else { u.1 < from })
        .take(n)
        .last()
}

/// The units the selection touches, grown by the count; `None` when there is nothing to change.
fn grow(texts: &Texts, layouts: &mut Layouts, units: Units, selection: &Covered, count: Option<u32>) -> Option<Span> {
    let ((lo, hi), backward) = (selection.span, selection.backward);
    let n = count.unwrap_or(1).clamp(1, MAX_COUNT) as usize;
    let touched: Vec<Span> = (lo.0..=hi.0).flat_map(|p| page_units(texts, layouts, p, units)).filter(|u| u.1 >= lo && u.0 <= hi).collect();
    let (Some(&(start, _)), Some(&(_, end))) = (touched.first(), touched.last()) else {
        let next = beyond(texts, layouts, units, hi, true, 1)?;
        let last = beyond(texts, layouts, units, next.1, true, n - 1).unwrap_or(next);
        return Some((next.0, last.1));
    };
    let whole = lo <= start && end <= hi;
    let more = if whole { n } else { n.saturating_sub(touched.len()) };
    let far = beyond(texts, layouts, units, if backward { start } else { end }, !backward, more);
    match far {
        None if whole => None,
        None => Some((start, end)),
        Some(far) if backward => Some((far.0, end)),
        Some(far) => Some((start, far.1)),
    }
}

/// The pairs of a delimiter object among `chars`, as the indices of the opening and the closing character.
fn pairs(chars: &[(char, usize)], object: Object) -> Vec<(usize, usize)> {
    let kinds: &[(&[char], &[char])] = match object {
        Object::Brackets | Object::AroundBrackets => &[(&['(', '（'], &[')', '）'])],
        Object::SquareBrackets | Object::AroundSquareBrackets => &[(&['[', '［'], &[']', '］'])],
        Object::Quotes | Object::AroundQuotes => &[(&['“'], &['”']), (&['«'], &['»']), (&['"'], &['"'])],
        Object::Paragraph | Object::Sentence => &[],
    };
    let mut out = Vec::new();
    for (open, close) in kinds {
        let mut stack = Vec::new();
        for (k, &(c, _)) in chars.iter().enumerate() {
            // A straight quote closes when one is open, and opens otherwise.
            if close.contains(&c) && (!open.contains(&c) || !stack.is_empty()) {
                out.extend(stack.pop().map(|from| (from, k)));
            } else if open.contains(&c) {
                stack.push(k);
            }
        }
    }
    out
}

/// The characters a pair selects: with its delimiters, or only what is between them.
fn held((open, close): (usize, usize), around: bool) -> Range<usize> {
    if around { open..close + 1 } else { open + 1..close }
}

/// The pair to select: the `count`th around the caret's characters `at`, or further out than the pair that is `selected` already.
/// Around a pair whose inside is `selected`, the count starts at that pair; so does the inside of the pair `made_around`.
fn chosen(
    chars: &[(char, usize)],
    object: Object,
    at: (usize, usize),
    selected: Option<(usize, usize)>,
    made_around: bool,
    count: usize,
) -> Result<(usize, usize), String> {
    let mut around = pairs(chars, object);
    around.retain(|&(open, close)| open <= at.1 && close >= at.0);
    around.sort_by_key(|&(open, close)| close - open);
    let holding =
        |pairs: &[(usize, usize)], whole: bool| pairs.iter().copied().find(|&pair| selected.is_some() && ink(&chars[held(pair, whole)]) == selected);
    let done = if made_around { None } else { holding(&around, object.around()) };
    if let Some(done) = done {
        around.retain(|&(open, close)| open < done.0 && close > done.1);
    } else if (object.around() || made_around)
        && let Some(same) = holding(&around, !object.around())
    {
        around.retain(|&(open, close)| open <= same.0 && close >= same.1);
    }
    let further = done.is_some() || !around.is_empty();
    around
        .get(count - 1)
        .copied()
        .ok_or_else(|| if further { format!("no {} further out", object.noun()) } else { format!("no {} around the caret", object.noun()) })
}

/// The pair around the caret, or the text inside it, searched for in the caret's paragraph.
fn delimited(texts: &Texts, layouts: &mut Layouts, at: Selected, object: Object, count: Option<u32>, last: Made) -> Result<Option<Selected>, String> {
    let Some(selection) = covered(texts, layouts, at.anchor, at.caret, at.shape) else { return Ok(None) };
    let Some((page, slot)) = crate::select::key(texts, layouts, at.caret) else { return Ok(None) };
    let Some((text, layout)) = laid_out(texts, layouts, page) else { return Ok(None) };
    let paragraph = paragraphs(text, &layout).into_iter().find(|p| (p.0..=p.1).contains(&slot));
    let chars = paragraph.map(|p| characters(text, &layout, p)).unwrap_or_default();
    let mut on = chars.iter().enumerate().filter(|(_, c)| c.1 == slot).map(|(k, _)| k);
    let Some(first) = on.next() else { return Err(format!("no {} around the caret", object.noun())) };
    let caret = (first, on.next_back().unwrap_or(first));
    let (lo, hi) = selection.span;
    // Which end the caret is on does not matter: the ends may have been swapped since.
    let same = |m: Selected| m.shape == at.shape && [(at.anchor, at.caret), (at.caret, at.anchor)].contains(&(m.anchor, m.caret));
    let made = last.filter(|l| same(l.1)).map(|l| l.0);
    // One glyph is taken for the inside of a pair only if a text object selected it: a bare caret is not a selection.
    let bare = lo == hi && !object.around() && made.is_none();
    let selected = (!bare && lo.0 == page && hi.0 == page).then_some((lo.1, hi.1));
    let made_around = !object.around() && made.is_some_and(|m| m.around() && m.noun() == object.noun());
    let count = count.unwrap_or(1).clamp(1, MAX_COUNT) as usize;
    let (open, close) = chosen(&chars, object, caret, selected, made_around, count)?;
    let Some((from, to)) = ink(&chars[held((open, close), object.around())]) else { return Err(format!("nothing between the {}", object.noun())) };
    Ok(ends(texts, layouts, ((page, from), (page, to)), selection.backward, Shape::Stream))
}

/// What a text object makes of the selection `at`: `None` leaves it alone, and an error says why it can't.
pub fn select(
    texts: &Texts,
    layouts: &mut Layouts,
    at: Selected,
    object: Object,
    count: Option<u32>,
    last: Made,
) -> Result<Option<Selected>, String> {
    let units: Units = match object {
        Object::Paragraph => paragraphs,
        Object::Sentence => sentences,
        Object::Brackets | Object::SquareBrackets | Object::Quotes | Object::AroundBrackets | Object::AroundSquareBrackets | Object::AroundQuotes => {
            return delimited(texts, layouts, at, object, count, last);
        }
    };
    let Some(selection) = covered(texts, layouts, at.anchor, at.caret, at.shape) else { return Ok(None) };
    let span = grow(texts, layouts, units, &selection, count);
    Ok(span.and_then(|span| ends(texts, layouts, span, selection.backward, at.shape)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::text::TextGlyph;

    /// A page from lines of text at (x, y), glyphs 6 wide and 8 high.
    fn placed(lines: &[(&str, f32, f32)]) -> Option<Arc<PageText>> {
        let (mut glyphs, mut line_of, mut space_before) = (Vec::new(), Vec::new(), Vec::new());
        for (n, (s, x, y)) in lines.iter().enumerate() {
            for (c, ch) in s.chars().enumerate() {
                let x = x + c as f32 * 6.0;
                let quad = [[x, *y], [x + 6.0, *y], [x + 6.0, y + 8.0], [x, y + 8.0]];
                glyphs.push(TextGlyph::new(ch.to_string(), [x, *y, x + 6.0, y + 8.0], quad, [1.0, 0.0]));
                line_of.push(n as u32);
                space_before.push(false);
            }
        }
        Some(Arc::new(PageText::from_parts(glyphs, line_of, space_before)))
    }

    /// The text of each unit of the first page.
    fn read(texts: &Texts, units: Units) -> Vec<String> {
        let text = texts[0].as_deref().unwrap();
        let layout = Layout::of(text);
        units(text, &layout).into_iter().map(|u| characters(text, &layout, u).iter().map(|c| c.0).collect()).collect()
    }

    /// The text from the anchor to the caret of a selection of the first page.
    fn between(texts: &Texts, s: Selected) -> String {
        let text = texts[0].as_deref().unwrap();
        let layout = Layout::of(text);
        let (a, b) = (layout.slot_of(s.anchor.1).unwrap(), layout.slot_of(s.caret.1).unwrap());
        characters(text, &layout, (a.min(b), a.max(b))).iter().map(|c| c.0).collect()
    }

    fn on(glyph: usize) -> Selected {
        Selected { anchor: (0, glyph), caret: (0, glyph), shape: Shape::Stream }
    }

    #[test]
    fn a_sentence_does_not_end_at_an_abbreviation_an_initial_or_a_decimal() {
        let texts = [placed(&[("See Fig. 2, p. 4 and No. 5 by J. Doe et al. Then 3.14 (e.g. pi.) Next. and on", 0.0, 0.0)])];
        assert_eq!(read(&texts, sentences), ["See Fig. 2, p. 4 and No. 5 by J. Doe et al. Then 3.14 (e.g. pi.)", "Next. and on"]);
    }

    #[test]
    fn a_sentence_keeps_its_citation_mark_and_a_blank_at_a_line_end_is_one_space() {
        let texts = [placed(&[
            ("As shown.12 The p.12 Table and Fig.3 Then 3.14 Next by Smith et ", 0.0, 0.0),
            ("al. The end.[4, 5] In 1990.[4] (Left.[3]) Last", 0.0, 10.0),
        ])];
        assert_eq!(
            read(&texts, sentences),
            ["As shown.12", "The p.12 Table and Fig.3 Then 3.14 Next by Smith et al. The end.[4, 5]", "In 1990.[4]", "(Left.[3])", "Last"]
        );
    }

    #[test]
    fn a_paragraph_runs_into_the_next_column_only_from_a_full_line() {
        let full = "the walk reads this column to its foot";
        for (foot, count) in [(full, 1), ("the end.", 2)] {
            let mut lines: Vec<(&str, f32, f32)> = (0..7).map(|n| (full, 40.0, 40.0 + n as f32 * 12.0)).collect();
            lines.push((foot, 40.0, 40.0 + 7.0 * 12.0));
            lines.extend((0..8).map(|n| (full, 300.0, 40.0 + n as f32 * 12.0)));
            assert_eq!(read(&[placed(&lines)], paragraphs).len(), count, "{foot}");
        }
    }

    #[test]
    fn a_text_object_takes_the_whole_sentence_then_one_more_toward_the_caret() {
        let texts = [placed(&[("One two. Three. Four.", 0.0, 0.0)])];
        let mut layouts = Layouts::default();
        let mut pick = |at, count| select(&texts, &mut layouts, at, Object::Sentence, count, None).unwrap();
        let first = pick(on(10), None).unwrap();
        assert_eq!(between(&texts, first), "Three.");
        let more = pick(first, None).unwrap();
        assert_eq!(between(&texts, more), "Three. Four.");
        assert_eq!(pick(more, None), None, "nothing after the last sentence");
        let back = pick(Selected { anchor: first.caret, caret: first.anchor, ..first }, None).unwrap();
        assert_eq!(between(&texts, back), "One two. Three.");
        assert!(back.caret < back.anchor);
        assert_eq!(between(&texts, pick(on(0), Some(2)).unwrap()), "One two. Three.");
    }

    #[test]
    fn brackets_go_one_level_out_from_what_is_selected_already() {
        let texts = [placed(&[("x (a (bc) ) y () \"qr\"", 0.0, 0.0)])];
        let mut layouts = Layouts::default();
        let mut pick = |at, object| select(&texts, &mut layouts, at, object, None, None);
        let inner = pick(on(6), Object::Brackets).unwrap().unwrap();
        assert_eq!(between(&texts, inner), "bc");
        let outer = pick(inner, Object::Brackets).unwrap().unwrap();
        assert_eq!(between(&texts, outer), "a (bc)");
        assert_eq!(pick(outer, Object::Brackets), Err("no brackets further out".to_owned()));
        assert_eq!(pick(on(14), Object::Brackets), Err("nothing between the brackets".to_owned()));
        assert_eq!(pick(on(0), Object::SquareBrackets), Err("no square brackets around the caret".to_owned()));
        assert_eq!(between(&texts, pick(on(18), Object::Quotes).unwrap().unwrap()), "qr");
    }

    #[test]
    fn around_adds_the_delimiters_of_what_inside_selected_and_back_again() {
        let texts = [placed(&[("(a (b)) ()", 0.0, 0.0)])];
        let mut layouts = Layouts::default();
        let mut pick = |at, object| select(&texts, &mut layouts, at, object, None, None).unwrap().unwrap();
        let inner = pick(on(1), Object::Brackets);
        // The caret is on the ")" of the nested pair here.
        let outer = pick(inner, Object::AroundBrackets);
        assert_eq!(between(&texts, outer), "(a (b))");
        for at in [outer, Selected { anchor: outer.caret, caret: outer.anchor, ..outer }] {
            assert_eq!(between(&texts, pick(at, Object::Brackets)), "a (b)");
        }
        let nested = pick(on(4), Object::AroundBrackets);
        assert_eq!(between(&texts, pick(nested, Object::AroundBrackets)), "(a (b))");
        assert_eq!(between(&texts, pick(on(8), Object::AroundBrackets)), "()");
    }

    #[test]
    fn around_goes_a_level_out_each_time_and_a_count_goes_that_many() {
        let texts = [placed(&[("(p (q (rr) s) t)", 0.0, 0.0)])];
        let mut layouts = Layouts::default();
        let mut pick = |at, object, count| select(&texts, &mut layouts, at, object, count, None);
        let around = Object::AroundBrackets;
        let first = pick(on(7), around, None).unwrap().unwrap();
        let second = pick(first, around, None).unwrap().unwrap();
        let third = pick(second, around, None).unwrap().unwrap();
        assert_eq!([first, second, third].map(|s| between(&texts, s)), ["(rr)", "(q (rr) s)", "(p (q (rr) s) t)"]);
        assert_eq!(pick(third, around, None), Err("no brackets further out".to_owned()));
        assert_eq!(pick(on(7), around, Some(2)), Ok(Some(second)));
        assert_eq!(pick(first, around, Some(2)), Ok(Some(third)));
        assert_eq!(pick(on(7), around, Some(4)), Err("no brackets further out".to_owned()));
        // After the inside, the count starts at that same pair.
        let inside = pick(on(7), Object::Brackets, None).unwrap().unwrap();
        assert_eq!(pick(inside, around, Some(2)), Ok(Some(second)));
    }

    #[test]
    fn a_paragraph_ends_at_a_gap_at_an_indent_and_at_each_list_item() {
        let full = "the walk reads this line to the end";
        let gap = [(full, 40.0, 0.0), (full, 40.0, 10.0), (full, 40.0, 20.0), (full, 40.0, 42.0), (full, 40.0, 52.0)];
        assert_eq!(read(&[placed(&gap)], paragraphs).len(), 2, "a gap");
        let indent = [(full, 40.0, 0.0), (full, 40.0, 10.0), ("The end of it.", 40.0, 20.0), ("A new one starts", 56.0, 30.0), (full, 40.0, 40.0)];
        let found = read(&[placed(&indent)], paragraphs);
        assert_eq!(found.len(), 2, "an indent: {found:?}");
        assert!(found[1].starts_with("A new one"), "{found:?}");
        let list = [(full, 40.0, 0.0), ("\u{2022} apples", 40.0, 10.0), ("\u{2022} pears", 40.0, 20.0)];
        let found = read(&[placed(&list)], paragraphs);
        assert_eq!(found.len(), 3, "list items: {found:?}");
    }

    #[test]
    fn a_paragraph_does_not_run_on_into_a_narrow_margin_note() {
        let full = "the walk reads this column to its foot";
        let mut lines: Vec<(&str, f32, f32)> = (0..8).map(|n| (full, 40.0, 40.0 + n as f32 * 12.0)).collect();
        lines.extend((0..8).map(|n| ("an aside, noted", 310.0, 40.0 + n as f32 * 12.0)));
        let found = read(&[placed(&lines)], paragraphs);
        assert!(found.len() > 1, "{found:?}");
        assert!(found.iter().all(|p| !(p.contains("walk") && p.contains("aside"))), "{found:?}");
    }

    /// Two paragraphs of two lines each.
    fn two_paragraphs() -> Option<Arc<PageText>> {
        placed(&[
            ("one two. Three", 0.0, 0.0),
            ("four five six.", 0.0, 10.0),
            ("seven eight go", 0.0, 40.0),
            ("nine ten done.", 0.0, 50.0),
            ("eleven twelve", 0.0, 80.0),
            ("to the end now.", 0.0, 90.0),
        ])
    }

    #[test]
    fn a_selection_grows_to_each_paragraph_it_touches_and_adds_no_other() {
        let texts = [two_paragraphs()];
        let mut layouts = Layouts::default();
        let all = read(&texts, paragraphs);
        for count in [None, Some(2)] {
            // From inside the first paragraph into the second, then the same backwards.
            for (anchor, caret) in [(5, 30), (30, 5)] {
                let at = Selected { anchor: (0, anchor), caret: (0, caret), shape: Shape::Stream };
                let to = select(&texts, &mut layouts, at, Object::Paragraph, count, None).unwrap().unwrap();
                assert_eq!(between(&texts, to), all[..2].join(" "), "{count:?}");
                assert_eq!(to.caret < to.anchor, caret < anchor, "the caret stays on its end");
            }
        }
    }

    #[test]
    fn a_line_selection_stays_one_and_becomes_a_character_selection_only_inside_a_pair() {
        let texts = [placed(&[("see (this) now", 0.0, 0.0), ("and that here.", 0.0, 10.0), ("Another one.", 0.0, 40.0)])];
        let mut layouts = Layouts::default();
        let at = Selected { shape: Shape::Lines, ..on(6) };
        let paragraph = select(&texts, &mut layouts, at, Object::Paragraph, None, None).unwrap().unwrap();
        assert_eq!(paragraph.shape, Shape::Lines);
        assert_eq!(between(&texts, paragraph), read(&texts, paragraphs)[0]);
        let inside = select(&texts, &mut layouts, at, Object::Brackets, None, None).unwrap().unwrap();
        assert_eq!((between(&texts, inside), inside.shape), ("this".to_owned(), Shape::Stream));
    }

    #[test]
    fn adding_a_paragraph_goes_on_to_the_next_page_but_not_past_one_that_has_not_arrived() {
        let page = |s| placed(&[(s, 0.0, 0.0)]);
        let mut texts = vec![page("first page."), page(""), page("third page.")];
        let mut layouts = Layouts::default();
        let whole = select(&texts, &mut layouts, on(0), Object::Paragraph, None, None).unwrap().unwrap();
        let more = select(&texts, &mut layouts, whole, Object::Paragraph, None, None).unwrap().unwrap();
        assert_eq!((more.anchor, more.caret.0), (whole.anchor, 2), "past a page without text");
        texts[1] = None;
        assert_eq!(select(&texts, &mut Layouts::default(), whole, Object::Paragraph, None, None), Ok(None));
    }

    #[test]
    fn a_sentence_runs_over_lines_and_takes_what_closes_after_its_stop() {
        let texts = [placed(&[("He said \u{201c}go.\u{201d} (Then he", 0.0, 0.0), ("left.) The end", 0.0, 10.0)])];
        assert_eq!(read(&texts, sentences), ["He said \u{201c}go.\u{201d}", "(Then he left.)", "The end"]);
    }

    #[test]
    fn a_pair_is_found_from_either_delimiter_and_not_from_between_two_pairs_or_an_unclosed_one() {
        let line = "a) (b (c) d \"e\" or \u{201c}f\u{201d} [g]";
        let texts = [placed(&[(line, 0.0, 0.0)])];
        let mut layouts = Layouts::default();
        let glyph = |c: char| line.chars().position(|x| x == c).unwrap();
        let mut pick = |g, object| select(&texts, &mut layouts, on(g), object, None, None).map(|to| between(&texts, to.unwrap()));
        for (at, object, inside) in [
            (glyph('c') - 1, Object::Brackets, "c"),
            (glyph('c') + 1, Object::Brackets, "c"),
            (glyph('"'), Object::Quotes, "e"),
            (glyph('\u{201d}'), Object::Quotes, "f"),
            (glyph('['), Object::SquareBrackets, "g"),
        ] {
            assert_eq!(pick(at, object), Ok(inside.to_owned()), "{at}");
        }
        assert!(pick(glyph('b'), Object::Brackets).is_err(), "its bracket is never closed");
        assert!(pick(glyph('r'), Object::Quotes).is_err(), "between a closing and an opening quote");
    }

    #[test]
    fn a_pair_is_not_looked_for_outside_the_carets_paragraph() {
        let lines = [("first line here", 0.0, 0.0), ("open (here and", 0.0, 10.0), ("close) there.", 0.0, 40.0), ("last line here", 0.0, 50.0)];
        let texts = [placed(&lines)];
        assert_eq!(read(&texts, paragraphs).len(), 2);
        assert!(select(&texts, &mut Layouts::default(), on(22), Object::Brackets, None, None).is_err());
    }

    #[test]
    fn what_a_text_object_made_counts_as_selected_but_a_bare_caret_does_not() {
        let texts = [placed(&[("[1] ((x))", 0.0, 0.0)])];
        let mut layouts = Layouts::default();
        let mut pick = |at, object, last| select(&texts, &mut layouts, at, object, None, last);
        let square = Object::SquareBrackets;
        let one = pick(on(1), square, None).unwrap().unwrap();
        assert_eq!(between(&texts, one), "1");
        assert_eq!(pick(one, square, Some((square, one))), Err("no square brackets further out".to_owned()));
        let around = pick(on(6), Object::AroundBrackets, None).unwrap().unwrap();
        let inside = pick(around, Object::Brackets, Some((Object::AroundBrackets, around))).unwrap().unwrap();
        assert_eq!((between(&texts, around), between(&texts, inside)), ("(x)".to_owned(), "x".to_owned()));
        let swapped = Selected { anchor: around.caret, caret: around.anchor, ..around };
        let inside = pick(swapped, Object::Brackets, Some((Object::AroundBrackets, around))).unwrap().unwrap();
        assert_eq!(between(&texts, inside), "x", "swapping ends keeps the same pair");
    }
}
