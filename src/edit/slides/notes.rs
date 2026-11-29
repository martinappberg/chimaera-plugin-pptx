//! Speaker notes: the notes body placeholder's paragraphs replaced, or a
//! notes slide made (and a notes master, when the deck has none).

use super::super::{
    add_rel, content_end, ensure_override, parse, prefix, rel_target, rels, shapes_at, splice,
    Bytes, Fail, Pkg, SlideAt, Splice, NS_A, NS_P, PRES,
};
use super::{
    content_type_of, creation_ext, new_cid, ph_sp, placeholders, rel_kind, set_creation_id, Paras,
    CT_THEME, GRP_SP,
};
use crate::edit::Cx;

const CT_NOTES: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
const CT_NOTES_MASTER: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml";

/// The notes master a deck without one gets: python-pptx 1.0.2's default
/// (`pptx/templates/notesMaster.xml`, itself a PowerPoint 2016 for Mac
/// save: whitespace between tags removed, nothing else changed). Its boxes
/// are for a 4:3 slide on a portrait notes page; `notes_master_xml` fits
/// them to another slide shape as PowerPoint's own widescreen default does.
const NOTES_MASTER: &str = include_str!("notes_master.xml");

const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";

/// What `set_notes` did, in the answer's words.
pub struct NotesDone {
    pub what: String,
}

/// The slide's notes part, when it has one.
pub fn notes_of(pkg: &Pkg, slide_part: &str) -> Result<Option<String>, String> {
    Ok(rels(pkg, slide_part)?
        .iter()
        .find(|r| r.short() == "notesSlide" && !r.external)
        .map(|r| rel_target(slide_part, r)))
}

/// Set the slide's notes to `paras` (no paragraph, or only empty ones:
/// the notes text is cleared and the part kept).
pub fn set(cx: &mut Cx, slide: &SlideAt, paras: &Paras) -> Result<NotesDone, Fail> {
    let lang = super::lang(cx.pkg);
    let body = paras.xml(lang.as_deref());
    let n = paras.count();
    let said = if paras.is_empty() {
        "notes cleared".to_string()
    } else {
        format!("notes set, {n} paragraph{}", if n == 1 { "" } else { "s" })
    };
    if let Some(part) = notes_of(cx.pkg, &slide.part)? {
        let xml = cx.pkg.text(&part)?.to_string();
        let new = replace_body(cx, &part, &xml, &body)?;
        if new != xml {
            cx.pkg.set(&part, new.into_bytes())?;
        }
        return Ok(NotesDone { what: said });
    }
    if paras.is_empty() {
        return Ok(NotesDone {
            what: "no notes to clear".into(),
        });
    }
    let (master, made_master) = ensure_master(cx)?;
    make_notes(cx, slide, &master, &body)?;
    Ok(NotesDone {
        what: if made_master {
            format!("{said} (a notes slide and the deck's notes master made)")
        } else {
            format!("{said} (a notes slide made)")
        },
    })
}

