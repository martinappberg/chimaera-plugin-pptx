//! Writing animation: a slide's `p:timing` and `p:transition` changed from
//! the timeline text agents read. An effect whose text is unchanged keeps
//! its XML exactly; a new or changed one is written from a stencil recorded
//! from decks PowerPoint saved; a `keep` line is never rewritten. Pure: slide
//! XML in, slide XML out, and the writer reads its own result back with the
//! parser before it answers.
//!
//! # What each operation accepts
//!
//! Everything is the timeline text's own grammar (`timing::render` writes
//! it, `timing::parse_text` reads it); nothing new to learn.
//!
//! - `set_transition {transition}`: what `timing::transition_text` prints,
//!   with or without its `transition:` head (`fade 0.7s`, `push dir=u 1s
//!   after 3s`, `morph by-word 2s`, `checker 2s`), or `none`, which
//!   removes the transition. Written: `fade`, `fade-black`, `cut`,
//!   `cut-black`, `push` and `wipe` (each with `dir=l|r|u|d` or none),
//!   `cover` and `pull` (`dir=l|r|u|d|lu|ru|ld|rd` or none), `split`
//!   (`orient=vert`, `dir=in`, either or none), `randomBar` (`dir=vert` or
//!   none), `zoom` (box: `dir=in` or none), `checker` (`other:checker`, the
//!   old spelling, too), `morph` (`by-object`, `by-word`, `by-char`), each
//!   with `after Ns`. Refused: `no-click`, the other named kinds and
//!   `other:` elements (the corpus holds no save of them).
//! - `add_effect {effect, at?}`: one effect as a step line writes it, with
//!   its trigger in front: `click: fly-in from-left #5 ¶2 0.5s`, `with:
//!   fade-in #7`, `after +0.2s: spin 90° #7 2s` (no trigger: `click`).
//!   `at: "2"` appends to click 2, `at: "2.1"` inserts before click 2's
//!   first effect, `"0"` / `"0.1"` is the on-load step; no `at`: a `click`
//!   effect opens a new click at the end, a `with`/`after` effect joins the
//!   last step. A `click` effect at `"N.1"` (or `at` one past the last
//!   click) opens a new click N there; anywhere else in a step it is
//!   refused: a click starts its own step.
//! - `remove_effect {at, from?}`: `at` is `step.index`, the address `keep`
//!   lines use: steps count clicks from 1 (`0` is on-load), and effects
//!   count from 1 along the step in document order, `keep` effects
//!   included (the step line lists the others in that order). `from`: the
//!   effect as read, with or without its trigger (`with: fade-in #7 0.5s`,
//!   `fade-in #7 "Name" 0.5s`, or the whole `keep 2.3 …` line). Removing a
//!   click's first effect makes the next one the click (a note says so).
//! - `set_timeline {timeline, from?}`: the slide's whole timeline as
//!   `deck_read` prints it. Lines starting `=` (derived) and blank lines
//!   are skipped, as the text reader does. A `transition:` line sets the
//!   transition when it differs from the slide's (no line: the transition
//!   stays as it is). `trigger` lines (what a shape's click plays) must be
//!   left as they are or left out: those sequences are never changed.
//!
//! # How the XML is written
//!
//! The asked timeline is aligned with the slide's, effect by effect, on
//! the effect's text without its trigger and delay: the same effect in the
//! same place is untouched; one that moved keeps its `p:par` byte for byte
//! (an effect whose trigger or own delay changed keeps its XML with only
//! `nodeType` and its start condition's `delay` set: the two slots a
//! stencil would fill there); a changed or new effect is written from its
//! stencil (`stencil.rs`). A click group whose effects are all untouched
//! and in order keeps its XML too; any other group is rebuilt from the
//! recorded containers, its time groups laid out as PowerPoint does (a
//! `with` starts with the effect before it, an `after` or a click when
//! everything before it has ended). New `p:cTn` ids are the next free
//! ones; existing ids stay. `grpId` and `p:bldLst` follow the corpus: a
//! new effect on a whole shape gets the shape's next build group, effects
//! on paragraphs share one `build="p"` group per preset, a filled shape's
//! entry has `animBg="1"`, a chart gets `p:bldGraphic` with `p:bldAsOne`,
//! pictures, tables, groups and connectors get no `grpId`; an entry whose
//! last effect is gone goes; a slide left without effects loses
//! `p:timing`. After writing, the parser reads the slide back and it must
//! print exactly the asked timeline, or nothing is written.

mod forms;
mod stencil;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use roxmltree::{Document, Node};

use crate::edit::{self, Fail, Splice};
use crate::timing::{self, Effect, Param, Target, Timeline, Transition, Trigger, Within};
use stencil::{Ids, Slots};

/// What the writer needs to know of a slide's shapes.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeInfo {
    pub id: u32,
    pub name: String,
    /// Paragraphs of its text (0: no text).
    pub paras: u32,
}

/// A slide's XML after a change.
#[derive(Debug, Clone, PartialEq)]
pub struct Wrote {
    pub xml: String,
    /// What changed, for the answer's line after `slide <id>: ` (deck
    /// strings quoted with `timing::label`).
    pub line: String,
    pub notes: Vec<String>,
}

/// A timeline text at most this long (the edit tool's text cap).
const TIMELINE_TEXT_MAX: usize = edit::TEXT_MAX;
/// One effect's text (add_effect, a `from`) at most this long.
const EFFECT_TEXT_MAX: usize = 4096;

// ---- the slide as the writer sees it ----

fn el<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn els<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn is_container(n: Node) -> bool {
    n.is_element() && matches!(n.tag_name().name(), "par" | "seq" | "excl")
}

fn is_effect(ctn: Node) -> bool {
    ctn.attribute("presetClass").is_some()
        || matches!(
            ctn.attribute("nodeType"),
            Some("clickEffect" | "withEffect" | "afterEffect")
        )
}

fn spid_ok(v: &str) -> bool {
    !v.is_empty() && v.len() <= 10 && v.bytes().all(|b| b.is_ascii_digit())
}

fn grp_of(n: Node) -> Option<u32> {
    n.attribute("grpId")
        .filter(|v| !v.is_empty() && v.len() <= 9 && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse().ok())
}

fn doc_of(xml: &str) -> Result<Document<'_>, Fail> {
    if xml.len() > timing::PART_MAX {
        return Err(Fail::Bad(
            "the slide's XML is over 4 MiB: its animation can't be changed here".into(),
        ));
    }
    Document::parse(xml).map_err(|e| Fail::Bad(format!("the slide's XML doesn't read: {e}")))
}

/// The slide's timeline as the plugin reads it.
fn timeline_of(xml: &str) -> Result<Timeline, Fail> {
    let doc = doc_of(xml)?;
    Ok(timing::parse_sized(doc.root_element(), xml.len()))
}

/// One main-sequence effect as found in the XML.
#[derive(Debug, Clone)]
struct CurEffect {
    /// The container around its effect node (`p:par`): what moves.
    block: Range<usize>,
    /// Its `nodeType` value and its own start delay value.
    node_attr: Option<Range<usize>>,
    delay_attr: Option<Range<usize>>,
    grp: Option<u32>,
    /// Every shape a behaviour of it targets.
    spids: Vec<String>,
}

#[derive(Debug, Clone)]
struct CurGroup {
    range: Range<usize>,
    /// Its step, None when it holds no effect.
    step: Option<usize>,
    /// Its effects: indices into `Cur::effects`.
    effects: Range<usize>,
}

#[derive(Debug, Clone)]
struct BldEntry {
    range: Range<usize>,
    spid: String,
    grp: Option<u32>,
    build_p: bool,
}

/// The slide's animation: the parsed timeline, and where each part of it
/// sits in the XML.
struct Cur {
    tl: Timeline,
    /// Each effect's text without names (`timing::effect_items`), by step.
    items: Vec<Vec<String>>,
    /// Main-sequence effects, step by step.
    effects: Vec<CurEffect>,
    /// `steps[k]`: indices into `effects`.
    steps: Vec<Range<usize>>,
    groups: Vec<CurGroup>,
    /// `p:timing`.
    timing: Option<Range<usize>>,
    /// The main sequence: its `p:seq`, its `p:cTn` id, its child list's
    /// content span.
    main_seq: Option<Range<usize>>,
    main_id: Option<String>,
    main_list: Option<Range<usize>>,
    /// Where a main sequence goes when there is none: the start of the
    /// root's child list content.
    root_list_start: Option<usize>,
    /// Just after `</p:tnLst>`.
    tnlst_end: Option<usize>,
    bld: Option<(Range<usize>, Option<Range<usize>>)>,
    bld_entries: Vec<BldEntry>,
    /// (spid, grpId) of effects in interactive sequences.
    inter_used: Vec<(String, u32)>,
    max_id: u64,
    /// The prefix of PresentationML on the slide (`p:`).
    p: String,
    a: String,
    /// Where `p:timing` goes when the slide has none.
    timing_at: usize,
}

fn content_span(xml: &str, n: Node) -> Option<Range<usize>> {
    let open = edit::start_tag(xml, n);
    edit::content_end(xml, n).map(|end| open.end..end)
}

