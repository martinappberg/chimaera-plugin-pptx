//! A slide's parts copied for `duplicate_slide`: what the copy shares
//! (pictures, media, the layout, links, a chart's workbook), what it gets
//! its own of (notes, charts with their style, colours and theme override,
//! tags), and what is refused (SmartArt, embedded objects and files,
//! ActiveX, ink, chart drawings, anything unknown).

use std::collections::BTreeMap;

use super::super::{
    ensure_override, parse, rel_target, relative, rels, set_attr, splice, Bytes, Pkg, Rel, Splice,
    NS_REL,
};
use super::content_type_of;
use crate::pptx::rels_name;

/// Relationships one part may have before the copy refuses it.
const RELS_MAX: usize = 4_000;

/// What happens to one relationship of a copied part.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// The copy points where the original does.
    Keep,
    /// The target is copied too (its own plan for its relationships).
    Copy(String, Vec<(String, Plan)>),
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
        return Err(format!("{part} has over {RELS_MAX} relationships"));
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
/// `xml`: the copy's text when it differs from the original's.
pub fn copy_part(
    pkg: &mut Pkg,
    src: &str,
    to: &str,
    plan: &[(String, Plan)],
    xml: Option<String>,
    remap: &BTreeMap<String, String>,
) -> Result<(), String> {
    let text = match xml {
        Some(x) => x,
        None => pkg.text(src)?.to_string(),
    };
    // Copies made first, so this part's relationships can point at them.
    let mut made: BTreeMap<String, String> = remap.clone();
    for (_, p) in plan {
        if let Plan::Copy(sub, subplan) = p {
            let name = free_like(pkg, sub);
            copy_part(pkg, sub, &name, subplan, None, remap)?;
            made.insert(sub.clone(), name);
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
