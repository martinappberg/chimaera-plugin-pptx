//! Slide operations: add, duplicate, delete, move, hide, notes, and
//! `morph_from` (a duplicate with a Morph transition and paired names).
//!
//! Every slide part written here is what PowerPoint writes for a new or
//! copied slide (python-pptx where PowerPoint's choice is not recorded):
//! placeholders cloned from the layout without their boxes, a fresh
//! `p14:creationId` in `p:cSld/p:extLst`, `p:clrMapOvr` with
//! `a:masterClrMapping`. `ppt/presentation.xml` changes by splices only
//! (`pres`); `docProps/app.xml`'s counts are left for PowerPoint's next save.

use std::collections::BTreeMap;

use chimaera_plugin_api::serde_json::Value;
use roxmltree::Node;

use super::shapes::Fmt;
use super::{
    add_rel, content_end, drop_attr, drop_override, drop_rel, parse, prefix, rel_target, rels,
    set_attr, shapes_at, slide_at, slide_list, splice, Bytes, Cx, Done, Fail, Made, Pkg, SlideAt,
    Splice, CT_NAME, NS_A, NS_CT, NS_P, NS_R, PRES, REL_BASE, TEXT_MAX,
};
use crate::timing;

mod copy;
mod notes;
mod pres;

use pres::NS_P14;

const CT_THEME: &str = "application/vnd.openxmlformats-officedocument.theme+xml";
const CT_SLIDE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
/// The extension PowerPoint keeps a slide's creation id in.
const CREATION_URI: &str = "{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}";
/// The shape tree's own properties, as PowerPoint writes them.
const GRP_SP: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;
const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";

/// Masters and layouts read when looking a layout up.
const MASTERS_MAX: usize = 64;
const LAYOUTS_MAX: usize = 1_000;
/// Layout names an error lists.
const LAYOUT_NAMES_MAX: usize = 40;
/// Paragraphs one text may have.
const PARAS_MAX: usize = 2_000;
/// Shapes `pair` may list.
const PAIRS_MAX: usize = 400;
/// Morph's duration bounds (ms): what PowerPoint's box takes.
const MORPH_MS: (i64, i64) = (10, 59_000);

fn rel_kind(short: &str) -> String {
    format!("{REL_BASE}{short}")
}

// ---- text ----

/// Paragraphs to write: `(text, level)`, and each one's own formatting.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Paras(Vec<(String, u32)>, Vec<Fmt>);

impl Paras {
    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// No text at all (an empty string, or only empty paragraphs).
    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|(t, _)| t.is_empty())
    }

    /// The `a:p` elements; `lang` the deck's text language.
    pub fn xml(&self, lang: Option<&str>) -> String {
        let rpr = |el: &str| match lang {
            Some(l) => format!("<a:{el} lang=\"{}\" dirty=\"0\"/>", super::esc_attr(l)),
            None => format!("<a:{el} dirty=\"0\"/>"),
        };
        if self.is_empty() && self.fmts().is_empty() {
            return "<a:p/>".into();
        }
        let mut s = String::new();
        for (t, lvl) in &self.0 {
            s.push_str("<a:p>");
            if *lvl > 0 {
                s.push_str(&format!("<a:pPr lvl=\"{lvl}\"/>"));
            }
            if t.is_empty() {
                s.push_str(&rpr("endParaRPr"));
            } else {
                s.push_str(&format!(
                    "<a:r>{}<a:t>{}</a:t></a:r>",
                    rpr("rPr"),
                    super::esc(t)
                ));
            }
            s.push_str("</a:p>");
        }
        s
    }
}

impl Paras {
    /// The paragraphs (0-based) with formatting of their own.
    pub(crate) fn fmts(&self) -> Vec<(usize, Fmt)> {
        self.1
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.is_empty())
            .map(|(i, f)| (i, f.clone()))
            .collect()
    }
}

/// A text argument: a string (`\n` separates paragraphs) or a list of
/// paragraphs, each a string or `{"text", "level", "bullets", …}` (level
/// 0–8; the paragraph properties of `format_text`).
pub fn paras_arg(v: &Value, key: &str) -> Result<Paras, Fail> {
    let mut fmts: Vec<Fmt> = Vec::new();
    let mut out = Vec::new();
    let mut bytes = 0usize;
    let mut push = |t: &str, lvl: u32, out: &mut Vec<(String, u32)>| -> Result<(), Fail> {
        bytes += t.len();
        if bytes > TEXT_MAX {
            return Err(Fail::Bad(format!(
                "{key}: over {} KiB of text",
                TEXT_MAX >> 10
            )));
        }
        if out.len() >= PARAS_MAX {
            return Err(Fail::Bad(format!("{key}: over {PARAS_MAX} paragraphs")));
        }
        out.push((t.replace('\r', ""), lvl));
        Ok(())
    };
    match v {
        Value::String(s) => {
            for line in s.split('\n') {
                push(line, 0, &mut out)?;
            }
        }
        Value::Array(list) => {
            for p in list {
                match p {
                    Value::String(s) => push(s, 0, &mut out)?,
                    Value::Object(_) => {
                        let t = p["text"].as_str().ok_or_else(|| {
                            Fail::Bad(format!("{key}: a paragraph object needs \"text\""))
                        })?;
                        let lvl = match &p["level"] {
                            Value::Null => 0,
                            l => l.as_u64().filter(|l| *l <= 8).ok_or_else(|| {
                                Fail::Bad(format!("{key}: a paragraph's level is 0 to 8"))
                            })? as u32,
                        };
                        if t.contains('\n') {
                            return Err(Fail::Bad(format!(
                                "{key}: one paragraph object holds one paragraph (no line breaks)"
                            )));
                        }
                        let mut f = Fmt::of(p, key)?;
                        f.level = None;
                        fmts.resize(out.len(), Fmt::default());
                        push(t, lvl, &mut out)?;
                        fmts.push(f);
                    }
                    _ => {
                        return Err(Fail::Bad(format!(
                            "{key}: a paragraph is a string or {{\"text\", \"level\"}}"
                        )))
                    }
                }
            }
            if out.is_empty() {
                out.push((String::new(), 0));
            }
        }
        _ => {
            return Err(Fail::Bad(format!(
                "give `{key}`: text (\\n between paragraphs) or a list of paragraphs"
            )))
        }
    }
    fmts.resize(out.len(), Fmt::default());
    Ok(Paras(out, fmts))
}