fn read_cur(xml: &str) -> Result<Cur, Fail> {
    let doc = doc_of(xml)?;
    let sld = doc.root_element();
    let tl = timing::parse_sized(sld, xml.len());
    if let Some(code) = tl.skipped {
        return Err(Fail::Bad(format!(
            "the slide's animation can't be changed here: {}",
            timing::skipped_reason(code)
        )));
    }
    let p = edit::prefix(sld, edit::NS_P);
    let a = edit::prefix(sld, edit::NS_A);
    for c in sld.children().filter(|c| c.is_element()) {
        if c.tag_name().name() == "AlternateContent"
            && c.children()
                .filter(|b| b.is_element())
                .any(|b| el(b, "timing").is_some())
        {
            return Err(Fail::Bad(
                "the slide's animation is wrapped for another PowerPoint version: change it in PowerPoint's Animation Pane".into(),
            ));
        }
    }
    let timing_node = sld
        .children()
        .find(|c| c.is_element() && c.has_tag_name((edit::NS_P, "timing")));
    // Schema order: cSld, clrMapOvr, transition, timing, extLst.
    let timing_at = sld
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "extLst")
        .map(|c| c.range().start)
        .or_else(|| edit::content_end(xml, sld))
        .unwrap_or(xml.len());
    let mut cur = Cur {
        tl,
        items: Vec::new(),
        effects: Vec::new(),
        steps: Vec::new(),
        groups: Vec::new(),
        timing: timing_node.map(|t| t.range()),
        main_seq: None,
        main_id: None,
        main_list: None,
        root_list_start: None,
        tnlst_end: None,
        bld: None,
        bld_entries: Vec::new(),
        inter_used: Vec::new(),
        max_id: 0,
        p,
        a,
        timing_at,
    };
    cur.items = step_items(&cur.tl);
    if let Some(tm) = timing_node {
        for d in tm.descendants().filter(|d| d.tag_name().name() == "cTn") {
            if let Some(id) = d.attribute("id").and_then(|v| v.parse::<u64>().ok()) {
                cur.max_id = cur.max_id.max(id);
            }
        }
        let tnlst = el(tm, "tnLst");
        cur.tnlst_end = tnlst.map(|t| t.range().end);
        let root = tnlst
            .into_iter()
            .flat_map(|l| els(l, "par"))
            .filter_map(|p| el(p, "cTn"))
            .find(|c| c.attribute("nodeType") == Some("tmRoot"));
        let root_list = root.and_then(|r| el(r, "childTnLst"));
        cur.root_list_start = root_list
            .and_then(|l| content_span(xml, l))
            .map(|r| r.start);
        let seqs: Vec<Node> = root_list.into_iter().flat_map(|l| els(l, "seq")).collect();
        let main = seqs.iter().find_map(|s| {
            el(*s, "cTn")
                .filter(|c| c.attribute("nodeType") == Some("mainSeq"))
                .map(|c| (*s, c))
        });
        if let Some((seq, ctn)) = main {
            cur.main_seq = Some(seq.range());
            cur.main_id = ctn.attribute("id").map(str::to_string);
            let list = el(ctn, "childTnLst");
            cur.main_list = list.and_then(|l| content_span(xml, l));
            let groups: Vec<(Node, Node)> = list
                .into_iter()
                .flat_map(|l| l.children().filter(|c| is_container(*c)))
                .filter_map(|c| el(c, "cTn").map(|t| (c, t)))
                .collect();
            for (g, gctn) in groups {
                let from = cur.effects.len();
                visit(xml, el(gctn, "childTnLst"), &mut cur.effects, 0);
                cur.groups.push(CurGroup {
                    range: g.range(),
                    step: None,
                    effects: from..cur.effects.len(),
                });
            }
        }
        for ctn in seqs.iter().filter_map(|s| el(*s, "cTn")) {
            if ctn.attribute("nodeType") != Some("interactiveSeq") {
                continue;
            }
            let mut inner = Vec::new();
            visit(xml, el(ctn, "childTnLst"), &mut inner, 0);
            for e in inner {
                if let (Some(g), Some(s)) = (e.grp, e.spids.first()) {
                    cur.inter_used.push((s.clone(), g));
                }
            }
        }
        if let Some(b) = el(tm, "bldLst") {
            cur.bld = Some((b.range(), content_span(xml, b)));
            for e in b.children().filter(|c| c.is_element()) {
                cur.bld_entries.push(BldEntry {
                    range: e.range(),
                    spid: e.attribute("spid").unwrap_or("").to_string(),
                    grp: grp_of(e),
                    build_p: e.attribute("build") == Some("p"),
                });
            }
        }
    }
    // The parser's steps: the groups that hold effects, after an empty
    // on-load step when the first one starts with a click (R6, R8).
    let offset = usize::from(cur.tl.steps.first().is_some_and(Vec::is_empty));
    let mut k = offset;
    cur.steps = vec![0..0; cur.tl.steps.len()];
    for g in &mut cur.groups {
        if g.effects.is_empty() {
            continue;
        }
        if cur.tl.steps.get(k).map(Vec::len) != Some(g.effects.len()) {
            return Err(Fail::Bad(
                "the slide's animation reads in a way the writer doesn't follow: change it in PowerPoint's Animation Pane".into(),
            ));
        }
        g.step = Some(k);
        cur.steps[k] = g.effects.clone();
        k += 1;
    }
    if k != cur.tl.steps.len() && !(k == offset && cur.tl.steps.len() == 1) {
        return Err(Fail::Bad(
            "the slide's animation reads in a way the writer doesn't follow: change it in PowerPoint's Animation Pane".into(),
        ));
    }
    Ok(cur)
}

/// The effects under a container list, in document order, as the parser
/// walks them (R6). Depth is the parser's own bound (`NEST_MAX`): a slide
/// past it never gets here.
fn visit(xml: &str, list: Option<Node>, out: &mut Vec<CurEffect>, depth: usize) {
    let Some(list) = list else { return };
    if depth > timing::NEST_MAX {
        return;
    }
    for n in list.children().filter(|c| is_container(*c)) {
        let Some(ctn) = el(n, "cTn") else { continue };
        if is_effect(ctn) {
            let delay_attr = el(ctn, "stCondLst")
                .and_then(|l| els(l, "cond").next())
                .filter(|c| c.attribute("evt").is_none() && c.attribute("delay").is_some())
                .and_then(|c| edit::attr_span(xml, c, "delay"));
            out.push(CurEffect {
                block: n.range(),
                node_attr: edit::attr_span(xml, ctn, "nodeType"),
                delay_attr,
                grp: grp_of(ctn),
                spids: ctn
                    .descendants()
                    .filter(|d| d.tag_name().name() == "spTgt")
                    .filter_map(|d| d.attribute("spid"))
                    .filter(|v| spid_ok(v))
                    .map(str::to_string)
                    .collect(),
            });
        } else {
            visit(xml, el(ctn, "childTnLst"), out, depth + 1);
        }
    }
}

/// Each effect's text without names, by step.
fn step_items(tl: &Timeline) -> Vec<Vec<String>> {
    let mut out = vec![Vec::new()];
    for it in timing::effect_items(tl) {
        if it == "» click" {
            out.push(Vec::new());
        } else if it.starts_with("trigger ") {
            break;
        } else if let Some(last) = out.last_mut() {
            last.push(it);
        }
    }
    out.resize(tl.steps.len().max(1), Vec::new());
    out
}

/// An effect's text after its lead (`click +0.2s:`): what it is, apart from
/// when it starts.
fn body_of(seg: &str) -> &str {
    seg.split_once(':').map_or(seg, |(_, b)| b)
}

/// One effect's segment (`with +0.2s: fade-in #7 0.5s`), without names.
fn seg_of(e: &Effect) -> String {
    let tl = Timeline {
        steps: vec![vec![e.clone()]],
        ..Timeline::default()
    };
    timing::effect_items(&tl)
        .into_iter()
        .next()
        .unwrap_or_default()
}

/// One effect as a step line writes it, with names: `click: fly-in …`.
fn shown(e: &Effect, names: &dyn Fn(u32) -> Option<String>) -> String {
    let tl = Timeline {
        steps: vec![vec![e.clone()]],
        ..Timeline::default()
    };
    let line = timing::render(&tl, names)
        .into_iter()
        .next()
        .unwrap_or_default();
    let rest = line.strip_prefix("on-load").unwrap_or(&line);
    let rest = rest.strip_prefix(' ').unwrap_or(rest);
    if rest.starts_with(':') || rest.starts_with('+') {
        format!("with{}{rest}", if rest.starts_with('+') { " " } else { "" })
    } else {
        rest.to_string()
    }
}

fn names_of(shapes: &[ShapeInfo]) -> impl Fn(u32) -> Option<String> + '_ {
    move |id| shapes.iter().find(|s| s.id == id).map(|s| s.name.clone())
}

fn count_line(tl: &Timeline) -> String {
    let n: usize = tl.steps.iter().map(Vec::len).sum();
    let c = tl.clicks();
    format!(
        "{c} click{}, {n} effect{}",
        if c == 1 { "" } else { "s" },
        if n == 1 { "" } else { "s" }
    )
}

// ---- shapes: what a new effect may target ----

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// A shape with text: `filled` when it draws a background.
    Sp {
        filled: bool,
    },
    /// A picture, table, group or connector: PowerPoint writes no build.
    Plain,
    Chart,
    Other,
}

fn kind_of(xml: &str, spid: u32) -> Kind {
    let Ok(doc) = Document::parse(xml) else {
        return Kind::Other;
    };
    let Some(tree) = edit::sp_tree(&doc) else {
        return Kind::Other;
    };
    let found = tree.descendants().find(|n| {
        n.is_element()
            && matches!(
                n.tag_name().name(),
                "sp" | "pic" | "graphicFrame" | "cxnSp" | "grpSp" | "contentPart"
            )
            && n.children()
                .find(|c| c.is_element() && c.tag_name().name().starts_with("nv"))
                .and_then(|nv| el(nv, "cNvPr"))
                .and_then(|c| c.attribute("id"))
                .and_then(|v| v.parse::<u32>().ok())
                == Some(spid)
    });
    let Some(n) = found else { return Kind::Other };
    match n.tag_name().name() {
        "sp" => {
            let sp_pr = el(n, "spPr");
            let fill = sp_pr.and_then(|s| {
                s.children().find(|c| {
                    c.is_element()
                        && matches!(
                            c.tag_name().name(),
                            "noFill"
                                | "solidFill"
                                | "gradFill"
                                | "blipFill"
                                | "pattFill"
                                | "grpFill"
                        )
                })
            });
            let filled = match fill {
                Some(f) => f.tag_name().name() != "noFill",
                None => el(n, "style")
                    .and_then(|s| el(s, "fillRef"))
                    .and_then(|f| f.attribute("idx"))
                    .is_some_and(|i| i != "0"),
            };
            Kind::Sp { filled }
        }
        "pic" | "cxnSp" | "grpSp" => Kind::Plain,
        "graphicFrame" => {
            let uri = n
                .descendants()
                .find(|d| d.tag_name().name() == "graphicData")
                .and_then(|d| d.attribute("uri"))
                .unwrap_or("");
            if uri.ends_with("/chart") {
                Kind::Chart
            } else if uri.ends_with("/table") {
                Kind::Plain
            } else {
                Kind::Other
            }
        }
        _ => Kind::Other,
    }
}

/// The slide's shapes, at most `SHAPES_LISTED` of them: the refusal they
/// are in ends with the effect's form, which must still be read.
fn shape_list(shapes: &[ShapeInfo]) -> String {
    const SHAPES_LISTED: usize = 8;
    let named: Vec<&ShapeInfo> = shapes
        .iter()
        .filter(|s| s.paras > 0 || !s.name.is_empty())
        .collect();
    let mut s: Vec<String> = named
        .iter()
        .take(SHAPES_LISTED)
        .map(|s| format!("#{} {}", s.id, timing::label(&s.name)))
        .collect();
    if named.len() > SHAPES_LISTED {
        s.push(format!("and {} more", named.len() - SHAPES_LISTED));
    }
    if s.is_empty() {
        "it has none".into()
    } else {
        format!("it has {}", s.join(", "))
    }
}

// ---- checking and completing a new effect ----

/// A new effect checked against the slide and given what the stencil
/// writes when the text leaves it out (its recorded duration, a grow's
/// 150 %, a spin's 360°), so the read-back compares like with like.
///
/// `lead`: in a timeline, what starts the effect's step (`2 click: `), so
/// the example the refusal ends with is a line the timeline takes.
fn complete(
    e: &mut Effect,
    shapes: &[ShapeInfo],
    xml: &str,
    lead: Option<&str>,
) -> Result<(), Fail> {
    complete_checked(e, shapes, xml).map_err(|f| match f {
        Fail::Bad(m) => {
            let within = if e.as_keep() || timing::unvocab(&e.name).is_none() {
                Within::Effect
            } else {
                Within::Named(e.name.clone())
            };
            let found = e.target.as_ref().and_then(Target::id);
            Fail::Bad(forms::ended(
                &m,
                &forms::tail(&within, example_id(found, shapes, xml), lead),
            ))
        }
        other => other,
    })
}

/// A shape a written example can animate: `found` when it is one on the
/// slide that takes animation, else the first such shape.
fn example_id(found: Option<u32>, shapes: &[ShapeInfo], xml: &str) -> Option<u32> {
    let ok = |id: u32| shapes.iter().any(|s| s.id == id) && kind_of(xml, id) != Kind::Other;
    found
        .filter(|id| ok(*id))
        .or_else(|| shapes.iter().map(|s| s.id).find(|id| ok(*id)))
}

