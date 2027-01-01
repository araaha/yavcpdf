//! The overview: what a reference points at, shown over the page without leaving it.
use egui::{Align2, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

use crate::actions::view_top;
use crate::app::{App, PendingPortal};
use crate::config::{OverviewConfig, OverviewMark, OverviewZoom};
use crate::keymap::Action;
use crate::view::{Anchor, Layout, View};

/// The overview, showing one of the places a reference may point at.
#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    pub title: String,
    /// Page and y of each candidate, the likeliest first, with the band over its line of text if known.
    pub places: Vec<(usize, f32, Option<Band>)>,
    pub index: usize,
    /// The document's y at the top of the overview, as far as the document allows.
    top: f32,
    /// How far down the overview the point Enter goes to is, as a share of its height: 0 at the top, 1 at the bottom.
    /// A share stays on screen when the overview's span changes.
    share: f32,
}

/// Where the text a place names lies on its page, from the place's y down, in page points as shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub left: f32,
    pub width: f32,
    pub height: f32,
}

/// What is marked at a place. `overview.mark` chooses how: a band, or a box around just the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Band {
    /// A line written across the page as shown: its band goes across the whole overview.
    Across(Extent),
    /// A line written down the page as shown, as on a page turned a quarter: its band goes down the whole overview.
    Down(Extent),
    /// A whole bibliography entry: its band is only as wide as it, as another column may be beside it.
    Entry(Extent),
    /// No band: the destination names only its page, and nothing on it was found to mark.
    Unmarked,
}

/// The y as shown of the top of the bibliography entry of `page` whose box is `rect` on the page unturned, and its band.
pub fn entry_band(layout: &Layout, page: usize, rect: [f32; 4]) -> (f32, Band) {
    let (y, extent) = extent_of(layout.shown_rect(page, rect));
    (y, Band::Entry(extent))
}

/// The top of a box on a page as shown, and its extent from there.
fn extent_of([left, top, right, bottom]: [f32; 4]) -> (f32, Extent) {
    (top, Extent { left, width: right - left, height: bottom - top })
}

/// The y as shown of the top of a line of `page` whose box is `rect` and which is written along `direction`, both on the
/// page unturned, and the band over it as the pages are turned.
pub fn line_place(layout: &Layout, page: usize, rect: [f32; 4], direction: [f32; 2]) -> (f32, Band) {
    // A quarter turn swaps across and down.
    let down = (direction[1].abs() > direction[0].abs()) != !layout.rotation.is_multiple_of(180);
    let (y, extent) = extent_of(layout.shown_rect(page, rect));
    (y, if down { Band::Down(extent) } else { Band::Across(extent) })
}

/// The x at the middle of an overview `span` points wide, now at `x`, that shows a mark from `left`, `width` wide, all of it
/// where it fits: `x` itself when it already does, else the mark's middle, or its start when it is wider than the overview.
fn shown_x(x: f32, span: f32, left: f32, width: f32) -> f32 {
    let half = span / 2.0;
    if x - half <= left && left + width <= x + half { x } else { left + width.min(span) / 2.0 }
}

/// Where on screen the mark of a place at `y` is, in the overview `rect` showing its page from `origin` at `scale`.
/// A place with no line of text is marked across, as tall as a line of body text.
fn mark_rect(rect: Rect, origin: Pos2, scale: f32, y: f32, band: Option<Band>, mark: OverviewMark) -> Rect {
    /// The space between a box and its text, in page points.
    const PAD: f32 = 1.0;
    let top = origin.y + y * scale;
    let across = |height: f32| Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), height * scale));
    let Some(band) = band else {
        // The sides of a box need room to be seen.
        return if mark == OverviewMark::Box { across(12.0).shrink2(vec2(4.0, 0.0)) } else { across(12.0) };
    };
    let (Band::Across(extent) | Band::Down(extent) | Band::Entry(extent)) = band else { return Rect::NOTHING };
    let text = Rect::from_min_size(pos2(origin.x + extent.left * scale, top), vec2(extent.width, extent.height) * scale);
    match (mark, band) {
        (OverviewMark::Band, Band::Across(_)) => across(extent.height),
        (OverviewMark::Band, Band::Down(_)) => Rect::from_x_y_ranges(text.x_range(), rect.y_range()),
        _ => text.expand(PAD * scale),
    }
}

