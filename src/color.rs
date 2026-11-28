//! Colour arithmetic for held emphasis colours (the timing contract's
//! R29), the same model as Chimaera's viewer (`pptxColor.ts`): a colour
//! PowerPoint wrote (`schemeClr`, `srgbClr`, … with its child transforms)
//! resolved against the slide's theme, an `hsl`/`rgb` offset (`by`) applied
//! to a drawn colour. Colours are read from the file only: six-digit hex
//! (the viewer's CSS reading of the page has no counterpart here).
//!
//! Every function computes in IEEE doubles in the TypeScript's order of
//! operations, so both give the same numbers: `tests/fixtures/color/`
//! holds vectors the TypeScript functions wrote, and the tests compare
//! every component exactly (bit for bit) — no tolerance. Rounding happens
//! only where the TypeScript rounds: `byte` (`Math.round` of a clamped
//! 0–255 value, half towards +∞) in `apply_by`'s `rgb` branch, and `hex`
//! when a computed colour is written.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::timing::{Clr, HeldColor};

/// A colour: r, g, b in 0–255 (unrounded), alpha 0–1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

/// A slide's theme colours: scheme name (`accent2`, `dk1`, …) → hex, and
/// the colour map (`bg1` → `lt1`, …).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Palette {
    pub scheme: HashMap<String, String>,
    pub map: HashMap<String, String>,
}

/// `Math.max(a, b)` / `Math.min(a, b)`: NaN wins, as in ECMAScript.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

fn clamp01(n: f64) -> f64 {
    js_min(1.0, js_max(0.0, n))
}

/// `Math.round(Math.min(255, Math.max(0, n)))`: half towards +∞.
pub fn byte(n: f64) -> f64 {
    js_round(js_min(255.0, js_max(0.0, n)))
}

/// ECMAScript's `Math.round`: the nearest integer, a half towards +∞.
pub fn js_round(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let f = x.floor();
    if x - f >= 0.5 {
        f + 1.0
    } else {
        f
    }
}

/// A six-digit hex colour (`#4F81BD`; a theme's and `srgbClr`'s form),
/// or None. (The viewer reads CSS colours from the page too; this side
/// reads only the file.)
pub fn parse_hex(hex: &str) -> Option<Rgba> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some(Rgba {
        r: f64::from((n >> 16) & 255),
        g: f64::from((n >> 8) & 255),
        b: f64::from(n & 255),
        a: 1.0,
    })
}

/// `#RRGGBB` of the rounded channels, for XML (`srgbClr val`).
pub fn hex(c: Rgba) -> String {
    format!(
        "{:02X}{:02X}{:02X}",
        byte(c.r) as u8,
        byte(c.g) as u8,
        byte(c.b) as u8
    )
}

pub fn mix(a: Rgba, b: Rgba, t: f64) -> Rgba {
    let k = clamp01(t);
    Rgba {
        r: a.r + (b.r - a.r) * k,
        g: a.g + (b.g - a.g) * k,
        b: a.b + (b.b - a.b) * k,
        a: a.a + (b.a - a.a) * k,
    }
}

/// RGB (0–255) → HSL (h in degrees, s and l 0–1).
pub fn to_hsl(c: Rgba) -> (f64, f64, f64) {
    let r = c.r / 255.0;
    let g = c.g / 255.0;
    let b = c.b / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

pub fn from_hsl(h: f64, s: f64, l: f64, a: f64) -> Rgba {
    let hh = (((h % 360.0) + 360.0) % 360.0) / 360.0;
    let ss = clamp01(s);
    let ll = clamp01(l);
    if ss == 0.0 {
        return Rgba {
            r: ll * 255.0,
            g: ll * 255.0,
            b: ll * 255.0,
            a,
        };
    }
    let q = if ll < 0.5 {
        ll * (1.0 + ss)
    } else {
        ll + ss - ll * ss
    };
    let p = 2.0 * ll - q;
    let f = |t: f64| {
        let u = if t < 0.0 {
            t + 1.0
        } else if t > 1.0 {
            t - 1.0
        } else {
            t
        };
        if u < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * u;
        }
        if u < 1.0 / 2.0 {
            return q;
        }
        if u < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - u) * 6.0;
        }
        p
    };
    Rgba {
        r: f(hh + 1.0 / 3.0) * 255.0,
        g: f(hh) * 255.0,
        b: f(hh - 1.0 / 3.0) * 255.0,
        a,
    }
}

