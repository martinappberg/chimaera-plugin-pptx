//! Colour arithmetic for held emphasis colours (the timing contract's
//! R29), the same model as Chimaera's viewer (`pptxColor.ts`): a colour
//! PowerPoint wrote (`schemeClr`, `srgbClr`, … with its child transforms)
//! resolved against the slide's theme, an `hsl`/`rgb` offset (`by`) applied
//! to a drawn colour, and the CSS colours both sides read and write.
//!
//! Every function computes in IEEE doubles in the TypeScript's order of
//! operations, so both give the same numbers: `tests/fixtures/color/`
//! holds vectors the TypeScript functions wrote, and the tests compare
//! every component exactly (bit for bit) — no tolerance. Rounding happens
//! only where the TypeScript rounds: `byte` (`Math.round` of a clamped
//! 0–255 value, half towards +∞) in `parse_css`, `apply_by`'s `rgb` branch
//! and `to_css`; alpha in `to_css` to 3 decimals.

use std::collections::HashMap;

use crate::timing::{js_number, js_ws, Clr, HeldColor};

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

fn hex_val(s: &str) -> Option<u32> {
    if s.bytes().all(|b| b.is_ascii_hexdigit()) {
        u32::from_str_radix(s, 16).ok()
    } else {
        None
    }
}

/// `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb()`/`rgba()`; None otherwise.
pub fn parse_css(css: &str) -> Option<Rgba> {
    let s = crate::timing::js_trim(css).to_lowercase();
    if let Some(h) = s.strip_prefix('#') {
        if h.len() == 3 && h.is_ascii() {
            let d: Vec<f64> = h
                .chars()
                .map(|c| hex_val(&format!("{c}{c}")).map(f64::from))
                .collect::<Option<_>>()?;
            return Some(Rgba {
                r: d[0],
                g: d[1],
                b: d[2],
                a: 1.0,
            });
        }
        if (h.len() == 6 || h.len() == 8) && h.is_ascii() {
            let n = hex_val(&h[..6])?;
            let a = if h.len() == 8 {
                f64::from(hex_val(&h[6..])?) / 255.0
            } else {
                1.0
            };
            return Some(Rgba {
                r: f64::from((n >> 16) & 255),
                g: f64::from((n >> 8) & 255),
                b: f64::from(n & 255),
                a,
            });
        }
        return None;
    }
    parse_rgb_fn(&s)
}

/// `rgb(r, g, b)` / `rgba(r g b / a%)`, as the TypeScript's pattern
/// (`^rgba?\(\s*([0-9.]+)[\s,]+([0-9.]+)[\s,]+([0-9.]+)(?:\s*[,/]\s*([0-9.]+)(%?))?\s*\)$`)
/// reads it; its classes are disjoint, so reading greedily is the match.
fn parse_rgb_fn(s: &str) -> Option<Rgba> {
    let ws = |c: char| js_ws(c);
    let num_ch = |c: char| c.is_ascii_digit() || c == '.';
    let body = s.strip_prefix("rgba(").or_else(|| s.strip_prefix("rgb("))?;
    let take = |t: &str, f: &dyn Fn(char) -> bool| -> usize {
        t.char_indices()
            .find(|(_, c)| !f(*c))
            .map_or(t.len(), |(i, _)| i)
    };
    let mut rest = body;
    rest = &rest[take(rest, &ws)..];
    let mut nums = Vec::new();
    for i in 0..3 {
        let n = take(rest, &num_ch);
        if n == 0 {
            return None;
        }
        // `Number("1.2.3")` is NaN, which fails the finite check below.
        nums.push(js_number(&rest[..n]).unwrap_or(f64::NAN));
        rest = &rest[n..];
        if i < 2 {
            let sep = take(rest, &|c| ws(c) || c == ',');
            if sep == 0 {
                return None;
            }
            rest = &rest[sep..];
        }
    }
    let mut alpha: Option<f64> = None;
    let after = &rest[take(rest, &ws)..];
    if let Some(r) = after.strip_prefix([',', '/']) {
        let r = &r[take(r, &ws)..];
        let n = take(r, &num_ch);
        if n == 0 {
            return None;
        }
        let v = js_number(&r[..n]).unwrap_or(f64::NAN);
        let r = &r[n..];
        let (v, r) = match r.strip_prefix('%') {
            Some(r) => (v / 100.0, r),
            None => (v, r),
        };
        alpha = Some(v);
        rest = r;
    }
    let rest = &rest[take(rest, &ws)..];
    if rest != ")" {
        return None;
    }
    let c = Rgba {
        r: nums[0],
        g: nums[1],
        b: nums[2],
        a: clamp01(alpha.unwrap_or(1.0)),
    };
    if !(c.r.is_finite() && c.g.is_finite() && c.b.is_finite()) {
        return None;
    }
    Some(Rgba {
        r: byte(c.r),
        g: byte(c.g),
        b: byte(c.b),
        a: c.a,
    })
}

