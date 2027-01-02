//! Smart jump: what a reference written as plain text, such as "Figure 3" or "[12]", points at.
use std::collections::HashSet;
use std::ops::Range;

use crate::text::PageText;
use crate::whole::is_mark;

/// The kinds of thing a document numbers and refers to by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Figure,
    Table,
    Section,
    Chapter,
    Appendix,
    Equation,
    Algorithm,
    Listing,
    Theorem,
    Lemma,
    Proposition,
    Corollary,
    Definition,
    Remark,
    Example,
}

/// How each kind is written, lower case and without a trailing full stop.
const NAMES: &[(&str, Kind)] = &[
    ("figure", Kind::Figure),
    ("figures", Kind::Figure),
    ("fig", Kind::Figure),
    ("figs", Kind::Figure),
    ("table", Kind::Table),
    ("tables", Kind::Table),
    ("tab", Kind::Table),
    ("section", Kind::Section),
    ("sections", Kind::Section),
    ("sec", Kind::Section),
    ("secs", Kind::Section),
    ("chapter", Kind::Chapter),
    ("chapters", Kind::Chapter),
    ("ch", Kind::Chapter),
    ("appendix", Kind::Appendix),
    ("app", Kind::Appendix),
    ("equation", Kind::Equation),
    ("equations", Kind::Equation),
    ("eq", Kind::Equation),
    ("eqs", Kind::Equation),
    ("algorithm", Kind::Algorithm),
    ("algorithms", Kind::Algorithm),
    ("alg", Kind::Algorithm),
    ("listing", Kind::Listing),
    ("listings", Kind::Listing),
    ("theorem", Kind::Theorem),
    ("theorems", Kind::Theorem),
    ("thm", Kind::Theorem),
    ("lemma", Kind::Lemma),
    ("lemmas", Kind::Lemma),
    ("lem", Kind::Lemma),
    ("proposition", Kind::Proposition),
    ("propositions", Kind::Proposition),
    ("prop", Kind::Proposition),
    ("corollary", Kind::Corollary),
    ("corollaries", Kind::Corollary),
    ("cor", Kind::Corollary),
    ("definition", Kind::Definition),
    ("definitions", Kind::Definition),
    ("def", Kind::Definition),
    ("remark", Kind::Remark),
    ("remarks", Kind::Remark),
    ("example", Kind::Example),
    ("examples", Kind::Example),
    ("ex", Kind::Example),
];

/// A reference found in the text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Reference {
    /// `[12]` or `[Knu84]`: a bibliography entry by its key.
    Citation(String),
    /// `Smith et al., 2020`: a bibliography entry by its first author and year.
    AuthorYear { name: String, year: String },
    /// `Figure 3`, or a bare `(3)` for an equation.
    Labelled { kind: Kind, number: String },
}

impl Reference {
    /// As it is shown in messages.
    pub fn describe(&self) -> String {
        match self {
            Self::Citation(key) => format!("[{key}]"),
            Self::AuthorYear { name, year } => format!("{name} {year}"),
            Self::Labelled { kind, number } => format!("{kind:?} {number}").to_lowercase(),
        }
    }
}

/// A reference and the characters of the line it takes up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub range: Range<usize>,
    pub reference: Reference,
}

/// One line of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// The top of the line, in page points.
    pub y: f32,
    /// The left of the line's first glyph, in page points.
    pub x: f32,
    /// The glyph each character of `text` came from.
    pub glyphs: Vec<usize>,
    /// How far the last word is set apart: the gap before it as a multiple of the median of the line's other word spaces.
    /// `None` when the line has no other space to compare it with.
    pub spacing: Option<f32>,
}

impl Line {
    /// Gives back the room its lists grew by, for a line that is kept.
    pub fn shrink(&mut self) {
        self.text.shrink_to_fit();
        self.glyphs.shrink_to_fit();
    }
}

/// A reference written on a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    /// The line of the page it is on.
    pub line: usize,
    pub found: Found,
}

/// The references written on a page with these `lines`, in reading order: what `mentioned` and `places_of` look through.
pub fn written_on(lines: &[Line]) -> Vec<Written> {
    lines.iter().enumerate().flat_map(|(line, l)| references_in(&l.text).into_iter().map(move |found| Written { line, found })).collect()
}

/// The line a destination at `y` points at, as an index into each line's box `[x0, y0, x1, y1]`, in page points.
/// Destinations often sit on the baseline, so a line holds `y` from its top down to about its baseline (the bottom less
/// a fifth of its height), and of the lines holding `y` the one with the greatest top is taken. Failing that, the line
/// just below if its top is within three times its own height of `y`; otherwise `None`.
pub fn snap_to_line(lines: &[[f32; 4]], y: f32) -> Option<usize> {
    let lines = lines.iter().enumerate();
    let holding = lines.clone().filter(|(_, l)| l[1] <= y && y <= l[3] - 0.2 * (l[3] - l[1])).max_by(|a, b| a.1[1].total_cmp(&b.1[1]));
    let below = || lines.filter(|(_, l)| l[1] > y && l[1] - y <= 3.0 * (l[3] - l[1])).min_by(|a, b| a.1[1].total_cmp(&b.1[1]));
    holding.or_else(below).map(|(i, _)| i)
}

/// The line a destination at `x`, `y` points at, as an index into each line's box and writing direction, in page points.
/// A line written down the page that holds the point is taken first: `y` alone, which runs along such a line, never finds
/// one. Otherwise the lines written across are snapped to by `y`, and `x` only chooses within the row found, a line of it
/// that holds both: a column beside the one meant is not taken for it, while a centred heading or equation that `x`
/// misses is still found. A slanted line, such as a watermark across the page, is never taken: its box covers the page.
pub fn snap_line(lines: &[([f32; 4], [f32; 2])], x: Option<f32>, y: f32) -> Option<usize> {
    /// How far outside a line's box a point may be and still be on it, in points.
    const SLACK: f32 = 1.0;
    let holds = |i: usize, at: f32, lo: usize, hi: usize| lines[i].0[lo] - SLACK <= at && at <= lines[i].0[hi] + SLACK;
    if let Some(x) = x
        && let Some(down) = (0..lines.len()).find(|&i| is_down(lines[i].1) && holds(i, x, 0, 2) && holds(i, y, 1, 3))
    {
        return Some(down);
    }
    let across: Vec<usize> = (0..lines.len()).filter(|&i| is_across(lines[i].1)).collect();
    let boxes: Vec<[f32; 4]> = across.iter().map(|&i| lines[i].0).collect();
    let found = across[snap_to_line(&boxes, y)?];
    let [_, top, _, bottom] = lines[found].0;
    let in_row = |i: &usize| lines[*i].0[1] < bottom && top < lines[*i].0[3];
    let beside = |x: f32| across.iter().copied().filter(in_row).find(|&i| holds(i, x, 0, 2) && lines[i].0[1] <= y && y <= lines[i].0[3]);
    Some(x.and_then(beside).unwrap_or(found))
}

/// A line of a page with its box and writing direction, as [`line_box`] has them.
pub type BoxedLine = (String, [f32; 4], [f32; 2]);

/// The box and direction of the heading among a page's `lines` that `entry` names: the lines of text under a link, such as
/// an entry of a printed contents, its dot leaders and page number ignored. A heading is one whole line, or a few that
/// follow each other closely, reading exactly as the entry does, whatever their case and spacing. Of several, only one in
/// clearly larger type than the rest is taken. `None` without a clear match, or for an entry with hardly any letters.
pub fn heading_named(entry: &[String], lines: &[BoxedLine]) -> Option<([f32; 4], [f32; 2])> {
    let mut found = entry_names(entry).iter().map(|name| headings_reading(name, lines)).find(|found| !found.is_empty())?;
    found.sort_by(|a, b| b.2.total_cmp(&a.2));
    let clear = found.get(1).is_none_or(|next| found[0].2 > 1.15 * next.2);
    clear.then(|| (found[0].0, found[0].1))
}

/// What an entry may call its target, the likelier first: all of it, in case it ends in a number of its own, then without
/// its leaders and page number. The entry ends at its first line that has either, as a description may follow it.
fn entry_names(entry: &[String]) -> Vec<String> {
    /// A contents entry wraps over no more lines than this.
    const MOST: usize = 3;
    let (mut whole, mut bare) = (Vec::new(), Vec::new());
    let entry = &entry[..entry.len().min(MOST)];
    for (i, line) in entry.iter().enumerate() {
        // A number that ends a line without leaders is the title's own if the leaders come on a later line.
        let wraps = !has_leaders(line) && entry[i + 1..].iter().any(|l| has_leaders(l));
        let title = if wraps { line.as_str() } else { without_leaders(line) };
        whole.push(line.as_str());
        bare.push(title);
        if title.len() < line.trim_end().len() && bare.iter().any(|t| !t.is_empty()) {
            break;
        }
    }
    let named = |lines: Vec<&str>| plain(&lines.join(" "));
    let enough = |name: &String| name.chars().filter(|c| c.is_alphabetic()).count() >= 3;
    [named(whole), named(bare)].into_iter().filter(enough).collect()
}

/// `line` without the dot leaders and page number that end an entry of a printed contents.
fn without_leaders(line: &str) -> &str {
    let is_leader = |c: char| c.is_whitespace() || matches!(c, '.' | '·' | '…');
    let line = line.trim_end();
    let unnumbered = line.trim_end_matches(|c: char| c.is_ascii_digit());
    let title = unnumbered.trim_end_matches(is_leader);
    let tail = &unnumbered[title.len()..];
    // A number is a page's when it stands apart: not the last part of `2.0`, say.
    let numbered = unnumbered.len() < line.len() && (unnumbered.is_empty() || tail.ends_with(char::is_whitespace) || dotted(tail));
    if numbered || (unnumbered.len() == line.len() && dotted(tail)) { title } else { line }
}

/// Whether `line` ends in dot leaders, with or without a page number after them.
fn has_leaders(line: &str) -> bool {
    let line = line.trim_end();
    dotted(&line[without_leaders(line).len()..])
}

/// Whether `tail`, the end of a line, has dot leaders in it.
fn dotted(tail: &str) -> bool {
    tail.contains('…') || tail.chars().filter(|c| matches!(c, '.' | '·')).count() >= 2
}

/// `text` in lower case with single spaces.
fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The box, direction and type size of every run of lines that reads as `name`.
fn headings_reading(name: &str, lines: &[BoxedLine]) -> Vec<([f32; 4], [f32; 2], f32)> {
    (0..lines.len()).filter_map(|first| heading_from(name, &lines[first..])).collect()
}

/// The box and direction of the heading that reads as `name` and starts with the first of `lines`, and the size of that
/// line's type.
fn heading_from(name: &str, lines: &[BoxedLine]) -> Option<([f32; 4], [f32; 2], f32)> {
    let (first, mut rect, direction) = lines.first()?.clone();
    let mut read = plain(&first);
    if read.is_empty() {
        return None;
    }
    let size = thickness(rect, direction);
    let mut rest = lines.windows(2);
    while read != name {
        let [above, below] = rest.next()? else { return None };
        if !name.starts_with(&read) || !continues(above, below) {
            return None;
        }
        read = plain(&format!("{read} {}", below.0));
        let b = below.1;
        rect = [rect[0].min(b[0]), rect[1].min(b[1]), rect[2].max(b[2]), rect[3].max(b[3])];
    }
    Some((rect, direction, size))
}

/// The size of a line's type, as near as its box tells.
fn thickness(rect: [f32; 4], direction: [f32; 2]) -> f32 {
    if is_down(direction) { rect[2] - rect[0] } else { rect[3] - rect[1] }
}

/// Whether `below` can be the next line of a heading that `above` is a line of: in type of the same size, and close to it.
fn continues(above: &BoxedLine, below: &BoxedLine) -> bool {
    let (a, b) = (thickness(above.1, above.2), thickness(below.1, below.2));
    let apart = |lo: usize, hi: usize| (below.1[lo] - above.1[hi]).max(above.1[lo] - below.1[hi]);
    a.max(b) <= 1.15 * a.min(b) && apart(0, 2).max(apart(1, 3)) <= a.max(b)
}

/// How close to the page's axes a direction must be to count as written across or down it, as for the lanes of a layout.
const STRAIGHT: f32 = 0.9;

/// Whether a line written along `direction` runs across the page.
fn is_across(direction: [f32; 2]) -> bool {
    direction[0].abs() >= STRAIGHT
}

/// Whether a line written along `direction` runs down the page.
fn is_down(direction: [f32; 2]) -> bool {
    direction[1].abs() >= STRAIGHT
}

/// The box `[x0, y0, x1, y1]` of each line of a page that a destination can point at, in page points, with the direction most
/// of its glyphs are written in: across, down, or else slanted. Lines of only symbols are left out: a tall bracket is a line
/// of its own, and starts above the line of text it is in. One with a mark such as `(∗)` is kept, as it can label an equation.
pub fn line_boxes(text: &PageText) -> Vec<([f32; 4], [f32; 2])> {
    let worded = |line: &&Line| line.text.contains(|c: char| c.is_alphanumeric() || is_mark(c));
    lines_of(text).iter().filter(worded).filter_map(|line| line_box(text, line)).collect()
}

/// The box and direction of one `line` of `text`, as [`line_boxes`] has them.
pub fn line_box(text: &PageText, line: &Line) -> Option<([f32; 4], [f32; 2])> {
    let glyphs: Vec<_> = line.glyphs.iter().filter_map(|g| text.glyph(*g)).collect();
    let rect = glyphs.iter().map(|g| g.rect).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
    let most = |straight: fn([f32; 2]) -> bool| 2 * glyphs.iter().filter(|g| straight(g.direction())).count() > glyphs.len();
    let direction = if most(is_across) {
        [1.0, 0.0]
    } else if most(is_down) {
        [0.0, 1.0]
    } else {
        [std::f32::consts::FRAC_1_SQRT_2; 2]
    };
    Some((rect, direction))
}

/// Whether a click at `at` was meant for the glyph in `rect`: on it, or within half its height. The
/// nearest glyph alone won't do, as it can be far across an empty part of the page.
pub fn touches(rect: [f32; 4], at: [f32; 2]) -> bool {
    let reach = (rect[3] - rect[1]).abs() / 2.0;
    let near = |a: f32, b: f32, value: f32| value >= a.min(b) - reach && value <= a.max(b) + reach;
    near(rect[0], rect[2], at[0]) && near(rect[1], rect[3], at[1])
}

/// The lines of a page, in reading order.
pub fn lines_of(text: &PageText) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut gaps: Vec<Vec<f32>> = Vec::new();
    let mut current = None;
    // The last glyph of the line that is not blank, and whether a word break has come since: some PDFs draw their spaces as
    // glyphs, and a word gap is measured between the words on either side of them.
    let (mut inked, mut broken): (Option<[f32; 4]>, bool) = (None, false);
    for (index, glyph) in text.glyphs().enumerate() {
        let number = text.line_of.get(index).copied();
        if current != Some(number) || lines.is_empty() {
            current = Some(number);
            lines.push(Line { text: String::new(), y: glyph.rect[1], x: glyph.rect[0], glyphs: Vec::new(), spacing: None });
            gaps.push(Vec::new());
            (inked, broken) = (None, false);
        }
        let Some(line) = lines.last_mut() else { continue };
        let spaced = text.has_space_before(index);
        if !line.text.is_empty() && spaced {
            line.text.push(' ');
            line.glyphs.push(index);
        }
        if glyph.text.trim().is_empty() {
            broken = true;
        } else {
            if let Some(before) = inked.filter(|_| spaced || broken)
                && let Some(gaps) = gaps.last_mut()
            {
                gaps.push(gap_between(before, glyph.rect));
            }
            (inked, broken) = (Some(glyph.rect), false);
        }
        for c in glyph.text.chars() {
            line.text.push(c);
            line.glyphs.push(index);
        }
    }
    for (line, gaps) in lines.iter_mut().zip(&gaps) {
        line.spacing = last_gap_ratio(gaps);
    }
    lines
}

