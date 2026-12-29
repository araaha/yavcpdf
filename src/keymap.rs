//! Key notation, bindings and the vim-style pending state: counts and multi-key sequences.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::field::Edit;

use serde::Deserialize;

/// How long a sequence that is both complete and the start of a longer one waits for more keys.
const AMBIGUOUS_WAIT: Duration = Duration::from_millis(800);

/// The one table of the actions, a row each: the variant, its name and its scope. It makes `Action`, `Action::ALL`, `name` and `scope`,
/// so they cannot disagree. The rows are in declaration order, which is the order of `Action` and of the lists taken from it.
macro_rules! actions {
    ($($(#[$doc:meta])* $variant:ident => $name:literal, $scope:ident;)+) => {
        /// Everything a key can be bound to. The snake_case names are the internal and `:` command names; `config::key_name` gives the spelling under `[keys]`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Action {
            $($(#[$doc])* $variant,)+
        }

        impl Action {
            /// Every action, in declaration order.
            pub const ALL: [Self; [$($name),+].len()] = [$(Self::$variant),+];

            /// The internal name, which is also what `:name` runs; `config::key_name` gives the spelling under `[keys]`.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }

            fn scope(self) -> Scope {
                match self {
                    $(Self::$variant => Scope::$scope,)+
                }
            }
        }
    };
}

/// Where an action works. All but `Normal` work in one mode alone, so they can share keys with what the same keys do in normal mode.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Normal,
    /// The text fields.
    Field,
    /// The placing of an item.
    Place,
    Visual,
    /// Visual mode too, but tried after `yank` and the other older keys, so that a key the user bound to one of those keeps doing that.
    VisualLater,
    /// A marked block.
    Block,
    /// The editing of an annotation.
    Annotation,
}

actions! {
    Cancel => "cancel", Normal;
    ScrollDown => "scroll_down", Normal;
    ScrollUp => "scroll_up", Normal;
    ScrollLeft => "scroll_left", Normal;
    ScrollRight => "scroll_right", Normal;
    HalfDown => "half_down", Normal;
    HalfUp => "half_up", Normal;
    ScreenDown => "screen_down", Normal;
    ScreenUp => "screen_up", Normal;
    NextPage => "next_page", Normal;
    PrevPage => "prev_page", Normal;
    GotoFirst => "goto_first", Normal;
    GotoLast => "goto_last", Normal;
    EdgeLeft => "edge_left", Normal;
    EdgeRight => "edge_right", Normal;
    Center => "center", Normal;
    ZoomIn => "zoom_in", Normal;
    ZoomOut => "zoom_out", Normal;
    FitWidth => "fit_width", Normal;
    FitHeight => "fit_height", Normal;
    RotateCw => "rotate_cw", Normal;
    RotateCcw => "rotate_ccw", Normal;
    ToggleTwoPage => "toggle_two_page", Normal;
    ToggleCover => "toggle_cover", Normal;
    ToggleRecolor => "toggle_recolor", Normal;
    SearchForward => "search_forward", Normal;
    SearchBackward => "search_backward", Normal;
    SearchNext => "search_next", Normal;
    SearchPrev => "search_prev", Normal;
    SetMark => "set_mark", Normal;
    GotoMark => "goto_mark", Normal;
    AlternateFile => "alternate_file", Normal;
    JumpBack => "jump_back", Normal;
    JumpForward => "jump_forward", Normal;
    Command => "command", Normal;
    HintSelect => "hint_select", Normal;
    Visual => "visual", Normal;
    VisualLine => "visual_line", Normal;
    Block => "block", Normal;
    HintLink => "hint_link", Normal;
    HintForm => "hint_form", Normal;
    Yank => "yank", Normal;
    Portal => "portal", Normal;
    GotoPortal => "goto_portal", Normal;
    DeletePortal => "delete_portal", Normal;
    EditPortal => "edit_portal", Normal;
    TogglePortalWindow => "toggle_portal_window", Normal;
    ToggleToc => "toggle_toc", Normal;
    ShowBookmarks => "show_bookmarks", Normal;
    ShowAnnotations => "show_annotations", Normal;
    AddBookmark => "add_bookmark", Normal;
    ToggleStatusbar => "toggle_statusbar", Normal;
    ToggleHotbar => "toggle_hotbar", Normal;
    ToolHighlight => "tool_highlight", Normal;
    ToolUnderline => "tool_underline", Normal;
    ToolStrike => "tool_strike", Normal;
    HighlightSelection => "highlight_selection", Normal;
    UnderlineSelection => "underline_selection", Normal;
    StrikeSelection => "strike_selection", Normal;
    CommentSelection => "comment_selection", Normal;
    ToolDraw => "tool_draw", Normal;
    ToolErase => "tool_erase", Normal;
    ToolNote => "tool_note", Normal;
    ToolFill => "tool_fill", Normal;
    FillText => "fill_text", Normal;
    FillDate => "fill_date", Normal;
    FillCheck => "fill_check", Normal;
    FillCross => "fill_cross", Normal;
    FillDot => "fill_dot", Normal;
    FillLine => "fill_line", Normal;
    FillSign => "fill_sign", Normal;
    ToolWidthDown => "tool_width_down", Normal;
    ToolWidthUp => "tool_width_up", Normal;
    DeleteAnnotation => "delete_annotation", Normal;
    EditAnnotation => "edit_annotation", Normal;
    Undo => "undo", Normal;
    Redo => "redo", Normal;
    ToggleTheme => "toggle_theme", Normal;
    SwapTheme => "swap_theme", Normal;
    ToggleLinks => "toggle_links", Normal;
    ToggleFields => "toggle_fields", Normal;
    SmartJump => "smart_jump", Normal;
    SmartReferences => "smart_references", Normal;
    Overview => "overview", Normal;
    GotoOverview => "goto_overview", Normal;
    OverviewNext => "overview_next", Normal;
    OverviewPrev => "overview_prev", Normal;
    ToggleFullscreen => "toggle_fullscreen", Normal;
    TogglePresentation => "toggle_presentation", Normal;
    Reload => "reload", Normal;
    Quit => "quit", Normal;
    Open => "open", Normal;
    Protect => "protect", Normal;
    Unprotect => "unprotect", Normal;
    EditLeft => "edit_left", Field;
    EditRight => "edit_right", Field;
    EditWordLeft => "edit_word_left", Field;
    EditWordRight => "edit_word_right", Field;
    EditStart => "edit_start", Field;
    EditEnd => "edit_end", Field;
    EditBackspace => "edit_backspace", Field;
    EditDelete => "edit_delete", Field;
    EditEraseWord => "edit_erase_word", Field;
    EditDeleteWord => "edit_delete_word", Field;
    EditEraseBlank => "edit_erase_blank", Field;
    EditEraseToStart => "edit_erase_to_start", Field;
    EditEraseToEnd => "edit_erase_to_end", Field;
    EditUndo => "edit_undo", Field;
    EditHistoryPrev => "edit_history_prev", Field;
    EditHistoryNext => "edit_history_next", Field;
    PlaceNote => "place_note", Normal;
    PlaceText => "place_text", Normal;
    PlaceDate => "place_date", Normal;
    PlaceCheck => "place_check", Normal;
    PlaceCross => "place_cross", Normal;
    PlaceDot => "place_dot", Normal;
    PlaceLine => "place_line", Normal;
    PlaceSign => "place_sign", Normal;
    PlaceLeft => "place_left", Place;
    PlaceRight => "place_right", Place;
    PlaceUp => "place_up", Place;
    PlaceDown => "place_down", Place;
    VisualLeft => "visual_left", Visual;
    VisualRight => "visual_right", Visual;
    VisualDown => "visual_down", Visual;
    VisualUp => "visual_up", Visual;
    VisualWord => "visual_word", Visual;
    VisualBack => "visual_back", Visual;
    VisualEnd => "visual_end", Visual;
    VisualLineStart => "visual_line_start", Visual;
    VisualLineEnd => "visual_line_end", Visual;
    VisualSwap => "visual_swap", Visual;
    VisualHighlight => "visual_highlight", Visual;
    VisualUnderline => "visual_underline", Visual;
    VisualStrike => "visual_strike", Visual;
    VisualComment => "visual_comment", Visual;
    VisualHint => "visual_hint", Visual;
    VisualYankImage => "visual_yank_image", Visual;
    VisualSaveImage => "visual_save_image", Visual;
    VisualInsideParagraph => "visual_inside_paragraph", VisualLater;
    VisualParagraphEnd => "visual_paragraph_end", VisualLater;
    VisualParagraphStart => "visual_paragraph_start", VisualLater;
    VisualInsideSentence => "visual_inside_sentence", VisualLater;
    VisualSentenceEnd => "visual_sentence_end", VisualLater;
    VisualSentenceStart => "visual_sentence_start", VisualLater;
    VisualInsideBrackets => "visual_inside_brackets", VisualLater;
    VisualInsideSquareBrackets => "visual_inside_square_brackets", VisualLater;
    VisualInsideQuotes => "visual_inside_quotes", VisualLater;
    VisualAroundBrackets => "visual_around_brackets", VisualLater;
    VisualAroundSquareBrackets => "visual_around_square_brackets", VisualLater;
    VisualAroundQuotes => "visual_around_quotes", VisualLater;
    VisualEndBack => "visual_end_back", VisualLater;
    BlockLeft => "block_left", Block;
    BlockRight => "block_right", Block;
    BlockUp => "block_up", Block;
    BlockDown => "block_down", Block;
    BlockJumpRight => "block_jump_right", Block;
    BlockJumpLeft => "block_jump_left", Block;
    BlockJumpDown => "block_jump_down", Block;
    BlockJumpUp => "block_jump_up", Block;
    BlockHalfRight => "block_half_right", Block;
    BlockEdgeLeft => "block_edge_left", Block;
    BlockEdgeRight => "block_edge_right", Block;
    BlockSwap => "block_swap", Block;
    BlockYank => "block_yank", Block;
    BlockYankImage => "block_yank_image", Block;
    BlockSaveImage => "block_save_image", Block;
    BlockPortal => "block_portal", Block;
    BlockSlow => "block_slow", Block;
    AnnotationLeft => "annotation_left", Annotation;
    AnnotationRight => "annotation_right", Annotation;
    AnnotationUp => "annotation_up", Annotation;
    AnnotationDown => "annotation_down", Annotation;
    AnnotationSmaller => "annotation_smaller", Annotation;
    AnnotationLarger => "annotation_larger", Annotation;
    AnnotationText => "annotation_text", Annotation;
    AnnotationDelete => "annotation_delete", Annotation;
    AnnotationWordForward => "annotation_word_forward", Annotation;
    AnnotationWordBack => "annotation_word_back", Annotation;
    AnnotationWordEnd => "annotation_word_end", Annotation;
    AnnotationWordEndBack => "annotation_word_end_back", Annotation;
    AnnotationSwapEnd => "annotation_swap_end", Annotation;
    /// Last, so that a key the user bound to another action keeps doing that.
    Repeat => "repeat", Normal;
}

impl Action {
    /// The action with this name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == name)
    }

    /// Whether the command menu lists this, and `:name` runs it: not `command` and `cancel`, which
    /// only make sense from a key, and not the edit actions (`edit_*` internally), which work in a text field alone.
    pub fn is_listed(self) -> bool {
        !matches!(self, Self::Command | Self::Cancel) && !self.scoped()
    }

    /// Whether this works in one mode alone, the text fields, the placing of an item, visual mode, a marked block or the editing of an
    /// annotation, so it can share keys with what the same keys do in normal mode.
    pub fn scoped(self) -> bool {
        self.scope() != Scope::Normal
    }

    fn in_scope(scope: Scope) -> impl Iterator<Item = Self> {
        Self::ALL.into_iter().filter(move |a| a.scope() == scope)
    }

    /// The actions that mean something while an annotation is edited. A key bound to several runs the first.
    pub fn edit_actions() -> impl Iterator<Item = Self> {
        Self::in_scope(Scope::Annotation)
    }

    /// The actions that mean something in visual mode. A key bound to several runs the first, so `repeat` comes last.
    pub fn visual_actions() -> impl Iterator<Item = Self> {
        let older = Self::in_scope(Scope::Visual).chain([Self::Yank, Self::Visual, Self::VisualLine]);
        older.chain(Self::in_scope(Scope::VisualLater)).chain([Self::Repeat])
    }

    /// What this does to a text field, if it is an edit action (`edit_*` internally). Those work in a text
    /// field and nowhere else, so they can share keys with what the same keys do in normal mode.
    fn edit(self) -> Option<Edit> {
        Some(match self {
            Self::EditLeft => Edit::Left,
            Self::EditRight => Edit::Right,
            Self::EditWordLeft => Edit::WordLeft,
            Self::EditWordRight => Edit::WordRight,
            Self::EditStart => Edit::Start,
            Self::EditEnd => Edit::End,
            Self::EditBackspace => Edit::Backspace,
            Self::EditDelete => Edit::Delete,
            Self::EditEraseWord => Edit::EraseWord,
            Self::EditDeleteWord => Edit::DeleteWord,
            Self::EditEraseBlank => Edit::EraseBlank,
            Self::EditEraseToStart => Edit::EraseToStart,
            Self::EditEraseToEnd => Edit::EraseToEnd,
            Self::EditUndo => Edit::Undo,
            Self::EditHistoryPrev => Edit::HistoryPrev,
            Self::EditHistoryNext => Edit::HistoryNext,
            _ => return None,
        })
    }
}

/// One key press. Printable keys hold their character as typed (`G`, `/`), so shift is only set
/// for named keys and for keys held with control or alt.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Stroke {
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Stroke {
    /// A key with no modifiers.
    pub fn plain(key: &str) -> Self {
        Self { key: key.to_owned(), ctrl: false, alt: false, shift: false }
    }

    /// The stroke for a typed character.
    pub fn from_char(c: char) -> Self {
        if c == ' ' { Self::plain("space") } else { Self::plain(&c.to_string()) }
    }

    /// The stroke for a key event, or `None` for a printable key without control or alt: those
    /// arrive as text, which respects the keyboard layout.
    pub fn from_key(key: egui::Key, mods: egui::Modifiers) -> Option<Self> {
        let chord = mods.ctrl || mods.alt;
        // Ctrl+6 is Ctrl+^ whether or not the layout needs shift for the caret, as in vim.
        if key == egui::Key::Num6 && mods.ctrl && !mods.alt {
            return Some(Self { key: "^".to_owned(), ctrl: true, alt: false, shift: false });
        }
        let name = match named_key(key) {
            Some(name) => name.to_owned(),
            None if chord => key.symbol_or_name().to_lowercase(),
            None => return None,
        };
        if name == "space" && !chord && !mods.shift {
            return None;
        }
        Some(Self { key: name, ctrl: mods.ctrl, alt: mods.alt, shift: mods.shift })
    }

    /// The character this stroke types into a text field, if it types one.
    pub fn text(&self) -> Option<char> {
        if self.ctrl || self.alt {
            return None;
        }
        if self.key == "space" {
            return Some(' ');
        }
        let mut chars = self.key.chars();
        let c = chars.next()?;
        chars.next().is_none().then_some(c)
    }

    /// Whether this is the named key with no modifiers.
    pub fn is(&self, key: &str) -> bool {
        self.key == key && !self.ctrl && !self.alt && !self.shift
    }

    /// Whether this is control and `key`.
    pub fn is_ctrl(&self, key: &str) -> bool {
        self.key == key && self.ctrl && !self.alt
    }

    /// The stroke in the notation of the `[keys]` table.
    pub fn notation(&self) -> String {
        let mods = format!("{}{}{}", if self.ctrl { "C-" } else { "" }, if self.alt { "A-" } else { "" }, if self.shift { "S-" } else { "" });
        if mods.is_empty() && self.key.chars().count() == 1 { self.key.clone() } else { format!("<{mods}{}>", self.key) }
    }
}

fn named_key(key: egui::Key) -> Option<&'static str> {
    use egui::Key;
    Some(match key {
        Key::Escape => "esc",
        Key::Tab => "tab",
        Key::Enter => "cr",
        Key::Backspace => "bs",
        Key::Delete => "del",
        Key::Space => "space",
        Key::ArrowUp => "up",
        Key::ArrowDown => "down",
        Key::ArrowLeft => "left",
        Key::ArrowRight => "right",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::Home => "home",
        Key::End => "end",
        Key::F1 => "f1",
        Key::F2 => "f2",
        Key::F3 => "f3",
        Key::F4 => "f4",
        Key::F5 => "f5",
        Key::F6 => "f6",
        Key::F7 => "f7",
        Key::F8 => "f8",
        Key::F9 => "f9",
        Key::F10 => "f10",
        Key::F11 => "f11",
        Key::F12 => "f12",
        _ => return None,
    })
}

