//! Drawing pages and what lies on them, and the portal window.
use std::collections::{HashMap, HashSet};

use egui::epaint::{TextShape, Vertex};
use egui::{Align2, Color32, FontId, Galley, Mesh, Painter, Pos2, Rect, Shape, Stroke, TextureId, Vec2, ViewportBuilder, ViewportId, pos2, vec2};
use pdfcraft_render::{RenderRequest, Tile, device_pixels, effective_scale};

use crate::actions::{End, view_top};
use crate::app::{App, Bar, BarKind, Entry, EntryKind, FieldSign, FillItem, Mode, PlaceItem, PlaceState, Tool, ZOOM_SETTLE};
use crate::block::{Block, Corner};
use crate::cache::TileKey;
use crate::config::{CaretType, Color};
use crate::hint::{
    HintState, LabelLayout, Metrics, PAD, Purpose, Target, TargetKind, fitted_size, ink_extent, label_chars, label_layout, next_and_later,
};
use crate::present::{PREFETCH_AHEAD, PREFETCH_BEHIND};
use crate::store::{Annotation, HighlightStyle, MarkKind, NOTE_SIDE, Portal, mark_rect};
use crate::view::{Layout, View, fit_rect_zoom, rotate_point, tile_side, tile_uv, tiles_crossing, visible_pixels};

/// The sides in screen points of the square on the active corner of a block, and of the hollow one on the other.
const CORNER_ACTIVE: f32 = 14.0;
const CORNER_IDLE: f32 = 8.0;

const UV: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
/// Pages up to this long in device pixels are rendered whole: a tile costs an interpretation of
/// the whole page, so one raster of a page is far cheaper than the same pixels in tiles.
const WHOLE_PAGE_MAX: u32 = 4096;
/// The long side of the low-resolution raster kept under the tiles of a larger page.
const BACKDROP_SIDE: f32 = 2048.0;
/// How wide a note's text may get on screen.
const NOTE_WIDTH: f32 = 280.0;
/// How far beyond a comment's icon the pointer still counts as on it, in screen points.
const ICON_REACH: f32 = 3.0;

/// Text in the document scales with it, and a font is rasterised anew at each size: whole pixels, and coarser steps when large, bound
/// how many sizes zooming goes through. Rounded down, so the text is never wider on screen than `size` makes it
/// (the width kept on the page is measured from `size`). Below 4 px it goes in quarter pixels, as a 4 px floor would be wider; under a
/// quarter pixel it is 0, which is not drawn at all (nothing shows, and each size would be a font of its own). Above 48 px it goes in
/// steps of 4, losing at most a twelfth. Fonts are rasterised only up to `MAX_FONT_PIXELS` (see `raster_pixels`).
fn text_pixels(size: f32) -> f32 {
    if size < 4.0 {
        if size < 0.25 { 0.0 } else { (size * 4.0).floor() / 4.0 }
    } else if size < 48.0 {
        size.floor()
    } else {
        (size / 4.0).floor() * 4.0
    }
}

/// The largest font rasterised; text wanted larger is laid out at this and scaled up.
const MAX_FONT_PIXELS: f32 = 512.0;

/// The font size to lay `pixels` of text out at, and how much the laid-out text is scaled to reach `pixels`. Text above the
/// limit is an upscaled bitmap, so it looks softer than text rasterised at its size.
fn raster_pixels(pixels: f32) -> (f32, f32) {
    let raster = pixels.min(MAX_FONT_PIXELS);
    (raster, if raster > 0.0 { pixels / raster } else { 1.0 })
}

/// The transform that scales by `scale` about `pos`, which it leaves where it is.
fn scaled_about(pos: Pos2, scale: f32) -> egui::emath::TSTransform {
    egui::emath::TSTransform::new(pos.to_vec2() * (1.0 - scale), scale)
}

/// The ink of a mark as a colour with no transparency, what it makes of a page of `page` colour: strokes that overlap then do not
/// show darker where they do.
fn opaque_over(ink: Color32, page: Color32) -> Color32 {
    let [r, g, b, a] = ink.to_array();
    let under = |p: u8| (u16::from(p) * u16::from(255 - a) / 255) as u8;
    Color32::from_rgb(r.saturating_add(under(page.r())), g.saturating_add(under(page.g())), b.saturating_add(under(page.b())))
}

/// Lines of typed text broken for the interface font, kept from one frame to the next: breaking runs over the text again and again.
#[derive(Default)]
pub struct WrapCache {
    entries: std::collections::HashMap<u64, WrapEntry>,
}

struct WrapEntry {
    text: String,
    size: f32,
    wide: f32,
    measured: bool,
    lines: Vec<String>,
}

impl WrapCache {
    /// Forgets everything, as when the interface font changes.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// The lines of annotation `id`, from `wrap` unless it was asked of the same text, size, width and font state before.
    fn lines(&mut self, id: u64, text: &str, size: f32, wide: f32, measured: bool, wrap: impl FnOnce() -> Vec<String>) -> &[String] {
        let entry = self.entries.entry(id).or_insert_with(|| WrapEntry {
            text: String::new(),
            size: -1.0,
            wide: -1.0,
            measured: !measured,
            lines: Vec::new(),
        });
        if (entry.text.as_str(), entry.size, entry.wide, entry.measured) != (text, size, wide, measured) {
            *entry = WrapEntry { text: text.to_owned(), size, wide, measured, lines: wrap() };
        }
        &entry.lines
    }
}

/// `area` moved the least that puts it inside `bounds` (as far as it fits).
fn clamp_into(area: Rect, bounds: Rect) -> Rect {
    let dx = (bounds.right() - area.right()).min(0.0).max(bounds.left() - area.left());
    let dy = (bounds.bottom() - area.bottom()).min(0.0).max(bounds.top() - area.top());
    area.translate(vec2(dx, dy))
}

/// The page-space shape of the caret on a glyph.
#[derive(Debug, Clone, Copy, PartialEq)]
enum CaretPoints {
    Bar([[f32; 2]; 2]),
    Quad([[f32; 2]; 4]),
}

/// The caret on a glyph with `quad`. A bar is the edge across the writing direction, after the glyph when `trailing` and before it
/// otherwise; a block and an outline are the whole quad, whichever side. A quad with no area (which would give the polygon
/// degenerate vertices) gets the bar, as its edge across the writing direction still has length.
fn caret_points(quad: [[f32; 2]; 4], kind: CaretType, trailing: bool) -> CaretPoints {
    let [q0, q1, q2, q3] = quad;
    let (u, v) = ([q1[0] - q0[0], q1[1] - q0[1]], [q3[0] - q0[0], q3[1] - q0[1]]);
    let area = (u[0] * v[1] - u[1] * v[0]).abs();
    match kind {
        CaretType::Bar => CaretPoints::Bar(if trailing { [q1, q2] } else { [q3, q0] }),
        _ if area <= 1e-3 => CaretPoints::Bar(if trailing { [q1, q2] } else { [q3, q0] }),
        CaretType::Block | CaretType::Outline => CaretPoints::Quad(quad),
    }
}

fn caret_shape(points: CaretPoints, kind: CaretType, color: Color32, to_screen: impl Fn([f32; 2]) -> Pos2) -> Shape {
    match points {
        CaretPoints::Bar([a, b]) => Shape::line_segment([to_screen(a), to_screen(b)], Stroke::new(2.0, color)),
        CaretPoints::Quad(quad) => {
            let points = quad.iter().map(|&p| to_screen(p)).collect();
            match kind {
                CaretType::Outline => Shape::closed_line(points, Stroke::new(2.0, color)),
                _ => Shape::convex_polygon(points, color, Stroke::NONE),
            }
        }
    }
}

fn translucent(color: [u8; 3], alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color[0], color[1], color[2], alpha)
}

/// Moves a label right, out of the one before it on the same line: a label is often wider than
/// the short word it stands for. It moves no further than keeps it clear of `next`, where the next
/// word on the line starts, so a line of crowded labels does not drift off its words: there the
/// labels overlap instead. Only a label to the left on screen counts: on a turned page the one
/// before in reading order may be to the right, and then this one stays at its target.
fn clear_of(previous: Option<Rect>, label: Rect, next: Option<f32>) -> Rect {
    match previous {
        Some(p) if p.left() <= label.left() && p.right() >= label.left() && p.bottom() > label.center().y && p.top() < label.center().y => {
            let furthest = next.map_or(f32::INFINITY, |n| (n - 1.0 - label.width()).max(label.left()));
            label.translate(vec2((p.right() + 1.0).min(furthest) - label.left(), 0.0))
        }
        _ => label,
    }
}

/// Where the word after `rect` starts, if it is on the same line.
fn next_on_line(rect: Rect, next: Option<&Rect>) -> Option<f32> {
    next.filter(|n| n.left() > rect.left() && rect.top() < n.center().y && n.center().y < rect.bottom()).map(|n| n.left())
}

/// Where the pixel box `[x, y, width, height]` of an unrotated raster of `pixels` lands on screen,
/// when the page is shown turned by `rotation` with its top-left at `origin`.
fn pixel_rect(rotation: u16, pixels: [f32; 2], origin: Pos2, unit: f32, [x, y, width, height]: [f32; 4]) -> Rect {
    let at = |p: [f32; 2]| {
        let d = rotate_point(rotation, pixels, p);
        origin + vec2(d[0], d[1]) * unit
    };
    Rect::from_two_pos(at([x, y]), at([x + width, y + height]))
}

