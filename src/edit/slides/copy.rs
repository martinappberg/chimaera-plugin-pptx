//! A slide's parts copied for `duplicate_slide`: what the copy shares
//! (pictures, media, the layout, links), what it gets its own of (notes,
//! charts with their embedded workbook, style, colours and theme override,
//! tags), and what is refused (SmartArt, embedded objects and files,
//! ActiveX, ink, chart drawings, anything unknown). PowerPoint's own
//! Duplicate gives every chart its own workbook: two charts on one
//! workbook ask for a repair.

use std::collections::BTreeMap;

use super::super::{
    ensure_override, parse, rel_target, relative, rels, set_attr, splice, Bytes, Pkg, Rel, Splice,
    CT_NAME, NS_CT, NS_REL,
};
use super::content_type_of;
use crate::pptx::rels_name;

/// Where a package keeps embedded files (a chart's workbook).
const EMBEDDINGS: &str = "ppt/embeddings/";

/// Relationships one part may have before the copy refuses it.
const RELS_MAX: usize = 4_000;

/// What happens to one relationship of a copied part.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// The copy points where the original does.
    Keep,
    /// The target is copied too (its own plan for its relationships).
    Copy(String, Vec<(String, Plan)>),
    /// A part that is not loaded (a chart's embedded workbook), copied by
    /// its bytes, which the caller reads first (`data`).
    Data(String),
    /// The copy has no such relationship.
    Drop,
}

/// The plan for the copy of a slide's notes slide or a chart's part.
fn plan_rels(
    pkg: &Pkg,
    part: &str,
    what: &dyn Fn(&Rel) -> Result<Plan, String>,
) -> Result<Vec<(String, Plan)>, String> {
    let rs = rels(pkg, part)?;
    if rs.len() > RELS_MAX {
        return Err(format!(
            "{} has over {RELS_MAX} relationships",
            crate::edit::q(part)
        ));
    }
    rs.iter().map(|r| Ok((r.id.clone(), what(r)?))).collect()
}

/// Kinds a copy shares with its original.
fn shared(short: &str) -> bool {
    matches!(
        short,
        "slideLayout" | "image" | "media" | "video" | "audio" | "hdphoto" | "hyperlink" | "slide"
    )
}

/// What a slide's relationship becomes in its copy; `Err` names what is on
/// the slide that cannot be copied faithfully.
pub fn plan_slide(pkg: &Pkg, slide: &str) -> Result<Vec<(String, Plan)>, Result<String, String>> {
    let rs = rels(pkg, slide).map_err(Err)?;
    if rs.len() > RELS_MAX {
        return Err(Ok(format!("over {RELS_MAX} relationships")));
    }
    let mut out = Vec::new();
    for r in &rs {
        let short = r.short();
        let plan = if r.external || shared(short) {
            Plan::Keep
        } else {
            let target = rel_target(slide, r);
            match short {
                "notesSlide" => Plan::Copy(target, Vec::new()),
                "tags" => {
                    if !rels(pkg, &target).map_err(Err)?.is_empty() {
                        return Err(Ok("tags with their own relationships".into()));
                    }
                    Plan::Copy(target, Vec::new())
                }
                "chart" => {
                    let sub = plan_rels(pkg, &target, &|c| {
                        Ok(match c.short() {
                            _ if c.external => Plan::Keep,
                            "package" if rel_target(&target, c).starts_with(EMBEDDINGS) => {
                                Plan::Data(rel_target(&target, c))
                            }
                            "package" | "image" | "oleObject" => Plan::Keep,
                            "chartStyle" | "chartColorStyle" | "themeOverride" => {
                                let t = rel_target(&target, c);
                                if !rels(pkg, &t)?.is_empty() {
                                    return Err("a chart part with its own relationships".into());
                                }
                                Plan::Copy(t, Vec::new())
                            }
                            "chartUserShapes" => {
                                return Err("a chart with shapes drawn on it".into())
                            }
                            other => {
                                return Err(format!(
                                    "a chart with a {} part",
                                    crate::timing::label(other)
                                ))
                            }
                        })
                    });
                    match sub {
                        Ok(sub) => Plan::Copy(target, sub),
                        Err(e) => return Err(Ok(e)),
                    }
                }
                "comments" | "commentAuthors" => Plan::Drop,
                "diagramData" | "diagramLayout" | "diagramQuickStyle" | "diagramColors"
                | "diagramDrawing" => return Err(Ok("a SmartArt diagram".into())),
                "oleObject" | "vmlDrawing" => return Err(Ok("an embedded object (OLE)".into())),
                "package" => return Err(Ok("an embedded file".into())),
                "control" | "activeXControlBinary" => return Err(Ok("an ActiveX control".into())),
                "ink" | "customXml" => return Err(Ok("ink".into())),
                "chartEx" => return Err(Ok("a chart of a newer kind (chartEx)".into())),
                other => {
                    return Err(Ok(format!(
                        "a part duplicate_slide cannot copy ({})",
                        crate::timing::label(other)
                    )))
                }
            }
        };
        out.push((r.id.clone(), plan));
    }
    Ok(out)
}