/// The canonical name for a key inside `<...>`.
fn canonical_key(name: &str) -> Option<String> {
    if name.chars().count() == 1 {
        return Some(name.to_owned());
    }
    let lower = name.to_lowercase();
    let named = match lower.as_str() {
        "esc" | "escape" => "esc",
        "cr" | "enter" | "return" => "cr",
        "bs" | "backspace" => "bs",
        "del" | "delete" => "del",
        "lt" => "<",
        "gt" => ">",
        "tab" | "space" | "up" | "down" | "left" | "right" | "pageup" | "pagedown" | "home" | "end" => lower.as_str(),
        f if f.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n)) => f,
        _ => return None,
    };
    Some(named.to_owned())
}

/// Parses what is between `<` and `>`.
fn parse_bracket(token: &str) -> Option<Stroke> {
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    let mut rest = token;
    // A modifier needs a key after it, so `<C-->` is control and minus.
    while rest.len() > 2 {
        match rest.get(..2)? {
            "C-" | "c-" => ctrl = true,
            "A-" | "a-" | "M-" | "m-" => alt = true,
            "S-" | "s-" => shift = true,
            _ => break,
        }
        rest = &rest[2..];
    }
    let mut key = canonical_key(rest)?;
    // Ctrl+6 arrives as `<C-^>`, as in a terminal, so either spelling binds it.
    if ctrl && !alt && key == "6" {
        key = "^".to_owned();
        shift = false;
    }
    if key.chars().count() == 1 {
        if ctrl || alt {
            key = key.to_lowercase();
        } else if shift {
            // `<S-g>` is `G`, as typed; `<S-$>` is `$`.
            key = key.to_uppercase();
            shift = false;
        }
    }
    Some(Stroke { key, ctrl, alt, shift })
}

