//! Writing annotations into a new copy of the PDF. The document open in the viewer is never
//! touched: this is how filled-in forms and signatures leave the viewer.
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pdfcraft_annot::{FillMark, Markup, Meta, NewAnnotation, NoteIcon, Shape, Style, add_annotation};
use pdfcraft_cos::{Document, Object, SaveOptions, write_incremental};
use pdfcraft_render::PageInfo;

use crate::doc::Source;
use crate::form::{FormValue, Hidden, Report, apply_hidden, fill};
use crate::store::{Annotation, HighlightStyle, MarkKind, mark_rect, note_corner};

const AUTHOR: &str = "yavcpdf";
const BLACK: [f64; 3] = [0.0; 3];

impl MarkKind {
    pub fn fill_mark(self) -> FillMark {
        match self {
            Self::Check => FillMark::Check,
            Self::Cross => FillMark::Cross,
            Self::Dot => FillMark::Dot,
            Self::Line => FillMark::Line,
        }
    }
}

fn user_point(page: &PageInfo, p: [f32; 2]) -> [f64; 2] {
    let [x, y] = page.view_to_user(p[0], p[1]);
    [f64::from(x), f64::from(y)]
}

fn user_rect(page: &PageInfo, r: [f32; 4]) -> [f64; 4] {
    let (a, b) = (user_point(page, [r[0], r[1]]), user_point(page, [r[2], r[3]]));
    [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
}

/// The corners of `r`, as displayed: top-left, top-right, bottom-left, bottom-right.
fn user_quad(page: &PageInfo, r: [f32; 4]) -> [f64; 8] {
    let corners = [[r[0], r[1]], [r[2], r[1]], [r[0], r[3]], [r[2], r[3]]].map(|p| user_point(page, p));
    let [a, b, c, d] = corners;
    [a[0], a[1], b[0], b[1], c[0], c[1], d[0], d[1]]
}

/// Strokes in user space. A dot needs two points to be a stroke at all.
fn user_strokes(page: &PageInfo, strokes: &[&[[f32; 2]]]) -> Vec<Vec<[f64; 2]>> {
    let stroke = |s: &&[[f32; 2]]| {
        let mut points: Vec<[f64; 2]> = s.iter().map(|p| user_point(page, *p)).collect();
        if let [only] = points[..] {
            points.push(only);
        }
        points
    };
    strokes.iter().filter(|s| !s.is_empty()).map(stroke).collect()
}

fn rgb(color: [u8; 3]) -> [f64; 3] {
    color.map(|c| f64::from(c) / 255.0)
}

/// The box that holds typed text: wider than its widest line by a little, so PdfCraft's own wrapping at the box's edge
/// finds nothing to break, and tall enough for all the lines.
fn text_box(at: [f32; 2], size: f32, lines: &[&str]) -> [f32; 4] {
    let (pad, width) = (2.0, crate::store::widest(lines, size) + 8.0);
    [at[0] - pad, at[1] - pad, at[0] - pad + width, at[1] + crate::store::text_height(lines.len(), size) + 2.0 * pad]
}

/// The box of a note put at `at`, as it is shown with an icon `side` points on a side, in user space.
fn note_box(page: &PageInfo, at: [f32; 2], side: f32) -> [f64; 4] {
    let [x, y] = note_corner(at, side, [page.width, page.height]);
    user_rect(page, [x, y, x + side, y + side])
}

/// Gives the annotation `index` of `page` the box `rect`. PdfCraft writes every note in a box of one size, and a viewer scales the
/// icon to the box.
fn set_box(doc: &mut Document, page: usize, index: usize, rect: [f64; 4]) -> Option<()> {
    let page = *pdfcraft_annot::page_refs(doc).ok()?.get(page)?;
    let annots = doc.resolve(doc.get(page).as_dict()?.get(b"Annots")?);
    let note = annots.as_array()?.get(index)?.as_ref()?;
    doc.update_dict(note, |d| d.set(b"Rect", Object::Array(rect.map(Object::Real).to_vec()))).ok()
}

/// What an annotation is in the PDF: its shape, colour, line width and text. A note's icon is `note_side` points on a side.
fn pdf_form(annotation: &Annotation, page: &PageInfo, note_side: f32) -> (Shape, Option<[f64; 3]>, Option<f64>, String) {
    match annotation {
        Annotation::Highlight { rects, color, text, comment, style, .. } => {
            let quads = rects.iter().map(|r| user_quad(page, *r)).collect();
            let kind = match style {
                HighlightStyle::Highlight => Markup::Highlight,
                HighlightStyle::Underline => Markup::Underline,
                HighlightStyle::StrikeOut => Markup::StrikeOut,
            };
            (Shape::TextMarkup { kind, quads }, Some(rgb(*color)), None, if comment.is_empty() { text.clone() } else { comment.clone() })
        }
        Annotation::Stroke { points, color, width, .. } => {
            let strokes = user_strokes(page, &[points.as_slice()]);
            (Shape::Ink { strokes }, Some(rgb(*color)), Some(f64::from(*width)), String::new())
        }
        Annotation::Note { at, color, text, .. } => {
            // The icon's top-left corner as displayed, wherever a turned page puts it.
            let r = note_box(page, *at, note_side);
            (Shape::Note { at: [r[0], r[3]], icon: NoteIcon::Comment }, Some(rgb(*color)), None, text.clone())
        }
        Annotation::Text { at, size, text, lines, .. } => {
            let shown = crate::store::text_lines(text, lines);
            let rect = user_rect(page, text_box(*at, *size, &shown));
            // The lines break as on screen: PdfCraft starts a new line at each newline.
            (Shape::Typewriter { rect, font_size: f64::from(*size) }, Some(BLACK), Some(0.0), shown.join("\n"))
        }
        Annotation::Mark { at, size, mark, .. } => {
            let rect = user_rect(page, mark_rect(*mark, *at, *size));
            (Shape::Mark { rect, mark: mark.fill_mark() }, Some(BLACK), None, String::new())
        }
        Annotation::Signature { strokes, width, .. } => {
            let parts: Vec<&[[f32; 2]]> = strokes.iter().map(Vec::as_slice).collect();
            (Shape::Signature { strokes: user_strokes(page, &parts) }, Some(BLACK), Some(f64::from(*width)), String::new())
        }
    }
}

fn add_all(doc: &mut Document, pages: &[PageInfo], annotations: &[Annotation], note_side: f32) -> Result<(), String> {
    let date = chrono::Local::now().format("D:%Y%m%d%H%M%S").to_string();
    for annotation in annotations {
        let Some(page) = pages.get(annotation.page()) else { continue };
        let (shape, color, width, contents) = pdf_form(annotation, page, note_side);
        let mut style = Style::default_for(&shape);
        style.color = color.unwrap_or(style.color);
        style.width = width.unwrap_or(style.width);
        let new = NewAnnotation { page: annotation.page(), shape, style, contents, author: AUTHOR.to_owned() };
        let meta = Meta { date: Some(date.clone()), id: format!("yavcpdf-{}", annotation.id()) };
        let index = add_annotation(doc, &new, &meta).map_err(|e| format!("page {}: {e:?}", annotation.page() + 1))?;
        if let Annotation::Note { at, .. } = annotation {
            let placed = set_box(doc, annotation.page(), index, note_box(page, *at, note_side));
            placed.ok_or_else(|| format!("page {}: the size of a note could not be set", annotation.page() + 1))?;
        }
    }
    Ok(())
}

/// The bytes of the document with the form values and the annotations in it, and what became of
/// the values.
fn with_annotations(
    bytes: Arc<Vec<u8>>,
    password: Option<&str>,
    pages: &[PageInfo],
    annotations: &[Annotation],
    note_side: f32,
    form: &BTreeMap<String, FormValue>,
    hidden: &Hidden,
) -> Result<(Vec<u8>, Report), String> {
    let mut doc = Document::open_with_password(bytes, password).map_err(|e| format!("{e:?}"))?;
    let (filled, failed, recalc) = fill(&mut doc, form);
    if !hidden.is_empty() {
        let all = pdfcraft_forms::fields(&doc);
        apply_hidden(&mut doc, &all, hidden);
    }
    add_all(&mut doc, pages, annotations, note_side)?;
    let written = write_incremental(&doc, &SaveOptions::default()).map_err(|e| format!("{e:?}"))?;
    Ok((written, Report { filled, skipped: failed.len(), recalc }))
}

/// Where a command writes: the name given, or `default` of the document's path when none is. A
/// document read from standard input has no path to name a copy after, so it needs a name.
pub fn target(source: &Source, argument: &str, command: &str, default: impl Fn(&Path) -> PathBuf) -> Result<PathBuf, String> {
    match (argument, source.path()) {
        ("", Some(path)) => Ok(default(path)),
        ("", None) => Err(format!("{command}: the document comes from standard input, so give a file name: :{command} <file>")),
        (given, _) => Ok(crate::config::expand_home(given)),
    }
}

/// The copy's name when none is given: beside the document, with `-annotated` added.
pub fn default_path(document: &Path) -> PathBuf {
    beside(document, "-annotated.pdf")
}

/// The Markdown notes' name when none is given: beside the document, with `-notes.md` after its name.
pub fn notes_path(document: &Path) -> PathBuf {
    beside(document, "-notes.md")
}

/// A file next to `document`, named after it with `suffix` in place of the extension.
fn beside(document: &Path, suffix: &str) -> PathBuf {
    let stem = document.file_stem().map_or_else(|| "document".to_owned(), |s| s.to_string_lossy().into_owned());
    document.with_file_name(format!("{stem}{suffix}"))
}

/// Why `path` can't be written by `command` (`export`, `protect`...), if it can't.
pub fn refusal(document: Option<&Path>, path: &Path, force: bool, command: &str) -> Option<String> {
    let same = |a: &Path, b: &Path| matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b);
    if document.is_some_and(|document| same(document, path)) {
        return Some(format!("{command} writes a copy, not over the document itself"));
    }
    (path.exists() && !force).then(|| format!("{} exists: use :{command}! to replace it", path.display()))
}