/// Draws the texture of an unrotated tile in `rect`, turned by `rotation`.
fn paint_tile(painter: &Painter, texture: TextureId, rect: Rect, rotation: u16) {
    if rotation == 0 {
        painter.image(texture, rect, UV, Color32::WHITE);
        return;
    }
    let mut mesh = Mesh::with_texture(texture);
    let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    for (pos, uv) in corners.into_iter().zip(tile_uv(rotation)) {
        mesh.vertices.push(Vertex { pos, uv, color: Color32::WHITE });
    }
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
}

/// How a page is rendered and placed for a view.
struct Placement {
    page: usize,
    scale: f32,
    /// The raster's size, unrotated.
    width: u32,
    height: u32,
    /// The top-left of the page as shown.
    origin: Pos2,
    /// Screen points per rendered pixel.
    unit: f32,
    /// Degrees clockwise.
    rotation: u16,
}

impl Placement {
    fn pixels(&self) -> [f32; 2] {
        [self.width as f32, self.height as f32]
    }

    /// The page as shown, turned.
    fn rect(&self) -> Rect {
        let [w, h] = self.pixels();
        let turned = !self.rotation.is_multiple_of(180);
        Rect::from_min_size(self.origin, if turned { vec2(h, w) } else { vec2(w, h) } * self.unit)
    }

    fn tile_rect(&self, x: u32, y: u32, width: u32, height: u32) -> Rect {
        pixel_rect(self.rotation, self.pixels(), self.origin, self.unit, [x as f32, y as f32, width as f32, height as f32])
    }

    fn request(&self, unit: Option<Tile>) -> RenderRequest {
        RenderRequest { page: self.page, scale: self.scale, tile: unit, ..Default::default() }
    }

    fn whole(&self) -> bool {
        self.width.max(self.height) <= WHOLE_PAGE_MAX
    }

    /// What has to be rendered to show the pixel area `visible`: the whole page, or its tiles.
    fn units(&self, visible: [f32; 4]) -> Vec<Option<Tile>> {
        if self.whole() {
            return vec![None];
        }
        let side = tile_side(self.scale, self.width.max(self.height));
        tiles_crossing(self.width, self.height, visible, side).into_iter().map(Some).collect()
    }

    fn key(&self, unit: Option<Tile>) -> TileKey {
        TileKey::new(self.page, self.scale, unit)
    }

    fn new(layout: &Layout, view: &View, page: usize, ppp: f32, render_zoom: f32) -> Self {
        let [w, h] = layout.page_sizes[page];
        let scale = effective_scale(w, h, render_zoom * ppp);
        let at = view.transform(layout, page).origin;
        // On whole pixels, so a tile at its own scale is copied to the screen unchanged.
        let origin = pos2((at.x * ppp).round() / ppp, (at.y * ppp).round() / ppp);
        Self {
            page,
            scale,
            width: device_pixels(w, scale),
            height: device_pixels(h, scale),
            origin,
            unit: view.zoom / scale,
            rotation: layout.rotation,
        }
    }

    /// What showing this page in `view` takes. None when none of it is in the view.
    fn needs(&self, layout: &Layout, view: Rect) -> Option<Needs> {
        let clip = self.rect().intersect(view);
        if !clip.is_positive() {
            return None;
        }
        let units = self.units(visible_pixels(self.rotation, self.pixels(), self.origin, self.unit, clip));
        let backdrop = (!self.whole()).then(|| backdrop(layout, self.page));
        Some(Needs { backdrop, units })
    }
}

/// What is rendered to show a page, in the order it is asked for.
struct Needs {
    /// The low-resolution raster kept under the tiles of a larger page.
    backdrop: Option<RenderRequest>,
    units: Vec<Option<Tile>>,
}

fn backdrop(layout: &Layout, page: usize) -> RenderRequest {
    let [w, h] = layout.page_sizes[page];
    let scale = effective_scale(w, h, BACKDROP_SIDE / w.max(h).max(1.0));
    RenderRequest { page, scale, preview: true, ..Default::default() }
}

/// What the first frame asks the render workers for to show `view`, with nothing rendered yet.
pub fn first_requests(layout: &Layout, view: &View, ppp: f32) -> Vec<RenderRequest> {
    let mut requests = Vec::new();
    for page in view.visible_pages(layout) {
        let place = Placement::new(layout, view, page, ppp, view.zoom);
        let Some(needs) = place.needs(layout, view.rect) else { continue };
        requests.extend(needs.backdrop);
        requests.extend(needs.units.into_iter().map(|unit| place.request(unit)));
    }
    requests
}

impl App {
    fn place(&self, view: &View, page: usize, ppp: f32, render_zoom: f32) -> Placement {
        Placement::new(&self.doc.layout, view, page, ppp, render_zoom)
    }

    pub fn draw_page(&mut self, painter: &Painter, view: &View, page: usize, ppp: f32, render_zoom: f32) {
        // A page with nothing to stretch renders for the zoom as it is now, not as it was.
        let render_zoom = if self.cache.has_page(page) { render_zoom } else { view.zoom };
        let place = self.place(view, page, ppp, render_zoom);
        let area = place.rect();
        painter.rect_filled(area, 0.0, self.config.active_theme().page.egui());
        let Some(Needs { backdrop, units }) = place.needs(&self.doc.layout, view.rect) else { return };
        if let Some(request) = backdrop {
            self.keep_backdrop(request);
        }
        if units.iter().any(|u| !self.cache.settled(&place.key(*u))) {
            for (key, texture, width, height) in self.cache.stale(page, place.scale) {
                let unit = view.zoom / f32::from_bits(key.scale);
                let (x, y) = key.offset();
                let [w, h] = self.doc.layout.page_sizes[page];
                let pixels = [device_pixels(w, f32::from_bits(key.scale)) as f32, device_pixels(h, f32::from_bits(key.scale)) as f32];
                let rect = pixel_rect(place.rotation, pixels, place.origin, unit, [x as f32, y as f32, width as f32, height as f32]);
                paint_tile(painter, texture, rect, place.rotation);
            }
        } else {
            self.cache.settle(page);
        }
        for unit in units {
            let key = place.key(unit);
            if let Some(cached) = self.cache.touch(&key) {
                let (x, y) = key.offset();
                paint_tile(painter, cached.texture.id(), place.tile_rect(x, y, cached.width, cached.height), place.rotation);
            } else if !self.cache.settled(&key) {
                self.wants.push(place.request(unit));
            }
        }
    }

    /// Keeps a low-resolution raster of a tiled page, so zooming and panning never show it empty.
    fn keep_backdrop(&mut self, request: RenderRequest) {
        let key = TileKey::new(request.page, request.scale, None);
        if self.cache.touch(&key).is_none() && !self.cache.settled(&key) {
            self.wants.push(request);
        }
    }

    /// Asks for the pages around the view, within the columns showing.
    fn prefetch(&mut self, view: &View, ppp: f32) {
        let shown = view.visible_pages(&self.doc.layout);
        let (first, last) = (*shown.start(), *shown.end());
        let reach = self.config.view.prefetch_pages;
        let after = (last + 1..self.doc.layout.len()).take(reach);
        let before = (0..first).rev().take(reach);
        // Half the budget at most: what is kept ahead must not push out what it was kept for, or
        // be evicted itself and asked for again, for ever. Being touched spares it this frame.
        let mut room = self.config.view.texture_budget_mb.saturating_mul(1024 * 1024) / 2;
        for page in after.chain(before) {
            if !self.prefetch_page(view, page, ppp, self.render_zoom, &mut room) {
                return;
            }
        }
    }

    /// Asks for the tiles of one page that `view` would show, as long as `room` (bytes) lasts.
    /// Returns whether it did: false once the room has run out.
    fn prefetch_page(&mut self, view: &View, page: usize, ppp: f32, render_zoom: f32, room: &mut usize) -> bool {
        let place = self.place(view, page, ppp, render_zoom);
        // The columns of the view, all the way down the page.
        let shown = place.rect();
        // A page wholly to one side of the view, as the other page of a pair can be, has nothing in it.
        if shown.right() < view.rect.left() || shown.left() > view.rect.right() {
            return true;
        }
        let columns = Rect::from_min_max(pos2(view.rect.left(), shown.top()), pos2(view.rect.right(), shown.bottom()));
        for unit in place.units(visible_pixels(place.rotation, place.pixels(), place.origin, place.unit, columns)) {
            let (width, height) = unit.map_or((place.width, place.height), |t| (t.w, t.h));
            let Some(left_over) = room.checked_sub(width as usize * height as usize * 4) else { return false };
            *room = left_over;
            let key = place.key(unit);
            if self.cache.touch(&key).is_none() && !self.cache.settled(&key) {
                self.wants.push(place.request(unit));
            }
        }
        true
    }