/// The space between two boxes side by side, whichever comes first, as right-to-left text puts the later one on the left.
fn gap_between(a: [f32; 4], b: [f32; 4]) -> f32 {
    (b[0] - a[2]).max(a[0] - b[2])
}

/// The last of a line's word gaps as a multiple of the median of the others, or `None` without others to compare it with.
fn last_gap_ratio(gaps: &[f32]) -> Option<f32> {
    let (last, others) = gaps.split_last()?;
    let mut others = others.to_vec();
    others.sort_by(f32::total_cmp);
    let median = *others.get(others.len() / 2)?;
    (median > 0.0).then(|| last / median)
}

struct Word {
    text: String,
    start: usize,
    end: usize,
}

fn words_of(line: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut current: Option<Word> = None;
    for (at, c) in line.chars().enumerate() {
        if c.is_whitespace() {
            words.extend(current.take());
        } else {
            let word = current.get_or_insert_with(|| Word { text: String::new(), start: at, end: at });
            word.text.push(c);
            word.end = at + 1;
        }
    }
    words.extend(current);
    words
}

/// A word without the punctuation around it.
fn bare(word: &str) -> &str {
    word.trim_matches(|c: char| "(),;:.[]".contains(c))
}

/// Digits with an optional letter after them, as in `12` or `12a`.
fn is_numeral(part: &str) -> bool {
    let digits = part.trim_end_matches(|c: char| c.is_ascii_lowercase());
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) && part.len() <= digits.len() + 1
}

/// `3`, `3.1`, `3b`, `A`, `A.1`, or a roman numeral such as `IV`.
fn is_number(text: &str) -> bool {
    if !text.is_empty() && text.chars().all(|c| "IVX".contains(c)) {
        return true;
    }
    let mut parts = text.split('.');
    let first = parts.next().unwrap_or("");
    let lettered = first.len() == 1 && first.chars().all(|c| c.is_ascii_uppercase());
    (lettered || is_numeral(first)) && parts.all(is_numeral)
}

fn kind_named(word: &str) -> Option<Kind> {
    let name = word.trim_start_matches(['(', '[']).trim_end_matches('.').to_lowercase();
    NAMES.iter().find(|(n, _)| *n == name).map(|(_, kind)| *kind)
}

/// `Figure 3` and `§3.1`, with the number of words they take.
fn labelled(words: &[Word], i: usize) -> Option<(Found, usize)> {
    let word = words.get(i)?;
    if let Some(rest) = word.text.trim_start_matches('(').strip_prefix('§').map(bare).filter(|r| is_number(r)) {
        let reference = Reference::Labelled { kind: Kind::Section, number: rest.to_owned() };
        return Some((Found { range: word.start..word.end, reference }, 1));
    }
    let kind = kind_named(&word.text)?;
    let next = words.get(i + 1)?;
    let number = bare(&next.text);
    // In "by a theorem [8, 7.6]" the number is a citation's. One with a dot, as in "Theorem [3.2]", is not, and "Section [3]"
    // can be either, so it is read as both.
    let either = matches!(kind, Kind::Section | Kind::Figure | Kind::Table)
        && word.text.trim_start_matches('(').starts_with(char::is_uppercase)
        && next.text.contains(']');
    let cited = next.text.trim_start_matches('(').starts_with('[') && !number.contains('.') && !either;
    (is_number(number) && !cited).then(|| {
        let reference = Reference::Labelled { kind, number: number.to_owned() };
        (Found { range: word.start..next.end, reference }, 2)
    })
}

/// A surname: a capital and then letters, without what hangs on it.
fn surname(word: &str) -> Option<&str> {
    let name = bare(word).trim_end_matches(['\'', '’']).trim_end_matches("'s").trim_end_matches("’s");
    let mut chars = name.chars();
    let capital = chars.next().is_some_and(char::is_uppercase);
    let letters = chars.clone().count() > 0 && chars.all(|c| c.is_alphabetic() || c == '-' || c == '\'' || c == '’');
    (capital && letters).then_some(name)
}

/// A year such as `2020` or `2020a`, without its letter.
fn year_of(word: &str) -> Option<&str> {
    let year = bare(word).trim_end_matches(|c: char| c.is_ascii_lowercase());
    let shaped = year.len() == 4 && year.chars().all(|c| c.is_ascii_digit()) && (year.starts_with("19") || year.starts_with("20"));
    shaped.then_some(year)
}

/// A month as a date writes it: in full, by its first three letters, or `Sept`.
fn is_month(word: &str) -> bool {
    const MONTHS: [&str; 12] =
        ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let word = word.to_lowercase();
    word == "sept" || MONTHS.iter().any(|month| word == *month || month.get(..3) == Some(word.as_str()))
}

/// Whether a word ends the name of a company, as in the "Made Up Press, LLC 2009" of a copyright notice and in "Made-Up-Verlag".
fn is_company(word: &str) -> bool {
    let word = word.rsplit('-').next().unwrap_or(word).to_lowercase();
    matches!(word.as_str(), "llc" | "llp" | "inc" | "ltd" | "limited" | "gmbh" | "plc" | "corp" | "corporation" | "verlag")
}

/// Whether a line is a copyright notice, whose year is no work's: "© Smith 2009" or "Copyright Smith 2009", but not
/// "the history of copyright (Smith 2009)".
fn is_copyright(line: &str, words: &[Word]) -> bool {
    let owned = |next: &str| {
        next.eq_ignore_ascii_case("(c)") || next.starts_with(char::is_uppercase) || year_of(next).is_some_and(|_| !next.starts_with('('))
    };
    line.contains('©') || words.windows(2).any(|pair| pair[0].text.eq_ignore_ascii_case("copyright") && owned(&pair[1].text))
}

/// `Smith 2020`, `Smith et al., 2020`, `Smith and Jones (2020)`. A month and a year, or two months and a year, are a date.
fn author_year(words: &[Word], i: usize) -> Option<(Found, usize)> {
    let first = words.get(i)?;
    let name = surname(&first.text).filter(|name| !is_company(name))?;
    let mut at = i + 1;
    let next = words.get(at).map(|w| w.text.as_str());
    let after = words.get(at + 1);
    let et_al = next == Some("et") && after.is_some_and(|w| w.text.starts_with("al"));
    let second = after.filter(|_| matches!(next, Some("and" | "&"))).and_then(|w| surname(&w.text));
    let dated = !et_al && name.split('-').all(is_month) && second.is_none_or(is_month);
    if dated {
        return None;
    }
    if et_al || second.is_some() {
        at += 2;
    }
    let last = words.get(at)?;
    let year = year_of(&last.text)?;
    let reference = Reference::AuthorYear { name: name.to_owned(), year: year.to_owned() };
    Some((Found { range: first.start..last.end, reference }, at + 1 - i))
}

/// A bare `(3)` in running text, as equations are referred to. After a colon or semicolon it numbers a list item instead,
/// as in "were: (1) White people; (2) Yoruba people".
fn equation(words: &[Word], i: usize) -> Option<(Found, usize)> {
    if i.checked_sub(1).and_then(|p| words.get(p)).is_some_and(|w| w.text.ends_with([':', ';'])) {
        return None;
    }
    bare_number(words.get(i)?).map(|found| (found, 1))
}

/// A word that is a bare `(3)`. Years are left to `author_year`.
fn bare_number(word: &Word) -> Option<Found> {
    let inner = word.text.trim_end_matches([',', '.', ';', ':']).strip_prefix('(')?.strip_suffix(')')?;
    let numeric = inner.starts_with(|c: char| c.is_ascii_digit()) && inner.len() <= 6 && is_number(inner);
    // A value such as `(0.09)` or `(0.5)`: equations are numbered from 1, and never with a leading zero.
    let valued = inner.split('.').any(|part| part.starts_with('0'));
    (numeric && !valued && year_of(inner).is_none()).then(|| {
        let reference = Reference::Labelled { kind: Kind::Equation, number: inner.to_owned() };
        Found { range: word.start..word.end, reference }
    })
}

/// The key of one item of a bracket: `12`, `Knu84`, or the start of a range such as `3-5`.
fn citation_key(item: &str) -> Option<String> {
    let allowed = |c: char| c.is_alphanumeric() || "+-–:._".contains(c);
    if !item.chars().any(|c| c.is_ascii_digit()) || !item.chars().all(allowed) {
        return None;
    }
    let (start, end) = item.split_once(['-', '–']).unwrap_or((item, item));
    let range = start.chars().all(|c| c.is_ascii_digit()) && end.chars().all(|c| c.is_ascii_digit());
    Some(if range { start.to_owned() } else { item.to_owned() })
}

/// What a bracketed key names: `[3.2]` is a section, as bibliography keys are never numbered so.
/// Only alone in its brackets, as `[1.2, 3.4]` is an interval and `[12, 3.2]` a place in a cited work.
fn bracketed(key: String, alone: bool) -> Reference {
    let valued = key.split('.').any(|part| part.starts_with('0'));
    let sectioned = alone && !valued && key.contains('.') && key.starts_with(|c: char| c.is_ascii_digit()) && is_number(&key);
    if sectioned { Reference::Labelled { kind: Kind::Section, number: key } } else { Reference::Citation(key) }
}

/// Whether what is in a pair of brackets is an interval or a list of values, such as `0, 1`, `1, ∞`, `1, n` or `1.2, 3.4`,
/// and not the keys of a bibliography, which are numbered from 1. What follows a key can be a place in that work, as in
/// `12, A` and `3, Ch. 2, 3`. `1, 2` can be either, so it is not one here.
fn is_maths(inside: &str) -> bool {
    let items: Vec<&str> = inside.split([',', ';']).map(str::trim).collect();
    let Some((first, rest)) = items.split_first() else { return false };
    let number = |item: &str| is_number(item) && item.starts_with(|c: char| c.is_ascii_digit());
    let zero = items.contains(&"0") || first.split(['.', '-', '–']).next().is_some_and(|part| part.starts_with('0') && number(part));
    let signed = |item: &&str| item.starts_with(['-', '−', '–', '+', '±', '∞', '…', '.']);
    let low = || matches!(*first, "1" | "2") && rest.iter().any(|i| is_variable(i)) && rest.iter().all(|i| number(i) || is_variable(i));
    let decimal = |item: &&str| number(item) && item.contains('.');
    let repeated = || items.iter().all(|i| number(i)) && items.iter().enumerate().any(|(at, item)| items[..at].contains(item));
    let listed = !rest.is_empty() && (is_variable(first) || low() || items.iter().all(decimal) || repeated());
    zero || listed || items.iter().any(signed)
}

/// Whether an item is a variable, or starts with one: `x`, `T`, `x0`, `n-1`. A capital that is also a small Roman numeral
/// is left out, as it may be the chapter in `[1, I]`.
fn is_variable(item: &str) -> bool {
    let mut chars = item.chars();
    let Some(letter) = chars.next().filter(|c| c.is_alphabetic()) else { return false };
    match chars.next() {
        None => !"IVX".contains(letter),
        Some(next) => letter.is_lowercase() && (next.is_ascii_digit() || "+-−–*/".contains(next)),
    }
}

/// Whether the text before a bracket says that the two items in it are an interval, as in "x ∈ [1, 2]" and "the interval
/// [1, 2]". A single one is a citation, as in "a confidence interval [12]".
fn is_called_interval(before: &[char], inside: &str) -> bool {
    let before: String = before.iter().collect();
    let word = before.split_whitespace().next_back().unwrap_or_default();
    let called = word.ends_with('∈') || matches!(word.to_lowercase().as_str(), "interval" | "intervals");
    called && inside.split([',', ';']).count() == 2
}

/// Where what follows a `[` stops: at its `]`, at the next `[`, or at the `)` of an interval such as `[0, 1)`.
fn bracket_end(inside: &[char]) -> Option<usize> {
    let mut depth = 0;
    inside.iter().position(|c| {
        depth += i32::from(*c == '(') - i32::from(*c == ')');
        matches!(c, '[' | ']') || depth < 0
    })
}

/// The items of `[1, 2]` and `[Knu84]`, each a reference of its own.
fn brackets(line: &str) -> Vec<Found> {
    const LONGEST: usize = 120;
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(open) = chars.iter().skip(at).position(|c| *c == '[').map(|p| p + at) {
        at = open + 1;
        let Some(close) = bracket_end(&chars[at..]).filter(|end| *end < LONGEST).map(|end| end + at) else { continue };
        if chars[close] != ']' {
            continue;
        }
        let inside: String = chars[at..close].iter().collect();
        if is_maths(&inside) || is_called_interval(&chars[..open], &inside) {
            at = close + 1;
            continue;
        }
        let mut start = at;
        for end in (at..=close).filter(|i| *i == close || matches!(chars.get(*i), Some(',' | ';'))) {
            let item: String = chars.get(start..end).unwrap_or(&[]).iter().collect();
            let lead = item.chars().take_while(|c| c.is_whitespace()).count();
            if let Some(key) = citation_key(item.trim()).filter(|key| start == at || !is_place(key)) {
                // Alone in its bracket, the brackets count as part of it.
                let whole = start == at && end == close;
                let range = if whole { open..close + 1 } else { start + lead..start + lead + item.trim().chars().count() };
                out.push(Found { range, reference: bracketed(key, whole) });
            }
            start = end + 1;
        }
        at = close + 1;
    }
    out
}

/// Whether an item after the first in a bracket is a place in the work cited, such as the `7.6` of `[8, 7.6]` or the `II.6.9`
/// of `[11, II.6.9]`, or the `A.1` of an appendix.
fn is_place(item: &str) -> bool {
    let Some((chapter, rest)) = item.split_once('.') else { return false };
    let roman = !chapter.is_empty() && chapter.chars().all(|c| "IVXLC".contains(c));
    let lettered = chapter.len() == 1 && chapter.starts_with(|c: char| c.is_ascii_uppercase());
    let digit = |text: &str| text.starts_with(|c: char| c.is_ascii_digit());
    if roman || lettered { digit(rest) && is_number(rest) } else { digit(item) && is_number(item) }
}

/// What is in each bracket after the key of a work, as in `[73, §1.4]`: a place in that work, not in this document. A bracket
/// can go on to the next line, but an interval such as `[0, 1)` is none.
fn places_cited(line: &str) -> Vec<Range<usize>> {
    let chars: Vec<char> = line.chars().collect();
    let after_key = |(open, _): (usize, &char)| {
        let inside = chars.get(open + 1..)?;
        let close = bracket_end(inside).unwrap_or(inside.len());
        if inside.get(close) == Some(&')') || is_maths(&inside[..close].iter().collect::<String>()) {
            return None;
        }
        let comma = inside[..close].iter().position(|c| matches!(c, ',' | ';'))?;
        let key: String = inside[..comma].iter().collect();
        citation_key(key.trim()).map(|_| open + 1 + comma..open + 1 + close)
    };
    chars.iter().enumerate().filter(|(_, c)| **c == '[').filter_map(after_key).collect()
}

/// The references on a line, left to right.
pub fn references_in(line: &str) -> Vec<Found> {
    let words = words_of(line);
    let mut out = brackets(line);
    let elsewhere = places_cited(line);
    let copyright = is_copyright(line, &words);
    let dated = |i| if copyright { None } else { author_year(&words, i) };
    let mut i = 0;
    while i < words.len() {
        match labelled(&words, i).or_else(|| dated(i)).or_else(|| equation(&words, i)) {
            Some((found, taken)) if elsewhere.iter().any(|place| place.contains(&found.range.start)) => {
                i += taken;
            }
            Some((found, taken)) => {
                out.push(found);
                i += taken;
            }
            None => i += 1,
        }
    }
    out.sort_by_key(|f| f.range.start);
    out
}