/// The first `#id` in a line of text.
fn first_id(line: &str) -> Option<u32> {
    line.split_whitespace().find_map(|w| {
        let d: String = w
            .strip_prefix('#')?
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        (!d.is_empty() && d.len() <= 10).then(|| d.parse().ok())?
    })
}

/// A refused timeline text: its reason, and the form of the effect it was
/// about, with an example on a shape the line names or the slide has.
/// `timeline`: the text is a whole timeline, whose examples are given as
/// the refused line's step would write them.
fn refused(
    m: String,
    within: &Within,
    text: &str,
    shapes: &[ShapeInfo],
    xml: &str,
    timeline: bool,
) -> Fail {
    // `line N: …` names the line the reason is about.
    let n = m
        .strip_prefix("line ")
        .and_then(|r| r.split_once(':'))
        .and_then(|(n, _)| n.parse::<usize>().ok())
        .filter(|n| *n >= 1);
    let line = n.and_then(|n| text.lines().nth(n - 1)).unwrap_or(text);
    let id = example_id(first_id(line), shapes, xml);
    let lead = timeline.then(|| {
        n.and_then(|n| lone_lead(text, n, line))
            .unwrap_or_else(|| line_lead(line))
    });
    Fail::Bad(forms::ended(&m, &forms::tail(within, id, lead.as_deref())))
}

/// A `with:` or `after:` line of its own (line `n`, bare or after a step
/// number): its effect goes after ` ; ` on the last step line before it,
/// so an example continues that line; with none, it opens the on-load step.
fn lone_lead(text: &str, n: usize, line: &str) -> Option<String> {
    let digits = |v: &str| !v.is_empty() && v.len() <= 4 && v.bytes().all(|b| b.is_ascii_digit());
    let line = line.trim();
    let (num, body) = match line.split_once(char::is_whitespace) {
        Some((f, r)) if digits(f) => (f.parse::<usize>().ok(), r.trim_start()),
        _ => (None, line),
    };
    let word = body.split([' ', ':']).next().unwrap_or("");
    if !matches!(word, "with" | "after") {
        return None;
    }
    let head = &body[..body.find(':')? + 1];
    // The step lines before it, (step, line); on-load is step 0.
    let steps: Vec<(usize, &str)> = text
        .lines()
        .take(n - 1)
        .map(str::trim)
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let first = w.next().unwrap_or("");
            if first.starts_with("on-load") {
                Some((0, l))
            } else if digits(first) && w.next().is_some_and(|c| c.starts_with("click")) {
                Some((first.parse().ok()?, l))
            } else {
                None
            }
        })
        .collect();
    // `2 with:` continues step 2's line when there is one, as the parser does.
    let step = steps
        .iter()
        .rfind(|(k, _)| num == Some(*k))
        .or(steps.last())
        .map(|(_, l)| *l);
    Some(match step {
        Some(s) => format!("{s} ; {head} "),
        None => match head.strip_prefix("with") {
            Some(r) => format!("on-load{r} "),
            None => format!("on-load {head} "),
        },
    })
}

/// What starts a timeline step's line: `on-load: ` or `2 click: `.
fn step_lead(k: usize) -> String {
    if k == 0 {
        "on-load: ".into()
    } else {
        format!("{k} click: ")
    }
}

/// What starts a timeline line as the refused one gives it: its step
/// (`2 click: `, `on-load: `, a keep line's step) or its trigger shape.
fn line_lead(line: &str) -> String {
    let mut w = line.split_whitespace();
    let first = w.next().unwrap_or("");
    let digits = |v: &str| !v.is_empty() && v.len() <= 4 && v.bytes().all(|b| b.is_ascii_digit());
    match first {
        "keep" => {
            let k = w.next().and_then(|a| a.split_once('.')).map(|(k, _)| k);
            match k.filter(|k| digits(k)).and_then(|k| k.parse().ok()) {
                Some(k) => step_lead(k),
                None => step_lead(1),
            }
        }
        "trigger" => match w.next().filter(|t| t.starts_with('#') && t.len() <= 12) {
            Some(t) => format!("trigger {t} click: "),
            None => step_lead(1),
        },
        f if f.starts_with("on-load") => step_lead(0),
        f if digits(f) => step_lead(f.parse().unwrap_or(1)),
        _ => step_lead(1),
    }
}

fn complete_checked(e: &mut Effect, shapes: &[ShapeInfo], xml: &str) -> Result<(), Fail> {
    let what = e.name.clone();
    if e.as_keep() {
        return Err(Fail::Bad(format!(
            "{} is outside the vocabulary Chimaera writes: keep lines stand for XML kept as it is (leave the line as it was, or remove it)",
            body_of(&seg_of(e)).trim()
        )));
    }
    let Some(target) = e.target.clone() else {
        return Err(Fail::Bad(format!("{what} needs a shape, like #5")));
    };
    let id = target
        .id()
        .ok_or_else(|| Fail::Bad(format!("#{}: no such shape", target.spid())))?;
    let Some(info) = shapes.iter().find(|s| s.id == id) else {
        return Err(Fail::Bad(format!(
            "#{id} is not a shape on this slide: {}",
            shape_list(shapes)
        )));
    };
    if e.part {
        return Err(Fail::Bad(format!(
            "{what} on a part of #{id} can't be written yet: animate the whole shape, or add it in PowerPoint's Animation Pane"
        )));
    }
    let kind = kind_of(xml, id);
    match (&target, kind) {
        (_, Kind::Other) => {
            return Err(Fail::Bad(format!(
                "#{id} {} is a kind of shape whose animation can't be written yet: add it in PowerPoint's Animation Pane",
                timing::label(&info.name)
            )))
        }
        (Target::Paras(_, _, b), Kind::Sp { .. }) => {
            if info.paras == 0 {
                return Err(Fail::Bad(format!(
                    "#{id} {} has no text to animate by paragraph",
                    timing::label(&info.name)
                )));
            }
            if *b >= info.paras {
                return Err(Fail::Bad(format!(
                    "#{id} {} has {} paragraph{}: ¶{} is past them",
                    timing::label(&info.name),
                    info.paras,
                    if info.paras == 1 { "" } else { "s" },
                    u64::from(*b) + 1
                )));
            }
        }
        (Target::Bg(_), Kind::Sp { .. }) | (Target::Shape(_), _) => {}
        _ => {
            return Err(Fail::Bad(format!(
                "#{id} {} has no paragraphs or background of its own to animate: animate the whole shape",
                timing::label(&info.name)
            )))
        }
    }
    if e.sets != sets_for(e.class_str()) {
        return Err(Fail::Bad(format!(
            "{what} with sets= can't be written: an entrance shows, an exit hides, the rest leave visibility alone (leave sets= out)"
        )));
    }
    if e.name == "path" {
        if e.path.is_none() {
            return Err(Fail::Bad(
                "a path needs its path in fractions of the slide, like path:63 [M 0 0 L 0.25 0 E]"
                    .into(),
            ));
        }
        if !stencil::path_preset(e.preset) {
            // The presets are listed in the form that follows.
            return Err(Fail::Bad(if e.preset == 0 {
                "a motion path is written with the number of one of PowerPoint's own paths and the path the shape takes, like path:63 [M 0 0 L 0.25 0 E]".to_string()
            } else {
                format!(
                    "path:{} is not one of PowerPoint's motion paths this tool writes: use one of the numbers below, with the path the shape takes in [ ], like path:63 [M 0 0 L 0.25 0 E]",
                    e.preset
                )
            }));
        }
    }
    match e.name.as_str() {
        "grow-shrink" if e.param.is_none() => e.param = Some(Param::Scale(150_000, 150_000)),
        "spin" if e.param.is_none() => e.param = Some(Param::Spin(360_000)),
        _ => {}
    }
    let st = stencil::find(e.class_str(), e.preset, e.subtype, e.param).ok_or_else(|| {
        let mut alts: Vec<String> = stencil::EFFECTS
            .iter()
            .filter(|s| s.class == e.class_str() && s.preset == e.preset && s.class != "path")
            .map(|s| {
                let mut e2 = e.clone();
                e2.subtype = s.subtype;
                (e2.name, e2.dir) = timing::vocab(s.class, s.preset, s.subtype);
                unwritten_name(&e2)
            })
            .collect();
        alts.dedup();
        Fail::Bad(if alts.is_empty() {
            format!(
                "{} can't be written yet: add it in PowerPoint's Animation Pane",
                unwritten_name(e)
            )
        } else {
            format!(
                "{} can't be written yet: the person can add it in PowerPoint's Animation Pane. Written here: {}; if you use {} instead, say so",
                unwritten_name(e),
                alts.join(" or "),
                if alts.len() == 1 { "it" } else { "one" }
            )
        })
    })?;
    match (st.dur, e.dur) {
        (Some(0), Some(0)) => {}
        (Some(0), _) => {
            return Err(Fail::Bad(format!("{what} is instant: give it no duration")))
        }
        (Some(rec), Some(0)) => e.dur = Some(rec),
        (Some(_), Some(_)) => {}
        (Some(_), None) => {
            return Err(Fail::Bad(format!("{what} needs a duration, like 0.5s")))
        }
        (None, Some(0) | None) => e.dur = None,
        (None, Some(_)) => {
            return Err(Fail::Bad(format!(
                "{what} lasts until the slide ends (indefinite), as PowerPoint writes it: give it no duration"
            )))
        }
    }
    Ok(())
}

fn sets_for(class: &str) -> Option<bool> {
    match class {
        "entr" => Some(true),
        "exit" => Some(false),
        _ => None,
    }
}

fn unwritten_name(e: &Effect) -> String {
    let s = body_of(&seg_of(e)).trim().to_string();
    // The effect's name and side: what comes before its target.
    let cut = s.find(" #").unwrap_or(s.len());
    s[..cut].to_string()
}

fn tgt_xml(t: &Target, p: &str) -> String {
    match t {
        Target::Shape(id) => format!("<{p}spTgt spid=\"{id}\"/>"),
        Target::Bg(id) => format!("<{p}spTgt spid=\"{id}\"><{p}bg/></{p}spTgt>"),
        Target::Paras(id, a, b) => format!(
            "<{p}spTgt spid=\"{id}\"><{p}txEl><{p}pRg st=\"{a}\" end=\"{b}\"/></{p}txEl></{p}spTgt>"
        ),
    }
}

fn node_word(t: Trigger) -> &'static str {
    match t {
        Trigger::Click => "clickEffect",
        Trigger::With => "withEffect",
        Trigger::After => "afterEffect",
    }
}

// ---- the plan: the asked timeline against the slide's ----

#[derive(Debug, Clone)]
enum Item {
    /// The slide's effect `cur`; `trig`/`delay`: set on its node.
    Reuse {
        cur: usize,
        trig: Option<Trigger>,
        delay: Option<i64>,
    },
    New,
}

#[derive(Debug, Default)]
struct Stats {
    unchanged: usize,
    moved: usize,
    retimed: usize,
    written: usize,
    removed: usize,
    notes: Vec<String>,
}