/// `ppt/charts/chart12.xml` → a free `ppt/charts/chartN.xml`.
pub fn free_like(pkg: &Pkg, part: &str) -> String {
    let (stem, ext) = match part.rsplit_once('.') {
        Some((s, e)) if !e.contains('/') => (s, format!(".{e}")),
        _ => (part, String::new()),
    };
    let prefix = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    pkg.free_name(prefix, &ext)
}

/// Copy `src` to `to` (XML, loaded), its content type with it, and its
/// relationships by `plan`; `remap` points a target elsewhere in this
/// part and the parts it copies (the notes slide's slide: the new one).
/// `xml`: the copy's text when it differs from the original's; `data`: the
/// bytes of every `Plan::Data` part, by its name.
pub fn copy_part(
    pkg: &mut Pkg,
    src: &str,
    to: &str,
    plan: &[(String, Plan)],
    xml: Option<String>,
    remap: &BTreeMap<String, String>,
    data: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    let text = match xml {
        Some(x) => x,
        None => pkg.text(src)?.to_string(),
    };
    // Copies made first, so this part's relationships can point at them.
    let mut made: BTreeMap<String, String> = remap.clone();
    for (_, p) in plan {
        match p {
            Plan::Copy(sub, subplan) => {
                let name = free_like(pkg, sub);
                copy_part(pkg, sub, &name, subplan, None, remap, data)?;
                made.insert(sub.clone(), name);
            }
            Plan::Data(sub) => {
                let bytes = data
                    .get(sub)
                    .ok_or_else(|| format!("{} was not read", crate::edit::q(sub)))?
                    .clone();
                let name = free_like(pkg, sub);
                pkg.add(&name, Bytes::Mem(bytes))?;
                match content_type_of(pkg, sub)? {
                    Some(ct) => ensure_override(pkg, &name, &ct)?,
                    None if has_default(pkg, &name)? => {}
                    None => return Err(format!("{} has no content type", crate::edit::q(sub))),
                }
                made.insert(sub.clone(), name);
            }
            _ => {}
        }
    }
    pkg.add(to, Bytes::Mem(text.into_bytes()))?;
    if let Some(ct) = content_type_of(pkg, src)? {
        ensure_override(pkg, to, &ct)?;
    }
    let rels_src = rels_name(src);
    if pkg.has(&rels_src) {
        let rtext = pkg.text(&rels_src)?.to_string();
        let new = {
            let doc = parse(&rels_src, &rtext)?;
            let mut cuts = Vec::new();
            for r in doc
                .root_element()
                .children()
                .filter(|n| n.has_tag_name((NS_REL, "Relationship")))
            {
                let id = r.attribute("Id").unwrap_or("");
                let p = plan.iter().find(|(i, _)| i == id).map(|(_, p)| p);
                if p == Some(&Plan::Drop) {
                    cuts.push(Splice::new(r.range(), ""));
                    continue;
                }
                if r.attribute("TargetMode") == Some("External") {
                    continue;
                }
                let target = crate::pptx::resolve(src, r.attribute("Target").unwrap_or(""));
                if let Some(new_target) = made.get(&target) {
                    cuts.push(set_attr(&rtext, r, "Target", &relative(to, new_target)));
                } else if crate::pptx::resolve(to, r.attribute("Target").unwrap_or("")) != target {
                    // Another folder: the same part, written from the copy.
                    cuts.push(set_attr(&rtext, r, "Target", &relative(to, &target)));
                }
            }
            splice(&rtext, cuts)?
        };
        pkg.add(&rels_name(to), Bytes::Mem(new.into_bytes()))?;
    }
    Ok(())
}

/// The content types give `part`'s extension a default.
pub fn has_default(pkg: &Pkg, part: &str) -> Result<bool, String> {
    let Some((_, ext)) = part.rsplit_once('.').filter(|(_, e)| !e.contains('/')) else {
        return Ok(false);
    };
    let text = pkg.text(CT_NAME)?;
    let doc = parse(CT_NAME, text)?;
    Ok(doc.root_element().children().any(|n| {
        n.has_tag_name((NS_CT, "Default"))
            && n.attribute("Extension")
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    }))
}

/// Every part a plan copies by its bytes (a chart's workbook), in order;
/// a workbook two copied charts share is listed for each.
pub fn data(plan: &[(String, Plan)]) -> Vec<&str> {
    let mut out = Vec::new();
    for (_, p) in plan {
        match p {
            Plan::Data(s) => out.push(s.as_str()),
            Plan::Copy(_, sub) => out.extend(data(sub)),
            _ => {}
        }
    }
    out
}

/// Every part a plan copies (for the answer and the tests).
pub fn copied(plan: &[(String, Plan)]) -> Vec<&str> {
    let mut out = Vec::new();
    for (_, p) in plan {
        if let Plan::Copy(s, sub) = p {
            out.push(s.as_str());
            out.extend(copied(sub));
        }
    }
    out
}
