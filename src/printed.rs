//! A table of contents for a document with no outline and no links, such as a scanned book, read from the page numbers in its
//! printed contents.
use std::collections::{HashMap, HashSet};

use crate::doc::TocEntry;
use crate::smart::{Kind, Line, Reference, opening_label};
use crate::whole::Piece;

/// The fewest entries that make a table of contents, and the fewest on any one of its pages.
const MIN_ENTRIES: usize = 5;
const MIN_ON_PAGE: usize = 3;
/// Right edges this close, in points, are the same column of page numbers.
const ALIGNED: f32 = 4.0;
/// How much further in than the others an entry starts when it belongs to the one above it.
const INDENTED: f32 = 6.0;
/// The fewest titles that must be found on the page their entry leads to, and the share of the entries they must be.
const MIN_FOUND: usize = 3;
const FOUND_SHARE: f32 = 0.25;
/// How many pages can be left out between one entry and the next.
const MAX_DRIFT: isize = 3;
/// The lines this close to the top one, in points, are in the header with it.
const HEADER: f32 = 6.0;

/// A row of a contents page: an entry or, with no number, the start of one.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    title: String,
    /// The printed number of the page it leads to.
    number: Option<usize>,
    page: usize,
    left: f32,
    /// From the top of the entry to its bottom, in page points.
    span: [f32; 2],
}

/// Where on the contents pages the entry `entry` of the table of contents is printed.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    page: usize,
    span: [f32; 2],
    entry: usize,
}

/// What the printed contents of a document come to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Printed {
    pub toc: Vec<TocEntry>,
    pub places: Vec<Place>,
}

fn is_contents_heading(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().filter(|w| !is_page_number(w)).collect();
    matches!(words.join(" ").to_lowercase().as_str(), "contents" | "table of contents")
}

/// Whether a word is a page number, in digits or in roman numerals as a preface has.
fn is_page_number(word: &str) -> bool {
    !word.is_empty() && word.len() <= 6 && (word.chars().all(|c| c.is_ascii_digit()) || word.chars().all(|c| "ivxlc".contains(c)))
}

/// The title of a row and the page number that ends it, set apart by a space or by dots: one dot is that of "Lemma 3.1".
fn split_number(text: &str) -> Option<(&str, &str)> {
    let (title, last) = text.rsplit_once([' ', '.', '…', '·'])?;
    let one_dot = text[title.len()..].starts_with('.') && !title.ends_with(['.', ' ']);
    (is_page_number(last) && !one_dot).then_some((title, last))
}

/// Whether a row is the heading of a list of something else after the contents, which starts again from the front.
fn is_other_list(text: &str) -> bool {
    let text = text.to_lowercase();
    text.starts_with("list of ") || ["figures", "tables", "illustrations"].contains(&text.as_str())
}

/// The pieces of a page in rows from the top, each row from the left.
fn rows(pieces: &[Piece]) -> Vec<Vec<&Piece>> {
    let middle = |p: &Piece| (p.rect[1] + p.rect[3]) / 2.0;
    let mut pieces: Vec<&Piece> = pieces.iter().filter(|p| !p.text.trim().is_empty()).collect();
    pieces.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
    let mut rows: Vec<Vec<&Piece>> = Vec::new();
    for piece in pieces {
        match rows.last_mut().filter(|row| row.last().is_some_and(|last| middle(piece) - middle(last) < 0.5 * piece.size)) {
            Some(row) => row.push(piece),
            None => rows.push(vec![piece]),
        }
    }
    rows.iter_mut().for_each(|row| row.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0])));
    rows
}

/// The right edge most of `edges` share.
fn column(edges: &[f32]) -> Option<f32> {
    let sharing = |edge: f32| edges.iter().filter(|e| (**e - edge).abs() <= ALIGNED).count();
    edges.iter().copied().max_by_key(|edge| sharing(*edge))
}

/// A title with the `1` of "§1." put back where a scan has the letter l for it.
fn with_one(title: &str) -> String {
    let rest = title.strip_prefix("§l").filter(|rest| rest.starts_with(['.', ' ']));
    rest.map_or_else(|| title.to_owned(), |rest| format!("§1{rest}"))
}

