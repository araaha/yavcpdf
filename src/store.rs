//! What is kept per document, outside the PDF: position, marks, bookmarks, jump history, portals, annotations and undo history.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::app::Edit;
use crate::config::user_dir;
use crate::form::{FormValue, Hidden};
use crate::view::{Anchor, normalize_rotation};

/// A link from one place in the document to another, shown beside the source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Portal {
    pub id: u64,
    pub source: Anchor,
    pub target: Anchor,
    /// The box the target is, as `[x0, y0, x1, y1]` in the page's own points, unturned; `target` is its centre. A portal made at a
    /// point has none.
    #[serde(default)]
    pub target_rect: Option<[f32; 4]>,
}

/// Side of the icon of sticky notes and comments unless `view.note_icon_size` says otherwise, in page points: PdfCraft's own.
pub const NOTE_SIDE: f32 = 20.0;

/// How far the exported note icon's ink lies in from the left, top, right and bottom of its `NOTE_SIDE` box, in page
/// points: PdfCraft's icon is not drawn to the box's edges. The icon is drawn on screen with the same insets, so what
/// is seen is what the export writes, and the clamp keeps that ink, not the box, on the page.
pub const NOTE_INK: [f32; 4] = [1.1, 1.1, 1.1, 1.6];

/// The box a note's icon shows, in page points, for one whose box is `side` points on a side with its top left at `corner`;
/// the insets scale with it.
pub fn note_ink(corner: [f32; 2], side: f32) -> [f32; 4] {
    let [l, t, r, b] = NOTE_INK.map(|inset| inset * side / NOTE_SIDE);
    [corner[0] + l, corner[1] + t, corner[0] + side - r, corner[1] + side - b]
}

/// Where the top left of a note's box is shown on a page of `size` for a note put at `at`: moved in from the edges so that an
/// icon of `side` points shows whole. `at` is kept as it is, so a smaller icon is back where it was put.
pub fn note_corner(at: [f32; 2], side: f32, size: [f32; 2]) -> [f32; 2] {
    crate::hint::keep_inside(at, note_ink([0.0, 0.0], side), size)
}

/// How far in from the page's edge a comment icon stands, in page points.
const COMMENT_MARGIN: f32 = 3.0;

/// Where the icons of the comments on `page` (of a page of `size`), in boxes `side` points on a side, have their top left, with the id of the highlight each is
/// for. An icon is in the margin nearer the middle of its highlight's lines (the right one when level), its ink ending where the
/// first line does, and always on the page. One that would cover another goes down below it, as far as the page allows.
pub fn comment_icons(annotations: &[Annotation], page: usize, size: [f32; 2], side: f32) -> Vec<(u64, [f32; 2])> {
    let mut placed: Vec<(u64, [f32; 2])> = Vec::new();
    let commented = annotations.iter().filter(|a| a.page() == page);
    // The page's own sticky notes take their place too.
    let notes: Vec<[f32; 2]> =
        commented.clone().filter_map(|a| if let Annotation::Note { at, .. } = a { Some(note_corner(*at, side, size)) } else { None }).collect();
    for annotation in commented {
        let Annotation::Highlight { id, rects, comment, .. } = annotation else { continue };
        let (Some(first), false) = (rects.first(), comment.is_empty()) else { continue };
        let bounds = annotation.bounds();
        let left = (bounds[0] + bounds[2]) / 2.0 < size[0] / 2.0;
        let x = if left { COMMENT_MARGIN } else { size[0] - COMMENT_MARGIN - side }.clamp(0.0, (size[0] - side).max(0.0));
        let lowest = (size[1] - side).max(0.0);
        let wanted = (first[3] - note_ink([0.0, 0.0], side)[3]).clamp(0.0, lowest);
        let corners = placed.iter().map(|(_, c)| *c).chain(notes.iter().copied());
        let beside: Vec<f32> = corners.filter(|c| (c[0] - x).abs() < side).map(|c| c[1]).collect();
        let free = |y: &f32| beside.iter().all(|c| (c - y).abs() >= side - 0.01);
        // The wanted place, else the first one below it that is free (just under an icon), else the nearest above (the page's bottom
        // is full), else the wanted place again, over another icon.
        let mut tries: Vec<f32> = std::iter::once(wanted).chain(beside.iter().flat_map(|c| [c + side, c - side])).collect();
        tries.retain(|y| (0.0..=lowest).contains(y) && free(y));
        let below = tries.iter().copied().filter(|y| *y >= wanted).min_by(f32::total_cmp);
        let above = tries.iter().copied().max_by(f32::total_cmp);
        let y = below.or(above).unwrap_or(wanted);
        placed.push((*id, [x, y]));
    }
    placed
}

/// Pen strokes.
pub type Strokes = Vec<Vec<[f32; 2]>>;

/// A fill & sign mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    Check,
    Cross,
    Dot,
    Line,
}

/// A rough width of `text` written at `size`, by the width of each letter's kind. It is only a guess and can be less than the
/// real width (CJK and emoji, or a wider interface font); the bounds and the clamp use `fitted_width` instead, and the
/// exported box uses `wide_text_width`.
pub fn text_width(text: &str, size: f32) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            'i' | 'j' | 'l' | 't' | 'f' | 'I' | 'r' | ' ' | '.' | ',' | ':' | ';' | '!' | '|' | '\'' | '"' | '(' | ')' | '-' => 0.4,
            'm' | 'w' | 'M' | 'W' | '@' | '%' => 1.0,
            c if c.is_uppercase() => 0.8,
            _ => 0.65,
        })
        .sum();
    (em + 0.3) * size
}

/// The wider of `text_width` and the Helvetica width the export writes, which the heuristic misses for some
/// characters (such as monospace or WinAnsi ones like an em dash).
pub fn wide_text_width(text: &str, size: f32) -> f32 {
    let helvetica = pdfcraft_annot::appearance::text_width(text, f64::from(size)) as f32;
    text_width(text, size).max(helvetica)
}

/// How wide text must be taken to be to keep it on the page: the wider of `screen`, its measured width
/// in the interface font at `size`, and its width in the Helvetica the export writes (PdfCraft's metrics).
pub fn fitted_width(text: &str, size: f32, screen: f32) -> f32 {
    let helvetica = pdfcraft_annot::appearance::text_width(text, f64::from(size)) as f32;
    helvetica.max(screen)
}

/// How far right text is drawn so it ends on the page's right edge: when it starts at `start` and its `fitted` width
/// (see `fitted_width`) reaches `page_width`, the drawn text, `drawn` wide and narrower than that, is moved by the difference.
pub fn right_edge_shift(start: f32, fitted: f32, drawn: f32, page_width: f32) -> f32 {
    if start + fitted >= page_width - 0.01 { (fitted - drawn).max(0.0) } else { 0.0 }
}

/// Where text of `lines` lines, each `size * 1.2` tall, put with its top left at `at`, starts on a page of `page` size: its
/// start is moved left only so a box `width` wide fits, and one that would end below the page is moved up, pinned to the top if
/// it is taller than the page.
pub fn text_origin(at: [f32; 2], lines: usize, width: f32, size: f32, page: [f32; 2]) -> [f32; 2] {
    crate::hint::keep_inside(at, [0.0, 0.0, width, text_height(lines, size)], page)
}

/// How tall `lines` lines of text of `size` are, as the export lays them out.
pub fn text_height(lines: usize, size: f32) -> f32 {
    lines.max(1) as f32 * size * 1.2
}

/// How much wider than its box a line may measure and still be taken to fit: rounding in `page - x` must not break a line
/// that was clamped to the edge for exactly its width.
const FIT_SLACK: f32 = 1e-3;

/// Where `text` put with its top left at `at` starts on a page of `page` size, and the lines it is in. It grows right from
/// the start; once it would pass the page's right edge it moves left to stay on the page; only when a line is as wide as the
/// whole page does it start at the left edge and wrap, at the page's width. See `text_origin` for the rest of the clamp.
pub fn text_layout(at: [f32; 2], text: &str, size: f32, page: [f32; 2], measure: impl Fn(&str) -> f32) -> ([f32; 2], Vec<String>) {
    let lines = wrap_lines(text, page[0], &measure);
    let paragraphs = text.replace("\r\n", "\n").split(['\n', '\r']).count();
    let widest = lines.iter().map(|l| measure(l)).fold(0.0, f32::max);
    let x = if lines.len() > paragraphs { 0.0 } else { at[0].min(page[0] - widest).max(0.0) };
    (text_origin([x, at[1]], lines.len(), widest.min(page[0]), size, page), lines)
}

/// `text` broken into lines no wider than `width` as `measure` says (the width of a piece of text in page points): at
/// spaces, a word wider than a line by characters, and at a newline in the text. Every line holds at least one character,
/// so a `width` too narrow for a letter still ends. Pieces are measured whole, so what `measure` knows of the neighbours
/// (kerning) counts. Joining the lines with spaces gives the words of `text` back, except where a word was broken.
pub fn wrap_lines(text: &str, width: f32, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.replace("\r\n", "\n").split(['\n', '\r']) {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let joined = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if measure(&joined) <= width + FIT_SLACK {
                line = joined;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for c in word.chars() {
                let grown = format!("{line}{c}");
                if !line.is_empty() && measure(&grown) > width + FIT_SLACK {
                    lines.push(std::mem::replace(&mut line, c.to_string()));
                } else {
                    line = grown;
                }
            }
        }
        lines.push(line);
    }
    lines
}

/// The lines a text annotation shows: the ones it was wrapped into, or for one saved before text wrapped, the text.
pub fn text_lines<'a>(text: &'a str, lines: &'a [String]) -> Vec<&'a str> {
    if lines.is_empty() { vec![text] } else { lines.iter().map(String::as_str).collect() }
}

/// The widest of `lines`, as the export measures them.
pub fn widest(lines: &[&str], size: f32) -> f32 {
    lines.iter().map(|l| wide_text_width(l, size)).fold(0.0, f32::max)
}

/// The box of a mark `size` points tall, centred on `at`. A line is long and thin.
pub fn mark_rect(mark: MarkKind, at: [f32; 2], size: f32) -> [f32; 4] {
    let (w, h) = if mark == MarkKind::Line { (size * 3.0, size / 3.0) } else { (size, size) };
    [at[0] - w / 2.0, at[1] - h / 2.0, at[0] + w / 2.0, at[1] + h / 2.0]
}

/// How thick the pen of a mark `size` points tall is, as the export draws it (with round ends and joins, which the screen
/// draws the same way).
pub fn mark_pen(mark: MarkKind, size: f32) -> f32 {
    let [l, t, r, b] = mark_rect(mark, [0.0, 0.0], size);
    let (w, h) = (r - l, b - t);
    if mark == MarkKind::Line { h.clamp(0.5, 2.0) } else { w.min(h) * 0.12 }
}

/// The box a mark shows, relative to the point it is centred on: where its strokes and their pen reach, which is inside
/// `mark_rect` for a check, a cross and a dot, as PdfCraft draws them in part of it, and beyond it for the ends of a line.
pub fn mark_ink(mark: MarkKind, size: f32) -> [f32; 4] {
    let [l, t, r, b] = mark_rect(mark, [0.0, 0.0], size);
    let (w, h) = (r - l, b - t);
    let pen = mark_pen(mark, size) / 2.0;
    match mark {
        MarkKind::Check => [l + w * 0.15 - pen, t + h * 0.15 - pen, l + w * 0.88 + pen, t + h * 0.8 + pen],
        MarkKind::Cross => [l + w * 0.18 - pen, t + h * 0.18 - pen, r - w * 0.18 + pen, b - h * 0.18 + pen],
        MarkKind::Dot => [l + w * 0.2, t + h * 0.2, r - w * 0.2, b - h * 0.2],
        MarkKind::Line => [l - pen, -pen, r + pen, pen],
    }
}

/// How a run of text is marked: shaded, underlined or struck through.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HighlightStyle {
    #[default]
    Highlight,
    Underline,
    StrikeOut,
}

impl HighlightStyle {
    /// What it is called in lists and the status bar.
    pub fn label(self) -> &'static str {
        match self {
            Self::Highlight => "highlight",
            Self::Underline => "underline",
            Self::StrikeOut => "strike-through",
        }
    }

    fn is_highlight(&self) -> bool {
        *self == Self::Highlight
    }
}

/// A mark made on a page, in page points. What fill & sign adds has no colour of its own: it is
/// shown in the page's text colour and exported black, as it would be written on paper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Annotation {
    Highlight {
        id: u64,
        page: usize,
        rects: Vec<[f32; 4]>,
        color: [u8; 3],
        text: String,
        /// What the reader wrote about the marked text; absent in a sidecar saved before comments, and when there is none.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        comment: String,
        /// Absent in a sidecar saved before underlining and striking through, which is a highlight.
        #[serde(default, skip_serializing_if = "HighlightStyle::is_highlight")]
        style: HighlightStyle,
    },
    Stroke {
        id: u64,
        page: usize,
        points: Vec<[f32; 2]>,
        color: [u8; 3],
        width: f32,
    },
    /// A sticky note, `at` being the top-left corner of its icon.
    Note {
        id: u64,
        page: usize,
        at: [f32; 2],
        color: [u8; 3],
        text: String,
    },
    /// Text typed onto the page, `at` being its top-left corner. `lines` is the text broken where it wrapped at the
    /// page's right edge when it was put there, so the screen and the export break it alike; empty in a sidecar saved
    /// before text wrapped, which shows the text as one line.
    Text {
        id: u64,
        page: usize,
        at: [f32; 2],
        size: f32,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<String>,
    },
    /// A mark centred on `at`.
    Mark {
        id: u64,
        page: usize,
        at: [f32; 2],
        size: f32,
        mark: MarkKind,
    },
    Signature {
        id: u64,
        page: usize,
        strokes: Strokes,
        width: f32,
    },
}

impl Annotation {
    pub fn id(&self) -> u64 {
        match self {
            Self::Highlight { id, .. }
            | Self::Stroke { id, .. }
            | Self::Note { id, .. }
            | Self::Text { id, .. }
            | Self::Mark { id, .. }
            | Self::Signature { id, .. } => *id,
        }
    }

    pub fn page(&self) -> usize {
        match self {
            Self::Highlight { page, .. }
            | Self::Stroke { page, .. }
            | Self::Note { page, .. }
            | Self::Text { page, .. }
            | Self::Mark { page, .. }
            | Self::Signature { page, .. } => *page,
        }
    }

    /// The box around it, in page points. A note's is that of an icon of `NOTE_SIDE` where it was put; `App::annotation_bounds` has it
    /// as shown.
    pub fn bounds(&self) -> [f32; 4] {
        self.bounds_with(|line, size| fitted_width(line, size, 0.0))
    }

    /// `bounds` with `measure` giving how wide a line of text is at a size, in page points.
    pub fn bounds_with(&self, measure: impl Fn(&str, f32) -> f32) -> [f32; 4] {
        let start = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        match self {
            Self::Highlight { rects, .. } => rects.iter().copied().fold(start, crate::hint::union),
            Self::Stroke { points, .. } => points.iter().map(|p| [p[0], p[1], p[0], p[1]]).fold(start, crate::hint::union),
            Self::Note { at, .. } => [at[0], at[1], at[0] + NOTE_SIDE, at[1] + NOTE_SIDE],
            // Near enough for picking it: the lines are those stored, and the interface font, which the screen breaks them for and
            // which `bounds` cannot see, may give more of them and move the text up. As wide as the clamp takes the text to be
            // (see `fitted_width`), so text kept on the page by its bounds ends on the edge, where the drawing pins it.
            Self::Text { at, size, text, lines, .. } => {
                let shown = text_lines(text, lines);
                [at[0], at[1], at[0] + shown.iter().map(|l| measure(l, *size)).fold(0.0, f32::max), at[1] + text_height(shown.len(), *size)]
            }
            Self::Mark { at, size, mark, .. } => mark_rect(*mark, *at, *size),
            Self::Signature { strokes, .. } => strokes.iter().flatten().map(|p| [p[0], p[1], p[0], p[1]]).fold(start, crate::hint::union),
        }
    }

