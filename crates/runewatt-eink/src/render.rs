//! Photos and screens for e-ink panels: fit a picture to the panel, reduce it to the colors the
//! panel can show (dithered, so a photo keeps its shading), and encode it the way frames read it.

use image::imageops::FilterType;
use image::{DynamicImage, GrayImage, ImageDecoder, ImageReader, Luma, RgbImage};
use std::io::Cursor;

/// Uploaded photos are kept at most this big on their long edge: plenty for any panel.
pub const KEEP_LONG_EDGE: u32 = 2048;
/// Uploads are refused past these sizes.
pub const MAX_UPLOAD_BYTES: usize = 40 << 20;
const MAX_DIM: u32 = 16_000;
const MAX_DECODE_ALLOC: u64 = 512 << 20;
/// The biggest panel we'll draw for (13.3" panels are 1600×1200; TRMNL X is 1872×1404).
pub const MAX_PANEL: u32 = 2560;

/// What a panel can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Palette {
    /// Black and white (TRMNL, most small panels).
    Mono,
    /// Four grays.
    Gray4,
    /// Sixteen grays (Kindle-class panels).
    Gray16,
    /// Black, white, yellow, red, blue and green (Spectra 6 photo frames).
    Spectra6,
    /// Full color (color panels that dither for themselves, or a screen).
    Color,
}

impl Palette {
    pub const ALL: [Self; 5] = [Self::Mono, Self::Gray4, Self::Gray16, Self::Spectra6, Self::Color];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mono => "mono",
            Self::Gray4 => "gray4",
            Self::Gray16 => "gray16",
            Self::Spectra6 => "spectra6",
            Self::Color => "color",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s)
    }

    fn gray_levels(self) -> Option<u32> {
        match self {
            Self::Mono => Some(2),
            Self::Gray4 => Some(4),
            Self::Gray16 => Some(16),
            Self::Spectra6 | Self::Color => None,
        }
    }
}

/// The six inks of a Spectra 6 panel, as frames name them in a picture.
pub const SPECTRA6: [[u8; 3]; 6] = [[0, 0, 0], [255, 255, 255], [255, 255, 0], [255, 0, 0], [0, 0, 255], [0, 255, 0]];
/// The same inks as they look on the panel: darker and duller. Dithering against these keeps a
/// dusky sky from turning into red and blue confetti.
const SPECTRA6_SEEN: [[u8; 3]; 6] =
    [[25, 30, 33], [232, 232, 232], [239, 222, 68], [178, 19, 24], [33, 87, 186], [18, 95, 32]];

/// How a picture that isn't the panel's shape is fitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fit {
    /// Fill the panel, cropping the middle.
    Cover,
    /// Show all of it, with white bars.
    Contain,
}

impl Fit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cover => "cover",
            Self::Contain => "contain",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Cover, Self::Contain].into_iter().find(|f| f.as_str() == s)
    }
}

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn err(what: &str, e: impl std::fmt::Display) -> Error {
    Error(format!("{what}: {e}"))
}

/// Read an uploaded photo (JPEG, PNG or WebP), turn it the way the camera was held, and shrink
/// it to [`KEEP_LONG_EDGE`].
pub fn load_photo(bytes: &[u8]) -> Result<RgbImage, Error> {
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err(Error(format!("photos are limited to {} MiB", MAX_UPLOAD_BYTES >> 20)));
    }
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| err("unreadable photo", e))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIM);
    limits.max_image_height = Some(MAX_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    r.limits(limits);
    let mut decoder = r.into_decoder().map_err(|e| err("not a JPEG, PNG or WebP picture", e))?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| err("can't decode the photo", e))?;
    if img.width().max(img.height()) > KEEP_LONG_EDGE {
        img = img.thumbnail(KEEP_LONG_EDGE, KEEP_LONG_EDGE);
    }
    img.apply_orientation(orientation);
    Ok(flatten(&img))
}

/// Drop any transparency onto white.
fn flatten(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let over = |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    })
}

/// A photo kept on disk.
pub fn encode_jpeg(img: &RgbImage, quality: u8) -> Vec<u8> {
    let mut out = Vec::new();
    // Writing to memory can't fail.
    let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(img);
    out
}

/// Read back a photo this module kept.
pub fn decode_kept(bytes: &[u8]) -> Result<RgbImage, Error> {
    image::load_from_memory(bytes).map(|i| i.to_rgb8()).map_err(|e| err("unreadable photo", e))
}

