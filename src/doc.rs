//! An open document: its structure, render workers and the text received so far.
use std::cell::OnceCell;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use craft_pdf::syntax::page::Rotation;
use craft_pdf::syntax::{DecryptionError, LoadPdfError};
use pdfcraft_render::{
    DestView, DocInfo, LinkTarget, OpenError, OutlineItem, PageInfo, ReadingColors, ReadingParams, RenderConfig, RenderPool, RenderRequest,
    RenderedPage, inspect,
};

use crate::config::Theme;
use crate::contents::{Row, contents_rows, entries};
use crate::form::FormInfo;
use crate::printed::{self, Printed};
use crate::smart::{Line, Written, labelled_equations, lines_of, written_on};
use crate::text::PageText;
use crate::view::Layout;
use crate::whole::pieces;

/// An outline entry, flattened for the table of contents.
#[derive(Clone, Debug, PartialEq)]
pub struct TocEntry {
    pub title: String,
    pub depth: usize,
    pub page: usize,
    /// The destination's point on its page, in page points, x then y.
    /// The x is `None` when the destination names no left edge.
    pub x: Option<f32>,
    pub y: f32,
    /// The bounds of a `FitR` destination, whose top as shown depends on the rotation.
    pub rect: Option<[f32; 4]>,
    /// Whether `y` is a spot the entry names, rather than the top of its page.
    pub point: bool,
}

/// Why a document didn't open. A password is asked for, so it is told apart from the rest.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenFailure {
    NeedsPassword,
    WrongPassword,
    /// Anything else, as the message to show.
    Other(String),
}

impl OpenFailure {
    fn from_error(source: &Source, error: &OpenError) -> Self {
        match error {
            OpenError::NeedsPassword => Self::NeedsPassword,
            OpenError::WrongPassword => Self::WrongPassword,
            other => Self::Other(format!("{}: {other:?}", source.label())),
        }
    }
}

impl std::fmt::Display for OpenFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NeedsPassword => f.write_str("the document needs a password"),
            Self::WrongPassword => f.write_str("wrong password"),
            Self::Other(message) => f.write_str(message),
        }
    }
}

/// A blank one-page document, shown behind the password menu while the real one is locked.
pub fn placeholder_pdf() -> Vec<u8> {
    let objects =
        ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>", "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>"];
    let mut out = b"%PDF-1.4\n".to_vec();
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

/// A text annotation the PDF itself carries (a sticky note, a free text, a markup comment). It
/// is read-only: shown, never written to the sidecar or exported.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfNote {
    pub page: usize,
    /// In page points as shown, `[x0, y0, x1, y1]`, as a link's.
    pub rect: [f32; 4],
    pub contents: String,
    pub author: Option<String>,
    /// The replies and statuses of its thread, one line each, in order.
    pub replies: Vec<String>,
}

impl PdfNote {
    /// The text to show: the author, the contents, then the replies.
    pub fn text(&self) -> String {
        let mut text = match &self.author {
            Some(author) => format!("{author}\n\n{}", self.contents),
            None => self.contents.clone(),
        };
        for reply in &self.replies {
            text.push_str("\n\n");
            text.push_str(reply);
        }
        text
    }
}

/// The note at a place on a page, the topmost (last listed) one.
pub fn note_at(notes: &[PdfNote], page: usize, at: [f32; 2]) -> Option<usize> {
    let inside = |n: &PdfNote| n.page == page && (n.rect[0]..=n.rect[2]).contains(&at[0]) && (n.rect[1]..=n.rect[3]).contains(&at[1]);
    notes.iter().rposition(inside)
}

/// A reply as one line: "Author: text", or "Accepted by Author" for a status. A checkmark is nothing.
fn reply_line(a: &pdfcraft_render::Annotation) -> Option<String> {
    if a.is_mark() {
        return None;
    }
    let author = a.author.as_deref().filter(|n| !n.trim().is_empty());
    let text = a.contents.as_deref().map(str::trim).filter(|c| !c.is_empty());
    match (&a.state, text, author) {
        (Some(state), None, Some(author)) => Some(format!("{state} by {author}")),
        (Some(state), None, None) => Some(state.clone()),
        // A status usually has its own wording, "Accepted set by X".
        (Some(_), Some(text), _) => Some(text.to_owned()),
        (_, Some(text), Some(author)) => Some(format!("{author}: {text}")),
        (_, Some(text), None) => Some(text.to_owned()),
        _ => None,
    }
}

/// Where a note sits, as shown: the NoRotate flag honoured, then in page points as a link's.
fn note_rect(info: &DocInfo, a: &pdfcraft_render::Annotation) -> Option<[f32; 4]> {
    let page = info.pages.get(a.page)?;
    let r = a.shown_rect(page.rotation);
    let (p, q) = (page.user_to_view(r[0], r[1]), page.user_to_view(r[2], r[3]));
    Some([p[0].min(q[0]), p[1].min(q[1]), p[0].max(q[0]), p[1].max(q[1])])
}

/// The annotations with something written in them, as notes to read. Replies are folded into the
/// note at the top of their thread; one whose thread has no note stands as a note of its own.
fn pdf_notes(info: &DocInfo) -> Vec<PdfNote> {
    let key = |a: &pdfcraft_render::Annotation| (a.page, a.index);
    // Looked up once per reply and step: a search of the list each time would freeze on a long thread.
    let mut by_key = HashMap::new();
    for a in &info.annotations {
        by_key.entry(key(a)).or_insert(a);
    }
    let top = |a: &pdfcraft_render::Annotation| {
        let mut at = a;
        for _ in 0..info.annotations.len() {
            let Some(parent) = at.parent else { break };
            match by_key.get(&parent) {
                Some(p) => at = p,
                None => break,
            }
        }
        key(at)
    };
    let mut notes: Vec<PdfNote> = Vec::new();
    // Where in `notes` the note of each annotation is.
    let mut note_of = HashMap::new();
    for a in info.annotations.iter().filter(|a| !a.is_reply()) {
        let Some(contents) = a.contents.as_ref().filter(|c| !c.trim().is_empty()) else { continue };
        if matches!(a.subtype.as_str(), "Popup" | "Link" | "Widget") || a.fill_sign || a.grouped {
            continue;
        }
        let Some(rect) = note_rect(info, a) else { continue };
        note_of.entry(key(a)).or_insert(notes.len());
        notes.push(PdfNote { page: a.page, rect, contents: contents.clone(), author: a.author.clone(), replies: Vec::new() });
    }
    for a in info.annotations.iter().filter(|a| a.is_reply() && !a.grouped) {
        let Some(line) = reply_line(a) else { continue };
        if let Some(&at) = note_of.get(&top(a)) {
            notes[at].replies.push(line);
        } else if let Some(rect) = note_rect(info, a) {
            // Its thread shows nothing, so it is read where it is.
            note_of.entry(key(a)).or_insert(notes.len());
            notes.push(PdfNote { page: a.page, rect, contents: line, author: None, replies: Vec::new() });
        }
    }
    notes
}

/// Where a document was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    /// Standard input: there is no file to reload, to watch or to name a copy after.
    Stdin,
}

impl Source {
    /// The file, when there is one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Stdin => None,
        }
    }

    /// The short name: a file's name, or `stdin`.
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
            Self::Stdin => "stdin".to_owned(),
        }
    }

    /// The full path as shown to the user, or `stdin`.
    pub fn label(&self) -> String {
        match self {
            Self::File(path) => path.display().to_string(),
            Self::Stdin => "stdin".to_owned(),
        }
    }
}

pub struct Doc {
    pub source: Source,
    pub bytes: Arc<Vec<u8>>,
    /// What the pages are rendered from: the document's own bytes, or a copy with the user's form
    /// values filled in. `bytes` stay the document's, as its key and its sidecar come from them.
    pub render_bytes: Arc<Vec<u8>>,
    pub form: FormInfo,
    pub info: DocInfo,
    pub layout: Layout,
    pub toc: Vec<TocEntry>,
    /// The printed contents to read `toc` from once their text is here, for a document with no
    /// outline. Empty when there are none, or they have been read.
    pub contents: Vec<Row>,
    /// Whether the page numbers in the printed contents are still to be read, for a document with no links there either.
    printed_unread: bool,
    /// What they come to.
    pub printed: Printed,
    /// Each page's links to places in the document, in page points.
    pub internal_links: Vec<Vec<[f32; 4]>>,
    /// The text annotations the PDF carries, to read.
    pub notes: Vec<PdfNote>,
    pub text: Vec<Option<Arc<PageText>>>,
    /// The rest of `info` (labels, outline, links, annotations, fields), read by `inspect` on a thread of its own
    /// while the pages are already shown. `None` once it has arrived, or failed.
    structure: Option<Receiver<Result<DocInfo, OpenError>>>,
    /// Why the structure couldn't be read, once that is known.
    unread: Option<String>,
    /// The PDF's own page labels, once the structure has arrived: `info` shows them unless `label_offset` replaces them.
    own_labels: Vec<String>,
    /// How many pages come before page 1, or 0 for the PDF's own labels.
    label_offset: usize,
    pub pool: RenderPool,
    render_use: RenderUse,
    pub text_pool: RenderPool,
    pub text_workers: TextWorkers,
    /// What `text_pool` is made with, to make it again with another number of threads.
    text_config: RenderConfig,
    password: Option<Arc<str>>,
    /// `render_bytes` opened to read what the pages draw, once they are first needed: opening reads the cross-reference table (and
    /// scans a damaged file whole), which reading each page's drawing should not do again.
    drawing: OnceCell<Option<pdfcraft_cos::Document>>,
    /// The lines of each page, kept as its text arrives, so that no keypress waits for those of the whole document to be made.
    /// None for a page whose text is not in yet: see `all_lines`.
    lines: Vec<Vec<Line>>,
    /// The references written on each page, kept like `lines`; see `smart::written_on`.
    pub written: Vec<Vec<Written>>,
    /// The numbers of the equations labelled on the pages whose text is in, kept like `lines`; see `smart::labelled_equations`.
    pub equations: std::collections::HashSet<String>,
}