/// `paras` (one line, `line`) added after the notes that are there, as
/// paragraphs of their own, unless a paragraph already holds `line`: false
/// then. What is there stays byte for byte: read from the part itself, not
/// from the deck model, whose notes are a capped, flattened excerpt. Notes
/// with no text (or no notes slide) are set as `set` does.
pub fn append(cx: &mut Cx, slide: &SlideAt, paras: &Paras, line: &str) -> Result<bool, Fail> {
    if let Some(part) = notes_of(cx.pkg, &slide.part)? {
        let xml = cx.pkg.text(&part)?.to_string();
        let shapes = shapes_at(&part, &xml)?;
        let body = shapes.iter().find(|s| {
            s.elem == "sp"
                && s.group.is_none()
                && matches!(&s.ph, Some((Some(t), _)) if t == "body")
        });
        let at = match body {
            Some(body) => {
                let doc = parse(&part, &xml)?;
                let a = prefix(doc.root_element(), NS_A);
                let last = doc
                    .descendants()
                    .find(|n| n.range() == body.range)
                    .and_then(|sp| sp.children().find(|c| c.has_tag_name((NS_P, "txBody"))))
                    .and_then(|tx| {
                        let texts: Vec<String> = tx
                            .children()
                            .filter(|c| c.has_tag_name((NS_A, "p")))
                            .map(|p| {
                                p.descendants()
                                    .filter(|n| n.has_tag_name((NS_A, "t")))
                                    .filter_map(|n| n.text())
                                    .collect()
                            })
                            .collect();
                        let end = tx
                            .children()
                            .rfind(|c| c.has_tag_name((NS_A, "p")))
                            .map(|p| p.range().end);
                        Some((texts, end?))
                    });
                match last {
                    Some((texts, _)) if texts.iter().any(|t| t.contains(line)) => return Ok(false),
                    // Notes with text, in a part whose DrawingML prefix is
                    // known: one paragraph more, after the last.
                    Some((texts, end))
                        if !a.is_empty() && texts.iter().any(|t| !t.trim().is_empty()) =>
                    {
                        Some((end, a))
                    }
                    _ => None,
                }
            }
            None => None,
        };
        if let Some((end, a)) = at {
            let lang = super::lang(cx.pkg);
            let mut more = paras.xml(lang.as_deref());
            if a != "a:" {
                more = more
                    .replace("<a:", &format!("<{a}"))
                    .replace("</a:", &format!("</{a}"));
            }
            let new = splice(&xml, vec![Splice::insert(end, more)])?;
            cx.pkg.set(&part, new.into_bytes())?;
            return Ok(true);
        }
    }
    set(cx, slide, paras)?;
    Ok(true)
}

/// The notes text body's paragraphs replaced; a notes slide without a body
/// placeholder gets one, cloned from its master.
fn replace_body(cx: &mut Cx, part: &str, xml: &str, paras: &str) -> Result<String, Fail> {
    let shapes = shapes_at(part, xml)?;
    let body = shapes.iter().find(|s| {
        s.elem == "sp" && s.group.is_none() && matches!(&s.ph, Some((Some(t), _)) if t == "body")
    });
    let doc = parse(part, xml)?;
    // The paragraphs are written as `a:`; a part that names DrawingML
    // otherwise gets them under its own prefix.
    let a = match doc.root_element().lookup_prefix(NS_A) {
        Some(a) if !a.is_empty() => format!("{a}:"),
        _ => {
            return Err(Fail::Bad(format!(
                "{} declares no DrawingML prefix on its root: set these notes in PowerPoint",
                crate::timing::label(part)
            )))
        }
    };
    let paras = &if a == "a:" {
        paras.to_string()
    } else {
        paras
            .replace("<a:", &format!("<{a}"))
            .replace("</a:", &format!("</{a}"))
    };
    let Some(body) = body else {
        // No body placeholder: one from the master, at the end of the tree.
        let master = rels(cx.pkg, part)?
            .iter()
            .find(|r| r.short() == "notesMaster" && !r.external)
            .map(|r| rel_target(part, r));
        let ph = match master {
            Some(m) => {
                let mx = cx.pkg.text(&m)?.to_string();
                placeholders(&m, &mx)?
                    .into_iter()
                    .find(|p| p.ty.as_deref() == Some("body"))
            }
            None => None,
        }
        .unwrap_or_else(super::Ph::notes_body);
        let tree = super::super::sp_tree(&doc)
            .ok_or_else(|| Fail::Bad("the notes slide has no shape tree".into()))?;
        let id = super::super::free_shape_id(part, xml)?;
        let at = content_end(xml, tree)
            .ok_or_else(|| Fail::Bad("the notes slide's shape tree is empty".into()))?;
        let sp = ph_sp(
            prefix(tree, NS_P).as_str(),
            &prefix(tree, NS_A),
            id,
            &ph,
            true,
            Some(paras),
        );
        return Ok(splice(xml, vec![Splice::insert(at, sp)])?);
    };
    let sp = doc
        .descendants()
        .find(|n| n.range() == body.range)
        .ok_or_else(|| Fail::Bad("the notes placeholder moved".into()))?;
    let p = prefix(sp, NS_P);
    let a = prefix(sp, NS_A);
    let s = match sp.children().find(|c| c.has_tag_name((NS_P, "txBody"))) {
        Some(tx) => {
            let ps: Vec<_> = tx
                .children()
                .filter(|c| c.has_tag_name((NS_A, "p")))
                .collect();
            match (ps.first(), ps.last()) {
                (Some(f), Some(l)) => Splice::new(f.range().start..l.range().end, paras),
                _ => match content_end(xml, tx) {
                    Some(at) => Splice::insert(at, paras),
                    None => Splice::new(
                        tx.range(),
                        format!("<{p}txBody><{a}bodyPr/><{a}lstStyle/>{paras}</{p}txBody>"),
                    ),
                },
            }
        }
        None => {
            let at = sp
                .children()
                .find(|c| c.has_tag_name((NS_P, "spPr")))
                .map(|n| n.range().end)
                .or_else(|| content_end(xml, sp))
                .ok_or_else(|| Fail::Bad("the notes placeholder is empty".into()))?;
            Splice::insert(
                at,
                format!("<{p}txBody><{a}bodyPr/><{a}lstStyle/>{paras}</{p}txBody>"),
            )
        }
    };
    Ok(splice(xml, vec![s])?)
}

