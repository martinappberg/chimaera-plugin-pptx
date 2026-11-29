//! Pictures on slides: PNG, JPEG and SVG (an SVG as PowerPoint stores it,
//! `asvg:svgBlip` beside a PNG fallback), placed in a box or a placeholder,
//! and a picture's bytes replaced in place.
//!
//! What a picture is comes from its first bytes (`sniff`), never from its
//! name; the name's extension must agree. The bytes themselves never pass
//! through the component: a new or replaced media part is a workspace file
//! (or a fallback PNG in the plugin's output folder) the host streams into
//! the package. `host` finds or makes an SVG's fallback before the edit
//! runs; everything here is pure.

pub mod host;
#[cfg(test)]
mod tests;

use chimaera_plugin_api::serde_json::Value;
use roxmltree::{Document, Node};

use crate::edit::{self, Bytes, Cx, Done, Fail, Made, Splice, NS_A, NS_P, NS_R, NS_REL, REL_BASE};
use crate::pptx::{self, Rect};
use crate::read::{excerpt, inches};
use crate::timing::label;

/// The bytes read first to tell what a file is.
pub const HEAD: u32 = 64 << 10;
/// An SVG's root element may come after a long comment or DOCTYPE.
pub const SVG_HEAD: u32 = 256 << 10;
/// Pixels a side, at most.
pub const PX_MAX: u32 = 30_000;
/// One picture file, at most.
pub const FILE_MAX: u64 = 64 << 20;
/// The host streams at most this many parts in one write.
pub const STREAMED_MAX: usize = 16;
pub const NS_ASVG: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";
/// The blip extension that carries an SVG (PowerPoint 2019 and later).
pub const SVG_EXT: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";
const PATH_MAX: usize = 1024;
const NAME_MAX: usize = 255;
const ALT_MAX: usize = 4_000;
/// A picture whose proportions differ from its box by more is stretched.
const ASPECT_SLACK: f64 = 0.02;
/// Under this many pixels per inch of the placed size a picture looks soft.
const SOFT_PPI: f64 = 72.0;

// ---- what a file is ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Svg,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Png => "PNG",
            Kind::Jpeg => "JPEG",
            Kind::Svg => "SVG",
        }
    }
    /// With its article: "a PNG", "an SVG".
    pub fn a(self) -> &'static str {
        match self {
            Kind::Png => "a PNG",
            Kind::Jpeg => "a JPEG",
            Kind::Svg => "an SVG",
        }
    }
    /// The extension a media part of this kind gets, as PowerPoint names it.
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Png => "png",
            Kind::Jpeg => "jpeg",
            Kind::Svg => "svg",
        }
    }
    pub fn content_type(self) -> &'static str {
        match self {
            Kind::Png => "image/png",
            Kind::Jpeg => "image/jpeg",
            Kind::Svg => "image/svg+xml",
        }
    }
    /// The file name extensions that agree with it.
    fn exts(self) -> &'static [&'static str] {
        match self {
            Kind::Png => &["png"],
            Kind::Jpeg => &["jpg", "jpeg"],
            Kind::Svg => &["svg"],
        }
    }
    /// A media part's kind by its name.
    pub fn of_part(name: &str) -> Option<Kind> {
        match ext_of(name).as_str() {
            "png" => Some(Kind::Png),
            "jpg" | "jpeg" => Some(Kind::Jpeg),
            "svg" => Some(Kind::Svg),
            _ => None,
        }
    }
}

/// What a picture file is and its size.
#[derive(Debug, Clone, PartialEq)]
pub struct Sniffed {
    pub kind: Kind,
    /// Pixels (PNG, JPEG) or CSS pixels, 96 to the inch (SVG).
    pub w: f64,
    pub h: f64,
    /// Dots per inch (x, y), when a PNG's `pHYs` or a JPEG's JFIF says.
    pub dpi: Option<(f64, f64)>,
    /// A JPEG's EXIF orientation (1 to 8), noted, never applied.
    pub orientation: Option<u16>,
}

impl Sniffed {
    /// Width over height as it shows: pixels of another density in x than
    /// in y count by their physical size.
    pub fn aspect(&self) -> f64 {
        match self.dpi {
            Some((dx, dy)) if dx > 0.0 && dy > 0.0 => (self.w / dx) / (self.h / dy),
            _ => self.w / self.h,
        }
    }

    /// `PNG 1600×900`, `SVG 400×300`.
    pub fn what(&self) -> String {
        format!(
            "{} {}×{}",
            self.kind.word(),
            self.w.round() as i64,
            self.h.round() as i64
        )
    }
}

fn get(b: &[u8], at: usize, n: usize) -> Option<&[u8]> {
    b.get(at..at.checked_add(n)?)
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(get(b, at, 2)?.try_into().ok()?))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(get(b, at, 4)?.try_into().ok()?))
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(get(b, at, 2)?.try_into().ok()?))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(get(b, at, 4)?.try_into().ok()?))
}

/// What a file is from its first bytes. `whole`: `head` is all of it.
/// `Ok(None)`: its size is further in than `head` reaches. `Err`: words
/// that follow the file's name ("is a PDF: export it as SVG or PNG").
pub fn sniff(head: &[u8], whole: bool) -> Result<Option<Sniffed>, String> {
    if head.is_empty() {
        return if whole {
            Err("is empty".into())
        } else {
            Ok(None)
        };
    }
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return sniff_png(head, whole);
    }
    if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return sniff_jpeg(head, whole);
    }
    if let Some(what) = other_kind(head) {
        return Err(what.into());
    }
    let text = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    if text
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|b| *b == b'<')
    {
        return sniff_svg(text, whole);
    }
    if head.len() < 8 && !whole {
        return Ok(None);
    }
    Err("is not a PNG, JPEG or SVG picture".into())
}

/// Pictures and files this tool doesn't take, and what to do instead.
fn other_kind(b: &[u8]) -> Option<&'static str> {
    let at = |i: usize, s: &[u8]| get(b, i, s.len()) == Some(s);
    Some(if at(0, b"%PDF") {
        "is a PDF: export it as SVG or PNG"
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        "is a GIF: save it as PNG"
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        "is a WebP picture: save it as PNG or JPEG"
    } else if at(0, b"II*\0") || at(0, b"MM\0*") {
        "is a TIFF: save it as PNG or JPEG"
    } else if at(0, b"BM") {
        "is a BMP: save it as PNG"
    } else if at(4, b"ftyp") {
        "is a HEIC or AVIF photo: save it as JPEG or PNG"
    } else if at(0, b"%!PS") || at(0, &[0xC5, 0xD0, 0xD3, 0xC6]) {
        "is PostScript (EPS): export it as SVG or PNG"
    } else if at(0, b"PK\x03\x04") {
        "is a ZIP archive (an Office file?), not a picture"
    } else if at(0, &[0x1F, 0x8B]) {
        "is gzip-compressed (an .svgz?): unpack it to a plain .svg"
    } else if at(0, &[0xFF, 0xFE]) || at(0, &[0xFE, 0xFF]) {
        "is UTF-16 text: save the SVG as UTF-8"
    } else {
        return None;
    })
}

fn raster(
    kind: Kind,
    w: u32,
    h: u32,
    dpi: Option<(f64, f64)>,
    orientation: Option<u16>,
) -> Result<Sniffed, String> {
    if w == 0 || h == 0 {
        return Err(format!("is {} of {w}×{h} px: it has no size", kind.a()));
    }
    if w > PX_MAX || h > PX_MAX {
        return Err(format!(
            "is {} of {w}×{h} px: at most 30,000 px a side; scale it down",
            kind.a()
        ));
    }
    Ok(Sniffed {
        kind,
        w: f64::from(w),
        h: f64::from(h),
        dpi,
        orientation,
    })
}