/// Parses a binding such as `gg`, `<C-d>`, `<S-g>` or `g<S-c>`.
pub fn parse_sequence(text: &str) -> Result<Vec<Stroke>, String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let bracket = (c == '<').then(|| rest[1..].find('>').map(|end| (end, parse_bracket(&rest[1..=end])))).flatten();
        match bracket {
            Some((end, Some(stroke))) => {
                out.push(stroke);
                rest = &rest[end + 2..];
            }
            Some((_, None)) if rest.len() > 1 => return Err(format!("unknown key in \"{text}\"")),
            _ => {
                out.push(Stroke::from_char(c));
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    if out.is_empty() { Err("empty key binding".to_owned()) } else { Ok(out) }
}

/// What a key sequence runs: an action, or the web search of the site of that name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bound {
    Action(Action),
    Web(String),
}

/// How some strokes stand to the bindings of an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sequence {
    /// They are one of its bindings.
    Exact,
    /// They begin one, and are none themselves.
    Prefix,
    Unbound,
}

/// All bindings.
#[derive(Clone, Debug, Default)]
pub struct Keymap {
    binds: Vec<(Vec<Stroke>, Action)>,
    sites: Vec<(Vec<Stroke>, String)>,
}

impl Keymap {
    /// Builds the keymap from the config tables: `sites` holds the keys of each web search by name.
    /// Invalid bindings are skipped and reported. A site never replaces an action's binding, nor
    /// another site's: the first by name keeps it.
    pub fn new(table: &BTreeMap<Action, Vec<String>>, sites: &BTreeMap<String, String>) -> (Self, Vec<String>) {
        let mut map = Self::default();
        let mut errors = Vec::new();
        for (action, keys) in table {
            for key in keys {
                match parse_sequence(key) {
                    Ok(sequence) => map.binds.push((sequence, *action)),
                    Err(e) => errors.push(e),
                }
            }
        }
        map.add_sites(sites, &mut errors);
        (map, errors)
    }

    fn add_sites(&mut self, sites: &BTreeMap<String, String>, errors: &mut Vec<String>) {
        for (name, keys) in sites {
            let sequence = match parse_sequence(keys) {
                Ok(sequence) => sequence,
                Err(e) => {
                    errors.push(format!("web_search.{name}: {e}"));
                    continue;
                }
            };
            if self.binds.iter().any(|(s, a)| !a.scoped() && *s == sequence) {
                errors.push(format!("web_search.{name}: \"{keys}\" is already bound to an action"));
            } else if let Some((_, other)) = self.sites.iter().find(|(s, _)| *s == sequence) {
                errors.push(format!("web_search.{name}: \"{keys}\" is already used by web_search.{other}"));
            } else {
                self.sites.push((sequence, name.clone()));
            }
        }
    }

    /// Whether this one stroke is bound to `cancel`. A printable key never is here, so that it
    /// can still be typed into a bar: bound to `cancel`, it works in normal mode alone.
    pub fn cancels(&self, stroke: &Stroke) -> bool {
        stroke.text().is_none() && self.binds.iter().any(|(s, a)| *a == Action::Cancel && s.as_slice() == std::slice::from_ref(stroke))
    }

    /// Whether this one stroke alone is bound to `action`. Sequences are not considered.
    pub fn is(&self, stroke: &Stroke, action: Action) -> bool {
        self.binds.iter().any(|(s, a)| *a == action && s.as_slice() == std::slice::from_ref(stroke))
    }

    /// How `strokes` stand to the bindings of `action`, for a mode that reads its sequences itself. A whole
    /// binding is `Exact` even when a longer one starts with it.
    pub fn sequence(&self, strokes: &[Stroke], action: Action) -> Sequence {
        let mut starting = self.binds.iter().filter(|(s, a)| *a == action && s.starts_with(strokes)).peekable();
        if starting.peek().is_none() {
            Sequence::Unbound
        } else if starting.any(|(s, _)| s.len() == strokes.len()) {
            Sequence::Exact
        } else {
            Sequence::Prefix
        }
    }

    /// How `strokes` stand to the keys of the web searches, for visual mode, which reads its sequences itself, and the
    /// site they are all of.
    pub fn web_sequence(&self, strokes: &[Stroke]) -> (Sequence, Option<&str>) {
        if let Some((_, name)) = self.sites.iter().find(|(s, _)| s == strokes) {
            return (Sequence::Exact, Some(name));
        }
        let longer = self.sites.iter().any(|(s, _)| s.len() > strokes.len() && s.starts_with(strokes));
        (if longer { Sequence::Prefix } else { Sequence::Unbound }, None)
    }

    /// The characters that one printable stroke alone, bound to any of `actions`, types.
    pub fn typed_by(&self, actions: &[Action]) -> Vec<char> {
        self.binds.iter().filter(|(s, a)| actions.contains(a) && s.len() == 1).filter_map(|(s, _)| s[0].text()).collect()
    }

    /// What this one stroke does in a text field. As with `cancel`, a printable key never does
    /// anything here, so that it can still be typed.
    pub fn edit(&self, stroke: &Stroke) -> Option<Edit> {
        if stroke.text().is_some() {
            return None;
        }
        self.binds.iter().find(|(s, a)| a.edit().is_some() && s.as_slice() == std::slice::from_ref(stroke)).and_then(|(_, a)| a.edit())
    }