/// Writes `bytes` to `path`, whole or not at all: through a hidden temporary file beside it, made
/// new, with permission bits `mode` on unix when given. An existing `path` is replaced only when
/// `replace` is set; otherwise it is never clobbered, even if it appeared in the meantime.
pub fn write_atomic(path: &Path, bytes: &[u8], replace: bool, mode: Option<u32>) -> Result<(), String> {
    use std::io::Write;
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let name = path.file_name().ok_or_else(|| format!("{}: not a file name", path.display()))?;
    let mut hidden = std::ffi::OsString::from(".");
    hidden.push(name);
    hidden.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(hidden);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if let Some(mode) = mode {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = options.open(&temporary).map_err(fail)?;
    let published = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if replace {
            return std::fs::rename(&temporary, path);
        }
        match std::fs::hard_link(&temporary, path) {
            // The file is in place: a temporary one that cannot be removed does not undo that.
            Ok(()) => {
                let _ = std::fs::remove_file(&temporary);
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
            // No hard links here: best effort.
            Err(_) if path.symlink_metadata().is_ok() => Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(_) => std::fs::rename(&temporary, path),
        }
    })();
    if let Err(e) = published {
        let _ = std::fs::remove_file(&temporary);
        return Err(fail(e));
    }
    Ok(())
}

