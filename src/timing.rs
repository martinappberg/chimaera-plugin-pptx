//! A slide's animation and transition as PowerPoint writes them
//! (`p:timing`, `p:transition`), read into the shared model of the timing
//! contract (`tests/fixtures/timing/README.md`, vendored from Chimaera): the
//! steps (step 0 runs when the slide appears, then one per click), each
//! effect with its trigger, start and duration in ms, PowerPoint's preset,
//! the vocabulary name, its target and what it sets visibility to; the
//! transition (Morph included); the state after each step. Also the
//! timeline as text (`render`) and that text read back (`parse_text`), the
//! format a later version will accept for writing; and the contract's
//! golden JSON (`golden_slide`). Pure: no host calls, never panics on
//! malformed XML — past a cap a slide reads as not animated, with a reason.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use chimaera_plugin_api::serde_json::{json, Map, Value};
use roxmltree::Node;

/// The viewer's caps (the contract's): past one, the slide is not animated.
pub const TIMING_MAX: usize = 512 << 10;
pub const EFFECTS_MAX: usize = 2_000;
pub const CLICKS_MAX: usize = 300;
pub const NEST_MAX: usize = 32;

const NS_P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const NS_P159: &str = "http://schemas.microsoft.com/office/powerpoint/2015/09/main";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Click,
    With,
    After,
}

impl Trigger {
    pub fn word(self) -> &'static str {
        match self {
            Trigger::Click => "click",
            Trigger::With => "with",
            Trigger::After => "after",
        }
    }
    fn from_word(w: &str) -> Option<Trigger> {
        match w {
            "click" => Some(Trigger::Click),
            "with" => Some(Trigger::With),
            "after" => Some(Trigger::After),
            _ => None,
        }
    }
}

/// What an effect animates. A character range, sub-shape or chart element
/// counts as its whole shape (the contract leaves them out on purpose).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    Shape(u32),
    /// A text box's background (`p:spTgt/p:bg`).
    Bg(u32),
    /// Paragraphs `st..=end`, numbered from 0 as PowerPoint does.
    Paras(u32, u32, u32),
}

impl Target {
    pub fn id(&self) -> u32 {
        match self {
            Target::Shape(i) | Target::Bg(i) | Target::Paras(i, _, _) => *i,
        }
    }

    /// The contract's string: `4`, `4:bg`, `4:p1-1`.
    pub fn key(&self) -> String {
        match self {
            Target::Shape(i) => i.to_string(),
            Target::Bg(i) => format!("{i}:bg"),
            Target::Paras(i, a, b) => format!("{i}:p{a}-{b}"),
        }
    }
}

/// A `style.visibility` set inside an effect: ms from the effect's start,
/// what it targets, and whether it shows (true) or hides.
#[derive(Debug, Clone, PartialEq)]
pub struct Vis {
    pub at: i64,
    pub target: Target,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub trigger: Trigger,
    /// The effect's own delay (ms), on top of when its group starts.
    pub delay: i64,
    /// Ms from the start of its step: the delays summed from the click
    /// group down to the effect.
    pub start: i64,
    /// Ms: its latest behaviour end, repeats included; 0 for an instant
    /// one; None when nothing in it ends (every behaviour `indefinite`).
    pub dur: Option<i64>,
    /// `presetClass` as written (`entr`, `exit`, `emph`, `path`, …).
    pub class: Option<String>,
    pub preset: u32,
    pub subtype: u32,
    /// The vocabulary name, or `other`.
    pub name: String,
    /// `top`, `right`, `bottom` or `left` for fly and wipe.
    pub dir: Option<&'static str>,
    /// The first target among its behaviours.
    pub target: Option<Target>,
    /// What it leaves visibility at: its last visibility set in time.
    pub sets: Option<bool>,
    /// A motion path, as PowerPoint writes it (on `path` effects).
    pub path: Option<String>,
    /// Its visibility sets, in document order (for the states).
    pub vis: Vec<Vis>,
    /// Its motion paths and their targets (for the states).
    pub motions: Vec<(Option<Target>, String)>,
}

impl Effect {
    /// Outside the vocabulary (or targeting no shape): kept exactly as
    /// PowerPoint wrote it.
    pub fn kept(&self) -> bool {
        self.name == "other" || self.target.is_none()
    }

    pub fn class_str(&self) -> &str {
        self.class.as_deref().unwrap_or("")
    }

    /// Where it ends in its step (None: it never ends).
    pub fn end(&self) -> Option<i64> {
        self.dur.map(|d| self.start + d)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    /// `none`, `fade`, `fade-black`, `push`, `wipe`, `cut`, `morph`, `other`.
    pub kind: String,
    /// For `other`: the element PowerPoint wrote (`checker`, `ripple`, …).
    pub element: Option<String>,
    /// The transition element's `dir` as written (`l`, `r`, `u`, `d`, …).
    pub dir: Option<String>,
    pub dur: i64,
    pub advance_after: Option<i64>,
    pub advance_on_click: bool,
    /// Morph's option: `byObject`, `byWord`, `byChar`.
    pub morph: Option<String>,
}

/// A sequence that plays when a shape is clicked: one entry per click on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Interactive {
    pub trigger: Option<u32>,
    pub clicks: Vec<Vec<Effect>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    pub transition: Option<Transition>,
    /// `steps[0]` runs when the slide appears; `steps[k]` is click k.
    pub steps: Vec<Vec<Effect>>,
    pub interactive: Vec<Interactive>,
    /// Why the animation was dropped (a cap, XML it couldn't use): the slide
    /// then plays as a plain slide (the contract's `approximate`).
    pub skipped: Option<String>,
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline {
            transition: None,
            steps: vec![Vec::new()],
            interactive: Vec::new(),
            skipped: None,
        }
    }
}

impl Timeline {
    pub fn clicks(&self) -> usize {
        self.steps.len().saturating_sub(1)
    }
    pub fn effects(&self) -> impl Iterator<Item = (usize, &Effect)> {
        self.steps
            .iter()
            .enumerate()
            .flat_map(|(k, s)| s.iter().map(move |e| (k, e)))
    }
    pub fn is_animated(&self) -> bool {
        self.steps.iter().any(|s| !s.is_empty()) || !self.interactive.is_empty()
    }
}

// ---- the vocabulary ----

/// PowerPoint's side subtypes for fly and wipe.
fn side(subtype: u32) -> Option<&'static str> {
    match subtype {
        1 => Some("top"),
        2 => Some("right"),
        4 => Some("bottom"),
        8 => Some("left"),
        _ => None,
    }
}

fn side_subtype(side: &str) -> Option<u32> {
    match side {
        "top" => Some(1),
        "right" => Some(2),
        "bottom" => Some(4),
        "left" => Some(8),
        _ => None,
    }
}

/// Entrance/exit presets by id: the stem of the name.
const ENTR: &[(u32, &str)] = &[
    (10, "fade"),
    (2, "fly"),
    (22, "wipe"),
    (23, "zoom"),
    (42, "float"),
    (16, "split"),
    (21, "wheel"),
    (6, "circle"),
    (4, "box"),
    (3, "blinds"),
    (9, "dissolve"),
];

const EMPH: &[(u32, &str)] = &[
    (6, "grow-shrink"),
    (8, "spin"),
    (9, "transparency"),
    (32, "teeter"),
    (1, "fill-color"),
    (24, "darken"),
];

/// The subtype PowerPoint writes for an effect's only variant (seen in the
/// corpus): the text says `/N` only when an effect has another.
fn usual_subtype(stem: &str) -> u32 {
    match stem {
        "zoom" | "circle" | "box" => 16,
        "split" => 21,
        "wheel" => 1,
        "blinds" => 10,
        _ => 0,
    }
}

fn stem(name: &str) -> &str {
    name.strip_suffix("-in")
        .or_else(|| name.strip_suffix("-out"))
        .unwrap_or(name)
}

fn has_sides(name: &str) -> bool {
    matches!(stem(name), "fly" | "wipe")
}