/// The entries of one page, without the headings over them that have no number. Empty for a page that lists too few.
fn entries_on(page: usize, pieces: &[Piece]) -> Vec<Row> {
    let rows: Vec<(String, Vec<&Piece>)> =
        rows(pieces).into_iter().map(|row| (row.iter().map(|p| p.text.trim()).collect::<Vec<_>>().join(" "), row)).collect();
    let right = |row: &[&Piece]| row.iter().map(|p| p.rect[2]).fold(f32::MIN, f32::max);
    let edges: Vec<f32> = rows.iter().filter(|(text, _)| split_number(text).is_some()).map(|(_, row)| right(row)).collect();
    let Some(edge) = column(&edges) else { return Vec::new() };
    let mut found: Vec<Row> = Vec::new();
    // A chapter listed with no number of its own, which starts where the first entry under it does.
    let mut chapter: Option<Row> = None;
    // What has no number yet: a "CHAPTER I" over its title, or the first line of a title that wraps.
    let mut open: Option<Row> = None;
    for (text, row) in &rows {
        if is_contents_heading(text) {
            continue;
        }
        let split = split_number(text).filter(|_| (right(row) - edge).abs() <= ALIGNED);
        let (title, last) = split.map_or((text.as_str(), None), |(title, last)| (title, Some(last)));
        if last.is_none() && is_other_list(title) {
            break;
        }
        let title = title.trim_end_matches(['.', '…', '·', ' ']);
        let starts = is_chapter(title) || section_number(title).is_some();
        if starts && open.as_ref().is_some_and(|open| is_chapter(&open.title)) {
            chapter = open.take();
        }
        let goes_on = |open: &Row| is_chapter(&open.title) || title.starts_with(char::is_lowercase);
        let bottom = row.iter().map(|p| p.rect[3]).fold(f32::MIN, f32::max);
        let entry = match open.take().filter(goes_on) {
            Some(start) => Row { title: format!("{} {title}", start.title), span: [start.span[0], bottom], ..start },
            None => Row { title: with_one(title), number: None, page, left: row[0].rect[0], span: [row[0].rect[1], bottom] },
        };
        match last {
            // One in roman numerals leads to the front matter, which is numbered apart.
            Some(last) => {
                let Ok(number) = last.parse() else { continue };
                found.extend(chapter.take().into_iter().chain([entry]).map(|row| Row { number: Some(number), ..row }));
            }
            None => open = Some(entry),
        }
    }
    if found.len() >= MIN_ON_PAGE { found } else { Vec::new() }
}

/// The entries of the contents pages: the first page headed "Contents" that lists some, and those after it that go on.
/// `pieces_of` gives the lines of a page as boxes, and is asked for no more pages than that takes.
fn contents_rows(pages: &[Vec<Line>], pieces_of: impl Fn(usize) -> Vec<Piece>) -> Vec<Row> {
    let headed = (0..pages.len()).filter(|&page| pages[page].iter().any(|line| is_contents_heading(&line.text)));
    let Some((first, mut found)) = headed.map(|page| (page, entries_on(page, &pieces_of(page)))).find(|(_, rows)| !rows.is_empty()) else {
        return Vec::new();
    };
    for page in first + 1..pages.len() {
        let more = entries_on(page, &pieces_of(page));
        // A list of figures starts again from the front.
        if more.is_empty() || more[0].number < found.last().and_then(|row| row.number) {
            break;
        }
        found.extend(more);
    }
    let forward = found.windows(2).filter(|w| w[0].number <= w[1].number).count();
    if found.len() >= MIN_ENTRIES && forward * 10 >= (found.len() - 1) * 9 { found } else { Vec::new() }
}

/// The letters of a title without the number before it, to compare one in the contents with a heading whatever the spacing
/// and case. `None` for too few to tell.
fn letters(title: &str) -> Option<String> {
    let first = title.split_whitespace().next()?;
    let numbered = first.contains('§') || first.contains(|c: char| c.is_ascii_digit());
    let rest = if numbered { title.trim_start().strip_prefix(first)? } else { title };
    let letters: String = rest.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect();
    (letters.chars().count() >= 4).then_some(letters)
}

/// A title without the "Chapter 1" before it, which a heading has on a line of its own.
fn without_label(title: &str) -> &str {
    if !is_chapter(title) {
        return title;
    }
    title.splitn(3, ' ').nth(2).unwrap_or(title)
}

