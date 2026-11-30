//! The picture operations on real decks (the timing corpus and the curated
//! themes' samples), with picture bytes made here.

use std::collections::BTreeMap;

use chimaera_plugin_api::serde_json::{json, Value};

use super::*;
use crate::edit::testkit::{corpus, pkg_of, written};
use crate::edit::{Applied, End, Files, Pkg};

// ---- picture bytes ----

fn png_bytes(w: u32, h: u32, dpi: Option<u32>, px: &dyn Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Some(d) = dpi {
            let ppm = (f64::from(d) / 0.0254).round() as u32;
            enc.set_pixel_dims(Some(png::PixelDimensions {
                xppu: ppm,
                yppu: ppm,
                unit: png::Unit::Meter,
            }));
        }
        let mut wr = enc.write_header().unwrap();
        let data: Vec<u8> = (0..h)
            .flat_map(|y| (0..w).flat_map(move |x| px(x, y)))
            .collect();
        wr.write_image_data(&data).unwrap();
    }
    out
}

/// A baseline JPEG, each 8×8 block one colour (DC only, quantizer 1):
/// small, valid, and drawn by every decoder.
fn jpeg_bytes(
    w: u16,
    h: u16,
    colour: &dyn Fn(u16, u16) -> [u8; 3],
    orientation: Option<u16>,
) -> Vec<u8> {
    let mut o = vec![0xFF, 0xD8];
    o.extend([0xFF, 0xE0, 0, 16]);
    o.extend(b"JFIF\0");
    o.extend([1, 1, 1, 0, 72, 0, 72, 0, 0]);
    if let Some(v) = orientation {
        let mut exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
        exif.extend((v).to_be_bytes());
        exif.extend([0, 0, 0, 0, 0, 0]);
        o.extend([0xFF, 0xE1]);
        o.extend(((exif.len() + 2) as u16).to_be_bytes());
        o.extend(exif);
    }
    o.extend([0xFF, 0xDB, 0, 67, 0]);
    o.extend([1u8; 64]);
    o.extend([0xFF, 0xC0, 0, 17, 8]);
    o.extend(h.to_be_bytes());
    o.extend(w.to_be_bytes());
    o.extend([3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
    let dc_bits = [0u8, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
    o.extend([0xFF, 0xC4, 0, 31, 0x00]);
    o.extend(dc_bits);
    o.extend(0u8..12);
    o.extend([0xFF, 0xC4, 0, 20, 0x10, 1]);
    o.extend([0u8; 15]);
    o.push(0x00);
    o.extend([0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 63, 0]);
    // DC codes, canonical from the counts.
    let mut codes = Vec::new();
    let mut code = 0u32;
    for (len, n) in dc_bits.iter().enumerate() {
        for _ in 0..*n {
            codes.push((code, len as u32 + 1));
            code += 1;
        }
        code <<= 1;
    }
    let mut bits: Vec<bool> = Vec::new();
    let put = |v: u32, n: u32, bits: &mut Vec<bool>| {
        for i in (0..n).rev() {
            bits.push(v >> i & 1 == 1);
        }
    };
    let mut prev = [0i32; 3];
    for by in 0..h.div_ceil(8) {
        for bx in 0..w.div_ceil(8) {
            let [r, g, b] = colour(bx * 8, by * 8);
            let (r, g, b) = (f64::from(r), f64::from(g), f64::from(b));
            let ycc = [
                0.299 * r + 0.587 * g + 0.114 * b,
                -0.1687 * r - 0.3313 * g + 0.5 * b + 128.0,
                0.5 * r - 0.4187 * g - 0.0813 * b + 128.0,
            ];
            for c in 0..3 {
                let dc = (8.0 * (ycc[c].clamp(0.0, 255.0) - 128.0)).round() as i32;
                let d = dc - prev[c];
                prev[c] = dc;
                let cat = if d == 0 {
                    0
                } else {
                    32 - d.unsigned_abs().leading_zeros()
                };
                let (cv, cl) = codes[cat as usize];
                put(cv, cl, &mut bits);
                let v = if d >= 0 { d } else { d + (1 << cat) - 1 };
                put(v as u32, cat, &mut bits);
                put(0, 1, &mut bits); // end of block
            }
        }
    }
    while !bits.len().is_multiple_of(8) {
        bits.push(true);
    }
    for byte in bits.chunks(8) {
        let v = byte.iter().fold(0u8, |a, b| a << 1 | u8::from(*b));
        o.push(v);
        if v == 0xFF {
            o.push(0);
        }
    }
    o.extend([0xFF, 0xD9]);
    o
}

const SVG: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<!-- a figure as a plotting library writes one -->
<svg xmlns="http://www.w3.org/2000/svg" width="480" height="270" viewBox="0 0 480 270">
  <rect width="480" height="270" fill="#e8f0fe"/>
  <circle cx="140" cy="135" r="100" fill="#1a73e8"/>
  <rect x="290" y="45" width="150" height="180" fill="none" stroke="#d93025" stroke-width="14"/>
</svg>
"##;

/// The SVG drawn at `k` times its size, framed in magenta: a render that
/// shows the frame shows the fallback, not the SVG.
fn svg_fallback(k: u32) -> Vec<u8> {
    let (w, h) = (480 * k, 270 * k);
    png_bytes(w, h, None, &|x, y| {
        let (fx, fy) = (x as f64 / k as f64, y as f64 / k as f64);
        if x < 6 * k || y < 6 * k || x >= w - 6 * k || y >= h - 6 * k {
            [255, 0, 255, 255]
        } else if (fx - 140.0).powi(2) + (fy - 135.0).powi(2) <= 100.0f64.powi(2) {
            [0x1a, 0x73, 0xe8, 255]
        } else if (283.0..=447.0).contains(&fx)
            && (38.0..=232.0).contains(&fy)
            && !((297.0..433.0).contains(&fx) && (52.0..218.0).contains(&fy))
        {
            [0xd9, 0x30, 0x25, 255]
        } else {
            [0xe8, 0xf0, 0xfe, 255]
        }
    })
}

fn wide_png() -> Vec<u8> {
    png_bytes(1600, 900, Some(144), &|x, y| {
        let line = x % 200 < 6 || y % 150 < 6;
        if line {
            [40, 40, 40, 255]
        } else {
            [(x / 7) as u8, (y / 4) as u8, 160, 255]
        }
    })
}

fn tall_png() -> Vec<u8> {
    png_bytes(600, 900, None, &|x, y| {
        if (x / 100 + y / 100) % 2 == 0 {
            [20, 120, 60, 255]
        } else {
            [240, 200, 40, 255]
        }
    })
}

/// The proportions of the corpus picture's box (2743200 × 2011680 EMU).
fn same_png() -> Vec<u8> {
    png_bytes(1500, 1100, None, &|x, y| {
        [(x / 6) as u8, 90, (y / 5) as u8, 255]
    })
}

fn photo_jpg(orientation: Option<u16>) -> Vec<u8> {
    jpeg_bytes(
        800,
        600,
        &|x, y| [(x / 4) as u8, (y * 2 / 5) as u8, 200 - (x / 8) as u8],
        orientation,
    )
}

// ---- files ----

#[derive(Default, Clone)]
struct Fake {
    files: BTreeMap<String, Vec<u8>>,
    /// Sizes that differ from the bytes (a file too big to make here).
    sizes: BTreeMap<String, u64>,
    outputs: BTreeMap<String, Vec<u8>>,
    fallbacks: BTreeMap<String, Bytes>,
}

impl Fake {
    fn with(mut self, path: &str, bytes: Vec<u8>) -> Fake {
        self.files.insert(path.into(), bytes);
        self
    }

    /// The bytes of a streamed part.
    fn bytes(&self, b: &Bytes) -> Vec<u8> {
        match b {
            Bytes::Mem(v) => v.clone(),
            Bytes::File(p) => self.files[p].clone(),
            Bytes::Output(p) => self.outputs[p].clone(),
        }
    }
}

impl Files for Fake {
    fn stat(&self, path: &str) -> Result<(u64, u64), String> {
        let b = self
            .files
            .get(path)
            .ok_or_else(|| format!("{path}: no such file"))?;
        Ok((*self.sizes.get(path).unwrap_or(&(b.len() as u64)), 1))
    }
    fn read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
        let b = self
            .files
            .get(path)
            .ok_or_else(|| format!("{path}: no such file"))?;
        let s = (offset as usize).min(b.len());
        let e = (s + cap as usize).min(b.len());
        Ok(b[s..e].to_vec())
    }
    fn fallback(&self, svg: &str) -> Option<(Bytes, Vec<u8>)> {
        let b = self.fallbacks.get(svg)?.clone();
        let head = self.bytes(&b);
        Some((b, head[..head.len().min(HEAD as usize)].to_vec()))
    }
}

/// Every picture of these tests, the SVG's fallback made by "the tool".
fn files() -> Fake {
    let mut f = Fake::default()
        .with("figs/wide.png", wide_png())
        .with("figs/tall.png", tall_png())
        .with("figs/same.png", same_png())
        .with("figs/photo.jpg", photo_jpg(None))
        .with("figs/turned.jpg", photo_jpg(Some(6)))
        .with("figs/plot.svg", SVG.as_bytes().to_vec())
        .with(
            "figs/tiny.png",
            png_bytes(40, 30, None, &|_, _| [9, 9, 9, 255]),
        );
    f.outputs
        .insert("media/k1/plot.png".into(), svg_fallback(4));
    f.fallbacks.insert(
        "figs/plot.svg".into(),
        Bytes::Output("media/k1/plot.png".into()),
    );
    f
}

fn theme(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/themes/out/{name}.pptx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn run(pkg: &mut Pkg, f: &Fake, ops: Value) -> Result<Applied, String> {
    let mut cx = Cx::new(pkg, f, 7);
    edit::apply(&mut cx, ops.as_array().unwrap(), None)
}

fn done(a: &Applied, i: usize) -> &Done {
    match &a.ends[i].1 {
        End::Done(d) => d,
        End::Left(w) => panic!("left out: {w}"),
    }
}

/// What changed: (replaced, added, removed) part names, sorted.
fn changed(pkg: &Pkg) -> (Vec<String>, Vec<String>, Vec<String>) {
    let c = pkg.changes();
    let mut r: Vec<String> = c.replaced.iter().map(|(n, _)| n.clone()).collect();
    let mut a: Vec<String> = c.added.iter().map(|(n, _)| n.clone()).collect();
    let mut d = c.removed.clone();
    r.sort();
    a.sort();
    d.sort();
    (r, a, d)
}

fn names(v: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

/// The model's shape (it must read).
fn model(pkg: &Pkg, slide: u32, id: u32) -> pptx::Shape {
    let deck = pkg.deck().unwrap();
    deck.slides
        .iter()
        .find(|s| s.id == slide)
        .unwrap()
        .shapes
        .iter()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("slide {slide} has no #{id}"))
        .clone()
}

fn rect_in(x: f64, y: f64, w: f64, h: f64) -> Rect {
    let e = |v: f64| (v * pptx::EMU_IN).round() as i64;
    Rect {
        x: e(x),
        y: e(y),
        w: e(w),
        h: e(h),
    }
}

fn slide_xml(pkg: &Pkg, part: &str) -> String {
    pkg.text(part).unwrap().to_string()
}

fn refused(r: Result<Applied, String>, has: &str) {
    match r {
        Err(e) => assert!(e.contains(has), "{e}"),
        Ok(a) => panic!("not refused ({has}): {:?}", a.ends),
    }
}

/// academic-sample's slide 269 with its picture turned into the empty
/// placeholder its layout has, as PowerPoint writes one on a new slide.
fn placeholder_deck(ph: &str) -> Vec<u8> {
    let orig = theme("academic-sample");
    let mut pkg = pkg_of(&orig);
    let part = "ppt/slides/slide14.xml";
    let xml = slide_xml(&pkg, part);
    let s = xml.find("<p:pic>").unwrap();
    let e = xml.find("</p:pic>").unwrap() + "</p:pic>".len();
    let sp = format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"5\" name=\"Picture Placeholder 4\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr/></p:sp>"
    );
    let new = format!("{}{sp}{}", &xml[..s], &xml[e..]);
    pkg.set(part, new.into_bytes()).unwrap();
    edit::drop_rel(&mut pkg, part, "rId2").unwrap();
    pkg.remove("ppt/media/image1.png").unwrap();
    written(&orig, &pkg, &|_| Vec::new())
}

// ---- sniffing ----

#[test]
fn a_png_says_its_size_and_density() {
    let s = sniff(&wide_png(), true).unwrap().unwrap();
    assert_eq!((s.kind, s.w, s.h), (Kind::Png, 1600.0, 900.0));
    let (dx, dy) = s.dpi.unwrap();
    assert!(
        (dx - 144.0).abs() < 0.1 && (dy - 144.0).abs() < 0.1,
        "{dx} {dy}"
    );
    assert_eq!(s.what(), "PNG 1600×900");
    assert!((s.aspect() - 16.0 / 9.0).abs() < 1e-9);
    // Only the head: enough.
    assert_eq!(sniff(&wide_png()[..40], false).unwrap().unwrap().w, 1600.0);
    let t = sniff(&tall_png(), true).unwrap().unwrap();
    assert_eq!(t.dpi, None);
}

#[test]
fn a_jpeg_says_its_size_density_and_orientation() {
    let j = photo_jpg(None);
    let s = sniff(&j, true).unwrap().unwrap();
    assert_eq!(
        (s.kind, s.w, s.h, s.dpi),
        (Kind::Jpeg, 800.0, 600.0, Some((72.0, 72.0)))
    );
    assert_eq!(s.orientation, None);
    let t = sniff(&photo_jpg(Some(6)), true).unwrap().unwrap();
    assert_eq!(t.orientation, Some(6));
    // Little-endian EXIF too.
    let le = b"II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x03\0\0\0\0\0\0\0";
    assert_eq!(exif_orientation(le), Some(3));
    assert_eq!(exif_orientation(b"XX"), None);
    // Cut before its frame header: more is needed, or it is damaged.
    assert_eq!(sniff(&j[..30], false).unwrap(), None);
    assert!(sniff(&j[..30], true).unwrap_err().contains("damaged JPEG"));
}

fn svg_size(s: &str) -> Result<(f64, f64), String> {
    sniff(s.as_bytes(), true).map(|o| {
        let s = o.unwrap();
        assert_eq!(s.kind, Kind::Svg);
        (s.w, s.h)
    })
}

fn close(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
}

#[test]
fn an_svg_says_its_size_in_any_unit_or_by_its_viewbox() {
    let one = |w: &str, h: &str| {
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\"/>")
    };
    assert!(close(svg_size(&one("400", "300")).unwrap(), (400.0, 300.0)));
    assert!(close(
        svg_size(&one("400px", "300px")).unwrap(),
        (400.0, 300.0)
    ));
    assert!(close(svg_size(&one("72pt", "36pt")).unwrap(), (96.0, 48.0)));
    assert!(close(svg_size(&one("2in", "1in")).unwrap(), (192.0, 96.0)));
    assert!(close(
        svg_size(&one("25.4mm", "50.8mm")).unwrap(),
        (96.0, 192.0)
    ));
    assert!(close(
        svg_size(&one("2.54cm", "1.27cm")).unwrap(),
        (96.0, 48.0)
    ));
    assert!(close(svg_size(&one("1e2", "5E1")).unwrap(), (100.0, 50.0)));
    // A percentage or an em is no size: the viewBox is.
    let vb =
        "<svg viewBox='0 0 160 90' width='100%' height=\"2em\" xmlns='http://www.w3.org/2000/svg'>";
    assert!(close(svg_size(vb).unwrap(), (160.0, 90.0)));
    let only_vb =
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"-10,-10 200,100\"><g/></svg>";
    assert!(close(svg_size(only_vb).unwrap(), (200.0, 100.0)));
    let w_vb = "<svg width=\"400\" viewBox=\"0 0 200 100\">";
    assert!(close(svg_size(w_vb).unwrap(), (400.0, 200.0)));
    let h_vb = "<svg height=\"50pt\" viewBox=\"0 0 200 100\">";
    assert!(close(
        svg_size(h_vb).unwrap(),
        (50.0 * 4.0 / 3.0 * 2.0, 50.0 * 4.0 / 3.0)
    ));
    // After a BOM, a declaration, comments and a DOCTYPE with a subset.
    let long = format!(
        "\u{feff}<?xml version=\"1.0\"?>\n<!-- {} -->\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"x\" [ <!ENTITY a \"b\"> ]>\n<svg:svg xmlns:svg=\"http://www.w3.org/2000/svg\" width=\"3in\" height=\"2in\">",
        "x".repeat(70_000)
    );
    assert!(close(svg_size(&long).unwrap(), (288.0, 192.0)));
    // The head ends inside the comment: more is needed.
    assert_eq!(
        sniff(&long.as_bytes()[..HEAD as usize], false).unwrap(),
        None
    );
    let (w, h) = svg_size(SVG).unwrap();
    assert!(close((w, h), (480.0, 270.0)));
}

#[test]
fn hostile_and_foreign_files_are_refused_in_words() {
    let err = |b: &[u8]| sniff(b, true).unwrap_err();
    assert_eq!(err(b"%PDF-1.7\n..."), "is a PDF: export it as SVG or PNG");
    assert!(err(b"GIF89a....").contains("GIF"));
    assert!(err(b"RIFF\0\0\0\0WEBPVP8 ").contains("WebP"));
    assert!(err(b"PK\x03\x04....").contains("ZIP"));
    assert!(err(&[0x1F, 0x8B, 8, 0]).contains("gzip"));
    assert!(err(b"hello world, not a picture").contains("not a PNG, JPEG or SVG"));
    assert!(err(b"").contains("empty"));
    assert!(err(b"<html><body/></html>").contains("root element is \"<html>\""));
    assert!(
        err(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect/></svg>").contains("without a size")
    );
    assert!(err(b"<svg width=\"0\" height=\"10\"/>").contains("size 0"));
    assert!(err(b"<svg viewBox=\"0 0 0 10\"/>").contains("size 0"));
    assert!(err(b"<svg width=\"100000\" height=\"1\"/>").contains("1,000 times"));
    assert!(err(b"<svg width=\"10\" height=\"10\"").contains("damaged SVG"));
    assert!(err(&[b'<', 0xC3, 0x28, b'>']).contains("UTF-8"));
    // A PNG cut short, one of no size, one too large.
    let p = wide_png();
    assert!(err(&p[..20]).contains("cut short"));
    assert_eq!(sniff(&p[..20], false).unwrap(), None);
    let mut big = p[..33].to_vec();
    big[16..20].copy_from_slice(&40_000u32.to_be_bytes());
    assert!(err(&big).contains("30,000 px"), "{}", err(&big));
    big[16..20].copy_from_slice(&0u32.to_be_bytes());
    assert!(err(&big).contains("no size"));
    let mut bad = p[..33].to_vec();
    bad[12..16].copy_from_slice(b"IDAT");
    assert!(err(&bad).contains("IHDR"));
    // A PNG chunk length that runs past the end ends the walk.
    let mut runaway = p[..33].to_vec();
    runaway.extend(u32::MAX.to_be_bytes());
    runaway.extend(b"tEXt");
    assert_eq!(sniff(&runaway, true).unwrap().unwrap().w, 1600.0);
    // A JPEG of 0 rows, and a damaged one.
    let mut j = photo_jpg(None);
    let sof = j.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    j[sof + 5..sof + 7].copy_from_slice(&0u16.to_be_bytes());
    assert!(err(&j).contains("no size"));
    assert!(err(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 1]).contains("damaged JPEG"));
    assert!(err(&[0xFF, 0xD8, 0xFF, 0xDA, 0, 2]).contains("damaged JPEG"));
}

#[test]
fn paths_stay_in_the_workspace() {
    assert_eq!(clean_path("./figs/a.png").as_deref(), Some("figs/a.png"));
    assert_eq!(clean_path(" a.png ").as_deref(), Some("a.png"));
    for bad in [
        "",
        "/etc/a.png",
        "~/a.png",
        "../a.png",
        "a/../b.png",
        "a//b.png",
        "C:\\a.png",
        "c:/a.png",
        "a/./b.png",
    ] {
        assert_eq!(clean_path(bad), None, "{bad}");
    }
    assert_eq!(beside("figs/x.svg"), "figs/x.png");
}

// ---- fitting ----

#[test]
fn contain_and_cover_keep_the_proportions() {
    let b = Rect {
        x: 100,
        y: 200,
        w: 1600,
        h: 900,
    };
    // A square in 16:9: as tall as the box, centred.
    assert_eq!(
        contain(1.0, b),
        Rect {
            x: 450,
            y: 200,
            w: 900,
            h: 900
        }
    );
    // Wider than the box: as wide, centred vertically.
    assert_eq!(
        contain(4.0, b),
        Rect {
            x: 100,
            y: 450,
            w: 1600,
            h: 400
        }
    );
    assert_eq!(contain(16.0 / 9.0, b), b);
    // Cover: a square in 16:9 loses top and bottom, 21.875 % each.
    assert_eq!(
        cover(1.0, b),
        Crop {
            t: 21875,
            b: 21875,
            ..Crop::default()
        }
    );
    assert_eq!(
        cover(4.0, b),
        Crop {
            l: 27778,
            r: 27778,
            ..Crop::default()
        }
    );
    assert_eq!(cover(16.0 / 9.0, b), Crop::default());
    assert_eq!(Crop::default().xml("a:"), "");
    assert_eq!(
        cover(1.0, b).xml("a:"),
        "<a:srcRect t=\"21875\" b=\"21875\"/>"
    );
    assert_eq!(ratio_name(16.0 / 9.0), "16:9");
    assert_eq!(ratio_name(0.75), "3:4");
    assert_eq!(ratio_name(1.42), "1.42:1");
}

// ---- add_picture ----

#[test]
fn a_png_goes_in_a_box_contained() {
    let f = files();
    let mut pkg = pkg_of(&theme("academic-sample"));
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": 268, "file": "figs/wide.png",
                "box": {"x": 1, "y": 1.5, "w": 6, "h": 5}, "alt": "A grid & a gradient"}]),
    )
    .unwrap();
    let d = done(&a, 0);
    let want = contain(16.0 / 9.0, rect_in(1.0, 1.5, 6.0, 5.0));
    let s = model(
        &pkg,
        268,
        d.made
            .map(|m| match m {
                Made::Shape { id, .. } => id,
                Made::Slide(_) => 0,
            })
            .unwrap(),
    );
    assert_eq!(
        d.made,
        Some(Made::Shape {
            slide: 268,
            id: s.id
        })
    );
    assert_eq!((s.elem, s.rect), ("pic", Some(want)));
    assert_eq!(s.name, format!("Picture {}", s.id - 1));
    assert!(
        d.line.starts_with(&format!(
            "slide 268 #{} \"Picture {}\": picture added at 1,",
            s.id,
            s.id - 1
        )),
        "{}",
        d.line
    );
    assert!(
        d.line.contains(&box_text(want)) && d.line.contains("PNG 1600×900"),
        "{}",
        d.line
    );
    let xml = slide_xml(&pkg, "ppt/slides/slide13.xml");
    assert!(xml.contains(&format!("<p:cNvPr id=\"{}\" name=\"Picture {}\" descr=\"A grid &amp; a gradient\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId2\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm>", s.id, s.id - 1)), "{xml}");
    assert!(xml
        .contains("<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>"));
    assert_eq!(
        changed(&pkg),
        (
            names(&[
                "ppt/slides/slide13.xml",
                "ppt/slides/_rels/slide13.xml.rels"
            ]),
            names(&["ppt/media/image2.png"]),
            vec![]
        )
    );
    assert_eq!(
        pkg.changes().added[0].1,
        Bytes::File("figs/wide.png".into())
    );
}

