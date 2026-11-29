//! Shape operations: text, box, name, delete, z-order, a new text box, a
//! simple table. Each one splices the slide's XML: what lies outside the
//! shape's span (or the one element a change touches) stays byte for byte.

mod format;
#[cfg(test)]
mod format_tests;
#[cfg(test)]
mod link_tests;
mod morph_note;
#[cfg(test)]
mod morph_note_tests;
mod new;
#[cfg(test)]
mod tests;
mod text;

use std::collections::BTreeSet;
use std::ops::Range;

use chimaera_plugin_api::serde_json::Value;
use roxmltree::{Document, Node};

use super::{
    content_end, drop_attr, drop_rel, parse, prefix, set_attr, shape_at, shapes_at, splice,
    start_tag, Cx, Done, Fail, ShapeAt, ShapeRef, SlideAt, Splice, NS_A, NS_P, NS_R,
};
use crate::read;
use crate::timing;

pub use format::format_text;
pub(crate) use format::{apply as format_apply, now_words, Fmt};
pub(crate) use morph_note::{
    notes as morph_notes, watch as morph_watch, whose as morph_whose, MorphSeen,
};
pub use new::{add_table, add_text};
pub(crate) use text::para_count;
pub use text::set_text;

/// A shape's name: what PowerPoint's selection pane takes.
const NAME_MAX: usize = 255;

// ---- finding things ----

/// The shape an operation names, with its slide's XML as it is now.
struct Target {
    r: ShapeRef,
    slide: SlideAt,
    xml: String,
    s: ShapeAt,
}

fn target(cx: &Cx, a: &Value) -> Result<Target, Fail> {
    let r = cx.shape_arg(a, "shape")?;
    let (slide, xml) = cx.slide_xml(r.slide)?;
    let s = shape_at(&slide.part, &xml, &r)?;
    Ok(Target { r, slide, xml, s })
}

/// `slide 257 #5 "Body"`: how an answer names a shape.
fn who(slide: u32, s: &ShapeAt) -> String {
    format!("slide {slide} #{} {}", s.id, timing::label(&s.name))
}

/// The element that spans exactly `r`.
fn node_at<'a, 'i>(doc: &'a Document<'i>, r: &Range<usize>) -> Option<Node<'a, 'i>> {
    doc.descendants()
        .find(|n| n.is_element() && n.range() == *r)
}

fn kid<'a, 'i>(n: Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name((ns, name)))
}

fn kids<'a, 'i: 'a>(
    n: Node<'a, 'i>,
    ns: &'a str,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.has_tag_name((ns, name)))
}

/// The prefix to write a namespace's elements with where `n` stands, and
/// the declaration to put on the element written when the part has none.
fn ns_prefix(n: Node, ns: &str, want: &str) -> (String, String) {
    match n.lookup_prefix(ns) {
        Some(p) if !p.is_empty() => (format!("{p}:"), String::new()),
        _ if n.lookup_namespace_uri(None) == Some(ns) => (String::new(), String::new()),
        _ => (format!("{want}:"), format!(" xmlns:{want}=\"{ns}\"")),
    }
}

/// The shape's `p:cNvPr`.
fn c_nv_pr<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name().starts_with("nv"))
        .and_then(|v| kid(v, NS_P, "cNvPr"))
}

/// What a shape is, in words, for a refusal: `a picture`, `a chart`, …
fn what(doc: &Document, s: &ShapeAt) -> &'static str {
    match s.elem.as_str() {
        "pic" => "a picture",
        "cxnSp" => "a connector",
        "grpSp" => "a group",
        "contentPart" => "ink",
        "graphicFrame" => match frame_kind(doc, s) {
            "table" => "a table",
            "chart" => "a chart",
            "diagram" => "a SmartArt diagram",
            _ => "an embedded object",
        },
        _ => "a shape",
    }
}

/// A graphic frame's content: `table`, `chart`, `diagram` or `object`.
fn frame_kind(doc: &Document, s: &ShapeAt) -> &'static str {
    let uri = node_at(doc, &s.range)
        .and_then(|n| kid(n, NS_A, "graphic"))
        .and_then(|g| kid(g, NS_A, "graphicData"))
        .and_then(|d| d.attribute("uri"))
        .unwrap_or("");
    if uri.ends_with("/table") {
        "table"
    } else if uri.contains("chart") {
        "chart"
    } else if uri.contains("diagram") {
        "diagram"
    } else {
        "object"
    }
}