/// How many pages come before the printed page 0, which the most titles agree on that are a line of the page their entry
/// leads to. `None` when too few do: the contents were misread, or are of another book.
fn offset(rows: &[Row], pages: &[Vec<Line>]) -> Option<isize> {
    let mut titled: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        if let Some(letters) = letters(without_label(&row.title)) {
            titled.entry(letters).or_default().push(i);
        }
    }
    let listed: HashSet<usize> = rows.iter().map(|row| row.page).collect();
    let mut agreeing: HashMap<isize, HashSet<usize>> = HashMap::new();
    for (page, lines) in pages.iter().enumerate().filter(|(page, _)| !listed.contains(page)) {
        for i in lines.iter().filter_map(|line| titled.get(&letters(&line.text)?)).flatten() {
            let Some(number) = rows[*i].number else { continue };
            agreeing.entry(page as isize - number as isize).or_default().insert(*i);
        }
    }
    let (offset, found) = agreeing.into_iter().map(|(offset, rows)| (offset, rows.len())).max_by_key(|&(offset, n)| (n, -offset))?;
    (found >= MIN_FOUND && found as f32 >= FOUND_SHARE * rows.len() as f32).then_some(offset)
}

/// How far the page the entry `rows[i]` leads to is from the one its number gives, when its title is a line of a page close by.
fn drift(rows: &[Row], i: usize, offset: isize, pages: &[Vec<Line>]) -> Option<isize> {
    let title = letters(without_label(&rows[i].title))?;
    let expected = rows[i].number? as isize + offset;
    // Whether the title is on the page that far away, in the header if `header` and else below it.
    let on = |drift: &isize, header: bool| {
        let page = usize::try_from(expected + drift).ok().filter(|page| rows.iter().all(|row| row.page != *page));
        let Some(lines) = page.and_then(|page| pages.get(page)) else { return false };
        let top = lines.iter().map(|line| line.y).fold(f32::MAX, f32::min);
        lines.iter().any(|line| (line.y <= top + HEADER) == header && letters(&line.text).as_ref() == Some(&title))
    };
    let below = (0..=MAX_DRIFT).flat_map(|far| [-far, far]).find(|drift| on(drift, false));
    // A title at the top can be the header of every page after the heading, so only the first of those will do.
    below.or_else(|| (-MAX_DRIFT..=0).find(|drift| on(drift, true)))
}

/// The page each entry leads to, which can be past the end. The offset changes along a book whose blank pages were left out,
/// so it follows the titles, both ways from one that is where `offset` says.
fn leads_to(rows: &[Row], pages: &[Vec<Line>], offset: isize) -> Vec<Option<usize>> {
    let start = (0..rows.len()).find(|&i| drift(rows, i, offset, pages) == Some(0)).unwrap_or(0);
    let mut offsets = vec![None; rows.len()];
    let mut follow = |order: &mut dyn Iterator<Item = usize>| {
        let mut offset = offset;
        for i in order {
            offsets[i] = drift(rows, i, offset, pages).map(|drift| offset + drift);
            offset = offsets[i].unwrap_or(offset);
        }
    };
    follow(&mut (start..rows.len()));
    follow(&mut (0..start).rev());
    // One whose title isn't found goes by the one before it, as blank pages come before a chapter.
    let mut last = offsets.iter().flatten().next().copied().unwrap_or(offset);
    let led = rows.iter().zip(offsets).map(|(row, offset)| {
        last = offset.unwrap_or(last);
        row.number.and_then(|number| usize::try_from(number as isize + last).ok())
    });
    led.collect()
}

fn is_chapter(title: &str) -> bool {
    matches!(opening_label(title), Some(Reference::Labelled { kind: Kind::Chapter | Kind::Appendix, .. }))
}

/// Whether the chapters are called that, so that what has only a number is a section. An appendix doesn't tell, as it also
/// comes after chapters that have only a number.
fn says_chapter<'a>(mut titles: impl Iterator<Item = &'a str>) -> bool {
    titles.any(|title| matches!(opening_label(title), Some(Reference::Labelled { kind: Kind::Chapter, .. })))
}