impl Stats {
    fn line(&self, tl: &Timeline) -> String {
        let mut parts = Vec::new();
        for (n, w) in [
            (self.unchanged, "unchanged"),
            (self.moved, "moved"),
            (self.retimed, "retimed"),
            (self.written, "written"),
            (self.removed, "removed"),
        ] {
            if n > 0 {
                parts.push(format!("{n} {w}"));
            }
        }
        if parts.is_empty() {
            count_line(tl)
        } else {
            format!("{} ({})", count_line(tl), parts.join(", "))
        }
    }
}

/// Which step of the slide each effect of `cur` is in.
fn cur_step(cur: &Cur, idx: usize) -> usize {
    cur.steps.iter().position(|r| r.contains(&idx)).unwrap_or(0)
}

fn plan(cur: &Cur, ask: &Timeline) -> Result<Vec<Vec<Item>>, Fail> {
    let ask_items = step_items(ask);
    let mut by_body: HashMap<&str, Vec<usize>> = HashMap::new();
    let flat: Vec<(usize, usize, &String)> = cur
        .items
        .iter()
        .enumerate()
        .flat_map(|(k, s)| s.iter().enumerate().map(move |(i, t)| (k, i, t)))
        .collect();
    for (g, (_, _, t)) in flat.iter().enumerate() {
        by_body.entry(body_of(t)).or_default().push(g);
    }
    let mut used = vec![false; flat.len()];
    let mut out = Vec::new();
    for (k, step) in ask.steps.iter().enumerate() {
        let mut row = Vec::new();
        for (i, e) in step.iter().enumerate() {
            let seg = ask_items
                .get(k)
                .and_then(|s| s.get(i))
                .cloned()
                .unwrap_or_default();
            let body = body_of(&seg);
            let best = by_body.get(body).and_then(|c| {
                c.iter()
                    .filter(|g| !used[**g])
                    .max_by_key(|g| {
                        let (ck, ci, ct) = flat[**g];
                        (
                            usize::from(ct.as_str() == seg) * 4
                                + usize::from(ck == k) * 2
                                + usize::from(ci == i),
                            std::cmp::Reverse(**g),
                        )
                    })
                    .copied()
            });
            let keep = e.as_keep();
            match best {
                Some(g) => {
                    used[g] = true;
                    let old = cur.tl.steps[flat[g].0]
                        .get(flat[g].1)
                        .ok_or_else(|| Fail::Bad("the slide's animation changed while reading".into()))?;
                    let trig = (old.trigger != e.trigger).then_some(e.trigger);
                    let delay = (old.delay != e.delay).then_some(e.delay);
                    if keep && (trig.is_some() || delay.is_some()) {
                        return Err(Fail::Bad(format!(
                            "keep {}.{} stands for XML kept as it is: its trigger and delay can't change (leave the line as it was, or remove it)",
                            flat[g].0,
                            flat[g].1 + 1
                        )));
                    }
                    // `cur` indexes effects in step order, as `flat` does.
                    row.push(Item::Reuse { cur: g, trig, delay });
                }
                None if keep => {
                    return Err(Fail::Bad(format!(
                        "line for step {k}, effect {}: {} is not on the slide as written: a keep line stands for XML kept as it is and can't be changed or added (leave it as deck_read printed it, or remove it)",
                        i + 1,
                        body.trim()
                    )))
                }
                None => row.push(Item::New),
            }
        }
        out.push(row);
    }
    // A keep stays in its click: the asked step holds another effect of
    // the keep's click, or none of another click's (its click may be
    // renumbered or moved, never merged into another).
    for (k, row) in out.iter().enumerate() {
        for it in row {
            let Item::Reuse { cur: g, .. } = it else {
                continue;
            };
            let (ck, ci, _) = flat[*g];
            let Some(old) = cur.tl.steps.get(ck).and_then(|s| s.get(ci)) else {
                continue;
            };
            if !old.as_keep() {
                continue;
            }
            let with_old = row
                .iter()
                .any(|o| matches!(o, Item::Reuse { cur: h, .. } if h != g && flat[*h].0 == ck));
            let with_other = row
                .iter()
                .any(|o| matches!(o, Item::Reuse { cur: h, .. } if flat[*h].0 != ck));
            if (k == 0) != (ck == 0) || (with_other && !with_old) {
                return Err(Fail::Bad(format!(
                    "keep {ck}.{} stays in its {}: it stands for XML kept as it is (leave it there, or remove it)",
                    ci + 1,
                    if ck == 0 { "on-load step".to_string() } else { format!("click ({ck})") }
                )));
            }
        }
    }
    Ok(out)
}

// ---- writing the main sequence ----

/// What new effects on one shape's build group are.
#[derive(Debug, Clone)]
struct GrpUse {
    paras: bool,
    class: String,
    preset: i64,
}

struct Writer<'a> {
    xml: &'a str,
    cur: &'a Cur,
    ids: Ids,
    /// Build groups in use after the change, by (spid, grpId).
    groups: HashMap<(String, u32), Vec<GrpUse>>,
    /// New build entries to write: (spid, grp) → its XML.
    new_bld: Vec<((u64, u32), String, String)>,
    kinds: HashMap<u32, Kind>,
    /// In a timeline, what starts the step being written (`2 click: `),
    /// for the example a refusal ends with.
    lead: Option<String>,
}

impl Writer<'_> {
    fn kind(&mut self, id: u32) -> Kind {
        *self
            .kinds
            .entry(id)
            .or_insert_with(|| kind_of(self.xml, id))
    }

    /// The build group a new effect joins or opens.
    fn grp_for(&mut self, e: &Effect) -> Option<u32> {
        let t = e.target.as_ref()?;
        let id = t.id()?;
        let kind = self.kind(id);
        let spid = t.spid().to_string();
        match kind {
            Kind::Sp { .. } | Kind::Chart => {}
            Kind::Plain | Kind::Other => return None,
        }
        let paras = !matches!(t, Target::Shape(_));
        let mine = GrpUse {
            paras,
            class: e.class_str().to_string(),
            preset: e.preset,
        };
        let taken: BTreeSet<u32> = self
            .groups
            .keys()
            .filter(|(s, _)| *s == spid)
            .map(|(_, g)| *g)
            .chain(
                self.cur
                    .bld_entries
                    .iter()
                    .filter(|b| b.spid == spid)
                    .filter_map(|b| b.grp),
            )
            .chain(
                self.cur
                    .inter_used
                    .iter()
                    .filter(|(s, _)| *s == spid)
                    .map(|(_, g)| *g),
            )
            .collect();
        if paras {
            let join = taken.iter().copied().find(|g| {
                let uses = self.groups.get(&(spid.clone(), *g));
                let entry_ok = self
                    .cur
                    .bld_entries
                    .iter()
                    .filter(|b| b.spid == spid && b.grp == Some(*g))
                    .all(|b| b.build_p);
                entry_ok
                    && uses.is_some_and(|u| {
                        !u.is_empty()
                            && u.iter().all(|x| {
                                x.paras && x.class == mine.class && x.preset == mine.preset
                            })
                    })
            });
            if let Some(g) = join {
                self.groups.entry((spid, g)).or_default().push(mine);
                return Some(g);
            }
        }
        let g = taken.iter().next_back().map_or(0, |m| m.saturating_add(1));
        let p = &self.cur.p;
        let entry = match kind {
            Kind::Chart => format!(
                "<{p}bldGraphic spid=\"{spid}\" grpId=\"{g}\"><{p}bldAsOne/></{p}bldGraphic>"
            ),
            Kind::Sp { filled } => format!(
                "<{p}bldP spid=\"{spid}\" grpId=\"{g}\"{}{}/>",
                if paras { " build=\"p\"" } else { "" },
                if filled { " animBg=\"1\"" } else { "" }
            ),
            _ => String::new(),
        };
        self.new_bld.push(((u64::from(id), g), spid.clone(), entry));
        self.groups.entry((spid, g)).or_default().push(mine);
        Some(g)
    }

    fn new_effect(&mut self, e: &Effect) -> Result<String, Fail> {
        let st = stencil::find(e.class_str(), e.preset, e.subtype, e.param).ok_or_else(|| {
            Fail::Bad(format!(
                "{} can't be written yet: add it in PowerPoint's Animation Pane",
                unwritten_name(e)
            ))
        })?;
        let target = e
            .target
            .as_ref()
            .ok_or_else(|| Fail::Bad(format!("{} needs a shape", e.name)))?;
        let grp = if st.xml.contains("grpId=\"{GRP}\"") {
            self.grp_for(e)
        } else {
            None
        };
        let tgt = tgt_xml(target, &self.cur.p);
        let slots = Slots {
            node: node_word(e.trigger),
            delay: e.delay,
            grp,
            tgt: &tgt,
            dur: e.dur,
            path: e.path.as_deref(),
            preset: e.preset,
            param: e.param,
        };
        let cur = self.cur;
        stencil::fill(st, &slots, &mut self.ids, &e.name, (&cur.p, &cur.a)).map_err(|f| match f {
            // What the agent asked (an amount, a duration), not the slide's
            // ids or a broken stencil: those messages start otherwise.
            Fail::Bad(m)
                if timing::unvocab(&e.name).is_some()
                    && m.starts_with(&e.name)
                    && !m.contains("stencil is broken") =>
            {
                let id = target.id();
                Fail::Bad(forms::ended(
                    &m,
                    &forms::tail(&Within::Named(e.name.clone()), id, self.lead.as_deref()),
                ))
            }
            other => other,
        })
    }

    /// A slide effect's block, with its trigger or delay set when asked.
    fn reused(&self, idx: usize, trig: Option<Trigger>, delay: Option<i64>) -> Option<String> {
        let e = self.cur.effects.get(idx)?;
        let mut splices = Vec::new();
        let base = e.block.start;
        if let Some(t) = trig {
            let r = e.node_attr.clone()?;
            splices.push(Splice::new(r.start - base..r.end - base, node_word(t)));
        }
        if let Some(d) = delay {
            let r = e.delay_attr.clone()?;
            splices.push(Splice::new(r.start - base..r.end - base, d.to_string()));
        }
        edit::splice(&self.xml[e.block.clone()], splices).ok()
    }
}

/// Whether step `k` of the asked timeline is exactly a slide group, so its
/// XML stays as it is.
fn verbatim(cur: &Cur, k: usize, row: &[Item]) -> Option<usize> {
    let first = match row.first()? {
        Item::Reuse {
            cur: g,
            trig: None,
            delay: None,
        } => *g,
        _ => return None,
    };
    let gi = cur.groups.iter().position(|g| g.effects.contains(&first))?;
    let g = &cur.groups[gi];
    let role_ok = (g.step == Some(0)) == (k == 0);
    let same = g.effects.len() == row.len()
        && row.iter().zip(g.effects.clone()).all(
            |(it, want)| matches!(it, Item::Reuse { cur, trig: None, delay: None } if *cur == want),
        );
    (role_ok && same).then_some(gi)
}

/// The slide with its main sequence written as `ask` says. `drop`: the
/// shape whose build entries all go (a deleted shape). Interactive
/// sequences are copied through.
///
/// `timeline`: the asked text is a whole timeline (set_timeline), so a
/// refusal's example is given as its step's line.
fn write_main(
    xml: &str,
    shapes: &[ShapeInfo],
    ask: &mut Timeline,
    drop: Option<&str>,
    timeline: bool,
) -> Result<(String, Stats), Fail> {
    let cur = read_cur(xml)?;
    write_main_read(xml, &cur, shapes, ask, drop, timeline)
}

