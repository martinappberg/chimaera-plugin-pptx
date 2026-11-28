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
//! - a moved shape's `a:off` shifts by its summed path offset × the slide size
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

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use roxmltree::{Document, Node};

use crate::pptx::{self, Rect, Slide};
use crate::timing::{self, State};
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
pub const FRAMES_V: u32 = 1;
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

fn shape_id(n: Node) -> Option<u32> {
    let nv = elems(n).find(|c| c.tag_name().name().starts_with("nv"))?;
    let c = kid(nv, NS_P, "cNvPr")?;
    c.attribute("id")?.parse().ok()
}

/// Every element in the shape tree with this id (both copies of one in
/// `mc:AlternateContent`, and repeated ids alike).
fn shapes_with<'a, 'i>(tree: Node<'a, 'i>, id: u32) -> Vec<Node<'a, 'i>> {
    tree.descendants()
        .filter(|n| {
            n.is_element()
                && n.tag_name().namespace() == Some(NS_P)
                && SHAPE_TAGS.contains(&n.tag_name().name())
                && shape_id(*n) == Some(id)
        })
        .collect()
}

/// What to cut for a shape: the shape, or the `mc:AlternateContent` it sits in.
fn cut_of<'a, 'i>(n: Node<'a, 'i>) -> Node<'a, 'i> {
    let wrap = n
        .parent()
        .filter(|p| is(*p, NS_MC, "Choice") || is(*p, NS_MC, "Fallback"))
        .and_then(|p| p.parent())
        .filter(|g| is(*g, NS_MC, "AlternateContent"));
    wrap.unwrap_or(n)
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

// ---- hiding a paragraph ----

/// Run properties a hidden run drops: whatever paints it.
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
];

