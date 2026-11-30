//! `set_text`: a shape's (or a table cell's) paragraphs replaced, their
//! paragraph properties and first run's formatting kept.

use std::ops::Range;

use chimaera_plugin_api::serde_json::Value;
use roxmltree::Node;

use super::format::{self, Fmt};
use super::{
    content_end, drop_attr, drop_unused_rels, kid, kids, node_at, ns_prefix, parse, prefix,
    set_attr, splice, start_tag, store, target, what, who, Cx, Done, Fail, Splice, NS_A, NS_P,
};
use crate::edit::TEXT_MAX;
use crate::read;
use crate::timing;

/// Paragraphs one text may have.
pub(crate) const PARAS_MAX: usize = 1_000;
/// The most paragraphs a text edited here has: no paragraph number is
/// past it (and none wraps on a 32-bit target).
pub(crate) const PARA_NUM_MAX: usize = PARAS_MAX * 10;
/// `para: "end"` until the shape's paragraphs are counted.
const PARA_END: usize = usize::MAX;
/// The deepest list level (`a:pPr@lvl` is 0 to 8).
pub(crate) const LEVEL_MAX: u64 = 8;

/// A paragraph to write: its text and, when given, its list level (0 is
/// the first level, as `a:pPr@lvl` counts).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NewPara {
    pub text: String,
    pub level: Option<u32>,
    /// The paragraph's own formatting (`bullets`, `align`, `bold`, …;
    /// its level is `level`).
    pub fmt: Fmt,
}

/// A text argument: a string (`\n` separates paragraphs) or a list of
/// paragraphs, each a string or `{"text", "level"}`.
pub(crate) fn paras_arg(a: &Value, key: &str) -> Result<Vec<NewPara>, Fail> {
    let mut out = Vec::new();
    let mut bytes = 0usize;
    let mut push =
        |text: &str, level: Option<u32>, fmt: &Fmt, out: &mut Vec<NewPara>| -> Result<(), Fail> {
            bytes += text.len();
            if bytes > TEXT_MAX {
                return Err(Fail::Bad(format!(
                    "{key}: over {} KiB of text",
                    TEXT_MAX >> 10
                )));
            }
            for line in text.split('\n') {
                if out.len() >= PARAS_MAX {
                    return Err(Fail::Bad(format!("{key}: over {PARAS_MAX} paragraphs")));
                }
                out.push(NewPara {
                    text: line.strip_suffix('\r').unwrap_or(line).to_string(),
                    level,
                    fmt: fmt.clone(),
                });
            }
            Ok(())
        };
    match &a[key] {
        Value::String(s) => push(s, None, &Fmt::default(), &mut out)?,
        Value::Array(list) => {
            if list.is_empty() {
                return Err(Fail::Bad(format!(
                    "{key}: give at least one paragraph (\"\" empties the text)"
                )));
            }
            if list.len() > PARAS_MAX {
                return Err(Fail::Bad(format!("{key}: over {PARAS_MAX} paragraphs")));
            }
            for p in list {
                match p {
                    Value::String(s) => push(s, None, &Fmt::default(), &mut out)?,
                    Value::Object(_) => {
                        let text = p["text"].as_str().ok_or_else(|| {
                            Fail::Bad(format!(
                                "{key}: a paragraph is a string or {{\"text\": \"…\", \"level\": 1}}"
                            ))
                        })?;
                        let level = match &p["level"] {
                            Value::Null => None,
                            v => Some(v.as_u64().filter(|l| *l <= LEVEL_MAX).ok_or_else(|| {
                                Fail::Bad(format!("{key}: level is 0 (first level) to {LEVEL_MAX}"))
                            })? as u32),
                        };
                        let mut fmt = Fmt::of(p, key)?;
                        fmt.level = None;
                        push(text, level, &fmt, &mut out)?;
                    }
                    _ => {
                        return Err(Fail::Bad(format!(
                            "{key}: a paragraph is a string or {{\"text\": \"…\", \"level\": 1}}"
                        )))
                    }
                }
            }
        }
        _ => {
            return Err(Fail::Bad(format!(
                "give `{key}`: text (\\n between paragraphs) or a list of paragraphs"
            )))
        }
    }
    Ok(out)
}

