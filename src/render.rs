//! LibreOffice's PDF of a deck → pictures and measurements, inside the
//! component: each page rasterized with hayro and encoded as PNG, a
//! contact sheet of up to 12 slides, and the rendered text lines (boxes in
//! points, with their letters) the overflow check reads.

use std::sync::Arc;

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterSettings, SoftMask,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, BezPath, Rect, Shape as _};
use hayro::vello_cpu::Pixmap;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};

use crate::checks::{Page, TextLine};

pub struct Doc {
    pdf: Pdf,
}

impl Doc {
    pub fn open(bytes: Vec<u8>) -> Result<Doc, String> {
        let pdf =
            Pdf::new(Arc::new(bytes)).map_err(|e| format!("the PDF can't be read ({e:?})"))?;
        Ok(Doc { pdf })
    }

    pub fn pages(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Page `i` (0-based) `width` pixels wide, as straight RGBA. A page with
    /// more text than `GLYPHS_DRAW_MAX` letters is refused: the rasterizer's
    /// memory grows with them (about 170 MB at 60,000), past the component's.
    pub fn rgba(&self, i: usize, width: u32) -> Result<(u32, u32, Vec<u8>), String> {
        let letters = self.letters(i);
        if letters > GLYPHS_DRAW_MAX {
            return Err(format!(
                "too much text on the page to draw (about {letters} letters)"
            ));
        }
        let pages = self.pdf.pages();
        let page = pages.get(i).ok_or("no such page")?;
        let (w, _) = page.render_dimensions();
        let scale = width as f32 / w.max(1.0);
        let cache = RenderCache::new();
        let pixmap = render(
            page,
            &cache,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                ..Default::default()
            },
        );
        Ok(straight(pixmap))
    }

    /// How many letters page `i` draws (counted up to the collector's cap).
    pub fn letters(&self, i: usize) -> usize {
        self.measure(i)
            .lines
            .iter()
            .map(|l| l.text.chars().count())
            .sum()
    }

    /// The text lines LibreOffice drew on page `i`, in points (y down).
    pub fn measure(&self, i: usize) -> Page {
        let pages = self.pdf.pages();
        let Some(page) = pages.get(i) else {
            return Page::default();
        };
        let (w, h) = page.render_dimensions();
        let transform = page.initial_transform(true).to_kurbo();
        let cache = hayro::hayro_interpret::InterpreterCache::new();
        let mut ctx = Context::new(
            transform,
            Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut collector = Collector::default();
        interpret_page(page, &mut ctx, &mut collector);
        Page {
            w: f64::from(w),
            h: f64::from(h),
            lines: collector.lines(),
        }
    }

    /// Every font the PDF names (`/BaseFont`), as written.
    pub fn fonts(bytes: &[u8]) -> Vec<String> {
        let key = b"/BaseFont";
        let mut out: Vec<String> = Vec::new();
        let mut i = 0;
        while let Some(at) = find(&bytes[i..], key) {
            let mut j = i + at + key.len();
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'/') {
                j += 1;
            }
            let start = j;
            while j < bytes.len() && !b" /<>[]()\r\n\t".contains(&bytes[j]) {
                j += 1;
            }
            let name = String::from_utf8_lossy(&bytes[start..j]).into_owned();
            if !name.is_empty() && !out.contains(&name) && out.len() < 64 {
                out.push(name);
            }
            i = j;
        }
        out
    }
}