/// Write the slide's new XML.
fn store(cx: &mut Cx, t: &Target, xml: String) -> Result<(), Fail> {
    cx.pkg
        .set(&t.slide.part, xml.into_bytes())
        .map_err(Fail::Bad)
}

/// A name argument: 1 to 255 characters, no control characters.
fn name_arg(a: &Value, key: &str) -> Result<Option<String>, Fail> {
    match &a[key] {
        Value::Null => Ok(None),
        Value::String(s) => {
            let n = s.chars().count();
            if n == 0 || n > NAME_MAX {
                return Err(Fail::Bad(format!(
                    "{key}: a name is 1 to {NAME_MAX} characters"
                )));
            }
            if s.chars().any(char::is_control) {
                return Err(Fail::Bad(format!(
                    "{key}: a name holds no control characters (tabs, line breaks)"
                )));
            }
            Ok(Some(s.clone()))
        }
        _ => Err(Fail::Bad(format!("{key}: give a name (text)"))),
    }
}

/// Relationship ids the XML refers to (`r:embed`, `r:id`, `r:link`, …).
fn rel_refs(xml: &str) -> BTreeSet<String> {
    let Ok(doc) = Document::parse(xml) else {
        return BTreeSet::new();
    };
    doc.descendants()
        .flat_map(|n| n.attributes())
        .filter(|at| at.namespace() == Some(NS_R) && !at.value().is_empty())
        .map(|at| at.value().to_string())
        .collect()
}

/// Drop the slide's relationships that `old` used and `new` no longer
/// does; the parts they pointed to stay. The ids dropped.
fn drop_unused_rels(cx: &mut Cx, part: &str, old: &str, new: &str) -> Result<Vec<String>, Fail> {
    let now = rel_refs(new);
    let gone: Vec<String> = rel_refs(old)
        .into_iter()
        .filter(|id| !now.contains(id))
        .collect();
    for id in &gone {
        drop_rel(cx.pkg, part, id).map_err(Fail::Bad)?;
    }
    Ok(gone)
}

/// `-0.4`, `30°`: a rotation as `deck_read` prints one.
fn degrees(rot: i64) -> String {
    let d = rot as f64 / 60_000.0;
    let s = format!("{d:.1}");
    format!("{}°", s.trim_end_matches('0').trim_end_matches('.'))
}

/// `1.5,2 6×3in`: a box as `deck_read` prints one.
fn box_words(x: i64, y: i64, w: i64, h: i64) -> String {
    format!(
        "{},{} {}×{}in",
        read::inches(x),
        read::inches(y),
        read::inches(w),
        read::inches(h)
    )
}

// ---- set_box ----

/// One full turn in 60,000ths of a degree.
const TURN: i64 = 21_600_000;

