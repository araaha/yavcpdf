//! The document's properties, shown by `:info`.
use std::path::Path;
use std::sync::Arc;

use pdfcraft_cos::{Document, Object};

use crate::app::{App, Mode};
use crate::form;

/// Everything `:info` shows, as plain data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub path: String,
    pub size: u64,
    pub pages: usize,
    /// The current page, 1-based, and its size in points.
    pub page: usize,
    pub page_size: [f32; 2],
    pub version: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    /// The raw PDF dates.
    pub created: Option<String>,
    pub modified: Option<String>,
    pub encrypted: bool,
    pub form: bool,
    pub outline: bool,
    pub signatures: usize,
    pub tagged: bool,
}

#[derive(Clone, Debug)]
pub struct InfoState {
    pub rows: Vec<(String, String)>,
    pub first: usize,
    /// The part of a row the wheel has moved the panel by and not yet scrolled.
    pub wheel_rest: f32,
    /// The rows broken into display lines (a name only on the first of a row), and the width they were broken for.
    /// Empty until the panel is first drawn.
    pub lines: Vec<(String, String)>,
    pub wrap_width: f32,
}

impl InfoState {
    /// What the panel shows, a line each: the wrapped lines once drawn, the plain rows before.
    pub fn display(&self) -> &[(String, String)] {
        if self.lines.is_empty() { &self.rows } else { &self.lines }
    }
}

/// Breaks `text` into lines no wider than `width` by `measure`. It breaks at whitespace where it can and inside a word
/// where it cannot, and always takes at least one character a line. A newline starts a new line.
pub fn wrap(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let mut line = String::new();
        let mut broke = false;
        for c in paragraph.chars() {
            if broke && line.is_empty() && c.is_whitespace() {
                continue;
            }
            line.push(c);
            while let Some(done) = break_once(&mut line, width, &measure) {
                out.push(done);
                broke = true;
            }
        }
        if !(broke && line.is_empty()) {
            out.push(line);
        }
    }
    out
}

/// When `line` is too wide, cuts off its first part (at the last whitespace, else before the last character) and returns it.
fn break_once(line: &mut String, width: f32, measure: &impl Fn(&str) -> f32) -> Option<String> {
    if line.chars().count() < 2 || measure(line) <= width {
        return None;
    }
    let space = line.char_indices().rev().find(|(i, c)| c.is_whitespace() && !line[..*i].trim().is_empty());
    let at = match space {
        Some((i, c)) => i + c.len_utf8(),
        None => line.char_indices().last().map_or(0, |(i, _)| i),
    };
    let rest = line.split_off(at);
    let head = std::mem::replace(line, rest);
    Some(head.trim_end().to_owned())
}

/// The display lines of `rows` for values `width` wide: the first of a row has its name, the others an empty one.
pub fn display_lines(rows: &[(String, String)], width: f32, measure: impl Fn(&str) -> f32) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (name, value) in rows {
        for (i, piece) in wrap(value, width, &measure).into_iter().enumerate() {
            out.push((if i == 0 { name.clone() } else { String::new() }, piece));
        }
    }
    out
}

/// `bytes` as a size people read: `1.5 MiB (1572864 bytes)`.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64;
    let mut unit = "";
    for next in UNITS {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    format!("{value:.1} {unit} ({bytes} bytes)")
}

/// A PDF date such as `D:20240131120000+01'00'` as `2024-01-31 12:00:00 +01:00`. What is left out
/// of the date is left out of the result; text that is no date comes back as it is.
pub fn pdf_date(raw: &str) -> String {
    parse_date(raw.trim()).unwrap_or_else(|| raw.trim().to_owned())
}

fn parse_date(text: &str) -> Option<String> {
    let rest = text.strip_prefix("D:").unwrap_or(text);
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (number, zone) = rest.split_at(digits);
    if ![4, 6, 8, 10, 12, 14].contains(&number.len()) {
        return None;
    }
    let part = |from: usize, len: usize, default: &str| number.get(from..from + len).unwrap_or(default).to_owned();
    let (year, month, day) = (part(0, 4, ""), part(4, 2, "01"), part(6, 2, "01"));
    let in_range = |s: &str, max: u32| s.parse::<u32>().is_ok_and(|n| n <= max);
    let (hour, minute, second) = (part(8, 2, "00"), part(10, 2, "00"), part(12, 2, "00"));
    let valid = in_range(&month, 12) && month != "00" && in_range(&day, 31) && day != "00";
    if !valid || !in_range(&hour, 23) || !in_range(&minute, 59) || !in_range(&second, 60) {
        return None;
    }
    let mut out = format!("{year}-{month}-{day}");
    if number.len() > 8 {
        out.push_str(&format!(" {hour}:{minute}:{second}"));
    }
    if let Some(zone) = date_zone(zone) {
        out.push(' ');
        out.push_str(&zone);
    }
    Some(out)
}

