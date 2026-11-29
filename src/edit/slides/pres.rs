//! `ppt/presentation.xml` edits as text: the slide list, sections
//! (`p14:sectionLst`), custom shows and the notes master's entry. Pure:
//! the part's text in, its text out, every change a splice.

use roxmltree::Node;

use super::super::{content_end, parse, prefix, splice, start_tag, Splice, NS_P, NS_R, PRES};

pub const NS_P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";

/// The largest slide id the schema allows (`ST_SlideId`).
const SLIDE_ID_MAX: u32 = 2_147_483_647;
/// Slide ids start here.
const SLIDE_ID_MIN: u32 = 256;

fn kid<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name((NS_P, name)))
}

fn sld_ids<'a, 'i>(list: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    list.children().filter(|c| c.has_tag_name((NS_P, "sldId")))
}

/// Every `p:sldId@id` written, in order.
pub fn slide_ids(xml: &str) -> Result<Vec<u32>, String> {
    let doc = parse(PRES, xml)?;
    Ok(kid(doc.root_element(), "sldIdLst")
        .map(|l| {
            sld_ids(l)
                .filter_map(|s| s.attribute("id")?.parse().ok())
                .collect()
        })
        .unwrap_or_default())
}

/// A slide id no slide has, nor had (`also`: the ids of the deck on disk,
/// so a slide deleted in this edit never lends its id to a new one): one
/// more than the largest (at least 256), or the first free one when the
/// largest is the schema's last.
pub fn new_slide_id(xml: &str, also: &[u32]) -> Result<u32, String> {
    let mut ids = slide_ids(xml)?;
    ids.extend_from_slice(also);
    let max = ids.iter().copied().max().unwrap_or(SLIDE_ID_MIN - 1);
    if max < SLIDE_ID_MAX {
        return Ok(max.max(SLIDE_ID_MIN - 1) + 1);
    }
    // Bounded: among n + 1 candidates one is free.
    (SLIDE_ID_MIN..=SLIDE_ID_MAX)
        .take(ids.len() + 1)
        .find(|c| !ids.contains(c))
        .ok_or_else(|| "the deck's slide ids are used up".to_string())
}

/// A `p:sldId` element for a new slide, in the part's own prefixes.
pub fn sld_id_elem(xml: &str, id: u32, rid: &str) -> Result<String, String> {
    let doc = parse(PRES, xml)?;
    let root = doc.root_element();
    let p = prefix(root, NS_P);
    Ok(match root.lookup_prefix(NS_R) {
        Some(r) if !r.is_empty() => format!("<{p}sldId id=\"{id}\" {r}:id=\"{rid}\"/>"),
        _ => format!("<{p}sldId xmlns:r=\"{NS_R}\" id=\"{id}\" r:id=\"{rid}\"/>"),
    })
}

/// `elem` (a `p:sldId`) put in the slide list: right after slide `after`'s
/// entry, or first (None). The list is made, in schema order, when the
/// deck has none.
pub fn insert_slide(xml: &str, elem: &str, after: Option<u32>) -> Result<String, String> {
    let s = {
        let doc = parse(PRES, xml)?;
        let root = doc.root_element();
        let p = prefix(root, NS_P);
        match kid(root, "sldIdLst") {
            Some(list) => {
                let prev = after.and_then(|a| {
                    sld_ids(list)
                        .find(|s| s.attribute("id").and_then(|v| v.parse().ok()) == Some(a))
                });
                match (prev, content_end(xml, list)) {
                    (Some(prev), _) => Splice::insert(prev.range().end, elem),
                    (None, Some(_)) => Splice::insert(start_tag(xml, list).end, elem),
                    (None, None) => {
                        Splice::new(list.range(), format!("<{p}sldIdLst>{elem}</{p}sldIdLst>"))
                    }
                }
            }
            None => {
                // After sldMasterIdLst, notesMasterIdLst, handoutMasterIdLst.
                let at = root
                    .children()
                    .rfind(|c| {
                        ["sldMasterIdLst", "notesMasterIdLst", "handoutMasterIdLst"]
                            .iter()
                            .any(|n| c.has_tag_name((NS_P, *n)))
                    })
                    .map(|n| n.range().end)
                    .unwrap_or_else(|| start_tag(xml, root).end);
                Splice::insert(at, format!("<{p}sldIdLst>{elem}</{p}sldIdLst>"))
            }
        }
    };
    splice(xml, vec![s])
}

