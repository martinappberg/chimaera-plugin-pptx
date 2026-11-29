//! A contact sheet: icons drawn in a numbered grid on white, as one PNG, so an
//! agent can look at candidates and pick one by number.
//!
//! Bounded: at most 24 cells in at most 6 columns of 128 px, so the largest
//! sheet is 768 × 512 RGB (1.2 MB of pixels). Each thumbnail is 96 px, drawn by
//! `deck_svgshape::raster::thumbnail` under its limits; an SVG that fails to
//! draw gets a grey placeholder with a cross instead of failing the sheet.
//! Digits come from a built-in 3 × 5 bitmap font, so no font file is read.

use deck_svgshape::raster::{thumbnail, Pixels};

/// The most cells one sheet holds.
pub const CELLS_MAX: usize = 24;
/// The most columns.
pub const COLUMNS_MAX: usize = 6;
/// A cell's side in pixels.
pub const CELL: u32 = 128;
/// A thumbnail's side in pixels, centred in its cell.
pub const THUMB: u32 = 96;

const WHITE: [u8; 3] = [255, 255, 255];
const BORDER: [u8; 3] = [224, 224, 224];
const DIGIT_INK: [u8; 3] = [68, 68, 68];
const PLACEHOLDER: [u8; 3] = [232, 232, 232];
const PLACEHOLDER_INK: [u8; 3] = [176, 176, 176];
const DIGIT_SCALE: u32 = 3;
const DIGIT_AT: u32 = 5;

/// Digits 0 to 9, 3 × 5 pixels each, one row per entry, high bit on the left.
const FONT: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// One icon on the sheet: its number (shown in the corner) and its SVG text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub number: u32,
    pub svg: String,
}

/// The sheet as PNG bytes: one numbered 128 px cell per icon, at most 6 columns and 24 cells.
pub fn contact_sheet(cells: &[Cell]) -> Result<Vec<u8>, String> {
    let thumbs: Vec<(u32, Option<Pixels>)> = cells
        .iter()
        .map(|c| (c.number, thumbnail(&c.svg, THUMB, None).ok()))
        .collect();
    let (w, h, rgb) = compose(&thumbs)?;
    encode(w, h, &rgb)
}

/// The sheet's pixels (RGB, row by row) from thumbnails already drawn; None draws a placeholder.
pub fn compose(cells: &[(u32, Option<Pixels>)]) -> Result<(u32, u32, Vec<u8>), String> {
    if cells.is_empty() {
        return Err("a contact sheet needs at least one icon".into());
    }
    if cells.len() > CELLS_MAX {
        return Err(format!(
            "a contact sheet shows at most {CELLS_MAX} icons; {} were given",
            cells.len()
        ));
    }
    let cols = cells.len().min(COLUMNS_MAX) as u32;
    let rows = cells.len().div_ceil(COLUMNS_MAX) as u32;
    let mut c = Canvas {
        w: cols * CELL,
        h: rows * CELL,
        rgb: Vec::new(),
    };
    c.rgb = WHITE.repeat((c.w * c.h) as usize);
    for (k, (number, thumb)) in cells.iter().enumerate() {
        let x0 = (k as u32 % cols) * CELL;
        let y0 = (k as u32 / cols) * CELL;
        c.frame(x0, y0, CELL, CELL, BORDER);
        let off = (CELL - THUMB) / 2;
        match thumb {
            Some(p) if fits(p) => c.blend(x0 + off, y0 + off, p),
            // No pixels, or a buffer that is not the size the cell says: a
            // placeholder, never a read past the buffer.
            _ => c.placeholder(x0 + off, y0 + off, THUMB),
        }
        c.number(x0 + DIGIT_AT, y0 + DIGIT_AT, *number);
    }
    Ok((c.w, c.h, c.rgb))
}

/// Whether a thumbnail's buffer holds exactly `w × h` RGBA pixels, in
/// arithmetic that cannot wrap (`compose` is public: any sizes reach it).
fn fits(p: &Pixels) -> bool {
    p.w > 0
        && p.h > 0
        && (p.w as usize)
            .checked_mul(p.h as usize)
            .and_then(|n| n.checked_mul(4))
            == Some(p.rgba.len())
}

fn encode(w: u32, h: u32, rgb: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc
        .write_header()
        .map_err(|e| format!("the contact sheet could not be encoded: {e}"))?;
    writer
        .write_image_data(rgb)
        .map_err(|e| format!("the contact sheet could not be encoded: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("the contact sheet could not be encoded: {e}"))?;
    Ok(out)
}

struct Canvas {
    w: u32,
    h: u32,
    rgb: Vec<u8>,
}

impl Canvas {
    fn set(&mut self, x: u32, y: u32, c: [u8; 3]) {
        if x < self.w && y < self.h {
            let k = ((y * self.w + x) * 3) as usize;
            self.rgb[k..k + 3].copy_from_slice(&c);
        }
    }

    fn fill(&mut self, x: u32, y: u32, w: u32, h: u32, c: [u8; 3]) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.set(xx, yy, c);
            }
        }
    }

    fn frame(&mut self, x: u32, y: u32, w: u32, h: u32, c: [u8; 3]) {
        self.fill(x, y, w, 1, c);
        self.fill(x, y + h - 1, w, 1, c);
        self.fill(x, y, 1, h, c);
        self.fill(x + w - 1, y, 1, h, c);
    }

    /// Straight RGBA over white, clipped to the thumbnail box.
    fn blend(&mut self, x0: u32, y0: u32, p: &Pixels) {
        let (pw, ph) = (p.w.min(THUMB), p.h.min(THUMB));
        let (dx, dy) = ((THUMB - pw) / 2, (THUMB - ph) / 2);
        for y in 0..ph {
            for x in 0..pw {
                let k = (y as usize * p.w as usize + x as usize) * 4;
                let a = u32::from(p.rgba[k + 3]);
                if a == 0 {
                    continue;
                }
                let mix = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
                let c = [mix(p.rgba[k]), mix(p.rgba[k + 1]), mix(p.rgba[k + 2])];
                self.set(x0 + dx + x, y0 + dy + y, c);
            }
        }
    }

    /// A light grey box with a cross: the icon could not be drawn.
    fn placeholder(&mut self, x0: u32, y0: u32, side: u32) {
        self.fill(x0, y0, side, side, PLACEHOLDER);
        self.frame(x0, y0, side, side, PLACEHOLDER_INK);
        for t in 0..side {
            for d in 0..2 {
                let u = (t + d).min(side - 1);
                self.set(x0 + u, y0 + t, PLACEHOLDER_INK);
                self.set(x0 + side - 1 - u, y0 + t, PLACEHOLDER_INK);
            }
        }
    }

    fn number(&mut self, x0: u32, y0: u32, n: u32) {
        let digits = n.to_string();
        let advance = 4 * DIGIT_SCALE;
        for (k, ch) in digits.bytes().enumerate() {
            let glyph = FONT[(ch - b'0') as usize];
            let gx = x0 + k as u32 * advance;
            for (row, bits) in glyph.iter().enumerate() {
                for col in 0..3u32 {
                    if bits >> (2 - col) & 1 == 1 {
                        self.fill(
                            gx + col * DIGIT_SCALE,
                            y0 + row as u32 * DIGIT_SCALE,
                            DIGIT_SCALE,
                            DIGIT_SCALE,
                            DIGIT_INK,
                        );
                    }
                }
            }
        }
    }
}