fn sniff_png(b: &[u8], whole: bool) -> Result<Option<Sniffed>, String> {
    let short = || {
        if whole {
            Err("is a PNG cut short (its header is missing)".to_string())
        } else {
            Ok(None)
        }
    };
    let (Some(len), Some(ty)) = (be32(b, 8), get(b, 12, 4)) else {
        return short();
    };
    if len != 13 || ty != b"IHDR" {
        return Err("is a damaged PNG (its first chunk is not IHDR)".into());
    }
    let (Some(w), Some(h)) = (be32(b, 16), be32(b, 20)) else {
        return short();
    };
    let mut dpi = None;
    let mut at: usize = 33;
    for _ in 0..4096 {
        let (Some(n), Some(ty)) = (be32(b, at), get(b, at.saturating_add(4), 4)) else {
            break;
        };
        match ty {
            b"IDAT" | b"IEND" => break,
            b"pHYs" if n == 9 => {
                if let (Some(x), Some(y), Some(1)) = (
                    be32(b, at + 8),
                    be32(b, at + 12),
                    get(b, at + 16, 1).map(|u| u[0]),
                ) {
                    if x > 0 && y > 0 {
                        dpi = Some((f64::from(x) * 0.0254, f64::from(y) * 0.0254));
                    }
                }
            }
            _ => {}
        }
        match at.checked_add(12).and_then(|v| v.checked_add(n as usize)) {
            Some(next) => at = next,
            None => break,
        }
    }
    raster(Kind::Png, w, h, dpi, None).map(Some)
}

fn sniff_jpeg(b: &[u8], whole: bool) -> Result<Option<Sniffed>, String> {
    let mut at: usize = 2;
    let mut dpi = None;
    let mut orientation = None;
    for _ in 0..10_000 {
        match b.get(at) {
            None => break,
            Some(0xFF) => {}
            Some(_) => return Err("is a damaged JPEG (no marker where one belongs)".into()),
        }
        while b.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let Some(&code) = b.get(at + 1) else { break };
        at += 2;
        match code {
            0xD8 | 0x01 | 0xD0..=0xD7 => continue,
            0xD9 | 0xDA => {
                return Err("is a damaged JPEG (no frame header before its image data)".into())
            }
            _ => {}
        }
        let Some(len) = be16(b, at) else { break };
        let len = usize::from(len);
        if len < 2 {
            return Err("is a damaged JPEG (a segment shorter than its own length)".into());
        }
        let end = at.saturating_add(len).min(b.len());
        let seg = b.get(at + 2..end).unwrap_or_default();
        match code {
            0xC0..=0xCF if !matches!(code, 0xC4 | 0xC8 | 0xCC) => {
                let (Some(h), Some(w)) = (be16(b, at + 3), be16(b, at + 5)) else {
                    break;
                };
                return raster(Kind::Jpeg, u32::from(w), u32::from(h), dpi, orientation).map(Some);
            }
            0xE0 if seg.starts_with(b"JFIF\0") => {
                let k = match seg.get(7) {
                    Some(1) => Some(1.0),
                    Some(2) => Some(2.54),
                    _ => None,
                };
                if let (Some(k), Some(x), Some(y)) = (k, be16(seg, 8), be16(seg, 10)) {
                    if x > 0 && y > 0 {
                        dpi = Some((f64::from(x) * k, f64::from(y) * k));
                    }
                }
            }
            0xE1 if seg.starts_with(b"Exif\0\0") => {
                orientation = seg.get(6..).and_then(exif_orientation);
            }
            _ => {}
        }
        at = at.saturating_add(len);
    }
    if whole {
        Err("is a damaged JPEG (no frame header)".into())
    } else {
        Ok(None)
    }
}

/// The orientation tag (0x0112) of an EXIF block's first directory.
fn exif_orientation(t: &[u8]) -> Option<u16> {
    let le = match get(t, 0, 2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let r16 = |at: usize| if le { le16(t, at) } else { be16(t, at) };
    let r32 = |at: usize| if le { le32(t, at) } else { be32(t, at) };
    if r16(2)? != 42 {
        return None;
    }
    let ifd = usize::try_from(r32(4)?).ok()?;
    let n = usize::from(r16(ifd)?).min(512);
    for i in 0..n {
        let e = ifd.checked_add(2)?.checked_add(i * 12)?;
        if r16(e)? == 0x0112 {
            return r16(e.checked_add(8)?).filter(|v| (1..=8).contains(v));
        }
    }
    None
}

/// An SVG length in CSS pixels (px, pt, pc, in, cm, mm, or none); `None`
/// for a percentage, a font-relative unit or anything unreadable.
fn svg_length(v: &str) -> Option<f64> {
    let v = v.trim();
    let split = v
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(v.len());
    // "1em": the e belongs to the unit.
    let (num, unit) = match v.get(..split) {
        Some(n) if n.ends_with(['e', 'E']) => (v.get(..split - 1)?, v.get(split - 1..)?),
        Some(n) => (n, v.get(split..)?),
        None => return None,
    };
    let k = match unit.trim() {
        "" | "px" => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        _ => return None,
    };
    let n: f64 = num.parse().ok()?;
    n.is_finite().then_some(n * k)
}

fn svg_viewbox(v: &str) -> Option<(f64, f64)> {
    let n: Vec<f64> = v
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .take(5)
        .map(|s| s.parse::<f64>().ok())
        .collect::<Option<_>>()?;
    match n.as_slice() {
        [_, _, w, h] => Some((*w, *h)),
        _ => None,
    }
}

/// The attributes of a start tag's text after its name, at most 256.
fn tag_attrs(t: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = t;
    while out.len() < 256 {
        rest = rest.trim_start();
        let Some(eq) = rest.find('=') else { break };
        let name = rest.get(..eq).unwrap_or("").trim();
        rest = rest.get(eq + 1..).unwrap_or("").trim_start();
        let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        rest = rest.get(1..).unwrap_or("");
        let Some(end) = rest.find(q) else { break };
        out.push((name, rest.get(..end).unwrap_or("")));
        rest = rest.get(end + 1..).unwrap_or("");
    }
    out
}

fn sniff_svg(b: &[u8], whole: bool) -> Result<Option<Sniffed>, String> {
    let text = match std::str::from_utf8(b) {
        Ok(s) => s,
        Err(e) if e.error_len().is_some() => {
            return Err("is neither a picture nor UTF-8 text".into());
        }
        // Cut in the middle of a character: the valid part.
        Err(e) => {
            std::str::from_utf8(b.get(..e.valid_up_to()).unwrap_or_default()).unwrap_or_default()
        }
    };
    let more = |what: &str| {
        if whole {
            Err(format!("is a damaged SVG ({what})"))
        } else {
            Ok(None)
        }
    };
    let mut rest = text;
    let mut found = false;
    for _ in 0..10_000 {
        rest = rest.trim_start();
        if rest.starts_with("<?") {
            match rest.find("?>") {
                Some(i) => rest = rest.get(i + 2..).unwrap_or(""),
                None => return more("a declaration never ends"),
            }
        } else if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(i) => rest = rest.get(i + 3..).unwrap_or(""),
                None => return more("a comment never ends"),
            }
        } else if rest.starts_with("<!") {
            // A DOCTYPE, with its internal subset in brackets.
            let mut depth = 0i32;
            let end = rest.char_indices().find(|(_, c)| {
                match c {
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    '>' if depth <= 0 => return true,
                    _ => {}
                }
                false
            });
            match end {
                Some((i, _)) => rest = rest.get(i + 1..).unwrap_or(""),
                None => return more("its DOCTYPE never ends"),
            }
        } else {
            found = true;
            break;
        }
    }
    if !found || rest.is_empty() {
        return more("no root element");
    }
    if !rest.starts_with('<') {
        return Err("is text, not a picture".into());
    }
    let after = rest.get(1..).unwrap_or("");
    let Some(name_end) = after.find(|c: char| c.is_whitespace() || c == '/' || c == '>') else {
        return more("its root element never ends");
    };
    let name = after.get(..name_end).unwrap_or("");
    if name.rsplit(':').next() != Some("svg") {
        return Err(format!(
            "is XML but not an SVG: its root element is {}",
            label(&format!("<{name}>"))
        ));
    }
    let mut quote = None;
    let tag_end = after.char_indices().find(|(_, c)| {
        match (quote, *c) {
            (None, '"') | (None, '\'') => quote = Some(*c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return true,
            _ => {}
        }
        false
    });
    let Some((tag_end, _)) = tag_end else {
        return more("its <svg> start tag never ends");
    };
    let attrs = tag_attrs(after.get(name_end..tag_end).unwrap_or(""));
    let attr = |k: &str| attrs.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let w = attr("width").and_then(svg_length);
    let h = attr("height").and_then(svg_length);
    let vb = attr("viewBox").and_then(svg_viewbox);
    let (w, h) = match (w, h, vb) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((vw, vh))) => (w, w * vh / vw),
        (None, Some(h), Some((vw, vh))) => (h * vw / vh, h),
        (_, _, Some(v)) => v,
        _ => {
            return Err("is an SVG without a size: its root <svg> has no width and height (in px, pt, in, mm or cm) and no viewBox; give it one, like viewBox=\"0 0 800 600\"".into())
        }
    };
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err("is an SVG of size 0 (its width, height or viewBox)".into());
    }
    if !(1e-3..=1e3).contains(&(w / h)) {
        return Err("is an SVG over 1,000 times wider than tall (or taller than wide)".into());
    }
    Ok(Some(Sniffed {
        kind: Kind::Svg,
        w,
        h,
        dpi: None,
        orientation: None,
    }))
}

