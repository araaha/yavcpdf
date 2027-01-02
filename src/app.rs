//! The application state and the frame loop.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime};

use egui::{Pos2, Rect, Vec2, pos2};
use pdfcraft_render::{Pixels, RenderRequest};

use crate::cache::{TileCache, TileKey};
use crate::config::{Config, Theme};
use crate::doc::{Doc, OpenFailure, Source, placeholder_pdf};
use crate::field::Field;
use crate::form::{FormChange, FormState, HideChange};
use crate::hint::HintState;
use crate::keymap::{Keymap, Pending};
use crate::loading::Task;
use crate::overview::Overview;
use crate::protect::Job;
use crate::scanner::Scanner;
use crate::search::Search;
use crate::smart::Reference;
use crate::store::{self, Annotation, Sidecar, Store, Strokes};
use crate::text::PageText;
use crate::view::{Anchor, Layout, View};

/// How long zooming has to stop for before it counts as over: a slow page waits this long to
/// re-render, and prefetching to resume.
pub const ZOOM_SETTLE: Duration = Duration::from_millis(120);
/// How long other pages wait: a little over the time between repeats of a held key, so a held key
/// stretches what is showing, and doesn't upload a raster of every step along the way.
const ZOOM_FOLLOW: Duration = Duration::from_millis(60);
/// A page that took this long to render is slow: restarting it at every step of a zoom would
/// only keep it from finishing.
const SLOW_MILLIS: u32 = 500;
/// How long saved state may lag behind.
const SAVE_EVERY: Duration = Duration::from_secs(2);
/// How serious a status bar message is; it picks the colour of the message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Severity {
    #[default]
    Info,
    Warn,
    Error,
}

/// How many messages the session log keeps.
const MESSAGE_LOG: usize = 300;

/// Every config and key-binding problem found at start-up, each as an entry of its own.
fn startup_problems(warning: Option<String>, key_errors: Vec<String>) -> Vec<String> {
    warning.into_iter().chain(key_errors).collect()
}

/// What the status bar shows at start-up: the reason the document did not load cleanly, then the summary of the config problems.
fn startup_status(load_warning: Option<&str>, problems: &[String]) -> Option<String> {
    let load = load_warning.map(|w| w.lines().next().unwrap_or_default().to_owned());
    match (load, problems_summary(problems)) {
        (Some(load), Some(summary)) => Some(format!("{load} \u{b7} {summary}")),
        (load, summary) => load.or(summary),
    }
}

/// Adds a message to `log`: the same text as the newest entry only renews its time. Keeps at most `cap` entries.
fn push_message(log: &mut Vec<(String, String)>, time: String, text: &str, cap: usize) {
    match log.last_mut() {
        Some(last) if last.1 == text => last.0 = time,
        _ => log.push((time, text.to_owned())),
    }
    if log.len() > cap {
        log.remove(0);
    }
}

/// What the status bar shows of `problems`: the one problem's short form, or their count and where to read them.
fn problems_summary(problems: &[String]) -> Option<String> {
    match problems {
        [] => None,
        [one] => Some(crate::config::short_problem(one)),
        many => Some(format!("config: {} problems \u{2014} :messages", many.len())),
    }
}

/// Time per frame for taking in the matches of searched pages.
const SEARCH_BUDGET: Duration = Duration::from_millis(6);
/// Rendered pixels turned into textures per frame, so a burst of results can't stall a frame.
/// One result always goes through, however large.
const UPLOAD_BYTES_PER_FRAME: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Width,
    Height,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Highlight,
    Underline,
    Strike,
    Draw,
    Erase,
    Note,
    Fill,
}

/// How the tool marks selected text, if it is one that does.
pub fn markup_style(tool: Tool) -> Option<crate::store::HighlightStyle> {
    use crate::store::HighlightStyle;
    match tool {
        Tool::Highlight => Some(HighlightStyle::Highlight),
        Tool::Underline => Some(HighlightStyle::Underline),
        Tool::Strike => Some(HighlightStyle::StrikeOut),
        _ => None,
    }
}

/// What the fill & sign tool puts on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillItem {
    Text,
    Date,
    Check,
    Cross,
    Dot,
    Line,
    Sign,
}

/// What the grid placement puts on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceItem {
    Note,
    Fill(FillItem),
}

impl PlaceItem {
    /// The mark that is drawn and added for this item, if it is one.
    pub fn mark(self) -> Option<crate::store::MarkKind> {
        use crate::store::MarkKind;
        match self {
            Self::Fill(FillItem::Check) => Some(MarkKind::Check),
            Self::Fill(FillItem::Cross) => Some(MarkKind::Cross),
            Self::Fill(FillItem::Dot) => Some(MarkKind::Dot),
            Self::Fill(FillItem::Line) => Some(MarkKind::Line),
            _ => None,
        }
    }
}

/// The caret of visual mode, and what it keeps between keys. While it lasts, `App::selection` is what it selects.
#[derive(Clone, Debug)]
pub struct VisualState {
    /// The glyph the selection started at, and the one the caret is on, which is part of it.
    pub anchor: crate::visual::Pos,
    pub caret: crate::visual::Pos,
    pub shape: crate::select::Shape,
    /// The column up and down aim for.
    pub goal_x: Option<f32>,
    /// The count typed so far.
    pub count: Option<u32>,
    /// The keys typed so far of a text object or a web search.
    pub pending: Vec<crate::keymap::Stroke>,
    /// What the last text object made.
    pub made: crate::textobj::Made,
    /// The text object that shaped the selection last, for `repeat`.
    pub grown: Option<crate::repeat::Grown>,
}

/// An item being placed with the keys. `at` is the place chosen, in page points; the preview is at
/// `App::shown_place`, which moves it in from the page edges while the item would not fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceState {
    pub page: usize,
    pub at: [f32; 2],
    pub item: PlaceItem,
    /// Set when the item is a signature for a form field: `at` then starts at the field's
    /// bottom left and the preview is moved from there.
    pub field: Option<FieldSign>,
}

/// The form signature field a signature is being placed in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldSign {
    /// The field's rectangle, in view points.
    pub rect: [f32; 4],
    /// The signature of the user's already in it, to be replaced.
    pub old: Option<u64>,
}

impl FieldSign {
    /// Where the preview starts and how far `at` has moved from there.
    pub fn offset(&self, at: [f32; 2]) -> [f32; 2] {
        [at[0] - self.rect[0], at[1] - self.rect[3]]
    }
}

impl FillItem {
    pub const ALL: [Self; 7] = [Self::Text, Self::Date, Self::Check, Self::Cross, Self::Dot, Self::Line, Self::Sign];

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Date => "date",
            Self::Check => "check",
            Self::Cross => "cross",
            Self::Dot => "dot",
            Self::Line => "line",
            Self::Sign => "sign",
        }
    }
}

/// What a text entry in the bar makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Note,
    Text,
    /// The comment of a highlight, underline or strike-through.
    Comment,
}

/// A page's part of a mark to make: the page, the rectangles of the marked text and the text.
pub type MarkedText = (usize, Vec<[f32; 4]>, String);

/// The highlights a comment being typed goes on, when the text under it has no mark yet: made when the bar opened.
#[derive(Clone, Debug)]
pub struct NewMarks {
    pub color: [u8; 3],
    pub marks: Vec<MarkedText>,
}

/// Text being typed for a place on a page, or for a note that is there already.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub kind: EntryKind,
    pub page: usize,
    pub at: [f32; 2],
    pub editing: Option<u64>,
    /// The text replaces what the edit session just before it changed, as one undo step.
    pub merge: bool,
}

/// The pad a signature is drawn on. Strokes are in fractions of its width.
#[derive(Clone, Debug, Default)]
pub struct SignPad {
    pub strokes: Strokes,
    pub drawing: bool,
    /// Set by an undo mid-stroke: the pointer is ignored until the button is released.
    pub wait_for_release: bool,
    /// Where to put the signature once it is drawn.
    pub place: Option<SignPlace>,
}

/// Where a drawn signature goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SignPlace {
    /// Starting at a point on a page.
    At(usize, [f32; 2]),
    /// Fitted into a form field's rectangle (view points) on a page.
    Field(usize, [f32; 4]),
}

impl SignPad {
    /// Takes off the last stroke, ending it if it is still being drawn.
    pub fn undo_stroke(&mut self) {
        self.strokes.pop();
        if self.drawing {
            self.wait_for_release = true;
        }
        self.drawing = false;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BarKind {
    Search {
        forward: bool,
    },
    Command,
    Entry(Entry),
    /// A field of the form: what it is editing is `App::form.edit`.
    Form,
}

/// The bar at the top.
#[derive(Clone, Debug)]
pub struct Bar {
    pub kind: BarKind,
    pub field: Field,
    /// Where the view was when the bar opened, to go back to on escape.
    pub origin: Anchor,
    /// The search the bar's replaces, to go back to on escape.
    pub previous: Option<Search>,
    /// The menu of the `:` bar, made again whenever its text changes. Boxed to keep `Mode` small.
    pub menu: Option<Box<crate::menu::Menu>>,
}

/// The panel for choosing in a combo or list box, laid out like the table of contents.
#[derive(Clone, Debug)]
pub struct ChoiceState {
    /// The field's fully qualified name.
    pub name: String,
    /// What the panel's header says: the field's tooltip, else its name.
    pub title: String,
    /// The options as (export value, display text).
    pub options: Vec<(String, String)>,
    pub multi: bool,
    pub editable: bool,
    /// The export values chosen now. In a multi-select list, the marks Space toggles.
    pub marked: Vec<String>,
    /// The values the field had on opening, to tell whether Enter changes anything.
    pub initial: Vec<String>,
    /// The current values that are no option's export value, each shown as a ticked row.
    pub strangers: Vec<String>,
    /// The highlighted row, as a place in the rows the filter lets through.
    pub selected: usize,
    /// The first row shown. Moving the highlight keeps it in sight; the wheel moves it.
    pub first: usize,
    /// The part of a row the wheel has moved the list by and not yet scrolled.
    pub wheel_rest: f32,
    pub filter: Field,
    pub filtering: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkOp {
    Set,
    Goto,
}

#[derive(Clone, Debug)]
pub enum Mode {
    Normal,
    Bar(Bar),
    Hint(HintState),
    Place(PlaceState),
    Visual(VisualState),
    /// A box marked on a page, to copy the text inside.
    Block(crate::block::Block),
    /// An annotation being edited, which only the edit keys act on.
    Edit(crate::edit::EditState),
    /// The table of contents, which shares `PickerState` with the bookmarks.
    Toc(crate::panel::PickerState),
    Bookmarks(crate::panel::PickerState),
    /// The list of annotations, which shares `PickerState` with the bookmarks.
    Annotations(crate::panel::PickerState),
    Recent(crate::recent::RecentState),
    Info(crate::info::InfoState),
    Choice(ChoiceState),
    AwaitMark(MarkOp),
    Sign(SignPad),
    Password(PasswordState),
}

/// Whether `mode` has something typed, drawn or marked that switching documents would lose, so that a document
/// read meanwhile waits for it to end.
fn holds_load(mode: &Mode) -> bool {
    match mode {
        Mode::Normal | Mode::Recent(_) | Mode::Info(_) => false,
        Mode::Toc(state) | Mode::Bookmarks(state) | Mode::Annotations(state) => state.filtering,
        Mode::Password(state) => state.purpose != Purpose::Open,
        Mode::Bar(_)
        | Mode::Hint(_)
        | Mode::Place(_)
        | Mode::Visual(_)
        | Mode::Block(_)
        | Mode::Edit(_)
        | Mode::Choice(_)
        | Mode::AwaitMark(_)
        | Mode::Sign(_) => true,
    }
}

/// What the password menu is asking for.
#[derive(Clone, PartialEq, Eq)]
pub enum Purpose {
    /// The password that opens the file.
    Open,
    /// The owner password of the open document, before `job` writes the copy at `target`.
    Owner { job: Job, target: PathBuf, force: bool },
    /// The new password of the copy at `target`. `owner` is the owner password of the document, when
    /// it had to be asked for.
    New { target: PathBuf, force: bool, owner: Option<String> },
    /// The new password again, `first` being the first time.
    Confirm { target: PathBuf, force: bool, owner: Option<String>, first: String },
}

/// What typing in a step of the new password leads to.
#[derive(PartialEq, Eq)]
pub enum Entered {
    /// Nothing moves: the notice says why.
    Notice(String),
    /// The menu goes on to the next question.
    Next(PasswordState),
    /// The copy is to be written.
    Write { target: PathBuf, force: bool, owner: Option<String>, password: String },
}

/// The password menu: the file it is about, and what was typed so far.
#[derive(Clone, PartialEq, Eq)]
pub struct PasswordState {
    /// The file, or standard input, whose name the title gives: the one that wants a password, the document asked the
    /// owner password of, or the copy being given a new one.
    pub source: Source,
    /// The bytes of a document read from standard input, which can't be read again to try a password.
    pub kept: Option<Arc<Vec<u8>>>,
    pub purpose: Purpose,
    pub field: Field,
    /// What went wrong with the last try.
    pub notice: Option<String>,
}

impl PasswordState {
    pub fn new(path: PathBuf, notice: Option<&str>) -> Self {
        Self { source: Source::File(path), kept: None, purpose: Purpose::Open, field: Field::default(), notice: notice.map(str::to_owned) }
    }

    /// The question of the password of the document read from standard input, as `bytes`.
    pub fn stdin(bytes: Arc<Vec<u8>>, notice: Option<&str>) -> Self {
        Self { source: Source::Stdin, kept: Some(bytes), purpose: Purpose::Open, field: Field::default(), notice: notice.map(str::to_owned) }
    }

    /// The question of the owner password of `document`, before `job` writes `target`.
    pub fn owner(document: Source, job: Job, target: PathBuf, force: bool) -> Self {
        Self { source: document, kept: None, purpose: Purpose::Owner { job, target, force }, field: Field::default(), notice: None }
    }

    /// The question of the new password of the copy at `target`.
    pub fn new_password(target: PathBuf, force: bool, owner: Option<String>, notice: Option<&str>) -> Self {
        Self {
            source: Source::File(target.clone()),
            kept: None,
            purpose: Purpose::New { target, force, owner },
            field: Field::default(),
            notice: notice.map(str::to_owned),
        }
    }

    /// The title of the menu: the name of the file, or `stdin`.
    pub fn title(&self) -> String {
        self.source.name()
    }

    /// What is asked for, shown dimmed while the field is empty.
    pub fn hint(&self) -> &'static str {
        match self.purpose {
            Purpose::Open => "password",
            Purpose::Owner { .. } => "owner password",
            Purpose::New { .. } => "new password",
            Purpose::Confirm { .. } => "type it again",
        }
    }

    /// What typing a new password, or the same again, leads to.
    pub fn entered(&self) -> Entered {
        let typed = self.field.text.clone();
        match &self.purpose {
            Purpose::New { target, force, owner }
                if typed.is_empty() || pdfcraft_cos::effective_password(pdfcraft_cos::Algorithm::Aes256, &typed).is_empty() =>
            {
                Entered::Next(Self::new_password(target.clone(), *force, owner.clone(), Some("the password is empty")))
            }
            Purpose::New { target, force, owner } => Entered::Next(Self {
                source: self.source.clone(),
                kept: None,
                purpose: Purpose::Confirm { target: target.clone(), force: *force, owner: owner.clone(), first: typed },
                field: Field::default(),
                notice: None,
            }),
            Purpose::Confirm { target, force, owner, first } if *first == typed => {
                Entered::Write { target: target.clone(), force: *force, owner: owner.clone(), password: typed }
            }
            Purpose::Confirm { target, force, owner, .. } => {
                Entered::Next(Self::new_password(target.clone(), *force, owner.clone(), Some("the passwords don't match")))
            }
            Purpose::Open | Purpose::Owner { .. } => Entered::Notice("not a new password".to_owned()),
        }
    }
}

/// Written by hand, for the password it holds.
impl std::fmt::Debug for Entered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Notice(notice) => f.debug_tuple("Notice").field(notice).finish(),
            Self::Next(state) => f.debug_tuple("Next").field(state).finish(),
            Self::Write { target, force, .. } => f.debug_struct("Write").field("target", target).field("force", force).finish_non_exhaustive(),
        }
    }
}

/// Written by hand so that what was typed, and the passwords asked for before, can never reach a
/// log through `{:?}`.
impl std::fmt::Debug for Purpose {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Open => f.write_str("Open"),
            Self::Owner { job, target, force } => f.debug_struct("Owner").field("job", job).field("target", target).field("force", force).finish(),
            Self::New { target, force, owner } => {
                f.debug_struct("New").field("target", target).field("force", force).field("owner", &owner.is_some()).finish()
            }
            Self::Confirm { target, force, owner, .. } => {
                f.debug_struct("Confirm").field("target", target).field("force", force).field("owner", &owner.is_some()).finish_non_exhaustive()
            }
        }
    }
}

/// Written by hand so that what was typed can never reach a log through `{:?}`.
impl std::fmt::Debug for PasswordState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordState")
            .field("source", &self.source)
            .field("purpose", &self.purpose)
            .field("notice", &self.notice)
            .finish_non_exhaustive()
    }
}

/// What standard input holds, or why it can't be a document: a terminal would wait for ever, and
/// nothing is not a PDF.
fn read_stdin() -> Result<Vec<u8>, String> {
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() {
        return Err("standard input is a terminal: pipe a PDF into yavcpdf -".to_owned());
    }
    read_pdf(std::io::stdin().lock())
}

/// All of `input`, which must not be empty.
fn read_pdf(mut input: impl std::io::Read) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    input.read_to_end(&mut bytes).map_err(|e| format!("standard input: {e}"))?;
    if bytes.is_empty() {
        return Err("standard input is empty".to_owned());
    }
    Ok(bytes)
}

/// Writes the sidecar, unless the document is locked: then what is shown is a stand-in for it, and
/// writing would replace what is saved for the real one.
fn save_sidecar(locked: bool, store: &Store, side: &Sidecar) -> Result<(), String> {
    if locked { Ok(()) } else { store.save(side) }
}

/// A text selection between two glyphs, inclusive. `start` is where it began (the anchor) and `end` where it ends (the caret), by
/// position in the text of their pages, which is not always their order in the document: what it covers is what lies between them in
/// layout order (see `select::covered`). Two selections are equal when they have the same ends, whichever began where.
#[derive(Clone, Copy, Debug, Eq)]
pub struct Selection {
    pub start: (usize, usize),
    pub end: (usize, usize),
    pub shape: crate::select::Shape,
}

impl Selection {
    /// The selection from the anchor `a` to the caret `b`.
    pub fn new(a: (usize, usize), b: (usize, usize), shape: crate::select::Shape) -> Self {
        Self { start: a, end: b, shape }
    }

    /// The anchor and the caret it runs between.
    pub fn ends(&self) -> ((usize, usize), (usize, usize)) {
        (self.start, self.end)
    }
}

impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        let ordered = |s: &Self| if s.start <= s.end { (s.start, s.end) } else { (s.end, s.start) };
        self.shape == other.shape && ordered(self) == ordered(other)
    }
}

/// Where following a reference ends up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// At what it points at, with a jump back.
    Jump,
    /// In the same place, with what it points at shown in the overview.
    Overview,
}

/// One undoable change to the annotations. The undo and redo stacks are kept in the sidecar.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edit {
    Added(Vec<Annotation>),
    Removed(Vec<Annotation>),
    /// An annotation changed: its text, or what an edit session did to it.
    Replaced {
        before: Annotation,
        after: Annotation,
    },
    /// Values filled into the form changed.
    Form(Vec<FormChange>),
    /// Widgets were shown or hidden by a form's button.
    Hidden(Vec<HideChange>),
    /// Several changes made as one step.
    Group(Vec<Edit>),
}