/// (class, preset, subtype) → (name, dir).
pub fn vocab(class: &str, preset: u32, subtype: u32) -> (String, Option<&'static str>) {
    match class {
        "entr" | "exit" => {
            let entr = class == "entr";
            if preset == 1 {
                return ((if entr { "appear" } else { "disappear" }).into(), None);
            }
            match ENTR.iter().find(|(p, _)| *p == preset) {
                Some((_, s)) => {
                    let name = format!("{s}-{}", if entr { "in" } else { "out" });
                    let dir = if has_sides(&name) {
                        side(subtype)
                    } else {
                        None
                    };
                    (name, dir)
                }
                None => ("other".into(), None),
            }
        }
        "emph" => match EMPH.iter().find(|(p, _)| *p == preset) {
            Some((_, n)) => ((*n).into(), None),
            None => ("other".into(), None),
        },
        "path" => ("path".into(), None),
        _ => ("other".into(), None),
    }
}

/// A vocabulary name → (class, preset); `path` keeps the preset it's given.
fn unvocab(name: &str) -> Option<(&'static str, u32)> {
    match name {
        "appear" => return Some(("entr", 1)),
        "disappear" => return Some(("exit", 1)),
        "path" => return Some(("path", 0)),
        _ => {}
    }
    if let Some((p, _)) = EMPH.iter().find(|(_, n)| *n == name) {
        return Some(("emph", *p));
    }
    let (s, class) = match name.strip_suffix("-in") {
        Some(s) => (s, "entr"),
        None => (name.strip_suffix("-out")?, "exit"),
    };
    ENTR.iter().find(|(_, n)| *n == s).map(|(p, _)| (class, *p))
}

fn sets_for(class: &str) -> Option<bool> {
    match class {
        "entr" => Some(true),
        "exit" => Some(false),
        _ => None,
    }
}

// ---- reading the XML ----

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

/// `mc:AlternateContent`: the first `mc:Choice` whose every `Requires`
/// prefix resolves to p14 or p159, else the `mc:Fallback`.
fn alternate<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    for c in els(n, "Choice") {
        let req: Vec<&str> = c
            .attribute("Requires")
            .unwrap_or("")
            .split_whitespace()
            .collect();
        if !req.is_empty()
            && req.iter().all(|p| {
                matches!(c.lookup_namespace_uri(Some(p)), Some(ns) if ns == NS_P14 || ns == NS_P159)
            })
        {
            return Some(c);
        }
    }
    el(n, "Fallback")
}