    /// Asks for what `view` shows, without drawing it, if it fits in `room` (bytes), which it is taken off. What is in `counted`
    /// has been taken off before.
    pub fn want_view(&mut self, view: &View, ppp: f32, room: &mut usize, counted: &mut HashSet<TileKey>) {
        let (mut wanted, mut backdrops, mut bytes) = (Vec::new(), Vec::new(), 0_usize);
        for page in view.visible_pages(&self.doc.layout) {
            let place = self.place(view, page, ppp, view.zoom);
            let Some(Needs { backdrop, units }) = place.needs(&self.doc.layout, view.rect) else { continue };
            backdrops.extend(backdrop);
            for unit in units {
                let key = place.key(unit);
                if !counted.contains(&key) {
                    let (width, height) = unit.map_or((place.width, place.height), |t| (t.w, t.h));
                    bytes = bytes.saturating_add(width as usize * height as usize * 4);
                    wanted.push((key, place.request(unit)));
                }
            }
        }
        let Some(left_over) = room.checked_sub(bytes) else { return };
        *room = left_over;
        for backdrop in backdrops {
            self.keep_backdrop(backdrop);
        }
        for (key, request) in wanted {
            counted.insert(key);
            if self.cache.touch(&key).is_none() && !self.cache.settled(&key) {
                self.wants.push(request);
            }
        }
    }

    /// Draws the page presented, then asks for the ones around it, each fit to the screen as it
    /// will be shown, so turning to it finds it rendered.
    pub fn draw_presentation(&mut self, ui: &egui::Ui, page: usize) {
        let painter = ui.painter().with_clip_rect(self.view.rect);
        let ppp = ui.ctx().pixels_per_point();
        let view = self.view;
        self.draw_page(&painter, &view, page, ppp, view.zoom);
        for annotation in self.side.annotations.iter().filter(|a| a.page() == page) {
            self.draw_annotation(&painter, &view, annotation);
        }
        let len = self.doc.layout.len();
        let ahead = (page + 1..len).take(PREFETCH_AHEAD);
        let behind = (0..page).rev().take(PREFETCH_BEHIND);
        let mut room = self.config.view.texture_budget_mb.saturating_mul(1024 * 1024) / 2;
        for near in ahead.chain(behind) {
            let near_view = self.presented_view(near);
            if !self.prefetch_page(&near_view, near, ppp, near_view.zoom, &mut room) {
                return;
            }
        }
    }

    pub fn draw_document(&mut self, ui: &egui::Ui) {
        let painter = ui.painter().with_clip_rect(self.view.rect);
        let ppp = ui.ctx().pixels_per_point();
        let view = self.view;
        for page in view.visible_pages(&self.doc.layout) {
            self.draw_page(&painter, &view, page, ppp, self.render_zoom);
        }
        // While zooming, every worker goes to what is showing.
        if self.zoom_changed.elapsed() >= ZOOM_SETTLE {
            self.draw_ahead(ui.ctx());
            self.prefetch(&view, ppp);
        }
        self.draw_marks(&painter, &view);
        self.draw_portal_markers(&painter, &view);
        if let Mode::Hint(state) = &self.mode {
            self.draw_hints(&painter, &view, state);
        }
        match &self.mode {
            Mode::Place(state) => self.draw_place_preview(&painter, &view, state),
            Mode::Block(block) => self.draw_marked_block(&painter, &view, block),
            _ => {}
        }
        if let Mode::Bar(Bar { kind: BarKind::Entry(entry), field, .. }) = &self.mode
            && entry.kind == EntryKind::Text
        {
            self.draw_text_entry(&painter, &view, entry, &field.text);
        }
        self.draw_overview(ui);
    }

    /// Lines of text, the first with its top left at `top`, each below the last as the export lays them out. Returns how wide
    /// the widest is, in page points, and how tall they are all together, and how far right they were drawn
    /// so text that reaches the page's right edge ends on it.
    fn draw_text_lines(&self, painter: &Painter, view: &View, page: usize, top: [f32; 2], size: f32, lines: &[&str]) -> ([f32; 2], f32) {
        let t = view.transform(&self.doc.layout, page);
        // Turned with the page, as the export writes it.
        let angle = f32::from(self.doc.layout.rotation).to_radians();
        let pixels = text_pixels(size * view.zoom);
        if pixels <= 0.0 {
            return ([crate::store::widest(lines, size), crate::store::text_height(lines.len(), size)], 0.0);
        }
        let (raster, scale) = raster_pixels(pixels);
        let font = FontId::proportional(raster);
        let galleys: Vec<_> = lines.iter().map(|line| painter.layout_no_wrap((*line).to_owned(), font.clone(), self.ink())).collect();
        let width = galleys.iter().map(|g| g.size().x * scale / view.zoom).fold(0.0, f32::max);
        let last = galleys.last().map_or(0.0, |g| g.size().y * scale / view.zoom);
        let fitted = lines.iter().map(|l| self.text_page_width(l, size)).fold(0.0, f32::max);
        let page_width = self.doc.layout.page_sizes.get(page).map_or(f32::MAX, |p| p[0]);
        let shift = crate::store::right_edge_shift(top[0], fitted, width, page_width);
        for (i, galley) in galleys.into_iter().enumerate() {
            let start = [top[0] + shift, top[1] + i as f32 * size * 1.2];
            let mut shape = TextShape::new(t.point(start), galley, self.ink());
            if scale != 1.0 {
                // Scaled about its own origin, so large text is drawn at its size although it was laid out smaller.
                shape.transform(scaled_about(shape.pos, scale));
            }
            painter.add(shape.with_angle(angle));
        }
        ([width, lines.len().saturating_sub(1) as f32 * size * 1.2 + last], shift)
    }

    /// Text with its top left at `top`, outlined in the accent colour.
    fn draw_text_preview(&self, painter: &Painter, view: &View, page: usize, top: [f32; 2], size: f32, lines: &[&str]) {
        let t = view.transform(&self.doc.layout, page);
        let accent = self.config.active_theme().ui_accent.egui();
        let (extent, shift) = self.draw_text_lines(painter, view, page, top, size, lines);
        painter.rect_stroke(t.rect(text_preview_rect([top[0] + shift, top[1]], extent)), 0.0, Stroke::new(1.5, accent), egui::StrokeKind::Outside);
    }

    /// The empty box and caret of text not typed yet, with its top left at `top`, kept on the page for show.
    fn draw_empty_text_box(&self, painter: &Painter, view: &View, page: usize, top: [f32; 2], size: f32) {
        let t = view.transform(&self.doc.layout, page);
        let page_width = self.doc.layout.page_sizes.get(page).map_or(f32::MAX, |p| p[0]);
        let rect = empty_text_box(top, size, self.text_page_width("W", size), page_width);
        let [from, to] = caret_segment(rect, size * 0.1);
        painter.line_segment([t.point(from), t.point(to)], Stroke::new(1.5, self.ink()));
        let accent = self.config.active_theme().ui_accent.egui();
        painter.rect_stroke(t.rect(rect), 0.0, Stroke::new(1.5, accent), egui::StrokeKind::Outside);
    }

    /// The text being typed for the page, where it will land.
    fn draw_text_entry(&self, painter: &Painter, view: &View, entry: &Entry, typed: &str) {
        let text = typed.trim();
        let size = self.entry_text_size(entry);
        if text.is_empty() {
            self.draw_empty_text_box(painter, view, entry.page, entry.at, size);
            return;
        }
        let (top, lines) = self.text_layout_sized(entry.page, entry.at, text, size);
        self.draw_text_preview(painter, view, entry.page, top, size, &lines.iter().map(String::as_str).collect::<Vec<_>>());
    }

    /// A square of `side` screen points on the corner `at` of `page`, in the accent colour.
    fn draw_corner(&self, painter: &Painter, view: &View, page: usize, at: [f32; 2], side: f32) {
        if !view.visible_pages(&self.doc.layout).contains(&page) {
            return;
        }
        let accent = self.config.active_theme().ui_accent.egui();
        let square = Rect::from_center_size(view.transform(&self.doc.layout, page).point(at), Vec2::splat(side));
        if side >= CORNER_ACTIVE {
            painter.rect_filled(square, 0.0, accent);
        } else {
            painter.rect_stroke(square, 0.0, Stroke::new(1.5, accent), egui::StrokeKind::Middle);
        }
    }

    /// The marked block: filled and bordered, the active corner a larger filled square and the other a small hollow one.
    fn draw_marked_block(&self, painter: &Painter, view: &View, block: &Block) {
        if !view.visible_pages(&self.doc.layout).contains(&block.page) {
            return;
        }
        let theme = self.config.active_theme();
        let rect = view.transform(&self.doc.layout, block.page).rect(block.rect());
        painter.rect_filled(rect, 0.0, theme.selection.egui());
        painter.rect_stroke(rect, 0.0, Stroke::new(1.5, theme.ui_accent.egui()), egui::StrokeKind::Inside);
        for corner in [Corner::First, Corner::Second] {
            let side = if corner == block.active { CORNER_ACTIVE } else { CORNER_IDLE };
            self.draw_corner(painter, view, block.page, block.corner(corner), side);
        }
    }

