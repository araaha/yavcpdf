//! The text of the status bar: filling in the fields of its format and naming the mode.
use std::time::{Duration, Instant};

use crate::app::Tool;
use crate::config::StatusSegment;

/// What colours a block of the status bar: a role of the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    ModeNormal,
    ModeVisual,
    ModeHint,
    ModePlace,
    ModeEdit,
    ModeTool,
    Info,
    Warn,
    Error,
}

impl Role {
    /// Every role, for the test that each theme defines them all.
    #[cfg(test)]
    const ALL: [Self; 9] =
        [Self::ModeNormal, Self::ModeVisual, Self::ModeHint, Self::ModePlace, Self::ModeEdit, Self::ModeTool, Self::Info, Self::Warn, Self::Error];

    /// The name the theme and the config call it by.
    pub fn name(self) -> &'static str {
        match self {
            Self::ModeNormal => "mode_normal",
            Self::ModeVisual => "mode_visual",
            Self::ModeHint => "mode_hint",
            Self::ModePlace => "mode_place",
            Self::ModeEdit => "mode_edit",
            Self::ModeTool => "mode_tool",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// A block of the status bar, ready to draw: its text and the name of the theme role that colours it (`None`: neutral).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub text: String,
    pub role: Option<String>,
    pub priority: i32,
    /// Draw the role's text colour as the background and its background as the text.
    pub invert: bool,
}

/// The value of a field and the role it asks for.
pub type Value = (String, Option<Role>);

/// A template with its fields filled in, and the role of the first field that has one and is not empty.
/// `None` when the template has fields and all of them are empty.
pub fn expand(template: &str, field: impl Fn(&str) -> Value) -> Option<Value> {
    let mut out = String::new();
    let (mut fields, mut filled, mut role) = (0, 0, None);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else { break };
        out.push_str(&rest[..open]);
        let (value, value_role) = field(&rest[open + 1..open + close]);
        fields += 1;
        if !value.is_empty() {
            filled += 1;
            role = role.or(value_role);
        }
        out.push_str(&value);
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    (fields == 0 || filled > 0).then_some((out, role))
}

/// The blocks of `segments` that have something to show. `auto` takes the role the fields asked for; `mode` takes
/// `mode`, the role of the current mode; any other `style` names the role, a built-in one or one of the user's own,
/// which the theme may or may not define.
pub fn blocks(segments: &[StatusSegment], mode: Role, field: impl Fn(&str) -> Value) -> Vec<Block> {
    let make = |segment: &StatusSegment| {
        let (text, asked) = expand(&segment.text, &field)?;
        let role = match segment.style.as_str() {
            "auto" => asked.map(|role| role.name().to_owned()),
            "mode" => Some(mode.name().to_owned()),
            style => Some(style.to_owned()),
        };
        Some(Block { text, role, priority: segment.priority, invert: segment.invert })
    };
    segments.iter().filter_map(make).collect()
}

/// The block of `segment` as it is at `now` and how much longer it stays, or `None` when it has nothing to show or its
/// time is over. The message in it goes when `message_left` is nothing, and the rest of that block stays.
pub fn timed(
    segment: &StatusSegment,
    mode: Role,
    timer: &mut Timer,
    message_left: Duration,
    now: Instant,
    field: impl Fn(&str) -> Value,
) -> Option<(Block, Duration)> {
    let field = |name: &str| if name == "message" && message_left.is_zero() { (String::new(), None) } else { field(name) };
    let Some(block) = blocks(std::slice::from_ref(segment), mode, field).pop() else {
        // The same text coming back later is new again.
        *timer = Timer::default();
        return None;
    };
    if segment.has_message() {
        return Some((block, message_left));
    }
    let left = timer.left(&block.text, segment.timeout(), now);
    (!left.is_zero()).then_some((block, left))
}

/// Which blocks fit in `available`: all of them if their widths add up to it, else whole blocks go, the lowest
/// priority first (the later one among equals), until the rest fits. A block is kept whole or not at all.
pub fn keep(widths: &[f32], priorities: &[i32], available: f32) -> Vec<bool> {
    let mut kept = vec![true; widths.len()];
    let mut total: f32 = widths.iter().sum();
    while total > available {
        let victim = (0..widths.len()).filter(|&i| kept[i]).min_by_key(|&i| (priorities.get(i).copied().unwrap_or(0), std::cmp::Reverse(i)));
        let Some(victim) = victim else { break };
        kept[victim] = false;
        total -= widths[victim];
    }
    // The greedy drops may have left room: put back the dropped blocks that still fit, the highest priority first.
    let mut dropped: Vec<usize> = (0..widths.len()).filter(|&i| !kept[i]).collect();
    dropped.sort_by_key(|&i| (std::cmp::Reverse(priorities.get(i).copied().unwrap_or(0)), i));
    for i in dropped {
        if total + widths[i] <= available {
            kept[i] = true;
            total += widths[i];
        }
    }
    kept
}

/// How much longer something that has been up for `shown` stays with a timeout of `millis`: nothing once its time
/// is over, and for ever with a timeout of 0.
pub fn time_left(millis: u32, shown: Duration) -> Duration {
    if millis == 0 { Duration::MAX } else { Duration::from_millis(millis.into()).saturating_sub(shown) }
}

/// The text a block of the status bar shows, and since when.
#[derive(Clone, Debug, Default)]
pub struct Timer {
    shown: Option<(String, Instant)>,
}

impl Timer {
    /// How much longer the block stays, now that it reads `text`. Its time starts again when the text is another.
    pub fn left(&mut self, text: &str, timeout: u32, now: Instant) -> Duration {
        let since = match &self.shown {
            Some((was, since)) if was == text => *since,
            _ => {
                self.shown = Some((text.to_owned(), now));
                now
            }
        };
        time_left(timeout, now.saturating_duration_since(since))
    }
}

/// The mode name while picking with hints.
pub fn hint_name() -> &'static str {
    "HINT"
}