/// Every line of the document with its page.
fn all_lines(pages: &[Vec<Line>]) -> Vec<(usize, &Line)> {
    pages.iter().enumerate().flat_map(|(page, lines)| lines.iter().map(move |line| (page, line))).collect()
}

/// Where the bibliography starts: after the last heading that names one.
fn bibliography(lines: &[(usize, &Line)]) -> usize {
    bibliography_start(lines).unwrap_or(0)
}

/// Where the bibliography starts, if a heading names one.
fn bibliography_start(lines: &[(usize, &Line)]) -> Option<usize> {
    let heading = |(_, line): &(usize, &Line)| {
        let title = line.text.trim().trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ' ').trim_end_matches(':').to_lowercase();
        matches!(title.as_str(), "references" | "bibliography" | "works cited" | "literature cited")
    };
    lines.iter().rposition(heading)
}

/// Whether a line starts the entry `key`: `[12]`, `12.`, `12)` or `(12)`.
fn opens_entry(line: &str, key: &str) -> bool {
    let line = line.trim_start();
    [format!("[{key}]"), format!("{key}."), format!("{key})"), format!("({key})")]
        .iter()
        .filter_map(|opening| line.strip_prefix(opening.as_str()))
        .any(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
}

fn find_citations(key: &str, lines: &[(usize, &Line)]) -> Vec<usize> {
    let entry = |i: &usize| opens_entry(&lines[*i].1.text, key);
    let listed: Vec<usize> = (bibliography(lines)..lines.len()).filter(entry).collect();
    if listed.is_empty() { (0..lines.len()).rev().filter(entry).collect() } else { listed }
}

/// Whether `name` is a whole word of `line`, in any case, among the words that start within its first `within` characters.
/// Hyphens and apostrophes are part of a word, and a possessive is not.
fn has_word(line: &str, name: &str, within: usize) -> bool {
    let plain = |text: &str| text.to_lowercase().replace('’', "'").replace('\u{2010}', "-");
    // Combining marks, which follow the letter they accent.
    let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '\'' | '’' | '\u{2010}' | '\u{300}'..='\u{36f}');
    let name = plain(name);
    let mut start = 0;
    line.split(|c: char| !part(c)).any(|word| {
        let inside = start < within;
        // Every separator is one character.
        start += word.chars().count() + 1;
        let word = plain(word);
        let word = word.trim_matches(['-', '\'']);
        inside && word.strip_suffix("'s").unwrap_or(word) == name
    })
}

fn find_authors(name: &str, year: &str, lines: &[(usize, &Line)]) -> Vec<usize> {
    /// An entry's first author comes this early in its line, and its year in the next few.
    const AUTHOR_WITHIN: usize = 40;
    const ENTRY_LINES: usize = 4;
    let start = bibliography(lines);
    let tail = lines.get(start..).unwrap_or(&[]);
    let found = (0..tail.len()).filter_map(|i| {
        let (_, line) = tail.get(i)?;
        // The first year after the name is the entry's: one further on belongs to the next entry.
        let has_year = |(_, l): &&(usize, &Line)| words_of(&l.text).iter().any(|w| year_of(&w.text).is_some());
        let dated = tail.iter().skip(i).take(ENTRY_LINES).find(has_year).is_some_and(|(_, l)| l.text.contains(year));
        (has_word(&line.text, name, AUTHOR_WITHIN) && dated).then_some(start + i)
    });
    found.collect()
}

/// What follows a label, as evidence that this is the thing itself and not a mention of it.
fn caption_score(rest: &str) -> u8 {
    let mut chars = rest.chars();
    match chars.next() {
        None | Some('.' | ':' | '—' | '–' | '-' | '|' | '(') => 2,
        Some(' ') if chars.next().is_some_and(|c| !c.is_lowercase()) => 1,
        _ => 0,
    }
}

/// What follows `word` at the start of `text`, in either case. What follows keeps its own case,
/// which is the difference between a caption and a sentence.
fn after_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    text.get(..word.len()).filter(|head| head.eq_ignore_ascii_case(word))?;
    text.get(word.len()..)
}

/// A heading such as `3.1 Methods`, or `3.1 Methods .... 12` as a table of contents has it.
fn heading_score(text: &str, kind: Kind, number: &str) -> u8 {
    let named = NAMES.iter().filter(|(_, k)| *k == kind).find_map(|(name, _)| after_word(text, name)).map(str::trim_start);
    if let Some(rest) = named.and_then(|r| after_word(r, number)) {
        return caption_score(rest).max(1);
    }
    let Some(rest) = text.strip_prefix(number) else { return 0 };
    let rest = rest.strip_prefix('.').unwrap_or(rest);
    // A title may come after a separator, as in `3.2 | Estimation`.
    let title = rest.trim_start().trim_start_matches(['|', '—', '–', ':']).trim_start();
    let titled = rest.starts_with(' ') && title.starts_with(|c: char| c.is_uppercase());
    match titled {
        true if rest.trim_end().ends_with(|c: char| c.is_ascii_digit()) => 1,
        true => 2,
        false => 0,
    }
}

/// How much more than a word space a label is set apart from what comes before it, as a multiple of the line's other word spaces.
/// Justified prose stretches every space of a line alike, so a mention's gap matches them and a label's does not.
const SET_APART: f32 = 1.5;

/// Whether the line is only `(N)`: most equation numbers come out of the text as a line of their own.
fn is_lone(text: &str, number: &str) -> bool {
    text.trim() == format!("({number})")
}

/// Whether a line ends in its own equation number `(N)`: alone on its line or set well apart from its equation, and not in
/// a mention of one, such as "see (4)" or "by Eq. (4)". A line with no other word space to compare its gap with is taken as
/// a label unless the number follows a colon or semicolon, as a list number does.
fn is_equation_label(line: &Line, number: &str) -> bool {
    /// Words that lead into a mention of an equation.
    const LEAD_INS: [&str; 14] = ["eq", "eqs", "equation", "equations", "see", "in", "by", "from", "using", "to", "of", "and", "with", "at"];
    let Some(before) = line.text.trim().strip_suffix(&format!("({number})")) else { return false };
    if before.trim().is_empty() {
        return true;
    }
    let previous = before.split_whitespace().next_back().unwrap_or("");
    let listed = previous.ends_with([':', ';']);
    let previous = previous.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    !LEAD_INS.contains(&previous.as_str()) && line.spacing.map_or(!listed, |ratio| ratio >= SET_APART)
}

/// How far a line's equation number is set apart: a lone line most, then the larger gap.
fn set_apart(line: &Line, number: &str) -> f32 {
    if is_lone(&line.text, number) { f32::INFINITY } else { line.spacing.unwrap_or(0.0) }
}

/// How much a line looks like the thing labelled: 0 is not at all.
fn label_score(line: &Line, kind: Kind, number: &str) -> u8 {
    let text = line.text.trim();
    match kind {
        Kind::Equation => u8::from(is_equation_label(line, number)) * 2,
        Kind::Section | Kind::Chapter | Kind::Appendix => heading_score(text, kind, number),
        // A label with its number first counts for less than any the usual way round.
        _ => match after_label(text, kind, number).map(caption_score).max().unwrap_or(0) {
            0 => u8::from(is_number_first(text, kind, number)),
            score => score + 1,
        },
    }
}

/// Whether a line starts a statement with its number first, as in `2.16 Lemma.` or `2.16 Lemma (Name)`. The heading
/// "4.1 Definitions" does not, nor does a sentence wrapped as "2.16. Theorem 3.1 gives".
fn is_number_first(text: &str, kind: Kind, number: &str) -> bool {
    let Some(rest) = text.strip_prefix(number) else { return false };
    let Some(label) = rest.strip_prefix('.').unwrap_or(rest).strip_prefix(' ').map(str::trim_start) else { return false };
    let mut names = NAMES.iter().filter(|(name, k)| *k == kind && !name.ends_with('s'));
    is_statement(kind) && names.any(|(name, _)| after_word(label, name).is_some_and(|rest| rest.starts_with(['.', ':']) || rest.starts_with(" (")))
}

/// Whether things of this kind are stated in the text, as a theorem or a remark is.
fn is_statement(kind: Kind) -> bool {
    use Kind::{Corollary, Definition, Example, Lemma, Proposition, Remark, Theorem};
    matches!(kind, Theorem | Lemma | Proposition | Corollary | Definition | Remark | Example)
}

/// The characters of the label that a theorem, a remark or the like starts `line` with, such as "Theorem 1.2.", "2.16 Lemma.",
/// "Definition." or "Conjecture 1.2", whatever the name. `None` for a heading, as in "Chapter 1" or "4.1 Definitions", and for
/// a sentence wrapped there, as in "Theorem 1.2 shows".
pub fn statement_label(line: &str) -> Option<Range<usize>> {
    let words = words_of(line);
    let [first, second, ..] = &words[..] else { return None };
    let (name, number) = (bare(&first.text), bare(&second.text));
    // One without a number, as in "Definition. A curve is".
    let unnumbered = first.text.ends_with(['.', ':']) && !number.contains(|c: char| c.is_ascii_digit());
    if unnumbered && name.starts_with(char::is_uppercase) && kind_named(name).is_some_and(is_statement) {
        return Some(first.start..first.end);
    }
    let after: String = line.chars().skip(second.end).collect();
    let named = match kind_named(name) {
        Some(kind) => is_statement(kind) && is_number(number),
        None => name.chars().all(char::is_alphabetic) && is_place(number) && !second.text.ends_with(',') && !leads_in(name),
    };
    // What ends the number counts too, as in "Theorem 1.2. if".
    let stopped = second.text.ends_with(['.', ':']) || caption_score(&after) > 0;
    let named_first = named && name.starts_with(char::is_uppercase) && stopped;
    let number_first = || is_number(name) && kind_named(number).is_some_and(|kind| is_number_first(line.trim_start(), kind, name));
    (named_first || number_first()).then_some(first.start..second.end)
}

/// Whether a word leads in to a number in a sentence, as in "See 4.1. We now", and so names nothing.
fn leads_in(word: &str) -> bool {
    const WORDS: [&str; 14] = ["and", "as", "at", "by", "for", "from", "if", "in", "of", "on", "see", "to", "using", "with"];
    WORDS.contains(&word.to_lowercase().as_str())
}

/// The characters of the number that an exercise or the like starts `line` with, as in "1.12. Let x be" and "1.12 Show that".
/// `None` for a heading such as "4.1 Round Things": only what reads like a sentence counts.
pub fn item_number(line: &str) -> Option<Range<usize>> {
    // Words that titles hardly ever start with.
    const OPENERS: &str =
        "Assume Calculate Compute Consider Deduce Describe Determine Find Fix For Give Given If Let Prove Show Suppose Verify Write";
    // A title is hardly ever this long.
    const SENTENCE: usize = 9;
    let words = words_of(line);
    let (first, rest) = words.split_first()?;
    let number = bare(&first.text);
    let numbered = is_place(number) && number.starts_with(|c: char| c.is_ascii_digit());
    let opener = rest.first()?;
    // The first part of an exercise, or the star of a hard one.
    let parted = opener.text == "(a)" || opener.text == "*";
    let opens = OPENERS.split(' ').any(|word| word == bare(&opener.text));
    let stops = line.trim_end().ends_with(['.', '?', ':', ',']);
    let sentence = bare(&opener.text).starts_with(char::is_uppercase) && (opens || stops || rest.len() >= SENTENCE);
    (numbered && (parted || sentence) && !has_leaders(line)).then_some(first.start..first.end)
}

/// The number with a dot in it, such as `2.17`, that the text under a link names a place by, without the letter of a part,
/// as in `4.4d`. One in brackets, as in `(2.17)`, is an equation's.
pub fn dotted_number(text: &str) -> Option<&str> {
    let mut numbers =
        text.split_whitespace().filter(|word| !word.starts_with('(')).map(|word| bare(word).trim_end_matches(|c: char| c.is_ascii_lowercase()));
    numbers.find(|n| n.contains('.') && n.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())))
}

/// Whether `line` starts what `number` names with a name before it, whatever the name, as in "Conjecture 1.2. Every".
pub fn opens_with_named_number(line: &str, number: &str) -> bool {
    let Some((name, rest)) = line.trim().split_once(' ') else { return false };
    name.starts_with(char::is_uppercase)
        && name.chars().all(char::is_alphabetic)
        && after_word(rest.trim_start(), number).is_some_and(|rest| caption_score(rest) > 0)
}

/// Whether `line` starts with `number` as what it numbers does, and not as a sentence wrapped there: "2.17 Theorem." or
/// "2.17 f(x) = 1", but not "2.17 shows that".
pub fn opens_with_number(line: &str, number: &str) -> bool {
    let Some(rest) = line.trim_start().strip_prefix(number) else { return false };
    let rest = rest.strip_prefix('.').unwrap_or(rest);
    let word: String = rest.trim_start().chars().take_while(|c| c.is_alphabetic()).collect();
    (rest.is_empty() || rest.starts_with(' ')) && (word.chars().count() < 2 || !word.starts_with(char::is_lowercase))
}

/// What follows the label of the `kind` numbered `number` at the start of `text`, once for each of its names that fits.
fn after_label<'a>(text: &'a str, kind: Kind, number: &str) -> impl Iterator<Item = &'a str> {
    let names = NAMES.iter().filter(move |(_, k)| *k == kind);
    let after = names.filter_map(|(name, _)| after_word(text, name)).map(|r| r.strip_prefix('.').unwrap_or(r).trim_start());
    after.filter_map(|rest| after_word(rest, number))
}

/// How surely what follows a label makes its line the caption, lowest surest. `None` for a panel named in a sentence, as
/// in "Figure 1(a) shows".
fn caption_rank(rest: &str) -> Option<u8> {
    let rest = rest.trim_start();
    if let Some((_, after)) = rest.strip_prefix('(').and_then(|panel| panel.split_once(')')) {
        let next = after.trim_start_matches(|c: char| !c.is_alphabetic());
        return (!next.starts_with(char::is_lowercase)).then_some(3);
    }
    Some(match rest.chars().next() {
        Some(':') => 0,
        None | Some('.' | '|' | '—' | '–' | '-') => 1,
        Some('(') => 3,
        _ => 2,
    })
}

/// Whether `line` is a numbered heading of the same kind as the one looked for, whatever its number: its first word is its number.
/// It counts if it is another numbered heading that is not a sub- or super-heading of `target` (9.3.1 and 9 are not siblings of 9.3).
fn is_numbered_heading(line: &Line, kind: Kind, target: &str) -> bool {
    let text = line.text.trim();
    let number = text.split_whitespace().next().map(|w| w.trim_end_matches('.')).unwrap_or("");
    let sub = number.strip_prefix(target).is_some_and(|rest| rest.starts_with('.'));
    let sup = target.strip_prefix(number).is_some_and(|rest| rest.starts_with('.'));
    !sub && !sup && number.contains(|c: char| c.is_ascii_digit()) && heading_score(text, kind, number) > 0
}

/// Whether the line at `i` sits in a run of headings on its page, as a table of contents has them: the line before or after it
/// on the same page is a numbered heading too, other than a sub- or super-heading of `number`. A real heading is followed by
/// text. Only for the kinds that are headings.
fn in_heading_run(kind: Kind, number: &str, lines: &[(usize, &Line)], i: usize) -> bool {
    if !matches!(kind, Kind::Section | Kind::Chapter | Kind::Appendix) {
        return false;
    }
    let Some(&(page, _)) = lines.get(i) else {
        return false;
    };
    let before = i.checked_sub(1).and_then(|j| lines.get(j));
    let mut neighbours = before.into_iter().chain(lines.get(i + 1));
    neighbours.any(|(p, line)| *p == page && is_numbered_heading(line, kind, number))
}

