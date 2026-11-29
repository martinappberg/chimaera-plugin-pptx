//! `<text>` as live text boxes.
//!
//! A text box never wraps, never autofits and has no insets, and it is
//! anchored where the SVG anchors the text (start, middle, end), so the
//! glyphs land where the SVG puts them whatever font PowerPoint sets them
//! in. Lines of one `<text>` with an even pitch share a box as paragraphs;
//! glyphs placed one by one (matplotlib's mathtext) are joined back into
//! the line they continue, a raised or lowered one as a super- or
//! subscript run.
//!
//! The calibration (first baseline 0.9766 sizes below the box top at 100 %
//! line spacing, 0.3825 sizes more per unit of spacing; a single line 1.2
//! sizes high) was measured in PowerPoint for Mac for the Python converter
//! this follows.

use crate::ctx::Ctx;
use crate::emit::{auto_name, box_clip, chord, wrap, Item, Side, State};
use crate::geom::{BBox, Mat};
use crate::metrics::{family_name, font_metrics, text_width};
use crate::paint::{int, Ink};

const EMU_PT: f64 = 12_700.0;
const BASE_ASC: f64 = 0.9766;
const ASC_PER_P: f64 = 0.3825;
const SINGLE_LINE: f64 = 1.2;
const TEXT_NUDGE_EMU: f64 = 4_400.0;
/// PowerPoint draws a run with a baseline shift at this fraction of its size.
const SCRIPT_AUTO: f64 = 0.66;
/// Separately placed pieces (usvg's chunks) one `<text>` may have; past it
/// the text is dropped and counted. Joining them is linear, so this is a
/// second bound, after the element and byte limits.
const TEXT_CHUNKS: usize = 20_000;

#[derive(Debug, Clone)]
struct Run {
    text: String,
    size: f64,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    caps: bool,
    /// Letter spacing, and extra space after this run's last character.
    spc: f64,
    extra: f64,
    family: String,
    fill: Option<(Ink, f64)>,
    /// The run's baseline (user units, absolute).
    y: f64,
}

impl Run {
    fn width(&self) -> f64 {
        if self.text.is_empty() {
            return 0.0;
        }
        text_width(&self.text, &self.family, self.size, self.bold)
            + self.spc * self.text.chars().count() as f64
            + self.extra
    }
}

#[derive(Debug, Clone)]
struct Line {
    x: f64,
    /// Where the next glyph of this line would be set.
    y: f64,
    anchor: usvg::TextAnchor,
    runs: Vec<Run>,
    base: f64,
    /// Kept up to date by `push`, so that joining one more piece costs the
    /// same however long the line is: the largest size of a run with ink
    /// (not white space only), whether any run has text, the last run with
    /// something other than spaces, and the width of the runs before it.
    big: f64,
    has_text: bool,
    last_ink: Option<usize>,
    head: f64,
    /// The width of all runs.
    all: f64,
}

impl Line {
    fn new(x: f64, y: f64, anchor: usvg::TextAnchor, runs: Vec<Run>) -> Line {
        let mut l = Line {
            x,
            y,
            anchor,
            runs: Vec::with_capacity(runs.len()),
            base: 0.0,
            big: 0.0,
            has_text: false,
            last_ink: None,
            head: 0.0,
            all: 0.0,
        };
        for r in runs {
            let w = r.width();
            l.push(r, w);
        }
        l
    }

    fn push(&mut self, r: Run, w: f64) {
        if !r.text.trim().is_empty() {
            self.big = self.big.max(r.size);
        }
        self.has_text |= !r.text.is_empty();
        if !r.text.trim_end_matches(' ').is_empty() {
            self.last_ink = Some(self.runs.len());
            self.head = self.all;
        }
        self.all += w;
        self.runs.push(r);
    }

    fn width(&self) -> f64 {
        self.runs.iter().map(Run::width).sum()
    }
    fn size(&self) -> f64 {
        self.runs
            .iter()
            .filter(|r| !r.text.is_empty())
            .map(|r| r.size)
            .fold(0.0, f64::max)
    }
}