/// Size `img` to exactly `w`×`h`.
pub fn fit(img: &RgbImage, w: u32, h: u32, how: Fit) -> RgbImage {
    let (w, h) = (w.clamp(1, MAX_PANEL), h.clamp(1, MAX_PANEL));
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    let scale = match how {
        Fit::Cover => (f64::from(w) / f64::from(iw)).max(f64::from(h) / f64::from(ih)),
        Fit::Contain => (f64::from(w) / f64::from(iw)).min(f64::from(h) / f64::from(ih)),
    };
    let sw = ((f64::from(iw) * scale).round() as u32).max(1);
    let sh = ((f64::from(ih) * scale).round() as u32).max(1);
    let scaled = image::imageops::resize(img, sw, sh, FilterType::CatmullRom);
    let mut out = RgbImage::from_pixel(w, h, image::Rgb([255, 255, 255]));
    let dx = (i64::from(w) - i64::from(sw)) / 2;
    let dy = (i64::from(h) - i64::from(sh)) / 2;
    image::imageops::overlay(&mut out, &scaled, dx, dy);
    out
}

/// What a frame downloads.
#[derive(Debug, Clone)]
pub struct Encoded {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    /// File extension, without the dot.
    pub ext: &'static str,
}

/// Fit, reduce and encode a photo for a panel.
pub fn photo_screen(img: &RgbImage, w: u32, h: u32, how: Fit, palette: Palette) -> Encoded {
    let fitted = fit(img, w, h, how);
    match palette {
        Palette::Color => Encoded { bytes: encode_jpeg(&fitted, 88), mime: "image/jpeg", ext: "jpg" },
        Palette::Spectra6 => encode_indexed(&dither_spectra6(&fitted)),
        _ => {
            let mut gray = luma(&fitted);
            auto_levels(&mut gray);
            encode_gray(&dither_gray(&gray, palette), palette)
        }
    }
}

/// Reduce an already-drawn grayscale screen (text, lines) to the panel's colors without
/// dithering, so text edges stay crisp.
pub fn gray_screen(img: &GrayImage, palette: Palette) -> Encoded {
    match palette {
        Palette::Color | Palette::Spectra6 => {
            let rgb = DynamicImage::ImageLuma8(img.clone()).to_rgb8();
            if palette == Palette::Color {
                return Encoded { bytes: encode_png_rgb(&rgb), mime: "image/png", ext: "png" };
            }
            // Black and white are inks 0 and 1.
            let idx = img.pixels().map(|p| u8::from(p.0[0] >= 128)).collect();
            encode_indexed(&Indexed { w: img.width(), h: img.height(), idx })
        }
        _ => {
            let n = palette.gray_levels().unwrap_or(2);
            let step = 255.0 / (n - 1) as f32;
            let levels = GrayImage::from_fn(img.width(), img.height(), |x, y| {
                Luma([(f32::from(img.get_pixel(x, y).0[0]) / step).round() as u8])
            });
            encode_gray(&levels, palette)
        }
    }
}

fn luma(img: &RgbImage) -> GrayImage {
    GrayImage::from_fn(img.width(), img.height(), |x, y| {
        let [r, g, b] = img.get_pixel(x, y).0;
        Luma([(0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)).round() as u8])
    })
}

/// Stretch the darkest and lightest 1% to black and white: few photos use the whole range, and a
/// panel's own range is small.
fn auto_levels(img: &mut GrayImage) {
    let mut hist = [0u32; 256];
    for p in img.pixels() {
        hist[usize::from(p.0[0])] += 1;
    }
    let total = img.width() * img.height();
    let cut = total / 100;
    let mut seen = 0;
    let lo = hist.iter().position(|&c| {
        seen += c;
        seen > cut
    });
    seen = 0;
    let hi = hist.iter().rposition(|&c| {
        seen += c;
        seen > cut
    });
    let (Some(lo), Some(hi)) = (lo, hi) else { return };
    if hi <= lo + 32 {
        return;
    }
    let (lo, span) = (lo as f32, (hi - lo) as f32);
    for p in img.pixels_mut() {
        p.0[0] = ((f32::from(p.0[0]) - lo) * 255.0 / span).clamp(0.0, 255.0).round() as u8;
    }
}