/// A child of the slide by name, directly or inside `mc:AlternateContent`.
fn slide_child<'a, 'i>(sld: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    for c in sld.children().filter(|c| c.is_element()) {
        match c.tag_name().name() {
            n if n == name => return Some(c),
            "AlternateContent" => {
                if let Some(found) = alternate(c).and_then(|b| el(b, name)) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn int(v: Option<&str>) -> Option<i64> {
    v?.trim().parse::<i64>().ok()
}

/// A time node's start delay: its first plain condition (no event) with a
/// number; never negative.
fn delay_of(ctn: Node) -> i64 {
    el(ctn, "stCondLst")
        .into_iter()
        .flat_map(|l| els(l, "cond"))
        .filter(|c| c.attribute("evt").is_none())
        .find_map(|c| int(c.attribute("delay")))
        .map_or(0, |d| d.max(0))
}

/// `dur` (None for indefinite), `repeatCount` (thousandths; None for
/// indefinite) and `autoRev` of a time node; a missing node runs 0 ms.
fn node_timing(ctn: Option<Node>) -> (Option<i64>, Option<i64>, bool) {
    let Some(c) = ctn else {
        return (Some(0), Some(1000), false);
    };
    let dur = match c.attribute("dur") {
        Some("indefinite") => None,
        d => Some(int(d).unwrap_or(0).max(0)),
    };
    let rep = match c.attribute("repeatCount") {
        Some("indefinite") => None,
        r => Some(int(r).unwrap_or(1000).max(0)),
    };
    (
        dur,
        rep,
        matches!(c.attribute("autoRev"), Some("1" | "true")),
    )
}

/// How long a node runs once started, repeats and reversal included.
fn span(dur: Option<i64>, rep: Option<i64>, auto_rev: bool) -> Option<i64> {
    let (d, r) = (dur?, rep?);
    let v = d as f64 * (r as f64 / 1000.0) * if auto_rev { 2.0 } else { 1.0 };
    Some(v.round() as i64)
}

/// The transition, from `p:transition`.
fn transition(t: Node) -> Transition {
    let p14 = int(t.attribute((NS_P14, "dur"))).filter(|d| *d >= 0);
    let dur = p14.unwrap_or(match t.attribute("spd").unwrap_or("fast") {
        "slow" => 1000,
        "med" => 750,
        _ => 500,
    });
    let kid = t
        .children()
        .filter(|c| c.is_element())
        .find(|c| !matches!(c.tag_name().name(), "sndAc" | "extLst"));
    let (kind, morph) = match kid {
        None => ("none".to_string(), None),
        Some(k) => match (k.tag_name().name(), k.tag_name().namespace()) {
            ("morph", Some(NS_P159)) => (
                "morph".to_string(),
                Some(k.attribute("option").unwrap_or("byObject").to_string()),
            ),
            ("fade", _) if matches!(k.attribute("thruBlk"), Some("1" | "true")) => {
                ("fade-black".into(), None)
            }
            (n @ ("fade" | "push" | "wipe" | "cut"), _) => (n.to_string(), None),
            _ => ("other".into(), None),
        },
    };
    Transition {
        element: (kind == "other")
            .then(|| kid.map(|k| k.tag_name().name().to_string()))
            .flatten(),
        kind,
        dir: kid.and_then(|k| k.attribute("dir")).map(str::to_string),
        dur,
        advance_after: int(t.attribute("advTm")),
        advance_on_click: !matches!(t.attribute("advClick"), Some("0" | "false")),
        morph,
    }
}

/// Whether a time node is an effect: PowerPoint marks it with a preset
/// class or an effect node type.
fn is_effect(ctn: Node) -> bool {
    ctn.attribute("presetClass").is_some()
        || matches!(
            ctn.attribute("nodeType"),
            Some("clickEffect" | "withEffect" | "afterEffect")
        )
}

/// `p:tgtEl` → a target: `spTgt` (or `inkTgt`) with its background or
/// paragraph range; anything finer counts as the whole shape.
fn target_in(tgt: Option<Node>) -> Option<Target> {
    let tgt = tgt?;
    let sp = el(tgt, "spTgt").or_else(|| el(tgt, "inkTgt"))?;
    let id: u32 = sp.attribute("spid")?.trim().parse().ok()?;
    if el(sp, "bg").is_some() {
        return Some(Target::Bg(id));
    }
    if let Some(r) = el(sp, "txEl").and_then(|t| el(t, "pRg")) {
        let st = int(r.attribute("st")).and_then(|v| u32::try_from(v).ok());
        let end = int(r.attribute("end")).and_then(|v| u32::try_from(v).ok());
        if let (Some(a), Some(b)) = (st, end) {
            return Some(Target::Paras(id, a, b));
        }
    }
    Some(Target::Shape(id))
}

const BEHAVIOURS: &[&str] = &[
    "set",
    "anim",
    "animEffect",
    "animScale",
    "animRot",
    "animMotion",
    "animClr",
    "cmd",
    "audio",
    "video",
];

struct Behaviour<'a, 'i> {
    node: Node<'a, 'i>,
    target: Option<Target>,
    /// Ms from the effect's start.
    at: i64,
    /// When it ends; None if never.
    end: Option<i64>,
}

/// The behaviours under an effect, flattened, each `at` relative to it.
fn behaviours<'a, 'i>(list: Option<Node<'a, 'i>>, base: i64, out: &mut Vec<Behaviour<'a, 'i>>) {
    let Some(list) = list else { return };
    for b in list.children().filter(|c| c.is_element()) {
        let name = b.tag_name().name();
        if is_container(b) {
            if let Some(ctn) = el(b, "cTn") {
                behaviours(el(ctn, "childTnLst"), base + delay_of(ctn), out);
            }
            continue;
        }
        if !BEHAVIOURS.contains(&name) {
            continue;
        }
        let cb = el(b, "cBhvr").or_else(|| el(b, "cMediaNode"));
        let ctn = cb.and_then(|c| el(c, "cTn"));
        let at = base + ctn.map_or(0, delay_of);
        let (dur, rep, rev) = node_timing(ctn);
        // A `set` of 1 ms is PowerPoint's instant: it ends where it starts.
        let end = if name == "set" && dur == Some(1) {
            Some(at)
        } else {
            span(dur, rep, rev).map(|s| at + s)
        };
        out.push(Behaviour {
            node: b,
            target: target_in(cb.and_then(|c| el(c, "tgtEl"))),
            at,
            end,
        });
    }
}

fn visibility(b: &Behaviour) -> Option<bool> {
    if b.node.tag_name().name() != "set" {
        return None;
    }
    let names_it = el(b.node, "cBhvr")
        .and_then(|c| el(c, "attrNameLst"))
        .into_iter()
        .flat_map(|l| els(l, "attrName"))
        .any(|a| a.text().map(str::trim) == Some("style.visibility"));
    if !names_it {
        return None;
    }
    match el(b.node, "to")
        .and_then(|t| t.children().find(|c| c.is_element()))
        .filter(|v| v.tag_name().name() == "strVal")
        .and_then(|v| v.attribute("val"))
    {
        Some("visible") => Some(true),
        Some("hidden") => Some(false),
        _ => None,
    }
}

fn effect(ctn: Node, start: i64, first: bool) -> Effect {
    let class = ctn.attribute("presetClass").map(str::to_string);
    let num = |a: &str| {
        int(ctn.attribute(a))
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0)
    };
    let (preset, subtype) = (num("presetID"), num("presetSubtype"));
    let trigger = match ctn.attribute("nodeType") {
        Some("clickEffect") => Trigger::Click,
        Some("afterEffect") => Trigger::After,
        Some("withEffect") => Trigger::With,
        _ if first => Trigger::Click,
        _ => Trigger::With,
    };
    let mut bs = Vec::new();
    behaviours(el(ctn, "childTnLst"), 0, &mut bs);
    let finite = bs.is_empty() || bs.iter().any(|b| b.end.is_some());
    let latest = bs.iter().filter_map(|b| b.end).fold(0, i64::max);
    let (_, rep, rev) = node_timing(Some(ctn));
    let dur = if finite {
        span(Some(latest), rep, rev)
    } else {
        None
    };
    let target = bs.iter().find_map(|b| b.target.clone());
    let mut sets = None;
    let mut set_at = i64::MIN;
    let mut vis = Vec::new();
    for b in &bs {
        if let Some(v) = visibility(b) {
            if b.at >= set_at {
                sets = Some(v);
                set_at = b.at;
            }
            if let Some(t) = b.target.clone().or_else(|| target.clone()) {
                vis.push(Vis {
                    at: b.at,
                    target: t,
                    visible: v,
                });
            }
        }
    }
    let (name, dir) = vocab(class.as_deref().unwrap_or(""), preset, subtype);
    let motions: Vec<(Option<Target>, String)> = bs
        .iter()
        .filter(|b| b.node.tag_name().name() == "animMotion")
        .filter_map(|b| {
            b.node
                .attribute("path")
                .map(|p| (b.target.clone().or_else(|| target.clone()), p.to_string()))
        })
        .collect();
    let path = if name == "path" {
        motions.first().map(|(_, p)| p.clone())
    } else {
        None
    };
    Effect {
        trigger,
        delay: delay_of(ctn),
        start,
        dur,
        class,
        preset,
        subtype,
        name,
        dir,
        target,
        sets,
        path,
        vis,
        motions,
    }
}

/// The effects under one click group, in document order, each started at
/// the summed delays on its path below the group.
fn click_group(group_ctn: Node) -> Vec<Effect> {
    fn visit(list: Option<Node>, offset: i64, out: &mut Vec<Effect>) {
        let Some(list) = list else { return };
        for n in list.children().filter(|c| is_container(*c)) {
            let Some(ctn) = el(n, "cTn") else { continue };
            let at = offset + delay_of(ctn);
            if is_effect(ctn) {
                let first = out.is_empty();
                out.push(effect(ctn, at, first));
            } else {
                visit(el(ctn, "childTnLst"), at, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(el(group_ctn, "childTnLst"), 0, &mut out);
    out
}

/// A sequence's click groups: its `cTn`'s child time nodes.
fn groups_of<'a, 'i>(seq_ctn: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    el(seq_ctn, "childTnLst")
        .into_iter()
        .flat_map(|l| l.children().filter(|c| is_container(*c)))
        .filter_map(|c| el(c, "cTn"))
        .collect()
}

/// Container nesting and effect count under `p:timing`, without recursion.
fn measure(tm: Node) -> (usize, usize) {
    let (mut depth, mut effects) = (0, 0);
    let mut stack = vec![(tm, 0usize)];
    while let Some((n, d)) = stack.pop() {
        let here = if is_container(n) { d + 1 } else { d };
        depth = depth.max(here);
        if n.is_element() && n.tag_name().name() == "cTn" && is_effect(n) {
            effects += 1;
        }
        for c in n.children().filter(|c| c.is_element()) {
            stack.push((c, here));
        }
    }
    (depth, effects)
}

fn timing(tm: Node) -> Result<(Vec<Vec<Effect>>, Vec<Interactive>), String> {
    let len = tm.range().len();
    if len > TIMING_MAX {
        return Err(format!(
            "its animation XML is {} KB, over the {} KB this reads",
            len >> 10,
            TIMING_MAX >> 10
        ));
    }
    let (depth, effects) = measure(tm);
    if depth > NEST_MAX {
        return Err(format!("its animation nests deeper than {NEST_MAX}"));
    }
    if effects > EFFECTS_MAX {
        return Err(format!("it has more than {EFFECTS_MAX} effects"));
    }
    let root = el(tm, "tnLst")
        .into_iter()
        .flat_map(|l| els(l, "par"))
        .filter_map(|p| el(p, "cTn"))
        .find(|c| c.attribute("nodeType") == Some("tmRoot"));
    let seqs: Vec<Node> = root
        .and_then(|r| el(r, "childTnLst"))
        .into_iter()
        .flat_map(|l| els(l, "seq"))
        .filter_map(|s| el(s, "cTn"))
        .collect();
    let mut steps: Vec<Vec<Effect>> = seqs
        .iter()
        .find(|c| c.attribute("nodeType") == Some("mainSeq"))
        .map(|m| groups_of(*m).into_iter().map(click_group).collect())
        .unwrap_or_default();
    // A first group that doesn't open with a click runs on entry (step 0);
    // otherwise nothing runs on entry and every group is a click.
    let starts_itself = steps
        .first()
        .and_then(|g| g.first())
        .is_some_and(|e| e.trigger != Trigger::Click);
    if !starts_itself {
        steps.insert(0, Vec::new());
    }
    if steps.len() - 1 > CLICKS_MAX {
        return Err(format!("it has more than {CLICKS_MAX} clicks"));
    }
    let interactive = seqs
        .iter()
        .filter(|c| c.attribute("nodeType") == Some("interactiveSeq"))
        .map(|c| Interactive {
            trigger: el(*c, "stCondLst")
                .into_iter()
                .flat_map(|l| els(l, "cond"))
                .filter(|cd| cd.attribute("evt") == Some("onClick"))
                .find_map(|cd| target_in(el(cd, "tgtEl")))
                .map(|t| t.id()),
            clicks: groups_of(*c).into_iter().map(click_group).collect(),
        })
        .collect();
    Ok((steps, interactive))
}

/// A slide's timeline from its root element (`p:sld`). Never panics: past
/// a cap, the slide plays as a plain slide with `skipped` saying why.
pub fn parse(sld: Node) -> Timeline {
    let mut tl = Timeline {
        transition: slide_child(sld, "transition").map(transition),
        ..Timeline::default()
    };
    if let Some(tm) = slide_child(sld, "timing") {
        match timing(tm) {
            Ok((steps, interactive)) => {
                tl.steps = steps;
                tl.interactive = interactive;
            }
            Err(why) => tl.skipped = Some(why),
        }
    }
    tl
}

// ---- states ----

/// The end point of a motion path (`M 0 0 L 0.25 0 E`), in slide fractions
/// (`Z` returns to the subpath's start).
pub fn path_end(path: &str) -> (f64, f64) {
    // Tokens: single letters and numbers, as the viewer splits them.
    let mut toks: Vec<String> = Vec::new();
    let mut num = String::new();
    for ch in path.chars() {
        if ch.is_ascii_digit()
            || ch == '.'
            || ((ch == '-' || ch == '+') && num.is_empty())
            || ((ch == '-' || ch == '+') && num.ends_with(['e', 'E']))
            || ((ch == 'e' || ch == 'E')
                && !num.is_empty()
                && num.chars().any(|c| c.is_ascii_digit()))
        {
            num.push(ch);
            continue;
        }
        if !num.is_empty() {
            toks.push(std::mem::take(&mut num));
        }
        if ch == '-' {
            num.push(ch);
        } else if ch.is_ascii_alphabetic() {
            toks.push(ch.to_string());
        }
    }
    if !num.is_empty() {
        toks.push(num);
    }
    let (mut x, mut y, mut sx, mut sy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut cmd = String::new();
    let mut i = 0;
    while i < toks.len() {
        let t = &toks[i];
        if t.len() == 1 && t.chars().all(|c| c.is_ascii_alphabetic()) {
            cmd = t.clone();
            i += 1;
            if cmd.eq_ignore_ascii_case("z") {
                x = sx;
                y = sy;
            }
            if cmd.eq_ignore_ascii_case("e") {
                break;
            }
            continue;
        }
        let arity = match cmd.to_ascii_uppercase().as_str() {
            "M" | "L" => 2,
            "C" => 6,
            _ => break,
        };
        let vals: Option<Vec<f64>> = (0..arity)
            .map(|k| toks.get(i + k).and_then(|v| v.parse::<f64>().ok()))
            .collect();
        let Some(v) = vals else { break };
        i += arity;
        let rel = cmd.chars().all(|c| c.is_ascii_lowercase());
        let (nx, ny) = (v[arity - 2], v[arity - 1]);
        if rel {
            x += nx;
            y += ny;
        } else {
            x = nx;
            y = ny;
        }
        if cmd.eq_ignore_ascii_case("m") {
            sx = x;
            sy = y;
        }
    }
    (x, y)
}

fn round4(v: f64) -> f64 {
    let r = (v * 10_000.0).round() / 10_000.0;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

/// The slide after each step: the targets not on screen (sorted as
/// strings) and each target's summed path offset.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub hidden: Vec<String>,
    pub moved: BTreeMap<String, (f64, f64)>,
}

/// Targets whose first visibility set (document order) is `visible`.
fn entering<'e>(steps: impl Iterator<Item = &'e Vec<Effect>>) -> BTreeSet<String> {
    let mut first: BTreeMap<String, bool> = BTreeMap::new();
    for step in steps {
        for e in step {
            for v in &e.vis {
                first.entry(v.target.key()).or_insert(v.visible);
            }
        }
    }
    first
        .into_iter()
        .filter(|(_, v)| *v)
        .map(|(k, _)| k)
        .collect()
}

pub fn states(tl: &Timeline) -> Vec<State> {
    let always: BTreeSet<String> = tl
        .interactive
        .iter()
        .flat_map(|i| entering(i.clicks.iter()))
        .collect();
    let mut hidden = entering(tl.steps.iter());
    let mut moved: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut out = Vec::new();
    for step in &tl.steps {
        // Within a step the sets apply in time order (ties: document order).
        let mut events: Vec<(i64, usize, String, bool)> = Vec::new();
        for e in step {
            for v in &e.vis {
                events.push((e.start + v.at, events.len(), v.target.key(), v.visible));
            }
        }
        events.sort_by_key(|(at, i, _, _)| (*at, *i));
        for (_, _, key, visible) in events {
            if visible {
                hidden.remove(&key);
            } else {
                hidden.insert(key);
            }
        }
        for e in step.iter().filter(|e| e.name == "path") {
            for (t, p) in &e.motions {
                let Some(t) = t else { continue };
                let (dx, dy) = path_end(p);
                let m = moved.entry(t.key()).or_insert((0.0, 0.0));
                m.0 += dx;
                m.1 += dy;
            }
        }
        out.push(State {
            hidden: hidden.union(&always).cloned().collect(),
            moved: moved
                .iter()
                .map(|(k, (x, y))| (k.clone(), (round4(*x), round4(*y))))
                .collect(),
        });
    }
    out
}

// ---- the golden JSON ----

fn effect_json(e: &Effect) -> Value {
    let mut m = Map::new();
    m.insert("trigger".into(), json!(e.trigger.word()));
    m.insert("start".into(), json!(e.start));
    m.insert("dur".into(), json!(e.dur));
    m.insert("class".into(), json!(e.class));
    m.insert("preset".into(), json!(e.preset));
    m.insert("subtype".into(), json!(e.subtype));
    m.insert("effect".into(), json!(e.name));
    m.insert("dir".into(), json!(e.dir));
    m.insert("target".into(), json!(e.target.as_ref().map(Target::key)));
    m.insert(
        "sets".into(),
        json!(e.sets.map(|v| if v { "visible" } else { "hidden" })),
    );
    if e.name == "path" {
        m.insert("path".into(), json!(e.path));
    }
    Value::Object(m)
}

/// One slide in the contract's golden format.
pub fn golden_slide(part: &str, id: u32, tl: &Timeline) -> Value {
    let transition = tl.transition.as_ref().map(|t| {
        json!({
            "kind": t.kind,
            "dir": t.dir,
            "dur": t.dur,
            "advanceAfter": t.advance_after,
            "advanceOnClick": t.advance_on_click,
            "morph": t.morph,
        })
    });
    let steps: Vec<Value> = tl
        .steps
        .iter()
        .map(|s| Value::Array(s.iter().map(effect_json).collect()))
        .collect();
    let states: Vec<Value> = states(tl)
        .into_iter()
        .map(|s| {
            let moved: Map<String, Value> = s
                .moved
                .into_iter()
                .map(|(k, (x, y))| (k, json!([x, y])))
                .collect();
            json!({"hidden": s.hidden, "moved": moved})
        })
        .collect();
    let mut out = json!({
        "part": part,
        "id": id,
        "transition": transition,
        "steps": steps,
        "states": states,
        "interactive": tl.interactive.len(),
    });
    if let Some(why) = &tl.skipped {
        out["approximate"] = json!(why);
    }
    out
}

// ---- the timeline as text ----

/// Ms as seconds: `500` → `0.5`, `2000` → `2`.
pub fn secs(ms: i64) -> String {
    let neg = ms < 0;
    let ms = ms.unsigned_abs();
    let mut s = format!("{}.{:03}", ms / 1000, ms % 1000);
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if neg {
        format!("-{s}")
    } else {
        s
    }
}

fn parse_secs(t: &str) -> Option<i64> {
    let t = t.strip_suffix('s')?;
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let v = (t.parse::<f64>().ok()? * 1000.0).round() as i64;
    Some(if neg { -v } else { v })
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\""))
}

fn delay_text(d: i64) -> String {
    match d {
        0 => String::new(),
        d if d > 0 => format!(" +{}s", secs(d)),
        d => format!(" {}s", secs(d)),
    }
}

struct Printer<'a> {
    names: &'a dyn Fn(u32) -> Option<String>,
    named: HashSet<u32>,
}

impl Printer<'_> {
    /// `#5 "Body"` the first time an id appears on the slide, `#5` after.
    fn shape(&mut self, id: u32) -> String {
        let mut s = format!("#{id}");
        if self.named.insert(id) {
            if let Some(n) = (self.names)(id).filter(|n| !n.is_empty()) {
                s.push(' ');
                s.push_str(&quote(&n));
            }
        }
        s
    }

    fn effect(&mut self, e: &Effect) -> String {
        let mut s;
        if e.kept() {
            // `entr 25/0 #7 "Boomerang"`: its class and preset numbers as written.
            let class = match e.class_str() {
                "" => "none",
                c => c,
            };
            s = format!("{class} {}/{}", e.preset, e.subtype);
            if let Some(p) = &e.path {
                s.push_str(&format!(" [{p}]"));
            }
            s.push(' ');
            s.push_str(&self.target(e.target.as_ref()));
        } else {
            s = e.name.clone();
            if e.name == "path" && e.preset != 0 {
                s.push_str(&format!(":{}", e.preset));
            }
            let st = stem(&e.name);
            if has_sides(&e.name) {
                if e.dir.is_none() {
                    s.push_str(&format!("/{}", e.subtype));
                }
            } else if e.subtype != usual_subtype(st) {
                s.push_str(&format!("/{}", e.subtype));
            }
            if let Some(d) = e.dir {
                s.push_str(if e.class_str() == "exit" {
                    " to-"
                } else {
                    " from-"
                });
                s.push_str(d);
            }
            if let Some(p) = &e.path {
                s.push_str(&format!(" [{p}]"));
            }
            s.push(' ');
            s.push_str(&self.target(e.target.as_ref()));
        }
        match e.dur {
            None => s.push_str(" indefinite"),
            Some(0) => {}
            Some(d) => s.push_str(&format!(" {}s", secs(d))),
        }
        s
    }

    fn target(&mut self, t: Option<&Target>) -> String {
        match t {
            None => "#none".to_string(),
            Some(Target::Shape(id)) => self.shape(*id),
            Some(Target::Bg(id)) => format!("{} ¶bg", self.shape(*id)),
            Some(Target::Paras(id, a, b)) => {
                let sh = self.shape(*id);
                if a == b {
                    format!("{sh} ¶{}", a + 1)
                } else {
                    format!("{sh} ¶{}-{}", a + 1, b + 1)
                }
            }
        }
    }

    /// A step's line: `1 click: … ; with: … ; after +0.2s: …`.
    fn line(&mut self, head: &str, default: Trigger, effects: &[&Effect]) -> String {
        let mut s = String::from(head);
        for (i, e) in effects.iter().enumerate() {
            if i == 0 {
                if e.trigger != default {
                    s.push(' ');
                    s.push_str(e.trigger.word());
                }
            } else {
                s.push_str(" ; ");
                s.push_str(e.trigger.word());
            }
            s.push_str(&delay_text(e.delay));
            s.push_str(": ");
            s.push_str(&self.effect(e));
        }
        s
    }
}

pub fn transition_text(t: &Transition) -> String {
    let mut s = format!("transition: {}", t.kind);
    if let Some(e) = &t.element {
        s.push_str(&format!(":{e}"));
    }
    if let Some(d) = &t.dir {
        s.push_str(&format!(" {d}"));
    }
    if let Some(m) = &t.morph {
        s.push_str(match m.as_str() {
            "byWord" => " by-word",
            "byChar" => " by-char",
            _ => " by-object",
        });
    }
    s.push_str(&format!(" {}s", secs(t.dur)));
    if let Some(a) = t.advance_after {
        s.push_str(&format!(" after {}s", secs(a)));
    }
    if !t.advance_on_click {
        s.push_str(" no-click");
    }
    s
}

/// The timeline as text, one line each: the transition, the steps (with
/// `keep` lines for effects outside the vocabulary, addressed
/// `step.index`), and `trigger` lines for what a shape's click plays.
/// `names` gives a shape's name, printed the first time its id appears.
pub fn render(tl: &Timeline, names: &dyn Fn(u32) -> Option<String>) -> Vec<String> {
    let mut p = Printer {
        names,
        named: HashSet::new(),
    };
    let mut out = Vec::new();
    if let Some(t) = &tl.transition {
        out.push(transition_text(t));
    }
    for (k, step) in tl.steps.iter().enumerate() {
        let (head, default) = if k == 0 {
            ("on-load".to_string(), Trigger::With)
        } else {
            (format!("{k} click"), Trigger::Click)
        };
        let shown: Vec<&Effect> = step.iter().filter(|e| !e.kept()).collect();
        if !shown.is_empty() {
            out.push(p.line(&head, default, &shown));
        }
        for (i, e) in step.iter().enumerate().filter(|(_, e)| e.kept()) {
            let mut s = format!("keep {k}.{} {}", i + 1, e.trigger.word());
            s.push_str(&delay_text(e.delay));
            s.push_str(": ");
            s.push_str(&p.effect(e));
            out.push(s);
        }
    }
    for i in &tl.interactive {
        let who = match i.trigger {
            Some(id) => p.shape(id),
            None => "#?".to_string(),
        };
        for click in &i.clicks {
            let all: Vec<&Effect> = click.iter().collect();
            if all.is_empty() {
                continue;
            }
            out.push(p.line(&format!("trigger {who}"), Trigger::Click, &all));
        }
    }
    out
}

// ---- reading the text back ----

struct Cursor<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Cursor<'a> {
    fn ws(&mut self) {
        while self.s[self.i..].starts_with(' ') || self.s[self.i..].starts_with('\t') {
            self.i += 1;
        }
    }
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }
    fn eat(&mut self, p: &str) -> bool {
        self.ws();
        if self.rest().starts_with(p) {
            self.i += p.len();
            true
        } else {
            false
        }
    }
    /// The next word, up to a space, `:` or `;` (and not across a quote).
    fn word(&mut self) -> &'a str {
        self.ws();
        let r = self.rest();
        let end = r
            .find(|c: char| c.is_whitespace() || c == ':' || c == ';')
            .unwrap_or(r.len());
        self.i += end;
        &r[..end]
    }
    /// The next word up to a space or `;` (an effect's name may hold `:`).
    fn token(&mut self) -> &'a str {
        self.ws();
        let r = self.rest();
        let end = r
            .find(|c: char| c.is_whitespace() || c == ';')
            .unwrap_or(r.len());
        self.i += end;
        &r[..end]
    }
    fn peek_word(&mut self) -> &'a str {
        let save = self.i;
        let w = self.word();
        self.i = save;
        w
    }
    fn quoted(&mut self) -> Result<String, String> {
        let mut out = String::new();
        let mut chars = self.rest().char_indices();
        chars.next(); // the opening quote
        let mut esc = false;
        for (at, c) in chars {
            if esc {
                out.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                self.i += at + 1;
                return Ok(out);
            } else {
                out.push(c);
            }
        }
        Err("a name's quote isn't closed".into())
    }
}