/// A portal being made: from where, and whether it replaces an existing one's target.
#[derive(Clone, Copy, Debug)]
pub struct PendingPortal {
    pub source: Anchor,
    pub replacing: Option<u64>,
}

/// Watches the document and the config for changes, off the UI thread.
struct Watcher {
    doc_path: Arc<std::sync::Mutex<PathBuf>>,
    doc_changed: Arc<AtomicBool>,
    config_changed: Arc<AtomicBool>,
}

type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

impl Watcher {
    fn start(ctx: egui::Context, doc: &Path) -> Self {
        let doc_path = Arc::new(std::sync::Mutex::new(doc.to_owned()));
        let doc_changed = Arc::new(AtomicBool::new(false));
        let config_changed = Arc::new(AtomicBool::new(false));
        let (path, doc_flag, config_flag) = (doc_path.clone(), doc_changed.clone(), config_changed.clone());
        std::thread::spawn(move || {
            let config_path = Config::path();
            let current = || path.lock().map(|p| p.clone()).unwrap_or_default();
            let mut watched = current();
            let (mut doc_seen, mut config_seen) = (stamp(&watched), stamp(&config_path));
            let mut unsettled = None;
            loop {
                std::thread::sleep(Duration::from_millis(400));
                if current() != watched {
                    watched = current();
                    doc_seen = stamp(&watched);
                    unsettled = None;
                }
                let now = stamp(&watched);
                // A file being written changes between polls: wait until it holds still.
                if now != doc_seen && now.is_some() {
                    if unsettled == Some(now) {
                        doc_seen = now;
                        unsettled = None;
                        doc_flag.store(true, Ordering::Release);
                        ctx.request_repaint();
                    } else {
                        unsettled = Some(now);
                    }
                }
                let config_now = stamp(&config_path);
                if config_now != config_seen {
                    config_seen = config_now;
                    config_flag.store(true, Ordering::Release);
                    ctx.request_repaint();
                }
            }
        });
        Self { doc_path, doc_changed, config_changed }
    }

    fn follow(&self, doc: &Path) {
        if let Ok(mut path) = self.doc_path.lock() {
            doc.clone_into(&mut path);
        }
    }
}

/// Whether the hotbar shows. `tt` always flips what is seen and records the
/// choice in both fields. `asked` is what shows with no tool in hand;
/// `hidden_with_tool` is the hotbar hidden while a tool is in hand, which keeps
/// the tool. Picking a tool shows the hotbar; dropping one leaves it shown only
/// if the last `tt` showed it.
#[derive(Debug, Default, Clone, Copy)]
pub struct HotbarState {
    asked: bool,
    hidden_with_tool: bool,
}

impl HotbarState {
    pub fn visible(&self, tool_in_hand: bool) -> bool {
        if tool_in_hand { !self.hidden_with_tool } else { self.asked }
    }

    pub fn toggle(&mut self, tool_in_hand: bool) {
        let show = !self.visible(tool_in_hand);
        self.asked = show;
        self.hidden_with_tool = !show;
    }

    pub fn tool_picked(&mut self) {
        self.hidden_with_tool = false;
    }

    pub fn tool_dropped(&mut self) {
        self.hidden_with_tool = false;
    }
}

/// What is under way or showing in the document on screen, all dropped when it is switched or reloaded.
#[derive(Default)]
pub struct Transient {
    /// A reference waiting for the text of every page, to look up what it points at, and where it is written.
    pub smart: Option<(Reference, (usize, [f32; 2]), Landing)>,
    /// The table of contents was asked for while its printed pages were still being read.
    pub toc_waiting: bool,
    /// The PDF's own note (an index into `doc.notes`) picked by hint or click, shown until cancelled.
    pub shown_note: Option<usize>,
    /// The user's own sticky note (an id) picked by hint, shown until cancelled.
    pub shown_own_note: Option<u64>,
    /// What the comment bar being open puts the comment on if the text had no mark; an existing mark is the bar's `Entry::editing`.
    pub comment_on: Option<NewMarks>,
    pub stroke: Option<(usize, Vec<[f32; 2]>)>,
    pub drag_anchor: Option<(usize, usize)>,
    /// When and where a click closed the choice panel, to swallow the second click of a double click.
    pub choice_closed: Option<(f64, Pos2)>,
    /// When and where a click opened the choice panel, to ignore the second click of a double click.
    pub choice_opened: Option<(f64, Pos2)>,
    /// Whether the file being opened was picked from the recent list, which a cancelled password returns to.
    pub recent_return: bool,
    /// A portal waiting for its target. A reload keeps it.
    pub pending_portal: Option<PendingPortal>,
}

/// What asked for a document being opened, which says what to do once it is read.
#[derive(Clone, Copy, Debug)]
pub enum After {
    /// `:e`, the file chooser or the alternate file.
    Command,
    /// A row of the recent list, with when and where it was clicked.
    Recent { clicked: Option<(f64, Pos2)> },
    /// A reload that was asked for.
    Reload,
    /// A reload because the file changed.
    Watched,
    /// The password menu.
    Password,
}

/// What was asked for of a document being opened.
struct Request {
    source: Source,
    after: After,
    /// The colours and the page gap it is being read with.
    theme: Theme,
    gap: f32,
}

/// A document as read on its thread, with its store key, or why it didn't open.
struct Loaded {
    /// Its file just before it was read.
    stamp: Stamp,
    doc: Result<(Doc, String), OpenFailure>,
}

pub struct App {
    /// For measuring text in the interface font.
    pub ctx: egui::Context,
    /// Typed text broken for the interface font, which `reload_config` empties when the font changes.
    pub wrap_cache: std::cell::RefCell<crate::draw::WrapCache>,
    pub config: Config,
    /// `toggle_recolor`'s choice, which holds across themes until the next toggle. Not saved.
    pub recolor: Option<bool>,
    pub keymap: Keymap,
    pub pending: Pending,
    pub doc: Doc,
    pub store: Store,
    pub side: Sidecar,
    pub dirty: bool,
    /// The document is a blank stand-in behind the password menu: nothing may be saved.
    pub locked: bool,
    /// No document is open: `doc` is a blank page, and `locked` is set with it.
    pub blank: bool,
    last_save: Instant,

    pub view: View,
    pub render_zoom: f32,
    pub zoom_changed: Instant,
    pub fit: Option<Fit>,
    started: bool,
    /// Whether this launch's window has been saved for the next one: only the first frame's is.
    window_saved: bool,
    start_page: Option<usize>,

    pub cache: TileCache,
    /// The tile requests of this frame, most urgent first.
    pub wants: Vec<RenderRequest>,
    queued: Vec<RenderRequest>,
    queued_text: Vec<usize>,
    /// Pages that took long to render, which wait for zooming to stop.
    slow_pages: HashSet<usize>,

    pub mode: Mode,
    /// The searches typed before, for the `/` and `?` bars.
    pub history: crate::history::History,
    pub search: Option<Search>,
    /// The threads that match the pages of `search`.
    scanner: Scanner,
    pub selection: Option<Selection>,
    pub transient: Transient,
    /// What `repeat` does again. Kept while the viewer runs.
    pub last_repeat: Option<crate::repeat::Repeat>,
    /// The number of characters copying a selection gives, with what it was found for: the selection, `copy_reflow`, and the number of
    /// pages whose text had arrived.
    pub copied: std::cell::Cell<Option<(Selection, bool, usize, usize)>>,
    /// The layouts of the pages the caret and the selection are on.
    pub layouts: std::cell::RefCell<crate::layout::Layouts>,
    /// The stacked fractions of the pages copied from (see `fraction::Cache`).
    pub fractions: std::cell::RefCell<crate::fraction::Cache>,
    pub tool: Option<Tool>,
    pub hotbar: HotbarState,
    pub color: usize,
    pub stroke_width: f32,
    pub fill: FillItem,
    pub fill_size: f32,
    /// The signature kept for every document, at a width of 1.
    pub signature: Option<Strokes>,
    /// Where the pointer is over the view.
    pub hover: Option<Pos2>,
    /// The document that was open before this one, for `alternate_file`. Not saved.
    pub previous: Option<PathBuf>,
    /// That document as it was left, with its rendered pages, so going back to it needs no reopening.
    pub parked: Option<Parked>,
    pub links_shown: bool,
    pub fields_shown: bool,
    /// What the file chooser picks arrives here, while it is open.
    pub chooser: Option<Receiver<Option<PathBuf>>>,
    /// The document being opened.
    loading: Option<Task<Loaded, Request>>,
    /// The print job being sent. It has its own copy of everything, so it outlives its document.
    pub printing: Option<Task<crate::print::Outcome, Arc<crate::print::Control>>>,
    pub overview: Option<Overview>,
    /// The references the hints showing stand for.
    pub hint_references: Vec<Reference>,
    pub undo: Vec<Edit>,
    pub redo: Vec<Edit>,
    pub form: FormState,
    /// The image `Y` copies, being rendered or rendered.
    pub image: crate::image::State,

    pub jumps: Vec<Anchor>,
    pub jump_index: usize,
    pub portal_window: bool,

    /// The keys held down to glide the active corner of a visual block.
    pub block_glide: crate::block::Glide,

    pub statusbar_visible: bool,
    /// The view's size and whether the status bar showed, when last laid out outside a presentation. A zero size has the
    /// next frame fit again.
    pub framed: (Vec2, bool),
    pub fullscreen: bool,
    /// Set while presenting: one page fit to the screen, and nothing else.
    pub presentation: Option<crate::present::Presentation>,
    /// Where the view goes back to after leaving the presentation, until the window has settled.
    pub return_to: Option<(Anchor, Instant)>,
    /// The theme the config file names, so a reload only changes it when the file did.
    file_theme: String,
    /// What `:info` reads from the file itself, for the document whose bytes come with it: the dates and the signature count.
    pub info_extra: Option<(Arc<Vec<u8>>, crate::info::FileFacts)>,
    pub message: Option<(String, Instant)>,
    /// The severity of `message`; every `say` resets it.
    pub message_severity: Severity,
    /// Since when each block of the status bar reads as it does: those on the left, then those on the right.
    pub block_timers: Vec<crate::status::Timer>,
    /// Every message of this session with its time, oldest first, for `:messages`.
    pub message_log: Vec<(String, String)>,
    watcher: Watcher,
}

/// An opened document with its store and sidecar, prepared before the window exists.
pub struct Opened {
    pub doc: Doc,
    pub store: Store,
    pub side: Sidecar,
    pub load_warning: Option<String>,
    /// Set when the document wants a password: `doc` is then a blank stand-in, and this is the menu.
    pub locked: Option<PasswordState>,
    /// Set when there is no document to open: `doc` is then a blank page, and nothing of it is saved.
    pub blank: bool,
    /// What the render workers were sent before the window was there.
    pub requested: Vec<RenderRequest>,
}

/// Turns and pairs the pages, and numbers them, as saved for the document.
fn lay_out(doc: &mut Doc, side: &Sidecar, config: &Config) {
    doc.layout.set_rotation(side.rotation.into());
    doc.set_label_offset(side.label_offset);
    doc.layout.set_two_page(side.two_page.unwrap_or(config.view.two_page), side.cover_alone.unwrap_or(config.view.cover_alone));
}

/// The part of the window's content that shows the document: all but the status bar.
fn view_rect(area: Rect, statusbar_visible: bool, config: &Config) -> Rect {
    let bar = if statusbar_visible { crate::chrome::bar_height(config) } else { 0.0 };
    Rect::from_min_max(area.min, pos2(area.max.x, area.max.y - bar))
}

/// The zoom that fits the current page of `view` to it.
fn fit_zoom(fit: Fit, view: &View, layout: &Layout, config: &Config) -> f32 {
    let [w, h] = layout.row_size(view.current_page(layout));
    let zoom = match fit {
        Fit::Width => view.rect.width() * config.view.fit_width_ratio / w,
        Fit::Height => view.rect.height() / h,
    };
    zoom.clamp(config.view.min_zoom, config.view.max_zoom)
}

/// Whether a view that was `old` in size and is now `new` is to be fitted again. Fit width looks only at the width:
/// fitting holds the middle of the view, so doing it for the height alone, as for the status bar, would move the page.
fn needs_refit(fit: Option<Fit>, old: Vec2, new: Vec2) -> bool {
    match fit {
        Some(Fit::Width) => old.x != new.x,
        Some(Fit::Height) => old != new,
        None => false,
    }
}

/// Sets up `view`, whose area is known, as a document is first shown: at its saved zoom and place, or else fitted, and then
/// at `page` if one is given. Returns the fit that stays on.
fn first_view(view: &mut View, layout: &Layout, side: &Sidecar, config: &Config, fit: Option<Fit>, page: Option<usize>) -> Option<Fit> {
    let restore = config.view.restore_position;
    let fit = match (restore.then_some(side.zoom).flatten(), restore.then_some(side.anchor).flatten()) {
        (Some(zoom), Some(anchor)) => {
            view.zoom = zoom.clamp(config.view.min_zoom, config.view.max_zoom);
            view.go_to(layout, anchor);
            None
        }
        _ => {
            if let Some(fit) = fit {
                view.set_zoom(fit_zoom(fit, view, layout, config), layout);
            }
            fit
        }
    };
    if let Some(page) = page {
        let x = layout.x_for(page, view.x, view.rect.width() / view.zoom);
        let top = layout.row_anchor(page, x);
        view.go_to(layout, top);
    }
    fit
}

impl Opened {
    /// Opens `source`, and loads what is saved for its contents. Standard input is read here.
    pub fn load(source: &Source, password: Option<&str>, config: &Config) -> Result<Self, String> {
        match source {
            Source::File(path) => Self::load_in(store::data_dir(), path, password, config),
            Source::Stdin => {
                let bytes = read_stdin()?;
                Self::from_bytes_in(store::data_dir(), Source::Stdin, Arc::new(bytes), password, config)
            }
        }
    }

    /// `load` of a file, with the sidecars kept in `data_dir`.
    fn load_in(data_dir: PathBuf, path: &Path, password: Option<&str>, config: &Config) -> Result<Self, String> {
        let bytes = Arc::new(std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?);
        Self::from_bytes_in(data_dir, Source::File(path.to_owned()), bytes, password, config)
    }

    /// Opens the document `bytes` read from `source`, with the sidecars kept in `data_dir`.
    fn from_bytes_in(data_dir: PathBuf, source: Source, bytes: Arc<Vec<u8>>, password: Option<&str>, config: &Config) -> Result<Self, String> {
        let kept = bytes.clone();
        // The hash and the parsing don't depend on each other.
        let hashing = {
            let bytes = bytes.clone();
            std::thread::spawn(move || store::content_key(&bytes))
        };
        let mut doc = match Doc::from_bytes(&source, bytes, password, config.active_theme(), config.view.page_gap) {
            Ok(doc) => doc,
            Err(failure @ (OpenFailure::NeedsPassword | OpenFailure::WrongPassword)) => {
                let notice = (failure == OpenFailure::WrongPassword).then_some("wrong password");
                return Self::locked(data_dir, &source, (source == Source::Stdin).then_some(kept), notice, config);
            }
            // On a parse error the hashing thread is left to finish on its own.
            Err(OpenFailure::Other(e)) => return Err(e),
        };
        let key = hashing.join().map_err(|_| format!("{}: couldn't hash the document", source.label()))?;
        let store = Store::new(data_dir, key);
        let (side, load_warning) = store.load(doc.path());
        lay_out(&mut doc, &side, config);
        Ok(Self { doc, store, side, load_warning, locked: None, blank: false, requested: Vec::new() })
    }

    /// A blank page named for `source`, with the password menu over it. Nothing of it is ever
    /// saved. `kept` is what standard input held, for the menu to try the password on.
    fn locked(data_dir: PathBuf, source: &Source, kept: Option<Arc<Vec<u8>>>, notice: Option<&str>, config: &Config) -> Result<Self, String> {
        let bytes = Arc::new(placeholder_pdf());
        let store = Store::new(data_dir, store::content_key(&bytes));
        let mut doc = Doc::from_bytes(source, bytes, None, config.active_theme(), config.view.page_gap).map_err(|e| e.to_string())?;
        let state = match (source, kept) {
            (Source::File(path), _) => PasswordState::new(path.clone(), notice),
            (Source::Stdin, Some(bytes)) => PasswordState::stdin(bytes, notice),
            (Source::Stdin, None) => return Err("standard input was not kept".to_owned()),
        };
        let side = Sidecar::default();
        lay_out(&mut doc, &side, config);
        Ok(Self { doc, store, side, load_warning: None, locked: Some(state), blank: false, requested: Vec::new() })
    }

    /// A blank page standing for no document at all. Nothing of it is ever saved.
    pub fn blank(data_dir: PathBuf, config: &Config) -> Result<Self, String> {
        let mut opened = Self::locked(data_dir, &Source::File(PathBuf::new()), None, None, config)?;
        (opened.locked, opened.blank) = (None, true);
        Ok(opened)
    }