/// Gray levels `0..n` (not 0..255). Black and white use Atkinson's dither, which keeps
/// highlights and shadows clean; more grays use Floyd–Steinberg, back and forth.
fn dither_gray(img: &GrayImage, palette: Palette) -> GrayImage {
    let n = palette.gray_levels().unwrap_or(2);
    let (w, h) = (img.width() as usize, img.height() as usize);
    let step = 255.0 / (n - 1) as f32;
    let mut buf: Vec<f32> = img.pixels().map(|p| f32::from(p.0[0])).collect();
    let mut out = GrayImage::new(img.width(), img.height());
    let atkinson = n == 2;
    for y in 0..h {
        let rev = !atkinson && y % 2 == 1;
        for i in 0..w {
            let x = if rev { w - 1 - i } else { i };
            let old = buf[y * w + x].clamp(0.0, 255.0);
            let level = (old / step).round();
            out.put_pixel(x as u32, y as u32, Luma([level as u8]));
            let e = old - level * step;
            let mut spread = |dx: isize, dy: usize, k: f32| {
                let dx = if rev { -dx } else { dx };
                let (nx, ny) = (x as isize + dx, y + dy);
                if nx >= 0 && (nx as usize) < w && ny < h {
                    buf[ny * w + nx as usize] += e * k;
                }
            };
            if atkinson {
                for (dx, dy) in [(1, 0), (2, 0), (-1, 1), (0, 1), (1, 1), (0, 2)] {
                    spread(dx, dy, 1.0 / 8.0);
                }
            } else {
                spread(1, 0, 7.0 / 16.0);
                spread(-1, 1, 3.0 / 16.0);
                spread(0, 1, 5.0 / 16.0);
                spread(1, 1, 1.0 / 16.0);
            }
        }
    }
    out
}

/// Palette indexes, one byte per pixel.
struct Indexed {
    w: u32,
    h: u32,
    idx: Vec<u8>,
}

