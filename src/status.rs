//! The text of the status bar: filling in the fields of its format and naming the mode.
use crate::app::Tool;
use crate::config::StatusSegment;
use crate::hint::Purpose;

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

/// The blocks of `segments` that have something to show. `auto` takes the role the fields asked for; any other
/// `style` names the role, a built-in one or one of the user's own, which the theme may or may not define.
pub fn blocks(segments: &[StatusSegment], field: impl Fn(&str) -> Value) -> Vec<Block> {
    let make = |segment: &StatusSegment| {
        let (text, asked) = expand(&segment.text, &field)?;
        let role = match segment.style.as_str() {
            "auto" => asked.map(|role| role.name().to_owned()),
            style => Some(style.to_owned()),
        };
        Some(Block { text, role, priority: segment.priority })
    };
    segments.iter().filter_map(make).collect()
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

/// The mode name while picking with hints; `started` is whether the first word of a selection is chosen.
pub fn hint_name(purpose: Purpose, started: bool) -> &'static str {
    match (purpose, started) {
        (Purpose::Select, false) => "HINT: first word",
        (Purpose::Select, true) => "HINT: last word, or enter for this one",
        (Purpose::Visual, _) => "HINT: word",
        (Purpose::VisualLine, _) => "HINT: line",
        (Purpose::VisualCaret, _) => "HINT: move caret to",
        (Purpose::Link, _) => "HINT: link",
        (Purpose::DeleteAnnotation, _) => "HINT: delete",
        (Purpose::EditAnnotation, _) => "HINT: edit",
        (Purpose::Smart, _) => "HINT: jump to",
        (Purpose::Overview, _) => "HINT: overview",
        (Purpose::References, _) => "HINT: what refers to",
        (Purpose::Place, _) => "HINT: place",
        (Purpose::Form, _) => "HINT: form field",
        (Purpose::Grid(_), _) => "HINT: place at",
    }
}

/// The mode name in visual mode, with the number of characters selected.
pub fn visual_name(linewise: bool, characters: usize) -> String {
    let kind = if linewise { "VISUAL LINE" } else { "VISUAL" };
    format!("{kind}: {characters} characters")
}

/// The mode name of the active tool; `fill` gives the label of the form item being filled.
pub fn tool_name(tool: Option<Tool>, fill: impl FnOnce() -> &'static str) -> String {
    match tool {
        Some(Tool::Highlight) => "HIGHLIGHT".to_owned(),
        Some(Tool::Underline) => "UNDERLINE".to_owned(),
        Some(Tool::Strike) => "STRIKE".to_owned(),
        Some(Tool::Draw) => "DRAW".to_owned(),
        Some(Tool::Erase) => "ERASE".to_owned(),
        Some(Tool::Note) => "NOTE".to_owned(),
        Some(Tool::Fill) => format!("FILL: {}", fill()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        StatusSegment { text: text.to_owned(), style: style.to_owned(), priority }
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
        let got = blocks(&[segment("{page} {search} {mode}", "auto", 0), segment("{page}", "auto", 0)], field);
        assert_eq!(got[0].role.as_deref(), Some(Role::Warn.name()));
        assert_eq!(got[1].role, None);
    }

    #[test]
    fn a_named_style_wins_over_the_fields_whether_built_in_or_the_users_own() {
        let got = blocks(&[segment("{mode}", "error", 0), segment("{mode}", "file", 0)], field);
        assert_eq!(got[0].role.as_deref(), Some("error"));
        assert_eq!(got[1].role.as_deref(), Some("file"));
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
        let shown = blocks(&all, |name| match name {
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