    /// Asks for the first pages' renders before the window is there, taking it to be as the last launch found it. A wrong
    /// guess only loses time: the first frame asks for what it shows, and the rest is dropped.
    pub fn render_ahead(&mut self, config: &Config, start_page: Option<usize>) {
        if self.blank || self.locked.is_some() {
            return;
        }
        let Some(window) = store::load_window(self.store.dir()) else { return };
        let mut view = View::new();
        view.rect = view_rect(Rect::from_min_size(Pos2::ZERO, window.size.into()), config.statusbar.visible, config);
        first_view(&mut view, &self.doc.layout, &self.side, config, Some(Fit::Width), start_page);
        self.requested = crate::draw::first_requests(&self.doc.layout, &view, window.pixels_per_point);
        self.doc.set_render_queue(self.requested.clone());
    }
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        opened: Opened,
        font: Option<Vec<u8>>,
        start_page: Option<usize>,
        warning: Option<String>,
    ) -> Self {
        let Opened { doc, store, mut side, load_warning, locked, blank, requested } = opened;
        if locked.is_none()
            && !blank
            && let Some(path) = doc.path()
        {
            store::remember_document(path);
        }
        let (keymap, key_errors) = Keymap::new(&config.keys, &crate::websearch::bindings(&config.web_search));
        let watcher = Watcher::start(cc.egui_ctx.clone(), doc.path().unwrap_or(Path::new("")));
        cc.egui_ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            // egui closes the window on Ctrl+Q whatever the keymap says. On macOS that is Cmd+Q, which no binding needs.
            if !cfg!(target_os = "macos") {
                o.quit_shortcuts.clear();
            }
        });
        crate::chrome::apply_font_bytes(&cc.egui_ctx, font);
        let now = Instant::now();
        let (jumps, jump_index) = store::restored_jumps(&side.jumps, side.jump_index, doc.layout.len());
        let (undo, redo) = (std::mem::take(&mut side.undo), std::mem::take(&mut side.redo));
        let mut app = Self {
            ctx: cc.egui_ctx.clone(),
            wrap_cache: Default::default(),
            block_glide: Default::default(),
            statusbar_visible: config.statusbar.visible,
            framed: (Vec2::ZERO, config.statusbar.visible),
            stroke_width: config.hotbar.stroke_width,
            fill_size: config.hotbar.fill_size,
            links_shown: config.view.highlight_links,
            fields_shown: config.view.highlight_fields,
            recolor: None,
            file_theme: config.theme.clone(),
            keymap,
            pending: Pending::default(),
            doc,
            store,
            side,
            dirty: false,
            last_save: now,
            view: View::new(),
            render_zoom: 1.0,
            zoom_changed: now,
            fit: Some(Fit::Width),
            started: false,
            window_saved: false,
            start_page: start_page.filter(|_| !blank),
            cache: TileCache::default(),
            wants: Vec::new(),
            queued: requested,
            queued_text: Vec::new(),
            slow_pages: HashSet::new(),
            locked: locked.is_some() || blank,
            blank,
            mode: locked.map_or(Mode::Normal, Mode::Password),
            history: store::load_search_history(),
            search: None,
            scanner: Scanner::new(),
            selection: None,
            transient: Transient::default(),
            last_repeat: None,
            copied: Default::default(),
            layouts: Default::default(),
            fractions: Default::default(),
            tool: None,
            hotbar: HotbarState::default(),
            color: 0,
            fill: FillItem::Text,
            signature: store::load_signature(&store::data_dir()),
            hover: None,
            previous: None,
            parked: None,
            chooser: None,
            loading: None,
            printing: None,
            overview: None,
            hint_references: Vec::new(),
            undo,
            redo,
            form: FormState::fresh(),
            image: crate::image::State::default(),
            jumps,
            jump_index,
            portal_window: false,
            fullscreen: config.view.fullscreen,
            presentation: None,
            return_to: None,
            info_extra: None,
            message: None,
            message_severity: Severity::Info,
            block_timers: Vec::new(),
            message_log: Vec::new(),
            watcher,
            config,
        };
        if blank {
            app.set_title(&cc.egui_ctx);
            let recent = store::recent_documents();
            if !recent.is_empty() {
                app.mode = Mode::Recent(app.recent_state(recent));
            }
        }
        let problems = startup_problems(warning, key_errors);
        if let Some(load) = &load_warning {
            app.log_message(load);
        }
        app.report_problems(load_warning.as_deref(), &problems);
        app
    }

    /// Shows a message in the status bar for a while.
    pub fn say(&mut self, text: impl Into<String>) {
        self.say_as(Severity::Info, text);
    }

    /// Shows a message about something that may not be what was meant.
    pub fn warn(&mut self, text: impl Into<String>) {
        self.say_as(Severity::Warn, text);
    }

    /// Shows a message about something that failed.
    pub fn error(&mut self, text: impl Into<String>) {
        self.say_as(Severity::Error, text);
    }

    fn say_as(&mut self, severity: Severity, text: impl Into<String>) {
        let text = text.into();
        self.log_message(&text);
        self.message = Some((text, Instant::now()));
        self.message_severity = severity;
    }

    /// Adds a message to the session log that `:messages` shows, dropping the oldest ones past `MESSAGE_LOG`.
    fn log_message(&mut self, text: &str) {
        push_message(&mut self.message_log, chrono::Local::now().format("%H:%M:%S").to_string(), text, MESSAGE_LOG);
    }

    /// Logs every problem and shows the summary of them in the status bar, after the already logged `load_warning`.
    fn report_problems(&mut self, load_warning: Option<&str>, problems: &[String]) {
        for problem in problems {
            self.log_message(problem);
        }
        if let Some(summary) = startup_status(load_warning, problems) {
            self.message = Some((summary, Instant::now()));
            self.message_severity = Severity::Warn;
        }
    }

    /// How much longer the message stays in a block with this timeout in milliseconds: nothing without a message, and
    /// for ever while it says that a document is loading.
    pub fn message_left(&self, timeout: u32, now: Instant) -> Duration {
        if self.loading_message().is_some() {
            return Duration::MAX;
        }
        self.message.as_ref().map_or(Duration::ZERO, |(_, at)| crate::status::time_left(timeout, now.saturating_duration_since(*at)))
    }

    /// The last message, whether or not the status bar still shows it.
    pub fn message(&self) -> &str {
        self.message.as_ref().map_or("", |(text, _)| text)
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Writes what is kept for the document.
    pub fn save(&mut self) {
        self.side = self.live_side();
        if let Err(e) = save_sidecar(self.locked, &self.store, &self.side) {
            self.error(format!("couldn't save: {e}"));
        }
        self.dirty = false;
        self.last_save = Instant::now();
    }

    /// The sidecar as it is now: the saved one with the current place, zoom, jump and undo history.
    pub fn live_side(&self) -> Sidecar {
        let mut side = self.side.clone();
        let (anchor, zoom) = match &self.presentation {
            Some(presentation) => presentation.kept_place(),
            None => (self.view.anchor(&self.doc.layout), self.view.zoom),
        };
        side.anchor = Some(anchor);
        side.zoom = Some(zoom);
        side.rotation = self.doc.layout.rotation;
        (side.jumps, side.jump_index) = store::capped_jumps(&self.jumps, self.jump_index);
        side.undo = store::capped_edits(&self.undo, self.config.undo_history);
        side.redo = store::capped_edits(&self.redo, self.config.undo_history);
        side
    }

    /// Sets up the view on the first frame, when the window's size is known.
    fn start(&mut self) {
        self.started = true;
        // Behind the password menu the page asked for isn't there yet.
        let page = if self.locked { None } else { self.start_page.take() };
        self.fit = first_view(&mut self.view, &self.doc.layout, &self.side, &self.config, self.fit, page);
        if self.fit.is_some() {
            self.zoom_changed = Instant::now();
        }
        self.render_zoom = self.view.zoom;
    }

    /// Fits the current page to the window, if a fit is on.
    pub fn apply_fit(&mut self) {
        let Some(fit) = self.fit else { return };
        let zoom = fit_zoom(fit, &self.view, &self.doc.layout, &self.config);
        self.view.set_zoom(zoom, &self.doc.layout);
        self.zoom_changed = Instant::now();
    }

    /// Starts opening `path`, to replace the document once it is read; `after` says what was asked.
    pub fn open(&mut self, ctx: &egui::Context, path: &Path, after: After) {
        let same_file = Some(path) == self.doc.path() && !self.locked;
        let password = if same_file { self.doc.password().map(str::to_owned) } else { None };
        self.load(ctx, Source::File(path.to_owned()), None, password, after);
    }

    /// Reads a document on a thread, dropping any read still going on: the newest wins.
    fn load(&mut self, ctx: &egui::Context, source: Source, kept: Option<Arc<Vec<u8>>>, password: Option<String>, after: After) {
        let (theme, gap) = (self.render_theme(), self.config.view.page_gap);
        let request = Request { source: source.clone(), after, theme: theme.clone(), gap };
        let read = move || {
            let stamp = source.path().and_then(stamp);
            let doc = Doc::open_keyed(&source, kept.as_ref(), password.as_deref(), &theme, gap);
            Loaded { stamp, doc }
        };
        let repaint = ctx.clone();
        self.drop_load();
        match Task::spawn(request, Instant::now(), read, move || repaint.request_repaint()) {
            Ok(task) => self.loading = Some(task),
            Err(e) => self.load_failed(after, format!("couldn't start loading: {e}")),
        }
    }

    /// Whether something is unfinished that switching documents would lose: a mode's, or a line being drawn.
    pub fn holds_load(&self) -> bool {
        holds_load(&self.mode) || self.transient.stroke.is_some()
    }

    /// Gives up the read still going on. A reload given up is still owed.
    fn drop_load(&mut self) {
        if self.loading.take().is_some_and(|task| matches!(task.data.after, After::Reload | After::Watched)) {
            self.watcher.doc_changed.store(true, Ordering::Release);
        }
    }

    /// Switches to the document being opened once it is read, unless what asked for it was closed. While
    /// something is unfinished the result waits, and this says so.
    fn pump_load(&mut self, ctx: &egui::Context) -> bool {
        let abandoned = self.loading.as_ref().is_some_and(|task| match task.data.after {
            After::Recent { .. } => !matches!(self.mode, Mode::Recent(_)),
            After::Password => !matches!(&self.mode, Mode::Password(s) if s.purpose == Purpose::Open),
            After::Command | After::Reload | After::Watched => false,
        });
        if abandoned {
            self.drop_load();
        }
        let held = self.loading.is_some() && self.holds_load();
        if !held && let Some((request, result)) = Task::poll(&mut self.loading) {
            match result.map(|loaded| (loaded.stamp, loaded.doc)) {
                Ok((stamp, Ok((doc, key)))) => self.switch_to(ctx, request, doc, key, stamp),
                Ok((_, Err(OpenFailure::NeedsPassword))) => self.load_locked(&request, None),
                Ok((_, Err(OpenFailure::WrongPassword))) => self.load_locked(&request, Some("wrong password")),
                Ok((_, Err(OpenFailure::Other(e)))) | Err(e) => self.load_failed(request.after, e),
            }
            // The file watcher was passed over while this was being read.
            ctx.request_repaint();
        }
        if let Some(wait) = self.loading.as_mut().and_then(|task| task.tick(Instant::now())) {
            ctx.request_repaint_after(wait);
        }
        held
    }

    /// What the status bar says while a document takes a while to open.
    pub fn loading_message(&self) -> Option<String> {
        self.loading.as_ref().filter(|task| task.slow).map(|task| format!("loading {}...", task.data.source.name()))
    }

    /// Shows the document read for `request`, whose file was at `read_at` when it was read.
    fn switch_to(&mut self, ctx: &egui::Context, request: Request, mut doc: Doc, key: String, read_at: Stamp) {
        let same_file = request.source == self.doc.source && !self.locked;
        // The colours and the gap may have changed while it was read.
        let colours = |theme: &Theme| (theme.page, theme.page_text, theme.recolor);
        let theme = self.render_theme();
        if colours(&request.theme) != colours(&theme) {
            doc.apply_theme(&theme);
        }
        let gap = self.config.view.page_gap;
        if request.gap != gap {
            doc.layout = Layout::new(doc.info.pages.iter().map(|p| [p.width, p.height]).collect(), gap);
        }
        self.install_cached(ctx, doc, key, same_file, None);
        // The watcher only sees changes from now on.
        if !same_file && request.source.path().and_then(stamp) != read_at {
            self.watcher.doc_changed.store(true, Ordering::Release);
            ctx.request_repaint();
        }
        match request.after {
            After::Reload => self.say("reloaded"),
            After::Recent { clicked } => self.transient.choice_closed = clicked,
            After::Command | After::Watched | After::Password => {}
        }
    }

    /// The document read for `request` wants a password, or another one.
    fn load_locked(&mut self, request: &Request, notice: Option<&str>) {
        if matches!(request.after, After::Password) {
            return self.password_notice("wrong password".to_owned());
        }
        let Some(path) = request.source.path() else { return };
        self.transient.recent_return = matches!(request.after, After::Recent { .. });
        self.ask_password(path, notice);
    }

    /// Says why a document didn't open, where it was asked for.
    fn load_failed(&mut self, after: After, e: String) {
        match after {
            After::Password => self.password_notice(e),
            After::Reload | After::Watched => self.error(format!("reload failed: {e}")),
            After::Command => self.error(e),
            After::Recent { .. } => {
                self.error(e);
                if let Mode::Recent(state) = &mut self.mode {
                    state.typed.clear();
                }
            }
        }
    }

    /// Opens the password menu for `path`, over what is open.
    fn ask_password(&mut self, path: &Path, notice: Option<&str>) {
        self.pending.clear();
        self.transient.toc_waiting = false;
        self.mode = Mode::Password(PasswordState::new(path.to_owned(), notice));
    }

    /// Tries what was typed in the password menu: the document opens, or the menu says why not.
    pub fn password_submit(&mut self, ctx: &egui::Context) {
        let Mode::Password(state) = &self.mode else { return };
        if let Purpose::Owner { job, target, force } = state.purpose.clone() {
            return self.owner_submit(job, target, force, state.field.text.clone());
        }
        if state.purpose != Purpose::Open {
            return self.new_password_submit();
        }
        let (source, kept, password) = (state.source.clone(), state.kept.clone(), state.field.text.clone());
        self.load(ctx, source, kept, Some(password), After::Password);
    }

    fn password_notice(&mut self, notice: String) {
        if let Mode::Password(state) = &mut self.mode {
            state.notice = Some(notice);
        }
    }

    /// The owner password of the document was typed: the copy is written, or the new password asked for.
    fn owner_submit(&mut self, job: Job, target: PathBuf, force: bool, owner: String) {
        if let Err(e) = crate::protect::check_owner(self.doc.bytes.clone(), self.doc.password(), &owner) {
            return self.password_notice(e);
        }
        match job {
            Job::Protect => self.mode = Mode::Password(PasswordState::new_password(target, force, Some(owner), None)),
            Job::Unprotect => self.write_copy(Job::Unprotect, &target, force, Some(&owner), ""),
        }
    }

    /// The new password was typed, or typed again.
    fn new_password_submit(&mut self) {
        let Mode::Password(state) = &self.mode else { return };
        match state.entered() {
            Entered::Notice(notice) => self.password_notice(notice),
            Entered::Next(next) => self.mode = Mode::Password(next),
            Entered::Write { target, force, owner, password } => self.write_copy(Job::Protect, &target, force, owner.as_deref(), &password),
        }
    }

    /// Closes the password menu: a file picked from the recent list returns to it; otherwise the open
    /// document stays, and with none the window closes, unless it shows the blank page.
    pub fn password_cancel(&mut self, ctx: &egui::Context) {
        let opening = matches!(&self.mode, Mode::Password(s) if s.purpose == Purpose::Open);
        if opening && std::mem::take(&mut self.transient.recent_return) {
            self.mode = Mode::Normal;
            self.open_recent();
        } else if self.locked && !self.blank && opening {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
        } else {
            self.mode = Mode::Normal;
        }
    }

    /// Goes back to the parked document if it is the one `path` names and its file has not changed since.
    pub fn unpark(&mut self, ctx: &egui::Context, path: &Path) -> bool {
        let Some(parked) = self.parked.take_if(|p| p.doc.path() == Some(path) && p.modified.is_some() && p.modified == modified(path)) else {
            return false;
        };
        self.drop_load();
        self.install_cached(ctx, parked.doc, parked.key, false, Some(parked.cache));
        true
    }

    /// Makes `doc`, whose contents have the store key `key`, the document shown. `same_file` keeps the view, as
    /// for a reload. The pages already rendered in `cache` are shown when there are some.
    fn install_cached(&mut self, ctx: &egui::Context, doc: Doc, key: String, same_file: bool, cache: Option<TileCache>) {
        self.leave_edit();
        let left_key = self.store.key().to_owned();
        // A change to the file being left that was not looked at yet.
        let stale = self.watcher.doc_changed.load(Ordering::Acquire);
        let source = doc.source.clone();
        // Another document starts with the window as it was, not as the presentation made it.
        if !same_file {
            self.end_presentation(ctx);
        }
        self.save();
        self.locked = false;
        self.blank = false;
        if same_file {
            self.store = match self.store.clone().moved_to(key, &self.side) {
                Ok(moved) => moved,
                Err(e) => {
                    self.error(format!("couldn't save: {e}"));
                    self.store.clone()
                }
            };
            self.search = self.search.take().filter(|s| s.label.is_none()).map(|s| s.restarted(doc.layout.len()));
            (self.jumps, self.jump_index) = store::restored_jumps(&self.jumps, self.jump_index, doc.layout.len());
        } else {
            self.store = self.store.rekeyed(key);
            let (side, warning) = self.store.load(source.path());
            self.side = side;
            self.search = None;
            (self.jumps, self.jump_index) = store::restored_jumps(&self.side.jumps, self.side.jump_index, doc.layout.len());
            self.undo = std::mem::take(&mut self.side.undo);
            self.redo = std::mem::take(&mut self.side.redo);
            self.started = false;
            self.fit = Some(Fit::Width);
            // A document with no saved place starts at the top, not where the last one was.
            self.view.y = 0.0;
            self.view.x = 0.0;
            if let Some(path) = source.path() {
                store::remember_document(path);
            }
            self.watcher.follow(source.path().unwrap_or(Path::new("")));
            // A change flagged for the old file says nothing about this one.
            self.watcher.doc_changed.store(false, Ordering::Release);
            if let Some(warning) = warning {
                self.warn(warning);
            }
        }
        // A reload keeps the rotation it had, even if it was not saved yet.
        let rotation = if same_file { self.doc.layout.rotation } else { self.side.rotation };
        self.clear_selection();
        // A portal half made starts in the document left, so only a reload keeps it.
        let pending_portal = self.transient.pending_portal.take().filter(|_| same_file);
        self.transient = Transient { pending_portal, ..Transient::default() };
        self.overview = None;
        self.view.zoom_hold = None;
        self.mode = Mode::Normal;
        self.pending.clear();
        self.previous = alternate_after(self.previous.take(), self.doc.path(), doc.path(), same_file);
        let mut left = std::mem::replace(&mut self.doc, doc);
        let rendered = std::mem::replace(&mut self.cache, cache.unwrap_or_default());
        // Only the document `alternate_file` goes back to is worth keeping.
        self.parked = match left.path() {
            Some(path) if !same_file && self.previous.as_deref() == Some(path) => {
                // Nothing it was asked for is needed while it is aside.
                let at = if stale { None } else { modified(path) };
                left.release_render_pool(&self.render_theme());
                left.reader.set_queue(Vec::new());
                Some(Parked { modified: at, doc: left, key: left_key, cache: rendered })
            }
            _ => None,
        };
        self.doc.layout.set_rotation(rotation.into());
        // A reload keeps the offset it had, even if it was not saved yet.
        self.doc.set_label_offset(self.side.label_offset);
        // A reload keeps the live state: a toggle is in `self.side` before it is saved.
        self.doc.layout.set_two_page(self.two_page_on(), self.cover_on());
        self.form = FormState::fresh();
        self.forget_queue();
        self.view.clamp(&self.doc.layout);
        self.set_title(ctx);
    }

    /// Forgets everything rendered, for a new document or new colours.
    pub fn reset_rendering(&mut self) {
        self.cache.clear();
        // Its pages were rendered in the old colours.
        self.parked = None;
        self.forget_queue();
    }

    /// Asks the render workers for everything again, whatever they were sent.
    pub fn forget_queue(&mut self) {
        self.queued.clear();
        self.queued_text.clear();
        self.slow_pages.clear();
    }

    pub fn set_title(&self, ctx: &egui::Context) {
        let title = if self.blank { "yavcpdf".to_owned() } else { format!("{} - yavcpdf", self.doc.file_name()) };
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Title(title));
    }

    /// Picks up a changed config file.
    fn reload_config(&mut self, ctx: &egui::Context) {
        let (mut config, warning) = match Config::load() {
            Ok(loaded) => loaded,
            Err(e) => return self.report_problems(None, &[e]),
        };
        // The gap between pages and the colours may change, which the parked document was laid out and rendered with.
        self.parked = None;
        if let Some(warning) = warning {
            self.report_problems(None, &[warning]);
            return;
        }
        // A theme picked by key survives a reload that doesn't change the theme in the file.
        let file_theme = std::mem::replace(&mut self.file_theme, config.theme.clone());
        if config.theme == file_theme && config.themes.contains_key(&self.config.theme) {
            config.theme.clone_from(&self.config.theme);
        }
        let pages_changed = {
            let (old, new) = (self.config.active_theme(), config.active_theme());
            let recolor = |theme: &crate::config::Theme| crate::actions::effective_recolor(self.recolor, theme.recolor);
            (old.page, old.page_text, recolor(old)) != (new.page, new.page_text, recolor(new))
        };
        let font_changed = (&self.config.font, self.config.font_size) != (&config.font, config.font_size);
        let (keymap, errors) = Keymap::new(&config.keys, &crate::websearch::bindings(&config.web_search));
        self.keymap = keymap;
        self.pending.clear();
        self.config = config;
        if (self.doc.layout.two_page, self.doc.layout.cover_alone) != (self.two_page_on(), self.cover_on()) {
            self.refresh_pages();
        }
        if font_changed {
            crate::chrome::apply_font(ctx, &self.config);
            self.wrap_cache.get_mut().clear();
        }
        if pages_changed {
            self.doc.apply_theme(&self.render_theme());
            self.reset_rendering();
        }
        self.color = self.color.min(self.config.hotbar.colors.len() - 1);
        if errors.is_empty() {
            self.say("config reloaded");
        } else {
            self.report_problems(None, &errors);
        }
    }

    fn poll_watcher(&mut self, ctx: &egui::Context) {
        if self.watcher.config_changed.swap(false, Ordering::AcqRel) {
            self.reload_config(ctx);
        }
        // Behind the password menu there is nothing to reload; the change is looked at once it closes, and
        // one made while a document is being opened once that is over.
        if self.loading.is_none() && !matches!(self.mode, Mode::Password(_)) && self.watcher.doc_changed.swap(false, Ordering::AcqRel) {
            let Some(path) = self.doc.path().map(Path::to_owned) else { return };
            // A broken file is usually a build in progress: keep showing what is open.
            self.open(ctx, &path, After::Watched);
        }
    }

    /// Takes in rendered tiles and text.
    fn receive(&mut self, ctx: &egui::Context) {
        let mut uploaded = 0;
        while uploaded < UPLOAD_BYTES_PER_FRAME {
            let Some(done) = self.doc.pool.try_recv() else { break };
            let request = done.request;
            let key = TileKey::new(request.page, request.scale, request.tile);
            if done.error.is_some() || done.width == 0 || done.height == 0 {
                self.cache.mark_failed(key);
                continue;
            }
            if done.millis >= SLOW_MILLIS {
                self.slow_pages.insert(request.page);
            }
            let size = [done.width as usize, done.height as usize];
            uploaded += size[0].saturating_mul(size[1]).saturating_mul(4);
            let texture = ctx.load_texture("tile", texture_image(size, done.rgba), egui::TextureOptions::LINEAR);
            self.cache.insert(key, texture, done.width, done.height);
        }
        self.doc.take_text();
    }

    /// Has pages that have arrived searched, nearest first, takes in the matches and settles a waiting jump.
    fn pump_search(&mut self) {
        // The search waits behind the presentation, which would have it move the view.
        if self.presentation.is_some() {
            return;
        }
        let first = self.view.current_page(&self.doc.layout);
        self.scanner.pump(self.search.as_mut(), &self.doc.text, first, SEARCH_BUDGET);
        let Some(search) = self.search.as_mut() else { return };
        let layout = &self.doc.layout;
        let shown = crate::search::shown_top_left(layout);
        let settled = search.settle(self.view.anchor(layout), (layout.rotation != 0).then_some(&shown as _));
        if let Some(origin) = settled.back {
            self.view.go_to(&self.doc.layout, origin);
        }
        if let Some((page, rect)) = settled.reveal {
            self.view.reveal(&self.doc.layout, page, rect, self.config.view.follow_centred);
        }
    }

    /// Whether a search or a reference jump, or the table of contents, waits for the text of the whole document.
    fn waiting_for_text(&self) -> bool {
        self.search.as_ref().is_some_and(|s| !s.is_complete())
            || self.transient.smart.is_some()
            || self.transient.toc_waiting && self.doc.contents.is_empty()
            || matches!(&self.mode, Mode::Hint(h) if h.purpose == crate::hint::Purpose::References)
            // One of these is likely to be followed next. Without reading ahead, the text is left until it is.
            || self.config.view.prefetch_text && matches!(&self.mode, Mode::Hint(h) if h.follows_references())
    }

    /// The pages whose text is wanted, most urgent first. Reading the rest of the document comes last,
    /// and is always on with `prefetch_text`, or else only while a search or smart lookup waits.
    fn wanted_text(&self) -> Vec<usize> {
        let layout = &self.doc.layout;
        let sweep = self.config.view.prefetch_text || self.waiting_for_text();
        if sweep && self.doc.text.iter().all(Option::is_some) {
            return Vec::new();
        }
        let contents: Vec<usize> = self.doc.contents.iter().map(|r| r.page).collect();
        text_order(&self.doc.text, self.view.visible_pages(layout), &contents, self.view.current_page(layout), sweep)
    }

    /// Hands the render workers this frame's requests, when they changed.
    fn send_requests(&mut self) {
        if self.wants != self.queued {
            self.doc.set_render_queue(self.wants.clone());
            self.queued = self.wants.clone();
        }
        let text = self.wanted_text();
        if text != self.queued_text {
            self.doc.reader.set_queue(text.clone());
            self.queued_text = text;
        }
    }

    /// Frees what the render workers keep once they have had nothing to do for a while. The pages drawn stay.
    fn release_idle_workers(&mut self, ctx: &egui::Context) {
        // `queued` empty means everything asked for has arrived, and a new pool agrees with it.
        let busy = !self.queued.is_empty();
        let theme = self.render_theme();
        if let Some(again) = self.doc.idle_render_pool(busy, &theme, Instant::now()) {
            ctx.request_repaint_after(again);
        }
    }

    /// Follows the zoom with the render scale once a held key has let go. A slow page showing waits
    /// longer, as it would never finish if every step restarted it.
    fn settle_zoom(&mut self, ctx: &egui::Context) {
        let waited = self.zoom_changed.elapsed();
        if waited < ZOOM_SETTLE {
            // Prefetching resumes when zooming stops.
            ctx.request_repaint_after(ZOOM_FOLLOW.saturating_sub(waited).max(Duration::from_millis(8)));
        }
        if self.render_zoom == self.view.zoom {
            return;
        }
        let slow = self.view.visible_pages(&self.doc.layout).any(|page| self.slow_pages.contains(&page));
        if waited >= if slow { ZOOM_SETTLE } else { ZOOM_FOLLOW } {
            self.render_zoom = self.view.zoom;
        }
    }

    fn housekeeping(&mut self, ctx: &egui::Context) {
        if self.dirty && self.last_save.elapsed() > SAVE_EVERY {
            self.save();
        } else if self.dirty {
            ctx.request_repaint_after(SAVE_EVERY);
        }
        let (fired, wait) = self.pending.tick(&self.keymap, Instant::now());
        if let Some((bound, count)) = fired {
            self.run_bound(ctx, bound, count);
        }
        if let Some(wait) = wait {
            ctx.request_repaint_after(wait);
        }
        self.cache.evict(self.config.view.texture_budget_mb.saturating_mul(1024 * 1024));
        // Workers can't wake the UI, so keep looking while anything is on its way.
        let searching = self.search.as_ref().is_some_and(|s| !s.is_complete());
        // Reading the rest of the text ahead of time is not urgent, so it is looked at less often.
        let urgent = searching
            || self.transient.smart.is_some()
            || self.transient.toc_waiting
            || matches!(&self.mode, Mode::Hint(state) if !state.ready && state.purpose.needs_text())
            || self.view.visible_pages(&self.doc.layout).any(|page| self.doc.text[page].is_none());
        let prefetch = self.config.view.prefetch_text;
        let hurried = !prefetch || urgent || self.waiting_for_text();
        if !self.queued.is_empty() || hurried && !self.queued_text.is_empty() || searching {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if !self.queued_text.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.doc.reading_structure() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// Takes in the document's structure once it has arrived.
    fn pump_structure(&mut self) {
        if let Some(Some(warning)) = self.doc.receive_structure() {
            self.warn(warning);
        }
    }

    /// Waits for the document's structure, for what needs its labels, outline, links or notes. False, after a warning
    /// that stays in the status bar, when it couldn't be read.
    pub fn finish_structure(&mut self) -> bool {
        let Some(warning) = self.doc.finish_structure() else { return true };
        self.warn(warning);
        false
    }

    /// Follows a change of the view's size since it was last laid out, leaving out presenting, which has its own view.
    fn follow_resize(&mut self, size: Vec2) {
        let (old_size, old_bar) = self.framed;
        if old_size == size {
            return;
        }
        let bar_toggled = old_bar != self.statusbar_visible;
        let old_view = View { rect: Rect::from_min_size(self.view.rect.min, old_size), ..self.view };
        let was = old_view.anchor(&self.doc.layout);
        if needs_refit(self.fit, old_size, size) {
            self.apply_fit();
        } else if bar_toggled || self.fit == Some(Fit::Width) {
            // What zooming held was the middle of the old height: the next fit or zoom would move the page to it.
            self.view.zoom_hold = None;
        }
        // The bar only covers or uncovers the bottom: the page stays, even past the end of the document, until it is moved.
        if !bar_toggled {
            self.view.clamp(&self.doc.layout);
        }
        // Moved by the window, not the user: a waiting search still goes back to where it started.
        if let Some(search) = self.search.as_mut() {
            search.refitted(was, self.view.anchor(&self.doc.layout));
        }
    }

    /// Lays out the frame: the view, and the status bar under it.
    fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let area = ctx.content_rect();
        let rect = view_rect(area, self.statusbar_visible, &self.config);
        let resized = self.view.rect.size() != rect.size();
        self.view.rect = rect;
        if !std::mem::replace(&mut self.window_saved, true) {
            let window = store::Window { size: area.size().into(), pixels_per_point: ctx.pixels_per_point() };
            // Off the UI thread: the write waits for the disk. One cut short only costs the next launch its guess.
            let dir = self.store.dir().to_owned();
            std::thread::spawn(move || store::remember_window(&dir, window));
        }
        if !self.started {
            self.start();
        } else if self.presentation.is_none() {
            self.follow_resize(rect.size());
        }
        if self.presentation.is_none() {
            self.framed = (rect.size(), self.statusbar_visible);
        }
        ui.painter().rect_filled(area, 0.0, self.config.active_theme().background.egui());
        if self.presentation.is_some() {
            return self.present_frame(ui);
        }
        self.settle_return(&ctx, resized);
        self.pointer(ui);
        self.draw_document(ui);
        self.draw_chrome(ui, Rect::from_min_max(pos2(area.min.x, rect.max.y), area.max));
    }
}