/// A paragraph as it is in the slide.
struct OldPara {
    range: Range<usize>,
    /// Its start tag, unless it is self-closing.
    open: Option<String>,
    /// The run properties a new run takes: the first run's `a:rPr`, else
    /// the `a:endParaRPr`'s turned into one.
    rpr: Option<String>,
    end_para: Option<Range<usize>>,
    /// `rpr` and the `a:endParaRPr` without a hyperlink: what a NEW
    /// paragraph written from this one takes (its look, never its link).
    rpr_plain: Option<String>,
    end_plain: Option<String>,
    fields: Vec<String>,
    breaks: usize,
    text: String,
}

fn rename_el(el: &str, from: &str, to: &str, pre: &str) -> String {
    let open_from = format!("<{pre}{from}");
    let close_from = format!("</{pre}{from}>");
    let mut s = match el.strip_prefix(&open_from) {
        Some(rest) => format!("<{pre}{to}{rest}"),
        None => return el.to_string(),
    };
    if let Some(head) = s.strip_suffix(&close_from) {
        s = format!("{head}</{pre}{to}>");
    }
    s
}

fn old_para(xml: &str, p: Node) -> OldPara {
    let a = prefix(p, NS_A);
    let tag = start_tag(xml, p);
    let open = xml
        .get(tag.clone())
        .filter(|t| !t.ends_with("/>"))
        .map(str::to_string);
    let end = kid(p, NS_A, "endParaRPr");
    let first = p
        .children()
        .filter(|c| c.has_tag_name((NS_A, "r")) || c.has_tag_name((NS_A, "fld")))
        .find_map(|r| kid(r, NS_A, "rPr"));
    let first_rpr = first.and_then(|r| xml.get(r.range())).map(str::to_string);
    let rpr = first_rpr.or_else(|| {
        end.and_then(|e| xml.get(e.range()))
            .map(|e| rename_el(e, "endParaRPr", "rPr", &a))
    });
    let end_plain = end.and_then(|e| without_links(xml, e));
    let rpr_plain = match first {
        Some(r) => without_links(xml, r),
        None => end_plain
            .as_deref()
            .map(|e| rename_el(e, "endParaRPr", "rPr", &a)),
    };
    let mut text = String::new();
    let mut fields = Vec::new();
    let mut breaks = 0;
    for c in p.children().filter(|c| c.is_element()) {
        match c.tag_name().name() {
            "r" | "fld" => {
                if c.tag_name().name() == "fld" {
                    fields.push(c.attribute("type").unwrap_or("field").to_string());
                }
                if let Some(t) = kid(c, NS_A, "t").and_then(|t| t.text()) {
                    text.push_str(t);
                }
            }
            "br" => {
                breaks += 1;
                text.push('\n');
            }
            _ => {}
        }
    }
    OldPara {
        range: p.range(),
        open,
        rpr,
        end_para: end.map(|e| e.range()),
        rpr_plain,
        end_plain,
        fields,
        breaks,
        text,
    }
}

/// Run properties `el` (`a:rPr`, `a:endParaRPr`) as written, without their
/// `a:hlinkClick` and `a:hlinkMouseOver`.
fn without_links(xml: &str, el: Node) -> Option<String> {
    let r = el.range();
    let whole = xml.get(r.clone())?;
    let cuts: Vec<Splice> = el
        .children()
        .filter(|c| {
            c.has_tag_name((NS_A, "hlinkClick")) || c.has_tag_name((NS_A, "hlinkMouseOver"))
        })
        .map(|c| {
            let at = c.range();
            Splice::new(
                at.start.saturating_sub(r.start)..at.end.saturating_sub(r.start),
                "",
            )
        })
        .collect();
    if cuts.is_empty() {
        return Some(whole.to_string());
    }
    splice(whole, cuts).ok()
}

/// `old`'s `a:pPr` with the level set (0 drops `lvl`).
fn ppr_with(xml: &str, p: Node, a: &str, level: Option<u32>) -> String {
    let ppr = kid(p, NS_A, "pPr");
    let Some(level) = level else {
        return ppr
            .and_then(|n| xml.get(n.range()))
            .unwrap_or("")
            .to_string();
    };
    match ppr {
        None if level == 0 => String::new(),
        None => format!("<{a}pPr lvl=\"{level}\"/>"),
        Some(n) => {
            let r = n.range();
            let edit = if level == 0 {
                drop_attr(xml, n, "lvl")
            } else {
                Some(set_attr(xml, n, "lvl", &level.to_string()))
            };
            let whole = xml.get(r.clone()).unwrap_or("");
            match edit {
                Some(s) if s.at.start >= r.start && s.at.end <= r.end => splice(
                    whole,
                    vec![Splice::new(
                        s.at.start - r.start..s.at.end - r.start,
                        s.with,
                    )],
                )
                .unwrap_or_else(|_| whole.to_string()),
                _ => whole.to_string(),
            }
        }
    }
}