/// `set_box {shape, x?, y?, w?, h?, rot?}`.
pub fn set_box(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let t = target(cx, a)?;
    let opt = |k: &str| -> Result<Option<i64>, Fail> {
        match &a[k] {
            Value::Null => Ok(None),
            v => super::emu_arg(v, k).map(Some),
        }
    };
    let (x, y, w, h) = (opt("x")?, opt("y")?, opt("w")?, opt("h")?);
    let rot = match &a["rot"] {
        Value::Null => None,
        v => {
            let d = v
                .as_f64()
                .filter(|d| d.is_finite() && d.abs() <= 3600.0)
                .ok_or_else(|| Fail::Bad("rot: give degrees, like 30 or -15".into()))?;
            Some(((d * 60_000.0).round() as i64).rem_euclid(TURN))
        }
    };
    if [x, y, w, h, rot].iter().all(Option::is_none) {
        return Err(Fail::Bad(
            "give at least one of x, y, w, h (inches) or rot (degrees)".into(),
        ));
    }
    if w.is_some_and(|v| v <= 0) || h.is_some_and(|v| v <= 0) {
        return Err(Fail::Bad("w and h must be over 0".into()));
    }
    let s = &t.s;
    if let Some(g) = s.group {
        return Err(Fail::Bad(format!(
            "{} is in group #{g}: move the group, or ungroup it in PowerPoint",
            who(t.r.slide, s)
        )));
    }
    let doc = parse(&t.slide.part, &t.xml)?;
    let node = node_at(&doc, &s.range).ok_or_else(|| Fail::Bad("the shape moved".into()))?;
    if s.elem == "contentPart" {
        return Err(Fail::Bad(format!(
            "{} is ink: move it in PowerPoint",
            who(t.r.slide, s)
        )));
    }
    if s.elem == "graphicFrame" && rot.is_some_and(|r| r != 0) {
        return Err(Fail::Bad(format!(
            "{} is {}: PowerPoint does not rotate one",
            who(t.r.slide, s),
            what(&doc, s)
        )));
    }
    // The element that holds the box: `p:xfrm` of a graphic frame, else
    // `a:xfrm` in the shape's properties.
    let props = match s.elem.as_str() {
        "graphicFrame" => None,
        "grpSp" => kid(node, NS_P, "grpSpPr"),
        _ => kid(node, NS_P, "spPr"),
    };
    let xfrm = match props {
        Some(p) => kid(p, NS_A, "xfrm"),
        None => kid(node, NS_P, "xfrm"),
    };
    let (fx, fy, fw, fh, frot, splices) = match xfrm {
        Some(xf) => {
            let off = kid(xf, NS_A, "off");
            let ext = kid(xf, NS_A, "ext");
            let num =
                |n: Option<Node>, k: &str| n.and_then(|n| n.attribute(k)?.parse::<i64>().ok());
            let (Some(ox), Some(oy), Some(ow), Some(oh)) =
                (num(off, "x"), num(off, "y"), num(ext, "cx"), num(ext, "cy"))
            else {
                return Err(Fail::Bad(format!(
                    "{}: its box is written in a way this tool does not change (no a:off or a:ext): move it once in PowerPoint",
                    who(t.r.slide, s)
                )));
            };
            let old_rot = xf
                .attribute("rot")
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(0);
            let mut sp = Vec::new();
            let mut put = |n: Option<Node>, k: &str, v: Option<i64>| {
                if let (Some(n), Some(v)) = (n, v) {
                    sp.push(set_attr(&t.xml, n, k, &v.to_string()));
                }
            };
            put(off, "x", x);
            put(off, "y", y);
            put(ext, "cx", w);
            put(ext, "cy", h);
            if let Some(r) = rot {
                if r == 0 {
                    sp.extend(drop_attr(&t.xml, xf, "rot"));
                } else {
                    sp.push(set_attr(&t.xml, xf, "rot", &r.to_string()));
                }
            }
            (
                x.unwrap_or(ox),
                y.unwrap_or(oy),
                w.unwrap_or(ow),
                h.unwrap_or(oh),
                rot.unwrap_or(old_rot),
                sp,
            )
        }
        None => {
            // It inherits its box (a placeholder): write one, the values
            // not given from where the reader finds it.
            let inherited = if [x, y, w, h].iter().all(Option::is_some) {
                None
            } else {
                cx.slide_model(t.r.slide)
                    .map_err(Fail::Bad)?
                    .and_then(|sl| sl.shapes.iter().find(|m| m.id == s.id && m.name == s.name))
                    .and_then(|m| m.rect)
            };
            let full =
                |v: Option<i64>, f: fn(&crate::pptx::Rect) -> i64| v.or(inherited.as_ref().map(f));
            let (Some(fx), Some(fy), Some(fw), Some(fh)) = (
                full(x, |r| r.x),
                full(y, |r| r.y),
                full(w, |r| r.w),
                full(h, |r| r.h),
            ) else {
                return Err(Fail::Bad(format!(
                    "{}: its box comes from nowhere this tool can read: give x, y, w and h",
                    who(t.r.slide, s)
                )));
            };
            if fw <= 0 || fh <= 0 {
                return Err(Fail::Bad(format!(
                    "{}: its inherited box has no size: give w and h",
                    who(t.r.slide, s)
                )));
            }
            let fr = rot.unwrap_or(0);
            let (pa, decl) = ns_prefix(node, NS_A, "a");
            let rot_attr = if fr != 0 {
                format!(" rot=\"{fr}\"")
            } else {
                String::new()
            };
            let sp = match props {
                Some(p) => {
                    let xf = format!(
                        "<{pa}xfrm{decl}{rot_attr}><{pa}off x=\"{fx}\" y=\"{fy}\"/><{pa}ext cx=\"{fw}\" cy=\"{fh}\"/></{pa}xfrm>"
                    );
                    let tag = start_tag(&t.xml, p);
                    let open = &t.xml[tag.clone()];
                    if let Some(head) = open.strip_suffix("/>") {
                        // `<p:spPr/>`: opened, the box in it, closed.
                        let name = p_name(p);
                        vec![Splice::new(
                            tag,
                            format!("{}>{xf}</{name}>", head.trim_end()),
                        )]
                    } else {
                        vec![Splice::insert(tag.end, xf)]
                    }
                }
                None => {
                    // A graphic frame's `p:xfrm` follows its non-visual part.
                    let pp = prefix(node, NS_P);
                    let after = node
                        .children()
                        .find(|c| c.has_tag_name((NS_P, "nvGraphicFramePr")))
                        .map(|c| c.range().end)
                        .ok_or_else(|| Fail::Bad("the frame has no p:nvGraphicFramePr".into()))?;
                    vec![Splice::insert(
                        after,
                        format!(
                            "<{pp}xfrm{rot_attr}><{pa}off{decl} x=\"{fx}\" y=\"{fy}\"/><{pa}ext{decl} cx=\"{fw}\" cy=\"{fh}\"/></{pp}xfrm>"
                        ),
                    )]
                }
            };
            (fx, fy, fw, fh, fr, sp)
        }
    };
    if fw <= 0 || fh <= 0 {
        return Err(Fail::Bad("w and h must be over 0".into()));
    }
    let new = splice(&t.xml, splices)?;
    drop(doc);
    let line = format!(
        "{}: box now {}{}",
        who(t.r.slide, &t.s),
        box_words(fx, fy, fw, fh),
        if frot != 0 {
            format!(", rotated {}", degrees(frot))
        } else {
            String::new()
        }
    );
    store(cx, &t, new)?;
    Ok(Done::line(line))
}