    /// Where the item being placed will go: the item itself, outlined in the accent colour.
    fn draw_place_preview(&self, painter: &Painter, view: &View, state: &PlaceState) {
        let (page, at) = (state.page, self.shown_place(state));
        let t = view.transform(&self.doc.layout, page);
        let accent = self.config.active_theme().ui_accent.egui();
        let size = self.fill_size;
        let outline = |rect: [f32; 4]| {
            painter.rect_stroke(t.rect(rect), 0.0, Stroke::new(1.5, accent), egui::StrokeKind::Outside);
        };
        match state.item {
            PlaceItem::Note => {
                let color = self.config.hotbar.colors[self.color.min(self.config.hotbar.colors.len() - 1)].rgb();
                let side = self.config.view.note_icon_size;
                let corner = [at[0] - side / 2.0, at[1] - side / 2.0];
                self.draw_note(painter, view, page, corner, color);
                outline(crate::store::note_ink(corner, side));
            }
            PlaceItem::Fill(FillItem::Text | FillItem::Date) => {
                let top = self.text_top(at);
                if state.item == PlaceItem::Fill(FillItem::Date) {
                    let (top, lines) = self.text_layout(page, top, &self.date_text());
                    self.draw_text_preview(painter, view, page, top, self.fill_size, &lines.iter().map(String::as_str).collect::<Vec<_>>());
                } else {
                    self.draw_empty_text_box(painter, view, page, top, self.fill_size);
                }
            }
            PlaceItem::Fill(FillItem::Sign) => {
                let width = size * 12.5;
                match &self.signature {
                    Some(saved) => {
                        let [r, g, b, _] = accent.to_array();
                        let (place, offset) =
                            match crate::actions::placing(*state, self.state_extent(state), self.doc.layout.page_sizes.get(page).copied()) {
                                crate::actions::Placing::Sign { place, offset, .. } => (place, offset),
                                crate::actions::Placing::Item { page, at, .. } => (crate::app::SignPlace::At(page, at), [0.0, 0.0]),
                            };
                        let (_, strokes, pen) = crate::actions::sign_strokes(saved, place, size, offset);
                        for stroke in strokes {
                            self.draw_stroke(painter, view, page, &stroke, [r, g, b], pen);
                        }
                    }
                    None => outline([at[0], at[1] - size, at[0] + width, at[1] + size]),
                }
            }
            item => {
                if let Some(mark) = item.mark() {
                    self.draw_mark(painter, view, page, at, size, mark);
                    let [l, t, r, b] = crate::store::mark_ink(mark, size);
                    outline([at[0] + l, at[1] + t, at[0] + r, at[1] + b]);
                }
            }
        }
    }

    fn fill_rects(&self, painter: &Painter, view: &View, page: usize, rects: &[[f32; 4]], color: Color) {
        let t = view.transform(&self.doc.layout, page);
        for r in rects {
            painter.rect_filled(t.rect(*r), 0.0, color.egui());
        }
    }

    /// Search results, highlights, drawings and the selection.
    pub fn draw_marks(&self, painter: &Painter, view: &View) {
        let shown = view.visible_pages(&self.doc.layout);
        let theme = self.config.active_theme();
        if self.links_shown {
            for page in shown.clone().filter(|p| self.cache.shows_page(*p)) {
                if let Some(rects) = self.doc.internal_links.get(page) {
                    self.fill_rects(painter, view, page, rects, theme.link);
                }
            }
        }
        if self.fields_shown {
            for page in shown.clone().filter(|p| self.cache.shows_page(*p)) {
                if let Some(rects) = self.doc.form.widget_rects.get(page) {
                    self.fill_rects(painter, view, page, rects, theme.field);
                }
            }
        }
        if let Some(search) = &self.search {
            let (found, current) = search.highlights();
            let from = found.partition_point(|m| m.page < *shown.start());
            let matches = found[from..].iter().enumerate().take_while(|(_, m)| m.page <= *shown.end());
            for (i, m) in matches {
                let color = if current == Some(from + i) { theme.search_current } else { theme.search };
                self.fill_rects(painter, view, m.page, &m.rects, color);
            }
        }
        for annotation in self.side.annotations.iter().filter(|a| shown.contains(&a.page())) {
            self.draw_annotation(painter, view, annotation);
        }
        for page in shown.clone() {
            for (id, corner) in self.comment_icons(page) {
                if let Some(Annotation::Highlight { color, .. }) = self.side.annotations.iter().find(|a| a.id() == id) {
                    self.draw_note(painter, view, page, corner, *color);
                }
            }
        }
        if let Some(edited) = self.editing().filter(|a| shown.contains(&a.page())) {
            let outline = egui::Stroke::new(self.config.view.border.max(1.0), theme.ui_accent.egui());
            let rect = view.transform(&self.doc.layout, edited.page()).rect(self.annotation_bounds(edited)).expand(2.0);
            painter.rect_stroke(rect, 0.0, outline, egui::StrokeKind::Outside);
        }
        self.draw_note_texts(painter, view);
        self.draw_pdf_note_texts(painter, view);
        if let Some((page, points)) = &self.transient.stroke {
            let color = self.config.hotbar.colors[self.color.min(self.config.hotbar.colors.len() - 1)].rgb();
            self.draw_stroke(painter, view, *page, points, color, self.stroke_width);
        }
        if self.selection.is_some() {
            // The pages shown and the two ends of the selection, so that none is laid out again by the next.
            self.layouts.borrow_mut().keep_at_least(shown.end().saturating_sub(*shown.start()) + 3);
        }
        for run in self.selection_runs(|page| shown.contains(&page)) {
            if let Some(text) = self.doc.text[run.page].as_ref() {
                self.fill_rects(painter, view, run.page, &run.rects(text), theme.selection);
            }
        }
        if let Mode::Visual(state) = &self.mode
            && let (page, glyph) = state.caret
            && shown.contains(&page)
            && let Some(g) = self.doc.text.get(page).and_then(Option::as_ref).and_then(|t| t.glyph(glyph))
        {
            let kind = self.config.view.caret;
            let t = view.transform(&self.doc.layout, page);
            let (anchor, caret) = {
                let mut layouts = self.layouts.borrow_mut();
                (crate::select::key(&self.doc.text, &mut layouts, state.anchor), crate::select::key(&self.doc.text, &mut layouts, state.caret))
            };
            let points = caret_points(g.quad(), kind, caret >= anchor);
            painter.add(caret_shape(points, kind, theme.caret_color(kind).egui(), |p| t.point(p)));
        }
    }

    /// Whether the signature `id` is being replaced by the preview of a new one in its field.
    fn previewed_over(&self, id: u64) -> bool {
        matches!(&self.mode, Mode::Place(PlaceState { field: Some(FieldSign { old: Some(old), .. }), .. }) if *old == id)
    }

    /// Whether the typed text `id` is being retyped in the bar, whose preview stands in for it until Enter.
    fn retyped(&self, id: u64) -> bool {
        matches!(&self.mode, Mode::Bar(Bar { kind: BarKind::Entry(Entry { kind: EntryKind::Text, editing: Some(e), .. }), .. }) if *e == id)
    }

    fn draw_annotation(&self, painter: &Painter, view: &View, annotation: &Annotation) {
        match annotation {
            Annotation::Highlight { page, rects, color, style, .. } => {
                let t = view.transform(&self.doc.layout, *page);
                for r in rects {
                    let colour = Color32::from_rgb(color[0], color[1], color[2]);
                    if *style == HighlightStyle::Highlight {
                        painter.rect_filled(t.rect(*r), 0.0, translucent(*color, 110));
                    } else if let Some([from, to]) = highlight_line(*r, *style) {
                        // As thick as a twelfth of the box is high.
                        let width = ((r[3] - r[1]).abs() * t.scale / 12.0).max(1.0);
                        painter.line_segment([t.point(from), t.point(to)], Stroke::new(width, colour));
                    }
                }
            }
            Annotation::Stroke { page, points, color, width, .. } => self.draw_stroke(painter, view, *page, points, *color, *width),
            Annotation::Note { page, at, color, .. } => self.draw_note(painter, view, *page, self.note_corner(*page, *at), *color),
            Annotation::Text { id, .. } if self.retyped(*id) => {}
            Annotation::Text { id, page, at, size, text, lines, .. } => {
                // Broken again for the interface font in use now, from the stored start (which stays) to the page's edge; the stored
                // lines are those of the export's Helvetica, which the interface font may not match.
                // More lines than were stored move it up, as `text_origin` does, so they stay on the page.
                let page_size = self.doc.layout.page_sizes.get(*page);
                let wide = page_size.map_or(f32::MAX, |p| p[0] - at[0]);
                let measured = self.ctx.cumulative_pass_nr() != 0;
                let mut cache = self.wrap_cache.borrow_mut();
                let shown: Vec<&str> = if lines.is_empty() {
                    vec![text.as_str()]
                } else {
                    let wrap = || crate::store::wrap_lines(text, wide, |s| self.text_page_width(s, *size));
                    cache.lines(*id, text, *size, wide, measured, wrap).iter().map(String::as_str).collect()
                };
                let top = page_size.map_or(*at, |p| [at[0], crate::store::text_origin(*at, shown.len(), 0.0, *size, *p)[1]]);
                self.draw_text_lines(painter, view, *page, top, *size, &shown);
            }
            Annotation::Mark { page, at, size, mark, .. } => self.draw_mark(painter, view, *page, *at, *size, *mark),
            Annotation::Signature { id, .. } if self.previewed_over(*id) => {}
            Annotation::Signature { page, strokes, width, .. } => {
                let [r, g, b, _] = self.ink().to_array();
                for stroke in strokes {
                    self.draw_stroke(painter, view, *page, stroke, [r, g, b], *width);
                }
            }
        }
    }

    /// What is written on the page: dark on the paper of a page shown as it is, or the colour the
    /// theme gives text.
    fn ink(&self) -> Color32 {
        if self.recolor_on() { self.config.active_theme().page_text.egui() } else { Color32::BLACK }
    }

