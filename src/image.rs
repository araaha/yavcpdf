//! An image of a box of a page for the clipboard or a file: the pixels of the box to render, those pixels turned as the page is shown,
//! which request a rendered image answers, and the PNG file with its name.

use std::path::{Path, PathBuf};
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

/// What a rendered image is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    /// The clipboard, from a press of `Y`.
    Copy,
    /// A file, from a press of `D`.
    Save,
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

/// Whether an image of `source` with `key` is still of what is marked: `now`, with the document shown turned by `rotation` and
/// rendered from `bytes`. The same box in another document is not.
pub fn still_marked(key: &Key, source: Source, now: Option<Source>, rotation: u16, bytes: &Arc<Vec<u8>>) -> bool {
    now == Some(source) && key.rotation == rotation && Arc::ptr_eq(&key.bytes, bytes)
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
    /// What the image is for: the last key pressed for it decides.
    pub purpose: Goal,
}

impl Job {
    /// Starts rendering `plan` of `page` from `bytes`, in the document's own colours whatever the theme.
    pub fn start(bytes: Arc<Vec<u8>>, password: Option<&str>, page: usize, plan: Plan, rotation: u16, source: Source, purpose: Goal) -> Self {
        let config = RenderConfig { password: password.map(Arc::from), ..Default::default() };
        let pool = RenderPool::new(bytes.clone(), 1, config);
        let [x, y, w, h] = plan.tile;
        pool.set_queue(vec![RenderRequest { page, tile: Some(Tile { x, y, w, h }), scale: plan.scale, ..Default::default() }]);
        Self { pool, key: Key { page, tile: plan.tile, scale: plan.scale, rotation, bytes }, source, plan, purpose }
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
    pub purpose: Goal,
    pub image: ColorImage,
}

/// A file being written, on a thread of its own: encoding takes up to a fifth of a second for the largest image.
pub struct Saving {
    receiver: std::sync::mpsc::Receiver<Result<PathBuf, String>>,
    pub key: Key,
    pub source: Source,
    pub size: [usize; 2],
    pub plan: Plan,
}

impl Saving {
    /// Starts writing `ready` as a file of a document called `stem`, in `dir`, with permission bits `mode` on unix when given.
    pub fn start(ready: Ready, dir: PathBuf, stem: String, mode: Option<u32>) -> Self {
        let (sender, receiver) = std::sync::mpsc::channel();
        let (key, source, size, plan) = (ready.key.clone(), ready.source, ready.image.size, ready.plan);
        std::thread::spawn(move || {
            let _ = sender.send(encode_png(&ready.image).and_then(|png| save_png(&dir, &stem, ready.key.page + 1, &png, mode)));
        });
        Self { receiver, key, source, size, plan }
    }

    /// Waits up to `limit` for the file to be written, so that quitting does not lose it.
    pub fn wait(&self, limit: Duration) -> Result<PathBuf, String> {
        self.receiver.recv_timeout(limit).unwrap_or_else(|e| Err(e.to_string()))
    }

    /// The path of the file, or why it could not be written, once it is done.
    pub fn poll(&self) -> Option<Result<PathBuf, String>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("the thread that writes it stopped".to_owned())),
        }
    }
}

/// The images of the app: one being rendered, or one rendered, and a file being written.
#[derive(Default)]
pub struct State {
    pub job: Option<Job>,
    pub ready: Option<Ready>,
    pub saving: Option<Saving>,
}

/// `image` as the bytes of a PNG file: opaque pixels as RGB, others as RGBA, both as the colours are meant (not premultiplied).
pub fn encode_png(image: &ColorImage) -> Result<Vec<u8>, String> {
    let [w, h] = image.size;
    let opaque = image.pixels.iter().all(|p| p.a() == 255);
    let mut data = Vec::with_capacity(w * h * if opaque { 3 } else { 4 });
    for pixel in &image.pixels {
        let [r, g, b, a] = pixel.to_srgba_unmultiplied();
        data.extend_from_slice(&[r, g, b]);
        if !opaque {
            data.push(a);
        }
    }
    let mut out = Vec::new();
    let fail = |e: png::EncodingError| format!("could not encode the image: {e}");
    let mut encoder = png::Encoder::new(&mut out, u32::try_from(w).map_err(|e| e.to_string())?, u32::try_from(h).map_err(|e| e.to_string())?);
    encoder.set_color(if opaque { png::ColorType::Rgb } else { png::ColorType::Rgba });
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(fail)?;
    writer.write_image_data(&data).map_err(fail)?;
    writer.finish().map_err(fail)?;
    Ok(out)
}

/// The name of the file of the image of `page` (counted from 1) of a document called `stem`: `n` tells it from the others of that page.
/// Whatever could lead out of the folder, or is not allowed in a file name somewhere, is replaced.
pub fn file_name(stem: &str, page: usize, n: u32) -> String {
    let stem: String = stem.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let stem = if stem.trim().is_empty() { "document" } else { stem.trim() };
    let mut end = stem.len().min(200);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = &stem[..end];
    format!("{stem}-p{page}-{n}.png")
}