#[test]
fn cover_fills_the_box_and_crops_evenly() {
    let f = files();
    let mut pkg = pkg_of(&corpus("objects"));
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": 256, "file": "figs/tall.png",
                "box": {"x": 1, "y": 4, "w": 4, "h": 2}, "fit": "cover", "name": "Chequers"}]),
    )
    .unwrap();
    let d = done(&a, 0);
    let Some(Made::Shape { id, .. }) = d.made else {
        panic!()
    };
    let s = model(&pkg, 256, id);
    assert_eq!(
        (s.rect, s.name.as_str()),
        (Some(rect_in(1.0, 4.0, 4.0, 2.0)), "Chequers")
    );
    // 2:3 in 2:1: two thirds of the height kept... a third cut, each side 33.333 %.
    let xml = slide_xml(&pkg, "ppt/slides/slide1.xml");
    assert!(
        xml.contains("<a:srcRect t=\"33333\" b=\"33333\"/><a:stretch>"),
        "{xml}"
    );
    assert!(d.line.contains("cropped to fill"), "{}", d.line);
    // objects' slide already relates image1.png; the new part is image2.
    assert_eq!(changed(&pkg).1, names(&["ppt/media/image2.png"]));
}

#[test]
fn a_jpeg_is_stored_as_jpeg_and_its_turn_is_noted() {
    let f = files();
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let slide = pkg.deck().unwrap().slides[0].id;
    let part = pkg.deck().unwrap().slides[0].part.clone();
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": slide, "file": "figs/turned.jpg",
                "box": {"x": 0.5, "y": 0.5, "w": 4, "h": 3}}]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(d.line.contains("JPEG 800×600"), "{}", d.line);
    assert!(
        d.notes.iter().any(|n| n.contains("turned 90°")),
        "{:?}",
        d.notes
    );
    let (rep, add, rem) = changed(&pkg);
    assert_eq!(add, names(&["ppt/media/image1.jpeg"]));
    assert!(rem.is_empty());
    let rels = crate::pptx::rels_name(&part);
    // paragraphs has a jpeg Default already: the content types stay.
    assert_eq!(rep, names(&[&part, &rels]));
    assert!(slide_xml(&pkg, edit::CT_NAME)
        .contains("<Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>"));
    pkg.deck().unwrap();
}