/// `+0.2s` / `-0.1s` after a trigger word.
fn lead(c: &mut Cursor, default: Trigger) -> Result<(Trigger, i64), String> {
    let mut trig = default;
    let mut delay = 0;
    loop {
        let w = c.peek_word();
        if let Some(t) = Trigger::from_word(w) {
            trig = t;
            c.word();
        } else if (w.starts_with('+') || w.starts_with('-')) && w.ends_with('s') {
            delay = parse_secs(w).ok_or_else(|| format!("{w}: not a delay like +0.2s"))?;
            c.word();
        } else {
            break;
        }
    }
    if !c.eat(":") {
        return Err(format!("expected `:` at \"{}\"", c.rest()));
    }
    Ok((trig, delay))
}

fn target_word(w: &str) -> Result<Option<Target>, String> {
    if w == "#none" {
        return Ok(None);
    }
    let id = w
        .strip_prefix('#')
        .and_then(|v| v.parse::<u32>().ok())
        .ok_or_else(|| format!("{w}: a shape is #id"))?;
    Ok(Some(Target::Shape(id)))
}

fn is_numbers(w: &str) -> bool {
    w.split_once('/').is_some_and(|(a, b)| {
        !a.is_empty()
            && !b.is_empty()
            && a.chars().all(|c| c.is_ascii_digit())
            && b.chars().all(|c| c.is_ascii_digit())
    })
}