    /// The icon of a note or a comment, its box with its top left at `at`.
    fn draw_note(&self, painter: &Painter, view: &View, page: usize, at: [f32; 2], color: [u8; 3]) {
        let side = self.config.view.note_icon_size;
        let t = view.transform(&self.doc.layout, page);
        // Only what the export's icon inks: the clamp keeps this, not the whole box, on the page.
        let icon = t.rect(crate::store::note_ink(at, side));
        painter.rect_filled(icon, 0.0, Color32::from_rgb(color[0], color[1], color[2]));
        let line = Stroke::new(1.5 * view.zoom * side / NOTE_SIDE, Color32::from_black_alpha(150));
        for row in [0.3, 0.5, 0.7] {
            let y = icon.top() + icon.height() * row;
            painter.line_segment([pos2(icon.left() + icon.width() * 0.2, y), pos2(icon.right() - icon.width() * 0.2, y)], line);
        }
    }

    /// A note's text shows while the pointer is on it, and all of them with the note tool in hand.
    fn draw_note_texts(&self, painter: &Painter, view: &View) {
        let shown = view.visible_pages(&self.doc.layout);
        for annotation in self.side.annotations.iter().filter(|a| shown.contains(&a.page())) {
            let Annotation::Note { page, text, .. } = annotation else { continue };
            let icon = view.transform(&self.doc.layout, *page).rect(self.annotation_bounds(annotation));
            let pinned = self.transient.shown_own_note == Some(annotation.id());
            if pinned || self.tool == Some(Tool::Note) || self.hover.is_some_and(|p| icon.contains(p)) {
                self.draw_note_text(painter, view, icon, text);
            }
        }
        for page in shown.clone() {
            self.draw_comment_texts(painter, view, page);
        }
    }

    /// The comments of the highlights on `page`: shown beside the icon while the pointer is on the icon (which outlines its
    /// highlight) or on the highlight, once picked, and all of them with the note tool in hand.
    fn draw_comment_texts(&self, painter: &Painter, view: &View, page: usize) {
        let t = view.transform(&self.doc.layout, page);
        let accent = Stroke::new(self.config.view.border.max(1.0), self.config.active_theme().ui_accent.egui());
        let reading = matches!(self.tool, None | Some(Tool::Note));
        for (id, corner) in self.comment_icons(page) {
            let Some(Annotation::Highlight { rects, comment, .. }) = self.side.annotations.iter().find(|a| a.id() == id) else { continue };
            let icon = t.rect(crate::store::note_ink(corner, self.config.view.note_icon_size));
            let on_icon = self.hover.is_some_and(|p| icon.expand(ICON_REACH).contains(p));
            let on_text = reading && self.hover.is_some_and(|p| rects.iter().any(|r| t.rect(*r).contains(p)));
            if on_icon {
                for r in rects {
                    painter.rect_stroke(t.rect(*r), 0.0, accent, egui::StrokeKind::Outside);
                }
            }
            if on_icon || on_text || self.transient.shown_own_note == Some(id) || self.tool == Some(Tool::Note) {
                self.draw_note_text(painter, view, icon, comment);
            }
        }
    }

    /// The PDF's own notes show like the sticky notes: under the pointer (the topmost one only,
    /// and not while a tool is drawing), or once picked.
    fn draw_pdf_note_texts(&self, painter: &Painter, view: &View) {
        let shown = view.visible_pages(&self.doc.layout);
        let tooling = matches!(self.tool, Some(Tool::Draw | Tool::Erase | Tool::Note | Tool::Fill));
        let hovered = self
            .hover
            .filter(|_| !tooling)
            .and_then(|p| view.page_under(&self.doc.layout, p))
            .and_then(|(page, at)| crate::doc::note_at(&self.doc.notes, page, at));
        let picked = self.transient.shown_note.filter(|i| Some(*i) != hovered);
        for index in [picked, hovered].into_iter().flatten() {
            let Some(note) = self.doc.notes.get(index).filter(|n| shown.contains(&n.page)) else { continue };
            let icon = view.transform(&self.doc.layout, note.page).rect(note.rect);
            self.draw_note_text(painter, view, icon, &note.text());
        }
    }

    fn draw_note_text(&self, painter: &Painter, view: &View, icon: Rect, text: &str) {
        let theme = self.config.active_theme();
        let galley = painter.layout(text.to_owned(), FontId::proportional(self.config.font_size), theme.ui_text.egui(), NOTE_WIDTH);
        let size = galley.size() + Vec2::splat(12.0);
        let beside = Rect::from_min_size(icon.right_top() + vec2(6.0, 0.0), size);
        let area = if beside.right() > view.rect.right() { beside.translate(vec2(-(size.x + icon.width() + 12.0), 0.0)) } else { beside };
        let area = clamp_into(area, view.rect);
        painter.rect_filled(area, 0.0, theme.ui_background.egui());
        painter.rect_stroke(area, 0.0, Stroke::new(self.config.view.border, theme.ui_accent.egui()), egui::StrokeKind::Inside);
        painter.galley(area.min + Vec2::splat(6.0), galley, theme.ui_text.egui());
    }

    fn draw_mark(&self, painter: &Painter, view: &View, page: usize, at: [f32; 2], size: f32, mark: MarkKind) {
        let t = view.transform(&self.doc.layout, page);
        let [x0, y0, x1, y1] = mark_rect(mark, at, size);
        let (w, h) = (x1 - x0, y1 - y0);
        if mark == MarkKind::Dot {
            painter.circle_filled(t.point(at), w.min(h) * 0.3 * view.zoom, self.ink());
        }
        // The pen of the export, with its round ends and joins: a disc at each vertex. Drawn in a colour with no transparency, as
        // the discs and the lines overlap.
        let page_color = if self.recolor_on() { self.config.active_theme().page.egui() } else { Color32::WHITE };
        let ink = opaque_over(self.ink(), page_color);
        let width = crate::store::mark_pen(mark, size) * view.zoom;
        let pen = Stroke::new(width, ink);
        // The strokes come in a box with y going up, as in a PDF.
        for stroke in mark.fill_mark().strokes([0.0, 0.0, 1.0, 1.0]) {
            let points: Vec<Pos2> = stroke.iter().map(|p| t.point([x0 + p[0] as f32 * w, y1 - p[1] as f32 * h])).collect();
            for point in &points {
                painter.circle_filled(*point, width / 2.0, ink);
            }
            painter.add(Shape::line(points, pen));
        }
    }

    fn draw_stroke(&self, painter: &Painter, view: &View, page: usize, points: &[[f32; 2]], color: [u8; 3], width: f32) {
        let t = view.transform(&self.doc.layout, page);
        let line_width = width * view.zoom;
        let paint = Color32::from_rgb(color[0], color[1], color[2]);
        if let [point] = points {
            painter.circle_filled(t.point(*point), line_width / 2.0, paint);
            return;
        }
        painter.add(Shape::line(points.iter().map(|p| t.point(*p)).collect(), Stroke::new(line_width, paint)));
    }

    /// A small dot in the page margin at each portal's source, a ring at its target, and the outline of a boxed target.
    fn draw_portal_markers(&self, painter: &Painter, view: &View) {
        let shown = view.visible_pages(&self.doc.layout);
        let accent = self.config.active_theme().ui_accent.egui();
        for portal in &self.side.portals {
            // A portal's `y` is how far down the page as shown, as an anchor's is.
            if shown.contains(&portal.source.page) {
                let t = view.transform(&self.doc.layout, portal.source.page);
                painter.circle_filled(t.origin + vec2(6.0, portal.source.y) * t.scale, 3.0, accent);
            }
            if shown.contains(&portal.target.page) {
                let t = view.transform(&self.doc.layout, portal.target.page);
                painter.circle_stroke(t.origin + vec2(6.0, portal.target.y) * t.scale, 3.5, Stroke::new(1.5, accent));
                if let Some(rect) = portal.target_rect {
                    let outline = t.rect(rect);
                    painter.rect_stroke(outline, 0.0, Stroke::new(1.5, accent), egui::StrokeKind::Outside);
                }
            }
        }
    }

    /// How the labels of `shown` are drawn, whose targets are at `rects` on screen.
    fn label_style(&self, painter: &Painter, view: &View, purpose: Purpose, shown: &[&Target], rects: &[Rect]) -> LabelStyle {
        // Every character that can be drawn: those of the alphabet, and of the labels shown, in case the alphabet changed since.
        let mut chars = label_chars(purpose, &self.config.hints.alphabet);
        chars.extend(shown.iter().flat_map(|t| t.label.chars()));
        chars.sort_unstable();
        chars.dedup();
        let font = FontId::monospace(self.label_font_size(painter, view, shown, rects, &chars));
        let m_size = painter.layout_no_wrap("m".to_owned(), font.clone(), Color32::WHITE).size();
        // Measured at the drawn size, so that cells and boxes fit the ink of every key.
        let inks = char_inks(painter, &font, &chars);
        let measured_inks = inks.values().copied().collect();
        LabelStyle { font, m_size, inks, measured_inks }
    }