/// A paragraph written from its model paragraph: its start tag, `a:pPr`
/// (level set when given), one run with the model's run properties, its
/// `a:endParaRPr`. `fresh`: a new paragraph, not the model replaced: it
/// takes the model's look without its hyperlink.
fn para_xml(
    xml: &str,
    model: Option<(&OldPara, Node)>,
    a: &str,
    new: &NewPara,
    fresh: bool,
) -> String {
    let open = model
        .and_then(|(m, _)| m.open.clone())
        .unwrap_or_else(|| format!("<{a}p>"));
    let ppr = match model {
        Some((_, n)) => ppr_with(xml, n, a, new.level),
        None => match new.level {
            Some(l) if l > 0 => format!("<{a}pPr lvl=\"{l}\"/>"),
            _ => String::new(),
        },
    };
    let rpr = model
        .and_then(|(m, _)| {
            if fresh {
                m.rpr_plain.clone()
            } else {
                m.rpr.clone()
            }
        })
        .unwrap_or_default();
    let end = model.and_then(|(m, _)| {
        if fresh {
            m.end_plain.clone()
        } else {
            m.end_para
                .clone()
                .and_then(|r| xml.get(r))
                .map(str::to_string)
        }
    });
    let mut s = open;
    s.push_str(&ppr);
    if new.text.is_empty() {
        // An empty paragraph keeps its size in an `a:endParaRPr`.
        match (&end, rpr.is_empty()) {
            (Some(e), _) => s.push_str(e),
            (None, false) => s.push_str(&rename_el(&rpr, "rPr", "endParaRPr", a)),
            (None, true) => {}
        }
    } else {
        s.push_str(&format!(
            "<{a}r>{rpr}<{a}t>{}</{a}t></{a}r>",
            crate::edit::esc(&new.text)
        ));
        if let Some(e) = &end {
            s.push_str(e);
        }
    }
    s.push_str(&format!("</{a}p>"));
    s
}

/// Where the text goes: the text body (or where one goes), and what to
/// say it is.
enum Body<'a, 'i> {
    Has(Node<'a, 'i>),
    /// No text body: one is inserted here, with this `a:bodyPr`.
    Missing {
        at: usize,
        body_pr: &'static str,
        p_el: bool,
    },
}

