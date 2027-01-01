//! The configuration: built-in defaults with the user's TOML merged over them.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::keymap::Action;
use crate::websearch::WebSite;

/// The smallest `hints.grid_size`: a smaller cell would cut a page into millions.
const MIN_GRID_SIZE: f32 = 5.0;
const DEFAULTS: &str = include_str!("default_config.toml");

/// The themes that ship beside `dark` and `light`, one file each, by name.
const BUILTIN_THEMES: [(&str, &str); 5] = [
    ("gruvbox_dark", include_str!("themes/gruvbox_dark.toml")),
    ("gruvbox_light", include_str!("themes/gruvbox_light.toml")),
    ("nord", include_str!("themes/nord.toml")),
    ("catppuccin_mocha", include_str!("themes/catppuccin_mocha.toml")),
    ("catppuccin_latte", include_str!("themes/catppuccin_latte.toml")),
];

/// The built-in config: `default_config.toml` with the theme files under `[themes]`.
fn defaults() -> Result<toml::Table, String> {
    let mut table: toml::Table = DEFAULTS.parse().map_err(|e| format!("built-in config: {e}"))?;
    let mut themes = toml::Table::new();
    for (name, text) in BUILTIN_THEMES {
        let theme: toml::Table = text.parse().map_err(|e| format!("built-in theme {name}: {e}"))?;
        themes.insert(name.to_owned(), toml::Value::Table(theme));
    }
    let mut over = toml::Table::new();
    over.insert("themes".to_owned(), toml::Value::Table(themes));
    merge(&mut table, over);
    Ok(table)
}

/// A colour written `#rrggbb` or `#rrggbbaa`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Color(pub [u8; 4]);

impl Color {
    pub fn rgb(self) -> [u8; 3] {
        [self.0[0], self.0[1], self.0[2]]
    }

    pub fn egui(self) -> egui::Color32 {
        let [r, g, b, a] = self.0;
        egui::Color32::from_rgba_unmultiplied(r, g, b, a)
    }
}

impl TryFrom<String> for Color {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let bad = || format!("\"{text}\" is not a #rrggbb or #rrggbbaa colour");
        let hex = text.strip_prefix('#').filter(|h| h.is_ascii()).ok_or_else(bad)?;
        if hex.len() != 6 && hex.len() != 8 {
            return Err(bad());
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| bad());
        Ok(Self([byte(0)?, byte(2)?, byte(4)?, if hex.len() == 8 { byte(6)? } else { 255 }]))
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub background: Color,
    pub page: Color,
    pub page_text: Color,
    pub recolor: bool,
    pub ui_background: Color,
    pub ui_text: Color,
    pub ui_accent: Color,
    /// The band over the overview's place. Optional, so a theme written before it still loads.
    #[serde(default = "default_overview_band")]
    pub overview_band: Color,
    /// The key of a hint to press next.
    pub hint_key1: RoleColors,
    /// The keys of a hint after the next one.
    pub hint_key2: RoleColors,
    /// Over the links that `hint_link` numbers. Optional, so a theme written before it still loads.
    #[serde(default = "default_hint_link")]
    pub hint_link: Color,
    pub search: Color,
    pub search_current: Color,
    pub selection: Color,
    /// Optional, so a theme written before links were tinted still loads.
    #[serde(default = "default_link")]
    pub link: Color,
    /// Optional, so a theme written before fields were tinted still loads.
    #[serde(default = "default_field")]
    pub field: Color,
    /// The visual-mode caret. Optional, so a theme written before it still loads; without it `Theme::caret_color` falls back on `page_text`.
    #[serde(default)]
    pub caret: Option<Color>,
    /// Status bar colours by role name (`mode_normal`, `warn`...). Optional, and so is each role: `Theme::role` derives a missing one.
    #[serde(default)]
    pub roles: BTreeMap<String, RoleColors>,
}

/// The colours of one block of the status bar.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleColors {
    pub background: Color,
    pub text: Color,
}

/// The red that `error` falls back on, for a theme that gives none.
const ERROR_RED: Color = Color([251, 73, 52, 255]);

/// How much of `page_text` a block caret keeps when the theme gives no `caret`, so the letter under it stays visible.
const BLOCK_CARET_ALPHA: u8 = 100;

impl Theme {
    /// The caret's colour for `kind`: the theme's `caret` as given, else `page_text`, partly transparent for a block.
    pub fn caret_color(&self, kind: CaretType) -> Color {
        self.caret.unwrap_or_else(|| {
            let [r, g, b] = self.page_text.rgb();
            match kind {
                CaretType::Block => Color([r, g, b, BLOCK_CARET_ALPHA]),
                CaretType::Bar | CaretType::Outline => self.page_text,
            }
        })
    }
}

impl Theme {
    /// The colours of the status bar role `name`: the theme's own, else derived from its other colours, so that a theme
    /// written before roles still loads. A name that is no role gets the neutral colours of the bar.
    pub fn role(&self, name: &str) -> RoleColors {
        if let Some(colors) = self.roles.get(name) {
            return *colors;
        }
        let on = |background: Color| RoleColors { background, text: self.ui_background };
        match name {
            "mode_normal" | "mode_tool" => on(self.ui_accent),
            "mode_visual" | "mode_edit" => on(self.hint_key2.background),
            "mode_hint" | "mode_place" | "warn" => self.hint_key1,
            "info" => self.hint_key2,
            "error" => on(ERROR_RED),
            _ => self.neutral(),
        }
    }

    /// The colours of a block without a role: the bar's own, a little toward the text colour so the block shows.
    pub fn neutral(&self) -> RoleColors {
        let (bar, text) = (self.ui_background.rgb(), self.ui_text.rgb());
        let mix = |i: usize| ((u16::from(bar[i]) * 85 + u16::from(text[i]) * 15) / 100) as u8;
        RoleColors { background: Color([mix(0), mix(1), mix(2), 255]), text: self.ui_text }
    }
}

/// How the visual-mode caret is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaretType {
    /// A line on the edge of the caret's glyph.
    #[default]
    Bar,
    /// The glyph's whole box, filled.
    Block,
    /// The glyph's box, outlined.
    Outline,
}

fn default_hint_link() -> Color {
    Color([250, 189, 47, 102])
}

fn default_overview_band() -> Color {
    Color([131, 165, 152, 64])
}

fn default_link() -> Color {
    Color([0, 0, 255, 85])
}

