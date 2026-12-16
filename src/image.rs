//! An image of a box of a page for the clipboard: the pixels of the box to render, those pixels turned as the page is shown, and
//! which request a rendered image answers.

use std::sync::Arc;
use std::time::Duration;

use egui::ColorImage;
use pdfcraft_render::{RenderConfig, RenderPool, RenderRequest, Tile, device_pixels};

use crate::app::Selection;

/// How long a press of the key waits for the render before leaving it to the frames. Renders of a box take tens of milliseconds and
/// the clipboard takes an image only in the frame of the key press (the window system's token for the copy goes stale after a few
/// seconds), so a short wait nearly always lets the copy happen in that frame, and a longer one would feel like a hang.
pub const IMAGE_WAIT: Duration = Duration::from_secs(1);

/// How long the wait sleeps between looks at the render.
pub const IMAGE_POLL: Duration = Duration::from_millis(3);

/// The most pixels an image has: more is not taken by the clipboard.
const MAX_PIXELS: u64 = 8_000_000;

/// The most pixels on a side: the renderer's limit for the region it is asked for (the clipboard's own limit is 8192).
const MAX_SIDE: u32 = 4096;

/// A box with a side under this many points is too thin for an image.
const MIN_BOX: f32 = 2.0;

/// How far, in points, the box round a selection reaches past its glyphs: over the anti-aliasing and the overhang of italic glyphs,
/// and a small share of the height of a line of text.
const MARGIN: f32 = 2.0;

/// What a box is rendered as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// The region to render, in device pixels of the unturned page at `scale`.
    pub tile: [u32; 4],
    /// Device pixels per point.
    pub scale: f32,
    /// Whether the scale had to be lowered from the one asked for, to keep the image within the limits.
    pub lowered: bool,
}

impl Plan {
    /// The resolution really used, in dots per inch.
    pub fn dpi(&self) -> u32 {
        (self.scale * 72.0).round() as u32
    }
}

/// The region of the page's raster that covers `rect` (in points, on a page of `size`) at `scale`: rounded outwards.
fn tile_at(size: [f32; 2], rect: [f32; 4], scale: f32) -> [u32; 4] {
    let span = |lo: f32, hi: f32, page: f32| {
        let full = device_pixels(page, scale);
        let from = ((lo * scale).floor().max(0.0) as u32).min(full - 1);
        let to = ((hi * scale).ceil().max(0.0) as u32).clamp(from + 1, full);
        (from, to - from)
    };
    let (x, w) = span(rect[0], rect[2], size[0]);
    let (y, h) = span(rect[1], rect[3], size[1]);
    [x, y, w, h]
}

fn within_limits(tile: [u32; 4]) -> bool {
    tile[2] <= MAX_SIDE && tile[3] <= MAX_SIDE && u64::from(tile[2]) * u64::from(tile[3]) <= MAX_PIXELS
}

/// How to render `rect` (`[x0, y0, x1, y1]` in points, brought onto the page of `size`) at `dpi`: at that resolution, or the highest
/// that keeps the image within the limits. An error says why a box has no image.
pub fn plan(size: [f32; 2], rect: [f32; 4], dpi: f32) -> Result<Plan, &'static str> {
    let rect = [rect[0].max(0.0), rect[1].max(0.0), rect[2].min(size[0]), rect[3].min(size[1])];
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if !(w >= MIN_BOX && h >= MIN_BOX) {
        return Err("the box is too small for an image");
    }
    let wanted = dpi / 72.0;
    // The outward rounding adds up to two pixels to a side, so what this starts from may need a few steps down.
    let mut scale = wanted.min((MAX_SIDE - 2) as f32 / w.max(h)).min((MAX_PIXELS as f32 / (w * h)).sqrt());
    for _ in 0..200 {
        let tile = tile_at(size, rect, scale);
        if within_limits(tile) {
            return Ok(Plan { tile, scale, lowered: scale < wanted * 0.999 });
        }
        scale *= 0.99;
    }
    Err("the box is too large for an image")
}

/// `pixels` of `size` turned clockwise by `rotation` (0, 90, 180 or 270), as a page turned that much is shown, with the new size.
/// Anything else, or pixels that are not `size`, comes back as they are.
pub fn turn<T: Copy>(pixels: &[T], size: [usize; 2], rotation: u16) -> (Vec<T>, [usize; 2]) {
    let [w, h] = size;
    if pixels.is_empty() || pixels.len() != w.saturating_mul(h) || !matches!(rotation, 90 | 180 | 270) {
        return (pixels.to_vec(), size);
    }
    let turned = if rotation == 180 { size } else { [h, w] };
    let mut out = pixels.to_vec();
    for y in 0..h {
        for x in 0..w {
            let (tx, ty) = match rotation {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            out[ty * turned[0] + tx] = pixels[y * w + x];
        }
    }
    (out, turned)
}

/// The image for the clipboard from the rendered pixels (one word each, premultiplied, in R, G, B, A memory order) of `size`.
pub fn color_image(words: Vec<u32>, size: [usize; 2], rotation: u16) -> Result<ColorImage, String> {
    if size[0] == 0 || size[1] == 0 || words.len() != size[0].saturating_mul(size[1]) {
        return Err("it came out empty".to_owned());
    }
    let (words, size) = turn(&words, size, rotation);
    Ok(ColorImage::from_rgba_premultiplied(size, bytemuck::cast_slice(&words)))
}

/// What an image is of: the box of a region, or what a selection covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Region { page: usize, rect: [f32; 4] },
    Selection(Selection),
}