/// `set_text {shape, text, para?, insert?, from?, cell?}` and `format_text`'s
/// properties: those at the top are each written paragraph's, under the
/// paragraph object's own (as `add_text`'s are).
pub fn set_text(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let mut paras = paras_arg(a, "text")?;
    let wide = Fmt::of(a, "set_text")?;
    if !wide.is_empty() {
        // A level is written with the paragraph (`para_xml`), as a
        // paragraph object's is.
        let rest = Fmt {
            level: None,
            ..wide.clone()
        };
        for p in &mut paras {
            p.level = p.level.or(wide.level);
            p.fmt = p.fmt.or(&rest);
        }
    }
    // "end": after the last paragraph, however many there are when the edit
    // is applied (an edit queued while PowerPoint has the deck open is
    // applied later, on top of what was queued before it).
    let at_end = a["para"].as_str().is_some_and(|s| s.trim() == "end");
    let para = match &a["para"] {
        Value::Null => None,
        _ if at_end => Some(PARA_END),
        v => Some(
            v.as_u64()
                .filter(|n| *n >= 1)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n <= PARA_NUM_MAX)
                .ok_or_else(|| {
                    Fail::Bad(format!(
                        "para: give a paragraph number, from 1 (at most {PARA_NUM_MAX}), or \"end\" with insert to append"
                    ))
                })?,
        ),
    };
    let insert = match &a["insert"] {
        Value::Null => false,
        Value::Bool(b) => *b,
        _ => return Err(Fail::Bad("insert: true or false".into())),
    };
    if insert && para.is_none() {
        return Err(Fail::Bad(
            "insert: give `para`, the paragraph the new ones go before (its count + 1, or \"end\", appends after the last)".into(),
        ));
    }
    if at_end && !insert {
        return Err(Fail::Bad(
            "para: \"end\" appends new paragraphs: add \"insert\": true".into(),
        ));
    }
    if para.is_some() && !insert && paras.len() != 1 {
        return Err(Fail::Bad(
            "with `para`, give one paragraph of text (no \\n); to add paragraphs there, add \"insert\": true".into(),
        ));
    }
    let from = match &a["from"] {
        Value::Null => None,
        _ => Some(crate::edit::text_arg(a, "from")?),
    };
    let cell = format::cell_arg(a)?;
    let t = target(cx, a)?;
    let s = &t.s;
    let xml = &t.xml;
    let me = who(t.r.slide, s);
    let doc = parse(&t.slide.part, xml)?;
    let node = node_at(&doc, &s.range).ok_or_else(|| Fail::Bad("the shape moved".into()))?;
    let kind = what(&doc, s);
    let p_pre = prefix(node, NS_P);
    let (a_pre, a_decl) = ns_prefix(node, NS_A, "a");
    // The text body to change.
    let body = match (s.elem.as_str(), cell) {
        ("sp", None) => match kid(node, NS_P, "txBody") {
            Some(b) => Body::Has(b),
            None => {
                // Before `p:extLst`, else last.
                let at = match kid(node, NS_P, "extLst") {
                    Some(e) => e.range().start,
                    None => content_end(xml, node)
                        .ok_or_else(|| Fail::Bad(format!("{me} is empty-tagged")))?,
                };
                let body_pr = if s.ph.is_some() {
                    "<a:bodyPr/>"
                } else {
                    "<a:bodyPr rtlCol=\"0\" anchor=\"ctr\"/>"
                };
                Body::Missing {
                    at,
                    body_pr,
                    p_el: true,
                }
            }
        },
        ("graphicFrame", Some((r, c))) if kind == "a table" => {
            let tbl = kid(node, NS_A, "graphic")
                .and_then(|g| kid(g, NS_A, "graphicData"))
                .and_then(|d| kid(d, NS_A, "tbl"))
                .ok_or_else(|| Fail::Bad(format!("{me}: its table is not readable")))?;
            let rows: Vec<Node> = kids(tbl, NS_A, "tr").collect();
            let cols = rows.first().map_or(0, |r| kids(*r, NS_A, "tc").count());
            let tc = rows
                .get(r - 1)
                .and_then(|row| kids(*row, NS_A, "tc").nth(c - 1))
                .ok_or_else(|| {
                    Fail::Gone(format!(
                        "{me}: the table has {} rows and {cols} columns, no cell {r},{c}",
                        rows.len()
                    ))
                })?;
            let merged = |k: &str| matches!(tc.attribute(k), Some("1" | "true"));
            if merged("hMerge") || merged("vMerge") {
                return Err(Fail::Bad(format!(
                    "{me}: cell {r},{c} is covered by a merged cell: set the text of the merged cell (its first cell)"
                )));
            }
            match kid(tc, NS_A, "txBody") {
                Some(b) => Body::Has(b),
                None => {
                    let tag = start_tag(xml, tc);
                    if xml.get(tag.clone()).is_some_and(|t| t.ends_with("/>")) {
                        return Err(Fail::Bad(format!(
                            "{me}: cell {r},{c} is written empty-tagged; type in it once in PowerPoint"
                        )));
                    }
                    Body::Missing {
                        at: tag.end,
                        body_pr: "<a:bodyPr/>",
                        p_el: false,
                    }
                }
            }
        }
        (_, Some(_)) => {
            return Err(Fail::Bad(format!(
                "{me} is {kind}, not a table: `cell` is for a table's cells"
            )))
        }
        ("graphicFrame", None) if kind == "a table" => {
            return Err(Fail::Bad(format!(
                "{me} is a table: give `cell`: [row, column] (from 1)"
            )))
        }
        ("graphicFrame", None) if kind == "a chart" => {
            return Err(Fail::Bad(format!(
                "{me} is a chart: its text comes from its data; change it in PowerPoint"
            )))
        }
        ("grpSp", None) => {
            let inner: Vec<String> = super::shapes_at(&t.slide.part, xml)?
                .iter()
                .filter(|x| x.group == Some(s.id))
                .take(8)
                .map(|x| format!("#{}", x.id))
                .collect();
            return Err(Fail::Bad(format!(
                "{me} is a group: set the text of a shape in it ({})",
                inner.join(", ")
            )));
        }
        _ => {
            return Err(Fail::Bad(format!(
                "{me} is {kind}: it holds no text this tool sets"
            )))
        }
    };
    let what_set = match cell {
        Some((r, c)) => format!("cell {r},{c}"),
        None => String::new(),
    };
    let olds: Vec<(OldPara, Node)> = match &body {
        Body::Has(b) => kids(*b, NS_A, "p").map(|p| (old_para(xml, p), p)).collect(),
        Body::Missing { .. } => Vec::new(),
    };
    if olds.len() > PARA_NUM_MAX {
        return Err(Fail::Bad(format!("{me}: too many paragraphs to edit here")));
    }
    let para = if at_end { Some(olds.len() + 1) } else { para };
    // `para` one past the last, one paragraph: an append, as with insert.
    let insert = insert || para.is_some_and(|n| n == olds.len() + 1 && !olds.is_empty());
    if let (true, Some(n)) = (insert, para) {
        if n > olds.len() + 1 {
            return Err(Fail::Gone(format!(
                "{me} has {} paragraph{}: insert at ¶1 to ¶{} (¶{}, or \"para\": \"end\", appends after the last)",
                olds.len(),
                if olds.len() == 1 { "" } else { "s" },
                olds.len() + 1,
                olds.len() + 1
            )));
        }
    }
    // `from`: the text the agent read, whitespace at the ends aside.
    let now: String = match para {
        // An insert's `from` is the paragraph it goes before, or after
        // when it appends.
        Some(n) if insert => olds
            .get(n - 1)
            .or(olds.last())
            .map(|(o, _)| o.text.clone())
            .unwrap_or_default(),
        Some(n) => olds
            .get(n - 1)
            .map(|(o, _)| o.text.clone())
            .ok_or_else(|| {
                Fail::Gone(format!(
                    "{me} has {} paragraph{}, no ¶{n}",
                    olds.len(),
                    if olds.len() == 1 { "" } else { "s" }
                ))
            })?,
        None => olds
            .iter()
            .map(|(o, _)| o.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    };
    if let Some(f) = from {
        let norm = |s: &str| s.replace("\r\n", "\n").trim().to_string();
        if norm(f) != norm(&now) {
            return Err(Fail::Gone(format!(
                "{me}{}: the text there now is {}, not what `from` says",
                if what_set.is_empty() {
                    String::new()
                } else {
                    format!(" {what_set}")
                },
                timing::label(&read::excerpt(&now, crate::edit::QUOTE_MAX))
            )));
        }
    }
    // A text body that is one empty paragraph (an empty placeholder) is
    // empty: what is inserted or appended there replaces that paragraph
    // instead of leaving it empty beside the new text.
    let fill = insert
        && olds.len() == 1
        && olds
            .first()
            .is_some_and(|(o, _)| o.text.is_empty() && o.fields.is_empty());
    let old_count = if fill { 0 } else { olds.len() };
    let at_para = para.map(|n| if fill { 1 } else { n });
    let mut splices = Vec::new();
    let mut replaced: Vec<&OldPara> = Vec::new();
    match (&body, para) {
        (Body::Has(_), Some(_)) if fill => {
            if let Some((o, pn)) = olds.first() {
                let ps: String = paras
                    .iter()
                    .map(|p| para_xml(xml, Some((o, *pn)), &a_pre, p, true))
                    .collect();
                splices.push(Splice::new(o.range.clone(), ps));
                replaced.push(o);
            }
        }
        (Body::Has(b), Some(n)) if insert => {
            // Each new paragraph is written from the one it follows (the
            // first one when it goes first); the others stay byte for byte.
            let model = if n >= 2 {
                olds.get(n - 2)
            } else {
                olds.first()
            }
            .map(|(o, p)| (o, *p));
            let at = match olds.get(n - 1) {
                Some((o, _)) => o.range.start,
                None => match olds.last() {
                    Some((o, _)) => o.range.end,
                    None => content_end(xml, *b)
                        .ok_or_else(|| Fail::Bad(format!("{me}: its text body is empty-tagged")))?,
                },
            };
            let ps: String = paras
                .iter()
                .map(|p| para_xml(xml, model, &a_pre, p, true))
                .collect();
            splices.push(Splice::insert(at, ps));
        }
        (Body::Has(_), Some(n)) => {
            let (o, pn) = olds
                .get(n - 1)
                .ok_or_else(|| Fail::Gone(format!("{me}: no ¶{n}")))?;
            let new = paras
                .first()
                .ok_or_else(|| Fail::Bad("give one paragraph".into()))?;
            splices.push(Splice::new(
                o.range.clone(),
                para_xml(xml, Some((o, *pn)), &a_pre, new, false),
            ));
            replaced.push(o);
        }
        (Body::Has(b), None) => {
            for (i, new) in paras.iter().enumerate() {
                match olds.get(i) {
                    Some((o, pn)) => {
                        splices.push(Splice::new(
                            o.range.clone(),
                            para_xml(xml, Some((o, *pn)), &a_pre, new, false),
                        ));
                    }
                    None => {
                        let last = olds.last().map(|(o, n)| (o, *n));
                        let at = match last {
                            Some((o, _)) => o.range.end,
                            None => content_end(xml, *b).ok_or_else(|| {
                                Fail::Bad(format!("{me}: its text body is empty-tagged"))
                            })?,
                        };
                        splices.push(Splice::insert(at, para_xml(xml, last, &a_pre, new, true)));
                    }
                }
            }
            for (o, _) in olds.iter().skip(paras.len()) {
                splices.push(Splice::new(o.range.clone(), ""));
            }
            replaced.extend(olds.iter().map(|(o, _)| o));
        }
        (Body::Missing { .. }, Some(n)) => {
            return Err(Fail::Gone(format!("{me} has no text, no ¶{n}")));
        }
        (Body::Missing { at, body_pr, p_el }, None) => {
            let ps: String = paras
                .iter()
                .map(|p| para_xml(xml, None, &a_pre, p, true))
                .collect();
            let body_pr = body_pr.replace("a:", &a_pre);
            let lst = format!("<{a_pre}lstStyle/>");
            let el = if *p_el {
                format!("<{p_pre}txBody{a_decl}>{body_pr}{lst}{ps}</{p_pre}txBody>")
            } else {
                format!("<{a_pre}txBody>{body_pr}{lst}{ps}</{a_pre}txBody>")
            };
            splices.push(Splice::insert(*at, el));
        }
    }
    let new_xml = splice(xml, splices)?;
    // What the agent should know.
    let mut notes = Vec::new();
    let fields: Vec<&str> = replaced
        .iter()
        .flat_map(|o| o.fields.iter().map(String::as_str))
        .collect();
    let breaks: usize = replaced.iter().map(|o| o.breaks).sum();
    if !fields.is_empty() {
        let mut kinds: Vec<&str> = fields.clone();
        kinds.sort_unstable();
        kinds.dedup();
        let kinds: Vec<String> = kinds.iter().take(4).map(|k| timing::label(k)).collect();
        notes.push(format!(
            "{} field{} ({}) replaced by plain text",
            fields.len(),
            if fields.len() == 1 { " was" } else { "s were" },
            kinds.join(", ")
        ));
    }
    if breaks > 0 {
        notes.push(format!(
            "{breaks} line break{} replaced: each paragraph is one line of text now (a new line is a new paragraph)",
            if breaks == 1 { " was" } else { "s were" }
        ));
    }
    let count = match para {
        Some(_) if insert => old_count + paras.len(),
        Some(_) => olds.len(),
        None => paras.len(),
    };
    let mut timelines = Vec::new();
    if let (true, false, Some(n), None) = (insert, fill, para, cell) {
        if let Some(note) = shifted_targets(
            doc.root_element(),
            xml.len(),
            s.id,
            n as u32 - 1,
            paras.len() as u32,
        ) {
            notes.push(note);
            timelines.push(t.r.slide);
        }
    }
    if cell.is_none() && para.is_none() && count < olds.len() {
        // The slide's timing is the old XML's: set_text changes no timing.
        if let Some(note) = lost_targets(doc.root_element(), xml.len(), s.id, count as u32) {
            notes.push(note);
            timelines.push(t.r.slide);
        }
    }
    // Paragraphs added after the last one (0-based, as the text is now):
    // a build that plays the shape by paragraph leaves them out.
    let appended = match (at_para, cell) {
        (Some(n), None) if insert && n > old_count => Some(n - 1..n - 1 + paras.len()),
        (None, None) if count > olds.len() => Some(olds.len()..count),
        _ => None,
    };
    if let Some(new) = appended {
        if let Some(note) = unbuilt(doc.root_element(), xml.len(), t.r.slide, &me, s.id, new) {
            notes.push(note);
            if !timelines.contains(&t.r.slide) {
                timelines.push(t.r.slide);
            }
        }
    }
    // Relationships only a replaced run used (a hyperlink): looked for
    // only when the shape refers to any (each look parses the slide).
    let had_refs = node
        .descendants()
        .flat_map(|n| n.attributes())
        .any(|at| at.namespace() == Some(crate::edit::NS_R) && !at.value().is_empty());
    drop(olds);
    drop(doc);
    let added = |n: usize| {
        let k = paras.len();
        let which = if k == 1 {
            format!("¶{n}")
        } else {
            format!("¶{n}-{}", n + k - 1)
        };
        let how = if n > old_count {
            "appended"
        } else {
            "inserted"
        };
        format!(
            "{which} {how} ({count} paragraph{} now)",
            if count == 1 { "" } else { "s" }
        )
    };
    let line = match (at_para, cell) {
        (Some(n), Some(_)) if insert => format!("{me}: {what_set} {}", added(n)),
        (Some(n), None) if insert => format!("{me}: {}", added(n)),
        (Some(n), Some(_)) => format!("{me}: {what_set} ¶{n} set"),
        (Some(n), None) => format!("{me}: ¶{n} set"),
        (None, Some(_)) => format!(
            "{me}: {what_set} set, {count} paragraph{}",
            if count == 1 { "" } else { "s" }
        ),
        (None, None) => format!(
            "{me}: text set, {count} paragraph{}",
            if count == 1 { "" } else { "s" }
        ),
    };
    // A Morph this shape (or, for a group's member, its top-level group)
    // paired across before its words change. A table cell gets none: R34
    // gives a `p:graphicFrame` empty content, so tables pair whatever their
    // cells say (`m6` 3) and a cell's words never change a pair.
    let (watch, what) = match cell {
        None => match super::morph_whose(cx, t.r.slide, s, "words") {
            Some((id, name, what)) => (super::morph_watch(cx, t.r.slide, id, &name), what),
            None => (None, String::new()),
        },
        Some(_) => (None, String::new()),
    };
    // A hyperlink only a replaced run had: its relationship goes.
    if had_refs {
        drop_unused_rels(cx, &t.slide.part, &t.xml, &new_xml)?;
    }
    store(cx, &t, new_xml)?;
    // The paragraphs' own formatting, on what was just written.
    let first = match at_para {
        Some(n) => n - 1,
        None => 0,
    };
    let which: Vec<(usize, Fmt)> = paras
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.fmt.is_empty())
        .map(|(i, p)| (first + i, p.fmt.clone()))
        .collect();
    let mut line = line;
    if !which.is_empty() {
        let r = crate::edit::ShapeRef {
            name: None,
            cid: None,
            ..t.r.clone()
        };
        format::apply(cx, &r, cell, &which, None)?;
        if cell.is_none() {
            let picked: Vec<usize> = which.iter().map(|(i, _)| *i).collect();
            if let Some(w) = format::now_words(cx, &r, &picked) {
                line.push_str(&format!("; {w}"));
            }
        }
    }
    notes.extend(super::morph_notes(cx, watch, &what));
    Ok(Done {
        line,
        notes,
        timelines,
        ..Done::default()
    })
}