/// `write_main` with the slide already read (`read_cur(xml)`): a large
/// slide is parsed once less.
fn write_main_read(
    xml: &str,
    cur: &Cur,
    shapes: &[ShapeInfo],
    ask: &mut Timeline,
    drop: Option<&str>,
    timeline: bool,
) -> Result<(String, Stats), Fail> {
    let total: usize = ask.steps.iter().map(Vec::len).sum();
    if total > timing::EFFECTS_MAX {
        return Err(Fail::Bad(format!(
            "{total} effects: a slide holds at most {}",
            timing::EFFECTS_MAX
        )));
    }
    if ask.clicks() > timing::CLICKS_MAX {
        return Err(Fail::Bad(format!(
            "{} clicks: a slide holds at most {}",
            ask.clicks(),
            timing::CLICKS_MAX
        )));
    }
    if ask.steps.is_empty() {
        ask.steps.push(Vec::new());
    }
    let rows = plan(cur, ask)?;
    let mut stats = Stats::default();
    let lead_at = |k: usize| timeline.then(|| step_lead(k));
    // Complete and check what is new; check the trigger order of every
    // step that gets rebuilt.
    let mut verb: Vec<Option<usize>> = Vec::new();
    for (k, row) in rows.iter().enumerate() {
        let v = verbatim(cur, k, row);
        verb.push(v);
        for (i, it) in row.iter().enumerate() {
            if matches!(it, Item::New) {
                complete(&mut ask.steps[k][i], shapes, xml, lead_at(k).as_deref())?;
            }
        }
        if v.is_none() {
            for (i, e) in ask.steps[k].iter().enumerate() {
                let bad = if k == 0 {
                    e.trigger == Trigger::Click
                } else {
                    (i == 0) != (e.trigger == Trigger::Click)
                };
                if bad {
                    return Err(Fail::Bad(if k == 0 {
                        format!("on-load effect {} is a click: put it in a click", i + 1)
                    } else if i == 0 {
                        format!("click {k} starts with `{}`: a click's first effect is its click (`{k} click: …`)", e.trigger.word())
                    } else {
                        format!("click {k}, effect {}: a click starts its own step: write it as the next click", i + 1)
                    }));
                }
            }
        }
    }
    if ask.steps.first().is_some_and(Vec::is_empty)
        && ask
            .steps
            .get(1)
            .and_then(|s| s.first())
            .is_some_and(|e| e.trigger != Trigger::Click)
    {
        return Err(Fail::Bad(
            "click 1 starts without a click: it would run on load; write it as on-load: …".into(),
        ));
    }
    for step in &mut ask.steps {
        timing::lay_out(step);
    }
    for (k, row) in rows.iter().enumerate() {
        for (i, it) in row.iter().enumerate() {
            match it {
                Item::New => stats.written += 1,
                Item::Reuse {
                    cur: g,
                    trig,
                    delay,
                } => {
                    let ck = cur_step(cur, *g);
                    let ci = *g - cur.steps.get(ck).map_or(0, |r| r.start);
                    if trig.is_some() || delay.is_some() {
                        stats.retimed += 1;
                    } else if ck == k && ci == i {
                        stats.unchanged += 1;
                    } else {
                        stats.moved += 1;
                    }
                }
            }
        }
    }
    let reused: HashSet<usize> = rows
        .iter()
        .flatten()
        .filter_map(|it| match it {
            Item::Reuse { cur, .. } => Some(*cur),
            Item::New => None,
        })
        .collect();
    stats.removed = cur.effects.len() - reused.len();
    let untouched = rows.len() == cur.tl.steps.len()
        && verb.iter().enumerate().all(|(k, v)| match v {
            Some(g) => cur.groups[*g].step == Some(k),
            None => rows[k].is_empty() && cur.tl.steps[k].is_empty(),
        })
        && drop.is_none_or(|d| !cur.bld_entries.iter().any(|b| b.spid == d));
    if untouched {
        return Ok((xml.to_string(), stats));
    }

    // Build groups in use after the change.
    let mut w = Writer {
        xml,
        cur,
        ids: Ids {
            next: cur.max_id.saturating_add(1),
        },
        groups: HashMap::new(),
        new_bld: Vec::new(),
        kinds: HashMap::new(),
        lead: None,
    };
    for it in rows.iter().flatten() {
        if let Item::Reuse { cur: g, .. } = it {
            let ce = &cur.effects[*g];
            let ck = cur_step(cur, *g);
            let old = &cur.tl.steps[ck][*g - cur.steps[ck].start];
            if let (Some(grp), Some(t)) = (ce.grp, old.target.as_ref()) {
                w.groups
                    .entry((t.spid().to_string(), grp))
                    .or_default()
                    .push(GrpUse {
                        paras: !matches!(t, Target::Shape(_)),
                        class: old.class_str().to_string(),
                        preset: old.preset,
                    });
            }
        }
    }
    let has_effects = total > 0;
    let (cur_p, cur_a) = (cur.p.clone(), cur.a.clone());
    let (root_id, main_id) = if cur.timing.is_none() && has_effects {
        (Some(w.ids.take()?), w.ids.take()?.to_string())
    } else if cur.main_seq.is_none() && has_effects {
        (None, w.ids.take()?.to_string())
    } else {
        (None, cur.main_id.clone().unwrap_or_default())
    };
    let mut body = String::new();
    for (k, row) in rows.iter().enumerate() {
        if row.is_empty() {
            continue;
        }
        w.lead = lead_at(k);
        if let Some(g) = verb[k] {
            body.push_str(&xml[cur.groups[g].range.clone()]);
            continue;
        }
        let gid = w.ids.take()?.to_string();
        let mut inner = String::new();
        let mut tg: Option<(String, i64, String)> = None;
        let flush = |tg: &mut Option<(String, i64, String)>,
                     inner: &mut String,
                     w: &mut Writer|
         -> Result<(), Fail> {
            if let Some((id, t, effects)) = tg.take() {
                let t = t.to_string();
                inner.push_str(&stencil::container(
                    stencil::TIME_GROUP,
                    &mut w.ids,
                    &[
                        ("ID", id.as_str()),
                        ("T", t.as_str()),
                        ("BODY", effects.as_str()),
                    ],
                    (&cur_p, &cur_a),
                )?);
            }
            Ok(())
        };
        for (i, it) in row.iter().enumerate() {
            let e = ask.steps[k][i].clone();
            if i == 0 || e.trigger != Trigger::With {
                flush(&mut tg, &mut inner, &mut w)?;
                let id = w.ids.take()?.to_string();
                tg = Some((id, (e.start - e.delay).max(0), String::new()));
            }
            let text = match it {
                Item::Reuse {
                    cur: g,
                    trig,
                    delay,
                } => match w.reused(*g, *trig, *delay) {
                    Some(t) => t,
                    None => {
                        // No slot to set in place: rewritten from its stencil.
                        let mut e2 = e.clone();
                        complete(&mut e2, shapes, xml, w.lead.as_deref())?;
                        stats.retimed = stats.retimed.saturating_sub(1);
                        stats.written += 1;
                        w.new_effect(&e2)?
                    }
                },
                Item::New => w.new_effect(&e)?,
            };
            if let Some((_, _, effects)) = tg.as_mut() {
                effects.push_str(&text);
            }
        }
        flush(&mut tg, &mut inner, &mut w)?;
        let group = if k == 0 {
            stencil::container(
                stencil::ON_LOAD,
                &mut w.ids,
                &[
                    ("ID", gid.as_str()),
                    ("MAIN", main_id.as_str()),
                    ("BODY", inner.as_str()),
                ],
                (&cur_p, &cur_a),
            )?
        } else {
            stencil::container(
                stencil::CLICK,
                &mut w.ids,
                &[("ID", gid.as_str()), ("BODY", inner.as_str())],
                (&cur_p, &cur_a),
            )?
        };
        body.push_str(&group);
    }

    // The build list after the change.
    let used_before: HashSet<(String, u32)> = cur
        .effects
        .iter()
        .enumerate()
        .filter_map(|(i, ce)| {
            let ck = cur_step(cur, i);
            let old = cur.tl.steps.get(ck)?.get(i - cur.steps.get(ck)?.start)?;
            Some((old.target.as_ref()?.spid().to_string(), ce.grp?))
        })
        .chain(cur.inter_used.iter().cloned())
        .collect();
    let used_after: HashSet<(String, u32)> = w
        .groups
        .keys()
        .cloned()
        .chain(cur.inter_used.iter().cloned())
        .collect();
    let mut entries: Vec<(Option<(u64, u32)>, String)> = Vec::new();
    for b in &cur.bld_entries {
        let key = b.grp.map(|g| (b.spid.clone(), g));
        let gone = key
            .as_ref()
            .is_some_and(|k| used_before.contains(k) && !used_after.contains(k))
            || drop == Some(b.spid.as_str());
        if !gone {
            let sort = b.grp.and_then(|g| Some((b.spid.parse::<u64>().ok()?, g)));
            entries.push((sort, xml[b.range.clone()].to_string()));
        }
    }
    let mut new_bld = std::mem::take(&mut w.new_bld);
    new_bld.sort_by_key(|(k, _, _)| *k);
    for (key, _, text) in new_bld {
        if text.is_empty() {
            continue;
        }
        let at = entries
            .iter()
            .position(|(k, _)| k.is_some_and(|k| k > key))
            .unwrap_or(entries.len());
        entries.insert(at, (Some(key), text));
    }
    let bld_body: String = entries.iter().map(|(_, t)| t.as_str()).collect();
    let p = cur.p.clone();
    let bld_whole = if bld_body.is_empty() {
        String::new()
    } else {
        format!("<{p}bldLst>{bld_body}</{p}bldLst>")
    };

    let mut splices = Vec::new();
    let inter = !cur.tl.interactive.is_empty();
    match (&cur.timing, has_effects) {
        (None, false) => {}
        (None, true) => {
            let main = stencil::container(
                stencil::MAIN_SEQ,
                &mut w.ids,
                &[("ID", main_id.as_str()), ("BODY", body.as_str())],
                (&cur_p, &cur_a),
            )?;
            let root = root_id.unwrap_or(1).to_string();
            let tm = stencil::container(
                stencil::SKELETON,
                &mut w.ids,
                &[
                    ("ID", root.as_str()),
                    ("MAIN", main.as_str()),
                    ("BLD", bld_whole.as_str()),
                ],
                (&cur_p, &cur_a),
            )?;
            splices.push(Splice::insert(cur.timing_at, tm));
        }
        (Some(tm), false) if !inter => splices.push(Splice::new(tm.clone(), "")),
        (Some(_), _) => {
            match (&cur.main_seq, &cur.main_list, has_effects) {
                (Some(seq), _, false) => splices.push(Splice::new(seq.clone(), "")),
                (Some(_), Some(list), true) => splices.push(Splice::new(list.clone(), body)),
                (Some(seq), None, true) => {
                    // A main sequence with no child list: written anew.
                    let main = stencil::container(
                        stencil::MAIN_SEQ,
                        &mut w.ids,
                        &[("ID", main_id.as_str()), ("BODY", body.as_str())],
                        (&cur_p, &cur_a),
                    )?;
                    splices.push(Splice::new(seq.clone(), main));
                }
                (None, _, true) => {
                    let at = cur.root_list_start.ok_or_else(|| {
                        Fail::Bad("the slide's animation has no root to add to: change it in PowerPoint's Animation Pane".into())
                    })?;
                    let main = stencil::container(
                        stencil::MAIN_SEQ,
                        &mut w.ids,
                        &[("ID", main_id.as_str()), ("BODY", body.as_str())],
                        (&cur_p, &cur_a),
                    )?;
                    splices.push(Splice::insert(at, main));
                }
                (None, _, false) => {}
            }
            match (&cur.bld, bld_body.is_empty()) {
                (Some((r, _)), true) => splices.push(Splice::new(r.clone(), "")),
                (Some((_, Some(c))), false) => splices.push(Splice::new(c.clone(), bld_body)),
                (Some((r, None)), false) => splices.push(Splice::new(r.clone(), bld_whole)),
                (None, false) => {
                    let at = cur.tnlst_end.ok_or_else(|| {
                        Fail::Bad("the slide's animation has no time list: change it in PowerPoint's Animation Pane".into())
                    })?;
                    splices.push(Splice::insert(at, bld_whole));
                }
                (None, true) => {}
            }
        }
    }
    let out = edit::splice(xml, splices).map_err(Fail::Bad)?;
    Ok((out, stats))
}