// ---- arguments ----

/// A file name's extension, lower case ("" when it has none).
fn ext_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// A workspace path as the agent gives it, cleaned (`./a.png` → `a.png`);
/// `None` when it is not a path inside the workspace.
pub fn clean_path(f: &str) -> Option<String> {
    let f = f.trim();
    let f = f.strip_prefix("./").unwrap_or(f);
    let bad = f.is_empty()
        || f.len() > PATH_MAX
        || f.starts_with('/')
        || f.starts_with('~')
        || f.contains('\\')
        || f.contains('\0')
        || f.as_bytes().get(1) == Some(&b':')
        || f.split('/').any(|c| c.is_empty() || c == "." || c == "..");
    (!bad).then(|| f.to_string())
}

fn file_arg(a: &Value) -> Result<String, Fail> {
    let f = a["file"].as_str().ok_or_else(|| {
        Fail::Bad(
            "give `file`: a PNG, JPEG or SVG in this workspace, as a path from its root (figs/plot.svg)"
                .into(),
        )
    })?;
    clean_path(f).ok_or_else(|| {
        Fail::Bad(format!(
            "file: {} is not a path inside this workspace (give it from the workspace's root, without ..)",
            label(f)
        ))
    })
}

fn opt_text(a: &Value, key: &str, max: usize) -> Result<Option<String>, Fail> {
    match &a[key] {
        Value::Null => Ok(None),
        Value::String(s) if s.chars().count() <= max && !s.trim().is_empty() => Ok(Some(s.clone())),
        Value::String(s) if s.trim().is_empty() => {
            Err(Fail::Bad(format!("{key}: give some text, or leave it out")))
        }
        Value::String(_) => Err(Fail::Bad(format!("{key}: at most {max} characters"))),
        _ => Err(Fail::Bad(format!("{key}: give text"))),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Contain,
    Cover,
}

fn fit_arg(a: &Value) -> Result<Fit, Fail> {
    match a["fit"].as_str() {
        _ if a["fit"].is_null() => Ok(Fit::Contain),
        Some("contain") => Ok(Fit::Contain),
        Some("cover") => Ok(Fit::Cover),
        _ => Err(Fail::Bad(
            "fit: \"contain\" (the default: all of the picture, inside the box) or \"cover\" (it fills the box, cropped)".into(),
        )),
    }
}

// ---- the file, read ----

/// A picture file as an operation stores it.
#[derive(Debug, Clone)]
pub struct Pic {
    pub file: String,
    pub s: Sniffed,
    /// An SVG's PNG fallback: where it is, and what it is.
    pub fallback: Option<(Bytes, Sniffed)>,
}

impl Pic {
    /// What was stored, for the answer: `PNG 1600×900`, `SVG with PNG
    /// fallback (2000×1500)`.
    fn stored(&self) -> String {
        match &self.fallback {
            Some((_, f)) => format!(
                "SVG with PNG fallback ({}×{})",
                f.w.round() as i64,
                f.h.round() as i64
            ),
            None => self.s.what(),
        }
    }

    /// The part the blip itself names, and its kind.
    fn main(&self) -> (Bytes, Kind) {
        match &self.fallback {
            Some((b, _)) => (b.clone(), Kind::Png),
            None => (Bytes::File(self.file.clone()), self.s.kind),
        }
    }
}

fn sniff_file(files: &dyn edit::Files, file: &str, size: u64) -> Result<Sniffed, Fail> {
    let mut cap = HEAD;
    loop {
        let head = files.read(file, 0, cap).map_err(|e| {
            Fail::Bad(format!(
                "{} can't be read: {}",
                label(file),
                excerpt(&e, 160)
            ))
        })?;
        let whole = head.len() as u64 >= size;
        match sniff(&head, whole) {
            Ok(Some(s)) => return Ok(s),
            Ok(None) if cap < SVG_HEAD && !whole => cap = SVG_HEAD,
            Ok(None) => {
                return Err(Fail::Bad(format!(
                    "{}: its size is not in its first 256 KiB; is it a picture?",
                    label(file)
                )))
            }
            Err(what) => return Err(Fail::Bad(format!("{} {what}", label(file)))),
        }
    }
}

/// The PNG beside an SVG of the same name.
pub fn beside(svg: &str) -> String {
    match svg.len().checked_sub(4).and_then(|n| svg.get(..n)) {
        Some(stem) if ext_of(svg) == "svg" => format!("{stem}.png"),
        _ => format!("{svg}.png"),
    }
}

/// The file, checked: in the workspace, at most `FILE_MAX`, a PNG, JPEG or
/// SVG whose name agrees, and an SVG's fallback found.
pub fn load(cx: &Cx, file: &str) -> Result<Pic, Fail> {
    let (size, _) = cx.files.stat(file).map_err(|e| {
        Fail::Bad(format!(
            "{} can't be read: {}",
            label(file),
            excerpt(&e, 160)
        ))
    })?;
    if size == 0 {
        return Err(Fail::Bad(format!("{} is empty", label(file))));
    }
    if size > FILE_MAX {
        return Err(Fail::Bad(format!(
            "{} is {} MiB: a picture is at most {} MiB; make it smaller",
            label(file),
            size >> 20,
            FILE_MAX >> 20
        )));
    }
    let s = sniff_file(cx.files, file, size)?;
    let ext = ext_of(file);
    if !s.kind.exts().contains(&ext.as_str()) {
        return Err(Fail::Bad(format!(
            "{} is {} by its content: name it .{} (a picture's name must agree with what it is)",
            label(file),
            s.kind.a(),
            s.kind.exts().first().copied().unwrap_or("")
        )));
    }
    let fallback = if s.kind == Kind::Svg {
        let png = beside(file);
        let no = || {
            Fail::Bad(format!(
                "no PNG beside {} and none could be made: put one there with the same name ({}; for example `rsvg-convert -w 2400 {file} -o {png}`), then call again",
                label(file),
                label(&png)
            ))
        };
        let (b, head) = cx.files.fallback(file).ok_or_else(no)?;
        match sniff(&head, false) {
            Ok(Some(f)) if f.kind == Kind::Png => Some((b, f)),
            _ => {
                return Err(Fail::Bad(format!(
                    "the fallback for {} is not a PNG: put a PNG beside it with the same name ({})",
                    label(file),
                    label(&png)
                )))
            }
        }
    } else {
        None
    };
    Ok(Pic {
        file: file.to_string(),
        s,
        fallback,
    })
}

// ---- where it goes ----

/// A crop in 1/1000 of a percent of each side (`a:srcRect`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Crop {
    pub l: i64,
    pub t: i64,
    pub r: i64,
    pub b: i64,
}