/// An element's name as written (`p:spPr`).
fn p_name(n: Node) -> String {
    match n.tag_name().namespace().and_then(|ns| n.lookup_prefix(ns)) {
        Some(p) if !p.is_empty() => format!("{p}:{}", n.tag_name().name()),
        _ => n.tag_name().name().to_string(),
    }
}

// ---- rename ----

/// `rename {shape, to}`.
pub fn rename(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let to = name_arg(a, "to")?.ok_or_else(|| Fail::Bad("give `to`: the new name".into()))?;
    let t = target(cx, a)?;
    let was = who(t.r.slide, &t.s);
    if t.s.name == to {
        return Ok(Done::line(format!(
            "{was}: already named so; nothing changed"
        )));
    }
    let new = {
        let doc = parse(&t.slide.part, &t.xml)?;
        let c = node_at(&doc, &t.s.range)
            .and_then(c_nv_pr)
            .ok_or_else(|| Fail::Bad(format!("{was} has no p:cNvPr")))?;
        splice(&t.xml, vec![set_attr(&t.xml, c, "name", &to)])?
    };
    store(cx, &t, new)?;
    Ok(Done::line(format!("{was}: renamed {}", timing::label(&to))))
}

// ---- set_link ----

/// `p:cNvPr`'s children in the schema's order.
const CNVPR_KIDS: &[&str] = &["hlinkClick", "hlinkHover", "extLst"];