/// Writes `png` in `dir` (made when missing) under the first name of `file_name` that is free, and returns the path. Nothing that is
/// there already is touched. `mode` is as for `write_atomic`.
pub fn save_png(dir: &Path, stem: &str, page: usize, png: &[u8], mode: Option<u32>) -> Result<PathBuf, String> {
    if !dir.is_absolute() {
        return Err(format!("{}: not a full path", dir.display()));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut failed = 0;
    for n in 1..=100_000 {
        let path = dir.join(file_name(stem, page, n));
        if path.symlink_metadata().is_ok() {
            continue;
        }
        match crate::export::write_atomic(&path, png, false, mode) {
            Ok(()) => return Ok(path),
            // The name was taken since the look, or a temporary file left by a crash is in its way: try the next number, a few times.
            Err(_) if failed < 3 => failed += 1,
            Err(e) => return Err(e),
        }
    }
    Err(format!("{}: too many images of this page", dir.display()))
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

    #[test]
    fn an_image_is_of_what_is_marked_only_in_its_own_document_as_it_was_shown() {
        let bytes = Arc::new(vec![1u8]);
        let key = Key { page: 2, tile: [1, 2, 30, 40], scale: 2.0, rotation: 0, bytes: bytes.clone() };
        let source = Source::Region { page: 2, rect: [0.0, 0.0, 10.0, 10.0] };
        let moved = Source::Region { page: 2, rect: [0.0, 0.0, 10.0, 14.0] };
        assert!(still_marked(&key, source, Some(source), 0, &bytes));
        assert!(!still_marked(&key, source, Some(moved), 0, &bytes));
        assert!(!still_marked(&key, source, None, 0, &bytes));
        assert!(!still_marked(&key, source, Some(source), 90, &bytes));
        assert!(!still_marked(&key, source, Some(source), 0, &Arc::new(vec![1u8])), "the same box of another document");
    }

    #[test]
    fn a_saved_image_reads_back_and_a_second_save_keeps_the_first() {
        use egui::Color32;
        let dir = std::env::temp_dir().join(format!("yavcpdf-image-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dir = dir.join("made on the way");
        let opaque = ColorImage::new([3, 2], vec![Color32::WHITE, Color32::RED, Color32::BLUE, Color32::BLACK, Color32::GREEN, Color32::GRAY]);
        let see_through = ColorImage::from_rgba_unmultiplied([2, 1], &[10, 20, 30, 128, 0, 0, 0, 0]);
        let first = save_png(&dir, "a/b", 5, &encode_png(&opaque).unwrap(), None).unwrap();
        let second = save_png(&dir, "a/b", 5, &encode_png(&see_through).unwrap(), None).unwrap();
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(dir.as_path()), "the name stays in the folder");
        let read = |path: &Path| {
            let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap())).read_info().unwrap();
            let mut buf = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut buf).unwrap();
            (info.width, info.height, info.color_type, buf)
        };
        let (w, h, color, pixels) = read(&first);
        assert_eq!((w, h, color), (3, 2, png::ColorType::Rgb));
        assert_eq!(&pixels[..6], &[255, 255, 255, 255, 0, 0]);
        let (w, h, color, pixels) = read(&second);
        assert_eq!((w, h, color), (2, 1, png::ColorType::Rgba));
        let [r, g, b, a] = see_through.pixels[0].to_srgba_unmultiplied();
        assert_eq!(&pixels[..4], &[r, g, b, a]);
        assert!(r.abs_diff(10) <= 2 && a == 128, "the colour is not premultiplied");
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_temporary_file_left_behind_does_not_stop_a_save() {
        let dir = std::env::temp_dir().join(format!("yavcpdf-image-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let left = dir.join(format!(".{}.{}.tmp", file_name("doc", 1, 1), std::process::id()));
        std::fs::write(&left, b"left").unwrap();
        let saved = save_png(&dir, "doc", 1, b"x", None).unwrap();
        assert_eq!(std::fs::read(saved).unwrap(), b"x");
        assert_eq!(std::fs::read(&left).unwrap(), b"left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_stem_cannot_lead_out_of_the_folder() {
        for stem in ["../x", "..", "a\\..\\b", "/etc/passwd", "", "  "] {
            let name = file_name(stem, 1, 1);
            let path = Path::new("/base").join(&name);
            assert_eq!(path.parent(), Some(Path::new("/base")), "{stem:?} -> {name:?}");
            assert!(!name.contains(['/', '\\']), "{name:?}");
            assert!(name.ends_with(".png"));
        }
    }

    #[test]
    fn a_long_stem_is_cut_at_a_character() {
        let name = file_name(&"\u{e9}\u{4e2d}\u{1f600}".repeat(100), 1, 1);
        assert!(name.len() <= 200 + "-p1-1.png".len(), "{}", name.len());
        assert!(name.ends_with("-p1-1.png"));
    }

    #[test]
    fn a_relative_folder_is_refused() {
        assert!(save_png(Path::new("pictures"), "doc", 1, b"x", None).is_err());
        assert!(!Path::new("pictures").exists());
    }
}