#[test]
fn an_svg_is_stored_with_its_png_fallback() {
    let f = files();
    let mut pkg = pkg_of(&theme("academic-sample"));
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": 268, "file": "figs/plot.svg",
                "box": {"x": 1, "y": 1.5, "w": 8, "h": 4.5}},
               {"op": "add_picture", "slide": 268, "file": "figs/plot.svg",
                "box": {"x": 9, "y": 1.5, "w": 4, "h": 4}}]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(
        d.line.contains("SVG with PNG fallback (1920×1080)"),
        "{}",
        d.line
    );
    let xml = slide_xml(&pkg, "ppt/slides/slide13.xml");
    assert!(xml.contains(&format!("<a:blip r:embed=\"rId2\"><a:extLst><a:ext uri=\"{SVG_EXT}\"><asvg:svgBlip xmlns:asvg=\"{NS_ASVG}\" r:embed=\"rId3\"/></a:ext></a:extLst></a:blip>")), "{xml}");
    // The second shares both parts and both relationships.
    assert_eq!(xml.matches("r:embed=\"rId2\"").count(), 2);
    let (rep, add, _) = changed(&pkg);
    assert_eq!(
        add,
        names(&["ppt/media/image2.png", "ppt/media/image3.svg"])
    );
    assert!(rep.contains(&edit::CT_NAME.to_string()));
    assert!(slide_xml(&pkg, edit::CT_NAME)
        .contains("<Default Extension=\"svg\" ContentType=\"image/svg+xml\"/>"));
    let c = pkg.changes();
    let by = |n: &str| c.added.iter().find(|(m, _)| m == n).unwrap().1.clone();
    assert_eq!(
        by("ppt/media/image2.png"),
        Bytes::Output("media/k1/plot.png".into())
    );
    assert_eq!(
        by("ppt/media/image3.svg"),
        Bytes::File("figs/plot.svg".into())
    );
    let rels = slide_xml(&pkg, "ppt/slides/_rels/slide13.xml.rels");
    assert!(rels.contains("Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/image3.svg\""), "{rels}");
    let Some(Made::Shape { id, .. }) = done(&a, 1).made else {
        panic!()
    };
    assert_eq!(
        model(&pkg, 268, id).rect,
        Some(contain(480.0 / 270.0, rect_in(9.0, 1.5, 4.0, 4.0)))
    );
}