/// `set_link {shape, link}`: a click on the shape opens a web address or a
/// mail link (`link::want`), or `"none"` takes its link off. Written in its
/// `p:cNvPr`; a relationship nothing refers to any more goes.
pub fn set_link(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let want = match &a["link"] {
        Value::Null => {
            return Err(Fail::Bad(
                "set_link: give link: a web address, a mail link {\"mail\": …} or \"none\"".into(),
            ))
        }
        v => crate::edit::link::want(v).map_err(Fail::Bad)?,
    };
    let t = target(cx, a)?;
    let me = who(t.r.slide, &t.s);
    if t.s.elem == "contentPart" {
        return Err(Fail::Bad(format!("{me} is ink: link a shape")));
    }
    let were = crate::edit::rel_refs(&t.slide.part, &t.xml)?;
    let rid = match &want {
        crate::edit::link::Want::To(to) => {
            Some(crate::edit::hyperlink_rel(cx.pkg, &t.slide.part, to).map_err(Fail::Bad)?)
        }
        crate::edit::link::Want::None => None,
    };
    let (new, had, gone) = {
        let doc = parse(&t.slide.part, &t.xml)?;
        let c = node_at(&doc, &t.s.range)
            .and_then(c_nv_pr)
            .ok_or_else(|| Fail::Bad(format!("{me} has no p:cNvPr")))?;
        let had = c
            .children()
            .any(|k| k.has_tag_name((NS_A, "hlinkClick")) || k.has_tag_name((NS_A, "hlinkHover")));
        // What goes: its click (replaced), and with "none" its hover too;
        // named in the answer, whatever kind each was.
        let gone: Vec<String> = c
            .children()
            .filter(|k| {
                k.has_tag_name((NS_A, "hlinkClick"))
                    || (rid.is_none() && k.has_tag_name((NS_A, "hlinkHover")))
            })
            .filter(|k| {
                !(rid.is_some()
                    && k.attribute((NS_R, "id")) == rid.as_deref()
                    && k.attribute("action").is_none_or(|x| x.trim().is_empty()))
            })
            .filter_map(|k| crate::edit::link_said(cx.pkg, &t.slide.part, k))
            .collect();
        let (drop, add): (&[&str], Vec<(&str, String)>) = match &rid {
            Some(id) => (
                &["hlinkClick"],
                vec![("hlinkClick", crate::edit::hlink_el(c, id))],
            ),
            None => (&["hlinkClick", "hlinkHover"], Vec::new()),
        };
        let sp = format::edit_el(&t.xml, c, &[], &[], CNVPR_KIDS, drop, add);
        (splice(&t.xml, sp)?, had, gone)
    };
    store(cx, &t, new)?;
    let mut were = were;
    were.extend(rid);
    crate::edit::drop_unused_links(cx.pkg, &t.slide.part, &were).map_err(Fail::Bad)?;
    let said = crate::edit::links_said(&gone);
    Ok(Done::line(match &want {
        crate::edit::link::Want::To(to) if gone.is_empty() => {
            format!("{me}: a click on it opens {}", crate::edit::link::shown(to))
        }
        crate::edit::link::Want::To(to) => format!(
            "{me}: a click on it opens {} (it replaced: {said})",
            crate::edit::link::shown(to)
        ),
        crate::edit::link::Want::None if !gone.is_empty() => {
            format!("{me}: its link taken off ({said})")
        }
        crate::edit::link::Want::None if had => format!("{me}: its link taken off"),
        crate::edit::link::Want::None => format!("{me}: it had no link; nothing changed"),
    }))
}

// ---- delete_shape ----

/// The slide's `p:timing` mentions shape `id` (an effect, a build entry,
/// a trigger): `spid="id"` written in it.
fn timing_mentions(xml: &str, id: u32) -> bool {
    let Ok(doc) = Document::parse(xml) else {
        return false;
    };
    let want = id.to_string();
    doc.root_element()
        .children()
        .filter(|c| c.has_tag_name((NS_P, "timing")))
        .flat_map(|t| t.descendants())
        .any(|n| n.attribute("spid") == Some(want.as_str()))
}

/// `delete_shape {shape}`.
pub fn delete_shape(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let t = target(cx, a)?;
    let s = &t.s;
    s.alone(t.r.slide)?;
    let was = who(t.r.slide, s);
    let all = shapes_at(&t.slide.part, &t.xml)?;
    // The shape and, for a group, everything in it.
    let gone: Vec<&ShapeAt> = all
        .iter()
        .filter(|x| x.range.start >= s.outer.start && x.range.end <= s.outer.end)
        .collect();
    let ids: BTreeSet<u32> = gone.iter().map(|x| x.id).collect();
    let mut xml = splice(&t.xml, vec![Splice::new(s.outer.clone(), "")])?;
    let mut notes = Vec::new();
    // A connector glued to a deleted shape comes loose.
    let loose = {
        let doc = parse(&t.slide.part, &xml)?;
        let mut cut = Vec::new();
        let mut names = Vec::new();
        for n in doc.descendants().filter(|n| {
            (n.has_tag_name((NS_A, "stCxn")) || n.has_tag_name((NS_A, "endCxn")))
                && n.attribute("id")
                    .and_then(|v| v.parse::<u32>().ok())
                    .is_some_and(|v| ids.contains(&v))
        }) {
            cut.push(Splice::new(n.range(), ""));
            if let Some(c) = n
                .ancestors()
                .find(|p| p.has_tag_name((NS_P, "cxnSp")))
                .and_then(c_nv_pr)
            {
                let label = format!(
                    "#{} {}",
                    c.attribute("id").unwrap_or("?"),
                    timing::label(c.attribute("name").unwrap_or(""))
                );
                if !names.contains(&label) {
                    names.push(label);
                }
            }
        }
        if cut.is_empty() {
            None
        } else {
            Some((splice(&xml, cut)?, names))
        }
    };
    if let Some((x, names)) = loose {
        xml = x;
        names.iter().take(8).for_each(|n| {
            notes.push(format!(
                "connector {n} was glued to it: its end is loose now"
            ));
        });
    }
    let mut animated = false;
    for id in &ids {
        if !timing_mentions(&xml, *id) {
            continue;
        }
        if let Some(x) = crate::timing_write::drop_shape(&xml, *id)? {
            xml = x;
            animated = true;
        }
    }
    drop_unused_rels(cx, &t.slide.part, &t.xml, &xml)?;
    store(cx, &t, xml)?;
    let mut line = format!("{was} deleted");
    if s.elem == "grpSp" {
        let n = ids.len().saturating_sub(1);
        line.push_str(&format!(
            ", with the {n} shape{} in it",
            if n == 1 { "" } else { "s" }
        ));
    }
    let mut done = Done {
        line,
        notes,
        ..Done::default()
    };
    if animated {
        done.notes
            .push("its effects were taken off the slide's timeline".into());
        done.timelines.push(t.r.slide);
    }
    Ok(done)
}