pub fn to_css(c: Rgba) -> String {
    let (r, g, b) = (byte(c.r), byte(c.g), byte(c.b));
    if c.a >= 1.0 {
        format!("rgb({r}, {g}, {b})")
    } else {
        let a = js_round(c.a * 1000.0) / 1000.0;
        format!("rgba({r}, {g}, {b}, {})", crate::timing::js_number_text(a))
    }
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

/// The scheme names the colour map routes (`bg1` → `lt1`, …).
const MAPPED: &[&str] = &["bg1", "bg2", "tx1", "tx2"];

/// The colour `c` names, with its child transforms (ECMA-376 20.1.2.3: the
/// luminance, saturation and hue ones in HSL, tint and shade towards white
/// and black, alpha), or None when it names something this can't resolve
/// (`phClr`, an unknown preset or system colour).
pub fn resolve(c: &Clr, palette: &Palette) -> Option<Rgba> {
    let at = |k: &str| c.attr(k);
    let base = match c.ty.as_str() {
        "srgbClr" => parse_css(&format!("#{}", at("val").unwrap_or(""))),
        "schemeClr" => {
            let name = at("val").unwrap_or("");
            let mapped = if MAPPED.contains(&name) {
                palette.map.get(name).map(String::as_str)
            } else {
                Some(name)
            };
            mapped.and_then(|m| palette.scheme.get(m)).and_then(|hex| {
                parse_css(&if hex.starts_with('#') {
                    hex.clone()
                } else {
                    format!("#{hex}")
                })
            })
        }
        "sysClr" => match at("lastClr") {
            Some(last) => parse_css(&format!("#{last}")),
            None => parse_css(match at("val").unwrap_or("") {
                "window" => "#ffffff",
                "windowText" => "#000000",
                _ => "",
            }),
        },
        "prstClr" => parse_css(match at("val").unwrap_or("") {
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
            "tint" => mix(
                Rgba {
                    r: 255.0,
                    g: 255.0,
                    b: 255.0,
                    a: out.a,
                },
                out,
                f,
            ),
            "shade" => mix(
                Rgba {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: out.a,
                },
                out,
                f,
            ),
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

/// The colour a held part shows over a drawn colour (None: no drawn
/// colour, a `to` then stands alone), or None when it can't be resolved.
pub fn held_color(drawn: Option<Rgba>, held: &HeldColor, palette: &Palette) -> Option<Rgba> {
    let mut c = match &held.to {
        None => drawn,
        Some(to) => resolve(to, palette),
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

#[cfg(test)]
mod tests {
    use super::*;
    use chimaera_plugin_api::serde_json::{self, Value};

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/color");

    fn clr(v: &Value) -> Clr {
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

    fn palette(v: &Value) -> Palette {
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

    #[test]
    fn every_vector_the_typescript_wrote_comes_out_bit_for_bit() {
        let v: Value =
            serde_json::from_slice(&std::fs::read(format!("{DIR}/vectors.json")).unwrap()).unwrap();
        let palettes: Vec<Palette> = v["palettes"]
            .as_array()
            .unwrap()
            .iter()
            .map(palette)
            .collect();
        let mut n = 0;
        for c in v["resolve"].as_array().unwrap() {
            let got = resolve(
                &clr(&c["color"]),
                &palettes[c["palette"].as_u64().unwrap() as usize],
            );
            assert_eq!(bits(got), bits(rgba(&c["out"])), "resolve {c}");
            n += 1;
        }
        for c in v["by"].as_array().unwrap() {
            let got = apply_by(rgba(&c["in"]).unwrap(), &clr(&c["by"]));
            assert_eq!(bits(got), bits(rgba(&c["out"])), "by {c}");
            n += 1;
        }
        for c in v["held"].as_array().unwrap() {
            let held = HeldColor {
                to: c["to"]
                    .as_object()
                    .map(|_| std::sync::Arc::new(clr(&c["to"]))),
                by: c["by"].as_array().map_or(Vec::new(), |a| {
                    a.iter().map(|x| std::sync::Arc::new(clr(x))).collect()
                }),
                ..HeldColor::default()
            };
            let got = held_color(
                rgba(&c["drawn"]),
                &held,
                &palettes[c["palette"].as_u64().unwrap() as usize],
            );
            assert_eq!(bits(got), bits(rgba(&c["out"])), "held {c}");
            n += 1;
        }
        for c in v["css"].as_array().unwrap() {
            let got = parse_css(c["in"].as_str().unwrap());
            assert_eq!(bits(got), bits(rgba(&c["out"])), "css {c}");
            if let Some(css) = c["back"].as_str() {
                assert_eq!(to_css(got.unwrap()), css, "to_css {c}");
            }
            n += 1;
        }
        for c in v["hsl"].as_array().unwrap() {
            let i = rgba(&c["in"]).unwrap();
            let (h, s, l) = to_hsl(i);
            let want: Vec<u64> = c["hsl"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| u64::from_str_radix(x.as_str().unwrap(), 16).unwrap())
                .collect();
            assert_eq!([h.to_bits(), s.to_bits(), l.to_bits()], want[..], "hsl {c}");
            let back = from_hsl(h, s, l, i.a);
            assert_eq!(bits(Some(back)), bits(rgba(&c["back"])), "from_hsl {c}");
            n += 1;
        }
        assert_eq!(n, v["count"].as_u64().unwrap() as usize);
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
}