    /// The point of the page under the centre of the label of a grid cell, as the whole label is drawn before any of it is typed.
    pub fn label_centre(&self, ctx: &egui::Context, target: &Target) -> [f32; 2] {
        let t = self.view.transform(&self.doc.layout, target.page);
        let (purpose, shown): (Purpose, Vec<&Target>) = match &self.mode {
            Mode::Hint(state) => (state.purpose, state.targets.iter().collect()),
            _ => (Purpose::Block, vec![target]),
        };
        let rects: Vec<Rect> = shown.iter().map(|s| self.view.transform(&self.doc.layout, s.page).rect(s.rect)).collect();
        let painter = ctx.layer_painter(egui::LayerId::background());
        let layout = self.label_style(&painter, &self.view, purpose, &shown, &rects).place(&target.label, 0);
        crate::hint::label_centre(&t, target.rect, vec2(layout.cells.box_width, layout.height))
    }

    /// The size of every label, fitted to how close together the targets are on screen.
    fn label_font_size(&self, painter: &Painter, view: &View, shown: &[&Target], rects: &[Rect], chars: &[char]) -> f32 {
        // Measured at the configured size, as the size of a character for each point of the font.
        let size = self.config.hints.font_size;
        let font = FontId::monospace(size);
        let probe = painter.layout_no_wrap("m".to_owned(), font.clone(), Color32::WHITE).size() / size;
        let ink = ink_extent(&char_inks(painter, &font, chars).values().copied().collect::<Vec<_>>());
        let char_width = ink.as_ref().map_or(probe.x, |ink| ink.width / size);
        // The box is the row or the ink of every key, whichever is taller, as `draw_hints` draws it.
        let row_height = ink.as_ref().map_or(probe.y, |ink| probe.y.max((ink.bottom - ink.top) / size));
        let metrics = Metrics { char_width, row_height };
        let longest = shown.iter().map(|t| t.label.chars().count()).max().unwrap_or(0);
        let rects: Vec<[f32; 4]> = rects.iter().map(|r| [r.left(), r.top(), r.right(), r.bottom()]).collect();
        fitted_size(view.zoom, &self.config.hints, &rects, longest, metrics)
    }

    fn draw_hints(&self, painter: &Painter, view: &View, state: &HintState) {
        let theme = self.config.active_theme();
        let left = |target: &&Target| target.label.starts_with(state.typed.as_str());
        let shown: Vec<&Target> = state.targets.iter().filter(left).collect();
        let rects: Vec<Rect> = shown.iter().map(|t| view.transform(&self.doc.layout, t.page).rect(t.rect)).collect();
        let style = self.label_style(painter, view, state.purpose, &shown, &rects);
        if let Some((page, first, last)) = state.start
            && let Some(text) = self.doc.text.get(page).and_then(|t| t.as_ref())
        {
            self.fill_rects(painter, view, page, &text.line_rects(first..last + 1), theme.selection);
        }
        // The links still in the running are covered whole, under every label.
        if state.purpose == Purpose::Link {
            for target in &shown {
                self.fill_rects(painter, view, target.page, &[target.rect], theme.hint_link);
            }
        }
        let mut previous = None;
        for (i, target) in shown.iter().enumerate() {
            // A number typed in full that waits for Enter has nothing left to show but its link.
            let (next, later) = next_and_later(&target.label[state.typed.len()..]);
            if next.is_empty() {
                continue;
            }
            let (back1, text1) = (theme.hint_key1.background, theme.hint_key1.text);
            let (back2, text2) = (theme.hint_key2.background, theme.hint_key2.text);
            let keys: Vec<(char, Color)> = next.chars().map(|c| (c, text1)).chain(later.chars().map(|c| (c, text2))).collect();
            let layout = style.place(&target.label, state.typed.len());
            let (cells, height) = (layout.cells, layout.height);
            // The label stays upright at the corner of the target that is top left on screen.
            // Cells never overlap, so they are not moved.
            let before = if target.kind == TargetKind::Cell { None } else { previous };
            let box_rect =
                clear_of(before, Rect::from_min_size(rects[i].min, vec2(cells.box_width, height)), next_on_line(rects[i], rects.get(i + 1)));
            // The next key is the first cell; the keys after it share the second background.
            let meet = box_rect.left() + cells.cell_x(next.chars().count());
            let (first, rest) = box_rect.split_left_right_at_x(meet);
            painter.rect_filled(first, 0.0, back1.egui());
            painter.rect_filled(rest, 0.0, back2.egui());
            // A key without ink is not drawn.
            if let Some(drop) = layout.drop {
                for ((key, color), x) in keys.iter().zip(&layout.xs) {
                    if let Some(x) = x {
                        let galley = painter.layout_no_wrap(key.to_string(), style.font.clone(), color.egui());
                        painter.galley(box_rect.min + vec2(*x, drop), galley, color.egui());
                    }
                }
            }
            previous = Some(box_rect);
        }
    }

    // The portal window.

    /// Shows the target of the portal nearest the view in a window of its own.
    pub fn portal_viewport(&mut self, ctx: &egui::Context) {
        if !self.portal_window || self.blank {
            return;
        }
        let portal = self.closest_portal().map(|(p, end)| (p.clone(), end));
        let builder = ViewportBuilder::default()
            .with_title("yavcpdf portal")
            .with_app_id("yavcpdf-portal")
            .with_inner_size([self.config.portal.width, self.config.portal.height])
            .with_decorations(self.config.view.decorations);
        ctx.show_viewport_immediate(ViewportId::from_hash_of("portal"), builder, |ui, _| {
            self.portal_ui(ui, portal.as_ref().map(|(p, end)| (p, *end)))
        });
    }

    fn portal_ui(&mut self, ui: &mut egui::Ui, portal: Option<(&Portal, End)>) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) {
            self.portal_window = false;
            // The release of a key held here is lost with the window.
            self.block_glide.clear();
            return;
        }
        let area = ctx.content_rect();
        let theme = self.config.active_theme();
        let (background, accent, text) = (theme.background.egui(), theme.ui_accent.egui(), theme.ui_text.egui());
        ui.painter().rect_filled(area, 0.0, background);
        let painter = ui.painter().with_clip_rect(area);
        let events = ctx.input(|i| i.events.clone());
        match portal {
            Some((portal, near)) => self.draw_portal(&painter, &ctx, area, portal, near),
            None => {
                let message = if self.side.portals.is_empty() { "no portals yet" } else { "no portal here" };
                painter.text(area.center(), Align2::CENTER_CENTER, message, FontId::proportional(14.0), text);
            }
        }
        // It often has no title bar and the same colours as the window behind it.
        painter.rect_stroke(area, 0.0, Stroke::new(self.config.view.border, accent), egui::StrokeKind::Inside);
        // Keys typed here work as in the main window.
        self.keys(&ctx, &events);
        if !events.is_empty() {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    }

    /// The end of the portal opposite `near`, the end of it that is near the view, at `view.jump_position` of the window (a box in its middle).
    fn draw_portal(&mut self, painter: &Painter, ctx: &egui::Context, area: Rect, portal: &Portal, near: End) {
        let layout = &self.doc.layout;
        let (end, at, rect) = match near {
            End::Source => (End::Target, portal.target, portal.target_rect),
            End::Target => (End::Source, portal.source, None),
        };
        if layout.len() == 0 {
            return;
        }
        let page = at.page.min(layout.len().saturating_sub(1));
        // A box shows whole in the middle; a point shows the page across the window.
        let shown_box = rect.filter(|_| at.page == page).map(|r| layout.shown_rect(page, r));
        // The middle of the window: that of the box as shown now, or else the point.
        let centre = match rect.filter(|_| shown_box.is_some()) {
            Some(r) => layout.rect_anchor(page, r),
            None => at,
        };
        let zoom = match shown_box {
            Some([x0, y0, x1, y1]) => {
                let (min, max) = (self.config.view.min_zoom, self.config.view.max_zoom);
                fit_rect_zoom([x1 - x0, y1 - y0], [area.width(), area.height()], PORTAL_BOX_MARGIN).clamp(min, max)
            }
            None => area.width() / layout.sizes[page][0],
        };
        // A box in the middle; a point at `view.jump_position`, as the overview shows its place.
        let percent = if shown_box.is_some() { 50.0 } else { self.config.view.jump_position };
        let home = view_top(layout.tops[page] + centre.y, percent, area.height() / zoom);
        let mut view = View { x: 0.0, y: home, zoom, rect: area, zoom_hold: None };
        view.clamp(layout);
        view.x = if shown_box.is_some() { centre.x } else { layout.lefts[page] + layout.sizes[page][0] / 2.0 };
        let shown = layout.page_near(view.y.max(0.0) + area.height() / zoom / 2.0, view.x, area.width() / zoom);
        let ppp = ctx.pixels_per_point();
        for visible in view.visible_pages(&self.doc.layout) {
            self.draw_page(painter, &view, visible, ppp, zoom);
        }
        self.draw_marks(painter, &view);
        if let Some(rect) = shown_box.and(rect) {
            let outline = view.transform(&self.doc.layout, page).rect(rect);
            painter.rect_stroke(
                outline,
                0.0,
                Stroke::new(self.config.view.border, self.config.active_theme().ui_accent.egui()),
                egui::StrokeKind::Outside,
            );
        }
        // Which end the window shows, with its page.
        let label = match end {
            End::Target => format!("to p. {}", at.page + 1),
            End::Source => format!("back: from p. {}", at.page + 1),
        };
        painter.text(area.left_top() + vec2(6.0, 4.0), Align2::LEFT_TOP, label, FontId::monospace(11.0), self.config.active_theme().ui_accent.egui());
        painter.text(
            area.right_bottom() - vec2(6.0, 4.0),
            Align2::RIGHT_BOTTOM,
            format!("{}", shown + 1),
            FontId::monospace(11.0),
            self.config.active_theme().ui_accent.egui(),
        );
    }
}