fn dither_spectra6(img: &RgbImage) -> Indexed {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let mut buf: Vec<[f32; 3]> = img.pixels().map(|p| p.0.map(f32::from)).collect();
    let mut idx = vec![0u8; w * h];
    let inks: Vec<[f32; 3]> = SPECTRA6_SEEN.iter().map(|c| c.map(f32::from)).collect();
    for y in 0..h {
        let rev = y % 2 == 1;
        for i in 0..w {
            let x = if rev { w - 1 - i } else { i };
            let old = buf[y * w + x].map(|c| c.clamp(0.0, 255.0));
            let best = inks
                .iter()
                .enumerate()
                .map(|(k, c)| {
                    let (dr, dg, db) = (old[0] - c[0], old[1] - c[1], old[2] - c[2]);
                    (k, 0.3 * dr * dr + 0.59 * dg * dg + 0.11 * db * db)
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(0, |(k, _)| k);
            idx[y * w + x] = best as u8;
            let c = inks[best];
            let e = [old[0] - c[0], old[1] - c[1], old[2] - c[2]];
            let mut spread = |dx: isize, dy: usize, k: f32| {
                let dx = if rev { -dx } else { dx };
                let (nx, ny) = (x as isize + dx, y + dy);
                if nx >= 0 && (nx as usize) < w && ny < h {
                    let p = &mut buf[ny * w + nx as usize];
                    for ch in 0..3 {
                        p[ch] += e[ch] * k;
                    }
                }
            };
            spread(1, 0, 7.0 / 16.0);
            spread(-1, 1, 3.0 / 16.0);
            spread(0, 1, 5.0 / 16.0);
            spread(1, 1, 1.0 / 16.0);
        }
    }
    Indexed { w: img.width(), h: img.height(), idx }
}

/// Pack values of `bits` each, most significant first, rows padded to a byte.
fn pack(w: u32, h: u32, bits: u8, value: impl Fn(u32, u32) -> u8) -> Vec<u8> {
    let per = 8 / u32::from(bits);
    let row = w.div_ceil(per) as usize;
    let mut out = vec![0u8; row * h as usize];
    for y in 0..h {
        for x in 0..w {
            let shift = 8 - u32::from(bits) * (x % per + 1);
            out[y as usize * row + (x / per) as usize] |= value(x, y) << shift;
        }
    }
    out
}

/// Levels `0..n` as a 1-, 2- or 4-bit grayscale PNG (black is 0).
fn encode_gray(levels: &GrayImage, palette: Palette) -> Encoded {
    let bits = match palette {
        Palette::Gray4 => 2,
        Palette::Gray16 => 4,
        _ => 1,
    };
    let data = pack(levels.width(), levels.height(), bits, |x, y| levels.get_pixel(x, y).0[0]);
    let depth = match bits {
        1 => png::BitDepth::One,
        2 => png::BitDepth::Two,
        _ => png::BitDepth::Four,
    };
    let bytes = write_png(levels.width(), levels.height(), png::ColorType::Grayscale, depth, None, &data);
    Encoded { bytes, mime: "image/png", ext: "png" }
}

fn encode_indexed(img: &Indexed) -> Encoded {
    let data = pack(img.w, img.h, 4, |x, y| img.idx[(y * img.w + x) as usize]);
    let plte: Vec<u8> = SPECTRA6.iter().flatten().copied().collect();
    let bytes = write_png(img.w, img.h, png::ColorType::Indexed, png::BitDepth::Four, Some(plte), &data);
    Encoded { bytes, mime: "image/png", ext: "png" }
}

fn encode_png_rgb(img: &RgbImage) -> Vec<u8> {
    write_png(img.width(), img.height(), png::ColorType::Rgb, png::BitDepth::Eight, None, img.as_raw())
}

fn write_png(
    w: u32,
    h: u32,
    color: png::ColorType,
    depth: png::BitDepth,
    plte: Option<Vec<u8>>,
    data: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(color);
    enc.set_depth(depth);
    enc.set_compression(png::Compression::High);
    if let Some(p) = plte {
        enc.set_palette(p);
    }
    // Writing a well-formed image to memory can't fail.
    if let Ok(mut wr) = enc.write_header() {
        let _ = wr.write_image_data(data);
        let _ = wr.finish();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 128]))
    }

    fn decode(e: &Encoded) -> png::OutputInfo {
        let mut d = png::Decoder::new(Cursor::new(e.bytes.clone())).read_info().unwrap();
        let mut buf = vec![0; d.output_buffer_size().unwrap()];
        d.next_frame(&mut buf).unwrap()
    }

    #[test]
    fn fits_by_cropping_or_with_bars() {
        let wide = RgbImage::from_pixel(400, 100, image::Rgb([0, 0, 0]));
        let c = fit(&wide, 200, 200, Fit::Cover);
        assert_eq!(c.dimensions(), (200, 200));
        assert_eq!(c.get_pixel(0, 0).0, [0, 0, 0]);
        let c = fit(&wide, 200, 200, Fit::Contain);
        assert_eq!(c.get_pixel(100, 0).0, [255, 255, 255], "bar above");
        assert_eq!(c.get_pixel(100, 100).0, [0, 0, 0]);
    }

    #[test]
    fn trmnl_sized_black_and_white_fits_its_download_limit() {
        let e = photo_screen(&gradient(1600, 1200), 800, 480, Fit::Cover, Palette::Mono);
        assert_eq!(e.mime, "image/png");
        let info = decode(&e);
        assert_eq!((info.width, info.height, info.bit_depth), (800, 480, png::BitDepth::One));
        assert!(e.bytes.len() < 90_000, "{} bytes", e.bytes.len());
    }

    #[test]
    fn dithering_keeps_average_brightness() {
        let mid = GrayImage::from_pixel(64, 64, Luma([128]));
        for p in [Palette::Mono, Palette::Gray4] {
            let n = p.gray_levels().unwrap();
            let d = dither_gray(&mid, p);
            let avg = d.pixels().map(|q| f64::from(q.0[0]) * 255.0 / f64::from(n - 1)).sum::<f64>() / 4096.0;
            assert!((avg - 128.0).abs() < 6.0, "{p:?}: {avg}");
        }
    }

    #[test]
    fn every_palette_encodes() {
        let img = gradient(300, 200);
        for p in Palette::ALL {
            let e = photo_screen(&img, 120, 90, Fit::Cover, p);
            assert!(!e.bytes.is_empty(), "{p:?}");
            if e.mime == "image/png" {
                let info = decode(&e);
                assert_eq!((info.width, info.height), (120, 90), "{p:?}");
            } else {
                assert_eq!(image::load_from_memory(&e.bytes).unwrap().width(), 120);
            }
            assert_eq!(Palette::parse(p.as_str()), Some(p));
        }
        let six = photo_screen(&img, 50, 50, Fit::Cover, Palette::Spectra6);
        assert_eq!(decode(&six).color_type, png::ColorType::Indexed);
    }

    #[test]
    fn photos_turn_upright_and_shrink() {
        let mut big = Vec::new();
        DynamicImage::ImageRgb8(gradient(3000, 1000))
            .write_to(&mut Cursor::new(&mut big), image::ImageFormat::Png)
            .unwrap();
        let p = load_photo(&big).unwrap();
        assert_eq!(p.dimensions(), (2048, 683));
        assert!(load_photo(b"not a picture").is_err());
        let kept = encode_jpeg(&p, 90);
        assert_eq!(decode_kept(&kept).unwrap().dimensions(), (2048, 683));
    }

    #[test]
    fn gray_screens_stay_crisp() {
        let mut g = GrayImage::from_pixel(16, 16, Luma([255]));
        g.put_pixel(3, 3, Luma([0]));
        g.put_pixel(4, 3, Luma([100]));
        for p in Palette::ALL {
            let e = gray_screen(&g, p);
            assert!(!e.bytes.is_empty(), "{p:?}");
        }
        let levels = {
            let e = gray_screen(&g, Palette::Gray4);
            let mut d = png::Decoder::new(Cursor::new(e.bytes)).read_info().unwrap();
            let mut buf = vec![0; d.output_buffer_size().unwrap()];
            d.next_frame(&mut buf).unwrap();
            buf
        };
        // Row 3: pixels 0..4 are 2 bits each: white (3), white, white, black (0).
        assert_eq!(levels[3 * 4], 0b1111_1100);
    }
}