/// The deck's text language, for new runs.
fn lang(pkg: &Pkg) -> Option<String> {
    pres::language(pkg.text(PRES).ok()?)
}

// ---- parts and content types ----

/// A part's content type from its `Override` (None: its extension's
/// default applies).
fn content_type_of(pkg: &Pkg, part: &str) -> Result<Option<String>, String> {
    let text = pkg.text(CT_NAME)?;
    let doc = parse(CT_NAME, text)?;
    let want = format!("/{part}");
    Ok(doc
        .root_element()
        .children()
        .find(|n| {
            n.has_tag_name((NS_CT, "Override"))
                && n.attribute("PartName")
                    .is_some_and(|p| p.eq_ignore_ascii_case(&want))
        })
        .and_then(|n| n.attribute("ContentType"))
        .map(str::to_string))
}

/// The slide masters in `p:sldMasterIdLst`'s order.
fn master_parts(pkg: &Pkg) -> Result<Vec<String>, String> {
    let prels = rels(pkg, PRES)?;
    let text = pkg.text(PRES)?;
    let doc = parse(PRES, text)?;
    let mut out: Vec<String> = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name((NS_P, "sldMasterIdLst")))
        .map(|l| {
            l.children()
                .filter_map(|m| {
                    let rid = m.attribute((NS_R, "id"))?;
                    let r = prels.iter().find(|r| r.id == rid && !r.external)?;
                    Some(rel_target(PRES, r))
                })
                .take(MASTERS_MAX)
                .collect()
        })
        .unwrap_or_default();
    if out.is_empty() {
        out = prels
            .iter()
            .filter(|r| r.short() == "slideMaster" && !r.external)
            .map(|r| rel_target(PRES, r))
            .take(MASTERS_MAX)
            .collect();
    }
    Ok(out)
}