/// Effects on paragraphs of shape `id` at or past `from` (0-based) when
/// `k` paragraphs were put before them: the note that they now play on
/// other paragraphs.
fn shifted_targets(
    root: roxmltree::Node,
    size: usize,
    id: u32,
    from: u32,
    k: u32,
) -> Option<String> {
    let tl = timing::parse_sized(root, size);
    let spid = id.to_string();
    let mut lo = u32::MAX;
    let mut hi = 0u32;
    for (_, e) in tl.effects() {
        if let Some(timing::Target::Paras(sid, st, end)) = &e.target {
            if *sid == spid && *end >= from {
                lo = lo.min((*st).max(from));
                hi = hi.max(*end);
            }
        }
    }
    if lo == u32::MAX {
        return None;
    }
    let (lo, hi) = (lo.saturating_add(1), hi.saturating_add(1));
    let paras = if lo == hi {
        format!("¶{lo}")
    } else {
        format!("¶{lo}-{hi}")
    };
    Some(format!(
        "effects on {paras} now play on the paragraphs there now ({k} new one{} pushed the old ones down): set_timeline to fix",
        if k == 1 { "" } else { "s" }
    ))
}

/// An effect text the note offers, in characters at most.
const EFFECT_SAID_MAX: usize = 160;

/// Paragraphs `new` (0-based, numbered as the text is now) of shape `id`
/// that no effect plays, when the slide's build plays that shape by
/// paragraph: the note that they show from the start, and the `add_effect`
/// that builds them too (like the shape's last paragraph entrance).
fn unbuilt(
    root: roxmltree::Node,
    size: usize,
    slide: u32,
    me: &str,
    id: u32,
    new: Range<usize>,
) -> Option<String> {
    let tl = timing::parse_sized(root, size);
    let spid = id.to_string();
    // `effect_items` lists each step's effects in order, a `» click`
    // marker before each step after the first.
    let items = timing::effect_items(&tl);
    let mut i = 0usize;
    let mut built: Vec<(usize, usize)> = Vec::new();
    let mut model: Option<&str> = None;
    for (k, step) in tl.steps.iter().enumerate() {
        if k > 0 {
            i += 1;
        }
        for e in step {
            let item = items.get(i).map(String::as_str);
            i += 1;
            if let Some(timing::Target::Paras(sid, st, end)) = &e.target {
                if *sid == spid {
                    built.push((*st as usize, *end as usize));
                    if !e.as_keep() && e.class_str() == "entr" && item.is_some() {
                        model = item;
                    }
                }
            }
        }
    }
    if built.is_empty() {
        return None;
    }
    let out: Vec<usize> = new
        .filter(|p| !built.iter().any(|(a, b)| a <= p && p <= b))
        .collect();
    let (lo, hi) = (out.first()? + 1, out.last()? + 1);
    let effect = model
        .and_then(|m| with_para(m, id, lo))
        .filter(|m| m.chars().count() <= EFFECT_SAID_MAX)
        .unwrap_or_else(|| format!("click: fade-in #{id} ¶{lo}"));
    let call = format!(
        "add_effect {{\"slide\": {slide}, \"effect\": {}}}",
        Value::String(effect)
    );
    Some(if lo == hi {
        format!(
            "{me} is built paragraph by paragraph, and the new ¶{lo} is in no effect of the build: it shows from the start. Add it to the build with {call}"
        )
    } else {
        format!(
            "{me} is built paragraph by paragraph, and the new ¶{lo}-{hi} are in no effect of the build: they show from the start. Add each to the build with an add_effect, like {call}"
        )
    })
}