impl Crop {
    /// `<a:srcRect l=".." r=".."/>` with the sides that are cut, or
    /// nothing when none is.
    fn xml(&self, a: &str) -> String {
        let sides: String = [("l", self.l), ("t", self.t), ("r", self.r), ("b", self.b)]
            .iter()
            .filter(|(_, v)| *v != 0)
            .map(|(k, v)| format!(" {k}=\"{v}\""))
            .collect();
        if sides.is_empty() {
            String::new()
        } else {
            format!("<{a}srcRect{sides}/>")
        }
    }
}

/// The largest box of `aspect` (width / height) inside `b`, centred.
pub fn contain(aspect: f64, b: Rect) -> Rect {
    let (bw, bh) = (b.w as f64, b.h as f64);
    let (w, h) = if aspect >= bw / bh {
        (bw, bw / aspect)
    } else {
        (bh * aspect, bh)
    };
    let w = (w.round() as i64).clamp(1, b.w.max(1));
    let h = (h.round() as i64).clamp(1, b.h.max(1));
    Rect {
        x: b.x + (b.w - w) / 2,
        y: b.y + (b.h - h) / 2,
        w,
        h,
    }
}

/// The crop that makes a picture of `aspect` fill `b` exactly, cut evenly
/// from the two sides that are too long.
pub fn cover(aspect: f64, b: Rect) -> Crop {
    let box_aspect = b.w as f64 / b.h as f64;
    if aspect > box_aspect {
        let cut = ((1.0 - box_aspect / aspect) / 2.0 * 100_000.0).round() as i64;
        Crop {
            l: cut,
            r: cut,
            ..Crop::default()
        }
    } else {
        let cut = ((1.0 - aspect / box_aspect) / 2.0 * 100_000.0).round() as i64;
        Crop {
            t: cut,
            b: cut,
            ..Crop::default()
        }
    }
}

/// `x,y w×hin`, as deck_read prints a box.
pub(crate) fn box_text(r: Rect) -> String {
    format!(
        "{},{} {}×{}in",
        inches(r.x),
        inches(r.y),
        inches(r.w),
        inches(r.h)
    )
}

/// A ratio in words: `16:9`, `4:3`, else `1.42:1`.
fn ratio_name(x: f64) -> String {
    const COMMON: &[(u32, u32)] = &[
        (1, 1),
        (5, 4),
        (4, 3),
        (3, 2),
        (16, 10),
        (16, 9),
        (2, 1),
        (21, 9),
    ];
    for (p, q) in COMMON {
        for (a, b) in [(p, q), (q, p)] {
            let r = f64::from(*a) / f64::from(*b);
            if ((x - r) / r).abs() < 0.01 {
                return format!("{a}:{b}");
            }
        }
    }
    let s = format!("{x:.2}");
    format!("{}:1", s.trim_end_matches('0').trim_end_matches('.'))
}

/// A note when a raster picture is placed at under `SOFT_PPI`.
fn soft_note(p: &Pic, placed: Rect) -> Option<String> {
    if p.s.kind == Kind::Svg || placed.w <= 0 {
        return None;
    }
    let ppi = p.s.w / (placed.w as f64 / pptx::EMU_IN);
    (ppi < SOFT_PPI).then(|| {
        format!(
            "{} is {} px wide in a {} in wide box ({} pixels per inch): it will look soft; a larger picture fixes it",
            label(&p.file),
            p.s.w.round() as i64,
            inches(placed.w),
            ppi.round() as i64
        )
    })
}

fn orientation_note(p: &Pic) -> Option<String> {
    let turn = match p.s.orientation? {
        2 | 4 => "mirrored",
        3 => "turned 180°",
        5..=8 => "turned 90°",
        _ => return None,
    };
    Some(format!(
        "{} says (in its EXIF data) that it shows {turn}; it is placed as stored, so it may show on its side: save it turned the right way, then replace_picture",
        label(&p.file)
    ))
}

// ---- the package ----

/// Prefixes for the elements written into a part: `p:`, `a:`, `r:`, and
/// the declarations an undeclared one needs on the written element.
pub(crate) struct Pfx {
    pub(crate) p: String,
    pub(crate) a: String,
    pub(crate) r: String,
    pub(crate) decl: String,
}

fn pfx_of(n: Node, ns: &str, want: &str, decl: &mut String) -> String {
    match n.namespaces().find(|x| x.uri() == ns) {
        Some(x) => match x.name() {
            Some(p) => format!("{p}:"),
            None => String::new(),
        },
        None => {
            decl.push_str(&format!(" xmlns:{want}=\"{ns}\""));
            format!("{want}:")
        }
    }
}

impl Pfx {
    pub(crate) fn at(n: Node) -> Pfx {
        let mut decl = String::new();
        let p = pfx_of(n, NS_P, "p", &mut decl);
        let a = pfx_of(n, NS_A, "a", &mut decl);
        let r = pfx_of(n, NS_R, "r", &mut decl);
        Pfx { p, a, r, decl }
    }
}

/// How many relationships anywhere in the package point at `part`, names
/// compared without case. Counted to the safe side: a relationships part
/// that can't be read (not loaded, not XML, its folder spelled oddly)
/// counts as more uses than any (`usize::MAX`), so a part it might share is
/// never rewritten in place nor dropped.
pub fn uses(pkg: &edit::Pkg, part: &str) -> usize {
    let mut n: usize = 0;
    let names: Vec<String> = pkg
        .names()
        .filter(|n| n.to_ascii_lowercase().ends_with(".rels"))
        .cloned()
        .collect();
    for name in names {
        // `…/_rels/x.xml.rels` in any case: the source is `…/x.xml`.
        let low = name.to_ascii_lowercase();
        let Some(at) = low.rfind("_rels/") else {
            return usize::MAX;
        };
        let (dir, file) = (name.get(..at), name.get(at + "_rels/".len()..));
        let (Some(dir), Some(file)) = (dir, file) else {
            return usize::MAX;
        };
        let file = file
            .get(..file.len().saturating_sub(".rels".len()))
            .unwrap_or("");
        let source = format!("{dir}{file}");
        let Ok(text) = pkg.text(&name) else {
            return usize::MAX;
        };
        let Ok(doc) = Document::parse(text) else {
            return usize::MAX;
        };
        n = n.saturating_add(
            doc.root_element()
                .children()
                .filter(|r| r.has_tag_name((NS_REL, "Relationship")))
                .filter(|r| r.attribute("TargetMode") != Some("External"))
                .filter_map(|r| r.attribute("Target"))
                .filter(|t| pptx::resolve(&source, t).eq_ignore_ascii_case(part))
                .count(),
        );
    }
    n
}

/// How many attributes in the relationships namespace name `rid` in a
/// part's XML.
fn refs(xml: &str, rid: &str) -> usize {
    let Ok(doc) = Document::parse(xml) else {
        return usize::MAX;
    };
    doc.descendants()
        .flat_map(|n| n.attributes())
        .filter(|a| a.namespace() == Some(NS_R) && a.value() == rid)
        .count()
}

/// Parts this edit streams from files, and the media it added: without
/// copying the XML the edit changed (`Pkg::changes` would).
fn streamed(pkg: &edit::Pkg) -> (usize, Vec<(String, Bytes)>) {
    (pkg.streamed(), pkg.added_media())
}

fn room_for(pkg: &edit::Pkg, more: usize) -> Result<Vec<(String, Bytes)>, Fail> {
    let (n, added) = streamed(pkg);
    if n + more > STREAMED_MAX {
        return Err(Fail::Bad(format!(
            "at most {STREAMED_MAX} picture files in one call: send the rest in the next"
        )));
    }
    Ok(added)
}

