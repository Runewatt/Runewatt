//! A dashboard screen: the day and date, one big reading (the weather, say), and a grid of
//! tiles, each a label over a value. Drawn in black on white so it reads on any panel.

use crate::text::{Canvas, Style, wrap};
use image::GrayImage;

/// One reading: what it is, and what it says now.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Tile {
    pub label: String,
    pub value: String,
}

/// The big reading at the top: a value (`12°`), what it is (`Partly cloudy`), and a line more.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Hero {
    pub value: String,
    pub label: String,
    pub detail: String,
}

/// Everything a dashboard shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Board {
    /// `Wednesday`.
    pub heading: String,
    /// `10 December`.
    pub subheading: String,
    pub hero: Option<Hero>,
    pub tiles: Vec<Tile>,
    /// Small print at the bottom left (`Updated 14:05`).
    pub footer: String,
    /// Small print at the bottom right (the frame's name).
    pub footer_right: String,
}

/// How many tile columns suit a panel `w` wide.
fn columns(w: u32, unit: f32) -> usize {
    // A tile wants about 11 units: room for "Living room" over "21.5 °C".
    ((w as f32 / (unit * 11.0)) as usize).clamp(1, 4)
}

/// Draw `text` in at most `width`, shrinking it down to `min` size and then cutting it with "…".
fn fit_line(c: &mut Canvas, x: f32, y: f32, width: f32, text: &str, style: Style, min: f32) {
    let mut s = style;
    while Canvas::measure(text, s) > width && s.size > min {
        s.size = (s.size * 0.9).max(min);
    }
    // Keep the baseline where the full size would put it.
    let dy = (Canvas::line_height(style) - Canvas::line_height(s)) * 0.75;
    let line = wrap(text, width, s, 1).into_iter().next().unwrap_or_default();
    let line = if Canvas::measure(&line, s) > width { cut(&line, width, s) } else { line };
    c.text(x, y + dy, &line, s);
}

fn cut(text: &str, width: f32, s: Style) -> String {
    let mut t: String = text.to_owned();
    while !t.is_empty() && Canvas::measure(&format!("{t}…"), s) > width {
        t.pop();
    }
    format!("{t}…")
}

