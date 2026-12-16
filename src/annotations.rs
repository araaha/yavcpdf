//! The list of your annotations, a picker like the bookmarks, and their highlights and notes as Markdown.
use std::path::Path;

use crate::app::App;
use crate::panel::Picker;
use crate::reflow::{Row, reflow};
use crate::store::Annotation;

/// How far from a highlight a note may sit, in points, and still go under it in the Markdown.
const NEAR: f32 = 12.0;

/// One annotation as a row of the picker, with what the Markdown needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    pub page: usize,
    pub kind: &'static str,
    pub color: Option<[u8; 3]>,
    /// The text it carries: the highlighted text with its lines joined, a note's text, typed text. Empty for the others.
    pub text: String,
    /// What was written about the text of a highlight, underline or strike-through. Empty for the others.
    pub comment: String,
    /// Where it is on the page, in points.
    pub bounds: [f32; 4],
    /// The boxes it covers: one per line for a highlight, else its bounds.
    rects: Vec<[f32; 4]>,
}

impl Item {
    /// The row as shown: the kind, the text and the comment on one line.
    pub fn line(&self) -> String {
        let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let (text, comment) = (words(&self.text), words(&self.comment));
        let shown = if comment.is_empty() {
            text
        } else if text.is_empty() {
            comment
        } else {
            format!("{text}  {comment}")
        };
        if shown.is_empty() { self.kind.to_owned() } else { format!("{}  {shown}", self.kind) }
    }
}

/// A highlight's text with its lines joined and its hyphenation undone, as copying does. The lines of the text are those of the
/// rectangles when they agree (blank lines, between the lanes a highlight crosses, are not lines); else they are taken to be evenly stacked. Rows picked across a table, with a tab between their cells,
/// keep their rows: joining them would run the cells together.
pub fn highlight_text(rects: &[[f32; 4]], text: &str) -> String {
    if text.lines().filter(|l| l.contains('\t')).count() > 1 {
        return text.trim().to_owned();
    }
    let lines: Vec<&str> = text.split('\n').filter(|l| !l.trim().is_empty()).collect();
    let rows: Vec<Row> = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let [left, top, right, bottom] =
                if lines.len() == rects.len() { rects[i] } else { [0.0, i as f32 * 10.0, 100.0, i as f32 * 10.0 + 10.0] };
            Row { text: (*line).to_owned(), left, right, top, bottom, new_page: i == 0, rotated: false }
        })
        .collect();
    reflow(&rows).trim().to_owned()
}

fn item(annotation: &Annotation) -> Item {
    let (kind, color, text) = match annotation {
        Annotation::Highlight { rects, color, text, style, .. } => (style.label(), Some(*color), highlight_text(rects, text)),
        Annotation::Stroke { color, .. } => ("ink", Some(*color), String::new()),
        Annotation::Note { color, text, .. } => ("note", Some(*color), text.trim().to_owned()),
        Annotation::Text { text, .. } => ("text", None, text.trim().to_owned()),
        Annotation::Mark { .. } => ("mark", None, String::new()),
        Annotation::Signature { .. } => ("signature", None, String::new()),
    };
    let bounds = annotation.bounds();
    let rects = match annotation {
        Annotation::Highlight { rects, .. } => rects.clone(),
        _ => vec![bounds],
    };
    let comment = match annotation {
        Annotation::Highlight { comment, .. } => comment.trim().to_owned(),
        _ => String::new(),
    };
    Item { id: annotation.id(), page: annotation.page(), kind, color, text, comment, bounds, rects }
}

/// The annotations as rows, in the order of the document: by page, then top to bottom, then left to right.
pub fn items(annotations: &[Annotation]) -> Vec<Item> {
    let mut items: Vec<Item> = annotations.iter().map(item).collect();
    items.sort_by(|a, b| a.page.cmp(&b.page).then(a.bounds[1].total_cmp(&b.bounds[1])).then(a.bounds[0].total_cmp(&b.bounds[0])));
    items
}

/// The rows (as indices) whose text or comment contains `filter`, ignoring case.
pub fn rows(items: &[Item], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.text.to_lowercase().contains(&filter) || i.comment.to_lowercase().contains(&filter))
        .map(|(i, _)| i)
        .collect()
}