/// The threads that read pages' text ahead of time.
const TEXT_THREADS: usize = 2;
/// The most threads that read text while something waits for it.
const MAX_TEXT_THREADS: usize = 8;
/// How long nothing has to wait for text before the extra threads stop, so that retyping a query keeps them.
const TEXT_THREADS_KEPT: Duration = Duration::from_secs(2);
/// The most finished results taken from a text pool that is being replaced: PdfCraft holds 32, and more may finish meanwhile.
const TEXT_DRAIN: usize = 40;

fn waited_text_threads() -> usize {
    std::thread::available_parallelism().map_or(TEXT_THREADS, |n| n.get().clamp(TEXT_THREADS, MAX_TEXT_THREADS))
}

/// How many threads the text pool has, and since when nothing has waited for it.
#[derive(Debug)]
pub struct TextWorkers {
    pub count: usize,
    calm_since: Option<Instant>,
}

impl Default for TextWorkers {
    fn default() -> Self {
        Self { count: TEXT_THREADS, calm_since: None }
    }
}

impl TextWorkers {
    pub fn boosted(&self) -> bool {
        self.count > TEXT_THREADS
    }

    /// The number of threads to have at `now`, of at most `large`, and how long until that is worth asking again. It grows at
    /// once when something `waiting` has `unread` pages to wait for, and shrinks once nothing has for a while. With no page
    /// unread it stays as it is.
    fn wanted(&mut self, large: usize, waiting: bool, unread: bool, now: Instant) -> (usize, Option<Duration>) {
        if waiting && unread {
            self.calm_since = None;
            return (large, None);
        }
        let calm = now.saturating_duration_since(*self.calm_since.get_or_insert(now));
        if !self.boosted() || !unread {
            (self.count, None)
        } else if calm >= TEXT_THREADS_KEPT {
            (TEXT_THREADS, None)
        } else {
            (self.count, Some(TEXT_THREADS_KEPT - calm))
        }
    }
}

/// How long nothing has to be rendering before the render pool is replaced, to free the fonts and images its threads keep.
const RENDER_POOL_IDLE: Duration = Duration::from_secs(10);

/// Whether the render pool has been given something to do since it was made, and since when it has had nothing to do.
#[derive(Debug, Default)]
struct RenderUse {
    used: bool,
    idle_since: Option<Instant>,
}

impl RenderUse {
    /// Whether to replace the pool at `now`, and if not, how long until that is worth asking again. A pool that was never
    /// used is left alone.
    fn wanted(&mut self, busy: bool, now: Instant) -> (bool, Option<Duration>) {
        if busy || !self.used {
            self.idle_since = None;
            return (false, None);
        }
        let idle = now.saturating_duration_since(*self.idle_since.get_or_insert(now));
        if idle >= RENDER_POOL_IDLE { (true, None) } else { (false, Some(RENDER_POOL_IDLE - idle)) }
    }
}

fn render_threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 8))
}

/// How the theme recolours pages.
fn reading_colors(theme: &Theme) -> ReadingColors {
    let params =
        theme.recolor.then(|| ReadingParams { text: theme.page_text.rgb(), background: theme.page.rgb(), only_black: false, line_art: true });
    ReadingColors { params }
}

fn render_config(password: Option<&Arc<str>>, theme: &Theme) -> RenderConfig {
    RenderConfig { password: password.cloned(), reading_colors: reading_colors(theme), ..Default::default() }.on_screen()
}

/// Where a destination points on its page, in page points. The x is `None` when the destination
/// names no left edge, and nothing at all is known when it names a whole page or view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spot {
    pub x: Option<f32>,
    pub y: Option<f32>,
    /// For `FitR`, the bounds `[x0, y0, x1, y1]` of the rectangle: its top as shown depends on the rotation.
    pub rect: Option<[f32; 4]>,
}

/// The y on a page that a destination points at, in page points.
pub fn dest_y(page: &PageInfo, view: DestView) -> f32 {
    dest_point(page, view).unwrap_or(0.0)
}

/// The y a destination points at, when it names one; `None` for a whole page or view.
pub fn dest_point(page: &PageInfo, view: DestView) -> Option<f32> {
    dest_spot(page, view).y
}

/// What a destination points at, in page points.
pub fn dest_spot(page: &PageInfo, view: DestView) -> Spot {
    let fraction = |x: Option<f32>, y: f32| {
        let [fx, fy] = page.dest_fraction(x, Some(y), 0);
        fy.map(|fy| [fx, Some(fy)])
    };
    let points = |[fx, fy]: [Option<f32>; 2]| [fx.map(|fx| fx * page.width), fy.map(|fy| fy * page.height)];
    match view {
        DestView::Xyz { left, top: Some(top), .. } => fraction(left, top).map(points).map_or_else(Spot::default, |[x, y]| Spot { x, y, rect: None }),
        DestView::FitH { top: Some(top) } => fraction(None, top).map(points).map_or_else(Spot::default, |[x, y]| Spot { x, y, rect: None }),
        DestView::FitR { rect } => {
            let corners: Vec<[f32; 2]> = [rect[0], rect[2]]
                .into_iter()
                .flat_map(|x| [rect[1], rect[3]].into_iter().map(move |y| (x, y)))
                .filter_map(|(x, y)| fraction(Some(x), y))
                .map(|c| points(c).map(|v| v.unwrap_or(0.0)))
                .collect();
            let Some(top) = corners.iter().copied().min_by(|a, b| a[1].total_cmp(&b[1])) else { return Spot::default() };
            let fold = |f: fn(f32, f32) -> f32, i: usize| corners.iter().map(|c| c[i]).reduce(f).unwrap_or(0.0);
            let bounds = [fold(f32::min, 0), fold(f32::min, 1), fold(f32::max, 0), fold(f32::max, 1)];
            Spot { x: Some(top[0]), y: Some(top[1]), rect: Some(bounds) }
        }
        _ => Spot::default(),
    }
}

/// The rectangles of links to places in the document, by page.
fn internal_links(info: &DocInfo) -> Vec<Vec<[f32; 4]>> {
    let mut out = vec![Vec::new(); info.pages.len()];
    for link in info.links.iter().filter(|l| matches!(l.target, LinkTarget::Page(..))) {
        let (Some(page), Some(rects)) = (info.pages.get(link.page), out.get_mut(link.page)) else { continue };
        let (a, b) = (page.user_to_view(link.rect[0], link.rect[1]), page.user_to_view(link.rect[2], link.rect[3]));
        rects.push([a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]);
    }
    out
}

/// Links to places in the document, as rows for finding its printed contents.
fn link_rows(info: &DocInfo) -> Vec<Row> {
    let row = |link: &pdfcraft_render::Link| {
        let LinkTarget::Page(target, dest) = &link.target else { return None };
        let (from, to) = (info.pages.get(link.page)?, info.pages.get(*target)?);
        let (a, b) = (from.user_to_view(link.rect[0], link.rect[1]), from.user_to_view(link.rect[2], link.rect[3]));
        let rect = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
        Some(Row {
            page: link.page,
            rect,
            target: (*target, dest_y(to, *dest)),
            target_x: dest_spot(to, *dest).x,
            target_rect: dest_spot(to, *dest).rect,
            point: dest_point(to, *dest).is_some(),
        })
    };
    info.links.iter().filter_map(row).collect()
}

fn flatten(items: &[OutlineItem], pages: &[PageInfo], depth: usize, out: &mut Vec<TocEntry>) {
    for item in items {
        if let Some(info) = item.page.and_then(|p| pages.get(p).map(|info| (p, info))) {
            out.push(TocEntry {
                title: item.title.clone(),
                depth,
                page: info.0,
                x: dest_spot(info.1, item.view).x,
                rect: dest_spot(info.1, item.view).rect,
                y: dest_y(info.1, item.view),
                point: dest_point(info.1, item.view).is_some(),
            });
        }
        flatten(&item.children, pages, depth + 1, out);
    }
}

/// Reads the document's structure on a thread of its own.
fn read_structure(bytes: Arc<Vec<u8>>, password: Option<&str>) -> Receiver<Result<DocInfo, OpenError>> {
    let (send, receive) = std::sync::mpsc::channel();
    let password = password.map(str::to_owned);
    // Nobody may be listening by the time it is done: the document closed, or its password was wrong.
    std::thread::spawn(move || send.send(inspect(bytes, password.as_deref())).ok());
    receive
}