fn hide_paragraph(text: &str, p: Node, edits: &mut Vec<Edit>) {
    let q = qname(text, p);
    let a = prefix_of(q);
    let p_start = p.range().start;
    if text[p_start..tag_end(text, p_start)].ends_with("/>") {
        return; // an empty paragraph draws nothing
    }
    let fill = format!("<{a}solidFill>{}</{a}solidFill>", clear(&a));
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
            let at = tag_end(text, p_start);
            edits.push((at, at, format!("<{a}pPr>{bu}</{a}pPr>")));
        }
    }
    for r in p
        .descendants()
        .filter(|d| is(*d, NS_A, "r") || is(*d, NS_A, "fld"))
    {
        let ra = prefix_of(qname(text, r));
        let fill = if ra == a {
            fill.clone()
        } else {
            format!("<{ra}solidFill>{}</{ra}solidFill>", clear(&ra))
        };
        match kid(r, NS_A, "rPr") {
            Some(rpr) => {
                let mut s = open_tag(text, rpr);
                s.push_str(&fill);
                for c in elems(rpr) {
                    if !PAINT.contains(&c.tag_name().name()) {
                        s.push_str(&text[c.range()]);
                    }
                }
                s.push_str(&format!("</{}>", qname(text, rpr)));
                edits.push((rpr.range().start, rpr.range().end, s));
            }
            None => {
                let at = tag_end(text, r.range().start);
                edits.push((at, at, format!("<{ra}rPr>{fill}</{ra}rPr>")));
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

/// A group's child space per slide EMU, product over the groups around `n`.
fn child_scale(n: Node) -> (f64, f64) {
    let (mut sx, mut sy) = (1.0, 1.0);
    for g in n.ancestors().skip(1).filter(|g| is(*g, NS_P, "grpSp")) {
        let Some(x) = xfrm_of(g) else { continue };
        let (Some(ext), Some(ch)) = (kid(x, NS_A, "ext"), kid(x, NS_A, "chExt")) else {
            continue;
        };
        let (cx, cy) = (
            attr_i64(ext, "cx").unwrap_or(0),
            attr_i64(ext, "cy").unwrap_or(0),
        );
        let (chx, chy) = (
            attr_i64(ch, "cx").unwrap_or(0),
            attr_i64(ch, "cy").unwrap_or(0),
        );
        if cx > 0 && chx > 0 {
            sx *= cx as f64 / chx as f64;
        }
        if cy > 0 && chy > 0 {
            sy *= cy as f64 / chy as f64;
        }
    }
    (sx, sy)
}

/// Shifts the shape by (dx, dy) slide EMU. False when it has no position
/// of its own to shift and none to give it.
fn move_shape(
    text: &str,
    n: Node,
    (dx, dy): (i64, i64),
    inherited: Option<Rect>,
    edits: &mut Vec<Edit>,
) -> bool {
    let (sx, sy) = child_scale(n);
    let (cdx, cdy) = (
        (dx as f64 / sx).round() as i64,
        (dy as f64 / sy).round() as i64,
    );
    if let Some(off) = xfrm_of(n).and_then(|x| kid(x, NS_A, "off")) {
        let x = attr_i64(off, "x").unwrap_or(0) + cdx;
        let y = attr_i64(off, "y").unwrap_or(0) + cdy;
        edits.push((
            off.range().start,
            off.range().end,
            format!(r#"<{} x="{x}" y="{y}"/>"#, qname(text, off)),
        ));
        return true;
    }
    // A placeholder that takes its place from the layout: give it one.
    let in_group = n.ancestors().skip(1).any(|g| is(g, NS_P, "grpSp"));
    let (Some(r), Some(sppr), false) = (inherited, kid(n, NS_P, "spPr"), in_group) else {
        return false;
    };
    let Some(a) = sppr.lookup_prefix(NS_A).map(|p| format!("{p}:")) else {
        return false;
    };
    let xfrm = format!(
        r#"<{a}xfrm><{a}off x="{}" y="{}"/><{a}ext cx="{}" cy="{}"/></{a}xfrm>"#,
        r.x + dx,
        r.y + dy,
        r.w,
        r.h
    );
    let open = open_tag(text, sppr);
    let start = sppr.range().start;
    if text[start..tag_end(text, start)].ends_with("/>") {
        edits.push((
            start,
            sppr.range().end,
            format!("{open}{xfrm}</{}>", qname(text, sppr)),
        ));
    } else {
        let at = tag_end(text, start);
        edits.push((at, at, xfrm));
    }
    true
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

/// The slide's XML with `state` applied (see the module comment).
pub fn frame_xml(xml: &str, state: &State, w: i64, h: i64, slide: &Slide) -> Result<Frame, String> {
    let doc = Document::parse(xml).map_err(|e| format!("{}: {e}", slide.part))?;
    let root = doc.root_element();
    let tree = kid(root, NS_P, "cSld")
        .and_then(|c| kid(c, NS_P, "spTree"))
        .ok_or_else(|| format!("{}: no shape tree", slide.part))?;
    let keys = Keys::of(state);
    let mut edits: Vec<Edit> = Vec::new();
    let mut notes = Vec::new();

    // The show itself: timing, transition, hidden.
    for c in elems(root) {
        let drop = if is(c, NS_P, "timing") || is(c, NS_P, "transition") {
            true
        } else if is(c, NS_MC, "AlternateContent") {
            elems(c).any(|ch| elems(ch).any(|x| is(x, NS_P, "timing") || is(x, NS_P, "transition")))
        } else {
            false
        };
        if drop {
            edits.push((c.range().start, c.range().end, String::new()));
        }
    }
    if root.attribute("show").is_some() {
        let start = root.range().start;
        let tag = &xml[start..tag_end(xml, start)];
        if let Some(at) = find_attr(tag, "show") {
            edits.push((start + at.0, start + at.1, String::new()));
        }
    }

    let mut cut: BTreeSet<u32> = keys.shapes.clone();
    for id in &keys.bg {
        if cut.contains(id) {
            continue;
        }
        let nodes = shapes_with(tree, *id);
        let all_hidden = nodes.iter().all(|n| {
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
        for n in shapes_with(tree, *id) {
            let c = cut_of(n);
            edits.push((c.range().start, c.range().end, String::new()));
        }
    }
    for (id, _) in keys.paras.iter().filter(|(id, _)| !cut.contains(id)) {
        for n in shapes_with(tree, *id) {
            for (i, p) in paragraphs(n).into_iter().enumerate() {
                if keys.para_hidden(*id, i as u32) {
                    hide_paragraph(xml, p, &mut edits);
                }
            }
        }
    }
    for (key, (fx, fy)) in &state.moved {
        let (id, rest) = key.split_once(':').unwrap_or((key, ""));
        let Ok(id) = id.parse::<u32>() else { continue };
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
        if cut.contains(&id) || (*fx == 0.0 && *fy == 0.0) {
            continue;
        }
        let d = (
            (fx * w as f64).round() as i64,
            (fy * h as f64).round() as i64,
        );
        let inherited = slide.shape(id).and_then(|s| s.rect);
        for n in shapes_with(tree, id) {
            if !move_shape(xml, n, d, inherited, &mut edits) {
                notes.push(format!(
                    "{}: not drawn moved (it has no position of its own)",
                    label(slide, id)
                ));
            }
        }
    }
    Ok(Frame {
        xml: apply(xml, edits),
        notes,
    })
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
    loop {
        let more: Vec<u32> = slide
            .shapes
            .iter()
            .filter(|s| s.group.is_some_and(|g| gone.contains(&g)) && !gone.contains(&s.id))
            .map(|s| s.id)
            .collect();
        if more.is_empty() {
            break;
        }
        gone.extend(more);
    }
    let mut out = slide.clone();
    out.shapes.retain(|s| !gone.contains(&s.id));
    let shift = |id: u32| -> Option<(i64, i64)> {
        let (fx, fy) = state.moved.get(&id.to_string())?;
        Some((
            (fx * w as f64).round() as i64,
            (fy * h as f64).round() as i64,
        ))
    };
    let ids: Vec<(u32, Option<u32>)> = out.shapes.iter().map(|s| (s.id, s.group)).collect();
    for s in &mut out.shapes {
        // Its own path and those of the groups around it.
        let (mut dx, mut dy) = shift(s.id).unwrap_or((0, 0));
        let mut g = s.group;
        let mut guard = 0;
        while let (Some(gid), true) = (g, guard < 64) {
            if let Some((x, y)) = shift(gid) {
                dx += x;
                dy += y;
            }
            g = ids.iter().find(|(i, _)| *i == gid).and_then(|(_, p)| *p);
            guard += 1;
        }
        if let Some(r) = &mut s.rect {
            r.x += dx;
            r.y += dy;
        }
    }
    out
}

/// What the pictures of this slide do not show, one line each.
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
    let mut emph: Vec<String> = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    for (_, e) in tl.effects() {
        let Some(id) = e.target.as_ref().and_then(timing::Target::id) else {
            continue;
        };
        let who = label(slide, id);
        match e.class_str() {
            "emph" => {
                let x = format!("{} {who}", e.name);
                if !emph.contains(&x) {
                    emph.push(x);
                }
            }
            "path" if !paths.contains(&who) => paths.push(who.clone()),
            _ => {}
        }
        if e.part && !parts.contains(&who) {
            parts.push(who);
        }
    }
    if !emph.is_empty() {
        out.push(format!(
            "emphasis is not drawn (shapes look as they do before it): {}",
            emph.join(", ")
        ));
    }
    if !paths.is_empty() {
        out.push(format!(
            "motion is not drawn, only where each path ends: {}",
            paths.join(", ")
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
    target: String,
    id: String,
    external: bool,
    span: (usize, usize),
}

fn read_rels(zip: &Zip, src: &dyn Source, part: &str) -> Option<(String, Vec<Rel>)> {
    let text = zip.read_text(src, &pptx::rels_name(part)).ok()?;
    let rels = {
        let doc = Document::parse(&text).ok()?;
        doc.descendants()
            .filter(|n| n.has_tag_name("Relationship"))
            .filter_map(|r| {
                let t = r.attribute("Type")?;
                Some(Rel {
                    kind: t.rsplit('/').next().unwrap_or(t).to_string(),
                    target: pptx::resolve(part, r.attribute("Target")?),
                    id: r.attribute("Id").unwrap_or("").to_string(),
                    external: r.attribute("TargetMode") == Some("External"),
                    span: (r.range().start, r.range().end),
                })
            })
            .collect()
    };
    Some((text, rels))
}

/// Every part reachable from `roots` through relationships a frame follows,
/// with each part's `.rels`. Only parts the package has.
fn closure(zip: &Zip, src: &dyn Source, roots: &[String]) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut queue: VecDeque<String> = roots.iter().cloned().collect();
    while let Some(p) = queue.pop_front() {
        if seen.len() >= PARTS_MAX || seen.contains(&p) || zip.entry(&p).is_none() {
            continue;
        }
        seen.insert(p.clone());
        let rn = pptx::rels_name(&p);
        if zip.entry(&rn).is_some() {
            seen.insert(rn);
        }
        if let Some((_, rels)) = read_rels(zip, src, &p) {
            for r in rels {
                if !r.external && !SKIP.contains(&r.kind.as_str()) {
                    queue.push_back(r.target);
                }
            }
        }
    }
    seen
}

const PRES: &str = "ppt/presentation.xml";
/// Presentation-level parts every frames deck carries.
const PRES_KINDS: &[&str] = &["theme", "presProps", "viewProps", "tableStyles", "font"];

/// The parts one slide's frames reach (its own part excluded), with the
/// presentation-level ones: what a frame's picture depends on.
pub fn reach(zip: &Zip, src: &dyn Source, slide_part: &str) -> BTreeSet<String> {
    let mut roots: Vec<String> = read_rels(zip, src, slide_part)
        .map(|(_, rels)| {
            rels.into_iter()
                .filter(|r| !r.external && !SKIP.contains(&r.kind.as_str()))
                .map(|r| r.target)
                .collect()
        })
        .unwrap_or_default();
    if let Some((_, rels)) = read_rels(zip, src, PRES) {
        roots.extend(
            rels.into_iter()
                .filter(|r| PRES_KINDS.contains(&r.kind.as_str()))
                .map(|r| r.target),
        );
    }
    roots.push(PRES.to_string());
    closure(zip, src, &roots)
}

/// The stamp of a set of parts: name, CRC and size of each, in order.
pub fn stamp(zip: &Zip, parts: &BTreeSet<String>) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        if let Some(e) = zip.entry(p) {
            out.extend(p.as_bytes());
            out.extend(e.crc.to_le_bytes());
            out.extend(e.size.to_le_bytes());
        }
    }
    out
}

/// 128 bits from two FNV-1a passes, each chunk length-prefixed: a frame's
/// cache key.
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

/// The frame parts' names, in order.
pub fn frame_part(i: usize) -> String {
    format!("ppt/slides/chimaera-frame{}.xml", i + 1)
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
        .filter(|r| r.kind == "slideMaster")
        .collect();
    let kept_pres: Vec<&Rel> = pres_rels
        .iter()
        .filter(|r| !r.external && PRES_KINDS.contains(&r.kind.as_str()))
        .collect();

    // What the frames reach.
    let mut sources: Vec<&str> = frames.iter().map(|f| f.part).collect();
    sources.sort_unstable();
    sources.dedup();
    let mut slide_rels: BTreeMap<&str, (String, Vec<Rel>)> = BTreeMap::new();
    let mut roots: Vec<String> = kept_pres.iter().map(|r| r.target.clone()).collect();
    for p in &sources {
        let (text, rels) =
            read_rels(zip, src, p).ok_or_else(|| format!("{p} has no relationships"))?;
        roots.extend(
            rels.iter()
                .filter(|r| !r.external && !SKIP.contains(&r.kind.as_str()))
                .map(|r| r.target.clone()),
        );
        slide_rels.insert(p, (text, rels));
    }
    let mut parts = closure(zip, src, &roots);
    parts.remove(PRES);
    parts.remove("ppt/_rels/presentation.xml.rels");
    let reached: BTreeSet<&str> = masters
        .iter()
        .filter(|m| parts.contains(&m.target))
        .map(|m| m.target.as_str())
        .collect();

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
                    let p = p.trim_start_matches('/');
                    p == PRES || parts.contains(p)
                }),
                _ => false,
            };
            if keep {
                s.push_str(&ct[c.range()]);
            }
        }
        for i in 0..frames.len() {
            s.push_str(&format!(
                r#"<Override PartName="/{}" ContentType="{CT_SLIDE}"/>"#,
                frame_part(i)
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

    // presentation.xml: only the frames, only the masters they reach.
    let pres = zip.read_text(src, PRES)?;
    let pres_new = {
        let doc = Document::parse(&pres).map_err(|e| format!("{PRES}: {e}"))?;
        let root = doc.root_element();
        let p = prefix_of(qname(&pres, root));
        let r_attr = match root.lookup_prefix(NS_R) {
            Some(r) => format!("{r}:id"),
            None => format!(r#"xmlns:chr="{NS_R}" chr:id"#),
        };
        let list: String = (0..frames.len())
            .map(|i| {
                format!(
                    r#"<{p}sldId id="{}" {r_attr}="rIdChimaeraFrame{}"/>"#,
                    256 + i,
                    i + 1
                )
            })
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
                        let keep = masters
                            .iter()
                            .any(|r| r.id == rid && reached.contains(r.target.as_str()));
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
        (r.kind == "slideMaster" && reached.contains(r.target.as_str()))
            || (!r.external && PRES_KINDS.contains(&r.kind.as_str()) && parts.contains(&r.target))
    }) {
        prels.push_str(&pres_rels_text[r.span.0..r.span.1]);
    }
    for i in 0..frames.len() {
        prels.push_str(&format!(
            r#"<Relationship Id="rIdChimaeraFrame{}" Type="{REL_SLIDE}" Target="slides/chimaera-frame{}.xml"/>"#,
            i + 1,
            i + 1
        ));
    }
    prels.push_str("</Relationships>");
    w.deflated("ppt/_rels/presentation.xml.rels", prels.as_bytes())?;

    // The frames, each with its slide's relationships (those it follows).
    for (i, f) in frames.iter().enumerate() {
        w.deflated(&frame_part(i), f.xml.as_bytes())?;
        let (text, rels) = &slide_rels[f.part];
        let edits: Vec<Edit> = rels
            .iter()
            .filter(|r| SKIP.contains(&r.kind.as_str()))
            .map(|r| (r.span.0, r.span.1, String::new()))
            .collect();
        w.deflated(
            &pptx::rels_name(&frame_part(i)),
            apply(text, edits).as_bytes(),
        )?;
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
    use crate::{pptx, zip::Zip};

    fn corpus(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/{name}.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    pub const DECKS: &[&str] = &[
        "autofit",
        "entrances",
        "exits-emphasis",
        "paragraphs",
        "triggers",
        "paths",
        "objects",
        "interactive",
        "transitions",
        "morph",
        "agent-written",
    ];

    /// Every state of every slide of a deck as frames, packed, and the pack
    /// read back with the crate's own model.
    fn frames_of(name: &str) -> (pptx::Deck, Vec<(usize, usize, State)>, Vec<u8>) {
        let bytes = corpus(name);
        let z = Zip::open(&bytes).unwrap();
        let deck = pptx::read(&z, &bytes).unwrap();
        let mut xmls = Vec::new();
        let mut which = Vec::new();
        for s in &deck.slides {
            let xml = z.read_text(&bytes, &s.part).unwrap();
            for (k, st) in timing::states(&s.timeline).into_iter().enumerate() {
                let f = frame_xml(&xml, &st, deck.w, deck.h, s).unwrap();
                xmls.push((s.part.clone(), f.xml));
                which.push((s.n, k, st));
            }
        }
        let ins: Vec<FrameIn> = xmls
            .iter()
            .map(|(p, x)| FrameIn { part: p, xml: x })
            .collect();
        let pack = build(&z, &bytes, &ins).unwrap();
        (deck, which, pack)
    }

    fn visible(slide: &Slide, id: u32, i: usize, xml: &str) -> bool {
        // A paragraph is visible unless its runs are painted clear.
        let doc = Document::parse(xml).unwrap();
        let tree = doc.descendants().find(|n| is(*n, NS_P, "spTree")).unwrap();
        let _ = slide;
        let nodes = shapes_with(tree, id);
        let n = nodes.first().unwrap();
        let p = paragraphs(*n)[i];
        !p.descendants().any(|d| {
            is(d, NS_A, "alpha")
                && d.attribute("val") == Some("0")
                && d.ancestors().any(|a| is(a, NS_A, "rPr"))
        })
    }

    #[test]
    fn every_corpus_frame_shows_exactly_its_golden_state() {
        for name in DECKS {
            let (deck, which, pack) = frames_of(name);
            let z = Zip::open(&pack).unwrap();
            let back = pptx::read(&z, &pack).unwrap();
            assert_eq!(back.slides.len(), which.len(), "{name}");
            assert_eq!((back.w, back.h), (deck.w, deck.h));
            for (f, (n, k, st)) in back.slides.iter().zip(&which) {
                let orig = &deck.slides[n - 1];
                let xml = z.read_text(&pack, &f.part).unwrap();
                assert!(
                    !xml.contains("p:timing>") && !xml.contains("<p:transition"),
                    "{name} {n}·{k}"
                );
                assert_eq!(f.layout, orig.layout, "{name} {n}·{k}");
                assert!(f.timeline.steps.iter().all(Vec::is_empty));
                // Shapes: those not hidden (with what is in them), nothing else.
                let want = frame_slide(orig, st, deck.w, deck.h);
                let got_ids: Vec<u32> = f.shapes.iter().map(|s| s.id).collect();
                let want_ids: Vec<u32> = want.shapes.iter().map(|s| s.id).collect();
                assert_eq!(
                    got_ids, want_ids,
                    "{name} slide {n} state {k}: {:?}",
                    st.hidden
                );
                for (g, w) in f.shapes.iter().zip(&want.shapes) {
                    assert_eq!(g.rect, w.rect, "{name} {n}·{k} #{}", g.id);
                    // Paragraphs: visible exactly when R5 says so.
                    for (i, _) in g.paras.iter().enumerate() {
                        let hidden = st.hidden.iter().any(|key| {
                            key.strip_prefix(&format!("{}:p", g.id))
                                .and_then(|r| r.split_once('-'))
                                .and_then(|(a, b)| {
                                    Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
                                })
                                .is_some_and(|(a, b)| a <= i && i <= b)
                        });
                        assert_eq!(
                            visible(f, g.id, i, &xml),
                            !hidden,
                            "{name} {n}·{k} #{} ¶{i}",
                            g.id
                        );
                    }
                    assert_eq!(g.text(), w.text(), "the text itself stays");
                }
            }
        }
    }

    #[test]
    fn paths_move_shapes_by_the_slide_size() {
        let (deck, which, pack) = frames_of("paths");
        let z = Zip::open(&pack).unwrap();
        let back = pptx::read(&z, &pack).unwrap();
        let (i, _) = which
            .iter()
            .enumerate()
            .find(|(_, (n, _, st))| *n == 2 && st.moved.get("2") == Some(&(0.25, 0.25)))
            .unwrap();
        let orig = deck.slides[1].shape(2).unwrap().rect.unwrap();
        let moved = back.slides[i].shape(2).unwrap().rect.unwrap();
        assert_eq!(moved.x - orig.x, (0.25 * deck.w as f64).round() as i64);
        assert_eq!(moved.y - orig.y, (0.25 * deck.h as f64).round() as i64);
    }

    #[test]
    fn everything_else_in_a_frame_stays_byte_for_byte() {
        let bytes = corpus("paragraphs");
        let z = Zip::open(&bytes).unwrap();
        let deck = pptx::read(&z, &bytes).unwrap();
        let s = &deck.slides[1];
        let xml = z.read_text(&bytes, &s.part).unwrap();
        let st = &timing::states(&s.timeline)[1];
        let f = frame_xml(&xml, st, deck.w, deck.h, s).unwrap();
        let cut = xml.find("<p:timing>").unwrap();
        // Up to the first hidden paragraph's runs the text is the same.
        let first = xml.find("Top two").unwrap();
        let same = f
            .xml
            .as_bytes()
            .iter()
            .zip(xml.as_bytes())
            .take_while(|(a, b)| a == b)
            .count();
        assert!(same > xml[..first].rfind("<a:p>").unwrap(), "{same}");
        assert!(f.xml.ends_with("</p:sld>"));
        assert!(f.xml.len() < cut + 2000);
        assert_eq!(f.xml.matches("<a:alpha val=\"0\"/>").count(), 2 * 2); // two paragraphs: run + bullet
    }

    #[test]
    fn a_hidden_paragraph_keeps_every_other_property() {
        let xml = r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" show="0"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id="4" name="B"/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:pPr lvl="1"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:buClr><a:srgbClr val="FF0000"/></a:buClr><a:buBlip/></a:pPr><a:r><a:rPr lang="en-US" sz="2000"><a:ln w="1"/><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill><a:latin typeface="Arial"/></a:rPr><a:t>x</a:t></a:r><a:r><a:t>y</a:t></a:r></a:p><a:p><a:r><a:t>z</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld><p:timing/></p:sld>"#;
        let st = State {
            hidden: vec!["4:p0-0".into()],
            moved: Default::default(),
        };
        let f = frame_xml(xml, &st, 100, 100, &Slide::default()).unwrap();
        let a0 = r#"<a:srgbClr val="000000"><a:alpha val="0"/></a:srgbClr>"#;
        assert!(
            f.xml.starts_with(r#"<p:sld xmlns:a="#) && !f.xml.contains("show="),
            "{}",
            f.xml
        );
        assert!(f.xml.contains(&format!(r#"<a:pPr lvl="1"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:buClr>{a0}</a:buClr><a:buNone/></a:pPr>"#)), "{}", f.xml);
        assert!(f.xml.contains(&format!(r#"<a:rPr lang="en-US" sz="2000"><a:solidFill>{a0}</a:solidFill><a:latin typeface="Arial"/></a:rPr><a:t>x</a:t>"#)), "{}", f.xml);
        assert!(
            f.xml.contains(&format!(
                r#"<a:r><a:rPr><a:solidFill>{a0}</a:solidFill></a:rPr><a:t>y</a:t>"#
            )),
            "{}",
            f.xml
        );
        assert!(f.xml.contains("<a:p><a:r><a:t>z</a:t></a:r></a:p>"));
        assert!(!f.xml.contains("<p:timing/>"));
    }

    #[test]
    fn a_shape_in_alternate_content_goes_with_its_wrapper_and_groups_move_in_child_space() {
        let xml = r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><p:cSld><p:spTree><mc:AlternateContent><mc:Choice Requires="a14"><p:sp><p:nvSpPr><p:cNvPr id="6" name="Eq"/></p:nvSpPr></p:sp></mc:Choice><mc:Fallback><p:pic><p:nvPicPr><p:cNvPr id="6" name="Eq"/></p:nvPicPr></p:pic></mc:Fallback></mc:AlternateContent><p:grpSp><p:nvGrpSpPr><p:cNvPr id="9" name="G"/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="200" cy="200"/><a:chOff x="0" y="0"/><a:chExt cx="100" cy="100"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="10" name="In"/></p:nvSpPr><p:spPr><a:xfrm><a:off x="5" y="7"/><a:ext cx="1" cy="1"/></a:xfrm></p:spPr></p:sp></p:grpSp></p:spTree></p:cSld></p:sld>"#;
        let mut moved = BTreeMap::new();
        moved.insert("10".to_string(), (0.5, 0.25));
        let st = State {
            hidden: vec!["6".into()],
            moved,
        };
        let f = frame_xml(xml, &st, 1000, 1000, &Slide::default()).unwrap();
        assert!(
            !f.xml.contains("AlternateContent") && !f.xml.contains("Eq"),
            "{}",
            f.xml
        );
        // 500 slide EMU right is 250 in a group drawn at twice its child size.
        assert!(f.xml.contains(r#"<a:off x="255" y="132"/>"#), "{}", f.xml);
    }

    #[test]
    fn a_deck_over_the_limit_is_refused_before_its_media_are_read() {
        let bytes = corpus("objects");
        let z = Zip::open(&bytes).unwrap();
        let deck = pptx::read(&z, &bytes).unwrap();
        let s = &deck.slides[0];
        let xml = z.read_text(&bytes, &s.part).unwrap();
        let f = [FrameIn {
            part: &s.part,
            xml: &xml,
        }];
        match build_max(&z, &bytes, &f, 4_000) {
            Err(BuildError::TooLarge(n)) => assert!(n > 4_000),
            other => panic!("{:?}", other.map(|v| v.len())),
        }
        assert!(build(&z, &bytes, &f).is_ok());
    }

    #[test]
    fn a_frame_key_follows_the_parts_it_reaches() {
        let bytes = corpus("objects");
        let z = Zip::open(&bytes).unwrap();
        let r = reach(&z, &bytes, "ppt/slides/slide1.xml");
        assert!(r.contains("ppt/presentation.xml"));
        assert!(r.iter().any(|p| p.starts_with("ppt/slideLayouts/")));
        assert!(r.iter().any(|p| p.starts_with("ppt/slideMasters/")));
        assert!(r.iter().any(|p| p.starts_with("ppt/theme/")));
        assert!(
            !r.iter().any(|p| p.starts_with("ppt/slides/slide")),
            "{r:?}"
        );
        let a = hash(&[b"x", &stamp(&z, &r)]);
        assert_eq!(a.len(), 32);
        assert_ne!(a, hash(&[b"y", &stamp(&z, &r)]));
        assert_ne!(hash(&[b"ab", b"c"]), hash(&[b"a", b"bc"]));
        // Both halves follow the input.
        let (x, y) = (hash(&[b"one"]), hash(&[b"two"]));
        assert_ne!(x[..16], y[..16]);
        assert_ne!(x[16..], y[16..]);
    }

    /// Writes every deck's frames pack beside the build output, for
    /// tests/frames_check.py (by hand: zipfile.testzip and LibreOffice).
    #[test]
    fn write_frames_packs_for_the_hand_check() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/frames-check");
        std::fs::create_dir_all(&dir).unwrap();
        for name in DECKS {
            let (_, which, pack) = frames_of(name);
            std::fs::write(dir.join(format!("{name}.pptx")), &pack).unwrap();
            std::fs::write(dir.join(format!("{name}.count")), which.len().to_string()).unwrap();
        }
    }
}