    /// Whether the point (page points) touches it, within `reach`.
    /// Text is as wide as `measure` says, as in `bounds_with`.
    pub fn hit(&self, at: [f32; 2], reach: f32, measure: impl Fn(&str, f32) -> f32) -> bool {
        match self {
            Self::Highlight { rects, .. } => {
                rects.iter().any(|r| (r[0] - reach..=r[2] + reach).contains(&at[0]) && (r[1] - reach..=r[3] + reach).contains(&at[1]))
            }
            Self::Stroke { points, width, .. } => {
                let reach = reach + width / 2.0;
                points.windows(2).any(|s| distance_to_segment(at, s[0], s[1]) <= reach)
                    || points.first().is_some_and(|p| distance_to_segment(at, *p, *p) <= reach)
            }
            Self::Note { .. } | Self::Text { .. } | Self::Mark { .. } | Self::Signature { .. } => {
                let b = self.bounds_with(measure);
                (b[0] - reach..=b[2] + reach).contains(&at[0]) && (b[1] - reach..=b[3] + reach).contains(&at[1])
            }
        }
    }
}

fn distance_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length = dx * dx + dy * dy;
    let t = if length > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length).clamp(0.0, 1.0) } else { 0.0 };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// A named place in the document, kept in the sidecar next to the one-letter marks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub name: String,
    pub anchor: Anchor,
}

/// The longest bookmark name, in characters.
pub const MAX_BOOKMARK_NAME: usize = 200;

/// A bookmark name as stored: trimmed, tabs and newlines as spaces, runs of spaces collapsed, and
/// cut to `MAX_BOOKMARK_NAME` characters.
pub fn normalise_bookmark_name(name: &str) -> String {
    let joined = name.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(MAX_BOOKMARK_NAME).collect::<String>().trim_end().to_owned()
}

/// Puts a bookmark at `anchor` under `name`, which moves one of that name, in any case, instead of adding a second.
/// The stored name is the new spelling.
/// The list stays in the order of the document, so the picker reads like the contents. Returns
/// whether it moved an existing one.
pub fn add_bookmark(list: &mut Vec<Bookmark>, name: &str, anchor: Anchor) -> bool {
    let same = |b: &Bookmark| b.name.to_lowercase() == name.to_lowercase();
    let moved = list.iter().any(same);
    list.retain(|b| !same(b));
    list.push(Bookmark { name: name.to_owned(), anchor });
    list.sort_by(|a, b| a.anchor.page.cmp(&b.anchor.page).then(a.anchor.y.total_cmp(&b.anchor.y)));
    moved
}

/// Removes the bookmark at `index` and returns it.
pub fn remove_bookmark(list: &mut Vec<Bookmark>, index: usize) -> Option<Bookmark> {
    (index < list.len()).then(|| list.remove(index))
}

/// The bookmarks whose names contain `filter`, ignoring case, as indices.
pub fn bookmark_rows(list: &[Bookmark], filter: &str) -> Vec<usize> {
    let filter = filter.to_lowercase();
    list.iter().enumerate().filter(|(_, b)| b.name.to_lowercase().contains(&filter)).map(|(i, _)| i).collect()
}

/// Reads a rotation from any JSON value, so that an odd one can't make the sidecar unreadable:
/// numbers are rounded and wrapped, a numeric string is parsed, anything else is 0.
fn lenient_rotation<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    let value = serde_json::Value::deserialize(deserializer).unwrap_or(serde_json::Value::Null);
    Ok(rotation_of(&value))
}

fn rotation_of(value: &serde_json::Value) -> u16 {
    use serde_json::Value;
    let whole = |n: &serde_json::Number| n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.round() as i64));
    match value {
        Value::Number(n) => whole(n).map_or(0, normalize_rotation),
        Value::String(text) => {
            let text = text.trim();
            text.parse::<i64>()
                .ok()
                .or_else(|| text.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f.round() as i64))
                .map_or(0, normalize_rotation)
        }
        _ => 0,
    }
}

/// Reads a page offset from any JSON value: a non-negative whole number is taken, anything else is 0.
fn lenient_offset<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    let value = serde_json::Value::deserialize(deserializer).unwrap_or(serde_json::Value::Null);
    Ok(value.as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0))
}

/// Reads an on/off setting from any JSON value: a bool or the text "true" or "false" is taken,
/// anything else is `None`, which means the config's value.
fn lenient_flag<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer).unwrap_or(serde_json::Value::Null);
    Ok(flag_of(&value))
}

fn flag_of(value: &serde_json::Value) -> Option<bool> {
    match value {
        serde_json::Value::Bool(b) => Some(*b),
        serde_json::Value::String(text) => match text.trim().to_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// The sidecar file's contents.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidecar {
    pub path: String,
    pub anchor: Option<Anchor>,
    pub zoom: Option<f32>,
    /// How many pages come before page 1, which labels the pages from it in place of the PDF's own labels; 0 keeps them.
    #[serde(deserialize_with = "lenient_offset")]
    pub label_offset: usize,
    /// How the pages are turned, clockwise in degrees: 0, 90, 180 or 270.
    #[serde(deserialize_with = "lenient_rotation")]
    pub rotation: u16,
    /// Whether pages are shown in pairs, and whether the first is alone: `None` follows the config.
    #[serde(deserialize_with = "lenient_flag")]
    pub two_page: Option<bool>,
    #[serde(deserialize_with = "lenient_flag")]
    pub cover_alone: Option<bool>,
    /// The jump history, oldest first, and where `jump_back` stands in it.
    pub jumps: Vec<Anchor>,
    pub jump_index: usize,
    pub marks: BTreeMap<char, Anchor>,
    /// The named bookmarks, in the order of the document.
    pub bookmarks: Vec<Bookmark>,
    pub portals: Vec<Portal>,
    pub annotations: Vec<Annotation>,
    /// What was filled into the form, by the fully qualified name of the field. Only the fields
    /// that were changed are here.
    pub form: BTreeMap<String, FormValue>,
    /// Widgets the form's show and hide buttons changed, by the fully qualified name of their
    /// field, then their place in it: `true` is hidden. Only the widgets that differ from the
    /// document are here.
    pub hidden: Hidden,
    pub next_id: u64,
    /// The undo and redo stacks, oldest first. A history that can't be read is dropped, so it
    /// never costs the annotations it would undo.
    #[serde(deserialize_with = "lenient_edits")]
    pub undo: Vec<Edit>,
    #[serde(deserialize_with = "lenient_edits")]
    pub redo: Vec<Edit>,
}

impl Sidecar {
    pub fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

/// A damaged file is still an error, set aside with the rest of the sidecar; only steps of an
/// unknown shape are dropped.
fn lenient_edits<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Edit>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// The newest `max` steps of an undo or redo stack.
pub fn capped_edits(edits: &[Edit], max: usize) -> Vec<Edit> {
    edits[edits.len().saturating_sub(max)..].to_vec()
}

/// How many places the jump history keeps.
pub const MAX_JUMPS: usize = 100;

/// The newest `MAX_JUMPS` of a jump history, with the index moved to the same place in them.
pub fn capped_jumps(jumps: &[Anchor], index: usize) -> (Vec<Anchor>, usize) {
    let dropped = jumps.len().saturating_sub(MAX_JUMPS);
    (jumps[dropped..].to_vec(), index.min(jumps.len()).saturating_sub(dropped))
}

/// A saved jump history for a document of `pages` pages. The file may have changed since, so
/// places beyond the last page are dropped, not moved: a clamped one would point somewhere the
/// reader never was. The index keeps its place among the rest.
pub fn restored_jumps(jumps: &[Anchor], index: usize, pages: usize) -> (Vec<Anchor>, usize) {
    let index = index.min(jumps.len());
    let kept = |a: &&Anchor| a.page < pages;
    let before = jumps[..index].iter().filter(kept).count();
    let all: Vec<Anchor> = jumps.iter().filter(kept).copied().collect();
    let (all, before) = capped_jumps(&all, before);
    (all, before)
}

/// The box `[left, top, right, bottom]` that holds all the points, or none if there are none.
pub fn signature_extent(strokes: &[Vec<[f32; 2]>]) -> Option<[f32; 4]> {
    let fold =
        |pick: fn(&[f32; 2]) -> f32| strokes.iter().flatten().map(pick).fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    let ((left, right), (top, bottom)) = (fold(|p| p[0]), fold(|p| p[1]));
    left.is_finite().then_some([left, top, right, bottom])
}

/// Scales strokes to a width of 1 with their corner at the origin, for placing at any size.
pub fn normalize_signature(strokes: &[Vec<[f32; 2]>]) -> Option<Strokes> {
    let [left, top, right, _] = signature_extent(strokes)?;
    let width = (right - left).max(1e-3);
    let scaled = |p: &[f32; 2]| [(p[0] - left) / width, (p[1] - top) / width];
    Some(strokes.iter().filter(|s| !s.is_empty()).map(|s| s.iter().map(scaled).collect()).collect())
}

/// A saved signature, `width` points wide, with its left edge at `at` and its middle level with it.
pub fn place_signature(strokes: &[Vec<[f32; 2]>], at: [f32; 2], width: f32) -> Strokes {
    let Some([_, top, _, bottom]) = signature_extent(strokes) else { return Vec::new() };
    let middle = (top + bottom) / 2.0;
    strokes.iter().map(|s| s.iter().map(|p| [at[0] + p[0] * width, at[1] + (p[1] - middle) * width]).collect()).collect()
}

/// A saved signature scaled to fit inside `rect` (view points) with a small margin, never wider
/// than `max_width`, its shape kept. It sits at the left of the field with its bottom just above
/// the field's bottom edge, like a hand signature on a line. A dot, which has no size to scale,
/// is put in the middle at its own size.
pub fn fit_signature(strokes: &[Vec<[f32; 2]>], rect: [f32; 4], max_width: f32) -> Strokes {
    let Some([left, top, right, bottom]) = signature_extent(strokes) else { return Vec::new() };
    let (field_w, field_h) = ((rect[2] - rect[0]).max(0.0), (rect[3] - rect[1]).max(0.0));
    let margin = (field_w.min(field_h) * 0.1).min(4.0);
    let (width, height) = (right - left, bottom - top);
    let room = |field: f32, size: f32| if size > 1e-6 { (field - 2.0 * margin).max(0.0) / size } else { f32::INFINITY };
    let cap = if width > 1e-6 { max_width.max(0.0) / width } else { f32::INFINITY };
    let scale = room(field_w, width).min(room(field_h, height)).min(cap);
    let dot = !scale.is_finite();
    let scale = if dot { 1.0 } else { scale };
    let origin = if dot {
        [(rect[0] + rect[2]) / 2.0 - (left + right) / 2.0, (rect[1] + rect[3]) / 2.0 - (top + bottom) / 2.0]
    } else {
        [rect[0] + margin - left * scale, rect[3] - margin - bottom * scale]
    };
    strokes.iter().map(|s| s.iter().map(|p| [origin[0] + p[0] * scale, origin[1] + p[1] * scale]).collect()).collect()
}

/// The pen width for a signature fitted into a field: the same share of the signature's width as
/// a point placement has (a tenth of the text size to twelve and a half times it), kept in range.
pub fn field_pen_width(fitted: &[Vec<[f32; 2]>]) -> f32 {
    let width = signature_extent(fitted).map_or(0.0, |e| e[2] - e[0]);
    (width / 125.0).clamp(0.5, 3.0)
}

/// The signature annotation on `page` that sits in `rect`: inside it, or mostly overlapping it.
pub fn signature_in(annotations: &[Annotation], page: usize, rect: [f32; 4]) -> Option<u64> {
    let mostly = |a: &&Annotation| {
        let b = a.bounds();
        let (w, h) = ((b[2] - b[0]).max(1.0), (b[3] - b[1]).max(1.0));
        let (iw, ih) = (b[2].min(rect[2]) - b[0].max(rect[0]), b[3].min(rect[3]) - b[1].max(rect[1]));
        iw > 0.0 && ih > 0.0 && iw * ih >= 0.5 * w * h
    };
    annotations.iter().filter(|a| matches!(a, Annotation::Signature { .. }) && a.page() == page).rfind(mostly).map(Annotation::id)
}

fn signature_file(dir: &Path) -> PathBuf {
    dir.join("signature.json")
}

pub fn load_signature(dir: &Path) -> Option<Strokes> {
    serde_json::from_slice(&std::fs::read(signature_file(dir)).ok()?).ok()
}

/// Keeps the signature for every document, readable by this user alone.
pub fn save_signature(dir: &Path, strokes: &[Vec<[f32; 2]>]) -> Result<(), String> {
    use std::io::Write;
    let fail = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(dir).map_err(fail)?;
    let bytes = serde_json::to_vec(strokes).map_err(|e| e.to_string())?;
    let file = signature_file(dir);
    let temporary = file.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&temporary).and_then(|mut f| f.write_all(&bytes)).map_err(fail)?;
    std::fs::rename(&temporary, &file).map_err(fail)
}

/// `$XDG_DATA_HOME/yavcpdf`, or the platform's own place without it.
pub fn data_dir() -> PathBuf {
    user_dir("XDG_DATA_HOME", ".local/share")
}

pub fn content_key(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// A document's sidecar on disk.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    key: String,
}

impl Store {
    pub fn new(dir: PathBuf, key: String) -> Self {
        Self { dir, key }
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// The data folder it is kept in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether a sidecar is saved under this key.
    pub fn exists(&self) -> bool {
        self.file().exists()
    }

    fn file(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.key))
    }

    /// Reads the document's sidecar. A file changed since it was last opened has a new key, so
    /// the sidecar that names its path is taken over; a moved file keeps its key. A sidecar that
    /// can't be read is set aside, never overwritten. With `None` (the document was read from
    /// standard input) an existing sidecar keeps the path it names, no other sidecar is taken
    /// over, and a new sidecar starts with an empty path.
    pub fn load(&self, path: Option<&Path>) -> (Sidecar, Option<String>) {
        let mut warning = None;
        match read_sidecar(&self.file()) {
            Ok(Some(sidecar)) => return (Sidecar { path: path.map_or(sidecar.path, |p| p.display().to_string()), ..sidecar }, None),
            Ok(None) => {}
            Err(e) => {
                let aside = self.file().with_extension("json.bad");
                let _ = std::fs::rename(self.file(), &aside);
                warning = Some(format!("couldn't read saved data ({e}); kept it as {}", aside.display()));
            }
        }
        let fresh = |path: Option<&Path>| Sidecar { path: path.map_or_else(String::new, |p| p.display().to_string()), ..Default::default() };
        let sidecar = path.map_or_else(|| fresh(None), |p| self.adopt(p).unwrap_or_else(|| fresh(Some(p))));
        (sidecar, warning)
    }

    /// Takes over the sidecar of an earlier version of the file at `path`.
    fn adopt(&self, path: &Path) -> Option<Sidecar> {
        let wanted = path.display().to_string();
        let entries = std::fs::read_dir(&self.dir).ok()?;
        for entry in entries.flatten() {
            let file = entry.path();
            if file.extension().is_none_or(|e| e != "json") || file == self.file() {
                continue;
            }
            if let Ok(Some(sidecar)) = read_sidecar(&file).map(|s| s.filter(|s| s.path == wanted)) {
                let _ = std::fs::remove_file(&file);
                return Some(sidecar);
            }
        }
        None
    }

    /// Writes the sidecar through a temporary file, so a crash can't leave half of one.
    pub fn save(&self, sidecar: &Sidecar) -> Result<(), String> {
        // What was typed into a form is personal: for the user alone.
        let mut dir = std::fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        if !self.dir.exists() {
            std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        }
        dir.create(&self.dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(sidecar).map_err(|e| e.to_string())?;
        let temporary = self.file().with_extension("json.tmp");
        // One left by a crash keeps its mode if it is written in place: start from none.
        let _ = std::fs::remove_file(&temporary);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(&temporary)
            .and_then(|mut f| {
                std::io::Write::write_all(&mut f, text.as_bytes())?;
                f.sync_all()
            })
            .map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, self.file()).map_err(|e| e.to_string())
    }

    /// The same store under another key.
    pub fn rekeyed(&self, key: String) -> Self {
        Self { dir: self.dir.clone(), key }
    }

    /// Moves the sidecar to the key of the file's new contents. Contents that came back the same
    /// keep their key, and so must keep their file.
    pub fn moved_to(self, key: String, sidecar: &Sidecar) -> Result<Self, String> {
        if key == self.key {
            return Ok(self);
        }
        let moved = self.rekeyed(key);
        moved.save(sidecar)?;
        let _ = std::fs::remove_file(self.file());
        Ok(moved)
    }
}