/// Room left around a box that the portal window shows, in interface points.
const PORTAL_BOX_MARGIN: f32 = 24.0;

/// The box of a text item with its top left at `top` and its size in page points.
fn text_preview_rect(top: [f32; 2], size: [f32; 2]) -> [f32; 4] {
    [top[0], top[1], top[0] + size[0], top[1] + size[1]]
}

/// The box of text not typed yet whose first character will appear at `top`: it starts there, so the caret is where the character
/// lands, and is cut at the page's right edge (`page_width`); `top` is kept far enough inside for a wide character, `glyph` wide, to fit.
fn empty_text_box(top: [f32; 2], size: f32, glyph: f32, page_width: f32) -> [f32; 4] {
    let left = top[0].min(page_width - glyph).max(0.0);
    text_preview_rect([left, top[1]], [(size * 4.0).min(page_width - left), size])
}

/// A text caret: a vertical line along the box's height, `inset` in from its left edge.
fn caret_segment(rect: [f32; 4], inset: f32) -> [[f32; 2]; 2] {
    [[rect[0] + inset, rect[1]], [rect[0] + inset, rect[3]]]
}

/// The ink of a galley as [left, top, right, bottom] from its origin; empty (right not past left) without any.
fn ink_bounds(galley: &Galley) -> [f32; 4] {
    let b = galley.mesh_bounds;
    if b.is_positive() { [b.left(), b.top(), b.right(), b.bottom()] } else { [0.0; 4] }
}

/// The font of the labels on screen and the ink of its characters, which a label's box is made to fit.
struct LabelStyle {
    font: FontId,
    /// The size of "m".
    m_size: Vec2,
    inks: HashMap<char, [f32; 4]>,
    measured_inks: Vec<[f32; 4]>,
}

impl LabelStyle {
    /// Where the keys of `label` after its first `typed` bytes are drawn in its box.
    fn place(&self, label: &str, typed: usize) -> LabelLayout {
        place_label(&self.inks, &self.measured_inks, self.m_size, label, typed)
    }
}

/// Where the keys of `label` after its first `typed` bytes are drawn in its box, from the ink of each character in `inks` and every
/// character measured in `measured_inks`; `m_size` is the size of "m" in the label font.
fn place_label(inks: &HashMap<char, [f32; 4]>, measured_inks: &[[f32; 4]], m_size: Vec2, label: &str, typed: usize) -> LabelLayout {
    let ink = |c: char| inks.get(&c).copied().unwrap_or([0.0; 4]);
    let label_inks: Vec<[f32; 4]> = label[typed..].chars().map(ink).collect();
    let whole_inks: Vec<[f32; 4]> = label.chars().map(ink).collect();
    label_layout(measured_inks, m_size.y, &label_inks, &whole_inks, PAD, m_size.x)
}

/// The ink of each of `chars` in `font`, leaving out those without any.
fn char_inks(painter: &Painter, font: &FontId, chars: &[char]) -> HashMap<char, [f32; 4]> {
    let inks = chars.iter().map(|&c| (c, ink_bounds(&painter.layout_no_wrap(c.to_string(), font.clone(), Color32::WHITE))));
    inks.filter(|(_, ink)| ink[2] > ink[0]).collect()
}