/// An effect's text (`click: fade-in #5 ¶3`) on paragraph `n` of shape
/// `id` instead.
fn with_para(item: &str, id: u32, n: usize) -> Option<String> {
    let key = format!("#{id} ¶");
    let at = item.find(&key)? + key.len();
    let head = item.get(..at)?;
    let rest = item.get(at..)?;
    let tail = rest.find(' ').and_then(|e| rest.get(e..)).unwrap_or("");
    Some(format!("{head}{n}{tail}"))
}

/// How many paragraphs a shape's own text body has now (None: no shape,
/// or no text body).
pub(crate) fn para_count(cx: &Cx, r: &crate::edit::ShapeRef) -> Option<usize> {
    let (at, xml) = cx.slide_xml(r.slide).ok()?;
    let s = super::shape_at(&at.part, &xml, r).ok()?;
    let doc = parse(&at.part, &xml).ok()?;
    let node = node_at(&doc, &s.range)?;
    Some(kids(kid(node, NS_P, "txBody")?, NS_A, "p").count())
}

/// Effects on paragraphs of shape `id` at or past `count` (0-based): the
/// note that they now point at nothing.
fn lost_targets(root: roxmltree::Node, size: usize, id: u32, count: u32) -> Option<String> {
    let tl = timing::parse_sized(root, size);
    let spid = id.to_string();
    let mut lo = u32::MAX;
    let mut hi = 0u32;
    for (_, e) in tl.effects() {
        if let Some(timing::Target::Paras(sid, st, end)) = &e.target {
            if *sid == spid && *end >= count {
                lo = lo.min((*st).max(count));
                hi = hi.max(*end);
            }
        }
    }
    if lo == u32::MAX {
        return None;
    }
    let (lo, hi) = (lo.saturating_add(1), hi.saturating_add(1));
    let paras = if lo == hi {
        format!("¶{lo}")
    } else {
        format!("¶{lo}-{hi}")
    };
    Some(format!(
        "effects on {paras} now point at nothing: set_timeline to fix"
    ))
}