/// The document's y of `place`.
fn y_of(layout: &Layout, (page, y): (usize, f32)) -> f32 {
    layout.tops.get(page).copied().unwrap_or(0.0) + y
}

/// The zoom of the overview over a page `page_width` points wide, when the view's is `view_zoom`.
fn overview_zoom(mode: OverviewZoom, view_zoom: f32, rect_width: f32, page_width: f32) -> f32 {
    match mode {
        OverviewZoom::View => view_zoom,
        OverviewZoom::Fit(share) => rect_width / page_width.max(1.0) * share,
    }
}

/// The x of an overview `span` points wide over `page` when the view's x is `x`: that, kept to the page's column in a book.
/// Numbers centre the page later, so this is 0 for them.
fn view_x(mode: OverviewZoom, layout: &Layout, page: usize, x: f32, span: f32) -> f32 {
    match mode {
        OverviewZoom::View => layout.x_for(page, x, span),
        OverviewZoom::Fit(_) => 0.0,
    }
}

/// How many points of the document an overview in `area` shows from top to bottom over a page `page_width` wide.
fn overview_span(mode: OverviewZoom, view_zoom: f32, area: Rect, page_width: f32) -> f32 {
    area.height() / overview_zoom(mode, view_zoom, area.width(), page_width)
}

/// The top of an overview `span` points tall that starts at `top`, kept to the document.
fn clamped_top(layout: &Layout, top: f32, span: f32) -> f32 {
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(1.0, span));
    let mut view = View { x: 0.0, y: top, zoom: 1.0, rect, zoom_hold: None };
    view.clamp(layout);
    view.y
}

/// The clamped top of an overview `span` points tall that puts document y `focus` at `percent` of its height
/// from the bottom, and the share of its height that `focus` is down.
fn place_at(layout: &Layout, focus: f32, percent: f32, span: f32) -> (f32, f32) {
    let top = clamped_top(layout, view_top(focus, percent, span), span);
    (top, (focus - top) / span.max(1.0))
}

/// The document's y at `share` of an overview `span` points tall that starts at `top`.
fn focus_of(top: f32, share: f32, span: f32) -> f32 {
    top + share * span.max(1.0)
}

/// The anchor that puts document y `focus` at `percent` of a window `span` points tall.
/// The x is the one that shows `place`, which may be on the other page of the row.
fn landing(layout: &Layout, focus: f32, percent: f32, span: f32, place: Option<usize>, x: f32, width: f32) -> Anchor {
    point(layout, view_top(focus, percent, span), place, x, width)
}

/// The anchor of document y `y`, whose x is the one that shows `place`.
fn point(layout: &Layout, y: f32, place: Option<usize>, x: f32, width: f32) -> Anchor {
    let page = layout.page_near(y.max(0.0), x, width);
    let at = y - layout.tops.get(page).copied().unwrap_or(0.0);
    Anchor { page, y: at, x: layout.x_for(place.unwrap_or(page), x, width) }
}

/// The top of `view` scrolled by `pixels`: at the edge of the document it stays.
fn scrolled(view: &View, layout: &Layout, pixels: f32) -> f32 {
    let mut moved = View { y: view.y + pixels / view.zoom, ..*view };
    moved.clamp(layout);
    moved.y
}

impl Overview {
    /// Moves on to another candidate, around the list.
    /// `span` is how many points tall the overview is over a page.
    fn step(&mut self, by: i32, layout: &Layout, percent: f32, span: impl Fn(usize) -> f32) {
        let count = self.places.len().max(1) as i32;
        self.index = (self.index as i32 + by).rem_euclid(count) as usize;
        if let Some(place) = self.places.get(self.index) {
            (self.top, self.share) = place_at(layout, y_of(layout, (place.0, place.1)), percent, span(place.0));
        }
    }
}