/// Whether the kind of an item is a mark on text: a highlight, underline or strike-through.
fn marks_text(kind: &str) -> bool {
    matches!(kind, "highlight" | "underline" | "strike-through")
}

fn near(note: &Item, highlight: &Item) -> bool {
    let n = note.bounds;
    highlight.rects.iter().any(|r| n[0] <= r[2] + NEAR && n[2] >= r[0] - NEAR && n[1] <= r[3] + NEAR && n[3] >= r[1] - NEAR)
}

/// A quote block: every line of `text` after a `>`.
fn quote(text: &str) -> String {
    text.lines().map(|l| if l.is_empty() { ">".to_owned() } else { format!("> {l}") }).collect::<Vec<_>>().join("\n")
}

/// The highlights and notes as Markdown under `title`, with a heading for each page by its label (`labels[page]`). A note on or next
/// to a highlight comes under it. `None` when there is nothing to write.
pub fn markdown(title: &str, items: &[Item], labels: &[String]) -> Option<String> {
    let used = |i: &&Item| matches!(i.kind, "highlight" | "underline" | "strike-through" | "note") && !(i.text.is_empty() && i.comment.is_empty());
    let items: Vec<&Item> = items.iter().filter(used).collect();
    if items.is_empty() {
        return None;
    }
    // Each note goes under the first highlight it is near, if any.
    let owner = |n: usize| items.iter().position(|h| marks_text(h.kind) && h.page == items[n].page && near(items[n], h));
    let owners: Vec<Option<usize>> = (0..items.len()).map(|n| if items[n].kind == "note" { owner(n) } else { None }).collect();
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut blocks = vec![format!("# {title}")];
    let mut page = None;
    for (n, item) in items.iter().enumerate() {
        if owners[n].is_some() {
            continue;
        }
        if page != Some(item.page) {
            page = Some(item.page);
            blocks.push(format!("## Page {}", labels.get(item.page).cloned().unwrap_or_else(|| (item.page + 1).to_string())));
        }
        if marks_text(item.kind) {
            if !item.text.is_empty() {
                blocks.push(if item.kind == "highlight" { quote(&item.text) } else { quote(&format!("({}) {}", item.kind, item.text)) });
            }
            if !item.comment.is_empty() {
                blocks.push(item.comment.clone());
            }
            blocks.extend((0..items.len()).filter(|m| owners[*m] == Some(n)).map(|m| items[m].text.clone()));
        } else {
            blocks.push(item.text.clone());
        }
    }
    Some(blocks.join("\n\n") + "\n")
}

impl App {
    /// Opens the picker, with the highlight on the last annotation at or before the view.
    pub fn open_annotations(&mut self) {
        self.open_picker(Picker::Annotations);
    }