fn find_labels(kind: Kind, number: &str, lines: &[(usize, &Line)]) -> Vec<usize> {
    let apart = |line: &Line| if kind == Kind::Equation { set_apart(line, number) } else { 0.0 };
    let mut found: Vec<(u8, bool, f32, usize)> = Vec::new();
    for (i, (_, line)) in lines.iter().enumerate() {
        let score = label_score(line, kind, number);
        if score > 0 {
            found.push((score, in_heading_run(kind, number, lines, i), apart(line), i));
        }
    }
    // Stable: among equals, the first in the document comes first. Of equal score, a line in a run of headings, as in a
    // table of contents, comes after one amid text.
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(b.2.total_cmp(&a.2)));
    found.into_iter().map(|(.., i)| i).collect()
}

/// The numbers of the equations labelled in `lines`: the lines that end in their own `(N)`.
pub fn labelled_equations(lines: &[Line]) -> HashSet<String> {
    let ends = |line: &Line| {
        let words = words_of(&line.text);
        let found = bare_number(words.last()?)?;
        match found.reference {
            Reference::Labelled { number, .. } if is_equation_label(line, &number) => Some(number),
            _ => None,
        }
    };
    lines.iter().filter_map(ends).collect()
}

/// Whether `found` on `line` is a bare `(N)` that no equation of the document is labelled with, which is then more likely a
/// list item or a value than a reference. Only a bare number: "Eq. (2)" names an equation whatever the document labels.
pub fn is_unlabelled_number(line: &str, found: &Found, labelled: &HashSet<String>) -> bool {
    let Reference::Labelled { kind: Kind::Equation, number } = &found.reference else { return false };
    let text: String = line.chars().skip(found.range.start).take(found.range.len()).collect();
    text.trim_end_matches([',', '.', ';', ':']) == format!("({number})") && !labelled.contains(number)
}

/// What to do with an internal link whose text names a reference.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkCheck {
    /// Follow the link as it is.
    Keep,
    /// The destination does not hold what the link names, but another page does: `places` are the definitions, the first is the target.
    Redirect { reference: Reference, places: Vec<(usize, [f32; 2])> },
}

/// The reference written under a link: the one with the most of its glyphs in `under` (the first of equals), if any.
pub fn reference_under(lines: &[Line], under: &HashSet<usize>) -> Option<Reference> {
    found_under(lines, under).map(|(_, found)| found.reference)
}

/// The same with the line it is on.
fn found_under<'a>(lines: &'a [Line], under: &HashSet<usize>) -> Option<(&'a Line, Found)> {
    let covered = |line: &Line, i: usize| line.glyphs.get(i).is_some_and(|g| under.contains(g));
    // A link on the "[3]" of "Section [3]" alone is a citation's as far as anyone can tell, so it is followed as it is.
    let on_key_alone = |line: &Line, found: &Found| {
        let text: String = line.text.chars().skip(found.range.start).take(found.range.len()).collect();
        matches!(found.reference, Reference::Labelled { .. }) && text.contains('[') && !text.contains('.') && !covered(line, found.range.start)
    };
    let most = |find: fn(&str) -> Vec<Found>| {
        let mut best: Option<(usize, &Line, Found)> = None;
        for line in lines.iter().filter(|line| line.glyphs.iter().any(|g| under.contains(g))) {
            for found in find(&line.text).into_iter().filter(|found| !on_key_alone(line, found)) {
                let count = found.range.clone().filter(|&i| covered(line, i)).count();
                if count > best.as_ref().map_or(0, |b| b.0) {
                    best = Some((count, line, found));
                }
            }
        }
        best.map(|(_, line, found)| (line, found))
    };
    most(references_in).or_else(|| most(broken_brackets))
}

/// The keys in a bracket that is broken over two lines, as in "see [12," and "14], where". Only a link says that they are
/// citations: a line on its own can end in half an interval.
fn broken_brackets(line: &str) -> Vec<Found> {
    let chars: Vec<char> = line.chars().collect();
    let position = |c: char| chars.iter().position(|other| *other == c);
    let closed = position(']').filter(|close| position('[').is_none_or(|open| *close < open));
    let last = |c: char| chars.iter().rposition(|other| *other == c);
    let opened = last('[').filter(|open| last(']').is_none_or(|close| close < *open));
    let mut out = Vec::new();
    for part in [closed.map(|close| 0..close), opened.map(|open| open + 1..chars.len())].into_iter().flatten() {
        let mut start = part.start;
        for item in chars[part].split(|c| matches!(c, ',' | ';')) {
            let text: String = item.iter().collect();
            if let Some(key) = citation_key(text.trim()) {
                let from = start + leading_space(&text);
                out.push(Found { range: from..from + text.trim().chars().count(), reference: Reference::Citation(key) });
            }
            start += item.len() + 1;
        }
    }
    out
}

/// The title that goes on after the reference under a link, as in the "3. Made Up Things" of a printed contents list: its first
/// words that are under the link too, without dot leaders and a page number. `None` when other words come before the reference,
/// or no title after it.
fn title_under(line: &Line, found: &Found, under: &HashSet<usize>) -> Option<String> {
    const WORDS: usize = 2;
    let covered = |i: &usize| line.glyphs.get(*i).is_some_and(|g| under.contains(g));
    let chars: Vec<char> = line.text.chars().collect();
    if (0..found.range.start).filter(covered).any(|i| chars.get(i).is_some_and(|c| c.is_alphanumeric())) {
        return None;
    }
    let rest: String = (found.range.end..chars.len()).filter(covered).filter_map(|i| chars.get(i)).collect();
    let title = without_leaders(&rest).trim_start_matches(|c: char| !c.is_alphanumeric());
    // In lower case it is only told from the rest of a sentence, as in "see [9.3] for", where the reference starts the line.
    let first = !chars.iter().take(found.range.start).any(|c| c.is_alphanumeric());
    let worded = title.starts_with(char::is_uppercase) || first && title.chars().filter(|c| c.is_alphabetic()).count() >= 3;
    worded.then(|| title.split_whitespace().take(WORDS).collect::<Vec<_>>().join(" "))
}

/// Checks a link against the text under it. `pages` are the lines of each page, `None` while the text of any is not in; `under`
/// holds the glyphs of page `from` whose centres lie inside the link's rectangle, and `to` is the page it points at.
///
/// The link is kept when the text of any page is missing, when no section, figure or table is written under it (other references,
/// such as equations and citations, are not found reliably enough to override a link), when the destination page is one of the
/// places `find_definitions` lists for that reference (not only the first: a caption, heading or entry on the page counts as the
/// link being right, so a link to a second candidate is never second-guessed), when the first place is on the link's own page, or
/// when nothing defines the reference anywhere, with the title that follows it if the link has one. Only when the reference is
/// defined elsewhere and not on `to` does the link go to the first definition instead.
pub fn check_link(pages: Option<&[Vec<Line>]>, from: usize, under: &HashSet<usize>, to: usize) -> LinkCheck {
    let Some(pages) = pages else { return LinkCheck::Keep };
    let Some(lines) = pages.get(from) else { return LinkCheck::Keep };
    let Some((line, found)) = found_under(lines, under) else { return LinkCheck::Keep };
    if !is_redirectable(&found.reference) {
        return LinkCheck::Keep;
    }
    let title = title_under(line, &found, under).map(|title| plain(&title));
    let reference = found.reference;
    let mut places = find_definitions(&reference, pages);
    if let Some(title) = title {
        // The chapters of a book can each have a section 1, and lists have items 1: only one with the same title is it.
        let titled = |(page, at): &(usize, [f32; 2])| {
            pages.get(*page).is_some_and(|lines| lines.iter().any(|line| [line.x, line.y] == *at && plain(&line.text).contains(&title)))
        };
        places.retain(titled);
    }
    match places.first() {
        Some(&(page, _)) if page != from && !places.iter().any(|p| p.0 == to) => LinkCheck::Redirect { reference, places },
        _ => LinkCheck::Keep,
    }
}

/// Whether a link naming `reference` may be redirected: only sections, figures and tables, whose definitions are found reliably.
pub fn is_redirectable(reference: &Reference) -> bool {
    matches!(reference, Reference::Labelled { kind: Kind::Section | Kind::Figure | Kind::Table, .. })
}

/// The caption line of the figure, table, algorithm or listing `reference` names, if it is among the `lines` of one page.
/// `None` for other kinds. The line whose number is followed most like a caption's wins, as a sentence wrapped to start a
/// line can score as high.
pub fn caption_on<'a>(reference: &Reference, lines: &'a [Line]) -> Option<&'a Line> {
    let Reference::Labelled { kind: kind @ (Kind::Figure | Kind::Table | Kind::Algorithm | Kind::Listing), number } = reference else {
        return None;
    };
    let on_page: Vec<(usize, &Line)> = lines.iter().map(|line| (0, line)).collect();
    let rank = |line: &Line| after_label(line.text.trim(), *kind, number).find_map(caption_rank);
    let found = definition_lines(reference, &on_page).into_iter().filter_map(|i| lines.get(i));
    found.filter_map(|line| Some((rank(line)?, line))).min_by_key(|(rank, _)| *rank).map(|(_, line)| line)
}

/// The lines among one page's `lines` that can start the theorem, lemma, definition or the like `reference` names, likeliest
/// first. None for other kinds. A sentence wrapped to start a line with the same label can be one of them.
pub fn statements_on<'a>(reference: &Reference, lines: &'a [Line]) -> Vec<&'a Line> {
    if !matches!(reference, Reference::Labelled { kind, .. } if is_statement(*kind)) {
        return Vec::new();
    }
    let on_page: Vec<(usize, &Line)> = lines.iter().map(|line| (0, line)).collect();
    definition_lines(reference, &on_page).into_iter().filter_map(|i| lines.get(i)).collect()
}

/// Whether a line starts with a label and its number, such as "Chapter 1" or "Figure 3".
pub fn opens_with_label(line: &str) -> bool {
    opening_label(line).is_some()
}

/// What the label and number a line starts with name, if it does.
pub fn opening_label(line: &str) -> Option<Reference> {
    labelled(&words_of(line), 0).map(|(found, _)| found.reference)
}

/// What follows the label of a line that reads like the start of a caption, such as "Figure 3: A curve". `None` for any other
/// line, as a sentence that starts with "Figure 3 shows".
pub fn caption_title(line: &str) -> Option<&str> {
    let line = line.trim();
    let (found, _) = labelled(&words_of(line), 0)?;
    let Reference::Labelled { kind: kind @ (Kind::Figure | Kind::Table | Kind::Algorithm | Kind::Listing), number } = found.reference else {
        return None;
    };
    let opens = |rest: &&str| caption_rank(rest).is_some_and(|rank| rank < 2) || rest.trim_start().starts_with(char::is_uppercase);
    let rest = after_label(line, kind, &number).find(opens)?;
    Some(rest.trim_start_matches(|c: char| !c.is_alphanumeric()))
}

/// The line of one page's `lines` with the number of the equation `reference` names. `None` for other kinds.
pub fn equation_on<'a>(reference: &Reference, lines: &'a [Line]) -> Option<&'a Line> {
    let Reference::Labelled { kind: Kind::Equation, .. } = reference else { return None };
    let on_page: Vec<(usize, &Line)> = lines.iter().map(|line| (0, line)).collect();
    definition_lines(reference, &on_page).first().and_then(|i| lines.get(*i))
}

/// Whether `line` starts the item of a list that has the number of the equation `reference` names, as `(3)` can be either.
pub fn numbers_item(reference: &Reference, line: &str) -> bool {
    let Reference::Labelled { kind: Kind::Equation, number } = reference else { return false };
    leading_key(line).is_some_and(|(_, key)| key == number)
}

/// The line that opens the bibliography entry the citation `reference` names, if exactly one of the `lines` of one page does.
/// `None` for other kinds.
pub fn entry_on<'a>(reference: &Reference, lines: &'a [Line]) -> Option<&'a Line> {
    let Reference::Citation(key) = reference else { return None };
    let mut opening = lines.iter().filter(|line| opens_entry(&line.text, key));
    opening.next().filter(|_| opening.next().is_none())
}

/// The key a line of a bibliography starts with, and the character that closes it: `[12]`, `[Up20]`, `(12)`, `12)` or `12.`.
fn leading_key(line: &str) -> Option<(char, &str)> {
    let line = line.trim_start();
    let (close, key) = if let Some(rest) = line.strip_prefix('[') {
        (']', rest.split_once(']')?.0)
    } else {
        let rest = line.strip_prefix('(').unwrap_or(line);
        let end = rest.find(|c: char| !c.is_ascii_digit())?;
        (rest[end..].chars().next().filter(|c| matches!(c, '.' | ')'))?, &rest[..end])
    };
    (!key.is_empty() && !key.contains(char::is_whitespace)).then_some((close, key))
}

/// Whether `line` starts the entry after the one `opening` starts. After a number that is the next number, so a wrapped line
/// that starts with a year does not; after a key with a digit it is another such key, so `[Online]` does not.
fn opens_next(opening: &str, line: &str) -> bool {
    let (Some((close, key)), Some((next_close, next))) = (leading_key(opening), leading_key(line)) else { return false };
    let follows = match key.parse::<u32>() {
        Ok(number) => next.parse().ok() == number.checked_add(1),
        Err(_) => {
            let numbered = |key: &str| key.contains(|c: char| c.is_ascii_digit());
            numbered(next) || !numbered(key)
        }
    };
    close == next_close && follows
}

/// The box around the bibliography entry that the first of `lines` starts, each a line's text and box on its page: that
/// line and those after it, up to the next entry, a gap, or a line of another column.
pub fn entry_box<'a>(lines: impl IntoIterator<Item = (&'a str, [f32; 4])>) -> Option<[f32; 4]> {
    let mut lines = lines.into_iter();
    let (opening, mut all) = lines.next()?;
    let height = all[3] - all[1];
    // The widest space that can be between two of its lines: room for double spacing, then little more than it has.
    let mut widest = 1.5 * height;
    for (text, rect) in lines {
        // The lines an entry wraps to are often set in.
        let next = rect[0] < all[0] + height && opens_next(opening, text);
        let space = rect[1] - all[3];
        let apart = space > widest || rect[3] < all[1];
        let aside = rect[0] >= all[2] || rect[2] <= all[0];
        if next || apart || aside {
            break;
        }
        widest = space.max(0.0) + height / 2.0;
        all = [all[0].min(rect[0]), all[1].min(rect[1]), all[2].max(rect[2]), all[3].max(rect[3])];
    }
    Some(all)
}

/// Everywhere a reference may point, most likely first: a page and the point `[x, y]` on it.
pub fn find_definitions(reference: &Reference, pages: &[Vec<Line>]) -> Vec<(usize, [f32; 2])> {
    /// A common name can match a whole bibliography, and nobody steps through more than this.
    const MOST: usize = 32;
    let lines = all_lines(pages);
    let place = |i: usize| (lines[i].0, [lines[i].1.x, lines[i].1.y]);
    definition_lines(reference, &lines).into_iter().take(MOST).map(place).collect()
}

/// The lines a reference may point to, as indices into `lines`, most likely first.
fn definition_lines(reference: &Reference, lines: &[(usize, &Line)]) -> Vec<usize> {
    match reference {
        Reference::Citation(key) => find_citations(key, lines),
        Reference::AuthorYear { name, year } => find_authors(name, year, lines),
        Reference::Labelled { kind, number } => find_labels(*kind, number, lines),
    }
}