/// The pages without text, most urgent first: those showing and one beyond, then the contents, then
/// with `sweep` the rest from `current` on, wrapping around. Each page comes once.
fn text_order(text: &[Option<Arc<PageText>>], shown: std::ops::RangeInclusive<usize>, contents: &[usize], current: usize, sweep: bool) -> Vec<usize> {
    let count = text.len();
    let mut seen = vec![false; count];
    let mut wanted = Vec::new();
    let mut want = |page: usize| {
        if page < count && text[page].is_none() && !seen[page] {
            seen[page] = true;
            wanted.push(page);
        }
    };
    (shown.start().saturating_sub(1)..=(*shown.end() + 1).min(count.saturating_sub(1))).for_each(&mut want);
    contents.iter().for_each(|&page| want(page));
    if sweep && count > 0 {
        (0..count).for_each(|step| want((current + step) % count));
    }
    wanted
}

/// A rendered raster as texture data. Its words are premultiplied RGBA bytes, which is exactly what
/// `Color32`s are, so the buffer becomes the image without touching a pixel on the UI thread.
fn texture_image(size: [usize; 2], pixels: Pixels) -> egui::ColorImage {
    match bytemuck::allocation::try_cast_vec::<u32, egui::Color32>(pixels.into_words()) {
        Ok(colors) if colors.len() == size[0].saturating_mul(size[1]) => egui::ColorImage::new(size, colors),
        Ok(colors) => egui::ColorImage::from_rgba_premultiplied(size, bytemuck::cast_slice(&colors)),
        Err((_, words)) => egui::ColorImage::from_rgba_premultiplied(size, bytemuck::cast_slice(&words)),
    }
}

impl eframe::App for App {
    /// Runs while the window is hidden too, where `ui` does not: an image that is to be saved is saved there as well.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump_image(ctx);
        self.pump_print();
        // Here too, so that a hidden window's workers are released.
        self.release_idle_workers(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_watcher(&ctx);
        self.receive(&ctx);
        self.cache.next_frame();
        self.wants.clear();
        let events = ctx.input(|i| i.events.clone());
        self.keys(&ctx, &events);
        self.glide_block(&ctx);
        self.wheel(&ctx, &events);
        self.pump_search();
        self.pump_structure();
        // The printed contents tell where a reference leads.
        self.pump_contents();
        self.pump_smart();
        self.pump_chooser(&ctx);
        let load_held = self.pump_load(&ctx);
        self.pump_form(&ctx);
        self.pump_image(&ctx);
        self.prepare_hints();
        self.settle_zoom(&ctx);
        self.frame(ui);
        self.portal_viewport(&ctx);
        // What held a finished load may have ended since, as by a click: another frame picks it up.
        if load_held && !self.holds_load() {
            ctx.request_repaint();
        }
        self.send_requests();
        // Again after the requests are sent: nothing may wake the app once the last of them is in.
        self.release_idle_workers(&ctx);
        self.housekeeping(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.leave_edit();
        self.save();
        self.finish_image();
        self.finish_print();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let [r, g, b] = self.config.active_theme().background.rgb();
        [f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0]
    }
}

#[cfg(test)]
mod hotbar_tests {
    use super::{FieldSign, FillItem, HotbarState, PlaceItem};
    use crate::store::MarkKind;

    #[test]
    fn a_field_offset_is_the_move_from_its_bottom_left() {
        let field = FieldSign { rect: [10.0, 20.0, 110.0, 60.0], old: None };
        assert_eq!(field.offset([10.0, 60.0]), [0.0, 0.0], "the start point is no move");
        assert_eq!(field.offset([15.5, 50.0]), [5.5, -10.0]);
        assert_eq!(field.offset([0.0, 70.0]), [-10.0, 10.0]);
    }

    #[test]
    fn only_the_mark_items_are_placed_as_marks() {
        assert_eq!(PlaceItem::Fill(FillItem::Check).mark(), Some(MarkKind::Check));
        assert_eq!(PlaceItem::Fill(FillItem::Cross).mark(), Some(MarkKind::Cross));
        assert_eq!(PlaceItem::Fill(FillItem::Dot).mark(), Some(MarkKind::Dot));
        assert_eq!(PlaceItem::Fill(FillItem::Line).mark(), Some(MarkKind::Line));
        for item in [PlaceItem::Note, PlaceItem::Fill(FillItem::Text), PlaceItem::Fill(FillItem::Date), PlaceItem::Fill(FillItem::Sign)] {
            assert_eq!(item.mark(), None, "{item:?}");
        }
    }

    #[test]
    fn pad_undo_removes_one_stroke_at_a_time() {
        let mut pad = super::SignPad { strokes: vec![vec![[0.0, 0.0]], vec![[0.1, 0.1]]], drawing: true, ..Default::default() };
        pad.undo_stroke();
        assert_eq!(pad.strokes.len(), 1);
        assert!(!pad.drawing);
        assert!(pad.wait_for_release);
        pad.undo_stroke();
        pad.undo_stroke();
        assert!(pad.strokes.is_empty());
    }

    #[test]
    fn pad_undo_waits_for_release_only_when_drawing() {
        let mut pad = super::SignPad { strokes: vec![vec![[0.0, 0.0]]], ..Default::default() };
        pad.undo_stroke();
        assert!(!pad.wait_for_release);
    }

    #[test]
    fn toggle_without_a_tool_shows_and_hides() {
        let mut h = HotbarState::default();
        assert!(!h.visible(false));
        h.toggle(false);
        assert!(h.visible(false));
        h.toggle(false);
        assert!(!h.visible(false));
    }

    #[test]
    fn picking_a_tool_shows_and_toggle_hides_it_keeping_the_tool() {
        let mut h = HotbarState::default();
        h.tool_picked();
        assert!(h.visible(true));
        h.toggle(true);
        assert!(!h.visible(true));
        h.toggle(true);
        assert!(h.visible(true));
    }

    #[test]
    fn picking_again_shows_a_hidden_hotbar() {
        let mut h = HotbarState::default();
        h.tool_picked();
        h.toggle(true);
        h.tool_picked();
        assert!(h.visible(true));
    }

    #[test]
    fn dropping_the_tool_returns_to_the_last_tt_choice() {
        let mut h = HotbarState::default();
        h.tool_picked();
        h.toggle(true);
        h.tool_dropped();
        assert!(!h.visible(false));
        h.toggle(false);
        h.tool_picked();
        h.toggle(true);
        h.tool_dropped();
        assert!(!h.visible(false));
    }

    #[test]
    fn show_pick_hide_drop_leaves_it_hidden() {
        let mut h = HotbarState::default();
        h.toggle(false);
        h.tool_picked();
        assert!(h.visible(true));
        h.toggle(true);
        assert!(!h.visible(true));
        h.tool_dropped();
        assert!(!h.visible(false));
    }

    #[test]
    fn pick_hide_show_drop_leaves_it_visible() {
        let mut h = HotbarState::default();
        h.tool_picked();
        h.toggle(true);
        h.toggle(true);
        assert!(h.visible(true));
        h.tool_dropped();
        assert!(h.visible(false));
    }
}

#[cfg(test)]
mod password_tests {
    use super::{Entered, PasswordState, Purpose, Sidecar, Store, save_sidecar};
    use crate::protect::Job;
    use std::path::PathBuf;

    fn typed(mut state: PasswordState, text: &str) -> PasswordState {
        state.field.insert(text);
        state
    }

    fn target() -> PathBuf {
        PathBuf::from("/a/b/copy.pdf")
    }

    #[test]
    fn each_purpose_has_its_title_and_hint() {
        let owner = PasswordState::owner(crate::doc::Source::File(PathBuf::from("/a/b/doc.pdf")), Job::Protect, target(), false);
        assert_eq!(owner.title(), "doc.pdf");
        assert_eq!(owner.hint(), "owner password");
        let new = PasswordState::new_password(target(), false, None, None);
        assert_eq!((new.title().as_str(), new.hint()), ("copy.pdf", "new password"));
        let Entered::Next(confirm) = typed(new, "pw").entered() else { panic!("no confirmation") };
        assert_eq!((confirm.title().as_str(), confirm.hint()), ("copy.pdf", "type it again"));
        assert_eq!(PasswordState::new(PathBuf::from("/a/x.pdf"), None).purpose, Purpose::Open);
    }

    #[test]
    fn a_new_password_is_typed_twice_and_not_empty() {
        let new = PasswordState::new_password(target(), false, Some("owner".to_owned()), None);
        let Entered::Next(again) = new.entered() else { panic!("empty goes on") };
        assert_eq!(again.notice.as_deref(), Some("the password is empty"));
        assert_eq!((again.title().as_str(), again.hint()), ("copy.pdf", "new password"));
        let Entered::Next(confirm) = typed(new, "pw").entered() else { panic!("no confirmation") };
        assert_eq!(confirm.notice, None);
        let Entered::Next(back) = typed(confirm.clone(), "other").entered() else { panic!("mismatch goes back") };
        assert_eq!(back.notice.as_deref(), Some("the passwords don't match"));
        assert!(matches!(&back.purpose, Purpose::New { owner: Some(o), .. } if o == "owner"));
        assert!(back.field.text.is_empty());
        let Entered::Write { target: written, owner, password, .. } = typed(confirm, "pw").entered() else { panic!("matching writes") };
        assert_eq!((written, owner.as_deref(), password.as_str()), (target(), Some("owner"), "pw"));
    }

    #[test]
    fn a_password_that_prepares_to_nothing_is_empty() {
        // A soft hyphen: mapped to nothing by SASLprep.
        let new = typed(PasswordState::new_password(target(), false, None, None), "\u{00AD}");
        let Entered::Next(again) = new.entered() else { panic!("goes back") };
        assert_eq!(again.notice.as_deref(), Some("the password is empty"));
        assert!(matches!(again.purpose, Purpose::New { .. }));
    }