/// The number a section's title starts with, such as `3` in "§3. Groups" or `3.1` in "3.1 Groups". A scan can have a
/// letter for the `1` of "§1."
fn section_number(title: &str) -> Option<&str> {
    let first = title.split_whitespace().next()?;
    let number = first.trim_start_matches('§').trim_end_matches('.');
    if first.starts_with('§') && ["l", "I"].contains(&number) {
        return Some("1");
    }
    let digits = number.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    digits.then_some(number)
}

/// Whether a line starts with the number of the section `title`, in a way that only a heading does: "§3." or "3.1".
fn same_section(line: &str, title: &str) -> bool {
    let number = section_number(line).filter(|number| line.trim_start().starts_with('§') || number.contains('.'));
    number.is_some() && number == section_number(title)
}

/// How far down an entry is: a chapter at the top, a section under it, and by its dots a section of a section.
fn depth(row: &Row, chapters: bool, left: f32) -> usize {
    if is_chapter(&row.title) {
        return 0;
    }
    match section_number(&row.title) {
        Some(number) => number.matches('.').count().max(usize::from(chapters)),
        None => usize::from(row.left > left + INDENTED),
    }
}

/// Reads the printed contents of a document, given the lines of every page. Nothing when there are none, or when what they
/// say doesn't fit the pages.
pub fn read(pages: &[Vec<Line>], pieces_of: impl Fn(usize) -> Vec<Piece>) -> Printed {
    let rows = contents_rows(pages, pieces_of);
    if rows.is_empty() {
        return Printed::default();
    }
    let Some(offset) = offset(&rows, pages) else { return Printed::default() };
    let chapters = says_chapter(rows.iter().map(|row| row.title.as_str()));
    let mut printed = Printed::default();
    for (row, page) in rows.iter().zip(leads_to(&rows, pages, offset)) {
        let Some((page, lines)) = page.and_then(|page| Some((page, pages.get(page)?))) else { continue };
        let left = rows.iter().filter(|other| other.page == row.page).map(|other| other.left).fold(f32::MAX, f32::min);
        let title = letters(without_label(&row.title));
        // The last of them, as a header over the page can read the same.
        let heading = lines.iter().filter(|line| title.is_some() && letters(&line.text) == title).max_by(|a, b| a.y.total_cmp(&b.y));
        // A scan can misread the title and not the number.
        let heading = heading.or_else(|| lines.iter().find(|line| same_section(&line.text, &row.title)));
        printed.places.push(Place { page: row.page, span: row.span, entry: printed.toc.len() });
        printed.toc.push(TocEntry {
            title: row.title.clone(),
            depth: depth(row, chapters, left),
            page,
            x: heading.map(|line| line.x),
            y: heading.map_or(0.0, |line| line.y),
            rect: None,
            point: heading.is_some(),
        });
    }
    printed
}

impl Printed {
    /// The entry that `reference`, written at the point `from` of a page, names: the one it is printed in, the chapter with
    /// that number, or the section with it. One with no dot is looked for in the same chapter, or is none when several have
    /// that number and the chapters can't be told.
    pub fn named(&self, reference: &Reference, from: (usize, [f32; 2])) -> Option<&TocEntry> {
        let Reference::Labelled { kind: kind @ (Kind::Chapter | Kind::Appendix | Kind::Section), number } = reference else { return None };
        let (page, [_, y]) = from;
        let own = self.places.iter().find(|place| place.page == page && place.span[0] <= y && y <= place.span[1]);
        if let Some(entry) = own.and_then(|place| self.toc.get(place.entry)) {
            return Some(entry);
        }
        if *kind != Kind::Section {
            return self.toc.iter().find(|entry| opening_label(&entry.title).as_ref() == Some(reference));
        }
        let numbered = |entry: &&TocEntry| section_number(&entry.title) == Some(number);
        if !number.contains('.') && says_chapter(self.toc.iter().map(|entry| entry.title.as_str())) {
            let start = self.toc.iter().rposition(|e| is_chapter(&e.title) && (e.page, e.y) <= (page, y))?;
            return self.toc[start + 1..].iter().take_while(|entry| !is_chapter(&entry.title)).find(numbered);
        }
        let mut found = self.toc.iter().filter(numbered);
        found.next().filter(|_| found.next().is_none())
    }