fn shift_of(span: &usvg::TextSpan) -> f64 {
    let size = f64::from(span.font_size().get());
    span.baseline_shift()
        .iter()
        .map(|b| match b {
            usvg::BaselineShift::Baseline => 0.0,
            usvg::BaselineShift::Superscript => -0.33 * size,
            usvg::BaselineShift::Subscript => 0.2 * size,
            usvg::BaselineShift::Number(n) => -f64::from(*n),
        })
        .sum()
}

struct Styled {
    lines: Vec<Line>,
    outline: Option<(Ink, f64, f64, usvg::LineJoin)>,
    halo: bool,
    baseline: usvg::DominantBaseline,
}

fn collect(cx: &mut Ctx, t: &usvg::Text, opacity: f64) -> Styled {
    let chunks = t.chunks();
    let (dxs, dys) = (t.dx(), t.dy());
    if t.rotate().iter().any(|r| r.abs() > 1e-6) {
        cx.rep.warn("text: per-glyph rotate dropped");
    }
    // Where each chunk's characters start in the element's own count.
    let mut starts = Vec::with_capacity(chunks.len());
    let mut n = 0usize;
    for c in chunks {
        starts.push(n);
        n += c.text().chars().count();
    }
    let mut order: Vec<usize> = (0..chunks.len()).collect();
    let size0 = chunks
        .first()
        .and_then(|c| c.spans().first())
        .map_or(12.0, |s| f64::from(s.font_size().get()));
    if chunks.len() > 1 && chunks.iter().all(|c| c.x().is_some() && c.y().is_some()) {
        // Glyphs placed one by one are written grouped by font, not in
        // reading order: read them line by line, left to right. A line is
        // the glyphs whose baselines are a script shift apart at most;
        // rows of text are a whole size apart or more.
        let size = |i: usize| -> f64 {
            chunks[i]
                .spans()
                .first()
                .map_or(size0, |s| f64::from(s.font_size().get()))
        };
        let y = |i: usize| f64::from(chunks[i].y().unwrap_or(0.0));
        let x = |i: usize| f64::from(chunks[i].x().unwrap_or(0.0));
        let mut by_y = order.clone();
        by_y.sort_by(|a, b| y(*a).total_cmp(&y(*b)));
        let mut rows: Vec<Vec<usize>> = Vec::new();
        let mut big = 0.0f64;
        let mut last_y = f64::NEG_INFINITY;
        for i in by_y {
            let step = y(i) - last_y;
            if rows.is_empty() || step > 0.55 * big.max(size(i)) {
                rows.push(Vec::new());
                big = 0.0;
            }
            big = big.max(size(i));
            last_y = y(i);
            rows.last_mut().expect("a row").push(i);
        }
        order.clear();
        for mut row in rows {
            row.sort_by(|a, b| x(*a).total_cmp(&x(*b)));
            order.extend(row);
        }
    }

    let mut out = Styled {
        lines: Vec::new(),
        outline: None,
        halo: false,
        baseline: usvg::DominantBaseline::Auto,
    };
    let mut first_span = true;
    let (mut cur_x, mut cur_y) = (0.0f64, 0.0f64);
    for i in order {
        let c = &chunks[i];
        let at = starts[i];
        let dx0 = dxs.get(at).copied().map_or(0.0, f64::from);
        let dy0 = dys.get(at).copied().map_or(0.0, f64::from);
        let x = c.x().map_or(cur_x, f64::from) + dx0;
        let mut y = c.y().map_or(cur_y, f64::from) + dy0;

        // The chunk's runs, cut where a span ends or a glyph is moved.
        let mut runs: Vec<Run> = Vec::new();
        let text = c.text();
        let mut ci = 0usize; // character index within the chunk
        for span in c.spans() {
            if span.start() >= span.end()
                || span.end() > text.len()
                || !text.is_char_boundary(span.start())
                || !text.is_char_boundary(span.end())
            {
                continue;
            }
            let piece = &text[span.start()..span.end()];
            if first_span {
                first_span = false;
                out.baseline = span.dominant_baseline();
                if let Some(s) = span.stroke() {
                    let gradient = !matches!(s.paint(), usvg::Paint::Color(_));
                    if gradient {
                        cx.rep.approx("text: gradient stroke drawn in solid colour");
                    }
                    if let Some((ink, a)) = cx.mid_ink(s.paint()) {
                        out.outline = Some((
                            ink,
                            a * opacity * f64::from(s.opacity().get()),
                            f64::from(s.width().get()),
                            s.linejoin(),
                        ));
                        out.halo = span.paint_order() == usvg::PaintOrder::StrokeAndFill;
                    }
                }
            }
            if span.decoration().overline().is_some() {
                cx.rep.approx("text: overline dropped");
            }
            if span.text_length().is_some() {
                cx.rep
                    .approx("text: textLength ignored (natural width used)");
            }
            if span.word_spacing().abs() > 1e-6 {
                cx.rep.approx("text: word-spacing ignored");
            }
            let fill = match span.fill() {
                Some(f) => {
                    if !matches!(f.paint(), usvg::Paint::Color(_)) {
                        cx.rep
                            .approx("text: gradient fill drawn in its middle colour");
                    }
                    cx.mid_ink(f.paint())
                        .map(|(ink, a)| (ink, a * opacity * f64::from(f.opacity().get())))
                }
                None => None,
            };
            let size = f64::from(span.font_size().get());
            let shift = shift_of(span);
            let style = Run {
                text: String::new(),
                size,
                bold: span.font().weight() >= 600,
                italic: span.font().style() != usvg::FontStyle::Normal,
                underline: span.decoration().underline().is_some(),
                strike: span.decoration().line_through().is_some(),
                caps: span.small_caps(),
                spc: f64::from(span.letter_spacing()),
                extra: 0.0,
                family: family_name(span.font().families()),
                fill,
                y: 0.0,
            };
            let mut cur = Run {
                y: y + shift,
                ..style.clone()
            };
            for ch in piece.chars() {
                if ci > 0 {
                    let ddx = dxs.get(at + ci).copied().map_or(0.0, f64::from);
                    let ddy = dys.get(at + ci).copied().map_or(0.0, f64::from);
                    if ddx.abs() > 1e-9 || ddy.abs() > 1e-9 {
                        // A glyph moved along the line: the space goes after
                        // the character before it; moved across it, the
                        // baseline changes from here on.
                        cur.extra += ddx;
                        if !cur.text.is_empty() || ddx.abs() > 1e-9 {
                            runs.push(cur);
                        }
                        y += ddy;
                        cur = Run {
                            y: y + shift,
                            ..style.clone()
                        };
                    }
                }
                if span.is_visible() && ch != '\u{200B}' {
                    cur.text.push(ch);
                }
                ci += 1;
            }
            runs.push(cur);
        }
        runs.retain(|r| !r.text.is_empty() || r.extra.abs() > 1e-9);
        let widths: Vec<f64> = runs.iter().map(Run::width).collect();
        let width: f64 = widths.iter().sum();

        // Does it continue the line before it?
        let joined = match out.lines.last_mut() {
            Some(line)
                if c.x().is_some()
                    && line.anchor == usvg::TextAnchor::Start
                    && c.anchor() == usvg::TextAnchor::Start
                    && line.has_text
                    && !runs.is_empty() =>
            {
                let big = line.big.max(size0 * 0.5);
                // White space before a glyph placed by x is not seen: the
                // glyph's x overrides the advance. Only spaces follow the
                // last run with ink, so it is where the line ends.
                let kept = line.last_ink.map(|k| {
                    let r = &line.runs[k];
                    let tail = Run {
                        text: r.text.trim_end_matches(' ').to_string(),
                        ..r.clone()
                    };
                    let w = tail.width();
                    (k, tail, w)
                });
                let joins = kept.as_ref().is_some_and(|(_, _, w)| {
                    let gap = x - (line.x + line.head + w);
                    (y - line.y).abs() <= 0.7 * big && gap >= -0.3 * big && gap <= 2.0 * big
                });
                match kept {
                    Some((k, mut tail, w)) if joins => {
                        let gap = x - (line.x + line.head + w);
                        line.runs.truncate(k);
                        line.all = line.head;
                        tail.extra += gap;
                        let tw = tail.width();
                        line.push(tail, tw);
                        for (r, w) in runs.iter().zip(&widths) {
                            line.push(r.clone(), *w);
                        }
                        line.y = y;
                        cx.rep.stat("text runs joined on one line");
                        true
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        if !joined && !runs.is_empty() {
            out.lines.push(Line::new(x, y, c.anchor(), runs));
        }
        cur_x = x + width;
        cur_y = y;
        if let usvg::TextFlow::Path(_) = c.text_flow() {
            cx.rep.approx("textPath -> straight text along the chord");
        }
    }
    out.lines
        .retain(|l| l.runs.iter().any(|r| !r.text.is_empty()));
    for l in &mut out.lines {
        // The baseline of a line is that of its first run in the line's
        // largest size (not a script).
        let big = l.size();
        l.base = l
            .runs
            .iter()
            .find(|r| !r.text.is_empty() && r.size >= 0.95 * big)
            .map_or(l.y, |r| r.y);
    }
    out
}

fn baseline_offset(cx: &mut Ctx, db: usvg::DominantBaseline, family: &str, size: f64) -> f64 {
    use usvg::DominantBaseline as D;
    let (asc, desc, xh) = font_metrics(family);
    let k = match db {
        D::Auto | D::Alphabetic | D::UseScript | D::NoChange | D::ResetSize => return 0.0,
        D::Middle => xh / 2.0,
        D::Central => (asc - desc) / 2.0,
        D::Hanging => 0.8 * asc,
        D::Mathematical => asc / 2.0,
        D::TextBeforeEdge => asc,
        D::TextAfterEdge | D::Ideographic => -desc,
    };
    cx.rep.stat("texts placed by dominant-baseline");
    k * size
}

#[allow(clippy::too_many_arguments)]
fn paras(
    cx: &mut Ctx,
    lines: &[Line],
    s: f64,
    algn: &str,
    marg: &[(f64, f64)],
    p: f64,
    outline: &str,
    with_fill: bool,
) -> String {
    let a = cx.opt.a.clone();
    let mut out = String::new();
    for (li, ln) in lines.iter().enumerate() {
        let lsize = ln.size();
        let mut runs = String::new();
        for r in &ln.runs {
            if r.text.is_empty() {
                continue;
            }
            let shift = r.y - ln.base;
            let shifted = shift.abs() > 1e-6;
            let size_r = if shifted {
                r.size / SCRIPT_AUTO
            } else {
                r.size
            };
            let mut attrs = format!(
                " lang=\"en-US\" sz=\"{}\"",
                int(size_r * s / EMU_PT * 100.0, 100, 400_000)
            );
            if r.bold {
                attrs.push_str(" b=\"1\"");
            }
            if r.italic {
                attrs.push_str(" i=\"1\"");
            }
            if r.underline {
                attrs.push_str(" u=\"sng\"");
            }
            if r.strike {
                attrs.push_str(" strike=\"sngStrike\"");
            }
            if r.caps {
                attrs.push_str(" cap=\"small\"");
            }
            if shifted {
                attrs.push_str(&format!(
                    " baseline=\"{}\"",
                    int(-shift / lsize.max(1e-9) * 100_000.0, -400_000, 400_000)
                ));
                cx.rep.stat("sub/superscript runs");
            }
            let fill = match (&r.fill, with_fill) {
                (Some((ink, alpha)), true) => cx.solid_fill(ink, *alpha),
                _ => format!("<{a}noFill/>"),
            };
            let face = crate::ctx::esc(&r.family);
            // PowerPoint adds `spc` after every character of a run, so space
            // after the run's last character is a run of that character alone.
            let mut pieces: Vec<(String, f64)> = Vec::new();
            if r.extra.abs() > 1e-9 && r.text.chars().count() > 1 {
                let cut = r.text.char_indices().last().map_or(0, |(i, _)| i);
                pieces.push((r.text[..cut].to_string(), r.spc));
                pieces.push((r.text[cut..].to_string(), r.spc + r.extra));
            } else {
                pieces.push((r.text.clone(), r.spc + r.extra));
            }
            for (text, spc) in pieces {
                let mut attrs = attrs.clone();
                if spc.abs() > 1e-9 {
                    attrs.push_str(&format!(
                        " spc=\"{}\"",
                        int(spc * s / EMU_PT * 100.0, -400_000, 400_000)
                    ));
                }
                runs.push_str(&format!(
                    "<{a}r><{a}rPr{attrs} dirty=\"0\">{outline}{fill}<{a}latin typeface=\"{face}\"/><{a}cs typeface=\"{face}\"/></{a}rPr><{a}t>{}</{a}t></{a}r>",
                    crate::ctx::esc(&text)
                ));
            }
        }
        let pct = if lines.len() > 1 {
            int(p * 100_000.0, 1_000, 13_200_000)
        } else {
            100_000
        };
        let (ml, mr) = marg[li];
        let mut mar = String::new();
        if ml > 1e-6 {
            mar.push_str(&format!(" marL=\"{}\"", int(ml * s, 0, 51_206_400)));
        }
        if mr > 1e-6 {
            mar.push_str(&format!(" marR=\"{}\"", int(mr * s, 0, 51_206_400)));
        }
        out.push_str(&format!(
            "<{a}p><{a}pPr{mar} algn=\"{algn}\"><{a}lnSpc><{a}spcPct val=\"{pct}\"/></{a}lnSpc><{a}spcBef><{a}spcPts val=\"0\"/></{a}spcBef></{a}pPr>{runs}<{a}endParaRPr lang=\"en-US\" sz=\"{}\" dirty=\"0\"/></{a}p>",
            int(lsize * s / EMU_PT * 100.0, 100, 400_000)
        ));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn text_box(
    cx: &mut Ctx,
    name: &str,
    auto: bool,
    body: &str,
    c: [f64; 2],
    w: f64,
    h: f64,
    rot: f64,
) -> Option<Item> {
    let (p, a) = (cx.opt.p.clone(), cx.opt.a.clone());
    let (x, y) = (c[0] - w / 2.0, c[1] - h / 2.0);
    let lim = 2_147_483_647i64;
    if ![x, y, w, h]
        .iter()
        .all(|v| v.is_finite() && v.abs() < lim as f64)
    {
        cx.rep.warn("shape outside the drawable range dropped");
        return None;
    }
    if !cx.object("text boxes") {
        return None;
    }
    let id = cx.new_id();
    let rot_attr = if rot.abs() > 1e-9 {
        format!(
            " rot=\"{}\"",
            int(rot.to_degrees().rem_euclid(360.0) * 60_000.0, 0, 21_599_999)
        )
    } else {
        String::new()
    };
    let pre = format!("<{p}sp><{p}nvSpPr><{p}cNvPr id=\"{id}\" name=\"");
    let post = format!(
        "\"/><{p}cNvSpPr txBox=\"1\"/><{p}nvPr/></{p}nvSpPr><{p}spPr><{a}xfrm{rot_attr}><{a}off x=\"{}\" y=\"{}\"/><{a}ext cx=\"{}\" cy=\"{}\"/></{a}xfrm><{a}prstGeom prst=\"rect\"><{a}avLst/></{a}prstGeom><{a}noFill/></{p}spPr><{p}txBody><{a}bodyPr wrap=\"none\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" rtlCol=\"0\" anchor=\"t\"><{a}noAutofit/></{a}bodyPr><{a}lstStyle/>{body}</{p}txBody></{p}sp>",
        int(x, -lim, lim),
        int(y, -lim, lim),
        int(w, 1, lim),
        int(h, 1, lim),
    );
    // The box as it lies on the slide, turned.
    let (cr, sr) = (rot.cos(), rot.sin());
    let mut b = BBox::EMPTY;
    for (dx, dy) in [
        (-w / 2.0, -h / 2.0),
        (w / 2.0, -h / 2.0),
        (w / 2.0, h / 2.0),
        (-w / 2.0, h / 2.0),
    ] {
        b.add([c[0] + cr * dx - sr * dy, c[1] + sr * dx + cr * dy]);
    }
    Some(Item::new(pre, name.to_string(), post, b, id, "text", auto))
}

/// One box for lines `lines` (same anchor, even pitch).
#[allow(clippy::too_many_arguments)]
fn block(
    cx: &mut Ctx,
    lines: &[Line],
    sty: &Styled,
    m: &Mat,
    st: &State,
    name: &str,
    auto: bool,
) -> Vec<Item> {
    let a = cx.opt.a.clone();
    let (_, _, rot, shear_ok, flip) = m.decompose();
    if !shear_ok || flip {
        cx.rep.approx("sheared or mirrored text drawn unsheared");
    }
    // A text box has one size: text stretched more one way than the other
    // is set at the size between them.
    if shear_ok && !m.uniform() {
        cx.rep
            .approx("text stretched unevenly set at one size (glyphs not stretched)");
    }
    let s = m.scale_factor();
    if s.is_nan() || s <= 0.0 || !s.is_finite() {
        return Vec::new();
    }
    let first = &lines[0];
    let anchor = first.anchor;
    let family = first
        .runs
        .iter()
        .find(|r| !r.text.is_empty())
        .map_or("Arial".to_string(), |r| r.family.clone());
    let lsize0 = first.size();
    let base0 = first.base + baseline_offset(cx, sty.baseline, &family, lsize0);
    let n = lines.len();
    let pitch = if n > 1 {
        (lines[n - 1].base - first.base) / (n - 1) as f64
    } else {
        SINGLE_LINE * lsize0
    };
    let p = pitch / (SINGLE_LINE * lsize0);
    let asc = (BASE_ASC + ASC_PER_P * (p - 1.0)) * lsize0;
    let top = base0 - asc + TEXT_NUDGE_EMU / s;
    let widths: Vec<f64> = lines.iter().map(Line::width).collect();
    let xs: Vec<f64> = lines.iter().map(|l| l.x).collect();
    // A line whose x differs from the first line's is moved by a paragraph
    // margin, which PowerPoint keeps when the text is edited.
    let (ax, marg): (f64, Vec<(f64, f64)>) = match anchor {
        usvg::TextAnchor::Middle => {
            let ax = xs[0];
            (
                ax,
                xs.iter()
                    .map(|x| {
                        if *x >= ax {
                            (2.0 * (x - ax), 0.0)
                        } else {
                            (0.0, 2.0 * (ax - x))
                        }
                    })
                    .collect(),
            )
        }
        usvg::TextAnchor::End => {
            let ax = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            (ax, xs.iter().map(|x| (0.0, ax - x)).collect())
        }
        usvg::TextAnchor::Start => {
            let ax = xs.iter().copied().fold(f64::INFINITY, f64::min);
            (ax, xs.iter().map(|x| (x - ax, 0.0)).collect())
        }
    };
    let wb = widths
        .iter()
        .zip(&marg)
        .map(|(w, (l, r))| w + l + r)
        .fold(0.0, f64::max)
        + 0.4 * lsize0;
    let hb = if n > 1 {
        pitch * (n - 1) as f64 + SINGLE_LINE * lines[n - 1].size()
    } else {
        SINGLE_LINE * lsize0
    };
    let cxl = match anchor {
        usvg::TextAnchor::Middle => ax,
        usvg::TextAnchor::End => ax - wb / 2.0,
        usvg::TextAnchor::Start => ax + wb / 2.0,
    };
    let cyl = top + hb / 2.0;
    let c = m.apply(cxl, cyl);
    let (w, h) = (wb * s, hb * s);
    let algn = match anchor {
        usvg::TextAnchor::Middle => "ctr",
        usvg::TextAnchor::End => "r",
        usvg::TextAnchor::Start => "l",
    };

    // Against a clip, the ink counts, not the box (which has room around
    // the glyphs).
    let mw = widths.iter().copied().fold(0.0, f64::max);
    let ix0 = match anchor {
        usvg::TextAnchor::Middle => ax - mw / 2.0,
        usvg::TextAnchor::End => ax - mw,
        usvg::TextAnchor::Start => ax,
    };
    let iy0 = base0 - 0.75 * lsize0;
    let iy1 = base0 + if n > 1 { pitch * (n - 1) as f64 } else { 0.0 } + 0.21 * lines[n - 1].size();
    let ink = [
        m.apply(ix0, iy0),
        m.apply(ix0 + mw, iy0),
        m.apply(ix0 + mw, iy1),
        m.apply(ix0, iy1),
    ];
    match box_clip(cx, st, &ink) {
        (Side::Outside, _) => return Vec::new(),
        (Side::Crossing, true) => cx
            .rep
            .approx("text crossing the edge of the figure drawn whole"),
        (Side::Crossing, false) => cx
            .rep
            .warn("clip-path dropped (text partly clipped, drawn whole)"),
        (Side::Inside, _) => {}
    }
    if st.effect.is_some() {
        cx.rep.warn("filter on text dropped");
    }

    let outline = match &sty.outline {
        Some((ink, alpha, width, join)) if *width > 0.0 => {
            let join = match join {
                usvg::LineJoin::Round => format!("<{a}round/>"),
                usvg::LineJoin::Bevel => format!("<{a}bevel/>"),
                _ => format!("<{a}miter lim=\"400000\"/>"),
            };
            let colour = cx.solid_fill(ink, *alpha);
            format!(
                "<{a}ln w=\"{}\">{colour}{join}</{a}ln>",
                int(width * s, 1, 20_116_800)
            )
        }
        _ => String::new(),
    };
    let mut boxes = Vec::new();
    if sty.halo && !outline.is_empty() {
        // SVG paints the stroke first and the fill over it; PowerPoint draws
        // a text outline over the fill. So the halo is a copy of the text
        // with the outline only, behind the text with the fill only.
        cx.rep.stat("text halos (outline copy behind)");
        let back = paras(cx, lines, s, algn, &marg, p, &outline, false);
        boxes.extend(text_box(
            cx,
            &format!("{name} (halo)"),
            auto,
            &back,
            c,
            w,
            h,
            rot,
        ));
        let front = paras(cx, lines, s, algn, &marg, p, "", true);
        boxes.extend(text_box(cx, name, auto, &front, c, w, h, rot));
    } else {
        let body = paras(cx, lines, s, algn, &marg, p, &outline, true);
        boxes.extend(text_box(cx, name, auto, &body, c, w, h, rot));
    }
    if boxes.len() > 1 {
        return vec![wrap(cx, boxes, name, auto)];
    }
    boxes
}

pub(crate) fn text(cx: &mut Ctx, t: &usvg::Text, m: &Mat, st: &State) -> Vec<Item> {
    if t.writing_mode() == usvg::WritingMode::TopToBottom {
        cx.rep.warn("vertical writing-mode drawn horizontally");
    }
    if t.chunks().len() > TEXT_CHUNKS {
        cx.rep
            .warn("text in too many separately placed pieces dropped");
        return Vec::new();
    }
    let mut m = *m;
    // Text on a path is set straight along the path's chord.
    if let Some(usvg::TextFlow::Path(tp)) = t.chunks().first().map(usvg::TextChunk::text_flow) {
        if let Some((a, b)) = chord(tp.path()) {
            let ang = (b[1] - a[1]).atan2(b[0] - a[0]);
            let (c, s) = (ang.cos(), ang.sin());
            m = m.mul(&Mat([c, s, -s, c, a[0], a[1]]));
        }
    }
    let sty = collect(cx, t, st.opacity);
    if sty.lines.is_empty() {
        return Vec::new();
    }
    let content: String = sty
        .lines
        .iter()
        .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join(" / ");
    let (name, auto) = match cx.names.name(t.id()) {
        Some(n) => (n, false),
        None => {
            let short: String = content.chars().take(40).collect();
            (format!("{}: {short}", auto_name("text", 0)), false)
        }
    };

    // Lines that share an anchor and step down evenly share a box.
    let mut blocks: Vec<Vec<Line>> = Vec::new();
    for line in sty.lines.iter().cloned() {
        let fits = blocks.last().is_some_and(|b| {
            let last = &b[b.len() - 1];
            let step = line.base - last.base;
            let even = b.len() < 2 || {
                let pitch = (last.base - b[0].base) / (b.len() - 1) as f64;
                (step - pitch).abs() <= 0.02 * last.size().max(1e-9)
            };
            last.anchor == line.anchor
                && step > 0.3 * last.size()
                && step < 4.0 * last.size()
                && even
        });
        if fits {
            blocks.last_mut().expect("a block").push(line);
        } else {
            blocks.push(vec![line]);
        }
    }
    let many = blocks.len() > 1;
    let mut items = Vec::new();
    for b in &blocks {
        let n = if many {
            let part: String = b
                .iter()
                .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
                .collect::<Vec<_>>()
                .join(" / ");
            let short: String = part.chars().take(40).collect();
            format!("{}: {short}", auto_name("text", 0))
        } else {
            name.clone()
        };
        items.extend(block(cx, b, &sty, &m, st, &n, auto));
    }
    if items.len() > 1 {
        return vec![wrap(cx, items, &name, auto)];
    }
    items
}