/// The deck's notes master, made when it has none: `(part, made)`.
fn ensure_master(cx: &mut Cx) -> Result<(String, bool), Fail> {
    let prels = rels(cx.pkg, PRES)?;
    if let Some(r) = prels
        .iter()
        .find(|r| r.short() == "notesMaster" && !r.external)
    {
        return Ok((rel_target(PRES, r), false));
    }
    // Its theme: a copy of the first slide master's, so the notes use the
    // deck's fonts and colours (PowerPoint derives it from the deck's too).
    let master = super::master_parts(cx.pkg)?
        .into_iter()
        .next()
        .ok_or_else(|| Fail::Bad("the deck has no slide master".into()))?;
    let theme = rels(cx.pkg, &master)?
        .iter()
        .find(|r| r.short() == "theme" && !r.external)
        .map(|r| rel_target(&master, r))
        .ok_or_else(|| Fail::Bad("the deck's slide master has no theme".into()))?;
    let theme_xml = cx.pkg.text(&theme)?.to_string();
    let theme_rels = crate::pptx::rels_name(&theme);
    let theme_rels_xml = if cx.pkg.has(&theme_rels) {
        Some(cx.pkg.text(&theme_rels)?.to_string())
    } else {
        None
    };
    let pres = cx.pkg.text(PRES)?.to_string();
    let (sw, sh) = slide_size(&pres);
    let mut mxml = notes_master_xml(sw, sh);
    let cid = new_cid(cx);
    mxml = set_creation_id("notes master", &mxml, cid)?;

    let new_theme = cx.pkg.free_name("ppt/theme/theme", ".xml");
    cx.pkg.add(&new_theme, Bytes::Mem(theme_xml.into_bytes()))?;
    if let Some(r) = theme_rels_xml {
        // Same folder: the targets stay right.
        cx.pkg.add(
            &crate::pptx::rels_name(&new_theme),
            Bytes::Mem(r.into_bytes()),
        )?;
    }
    let ct = content_type_of(cx.pkg, &theme)?.unwrap_or_else(|| CT_THEME.to_string());
    ensure_override(cx.pkg, &new_theme, &ct)?;
    let part = cx.pkg.free_name("ppt/notesMasters/notesMaster", ".xml");
    cx.pkg
        .add(&part, Bytes::Mem(format!("{DECL}{mxml}").into_bytes()))?;
    add_rel(cx.pkg, &part, &rel_kind("theme"), &new_theme)?;
    ensure_override(cx.pkg, &part, CT_NOTES_MASTER)?;
    let rid = add_rel(cx.pkg, PRES, &rel_kind("notesMaster"), &part)?;
    let pres = cx.pkg.text(PRES)?.to_string();
    let pres = super::pres::insert_notes_master(&pres, &rid)?;
    cx.pkg.set(PRES, pres.into_bytes())?;
    Ok((part, true))
}