// ---- z_order ----

fn is_shape_like(n: Node) -> bool {
    n.is_element()
        && matches!(
            n.tag_name().name(),
            "sp" | "pic" | "graphicFrame" | "cxnSp" | "grpSp" | "contentPart" | "AlternateContent"
        )
}

/// `z_order {shape, to}`.
pub fn z_order(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let to = a["to"].as_str().unwrap_or("");
    if !matches!(to, "front" | "back" | "forward" | "backward") {
        return Err(Fail::Bad(
            "give `to`: \"front\", \"back\", \"forward\" or \"backward\"".into(),
        ));
    }
    let t = target(cx, a)?;
    let s = &t.s;
    s.alone(t.r.slide)?;
    let was = who(t.r.slide, s);
    let all = shapes_at(&t.slide.part, &t.xml)?;
    let (splices, line) = {
        let doc = parse(&t.slide.part, &t.xml)?;
        let me = node_at(&doc, &s.outer).ok_or_else(|| Fail::Bad("the shape moved".into()))?;
        let parent = me
            .parent()
            .ok_or_else(|| Fail::Bad("the shape has no parent".into()))?;
        let sibs: Vec<Range<usize>> = parent
            .children()
            .filter(|c| is_shape_like(*c))
            .map(|c| c.range())
            .collect();
        let i = sibs
            .iter()
            .position(|r| *r == s.outer)
            .ok_or_else(|| Fail::Bad("the shape is not among its parent's".into()))?;
        let within = match s.group {
            Some(g) => format!("in group #{g}"),
            None => "on the slide".into(),
        };
        let name_of = |r: &Range<usize>| {
            all.iter()
                .find(|x| x.outer == *r && x.group == s.group)
                .map(|x| format!("#{} {}", x.id, timing::label(&x.name)))
                .unwrap_or_else(|| "a shape".into())
        };
        let front = matches!(to, "front" | "forward");
        let next = if front {
            sibs.get(i + 1)
        } else {
            i.checked_sub(1).and_then(|j| sibs.get(j))
        };
        let Some(next) = next else {
            let where_ = if front { "in front of" } else { "behind" };
            return Ok(Done::line(format!(
                "{was}: already {where_} everything {within}; nothing changed"
            )));
        };
        let (at, line) = match to {
            "front" => (
                sibs.last().map_or(next.end, |r| r.end),
                format!("{was}: brought to the front {within}"),
            ),
            "back" => (
                sibs.first().map_or(next.start, |r| r.start),
                format!("{was}: sent to the back {within}"),
            ),
            "forward" => (
                next.end,
                format!("{was}: brought forward, now in front of {}", name_of(next)),
            ),
            _ => (
                next.start,
                format!("{was}: sent backward, now behind {}", name_of(next)),
            ),
        };
        let me_xml = t
            .xml
            .get(s.outer.clone())
            .ok_or_else(|| Fail::Bad("the shape moved".into()))?
            .to_string();
        (
            vec![Splice::new(s.outer.clone(), ""), Splice::insert(at, me_xml)],
            line,
        )
    };
    let new = splice(&t.xml, splices)?;
    store(cx, &t, new)?;
    Ok(Done::line(line))
}

/// Where a new shape goes in the slide's tree: last, before the tree's
/// `p:extLst` when it has one.
fn tree_end(xml: &str, tree: Node) -> Result<usize, Fail> {
    match kid(tree, NS_P, "extLst") {
        Some(e) => Ok(e.range().start),
        None => content_end(xml, tree)
            .ok_or_else(|| Fail::Bad("the slide's shape tree is empty-tagged".into())),
    }
}