#[test]
fn a_picture_fills_an_empty_placeholder_keeping_it() {
    for (ph, fit) in [
        ("<p:ph type=\"pic\" idx=\"1\"/>", "contain"),
        ("<p:ph type=\"pic\" idx=\"1\"/>", "cover"),
        ("<p:ph idx=\"1\"/>", "contain"),
    ] {
        let deck = placeholder_deck(ph);
        let mut pkg = pkg_of(&deck);
        let space = model(&pkg, 269, 5).rect.unwrap();
        assert_eq!(
            space,
            Rect {
                x: 0,
                y: 0,
                w: 12191695,
                h: 5257800
            }
        );
        let f = files();
        let a = run(
            &mut pkg,
            &f,
            json!([{"op": "add_picture", "placeholder": "269/5", "file": "figs/photo.jpg",
                    "fit": fit, "alt": "a photo"}]),
        )
        .unwrap();
        let d = done(&a, 0);
        assert_eq!(d.made, Some(Made::Shape { slide: 269, id: 5 }));
        let s = model(&pkg, 269, 5);
        assert_eq!(s.elem, "pic");
        assert_eq!(s.name, "Picture Placeholder 4");
        let xml = slide_xml(&pkg, "ppt/slides/slide14.xml");
        assert!(xml.contains(&format!("<p:pic><p:nvPicPr><p:cNvPr id=\"5\" name=\"Picture Placeholder 4\" descr=\"a photo\"/><p:cNvPicPr><a:picLocks noGrp=\"1\" noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr>{ph}</p:nvPr></p:nvPicPr><p:blipFill>")), "{xml}");
        assert!(!xml.contains("<p:sp><p:nvSpPr><p:cNvPr id=\"5\""));
        if fit == "cover" {
            assert_eq!(s.rect, Some(space));
            assert!(
                xml.contains("<a:srcRect t=\"") && xml.contains("</p:blipFill><p:spPr/></p:pic>"),
                "{xml}"
            );
        } else {
            assert_eq!(s.rect, Some(contain(4.0 / 3.0, space)));
        }
        assert!(
            d.line
                .starts_with("slide 269 #5 \"Picture Placeholder 4\": placeholder filled"),
            "{}",
            d.line
        );
        assert_eq!(
            changed(&pkg),
            (
                names(&[
                    "ppt/slides/slide14.xml",
                    "ppt/slides/_rels/slide14.xml.rels"
                ]),
                names(&["ppt/media/image1.jpeg"]),
                vec![]
            )
        );
        refused(
            run(
                &mut pkg,
                &f,
                json!([{"op": "add_picture", "placeholder": "269/5", "file": "figs/wide.png"}]),
            ),
            "already holds a picture",
        );
    }
}