fn default_field() -> Color {
    Color([250, 189, 47, 51])
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViewConfig {
    pub page_gap: f32,
    pub fit_width_ratio: f32,
    pub zoom_step: f32,
    pub min_zoom: f32,
    pub max_zoom: f32,
    pub scroll_step: f32,
    pub prefetch_pages: usize,
    pub prefetch_text: bool,
    pub texture_budget_mb: usize,
    pub smartcase: bool,
    pub decorations: bool,
    pub restore_position: bool,
    pub follow_centred: bool,
    pub highlight_links: bool,
    pub highlight_fields: bool,
    /// The visual-mode caret: `bar`, `block` or `outline`.
    pub caret: CaretType,
    pub fullscreen: bool,
    pub border: f32,
    /// The side of the icon of sticky notes and comments, in page points.
    pub note_icon_size: f32,
    /// Where a jump puts its target: percent of the window height, 0 at the bottom to 100 at the top.
    pub jump_position: f32,
    /// Whether copying joins the lines of a paragraph and undoes hyphenation.
    pub copy_reflow: bool,
    /// The resolution, in dots per inch, of the image of a block or a selection.
    pub image_dpi: f32,
    /// The folder `D` saves the image of a block or a selection in: a full path, or one starting with `~/`.
    pub image_dir: String,
    /// Whether pages sit side by side in pairs.
    pub two_page: bool,
    /// With `two_page`, whether the first page sits alone on the right.
    pub cover_alone: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusConfig {
    pub visible: bool,
    /// The blocks from the left edge, in order.
    #[serde(deserialize_with = "segments")]
    pub left: Vec<StatusSegment>,
    /// The blocks against the right edge, in order.
    #[serde(deserialize_with = "segments")]
    pub right: Vec<StatusSegment>,
}

/// Reads a list of blocks; the string form of before 0.11 gets an error that names the new one.
fn segments<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<StatusSegment>, D::Error> {
    use serde::de::Error;
    match toml::Value::deserialize(deserializer)? {
        toml::Value::Array(list) if list.iter().all(toml::Value::is_table) => list
            .into_iter()
            .map(|block| block.try_into().map_err(|e: toml::de::Error| D::Error::custom(format!("statusbar block: {}", e.message()))))
            .collect(),
        toml::Value::String(old) => Err(D::Error::custom(format!(
            "the statusbar left and right are lists of tables since 0.11, not strings like {old:?}: use [[statusbar.left]] and [[statusbar.right]] with a `text` key"
        ))),
        _ => Err(D::Error::custom("statusbar left and right must be lists of tables: [[statusbar.left]] and [[statusbar.right]]")),
    }
}

/// One block of the status bar.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusSegment {
    /// A template: text with `{fields}`. A block whose fields are all empty is dropped.
    pub text: String,
    /// A theme role (`mode_normal`, `info`, `warn`...), `auto` for the role of the first field that has one, or `mode` for the role of the current mode.
    #[serde(default = "default_style")]
    pub style: String,
    /// When the window is too narrow the lowest are dropped first; the default is 0.
    #[serde(default)]
    pub priority: i32,
    /// Swap the background and the text colour of the block's role (of the neutral colours for a block with no role).
    #[serde(default)]
    pub invert: bool,
    /// How many milliseconds the block stays once its text has stopped changing, or with `{message}` in it, how long
    /// a message does; 0 keeps it.
    #[serde(default, deserialize_with = "block_timeout")]
    pub timeout: Option<u32>,
}

/// Reads a block's timeout, so that what is no such number gets an error that says what is.
fn block_timeout<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u32>, D::Error> {
    let value = toml::Value::deserialize(deserializer)?;
    let millis = value.as_integer().and_then(|n| u32::try_from(n).ok()).filter(|n| *n <= 10_000);
    millis
        .map(Some)
        .ok_or_else(|| serde::de::Error::custom(format!("timeout = {value} is out of range: use a whole number from 0 to 10000, in milliseconds")))
}

impl StatusSegment {
    /// Whether the message is one of its fields: then its timeout is the message's, and the rest of the block stays.
    pub fn has_message(&self) -> bool {
        self.text.contains("{message}")
    }

    /// The timeout in milliseconds. A message goes after a while unless told otherwise, and anything else stays.
    pub fn timeout(&self) -> u32 {
        self.timeout.unwrap_or(if self.has_message() { 6000 } else { 0 })
    }
}

fn default_style() -> String {
    "auto".to_owned()
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HintConfig {
    /// The keys labels are made of.
    pub alphabet: String,
    /// Label size at 100% zoom, and the largest it gets, in points.
    pub font_size: f32,
    /// Shrink labels as the view zooms out.
    pub scale: bool,
    /// The smallest label size shown; a hard floor applied after `scale_factor`.
    pub min_font_size: f32,
    /// Multiplier for the label size, applied before the `min_font_size` floor.
    pub scale_factor: f32,
    /// The side of a cell of the grid that the `[keys.place]` actions cut the page into, in page points.
    pub grid_size: f32,
    /// How far a press of a key under `[keys.place]` moves the preview, in page points.
    pub place_step: f32,
    /// How far a step of a count moves the active corner under `[keys.block]`, in page points; without `block_speed`, a press too.
    pub block_step: f32,
    /// How far `jump_right`, `jump_left`, `jump_down` and `jump_up` under `[keys.block]` move the active corner, in page points; `half_right` moves half as far.
    pub block_jump: f32,
    /// How fast the active corner glides while a left, right, up or down key under `[keys.block]` is held, in page points per second; 0 leaves it to key repeat.
    pub block_speed: f32,
    /// The speed instead of `block_speed` while `slow` under `[keys.block]` is held too, in page points per second.
    pub block_slow_speed: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotbarConfig {
    pub position: Side,
    pub colors: Vec<Color>,
    pub stroke_width: f32,
    pub fill_size: f32,
    pub date_format: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortalConfig {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationConfig {
    /// Whether the elapsed time shows while presenting.
    pub timer: bool,
}

/// How the overview is zoomed: as the view is, or by a share of the width that the page's width fills.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverviewZoom {
    View,
    Fit(f32),
}

impl<'de> Deserialize<'de> for OverviewZoom {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Number(f32),
            Text(String),
            Other(toml::Value),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Number(share) => Ok(Self::Fit(share)),
            Raw::Text(text) if text == "view" => Ok(Self::View),
            Raw::Text(text) => {
                Err(serde::de::Error::custom(format!("overview.zoom = \"{text}\" is invalid: use \"view\" or a number from 0.25 to 4")))
            }
            Raw::Other(other) => {
                Err(serde::de::Error::custom(format!("overview.zoom = {other} is invalid: use \"view\" or a number from 0.25 to 4")))
            }
        }
    }
}

/// How the overview marks the place it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OverviewMark {
    /// A tint over the text and, except for a bibliography entry, on to the edges of the overview.
    Band,
    /// An outline around the text.
    Box,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OverviewConfig {
    pub width: f32,
    pub height: f32,
    pub x: f32,
    pub y: f32,
    /// `"view"` follows the view's zoom; a number is the share of the overview's width that the page's width fills: 1 fits the width, more zooms in.
    pub zoom: OverviewZoom,
    pub mark: OverviewMark,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub theme: String,
    /// The two themes that `swap_theme` switches between.
    pub theme_pair: [String; 2],
    pub font: String,
    pub font_size: f32,
    /// How many steps each of the undo and redo stacks keeps between sessions.
    pub undo_history: usize,
    /// The program `:print` hands the document to, then its arguments. No shell reads it.
    pub print_command: Vec<String>,
    pub view: ViewConfig,
    pub statusbar: StatusConfig,
    pub hints: HintConfig,
    pub hotbar: HotbarConfig,
    pub overview: OverviewConfig,
    pub portal: PortalConfig,
    pub presentation: PresentationConfig,
    pub themes: BTreeMap<String, Theme>,
    #[serde(deserialize_with = "deserialize_keys")]
    pub keys: BTreeMap<Action, Vec<String>>,
    /// Optional, so a config written before web searches still loads.
    #[serde(default)]
    pub web_search: BTreeMap<String, WebSite>,
}

/// The prefixes of the actions bound in a table of their own, `[keys.visual]` for `visual_left`.
const KEY_TABLES: [&str; 8] = ["visual", "block", "annotation", "edit", "place", "fill", "tool", "overview"];
/// Actions that start with one of those prefixes and stay flat, as `visual_line = [...]`.
const FLAT_PREFIXED: [&str; 4] = ["visual_line", "edit_annotation", "edit_portal", "goto_overview"];

/// The action a `[keys.table]` entry binds: `visual.enter` is `visual`, `block.enter` is `block`, `overview.open` is `overview`, else `table_sub`.
fn nested_action(table: &str, sub: &str) -> Option<Action> {
    let name = match (table, sub) {
        ("visual", "enter") => "visual".to_owned(),
        ("block", "enter") => "block".to_owned(),
        ("overview", "open") => "overview".to_owned(),
        _ => format!("{table}_{sub}"),
    };
    Action::from_name(&name).filter(|_| !FLAT_PREFIXED.contains(&name.as_str()))
}

/// Whether `name` is bound beside the other actions under `[keys]`, not in a table of a mode.
fn is_flat(name: &str) -> bool {
    FLAT_PREFIXED.contains(&name) || !KEY_TABLES.iter().any(|t| name == *t || name.starts_with(&format!("{t}_")))
}

/// How an action is written in the config: `quit`, or `visual.left` for the table of a mode.
pub(crate) fn key_name(name: &str) -> String {
    match name {
        "visual" => "visual.enter".to_owned(),
        "block" => "block.enter".to_owned(),
        "overview" => "overview.open".to_owned(),
        _ if is_flat(name) => name.to_owned(),
        _ => KEY_TABLES.iter().find_map(|t| name.strip_prefix(&format!("{t}_")).map(|sub| format!("{t}.{sub}"))).unwrap_or_else(|| name.to_owned()),
    }
}

/// The error for a name that is no flat action, in serde's form so that `short_problem` shortens it.
fn unknown_action(name: &str) -> String {
    let names: Vec<String> = Action::ALL.iter().map(|a| format!("`{}`", key_name(a.name()))).collect();
    format!("unknown variant `{name}`, expected one of {}", names.join(", "))
}

fn key_list<E: serde::de::Error>(name: &str, value: toml::Value) -> Result<Vec<String>, E> {
    value.try_into().map_err(|e: toml::de::Error| E::custom(format!("{name}: {}", e.message())))
}

/// Reads `[keys]`: flat actions, and the `[keys.visual]`-style tables for the actions of a mode.
fn deserialize_keys<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<BTreeMap<Action, Vec<String>>, D::Error> {
    use serde::de::Error;
    let raw = BTreeMap::<String, toml::Value>::deserialize(deserializer)?;
    let mut keys = BTreeMap::new();
    for (name, value) in raw {
        let value = match value {
            toml::Value::Table(table) if KEY_TABLES.contains(&name.as_str()) => {
                for (sub, value) in table {
                    let action = nested_action(&name, &sub).ok_or_else(|| D::Error::custom(unknown_action(&format!("{name}.{sub}"))))?;
                    keys.insert(action, key_list(&format!("keys.{name}.{sub}"), value)?);
                }
                continue;
            }
            value => value,
        };
        let flat = Action::from_name(&name).filter(|_| is_flat(&name));
        let action = flat.ok_or_else(|| D::Error::custom(unknown_action(&name)))?;
        keys.insert(action, key_list(&name, value)?);
    }
    Ok(keys)
}

/// Merges `over` into `base`: tables key by key, anything else replaced whole.
fn merge(base: &mut toml::Table, over: toml::Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

impl Config {
    /// The user's config file.
    pub fn path() -> PathBuf {
        user_dir("XDG_CONFIG_HOME", ".config").join("config.toml")
    }

    /// Builds the config from the text of a user file.
    pub fn load_str(user: &str) -> Result<Self, String> {
        let mut table = defaults()?;
        let over: toml::Table = user.parse().map_err(|e: toml::de::Error| e.to_string())?;
        merge(&mut table, over);
        let config: Self = toml::Value::Table(table).try_into().map_err(|e: toml::de::Error| e.to_string())?;
        config.check()?;
        Ok(config)
    }

    fn check(&self) -> Result<(), String> {
        if !self.themes.contains_key(&self.theme) {
            return Err(format!("theme \"{}\" is not under [themes]", self.theme));
        }
        let mut letters: Vec<char> = self.hints.alphabet.chars().collect();
        letters.sort_unstable();
        letters.dedup();
        if letters.len() < 2 {
            return Err("hints.alphabet needs at least two different characters".to_owned());
        }
        self.validate_hint_sizes()?;
        if self.print_command.first().is_none_or(|program| program.is_empty()) {
            return Err("print_command needs the program to run first, such as [\"lp\"]".to_owned());
        }
        if self.hotbar.colors.is_empty() {
            return Err("hotbar.colors needs at least one colour".to_owned());
        }
        if self.view.zoom_step <= 1.0 || self.view.min_zoom <= 0.0 || self.view.max_zoom < self.view.min_zoom {
            return Err("view: zoom_step must be above 1 and min_zoom..max_zoom a positive range".to_owned());
        }
        if !self.view.border.is_finite() || !(0.0..=8.0).contains(&self.view.border) {
            return Err(format!("view.border = {} is out of range: use 0 to 8", self.view.border));
        }
        if !self.view.note_icon_size.is_finite() || !(4.0..=72.0).contains(&self.view.note_icon_size) {
            return Err(format!("view.note_icon_size = {} is out of range: use 4 to 72", self.view.note_icon_size));
        }
        if !self.view.image_dpi.is_finite() || !(36.0..=1200.0).contains(&self.view.image_dpi) {
            return Err(format!("view.image_dpi = {} is out of range: use 36 to 1200", self.view.image_dpi));
        }
        if !image_dir_is_full(&self.view.image_dir) {
            return Err(format!("view.image_dir = {:?} is not a full path: use one that starts with / or ~/", self.view.image_dir));
        }
        if !self.view.jump_position.is_finite() || !(0.0..=100.0).contains(&self.view.jump_position) {
            return Err(format!("view.jump_position = {} is out of range: use 0 to 100", self.view.jump_position));
        }
        if !self.hotbar.fill_size.is_finite() || !(4.0..=72.0).contains(&self.hotbar.fill_size) {
            return Err(format!("hotbar.fill_size = {} is out of range: use 4 to 72", self.hotbar.fill_size));
        }
        if let OverviewZoom::Fit(share) = self.overview.zoom
            && (!share.is_finite() || !(0.25..=4.0).contains(&share))
        {
            return Err(format!("overview.zoom = {share} is out of range: use \"view\" or a number from 0.25 to 4"));
        }
        for (name, site) in &self.web_search {
            crate::websearch::check(name, site)?;
        }
        Ok(())
    }

    fn validate_hint_sizes(&self) -> Result<(), String> {
        let hints = &self.hints;
        for (name, size) in [
            ("font_size", hints.font_size),
            ("min_font_size", hints.min_font_size),
            ("scale_factor", hints.scale_factor),
            ("place_step", hints.place_step),
            ("block_step", hints.block_step),
            ("block_jump", hints.block_jump),
            ("block_slow_speed", hints.block_slow_speed),
        ] {
            if !size.is_finite() || size <= 0.0 {
                return Err(format!("hints.{name} = {size} is out of range: it must be above 0"));
            }
        }
        if !hints.block_speed.is_finite() || hints.block_speed < 0.0 {
            return Err(format!("hints.block_speed = {} is out of range: it must be 0 or more", hints.block_speed));
        }
        if !hints.grid_size.is_finite() || hints.grid_size < MIN_GRID_SIZE {
            return Err(format!("hints.grid_size = {} is out of range: it must be at least {MIN_GRID_SIZE}", hints.grid_size));
        }
        Ok(())
    }

    /// Reads the user's file. A config that can't be used falls back to the defaults and says why.
    /// Fails only if the defaults themselves are broken, which `the_defaults_load` rules out.
    pub fn load() -> Result<(Self, Option<String>), String> {
        let path = Self::path();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Ok((Self::builtin()?, Some(format!("config: {e}")))),
        };
        match Self::load_str(&text) {
            Ok(config) => Ok((config, None)),
            Err(e) => Ok((Self::builtin()?, Some(format!("config: {}", e.trim())))),
        }
    }

    fn builtin() -> Result<Self, String> {
        Self::load_str("").map_err(|e| format!("built-in config: {}", e.trim()))
    }

    /// The theme `swap_theme` goes to: the second of the pair from the first, else the first. Fails if that theme does not exist.
    pub fn swap_target(&self) -> Result<&str, String> {
        let [first, second] = &self.theme_pair;
        let target = if self.theme == *first { second } else { first };
        if self.themes.contains_key(target) { Ok(target) } else { Err(format!("theme \"{target}\" is not under [themes]")) }
    }

    pub fn active_theme(&self) -> &Theme {
        &self.themes[&self.theme]
    }
}

/// The status-bar form of a config problem: an unknown key becomes `config: unknown key "view.nice"`, an unknown action under `[keys]`
/// `config: unknown action "nice"`, another unknown value `config: unknown value "x" in view.caret`. Any other problem is its first line,
/// with its path when toml gives one, and a pointer to `:messages` when there is more to read.
/// The full text, with the list of valid names, stays in `:messages`.
pub fn short_problem(problem: &str) -> String {
    const MORE: &str = " \u{2014} :messages";
    let first = problem.lines().next().unwrap_or_default();
    let body = first.strip_prefix("config: ").unwrap_or(first);
    // toml puts the path of anything below the top level on the last line, as "in `view`".
    let path = match problem.lines().count() {
        0 | 1 => None,
        _ => problem.lines().last().and_then(|l| l.strip_prefix("in `")?.strip_suffix('`')),
    };
    // serde always follows the name with "`, expected"; the name itself may hold backticks.
    let name = |prefix| body.strip_prefix(prefix).and_then(|rest| rest.split_once("`, expected")).map(|(name, _)| name);
    if let Some(key) = name("unknown field `") {
        return match path {
            Some(path) => format!("config: unknown key \"{path}.{key}\"{MORE}"),
            None => format!("config: unknown key \"{key}\"{MORE}"),
        };
    }
    match (name("unknown variant `"), path) {
        (Some(name), Some("keys")) => format!("config: unknown action \"{name}\"{MORE}"),
        (Some(value), Some(path)) => format!("config: unknown value \"{value}\" in {path}{MORE}"),
        (Some(value), None) => format!("config: unknown value \"{value}\"{MORE}"),
        (None, _) if problem.lines().count() < 2 => first.to_owned(),
        (None, Some(path)) => format!("{first} in {path}{MORE}"),
        (None, None) => format!("{first}{MORE}"),
    }
}

#[cfg(not(windows))]
pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from)
}