/// What identifies an image: the same key renders the same image.
#[derive(Clone, Debug)]
pub struct Key {
    pub page: usize,
    pub tile: [u32; 4],
    pub scale: f32,
    pub rotation: u16,
    /// The bytes the page is rendered from: a document opened again, or its form filled in again, has others.
    pub bytes: Arc<Vec<u8>>,
}

impl Key {
    pub fn same(&self, other: &Key) -> bool {
        (self.page, self.tile, self.scale.to_bits(), self.rotation) == (other.page, other.tile, other.scale.to_bits(), other.rotation)
            && Arc::ptr_eq(&self.bytes, &other.bytes)
    }
}

/// What a press of the key does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The image is rendered: copy it.
    Copy,
    /// It is being rendered, from an earlier press: look once, and do not wait, as the key may be pressed again at once.
    Wait,
    /// Render it, dropping what was rendered or is being rendered for something else.
    Start,
}

impl Next {
    /// Whether to wait a moment for the render: only for one just started.
    pub fn waits(self) -> bool {
        self == Next::Start
    }
}

/// What to do for `wanted`, with the image `ready` and the render `pending` there are.
pub fn next(ready: Option<&Key>, pending: Option<&Key>, wanted: &Key) -> Next {
    if ready.is_some_and(|k| k.same(wanted)) {
        Next::Copy
    } else if pending.is_some_and(|k| k.same(wanted)) {
        Next::Wait
    } else {
        Next::Start
    }
}

/// A render of an image in progress, on a pool of its own that ends with it.
pub struct Job {
    pool: RenderPool,
    pub key: Key,
    pub source: Source,
    pub plan: Plan,
}

impl Job {
    /// Starts rendering `plan` of `page` from `bytes`, in the document's own colours whatever the theme.
    pub fn start(bytes: Arc<Vec<u8>>, password: Option<&str>, page: usize, plan: Plan, rotation: u16, source: Source) -> Self {
        let config = RenderConfig { password: password.map(Arc::from), ..Default::default() };
        let pool = RenderPool::new(bytes.clone(), 1, config);
        let [x, y, w, h] = plan.tile;
        pool.set_queue(vec![RenderRequest { page, tile: Some(Tile { x, y, w, h }), scale: plan.scale, ..Default::default() }]);
        Self { pool, key: Key { page, tile: plan.tile, scale: plan.scale, rotation, bytes }, source, plan }
    }

    /// The image once it is rendered, or why it could not be.
    pub fn poll(&self) -> Option<Result<ColorImage, String>> {
        let done = self.pool.try_recv()?;
        if let Some(error) = done.error {
            return Some(Err(error));
        }
        let size = [done.width as usize, done.height as usize];
        Some(color_image(done.rgba.into_words(), size, self.key.rotation))
    }
}

/// An image that is rendered, kept until the key that copies it.
pub struct Ready {
    pub key: Key,
    pub source: Source,
    pub plan: Plan,
    pub image: ColorImage,
}

/// The images of the app: one being rendered, or one rendered.
#[derive(Default)]
pub struct State {
    pub job: Option<Job>,
    pub ready: Option<Ready>,
}

