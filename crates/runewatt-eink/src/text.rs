//! Text on a grayscale canvas, in Atkinson Hyperlegible (made for legibility, which suits a
//! panel read from across the room). Latin letters only for now.

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use image::{GrayImage, Luma};
use std::sync::OnceLock;

static REGULAR: &[u8] = include_bytes!("../fonts/AtkinsonHyperlegible-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../fonts/AtkinsonHyperlegible-Bold.ttf");

fn font(bold: bool) -> &'static FontRef<'static> {
    static FONTS: OnceLock<(FontRef<'static>, FontRef<'static>)> = OnceLock::new();
    let (r, b) = FONTS.get_or_init(|| {
        // The fonts are part of this crate; a test reads both.
        (FontRef::try_from_slice(REGULAR).expect("regular font"), FontRef::try_from_slice(BOLD).expect("bold font"))
    });
    if bold { b } else { r }
}

/// A white page to draw on.
pub struct Canvas {
    pub img: GrayImage,
}

/// How text is set.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub size: f32,
    pub bold: bool,
    /// 0 is black, 255 white.
    pub ink: u8,
}

impl Style {
    pub fn new(size: f32) -> Self {
        Self { size, bold: false, ink: 0 }
    }
    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }
    pub fn ink(mut self, ink: u8) -> Self {
        self.ink = ink;
        self
    }
}

impl Canvas {
    pub fn new(w: u32, h: u32) -> Self {
        Self { img: GrayImage::from_pixel(w.max(1), h.max(1), Luma([255])) }
    }

    pub fn width(&self) -> u32 {
        self.img.width()
    }

    pub fn height(&self) -> u32 {
        self.img.height()
    }

    /// The width `text` takes.
    pub fn measure(text: &str, style: Style) -> f32 {
        let f = font(style.bold);
        let sf = f.as_scaled(PxScale::from(style.size));
        let mut w = 0.0;
        let mut prev = None;
        for c in text.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                w += sf.kern(p, id);
            }
            w += sf.h_advance(id);
            prev = Some(id);
        }
        w
    }

    /// Distance between baselines.
    pub fn line_height(style: Style) -> f32 {
        let sf = font(style.bold).as_scaled(PxScale::from(style.size));
        sf.ascent() - sf.descent() + sf.line_gap()
    }

    /// Draw one line with its top-left corner at (`x`, `y`); returns the width drawn.
    pub fn text(&mut self, x: f32, y: f32, text: &str, style: Style) -> f32 {
        let f = font(style.bold);
        let scale = PxScale::from(style.size);
        let sf = f.as_scaled(scale);
        let baseline = y + sf.ascent();
        let mut caret = x;
        let mut prev = None;
        let (w, h) = (self.img.width() as i32, self.img.height() as i32);
        for c in text.chars() {
            let id = f.glyph_id(c);
            if let Some(p) = prev {
                caret += sf.kern(p, id);
            }
            let glyph = id.with_scale_and_position(scale, point(caret, baseline));
            caret += sf.h_advance(id);
            prev = Some(id);
            let Some(outline) = f.outline_glyph(glyph) else { continue };
            let b = outline.px_bounds();
            outline.draw(|gx, gy, cover| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let p = self.img.get_pixel_mut(px as u32, py as u32);
                let cover = cover.clamp(0.0, 1.0);
                let v = f32::from(p.0[0]) * (1.0 - cover) + f32::from(style.ink) * cover;
                p.0[0] = v.round() as u8;
            });
        }
        caret - x
    }

    /// Draw `text` wrapped to `width`, at most `max_lines` (the last one ends in "…" if cut);
    /// returns the height used.
    pub fn paragraph(&mut self, x: f32, y: f32, width: f32, text: &str, style: Style, max_lines: usize) -> f32 {
        let lines = wrap(text, width, style, max_lines);
        let lh = Self::line_height(style);
        for (i, line) in lines.iter().enumerate() {
            self.text(x, y + lh * i as f32, line, style);
        }
        lh * lines.len() as f32
    }

    /// Fill a rectangle.
    pub fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, ink: u8) {
        for py in y..(y + h).min(self.img.height()) {
            for px in x..(x + w).min(self.img.width()) {
                self.img.put_pixel(px, py, Luma([ink]));
            }
        }
    }
}

/// Break `text` into lines no wider than `width`.
pub fn wrap(text: &str, width: f32, style: Style, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let candidate = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if Canvas::measure(&candidate, style) <= width || line.is_empty() {
                line = candidate;
            } else {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            }
        }
        lines.push(line);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && Canvas::measure(&format!("{last}…"), style) > width {
                last.pop();
            }
            last.push('…');
        }
    }
    lines
}

/// A screen with a heading, a few lines of text, and a small footer: what a frame shows when
/// there's no picture for it yet.
pub fn message(w: u32, h: u32, heading: &str, body: &str, footer: &str) -> GrayImage {
    let mut c = Canvas::new(w, h);
    let unit = (w.min(h) as f32 / 24.0).max(8.0);
    let margin = unit * 2.0;
    let width = w as f32 - margin * 2.0;
    let head = Style::new(unit * 2.4).bold();
    // Solid black: gray text breaks up on a black-and-white panel.
    let text = Style::new(unit * 1.25);
    let small = Style::new(unit * 0.9);
    let head_h = Canvas::line_height(head) * wrap(heading, width, head, 2).len() as f32;
    let body_h = Canvas::line_height(text) * wrap(body, width, text, 6).len() as f32;
    let total = head_h + unit + body_h;
    let mut y = ((h as f32 - total) / 2.0).max(margin * 0.75);
    // A short rule above the heading.
    c.rect(margin as u32, (y - unit * 0.9).max(0.0) as u32, (unit * 3.0) as u32, (unit * 0.3).max(2.0) as u32, 0);
    y += c.paragraph(margin, y, width, heading, head, 2) + unit;
    c.paragraph(margin, y, width, body, text, 6);
    if !footer.is_empty() {
        let fy = h as f32 - margin * 0.75 - Canvas::line_height(small);
        c.paragraph(margin, fy, width, footer, small, 1);
    }
    c.img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_and_measures() {
        let s = Style::new(32.0);
        assert!(Canvas::measure("Hello", s) > Canvas::measure("Hi", s));
        assert!(Canvas::measure("Hello", s.bold()) > 0.0);
        let mut c = Canvas::new(200, 60);
        let w = c.text(4.0, 4.0, "Hello", s);
        assert!(w > 40.0);
        assert!(c.img.pixels().any(|p| p.0[0] < 64), "some ink");
    }

    #[test]
    fn wraps_and_cuts() {
        let s = Style::new(20.0);
        let lines = wrap("one two three four five six seven eight nine ten", 80.0, s, 3);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].ends_with('…'));
        assert!(lines.iter().all(|l| Canvas::measure(l, s) <= 80.0 || !l.contains(' ')));
        assert_eq!(wrap("a\nb", 500.0, s, 5), ["a", "b"]);
    }

    #[test]
    fn message_screens_fit_any_panel() {
        for (w, h) in [(800, 480), (480, 800), (296, 128), (1872, 1404)] {
            let m = message(w, h, "No photos yet", "Add photos in Runewatt, under E-ink frames.", "Kitchen frame");
            assert_eq!(m.dimensions(), (w, h));
            assert!(m.pixels().any(|p| p.0[0] == 0));
        }
    }
}