/// The read-back: the written slide must print the asked main sequence and
/// the slide's own interactive sequences.
fn check_back(
    out: &str,
    shapes: &[ShapeInfo],
    ask: &Timeline,
    inter: &[timing::Interactive],
) -> Result<Timeline, Fail> {
    let got = timeline_of(out)?;
    if let Some(code) = got.skipped {
        return Err(Fail::Bad(format!(
            "nothing was written: the slide's animation would not read back ({})",
            timing::skipped_reason(code)
        )));
    }
    let names = names_of(shapes);
    let mut want = Timeline {
        transition: None,
        steps: ask.steps.clone(),
        interactive: inter.to_vec(),
        skipped: None,
    };
    if want.steps.is_empty() {
        want.steps.push(Vec::new());
    }
    let mut have = got.clone();
    have.transition = None;
    let a = timing::render(&want, &names);
    let b = timing::render(&have, &names);
    if a != b {
        let n = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let asked = a.get(n).map_or("(nothing)".to_string(), |l| read_cut(l));
        let wrote = b.get(n).map_or("(nothing)".to_string(), |l| read_cut(l));
        return Err(Fail::Bad(format!(
            "nothing was written: the result would read back differently at line {}: asked {asked}, it would read {wrote}",
            n + 1
        )));
    }
    Ok(got)
}

fn read_cut(l: &str) -> String {
    let s: String = l.chars().take(200).collect();
    if l.chars().count() > 200 {
        format!("\"{s}…\"")
    } else {
        format!("\"{s}\"")
    }
}

// ---- transitions ----

/// A transition text read (`fade 0.7s`, `transition: fade 0.7s`), None for
/// `none`.
fn parse_transition(text: &str) -> Result<Option<Transition>, Fail> {
    let t = text.trim();
    if t.len() > EFFECT_TEXT_MAX {
        return Err(Fail::Bad("a transition is one short line".into()));
    }
    let t = t.strip_prefix("transition:").unwrap_or(t).trim();
    if t == "none" || t.starts_with("none ") {
        return Ok(None);
    }
    if t.contains('\n') {
        return Err(Fail::Bad("a transition is one line".into()));
    }
    let tl = timing::parse_text(&format!("transition: {t}"))
        .map_err(|e| Fail::Bad(format!("transition: {}", e.trim_start_matches("line 1: "))))?;
    Ok(tl.transition)
}

/// The transition kinds the writer has PowerPoint's save of.
pub(crate) const WRITTEN_TRANSITIONS: &str =
    "fade, fade-black, cut, cut-black, push, wipe, cover, pull, split, randomBar, zoom, checker, morph";

fn transition_xml(t: &Transition, p: &str) -> Result<String, Fail> {
    if !t.advance_on_click {
        return Err(Fail::Bad(
            "a transition that does not advance on a click can't be written yet: set it in PowerPoint's Transitions tab".into(),
        ));
    }
    if t.dur > timing::TEXT_TIME_MAX {
        return Err(Fail::Bad("a transition takes at most an hour".into()));
    }
    // Kinds the corpus holds no save of are refused before their options.
    match (t.kind.as_str(), t.element.as_deref()) {
        ("other", Some(e)) => {
            return Err(Fail::Bad(format!(
                "the {e} transition can't be written yet: set it in PowerPoint's Transitions tab"
            )))
        }
        ("other", None) => {
            return Err(Fail::Bad(
                "this transition can't be written yet: set it in PowerPoint's Transitions tab".into(),
            ))
        }
        (k, _)
            if timing::TRANSITION_KINDS.contains(&k)
                && !WRITTEN_TRANSITIONS.split(", ").any(|w| w == k) =>
        {
            return Err(Fail::Bad(format!(
                "the {k} transition can't be written yet (no corpus deck holds PowerPoint's save of it): set it in PowerPoint's Transitions tab, or write one of {WRITTEN_TRANSITIONS}"
            )))
        }
        _ => {}
    }
    // The `dir` values PowerPoint saves for each kind (README, What
    // PowerPoint does): absent is the element's default (push, wipe, cover
    // and uncover from the left; split and box out; random bars across).
    let dir = match (t.kind.as_str(), t.dir.as_deref()) {
        (_, None) => String::new(),
        ("push" | "wipe", Some(d @ ("l" | "r" | "u" | "d"))) => format!(" dir=\"{d}\""),
        ("push" | "wipe", Some(d)) => {
            return Err(Fail::Bad(format!(
                "dir={d}: push and wipe go dir=l, r, u or d"
            )))
        }
        ("cover" | "pull", Some(d @ ("l" | "r" | "u" | "d" | "lu" | "ru" | "ld" | "rd"))) => {
            format!(" dir=\"{d}\"")
        }
        ("cover" | "pull", Some(d)) => {
            return Err(Fail::Bad(format!(
                "dir={d}: cover and pull go dir=l, r, u, d, lu, ru, ld or rd"
            )))
        }
        ("split" | "zoom", Some("in")) => " dir=\"in\"".to_string(),
        ("split" | "zoom", Some(d)) => {
            return Err(Fail::Bad(format!(
                "dir={d}: {} goes dir=in, or no dir for out",
                t.kind
            )))
        }
        ("randomBar", Some("vert")) => " dir=\"vert\"".to_string(),
        ("randomBar", Some(d)) => {
            return Err(Fail::Bad(format!(
                "dir={d}: randomBar goes dir=vert, or no dir for horizontal bars"
            )))
        }
        // `p:checker` has `dir` (horz, vert), but no corpus deck holds
        // PowerPoint's save of one with it.
        ("checker", Some(d)) => {
            return Err(Fail::Bad(format!(
                "dir={d}: the corpus holds no save of a checker with a direction: write checker with no dir (across), or set its direction in PowerPoint's Transitions tab"
            )))
        }
        (k, Some(_)) => return Err(Fail::Bad(format!("{k} has no dir"))),
    };
    let orient = match (t.kind.as_str(), t.orient.as_deref()) {
        (_, None) => String::new(),
        ("split", Some("vert")) => " orient=\"vert\"".to_string(),
        ("split", Some(o)) => {
            return Err(Fail::Bad(format!(
                "orient={o}: split goes orient=vert, or no orient for horizontal"
            )))
        }
        (k, Some(_)) => return Err(Fail::Bad(format!("{k} has no orient"))),
    };
    let adv = t
        .advance_after
        .map_or(String::new(), |a| format!(" advTm=\"{a}\""));
    let dur = t.dur.to_string();
    let mut ids = Ids { next: 0 };
    if t.kind == "morph" {
        let opt = t.morph.as_deref().unwrap_or("byObject");
        return stencil::container(
            stencil::MORPH,
            &mut ids,
            &[("DUR", dur.as_str()), ("ADV", adv.as_str()), ("OPT", opt)],
            (p, "a:"),
        );
    }
    // Each as the corpus holds it: transitions.pptx (slide 2 fade, 3 fade
    // through black, 4 and 5 push, 6 wipe, 7 cut, 8 checker) and
    // transition-kinds.pptx (2 cover, 3 uncover (pull), 4-7 split, 8 cut
    // through black, 9 random bars, 10 and 11 box (zoom)). `orient` before
    // `dir`, as PowerPoint wrote `p:split`.
    let el = match (t.kind.as_str(), t.element.as_deref()) {
        ("fade", _) => format!("<{p}fade/>"),
        ("fade-black", _) => format!("<{p}fade thruBlk=\"1\"/>"),
        ("cut", _) => format!("<{p}cut/>"),
        ("cut-black", _) => format!("<{p}cut thruBlk=\"1\"/>"),
        ("checker", _) => format!("<{p}checker/>"),
        (k @ ("push" | "wipe" | "cover" | "pull" | "split" | "randomBar" | "zoom"), _) => {
            format!("<{p}{k}{orient}{dir}/>")
        }
        (k, _) => {
            return Err(Fail::Bad(format!(
                "transition {k} can't be written: {WRITTEN_TRANSITIONS}, or none"
            )))
        }
    };
    // PowerPoint writes a transition of 1 s as `spd="slow"` alone, with no
    // `p14:dur` and so no p14 Choice (transition-kinds.pptx).
    stencil::container(
        if t.dur == 1000 {
            stencil::TRANSITION_1S
        } else {
            stencil::TRANSITION
        },
        &mut ids,
        &[
            ("DUR", dur.as_str()),
            ("ADV", adv.as_str()),
            ("EL", el.as_str()),
        ],
        (p, "a:"),
    )
}

/// The slide with its transition replaced (None: removed).
fn put_transition(xml: &str, t: Option<&Transition>) -> Result<String, Fail> {
    let doc = doc_of(xml)?;
    let sld = doc.root_element();
    let p = edit::prefix(sld, edit::NS_P);
    let holds = |c: Node, name: &str| {
        c.tag_name().name() == name
            || (c.tag_name().name() == "AlternateContent"
                && c.children()
                    .filter(|b| b.is_element())
                    .any(|b| el(b, name).is_some()))
    };
    let kids: Vec<Node> = sld.children().filter(|c| c.is_element()).collect();
    let old = kids
        .iter()
        .find(|c| holds(**c, "transition"))
        .map(|c| c.range());
    let new = match t {
        Some(t) => transition_xml(t, &p)?,
        None => String::new(),
    };
    let splice = match old {
        Some(r) => Splice::new(r, new),
        None if new.is_empty() => return Ok(xml.to_string()),
        None => {
            let at = kids
                .iter()
                .find(|c| holds(**c, "timing") || c.tag_name().name() == "extLst")
                .map(|c| c.range().start)
                .or_else(|| edit::content_end(xml, sld))
                .unwrap_or(xml.len());
            Splice::insert(at, new)
        }
    };
    edit::splice(xml, vec![splice]).map_err(Fail::Bad)
}

fn transition_line(t: Option<&Transition>) -> String {
    match t {
        Some(t) => timing::transition_text(t)
            .trim_start_matches("transition: ")
            .to_string(),
        None => "none".into(),
    }
}