    /// Puts the place the printed contents give for `reference` before the `places` found for it in the text.
    pub fn put_first(&self, reference: &Reference, from: (usize, [f32; 2]), places: &mut Vec<(usize, [f32; 2])>) {
        let Some(entry) = self.named(reference, from) else { return };
        let same = places.iter().position(|place| place.0 == entry.page).map(|i| places.remove(i));
        // The heading of a section is the line its title is on, and a list on the page can have the same number. That of a
        // chapter starts with "Chapter 1", over the title.
        let titled = entry.point && matches!(reference, Reference::Labelled { kind: Kind::Section, .. });
        let own = (entry.page, [entry.x.unwrap_or(0.0), entry.y]);
        places.insert(0, same.filter(|_| !titled).unwrap_or(own));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, y: f32) -> Line {
        Line { text: text.to_owned(), y, x: 60.0, glyphs: Vec::new(), spacing: None }
    }

    fn piece(text: &str, x: [f32; 2], y: f32) -> Piece {
        Piece { text: text.to_owned(), rect: [x[0], y, x[1], y + 10.0], size: 10.0, raised: false, unnumbered: None, label: None }
    }

    /// Titles and the page numbers set apart from them, 12 points a line.
    fn contents() -> Vec<Piece> {
        let rows = [
            (60.0, "Contents", ""),
            (60.0, "Preface", "vii"),
            (60.0, "CHAPTER I", ""),
            (60.0, "Made Up Things", "1"),
            (60.0, "§l. First Ones", "2"),
            (60.0, "§2. Second Ones", "3"),
            (80.0, "Exercises", "3"),
            (60.0, "CHAPTER II", ""),
            (60.0, "More of Them", "4"),
            (60.0, "§1. A title that is long and", ""),
            (60.0, "wraps", "4"),
            (60.0, "§2. Last Ones", "5"),
            (60.0, "Index", "6"),
        ];
        let row = |(i, (left, title, number)): (usize, &(f32, &str, &str))| {
            let y = 100.0 + 12.0 * i as f32;
            let number = (!number.is_empty()).then(|| piece(number, [370.0, 384.0], y + 1.0));
            std::iter::once(piece(title, [*left, 200.0], y)).chain(number)
        };
        rows.iter().enumerate().flat_map(row).collect()
    }

    /// The contents on the first page of a book whose page 1 is its third.
    fn book() -> Vec<Vec<Line>> {
        let text = |lines: &[&str]| lines.iter().enumerate().map(|(i, text)| line(text, 50.0 + 20.0 * i as f32)).collect::<Vec<_>>();
        vec![
            contents().iter().map(|p| line(&p.text, p.rect[1])).collect(),
            text(&["I. Made Up Things, in short"]),
            text(&["CHAPTER I", "Made Up Things"]),
            text(&["2", "§1. First Ones"]),
            text(&["1. Made Up Things", "3", "§2. Sec0nd 0nes"]),
            text(&["CHAPTER II", "More of Them"]),
            text(&["§2. Last Ones"]),
            text(&["Index"]),
        ]
    }

    fn read_book(pages: &[Vec<Line>]) -> Printed {
        read(pages, |page| if page == 0 { contents() } else { Vec::new() })
    }

    #[test]
    fn printed_page_numbers_become_places_in_the_document() {
        let printed = read_book(&book());
        let shape: Vec<(&str, usize, usize, bool)> = printed.toc.iter().map(|e| (e.title.as_str(), e.depth, e.page, e.point)).collect();
        let expected = [
            ("CHAPTER I Made Up Things", 0, 2, true),
            ("§1. First Ones", 1, 3, true),
            ("§2. Second Ones", 1, 4, true),
            ("Exercises", 1, 4, false),
            ("CHAPTER II More of Them", 0, 5, true),
            ("§1. A title that is long and wraps", 1, 5, false),
            ("§2. Last Ones", 1, 6, true),
            ("Index", 0, 7, true),
        ];
        assert_eq!(shape, expected);
    }

    #[test]
    fn a_page_the_numbers_do_not_count_moves_the_entries_after_it() {
        let mut pages = book();
        pages.insert(5, Vec::new());
        // A header over the page after the chapter's own is not its heading.
        pages[7].insert(0, line("More of Them", 30.0));
        let led: Vec<usize> = read_book(&pages).toc.iter().map(|e| e.page).collect();
        assert_eq!(led, [2, 3, 4, 4, 6, 6, 7, 8]);
    }