    #[test]
    fn the_force_of_the_command_reaches_the_write() {
        let new = typed(PasswordState::new_password(target(), true, None, None), "a");
        let Entered::Next(confirm) = new.entered() else { panic!("goes on") };
        let Entered::Write { force, .. } = typed(confirm, "a").entered() else { panic!("writes") };
        assert!(force);
    }

    #[test]
    fn no_purpose_prints_a_secret() {
        let secrets = ["s3cret-typed", "s3cret-first", "s3cret-owner"];
        let owner = Some(secrets[2].to_owned());
        let new = PasswordState::new_password(target(), false, owner.clone(), None);
        let confirm = PasswordState {
            purpose: Purpose::Confirm { target: target(), force: false, owner: owner.clone(), first: secrets[1].to_owned() },
            ..new.clone()
        };
        let ask = PasswordState::owner(crate::doc::Source::File(PathBuf::from("/a/doc.pdf")), Job::Unprotect, target(), false);
        let write = typed(confirm.clone(), secrets[1]).entered();
        for state in [new, confirm, ask, PasswordState::new(target(), None)] {
            let state = typed(state, secrets[0]);
            for shown in [format!("{state:?}"), format!("{:?}", state.purpose), format!("{:?}", state.entered())] {
                assert!(secrets.iter().all(|s| !shown.contains(s)), "{shown}");
            }
        }
        let shown = format!("{write:?}");
        assert!(secrets.iter().all(|s| !shown.contains(s)), "{shown}");
    }

    #[test]
    fn the_protect_sequence_walks_from_new_to_write() {
        let owner = Some("s3cret-owner".to_owned());
        let new = PasswordState::new_password(target(), false, owner.clone(), None);
        assert_eq!((new.title().as_str(), new.hint()), ("copy.pdf", "new password"));
        let Entered::Next(empty) = new.entered() else { panic!("empty gives a notice") };
        assert_eq!(empty.notice.as_deref(), Some("the password is empty"));
        assert_eq!((empty.title().as_str(), empty.hint()), ("copy.pdf", "new password"));
        let Entered::Next(confirm) = typed(new, "a").entered() else { panic!("a goes to confirm") };
        assert!(matches!(&confirm.purpose, Purpose::Confirm { first, .. } if first == "a"));
        assert_eq!((confirm.title().as_str(), confirm.hint()), ("copy.pdf", "type it again"));
        assert!(confirm.field.text.is_empty());
        let Entered::Next(back) = typed(confirm.clone(), "b").entered() else { panic!("mismatch goes back") };
        assert!(matches!(&back.purpose, Purpose::New { .. }));
        assert_eq!(back.notice.as_deref(), Some("the passwords don't match"));
        assert!(back.field.text.is_empty());
        assert_eq!((back.title().as_str(), back.hint()), ("copy.pdf", "new password"));
        let Entered::Write { target: t, owner: o, password, .. } = typed(confirm, "a").entered() else { panic!("match writes") };
        assert_eq!((t, o, password.as_str()), (target(), owner, "a"));
    }

    #[test]
    fn no_state_of_the_sequence_prints_what_was_typed_or_the_owner() {
        let secrets = ["zz-typed-1", "zz-owner-2"];
        let owner = Some(secrets[1].to_owned());
        let new = typed(PasswordState::new_password(target(), false, owner, None), secrets[0]);
        let Entered::Next(confirm) = new.entered() else { panic!("goes on") };
        let confirm = typed(confirm, secrets[0]);
        let write = confirm.entered();
        let Entered::Next(mismatch) = typed(PasswordState { field: Default::default(), ..confirm.clone() }, "other").entered() else {
            panic!("goes back")
        };
        for shown in [
            format!("{new:?}"),
            format!("{confirm:?}"),
            format!("{:?}", confirm.purpose),
            format!("{write:?}"),
            format!("{mismatch:?}"),
            format!("{:?}", mismatch.purpose),
        ] {
            assert!(secrets.iter().all(|s| !shown.contains(s)), "{shown}");
        }
    }