/// A media part holding `bytes`: one this edit already added from the
/// same file, else a new `ppt/media/imageN.<ext>`.
fn media_part(
    pkg: &mut edit::Pkg,
    added: &[(String, Bytes)],
    bytes: &Bytes,
    kind: Kind,
) -> Result<String, Fail> {
    let ext = kind.ext();
    if let Some((name, _)) = added
        .iter()
        .find(|(n, b)| b == bytes && Kind::of_part(n) == Some(kind))
    {
        return Ok(name.clone());
    }
    let name = free_media(pkg, ext);
    pkg.add(&name, bytes.clone()).map_err(Fail::Bad)?;
    edit::ensure_default(pkg, ext, kind.content_type()).map_err(Fail::Bad)?;
    Ok(name)
}

/// `ppt/media/imageN.<ext>` with the first N no media part has under any
/// extension, as PowerPoint numbers them (`image1.png`, `image2.svg`).
pub(crate) fn free_media(pkg: &edit::Pkg, ext: &str) -> String {
    // Parts removed in this edit keep their numbers: the host takes a
    // name once per write.
    let used: std::collections::BTreeSet<String> = pkg
        .listed
        .keys()
        .chain(pkg.names())
        .filter_map(|n| {
            let l = n.to_ascii_lowercase();
            let rest = l.strip_prefix("ppt/media/image")?;
            Some(rest.split('.').next().unwrap_or("").to_string())
        })
        .collect();
    let n = (1u32..)
        .find(|n| !used.contains(&n.to_string()))
        .unwrap_or(1);
    format!("ppt/media/image{n}.{ext}")
}

/// The slide's image relationship to `to`: the one it has, else a new one.
pub(crate) fn image_rel(pkg: &mut edit::Pkg, slide: &str, to: &str) -> Result<String, Fail> {
    let kind = format!("{REL_BASE}image");
    let have = edit::rels(pkg, slide).map_err(Fail::Bad)?;
    if let Some(r) = have
        .iter()
        .find(|r| !r.external && r.kind == kind && edit::rel_target(slide, r) == to)
    {
        return Ok(r.id.clone());
    }
    edit::add_rel(pkg, slide, &kind, to).map_err(Fail::Bad)
}

/// Store a picture's parts and relate them from the slide: the blip's
/// relationship id, and the SVG's when it is one.
fn store(
    pkg: &mut edit::Pkg,
    slide: &str,
    p: &Pic,
    added: &[(String, Bytes)],
) -> Result<(String, Option<String>), Fail> {
    let (bytes, kind) = p.main();
    let part = media_part(pkg, added, &bytes, kind)?;
    let rid = image_rel(pkg, slide, &part)?;
    let svg = if p.s.kind == Kind::Svg {
        let part = media_part(pkg, added, &Bytes::File(p.file.clone()), Kind::Svg)?;
        Some(image_rel(pkg, slide, &part)?)
    } else {
        None
    };
    Ok((rid, svg))
}

/// The blip's SVG extension, as PowerPoint writes it.
fn svg_ext(x: &Pfx, svg_rid: &str) -> String {
    format!(
        "<{a}ext uri=\"{SVG_EXT}\"><asvg:svgBlip xmlns:asvg=\"{NS_ASVG}\" {r}embed=\"{}\"/></{a}ext>",
        edit::esc_attr(svg_rid),
        a = x.a,
        r = x.r
    )
}

pub(crate) fn blip_fill(x: &Pfx, rid: &str, svg: Option<&str>, crop: Crop) -> String {
    let a = &x.a;
    let blip = match svg {
        Some(s) => format!(
            "<{a}blip {}embed=\"{}\"><{a}extLst>{}</{a}extLst></{a}blip>",
            x.r,
            edit::esc_attr(rid),
            svg_ext(x, s)
        ),
        None => format!("<{a}blip {}embed=\"{}\"/>", x.r, edit::esc_attr(rid)),
    };
    format!(
        "<{p}blipFill>{blip}{}<{a}stretch><{a}fillRect/></{a}stretch></{p}blipFill>",
        crop.xml(a),
        p = x.p
    )
}

pub(crate) fn xfrm(a: &str, r: Rect) -> String {
    format!(
        "<{a}xfrm><{a}off x=\"{}\" y=\"{}\"/><{a}ext cx=\"{}\" cy=\"{}\"/></{a}xfrm>",
        r.x, r.y, r.w, r.h
    )
}

/// A slide's part, XML and the `p:spTree` start, checked to have a tree.
pub(crate) fn tree_end(part: &str, xml: &str) -> Result<usize, Fail> {
    let doc = edit::parse(part, xml).map_err(Fail::Bad)?;
    let tree = edit::sp_tree(&doc)
        .ok_or_else(|| Fail::Bad(format!("{} has no shape tree", edit::q(part))))?;
    // Last in the tree, before the tree's own extLst.
    if let Some(ext) = tree.children().find(|n| n.has_tag_name((NS_P, "extLst"))) {
        return Ok(ext.range().start);
    }
    edit::content_end(xml, tree)
        .ok_or_else(|| Fail::Bad(format!("{}: its shape tree is empty", edit::q(part))))
}

/// An element's text with splices made inside it.
fn local(xml: &str, range: std::ops::Range<usize>, splices: Vec<Splice>) -> Result<String, Fail> {
    let base = range.start;
    let text = xml
        .get(range)
        .ok_or_else(|| Fail::Bad("edits outside the element".into()))?;
    let moved = splices
        .into_iter()
        .map(|s| Splice::new(s.at.start - base..s.at.end - base, s.with))
        .collect();
    edit::splice(text, moved).map_err(Fail::Bad)
}

/// A placeholder that takes a picture: its shape, and the box and name it
/// has now.
struct Holder {
    at: edit::ShapeAt,
    rect: Rect,
}

const HOLDS_PICTURES: &[&str] = &["pic", "obj", "body", "clipArt"];

fn holder(
    cx: &mut Cx,
    slide: u32,
    part: &str,
    xml: &str,
    r: &edit::ShapeRef,
) -> Result<Holder, Fail> {
    let s = edit::shape_at(part, xml, r)?;
    let who = format!("slide {} #{} {}", slide, s.id, label(&s.name));
    let Some((ty, _)) = &s.ph else {
        return Err(Fail::Bad(format!(
            "{who} is not a placeholder: give `box` to place the picture there"
        )));
    };
    if s.elem == "pic" {
        return Err(Fail::Bad(format!(
            "{who} already holds a picture: replace_picture changes it"
        )));
    }
    let ty = ty.as_deref().unwrap_or("obj");
    if s.elem != "sp" || !HOLDS_PICTURES.contains(&ty) {
        return Err(Fail::Bad(format!(
            "{who} is a {} placeholder: a picture goes in a picture, content or body placeholder, or give `box`",
            label(ty)
        )));
    }
    if s.group.is_some() {
        return Err(Fail::Bad(format!(
            "{who} is inside a group: give `box` instead"
        )));
    }
    s.alone(slide)?;
    let m = cx
        .slide_model(slide)
        .map_err(Fail::Bad)?
        .and_then(|x| x.shapes.iter().find(|y| y.id == s.id && y.name == s.name))
        .ok_or_else(|| Fail::Gone(format!("{who} is not in the deck")))?;
    if m.has_text() {
        return Err(Fail::Gone(format!(
            "{who} has text ({}): a picture goes in an empty placeholder; clear it with set_text, or give `box`",
            label(&excerpt(&m.text(), 40))
        )));
    }
    let rect = m
        .rect
        .filter(|r| r.w > 0 && r.h > 0)
        .ok_or_else(|| Fail::Bad(format!("{who} has no box: give `box` instead")))?;
    Ok(Holder { at: s, rect })
}