/// An integer as the colour model reads one: an optional `-` and 1–10
/// ASCII digits.
fn num(v: Option<&str>) -> Option<f64> {
    let v = v?;
    let d = v.strip_prefix('-').unwrap_or(v);
    if d.is_empty() || d.len() > 10 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse::<i64>().ok().map(|n| n as f64)
}

/// An sRGB channel (0–255) as linear light (0–1).
fn to_linear(v: f64) -> f64 {
    let x = clamp01(v / 255.0);
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light (0–1) as an sRGB channel (0–255).
fn to_srgb(x: f64) -> f64 {
    let x = clamp01(x);
    (if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }) * 255.0
}

/// A change made to each channel in linear light (R33).
fn linearly(c: Rgba, f: impl Fn(f64) -> f64) -> Rgba {
    Rgba {
        r: to_srgb(f(to_linear(c.r))),
        g: to_srgb(f(to_linear(c.g))),
        b: to_srgb(f(to_linear(c.b))),
        a: c.a,
    }
}

/// The scheme names the colour map routes (`bg1` → `lt1`, …).
const MAPPED: &[&str] = &["bg1", "bg2", "tx1", "tx2"];

/// The colour `c` names, with its child transforms (ECMA-376 20.1.2.3: the
/// luminance, saturation and hue ones in HSL, tint and shade towards white
/// and black in linear light (R33), alpha), or None when it names something this can't resolve
/// (`phClr`, an unknown preset or system colour).
pub fn resolve(c: &Clr, palette: &Palette) -> Option<Rgba> {
    resolve_in(c, &palette.scheme, &palette.map)
}

/// `resolve` with the palette's two maps apart (no palette to build).
pub fn resolve_in(
    c: &Clr,
    scheme: &HashMap<String, String>,
    map: &HashMap<String, String>,
) -> Option<Rgba> {
    let at = |k: &str| c.attr(k);
    let base = match c.ty.as_str() {
        "srgbClr" => parse_hex(&format!("#{}", at("val").unwrap_or(""))),
        "schemeClr" => {
            let name = at("val").unwrap_or("");
            let mapped = if MAPPED.contains(&name) {
                map.get(name).map(String::as_str)
            } else {
                Some(name)
            };
            mapped.and_then(|m| scheme.get(m)).and_then(|hex| {
                parse_hex(&if hex.starts_with('#') {
                    hex.clone()
                } else {
                    format!("#{hex}")
                })
            })
        }
        "sysClr" => match at("lastClr") {
            Some(last) => parse_hex(&format!("#{last}")),
            None => parse_hex(match at("val").unwrap_or("") {
                "window" => "#ffffff",
                "windowText" => "#000000",
                _ => "",
            }),
        },
        "prstClr" => parse_hex(match at("val").unwrap_or("") {
            "black" => "#000000",
            "white" => "#ffffff",
            "red" => "#ff0000",
            "green" => "#008000",
            "blue" => "#0000ff",
            "yellow" => "#ffff00",
            _ => "",
        }),
        "hslClr" => {
            let (h, s, l) = (num(at("hue")), num(at("sat")), num(at("lum")));
            match (h, s, l) {
                (Some(h), Some(s), Some(l)) => {
                    Some(from_hsl(h / 60000.0, s / 100000.0, l / 100000.0, 1.0))
                }
                _ => None,
            }
        }
        "scrgbClr" => {
            let lin = |v: Option<&str>| {
                let n = num(v)?;
                let x = clamp01(n / 100000.0);
                Some(
                    (if x <= 0.0031308 {
                        12.92 * x
                    } else {
                        1.055 * x.powf(1.0 / 2.4) - 0.055
                    }) * 255.0,
                )
            };
            match (lin(at("r")), lin(at("g")), lin(at("b"))) {
                (Some(r), Some(g), Some(b)) => Some(Rgba { r, g, b, a: 1.0 }),
                _ => None,
            }
        }
        _ => None,
    }?;
    let mut out = base;
    for (name, val) in &c.mods {
        let Some(v) = num(val.as_deref()) else {
            continue;
        };
        let f = v / 100000.0;
        let (h, s, l) = to_hsl(out);
        out = match name.as_str() {
            "lumMod" => from_hsl(h, s, l * f, out.a),
            "lumOff" => from_hsl(h, s, l + f, out.a),
            "satMod" => from_hsl(h, s * f, l, out.a),
            "satOff" => from_hsl(h, s + f, l, out.a),
            "hueMod" => from_hsl(h * f, s, l, out.a),
            "hueOff" => from_hsl(h + v / 60000.0, s, l, out.a),
            // R33: tint and shade in linear light (PowerPoint's film of
            // flat accent fills; in sRGB they were up to 53 levels off).
            "tint" => linearly(out, |x| 1.0 - clamp01(f) * (1.0 - x)),
            "shade" => linearly(out, |x| clamp01(f) * x),
            "alpha" => Rgba {
                a: clamp01(f),
                ..out
            },
            "alphaMod" => Rgba {
                a: clamp01(out.a * f),
                ..out
            },
            "alphaOff" => Rgba {
                a: clamp01(out.a + f),
                ..out
            },
            _ => out,
        };
    }
    Some(out)
}

