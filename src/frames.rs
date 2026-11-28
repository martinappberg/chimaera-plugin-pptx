//! A slide's builds as pictures: each state of its timeline (`timing::states`)
//! written as a frame — the slide's own XML with that state applied — and
//! the frames packed into a small deck LibreOffice converts like any other.
//!
//! A frame is the slide's XML spliced at element boundaries (found with
//! roxmltree, never re-serialized), so everything else stays byte for byte:
//! - a hidden shape (`"5"`) is cut out of the shape tree, with the
//!   `mc:AlternateContent` around it when it sits in one;
//! - a hidden paragraph (`"5:p1-2"`, or its shape's key) keeps its `a:p`, so
//!   line layout, auto-fit and anchoring stay as PowerPoint reserves them; its
//!   runs get a fill of alpha 0 and its bullet a colour of alpha 0, which
//!   LibreOffice leaves out of the PDF entirely (a spike against 26.8: the
//!   text after it keeps its place, and no glyph is drawn or measured);
//! - a hidden `:bg` with every paragraph hidden cuts the shape; with any
//!   paragraph showing the box is drawn and noted (R5);
//! - a moved shape's `a:off` shifts by its path offset from its layout place (R18) × the slide size
//!   (in its group's child space when it sits in a group); a moved paragraph
//!   or background is not drawn moved, and noted;
//! - `p:timing`, `p:transition` and `show="0"` are cut, so LibreOffice draws
//!   the frame as it stands.
//!
//! The deck: every frame part reuses its slide's relationships (minus notes,
//! comments and links to other slides); `presentation.xml` lists only the
//! frames; the parts the frames reach (layouts, masters, themes, media,
//! charts) are copied as stored bytes, new parts deflated. At most
//! `DECK_MAX` (one output write).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use roxmltree::{Document, Node};

use crate::color::{self, Palette, Rgba};
use crate::pptx::{self, Rect, Shape, Slide, Styles, XEl};
use crate::timing::{self, Clr, HeldColor, State};
use crate::zip::{Source, Writer, Zip};

const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const REL_SLIDE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
const CT_SLIDE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";

/// One output write: the frames deck is written whole.
pub const DECK_MAX: u64 = 8 << 20;
/// Bumped when a frame's XML or the deck around it changes meaning.
pub const FRAMES_V: u32 = 2;
const PARTS_MAX: usize = 4_000;

/// Relationships a frame does not follow: what LibreOffice never draws
/// (notes, comments) and what would pull in other slides.
const SKIP: &[&str] = &[
    "notesSlide",
    "notesMaster",
    "handoutMaster",
    "slide",
    "comments",
    "commentAuthors",
    "authors",
];