fn effect_text(c: &mut Cursor, trigger: Trigger, delay: i64) -> Result<Effect, String> {
    let head = c.token();
    if head.is_empty() {
        return Err(format!("no effect at \"{}\"", c.rest()));
    }
    let mut e = Effect {
        trigger,
        delay,
        start: 0,
        dur: Some(0),
        class: None,
        preset: 0,
        subtype: 0,
        name: String::new(),
        dir: None,
        target: None,
        sets: None,
        path: None,
        vis: Vec::new(),
        motions: Vec::new(),
    };
    let raw = c.peek_word();
    if is_numbers(raw) {
        // A kept effect: `entr 25/0 …`, its class and preset numbers as written.
        c.word();
        let (p, st) = raw.split_once('/').unwrap_or(("0", "0"));
        e.class = (head != "none").then(|| head.to_string());
        e.preset = p.parse().map_err(|_| format!("{raw}: too large"))?;
        e.subtype = st.parse().map_err(|_| format!("{raw}: too large"))?;
        e.name = vocab(e.class_str(), e.preset, e.subtype).0;
    } else {
        let (base, sub) = match head.split_once('/') {
            Some((b, s)) => (
                b,
                Some(
                    s.parse::<u32>()
                        .map_err(|_| format!("{head}: /N is a number"))?,
                ),
            ),
            None => (head, None),
        };
        let (name, preset) = match base.split_once(':') {
            Some((n, p)) => (
                n,
                Some(
                    p.parse::<u32>()
                        .map_err(|_| format!("{head}: :N is a number"))?,
                ),
            ),
            None => (base, None),
        };
        if preset.is_some() && name != "path" {
            return Err(format!("{head}: only path takes :N"));
        }
        let (class, pid) =
            unvocab(name).ok_or_else(|| format!("{name}: not an effect Chimaera knows"))?;
        e.class = Some(class.into());
        e.preset = preset.unwrap_or(pid);
        e.name = name.into();
        e.subtype = sub.unwrap_or_else(|| usual_subtype(stem(name)));
        let w = c.peek_word();
        if let Some(sd) = w.strip_prefix("from-").or_else(|| w.strip_prefix("to-")) {
            c.word();
            if !has_sides(name) {
                return Err(format!("{name} has no side"));
            }
            e.subtype = side_subtype(sd)
                .ok_or_else(|| format!("{w}: a side is top, right, bottom or left"))?;
        } else if has_sides(name) && sub.is_none() {
            return Err(format!("{name} needs a side (from-left, …) or /N"));
        }
        if has_sides(name) {
            e.dir = side(e.subtype);
        }
    }
    c.ws();
    if c.rest().starts_with('[') {
        let end = c.rest().find(']').ok_or("a path's [ isn't closed")?;
        e.path = Some(c.rest()[1..end].to_string());
        c.i += end + 1;
    }
    e.target = target_word(c.word())?;
    c.ws();
    if c.rest().starts_with('"') {
        c.quoted()?;
    }
    loop {
        let w = c.peek_word();
        if w.is_empty() {
            break;
        }
        if let Some(p) = w.strip_prefix('¶') {
            c.word();
            let id = e.target.as_ref().ok_or("¶ needs a shape")?.id();
            e.target = Some(if p == "bg" {
                Target::Bg(id)
            } else {
                let (a, b) = p.split_once('-').unwrap_or((p, p));
                let a: u32 = a
                    .parse()
                    .map_err(|_| format!("{w}: ¶ takes 1-based numbers"))?;
                let b: u32 = b
                    .parse()
                    .map_err(|_| format!("{w}: ¶ takes 1-based numbers"))?;
                if a == 0 || b < a {
                    return Err(format!("{w}: ¶ counts from 1"));
                }
                Target::Paras(id, a - 1, b - 1)
            });
        } else if w == "indefinite" {
            c.word();
            e.dur = None;
        } else if let Some(d) = parse_secs(w).filter(|_| !w.starts_with('+')) {
            c.word();
            e.dur = Some(d);
        } else {
            return Err(format!("{w}: unexpected"));
        }
    }
    // What PowerPoint writes for it: an entrance shows its target first, an
    // exit hides it last; a path moves it.
    e.sets = sets_for(e.class_str());
    if let (Some(v), Some(t)) = (e.sets, e.target.clone()) {
        let at = if v {
            0
        } else {
            e.dur.map_or(0, |d| (d - 1).max(0))
        };
        e.vis.push(Vis {
            at,
            target: t,
            visible: v,
        });
    }
    if let Some(p) = &e.path {
        e.motions.push((e.target.clone(), p.clone()));
    }
    if e.name != "path" && e.path.is_some() && !e.kept() {
        return Err("only a path effect has a [path]".into());
    }
    Ok(e)
}