/// What the user added to a document, to be put into a copy of it.
pub struct Additions<'a> {
    pub annotations: &'a [Annotation],
    /// How many points a note's icon is on a side.
    pub note_side: f32,
    /// The filled-in form values.
    pub form: &'a BTreeMap<String, FormValue>,
    /// The widgets shown or hidden.
    pub hidden: &'a Hidden,
}

/// The bytes of the document with `additions` in it, and what became of the form values.
pub fn annotated(bytes: Arc<Vec<u8>>, password: Option<&str>, pages: &[PageInfo], additions: &Additions) -> Result<(Vec<u8>, Report), String> {
    let Additions { annotations, note_side, form, hidden } = *additions;
    // The document came from a stranger, and a panic here must not cost the user their work.
    let written = catch_unwind(AssertUnwindSafe(|| with_annotations(bytes, password, pages, annotations, note_side, form, hidden)));
    written.map_err(|_| "the document could not be written".to_owned())?
}

/// Writes the document with `additions` to `path`, whole or not at all.
pub fn export(
    bytes: Arc<Vec<u8>>,
    password: Option<&str>,
    pages: &[PageInfo],
    additions: &Additions,
    path: &Path,
    replace: bool,
) -> Result<Report, String> {
    let (written, report) = annotated(bytes, password, pages, additions)?;
    write_atomic(path, &written, replace, None)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NOTE_SIDE;

    fn page(rotation: u16) -> PageInfo {
        let (width, height) = if rotation % 180 == 90 { (800.0, 600.0) } else { (600.0, 800.0) };
        PageInfo { width, height, label: "1".to_owned(), crop: [0.0, 0.0, 600.0, 800.0], rotation }
    }

    #[test]
    fn the_notes_are_named_beside_the_document() {
        assert_eq!(notes_path(Path::new("/a/b/paper.pdf")), Path::new("/a/b/paper-notes.md"));
    }

    fn sample() -> Vec<Annotation> {
        vec![
            Annotation::Highlight {
                id: 1,
                page: 0,
                rects: vec![[72.0, 90.0, 200.0, 104.0]],
                color: [250, 189, 47],
                text: "x".to_owned(),
                comment: String::new(),
                style: Default::default(),
            },
            Annotation::Stroke { id: 2, page: 0, points: vec![[72.0, 200.0], [150.0, 210.0]], color: [1, 2, 3], width: 2.0 },
            Annotation::Stroke { id: 3, page: 0, points: vec![[72.0, 220.0]], color: [1, 2, 3], width: 2.0 },
            Annotation::Note { id: 4, page: 0, at: [300.0, 300.0], color: [250, 189, 47], text: "note".to_owned() },
            Annotation::Text { id: 5, page: 0, at: [72.0, 400.0], size: 12.0, text: "Ada Lovelace".to_owned(), lines: vec![] },
            Annotation::Mark { id: 6, page: 0, at: [72.0, 440.0], size: 12.0, mark: MarkKind::Check },
            Annotation::Mark { id: 7, page: 0, at: [100.0, 440.0], size: 12.0, mark: MarkKind::Dot },
            Annotation::Signature { id: 8, page: 0, strokes: vec![vec![[72.0, 500.0], [200.0, 480.0]], vec![[90.0, 490.0]]], width: 1.2 },
        ]
    }

    /// Positions go through `f32`, which leaves noise far below anything visible.
    fn close(a: &[f64], b: &[f64]) {
        assert!(a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3), "{a:?} {b:?}");
    }

    /// The smallest PDF with one page, built by hand.
    fn tiny_pdf() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << >> >>",
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(b"xref\n0 4\n0000000000 65535 f \n");
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        out
    }

    #[test]
    fn the_exported_text_box_keeps_each_stored_line_on_one_line_for_pdfcraft() {
        let size = 12.0;
        for line in ["WWWW MMMM", "2026-12-03", "a \u{2014} b \u{2026}", "iiiiiiiiii"] {
            let [l, _, r, _] = text_box([10.0, 10.0], size, &[line]);
            // The box's inner width, less the padding PdfCraft keeps on each side, still holds the line.
            let wrapped = pdfcraft_annot::appearance::wrap(line, f64::from(size), f64::from(r - l - 4.0));
            assert_eq!(wrapped.len(), 1, "{line:?}: {wrapped:?}");
        }
    }

    #[test]
    fn a_wrapped_text_goes_into_the_copy_with_each_of_its_lines() {
        let lines = ["first line".to_owned(), "second line".to_owned()];
        let text =
            Annotation::Text { id: 1, page: 0, at: [72.0, 400.0], size: 12.0, text: "first line second line".to_owned(), lines: lines.to_vec() };
        let written = with_annotations(Arc::new(tiny_pdf()), None, &[page(0)], &[text], NOTE_SIDE, &BTreeMap::new(), &Hidden::new()).unwrap().0;
        let copy = Document::open(Arc::new(written)).unwrap();
        let summaries = pdfcraft_annot::summaries(&copy);
        let contents = summaries.iter().find_map(|s| s.contents.clone()).unwrap_or_default();
        let first = contents.find(&lines[0]);
        let second = contents.find(&lines[1]);
        assert!(first.is_some() && second.is_some() && first < second && contents.contains('\n'), "{contents:?}");
    }

    #[test]
    fn an_underline_and_a_strike_go_into_the_copy_as_their_own_subtypes() {
        let mark = |id, style| Annotation::Highlight {
            id,
            page: 0,
            rects: vec![[72.0, 90.0, 200.0, 104.0]],
            color: [1, 2, 3],
            text: "x".to_owned(),
            comment: String::new(),
            style,
        };
        let list = [mark(1, HighlightStyle::Underline), mark(2, HighlightStyle::StrikeOut)];
        let written = with_annotations(Arc::new(tiny_pdf()), None, &[page(0)], &list, NOTE_SIDE, &BTreeMap::new(), &Hidden::new()).unwrap().0;
        let copy = Document::open(Arc::new(written)).unwrap();
        let subtypes: Vec<String> = pdfcraft_annot::summaries(&copy).into_iter().map(|s| s.subtype).collect();
        assert_eq!(subtypes, ["Underline", "StrikeOut"]);
    }

    #[test]
    fn a_comment_is_the_contents_of_its_mark_in_the_copy_and_no_other_annotation_is_added() {
        let mark = |comment: &str| Annotation::Highlight {
            id: 1,
            page: 0,
            rects: vec![[72.0, 90.0, 200.0, 104.0]],
            color: [1, 2, 3],
            text: "quoted words".to_owned(),
            comment: comment.to_owned(),
            style: Default::default(),
        };
        let contents = |a: Annotation| {
            let written = with_annotations(Arc::new(tiny_pdf()), None, &[page(0)], &[a], NOTE_SIDE, &BTreeMap::new(), &Hidden::new()).unwrap().0;
            let copy = Document::open(Arc::new(written)).unwrap();
            let summaries = pdfcraft_annot::summaries(&copy);
            assert_eq!(summaries.len(), 1);
            summaries[0].contents.clone().unwrap_or_default()
        };
        assert!(contents(mark("my remark")).contains("my remark"));
        assert!(contents(mark("")).contains("quoted words"));
    }

    #[test]
    fn every_kind_of_annotation_goes_into_the_copy() {
        let bytes = Arc::new(tiny_pdf());
        let annotations = sample();
        let written = with_annotations(bytes.clone(), None, &[page(0)], &annotations, NOTE_SIDE, &BTreeMap::new(), &Hidden::new()).unwrap().0;
        assert!(written.starts_with(&bytes), "an incremental save keeps the original bytes");
        let copy = Document::open(Arc::new(written)).unwrap();
        assert_eq!(pdfcraft_annot::summaries(&copy).len(), annotations.len());
    }

    #[test]
    fn a_note_goes_into_the_copy_as_big_as_it_is_shown_and_on_the_page() {
        let rect = |at, side| {
            let note = Annotation::Note { id: 1, page: 0, at, color: [1, 2, 3], text: "n".to_owned() };
            let written = with_annotations(Arc::new(tiny_pdf()), None, &[page(0)], &[note], side, &BTreeMap::new(), &Hidden::new()).unwrap().0;
            let copy = Document::open(Arc::new(written)).unwrap();
            pdfcraft_annot::summaries(&copy)[0].rect.map(f64::from)
        };
        for side in [NOTE_SIDE / 2.0, NOTE_SIDE, NOTE_SIDE * 2.0] {
            close(&rect([300.0, 300.0], side), &user_rect(&page(0), [300.0, 300.0, 300.0 + side, 300.0 + side]));
        }
        // What the icon does not ink of its box may lie past the edge.
        let [_, bottom, right, _] = rect([595.0, 795.0], NOTE_SIDE * 2.0);
        assert!(right < 605.0 && bottom > -5.0, "{right} {bottom}");
    }

    #[test]
    fn an_annotation_on_a_page_that_is_gone_is_left_out() {
        let lost = Annotation::Mark { id: 1, page: 7, at: [1.0, 1.0], size: 12.0, mark: MarkKind::Dot };
        assert!(with_annotations(Arc::new(tiny_pdf()), None, &[page(0)], &[lost], NOTE_SIDE, &BTreeMap::new(), &Hidden::new()).is_ok());
    }

    #[test]
    fn a_damaged_document_is_an_error() {
        assert!(with_annotations(Arc::new(b"not a pdf".to_vec()), None, &[page(0)], &sample(), NOTE_SIDE, &BTreeMap::new(), &Hidden::new()).is_err());
    }

    #[test]
    fn view_positions_become_user_space() {
        assert_eq!(user_point(&page(0), [100.0, 0.0]), [100.0, 800.0]);
        close(&user_rect(&page(0), [10.0, 20.0, 30.0, 40.0]), &[10.0, 760.0, 30.0, 780.0]);
        let [x, y] = user_point(&page(90), [0.0, 0.0]);
        assert!(x.abs() < 1e-3 && y.abs() < 1e-3, "a page turned clockwise has its origin at the top left: {x} {y}");
    }

    #[test]
    fn quads_keep_the_order_of_the_corners_as_displayed() {
        close(&user_quad(&page(0), [10.0, 20.0, 30.0, 40.0]), &[10.0, 780.0, 30.0, 780.0, 10.0, 760.0, 30.0, 760.0]);
    }

    #[test]
    fn a_dot_becomes_a_stroke_of_two_points() {
        let strokes = user_strokes(&page(0), &[&[[1.0, 2.0]], &[]]);
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].len(), 2);
    }

    #[test]
    fn the_copy_goes_beside_the_document_and_never_over_it() {
        assert_eq!(default_path(Path::new("/a/form.pdf")), Path::new("/a").join("form-annotated.pdf"));
        let dir = std::env::temp_dir().join(format!("yavcpdf-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (original, copy, free) = (dir.join("a.pdf"), dir.join("b.pdf"), dir.join("c.pdf"));
        std::fs::write(&original, b"a").unwrap();
        std::fs::write(&copy, b"b").unwrap();
        assert!(refusal(Some(&original), &original, true, "export").is_some(), "not even when forced");
        assert!(refusal(Some(&original), &copy, false, "export").is_some());
        assert!(refusal(Some(&original), &copy, true, "export").is_none());
        assert!(refusal(Some(&original), &free, false, "export").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn raw_form_pdf() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R 6 0 R] /DA (/Helv 0 Tf 0 g) >> >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << >> /Annots [4 0 R 5 0 R 6 0 R] >>",
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /MaxLen 10 /Rect [50 700 200 720] /P 3 0 R /DA (/Helv 0 Tf 0 g) >>",
            "<< /Type /Annot /Subtype /Widget /FT /Btn /T (agree) /V /Off /AS /Off /Rect [50 660 70 680] /P 3 0 R /AP << /N << /Yes 7 0 R /Off 7 0 R >> >> >>",
            "<< /Type /Annot /Subtype /Widget /FT /Ch /Ff 131072 /T (colour) /Opt [(Red) (Green)] /Rect [50 620 200 640] /P 3 0 R /DA (/Helv 0 Tf 0 g) >>",
            "<< /Type /XObject /Subtype /Form /BBox [0 0 20 20] /Length 0 >>\nstream\n\nendstream",
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
        out
    }

    #[test]
    fn form_values_go_into_the_copy_with_no_annotations() {
        let bytes = Arc::new(raw_form_pdf());
        let mut form = BTreeMap::new();
        form.insert("name".to_owned(), FormValue::Text("Ada".into()));
        form.insert("agree".to_owned(), FormValue::Check(true));
        form.insert("colour".to_owned(), FormValue::Choice(vec!["Green".into()]));
        let (written, report) = with_annotations(bytes.clone(), None, &[page(0)], &[], NOTE_SIDE, &form, &Hidden::new()).unwrap();
        assert_eq!(report, Report { filled: 3, skipped: 0, recalc: None });
        assert!(written.starts_with(&bytes));
        let copy = Document::open(Arc::new(written)).unwrap();
        let by = |n: &str| pdfcraft_forms::fields(&copy).into_iter().find(|f| f.name == n).unwrap();
        assert_eq!(by("name").value, ["Ada"]);
        assert_eq!(FormValue::of(&by("agree")), FormValue::Check(true));
        assert_eq!(by("colour").value, ["Green"]);
        // the original is unchanged
        let orig = Document::open(bytes).unwrap();
        assert_eq!(pdfcraft_forms::fields(&orig).into_iter().find(|f| f.name == "name").unwrap().value.len(), 0);
    }

    #[test]
    fn widgets_shown_or_hidden_go_into_the_copy() {
        let hidden: Hidden = [("name".to_owned(), [(0, true)].into()), ("gone".to_owned(), [(0, true)].into())].into();
        let (written, _) = with_annotations(Arc::new(raw_form_pdf()), None, &[page(0)], &[], NOTE_SIDE, &BTreeMap::new(), &hidden).unwrap();
        let copy = Document::open(Arc::new(written)).unwrap();
        let hidden_of = |n: &str| pdfcraft_forms::fields(&copy).into_iter().find(|f| f.name == n).unwrap().widgets[0].hidden;
        assert!(hidden_of("name"));
        assert!(!hidden_of("agree"));
    }

    #[test]
    fn a_stored_field_that_is_gone_is_skipped_not_fatal() {
        let mut form = BTreeMap::new();
        form.insert("name".to_owned(), FormValue::Text("Ada".into()));
        form.insert("vanished".to_owned(), FormValue::Text("x".into()));
        let (written, report) = with_annotations(Arc::new(raw_form_pdf()), None, &[page(0)], &[], NOTE_SIDE, &form, &Hidden::new()).unwrap();
        assert_eq!(report, Report { filled: 1, skipped: 1, recalc: None });
        let copy = Document::open(Arc::new(written)).unwrap();
        assert_eq!(pdfcraft_forms::fields(&copy).into_iter().find(|f| f.name == "name").unwrap().value, ["Ada"]);
    }

    #[test]
    fn form_values_on_a_document_with_no_form_are_all_skipped() {
        let mut form = BTreeMap::new();
        form.insert("a".to_owned(), FormValue::Text("x".into()));
        let (_, report) = with_annotations(Arc::new(tiny_pdf()), None, &[page(0)], &[], NOTE_SIDE, &form, &Hidden::new()).unwrap();
        assert_eq!(report, Report { filled: 0, skipped: 1, recalc: None });
    }

    #[test]
    fn form_values_and_annotations_together() {
        let mut form = BTreeMap::new();
        form.insert("name".to_owned(), FormValue::Text("Ada".into()));
        let (written, report) = with_annotations(Arc::new(raw_form_pdf()), None, &[page(0)], &sample(), NOTE_SIDE, &form, &Hidden::new()).unwrap();
        assert_eq!(report.filled, 1);
        let copy = Document::open(Arc::new(written)).unwrap();
        assert!(pdfcraft_annot::summaries(&copy).len() >= sample().len());
    }

    #[test]
    fn export_writes_a_file_and_leaves_the_original_alone() {
        let dir = std::env::temp_dir().join(format!("yavcpdf-vexport-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, out) = (dir.join("a.pdf"), dir.join("a-annotated.pdf"));
        std::fs::write(&src, raw_form_pdf()).unwrap();
        let before = std::fs::read(&src).unwrap();
        let mut form = BTreeMap::new();
        form.insert("name".to_owned(), FormValue::Text("Ada".into()));
        let additions = Additions { annotations: &[], note_side: NOTE_SIDE, form: &form, hidden: &Hidden::new() };
        let report = export(Arc::new(before.clone()), None, &[page(0)], &additions, &out, true).unwrap();
        assert_eq!(report.filled, 1);
        assert_eq!(std::fs::read(&src).unwrap(), before);
        assert!(out.exists());
        assert!(!dir.join("a-annotated.pdf.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_document_from_standard_input_needs_a_name_to_write_a_copy() {
        let by_default = |p: &Path| default_path(p);
        let refused = target(&Source::Stdin, "", "export", by_default).unwrap_err();
        assert!(refused.contains("file name"), "{refused}");
        assert_eq!(target(&Source::Stdin, "/a/b.pdf", "export", by_default), Ok(PathBuf::from("/a/b.pdf")));
        let file = Source::File(PathBuf::from("/a/doc.pdf"));
        assert_eq!(target(&file, "", "export", by_default), Ok(default_path(Path::new("/a/doc.pdf"))));
    }
}