/// Where the overview goes in `view`: never outside it, wherever the config puts it.
pub fn area(view: Rect, config: &OverviewConfig) -> Rect {
    let size = view.size() * vec2(config.width.clamp(0.1, 1.0), config.height.clamp(0.1, 1.0));
    let middle = view.center() + vec2(config.x.clamp(-1.0, 1.0) * view.width(), config.y.clamp(-1.0, 1.0) * view.height()) / 2.0;
    let left = (middle.x - size.x / 2.0).clamp(view.left(), view.right() - size.x);
    let top = (middle.y - size.y / 2.0).clamp(view.top(), view.bottom() - size.y);
    Rect::from_min_size(pos2(left, top), size)
}

impl App {
    /// Opens the overview on the first of `places`.
    /// The places are pages with the y they have as shown, and the band over the line there if known.
    pub fn open_overview(&mut self, title: String, places: Vec<(usize, f32, Option<Band>)>) {
        let Some(first) = places.first().copied() else { return };
        let focus = y_of(&self.doc.layout, (first.0, first.1));
        let (top, share) = place_at(&self.doc.layout, focus, self.config.view.jump_position, self.overview_span(first.0));
        self.overview = Some(Overview { title, places, index: 0, top, share });
    }

    /// The zoom of the overview over `page`.
    fn overview_zoom_at(&self, page: usize) -> f32 {
        let width = self.doc.layout.sizes.get(page).map_or(1.0, |s| s[0]);
        overview_zoom(self.config.overview.zoom, self.view.zoom, self.overview_area().width(), width)
    }

    /// How many points of the document the overview shows from top to bottom over `page`.
    fn overview_span(&self, page: usize) -> f32 {
        let width = self.doc.layout.sizes.get(page).map_or(1.0, |s| s[0]);
        overview_span(self.config.overview.zoom, self.view.zoom, self.overview_area(), width)
    }

    fn overview_area(&self) -> Rect {
        area(self.view.rect, &self.config.overview)
    }

    pub fn over_overview(&self, p: Pos2) -> bool {
        self.overview.is_some() && self.overview_area().contains(p)
    }

    /// How the overview looks at the document: at the view's zoom and x, or at the fit-width zoom times
    /// `overview.zoom` with a page wider than the overview centred on its middle, as most places carry no x; over a band down
    /// the overview, at an x that shows it.
    fn overview_view(&self, overview: &Overview) -> Option<View> {
        let layout = &self.doc.layout;
        let (page, ..) = *overview.places.get(overview.index)?;
        let rect = self.overview_area();
        let zoom = self.overview_zoom_at(page);
        let x = view_x(self.config.overview.zoom, layout, page, self.view.x, rect.width() / zoom);
        let mut view = View { x, y: overview.top, zoom, rect, zoom_hold: None };
        view.clamp(layout);
        if let OverviewZoom::Fit(_) = self.config.overview.zoom {
            view.x = layout.lefts[page] + layout.sizes[page][0] / 2.0;
        }
        // A band down the overview is out of sight unless the overview looks at its x.
        let x = self.band_x(overview, view.x, rect.width() / zoom);
        if x != view.x {
            view.x = x;
            view.clamp(layout);
        }
        Some(view)
    }

    /// The x of a view `span` points wide, now at `x`, that shows the overview's mark: `x` itself when the mark is in sight or
    /// is a band across the whole overview.
    fn band_x(&self, overview: &Overview, x: f32, span: f32) -> f32 {
        /// Room beside the text for the sides of a box.
        const MARGIN: f32 = 3.0;
        let Some(&(page, _, Some(band))) = overview.places.get(overview.index) else { return x };
        let left = |extent: Extent| self.doc.layout.lefts[page] + extent.left;
        match (band, self.config.overview.mark) {
            (Band::Unmarked, _) | (Band::Across(_), OverviewMark::Band) => x,
            (Band::Down(extent), OverviewMark::Band) => shown_x(x, span, left(extent), extent.width),
            (Band::Across(extent) | Band::Down(extent) | Band::Entry(extent), _) => {
                shown_x(x, span, left(extent) - MARGIN, extent.width + 2.0 * MARGIN)
            }
        }
    }

