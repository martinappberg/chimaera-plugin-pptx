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
        let stored = self.stored(i);
        if stored > STORED_DRAW_MAX {
            return Err(format!(
                "{TOO_MUCH_DRAWING} (its drawing is {:.1} MiB as stored, at most {} MiB are drawn)",
                stored as f64 / f64::from(1u32 << 20),
                STORED_DRAW_MAX >> 20
            ));
        }
        let (letters, drawn) = self.weigh(i, width);
        if letters > GLYPHS_DRAW_MAX {
            return Err(format!(
                "too much text on the page to draw (about {letters} letters)"
            ));
        }
        if drawn > DRAWN_DRAW_MAX {
            return Err(format!(
                "{TOO_MUCH_DRAWING} (about {:.1} times what is drawn)",
                drawn / DRAWN_DRAW_MAX
            ));
        }
        self.draw(i, width)
    }

    /// Page `i` drawn `width` pixels wide, unweighed.
    fn draw(&self, i: usize, width: u32) -> Result<(u32, u32, Vec<u8>), String> {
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
        match self.collect(i, None) {
            Some((w, h, c)) => Page {
                w,
                h,
                lines: c.lines(),
            },
            None => Page::default(),
        }
    }

    /// The bytes of page `i`'s drawing as stored: its content streams and
    /// the forms it draws (and theirs, three deep), before they are
    /// inflated. A page is inflated whole to be read at all.
    pub fn stored(&self, i: usize) -> usize {
        use hayro::hayro_syntax::object::{Array, Dict, Name, Stream};
        fn forms(d: &Dict<'_>, depth: u32) -> usize {
            if depth > 3 {
                return 0;
            }
            let names: Vec<Name<'_>> = d.keys().collect();
            let mut n = 0;
            for name in names {
                let Some(s) = d.get::<Stream<'_>>(name.as_ref()) else {
                    continue;
                };
                let form = s
                    .dict()
                    .get::<Name<'_>>(b"Subtype")
                    .is_some_and(|t| t.as_ref() == b"Form");
                if form {
                    n += s.raw_data().len();
                    if let Some(x) = s
                        .dict()
                        .get::<Dict<'_>>(b"Resources")
                        .and_then(|r| r.get::<Dict<'_>>(b"XObject"))
                    {
                        n += forms(&x, depth + 1);
                    }
                }
            }
            n
        }
        let pages = self.pdf.pages();
        let Some(page) = pages.get(i) else {
            return 0;
        };
        let raw = page.raw();
        let mut n = 0;
        if let Some(s) = raw.get::<Stream<'_>>(b"Contents") {
            n += s.raw_data().len();
        } else if let Some(a) = raw.get::<Array<'_>>(b"Contents") {
            n += a
                .iter::<Stream<'_>>()
                .map(|s| s.raw_data().len())
                .sum::<usize>();
        }
        n + forms(&page.resources().x_objects, 0)
    }

    /// What drawing page `i` takes: the letters it draws and the
    /// rasterizer's tiles its paths take at `width` (`Collector::drawn`).
    pub fn weigh(&self, i: usize, width: u32) -> (usize, f64) {
        let Some((_, _, c)) = self.collect(i, Some(width)) else {
            return (0, 0.0);
        };
        let drawn = c.drawn + c.widest;
        let letters = c.lines().iter().map(|l| l.text.chars().count()).sum();
        (letters, drawn)
    }

    /// `weigh`'s tiles whatever the page stores (tests).
    #[cfg(test)]
    fn weigh_unstored(&self, i: usize, width: u32) -> f64 {
        let pages = self.pdf.pages();
        let page = &pages[i];
        let (w, h) = page.render_dimensions();
        let cache = hayro::hayro_interpret::InterpreterCache::new();
        let mut ctx = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut c = Collector {
            scale: f64::from(width) / f64::from(w).max(1.0),
            ..Collector::default()
        };
        interpret_page(page, &mut ctx, &mut c);
        c.drawn + c.widest
    }

    /// Page `i` interpreted onto a device that keeps where text went and
    /// how much it draws; its size in points.
    /// A page whose drawing is over `STORED_DRAW_MAX` as stored is not
    /// read: nothing is found on it.
    fn collect(&self, i: usize, width: Option<u32>) -> Option<(f64, f64, Collector)> {
        let pages = self.pdf.pages();
        let page = pages.get(i)?;
        let (w, h) = page.render_dimensions();
        let scale = width.map_or(1.0, |px| f64::from(px) / f64::from(w).max(1.0));
        if self.stored(i) > STORED_DRAW_MAX {
            return Some((f64::from(w), f64::from(h), Collector::default()));
        }
        let transform = page.initial_transform(true).to_kurbo();
        let cache = hayro::hayro_interpret::InterpreterCache::new();
        let mut ctx = Context::new(
            transform,
            Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut collector = Collector {
            scale,
            ..Collector::default()
        };
        interpret_page(page, &mut ctx, &mut collector);
        Some((f64::from(w), f64::from(h), collector))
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
    /// The rasterizer's tiles its paths take at `scale` pixels a point:
    /// per path, the tiles its edges cross, at most those its box holds;
    /// once for a fill and twice for a stroke (its outline's two sides).
    /// What the rasterizer's memory grows with (`DRAWN_DRAW_MAX`).
    drawn: f64,
    /// The most tiles one path crosses (held while it is drawn).
    widest: f64,
    scale: f64,
}

const GLYPHS_MAX: usize = 60_000;
/// A page that is not drawn for its vector drawing: what that means for the
/// slide (nothing) and what would be drawn instead.
const TOO_MUCH_DRAWING: &str = "too much drawing on the page to draw here: a vector figure of very many points or lines. The slide itself is unaffected and shows in PowerPoint; a PNG of the figure, or one with fewer points, is drawn here";
/// What drawing a page may take, in tiles' worth of the rasterizer's memory
/// (about 20 bytes each; `Collector::drawn`), and still be drawn in the
/// component: about 20 MiB above the picture's own 11, so about 32 MiB at
/// 1600 pixels. Measured natively on synthetic pages (`weigh_pages`):
/// drawn, a scatter of 30,000 markers (0.87 million, 15 MiB), a heat map of
/// 45,000 cells (0.57 million, 22 MiB), a trace of 30,000 points of 33
/// pixels' swing (0.98 million, 29 MiB), a slide of 25 dense freeforms
/// (0.76 million, 11 MiB); refused, a scatter of 100,000 markers (2.9
/// million, 36 MiB), a trace of 30,000 points of 200 pixels' swing (1.8
/// million, 45 MiB), a heat map of 500,000 cells (4.9 million, 108 MiB),
/// scattered polylines across a slide (2.9 million, 104 MiB).
pub const DRAWN_DRAW_MAX: f64 = 1.0e6;
/// A fill's and a stroke's edge, in tiles' worth of the rasterizer's memory.
const FILL_PIECE: f64 = 2.0;
const STROKE_PIECE: f64 = 25.0;
/// The rasterizer's tile, in pixels a side.
const TILE: f64 = 4.0;
/// A page's drawing as stored, at most, to be read and drawn: it is
/// inflated whole first (a page of three scattered drawings, 10 MiB
/// stored, needed 32 MiB at once for it; a slide of 25 dense freeforms
/// stores 0.15 MiB).
pub const STORED_DRAW_MAX: usize = 2 << 20;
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
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        let sides = match mode {
            DrawMode::Fill(_) => 1.0,
            DrawMode::Stroke(_) => 2.0,
            DrawMode::FillAndStroke(..) => 3.0,
            DrawMode::Invisible => 0.0,
        };
        if sides > 0.0 {
            // The control polygon's length: never shorter than the curve.
            let mut len = 0.0;
            let mut segs = 0.0;
            let mut at = hayro::kurbo::Point::ZERO;
            let mut start = at;
            let mut bbox = Rect::new(f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for el in props.transform * path.clone() {
                use hayro::kurbo::PathEl;
                let pts: &[hayro::kurbo::Point] = match &el {
                    PathEl::MoveTo(p) => {
                        at = *p;
                        start = *p;
                        &[]
                    }
                    PathEl::LineTo(p) => std::slice::from_ref(p),
                    PathEl::QuadTo(a, b) => &[*a, *b],
                    PathEl::CurveTo(a, b, c) => &[*a, *b, *c],
                    PathEl::ClosePath => std::slice::from_ref(&start),
                };
                for p in pts {
                    len += at.distance(*p);
                    segs += 1.0;
                    bbox = bbox.union_pt(*p);
                    at = *p;
                }
            }
            // The rasterizer makes a tile for each 4×4 pixels an edge
            // passes and keeps one per place for one path: it keeps as many
            // as the edges cross, at most as many as the path's box holds,
            // and holds all a path crosses while it draws that path.
            let k = self.scale;
            let crossed = len * k / TILE + segs;
            let boxed = if bbox.x1 >= bbox.x0 {
                (bbox.width() * k / TILE + 1.0) * (bbox.height() * k / TILE + 1.0)
            } else {
                0.0
            };
            // And what each piece costs drawn: a fill's edge, and a
            // stroke's, which is outlined with its joins first (measured:
            // a trace of 30,000 points took 18 MiB more than its tiles).
            let pieces = match mode {
                DrawMode::Fill(_) => FILL_PIECE,
                DrawMode::Stroke(_) => STROKE_PIECE,
                DrawMode::FillAndStroke(..) => FILL_PIECE + STROKE_PIECE,
                DrawMode::Invisible => 0.0,
            };
            self.drawn += crossed.min(boxed) * sides + segs * pieces;
            self.widest = self.widest.max(crossed * sides);
        }
    }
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

    /// A PDF of one page per content stream, 960 × 540 points.
    fn pdf_of(pages: &[String]) -> Vec<u8> {
        pdf_with(pages, false)
    }

    /// As `pdf_of`, the content streams deflated when `deflate`.
    fn pdf_with(pages: &[String], deflate: bool) -> Vec<u8> {
        let n = pages.len();
        let mut objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            format!(
                "<< /Type /Pages /Count {n} /Kids [{}] >>",
                (0..n)
                    .map(|i| format!("{} 0 R", 3 + 2 * i))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .into_bytes(),
        ];
        for (i, c) in pages.iter().enumerate() {
            objs.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 960 540] /Contents {} 0 R >>",
                    4 + 2 * i
                )
                .into_bytes(),
            );
            let (body, filter) = if deflate {
                (
                    miniz_oxide::deflate::compress_to_vec_zlib(c.as_bytes(), 6),
                    " /Filter /FlateDecode",
                )
            } else {
                (c.as_bytes().to_vec(), "")
            };
            let mut o = format!("<< /Length {}{filter} >>\nstream\n", body.len()).into_bytes();
            o.extend_from_slice(&body);
            o.extend_from_slice(b"\nendstream");
            objs.push(o);
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut at = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            at.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for a in at {
            out.extend_from_slice(format!("{a:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    struct Rng(u64);
    impl Rng {
        fn f(&mut self, n: f64) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % 1_000_000) as f64 / 1_000_000.0 * n
        }
    }

    /// A vector scatter of `n` round markers (r 1.5 pt), filled.
    fn scatter(n: usize) -> String {
        let mut r = Rng(3);
        let mut c = String::from("0.2 0.4 0.8 rg\n");
        for _ in 0..n {
            let (x, y) = (80.0 + r.f(800.0), 50.0 + r.f(440.0));
            let k = 1.5 * 0.5523;
            c.push_str(&format!(
                "{:.2} {:.2} m {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c f\n",
                x + 1.5, y,
                x + 1.5, y + k, x + k, y + 1.5, x, y + 1.5,
                x - k, y + 1.5, x - 1.5, y + k, x - 1.5, y,
                x - 1.5, y - k, x - k, y - 1.5, x, y - 1.5,
                x + k, y - 1.5, x + 1.5, y - k, x + 1.5, y
            ));
        }
        c
    }

    /// A heat map of `cols` × `rows` cells, each its own quad and colour.
    fn mesh(cols: usize, rows: usize) -> String {
        let (w, h) = (800.0 / cols as f64, 440.0 / rows as f64);
        let mut c = String::new();
        for j in 0..rows {
            for i in 0..cols {
                let (x, y) = (80.0 + i as f64 * w, 50.0 + j as f64 * h);
                let v = ((i * 7 + j * 13) % 100) as f64 / 100.0;
                c.push_str(&format!(
                    "{v:.2} 0.3 {:.2} rg {x:.2} {y:.2} m {:.2} {y:.2} l {:.2} {:.2} l {x:.2} {:.2} l h f\n",
                    1.0 - v,
                    x + w,
                    x + w,
                    y + h,
                    y + h
                ));
            }
        }
        c
    }

    /// A noisy trace of `n` points across the plot, `swing` points high.
    fn trace(n: usize, swing: f64) -> String {
        let mut r = Rng(5);
        let mut c = String::from("0.5 w 0 0 1 RG\n80 270 m");
        for k in 0..n {
            let x = 80.0 + 800.0 * k as f64 / n as f64;
            c.push_str(&format!(
                " {x:.2} {:.2} l",
                270.0 - swing / 2.0 + r.f(swing)
            ));
        }
        c.push_str(" S\n");
        c
    }

    /// `paths` polylines of `segs` segments each between points scattered
    /// over the plot, filled and stroked.
    fn scattered(paths: usize, segs: usize) -> String {
        let mut r = Rng(9);
        let mut c = String::from("0.5 w 0.2 g\n");
        for _ in 0..paths {
            c.push_str(&format!(
                "{:.1} {:.1} m",
                80.0 + r.f(800.0),
                50.0 + r.f(440.0)
            ));
            for _ in 0..segs {
                c.push_str(&format!(
                    " {:.1} {:.1} l",
                    80.0 + r.f(800.0),
                    50.0 + r.f(440.0)
                ));
            }
            c.push_str(" h B\n");
        }
        c
    }

    /// Heavy but ordinary pages: each is drawn within 32 MiB, or refused
    /// in words because drawing it takes more (`weigh_pages` measures them).
    #[test]
    fn heavy_pages_are_drawn_within_32_mib_or_refused() {
        use crate::memtest::{mib, peak};
        let refused = [scatter(100_000), mesh(1000, 500), trace(30_000, 120.0)];
        let drawn = [scatter(30_000), mesh(300, 150), trace(30_000, 20.0)];
        let all: Vec<String> = refused.iter().chain(&drawn).cloned().collect();
        let doc = Doc::open(pdf_with(&all, true)).unwrap();
        for i in 0..3 {
            let e = doc.rgba(i, 1600).unwrap_err();
            assert!(
                e.starts_with("too much drawing on the page to draw here"),
                "{i}: {e}"
            );
        }
        for i in 3..6 {
            let (r, p) = peak(|| doc.rgba(i, 1600).map(|r| r.2.len()));
            assert!(r.is_ok(), "{i}: {r:?}");
            assert!(p <= 32 << 20, "page {i}: {}", mib(p));
        }
    }

    /// By hand: what drawing each kind of page takes (`cargo test
    /// render::tests::weigh_pages -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn weigh_pages() {
        use crate::memtest::{mib, peak};
        let pages: Vec<(&str, String)> = vec![
            ("scatter 100k", scatter(100_000)),
            ("scatter 30k", scatter(30_000)),
            ("scatter 10k", scatter(10_000)),
            ("mesh 1000x500", mesh(1000, 500)),
            ("mesh 300x150", mesh(300, 150)),
            ("mesh 150x75", mesh(150, 75)),
            ("trace 30k x 120pt", trace(30_000, 120.0)),
            ("trace 10k x 120pt", trace(10_000, 120.0)),
            ("trace 30k x 20pt", trace(30_000, 20.0)),
            ("scattered 20x64", scattered(20, 64)),
            ("scattered 100x64", scattered(100, 64)),
        ];
        let doc = Doc::open(pdf_with(
            &pages.iter().map(|p| p.1.clone()).collect::<Vec<_>>(),
            true,
        ))
        .unwrap();
        for (i, (name, _)) in pages.iter().enumerate() {
            let stored = doc.stored(i);
            let tiles = doc.weigh_unstored(i, 1600);
            let t0 = std::time::Instant::now();
            let (r, p) = peak(|| doc.draw(i, 1600).map(|r| r.2.len()));
            println!(
                "{name}: stored {:.2} MiB, tiles {:.2} M, peak {} ({}), {} ms",
                stored as f64 / 1048576.0,
                tiles / 1e6,
                mib(p),
                r.is_ok(),
                t0.elapsed().as_millis()
            );
        }
        for f in ["drawn", "seq-drawn", "seq3-drawn"] {
            let Ok(dir) = std::env::var("PDFS") else {
                break;
            };
            let doc = Doc::open(std::fs::read(format!("{dir}/{f}.pdf")).unwrap()).unwrap();
            let i = 31;
            let stored = doc.stored(i);
            let (_, tiles) = doc.weigh(i, 1600);
            let (r, p) = if stored > STORED_DRAW_MAX {
                (false, 0)
            } else {
                let (r, p) = peak(|| doc.draw(i, 1600).map(|r| r.2.len()));
                (r.is_ok(), p)
            };
            println!(
                "{f} page 32: stored {:.2} MiB, tiles {:.2} M, peak {} ({r})",
                stored as f64 / 1048576.0,
                tiles / 1e6,
                mib(p)
            );
        }
    }

    /// A page of long lines across one another is refused before it is
    /// drawn (one such took 434 MiB); a page of a few is drawn.
    #[test]
    fn a_page_of_too_much_drawing_is_refused_before_it_is_drawn() {
        let mut busy = String::from("1 w 0 0 m");
        for k in 0..2_000 {
            let (x, y) = if k % 2 == 0 {
                (960, (k * 7) % 540)
            } else {
                (0, (k * 13) % 540)
            };
            busy.push_str(&format!(" {x} {y} l"));
        }
        busy.push_str(" S");
        let light = "1 w 10 10 m 950 530 l 10 530 l S".to_string();
        let doc = Doc::open(pdf_of(&[busy, light])).unwrap();
        let (_, drawn) = doc.weigh(0, 1600);
        assert!(drawn > DRAWN_DRAW_MAX, "{drawn}");
        let e = doc.rgba(0, 1600).unwrap_err();
        assert!(
            e.starts_with("too much drawing on the page to draw here"),
            "{e}"
        );
        let (w, h, px) = doc.rgba(1, 1600).unwrap();
        assert_eq!((w, px.len()), (1600, (w * h * 4) as usize));
    }

    /// A page whose drawing is over `STORED_DRAW_MAX` as stored is neither
    /// read nor drawn: it is inflated whole first.
    #[test]
    fn a_page_stored_too_large_is_not_read() {
        let mut big = String::with_capacity(STORED_DRAW_MAX + 64);
        while big.len() <= STORED_DRAW_MAX {
            big.push_str("1 0 0 1 0 0 cm\n");
        }
        let doc = Doc::open(pdf_of(&[big, "0 0 m 10 10 l S".into()])).unwrap();
        assert!(doc.stored(0) > STORED_DRAW_MAX && doc.stored(1) < 100);
        let e = doc.rgba(0, 1600).unwrap_err();
        assert!(e.contains("as stored, at most 2 MiB are drawn"), "{e}");
        assert!(doc.measure(0).lines.is_empty());
        assert!(doc.rgba(1, 400).is_ok());
    }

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