    /// Writes the highlights and notes to a Markdown file, by default beside the document.
    pub fn command_export_notes(&mut self, argument: &str, force: bool) {
        if self.blank {
            return self.say("no document open");
        }
        let path = match crate::export::target(&self.doc.source, argument, "export-notes", crate::export::notes_path) {
            Ok(path) => path,
            Err(refusal) => return self.say(refusal),
        };
        if let Some(refusal) = crate::export::refusal(self.doc.path(), &path, force, "export-notes") {
            self.say(refusal);
            return;
        }
        // A highlight keeps its text, so no page's text has to be loaded yet; the page labels do have to be.
        self.finish_structure();
        let labels: Vec<String> = self.doc.info.pages.iter().map(|p| p.label.clone()).collect();
        let name = self.doc.path().and_then(Path::file_name).map_or_else(|| "document".to_owned(), |n| n.to_string_lossy().into_owned());
        let title = self.doc.info.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).map_or(name, str::to_owned);
        let Some(text) = markdown(&title, &items(&self.side.annotations), &labels) else {
            return self.say("no highlights or notes to export");
        };
        match crate::export::write_atomic(&path, text.as_bytes(), force, None) {
            Ok(()) => self.say(format!("wrote the notes to {}", path.display())),
            Err(e) => self.error(format!("export-notes failed: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn highlight(id: u64, page: usize, top: f32, text: &str) -> Annotation {
        let rects = text.split('\n').enumerate().map(|(i, _)| [72.0, top + i as f32 * 14.0, 300.0, top + 12.0 + i as f32 * 14.0]).collect();
        Annotation::Highlight { id, page, rects, color: [250, 189, 47], text: text.to_owned(), comment: String::new(), style: Default::default() }
    }

    fn note(id: u64, page: usize, at: [f32; 2], text: &str) -> Annotation {
        Annotation::Note { id, page, at, color: [1, 2, 3], text: text.to_owned() }
    }

    fn labels() -> Vec<String> {
        ["i", "ii", "1"].map(String::from).to_vec()
    }

    #[test]
    fn an_underline_and_a_strike_are_listed_and_exported_with_their_kind() {
        let mark = |id, top, style| match highlight(id, 0, top, "words") {
            Annotation::Highlight { id, page, rects, color, text, comment, .. } => {
                Annotation::Highlight { id, page, rects, color, text, comment, style }
            }
            other => other,
        };
        let list = [mark(1, 100.0, crate::store::HighlightStyle::Underline), mark(2, 200.0, crate::store::HighlightStyle::StrikeOut)];
        let kinds: Vec<_> = items(&list).iter().map(|i| i.kind).collect();
        assert_eq!(kinds, ["underline", "strike-through"]);
        let md = markdown("T", &items(&list), &labels()).unwrap();
        assert!(md.contains("underline") && md.contains("strike-through") && md.contains("words"), "{md}");
    }

    fn commented(id: u64, top: f32, text: &str, comment: &str) -> Annotation {
        match highlight(id, 0, top, text) {
            Annotation::Highlight { id, page, rects, color, text, style, .. } => {
                Annotation::Highlight { id, page, rects, color, text, comment: comment.to_owned(), style }
            }
            other => other,
        }
    }

    #[test]
    fn a_comment_is_listed_after_the_quote_found_by_the_filter_and_written_under_the_quote_before_a_note() {
        let list = [commented(1, 100.0, "marked words", "my remark"), note(2, 0, [310.0, 100.0], "a note"), commented(3, 300.0, "", "alone")];
        let rows_of = items(&list);
        let line = rows_of[0].line();
        assert!(line.find("marked words") < line.find("my remark") && line.contains("my remark"), "{line}");
        assert_eq!(rows(&rows_of, "REMARK"), [0]);
        let md = markdown("T", &rows_of, &labels()).unwrap();
        let (quote, remark, noted) = (md.find("> marked words"), md.find("\n\nmy remark\n"), md.find("a note"));
        assert!(quote < remark && remark < noted && quote.is_some(), "{md}");
        assert!(md.contains("alone"), "a comment on no text is still written: {md}");
    }

    #[test]
    fn rows_come_in_document_order_with_their_kind_and_text() {
        let list = vec![
            note(1, 1, [10.0, 10.0], "later"),
            Annotation::Stroke { id: 2, page: 0, points: vec![[1.0, 300.0]], color: [0; 3], width: 2.0 },
            highlight(3, 0, 100.0, "first"),
            Annotation::Text { id: 4, page: 0, at: [5.0, 50.0], size: 12.0, text: "Ada".to_owned(), lines: vec![] },
        ];
        let got: Vec<_> = items(&list).iter().map(|i| (i.id, i.kind, i.text.clone())).collect();
        assert_eq!(
            got,
            [(4, "text", "Ada".to_owned()), (3, "highlight", "first".to_owned()), (2, "ink", String::new()), (1, "note", "later".to_owned())]
        );
        assert_eq!(items(&list)[2].line(), "ink");
        assert_eq!(items(&list)[0].color, None);
    }

    #[test]
    fn a_highlight_has_its_lines_joined_and_its_hyphenation_undone() {
        let list = [highlight(1, 0, 100.0, "an exam\u{ad}\nple of text")];
        assert_eq!(items(&list)[0].text, "an example of text");
        let plain = [highlight(1, 0, 100.0, "one\ntwo")];
        assert_eq!(items(&plain)[0].line(), "highlight  one two");
        // Rectangles that do not agree with the lines still give running text.
        assert_eq!(highlight_text(&[[0.0, 0.0, 10.0, 10.0]], "one\ntwo"), "one two");
    }

    #[test]
    fn a_highlight_of_table_rows_keeps_its_rows() {
        let text = "A\t1.5\nB\t2.5";
        assert_eq!(highlight_text(&[[0.0, 0.0, 10.0, 10.0], [0.0, 12.0, 10.0, 22.0]], text), text);
        assert_eq!(items(&[highlight(1, 0, 100.0, text)])[0].text, text);
    }

    #[test]
    fn the_blank_line_between_lanes_does_not_keep_a_highlight_from_being_read_by_its_rectangles() {
        // The end of a column and the top of the next, far apart on the page: two lines, but three in the text.
        let text = "a line ending a column.\n\nand the next column";
        let rects = [[0.0, 0.0, 100.0, 10.0], [200.0, 0.0, 300.0, 10.0]];
        assert_eq!(highlight_text(&rects, text), highlight_text(&rects, "a line ending a column.\nand the next column"));
    }

    #[test]
    fn a_stray_tab_in_prose_does_not_keep_its_lines_apart() {
        let text = "a line of prose\twith a tab in it\nand the line after it";
        assert_eq!(
            highlight_text(&[[0.0, 0.0, 100.0, 10.0], [0.0, 12.0, 100.0, 22.0]], text),
            "a line of prose\twith a tab in it and the line after it"
        );
    }

    #[test]
    fn the_filter_matches_the_text_without_regard_to_case() {
        let list = [
            highlight(1, 0, 10.0, "Alpha"),
            note(2, 0, [0.0, 50.0], "beta"),
            Annotation::Mark { id: 3, page: 0, at: [0.0, 90.0], size: 9.0, mark: crate::store::MarkKind::Dot },
        ];
        let all = items(&list);
        assert_eq!(rows(&all, ""), [0, 1, 2]);
        assert_eq!(rows(&all, "ALP"), [0]);
        assert_eq!(rows(&all, "zz"), Vec::<usize>::new());
    }

    #[test]
    fn markdown_has_headings_quotes_and_notes_and_leaves_the_rest_out() {
        let list = vec![
            highlight(1, 0, 100.0, "quoted\nwords"),
            Annotation::Stroke { id: 2, page: 0, points: vec![[1.0, 1.0]], color: [0; 3], width: 2.0 },
            note(3, 0, [400.0, 500.0], "far note"),
            Annotation::Text { id: 4, page: 0, at: [5.0, 5.0], size: 12.0, text: "signed".to_owned(), lines: vec![] },
            highlight(5, 2, 20.0, "on the third"),
        ];
        let md = markdown("Title", &items(&list), &labels()).unwrap();
        assert_eq!(md, "# Title\n\n## Page i\n\n> quoted words\n\nfar note\n\n## Page 1\n\n> on the third\n");
    }

    #[test]
    fn a_note_on_or_next_to_a_highlight_goes_under_it() {
        // On it, and just right of its end: both under the highlight, though the first sorts before it.
        let list = vec![
            note(1, 0, [80.0, 90.0], "above"),
            highlight(2, 0, 100.0, "quote"),
            note(3, 0, [310.0, 100.0], "beside"),
            note(4, 0, [500.0, 100.0], "away"),
        ];
        let md = markdown("T", &items(&list), &labels()).unwrap();
        assert_eq!(md, "# T\n\n## Page i\n\n> quote\n\nabove\n\nbeside\n\naway\n");
        // A note on another page is not under a highlight there.
        let other = vec![highlight(1, 0, 100.0, "quote"), note(2, 1, [80.0, 100.0], "elsewhere")];
        assert!(markdown("T", &items(&other), &labels()).unwrap().contains("> quote\n\n## Page ii\n\nelsewhere"));
    }

    #[test]
    fn a_title_with_line_breaks_stays_one_heading() {
        let list = vec![highlight(1, 0, 100.0, "quote")];
        let md = markdown("  Two\nlines \r\n  and\tgaps ", &items(&list), &labels()).unwrap();
        assert!(md.starts_with("# Two lines and gaps\n\n"), "{md}");
    }

    #[test]
    fn nothing_to_write_without_highlights_or_notes() {
        assert_eq!(markdown("T", &[], &labels()), None);
        let list = [Annotation::Stroke { id: 1, page: 0, points: vec![[1.0, 1.0]], color: [0; 3], width: 2.0 }, note(2, 0, [0.0, 0.0], "  ")];
        assert_eq!(markdown("T", &items(&list), &labels()), None);
    }

    #[test]
    fn quotes_keep_paragraph_breaks_inside_the_block() {
        assert_eq!(quote("a\n\nb"), "> a\n>\n> b");
    }
}