    /// Scrolls the overview by `pixels` on screen.
    pub fn scroll_overview(&mut self, pixels: f32) {
        let Some(view) = self.overview.as_ref().and_then(|o| self.overview_view(o)) else { return };
        let top = scrolled(&view, &self.doc.layout, pixels);
        if let Some(overview) = &mut self.overview {
            overview.top = top;
        }
    }

    /// Goes to what the overview shows, as a jump that `jump_back` can undo.
    fn goto_overview(&mut self) {
        let Some(overview) = self.overview.take() else { return };
        let Some(shown) = self.overview_view(&overview) else { return };
        let place = overview.places.get(overview.index).map(|p| p.0);
        // The point at the same share of the overview as it is now, whatever the zoom or window did meanwhile.
        let focus = focus_of(shown.y, overview.share, shown.rect.height() / shown.zoom);
        let (width, span) = (self.view.rect.width() / self.view.zoom, self.view.rect.height() / self.view.zoom);
        let mut anchor = landing(&self.doc.layout, focus, self.config.view.jump_position, span, place, self.view.x, width);
        if self.config.overview.zoom == OverviewZoom::View {
            // Keep exactly the x the overview showed.
            anchor.x = shown.x;
        } else {
            anchor.x = self.band_x(&overview, anchor.x, width);
        }
        self.jump_to_exact(anchor);
    }

    /// Makes what the overview shows the end of a portal, and closes it. The portal starts at the one being made, or
    /// else here; its end is the point Enter would go to.
    fn overview_portal(&mut self) {
        let Some(overview) = self.overview.take() else { return };
        let Some(shown) = self.overview_view(&overview) else { return };
        let layout = &self.doc.layout;
        let focus = focus_of(shown.y, overview.share, shown.rect.height() / shown.zoom);
        if layout.len() == 0 {
            return;
        }
        let place = overview.places.get(overview.index).map(|p| p.0);
        let width = self.view.rect.width() / self.view.zoom;
        // A portal's end is the place itself, as its start is the middle of the view, not the top of a view.
        let mut target = point(layout, focus, place, self.view.x, width);
        if self.config.overview.zoom == OverviewZoom::View {
            target.x = shown.x;
        } else {
            target.x = self.band_x(&overview, target.x, width);
        }
        let pending = self.transient.pending_portal.take().unwrap_or_else(|| PendingPortal { source: self.portal_anchor(), replacing: None });
        self.end_portal(pending, target, None);
    }

    /// What keys do while the overview is open: those that scroll scroll it, and any other closes
    /// it and goes on to do what it does. Returns whether that was all of it.
    pub fn overview_action(&mut self, action: Action, count: Option<u32>) -> bool {
        if self.overview.is_none() {
            return false;
        }
        let times = count.unwrap_or(1) as f32;
        let (step, height) = (self.config.view.scroll_step, self.overview_area().height());
        match action {
            Action::ScrollDown => self.scroll_overview(step * times),
            Action::ScrollUp => self.scroll_overview(-step * times),
            Action::HalfDown => self.scroll_overview(height / 2.0 * times),
            Action::HalfUp => self.scroll_overview(-height / 2.0 * times),
            Action::ScreenDown => self.scroll_overview(height * times),
            Action::ScreenUp => self.scroll_overview(-height * times),
            Action::GotoOverview => self.goto_overview(),
            Action::Portal => self.overview_portal(),
            Action::OverviewNext | Action::OverviewPrev => {
                let by = if action == Action::OverviewNext { 1 } else { -1 };
                let percent = self.config.view.jump_position;
                if let Some(mut overview) = self.overview.take() {
                    let span = |page| self.overview_span(page);
                    overview.step(by, &self.doc.layout, percent, span);
                    self.overview = Some(overview);
                }
            }
            Action::Cancel => self.overview = None,
            _ => {
                self.overview = None;
                return false;
            }
        }
        true
    }