/// The characters of a line that name `reference`, for a line `find_definitions` picked but that `definitions_on` does not
/// count, such as a `(12) Smith` entry or a heading ending in a digit: the label up to its number, the equation number, the
/// author's name, or else the first word.
fn naming_range(line: &Line, reference: &Reference) -> Option<Range<usize>> {
    let words = words_of(&line.text);
    let names = |w: &&Word| match reference {
        Reference::Labelled { number, .. } => bare(&w.text) == number,
        Reference::AuthorYear { name, .. } => bare(&w.text).to_lowercase() == name.to_lowercase(),
        Reference::Citation(_) => true,
    };
    let word = match reference {
        Reference::Labelled { kind: Kind::Equation, .. } => words.iter().rev().find(names),
        _ => words.iter().find(names),
    };
    let word = word.or(words.first())?;
    let labelled = matches!(reference, Reference::Labelled { kind, .. } if *kind != Kind::Equation);
    let start = if labelled { words.first().map_or(word.start, |w| w.start) } else { word.start };
    Some(start..word.end)
}

/// Something on a page that other places refer to: a caption, heading, equation or bibliography entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    /// The line of the page it is on.
    pub line: usize,
    /// The characters of the line that name it.
    pub range: Range<usize>,
    /// What a reference to it reads as.
    pub reference: Reference,
}

/// A place in the text that refers to something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    pub page: usize,
    pub line: usize,
    pub range: Range<usize>,
}

fn leading_space(text: &str) -> usize {
    text.chars().take_while(|c| c.is_whitespace()).count()
}

/// The entry that a bibliography line opens, by its key: `[12]`, or `12.` and `12)` in the list itself.
fn entry_key(text: &str, listed: bool) -> Option<Definition> {
    let lead = leading_space(text);
    let word = words_of(text).into_iter().next()?;
    let (key, end) = if let Some(inner) = word.text.strip_prefix('[').and_then(|w| w.split_once(']')) {
        (citation_key(inner.0)?, word.start + inner.0.chars().count() + 2)
    } else if listed {
        let number = word.text.strip_suffix(['.', ')']).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))?;
        (number.to_owned(), word.end)
    } else {
        return None;
    };
    Some(Definition { line: 0, range: lead..end, reference: Reference::Citation(key) })
}

/// The entry of an author-year bibliography that a line opens: it starts with `Smith, J.` or `J. Smith`,
/// and a year follows within the entry.
fn author_entry(lines: &[Line]) -> Option<Definition> {
    const ENTRY_LINES: usize = 4;
    let line = lines.first()?;
    let words = words_of(&line.text);
    let first = words.first()?;
    let initial = first.text.len() == 2 && first.text.ends_with('.') && first.text.starts_with(|c: char| c.is_uppercase());
    let (name, word) = match (initial, words.get(1)) {
        (true, Some(second)) => (surname(&second.text)?, second),
        _ => (surname(&first.text).filter(|_| first.text.ends_with(','))?, first),
    };
    let year = lines.iter().take(ENTRY_LINES).flat_map(|l| words_of(&l.text)).find_map(|w| year_of(&w.text).map(str::to_owned))?;
    Some(Definition { line: 0, range: first.start..word.end, reference: Reference::AuthorYear { name: name.to_owned(), year } })
}

/// What the line at `i` of `lines` is the definition of, if anything.
fn definition_at(lines: &[Line], i: usize, listed: bool) -> Option<Definition> {
    let line = lines.get(i)?;
    let text = line.text.trim();
    let lead = leading_space(&line.text);
    let found = |range: Range<usize>, reference| Some(Definition { line: i, range, reference });
    let caption = references_in(&line.text).into_iter().next().filter(|f| f.range.start == lead);
    if let Some(Found { range, reference }) = caption
        && matches!(&reference, Reference::Labelled { kind, number } if *kind != Kind::Equation && label_score(line, *kind, number) > 0)
    {
        return found(range, reference);
    }
    let words = words_of(&line.text);
    if let Some(Found { range, reference }) = words.last().and_then(bare_number)
        && matches!(&reference, Reference::Labelled { kind, number } if label_score(line, *kind, number) > 0)
    {
        return found(range, reference);
    }
    let rest = lines.get(i..).unwrap_or(&[]);
    let entry = if listed { entry_key(&line.text, true).or_else(|| author_entry(rest)) } else { entry_key(&line.text, false) };
    if let Some(entry) = entry {
        return found(entry.range, entry.reference);
    }
    let number = words.first().map(|w| w.text.trim_end_matches('.')).filter(|n| n.starts_with(|c: char| c.is_ascii_digit()) && is_number(n))?;
    let reference = Reference::Labelled { kind: Kind::Section, number: number.to_owned() };
    let titled = year_of(number).is_none() && heading_score(text, Kind::Section, number) == 2;
    titled.then(|| Definition { line: i, range: lead..lead + words[0].end - words[0].start, reference })
}

/// What a page defines, in reading order: the captions, numbered headings, equation numbers and
/// bibliography entries that a reference elsewhere can name.
pub fn definitions_on(pages: &[Vec<Line>], page: usize) -> Vec<Definition> {
    let Some(lines) = pages.get(page) else { return Vec::new() };
    let before: usize = pages.iter().take(page).map(Vec::len).sum();
    let start = bibliography_start(&all_lines(pages));
    (0..lines.len()).filter_map(|i| definition_at(lines, i, start.is_some_and(|s| before + i > s))).collect()
}

/// Whether a reference found in a line is that thing's own label or entry, not a mention of it.
fn is_definition(line: &Line, found: &Found, listed: bool) -> bool {
    let text = line.text.as_str();
    let (lead, trimmed) = (leading_space(text), text.trim());
    match &found.reference {
        Reference::Labelled { kind: Kind::Equation, number } => {
            found.range.end >= lead + trimmed.chars().count() && label_score(line, Kind::Equation, number) > 0
        }
        Reference::Labelled { kind, number } => found.range.start == lead && label_score(line, *kind, number) > 0,
        Reference::Citation(key) => found.range.start == lead && opens_entry(text, key),
        Reference::AuthorYear { .. } => listed,
    }
}

/// The references `written` on `pages` (each page's `written_on`) that `wanted` takes, in reading order with their pages,
/// without those that are a thing's own label or entry.
fn mentions<'a>(pages: &'a [Vec<Line>], written: &'a [Vec<Written>], wanted: impl Fn(&Reference) -> bool) -> Vec<(usize, &'a Written)> {
    let start = bibliography_start(&all_lines(pages));
    let mut before = 0;
    let mut out = Vec::new();
    for (page, (lines, written)) in pages.iter().zip(written).enumerate() {
        let mention = |w: &&Written| {
            let listed = start.is_some_and(|s| before + w.line > s);
            wanted(&w.found.reference) && lines.get(w.line).is_some_and(|line| !is_definition(line, &w.found, listed))
        };
        out.extend(written.iter().filter(mention).map(|w| (page, w)));
        before += lines.len();
    }
    out
}

/// Everything the document refers to somewhere other than its own label or entry, so that a
/// definition nothing refers to need not be offered.
pub fn mentioned<'a>(pages: &'a [Vec<Line>], written: &'a [Vec<Written>]) -> HashSet<&'a Reference> {
    mentions(pages, written, |_| true).into_iter().map(|(_, w)| &w.found.reference).collect()
}

/// Every place that refers to `reference`, in reading order. The label or
/// entry itself is not one, and neither is a caption or entry of the same name elsewhere.
pub fn mentions_of(pages: &[Vec<Line>], written: &[Vec<Written>], reference: &Reference) -> Vec<Mention> {
    let found = mentions(pages, written, |r| r == reference);
    found.into_iter().map(|(page, w)| Mention { page, line: w.line, range: w.found.range.clone() }).collect()
}

