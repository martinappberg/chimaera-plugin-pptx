//! The walk over usvg's tree that writes the shapes.
//!
//! Every object is written in slide EMU with its transform applied: a
//! freeform's points are final, so groups need no child space of their own
//! and ungrouping moves nothing. A clip path, a mask that is a clip in
//! disguise, the figure's own edge and a `nonzero` fill PowerPoint would
//! fill differently are baked into the geometry by polygon booleans, and
//! only when they change what is drawn: a shape a clip leaves whole keeps
//! its curves.

use std::rc::Rc;

use usvg::tiny_skia_path as tsp;

use crate::ctx::{clean_name, esc, Ctx};
use crate::geom::{
    dash_count, flatten, same_area, segs_bbox, segs_of, stroke_outline, BBox, Mat, Region, Ring,
    Rule, Seg,
};
use crate::paint::{int, GBox, Ink, SENTINEL};
use crate::prep::Round;
use crate::{prep, Converted, Frame, Media, Options, Part, Tint, SCHEMES};

const I32: f64 = 2_147_483_647.0;
/// A named group nested deeper than this is flattened into its parent.
const MAX_GROUP_DEPTH: u32 = 6;
/// Points one freeform may have, and all of them together: the slide's XML
/// stays a size PowerPoint and the edit core read.
const PATH_POINTS: usize = 40_000;
const FIGURE_POINTS: usize = 150_000;

/// One written object (or group) and where it is.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    /// The XML up to and including `name="`, the name, and the rest.
    pre: String,
    pub name: String,
    post: String,
    pub bbox: BBox,
    pub id: u32,
    /// The name was made up here, not given by the SVG.
    pub auto: bool,
    pub parts: Vec<Part>,
    /// A group's children, kept only for `loose` placement, where a figure
    /// that is one group is opened up into them.
    kids: Option<Vec<Item>>,
}

impl Item {
    pub fn new(
        pre: String,
        name: String,
        post: String,
        bbox: BBox,
        id: u32,
        kind: &'static str,
        auto: bool,
    ) -> Item {
        let name = clean_name(&name);
        let parts = vec![Part {
            id,
            name: name.clone(),
            kind,
            depth: 0,
        }];
        Item {
            pre,
            name,
            post,
            bbox,
            id,
            auto,
            parts,
            kids: None,
        }
    }

    pub fn xml(&self) -> String {
        format!("{}{}{}", self.pre, esc(&self.name), self.post)
    }

    /// This shape again, blurred, with an id of its own: what lies under a
    /// shape that glows. `rad` is PowerPoint's blur radius in EMU. None for
    /// anything but a plain shape or line without an effect, and past the
    /// object limit.
    fn blurred(&self, cx: &mut Ctx, rad: f64) -> Option<Item> {
        let (p, a) = (cx.opt.p.clone(), cx.opt.a.clone());
        let shape = self.pre.starts_with(&format!("<{p}sp>"))
            || self.pre.starts_with(&format!("<{p}cxnSp>"));
        let old = format!("id=\"{}\"", self.id);
        let at = self.pre.find(&old)?;
        let end = self.post.rfind(&format!("</{p}spPr>"))?;
        if !shape || self.post.contains(&format!("<{a}effectLst>")) || !cx.object("shapes") {
            return None;
        }
        cx.rep.stat("glows -> a blurred copy under the shape");
        let id = cx.new_id();
        let pre = format!(
            "{}id=\"{id}\"{}",
            &self.pre[..at],
            &self.pre[at + old.len()..]
        );
        let post = format!(
            "{}<{a}effectLst><{a}blur rad=\"{}\" grow=\"1\"/></{a}effectLst>{}",
            &self.post[..end],
            int(rad, 1, I32 as i64),
            &self.post[end..]
        );
        let b = BBox {
            x0: self.bbox.x0 - rad,
            y0: self.bbox.y0 - rad,
            x1: self.bbox.x1 + rad,
            y1: self.bbox.y1 + rad,
        };
        Some(Item::new(
            pre,
            format!("Glow {id}"),
            post,
            b,
            id,
            "shape",
            true,
        ))
    }

    fn rename(&mut self, name: &str) {
        self.name = clean_name(name);
        self.auto = false;
        if let Some(p) = self.parts.first_mut() {
            p.name = self.name.clone();
        }
    }
}