/// The program that wrote the PDF (`/Producer` in its info dictionary, as
/// a literal or a UTF-16 hex string): `LibreOffice 26.8.2.2 (AARCH64)`.
pub fn producer(bytes: &[u8]) -> Option<String> {
    let key = b"/Producer";
    let mut from = 0;
    while let Some(at) = find(&bytes[from..], key) {
        let mut i = from + at + key.len();
        from = i;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        match bytes.get(i) {
            Some(b'(') => {
                let end = bytes[i..].iter().position(|b| *b == b')')?;
                let s = String::from_utf8_lossy(&bytes[i + 1..i + end]).into_owned();
                return Some(s.chars().take(80).collect());
            }
            Some(b'<') => {
                let end = bytes[i..].iter().position(|b| *b == b'>')?;
                let hex: Vec<u8> = bytes[i + 1..i + end]
                    .chunks(2)
                    .filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
                    .collect();
                let s = if hex.starts_with(&[0xFE, 0xFF]) {
                    let units: Vec<u16> = hex[2..]
                        .chunks(2)
                        .filter(|c| c.len() == 2)
                        .map(|c| u16::from_be_bytes([c[0], c[1]]))
                        .collect();
                    String::from_utf16_lossy(&units)
                } else {
                    String::from_utf8_lossy(&hex).into_owned()
                };
                return Some(s.chars().take(80).collect());
            }
            _ => continue,
        }
    }
    None
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// A pixmap's premultiplied pixels made straight (PNG wants straight).
fn straight(pixmap: Pixmap) -> (u32, u32, Vec<u8>) {
    let (w, h) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    let mut data = pixmap.data_as_u8_slice().to_vec();
    for px in data.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    (w, h, data)
}

pub fn png(w: u32, h: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// `rgba` (w × h) scaled down to `tw` wide by box averaging.
pub fn shrink(w: u32, h: u32, rgba: &[u8], tw: u32) -> (u32, u32, Vec<u8>) {
    let tw = tw.min(w).max(1);
    let th = ((u64::from(h) * u64::from(tw)) / u64::from(w.max(1))).max(1) as u32;
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for ty in 0..th {
        let y0 = ty * h / th;
        let y1 = ((ty + 1) * h / th).max(y0 + 1).min(h);
        for tx in 0..tw {
            let x0 = tx * w / tw;
            let x1 = ((tx + 1) * w / tw).max(x0 + 1).min(w);
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += u32::from(rgba[i + c]);
                    }
                    n += 1;
                }
            }
            let o = ((ty * tw + tx) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (acc[c] / n.max(1)) as u8;
            }
        }
    }
    (tw, th, out)
}

/// A contact sheet: `cells` (slide number, thumbnail) in a 4-wide grid on
/// a neutral ground, each numbered in its top-left corner.
pub struct Sheet {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    cols: u32,
    cell_w: u32,
    cell_h: u32,
}

pub const SHEET_COLS: u32 = 4;
pub const SHEET_ROWS: u32 = 3;
const GAP: u32 = 16;
/// Room above each slide for its number, so it never covers the slide.
const LABEL: u32 = 26;
const GROUND: [u8; 3] = [0xE6, 0xE8, 0xEC];
const EDGE: [u8; 3] = [0xC4, 0xC9, 0xD1];
const INK: [u8; 3] = [0x3F, 0x45, 0x4F];

impl Sheet {
    /// A sheet for `count` slides: up to 4 a row (fewer for a short deck),
    /// on a light neutral ground.
    pub fn new(width: u32, aspect: f64, count: u32) -> Sheet {
        let cols = count.clamp(1, SHEET_COLS);
        let rows = count.div_ceil(cols).clamp(1, SHEET_ROWS);
        Sheet::grid(width, aspect, cols, rows)
    }