#[test]
fn add_picture_refuses_in_words() {
    let f = files()
        .with("figs/fig.pdf", b"%PDF-1.5\n".to_vec())
        .with("figs/really-png.svg", wide_png())
        .with("figs/huge.png", wide_png())
        .with("figs/lone.svg", SVG.as_bytes().to_vec());
    let mut f = f;
    f.sizes.insert("figs/huge.png".into(), 80 << 20);
    let bx = json!({"x": 1, "y": 1, "w": 4, "h": 3});
    let one = |op: Value| {
        let mut pkg = pkg_of(&theme("academic-sample"));
        let r = run(&mut pkg, &f, json!([op]));
        assert!(pkg.changes().is_empty());
        r
    };
    refused(
        one(json!({"op": "add_picture", "slide": 268, "file": "figs/fig.pdf", "box": bx})),
        "\"figs/fig.pdf\" is a PDF: export it as SVG or PNG",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 268, "file": "figs/really-png.svg", "box": bx})),
        "is a PNG by its content: name it .png",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 268, "file": "figs/huge.png", "box": bx})),
        "80 MiB",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 268, "file": "figs/none.png", "box": bx})),
        "can't be read",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 268, "file": "../x.png", "box": bx})),
        "not a path inside",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 268, "file": "/abs.png", "box": bx})),
        "not a path inside",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 268, "box": bx})),
        "give `file`",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 268, "file": "figs/lone.svg", "box": bx})),
        "no PNG beside \"figs/lone.svg\" and none could be made",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 268, "file": "figs/wide.png"})),
        "give `box`",
    );
    refused(
        one(
            json!({"op": "add_picture", "slide": 268, "file": "figs/wide.png", "box": bx, "placeholder": "268/2"}),
        ),
        "one of them",
    );
    refused(
        one(
            json!({"op": "add_picture", "slide": 268, "file": "figs/wide.png", "box": bx, "fit": "stretch"}),
        ),
        "fit:",
    );
    refused(
        one(
            json!({"op": "add_picture", "slide": 268, "file": "figs/wide.png", "box": {"x": 1, "y": 1, "w": 0, "h": 1}}),
        ),
        "over 0",
    );
    refused(
        one(json!({"op": "add_picture", "slide": 999, "file": "figs/wide.png", "box": bx})),
        "slide id 999 is not in the deck",
    );
    refused(
        one(
            json!({"op": "add_picture", "slide": 268, "file": "figs/wide.png", "box": bx, "name": ""}),
        ),
        "name:",
    );
    // Placeholders: a title, one with text, not one, not on that slide.
    refused(
        one(json!({"op": "add_picture", "placeholder": "269/2", "file": "figs/wide.png"})),
        "is a \"title\" placeholder",
    );
    refused(
        one(json!({"op": "add_picture", "placeholder": "269/4", "file": "figs/wide.png"})),
        "has text",
    );
    refused(
        one(json!({"op": "add_picture", "placeholder": "269/5", "file": "figs/wide.png"})),
        "#5 \"Picture 4\" is not a placeholder",
    );
    refused(
        one(json!({"op": "add_picture", "placeholder": "269/9", "file": "figs/wide.png"})),
        "slide 269 has no shape #9",
    );
    refused(
        one(
            json!({"op": "add_picture", "slide": 268, "placeholder": "269/4", "file": "figs/wide.png"}),
        ),
        "is not on slide 268",
    );
    let mut pkg = pkg_of(&corpus("objects"));
    refused(
        run(
            &mut pkg,
            &f,
            json!([{"op": "add_picture", "placeholder": "256/3", "file": "figs/wide.png"}]),
        ),
        "is not a placeholder",
    );
    // Seventeen pictures: the host streams sixteen in one write.
    let mut many = files();
    let mut ops = Vec::new();
    for i in 0..17 {
        let n = format!("figs/p{i}.png");
        many = many.with(&n, tall_png());
        ops.push(json!({"op": "add_picture", "slide": 268, "file": n, "box": bx}));
    }
    let mut pkg = pkg_of(&theme("academic-sample"));
    refused(
        run(&mut pkg, &many, Value::Array(ops)),
        "operation 17 (add_picture): at most 16 picture files",
    );
}

#[test]
fn a_small_picture_in_a_big_box_is_noted() {
    let f = files();
    let mut pkg = pkg_of(&theme("academic-sample"));
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": 268, "file": "figs/tiny.png", "box": {"x": 1, "y": 1, "w": 8, "h": 6}}]),
    )
    .unwrap();
    assert!(
        done(&a, 0).notes.iter().any(|n| n.contains("look soft")),
        "{:?}",
        done(&a, 0).notes
    );
}

// ---- replace_picture ----

#[test]
fn the_same_kind_rewrites_the_part_in_place() {
    let f = files();
    let mut pkg = pkg_of(&corpus("objects"));
    let before = slide_xml(&pkg, "ppt/slides/slide1.xml");
    let a = run(&mut pkg, &f, json!([{"op": "replace_picture", "shape": "256/2", "name": "Pic", "file": "figs/same.png"}])).unwrap();
    let d = done(&a, 0);
    assert!(d.line.starts_with("slide 256 #2 \"Pic\": picture replaced by \"figs/same.png\" (PNG 1500×1100), \"ppt/media/image1.png\" rewritten"), "{}", d.line);
    assert!(d.notes.is_empty(), "{:?}", d.notes);
    // Only the bytes change: the slide's XML stays byte for byte.
    assert_eq!(slide_xml(&pkg, "ppt/slides/slide1.xml"), before);
    assert_eq!(
        changed(&pkg),
        (names(&["ppt/media/image1.png"]), vec![], vec![])
    );
    assert_eq!(
        pkg.changes().replaced[0].1,
        Bytes::File("figs/same.png".into())
    );
    assert_eq!(
        model(&pkg, 256, 2).rect,
        Some(Rect {
            x: 548640,
            y: 914400,
            w: 2743200,
            h: 2011680
        })
    );
}

#[test]
fn another_kind_gets_a_new_part_and_the_old_one_goes() {
    let f = files();
    let mut pkg = pkg_of(&corpus("objects"));
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/wide.png"}]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(
        d.line.contains("\"ppt/media/image1.png\" rewritten"),
        "{}",
        d.line
    );
    // A wide picture in the old box: said, not fixed.
    assert!(
        d.notes
            .iter()
            .any(|n| n.contains("the new picture is 16:9 in a 1.36:1 box: it is stretched")),
        "{:?}",
        d.notes
    );
    let a = run(
        &mut pkg_of(&corpus("objects")),
        &f,
        json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/photo.jpg"}]),
    )
    .unwrap();
    assert!(done(&a, 0).line.contains("ppt/media/image2.jpeg"));
    let mut pkg = pkg_of(&corpus("objects"));
    run(
        &mut pkg,
        &f,
        json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/photo.jpg"}]),
    )
    .unwrap();
    let xml = slide_xml(&pkg, "ppt/slides/slide1.xml");
    assert!(xml.contains("<a:blip r:embed=\"rId4\"/>"), "{xml}");
    let rels = slide_xml(&pkg, "ppt/slides/_rels/slide1.xml.rels");
    assert!(
        !rels.contains("image1.png") && rels.contains("../media/image2.jpeg"),
        "{rels}"
    );
    assert_eq!(
        changed(&pkg),
        (
            names(&["ppt/slides/slide1.xml", "ppt/slides/_rels/slide1.xml.rels"]),
            names(&["ppt/media/image2.jpeg"]),
            names(&["ppt/media/image1.png"])
        )
    );
    assert_eq!(
        model(&pkg, 256, 2).rect,
        Some(Rect {
            x: 548640,
            y: 914400,
            w: 2743200,
            h: 2011680
        })
    );
}