/// Effects separated by `;`, the first led by `head`'s default trigger.
fn effects_line(c: &mut Cursor, default: Trigger) -> Result<Vec<Effect>, String> {
    let mut out = Vec::new();
    let (t, d) = lead(c, default)?;
    out.push(effect_text(c, t, d)?);
    while c.eat(";") {
        let (t, d) = lead(c, Trigger::With)?;
        out.push(effect_text(c, t, d)?);
    }
    c.ws();
    if !c.rest().is_empty() {
        return Err(format!("unexpected \"{}\"", c.rest()));
    }
    Ok(out)
}

/// Starts from triggers, delays and durations, as PowerPoint lays them
/// out: a `with` starts with its group, an `after` (or a click) starts a
/// new group when the one before has ended.
pub fn lay_out(effects: &mut [Effect]) {
    let (mut group_start, mut group_end) = (0i64, 0i64);
    for (i, e) in effects.iter_mut().enumerate() {
        if i > 0 && e.trigger != Trigger::With {
            // Everything before has ended: the new group starts there.
            group_start = group_end;
        }
        e.start = group_start + e.delay;
        if let Some(end) = e.end() {
            group_end = group_end.max(end);
        }
    }
}

fn parse_transition(rest: &str) -> Result<Transition, String> {
    let mut t = Transition {
        kind: String::new(),
        element: None,
        dir: None,
        dur: 0,
        advance_after: None,
        advance_on_click: true,
        morph: None,
    };
    let mut toks = rest.split_whitespace();
    let kind = toks.next().ok_or("transition: which?")?;
    match kind.split_once(':') {
        Some(("other", e)) => {
            t.kind = "other".into();
            t.element = Some(e.to_string());
        }
        _ => t.kind = kind.to_string(),
    }
    if !matches!(
        t.kind.as_str(),
        "none" | "fade" | "fade-black" | "push" | "wipe" | "cut" | "morph" | "other"
    ) {
        return Err(format!("transition {kind}: not one Chimaera knows"));
    }
    let mut seen_dur = false;
    while let Some(w) = toks.next() {
        match w {
            "after" => {
                let v = toks
                    .next()
                    .and_then(parse_secs)
                    .ok_or("after needs a time like 3s")?;
                t.advance_after = Some(v);
            }
            "no-click" => t.advance_on_click = false,
            "by-object" => t.morph = Some("byObject".into()),
            "by-word" => t.morph = Some("byWord".into()),
            "by-char" => t.morph = Some("byChar".into()),
            w => match parse_secs(w) {
                Some(v) if !seen_dur => {
                    t.dur = v;
                    seen_dur = true;
                }
                _ => t.dir = Some(w.to_string()),
            },
        }
    }
    if t.kind == "morph" && t.morph.is_none() {
        t.morph = Some("byObject".into());
    }
    Ok(t)
}