/// Each page's size as shown, crop box and rotation, read from the page tree alone. This is what the layout and the
/// renderer need; `inspect` reads the same page tree the same way, and much else besides.
fn page_geometry(bytes: Arc<Vec<u8>>, password: Option<&str>) -> Result<Vec<PageInfo>, OpenError> {
    // Whole files are read already, so there is no size to refuse; stream decoding keeps its own limits.
    let options = craft_pdf::OpenOptions { max_input_bytes: usize::MAX, ..Default::default() };
    let pdf = craft_pdf::open_with_options(bytes, password, &options).map_err(|e| open_error(e, password.is_some()))?;
    catch_unwind(AssertUnwindSafe(|| pdf.pages().iter().enumerate().map(|(i, page)| page_info(i, page)).collect()))
        .map_err(|_| OpenError::Invalid("the page tree could not be read".to_owned()))
}

fn page_info(index: usize, page: &craft_pdf::syntax::page::Page<'_>) -> PageInfo {
    let (width, height) = page.render_dimensions();
    let usable = |side: f32| side.is_finite() && side >= 1.0;
    // A page with no usable size gets a Letter-sized one, so that the layout never divides by zero.
    let (width, height) = if usable(width) && usable(height) { (width, height) } else { (612.0, 792.0) };
    let crop = page.intersected_crop_box();
    let rotation = match page.rotation() {
        Rotation::None => 0,
        Rotation::Horizontal => 90,
        Rotation::Flipped => 180,
        Rotation::FlippedHorizontal => 270,
    };
    let crop = [crop.x0, crop.y0, crop.x1, crop.y1].map(|v| v as f32);
    PageInfo { width, height, label: (index + 1).to_string(), crop, rotation }
}