#[cfg(windows)]
pub fn home() -> PathBuf {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    set("USERPROFILE").or_else(|| set("HOME")).map_or_else(|| PathBuf::from("."), PathBuf::from)
}

/// The yavcpdf folder for settings or data: under `$xdg` when that is set and not empty, else the
/// platform's usual place (`unix_base` under the home folder on Linux, `%APPDATA%` on Windows,
/// `~/Library/Application Support` on macOS).
pub fn user_dir(xdg: &str, unix_base: &str) -> PathBuf {
    let base = std::env::var_os(xdg).filter(|v| !v.is_empty()).map_or_else(|| default_base(unix_base), PathBuf::from);
    base.join("yavcpdf")
}

#[cfg(windows)]
fn default_base(_unix_base: &str) -> PathBuf {
    std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map_or_else(|| home().join("AppData").join("Roaming"), PathBuf::from)
}

#[cfg(target_os = "macos")]
fn default_base(_unix_base: &str) -> PathBuf {
    home().join("Library/Application Support")
}

#[cfg(not(any(windows, target_os = "macos")))]
fn default_base(unix_base: &str) -> PathBuf {
    home().join(unix_base)
}

/// A typed path, with a leading `~/` (and `~\` on Windows) meaning the home folder.
pub fn expand_home(given: &str) -> PathBuf {
    let rest = given.strip_prefix("~/");
    #[cfg(windows)]
    let rest = rest.or_else(|| given.strip_prefix("~\\"));
    rest.map_or_else(|| PathBuf::from(given), |rest| home().join(rest))
}