/// The alpha-0 colour hidden text and bullets take.
fn clear(a: &str) -> String {
    format!(r#"<{a}srgbClr val="000000"><{a}alpha val="0"/></{a}srgbClr>"#)
}

// ---- text splicing ----

type Edit = (usize, usize, String);

/// Applies edits; one inside an earlier, larger cut is dropped.
fn apply(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (s, e, r) in edits {
        if s < at {
            continue; // inside (or overlapping) one already applied
        }
        out.push_str(&text[at..s]);
        out.push_str(&r);
        at = e;
    }
    out.push_str(&text[at..]);
    out
}

/// Where an element's start tag ends (just past its `>`).
fn tag_end(text: &str, start: usize) -> usize {
    let b = text.as_bytes();
    let mut q: Option<u8> = None;
    let mut i = start;
    while i < b.len() {
        match (q, b[i]) {
            (None, b'"' | b'\'') => q = Some(b[i]),
            (Some(c), x) if x == c => q = None,
            (None, b'>') => return i + 1,
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// The element's qualified name as written (`a:rPr`).
fn qname<'t>(text: &'t str, n: Node) -> &'t str {
    let s = &text[n.range().start + 1..];
    let end = s
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(s.len());
    &s[..end]
}

/// `a:` for `a:rPr`, empty for an unprefixed name.
fn prefix_of(q: &str) -> String {
    q.split_once(':')
        .map(|(p, _)| format!("{p}:"))
        .unwrap_or_default()
}

/// The start tag, always open (`<a:rPr lang="en-US">` even for `.../>`).
fn open_tag(text: &str, n: Node) -> String {
    let start = n.range().start;
    let tag = &text[start..tag_end(text, start)];
    match tag.strip_suffix("/>") {
        Some(t) => format!("{}>", t.trim_end()),
        None => tag.to_string(),
    }
}

fn elems<'a, 'i>(n: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(Node::is_element)
}

fn kid<'a, 'i>(n: Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    elems(n).find(|c| c.tag_name().name() == name && c.tag_name().namespace() == Some(ns))
}

fn is(n: Node, ns: &str, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(ns)
}

// ---- the shapes a key names ----

const SHAPE_TAGS: &[&str] = &["sp", "pic", "graphicFrame", "cxnSp", "grpSp", "contentPart"];

fn is_shape(n: Node) -> bool {
    n.is_element()
        && n.tag_name().namespace() == Some(NS_P)
        && SHAPE_TAGS.contains(&n.tag_name().name())
}

fn shape_id(n: Node) -> Option<u32> {
    let nv = elems(n).find(|c| c.tag_name().name().starts_with("nv"))?;
    let c = kid(nv, NS_P, "cNvPr")?;
    c.attribute("id")?.parse().ok()
}

/// Every shape element by id, built once per slide: both copies of one in
/// `mc:AlternateContent`, and repeated ids alike.
fn index<'a, 'i>(tree: Node<'a, 'i>) -> HashMap<u32, Vec<Node<'a, 'i>>> {
    let mut out: HashMap<u32, Vec<Node>> = HashMap::new();
    for n in tree.descendants().filter(|n| is_shape(*n)) {
        if let Some(id) = shape_id(n) {
            out.entry(id).or_default().push(n);
        }
    }
    out
}

/// The branch of an `mc:AlternateContent` the model reads: its first
/// Choice when that holds a shape, else its Fallback.
fn read_branch<'a, 'i>(wrap: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let choice = elems(wrap).find(|c| is(*c, NS_MC, "Choice"));
    choice
        .filter(|c| c.descendants().any(|d| d != *c && is_shape(d)))
        .or_else(|| elems(wrap).find(|c| is(*c, NS_MC, "Fallback")))
}

/// Each shape element's place among the shapes with its id as the model
/// reads them (document order, one branch of each `mc:AlternateContent`),
/// keyed by where the element starts. An element in a branch the model
/// doesn't read stands for its counterpart: the place of the first shape
/// with its id in the branch that is read.
fn model_nth(tree: Node) -> HashMap<usize, usize> {
    // The outermost unread branch an element is in, if any.
    let unread = |n: Node| {
        n.ancestors()
            .filter(|a| is(*a, NS_MC, "Choice") || is(*a, NS_MC, "Fallback"))
            .filter(|b| {
                b.parent()
                    .filter(|w| is(*w, NS_MC, "AlternateContent"))
                    .and_then(read_branch)
                    != Some(*b)
            })
            .last()
            .and_then(|b| b.parent())
            .map(|w| w.range().start)
    };
    let mut seen: HashMap<u32, usize> = HashMap::new();
    // Per AlternateContent wrapper and id: the place its read branch gave.
    let mut at_wrap: HashMap<(usize, u32), usize> = HashMap::new();
    let mut out = HashMap::new();
    let shapes: Vec<Node> = tree.descendants().filter(|n| is_shape(*n)).collect();
    for n in &shapes {
        let Some(id) = shape_id(*n) else { continue };
        if unread(*n).is_some() {
            continue;
        }
        let k = seen.entry(id).or_default();
        out.insert(n.range().start, *k);
        for w in n.ancestors().filter(|a| is(*a, NS_MC, "AlternateContent")) {
            at_wrap.entry((w.range().start, id)).or_insert(*k);
        }
        *k += 1;
    }
    for n in &shapes {
        let (Some(id), Some(w)) = (shape_id(*n), unread(*n)) else {
            continue;
        };
        let k = at_wrap
            .get(&(w, id))
            .copied()
            .unwrap_or_else(|| seen.get(&id).copied().unwrap_or(0));
        out.insert(n.range().start, k);
    }
    out
}

/// What to cut for a shape: the `mc:AlternateContent` around it when its
/// branch holds that shape alone, else the shape (its counterpart in the
/// other branch carries the same id and is cut too).
fn cut_of<'a, 'i>(n: Node<'a, 'i>) -> Node<'a, 'i> {
    let Some(branch) = n
        .parent()
        .filter(|p| is(*p, NS_MC, "Choice") || is(*p, NS_MC, "Fallback"))
    else {
        return n;
    };
    let alone = elems(branch).filter(|c| is_shape(*c)).count() == 1;
    match branch
        .parent()
        .filter(|g| is(*g, NS_MC, "AlternateContent"))
    {
        Some(wrap) if alone => wrap,
        _ => n,
    }
}

fn paragraphs<'a, 'i>(shape: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    kid(shape, NS_P, "txBody")
        .map(|b| elems(b).filter(|p| is(*p, NS_A, "p")).collect())
        .unwrap_or_default()
}

fn has_runs(p: Node) -> bool {
    p.descendants().any(|d| {
        (is(d, NS_A, "r") || is(d, NS_A, "fld"))
            && d.descendants()
                .any(|t| is(t, NS_A, "t") && t.text().is_some_and(|x| !x.is_empty()))
    })
}

fn self_closing(text: &str, n: Node) -> bool {
    let s = n.range().start;
    text[s..tag_end(text, s)].ends_with("/>")
}

// ---- hiding a paragraph ----

/// Run properties a hidden run drops: whatever paints it, and links (a
/// renderer may colour a link's text itself).
const PAINT: &[&str] = &[
    "ln",
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
    "effectLst",
    "effectDag",
    "highlight",
    "uLnTx",
    "uLn",
    "uFillTx",
    "uFill",
    "hlinkClick",
    "hlinkMouseOver",
];

/// A hidden run's properties: every inherited paint overridden in schema
/// order (outline none, fill alpha 0, no effects, highlight alpha 0), no
/// underline; what does not paint (fonts, size, language) kept.
fn hidden_rpr(text: &str, rpr: Option<Node>, a: &str) -> String {
    let paint = format!(
        "<{a}ln><{a}noFill/></{a}ln><{a}solidFill>{c}</{a}solidFill><{a}effectLst/><{a}highlight>{c}</{a}highlight>",
        c = clear(a)
    );
    let Some(rpr) = rpr else {
        return format!(r#"<{a}rPr u="none">{paint}</{a}rPr>"#);
    };
    let open = open_tag(text, rpr);
    let open = match find_attr(&open, "u") {
        Some((s, e)) => format!("{}{}", &open[..s], &open[e..]),
        None => open,
    };
    let mut s = format!(r#"{} u="none">"#, open.trim_end_matches('>'));
    s.push_str(&paint);
    for c in elems(rpr) {
        if !PAINT.contains(&c.tag_name().name()) {
            s.push_str(&text[c.range()]);
        }
    }
    s.push_str(&format!("</{}>", qname(text, rpr)));
    s
}

fn hide_paragraph(text: &str, p: Node, edits: &mut Vec<Edit>) {
    let a = prefix_of(qname(text, p));
    if self_closing(text, p) {
        return; // an empty paragraph draws nothing
    }
    // The bullet: its colour cleared (a picture bullet becomes none, which
    // keeps the indent: the bullet hangs in it).
    let bu = format!("<{a}buClr>{}</{a}buClr>", clear(&a));
    match kid(p, NS_A, "pPr") {
        Some(ppr) => {
            let mut s = open_tag(text, ppr);
            let mut placed = false;
            for c in elems(ppr) {
                let name = c.tag_name().name();
                if !placed && !matches!(name, "lnSpc" | "spcBef" | "spcAft") {
                    s.push_str(&bu);
                    placed = true;
                }
                match name {
                    "buClr" | "buClrTx" => {}
                    "buBlip" => s.push_str(&format!("<{}buNone/>", prefix_of(qname(text, c)))),
                    _ => s.push_str(&text[c.range()]),
                }
            }
            if !placed {
                s.push_str(&bu);
            }
            s.push_str(&format!("</{}>", qname(text, ppr)));
            edits.push((ppr.range().start, ppr.range().end, s));
        }
        None => {
            let at = tag_end(text, p.range().start);
            edits.push((at, at, format!("<{a}pPr>{bu}</{a}pPr>")));
        }
    }
    for r in p
        .descendants()
        .filter(|d| is(*d, NS_A, "r") || is(*d, NS_A, "fld"))
    {
        let q = qname(text, r);
        let ra = prefix_of(q);
        if self_closing(text, r) {
            // `<a:fld …/>`: opened, so the properties land inside it.
            let open = open_tag(text, r);
            edits.push((
                r.range().start,
                r.range().end,
                format!("{open}{}</{q}>", hidden_rpr(text, None, &ra)),
            ));
            continue;
        }
        match kid(r, NS_A, "rPr") {
            Some(rpr) => edits.push((
                rpr.range().start,
                rpr.range().end,
                hidden_rpr(text, Some(rpr), &prefix_of(qname(text, rpr))),
            )),
            None => {
                let at = tag_end(text, r.range().start);
                edits.push((at, at, hidden_rpr(text, None, &ra)));
            }
        }
    }
}

// ---- moving a shape ----

fn xfrm_of<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    match n.tag_name().name() {
        "graphicFrame" => kid(n, NS_P, "xfrm"),
        "grpSp" => kid(n, NS_P, "grpSpPr").and_then(|s| kid(s, NS_A, "xfrm")),
        _ => kid(n, NS_P, "spPr").and_then(|s| kid(s, NS_A, "xfrm")),
    }
}

fn attr_i64(n: Node, a: &str) -> Option<i64> {
    n.attribute(a)?.parse().ok()
}

fn flag(n: Node, a: &str) -> bool {
    matches!(n.attribute(a), Some("1" | "true"))
}

/// A move of (dx, dy) on the slide as a move in the child space of the
/// groups around `n`: through each group, outermost first, undo its
/// rotation, then its flips, then its scale (child = S⁻¹·F·R(−θ)·d).
pub fn child_delta(groups: &[GroupXf], d: (f64, f64)) -> (f64, f64) {
    let (mut x, mut y) = d;
    for g in groups {
        let t = -(g.rot as f64) / 60_000.0 * std::f64::consts::PI / 180.0;
        let (c, s) = (t.cos(), t.sin());
        let (rx, ry) = (x * c - y * s, x * s + y * c);
        x = if g.flip_h { -rx } else { rx };
        y = if g.flip_v { -ry } else { ry };
        x /= g.sx;
        y /= g.sy;
    }
    (x, y)
}

/// What a group does to its children's space.
#[derive(Debug, Clone, Copy)]
pub struct GroupXf {
    pub rot: i64,
    pub flip_h: bool,
    pub flip_v: bool,
    pub sx: f64,
    pub sy: f64,
}

/// The groups around `n`, outermost first.
fn groups_of(n: Node) -> Vec<GroupXf> {
    let mut out: Vec<GroupXf> = n
        .ancestors()
        .skip(1)
        .filter(|g| is(*g, NS_P, "grpSp"))
        .map(|g| {
            let x = xfrm_of(g);
            let scale = |ext: &str, ch: &str, a: &str| -> f64 {
                let e = x
                    .and_then(|x| kid(x, NS_A, ext))
                    .and_then(|n| attr_i64(n, a));
                let c = x
                    .and_then(|x| kid(x, NS_A, ch))
                    .and_then(|n| attr_i64(n, a));
                match (e, c) {
                    (Some(e), Some(c)) if e > 0 && c > 0 => e as f64 / c as f64,
                    _ => 1.0,
                }
            };
            GroupXf {
                rot: x.and_then(|x| attr_i64(x, "rot")).unwrap_or(0),
                flip_h: x.is_some_and(|x| flag(x, "flipH")),
                flip_v: x.is_some_and(|x| flag(x, "flipV")),
                sx: scale("ext", "chExt", "cx"),
                sy: scale("ext", "chExt", "cy"),
            }
        })
        .collect();
    out.reverse();
    out
}

/// How much a shape's own width and height are stretched on the slide by
/// the groups around it: its axes (turned by its own rotation) taken
/// through each group's scale and turn, innermost first.
fn group_stretch(n: Node) -> (f64, f64) {
    let groups = groups_of(n);
    if groups.is_empty() {
        return (1.0, 1.0);
    }
    let rad = |rot: i64| (rot as f64 / 60_000.0).to_radians();
    let r = rad(xfrm_of(n).and_then(|x| attr_i64(x, "rot")).unwrap_or(0));
    let mut axes = [(r.cos(), r.sin()), (-r.sin(), r.cos())];
    for g in groups.iter().rev() {
        let t = rad(g.rot);
        for v in &mut axes {
            let (x, y) = (v.0 * g.sx, v.1 * g.sy);
            *v = (x * t.cos() - y * t.sin(), x * t.sin() + y * t.cos());
        }
    }
    let len = |v: (f64, f64)| {
        let l = v.0.hypot(v.1);
        if l.is_finite() {
            l
        } else {
            1.0
        }
    };
    (len(axes[0]), len(axes[1]))
}

/// A position kept within ten slide sizes of the slide.
fn clamp_pos(v: i64, span: i64) -> i64 {
    let lim = span.saturating_mul(10).max(1);
    v.clamp(-lim, lim)
}

/// Where a shape's own geometry lands in a frame: its path offset (R18)
/// (slide EMU), its held size factors about its centre and its held turn
/// (degrees, clockwise on the slide, on top of its own rotation), and its
/// body's own size factors (`spid:bg`, R32): the box grows by those too,
/// its text doesn't.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub d: (i64, i64),
    pub scale: (f64, f64),
    pub turn: f64,
    pub body: (f64, f64),
}

impl Place {
    pub const NONE: Place = Place {
        d: (0, 0),
        scale: (1.0, 1.0),
        turn: 0.0,
        body: (1.0, 1.0),
    };

    /// The box's factors: the shape's and its body's.
    fn box_scale(&self) -> (f64, f64) {
        (self.scale.0 * self.body.0, self.scale.1 * self.body.1)
    }
}

/// A rotation (60000ths of a degree, any size the file gives) turned by
/// `turn` degrees, within one full turn: reduced first, so nothing
/// overflows; a turn that isn't a number changes nothing.
pub fn turned(rot: i64, turn: f64) -> i64 {
    const FULL: i64 = 21_600_000;
    let base = rot.rem_euclid(FULL);
    if !turn.is_finite() || turn == 0.0 {
        return base;
    }
    let add = ((turn % 360.0) * 60_000.0).round() as i64;
    (base + add).rem_euclid(FULL)
}

/// The largest coordinate and line width a frame writes (DrawingML's
/// 32-bit coordinates; `a:ln@w` at most 20116800).
const COORD_MAX: i64 = i32::MAX as i64;
const LINE_W_MAX: i64 = 20_116_800;

/// The DrawingML prefix in scope at `n` (`a:`; empty when it is the
/// default namespace).
fn a_prefix(n: Node) -> Option<String> {
    n.lookup_prefix(NS_A).map(|p| {
        if p.is_empty() {
            String::new()
        } else {
            format!("{p}:")
        }
    })
}

/// A shape's new transform, written whole (its other children, a group's
/// `chOff`/`chExt`, kept): the offset shifted by the path in its groups'
/// child space, the box scaled about its centre there (a group's map is
/// linear, so its centre stays its centre on the slide), and the turn
/// added to `rot`, mirrored under an odd number of flipping groups (a
/// flip turns a child's clockwise into anticlockwise). None when it has
/// no box of its own to change and none to give it.
fn placed_xfrm(
    text: &str,
    n: Node,
    p: Place,
    inherited: Option<Rect>,
    span: i64,
) -> Option<String> {
    let groups = groups_of(n);
    let (cdx, cdy) = child_delta(&groups, (p.d.0 as f64, p.d.1 as f64));
    let (cdx, cdy) = (cdx.round() as i64, cdy.round() as i64);
    let flips = groups.iter().filter(|g| g.flip_h != g.flip_v).count();
    let xfrm = xfrm_of(n);
    let base = if groups.is_empty() { inherited } else { None };
    let off = xfrm.and_then(|x| kid(x, NS_A, "off"));
    let ext = xfrm.and_then(|x| kid(x, NS_A, "ext"));
    let (x, y) = match off {
        Some(o) => (attr_i64(o, "x").unwrap_or(0), attr_i64(o, "y").unwrap_or(0)),
        None => base.map(|r| (r.x, r.y)).or(xfrm.map(|_| (0, 0)))?,
    };
    let size = match ext {
        Some(e) => Some((
            attr_i64(e, "cx").unwrap_or(0),
            attr_i64(e, "cy").unwrap_or(0),
        )),
        None => base.map(|r| (r.w, r.h)),
    };
    let (sx, sy) = p.box_scale();
    let ok = |v: f64| v.is_finite() && v >= 0.0;
    let lim = span.saturating_mul(10) as f64;
    let new_size = size.map(|(w, h)| {
        if ok(sx) && ok(sy) {
            (
                ((w as f64) * sx).round().min(lim) as i64,
                ((h as f64) * sy).round().min(lim) as i64,
            )
        } else {
            (w, h)
        }
    });
    let (gx, gy) = match (size, new_size) {
        (Some((w, h)), Some((nw, nh))) => ((w - nw) / 2, (h - nh) / 2),
        _ => (0, 0),
    };
    let nx = clamp_pos(x.saturating_add(cdx).saturating_add(gx), span);
    let ny = clamp_pos(y.saturating_add(cdy).saturating_add(gy), span);
    let rot0 = xfrm.and_then(|x| attr_i64(x, "rot")).unwrap_or(0);
    let turn = if flips % 2 == 1 { -p.turn } else { p.turn };
    let rot = turned(rot0, turn);
    let a = a_prefix(xfrm.unwrap_or(n))?;
    let (xq, mut open) = match xfrm {
        Some(x) => {
            let t = open_tag(text, x);
            let t = match find_attr(&t, "rot") {
                Some((s, e)) => format!("{}{}", &t[..s], &t[e..]),
                None => t,
            };
            (qname(text, x).to_string(), t)
        }
        // A graphic frame always has its `p:xfrm`; anything else's goes in
        // its `spPr`.
        None if n.tag_name().name() == "graphicFrame" => return None,
        None => (format!("{a}xfrm"), format!("<{a}xfrm>")),
    };
    if rot != 0 {
        open = format!(r#"{} rot="{rot}">"#, open.trim_end_matches('>').trim_end());
    }
    let mut s = format!(r#"{open}<{a}off x="{nx}" y="{ny}"/>"#);
    if let Some((w, h)) = new_size {
        s.push_str(&format!(r#"<{a}ext cx="{w}" cy="{h}"/>"#));
    }
    if let Some(x) = xfrm {
        for c in elems(x).filter(|c| !is(*c, NS_A, "off") && !is(*c, NS_A, "ext")) {
            s.push_str(&text[c.range()]);
        }
    }
    s.push_str(&format!("</{xq}>"));
    Some(s)
}

/// What a shape's properties element (`spPr`, `grpSpPr`) gets: a new
/// transform, fill and outline, each replacing the one it has or put where
/// the schema puts it.
#[derive(Default)]
struct PrEdit {
    xfrm: Option<String>,
    fill: Option<String>,
    ln: Option<String>,
    effect: Option<String>,
}

const FILLS: &[&str] = &[
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];

fn pr_of<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    match n.tag_name().name() {
        "grpSp" => kid(n, NS_P, "grpSpPr"),
        "graphicFrame" => None,
        _ => kid(n, NS_P, "spPr"),
    }
}

fn explicit_fill<'a, 'i>(pr: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    elems(pr)
        .find(|c| c.tag_name().namespace() == Some(NS_A) && FILLS.contains(&c.tag_name().name()))
}

fn pr_edits(text: &str, n: Node, pe: PrEdit, edits: &mut Vec<Edit>) {
    if pe.xfrm.is_none() && pe.fill.is_none() && pe.ln.is_none() && pe.effect.is_none() {
        return;
    }
    // A graphic frame's transform is its own child.
    if n.tag_name().name() == "graphicFrame" {
        if let (Some(x), Some(s)) = (xfrm_of(n), pe.xfrm) {
            edits.push((x.range().start, x.range().end, s));
        }
        return;
    }
    let Some(pr) = pr_of(n) else { return };
    if self_closing(text, pr) {
        let open = open_tag(text, pr);
        let body = [pe.xfrm, pe.fill, pe.ln, pe.effect]
            .into_iter()
            .flatten()
            .collect::<String>();
        edits.push((
            pr.range().start,
            pr.range().end,
            format!("{open}{body}</{}>", qname(text, pr)),
        ));
        return;
    }
    let after_open = tag_end(text, pr.range().start);
    let xfrm = kid(pr, NS_A, "xfrm");
    let geom = elems(pr).find(|c| is(*c, NS_A, "prstGeom") || is(*c, NS_A, "custGeom"));
    let fill = explicit_fill(pr);
    let ln = kid(pr, NS_A, "ln");
    if let Some(s) = pe.xfrm {
        match xfrm {
            Some(x) => edits.push((x.range().start, x.range().end, s)),
            None => edits.push((after_open, after_open, s)),
        }
    }
    // Where a missing fill goes: after the geometry (or the transform).
    let fill_at = geom.or(xfrm).map_or(after_open, |g| g.range().end);
    if let Some(s) = pe.fill {
        match fill {
            Some(f) => edits.push((f.range().start, f.range().end, s)),
            None => edits.push((fill_at, fill_at, s)),
        }
    }
    let ln_end = ln
        .map(|l| l.range().end)
        .or(fill.map(|f| f.range().end))
        .unwrap_or(fill_at);
    if let Some(s) = pe.ln {
        match ln {
            Some(l) => edits.push((l.range().start, l.range().end, s)),
            None => {
                let at = fill.map_or(fill_at, |f| f.range().end);
                edits.push((at, at, s));
            }
        }
    }
    if let Some(s) = pe.effect {
        // The effect list follows the outline.
        match elems(pr).find(|c| is(*c, NS_A, "effectLst") || is(*c, NS_A, "effectDag")) {
            Some(e) => edits.push((e.range().start, e.range().end, s)),
            None => edits.push((ln_end, ln_end, s)),
        }
    }
}

// ---- what emphasis holds: colours and opacity ----

use crate::pptx::{clr_xel as clr_el, COLOR_ELS};

/// Folds a colour's alpha transforms into one `alpha`, times `op`.
fn faded(c: &Clr, op: f64) -> Clr {
    if op >= 1.0 {
        return c.clone();
    }
    let mut a = 1.0f64;
    let mut mods = Vec::new();
    for (name, v) in &c.mods {
        let f = v
            .as_deref()
            .and_then(|v| v.parse::<i64>().ok())
            .map(|v| v as f64 / 100000.0);
        match (name.as_str(), f) {
            ("alpha", Some(f)) => a = f.clamp(0.0, 1.0),
            ("alphaMod", Some(f)) => a = (a * f).clamp(0.0, 1.0),
            ("alphaOff", Some(f)) => a = (a + f).clamp(0.0, 1.0),
            ("alpha" | "alphaMod" | "alphaOff", None) => {}
            _ => mods.push((name.clone(), v.clone())),
        }
    }
    mods.push((
        "alpha".to_string(),
        Some(((a * op.clamp(0.0, 1.0)) * 100000.0).round().to_string()),
    ));
    Clr {
        ty: c.ty.clone(),
        attrs: c.attrs.clone(),
        mods,
    }
}

/// A computed colour as PowerPoint writes one: `srgbClr` with its alpha.
fn srgb(c: Rgba, op: f64) -> Clr {
    let a = (c.a * op).clamp(0.0, 1.0);
    Clr {
        ty: "srgbClr".into(),
        attrs: vec![("val".into(), color::hex(c))],
        mods: if a < 1.0 {
            vec![("alpha".into(), Some((a * 100000.0).round().to_string()))]
        } else {
            Vec::new()
        },
    }
}

/// Every colour element in a paint replaced by `f`'s (None: unresolvable).
fn map_colors(x: &XEl, f: &dyn Fn(&Clr) -> Option<Clr>, ok: &mut bool) -> XEl {
    let mut out = x.clone();
    out.kids = x
        .kids
        .iter()
        .map(|k| {
            if k.drawing && COLOR_ELS.contains(&k.name.as_str()) {
                match f(&k.clr()) {
                    Some(c) => clr_el(&c),
                    None => {
                        *ok = false;
                        k.clone()
                    }
                }
            } else {
                map_colors(k, f, ok)
            }
        })
        .collect();
    out
}

use crate::pptx::subst_paint as with_ph;

/// `p:style`'s reference (`fillRef`, `lnRef`): its index and colour.
fn style_ref(n: Node, name: &str) -> Option<(u32, Clr)> {
    let (idx, c) = pptx::style_ref(n, name)?;
    Some((idx, c?))
}

/// What fills a shape as drawn: its own fill, else its style's.
fn drawn_fill(n: Node, styles: &Styles) -> Option<XEl> {
    if let Some(f) = pr_of(n).and_then(explicit_fill) {
        return Some(XEl::of(f));
    }
    let (idx, ph) = style_ref(n, "fillRef")?;
    styles.fill(idx).map(|x| with_ph(x, &ph))
}

/// What outlines a shape as drawn: its own `a:ln` over its style's line
/// (the shape's own properties win one by one).
fn drawn_line(n: Node, styles: &Styles) -> (Option<XEl>, Option<XEl>) {
    let own = pr_of(n).and_then(|p| kid(p, NS_A, "ln")).map(XEl::of);
    let style =
        style_ref(n, "lnRef").and_then(|(idx, ph)| styles.line(idx).map(|x| with_ph(x, &ph)));
    (own, style)
}

fn paint_fill(x: &XEl) -> Option<&XEl> {
    x.kids
        .iter()
        .find(|k| k.drawing && FILLS.contains(&k.name.as_str()))
}

/// The new paint of a fill (`solidFill`, `gradFill`, `pattFill`; for a
/// line, its fill child) under a held colour and opacity: None when it
/// stays as it is. `ok` turns false when a colour couldn't be resolved.
fn repaint(
    x: &XEl,
    held: Option<&HeldColor>,
    op: f64,
    palette: &Palette,
    ok: &mut bool,
) -> Option<XEl> {
    let by = held.filter(|h| h.to.is_none() && !h.by.is_empty());
    if by.is_none() && op >= 1.0 {
        return None;
    }
    if !matches!(x.name.as_str(), "solidFill" | "gradFill" | "pattFill") {
        return None;
    }
    // A colour change on a gradient: PowerPoint makes the fill solid, from
    // the gradient's first stop (its own modifiers resolved) shifted by the
    // change (its movie export, frame by frame).
    if let (Some(h), "gradFill") = (by, x.name.as_str()) {
        let first = pptx::paint_clr(x)?;
        return match color::held_color(color::resolve(&first, palette), h, palette) {
            Some(c) => Some(solid_el(&srgb(c, op))),
            None => {
                *ok = false;
                None
            }
        };
    }
    Some(map_colors(
        x,
        &|c| match by {
            Some(h) => {
                color::held_color(color::resolve(c, palette), h, palette).map(|r| srgb(r, op))
            }
            None => Some(faded(c, op)),
        },
        ok,
    ))
}

fn solid_el(c: &Clr) -> XEl {
    XEl {
        name: "solidFill".into(),
        drawing: true,
        attrs: Vec::new(),
        kids: vec![clr_el(c)],
    }
}

fn solid(c: &Clr, a: &str) -> String {
    solid_el(c).xml(a)
}

/// A picture's blip with its alpha times `op` (`alphaModFix`), and a held
/// colour shift, as far as LibreOffice draws one: a full desaturation as
/// `a:grayscl`, and on a picture (not a shape's picture fill, where
/// LibreOffice 26.8 ignores it) lightness as `a:lum` brightness. Returns
/// the new blip and whether a shift could not be drawn.
fn blip_with(
    text: &str,
    blip: Node,
    op: f64,
    shift: Option<(f64, f64, f64)>,
    lum_ok: bool,
) -> (String, bool) {
    let a = prefix_of(qname(text, blip));
    let mut extra = String::new();
    let mut amt = op;
    let mut kept = String::new();
    for c in elems(blip) {
        if is(c, NS_A, "alphaModFix") {
            let v = c
                .attribute("amt")
                // An integer percentage; anything else counts as 100%.
                .and_then(|v| v.parse::<i64>().ok())
                .map(|v| v as f64)
                .unwrap_or(100000.0);
            amt *= v / 100000.0;
            continue;
        }
        kept.push_str(&text[c.range()]);
    }
    if amt < 1.0 {
        extra.push_str(&format!(
            r#"<{a}alphaModFix amt="{}"/>"#,
            (amt.clamp(0.0, 1.0) * 100000.0).round()
        ));
    }
    let mut lost = false;
    if let Some((h, s, l)) = shift {
        if l != 0.0 && !lum_ok {
            lost = true;
        } else if l != 0.0 {
            extra.push_str(&format!(
                r#"<{a}lum bright="{}"/>"#,
                (l.clamp(-1.0, 1.0) * 100000.0).round()
            ));
        }
        if s <= -1.0 {
            extra.push_str(&format!("<{a}grayscl/>"));
        } else if s != 0.0 || h != 0.0 {
            lost = true;
        }
    }
    let open = open_tag(text, blip);
    // `extLst` stays last.
    let (body, ext) = match kept.find(&format!("<{a}extLst")) {
        Some(i) => (kept[..i].to_string(), kept[i..].to_string()),
        None => (kept, String::new()),
    };
    (
        format!("{open}{extra}{body}{ext}</{}>", qname(text, blip)),
        lost,
    )
}

/// `"5"` → 5; `"5:p0-2"` → (5, "p0-2").
fn split_key(key: &str) -> Option<(u32, &str)> {
    let (id, rest) = key.split_once(':').unwrap_or((key, ""));
    Some((id.parse().ok()?, rest))
}

/// A held scale as one factor for text, which can't be stretched: the
/// factor itself when uniform, else the smaller.
pub fn text_factor((sx, sy): (f64, f64)) -> f64 {
    let f = if (sx - sy).abs() < 1e-9 {
        sx
    } else {
        sx.min(sy)
    };
    if f.is_finite() && f > 0.0 {
        f
    } else {
        1.0
    }
}

/// What a state holds for one shape, its own and its groups' together.
#[derive(Debug, Clone)]
struct Look {
    font: f64,
    opacity: f64,
    /// The box behind its text: its fill and outline's own opacity.
    box_opacity: f64,
    fill: Option<HeldColor>,
    line: Option<HeldColor>,
    text: Option<HeldColor>,
}

/// The groups around `n` (ids), nearest first.
fn group_ids(n: Node) -> Vec<u32> {
    n.ancestors()
        .skip(1)
        .filter(|g| is(*g, NS_P, "grpSp"))
        .filter_map(shape_id)
        .collect()
}

fn look_of(n: Node, id: u32, state: &State) -> Look {
    let key = id.to_string();
    let bg = format!("{id}:bg");
    let groups = group_ids(n);
    let gkeys: Vec<String> = groups.iter().map(u32::to_string).collect();
    let mut font = state.scale.get(&key).copied().map_or(1.0, text_factor);
    let mut opacity = state.opacity.get(&key).copied().unwrap_or(1.0);
    for g in &gkeys {
        font *= state.scale.get(g).copied().map_or(1.0, text_factor);
        opacity *= state.opacity.get(g).copied().unwrap_or(1.0);
    }
    let part = |p: &str| -> Option<HeldColor> {
        std::iter::once(&key)
            .chain(std::iter::once(&bg).filter(|_| p != "text"))
            .chain(gkeys.iter())
            .find_map(|k| {
                let c = state.color.get(k)?;
                match p {
                    "fill" => c.fill.clone(),
                    "line" => c.line.clone(),
                    _ => c.text.clone(),
                }
            })
    };
    Look {
        font,
        opacity,
        box_opacity: state.opacity.get(&bg).copied().unwrap_or(1.0),
        fill: part("fill"),
        line: part("line"),
        text: part("text"),
    }
}

/// Paragraph `i`'s own held text colour, opacity and size factor: the
/// state keeps a change on a range per paragraph (`id:pI-I`, R31), so the
/// change that applied later already won where ranges overlapped.
fn para_hold(state: &State, id: u32, i: u32) -> (Option<HeldColor>, f64, f64) {
    let key = format!("{id}:p{i}-{i}");
    (
        state.color.get(&key).and_then(|c| c.text.clone()),
        state.opacity.get(&key).copied().unwrap_or(1.0),
        state.scale.get(&key).copied().map_or(1.0, text_factor),
    )
}

/// A held grow, colour or transparency on a table: LibreOffice sizes a
/// table from its grid, so column widths and row heights grow with the
/// frame, and its text sizes; a fill colour fills every cell, a line
/// colour every cell border, a text colour every run; transparency fades
/// cells and text. A `by` change starts from each cell's own fill (a
/// table style's colours are not read: said).
#[allow(clippy::too_many_arguments)]
fn table_edits(
    text: &str,
    tbl: Node,
    look: &Look,
    palette: &Palette,
    a: &str,
    edits: &mut Vec<Edit>,
    ok: &mut bool,
    notes: &mut BTreeSet<String>,
    who: &str,
) {
    let f = look.font;
    let grow = f != 1.0 && f.is_finite();
    let sc = |v: i64| ((v as f64) * f).round().clamp(0.0, COORD_MAX as f64) as i64;
    if grow {
        for (el, attr) in [("gridCol", "w"), ("tr", "h")] {
            for c in tbl.descendants().filter(|d| is(*d, NS_A, el)) {
                let Some(v) = attr_i64(c, attr) else { continue };
                let start = c.range().start;
                let end = tag_end(text, start);
                let tag = &text[start..end];
                if let Some((s0, e0)) = find_attr(tag, attr) {
                    edits.push((start + s0, start + e0, format!(r#" {attr}="{}""#, sc(v))));
                }
            }
        }
    }
    let op = look.opacity;
    let mut style_coloured = false;
    for tc in tbl.descendants().filter(|d| is(*d, NS_A, "tc")) {
        // Text.
        for p in kid(tc, NS_A, "txBody")
            .into_iter()
            .flat_map(|b| elems(b).filter(|p| is(*p, NS_A, "p")))
        {
            for r in elems(p).filter(|r| is(*r, NS_A, "r") || is(*r, NS_A, "fld")) {
                let rpr = kid(r, NS_A, "rPr");
                let sz = grow.then(|| {
                    let pt = rpr.and_then(|x| attr_i64(x, "sz")).unwrap_or(1800);
                    ((pt as f64) * f).round().clamp(100.0, 400_000.0) as i64
                });
                let own = rpr
                    .and_then(|x| kid(x, NS_A, "solidFill"))
                    .and_then(|x| elems(x).next())
                    .map(timing::clr_el);
                let fill = match look.text.as_ref() {
                    Some(h) if h.to.is_some() => Some(solid(
                        &faded(&color::held_to(h.to.as_ref().unwrap()), op),
                        a,
                    )),
                    Some(h) if !h.by.is_empty() => match own
                        .as_ref()
                        .and_then(|c| color::held_color(color::resolve(c, palette), h, palette))
                    {
                        Some(c) => Some(solid(&srgb(c, op), a)),
                        None => {
                            style_coloured = true;
                            None
                        }
                    },
                    _ if op < 1.0 => match own.as_ref() {
                        Some(c) => Some(solid(&faded(c, op), a)),
                        None => {
                            style_coloured = true;
                            None
                        }
                    },
                    _ => None,
                };
                run_edit(text, r, sz, fill.as_deref(), edits);
            }
        }
        // The cell's fill, borders and margins (a cell without `tcPr`
        // gets one when it has something to hold).
        let tcpr = kid(tc, NS_A, "tcPr");
        let own_fill = tcpr.and_then(explicit_fill);
        let new_fill = match look.fill.as_ref() {
            Some(h) if h.to.is_some() => Some(solid(
                &faded(&color::held_to(h.to.as_ref().unwrap()), op),
                a,
            )),
            held => match own_fill.map(XEl::of) {
                Some(x) => repaint(&x, held, op, palette, ok).map(|x| x.xml(a)),
                None => {
                    if held.is_some() || op < 1.0 {
                        style_coloured = true;
                    }
                    None
                }
            },
        };
        // Margins are lengths on the cell: they grow with its text.
        let margins: Option<Vec<(&str, i64)>> = grow.then(|| {
            [
                ("marL", 91440),
                ("marR", 91440),
                ("marT", 45720),
                ("marB", 45720),
            ]
            .into_iter()
            .map(|(n, d)| (n, sc(tcpr.and_then(|t| attr_i64(t, n)).unwrap_or(d))))
            .collect()
        });
        let Some(tcpr) = tcpr else {
            if new_fill.is_some() || margins.is_some() {
                let attrs: String = margins
                    .iter()
                    .flatten()
                    .map(|(n, v)| format!(r#" {n}="{v}""#))
                    .collect();
                let xml = format!("<{a}tcPr{attrs}>{}</{a}tcPr>", new_fill.unwrap_or_default());
                // After the text, before any extLst.
                let at = elems(tc).find(|c| is(*c, NS_A, "extLst")).map_or_else(
                    || tc.range().end - format!("</{}>", qname(text, tc)).len(),
                    |x| x.range().start,
                );
                edits.push((at, at, xml));
            }
            continue;
        };
        let mut open = open_tag(text, tcpr);
        for (name, v) in margins.iter().flatten() {
            if let Some((s0, e0)) = find_attr(&open, name) {
                open = format!("{}{}", &open[..s0], &open[e0..]);
            }
            open = format!(r#"{} {name}="{v}">"#, open.trim_end_matches('>').trim_end());
        }
        let mut new_lines: Vec<(Node, String)> = Vec::new();
        for ln in
            elems(tcpr).filter(|c| matches!(c.tag_name().name(), "lnL" | "lnR" | "lnT" | "lnB"))
        {
            let x = XEl::of(ln);
            let paint = paint_fill(&x).cloned();
            let np = match look.line.as_ref() {
                Some(h) if h.to.is_some() => Some(solid_el(&faded(
                    &color::held_to(h.to.as_ref().unwrap()),
                    op,
                ))),
                held => paint
                    .as_ref()
                    .and_then(|p| repaint(p, held, op, palette, ok)),
            };
            if let Some(np) = np {
                let mut x = x;
                x.kids.retain(|k| !FILLS.contains(&k.name.as_str()));
                x.kids.insert(0, np);
                new_lines.push((ln, x.xml(a)));
            }
        }
        for (ln, xml) in new_lines {
            edits.push((ln.range().start, ln.range().end, xml));
        }
        if self_closing(text, tcpr) {
            if new_fill.is_some() || margins.is_some() {
                edits.push((
                    tcpr.range().start,
                    tcpr.range().end,
                    format!(
                        "{open}{}</{}>",
                        new_fill.unwrap_or_default(),
                        qname(text, tcpr)
                    ),
                ));
            }
            continue;
        }
        if margins.is_some() {
            let s0 = tcpr.range().start;
            edits.push((s0, tag_end(text, s0), open));
        }
        if let Some(fill) = new_fill {
            match own_fill {
                Some(f0) => edits.push((f0.range().start, f0.range().end, fill)),
                None => {
                    // After the borders, before headers and extLst.
                    let at = elems(tcpr)
                        .filter(|c| {
                            matches!(
                                c.tag_name().name(),
                                "lnL" | "lnR" | "lnT" | "lnB" | "lnTlToBr" | "lnBlToTr" | "cell3D"
                            )
                        })
                        .last()
                        .map_or(tag_end(text, tcpr.range().start), |c| c.range().end);
                    edits.push((at, at, fill));
                }
            }
        }
    }
    if style_coloured {
        notes.insert(format!(
            "{who}: a colour change or transparency on cells and text coloured by the table's style is not drawn (only on their own colours)"
        ));
    }
}

/// The order of a paragraph's properties' children (DrawingML schema).
const PPR_ORDER: &[&str] = &[
    "lnSpc",
    "spcBef",
    "spcAft",
    "buClrTx",
    "buClr",
    "buSzTx",
    "buSzPct",
    "buSzPts",
    "buFontTx",
    "buFont",
    "buNone",
    "buAutoNum",
    "buChar",
    "buBlip",
    "tabLst",
    "defRPr",
    "extLst",
];

/// A paragraph's lengths in points and EMU (resolved through its list
/// styles) scaled by `f`, the shape's own factor, and written into its
/// `a:pPr`, where it has its own value or inherits one; percentages scale
/// by themselves. `line` is the paragraph's own held size: PowerPoint grows
/// each of its lines about the line's own centre, so the lines keep their
/// spacing (the `order` deck's film: two paragraphs grown 150% keep their
/// 43 px pitch): a line spacing in percent is divided by it.
fn ppr_edit(text: &str, p: Node, sp: pptx::Spacing, f: f64, line: f64, edits: &mut Vec<Edit>) {
    let pct = pptx::Spacing::PERCENT;
    let sc = |v: i64| {
        ((v as f64) * f)
            .round()
            .clamp(-(COORD_MAX as f64), COORD_MAX as f64) as i64
    };
    let a = prefix_of(qname(text, p));
    let pts = |v: Option<i64>| v.filter(|v| *v != pct).map(|v| sc(v).clamp(0, 158_400));
    // The paragraph's line spacing in percent (as it resolves: its own,
    // its list style's, its master's, else 100%), when its own size grew
    // and its spacing isn't in points (points keep the lines' pitch as
    // they are).
    let ln_pct = (line != 1.0
        && line.is_finite()
        && line > 0.0
        && !matches!(sp.ln_spc, Some(v) if v != pct))
    .then(|| {
        let own = sp.ln_pct.unwrap_or(100_000);
        ((own as f64) / line).round().clamp(1.0, 13_200_000.0) as i64
    });
    let spacing = [
        ("lnSpc", pts(sp.ln_spc)),
        ("spcBef", pts(sp.spc_bef)),
        ("spcAft", pts(sp.spc_aft)),
    ];
    let bu = sp
        .bu_sz
        .map(|v| ((sc(v) as f64) * line).round().clamp(100.0, 400_000.0) as i64);
    let mut attrs: Vec<(&str, i64)> = Vec::new();
    if let Some(m) = sp.mar_l {
        attrs.push(("marL", sc(m).clamp(0, 51_206_400)));
    }
    if let Some(m) = sp.indent {
        attrs.push(("indent", sc(m).clamp(-51_206_400, 51_206_400)));
    }
    if attrs.is_empty()
        && spacing.iter().all(|(_, v)| v.is_none())
        && bu.is_none()
        && ln_pct.is_none()
    {
        return;
    }
    let ln_xml = |v: i64| format!(r#"<{a}lnSpc><{a}spcPct val="{v}"/></{a}lnSpc>"#);
    let ppr = kid(p, NS_A, "pPr");
    let mut open = match ppr {
        Some(x) => open_tag(text, x),
        None => format!("<{a}pPr>"),
    };
    for (name, v) in &attrs {
        if let Some((s0, e0)) = find_attr(&open, name) {
            open = format!("{}{}", &open[..s0], &open[e0..]);
        }
        open = format!(r#"{} {name}="{v}">"#, open.trim_end_matches('>').trim_end());
    }
    // Children: the written ones replaced, the inherited ones put in order.
    let mut kids: Vec<(usize, String)> = Vec::new();
    let order = |n: &str| {
        PPR_ORDER
            .iter()
            .position(|x| *x == n)
            .unwrap_or(PPR_ORDER.len())
    };
    let mut seen: Vec<&str> = Vec::new();
    if let Some(x) = ppr {
        for c in elems(x) {
            let name = c.tag_name().name();
            let new = spacing
                .iter()
                .find(|(n, v)| *n == name && v.is_some())
                .map(|(n, v)| format!(r#"<{a}{n}><{a}spcPts val="{}"/></{a}{n}>"#, v.unwrap()))
                .or_else(|| (name == "lnSpc").then_some(ln_pct).flatten().map(ln_xml))
                .or_else(|| {
                    (name == "buSzPts" && bu.is_some())
                        .then(|| format!(r#"<{a}buSzPts val="{}"/>"#, bu.unwrap()))
                });
            seen.push(match name {
                "lnSpc" | "spcBef" | "spcAft" | "buSzPts" => name,
                "buSzTx" | "buSzPct" => "buSzPts",
                _ => "",
            });
            kids.push((
                order(name),
                new.unwrap_or_else(|| text[c.range()].to_string()),
            ));
        }
    }
    for (n, v) in spacing {
        if let (Some(v), false) = (v, seen.contains(&n)) {
            kids.push((
                order(n),
                format!(r#"<{a}{n}><{a}spcPts val="{v}"/></{a}{n}>"#),
            ));
        }
    }
    if let (Some(v), false) = (ln_pct, seen.contains(&"lnSpc")) {
        kids.push((order("lnSpc"), ln_xml(v)));
    }
    if let (Some(v), false) = (bu, seen.contains(&"buSzPts")) {
        kids.push((order("buSzPts"), format!(r#"<{a}buSzPts val="{v}"/>"#)));
    }
    kids.sort_by_key(|(o, _)| *o);
    let body: String = kids.into_iter().map(|(_, k)| k).collect();
    let xml = format!("{open}{body}</{a}pPr>");
    match ppr {
        Some(x) => edits.push((x.range().start, x.range().end, xml)),
        None => {
            let at = tag_end(text, p.range().start);
            edits.push((at, at, xml));
        }
    }
}

/// A run's properties with a new size (hundredths of a point) and fill,
/// the rest as written; the edit that puts them in.
fn run_edit(text: &str, r: Node, sz: Option<i64>, fill: Option<&str>, edits: &mut Vec<Edit>) {
    if sz.is_none() && fill.is_none() {
        return;
    }
    let q = qname(text, r);
    let a = prefix_of(q);
    let size = |open: String| -> String {
        let Some(sz) = sz else { return open };
        let open = match find_attr(&open, "sz") {
            Some((s, e)) => format!("{}{}", &open[..s], &open[e..]),
            None => open,
        };
        format!(r#"{} sz="{sz}">"#, open.trim_end_matches('>').trim_end())
    };
    let rpr_name = "rPr";
    let new_rpr = |rpr: Option<Node>| -> String {
        let Some(rpr) = rpr else {
            let open = size(format!("<{a}{rpr_name}>"));
            return format!("{open}{}</{a}{rpr_name}>", fill.unwrap_or(""));
        };
        let open = size(open_tag(text, rpr));
        let mut s = open;
        let mut placed = fill.is_none();
        for c in elems(rpr) {
            let name = c.tag_name().name();
            if fill.is_some() && FILLS.contains(&name) {
                continue;
            }
            if !placed && name != "ln" {
                s.push_str(fill.unwrap_or(""));
                placed = true;
            }
            s.push_str(&text[c.range()]);
        }
        if !placed {
            s.push_str(fill.unwrap_or(""));
        }
        s.push_str(&format!("</{}>", qname(text, rpr)));
        s
    };
    match kid(r, NS_A, "rPr") {
        Some(rpr) => edits.push((rpr.range().start, rpr.range().end, new_rpr(Some(rpr)))),
        None if self_closing(text, r) => {
            let open = open_tag(text, r);
            edits.push((
                r.range().start,
                r.range().end,
                format!("{open}{}</{q}>", new_rpr(None)),
            ));
        }
        None => {
            let at = tag_end(text, r.range().start);
            edits.push((at, at, new_rpr(None)));
        }
    }
}

/// A paragraph's end properties (`a:endParaRPr`) with a new size.
fn end_edit(text: &str, p: Node, sz: i64, edits: &mut Vec<Edit>) {
    let Some(e) = kid(p, NS_A, "endParaRPr") else {
        return;
    };
    let open = open_tag(text, e);
    let open = match find_attr(&open, "sz") {
        Some((s, en)) => format!("{}{}", &open[..s], &open[en..]),
        None => open,
    };
    let open = format!(r#"{} sz="{sz}">"#, open.trim_end_matches('>').trim_end());
    let body: String = elems(e).map(|c| &text[c.range()]).collect();
    edits.push((
        e.range().start,
        e.range().end,
        format!("{open}{body}</{}>", qname(text, e)),
    ));
}

/// The body's insets scaled with its text (they are points on the box),
/// and widened by `extra` (EMU, each side: x for left and right, y for top
/// and bottom) where the box grew without its text (R32), so the text
/// keeps the place and width it had. An inset the body doesn't write is
/// the one it inherits (`inherited`: its layout's or master's placeholder,
/// as the model resolves it), else PowerPoint's default.
fn body_edit(
    text: &str,
    body: Node,
    f: f64,
    extra: (f64, f64),
    inherited: Option<(i64, i64, i64, i64)>,
    edits: &mut Vec<Edit>,
) {
    let Some(bp) = kid(body, NS_A, "bodyPr") else {
        return;
    };
    let mut open = open_tag(text, bp);
    let (l, t, r, b) = inherited.unwrap_or((91440, 45720, 91440, 45720));
    for (name, def, more) in [
        ("lIns", l, extra.0),
        ("tIns", t, extra.1),
        ("rIns", r, extra.0),
        ("bIns", b, extra.1),
    ] {
        let v = attr_i64(bp, name).unwrap_or(def);
        if let Some((s, e)) = find_attr(&open, name) {
            open = format!("{}{}", &open[..s], &open[e..]);
        }
        open = format!(
            r#"{} {name}="{}">"#,
            open.trim_end_matches('>').trim_end(),
            ((v as f64) * f + more).round().clamp(0.0, COORD_MAX as f64) as i64
        );
    }
    let end = tag_end(text, bp.range().start);
    if self_closing(text, bp) {
        edits.push((
            bp.range().start,
            bp.range().end,
            format!("{open}</{}>", qname(text, bp)),
        ));
    } else {
        edits.push((bp.range().start, end, open));
    }
}

/// The edits that draw what a state holds on one shape element (`n`, id
/// `id`): its box (with its path, `place`), fill, outline, picture and
/// text. Notes say what the picture can't show.
#[allow(clippy::too_many_arguments)]
fn held_edits(
    text: &str,
    n: Node,
    id: u32,
    nth: usize,
    place: Option<Place>,
    state: &State,
    keys: &Keys,
    slide: &Slide,
    span: i64,
    edits: &mut Vec<Edit>,
    notes: &mut BTreeSet<String>,
) {
    let look = look_of(n, id, state);
    let who = label(slide, id);
    // The model's shape for this element: by its place among the shapes
    // with its id, as the model reads them (a repeated id is two shapes).
    let model = slide.nth_shape(id, nth);
    let palette = &slide.palette;
    let mut pe = PrEdit::default();
    // A body grown on its own (R32): how far each side of the box moves out
    // past where the shape's own size puts it, so its text can stay put.
    let body_grow = place.map_or((1.0, 1.0), |p| p.body);
    let extra = place.filter(|p| p.body != (1.0, 1.0)).and_then(|p| {
        // The box as drawn: its own size through its groups' scales (the
        // insets are EMU on the slide), else the box it inherits.
        let (w, h) = xfrm_of(n)
            .and_then(|x| kid(x, NS_A, "ext"))
            .map(|e| {
                let (gx, gy) = group_stretch(n);
                (
                    attr_i64(e, "cx").unwrap_or(0) as f64 * gx,
                    attr_i64(e, "cy").unwrap_or(0) as f64 * gy,
                )
            })
            .or_else(|| model.and_then(|s| s.rect).map(|r| (r.w as f64, r.h as f64)))?;
        let (sx, sy) = p.scale;
        let e = (
            w * sx * (p.body.0 - 1.0) / 2.0,
            h * sy * (p.body.1 - 1.0) / 2.0,
        );
        (e.0.is_finite() && e.1.is_finite()).then_some(e)
    });
    if let Some(p) = place.filter(|p| *p != Place::NONE) {
        let inherited = model.and_then(|s| s.rect);
        match placed_xfrm(text, n, p, inherited, span) {
            Some(x) => pe.xfrm = Some(x),
            None => {
                notes.insert(format!(
                    "{who}: not drawn moved, grown or turned (it has no box of its own)"
                ));
            }
        }
    }
    let elem = n.tag_name().name();
    let a = a_prefix(n).unwrap_or_else(|| "a:".into());
    let mut ok = true;
    let fill_op = look.opacity * look.box_opacity;
    if elem == "graphicFrame" {
        let tbl = n.descendants().find(|d| is(*d, NS_A, "tbl"));
        match tbl {
            Some(t) => table_edits(text, t, &look, palette, &a, edits, &mut ok, notes, &who),
            None => {
                if look.fill.is_some()
                    || look.line.is_some()
                    || look.text.is_some()
                    || look.opacity < 1.0
                {
                    notes.insert(format!(
                        "{who}: its held colour or transparency is not drawn (a chart or diagram)"
                    ));
                }
                if look.font != 1.0 {
                    notes.insert(format!(
                        "{who}: drawn at its held size, its text at its own size (a chart or diagram)"
                    ));
                }
            }
        }
    } else if elem == "grpSp" {
        if let Some(sc) = state.scale.get(&id.to_string()) {
            if (sc.0 - sc.1).abs() >= 1e-9 && sc.0.is_finite() && sc.1.is_finite() {
                notes.insert(format!(
                    "{who}: the text in it is drawn at {}% (PowerPoint stretches it {}% × {}%)",
                    pct(text_factor(*sc)),
                    pct(sc.0),
                    pct(sc.1)
                ));
            }
        }
    } else {
        // Fill: as drawn (its own, its style's, its layout's or master's
        // placeholder's, its group's).
        let drawn = model
            .and_then(|s| s.paint.clone())
            .or_else(|| drawn_fill(n, &slide.styles));
        let real = drawn
            .as_ref()
            .is_some_and(|d| d.name != "noFill" && d.name != "grpFill");
        // A colour from the file is written only as a colour element.
        let writable = |c: &Clr| COLOR_ELS.contains(&c.ty.as_str());
        match look.fill.as_ref() {
            Some(h) if h.to.as_deref().is_some_and(|c| !writable(c)) => ok = false,
            Some(h) if h.to.is_some() => {
                if real || h.solid || h.on == Some(true) || elem == "pic" {
                    pe.fill = Some(solid(
                        &faded(&color::held_to(h.to.as_ref().unwrap()), fill_op),
                        &a,
                    ));
                }
            }
            // Switched off (`fill.on` false): no fill.
            Some(h) if h.on == Some(false) && h.by.is_empty() => {
                if real {
                    pe.fill = Some(format!("<{a}noFill/>"));
                }
            }
            held => {
                if let Some(d) = drawn.as_ref() {
                    if d.name == "blipFill" {
                        // A picture fill: its blip, in place.
                        if let Some(blip) = pr_of(n)
                            .and_then(explicit_fill)
                            .and_then(|f| kid(f, NS_A, "blip"))
                        {
                            let shift = held.and_then(color::picture_shift);
                            if fill_op < 1.0 || shift.is_some() {
                                let (b, lost) = blip_with(text, blip, fill_op, shift, false);
                                edits.push((blip.range().start, blip.range().end, b));
                                if lost || held.is_some_and(|h| shift.is_none() && !h.by.is_empty())
                                {
                                    notes.insert(format!("{who}: the colour change on its picture fill is not drawn (only a full desaturation, as grey, is)"));
                                }
                            }
                        }
                    } else if let Some(x) = repaint(d, held, fill_op, palette, &mut ok) {
                        pe.fill = Some(x.xml(&a));
                    }
                }
            }
        }
        // A picture: its own blip.
        if elem == "pic" {
            if let Some(blip) = kid(n, NS_P, "blipFill").and_then(|f| kid(f, NS_A, "blip")) {
                let shift = look.fill.as_ref().and_then(color::picture_shift);
                if look.opacity < 1.0 || shift.is_some() {
                    let (b, lost) = blip_with(text, blip, look.opacity, shift, true);
                    edits.push((blip.range().start, blip.range().end, b));
                    if lost {
                        notes.insert(format!("{who}: the colour change on the picture is drawn only as far as lightness and greyscale go"));
                    }
                }
            }
        }
        // Outline.
        let (own, style) = drawn_line(n, &slide.styles);
        let paint = own
            .as_ref()
            .and_then(|o| paint_fill(o).cloned())
            .or_else(|| style.as_ref().and_then(|s| paint_fill(s).cloned()));
        let drawn_line = paint.as_ref().is_some_and(|p| p.name != "noFill");
        let width = own
            .as_ref()
            .and_then(|o| o.attr("w"))
            .or_else(|| style.as_ref().and_then(|s| s.attr("w")))
            .and_then(|w| w.parse::<i64>().ok());
        let mut new_paint: Option<XEl> = None;
        let mut new_w: Option<i64> = None;
        match look.line.as_ref() {
            Some(h) if h.to.as_deref().is_some_and(|c| !writable(c)) => ok = false,
            Some(h) if h.on == Some(false) && h.to.is_none() && h.by.is_empty() => {
                if drawn_line {
                    new_paint = Some(XEl {
                        name: "noFill".into(),
                        drawing: true,
                        ..XEl::default()
                    });
                }
            }
            Some(h) if h.to.is_some() => {
                if drawn_line || h.on == Some(true) {
                    new_paint = Some(solid_el(&faded(
                        &color::held_to(h.to.as_ref().unwrap()),
                        fill_op,
                    )));
                    if !drawn_line && width.is_none() {
                        new_w = Some(12700);
                    }
                }
            }
            held => {
                if let Some(p) = paint.as_ref() {
                    new_paint = repaint(p, held, fill_op, palette, &mut ok);
                }
            }
        }
        // An outline grows with its box.
        let line_f = look.font * text_factor(body_grow);
        if line_f != 1.0 && drawn_line {
            if let Some(w) = width {
                new_w = Some(((w as f64) * line_f).round().clamp(0.0, LINE_W_MAX as f64) as i64);
            }
        }
        if new_paint.is_some() || new_w.is_some() {
            let mut ln = own.clone().unwrap_or(XEl {
                name: "ln".into(),
                drawing: true,
                ..XEl::default()
            });
            if let Some(w) = new_w {
                ln.attrs.retain(|(k, _)| k != "w");
                ln.attrs.insert(0, ("w".into(), w.to_string()));
            }
            if let Some(p) = new_paint {
                // The paint is the outline's first child.
                ln.kids.retain(|k| !FILLS.contains(&k.name.as_str()));
                ln.kids.insert(0, p);
            }
            pe.ln = Some(ln.xml(&a));
        }
        // Effects: a transparent shape's shadow. PowerPoint fades the
        // shape as one layer, so its shadow shows only past its edge (its
        // film); LibreOffice draws a shadow under a see-through fill. The
        // shadow is left out (its other effects fade); not said: a faint
        // edge decides nothing.
        if fill_op < 1.0 {
            let own = pr_of(n).and_then(|p| elems(p).find(|c| is(*c, NS_A, "effectLst")));
            let list = own.map(XEl::of).or_else(|| {
                let r = kid(n, NS_P, "style").and_then(|s| kid(s, NS_A, "effectRef"))?;
                let idx: u32 = r.attribute("idx")?.parse().ok()?;
                let ph = elems(r).next().map(timing::clr_el);
                let x = slide.styles.effect(idx)?;
                Some(match ph {
                    Some(ph) => with_ph(x, &ph),
                    None => x.clone(),
                })
            });
            if let Some(list) = list {
                const SHADOWS: &[&str] = &["outerShdw", "innerShdw", "prstShdw"];
                let had = list.kids.iter().any(|k| SHADOWS.contains(&k.name.as_str()));
                let mut out = list.clone();
                out.kids.retain(|k| !SHADOWS.contains(&k.name.as_str()));
                let mut fine = true;
                out = map_colors(&out, &|c| Some(faded(c, fill_op)), &mut fine);
                if had && out.kids.is_empty() {
                    // An empty list doesn't override a style's shadow in
                    // LibreOffice: a clear one does.
                    out.kids.push(XEl {
                        name: "outerShdw".into(),
                        drawing: true,
                        attrs: vec![("blurRad".into(), "0".into()), ("dist".into(), "0".into())],
                        kids: vec![clr_el(&Clr {
                            ty: "srgbClr".into(),
                            attrs: vec![("val".into(), "000000".into())],
                            mods: vec![("alpha".into(), Some("0".into()))],
                        })],
                    });
                }
                if had || out != list {
                    pe.effect = Some(out.xml(&a));
                }
            }
        }
        // Text: over its own fill (and a known slide colour behind) it is
        // faded as part of one layer.
        let layered = drawn_fill(n, &slide.styles)
            .is_some_and(|d| d.name != "noFill" && d.name != "grpFill")
            || look.fill.as_ref().is_some_and(|h| h.to.is_some());
        let behind = slide.bg.map(|b| Rgba {
            r: f64::from(b.0),
            g: f64::from(b.1),
            b: f64::from(b.2),
            a: 1.0,
        });
        if let Some(body) = kid(n, NS_P, "txBody") {
            let insets = model.map(|m| m.insets);
            match extra {
                Some(e) => body_edit(text, body, look.font, e, insets, edits),
                None if look.font != 1.0 => {
                    body_edit(text, body, look.font, (0.0, 0.0), insets, edits)
                }
                None => {}
            }
            if body_grow != (1.0, 1.0) && extra.is_none() {
                notes.insert(format!(
                    "{who}: its box's held size is not drawn (the box has no size of its own)"
                ));
            }
            for (i, p) in paragraphs(n).into_iter().enumerate() {
                if keys.para_hidden(id, i as u32) {
                    continue;
                }
                // PowerPoint grows a paragraph's lines about their own
                // centres; LibreOffice lays the larger text out from where
                // the line starts (the same place only for centred text).
                // Not said: a few pixels of place decide nothing.
                let (ptext, pop, pf) = para_hold(state, id, i as u32);
                let held = ptext.or_else(|| look.text.clone());
                let op = look.opacity * pop;
                // The text's size factor: the shape's (and its groups'),
                // and a held size on this paragraph.
                let font = look.font * pf;
                if held.is_none() && op >= 1.0 && font == 1.0 {
                    continue;
                }
                let mpara = model.and_then(|m| m.paras.get(i));
                let mruns = mpara.map(|m| &m.runs);
                if font != 1.0 && font.is_finite() {
                    if let Some(mp) = mpara {
                        ppr_edit(text, p, mp.spacing, look.font, pf, edits);
                    }
                }
                let runs: Vec<Node> = elems(p)
                    .filter(|r| is(*r, NS_A, "r") || is(*r, NS_A, "fld") || is(*r, NS_A, "br"))
                    .collect();
                for (j, r) in runs.iter().enumerate() {
                    let mrun = mruns.and_then(|m| m.get(j));
                    let sz = (font != 1.0).then(|| {
                        let pt = mrun.map_or(18.0, |m| f64::from(m.size));
                        ((pt * 100.0 * font).round() as i64).clamp(100, 400_000)
                    });
                    let drawn = mrun.and_then(|m| m.clr.clone());
                    // The colour the run shows, then how it fades: over its
                    // own fill, PowerPoint fades shape and text as one layer
                    // (its film: white text on a half-transparent box stays
                    // white), so the whole shape's fade mixes the text with
                    // the slide behind; with nothing under it, its alpha.
                    let shown: Option<Clr> = match held.as_ref() {
                        Some(h) if h.to.as_deref().is_some_and(|c| !writable(c)) => {
                            ok = false;
                            None
                        }
                        Some(h) if h.to.is_some() => {
                            h.to.as_deref().map(|c| color::held_to(c).into_owned())
                        }
                        Some(h) if !h.by.is_empty() => {
                            let c = drawn.as_ref().and_then(|d| {
                                color::held_color(color::resolve(d, palette), h, palette)
                            });
                            if c.is_none() {
                                ok = false;
                            }
                            c.map(|c| srgb(c, 1.0))
                        }
                        _ if op < 1.0 => drawn.clone(),
                        _ => None,
                    };
                    // A fade on the paragraph alone (`pop`) is the text's
                    // own alpha over whatever the box draws under it (its
                    // film: faded white over a half-transparent box drops
                    // to the box's colour), so it stays an alpha; only the
                    // whole shape's fade is folded into the colour.
                    let fill = shown.map(|c| {
                        if op >= 1.0 {
                            return solid(&c, &a);
                        }
                        match (
                            (layered && look.opacity < 1.0).then_some(()).and(behind),
                            color::resolve(&c, palette),
                        ) {
                            (Some(bg), Some(rgb)) => {
                                let m = color::mix(bg, Rgba { a: 1.0, ..rgb }, look.opacity);
                                solid(&srgb(Rgba { a: rgb.a, ..m }, pop), &a)
                            }
                            _ => solid(&faded(&c, op), &a),
                        }
                    });
                    let fill = if is(*r, NS_A, "br") { None } else { fill };
                    run_edit(text, *r, sz, fill.as_deref(), edits);
                }
                if let Some(sz) = (font != 1.0).then(|| {
                    let pt = mruns
                        .and_then(|m| m.last())
                        .map_or(18.0, |m| f64::from(m.size));
                    ((pt * 100.0 * font).round() as i64).clamp(100, 400_000)
                }) {
                    end_edit(text, p, sz, edits);
                }
            }
            if let Some(s) = state.scale.get(&id.to_string()) {
                if (s.0 - s.1).abs() >= 1e-9 && model.is_some_and(Shape::has_text) {
                    notes.insert(format!(
                        "{who}: its text is drawn at {}% (PowerPoint stretches it {}% × {}%)",
                        pct(text_factor(*s)),
                        pct(s.0),
                        pct(s.1)
                    ));
                }
            }
        }
    }
    if !ok {
        notes.insert(format!(
            "{who}: a held colour couldn't be worked out from the theme, so it is drawn as before"
        ));
    }
    pr_edits(text, n, pe, edits);
}

fn pct(f: f64) -> String {
    let v = (f * 1000.0).round() / 10.0;
    let s = format!("{v:.1}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A path offset in EMU: None when it is not a finite number.
fn offset_emu((fx, fy): (f64, f64), w: i64, h: i64) -> Option<(i64, i64)> {
    if !fx.is_finite() || !fy.is_finite() {
        return None;
    }
    let span = w.max(h) as f64 * 10.0;
    let x = (fx * w as f64).clamp(-span, span).round() as i64;
    let y = (fy * h as f64).clamp(-span, span).round() as i64;
    Some((x, y))
}

// ---- a frame ----

/// The keys of a state, by shape.
#[derive(Default)]
struct Keys {
    shapes: BTreeSet<u32>,
    bg: BTreeSet<u32>,
    paras: BTreeMap<u32, Vec<(u32, u32)>>,
}

impl Keys {
    fn of(state: &State) -> Keys {
        let mut k = Keys::default();
        for key in &state.hidden {
            let (id, rest) = key.split_once(':').unwrap_or((key, ""));
            let Ok(id) = id.parse::<u32>() else { continue };
            if rest.is_empty() {
                k.shapes.insert(id);
            } else if rest == "bg" {
                k.bg.insert(id);
            } else if let Some((a, b)) = rest
                .strip_prefix('p')
                .and_then(|r| r.split_once('-'))
                .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
            {
                k.paras.entry(id).or_default().push((a, b));
            }
        }
        k
    }

    fn para_hidden(&self, id: u32, i: u32) -> bool {
        self.paras
            .get(&id)
            .is_some_and(|rs| rs.iter().any(|(a, b)| *a <= i && i <= *b))
    }
}

pub struct Frame {
    pub xml: String,
    /// What the picture shows differently from the slide show.
    pub notes: Vec<String>,
}

fn label(slide: &Slide, id: u32) -> String {
    match slide.shape(id) {
        Some(s) if !s.name.is_empty() => format!("#{id} {}", timing::quote(&s.name)),
        _ => format!("#{id}"),
    }
}

/// One slide's XML parsed once, its shapes indexed, the edits every frame
/// shares (timing, transition, `show`) made once.
struct Prepared<'a, 'i> {
    xml: &'i str,
    index: HashMap<u32, Vec<Node<'a, 'i>>>,
    /// Each shape element's place among the model's shapes with its id
    /// (by where the element starts).
    nth: HashMap<usize, usize>,
    common: Vec<Edit>,
}

fn prepare<'a, 'i>(
    doc: &'a Document<'i>,
    xml: &'i str,
    part: &str,
) -> Result<Prepared<'a, 'i>, String> {
    let root = doc.root_element();
    let tree = kid(root, NS_P, "cSld")
        .and_then(|c| kid(c, NS_P, "spTree"))
        .ok_or_else(|| format!("{part}: no shape tree"))?;
    let mut common = Vec::new();
    for c in elems(root) {
        let drop = if is(c, NS_P, "timing") || is(c, NS_P, "transition") {
            true
        } else if is(c, NS_MC, "AlternateContent") {
            elems(c).any(|ch| elems(ch).any(|x| is(x, NS_P, "timing") || is(x, NS_P, "transition")))
        } else {
            false
        };
        if drop {
            common.push((c.range().start, c.range().end, String::new()));
        }
    }
    if root.attribute("show").is_some() {
        let start = root.range().start;
        let tag = &xml[start..tag_end(xml, start)];
        if let Some(at) = find_attr(tag, "show") {
            common.push((start + at.0, start + at.1, String::new()));
        }
    }
    Ok(Prepared {
        xml,
        index: index(tree),
        nth: model_nth(tree),
        common,
    })
}

fn frame_of(p: &Prepared, state: &State, w: i64, h: i64, slide: &Slide) -> Frame {
    let xml = p.xml;
    let none: Vec<Node> = Vec::new();
    let with = |id: &u32| p.index.get(id).unwrap_or(&none);
    let keys = Keys::of(state);
    let mut edits: Vec<Edit> = p.common.clone();
    let mut notes = Vec::new();
    let mut cut: BTreeSet<u32> = keys.shapes.clone();
    for id in &keys.bg {
        if cut.contains(id) {
            continue;
        }
        let all_hidden = with(id).iter().all(|n| {
            paragraphs(*n)
                .iter()
                .enumerate()
                .all(|(i, p)| !has_runs(*p) || keys.para_hidden(*id, i as u32))
        });
        if all_hidden {
            cut.insert(*id);
        } else {
            notes.push(format!(
                "{}: its box is drawn, though only its text is on screen yet",
                label(slide, *id)
            ));
        }
    }
    for id in &cut {
        for n in with(id) {
            let c = cut_of(*n);
            edits.push((c.range().start, c.range().end, String::new()));
        }
    }
    for (id, _) in keys.paras.iter().filter(|(id, _)| !cut.contains(id)) {
        for n in with(id) {
            for (i, para) in paragraphs(*n).into_iter().enumerate() {
                if keys.para_hidden(*id, i as u32) {
                    hide_paragraph(xml, para, &mut edits);
                }
            }
        }
    }
    let span = w.max(h);
    // Paths, held sizes and turns: one transform per shape.
    let mut placed: BTreeMap<u32, Place> = BTreeMap::new();
    let mut moved_only: BTreeSet<u32> = BTreeSet::new();
    for (key, f) in &state.moved {
        let Some((id, rest)) = split_key(key) else {
            continue;
        };
        if !rest.is_empty() {
            notes.push(format!(
                "{} {}: its path is not drawn (only whole shapes move in the pictures)",
                label(slide, id),
                if rest == "bg" {
                    "box".to_string()
                } else {
                    format!("¶{}", para_span(rest))
                }
            ));
            continue;
        }
        let Some(d) = offset_emu(*f, w, h) else {
            notes.push(format!(
                "{}: its path ends nowhere it can be drawn",
                label(slide, id)
            ));
            continue;
        };
        if cut.contains(&id) || d == (0, 0) {
            continue;
        }
        placed.entry(id).or_insert(Place::NONE).d = d;
        moved_only.insert(id);
    }
    let part_note = |key: &str, what: &str, notes: &mut Vec<String>| {
        if let Some((id, rest)) = split_key(key) {
            notes.push(format!(
                "{} {}: its held {what} is not drawn (in the pictures a box turns only with its text, and a paragraph grows but doesn't turn)",
                label(slide, id),
                if rest == "bg" {
                    "box".to_string()
                } else {
                    format!("¶{}", para_span(rest))
                }
            ));
        }
    };
    for (key, s) in &state.scale {
        match split_key(key) {
            Some((id, "")) if !cut.contains(&id) => {
                placed.entry(id).or_insert(Place::NONE).scale = *s;
                moved_only.remove(&id);
            }
            // The body alone (R32): the box grows, its text doesn't.
            Some((id, "bg")) if !cut.contains(&id) => {
                placed.entry(id).or_insert(Place::NONE).body = *s;
                moved_only.remove(&id);
            }
            Some((_, "" | "bg")) => {}
            // A paragraph's held size scales its text (held_edits).
            Some((_, r)) if r.starts_with('p') => {}
            _ => part_note(key, "size", &mut notes),
        }
    }
    for (key, t) in &state.turn {
        match split_key(key) {
            Some((id, "")) if !cut.contains(&id) => {
                placed.entry(id).or_insert(Place::NONE).turn = *t;
                moved_only.remove(&id);
            }
            Some((_, "")) => {}
            _ => part_note(key, "turn", &mut notes),
        }
    }
    let mut held_notes: BTreeSet<String> = BTreeSet::new();
    let holds = state.holds();
    for (id, nodes) in &p.index {
        if cut.contains(id) || (!holds && !placed.contains_key(id)) {
            continue;
        }
        for n in nodes {
            let place = placed.get(id).copied();
            let mut e = Vec::new();
            let mut nn = BTreeSet::new();
            let nth = p.nth.get(&n.range().start).copied().unwrap_or(0);
            held_edits(
                xml, *n, *id, nth, place, state, &keys, slide, span, &mut e, &mut nn,
            );
            if moved_only.contains(id) && nn.iter().any(|x| x.contains("it has no box of its own"))
            {
                nn.retain(|x| !x.contains("it has no box of its own"));
                nn.insert(format!(
                    "{}: not drawn moved (it has no position of its own)",
                    label(slide, *id)
                ));
            }
            edits.extend(e);
            held_notes.extend(nn);
        }
    }
    notes.extend(held_notes);
    Frame {
        xml: apply(xml, edits),
        notes,
    }
}

/// Every state's frame of one slide, handed to `each` one at a time (the
/// slide is parsed once; a frame's XML lives only as long as `each` keeps it).
pub fn each_frame(
    xml: &str,
    states: &[(usize, &State)],
    w: i64,
    h: i64,
    slide: &Slide,
    mut each: impl FnMut(usize, Frame),
) -> Result<(), String> {
    let doc = Document::parse(xml).map_err(|e| format!("{}: {e}", slide.part))?;
    let p = prepare(&doc, xml, &slide.part)?;
    for (k, st) in states {
        each(*k, frame_of(&p, st, w, h, slide));
    }
    Ok(())
}

/// The slide's XML with `state` applied (see the module comment).
pub fn frame_xml(xml: &str, state: &State, w: i64, h: i64, slide: &Slide) -> Result<Frame, String> {
    let mut out = None;
    each_frame(xml, &[(0, state)], w, h, slide, |_, f| out = Some(f))?;
    out.ok_or_else(|| "no frame".to_string())
}

/// `p1-3` → `2–4` (paragraphs as `deck_read` counts them, from 1).
fn para_span(rest: &str) -> String {
    rest.strip_prefix('p')
        .and_then(|r| r.split_once('-'))
        .and_then(|(a, b)| Some((a.parse::<u32>().ok()? + 1, b.parse::<u32>().ok()? + 1)))
        .map(|(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}–{b}")
            }
        })
        .unwrap_or_else(|| rest.to_string())
}

/// The span of ` name="…"` in a start tag (with its leading space).
fn find_attr(tag: &str, name: &str) -> Option<(usize, usize)> {
    let b = tag.as_bytes();
    let mut q: Option<u8> = None;
    let mut i = 0;
    while i < b.len() {
        match (q, b[i]) {
            (None, b'"' | b'\'') => q = Some(b[i]),
            (Some(c), x) if x == c => q = None,
            (None, c) if c.is_ascii_whitespace() && tag[i + 1..].starts_with(name) => {
                let rest = tag[i + 1 + name.len()..].trim_start();
                if let Some(v) = rest.strip_prefix('=') {
                    let v = v.trim_start();
                    let quote = v.as_bytes().first().copied()?;
                    let vstart = tag.len() - v.len();
                    let close = tag[vstart + 1..].find(quote as char)? + vstart + 2;
                    return Some((i, close));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The slide as the frame shows it, for the checks: hidden shapes (and what
/// is in a hidden group) gone, moved shapes where their paths end.
pub fn frame_slide(slide: &Slide, state: &State, w: i64, h: i64) -> Slide {
    let keys = Keys::of(state);
    let mut gone: BTreeSet<u32> = keys.shapes.clone();
    for id in &keys.bg {
        if let Some(s) = slide.shape(*id) {
            let all = s
                .paras
                .iter()
                .enumerate()
                .all(|(i, p)| p.text().is_empty() || keys.para_hidden(*id, i as u32));
            if all {
                gone.insert(*id);
            }
        }
    }
    // What is in a hidden group goes with it.
    let hidden = gone.clone();
    for s in &slide.shapes {
        if slide.ancestors(s.id).iter().any(|g| hidden.contains(g)) {
            gone.insert(s.id);
        }
    }
    let mut out = slide.clone();
    out.shapes.retain(|s| !gone.contains(&s.id));
    let shift =
        |id: u32| -> Option<(i64, i64)> { offset_emu(*state.moved.get(&id.to_string())?, w, h) };
    let span = w.max(h);
    for s in &mut out.shapes {
        // Its own path and those of the groups around it.
        let (mut dx, mut dy) = shift(s.id).unwrap_or((0, 0));
        for gid in slide.ancestors(s.id) {
            if let Some((x, y)) = shift(gid) {
                dx = dx.saturating_add(x);
                dy = dy.saturating_add(y);
            }
        }
        if let Some(r) = &mut s.rect {
            if (dx, dy) != (0, 0) {
                r.x = clamp_pos(r.x.saturating_add(dx), span);
                r.y = clamp_pos(r.y.saturating_add(dy), span);
            }
        }
    }
    if state.holds() {
        hold_on_model(slide, &mut out, state, span);
    }
    out
}

/// What emphasis holds, on the frame's model: each box grown about its
/// centre (and about each grown group's centre around it), turned (a turned
/// group swings its children round its centre), text sizes scaled, and the
/// held fill and text colours (for contrast), as the picture draws them.
fn hold_on_model(orig: &Slide, out: &mut Slide, state: &State, span: i64) {
    let key = |id: u32| id.to_string();
    let centre = |r: &Rect| (r.x as f64 + r.w as f64 / 2.0, r.y as f64 + r.h as f64 / 2.0);
    // Group boxes before any change (their centres are what they grow about).
    let boxes: HashMap<u32, Rect> = out
        .shapes
        .iter()
        .filter_map(|s| Some((s.id, s.rect?)))
        .collect();
    let palette = orig.palette.clone();
    for s in &mut out.shapes {
        let (mut sx, mut sy) = state.scale.get(&key(s.id)).copied().unwrap_or((1.0, 1.0));
        // The body's own grow (R32) sizes the box, not its text.
        let body = state
            .scale
            .get(&format!("{}:bg", s.id))
            .copied()
            .unwrap_or((1.0, 1.0));
        let mut turn = state.turn.get(&key(s.id)).copied().unwrap_or(0.0);
        let mut font = text_factor((sx, sy));
        if let Some(r) = s.rect {
            let (mut cx, mut cy) = centre(&r);
            let (mut w, mut h) = (r.w as f64 * sx * body.0, r.h as f64 * sy * body.1);
            for gid in orig.ancestors(s.id) {
                if let Some(gr) = boxes.get(&gid) {
                    let (gx, gy) = centre(gr);
                    if let Some((fx, fy)) = state.scale.get(&key(gid)).copied() {
                        cx = gx + (cx - gx) * fx;
                        cy = gy + (cy - gy) * fy;
                        w *= fx;
                        h *= fy;
                        sx *= fx;
                        sy *= fy;
                        font *= text_factor((fx, fy));
                    }
                    if let Some(t) = state.turn.get(&key(gid)).copied() {
                        let a = t.to_radians();
                        let (dx, dy) = (cx - gx, cy - gy);
                        cx = gx + dx * a.cos() - dy * a.sin();
                        cy = gy + dx * a.sin() + dy * a.cos();
                        turn += t;
                    }
                }
            }
            let ok = [cx, cy, w, h].iter().all(|v| v.is_finite());
            if ok && ((sx, sy) != (1.0, 1.0) || body != (1.0, 1.0) || turn != 0.0) {
                let lim = span.saturating_mul(10) as f64;
                s.rect = Some(Rect {
                    x: clamp_pos((cx - w / 2.0).round().clamp(-lim, lim) as i64, span),
                    y: clamp_pos((cy - h / 2.0).round().clamp(-lim, lim) as i64, span),
                    w: w.round().clamp(0.0, lim) as i64,
                    h: h.round().clamp(0.0, lim) as i64,
                });
            }
        }
        if turn != 0.0 {
            s.rot = turned(s.rot, turn);
        }
        let held = state.color.get(&key(s.id));
        let body_held = state.color.get(&format!("{}:bg", s.id));
        let rgb = |c: Rgba| {
            crate::pptx::Rgb(
                color::byte(c.r) as u8,
                color::byte(c.g) as u8,
                color::byte(c.b) as u8,
            )
        };
        if let Some(f) = held
            .and_then(|c| c.fill.as_ref())
            .or_else(|| body_held.and_then(|c| c.fill.as_ref()))
        {
            if f.on == Some(false) && f.to.is_none() && f.by.is_empty() {
                s.fill = None;
                s.fill_rgbs.clear();
            }
            let drawn = s
                .fill_clr
                .as_ref()
                .and_then(|d| color::resolve(d, &palette));
            if f.to.is_some() || drawn.is_some() {
                // A held colour fills it with one colour (a gradient turns
                // solid, as in PowerPoint).
                if let Some(c) = color::held_color(drawn, f, &palette) {
                    s.fill = Some(rgb(c));
                    s.fill_rgbs = vec![rgb(c)];
                    // A colour the animation sets is not the theme's.
                    s.style_fill = None;
                }
            }
        }
        let text = held.and_then(|c| c.text.clone());
        for (i, p) in s.paras.iter_mut().enumerate() {
            let (pt, _, pf) = para_hold(state, s.id, i as u32);
            let t = pt.or_else(|| text.clone());
            let f = font * pf;
            for r in &mut p.runs {
                if f != 1.0 && f.is_finite() {
                    r.size = (f64::from(r.size) * f) as f32;
                }
                if let Some(t) = &t {
                    let drawn = r.clr.as_ref().and_then(|d| color::resolve(d, &palette));
                    if let Some(c) = color::held_color(drawn, t, &palette) {
                        r.color = Some(rgb(c));
                        r.themed = false;
                    }
                }
            }
        }
    }
}

/// What the pictures of this slide show differently from PowerPoint in a
/// way that could change what an agent decides, one line each. A line
/// costs the agent's attention: a difference of a few pixels, a faint
/// edge, or what any still picture leaves out (motion between clicks) is
/// not said.
pub fn not_drawn(slide: &Slide) -> Vec<String> {
    let tl = &slide.timeline;
    let mut out = Vec::new();
    if let Some(code) = tl.skipped {
        out.push(format!(
            "its animation was not read ({}): drawn as a plain slide",
            timing::skipped_reason(code)
        ));
        return out;
    }
    // A path is drawn where it ends, as PowerPoint shows it after its
    // click: not said (the timeline says it moves).
    let mut parts: Vec<String> = Vec::new();
    for (_, e) in tl.effects() {
        let Some(id) = e.target.as_ref().and_then(timing::Target::id) else {
            continue;
        };
        let who = label(slide, id);
        if e.part && !parts.contains(&who) {
            parts.push(who);
        }
    }
    // Emphasis that leaves nothing held (a pulse, a teeter, a full turn)
    // plays only during its click: no picture shows it.
    let states = slide.states();
    let held_of = |st: &State, k: &str| {
        (
            st.scale.get(k).copied(),
            st.turn.get(k).copied(),
            st.opacity.get(k).copied(),
            st.color.get(k).cloned(),
        )
    };
    let mut passing: Vec<String> = Vec::new();
    let mut text_only: Vec<String> = Vec::new();
    let split = timing::split_shapes(tl);
    for (k, step) in tl.steps.iter().enumerate() {
        for e in step.iter().filter(|e| e.class_str() == "emph") {
            let (Some(t), Some(id)) = (
                e.target.as_ref(),
                e.target.as_ref().and_then(timing::Target::id),
            ) else {
                continue;
            };
            // Where the state keeps what it holds (R31, R32).
            let keys = timing::held_keys(t, &split);
            let empty = State::default();
            let before = if k == 0 { &empty } else { &states[k - 1] };
            if keys
                .iter()
                .any(|key| held_of(before, key) != held_of(&states[k], key))
            {
                continue;
            }
            // A text colour on the whole of a shape built by paragraph:
            // PowerPoint leaves its text as it was (R32).
            let whole_text = matches!(t, timing::Target::Shape(i) if split.contains(i))
                && e.bhv.iter().any(|b| {
                    matches!(b.kind, timing::BKind::Color { .. })
                        && b.attrs
                            .iter()
                            .any(|a| a.eq_ignore_ascii_case("style.color"))
                });
            let what = if e.name == "other" {
                format!("{} {}", e.class_str(), e.preset)
            } else {
                e.name.clone()
            };
            let x = format!("{what} {}", label(slide, id));
            let list = if whole_text {
                &mut text_only
            } else {
                &mut passing
            };
            if !list.contains(&x) {
                list.push(x);
            }
        }
    }
    if !text_only.is_empty() {
        out.push(format!(
            "a font colour on the whole of a shape built by paragraph changes nothing in PowerPoint, which leaves its text as it was (colour its paragraphs instead): {}",
            text_only.join(", ")
        ));
    }
    if !passing.is_empty() {
        out.push(format!(
            "emphasis that ends where it began, or sets what is already held, shows only while its click plays, so no picture shows it: {}",
            passing.join(", ")
        ));
    }
    if !parts.is_empty() {
        out.push(format!(
            "built in parts (chart series or categories, diagram nodes, letters), drawn whole: {}",
            parts.join(", ")
        ));
    }
    if !tl.interactive.is_empty() {
        out.push(format!(
            "{} sequence{} started by clicking a shape {} not drawn: {} shapes stay hidden until the main sequence shows them",
            tl.interactive.len(),
            if tl.interactive.len() == 1 { "" } else { "s" },
            if tl.interactive.len() == 1 { "is" } else { "are" },
            if tl.interactive.len() == 1 { "its" } else { "their" },
        ));
    }
    out
}

// ---- the parts a frame reaches ----

struct Rel {
    kind: String,
    /// Resolved in the package; None when it points outside it, at the
    /// package's own bookkeeping, or nowhere.
    target: Option<String>,
    raw_target: String,
    id: String,
    external: bool,
    span: (usize, usize),
}

/// `%20` and friends decoded (OPC part names are percent-encoded in targets).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// A relationship target as a part name, or None when it leaves the package
/// or names its bookkeeping (`[Content_Types].xml`, the package's `.rels`).
fn resolve(base_part: &str, target: &str) -> Option<String> {
    let target = percent_decode(target);
    let mut parts: Vec<&str> = Vec::new();
    let rel = match target.strip_prefix('/') {
        Some(abs) => abs,
        None => {
            parts.extend(
                base_part
                    .rsplit_once('/')
                    .map_or("", |(d, _)| d)
                    .split('/')
                    .filter(|s| !s.is_empty()),
            );
            target.as_str()
        }
    };
    for seg in rel.split('/') {
        match seg {
            ".." => {
                parts.pop()?;
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    let name = parts.join("/");
    let lower = name.to_lowercase();
    if name.is_empty() || lower == "[content_types].xml" || lower == "_rels/.rels" {
        return None;
    }
    Some(name)
}

fn read_rels(zip: &Zip, src: &dyn Source, part: &str) -> Option<(String, Vec<Rel>)> {
    let text = zip.read_text(src, &pptx::rels_name(part)).ok()?;
    let rels = {
        let doc = Document::parse(&text).ok()?;
        doc.descendants()
            .filter(|n| n.has_tag_name("Relationship"))
            .filter_map(|r| {
                let t = r.attribute("Type")?;
                let raw = r.attribute("Target")?;
                Some(Rel {
                    kind: t.rsplit('/').next().unwrap_or(t).to_string(),
                    target: resolve(part, raw),
                    raw_target: raw.to_string(),
                    id: r.attribute("Id").unwrap_or("").to_string(),
                    external: r.attribute("TargetMode") == Some("External"),
                    span: (r.range().start, r.range().end),
                })
            })
            .collect()
    };
    Some((text, rels))
}

/// Video and audio: a frame keeps the poster picture, never the media.
const MEDIA: &[&str] = &["video", "audio", "media"];

fn follows(r: &Rel) -> bool {
    !r.external
        && r.target.is_some()
        && !SKIP.contains(&r.kind.as_str())
        && !MEDIA.contains(&r.kind.as_str())
}

/// Every part reachable from `roots` through relationships a frame follows,
/// with each part's `.rels`, by the names the package gives them.
fn closure(zip: &Zip, src: &dyn Source, roots: &[String]) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut queue: VecDeque<String> = roots.iter().cloned().collect();
    while let Some(p) = queue.pop_front() {
        let Some(name) = zip.entry(&p).map(|e| e.name.clone()) else {
            continue;
        };
        if seen.len() >= PARTS_MAX || seen.contains(&name) {
            continue;
        }
        seen.insert(name.clone());
        if let Some(e) = zip.entry(&pptx::rels_name(&name)) {
            seen.insert(e.name.clone());
        }
        if let Some((_, rels)) = read_rels(zip, src, &name) {
            queue.extend(rels.into_iter().filter(follows).filter_map(|r| r.target));
        }
    }
    seen
}

const PRES: &str = "ppt/presentation.xml";
/// Presentation-level parts every frames deck carries.
const PRES_KINDS: &[&str] = &["theme", "presProps", "viewProps", "tableStyles", "font"];

/// What one slide's frames depend on besides their own XML.
pub struct Reach {
    /// The parts they reach (the slide's own part excluded), with the
    /// presentation-level ones.
    pub parts: BTreeSet<String>,
    /// The slide's relationships (id, kind, target) and every reached
    /// part's name, CRC and size: a frame's picture changes only with these.
    pub stamp: Vec<u8>,
    /// Video or audio on the slide (drawn as their poster pictures).
    pub media: bool,
}

pub fn reach(zip: &Zip, src: &dyn Source, slide_part: &str) -> Reach {
    let rels = read_rels(zip, src, slide_part)
        .map(|(_, r)| r)
        .unwrap_or_default();
    let mut stamp = Vec::new();
    let mut sorted: Vec<&Rel> = rels.iter().collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));
    for r in &sorted {
        for chunk in [r.id.as_bytes(), r.kind.as_bytes(), r.raw_target.as_bytes()] {
            stamp.extend((chunk.len() as u32).to_le_bytes());
            stamp.extend(chunk);
        }
        stamp.push(u8::from(r.external));
    }
    let media = rels.iter().any(|r| MEDIA.contains(&r.kind.as_str()));
    let mut roots: Vec<String> = rels
        .into_iter()
        .filter(follows)
        .filter_map(|r| r.target)
        .collect();
    if let Some((_, rels)) = read_rels(zip, src, PRES) {
        roots.extend(
            rels.into_iter()
                .filter(|r| !r.external && PRES_KINDS.contains(&r.kind.as_str()))
                .filter_map(|r| r.target),
        );
    }
    roots.push(PRES.to_string());
    let parts = closure(zip, src, &roots);
    for p in &parts {
        if let Some(e) = zip.entry(p) {
            stamp.extend((p.len() as u32).to_le_bytes());
            stamp.extend(p.as_bytes());
            stamp.extend(e.crc.to_le_bytes());
            stamp.extend(e.size.to_le_bytes());
        }
    }
    Reach {
        parts,
        stamp,
        media,
    }
}

/// 128 bits from two passes (FNV-1a, and a multiply-xorshift), each chunk
/// length-prefixed: a frame's cache key.
pub fn hash(chunks: &[&[u8]]) -> String {
    let mut a: u64 = 0xcbf2_9ce4_8422_2325;
    let mut b: u64 = 0x6c62_272e_07bb_0142;
    let mut eat = |byte: u8| {
        a = (a ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        b = (b ^ u64::from(byte)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        b ^= b >> 29;
    };
    for c in chunks {
        for x in (c.len() as u64).to_le_bytes() {
            eat(x);
        }
        for x in *c {
            eat(*x);
        }
    }
    format!("{a:016x}{b:016x}")
}

// ---- the frames deck ----

/// A frame to pack: the slide it comes from and its XML.
pub struct FrameIn<'a> {
    pub part: &'a str,
    pub xml: &'a str,
}

#[derive(Debug)]
pub enum BuildError {
    /// Over `DECK_MAX`: the bytes it would take (at least).
    TooLarge(u64),
    Other(String),
}

impl From<String> for BuildError {
    fn from(s: String) -> Self {
        BuildError::Other(s)
    }
}

fn xml_head() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#
}

/// A name `taken` doesn't hold (ignoring case): `base`, or `base` with
/// `-2`, `-3`… before its extension.
fn free(base: &str, taken: &dyn Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    let (stem, ext) = base.rsplit_once('.').map_or((base, ""), |(s, e)| (s, e));
    (2..)
        .map(|n| {
            if ext.is_empty() {
                format!("{stem}-{n}")
            } else {
                format!("{stem}-{n}.{ext}")
            }
        })
        .find(|c| !taken(c))
        .unwrap_or_default()
}

/// A deck of `frames`, one slide each, in order. Copies only what they reach.
pub fn build(zip: &Zip, src: &dyn Source, frames: &[FrameIn]) -> Result<Vec<u8>, BuildError> {
    build_max(zip, src, frames, DECK_MAX)
}

pub fn build_max(
    zip: &Zip,
    src: &dyn Source,
    frames: &[FrameIn],
    max: u64,
) -> Result<Vec<u8>, BuildError> {
    let (pres_rels_text, pres_rels) = read_rels(zip, src, PRES)
        .ok_or_else(|| "the deck has no presentation relationships".to_string())?;
    let masters: Vec<&Rel> = pres_rels
        .iter()
        .filter(|r| r.kind == "slideMaster" && r.target.is_some())
        .collect();
    let kept_pres: Vec<&Rel> = pres_rels
        .iter()
        .filter(|r| !r.external && r.target.is_some() && PRES_KINDS.contains(&r.kind.as_str()))
        .collect();

    // What the frames reach.
    let mut sources: Vec<&str> = frames.iter().map(|f| f.part).collect();
    sources.sort_unstable();
    sources.dedup();
    let mut slide_rels: BTreeMap<&str, (String, Vec<Rel>)> = BTreeMap::new();
    let mut roots: Vec<String> = kept_pres.iter().filter_map(|r| r.target.clone()).collect();
    for p in &sources {
        let (text, rels) =
            read_rels(zip, src, p).ok_or_else(|| format!("{p} has no relationships"))?;
        roots.extend(
            rels.iter()
                .filter(|r| follows(r))
                .filter_map(|r| r.target.clone()),
        );
        slide_rels.insert(p, (text, rels));
    }
    let mut parts = closure(zip, src, &roots);
    let lower = |s: &str| s.to_lowercase();
    parts.retain(|p| {
        let l = lower(p);
        l != PRES && l != "ppt/_rels/presentation.xml.rels"
    });
    let reached: BTreeSet<String> = masters
        .iter()
        .filter_map(|m| m.target.as_deref())
        .filter(|t| zip.entry(t).is_some_and(|e| parts.contains(&e.name)))
        .map(str::to_string)
        .collect();

    // Names for the frames that nothing in the package or the copy holds.
    let taken_part =
        |n: &str| zip.entry(n).is_some() || parts.iter().any(|p| p.eq_ignore_ascii_case(n));
    let mut names: Vec<String> = Vec::with_capacity(frames.len());
    for i in 0..frames.len() {
        let n = free(&format!("ppt/slides/chimaera-frame{}.xml", i + 1), &|c| {
            taken_part(c) || names.iter().any(|x| x.eq_ignore_ascii_case(c))
        });
        names.push(n);
    }
    let mut rids: Vec<String> = Vec::with_capacity(frames.len());
    for i in 0..frames.len() {
        let r = free(&format!("rIdChimaeraFrame{}", i + 1), &|c| {
            pres_rels.iter().any(|r| r.id == c) || rids.iter().any(|x| x == c)
        });
        rids.push(r);
    }

    // Before reading any media: the copies alone must fit.
    let copied: u64 = parts
        .iter()
        .filter_map(|p| zip.entry(p))
        .map(|e| e.compressed_len() + 76 + 2 * e.name.len() as u64)
        .sum();
    if copied > max {
        return Err(BuildError::TooLarge(copied));
    }

    let mut w = Writer::new();
    // [Content_Types].xml: the defaults, the overrides of copied parts, the frames.
    let ct = zip.read_text(src, "[Content_Types].xml")?;
    let ct_new = {
        let doc = Document::parse(&ct).map_err(|e| format!("[Content_Types].xml: {e}"))?;
        let root = doc.root_element();
        let mut s = format!(
            r#"{}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
            xml_head()
        );
        for c in elems(root) {
            let keep = match c.tag_name().name() {
                "Default" => true,
                "Override" => c.attribute("PartName").is_some_and(|p| {
                    let p = percent_decode(p.trim_start_matches('/'));
                    p.eq_ignore_ascii_case(PRES) || parts.iter().any(|x| x.eq_ignore_ascii_case(&p))
                }),
                _ => false,
            };
            if keep {
                s.push_str(&ct[c.range()]);
            }
        }
        for n in &names {
            s.push_str(&format!(
                r#"<Override PartName="/{n}" ContentType="{CT_SLIDE}"/>"#
            ));
        }
        s.push_str("</Types>");
        s
    };
    w.deflated("[Content_Types].xml", ct_new.as_bytes())?;
    w.deflated(
        "_rels/.rels",
        format!(
            r#"{}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#,
            xml_head()
        )
        .as_bytes(),
    )?;

    // presentation.xml: only the frames, only the masters they reach; no
    // custom shows, sections or notes masters, which name the old slides.
    let pres = zip.read_text(src, PRES)?;
    let pres_new = {
        let doc = Document::parse(&pres).map_err(|e| format!("{PRES}: {e}"))?;
        let root = doc.root_element();
        let p = prefix_of(qname(&pres, root));
        let r_attr = match root.lookup_prefix(NS_R) {
            Some(r) => format!("{r}:id"),
            None => format!(r#"xmlns:chr="{NS_R}" chr:id"#),
        };
        let list: String = rids
            .iter()
            .enumerate()
            .map(|(i, rid)| format!(r#"<{p}sldId id="{}" {r_attr}="{rid}"/>"#, 256 + i))
            .collect();
        let new_list = format!("<{p}sldIdLst>{list}</{p}sldIdLst>");
        let mut edits: Vec<Edit> = Vec::new();
        let mut placed = false;
        for c in elems(root) {
            if c.tag_name().namespace() != Some(NS_P) {
                continue;
            }
            match c.tag_name().name() {
                "sldIdLst" => {
                    edits.push((c.range().start, c.range().end, new_list.clone()));
                    placed = true;
                }
                "sldMasterIdLst" => {
                    for m in elems(c) {
                        let rid = m.attribute((NS_R, "id")).unwrap_or("");
                        let keep = masters.iter().any(|r| {
                            r.id == rid && r.target.as_ref().is_some_and(|t| reached.contains(t))
                        });
                        if !keep {
                            edits.push((m.range().start, m.range().end, String::new()));
                        }
                    }
                }
                "notesMasterIdLst" | "handoutMasterIdLst" | "custShowLst" | "extLst" => {
                    edits.push((c.range().start, c.range().end, String::new()));
                }
                "sldSz" if !placed => {
                    edits.push((c.range().start, c.range().start, new_list.clone()));
                    placed = true;
                }
                _ => {}
            }
        }
        apply(&pres, edits)
    };
    w.deflated(PRES, pres_new.as_bytes())?;
    let mut prels = format!(
        r#"{}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        xml_head()
    );
    for r in pres_rels.iter().filter(|r| {
        let Some(t) = &r.target else { return false };
        (r.kind == "slideMaster" && reached.contains(t))
            || (!r.external
                && PRES_KINDS.contains(&r.kind.as_str())
                && zip.entry(t).is_some_and(|e| parts.contains(&e.name)))
    }) {
        prels.push_str(&pres_rels_text[r.span.0..r.span.1]);
    }
    for (n, rid) in names.iter().zip(&rids) {
        let target = n.trim_start_matches("ppt/");
        prels.push_str(&format!(
            r#"<Relationship Id="{rid}" Type="{REL_SLIDE}" Target="{target}"/>"#
        ));
    }
    prels.push_str("</Relationships>");
    w.deflated("ppt/_rels/presentation.xml.rels", prels.as_bytes())?;

    // The frames, each with its slide's relationships (those it follows;
    // video and audio stay out, their poster pictures stay in).
    for (f, name) in frames.iter().zip(&names) {
        w.deflated_fast(name, f.xml.as_bytes())?;
        let (text, rels) = &slide_rels[f.part];
        let edits: Vec<Edit> = rels
            .iter()
            .filter(|r| {
                !r.external
                    && (SKIP.contains(&r.kind.as_str())
                        || MEDIA.contains(&r.kind.as_str())
                        || r.target.is_none())
            })
            .map(|r| (r.span.0, r.span.1, String::new()))
            .collect();
        w.deflated(&pptx::rels_name(name), apply(text, edits).as_bytes())?;
        if w.len() as u64 > max {
            return Err(BuildError::TooLarge(w.len() as u64 + copied));
        }
    }
    for p in &parts {
        let raw = zip.raw(src, p, max)?;
        w.raw(p, &raw)?;
        if w.len() as u64 > max {
            return Err(BuildError::TooLarge(w.len() as u64));
        }
    }
    Ok(w.finish())
}

/// Labels: `before click 1` (state 0 of a slide with clicks; as it appears,
/// after what starts by itself), `after click k`, `as it appears`.
pub fn state_label(k: usize, states: usize) -> String {
    match (k, states) {
        (0, 1) => "as it appears".into(),
        (0, _) => "before click 1".into(),
        (k, _) => format!("after click {k}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pptx;
    use crate::zip::Zip;
    use chimaera_plugin_api::serde_json::{self, Value};

    fn fixture(rel: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/tests/fixtures/timing/{rel}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn corpus(name: &str) -> Vec<u8> {
        fixture(&format!("decks/{name}.pptx"))
    }

    pub const DECKS: &[&str] = &[
        "agent-written",
        "agent-written-raw",
        "autofit",
        "colours",
        "emphasis",
        "entrances",
        "exits-emphasis",
        "filters",
        "interactive",
        "morph",
        "objects",
        "order",
        "paragraphs",
        "paths",
        "transitions",
        "triggers",
    ];

    /// A corpus deck with parts replaced or added (and some dropped).
    fn repack(name: &str, replace: &[(&str, String)], drop: &[&str]) -> Vec<u8> {
        let bytes = corpus(name);
        let z = Zip::open(&bytes).unwrap();
        let mut w = Writer::new();
        for e in &z.entries {
            if drop.contains(&e.name.as_str()) || replace.iter().any(|(p, _)| *p == e.name) {
                continue;
            }
            w.raw(&e.name, &z.raw(&bytes, &e.name, 1 << 30).unwrap())
                .unwrap();
        }
        for (p, x) in replace {
            w.deflated(p, x.as_bytes()).unwrap();
        }
        w.finish()
    }

    fn pairs(v: &Value) -> BTreeMap<String, (f64, f64)> {
        v.as_object()
            .map(|o| {
                o.iter()
                    .map(|(k, xy)| {
                        (
                            k.clone(),
                            (xy[0].as_f64().unwrap(), xy[1].as_f64().unwrap()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn nums(v: &Value) -> BTreeMap<String, f64> {
        v.as_object()
            .map(|o| {
                o.iter()
                    .map(|(k, x)| (k.clone(), x.as_f64().unwrap()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn json_clr(v: &Value) -> Clr {
        Clr {
            ty: v["type"].as_str().unwrap().into(),
            attrs: v["attrs"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, x)| (k.clone(), x.as_str().unwrap().into()))
                .collect(),
            mods: v["mods"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    (
                        m["name"].as_str().unwrap().into(),
                        m["val"].as_str().map(Into::into),
                    )
                })
                .collect(),
        }
    }

    fn colors(v: &Value) -> BTreeMap<String, timing::HeldColors> {
        let part = |p: &Value| -> Option<HeldColor> {
            p.as_object()?;
            Some(HeldColor {
                to: p.get("to").map(|x| std::sync::Arc::new(json_clr(x))),
                by: p["by"].as_array().map_or(Vec::new(), |a| {
                    a.iter().map(|x| std::sync::Arc::new(json_clr(x))).collect()
                }),
                solid: p["solid"].as_bool().unwrap_or(false),
                on: p["on"].as_bool(),
            })
        };
        v.as_object()
            .map(|o| {
                o.iter()
                    .map(|(k, c)| {
                        (
                            k.clone(),
                            timing::HeldColors {
                                fill: part(&c["fill"]),
                                line: part(&c["line"]),
                                text: part(&c["text"]),
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Where a kept shape lands: its path, its own held size about its
    /// centre, then each group's around it about the group's centre.
    fn landed(o: &pptx::Shape, orig: &Slide, st: &State, w: i64, h: i64) -> (f64, f64, f64, f64) {
        let r = o.rect.unwrap();
        let (fx, fy) = st
            .moved
            .get(&o.id.to_string())
            .copied()
            .unwrap_or((0.0, 0.0));
        let (sx, sy) = st
            .scale
            .get(&o.id.to_string())
            .copied()
            .unwrap_or((1.0, 1.0));
        // Its body's own grow (R32) sizes the box too.
        let (bx, by) = st
            .scale
            .get(&format!("{}:bg", o.id))
            .copied()
            .unwrap_or((1.0, 1.0));
        let (sx, sy) = (sx * bx, sy * by);
        let (mut cx, mut cy) = (
            r.x as f64 + r.w as f64 / 2.0 + (fx * w as f64).round(),
            r.y as f64 + r.h as f64 / 2.0 + (fy * h as f64).round(),
        );
        let (mut rw, mut rh) = (r.w as f64 * sx, r.h as f64 * sy);
        let mut g = o.group;
        while let Some(gid) = g {
            let gs = orig.shape(gid).unwrap();
            if let (Some(gr), Some((gx, gy))) = (gs.rect, st.scale.get(&gid.to_string()).copied()) {
                let (gcx, gcy) = (
                    gr.x as f64 + gr.w as f64 / 2.0,
                    gr.y as f64 + gr.h as f64 / 2.0,
                );
                cx = gcx + (cx - gcx) * gx;
                cy = gcy + (cy - gcy) * gy;
                rw *= gx;
                rh *= gy;
            }
            g = gs.group;
        }
        (cx - rw / 2.0, cy - rh / 2.0, rw, rh)
    }

    /// The golden states of a deck: (part, [(hidden, moved)]).
    fn golden(name: &str) -> Vec<(String, Vec<State>)> {
        let v: Value = serde_json::from_slice(&fixture(&format!("goldens/{name}.json"))).unwrap();
        v["slides"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                let states = s["states"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|st| State {
                        hidden: st["hidden"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|h| h.as_str().unwrap().to_string())
                            .collect(),
                        moved: st["moved"]
                            .as_object()
                            .unwrap()
                            .iter()
                            .map(|(k, xy)| {
                                (
                                    k.clone(),
                                    (xy[0].as_f64().unwrap(), xy[1].as_f64().unwrap()),
                                )
                            })
                            .collect(),
                        scale: pairs(&st["scale"]),
                        turn: nums(&st["turn"]),
                        opacity: nums(&st["opacity"]),
                        color: colors(&st["color"]),
                    })
                    .collect();
                (s["part"].as_str().unwrap().to_string(), states)
            })
            .collect()
    }

    /// Whether a paragraph is painted clear: every run's fill and the bullet
    /// colour at alpha 0, outline none.
    fn clear_para(p: Node) -> bool {
        let alpha0 = |n: Node| {
            n.descendants()
                .any(|d| is(d, NS_A, "alpha") && d.attribute("val") == Some("0"))
        };
        let runs: Vec<Node> = p
            .descendants()
            .filter(|d| is(*d, NS_A, "r") || is(*d, NS_A, "fld"))
            .collect();
        let bullet = kid(p, NS_A, "pPr")
            .and_then(|pp| kid(pp, NS_A, "buClr"))
            .is_some_and(alpha0);
        bullet
            && runs.iter().all(|r| {
                kid(*r, NS_A, "rPr").is_some_and(|rp| {
                    kid(rp, NS_A, "solidFill").is_some_and(alpha0)
                        && kid(rp, NS_A, "ln").is_some_and(|l| kid(l, NS_A, "noFill").is_some())
                        && kid(rp, NS_A, "effectLst").is_some()
                })
            })
    }

    fn hidden_para(hidden: &[String], id: u32, i: usize) -> bool {
        hidden.iter().any(|key| {
            key.strip_prefix(&format!("{id}:p"))
                .and_then(|r| r.split_once('-'))
                .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
                .is_some_and(|(a, b)| a <= i && i <= b)
        })
    }

    #[test]
    fn every_corpus_frame_shows_exactly_its_golden_state() {
        let mut frames_seen = 0;
        let mut fills_checked = 0;
        for name in DECKS {
            let bytes = corpus(name);
            let z = Zip::open(&bytes).unwrap();
            let deck = pptx::read(&z, &bytes).unwrap();
            let gold = golden(name);
            let mut xmls: Vec<(String, String)> = Vec::new();
            let mut which: Vec<(usize, State)> = Vec::new();
            for (part, states) in &gold {
                let s = deck.slides.iter().find(|s| &s.part == part).unwrap();
                let xml = z.read_text(&bytes, part).unwrap();
                let list: Vec<(usize, &State)> = states.iter().enumerate().collect();
                each_frame(&xml, &list, deck.w, deck.h, s, |k, f| {
                    xmls.push((part.clone(), f.xml));
                    which.push((s.n, states[k].clone()));
                })
                .unwrap();
            }
            let ins: Vec<FrameIn> = xmls
                .iter()
                .map(|(p, x)| FrameIn { part: p, xml: x })
                .collect();
            let pack = build(&z, &bytes, &ins).unwrap();
            let pz = Zip::open(&pack).unwrap();
            let back = pptx::read(&pz, &pack).unwrap();
            assert_eq!(back.slides.len(), which.len(), "{name}");
            for (f, (n, st)) in back.slides.iter().zip(&which) {
                frames_seen += 1;
                let orig = &deck.slides[n - 1];
                let ctx = format!("{name} slide {n} {:?}", st.hidden);
                let xml = pz.read_text(&pack, &f.part).unwrap();
                let oxml = z.read_text(&bytes, &orig.part).unwrap();
                assert!(
                    !xml.contains("p:timing>") && !xml.contains("<p:transition"),
                    "{ctx}"
                );
                assert_eq!(f.layout, orig.layout, "{ctx}");
                // Shapes: the golden's hidden shape keys gone, with what is in
                // a hidden group; everything else there, where its path ends.
                let gone = |id: u32| {
                    let mut g = Some(id);
                    while let Some(x) = g {
                        if st.hidden.contains(&x.to_string()) {
                            return true;
                        }
                        g = orig.shape(x).and_then(|s| s.group);
                    }
                    false
                };
                let want: Vec<u32> = orig
                    .shapes
                    .iter()
                    .map(|s| s.id)
                    .filter(|id| !gone(*id))
                    .collect();
                let got: Vec<u32> = f.shapes.iter().map(|s| s.id).collect();
                assert_eq!(got, want, "{ctx}");
                let kept: Vec<&pptx::Shape> = orig.shapes.iter().filter(|s| !gone(s.id)).collect();
                for (g, o) in f.shapes.iter().zip(kept) {
                    // Paths, held sizes about the centre, held turns.
                    let (x, y, rw, rh) = landed(o, orig, st, deck.w, deck.h);
                    let r = g.rect.unwrap();
                    let near = |a: i64, b: f64| (a as f64 - b).abs() <= 3.0;
                    assert!(
                        near(r.x, x) && near(r.y, y) && near(r.w, rw) && near(r.h, rh),
                        "{ctx} #{}: {r:?} vs {:?}",
                        g.id,
                        (x, y, rw, rh)
                    );
                    let turn = st.turn.get(&g.id.to_string()).copied().unwrap_or(0.0);
                    assert_eq!(
                        g.rot,
                        (o.rot + (turn * 60_000.0).round() as i64).rem_euclid(21_600_000),
                        "{ctx} #{}",
                        g.id
                    );
                    assert_eq!(g.text(), o.text(), "the text itself stays");
                    // Held colours: a `to` is the colour as PowerPoint holds it (R33); a `by` the
                    // colour model's on what was drawn; transparency an alpha.
                    let key = g.id.to_string();
                    let op = st.opacity.get(&key).copied().unwrap_or(1.0);
                    let held = st.color.get(&key);
                    let pal = &orig.palette;
                    if let Some(f) = held.and_then(|c| c.fill.as_ref()) {
                        // The fill as drawn before (its own, or its style's),
                        // and as the frame has it.
                        let odoc = Document::parse(&oxml).unwrap();
                        let fdoc = Document::parse(&xml).unwrap();
                        let node = |d: &'_ Document| {
                            let t = d.descendants().find(|n| is(*n, NS_P, "spTree")).unwrap();
                            index(t)[&g.id][0].range()
                        };
                        let on = odoc
                            .descendants()
                            .find(|n| n.range() == node(&odoc))
                            .unwrap();
                        let fnode = fdoc
                            .descendants()
                            .find(|n| n.range() == node(&fdoc))
                            .unwrap();
                        let before = drawn_fill(on, &orig.styles);
                        let now = pr_of(fnode).and_then(explicit_fill).map(XEl::of);
                        let mut ok = true;
                        let want = match &f.to {
                            Some(to) => Some(solid_el(&faded(&color::held_to(to), op))),
                            None => before
                                .as_ref()
                                .and_then(|b| repaint(b, Some(f), op, pal, &mut ok)),
                        };
                        if g.elem != "grpSp" && want.is_some() {
                            assert_eq!(now, want, "{ctx} #{} fill", g.id);
                            assert!(ok);
                            fills_checked += 1;
                        }
                    }
                    if let Some(t) = held.and_then(|c| c.text.as_ref()) {
                        for (pg, po) in g.paras.iter().zip(&o.paras) {
                            for (rg, ro) in pg.runs.iter().zip(&po.runs) {
                                if ro.text.trim().is_empty() {
                                    continue;
                                }
                                let want = match &t.to {
                                    Some(to) => Some(faded(&color::held_to(to), op)),
                                    None => ro.clr.as_ref().and_then(|d| {
                                        color::held_color(color::resolve(d, pal), t, pal)
                                            .map(|c| srgb(c, op))
                                    }),
                                };
                                assert_eq!(rg.clr, want, "{ctx} #{} text", g.id);
                            }
                        }
                    }
                    if op < 1.0 && held.is_none() {
                        if let Some(c) = &g.fill_clr {
                            assert_eq!(
                                c.mods
                                    .iter()
                                    .find(|(n, _)| n == "alpha")
                                    .and_then(|(_, v)| v.clone()),
                                Some(((op * 100000.0).round() as i64).to_string()),
                                "{ctx} #{} alpha",
                                g.id
                            );
                        }
                    }
                }
                // Paragraphs, in every copy of the shape (Choice and Fallback).
                let doc = Document::parse(&xml).unwrap();
                let tree = doc.descendants().find(|n| is(*n, NS_P, "spTree")).unwrap();
                for (id, nodes) in index(tree) {
                    for node in nodes {
                        for (i, p) in paragraphs(node).into_iter().enumerate() {
                            if !has_runs(p) {
                                continue;
                            }
                            assert_eq!(
                                clear_para(p),
                                hidden_para(&st.hidden, id, i),
                                "{ctx} #{id} ¶{i}"
                            );
                        }
                    }
                }
            }
        }
        assert!(frames_seen > 80, "{frames_seen}");
        assert!(fills_checked > 20, "{fills_checked}");
    }

    const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

    fn sld(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld {NS}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{body}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
        )
    }

    fn hide(keys: &[&str]) -> State {
        State {
            hidden: keys.iter().map(|k| k.to_string()).collect(),
            ..State::default()
        }
    }

    fn moved(key: &str, d: (f64, f64)) -> State {
        let mut m = BTreeMap::new();
        m.insert(key.to_string(), d);
        State {
            moved: m,
            ..State::default()
        }
    }

    #[test]
    fn a_hidden_run_overrides_every_inherited_paint_in_schema_order() {
        let xml = sld(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="4" name="B"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:pPr lvl="1"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:buClr><a:srgbClr val="FF0000"/></a:buClr><a:buBlip/></a:pPr><a:r><a:rPr lang="en-US" sz="2000" u="sng"><a:ln w="1"/><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill><a:highlight><a:srgbClr val="FFFF00"/></a:highlight><a:latin typeface="Arial"/><a:hlinkClick r:id="rId9"/></a:rPr><a:t>x</a:t></a:r><a:r/><a:fld id="{1}" type="slidenum"/><a:fld id="{2}" type="datetime1"><a:t>today</a:t></a:fld><a:r><a:t>y</a:t></a:r></a:p><a:p><a:r><a:t>z</a:t></a:r></a:p></p:txBody></p:sp>"#,
        );
        let f = frame_xml(&xml, &hide(&["4:p0-0"]), 100, 100, &Slide::default()).unwrap();
        let c = r#"<a:srgbClr val="000000"><a:alpha val="0"/></a:srgbClr>"#;
        let paint = format!(
            r#"<a:ln><a:noFill/></a:ln><a:solidFill>{c}</a:solidFill><a:effectLst/><a:highlight>{c}</a:highlight>"#
        );
        let x = &f.xml;
        assert!(x.contains(&format!(r#"<a:pPr lvl="1"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:buClr>{c}</a:buClr><a:buNone/></a:pPr>"#)), "{x}");
        assert!(x.contains(&format!(r#"<a:rPr lang="en-US" sz="2000" u="none">{paint}<a:latin typeface="Arial"/></a:rPr><a:t>x</a:t>"#)), "{x}");
        assert!(
            x.contains(&format!(r#"<a:r><a:rPr u="none">{paint}</a:rPr></a:r>"#)),
            "self-closing run opened: {x}"
        );
        assert!(
            x.contains(&format!(
                r#"<a:fld id="{{1}}" type="slidenum"><a:rPr u="none">{paint}</a:rPr></a:fld>"#
            )),
            "{x}"
        );
        assert!(x.contains(&format!(r#"<a:fld id="{{2}}" type="datetime1"><a:rPr u="none">{paint}</a:rPr><a:t>today</a:t>"#)), "{x}");
        assert!(
            x.contains(&format!(
                r#"<a:r><a:rPr u="none">{paint}</a:rPr><a:t>y</a:t>"#
            )),
            "{x}"
        );
        assert!(!x.contains("hlinkClick"), "a link may colour its own text");
        assert!(x.contains("<a:p><a:r><a:t>z</a:t></a:r></a:p>"));
        assert!(Document::parse(x).is_ok());
    }

    #[test]
    fn alternate_content_is_cut_whole_only_around_a_lone_shape() {
        let sp = |id: u32, n: &str| {
            format!(r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{n}"/></p:nvSpPr></p:sp>"#)
        };
        let pic = |id: u32, n: &str| {
            format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="{n}"/></p:nvPicPr></p:pic>"#)
        };
        let xml = sld(&format!(
            r#"<mc:AlternateContent><mc:Choice Requires="a14">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent><mc:AlternateContent><mc:Choice Requires="a14">{}{}</mc:Choice><mc:Fallback>{}{}</mc:Fallback></mc:AlternateContent>"#,
            sp(6, "Eq"),
            pic(6, "EqPic"),
            sp(7, "Ink1"),
            sp(8, "Ink2"),
            pic(7, "Ink1Pic"),
            pic(8, "Ink2Pic")
        ));
        let f = frame_xml(&xml, &hide(&["6", "7"]), 100, 100, &Slide::default()).unwrap();
        let x = &f.xml;
        assert!(!x.contains("\"Eq\"") && !x.contains("EqPic"), "{x}");
        assert_eq!(x.matches("<mc:AlternateContent>").count(), 1, "{x}");
        assert!(
            !x.contains("Ink1") && x.contains("\"Ink2\"") && x.contains("Ink2Pic"),
            "{x}"
        );
    }

    #[test]
    fn a_move_lands_in_the_xfrm_it_has_and_stays_in_range() {
        // An xfrm without an offset gets one inside it.
        let xml = sld(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="3" name="S"/></p:nvSpPr><p:spPr><a:xfrm><a:ext cx="10" cy="10"/></a:xfrm></p:spPr></p:sp>"#,
        );
        let f = frame_xml(&xml, &moved("3", (0.5, 0.25)), 1000, 400, &Slide::default()).unwrap();
        assert!(
            f.xml
                .contains(r#"<a:xfrm><a:off x="500" y="100"/><a:ext cx="10" cy="10"/></a:xfrm>"#),
            "{}",
            f.xml
        );
        assert_eq!(f.xml.matches("<a:xfrm>").count(), 1);
        // Absurd offsets: clamped to ten slide sizes; non-finite: not moved.
        let xml = sld(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="3" name="S"/></p:nvSpPr><p:spPr><a:xfrm><a:off x="9223372036854775000" y="0"/><a:ext cx="10" cy="10"/></a:xfrm></p:spPr></p:sp>"#,
        );
        let f = frame_xml(
            &xml,
            &moved("3", (1e300, 0.0)),
            1000,
            400,
            &Slide::default(),
        )
        .unwrap();
        assert!(f.xml.contains(r#"<a:off x="10000" y="0"/>"#), "{}", f.xml);
        let f = frame_xml(
            &xml,
            &moved("3", (f64::NAN, 0.0)),
            1000,
            400,
            &Slide::default(),
        )
        .unwrap();
        assert!(
            f.xml.contains("9223372036854775000") && f.notes.len() == 1,
            "{:?}",
            f.notes
        );
    }

    #[test]
    fn a_move_inside_a_rotated_flipped_scaled_group_is_undone_through_it() {
        let g = |rot, fh, fv, s| GroupXf {
            rot,
            flip_h: fh,
            flip_v: fv,
            sx: s,
            sy: s,
        };
        let close =
            |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9;
        // Expected values worked out by hand: a group turned 90° clockwise
        // draws its local "up" (0,-1) as screen "right"; so 100 right on the
        // slide is 100 up inside it.
        assert!(close(
            child_delta(&[g(5_400_000, false, false, 1.0)], (100.0, 0.0)),
            (0.0, -100.0)
        ));
        // Mirrored left-right: right is left.
        assert!(close(
            child_delta(&[g(0, true, false, 1.0)], (100.0, 40.0)),
            (-100.0, 40.0)
        ));
        // Mirrored top-bottom and drawn at twice its child size.
        assert!(close(
            child_delta(&[g(0, false, true, 2.0)], (100.0, 40.0)),
            (50.0, -20.0)
        ));
        // Turned 90°, mirrored left-right, twice its size: up 100 → x 0, y −50.
        assert!(close(
            child_delta(&[g(5_400_000, true, false, 2.0)], (100.0, 0.0)),
            (0.0, -50.0)
        ));
        // Turned 180°: everything reversed. Two groups: outer then inner.
        assert!(close(
            child_delta(&[g(10_800_000, false, false, 1.0)], (30.0, 10.0)),
            (-30.0, -10.0)
        ));
        assert!(close(
            child_delta(
                &[g(0, false, false, 2.0), g(0, true, false, 1.0)],
                (100.0, 0.0)
            ),
            (-50.0, 0.0)
        ));
        // Through the XML: a group at 2× turned 90°.
        let xml = sld(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="9" name="G"/></p:nvGrpSpPr><p:grpSpPr><a:xfrm rot="5400000"><a:off x="0" y="0"/><a:ext cx="200" cy="200"/><a:chOff x="0" y="0"/><a:chExt cx="100" cy="100"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="10" name="In"/></p:nvSpPr><p:spPr><a:xfrm><a:off x="50" y="70"/><a:ext cx="1" cy="1"/></a:xfrm></p:spPr></p:sp></p:grpSp>"#,
        );
        let f = frame_xml(
            &xml,
            &moved("10", (0.1, 0.0)),
            1000,
            1000,
            &Slide::default(),
        )
        .unwrap();
        // 100 right on the slide = 50 up in child space: (50, 70 − 50).
        assert!(f.xml.contains(r#"<a:off x="50" y="20"/>"#), "{}", f.xml);
    }

    fn pack_of(bytes: &[u8], part: &str) -> Vec<u8> {
        let bytes = bytes.to_vec();
        let z = Zip::open(&bytes).unwrap();
        let xml = z.read_text(&bytes, part).unwrap();
        build(&z, &bytes, &[FrameIn { part, xml: &xml }]).unwrap()
    }

    #[test]
    fn a_frame_key_covers_the_slides_own_relationships() {
        let rels = |layout: &str, image: Option<&str>| {
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/{layout}"/>{}</Relationships>"#,
                image.map(|i| format!(r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/{i}"/>"#)).unwrap_or_default()
            )
        };
        let key = |bytes: &Vec<u8>, part: &str| {
            let z = Zip::open(bytes).unwrap();
            let xml = z.read_text(bytes, part).unwrap();
            hash(&[xml.as_bytes(), &reach(&z, bytes, part).stamp])
        };
        // The same XML on another layout of the same master: another key.
        let a = repack(
            "triggers",
            &[(
                "ppt/slides/_rels/slide1.xml.rels",
                rels("slideLayout2.xml", None),
            )],
            &[],
        );
        let b = repack(
            "triggers",
            &[(
                "ppt/slides/_rels/slide1.xml.rels",
                rels("slideLayout3.xml", None),
            )],
            &[],
        );
        assert_ne!(
            key(&a, "ppt/slides/slide1.xml"),
            key(&b, "ppt/slides/slide1.xml")
        );
        // Two slides with the same XML, pointing at different pictures.
        let xml = corpus_text("triggers", "ppt/slides/slide1.xml");
        let c = repack(
            "triggers",
            &[
                ("ppt/slides/slide2.xml", xml.clone()),
                (
                    "ppt/slides/_rels/slide1.xml.rels",
                    rels("slideLayout2.xml", Some("one.png")),
                ),
                (
                    "ppt/slides/_rels/slide2.xml.rels",
                    rels("slideLayout2.xml", Some("two.png")),
                ),
                ("ppt/media/one.png", "1".into()),
                ("ppt/media/two.png", "22".into()),
            ],
            &[],
        );
        assert_ne!(
            key(&c, "ppt/slides/slide1.xml"),
            key(&c, "ppt/slides/slide2.xml")
        );
        // And the same picture behind both: the same key.
        let d = repack(
            "triggers",
            &[
                ("ppt/slides/slide2.xml", xml),
                (
                    "ppt/slides/_rels/slide1.xml.rels",
                    rels("slideLayout2.xml", Some("one.png")),
                ),
                (
                    "ppt/slides/_rels/slide2.xml.rels",
                    rels("slideLayout2.xml", Some("one.png")),
                ),
                ("ppt/media/one.png", "1".into()),
            ],
            &[],
        );
        assert_eq!(
            key(&d, "ppt/slides/slide1.xml"),
            key(&d, "ppt/slides/slide2.xml")
        );
        let r = reach(&Zip::open(&d).unwrap(), &d, "ppt/slides/slide1.xml");
        assert!(r.parts.contains("ppt/media/one.png") && r.parts.contains("ppt/presentation.xml"));
        assert!(
            !r.parts.iter().any(|p| p.starts_with("ppt/slides/slide")),
            "{:?}",
            r.parts
        );
        assert_ne!(hash(&[b"ab", b"c"]), hash(&[b"a", b"bc"]));
        let (x, y) = (hash(&[b"one"]), hash(&[b"two"]));
        assert!(x[..16] != y[..16] && x[16..] != y[16..]);
    }

    fn corpus_text(name: &str, part: &str) -> String {
        let b = corpus(name);
        Zip::open(&b).unwrap().read_text(&b, part).unwrap()
    }

    #[test]
    fn names_resolve_decoded_and_without_case_and_never_leave_the_package() {
        assert_eq!(
            resolve("ppt/slides/slide1.xml", "../media/my%20pic.png").as_deref(),
            Some("ppt/media/my pic.png")
        );
        assert_eq!(
            resolve("ppt/slides/slide1.xml", "/ppt/x.xml").as_deref(),
            Some("ppt/x.xml")
        );
        assert_eq!(resolve("ppt/slides/slide1.xml", "../../../x.xml"), None);
        assert_eq!(
            resolve("ppt/slides/slide1.xml", "../../[Content_Types].xml"),
            None
        );
        assert_eq!(resolve("ppt/slides/slide1.xml", "../../_rels/.rels"), None);
        let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../SlideLayouts/SLIDELAYOUT2.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/a%20b.png"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../../[Content_Types].xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/video" Target="../media/clip.mp4"/><Relationship Id="rId5" Type="http://schemas.microsoft.com/office/2007/relationships/media" Target="../media/clip.mp4"/></Relationships>"#;
        // A part already named like a frame: the frame takes another name.
        let b = repack(
            "triggers",
            &[
                ("ppt/slides/_rels/slide1.xml.rels", rels.to_string()),
                ("ppt/media/a b.png", "img".into()),
                ("ppt/media/clip.mp4", "x".repeat(5000)),
                ("ppt/slides/Chimaera-Frame1.xml", "<x/>".into()),
            ],
            &[],
        );
        let z = Zip::open(&b).unwrap();
        let r = reach(&z, &b, "ppt/slides/slide1.xml");
        assert!(r.media);
        assert!(
            r.parts.contains("ppt/slideLayouts/slideLayout2.xml"),
            "{:?}",
            r.parts
        );
        assert!(r.parts.contains("ppt/media/a b.png"));
        assert!(!r
            .parts
            .iter()
            .any(|p| p.ends_with(".mp4") || p.contains("Content_Types")));
        let pack = pack_of(&b, "ppt/slides/slide1.xml");
        let pz = Zip::open(&pack).unwrap();
        let names: Vec<&str> = pz.entries.iter().map(|e| e.name.as_str()).collect();
        assert!(
            names.contains(&"ppt/slides/chimaera-frame1-2.xml"),
            "{names:?}"
        );
        assert!(!names.iter().any(|n| n.ends_with(".mp4")), "{names:?}");
        assert_eq!(
            names
                .iter()
                .filter(|n| n.eq_ignore_ascii_case("[Content_Types].xml"))
                .count(),
            1
        );
        let frels = pz
            .read_text(&pack, "ppt/slides/_rels/chimaera-frame1-2.xml.rels")
            .unwrap();
        assert!(
            frels.contains("a%20b.png")
                && !frels.contains("Content_Types")
                && !frels.contains("clip.mp4"),
            "{frels}"
        );
        let back = pptx::read(&pz, &pack).unwrap();
        assert_eq!(back.slides.len(), 1);
    }

    #[test]
    fn custom_shows_sections_and_notes_masters_leave_the_frames_deck() {
        let pres = corpus_text("triggers", "ppt/presentation.xml");
        let pres = pres.replace(
            "</p:presentation>",
            r#"<p:custShowLst><p:custShow name="S" id="0"><p:sldLst><p:sld r:id="rId2"/></p:sldLst></p:custShow></p:custShowLst><p:extLst><p:ext uri="{521415D9-36F7-43E2-AB2F-B90AF26B5E84}"><p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p14:section name="A" id="{1}"><p14:sldIdLst><p14:sldId id="256"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>"#,
        );
        let b = repack("triggers", &[("ppt/presentation.xml", pres)], &[]);
        let pack = pack_of(&b, "ppt/slides/slide1.xml");
        let pz = Zip::open(&pack).unwrap();
        let p = pz.read_text(&pack, "ppt/presentation.xml").unwrap();
        assert!(
            !p.contains("custShow") && !p.contains("sectionLst") && !p.contains("extLst"),
            "{p}"
        );
        assert!(
            p.contains(r#"<p:sldIdLst><p:sldId id="256" r:id="rIdChimaeraFrame1"/></p:sldIdLst>"#),
            "{p}"
        );
        let ct = pz.read_text(&pack, "[Content_Types].xml").unwrap();
        assert!(
            ct.contains(r#"PartName="/ppt/presentation.xml""#),
            "the main part's type stays"
        );
    }

    #[test]
    fn a_deck_over_the_limit_is_refused_before_its_media_are_read() {
        let bytes = corpus("objects");
        let z = Zip::open(&bytes).unwrap();
        let xml = z.read_text(&bytes, "ppt/slides/slide1.xml").unwrap();
        let f = [FrameIn {
            part: "ppt/slides/slide1.xml",
            xml: &xml,
        }];
        match build_max(&z, &bytes, &f, 4_000) {
            Err(BuildError::TooLarge(n)) => assert!(n > 4_000),
            other => panic!("{:?}", other.map(|v| v.len())),
        }
        assert!(build(&z, &bytes, &f).is_ok());
    }

    /// Writes every corpus deck's frames pack, and the styling proof packs,
    /// for tests/frames_check.py (by hand: zipfile.testzip, LibreOffice).
    #[test]
    fn write_frames_packs_for_the_hand_check() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/frames-check");
        std::fs::create_dir_all(&dir).unwrap();
        for name in DECKS {
            let bytes = corpus(name);
            let z = Zip::open(&bytes).unwrap();
            let deck = pptx::read(&z, &bytes).unwrap();
            let mut xmls = Vec::new();
            for s in &deck.slides {
                let xml = z.read_text(&bytes, &s.part).unwrap();
                let states = timing::states(&s.timeline);
                let list: Vec<(usize, &State)> = states.iter().enumerate().collect();
                each_frame(&xml, &list, deck.w, deck.h, s, |_, f| {
                    xmls.push((s.part.clone(), f.xml))
                })
                .unwrap();
            }
            let ins: Vec<FrameIn> = xmls
                .iter()
                .map(|(p, x)| FrameIn { part: p, xml: x })
                .collect();
            std::fs::write(
                dir.join(format!("{name}.pptx")),
                build(&z, &bytes, &ins).unwrap(),
            )
            .unwrap();
            std::fs::write(dir.join(format!("{name}.count")), ins.len().to_string()).unwrap();
        }
        let (packs, control) = style_proof();
        std::fs::write(dir.join("style.pptx"), packs).unwrap();
        std::fs::write(dir.join("style-control.pptx"), control).unwrap();
        let mut names = Vec::new();
        for (deck, cases) in emph_proof() {
            let (frames, controls) = emph_packs(deck, &cases);
            std::fs::write(dir.join(format!("emph-{deck}.pptx")), frames).unwrap();
            std::fs::write(dir.join(format!("emph-{deck}-control.pptx")), controls).unwrap();
            for c in &cases {
                // Text laid out in another shape than its control's (the
                // control draws body and text apart) lands its glyphs a
                // fraction of a pixel apart: a few letters' antialiasing,
                // allowed up to 0.1% of pixels for these cases alone.
                let allow = if c.what.contains("two shapes") {
                    "\t0.001"
                } else {
                    ""
                };
                names.push(format!("{deck}\t{}{allow}", c.what));
            }
        }
        let (frames, controls, synth) = synth_proof();
        std::fs::write(dir.join("emph-synth.pptx"), frames).unwrap();
        std::fs::write(dir.join("emph-synth-control.pptx"), controls).unwrap();
        for w in synth {
            names.push(format!("synth\t{w}"));
        }
        std::fs::write(dir.join("emph-cases.tsv"), names.join("\n") + "\n").unwrap();
        // Against PowerPoint's own film: emphasis.pptx slide 3 after click 6.
        let bytes = corpus("emphasis");
        let z = Zip::open(&bytes).unwrap();
        let d = pptx::read(&z, &bytes).unwrap();
        let s = &d.slides[2];
        let xml = z.read_text(&bytes, &s.part).unwrap();
        let f = frame_xml(&xml, &s.states()[6], d.w, d.h, s).unwrap();
        let pack = build(
            &z,
            &bytes,
            &[FrameIn {
                part: &s.part,
                xml: &f.xml,
            }],
        )
        .unwrap();
        std::fs::write(dir.join("film-emphasis-3-6.pptx"), pack).unwrap();
        // R32 against PowerPoint's film: order.pptx slide 2 after clicks 5
        // and 12.
        let bytes = corpus("order");
        let z = Zip::open(&bytes).unwrap();
        let d = pptx::read(&z, &bytes).unwrap();
        let s = &d.slides[1];
        let xml = z.read_text(&bytes, &s.part).unwrap();
        for k in [5, 12] {
            let f = frame_xml(&xml, &s.states()[k], d.w, d.h, s).unwrap();
            let pack = build(
                &z,
                &bytes,
                &[FrameIn {
                    part: &s.part,
                    xml: &f.xml,
                }],
            )
            .unwrap();
            std::fs::write(dir.join(format!("film-order-2-{k}.pptx")), pack).unwrap();
        }
    }

    /// Hidden text whose look comes from its master (outline, shadow,
    /// highlight, underline), from its shape's list style, a link, fields
    /// and an empty run: per case, frames [hidden, visible], and a control
    /// with the paragraph removed. LibreOffice must draw hidden = control.
    fn style_proof() -> (Vec<u8>, Vec<u8>) {
        let loud = r#"<a:ln w="38100"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln><a:solidFill><a:srgbClr val="1F3864"/></a:solidFill><a:effectLst><a:outerShdw blurRad="0" dist="76200" dir="2700000" algn="tl"><a:srgbClr val="00AA00"/></a:outerShdw></a:effectLst><a:highlight><a:srgbClr val="FFFF00"/></a:highlight>"#;
        let master = corpus_text("paragraphs", "ppt/slideMasters/slideMaster1.xml");
        let body = master.find("<p:bodyStyle>").unwrap();
        let at = body + master[body..].find(r#"<a:defRPr sz="3200" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill>"#).unwrap();
        let old = r#"<a:defRPr sz="3200" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill>"#;
        let master = format!(
            "{}<a:defRPr sz=\"3200\" kern=\"1200\" u=\"sng\">{loud}{}",
            &master[..at],
            &master[at + old.len()..]
        );
        let ph = |paras: &str| {
            format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="3" name="Body"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{paras}</p:txBody></p:sp>"#
            )
        };
        let tb = |paras: &str| {
            format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="3" name="Box"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="914400" y="1828800"/><a:ext cx="9144000" cy="3657600"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr wrap="square"/><a:lstStyle><a:lvl1pPr><a:defRPr sz="4000" u="dbl">{loud}</a:defRPr></a:lvl1pPr></a:lstStyle>{paras}</p:txBody></p:sp>"#
            )
        };
        let p = |t: &str| format!(r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>{t}</a:t></a:r></a:p>"#);
        let keep = format!("{}{}", p("Visible first line"), p("Visible second line"));
        let cases: Vec<(String, String)> = vec![
            (
                ph(&format!("{keep}{}", p("Hidden master styled"))),
                ph(&keep),
            ),
            (tb(&format!("{keep}{}", p("Hidden list styled"))), tb(&keep)),
            (
                ph(&format!(
                    r#"{keep}<a:p><a:r><a:rPr lang="en-US"><a:hlinkClick r:id="rIdLink"/></a:rPr><a:t>Hidden link text</a:t></a:r></a:p>"#
                )),
                ph(&keep),
            ),
            (
                ph(&format!(
                    r#"{keep}<a:p><a:r/><a:fld id="{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}" type="slidenum"/><a:r><a:t> · </a:t></a:r><a:fld id="{{2}}" type="datetime1"><a:rPr lang="en-US"/><a:t>11/27/2026</a:t></a:fld></a:p>"#
                )),
                ph(&keep),
            ),
        ];
        let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout2.xml"/><Relationship Id="rIdLink" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/" TargetMode="External"/></Relationships>"#;
        let mut replace = vec![("ppt/slideMasters/slideMaster1.xml", master)];
        let parts = [
            "ppt/slides/slide1.xml",
            "ppt/slides/slide2.xml",
            "ppt/slides/slide3.xml",
            "ppt/slides/slide4.xml",
        ];
        let rparts = [
            "ppt/slides/_rels/slide1.xml.rels",
            "ppt/slides/_rels/slide2.xml.rels",
            "ppt/slides/_rels/slide3.xml.rels",
            "ppt/slides/_rels/slide4.xml.rels",
        ];
        for (i, (with, _)) in cases.iter().enumerate() {
            replace.push((parts[i], sld(with)));
            replace.push((rparts[i], rels.to_string()));
        }
        let deck = repack("paragraphs", &replace, &[]);
        let z = Zip::open(&deck).unwrap();
        let mut frames = Vec::new();
        for (i, (with, without)) in cases.iter().enumerate() {
            let s = Slide {
                part: parts[i].into(),
                ..Slide::default()
            };
            frames.push((
                parts[i],
                frame_xml(&sld(with), &hide(&["3:p2-2"]), 1, 1, &s)
                    .unwrap()
                    .xml,
            ));
            frames.push((
                parts[i],
                frame_xml(&sld(with), &hide(&[]), 1, 1, &s).unwrap().xml,
            ));
            frames.push((parts[i], sld(without)));
        }
        let shown: Vec<FrameIn> = frames
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 3 != 2)
            .map(|(_, (p, x))| FrameIn { part: p, xml: x })
            .collect();
        let control: Vec<FrameIn> = frames
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 3 == 2)
            .map(|(_, (p, x))| FrameIn { part: p, xml: x })
            .collect();
        (
            build(&z, &deck, &shown).unwrap(),
            build(&z, &deck, &control).unwrap(),
        )
    }

    #[test]
    fn the_style_proof_packs_read_back() {
        let (a, b) = style_proof();
        for p in [a, b] {
            let z = Zip::open(&p).unwrap();
            assert!(pptx::read(&z, &p).is_ok());
        }
    }

    /// One emphasis proof: a frame of `part` in `state`, and a control
    /// slide written by hand with the final geometry and colours.
    struct EmphCase {
        what: &'static str,
        part: &'static str,
        state: State,
        control: String,
    }

    /// The slide's XML without its timing, a shape's span edited by hand.
    fn by_hand(xml: &str, edits: &[(&str, &str, &str)]) -> String {
        let mut x = xml.to_string();
        if let (Some(a), Some(b)) = (x.find("<p:timing>"), x.find("</p:timing>")) {
            x.replace_range(a..b + "</p:timing>".len(), "");
        }
        for (shape, from, to) in edits {
            let at = x.find(&format!(r#"name="{shape}""#)).unwrap();
            let end = at + x[at..].find("</p:sp>").unwrap_or(x.len() - at);
            let seg = x[at..end].to_string();
            assert!(seg.contains(from), "{shape}: {from}");
            x.replace_range(at..end, &seg.replacen(from, to, 1));
        }
        x
    }

    /// The emphasis proof: per deck, cases whose frame must draw exactly as
    /// their hand-written control (tests/style_check.py).
    fn emph_proof() -> Vec<(&'static str, Vec<EmphCase>)> {
        let text = |name: &str, part: &str| corpus_text(name, part);
        let states = |name: &str, n: usize| {
            let bytes = corpus(name);
            let z = Zip::open(&bytes).unwrap();
            let d = pptx::read(&z, &bytes).unwrap();
            timing::states(&d.slides[n - 1].timeline)
        };
        let e1 = text("emphasis", "ppt/slides/slide1.xml");
        let e2 = text("emphasis", "ppt/slides/slide2.xml");
        let e3 = text("emphasis", "ppt/slides/slide3.xml");
        let (s1, s2, s3) = (
            states("emphasis", 1),
            states("emphasis", 2),
            states("emphasis", 3),
        );
        // The theme's third fill style (`fillRef idx="3"`), with accent1.
        let grad = |alpha: &str| {
            let a = if alpha.is_empty() {
                String::new()
            } else {
                format!(r#"<a:alpha val="{alpha}"/>"#)
            };
            format!(
                r#"<a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0"><a:schemeClr val="accent1"><a:tint val="100000"/><a:shade val="100000"/><a:satMod val="130000"/>{a}</a:schemeClr></a:gs><a:gs pos="100000"><a:schemeClr val="accent1"><a:tint val="50000"/><a:shade val="100000"/><a:satMod val="350000"/>{a}</a:schemeClr></a:gs></a:gsLst><a:lin ang="16200000" scaled="0"/></a:gradFill>"#
            )
        };
        let accent2 = r#"<a:solidFill><a:schemeClr val="accent2"/></a:solidFill>"#;
        // Darken on the style gradient: solid, from its first stop
        // (accent1 tint 100% shade 100% satMod 130%), l −25.098%, s −12.549%,
        // worked out by the colour model (vector-tested on its own).
        let pal = {
            let bytes = corpus("emphasis");
            let z = Zip::open(&bytes).unwrap();
            pptx::read(&z, &bytes).unwrap().slides[2].palette.clone()
        };
        let first = Clr {
            ty: "schemeClr".into(),
            attrs: vec![("val".into(), "accent1".into())],
            mods: vec![
                ("tint".into(), Some("100000".into())),
                ("shade".into(), Some("100000".into())),
                ("satMod".into(), Some("130000".into())),
            ],
        };
        let darker = Clr {
            ty: "hsl".into(),
            attrs: vec![
                ("h".into(), "0".into()),
                ("l".into(), "-25098".into()),
                ("s".into(), "-12549".into()),
            ],
            mods: Vec::new(),
        };
        let dk = color::apply_by(color::resolve(&first, &pal).unwrap(), &darker).unwrap();
        let line_dk = color::apply_by(
            color::resolve(
                &Clr {
                    ty: "schemeClr".into(),
                    attrs: vec![("val".into(), "accent1".into())],
                    mods: vec![
                        ("shade".into(), Some("95000".into())),
                        ("satMod".into(), Some("105000".into())),
                    ],
                },
                &pal,
            )
            .unwrap(),
            &darker,
        )
        .unwrap();
        let text_dk = color::apply_by(color::parse_hex("#FFFFFF").unwrap(), &darker).unwrap();
        let emphasis = vec![
            EmphCase {
                what: "held grow 225% (two grows), text with it",
                part: "ppt/slides/slide1.xml",
                state: s1[2].clone(),
                control: by_hand(
                    &e1,
                    &[(
                        "GrowTwice",
                        r#"<a:off x="457200" y="1097280"/><a:ext cx="3383280" cy="2011680"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
                        r#"<a:off x="-1657350" y="-160020"/><a:ext cx="7612380" cy="4526280"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:ln w="21431"/>"#,
                    ), (
                        "GrowTwice",
                        r#"<a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p><a:r><a:t>"#,
                        r#"<a:bodyPr rtlCol="0" anchor="ctr" lIns="205740" tIns="102870" rIns="205740" bIns="102870"/><a:lstStyle/><a:p><a:r><a:rPr sz="4050"/><a:t>"#,
                    )],
                ),
            },
            EmphCase {
                what: "held turn 90° on a shape turned 30°",
                part: "ppt/slides/slide1.xml",
                state: State {
                    turn: s1[6].turn.clone(),
                    ..State::default()
                },
                control: by_hand(&e1, &[("Tilted", r#"<a:xfrm rot="1800000">"#, r#"<a:xfrm rot="7200000">"#), ("Spin90", "<a:xfrm>", r#"<a:xfrm rot="5400000">"#)]),
            },
            EmphCase {
                what: "held grow 150% on a group",
                part: "ppt/slides/slide1.xml",
                state: {
                    let mut s = State::default();
                    s.scale.insert("7".into(), (1.5, 1.5));
                    s
                },
                control: {
                    let x = by_hand(&e1, &[]);
                    let g = r#"<a:off x="7955280" y="3749039"/><a:ext cx="3383280" cy="2011680"/><a:chOff"#;
                    assert!(x.contains(g));
                    // A group's held size: its box about its centre (children
                    // follow), their outlines 1.5× the style's 9525.
                    x.replacen(g, r#"<a:off x="7109460" y="3246119"/><a:ext cx="5074920" cy="3017520"/><a:chOff"#, 1)
                        .replace(
                            r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="3"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="2"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style><p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p><a:pPr algn="ctr"/><a:endParaRPr/>"#,
                            r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:ln w="14288"/></p:spPr><p:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="3"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="2"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style><p:txBody><a:bodyPr rtlCol="0" anchor="ctr" lIns="137160" tIns="68580" rIns="137160" bIns="68580"/><a:lstStyle/><a:p><a:pPr algn="ctr"/><a:endParaRPr sz="2700"/>"#,
                        )
                        .replace(
                            r#"<a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom></p:spPr><p:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="3"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="2"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style><p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p><a:pPr algn="ctr"/><a:endParaRPr/>"#,
                            r#"<a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom><a:ln w="14288"/></p:spPr><p:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="3"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="2"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style><p:txBody><a:bodyPr rtlCol="0" anchor="ctr" lIns="137160" tIns="68580" rIns="137160" bIns="68580"/><a:lstStyle/><a:p><a:pPr algn="ctr"/><a:endParaRPr sz="2700"/>"#,
                        )
                },
            },
            EmphCase {
                what: "fill colour on a style fill, a gradient and a picture fill; line colour; font colour on a box and by paragraph",
                part: "ppt/slides/slide2.xml",
                state: s2[8].clone(),
                control: by_hand(
                    &e2,
                    &[
                        ("FillSolid", "</a:prstGeom>", &format!("</a:prstGeom>{accent2}")),
                        ("FillGradient", &grad(""), accent2),
                        ("FillPicture", r#"<a:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></a:blipFill>"#, accent2),
                        ("LineColor", r#"<a:ln w="76200"/>"#, &format!(r#"<a:ln w="76200">{accent2}</a:ln>"#)),
                        ("FontBox", r#"<a:rPr sz="2800"/><a:t>First"#, &format!(r#"<a:rPr sz="2800">{accent2}</a:rPr><a:t>First"#)),
                        ("FontBox", r#"<a:rPr sz="2800"/><a:t>Second"#, &format!(r#"<a:rPr sz="2800">{accent2}</a:rPr><a:t>Second"#)),
                        ("FontBox", r#"<a:rPr sz="2800"/><a:t>Third"#, &format!(r#"<a:rPr sz="2800">{accent2}</a:rPr><a:t>Third"#)),
                        ("FontParagraphs", r#"<a:rPr sz="2800"/><a:t>First"#, &format!(r#"<a:rPr sz="2800">{accent2}</a:rPr><a:t>First"#)),
                        ("FontParagraphs", r#"<a:rPr sz="2800"/><a:t>Second"#, &format!(r#"<a:rPr sz="2800">{accent2}</a:rPr><a:t>Second"#)),
                        ("FontParagraphs", r#"<a:rPr sz="2800"/><a:t>Third"#, &format!(r#"<a:rPr sz="2800">{accent2}</a:rPr><a:t>Third"#)),
                    ],
                ),
            },
            EmphCase {
                what: "font colour on the first paragraph only",
                part: "ppt/slides/slide2.xml",
                state: {
                    State {
                        color: s2[6].color.iter().filter(|(k, _)| k.as_str() == "7:p0-0").map(|(k, v)| (k.clone(), v.clone())).collect(),
                        ..State::default()
                    }
                },
                control: by_hand(&e2, &[("FontParagraphs", r#"<a:rPr sz="2800"/><a:t>First"#, &format!(r#"<a:rPr sz="2800">{accent2}</a:rPr><a:t>First"#))]),
            },
            EmphCase {
                what: "darken on a style gradient (solid from its first stop), its outline and its text; transparency 50%, its shadow left out",
                part: "ppt/slides/slide3.xml",
                state: {
                    let mut s = State::default();
                    for k in ["6", "7"] {
                        if let Some(c) = s3[6].color.get(k) {
                            s.color.insert(k.into(), c.clone());
                        }
                        if let Some(o) = s3[6].opacity.get(k) {
                            s.opacity.insert(k.into(), *o);
                        }
                    }
                    s
                },
                control: by_hand(
                    &e3,
                    &[
                        (
                            "DarkenGradient",
                            &grad(""),
                            &format!(
                                r#"<a:solidFill><a:srgbClr val="{}"/></a:solidFill><a:ln><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:ln>"#,
                                color::hex(dk),
                                color::hex(line_dk)
                            ),
                        ),
                        (
                            "DarkenGradient",
                            "<a:r><a:t>",
                            &format!(r#"<a:r><a:rPr><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:rPr><a:t>"#, color::hex(text_dk)),
                        ),
                        (
                            "Transparency",
                            "</a:prstGeom>",
                            &format!(
                                r#"</a:prstGeom>{}<a:ln><a:solidFill><a:schemeClr val="accent1"><a:shade val="95000"/><a:satMod val="105000"/><a:alpha val="50000"/></a:schemeClr></a:solidFill></a:ln><a:effectLst><a:outerShdw blurRad="0" dist="0"><a:srgbClr val="000000"><a:alpha val="0"/></a:srgbClr></a:outerShdw></a:effectLst>"#,
                                grad("50000")
                            ),
                        ),
                        (
                            "Transparency",
                            "<a:r><a:t>",
                            // White text at half over its own box on a white slide: white
                            // (one layer, as PowerPoint's film shows).
                            r#"<a:r><a:rPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:rPr><a:t>"#,
                        ),
                    ],
                ),
            },
            EmphCase {
                what: "darken on a picture fill (not drawn, and said so)",
                part: "ppt/slides/slide2.xml",
                state: {
                    let mut s = State::default();
                    s.color.insert(
                        "4".into(),
                        timing::HeldColors {
                            fill: Some(HeldColor {
                                by: vec![std::sync::Arc::new(darker.clone())],
                                ..HeldColor::default()
                            }),
                            ..Default::default()
                        },
                    );
                    s
                },
                control: by_hand(&e2, &[]),
            },
        ];
        let o1 = text("objects", "ppt/slides/slide1.xml");
        let objects = vec![EmphCase {
            what: "transparency 50% on a picture",
            part: "ppt/slides/slide1.xml",
            state: {
                let mut s = State::default();
                s.opacity.insert("2".into(), 0.5);
                s
            },
            control: {
                let x = by_hand(&o1, &[]);
                let b = r#"<a:blip r:embed="rId2"/>"#;
                assert!(x.contains(b));
                x.replacen(
                    b,
                    r#"<a:blip r:embed="rId2"><a:alphaModFix amt="50000"/></a:blip>"#,
                    1,
                )
            },
        }];
        let mut objects = objects;
        objects.push(EmphCase {
            what: "darken (lightness, as a:lum) and full desaturation (a:grayscl) on a picture",
            part: "ppt/slides/slide1.xml",
            state: {
                let mut s = State::default();
                let by = Clr {
                    ty: "hsl".into(),
                    attrs: vec![
                        ("h".into(), "0".into()),
                        ("l".into(), "-25098".into()),
                        ("s".into(), "-100000".into()),
                    ],
                    mods: Vec::new(),
                };
                s.color.insert(
                    "2".into(),
                    timing::HeldColors {
                        fill: Some(HeldColor {
                            by: vec![std::sync::Arc::new(by)],
                            ..HeldColor::default()
                        }),
                        ..Default::default()
                    },
                );
                s
            },
            control: by_hand(&o1, &[]).replacen(
                r#"<a:blip r:embed="rId2"/>"#,
                r#"<a:blip r:embed="rId2"><a:lum bright="-25098"/><a:grayscl/></a:blip>"#,
                1,
            ),
        });
        // A held grow on a table: LibreOffice sizes it from its grid.
        let grown = |v: i64| ((v as f64) * 1.5).round() as i64;
        let mut t = by_hand(&o1, &[]).replacen(
            r#"<p:xfrm><a:off x="3657600" y="914400"/><a:ext cx="3657600" cy="2011680"/></p:xfrm>"#,
            &format!(
                r#"<p:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></p:xfrm>"#,
                3657600 - (grown(3657600) - 3657600) / 2,
                914400 - (grown(2011680) - 2011680) / 2,
                grown(3657600),
                grown(2011680)
            ),
            1,
        );
        t = t
            .replace(
                r#"<a:gridCol w="1219200">"#,
                &format!(r#"<a:gridCol w="{}">"#, grown(1219200)),
            )
            .replace(
                r#"<a:tr h="1005840">"#,
                &format!(r#"<a:tr h="{}">"#, grown(1005840)),
            );
        for c in ["r1c1", "r1c2", "r1c3", "r2c1", "r2c2", "r2c3"] {
            t = t.replace(
                &format!("<a:r><a:t>{c}</a:t>"),
                &format!(r#"<a:r><a:rPr sz="2700"></a:rPr><a:t>{c}</a:t>"#),
            );
        }
        // Cell margins are lengths on the cell: 150% of the defaults.
        t = t.replace(
            "<a:tcPr/>",
            r#"<a:tcPr marL="137160" marR="137160" marT="68580" marB="68580"/>"#,
        );
        // A fill colour on the table: every cell.
        let filled = by_hand(&o1, &[]).replace(
            "<a:tcPr/>",
            r#"<a:tcPr><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></a:tcPr>"#,
        );
        let accent2_fill = timing::HeldColors {
            fill: Some(HeldColor {
                to: Some(std::sync::Arc::new(Clr {
                    ty: "schemeClr".into(),
                    attrs: vec![("val".into(), "accent2".into())],
                    mods: Vec::new(),
                })),
                ..HeldColor::default()
            }),
            ..Default::default()
        };
        objects.push(EmphCase {
            what: "held grow 150% on a table (grid, rows, text)",
            part: "ppt/slides/slide1.xml",
            state: State {
                scale: [("3".to_string(), (1.5, 1.5))].into_iter().collect(),
                ..State::default()
            },
            control: t,
        });
        objects.push(EmphCase {
            what: "fill colour on a table (every cell)",
            part: "ppt/slides/slide1.xml",
            state: State {
                color: [("3".to_string(), accent2_fill.clone())]
                    .into_iter()
                    .collect(),
                ..State::default()
            },
            control: filled.clone(),
        });
        objects.push(EmphCase {
            what: "fill colour on a table whose cells without tcPr get one",
            part: "ppt/slides/slide1.xml",
            state: State {
                color: [("3".to_string(), accent2_fill)].into_iter().collect(),
                ..State::default()
            },
            control: filled,
        });
        vec![
            ("emphasis", emphasis),
            ("objects", objects),
            ("order", order_proof()),
            ("colours", colours_proof()),
        ]
    }

    /// R33's exception: a held `to` that is a theme colour with a tint, a
    /// shade or luminance changes draws as the plain theme colour, on a
    /// fill, a line and text (PowerPoint's film of the corpus `colours`
    /// deck); an sRGB colour keeps its shade. The controls write plain
    /// accent2 by hand.
    fn colours_proof() -> Vec<EmphCase> {
        let c1 = corpus_text("colours", "ppt/slides/slide1.xml");
        let c2 = corpus_text("colours", "ppt/slides/slide2.xml");
        let last = |n: usize| {
            let bytes = corpus("colours");
            let z = Zip::open(&bytes).unwrap();
            let d = pptx::read(&z, &bytes).unwrap();
            timing::states(&d.slides[n - 1].timeline).pop().unwrap()
        };
        let solid = |c: &str| format!("<a:solidFill>{c}</a:solidFill>");
        let accent2 = solid(r#"<a:schemeClr val="accent2"/>"#);
        let accent3 = solid(r#"<a:schemeClr val="accent3"/>"#);
        let rgb = solid(r#"<a:srgbClr val="00A000"><a:shade val="50000"/></a:srgbClr>"#);
        let fill = |name: &'static str, paint: &str| {
            (name, "</a:prstGeom>", format!("</a:prstGeom>{paint}"))
        };
        let line = |name: &'static str, paint: &str| {
            (
                name,
                r#"<a:ln w="304800"/>"#,
                format!(r#"<a:ln w="304800">{paint}</a:ln>"#),
            )
        };
        let text = |name: &'static str, paint: &str| {
            (
                name,
                r#"<a:rPr sz="7200"/><a:t>Colour"#,
                format!(r#"<a:rPr sz="7200">{paint}</a:rPr><a:t>Colour"#),
            )
        };
        let edits1 = [
            fill("FillTint", &accent2),
            fill("FillShade", &accent2),
            fill("FillLum", &accent2),
            fill("FillLum75", &accent2),
            fill("FillRgbShade", &rgb),
            fill("FillPlain", &accent3),
        ];
        let edits2 = [
            line("LineTint", &accent2),
            line("LineShade", &accent2),
            line("LineLum", &accent2),
            line("LineRgbShade", &rgb),
            text("FontTint", &accent2),
            text("FontShade", &accent2),
            text("FontLum", &accent2),
            text("FontRgbShade", &rgb),
        ];
        fn refs<'a>(
            e: &'a [(&'static str, &'static str, String)],
        ) -> Vec<(&'a str, &'a str, &'a str)> {
            e.iter().map(|(a, b, c)| (*a, *b, c.as_str())).collect()
        }
        vec![
            EmphCase {
                what: "held fill to a theme colour with tint, shade, lumMod + lumOff, lumMod: plain accent2; an sRGB shade kept",
                part: "ppt/slides/slide1.xml",
                state: last(1),
                control: by_hand(&c1, &refs(&edits1)),
            },
            EmphCase {
                what: "held line and text to a theme colour with tint, shade, lumMod + lumOff: plain accent2; an sRGB shade kept",
                part: "ppt/slides/slide2.xml",
                state: last(2),
                control: by_hand(&c2, &refs(&edits2)),
            },
        ]
    }

    /// R32 on the `order` deck: a shape built by paragraph keeps its text
    /// apart from its body. Each control draws the body and the text as two
    /// shapes, as PowerPoint does, written by hand.
    fn order_proof() -> Vec<EmphCase> {
        let o1 = corpus_text("order", "ppt/slides/slide1.xml");
        let o2 = corpus_text("order", "ppt/slides/slide2.xml");
        let st = |n: usize| {
            let bytes = corpus("order");
            let z = Zip::open(&bytes).unwrap();
            let d = pptx::read(&z, &bytes).unwrap();
            timing::states(&d.slides[n - 1].timeline)
        };
        let (s1, s2) = (st(1), st(2));
        let only = |s: &State, id: &str| State {
            scale: s
                .scale
                .iter()
                .filter(|(k, _)| k.split(':').next() == Some(id))
                .map(|(k, v)| (k.clone(), *v))
                .collect(),
            opacity: s
                .opacity
                .iter()
                .filter(|(k, _)| k.split(':').next() == Some(id))
                .map(|(k, v)| (k.clone(), *v))
                .collect(),
            color: s
                .color
                .iter()
                .filter(|(k, _)| k.split(':').next() == Some(id))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..State::default()
        };
        // The theme's third fill style with accent1 (as `emph_proof`).
        let grad = |alpha: &str| {
            format!(
                r#"<a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0"><a:schemeClr val="accent1"><a:tint val="100000"/><a:shade val="100000"/><a:satMod val="130000"/><a:alpha val="{alpha}"/></a:schemeClr></a:gs><a:gs pos="100000"><a:schemeClr val="accent1"><a:tint val="50000"/><a:shade val="100000"/><a:satMod val="350000"/><a:alpha val="{alpha}"/></a:schemeClr></a:gs></a:gsLst><a:lin ang="16200000" scaled="0"/></a:gradFill>"#
            )
        };
        let no_shadow = r#"<a:effectLst><a:outerShdw blurRad="0" dist="0"><a:srgbClr val="000000"><a:alpha val="0"/></a:srgbClr></a:outerShdw></a:effectLst>"#;
        let style = r#"<p:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="3"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="2"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style>"#;
        // GrowParaThenBox after all 12 clicks: its body grown 150% then
        // 150% again (2.25 times, about its centre; its outline with it), its
        // two paragraphs 150% each.
        let (x, y, w, h) = (7955280i64, 1097280i64, 3383280i64, 2011680i64);
        let (bw, bh) = (
            ((w as f64) * 2.25).round() as i64,
            ((h as f64) * 2.25).round() as i64,
        );
        let body = format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="4" name="GrowParaThenBox"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{bw}" cy="{bh}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:ln w="21431"/></p:spPr>{style}<p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p><a:endParaRPr/></a:p></p:txBody></p:sp>"#,
            x - (bw - w) / 2,
            y - (bh - h) / 2
        );
        let words = r#"<p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p><a:pPr><a:lnSpc><a:spcPct val="66667"/></a:lnSpc></a:pPr><a:r><a:rPr sz="2700"/><a:t>First</a:t></a:r></a:p><a:p><a:pPr><a:lnSpc><a:spcPct val="66667"/></a:lnSpc></a:pPr><a:r><a:rPr sz="2700"/><a:t>Second</a:t></a:r></a:p></p:txBody>"#;
        let text_shape = format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="40" name="GrowParaThenBox text"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln>{no_shadow}</p:spPr>{style}{words}</p:sp>"#
        );
        let grow_ctl = {
            let x0 = by_hand(&o2, &[]);
            let at = x0.find(r#"<p:sp><p:nvSpPr><p:cNvPr id="4""#).unwrap();
            let end = at + x0[at..].find("</p:sp>").unwrap() + "</p:sp>".len();
            format!("{}{body}{text_shape}{}", &x0[..at], &x0[end..])
        };
        vec![
            EmphCase {
                what: "R32 grow on a box built by paragraph: its body 2.25 times, its text 1.5, its lines from where they start (control: body and text as two shapes)",
                part: "ppt/slides/slide2.xml",
                state: only(&s2[12], "4"),
                control: grow_ctl,
            },
            EmphCase {
                what: "R32 transparency on the whole of a box built by paragraph fades its fill and outline, not its text (its shadow left out)",
                part: "ppt/slides/slide2.xml",
                state: only(&s2[5], "3"),
                control: by_hand(
                    &o2,
                    &[(
                        "FadeBoxThenPara",
                        "</a:prstGeom>",
                        &format!(
                            r#"</a:prstGeom>{}<a:ln><a:solidFill><a:schemeClr val="accent1"><a:shade val="95000"/><a:satMod val="105000"/><a:alpha val="50000"/></a:schemeClr></a:solidFill></a:ln>{no_shadow}"#,
                            grad("50000")
                        ),
                    )],
                ),
            },
            EmphCase {
                what: "R32 font colour on the whole of a box built by paragraph holds nothing: its paragraphs' own red shows",
                part: "ppt/slides/slide1.xml",
                state: s1[3].clone(),
                control: by_hand(
                    &o1,
                    &[
                        ("ParaThenBox", r#"<a:rPr sz="2800"/><a:t>First"#, r#"<a:rPr sz="2800"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:rPr><a:t>First"#),
                        ("ParaThenBox", r#"<a:rPr sz="2800"/><a:t>Second"#, r#"<a:rPr sz="2800"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:rPr><a:t>Second"#),
                    ],
                ),
            },
        ]
    }

    /// The frames and controls packs of one deck's cases.
    fn emph_packs(deck: &str, cases: &[EmphCase]) -> (Vec<u8>, Vec<u8>) {
        let bytes = corpus(deck);
        let z = Zip::open(&bytes).unwrap();
        let d = pptx::read(&z, &bytes).unwrap();
        let mut frames = Vec::new();
        for c in cases {
            let s = d.slides.iter().find(|s| s.part == c.part).unwrap();
            let xml = z.read_text(&bytes, c.part).unwrap();
            // The table's cells written without their (empty) properties.
            let xml = if c.what.contains("cells without tcPr") {
                xml.replace("<a:tcPr/>", "")
            } else {
                xml
            };
            let f = frame_xml(&xml, &c.state, d.w, d.h, s).unwrap();
            // A shift in saturation on a picture can't be drawn: said so.
            let said = c.what.contains("(not drawn, and said so)") || c.what.contains("said so");
            assert_eq!(
                f.notes.len(),
                usize::from(said),
                "{}: {:?}",
                c.what,
                f.notes
            );
            frames.push((c.part, f.xml));
        }
        let ins: Vec<FrameIn> = frames
            .iter()
            .map(|(p, x)| FrameIn { part: p, xml: x })
            .collect();
        let ctl: Vec<FrameIn> = cases
            .iter()
            .map(|c| FrameIn {
                part: c.part,
                xml: &c.control,
            })
            .collect();
        (
            build(&z, &bytes, &ins).unwrap(),
            build(&z, &bytes, &ctl).unwrap(),
        )
    }

    /// R32 in what the pictures say: emphasis on a split box's whole that
    /// holds on its body is not "passing"; a font colour on its whole is
    /// said to change nothing, as PowerPoint's film shows.
    #[test]
    fn a_split_boxs_whole_is_read_as_powerpoint_plays_it() {
        let bytes = corpus("order");
        let z = Zip::open(&bytes).unwrap();
        let d = pptx::read(&z, &bytes).unwrap();
        let n1 = not_drawn(&d.slides[0]).join("\n");
        assert!(
            n1.contains("a font colour on the whole of a shape built by paragraph changes nothing")
                && n1.contains(r#"#2 "ParaThenBox""#)
                && n1.contains(r#"#3 "BoxThenPara""#),
            "{n1}"
        );
        assert!(!n1.contains("ends where it began"), "{n1}");
        // The grows hold something new at each click (the box's on its
        // body); a transparency set again to what its body already holds
        // leaves nothing new.
        let n2 = not_drawn(&d.slides[1]).join("\n");
        assert!(!n2.contains("grow-shrink"), "{n2}");
        assert!(n2.contains(r#"transparency #3 "FadeBoxThenPara""#), "{n2}");
        // Click 12's frame: the body grows, the text keeps its paragraphs'
        // size, and nothing says the box's size isn't drawn.
        let s = &d.slides[1];
        let xml = z.read_text(&bytes, &s.part).unwrap();
        let f = frame_xml(&xml, &s.states()[12], d.w, d.h, s).unwrap();
        assert!(
            !f.notes.iter().any(|n| n.contains("not drawn")),
            "{:?}",
            f.notes
        );
        assert!(
            f.xml.contains(r#"<a:ext cx="7612380" cy="4526280"/>"#),
            "the body 2.25 times"
        );
        assert!(
            f.xml.contains(r#"lIns="2205990""#),
            "the text keeps its place"
        );
        assert_eq!(
            f.xml.matches(r#"sz="2700""#).count(),
            2,
            "the text 1.5 times"
        );
        assert_eq!(
            f.xml.matches(r#"<a:spcPct val="66667"/>"#).count(),
            2,
            "its lines' pitch kept"
        );
    }

    /// A paragraph faded on its own fades over its box, not the slide:
    /// its run keeps its colour and takes the alpha (order.pptx slide 2
    /// after click 2: white "First" at 50% over a half-transparent box,
    /// which PowerPoint's film draws at the box's colour, 236 of 252).
    #[test]
    fn a_paragraph_fade_is_its_texts_alpha_over_its_box() {
        let bytes = corpus("order");
        let z = Zip::open(&bytes).unwrap();
        let d = pptx::read(&z, &bytes).unwrap();
        let s = &d.slides[1];
        let xml = z.read_text(&bytes, &s.part).unwrap();
        let f = frame_xml(&xml, &s.states()[2], d.w, d.h, s).unwrap();
        let at = f.xml.find(r#"name="FadeParaThenBox""#).unwrap();
        let shape = &f.xml[at..at + f.xml[at..].find("</p:sp>").unwrap()];
        assert!(
            shape.contains(r#"<a:schemeClr val="lt1"><a:alpha val="50000"/></a:schemeClr></a:solidFill></a:rPr><a:t>First"#),
            "{shape}"
        );
        assert!(!shape.contains(r#"<a:srgbClr val="FFFFFF"/>"#), "{shape}");
    }

    /// A grown paragraph keeps its lines' pitch from the spacing it
    /// resolves: an inherited 90% becomes 60% at 150%, not 100%'s 66.667%;
    /// spacing in points stays in points (scaled by the shape alone).
    #[test]
    fn a_grown_paragraph_divides_the_spacing_it_inherits() {
        let xml = r#"<a:p xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:r><a:t>x</a:t></a:r></a:p>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let p = doc.root_element();
        let edit = |sp: pptx::Spacing, f: f64, line: f64| {
            let mut e = Vec::new();
            ppr_edit(xml, p, sp, f, line, &mut e);
            apply(xml, e)
        };
        let pct = pptx::Spacing {
            ln_spc: Some(pptx::Spacing::PERCENT),
            ln_pct: Some(90_000),
            ..Default::default()
        };
        let out = edit(pct, 1.0, 1.5);
        assert!(
            out.contains(r#"<a:lnSpc><a:spcPct val="60000"/></a:lnSpc>"#),
            "{out}"
        );
        let none = edit(pptx::Spacing::default(), 1.0, 1.5);
        assert!(none.contains(r#"<a:spcPct val="66667"/>"#), "{none}");
        let pts = pptx::Spacing {
            ln_spc: Some(2400),
            ..Default::default()
        };
        let out = edit(pts, 2.0, 1.5);
        assert!(
            out.contains(r#"<a:lnSpc><a:spcPts val="4800"/></a:lnSpc>"#),
            "{out}"
        );
        assert!(!out.contains("spcPct"), "{out}");
    }

    /// A grow keeps the insets a placeholder inherits (its layout's
    /// `lIns="0"`) instead of PowerPoint's defaults; its own still win.
    #[test]
    fn a_grow_scales_the_insets_a_body_inherits() {
        let xml = r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:bodyPr tIns="10000"/></p:txBody>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let mut e = Vec::new();
        body_edit(
            xml,
            doc.root_element(),
            1.5,
            (0.0, 0.0),
            Some((0, 20000, 0, 20000)),
            &mut e,
        );
        let out = apply(xml, e);
        assert!(
            out.contains(r#"lIns="0""#)
                && out.contains(r#"tIns="15000""#)
                && out.contains(r#"rIns="0""#)
                && out.contains(r#"bIns="30000""#),
            "{out}"
        );
    }

    /// Two shapes with one id each draw their own paint, by their place
    /// among the shapes with that id; both branches of an
    /// `mc:AlternateContent` stand for the shape the model reads.
    #[test]
    fn a_repeated_id_is_drawn_from_its_own_shape() {
        let sp = |fill: &str| {
            format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="5" name="Twin"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="{fill}"/></a:solidFill></p:spPr></p:sp>"#
            )
        };
        let xml = sld(&format!("{}{}", sp("FF0000"), sp("0000FF")));
        let bytes = repack("paragraphs", &[("ppt/slides/slide1.xml", xml.clone())], &[]);
        let z = Zip::open(&bytes).unwrap();
        let d = pptx::read(&z, &bytes).unwrap();
        let s = &d.slides[0];
        let st = State {
            opacity: [("5".to_string(), 0.5)].into_iter().collect(),
            ..State::default()
        };
        let f = frame_xml(&xml, &st, d.w, d.h, s).unwrap();
        for c in ["FF0000", "0000FF"] {
            assert!(
                f.xml
                    .contains(&format!(r#"<a:srgbClr val="{c}"><a:alpha val="50000"/>"#)),
                "{c}: {}",
                f.xml
            );
        }
        let ac = format!(
            r#"<p:sld {NS}><p:cSld><p:spTree>{}<mc:AlternateContent><mc:Choice Requires="x">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent></p:spTree></p:cSld></p:sld>"#,
            sp("111111"),
            sp("222222"),
            sp("333333")
        );
        let doc = roxmltree::Document::parse(&ac).unwrap();
        let tree = doc.descendants().find(|n| is(*n, NS_P, "spTree")).unwrap();
        let nth = model_nth(tree);
        let mut got: Vec<(usize, usize)> = nth.into_iter().collect();
        got.sort_unstable();
        assert_eq!(got.iter().map(|(_, k)| *k).collect::<Vec<_>>(), [0, 1, 1]);
    }

    #[test]
    fn the_emphasis_proof_packs_read_back() {
        for (deck, cases) in emph_proof() {
            let (a, b) = emph_packs(deck, &cases);
            for p in [a, b] {
                let z = Zip::open(&p).unwrap();
                assert_eq!(pptx::read(&z, &p).unwrap().slides.len(), cases.len());
            }
        }
    }

    // ---- hostile timing, written into frames ----

    fn hostile_bh(tag: &str, own: &str, ctn: &str, attr: &str, inner: &str) -> String {
        let names = if attr.is_empty() {
            String::new()
        } else {
            format!("<p:attrNameLst><p:attrName>{attr}</p:attrName></p:attrNameLst>")
        };
        format!(
            r#"<p:{tag} {own}><p:cBhvr><p:cTn {ctn}/><p:tgtEl><p:spTgt spid="2"/></p:tgtEl>{names}</p:cBhvr>{inner}</p:{tag}>"#
        )
    }

    fn hostile_slide(xfrm: &str, extra: &str, behaviour: &str) -> String {
        let shape = format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="S2"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm{xfrm}><a:off x="1000000" y="1000000"/><a:ext cx="2000000" cy="1000000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill>{extra}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>Hi</a:t></a:r></a:p></p:txBody></p:sp>"#
        );
        let timing = format!(
            r#"<p:timing><p:tnLst><p:par><p:cTn nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn nodeType="mainSeq"><p:childTnLst><p:par><p:cTn fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn presetClass="emph" presetID="6" nodeType="clickEffect" fill="hold"><p:childTnLst>{behaviour}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
        );
        sld(&shape)
            .replace("</p:cSld>", &format!("</p:cSld>{timing}"))
            .replace("<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>", "")
    }

    fn hostile_frame(xml: &str) -> String {
        let tl = timing::parse_xml(xml);
        let st = timing::states(&tl).pop().unwrap();
        let s = Slide {
            part: "ppt/slides/slide1.xml".into(),
            ..Slide::default()
        };
        let f = frame_xml(xml, &st, 12_192_000, 6_858_000, &s).unwrap();
        Document::parse(&f.xml).expect("well-formed");
        f.xml
    }

    #[test]
    fn hostile_emphasis_writes_well_formed_frames_in_range() {
        // A colour with a prefixed attribute of its own namespace.
        let x = hostile_frame(&hostile_slide(
            "",
            "",
            &hostile_bh(
                "animClr",
                r#"clrSpc="rgb""#,
                r#"dur="500" fill="hold""#,
                "fillcolor",
                r#"<p:to><a:srgbClr xmlns:q="urn:q" q:z="1" val="FF0000"><a:bogus val="1"/></a:srgbClr></p:to>"#,
            ),
        ));
        assert!(
            x.contains(r#"<a:srgbClr val="FF0000"/>"#)
                && !x.contains("q:z")
                && !x.contains("bogus"),
            "{x}"
        );
        // An element that isn't a colour is not written.
        let x = hostile_frame(&hostile_slide(
            "",
            "",
            &hostile_bh(
                "animClr",
                "",
                r#"dur="500" fill="hold""#,
                "fillcolor",
                r#"<p:to><a:nonsense val="1"/></p:to>"#,
            ),
        ));
        assert!(!x.contains("nonsense"), "{x}");
        // A huge grow: coordinates and line widths stay in DrawingML's range.
        let x = hostile_frame(&hostile_slide(
            "",
            r#"<a:ln w="12700"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln>"#,
            &hostile_bh(
                "animScale",
                "",
                r#"dur="500" fill="hold""#,
                "",
                r#"<p:by x="1e300" y="1e300"/>"#,
            ),
        ));
        let d = Document::parse(&x).unwrap();
        for n in d.descendants().filter(|n| n.is_element()) {
            for a in n.attributes() {
                if let Ok(v) = a.value().parse::<i64>() {
                    assert!(v.abs() <= i32::MAX as i64, "{}={}", a.name(), v);
                }
            }
            if is(n, NS_A, "ln") {
                assert!(attr_i64(n, "w").unwrap() <= 20_116_800);
            }
        }
        // A rotation near i64::MAX, then a spin: reduced, no overflow.
        let x = hostile_frame(&hostile_slide(
            r#" rot="9223372036854775000""#,
            "",
            &hostile_bh(
                "animRot",
                r#"by="5400000""#,
                r#"dur="500" fill="hold""#,
                "r",
                "",
            ),
        ));
        let d = Document::parse(&x).unwrap();
        let rot = d.descendants().find(|n| is(*n, NS_A, "xfrm")).unwrap();
        assert!((0..21_600_000).contains(&attr_i64(rot, "rot").unwrap()));
        // A turn that isn't a number: nothing turns, nothing panics.
        let x = hostile_frame(&hostile_slide(
            "",
            "",
            &hostile_bh(
                "anim",
                r#"calcmode="lin" valueType="num""#,
                r#"dur="500" fill="hold""#,
                "style.rotation",
                r#"<p:tavLst><p:tav tm="0"><p:val><p:fltVal val="1e308"/></p:val></p:tav><p:tav tm="100000"><p:val><p:fltVal val="-1e308"/></p:val></p:tav></p:tavLst>"#,
            ),
        ));
        assert!(!x.contains("rot=\"") || !x.contains("NaN"), "{x}");
        // An alphaModFix that isn't a number counts as 100%.
        let blip = r#"<a:blip xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:alphaModFix amt="NaN"/></a:blip>"#;
        let d = Document::parse(blip).unwrap();
        let (b, _) = blip_with(blip, d.root_element(), 0.5, None, true);
        assert!(b.contains(r#"amt="50000""#), "{b}");
    }

    /// Held geometry LibreOffice must draw as PowerPoint would, each frame
    /// against a control written without the construct it tests: a grown
    /// group whose child space differs from its box (control: its children
    /// alone, where they land); a child turned inside a flipped, turned
    /// group (control: the same triangle on its own, flipped and turned
    /// 120°); a placeholder that takes its box from the master, grown
    /// (control: that box written out, grown).
    fn synth_proof() -> (Vec<u8>, Vec<u8>, Vec<&'static str>) {
        let rect = |id: u32, geom: &str, xfrm: &str, fill: &str| {
            format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="S{id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{xfrm}<a:prstGeom prst="{geom}"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="{fill}"/></a:solidFill><a:ln><a:noFill/></a:ln></p:spPr></p:sp>"#
            )
        };
        let x = |a: &str, x: i64, y: i64, w: i64, h: i64| {
            format!(r#"<a:xfrm{a}><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm>"#)
        };
        // 1. A group whose child space is twice its box, grown 150%.
        let group = format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="10" name="G"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="1000000" y="1000000"/><a:ext cx="2000000" cy="1000000"/><a:chOff x="0" y="0"/><a:chExt cx="4000000" cy="2000000"/></a:xfrm></p:grpSpPr>{}{}</p:grpSp>"#,
            rect(11, "rect", &x("", 0, 0, 2000000, 2000000), "C00000"),
            rect(12, "rect", &x("", 2000000, 0, 2000000, 2000000), "0070C0"),
        );
        let group_ctl = format!(
            "{}{}",
            rect(
                11,
                "rect",
                &x("", 500000, 750000, 1500000, 1500000),
                "C00000"
            ),
            rect(
                12,
                "rect",
                &x("", 2000000, 750000, 1500000, 1500000),
                "0070C0"
            ),
        );
        // 2. A right triangle at the centre of a flipped group turned 30°,
        // the triangle turned 90°: it looks flipped and turned 120°.
        let flipped = format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="20" name="F"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm rot="1800000" flipH="1"><a:off x="5000000" y="1500000"/><a:ext cx="2000000" cy="2000000"/><a:chOff x="5000000" y="1500000"/><a:chExt cx="2000000" cy="2000000"/></a:xfrm></p:grpSpPr>{}</p:grpSp>"#,
            rect(
                21,
                "rtTriangle",
                &x("", 5500000, 2000000, 1000000, 1000000),
                "00B050"
            ),
        );
        let flipped_ctl = rect(
            21,
            "rtTriangle",
            &x(
                r#" rot="7200000" flipH="1""#,
                5500000,
                2000000,
                1000000,
                1000000,
            ),
            "00B050",
        );
        // 3. A body placeholder with no box of its own (the master's).
        let ph = |xfrm: &str| {
            format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="30" name="Body"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:spPr>{xfrm}<a:solidFill><a:srgbClr val="7030A0"/></a:solidFill></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>"#
            )
        };
        // 4. A text box in a group drawn at half its child size, its body
        // grown 150% (R32): the box grows on the slide, the text keeps its
        // place and width, widened by the box's drawn size.
        let tb = |xfrm: &str, ins: &str| {
            format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="41" name="T"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr>{xfrm}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FFC000"/></a:solidFill></p:spPr><p:txBody><a:bodyPr wrap="square" {ins} anchor="t"/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1800"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:rPr><a:t>Hello there</a:t></a:r></a:p></p:txBody></p:sp>"#
            )
        };
        let scaled = format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="40" name="H"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="1000000" y="1000000"/><a:ext cx="2000000" cy="1000000"/><a:chOff x="0" y="0"/><a:chExt cx="4000000" cy="2000000"/></a:xfrm></p:grpSpPr>{}</p:grpSp>"#,
            tb(
                &x("", 0, 0, 4000000, 2000000),
                r#"lIns="0" tIns="0" rIns="0" bIns="0""#
            )
        );
        let scaled_ctl = tb(
            &x("", 500000, 750000, 3000000, 1500000),
            r#"lIns="500000" tIns="250000" rIns="500000" bIns="250000""#,
        );
        let rels2 = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout2.xml"/></Relationships>"#;
        let base = repack(
            "paragraphs",
            &[
                ("ppt/slides/slide1.xml", sld(&group)),
                ("ppt/slides/slide2.xml", sld(&flipped)),
                ("ppt/slides/slide3.xml", sld(&ph(""))),
                ("ppt/slides/_rels/slide3.xml.rels", rels2.to_string()),
                ("ppt/slides/slide4.xml", sld(&scaled)),
            ],
            &[],
        );
        let z = Zip::open(&base).unwrap();
        let d = pptx::read(&z, &base).unwrap();
        let r = d.slides[2]
            .shape(30)
            .and_then(|s| s.rect)
            .expect("the master's box");
        let (gw, gh) = (
            ((r.w as f64) * 1.5).round() as i64,
            ((r.h as f64) * 1.5).round() as i64,
        );
        let ph_ctl = ph(&x("", r.x - (gw - r.w) / 2, r.y - (gh - r.h) / 2, gw, gh));
        let one = |id: &str, f: (f64, f64)| State {
            scale: [(id.to_string(), f)].into_iter().collect(),
            ..State::default()
        };
        let cases: Vec<(&'static str, &'static str, State, String)> = vec![
            (
                "grown group whose child space differs from its box",
                "ppt/slides/slide1.xml",
                one("10", (1.5, 1.5)),
                sld(&group_ctl),
            ),
            (
                "child turned 90° in a flipped group turned 30° (control: alone, flipped, 120°)",
                "ppt/slides/slide2.xml",
                State {
                    turn: [("21".to_string(), 90.0)].into_iter().collect(),
                    ..State::default()
                },
                sld(&flipped_ctl),
            ),
            (
                "grown placeholder whose box is the master's",
                "ppt/slides/slide3.xml",
                one("30", (1.5, 1.5)),
                sld(&ph_ctl),
            ),
            (
                "body grown 150% in a group drawn at half size, its text kept (control: the box alone, insets widened by its drawn size)",
                "ppt/slides/slide4.xml",
                one("41:bg", (1.5, 1.5)),
                sld(&scaled_ctl),
            ),
        ];
        let mut frames = Vec::new();
        for (what, part, st, _) in &cases {
            let s = d.slides.iter().find(|s| s.part == *part).unwrap();
            let xml = z.read_text(&base, part).unwrap();
            let f = frame_xml(&xml, st, d.w, d.h, s).unwrap();
            assert!(f.notes.is_empty(), "{what}: {:?}", f.notes);
            frames.push((*part, f.xml));
        }
        let ins: Vec<FrameIn> = frames
            .iter()
            .map(|(p, x)| FrameIn { part: p, xml: x })
            .collect();
        let ctl: Vec<FrameIn> = cases
            .iter()
            .map(|(_, p, _, c)| FrameIn { part: p, xml: c })
            .collect();
        (
            build(&z, &base, &ins).unwrap(),
            build(&z, &base, &ctl).unwrap(),
            cases.iter().map(|c| c.0).collect(),
        )
    }
}