#[test]
fn a_shared_part_is_left_to_the_others() {
    let f = files();
    let mut pkg = pkg_of(&theme("academic-sample"));
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "add_picture", "slide": 268, "file": "figs/same.png", "box": {"x": 1, "y": 2, "w": 3, "h": 2.2}},
            {"op": "add_picture", "slide": 270, "file": "figs/same.png", "box": {"x": 1, "y": 2, "w": 3, "h": 2.2}},
            {"op": "replace_picture", "shape": "@2", "file": "figs/tall.png"}
        ]),
    )
    .unwrap();
    assert!(
        done(&a, 2).line.contains("stored as ppt/media/image3.png"),
        "{}",
        done(&a, 2).line
    );
    let (_, add, rem) = changed(&pkg);
    assert_eq!(
        add,
        names(&["ppt/media/image2.png", "ppt/media/image3.png"])
    );
    assert!(rem.is_empty());
    let c = pkg.changes();
    let by = |n: &str| c.added.iter().find(|(m, _)| m == n).unwrap().1.clone();
    assert_eq!(
        by("ppt/media/image2.png"),
        Bytes::File("figs/same.png".into())
    );
    assert_eq!(
        by("ppt/media/image3.png"),
        Bytes::File("figs/tall.png".into())
    );
    // Slide 270 dropped its relationship to the shared part; 268 keeps it.
    let r15 = slide_xml(&pkg, "ppt/slides/_rels/slide15.xml.rels");
    assert!(
        !r15.contains("image2.png") && r15.contains("image3.png"),
        "{r15}"
    );
    assert!(slide_xml(&pkg, "ppt/slides/_rels/slide13.xml.rels").contains("image2.png"));
    pkg.deck().unwrap();
}

#[test]
fn an_svg_comes_and_goes_with_its_extension() {
    let f = files();
    let mut pkg = pkg_of(&corpus("objects"));
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/plot.svg"}]),
    )
    .unwrap();
    let d = done(&a, 0);
    // The PNG fallback goes in the PNG's own part; the SVG in a new one.
    assert!(
        d.line
            .contains("\"ppt/media/image1.png\" rewritten, SVG stored as ppt/media/image2.svg"),
        "{}",
        d.line
    );
    let xml = slide_xml(&pkg, "ppt/slides/slide1.xml");
    assert!(xml.contains(&format!("<a:blip r:embed=\"rId2\"><a:extLst><a:ext uri=\"{SVG_EXT}\"><asvg:svgBlip xmlns:asvg=\"{NS_ASVG}\" r:embed=\"rId4\"/></a:ext></a:extLst></a:blip>")), "{xml}");
    assert_eq!(
        changed(&pkg),
        (
            names(&[
                "[Content_Types].xml",
                "ppt/media/image1.png",
                "ppt/slides/slide1.xml",
                "ppt/slides/_rels/slide1.xml.rels"
            ]),
            names(&["ppt/media/image2.svg"]),
            vec![]
        )
    );
    // And back to a PNG: the extension and the SVG go.
    let bytes = written(&corpus("objects"), &pkg, &|b| f.bytes(b));
    let mut pkg = pkg_of(&bytes);
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/same.png"}]),
    )
    .unwrap();
    assert!(
        done(&a, 0)
            .line
            .contains("\"ppt/media/image1.png\" rewritten"),
        "{}",
        done(&a, 0).line
    );
    let xml = slide_xml(&pkg, "ppt/slides/slide1.xml");
    assert!(xml.contains("<a:blip r:embed=\"rId2\"></a:blip>"), "{xml}");
    assert_eq!(
        changed(&pkg),
        (
            names(&[
                "ppt/media/image1.png",
                "ppt/slides/slide1.xml",
                "ppt/slides/_rels/slide1.xml.rels"
            ]),
            vec![],
            names(&["ppt/media/image2.svg"])
        )
    );
    // An SVG for an SVG: both parts rewritten, the XML untouched.
    let mut pkg = pkg_of(&written(
        &corpus("objects"),
        &{
            let mut p = pkg_of(&corpus("objects"));
            run(
                &mut p,
                &f,
                json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/plot.svg"}]),
            )
            .unwrap();
            p
        },
        &|b| f.bytes(b),
    ));
    let before = slide_xml(&pkg, "ppt/slides/slide1.xml");
    run(
        &mut pkg,
        &f,
        json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/plot.svg"}]),
    )
    .unwrap();
    assert_eq!(slide_xml(&pkg, "ppt/slides/slide1.xml"), before);
    assert_eq!(
        changed(&pkg).0,
        names(&["ppt/media/image1.png", "ppt/media/image2.svg"])
    );
}

#[test]
fn an_svg_goes_into_a_blip_that_has_children() {
    let f = files();
    let mut pkg = pkg_of(&corpus("objects"));
    let part = "ppt/slides/slide1.xml";
    let xml = slide_xml(&pkg, part).replace(
        "<a:blip r:embed=\"rId2\"/>",
        "<a:blip r:embed=\"rId2\"><a:alphaModFix amt=\"50000\"/></a:blip>",
    );
    pkg.set(part, xml.into_bytes()).unwrap();
    run(
        &mut pkg,
        &f,
        json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/plot.svg"}]),
    )
    .unwrap();
    let xml = slide_xml(&pkg, part);
    assert!(
        xml.contains("<a:alphaModFix amt=\"50000\"/><a:extLst><a:ext uri="),
        "{xml}"
    );
    pkg.deck().unwrap();
}

#[test]
fn replace_picture_refuses_in_words() {
    let f = files().with("figs/fig.pdf", b"%PDF-1.5\n".to_vec());
    let one = |deck: &[u8], op: Value| {
        let mut pkg = pkg_of(deck);
        let r = run(&mut pkg, &f, json!([op]));
        assert!(pkg.changes().is_empty());
        r
    };
    let objects = corpus("objects");
    refused(
        one(
            &objects,
            json!({"op": "replace_picture", "shape": "256/3", "file": "figs/wide.png"}),
        ),
        "is not a picture",
    );
    refused(
        one(
            &objects,
            json!({"op": "replace_picture", "shape": "256/2", "file": "figs/fig.pdf"}),
        ),
        "is a PDF",
    );
    refused(
        one(
            &objects,
            json!({"op": "replace_picture", "shape": "256/99", "file": "figs/wide.png"}),
        ),
        "slide 256 has no shape #99",
    );
    refused(
        one(
            &objects,
            json!({"op": "replace_picture", "shape": "256/2", "name": "Other", "file": "figs/wide.png"}),
        ),
        "is named \"Pic\"",
    );
    refused(
        one(&objects, json!({"op": "replace_picture", "shape": "256/2"})),
        "give `file`",
    );
    // A shape filled with a picture takes a PNG, not an SVG.
    let mut pkg = pkg_of(&objects);
    let part = "ppt/slides/slide1.xml";
    let xml = slide_xml(&pkg, part);
    let filled = xml.replacen(
        "<p:pic><p:nvPicPr><p:cNvPr id=\"2\" name=\"Pic\" descr=\"pptx-corpus-picture.png\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId2\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>",
        "<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Pic\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>",
        1,
    );
    let filled = filled.replacen(
        "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>",
        "<a:prstGeom prst=\"ellipse\"><a:avLst/></a:prstGeom><a:blipFill><a:blip r:embed=\"rId2\"/><a:stretch><a:fillRect/></a:stretch></a:blipFill></p:spPr></p:sp>",
        1,
    );
    assert_ne!(filled, xml);
    pkg.set(part, filled.into_bytes()).unwrap();
    let deck = written(&objects, &pkg, &|_| Vec::new());
    refused(
        one(
            &deck,
            json!({"op": "replace_picture", "shape": "256/2", "file": "figs/plot.svg"}),
        ),
        "not an SVG",
    );
    // …and a PNG is fine: the same kind, rewritten in place.
    let mut pkg = pkg_of(&deck);
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/same.png"}]),
    )
    .unwrap();
    assert!(done(&a, 0)
        .line
        .contains("\"ppt/media/image1.png\" rewritten"));
    // A linked picture has no part to change.
    let mut pkg = pkg_of(&objects);
    let linked =
        slide_xml(&pkg, part).replace("<a:blip r:embed=\"rId2\"/>", "<a:blip r:link=\"rId2\"/>");
    pkg.set(part, linked.into_bytes()).unwrap();
    let deck = written(&objects, &pkg, &|_| Vec::new());
    refused(
        one(
            &deck,
            json!({"op": "replace_picture", "shape": "256/2", "file": "figs/wide.png"}),
        ),
        "linked picture",
    );
}