    #[test]
    fn contents_that_do_not_fit_the_pages_are_not_taken() {
        let mut pages = book();
        pages.iter_mut().skip(1).flatten().for_each(|line| line.text = "Something else".to_owned());
        assert_eq!(read_book(&pages), Printed::default());
        // Nor is a page with no heading that says what it is.
        let mut pages = book();
        pages[0].remove(0);
        assert_eq!(read_book(&pages), Printed::default());
    }

    #[test]
    fn a_reference_names_the_entry_it_is_in_or_the_one_with_its_number() {
        let printed = read_book(&book());
        let named = |kind, number: &str, from| {
            let reference = Reference::Labelled { kind, number: number.to_owned() };
            printed.named(&reference, from).map(|entry| entry.page)
        };
        // Both chapters have a section 2: in the contents it is the one on that line, and in the text the chapter's own.
        let last = contents().iter().find(|p| p.text.contains("Last")).unwrap().rect[1] + 5.0;
        assert_eq!(named(Kind::Section, "2", (0, [70.0, last])), Some(6));
        assert_eq!(named(Kind::Section, "2", (3, [70.0, 300.0])), Some(4));
        assert_eq!(named(Kind::Section, "2", (5, [70.0, 300.0])), Some(6));
        assert_eq!(named(Kind::Section, "1", (4, [70.0, 300.0])), Some(3));
        assert_eq!(named(Kind::Chapter, "II", (3, [70.0, 300.0])), Some(5));
        assert_eq!(named(Kind::Section, "3", (3, [70.0, 300.0])), None);
        assert_eq!(named(Kind::Figure, "2", (3, [70.0, 300.0])), None);
    }

    #[test]
    fn a_section_goes_to_its_heading_and_not_to_a_list_item_with_its_number() {
        let printed = read_book(&book());
        let section = Reference::Labelled { kind: Kind::Section, number: "2".to_owned() };
        let mut places = vec![(1, [60.0, 90.0]), (4, [60.0, 400.0])];
        printed.put_first(&section, (3, [70.0, 300.0]), &mut places);
        let heading = printed.toc[2].y;
        assert_eq!(places, [(4, [60.0, heading]), (1, [60.0, 90.0])]);
    }

    /// Entries for a page of contents, with the page number at the end of each.
    fn listed(rows: &[&str]) -> Vec<Row> {
        let pieces: Vec<Piece> = rows.iter().enumerate().map(|(i, text)| piece(text, [60.0, 384.0], 100.0 + 12.0 * i as f32)).collect();
        entries_on(0, &pieces)
    }

    #[test]
    fn rows_of_other_kinds_are_told_from_the_entries() {
        let rows =
            listed(&["Chapter 1 Circles", "1.1 Around Them......1", "Chapter 2 Squares", "2.1 Corners 3", "2.2 Sides 4", "Figures", "A ring 2"]);
        let got: Vec<(&str, Option<usize>)> = rows.iter().map(|row| (row.title.as_str(), row.number)).collect();
        // A chapter with no number starts with its first section, and the list of figures is left out.
        let expected = [
            ("Chapter 1 Circles", Some(1)),
            ("1.1 Around Them", Some(1)),
            ("Chapter 2 Squares", Some(3)),
            ("2.1 Corners", Some(3)),
            ("2.2 Sides", Some(4)),
        ];
        assert_eq!(got, expected);
    }

    #[test]
    fn a_number_that_chapters_without_the_word_share_names_no_section() {
        let entry =
            |(page, title): (usize, &&str)| TocEntry { title: (*title).to_owned(), depth: 0, page, x: None, y: 0.0, rect: None, point: false };
        let named = |titles: &[&str]| {
            let printed = Printed { toc: titles.iter().enumerate().map(entry).collect(), places: Vec::new() };
            let section = Reference::Labelled { kind: Kind::Section, number: "2".to_owned() };
            printed.named(&section, (4, [0.0, 50.0])).map(|entry| entry.page)
        };
        assert_eq!(named(&["I. Groups", "1. First", "2. Second", "II. Rings", "1. Third", "2. Fourth"]), None);
        // An appendix after sections that go through the whole document doesn't make them a chapter's.
        assert_eq!(named(&["1 Introduction", "2 Methods", "3 Results", "Appendix A Proofs"]), Some(1));
    }
}