/// The slide's transition set from its text (`morph by-object 1.5s`,
/// `fade 0.7s`, `none`), as `timing::transition_text` prints one. `from`:
/// the transition the agent read; another one there now is `Fail::Gone`.
pub fn set_transition(slide_xml: &str, text: &str, from: Option<&str>) -> Result<Wrote, Fail> {
    let now = timeline_of(slide_xml)?;
    let was = transition_line(now.transition.as_ref());
    if let Some(f) = from {
        let f = parse_transition(f)?;
        if transition_line(f.as_ref()) != was {
            return Err(Fail::Gone(format!(
                "its transition changed since you read it: it is now {was}"
            )));
        }
    }
    let asked = parse_transition(text)?;
    let want = transition_line(asked.as_ref());
    if want == was {
        return Ok(Wrote {
            xml: slide_xml.to_string(),
            line: format!("{want} (unchanged)"),
            notes: Vec::new(),
        });
    }
    let out = put_transition(slide_xml, asked.as_ref())?;
    let got = timeline_of(&out)?;
    if transition_line(got.transition.as_ref()) != want {
        return Err(Fail::Bad(format!(
            "nothing was written: the transition would read back as {}",
            transition_line(got.transition.as_ref())
        )));
    }
    if got.steps != now.steps || got.skipped != now.skipped {
        return Err(Fail::Bad(
            "nothing was written: the slide's animation would read differently".into(),
        ));
    }
    Ok(Wrote {
        xml: out,
        line: if asked.is_some() {
            format!("{want} (was {was})")
        } else {
            format!("removed (was {was})")
        },
        notes: Vec::new(),
    })
}

// ---- effects one at a time ----

/// One effect's text read: `(effect, had a trigger in front)`.
fn one_effect(text: &str) -> Result<(Effect, bool), Fail> {
    one_effect_bounded(text)?.map_err(|(m, _)| Fail::Bad(m))
}

/// A refusal and what it was about.
type Refusal = (String, Within);
type Read1 = Result<(Effect, bool), Refusal>;

/// One effect's text checked for size and read: the outer error is the
/// text's size or emptiness, the inner the text's own refusal.
fn one_effect_bounded(text: &str) -> Result<Read1, Fail> {
    let t = text.trim();
    if t.is_empty() {
        return Err(Fail::Bad(
            "no effect given: like click: fade-in #5 0.5s".into(),
        ));
    }
    if t.len() > EFFECT_TEXT_MAX || t.contains('\n') {
        return Err(Fail::Bad(
            "an effect is one short line, like click: fade-in #5 0.5s".into(),
        ));
    }
    // A `keep 2.3 with: …` line as deck_read prints it.
    let t = match t.strip_prefix("keep ") {
        Some(rest) => rest.split_once(' ').map_or(rest, |(_, r)| r),
        None => t,
    };
    Ok(one_effect_within(t))
}

/// `one_effect` on a trimmed line, a refusal with what it was about.
fn one_effect_within(t: &str) -> Result<(Effect, bool), (String, Within)> {
    let read = |s: &str| -> Result<Effect, (String, Within)> {
        let tl = timing::parse_text_within(&format!("1 click {s}"))
            .map_err(|(m, w)| (m.trim_start_matches("line 1: ").to_string(), w))?;
        match tl.steps.get(1).map(Vec::as_slice) {
            Some([e]) => Ok(e.clone()),
            _ => Err(("one effect at a time".into(), Within::Line)),
        }
    };
    match read(t) {
        Ok(e) => Ok((e, true)),
        Err(lead_err) => match read(&format!("click: {t}")) {
            Ok(e) => Ok((e, false)),
            // A line without a lead (`fade-in #5 50%`) is refused for what
            // follows its name, not for its missing trigger.
            Err(second) if !has_lead(t) => Err(second),
            Err(_) => Err(step_copied(t, &read).unwrap_or(lead_err)),
        },
    }
}

/// A line copied from deck_read with its step in front (`2 click: …`):
/// the step goes in `at`, the line starts with its trigger.
fn step_copied(
    t: &str,
    read: &dyn Fn(&str) -> Result<Effect, Refusal>,
) -> Option<(String, Within)> {
    let (n, rest) = t.split_once(' ')?;
    let rest = rest.trim();
    let k: usize =
        (n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit())).then(|| n.parse().ok())??;
    if !has_lead(rest) {
        return None;
    }
    Some(match read(rest) {
        Ok(e) => {
            let place = if e.trigger == Trigger::Click {
                format!(
                    "\"at\": \"{k}.1\" makes it click {k} (a click {k} there now comes after it)"
                )
            } else {
                format!("\"at\": {k} adds it at the end of {}", step_name(k))
            };
            let line = if rest.len() <= 120 {
                format!(": \"{rest}\"")
            } else {
                String::new()
            };
            (
                format!(
                    "{n}: the step goes in at, not in the line: {place}; the line starts with its trigger{line}"
                ),
                Within::Line,
            )
        }
        Err((m, within)) => (
            format!(
                "{n}: the step goes in at (\"at\": {k}), not in the line, which starts with its trigger; {m}"
            ),
            within,
        ),
    })
}

/// A line that gives its trigger or delay: it starts with one, or a `:`
/// ends a word before any path or quote.
fn has_lead(t: &str) -> bool {
    let head = t.split(['[', '"']).next().unwrap_or("");
    let first = head.split_whitespace().next().unwrap_or("");
    matches!(first, "click" | "with" | "after")
        || first.starts_with('+')
        || head.split_whitespace().any(|w| w.ends_with(':'))
}

/// `"2.1"` → (2, Some(1)), `"2"` → (2, None).
fn parse_at(at: &str) -> Result<(usize, Option<usize>), Fail> {
    let num = |v: &str| -> Option<usize> {
        (!v.is_empty() && v.len() <= 4 && v.bytes().all(|b| b.is_ascii_digit()))
            .then(|| v.parse().ok())?
    };
    let bad = || {
        Fail::Bad(format!(
            "at {at:?}: a click (\"2\", \"0\" for on-load) or click.effect (\"2.1\")"
        ))
    };
    match at.trim().split_once('.') {
        Some((k, i)) => {
            let i = num(i).filter(|i| *i >= 1).ok_or_else(bad)?;
            Ok((num(k).ok_or_else(bad)?, Some(i)))
        }
        None => Ok((num(at.trim()).ok_or_else(bad)?, None)),
    }
}

fn step_name(k: usize) -> String {
    if k == 0 {
        "on-load".into()
    } else {
        format!("click {k}")
    }
}

/// One effect added. `effect`: an effect as the timeline text writes it,
/// with its trigger (`click: fly-in from-left #5 ¶2 0.5s`, `with: fade-in
/// #7`). `at`: `"2.1"` puts it before click 2's effect 1, `"2"` at the end
/// of click 2, None in a new click at the end.
pub fn add_effect(
    slide_xml: &str,
    shapes: &[ShapeInfo],
    at: Option<&str>,
    effect: &str,
) -> Result<Wrote, Fail> {
    let cur = read_cur(slide_xml)?;
    let (e, _) = match one_effect_bounded(effect)? {
        Ok(got) => got,
        Err((m, within)) => return Err(refused(m, &within, effect, shapes, slide_xml, false)),
    };
    if e.as_keep() {
        return Err(refused(
            format!(
                "{} is outside the vocabulary Chimaera writes: a keep line stands for XML kept as it is and can't be added (leave it as deck_read printed it)",
                timing::cut(body_of(&seg_of(&e)).trim())
            ),
            &Within::Effect,
            effect,
            shapes,
            slide_xml,
            false,
        ));
    }
    let mut ask = cur.tl.clone();
    let clicks = ask.clicks();
    let click = e.trigger == Trigger::Click;
    let at = at
        .map(|a| {
            parse_at(a).map_err(|f| match f {
                Fail::Bad(m) => Fail::Bad(format!(
                    "{m}; or leave at out: a click effect opens a new click at the end, a with or after effect joins the last step"
                )),
                other => other,
            })
        })
        .transpose()?;
    let (k, i) = match at {
        None if click => (clicks + 1, 0),
        None => {
            let k = clicks;
            (k, ask.steps[k].len())
        }
        Some((k, None)) => {
            if k > clicks + 1 {
                return Err(Fail::Bad(format!(
                    "the slide has {clicks} click{}: at is at most \"{}\"",
                    if clicks == 1 { "" } else { "s" },
                    clicks + 1
                )));
            }
            if k == clicks + 1 {
                (k, 0)
            } else {
                (k, ask.steps[k].len())
            }
        }
        Some((k, Some(i))) => {
            let len = ask.steps.get(k).map(Vec::len);
            match len {
                Some(len) if i <= len + 1 => (k, i - 1),
                Some(len) => {
                    return Err(Fail::Bad(format!(
                        "{} has {len} effect{}: at is at most \"{k}.{}\"",
                        step_name(k),
                        if len == 1 { "" } else { "s" },
                        len + 1
                    )))
                }
                None if k == clicks + 1 && i == 1 => (k, 0),
                None => {
                    return Err(Fail::Bad(format!(
                        "the slide has {clicks} click{}: at is at most \"{}.1\"",
                        if clicks == 1 { "" } else { "s" },
                        clicks + 1
                    )))
                }
            }
        }
    };
    if !click && k > clicks {
        return Err(Fail::Bad(format!(
            "a {} effect joins a step that is there: at is at most \"{clicks}\"",
            e.trigger.word()
        )));
    }
    // Where it goes: a click opens click k when it lands at a step's start.
    let opens = click && k >= 1 && (k > clicks || i == 0);
    let label = if opens {
        ask.steps.insert(k, vec![e]);
        format!("{k}.1")
    } else {
        if click {
            return Err(Fail::Bad(if k == 0 {
                "the on-load step has no click: give at a click (\"1\", or \"1.1\" for a new first click)".to_string()
            } else {
                format!("a click starts its own step: use at \"{k}.1\" for a new click {k}, or \"{}\" for one after it", k + 1)
            }));
        }
        if k >= 1 && i == 0 {
            return Err(Fail::Bad(format!(
                "click {k} starts with its click: insert after it, at \"{k}.2\""
            )));
        }
        ask.steps[k].insert(i, e);
        format!("{k}.{}", i + 1)
    };
    let inter = cur.tl.interactive.clone();
    let (out, mut stats) = write_main_read(slide_xml, &cur, shapes, &mut ask, None, false)?;
    check_back(&out, shapes, &ask, &inter)?;
    let names = names_of(shapes);
    let (k, i) = parse_at(&label)?;
    let added = ask
        .steps
        .get(k)
        .and_then(|s| s.get(i.unwrap_or(1) - 1))
        .map(|e| shown(e, &names))
        .unwrap_or_default();
    let after = Timeline {
        steps: ask.steps.clone(),
        ..Timeline::default()
    };
    Ok(Wrote {
        xml: out,
        line: format!("effect {label} added: {added}; {}", count_line(&after)),
        notes: std::mem::take(&mut stats.notes),
    })
}