fn read_sidecar(file: &Path) -> Result<Option<Sidecar>, String> {
    match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str(&text).map(Some).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// How many documents the recent list keeps.
pub const RECENT_MAX: usize = 10;

/// The recent documents that still exist, newest first. Missing ones are hidden, not forgotten:
/// a file on a drive that is not mounted comes back with it.
pub fn recent_documents() -> Vec<PathBuf> {
    recent_documents_in(&data_dir())
}

/// The document opened last, for starting with no file named: the newest entry, if it still
/// exists. When it doesn't, nothing is, and the blank page lists the older ones.
pub fn last_document() -> Option<PathBuf> {
    last_document_in(&data_dir())
}

fn last_document_in(dir: &Path) -> Option<PathBuf> {
    load_recent(dir).into_iter().next().filter(|p| p.exists())
}

/// Puts `path` at the top of the recent list, as the file system names it, so that one file is one entry.
pub fn remember_document(path: &Path) {
    let path = std::fs::canonicalize(path).map_or_else(|_| path.to_owned(), crate::strip_verbatim);
    remember_document_in(&data_dir(), &path);
}

fn recent_file(dir: &Path) -> PathBuf {
    dir.join("recent")
}

/// The whole list, one path per line. Without a `recent` file, or with an empty one, it starts
/// from the single path of the older `last` file.
fn load_recent(dir: &Path) -> Vec<PathBuf> {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).map(|t| parse_recent(&t)).unwrap_or_default();
    let mut list = read("recent");
    if list.is_empty() {
        return read("last");
    }
    // An older build writes only `last`: when it names another document, and was written no
    // earlier than `recent`, it was opened since.
    if let Some(raw) = read("last").into_iter().next() {
        let last = std::fs::canonicalize(&raw).map_or(raw, crate::strip_verbatim);
        if list.first() != Some(&last) && !last_is_older(dir) {
            list = pushed(list, &last);
        }
    }
    list
}

/// Whether `last` is known to be older than `recent`.
fn last_is_older(dir: &Path) -> bool {
    let modified = |name: &str| std::fs::metadata(dir.join(name)).and_then(|m| m.modified()).ok();
    matches!((modified("last"), modified("recent")), (Some(last), Some(recent)) if last < recent)
}

fn recent_documents_in(dir: &Path) -> Vec<PathBuf> {
    load_recent(dir).into_iter().filter(|p| p.exists()).collect()
}

/// Writes `recent`, and `last` for the builds that only read that. Both are readable by this user
/// alone, as they name personal documents.
fn remember_document_in(dir: &Path, path: &Path) {
    let list = pushed(load_recent(dir), path);
    if !create_private_dir(dir) {
        return;
    }
    // `last` first: if the second write fails, `last` is the newer, which is read as such.
    let newest = render_recent(&list[..1]);
    if !newest.is_empty() {
        let _ = crate::export::write_atomic(&dir.join("last"), newest.as_bytes(), true, Some(0o600));
    }
    let _ = crate::export::write_atomic(&recent_file(dir), render_recent(&list).as_bytes(), true, Some(0o600));
}

/// Makes the data folder, readable by this user alone, and says whether it is there.
fn create_private_dir(dir: &Path) -> bool {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir).is_ok()
}

/// The window as a first frame saw it, so that the next launch can render for it before its own window is there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    /// The content's size in points.
    pub size: [f32; 2],
    pub pixels_per_point: f32,
}

/// The most that is believed of a saved window: a side in points, and the pixels per point.
const MAX_WINDOW_SIDE: f32 = 16384.0;
const MAX_PIXELS_PER_POINT: f32 = 16.0;

impl Window {
    /// Whether these can be the measures of a real window.
    fn plausible(&self) -> bool {
        let within = |v: f32, most: f32| v > 0.0 && v <= most;
        self.size.iter().all(|&side| within(side, MAX_WINDOW_SIDE)) && within(self.pixels_per_point, MAX_PIXELS_PER_POINT)
    }
}

/// The window saved in `window` in the data folder. A missing, unreadable or absurd file is none.
pub fn load_window(dir: &Path) -> Option<Window> {
    let text = std::fs::read_to_string(dir.join("window")).ok()?;
    let mut numbers = text.split_whitespace().map(str::parse::<f32>);
    let mut next = || numbers.next()?.ok();
    let window = Window { size: [next()?, next()?], pixels_per_point: next()? };
    window.plausible().then_some(window)
}

/// Saves `window`, unless it is what is saved already.
pub fn remember_window(dir: &Path, window: Window) {
    if window.plausible() && load_window(dir) != Some(window) && create_private_dir(dir) {
        let text = format!("{} {} {}\n", window.size[0], window.size[1], window.pixels_per_point);
        let _ = crate::export::write_atomic(&dir.join("window"), text.as_bytes(), true, Some(0o600));
    }
}

/// The searches typed in the bars, from `search_history` in the data folder shared by all documents.
/// A missing or unreadable file is an empty history.
pub fn load_search_history() -> crate::history::History {
    load_search_history_in(&data_dir())
}

fn load_search_history_in(dir: &Path) -> crate::history::History {
    std::fs::read_to_string(dir.join("search_history")).map(|t| crate::history::History::parse(&t)).unwrap_or_default()
}

/// Adds a search to what the file holds now, not to what this window loaded, so that the searches
/// of two windows are both kept, and returns the result.
pub fn remember_search(text: &str) -> crate::history::History {
    remember_search_in(&data_dir(), text)
}

fn remember_search_in(dir: &Path, text: &str) -> crate::history::History {
    let mut history = load_search_history_in(dir);
    history.push(text);
    save_search_history_in(dir, &history);
    history
}

fn save_search_history_in(dir: &Path, history: &crate::history::History) {
    if create_private_dir(dir) {
        let _ = crate::export::write_atomic(&dir.join("search_history"), history.render().as_bytes(), true, Some(0o600));
    }
}

fn parse_recent(text: &str) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let path = PathBuf::from(line);
        if !list.contains(&path) {
            list.push(path);
        }
    }
    list.truncate(RECENT_MAX);
    list
}

/// One path per line. A path that is not valid UTF-8, or has a line break in it, can't be written
/// as a line and is left out.
fn render_recent(list: &[PathBuf]) -> String {
    list.iter().filter_map(|p| p.to_str()).filter(|p| !p.contains(['\n', '\r'])).map(|p| format!("{p}\n")).collect()
}