/// The slide's `p:sldId` taken out of the list: the new text and the
/// element's own text. A list left empty goes too (PowerPoint writes none
/// for a deck without slides).
pub fn remove_slide(xml: &str, id: u32) -> Result<(String, String), String> {
    let (s, elem) = {
        let doc = parse(PRES, xml)?;
        let list = kid(doc.root_element(), "sldIdLst").ok_or("the deck has no slide list")?;
        let all: Vec<Node> = sld_ids(list).collect();
        let me = all
            .iter()
            .find(|s| s.attribute("id").and_then(|v| v.parse().ok()) == Some(id))
            .ok_or_else(|| format!("slide {id} is not in the slide list"))?;
        let elem = xml[me.range()].to_string();
        if all.len() == 1 {
            (Splice::new(list.range(), ""), elem)
        } else {
            (Splice::new(me.range(), ""), elem)
        }
    };
    Ok((splice(xml, vec![s])?, elem))
}

fn section_lst<'a, 'i>(root: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    kid(root, "extLst")?
        .descendants()
        .find(|d| d.has_tag_name((NS_P14, "sectionLst")))
}

fn section_ids<'a, 'i>(n: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    n.descendants()
        .filter(|d| d.has_tag_name((NS_P14, "sldId")))
}

/// A slide joins the section of the slide it follows (`after`), right
/// after it; at the start (None), or when that slide is in no section, the
/// first section's start. No sections: unchanged.
pub fn section_insert(xml: &str, id: u32, after: Option<u32>) -> Result<String, String> {
    let s = {
        let doc = parse(PRES, xml)?;
        let Some(lst) = section_lst(doc.root_element()) else {
            return Ok(xml.to_string());
        };
        let p = prefix(lst, NS_P14);
        let elem = format!("<{p}sldId id=\"{id}\"/>");
        let prev = after.and_then(|a| {
            section_ids(lst).find(|s| s.attribute("id").and_then(|v| v.parse().ok()) == Some(a))
        });
        match prev {
            Some(prev) => Splice::insert(prev.range().end, elem),
            None => {
                let Some(first) = lst.children().find(|c| c.has_tag_name((NS_P14, "section")))
                else {
                    return Ok(xml.to_string());
                };
                match first
                    .children()
                    .find(|c| c.has_tag_name((NS_P14, "sldIdLst")))
                {
                    Some(l) if content_end(xml, l).is_some() => {
                        Splice::insert(start_tag(xml, l).end, elem)
                    }
                    Some(l) => Splice::new(l.range(), format!("<{p}sldIdLst>{elem}</{p}sldIdLst>")),
                    None => match content_end(xml, first) {
                        Some(at) => {
                            Splice::insert(at, format!("<{p}sldIdLst>{elem}</{p}sldIdLst>"))
                        }
                        None => return Ok(xml.to_string()),
                    },
                }
            }
        }
    };
    splice(xml, vec![s])
}

/// The slide's entries leave every section.
pub fn section_remove(xml: &str, id: u32) -> Result<String, String> {
    let cuts: Vec<Splice> = {
        let doc = parse(PRES, xml)?;
        let Some(lst) = section_lst(doc.root_element()) else {
            return Ok(xml.to_string());
        };
        section_ids(lst)
            .filter(|s| s.attribute("id").and_then(|v| v.parse().ok()) == Some(id))
            .map(|s| Splice::new(s.range(), ""))
            .collect()
    };
    splice(xml, cuts)
}

/// Custom shows lose the slide (named by its relationship id).
pub fn custom_shows_remove(xml: &str, rid: &str) -> Result<String, String> {
    let cuts: Vec<Splice> = {
        let doc = parse(PRES, xml)?;
        let Some(lst) = kid(doc.root_element(), "custShowLst") else {
            return Ok(xml.to_string());
        };
        lst.descendants()
            .filter(|d| d.has_tag_name((NS_P, "sld")) && d.attribute((NS_R, "id")) == Some(rid))
            .map(|d| Splice::new(d.range(), ""))
            .collect()
    };
    splice(xml, cuts)
}

/// How many custom shows list the slide (by relationship id).
pub fn custom_shows_with(xml: &str, rid: &str) -> Result<usize, String> {
    let doc = parse(PRES, xml)?;
    Ok(kid(doc.root_element(), "custShowLst")
        .map(|l| {
            l.children()
                .filter(|c| {
                    c.descendants().any(|d| {
                        d.has_tag_name((NS_P, "sld")) && d.attribute((NS_R, "id")) == Some(rid)
                    })
                })
                .count()
        })
        .unwrap_or(0))
}

