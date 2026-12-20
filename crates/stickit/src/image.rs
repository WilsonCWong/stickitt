//! Markdown images: fetching `![alt](url)` sources and decoding them into premultiplied BGRA
//! pixmaps the note can blit into its own buffer.
//!
//! Fetching and decoding happen on background worker threads; the UI only ever looks at the
//! cache. A URL is queued once, and the worker wakes the event loop when it is ready so the
//! note can lay the image out at its real size. Remote images go through `ureq` (TLS via
//! rustls); local ones read `file://` paths. SVG (including `.svgz`, and the SVG that
//! placehold.co serves by default) is rasterised with resvg and the system fonts.

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use tiny_skia::{IntSize, Pixmap, PixmapPaint, Transform};

/// Largest response we will read, and the largest edge an image is decoded or rasterised at.
const MAX_BYTES: u64 = 24 * 1024 * 1024;
const MAX_EDGE: f32 = 2048.0;
/// Decoded images kept in memory before the oldest ready entries are dropped.
const BUDGET: usize = 96 * 1024 * 1024;
/// Concurrent downloads/decodes. More than this mostly competes for bandwidth.
const WORKERS: usize = 4;

#[derive(Clone)]
pub enum Status {
    /// Queued or being fetched/decoded.
    Pending,
    Ready(Arc<Pixmap>),
    Failed,
}

struct Entry {
    status: Status,
    bytes: usize,
    /// Recently scaled versions, keyed by their exact pixel size, so a paint at a steady size
    /// only resamples once.
    scaled: Vec<((u32, u32), Arc<Pixmap>)>,
}

impl Entry {
    fn new(status: Status, bytes: usize) -> Self {
        Self { status, bytes, scaled: Vec::new() }
    }
}

static CACHE: LazyLock<Mutex<HashMap<String, Entry>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static QUEUE: LazyLock<mpsc::Sender<String>> = LazyLock::new(start_workers);
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
/// System fonts for text inside SVGs, scanned once when the first SVG needs them.
static SVG_FONTS: LazyLock<Arc<resvg::usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = resvg::usvg::fontdb::Database::new();
    db.load_system_fonts();
    let has = |name: &str| db.faces().any(|f| f.families.iter().any(|(n, _)| n == name));
    let sans = ["Segoe UI Variable", "Segoe UI", "Helvetica Neue", "Noto Sans", "DejaVu Sans"];
    if let Some(f) = sans.iter().find(|f| has(f)) {
        db.set_sans_serif_family(*f);
    }
    Arc::new(db)
});

/// Where a finished fetch tells the event loop to repaint (`main` forwards a `UserEvent`).
pub fn set_wake(wake: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(wake));
}

/// The state of `url`, without starting a fetch.
pub fn status(url: &str) -> Status {
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.get(url).map_or(Status::Pending, |e| e.status.clone())
}

/// Returns `url`'s state, starting a background fetch the first time it is seen.
pub fn request(url: &str) -> Status {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = cache.get(url) {
        return entry.status.clone();
    }
    cache.insert(url.to_string(), Entry::new(Status::Pending, 0));
    drop(cache);
    QUEUE.send(url.to_string()).ok();
    Status::Pending
}

/// `url` scaled to `w`×`h` pixels, resampling only when that size has not been asked for
/// before. `None` while the image is still loading or failed.
pub fn scaled(url: &str, w: u32, h: u32) -> Option<Arc<Pixmap>> {
    if w == 0 || h == 0 {
        return None;
    }
    let src = {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let entry = cache.get_mut(url)?;
        let Status::Ready(src) = &entry.status else { return None };
        if src.width() == w && src.height() == h {
            return Some(src.clone());
        }
        if let Some((_, p)) = entry.scaled.iter().find(|((sw, sh), _)| (*sw, *sh) == (w, h)) {
            return Some(p.clone());
        }
        src.clone()
    };
    let mut dst = Pixmap::new(w, h)?;
    let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..PixmapPaint::default() };
    let transform = Transform::from_scale(w as f32 / src.width() as f32, h as f32 / src.height() as f32);
    dst.draw_pixmap(0, 0, src.as_ref().as_ref(), &paint, transform, None);
    let dst = Arc::new(dst);
    if let Ok(mut cache) = CACHE.lock() {
        if let Some(entry) = cache.get_mut(url) {
            entry.bytes += dst.data().len();
            entry.scaled.push(((w, h), dst.clone()));
            if entry.scaled.len() > 4 {
                let (_, old) = entry.scaled.remove(0);
                entry.bytes = entry.bytes.saturating_sub(old.data().len());
            }
            trim(&mut cache);
        }
    }
    Some(dst)
}