/// The two page points of the line an underline or strike-through draws over the rectangle `r`; none for a plain highlight.
/// Page y grows downwards, so the foot of the text is the larger y.
fn highlight_line(r: [f32; 4], style: HighlightStyle) -> Option<[[f32; 2]; 2]> {
    let (top, bottom) = (r[1].min(r[3]), r[1].max(r[3]));
    let y = match style {
        HighlightStyle::Highlight => return None,
        HighlightStyle::Underline => bottom - 0.12 * (bottom - top),
        HighlightStyle::StrikeOut => (top + bottom) / 2.0,
    };
    Some([[r[0], y], [r[2], y]])
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_underline_is_nearer_the_foot_than_a_strike_and_both_span_the_width() {
        use super::{HighlightStyle, highlight_line};
        let r = [10.0, 20.0, 50.0, 32.0];
        let under = highlight_line(r, HighlightStyle::Underline).unwrap();
        let strike = highlight_line(r, HighlightStyle::StrikeOut).unwrap();
        assert!(under[0][1] > strike[0][1] && under[0][1] < r[3]);
        for line in [under, strike] {
            assert_eq!((line[0][0], line[1][0]), (r[0], r[2]));
            assert_eq!(line[0][1], line[1][1]);
        }
        assert!(highlight_line(r, HighlightStyle::Highlight).is_none());
    }

    #[test]
    fn the_empty_text_box_starts_where_the_first_character_appears_and_stays_on_the_page() {
        let (page, size) = (612.0, 12.0);
        let rect = super::empty_text_box([600.0, 50.0], size, 9.0, page);
        assert!(rect[0] <= 600.0 && rect[0] > 600.0 - size && rect[0] + 9.0 <= page, "the caret jumps from where the first character is drawn");
        assert!(rect[2] <= page);
        assert_eq!(super::empty_text_box([100.0, 50.0], size, 9.0, page)[0], 100.0);
    }

    #[test]
    fn text_preview_rect_and_caret_stay_inside() {
        let rect = super::text_preview_rect([10.0, 20.0], [40.0, 12.0]);
        assert_eq!(rect, [10.0, 20.0, 50.0, 32.0]);
        let [from, to] = super::caret_segment(rect, 1.0);
        assert_eq!([from, to], [[11.0, 20.0], [11.0, 32.0]]);
    }

    #[test]
    fn the_caret_bar_lies_across_the_writing_direction_and_trails_the_glyph() {
        use super::CaretPoints::Bar;
        use crate::config::CaretType;
        let quad = [[0.0, 0.0], [4.0, 0.0], [4.0, 9.0], [0.0, 9.0]];
        let (Bar([a1, a2]), Bar([b1, b2])) = (super::caret_points(quad, CaretType::Bar, true), super::caret_points(quad, CaretType::Bar, false))
        else {
            panic!("a bar is two points");
        };
        assert_eq!(a1[0], a2[0]);
        assert_ne!(a1[1], a2[1]);
        assert_eq!(b1[0], b2[0]);
        assert_ne!(b1[1], b2[1]);
        assert!(a1[0] > b1[0]);
    }

    #[test]
    fn a_block_or_outline_on_a_glyph_without_area_falls_back_to_the_bar() {
        use super::CaretPoints::{Bar, Quad};
        use crate::config::CaretType;
        let flat = [[1.0, 0.0], [1.0, 0.0], [1.0, 9.0], [1.0, 9.0]];
        let solid = [[0.0, 0.0], [4.0, 0.0], [4.0, 9.0], [0.0, 9.0]];
        for kind in [CaretType::Block, CaretType::Outline] {
            assert!(matches!(super::caret_points(flat, kind, true), Bar(_)));
            assert!(matches!(super::caret_points(solid, kind, true), Quad(_)));
        }
    }

    use super::{clamp_into, clear_of, next_on_line};
    use egui::{Rect, pos2, vec2};

    #[test]
    fn a_popup_is_kept_inside_the_view() {
        let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0));
        let popup = |x, y| Rect::from_min_size(pos2(x, y), vec2(30.0, 20.0));
        assert_eq!(clamp_into(popup(10.0, 10.0), view), popup(10.0, 10.0));
        assert_eq!(clamp_into(popup(90.0, 95.0), view), popup(70.0, 80.0));
        assert_eq!(clamp_into(popup(-20.0, -5.0), view), popup(0.0, 0.0));
    }

    fn label(x: f32, y: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(14.0, 10.0))
    }

    #[test]
    fn text_sizes_are_few_and_bounded() {
        let sizes: std::collections::BTreeSet<u32> = (1..=2000).map(|i| (super::text_pixels(i as f32 * 0.05) * 100.0) as u32).collect();
        // 2000 sizes between 0.05 and 100 px come to far fewer distinct fonts.
        assert!(sizes.len() < 200, "{} sizes", sizes.len());
        assert!(super::text_pixels(13.4) <= 13.4 && super::text_pixels(13.4) > 12.0);
        assert!(super::text_pixels(101.0) <= 101.0 && super::text_pixels(101.0) > 90.0);
        assert!(super::text_pixels(9000.0) <= 9000.0 && super::text_pixels(9000.0) > 8900.0, "large text keeps its size");
    }

    #[test]
    fn text_too_small_to_show_is_not_drawn_and_large_text_loses_little() {
        assert_eq!(super::text_pixels(0.001), 0.0);
        assert_eq!(super::text_pixels(0.2), super::text_pixels(0.05));
        for i in 480..5000 {
            let wanted = i as f32 * 0.1;
            let drawn = super::text_pixels(wanted);
            assert!(drawn <= wanted && drawn >= wanted * 0.9, "{wanted} drawn at {drawn}");
        }
    }

    #[test]
    fn translucent_ink_becomes_opaque_between_the_ink_and_the_page() {
        let ink = egui::Color32::from_rgba_unmultiplied(0, 0, 0, 128);
        let shown = super::opaque_over(ink, egui::Color32::WHITE);
        assert_eq!(shown.a(), 255);
        assert!(shown.r() > 0 && shown.r() < 255);
        assert_eq!(super::opaque_over(egui::Color32::BLACK, egui::Color32::WHITE), egui::Color32::BLACK);
    }

    #[test]
    fn wrapped_lines_are_kept_until_the_text_or_the_width_changes() {
        let mut cache = super::WrapCache::default();
        let calls = std::cell::Cell::new(0);
        let ask = |cache: &mut super::WrapCache, text: &str, wide: f32| {
            cache.lines(1, text, 12.0, wide, true, || {
                calls.set(calls.get() + 1);
                vec![text.to_owned()]
            });
        };
        ask(&mut cache, "a b", 50.0);
        ask(&mut cache, "a b", 50.0);
        assert_eq!(calls.get(), 1);
        ask(&mut cache, "a b", 40.0);
        ask(&mut cache, "a b c", 40.0);
        assert_eq!(calls.get(), 3);
        cache.clear();
        ask(&mut cache, "a b c", 40.0);
        assert_eq!(calls.get(), 4);
    }

    #[test]
    fn typed_text_is_never_drawn_larger_than_its_size() {
        for size in [1.0, 6.0, 9.0, 12.0, 13.0, 24.0] {
            for zoom in [0.05, 0.1, 0.25, 0.33, 0.5, 0.77, 1.0, 1.3, 1.9, 2.5, 4.0, 8.0, 16.0, 40.0] {
                let wanted: f32 = size * zoom;
                let drawn = super::text_pixels(wanted);
                assert!(drawn <= wanted, "{size} at {zoom} drawn at {drawn}");
            }
        }
    }

    #[test]
    fn a_label_moves_out_of_the_one_before_it() {
        let moved = clear_of(Some(label(100.0, 50.0)), label(105.0, 50.0), None);
        assert_eq!(moved.left(), 115.0);
        assert_eq!(moved.width(), 14.0);
    }

    #[test]
    fn labels_with_room_stay_where_they_are() {
        assert_eq!(clear_of(None, label(5.0, 5.0), None), label(5.0, 5.0));
        // The one before in reading order is to the right on screen (a page turned 180 degrees).
        assert_eq!(clear_of(Some(label(108.0, 50.0)), label(105.0, 50.0), None), label(105.0, 50.0));
        assert_eq!(clear_of(Some(label(0.0, 50.0)), label(40.0, 50.0), None), label(40.0, 50.0));
    }

    #[test]
    fn a_crowded_label_moves_no_further_than_the_next_word() {
        // The previous label ends at 114 and this word starts at 105, but the next word is at 120.
        let moved = clear_of(Some(label(100.0, 50.0)), label(105.0, 50.0), Some(120.0));
        assert_eq!(moved.left(), 105.0);
        let moved = clear_of(Some(label(100.0, 50.0)), label(105.0, 50.0), Some(140.0));
        assert_eq!(moved.left(), 115.0);
        let moved = clear_of(Some(label(100.0, 50.0)), label(105.0, 50.0), Some(125.0));
        assert_eq!(moved.left(), 110.0);
    }

    #[test]
    fn only_a_word_further_along_the_same_line_is_next() {
        let word = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), vec2(10.0, 10.0));
        assert_eq!(next_on_line(word(0.0, 0.0), Some(&word(20.0, 1.0))), Some(20.0));
        assert_eq!(next_on_line(word(50.0, 0.0), Some(&word(0.0, 12.0))), None);
        assert_eq!(next_on_line(word(0.0, 0.0), None), None);
    }

    #[test]
    fn the_next_line_starts_again_at_its_word() {
        assert_eq!(clear_of(Some(label(300.0, 50.0)), label(20.0, 70.0), Some(60.0)), label(20.0, 70.0));
    }
    #[test]
    fn a_tile_lands_where_the_turned_page_puts_it() {
        // A raster of 1000 x 2000 pixels with a tile of 100 x 50 at (10, 20), at 0.5 points a pixel.
        let size = [1000.0, 2000.0];
        let tile = [10.0, 20.0, 100.0, 50.0];
        let origin = pos2(5.0, 7.0);
        let at = |rotation| {
            let r = super::pixel_rect(rotation, size, origin, 0.5, tile);
            [r.min.x, r.min.y, r.max.x, r.max.y]
        };
        assert_eq!(at(0), [10.0, 17.0, 60.0, 42.0]);
        assert_eq!(at(90), [5.0 + 0.5 * (2000.0 - 70.0), 7.0 + 5.0, 5.0 + 0.5 * (2000.0 - 20.0), 7.0 + 55.0]);
        assert_eq!(at(180), [5.0 + 0.5 * 890.0, 7.0 + 0.5 * 1930.0, 5.0 + 0.5 * 990.0, 7.0 + 0.5 * 1980.0]);
        assert_eq!(at(270), [5.0 + 0.5 * 20.0, 7.0 + 0.5 * 890.0, 5.0 + 0.5 * 70.0, 7.0 + 0.5 * 990.0]);
    }

    #[test]
    fn prop_tiles_cover_the_turned_page_without_gaps_or_overlaps() {
        for rotation in [0u16, 90, 180, 270] {
            for (pw, ph) in [(1000u32, 1700u32), (333, 77), (1, 50), (512, 512), (1025, 513)] {
                for side in [64u32, 100, 512, 1024] {
                    let pixels = [pw as f32, ph as f32];
                    let origin = pos2(13.0, -7.0);
                    let unit = 1.0;
                    let (tw, th) = if rotation % 180 == 0 { (pw, ph) } else { (ph, pw) };
                    // Count coverage on the shown pixel grid.
                    let mut hits = vec![0u8; (tw * th) as usize];
                    for y in (0..ph).step_by(side as usize) {
                        for x in (0..pw).step_by(side as usize) {
                            let (w, h) = (side.min(pw - x), side.min(ph - y));
                            let r = super::pixel_rect(rotation, pixels, origin, unit, [x as f32, y as f32, w as f32, h as f32]);
                            assert!(r.min.x >= origin.x - 1e-3 && r.max.x <= origin.x + tw as f32 + 1e-3, "{rotation} out of bounds");
                            assert!(r.min.y >= origin.y - 1e-3 && r.max.y <= origin.y + th as f32 + 1e-3, "{rotation} out of bounds");
                            let (x0, y0) = ((r.min.x - origin.x).round() as u32, (r.min.y - origin.y).round() as u32);
                            let (x1, y1) = ((r.max.x - origin.x).round() as u32, (r.max.y - origin.y).round() as u32);
                            assert_eq!((x1 - x0, y1 - y0), if rotation % 180 == 0 { (w, h) } else { (h, w) });
                            for yy in y0..y1 {
                                for xx in x0..x1 {
                                    hits[(yy * tw + xx) as usize] += 1;
                                }
                            }
                        }
                    }
                    assert!(hits.iter().all(|&n| n == 1), "{rotation} {pw}x{ph} side {side}: gaps or overlaps");
                }
            }
        }
    }

    /// The ink of each key of `label` drawn after its first `typed` bytes, where `layout` puts it in the box.
    fn drawn_inks(painter: &egui::Painter, font: &egui::FontId, label: &str, typed: usize, layout: &super::LabelLayout) -> Vec<Rect> {
        let drop = layout.drop.expect("the label has ink");
        let galley = |c: char| painter.layout_no_wrap(c.to_string(), font.clone(), egui::Color32::WHITE);
        let xs = layout.xs.iter().map(|x| x.expect("every key has ink"));
        label[typed..].chars().zip(xs).map(|(c, x)| galley(c).mesh_bounds.translate(vec2(x, drop))).collect()
    }

    #[test]
    fn real_glyphs_are_centred_in_their_box_and_stay_put_while_typing() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter();
            // Proportional, so that keys differ in width and in their space either side.
            let font = egui::FontId::proportional(20.0);
            let inks = super::char_inks(painter, &font, &"afgijl".chars().collect::<Vec<_>>());
            let measured: Vec<[f32; 4]> = inks.values().copied().collect();
            let m = painter.layout_no_wrap("m".to_owned(), font.clone(), egui::Color32::WHITE).size();
            for label in ["ia", "fg", "jl", "aa", "ff", "lig"] {
                let whole = super::place_label(&inks, &measured, m, label, 0);
                for typed in 0..label.len() {
                    let layout = super::place_label(&inks, &measured, m, label, typed);
                    assert_eq!(layout.drop, whole.drop, "{label} moved after typing {typed} keys");
                    let drawn = drawn_inks(painter, &font, label, typed, &layout);
                    for (i, ink) in drawn.iter().enumerate() {
                        let (left, right) = (layout.cells.cell_x(i), layout.cells.cell_x(i + 1));
                        assert!(ink.left() >= left && ink.right() <= right, "{label}: key {i} leaves its cell");
                        assert!(((ink.left() - left) - (right - ink.right())).abs() < 0.01, "{label}: key {i} is not centred across");
                        assert!(ink.top() >= 0.0 && ink.bottom() <= layout.height, "{label}: key {i} leaves the box");
                    }
                    if typed == 0 {
                        let top = drawn.iter().map(|r| r.top()).fold(f32::MAX, f32::min);
                        let bottom = drawn.iter().map(|r| r.bottom()).fold(f32::MIN, f32::max);
                        assert!((top - (layout.height - bottom)).abs() < 0.01, "{label} is not centred up and down");
                    }
                }
            }
        });
        // Nothing draws the font atlas here.
        output.textures_delta.clear();
    }
}