/// The time zone of a PDF date: `Z`, or `+01'00'`, `-0500`, `+01`.
fn date_zone(zone: &str) -> Option<String> {
    let mut chars = zone.chars();
    let sign = chars.next()?;
    if sign == 'Z' {
        return Some("UTC".to_owned());
    }
    if sign != '+' && sign != '-' {
        return None;
    }
    let digits: String = chars.filter(char::is_ascii_digit).collect();
    let (hours, minutes) = match digits.len() {
        2 => (digits.as_str(), "00"),
        4 => (&digits[..2], &digits[2..]),
        _ => return None,
    };
    Some(format!("{sign}{hours}:{minutes}"))
}

/// The paper a page of `size` points is, in either orientation, when it is within a few points of one.
pub fn paper_name(size: [f32; 2]) -> Option<&'static str> {
    const PAPERS: [(&str, f32, f32); 8] = [
        ("A3", 841.89, 1190.55),
        ("A4", 595.28, 841.89),
        ("A5", 419.53, 595.28),
        ("A6", 297.64, 419.53),
        ("B5", 498.90, 708.66),
        ("Letter", 612.0, 792.0),
        ("Legal", 612.0, 1008.0),
        ("Tabloid", 792.0, 1224.0),
    ];
    let (short, long) = (size[0].min(size[1]), size[0].max(size[1]));
    PAPERS.iter().find(|(_, w, h)| (short - w).abs() <= 3.0 && (long - h).abs() <= 3.0).map(|(name, ..)| *name)
}

/// A page size as `595 x 842 pt (210 x 297 mm, A4)`.
pub fn page_size_text(size: [f32; 2]) -> String {
    let mm = |points: f32| (points * 25.4 / 72.0).round();
    let mut text = format!("{} \u{d7} {} pt ({} \u{d7} {} mm", size[0].round(), size[1].round(), mm(size[0]), mm(size[1]));
    if let Some(name) = paper_name(size) {
        text.push_str(", ");
        text.push_str(name);
    }
    text.push(')');
    text
}

fn yes_no(on: bool) -> String {
    if on { "yes" } else { "no" }.to_owned()
}