/// The effect at `at` (`"2.1"`) removed. `from`: that effect's text as the
/// agent read it; another effect there now is `Fail::Gone`.
pub fn remove_effect(
    slide_xml: &str,
    shapes: &[ShapeInfo],
    at: &str,
    from: Option<&str>,
) -> Result<Wrote, Fail> {
    let cur = read_cur(slide_xml)?;
    let (k, i) = parse_at(at)?;
    let Some(i) = i else {
        return Err(Fail::Bad(format!(
            "at {at:?}: name one effect, like \"{k}.1\" (remove a whole click effect by effect, or use set_timeline)"
        )));
    };
    let names = names_of(shapes);
    let Some(old) = cur.tl.steps.get(k).and_then(|s| s.get(i - 1)).cloned() else {
        return Err(Fail::Gone(format!(
            "{} has no effect {i}: the slide has {} now",
            step_name(k),
            count_line(&cur.tl)
        )));
    };
    if let Some(f) = from {
        let (fe, lead) = one_effect(f)?;
        let a = seg_of(&fe);
        let b = seg_of(&old);
        let same = if lead {
            a == b
        } else {
            body_of(&a) == body_of(&b)
        };
        if !same {
            return Err(Fail::Gone(format!(
                "effect {k}.{i} is now {}",
                shown(&old, &names)
            )));
        }
    }
    let mut ask = cur.tl.clone();
    ask.steps[k].remove(i - 1);
    let mut notes = Vec::new();
    if k >= 1 && i == 1 {
        if let Some(next) = ask.steps[k].first_mut() {
            if next.trigger != Trigger::Click {
                next.trigger = Trigger::Click;
                notes.push(format!(
                    "{} now starts with what was its second effect, on the click",
                    step_name(k)
                ));
            }
        }
    }
    if k >= 1 && ask.steps[k].is_empty() {
        ask.steps.remove(k);
    }
    let inter = cur.tl.interactive.clone();
    let (out, _) = write_main_read(slide_xml, &cur, shapes, &mut ask, None, false)?;
    check_back(&out, shapes, &ask, &inter)?;
    let after = Timeline {
        steps: ask.steps.clone(),
        ..Timeline::default()
    };
    Ok(Wrote {
        xml: out,
        line: format!(
            "effect {k}.{i} removed ({}); {}",
            shown(&old, &names),
            count_line(&after)
        ),
        notes,
    })
}

/// The slide's whole timeline set from its text (what `deck_read` prints
/// for the slide, derived `=` lines ignored). `from`: the timeline the
/// agent read; another one there now is `Fail::Gone`.
pub fn set_timeline(
    slide_xml: &str,
    shapes: &[ShapeInfo],
    text: &str,
    from: Option<&str>,
) -> Result<Wrote, Fail> {
    if text.len() > TIMELINE_TEXT_MAX {
        return Err(Fail::Bad(format!(
            "the timeline text is {} KiB: at most {} KiB",
            text.len() >> 10,
            TIMELINE_TEXT_MAX >> 10
        )));
    }
    let cur = read_cur(slide_xml)?;
    let names = names_of(shapes);
    if let Some(f) = from {
        if f.len() > TIMELINE_TEXT_MAX {
            return Err(Fail::Bad("from is longer than any timeline".into()));
        }
        let read = timing::parse_text(f).map_err(|e| Fail::Bad(format!("from: {e}")))?;
        let same = step_items(&read) == cur.items
            && (read.transition.is_none()
                || read.transition.as_ref().map(timing::transition_text)
                    == cur.tl.transition.as_ref().map(timing::transition_text))
            && (read.interactive.is_empty()
                || timing::effect_items(&read) == timing::effect_items(&cur.tl));
        if !same {
            let now = timing::render_display(&cur.tl, &names, 30);
            return Err(Fail::Gone(format!(
                "its timeline changed since you read it; it is now:\n{}",
                if now.is_empty() {
                    "(no animation)".to_string()
                } else {
                    now.join("\n")
                }
            )));
        }
    }
    let mut ask = timing::parse_text_within(text)
        .map_err(|(m, within)| refused(m, &within, text, shapes, slide_xml, true))?;
    if !ask.interactive.is_empty() {
        let mine = Timeline {
            steps: vec![Vec::new()],
            interactive: ask.interactive.clone(),
            ..Timeline::default()
        };
        let theirs = Timeline {
            steps: vec![Vec::new()],
            interactive: cur.tl.interactive.clone(),
            ..Timeline::default()
        };
        if timing::effect_items(&mine) != timing::effect_items(&theirs) {
            return Err(Fail::Bad(
                "trigger lines (what clicking a shape plays) can't be changed here: leave them as deck_read printed them, or leave them out".into(),
            ));
        }
    }
    let mut xml = slide_xml.to_string();
    let mut tr_note = None;
    if let Some(t) = ask.transition.take() {
        let was = transition_line(cur.tl.transition.as_ref());
        let want = transition_line(Some(&t));
        if want != was {
            xml = put_transition(&xml, Some(&t))?;
            tr_note = Some(format!("transition {want} (was {was})"));
        }
    }
    let inter = cur.tl.interactive.clone();
    let (out, stats) = write_main(&xml, shapes, &mut ask, None, true)?;
    let got = check_back(&out, shapes, &ask, &inter)?;
    if let Some(n) = &tr_note {
        let want = n
            .trim_start_matches("transition ")
            .split(" (was")
            .next()
            .unwrap_or("");
        if transition_line(got.transition.as_ref()) != want {
            return Err(Fail::Bad(format!(
                "nothing was written: the transition would read back as {}",
                transition_line(got.transition.as_ref())
            )));
        }
    }
    let mut line = format!("timeline set: {}", stats.line(&ask));
    if let Some(n) = tr_note {
        line.push_str("; ");
        line.push_str(&n);
    }
    Ok(Wrote {
        xml: out,
        line,
        notes: stats.notes,
    })
}

/// The slide's XML without the effects (and build entries) that target
/// shape `spid`, for a shape being deleted; None when nothing targets it.
pub fn drop_shape(slide_xml: &str, spid: u32) -> Result<Option<String>, Fail> {
    let id = spid.to_string();
    let cur = read_cur(slide_xml)?;
    if cur.timing.is_none() {
        return Ok(None);
    }
    let hit_main: HashSet<usize> = cur
        .effects
        .iter()
        .enumerate()
        .filter(|(_, e)| e.spids.contains(&id))
        .map(|(i, _)| i)
        .collect();
    let hit_bld = cur.bld_entries.iter().any(|b| b.spid == id);
    let hit_inter = cur.tl.interactive.iter().any(|s| {
        s.trigger.as_deref() == Some(id.as_str())
            || s.clicks.iter().flatten().any(|e| {
                e.target.as_ref().is_some_and(|t| t.spid() == id)
                    || e.bhv
                        .iter()
                        .any(|b| b.target.as_ref().is_some_and(|t| t.spid() == id))
            })
    });
    if hit_main.is_empty() && !hit_bld && !hit_inter {
        return Ok(None);
    }
    let mut xml = slide_xml.to_string();
    if !hit_main.is_empty() || hit_bld {
        let mut ask = cur.tl.clone();
        ask.interactive.clear();
        let mut g = 0;
        for (k, step) in cur.tl.steps.iter().enumerate() {
            let mut kept = Vec::new();
            let mut lost_first = false;
            for (i, e) in step.iter().enumerate() {
                if hit_main.contains(&g) {
                    lost_first |= i == 0;
                } else {
                    kept.push(e.clone());
                }
                g += 1;
            }
            if k >= 1 && lost_first {
                // The rest of the click still plays on that click.
                if let Some(f) = kept.first_mut() {
                    f.trigger = Trigger::Click;
                }
            }
            ask.steps[k] = kept;
        }
        let first = ask.steps.remove(0);
        ask.steps.retain(|s| !s.is_empty());
        ask.steps.insert(0, first);
        let (out, _) = write_main(&xml, &[], &mut ask, Some(&id), false)?;
        let inter = cur.tl.interactive.clone();
        check_back(&out, &[], &ask, &inter)?;
        xml = out;
    }
    if hit_inter {
        xml = drop_interactive(&xml, &id)?;
    }
    Ok(Some(xml))
}

/// Interactive sequences without what plays on, or targets, shape `id`;
/// containers left empty go, and `p:timing` goes when nothing is left.
fn drop_interactive(xml: &str, id: &str) -> Result<String, Fail> {
    let doc = doc_of(xml)?;
    let sld = doc.root_element();
    let Some(tm) = sld
        .children()
        .find(|c| c.is_element() && c.has_tag_name((edit::NS_P, "timing")))
    else {
        return Ok(xml.to_string());
    };
    let root_list = el(tm, "tnLst")
        .into_iter()
        .flat_map(|l| els(l, "par"))
        .filter_map(|p| el(p, "cTn"))
        .find(|c| c.attribute("nodeType") == Some("tmRoot"))
        .and_then(|r| el(r, "childTnLst"));
    let Some(root_list) = root_list else {
        return Ok(xml.to_string());
    };
    let targets = |n: Node| {
        n.descendants()
            .filter(|d| d.tag_name().name() == "spTgt")
            .any(|d| d.attribute("spid") == Some(id))
    };
    // Whether a container keeps anything once what targets `id` is gone,
    // with the spans to cut.
    fn prune(
        n: Node,
        depth: usize,
        targets: &dyn Fn(Node) -> bool,
        cut: &mut Vec<Range<usize>>,
    ) -> bool {
        let Some(ctn) = el(n, "cTn") else { return true };
        if is_effect(ctn) {
            if targets(ctn) {
                cut.push(n.range());
                return false;
            }
            return true;
        }
        if depth > timing::NEST_MAX {
            return true;
        }
        let Some(list) = el(ctn, "childTnLst") else {
            return true;
        };
        let kids: Vec<Node> = list.children().filter(|c| is_container(*c)).collect();
        if kids.is_empty() {
            return true;
        }
        let mut local = Vec::new();
        let mut any = false;
        for k in kids {
            any |= prune(k, depth + 1, targets, &mut local);
        }
        if any {
            cut.extend(local);
            true
        } else {
            cut.push(n.range());
            false
        }
    }
    let mut cut = Vec::new();
    let mut left = 0;
    for seq in els(root_list, "seq") {
        let Some(ctn) = el(seq, "cTn") else { continue };
        if ctn.attribute("nodeType") != Some("interactiveSeq") {
            left += 1;
            continue;
        }
        let trig = el(ctn, "stCondLst")
            .into_iter()
            .flat_map(|l| els(l, "cond"))
            .filter(|c| c.attribute("evt") == Some("onClick"))
            .any(targets);
        if trig || !prune(seq, 1, &targets, &mut cut) {
            if trig {
                cut.push(seq.range());
            }
        } else {
            left += 1;
        }
    }
    // Only the outermost spans.
    cut.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    let mut outer: Vec<Range<usize>> = Vec::new();
    for r in cut {
        if outer.last().is_some_and(|o| o.end >= r.end) {
            continue;
        }
        outer.push(r);
    }
    let splices: Vec<Splice> = if left == 0 {
        vec![Splice::new(tm.range(), "")]
    } else {
        outer.into_iter().map(|r| Splice::new(r, "")).collect()
    };
    let out = edit::splice(xml, splices).map_err(Fail::Bad)?;
    let tl = timeline_of(&out)?;
    if tl.skipped.is_some() {
        return Err(Fail::Bad(
            "the slide's animation would not read back after removing the shape's effects".into(),
        ));
    }
    Ok(out)
}