/// `add_picture {…, as: "shapes"}`: the SVG converted to native shapes in
/// `box`. `Ok(Err(note))` when the rule keeps it a picture (nothing is
/// changed): the note says why, and the caller places the picture.
fn as_shapes(
    cx: &mut Cx,
    a: &Value,
    file: &str,
    fit: Fit,
    name: Option<&str>,
    alt: Option<&str>,
) -> Result<Result<Done, String>, Fail> {
    use crate::svgshapes;
    if ext_of(file) != "svg" {
        return Err(Fail::Bad(format!(
            "`as: \"shapes\"` is for an SVG file: {} is not one (leave out `as` for a PNG or JPEG)",
            label(file)
        )));
    }
    if a["box"].is_null() || !a["placeholder"].is_null() {
        return Err(Fail::Bad(
            "`as: \"shapes\"` needs `box` ({\"x\": 1, \"y\": 1.5, \"w\": 6, \"h\": 3} in inches): a placeholder holds one picture, not a group of shapes".into(),
        ));
    }
    if fit == Fit::Cover {
        return Err(Fail::Bad(
            "`as: \"shapes\"` fits the whole figure inside `box` (contain): leave out `fit`, or place it as a picture to crop it".into(),
        ));
    }
    let slide = cx.slide_arg(a, "slide")?;
    let frame = edit::box_arg(a, "box")?;
    let tint = svgshapes::tint_arg(a)?;
    let loose = match &a["group"] {
        Value::Null | Value::Bool(true) => false,
        Value::Bool(false) => true,
        _ => {
            return Err(Fail::Bad(
                "`group` is true (one group, the default) or false (the drawing's parts loose on the slide, for a Morph between two versions of it)".into(),
            ))
        }
    };
    if loose && alt.is_some() {
        return Err(Fail::Bad(
            "`alt` describes one object: with \"group\": false the drawing is several; leave out one of the two".into(),
        ));
    }
    if loose && name.is_some() {
        return Err(Fail::Bad(
            "`name` names one object: with \"group\": false the parts keep the names the SVG gives them; leave out one of the two".into(),
        ));
    }
    let (at, _) = cx.slide_xml(slide)?;
    if let Some(why) = svgshapes::too_large(cx.files, file) {
        return Ok(Err(format!("kept as a picture, not shapes: {why}")));
    }
    let svg = svgshapes::read_svg(cx.files, file)?;
    let placed = match svgshapes::place(cx, &at.part, &svg, frame, name, tint.as_ref(), loose)? {
        Ok(p) => p,
        Err(choice) => {
            return Ok(Err(format!(
                "kept as a picture, not shapes: {}",
                svgshapes::why(&choice)
            )))
        }
    };
    if let Some(alt) = alt {
        set_descr(cx, &at.part, placed.id, alt)?;
    }
    let mut notes: Vec<String> = svgshapes::parts_note(slide, &placed.parts, placed.tops > 1)
        .into_iter()
        .collect();
    if placed.tops > 1 {
        notes.push(format!(
            "in later operations of this call \"@N\" is the first part only (#{}): address the others by the ids above",
            placed.id
        ));
    }
    if tint.is_some() && placed.tinted.is_none() {
        notes.push(
            "`color` was not used: the SVG has colours of its own and no currentColor".into(),
        );
    }
    Ok(Ok(Done {
        line: if placed.tops > 1 {
            format!(
                "slide {slide}: SVG added as {} loose parts (no group around them, first #{} {}) at {} ({}) from {}",
                placed.tops,
                placed.id,
                label(&placed.name),
                box_text(placed.placed),
                svgshapes::why(&placed.choice),
                label(file)
            )
        } else {
            format!(
                "slide {slide} #{} {}: SVG added as native shapes at {} ({}) from {}",
                placed.id,
                label(&placed.name),
                box_text(placed.placed),
                svgshapes::why(&placed.choice),
                label(file)
            )
        },
        made: Some(Made::Shape {
            slide,
            id: placed.id,
        }),
        notes,
        ..Done::default()
    }))
}

/// Alt text on the object with this id.
pub(crate) fn set_descr(cx: &mut Cx, part: &str, id: u32, alt: &str) -> Result<(), Fail> {
    let xml = cx.pkg.text(part).map_err(Fail::Bad)?.to_string();
    let new = {
        let doc = edit::parse(part, &xml).map_err(Fail::Bad)?;
        let want = id.to_string();
        let c = doc
            .descendants()
            .find(|n| n.has_tag_name((NS_P, "cNvPr")) && n.attribute("id") == Some(want.as_str()))
            .ok_or_else(|| Fail::Bad(format!("#{id} is not on the slide")))?;
        edit::splice(&xml, vec![edit::set_attr(&xml, c, "descr", alt)]).map_err(Fail::Bad)?
    };
    cx.pkg.set(part, new.into_bytes()).map_err(Fail::Bad)
}