    #[test]
    fn a_locked_document_saves_nothing() {
        let dir = std::env::temp_dir().join(format!("yavcpdf-locked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(dir.clone(), "key".to_owned());
        let side = Sidecar::default();
        save_sidecar(true, &store, &side).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "locked must not write anything");
        save_sidecar(false, &store, &side).unwrap();
        assert!(std::fs::read_dir(&dir).unwrap().count() > 0, "unlocked saves");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_menu_names_the_file_and_never_prints_the_password() {
        let mut state = PasswordState::new(PathBuf::from("/a/b/secret.pdf"), Some("wrong password"));
        assert_eq!((state.title().as_str(), state.hint()), ("secret.pdf", "password"));
        state.field.insert("hunter2");
        let shown = format!("{state:?}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert_eq!(PasswordState::new(PathBuf::from("/a/b/x.pdf"), None).notice, None);
    }
}

#[cfg(test)]
mod locked_load_tests {
    use super::{Opened, Sidecar, Store, read_pdf, save_sidecar};
    use crate::config::Config;
    use crate::doc::{Doc, OpenFailure, Source, placeholder_pdf};
    use crate::store;
    use pdfcraft_cos::{Algorithm, Document, NewEncryption, SaveOptions, write_full};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    fn encrypted_bytes(password: &str) -> Vec<u8> {
        let mut doc = Document::open(Arc::new(placeholder_pdf())).unwrap();
        let encryption = NewEncryption {
            algorithm: Algorithm::Aes128,
            user_password: password,
            owner_password: "o",
            permissions: -4,
            encrypt_metadata: true,
            seed: [5; 32],
        };
        doc.set_encryption(&encryption).unwrap();
        write_full(&doc, &SaveOptions::default()).unwrap()
    }

    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        names.sort();
        names
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yavcpdf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_blank_page_is_one_page_with_no_password_menu_and_writes_nothing() {
        let data = scratch("blank-data");
        let config = Config::load_str("").unwrap();
        let opened = Opened::blank(data.clone(), &config).unwrap();
        assert!(opened.blank && opened.locked.is_none());
        assert_eq!(opened.doc.layout.len(), 1);
        assert!(listing(&data).is_empty(), "the blank page wrote {:?}", listing(&data));
    }

    #[test]
    fn loading_an_encrypted_file_without_its_password_is_locked_and_writes_nothing() {
        let dir = scratch("files");
        let data = scratch("files-data");
        let file = dir.join("secret.pdf");
        std::fs::write(&file, encrypted_bytes("pw")).unwrap();
        let config = Config::load_str("").unwrap();

        let opened = Opened::load_in(data.clone(), &file, None, &config).unwrap();
        let state = opened.locked.as_ref().expect("locked");
        assert_eq!(state.source, Source::File(file.clone()));
        assert_eq!(state.notice, None);
        assert_eq!(opened.doc.layout.len(), 1);
        assert_eq!(opened.doc.path(), Some(file.as_path()));
        assert!(opened.doc.password().is_none());
        assert_eq!(opened.side, Sidecar::default());
        assert!(opened.load_warning.is_none());

        let wrong = Opened::load_in(data.clone(), &file, Some("nope"), &config).unwrap();
        assert_eq!(wrong.locked.as_ref().unwrap().notice.as_deref(), Some("wrong password"));
        assert!(listing(&data).is_empty(), "a locked load wrote {:?}", listing(&data));

        let right = Opened::load_in(data.clone(), &file, Some("pw"), &config).unwrap();
        assert!(right.locked.is_none());
        assert_eq!(right.doc.password(), Some("pw"));
        assert_eq!(right.side.path, file.display().to_string());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_locked_store_is_keyed_by_the_placeholder_and_the_unlocked_one_by_the_real_file() {
        let dir = scratch("keys");
        let data = scratch("keys-data");
        let file = dir.join("secret.pdf");
        let bytes = encrypted_bytes("pw");
        std::fs::write(&file, &bytes).unwrap();
        let config = Config::load_str("").unwrap();
        let locked = Opened::load_in(data.clone(), &file, None, &config).unwrap();
        let unlocked = Opened::load_in(data.clone(), &file, Some("pw"), &config).unwrap();
        let real_key = store::content_key(&bytes);
        let placeholder_key = store::content_key(&placeholder_pdf());
        assert_ne!(real_key, placeholder_key);
        let side = Sidecar { path: "x".into(), ..Default::default() };
        save_sidecar(true, &Store::new(data.clone(), placeholder_key), &side).unwrap();
        assert!(listing(&data).is_empty());
        save_sidecar(false, &Store::new(data.clone(), real_key.clone()), &side).unwrap();
        assert_eq!(listing(&data), vec![format!("{real_key}.json")]);
        assert!(locked.locked.is_some() && unlocked.locked.is_none());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn an_encrypted_pdf_from_standard_input_opens_from_the_kept_bytes() {
        let data = scratch("stdin-pw-data");
        let config = Config::load_str("").unwrap();
        let bytes = Arc::new(encrypted_bytes("pw"));
        let opened = Opened::from_bytes_in(data.clone(), Source::Stdin, bytes.clone(), None, &config).unwrap();
        let state = opened.locked.as_ref().expect("locked");
        assert_eq!(state.source, Source::Stdin);
        assert_eq!((state.title().as_str(), state.hint()), ("stdin", "password"));
        let kept = state.kept.as_ref().expect("the bytes are kept");
        let theme = config.active_theme();
        let wrong = Doc::open_keyed(&state.source, Some(kept), Some("nope"), theme, 8.0);
        assert_eq!(wrong.err(), Some(OpenFailure::WrongPassword));
        let (right, _) = Doc::open_keyed(&state.source, Some(kept), Some("pw"), theme, 8.0).unwrap();
        assert_eq!(right.password(), Some("pw"));
        assert_eq!(right.source, Source::Stdin);
        assert!(listing(&data).is_empty(), "a locked load wrote {:?}", listing(&data));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_pdf_from_standard_input_keeps_a_sidecars_path() {
        let data = scratch("stdin-side-data");
        let config = Config::load_str("").unwrap();
        let bytes = Arc::new(placeholder_pdf());
        let key = store::content_key(&bytes);
        Store::new(data.clone(), key).save(&Sidecar { path: "/a/kept.pdf".into(), zoom: Some(2.0), ..Default::default() }).unwrap();
        let opened = Opened::from_bytes_in(data.clone(), Source::Stdin, bytes, None, &config).unwrap();
        assert_eq!(opened.side.path, "/a/kept.pdf");
        assert_eq!(opened.side.zoom, Some(2.0));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn empty_standard_input_is_an_error() {
        assert!(read_pdf(std::io::empty()).is_err());
        assert_eq!(read_pdf(&b"%PDF"[..]).unwrap(), b"%PDF");
    }

    #[test]
    fn a_garbage_file_is_an_error_not_a_locked_document() {
        let dir = scratch("garbage");
        let data = scratch("garbage-data");
        let file = dir.join("g.pdf");
        std::fs::write(&file, b"nope").unwrap();
        let config = Config::load_str("").unwrap();
        let e = Opened::load_in(data.clone(), &file, None, &config).err().unwrap();
        assert!(e.starts_with(&format!("{}: ", file.display())), "{e}");
        let missing = Opened::load_in(data.clone(), &dir.join("none.pdf"), None, &config).err().unwrap();
        assert!(missing.starts_with(&dir.display().to_string()), "{missing}");
        assert_eq!(OpenFailure::NeedsPassword.to_string(), "the document needs a password");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&data);
    }
}

#[cfg(test)]
mod text_order_tests {
    use super::*;

    fn pages(count: usize, have: &[usize]) -> Vec<Option<Arc<PageText>>> {
        (0..count).map(|page| have.contains(&page).then(|| Arc::new(PageText::default()))).collect()
    }

    #[test]
    fn showing_pages_come_first_then_contents_then_the_sweep_from_the_current_page() {
        let text = pages(10, &[]);
        assert_eq!(text_order(&text, 4..=5, &[0, 9], 4, true), [3, 4, 5, 6, 0, 9, 7, 8, 1, 2]);
    }

    #[test]
    fn the_sweep_wraps_and_skips_pages_already_read() {
        let text = pages(6, &[0, 5]);
        assert_eq!(text_order(&text, 3..=3, &[], 3, true), [2, 3, 4, 1]);
    }

    #[test]
    fn no_page_comes_twice() {
        let text = pages(8, &[]);
        let mut order = text_order(&text, 1..=2, &[2, 3, 3, 7], 2, true);
        order.sort_unstable();
        assert_eq!(order, (0..8).collect::<Vec<_>>());
    }

    #[test]
    fn without_a_sweep_only_showing_and_contents_pages_are_wanted() {
        let text = pages(10, &[]);
        assert_eq!(text_order(&text, 4..=5, &[9], 4, false), [3, 4, 5, 6, 9]);
    }

    #[test]
    fn one_page_is_a_trivial_sweep() {
        assert_eq!(text_order(&pages(1, &[]), 0..=0, &[], 0, true), [0]);
    }

    #[test]
    fn an_empty_document_wants_nothing() {
        assert!(text_order(&pages(0, &[]), 0..=0, &[], 0, true).is_empty());
        assert!(text_order(&pages(0, &[]), 0..=0, &[3], 5, false).is_empty());
    }

    #[test]
    fn showing_the_last_page_clamps_the_neighbour() {
        let text = pages(5, &[]);
        assert_eq!(text_order(&text, 4..=4, &[], 4, false), [3, 4]);
        assert_eq!(text_order(&text, 4..=4, &[], 4, true), [3, 4, 0, 1, 2]);
    }

    #[test]
    fn contents_pages_out_of_range_are_ignored() {
        let text = pages(4, &[]);
        assert_eq!(text_order(&text, 0..=0, &[7, 2, 99], 0, false), [0, 1, 2]);
    }

    #[test]
    fn a_current_page_out_of_range_still_covers_every_page_once() {
        let text = pages(5, &[]);
        let mut order = text_order(&text, 0..=0, &[], 12, true);
        order.sort_unstable();
        assert_eq!(order, [0, 1, 2, 3, 4]);
        assert_eq!(text_order(&text, 0..=0, &[], 4, true), [0, 1, 4, 2, 3]);
    }

    #[test]
    fn when_every_page_is_read_nothing_is_wanted() {
        let text = pages(6, &[0, 1, 2, 3, 4, 5]);
        assert!(text_order(&text, 2..=3, &[0, 5], 2, true).is_empty());
        assert!(text_order(&text, 2..=3, &[0, 5], 2, false).is_empty());
    }

    /// The algorithm `wanted_text` had before `text_order`.
    fn old_order(text: &[Option<Arc<PageText>>], shown: std::ops::RangeInclusive<usize>, contents: &[usize], from: usize, sweep: bool) -> Vec<usize> {
        let n = text.len();
        let missing = |page: &usize| text[*page].is_none();
        let (first, last) = (shown.start().saturating_sub(1), (*shown.end() + 1).min(n - 1));
        let mut wanted: Vec<usize> = (first..=last).filter(missing).collect();
        for page in contents.iter().copied().filter(missing) {
            if !wanted.contains(&page) {
                wanted.push(page);
            }
        }
        if sweep {
            for page in (0..n).map(|s| (from + s) % n).filter(missing) {
                if !wanted.contains(&page) {
                    wanted.push(page);
                }
            }
        }
        wanted
    }

    #[test]
    fn the_order_matches_the_old_algorithm() {
        let mut checked = 0;
        for n in 1..=9usize {
            for mask in [0u32, 0b1, 0b10101, 0b110011010, 0b111111111, 0b100000001] {
                let have: Vec<usize> = (0..n).filter(|p| mask >> p & 1 == 1).collect();
                let text = pages(n, &have);
                for a in 0..n {
                    for b in a..n {
                        for from in 0..n {
                            for contents in [vec![], vec![0], vec![n - 1, 0], vec![n / 2, n / 2, 1 % n]] {
                                for sweep in [false, true] {
                                    assert_eq!(
                                        text_order(&text, a..=b, &contents, from, sweep),
                                        old_order(&text, a..=b, &contents, from, sweep),
                                        "n={n} have={have:?} shown={a}..={b} contents={contents:?} from={from} sweep={sweep}"
                                    );
                                    checked += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 1000);
    }

    #[test]
    fn a_five_thousand_page_document_is_ordered_quickly() {
        let text = pages(5000, &[]);
        let contents: Vec<usize> = (0..200).collect();
        let start = std::time::Instant::now();
        let mut total = 0;
        for _ in 0..100 {
            total += text_order(&text, 2500..=2501, &contents, 2500, true).len();
        }
        let each = start.elapsed() / 100;
        println!("text_order on 5000 pages: {each:?} per call");
        assert_eq!(total, 5000 * 100);
        assert!(each < std::time::Duration::from_millis(50));
    }
}

#[cfg(test)]
mod problem_tests {
    use super::{problems_summary, push_message, startup_problems, startup_status};
    use crate::config::Config;
    use crate::keymap::Keymap;

    #[test]
    fn the_status_bar_summarises_problems_it_cannot_fit() {
        assert_eq!(problems_summary(&[]), None);
        let one = problems_summary(&["config: bad\nline 2".to_owned()]).unwrap();
        assert!(
            one.starts_with("config: bad") && one.contains(":messages") && !one.contains('\n') && one.len() < "config: bad\nline 2".len() + 20,
            "{one}"
        );
        assert_eq!(problems_summary(&["config: bad".to_owned()]).as_deref(), Some("config: bad"));
        let many = problems_summary(&["a".to_owned(), "b".to_owned(), "c".to_owned()]).unwrap();
        assert!(many.contains('3') && many.contains(":messages"), "{many}");
    }

    #[test]
    fn every_key_error_is_kept_not_only_the_first() {
        let config = Config::load_str("[keys]\nquit = [\"<nokey>\"]\nyank = [\"<alsonot>\"]").unwrap();
        let (_, errors) = Keymap::new(&config.keys, &Default::default());
        assert!(errors.len() >= 2, "{errors:?}");
        let all = startup_problems(Some("warn".to_owned()), errors.clone());
        assert_eq!(all.len(), errors.len() + 1);
        assert!(errors.iter().all(|e| all.contains(e)));
    }

    #[test]
    fn a_multi_line_config_error_is_logged_whole_and_shown_as_one_line() {
        let error = Config::load_str("[view\nzoom = ").unwrap_err();
        assert!(error.trim().lines().count() > 1, "need a multi-line error: {error:?}");
        let problem = format!("config: {}", error.trim());
        let logged = startup_problems(Some(problem.clone()), Vec::new());
        assert_eq!(logged, vec![problem.clone()]);
        let shown = problems_summary(&logged).unwrap();
        let first = problem.lines().next().unwrap();
        assert!(!shown.contains('\n') && shown.starts_with(first) && shown.len() < problem.len(), "{shown:?}");
    }

    #[test]
    fn the_load_reason_stays_in_the_status_bar_beside_config_problems() {
        let problems = vec!["a".to_owned(), "b".to_owned()];
        let shown = startup_status(Some("cannot open x.pdf\nmore"), &problems).unwrap();
        assert!(shown.starts_with("cannot open x.pdf") && shown.contains(":messages") && !shown.contains('\n'), "{shown}");
        assert_eq!(startup_status(Some("load"), &[]).as_deref(), Some("load"));
        assert_eq!(startup_status(None, &[]), None);
    }

    #[test]
    fn repeated_messages_do_not_flood_the_log() {
        let mut log = Vec::new();
        for i in 0..50 {
            push_message(&mut log, i.to_string(), "reading", 3);
        }
        assert_eq!(log.len(), 1);
        for text in ["a", "b", "c"] {
            push_message(&mut log, "t".to_owned(), text, 3);
        }
        assert_eq!(log.len(), 3);
        assert!(log.iter().all(|(_, t)| t != "reading"));
    }
}

/// The alternate file after a document is installed: the one left, unless it is the same file
/// or nothing real was open; otherwise what it was.
/// A document put aside when another was opened, to go back to.
pub struct Parked {
    doc: Doc,
    /// The store key of its contents.
    key: String,
    cache: TileCache,
    /// When its file was last changed, as it was put aside.
    modified: Option<std::time::SystemTime>,
}

fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn alternate_after(previous: Option<PathBuf>, left: Option<&Path>, entered: Option<&Path>, same: bool) -> Option<PathBuf> {
    // The blank start page stands in with an empty path.
    match left.filter(|left| !left.as_os_str().is_empty()) {
        Some(left) if !same && Some(left) != entered => Some(left.to_owned()),
        _ => previous,
    }
}

#[cfg(test)]
mod alternate_tests {
    use super::*;

    #[test]
    fn alternate_swaps_and_ignores_a_reload() {
        let (a, b) = (Path::new("a.pdf"), Path::new("b.pdf"));
        let to_b = alternate_after(None, Some(a), Some(b), false);
        assert_eq!(to_b.as_deref(), Some(a));
        let back = alternate_after(to_b.clone(), Some(b), Some(a), false);
        assert_eq!(back.as_deref(), Some(b));
        assert_eq!(alternate_after(to_b.clone(), Some(b), Some(b), true), to_b, "a reload keeps it");
        assert_eq!(alternate_after(to_b.clone(), None, Some(b), false), to_b, "a blank start keeps it");
        assert_eq!(alternate_after(None, Some(Path::new("")), Some(b), false), None, "the blank page is never the alternate");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select::Shape;

    #[test]
    fn a_selection_keeps_its_anchor_and_caret_where_the_text_order_differs_from_the_reading_order() {
        // The anchor is glyph 9 of the text and the caret glyph 2, which the layout may well read the other way round.
        let selection = Selection::new((0, 9), (0, 2), Shape::Stream);
        assert_eq!(selection.ends(), ((0, 9), (0, 2)));
        assert_eq!(selection, Selection::new((0, 2), (0, 9), Shape::Stream), "the same glyphs are the same selection");
        assert_ne!(selection, Selection::new((0, 2), (0, 9), Shape::Lines));
    }
}

#[cfg(test)]
mod render_ahead_tests {
    use super::{After, App, Fit, Opened};
    use crate::config::Config;
    use crate::doc::{Source, TocEntry};
    use crate::keymap::Action;
    use crate::overview::Band;
    use crate::panel::PickerState;
    use crate::select::Shape;
    use crate::store::{self, Sidecar, Store, Window};
    use crate::view::Anchor;
    use egui::{Pos2, Rect, vec2};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    const WINDOW: Window = Window { size: [900.0, 700.0], pixels_per_point: 2.0 };

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yavcpdf-ahead-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn three_pages() -> Arc<Vec<u8>> {
        let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>";
        let objects = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>", page, page, page];
        let mut out = "%PDF-1.4\n".to_owned();
        let mut offsets = String::new();
        for (i, object) in objects.iter().enumerate() {
            offsets += &format!("{:010} 00000 n \n", out.len());
            out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
        }
        let (xref, size) = (out.len(), objects.len() + 1);
        out += &format!("xref\n0 {size}\n0000000000 65535 f \n{offsets}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        Arc::new(out.into_bytes())
    }

    /// Opened from standard input, so that nothing goes into the recent list.
    fn opened(data: &Path, config: &Config, page: Option<usize>) -> Opened {
        let mut opened = Opened::from_bytes_in(data.to_owned(), Source::Stdin, three_pages(), None, config).unwrap();
        opened.render_ahead(config, page);
        opened
    }

    #[test]
    fn what_is_asked_for_ahead_is_what_the_first_frame_asks_for() {
        let config = Config::load_str("").unwrap();
        let saved = Sidecar {
            anchor: Some(Anchor { page: 1, x: 40.0, y: 300.0 }),
            zoom: Some(7.0),
            rotation: 90,
            two_page: Some(true),
            cover_alone: Some(true),
            ..Default::default()
        };
        for (name, side, page) in [("fitted", None, Some(2)), ("tiled", Some(saved), None)] {
            let data = scratch(name);
            store::remember_window(&data, WINDOW);
            if let Some(side) = side {
                Store::new(data.clone(), store::content_key(&three_pages())).save(&side).unwrap();
            }
            let opened = opened(&data, &config, page);
            let ahead = opened.requested.clone();
            assert!(!ahead.is_empty(), "{name}");
            assert_eq!(ahead.iter().any(|r| r.tile.is_some()), name == "tiled", "{name}");

            let ctx = egui::Context::default();
            let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), config.clone(), opened, None, page, None);
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))), ..Default::default() };
            input.viewports.entry(input.viewport_id).or_default().native_pixels_per_point = Some(WINDOW.pixels_per_point);
            ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
            let shown = app.view.visible_pages(&app.doc.layout);
            let asked: Vec<_> = app.wants.iter().filter(|r| shown.contains(&r.page)).cloned().collect();
            assert_eq!(ahead, asked, "{name}");
            let _ = std::fs::remove_dir_all(data);
        }
    }

    /// An app with a document open in a window 900 wide and 700 high, fitted to the width, its context, and where its data is.
    fn framed_app(name: &str) -> (App, egui::Context, std::path::PathBuf) {
        let config = Config::load_str("").unwrap();
        let data = scratch(name);
        let opened = opened(&data, &config, None);
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), config, opened, None, None, None);
        frame(&mut app, &ctx, [900.0, 700.0]);
        assert_eq!(app.fit, Some(Fit::Width));
        (app, ctx, data)
    }

    fn frame(app: &mut App, ctx: &egui::Context, size: [f32; 2]) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size.into())), ..Default::default() };
        ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
    }

    /// Whether the view is where clamping would leave it.
    fn in_bounds(app: &App) -> bool {
        let mut view = app.view;
        view.clamp(&app.doc.layout);
        (view.x, view.y) == (app.view.x, app.view.y)
    }

    #[test]
    fn the_status_bar_leaves_the_top_of_a_fit_width_view_where_it_was() {
        let (mut app, ctx, data) = framed_app("refit");
        // Away from both ends, so that clamping does not move the view.
        app.view.y = 300.0;
        // Fitted there, as by the key for it: the zoom now holds the middle of the view until the view is moved.
        app.apply_fit();
        let (y, zoom, height) = (app.view.y, app.view.zoom, app.view.rect.height());
        for shown in [false, true] {
            app.run(&ctx, Action::ToggleStatusbar, None);
            frame(&mut app, &ctx, [900.0, 700.0]);
            assert_eq!(app.view.rect.height() == height, shown, "the bar changes the height of the view");
            assert_eq!((app.view.y, app.view.zoom), (y, zoom), "status bar shown: {shown}");
            app.apply_fit();
            assert!((app.view.y - y).abs() < 0.01, "fitting again after the toggle, shown: {shown}");
        }
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_status_bar_does_not_move_a_view_at_an_end_of_the_document() {
        let (mut app, ctx, data) = framed_app("ends");
        let fitted = app.view.zoom;
        // At the end of the document, and with all of it shorter than the window.
        for (y, zoom) in [(app.doc.layout.total, fitted), (0.0, 0.2)] {
            app.fit = None;
            app.view.zoom = zoom;
            app.view.y = y;
            app.view.clamp(&app.doc.layout);
            let y = app.view.y;
            for _ in 0..4 {
                app.run(&ctx, Action::ToggleStatusbar, None);
                frame(&mut app, &ctx, [900.0, 700.0]);
                // An action that moves nothing leaves it there too.
                app.run(&ctx, Action::ToggleLinks, None);
                assert_eq!(app.view.y, y, "zoom {zoom}, status bar shown: {}", app.statusbar_visible);
            }
        }
        // A window that is resized is still kept inside the document.
        app.view.zoom = fitted;
        app.view.y = app.doc.layout.total;
        app.view.clamp(&app.doc.layout);
        frame(&mut app, &ctx, [900.0, 800.0]);
        assert!(in_bounds(&app), "a taller window pulls the view back");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn leaving_a_presentation_fits_again() {
        let (mut app, ctx, data) = framed_app("leave");
        let zoom = app.view.zoom;
        app.run(&ctx, Action::TogglePresentation, None);
        frame(&mut app, &ctx, [900.0, 700.0]);
        // The pages pair while presenting, with the window as wide as before.
        app.doc.layout.set_two_page(true, false);
        app.run(&ctx, Action::TogglePresentation, None);
        frame(&mut app, &ctx, [900.0, 700.0]);
        assert!(app.view.zoom < zoom, "two pages are fitted where one was");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn fit_height_follows_the_status_bar() {
        let (mut app, ctx, data) = framed_app("height");
        app.fit = Some(Fit::Height);
        app.apply_fit();
        let zoom = app.view.zoom;
        app.run(&ctx, Action::ToggleStatusbar, None);
        frame(&mut app, &ctx, [900.0, 700.0]);
        assert!(app.view.zoom > zoom, "fit height follows the height");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_missing_or_absurd_saved_window_asks_for_nothing() {
        let config = Config::load_str("").unwrap();
        let data = scratch("bad");
        assert!(opened(&data, &config, None).requested.is_empty(), "no file");
        for text in ["", "wide 700 1", "900 700", "0 700 1", "900 -700 1", "inf 700 1", "900 NaN 1", "1e9 700 1", "900 700 0", "900 700 1e9"] {
            std::fs::write(data.join("window"), text).unwrap();
            assert!(opened(&data, &config, None).requested.is_empty(), "{text:?}");
        }
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_held_block_key_glides_until_it_is_let_go_and_no_longer() {
        use crate::app::Mode;
        use crate::block::Block;
        use egui::{Event, Key};

        let (mut app, ctx, data) = framed_app("glide");
        // A long step and a slow glide tell the two apart.
        app.config.hints.block_step = 40.0;
        app.config.hints.block_speed = 1.0;
        let block = || Mode::Block(Block::new(0, [612.0, 792.0], [100.0, 100.0], [100.0, 100.0]));
        app.mode = block();

        // A frame of these events, egui telling which presses are the keyboard's repeats; how far right the corner went.
        let feed = |app: &mut App, events: Vec<Event>| {
            let x = |app: &App| if let Mode::Block(block) = &app.mode { block.second[0] } else { 0.0 };
            let before = x(app);
            let input = egui::RawInput { events, ..Default::default() };
            ctx.run_ui(input, |ui| {
                let events = ui.input(|i| i.events.clone());
                app.keys(ui.ctx(), &events);
                app.glide_block(ui.ctx());
            })
            .textures_delta
            .clear();
            x(app) - before
        };
        let key = |key: Key, pressed: bool| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Default::default() };
        let down = |k: Key, text: &str| vec![key(k, true), Event::Text(text.to_owned())];
        let later = || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            Vec::new()
        };

        // A tap with the slow key held takes no whole step, and still moves.
        feed(&mut app, down(Key::S, "s"));
        let tap = feed(&mut app, down(Key::L, "l")) + feed(&mut app, later()) + feed(&mut app, vec![key(Key::L, false)]);
        assert!(tap > 0.0 && tap < app.config.hints.block_step, "{tap}");
        feed(&mut app, vec![key(Key::S, false)]);

        // A count typed before the slow key is still there for the step.
        feed(&mut app, down(Key::Num2, "2"));
        feed(&mut app, down(Key::S, "s"));
        assert!(feed(&mut app, down(Key::L, "l")) > 60.0, "two steps");
        feed(&mut app, vec![key(Key::S, false)]);
        assert_eq!(feed(&mut app, later()), 0.0, "and no more than the steps");
        assert!(feed(&mut app, down(Key::L, "l")) < 1.0, "the keyboard's repeat is no step");
        assert!(feed(&mut app, later()) > 0.0, "it glides from then on");
        assert!(feed(&mut app, down(Key::L, "l")) < 1.0, "nor is the next one");
        feed(&mut app, vec![key(Key::L, false)]);
        assert_eq!(feed(&mut app, later()), 0.0, "let go");

        // The release goes to another window.
        assert!(feed(&mut app, down(Key::L, "l")) < 1.0, "a press without a count is no step");
        feed(&mut app, vec![Event::WindowFocused(false)]);
        assert_eq!(feed(&mut app, later()), 0.0, "focus lost");

        // Leaving with the key held, and marking another block.
        feed(&mut app, down(Key::L, "l"));
        feed(&mut app, vec![key(Key::Escape, true)]);
        app.mode = block();
        assert_eq!(feed(&mut app, later()), 0.0, "block mode left");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_block_key_bound_to_the_slow_key_keeps_its_own_action() {
        use crate::app::Mode;
        let (mut app, ctx, data) = framed_app("slow");
        let config = Config::load_str("[keys.block]\ndown = [\"s\"]").unwrap();
        app.keymap = crate::keymap::Keymap::new(&config.keys, &Default::default()).0;
        app.mode = Mode::Block(crate::block::Block::new(0, [612.0, 792.0], [100.0, 100.0], [100.0, 100.0]));
        app.keys(&ctx, &[egui::Event::Text("s".to_owned())]);
        assert!(matches!(&app.mode, Mode::Block(block) if block.second[1] > block.first[1]));
        let _ = std::fs::remove_dir_all(data);
    }

    /// A PDF of US letter pages, each with its lines of text as `(x, y, text)` from the bottom left. The first page gets
    /// `link`, a link annotation's rectangle and its destination's page (from 0) and top, or no top for the page as a whole.
    fn text_pdf(pages: &[&[(f32, f32, &str)]], link: Option<([f32; 4], usize, Option<f32>)>) -> Arc<Vec<u8>> {
        // The catalog, the page tree and the font, then a page and its content stream for each page, then the link.
        let page_id = |i: usize| 4 + 2 * i;
        let kids: String = (0..pages.len()).map(|i| format!("{} 0 R ", page_id(i))).collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_owned(),
        ];
        for (i, lines) in pages.iter().enumerate() {
            let annots = if i == 0 && link.is_some() { format!("/Annots [{} 0 R]", page_id(pages.len())) } else { String::new() };
            let content: String = lines.iter().map(|(x, y, text)| format!("BT /F1 12 Tf {x} {y} Td ({text}) Tj ET\n")).collect();
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R {annots} >>",
                page_id(i) + 1
            ));
            objects.push(format!("<< /Length {} >>\nstream\n{content}endstream", content.len()));
        }
        if let Some(([x0, y0, x1, y1], to, top)) = link {
            let to = page_id(to);
            let view = top.map_or_else(|| "/Fit".to_owned(), |top| format!("/XYZ 0 {top} 0"));
            objects.push(format!("<< /Type /Annot /Subtype /Link /Rect [{x0} {y0} {x1} {y1}] /Dest [{to} 0 R {view}] >>"));
        }
        let mut out = "%PDF-1.4\n".to_owned();
        let mut offsets = String::new();
        for (i, object) in objects.iter().enumerate() {
            offsets += &format!("{:010} 00000 n \n", out.len());
            out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
        }
        let (xref, size) = (out.len(), objects.len() + 1);
        out += &format!("xref\n0 {size}\n0000000000 65535 f \n{offsets}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        Arc::new(out.into_bytes())
    }

    /// `framed_app` on a document of its own.
    fn app_on(name: &str, pdf: Arc<Vec<u8>>) -> (App, egui::Context, PathBuf) {
        let config = Config::load_str("").unwrap();
        let data = scratch(name);
        let opened = Opened::from_bytes_in(data.clone(), Source::Stdin, pdf, None, &config).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), config, opened, None, None, None);
        frame(&mut app, &ctx, [900.0, 700.0]);
        (app, ctx, data)
    }

    /// A frame as the window runs it, taking in what the worker threads have sent, which `frame` leaves out.
    fn whole_frame(app: &mut App, ctx: &egui::Context) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))), ..Default::default() };
        ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest())).textures_delta.clear();
    }

    /// Runs frames until `done`, giving the worker threads time between them, and calls `each` after every frame.
    fn frames_until(app: &mut App, ctx: &egui::Context, done: impl Fn(&App) -> bool, mut each: impl FnMut(&App)) {
        let started = std::time::Instant::now();
        loop {
            whole_frame(app, ctx);
            each(app);
            if done(app) {
                return;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(20), "it never settled");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// `framed_app` on the middle page of three, with the contents open: a hundred entries, a third to each page.
    fn contents_app(name: &str) -> (App, egui::Context, PathBuf) {
        let (mut app, ctx, data) = framed_app(name);
        app.finish_structure();
        app.doc.read_contents();
        app.doc.toc = (0..100)
            .map(|i| TocEntry { title: format!("Entry {i}"), depth: 0, page: i * 3 / 100, x: None, y: 0.0, rect: None, point: false })
            .collect();
        app.view.y = app.doc.layout.tops[1];
        app.run(&ctx, Action::ToggleToc, None);
        frame(&mut app, &ctx, [900.0, 700.0]);
        (app, ctx, data)
    }

    fn contents(app: &App) -> &PickerState {
        let super::Mode::Toc(state) = &app.mode else { panic!("the contents are not open") };
        state
    }

    #[test]
    fn the_contents_open_centred_on_the_current_entry_and_tab_closes_them() {
        let (mut app, ctx, data) = contents_app("contents-tab");
        let state = contents(&app);
        assert_eq!(app.doc.toc[state.selected].page, 1);
        assert!(state.selected + 1 < app.doc.toc.len() && app.doc.toc[state.selected + 1].page == 2, "the last entry of the page");
        let above = state.selected - state.first;
        let below = app.picker_layout(state, app.doc.toc.len()).fits - 1 - above;
        assert!(above > 0 && above.abs_diff(below) <= 1, "{above} rows above and {below} below");
        let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        app.keys(&ctx, &[tab]);
        assert!(matches!(app.mode, super::Mode::Normal));
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_wheel_and_a_click_on_the_contents_do_not_reach_the_page() {
        use egui::{Event, MouseWheelUnit, PointerButton};

        let (mut app, ctx, data) = contents_app("contents-pointer");
        let pointer = |app: &mut App, events: Vec<Event>| {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0)));
            ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| {
                let events = ui.input(|i| i.events.clone());
                app.frame(ui);
                app.wheel(ui.ctx(), &events);
            })
            .textures_delta
            .clear();
        };
        let middle = app.view.rect.center();
        let (y, first) = (app.view.y, contents(&app).first);
        pointer(&mut app, vec![Event::PointerMoved(middle)]);
        let wheel = Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, -3.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Default::default(),
        };
        pointer(&mut app, vec![wheel]);
        assert!(contents(&app).first > first, "the list scrolled");
        assert_eq!(app.view.y, y, "the page did not");

        let button = |pressed| Event::PointerButton { pos: middle, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let layout = app.picker_layout(contents(&app), app.doc.toc.len());
        let row = (layout.first..).find(|&i| App::list_row_rect(&layout, i).contains(middle)).unwrap();
        pointer(&mut app, vec![button(true)]);
        pointer(&mut app, vec![button(false)]);
        assert!(matches!(app.mode, super::Mode::Normal), "a click on a row goes there and closes");
        assert_eq!(app.view.current_page(&app.doc.layout), app.doc.toc[row].page);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn typing_more_of_a_search_does_not_send_the_view_back_to_where_it_started() {
        let filler: &[(f32, f32, &str)] = &[(72.0, 700.0, "nothing to find here")];
        let zebra: &[(f32, f32, &str)] = &[(72.0, 400.0, "a zebra")];
        let zebus: &[(f32, f32, &str)] = &[(72.0, 400.0, "a zebus")];
        let (mut app, ctx, data) = app_on("search", text_pdf(&[filler, filler, zebra, filler, zebus, filler], None));
        let origin = app.view.y;
        app.run(&ctx, Action::SearchForward, None);
        let shows = |page: usize| move |app: &App| app.view.visible_pages(&app.doc.layout).contains(&page);
        let type_in = |app: &mut App, text: &str| app.keys(&ctx, &[egui::Event::Text(text.to_owned())]);
        for letter in ["z", "e", "b"] {
            type_in(&mut app, letter);
        }
        frames_until(&mut app, &ctx, shows(2), |_| {});
        let at_match = app.view.y;
        assert!(at_match > origin, "the match is further down");

        // The same match still: the view has nowhere to go.
        type_in(&mut app, "r");
        assert_eq!(app.view.y, at_match, "right after a key whose search has no results yet");
        // Some frames more than the search needs, for one that is not yet the app's.
        let ran = std::cell::Cell::new(0);
        let complete = |app: &App| {
            ran.set(ran.get() + 1);
            ran.get() % 20 == 0 && app.search.as_ref().is_some_and(crate::search::Search::is_complete)
        };
        frames_until(&mut app, &ctx, complete, |app| assert_eq!(app.view.y, at_match, "while and after searching again"));

        // Another match further on: from the one shown straight to it.
        app.keys(
            &ctx,
            &[egui::Event::Key { key: egui::Key::Backspace, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
        );
        frames_until(&mut app, &ctx, complete, |app| assert_eq!(app.view.y, at_match, "erasing, with the same first match"));
        type_in(&mut app, "u");
        assert!(matches!(&app.mode, super::Mode::Bar(bar) if bar.field.text == "zebu"), "typed and erased as meant");
        assert_eq!(app.view.y, at_match, "right after a key that changes the match");
        frames_until(&mut app, &ctx, shows(4), |app| assert!(app.view.y >= at_match, "never back to the origin: {}", app.view.y));
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_overview_of_a_link_to_a_figure_marks_its_caption() {
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "Figure 1")];
        // The destination is the top of the figure, just above its legend; the caption is under the figure.
        let figure: &[(f32, f32, &str)] =
            &[(300.0, 590.0, "baseline"), (72.0, 310.0, "A line close above"), (72.0, 300.0, "Figure 1: a made-up plot")];
        let (mut app, ctx, data) = app_on("caption", text_pdf(&[from, figure], Some(([70.0, 696.0, 125.0, 712.0], 1, Some(620.0)))));
        frames_until(&mut app, &ctx, |app| app.doc.text.iter().all(Option::is_some), |_| {});
        app.finish_structure();
        let on_link = app.view.transform(&app.doc.layout, 0).point([90.0, 792.0 - 704.0]);
        app.follow_at(&ctx, on_link, super::Landing::Overview);
        let (page, y, _) = app.overview.as_ref().expect("the link opens the overview").places[0];
        assert_eq!(page, 1);
        // As shown, y runs down from the top of the page: below the legend's baseline, and not below the caption's.
        // The boxes of the caption and the line above it overlap, and the caption's starts the lower.
        assert!(y > 792.0 - 315.0 && y < 792.0 - 300.0, "the caption is marked, not the line at {y}");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_overview_of_a_link_just_above_a_line_passes_over_its_tall_brackets() {
        // A bracket taller than its line is a line of its own, a little higher. The link's text names nothing.
        let target: &[(f32, f32, &str)] = &[(200.0, 309.0, "\\)"), (72.0, 300.0, "The index of the subgroup is finite.")];
        let pdf = text_pdf(&[&[(72.0, 700.0, "as shown here")], target], Some(([70.0, 696.0, 160.0, 712.0], 1, Some(312.0))));
        let (page, y, _) = overview_of_a_link("tall-bracket", pdf);
        assert_eq!(page, 1);
        assert!(y > 792.0 - 315.0 && y < 792.0 - 300.0, "the line of text is marked, not the bracket at {y}");
    }

    #[test]
    fn the_overview_of_a_link_to_a_lemma_marks_the_line_it_starts_on() {
        // The link points into the end of the line above, and a sentence further up has a line that starts like the lemma.
        let target: &[(f32, f32, &str)] =
            &[(72.0, 600.0, "Lemma 3.4. Next we turn to"), (72.0, 310.0, "A line close above"), (72.0, 300.0, "Lemma 3.4. The index is finite.")];
        let pdf = text_pdf(&[&[(72.0, 700.0, "Lemma 3.4 is subtler")], target], Some(([70.0, 696.0, 125.0, 712.0], 1, Some(314.0))));
        let (page, y, _) = overview_of_a_link("lemma", pdf);
        assert_eq!(page, 1);
        assert!(y > 792.0 - 315.0 && y < 792.0 - 300.0, "the lemma is marked, not the line at {y}");
    }

    #[test]
    fn the_overview_of_a_theorem_marks_its_label_and_not_its_sentence() {
        let target: &[(f32, f32, &str)] = &[(72.0, 300.0, "Theorem 3.4. The index is finite"), (72.0, 286.0, "whenever the group is.")];
        let pdf = text_pdf(&[&[(72.0, 700.0, "Theorem 3.4 is subtler")], target], Some(([70.0, 696.0, 135.0, 712.0], 1, Some(314.0))));
        let (mut app, ctx, data) = app_on("theorem-label", pdf);
        frames_until(&mut app, &ctx, |app| app.doc.text.iter().all(Option::is_some), |_| {});
        app.finish_structure();
        let (page, _, band) = app.overview_link_place(0).unwrap();
        let Some(Band::Over(mark)) = band else { panic!("no mark: {band:?}") };
        let line = crate::whole::pieces(app.doc.text[page].as_ref().unwrap()).remove(0).rect;
        assert!(mark.width > 0.0 && mark.width < (line[2] - line[0]) / 2.0, "the label alone, not {} wide", mark.width);
        assert!(mark.height < 1.5 * (line[3] - line[1]), "one line, not {} tall", mark.height);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_link_in_the_gap_between_two_lines_takes_in_both() {
        let entry: &[(f32, f32, &str)] = &[(72.0, 700.0, "CHAPTER I"), (72.0, 680.0, "Round Things"), (500.0, 680.0, "17"), (72.0, 640.0, "Other")];
        let boxed = |name: &str, rect: [f32; 4]| {
            let (mut app, ctx, data) = app_on(name, text_pdf(&[entry, &[(72.0, 700.0, "Round Things")]], Some((rect, 1, None))));
            frames_until(&mut app, &ctx, |app| app.doc.text.iter().all(Option::is_some), |_| {});
            app.finish_structure();
            let _ = std::fs::remove_dir_all(data);
            app.doc.internal_links[0][0]
        };
        // As shown, y runs down from the top of the page.
        let gap = boxed("link-gap", [72.0, 691.0, 160.0, 695.0]);
        assert!(gap[1] < 792.0 - 700.0 && gap[3] >= 792.0 - 680.0, "both lines are in {gap:?}");
        assert!(gap[2] < 500.0 && gap[3] < 792.0 - 650.0, "the page number and the next entry are not in {gap:?}");
        let over = boxed("link-over", [72.0, 678.0, 160.0, 692.0]);
        assert!(over[1] > 792.0 - 700.0, "a link over its text stays as it is, not {over:?}");
    }

    #[test]
    fn the_overview_of_a_link_on_a_bare_number_marks_what_starts_with_it_on_the_next_page_too() {
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "2.17 is subtler")];
        let foot: &[(f32, f32, &str)] = &[(72.0, 300.0, "Some text."), (72.0, 100.0, "The last line of the page.")];
        let next: &[(f32, f32, &str)] = &[(72.0, 700.0, "2.17 Theorem. This is it."), (72.0, 600.0, "More text.")];
        let pdf = text_pdf(&[from, foot, next], Some(([70.0, 696.0, 97.0, 712.0], 1, Some(112.0))));
        let (page, y, _) = overview_of_a_link("number", pdf);
        assert_eq!(page, 2);
        assert!(y > 792.0 - 715.0 && y < 792.0 - 700.0, "the theorem is marked, not the line at {y}");
    }

    /// Opens the overview on a `/Fit` link to the second of two pages, over `from`, a line at (72, 700) of the first, and
    /// gives the place's page and y and how many bands a frame then paints.
    fn overview_of_a_fit_link(name: &str, from: &str, right: f32, target: &[(f32, f32, &str)]) -> (usize, f32, usize) {
        overview_of_a_link(name, text_pdf(&[&[(72.0, 700.0, from)], target], Some(([70.0, 696.0, right, 712.0], 1, None))))
    }

    /// The same for a document whose link is over the start of a line at 700 on its first page.
    fn overview_of_a_link(name: &str, pdf: Arc<Vec<u8>>) -> (usize, f32, usize) {
        let (mut app, ctx, data) = app_on(name, pdf);
        frames_until(&mut app, &ctx, |app| app.doc.text.iter().all(Option::is_some), |_| {});
        app.finish_structure();
        let on_link = app.view.transform(&app.doc.layout, 0).point([75.0, 792.0 - 704.0]);
        app.follow_at(&ctx, on_link, super::Landing::Overview);
        let (page, y, _) = app.overview.as_ref().expect("the link opens the overview").places[0];
        let fill = app.config.active_theme().overview_band.egui();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))), ..Default::default() };
        let mut output = ctx.run_ui(input, |ui| app.frame(ui));
        output.textures_delta.clear();
        let bands = output.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == fill)).count();
        let _ = std::fs::remove_dir_all(data);
        (page, y, bands)
    }

    #[test]
    fn the_overview_of_a_link_to_a_whole_page_marks_the_heading_the_link_names() {
        let target: &[(f32, f32, &str)] =
            &[(72.0, 700.0, "The end of an earlier section."), (72.0, 300.0, "Some Heading"), (72.0, 270.0, "Its first paragraph.")];
        let (page, y, bands) = overview_of_a_fit_link("fit-heading", "Some Heading........ 2", 300.0, target);
        assert_eq!(page, 1);
        // y runs down from the top of the page: just above the heading's baseline.
        assert!(y > 792.0 - 320.0 && y < 792.0 - 300.0, "the heading is marked, not {y}");
        assert_eq!(bands, 1);
    }

    #[test]
    fn the_overview_of_a_link_to_a_whole_page_finds_a_heading_wrapped_over_two_lines() {
        let target: &[(f32, f32, &str)] = &[
            (72.0, 700.0, "The end of an earlier section."),
            (72.0, 300.0, "A Rather Long Heading That"),
            (72.0, 286.0, "Wraps Onto Two Lines"),
            (72.0, 250.0, "Its first paragraph."),
        ];
        let from = "A Rather Long Heading That Wraps Onto Two Lines........ 2";
        let (page, y, bands) = overview_of_a_fit_link("fit-wrapped", from, 500.0, target);
        assert_eq!(page, 1);
        assert!(y > 792.0 - 320.0 && y < 792.0 - 300.0, "the heading's first line is marked, not {y}");
        assert_eq!(bands, 1);
    }

    #[test]
    fn the_overview_of_a_link_to_a_whole_page_with_no_matching_text_is_at_the_top_without_a_band() {
        // A number alone, as a footnote's mark is, names nothing on the page, though the page has that number.
        let target: &[(f32, f32, &str)] = &[(72.0, 700.0, "Some text."), (72.0, 100.0, "2 A footnote.")];
        let (page, y, bands) = overview_of_a_fit_link("fit-number", "2", 82.0, target);
        assert_eq!(page, 1);
        assert!(y.abs() < 1.0, "the top of the page, not {y}");
        assert_eq!(bands, 0, "nothing is marked");
    }

    #[test]
    fn the_overview_of_a_link_to_its_own_page_does_not_mark_the_text_under_the_link() {
        let page: &[(f32, f32, &str)] = &[(72.0, 700.0, "Some Heading........ 1"), (72.0, 300.0, "Some Heading")];
        let (_, y, bands) = overview_of_a_link("fit-own", text_pdf(&[page], Some(([70.0, 696.0, 300.0, 712.0], 0, None))));
        assert!(y > 792.0 - 320.0 && y < 792.0 - 300.0, "the heading is marked, not {y}");
        assert_eq!(bands, 1);
    }

    /// Opens the overview on what is written at the start of a line at 700 on the first page, and gives its first place.
    fn first_overview_place(name: &str, pdf: Arc<Vec<u8>>) -> (usize, f32, Option<Band>) {
        let (mut app, ctx, data) = app_on(name, pdf);
        frames_until(&mut app, &ctx, |app| app.doc.text.iter().all(Option::is_some), |_| {});
        app.finish_structure();
        let on_reference = app.view.transform(&app.doc.layout, 0).point([75.0, 792.0 - 704.0]);
        app.follow_at(&ctx, on_reference, super::Landing::Overview);
        frames_until(&mut app, &ctx, |app| app.overview.is_some(), |_| {});
        let place = app.overview.as_ref().unwrap().places[0];
        let _ = std::fs::remove_dir_all(data);
        place
    }

    #[test]
    fn the_page_a_hint_leads_to_is_drawn_before_it_is_picked() {
        let filler: &[(f32, f32, &str)] = &[(72.0, 700.0, "Nothing much is on this page.")];
        let (from, to): (&[_], &[_]) = (&[(72.0, 700.0, "See Theorem 4.2 for it.")], &[(72.0, 400.0, "Theorem 4.2. It holds.")]);
        let (mut app, ctx, data) = app_on("drawn-ahead", text_pdf(&[from, filler, filler, filler, filler, filler, filler, to], None));
        let settled = |app: &App| app.queued.is_empty() && app.doc.text.iter().all(Option::is_some);
        frames_until(&mut app, &ctx, settled, |_| {});
        assert!(!app.cache.has_page(7), "the page is too far off to be drawn for the view");
        app.run(&ctx, Action::Overview, None);
        frames_until(&mut app, &ctx, |app| app.cache.has_page(7), |_| {});
        frames_until(&mut app, &ctx, settled, |_| {});
        // Nothing is left to draw once the hint is picked.
        let super::Mode::Hint(state) = &app.mode else { panic!("the hints stay") };
        let reference = app.hint_references[0].clone();
        let from = (0, state.targets[0].middle());
        app.mode = super::Mode::Normal;
        app.smart_follow(reference, from, super::Landing::Overview);
        whole_frame(&mut app, &ctx);
        assert!(app.overview.is_some() && app.queued.is_empty());
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_page_a_wrong_link_is_corrected_to_is_drawn_once_the_text_is_in() {
        let filler: &[(f32, f32, &str)] = &[(72.0, 700.0, "Nothing much is on this page.")];
        let (from, to): (&[_], &[_]) = (&[(72.0, 700.0, "See Table 4 for it.")], &[(72.0, 400.0, "Table 4: What was counted")]);
        let pdf = text_pdf(&[from, filler, filler, filler, filler, filler, filler, to], Some(([95.0, 695.0, 139.0, 715.0], 1, None)));
        let (mut app, ctx, data) = app_on("corrected-ahead", pdf);
        // Nothing is drawn ahead just after the zoom changed, as it does when the document opens.
        let settled =
            |app: &App| app.zoom_changed.elapsed() >= super::ZOOM_SETTLE && app.queued.is_empty() && app.doc.text.iter().all(Option::is_some);
        frames_until(&mut app, &ctx, settled, |_| {});
        // As if this page had not been read yet when the hints show.
        app.doc.text[7] = None;
        app.queued_text.clear();
        app.run(&ctx, Action::Overview, None);
        whole_frame(&mut app, &ctx);
        assert!(matches!(&app.mode, super::Mode::Hint(state) if state.leads.values().any(|lead| !lead.text_was_in)));
        assert!(!app.cache.has_page(7));
        frames_until(&mut app, &ctx, |app| app.cache.has_page(7), |_| {});
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn printed_contents_without_links_open_as_the_contents_and_lead_to_their_pages() {
        // Page 1 is the second page, and both chapters have a section 1.
        let rows = ["Chapter 1 Circles", "1. Around Them", "Chapter 2 Squares", "1. Corners", "Index"];
        let numbers = ["1", "2", "3", "4", "5"];
        let row = |i: usize| 650.0 - 20.0 * i as f32;
        let titles = rows.iter().enumerate().map(|(i, title)| (72.0, row(i), *title));
        let listed = titles.chain(numbers.iter().enumerate().map(|(i, number)| (500.0, row(i), *number)));
        let contents: Vec<(f32, f32, &str)> = std::iter::once((72.0, 700.0, "Contents")).chain(listed).collect();
        let heading = |title| [(72.0, 600.0, title)];
        let [circles, around, squares, corners, index] =
            [heading("Circles"), heading("1. Around Them"), heading("Squares"), heading("1. Corners"), heading("Index")];
        let (mut app, ctx, data) = app_on("printed-contents", text_pdf(&[&contents, &circles, &around, &squares, &corners, &index], None));
        app.run(&ctx, Action::ToggleToc, None);
        // They don't take the place of a search being typed meanwhile.
        app.run(&ctx, Action::SearchForward, None);
        frames_until(&mut app, &ctx, |app| !app.doc.toc.is_empty(), |_| {});
        assert!(matches!(app.mode, super::Mode::Bar(_)));
        app.mode = super::Mode::Normal;
        frames_until(&mut app, &ctx, |app| matches!(app.mode, super::Mode::Toc(_)), |_| {});
        assert_eq!(app.doc.toc.iter().map(|e| (e.depth, e.page)).collect::<Vec<_>>(), [(0, 1), (1, 2), (0, 3), (1, 4), (0, 5)]);
        app.mode = super::Mode::Normal;
        let on_chapter = app.view.transform(&app.doc.layout, 0).point([90.0, 792.0 - row(2) - 4.0]);
        app.follow_at(&ctx, on_chapter, super::Landing::Overview);
        frames_until(&mut app, &ctx, |app| app.overview.is_some(), |_| {});
        assert_eq!(app.overview.as_ref().unwrap().places[0].0, 3);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_overview_of_a_link_on_a_raised_mark_marks_its_whole_footnote() {
        // Text that ends a text object of its own, to set a mark raised or a line in smaller type.
        let raised = ") Tj ET BT /F1 8 Tf 73 705 Td (1";
        let from: &[(f32, f32, &str)] = &[(46.0, 700.0, "word"), (73.0, 700.0, raised)];
        let small = |x: u8, y: u8, text: &str| format!(") Tj ET BT /F1 9 Tf {x} {y} Td ({text}");
        let (first, second, next) = (small(90, 100, "1The footnote starts here and"), small(72, 89, "ends here."), small(90, 78, "2The next one."));
        let body = "The text of the page, which is most of what is written on it.";
        let page: &[(f32, f32, &str)] =
            &[(72.0, 600.0, body), (72.0, 586.0, body), (90.0, 100.0, &first), (72.0, 89.0, &second), (90.0, 78.0, &next)];
        // The link points a little above the footnote.
        let (at, y, band) = first_overview_place("footnote", text_pdf(&[from, page], Some(([70.0, 696.0, 100.0, 712.0], 1, Some(116.0)))));
        let Some(Band::Over(footnote)) = band else { panic!("{band:?}") };
        assert_eq!(at, 1);
        let bottom = y + footnote.height;
        assert!(y < 792.0 - 100.0 && bottom > 792.0 - 89.0 && bottom < 792.0 - 78.0, "{y} to {bottom}");
    }

    #[test]
    fn the_overview_of_a_link_to_the_foot_of_a_caption_marks_the_caption_and_not_what_follows() {
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "Look here")];
        let page: &[(f32, f32, &str)] = &[
            (72.0, 400.0, "Figure 1: A caption that is long enough to wrap onto a"),
            (72.0, 386.0, "second line."),
            (72.0, 352.0, "The text that follows the figure."),
        ];
        let (at, y, band) = first_overview_place("caption-foot", text_pdf(&[from, page], Some(([70.0, 696.0, 100.0, 712.0], 1, Some(382.0)))));
        let Some(Band::Over(caption)) = band else { panic!("{band:?}") };
        assert_eq!(at, 1);
        let bottom = y + caption.height;
        assert!(y < 792.0 - 400.0 && bottom > 792.0 - 386.0 && bottom < 792.0 - 364.0, "{y} to {bottom}");
    }

    #[test]
    fn the_overview_of_a_citation_marks_its_whole_entry_with_or_without_a_link() {
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "[1] shows it")];
        let list: &[(f32, f32, &str)] = &[
            (72.0, 540.0, "References"),
            (72.0, 500.0, "[1] A. Made. A first long title that"),
            (96.0, 486.0, "goes on to a second line and"),
            (96.0, 472.0, "ends on a third."),
            (72.0, 458.0, "[2] B. Up. Another title."),
        ];
        // The link points above the entry, at the heading.
        for (name, link) in [("cite-link", Some(([70.0, 696.0, 100.0, 712.0], 1, Some(552.0)))), ("cite-smart", None)] {
            let (page, y, band) = first_overview_place(name, text_pdf(&[from, list], link));
            let Some(Band::Over(entry)) = band else { panic!("{name}: {band:?}") };
            assert_eq!(page, 1, "{name}");
            // As shown, y runs down: from above the first baseline to below the third, short of the next entry's.
            assert!(y < 792.0 - 500.0 && y > 792.0 - 540.0, "{name}: starts at {y}");
            let bottom = y + entry.height;
            assert!(bottom > 792.0 - 472.0 && bottom < 792.0 - 458.0, "{name}: ends at {bottom}");
        }
    }

    #[test]
    fn the_overview_of_a_section_reference_marks_its_heading_and_not_as_an_entry() {
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "Section 2 shows it")];
        let section: &[(f32, f32, &str)] = &[(72.0, 500.0, "2. Methods"), (72.0, 486.0, "The text of the section.")];
        let (page, y, band) = first_overview_place("section", text_pdf(&[from, section], None));
        assert_eq!(page, 1);
        let Some(Band::Over(heading)) = band else { panic!("{band:?}") };
        assert!(y + heading.height < 792.0 - 486.0, "it takes in the text below: {band:?}");
    }

    #[test]
    fn the_overview_of_a_link_to_the_space_above_a_heading_marks_the_heading() {
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "Look here")];
        let chapter: &[(f32, f32, &str)] = &[(72.0, 500.0, "Chapter 1"), (72.0, 400.0, "The text of the chapter.")];
        let (page, y, band) = first_overview_place("chapter", text_pdf(&[from, chapter], Some(([70.0, 696.0, 100.0, 712.0], 1, Some(740.0)))));
        assert_eq!(page, 1);
        let Some(Band::Over(heading)) = band else { panic!("{band:?}") };
        assert!(y < 792.0 - 500.0 && y + heading.height > 792.0 - 500.0, "{y} {heading:?}");
    }

    #[test]
    fn the_overview_of_an_equation_marks_its_pieces_with_or_without_a_link() {
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "Equation (1) shows it")];
        let page: &[(f32, f32, &str)] = &[
            (72.0, 540.0, "A sentence that comes before the equation"),
            (200.0, 510.0, "x + 1"),
            (200.0, 498.0, "y + 2"),
            (400.0, 504.0, "(1)"),
            (72.0, 470.0, "A sentence that comes after the equation"),
        ];
        for (name, link) in [("eq-link", Some(([70.0, 696.0, 140.0, 712.0], 1, Some(518.0)))), ("eq-smart", None)] {
            let (at, y, band) = first_overview_place(name, text_pdf(&[from, page], link));
            let Some(Band::Over(equation)) = band else { panic!("{name}: {band:?}") };
            assert_eq!(at, 1, "{name}");
            assert!(y < 792.0 - 510.0 && y > 792.0 - 540.0, "{name}: starts at {y}");
            let bottom = y + equation.height;
            assert!(bottom > 792.0 - 498.0 && bottom < 792.0 - 480.0, "{name}: ends at {bottom}");
            assert!(equation.left <= 200.0 && equation.left + equation.width < 400.0, "{name}: {equation:?}");
        }
    }

    #[test]
    fn the_overview_of_an_equation_leaves_out_a_number_on_the_same_line() {
        let page: &[(f32, f32, &str)] = &[(72.0, 540.0, "A sentence that comes before"), (200.0, 504.0, "x + 1 = f(2)                    (1)")];
        // By its number, and by where the link points.
        for (name, label) in [("eq-line", "Equation (1) shows it"), ("eq-line-spot", "This shows it")] {
            let from: &[(f32, f32, &str)] = &[(72.0, 700.0, label)];
            let (_, _, band) = first_overview_place(name, text_pdf(&[from, page], Some(([70.0, 696.0, 140.0, 712.0], 1, Some(514.0)))));
            let Some(Band::Over(equation)) = band else { panic!("{name}: {band:?}") };
            // Past the "f(2)", but not as far as the number.
            assert!(equation.width > 45.0 && equation.width < 100.0, "{name}: {equation:?}");
        }
    }

    #[test]
    fn the_overview_of_a_link_to_an_item_of_a_list_is_not_the_equation_with_its_number() {
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "(1) shows it")];
        let page: &[(f32, f32, &str)] = &[
            (72.0, 600.0, "(1) An item of a list, which the link is to"),
            (72.0, 540.0, "A sentence that comes before the equation"),
            (200.0, 504.0, "x + 1"),
            (400.0, 504.0, "(1)"),
        ];
        let (_, y, _) = first_overview_place("eq-item", text_pdf(&[from, page], Some(([70.0, 696.0, 90.0, 712.0], 1, Some(610.0)))));
        assert!(y < 792.0 - 540.0, "starts at {y}");
    }

    #[test]
    fn a_zoomed_overview_moves_across_to_the_mark_of_an_entry_and_draws_it_as_set() {
        use crate::config::{OverviewMark, OverviewZoom};

        // An entry far to the right of the middle of its page, out of sight of an overview zoomed in on the middle.
        let from: &[(f32, f32, &str)] = &[(72.0, 700.0, "[1] shows it")];
        let list: &[(f32, f32, &str)] = &[(480.0, 500.0, "[1] A. Made.")];
        let pdf = text_pdf(&[from, list], Some(([70.0, 696.0, 100.0, 712.0], 1, Some(512.0))));
        for (name, mark) in [("side-band", OverviewMark::Band), ("side-box", OverviewMark::Box)] {
            let (mut app, ctx, data) = app_on(name, pdf.clone());
            app.config.overview.mark = mark;
            app.config.overview.zoom = OverviewZoom::Fit(4.0);
            frames_until(&mut app, &ctx, |app| app.doc.text.iter().all(Option::is_some), |_| {});
            app.finish_structure();
            let on_link = app.view.transform(&app.doc.layout, 0).point([75.0, 792.0 - 704.0]);
            app.follow_at(&ctx, on_link, super::Landing::Overview);
            let theme = app.config.active_theme();
            let (fill, accent) = (theme.overview_band.egui(), theme.ui_accent.egui());
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0))), ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| app.frame(ui));
            output.textures_delta.clear();
            let rects = output.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some(r) } else { None });
            let (mut bands, mut boxes) = (Vec::new(), Vec::new());
            for r in rects {
                if r.fill == fill {
                    bands.push(r.rect);
                }
                if r.stroke.color == accent && r.stroke_kind == egui::StrokeKind::Outside {
                    boxes.push(r.rect);
                }
            }
            let (drawn, other) = if mark == OverviewMark::Band { (bands, boxes) } else { (boxes, bands) };
            assert_eq!((drawn.len(), other.len()), (1, 0), "{name}");
            let (left, right) = (drawn[0].left_center(), drawn[0].right_center());
            assert!(app.over_overview(left) && app.over_overview(right), "{name}: {:?} is out of the overview", drawn[0]);
            let _ = std::fs::remove_dir_all(data);
        }
    }

    /// An app in visual mode with the caret on glyph `at` of a page of three paragraphs of one line each.
    fn visual_app(name: &str, at: usize) -> (App, egui::Context, PathBuf) {
        let lines: &[(f32, f32, &str)] =
            &[(72.0, 700.0, "One (two) [six] \"ten\". And more."), (72.0, 640.0, "Second paragraph here."), (72.0, 580.0, "Third one.")];
        let (mut app, ctx, data) = app_on(name, text_pdf(&[lines], None));
        frames_until(&mut app, &ctx, |app| app.doc.text.iter().all(Option::is_some), |_| {});
        app.enter_visual((0, at), (0, at), Shape::Stream);
        (app, ctx, data)
    }

    /// Types `keys` and gives the selected glyphs, from the first to the last.
    fn typed(app: &mut App, ctx: &egui::Context, keys: &str) -> (usize, usize) {
        app.keys(ctx, &[egui::Event::Text(keys.to_owned())]);
        let super::Mode::Visual(state) = &app.mode else { panic!("{keys} left visual mode") };
        (state.anchor.1.min(state.caret.1), state.anchor.1.max(state.caret.1))
    }

    #[test]
    fn a_count_lasts_to_the_end_of_a_text_objects_keys_and_not_past_keys_that_are_none() {
        let (mut app, ctx, data) = visual_app("count", 0);
        let one = typed(&mut app, &ctx, "ip");
        app.enter_visual((0, 0), (0, 0), Shape::Stream);
        let two = typed(&mut app, &ctx, "2ip");
        assert!(two.0 == one.0 && two.1 > one.1, "{one:?} {two:?}");
        app.enter_visual((0, 0), (0, 0), Shape::Stream);
        assert_eq!(typed(&mut app, &ctx, "2ix"), (0, 0));
        assert_eq!(typed(&mut app, &ctx, "ip"), one, "the count went with the keys that did nothing");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_keys_of_each_text_object_select_it_though_their_second_key_is_a_motion_alone() {
        // On the "w" of "two", the "i" of "six" and the "e" of "ten".
        let (mut app, ctx, data) = visual_app("objects", 0);
        let inside = [("i(", 6, 3), ("i)", 6, 3), ("i[", 12, 3), ("i]", 12, 3), ("i\"", 18, 3)];
        let around = [("a(", 6, 5), ("a)", 6, 5), ("a[", 12, 5), ("a]", 12, 5), ("a\"", 18, 5)];
        for (keys, at, length) in inside.into_iter().chain(around) {
            app.enter_visual((0, at), (0, at), Shape::Stream);
            let (first, last) = typed(&mut app, &ctx, keys);
            assert!((first..=last).contains(&at) && last - first + 1 == length, "{keys}: {first}..{last}");
        }
        app.enter_visual((0, 0), (0, 0), Shape::Stream);
        let sentence = typed(&mut app, &ctx, "is");
        assert!(sentence.1 < typed(&mut app, &ctx, "ip").1, "a sentence is part of the paragraph");
        for (forward, back) in [(")", "("), ("}", "{")] {
            app.enter_visual((0, 0), (0, 0), Shape::Stream);
            let end = typed(&mut app, &ctx, forward).1;
            assert!(end > 0, "{forward}");
            app.enter_visual((0, end), (0, end), Shape::Stream);
            assert!(typed(&mut app, &ctx, back).0 < end, "{back}");
        }
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_motion_of_two_keys_moves_the_caret_and_the_end_of_a_highlight() {
        // From the last letter of "two" back to the end of "One".
        let (mut app, ctx, data) = visual_app("two-keys", 7);
        assert_eq!(typed(&mut app, &ctx, "ge"), (2, 7));
        app.enter_visual((0, 0), (0, 7), Shape::Stream);
        app.keys(&ctx, &[egui::Event::Text("H".to_owned())]);
        let id = app.side.annotations.last().expect("a highlight").id();
        app.start_edit(id, false);
        app.keys(&ctx, &[egui::Event::Text("ge".to_owned())]);
        let Some(crate::store::Annotation::Highlight { text, .. }) = app.editing() else { panic!("a highlight being edited") };
        assert_eq!(text, "One");
        // Keys that are no binding are dropped together, and the key after them works.
        app.keys(&ctx, &[egui::Event::Text("gxw".to_owned())]);
        let Some(crate::store::Annotation::Highlight { text, .. }) = app.editing() else { panic!("a highlight being edited") };
        assert!(text.len() > "One".len(), "{text}");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_highlight_of_the_first_word_of_a_page_stays_whole_when_the_word_end_before_is_on_another_page() {
        let (mut app, ctx, data) = app_on("page-top", text_pdf(&[&[(72.0, 700.0, "alpha beta")], &[(72.0, 700.0, "gamma delta")]], None));
        frames_until(&mut app, &ctx, |app| app.doc.text.iter().all(Option::is_some), |_| {});
        app.enter_visual((1, 0), (1, 4), Shape::Stream);
        app.keys(&ctx, &[egui::Event::Text("H".to_owned())]);
        let id = app.side.annotations.last().expect("a highlight").id();
        app.start_edit(id, false);
        app.keys(&ctx, &[egui::Event::Text("ge".to_owned())]);
        let Some(crate::store::Annotation::Highlight { text, .. }) = app.editing() else { panic!("a highlight being edited") };
        assert_eq!(text, "gamma");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_users_visual_binding_wins_over_a_newer_default_with_the_same_keys() {
        // On the "e" of "ten", inside quotes.
        let (mut app, ctx, data) = visual_app("same-keys", 18);
        let mut select = |bound: &str| {
            let config = Config::load_str(&format!("[keys.visual]\n{bound} = [\"ge\"]")).unwrap();
            app.keymap = crate::keymap::Keymap::new(&config.keys, &Default::default()).0;
            app.enter_visual((0, 18), (0, 18), Shape::Stream);
            typed(&mut app, &ctx, "ge")
        };
        let (first, last) = select("end");
        assert!(first == 18 && last > 18, "to the word's end, not back: {first}..{last}");
        let (first, last) = select("inside_quotes");
        assert!(first < 18 && last > 18, "the text in the quotes: {first}..{last}");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_half_made_portal_stays_over_a_reload_and_is_dropped_with_another_document() {
        let pdf = text_pdf(&[&[(72.0, 700.0, "a page")]], None);
        let (mut app, ctx, data) = app_on("portal", pdf.clone());
        let open = |app: &mut App, name: &str, after: After| {
            let path = data.join(name);
            std::fs::write(&path, pdf.as_slice()).unwrap();
            app.open(&ctx, &path, after);
            frames_until(app, &ctx, |app| app.loading.is_none() && app.doc.path() == Some(path.as_path()), |_| {});
        };
        open(&mut app, "a.pdf", After::Command);
        app.run(&ctx, Action::Portal, None);
        open(&mut app, "a.pdf", After::Reload);
        assert!(app.transient.pending_portal.is_some(), "a reload keeps it");
        open(&mut app, "b.pdf", After::Command);
        assert!(app.transient.pending_portal.is_none(), "it was started in the document left");
        let _ = std::fs::remove_dir_all(data);
    }

    /// Types `.`, then the hint of the first word of the second paragraph.
    fn repeat_on_the_second_paragraph(app: &mut App, ctx: &egui::Context) {
        app.keys(ctx, &[egui::Event::Text(".".to_owned())]);
        frames_until(app, ctx, |app| matches!(&app.mode, super::Mode::Hint(h) if h.ready), |_| {});
        let super::Mode::Hint(hints) = &app.mode else { panic!("no hints") };
        let mut words: Vec<_> = hints.targets.iter().collect();
        words.sort_by(|a, b| a.rect[1].total_cmp(&b.rect[1]).then(a.rect[0].total_cmp(&b.rect[0])));
        let second = words.iter().find(|t| t.rect[1] > words[0].rect[3]).map(|t| t.label.clone()).unwrap();
        app.keys(ctx, &[egui::Event::Text(second)]);
    }

    /// The text of each highlight, in the order they were made.
    fn highlighted(app: &App) -> Vec<&str> {
        app.side
            .annotations
            .iter()
            .filter_map(|a| match a {
                crate::store::Annotation::Highlight { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn repeat_marks_what_the_last_text_object_would_take_at_the_word_picked() {
        let (mut app, ctx, data) = visual_app("repeat", 0);
        app.keys(&ctx, &[egui::Event::Text("isH".to_owned())]);
        assert!(matches!(app.mode, super::Mode::Normal));
        repeat_on_the_second_paragraph(&mut app, &ctx);
        assert!(matches!(app.mode, super::Mode::Normal) && app.selection.is_none());
        let marked = highlighted(&app);
        assert!(marked.len() == 2 && marked[1] == "Second paragraph here.", "{marked:?}");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn repeat_takes_the_text_object_with_its_count_from_the_word_picked() {
        let (mut app, ctx, data) = visual_app("repeat-count", 0);
        app.keys(&ctx, &[egui::Event::Text("2ipH".to_owned())]);
        repeat_on_the_second_paragraph(&mut app, &ctx);
        let marked = highlighted(&app);
        assert!(marked.len() == 2 && marked[1].contains("Second") && marked[1].contains("Third"), "{marked:?}");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_text_object_is_repeated_only_if_nothing_shaped_the_selection_after_it() {
        let (mut app, ctx, data) = visual_app("repeat-shaped", 0);
        // Each of these after `is` can leave the very glyphs the sentence took: a motion and back, swapping ends, V and v.
        for keys in ["islhH", "isoH", "isVvH"] {
            app.enter_visual((0, 0), (0, 0), Shape::Stream);
            app.keys(&ctx, &[egui::Event::Text(keys.to_owned())]);
            assert!(app.last_repeat.is_some_and(|last| last.object.is_none()), "{keys}: {:?}", app.last_repeat);
        }
        repeat_on_the_second_paragraph(&mut app, &ctx);
        assert_eq!(highlighted(&app).last(), Some(&"Second"), "without an object, the word alone");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn repeat_in_visual_mode_marks_the_selection_there_is_and_a_copy_of_nothing_is_not_kept() {
        let (mut app, ctx, data) = visual_app("repeat-selected", 0);
        app.keys(&ctx, &[egui::Event::Text("isH".to_owned())]);
        let kept = app.last_repeat;
        app.keys(&ctx, &[egui::Event::Text("y".to_owned())]);
        assert_eq!(app.last_repeat, kept, "there was nothing to copy");
        app.enter_visual((0, 0), (0, 2), Shape::Stream);
        app.keys(&ctx, &[egui::Event::Text(".".to_owned())]);
        assert!(matches!(app.mode, super::Mode::Normal) && app.selection.is_none(), "no hints, and nothing left selected");
        assert_eq!(highlighted(&app).last(), Some(&"One"));
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn repeat_marks_nothing_where_its_text_object_finds_nothing() {
        // On the "w" of "(two)"; the second paragraph has no brackets.
        let (mut app, ctx, data) = visual_app("repeat-none", 6);
        app.keys(&ctx, &[egui::Event::Text("i(H".to_owned())]);
        let before = highlighted(&app).len();
        repeat_on_the_second_paragraph(&mut app, &ctx);
        assert_eq!(highlighted(&app).len(), before);
        assert!(matches!(app.mode, super::Mode::Normal) && app.selection.is_none());
        let _ = std::fs::remove_dir_all(data);
    }
}