/// The notes master's entry: `p:notesMasterIdLst` after the slide masters'
/// list, as PowerPoint writes it.
pub fn insert_notes_master(xml: &str, rid: &str) -> Result<String, String> {
    let s = {
        let doc = parse(PRES, xml)?;
        let root = doc.root_element();
        let p = prefix(root, NS_P);
        let entry = match root.lookup_prefix(NS_R) {
            Some(r) if !r.is_empty() => format!("<{p}notesMasterId {r}:id=\"{rid}\"/>"),
            _ => format!("<{p}notesMasterId xmlns:r=\"{NS_R}\" r:id=\"{rid}\"/>"),
        };
        match kid(root, "notesMasterIdLst") {
            Some(l) => match content_end(xml, l) {
                Some(at) => Splice::insert(at, entry),
                None => Splice::new(
                    l.range(),
                    format!("<{p}notesMasterIdLst>{entry}</{p}notesMasterIdLst>"),
                ),
            },
            None => {
                let at = kid(root, "sldMasterIdLst")
                    .map(|n| n.range().end)
                    .unwrap_or_else(|| start_tag(xml, root).end);
                Splice::insert(
                    at,
                    format!("<{p}notesMasterIdLst>{entry}</{p}notesMasterIdLst>"),
                )
            }
        }
    };
    splice(xml, vec![s])
}

/// The deck's text language (`p:defaultTextStyle/a:defPPr/a:defRPr@lang`),
/// for new runs; None when it has none or an odd one.
pub fn language(xml: &str) -> Option<String> {
    let doc = parse(PRES, xml).ok()?;
    let lang = kid(doc.root_element(), "defaultTextStyle")?
        .descendants()
        .find(|d| d.tag_name().name() == "defRPr")?
        .attribute("lang")?;
    (lang.len() <= 16 && lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| lang.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = r#"<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId2"/><p:sldId id="300" r:id="rId3"/></p:sldIdLst><p:sldSz cx="1" cy="1"/><p:custShowLst><p:custShow name="A" id="0"><p:sldLst><p:sld r:id="rId3"/><p:sld r:id="rId2"/></p:sldLst></p:custShow></p:custShowLst><p:extLst><p:ext uri="{521415D9-36F7-43E2-AB2F-B90AF26B5E84}"><p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p14:section name="One" id="{1}"><p14:sldIdLst><p14:sldId id="256"/></p14:sldIdLst></p14:section><p14:section name="Two" id="{2}"><p14:sldIdLst><p14:sldId id="300"/></p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>"#;

    #[test]
    fn ids_lists_sections_and_shows() {
        assert_eq!(new_slide_id(P, &[]).unwrap(), 301);
        let e = sld_id_elem(P, 301, "rId9").unwrap();
        assert_eq!(e, r#"<p:sldId id="301" r:id="rId9"/>"#);
        let x = insert_slide(P, &e, Some(256)).unwrap();
        assert_eq!(slide_ids(&x).unwrap(), vec![256, 301, 300]);
        let x = insert_slide(P, &e, None).unwrap();
        assert_eq!(slide_ids(&x).unwrap(), vec![301, 256, 300]);
        let (x, elem) = remove_slide(P, 256).unwrap();
        assert_eq!(elem, r#"<p:sldId id="256" r:id="rId2"/>"#);
        let (x, _) = remove_slide(&x, 300).unwrap();
        assert!(!x.contains("<p:sldIdLst"));
        let x = insert_slide(&x, &e, None).unwrap();
        assert!(x.contains(
            r#"</p:sldMasterIdLst><p:sldIdLst><p:sldId id="301" r:id="rId9"/></p:sldIdLst><p:sldSz"#
        ));
        let s = section_insert(P, 301, Some(256)).unwrap();
        assert!(s.contains(r#"<p14:sldId id="256"/><p14:sldId id="301"/></p14:sldIdLst></p14:section><p14:section name="Two""#));
        let s = section_insert(P, 301, None).unwrap();
        assert!(s.contains(
            r#"name="One" id="{1}"><p14:sldIdLst><p14:sldId id="301"/><p14:sldId id="256"/>"#
        ));
        let s = section_remove(P, 300).unwrap();
        assert!(s.contains(r#"name="Two" id="{2}"><p14:sldIdLst></p14:sldIdLst>"#));
        assert_eq!(custom_shows_with(P, "rId3").unwrap(), 1);
        let c = custom_shows_remove(P, "rId3").unwrap();
        assert!(c.contains(r#"<p:sldLst><p:sld r:id="rId2"/></p:sldLst>"#));
        let n = insert_notes_master(P, "rId7").unwrap();
        assert!(n.contains(r#"</p:sldMasterIdLst><p:notesMasterIdLst><p:notesMasterId r:id="rId7"/></p:notesMasterIdLst><p:sldIdLst>"#));
        assert_eq!(language(P), None);
    }

    #[test]
    fn the_last_slide_id_is_reused_from_the_free_ones() {
        let x = P.replace("id=\"300\"", "id=\"2147483647\"");
        assert_eq!(new_slide_id(&x, &[]).unwrap(), 257);
    }
}