    fn exact(&self, strokes: &[Stroke]) -> Option<Bound> {
        let action = self.binds.iter().find(|(s, a)| s == strokes && !a.scoped()).map(|(_, a)| Bound::Action(*a));
        action.or_else(|| self.sites.iter().find(|(s, _)| s == strokes).map(|(_, name)| Bound::Web(name.clone())))
    }

    fn has_longer(&self, strokes: &[Stroke]) -> bool {
        let longer = |s: &Vec<Stroke>| s.len() > strokes.len() && s.starts_with(strokes);
        self.binds.iter().any(|(s, a)| !a.scoped() && longer(s)) || self.sites.iter().any(|(s, _)| longer(s))
    }
}

/// `strokes` as the status bar shows keys typed so far.
pub fn notation_of(strokes: &[Stroke]) -> String {
    strokes.iter().map(Stroke::notation).collect()
}

/// The keys typed so far of a count and a sequence.
#[derive(Clone, Debug, Default)]
pub struct Pending {
    count: Option<u32>,
    strokes: Vec<Stroke>,
    since: Option<Instant>,
}

impl Pending {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// What is typed so far, for the status bar.
    pub fn display(&self) -> String {
        let count = self.count.map(|c| c.to_string()).unwrap_or_default();
        let keys = notation_of(&self.strokes);
        format!("{count}{keys}")
    }

    /// Feeds one stroke, returning what it completes with its count.
    pub fn feed(&mut self, map: &Keymap, stroke: Stroke) -> Option<(Bound, Option<u32>)> {
        if self.strokes.is_empty() && self.feed_count(&stroke) {
            return None;
        }
        self.strokes.push(stroke);
        if map.has_longer(&self.strokes) {
            self.since = Some(Instant::now());
            return None;
        }
        let action = map.exact(&self.strokes);
        let count = self.count;
        self.clear();
        Some((action?, count))
    }