    /// A sheet of `cols` × `rows` cells.
    pub fn grid(width: u32, aspect: f64, cols: u32, rows: u32) -> Sheet {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let cell_w = (width - GAP * (cols + 1)) / cols;
        let cell_h = (f64::from(cell_w) / aspect).round() as u32;
        let h = GAP + rows * (LABEL + cell_h + GAP);
        let mut rgba = vec![0u8; (width * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            *px = [GROUND[0], GROUND[1], GROUND[2], 0xFF];
        }
        Sheet {
            w: width,
            h,
            rgba,
            cols,
            cell_w,
            cell_h,
        }
    }

    pub fn cell_width(&self) -> u32 {
        self.cell_w
    }

    /// Put the `slot`-th thumbnail (already `cell_width` wide) in place.
    pub fn put(&mut self, slot: u32, number: usize, tw: u32, th: u32, thumb: &[u8]) {
        self.put_labelled(slot, &number.to_string(), tw, th, thumb);
    }

    pub fn cols(&self) -> u32 {
        self.cols
    }

    /// Put a thumbnail with a label of digits and `·` above it (`5·2`).
    pub fn put_labelled(&mut self, slot: u32, label: &str, tw: u32, th: u32, thumb: &[u8]) {
        let (col, row) = (slot % self.cols, slot / self.cols);
        let ox = GAP + col * (self.cell_w + GAP);
        let oy = GAP + row * (LABEL + self.cell_h + GAP) + LABEL;
        let stride = tw;
        let (tw, th) = (tw.min(self.cell_w), th.min(self.cell_h));
        // A hairline around the slide, so a white slide reads as a page.
        self.fill(ox - 1, oy - 1, tw + 2, th + 2, EDGE);
        for y in 0..th {
            for x in 0..tw {
                let s = ((y * stride + x) * 4) as usize;
                let d = (((oy + y) * self.w + ox + x) * 4) as usize;
                let a = u32::from(thumb[s + 3]);
                for c in 0..3 {
                    // Over white: a transparent page is a white slide.
                    self.rgba[d + c] =
                        ((u32::from(thumb[s + c]) * a + 255 * (255 - a)) / 255) as u8;
                }
                self.rgba[d + 3] = 255;
            }
        }
        self.label(ox, oy - LABEL + 4, label);
    }

    /// The label above its slide, in a 5×7 bitmap face at 2× (digits and
    /// `·`; anything else is a gap).
    fn label(&mut self, x: u32, y: u32, text: &str) {
        let glyphs: Vec<usize> = text
            .chars()
            .map(|c| match c {
                '0'..='9' => c as usize - '0' as usize,
                '·' => 10,
                _ => 11,
            })
            .collect();
        let scale = 2;
        for (k, d) in glyphs.iter().enumerate() {
            let gx = x + k as u32 * (6 * scale);
            for (row, bits) in DIGITS[*d].iter().enumerate() {
                for col in 0..5 {
                    if bits & (0b10000 >> col) != 0 {
                        self.fill(gx + col * scale, y + row as u32 * scale, scale, scale, INK);
                    }
                }
            }
        }
    }

    fn fill(&mut self, x: u32, y: u32, w: u32, h: u32, rgb: [u8; 3]) {
        for yy in y..(y + h).min(self.h) {
            for xx in x..(x + w).min(self.w) {
                let d = ((yy * self.w + xx) * 4) as usize;
                self.rgba[d..d + 3].copy_from_slice(&rgb);
                self.rgba[d + 3] = 255;
            }
        }
    }
}

const DIGITS: [[u8; 7]; 12] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ],
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
    ],
    [
        0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ],
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ],
    [0, 0, 0, 0b01100, 0b01100, 0, 0],
    [0; 7],
];

/// A PNG as straight RGBA.
pub fn decode_png(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width, info.height);
    let data = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Err("an indexed PNG".into()),
    };
    Ok((w, h, rgba))
}

/// One drawn glyph: its box in page points and its text.
struct GlyphBox {
    rect: Rect,
    text: String,
    run: usize,
}

/// A device that draws nothing and keeps where text went.
#[derive(Default)]
struct Collector {
    glyphs: Vec<GlyphBox>,
    runs: usize,
}

const GLYPHS_MAX: usize = 60_000;
/// Letters a page may draw and still be rasterized in the component.
pub const GLYPHS_DRAW_MAX: usize = 12_000;

impl Collector {
    /// Glyphs joined into lines: the same run (or a neighbour on the same
    /// baseline), close enough to be one line of a paragraph.
    fn lines(mut self) -> Vec<TextLine> {
        self.glyphs.sort_by(|a, b| {
            a.rect
                .y1
                .total_cmp(&b.rect.y1)
                .then(a.rect.x0.total_cmp(&b.rect.x0))
        });
        let mut lines: Vec<(TextLine, usize, f64)> = Vec::new();
        'glyph: for g in &self.glyphs {
            let height = (g.rect.y1 - g.rect.y0).max(1.0);
            for (line, run, base) in lines.iter_mut().rev().take(8) {
                let same_base = (g.rect.y1 - *base).abs() < height * 0.45;
                let near = g.rect.x0 - line.x1 < height * 1.6 && g.rect.x1 > line.x0 - height;
                if same_base && (near || *run == g.run) {
                    let gap = g.rect.x0 - line.x1;
                    if gap > height * 0.2 && !line.text.ends_with(' ') {
                        line.text.push(' ');
                    }
                    line.text.push_str(&g.text);
                    line.x0 = line.x0.min(g.rect.x0);
                    line.x1 = line.x1.max(g.rect.x1);
                    line.y0 = line.y0.min(g.rect.y0);
                    line.y1 = line.y1.max(g.rect.y1);
                    continue 'glyph;
                }
            }
            lines.push((
                TextLine {
                    x0: g.rect.x0,
                    y0: g.rect.y0,
                    x1: g.rect.x1,
                    y1: g.rect.y1,
                    text: g.text.clone(),
                },
                g.run,
                g.rect.y1,
            ));
        }
        lines.into_iter().map(|(l, _, _)| l).collect()
    }
}