    /// Draws the overview over the page.
    pub fn draw_overview(&mut self, ui: &egui::Ui) {
        let Some(overview) = self.overview.clone() else { return };
        let Some(view) = self.overview_view(&overview) else { return };
        let response = ui.interact(view.rect, ui.scope_id().with("overview"), Sense::click());
        let painter = ui.painter().with_clip_rect(view.rect);
        let theme = self.config.active_theme().clone();
        painter.rect_filled(view.rect, 0.0, theme.background.egui());
        let ppp = ui.ctx().pixels_per_point();
        let queued = self.wants.len();
        for page in view.visible_pages(&self.doc.layout) {
            self.draw_page(&painter, &view, page, ppp, view.zoom);
        }
        // It is what is being looked at, so its pages go first.
        let added = self.wants.len() - queued;
        self.wants.rotate_right(added);
        self.draw_marks(&painter, &view);
        // The mark of the current place. It is drawn from `places[index]` every frame, so it follows the next and previous candidate and scrolling.
        if let Some((page, y, band)) = overview.places.get(overview.index).copied() {
            // `y` is down the page as shown, as an anchor's is.
            let t = view.transform(&self.doc.layout, page);
            let mark = self.config.overview.mark;
            let rect = mark_rect(view.rect, t.origin, t.scale, y, band, mark);
            if rect.intersect(view.rect).is_positive() {
                match mark {
                    OverviewMark::Band => painter.rect_filled(rect, 0.0, theme.overview_band.egui()),
                    OverviewMark::Box => painter.rect_stroke(rect, 0.0, Stroke::new(2.0, theme.ui_accent.egui()), StrokeKind::Outside),
                };
            }
        }
        painter.rect_stroke(view.rect, 0.0, Stroke::new(self.config.view.border, theme.ui_accent.egui()), StrokeKind::Inside);
        let page = view.current_page(&self.doc.layout) + 1;
        painter.text(
            view.rect.right_bottom() - vec2(8.0, 6.0),
            Align2::RIGHT_BOTTOM,
            page.to_string(),
            FontId::monospace(11.0),
            theme.ui_accent.egui(),
        );
        if response.clicked() {
            self.goto_overview();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(width: f32, height: f32, x: f32, y: f32) -> OverviewConfig {
        OverviewConfig { width, height, x, y, zoom: OverviewZoom::Fit(1.0), mark: OverviewMark::Band }
    }

    fn view() -> Rect {
        Rect::from_min_size(pos2(100.0, 50.0), vec2(1000.0, 800.0))
    }

    #[test]
    fn it_is_centred_on_the_view_by_default() {
        let rect = area(view(), &config(0.8, 0.5, 0.0, 0.0));
        assert_eq!(rect, Rect::from_center_size(view().center(), vec2(800.0, 400.0)));
    }

    #[test]
    fn its_offset_moves_it_and_it_stays_in_the_view() {
        let up = area(view(), &config(0.8, 0.5, 0.0, -0.5));
        assert_eq!(up.center().y, view().center().y - 200.0);
        let far = area(view(), &config(0.5, 0.5, 9.0, 9.0));
        assert_eq!(far.right_bottom(), view().right_bottom());
    }

    #[test]
    fn a_nonsense_size_is_kept_to_something_usable() {
        let rect = area(view(), &config(0.0, 40.0, 0.0, 0.0));
        assert_eq!(rect.size(), vec2(100.0, 800.0));
    }

    #[test]
    fn the_band_follows_the_height_of_its_line() {
        let across = |height: Option<f32>, scale: f32| {
            let band = height.map(|height| Band::Across(Extent { left: 50.0, width: 200.0, height }));
            mark_rect(view(), view().min, scale, 100.0, band, OverviewMark::Band).height()
        };
        assert!(across(Some(40.0), 1.0) > across(Some(10.0), 1.0));
        assert!(across(Some(10.0), 2.0) > across(Some(10.0), 1.0));
        assert!(across(None, 1.0) > 0.0);
    }

    #[test]
    fn the_band_covers_its_line_however_the_pages_are_turned() {
        // A line written across a page and one written down it.
        let lines = [([72.0, 100.0, 372.0, 112.0], [1.0, 0.0]), ([40.0, 200.0, 52.0, 600.0], [0.0, -1.0])];
        let rect = Rect::from_min_size(pos2(-2000.0, -2000.0), vec2(4000.0, 4000.0));
        for rotation in [0, 90, 180, 270] {
            let mut layout = Layout::new(vec![[612.0, 792.0]], 10.0);
            layout.set_rotation(rotation);
            let view = View { x: 0.0, y: 0.0, zoom: 1.5, rect, zoom_hold: None };
            let t = view.transform(&layout, 0);
            for (line, direction) in lines {
                let (y, band) = line_place(&layout, 0, line, direction);
                let (drawn, glyphs) = (mark_rect(rect, t.origin, t.scale, y, Some(band), OverviewMark::Band), t.rect(line));
                assert!(drawn.expand(0.01).contains_rect(glyphs), "{rotation}: {drawn:?} misses {glyphs:?}");
                // Thin across its line: no thicker than the line is.
                assert!(drawn.width().min(drawn.height()) <= glyphs.width().min(glyphs.height()) + 0.01, "{rotation}: {drawn:?}");
                // A box, and the band of an entry, keep to the text both ways.
                let (top, entry) = entry_band(&layout, 0, line);
                for (y, band, mark) in [(y, band, OverviewMark::Box), (top, entry, OverviewMark::Box), (top, entry, OverviewMark::Band)] {
                    let drawn = mark_rect(rect, t.origin, t.scale, y, Some(band), mark);
                    assert!(drawn.expand(0.01).contains_rect(glyphs), "{rotation}: {drawn:?} misses {glyphs:?}");
                    assert!(glyphs.expand(5.0).contains_rect(drawn), "{rotation}: {drawn:?} is far from {glyphs:?}");
                }
            }
        }
    }

    #[test]
    fn the_overview_moves_across_to_a_band_out_of_its_sight_and_only_then() {
        assert_eq!(shown_x(0.0, 400.0, -50.0, 12.0), 0.0);
        let x = shown_x(0.0, 400.0, 300.0, 12.0);
        assert!(x - 200.0 <= 300.0 && 312.0 <= x + 200.0);
        // Of one wider than the overview, the start is shown.
        assert_eq!(shown_x(0.0, 400.0, 300.0, 900.0) - 200.0, 300.0);
    }

    fn overview(places: Vec<(usize, f32)>) -> Overview {
        let places = places.into_iter().map(|(page, y)| (page, y, None)).collect();
        Overview { title: String::new(), places, index: 0, top: 0.0, share: 0.0 }
    }

    #[test]
    fn candidates_go_around_and_each_shows_its_place() {
        let layout = Layout::new(vec![[600.0, 800.0]; 3], 10.0);
        let mut overview = overview(vec![(0, 100.0), (2, 50.0)]);
        let focus = |o: &Overview| focus_of(o.top, o.share, 400.0);
        overview.step(1, &layout, 50.0, |_| 400.0);
        assert_eq!(overview.index, 1);
        assert!((focus(&overview) - (layout.tops[2] + 50.0)).abs() < 1e-3);
        overview.step(1, &layout, 50.0, |_| 400.0);
        assert_eq!(overview.index, 0);
        assert!((focus(&overview) - 100.0).abs() < 1e-3);
        overview.step(-1, &layout, 50.0, |_| 400.0);
        assert_eq!(overview.index, 1);
    }

    #[test]
    fn the_place_sits_at_the_jump_position_of_the_overview() {
        let layout = Layout::new(vec![[600.0, 800.0]; 3], 10.0);
        let shown = |percent: f32| {
            let mut o = overview(vec![(1, 300.0), (1, 300.0)]);
            o.step(1, &layout, percent, |_| 400.0);
            o.share
        };
        let (bottom, middle, top) = (shown(0.0), shown(50.0), shown(100.0));
        assert!(top < middle && middle < bottom);
        assert!((middle - 0.5).abs() < 1e-4 && top.abs() < 1e-4 && (bottom - 1.0).abs() < 1e-4);
    }

    #[test]
    fn stepping_through_nothing_does_nothing() {
        let layout = Layout::new(vec![[600.0, 800.0]], 10.0);
        let mut overview = overview(Vec::new());
        overview.top = 3.0;
        overview.step(1, &layout, 50.0, |_| 400.0);
        assert_eq!((overview.index, overview.top), (0, 3.0));
    }

    #[test]
    fn enter_lands_the_focus_on_the_jump_line() {
        let layout = Layout::new(vec![[600.0, 800.0]; 3], 10.0);
        let (width, span) = (600.0, 500.0);
        for percent in [0.0, 50.0, 100.0] {
            // Near the top of the first page, where the window top is above the document, and further on.
            for focus in [20.0, layout.tops[1] + 300.0, layout.tops[2] + 700.0] {
                let a = landing(&layout, focus, percent, span, None, 0.0, width);
                let top = layout.tops[a.page] + a.y;
                let from_bottom = (1.0 - (focus - top) / span) * 100.0;
                assert!((from_bottom - percent).abs() < 1e-3, "{percent} {focus}");
            }
        }
    }

    #[test]
    fn in_a_book_the_page_under_the_anchor_holds_the_place_when_the_window_top_is_in_the_row_before() {
        let mut layout = Layout::new(vec![[600.0, 800.0]; 4], 10.0);
        layout.set_two_page(true, false);
        // The right page of the second row; a window 1000 tall puts its top in the first row.
        let (place, x, width, span) = (3, 300.0, 700.0, 1000.0);
        let focus = layout.tops[place] + 300.0;
        let top = view_top(focus, 50.0, span);
        assert!(top < layout.tops[place]);
        let a = landing(&layout, focus, 50.0, span, Some(place), x, width);
        assert_eq!(layout.lefts[a.page], layout.lefts[place]);
        assert_eq!(layout.page_near(top, a.x, width), a.page);
        assert!((layout.tops[a.page] + a.y - top).abs() < 1e-3);
    }

    #[test]
    fn the_span_follows_the_configured_zoom_of_the_overview() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
        let span = |share| overview_span(OverviewZoom::Fit(share), 3.0, area, 600.0);
        assert!(span(2.0) < span(1.0) && span(1.0) < span(0.5));
        // Numbers fit the width whatever the view's zoom is.
        assert_eq!(overview_span(OverviewZoom::Fit(1.0), 0.5, area, 600.0), overview_span(OverviewZoom::Fit(1.0), 4.0, area, 600.0));
    }

    #[test]
    fn the_focus_keeps_its_share_of_the_overview_when_the_span_changes() {
        let layout = Layout::new(vec![[600.0, 800.0]; 3], 10.0);
        let focus = layout.tops[1] + 300.0;
        let (top, share) = place_at(&layout, focus, 50.0, 400.0);
        for span in [250.0, 400.0, 700.0] {
            let top = clamped_top(&layout, top, span);
            let now = focus_of(top, share, span);
            assert!(now >= top && now <= top + span);
            assert!(((now - top) / span - share).abs() < 1e-4);
        }
    }

    #[test]
    fn a_place_near_the_top_still_lands_on_itself() {
        let layout = Layout::new(vec![[600.0, 800.0]; 3], 10.0);
        let span = 400.0;
        // At 50 the window top would be above the document, so the overview is clamped there.
        let (top, share) = place_at(&layout, 20.0, 50.0, span);
        assert_eq!(top, 0.0);
        assert!((focus_of(top, share, span) - 20.0).abs() < 1e-3);
    }

    #[test]
    fn scrolling_against_an_edge_stays_and_only_the_part_that_fits_counts() {
        let layout = Layout::new(vec![[600.0, 800.0]; 2], 10.0);
        let at = |y| View { x: 0.0, y, zoom: 1.0, rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0)), zoom_hold: None };
        assert_eq!(scrolled(&at(0.0), &layout, -50.0), 0.0);
        let last = layout.total - 400.0;
        assert_eq!(scrolled(&at(last), &layout, 50.0), last);
        assert!(scrolled(&at(100.0), &layout, 50.0) > 100.0);
        assert!(scrolled(&at(10.0), &layout, -50.0) > -40.0);
    }
}
