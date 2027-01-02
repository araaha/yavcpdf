//! While the hints of the overview show: finds where they lead and has those pages drawn, so that the overview opens on a page
//! that is ready.
use crate::app::{App, Mode};
use crate::hint::{Lead, Purpose, Target, TargetKind};
use crate::overview::Band;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// How long a frame may go on looking up where hints lead. One lookup is always done, and the rest waits for the next frame.
const LOOKUP_BUDGET: Duration = Duration::from_millis(4);

impl App {
    /// Asks for the pages the hints of the overview lead to, those that can still be picked with what is typed.
    pub fn draw_ahead(&mut self, ctx: &egui::Context) {
        let Mode::Hint(state) = &mut self.mode else { return };
        if state.purpose != Purpose::Overview || !state.ready {
            return;
        }
        let mut leads = std::mem::take(&mut state.leads);
        let left = state.targets.iter().enumerate().filter(|(_, target)| target.label.starts_with(&state.typed));
        let left: Vec<(usize, Target)> = left.map(|(index, target)| (index, target.clone())).collect();
        let text_is_in = self.doc.all_lines().is_some();
        let began = Instant::now();
        for (index, target) in &left {
            // What a reference leads to is looked for in the text of every page. A link may be found to lead elsewhere once that is in.
            let found = leads.get(index).is_some_and(|lead| lead.text_was_in || !text_is_in);
            if found || matches!(target.kind, TargetKind::Reference(_)) && !text_is_in {
                continue;
            }
            leads.insert(*index, Lead { place: self.lead(target), text_was_in: text_is_in });
            if began.elapsed() >= LOOKUP_BUDGET {
                ctx.request_repaint();
                break;
            }
        }
        // A part of the budget, so that it does not push out the pages showing or those kept around them.
        let mut room = self.config.view.texture_budget_mb.saturating_mul(1024 * 1024) / 4;
        let mut counted = HashSet::new();
        let places = left.iter().filter_map(|(index, _)| leads.get(index)?.place);
        for place in places.filter(|place| place.0 < self.doc.layout.len()).collect::<Vec<_>>() {
            let Some(view) = self.view_when_opened(place) else { continue };
            self.want_view(&view, ctx.pixels_per_point(), &mut room, &mut counted);
        }
        if let Mode::Hint(state) = &mut self.mode {
            state.leads = leads;
        }
    }

    /// The place the overview opens at when `target` is picked.
    fn lead(&self, target: &Target) -> Option<(usize, f32, Option<Band>)> {
        match target.kind {
            TargetKind::Link(index) => self.overview_link_place(index),
            TargetKind::Reference(index) => self.reference_place(self.hint_references.get(index)?, (target.page, target.middle())),
            _ => None,
        }
    }
}