/// A `by` change on a colour: an `hsl` offset (`h` in 60000ths of a
/// degree, `s`, `l` in 100000ths) or an `rgb` one (100000ths of full
/// scale); None when `by` is neither.
pub fn apply_by(c: Rgba, by: &Clr) -> Option<Rgba> {
    let v = |k: &str| num(by.attr(k)).unwrap_or(0.0);
    match by.ty.as_str() {
        "hsl" => {
            let (h, s, l) = (v("h"), v("s"), v("l"));
            let x = to_hsl(c);
            Some(from_hsl(
                x.0 + h / 60000.0,
                x.1 + s / 100000.0,
                x.2 + l / 100000.0,
                c.a,
            ))
        }
        "rgb" => {
            let k = |name: &str| (v(name) / 100000.0) * 255.0;
            Some(Rgba {
                r: byte(c.r + k("r")),
                g: byte(c.g + k("g")),
                b: byte(c.b + k("b")),
                a: c.a,
            })
        }
        _ => None,
    }
}

/// The colour a held `to` really holds (R33's exception): an `a:schemeClr`
/// is the scheme colour alone, its child transforms not applied, on a
/// fill, a line and text alike (PowerPoint's film of the corpus `colours`
/// deck holds plain accent2 for accent2 with a tint, a shade or
/// lumMod/lumOff); any other colour keeps them (00A000 with a 50 % shade
/// holds 0,113,0).
pub fn held_to(to: &Clr) -> Cow<'_, Clr> {
    if to.ty == "schemeClr" && !to.mods.is_empty() {
        Cow::Owned(Clr {
            mods: Vec::new(),
            ..to.clone()
        })
    } else {
        Cow::Borrowed(to)
    }
}

/// The colour a held part shows over a drawn colour (None: no drawn
/// colour, a `to` then stands alone), or None when it can't be resolved.
pub fn held_color(drawn: Option<Rgba>, held: &HeldColor, palette: &Palette) -> Option<Rgba> {
    let mut c = match &held.to {
        None => drawn,
        Some(to) => resolve(&held_to(to), palette),
    }?;
    for by in &held.by {
        c = apply_by(c, by)?;
    }
    Some(c)
}