/// The mode name in visual mode.
pub fn visual_name(linewise: bool) -> &'static str {
    if linewise { "VISUAL LINE" } else { "VISUAL" }
}

/// The mode name with no other mode on: the tool in hand, or `NORMAL` with none.
pub fn tool_name(tool: Option<Tool>) -> &'static str {
    match tool {
        Some(Tool::Highlight) => "HIGHLIGHT",
        Some(Tool::Underline) => "UNDERLINE",
        Some(Tool::Strike) => "STRIKE",
        Some(Tool::Draw) => "DRAW",
        Some(Tool::Erase) => "ERASE",
        Some(Tool::Note) => "NOTE",
        Some(Tool::Fill) => "FILL",
        None => "NORMAL",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_goes_after_its_time_and_comes_back_with_another_text() {
        let start = Instant::now();
        let later = start + Duration::from_secs(5);
        let mut timer = Timer::default();
        assert!(!timer.left("1/3", 4000, start).is_zero());
        assert!(!timer.left("1/3", 6000, later).is_zero());
        assert!(timer.left("1/3", 4000, later).is_zero(), "the same text does not start its time again");
        assert!(!timer.left("1/3", 0, later).is_zero(), "0 keeps it");
        assert!(!timer.left("2/3", 4000, later).is_zero());
    }

    #[test]
    fn only_the_message_leaves_a_block_it_shares() {
        let shared = segment("Page {page} {message}", "auto", 0);
        let field = |name: &str| if name == "message" { ("saved".to_owned(), Some(Role::Info)) } else { field(name) };
        let text = |left| timed(&shared, Role::ModeNormal, &mut Timer::default(), left, Instant::now(), field).unwrap().0.text;
        assert!(text(Duration::from_secs(1)).contains("saved"));
        let after = text(Duration::ZERO);
        assert!(after.contains("Page 3") && !after.contains("saved"), "{after}");
    }

    #[test]
    fn a_block_that_was_empty_starts_its_time_again() {
        let block = StatusSegment { timeout: Some(4000), ..segment("{search}", "auto", 0) };
        let start = Instant::now();
        let later = start + Duration::from_secs(5);
        let mut timer = Timer::default();
        let mut shows = |text: &str, now| timed(&block, Role::ModeNormal, &mut timer, Duration::ZERO, now, |_| (text.to_owned(), None)).is_some();
        assert!(shows("1/3", start));
        assert!(!shows("1/3", later));
        assert!(!shows("", later));
        assert!(shows("1/3", later));
    }

    fn field(name: &str) -> Value {
        match name {
            "page" => ("3".to_owned(), None),
            "pages" => ("9".to_owned(), None),
            "mode" => ("HINT".to_owned(), Some(Role::ModeHint)),
            "search" => ("no match".to_owned(), Some(Role::Warn)),
            _ => (String::new(), None),
        }
    }

    fn segment(text: &str, style: &str, priority: i32) -> StatusSegment {
        StatusSegment { text: text.to_owned(), style: style.to_owned(), priority, invert: false, timeout: None }
    }

    #[test]
    fn fields_are_filled_in() {
        assert_eq!(expand("Page {page} / {pages}", field).map(|v| v.0).as_deref(), Some("Page 3 / 9"));
    }

    #[test]
    fn a_template_with_only_empty_fields_goes_and_a_partly_empty_one_stays() {
        assert_eq!(expand("{chapter}{message}", field), None);
        assert_eq!(expand("{page}{chapter}", field).map(|v| v.0).as_deref(), Some("3"));
        assert!(expand("text", field).is_some());
    }

    #[test]
    fn an_unclosed_brace_is_left_alone() {
        assert_eq!(expand("a {page", field).map(|v| v.0).as_deref(), Some("a {page"));
    }

    #[test]
    fn auto_takes_the_role_of_the_first_field_that_has_one() {
        let got = blocks(&[segment("{page} {search} {mode}", "auto", 0), segment("{page}", "auto", 0)], Role::ModeNormal, field);
        assert_eq!(got[0].role.as_deref(), Some(Role::Warn.name()));
        assert_eq!(got[1].role, None);
    }

    #[test]
    fn a_named_style_wins_over_the_fields_whether_built_in_or_the_users_own() {
        let got = blocks(&[segment("{mode}", "error", 0), segment("{mode}", "file", 0)], Role::ModeNormal, field);
        assert_eq!(got[0].role.as_deref(), Some("error"));
        assert_eq!(got[1].role.as_deref(), Some("file"));
    }

    #[test]
    fn the_mode_style_follows_the_mode_role_given_whatever_the_fields() {
        let segments = [segment("{page}", "mode", 0), segment("{search}", "mode", 0)];
        let (normal, visual) = (blocks(&segments, Role::ModeNormal, field), blocks(&segments, Role::ModeVisual, field));
        assert_eq!(normal[1].role.as_deref(), Some(Role::ModeNormal.name()));
        assert_eq!(visual[1].role.as_deref(), Some(Role::ModeVisual.name()));
        assert_ne!(normal[0].role, visual[0].role);
    }

    #[test]
    fn mode_names_are_only_the_name_in_capitals() {
        for name in [hint_name(), visual_name(false), visual_name(true), tool_name(Some(Tool::Fill)), tool_name(None)] {
            assert!(name.chars().all(|c| c.is_ascii_uppercase() || c == ' '), "{name}");
        }
    }

    #[test]
    fn everything_stays_when_it_fits() {
        assert!(keep(&[10.0, 20.0], &[1, 2], 30.0).iter().all(|&k| k));
    }

    #[test]
    fn the_lowest_priority_goes_first_and_what_stays_fits() {
        let (widths, priorities) = ([40.0, 30.0, 20.0, 10.0], [100, 5, 90, 50]);
        let kept = keep(&widths, &priorities, 75.0);
        assert!(!kept[1], "the lowest priority is dropped");
        assert!(kept[0] && kept[2], "the high priorities survive");
        let used: f32 = widths.iter().zip(&kept).filter(|(_, k)| **k).map(|(w, _)| w).sum();
        assert!(used <= 75.0);
    }

    #[test]
    fn a_wide_block_that_cannot_fit_does_not_take_the_narrow_ones_with_it() {
        let widths = [200.0, 10.0, 10.0];
        let kept = keep(&widths, &[100, 1, 2], 50.0);
        assert!(!kept[0] && kept[1] && kept[2]);
        let total: f32 = widths.iter().zip(&kept).filter(|(_, k)| **k).map(|(w, _)| *w).sum();
        assert!(total <= 50.0);
    }

    #[test]
    fn a_block_too_wide_for_the_bar_is_dropped_whole() {
        assert_eq!(keep(&[100.0], &[1], 50.0), [false]);
        assert!(keep(&[], &[], 0.0).is_empty());
    }

    #[test]
    fn the_default_bar_keeps_mode_and_page_when_squeezed() {
        let config = crate::config::Config::load_str("").unwrap();
        let all: Vec<_> = config.statusbar.left.iter().chain(&config.statusbar.right).cloned().collect();
        let shown = blocks(&all, Role::ModeNormal, |name| match name {
            "mode" => ("NORMAL".to_owned(), None),
            "page" | "pages" | "chapter" | "file" | "message" | "search" => ("x".to_owned(), None),
            _ => (String::new(), None),
        });
        let widths: Vec<f32> = shown.iter().map(|b| b.text.len() as f32).collect();
        let priorities: Vec<i32> = shown.iter().map(|b| b.priority).collect();
        let must: f32 = shown.iter().zip(&widths).filter(|(b, _)| b.priority >= 90).map(|(_, w)| w).sum();
        let kept = keep(&widths, &priorities, must + 1.0);
        assert!(shown.iter().any(|b| b.text == "NORMAL" && b.priority >= 90) && shown.iter().any(|b| b.text.starts_with("Page") && b.priority >= 90));
        for (i, block) in shown.iter().enumerate() {
            if block.priority >= 90 {
                assert!(kept[i], "{} must survive", block.text);
            }
        }
        assert!(kept.iter().any(|k| !k), "something had to go");
    }

    #[test]
    fn every_default_theme_defines_every_role() {
        let config = crate::config::Config::load_str("").unwrap();
        for theme in config.themes.values() {
            for role in Role::ALL {
                assert!(theme.roles.contains_key(role.name()), "missing {}", role.name());
            }
        }
    }
}