/// `add_picture {slide, file, box | placeholder, fit?, name?, alt?, as?, color?}`.
pub fn add_picture(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let file = file_arg(a)?;
    let fit = fit_arg(a)?;
    let name = opt_text(a, "name", NAME_MAX)?;
    let alt = opt_text(a, "alt", ALT_MAX)?;
    let has_box = !a["box"].is_null();
    let has_ph = !a["placeholder"].is_null();
    // `as: "shapes"`: the SVG as native shapes when nothing visible is
    // lost; else it goes on as the picture it would have been, with why.
    let mut kept_as_picture = None;
    if !a["group"].is_null() && a["as"] != "shapes" {
        return Err(Fail::Bad(
            "`group` goes with `as: \"shapes\"`: it says whether the drawing's shapes are one group or lie loose".into(),
        ));
    }
    match a["as"].as_str() {
        None if a["as"].is_null() => {}
        Some("picture") => {}
        Some("shapes") => match as_shapes(cx, a, &file, fit, name.as_deref(), alt.as_deref())? {
            Ok(done) => return Ok(done),
            Err(why) => kept_as_picture = Some(why),
        },
        _ => {
            return Err(Fail::Bad(
                "`as` is \"shapes\" (an SVG as native PowerPoint shapes: editable, recolourable, its parts animate) or \"picture\" (the default)".into(),
            ))
        }
    }
    if has_box == has_ph {
        return Err(Fail::Bad(
            "give `box` ({\"x\": 1, \"y\": 1.5, \"w\": 6, \"h\": 3} in inches) or `placeholder` (an empty picture or content placeholder, \"257/4\"), one of them".into(),
        ));
    }
    let ph_ref = if has_ph {
        let mut r = cx.shape_arg(a, "placeholder")?;
        // `name` here names the new picture; it is no check.
        r.name = None;
        r.cid = None;
        Some(r)
    } else {
        None
    };
    let slide = match &ph_ref {
        Some(r) if a["slide"].is_null() => r.slide,
        Some(r) => {
            let s = cx.slide_arg(a, "slide")?;
            if s != r.slide {
                return Err(Fail::Bad(format!(
                    "placeholder {}/{} is not on slide {s}",
                    r.slide, r.id
                )));
            }
            s
        }
        None => cx.slide_arg(a, "slide")?,
    };
    let target = if has_box {
        Some(edit::box_arg(a, "box")?)
    } else {
        None
    };
    let (at, xml) = cx.slide_xml(slide)?;
    let hold = match &ph_ref {
        Some(r) => Some(holder(cx, slide, &at.part, &xml, r)?),
        None => None,
    };
    let pic = load(cx, &file)?;
    let added = room_for(cx.pkg, if pic.s.kind == Kind::Svg { 2 } else { 1 })?;

    let aspect = pic.s.aspect();
    let space = match (&hold, target) {
        (Some(h), _) => h.rect,
        (None, Some(b)) => b,
        (None, None) => return Err(Fail::Bad("give `box` or `placeholder`".into())),
    };
    let (placed, crop) = match fit {
        Fit::Contain => (contain(aspect, space), Crop::default()),
        Fit::Cover => (space, cover(aspect, space)),
    };

    // Everything is checked: change the package.
    let (rid, svg_rid) = store(cx.pkg, &at.part, &pic, &added)?;
    let doc = edit::parse(&at.part, &xml).map_err(Fail::Bad)?;
    let tree =
        edit::sp_tree(&doc).ok_or_else(|| Fail::Bad(format!("{} has no shape tree", at.part)))?;
    let x = Pfx::at(tree);
    let (p, an) = (&x.p, &x.a);
    let fill = blip_fill(&x, &rid, svg_rid.as_deref(), crop);
    let (id, shown_name, new_xml) = match &hold {
        None => {
            let id = edit::free_shape_id(&at.part, &xml).map_err(Fail::Bad)?;
            let shown = name
                .clone()
                .unwrap_or_else(|| format!("Picture {}", id.saturating_sub(1)));
            let descr = alt
                .as_ref()
                .map(|d| format!(" descr=\"{}\"", edit::esc_attr(d)))
                .unwrap_or_default();
            let el = format!(
                "<{p}pic{decl}><{p}nvPicPr><{p}cNvPr id=\"{id}\" name=\"{}\"{descr}/><{p}cNvPicPr><{an}picLocks noChangeAspect=\"1\"/></{p}cNvPicPr><{p}nvPr/></{p}nvPicPr>{fill}<{p}spPr>{}<{an}prstGeom prst=\"rect\"><{an}avLst/></{an}prstGeom></{p}spPr></{p}pic>",
                edit::esc_attr(&shown),
                xfrm(an, placed),
                decl = x.decl
            );
            let end = tree_end(&at.part, &xml)?;
            (
                id,
                shown,
                edit::splice(&xml, vec![Splice::insert(end, el)]).map_err(Fail::Bad)?,
            )
        }
        Some(h) => {
            let sp = doc
                .descendants()
                .find(|n| n.range() == h.at.range)
                .ok_or_else(|| Fail::Bad("the placeholder moved in the XML".into()))?;
            let nv = sp
                .children()
                .find(|n| n.has_tag_name((NS_P, "nvSpPr")))
                .ok_or_else(|| Fail::Bad("the placeholder has no nvSpPr".into()))?;
            let c = nv
                .children()
                .find(|n| n.has_tag_name((NS_P, "cNvPr")))
                .ok_or_else(|| Fail::Bad("the placeholder has no cNvPr".into()))?;
            let nvpr = nv
                .children()
                .find(|n| n.has_tag_name((NS_P, "nvPr")))
                .ok_or_else(|| Fail::Bad("the placeholder has no nvPr".into()))?;
            let mut edits = Vec::new();
            if let Some(n) = &name {
                edits.push(edit::set_attr(&xml, c, "name", n));
            }
            if let Some(d) = &alt {
                edits.push(edit::set_attr(&xml, c, "descr", d));
            }
            let cnvpr = local(&xml, c.range(), edits)?;
            let nvpr = xml.get(nvpr.range()).unwrap_or("");
            // Cover fills the placeholder's own box: it inherits it, as
            // PowerPoint's filled picture placeholders do; contain needs
            // a box of its own.
            let own = sp
                .children()
                .find(|n| n.has_tag_name((NS_P, "spPr")))
                .and_then(|s| s.children().find(|n| n.has_tag_name((NS_A, "xfrm"))))
                .and_then(|n| xml.get(n.range()));
            let sppr = match (fit, own) {
                (Fit::Cover, Some(own)) => format!("<{p}spPr>{own}</{p}spPr>"),
                (Fit::Cover, None) => format!("<{p}spPr/>"),
                (Fit::Contain, _) => format!("<{p}spPr>{}</{p}spPr>", xfrm(an, placed)),
            };
            let el = format!(
                "<{p}pic{decl}><{p}nvPicPr>{cnvpr}<{p}cNvPicPr><{an}picLocks noGrp=\"1\" noChangeAspect=\"1\"/></{p}cNvPicPr>{nvpr}</{p}nvPicPr>{fill}{sppr}</{p}pic>",
                decl = x.decl
            );
            let shown = name.clone().unwrap_or_else(|| h.at.name.clone());
            (
                h.at.id,
                shown,
                edit::splice(&xml, vec![Splice::new(h.at.range.clone(), el)]).map_err(Fail::Bad)?,
            )
        }
    };
    cx.pkg
        .set(&at.part, new_xml.into_bytes())
        .map_err(Fail::Bad)?;

    let how = match (&hold, fit) {
        (Some(_), Fit::Contain) => "placeholder filled with a picture",
        (Some(_), Fit::Cover) => "placeholder filled with a picture, cropped to fill",
        (None, Fit::Contain) => "picture added",
        (None, Fit::Cover) => "picture added, cropped to fill",
    };
    let notes = [
        kept_as_picture,
        soft_note(&pic, placed),
        orientation_note(&pic),
    ]
    .into_iter()
    .flatten()
    .collect();
    Ok(Done {
        line: format!(
            "slide {slide} #{id} {}: {how} at {}, {} from {}",
            label(&shown_name),
            box_text(placed),
            pic.stored(),
            label(&file)
        ),
        made: Some(Made::Shape { slide, id }),
        notes,
        ..Done::default()
    })
}

// ---- replacing a picture's bytes ----

/// What happens to one of a picture's parts.
#[derive(Debug, Clone, PartialEq)]
enum Route {
    /// The part on disk gets the new bytes.
    Swap(String),
    /// A new part and relationship.
    New,
}

/// A part a relationship of the slide names: rewritten in place when it is
/// the same kind and nothing else uses it.
fn route(pkg: &edit::Pkg, xml: &str, rid: &str, part: &str, kind: Kind) -> Route {
    if Kind::of_part(part) == Some(kind) && uses(pkg, part) == 1 && refs(xml, rid) == 1 {
        Route::Swap(part.to_string())
    } else {
        Route::New
    }
}

/// A media element in a picture's `nvPr` (a video or sound's poster frame).
fn is_media(pic: Node) -> bool {
    pic.descendants().any(|n| {
        matches!(
            n.tag_name().name(),
            "videoFile" | "audioFile" | "wavAudioFile" | "quickTimeFile" | "audioCd" | "media"
        )
    })
}