/// The summed `hsl` offsets of a held part's `by` changes (degrees, and
/// fractions of saturation and lightness), when there is no `to` and every
/// change is an `hsl` one: what a picture, which has no one colour, can be
/// shifted by.
pub fn picture_shift(held: &HeldColor) -> Option<(f64, f64, f64)> {
    if held.to.is_some() || held.by.is_empty() {
        return None;
    }
    let (mut h, mut s, mut l) = (0.0, 0.0, 0.0);
    for by in &held.by {
        if by.ty != "hsl" {
            return None;
        }
        h += num(by.attr("h")).unwrap_or(0.0) / 60000.0;
        s += num(by.attr("s")).unwrap_or(0.0) / 100000.0;
        l += num(by.attr("l")).unwrap_or(0.0) / 100000.0;
    }
    Some((h, s, l))
}

/// The colour model held to the vectors the viewer's TypeScript wrote
/// (`tests/fixtures/color/vectors.json`), every component compared as the
/// same IEEE double. Built into the tests, and into a probe build of the
/// component (`--features vector-probe`) so the check also runs inside the
/// WebAssembly build, whose `powf` is wasi-libc's.
#[cfg(any(test, feature = "vector-probe"))]
pub mod vectors {
    use super::*;
    use chimaera_plugin_api::serde_json::{self, Value};