#[test]
fn a_gone_shape_is_left_out_when_the_file_changed() {
    // With a changed file, Gone leaves only that operation out.
    let f = files();
    let mut pkg = pkg_of(&corpus("objects"));
    let snap = crate::snapshot::Snapshot::default();
    let mut cx = Cx::new(&mut pkg, &f, 7);
    let a = edit::apply(
        &mut cx,
        &[json!({"op": "replace_picture", "shape": "256/77", "file": "figs/wide.png"})],
        Some((&snap, &snap)),
    )
    .unwrap();
    assert_eq!(a.left(), 1);
    assert!(pkg.changes().is_empty());
}

// ---- for PowerPoint ----

/// Decks for the acceptance run in real PowerPoint: with `A3_OUT` set,
/// `a3-picture-<case>.pptx`, the pictures under `a3-picture-files/`, and
/// `a3-picture.json` (`[{deck, from, what, ops}]`).
#[test]
#[ignore]
fn accept_picture_decks() {
    let Ok(out) = std::env::var("A3_OUT") else {
        return;
    };
    let out = std::path::Path::new(&out);
    std::fs::create_dir_all(out.join("a3-picture-files/figs")).unwrap();
    let f = files();
    for (p, b) in f.files.iter().chain(f.outputs.iter()) {
        let to = out.join("a3-picture-files").join(p);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, b).unwrap();
    }
    let ph_pic = placeholder_deck("<p:ph type=\"pic\" idx=\"1\"/>");
    let ph_obj = placeholder_deck("<p:ph idx=\"1\"/>");
    let sample = theme("academic-sample");
    let objects = corpus("objects");
    let bx = json!({"x": 1, "y": 1.6, "w": 7, "h": 5.2});
    let prep = "slide 269's picture first turned into the empty picture placeholder of its layout (as PowerPoint writes one on a new slide), its image relationship and part removed";
    let cases: Vec<(&str, &[u8], &str, &str, Value)> = vec![
        ("png-contain", &sample, "academic-sample.pptx", "a 16:9 PNG (144 dpi) contained in a 7×5.2 in box on slide 268, alt text set", json!([{"op": "add_picture", "slide": 268, "file": "figs/wide.png", "box": bx, "alt": "A grid & a gradient"}])),
        ("png-cover", &sample, "academic-sample.pptx", "a 2:3 PNG covering a 7×5.2 in box (srcRect t/b)", json!([{"op": "add_picture", "slide": 268, "file": "figs/tall.png", "box": bx, "fit": "cover", "name": "Chequers"}])),
        ("jpeg-contain", &sample, "academic-sample.pptx", "a 4:3 baseline JPEG contained in a box", json!([{"op": "add_picture", "slide": 268, "file": "figs/photo.jpg", "box": bx}])),
        ("jpeg-cover", &objects, "objects.pptx", "a 4:3 JPEG covering a wide box (srcRect t/b); the deck has a jpeg Default already", json!([{"op": "add_picture", "slide": 256, "file": "figs/photo.jpg", "box": {"x": 0.6, "y": 4.4, "w": 8, "h": 2.5}, "fit": "cover"}])),
        ("svg-contain", &sample, "academic-sample.pptx", "an SVG with its PNG fallback (framed in magenta: a render that shows magenta drew the fallback) contained, twice: the second shares both parts", json!([{"op": "add_picture", "slide": 268, "file": "figs/plot.svg", "box": bx}, {"op": "add_picture", "slide": 268, "file": "figs/plot.svg", "box": {"x": 8.5, "y": 1.6, "w": 4, "h": 4}}])),
        ("svg-cover", &sample, "academic-sample.pptx", "an SVG covering a square box (srcRect l/r on an SVG blip)", json!([{"op": "add_picture", "slide": 268, "file": "figs/plot.svg", "box": {"x": 1, "y": 1.6, "w": 5, "h": 5}, "fit": "cover"}])),
        ("placeholder-pic", &ph_pic, "academic-sample.pptx", prep, json!([{"op": "add_picture", "placeholder": "269/5", "file": "figs/photo.jpg"}])),
        ("placeholder-pic-cover", &ph_pic, "academic-sample.pptx", prep, json!([{"op": "add_picture", "placeholder": "269/5", "file": "figs/plot.svg", "fit": "cover", "alt": "plot"}])),
        ("placeholder-obj", &ph_obj, "academic-sample.pptx", "as placeholder-pic, the placeholder written as a content placeholder (<p:ph idx=\"1\"/>, no type)", json!([{"op": "add_picture", "placeholder": "269/5", "file": "figs/wide.png"}])),
        ("replace-swap", &objects, "objects.pptx", "slide 256's PNG replaced by a PNG of the same proportions: only ppt/media/image1.png changes", json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/same.png"}])),
        ("replace-kind", &objects, "objects.pptx", "slide 256's PNG replaced by a JPEG: a new part, the old relationship and part removed", json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/photo.jpg"}])),
        ("replace-shared", &sample, "academic-sample.pptx", "one PNG placed on slides 268 and 270 (one part), then 270's replaced: a new part, 268 keeps the old", json!([{"op": "add_picture", "slide": 268, "file": "figs/same.png", "box": {"x": 1, "y": 2, "w": 3, "h": 2.2}}, {"op": "add_picture", "slide": 270, "file": "figs/same.png", "box": {"x": 1, "y": 2, "w": 3, "h": 2.2}}, {"op": "replace_picture", "shape": "@2", "file": "figs/tall.png"}])),
        ("replace-to-svg", &objects, "objects.pptx", "slide 256's PNG replaced by an SVG: the fallback rewrites the PNG part, svgBlip added", json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/plot.svg"}])),
    ];
    let mut list = Vec::new();
    let mut write = |name: &str, src: &[u8], from: &str, what: &str, ops: &Value| {
        let mut pkg = pkg_of(src);
        run(&mut pkg, &f, ops.clone()).unwrap();
        pkg.deck().unwrap();
        let deck = format!("a3-picture-{name}.pptx");
        std::fs::write(out.join(&deck), written(src, &pkg, &|b| f.bytes(b))).unwrap();
        list.push(json!({"deck": deck, "from": from, "what": what, "ops": ops}));
        written(src, &pkg, &|b| f.bytes(b))
    };
    for (name, src, from, what, ops) in &cases {
        write(name, src, from, what, ops);
    }
    // And back: the SVG deck's picture replaced by a PNG.
    let svg_deck = {
        let mut pkg = pkg_of(&objects);
        run(
            &mut pkg,
            &f,
            json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/plot.svg"}]),
        )
        .unwrap();
        written(&objects, &pkg, &|b| f.bytes(b))
    };
    write(
        "replace-from-svg",
        &svg_deck,
        "objects.pptx",
        "a3-picture-replace-to-svg.pptx's picture replaced by a PNG again: svgBlip and the SVG part removed",
        &json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/same.png"}]),
    );
    std::fs::write(
        out.join("a3-picture.json"),
        chimaera_plugin_api::serde_json::to_string_pretty(&list).unwrap(),
    )
    .unwrap();
}

// ---- a person's change since the agent's look ----

fn snap(pkg: &Pkg) -> crate::snapshot::Snapshot {
    crate::snapshot::Snapshot::of(&pkg.deck().unwrap(), "")
}

/// `ops` applied to the file as it is now, the agent having seen `seen`.
fn since(pkg: &mut Pkg, f: &Fake, seen: &crate::snapshot::Snapshot, ops: Value) -> Applied {
    let now = snap(pkg);
    let mut cx = Cx::new(pkg, f, 7);
    edit::apply(&mut cx, ops.as_array().unwrap(), Some((seen, &now))).unwrap()
}

fn left(a: &Applied, i: usize) -> &str {
    match &a.ends[i].1 {
        End::Left(w) => w,
        End::Done(d) => panic!("not left out: {}", d.line),
    }
}

#[test]
fn a_placeholder_the_person_filled_or_deleted_stays_theirs() {
    let deck = placeholder_deck("<p:ph type=\"pic\" idx=\"1\"/>");
    let f = files();
    let ask = json!([{"op": "add_picture", "placeholder": "269/5", "file": "figs/photo.jpg", "name": "Agent's"}]);
    // The person filled it with a picture of their own.
    let mut pkg = pkg_of(&deck);
    let seen = snap(&pkg);
    run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "placeholder": "269/5", "file": "figs/wide.png"}]),
    )
    .unwrap();
    let theirs = slide_xml(&pkg, "ppt/slides/slide14.xml");
    let a = since(&mut pkg, &f, &seen, ask.clone());
    assert_eq!(
        left(&a, 0),
        "slide 269 #5: it was changed since your last look"
    );
    assert_eq!(slide_xml(&pkg, "ppt/slides/slide14.xml"), theirs);
    // The person deleted it.
    let mut pkg = pkg_of(&deck);
    let seen = snap(&pkg);
    run(
        &mut pkg,
        &f,
        json!([{"op": "delete_shape", "shape": "269/5"}]),
    )
    .unwrap();
    let a = since(&mut pkg, &f, &seen, ask.clone());
    assert!(
        left(&a, 0).starts_with("slide 269 #5 \"Picture Placeholder 4\" was deleted"),
        "{}",
        left(&a, 0)
    );
    // A change elsewhere leaves it to the agent; `name` names the new
    // picture, it is no check against the placeholder's.
    let mut pkg = pkg_of(&deck);
    let seen = snap(&pkg);
    run(
        &mut pkg,
        &f,
        json!([{"op": "set_text", "shape": "257/2", "text": "The person's title"}]),
    )
    .unwrap();
    let a = since(&mut pkg, &f, &seen, ask);
    assert_eq!(done(&a, 0).made, Some(Made::Shape { slide: 269, id: 5 }));
    assert_eq!(model(&pkg, 269, 5).name, "Agent's");
}

