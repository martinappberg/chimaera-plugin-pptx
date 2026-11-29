//! Paints as DrawingML: solid colours (sRGB or a theme colour), linear and
//! radial gradients mapped onto a shape's box, and lines. PowerPoint blends
//! gradient stops in linear light where SVG blends in sRGB, so in-between
//! stops are written until PowerPoint's ramp follows SVG's.

use crate::ctx::Ctx;
use crate::geom::{BBox, Mat};

/// `currentColor` is resolved by the parser before the converter sees a
/// paint, so the root is given this colour first and every paint equal to
/// it is known to have been `currentColor`.
pub(crate) const SENTINEL: [u8; 3] = [1, 2, 3];
pub(crate) const SENTINEL_CSS: &str = "#010203";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ink {
    Rgb([u8; 3]),
    Scheme(String),
}

/// The box PowerPoint lays a gradient over: a shape's own unrotated box.
/// `to_box` maps the slide into it, its corner at the origin.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GBox {
    pub to_box: Mat,
    pub w: f64,
    pub h: f64,
}

impl GBox {
    pub fn of(b: &BBox) -> GBox {
        GBox {
            to_box: Mat::translate(-b.x0, -b.y0),
            w: b.w(),
            h: b.h(),
        }
    }

    /// A box of `w` × `h` centred at `c` and turned by `rot` radians.
    pub fn turned(c: [f64; 2], w: f64, h: f64, rot: f64) -> GBox {
        let (cr, sr) = ((-rot).cos(), (-rot).sin());
        let turn = Mat([cr, sr, -sr, cr, w / 2.0, h / 2.0]);
        GBox {
            to_box: turn.mul(&Mat::translate(-c[0], -c[1])),
            w,
            h,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stop {
    pub pos: f64,
    pub ink: Ink,
    pub alpha: f64,
}

/// A whole number for an attribute, clamped to what DrawingML reads.
pub(crate) fn int(v: f64, lo: i64, hi: i64) -> i64 {
    if !v.is_finite() {
        return lo.max(0).min(hi);
    }
    (v.round() as i64).clamp(lo, hi)
}

fn srgb_to_linear(v: f64) -> f64 {
    let v = v / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    255.0
        * if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
}

fn mix(c0: [u8; 3], c1: [u8; 3], f: f64) -> [u8; 3] {
    let mut out = [0u8; 3];
    for i in 0..3 {
        let v = f64::from(c0[i]) * (1.0 - f) + f64::from(c1[i]) * f;
        out[i] = v.round().clamp(0.0, 255.0) as u8;
    }
    out
}

fn mix_ink(a: &Ink, b: &Ink, f: f64) -> Ink {
    match (a, b) {
        (Ink::Rgb(x), Ink::Rgb(y)) => Ink::Rgb(mix(*x, *y, f)),
        // A theme colour has no fixed value to blend: the nearer end is used.
        _ if f < 0.5 => a.clone(),
        _ => b.clone(),
    }
}

/// The worst per-channel difference (levels) between SVG's sRGB ramp from
/// c0 to c1 and PowerPoint's linear-light blend between n + 1 stops written
/// along it at the sRGB colours.
fn blend_error(c0: &Ink, c1: &Ink, n: usize) -> f64 {
    let (Ink::Rgb(c0), Ink::Rgb(c1)) = (c0, c1) else {
        return 0.0;
    };
    let ws: Vec<[u8; 3]> = (0..=n)
        .map(|k| mix(*c0, *c1, k as f64 / n as f64))
        .collect();
    let mut worst: f64 = 0.0;
    for k in 0..n {
        for u in [0.25, 0.5, 0.75] {
            let f = (k as f64 + u) / n as f64;
            for i in 0..3 {
                let want = f64::from(c0[i]) * (1.0 - f) + f64::from(c1[i]) * f;
                let (a, b) = (f64::from(ws[k][i]), f64::from(ws[k + 1][i]));
                let got = linear_to_srgb(srgb_to_linear(a) * (1.0 - u) + srgb_to_linear(b) * u);
                worst = worst.max((got - want).abs());
            }
        }
    }
    worst
}

const BLEND_TOL: f64 = 2.0;
const BLEND_VISIBLE: f64 = 8.0;
const BLEND_PAIR_CAP: usize = 16;
const STOPS_MAX: usize = 100;

/// Stops added between neighbours of different colours until PowerPoint's
/// blend is within `BLEND_TOL` of SVG's, the stop budget going to the worst
/// pair first. Returns the stops, how many were added, the worst residual.
fn srgb_stops(stops: Vec<Stop>) -> (Vec<Stop>, usize, f64) {
    if stops.len() < 2 {
        return (stops, 0, 0.0);
    }
    let pairs = stops.len() - 1;
    let mut need = vec![1usize; pairs];
    let mut err: Vec<f64> = (0..pairs)
        .map(|i| {
            let (a, b) = (&stops[i], &stops[i + 1]);
            if b.pos > a.pos && a.ink != b.ink {
                blend_error(&a.ink, &b.ink, 1)
            } else {
                0.0
            }
        })
        .collect();
    let mut budget = STOPS_MAX.saturating_sub(stops.len());
    while budget > 0 {
        let open = (0..pairs)
            .filter(|&j| err[j] > BLEND_TOL && need[j] < BLEND_PAIR_CAP)
            .max_by(|&a, &b| err[a].total_cmp(&err[b]));
        let Some(i) = open else { break };
        need[i] += 1;
        err[i] = blend_error(&stops[i].ink, &stops[i + 1].ink, need[i]);
        budget -= 1;
    }
    let before = stops.len();
    let mut out = Vec::with_capacity(before + need.iter().sum::<usize>());
    out.push(stops[0].clone());
    for i in 0..pairs {
        let (a, b) = (&stops[i], &stops[i + 1]);
        for k in 1..need[i] {
            let f = k as f64 / need[i] as f64;
            out.push(Stop {
                pos: a.pos + (b.pos - a.pos) * f,
                ink: mix_ink(&a.ink, &b.ink, f),
                alpha: a.alpha + (b.alpha - a.alpha) * f,
            });
        }
        out.push(b.clone());
    }
    let added = out.len() - before;
    (out, added, err.iter().copied().fold(0.0, f64::max))
}

fn chans(s: &Stop) -> Option<[f64; 4]> {
    match &s.ink {
        Ink::Rgb(c) => Some([
            f64::from(c[0]) / 255.0,
            f64::from(c[1]) / 255.0,
            f64::from(c[2]) / 255.0,
            s.alpha,
        ]),
        Ink::Scheme(_) => None,
    }
}

/// Drop the stops whose colour lies on the straight line between the stops
/// kept on either side: a sampled gradient needs few of them.
fn thin_stops(stops: Vec<Stop>) -> Vec<Stop> {
    let tol = 1.0 / 255.0;
    if stops.len() < 3 {
        return stops;
    }
    let mut out = vec![stops[0].clone()];
    let mut i = 1;
    while i < stops.len() - 1 {
        let mut j = i + 1;
        while j < stops.len() {
            let (a, b) = (out.last().expect("one kept"), &stops[j]);
            let (Some(ca), Some(cb)) = (chans(a), chans(b)) else {
                break;
            };
            let mut ok = b.pos > a.pos;
            if ok {
                for m in &stops[i..j] {
                    let f = (m.pos - a.pos) / (b.pos - a.pos);
                    let Some(cm) = chans(m) else {
                        ok = false;
                        break;
                    };
                    if (0..4).any(|k| (ca[k] + (cb[k] - ca[k]) * f - cm[k]).abs() > tol) {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                break;
            }
            j += 1;
        }
        out.push(stops[j - 1].clone());
        i = j;
    }
    if out.last() != stops.last() {
        out.push(stops[stops.len() - 1].clone());
    }
    out
}

fn color_at(stops: &[Stop], t: f64) -> (Ink, f64) {
    let first = &stops[0];
    if t <= first.pos {
        return (first.ink.clone(), first.alpha);
    }
    for w in stops.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if t <= b.pos {
            if b.pos <= a.pos {
                return (b.ink.clone(), b.alpha);
            }
            let f = (t - a.pos) / (b.pos - a.pos);
            return (
                mix_ink(&a.ink, &b.ink, f),
                a.alpha + (b.alpha - a.alpha) * f,
            );
        }
    }
    let last = &stops[stops.len() - 1];
    (last.ink.clone(), last.alpha)
}

#[derive(Clone, Copy, PartialEq)]
enum Spread {
    Pad,
    Reflect,
    Repeat,
}

impl Ctx<'_> {
    /// The ink of a resolved colour: a theme colour when the caller named
    /// one and this was `currentColor` (or the icon's single colour).
    pub(crate) fn ink(&mut self, c: usvg::Color) -> Ink {
        let rgb = [c.red, c.green, c.blue];
        let themed = rgb == SENTINEL || self.single == Some(rgb);
        match (&self.opt.tint, themed) {
            (Some(crate::Tint::Scheme(s)), true) => Ink::Scheme(s.clone()),
            (Some(crate::Tint::Rgb(c)), true) => Ink::Rgb(*c),
            // `currentColor` with nothing set is black, as the SVG default.
            _ if rgb == SENTINEL => Ink::Rgb([0, 0, 0]),
            _ => Ink::Rgb(rgb),
        }
    }

    pub(crate) fn solid(&mut self, ink: &Ink, alpha: f64) -> String {
        let a = &self.opt.a;
        let alpha_el = if alpha < 0.999 {
            format!("<{a}alpha val=\"{}\"/>", int(alpha * 100_000.0, 0, 100_000))
        } else {
            String::new()
        };
        match ink {
            Ink::Scheme(s) => {
                self.rep.stat("paints written as theme colours");
                if alpha_el.is_empty() {
                    format!("<{a}schemeClr val=\"{s}\"/>")
                } else {
                    format!("<{a}schemeClr val=\"{s}\">{alpha_el}</{a}schemeClr>")
                }
            }
            Ink::Rgb(c) => {
                let hex = format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
                if alpha_el.is_empty() {
                    format!("<{a}srgbClr val=\"{hex}\"/>")
                } else {
                    format!("<{a}srgbClr val=\"{hex}\">{alpha_el}</{a}srgbClr>")
                }
            }
        }
    }

    pub(crate) fn solid_fill(&mut self, ink: &Ink, alpha: f64) -> String {
        let a = self.opt.a.clone();
        format!("<{a}solidFill>{}</{a}solidFill>", self.solid(ink, alpha))
    }

    fn stops_of(&mut self, base: &usvg::BaseGradient) -> Vec<Stop> {
        base.stops()
            .iter()
            .map(|s| Stop {
                pos: f64::from(s.offset().get()),
                ink: self.ink(s.color()),
                alpha: f64::from(s.opacity().get()),
            })
            .collect()
    }

    /// PowerPoint stops for the part t0..t1 of the gradient line. None when
    /// reflect or repeat would need more stops than is reasonable.
    fn spread_stops(
        &mut self,
        stops: &[Stop],
        t0: f64,
        t1: f64,
        spread: Spread,
        alpha_mul: f64,
    ) -> Option<String> {
        let span = t1 - t0;
        if spread != Spread::Pad && span > 40.0 {
            return None;
        }
        let at = |t: f64| -> (Ink, f64) {
            let t = match spread {
                Spread::Repeat => t - t.floor(),
                Spread::Reflect => {
                    let u = t.rem_euclid(2.0);
                    if u <= 1.0 {
                        u
                    } else {
                        2.0 - u
                    }
                }
                Spread::Pad => t,
            };
            color_at(stops, t)
        };
        let mut marks: Vec<f64> = vec![t0, t1];
        if spread == Spread::Pad {
            marks.extend(stops.iter().map(|s| s.pos));
        } else {
            let (k0, k1) = (t0.floor() as i64 - 1, t1.ceil() as i64 + 1);
            for k in k0..k1 {
                for s in stops {
                    let o = if spread == Spread::Reflect && k.rem_euclid(2) == 1 {
                        1.0 - s.pos
                    } else {
                        s.pos
                    };
                    marks.push(k as f64 + o);
                }
                marks.push(k as f64);
            }
        }
        marks.retain(|m| *m >= t0 && *m <= t1);
        marks.sort_by(f64::total_cmp);
        marks.dedup();
        let eps = 1e-9 * 1f64.max(t0.abs()).max(t1.abs());
        let mut out: Vec<Stop> = Vec::new();
        for m in marks {
            let pos = (m - t0) / span;
            let sides: Vec<(Ink, f64)> = if spread == Spread::Pad {
                // A hard stop (two stops at one offset) is two stops at one place.
                let same: Vec<&Stop> = stops.iter().filter(|s| (s.pos - m).abs() <= eps).collect();
                if same.len() > 1 {
                    vec![
                        (same[0].ink.clone(), same[0].alpha),
                        (same[same.len() - 1].ink.clone(), same[same.len() - 1].alpha),
                    ]
                } else {
                    vec![at(m)]
                }
            } else {
                vec![
                    if m > t0 { at(m - eps) } else { at(m) },
                    if m < t1 { at(m + eps) } else { at(m) },
                ]
            };
            for (ink, alpha) in sides {
                let item = Stop { pos, ink, alpha };
                if out.last() != Some(&item) {
                    out.push(item);
                }
            }
        }
        if out.len() > STOPS_MAX {
            out = thin_stops(out);
        }
        if out.len() > STOPS_MAX {
            if spread != Spread::Pad {
                return None;
            }
            self.rep
                .approx("gradient with more than 100 stops: sampled at 100");
            out = (0..STOPS_MAX)
                .map(|k| {
                    let f = k as f64 / (STOPS_MAX - 1) as f64;
                    let (ink, alpha) = at(t0 + span * f);
                    Stop { pos: f, ink, alpha }
                })
                .collect();
        }
        let (out, added, residual) = srgb_stops(out);
        if added > 0 {
            self.rep
                .stat("gradients given in-between stops for sRGB blending");
        }
        if residual > BLEND_VISIBLE {
            self.rep
                .approx("gradient blend: stop limit reached, colours between stops off by more than 8 levels");
        }
        let a = self.opt.a.clone();
        let mut xml = String::new();
        for s in &out {
            let c = self.solid(&s.ink, s.alpha * alpha_mul);
            xml.push_str(&format!(
                "<{a}gs pos=\"{}\">{c}</{a}gs>",
                int(s.pos * 100_000.0, 0, 100_000)
            ));
        }
        Some(xml)
    }

    fn spread_or_pad(
        &mut self,
        stops: &[Stop],
        t0: f64,
        t1: f64,
        spread: Spread,
        alpha_mul: f64,
    ) -> String {
        if let Some(x) = self.spread_stops(stops, t0, t1, spread, alpha_mul) {
            return x;
        }
        let name = if spread == Spread::Reflect {
            "reflect"
        } else {
            "repeat"
        };
        self.rep.warn(&format!(
            "gradient spreadMethod {name} with too many repeats: drawn as pad"
        ));
        self.spread_stops(stops, t0, t1, Spread::Pad, alpha_mul)
            .unwrap_or_default()
    }

    /// A fill element for a paint on a shape whose box (slide EMU) is
    /// `bbox`; `to_slide` maps the paint's user space to the slide.
    pub(crate) fn fill_xml(
        &mut self,
        paint: &usvg::Paint,
        alpha_mul: f64,
        to_slide: &Mat,
        bbox: &BBox,
    ) -> String {
        self.fill_in(paint, alpha_mul, to_slide, &GBox::of(bbox))
    }

    /// A fill element for a paint on a shape whose own box is `g`;
    /// `to_slide` maps the paint's user space to the slide.
    pub(crate) fn fill_in(
        &mut self,
        paint: &usvg::Paint,
        alpha_mul: f64,
        to_slide: &Mat,
        g: &GBox,
    ) -> String {
        let a = self.opt.a.clone();
        let none = format!("<{a}noFill/>");
        match paint {
            usvg::Paint::Color(c) => {
                let ink = self.ink(*c);
                self.solid_fill(&ink, alpha_mul)
            }
            usvg::Paint::Pattern(p) => {
                self.rep.approx("pattern fill: solid fallback");
                match first_colour(p.root()) {
                    Some(c) => {
                        let ink = self.ink(c);
                        self.solid_fill(&ink, alpha_mul)
                    }
                    None => none,
                }
            }
            usvg::Paint::LinearGradient(lg) => {
                let stops = self.stops_of(lg);
                self.gradient(&stops, lg, Shape::Linear(lg), alpha_mul, to_slide, g)
                    .unwrap_or(none)
            }
            usvg::Paint::RadialGradient(rg) => {
                let stops = self.stops_of(rg);
                self.gradient(&stops, rg, Shape::Radial(rg), alpha_mul, to_slide, g)
                    .unwrap_or(none)
            }
        }
    }

    fn gradient(
        &mut self,
        stops: &[Stop],
        base: &usvg::BaseGradient,
        shape: Shape,
        alpha_mul: f64,
        to_slide: &Mat,
        g: &GBox,
    ) -> Option<String> {
        let a = self.opt.a.clone();
        if stops.is_empty() {
            return None;
        }
        let last = stops[stops.len() - 1].clone();
        if stops.len() == 1 {
            return Some(self.solid_fill(&last.ink, last.alpha * alpha_mul));
        }
        let spread = match base.spread_method() {
            usvg::SpreadMethod::Pad => Spread::Pad,
            usvg::SpreadMethod::Reflect => Spread::Reflect,
            usvg::SpreadMethod::Repeat => Spread::Repeat,
        };
        let (bw, bh) = (g.w.max(1.0), g.h.max(1.0));
        // gradient space -> user space -> slide -> the shape's box, from its corner
        let m = g.to_box.mul(to_slide).mul(&Mat::from(base.transform()));
        let Some(inv) = m.inv() else {
            return Some(self.solid_fill(&last.ink, last.alpha * alpha_mul));
        };
        if !base.transform().is_identity() {
            self.rep.stat("gradient transforms applied");
        }
        match shape {
            Shape::Linear(g) => {
                let (x1, y1) = (f64::from(g.x1()), f64::from(g.y1()));
                let (dx, dy) = (f64::from(g.x2()) - x1, f64::from(g.y2()) - y1);
                let dd = dx * dx + dy * dy;
                if dd < 1e-18 {
                    return Some(self.solid_fill(&last.ink, last.alpha * alpha_mul));
                }
                // t(q) = ((M⁻¹ q − p1) · d) / |d|² on the box; its gradient
                // is the direction PowerPoint needs.
                let i = &inv.0;
                let (nx, ny) = ((i[0] * dx + i[1] * dy) / dd, (i[2] * dx + i[3] * dy) / dd);
                let mut tmin = f64::INFINITY;
                let mut tmax = f64::NEG_INFINITY;
                for (qx, qy) in [(0.0, 0.0), (bw, 0.0), (0.0, bh), (bw, bh)] {
                    let p = inv.apply(qx, qy);
                    let t = ((p[0] - x1) * dx + (p[1] - y1) * dy) / dd;
                    tmin = tmin.min(t);
                    tmax = tmax.max(t);
                }
                if !(tmin.is_finite() && tmax.is_finite())
                    || tmax - tmin < 1e-9
                    || nx.hypot(ny) == 0.0
                {
                    let (ink, alpha) = color_at(stops, tmin.clamp(0.0, 1.0));
                    return Some(self.solid_fill(&ink, alpha * alpha_mul));
                }
                let gs = self.spread_or_pad(stops, tmin, tmax, spread, alpha_mul);
                let angle = ny.atan2(nx).to_degrees().rem_euclid(360.0);
                let ang = int(angle * 60_000.0, 0, 21_600_000) % 21_600_000;
                Some(format!(
                    "<{a}gradFill rotWithShape=\"1\"><{a}gsLst>{gs}</{a}gsLst><{a}lin ang=\"{ang}\" scaled=\"0\"/></{a}gradFill>"
                ))
            }
            Shape::Radial(g) => {
                let (cx, cy, r) = (f64::from(g.cx()), f64::from(g.cy()), f64::from(g.r().get()));
                let (fx, fy) = (f64::from(g.fx()), f64::from(g.fy()));
                if r <= 0.0 {
                    return Some(self.solid_fill(&last.ink, last.alpha * alpha_mul));
                }
                // PowerPoint and LibreOffice both draw a `circle` gradient as
                // a true circle on the slide, whatever the box's shape: it
                // grows from the focus and reaches 100 % at the box corner
                // farthest from it (measured in real PowerPoint and in
                // LibreOffice with svgr-gradprobe.pptx). So everything here
                // is in the box's own units, and an SVG gradient that is an
                // ellipse on the slide has no form in either.
                let c = m.apply(cx, cy);
                let f = m.apply(fx, fy);
                let (a0, b0, c0, d0) = (m.0[0] * r, m.0[1] * r, m.0[2] * r, m.0[3] * r);
                let p_ = (a0 * a0 + b0 * b0 + c0 * c0 + d0 * d0) / 2.0;
                let q_ = (p_ * p_ - (a0 * d0 - b0 * c0).powi(2)).max(0.0).sqrt();
                let (s1, s2) = ((p_ + q_).sqrt(), (p_ - q_).max(0.0).sqrt());
                let rho = (s1 * s2).sqrt();
                if rho.is_nan() || rho <= 0.0 || !rho.is_finite() {
                    return Some(self.solid_fill(&last.ink, last.alpha * alpha_mul));
                }
                if s1 > 1.02 * s2 {
                    self.rep
                        .approx("radial gradient: an ellipse on the slide, drawn as a circle of the same area");
                }
                if (f[0] - c[0]).hypot(f[1] - c[1]) > 0.02 * rho {
                    self.rep.approx(
                        "radial gradient: focal point away from the centre, drawn from the focus",
                    );
                }
                if g.fr().get() > 0.0 {
                    self.rep.approx("radial gradient: focal radius ignored");
                }
                let pt = [f[0].clamp(0.0, bw), f[1].clamp(0.0, bh)];
                if (pt[0] - f[0]).hypot(pt[1] - f[1]) > 0.002 * rho.max(1.0) {
                    self.rep
                        .approx("radial gradient: centre outside the shape, moved to its edge");
                }
                let far = [(0.0, 0.0), (bw, 0.0), (0.0, bh), (bw, bh)]
                    .iter()
                    .map(|(x, y)| (pt[0] - x).hypot(pt[1] - y))
                    .fold(0.0, f64::max);
                let gs = self.spread_or_pad(stops, 0.0, far / rho, spread, alpha_mul);
                let (l, t) = (
                    int(pt[0] / bw * 100_000.0, 0, 100_000),
                    int(pt[1] / bh * 100_000.0, 0, 100_000),
                );
                Some(format!(
                    "<{a}gradFill rotWithShape=\"1\"><{a}gsLst>{gs}</{a}gsLst><{a}path path=\"circle\"><{a}fillToRect l=\"{l}\" t=\"{t}\" r=\"{}\" b=\"{}\"/></{a}path></{a}gradFill>",
                    100_000 - l,
                    100_000 - t
                ))
            }
        }
    }

    /// The colour half way along a gradient, for text, which PowerPoint
    /// cannot give a gradient that follows the SVG's.
    pub(crate) fn mid_ink(&mut self, paint: &usvg::Paint) -> Option<(Ink, f64)> {
        match paint {
            usvg::Paint::Color(c) => Some((self.ink(*c), 1.0)),
            usvg::Paint::LinearGradient(g) => {
                let s = self.stops_of(g);
                (!s.is_empty()).then(|| color_at(&s, 0.5))
            }
            usvg::Paint::RadialGradient(g) => {
                let s = self.stops_of(g);
                (!s.is_empty()).then(|| color_at(&s, 0.5))
            }
            usvg::Paint::Pattern(_) => None,
        }
    }

    /// `<a:ln>` for a stroke drawn as a live line. `scale`: EMU per user unit.
    pub(crate) fn line_xml(
        &mut self,
        s: &usvg::Stroke,
        alpha_mul: f64,
        scale: f64,
        to_slide: &Mat,
        bbox: &BBox,
    ) -> String {
        self.line_in(s, alpha_mul, scale, to_slide, &GBox::of(bbox))
    }

    /// `<a:ln>` for a stroke drawn as a live line. `scale`: EMU per user unit.
    pub(crate) fn line_in(
        &mut self,
        s: &usvg::Stroke,
        alpha_mul: f64,
        scale: f64,
        to_slide: &Mat,
        g: &GBox,
    ) -> String {
        let a = self.opt.a.clone();
        let width = f64::from(s.width().get());
        let w = width * scale;
        let fill = self.fill_in(
            s.paint(),
            alpha_mul * f64::from(s.opacity().get()),
            to_slide,
            g,
        );
        let mut cap = match s.linecap() {
            usvg::LineCap::Butt => "flat",
            usvg::LineCap::Round => "rnd",
            usvg::LineCap::Square => "sq",
        };
        let join = match s.linejoin() {
            usvg::LineJoin::Round => format!("<{a}round/>"),
            usvg::LineJoin::Bevel => format!("<{a}bevel/>"),
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => format!(
                "<{a}miter lim=\"{}\"/>",
                int(
                    f64::from(s.miterlimit().get()) * 100_000.0,
                    0,
                    i64::from(i32::MAX)
                )
            ),
        };
        let mut dash = String::new();
        if let Some(da) = s.dasharray() {
            if s.dashoffset().abs() > 1e-9 {
                self.rep
                    .approx("stroke-dashoffset ignored (dashes start at the line start)");
            }
            let mut ds = String::new();
            for pair in da.chunks(2) {
                if pair.len() < 2 || width <= 0.0 {
                    continue;
                }
                let mut d = f64::from(pair[0]) / width * 100_000.0;
                let mut g = f64::from(pair[1]) / width * 100_000.0;
                if d < 100_000.0 {
                    // PowerPoint draws a dash shorter than one line width as a
                    // solid line: a flat dash one width long keeps the period.
                    g = (d + g - 100_000.0).max(1000.0);
                    d = 100_000.0;
                    cap = "flat";
                    self.rep
                        .approx("dash shorter than the line width: one width long, flat ends");
                }
                ds.push_str(&format!(
                    "<{a}ds d=\"{}\" sp=\"{}\"/>",
                    int(d, 1, i64::from(i32::MAX)),
                    int(g, 1, i64::from(i32::MAX))
                ));
            }
            if !ds.is_empty() {
                dash = format!("<{a}custDash>{ds}</{a}custDash>");
            }
        }
        format!(
            "<{a}ln w=\"{}\" cap=\"{cap}\">{fill}{dash}{join}</{a}ln>",
            int(w, 1, 20_116_800)
        )
    }
}

enum Shape<'a> {
    Linear(&'a usvg::LinearGradient),
    Radial(&'a usvg::RadialGradient),
}

fn first_colour(g: &usvg::Group) -> Option<usvg::Color> {
    for n in g.children() {
        match n {
            usvg::Node::Path(p) => {
                if let Some(usvg::Paint::Color(c)) = p.fill().map(usvg::Fill::paint) {
                    return Some(*c);
                }
            }
            usvg::Node::Group(g) => {
                if let Some(c) = first_colour(g) {
                    return Some(c);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ramp_gets_stops_until_the_blend_fits() {
        let stops = vec![
            Stop {
                pos: 0.0,
                ink: Ink::Rgb([0, 128, 128]),
                alpha: 1.0,
            },
            Stop {
                pos: 1.0,
                ink: Ink::Rgb([255, 255, 0]),
                alpha: 1.0,
            },
        ];
        let (out, added, residual) = srgb_stops(stops);
        assert!(added >= 2, "{added}");
        assert!(residual <= BLEND_TOL, "{residual}");
        assert!(out.len() <= STOPS_MAX);
        assert!(out.windows(2).all(|w| w[0].pos <= w[1].pos));
    }

    #[test]
    fn stops_on_a_line_are_thinned() {
        let stops: Vec<Stop> = (0..=50)
            .map(|k| Stop {
                pos: f64::from(k) / 50.0,
                ink: Ink::Rgb([(k * 5) as u8, 0, 0]),
                alpha: 1.0,
            })
            .collect();
        assert_eq!(thin_stops(stops).len(), 2);
    }

    #[test]
    fn numbers_stay_in_range() {
        assert_eq!(int(f64::NAN, 0, 10), 0);
        assert_eq!(int(f64::INFINITY, 0, 10), 0);
        assert_eq!(int(1e30, 0, 10), 10);
        assert_eq!(int(-5.4, -10, 10), -5);
    }
}