    pub fn clr(v: &Value) -> Clr {
        Clr {
            ty: v["type"].as_str().unwrap().to_string(),
            attrs: v["attrs"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, x)| (k.clone(), x.as_str().unwrap().to_string()))
                .collect(),
            mods: v["mods"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    (
                        m["name"].as_str().unwrap().to_string(),
                        m["val"].as_str().map(str::to_string),
                    )
                })
                .collect(),
        }
    }

    pub fn palette(v: &Value) -> Palette {
        let map = |o: &Value| {
            o.as_object()
                .unwrap()
                .iter()
                .map(|(k, x)| (k.clone(), x.as_str().unwrap().to_string()))
                .collect()
        };
        Palette {
            scheme: map(&v["scheme"]),
            map: map(&v["map"]),
        }
    }

    /// A colour from the vectors: four components as the exact doubles
    /// the TypeScript computed (written as `f64::to_bits` hex, so nothing
    /// rounds on the way), or null.
    fn rgba(v: &Value) -> Option<Rgba> {
        let a = v.as_array()?;
        let f = |i: usize| f64::from_bits(u64::from_str_radix(a[i].as_str().unwrap(), 16).unwrap());
        Some(Rgba {
            r: f(0),
            g: f(1),
            b: f(2),
            a: f(3),
        })
    }

    fn bits(c: Option<Rgba>) -> Option<[u64; 4]> {
        c.map(|c| [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()])
    }

    /// Every vector compared; the count, or the first that differs.
    pub fn check(json: &str) -> Result<usize, String> {
        let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let same = |what: &str, got: Option<[u64; 4]>, want: Option<[u64; 4]>, c: &Value| {
            if got == want {
                Ok(())
            } else {
                Err(format!("{what} {c}: got {got:x?}, want {want:x?}"))
            }
        };
        let palettes: Vec<Palette> = v["palettes"]
            .as_array()
            .ok_or("no palettes")?
            .iter()
            .map(palette)
            .collect();
        let pal = |c: &Value| &palettes[c["palette"].as_u64().unwrap_or(0) as usize];
        let mut n = 0;
        for c in v["resolve"].as_array().ok_or("no resolve")? {
            same(
                "resolve",
                bits(resolve(&clr(&c["color"]), pal(c))),
                bits(rgba(&c["out"])),
                c,
            )?;
            n += 1;
        }
        for c in v["by"].as_array().ok_or("no by")? {
            let got = rgba(&c["in"]).and_then(|i| apply_by(i, &clr(&c["by"])));
            same("by", bits(got), bits(rgba(&c["out"])), c)?;
            n += 1;
        }
        for c in v["held"].as_array().ok_or("no held")? {
            let held = HeldColor {
                to: c["to"]
                    .as_object()
                    .map(|_| std::sync::Arc::new(clr(&c["to"]))),
                by: c["by"].as_array().map_or(Vec::new(), |a| {
                    a.iter().map(|x| std::sync::Arc::new(clr(x))).collect()
                }),
                ..HeldColor::default()
            };
            same(
                "held",
                bits(held_color(rgba(&c["drawn"]), &held, pal(c))),
                bits(rgba(&c["out"])),
                c,
            )?;
            n += 1;
        }
        for c in v["hsl"].as_array().ok_or("no hsl")? {
            let i = rgba(&c["in"]).ok_or("hsl in")?;
            let (h, s, l) = to_hsl(i);
            let want: Vec<u64> = c["hsl"]
                .as_array()
                .ok_or("hsl")?
                .iter()
                .map(|x| u64::from_str_radix(x.as_str().unwrap_or(""), 16).unwrap_or(0))
                .collect();
            if [h.to_bits(), s.to_bits(), l.to_bits()][..] != want[..] {
                return Err(format!("hsl {c}"));
            }
            same(
                "from_hsl",
                bits(Some(from_hsl(h, s, l, i.a))),
                bits(rgba(&c["back"])),
                c,
            )?;
            n += 1;
        }
        if Some(n as u64) != v["count"].as_u64() || v.get("css").is_some() {
            return Err(format!("{n} vectors, the file says {}", v["count"]));
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::vectors::clr;
    use super::*;
    use chimaera_plugin_api::serde_json::{self, Value};

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/color");

    /// R33: the contract's colour-modifier vectors (`colors.json`):
    /// accent1 with each transform, the model's sRGB to 3 decimals and
    /// PowerPoint's own film of the flat fill.
    #[test]
    fn the_contracts_modifier_vectors_match_the_model_and_powerpoints_film() {
        let v: Value = serde_json::from_slice(
            &std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/timing/colors.json"
            ))
            .unwrap(),
        )
        .unwrap();
        let scheme: HashMap<String, String> = v["palette"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, x)| (k.clone(), x.as_str().unwrap().to_string()))
            .collect();
        let vectors = v["vectors"].as_array().unwrap();
        assert!(vectors.len() >= 16);
        for t in vectors {
            let name = t["name"].as_str().unwrap();
            let got = resolve_in(&clr(&t["color"]), &scheme, &HashMap::new()).unwrap();
            let got = [got.r, got.g, got.b];
            for k in 0..3 {
                let want = t["rgb"][k].as_f64().unwrap();
                let film = t["film"][k].as_f64().unwrap();
                // `rgb` is written to 3 decimals: the model agrees to its
                // last digit; the film within 4 of 255, as the contract says.
                assert!(
                    (got[k] - want).abs() <= 0.0005 + 1e-9,
                    "{name} {k}: {got:?} vs {want}"
                );
                assert!(
                    (got[k] - film).abs() <= 4.0,
                    "{name} {k}: {got:?} vs film {film}"
                );
            }
        }
    }

    #[test]
    fn every_vector_the_typescript_wrote_comes_out_bit_for_bit() {
        let n = vectors::check(&std::fs::read_to_string(format!("{DIR}/vectors.json")).unwrap())
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(n > 3000, "{n}");
    }

    #[test]
    fn rounding_is_ecmascripts() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(byte(254.5), 255.0);
        assert_eq!(byte(-3.0), 0.0);
        assert_eq!(
            hex(Rgba {
                r: 79.5,
                g: 129.4,
                b: 189.0,
                a: 1.0
            }),
            "5081BD"
        );
    }
}

#[cfg(test)]
mod film_check {
    use super::*;