/// `replace_picture {shape, file}`: a `p:pic`, or a shape filled with a
/// picture (`p:spPr/a:blipFill`; PNG or JPEG only), gets the file's bytes.
pub fn replace_picture(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let r = cx.shape_arg(a, "shape")?;
    let file = file_arg(a)?;
    let (at, xml) = cx.slide_xml(r.slide)?;
    let s = edit::shape_at(&at.part, &xml, &r)?;
    let who = format!("slide {} #{} {}", r.slide, s.id, label(&s.name));
    let doc = edit::parse(&at.part, &xml).map_err(Fail::Bad)?;
    let node = doc
        .descendants()
        .find(|n| n.range() == s.range)
        .ok_or_else(|| Fail::Bad(format!("{who} moved in the XML")))?;
    let filled = s.elem == "sp";
    let blip = match s.elem.as_str() {
        "pic" => node
            .children()
            .find(|n| n.has_tag_name((NS_P, "blipFill")))
            .and_then(|f| f.children().find(|n| n.has_tag_name((NS_A, "blip")))),
        "sp" => node
            .children()
            .find(|n| n.has_tag_name((NS_P, "spPr")))
            .and_then(|p| p.children().find(|n| n.has_tag_name((NS_A, "blipFill"))))
            .and_then(|f| f.children().find(|n| n.has_tag_name((NS_A, "blip")))),
        _ => None,
    }
    .ok_or_else(|| {
        Fail::Bad(format!(
            "{who} is not a picture: replace_picture changes a picture's file (a picture, or a shape filled with one); add_picture places a new one"
        ))
    })?;
    if is_media(node) {
        return Err(Fail::Bad(format!(
            "{who} is a video or sound: replace_picture changes pictures only"
        )));
    }
    let Some(rid) = blip.attribute((NS_R, "embed")).map(str::to_string) else {
        return Err(Fail::Bad(format!(
            "{who} is a linked picture (its file is outside the deck): delete it and add_picture a new one"
        )));
    };
    let rels = edit::rels(cx.pkg, &at.part).map_err(Fail::Bad)?;
    let rel_of = |id: &str| {
        rels.iter()
            .find(|x| x.id == id && !x.external)
            .map(|x| edit::rel_target(&at.part, x))
    };
    let old_main = rel_of(&rid).ok_or_else(|| {
        Fail::Bad(format!(
            "{who}: its picture's relationship {} is missing",
            label(&rid)
        ))
    })?;
    let svg_el = blip
        .children()
        .find(|n| n.has_tag_name((NS_A, "extLst")))
        .and_then(|l| {
            l.children()
                .find(|e| e.has_tag_name((NS_A, "ext")) && e.attribute("uri") == Some(SVG_EXT))
                .map(|e| (l, e))
        })
        .and_then(|(l, e)| {
            let b = e
                .children()
                .find(|n| n.has_tag_name((NS_ASVG, "svgBlip")))?;
            Some((l, e, b, b.attribute((NS_R, "embed"))?.to_string()))
        });

    let pic = load(cx, &file)?;
    let new_svg = pic.s.kind == Kind::Svg;
    if new_svg && filled {
        return Err(Fail::Bad(format!(
            "{who} is a shape filled with a picture: its picture can be a PNG or JPEG, not an SVG (add_picture places an SVG)"
        )));
    }
    let (main_bytes, main_kind) = pic.main();
    let main = route(cx.pkg, &xml, &rid, &old_main, main_kind);
    let svg_route = match (&svg_el, new_svg) {
        (Some((_, _, _, srid)), true) => match rel_of(srid) {
            Some(part) => Some(route(cx.pkg, &xml, srid, &part, Kind::Svg)),
            None => Some(Route::New),
        },
        (None, true) => Some(Route::New),
        (_, false) => None,
    };
    let added = room_for(cx.pkg, if new_svg { 2 } else { 1 })?;

    // A Morph this picture (or, in a group, its top-level group: R34 pairs
    // a group by its members' contents) paired across before its image
    // changes.
    let (watch, what) = match crate::edit::shapes::morph_whose(cx, r.slide, &s, "picture") {
        Some((id, name, what)) => (
            crate::edit::shapes::morph_watch(cx, r.slide, id, &name),
            what,
        ),
        None => (None, String::new()),
    };
    // Everything is checked: change the package.
    let x = Pfx::at(blip);
    let mut edits = Vec::new();
    let mut blip_tag = Vec::new();
    let mut said = Vec::new();
    let mut dropped = Vec::new();
    match &main {
        Route::Swap(part) => {
            cx.pkg.swap(part, main_bytes.clone()).map_err(Fail::Bad)?;
            said.push(format!("{} rewritten", edit::q(part)));
        }
        Route::New => {
            let part = media_part(cx.pkg, &added, &main_bytes, main_kind)?;
            let new = image_rel(cx.pkg, &at.part, &part)?;
            blip_tag.push(edit::set_attr(&xml, blip, &format!("{}embed", x.r), &new));
            said.push(format!("stored as {part}"));
            dropped.push((rid.clone(), old_main.clone()));
        }
    }
    match (&svg_el, &svg_route) {
        (Some((_, _, sb, srid)), Some(Route::New)) => {
            let part = media_part(cx.pkg, &added, &Bytes::File(file.clone()), Kind::Svg)?;
            let new = image_rel(cx.pkg, &at.part, &part)?;
            let rp = Pfx::at(*sb).r;
            edits.push(edit::set_attr(&xml, *sb, &format!("{rp}embed"), &new));
            said.push(format!("SVG stored as {part}"));
            if let Some(old) = rel_of(srid) {
                dropped.push((srid.clone(), old));
            }
        }
        (Some(_), Some(Route::Swap(part))) => {
            cx.pkg
                .swap(part, Bytes::File(file.clone()))
                .map_err(Fail::Bad)?;
            said.push(format!("{} rewritten", edit::q(part)));
        }
        (None, Some(_)) => {
            let part = media_part(cx.pkg, &added, &Bytes::File(file.clone()), Kind::Svg)?;
            let new = image_rel(cx.pkg, &at.part, &part)?;
            let ext = svg_ext(&x, &new);
            match blip.children().find(|n| n.has_tag_name((NS_A, "extLst"))) {
                Some(l) => match edit::content_end(&xml, l) {
                    Some(end) => edits.push(Splice::insert(end, ext)),
                    None => {
                        let tag = edit::start_tag(&xml, l);
                        let open = xml.get(tag.start..tag.end - 2).unwrap_or("");
                        edits.push(Splice::new(tag, format!("{open}>{ext}</{}extLst>", x.a)));
                    }
                },
                None => {
                    let list = format!("<{a}extLst>{ext}</{a}extLst>", a = x.a);
                    match edit::content_end(&xml, blip) {
                        Some(end) => edits.push(Splice::insert(end, list)),
                        None => {
                            // `<a:blip …/>`: opened, given the list, closed.
                            let tag = edit::start_tag(&xml, blip);
                            let opened = local(&xml, tag.clone(), std::mem::take(&mut blip_tag))?;
                            let opened = opened.strip_suffix("/>").unwrap_or(&opened).to_string();
                            edits.push(Splice::new(tag, format!("{opened}>{list}</{}blip>", x.a)));
                        }
                    }
                }
            }
            said.push(format!("SVG stored as {part}"));
        }
        (Some((l, e, _, srid)), None) => {
            let only = l.children().filter(|n| n.is_element()).count() == 1;
            edits.push(Splice::new(if only { l.range() } else { e.range() }, ""));
            if let Some(old) = rel_of(srid) {
                dropped.push((srid.clone(), old));
            }
        }
        (_, _) => {}
    }
    edits.extend(blip_tag);
    let crop = node
        .descendants()
        .find(|n| n.has_tag_name((NS_A, "srcRect")))
        .map(|n| {
            let v = |k: &str| {
                n.attribute(k)
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0)
            };
            Crop {
                l: v("l"),
                t: v("t"),
                r: v("r"),
                b: v("b"),
            }
        })
        .unwrap_or_default();
    let new_xml = edit::splice(&xml, edits).map_err(Fail::Bad)?;
    if new_xml != xml {
        cx.pkg
            .set(&at.part, new_xml.clone().into_bytes())
            .map_err(Fail::Bad)?;
    }
    // Relationships nothing in the slide names any more go, and a part
    // nothing in the package names any more goes with them.
    for (id, part) in dropped {
        if refs(&new_xml, &id) == 0 {
            edit::drop_rel(cx.pkg, &at.part, &id).map_err(Fail::Bad)?;
            if uses(cx.pkg, &part) == 0 && cx.pkg.has(&part) {
                cx.pkg.remove(&part).map_err(Fail::Bad)?;
            }
        }
    }

    let mut notes: Vec<String> = orientation_note(&pic).into_iter().collect();
    let rect = cx
        .slide_model(r.slide)
        .ok()
        .flatten()
        .and_then(|x| x.shapes.iter().find(|y| y.id == s.id && y.name == s.name))
        .and_then(|y| y.rect);
    if let Some(b) = rect.filter(|b| b.w > 0 && b.h > 0) {
        let keep_w = 1.0 - (crop.l + crop.r) as f64 / 100_000.0;
        let keep_h = 1.0 - (crop.t + crop.b) as f64 / 100_000.0;
        if keep_w > 0.0 && keep_h > 0.0 {
            let shown = pic.s.aspect() * keep_w / keep_h;
            let boxed = b.w as f64 / b.h as f64;
            if (shown / boxed - 1.0).abs() > ASPECT_SLACK {
                notes.push(format!(
                    "the new picture is {} in a {} box: it is stretched; set_box or a crop fixes it",
                    ratio_name(shown),
                    ratio_name(boxed)
                ));
            }
        }
        if let Some(n) = soft_note(&pic, b) {
            notes.push(n);
        }
    }
    notes.extend(crate::edit::shapes::morph_notes(cx, watch, &what));
    Ok(Done {
        line: format!(
            "{who}: picture replaced by {} ({}), {}",
            label(&file),
            pic.stored(),
            said.join(", ")
        ),
        notes,
        ..Done::default()
    })
}