/// The text `render` writes, read back into a timeline. Names in quotes
/// are labels only; ids carry the meaning.
pub fn parse_text(text: &str) -> Result<Timeline, String> {
    let mut tl = Timeline::default();
    let mut keeps: Vec<(usize, usize, Effect)> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let at = |e: String| format!("line {}: {e}", n + 1);
        let mut c = Cursor { s: line, i: 0 };
        if let Some(rest) = line.strip_prefix("transition:") {
            tl.transition = Some(parse_transition(rest).map_err(at)?);
        } else if line.starts_with("keep ") {
            c.word();
            let addr = c.word();
            let (k, i) = addr
                .split_once('.')
                .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
                .filter(|(_, i)| *i >= 1)
                .ok_or_else(|| at(format!("{addr}: keep is addressed step.index")))?;
            let (t, d) = lead(&mut c, Trigger::Click).map_err(at)?;
            let e = effect_text(&mut c, t, d).map_err(at)?;
            keeps.push((k, i, e));
        } else if line.starts_with("trigger ") {
            c.word();
            let who = c.word();
            let id = who.strip_prefix('#').and_then(|v| v.parse::<u32>().ok());
            c.ws();
            if c.rest().starts_with('"') {
                c.quoted().map_err(at)?;
            }
            let mut effects = effects_line(&mut c, Trigger::Click).map_err(at)?;
            lay_out(&mut effects);
            match tl.interactive.last_mut() {
                Some(last) if last.trigger == id => last.clicks.push(effects),
                _ => tl.interactive.push(Interactive {
                    trigger: id,
                    clicks: vec![effects],
                }),
            }
        } else {
            let (k, default) = if line.starts_with("on-load") {
                c.word();
                (0, Trigger::With)
            } else {
                let w = c.word();
                let k = w.parse::<usize>().map_err(|_| {
                    at(format!(
                        "{w}: a line starts with on-load, N click, keep, trigger or transition"
                    ))
                })?;
                if c.word() != "click" || k == 0 {
                    return Err(at("a step is `N click:` (N from 1)".into()));
                }
                (k, Trigger::Click)
            };
            if k > CLICKS_MAX {
                return Err(at(format!("more than {CLICKS_MAX} clicks")));
            }
            let effects = effects_line(&mut c, default).map_err(at)?;
            if tl.steps.len() <= k {
                tl.steps.resize(k + 1, Vec::new());
            }
            tl.steps[k] = effects;
        }
    }
    keeps.sort_by_key(|(k, i, _)| (*k, *i));
    for (k, i, e) in keeps {
        if k > CLICKS_MAX {
            return Err(format!("keep {k}.{i}: more than {CLICKS_MAX} clicks"));
        }
        if tl.steps.len() <= k {
            tl.steps.resize(k + 1, Vec::new());
        }
        let step = &mut tl.steps[k];
        let at = (i - 1).min(step.len());
        step.insert(at, e);
    }
    for step in &mut tl.steps {
        lay_out(step);
    }
    Ok(tl)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pptx, zip};

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/timing");

    pub(crate) fn corpus(name: &str) -> pptx::Deck {
        let bytes = std::fs::read(format!("{DIR}/decks/{name}.pptx")).unwrap();
        let z = zip::Zip::open(&bytes).unwrap();
        pptx::read(&z, &bytes).unwrap()
    }

    const DECKS: &[&str] = &[
        "agent-written-raw",
        "agent-written",
        "entrances",
        "exits-emphasis",
        "interactive",
        "morph",
        "objects",
        "paragraphs",
        "paths",
        "transitions",
        "triggers",
    ];

    /// JSON values equal as the contract means it: numbers by value
    /// (`0` and `0.0` alike), objects whatever their key order.
    fn same(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
            (Value::Array(x), Value::Array(y)) => {
                x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
            }
            (Value::Object(x), Value::Object(y)) => {
                x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
            }
            _ => a == b,
        }
    }

    pub(crate) fn golden_deck(name: &str, deck: &pptx::Deck) -> Value {
        json!({
            "deck": format!("{name}.pptx"),
            "slides": deck.slides.iter().map(|s| golden_slide(&s.part, s.id, &s.timeline)).collect::<Vec<_>>(),
        })
    }

    /// Every golden the TypeScript parser wrote: this parser must agree.
    /// Turned on by the presence of `goldens/`.
    #[test]
    fn golden_parity() {
        let dir = format!("{DIR}/goldens");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            eprintln!("no {dir}: parity test off");
            return;
        };
        let mut n = 0;
        for entry in entries {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let name = path.file_stem().unwrap().to_str().unwrap().to_string();
            let want: Value =
                chimaera_plugin_api::serde_json::from_slice(&std::fs::read(&path).unwrap())
                    .unwrap();
            let got = golden_deck(&name, &corpus(&name));
            if !same(&got, &want) {
                for (g, w) in got["slides"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(want["slides"].as_array().unwrap())
                {
                    if !same(g, w) {
                        panic!("{name} {}:\n got {g}\nwant {w}", w["part"]);
                    }
                }
                panic!("{name}: {got}\n!= {want}");
            }
            n += 1;
        }
        assert_eq!(n, DECKS.len(), "one golden per corpus deck");
    }

    fn eff(k: &[Effect], i: usize) -> &Effect {
        &k[i]
    }

    #[test]
    fn the_contracts_facts_hold() {
        // triggers 1: two clicks; with B, after C at 500 ms.
        let d = corpus("triggers");
        let t = &d.slides[0].timeline;
        assert_eq!(t.clicks(), 2);
        assert!(t.steps[0].is_empty());
        let c1 = &t.steps[1];
        assert_eq!(
            c1.iter().map(|e| e.trigger).collect::<Vec<_>>(),
            [Trigger::Click, Trigger::With, Trigger::After]
        );
        assert_eq!((eff(c1, 2).start, eff(c1, 2).dur), (500, Some(500)));
        assert_eq!(eff(c1, 2).target, Some(Target::Shape(4)));
        assert_eq!(
            (eff(&t.steps[2], 0).name.as_str(), eff(&t.steps[2], 0).dir),
            ("fly-in", Some("left"))
        );
        // triggers 2 starts by itself: step 0 runs on entry, then one click.
        let t = &d.slides[1].timeline;
        assert_eq!(t.steps[0].len(), 2);
        assert_eq!(t.steps[0][1].start, 500);
        assert_eq!(t.clicks(), 1);
        // triggers 3: an appear lasts 0, so the after effect starts at 0;
        // fade, then a transition with auto-advance.
        let t = &d.slides[2].timeline;
        assert_eq!(t.steps[1][0].dur, Some(0));
        assert_eq!(t.steps[1][1].start, 0);
        assert_eq!(t.steps[1][2].start, 250);
        let tr = t.transition.as_ref().unwrap();
        assert_eq!(
            (tr.kind.as_str(), tr.dur, tr.advance_after),
            ("fade", 2000, Some(3000))
        );

        // paragraphs 2: two clicks; children ride their parent's click.
        let t = &corpus("paragraphs").slides[1].timeline;
        assert_eq!(t.clicks(), 2);
        assert_eq!(t.steps[1].len(), 3);
        assert_eq!(t.steps[1][1].trigger, Trigger::With);
        assert_eq!(t.steps[1][1].target, Some(Target::Paras(2, 1, 1)));
        assert_eq!(t.steps[2][0].target, Some(Target::Paras(2, 3, 3)));

        // exits-emphasis 3: in, spun, out over three clicks.
        let t = &corpus("exits-emphasis").slides[2].timeline;
        let hidden: Vec<Vec<String>> = states(t).into_iter().map(|s| s.hidden).collect();
        assert_eq!(hidden, [vec!["2"], vec![], vec![], vec!["2"]]);
        // Transparency never ends.
        let t = &corpus("exits-emphasis").slides[1].timeline;
        assert_eq!(t.steps[3][0].name, "transparency");
        assert_eq!(t.steps[3][0].dur, None);

        // paths 2: two paths add up on one shape.
        let t = &corpus("paths").slides[1].timeline;
        let last = states(t).pop().unwrap();
        assert_eq!(last.moved["2"], (0.25, 0.25));

        // morph 2–4: by object, word, character.
        let d = corpus("morph");
        let opts: Vec<Option<String>> = d
            .slides
            .iter()
            .map(|s| s.timeline.transition.as_ref().and_then(|t| t.morph.clone()))
            .collect();
        assert_eq!(
            opts,
            [
                None,
                Some("byObject".into()),
                Some("byWord".into()),
                Some("byChar".into())
            ]
        );
        assert_eq!(d.slides[1].timeline.transition.as_ref().unwrap().dur, 1500);

        // entrances 4: boomerang is outside the vocabulary and kept.
        let t = &corpus("entrances").slides[3].timeline;
        let b = t.steps.last().unwrap().last().unwrap();
        assert!(b.kept());
        assert_eq!((b.class_str(), b.preset), ("entr", 25));
    }

    fn names(slide: &pptx::Slide) -> impl Fn(u32) -> Option<String> + '_ {
        move |id| slide.shape(id).map(|s| s.name.clone())
    }

    /// What the text carries of an effect (its timing ties to the text).
    fn essence(e: &Effect) -> String {
        format!(
            "{:?} d{} s{} {:?} {:?} {} {} {} {:?} {:?} {:?} {:?}",
            e.trigger,
            e.delay,
            e.start,
            e.dur,
            e.class,
            e.preset,
            e.subtype,
            e.name,
            e.dir,
            e.target,
            e.sets,
            e.path
        )
    }

    #[test]
    fn the_timeline_text_round_trips_on_every_corpus_slide() {
        let mut lines = 0;
        for name in DECKS {
            for slide in &corpus(name).slides {
                let tl = &slide.timeline;
                let text = render(tl, &names(slide)).join("\n");
                let back =
                    parse_text(&text).unwrap_or_else(|e| panic!("{name} {}: {e}\n{text}", slide.n));
                let again = render(&back, &names(slide)).join("\n");
                assert_eq!(text, again, "{name} slide {}", slide.n);
                // Nothing in the vocabulary is lost: the model comes back.
                assert_eq!(
                    tl.steps.len(),
                    back.steps.len(),
                    "{name} {}\n{text}",
                    slide.n
                );
                for (a, b) in tl.steps.iter().flatten().zip(back.steps.iter().flatten()) {
                    assert_eq!(essence(a), essence(b), "{name} slide {}\n{text}", slide.n);
                }
                assert_eq!(tl.transition, back.transition, "{name} {}", slide.n);
                assert_eq!(
                    states(tl),
                    states(&back),
                    "{name} slide {}\n{text}",
                    slide.n
                );
                lines += text.lines().count();
            }
        }
        assert!(lines > 40, "{lines}");
    }

    #[test]
    fn the_text_reads_as_documented() {
        let d = corpus("triggers");
        let s = &d.slides[0];
        assert_eq!(
            render(&s.timeline, &names(s)),
            [
                "1 click: fade-in #2 \"A\" 0.5s ; with: fade-in #3 \"B\" 0.5s ; after: fade-in #4 \"C\" 0.5s",
                "2 click: fly-in from-left #5 \"D\" 2s",
            ]
        );
        let s = &d.slides[1];
        assert_eq!(
            render(&s.timeline, &names(s))[0],
            "on-load: fade-in #2 \"OnLoad\" 0.5s ; after: wipe-in from-left #3 \"ThenThis\" 0.5s"
        );
        let d = corpus("paragraphs");
        let s = &d.slides[1];
        assert_eq!(
            render(&s.timeline, &names(s)),
            [
                "1 click: wipe-in from-left #2 \"Body\" ¶1 0.5s ; with: wipe-in from-bottom #2 ¶2 0.5s ; with: wipe-in from-bottom #2 ¶3 0.5s",
                "2 click: wipe-in from-bottom #2 ¶4 0.5s ; with: wipe-in from-bottom #2 ¶5 0.5s",
            ]
        );
        let d = corpus("entrances");
        let s = &d.slides[3];
        let text = render(&s.timeline, &names(s));
        assert_eq!(text[0], "1 click: split-in #2 \"Split\" 0.5s");
        assert_eq!(
            text.last().unwrap(),
            "keep 6.1 click: entr 25/0 #7 \"Boomerang\" 1s"
        );
        let d = corpus("paths");
        let s = &d.slides[0];
        assert_eq!(
            render(&s.timeline, &names(s))[0],
            "1 click: path:63 [M 0 0 L 0.25 0 E] #2 \"Right\" 2s"
        );
        let d = corpus("exits-emphasis");
        let s = &d.slides[1];
        assert_eq!(
            render(&s.timeline, &names(s))[2],
            "3 click: transparency #4 \"Transparency\" indefinite"
        );
        let d = corpus("morph");
        assert_eq!(
            transition_text(d.slides[1].timeline.transition.as_ref().unwrap()),
            "transition: morph by-object 1.5s"
        );
        let d = corpus("transitions");
        let texts: Vec<String> = d
            .slides
            .iter()
            .filter_map(|s| s.timeline.transition.as_ref().map(transition_text))
            .collect();
        assert!(
            texts.contains(&"transition: push u 2s".to_string()),
            "{texts:#?}"
        );
        assert!(
            texts.contains(&"transition: other:checker 2s".to_string()),
            "{texts:#?}"
        );
        assert!(
            texts.contains(&"transition: fade 2s after 2s".to_string()),
            "{texts:#?}"
        );
    }

    #[test]
    fn a_text_with_delays_and_keeps_lays_out_like_powerpoint() {
        let text = "1 click: fade-in #2 0.5s ; with +0.25s: fly-in from-top #3 1s ; after +0.2s: spin #2 2s\nkeep 1.2 with: entr 25/0 #4 1s\n2 click after: appear #5";
        let tl = parse_text(text).unwrap();
        let s = &tl.steps[1];
        assert_eq!(s.len(), 4);
        assert_eq!(s[1].class_str(), "entr");
        assert_eq!(s[1].preset, 25);
        // fly ends at 1.25 s; the after group starts there, plus 0.2 s.
        assert_eq!(s[3].start, 1450);
        assert_eq!(tl.steps[2][0].trigger, Trigger::After);
        let back = render(&tl, &|_| None).join("\n");
        assert_eq!(back, text);
        assert!(parse_text("1 click: fly-in #2").is_err());
        assert!(parse_text("1 click: pulse #2").is_err());
        assert!(parse_text("1 click: fade-in #2 ¶0").is_err());
        assert!(parse_text("click: fade-in #2").is_err());
    }

    #[test]
    fn an_on_shape_click_sequence_is_counted_and_hides_what_it_reveals() {
        let xml = std::fs::read_to_string(format!("{DIR}/cases/interactive-trigger.xml")).unwrap();
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let tl = parse(doc.root_element());
        assert_eq!(tl.interactive.len(), 1);
        assert_eq!(tl.interactive[0].trigger, Some(2));
        assert_eq!(golden_slide("x", 1, &tl)["interactive"], 1);
        let st = states(&tl);
        assert!(
            st.iter().all(|s| s.hidden.contains(&"3".to_string())),
            "{st:?}"
        );
        let text = render(&tl, &|id| Some(format!("S{id}")));
        assert!(
            text.iter().any(|l| l.starts_with("trigger #2 \"S2\": ")),
            "{text:?}"
        );
        let back = parse_text(&text.join("\n")).unwrap();
        assert_eq!(render(&back, &|id| Some(format!("S{id}"))), text);
    }

    fn slide_with(timing: &str) -> String {
        format!(
            r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld/>{timing}</p:sld>"#
        )
    }

    #[test]
    fn past_a_cap_or_on_odd_xml_a_slide_plays_plain_and_never_panics() {
        let mut deep = String::new();
        for _ in 0..40 {
            deep.push_str("<p:par><p:cTn><p:childTnLst>");
        }
        for _ in 0..40 {
            deep.push_str("</p:childTnLst></p:cTn></p:par>");
        }
        let xml = slide_with(&format!("<p:timing><p:tnLst>{deep}</p:tnLst></p:timing>"));
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let tl = parse(doc.root_element());
        assert!(tl.skipped.as_deref().unwrap_or("").contains("nests"));
        assert_eq!(tl.steps, vec![Vec::<Effect>::new()]);
        assert!(golden_slide("x", 1, &tl).get("approximate").is_some());

        for odd in [
            "<p:timing/>",
            "<p:timing><p:tnLst><p:par><p:cTn nodeType=\"tmRoot\"><p:childTnLst><p:seq><p:cTn nodeType=\"mainSeq\"><p:childTnLst><p:par><p:cTn><p:childTnLst><p:par><p:cTn presetClass=\"entr\" presetID=\"x\" nodeType=\"clickEffect\"><p:childTnLst><p:set><p:cBhvr><p:cTn dur=\"-5\"/><p:tgtEl><p:spTgt spid=\"nope\"/></p:tgtEl></p:cBhvr></p:set><p:animMotion path=\"M 0 0 L\"/></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>",
            "<p:transition/>",
        ] {
            let xml = slide_with(odd);
            let doc = roxmltree::Document::parse(&xml).unwrap();
            let tl = parse(doc.root_element());
            let _ = golden_slide("x", 1, &tl);
            let _ = render(&tl, &|_| None);
        }
        let xml = slide_with("<p:transition/>");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        assert_eq!(parse(doc.root_element()).transition.unwrap().kind, "none");
    }

    #[test]
    fn paths_end_where_they_say() {
        assert_eq!(path_end("M 0 0 L 0.25 0 E"), (0.25, 0.0));
        assert_eq!(path_end("M 0 0 C 0.1 0 0.2 0.1 0.2 0.2 Z"), (0.0, 0.0));
        assert_eq!(path_end("M 0 0 l 0.1 0.1 l 0.1 0 E"), (0.2, 0.1));
        assert_eq!(path_end("garbage"), (0.0, 0.0));
        assert_eq!(secs(1500), "1.5");
        assert_eq!(secs(2000), "2");
        assert_eq!(secs(1), "0.001");
        assert_eq!(parse_secs("0.25s"), Some(250));
    }
}