/// Whether `given` is a full path, or starts with `~/` (and `~\` on Windows), so that it names the same folder wherever the viewer runs.
fn image_dir_is_full(given: &str) -> bool {
    let home = given.starts_with("~/");
    #[cfg(windows)]
    let home = home || given.starts_with("~\\");
    home || Path::new(given).is_absolute()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The optional keys have serde defaults, so a built-in theme that forgot one would still load; compare the raw tables instead.
    #[test]
    fn every_builtin_theme_sets_the_same_keys_as_dark() {
        let table = defaults().unwrap();
        let themes = table["themes"].as_table().unwrap();
        let keys = |t: &toml::Value| t.as_table().unwrap().keys().cloned().collect::<Vec<_>>();
        let dark = keys(&themes["dark"]);
        for (name, theme) in themes {
            assert_eq!(keys(theme), dark, "theme {name}");
        }
    }

    #[test]
    fn an_old_string_statusbar_names_the_new_format() {
        let err = Config::load_str("[statusbar]\nleft = \"{mode}\"").unwrap_err();
        assert!(err.contains("[[statusbar.left]]"), "{err}");
    }

    #[test]
    fn the_defaults_load() {
        let config = Config::load_str("").unwrap();
        assert_eq!(config.theme, "dark");
        assert_eq!(config.active_theme().page.rgb(), [0x24, 0x24, 0x24]);
    }

    #[test]
    fn a_theme_without_roles_derives_them_and_an_unknown_role_is_neutral() {
        let mut theme = Config::load_str("").unwrap().active_theme().clone();
        theme.roles.clear();
        assert_eq!(theme.role("mode_normal").background, theme.ui_accent);
        assert_eq!(theme.role("nonsense"), theme.neutral());
        assert_ne!(theme.neutral().background, theme.ui_background);
    }

    #[test]
    fn a_user_can_override_one_role() {
        let config = Config::load_str("[themes.dark.roles]\nwarn = { background = \"#010203\", text = \"#ffffff\" }").unwrap();
        let theme = config.active_theme();
        assert_eq!(theme.role("warn").background.rgb(), [1, 2, 3]);
        assert_ne!(theme.role("error").background.rgb(), [1, 2, 3]);
    }

    #[test]
    fn a_user_value_overrides_one_key_and_keeps_the_rest() {
        let config = Config::load_str("[themes.dark]\npage = \"#000000\"\n[keys]\nquit = [\"Q\"]").unwrap();
        let theme = config.active_theme();
        assert_eq!(theme.page.rgb(), [0, 0, 0]);
        assert_eq!(theme.page_text.rgb(), [0xeb, 0xdb, 0xb2]);
        assert_eq!(config.keys[&Action::Quit], ["Q"]);
        assert_eq!(config.keys[&Action::ScrollDown], ["j", "<down>"]);
    }

    #[test]
    fn a_nested_binding_overrides_its_default_and_the_other_defaults_stay() {
        let config = Config::load_str("[keys.visual]\nleft = [\"a\"]\n[keys.edit]\nhistory_prev = [\"<C-j>\"]").unwrap();
        assert_eq!(config.keys[&Action::VisualLeft], ["a"]);
        assert_eq!(config.keys[&Action::EditHistoryPrev], ["<C-j>"]);
        assert_eq!(config.keys[&Action::VisualRight], ["l", "<right>"]);
        assert_eq!(config.keys[&Action::EditHistoryNext], ["<C-n>"]);
        assert_eq!(config.keys[&Action::VisualLine], ["V"]);
    }

    #[test]
    fn enter_and_open_rebind_the_visual_and_overview_actions() {
        let config = Config::load_str("[keys.visual]\nenter = [\"x\"]\n[keys.overview]\nopen = [\"X\"]").unwrap();
        assert_eq!(config.keys[&Action::Visual], ["x"]);
        assert_eq!(config.keys[&Action::Overview], ["X"]);
        assert_eq!(config.keys[&Action::VisualLeft], ["h", "<left>"]);
        assert_eq!(Config::load_str("").unwrap().keys[&Action::Visual], ["v"]);
    }

    #[test]
    fn an_old_flat_name_or_an_unknown_nested_one_is_rejected_with_a_short_message() {
        for (text, shown) in [
            ("[keys]\nvisual_left = [\"a\"]", "unknown action \"visual_left\""),
            ("[keys]\nvisual = [\"a\"]", "unknown action \"visual\""),
            ("[keys]\noverview = [\"a\"]", "unknown action \"overview\""),
            ("[keys]\nedit_undo = [\"a\"]", "unknown action \"edit_undo\""),
            ("[keys.visual]\nnope = [\"a\"]", "unknown action \"visual.nope\""),
            ("[keys.visual]\nline = [\"a\"]", "unknown action \"visual.line\""),
        ] {
            let full = format!("config: {}", Config::load_str(text).unwrap_err().trim());
            let short = short_problem(&full);
            assert_eq!(short, format!("config: {shown} \u{2014} :messages"), "{text}");
        }
    }

    #[test]
    fn an_unknown_nested_action_lists_the_config_spellings_in_the_full_text() {
        let full = Config::load_str("[keys.visual]\nnope = [\"a\"]").unwrap_err();
        assert!(full.contains("`visual.left`") && full.contains("`visual.enter`") && full.contains("`quit`"), "{full}");
    }

    #[test]
    fn a_wrong_type_under_a_key_table_names_the_full_path() {
        let full = Config::load_str("[keys.visual]\nleft = 5").unwrap_err();
        assert!(full.contains("keys.visual.left"), "{full}");
    }

    #[test]
    fn every_action_loads_by_its_config_spelling() {
        for a in Action::ALL {
            let spelling = key_name(a.name());
            let (head, tail) = spelling.split_once('.').map_or((String::new(), spelling.clone()), |(t, s)| (format!("[keys.{t}]\n"), s.to_owned()));
            let text = if head.is_empty() { format!("[keys]\n{tail} = []") } else { format!("{head}{tail} = []") };
            let config = Config::load_str(&text).unwrap_or_else(|e| panic!("{spelling}: {e}"));
            assert!(config.keys[&a].is_empty(), "{spelling}");
        }
    }

    #[test]
    fn swapping_themes_goes_back_and_a_missing_one_is_an_error() {
        let mut config = Config::load_str("").unwrap();
        let start = config.theme.clone();
        let there = config.swap_target().unwrap().to_owned();
        assert_ne!(there, start);
        config.theme = there;
        assert_eq!(config.swap_target().unwrap(), start);
        config.theme = "nord".into();
        assert_eq!(config.swap_target().unwrap(), config.theme_pair[0]);
        config.theme_pair[1] = "missing".into();
        config.theme = config.theme_pair[0].clone();
        assert!(config.swap_target().is_err());
    }

    #[test]
    fn a_new_theme_must_be_complete_and_mistakes_are_reported() {
        assert!(Config::load_str("[themes.mine]\npage = \"#000000\"").is_err());
        assert!(Config::load_str("theme = \"none\"").is_err());
        assert!(Config::load_str("[keys]\nno_such_action = [\"x\"]").is_err());
        assert!(Config::load_str("[view]\nno_such_setting = 1").is_err());
        assert!(Config::load_str("[themes.dark]\npage = \"red\"").is_err());
    }

    #[test]
    fn text_prefetching_is_on_by_default_and_can_be_turned_off() {
        assert!(Config::load_str("").unwrap().view.prefetch_text);
        assert!(!Config::load_str("[view]\nprefetch_text = false").unwrap().view.prefetch_text);
        assert!(Config::load_str("[view]\nprefetch_text = false").unwrap().view.highlight_links);
    }

    #[test]
    fn field_highlighting_is_on_by_default_and_can_be_turned_off() {
        assert!(Config::load_str("").unwrap().view.highlight_fields);
        assert!(!Config::load_str("[view]\nhighlight_fields = false").unwrap().view.highlight_fields);
        assert!(Config::load_str("[view]\nhighlight_fields = false").unwrap().view.highlight_links);
    }

    #[test]
    fn the_presentation_timer_is_off_by_default_and_can_be_turned_on() {
        assert!(!Config::load_str("").unwrap().presentation.timer);
        assert!(Config::load_str("[presentation]\ntimer = true").unwrap().presentation.timer);
        assert!(Config::load_str("[presentation]\nclock = true").is_err());
    }

    #[test]
    fn an_old_config_with_a_copied_keys_table_and_no_presentation_section_still_loads() {
        let defaults: toml::Table = DEFAULTS.parse().unwrap();
        let mut keys = defaults["keys"].as_table().unwrap().clone();
        keys.remove("toggle_presentation");
        let mut old = toml::Table::new();
        old.insert("keys".to_owned(), toml::Value::Table(keys));
        let config = Config::load_str(&old.to_string()).unwrap();
        assert!(!config.presentation.timer);
        assert_eq!(config.keys[&Action::TogglePresentation], vec!["<f5>".to_owned()]);
        // A user's own binding replaces the default whole.
        let config = Config::load_str("[keys]\ntoggle_presentation = [\"<f6>\"]").unwrap();
        assert_eq!(config.keys[&Action::TogglePresentation], vec!["<f6>".to_owned()]);
    }

    #[test]
    fn the_default_web_searches_are_present() {
        let config = Config::load_str("").unwrap();
        let keys: Vec<_> = ["scholar", "google", "wikipedia", "arxiv"].iter().map(|n| config.web_search[*n].keys.as_str()).collect();
        assert_eq!(keys, ["ss", "sg", "sw", "sa"]);
    }

    #[test]
    fn a_web_search_can_be_overridden_added_or_disabled() {
        let config = Config::load_str("[web_search.scholar]\nkeys = \"sx\"").unwrap();
        assert_eq!(config.web_search["scholar"].keys, "sx");
        assert!(config.web_search["scholar"].url.contains("scholar.google.com"));
        let config = Config::load_str("[web_search.scholar]\nurl = \"https://example.org/?q={}\"").unwrap();
        assert_eq!(config.web_search["scholar"].keys, "ss");
        let config = Config::load_str("[web_search]\nnew = { keys = \"sn\", url = \"https://n.org/{}\" }").unwrap();
        assert_eq!(config.web_search.len(), 5);
        let config = Config::load_str("[web_search]\nscholar = { keys = \"\" }").unwrap();
        assert!(!crate::websearch::bindings(&config.web_search).contains_key("scholar"));
        assert_eq!(crate::websearch::bindings(&config.web_search).len(), 3);
    }

    #[test]
    fn a_bad_web_search_is_an_error() {
        assert!(Config::load_str("[web_search.scholar]\nurl = \"https://example.org/\"").is_err());
        assert!(Config::load_str("[web_search.scholar]\nurl = \"ftp://example.org/{}\"").is_err());
        assert!(Config::load_str("[web_search.scholar]\nkeys = \"<nope>\"").is_err());
    }

    #[test]
    fn a_user_web_search_with_an_empty_or_missing_url_is_an_error() {
        let err = Config::load_str("[web_search.mine]\nkeys = \"sm\"\nurl = \"\"").unwrap_err();
        assert!(err.contains("web_search.mine"), "{err}");
        assert!(Config::load_str("[web_search.mine]\nkeys = \"sm\"").is_err());
        assert!(Config::load_str("[web_search.scholar]\nurl = \"\"").is_err());
        assert!(Config::load_str("[web_search.mine]\nurl = \"https://m.org/{}\"").is_err(), "keys are required");
    }

    #[test]
    fn a_disabled_web_search_needs_no_url() {
        assert!(Config::load_str("[web_search]\nmine = { keys = \"\" }").is_ok());
    }

    #[test]
    fn a_web_search_with_an_unknown_field_or_bad_keys_is_an_error() {
        assert!(Config::load_str("[web_search.scholar]\nhotkey = \"sx\"").is_err());
        assert!(Config::load_str("[web_search.scholar]\nkeys = \"<nope>\"").is_err());
    }

    #[test]
    fn a_disabled_web_search_is_not_checked_further() {
        let config = Config::load_str("[web_search.mine]\nkeys = \"\"\nurl = \"\"").unwrap();
        assert!(!crate::websearch::bindings(&config.web_search).contains_key("mine"));
        assert!(Config::load_str("[web_search.scholar]\nkeys = \"\"\nurl = \"nonsense\"").is_ok());
    }

    #[test]
    fn an_old_config_without_web_searches_still_loads() {
        let table: toml::Table = DEFAULTS.parse().unwrap();
        let mut table = table;
        table.remove("web_search");
        let config: Config = toml::Value::Table(table).try_into().unwrap();
        assert!(config.web_search.is_empty());
    }

    #[test]
    fn image_dir_must_be_a_full_path() {
        // A path from the root is only full on Windows with a drive.
        let full = if cfg!(windows) { r"'C:\srv\pictures'" } else { "\"/srv/pictures\"" };
        assert!(Config::load_str(&format!("[view]\nimage_dir = {full}")).is_ok() && Config::load_str("[view]\nimage_dir = \"~/Pictures\"").is_ok());
        for bad in ["\"\"", "\"pictures\"", "\"./pictures\"", "\"~\"", "\"~user/x\""] {
            let error = Config::load_str(&format!("[view]\nimage_dir = {bad}")).unwrap_err().to_string();
            assert!(error.contains("view.image_dir"), "{bad}: {error}");
        }
    }

    #[test]
    fn image_dpi_must_be_a_sensible_resolution() {
        assert!(Config::load_str("[view]\nimage_dpi = 36").is_ok() && Config::load_str("[view]\nimage_dpi = 1200").is_ok());
        for bad in ["0", "35", "1201", "nan", "inf"] {
            let error = Config::load_str(&format!("[view]\nimage_dpi = {bad}")).unwrap_err().to_string();
            assert!(error.contains("view.image_dpi"), "{bad}: {error}");
        }
    }

    #[test]
    fn the_note_icon_size_has_a_default_and_a_range() {
        assert_eq!(Config::load_str("").unwrap().view.note_icon_size, crate::store::NOTE_SIDE);
        assert!(Config::load_str("[view]\nnote_icon_size = 12").is_ok());
        for bad in ["0", "-5", "500", "nan", "inf"] {
            let error = Config::load_str(&format!("[view]\nnote_icon_size = {bad}")).unwrap_err().to_string();
            assert!(error.contains("view.note_icon_size"), "{bad}: {error}");
        }
    }

    #[test]
    fn copy_reflow_is_on_by_default_and_can_be_turned_off() {
        assert!(Config::load_str("").unwrap().view.copy_reflow);
        assert!(!Config::load_str("[view]\ncopy_reflow = false").unwrap().view.copy_reflow);
        assert!(Config::load_str("[view]\ncopy_reflow = false").unwrap().view.highlight_links);
    }

    #[test]
    fn the_caret_colour_falls_back_on_the_text_colour_and_a_given_one_is_kept() {
        let config = Config::load_str("").unwrap();
        let mut theme = config.active_theme().clone();
        theme.caret = None;
        let bar = theme.caret_color(CaretType::Bar);
        let block = theme.caret_color(CaretType::Block);
        assert_eq!(bar, theme.page_text);
        assert_eq!(block.rgb(), theme.page_text.rgb());
        assert!(block.0[3] < bar.0[3]);
        theme.caret = Some(Color([1, 2, 3, 4]));
        for kind in [CaretType::Bar, CaretType::Block, CaretType::Outline] {
            assert_eq!(theme.caret_color(kind), Color([1, 2, 3, 4]));
        }
    }

    #[test]
    fn the_caret_type_is_read_and_an_unknown_one_is_an_error() {
        assert_eq!(Config::load_str("").unwrap().view.caret, CaretType::Bar);
        assert_eq!(Config::load_str("[view]\ncaret = \"block\"").unwrap().view.caret, CaretType::Block);
        assert!(Config::load_str("[view]\ncaret = \"star\"").is_err());
    }

    #[test]
    fn a_theme_caret_colour_keeps_its_alpha_and_can_be_set_on_a_built_in_theme() {
        let config = Config::load_str("theme = \"dark\"\n[themes.dark]\ncaret = \"#11223344\"").unwrap();
        let theme = config.active_theme();
        assert_eq!(theme.caret, Some(Color([0x11, 0x22, 0x33, 0x44])));
        assert_eq!(theme.caret_color(CaretType::Block), Color([0x11, 0x22, 0x33, 0x44]));
        assert!(Config::load_str("[themes.dark]\ncaret = \"nope\"").is_err());
    }

    #[test]
    fn a_theme_without_a_field_colour_gets_the_default() {
        let theme = "background = \"#000000\"\npage = \"#000000\"\npage_text = \"#ffffff\"\nrecolor = false\n\
            ui_background = \"#000000\"\nui_text = \"#ffffff\"\nui_accent = \"#ffffff\"\n\
            hint_key1 = { background = \"#ffffff\", text = \"#000000\" }\n\
            hint_key2 = { background = \"#ffffff\", text = \"#000000\" }\nsearch = \"#ffffff\"\n\
            search_current = \"#ffffff\"\nselection = \"#ffffff\"\n";
        let config = Config::load_str(&format!("theme = \"mine\"\n[themes.mine]\n{theme}")).unwrap();
        let mine = config.active_theme();
        assert_eq!(mine.field.0, [250, 189, 47, 51]);
        assert_eq!(mine.caret, None);
        assert_eq!(mine.link.0, [0, 0, 255, 85]);
        let dark = Config::builtin().unwrap().themes["dark"].overview_band.0;
        assert_eq!(mine.overview_band.0, dark);
        assert!(mine.overview_band.0[3] < 255);
        assert_eq!(mine.hint_link.0, [250, 189, 47, 102]);
        let old = theme.replace(
            "hint_key1 = { background = \"#ffffff\", text = \"#000000\" }",
            "hint_key1_background = \"#ffffff\"\nhint_key1_text = \"#000000\"",
        );
        assert!(Config::load_str(&format!("theme = \"mine\"\n[themes.mine]\n{old}")).is_err());
        let config = Config::load_str(&format!("theme = \"mine\"\n[themes.mine]\n{theme}field = \"#11223344\"")).unwrap();
        assert_eq!(config.active_theme().field.0, [0x11, 0x22, 0x33, 0x44]);
        assert_eq!(Config::load_str("").unwrap().active_theme().field.0, [0xfa, 0xbd, 0x2f, 0x33]);
    }

    #[test]
    fn hint_sizes_have_defaults_and_must_be_positive() {
        let hints = Config::load_str("").unwrap().hints;
        assert!(hints.scale);
        assert!(hints.min_font_size > 0.0 && hints.font_size >= hints.min_font_size);
        assert_eq!(hints.scale_factor, 1.0);
        assert!(Config::load_str("[hints]\nscale_factor = 2.5").is_ok());
        assert!(Config::load_str("[hints]\nscale_factor = 0").is_err());
        assert!(Config::load_str("[hints]\nscale = false").is_ok());
        assert!(Config::load_str("[hotbar]\nfill_size = 3.0").is_err());
        assert!(Config::load_str("[hotbar]\nfill_size = 400.0").is_err());
        assert!(Config::load_str("[hotbar]\nfill_size = 72.0").is_ok());
        assert!(Config::load_str("[hints]\nfont_size = 0").is_err());
        assert!(Config::load_str("[hints]\nfont_size = -3.0").is_err());
        assert!(Config::load_str("[hints]\nmin_font_size = 0").is_err());
        assert!(Config::load_str("[hints]\nfont_size = nan").is_err());
        assert!(Config::load_str("[hints]\nmin_font_size = 12.0").is_ok());
        assert!(Config::load_str("[hints]\nfont_size = 4.0").is_ok());
        assert!(Config::load_str("[hints]\nfont_size = 4.0\nmin_font_size = 2.0").is_ok());
    }

    #[test]
    fn grid_size_and_place_step_are_checked() {
        assert!(Config::load_str("[hints]\ngrid_size = 5.0\nplace_step = 0.5").is_ok());
        for text in [
            "[hints]\ngrid_size = 4.9",
            "[hints]\ngrid_size = 0",
            "[hints]\ngrid_size = -50.0",
            "[hints]\ngrid_size = inf",
            "[hints]\ngrid_size = nan",
            "[hints]\nplace_step = 0",
            "[hints]\nplace_step = -1.0",
            "[hints]\nplace_step = inf",
            "[hints]\nplace_step = nan",
        ] {
            let error = Config::load_str(text).expect_err(text);
            assert!(error.contains(if text.contains("grid_size") { "hints.grid_size" } else { "hints.place_step" }), "{text}: {error}");
        }
    }

    #[test]
    fn infinite_and_negative_hint_sizes_are_rejected_by_name() {
        for text in [
            "[hints]\nfont_size = inf",
            "[hints]\nfont_size = -inf",
            "[hints]\nmin_font_size = inf",
            "[hints]\nmin_font_size = -inf",
            "[hints]\nmin_font_size = nan",
            "[hints]\nmin_font_size = -1.0",
            "[hints]\nscale_factor = -1.0",
            "[hints]\nscale_factor = inf",
            "[hints]\nscale_factor = nan",
        ] {
            let error = Config::load_str(text).expect_err(text);
            assert!(error.contains("hints."), "{text}: {error}");
            if text.contains("scale_factor") {
                assert!(error.contains("hints.scale_factor"), "{text}: {error}");
            }
        }
        assert!(Config::load_str("[hints]\nfont_size = inf\nscale = false").is_err());
    }

    #[test]
    fn an_unknown_overview_mark_is_an_error_that_names_the_known_ones() {
        assert_eq!(Config::load_str("[overview]\nmark = \"box\"").unwrap().overview.mark, OverviewMark::Box);
        let error = Config::load_str("[overview]\nmark = \"bar\"").unwrap_err();
        assert!(["bar", "band", "box"].iter().all(|name| error.contains(name)), "{error}");
    }

    #[test]
    fn the_overview_zoom_is_view_or_a_number_in_range() {
        assert_eq!(Config::load_str("").unwrap().overview.zoom, OverviewZoom::View);
        assert_eq!(Config::load_str("[overview]\nzoom = \"view\"").unwrap().overview.zoom, OverviewZoom::View);
        assert_eq!(Config::load_str("[overview]\nzoom = 2.0").unwrap().overview.zoom, OverviewZoom::Fit(2.0));
        assert_eq!(Config::load_str("[overview]\nzoom = 1").unwrap().overview.zoom, OverviewZoom::Fit(1.0));
        let error = Config::load_str("[overview]\nzoom = \"foo\"").unwrap_err();
        assert!(error.contains("overview.zoom"), "{error}");
        let error = Config::load_str("[overview]\nzoom = true").unwrap_err();
        assert!(error.contains("overview.zoom = true"), "{error}");
        for bad in ["0.1", "5", "0", "-1", "nan"] {
            assert!(Config::load_str(&format!("[overview]\nzoom = {bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_border_defaults_to_one_and_is_set_by_the_view() {
        assert_eq!(Config::load_str("").unwrap().view.border, 1.0);
        assert_eq!(Config::load_str("[view]\nborder = 3.0").unwrap().view.border, 3.0);
        assert!(Config::load_str("[hotbar]\nborder = 2.0").is_err());
        assert!(Config::load_str("[view]\nborder = 0").is_ok());
        assert!(Config::load_str("[view]\nborder = 8").is_ok());
        let error = Config::load_str("[view]\nborder = 25").unwrap_err().to_string();
        assert!(error.contains("view.border = 25 is out of range: use 0 to 8"), "{error}");
    }

    #[test]
    fn only_a_block_with_the_message_goes_by_default() {
        let block = |rest: &str| Config::load_str(&format!("[[statusbar.right]]\n{rest}")).map(|c| c.statusbar.right[0].timeout());
        assert!(block("text = \"{message}\"").unwrap() > 0);
        assert_eq!(block("text = \"{search}\""), Ok(0));
        assert_eq!(block("text = \"{message}\"\ntimeout = 0"), Ok(0));
        assert!(block("text = \"{search}\"\ntimeout = 10000").is_ok());
    }

    #[test]
    fn a_bad_value_in_a_statusbar_block_is_named_in_the_error() {
        for (bad, named) in
            [("timeout = 10001", "10001"), ("timeout = -1", "-1"), ("timeout = 2.5", "2.5"), ("timeout = \"3s\"", "3s"), ("colour = 1", "colour")]
        {
            let error = Config::load_str(&format!("[[statusbar.right]]\ntext = \"{{search}}\"\n{bad}")).unwrap_err();
            assert!(error.contains(named), "{bad}: {error}");
        }
    }

    #[test]
    fn the_jump_position_defaults_to_the_middle_and_must_be_a_percentage() {
        assert_eq!(Config::load_str("").unwrap().view.jump_position, 50.0);
        assert_eq!(Config::load_str("[view]\njump_position = 0").unwrap().view.jump_position, 0.0);
        assert!(Config::load_str("[view]\njump_position = 100").is_ok());
        let error = Config::load_str("[view]\njump_position = 101").unwrap_err().to_string();
        assert!(error.contains("view.jump_position = 101 is out of range: use 0 to 100"), "{error}");
        assert!(Config::load_str("[view]\njump_position = -1").is_err());
    }

    #[test]
    fn jump_position_parsing_and_rejection() {
        let pos = |v: &str| Config::load_str(&format!("[view]\njump_position = {v}"));
        assert_eq!(pos("0").unwrap().view.jump_position, 0.0);
        assert_eq!(pos("0.0").unwrap().view.jump_position, 0.0);
        assert_eq!(pos("100").unwrap().view.jump_position, 100.0);
        assert_eq!(pos("100.0").unwrap().view.jump_position, 100.0);
        assert_eq!(pos("30").unwrap().view.jump_position, 30.0);
        assert_eq!(pos("30.0").unwrap().view.jump_position, 30.0);
        assert_eq!(pos("33.5").unwrap().view.jump_position, 33.5);
        for (bad, shown) in [
            ("-0.1", "-0.1"),
            ("100.1", "100.1"),
            ("nan", "NaN"),
            ("-nan", "NaN"),
            ("inf", "inf"),
            ("-inf", "-inf"),
            ("1e30", "1000000000000000000000000000000"),
        ] {
            let error = pos(bad).unwrap_err();
            assert_eq!(error, format!("view.jump_position = {shown} is out of range: use 0 to 100"), "{bad}");
        }
        assert!(pos("\"50\"").is_err());
    }

    #[test]
    fn a_bad_border_is_reported() {
        for bad in ["-1.0", "9.0", "nan", "inf"] {
            assert!(Config::load_str(&format!("[view]\nborder = {bad}")).is_err(), "view {bad}");
        }
    }

    #[test]
    fn colours_parse_with_and_without_alpha() {
        assert_eq!(Color::try_from("#010203".to_owned()).unwrap().0, [1, 2, 3, 255]);
        assert_eq!(Color::try_from("#01020304".to_owned()).unwrap().0, [1, 2, 3, 4]);
        assert!(Color::try_from("#12345".to_owned()).is_err());
        assert!(Color::try_from("#éééé".to_owned()).is_err());
    }
}

#[cfg(all(test, not(any(windows, target_os = "macos"))))]
mod port_tests {
    use super::*;

    #[test]
    fn expand_home_cases() {
        let h = home();
        assert_eq!(expand_home("~"), PathBuf::from("~"));
        assert_eq!(expand_home("~/x"), h.join("x"));
        assert_eq!(expand_home("~/"), h.join(""));
        assert_eq!(expand_home("~/a/b"), h.join("a/b"));
        assert_eq!(expand_home("~user"), PathBuf::from("~user"));
        assert_eq!(expand_home("~user/x"), PathBuf::from("~user/x"));
        assert_eq!(expand_home("/abs"), PathBuf::from("/abs"));
        assert_eq!(expand_home("rel"), PathBuf::from("rel"));
        assert_eq!(expand_home(""), PathBuf::from(""));
        // Backslash stays literal on Linux.
        assert_eq!(expand_home("~\\x"), PathBuf::from("~\\x"));
    }

    #[test]
    fn home_is_the_home_variable_or_dot() {
        let expected = std::env::var_os("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
        assert_eq!(home(), expected);
    }

    #[test]
    fn the_linux_default_base_is_under_home() {
        assert_eq!(default_base(".config"), home().join(".config"));
        assert_eq!(default_base(".local/share"), home().join(".local/share"));
    }

    #[test]
    fn user_dir_ends_in_yavcpdf_and_follows_an_unset_variable() {
        let unset = "YAVCPDF_TEST_SURELY_UNSET_VARIABLE";
        assert_eq!(user_dir(unset, ".config"), home().join(".config/yavcpdf"));
        assert_eq!(user_dir(unset, ".local/share"), home().join(".local/share/yavcpdf"));
        // user_dir reads the environment itself and takes no values, so the set and empty
        // cases are covered by the binary runs, not here.
    }

    #[test]
    fn an_unknown_key_is_short_in_the_status_bar() {
        for (text, key) in [("nice = \"cool\"", "nice"), ("[view]\nnice = 1", "view.nice")] {
            let full = format!("config: {}", Config::load_str(text).unwrap_err().trim());
            let short = short_problem(&full);
            assert!(short.contains(key) && short.contains(":messages"), "{short}");
            assert!(short.len() * 3 < full.len(), "{short}");
        }
    }

    #[test]
    fn an_unknown_action_or_value_is_short_in_the_status_bar() {
        for (text, name, bad) in [("[keys]\nnice = \"x\"", "unknown action", "\"nice\""), ("[view]\ncaret = \"zzz\"", "view.caret", "\"zzz\"")] {
            let full = format!("config: {}", Config::load_str(text).unwrap_err().trim());
            let short = short_problem(&full);
            assert!(short.contains(name) && short.contains(bad) && short.contains(":messages") && !short.contains('\n'), "{short}");
            assert!(short.len() * 3 < full.len() || name.contains('.'), "{short}");
        }
    }

    #[test]
    fn a_key_with_a_backtick_is_named_whole() {
        let full = format!("config: {}", Config::load_str("[view]\n\"a`b\" = 1").unwrap_err().trim());
        let short = short_problem(&full);
        assert!(short.contains("a`b") && short.contains("view"), "{short}");
    }

    #[test]
    fn a_print_command_without_a_program_is_an_error() {
        for bad in ["print_command = []", "print_command = [\"\"]", "print_command = \"lp\""] {
            assert!(Config::load_str(bad).unwrap_err().contains("print_command"), "{bad}");
        }
    }

    #[test]
    fn a_wrong_type_shows_its_path_and_points_to_the_messages() {
        let full = format!("config: {}", Config::load_str("[view]\nzoom = \"abc\"").unwrap_err().trim());
        let short = short_problem(&full);
        assert!(short.contains("view.zoom") && short.contains(":messages") && !short.contains('\n'), "{short}");
    }

    #[test]
    fn short_problem_names_the_whole_path_of_a_nested_unknown_key_and_not_a_wrong_type() {
        let short = |text: &str| short_problem(&format!("config: {}", Config::load_str(text).unwrap_err().trim()));
        assert!(short("[themes.dark]\nnice = \"#fff\"").contains("\"themes.dark.nice\""));
        assert!(short("[web_search.scholar]\nnice = 1").contains("\"web_search.scholar.nice\""));
        for wrong_type in ["[view]\nzoom_step = \"abc\"", "[themes.dark]\nbackground = 5", "[web_search.scholar]\nkeys = 5"] {
            let short = short(wrong_type);
            assert!(!short.contains("unknown key") && !short.contains('\n'), "{short}");
        }
    }
}