/// The box round what `pages` (each a page and the rectangles of the glyphs on it) cover, grown by the margin. An error says why a
/// selection has none: it is on more than one page, or covers nothing.
pub fn selection_box(pages: &[(usize, Vec<[f32; 4]>)]) -> Result<(usize, [f32; 4]), &'static str> {
    let mut pages = pages.iter().filter(|(_, rects)| !rects.is_empty());
    let Some((page, rects)) = pages.next() else { return Err("nothing is selected") };
    if pages.next().is_some() {
        return Err("a selection across pages has no image");
    }
    let mut hull = rects[0];
    for r in rects {
        hull = [hull[0].min(r[0]), hull[1].min(r[1]), hull[2].max(r[2]), hull[3].max(r[3])];
    }
    Ok((*page, [hull[0] - MARGIN, hull[1] - MARGIN, hull[2] + MARGIN, hull[3] + MARGIN]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: [f32; 2] = [612.0, 792.0];

    #[test]
    fn a_tile_stays_in_the_raster_and_covers_the_box() {
        for rect in [[10.3, 20.7, 200.1, 80.9], [0.0, 0.0, 612.0, 792.0], [600.0, 780.0, 612.0, 792.0], [-5.0, -5.0, 700.0, 900.0]] {
            let plan = plan(PAGE, rect, 200.0).unwrap();
            let [x, y, w, h] = plan.tile;
            let (full_w, full_h) = (device_pixels(PAGE[0], plan.scale), device_pixels(PAGE[1], plan.scale));
            assert!(x + w <= full_w && y + h <= full_h, "{rect:?}");
            let eps = 0.02 / plan.scale;
            assert!(x as f32 / plan.scale <= rect[0].max(0.0) + eps && (x + w) as f32 / plan.scale >= rect[2].min(PAGE[0]) - eps, "{rect:?}");
            assert!(y as f32 / plan.scale <= rect[1].max(0.0) + eps && (y + h) as f32 / plan.scale >= rect[3].min(PAGE[1]) - eps, "{rect:?}");
        }
    }

    #[test]
    fn a_large_box_is_lowered_to_the_limits_and_a_small_one_is_not() {
        let small = plan(PAGE, [100.0, 100.0, 300.0, 140.0], 200.0).unwrap();
        assert!(!small.lowered && (small.scale - 200.0 / 72.0).abs() < 1e-4);
        for page in [PAGE, [2384.0, 3370.0]] {
            let big = plan(page, [0.0, 0.0, page[0], page[1]], 600.0).unwrap();
            assert!(big.lowered);
            assert!(within_limits(big.tile), "{:?}", big.tile);
        }
    }

    #[test]
    fn an_empty_or_thin_box_has_no_plan() {
        assert!(plan(PAGE, [10.0, 10.0, 10.0, 100.0], 200.0).is_err());
        assert!(plan(PAGE, [10.0, 10.0, 100.0, 11.0], 200.0).is_err());
        assert!(plan(PAGE, [700.0, 10.0, 800.0, 100.0], 200.0).is_err());
    }

    #[test]
    fn turning_and_turning_back_restores_the_image() {
        let pixels: Vec<u32> = (0..6).collect();
        let size = [3, 2];
        assert_eq!(turn(&pixels, size, 0), (pixels.clone(), size));
        for (rotation, back, swaps) in [(90, 270, true), (180, 180, false), (270, 90, true)] {
            let (turned, turned_size) = turn(&pixels, size, rotation);
            assert_eq!(turned_size == [2, 3], swaps, "{rotation}");
            assert_ne!(turned, pixels, "{rotation}");
            assert_eq!(turn(&turned, turned_size, back), (pixels.clone(), size), "{rotation}");
        }
        // Clockwise: the top left pixel of a page turned 90 degrees is at its top right.
        let (turned, [w, _]) = turn(&pixels, size, 90);
        assert_eq!(turned[w - 1], 0);
    }

    #[test]
    fn a_selection_box_holds_every_glyph_and_stays_on_one_page() {
        let rects = vec![[10.0, 20.0, 18.0, 30.0], [18.0, 20.5, 26.0, 31.0], [10.0, 34.0, 15.0, 44.0]];
        let (page, rect) = selection_box(&[(3, rects.clone()), (4, Vec::new())]).unwrap();
        assert_eq!(page, 3);
        assert!(rects.iter().all(|r| rect[0] < r[0] && rect[1] < r[1] && rect[2] > r[2] && rect[3] > r[3]));
        assert!(selection_box(&[(3, rects.clone()), (4, rects)]).is_err());
        assert!(selection_box(&[(3, Vec::new())]).is_err());
    }

    #[test]
    fn a_ready_image_answers_only_the_same_request() {
        let bytes = Arc::new(vec![1u8]);
        let key = Key { page: 2, tile: [1, 2, 30, 40], scale: 2.0, rotation: 0, bytes: bytes.clone() };
        assert!(key.same(&key.clone()));
        let others = [
            Key { page: 3, ..key.clone() },
            Key { tile: [1, 2, 31, 40], ..key.clone() },
            Key { scale: 2.5, ..key.clone() },
            Key { rotation: 90, ..key.clone() },
            Key { bytes: Arc::new(vec![1u8]), ..key.clone() },
        ];
        for other in &others {
            assert!(!key.same(other), "{other:?}");
            assert_eq!(next(Some(&key), None, other), Next::Start);
            assert_eq!(next(None, Some(&key), other), Next::Start);
        }
        assert_eq!(next(Some(&key), Some(&others[0]), &key), Next::Copy);
        assert_eq!(next(None, Some(&key), &key), Next::Wait);
        assert!(!Next::Wait.waits(), "a second press while rendering does not block");
        assert!(Next::Start.waits());
    }
}