fn start_workers() -> mpsc::Sender<String> {
    let (tx, rx) = mpsc::channel::<String>();
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..WORKERS {
        let rx = rx.clone();
        let spawned = std::thread::Builder::new().name("stickit-image".into()).spawn(move || loop {
            let next = {
                let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                guard.recv()
            };
            let Ok(url) = next else { break };
            let result = load(&url);
            let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
            match result {
                Ok(pixmap) => {
                    let bytes = pixmap.data().len();
                    cache.insert(url, Entry::new(Status::Ready(Arc::new(pixmap)), bytes));
                    trim(&mut cache);
                }
                Err(e) => {
                    eprintln!("stickit: image {url}: {e}");
                    cache.insert(url, Entry::new(Status::Failed, 0));
                }
            }
            drop(cache);
            if let Some(wake) = WAKE.get() {
                wake();
            }
        });
        if spawned.is_err() {
            break;
        }
    }
    tx
}

/// Drops the least recently inserted ready images until the cache fits its budget. Entries
/// still referenced by a paint stay alive through their `Arc`.
fn trim(cache: &mut HashMap<String, Entry>) {
    let mut total: usize = cache.values().map(|e| e.bytes).sum();
    if total <= BUDGET {
        return;
    }
    let ready: Vec<(String, usize)> = cache
        .iter()
        .filter(|(_, e)| matches!(e.status, Status::Ready(_)))
        .map(|(url, e)| (url.clone(), e.bytes))
        .collect();
    // HashMap order is arbitrary; dropping any ready image is enough to get back under budget.
    for (url, bytes) in ready {
        if let Some(e) = cache.get_mut(&url) {
            if matches!(e.status, Status::Ready(_)) {
                e.status = Status::Failed;
                e.scaled.clear();
                e.bytes = 0;
                total = total.saturating_sub(bytes);
            }
        }
        if total <= BUDGET {
            break;
        }
    }
}

fn load(url: &str) -> Result<Pixmap, String> {
    if let Some(path) = file_path(url) {
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("file is too large".into());
        }
        let svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"));
        return decode(&bytes, svg);
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("unsupported image address".into());
    }
    let response = ureq::get(url)
        .set("User-Agent", concat!("Stick-itt/", env!("CARGO_PKG_VERSION")))
        .set("Accept", "image/*,*/*;q=0.8")
        .timeout(std::time::Duration::from_secs(15))
        .call()
        .map_err(|e| e.to_string())?;
    let svg = response.header("Content-Type").is_some_and(|t| t.to_ascii_lowercase().contains("svg"));
    let mut bytes = Vec::new();
    response.into_reader().take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("response is too large".into());
    }
    decode(&bytes, svg)
}

/// Decodes image bytes to a premultiplied B,G,R,A pixmap. `svg` is a hint from the file
/// extension or HTTP content type; the bytes themselves decide for normal raster formats.
fn decode(bytes: &[u8], svg: bool) -> Result<Pixmap, String> {
    if is_raster(bytes) {
        decode_raster(bytes)
    } else if svg || looks_svg(bytes) {
        decode_svg(bytes)
    } else {
        decode_raster(bytes)
    }
}

fn is_raster(b: &[u8]) -> bool {
    b.starts_with(b"\x89PNG\r\n\x1a\n")
        || b.starts_with(&[0xFF, 0xD8, 0xFF])
        || b.starts_with(b"GIF87a")
        || b.starts_with(b"GIF89a")
        || b.starts_with(b"BM")
        || (b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP"))
}

fn looks_svg(b: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&b[..b.len().min(2048)]);
    let t = head.trim_start_matches(['\u{feff}', '\u{ef}', '\u{bb}', '\u{bf}']).trim_start();
    t.starts_with("<svg") || (t.starts_with("<?xml") && t.contains("<svg")) || t.starts_with("<!DOCTYPE svg")
}

fn decode_raster(bytes: &[u8]) -> Result<Pixmap, String> {
    use image::ImageReader;
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| e.to_string())?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let scale = (MAX_EDGE / w.max(h) as f32).min(1.0);
    let rgba = if scale < 1.0 {
        let (nw, nh) = ((w as f32 * scale).round().max(1.0) as u32, (h as f32 * scale).round().max(1.0) as u32);
        image::imageops::thumbnail(&rgba, nw, nh)
    } else {
        rgba
    };
    let (w, h) = rgba.dimensions();
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for p in rgba.pixels() {
        let [r, g, b, a] = p.0;
        let a32 = a as u32;
        data.extend_from_slice(&[
            ((b as u32 * a32 + 127) / 255) as u8,
            ((g as u32 * a32 + 127) / 255) as u8,
            ((r as u32 * a32 + 127) / 255) as u8,
            a,
        ]);
    }
    let size = IntSize::from_wh(w, h).ok_or("image has no size")?;
    Pixmap::from_vec(data, size).ok_or_else(|| "invalid image size".into())
}