/// The places to step through for `reference`: its mentions and, among them in reading order, the
/// definition that smart jump would pick. Nothing at all when nothing mentions it.
pub fn places_of(pages: &[Vec<Line>], written: &[Vec<Written>], reference: &Reference) -> Vec<Mention> {
    let mut out = mentions_of(pages, written, reference);
    if out.is_empty() {
        return out;
    }
    let lines = all_lines(pages);
    let best = definition_lines(reference, &lines).first().and_then(|&at| {
        let (page, line) = lines[at];
        let index = at - lines.iter().position(|(p, _)| *p == page)?;
        let defined = definitions_on(pages, page).into_iter().find(|d| d.line == index && d.reference == *reference);
        let range = defined.map(|d| d.range).or_else(|| naming_range(line, reference))?;
        Some(Mention { page, line: index, range })
    });
    let already = |own: &Mention| {
        out.iter().any(|m| m.page == own.page && m.line == own.line && m.range.start < own.range.end && own.range.start < m.range.end)
    };
    if let Some(own) = best.filter(|own| !already(own)) {
        let at = out.partition_point(|m| (m.page, m.line, m.range.start) < (own.page, own.line, own.range.start));
        out.insert(at, own);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line across the page reading `text`, its top at `y`, in type `size` tall.
    fn boxed(text: &str, y: f32, size: f32) -> BoxedLine {
        (text.to_owned(), [72.0, y, 300.0, y + size], [1.0, 0.0])
    }

    #[test]
    fn a_contents_entry_names_only_a_line_that_reads_as_it_does() {
        let named = |entry: &str, lines: &[BoxedLine]| heading_named(&[entry.to_owned()], lines).map(|(rect, _)| rect[1]);
        let mention = [boxed("As Polling Data shows, this holds.", 100.0, 10.0), boxed("Polling Data", 300.0, 14.0)];
        assert_eq!(named("Polling Data.. . . . 11", &mention), Some(300.0));
        assert_eq!(named("Polling Data.. . . . 11", &mention[..1]), None);
        // The number of a numbered heading is kept, and so is one that ends the heading itself.
        assert_eq!(named("3.1 Method ..... 4", &[boxed("3.1 Method", 100.0, 12.0)]), Some(100.0));
        assert_eq!(named("Version 2.0", &[boxed("Version 2.", 100.0, 12.0)]), None);
        assert_eq!(named("Phase 2", &[boxed("Phase", 100.0, 12.0), boxed("Phase 2", 200.0, 12.0)]), Some(200.0));
        // A blank line above a heading is not part of it.
        assert_eq!(named("Phase", &[boxed(" ", 88.0, 12.0), boxed("Phase", 100.0, 12.0)]), Some(100.0));
        // A first line that ends in a number is not the whole entry when the leaders come on the next.
        let wrapped = [boxed("Results for 2020", 100.0, 12.0), boxed("and beyond", 112.0, 12.0)];
        let entry = ["Results for 2020".to_owned(), "and beyond ..... 5".to_owned()];
        assert_eq!(heading_named(&entry, &wrapped).map(|(rect, _)| rect[1]), Some(100.0));
    }

    #[test]
    fn of_two_lines_that_read_alike_only_clearly_larger_type_is_taken() {
        let entry = ["Appendix ...... 9".to_owned()];
        let header = boxed("Appendix", 30.0, 8.0);
        assert_eq!(heading_named(&entry, &[header.clone(), boxed("Appendix", 100.0, 16.0)]).map(|(rect, _)| rect[1]), Some(100.0));
        assert_eq!(heading_named(&entry, &[header, boxed("Appendix", 100.0, 8.0)]), None);
        // The size compared is the type's, not the height of a heading that wraps.
        let entry = ["Long Heading ...... 9".to_owned()];
        let small = [boxed("Long", 30.0, 8.0), boxed("Heading", 38.0, 8.0)];
        let with = |other: BoxedLine| [small[0].clone(), small[1].clone(), other];
        assert_eq!(heading_named(&entry, &with(boxed("Long Heading", 100.0, 14.0))).map(|(rect, _)| rect[1]), Some(100.0));
        assert_eq!(heading_named(&entry, &with(boxed("Long Heading", 100.0, 8.0))), None);
    }

    /// Lines of text across the page, from their `(top, bottom)`.
    fn boxes(spans: &[(f32, f32)]) -> Vec<[f32; 4]> {
        spans.iter().map(|&(top, bottom)| [72.0, top, 540.0, bottom]).collect()
    }

    #[test]
    fn a_destination_snaps_to_its_line() {
        let lines = boxes(&[(93.7, 104.6), (104.3, 115.2), (130.0, 141.0)]);
        let top = |y| snap_to_line(&lines, y).map(|i| lines[i][1]);
        assert_eq!(top(102.4), Some(93.7));
        assert_eq!(top(93.7), Some(93.7));
        assert_eq!(top(104.3), Some(104.3));
        assert_eq!(top(125.0), Some(130.0));
        assert_eq!(top(200.0), None);
        assert_eq!(snap_to_line(&lines, 125.0), Some(2));
    }

    #[test]
    fn a_destination_with_an_x_snaps_to_the_line_of_its_own_column() {
        // Two columns, the right one's line a little higher, so by its y alone the left one's would be taken.
        let (left, right) = ([72.0, 299.6, 290.0, 310.0], [320.0, 299.2, 540.0, 311.0]);
        let lines = [(left, [1.0, 0.0]), (right, [1.0, 0.0])];
        assert_eq!(snap_line(&lines, Some(320.0), 300.0), Some(1));
        assert_eq!(snap_line(&lines, Some(72.0), 300.0), Some(0));
        // An x in neither column still finds a line by its y.
        assert!(snap_line(&lines, Some(305.0), 300.0).is_some());
    }

    #[test]
    fn a_watermark_across_the_page_is_never_taken_for_the_line_under_it() {
        // A heading, and a stamp written up the page at a slant whose box covers it.
        let lines = [([72.0, 300.0, 300.0, 316.0], [1.0, 0.0]), ([50.0, 100.0, 560.0, 700.0], [0.6, -0.8])];
        assert_eq!(snap_line(&lines, Some(72.0), 300.0), Some(0));
        assert_eq!(snap_line(&lines, Some(400.0), 600.0), None);
    }

    #[test]
    fn a_line_beside_a_tall_heading_does_not_take_its_place_unless_it_holds_the_destination() {
        // A tall heading in the right column, and two body lines beside it in the left column, under the left margin's x.
        let lines =
            [([320.0, 295.0, 540.0, 318.0], [1.0, 0.0]), ([72.0, 296.0, 290.0, 307.0], [1.0, 0.0]), ([72.0, 308.0, 290.0, 319.0], [1.0, 0.0])];
        assert_eq!(snap_line(&lines, Some(72.0), 295.0), Some(0));
    }

    #[test]
    fn a_centred_line_just_below_a_destination_is_found_though_its_x_misses_it() {
        // A destination at the left edge of the column, just above a centred equation, with body text further down.
        let lines = [([200.0, 405.0, 400.0, 420.0], [1.0, 0.0]), ([72.0, 430.0, 540.0, 441.0], [1.0, 0.0])];
        assert_eq!(snap_line(&lines, Some(72.0), 400.0), Some(0));
    }

    #[test]
    fn a_line_written_down_the_page_is_found_by_its_x_and_not_by_y_alone() {
        let lines = [([72.0, 300.0, 540.0, 311.0], [1.0, 0.0]), ([20.0, 100.0, 32.0, 500.0], [0.0, -1.0])];
        assert_eq!(snap_line(&lines, Some(25.0), 480.0), Some(1));
        // A y that only the line written down holds, which no line across reaches.
        assert_eq!(snap_line(&lines, None, 150.0), None);
    }

    #[test]
    fn a_line_below_is_meant_only_within_three_of_its_heights() {
        let lines = boxes(&[(300.0, 311.0)]);
        let top = |y| snap_to_line(&lines, y).map(|i| lines[i][1]);
        assert_eq!(top(260.0), None);
        assert_eq!(top(270.0), Some(300.0));
    }

    #[test]
    fn a_destination_in_the_gap_above_a_heading_snaps_to_the_heading() {
        let lines = boxes(&[(234.19, 278.04), (308.64, 328.13), (592.94, 606.34), (640.14, 659.63)]);
        let top = |y| snap_to_line(&lines, y).map(|i| lines[i][1]);
        assert_eq!(top(216.75), Some(234.19));
        // Below the baseline of the heading above, so the next line is meant.
        assert_eq!(top(276.0), Some(308.64));
        assert_eq!(top(607.5), Some(640.14));
    }

    fn written(pages: &[Vec<Line>]) -> Vec<Vec<Written>> {
        pages.iter().map(|lines| written_on(lines)).collect()
    }

    fn mentions_of(pages: &[Vec<Line>], reference: &Reference) -> Vec<Mention> {
        super::mentions_of(pages, &written(pages), reference)
    }

    fn places_of(pages: &[Vec<Line>], reference: &Reference) -> Vec<Mention> {
        super::places_of(pages, &written(pages), reference)
    }

    fn check_link(pages: Vec<Option<Vec<Line>>>, from: usize, under: &HashSet<usize>, to: usize) -> LinkCheck {
        super::check_link(pages.into_iter().collect::<Option<Vec<_>>>().as_deref(), from, under, to)
    }

    fn find_definition(reference: &Reference, pages: &[Vec<Line>]) -> Option<(usize, f32)> {
        find_definitions(reference, pages).first().map(|(page, p)| (*page, p[1]))
    }

    fn refs(line: &str) -> Vec<Reference> {
        references_in(line).into_iter().map(|f| f.reference).collect()
    }

    fn label(kind: Kind, number: &str) -> Reference {
        Reference::Labelled { kind, number: number.to_owned() }
    }

    fn doc(pages: &[&[&str]]) -> Vec<Vec<Line>> {
        let line = |(i, text): (usize, &&str)| {
            // A run of spaces stands for a gap wider than the line's word spaces.
            let spacing = (text.split_whitespace().count() > 2).then(|| if text.contains("  ") { 4.0 } else { 1.0 });
            Line { text: (*text).to_owned(), y: i as f32 * 10.0, x: 0.0, glyphs: Vec::new(), spacing }
        };
        pages.iter().map(|lines| lines.iter().enumerate().map(line).collect()).collect()
    }

    /// The pages of `doc` with glyphs numbered through each page, and the glyphs of the first line of page 0, where a link sits.
    fn linked(pages: &[&[&str]]) -> (Vec<Option<Vec<Line>>>, HashSet<usize>) {
        let mut pages = doc(pages);
        for lines in &mut pages {
            let mut next = 0;
            for line in lines {
                line.glyphs = (next..next + line.text.chars().count()).collect();
                next += line.glyphs.len();
            }
        }
        let under = pages[0][0].glyphs.iter().copied().collect();
        (pages.into_iter().map(Some).collect(), under)
    }

    const SECTION: [&[&str]; 3] = [&["see [9.3] for the details"], &["9.4 Other topics", "text of it"], &["9.3 Genetic ancestry", "text of it"]];

    #[test]
    fn a_link_to_a_page_without_what_it_names_goes_where_it_is_defined() {
        let (pages, under) = linked(&SECTION);
        let LinkCheck::Redirect { reference, places } = check_link(pages, 0, &under, 1) else { panic!("kept") };
        assert_eq!(reference, label(Kind::Section, "9.3"));
        assert_eq!(places[0].0, 2);
        assert!(places.iter().all(|p| p.0 != 1));
    }

    #[test]
    fn a_link_to_a_page_with_what_it_names_is_kept() {
        let (pages, under) = linked(&SECTION);
        assert_eq!(check_link(pages, 0, &under, 2), LinkCheck::Keep);
    }

    #[test]
    fn a_link_whose_text_names_nothing_is_kept() {
        let (pages, under) = linked(&[&["see the details"], &["9.4 Other topics", "text of it"], &["9.3 Genetic ancestry", "text of it"]]);
        assert_eq!(check_link(pages, 0, &under, 1), LinkCheck::Keep);
    }

    #[test]
    fn a_link_is_kept_while_any_text_is_missing() {
        let (mut pages, under) = linked(&SECTION);
        pages[1] = None;
        assert_eq!(check_link(pages, 0, &under, 1), LinkCheck::Keep);
    }

    #[test]
    fn a_link_to_what_nothing_defines_is_kept() {
        let (pages, under) = linked(&[&["see [9.3] for the details"], &["9.4 Other topics", "text of it"]]);
        assert_eq!(check_link(pages, 0, &under, 1), LinkCheck::Keep);
    }

    #[test]
    fn only_the_reference_under_the_link_counts() {
        let (pages, _) = linked(&[&["see [9.3] and [9.4] here"], &["9.4 Other topics", "text of it"], &["9.3 Genetic ancestry", "text of it"]]);
        let line = &pages[0].as_ref().unwrap()[0];
        let start = line.text.find("[9.4]").unwrap();
        let under: HashSet<usize> = line.glyphs[start..start + 5].iter().copied().collect();
        let LinkCheck::Redirect { reference, places } = check_link(pages, 0, &under, 2) else { panic!("kept") };
        assert_eq!(reference, label(Kind::Section, "9.4"));
        assert_eq!(places[0].0, 1);
    }

    #[test]
    fn the_reference_mostly_under_the_link_is_chosen() {
        let (pages, _) =
            linked(&[&["see [9.3] and [9.4] here"], &["9.4 Other topics", "text of it"], &["9.3 Genetic ancestry", "text of it"], &["x"]]);
        let line = &pages[0].as_ref().unwrap()[0];
        let start = line.text.find("[9.3]").unwrap();
        let end = line.text.find("[9.4]").unwrap() + 2;
        // The link covers all of [9.3] and the first two glyphs of [9.4].
        let under: HashSet<usize> = line.glyphs[start..end].iter().copied().collect();
        let LinkCheck::Redirect { reference, .. } = check_link(pages, 0, &under, 3) else { panic!("kept") };
        assert_eq!(reference, label(Kind::Section, "9.3"));
    }

    #[test]
    fn only_sections_figures_and_tables_are_redirected() {
        for (written, defined) in [("see (2) here", "(2)"), ("see [12] here", "[12] Knuth, The Art, 1984"), ("see Theorem 2", "Theorem 2. Let x")] {
            let (pages, under) = linked(&[&[written][..], &["other topics", "text of it"], &[defined, "text of it"]]);
            assert_eq!(check_link(pages, 0, &under, 1), LinkCheck::Keep, "{written}");
        }
        let (pages, under) = linked(&[&["see Figure 2 here"], &["other topics"], &["Figure 2: a plot", "text"]]);
        assert!(matches!(check_link(pages, 0, &under, 1), LinkCheck::Redirect { .. }));
    }

    #[test]
    fn a_link_to_what_is_defined_on_its_own_page_is_kept() {
        let (pages, under) =
            linked(&[&["see [9.3] for the details", "9.3 Genetic ancestry"], &["9.4 Other topics"], &["9.3 Genetic ancestry", "text"]]);
        assert_eq!(check_link(pages, 0, &under, 1), LinkCheck::Keep);
    }

    #[test]
    fn a_link_to_any_of_several_definitions_is_kept() {
        let pages = [&["see [9.3] for the details"][..], &["9.3 Genetic ancestry", "text"], &["9.3 Genetic ancestry again", "text"]];
        for to in [1, 2] {
            let (pages, under) = linked(&pages);
            assert_eq!(check_link(pages, 0, &under, to), LinkCheck::Keep);
        }
    }

    #[test]
    fn names_and_numbers_make_a_label() {
        assert_eq!(refs("as shown in Figure 3, the"), [label(Kind::Figure, "3")]);
        assert_eq!(refs("see Fig. 12a."), [label(Kind::Figure, "12a")]);
        assert_eq!(refs("(Table 2)"), [label(Kind::Table, "2")]);
        assert_eq!(refs("in Section 3.1.2:"), [label(Kind::Section, "3.1.2")]);
        assert_eq!(refs("by §4.2 we"), [label(Kind::Section, "4.2")]);
        assert_eq!(refs("Appendix B holds"), [label(Kind::Appendix, "B")]);
        assert_eq!(refs("using Theorem A.1 and Lemma 2"), [label(Kind::Theorem, "A.1"), label(Kind::Lemma, "2")]);
        assert_eq!(refs("Eq. (4) gives"), [label(Kind::Equation, "4")]);
    }

    #[test]
    fn words_that_only_look_like_labels_are_left_alone() {
        assert!(refs("the table of contents shows a figure").is_empty());
        assert!(refs("an example would be nice").is_empty());
    }

    #[test]
    fn a_bare_number_in_brackets_is_an_equation_but_a_year_is_not() {
        assert_eq!(refs("from (3) and (4.2), we"), [label(Kind::Equation, "3"), label(Kind::Equation, "4.2")]);
        assert!(refs("published (2020) here").is_empty());
        assert!(refs("cases (a) and (b)").is_empty());
    }

    #[test]
    fn each_item_of_a_bracket_is_a_citation() {
        let citation = |k: &str| Reference::Citation(k.to_owned());
        assert_eq!(refs("as in [12]."), [citation("12")]);
        assert_eq!(refs("see [1, 4; 7]"), [citation("1"), citation("4"), citation("7")]);
        assert_eq!(refs("[Knu84] shows"), [citation("Knu84")]);
        assert_eq!(refs("[3-5] and [6–9]"), [citation("3"), citation("6")]);
        assert!(refs("the interval [a, b] and [see below]").is_empty());
    }

    #[test]
    fn intervals_and_lists_of_values_are_no_citations() {
        for line in ["on [0,1] and [0, t]", "[1, ∞]", "[−1, 1]", "[1, n]", "[1, n-1]", "[x0, x1]", "[1, . . . , 9]", "[1.2, 3.4]", "[1, 1, 2]"] {
            assert!(refs(line).is_empty(), "{line}: {:?}", refs(line));
        }
        assert!(refs("for x ∈ [1, 2], the interval [3, 4]").is_empty());
        let citation = |k: &str| Reference::Citation(k.to_owned());
        assert_eq!(refs("in [1, 2] and [10, 20]"), ["1", "2", "10", "20"].map(citation));
        assert_eq!(refs("a confidence interval [12]"), [citation("12")]);
        // The place in the cited work can look like a value, or be a reference too.
        for line in ["[7, II §6]", "[7, Ch. 4]", "[1, I]", "[7, 27A, B]", "[7, Ch. 3, §§2, 7]", "[7, s53, 60]", "[7, A]"] {
            let key = line.trim_start_matches('[').split(',').next().unwrap();
            assert!(refs(line).contains(&citation(key)), "{line}: {:?}", refs(line));
        }
    }

    #[test]
    fn a_citation_covers_its_brackets_alone_and_just_its_key_in_a_list() {
        let found = references_in("x [12] y");
        assert_eq!(found[0].range, 2..6);
        let found = references_in("[1, 22]");
        assert_eq!((found[0].range.clone(), found[1].range.clone()), (1..2, 4..6));
    }

    #[test]
    fn a_place_in_a_cited_work_is_no_reference() {
        let citation = |k: &str| Reference::Citation(k.to_owned());
        assert_eq!(refs("by a theorem [8, 7.6], [73, §1.4], all"), ["8", "73"].map(citation));
        assert_eq!(refs("a theorem ([14, II.6.9]) and [24, III §2, Theorem 1]"), ["14", "24"].map(citation));
        // The bracket goes on to the next line.
        assert!(refs("see [73, §1.4,").is_empty());
        assert!(refs("as in Theorem [3.2]").contains(&label(Kind::Theorem, "3.2")), "a number with a dot can be the theorem's own");
    }

    #[test]
    fn a_section_figure_or_table_with_its_number_in_brackets_is_read_as_a_citation_too() {
        for (word, kind) in [("Section", Kind::Section), ("Figure", Kind::Figure), ("Table", Kind::Table)] {
            let found = refs(&format!("see {word} [3], where"));
            assert!(found.contains(&label(kind, "3")) && found.contains(&Reference::Citation("3".to_owned())), "{word}: {found:?}");
        }
        for line in ["see Section [3, 7.6] for", "the table [3] of", "Algorithm [3] is"] {
            assert_eq!(refs(line), [Reference::Citation("3".to_owned())], "{line}");
        }
    }

    #[test]
    fn a_link_on_the_key_alone_after_section_is_a_citation() {
        let (pages, _) = linked(&[&["see Section [3] here"], &["x"]]);
        let lines = pages[0].as_ref().unwrap();
        let under = |part: &str| -> HashSet<usize> {
            let start = lines[0].text.find(part).unwrap();
            lines[0].glyphs[start..start + part.len()].iter().copied().collect()
        };
        assert_eq!(reference_under(lines, &under("[3]")), Some(Reference::Citation("3".to_owned())));
        assert_eq!(reference_under(lines, &under("Section [3]")), Some(label(Kind::Section, "3")));
    }

    #[test]
    fn a_half_open_interval_hides_no_reference_after_it() {
        for interval in ["[0, 1)", "[0, ∞)", "[1, 2)", "[0, f(1))"] {
            let line = format!("on {interval} by Theorem 3.2 and the long proof of the main result of Smith (2009), see [12]");
            let found = refs(&line);
            assert!(found.contains(&label(Kind::Theorem, "3.2")), "{line}: {found:?}");
            assert!(found.contains(&Reference::Citation("12".to_owned())), "{line}: {found:?}");
            assert!(found.iter().any(|r| matches!(r, Reference::AuthorYear { .. })), "{line}: {found:?}");
        }
    }

    #[test]
    fn the_number_of_an_exercise_is_told_from_that_of_a_heading() {
        for line in [
            "1.12. Let V be",
            "1.12. (a) Let V",
            "1.12. * Let V",
            "1.12. The index is finite.",
            "1.12. Every one of the round things here has an index in",
        ] {
            assert_eq!(item_number(line), Some(0..line.find(' ').unwrap()), "{line}");
        }
        for line in
            ["4.1 Round Things", "4.1 A Round Thing", "4.1. Round things and squares", "4.1 Let It Be . . . . . 12", "2.17 shows that.", "1.12"]
        {
            assert_eq!(item_number(line), None, "{line}");
        }
    }

    #[test]
    fn a_long_list_of_citations_is_read_to_its_end() {
        let keys: Vec<String> = (100..120).map(|n| n.to_string()).collect();
        assert_eq!(refs(&format!("see [{}].", keys.join(", "))).len(), keys.len());
    }

    #[test]
    fn a_link_on_a_key_finds_it_in_a_bracket_broken_over_lines() {
        for (line, key) in [("as proved in [12,", "12"), ("14], where it is", "14")] {
            let (pages, _) = linked(&[&[line]]);
            let lines = pages[0].as_ref().unwrap();
            let start = line.find(key).unwrap();
            let under = lines[0].glyphs[start..start + 2].iter().copied().collect();
            assert_eq!(reference_under(lines, &under), Some(Reference::Citation(key.to_owned())), "{line}");
        }
    }

    #[test]
    fn a_copyright_notice_is_no_citation() {
        for line in ["Made Up Press, LLC 2009", "Made-Up-Verlag 2009", "© Smith 2009", "Copyright Smith 2009"] {
            assert!(refs(line).is_empty(), "{line}");
        }
        assert_eq!(refs("the history of copyright (Smith 2009) is").len(), 1, "a work about copyright");
    }

    #[test]
    fn a_contents_link_is_only_redirected_to_a_heading_with_its_title() {
        let (pages, under) = linked(&[&["§1. Round Things"], &["I.1 Round Things", "text of it"], &["1. Show that it is round.", "more"]]);
        assert_eq!(check_link(pages, 0, &under, 1), LinkCheck::Keep);
        let (pages, under) = linked(&[&["§1. Round Things"], &["other topics", "text of it"], &["1. Round Things", "text of it"]]);
        let LinkCheck::Redirect { places, .. } = check_link(pages, 0, &under, 1) else { panic!("kept") };
        assert!(places.iter().all(|p| p.0 == 2));
        // A title in lower case counts too, and the leaders and page number after one do not.
        let (pages, under) = linked(&[&["§1. round things"], &["I.1 round things", "text of it"], &["1. Show that it is round.", "more"]]);
        assert_eq!(check_link(pages, 0, &under, 1), LinkCheck::Keep);
        for entry in ["§3.1 Methods 12", "§3.1 Methods . . . . . 12"] {
            let (pages, under) = linked(&[&[entry], &["other topics", "text of it"], &["3.1 Methods", "text of it"]]);
            assert!(matches!(check_link(pages, 0, &under, 1), LinkCheck::Redirect { .. }), "{entry}");
        }
    }

    #[test]
    fn the_label_of_a_statement_is_told_from_headings_and_sentences() {
        let labelled = |line: &str| statement_label(line).map(|r| line.chars().skip(r.start).take(r.len()).collect::<String>());
        for (line, label) in [
            ("Theorem 1.2. Let x be", "Theorem 1.2."),
            ("Remark 1.1 (Smith) Note", "Remark 1.1"),
            ("2.16 Lemma. The index", "2.16 Lemma."),
            ("Conjecture 1.2. Every", "Conjecture 1.2."),
            ("Definition. A curve is", "Definition."),
        ] {
            assert_eq!(labelled(line).as_deref(), Some(label));
        }
        for line in ["Chapter 1", "4.1 Definitions", "Theorem 1.2 shows that", "The index is finite.", "In 4.1, Smith proves", "See 4.1. We now"] {
            assert_eq!(labelled(line), None, "{line}");
        }
    }

    #[test]
    fn a_bracket_that_never_closes_is_no_citation() {
        assert!(refs("broken [12").is_empty());
        assert!(refs("[").is_empty());
        assert!(refs("]").is_empty());
    }

    #[test]
    fn authors_and_years_make_a_reference() {
        let by = |n: &str, y: &str| Reference::AuthorYear { name: n.to_owned(), year: y.to_owned() };
        assert_eq!(refs("(Smith et al., 2020)"), [by("Smith", "2020")]);
        assert_eq!(refs("Smith and Jones (2019a) found"), [by("Smith", "2019")]);
        assert_eq!(refs("(Smith, 2020; Müller, 1999)"), [by("Smith", "2020"), by("Müller", "1999")]);
        assert_eq!(refs("Lee's 2021"), [by("Lee", "2021")]);
    }

    #[test]
    fn a_caption_beats_a_mention_of_it() {
        let pages = doc(&[&["Figure 3 shows the result", "see Figure 3."], &["Figure 30: another", "Figure 3: the result", "Figure 3. a duplicate"]]);
        assert_eq!(find_definition(&label(Kind::Figure, "3"), &pages), Some((1, 10.0)));
    }

    #[test]
    fn every_candidate_is_kept_the_likeliest_first() {
        let pages = doc(&[&["Figure 3 Shows a mention", "Figure 3 lower case is no candidate"], &["Figure 3: one", "Figure 3. two"]]);
        let found = find_definitions(&label(Kind::Figure, "3"), &pages);
        assert_eq!(found, [(1, [0.0, 0.0]), (1, [0.0, 10.0]), (0, [0.0, 0.0])]);
    }

    #[test]
    fn a_name_common_in_the_bibliography_gives_a_bounded_list() {
        let lines: Vec<&str> = std::iter::repeat_n("Smith, J. A work. 2020.", 100).collect();
        let reference = Reference::AuthorYear { name: "Smith".to_owned(), year: "2020".to_owned() };
        assert_eq!(find_definitions(&reference, &doc(&[&lines])).len(), 32);
    }

    #[test]
    fn a_click_touches_a_glyph_on_it_or_just_beside_it() {
        let rect = [100.0, 200.0, 106.0, 212.0];
        assert!(touches(rect, [103.0, 206.0]));
        assert!(touches(rect, [110.0, 206.0]));
        assert!(touches(rect, [103.0, 217.0]));
        assert!(touches([100.0, 212.0, 106.0, 200.0], [103.0, 206.0]));
    }

    #[test]
    fn a_click_across_empty_page_touches_nothing() {
        let rect = [100.0, 200.0, 106.0, 212.0];
        assert!(!touches(rect, [103.0, 300.0]));
        assert!(!touches(rect, [103.0, 219.0]));
        assert!(!touches(rect, [90.0, 206.0]));
        assert!(!touches(rect, [f32::NAN, 206.0]));
        assert!(!touches([100.0, f32::NAN, 106.0, 212.0], [103.0, 206.0]));
    }

    #[test]
    fn a_caption_without_punctuation_counts_whatever_the_case_of_its_label() {
        let pages = doc(&[&["FIGURE 3 The result"]]);
        assert_eq!(find_definition(&label(Kind::Figure, "3"), &pages), Some((0, 0.0)));
        let pages = doc(&[&["theorem a.1. Something"]]);
        assert_eq!(find_definition(&label(Kind::Theorem, "A.1"), &pages), Some((0, 0.0)));
    }

    #[test]
    fn text_that_is_not_ascii_does_not_trip_the_comparison() {
        let pages = doc(&[&["Fïgure 3: not the word", "§§§", "é"]]);
        assert_eq!(find_definition(&label(Kind::Figure, "3"), &pages), None);
    }

    #[test]
    fn a_mention_is_not_the_definition_when_nothing_else_is() {
        let pages = doc(&[&["Figure 3 shows the result"]]);
        assert_eq!(find_definition(&label(Kind::Figure, "3"), &pages), None);
    }

    #[test]
    fn a_heading_beats_its_line_in_the_contents() {
        let pages = doc(&[&["3.1 Methods ...... 12"], &["some text", "3.1 Methods"]]);
        assert_eq!(find_definition(&label(Kind::Section, "3.1"), &pages), Some((1, 10.0)));
        let pages = doc(&[&["Chapter 2"], &["Chapter 2 is about"]]);
        assert_eq!(find_definition(&label(Kind::Chapter, "2"), &pages), Some((0, 0.0)));
    }

    #[test]
    fn a_heading_beats_an_equal_line_in_a_run_of_headings() {
        let pages = doc(&[
            &["9.2 | Race provides a poor fit", "9.3 | Genetic ancestry", "9.4 | Continuous ancestry"],
            &["see Section 9.3 below", "9.3 | Genetic ancestry", "Having established that race is not useful"],
        ]);
        let reference = label(Kind::Section, "9.3");
        assert_eq!(find_definition(&reference, &pages), Some((1, 10.0)));
        let places = places_of(&pages, &reference);
        assert!(places.iter().any(|m| m.page == 1 && m.line == 1));
        let pages = doc(&[&["9.3 | Genetic ancestry", "Having established that race is not useful"], &["9.3 | Genetic ancestry"]]);
        assert_eq!(find_definition(&reference, &pages), Some((0, 0.0)));
    }

    #[test]
    fn a_heading_followed_by_its_subheading_is_not_in_a_run() {
        let pages = doc(&[
            &["9.2 | Race provides a poor fit", "9.3 | Genetic ancestry", "9.4 | Continuous ancestry"],
            &["9.3 | Genetic ancestry", "9.3.1 | Sub"],
        ]);
        assert_eq!(find_definition(&label(Kind::Section, "9.3"), &pages), Some((1, 0.0)));
    }

    #[test]
    fn a_heading_right_after_its_parent_is_not_in_a_run() {
        let pages = doc(&[
            &["9 | Race and ancestry", "9.1 | Introduction", "Having established that race is not useful"],
            &["9.1 | Introduction", "more text"],
        ]);
        assert_eq!(find_definition(&label(Kind::Section, "9.1"), &pages), Some((0, 10.0)));
    }

    #[test]
    fn an_equation_is_the_line_ending_with_its_number() {
        let pages = doc(&[&["from (3) we get", "E = mc^2    (3)"]]);
        assert_eq!(find_definition(&label(Kind::Equation, "3"), &pages), Some((0, 10.0)));
    }

    #[test]
    fn a_citation_is_looked_up_in_the_bibliography() {
        let pages = doc(&[&["[1] is mentioned early", "[2] too"], &["References", "[1] A. Author. A title.", "[12] B. Author."]]);
        let citation = |k: &str| Reference::Citation(k.to_owned());
        assert_eq!(find_definition(&citation("1"), &pages), Some((1, 10.0)));
        assert_eq!(find_definition(&citation("12"), &pages), Some((1, 20.0)));
        assert_eq!(find_definition(&citation("99"), &pages), None);
    }

    #[test]
    fn numbered_entries_need_the_whole_number() {
        let pages = doc(&[&["Bibliography", "12. A. Author.", "1.5 Not an entry", "1. B. Author."]]);
        assert_eq!(find_definition(&Reference::Citation("1".to_owned()), &pages), Some((0, 30.0)));
    }

    #[test]
    fn an_author_is_found_with_the_right_year() {
        let pages =
            doc(&[&["as Smith (2020) says"], &["References", "Smith, J. (1999). Old work.", "Smith, J. and Lee, K. Newer", "work. Journal, 2020."]]);
        let reference = Reference::AuthorYear { name: "Smith".to_owned(), year: "2020".to_owned() };
        assert_eq!(find_definition(&reference, &pages), Some((1, 20.0)));
    }

    #[test]
    fn lines_keep_their_words_and_map_back_to_glyphs() {
        let glyph = |c: &str, y: f32| crate::text::TextGlyph::new(c, [0.0, y, 1.0, y + 1.0], [[0.0; 2]; 4], [1.0, 0.0]);
        let text = PageText::from_parts(
            vec![glyph("a", 5.0), glyph("fi", 5.0), glyph("b", 5.0), glyph("c", 9.0)],
            vec![0, 0, 0, 1],
            vec![false, false, true, false],
        );
        let lines = lines_of(&text);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "afi b");
        assert_eq!(lines[0].glyphs, [0, 1, 1, 2, 2]);
        assert_eq!((lines[1].text.as_str(), lines[1].y), ("c", 9.0));
    }

    #[test]
    fn a_number_after_a_colon_or_semicolon_is_a_list_item() {
        let line = "The primary HapMap samples were: (1) White people from Utah (CEU); (2) Yoruba people";
        assert!(refs(line).is_empty());
        assert_eq!(refs("see (1) and equations (1) and (2)"), [label(Kind::Equation, "1"), label(Kind::Equation, "1"), label(Kind::Equation, "2")]);
        assert_eq!(refs("by Eq. (2) we get"), [label(Kind::Equation, "2")]);
        assert_eq!(refs("from (3), the"), [label(Kind::Equation, "3")]);
    }

    #[test]
    fn a_bare_number_is_hinted_only_when_the_document_labels_it() {
        let pages = doc(&[&["x = y    (4)", "see (4) and (5), then Eq. (6)"]]);
        let labelled = labelled_equations(&pages[0]);
        let kept: Vec<String> = references_in(&pages[0][1].text)
            .into_iter()
            .filter(|f| !is_unlabelled_number(&pages[0][1].text, f, &labelled))
            .map(|f| f.reference.describe())
            .collect();
        // (5) is dropped, while the labelled (4) and the named Eq. (6) stay.
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().any(|d| d.contains('4')) && kept.iter().any(|d| d.contains('6')));
    }

    fn equation_line(text: &str, spacing: Option<f32>) -> Line {
        Line { text: text.to_owned(), y: 0.0, x: 0.0, glyphs: Vec::new(), spacing }
    }

    #[test]
    fn a_label_is_alone_or_set_apart_and_a_mention_is_spaced_like_prose() {
        let labels = |text: &str, spacing| label_score(&equation_line(text, spacing), Kind::Equation, "5") > 0;
        assert!(labels("(5)", None));
        assert!(labels("x = y (5)", Some(6.0)));
        assert!(!labels("the bound is tight (5)", Some(1.0)));
        // An equation punctuated as part of its sentence keeps its number, and a list number is spaced like the prose around it.
        assert!(labels("x = 0, y = 1; (5)", Some(6.0)));
        assert!(!labels("were (CEU); (5)", Some(1.0)));
        // A mention is not a label however it is spaced.
        for mention in ["as shown in (5)", "see (5)", "by Eq. (5)", "from equation (5)"] {
            assert!(!labels(mention, Some(6.0)), "{mention}");
            assert!(!labels(mention, None), "{mention}");
        }
        // With no other word space to compare with, a number is a label unless it follows a colon or semicolon.
        assert!(labels("x=y (5)", None));
        assert!(!labels("were: (5)", None));
    }

    #[test]
    fn the_more_set_apart_candidate_comes_first() {
        let mut lines = [equation_line("prose that holds (7)", Some(2.0)), equation_line("(7)", None), equation_line("x = y (7)", Some(9.0))];
        lines.iter_mut().enumerate().for_each(|(i, l)| l.x = i as f32);
        let all: Vec<(usize, &Line)> = lines.iter().map(|l| (0, l)).collect();
        let order: Vec<f32> = find_labels(Kind::Equation, "7", &all).iter().map(|&i| all[i].1.x).collect();
        assert_eq!(order, [1.0, 2.0, 0.0]);
    }

    #[test]
    fn a_gap_is_measured_against_the_median_word_space_of_its_line() {
        let glyph = |c: &str, x: f32| crate::text::TextGlyph::new(c, [x, 0.0, x + 1.0, 1.0], [[0.0; 2]; 4], [1.0, 0.0]);
        // Spaces of 1 and 1, then a gap of 6 before the last word.
        let xs = [0.0, 2.0, 4.0, 11.0];
        let text = PageText::from_parts(xs.iter().map(|x| glyph("a", *x)).collect(), vec![0; 4], vec![false, true, true, true]);
        let spacing = lines_of(&text)[0].spacing;
        assert!(spacing.is_some_and(|r| r > SET_APART));
        // A single word space has nothing to be compared with.
        assert_eq!(last_gap_ratio(&[3.0]), None);
    }

    #[test]
    fn word_spaces_drawn_as_glyphs_are_measured_between_the_words() {
        let glyph = |c: &str, x: f32| crate::text::TextGlyph::new(c, [x, 0.0, x + 1.0, 1.0], [[0.0; 2]; 4], [1.0, 0.0]);
        // "a b c" with its spaces drawn, then a wide gap before the last word, as a tab before an equation number leaves.
        let marks = [("a", 0.0), (" ", 1.0), ("b", 2.0), (" ", 3.0), ("c", 4.0), ("d", 11.0)];
        let glyphs: Vec<_> = marks.iter().map(|(c, x)| glyph(c, *x)).collect();
        let n = glyphs.len();
        let text = PageText::from_parts(glyphs, vec![0; n], vec![false, false, false, false, false, true]);
        assert!(lines_of(&text)[0].spacing.is_some_and(|r| r > SET_APART));
        // Read right to left, the same gaps are measured alike.
        let flipped: Vec<_> = marks.iter().map(|(c, x)| glyph(c, 20.0 - x)).collect();
        let text = PageText::from_parts(flipped, text.line_of.clone(), text.space_before.to_vec());
        assert!(lines_of(&text)[0].spacing.is_some_and(|r| r > SET_APART));
    }

    fn defined(pages: &[Vec<Line>], page: usize) -> Vec<Reference> {
        definitions_on(pages, page).into_iter().map(|d| d.reference).collect()
    }

    #[test]
    fn a_page_defines_its_captions_headings_equations_and_entries() {
        let pages = doc(&[
            &["3.1 Methods", "some text", "Figure 3: A plot", "x = y    (4)", "Table 2. Results"],
            &["References", "[1] Knuth. The Art.", "[Lam94] Lamport."],
        ]);
        assert_eq!(defined(&pages, 0), [label(Kind::Section, "3.1"), label(Kind::Figure, "3"), label(Kind::Equation, "4"), label(Kind::Table, "2")]);
        assert_eq!(defined(&pages, 1), [Reference::Citation("1".to_owned()), Reference::Citation("Lam94".to_owned())]);
    }

    #[test]
    fn a_sentence_that_mentions_a_figure_defines_nothing() {
        let pages = doc(&[&["Figure 3 shows the plot.", "as in Table 2 above", "from (4) we get"]]);
        assert!(defined(&pages, 0).is_empty());
    }

    #[test]
    fn author_year_entries_are_found_in_the_bibliography() {
        let pages = doc(&[&["References", "Smith, J. A study of", "things. 2020.", "Deep learning for stuff"]]);
        assert_eq!(defined(&pages, 0), [Reference::AuthorYear { name: "Smith".to_owned(), year: "2020".to_owned() }]);
    }

    #[test]
    fn an_author_is_a_whole_word_of_an_entry_and_not_a_part_of_one() {
        let pages = doc(&[&["References", "Wu, A. Better decoding. 2026.", "Roe, B. Reliable systems. 2026."]]);
        for name in ["Dec", "Li"] {
            let reference = Reference::AuthorYear { name: name.to_owned(), year: "2026".to_owned() };
            assert!(find_definitions(&reference, &pages).is_empty(), "{name}");
        }
        let pages = doc(&[&["References", "Wu, A. Better decoding. 2026.", "Li, C. A study. 2026."]]);
        let reference = Reference::AuthorYear { name: "Li".to_owned(), year: "2026".to_owned() };
        assert_eq!(find_definition(&reference, &pages), Some((0, 20.0)));
    }

    #[test]
    fn a_month_and_a_year_are_a_date_and_not_a_reference() {
        for date in ["on 22 Dec 2026", "in May 2020", "December 2026", "Dec. 2026", "(June 2021)", "since Sept. 2019,"] {
            assert_eq!(refs(date), [], "{date}");
        }
    }

    #[test]
    fn a_possessive_apostrophe_is_no_part_of_a_surname() {
        for name in ["Jones’", "Jones'", "Jones's"] {
            assert_eq!(surname(name), Some("Jones"), "{name}");
        }
    }

    #[test]
    fn an_author_named_like_a_month_is_still_a_reference() {
        let may = Reference::AuthorYear { name: "May".to_owned(), year: "2020".to_owned() };
        assert_eq!(refs("May et al., 2020"), std::slice::from_ref(&may));
        assert_eq!(refs("May and Jones (2020)"), [may]);
    }

    #[test]
    fn two_months_and_a_year_are_a_date() {
        for date in ["March and April 2020", "April & May 2020", "March-April 2020"] {
            assert_eq!(refs(date), [], "{date}");
        }
    }

    #[test]
    fn a_name_is_matched_as_a_word_that_starts_in_the_window() {
        assert!(has_word("Smith\u{2019}s, and O\u{2019}Brien", "O'Brien", 40) && has_word("Smith\u{2019}s survey", "Smith", 40));
        assert!(has_word("A. Smith\u{2010}Jones,", "Smith-Jones", 40) && !has_word("A. Smith-Jones,", "Jones", 40));
        assert!(!has_word("Go\u{301}mez", "Go", 40));
        // A word that starts inside the window counts whole, and one that starts after it does not.
        assert!(has_word("A. Berg", "Berg", 4) && !has_word("A. Bergman", "Berg", 4) && !has_word("A. Berg", "Berg", 3));
    }

    #[test]
    fn mentions_are_every_reference_but_the_caption_itself() {
        let pages = doc(&[&["Figure 3: A plot", "text"], &["as Figure 3 shows", "and fig. 3 and Figure 4", "Figure 3: A plot"]]);
        let target = definitions_on(&pages, 0).remove(0);
        let found: Vec<(usize, usize)> = mentions_of(&pages, &target.reference).into_iter().map(|m| (m.page, m.line)).collect();
        assert_eq!(found, [(1, 0), (1, 1)]);
    }

    #[test]
    fn the_caption_is_one_of_the_places_among_its_mentions() {
        let pages = doc(&[&["as Figure 3 shows", "text"], &["Figure 3: A plot", "and Figure 3 again"]]);
        let target = definitions_on(&pages, 1).remove(0);
        let found: Vec<(usize, usize)> = places_of(&pages, &target.reference).into_iter().map(|m| (m.page, m.line)).collect();
        assert_eq!(found, [(0, 0), (1, 0), (1, 1)]);
        let lonely = doc(&[&["Figure 3: A plot"]]);
        assert!(places_of(&lonely, &target.reference).is_empty());
    }

    #[test]
    fn the_place_of_the_definition_is_the_line_smart_jump_lands_on() {
        // A line that only looks a bit like the caption comes before the caption on the same page.
        let pages = doc(&[&["as Figure 3 shows"], &["Figure 3 Shows the plot", "Figure 3: A plot"]]);
        let reference = label(Kind::Figure, "3");
        let (page, point) = find_definitions(&reference, &pages)[0];
        let lands = pages[page].iter().position(|l| [l.x, l.y] == point);
        let marked: Vec<(usize, usize)> = places_of(&pages, &reference).into_iter().map(|m| (m.page, m.line)).filter(|&(p, _)| p == page).collect();
        assert_eq!(marked, [(page, lands.unwrap())]);
    }

    #[test]
    fn a_definition_that_defines_nothing_on_its_page_is_still_a_place() {
        // A heading whose title ends in a digit is where smart jump lands, though `g r` does not label it.
        let pages = doc(&[&["3 Results on CIFAR-10", "text"], &["see Section 3"]]);
        let reference = label(Kind::Section, "3");
        assert!(definitions_on(&pages, 0).is_empty());
        let found: Vec<(usize, usize)> = places_of(&pages, &reference).into_iter().map(|m| (m.page, m.line)).collect();
        assert_eq!(found, [(0, 0), (1, 0)]);
    }

    #[test]
    fn a_sentence_ending_in_an_equation_reference_is_a_mention() {
        let pages = doc(&[&["x = y    (4)", "the bound in Eq. (4)", "see (4)"]]);
        let target = definitions_on(&pages, 0).remove(0);
        assert_eq!(target.line, 0);
        assert_eq!(definitions_on(&pages, 0).len(), 1);
        let found: Vec<usize> = mentions_of(&pages, &target.reference).into_iter().map(|m| m.line).collect();
        assert_eq!(found, [1, 2]);
    }

    #[test]
    fn an_equation_number_is_not_a_mention_of_itself() {
        let pages = doc(&[&["x = y    (4)", "by Eq. (4) and (4) again"]]);
        let target = definitions_on(&pages, 0).remove(0);
        assert_eq!(mentions_of(&pages, &target.reference).len(), 2);
    }

    #[test]
    fn a_citation_is_mentioned_outside_its_entry() {
        let pages = doc(&[&["as in [1, 2]."], &["References", "[1] Knuth. 1984", "[2] Lamport 1994"]]);
        let target = definitions_on(&pages, 1).remove(0);
        let found: Vec<(usize, Range<usize>)> = mentions_of(&pages, &target.reference).into_iter().map(|m| (m.page, m.range)).collect();
        assert_eq!(found, [(0, 7..8)]);
    }

    #[test]
    fn a_value_in_brackets_is_no_equation() {
        assert!(refs("0.48 0.05 (0.09) and (0.5)").is_empty());
        assert_eq!(refs("as (10) gives"), [label(Kind::Equation, "10")]);
    }

    #[test]
    fn a_heading_after_a_separator_is_mentioned_by_its_number_in_brackets() {
        let pages = doc(&[&["3.2 | Estimation", "Some text"], &["by sibling GWAS (see [3.2]) and"]]);
        let target = definitions_on(&pages, 0).remove(0);
        assert_eq!(target.reference, label(Kind::Section, "3.2"));
        assert_eq!(mentions_of(&pages, &target.reference).len(), 1);
    }

    #[test]
    fn an_interval_in_brackets_is_no_section() {
        let sections = |line: &str| refs(line).into_iter().filter(|r| matches!(r, Reference::Labelled { .. })).count();
        assert_eq!(sections("CI [1.2, 3.4] and [0.09]"), 0);
        assert_eq!(sections("see [3.2]"), 1);
    }

    #[test]
    fn only_what_is_referred_to_elsewhere_is_mentioned() {
        let pages = doc(&[&["Figure 3: A plot", "Figure 4: Another", "as Figure 3 shows"]]);
        let written = written(&pages);
        let seen = mentioned(&pages, &written);
        assert!(seen.contains(&label(Kind::Figure, "3")));
        assert!(!seen.contains(&label(Kind::Figure, "4")));
    }

    #[test]
    fn a_page_with_no_such_number_has_no_definitions() {
        assert!(definitions_on(&doc(&[&["x"]]), 5).is_empty());
    }

    #[test]
    fn a_caption_wins_over_a_mention_and_only_captioned_things_have_one() {
        let line = |text: &str, y| Line { text: text.to_owned(), y, x: 72.0, glyphs: Vec::new(), spacing: None };
        let lines = [line("Figure 1(a) shows the fit.", 100.0), line("Figure 1: a made-up plot", 300.0), line("2 Methods", 400.0)];
        let named = |kind, number: &str| Reference::Labelled { kind, number: number.to_owned() };
        let found = |kind, number: &str, lines: &[Line]| caption_on(&named(kind, number), lines).map(|l| l.y);
        assert_eq!(found(Kind::Figure, "1", &lines), Some(300.0));
        assert_eq!(found(Kind::Figure, "2", &lines), None);
        assert_eq!(found(Kind::Section, "2", &lines), None);
    }

    #[test]
    fn a_caption_is_told_from_a_panel_of_it_by_what_follows_the_number() {
        let line = |text: &str, y| Line { text: text.to_owned(), y, x: 72.0, glyphs: Vec::new(), spacing: None };
        let figure = Reference::Labelled { kind: Kind::Figure, number: "1".to_owned() };
        let mention = line("Fig. 1(a) shows the fit.", 100.0);
        for caption in ["Fig. 1. Overview", "Fig. 1 | Overview", "Fig. 1 Overview", "Fig. 1 (a) Overview"] {
            let lines = [mention.clone(), line(caption, 300.0)];
            assert_eq!(caption_on(&figure, &lines).map(|l| l.y), Some(300.0), "{caption}");
        }
        assert!(caption_on(&figure, std::slice::from_ref(&mention)).is_none());
    }

    #[test]
    fn the_box_of_an_entry_holds_its_wrapped_lines_and_nothing_after_it() {
        // Each line's left, top and text, the lines 10 tall and 200 wide.
        let height = |lines: &[(f32, f32, &str)]| {
            let found = entry_box(lines.iter().map(|&(x, y, text)| (text, [x, y, x + 200.0, y + 10.0]))).unwrap();
            found[3] - found[1]
        };
        // The next entry ends it, in each style, and not a wrapped line that starts with a bracket or a year, set in or not.
        assert_eq!(height(&[(50.0, 100.0, "[1] A. Made"), (50.0, 111.0, "[Online]. At"), (50.0, 122.0, "[2] B. Up")]), 21.0);
        assert_eq!(height(&[(50.0, 100.0, "[Ma19] A. Made"), (50.0, 111.0, "[Online]. At"), (50.0, 122.0, "[Up20] B. Up")]), 21.0);
        assert_eq!(height(&[(50.0, 100.0, "9. A. Made"), (50.0, 111.0, "1986. Reprint"), (45.0, 122.0, "10. B. Up")]), 21.0);
        assert_eq!(height(&[(50.0, 100.0, "(1) A. Made"), (50.0, 111.0, "(2012). Title"), (50.0, 122.0, "(2) B. Up")]), 21.0);
        // So do a gap, though not the space of double spacing, and the top of the next column.
        assert_eq!(height(&[(50.0, 100.0, "[1] A. Made"), (70.0, 111.0, "title"), (50.0, 130.0, "Index")]), 21.0);
        assert_eq!(height(&[(50.0, 100.0, "[1] A. Made"), (70.0, 123.0, "title"), (70.0, 146.0, "of it"), (50.0, 169.0, "[2] B")]), 56.0);
        assert_eq!(height(&[(50.0, 100.0, "[1] A. Made"), (320.0, 100.0, "title"), (320.0, 111.0, "of it")]), 10.0);
        assert_eq!(height(&[(50.0, 400.0, "[1] A. Made"), (320.0, 50.0, "title")]), 10.0);
    }

    #[test]
    fn a_citation_finds_its_entry_where_its_link_points_a_line_too_high() {
        let line = |text: &str, y| Line { text: text.to_owned(), y, x: 56.0, glyphs: Vec::new(), spacing: None };
        let lines = [line("[11] A. Made. A first title", 100.0), line("that wraps.", 111.0), line("[12] B. Up. Another title.", 122.0)];
        let boxes: Vec<_> = lines.iter().map(|l| ([56.0, l.y, 300.0, l.y + 8.0], [1.0, 0.0])).collect();
        let cited = |key: &str| Reference::Citation(key.to_owned());
        // The link's own spot is on the end of the entry before.
        let snapped = snap_line(&boxes, Some(53.0), 107.0).map(|i| lines[i].y);
        let entry = entry_on(&cited("12"), &lines).map(|l| l.y);
        assert_eq!((snapped, entry), (Some(111.0), Some(122.0)));
        assert!(entry_on(&cited("1"), &lines).is_none());
        // Two lines that open alike leave it unclear which is meant.
        let twice = [lines[2].clone(), line("[12] shows it", 300.0)];
        assert!(entry_on(&cited("12"), &twice).is_none());
    }

    #[test]
    fn a_statement_with_its_number_first_is_found() {
        let line = |text: &str, y| Line { text: text.to_owned(), y, x: 72.0, glyphs: Vec::new(), spacing: None };
        let lines = [line("2.16 Lemmas are used here", 80.0), line("2.1 Lemma. Not this.", 90.0), line("2.16 Lemma. For each n", 100.0)];
        let lemma = Reference::Labelled { kind: Kind::Lemma, number: "2.16".to_owned() };
        assert_eq!(statements_on(&lemma, &lines).iter().map(|l| l.y).collect::<Vec<_>>(), [100.0]);
        // A label the usual way round wins, and a section's heading or a wrapped sentence is no statement.
        let lines = [line("4.1 Definitions", 80.0), line("4.1. Definition 3.1 gives", 90.0), line("4.1 Definition. Or this.", 95.0)];
        let definition = Reference::Labelled { kind: Kind::Definition, number: "4.1".to_owned() };
        let found = |lines: &[Line]| statements_on(&definition, lines).iter().map(|l| l.y).collect::<Vec<_>>();
        assert_eq!(found(&lines), [95.0]);
        assert_eq!(found(&[lines[2].clone(), line("Definition 4.1 (Graph). A", 100.0)]), [100.0, 95.0]);
    }

    #[test]
    fn a_dotted_number_is_read_from_a_links_text_without_its_part() {
        for (text, number) in
            [("2.17", Some("2.17")), ("4.4d,", Some("4.4")), ("(2.17)", None), ("Lemma 2.16.3", Some("2.16.3")), ("12", None), ("e.g. this", None)]
        {
            assert_eq!(dotted_number(text), number, "{text}");
        }
        assert!(opens_with_named_number("Conjecture 1.2. Every", "1.2") && !opens_with_named_number("Conjecture 1.2 says", "1.2"));
        assert!(opens_with_number("2.17 f(x) = 1", "2.17") && !opens_with_number("2.171 Theorem", "2.17"));
    }
}