/// The rows of the panel: a name and a value each. A property with no value is left out.
pub fn rows(facts: &Facts) -> Vec<(String, String)> {
    let text =
        |name: &str, value: &Option<String>| value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(|v| (name.to_owned(), v.to_owned()));
    let date = |name: &str, value: &Option<String>| {
        let value = value.as_deref().map(pdf_date).filter(|v| !v.is_empty());
        value.map(|v| (name.to_owned(), v))
    };
    let known = |name: &str, value: String| (!value.is_empty()).then(|| (name.to_owned(), value));
    let size = if facts.page_size[0] > 0.0 && facts.page_size[1] > 0.0 { page_size_text(facts.page_size) } else { String::new() };
    [
        known("file", facts.path.clone()),
        (facts.size > 0).then(|| ("file size".to_owned(), human_size(facts.size))),
        Some(("pages".to_owned(), facts.pages.to_string())),
        known(&format!("page {} size", facts.page), size),
        known("PDF version", facts.version.clone()),
        text("title", &facts.title),
        text("author", &facts.author),
        text("subject", &facts.subject),
        text("keywords", &facts.keywords),
        text("creator", &facts.creator),
        text("producer", &facts.producer),
        date("created", &facts.created),
        date("modified", &facts.modified),
        Some(("encrypted".to_owned(), yes_no(facts.encrypted))),
        Some(("has a form".to_owned(), yes_no(facts.form))),
        Some(("has an outline".to_owned(), yes_no(facts.outline))),
        (facts.signatures > 0).then(|| ("digital signatures".to_owned(), facts.signatures.to_string())),
        Some(("tagged".to_owned(), yes_no(facts.tagged))),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The creation and modification dates, and the count of signatures.
pub type FileFacts = ((Option<String>, Option<String>), usize);

/// The `/CreationDate` and `/ModDate` of the Info dictionary, as the PDF has them. Read only.
fn info_dates(bytes: Arc<Vec<u8>>, password: Option<&str>) -> (Option<String>, Option<String>) {
    let read = || {
        let doc = Document::open_with_password(bytes, password).ok()?;
        let info = doc.dict(doc.trailer().get(b"Info")?)?;
        let date = |key: &[u8]| match &*doc.resolve(info.get(key)?) {
            Object::String(s) => Some(s.to_text()),
            _ => None,
        };
        Some((date(b"CreationDate"), date(b"ModDate")))
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).ok().flatten().unwrap_or_default()
}

impl App {
    pub fn open_info(&mut self) {
        let doc = &self.doc;
        let page = self.view.current_page(&doc.layout);
        let info = &doc.info;
        // Both read the whole file again, so they are kept for as long as this document is the one open.
        let cached = self.info_extra.as_ref().filter(|(bytes, _)| Arc::ptr_eq(bytes, &doc.bytes));
        let ((created, modified), signatures) = match cached {
            Some((_, extra)) => extra.clone(),
            None => {
                let extra = (info_dates(doc.bytes.clone(), doc.password()), form::signature_count(doc.bytes.clone(), doc.password()));
                self.info_extra = Some((doc.bytes.clone(), extra.clone()));
                extra
            }
        };
        let facts = Facts {
            path: Path::new(&doc.path).display().to_string(),
            size: doc.bytes.len() as u64,
            pages: info.pages.len(),
            page: page + 1,
            page_size: info.pages.get(page).map_or([0.0, 0.0], |p| [p.width, p.height]),
            version: info.pdf_version.clone(),
            title: info.title.clone(),
            author: info.author.clone(),
            subject: info.subject.clone(),
            keywords: info.keywords.clone(),
            creator: info.creator.clone(),
            producer: info.producer.clone(),
            created,
            modified,
            encrypted: info.encrypted,
            form: !info.fields.is_empty(),
            outline: !info.outline.is_empty(),
            signatures,
            tagged: info.tagged,
        };
        self.mode = Mode::Info(InfoState { rows: rows(&facts), first: 0, wheel_rest: 0.0, lines: Vec::new(), wrap_width: 0.0 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_read_with_what_the_pdf_gives() {
        assert_eq!(pdf_date("D:20240131120000+01'00'"), "2024-01-31 12:00:00 +01:00");
        assert_eq!(pdf_date("D:20240131120000Z"), "2024-01-31 12:00:00 UTC");
        assert_eq!(pdf_date("D:20240131120000-0500"), "2024-01-31 12:00:00 -05:00");
        assert_eq!(pdf_date("D:20240131"), "2024-01-31");
        assert_eq!(pdf_date("D:202401"), "2024-01-01");
        assert_eq!(pdf_date("D:2024"), "2024-01-01");
        assert_eq!(pdf_date("20240131120000"), "2024-01-31 12:00:00");
        assert_eq!(pdf_date("D:20240131120000+01"), "2024-01-31 12:00:00 +01:00");
    }

    #[test]
    fn text_that_is_no_date_is_kept() {
        assert_eq!(pdf_date("yesterday"), "yesterday");
        assert_eq!(pdf_date("D:20241345"), "D:20241345");
        assert_eq!(pdf_date("D:2024013"), "D:2024013");
        assert_eq!(pdf_date("  "), "");
    }

    #[test]
    fn sizes_are_human() {
        assert_eq!(human_size(0), "0 bytes");
        assert_eq!(human_size(1023), "1023 bytes");
        assert_eq!(human_size(1024), "1.0 KiB (1024 bytes)");
        assert_eq!(human_size(1_572_864), "1.5 MiB (1572864 bytes)");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3.0 GiB (3221225472 bytes)");
    }

    #[test]
    fn papers_match_in_either_orientation() {
        assert_eq!(paper_name([595.0, 842.0]), Some("A4"));
        assert_eq!(paper_name([841.89, 595.28]), Some("A4"));
        assert_eq!(paper_name([612.0, 792.0]), Some("Letter"));
        assert_eq!(paper_name([612.0, 1008.0]), Some("Legal"));
        assert_eq!(paper_name([500.0, 700.0]), None);
        assert_eq!(page_size_text([595.28, 841.89]), "595 \u{d7} 842 pt (210 \u{d7} 297 mm, A4)");
        assert_eq!(page_size_text([100.0, 200.0]), "100 \u{d7} 200 pt (35 \u{d7} 71 mm)");
    }

    #[test]
    fn rows_leave_out_what_is_empty() {
        let facts = Facts {
            path: "/a/b.pdf".into(),
            size: 2048,
            pages: 3,
            page: 2,
            page_size: [612.0, 792.0],
            version: "1.7".into(),
            title: Some("  Title ".into()),
            author: Some(String::new()),
            created: Some("D:20240131120000Z".into()),
            ..Facts::default()
        };
        let rows = rows(&facts);
        let names: Vec<&str> = rows.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            ["file", "file size", "pages", "page 2 size", "PDF version", "title", "created", "encrypted", "has a form", "has an outline", "tagged"]
        );
        assert_eq!(rows[5].1, "Title");
        assert_eq!(rows[6].1, "2024-01-31 12:00:00 UTC");
        assert!(rows.iter().all(|(n, _)| n != "digital signatures"));
        let signed = Facts { signatures: 2, ..facts };
        assert!(super::rows(&signed).contains(&("digital signatures".to_owned(), "2".to_owned())));
    }

    #[test]
    fn rows_without_a_page_size_or_file_size_skip_them() {
        let names: Vec<String> = rows(&Facts::default()).into_iter().map(|(n, _)| n).collect();
        assert!(!names.iter().any(|n| n.starts_with("page ") || n == "file size" || n == "file"));
    }

    fn chars(s: &str) -> f32 {
        s.chars().count() as f32
    }

    #[test]
    fn wrapped_lines_fit_and_keep_the_text() {
        let text = "alpha beta gamma delta epsilon zeta eta theta";
        let lines = wrap(text, 12.0, chars);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| chars(l) <= 12.0));
        let strip = |s: &str| s.split_whitespace().collect::<String>();
        assert_eq!(strip(&lines.concat()), strip(text));
    }

    #[test]
    fn a_long_word_is_split_and_short_text_is_not() {
        let path = "/home/user/documents/a-very-long-file-name.pdf";
        let lines = wrap(path, 10.0, chars);
        assert!(lines.len() > 1 && lines.iter().all(|l| chars(l) <= 10.0));
        assert_eq!(lines.concat(), path);
        assert_eq!(wrap("short", 10.0, chars), ["short"]);
        assert_eq!(wrap("", 10.0, chars), [""]);
        assert_eq!(wrap("a\nb", 10.0, chars), ["a", "b"]);
    }

    #[test]
    fn breaks_leave_no_leading_whitespace_or_empty_lines() {
        for text in ["abc  def", "abc def ", "abc \t def   ghi  "] {
            for width in [1.0, 3.0, 4.0, 5.0] {
                let lines = wrap(text, width, chars);
                assert!(lines.iter().all(|l| !l.is_empty() && !l.starts_with(char::is_whitespace)), "{text:?} at {width}: {lines:?}");
            }
        }
        assert_eq!(wrap("a\n\nb", 10.0, chars), ["a", "", "b"]);
    }

    #[test]
    fn lone_cr_is_a_line_break() {
        for text in ["a\rb", "a\r\nb", "a\nb"] {
            assert_eq!(wrap(text, 10.0, chars), ["a", "b"]);
        }
        assert!(wrap("a\rb\r\nc long long line\r", 4.0, chars).iter().all(|l| !l.contains('\r')));
    }

    #[test]
    fn zero_width_still_ends() {
        let lines = wrap("abc def", 0.0, chars);
        assert!(lines.len() >= 2);
        assert_eq!(lines.concat().replace(' ', ""), "abcdef");
    }

    #[test]
    fn only_the_first_line_of_a_row_has_a_name() {
        let rows = vec![("file".to_owned(), "x".repeat(25)), ("pages".to_owned(), "3".to_owned())];
        let lines = display_lines(&rows, 10.0, chars);
        assert!(lines.len() > 2);
        assert_eq!(lines[0].0, "file");
        assert!(lines[1].0.is_empty());
        assert_eq!(lines.last().unwrap().0, "pages");
    }

    #[test]
    fn multi_byte_text_breaks_on_characters_and_keeps_every_character() {
        for text in [
            "h\u{e9}llo w\u{f6}rld \u{e0}\u{e7}\u{e7}\u{e9}nts",
            "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{30c6}\u{30ad}\u{30b9}\u{30c8} \u{3067}\u{3059}",
            "a \u{1f600}\u{1f600}\u{1f600} b\u{1f680}\u{1f680}",
        ] {
            for width in [0.0, 1.0, 2.0, 3.0, 5.0] {
                let lines = wrap(text, width, chars);
                assert!(lines.iter().all(|l| chars(l) <= width.max(1.0)), "{text:?} at {width}: {lines:?}");
                let strip = |s: &str| s.split_whitespace().collect::<String>();
                assert_eq!(strip(&lines.concat()), strip(text));
            }
        }
    }

    #[test]
    fn leading_and_repeated_whitespace_and_crlf_lose_no_text() {
        for text in ["   lead  ing   and    gaps  ", "one\r\ntwo\r\nthree four"] {
            for width in [1.0, 4.0, 8.0] {
                let lines = wrap(text, width, chars);
                let strip = |s: &str| s.split_whitespace().collect::<String>();
                assert_eq!(strip(&lines.concat()), strip(text), "{text:?} at {width}");
                assert!(lines.iter().all(|l| chars(l.trim_end()) <= width.max(1.0)), "{text:?} at {width}: {lines:?}");
            }
        }
    }
}