impl<'a> Device<'a> for Collector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        self.runs += 1;
        for g in run.glyphs() {
            if self.glyphs.len() >= GLYPHS_MAX {
                return;
            }
            let t: Affine = props.transform * g.transform();
            // The glyph's em box (1000 units, descender to ascender), so a
            // space or a dot still has a line's height.
            let em = Rect::new(0.0, -220.0, advance(g), 900.0);
            let rect = t.transform_rect_bbox(em);
            let text = match g.as_unicode() {
                Some(hayro::hayro_interpret::hayro_cmap::BfString::Char(c)) => c.to_string(),
                Some(hayro::hayro_interpret::hayro_cmap::BfString::String(s)) => s,
                None => String::new(),
            };
            if text.trim().is_empty() {
                continue;
            }
            self.glyphs.push(GlyphBox {
                rect,
                text,
                run: self.runs,
            });
        }
    }
}

/// A glyph's advance in 1000-unit space (its outline's width otherwise).
fn advance(g: &Glyph<'_>) -> f64 {
    match g {
        Glyph::Outline(o) => o
            .advance_width()
            .map(f64::from)
            .unwrap_or_else(|| o.outline().bounding_box().width().max(500.0)),
        Glyph::Type3(_) => 500.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_averages_and_keeps_the_aspect() {
        let (w, h) = (4, 2);
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| [if i % 2 == 0 { 0 } else { 200 }, 0, 0, 255])
            .collect();
        let (tw, th, out) = shrink(w, h, &rgba, 2);
        assert_eq!((tw, th), (2, 1));
        assert_eq!(out[0], 100);
    }

    #[test]
    fn a_sheet_numbers_its_cells() {
        let mut sheet = Sheet::new(800, 16.0 / 9.0, 5);
        let cw = sheet.cell_width();
        let thumb = vec![255u8; (cw * 10 * 4) as usize];
        sheet.put(4, 12, cw, 10, &thumb);
        // Two rows of cells for five slides.
        assert!(sheet.h > 2 * (cw * 9 / 16));
        assert!(!png(sheet.w, sheet.h, &sheet.rgba).unwrap().is_empty());
    }

    #[test]
    fn a_labelled_grid_draws_and_reads_back() {
        let mut sheet = Sheet::grid(400, 16.0 / 9.0, 3, 2);
        let cw = sheet.cell_width();
        let thumb = vec![200u8; (cw * 10 * 4) as usize];
        sheet.put_labelled(4, "12·3", cw, 10, &thumb);
        let png = png(sheet.w, sheet.h, &sheet.rgba).unwrap();
        let (w, h, rgba) = decode_png(&png).unwrap();
        assert_eq!((w, h), (sheet.w, sheet.h));
        assert_eq!(rgba, sheet.rgba);
        assert_eq!(sheet.cols(), 3);
    }

    #[test]
    fn the_producer_is_read_as_literal_or_utf16() {
        assert_eq!(
            producer(b"<</Producer (LibreOffice 7.6)>>").as_deref(),
            Some("LibreOffice 7.6")
        );
        assert_eq!(
            producer(b"<</Creator<FEFF0049>/Producer<FEFF004C004F002000320036>>>").as_deref(),
            Some("LO 26")
        );
        assert_eq!(producer(b"no info"), None);
    }

    #[test]
    fn base_fonts_are_listed_once() {
        let pdf = b"<< /Type /Font /BaseFont /ABCDEF+Carlito-Bold >> << /BaseFont/BCDEFG+LiberationSans >> << /BaseFont /ABCDEF+Carlito-Bold >>";
        assert_eq!(
            Doc::fonts(pdf),
            vec!["ABCDEF+Carlito-Bold", "BCDEFG+LiberationSans"]
        );
    }
}