fn slide_size(pres: &str) -> (i64, i64) {
    let doc = parse(PRES, pres).ok();
    doc.as_ref()
        .and_then(|d| {
            d.root_element()
                .children()
                .find(|c| c.has_tag_name((NS_P, "sldSz")))
        })
        .and_then(|s| {
            Some((
                s.attribute("cx")?.parse::<i64>().ok()?,
                s.attribute("cy")?.parse::<i64>().ok()?,
            ))
        })
        .filter(|(w, h)| *w > 0 && *h > 0)
        .unwrap_or((12_192_000, 6_858_000))
}

/// The stencil with its slide image (and notes box) fitted to the slide's
/// shape: 4:3 as recorded; otherwise PowerPoint's widescreen notes master
/// (slide image 685800,1143000 5486400 wide, notes 685800,4400550
/// 5486400 × 3600450), the image's height from the slide's proportions.
fn notes_master_xml(sw: i64, sh: i64) -> String {
    if sw * 3 == sh * 4 {
        return NOTES_MASTER.to_string();
    }
    let w: i64 = 5_486_400;
    let h = (w * sh / sw).clamp(1, 3_429_000);
    NOTES_MASTER
        .replace(
            r#"<a:off x="1143000" y="685800"/><a:ext cx="4572000" cy="3429000"/>"#,
            &format!(r#"<a:off x="685800" y="1143000"/><a:ext cx="{w}" cy="{h}"/>"#),
        )
        .replace(
            r#"<a:off x="685800" y="4343400"/><a:ext cx="5486400" cy="4114800"/>"#,
            r#"<a:off x="685800" y="4400550"/><a:ext cx="5486400" cy="3600450"/>"#,
        )
}

/// A notes slide for `slide`, with the master's slide image and body
/// placeholders (as python-pptx clones them; PowerPoint names them so).
fn make_notes(cx: &mut Cx, slide: &SlideAt, master: &str, paras: &str) -> Result<(), Fail> {
    let mxml = cx.pkg.text(master)?.to_string();
    let phs = placeholders(master, &mxml)?;
    let mut sps = String::new();
    let mut id = 2;
    let mut body = false;
    for ph in phs
        .iter()
        .filter(|p| matches!(p.ty.as_deref(), Some("sldImg" | "body")))
    {
        let is_body = ph.ty.as_deref() == Some("body");
        if is_body && body {
            continue;
        }
        body |= is_body;
        sps.push_str(&ph_sp("p:", "a:", id, ph, true, is_body.then_some(paras)));
        id += 1;
    }
    if !body {
        sps.push_str(&ph_sp(
            "p:",
            "a:",
            id,
            &super::Ph::notes_body(),
            true,
            Some(paras),
        ));
    }
    let cid = new_cid(cx);
    let xml = format!(
        "{DECL}<p:notes xmlns:a=\"{NS_A}\" xmlns:r=\"{}\" xmlns:p=\"{NS_P}\"><p:cSld><p:spTree>{GRP_SP}{sps}</p:spTree>{}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>",
        super::super::NS_R,
        creation_ext("p:", cid)
    );
    let part = cx.pkg.free_name("ppt/notesSlides/notesSlide", ".xml");
    cx.pkg.add(&part, Bytes::Mem(xml.into_bytes()))?;
    add_rel(cx.pkg, &part, &rel_kind("notesMaster"), master)?;
    add_rel(cx.pkg, &part, &rel_kind("slide"), &slide.part)?;
    ensure_override(cx.pkg, &part, CT_NOTES)?;
    add_rel(cx.pkg, &slide.part, &rel_kind("notesSlide"), &part)?;
    Ok(())
}

/// For tests: the stencil parses and holds the placeholders notes need.
#[cfg(test)]
pub fn stencil_ok() -> bool {
    let x = notes_master_xml(12_192_000, 6_858_000);
    roxmltree::Document::parse(&x).is_ok()
        && x.contains(r#"<a:ext cx="5486400" cy="3086100"/>"#)
        && placeholders("m", NOTES_MASTER)
            .map(|p| p.iter().any(|p| p.ty.as_deref() == Some("body")))
            .unwrap_or(false)
}