fn decode_svg(bytes: &[u8]) -> Result<Pixmap, String> {
    let options = resvg::usvg::Options { fontdb: SVG_FONTS.clone(), ..Default::default() };
    let tree = resvg::usvg::Tree::from_data(bytes, &options).map_err(|e| e.to_string())?;
    let size = tree.size();
    let edge = size.width().max(size.height());
    if !(edge.is_finite() && edge > 0.0) {
        return Err("SVG has no size".into());
    }
    // Render once at up to 2× for crisp text/shapes on HiDPI, but never beyond `MAX_EDGE`.
    let factor = (MAX_EDGE / edge).clamp(0.05, 2.0);
    let w = (size.width() * factor).round().max(1.0) as u32;
    let h = (size.height() * factor).round().max(1.0) as u32;
    let mut pixmap = Pixmap::new(w, h).ok_or("SVG is too large")?;
    resvg::render(&tree, Transform::from_scale(factor, factor), &mut pixmap.as_mut());
    // resvg writes R,G,B,A premultiplied; the note's buffers are B,G,R,A.
    let data = pixmap.data_mut();
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Ok(pixmap)
}

/// The local path of a `file://` address (`file:///C:/a b.png`, `file:///home/me/a.png`, or
/// `file://server/share/a.png`), with percent escapes decoded. Spaces are accepted as-is, so a
/// pasted Windows path inside `![…](…)` works.
pub fn file_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let decoded = percent_decode(rest)?;
    if decoded.is_empty() {
        return None;
    }
    #[cfg(windows)]
    {
        let path = if let Some(after) = decoded.strip_prefix('/') {
            after
        } else if decoded.as_bytes().get(1) == Some(&b':') {
            decoded.as_str()
        } else {
            // `file://server/share/file` is a UNC path.
            return Some(PathBuf::from(format!(r"\\{}", decoded.replace('/', r"\"))));
        };
        let path = path.trim_start_matches('/');
        Some(PathBuf::from(path.replace('/', r"\")))
    }
    #[cfg(not(windows))]
    {
        if decoded.starts_with('/') {
            Some(PathBuf::from(decoded))
        } else {
            // A host part, as in `file://server/share`.
            Some(PathBuf::from(format!("//{decoded}")))
        }
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raster_bytes_become_premultiplied_bgra() {
        let mut pixels = vec![255u8, 0, 0, 255, 0, 255, 0, 128];
        // Finish the 2×1 RGBA image: opaque red and half-transparent green.
        pixels.truncate(8);
        let img = image::RgbaImage::from_raw(2, 1, pixels).unwrap();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let pm = decode(&png, false).expect("png decodes");
        assert_eq!((pm.width(), pm.height()), (2, 1));
        assert_eq!(pm.pixel(0, 0).unwrap().blue(), 255, "opaque red is (0,0,255) in BGRA");
        assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 255);
        assert_eq!(pm.pixel(1, 0).unwrap().green(), 128, "premultiplied green");
    }

    #[test]
    fn svg_is_rasterised() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20">
            <rect width="40" height="20" fill="#31343C"/></svg>"##;
        let pm = decode(svg, true).expect("svg decodes");
        assert_eq!((pm.width(), pm.height()), (80, 40), "small SVGs rasterise at 2×");
        let p = pm.pixel(0, 0).unwrap();
        assert_eq!((p.red(), p.green(), p.blue(), p.alpha()), (0x3C, 0x34, 0x31, 255), "B,G,R,A");
    }

    #[test]
    fn file_urls_become_paths() {
        let p = file_path("file:///C:/Users/me/Pictures/a%20b.png").unwrap();
        assert!(p.to_string_lossy().ends_with(if cfg!(windows) { r"Pictures\a b.png" } else { "Pictures/a b.png" }));
        assert!(file_path("file:///C:\\Users\\me\\Gatcha System.png").is_some(), "spaces and backslashes");
        assert!(file_path("https://x.dev/a.png").is_none());
        assert!(file_path("file://").is_none());
    }

    #[test]
    fn only_supported_addresses_resolve() {
        assert!(file_path("file://").is_none());
        assert!(file_path("data:image/png;base64,AAAA").is_none());
    }
}