    /// Takes a digit into the count. `0` is a key of its own unless a count has started.
    fn feed_count(&mut self, stroke: &Stroke) -> bool {
        let digit = stroke.text().and_then(|c| c.to_digit(10));
        match digit {
            Some(d) if d != 0 || self.count.is_some() => {
                self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(d));
                true
            }
            _ => false,
        }
    }

    /// When a sequence that is also a binding has waited long enough, runs it. Returns how long
    /// to keep waiting otherwise.
    pub fn tick(&mut self, map: &Keymap, now: Instant) -> (Option<(Bound, Option<u32>)>, Option<Duration>) {
        let Some(since) = self.since else { return (None, None) };
        let Some(action) = map.exact(&self.strokes) else { return (None, None) };
        let waited = now.saturating_duration_since(since);
        if waited >= AMBIGUOUS_WAIT {
            let count = self.count;
            self.clear();
            (Some((action, count)), None)
        } else {
            (None, Some(AMBIGUOUS_WAIT - waited))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(binds: &[(&str, Action)]) -> Keymap {
        Keymap { binds: binds.iter().map(|(k, a)| (parse_sequence(k).unwrap(), *a)).collect(), sites: Vec::new() }
    }

    #[test]
    fn is_matches_a_single_stroke_binding_only() {
        let m = map(&[("u", Action::Undo), ("gx", Action::Cancel)]);
        assert!(m.is(&Stroke::plain("u"), Action::Undo));
        assert!(!m.is(&Stroke::plain("u"), Action::Cancel));
        assert!(!m.is(&Stroke::plain("g"), Action::Cancel));
        assert!(!m.is(&Stroke::plain("x"), Action::Undo));
    }

    fn type_keys(p: &mut Pending, m: &Keymap, keys: &str) -> Option<(Action, Option<u32>)> {
        type_bound(p, m, keys).map(|(b, c)| match b {
            Bound::Action(a) => (a, c),
            Bound::Web(name) => panic!("unexpected web search {name}"),
        })
    }

    fn type_bound(p: &mut Pending, m: &Keymap, keys: &str) -> Option<(Bound, Option<u32>)> {
        parse_sequence(keys).unwrap().into_iter().filter_map(|s| p.feed(m, s)).last()
    }

    #[test]
    fn parses_the_notation() {
        assert_eq!(parse_sequence("gg").unwrap().len(), 2);
        let c_d = &parse_sequence("<C-d>").unwrap()[0];
        assert!(c_d.ctrl && c_d.key == "d");
        assert_eq!(parse_sequence("<S-g>").unwrap()[0], Stroke::plain("G"));
        assert_eq!(parse_sequence("<S-$>").unwrap()[0], Stroke::plain("$"));
        assert_eq!(parse_sequence("g<S-c>").unwrap()[1], Stroke::plain("C"));
        assert_eq!(parse_sequence("<esc>").unwrap()[0], Stroke::plain("esc"));
        assert_eq!(parse_sequence("<f12>").unwrap()[0], Stroke::plain("f12"));
        let c_minus = &parse_sequence("<C-->").unwrap()[0];
        assert!(c_minus.ctrl && c_minus.key == "-");
        let s_space = &parse_sequence("<S-space>").unwrap()[0];
        assert!(s_space.shift && s_space.key == "space");
    }

    #[test]
    fn a_lone_angle_bracket_is_a_key_and_a_bad_name_is_an_error() {
        assert_eq!(parse_sequence("<").unwrap()[0], Stroke::plain("<"));
        assert!(parse_sequence("<nonsense>").is_err());
        assert!(parse_sequence("").is_err());
    }

    fn default_keymap() -> Keymap {
        let (map, errors) = Keymap::new(&crate::config::Config::load_str("").unwrap().keys, &Default::default());
        assert_eq!(errors, Vec::<String>::new());
        map
    }

    fn stroke(text: &str) -> Stroke {
        parse_sequence(text).unwrap().remove(0)
    }

    #[test]
    fn gi_toggles_fields_gl_toggles_links_and_i_hints_a_form_at_once() {
        let map = default_keymap();
        assert_eq!(map.exact(&[stroke("g"), stroke("i")]), Some(Bound::Action(Action::ToggleFields)));
        assert_eq!(map.exact(&[stroke("g"), stroke("l")]), Some(Bound::Action(Action::ToggleLinks)));
        assert_eq!(Action::from_name("toggle_fields"), Some(Action::ToggleFields));
        let mut p = Pending::default();
        assert_eq!(p.feed(&map, stroke("i")), Some((Bound::Action(Action::HintForm), None)));
        assert_eq!(type_keys(&mut p, &map, "gi"), Some((Action::ToggleFields, None)));
        assert_eq!(type_keys(&mut p, &map, "gl"), Some((Action::ToggleLinks, None)));
    }

    #[test]
    fn p_and_e_prefixes_protect_and_edit_portal() {
        let map = default_keymap();
        assert_eq!(map.exact(&[stroke("P"), stroke("p")]), Some(Bound::Action(Action::Protect)));
        assert_eq!(map.exact(&[stroke("P"), stroke("u")]), Some(Bound::Action(Action::Unprotect)));
        assert_eq!(map.exact(&[stroke("e"), stroke("p")]), Some(Bound::Action(Action::EditPortal)));
        assert_eq!(map.exact(&[stroke("P")]), None);
        assert_eq!(map.exact(&[stroke("e")]), None);
        let mut p = Pending::default();
        assert_eq!(p.feed(&map, stroke("P")), None);
        assert_eq!(p.tick(&map, Instant::now() + Duration::from_secs(5)), (None, None));
        assert_eq!(type_keys(&mut p, &map, "u"), Some((Action::Unprotect, None)));
        assert_eq!(p.feed(&map, stroke("e")), None);
        assert_eq!(p.tick(&map, Instant::now() + Duration::from_secs(5)), (None, None));
        assert_eq!(type_keys(&mut p, &map, "p"), Some((Action::EditPortal, None)));
        assert_eq!(type_keys(&mut p, &map, "Pp"), Some((Action::Protect, None)));
        // An unbound second key ends the sequence without an action.
        assert_eq!(type_keys(&mut p, &map, "Pz"), None);
        assert_eq!(p.display(), "");
    }

    #[test]
    fn no_other_default_binding_starts_with_p_or_e() {
        let map = default_keymap();
        let mut found: Vec<(String, Action)> = map
            .binds
            .iter()
            .filter(|(seq, a)| !a.scoped() && (seq[0] == stroke("P") || seq[0] == stroke("e")))
            .map(|(seq, a)| (seq.iter().map(Stroke::notation).collect::<String>(), *a))
            .collect();
        found.sort();
        assert_eq!(
            found,
            vec![
                ("Pp".to_owned(), Action::Protect),
                ("Pu".to_owned(), Action::Unprotect),
                ("ea".to_owned(), Action::EditAnnotation),
                ("ep".to_owned(), Action::EditPortal)
            ]
        );
        assert_eq!(Action::from_name("protect"), Some(Action::Protect));
        assert_eq!(Action::from_name("unprotect"), Some(Action::Unprotect));
    }

    #[test]
    fn gb_picks_a_bookmark_and_capital_m_names_one_without_clashing() {
        let map = default_keymap();
        assert_eq!(map.exact(&[stroke("g"), stroke("b")]), Some(Bound::Action(Action::ShowBookmarks)));
        assert_eq!(map.exact(&[stroke("M")]), Some(Bound::Action(Action::AddBookmark)));
        let on = |a: Action| map.binds.iter().filter(|(_, x)| *x == a).count();
        assert_eq!((on(Action::ShowBookmarks), on(Action::AddBookmark)), (1, 1));
        let starts_with_g = map.binds.iter().filter(|(seq, _)| seq[0] == stroke("g")).filter(|(seq, _)| seq.get(1) == Some(&stroke("b"))).count();
        assert_eq!(starts_with_g, 1);
        assert_eq!(map.binds.iter().filter(|(seq, _)| seq[0] == stroke("M")).count(), 1);
    }

    #[test]
    fn an_old_copied_keys_table_still_gets_the_bookmark_keys_and_pending_feed_resolves_them() {
        use crate::config::Config;
        let defaults = Config::load_str("").unwrap();
        let (mut flat, mut tables) = (String::from("[keys]\n"), std::collections::BTreeMap::<String, String>::new());
        for (action, keys) in &defaults.keys {
            if matches!(action, Action::ShowBookmarks | Action::AddBookmark) {
                continue;
            }
            let list: Vec<String> = keys.iter().map(|k| format!("{k:?}")).collect();
            match crate::config::key_name(action.name()).split_once('.') {
                Some((table, sub)) => tables.entry(table.to_owned()).or_default().push_str(&format!("{sub} = [{}]\n", list.join(", "))),
                None => flat.push_str(&format!("{} = [{}]\n", action.name(), list.join(", "))),
            }
        }
        let old = tables.iter().fold(flat, |all, (table, body)| format!("{all}[keys.{table}]\n{body}"));
        assert!(!old.contains("bookmark"));
        let config = Config::load_str(&old).unwrap();
        assert_eq!(config.keys[&Action::ShowBookmarks], ["gb"]);
        assert_eq!(config.keys[&Action::AddBookmark], ["M"]);
        let (map, errors) = Keymap::new(&config.keys, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(map.exact(&[stroke("g"), stroke("b")]), Some(Bound::Action(Action::ShowBookmarks)));
        assert_eq!(map.exact(&[stroke("M")]), Some(Bound::Action(Action::AddBookmark)));
        let mut p = Pending::default();
        assert_eq!(type_keys(&mut p, &map, "gb"), Some((Action::ShowBookmarks, None)));
        assert_eq!(type_keys(&mut p, &map, "M"), Some((Action::AddBookmark, None)));
        // A user override of one of them keeps the other's default.
        let config = Config::load_str("[keys]\nshow_bookmarks = [\"B\"]").unwrap();
        assert_eq!(config.keys[&Action::ShowBookmarks], ["B"]);
        assert_eq!(config.keys[&Action::AddBookmark], ["M"]);
        // Names are in the table and listed.
        assert_eq!(Action::from_name("show_bookmarks"), Some(Action::ShowBookmarks));
        assert_eq!(Action::from_name("add_bookmark"), Some(Action::AddBookmark));
    }

    #[test]
    fn the_editing_keys_edit_a_field() {
        let map = default_keymap();
        assert_eq!(map.edit(&stroke("<C-bs>")), Some(Edit::EraseWord));
        assert_eq!(map.edit(&stroke("<C-left>")), Some(Edit::WordLeft));
        assert_eq!(map.edit(&stroke("<C-right>")), Some(Edit::WordRight));
        assert_eq!(map.edit(&stroke("<C-del>")), Some(Edit::DeleteWord));
        assert_eq!(map.edit(&stroke("<left>")), Some(Edit::Left));
        assert_eq!(map.edit(&stroke("<bs>")), Some(Edit::Backspace));
        assert_eq!(map.edit(&stroke("<C-z>")), Some(Edit::Undo));
        assert_eq!(map.exact(&[stroke("<C-z>")]), None, "editing alone");
        assert_eq!(Action::from_name("edit_undo"), Some(Action::EditUndo));
    }

    #[test]
    fn the_editing_keys_keep_their_meaning_in_normal_mode() {
        let map = default_keymap();
        assert_eq!(map.exact(&[stroke("<left>")]), Some(Bound::Action(Action::ScrollLeft)));
        assert_eq!(map.exact(&[stroke("<C-u>")]), Some(Bound::Action(Action::HalfUp)));
        assert_eq!(map.exact(&[stroke("<C-w>")]), Some(Bound::Action(Action::Quit)));
        assert_eq!(map.exact(&[stroke("<home>")]), Some(Bound::Action(Action::GotoFirst)));
        assert_eq!(map.exact(&[stroke("<C-bs>")]), None, "editing alone");
    }

    #[test]
    fn a_printable_key_bound_to_an_edit_still_types() {
        let table = BTreeMap::from([(Action::EditLeft, vec!["x".to_owned()])]);
        let (map, _) = Keymap::new(&table, &Default::default());
        assert_eq!(map.edit(&Stroke::plain("x")), None);
    }

    #[test]
    fn every_default_binding_parses() {
        let config = crate::config::Config::load_str("").unwrap();
        let (_, errors) = Keymap::new(&config.keys, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn cancel_is_escape_and_control_c_by_default_and_can_be_rebound() {
        let config = crate::config::Config::load_str("").unwrap();
        let (map, _) = Keymap::new(&config.keys, &Default::default());
        let ctrl_c = parse_sequence("<C-c>").unwrap().remove(0);
        assert!(map.cancels(&Stroke::plain("esc")) && map.cancels(&ctrl_c));
        assert!(!map.cancels(&Stroke::plain("c")));
        let config = crate::config::Config::load_str("[keys]\ncancel = [\"<C-g>\", \"x\"]").unwrap();
        let (map, _) = Keymap::new(&config.keys, &Default::default());
        assert!(!map.cancels(&ctrl_c) && !map.cancels(&Stroke::plain("esc")));
        assert!(map.cancels(&parse_sequence("<C-g>").unwrap()[0]));
        assert!(!map.cancels(&Stroke::plain("x")), "a printable key must stay typable in a bar");
    }

    #[test]
    fn redo_has_its_own_key() {
        let config = crate::config::Config::load_str("").unwrap();
        let (map, _) = Keymap::new(&config.keys, &Default::default());
        assert_eq!(map.exact(&parse_sequence("<C-r>").unwrap()), Some(Bound::Action(Action::Redo)));
    }

    #[test]
    fn counts_prefix_actions() {
        let m = map(&[("j", Action::ScrollDown), ("gg", Action::GotoFirst), ("0", Action::EdgeLeft)]);
        let mut p = Pending::default();
        assert_eq!(type_keys(&mut p, &m, "12j"), Some((Action::ScrollDown, Some(12))));
        assert_eq!(type_keys(&mut p, &m, "10gg"), Some((Action::GotoFirst, Some(10))));
        assert_eq!(type_keys(&mut p, &m, "0"), Some((Action::EdgeLeft, None)));
    }

    #[test]
    fn an_unknown_sequence_is_dropped_with_its_count() {
        let m = map(&[("gg", Action::GotoFirst), ("j", Action::ScrollDown)]);
        let mut p = Pending::default();
        assert_eq!(type_keys(&mut p, &m, "5gx"), None);
        assert_eq!(p.display(), "");
        assert_eq!(type_keys(&mut p, &m, "j"), Some((Action::ScrollDown, None)));
    }

    #[test]
    fn an_ambiguous_binding_waits_then_fires() {
        let m = map(&[("d", Action::Undo), ("dh", Action::DeleteAnnotation)]);
        let mut p = Pending::default();
        assert_eq!(type_keys(&mut p, &m, "d"), None);
        let (fired, wait) = p.tick(&m, Instant::now());
        assert!(fired.is_none() && wait.is_some());
        let (fired, _) = p.tick(&m, Instant::now() + AMBIGUOUS_WAIT);
        assert_eq!(fired, Some((Bound::Action(Action::Undo), None)));
        assert_eq!(type_keys(&mut p, &m, "dh"), Some((Action::DeleteAnnotation, None)));
    }

    #[test]
    fn chords_come_from_key_events_and_plain_letters_do_not() {
        let ctrl = egui::Modifiers { ctrl: true, ..Default::default() };
        let stroke = Stroke::from_key(egui::Key::O, ctrl).unwrap();
        assert!(stroke.is_ctrl("o"));
        assert!(Stroke::from_key(egui::Key::O, egui::Modifiers::NONE).is_none());
        assert_eq!(Stroke::from_key(egui::Key::Escape, egui::Modifiers::NONE), Some(Stroke::plain("esc")));
        // Ctrl-i is its own key, not tab.
        assert_ne!(Stroke::from_key(egui::Key::I, ctrl).unwrap().key, "tab");
    }

    #[test]
    fn ctrl_six_is_ctrl_caret_with_or_without_shift_but_not_with_alt() {
        let ctrl = egui::Modifiers { ctrl: true, ..Default::default() };
        let shifted = egui::Modifiers { ctrl: true, shift: true, ..Default::default() };
        let alt = egui::Modifiers { ctrl: true, alt: true, ..Default::default() };
        let caret = Stroke::from_key(egui::Key::Num6, ctrl).unwrap();
        assert!(caret.is_ctrl("^"));
        assert_eq!(Stroke::from_key(egui::Key::Num6, shifted), Some(caret.clone()));
        assert_ne!(Stroke::from_key(egui::Key::Num6, alt), Some(caret.clone()));
        assert!(Stroke::from_key(egui::Key::Num6, egui::Modifiers::NONE).is_none());
        assert_eq!(parse_sequence("<C-^>").unwrap(), vec![caret.clone()], "the default notation matches what the key produces");
        assert_eq!(parse_sequence("<C-6>").unwrap(), vec![caret.clone()], "either spelling binds Ctrl+6");
        assert_eq!(parse_sequence("<C-S-6>").unwrap(), vec![caret]);
    }

    /// The actions that ship without a key: they are there to bind, or to run from the `:` menu.
    const UNBOUND_BY_DEFAULT: [Action; 1] = [Action::ToggleRecolor];

    #[test]
    fn every_action_name_reads_back_as_the_same_action() {
        use serde::de::IntoDeserializer;
        for action in Action::ALL {
            let read = Action::deserialize(action.name().into_deserializer());
            assert_eq!(read, Ok::<_, serde::de::value::Error>(action), "{}", action.name());
            assert_eq!(Action::from_name(action.name()), Some(action));
        }
        assert_eq!(Action::from_name("no_such_action"), None);
    }

    #[test]
    fn the_list_of_actions_has_no_duplicates() {
        let mut names: Vec<&str> = Action::ALL.iter().map(|a| a.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Action::ALL.len());
    }

    /// Every action has a default binding but those in `UNBOUND_BY_DEFAULT`, so a variant missing
    /// from `ALL` is missing here too.
    #[test]
    fn the_list_of_actions_is_complete() {
        let config = crate::config::Config::load_str("").unwrap();
        let bound: Vec<Action> = config.keys.keys().copied().collect();
        let mut listed: Vec<Action> = Action::ALL.into_iter().filter(|a| !UNBOUND_BY_DEFAULT.contains(a)).collect();
        listed.sort_unstable();
        assert_eq!(bound, listed);
    }

    #[test]
    fn only_some_actions_can_be_run_by_name() {
        assert!(Action::ZoomIn.is_listed() && Action::ToggleToc.is_listed() && Action::Quit.is_listed());
        for action in [Action::Command, Action::Cancel, Action::EditLeft, Action::EditEraseToEnd] {
            assert!(!action.is_listed(), "{}", action.name());
        }
        assert_eq!(Action::ALL.iter().filter(|a| !a.is_listed()).count(), 2 + 17 + 4 + 29 + 17 + 13);
    }

    #[test]
    fn the_history_keys_are_ctrl_p_and_ctrl_n_and_scoped_to_editing() {
        let map = default_keymap();
        assert_eq!(map.edit(&stroke("<C-p>")), Some(Edit::HistoryPrev));
        assert_eq!(map.edit(&stroke("<C-n>")), Some(Edit::HistoryNext));
        assert_eq!(map.exact(&[stroke("<C-p>")]), None, "editing alone");
        assert_eq!(Action::from_name("edit_history_prev"), Some(Action::EditHistoryPrev));
    }

    #[test]
    fn edit_undo_is_ctrl_z_and_can_be_rebound_or_removed() {
        let ctrl_z = stroke("<C-z>");
        let config = crate::config::Config::load_str("").unwrap();
        assert_eq!(config.keys.get(&Action::EditUndo), Some(&vec!["<C-z>".to_owned()]));
        assert!(config.keys.iter().filter(|(a, _)| **a != Action::EditUndo).all(|(_, keys)| !keys.iter().any(|k| k == "<C-z>")));
        let config = crate::config::Config::load_str("[keys.edit]\nundo = [\"<C-y>\"]").unwrap();
        let (map, errors) = Keymap::new(&config.keys, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(map.edit(&ctrl_z), None);
        assert_eq!(map.edit(&stroke("<C-y>")), Some(Edit::Undo));
        let config = crate::config::Config::load_str("[keys.edit]\nundo = []").unwrap();
        let (map, errors) = Keymap::new(&config.keys, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(map.edit(&ctrl_z), None);
        // Bound to a normal-mode action by the user, it still edits in a field and acts in the document.
        let config = crate::config::Config::load_str("[keys]\nquit = [\"<C-z>\"]").unwrap();
        let (map, _) = Keymap::new(&config.keys, &Default::default());
        assert_eq!(map.exact(std::slice::from_ref(&ctrl_z)), Some(Bound::Action(Action::Quit)));
        assert_eq!(map.edit(&ctrl_z), Some(Edit::Undo));
    }

    fn typed(table: &str, actions: &[Action]) -> Vec<char> {
        let config = crate::config::Config::load_str(table).unwrap();
        let (map, errors) = Keymap::new(&config.keys, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
        let mut chars = map.typed_by(actions);
        chars.sort_unstable();
        chars
    }

    #[test]
    fn typed_by_takes_single_printable_strokes_only() {
        let all = [Action::Quit, Action::Command, Action::Open, Action::ToggleFullscreen];
        // Sequences, chords and named keys type nothing.
        assert_eq!(typed("[keys]\nquit = [\"ZZ\", \"<C-q>\", \"<A-q>\", \"<esc>\", \"<F4>\"]", &[Action::Quit]), Vec::<char>::new());
        // A single letter, a capital and a symbol each type themselves.
        assert_eq!(typed("[keys]\nquit = [\"x\", \"Q\", \"ZZ\", \"<C-q>\"]", &[Action::Quit]), ['Q', 'x']);
        // Only the asked-for actions count.
        assert_eq!(typed("[keys]\nquit = [\"x\"]\nopen = [\"y\"]", &[Action::Quit]), ['x']);
        assert_eq!(typed("[keys]\nquit = [\"x\"]\nopen = [\"y\"]", &[]), Vec::<char>::new());
        let defaults = typed("", &all);
        assert!(defaults.contains(&'q') && defaults.contains(&':'), "{defaults:?}");
        assert!(!defaults.contains(&'j') && !defaults.contains(&'k'), "{defaults:?}");
        // A removed binding leaves nothing.
        assert_eq!(typed("[keys]\nquit = []\ncommand = []\nopen = []\ntoggle_fullscreen = []", &all), Vec::<char>::new());
        assert_eq!(typed("[keys]\nquit = [\"<space>\"]", &[Action::Quit]), [' ']);
    }

    #[test]
    fn ctrl_z_is_not_a_normal_mode_action_by_default() {
        let map = default_keymap();
        let ctrl_z = stroke("<C-z>");
        assert_eq!(map.exact(std::slice::from_ref(&ctrl_z)), None);
        assert!(map.is(&stroke("<C-z>"), Action::EditUndo));
    }

    #[test]
    fn every_action_name_round_trips_and_is_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for action in Action::ALL {
            assert_eq!(Action::from_name(action.name()), Some(action));
            assert!(seen.insert(action.name()), "{}", action.name());
        }
        assert_eq!(seen.len(), Action::ALL.len());
    }
    #[test]
    fn the_default_rotation_keys_are_free_and_clash_with_nothing() {
        let config = crate::config::Config::load_str("").unwrap();
        assert_eq!(config.keys.get(&Action::RotateCw), Some(&vec![">".to_owned()]));
        assert_eq!(config.keys.get(&Action::RotateCcw), Some(&vec!["<".to_owned()]));
        let mut seen = std::collections::BTreeMap::new();
        // The `edit_*` actions share keys with the normal ones on purpose.
        for (action, keys) in config.keys.iter().filter(|(a, _)| !a.scoped()) {
            for key in keys {
                if let Some(other) = seen.insert(key.clone(), action.name()) {
                    panic!("{key} is bound to both {other} and {}", action.name());
                }
            }
        }
        let map = default_keymap();
        assert_eq!(map.exact(&[stroke(">")]), Some(Bound::Action(Action::RotateCw)));
        assert_eq!(map.exact(&[stroke("<")]), Some(Bound::Action(Action::RotateCcw)));
    }

    #[test]
    fn the_rotation_keys_can_be_written_several_ways() {
        for text in ["<", "<lt>", "<LT>", "<Lt>"] {
            assert_eq!(parse_sequence(text).unwrap(), vec![Stroke::plain("<")], "{text}");
        }
        assert_eq!(parse_sequence(">").unwrap(), vec![Stroke::plain(">")]);
        for text in [">", "<gt>", "<GT>"] {
            assert_eq!(parse_sequence(text).unwrap(), vec![Stroke::plain(">")], "{text}");
        }
        let table: BTreeMap<Action, Vec<String>> = [(Action::RotateCw, vec![">".to_owned()]), (Action::RotateCcw, vec!["<lt>".to_owned()])].into();
        let (map, errors) = Keymap::new(&table, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(map.exact(&[stroke("<")]), Some(Bound::Action(Action::RotateCcw)));
        assert_eq!(map.exact(&[stroke(">")]), Some(Bound::Action(Action::RotateCw)));
    }

    #[test]
    fn the_two_page_keys_are_free() {
        let config = crate::config::Config::load_str("").unwrap();
        assert_eq!(config.keys.get(&Action::ToggleTwoPage), Some(&vec!["D".to_owned()]));
        assert_eq!(config.keys.get(&Action::ToggleCover), Some(&vec!["gD".to_owned()]));
        let (map, errors) = Keymap::new(&config.keys, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(map.exact(&[stroke("D")]), Some(Bound::Action(Action::ToggleTwoPage)));
        assert_eq!(map.exact(&[stroke("g"), stroke("D")]), Some(Bound::Action(Action::ToggleCover)));
        let mut seen = std::collections::BTreeMap::new();
        for (action, keys) in config.keys.iter().filter(|(a, _)| !a.scoped()) {
            for key in keys {
                if let Some(other) = seen.insert(key.clone(), action.name()) {
                    panic!("{key} is bound to both {other} and {}", action.name());
                }
            }
        }
    }

    #[test]
    fn a_longer_scoped_bind_does_not_make_a_plain_key_wait() {
        let m = map(&[("hx", Action::PlaceLeft), ("h", Action::ScrollLeft)]);
        let mut p = Pending::default();
        assert_eq!(type_keys(&mut p, &m, "h"), Some((Action::ScrollLeft, None)));
    }

    #[test]
    fn the_placing_actions_are_listed_and_the_move_keys_are_scoped() {
        for action in [
            Action::PlaceNote,
            Action::PlaceText,
            Action::PlaceDate,
            Action::PlaceCheck,
            Action::PlaceCross,
            Action::PlaceDot,
            Action::PlaceLine,
            Action::PlaceSign,
        ] {
            assert!(Action::ALL.contains(&action) && action.is_listed(), "{}", action.name());
        }
        for action in [Action::PlaceLeft, Action::PlaceRight, Action::PlaceUp, Action::PlaceDown] {
            assert!(Action::ALL.contains(&action) && !action.is_listed() && action.scoped(), "{}", action.name());
        }
        let config = crate::config::Config::load_str("").unwrap();
        let (map, errors) = Keymap::new(&config.keys, &Default::default());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(map.exact(&[stroke("a"), stroke("n")]), Some(Bound::Action(Action::PlaceNote)));
        assert_eq!(map.exact(&[stroke("a")]), None);
        assert_eq!(map.exact(&[stroke("d"), stroke("a")]), Some(Bound::Action(Action::DeleteAnnotation)));
        for (key, place, scroll) in [
            ("h", Action::PlaceLeft, Action::ScrollLeft),
            ("j", Action::PlaceDown, Action::ScrollDown),
            ("k", Action::PlaceUp, Action::ScrollUp),
            ("l", Action::PlaceRight, Action::ScrollRight),
        ] {
            assert!(map.is(&stroke(key), place), "{key}");
            assert_eq!(map.exact(&[stroke(key)]), Some(Bound::Action(scroll)), "{key}");
        }
    }

    #[test]
    fn the_block_keys_are_scoped_and_ctrl_q_starts_one() {
        let map = default_keymap();
        assert_eq!(map.exact(&[stroke("<C-q>")]), Some(Bound::Action(Action::Block)));
        assert!(Action::Block.is_listed());
        for (key, block) in [
            ("h", Action::BlockLeft),
            ("j", Action::BlockDown),
            ("k", Action::BlockUp),
            ("l", Action::BlockRight),
            ("w", Action::BlockJumpRight),
            ("b", Action::BlockJumpLeft),
            ("<C-d>", Action::BlockJumpDown),
            ("<C-u>", Action::BlockJumpUp),
            ("e", Action::BlockHalfRight),
            ("0", Action::BlockEdgeLeft),
            ("^", Action::BlockEdgeLeft),
            ("$", Action::BlockEdgeRight),
            ("o", Action::BlockSwap),
            ("y", Action::BlockYank),
            ("Y", Action::BlockYankImage),
            ("D", Action::BlockSaveImage),
            ("p", Action::BlockPortal),
            ("s", Action::BlockSlow),
        ] {
            assert!(map.is(&stroke(key), block) && block.scoped() && !block.is_listed(), "{key}");
            assert!(!matches!(map.exact(&[stroke(key)]), Some(Bound::Action(a)) if a == block), "{key} leaks into normal mode");
        }
    }

    #[test]
    fn the_visual_keys_share_normal_keys_without_taking_them() {
        let map = default_keymap();
        assert_eq!(map.exact(&[stroke("f")]), Some(Bound::Action(Action::HintSelect)));
        assert_eq!(map.exact(&[stroke("v")]), Some(Bound::Action(Action::Visual)));
        assert_eq!(map.exact(&[stroke("V")]), Some(Bound::Action(Action::VisualLine)));
        for (key, visual) in [
            ("h", Action::VisualLeft),
            ("j", Action::VisualDown),
            ("w", Action::VisualWord),
            ("b", Action::VisualBack),
            ("e", Action::VisualEnd),
            ("0", Action::VisualLineStart),
            ("$", Action::VisualLineEnd),
            ("o", Action::VisualSwap),
            ("H", Action::VisualHighlight),
            ("U", Action::VisualUnderline),
            ("S", Action::VisualStrike),
            ("C", Action::VisualComment),
            ("Y", Action::VisualYankImage),
            ("D", Action::VisualSaveImage),
            ("}", Action::VisualParagraphEnd),
            ("{", Action::VisualParagraphStart),
            (")", Action::VisualSentenceEnd),
            ("(", Action::VisualSentenceStart),
        ] {
            assert!(map.is(&stroke(key), visual), "{key}");
            assert!(!matches!(map.exact(&[stroke(key)]), Some(Bound::Action(a)) if a == visual), "{key} leaks into normal mode");
        }
        for keys in ["ge", "ip", "is", "i(", "i)", "i[", "i]", "i\"", "a(", "a)", "a[", "a]", "a\""] {
            assert_eq!(map.exact(&parse_sequence(keys).unwrap()), None, "{keys} leaks into normal mode");
        }
    }

    fn sites(list: &[(&str, &str)]) -> BTreeMap<String, String> {
        list.iter().map(|(n, k)| ((*n).to_owned(), (*k).to_owned())).collect()
    }

    fn with_sites(list: &[(&str, &str)]) -> (Keymap, Vec<String>) {
        Keymap::new(&crate::config::Config::load_str("").unwrap().keys, &sites(list))
    }

    #[test]
    fn a_site_sequence_resolves_to_its_web_search() {
        let (map, errors) = with_sites(&[("scholar", "ss")]);
        assert!(errors.is_empty(), "{errors:?}");
        let mut p = Pending::default();
        assert_eq!(p.feed(&map, stroke("s")), None);
        assert_eq!(p.display(), "s");
        assert_eq!(p.feed(&map, stroke("s")), Some((Bound::Web("scholar".to_owned()), None)));
        assert_eq!(type_bound(&mut p, &map, "3ss"), Some((Bound::Web("scholar".to_owned()), Some(3))));
        assert_eq!(type_bound(&mut p, &map, "sx"), None);
        assert_eq!(p.display(), "");
    }

    #[test]
    fn a_site_prefix_of_an_action_waits_then_fires() {
        let (map, errors) = with_sites(&[("g", "g")]);
        assert!(errors.is_empty(), "{errors:?}");
        let mut p = Pending::default();
        assert_eq!(p.feed(&map, stroke("g")), None);
        let (fired, _) = p.tick(&map, Instant::now() + AMBIGUOUS_WAIT);
        assert_eq!(fired, Some((Bound::Web("g".to_owned()), None)));
        assert_eq!(type_keys(&mut p, &map, "gg"), Some((Action::GotoFirst, None)));
    }

    #[test]
    fn a_site_cannot_take_an_actions_keys_or_another_sites() {
        let (map, errors) = with_sites(&[("a", "gg"), ("b", "sb"), ("c", "sb"), ("d", "<nope>")]);
        assert_eq!(errors.len(), 3, "{errors:?}");
        let mut p = Pending::default();
        assert_eq!(type_bound(&mut p, &map, "gg"), Some((Bound::Action(Action::GotoFirst), None)));
        assert_eq!(type_bound(&mut p, &map, "sb"), Some((Bound::Web("b".to_owned()), None)));
    }

    fn default_sites() -> (Keymap, Vec<String>) {
        let config = crate::config::Config::load_str("").unwrap();
        Keymap::new(&config.keys, &crate::websearch::bindings(&config.web_search))
    }

    #[test]
    fn the_default_sites_bind_without_conflicts_and_fire_at_once() {
        let (map, errors) = default_sites();
        assert!(errors.is_empty(), "{errors:?}");
        let mut p = Pending::default();
        for (keys, name) in [("ss", "scholar"), ("sg", "google"), ("sw", "wikipedia"), ("sa", "arxiv")] {
            assert_eq!(type_bound(&mut p, &map, keys), Some((Bound::Web(name.to_owned()), None)), "{keys}");
            assert_eq!(p.display(), "");
        }
        assert_eq!(type_bound(&mut p, &map, "12sg"), Some((Bound::Web("google".to_owned()), Some(12))));
    }

    #[test]
    fn an_unbound_stroke_after_s_yields_nothing_and_clears_pending() {
        let (map, _) = default_sites();
        let mut p = Pending::default();
        assert_eq!(p.feed(&map, stroke("s")), None);
        assert_eq!(p.display(), "s");
        assert_eq!(p.feed(&map, stroke("z")), None);
        assert_eq!(p.display(), "");
        let (fired, wait) = p.tick(&map, Instant::now() + AMBIGUOUS_WAIT);
        assert!(fired.is_none() && wait.is_none());
        assert_eq!(type_keys(&mut p, &map, "gg"), Some((Action::GotoFirst, None)), "pending is usable again");
    }

    #[test]
    fn a_lone_s_never_fires_on_a_tick() {
        let (map, _) = default_sites();
        let mut p = Pending::default();
        assert_eq!(p.feed(&map, stroke("s")), None);
        let (fired, _) = p.tick(&map, Instant::now() + AMBIGUOUS_WAIT * 10);
        assert_eq!(fired, None);
        assert_eq!(p.display(), "s", "still waiting for the next key");
    }

    #[test]
    fn a_count_still_works_for_actions_with_the_sites_in() {
        let (map, _) = default_sites();
        let mut p = Pending::default();
        assert_eq!(type_keys(&mut p, &map, "5j"), Some((Action::ScrollDown, Some(5))));
        assert_eq!(type_keys(&mut p, &map, "10k"), Some((Action::ScrollUp, Some(10))));
        assert_eq!(type_keys(&mut p, &map, "3gg"), Some((Action::GotoFirst, Some(3))));
        assert_eq!(type_keys(&mut p, &map, "j"), Some((Action::ScrollDown, None)));
    }

    #[test]
    fn a_site_with_a_prefix_waits_with_a_count_and_the_wait_is_reported_before_it_is_over() {
        let (map, _) = with_sites(&[("g", "g")]);
        let mut p = Pending::default();
        assert_eq!(type_bound(&mut p, &map, "4g"), None);
        let (fired, wait) = p.tick(&map, Instant::now());
        assert!(fired.is_none() && wait.is_some());
        let (fired, _) = p.tick(&map, Instant::now() + AMBIGUOUS_WAIT);
        assert_eq!(fired, Some((Bound::Web("g".to_owned()), Some(4))));
    }

    #[test]
    fn a_site_with_no_keys_is_not_in_the_keymap() {
        let config = crate::config::Config::load_str("[web_search]\nscholar = { keys = \"\" }").unwrap();
        let (map, errors) = Keymap::new(&config.keys, &crate::websearch::bindings(&config.web_search));
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(map.sites.len(), 3);
        assert!(map.sites.iter().all(|(_, name)| name != "scholar"));
        let mut p = Pending::default();
        assert_eq!(type_bound(&mut p, &map, "ss"), None);
        // An empty key string handed to the keymap directly is reported, not bound.
        let (map, errors) = with_sites(&[("x", "")]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(map.sites.is_empty());
    }

    #[test]
    fn conflicts_with_actions_and_sites_are_warned_by_name() {
        let (_, errors) = with_sites(&[("a", "gg"), ("b", "sb"), ("c", "sb")]);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains("web_search.a") && errors[0].contains("action"), "{errors:?}");
        assert!(errors[1].contains("web_search.c") && errors[1].contains("web_search.b"), "{errors:?}");
    }

    #[test]
    fn a_site_may_use_a_key_bound_only_to_an_edit_action() {
        let (map, errors) = with_sites(&[("a", "<C-z>")]);
        assert!(errors.is_empty(), "{errors:?}");
        let mut p = Pending::default();
        assert_eq!(p.feed(&map, stroke("<C-z>")), Some((Bound::Web("a".to_owned()), None)));
    }
}