/// Every layout reachable from the masters, `(part, name)`, in the
/// masters' order.
fn layouts(pkg: &Pkg) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    for m in master_parts(pkg)? {
        let mrels = rels(pkg, &m)?;
        let mtext = pkg.text(&m)?;
        let mdoc = parse(&m, mtext)?;
        let mut parts: Vec<String> = mdoc
            .root_element()
            .children()
            .find(|n| n.has_tag_name((NS_P, "sldLayoutIdLst")))
            .map(|l| {
                l.children()
                    .filter_map(|e| {
                        let rid = e.attribute((NS_R, "id"))?;
                        let r = mrels.iter().find(|r| r.id == rid && !r.external)?;
                        Some(rel_target(&m, r))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if parts.is_empty() {
            parts = mrels
                .iter()
                .filter(|r| r.short() == "slideLayout" && !r.external)
                .map(|r| rel_target(&m, r))
                .collect();
        }
        for p in parts {
            if out.len() >= LAYOUTS_MAX {
                return Ok(out);
            }
            if out.iter().any(|(q, _)| *q == p) {
                continue;
            }
            let Ok(text) = pkg.text(&p) else { continue };
            let doc = parse(&p, text)?;
            let name = doc
                .root_element()
                .children()
                .find(|n| n.has_tag_name((NS_P, "cSld")))
                .and_then(|c| c.attribute("name"))
                .unwrap_or("")
                .to_string();
            out.push((p, name));
        }
    }
    Ok(out)
}

// ---- placeholders ----

/// A placeholder's `p:ph` as written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ph {
    pub ty: Option<String>,
    pub orient: Option<String>,
    pub sz: Option<String>,
    pub idx: Option<String>,
    /// The layout's own prompt text shows in the empty placeholder.
    pub prompt: Option<String>,
}

impl Ph {
    /// A notes slide's body when its master has none to clone.
    fn notes_body() -> Ph {
        Ph {
            ty: Some("body".into()),
            idx: Some("1".into()),
            ..Ph::default()
        }
    }

    /// Its type, `obj` when not written.
    fn kind(&self) -> &str {
        self.ty.as_deref().unwrap_or("obj")
    }

    /// Its index, `0` when not written.
    fn index(&self) -> &str {
        self.idx.as_deref().unwrap_or("0")
    }

    fn is_title(&self) -> bool {
        matches!(self.kind(), "title" | "ctrTitle")
    }

    /// Placeholders a new slide gets a text body in (python-pptx's list).
    fn has_text(&self) -> bool {
        matches!(
            self.kind(),
            "title" | "ctrTitle" | "subTitle" | "body" | "obj"
        )
    }

    /// The name python-pptx (and PowerPoint) give a slide's copy.
    fn base_name(&self, notes: bool) -> String {
        let base = match self.kind() {
            "body" if notes => "Notes Placeholder",
            "body" => "Text Placeholder",
            "obj" => "Content Placeholder",
            "title" | "ctrTitle" => "Title",
            "subTitle" => "Subtitle",
            "chart" => "Chart Placeholder",
            "clipArt" => "ClipArt Placeholder",
            "dt" => "Date Placeholder",
            "ftr" => "Footer Placeholder",
            "hdr" => "Header Placeholder",
            "media" => "Media Placeholder",
            "dgm" => "SmartArt Placeholder",
            "pic" => "Picture Placeholder",
            "sldNum" => "Slide Number Placeholder",
            "tbl" => "Table Placeholder",
            "sldImg" => "Slide Image Placeholder",
            _ => "Placeholder",
        };
        if self.orient.as_deref() == Some("vert") {
            format!("Vertical {base}")
        } else {
            base.to_string()
        }
    }

    /// `<p:ph …/>` in schema order, defaults left out as python-pptx does.
    /// `hasCustomPrompt` is kept (python-pptx drops it): without it the
    /// empty placeholder shows PowerPoint's generic prompt, not the layout's.
    fn xml(&self, p: &str) -> String {
        let mut s = format!("<{p}ph");
        let attrs = [
            ("type", &self.ty, "obj"),
            ("orient", &self.orient, "horz"),
            ("sz", &self.sz, "full"),
            ("idx", &self.idx, "0"),
            ("hasCustomPrompt", &self.prompt, "0"),
        ];
        for (name, v, default) in attrs {
            if let Some(v) = v.as_deref().filter(|v| *v != default) {
                s.push_str(&format!(" {name}=\"{}\"", super::esc_attr(v)));
            }
        }
        s.push_str("/>");
        s
    }
}

/// The placeholders of a layout or master (its shape tree's own `p:sp`
/// children), in z-order.
fn placeholders(part: &str, xml: &str) -> Result<Vec<Ph>, String> {
    let doc = parse(part, xml)?;
    let Some(tree) = super::sp_tree(&doc) else {
        return Ok(Vec::new());
    };
    Ok(tree
        .children()
        .filter(|n| n.has_tag_name((NS_P, "sp")))
        .filter_map(|sp| {
            let ph = sp
                .children()
                .find(|c| c.has_tag_name((NS_P, "nvSpPr")))?
                .children()
                .find(|c| c.has_tag_name((NS_P, "nvPr")))?
                .children()
                .find(|c| c.has_tag_name((NS_P, "ph")))?;
            let a = |k: &str| ph.attribute(k).map(str::to_string);
            Some(Ph {
                ty: a("type"),
                orient: a("orient"),
                sz: a("sz"),
                idx: a("idx"),
                prompt: a("hasCustomPrompt"),
            })
        })
        .take(LAYOUTS_MAX)
        .collect())
}

/// A placeholder shape cloned from `ph` (no box: it inherits one).
/// `paras`: its paragraphs; a text-bearing one without gets one empty.
fn ph_sp(p: &str, a: &str, id: u32, ph: &Ph, notes: bool, paras: Option<&str>) -> String {
    let name = format!("{} {}", ph.base_name(notes), id.saturating_sub(1));
    let locks = if ph.kind() == "sldImg" {
        format!("<{a}spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/>")
    } else {
        format!("<{a}spLocks noGrp=\"1\"/>")
    };
    let text = if notes {
        ph.kind() == "body"
    } else {
        ph.has_text()
    };
    let body = match (paras, text) {
        (Some(ps), _) => format!("<{p}txBody><{a}bodyPr/><{a}lstStyle/>{ps}</{p}txBody>"),
        (None, true) => format!("<{p}txBody><{a}bodyPr/><{a}lstStyle/><{a}p/></{p}txBody>"),
        (None, false) => String::new(),
    };
    format!(
        "<{p}sp><{p}nvSpPr><{p}cNvPr id=\"{id}\" name=\"{}\"/><{p}cNvSpPr>{locks}</{p}cNvSpPr><{p}nvPr>{}</{p}nvPr></{p}nvSpPr><{p}spPr/>{body}</{p}sp>",
        super::esc_attr(&name),
        ph.xml(p)
    )
}

// ---- creation ids ----

/// A new slide creation id (`p14:creationId@val`, an unsigned int).
fn new_cid(cx: &mut Cx) -> u32 {
    ((cx.random() >> 32) as u32).max(1)
}

/// The extension holding a creation id, as PowerPoint writes it.
fn creation_ext(p: &str, cid: u32) -> String {
    format!(
        "<{p}extLst><{p}ext uri=\"{CREATION_URI}\"><p14:creationId xmlns:p14=\"{NS_P14}\" val=\"{cid}\"/></{p}ext></{p}extLst>"
    )
}

/// The part's `p:cSld` creation id set (added when it has none).
fn set_creation_id(part: &str, xml: &str, cid: u32) -> Result<String, String> {
    let s = {
        let doc = parse(part, xml)?;
        let csld = doc
            .root_element()
            .children()
            .find(|n| n.has_tag_name((NS_P, "cSld")))
            .ok_or_else(|| format!("{} has no p:cSld", crate::edit::q(part)))?;
        let p = prefix(csld, NS_P);
        let ext = csld.children().find(|n| n.has_tag_name((NS_P, "extLst")));
        match ext {
            Some(ext) => match ext
                .descendants()
                .find(|d| d.has_tag_name((NS_P14, "creationId")))
            {
                Some(c) => set_attr(xml, c, "val", &cid.to_string()),
                None => {
                    let one = format!(
                        "<{p}ext uri=\"{CREATION_URI}\"><p14:creationId xmlns:p14=\"{NS_P14}\" val=\"{cid}\"/></{p}ext>"
                    );
                    match content_end(xml, ext) {
                        Some(at) => Splice::insert(at, one),
                        None => Splice::new(ext.range(), format!("<{p}extLst>{one}</{p}extLst>")),
                    }
                }
            },
            None => {
                let at = content_end(xml, csld)
                    .ok_or_else(|| format!("{}: p:cSld is empty", crate::edit::q(part)))?;
                Splice::insert(at, creation_ext(&p, cid))
            }
        }
    };
    splice(xml, vec![s])
}

// ---- where a slide goes ----

#[derive(Debug, Clone, Copy, PartialEq)]
enum Where {
    Start,
    End,
    After(u32),
}

fn where_arg(cx: &Cx, a: &Value, key: &str, default: Option<Where>) -> Result<Where, Fail> {
    match &a[key] {
        Value::Null => default.ok_or_else(|| {
            Fail::Bad(format!(
                "give `{key}`: a slide id (the slide goes right after it), \"start\" or \"end\""
            ))
        }),
        Value::String(s) if s.trim().eq_ignore_ascii_case("start") => Ok(Where::Start),
        Value::String(s) if s.trim().eq_ignore_ascii_case("end") => Ok(Where::End),
        _ => {
            let id = cx.slide_arg(a, key)?;
            slide_at(cx.pkg, id)?;
            Ok(Where::After(id))
        }
    }
}

/// The slide a new one follows (None: it goes first).
fn follows(list: &[SlideAt], w: Where) -> Option<u32> {
    match w {
        Where::Start => None,
        Where::End => list.last().map(|s| s.id),
        Where::After(id) => Some(id),
    }
}

/// A new slide part put in the show: its relationship, `p:sldId`, its
/// section. Its id.
fn enlist(pkg: &mut Pkg, part: &str, after: Option<u32>) -> Result<u32, String> {
    let rid = add_rel(pkg, PRES, &rel_kind("slide"), part)?;
    let xml = pkg.text(PRES)?.to_string();
    let was = match pkg.before(PRES) {
        Some(b) => pres::slide_ids(std::str::from_utf8(b).unwrap_or(""))?,
        None => Vec::new(),
    };
    let id = pres::new_slide_id(&xml, &was)?;
    let elem = pres::sld_id_elem(&xml, id, &rid)?;
    let xml = pres::insert_slide(&xml, &elem, after)?;
    let xml = pres::section_insert(&xml, id, after)?;
    pkg.set(PRES, xml.into_bytes())?;
    Ok(id)
}

fn position(pkg: &Pkg, id: u32) -> Result<usize, Fail> {
    Ok(slide_at(pkg, id)?.pos)
}

fn shape_list(names: &[(u32, String)]) -> String {
    names
        .iter()
        .map(|(id, n)| format!("#{id} {}", timing::label(n)))
        .collect::<Vec<_>>()
        .join(", ")
}

// ---- the operations ----

/// `add_slide {layout, after?, title?, body?, texts?, notes?}`.
pub fn add_slide(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let want = a["layout"].as_str().ok_or_else(|| {
        Fail::Bad(
            "give `layout`: a layout's name in this deck (deck_read lists the slides' layouts)"
                .into(),
        )
    })?;
    let all = layouts(cx.pkg)?;
    let (layout, lname) = all
        .iter()
        .find(|(_, n)| n == want)
        .or_else(|| {
            all.iter()
                .find(|(_, n)| n.to_lowercase() == want.to_lowercase())
        })
        .cloned()
        .ok_or_else(|| {
            let mut names: Vec<String> = all
                .iter()
                .map(|(_, n)| timing::label(n))
                .take(LAYOUT_NAMES_MAX)
                .collect();
            if all.len() > LAYOUT_NAMES_MAX {
                names.push(format!("… {} more", all.len() - LAYOUT_NAMES_MAX));
            }
            Fail::Bad(format!(
                "the deck has no layout {}; its layouts: {}",
                timing::label(want),
                names.join(", ")
            ))
        })?;
    let w = where_arg(cx, a, "after", Some(Where::End))?;
    let lxml = cx.pkg.text(&layout)?.to_string();
    let phs: Vec<Ph> = placeholders(&layout, &lxml)?
        .into_iter()
        .filter(|p| !matches!(p.kind(), "dt" | "ftr" | "sldNum"))
        .collect();

    // Texts by placeholder index: `title`, `body`, then `texts`.
    let mut texts: BTreeMap<String, Paras> = BTreeMap::new();
    let mut put = |idx: String, paras: Paras, why: &str| -> Result<(), Fail> {
        if texts.insert(idx.clone(), paras).is_some() {
            return Err(Fail::Bad(format!(
                "{why}: placeholder {idx} is given text twice"
            )));
        }
        Ok(())
    };
    if !a["title"].is_null() {
        let ph = phs.iter().find(|p| p.is_title()).ok_or_else(|| {
            Fail::Bad(format!(
                "layout {} has no title placeholder: put the text in `texts`",
                timing::label(&lname)
            ))
        })?;
        put(
            ph.index().to_string(),
            paras_arg(&a["title"], "title")?,
            "title",
        )?;
    }
    if !a["body"].is_null() {
        let ph = phs
            .iter()
            .find(|p| matches!(p.kind(), "body" | "obj" | "subTitle"))
            .ok_or_else(|| {
                Fail::Bad(format!(
                    "layout {} has no body placeholder: put the text in `texts`",
                    timing::label(&lname)
                ))
            })?;
        put(
            ph.index().to_string(),
            paras_arg(&a["body"], "body")?,
            "body",
        )?;
    }
    match &a["texts"] {
        Value::Null => {}
        Value::Object(m) => {
            for (k, v) in m {
                let k = k.trim().to_string();
                let Some(ph) = phs.iter().find(|p| p.index() == k) else {
                    let have: Vec<String> = phs
                        .iter()
                        .filter(|p| p.has_text())
                        .map(|p| {
                            format!("{} ({})", timing::label(p.index()), timing::label(p.kind()))
                        })
                        .collect();
                    return Err(Fail::Bad(format!(
                        "texts: layout {} has no placeholder {}; its text placeholders: {}",
                        timing::label(&lname),
                        timing::label(&k),
                        have.join(", ")
                    )));
                };
                if !ph.has_text() {
                    return Err(Fail::Bad(format!(
                        "texts: placeholder {} is a {} placeholder, it holds no text",
                        timing::label(&k),
                        timing::label(ph.kind())
                    )));
                }
                put(k.clone(), paras_arg(v, "texts")?, "texts")?;
            }
        }
        _ => {
            return Err(Fail::Bad(
                "texts: give {\"<placeholder idx>\": text}".into(),
            ))
        }
    }
    let notes = match &a["notes"] {
        Value::Null => None,
        v => Some(paras_arg(v, "notes")?),
    };

    let lang = lang(cx.pkg);
    let mut sps = String::new();
    let mut made = Vec::new();
    let mut formats: Vec<(u32, Vec<(usize, Fmt)>)> = Vec::new();
    for (i, ph) in phs.iter().enumerate() {
        let id = i as u32 + 2;
        if let Some(f) = texts
            .get(ph.index())
            .map(Paras::fmts)
            .filter(|f| !f.is_empty())
        {
            formats.push((id, f));
        }
        let paras = texts.get(ph.index()).map(|t| t.xml(lang.as_deref()));
        sps.push_str(&ph_sp("p:", "a:", id, ph, false, paras.as_deref()));
        made.push((id, format!("{} {}", ph.base_name(false), id - 1)));
    }
    let cid = new_cid(cx);
    let xml = format!(
        "{DECL}<p:sld xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p=\"{NS_P}\"><p:cSld><p:spTree>{GRP_SP}{sps}</p:spTree>{}</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
        creation_ext("p:", cid)
    );
    let list = slide_list(cx.pkg)?;
    let after = follows(&list, w);
    let part = cx.pkg.free_name("ppt/slides/slide", ".xml");
    cx.pkg.add(&part, Bytes::Mem(xml.into_bytes()))?;
    add_rel(cx.pkg, &part, &rel_kind("slideLayout"), &layout)?;
    super::ensure_override(cx.pkg, &part, CT_SLIDE)?;
    let id = enlist(cx.pkg, &part, after)?;
    let at = slide_at(cx.pkg, id)?;
    let mut line = format!(
        "slide {id} added at position {}, layout {}",
        at.pos,
        timing::label(&lname)
    );
    if !made.is_empty() {
        line.push_str(&format!(": {}", shape_list(&made)));
    }
    if let Some(n) = notes.filter(|n| !n.is_empty()) {
        let d = notes::set(cx, &at, &n)?;
        line.push_str(&format!("; {}", d.what));
    }
    // The paragraphs' own formatting, on the placeholders just written.
    for (sid, which) in &formats {
        let r = super::ShapeRef {
            slide: id,
            id: *sid,
            name: None,
            cid: None,
        };
        super::shapes::format_apply(cx, &r, None, which, None)?;
        let picked: Vec<usize> = which.iter().map(|(i, _)| *i).collect();
        if let Some(w) = super::shapes::now_words(cx, &r, &picked) {
            line.push_str(&format!("; #{sid} {w}"));
        }
    }
    Ok(Done {
        line,
        made: Some(Made::Slide(id)),
        ..Done::default()
    })
}

/// A copy of slide `src` placed by `w`; `xml` the copy's text when it is
/// not the source's. The copy's id and what the answer should say.
fn duplicate(
    cx: &mut Cx,
    src: u32,
    w: Where,
    xml: Option<String>,
) -> Result<(u32, Vec<String>), Fail> {
    let (at, sxml) = cx.slide_xml(src)?;
    let plan = match copy::plan_slide(cx.pkg, &at.part) {
        Ok(p) => p,
        Err(Ok(what)) => {
            return Err(Fail::Bad(format!(
                "slide {src} holds {what}: duplicate it in PowerPoint"
            )))
        }
        Err(Err(e)) => return Err(Fail::Bad(e)),
    };
    for part in copy::copied(&plan) {
        cx.pkg.text(part).map_err(|_| {
            Fail::Bad(format!(
                "slide {src}: {} was not loaded, so it cannot be copied",
                timing::label(part)
            ))
        })?;
    }
    let data = chart_data(cx, src, &plan)?;
    let list = slide_list(cx.pkg)?;
    let after = follows(&list, w);
    let cid = new_cid(cx);
    let text = set_creation_id(&at.part, xml.as_deref().unwrap_or(&sxml), cid)?;
    let part = cx.pkg.free_name("ppt/slides/slide", ".xml");
    let remap = BTreeMap::from([(at.part.clone(), part.clone())]);
    copy::copy_part(cx.pkg, &at.part, &part, &plan, Some(text), &remap, &data)?;
    if copy_ct_missing(cx.pkg, &part)? {
        super::ensure_override(cx.pkg, &part, CT_SLIDE)?;
    }
    // The notes copy gets its own creation id too.
    if let Some(n) = notes::notes_of(cx.pkg, &part)? {
        let nx = cx.pkg.text(&n)?.to_string();
        if nx.contains("creationId") {
            let cid = new_cid(cx);
            let nx = set_creation_id(&n, &nx, cid)?;
            cx.pkg.set(&n, nx.into_bytes())?;
        }
    }
    let id = enlist(cx.pkg, &part, after)?;
    let mut said = Vec::new();
    let charts = plan
        .iter()
        .filter(|(_, p)| matches!(p, copy::Plan::Copy(t, _) if t.contains("/charts/")))
        .count();
    let books = copy::data(&plan).len();
    if charts > 0 {
        said.push(match (charts, books) {
            (1, 0) => "1 chart copied".into(),
            (1, _) => "1 chart copied with its own data workbook".into(),
            (n, 0) => format!("{n} charts copied"),
            (n, _) => format!("{n} charts copied with their own data workbooks"),
        });
    }
    if plan
        .iter()
        .any(|(_, p)| matches!(p, copy::Plan::Copy(t, _) if t.contains("notesSlide")))
    {
        said.push("notes copied".into());
    }
    if plan.iter().any(|(_, p)| *p == copy::Plan::Drop) {
        said.push("comments are not copied".into());
    }
    Ok((id, said))
}

/// One chart workbook a duplicate copies (the host reads it whole).
const WORKBOOK_MAX: u64 = 4 << 20;
/// Chart workbooks one call holds in memory: the host takes 16 MiB of
/// in-memory bytes per write, the XML beside them included.
const WORKBOOKS_MAX: u64 = 12 << 20;

fn mib(n: u64) -> String {
    format!("{:.1} MiB", n as f64 / f64::from(1u32 << 20))
}

/// The bytes of every workbook the copy's charts get their own of, read
/// before anything changes; refused when they are too large to send again
/// or cannot be read.
fn chart_data(
    cx: &Cx,
    src: u32,
    plan: &[(String, copy::Plan)],
) -> Result<BTreeMap<String, Vec<u8>>, Fail> {
    let names = copy::data(plan);
    let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    if names.is_empty() {
        return Ok(out);
    }
    let too_large = |n: u64| {
        Fail::Bad(format!(
            "slide {src}'s chart data is {}: duplicate it in PowerPoint",
            mib(n)
        ))
    };
    let mut sizes: BTreeMap<&str, u64> = BTreeMap::new();
    let mut total = 0u64;
    for name in &names {
        let size = match cx.pkg.bytes(name) {
            Some(b) => b.len() as u64,
            None if cx.pkg.has(name) => cx.pkg.listed.get(*name).map_or(0, |l| l.size),
            None => {
                return Err(Fail::Bad(format!(
                "slide {src}: a chart's data workbook {} is missing: duplicate it in PowerPoint",
                timing::label(name)
            )))
            }
        };
        if size > WORKBOOK_MAX {
            return Err(too_large(size));
        }
        sizes.insert(name, size);
        total += size;
    }
    if total > WORKBOOKS_MAX {
        return Err(too_large(total));
    }
    let held = cx.pkg.added_binary();
    if held + total > WORKBOOKS_MAX {
        return Err(Fail::Bad(format!(
            "slide {src}'s chart data is {} and this call already copies {} of chart data: duplicate it in another deck_edit call",
            mib(total),
            mib(held)
        )));
    }
    for (name, size) in sizes {
        let bytes = match cx.pkg.bytes(name) {
            Some(b) => b.to_vec(),
            None => cx.files.part(name, WORKBOOK_MAX).map_err(|e| {
                Fail::Bad(format!(
                    "slide {src}'s chart data could not be read ({}): try again, or duplicate it in PowerPoint",
                    timing::label(&e)
                ))
            })?,
        };
        if bytes.len() as u64 != size {
            return Err(Fail::Bad(format!(
                "slide {src}'s chart data could not be read whole: try again, or duplicate it in PowerPoint"
            )));
        }
        match content_type_of(cx.pkg, name)? {
            Some(_) => {}
            None if copy::has_default(cx.pkg, name)? => {}
            None => {
                return Err(Fail::Bad(format!(
                    "slide {src}: a chart's data workbook {} has no content type: duplicate it in PowerPoint",
                    timing::label(name)
                )))
            }
        }
        out.insert(name.to_string(), bytes);
    }
    Ok(out)
}

fn copy_ct_missing(pkg: &Pkg, part: &str) -> Result<bool, String> {
    Ok(content_type_of(pkg, part)?.is_none())
}

/// A slide's animation as the timeline reader sees it: its words, and why
/// its timing could not be read when it has one the reader skipped.
struct Anim {
    words: Option<String>,
    /// `timing::skipped_reason`'s words, when the slide has a `p:timing`
    /// (or is too large to tell) that the reader did not read.
    unread: Option<&'static str>,
}

fn anim_of(xml: &str) -> Anim {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return Anim {
            words: None,
            unread: Some(timing::skipped_reason("unreadable")),
        };
    };
    let tl = timing::parse_sized(doc.root_element(), xml.len());
    let unread = tl
        .skipped
        .filter(|code| *code == "part-too-large" || !timing_spans(doc.root_element()).is_empty())
        .map(timing::skipped_reason);
    Anim {
        words: animation_words(&tl),
        unread,
    }
}

/// The spans of the slide's own `p:timing`: the element, or the
/// `mc:AlternateContent` that holds one in a branch.
fn timing_spans(sld: Node) -> Vec<std::ops::Range<usize>> {
    let is_timing =
        |n: &Node| n.tag_name().name() == "timing" && n.tag_name().namespace() == Some(NS_P);
    sld.children()
        .filter(|c| c.is_element())
        .filter(|c| {
            is_timing(c)
                || (c.tag_name().name() == "AlternateContent"
                    && c.children()
                        .filter(|b| b.is_element())
                        .any(|b| b.children().any(|t| is_timing(&t))))
        })
        .map(|c| c.range())
        .collect()
}

/// The slide's XML without its `p:timing`, by a splice.
fn drop_timing(name: &str, xml: &str) -> Result<String, Fail> {
    let doc = parse(name, xml).map_err(Fail::Bad)?;
    let cuts = timing_spans(doc.root_element())
        .into_iter()
        .map(|r| Splice::new(r, ""))
        .collect();
    splice(xml, cuts).map_err(Fail::Bad)
}

/// A slide's animation and transition in words: `its animation (3 clicks)
/// and its fade transition`; None when it has neither.
fn animation_words(tl: &timing::Timeline) -> Option<String> {
    let anim = tl.is_animated().then(|| {
        let main = tl.steps.iter().any(|s| !s.is_empty());
        let shape = !tl.interactive.is_empty();
        let n = tl.clicks();
        match (main, n, shape) {
            (false, _, true) => "its animation (a shape on it plays it when clicked)".to_string(),
            (_, 0, false) => "its animation (no clicks: it plays by itself)".to_string(),
            (_, 0, true) => {
                "its animation (no clicks: it plays by itself, and a shape on it plays more when clicked)"
                    .to_string()
            }
            (_, 1, false) => "its animation (1 click)".to_string(),
            (_, 1, true) => {
                "its animation (1 click, and a shape on it plays more when clicked)".to_string()
            }
            (_, n, false) => format!("its animation ({n} clicks)"),
            (_, n, true) => {
                format!("its animation ({n} clicks, and a shape on it plays more when clicked)")
            }
        }
    });
    let trans = tl
        .transition
        .as_ref()
        .filter(|t| t.kind != "none")
        .map(|t| {
            let kind = t.element.as_deref().unwrap_or(&t.kind);
            format!("its {} transition", crate::read::plain_or_quoted(kind))
        });
    match (anim, trans) {
        (Some(a), Some(t)) => Some(format!("{a} and {t}")),
        (Some(a), None) => Some(a),
        (None, Some(t)) => Some(t),
        (None, None) => None,
    }
}

/// `duplicate_slide {slide, after?, keep_animation?}`.
pub fn duplicate_slide(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let src = cx.slide_arg(a, "slide")?;
    slide_at(cx.pkg, src)?;
    let keep = match &a["keep_animation"] {
        Value::Null => true,
        Value::Bool(b) => *b,
        _ => return Err(Fail::Bad("keep_animation: true or false".into())),
    };
    let w = where_arg(cx, a, "after", Some(Where::After(src)))?;
    let (at, sxml) = cx.slide_xml(src)?;
    let Anim {
        words: anim,
        unread,
    } = anim_of(&sxml);
    // Without animation: the copy's XML with no transition (the timeline
    // writer) and no `p:timing` at all (a splice: the timeline writer keeps
    // on-shape-click sequences, and a timing it could not read is gone too).
    let copy_xml = match (anim.is_some() || unread.is_some(), keep) {
        (true, false) => {
            let x = crate::timing_write::set_transition(&sxml, "none", None)?.xml;
            Some(drop_timing(&at.part, &x)?)
        }
        _ => None,
    };
    let (id, said) = duplicate(cx, src, w, copy_xml)?;
    let mut line = format!(
        "slide {id} added at position {}, a copy of slide {src}",
        position(cx.pkg, id)?
    );
    match (&anim, keep) {
        (Some(an), true) => line.push_str(&format!(
            " WITH {} (keep_animation: false makes a copy without them)",
            an
        )),
        (Some(an), false) => line.push_str(&format!(
            " without {} (keep_animation: false)",
            an.replace("its ", "the source's ")
        )),
        (None, _) => {}
    }
    match (unread, keep) {
        (Some(why), true) => line.push_str(&format!(
            "; the source's animation could not be read ({why}), so it was copied as it is (keep_animation: false makes a copy without it)"
        )),
        (Some(why), false) => line.push_str(&format!(
            "; the source's animation could not be read ({why}); the copy has none (keep_animation: false)"
        )),
        (None, _) => {}
    }
    if !said.is_empty() {
        line.push_str(&format!(" ({})", said.join(", ")));
    }
    Ok(Done {
        line,
        made: Some(Made::Slide(id)),
        timelines: if anim.is_some() && keep {
            vec![id]
        } else {
            Vec::new()
        },
        ..Done::default()
    })
}

/// `delete_slide {slide}`.
pub fn delete_slide(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let id = cx.slide_arg(a, "slide")?;
    let at = slide_at(cx.pkg, id)?;
    for other in slide_list(cx.pkg)?.iter().filter(|s| s.id != id) {
        let links = rels(cx.pkg, &other.part)?
            .iter()
            .any(|r| !r.external && r.short() == "slide" && rel_target(&other.part, r) == at.part);
        if links {
            return Err(Fail::Bad(format!(
                "slide {} links to slide {id} (a hyperlink or action jumps to it): remove that link first, or delete the slide in PowerPoint",
                other.id
            )));
        }
    }
    let notes = notes::notes_of(cx.pkg, &at.part)?.filter(|n| {
        rels(cx.pkg, n).is_ok_and(|rs| {
            rs.iter()
                .any(|r| r.short() == "slide" && !r.external && rel_target(n, r) == at.part)
        })
    });
    let xml = cx.pkg.text(PRES)?.to_string();
    let shows = pres::custom_shows_with(&xml, &at.rid)?;
    let (xml, _) = pres::remove_slide(&xml, id)?;
    let xml = pres::section_remove(&xml, id)?;
    let xml = pres::custom_shows_remove(&xml, &at.rid)?;
    cx.pkg.set(PRES, xml.into_bytes())?;
    drop_rel(cx.pkg, PRES, &at.rid)?;
    for part in std::iter::once(at.part.clone()).chain(notes.clone()) {
        cx.pkg.remove(&part)?;
        let r = crate::pptx::rels_name(&part);
        if cx.pkg.has(&r) {
            cx.pkg.remove(&r)?;
        }
        drop_override(cx.pkg, &part)?;
    }
    let mut line = format!("slide {id} deleted (it was at position {})", at.pos);
    if notes.is_some() {
        line.push_str(", with its notes");
    }
    if shows > 0 {
        line.push_str(&format!(
            "; {shows} custom show{} no longer list{} it",
            if shows == 1 { "" } else { "s" },
            if shows == 1 { "s" } else { "" }
        ));
    }
    Ok(Done::line(line))
}

/// `move_slide {slide, after}`.
pub fn move_slide(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let id = cx.slide_arg(a, "slide")?;
    let at = slide_at(cx.pkg, id)?;
    let w = where_arg(cx, a, "after", None)?;
    if w == Where::After(id) {
        return Err(Fail::Bad(format!(
            "slide {id} cannot follow itself: give another slide, \"start\" or \"end\""
        )));
    }
    let rest: Vec<SlideAt> = slide_list(cx.pkg)?
        .into_iter()
        .filter(|s| s.id != id)
        .collect();
    let after = follows(&rest, w);
    let before = at
        .pos
        .checked_sub(2)
        .and_then(|i| slide_list(cx.pkg).ok().and_then(|l| l.get(i).map(|s| s.id)));
    if after == before {
        return Ok(Done::line(format!(
            "slide {id} stays at position {}",
            at.pos
        )));
    }
    let xml = cx.pkg.text(PRES)?.to_string();
    let (xml, elem) = pres::remove_slide(&xml, id)?;
    let xml = pres::insert_slide(&xml, &elem, after)?;
    let xml = pres::section_remove(&xml, id)?;
    let xml = pres::section_insert(&xml, id, after)?;
    cx.pkg.set(PRES, xml.into_bytes())?;
    Ok(Done::line(format!(
        "slide {id} moved from position {} to position {}",
        at.pos,
        position(cx.pkg, id)?
    )))
}

/// `hide_slide {slide, hidden?}`.
pub fn hide_slide(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let id = cx.slide_arg(a, "slide")?;
    let hide = match &a["hidden"] {
        Value::Null => true,
        Value::Bool(b) => *b,
        _ => return Err(Fail::Bad("hidden: give true or false".into())),
    };
    let (at, xml) = cx.slide_xml(id)?;
    let s = {
        let doc = parse(&at.part, &xml)?;
        let root = doc.root_element();
        let now = matches!(root.attribute("show"), Some("0" | "false"));
        if now == hide {
            return Ok(Done::line(format!(
                "slide {id} is already {}",
                if hide { "hidden" } else { "shown" }
            )));
        }
        if hide {
            Some(set_attr(&xml, root, "show", "0"))
        } else {
            drop_attr(&xml, root, "show")
        }
    };
    let new = splice(&xml, s.into_iter().collect())?;
    cx.pkg.set(&at.part, new.into_bytes())?;
    Ok(Done::line(format!(
        "slide {id} {}",
        if hide {
            "hidden (it stays in the deck, the show skips it)"
        } else {
            "shown again"
        }
    )))
}

/// `set_notes {slide, text}`.
pub fn set_notes(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let id = cx.slide_arg(a, "slide")?;
    let at = slide_at(cx.pkg, id)?;
    if a["text"].is_null() {
        return Err(Fail::Bad(
            "give `text`: the notes (\"\" clears them)".into(),
        ));
    }
    let paras = paras_arg(&a["text"], "text")?;
    let d = notes::set(cx, &at, &paras)?;
    Ok(Done::line(format!("slide {id}: {}", d.what)))
}

/// One line added at the end of a slide's notes, as its own paragraph,
/// unless the notes already hold it (false then). The notes that are there
/// are not rewritten.
pub fn append_notes_line(cx: &mut Cx, slide: u32, line: &str) -> Result<bool, Fail> {
    let at = slide_at(cx.pkg, slide)?;
    let line = line.replace(['\n', '\r'], " ");
    let paras = paras_arg(&Value::String(line.clone()), "text")?;
    notes::append(cx, &at, &paras, &line)
}

/// A shape id in `pair`: `5`, `"5"`, `"#5"` or `"257/5"` (that slide).
pub(crate) fn pair_id(v: &Value, slide: u32) -> Result<u32, Fail> {
    let bad = || {
        Fail::Bad(format!(
            "pair: list shape ids of slide {slide}, like [2, \"#5\"]"
        ))
    };
    if let Some(n) = v.as_u64() {
        return u32::try_from(n).map_err(|_| bad());
    }
    let s = v.as_str().ok_or_else(bad)?.trim();
    let s = match s.split_once('/') {
        Some((sl, sh)) => {
            if sl.trim().strip_prefix("id:").unwrap_or(sl.trim()) != slide.to_string() {
                return Err(Fail::Bad(format!(
                    "pair: {} is not a shape of slide {slide}",
                    timing::label(s)
                )));
            }
            sh
        }
        None => s,
    };
    s.trim().trim_start_matches('#').parse().map_err(|_| bad())
}

/// `morph_from {slide, pair?, duration?, after?}`.
pub fn morph_from(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let src = cx.slide_arg(a, "slide")?;
    let (at, sxml) = cx.slide_xml(src)?;
    let w = where_arg(cx, a, "after", Some(Where::After(src)))?;
    let ms = match &a["duration"] {
        Value::Null => 2_000,
        v => v
            .as_f64()
            .filter(|f| f.is_finite())
            .map(|f| (f * 1000.0).round() as i64)
            .filter(|ms| (MORPH_MS.0..=MORPH_MS.1).contains(ms))
            .ok_or_else(|| Fail::Bad("duration: seconds, from 0.01 to 59".into()))?,
    };
    let listed: Vec<u32> = match &a["pair"] {
        Value::Null => Vec::new(),
        Value::Array(l) if l.len() <= PAIRS_MAX => l
            .iter()
            .map(|v| pair_id(v, src))
            .collect::<Result<_, _>>()?,
        Value::Array(_) => return Err(Fail::Bad(format!("pair: at most {PAIRS_MAX} shapes"))),
        _ => {
            return Err(Fail::Bad(
                "pair: a list of shape ids on the slide, like [2, 5]".into(),
            ))
        }
    };
    let all = shapes_at(&at.part, &sxml)?;
    let top: Vec<&super::ShapeAt> = all.iter().filter(|s| s.group.is_none()).collect();
    for id in &listed {
        let Some(s) = all.iter().find(|s| s.id == *id) else {
            return Err(Fail::Gone(format!("slide {src} has no shape #{id}")));
        };
        if let Some(g) = s.group {
            return Err(Fail::Bad(format!(
                "slide {src} #{id} is inside group #{g}: Morph pairs top-level shapes, pair the group"
            )));
        }
        if top.iter().filter(|s| s.id == *id).count() > 1 {
            return Err(Fail::Bad(format!(
                "slide {src}: two shapes have id #{id}; let PowerPoint repair the ids by saving the deck there"
            )));
        }
    }
    // Names Morph cannot tell apart, and the shapes asked for.
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &top {
        *count.entry(s.name.as_str()).or_default() += 1;
    }
    let mut taken: Vec<String> = top.iter().map(|s| s.name.clone()).collect();
    let mut renames: Vec<(usize, String)> = Vec::new();
    for (i, s) in top.iter().enumerate() {
        let shared = count.get(s.name.as_str()).copied().unwrap_or(0) > 1;
        if !shared && !listed.contains(&s.id) {
            continue;
        }
        if !shared && s.name.starts_with("!!") {
            continue;
        }
        let base = s.name.strip_prefix("!!").unwrap_or(&s.name).trim();
        let mut name = match (shared, base.is_empty()) {
            (_, true) => format!("!!#{}", s.id),
            (true, false) => format!("!!{base} #{}", s.id),
            (false, false) => format!("!!{base}"),
        };
        let mut n = 1;
        while taken.contains(&name) {
            n += 1;
            if n > 50 {
                return Err(Fail::Bad(format!(
                    "slide {src} #{}: no free name to pair it by",
                    s.id
                )));
            }
            name = format!("!!{base} #{}.{n}", s.id);
        }
        taken[i] = name.clone();
        renames.push((i, name));
    }
    let renamed = rename_shapes(&at.part, &sxml, &top, &renames)?;
    let text = format!("morph by-object {}s", timing::secs(ms));
    let wrote = crate::timing_write::set_transition(&renamed, &text, None)?;
    if renamed != sxml {
        cx.pkg.set(&at.part, renamed.into_bytes())?;
    }
    let (id, said) = duplicate(cx, src, w, Some(wrote.xml))?;
    let pairs: Vec<(u32, String)> = renames
        .iter()
        .map(|(i, n)| (top[*i].id, n.clone()))
        .collect();
    let mut line = format!(
        "slide {id} added at position {}, a Morph copy of slide {src} ({text})",
        position(cx.pkg, id)?
    );
    if pairs.is_empty() {
        line.push_str(": shapes pair while their words and pictures stay the same; a shape you will reword or give another picture needs to be in pair (a !! name)");
    } else {
        line.push_str(&format!(
            ": renamed on both slides to pair {}",
            shape_list(&pairs)
        ));
    }
    if !said.is_empty() {
        line.push_str(&format!(" ({})", said.join(", ")));
    }
    Ok(Done {
        line,
        made: Some(Made::Slide(id)),
        notes: wrote.notes,
        timelines: vec![id],
    })
}

/// The shapes' `cNvPr@name`s set (`renames`: index into `top`, new name).
fn rename_shapes(
    part: &str,
    xml: &str,
    top: &[&super::ShapeAt],
    renames: &[(usize, String)],
) -> Result<String, String> {
    if renames.is_empty() {
        return Ok(xml.to_string());
    }
    let doc = parse(part, xml)?;
    let mut cuts = Vec::new();
    for (i, name) in renames {
        let Some(s) = top.get(*i) else { continue };
        let node = doc
            .descendants()
            .find(|n| n.is_element() && n.range() == s.range)
            .ok_or_else(|| format!("slide shape #{} moved", s.id))?;
        let c = cnvpr(node).ok_or_else(|| format!("shape #{} has no p:cNvPr", s.id))?;
        cuts.push(set_attr(xml, c, "name", name));
    }
    splice(xml, cuts)
}

fn cnvpr<'a, 'i>(shape: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    shape
        .children()
        .find(|c| c.is_element() && c.tag_name().name().starts_with("nv"))?
        .children()
        .find(|c| c.has_tag_name((NS_P, "cNvPr")))
}

#[cfg(test)]
mod tests;