#[derive(Debug)]
pub(crate) struct Clip {
    pub region: Region,
    /// The figure's own edge, not a clip path of the SVG.
    pub viewport: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum Effect {
    /// Offset and blur radius in EMU.
    Shadow {
        dx: f64,
        dy: f64,
        blur: f64,
        ink: Ink,
        alpha: f64,
    },
    Soft {
        rad: f64,
    },
    /// A blurred copy of the shape under it (blur merged with the source
    /// graphic): the blur radius in EMU. Its colour is the shape's own,
    /// known only where the shape is written.
    Glow {
        blur: f64,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct State {
    pub opacity: f64,
    pub clips: Vec<Rc<Clip>>,
    pub effect: Option<Effect>,
    /// An opacity group that holds this one object only: a fill and a
    /// stroke that overlap must then be cut apart to look the same.
    pub isolated: bool,
    pub depth: u32,
}

/// How a box lies against a clip.
#[derive(Debug, PartialEq)]
pub(crate) enum Side {
    Inside,
    Outside,
    Crossing,
}

pub(crate) fn run(svg: &str, opt: &Options) -> Result<Converted, String> {
    let f = opt.frame;
    if f.w <= 0 || f.h <= 0 {
        return Err("the frame has no size".into());
    }
    if [f.x, f.y, f.w, f.h]
        .iter()
        .any(|v| v.unsigned_abs() > 100_000_000)
    {
        return Err("the frame is outside the range a slide has".into());
    }
    if let Some(Tint::Scheme(s)) = &opt.tint {
        if !SCHEMES.contains(&s.as_str()) {
            return Err(format!(
                "unknown theme colour {s:?} (one of {})",
                SCHEMES.join(", ")
            ));
        }
    }
    if opt.first_id == 0 {
        return Err("the first shape id is 0; shape ids start at 1".into());
    }
    let prepped = prep::prepare(svg, &opt.limits)?;
    let tree = prep::parse(&prepped.text, &opt.limits)?;
    let (w, h) = (
        f64::from(tree.size().width()),
        f64::from(tree.size().height()),
    );
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return Err("the SVG has no size".into());
    }
    let k = (f.w as f64 / w).min(f.h as f64 / h);
    let (pw, ph) = (w * k, h * k);
    let (px, py) = (
        f.x as f64 + (f.w as f64 - pw) / 2.0,
        f.y as f64 + (f.h as f64 - ph) / 2.0,
    );
    let m0 = Mat::translate(px, py).mul(&Mat::scale(k, k));
    let viewport = BBox::of(px, py, px + pw, py + ph);

    let mut cx = Ctx {
        opt,
        rep: crate::Report::default(),
        next_id: u64::from(opt.first_id),
        media: Vec::new(),
        media_keys: Vec::new(),
        media_by_addr: std::collections::HashMap::new(),
        media_bytes: 0,
        names: &prepped.names,
        budget: opt.limits.figure_points,
        viewport,
        single: None,
        // A twentieth of a point: finer than any renderer shows.
        tol: 635.0,
        objects: 0,
        over: false,
    };
    for (key, n) in &prepped.warn {
        cx.rep.warn_n(key, *n);
    }
    for (key, n) in &prepped.approx {
        for _ in 0..*n {
            cx.rep.approx(key);
        }
    }

    let mut tinted = None;
    if opt.tint.is_some() {
        let mut seen = Colours::default();
        colours(tree.root(), &mut seen);
        if seen.current {
            tinted = Some("currentColor");
        }
        if !seen.other && seen.list.len() == 1 && !seen.current {
            cx.single = Some(seen.list[0]);
            tinted = Some("single colour");
        }
    }

    let st = State {
        opacity: 1.0,
        clips: vec![Rc::new(Clip {
            region: Region::rect(viewport),
            viewport: true,
        })],
        effect: None,
        isolated: false,
        depth: 0,
    };
    let mut points = 0usize;
    let items = children(&mut cx, tree.root(), &m0, &st, &mut points);
    if cx.over {
        return Err(format!(
            "the SVG makes more than {} objects",
            opt.limits.objects
        ));
    }
    if points > FIGURE_POINTS {
        return Err(format!(
            "the SVG's paths have more than {FIGURE_POINTS} points"
        ));
    }

    let top_name = opt
        .name
        .clone()
        .or_else(|| prepped.names.title.clone())
        .unwrap_or_else(|| "SVG".to_string());
    let mut out = Converted {
        size: (w, h),
        placed: Some(Frame {
            x: px.round() as i64,
            y: py.round() as i64,
            w: pw.round() as i64,
            h: ph.round() as i64,
        }),
        tinted,
        ..Converted::default()
    };
    // Declarations the slide's root lacks go on each top element.
    let declared = |xml: String| -> String {
        if opt.decl.is_empty() {
            return xml;
        }
        match xml.find([' ', '>']) {
            Some(i) => format!("{}{}{}", &xml[..i], opt.decl, &xml[i..]),
            None => xml,
        }
    };
    // A figure that is one group (everything drawn inside one named group)
    // is opened up: its parts are that group's children. The group's own id
    // is then not written.
    let mut items = items;
    while opt.loose && items.len() == 1 && items[0].kids.is_some() {
        items = items.remove(0).kids.unwrap_or_default();
    }
    if opt.loose && items.len() > 1 {
        // No group of their own: the parts lie on the slide, for a Morph
        // between two versions of the figure. A part the SVG named gets
        // PowerPoint's own mark for that, a name starting with `!!`: Morph
        // pairs a `!!` shape with its namesake on the other slide whatever
        // else changed, and with nothing else. So no two may share a name:
        // a second one gets a number, in drawing order (the same in every
        // version drawn in the same order), and the name is cut first so
        // the mark and the number survive the length a name may have. A
        // part with a made-up name keeps it, and pairs as any shape does,
        // by kind and content.
        let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
        for it in &mut items {
            if it.auto {
                continue;
            }
            let plain: String = it
                .name
                .trim_start_matches('!')
                .trim()
                .chars()
                .take(crate::ctx::NAME_MAX - 10)
                .collect();
            let plain = if plain.is_empty() {
                "part".to_string()
            } else {
                plain
            };
            let mut name = format!("!!{plain}");
            let mut n = 1u32;
            while !taken.insert(name.clone()) {
                n += 1;
                name = format!("!!{plain} {n}");
            }
            it.rename(&name);
        }
        out.id = items[0].id;
        for it in items {
            out.xml.push_str(&declared(it.xml()));
            out.tops.push(it.id);
            out.parts.extend(it.parts);
        }
    } else {
        let top = match items.len() {
            0 => None,
            1 => {
                let mut one = items.into_iter().next().expect("one item");
                if one.auto || opt.name.is_some() {
                    one.rename(&top_name);
                }
                Some(one)
            }
            // The top group's id comes after its children's: it is known to
            // be needed only now, and every id counted in `ids` is one
            // written.
            _ => Some(wrap(&mut cx, items, &top_name, false)),
        };
        if let Some(top) = top {
            out.xml = declared(top.xml());
            out.id = top.id;
            out.tops.push(top.id);
            out.parts = top.parts;
        }
    }
    let last = cx.next_id.saturating_sub(1);
    if last > u64::from(u32::MAX) {
        return Err(format!(
            "the SVG needs shape ids past {}, starting at {}",
            u32::MAX,
            opt.first_id
        ));
    }
    out.ids = (cx.next_id - u64::from(opt.first_id)) as u32;
    out.media = cx.media;
    out.report = cx.rep;
    Ok(out)
}

#[derive(Default)]
struct Colours {
    list: Vec<[u8; 3]>,
    current: bool,
    /// Gradients, patterns or pictures: not a one-colour drawing.
    other: bool,
}

impl Colours {
    fn paint(&mut self, p: &usvg::Paint) {
        match p {
            usvg::Paint::Color(c) => {
                let c = [c.red, c.green, c.blue];
                if c == SENTINEL {
                    self.current = true;
                } else if !self.list.contains(&c) && self.list.len() < 8 {
                    self.list.push(c);
                }
            }
            _ => self.other = true,
        }
    }
}

fn colours(g: &usvg::Group, seen: &mut Colours) {
    for n in g.children() {
        match n {
            usvg::Node::Group(g) => colours(g, seen),
            usvg::Node::Path(p) if p.is_visible() => {
                if let Some(f) = p.fill() {
                    seen.paint(f.paint());
                }
                if let Some(s) = p.stroke() {
                    seen.paint(s.paint());
                }
            }
            usvg::Node::Image(_) => seen.other = true,
            usvg::Node::Text(t) => {
                for c in t.chunks() {
                    for s in c.spans() {
                        if let Some(f) = s.fill() {
                            seen.paint(f.paint());
                        }
                        if let Some(s) = s.stroke() {
                            seen.paint(s.paint());
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether nothing under `g` carries an id: usvg gives the nodes it makes
/// from a marker none, and every drawn element of the SVG has one.
fn anonymous(g: &usvg::Group) -> bool {
    g.id().is_empty()
        && g.children().iter().all(|n| match n {
            usvg::Node::Group(g) => anonymous(g),
            n => n.id().is_empty(),
        })
}

fn children(cx: &mut Ctx, g: &usvg::Group, m: &Mat, st: &State, points: &mut usize) -> Vec<Item> {
    let mut out = Vec::new();
    let nodes = g.children();
    let mut i = 0;
    while i < nodes.len() {
        if cx.over || *points > FIGURE_POINTS {
            break;
        }
        match &nodes[i] {
            usvg::Node::Group(g) => out.extend(group(cx, g, m, st, points)),
            usvg::Node::Path(p) => {
                let mut made = path(cx, p, m, st, points);
                // The markers of a line follow it as one unnamed group: the
                // line and its arrowheads stay one thing to select.
                if let Some(usvg::Node::Group(mg)) = nodes.get(i + 1) {
                    if !p.id().is_empty() && anonymous(mg) {
                        i += 1;
                        let mut heads = group(cx, mg, m, st, points);
                        for h in &mut heads {
                            if h.auto {
                                let n = format!("Marker {}", h.id);
                                h.rename(&n);
                                h.auto = true;
                            }
                        }
                        if !heads.is_empty() {
                            cx.rep.stat_n("markers drawn", mg.children().len() as u32);
                            let tag = cx.names.tag(p.id()).unwrap_or("path").to_string();
                            let (name, auto) = match cx.names.name(p.id()) {
                                Some(n) => (n, false),
                                None => (auto_name(&tag, 0), true),
                            };
                            made.extend(heads);
                            if made.len() > 1 {
                                made = vec![wrap(cx, made, &name, auto)];
                            }
                        }
                    }
                }
                out.extend(made);
            }
            usvg::Node::Image(im) => out.extend(image(cx, im, m, st)),
            usvg::Node::Text(t) => out.extend(crate::text::text(cx, t, m, st)),
        }
        i += 1;
    }
    out
}

/// Drawn leaves under `g`, as boxes, for the overlap test; None past `cap`.
fn leaves(g: &usvg::Group, out: &mut Vec<(BBox, bool)>, cap: usize) -> bool {
    for n in g.children() {
        if out.len() > cap {
            return false;
        }
        match n {
            usvg::Node::Group(g) => {
                if !leaves(g, out, cap) {
                    return false;
                }
            }
            usvg::Node::Path(p) => {
                if p.is_visible() {
                    let b = p.abs_stroke_bounding_box();
                    out.push((
                        BBox::of(
                            f64::from(b.left()),
                            f64::from(b.top()),
                            f64::from(b.right()),
                            f64::from(b.bottom()),
                        ),
                        p.fill().is_some() && p.stroke().is_some(),
                    ));
                }
            }
            n => {
                let b = n.abs_stroke_bounding_box();
                out.push((
                    BBox::of(
                        f64::from(b.left()),
                        f64::from(b.top()),
                        f64::from(b.right()),
                        f64::from(b.bottom()),
                    ),
                    false,
                ));
            }
        }
    }
    true
}

/// What an opacity on `g` does to what is under it: nothing to cut apart
/// (`Plain`), one object whose fill and stroke overlap (`Isolated`), or
/// several objects that overlap, where the look changes (`Overlapping`).
enum Under {
    Plain,
    Isolated,
    Overlapping,
}

fn under(g: &usvg::Group) -> Under {
    let mut ls = Vec::new();
    if !leaves(g, &mut ls, 300) {
        return Under::Overlapping;
    }
    if ls.len() == 1 {
        return if ls[0].1 {
            Under::Isolated
        } else {
            Under::Plain
        };
    }
    for i in 0..ls.len() {
        if ls[i].1 {
            return Under::Overlapping;
        }
        for j in i + 1..ls.len() {
            if ls[i].0.overlaps(&ls[j].0) {
                return Under::Overlapping;
            }
        }
    }
    Under::Plain
}

fn primitive_name(k: &usvg::filter::Kind) -> &'static str {
    use usvg::filter::Kind as K;
    match k {
        K::Blend(_) => "feBlend",
        K::ColorMatrix(_) => "feColorMatrix",
        K::ComponentTransfer(_) => "feComponentTransfer",
        K::Composite(_) => "feComposite",
        K::ConvolveMatrix(_) => "feConvolveMatrix",
        K::DiffuseLighting(_) => "feDiffuseLighting",
        K::DisplacementMap(_) => "feDisplacementMap",
        K::DropShadow(_) => "feDropShadow",
        K::Flood(_) => "feFlood",
        K::GaussianBlur(_) => "feGaussianBlur",
        K::Image(_) => "feImage",
        K::Merge(_) => "feMerge",
        K::Morphology(_) => "feMorphology",
        K::Offset(_) => "feOffset",
        K::SpecularLighting(_) => "feSpecularLighting",
        K::Tile(_) => "feTile",
        K::Turbulence(_) => "feTurbulence",
    }
}

fn effect_of(cx: &mut Ctx, g: &usvg::Group, m: &Mat) -> Option<Effect> {
    let filters = g.filters();
    if filters.is_empty() {
        return None;
    }
    if filters.len() > 1 {
        cx.rep
            .warn("filter dropped (several filters on one element)");
        return None;
    }
    let prims = filters[0].primitives();
    let kinds: Vec<&'static str> = prims.iter().map(|p| primitive_name(p.kind())).collect();
    let scale = m.scale_factor();
    if let Some(ds) = prims.iter().find_map(|p| match p.kind() {
        usvg::filter::Kind::DropShadow(d) => Some(d),
        _ => None,
    }) {
        let rest: Vec<&str> = kinds
            .iter()
            .copied()
            .filter(|k| *k != "feDropShadow")
            .collect();
        if !rest.is_empty() {
            cx.rep
                .warn(&format!("filter primitive dropped ({})", rest.join("+")));
        }
        cx.rep.stat("drop shadows -> outer shadow");
        let (dx, dy) = (f64::from(ds.dx()), f64::from(ds.dy()));
        let l = &m.0;
        let ink = cx.ink(ds.color());
        return Some(Effect::Shadow {
            dx: l[0] * dx + l[2] * dy,
            dy: l[1] * dx + l[3] * dy,
            blur: 2.0 * f64::from(ds.std_dev_x().get().max(ds.std_dev_y().get())) * scale,
            ink,
            alpha: f64::from(ds.opacity().get()),
        });
    }
    if let [usvg::filter::Kind::GaussianBlur(b)] =
        prims.iter().map(|p| p.kind()).collect::<Vec<_>>()[..]
    {
        cx.rep.approx("blur filter -> soft edge");
        return Some(Effect::Soft {
            rad: 1.5 * f64::from(b.std_dev_x().get().max(b.std_dev_y().get())) * scale,
        });
    }
    if let Some(blur) = glow_of(prims) {
        return Some(Effect::Glow {
            blur: 2.0 * blur * scale,
        });
    }
    if kinds.contains(&"feMerge") {
        cx.rep.warn("glow filter (blur + merge) dropped");
    } else {
        cx.rep
            .warn(&format!("filter dropped ({})", kinds.join("+")));
    }
    None
}

/// The standard deviation of a glow: exactly a Gaussian blur of the source
/// graphic, merged under the source graphic itself. That is what a shadow
/// with no offset draws, in the shape's own colour.
fn glow_of(prims: &[usvg::filter::Primitive]) -> Option<f64> {
    use usvg::filter::{Input, Kind};
    let [blur, merge] = prims else { return None };
    let (Kind::GaussianBlur(b), Kind::Merge(m)) = (blur.kind(), merge.kind()) else {
        return None;
    };
    if !matches!(b.input(), Input::SourceGraphic) {
        return None;
    }
    let under = |i: &Input| matches!(i, Input::Reference(r) if r == blur.result());
    match m.inputs() {
        [first, Input::SourceGraphic] if under(first) => {
            Some(f64::from(b.std_dev_x().get().max(b.std_dev_y().get())))
        }
        _ => None,
    }
}

/// The one colour of a shape drawn in one plain colour: a solid fill and
/// no stroke, or a solid stroke and no fill. Its glow is then exactly a
/// shadow of that colour with no offset, which every program draws.
fn plain_ink(cx: &mut Ctx, p: &usvg::Path) -> Option<(Ink, f64)> {
    match (p.fill(), p.stroke()) {
        (Some(f), None) => match f.paint() {
            usvg::Paint::Color(c) => Some((cx.ink(*c), f64::from(f.opacity().get()))),
            _ => None,
        },
        (None, Some(s)) => match s.paint() {
            usvg::Paint::Color(c) => Some((cx.ink(*c), f64::from(s.opacity().get()))),
            _ => None,
        },
        _ => None,
    }
}

pub(crate) fn effect_xml(cx: &mut Ctx, e: &Effect, opacity: f64, bbox: &BBox) -> String {
    let a = cx.opt.a.clone();
    match e {
        Effect::Shadow {
            dx,
            dy,
            blur,
            ink,
            alpha,
        } => {
            let v = cx.viewport;
            if bbox.x0 + dx - blur < v.x0
                || bbox.y0 + dy - blur < v.y0
                || bbox.x1 + dx + blur > v.x1
                || bbox.y1 + dy + blur > v.y1
            {
                cx.rep
                    .approx("shadow reaching past the edge of the figure kept");
            }
            let dir = dy.atan2(*dx).to_degrees().rem_euclid(360.0);
            let colour = cx.solid(ink, alpha * opacity);
            format!(
                "<{a}effectLst><{a}outerShdw blurRad=\"{}\" dist=\"{}\" dir=\"{}\" algn=\"ctr\" rotWithShape=\"0\">{colour}</{a}outerShdw></{a}effectLst>",
                int(*blur, 0, I32 as i64),
                int(dx.hypot(*dy), 0, I32 as i64),
                int(dir * 60_000.0, 0, 21_599_999) % 21_600_000,
            )
        }
        Effect::Soft { rad } => format!(
            "<{a}effectLst><{a}softEdge rad=\"{}\"/></{a}effectLst>",
            int(*rad, 1, I32 as i64)
        ),
        // Resolved to a shadow by the shape that knows its colour.
        Effect::Glow { .. } => String::new(),
    }
}

fn blend_name(b: usvg::BlendMode) -> String {
    format!("{b}")
}

fn group(
    cx: &mut Ctx,
    g: &usvg::Group,
    m_parent: &Mat,
    st: &State,
    points: &mut usize,
) -> Vec<Item> {
    let m = m_parent.mul(&Mat::from(g.transform()));
    if !m.finite() {
        cx.rep.warn("shape outside the drawable range dropped");
        return Vec::new();
    }
    let mut st = st.clone();
    st.isolated = false;
    let op = f64::from(g.opacity().get());
    if op < 0.999 {
        match under(g) {
            Under::Plain => {}
            Under::Isolated => st.isolated = true,
            Under::Overlapping => cx.rep.approx("group opacity pushed down to children"),
        }
        st.opacity *= op;
    }
    if g.blend_mode() != usvg::BlendMode::Normal {
        cx.rep.warn(&format!(
            "mix-blend-mode {} dropped",
            blend_name(g.blend_mode())
        ));
    }
    if let Some(cp) = g.clip_path() {
        if let Some(region) = clip_region(cx, cp, &m) {
            cx.rep.stat("clip paths applied by cutting the geometry");
            st.clips.push(Rc::new(Clip {
                region,
                viewport: false,
            }));
        }
    }
    if let Some(mask) = g.mask() {
        match mask_region(cx, mask, &m) {
            Some(region) => {
                cx.rep.stat("masks applied as clips");
                st.clips.push(Rc::new(Clip {
                    region,
                    viewport: false,
                }));
            }
            None => cx.rep.warn("mask dropped"),
        }
    }
    if !g.filters().is_empty() {
        let mut ls = Vec::new();
        let many = !leaves(g, &mut ls, 300) || ls.len() > 1;
        if let Some(e) = effect_of(cx, g, &m) {
            if many {
                cx.rep.approx("group filter applied to each child");
            }
            // An object takes one effect: the inner filter wins, and what the
            // outer one did to this part is lost.
            if st.effect.is_some() {
                cx.rep
                    .warn("filter dropped (an outer filter, replaced by an inner one)");
            }
            st.effect = Some(e);
        }
    }

    let name = cx.names.name(g.id());
    let tag = cx.names.tag(g.id()).unwrap_or("g").to_string();
    // A drawn element usvg turned into several nodes (a line and its
    // markers) stays one thing to select.
    let one_element = !matches!(tag.as_str(), "g" | "svg" | "a" | "switch" | "use");
    let keeps = name.is_some() || one_element;
    let deeper = keeps && st.depth < MAX_GROUP_DEPTH;
    if deeper {
        st.depth += 1;
    }
    let mut kids = children(cx, g, &m, &st, points);
    if kids.is_empty() {
        return kids;
    }
    if kids.len() == 1 {
        // One thing inside: it takes this group's name when it has none of
        // its own, and also when it is itself a group: a name wrapped
        // around a ready-made part (`L.group(p, {part: "arrow-1"})` around
        // the engine's "arrow") is the author's name for that part.
        if let Some(n) = &name {
            // A real group inside, not a line that became a group with its
            // markers (that one keeps the name its own element has).
            let inner_group = kids[0].parts.first().is_some_and(|p| p.kind == "group")
                && matches!(
                    g.children(),
                    [usvg::Node::Group(inner)] if cx.names.tag(inner.id()).is_none_or(|t| t == "g")
                );
            if kids[0].auto || inner_group {
                kids[0].rename(n);
            }
        }
        return kids;
    }
    if !keeps {
        return kids;
    }
    if !deeper {
        cx.rep
            .stat(&format!("groups flattened (deeper than {MAX_GROUP_DEPTH})"));
        return kids;
    }
    let auto = name.is_none();
    let name = name.unwrap_or_else(|| auto_name(&tag, 0));
    vec![wrap(cx, kids, &name, auto)]
}

pub(crate) fn auto_name(tag: &str, id: u32) -> String {
    let word = match tag {
        "rect" => "Rectangle",
        "circle" | "ellipse" => "Oval",
        "line" | "polyline" => "Line",
        "image" => "Picture",
        "text" => "Text",
        "g" | "svg" | "a" | "switch" | "use" => "Group",
        _ => "Freeform",
    };
    if id == 0 {
        word.to_string()
    } else {
        format!("{word} {id}")
    }
}

/// A group around `kids`. Its child space is the slide's, so nothing moves
/// when it is ungrouped.
pub(crate) fn wrap(cx: &mut Ctx, kids: Vec<Item>, name: &str, auto: bool) -> Item {
    let (p, a) = (cx.opt.p.clone(), cx.opt.a.clone());
    let mut b = BBox::EMPTY;
    for k in &kids {
        b = b.union(&k.bbox);
    }
    let id = cx.new_id();
    let (x, y) = (
        int(b.x0, -(I32 as i64), I32 as i64),
        int(b.y0, -(I32 as i64), I32 as i64),
    );
    let (w, h) = (int(b.w(), 1, I32 as i64), int(b.h(), 1, I32 as i64));
    let name = if auto && id != 0 && !name.contains(' ') {
        format!("{name} {id}")
    } else {
        name.to_string()
    };
    let pre = format!("<{p}grpSp><{p}nvGrpSpPr><{p}cNvPr id=\"{id}\" name=\"");
    let mut post = format!(
        "\"/><{p}cNvGrpSpPr/><{p}nvPr/></{p}nvGrpSpPr><{p}grpSpPr><{a}xfrm><{a}off x=\"{x}\" y=\"{y}\"/><{a}ext cx=\"{w}\" cy=\"{h}\"/><{a}chOff x=\"{x}\" y=\"{y}\"/><{a}chExt cx=\"{w}\" cy=\"{h}\"/></{a}xfrm></{p}grpSpPr>"
    );
    let mut parts = Vec::new();
    for k in &kids {
        post.push_str(&k.xml());
        for part in &k.parts {
            let mut part = part.clone();
            part.depth += 1;
            parts.push(part);
        }
    }
    post.push_str(&format!("</{p}grpSp>"));
    cx.rep.stat("groups");
    let mut item = Item::new(pre, name, post, b, id, "group", auto);
    item.parts.extend(parts);
    if cx.opt.loose {
        item.kids = Some(kids);
    }
    item
}

// ---- clips and masks ----

/// The subpaths as rings; None past `budget` points, before more are made,
/// and None for rings whose edges cross each other more than
/// `geom::CROSSINGS_MAX` times: every boolean of them (a fill rule, a clip,
/// a stroke's outline) makes a vertex at each crossing, and a path that
/// zigzags across itself has a crossing for nearly every pair of its
/// edges (one of 1,200 points took 130 MiB). Each caller says such a path
/// is too large to cut, as it says of one with too many points.
fn rings_of(segs: &[Seg], tol: f64, budget: usize) -> Option<Vec<Ring>> {
    let rings: Vec<Ring> = flatten(segs, tol, budget)?
        .into_iter()
        .map(|p| p.pts)
        .collect();
    (!crate::geom::crosses_too_often(&rings)).then_some(rings)
}

fn rule_of(f: Option<&usvg::Fill>) -> Rule {
    match f.map(usvg::Fill::rule) {
        Some(usvg::FillRule::EvenOdd) => Rule::EvenOdd,
        _ => Rule::NonZero,
    }
}

/// What the shapes under `g` cover, as one region. Err(why) when one of
/// them cannot be a clip.
fn covered(cx: &mut Ctx, g: &usvg::Group, m: &Mat, depth: u32) -> Result<Region, &'static str> {
    if depth > 16 {
        return Err("clip-path dropped (geometry could not be cut)");
    }
    let mut reg = Region::empty();
    for n in g.children() {
        match n {
            usvg::Node::Group(g) => {
                let mg = m.mul(&Mat::from(g.transform()));
                let mut r = covered(cx, g, &mg, depth + 1)?;
                if let Some(cp) = g.clip_path() {
                    match clip_region(cx, cp, &mg) {
                        Some(c) => r = r.and(&c),
                        None => return Err("clip-path dropped (geometry could not be cut)"),
                    }
                }
                reg = reg.or(&r);
            }
            usvg::Node::Path(p) => {
                if !p.is_visible() {
                    continue;
                }
                if p.data().len() > cx.room() {
                    return Err("clip-path dropped (object too large to cut)");
                }
                let Some(segs) = segs_of(p.data(), m) else {
                    return Err("clip-path dropped (geometry could not be cut)");
                };
                let Some(rings) = rings_of(&segs, cx.tol, cx.room()) else {
                    return Err("clip-path dropped (object too large to cut)");
                };
                let n: usize = rings.iter().map(Vec::len).sum();
                if !cx.afford(n + reg.points()) {
                    return Err("clip-path dropped (object too large to cut)");
                }
                reg = reg.or(&Region::of(&rings, rule_of(p.fill())));
            }
            usvg::Node::Text(_) => return Err("clip-path dropped (text in a clip path)"),
            usvg::Node::Image(_) => {}
        }
    }
    Ok(reg)
}

/// A clip path as a region on the slide; `m` maps the clipped element's
/// user space to the slide. None (counted) when it cannot be one.
fn clip_region(cx: &mut Ctx, cp: &usvg::ClipPath, m: &Mat) -> Option<Region> {
    let mc = m.mul(&Mat::from(cp.transform()));
    let mut reg = match covered(cx, cp.root(), &mc, 0) {
        Ok(r) => r,
        Err(why) => {
            cx.rep.warn(why);
            return None;
        }
    };
    if let Some(inner) = cp.clip_path() {
        reg = reg.and(&clip_region(cx, inner, m)?);
    }
    Some(reg)
}

/// How much a paint lets through in a mask: Some(true) all, Some(false)
/// none, None anything between (the mask is then a real fade).
fn coverage(paint: &usvg::Paint, opacity: f64, alpha: bool) -> Option<Option<bool>> {
    // outer None: not exact; inner None: paints nothing
    if opacity < 0.999 {
        return if opacity <= 0.0 { Some(None) } else { None };
    }
    let colour = |c: &usvg::Color| -> Option<bool> {
        if alpha {
            return Some(true);
        }
        match (c.red, c.green, c.blue) {
            (255, 255, 255) => Some(true),
            (0, 0, 0) => Some(false),
            _ => None,
        }
    };
    let stops = |ss: &[usvg::Stop]| -> Option<Option<bool>> {
        let mut seen: Option<bool> = None;
        for s in ss {
            if s.opacity().get() < 0.999 {
                return None;
            }
            let v = colour(&s.color())?;
            if seen.is_some_and(|x| x != v) {
                return None;
            }
            seen = Some(v);
        }
        seen.map(Some)
    };
    match paint {
        usvg::Paint::Color(c) => colour(c).map(Some),
        usvg::Paint::LinearGradient(g) => stops(g.stops()),
        usvg::Paint::RadialGradient(g) => stops(g.stops()),
        usvg::Paint::Pattern(_) => None,
    }
}

fn mask_paint(
    cx: &mut Ctx,
    g: &usvg::Group,
    m: &Mat,
    alpha: bool,
    mut reg: Region,
    depth: u32,
) -> Option<Region> {
    if depth > 8 {
        return None;
    }
    for n in g.children() {
        match n {
            usvg::Node::Group(g) => {
                if g.opacity().get() < 0.999
                    || g.clip_path().is_some()
                    || g.mask().is_some()
                    || !g.filters().is_empty()
                {
                    return None;
                }
                reg = mask_paint(
                    cx,
                    g,
                    &m.mul(&Mat::from(g.transform())),
                    alpha,
                    reg,
                    depth + 1,
                )?;
            }
            usvg::Node::Path(p) => {
                if !p.is_visible() {
                    continue;
                }
                if p.stroke().is_some() {
                    return None;
                }
                let Some(f) = p.fill() else { continue };
                let Some(white) = coverage(f.paint(), f64::from(f.opacity().get()), alpha)? else {
                    continue;
                };
                if p.data().len() > cx.room() {
                    return None;
                }
                let segs = segs_of(p.data(), m)?;
                let rings = rings_of(&segs, cx.tol, cx.room())?;
                let n: usize = rings.iter().map(Vec::len).sum();
                if !cx.afford(n + reg.points()) {
                    return None;
                }
                let shape = Region::of(&rings, rule_of(Some(f)));
                reg = if white {
                    reg.or(&shape)
                } else {
                    reg.minus(&shape)
                };
            }
            _ => return None,
        }
    }
    Some(reg)
}

/// A mask as a region, when it is a clip in disguise: its content is
/// shapes painted with full coverage or none (luminance: opaque white or
/// black; alpha: any opaque paint).
fn mask_region(cx: &mut Ctx, mask: &usvg::Mask, m: &Mat) -> Option<Region> {
    if mask.mask().is_some() {
        return None;
    }
    let alpha = mask.kind() == usvg::MaskType::Alpha;
    let r = mask.rect();
    let (x0, y0, x1, y1) = (
        f64::from(r.left()),
        f64::from(r.top()),
        f64::from(r.right()),
        f64::from(r.bottom()),
    );
    let corners: Ring = vec![
        m.apply(x0, y0),
        m.apply(x1, y0),
        m.apply(x1, y1),
        m.apply(x0, y1),
    ];
    let frame = Region::of(&[corners], Rule::NonZero);
    let reg = mask_paint(cx, mask.root(), m, alpha, Region::empty(), 0)?;
    Some(frame.and(&reg))
}

/// How the quadrilateral `corners` lies against every clip in force. A
/// crossing of the figure's edge and of a clip path are told apart.
pub(crate) fn box_clip(cx: &mut Ctx, st: &State, corners: &[[f64; 2]; 4]) -> (Side, bool) {
    let mut b = BBox::EMPTY;
    for c in corners {
        b.add(*c);
    }
    let mut crossing_viewport = false;
    let mut crossing = false;
    for clip in &st.clips {
        let side = if let Some(r) = clip.region.rect {
            if b.inside(&r) {
                Side::Inside
            } else if !b.overlaps(&r) {
                Side::Outside
            } else {
                Side::Crossing
            }
        } else if !b.overlaps(&clip.region.bbox) {
            Side::Outside
        } else if !cx.afford(clip.region.points() + 4) {
            Side::Crossing
        } else {
            let quad = Region::of(&[corners.to_vec()], Rule::NonZero);
            let cut = quad.and(&clip.region);
            if same_area(cut.area(), quad.area(), &b, cx.tol) {
                Side::Inside
            } else if cut.area() <= quad.area() * 1e-6 {
                Side::Outside
            } else {
                Side::Crossing
            }
        };
        match side {
            Side::Outside => return (Side::Outside, clip.viewport),
            Side::Crossing if clip.viewport => crossing_viewport = true,
            Side::Crossing => crossing = true,
            Side::Inside => {}
        }
    }
    if crossing {
        (Side::Crossing, false)
    } else if crossing_viewport {
        (Side::Crossing, true)
    } else {
        (Side::Inside, false)
    }
}

// ---- paths ----

enum Geo {
    /// The path as drawn: curves kept.
    Curves(Vec<Seg>),
    /// Rebuilt as polygons (a clip cut it, or its fill rule needed it).
    Cut(Region),
}

/// The geometry of a region to fill after every clip in force: the
/// original `segs` when no clip changes it, polygons when one does, None
/// when nothing is left. `region` is built on first need.
fn clipped(
    cx: &mut Ctx,
    st: &State,
    segs: &[Seg],
    bbox: &BBox,
    rule: Rule,
    grow: f64,
    what: &str,
) -> Option<Geo> {
    let reach = bbox.grow(grow);
    let mut region: Option<Region> = None;
    for clip in &st.clips {
        if let Some(r) = clip.region.rect {
            if reach.inside(&r) {
                continue;
            }
        }
        if !reach.overlaps(&clip.region.bbox) {
            return None;
        }
        let have = match &region {
            Some(r) => r.clone(),
            None => {
                let rings = rings_of(segs, cx.tol, cx.room());
                let n: usize = rings
                    .as_ref()
                    .map_or(usize::MAX, |r| r.iter().map(Vec::len).sum());
                let Some(rings) = rings.filter(|_| cx.afford(n)) else {
                    cx.rep.warn(if clip.viewport {
                        "object too large to cut at the viewport, drawn whole"
                    } else {
                        "clip-path dropped (object too large to cut)"
                    });
                    continue;
                };
                Region::of(&rings, rule)
            }
        };
        if !cx.afford(have.points() + clip.region.points()) {
            cx.rep.warn(if clip.viewport {
                "object too large to cut at the viewport, drawn whole"
            } else {
                "clip-path dropped (object too large to cut)"
            });
            continue;
        }
        let cut = have.and(&clip.region);
        if same_area(cut.area(), have.area(), &have.bbox, cx.tol) {
            // The clip leaves it whole: keep what there was.
            if region.is_some() {
                region = Some(have);
            }
            continue;
        }
        if cut.is_empty() || cut.area() <= 1.0 {
            return None;
        }
        if clip.viewport {
            cx.rep
                .stat(&format!("{what} cut at the edge of the figure"));
        }
        region = Some(cut);
    }
    Some(match region {
        Some(r) => Geo::Cut(r),
        None => Geo::Curves(segs.to_vec()),
    })
}

fn geom_xml(cx: &Ctx, segs: &[Seg], b: &BBox) -> String {
    let a = &cx.opt.a;
    let (w, h) = (int(b.w(), 1, I32 as i64), int(b.h(), 1, I32 as i64));
    let mut s = String::with_capacity(64 * segs.len() + 200);
    s.push_str(&format!(
        "<{a}custGeom><{a}avLst/><{a}gdLst/><{a}ahLst/><{a}cxnLst/><{a}rect l=\"0\" t=\"0\" r=\"r\" b=\"b\"/><{a}pathLst><{a}path w=\"{w}\" h=\"{h}\">"
    ));
    // A curve's handles may lie outside the box of the curve itself, so a
    // point may be below zero or past the path's size.
    let lim = I32 as i64;
    let pt = |p: &[f64; 2]| -> String {
        format!(
            "<{a}pt x=\"{}\" y=\"{}\"/>",
            int(p[0] - b.x0, -lim, lim),
            int(p[1] - b.y0, -lim, lim)
        )
    };
    for seg in segs {
        match seg {
            Seg::Move(p) => s.push_str(&format!("<{a}moveTo>{}</{a}moveTo>", pt(p))),
            Seg::Line(p) => s.push_str(&format!("<{a}lnTo>{}</{a}lnTo>", pt(p))),
            Seg::Cubic(c1, c2, p) => s.push_str(&format!(
                "<{a}cubicBezTo>{}{}{}</{a}cubicBezTo>",
                pt(c1),
                pt(c2),
                pt(p)
            )),
            Seg::Close => s.push_str(&format!("<{a}close/>")),
        }
    }
    s.push_str(&format!("</{a}path></{a}pathLst></{a}custGeom>"));
    s
}

/// Control points may lie outside the drawn curve's box; the freeform's
/// own box must hold them, or their coordinates would be negative.
fn points_bbox(segs: &[Seg]) -> BBox {
    let mut b = BBox::EMPTY;
    for s in segs {
        match s {
            Seg::Move(p) | Seg::Line(p) => b.add(*p),
            Seg::Cubic(c1, c2, p) => {
                b.add(*c1);
                b.add(*c2);
                b.add(*p);
            }
            Seg::Close => {}
        }
    }
    b
}

fn in_range(b: &BBox) -> bool {
    b.finite() && b.x0.abs() < I32 && b.y0.abs() < I32 && b.x1.abs() < I32 && b.y1.abs() < I32
}

/// A shape's own box when it is not the box of its points: centred at
/// `c`, `w` × `h`, turned by `rot` radians (see `radial_frame`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Turned {
    c: [f64; 2],
    w: f64,
    h: f64,
    rot: f64,
}

impl Turned {
    fn gbox(&self) -> GBox {
        GBox::turned(self.c, self.w, self.h, self.rot)
    }
}

struct Sp<'a> {
    segs: &'a [Seg],
    fill: String,
    line: String,
    effect: String,
    name: String,
    auto: bool,
    frame: Option<Turned>,
}

fn sp(cx: &mut Ctx, s: Sp, points: &mut usize) -> Option<Item> {
    let (p, a) = (cx.opt.p.clone(), cx.opt.a.clone());
    let drawn = segs_bbox(s.segs);
    // A freeform's own box is the box of the curve as drawn, not of its
    // handles: that is the box PowerPoint lays a gradient over, and with the
    // frame set to it LibreOffice (which takes the frame) agrees (measured
    // with svgr-linprobe.pptx). In a frame of its own the points are written
    // in the frame's space, and two corner marks hold the path's extent to
    // the frame.
    let local: Vec<Seg>;
    let (segs, b, rot) = match &s.frame {
        None => (s.segs, drawn, 0.0),
        Some(f) => {
            let (cr, sr) = ((-f.rot).cos(), (-f.rot).sin());
            let to =
                Mat([cr, sr, -sr, cr, f.w / 2.0, f.h / 2.0]).mul(&Mat::translate(-f.c[0], -f.c[1]));
            let mut v: Vec<Seg> = s
                .segs
                .iter()
                .map(|seg| match *seg {
                    Seg::Move(q) => Seg::Move(to.apply(q[0], q[1])),
                    Seg::Line(q) => Seg::Line(to.apply(q[0], q[1])),
                    Seg::Cubic(c1, c2, q) => Seg::Cubic(
                        to.apply(c1[0], c1[1]),
                        to.apply(c2[0], c2[1]),
                        to.apply(q[0], q[1]),
                    ),
                    Seg::Close => Seg::Close,
                })
                .collect();
            // One EMU across: a mark with no area is left out of the box
            // PowerPoint measures.
            v.extend([
                Seg::Move([0.0, 0.0]),
                Seg::Line([1.0, 0.0]),
                Seg::Line([0.0, 1.0]),
                Seg::Close,
                Seg::Move([f.w, f.h]),
                Seg::Line([f.w - 1.0, f.h]),
                Seg::Line([f.w, f.h - 1.0]),
                Seg::Close,
            ]);
            local = v;
            let off = [f.c[0] - f.w / 2.0, f.c[1] - f.h / 2.0];
            (
                &local[..],
                BBox::of(off[0], off[1], off[0] + f.w, off[1] + f.h),
                f.rot,
            )
        }
    };
    if b.is_empty() || !in_range(&b) || !in_range(&points_bbox(segs)) {
        cx.rep.warn("shape outside the drawable range dropped");
        return None;
    }
    if segs.len() > PATH_POINTS {
        cx.rep.warn("path with too many points dropped");
        return None;
    }
    *points += segs.len();
    if !cx.object("shapes") {
        return None;
    }
    let id = cx.new_id();
    let name = if s.auto {
        format!("{} {id}", s.name)
    } else {
        s.name
    };
    let geom = match &s.frame {
        None => geom_xml(cx, segs, &b),
        Some(f) => geom_xml(cx, segs, &BBox::of(0.0, 0.0, f.w, f.h)),
    };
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
        "\"/><{p}cNvSpPr/><{p}nvPr/></{p}nvSpPr><{p}spPr><{a}xfrm{rot_attr}><{a}off x=\"{}\" y=\"{}\"/><{a}ext cx=\"{}\" cy=\"{}\"/></{a}xfrm>{geom}{}{}{}</{p}spPr></{p}sp>",
        int(b.x0, -(I32 as i64), I32 as i64),
        int(b.y0, -(I32 as i64), I32 as i64),
        int(b.w(), 1, I32 as i64),
        int(b.h(), 1, I32 as i64),
        s.fill,
        s.line,
        s.effect,
    );
    Some(Item::new(pre, name, post, drawn, id, "shape", s.auto))
}

/// What a radially filled shape needs so that PowerPoint and LibreOffice
/// lay the gradient over the same box.
pub(crate) enum Radial {
    /// The shape's own box serves.
    Own,
    /// This frame does: the shape's box, grown to hold the gradient's
    /// centre, with two corner marks that make it the box of the path.
    Frame(Turned),
    /// No box does (the gradient is no circle on the slide, or its centre
    /// is far from the shape): the writer counts the approximation.
    Uneven,
}

/// Both programs draw a radial gradient as a circle that reaches the
/// farthest corner of the shape's box. A gradient centred outside its shape
/// needs a larger box, one that holds the centre: PowerPoint takes the box
/// of what the path draws, so two corner marks one EMU across (too small
/// to see, real enough to count; a mark with no area is ignored) hold the
/// path's extent to that frame, which is the box LibreOffice takes anyway.
fn radial_frame(g: &usvg::RadialGradient, m: &Mat, segs: &[Seg]) -> Radial {
    let own = segs_bbox(segs);
    if own.is_empty() || !(own.w() > 0.0 && own.h() > 0.0) {
        return Radial::Uneven;
    }
    let to = m.mul(&Mat::from(g.transform()));
    let r = f64::from(g.r().get());
    let c = to.apply(f64::from(g.cx()), f64::from(g.cy()));
    let (a, b, cc, d) = (to.0[0] * r, to.0[1] * r, to.0[2] * r, to.0[3] * r);
    let pp = (a * a + b * b + cc * cc + d * d) / 2.0;
    let qq = (pp * pp - (a * d - b * cc).powi(2)).max(0.0).sqrt();
    let (s1, s2) = ((pp + qq).sqrt(), (pp - qq).max(0.0).sqrt());
    let round = s2 > 0.0 && s1.is_finite() && s1 <= 1.02 * s2;
    if !round || !c[0].is_finite() || !c[1].is_finite() {
        return Radial::Uneven;
    }
    let inside = c[0] >= own.x0 && c[0] <= own.x1 && c[1] >= own.y0 && c[1] <= own.y1;
    if inside {
        return Radial::Own;
    }
    let mut frame = own;
    frame.add(c);
    // A frame many times the shape (a gradient centred far away) is no
    // shape a person can handle.
    if frame.w() * frame.h() > 25.0 * own.w() * own.h() {
        return Radial::Uneven;
    }
    Radial::Frame(Turned {
        c: [(frame.x0 + frame.x1) / 2.0, (frame.y0 + frame.y1) / 2.0],
        w: frame.w(),
        h: frame.h(),
        rot: 0.0,
    })
}

/// Whether a paint lets some of what is under it through by itself.
fn see_through(paint: &usvg::Paint) -> bool {
    let stops = |ss: &[usvg::Stop]| ss.iter().any(|s| s.opacity().get() < 0.999);
    match paint {
        usvg::Paint::Color(_) => false,
        usvg::Paint::LinearGradient(g) => stops(g.stops()),
        usvg::Paint::RadialGradient(g) => stops(g.stops()),
        usvg::Paint::Pattern(_) => true,
    }
}

fn no_line(cx: &Ctx) -> String {
    let a = &cx.opt.a;
    format!("<{a}ln><{a}noFill/></{a}ln>")
}

fn no_fill(cx: &Ctx) -> String {
    format!("<{}noFill/>", cx.opt.a)
}

/// A path's shapes. One that glows (its own blur under it) and is not one
/// plain colour gets what the SVG asks for: a blurred copy of each of its
/// shapes, under them. PowerPoint draws that blur as a Gaussian of a third
/// of its radius (measured, svgr-blurcal.pptx); LibreOffice draws no blur,
/// so there the copy is hidden under the shape and the glow is missing.
fn path(cx: &mut Ctx, p: &usvg::Path, m: &Mat, st: &State, points: &mut usize) -> Vec<Item> {
    let blur = match &st.effect {
        Some(Effect::Glow { blur }) if plain_ink(cx, p).is_none() => *blur,
        _ => return path_shapes(cx, p, m, st, points),
    };
    let mut sharp = st.clone();
    sharp.effect = None;
    let before = *points;
    let made = path_shapes(cx, p, m, &sharp, points);
    if made.is_empty() {
        return made;
    }
    // The copies hold the same points again: the figure's budget counts them.
    *points += *points - before;
    // `blur` is twice the standard deviation in EMU; the radius is three times it.
    let under: Option<Vec<Item>> = made.iter().map(|i| i.blurred(cx, 1.5 * blur)).collect();
    match under {
        Some(mut all) => {
            all.extend(made);
            all
        }
        None => {
            cx.rep.warn("glow filter (blur + merge) dropped");
            made
        }
    }
}

fn path_shapes(cx: &mut Ctx, p: &usvg::Path, m: &Mat, st: &State, points: &mut usize) -> Vec<Item> {
    if !p.is_visible() || (p.fill().is_none() && p.stroke().is_none()) {
        return Vec::new();
    }
    // Refused before any copy is flattened: a path's curves may become 200
    // points each, and one freeform holds `PATH_POINTS` at most anyway.
    if p.data().len() > PATH_POINTS {
        cx.rep.warn("path with too many points dropped");
        return Vec::new();
    }
    let Some(segs) = segs_of(p.data(), m) else {
        cx.rep.warn("shape outside the drawable range dropped");
        return Vec::new();
    };
    let bbox = segs_bbox(&segs);
    if bbox.is_empty() || !in_range(&bbox) {
        cx.rep.warn("shape outside the drawable range dropped");
        return Vec::new();
    }
    let tag = cx.names.tag(p.id()).unwrap_or("path").to_string();
    let (name, auto) = match cx.names.name(p.id()) {
        Some(n) => (n, false),
        None => (auto_name(&tag, 0), true),
    };
    let scale = m.scale_factor();
    let effect = st.effect.clone();

    // The fill: what it covers, after its fill rule and every clip.
    let mut fill_geo: Option<Geo> = None;
    if let Some(f) = p.fill() {
        let rule = rule_of(Some(f));
        let mut segs_f = Geo::Curves(segs.clone());
        if rule == Rule::NonZero {
            let rings = rings_of(&segs, cx.tol, cx.room() / 2);
            let n: usize = rings
                .as_ref()
                .map_or(usize::MAX, |r| r.iter().map(Vec::len).sum());
            let rings = rings.unwrap_or_default();
            if rings.len() > 1 || n > 4 {
                if n != usize::MAX && cx.afford(2 * n) {
                    let nz = Region::of(&rings, Rule::NonZero);
                    let eo = Region::of(&rings, Rule::EvenOdd);
                    // PowerPoint fills a freeform by even-odd alternation.
                    if !same_area(nz.area(), eo.area(), &bbox, cx.tol) {
                        cx.rep.stat("fills rebuilt for their fill-rule");
                        segs_f = Geo::Cut(nz);
                    }
                } else {
                    cx.rep.approx(
                        "fill-rule nonzero: path too large to check, overlaps drawn even-odd",
                    );
                }
            }
        }
        fill_geo = match segs_f {
            Geo::Curves(s) => clipped(cx, st, &s, &bbox, rule, 0.0, "shapes"),
            Geo::Cut(r) => {
                let s = r.segs();
                match clipped(cx, st, &s, &r.bbox, Rule::EvenOdd, 0.0, "shapes") {
                    Some(Geo::Curves(_)) => Some(Geo::Cut(r)),
                    other => other,
                }
            }
        };
    }

    // The stroke: a live line when nothing cuts it and it keeps one width,
    // else its outline as a filled shape.
    let mut live_stroke = false;
    let mut stroke_cut: Option<Region> = None;
    if let Some(s) = p.stroke() {
        let (sx, sy, ..) = m.decompose();
        let miter = if matches!(
            s.linejoin(),
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip
        ) {
            f64::from(s.miterlimit().get()).max(1.0)
        } else {
            1.0
        };
        let reach = f64::from(s.width().get()) * sx.max(sy) / 2.0 * miter.max(1.5);
        let reach_box = bbox.grow(reach);
        let touched = st.clips.iter().any(|c| match c.region.rect {
            Some(r) => !reach_box.inside(&r),
            None => true,
        });
        let split = st.isolated && p.fill().is_some() && s.opacity().get() >= 0.999;
        // A see-through stroke in an opacity group shows the fill under its
        // inner half, blended before the group fades; pushed down to the
        // fill and the line, each fades alone and the overlap looks different.
        if st.isolated && p.fill().is_some() && (!split || see_through(s.paint())) {
            cx.rep.approx("group opacity pushed down to children");
        }
        if !touched && m.uniform() && !split {
            live_stroke = true;
        } else {
            let res = (scale / 2000.0).clamp(0.01, 1.0e4) as f32;
            // Each dash is an outline of four points at least: a pattern that
            // cuts the path into more dashes than one object may have points
            // is refused before tiny-skia makes them (it allows a million).
            let room = cx.room();
            let dashes_fit = s
                .dasharray()
                .is_none_or(|d| dash_count(p.data(), d) <= room as f64);
            // Err: more points than one object may cut, found before they
            // are made; Ok(None): nothing to draw.
            let outline: Result<Option<Vec<Ring>>, ()> = if !dashes_fit {
                Err(())
            } else {
                match stroke_outline(p.data(), s, res) {
                    None => Ok(None),
                    Some(o) if o.len() > room => Err(()),
                    Some(o) => match segs_of(&o, m) {
                        None => Ok(None),
                        Some(os) => rings_of(&os, cx.tol, room).map(Some).ok_or(()),
                    },
                }
            };
            let n: usize = match &outline {
                Ok(Some(r)) => r.iter().map(Vec::len).sum(),
                _ => usize::MAX,
            };
            match outline {
                Ok(Some(rings)) if cx.afford(n) => {
                    let whole = Region::of(&rings, Rule::NonZero);
                    let os = whole.segs();
                    match clipped(cx, st, &os, &whole.bbox, Rule::EvenOdd, 0.0, "strokes") {
                        None => {}
                        Some(Geo::Cut(r)) => {
                            cx.rep.stat("strokes cut exactly (drawn as shapes)");
                            stroke_cut = Some(r);
                        }
                        Some(Geo::Curves(_)) if m.uniform() && !split => live_stroke = true,
                        Some(Geo::Curves(_)) => {
                            cx.rep.stat(if split {
                                "strokes cut exactly (drawn as shapes)"
                            } else {
                                "strokes drawn as shapes (stretched unevenly)"
                            });
                            stroke_cut = Some(whole);
                        }
                    }
                }
                Ok(Some(_)) | Err(()) => {
                    cx.rep.warn("clip-path dropped (object too large to cut)");
                    live_stroke = true;
                }
                Ok(None) => {}
            }
        }
        if split {
            // Inside an opacity group the stroke hides the fill under it:
            // the fill is cut back to what the stroke leaves.
            if let (Some(sr), Some(geo)) = (&stroke_cut, fill_geo.take()) {
                let fr = match &geo {
                    Geo::Cut(r) => Some(r.clone()),
                    Geo::Curves(s) => {
                        rings_of(s, cx.tol, cx.room()).map(|r| Region::of(&r, rule_of(p.fill())))
                    }
                };
                match fr {
                    Some(fr) if cx.afford(fr.points() + sr.points()) => {
                        let rest = fr.minus(sr);
                        fill_geo = (!rest.is_empty()).then_some(Geo::Cut(rest));
                    }
                    _ => {
                        cx.rep.approx("group opacity pushed down to children");
                        fill_geo = Some(geo);
                    }
                }
            }
        }
    }

    // Write: one shape when the fill and a live line share the drawn path.
    let fill_xml = |cx: &mut Ctx, b: &BBox| -> String {
        match p.fill() {
            Some(f) => cx.fill_xml(f.paint(), st.opacity * f64::from(f.opacity().get()), m, b),
            None => no_fill(cx),
        }
    };
    let effect_for = |cx: &mut Ctx, b: &BBox| -> String {
        match &effect {
            // Only a shape in one plain colour comes here with a glow (see
            // `path`): its glow is a shadow of that colour.
            Some(Effect::Glow { blur }) => match plain_ink(cx, p) {
                Some((ink, alpha)) => {
                    cx.rep.stat("glows -> a shadow of the shape's colour");
                    let shadow = Effect::Shadow {
                        dx: 0.0,
                        dy: 0.0,
                        blur: *blur,
                        ink,
                        alpha,
                    };
                    effect_xml(cx, &shadow, st.opacity, b)
                }
                None => {
                    cx.rep.warn("glow filter (blur + merge) dropped");
                    String::new()
                }
            },
            Some(e) => effect_xml(cx, e, st.opacity, b),
            None => String::new(),
        }
    };
    let mut made: Vec<Item> = Vec::new();
    let stroke_first = p.paint_order() == usvg::PaintOrder::StrokeAndFill;
    let line_live = |cx: &mut Ctx| -> String {
        match p.stroke() {
            Some(s) if live_stroke => cx.line_xml(s, st.opacity, scale, m, &bbox),
            _ => no_line(cx),
        }
    };

    let fill_curves = matches!(fill_geo, Some(Geo::Curves(_)));
    // A radial gradient that the shape's own box would distort gets a
    // frame of its own; a line on the same path is then a shape apart.
    let radial = match (p.fill().map(usvg::Fill::paint), &fill_geo) {
        (Some(usvg::Paint::RadialGradient(g)), Some(Geo::Curves(sg))) => {
            Some(radial_frame(g, m, sg))
        }
        (Some(usvg::Paint::RadialGradient(g)), Some(Geo::Cut(r))) => {
            Some(radial_frame(g, m, &r.segs()))
        }
        _ => None,
    };
    let framed: Option<Turned> = match radial {
        Some(Radial::Frame(f)) => Some(f),
        _ => None,
    };
    if framed.is_some() {
        cx.rep
            .stat("radial gradients given a frame both programs measure alike");
    }

    // A rectangle, an oval or a straight line the SVG drew as one stays
    // one in PowerPoint, when nothing cut it.
    let fill_whole = p.fill().is_none() || fill_curves;
    let stroke_whole = p.stroke().is_none() || live_stroke;
    let ordered = !(stroke_first && p.fill().is_some() && p.stroke().is_some());
    if fill_whole && stroke_whole && ordered && framed.is_none() {
        if let Some(pre) = preset(cx, p, m, &tag, &segs) {
            let g = GBox::turned(pre.c, pre.w.max(1.0), pre.h.max(1.0), pre.rot);
            let is_line = matches!(pre.prst, Prst::Line { .. });
            let fill = match p.fill() {
                Some(f) if !is_line => {
                    cx.fill_in(f.paint(), st.opacity * f64::from(f.opacity().get()), m, &g)
                }
                _ if is_line => String::new(),
                _ => no_fill(cx),
            };
            let line = match p.stroke() {
                Some(s) => cx.line_in(s, st.opacity, scale, m, &g),
                None => no_line(cx),
            };
            let eff = effect_for(cx, &bbox);
            return preset_sp(cx, &pre, &fill, &line, &eff, &name, auto, &bbox)
                .into_iter()
                .collect();
        }
    }

    if fill_curves && live_stroke && !stroke_first && framed.is_none() {
        let fill = fill_xml(cx, &bbox);
        let line = line_live(cx);
        let eff = effect_for(cx, &bbox);
        made.extend(sp(
            cx,
            Sp {
                segs: &segs,
                fill,
                line,
                effect: eff,
                name: name.clone(),
                auto,
                frame: None,
            },
            points,
        ));
    } else {
        let mut fill_item = None;
        let fill_in_frame = |cx: &mut Ctx, f: &Turned| -> String {
            match p.fill() {
                Some(fl) => cx.fill_in(
                    fl.paint(),
                    st.opacity * f64::from(fl.opacity().get()),
                    m,
                    &f.gbox(),
                ),
                None => no_fill(cx),
            }
        };
        match &fill_geo {
            Some(Geo::Curves(s)) => {
                let fill = match &framed {
                    Some(f) => fill_in_frame(cx, f),
                    None => fill_xml(cx, &bbox),
                };
                let line = no_line(cx);
                let eff = effect_for(cx, &bbox);
                fill_item = sp(
                    cx,
                    Sp {
                        segs: s,
                        fill,
                        line,
                        effect: eff,
                        name: name.clone(),
                        auto,
                        frame: framed,
                    },
                    points,
                );
            }
            Some(Geo::Cut(r)) => {
                let s = r.segs();
                let fill = match &framed {
                    Some(f) => fill_in_frame(cx, f),
                    None => fill_xml(cx, &r.bbox),
                };
                let line = no_line(cx);
                let eff = effect_for(cx, &r.bbox);
                fill_item = sp(
                    cx,
                    Sp {
                        segs: &s,
                        fill,
                        line,
                        effect: eff,
                        name: name.clone(),
                        auto,
                        frame: framed,
                    },
                    points,
                );
            }
            None => {}
        }
        let mut stroke_item = None;
        if let Some(s) = p.stroke() {
            let (stroke_name, stroke_auto) = if fill_item.is_some() {
                (format!("{name} (line)"), auto)
            } else {
                (name.clone(), auto)
            };
            if live_stroke {
                let fill = no_fill(cx);
                let line = cx.line_xml(s, st.opacity, scale, m, &bbox);
                let eff = if fill_item.is_none() {
                    effect_for(cx, &bbox)
                } else {
                    String::new()
                };
                stroke_item = sp(
                    cx,
                    Sp {
                        segs: &segs,
                        fill,
                        line,
                        effect: eff,
                        name: stroke_name,
                        auto: stroke_auto,
                        frame: None,
                    },
                    points,
                );
            } else if let Some(r) = &stroke_cut {
                let os = r.segs();
                let fill = cx.fill_xml(
                    s.paint(),
                    st.opacity * f64::from(s.opacity().get()),
                    m,
                    &r.bbox,
                );
                let line = no_line(cx);
                let eff = if fill_item.is_none() {
                    effect_for(cx, &r.bbox)
                } else {
                    String::new()
                };
                stroke_item = sp(
                    cx,
                    Sp {
                        segs: &os,
                        fill,
                        line,
                        effect: eff,
                        name: stroke_name,
                        auto: stroke_auto,
                        frame: None,
                    },
                    points,
                );
            }
        }
        if stroke_first {
            made.extend(stroke_item);
            made.extend(fill_item);
        } else {
            made.extend(fill_item);
            made.extend(stroke_item);
        }
    }
    if made.len() > 1 {
        return vec![wrap(cx, made, &name, auto)];
    }
    made
}

// ---- preset shapes ----

enum Prst {
    Rect,
    /// A rounded rectangle; the corner radius as PowerPoint's `adj`.
    Round(i64),
    Ellipse,
    Line {
        flip_h: bool,
        flip_v: bool,
    },
}

struct Preset {
    prst: Prst,
    /// Centre, size and turn of the shape's own box on the slide.
    c: [f64; 2],
    w: f64,
    h: f64,
    rot: f64,
}

/// The preset shape this path is, when the SVG drew it as a `<rect>`,
/// `<circle>`, `<ellipse>` or `<line>` and its transform keeps it one.
fn preset(cx: &Ctx, p: &usvg::Path, m: &Mat, tag: &str, segs: &[Seg]) -> Option<Preset> {
    if tag == "line" {
        let [Seg::Move(a), Seg::Line(b)] = segs else {
            return None;
        };
        p.stroke()?;
        return Some(Preset {
            prst: Prst::Line {
                flip_h: b[0] < a[0],
                flip_v: b[1] < a[1],
            },
            c: [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
            w: (b[0] - a[0]).abs(),
            h: (b[1] - a[1]).abs(),
            rot: 0.0,
        });
    }
    if !matches!(tag, "rect" | "circle" | "ellipse") {
        return None;
    }
    // Where a dash pattern starts on a preset's outline is PowerPoint's
    // choice; the drawn path keeps the SVG's.
    if p.stroke().is_some_and(|s| s.dasharray().is_some()) {
        return None;
    }
    let (sx, sy, rot, shear_ok, _) = m.decompose();
    if !shear_ok {
        return None;
    }
    let b = p.data().bounds();
    let (lw, lh) = (f64::from(b.width()), f64::from(b.height()));
    if !(lw > 0.0 && lh > 0.0) {
        return None;
    }
    let c = m.apply(
        f64::from(b.left()) + lw / 2.0,
        f64::from(b.top()) + lh / 2.0,
    );
    let (w, h) = (lw * sx, lh * sy);
    let square = matches!(
        segs,
        [
            Seg::Move(_),
            Seg::Line(_),
            Seg::Line(_),
            Seg::Line(_),
            Seg::Close
        ] | [
            Seg::Move(_),
            Seg::Line(_),
            Seg::Line(_),
            Seg::Line(_),
            Seg::Line(_),
            Seg::Close
        ]
    );
    let prst = match tag {
        "rect" => match cx.names.round(p.id()) {
            Round::No if square => Prst::Rect,
            Round::Radius(rx, ry) => {
                // SVG: a missing radius takes the other; each at most half a side.
                let rx0 = rx.or(ry).unwrap_or(0.0).min(lw / 2.0);
                let ry0 = ry.or(rx).unwrap_or(0.0).min(lh / 2.0);
                if rx0 <= 0.0 || ry0 <= 0.0 {
                    if !square {
                        return None;
                    }
                    Prst::Rect
                } else {
                    let (ex, ey) = (rx0 * sx, ry0 * sy);
                    // PowerPoint's corners are circular.
                    if (ex - ey).abs() > 0.01 * ex.max(ey) {
                        return None;
                    }
                    Prst::Round(int(ex / w.min(h) * 100_000.0, 0, 50_000))
                }
            }
            _ => return None,
        },
        _ => Prst::Ellipse,
    };
    Some(Preset { prst, c, w, h, rot })
}

#[allow(clippy::too_many_arguments)]
fn preset_sp(
    cx: &mut Ctx,
    pre: &Preset,
    fill: &str,
    line: &str,
    effect: &str,
    name: &str,
    auto: bool,
    drawn: &BBox,
) -> Option<Item> {
    let (p, a) = (cx.opt.p.clone(), cx.opt.a.clone());
    let (x, y) = (pre.c[0] - pre.w / 2.0, pre.c[1] - pre.h / 2.0);
    if ![x, y, pre.w, pre.h]
        .iter()
        .all(|v| v.is_finite() && v.abs() < I32)
    {
        cx.rep.warn("shape outside the drawable range dropped");
        return None;
    }
    if !cx.object("shapes") {
        return None;
    }
    cx.rep.stat("shapes kept as rectangles, ovals and lines");
    let id = cx.new_id();
    let name = if auto {
        format!("{name} {id}")
    } else {
        name.to_string()
    };
    let lim = I32 as i64;
    let mut attrs = String::new();
    if pre.rot.abs() > 1e-9 {
        attrs.push_str(&format!(
            " rot=\"{}\"",
            int(
                pre.rot.to_degrees().rem_euclid(360.0) * 60_000.0,
                0,
                21_599_999
            )
        ));
    }
    let min = if matches!(pre.prst, Prst::Line { .. }) {
        0
    } else {
        1
    };
    let (tagname, nv, geom) = match pre.prst {
        Prst::Line { flip_h, flip_v } => {
            if flip_h {
                attrs.push_str(" flipH=\"1\"");
            }
            if flip_v {
                attrs.push_str(" flipV=\"1\"");
            }
            (
                "cxnSp",
                format!("<{p}cNvCxnSpPr/><{p}nvPr/></{p}nvCxnSpPr>"),
                format!("<{a}prstGeom prst=\"line\"><{a}avLst/></{a}prstGeom>"),
            )
        }
        Prst::Rect => (
            "sp",
            format!("<{p}cNvSpPr/><{p}nvPr/></{p}nvSpPr>"),
            format!("<{a}prstGeom prst=\"rect\"><{a}avLst/></{a}prstGeom>"),
        ),
        Prst::Round(adj) => (
            "sp",
            format!("<{p}cNvSpPr/><{p}nvPr/></{p}nvSpPr>"),
            format!("<{a}prstGeom prst=\"roundRect\"><{a}avLst><{a}gd name=\"adj\" fmla=\"val {adj}\"/></{a}avLst></{a}prstGeom>"),
        ),
        Prst::Ellipse => (
            "sp",
            format!("<{p}cNvSpPr/><{p}nvPr/></{p}nvSpPr>"),
            format!("<{a}prstGeom prst=\"ellipse\"><{a}avLst/></{a}prstGeom>"),
        ),
    };
    let nvname = if tagname == "cxnSp" {
        "nvCxnSpPr"
    } else {
        "nvSpPr"
    };
    let pre_xml = format!("<{p}{tagname}><{p}{nvname}><{p}cNvPr id=\"{id}\" name=\"");
    let post = format!(
        "\"/>{nv}<{p}spPr><{a}xfrm{attrs}><{a}off x=\"{}\" y=\"{}\"/><{a}ext cx=\"{}\" cy=\"{}\"/></{a}xfrm>{geom}{fill}{line}{effect}</{p}spPr></{p}{tagname}>",
        int(x, -lim, lim),
        int(y, -lim, lim),
        int(pre.w, min, lim),
        int(pre.h, min, lim),
    );
    Some(Item::new(pre_xml, name, post, *drawn, id, "shape", auto))
}

// ---- pictures ----

fn image(cx: &mut Ctx, im: &usvg::Image, m: &Mat, st: &State) -> Vec<Item> {
    if !im.is_visible() {
        return Vec::new();
    }
    let (data, ext, ct): (&std::sync::Arc<Vec<u8>>, &'static str, &'static str) = match im.kind() {
        usvg::ImageKind::PNG(d) => (d, "png", "image/png"),
        usvg::ImageKind::JPEG(d) => (d, "jpeg", "image/jpeg"),
        usvg::ImageKind::GIF(d) => (d, "gif", "image/gif"),
        _ => {
            cx.rep.warn("image: not a raster data URI, dropped");
            return Vec::new();
        }
    };
    if st.effect.is_some() {
        // A picture takes no shadow, soft edge or glow here: say so.
        cx.rep.warn("filter on a picture dropped");
    }
    let (w, h) = (f64::from(im.size().width()), f64::from(im.size().height()));
    let (sx, sy, rot, shear_ok, flip) = m.decompose();
    if !shear_ok {
        cx.rep.warn("image: sheared or mirrored, dropped");
        return Vec::new();
    }
    let c = m.apply(w / 2.0, h / 2.0);
    let (bw, bh) = (w * sx, h * sy);
    let corners = [
        m.apply(0.0, 0.0),
        m.apply(w, 0.0),
        m.apply(w, h),
        m.apply(0.0, h),
    ];
    let mut b = BBox::EMPTY;
    for q in &corners {
        b.add(*q);
    }
    if !in_range(&b) || !(bw >= 1.0 && bh >= 1.0) {
        cx.rep.warn("shape outside the drawable range dropped");
        return Vec::new();
    }
    let (p, a, r) = (cx.opt.p.clone(), cx.opt.a.clone(), cx.opt.r.clone());
    let mut geom = format!("<{a}prstGeom prst=\"rect\"><{a}avLst/></{a}prstGeom>");
    let (side, at_edge) = box_clip(cx, st, &corners);
    match side {
        Side::Outside => return Vec::new(),
        Side::Inside => {}
        Side::Crossing => {
            // A picture can have any outline: the clip becomes its geometry,
            // in the picture's own unrotated frame.
            let mut quad = Region::of(&[corners.to_vec()], Rule::NonZero);
            let mut ok = true;
            for clip in &st.clips {
                if cx.afford(quad.points() + clip.region.points()) {
                    quad = quad.and(&clip.region);
                } else {
                    ok = false;
                }
            }
            if !ok || quad.is_empty() {
                if quad.is_empty() {
                    return Vec::new();
                }
                cx.rep.warn("clip-path dropped (geometry could not be cut)");
            } else {
                let (cr, sr) = ((-rot).cos(), (-rot).sin());
                let mut local: Vec<Seg> = Vec::new();
                for shape in &quad.shapes {
                    for ring in shape {
                        for (i, q) in ring.iter().enumerate() {
                            let (dx, dy) = (q[0] - c[0], q[1] - c[1]);
                            let mut pt =
                                [cr * dx - sr * dy + bw / 2.0, sr * dx + cr * dy + bh / 2.0];
                            if flip {
                                pt[1] = bh - pt[1];
                            }
                            local.push(if i == 0 { Seg::Move(pt) } else { Seg::Line(pt) });
                        }
                        local.push(Seg::Close);
                    }
                }
                geom = geom_xml(cx, &local, &BBox::of(0.0, 0.0, bw, bh));
                cx.rep.stat("pictures cut to their clip");
                if at_edge {
                    cx.rep.stat("pictures cut at the edge of the figure");
                }
            }
        }
    }
    let Some(token) = media_token(cx, data, ext, ct) else {
        cx.rep.warn("image: too large, dropped");
        return Vec::new();
    };
    if !cx.object("pictures") {
        return Vec::new();
    }
    if flip {
        // A mirror: PowerPoint flips the picture in its box, then turns it.
        cx.rep.stat("pictures mirrored (flipV)");
    }
    let id = cx.new_id();
    let (name, auto) = match cx.names.name(im.id()) {
        Some(n) => (n, false),
        None => (format!("Picture {id}"), true),
    };
    let mut attrs = String::new();
    if rot.abs() > 1e-9 {
        attrs.push_str(&format!(
            " rot=\"{}\"",
            int(rot.to_degrees().rem_euclid(360.0) * 60_000.0, 0, 21_599_999)
        ));
    }
    if flip {
        attrs.push_str(" flipV=\"1\"");
    }
    let alpha = if st.opacity < 0.999 {
        format!(
            "<{a}alphaModFix amt=\"{}\"/>",
            int(st.opacity * 100_000.0, 0, 100_000)
        )
    } else {
        String::new()
    };
    let pre = format!("<{p}pic><{p}nvPicPr><{p}cNvPr id=\"{id}\" name=\"");
    let post = format!(
        "\"/><{p}cNvPicPr><{a}picLocks noChangeAspect=\"1\"/></{p}cNvPicPr><{p}nvPr/></{p}nvPicPr><{p}blipFill><{a}blip {r}embed=\"{token}\">{alpha}</{a}blip><{a}stretch><{a}fillRect/></{a}stretch></{p}blipFill><{p}spPr><{a}xfrm{attrs}><{a}off x=\"{}\" y=\"{}\"/><{a}ext cx=\"{}\" cy=\"{}\"/></{a}xfrm>{geom}</{p}spPr></{p}pic>",
        int(c[0] - bw / 2.0, -(I32 as i64), I32 as i64),
        int(c[1] - bh / 2.0, -(I32 as i64), I32 as i64),
        int(bw, 1, I32 as i64),
        int(bh, 1, I32 as i64),
    );
    vec![Item::new(pre, name, post, b, id, "picture", auto)]
}

/// The token of the media part holding `data`, added when it is new; None
/// over the picture limits. One picture drawn many times (through `use`)
/// shares usvg's buffer, so the buffer's address finds it without reading
/// it; other buffers are told apart by length and hash before any bytes are
/// compared, so the cost is one hash per buffer, not one comparison per
/// picture drawn and media part held.
fn media_token(
    cx: &mut Ctx,
    data: &std::sync::Arc<Vec<u8>>,
    ext: &'static str,
    content_type: &'static str,
) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let addr = std::sync::Arc::as_ptr(data) as usize;
    if let Some(&k) = cx.media_by_addr.get(&addr) {
        return Some(cx.media[k].token.clone());
    }
    let bytes: &[u8] = data;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    let key = (bytes.len(), h.finish());
    let k = match cx
        .media_keys
        .iter()
        .enumerate()
        .find(|(k, x)| **x == key && cx.media[*k].bytes == bytes)
    {
        Some((k, _)) => k,
        None => {
            if bytes.len() > cx.opt.limits.picture_bytes
                || cx.media_bytes + bytes.len() > cx.opt.limits.pictures_bytes
            {
                return None;
            }
            cx.media_bytes += bytes.len();
            cx.media.push(Media {
                token: format!("{{{{svgshape-media-{}}}}}", cx.media.len() + 1),
                bytes: bytes.to_vec(),
                ext,
                content_type,
            });
            cx.media_keys.push(key);
            cx.media.len() - 1
        }
    };
    cx.media_by_addr.insert(addr, k);
    Some(cx.media[k].token.clone())
}

/// A path in user space as `tsp` segments mapped to the slide (for text
/// on a path, which is drawn along the path's chord).
pub(crate) fn chord(path: &tsp::Path) -> Option<([f64; 2], [f64; 2])> {
    let pts = path.points();
    let (a, b) = (pts.first()?, pts.last()?);
    Some((
        [f64::from(a.x), f64::from(a.y)],
        [f64::from(b.x), f64::from(b.y)],
    ))
}