/// `list` with `path` first, once, and no more than `RECENT_MAX` long.
fn pushed(mut list: Vec<PathBuf>, path: &Path) -> Vec<PathBuf> {
    list.retain(|p| p != path);
    list.insert(0, path.to_owned());
    list.truncate(RECENT_MAX);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_page_offset_is_0_and_does_not_stop_the_sidecar_loading() {
        for text in ["-3", "\"x\"", "1.5", "null", "[1]"] {
            let side: Sidecar = serde_json::from_str(&format!(r#"{{"zoom":2.0,"label_offset":{text}}}"#)).unwrap();
            assert_eq!((side.label_offset, side.zoom), (0, Some(2.0)), "{text}");
        }
        assert_eq!(serde_json::from_str::<Sidecar>(r#"{"label_offset":32}"#).unwrap().label_offset, 32);
    }

    fn helvetica(text: &str) -> f32 {
        fitted_width(text, 12.0, 0.0)
    }

    #[test]
    fn wrapped_lines_fit_and_hold_the_words_of_the_text() {
        let text = "The quick brown fox jumps over the lazy dog";
        for width in [30.0, 60.0, 100.0, 200.0] {
            let lines = wrap_lines(text, width, helvetica);
            for line in &lines {
                assert!(helvetica(line) <= width, "{line:?} at {width}");
            }
            // Words are whole unless one is wider than a line.
            if width >= 60.0 {
                assert_eq!(lines.join(" "), text, "at {width}");
            }
        }
        // Wide enough, it stays one line; narrower, it wraps.
        assert_eq!(wrap_lines(text, helvetica(text), helvetica).len(), 1);
        assert!(wrap_lines(text, helvetica(text) - 1.0, helvetica).len() > 1);
    }

    #[test]
    fn a_word_wider_than_a_line_is_broken_by_characters_and_a_narrow_width_still_ends() {
        let lines = wrap_lines("abcdefghijklmnopqrstuvwxyz", 40.0, helvetica);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| helvetica(l) <= 40.0));
        assert_eq!(lines.concat(), "abcdefghijklmnopqrstuvwxyz");
        assert_eq!(wrap_lines("abc", 0.0, helvetica).concat(), "abc");
        assert_eq!(wrap_lines("one\ntwo", 1000.0, helvetica), ["one", "two"]);
    }

    #[test]
    fn text_grows_right_then_shifts_left_and_wraps_only_when_wider_than_the_page() {
        let (page, size) = ([200.0, 300.0], 12.0);
        let layout = |at: [f32; 2], text: &str| text_layout(at, text, size, page, helvetica);
        // Room to grow: it stays put on one line.
        assert_eq!(layout([20.0, 50.0], "Hi"), ([20.0, 50.0], vec!["Hi".to_owned()]));
        // Past the right edge but narrower than the page: one line, moved left by just enough.
        let text = "Hello world, and more";
        let width = helvetica(text);
        assert!(width < page[0] && 150.0 + width > page[0]);
        let (at, lines) = layout([150.0, 50.0], text);
        assert_eq!(lines.len(), 1);
        assert!(at[0] < 150.0 && (at[0] + width - page[0]).abs() < 0.01);
        // Wider than the page: it starts at the left edge and every line fits the page.
        let long = "Hello world, and more and more and more and more words";
        let (at, lines) = layout([150.0, 50.0], long);
        assert!(lines.len() > 1 && at[0] == 0.0);
        assert!(lines.iter().all(|l| helvetica(l) <= page[0] + 0.01));
        // Lines that would pass the bottom move up; too many are pinned to the top.
        assert!(text_origin([10.0, 290.0], 3, 40.0, size, page)[1] + text_height(3, size) <= page[1] + 0.001);
        assert_eq!(text_origin([10.0, 290.0], 100, 40.0, size, page)[1], 0.0);
        assert_eq!(layout([0.0, 290.0], &"word ".repeat(200)).0[1], 0.0);
    }

    #[test]
    fn a_text_clamped_to_the_right_edge_stays_one_line() {
        let (page, size) = ([200.0, 300.0], 12.0);
        for text in ["2026-12-03", "03/12/2026", "Hello there"] {
            let width = helvetica(text);
            // Wrapped at the width it was clamped to, which rounding may leave a hair short of `width`.
            let mut short = width;
            for _ in 0..8 {
                short = short.next_down();
            }
            assert_eq!(wrap_lines(text, short, helvetica).len(), 1, "{text}");
            let (at, lines) = text_layout([page[0] - 1.0, 50.0], text, size, page, helvetica);
            assert_eq!(lines, [text], "{at:?}");
        }
    }

    #[test]
    fn text_pinned_to_the_right_edge_is_drawn_to_end_on_it() {
        let page = 200.0;
        // Helvetica is wider than the interface font: the drawn text is moved right to the edge.
        let shift = right_edge_shift(page - 50.0, 50.0, 46.0, page);
        assert!(shift > 0.0);
        assert!((page - 50.0 + shift + 46.0 - page).abs() < 0.01);
        // Text that stops short of the edge is drawn where it is.
        assert_eq!(right_edge_shift(20.0, 50.0, 46.0, page), 0.0);
        // Drawn wider than fitted (the interface font is wider): no shift, never negative.
        assert_eq!(right_edge_shift(150.0, 50.0, 55.0, 200.0), 0.0);
    }

    #[test]
    fn text_layout_at_the_edges_keeps_every_line_on_the_page() {
        let (page, size) = ([200.0, 300.0], 12.0);
        // Empty text has no width to slide for: it stays where it was put.
        assert_eq!(text_layout([199.0, 50.0], "", size, page, helvetica).0, [199.0, 50.0]);
        // Lines the user broke slide as a block so the widest ends on the edge.
        let (at, lines) = text_layout([199.0, 50.0], "ab\nabcdef", size, page, helvetica);
        assert_eq!(lines.len(), 2);
        assert!((at[0] + helvetica("abcdef") - page[0]).abs() < 0.01);
        // Wrapped text starts at the left edge, and its box fits the page at the bottom too.
        let (at, lines) = text_layout([150.0, 290.0], &"word ".repeat(40), size, page, helvetica);
        assert!(lines.len() > 1 && at[0] == 0.0);
        assert!(at[1] >= 0.0 && at[1] + text_height(lines.len(), size) <= page[1] + 0.001);
        // Near the bottom-right corner a single line moves up and left, never off the page.
        let (at, _) = text_layout([199.0, 299.0], "Hi", size, page, helvetica);
        assert!(at[0] + helvetica("Hi") <= page[0] + 0.01 && at[1] + text_height(1, size) <= page[1] + 0.001);
    }

    #[test]
    fn text_put_at_the_right_edge_ends_at_it_and_slides_left_as_it_grows() {
        let (page, size) = ([200.0, 300.0], 12.0);
        let mut last_start = f32::MAX;
        for text in ["a", "ab", "abc d", "abc def ghi"] {
            let (at, lines) = text_layout([page[0] - 1.0, 50.0], text, size, page, helvetica);
            assert_eq!(lines.len(), 1);
            assert!((at[0] + helvetica(text) - page[0]).abs() < 0.01, "{text}: {at:?}");
            assert!(at[0] < last_start);
            last_start = at[0];
        }
    }

    #[test]
    fn a_text_saved_before_wrapping_loads_as_one_line_and_its_bounds_cover_all_lines() {
        let old = r#"{"kind":"text","id":1,"page":0,"at":[1.0,2.0],"size":12.0,"text":"hi"}"#;
        let Ok(Annotation::Text { text, lines, .. }) = serde_json::from_str::<Annotation>(old) else { panic!("not a text") };
        assert!(lines.is_empty());
        assert_eq!(text_lines(&text, &lines), ["hi"]);
        let one = Annotation::Text { id: 1, page: 0, at: [0.0, 0.0], size: 12.0, text: "a b".to_owned(), lines: vec![] };
        let two =
            Annotation::Text { id: 1, page: 0, at: [0.0, 0.0], size: 12.0, text: "a b".to_owned(), lines: vec!["a".to_owned(), "b".to_owned()] };
        assert!(two.bounds()[3] > one.bounds()[3]);
        assert!(two.bounds()[2] < one.bounds()[2]);
    }

    #[test]
    fn a_marks_ink_reaches_its_clamp_box_and_lies_around_its_centre() {
        for mark in [MarkKind::Check, MarkKind::Cross, MarkKind::Dot, MarkKind::Line] {
            let ink = mark_ink(mark, 20.0);
            assert!(ink[0] < 0.0 && ink[2] > 0.0 && ink[1] < 0.0 && ink[3] > 0.0, "{mark:?}");
            let page = [100.0, 100.0];
            let at = crate::hint::keep_inside([500.0, 500.0], ink, page);
            assert!((at[0] + ink[2] - page[0]).abs() < 0.001 && (at[1] + ink[3] - page[1]).abs() < 0.001, "{mark:?}");
        }
        // The dot's circle is smaller than its box, so it may sit closer to the edge than its box.
        assert!(mark_ink(MarkKind::Dot, 20.0)[2] < mark_rect(MarkKind::Dot, [0.0, 0.0], 20.0)[2]);
    }

    #[test]
    fn a_note_icon_shows_inside_its_box_and_a_clamped_note_reaches_the_page_edge() {
        let ink = note_ink([0.0, 0.0], NOTE_SIDE);
        assert!(ink[0] >= 0.0 && ink[1] >= 0.0 && ink[2] <= NOTE_SIDE && ink[3] <= NOTE_SIDE);
        // Clamped by the ink, a note pushed right and down shows right up to the edges.
        let page = [100.0, 100.0];
        let half = NOTE_SIDE / 2.0;
        let extent = [ink[0] - half, ink[1] - half, ink[2] - half, ink[3] - half];
        let at = crate::hint::keep_inside([500.0, 500.0], extent, page);
        let shown = note_ink([at[0] - half, at[1] - half], NOTE_SIDE);
        assert!((shown[2] - page[0]).abs() < 0.001 && (shown[3] - page[1]).abs() < 0.001);
    }

    fn commented(id: u64, rects: Vec<[f32; 4]>) -> Annotation {
        Annotation::Highlight {
            id,
            page: 2,
            rects,
            color: [1, 2, 3],
            text: "w".to_owned(),
            comment: "why".to_owned(),
            style: HighlightStyle::Highlight,
        }
    }

    #[test]
    fn comment_icons_stay_on_the_page_do_not_overlap_and_take_the_nearer_margin() {
        // Tall enough for a whole column of icons.
        let (page, side) = ([200.0, 200.0], NOTE_SIDE);
        let mut marks = vec![commented(1, vec![[10.0, 0.0, 60.0, 8.0]]), highlight(9)];
        // Many on the same line and side, some at the very top and bottom, and one on the right.
        marks.extend((2..8).map(|id| commented(id, vec![[20.0, 40.0, 70.0, 48.0]])));
        marks.push(commented(20, vec![[120.0, 195.0, 190.0, 210.0]]));
        marks.push(commented(21, vec![[120.0, -5.0, 190.0, 3.0]]));
        let icons = comment_icons(&marks, 2, page, side);
        assert_eq!(icons.len(), 9, "only the commented ones");
        for (_, [x, y]) in &icons {
            assert!(*x >= 0.0 && *y >= 0.0 && x + side <= page[0] && y + side <= page[1], "{x} {y}");
        }
        for (i, (_, a)) in icons.iter().enumerate() {
            for (_, b) in &icons[i + 1..] {
                assert!((a[0] - b[0]).abs() >= side - 0.01 || (a[1] - b[1]).abs() >= side - 0.01, "{a:?} {b:?}");
            }
        }
        let at = |id: u64| icons.iter().find(|(i, _)| *i == id).unwrap().1;
        assert!(at(1)[0] < page[0] / 2.0 && at(20)[0] > page[0] / 2.0);
        assert!((note_ink(at(2), side)[3] - 48.0).abs() < 0.01, "the first ends where its line does");
        assert!(comment_icons(&marks, 1, page, side).is_empty(), "none for another page");
    }

    #[test]
    fn comment_icons_stack_below_each_other_and_keep_clear_of_notes() {
        let page = [200.0, 100.0];
        let stacked: Vec<_> = (1..4).map(|id| commented(id, vec![[10.0, 20.0, 60.0, 28.0]])).collect();
        let icons = comment_icons(&stacked, 2, page, NOTE_SIDE);
        // Each is exactly one icon below the last, so none is lost to rounding.
        assert!(icons.windows(2).all(|w| w[1].1[1] >= w[0].1[1] + NOTE_SIDE - 0.01));
        let note = Annotation::Note { id: 9, page: 2, at: [3.0, 20.0], color: [0; 3], text: String::new() };
        let mut marks = vec![note];
        marks.push(commented(1, vec![[10.0, 20.0, 60.0, 28.0]]));
        for side in [NOTE_SIDE / 2.0, NOTE_SIDE, NOTE_SIDE * 1.5] {
            let icon = comment_icons(&marks, 2, page, side)[0].1;
            assert!(icon[1] >= 20.0 + side - 0.01, "below the note, not over it: {icon:?}");
        }
    }

    #[test]
    fn a_highlight_in_the_middle_of_the_page_gets_its_icon_on_the_right() {
        let icons = comment_icons(&[commented(1, vec![[90.0, 10.0, 110.0, 20.0]])], 2, [200.0, 100.0], NOTE_SIDE);
        assert!(icons[0].1[0] > 100.0);
    }

    #[test]
    fn a_note_near_the_edge_shows_whole_at_any_size_and_elsewhere_where_it_was_put() {
        let page = [200.0, 100.0];
        for side in [NOTE_SIDE / 2.0, NOTE_SIDE, NOTE_SIDE * 3.0] {
            let ink = note_ink(note_corner([195.0, 95.0], side, page), side);
            assert!(ink[0] >= 0.0 && ink[1] >= 0.0 && ink[2] <= page[0] + 0.01 && ink[3] <= page[1] + 0.01, "{side}: {ink:?}");
            assert_eq!(note_corner([30.0, 20.0], side, page), [30.0, 20.0]);
        }
    }

    #[test]
    fn a_smaller_note_icon_has_its_ink_inside_its_own_box() {
        let big = note_ink([0.0, 0.0], NOTE_SIDE);
        let side = NOTE_SIDE / 2.0;
        let small = note_ink([0.0, 0.0], side);
        assert!(small[0] >= 0.0 && small[1] >= 0.0 && small[2] <= side && small[3] <= side);
        assert!(small[2] - small[0] < big[2] - big[0]);
    }

    /// A scratch directory removed at the end of the test.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("yavcpdf-test-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(crate::strip_verbatim(std::fs::canonicalize(&dir).unwrap()))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_document_from_standard_input_keeps_its_state_and_takes_no_path() {
        let dir = Scratch::new("stdin-sidecar");
        let store = Store::new(dir.0.clone(), "content".to_owned());
        // New: no path, and not another document's sidecar.
        let other = Store::new(dir.0.clone(), "other".to_owned());
        other.save(&Sidecar { path: "/a.pdf".into(), zoom: Some(3.0), ..Default::default() }).unwrap();
        let (fresh, _) = store.load(None);
        assert!(fresh.path.is_empty());
        assert_eq!(fresh.zoom, None, "no other sidecar is adopted");
        assert!(other.exists(), "and it is left where it was");
        // Piped again: the saved state comes back.
        store.save(&Sidecar { zoom: Some(2.0), ..fresh }).unwrap();
        let (again, _) = store.load(None);
        assert_eq!(again.zoom, Some(2.0));
        assert!(again.path.is_empty());
        // The same content opened as a file gets that path, and keeps the state.
        let (named, _) = store.load(Some(Path::new("/b.pdf")));
        assert_eq!(named.path, "/b.pdf");
        assert_eq!(named.zoom, Some(2.0));
        // A sidecar that has a path keeps it when the content is piped.
        store.save(&named).unwrap();
        assert_eq!(store.load(None).0.path, "/b.pdf");
    }

    #[test]
    fn a_search_is_added_to_the_file_as_it_is_now() {
        let scratch = Scratch::new("search-merge");
        remember_search_in(&scratch.0, "from the first window");
        // A second window loaded the file before that, and knows nothing of it.
        let merged = remember_search_in(&scratch.0, "from the second");
        assert_eq!(merged.render(), "from the first window\nfrom the second\n");
        assert_eq!(load_search_history_in(&scratch.0), merged);
    }

    #[test]
    fn search_history_round_trips_and_a_missing_file_is_empty() {
        let scratch = Scratch::new("search-history");
        assert_eq!(load_search_history_in(&scratch.0), crate::history::History::default());
        let mut history = crate::history::History::default();
        history.push("one");
        history.push("two");
        save_search_history_in(&scratch.0, &history);
        assert_eq!(load_search_history_in(&scratch.0), history);
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_pushed_path_goes_first_without_a_duplicate() {
        let list = pushed(paths(&["/a", "/b", "/c"]), Path::new("/b"));
        assert_eq!(list, paths(&["/b", "/a", "/c"]));
        assert_eq!(pushed(Vec::new(), Path::new("/a")), paths(&["/a"]));
    }

    #[test]
    fn the_list_keeps_the_newest_few() {
        let mut list = Vec::new();
        for i in 0..RECENT_MAX + 3 {
            list = pushed(list, Path::new(&format!("/{i}")));
        }
        assert_eq!(list.len(), RECENT_MAX);
        assert_eq!(list[0], PathBuf::from(format!("/{}", RECENT_MAX + 2)));
        assert_eq!(list[RECENT_MAX - 1], PathBuf::from("/3"));
    }

    #[test]
    fn the_list_round_trips_through_its_file_newest_first() {
        let scratch = Scratch::new("recent-trip");
        let (a, b) = (scratch.0.join("a.pdf"), scratch.0.join("b.pdf"));
        std::fs::write(&a, "").unwrap();
        std::fs::write(&b, "").unwrap();
        remember_document_in(&scratch.0, &a);
        remember_document_in(&scratch.0, &b);
        remember_document_in(&scratch.0, &a);
        assert_eq!(recent_documents_in(&scratch.0), vec![a.clone(), b]);
        let leftovers =
            std::fs::read_dir(&scratch.0).unwrap().filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().ends_with(".tmp")).count();
        assert_eq!(leftovers, 0);
        // `last` follows, for the builds that only read it.
        assert_eq!(std::fs::read_to_string(scratch.0.join("last")).unwrap().trim(), a.to_str().unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for name in ["recent", "last"] {
                assert_eq!(std::fs::metadata(scratch.0.join(name)).unwrap().permissions().mode() & 0o077, 0, "{name}");
            }
        }
    }

    #[test]
    fn a_list_starts_from_the_older_last_file() {
        let scratch = Scratch::new("recent-migrate");
        let old = scratch.0.join("old.pdf");
        std::fs::write(&old, "").unwrap();
        std::fs::write(scratch.0.join("last"), old.to_str().unwrap()).unwrap();
        assert_eq!(recent_documents_in(&scratch.0), vec![old.clone()]);
        let new = scratch.0.join("new.pdf");
        std::fs::write(&new, "").unwrap();
        remember_document_in(&scratch.0, &new);
        assert_eq!(recent_documents_in(&scratch.0), vec![new, old]);
    }

    #[test]
    fn the_last_document_is_the_newest_entry_even_when_it_is_gone() {
        let scratch = Scratch::new("recent-last-gone");
        let (here, gone) = (scratch.0.join("here.pdf"), scratch.0.join("gone.pdf"));
        std::fs::write(&here, "").unwrap();
        remember_document_in(&scratch.0, &here);
        assert_eq!(last_document_in(&scratch.0), Some(here.clone()));
        remember_document_in(&scratch.0, &gone);
        assert_eq!(last_document_in(&scratch.0), None);
        assert_eq!(recent_documents_in(&scratch.0), vec![here]);
    }

    #[test]
    fn missing_files_are_hidden_but_kept() {
        let scratch = Scratch::new("recent-missing");
        let (here, gone) = (scratch.0.join("here.pdf"), scratch.0.join("gone.pdf"));
        std::fs::write(&here, "").unwrap();
        remember_document_in(&scratch.0, &gone);
        remember_document_in(&scratch.0, &here);
        assert_eq!(recent_documents_in(&scratch.0), vec![here.clone()]);
        assert_eq!(load_recent(&scratch.0), vec![here, gone]);
        assert!(recent_documents_in(&scratch.0.join("nowhere")).is_empty());
    }

    #[test]
    fn a_path_that_cannot_be_a_line_is_left_out() {
        assert_eq!(render_recent(&paths(&["/a", "/b\nc", "/d"])), "/a\n/d\n");
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/bad\xff"));
            assert_eq!(render_recent(&[odd, PathBuf::from("/ok")]), "/ok\n");
        }
        assert_eq!(parse_recent("/a\n\n /b \n/a\n"), paths(&["/a", " /b "]));
    }

    #[test]
    fn parse_recent_handles_crlf_and_a_trailing_newline() {
        assert_eq!(parse_recent("/a\r\n/b\r\n"), paths(&["/a", "/b"]));
        assert_eq!(parse_recent("/a\n/b\n"), parse_recent("/a\n/b"));
        assert_eq!(parse_recent("/a\r/b"), paths(&["/a\r/b"]).into_iter().map(|_| PathBuf::from("/a\r/b")).collect::<Vec<_>>());
        assert!(parse_recent("").is_empty());
        assert!(parse_recent("\n\r\n  \n").is_empty());
    }

    #[test]
    fn parse_recent_keeps_only_the_first_ten_and_the_first_of_each_path() {
        let text: String = (0..15).map(|i| format!("/{i}\n/0\n")).collect();
        let list = parse_recent(&text);
        assert_eq!(list.len(), RECENT_MAX);
        assert_eq!(list[0], PathBuf::from("/0"));
        assert_eq!(list[9], PathBuf::from("/9"));
    }

    #[test]
    fn render_then_parse_round_trips_and_ends_in_a_newline() {
        let list = paths(&["/a b/c.pdf", "/ünï/x.pdf", "/ spaced"]);
        let text = render_recent(&list);
        assert!(text.ends_with('\n'));
        assert_eq!(parse_recent(&text), list);
        assert_eq!(render_recent(&[]), "");
    }

    #[test]
    fn a_path_with_edge_spaces_survives_the_round_trip() {
        // Only the line ending is stripped on reading, so blanks at either end of a path are kept.
        let list = paths(&["/a/b.pdf ", " /c.pdf"]);
        assert_eq!(parse_recent(&render_recent(&list)), list);
    }

    #[test]
    fn pushing_an_existing_path_from_the_middle_or_the_end_moves_it_to_the_top() {
        let all: Vec<String> = (0..RECENT_MAX).map(|i| format!("/{i}")).collect();
        let list: Vec<PathBuf> = all.iter().map(PathBuf::from).collect();
        let moved = pushed(list.clone(), Path::new("/5"));
        assert_eq!(moved.len(), RECENT_MAX);
        assert_eq!(moved[0], PathBuf::from("/5"));
        assert_eq!(moved.iter().filter(|p| **p == Path::new("/5")).count(), 1);
        assert_eq!(&moved[1..6], &list[0..5]);
        assert_eq!(&moved[6..], &list[6..]);
        let last = pushed(list.clone(), Path::new("/9"));
        assert_eq!(last.len(), RECENT_MAX);
        assert_eq!(last[0], PathBuf::from("/9"));
        assert_eq!(&last[1..], &list[..9]);
        assert_eq!(pushed(list.clone(), Path::new("/0")), list);
    }

    #[test]
    fn hiding_missing_files_keeps_the_order_of_the_rest() {
        let scratch = Scratch::new("recent-order");
        let mut kept = Vec::new();
        for i in 0..6 {
            let p = scratch.0.join(format!("{i}.pdf"));
            if i % 2 == 0 {
                std::fs::write(&p, "").unwrap();
                kept.push(p.clone());
            }
            remember_document_in(&scratch.0, &p);
        }
        kept.reverse();
        assert_eq!(recent_documents_in(&scratch.0), kept);
        assert_eq!(load_recent(&scratch.0).len(), 6);
    }

    #[test]
    fn a_recent_file_with_crlf_and_a_trailing_newline_is_read() {
        let scratch = Scratch::new("recent-crlf");
        let (a, b) = (scratch.0.join("a.pdf"), scratch.0.join("b.pdf"));
        std::fs::write(&a, "").unwrap();
        std::fs::write(&b, "").unwrap();
        let text = format!("{}\r\n{}\r\n", a.display(), b.display());
        std::fs::write(scratch.0.join("recent"), text).unwrap();
        assert_eq!(recent_documents_in(&scratch.0), vec![a.clone(), b.clone()]);
        remember_document_in(&scratch.0, &b);
        assert_eq!(recent_documents_in(&scratch.0), vec![b, a]);
    }

    #[test]
    fn a_very_long_path_is_stored_and_read_back() {
        let scratch = Scratch::new("recent-long");
        let long = PathBuf::from(format!("/{}", "x".repeat(100_000)));
        remember_document_in(&scratch.0, &long);
        assert_eq!(load_recent(&scratch.0), vec![long.clone()]);
        // It doesn't exist, so it is hidden rather than an error.
        assert!(recent_documents_in(&scratch.0).is_empty());
        remember_document_in(&scratch.0, Path::new("/short"));
        assert_eq!(load_recent(&scratch.0), vec![PathBuf::from("/short"), long]);
    }

    #[test]
    fn an_empty_recent_file_falls_back_to_last_but_a_filled_one_wins() {
        let scratch = Scratch::new("recent-empty-wins");
        let old = scratch.0.join("old.pdf");
        std::fs::write(&old, "").unwrap();
        std::fs::write(scratch.0.join("last"), old.to_str().unwrap()).unwrap();
        set_age(&scratch.0.join("last"), 100);
        std::fs::write(scratch.0.join("recent"), "").unwrap();
        assert_eq!(recent_documents_in(&scratch.0), vec![old.clone()]);
        let new = scratch.0.join("new.pdf");
        std::fs::write(&new, "").unwrap();
        std::fs::write(scratch.0.join("recent"), format!("{}\n", new.display())).unwrap();
        assert_eq!(recent_documents_in(&scratch.0), vec![new]);
    }

    fn touch(path: &Path) -> PathBuf {
        std::fs::write(path, "").unwrap();
        path.to_owned()
    }

    fn set_age(path: &Path, ago: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(ago)).unwrap();
    }

    fn write_lists(dir: &Path, recent: &[PathBuf], last: &Path) {
        std::fs::write(dir.join("recent"), render_recent(recent)).unwrap();
        std::fs::write(dir.join("last"), last.to_str().unwrap()).unwrap();
    }

    #[test]
    fn a_different_last_is_promoted() {
        let scratch = Scratch::new("recent-promote");
        let (a, b) = (touch(&scratch.0.join("a.pdf")), touch(&scratch.0.join("b.pdf")));
        write_lists(&scratch.0, std::slice::from_ref(&a), &b);
        assert_eq!(load_recent(&scratch.0), vec![b, a]);
    }

    #[test]
    fn a_last_equal_to_the_newest_changes_nothing() {
        let scratch = Scratch::new("recent-same");
        let (a, b) = (touch(&scratch.0.join("a.pdf")), touch(&scratch.0.join("b.pdf")));
        write_lists(&scratch.0, &[a.clone(), b.clone()], &a);
        assert_eq!(load_recent(&scratch.0), vec![a, b]);
    }

    #[test]
    fn a_last_deeper_in_the_list_moves_up_once() {
        let scratch = Scratch::new("recent-deeper");
        let (a, b, c) = (touch(&scratch.0.join("a.pdf")), touch(&scratch.0.join("b.pdf")), touch(&scratch.0.join("c.pdf")));
        write_lists(&scratch.0, &[a.clone(), b.clone(), c.clone()], &c);
        assert_eq!(load_recent(&scratch.0), vec![c, a, b]);
    }

    #[test]
    fn an_older_last_is_not_promoted() {
        let scratch = Scratch::new("recent-stale");
        let (a, b) = (touch(&scratch.0.join("a.pdf")), touch(&scratch.0.join("b.pdf")));
        write_lists(&scratch.0, std::slice::from_ref(&a), &b);
        set_age(&scratch.0.join("last"), 100);
        assert_eq!(load_recent(&scratch.0), vec![a]);
    }

    #[test]
    fn a_promoted_last_keeps_the_cap() {
        let scratch = Scratch::new("recent-cap");
        let list: Vec<PathBuf> = (0..RECENT_MAX).map(|i| touch(&scratch.0.join(format!("{i}.pdf")))).collect();
        let extra = touch(&scratch.0.join("extra.pdf"));
        write_lists(&scratch.0, &list, &extra);
        let loaded = load_recent(&scratch.0);
        assert_eq!(loaded.len(), RECENT_MAX);
        assert_eq!(loaded[0], extra);
        assert_eq!(&loaded[1..], &list[..RECENT_MAX - 1]);
    }

    #[cfg(unix)]
    #[test]
    fn a_new_data_dir_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::new("recent-mode");
        let dir = scratch.0.join("data");
        remember_document_in(&dir, &touch(&scratch.0.join("a.pdf")));
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_last_file_with_a_trailing_newline_or_crlf_migrates() {
        let scratch = Scratch::new("recent-last-nl");
        let old = scratch.0.join("old.pdf");
        std::fs::write(&old, "").unwrap();
        std::fs::write(scratch.0.join("last"), format!("{}\r\n", old.display())).unwrap();
        assert_eq!(recent_documents_in(&scratch.0), vec![old]);
    }

    fn highlight(id: u64) -> Annotation {
        Annotation::Highlight {
            id,
            page: 2,
            rects: vec![[10.0, 10.0, 50.0, 20.0]],
            color: [1, 2, 3],
            text: "words".to_owned(),
            comment: String::new(),
            style: HighlightStyle::Highlight,
        }
    }

    #[test]
    fn a_sidecar_round_trips() {
        let scratch = Scratch::new("round-trip");
        let store = Store::new(scratch.0.clone(), "key".to_owned());
        let anchor = Anchor { page: 1, y: 2.0, x: 3.0 };
        let mut sidecar = Sidecar { anchor: Some(anchor), zoom: Some(1.5), label_offset: 32, ..Default::default() };
        sidecar.marks.insert('a', anchor);
        sidecar.portals.push(Portal { id: 1, source: anchor, target: anchor, target_rect: Some([1.0, 2.0, 30.0, 40.0]) });
        sidecar.annotations.push(highlight(2));
        sidecar.annotations.push(Annotation::Stroke { id: 3, page: 0, points: vec![[1.0, 1.0]], color: [0, 0, 0], width: 2.0 });
        store.save(&sidecar).unwrap();
        let (loaded, warning) = store.load(Some(Path::new("/doc.pdf")));
        assert!(warning.is_none());
        assert_eq!(loaded, Sidecar { path: "/doc.pdf".to_owned(), ..sidecar });
    }

    #[test]
    fn a_highlight_saved_without_a_style_loads_as_a_highlight_and_a_style_survives() {
        let old = r#"{"kind":"highlight","id":1,"page":0,"rects":[[1.0,1.0,5.0,5.0]],"color":[1,2,3],"text":"t"}"#;
        let Annotation::Highlight { style, .. } = serde_json::from_str(old).unwrap() else { panic!("a highlight") };
        assert_eq!(style, HighlightStyle::Highlight);
        let Annotation::Highlight { rects, color, text, .. } = highlight(1) else { panic!("a highlight") };
        let struck = Annotation::Highlight { id: 1, page: 2, rects, color, text, comment: String::new(), style: HighlightStyle::StrikeOut };
        assert_eq!(serde_json::from_str::<Annotation>(&serde_json::to_string(&struck).unwrap()).unwrap(), struck);
    }

    #[test]
    fn a_highlight_saved_without_a_comment_loads_and_a_comment_survives_a_save() {
        let old = r#"{"kind":"highlight","id":1,"page":0,"rects":[[1.0,1.0,5.0,5.0]],"color":[1,2,3],"text":"t"}"#;
        let Annotation::Highlight { comment, .. } = serde_json::from_str(old).unwrap() else { panic!("a highlight") };
        assert!(comment.is_empty());
        let Annotation::Highlight { id, page, rects, color, text, style, .. } = highlight(1) else { panic!("a highlight") };
        let said = Annotation::Highlight { id, page, rects, color, text, comment: "why".to_owned(), style };
        assert_eq!(serde_json::from_str::<Annotation>(&serde_json::to_string(&said).unwrap()).unwrap(), said);
        assert!(!serde_json::to_string(&highlight(1)).unwrap().contains("comment"), "none is not written");
    }

    #[test]
    fn a_new_document_starts_empty() {
        let scratch = Scratch::new("new");
        let (sidecar, warning) = Store::new(scratch.0.clone(), "key".to_owned()).load(Some(Path::new("/doc.pdf")));
        assert!(warning.is_none());
        assert_eq!(sidecar.path, "/doc.pdf");
        assert!(sidecar.annotations.is_empty());
    }

    #[test]
    fn an_edited_file_takes_over_the_sidecar_of_its_path() {
        let scratch = Scratch::new("adopt");
        let old = Store::new(scratch.0.clone(), "old".to_owned());
        old.save(&Sidecar { path: "/doc.pdf".to_owned(), annotations: vec![highlight(1)], ..Default::default() }).unwrap();
        let new = Store::new(scratch.0.clone(), "new".to_owned());
        let (sidecar, _) = new.load(Some(Path::new("/doc.pdf")));
        assert_eq!(sidecar.annotations.len(), 1);
        assert!(!scratch.0.join("old.json").exists());
    }

    #[test]
    fn a_reload_with_new_contents_moves_the_sidecar() {
        let scratch = Scratch::new("moved");
        let store = Store::new(scratch.0.clone(), "old".to_owned());
        let sidecar = Sidecar { annotations: vec![highlight(1)], ..Default::default() };
        store.save(&sidecar).unwrap();
        let moved = store.moved_to("new".to_owned(), &sidecar).unwrap();
        assert!(!scratch.0.join("old.json").exists());
        assert_eq!(moved.load(Some(Path::new("/doc.pdf"))).0.annotations.len(), 1);
    }

    #[test]
    fn a_reload_with_the_same_contents_keeps_the_sidecar() {
        let scratch = Scratch::new("same");
        let store = Store::new(scratch.0.clone(), "key".to_owned());
        let sidecar = Sidecar { annotations: vec![highlight(1)], ..Default::default() };
        store.save(&sidecar).unwrap();
        let kept = store.moved_to("key".to_owned(), &sidecar).unwrap();
        assert_eq!(kept.load(Some(Path::new("/doc.pdf"))).0.annotations.len(), 1);
    }

    #[test]
    fn another_files_sidecar_is_left_alone() {
        let scratch = Scratch::new("other");
        let other = Store::new(scratch.0.clone(), "other".to_owned());
        other.save(&Sidecar { path: "/other.pdf".to_owned(), annotations: vec![highlight(1)], ..Default::default() }).unwrap();
        let (sidecar, _) = Store::new(scratch.0.clone(), "new".to_owned()).load(Some(Path::new("/doc.pdf")));
        assert!(sidecar.annotations.is_empty());
        assert!(scratch.0.join("other.json").exists());
    }

    #[test]
    fn a_damaged_sidecar_is_set_aside_with_a_warning() {
        let scratch = Scratch::new("damaged");
        let store = Store::new(scratch.0.clone(), "key".to_owned());
        std::fs::write(scratch.0.join("key.json"), "{ not json").unwrap();
        let (sidecar, warning) = store.load(Some(Path::new("/doc.pdf")));
        assert!(warning.is_some());
        assert!(sidecar.annotations.is_empty());
        assert_eq!(std::fs::read_to_string(scratch.0.join("key.json.bad")).unwrap(), "{ not json");
    }

    #[test]
    fn every_kind_of_annotation_round_trips() {
        let all = [
            Annotation::Note { id: 1, page: 0, at: [1.0, 2.0], color: [1, 2, 3], text: "n".to_owned() },
            Annotation::Text { id: 2, page: 0, at: [1.0, 2.0], size: 12.0, text: "t".to_owned(), lines: vec![] },
            Annotation::Mark { id: 3, page: 0, at: [1.0, 2.0], size: 12.0, mark: MarkKind::Dot },
            Annotation::Signature { id: 4, page: 0, strokes: vec![vec![[1.0, 2.0]]], width: 1.0 },
        ];
        for annotation in all {
            let text = serde_json::to_string(&annotation).unwrap();
            assert_eq!(serde_json::from_str::<Annotation>(&text).unwrap(), annotation);
        }
    }

    #[test]
    fn notes_and_marks_are_hit_inside_their_box() {
        let note = Annotation::Note { id: 1, page: 0, at: [10.0, 10.0], color: [0; 3], text: String::new() };
        assert!(note.hit([20.0, 20.0], 0.0, |l, s| fitted_width(l, s, 0.0)) && !note.hit([40.0, 20.0], 0.0, |l, s| fitted_width(l, s, 0.0)));
        let line = Annotation::Mark { id: 1, page: 0, at: [50.0, 50.0], size: 12.0, mark: MarkKind::Line };
        assert_eq!(line.bounds(), [32.0, 48.0, 68.0, 52.0]);
    }

    #[test]
    fn a_signature_is_scaled_and_placed() {
        let drawn = vec![vec![[10.0, 20.0], [30.0, 30.0]], vec![], vec![[20.0, 25.0]]];
        let normal = normalize_signature(&drawn).unwrap();
        assert_eq!(normal, [vec![[0.0, 0.0], [1.0, 0.5]], vec![[0.5, 0.25]]]);
        let placed = place_signature(&normal, [100.0, 200.0], 150.0);
        assert_eq!(placed[0], [[100.0, 162.5], [250.0, 237.5]]);
    }

    #[test]
    fn nothing_drawn_is_no_signature() {
        assert_eq!(normalize_signature(&[]), None);
        assert_eq!(normalize_signature(&[vec![]]), None);
    }

    #[test]
    fn a_dot_alone_can_be_a_signature_without_dividing_by_nothing() {
        let normal = normalize_signature(&[vec![[5.0, 5.0]]]).unwrap();
        assert_eq!(normal, [vec![[0.0, 0.0]]]);
    }

    #[test]
    fn the_signature_is_kept_for_this_user_alone() {
        let dir = Scratch::new("signature");
        assert_eq!(load_signature(&dir.0), None);
        let strokes = vec![vec![[0.0, 0.0], [1.0, 0.5]]];
        save_signature(&dir.0, &strokes).unwrap();
        assert_eq!(load_signature(&dir.0), Some(strokes));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(signature_file(&dir.0)).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
    }

    #[test]
    fn hits_follow_the_shape() {
        assert!(highlight(1).hit([30.0, 15.0], 0.0, |l, s| fitted_width(l, s, 0.0)));
        assert!(!highlight(1).hit([30.0, 25.0], 0.0, |l, s| fitted_width(l, s, 0.0)));
        assert!(highlight(1).hit([30.0, 25.0], 6.0, |l, s| fitted_width(l, s, 0.0)));
        let line = Annotation::Stroke { id: 1, page: 0, points: vec![[0.0, 0.0], [100.0, 0.0]], color: [0, 0, 0], width: 2.0 };
        assert!(line.hit([50.0, 2.0], 2.0, |l, s| fitted_width(l, s, 0.0)));
        assert!(!line.hit([50.0, 9.0], 2.0, |l, s| fitted_width(l, s, 0.0)));
        let dot = Annotation::Stroke { id: 1, page: 0, points: vec![[5.0, 5.0]], color: [0, 0, 0], width: 2.0 };
        assert!(dot.hit([5.0, 6.0], 0.0, |l, s| fitted_width(l, s, 0.0)));
    }

    #[test]
    fn bounds_cover_the_shape() {
        let line = Annotation::Stroke { id: 1, page: 0, points: vec![[1.0, 9.0], [5.0, 3.0]], color: [0, 0, 0], width: 2.0 };
        assert_eq!(line.bounds(), [1.0, 3.0, 5.0, 9.0]);
    }

    #[test]
    fn the_key_depends_on_the_contents() {
        assert_eq!(content_key(b"a"), content_key(b"a"));
        assert_ne!(content_key(b"a"), content_key(b"b"));
        assert_eq!(content_key(b"a").len(), 32);
    }

    #[test]
    fn the_key_is_the_truncated_sha256() {
        assert_eq!(content_key(b"abc"), "ba7816bf8f01cfea414140de5dae2223");
        assert_eq!(content_key(b""), "e3b0c44298fc1c149afbf4c8996fb924");
    }

    #[test]
    fn an_old_sidecar_without_form_loads() {
        let old = r#"{"path":"/a.pdf","anchor":null,"zoom":1.5,"marks":{},"portals":[],"annotations":[],"next_id":3}"#;
        let side: Sidecar = serde_json::from_str(old).unwrap();
        assert!(side.form.is_empty());
        assert_eq!(side.next_id, 3);
        let minimal: Sidecar = serde_json::from_str("{}").unwrap();
        assert!(minimal.form.is_empty());
    }

    #[test]
    fn an_old_portal_without_a_box_loads_as_a_point() {
        let old = r#"{"id":4,"source":{"page":0,"y":1.0,"x":0.0},"target":{"page":2,"y":5.0,"x":0.0}}"#;
        let portal: Portal = serde_json::from_str(old).unwrap();
        assert_eq!(portal.target_rect, None);
        assert_eq!(portal.target.page, 2);
    }

    fn spot(page: usize) -> Anchor {
        Anchor { page, y: 1.0, x: 0.0 }
    }

    #[test]
    fn bookmarks_survive_a_round_trip() {
        let bookmarks = vec![Bookmark { name: "intro".into(), anchor: spot(1) }, Bookmark { name: "proof".into(), anchor: spot(5) }];
        let side = Sidecar { bookmarks, ..Default::default() };
        let text = serde_json::to_string(&side).unwrap();
        assert_eq!(serde_json::from_str::<Sidecar>(&text).unwrap(), side);
    }

    #[test]
    fn an_old_sidecar_without_bookmarks_loads() {
        let old = r#"{"path":"/a.pdf","anchor":null,"zoom":1.5,"marks":{},"portals":[],"annotations":[],"next_id":3}"#;
        let side: Sidecar = serde_json::from_str(old).unwrap();
        assert!(side.bookmarks.is_empty());
    }

    #[test]
    fn adding_a_bookmark_keeps_document_order_and_a_name_moves() {
        let mut list = Vec::new();
        assert!(!add_bookmark(&mut list, "b", spot(5)));
        assert!(!add_bookmark(&mut list, "a", spot(2)));
        assert!(!add_bookmark(&mut list, "c", Anchor { page: 2, y: 0.5, x: 0.0 }));
        let names = |l: &[Bookmark]| l.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&list), ["c", "a", "b"]);
        assert!(add_bookmark(&mut list, "c", spot(9)));
        assert_eq!(names(&list), ["a", "b", "c"]);
        assert_eq!(list[2].anchor.page, 9);
    }

    #[test]
    fn removing_a_bookmark_and_filtering_them() {
        let mut list = Vec::new();
        for (name, page) in [("Intro", 1), ("Proof of A", 2), ("proof of B", 3)] {
            add_bookmark(&mut list, name, spot(page));
        }
        assert_eq!(bookmark_rows(&list, ""), [0, 1, 2]);
        assert_eq!(bookmark_rows(&list, "PROOF"), [1, 2]);
        assert!(bookmark_rows(&list, "zzz").is_empty());
        assert_eq!(remove_bookmark(&mut list, 1).map(|b| b.name), Some("Proof of A".to_owned()));
        assert_eq!(list.len(), 2);
        assert_eq!(remove_bookmark(&mut list, 5), None);
    }

    fn bm_names(l: &[Bookmark]) -> Vec<String> {
        l.iter().map(|b| b.name.clone()).collect()
    }

    #[test]
    fn bookmark_names_match_without_regard_to_case_and_are_unicode_safe() {
        let mut list = Vec::new();
        add_bookmark(&mut list, "Intro", spot(1));
        assert!(add_bookmark(&mut list, "intro", spot(2)), "a case variant moves the bookmark");
        assert_eq!(bm_names(&list), ["intro"], "the new spelling is stored");
        add_bookmark(&mut list, "héllo wörld", spot(3));
        add_bookmark(&mut list, "🔖 mark", spot(4));
        add_bookmark(&mut list, "日本語", spot(5));
        assert_eq!(list.len(), 4);
        assert!(add_bookmark(&mut list, "HÉLLO WÖRLD", spot(0)));
        assert_eq!(list[0].name, "HÉLLO WÖRLD");
        assert!(add_bookmark(&mut list, "🔖 mark", spot(0)));
        assert_eq!(list.len(), 4);
        assert_eq!(bookmark_rows(&list, "INTRO"), [list.iter().position(|b| b.name == "intro").unwrap()]);
        assert_eq!(bookmark_rows(&list, "日本"), [list.iter().position(|b| b.name == "日本語").unwrap()]);
        assert!(bookmark_rows(&list, "x🔖").is_empty());
        let text = serde_json::to_string(&Sidecar { bookmarks: list.clone(), ..Default::default() }).unwrap();
        assert_eq!(serde_json::from_str::<Sidecar>(&text).unwrap().bookmarks, list);
    }

    #[test]
    fn names_are_normalised_and_capped_at_a_char_boundary() {
        assert_eq!(normalise_bookmark_name("   "), "");
        assert_eq!(
            normalise_bookmark_name(
                "  a 	 b

c   d  "
            ),
            "a b c d"
        );
        let long = "é".repeat(300);
        assert_eq!(normalise_bookmark_name(&long).chars().count(), MAX_BOOKMARK_NAME);
        let spaced = format!("{} x", "a".repeat(MAX_BOOKMARK_NAME - 1));
        assert_eq!(normalise_bookmark_name(&spaced), "a".repeat(MAX_BOOKMARK_NAME - 1));
    }

    #[test]
    fn an_empty_name_is_stored_as_given_by_add_bookmark() {
        // `add_bookmark` does not normalise: `command_bookmark` does that, and refuses an empty name.
        let mut list = Vec::new();
        add_bookmark(&mut list, "   ", spot(1));
        add_bookmark(&mut list, "", spot(2));
        assert_eq!(list.len(), 2);
        assert_eq!(bookmark_rows(&list, " "), [0]);
        assert_eq!(bookmark_rows(&list, ""), [0, 1]);
    }

    #[test]
    fn moving_a_bookmark_earlier_or_later_keeps_the_order() {
        let mut list = Vec::new();
        for (n, p) in [("a", 1), ("b", 2), ("c", 3), ("d", 4)] {
            add_bookmark(&mut list, n, spot(p));
        }
        assert!(add_bookmark(&mut list, "d", spot(0)));
        assert_eq!(bm_names(&list), ["d", "a", "b", "c"]);
        assert!(add_bookmark(&mut list, "d", spot(99)));
        assert_eq!(bm_names(&list), ["a", "b", "c", "d"]);
        assert!(add_bookmark(&mut list, "b", Anchor { page: 2, y: 5.0, x: 3.0 }));
        assert_eq!(bm_names(&list), ["a", "b", "c", "d"]);
        assert_eq!(list[1].anchor.x, 3.0);
        assert_eq!(list.len(), 4);
    }

    #[test]
    fn equal_places_for_two_names_are_both_kept_and_the_sort_is_stable() {
        let mut list = Vec::new();
        add_bookmark(&mut list, "first", spot(3));
        add_bookmark(&mut list, "second", spot(3));
        add_bookmark(&mut list, "third", spot(3));
        assert_eq!(bm_names(&list), ["first", "second", "third"]);
        // Moving one to the same place puts it last among its equals.
        add_bookmark(&mut list, "first", spot(3));
        assert_eq!(bm_names(&list), ["second", "third", "first"]);
    }

    #[test]
    fn a_nan_or_infinite_y_does_not_panic_the_sort() {
        let mut list = Vec::new();
        for (n, y) in [("a", f32::NAN), ("b", 1.0), ("c", f32::INFINITY), ("d", f32::NEG_INFINITY), ("e", -f32::NAN)] {
            add_bookmark(&mut list, n, Anchor { page: 1, y, x: 0.0 });
        }
        assert_eq!(list.len(), 5);
        let finite: Vec<&str> = list.iter().filter(|b| !b.anchor.y.is_nan()).map(|b| b.name.as_str()).collect();
        assert_eq!(finite, ["d", "b", "c"]);
        // NaN cannot come from a sidecar: JSON has no NaN, and null is refused for a number.
        let bad = r#"{"bookmarks":[{"name":"x","anchor":{"page":0,"y":null,"x":0.0}}]}"#;
        assert!(serde_json::from_str::<Sidecar>(bad).is_err());
    }

    #[test]
    fn removing_a_missing_bookmark_changes_nothing() {
        let mut list = Vec::new();
        assert_eq!(remove_bookmark(&mut list, 0), None);
        add_bookmark(&mut list, "a", spot(1));
        assert_eq!(remove_bookmark(&mut list, 1), None);
        assert_eq!(remove_bookmark(&mut list, usize::MAX), None);
        assert_eq!(list.len(), 1);
        assert_eq!(remove_bookmark(&mut list, 0).map(|b| b.name), Some("a".to_owned()));
        assert!(list.is_empty());
    }

    #[test]
    fn a_thousand_bookmarks_sort_and_filter_quickly() {
        let mut list = Vec::new();
        let start = std::time::Instant::now();
        for i in 0..1000usize {
            // Pages in a scrambled order, so each insert re-sorts something out of order.
            add_bookmark(&mut list, &format!("Mark {i} é"), Anchor { page: (i * 7919) % 1000, y: (i % 13) as f32, x: 0.0 });
        }
        assert_eq!(list.len(), 1000);
        assert!(list.windows(2).all(|w| (w[0].anchor.page, w[0].anchor.y) <= (w[1].anchor.page, w[1].anchor.y)));
        assert_eq!(bookmark_rows(&list, "").len(), 1000);
        assert_eq!(bookmark_rows(&list, "MARK 99").len(), 11);
        assert_eq!(bookmark_rows(&list, "É").len(), 1000);
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    }

    #[test]
    fn jumps_survive_a_round_trip() {
        let side = Sidecar { jumps: vec![spot(1), spot(5)], jump_index: 1, ..Default::default() };
        let text = serde_json::to_string(&side).unwrap();
        assert_eq!(serde_json::from_str::<Sidecar>(&text).unwrap(), side);
    }

    #[test]
    fn an_old_sidecar_without_jumps_loads() {
        let old = r#"{"path":"/a.pdf","anchor":null,"zoom":1.5,"marks":{},"portals":[],"annotations":[],"next_id":3}"#;
        let side: Sidecar = serde_json::from_str(old).unwrap();
        assert!(side.jumps.is_empty());
        assert_eq!(side.jump_index, 0);
    }

    #[test]
    fn the_jump_list_keeps_the_newest_and_moves_the_index() {
        let many: Vec<Anchor> = (0..MAX_JUMPS + 10).map(spot).collect();
        let (kept, index) = capped_jumps(&many, MAX_JUMPS + 5);
        assert_eq!(kept.len(), MAX_JUMPS);
        assert_eq!(kept[0].page, 10);
        assert_eq!(index, MAX_JUMPS - 5);
        assert_eq!(capped_jumps(&many, 3).1, 0);
        assert_eq!(capped_jumps(&many[..2], 2), (many[..2].to_vec(), 2));
    }

    #[test]
    fn restoring_jumps_drops_pages_past_the_end() {
        let jumps = [spot(0), spot(9), spot(2), spot(7), spot(3)];
        let (kept, index) = restored_jumps(&jumps, 4, 5);
        assert_eq!(kept.iter().map(|a| a.page).collect::<Vec<_>>(), [0, 2, 3]);
        assert_eq!(index, 2);
        assert_eq!(restored_jumps(&jumps, 99, 100), (jumps.to_vec(), 5));
        assert_eq!(restored_jumps(&jumps, 2, 0), (Vec::new(), 0));
    }

    #[test]
    fn form_values_survive_save_and_load() {
        let dir = Scratch::new("vform");
        let store = Store::new(dir.0.clone(), "k".to_owned());
        let mut side = Sidecar { path: "/a.pdf".into(), ..Default::default() };
        side.form.insert("a.b".into(), FormValue::Text("é\"x".into()));
        side.form.insert("c".into(), FormValue::Check(true));
        side.form.insert("r".into(), FormValue::Radio(Some("On".into())));
        side.form.insert("l".into(), FormValue::Choice(vec!["1".into(), "2".into()]));
        store.save(&side).unwrap();
        let (back, warning) = store.load(Some(Path::new("/a.pdf")));
        assert!(warning.is_none());
        assert_eq!(back.form, side.form);
    }

    #[test]
    fn the_undo_history_survives_save_and_load() {
        let dir = Scratch::new("vundo");
        let store = Store::new(dir.0.clone(), "k".to_owned());
        let note = Annotation::Note { id: 1, page: 0, at: [1.0, 2.0], color: [0; 3], text: "n".to_owned() };
        let form = crate::form::FormChange { name: "a".into(), before: None, after: Some(FormValue::Check(true)) };
        let mut side = Sidecar { path: "/a.pdf".into(), annotations: vec![note.clone()], ..Default::default() };
        side.undo = vec![Edit::Added(vec![note.clone()]), Edit::Group(vec![Edit::Form(vec![form]), Edit::Removed(vec![note])])];
        side.redo = vec![Edit::Hidden(vec![crate::form::HideChange { name: "b".into(), widget: 1, before: None, after: Some(true) }])];
        store.save(&side).unwrap();
        let (back, warning) = store.load(Some(Path::new("/a.pdf")));
        assert!(warning.is_none());
        assert_eq!((back.undo, back.redo), (side.undo, side.redo));
    }

    #[test]
    fn a_capped_undo_history_keeps_the_newest_steps() {
        let note = |id| Edit::Added(vec![Annotation::Note { id, page: 0, at: [0.0; 2], color: [0; 3], text: String::new() }]);
        let edits: Vec<Edit> = (1..=5).map(note).collect();
        assert_eq!(capped_edits(&edits, 2), edits[3..], "the oldest go first");
        assert_eq!(capped_edits(&edits, 9), edits);
        assert!(capped_edits(&edits, 0).is_empty());
    }

    #[test]
    fn an_unreadable_undo_history_is_dropped_and_the_annotations_kept() {
        let dir = Scratch::new("vundobad");
        let store = Store::new(dir.0.clone(), "k".to_owned());
        let text = r#"{"path":"/a.pdf","annotations":[{"kind":"note","id":1,"page":0,"at":[1,2],"color":[0,0,0],"text":"n"}],"undo":[{"future":1}]}"#;
        std::fs::write(dir.0.join("k.json"), text).unwrap();
        let (side, warning) = store.load(Some(Path::new("/a.pdf")));
        assert!(warning.is_none());
        assert!(side.undo.is_empty());
        assert_eq!(side.annotations.len(), 1);
    }

    #[test]
    fn an_unknown_form_value_variant_is_set_aside_not_lost() {
        let dir = Scratch::new("vbad");
        let store = Store::new(dir.0.clone(), "k".to_owned());
        std::fs::write(dir.0.join("k.json"), r#"{"path":"/a.pdf","form":{"x":{"Future":1}}}"#).unwrap();
        let (side, warning) = store.load(Some(Path::new("/a.pdf")));
        assert!(warning.is_some());
        assert!(side.form.is_empty());
        assert!(dir.0.join("k.json.bad").exists(), "the unreadable file is kept");
    }

    #[cfg(unix)]
    #[test]
    fn a_sidecar_is_for_its_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new("mode");
        let store = Store::new(dir.0.clone(), "k".to_owned());
        let side = Sidecar { path: "/a.pdf".into(), ..Default::default() };
        store.save(&side).unwrap();
        store.save(&side).unwrap();
        assert_eq!(std::fs::metadata(dir.0.join("k.json")).unwrap().permissions().mode() & 0o077, 0);
    }

    #[cfg(unix)]
    #[test]
    fn save_is_0600_atomic_and_tightens_an_old_sidecar() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new("mode2");
        let store = Store::new(dir.0.join("sub"), "k".to_owned());
        let side = Sidecar { path: "/a.pdf".into(), ..Default::default() };
        store.save(&side).unwrap();
        let file = dir.0.join("sub").join("k.json");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        let names: Vec<_> = std::fs::read_dir(dir.0.join("sub")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert_eq!(names, ["k.json"], "no temporary left");
        // An older, world-readable sidecar.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o644);
        store.save(&side).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(dir.0.join("sub")).unwrap().count(), 1);
        assert!(store.load(Some(Path::new("/a.pdf"))).0.path == "/a.pdf");
    }

    #[cfg(unix)]
    #[test]
    fn save_over_a_stale_world_readable_temporary_still_ends_0600() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new("mode3");
        let store = Store::new(dir.0.clone(), "k".to_owned());
        let side = Sidecar { path: "/a.pdf".into(), ..Default::default() };
        // A crash earlier left the temporary behind with a loose mode.
        let tmp = dir.0.join("k.json.tmp");
        std::fs::write(&tmp, "junk").unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).unwrap();
        store.save(&side).unwrap();
        assert_eq!(std::fs::metadata(dir.0.join("k.json")).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!tmp.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_save_leaves_the_old_sidecar_whole() {
        let dir = Scratch::new("mode4");
        let store = Store::new(dir.0.clone(), "k".to_owned());
        let side = Sidecar { path: "/a.pdf".into(), ..Default::default() };
        store.save(&side).unwrap();
        let before = std::fs::read(dir.0.join("k.json")).unwrap();
        // The temporary's name is taken by a directory: the write fails, the sidecar stays.
        std::fs::create_dir(dir.0.join("k.json.tmp")).unwrap();
        assert!(store.save(&side).is_err());
        assert_eq!(std::fs::read(dir.0.join("k.json")).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_at_the_temporary_path_keeps_the_old_sidecar_and_errors() {
        let dir = Scratch::new("dirtmp");
        let store = Store::new(dir.0.clone(), "k".to_owned());
        let old = Sidecar { path: "/old.pdf".into(), ..Default::default() };
        store.save(&old).unwrap();
        let before = std::fs::read(dir.0.join("k.json")).unwrap();
        let tmp = dir.0.join("k.json.tmp");
        std::fs::create_dir(&tmp).unwrap();
        std::fs::write(tmp.join("inner"), "x").unwrap();
        let new = Sidecar { path: "/new.pdf".into(), ..Default::default() };
        let e = store.save(&new).unwrap_err();
        assert!(!e.is_empty());
        assert_eq!(std::fs::read(dir.0.join("k.json")).unwrap(), before);
        assert!(tmp.join("inner").exists(), "the directory is not touched");
        assert_eq!(store.load(Some(Path::new("/old.pdf"))).0.path, "/old.pdf");
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_data_dir_is_made_0700_and_an_existing_one_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let base = Scratch::new("dirs");
        let fresh = base.0.join("new").join("deeper");
        let store = Store::new(fresh.clone(), "k".to_owned());
        store.save(&Sidecar::default()).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&fresh), 0o700, "the data dir");
        assert_eq!(mode(&fresh.join("k.json")), 0o600);
        eprintln!("parent made by recursive create has mode {:o}", mode(&base.0.join("new")));
        assert_eq!(mode(&base.0.join("new")), 0o700, "intermediate directories too");
        // An existing directory with other modes stays as it is.
        for m in [0o755, 0o750, 0o777] {
            let existing = base.0.join(format!("exists{m:o}"));
            std::fs::create_dir(&existing).unwrap();
            std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(m)).unwrap();
            Store::new(existing.clone(), "k".to_owned()).save(&Sidecar::default()).unwrap();
            assert_eq!(mode(&existing), m);
        }
    }

    mod jump_history_gaps {
        use super::*;

        fn pages(list: &[Anchor]) -> Vec<usize> {
            list.iter().map(|a| a.page).collect()
        }

        fn run(n: usize) -> Vec<Anchor> {
            (0..n).map(super::spot).collect()
        }

        #[test]
        fn capping_clamps_an_index_past_the_length() {
            let (kept, index) = capped_jumps(&run(3), 50);
            assert_eq!((kept.len(), index), (3, 3));
            let (kept, index) = capped_jumps(&run(150), 9999);
            assert_eq!((kept.len(), index), (MAX_JUMPS, MAX_JUMPS));
            assert_eq!(kept[0].page, 50);
            assert_eq!(capped_jumps(&run(3), usize::MAX).1, 3);
        }

        #[test]
        fn capping_keeps_an_index_at_the_length_at_the_newest_place() {
            assert_eq!(capped_jumps(&run(100), 100).1, 100);
            assert_eq!(capped_jumps(&run(101), 101).1, 100);
            assert_eq!(capped_jumps(&run(500), 500).1, 100);
        }

        #[test]
        fn capping_exactly_100_and_101() {
            let (kept, index) = capped_jumps(&run(100), 40);
            assert_eq!((pages(&kept), index), (pages(&run(100)), 40));
            let (kept, index) = capped_jumps(&run(101), 40);
            assert_eq!((kept.len(), kept[0].page, index), (100, 1, 39));
            // An index on the entry that is dropped saturates to the oldest kept one.
            assert_eq!(capped_jumps(&run(101), 0).1, 0);
            assert_eq!(capped_jumps(&run(101), 1).1, 0);
            assert_eq!(capped_jumps(&run(101), 2).1, 1);
        }

        #[test]
        fn capping_an_empty_list() {
            assert_eq!(capped_jumps(&[], 0), (Vec::new(), 0));
            assert_eq!(capped_jumps(&[], 7), (Vec::new(), 0));
        }

        #[test]
        fn restoring_with_an_index_past_the_length_puts_it_at_the_newest_place() {
            let jumps = run(4);
            assert_eq!(restored_jumps(&jumps, 10, 10), (jumps.clone(), 4));
            assert_eq!(restored_jumps(&jumps, usize::MAX, 10), (jumps.clone(), 4));
            // Past the length with some entries dropped: still at the (new) end.
            let (kept, index) = restored_jumps(&jumps, 10, 2);
            assert_eq!((pages(&kept), index), (vec![0, 1], 2));
        }

        #[test]
        fn restoring_with_an_index_at_the_length() {
            let jumps = run(4);
            assert_eq!(restored_jumps(&jumps, 4, 10), (jumps.clone(), 4));
            let (kept, index) = restored_jumps(&jumps, 4, 3);
            assert_eq!((pages(&kept), index), (vec![0, 1, 2], 3));
        }

        #[test]
        fn restoring_with_the_index_on_a_dropped_entry() {
            // Index 1 points at page 9, which is gone: it lands on what followed it.
            let jumps = [spot(0), spot(9), spot(2)];
            let (kept, index) = restored_jumps(&jumps, 1, 5);
            assert_eq!((pages(&kept), index), (vec![0, 2], 1));
            // Dropped entry last, index on it: ends at the newest place.
            let jumps = [spot(0), spot(1), spot(9)];
            let (kept, index) = restored_jumps(&jumps, 2, 5);
            assert_eq!((pages(&kept), index), (vec![0, 1], 2));
            // Dropped entries all before the index.
            let jumps = [spot(9), spot(8), spot(1)];
            let (kept, index) = restored_jumps(&jumps, 2, 5);
            assert_eq!((pages(&kept), index), (vec![1], 0));
        }

        #[test]
        fn restoring_with_every_entry_dropped() {
            let jumps = [spot(5), spot(6), spot(7)];
            assert_eq!(restored_jumps(&jumps, 0, 5), (Vec::new(), 0));
            assert_eq!(restored_jumps(&jumps, 2, 5), (Vec::new(), 0));
            assert_eq!(restored_jumps(&jumps, 3, 5), (Vec::new(), 0));
            assert_eq!(restored_jumps(&jumps, 99, 5), (Vec::new(), 0));
        }

        #[test]
        fn restoring_exactly_100_and_101_and_more() {
            let (kept, index) = restored_jumps(&run(100), 100, 1000);
            assert_eq!((kept.len(), index), (100, 100));
            let (kept, index) = restored_jumps(&run(101), 101, 1000);
            assert_eq!((kept.len(), kept[0].page, index), (100, 1, 100));
            let (kept, index) = restored_jumps(&run(101), 50, 1000);
            assert_eq!((kept.len(), index), (100, 49));
            // Dropping by page and capping together: pages 0..200, document of 150 pages.
            let (kept, index) = restored_jumps(&run(200), 200, 150);
            assert_eq!((kept.len(), kept[0].page, index), (100, 50, 100));
        }

        #[test]
        fn restoring_an_empty_list_with_a_nonzero_index() {
            assert_eq!(restored_jumps(&[], 5, 10), (Vec::new(), 0));
            assert_eq!(restored_jumps(&[], usize::MAX, 10), (Vec::new(), 0));
        }

        #[test]
        fn restoring_for_zero_and_one_page_documents() {
            let jumps = [spot(0), spot(1), spot(0)];
            assert_eq!(restored_jumps(&jumps, 3, 0), (Vec::new(), 0));
            let (kept, index) = restored_jumps(&jumps, 3, 1);
            assert_eq!((pages(&kept), index), (vec![0, 0], 2));
            let (kept, index) = restored_jumps(&jumps, 1, 1);
            assert_eq!((pages(&kept), index), (vec![0, 0], 1));
        }

        #[test]
        fn anchors_with_odd_numbers_in_json() {
            let parse = |y: &str| serde_json::from_str::<Sidecar>(&format!(r#"{{"jumps":[{{"page":0,"y":{y},"x":0.0}}],"jump_index":1}}"#));
            // Negative y is accepted as is, and passes through restore untouched.
            let side = parse("-12.5").unwrap();
            assert_eq!(side.jumps[0].y, -12.5);
            let (kept, index) = restored_jumps(&side.jumps, side.jump_index, 3);
            assert_eq!((kept.len(), index, kept[0].y), (1, 1, -12.5));
            // JSON has no NaN literal, and null is not a number.
            assert!(parse("NaN").is_err());
            assert!(parse("null").is_err());
            // A negative page or index is refused for a usize, so the sidecar counts as damaged.
            assert!(serde_json::from_str::<Sidecar>(r#"{"jumps":[{"page":-1,"y":0,"x":0}]}"#).is_err());
            assert!(serde_json::from_str::<Sidecar>(r#"{"jump_index":-1}"#).is_err());
        }

        #[test]
        fn a_nan_anchor_in_memory_survives_capping_and_restoring() {
            let nan = Anchor { page: 0, y: f32::NAN, x: f32::NAN };
            let (kept, index) = restored_jumps(&[nan], 1, 1);
            assert_eq!((kept.len(), index), (1, 1));
            assert!(kept[0].y.is_nan());
            // serde_json writes NaN as null, which then fails to load back: record what happens.
            let side = Sidecar { jumps: vec![nan], jump_index: 1, ..Default::default() };
            let text = serde_json::to_string(&side).unwrap();
            assert!(serde_json::from_str::<Sidecar>(&text).is_err(), "{text}");
        }

        #[test]
        fn a_new_sidecar_loads_in_a_build_without_the_new_fields() {
            #[derive(Debug, Default, serde::Deserialize)]
            #[serde(default)]
            struct OldSidecar {
                path: String,
                anchor: Option<Anchor>,
                zoom: Option<f32>,
                next_id: u64,
            }
            let side = Sidecar { path: "/a.pdf".into(), zoom: Some(2.0), jumps: vec![spot(1), spot(2)], jump_index: 1, ..Default::default() };
            let text = serde_json::to_string_pretty(&side).unwrap();
            assert!(text.contains("\"jumps\"") && text.contains("\"jump_index\""));
            let old: OldSidecar = serde_json::from_str(&text).unwrap();
            assert_eq!(old.path, "/a.pdf");
            assert_eq!(old.zoom, Some(2.0));
            assert!(old.anchor.is_none());
            let _ = old.next_id;
        }

        #[test]
        fn the_real_sidecar_tolerates_unknown_fields() {
            let text = r#"{"path":"/a.pdf","from_the_future":{"a":[1,2]},"jumps":[{"page":2,"y":1.0,"x":0.0}],"jump_index":1}"#;
            let side: Sidecar = serde_json::from_str(text).unwrap();
            assert_eq!(side.path, "/a.pdf");
            assert_eq!((side.jumps.len(), side.jump_index), (1, 1));
            // Anchors too ignore unknown fields.
            let text = r#"{"jumps":[{"page":2,"y":1.0,"x":0.0,"extra":true}]}"#;
            assert_eq!(serde_json::from_str::<Sidecar>(text).unwrap().jumps.len(), 1);
        }
    }
    #[test]
    fn the_rotation_is_kept_and_an_old_sidecar_has_none() {
        let side = Sidecar { rotation: 270, ..Default::default() };
        let text = serde_json::to_string(&side).unwrap();
        assert_eq!(serde_json::from_str::<Sidecar>(&text).unwrap().rotation, 270);
        assert_eq!(serde_json::from_str::<Sidecar>(r#"{"path":"/a.pdf"}"#).unwrap().rotation, 0);
        // A build that doesn't know the field reads the rest: nothing denies unknown fields.
        assert!(serde_json::from_str::<Sidecar>(r#"{"rotation":90,"future":1}"#).is_ok());
    }

    #[test]
    fn an_odd_saved_rotation_is_normalised_when_applied() {
        let side: Sidecar = serde_json::from_str(r#"{"rotation":450}"#).unwrap();
        let mut layout = crate::view::Layout::new(vec![[100.0, 200.0]], 8.0);
        layout.set_rotation(side.rotation.into());
        assert_eq!((layout.rotation, layout.sizes[0]), (90, [200.0, 100.0]));
        layout.set_rotation(100);
        assert_eq!(layout.rotation, 90);
    }

    #[test]
    fn sidecar_rotation_json_variants() {
        let parse = |t: &str| serde_json::from_str::<Sidecar>(t);
        // Whatever the value, the sidecar loads, and the rotation is made sensible.
        for (text, want) in [
            (r#"{"rotation":90}"#, 90),
            (r#"{"rotation":-90}"#, 270),
            (r#"{"rotation":70000}"#, 90),
            (r#"{"rotation":"90"}"#, 90),
            (r#"{"rotation":" 180 "}"#, 180),
            (r#"{"rotation":"-90"}"#, 270),
            (r#"{"rotation":"left"}"#, 0),
            (r#"{"rotation":90.0}"#, 90),
            (r#"{"rotation":269.6}"#, 270),
            (r#"{"rotation":1e300}"#, 0),
            (r#"{"rotation":null}"#, 0),
            (r#"{"rotation":true}"#, 0),
            (r#"{"rotation":[1]}"#, 0),
            (r#"{"rotation":{"a":1}}"#, 0),
            (r#"{"rotation":100}"#, 90),
        ] {
            assert_eq!(parse(text).map(|s| s.rotation).ok(), Some(want), "{text}");
        }
        // Whatever loads is normalised when applied.
        let mut layout = crate::view::Layout::new(vec![[100.0, 200.0]], 8.0);
        layout.set_rotation(parse(r#"{"rotation":65535}"#).unwrap().rotation.into());
        assert_eq!(layout.rotation, 0); // 65535 mod 360 = 15, floored to 0
    }
}

#[cfg(test)]
mod rotation_fuzz_tests {
    use super::*;
    use serde_json::{Value, json};

    fn read(value: &Value) -> Sidecar {
        let text = format!(r#"{{"path":"a.pdf","zoom":1.5,"rotation":{value}}}"#);
        let side: Sidecar = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(side.path, "a.pdf");
        assert_eq!(side.zoom, Some(1.5));
        assert!([0, 90, 180, 270].contains(&side.rotation), "{text}: {}", side.rotation);
        side
    }

    fn odd_values() -> Vec<Value> {
        let mut v = vec![
            json!(null),
            json!(true),
            json!(false),
            json!([]),
            json!([90]),
            json!({}),
            json!({"a": 90, "b": [1, {"c": null}]}),
            json!(i64::MIN),
            json!(i64::MAX),
            json!(u64::MAX),
            json!(u64::MAX - 1),
            json!(1e300),
            json!(-1e300),
            json!(f64::MAX),
            json!(f64::MIN_POSITIVE),
            json!(-0.0),
            json!(89.5),
            json!(-89.5),
            json!(44.9),
            json!(45.0),
            json!(0.5),
            json!(1.0e19),
            json!(-1.0e19),
            json!(9.3e18),
            json!(""),
            json!(" "),
            json!("NaN"),
            json!("nan"),
            json!("inf"),
            json!("-inf"),
            json!("Infinity"),
            json!("1e999"),
            json!("-1e999"),
            json!("1e300"),
            json!("90"),
            json!(" 90 "),
            json!("+90"),
            json!("-90"),
            json!("90.4"),
            json!("0x5a"),
            json!("九十"),
            json!("99999999999999999999999"),
            json!("-99999999999999999999999"),
            json!("90deg"),
        ];
        v.extend((-1000..=1000).map(|n| json!(n)));
        v
    }

    #[test]
    fn any_json_value_gives_a_valid_rotation_and_a_readable_sidecar() {
        for value in odd_values() {
            read(&value);
        }
    }

    #[test]
    fn known_values_come_out_as_documented() {
        assert_eq!(read(&json!(90)).rotation, 90);
        assert_eq!(read(&json!(-90)).rotation, 270);
        assert_eq!(read(&json!(450)).rotation, 90);
        assert_eq!(read(&json!(90.4)).rotation, 90);
        assert_eq!(read(&json!("180")).rotation, 180);
        assert_eq!(read(&json!(" 270 ")).rotation, 270);
        assert_eq!(read(&json!(null)).rotation, 0);
        assert_eq!(read(&json!(true)).rotation, 0);
        assert_eq!(read(&json!([90])).rotation, 0);
        assert_eq!(read(&json!("NaN")).rotation, 0);
        assert_eq!(read(&json!("inf")).rotation, 0);
    }

    #[test]
    fn a_missing_rotation_is_zero_and_the_rest_still_reads() {
        let side: Sidecar = serde_json::from_str(r#"{"path":"x"}"#).unwrap();
        assert_eq!(side.rotation, 0);
        let side: Sidecar = serde_json::from_str("{}").unwrap();
        assert_eq!(side, Sidecar::default());
    }

    #[test]
    fn the_rotation_survives_a_write_and_a_read() {
        for rotation in [0u16, 90, 180, 270] {
            let side = Sidecar { path: "p".into(), rotation, ..Sidecar::default() };
            for text in [serde_json::to_string(&side).unwrap(), serde_json::to_string_pretty(&side).unwrap()] {
                assert_eq!(serde_json::from_str::<Sidecar>(&text).unwrap().rotation, rotation, "{text}");
            }
        }
    }

    #[test]
    fn random_numbers_always_land_on_a_quarter_turn() {
        let mut state = 0x1234_5678_9ABC_DEF1u64;
        for _ in 0..5000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            read(&json!(state as i64));
            read(&json!(state));
            read(&json!(f64::from_bits(state)));
            read(&json!(state.to_string()));
        }
    }
}

#[cfg(test)]
mod two_page_tests {
    use super::*;

    #[test]
    fn the_flags_are_read_leniently_and_missing_means_the_config() {
        let parse = |text: &str| serde_json::from_str::<Sidecar>(text).unwrap();
        let none = parse("{}");
        assert_eq!((none.two_page, none.cover_alone), (None, None));
        let set = parse(r#"{"two_page":true,"cover_alone":false}"#);
        assert_eq!((set.two_page, set.cover_alone), (Some(true), Some(false)));
        for text in [r#""yes""#, "3", "null", "[true]", r#"{"a":1}"#, "1.5"] {
            let side = parse(&format!(r#"{{"zoom":2.0,"two_page":{text},"cover_alone":{text}}}"#));
            assert_eq!((side.two_page, side.cover_alone, side.zoom), (None, None, Some(2.0)), "{text}");
        }
        assert_eq!(parse(r#"{"two_page":"True"}"#).two_page, Some(true));
        let config = crate::config::Config::load_str("[view]\ntwo_page = true").unwrap();
        assert!(none.two_page.unwrap_or(config.view.two_page));
        assert!(none.cover_alone.unwrap_or(config.view.cover_alone));
        assert!(!set.cover_alone.unwrap_or(config.view.cover_alone));
        let text = serde_json::to_string(&set).unwrap();
        assert_eq!(serde_json::from_str::<Sidecar>(&text).unwrap(), set);
    }
}

#[cfg(test)]
mod two_page_flag_fuzz_tests {
    use super::*;
    use serde_json::{Value, json};

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    fn value(rng: &mut Rng, depth: u32) -> Value {
        match rng.next() % if depth > 2 { 8 } else { 10 } {
            0 => Value::Null,
            1 => json!(rng.next().is_multiple_of(2)),
            2 => json!(rng.next() as i64),
            3 => json!(rng.next() as f64 / 7.0),
            4 => {
                json!(["true", "false", "TRUE", "False", " true ", "\tfalse\n", "yes", "", "1", "0", "tru", "truefalse"][(rng.next() % 12) as usize])
            }
            5 => json!(rng.next() % 3),
            6 => json!("\u{130}\u{fb01} \u{0}"),
            7 => json!(u64::MAX),
            8 => Value::Array((0..rng.next() % 3).map(|_| value(rng, depth + 1)).collect()),
            _ => Value::Object((0..rng.next() % 3).map(|i| (format!("k{i}"), value(rng, depth + 1))).collect()),
        }
    }

    fn expected(v: &Value) -> Option<bool> {
        match v {
            Value::Bool(b) => Some(*b),
            Value::String(s) if s.trim().eq_ignore_ascii_case("true") => Some(true),
            Value::String(s) if s.trim().eq_ignore_ascii_case("false") => Some(false),
            _ => None,
        }
    }

    #[test]
    fn arbitrary_json_never_fails_the_sidecar() {
        let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
        for _ in 0..3000 {
            let (a, b) = (value(&mut rng, 0), value(&mut rng, 0));
            let text = json!({"path": "x.pdf", "zoom": 1.5, "two_page": a, "cover_alone": b}).to_string();
            let side: Sidecar = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!((side.two_page, side.cover_alone), (expected(&a), expected(&b)), "{text}");
            assert_eq!(side.zoom, Some(1.5));
            assert_eq!(side.path, "x.pdf");
        }
    }

    #[test]
    fn booleans_and_missing_keys() {
        for (text, want) in [("true", Some(true)), ("false", Some(false)), ("null", None)] {
            let side: Sidecar = serde_json::from_str(&format!(r#"{{"two_page":{text}}}"#)).unwrap();
            assert_eq!((side.two_page, side.cover_alone), (want, None));
        }
        let side: Sidecar = serde_json::from_str(r#"{"cover_alone":true}"#).unwrap();
        assert_eq!((side.two_page, side.cover_alone), (None, Some(true)));
        let side: Sidecar = serde_json::from_str("{}").unwrap();
        assert_eq!((side.two_page, side.cover_alone), (None, None));
    }

    #[test]
    fn every_flag_combination_survives_a_write_and_a_read_through_the_store() {
        let dir = std::env::temp_dir().join(format!("yavcpdf-flags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let options = [None, Some(true), Some(false)];
        for (i, &two_page) in options.iter().enumerate() {
            for (j, &cover_alone) in options.iter().enumerate() {
                let store = Store::new(dir.clone(), format!("k{i}{j}"));
                let side = Sidecar { path: "doc.pdf".into(), two_page, cover_alone, ..Default::default() };
                store.save(&side).unwrap();
                let (read, warning) = store.load(Some(Path::new("doc.pdf")));
                assert_eq!(warning, None);
                assert_eq!((read.two_page, read.cover_alone), (two_page, cover_alone));
                assert_eq!(read, side);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod signature_tests {
    use super::*;

    fn extent(strokes: &[Vec<[f32; 2]>]) -> [f32; 4] {
        signature_extent(strokes).unwrap()
    }

    #[test]
    fn a_signature_fits_a_wide_field() {
        let normal = normalize_signature(&[vec![[0.0, 0.0], [100.0, 50.0]]]).unwrap();
        let [l, t, r, b] = extent(&fit_signature(&normal, [100.0, 100.0, 300.0, 180.0], f32::INFINITY));
        assert!(l >= 100.0 && r <= 300.0 && t >= 100.0 && b <= 180.0);
        assert!(((r - l) / (b - t) - 2.0).abs() < 1e-3, "aspect kept");
        assert!((l - 104.0).abs() < 1e-3 && (b - 176.0).abs() < 1e-3, "left and bottom, inside the margin");
        assert!((b - t - 72.0).abs() < 1e-3, "the height limits it");
    }

    #[test]
    fn a_signature_fits_a_tall_field() {
        let normal = normalize_signature(&[vec![[0.0, 0.0], [100.0, 50.0]]]).unwrap();
        let [l, t, r, b] = extent(&fit_signature(&normal, [0.0, 0.0, 60.0, 200.0], f32::INFINITY));
        assert!(l >= 0.0 && r <= 60.0 && t >= 0.0 && b <= 200.0);
        assert!((r - l - 52.0).abs() < 1e-3, "the width limits it");
        assert!((l - 4.0).abs() < 1e-3 && (b - 196.0).abs() < 1e-3);
    }

    #[test]
    fn a_field_signature_is_capped_in_width_and_stays_left_and_low() {
        let normal = normalize_signature(&[vec![[0.0, 0.0], [100.0, 50.0]]]).unwrap();
        let rect = [100.0, 100.0, 500.0, 300.0];
        let [l, t, r, b] = extent(&fit_signature(&normal, rect, 120.0));
        assert!((r - l - 120.0).abs() < 1e-3, "no wider than the cap");
        assert!((b - t - 60.0).abs() < 1e-3, "shape kept");
        assert!((l - 104.0).abs() < 1e-3 && (b - 296.0).abs() < 1e-3, "left margin, bottom margin");
        let [l, _, r, _] = extent(&fit_signature(&normal, [0.0, 0.0, 60.0, 200.0], 120.0));
        assert!((r - l - 52.0).abs() < 1e-3, "a small field still shrinks it");
        let [l, _, r, _] = extent(&fit_signature(&normal, rect, 0.0));
        assert!((r - l).abs() < 1e-3, "a zero cap leaves nothing");
    }

    #[test]
    fn a_dot_is_centred_without_dividing_by_zero() {
        let normal = normalize_signature(&[vec![[5.0, 5.0]]]).unwrap();
        let fitted = fit_signature(&normal, [10.0, 20.0, 50.0, 40.0], f32::INFINITY);
        assert_eq!(fitted.len(), 1);
        let p = fitted[0][0];
        assert!(p[0].is_finite() && p[1].is_finite());
        assert!((p[0] - 30.0).abs() < 1e-3 && (p[1] - 30.0).abs() < 1e-3);
        assert!(fit_signature(&[], [0.0, 0.0, 1.0, 1.0], f32::INFINITY).is_empty());
    }

    #[test]
    fn a_signature_is_found_in_the_field_it_sits_in() {
        let sig = |id, page, x: f32| Annotation::Signature { id, page, strokes: vec![vec![[x, 10.0], [x + 20.0, 20.0]]], width: 1.0 };
        let all = [sig(1, 0, 15.0), sig(2, 1, 15.0), sig(3, 0, 300.0), sig(4, 0, 90.0)];
        let field = [10.0, 0.0, 110.0, 40.0];
        assert_eq!(signature_in(&all[..3], 0, field), Some(1));
        assert_eq!(signature_in(&all[1..2], 0, field), None, "another page");
        assert_eq!(signature_in(&all[2..3], 0, field), None, "far away");
        assert_eq!(signature_in(&all, 0, field), Some(4), "mostly overlapping, the newest first");
    }

    fn assert_fits(strokes: &[Vec<[f32; 2]>], rect: [f32; 4]) {
        let source = extent(strokes);
        let [l, t, r, b] = extent(&fit_signature(strokes, rect, f32::INFINITY));
        let (fw, fh) = (rect[2] - rect[0], rect[3] - rect[1]);
        let margin = (fw.min(fh) * 0.1).min(4.0);
        let eps = 1e-3;
        assert!(l >= rect[0] + margin - eps && r <= rect[2] - margin + eps, "{rect:?} x: {l}..{r}");
        assert!(t >= rect[1] + margin - eps && b <= rect[3] - margin + eps, "{rect:?} y: {t}..{b}");
        let (sw, sh) = (source[2] - source[0], source[3] - source[1]);
        assert!((((r - l) * sh) - ((b - t) * sw)).abs() < 1e-2 * sw.max(sh).max(1.0), "{rect:?} aspect: {}x{}", r - l, b - t);
        assert!((l - (rect[0] + margin)).abs() < eps, "{rect:?} left");
        assert!((b - (rect[3] - margin)).abs() < eps, "{rect:?} bottom");
        // One dimension is used up, so it is as large as can be.
        let (room_w, room_h) = (fw - 2.0 * margin, fh - 2.0 * margin);
        assert!((r - l - room_w).abs() < eps || (b - t - room_h).abs() < eps, "{rect:?} one side fills the room");
    }

    #[test]
    fn fitted_signatures_stay_inside_keep_their_shape_and_are_centred() {
        let wavy = vec![vec![[0.0, 0.0], [30.0, 40.0], [80.0, 10.0]], vec![[10.0, 55.0], [90.0, 60.0]]];
        let tall = vec![vec![[0.0, 0.0], [10.0, 100.0]]];
        let flat = vec![vec![[0.0, 0.0], [100.0, 5.0]]];
        for strokes in [wavy, tall, flat] {
            for rect in [
                [100.0, 100.0, 300.0, 180.0],
                [0.0, 0.0, 60.0, 200.0],
                [50.0, 70.0, 250.0, 250.0],
                [-20.0, -10.0, 400.0, 30.0],
                [10.0, 10.0, 13.0, 12.0],
                [5.0, 5.0, 5.5, 5.25],
            ] {
                assert_fits(&strokes, rect);
            }
        }
    }

    #[test]
    fn a_degenerate_field_gives_finite_points() {
        let normal = normalize_signature(&[vec![[0.0, 0.0], [100.0, 50.0]]]).unwrap();
        for rect in [[10.0, 10.0, 10.0, 10.0], [20.0, 20.0, 10.0, 10.0]] {
            let fitted = fit_signature(&normal, rect, f32::INFINITY);
            assert!(fitted.iter().flatten().all(|p| p[0].is_finite() && p[1].is_finite()), "{rect:?}");
        }
    }

    #[test]
    fn a_signature_is_in_a_field_at_exactly_half_but_not_below_it() {
        let sig = [Annotation::Signature { id: 7, page: 0, strokes: vec![vec![[0.0, 0.0], [10.0, 10.0]]], width: 1.0 }];
        assert_eq!(signature_in(&sig, 0, [0.0, 0.0, 5.0, 10.0]), Some(7), "exactly half");
        assert_eq!(signature_in(&sig, 0, [0.0, 0.0, 4.5, 10.0]), None, "under half");
        assert_eq!(signature_in(&sig, 0, [0.0, 0.0, 5.5, 10.0]), Some(7), "over half");
        assert_eq!(signature_in(&sig, 0, [10.0, 0.0, 20.0, 10.0]), None, "only touching");
        assert_eq!(signature_in(&sig, 1, [0.0, 0.0, 10.0, 10.0]), None, "other page");
    }

    #[test]
    fn placing_at_a_point_puts_the_left_edge_there_and_the_middle_level() {
        let normal = normalize_signature(&[vec![[0.0, 0.0], [100.0, 50.0]]]).unwrap();
        let [l, t, r, b] = extent(&place_signature(&normal, [40.0, 60.0], 120.0));
        assert!((l - 40.0).abs() < 1e-3 && (r - 160.0).abs() < 1e-3, "width as asked");
        assert!(((t + b) / 2.0 - 60.0).abs() < 1e-3 && (b - t - 60.0).abs() < 1e-3);
    }

    #[test]
    fn a_degenerate_field_gives_a_finite_zero_sized_signature() {
        let normal = normalize_signature(&[vec![[0.0, 0.0], [100.0, 50.0]]]).unwrap();
        for rect in [[10.0, 10.0, 10.0, 90.0], [10.0, 10.0, 90.0, 10.0], [10.0, 10.0, 10.0, 10.0], [50.0, 50.0, 20.0, 20.0]] {
            let fitted = fit_signature(&normal, rect, f32::INFINITY);
            assert!(fitted.iter().flatten().all(|p| p[0].is_finite() && p[1].is_finite()), "{rect:?}");
            let [l, t, r, b] = extent(&fitted);
            assert!(r - l < 1e-3 || b - t < 1e-3, "{rect:?} leaves no room");
        }
    }

    #[test]
    fn a_dot_signature_is_centred_in_the_field_at_its_own_size() {
        let dot = vec![vec![[3.0, 4.0]]];
        assert_eq!(fit_signature(&dot, [0.0, 0.0, 100.0, 40.0], 50.0), vec![vec![[50.0, 20.0]]]);
        let two = vec![vec![[0.0, 0.0], [0.0, 0.0]]];
        assert_eq!(fit_signature(&two, [10.0, 10.0, 30.0, 50.0], 50.0), vec![vec![[20.0, 30.0], [20.0, 30.0]]]);
        assert!(fit_signature(&[], [0.0, 0.0, 10.0, 10.0], 5.0).is_empty());
    }

    #[test]
    fn the_pen_scales_with_the_fit_within_a_range() {
        let normal = normalize_signature(&[vec![[0.0, 0.0], [100.0, 50.0]]]).unwrap();
        let pen = |w: f32| field_pen_width(&fit_signature(&normal, [0.0, 0.0, w, 1000.0], f32::INFINITY));
        assert!(pen(400.0) > pen(200.0));
        assert_eq!(pen(10.0), 0.5, "a tiny field has a floor");
        assert_eq!(pen(5000.0), 3.0, "a huge one a ceiling");
        assert_eq!(field_pen_width(&[]), 0.5);
    }
}