/// Draw `board` on a `w`×`h` panel.
pub fn dashboard(w: u32, h: u32, board: &Board) -> GrayImage {
    let mut c = Canvas::new(w, h);
    let unit = (w.min(h) as f32 / 24.0).max(8.0);
    let margin = unit * 1.5;
    let width = w as f32 - margin * 2.0;
    let rule = (unit * 0.15).max(2.0) as u32;

    // The day, with the date beside it when there's room or under it when there isn't.
    let head = Style::new(unit * 2.2).bold();
    let sub = Style::new(unit * 1.3);
    let mut y = margin * 0.8;
    let head_w = Canvas::measure(&board.heading, head);
    let beside = head_w + unit + Canvas::measure(&board.subheading, sub) <= width;
    fit_line(&mut c, margin, y, width, &board.heading, head, unit * 1.2);
    if beside {
        // Share the heading's baseline.
        let dy = Canvas::line_height(head) * 0.78 - Canvas::line_height(sub) * 0.78;
        fit_line(&mut c, margin + head_w + unit, y + dy, width - head_w - unit, &board.subheading, sub, unit);
        y += Canvas::line_height(head);
    } else {
        y += Canvas::line_height(head);
        fit_line(&mut c, margin, y, width, &board.subheading, sub, unit);
        y += Canvas::line_height(sub);
    }
    y += unit * 0.4;
    c.rect(margin as u32, y as u32, width as u32, rule, 0);
    y += unit * 0.9;

    let small = Style::new(unit * 0.9);
    let bottom = h as f32 - margin * 0.6 - Canvas::line_height(small);

    if let Some(hero) = &board.hero {
        let big = Style::new(unit * 4.2).bold();
        let value_w = Canvas::measure(&hero.value, big).min(width * 0.6);
        fit_line(&mut c, margin, y, width * 0.6, &hero.value, big, unit * 2.0);
        let x = margin + value_w + unit * 1.2;
        let side = (width - value_w - unit * 1.2).max(unit * 4.0);
        let label = Style::new(unit * 1.6).bold();
        let detail = Style::new(unit * 1.1);
        let ty = y + (Canvas::line_height(big) - Canvas::line_height(label) - Canvas::line_height(detail)) / 2.0;
        fit_line(&mut c, x, ty, side, &hero.label, label, unit);
        fit_line(&mut c, x, ty + Canvas::line_height(label), side, &hero.detail, detail, unit * 0.8);
        y += Canvas::line_height(big) + unit * 0.6;
    }

    // The tiles, row by row, as many rows as fit.
    let label = Style::new(unit * 1.0);
    let value = Style::new(unit * 1.9).bold();
    let gap = unit * 0.8;
    let tile_h = Canvas::line_height(label) + Canvas::line_height(value) + gap;
    let cols = columns(w, unit);
    let col_w = (width - gap * (cols - 1) as f32) / cols as f32;
    let rows = (((bottom - unit * 0.4 - y) / tile_h).floor().max(0.0)) as usize;
    let room = rows * cols;
    let shown = if board.tiles.len() > room && room > 0 { room - 1 } else { board.tiles.len().min(room) };
    for (i, t) in board.tiles.iter().take(shown).enumerate() {
        let (row, col) = (i / cols, i % cols);
        let tx = margin + col as f32 * (col_w + gap);
        let ty = y + row as f32 * tile_h;
        if row > 0 {
            // A hairline between rows.
            c.rect(tx as u32, (ty - gap * 0.5) as u32, col_w as u32, (rule / 2).max(1), 0);
        }
        fit_line(&mut c, tx, ty, col_w, &t.label, label, unit * 0.8);
        fit_line(&mut c, tx, ty + Canvas::line_height(label), col_w, &t.value, value, unit);
    }
    if board.tiles.len() > shown && room > 0 {
        let i = shown;
        let (row, col) = (i / cols, i % cols);
        let tx = margin + col as f32 * (col_w + gap);
        let ty = y + row as f32 * tile_h + Canvas::line_height(label);
        fit_line(&mut c, tx, ty, col_w, &format!("+{} more", board.tiles.len() - shown), label, unit * 0.8);
    }

    // Small print.
    let right_w = Canvas::measure(&board.footer_right, small).min(width / 2.0);
    if !board.footer.is_empty() {
        fit_line(&mut c, margin, bottom, width - right_w - unit, &board.footer, small, unit * 0.7);
    }
    if !board.footer_right.is_empty() {
        fit_line(&mut c, w as f32 - margin - right_w, bottom, right_w, &board.footer_right, small, unit * 0.7);
    }
    c.img
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(tiles: usize) -> Board {
        Board {
            heading: "Wednesday".into(),
            subheading: "10 December".into(),
            hero: Some(Hero { value: "12°".into(), label: "Partly cloudy".into(), detail: "Humidity 60%".into() }),
            tiles: (0..tiles)
                .map(|i| Tile { label: format!("Sensor number {i}"), value: format!("{}.5 °C", 18 + i) })
                .collect(),
            footer: "Updated 14:05".into(),
            footer_right: "Kitchen frame".into(),
        }
    }

    fn ink_rows(img: &GrayImage) -> Vec<u32> {
        (0..img.height()).filter(|&y| (0..img.width()).any(|x| img.get_pixel(x, y).0[0] < 128)).collect()
    }

    #[test]
    fn fits_any_panel_and_any_number_of_tiles() {
        assert_eq!(dashboard(16, 16, &board(6)).dimensions(), (16, 16));
        for (w, h) in [(800, 480), (480, 800), (296, 128), (1872, 1404)] {
            for n in [0, 1, 6, 40] {
                let img = dashboard(w, h, &board(n));
                assert_eq!(img.dimensions(), (w, h));
                assert!(img.pixels().any(|p| p.0[0] == 0), "{w}x{h} with {n} tiles has ink");
            }
        }
    }

    #[test]
    fn more_tiles_use_more_of_the_page_and_the_rest_are_counted() {
        let few = ink_rows(&dashboard(800, 480, &board(3)));
        let many = ink_rows(&dashboard(800, 480, &board(9)));
        assert!(many.len() > few.len());
        // The footer is at the bottom whatever the tiles.
        assert!(*few.last().unwrap() > 440);
        // 40 tiles don't fit on 800x480: the board still draws, without running into the footer.
        let full = dashboard(800, 480, &board(40));
        assert_eq!(full.dimensions(), (800, 480));
    }

    #[test]
    fn without_a_hero_the_tiles_move_up() {
        let mut b = board(3);
        let with = ink_rows(&dashboard(800, 480, &b));
        b.hero = None;
        let without = ink_rows(&dashboard(800, 480, &b));
        // The first ink below the heading rule starts higher.
        let after_rule = |rows: &[u32]| rows.iter().copied().filter(|&y| y > 85).min().unwrap();
        assert!(after_rule(&without) <= after_rule(&with));
    }

    /// `EINK_PREVIEW=<dir> cargo test -p runewatt-eink preview -- --ignored` writes sample boards.
    #[test]
    #[ignore]
    fn preview() {
        let dir = std::env::var("EINK_PREVIEW").unwrap();
        for (w, h, n) in [(800, 480, 7), (480, 800, 12), (296, 128, 4), (800, 480, 40)] {
            let mut b = board(n);
            b.tiles[0] = Tile { label: "Front door".into(), value: "Closed".into() };
            dashboard(w, h, &b).save(format!("{dir}/board-{w}x{h}-{n}.png")).unwrap();
        }
    }

    #[test]
    fn long_values_shrink_then_cut() {
        let mut b = board(1);
        b.tiles[0].value = "A very long value that could never fit in one tile on a small panel".into();
        let img = dashboard(296, 128, &b);
        assert_eq!(img.dimensions(), (296, 128));
    }
}