/// Why the parser couldn't open the document, as the renderer says it.
fn open_error(error: craft_pdf::OpenError, with_password: bool) -> OpenError {
    match error {
        craft_pdf::OpenError::Load(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) if with_password => OpenError::WrongPassword,
        craft_pdf::OpenError::Load(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => OpenError::NeedsPassword,
        craft_pdf::OpenError::Load(LoadPdfError::Decryption(other)) => OpenError::Unsupported(format!("encryption not supported: {other:?}")),
        craft_pdf::OpenError::Load(LoadPdfError::Invalid) => OpenError::Invalid("no readable page tree or cross-reference data was found".to_owned()),
        other => OpenError::Invalid(other.to_string()),
    }
}

impl Doc {
    /// Opens `source`, whose bytes are `kept` when it can't be read again, along with the store key of
    /// its contents.
    pub fn open_keyed(
        source: &Source,
        kept: Option<&Arc<Vec<u8>>>,
        password: Option<&str>,
        theme: &Theme,
        gap: f32,
    ) -> Result<(Self, String), OpenFailure> {
        let bytes = match (source, kept) {
            (Source::File(path), _) => Arc::new(std::fs::read(path).map_err(|e| OpenFailure::Other(format!("{}: {e}", path.display())))?),
            (Source::Stdin, Some(bytes)) => bytes.clone(),
            (Source::Stdin, None) => return Err(OpenFailure::Other("standard input can't be read again".to_owned())),
        };
        // The hash and the parsing don't depend on each other.
        let hashing = {
            let bytes = bytes.clone();
            std::thread::spawn(move || crate::store::content_key(&bytes))
        };
        let doc = Self::from_bytes(source, bytes, password, theme, gap)?;
        let key = hashing.join().map_err(|_| OpenFailure::Other(format!("{}: couldn't hash the document", source.label())))?;
        Ok((doc, key))
    }

    /// Opens the document `bytes`, which were read from `source`. Only the page tree is read before it returns; the rest
    /// of the structure arrives later, through `receive_structure`.
    pub fn from_bytes(source: &Source, bytes: Arc<Vec<u8>>, password: Option<&str>, theme: &Theme, gap: f32) -> Result<Self, OpenFailure> {
        // Started first, so that it reads while the page tree is read here.
        let structure = read_structure(bytes.clone(), password);
        let pages = page_geometry(bytes.clone(), password).map_err(|e| OpenFailure::from_error(source, &e))?;
        if pages.is_empty() {
            return Err(OpenFailure::Other(format!("{}: the document has no pages", source.label())));
        }
        let info = DocInfo { file_size: bytes.len(), pages, ..Default::default() };
        let password: Option<Arc<str>> = password.map(Arc::from);
        let layout = Layout::new(info.pages.iter().map(|p| [p.width, p.height]).collect(), gap);
        let config = render_config(password.as_ref(), theme);
        Ok(Self {
            source: source.clone(),
            pool: RenderPool::new(bytes.clone(), render_threads(), config.clone()),
            text_pool: RenderPool::new(bytes.clone(), TEXT_THREADS, config.clone()),
            text_workers: TextWorkers::default(),
            render_use: RenderUse::default(),
            text_config: config,
            text: vec![None; info.pages.len()],
            lines: vec![Vec::new(); info.pages.len()],
            written: vec![Vec::new(); info.pages.len()],
            structure: Some(structure),
            unread: None,
            own_labels: info.pages.iter().map(|p| p.label.clone()).collect(),
            label_offset: 0,
            internal_links: vec![Vec::new(); info.pages.len()],
            notes: Vec::new(),
            render_bytes: bytes.clone(),
            form: FormInfo::default(),
            bytes,
            info,
            layout,
            toc: Vec::new(),
            contents: Vec::new(),
            printed_unread: false,
            printed: Printed::default(),
            password,
            drawing: OnceCell::new(),
            equations: std::collections::HashSet::new(),
        })
    }

    /// Whether the structure is still on its way: the page labels, outline, links and the PDF's notes are not here yet.
    pub fn reading_structure(&self) -> bool {
        self.structure.is_some()
    }

    /// Takes in the structure if it has arrived. `Some` when it did, with what to warn of when it couldn't be read.
    pub fn receive_structure(&mut self) -> Option<Option<String>> {
        let received = match self.structure.as_ref()?.try_recv() {
            Ok(received) => received,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(OpenError::Invalid("the reader stopped".to_owned())),
        };
        Some(self.take_structure(received))
    }

    /// Waits for the structure, for what can't do without it. What to warn of when it couldn't be read.
    /// Says it again each time, after it has failed.
    pub fn finish_structure(&mut self) -> Option<String> {
        let Some(structure) = self.structure.as_ref() else { return self.unread.clone() };
        let received = structure.recv().unwrap_or_else(|_| Err(OpenError::Invalid("the reader stopped".to_owned())));
        self.take_structure(received)
    }

    fn take_structure(&mut self, received: Result<DocInfo, OpenError>) -> Option<String> {
        self.structure = None;
        let failed = |why: String| Some(format!("couldn't read the page labels, outline, links and notes: {why}"));
        self.unread = match received {
            Ok(info) => self.adopt(info).err().and_then(failed),
            Err(e) => failed(e.to_string()),
        };
        self.unread.clone()
    }

    /// Takes the structure `inspect` read. The pages keep the geometry they were laid out with, which comes from the same
    /// page tree, and take their labels.
    fn adopt(&mut self, mut info: DocInfo) -> Result<(), String> {
        if info.pages.len() != self.info.pages.len() {
            return Err(format!("it has {} pages, not {}", info.pages.len(), self.info.pages.len()));
        }
        for (read, shown) in info.pages.iter_mut().zip(&self.info.pages) {
            *read = PageInfo { label: std::mem::take(&mut read.label), ..shown.clone() };
        }
        info.file_size = self.info.file_size;
        self.own_labels = info.pages.iter().map(|p| p.label.clone()).collect();
        let mut toc = Vec::new();
        flatten(&info.outline, &info.pages, 0, &mut toc);
        self.contents = if toc.is_empty() { contents_rows(link_rows(&info)) } else { Vec::new() };
        self.printed_unread = toc.is_empty() && self.contents.is_empty();
        self.toc = toc;
        self.internal_links = internal_links(&info);
        self.notes = pdf_notes(&info);
        self.info = info;
        self.set_label_offset(self.label_offset);
        Ok(())
    }

    /// Labels the pages from `offset`, the number of pages before page 1, or with the PDF's own labels when it is 0.
    /// Before the structure arrives the offset is kept, and applied once it has.
    pub fn set_label_offset(&mut self, offset: usize) {
        self.label_offset = offset;
        let labels = if offset > 0 { offset_labels(self.info.pages.len(), offset) } else { self.own_labels.clone() };
        for (page, label) in self.info.pages.iter_mut().zip(labels) {
            page.label = label;
        }
    }

    /// Takes in the text of a page from `text_pool`.
    pub fn take_text(&mut self, done: RenderedPage) {
        let page = done.request.page;
        if let Some(slot) = self.text.get_mut(page) {
            // A page whose text can't be read counts as empty, so nothing waits for it. PdfCraft's text is dropped here, and
            // the compact copy kept.
            let text = done.text.map(|text| PageText::from(&*text)).unwrap_or_default();
            let mut lines = lines_of(&text);
            lines.iter_mut().for_each(Line::shrink);
            lines.shrink_to_fit();
            self.equations.extend(labelled_equations(&lines));
            self.written[page] = written_on(&lines);
            self.lines[page] = lines;
            *slot = Some(Arc::new(text));
        }
    }

    /// The lines of every page, once the text of all of them is in.
    pub fn all_lines(&self) -> Option<&[Vec<Line>]> {
        self.text.iter().all(Option::is_some).then_some(&self.lines)
    }

    /// Gives the text pool the threads it should have at `now` (see `TextWorkers::wanted`). Whether the pool was replaced,
    /// which leaves it with nothing to do, and how long until it is worth asking again.
    pub fn size_text_pool(&mut self, waiting: bool, now: Instant) -> (bool, Option<Duration>) {
        let unread = self.text.iter().any(Option::is_none);
        let (count, again) = self.text_workers.wanted(waited_text_threads(), waiting, unread, now);
        if count == self.text_workers.count {
            return (false, again);
        }
        // What has finished would be lost with the old pool.
        for _ in 0..TEXT_DRAIN {
            let Some(done) = self.text_pool.try_recv() else { break };
            self.take_text(done);
        }
        self.replace_text_pool(count);
        (true, again)
    }

    /// Drops what the text pool was asked for, and its extra threads, for a document put aside.
    pub fn idle_text_pool(&mut self) {
        if self.text_workers.boosted() {
            self.replace_text_pool(TEXT_THREADS);
        } else {
            self.text_pool.set_queue(Vec::new());
        }
    }

    fn replace_text_pool(&mut self, count: usize) {
        self.text_pool = RenderPool::new(self.bytes.clone(), count, self.text_config.clone());
        self.text_workers = TextWorkers { count, calm_since: None };
    }

    /// Starts rendering with the theme's colours. The caller drops what was rendered before.
    pub fn apply_theme(&mut self, theme: &Theme) {
        let config = render_config(self.password.as_ref(), theme);
        self.pool = RenderPool::new(self.render_bytes.clone(), render_threads(), config);
        self.render_use = RenderUse::default();
    }

    /// Hands the render workers what to render, in place of what they had.
    pub fn set_render_queue(&mut self, requests: Vec<RenderRequest>) {
        self.render_use.used |= !requests.is_empty();
        self.pool.set_queue(requests);
    }

    /// Replaces the render pool once it has had nothing to do for a while (see `RenderUse::wanted`), and returns how long
    /// until it is worth asking again. `theme` is the one in effect.
    pub fn idle_render_pool(&mut self, busy: bool, theme: &Theme, now: Instant) -> Option<Duration> {
        let (release, again) = self.render_use.wanted(busy, now);
        if release {
            self.apply_theme(theme);
        }
        again
    }

    /// Replaces the render pool if it was used, for a document put aside.
    pub fn release_render_pool(&mut self, theme: &Theme) {
        if self.render_use.used {
            self.apply_theme(theme);
        }
    }

    /// Starts rendering from `bytes`, a copy of the document with a form filled in. The caller
    /// drops what was rendered before.
    pub fn show(&mut self, bytes: Arc<Vec<u8>>, theme: &Theme) {
        self.render_bytes = bytes;
        self.drawing = OnceCell::new();
        self.apply_theme(theme);
    }

    /// The document as the pages are rendered from it, to read what they draw. None when it can't be read.
    pub fn drawing(&self) -> Option<&pdfcraft_cos::Document> {
        self.drawing.get_or_init(|| crate::fraction::open(&self.render_bytes, self.password())).as_ref()
    }

    pub fn password(&self) -> Option<&str> {
        self.password.as_deref()
    }

    pub fn file_name(&self) -> String {
        self.source.name()
    }

    /// The file the document was read from, unless it came from standard input.
    pub fn path(&self) -> Option<&Path> {
        self.source.path()
    }

    /// Whether the printed contents are still to be read.
    pub fn contents_waiting(&self) -> bool {
        self.printed_unread || !self.contents.is_empty()
    }

    /// Whether they are, and the text that takes is here: of their pages, or with no links there, of the whole document.
    pub fn contents_ready(&self) -> bool {
        let here = |page: usize| self.text.get(page).is_some_and(Option::is_some);
        if self.printed_unread { self.all_lines().is_some() } else { !self.contents.is_empty() && self.contents.iter().all(|r| here(r.page)) }
    }

    /// Turns the printed contents into the table of contents.
    pub fn read_contents(&mut self) {
        if std::mem::take(&mut self.printed_unread) {
            let pieces_of = |page: usize| self.text.get(page).and_then(Option::as_ref).map(|text| pieces(text)).unwrap_or_default();
            self.printed = printed::read(&self.lines, pieces_of);
            self.toc.clone_from(&self.printed.toc);
            return;
        }
        let rows = std::mem::take(&mut self.contents);
        self.toc = entries(&rows, |page| self.text.get(page).cloned().flatten());
    }

    /// The last table-of-contents entry at or before the place.
    pub fn chapter_at(&self, page: usize, y: f32) -> Option<&TocEntry> {
        self.toc.iter().rfind(|e| (e.page, e.y) <= (page, y))
    }
}

/// The labels of `count` pages when `offset` pages come before page 1: roman numerals up to there, then 1, 2, 3...
fn offset_labels(count: usize, offset: usize) -> Vec<String> {
    (1..=count).map(|position| if position > offset { (position - offset).to_string() } else { roman(position) }).collect()
}

/// `n` in lowercase roman numerals.
fn roman(mut n: usize) -> String {
    const DIGITS: [(usize, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut out = String::new();
    for (value, text) in DIGITS {
        while n >= value {
            out.push_str(text);
            n -= value;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use pdfcraft_render::{DestView, OutlineItem, PageInfo};

    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use pdfcraft_cos::{Algorithm, Document, NewEncryption, SaveOptions, write_full};
    use pdfcraft_render::{OpenError, RenderRequest, RequestKind};

    use super::{
        Doc, OpenFailure, PdfNote, RENDER_POOL_IDLE, Source, TEXT_THREADS, TEXT_THREADS_KEPT, TextWorkers, TocEntry, dest_point, dest_spot, dest_y,
        flatten, link_rows, note_at, offset_labels, page_geometry, placeholder_pdf, roman, waited_text_threads,
    };
    use crate::config::Config;

    fn open_bytes(bytes: Vec<u8>, password: Option<&str>) -> Result<Doc, OpenFailure> {
        let config = Config::load_str("").unwrap();
        Doc::from_bytes(&Source::File(PathBuf::from("/x/locked.pdf")), Arc::new(bytes), password, config.active_theme(), 8.0)
    }

    /// Opens `bytes` and waits for the structure the PDF's notes come from.
    fn open_read(bytes: Vec<u8>) -> Doc {
        let mut doc = open_bytes(bytes, None).ok().unwrap();
        assert_eq!(doc.finish_structure(), None);
        doc
    }

    fn protected(user: &str) -> Vec<u8> {
        let mut doc = Document::open(Arc::new(placeholder_pdf())).unwrap();
        let encryption = NewEncryption {
            algorithm: Algorithm::Aes128,
            user_password: user,
            owner_password: "owner",
            permissions: -4,
            encrypt_metadata: true,
            seed: [9; 32],
        };
        doc.set_encryption(&encryption).unwrap();
        write_full(&doc, &SaveOptions::default()).unwrap()
    }

    #[test]
    fn the_placeholder_is_a_valid_one_page_document() {
        let doc = open_bytes(placeholder_pdf(), None).ok().unwrap();
        assert_eq!(doc.layout.len(), 1);
        assert_eq!(doc.file_name(), "locked.pdf");
    }

    #[test]
    fn the_drawing_is_read_from_the_bytes_shown_after_a_form_is_filled_in() {
        let config = Config::load_str("").unwrap();
        let mut doc = open_bytes(placeholder_pdf(), None).ok().unwrap();
        assert!(doc.drawing().is_some());
        doc.show(Arc::new(b"not a pdf".to_vec()), config.active_theme());
        assert!(doc.drawing().is_none(), "the document opened from the old bytes is not kept");
    }

    #[test]
    fn open_errors_are_told_apart() {
        let path = &Source::File(PathBuf::from("/x/a.pdf"));
        assert_eq!(OpenFailure::from_error(path, &OpenError::NeedsPassword), OpenFailure::NeedsPassword);
        assert_eq!(OpenFailure::from_error(path, &OpenError::WrongPassword), OpenFailure::WrongPassword);
        let other = OpenFailure::from_error(path, &OpenError::Invalid("x".into()));
        assert_eq!(other, OpenFailure::Other("/x/a.pdf: Invalid(\"x\")".to_owned()));
        assert!(matches!(open_bytes(b"not a pdf".to_vec(), None), Err(OpenFailure::Other(_))));
    }

    #[test]
    fn an_encrypted_document_asks_for_its_password() {
        let bytes = protected("hunter2");
        assert_eq!(open_bytes(bytes.clone(), None).err(), Some(OpenFailure::NeedsPassword));
        assert_eq!(open_bytes(bytes.clone(), Some("nope")).err(), Some(OpenFailure::WrongPassword));
        let doc = open_bytes(bytes, Some("hunter2")).ok().unwrap();
        assert_eq!(doc.password(), Some("hunter2"));
    }

    fn page(rotation: u16, crop: [f32; 4]) -> PageInfo {
        let (w, h) = (crop[2] - crop[0], crop[3] - crop[1]);
        let (width, height) = if rotation % 180 == 90 { (h, w) } else { (w, h) };
        PageInfo { width, height, label: "1".into(), crop, rotation }
    }

    const CROPS: [[f32; 4]; 2] = [[0.0, 0.0, 600.0, 800.0], [50.0, 100.0, 650.0, 900.0]];

    #[test]
    fn views_without_a_point_give_none() {
        for rotation in [0, 90, 180, 270] {
            for crop in CROPS {
                let p = page(rotation, crop);
                for view in [
                    DestView::Top,
                    DestView::Fit,
                    DestView::FitV { left: Some(10.0) },
                    DestView::FitV { left: None },
                    DestView::FitH { top: None },
                    DestView::Xyz { left: Some(1.0), top: None, zoom: Some(2.0) },
                    DestView::FitH { top: Some(f32::NAN) },
                    DestView::Xyz { left: None, top: Some(f32::INFINITY), zoom: None },
                ] {
                    assert_eq!(dest_point(&p, view), None, "rot {rotation} {view:?}");
                    assert_eq!(dest_y(&p, view), 0.0, "rot {rotation} {view:?}");
                }
            }
        }
    }

    #[test]
    fn a_top_is_a_displayed_y_for_every_rotation_and_crop_offset() {
        // The user y 600 on crop [50,100,650,900] is 300 below the crop's top (900); on the
        // origin crop [0,0,600,800] it is 200 below the top.
        // Displayed fractions: rot 0 -> v, 90 -> u (= x-based, so None x gives None for y? see below).
        for crop in CROPS {
            let (top_user, below) = (crop[3] - 200.0, 200.0);
            for (rotation, expect) in [(0u16, Some(below)), (180, Some(800.0 - below)), (90, None), (270, None)] {
                let p = page(rotation, crop);
                let view = DestView::FitH { top: Some(top_user) };
                let got = dest_point(&p, view);
                match expect {
                    Some(e) => assert!((got.unwrap() - e).abs() < 1e-3, "rot {rotation} crop {crop:?}: {got:?}"),
                    // Documented behaviour of dest_point: on a quarter turn the top depends on x,
                    // which a top-only destination does not give.
                    None => assert_eq!(got, None, "rot {rotation} crop {crop:?}"),
                }
            }
        }
    }

    #[test]
    fn xyz_and_fith_and_fitr_agree_and_clamp_to_the_page() {
        let p = page(0, CROPS[1]);
        let a = dest_point(&p, DestView::Xyz { left: Some(0.0), top: Some(800.0), zoom: None }).unwrap();
        let b = dest_point(&p, DestView::FitH { top: Some(800.0) }).unwrap();
        assert!((a - 100.0).abs() < 1e-3 && a == b, "{a} {b}");
        // FitR uses rect[3], the top of the normalized rectangle.
        let r = dest_point(&p, DestView::FitR { rect: [60.0, 200.0, 300.0, 800.0] }).unwrap();
        assert!((r - 100.0).abs() < 1e-3, "{r}");
        // Off the page is clamped to its edges.
        assert_eq!(dest_point(&p, DestView::FitH { top: Some(5000.0) }), Some(0.0));
        assert_eq!(dest_point(&p, DestView::FitH { top: Some(-5000.0) }), Some(800.0));
    }

    #[test]
    fn flatten_sets_point_by_whether_the_outline_item_has_a_top() {
        let pages = vec![page(0, CROPS[0]), page(0, CROPS[1])];
        let item = |title: &str, page: Option<usize>, view, children| OutlineItem {
            title: title.into(),
            page,
            view,
            action: None,
            children,
            open: true,
            color: None,
            italic: false,
            bold: false,
        };
        let items = vec![
            item(
                "a",
                Some(0),
                DestView::FitH { top: Some(600.0) },
                vec![
                    item("a1", Some(1), DestView::Fit, vec![]),
                    item("a2", Some(1), DestView::Xyz { left: None, top: None, zoom: None }, vec![]),
                    item("nopage", None, DestView::Top, vec![item("deep", Some(0), DestView::Top, vec![])]),
                    item("badpage", Some(9), DestView::FitH { top: Some(1.0) }, vec![]),
                    item("a3", Some(1), DestView::FitR { rect: [0.0, 0.0, 1.0, 700.0] }, vec![]),
                ],
            ),
            item("b", Some(1), DestView::Top, vec![]),
        ];
        let mut out: Vec<TocEntry> = Vec::new();
        flatten(&items, &pages, 0, &mut out);
        let got: Vec<_> = out.iter().map(|e| (e.title.as_str(), e.depth, e.page, e.y, e.point)).collect();
        assert_eq!(
            got,
            vec![
                ("a", 0, 0, 200.0, true),
                ("a1", 1, 1, 0.0, false),
                ("a2", 1, 1, 0.0, false),
                ("deep", 2, 0, 0.0, false),
                ("a3", 1, 1, 200.0, true),
                ("b", 0, 1, 0.0, false),
            ]
        );
    }

    /// On a quarter-turned page the displayed y comes from the user x, which `dest_point` does not
    /// pass, so even a full Xyz point is lost there (it falls back to the page top).
    #[test]
    fn a_full_point_on_a_quarter_turned_page_is_kept() {
        for rotation in [90, 270] {
            let p = page(rotation, CROPS[0]);
            let view = DestView::Xyz { left: Some(300.0), top: Some(600.0), zoom: None };
            assert!(dest_point(&p, view).is_some(), "rot {rotation}: a point with both coordinates was dropped");
        }
    }

    #[test]
    fn a_row_from_a_fit_link_is_not_a_point() {
        use pdfcraft_render::{DocInfo, Link, LinkTarget};
        let info = DocInfo {
            pages: vec![page(0, CROPS[0])],
            links: vec![Link { page: 0, index: 0, rect: [0.0, 0.0, 10.0, 10.0], quads: Vec::new(), target: LinkTarget::Page(0, DestView::Fit) }],
            ..Default::default()
        };
        let rows = link_rows(&info);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].point);
        assert_eq!(rows[0].target, (0, 0.0));
    }

    #[test]
    fn a_destination_is_a_page_point_that_converts_under_rotation() {
        use crate::view::Layout;
        // Unrotated page 600x800: x 100, user top 600 is 200 below the top.
        let p = page(0, CROPS[0]);
        let full = dest_spot(&p, DestView::Xyz { left: Some(100.0), top: Some(600.0), zoom: None });
        let (x, y) = (full.x.unwrap(), full.y.unwrap());
        assert!((x - 100.0).abs() < 1e-3 && (y - 200.0).abs() < 1e-3, "{full:?}");
        // No x is unknown, not 0.
        assert_eq!(dest_spot(&p, DestView::FitH { top: Some(600.0) }).x, None);
        let mut layout = Layout::new(vec![[600.0, 800.0]], 8.0);
        // A full point is at its own place at every rotation: y 200, x 100, w 600, h 800.
        for (rotation, expect) in [(0, 200.0), (90, 100.0), (180, 600.0), (270, 500.0)] {
            layout.set_rotation(rotation);
            let got = layout.shown_spot_y(0, full.x, full.y, full.rect);
            assert!((got - expect).abs() < 1e-3 && (got - layout.shown_point(0, [x, y])[1]).abs() < 1e-3, "rot {rotation}: {got}");
        }
        // On a page that is /Rotate 90 the page space is already turned: 800 wide, 600 high.
        let p = page(90, CROPS[0]);
        let point = dest_spot(&p, DestView::Xyz { left: Some(300.0), top: Some(600.0), zoom: None });
        let (x, y) = (point.x.unwrap(), point.y.unwrap());
        assert!((x - 800.0 * 0.75).abs() < 1e-3 && (y - 600.0 * 0.5).abs() < 1e-3, "{point:?}");
    }

    #[test]
    fn page_only_and_top_only_destinations_are_at_the_top_at_every_rotation() {
        use crate::view::Layout;
        let p = page(0, CROPS[0]);
        let mut layout = Layout::new(vec![[600.0, 800.0]], 8.0);
        for rotation in [0, 90, 180, 270] {
            layout.set_rotation(rotation);
            let shown = |view| {
                let s = dest_spot(&p, view);
                layout.shown_spot_y(0, s.x, s.y, s.rect)
            };
            for view in [DestView::Fit, DestView::Top, DestView::Xyz { left: None, top: None, zoom: None }] {
                assert_eq!(shown(view), 0.0, "rot {rotation} {view:?}");
            }
            // FitH has a y but no x: at a quarter turn the y that matters is unknown.
            let fith = shown(DestView::FitH { top: Some(600.0) });
            let expect = match rotation {
                0 => 200.0,
                180 => 600.0,
                _ => 0.0,
            };
            assert!((fith - expect).abs() < 1e-3, "rot {rotation} FitH: {fith}");
        }
    }

    #[test]
    fn a_fit_rectangle_is_placed_by_its_corner_topmost_as_shown() {
        use crate::view::Layout;
        let p = page(0, CROPS[0]);
        // User rect x 100..300, y 400..700 is page x 100..300, y 100..400.
        let s = dest_spot(&p, DestView::FitR { rect: [100.0, 400.0, 300.0, 700.0] });
        assert_eq!(s.rect.map(|r| r.map(f32::round)), Some([100.0, 100.0, 300.0, 400.0]));
        let mut layout = Layout::new(vec![[600.0, 800.0]], 8.0);
        for rotation in [0, 90, 180, 270] {
            layout.set_rotation(rotation);
            let got = layout.shown_spot_y(0, s.x, s.y, s.rect);
            let top = layout.shown_rect(0, s.rect.unwrap())[1];
            assert!((got - top).abs() < 1e-3, "rot {rotation}: {got} vs rect top {top}");
        }
    }

    #[test]
    fn a_toc_entry_goes_to_the_same_place_as_its_destination_at_every_rotation() {
        use crate::view::Layout;
        let pages = vec![page(0, CROPS[0])];
        let item = |view| OutlineItem {
            title: "t".into(),
            page: Some(0),
            view,
            action: None,
            children: vec![],
            open: true,
            color: None,
            italic: false,
            bold: false,
        };
        let items = vec![
            item(DestView::Fit),
            item(DestView::FitH { top: Some(600.0) }),
            item(DestView::Xyz { left: Some(100.0), top: Some(600.0), zoom: None }),
        ];
        let mut out: Vec<TocEntry> = Vec::new();
        flatten(&items, &pages, 0, &mut out);
        let mut layout = Layout::new(vec![[600.0, 800.0]], 8.0);
        for rotation in [0, 90, 180, 270] {
            layout.set_rotation(rotation);
            let ys: Vec<f32> = out.iter().map(|e| layout.shown_spot_y(0, e.x, e.point.then_some(e.y), e.rect)).collect();
            assert_eq!(ys[0], 0.0, "rot {rotation}");
            let (fith, xyz) = match rotation {
                0 => (200.0, 200.0),
                90 => (0.0, 100.0),
                180 => (600.0, 600.0),
                _ => (0.0, 500.0),
            };
            assert!((ys[1] - fith).abs() < 1e-3 && (ys[2] - xyz).abs() < 1e-3, "rot {rotation}: {ys:?}");
        }
    }

    fn encrypted(algorithm: Algorithm, user: &str, owner: &str) -> Vec<u8> {
        let mut doc = Document::open(Arc::new(placeholder_pdf())).unwrap();
        let encryption =
            NewEncryption { algorithm, user_password: user, owner_password: owner, permissions: -4, encrypt_metadata: true, seed: [7; 32] };
        doc.set_encryption_legacy(&encryption).unwrap();
        write_full(&doc, &SaveOptions::default()).unwrap()
    }

    const ALGORITHMS: [Algorithm; 4] = [Algorithm::Rc4_40, Algorithm::Rc4_128, Algorithm::Aes128, Algorithm::Aes256];

    #[test]
    fn every_algorithm_classifies_no_wrong_and_right_passwords() {
        for algorithm in ALGORITHMS {
            let bytes = encrypted(algorithm, "test", "owner");
            assert_eq!(open_bytes(bytes.clone(), None).err(), Some(OpenFailure::NeedsPassword), "{algorithm:?}");
            assert_eq!(open_bytes(bytes.clone(), Some("")).err(), Some(OpenFailure::WrongPassword), "{algorithm:?} empty");
            assert_eq!(open_bytes(bytes.clone(), Some("Test")).err(), Some(OpenFailure::WrongPassword), "{algorithm:?} case");
            assert_eq!(open_bytes(bytes.clone(), Some("nope")).err(), Some(OpenFailure::WrongPassword), "{algorithm:?}");
            let doc = open_bytes(bytes.clone(), Some("test")).ok().unwrap_or_else(|| panic!("{algorithm:?} right password"));
            assert_eq!(doc.layout.len(), 1);
            // The owner password opens it too.
            // (Only AES-256 opens with the owner password in pdfcraft's reader; the others say WrongPassword.)
            if algorithm == Algorithm::Aes256 {
                assert!(open_bytes(bytes, Some("owner")).is_ok(), "{algorithm:?} owner");
            } else {
                assert_eq!(open_bytes(bytes, Some("owner")).err(), Some(OpenFailure::WrongPassword), "{algorithm:?} owner");
            }
        }
    }

    #[test]
    fn an_empty_user_password_opens_without_asking() {
        for algorithm in ALGORITHMS {
            let bytes = encrypted(algorithm, "", "owner");
            assert!(open_bytes(bytes.clone(), None).is_ok(), "{algorithm:?} opens with no password");
            // A password given to a file that needs none is still fine.
            let _ = open_bytes(bytes, Some("whatever"));
        }
    }

    #[test]
    fn non_ascii_and_spaced_passwords_work() {
        for algorithm in ALGORITHMS {
            for password in ["p\u{e4}ssw\u{f6}rd", "  padded  ", " ", "\u{65e5}\u{672c}\u{8a9e}pw", "\u{1f423}x"] {
                let bytes = encrypted(algorithm, password, "owner");
                assert_eq!(open_bytes(bytes.clone(), None).err(), Some(OpenFailure::NeedsPassword), "{algorithm:?} {password:?}");
                // (R2-R4 files drop the characters PDFDocEncoding lacks when the password is set, and the reader does not
                // drop them again, so a password with such characters can never be typed in for them: pdfcraft's limit.)
                let lossy = algorithm != Algorithm::Aes256 && !password.is_ascii() && password.chars().any(|c| c as u32 > 0xff);
                if lossy {
                    let kept: String = password.chars().filter(|c| (*c as u32) <= 0xff).collect();
                    assert!(open_bytes(bytes.clone(), Some(&kept)).is_ok(), "{algorithm:?} {password:?} dropped form");
                }
                if !lossy {
                    assert!(open_bytes(bytes.clone(), Some(password)).is_ok(), "{algorithm:?} {password:?} right");
                }
                let trimmed = password.trim();
                if trimmed != password {
                    assert_eq!(open_bytes(bytes, Some(trimmed)).err(), Some(OpenFailure::WrongPassword), "{algorithm:?} {password:?} trimmed");
                }
            }
        }
    }

    #[test]
    fn a_very_long_password_works() {
        let long = "x".repeat(500);
        for algorithm in ALGORITHMS {
            let bytes = encrypted(algorithm, &long, "owner");
            assert_eq!(open_bytes(bytes.clone(), None).err(), Some(OpenFailure::NeedsPassword), "{algorithm:?}");
            assert!(open_bytes(bytes.clone(), Some(&long)).is_ok(), "{algorithm:?} long right");
            assert_eq!(open_bytes(bytes, Some("y")).err(), Some(OpenFailure::WrongPassword), "{algorithm:?}");
        }
    }

    #[test]
    fn garbage_and_missing_files_are_other_with_the_path_first() {
        for bytes in [b"not a pdf".to_vec(), Vec::new(), b"%PDF-1.4\ngarbage".to_vec()] {
            match open_bytes(bytes, None) {
                Err(OpenFailure::Other(m)) => assert!(m.starts_with("/x/locked.pdf: "), "{m}"),
                other => panic!("{:?}", other.err()),
            }
        }
        let config = Config::load_str("").unwrap();
        match Doc::open_keyed(&Source::File("/nonexistent/zz.pdf".into()), None, None, config.active_theme(), 8.0) {
            Err(OpenFailure::Other(m)) => assert!(m.starts_with("/nonexistent/zz.pdf: "), "{m}"),
            other => panic!("{:?}", other.err()),
        }
        assert_eq!(OpenFailure::NeedsPassword.to_string(), "the document needs a password");
    }

    /// A one-page PDF with the given page entries and annotation dictionaries (object 4 on).
    fn one_page(page_extra: &str, annots: &[&str]) -> Vec<u8> {
        let refs: String = (0..annots.len()).map(|i| format!("{} 0 R ", i + 4)).collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] {page_extra} /Annots [{refs}] >>"),
        ];
        objects.extend(annots.iter().map(|a| (*a).to_owned()));
        let mut out = b"%PDF-1.4\n".to_vec();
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
    fn the_contents_of_a_note_are_read() {
        let annots = [
            "<< /Type /Annot /Subtype /Text /Rect [100 700 120 720] /Contents (Read me) /T (Ann) >>",
            "<< /Type /Annot /Subtype /Text /Rect [200 700 220 720] /Contents () >>",
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Contents (not a note) >>",
        ];
        let doc = open_read(one_page("", &annots));
        assert_eq!(doc.notes.len(), 1);
        let note = &doc.notes[0];
        assert_eq!((note.page, note.contents.as_str(), note.author.as_deref()), (0, "Read me", Some("Ann")));
        assert_eq!(note.rect, [100.0, 72.0, 120.0, 92.0]);
        assert_eq!(note.text(), "Ann\n\nRead me");
    }

    #[test]
    fn only_the_subtypes_that_carry_text_become_notes() {
        let annots = [
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (sticky) >>",
            "<< /Type /Annot /Subtype /FreeText /Rect [40 10 90 30] /Contents (free) /DA (/Helv 9 Tf) >>",
            "<< /Type /Annot /Subtype /Highlight /Rect [10 50 90 60] /Contents (marked) /QuadPoints [10 60 90 60 10 50 90 50] >>",
            "<< /Type /Annot /Subtype /Popup /Rect [10 70 90 90] /Contents (popup text) >>",
            "<< /Type /Annot /Subtype /Link /Rect [10 100 90 110] /Contents (link text) >>",
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (f) /Rect [10 120 90 140] /Contents (widget text) >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 150 30 170] /Contents (   ) >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 180 30 200] >>",
        ];
        let doc = open_read(one_page("", &annots));
        let mut texts: Vec<&str> = doc.notes.iter().map(|n| n.contents.as_str()).collect();
        texts.sort_unstable();
        assert_eq!(texts, ["free", "marked", "sticky"], "{:?}", doc.notes);
        assert!(doc.notes.iter().all(|n| n.author.is_none()));
        assert!(doc.notes.iter().any(|n| n.text() == "sticky"));
    }

    #[test]
    fn a_group_subordinate_is_not_a_note_but_its_primary_is() {
        let annots = [
            "<< /Type /Annot /Subtype /Text /NM (a) /Rect [10 10 30 30] /Contents (primary) >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (member) /IRT 4 0 R /RT /Group >>",
        ];
        let doc = open_read(one_page("", &annots));
        let texts: Vec<&str> = doc.notes.iter().map(|n| n.contents.as_str()).collect();
        assert_eq!(texts, ["primary"], "{:?}", doc.notes);
        assert!(doc.notes[0].replies.is_empty());
    }

    #[test]
    fn replies_are_folded_into_the_note_they_answer() {
        let annots = [
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (question) /T (Ann) >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (answer) /T (Bob) /IRT 4 0 R /RT /R >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (again) /T (Cy) /IRT 5 0 R /RT /R >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /T (Dee) /IRT 4 0 R /RT /R /State (Accepted) /StateModel (Review) >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /T (Eve) /IRT 4 0 R /RT /R /State (Marked) /StateModel (Marked) >>",
        ];
        let doc = open_read(one_page("", &annots));
        assert_eq!(doc.notes.len(), 1, "{:?}", doc.notes);
        assert_eq!(doc.notes[0].replies, ["Bob: answer", "Cy: again", "Accepted by Dee"]);
        assert_eq!(doc.notes[0].text(), "Ann\n\nquestion\n\nBob: answer\n\nCy: again\n\nAccepted by Dee");
    }

    #[test]
    fn a_reply_whose_note_is_empty_is_still_read() {
        let annots = [
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents () >>",
            "<< /Type /Annot /Subtype /Text /Rect [10 10 30 30] /Contents (answer) /T (Bob) /IRT 4 0 R /RT /R >>",
        ];
        let doc = open_read(one_page("", &annots));
        assert_eq!(doc.notes.len(), 1, "{:?}", doc.notes);
        assert_eq!(doc.notes[0].text(), "Bob: answer");
    }

    #[test]
    fn the_note_at_a_place_is_the_topmost() {
        let note = |rect| PdfNote { page: 0, rect, contents: String::new(), author: None, replies: Vec::new() };
        let notes = [note([0.0, 0.0, 50.0, 50.0]), note([10.0, 10.0, 20.0, 20.0])];
        assert_eq!(note_at(&notes, 0, [15.0, 15.0]), Some(1));
        assert_eq!(note_at(&notes, 0, [40.0, 40.0]), Some(0));
        assert_eq!(note_at(&notes, 1, [15.0, 15.0]), None);
        assert_eq!(note_at(&notes, 0, [60.0, 5.0]), None);
    }

    #[test]
    fn a_note_rect_follows_the_rotation_of_its_page() {
        let annot = ["<< /Type /Annot /Subtype /Text /Rect [100 700 120 720] /Contents (turned) >>"];
        for rotation in [0, 90, 180, 270] {
            let doc = open_read(one_page(&format!("/Rotate {rotation}"), &annot));
            let [x0, y0, x1, y1] = doc.notes[0].rect;
            let size = doc.info.pages[0].width.max(doc.info.pages[0].height);
            assert!(x0 < x1 && y0 < y1, "{rotation}: {:?}", doc.notes[0].rect);
            assert!(x0 >= 0.0 && y0 >= 0.0 && x1 <= size && y1 <= size);
            // The same box as the page's own mapping of the two corners.
            let (p, q) = (doc.info.pages[0].user_to_view(100.0, 700.0), doc.info.pages[0].user_to_view(120.0, 720.0));
            assert_eq!(doc.notes[0].rect, [p[0].min(q[0]), p[1].min(q[1]), p[0].max(q[0]), p[1].max(q[1])]);
            assert!((x1 - x0 - 20.0).abs() < 1e-3 && (y1 - y0 - 20.0).abs() < 1e-3);
        }
        // A quarter turn: user (x, y) lands at view (y, x), the page being turned clockwise.
        let doc = open_read(one_page("/Rotate 90", &annot));
        for (got, want) in doc.notes[0].rect.iter().zip([700.0, 100.0, 720.0, 120.0]) {
            assert!((got - want).abs() < 1e-2, "{:?}", doc.notes[0].rect);
        }
        // A NoRotate (/F 16) note stays upright about its upper-left corner.
        let turned = ["<< /Type /Annot /Subtype /Text /F 16 /Rect [100 700 120 720] /Contents (upright) >>"];
        let doc = open_read(one_page("/Rotate 90", &turned));
        let page = &doc.info.pages[0];
        let shown = doc.info.annotations[0].shown_rect(page.rotation);
        let (p, q) = (page.user_to_view(shown[0], shown[1]), page.user_to_view(shown[2], shown[3]));
        assert_eq!(doc.notes[0].rect, [p[0].min(q[0]), p[1].min(q[1]), p[0].max(q[0]), p[1].max(q[1])]);
    }

    #[test]
    fn the_notes_of_the_showcase_are_read() {
        let Some(home) = std::env::var_os("HOME") else { return };
        let Ok(bytes) = std::fs::read(Path::new(&home).join("Downloads/showcase.pdf")) else { return };
        let doc = open_read(bytes);
        let last: Vec<_> = doc.notes.iter().filter(|n| n.page == 12).collect();
        assert_eq!(last.len(), 1, "{last:?}");
        assert_eq!(last[0].contents, "Every widget on this page has /AP normal appearances, so NeedAppearances is false.");
        assert_eq!(last[0].author.as_deref(), Some("PdfCraft Reviewer"));
        assert!(doc.notes.iter().all(|n| !n.contents.trim().is_empty()));
        let thread: Vec<_> = doc.notes.iter().filter(|n| !n.replies.is_empty()).collect();
        assert_eq!(thread.len(), 1, "{thread:?}");
        let text: String = thread.iter().map(|n| n.text()).collect();
        assert!(text.contains("Agreed - and the appearance stream"), "{text}");
        assert!(text.contains("\n\nAccepted set by PdfCraft Reviewer"), "{text}");
    }

    /// Pages that are turned, cropped and of different sizes, labelled from "i".
    fn varied_pages() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [0 << /S /r >>] >> >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 /MediaBox [0 0 612 792] >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "<< /Type /Page /Parent 2 0 R /Rotate 90 /CropBox [50 60 400 700] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Rotate 270 >>",
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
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
    fn the_pages_laid_out_before_the_structure_arrives_are_the_ones_inspect_reads() {
        let bytes = Arc::new(varied_pages());
        let quick = page_geometry(bytes.clone(), None).unwrap();
        let inspected = pdfcraft_render::inspect(bytes, None).unwrap().pages;
        assert_eq!(quick.len(), inspected.len());
        for (q, i) in quick.iter().zip(&inspected) {
            assert_eq!((q.width, q.height, q.crop, q.rotation), (i.width, i.height, i.crop, i.rotation));
        }
        let mut doc = open_read(varied_pages());
        assert_eq!(doc.finish_structure(), None, "it arrives once");
        let labels: Vec<&str> = doc.info.pages.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["i", "ii", "iii"], "the labels come with the structure");
    }

    #[test]
    fn a_structure_with_other_pages_is_refused_with_a_warning_and_changes_nothing() {
        let mut doc = open_read(varied_pages());
        let shown = |doc: &Doc| doc.info.pages.iter().map(|p| (p.label.clone(), p.width, p.height, p.rotation)).collect::<Vec<_>>();
        let before = shown(&doc);
        let mut other = pdfcraft_render::inspect(Arc::new(placeholder_pdf()), None).unwrap();
        other.title = Some("Another".to_owned());
        assert!(doc.take_structure(Ok(other)).is_some());
        assert_eq!(shown(&doc), before);
        assert_eq!(doc.info.title, None);
    }

    /// A two-page PDF with an outline entry for the second page and a link on the first that goes to it.
    fn outlined() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R /Outlines 6 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 612 792] >>",
            "<< /Type /Page /Parent 2 0 R /Annots [5 0 R] >>",
            "<< /Type /Page /Parent 2 0 R >>",
            "<< /Type /Annot /Subtype /Link /Rect [10 10 100 40] /Border [0 0 0] /Dest [4 0 R /Fit] >>",
            "<< /Type /Outlines /First 7 0 R /Last 7 0 R /Count 1 >>",
            "<< /Title (Chapter) /Parent 6 0 R /Dest [4 0 R /Fit] >>",
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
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
    fn the_outline_and_links_are_there_once_the_structure_is_finished_and_not_before() {
        let mut doc = open_bytes(outlined(), None).ok().unwrap();
        assert!(doc.reading_structure());
        assert!(doc.toc.is_empty() && doc.internal_links.iter().all(Vec::is_empty), "nothing is read yet");
        assert_eq!(doc.finish_structure(), None);
        assert!(!doc.reading_structure());
        assert_eq!(doc.toc.iter().map(|e| (e.title.as_str(), e.page)).collect::<Vec<_>>(), [("Chapter", 1)]);
        assert_eq!(doc.internal_links.len(), doc.layout.len());
        assert!(!doc.internal_links[0].is_empty(), "the link on the first page");
        assert_eq!(doc.finish_structure(), None, "a second wait has nothing to wait for");
    }

    #[test]
    fn the_structure_is_received_exactly_once() {
        let mut doc = open_bytes(varied_pages(), None).ok().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let received = loop {
            if let Some(received) = doc.receive_structure() {
                break received;
            }
            assert!(std::time::Instant::now() < deadline, "the structure never arrived");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(received, None, "read without a warning");
        assert!(!doc.reading_structure());
        assert_eq!(doc.receive_structure(), None, "it is not handed over twice");
        assert_eq!(doc.info.pages[0].label, "i");
    }

    #[test]
    fn the_front_matter_is_numbered_in_roman_and_the_rest_from_one() {
        let roman_of: Vec<String> = [4, 9, 14, 40].map(roman).into();
        assert_eq!(roman_of, ["iv", "ix", "xiv", "xl"]);
        let labels = offset_labels(70, 32);
        assert_eq!(labels[0], "i");
        assert_eq!(labels[31], roman(32));
        assert_eq!(labels[32], "1");
        assert_eq!(labels[66], "35");
    }

    #[test]
    fn an_offset_replaces_the_labels_until_it_is_0_and_survives_the_structure_arriving() {
        let mut doc = open_read(varied_pages());
        doc.set_label_offset(1);
        assert_eq!(doc.finish_structure(), None);
        let labels = |doc: &Doc| doc.info.pages.iter().map(|p| p.label.clone()).collect::<Vec<_>>();
        assert_eq!(labels(&doc), ["i", "1", "2"], "set before the structure arrived");
        doc.set_label_offset(0);
        assert_eq!(labels(&doc), ["i", "ii", "iii"], "the PDF's own labels come back");
        doc.set_label_offset(2);
        assert_eq!(labels(&doc), ["i", "ii", "1"]);
    }

    #[test]
    fn offset_then_0_before_the_structure_arrives_restores_the_labels() {
        let mut doc = open_bytes(varied_pages(), None).ok().unwrap();
        let labels = |doc: &Doc| doc.info.pages.iter().map(|p| p.label.clone()).collect::<Vec<_>>();
        let before = labels(&doc);
        doc.set_label_offset(2);
        assert_ne!(labels(&doc), before);
        doc.set_label_offset(0);
        assert_eq!(labels(&doc), before);
        doc.set_label_offset(1);
        doc.take_structure(Err(OpenError::Invalid("broken".to_owned())));
        doc.set_label_offset(0);
        assert_eq!(labels(&doc), before, "after a failed structure too");
    }

    #[test]
    fn a_structure_that_failed_warns_and_leaves_the_pages_as_they_were() {
        let mut doc = open_bytes(varied_pages(), None).ok().unwrap();
        let before: Vec<_> = doc.info.pages.iter().map(|p| (p.label.clone(), p.width, p.height, p.rotation)).collect();
        let warning = doc.take_structure(Err(OpenError::Invalid("broken".to_owned())));
        assert!(warning.is_some_and(|w| w.contains("broken")));
        assert!(!doc.reading_structure(), "it is not waited for any more");
        assert!(doc.finish_structure().is_some_and(|w| w.contains("broken")), "what waits for it is told again");
        let after: Vec<_> = doc.info.pages.iter().map(|p| (p.label.clone(), p.width, p.height, p.rotation)).collect();
        assert_eq!(after, before);
        assert_eq!(doc.layout.len(), before.len());
    }

    #[test]
    fn an_encrypted_document_opened_with_its_password_gets_its_structure() {
        let mut doc = open_bytes(protected("secret"), Some("secret")).ok().unwrap();
        assert_eq!(doc.finish_structure(), None);
        assert_eq!(doc.info.pages.len(), doc.layout.len());
        assert_eq!(doc.info.pages[0].label, "1");
    }

    #[test]
    fn text_threads_grow_at_once_and_shrink_only_after_a_calm_spell() {
        let large = TEXT_THREADS + 2;
        let start = Instant::now();
        let mut workers = TextWorkers::default();
        let ask = |workers: &mut TextWorkers, waiting, unread, at| {
            let (count, again) = workers.wanted(large, waiting, unread, at);
            workers.count = count;
            (count, again)
        };
        assert_eq!(ask(&mut workers, true, true, start).0, large);
        // The wait ends and a new one begins before the spell is over, as when a query is typed again.
        let soon = start + TEXT_THREADS_KEPT / 2;
        let (count, again) = ask(&mut workers, false, true, soon);
        assert!(count == large && again.is_some(), "kept, and asked about again");
        assert_eq!(ask(&mut workers, true, true, start + TEXT_THREADS_KEPT).0, large);
        let calm = start + TEXT_THREADS_KEPT * 2;
        let again = ask(&mut workers, false, true, calm).1.unwrap();
        assert_eq!(ask(&mut workers, false, true, calm + again), (TEXT_THREADS, None), "the calm spell starts over after a wait");
        // With every page read there is nothing a new pool would be for.
        ask(&mut workers, true, true, calm);
        assert_eq!(ask(&mut workers, false, false, calm + TEXT_THREADS_KEPT * 4), (large, None));
        assert_eq!(ask(&mut TextWorkers::default(), true, false, start), (TEXT_THREADS, None));
    }

    #[test]
    fn text_already_read_is_not_lost_when_the_text_pool_is_replaced() {
        const PAGES: usize = 6;
        let kids: String = (0..PAGES).map(|i| format!("{} 0 R ", i + 3)).collect();
        let mut objects =
            vec!["<< /Type /Catalog /Pages 2 0 R >>".to_owned(), format!("<< /Type /Pages /Kids [{kids}] /Count {PAGES} /MediaBox [0 0 612 792] >>")];
        objects.extend((0..PAGES).map(|_| "<< /Type /Page /Parent 2 0 R >>".to_owned()));
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, object) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", i + 1).as_bytes());
        }
        let xref = bytes.len();
        bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        bytes.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());

        let mut doc = open_bytes(bytes, None).ok().unwrap();
        doc.text_pool.set_queue((0..PAGES).map(|page| RenderRequest { page, kind: RequestKind::Text, scale: 1.0, ..Default::default() }).collect());
        let began = Instant::now();
        while doc.text_pool.stats().text_interpretations < PAGES as u64 {
            assert!(began.elapsed() < Duration::from_secs(10), "the pages were not read");
            std::thread::sleep(Duration::from_millis(5));
        }
        // The count is of pages started; let the last ones finish.
        std::thread::sleep(Duration::from_millis(300));
        let (replaced, _) = doc.size_text_pool(true, Instant::now());
        // A machine with no more cores than the ordinary pool has threads keeps it.
        assert_eq!(replaced, waited_text_threads() > TEXT_THREADS);
        if replaced {
            assert!(doc.text.iter().all(Option::is_some), "read, but dropped with the old pool");
        }
    }

    #[test]
    fn the_render_pool_is_released_once_after_an_idle_spell_and_only_if_used() {
        let config = Config::load_str("").unwrap();
        let theme = config.active_theme();
        let mut doc = open_bytes(placeholder_pdf(), None).ok().unwrap();
        let start = Instant::now();
        let at = |spells: u32| start + RENDER_POOL_IDLE * spells;
        doc.set_render_queue(Vec::new());
        assert_eq!(doc.idle_render_pool(false, theme, at(1)), None, "never used: nothing to release or wake up for");

        doc.set_render_queue(vec![RenderRequest { page: 0, scale: 0.5, ..Default::default() }]);
        assert!(doc.idle_render_pool(false, theme, at(2)).is_some());
        assert_eq!(doc.idle_render_pool(true, theme, at(3)), None);
        assert!(doc.idle_render_pool(false, theme, at(4)).is_some(), "being busy starts the spell over");
        assert!(doc.render_use.used, "not released yet");

        assert_eq!(doc.idle_render_pool(false, theme, at(5)), None);
        assert!(!doc.render_use.used, "released");
        assert_eq!(doc.render_use.wanted(false, at(9)), (false, None), "and not again");
    }
}