#[test]
fn a_picture_the_person_changed_keeps_its_file() {
    let f = files();
    let ask = json!([{"op": "replace_picture", "shape": "256/2", "file": "figs/same.png"}]);
    // The person moved it: replacing its file would hand them another
    // picture than the one they placed.
    let mut pkg = pkg_of(&corpus("objects"));
    let seen = snap(&pkg);
    run(
        &mut pkg,
        &f,
        json!([{"op": "set_box", "shape": "256/2", "x": 3}]),
    )
    .unwrap();
    let before = pkg.changes();
    let a = since(&mut pkg, &f, &seen, ask.clone());
    assert_eq!(
        left(&a, 0),
        "slide 256 #2: it was changed since your last look"
    );
    assert_eq!(pkg.changes(), before);
    // Another shape changed: the picture's file is replaced.
    let mut pkg = pkg_of(&corpus("objects"));
    let seen = snap(&pkg);
    run(
        &mut pkg,
        &f,
        json!([{"op": "rename", "shape": "256/9", "to": "Turned"}]),
    )
    .unwrap();
    let a = since(&mut pkg, &f, &seen, ask);
    assert!(done(&a, 0).line.contains("picture replaced"));
    assert!(pkg
        .changes()
        .replaced
        .iter()
        .any(|(n, b)| n == "ppt/media/image1.png" && *b == Bytes::File("figs/same.png".into())));
}

#[test]
fn z_order_and_morph_from_need_no_look_check() {
    // Neither overwrites what a person changes: they run on the file as
    // it is now.
    let f = files();
    let mut pkg = pkg_of(&corpus("objects"));
    let seen = snap(&pkg);
    run(
        &mut pkg,
        &f,
        json!([{"op": "set_box", "shape": "256/3", "y": 4}]),
    )
    .unwrap();
    let files = crate::edit::testkit::ZipFiles(corpus("objects"));
    let now = snap(&pkg);
    let mut cx = Cx::new(&mut pkg, &files, 7);
    let a = edit::apply(
        &mut cx,
        json!([{"op": "z_order", "shape": "256/3", "to": "front"},
               {"op": "morph_from", "slide": 256}])
        .as_array()
        .unwrap(),
        Some((&seen, &now)),
    )
    .unwrap();
    assert_eq!(a.done(), 2);
}

// ---- a Morph pair a new picture breaks ----

#[test]
fn a_new_picture_on_a_morph_copy_says_it_fades_unless_paired() {
    let f = files();
    let mut pkg = pkg_of(&corpus("morph-pairs"));
    let src = edit::slide_list(&pkg).unwrap()[4].id;
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "morph_from", "slide": src},
            {"op": "replace_picture", "shape": "@1/2", "file": "figs/same.png"},
        ]),
    )
    .unwrap();
    let copy = match done(&a, 0).made {
        Some(edit::Made::Slide(id)) => id,
        ref m => panic!("{m:?}"),
    };
    let notes: Vec<&String> = done(&a, 1)
        .notes
        .iter()
        .filter(|n| n.contains("Morph"))
        .collect();
    // The copy's picture paired with the source (slide 5) and with slide 6,
    // a Morph from the copy now, by the same image: both pairs break.
    let next = edit::slide_list(&pkg).unwrap()[6].id;
    let say = |with: u32| {
        format!(
            "across the Morph with slide {with}, #2 no longer pairs (its picture changed): it fades. To morph it, give it and its partner the same !! name: {{\"op\": \"rename\", \"shape\": \"{copy}/2\", \"to\": \"!!p1\"}} on both slides"
        )
    };
    assert_eq!(notes, vec![&say(src), &say(next)]);

    let mut pkg = pkg_of(&corpus("morph-pairs"));
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "morph_from", "slide": src, "pair": [2]},
            {"op": "replace_picture", "shape": "@1/2", "file": "figs/same.png"},
        ]),
    )
    .unwrap();
    // Paired by its !! name (a !! shape pairs by its name only): the new
    // picture keeps that pair, and no note.
    assert!(
        done(&a, 1).notes.iter().all(|n| !n.contains("Morph")),
        "{:?}",
        done(&a, 1).notes
    );
}

/// R13 for a picture: a group pairs by its members' contents, so a member
/// picture's new image breaks its top-level group's pair, and the note
/// names the group (with the rename on the group), not the picture.
#[test]
fn a_new_picture_in_a_group_on_a_morph_slide_names_the_group_that_fades() {
    let f = files();
    let mut pkg = pkg_of(&corpus("morph-pairs"));
    let src = edit::slide_list(&pkg).unwrap()[4].clone();
    // Group g1's left member (#5) a picture of the slide's image1.png.
    let x = pkg.text(&src.part).unwrap().to_string();
    let from = x
        .find("<p:sp><p:nvSpPr><p:cNvPr id=\"5\" name=\"g1 left\"/>")
        .unwrap();
    let to = from + x[from..].find("</p:sp>").unwrap() + "</p:sp>".len();
    let pic = "<p:pic><p:nvPicPr><p:cNvPr id=\"5\" name=\"g1 pic\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId2\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"457200\" y=\"3017520\"/><a:ext cx=\"731520\" cy=\"731520\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>";
    let x = format!("{}{pic}{}", &x[..from], &x[to..]);
    pkg.set(&src.part, x.into_bytes()).unwrap();
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "morph_from", "slide": src.id},
            {"op": "replace_picture", "shape": "@1/5", "file": "figs/same.png"},
        ]),
    )
    .unwrap();
    let copy = match done(&a, 0).made {
        Some(edit::Made::Slide(id)) => id,
        ref m => panic!("{m:?}"),
    };
    let notes: Vec<&String> = done(&a, 1)
        .notes
        .iter()
        .filter(|n| n.contains("Morph"))
        .collect();
    assert_eq!(notes.len(), 1, "{notes:#?}");
    let n = notes[0];
    for want in [
        format!(
            "across the Morph with slide {}, #4 no longer pairs (",
            src.id
        ),
        "#5 in it changed): it fades".to_string(),
        format!("{{\"op\": \"rename\", \"shape\": \"{copy}/4\", \"to\": \"!!g1\"}} on both slides"),
    ] {
        assert!(n.contains(&want), "{want}\n{n}");
    }
}