    /// PowerPoint's own movie export of `emphasis.pptx` slide 3 (frames
    /// measured by the viewer's maintainers; true colour ≈ film + 3): the
    /// darken, lighten, desaturate and complementary colour of the style
    /// gradient's first stop. Within 5 of each channel: a film is lossy.
    #[test]
    fn colour_shifts_land_where_powerpoints_film_does() {
        let mut p = Palette::default();
        p.scheme.insert("accent1".into(), "4F81BD".into());
        let c = |ty: &str, a: &[(&str, &str)], m: &[(&str, &str)]| Clr {
            ty: ty.into(),
            attrs: a
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            mods: m
                .iter()
                .map(|(k, v)| (k.to_string(), Some(v.to_string())))
                .collect(),
        };
        let base = resolve(
            &c(
                "schemeClr",
                &[("val", "accent1")],
                &[
                    ("tint", "100000"),
                    ("shade", "100000"),
                    ("satMod", "130000"),
                ],
            ),
            &p,
        )
        .unwrap();
        let near = |r: Rgba, film: [f64; 3]| {
            [r.r, r.g, r.b]
                .iter()
                .zip(film)
                .all(|(a, f)| (a - (f + 3.0)).abs() <= 5.0)
        };
        assert!(near(base, [64.0, 128.0, 204.0]), "{base:?}");
        for (h, s, l, film) in [
            ("0", "-12549", "-25098", [33.0, 66.0, 98.0]),
            ("0", "12549", "25098", [154.0, 192.0, 235.0]),
            ("0", "-70588", "0", [131.0, 131.0, 131.0]),
            ("7200000", "0", "0", [200.0, 60.0, 124.0]),
        ] {
            let r = apply_by(base, &c("hsl", &[("h", h), ("l", l), ("s", s)], &[])).unwrap();
            assert!(near(r, film), "{h} {s} {l}: {r:?}");
        }
    }

    /// R33's exception, against PowerPoint's film of the corpus `colours`
    /// deck (4.5 s, 9.5 s; the film reads about 3 low): a held accent2 with
    /// a tint, a shade, lumMod + lumOff or lumMod holds plain C0504D (film
    /// 189,77,74); 00A000 with a 50 % shade holds 0,113,0 (linear-light
    /// shade 0,116.6,0, within 4).
    #[test]
    fn a_held_theme_colour_drops_its_changes_and_an_srgb_one_keeps_them() {
        let mut p = Palette::default();
        p.scheme.insert("accent2".into(), "C0504D".into());
        let c = |ty: &str, v: &str, m: &[(&str, &str)]| Clr {
            ty: ty.into(),
            attrs: vec![("val".into(), v.into())],
            mods: m
                .iter()
                .map(|(k, v)| (k.to_string(), Some(v.to_string())))
                .collect(),
        };
        let held = |to: Clr, drawn: Option<Rgba>| {
            let h = HeldColor {
                to: Some(std::sync::Arc::new(to)),
                ..HeldColor::default()
            };
            held_color(drawn, &h, &p).unwrap()
        };
        let near = |r: Rgba, film: [f64; 3], tol: f64| {
            [r.r, r.g, r.b]
                .iter()
                .zip(film)
                .all(|(a, f)| (a - f).abs() <= tol)
        };
        let white = Some(Rgba {
            r: 255.0,
            g: 255.0,
            b: 255.0,
            a: 1.0,
        });
        for m in [
            &[("tint", "40000")][..],
            &[("shade", "50000")],
            &[("lumMod", "60000"), ("lumOff", "40000")],
            &[("lumMod", "75000")],
        ] {
            let r = held(c("schemeClr", "accent2", m), white);
            assert_eq!(hex(r), "C0504D", "{m:?}");
            assert!(
                near(r, [189.0 + 3.0, 77.0 + 3.0, 74.0 + 3.0], 3.0),
                "{m:?}: {r:?}"
            );
            // Resolved on its own (not held), the transforms still apply.
            assert_ne!(
                hex(resolve(&c("schemeClr", "accent2", m), &p).unwrap()),
                "C0504D"
            );
        }
        let r = held(c("srgbClr", "00A000", &[("shade", "50000")]), white);
        assert!(near(r, [0.0, 116.35, 0.0], 0.01), "{r:?}");
        assert!(near(r, [0.0, 113.0, 0.0], 4.0), "{r:?}");
        assert!(matches!(
            held_to(&c("srgbClr", "00A000", &[("shade", "50000")])),
            Cow::Borrowed(_)
        ));
    }
}
