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
use std::sync::Arc;

use chimaera_plugin_api::serde_json::{json, Value};
use roxmltree::Node;

/// The viewer's caps (the contract's): past one, the slide is not animated.
pub const TIMING_MAX: usize = 512 << 10;
pub const EFFECTS_MAX: usize = 2_000;
pub const CLICKS_MAX: usize = 300;
pub const NEST_MAX: usize = 32;
/// A slide part over this many bytes isn't read for timing (R21).
pub const PART_MAX: usize = 4 << 20;

const NS_P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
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

/// What an effect animates, by the `spid` as written (1–10 ASCII digits,
/// R3). A character range, sub-shape or chart element counts as its whole
/// shape (R4).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    Shape(String),
    /// A text box's background (`p:spTgt/p:bg`).
    Bg(String),
    /// Paragraphs `st..=end`, numbered from 0 as PowerPoint does.
    Paras(String, u32, u32),
}

impl Target {
    pub fn spid(&self) -> &str {
        match self {
            Target::Shape(i) | Target::Bg(i) | Target::Paras(i, _, _) => i,
        }
    }

    /// The shape id, when it fits one (`cNvPr@id` is a 32-bit number).
    pub fn id(&self) -> Option<u32> {
        self.spid().parse().ok()
    }

    /// The contract's string: `4`, `4:bg`, `4:p1-1`.
    pub fn key(&self) -> String {
        match self {
            Target::Shape(i) => i.clone(),
            Target::Bg(i) => format!("{i}:bg"),
            Target::Paras(i, a, b) => format!("{i}:p{a}-{b}"),
        }
    }
}

/// An emphasis's amount, shown in the text (read-only for now).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Param {
    /// Spin: thousandths of a degree (`p:animRot@by` / 60).
    Spin(i64),
    /// Grow/shrink: `p:animScale/p:by` x and y, thousandths of a percent.
    Scale(i64, i64),
}

/// Half away from zero, signed.
fn round_signed(n: i128, d: i128) -> i64 {
    let q = (n.abs() + d / 2) / d;
    let q = if n < 0 { -q } else { q };
    i64::try_from(q).unwrap_or(if n < 0 { i64::MIN } else { i64::MAX })
}

/// A `style.visibility` set inside an effect (R12, R16, R17).
#[derive(Debug, Clone, PartialEq)]
pub struct Vis {
    /// Its end, in thousandths of a ms from the effect's start (R10);
    /// None when it never ends.
    pub end: Option<i128>,
    /// None: it targets nothing, so it changes no state (R3).
    pub target: Option<Target>,
    pub visible: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub trigger: Trigger,
    /// Its target is a part of the shape (chart series, diagram node,
    /// sub-shape, character range), keyed as the whole shape (R4).
    pub part: bool,
    /// Spin angle or grow/shrink scale, when the effect is one of those.
    pub param: Option<Param>,
    /// Read from a `keep` line: it stands for XML kept as it is.
    pub keep: bool,
    /// The effect node's own delay (ms), on top of when its group starts.
    pub delay: i64,
    /// Ms from the start of its step: the delays summed from just below
    /// the click group down to the effect (R9).
    pub start: i64,
    /// Ms (R11); None when nothing in it ends.
    pub dur: Option<i64>,
    /// `presetClass` as written (`entr`, `exit`, `emph`, `path`, …).
    pub class: Option<String>,
    pub preset: i64,
    pub subtype: i64,
    /// The vocabulary name, or `other`.
    pub name: String,
    /// `top`, `right`, `bottom` or `left` for fly and wipe.
    pub dir: Option<&'static str>,
    /// The first target among its behaviours (R4).
    pub target: Option<Target>,
    /// What it leaves visibility at (R12).
    pub sets: Option<bool>,
    /// A motion path, as PowerPoint writes it (on `path` effects).
    pub path: Option<String>,
    /// Its visibility sets, in document order.
    pub vis: Vec<Vis>,
    /// Its motion paths and their own targets (R18).
    pub motions: Vec<(Option<Target>, String)>,
    /// The effect node's own timing modifiers and `fill`, as written
    /// (R24, R25): accel/decel in 100000ths, repeat in 1000ths (None:
    /// `indefinite`).
    pub accel: i64,
    pub decel: i64,
    pub auto_rev: bool,
    pub repeat: Option<i64>,
    pub fill: Option<String>,
    /// Its behaviours, flattened in document order (empty for an effect
    /// read from the timeline text, which carries none of them).
    pub bhv: Vec<Bhv>,
}

/// A time value (`p:strVal`, `p:fltVal`, `p:intVal`, `p:boolVal`).
#[derive(Debug, Clone, PartialEq)]
pub enum Tv {
    Str(String),
    Num(f64),
    Bool(bool),
}

/// A colour as PowerPoint wrote it (R29): its element's local name, its
/// attributes sorted by qualified name, its child transforms in order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Clr {
    pub ty: String,
    pub attrs: Vec<(String, String)>,
    pub mods: Vec<(String, Option<String>)>,
}

impl Clr {
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
}

/// `p:tav`: its time (100000ths), formula and value.
#[derive(Debug, Clone, PartialEq)]
pub struct Tav {
    pub tm: Option<i64>,
    pub fmla: Option<String>,
    pub val: Option<Tv>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BKind {
    Set {
        to: Option<Tv>,
    },
    /// `p:animEffect`.
    Effect {
        filter: Option<String>,
        transition: Option<String>,
    },
    Anim {
        calcmode: Option<String>,
        value_type: Option<String>,
        by: Option<String>,
        from: Option<String>,
        to: Option<String>,
        tav: Vec<Tav>,
    },
    /// `p:animScale`: points in 100000ths.
    Scale {
        by: Option<(f64, f64)>,
        from: Option<(f64, f64)>,
        to: Option<(f64, f64)>,
    },
    /// `p:animRot`: 60000ths of a degree.
    Rot {
        by: Option<i64>,
        from: Option<i64>,
        to: Option<i64>,
    },
    Motion {
        path: Option<String>,
    },
    Color {
        by: Option<Arc<Clr>>,
        from: Option<Arc<Clr>>,
        to: Option<Arc<Clr>>,
    },
    /// `p:cmd`, `p:audio`, `p:video`.
    Other,
}

/// One behaviour of an effect, as the contract reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Bhv {
    pub target: Option<Target>,
    /// Ms from the effect's start (R10).
    pub delay: i64,
    /// One iteration in ms as written; None: absent, malformed, `indefinite`.
    pub dur: Option<i64>,
    /// 1000ths; None: `indefinite`.
    pub repeat: Option<i64>,
    pub auto_rev: bool,
    pub accel: i64,
    pub decel: i64,
    /// Its `p:cTn`'s `fill`, as written.
    pub fill: Option<String>,
    /// `p:attrNameLst` entries, trimmed.
    pub attrs: Vec<String>,
    /// R10: thousandths of a ms from the effect's start; None if never.
    pub end: Option<i128>,
    pub kind: BKind,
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
    /// The clicked shape's spid.
    pub trigger: Option<String>,
    pub clicks: Vec<Vec<Effect>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    pub transition: Option<Transition>,
    /// `steps[0]` runs when the slide appears; `steps[k]` is click k.
    pub steps: Vec<Vec<Effect>>,
    pub interactive: Vec<Interactive>,
    /// The contract's `approximate` code when the timing was dropped (the
    /// slide then plays as a plain slide, R22).
    pub skipped: Option<&'static str>,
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

/// What an `approximate` code means, for people.
pub fn skipped_reason(code: &str) -> &'static str {
    match code {
        "part-too-large" => "the slide's XML is over 4 MiB",
        "unreadable" => "the slide's XML doesn't read",
        "timing-too-large" => "its animation XML is over 512 KiB",
        "too-deep" => "its animation nests deeper than 32",
        "too-many-effects" => "it has more than 2,000 effects",
        "too-many-clicks" => "it has more than 300 clicks",
        _ => "it couldn't be read",
    }
}

// ---- the vocabulary ----

/// PowerPoint's side subtypes for fly and wipe.
fn side(subtype: i64) -> Option<&'static str> {
    match subtype {
        1 => Some("top"),
        2 => Some("right"),
        4 => Some("bottom"),
        8 => Some("left"),
        _ => None,
    }
}

fn side_subtype(side: &str) -> Option<i64> {
    match side {
        "top" => Some(1),
        "right" => Some(2),
        "bottom" => Some(4),
        "left" => Some(8),
        _ => None,
    }
}

/// Entrance/exit presets by id: the stem of the name.
const ENTR: &[(i64, &str)] = &[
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

const EMPH: &[(i64, &str)] = &[
    (6, "grow-shrink"),
    (8, "spin"),
    (9, "transparency"),
    (32, "teeter"),
    (1, "fill-color"),
    (24, "darken"),
];

/// The subtype PowerPoint writes for an effect's only variant (seen in the
/// corpus): the text says `/N` only when an effect has another.
fn usual_subtype(stem: &str) -> i64 {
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
pub fn vocab(class: &str, preset: i64, subtype: i64) -> (String, Option<&'static str>) {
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
fn unvocab(name: &str) -> Option<(&'static str, i64)> {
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
/// prefix resolves to p14 or p159, else the `mc:Fallback` (R13).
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

/// R2: an optional `-` and 1–9 ASCII digits, nothing else.
fn int(v: Option<&str>) -> Option<i64> {
    let v = v?;
    let digits = v.strip_prefix('-').unwrap_or(v);
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse().ok()
}

/// A count that can't be negative (R2): negatives are 0.
fn nonneg(v: Option<&str>) -> Option<i64> {
    int(v).map(|n| n.max(0))
}

/// R3: 1–10 ASCII digits.
fn spid(v: Option<&str>) -> Option<String> {
    let v = v?;
    (!v.is_empty() && v.len() <= 10 && v.bytes().all(|b| b.is_ascii_digit())).then(|| v.to_string())
}

/// A time node's start delay: its first plain condition (no `evt`) whose
/// delay is an integer, never negative (R9).
fn delay_of(ctn: Node) -> i64 {
    el(ctn, "stCondLst")
        .into_iter()
        .flat_map(|l| els(l, "cond"))
        .filter(|c| c.attribute("evt").is_none())
        .find_map(|c| nonneg(c.attribute("delay")))
        .unwrap_or(0)
}

/// `repeatCount` in thousandths (default 1000); None for `indefinite`.
fn repeat(ctn: Option<Node>) -> Option<i128> {
    match ctn.and_then(|c| c.attribute("repeatCount")) {
        Some("indefinite") => None,
        r => Some(i128::from(nonneg(r).unwrap_or(1000))),
    }
}

fn auto_rev(ctn: Option<Node>) -> i128 {
    if matches!(ctn.and_then(|c| c.attribute("autoRev")), Some("1" | "true")) {
        2
    } else {
        1
    }
}

/// The transition, from `p:transition` (R14, R15).
fn transition(t: Node) -> Transition {
    let dur = nonneg(t.attribute((NS_P14, "dur"))).unwrap_or(match t.attribute("spd") {
        Some("slow") => 1000,
        Some("med") => 750,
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
            ("fade", Some(NS_P)) if matches!(k.attribute("thruBlk"), Some("1" | "true")) => {
                ("fade-black".into(), None)
            }
            (n @ ("fade" | "push" | "wipe" | "cut"), Some(NS_P)) => (n.to_string(), None),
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
        advance_after: nonneg(t.attribute("advTm")),
        advance_on_click: !matches!(t.attribute("advClick"), Some("0" | "false")),
        morph,
    }
}

/// An effect node (R6): a `p:cTn` with a preset class or an effect type.
fn is_effect(ctn: Node) -> bool {
    ctn.attribute("presetClass").is_some()
        || matches!(
            ctn.attribute("nodeType"),
            Some("clickEffect" | "withEffect" | "afterEffect")
        )
}

/// `p:tgtEl` → a target (R3, R4).
fn target_in(tgt: Option<Node>) -> Option<Target> {
    target_part(tgt).map(|(t, _)| t)
}

/// A target, and whether it was a part of its shape (a chart series or
/// category, a diagram node, a sub-shape, a character range): R4 keys
/// those as the whole shape, but they don't show or hide all of it.
fn target_part(tgt: Option<Node>) -> Option<(Target, bool)> {
    let sp = el(tgt?, "spTgt")?;
    let id = spid(sp.attribute("spid"))?;
    if el(sp, "bg").is_some() {
        return Some((Target::Bg(id), false));
    }
    if let Some(tx) = el(sp, "txEl") {
        if let Some(r) = el(tx, "pRg") {
            let st = int(r.attribute("st")).filter(|v| *v >= 0)?;
            let end = int(r.attribute("end")).filter(|v| *v >= 0)?;
            return Some((Target::Paras(id, st as u32, end as u32), false));
        }
        return Some((Target::Shape(id), el(tx, "charRg").is_some()));
    }
    let part = sp.children().any(|c| {
        c.is_element() && matches!(c.tag_name().name(), "graphicEl" | "subSp" | "oleChartEl")
    });
    Some((Target::Shape(id), part))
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
    part: bool,
    /// Its end in thousandths of a ms from the effect's start; None if never.
    end: Option<i128>,
    /// An `indefinite` repeatCount: the effect never ends (R11).
    forever: bool,
    bhv: Bhv,
}

/// The behaviours under an effect, flattened, delays summed from it (R10).
fn behaviours<'a, 'i>(list: Option<Node<'a, 'i>>, base: i64, out: &mut Vec<Behaviour<'a, 'i>>) {
    let Some(list) = list else { return };
    for b in list.children().filter(|c| c.is_element()) {
        let name = b.tag_name().name();
        if is_container(b) {
            if let Some(ctn) = el(b, "cTn") {
                behaviours(
                    el(ctn, "childTnLst"),
                    base.saturating_add(delay_of(ctn)),
                    out,
                );
            }
            continue;
        }
        if !BEHAVIOURS.contains(&name) {
            continue;
        }
        let cb = el(b, "cBhvr").or_else(|| el(b, "cMediaNode"));
        let ctn = cb.and_then(|c| el(c, "cTn"));
        let at = i128::from(base.saturating_add(ctn.map_or(0, delay_of)));
        let rep = repeat(ctn);
        // A `p:set` of exactly 1 ms is PowerPoint's instant (R10).
        let dur = match ctn.and_then(|c| c.attribute("dur")) {
            Some("indefinite") | None => None,
            d => nonneg(d).map(|d| if name == "set" && d == 1 { 0 } else { d }),
        };
        let end = match (dur, rep) {
            (Some(d), Some(r)) => Some(at * 1000 + i128::from(d) * r * auto_rev(ctn)),
            _ => None,
        };
        let tp = target_part(cb.and_then(|c| el(c, "tgtEl")));
        let target = tp.as_ref().map(|(t, _)| t.clone());
        let bhv = Bhv {
            target: target.clone(),
            delay: base.saturating_add(ctn.map_or(0, delay_of)),
            dur: match ctn.and_then(|c| c.attribute("dur")) {
                Some("indefinite") | None => None,
                d => nonneg(d),
            },
            repeat: rep.map(|r| r as i64),
            auto_rev: auto_rev(ctn) == 2,
            accel: ctn.and_then(|c| int(c.attribute("accel"))).unwrap_or(0),
            decel: ctn.and_then(|c| int(c.attribute("decel"))).unwrap_or(0),
            fill: ctn.and_then(|c| c.attribute("fill")).map(str::to_string),
            attrs: cb
                .and_then(|c| el(c, "attrNameLst"))
                .into_iter()
                .flat_map(|l| els(l, "attrName"))
                .map(|a| js_trim(&node_text(a)).to_string())
                .collect(),
            end,
            kind: behaviour_kind(b),
        };
        out.push(Behaviour {
            node: b,
            part: tp.as_ref().is_some_and(|(_, p)| *p),
            target,
            end,
            forever: rep.is_none(),
            bhv,
        });
    }
}

/// Every text inside `n`, as a string (entities decoded).
fn node_text(n: Node) -> String {
    n.descendants()
        .filter(|d| d.is_text())
        .filter_map(|d| d.text())
        .collect()
}

/// ECMAScript's whitespace (what `String.prototype.trim` and `Number`
/// strip): the contract's parser is TypeScript.
pub(crate) fn js_ws(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(js_ws)
}

/// ECMAScript's `Number(s)` when it is finite (None otherwise, and for a
/// blank string, which `Number` would read as 0): what the contract's
/// parser makes of an in-memory number (scale points, tav values, an
/// opacity set).
pub(crate) fn js_number(s: &str) -> Option<f64> {
    let t = js_trim(s);
    if t.is_empty() {
        return None;
    }
    for (p, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(rest) = t.strip_prefix(p) {
            if rest.is_empty() || !rest.chars().all(|c| c.is_digit(radix)) {
                return None;
            }
            let mut v = 0f64;
            for c in rest.chars() {
                v = v * f64::from(radix) + f64::from(c.to_digit(radix)?);
            }
            return v.is_finite().then_some(v);
        }
    }
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    let b = body.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i;
    let mut frac_digits = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            frac_digits += 1;
        }
    }
    if int_digits + frac_digits == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let d = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == d {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// `numOf`: a number attribute that isn't blank, finite.
fn num_of(v: Option<&str>) -> Option<f64> {
    v.and_then(js_number)
}

/// A time value holder's first element (`p:to`, `p:val`).
fn time_value(holder: Option<Node>) -> Option<Tv> {
    let v = holder?.children().find(|c| c.is_element())?;
    let val = v.attribute("val");
    match v.tag_name().name() {
        "strVal" => Some(Tv::Str(val.unwrap_or("").to_string())),
        "fltVal" | "intVal" => num_of(val).map(Tv::Num),
        "boolVal" => Some(Tv::Bool(matches!(val, Some("1" | "true")))),
        _ => val.map(|s| Tv::Str(s.to_string())),
    }
}

/// An attribute's name as written: `p:val` for a prefixed one.
fn qualified(n: Node, a: &roxmltree::Attribute) -> String {
    match a.namespace().and_then(|ns| n.lookup_prefix(ns)) {
        Some(p) if !p.is_empty() => format!("{p}:{}", a.name()),
        _ => a.name().to_string(),
    }
}

/// The colour a holder (`p:to`, `p:by`, `p:from`) gives: its first element.
pub(crate) fn clr_of(holder: Option<Node>) -> Option<Clr> {
    let c = holder?.children().find(|c| c.is_element())?;
    Some(clr_el(c))
}

/// A colour element as written (`a:schemeClr val="accent2"` with its mods).
/// What one colour keeps (a real one has a value or three and at most
/// about six transforms) and how long a chain of `by` changes on one part
/// grows: bounds on a state's size whatever the file says. Provisional:
/// the contract will name the final numbers.
pub const CLR_ATTRS_MAX: usize = 8;
pub const CLR_MODS_MAX: usize = 8;
pub const BY_MAX: usize = 16;

pub(crate) fn clr_el(c: Node) -> Clr {
    // A prefixed attribute (another namespace) is not part of a colour.
    let mut attrs: Vec<(String, String)> = c
        .attributes()
        .filter(|a| a.namespace().is_none())
        .take(CLR_ATTRS_MAX)
        .map(|a| (qualified(c, &a), a.value().to_string()))
        .collect();
    attrs.sort_by(|x, y| {
        x.0.encode_utf16()
            .cmp(y.0.encode_utf16())
            .then_with(|| x.1.cmp(&y.1))
    });
    Clr {
        ty: c.tag_name().name().to_string(),
        attrs,
        mods: c
            .children()
            .filter(|m| m.is_element())
            .take(CLR_MODS_MAX)
            .map(|m| {
                (
                    m.tag_name().name().to_string(),
                    m.attribute("val").map(str::to_string),
                )
            })
            .collect(),
    }
}

fn point(n: Option<Node>) -> Option<(f64, f64)> {
    let n = n?;
    Some((num_of(n.attribute("x"))?, num_of(n.attribute("y"))?))
}

fn behaviour_kind(b: Node) -> BKind {
    let s = |a: &str| b.attribute(a).map(str::to_string);
    match b.tag_name().name() {
        "set" => BKind::Set {
            to: time_value(el(b, "to")),
        },
        "animEffect" => BKind::Effect {
            filter: s("filter"),
            transition: s("transition"),
        },
        "anim" => BKind::Anim {
            calcmode: s("calcmode"),
            value_type: s("valueType"),
            by: s("by"),
            from: s("from"),
            to: s("to"),
            tav: el(b, "tavLst")
                .into_iter()
                .flat_map(|l| els(l, "tav"))
                .map(|t| Tav {
                    tm: int(t.attribute("tm")),
                    fmla: t.attribute("fmla").map(str::to_string),
                    val: time_value(el(t, "val")),
                })
                .collect(),
        },
        "animScale" => BKind::Scale {
            by: point(el(b, "by")),
            from: point(el(b, "from")),
            to: point(el(b, "to")),
        },
        "animRot" => BKind::Rot {
            by: int(b.attribute("by")),
            from: int(b.attribute("from")),
            to: int(b.attribute("to")),
        },
        "animMotion" => BKind::Motion { path: s("path") },
        "animClr" => BKind::Color {
            by: clr_of(el(b, "by")).map(Arc::new),
            from: clr_of(el(b, "from")).map(Arc::new),
            to: clr_of(el(b, "to")).map(Arc::new),
        },
        _ => BKind::Other,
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

/// Half away from zero (values here are never negative); None past i64.
fn round_div(n: i128, d: i128) -> Option<i64> {
    i64::try_from(n.checked_add(d / 2)? / d).ok()
}

fn effect(ctn: Node, start: i64, first: bool) -> Effect {
    let class = ctn.attribute("presetClass").map(str::to_string);
    let preset = int(ctn.attribute("presetID")).unwrap_or(0);
    let subtype = int(ctn.attribute("presetSubtype")).unwrap_or(0);
    let trigger = match ctn.attribute("nodeType") {
        Some("clickEffect") => Trigger::Click,
        Some("afterEffect") => Trigger::After,
        Some("withEffect") => Trigger::With,
        _ if first => Trigger::Click,
        _ => Trigger::With,
    };
    let mut bs = Vec::new();
    behaviours(el(ctn, "childTnLst"), 0, &mut bs);
    // R11: the latest finite end (thousandths), times the effect's own
    // repeat and reversal (millionths), rounded once.
    let latest = bs.iter().filter_map(|b| b.end).max();
    let rep = repeat(Some(ctn));
    let dur = match (latest, rep) {
        (Some(span), Some(r)) if !bs.iter().any(|b| b.forever) => span
            .checked_mul(r)
            .and_then(|v| v.checked_mul(auto_rev(Some(ctn))))
            .and_then(|v| round_div(v, 1_000_000)),
        _ => None,
    };
    let first_target = bs.iter().find(|b| b.target.is_some());
    let target = first_target.and_then(|b| b.target.clone());
    let part = first_target.is_some_and(|b| b.part);
    let vis: Vec<Vis> = bs
        .iter()
        .filter_map(|b| {
            visibility(b).map(|v| Vis {
                end: b.end,
                target: b.target.clone(),
                visible: v,
            })
        })
        .collect();
    // R12: the set that ends latest (never ending is latest), ties later.
    let mut sets = None;
    let mut best: Option<Option<i128>> = None;
    for v in &vis {
        let later = match (best, v.end) {
            (None, _) => true,
            (Some(None), None) => true,
            (Some(None), Some(_)) => false,
            (Some(Some(_)), None) => true,
            (Some(Some(b)), Some(e)) => e >= b,
        };
        if later {
            best = Some(v.end);
            sets = Some(v.visible);
        }
    }
    let (name, dir) = vocab(class.as_deref().unwrap_or(""), preset, subtype);
    let motions: Vec<(Option<Target>, String)> = bs
        .iter()
        .filter(|b| b.node.tag_name().name() == "animMotion")
        .filter_map(|b| {
            b.node
                .attribute("path")
                .map(|p| (b.target.clone(), p.to_string()))
        })
        .collect();
    let path = if name == "path" {
        motions.first().map(|(_, p)| p.clone())
    } else {
        None
    };
    // What people most need to see of an emphasis: how far it spins, how
    // much it grows.
    let param = match name.as_str() {
        "spin" => bs
            .iter()
            .filter(|b| b.node.tag_name().name() == "animRot")
            .find_map(|b| int(b.node.attribute("by")))
            .map(|by| Param::Spin(round_signed(i128::from(by), 60))),
        // R26: `to` wins over `by` (PowerPoint writes a shrink as `to`
        // beside the default `by`).
        "grow-shrink" => bs
            .iter()
            .filter(|b| b.node.tag_name().name() == "animScale")
            .find_map(|b| {
                let p = el(b.node, "to").or_else(|| el(b.node, "by"))?;
                Some(Param::Scale(int(p.attribute("x"))?, int(p.attribute("y"))?))
            }),
        _ => None,
    };
    Effect {
        trigger,
        part,
        param,
        keep: false,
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
        accel: int(ctn.attribute("accel")).unwrap_or(0),
        decel: int(ctn.attribute("decel")).unwrap_or(0),
        auto_rev: auto_rev(Some(ctn)) == 2,
        repeat: rep.map(|r| r as i64),
        fill: ctn.attribute("fill").map(str::to_string),
        bhv: bs.into_iter().map(|b| b.bhv).collect(),
    }
}

/// The effects under one click group, in document order, each started at
/// the summed delays on its path below the group (R6, R9).
fn click_group(group_ctn: Node) -> Vec<Effect> {
    fn visit(list: Option<Node>, offset: i64, out: &mut Vec<Effect>) {
        let Some(list) = list else { return };
        for n in list.children().filter(|c| is_container(*c)) {
            let Some(ctn) = el(n, "cTn") else { continue };
            let at = offset.saturating_add(delay_of(ctn));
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

/// Container nesting and effect count under `p:timing` (R21), without
/// recursion.
fn measure(tm: Node) -> (usize, usize) {
    let (mut depth, mut effects) = (0, 0);
    let mut stack = vec![(tm, 0usize)];
    while let Some((n, d)) = stack.pop() {
        let here = if is_container(n) { d + 1 } else { d };
        depth = depth.max(here);
        if n.tag_name().name() == "cTn" && is_effect(n) {
            effects += 1;
        }
        for c in n.children().filter(|c| c.is_element()) {
            stack.push((c, here));
        }
    }
    (depth, effects)
}

type Steps = (Vec<Vec<Effect>>, Vec<Interactive>);

fn timing(tm: Node) -> Result<Steps, &'static str> {
    if tm.range().len() > TIMING_MAX {
        return Err("timing-too-large");
    }
    let (depth, effects) = measure(tm);
    if depth > NEST_MAX {
        return Err("too-deep");
    }
    if effects > EFFECTS_MAX {
        return Err("too-many-effects");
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
    let groups = seqs
        .iter()
        .find(|c| c.attribute("nodeType") == Some("mainSeq"))
        .map(|m| groups_of(*m))
        .unwrap_or_default();
    if groups.len() > CLICKS_MAX {
        return Err("too-many-clicks");
    }
    // R6: a group with no effects isn't a click.
    let mut steps: Vec<Vec<Effect>> = groups
        .into_iter()
        .map(click_group)
        .filter(|g| !g.is_empty())
        .collect();
    // R8: a first group that doesn't open with a click runs on entry.
    let starts_itself = steps
        .first()
        .and_then(|g| g.first())
        .is_some_and(|e| e.trigger != Trigger::Click);
    if !starts_itself {
        steps.insert(0, Vec::new());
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
                .map(|t| t.spid().to_string()),
            clicks: groups_of(*c)
                .into_iter()
                .map(click_group)
                .filter(|g| !g.is_empty())
                .collect(),
        })
        .collect();
    Ok((steps, interactive))
}

/// A slide's timeline from its root element (`p:sld`) and the size of its
/// part in bytes. Never panics: past a cap, the slide plays as a plain
/// slide with the contract's code in `skipped` (R21, R22).
pub fn parse_sized(sld: Node, part_bytes: usize) -> Timeline {
    if part_bytes > PART_MAX {
        return Timeline {
            skipped: Some("part-too-large"),
            ..Timeline::default()
        };
    }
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
            Err(code) => tl.skipped = Some(code),
        }
    }
    tl
}

/// A slide part's timeline from its XML text.
pub fn parse_xml(xml: &str) -> Timeline {
    if xml.len() > PART_MAX {
        return Timeline {
            skipped: Some("part-too-large"),
            ..Timeline::default()
        };
    }
    match roxmltree::Document::parse(xml) {
        Ok(doc) => parse_sized(doc.root_element(), xml.len()),
        Err(_) => Timeline {
            skipped: Some("unreadable"),
            ..Timeline::default()
        },
    }
}

// ---- what emphasis holds (R24–R31) ----

/// SMIL acceleration (R25): `accel` and `decel` in 100000ths turn linear
/// progress `q` into eased progress with the same end points.
pub fn warp(q: f64, accel: i64, decel: i64) -> f64 {
    let mut a = (accel.max(0)) as f64 / 100000.0;
    let mut d = (decel.max(0)) as f64 / 100000.0;
    if a + d > 1.0 {
        let s = a + d;
        a /= s;
        d /= s;
    }
    if a == 0.0 && d == 0.0 {
        return q;
    }
    let r = 1.0 / (1.0 - a / 2.0 - d / 2.0);
    if q < a {
        return (r * q * q) / (2.0 * a);
    }
    if q <= 1.0 - d {
        return r * (q - a / 2.0);
    }
    let e = 1.0 - q;
    1.0 - (r * e * e) / (2.0 * d)
}

/// Progress (0–1) of a timed node `tau` ms after it begins (R25): None
/// before it begins; `repeat` in 1000ths (None: forever). IEEE doubles in
/// the contract's order of operations, so both parsers land on the same bits.
pub fn progress(
    tau: f64,
    dur: f64,
    repeat: Option<f64>,
    auto_rev: bool,
    accel: i64,
    decel: i64,
) -> Option<f64> {
    if tau < 0.0 {
        return None;
    }
    if dur <= 0.0 {
        return Some(if auto_rev { 0.0 } else { 1.0 });
    }
    let iter = if auto_rev { 2.0 } else { 1.0 };
    let total = repeat.map_or(f64::INFINITY, |r| (dur * iter * r) / 1000.0);
    let s = tau.min(total) / dur;
    if auto_rev {
        let mut pos = s % 2.0;
        if pos == 0.0 && s > 0.0 {
            return Some(if total == 0.0 {
                0.0
            } else {
                warp(0.0, accel, decel)
            });
        }
        if pos > 1.0 {
            pos = 2.0 - pos;
        }
        return Some(warp(pos, accel, decel));
    }
    let mut pos = s % 1.0;
    if pos == 0.0 && s > 0.0 {
        pos = 1.0;
    }
    Some(warp(pos, accel, decel))
}

/// A behaviour's dur with PowerPoint's instant set (dur 1) as 0 (R10).
fn bdur(b: &Bhv) -> Option<i64> {
    let d = b.dur?;
    Some(if matches!(b.kind, BKind::Set { .. }) && d == 1 {
        0
    } else {
        d
    })
}

/// The behaviour's own progress when its effect has ended, or None when it
/// never began (R25).
fn end_progress(e: &Effect, b: &Bhv) -> Option<f64> {
    let (Some(dur), Some(brep), Some(erep)) = (bdur(b), b.repeat, e.repeat) else {
        return None;
    };
    let mut span = 0.0f64;
    for o in &e.bhv {
        let (Some(d), Some(r)) = (bdur(o), o.repeat) else {
            continue;
        };
        let k = if o.auto_rev { 2.0 } else { 1.0 };
        span = span.max(o.delay as f64 + (d as f64 * r as f64 * k) / 1000.0);
    }
    let k = if e.auto_rev { 2.0 } else { 1.0 };
    let total = (span * erep as f64 * k) / 1000.0;
    let q = if span > 0.0 {
        progress(total, span, Some(erep as f64), e.auto_rev, e.accel, e.decel)
    } else {
        Some(1.0)
    };
    let local = q.map_or(0.0, |q| q * span);
    progress(
        local - b.delay as f64,
        dur as f64,
        Some(brep as f64),
        b.auto_rev,
        b.accel,
        b.decel,
    )
}

/// R24: whether a behaviour's value stays once its effect is over.
pub fn holds(e: &Effect, b: &Bhv) -> bool {
    if e.fill.as_deref() == Some("remove") || b.repeat.is_none() || e.repeat.is_none() {
        return false;
    }
    if b.dur.is_none() {
        return matches!(b.kind, BKind::Set { .. });
    }
    matches!(b.fill.as_deref(), Some("hold" | "freeze"))
}

/// `p:anim`'s value at `q` when every value is a plain number (R28).
fn anim_number(tav: &[Tav], q: f64) -> Option<f64> {
    let n = tav.len();
    if n == 0 {
        return None;
    }
    let mut keys: Vec<(f64, f64)> = Vec::with_capacity(n);
    for (i, t) in tav.iter().enumerate() {
        let Some(Tv::Num(v)) = t.val else { return None };
        if t.fmla.as_deref().is_some_and(|f| !f.is_empty()) {
            return None;
        }
        let at = match t.tm {
            Some(tm) => tm as f64 / 100000.0,
            None if n == 1 => 0.0,
            None => i as f64 / (n - 1) as f64,
        };
        keys.push((at, v));
    }
    if q <= keys[0].0 {
        return Some(keys[0].1);
    }
    for i in 1..keys.len() {
        let (a_at, a_v) = keys[i - 1];
        let (z_at, z_v) = keys[i];
        if q <= z_at {
            return Some(if z_at == a_at {
                z_v
            } else {
                a_v + ((z_v - a_v) * (q - a_at)) / (z_at - a_at)
            });
        }
    }
    Some(keys[n - 1].1)
}

const ROTATION_ATTRS: &[&str] = &["r", "ppt_r", "style.rotation"];

fn color_part(attr: &str) -> Option<&'static str> {
    match attr.to_lowercase().as_str() {
        "fillcolor" | "fill.color" => Some("fill"),
        "stroke.color" => Some("line"),
        "style.color" => Some("text"),
        _ => None,
    }
}

/// Held values while the steps are applied, unrounded.
#[derive(Default)]
struct Held {
    scale: BTreeMap<String, (f64, f64)>,
    turn: BTreeMap<String, f64>,
    opacity: BTreeMap<String, f64>,
    color: BTreeMap<String, HeldColors>,
}

enum Change<'a> {
    Scale(&'a Bhv, f64),
    Rot(&'a Bhv, f64),
    Turn(f64),
    Opacity(f64),
    Color(&'static str, &'a Bhv),
    Switch(&'static str, bool, bool),
}

/// The held changes one behaviour makes, if any (R26–R29).
fn change_of(b: &Bhv, q: f64) -> Option<Change<'_>> {
    let has = |a: &str| b.attrs.iter().any(|x| x == a);
    match &b.kind {
        BKind::Scale { .. } => Some(Change::Scale(b, q)),
        BKind::Rot { .. } => Some(Change::Rot(b, q)),
        BKind::Anim { tav, .. } if b.attrs.iter().any(|a| ROTATION_ATTRS.contains(&a.as_str())) => {
            anim_number(tav, q).map(Change::Turn)
        }
        BKind::Anim { tav, .. } if has("style.opacity") => anim_number(tav, q).map(Change::Opacity),
        BKind::Set { to } if has("style.opacity") => {
            let v = match to {
                Some(Tv::Num(v)) => Some(*v),
                Some(Tv::Str(s)) => js_number(s),
                _ => None,
            };
            v.map(Change::Opacity)
        }
        BKind::Color { to, by, .. } if q == 1.0 => {
            let part = b.attrs.iter().find_map(|a| color_part(a))?;
            (to.is_some() || by.is_some()).then_some(Change::Color(part, b))
        }
        BKind::Set { to } if q == 1.0 => {
            let a = b.attrs.first().map(String::as_str).unwrap_or("");
            let v = match to {
                Some(Tv::Str(s)) => s.as_str(),
                Some(Tv::Bool(true)) => "true",
                Some(Tv::Bool(false)) => "false",
                _ => "",
            };
            let part = match a {
                "fill.type" | "fill.on" => "fill",
                "stroke.on" => "line",
                _ => return None,
            };
            if a == "fill.type" {
                (v == "solid").then_some(Change::Switch(part, true, false))
            } else {
                matches!(v, "true" | "false").then(|| Change::Switch(part, false, v == "true"))
            }
        }
        _ => None,
    }
}

fn apply_change(key: &str, c: &Change, held: &mut Held) {
    match c {
        Change::Scale(b, q) => {
            let BKind::Scale { by, from, to } = &b.kind else {
                return;
            };
            let cur = held.scale.get(key).copied().unwrap_or((1.0, 1.0));
            let f = |p: &Option<(f64, f64)>, k: usize| {
                p.map(|p| if k == 0 { p.0 } else { p.1 } / 100000.0)
            };
            let axis = |k: usize| {
                let from = f(from, k).unwrap_or(if k == 0 { cur.0 } else { cur.1 });
                if let Some(to) = f(to, k) {
                    return from + (to - from) * q;
                }
                match f(by, k) {
                    Some(by) => from * (1.0 + (by - 1.0) * q),
                    None => from,
                }
            };
            held.scale.insert(key.to_string(), (axis(0), axis(1)));
        }
        Change::Rot(b, q) => {
            let BKind::Rot { by, from, to } = &b.kind else {
                return;
            };
            let cur = held.turn.get(key).copied().unwrap_or(0.0);
            let from = from.map_or(cur, |f| f as f64 / 60000.0);
            if let Some(to) = to {
                held.turn
                    .insert(key.to_string(), from + (*to as f64 / 60000.0 - from) * q);
            } else if let Some(by) = by {
                held.turn
                    .insert(key.to_string(), from + (*by as f64 / 60000.0) * q);
            }
        }
        Change::Turn(v) => {
            held.turn.insert(key.to_string(), *v);
        }
        Change::Opacity(v) => {
            held.opacity.insert(key.to_string(), *v);
        }
        Change::Color(part, b) => {
            let BKind::Color { to, by, .. } = &b.kind else {
                return;
            };
            let all = held.color.entry(key.to_string()).or_default();
            let c = all.part_mut(part).get_or_insert_with(HeldColor::default);
            if let Some(to) = to {
                c.to = Some(to.clone());
                c.by.clear();
            } else if let Some(by) = by {
                // A chain past `BY_MAX` keeps its first changes (the cap
                // bounds every state's size).
                if c.by.len() < BY_MAX {
                    c.by.push(by.clone());
                }
            }
        }
        Change::Switch(part, solid, on) => {
            let all = held.color.entry(key.to_string()).or_default();
            let c = all.part_mut(part).get_or_insert_with(HeldColor::default);
            if *solid {
                c.solid = true;
            } else {
                c.on = Some(*on);
            }
        }
    }
}

/// One step's held changes, in the order their behaviours end (R30).
fn apply_held(step: &[Effect], held: &mut Held) {
    let mut changes: Vec<(Option<i128>, usize, String, Change)> = Vec::new();
    for e in step {
        for b in &e.bhv {
            let Some(t) = &b.target else { continue };
            if !holds(e, b) {
                continue;
            }
            let q = if b.dur.is_none() {
                Some(1.0)
            } else {
                end_progress(e, b)
            };
            let Some(q) = q else { continue };
            let Some(c) = change_of(b, q) else { continue };
            let at = b.end.map(|end| i128::from(e.start) * 1000 + end);
            changes.push((at, changes.len(), t.key(), c));
        }
    }
    changes.sort_by(|a, b| match (a.0, b.0) {
        (Some(x), Some(y)) => x.cmp(&y).then(a.1.cmp(&b.1)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.1.cmp(&b.1),
    });
    for (_, _, key, c) in &changes {
        apply_change(key, c, held);
    }
}

/// R31: the held values as a state carries them.
fn held_out(held: &Held, st: &mut State) {
    st.scale = held
        .scale
        .iter()
        .map(|(k, (x, y))| (k.clone(), (round4(*x), round4(*y))))
        .filter(|(_, v)| *v != (1.0, 1.0))
        .collect();
    st.turn = held
        .turn
        .iter()
        .map(|(k, d)| (k.clone(), round4(((d % 360.0) + 360.0) % 360.0)))
        .filter(|(_, v)| *v != 0.0 && *v != 360.0)
        .collect();
    st.opacity = held
        .opacity
        .iter()
        .map(|(k, o)| (k.clone(), round4(o.clamp(0.0, 1.0))))
        .filter(|(_, v)| *v != 1.0)
        .collect();
    st.color = held
        .color
        .iter()
        .filter_map(|(k, c)| {
            let keep = |p: &Option<HeldColor>| p.clone().filter(|p| !p.is_empty());
            let out = HeldColors {
                fill: keep(&c.fill),
                line: keep(&c.line),
                text: keep(&c.text),
            };
            (out != HeldColors::default()).then(|| (k.clone(), out))
        })
        .collect();
}

// ---- states ----

/// Numbers and command letters, as the contract tokenizes a path.
fn path_tokens(path: &str) -> Vec<&str> {
    let b = path.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() {
            out.push(&path[i..i + 1]);
            i += 1;
            continue;
        }
        let start = i;
        let mut j = i;
        if b[j] == b'-' {
            j += 1;
        }
        let int_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let mut ok = j > int_start;
        if j < b.len() && b[j] == b'.' {
            let frac = j + 1;
            let mut k = frac;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            if ok || k > frac {
                ok = true;
                j = k;
            }
        }
        if ok {
            if j < b.len() && (b[j] == b'e' || b[j] == b'E') {
                let mut k = j + 1;
                if k < b.len() && (b[k] == b'-' || b[k] == b'+') {
                    k += 1;
                }
                let d = k;
                while k < b.len() && b[k].is_ascii_digit() {
                    k += 1;
                }
                if k > d {
                    j = k;
                }
            }
            out.push(&path[start..j]);
            i = j;
        } else {
            i = start + 1;
        }
    }
    out
}

/// Where a motion path ends, in slide fractions (R19).
pub fn path_end(path: &str) -> (f64, f64) {
    let toks = path_tokens(path);
    let (mut x, mut y, mut sx, mut sy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut cmd = "";
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        if t.len() == 1 && t.as_bytes()[0].is_ascii_alphabetic() {
            cmd = t;
            i += 1;
            match t {
                "Z" | "z" => {
                    x = sx;
                    y = sy;
                }
                "E" | "e" => break,
                _ => {}
            }
            continue;
        }
        let arity = match cmd {
            "M" | "m" | "L" | "l" => 2,
            "C" | "c" => 6,
            _ => break,
        };
        let vals: Option<Vec<f64>> = (0..arity)
            .map(|k| toks.get(i + k).and_then(|v| v.parse::<f64>().ok()))
            .collect();
        let Some(v) = vals else { break };
        i += arity;
        let rel = cmd.as_bytes()[0].is_ascii_lowercase();
        let (nx, ny) = (v[arity - 2], v[arity - 1]);
        if rel {
            x += nx;
            y += ny;
        } else {
            x = nx;
            y = ny;
        }
        if cmd == "M" || cmd == "m" {
            sx = x;
            sy = y;
            // Pairs after a move's first are line-tos (R19).
            cmd = if cmd == "M" { "L" } else { "l" };
        }
    }
    (x, y)
}

/// How a path's end (R19) combines with the offset the target has from
/// paths before it (R18). The contract at 787ec1eb sums them; PowerPoint's
/// own rendering replaces (each path is an offset from the shape's layout
/// position, the latest wins), and the contract will say so: flip
/// `PATHS_REPLACE` when that wording and its goldens are vendored.
pub const PATHS_REPLACE: bool = false;

fn combine_paths(before: (f64, f64), end: (f64, f64)) -> (f64, f64) {
    if PATHS_REPLACE {
        end
    } else {
        (before.0 + end.0, before.1 + end.1)
    }
}

/// R18: 4 decimals, half away from zero, never −0.
fn round4(v: f64) -> f64 {
    let r = v.signum() * (v.abs() * 10_000.0).round() / 10_000.0;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

/// The slide after each step: the targets not on screen (sorted as
/// strings), each target's summed path offset, and what emphasis holds
/// (R24–R31), each map only with targets away from the identity, rounded
/// as the contract writes them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub hidden: Vec<String>,
    pub moved: BTreeMap<String, (f64, f64)>,
    /// Size factors (x, y) of the shape's own size, about its centre (R26).
    pub scale: BTreeMap<String, (f64, f64)>,
    /// Degrees in [0, 360), clockwise, on top of the shape's own rotation (R27).
    pub turn: BTreeMap<String, f64>,
    /// 0–1 (R28).
    pub opacity: BTreeMap<String, f64>,
    /// Colour changes per part (R29).
    pub color: BTreeMap<String, HeldColors>,
}

impl State {
    /// Whether emphasis holds anything in this state.
    pub fn holds(&self) -> bool {
        !(self.scale.is_empty()
            && self.turn.is_empty()
            && self.opacity.is_empty()
            && self.color.is_empty())
    }
}

/// One part's held colour (R29): the last colour set, the changes on top
/// of it in order, and the fill/line switches set with them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeldColor {
    pub to: Option<Arc<Clr>>,
    pub by: Vec<Arc<Clr>>,
    /// `fill.type` set to `solid`.
    pub solid: bool,
    /// `fill.on` / `stroke.on`, as set.
    pub on: Option<bool>,
}

impl HeldColor {
    fn is_empty(&self) -> bool {
        self.to.is_none() && self.by.is_empty() && !self.solid && self.on.is_none()
    }
}

/// A target's held colours, by what they colour.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HeldColors {
    pub fill: Option<HeldColor>,
    pub line: Option<HeldColor>,
    pub text: Option<HeldColor>,
}

impl HeldColors {
    pub fn parts(&self) -> [(&'static str, Option<&HeldColor>); 3] {
        [
            ("fill", self.fill.as_ref()),
            ("line", self.line.as_ref()),
            ("text", self.text.as_ref()),
        ]
    }
    fn part_mut(&mut self, part: &str) -> &mut Option<HeldColor> {
        match part {
            "fill" => &mut self.fill,
            "line" => &mut self.line,
            _ => &mut self.text,
        }
    }
}

/// R16: the targets whose first visibility set, main sequence then the
/// interactive sequences in document order, is `visible`.
pub fn initially_hidden(tl: &Timeline) -> BTreeSet<String> {
    let mut first: BTreeMap<String, bool> = BTreeMap::new();
    let all = tl.steps.iter().flatten().chain(
        tl.interactive
            .iter()
            .flat_map(|i| i.clicks.iter().flatten()),
    );
    for e in all {
        for v in &e.vis {
            if let Some(t) = &v.target {
                first.entry(t.key()).or_insert(v.visible);
            }
        }
    }
    first
        .into_iter()
        .filter(|(_, v)| *v)
        .map(|(k, _)| k)
        .collect()
}

/// A step's visibility sets in the order they end (R17): (key, visible).
pub fn step_events(step: &[Effect]) -> Vec<(String, bool)> {
    let mut ev: Vec<(Option<i128>, usize, String, bool)> = Vec::new();
    for e in step {
        for v in &e.vis {
            if let Some(t) = &v.target {
                let at = v.end.map(|end| i128::from(e.start) * 1000 + end);
                ev.push((at, ev.len(), t.key(), v.visible));
            }
        }
    }
    ev.sort_by(|a, b| match (a.0, b.0) {
        (Some(x), Some(y)) => x.cmp(&y).then(a.1.cmp(&b.1)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.1.cmp(&b.1),
    });
    ev.into_iter().map(|(_, _, k, v)| (k, v)).collect()
}

pub fn states(tl: &Timeline) -> Vec<State> {
    let mut hidden = initially_hidden(tl);
    let mut moved: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut held = Held::default();
    let mut out = Vec::new();
    for step in &tl.steps {
        for (key, visible) in step_events(step) {
            if visible {
                hidden.remove(&key);
            } else {
                hidden.insert(key);
            }
        }
        for e in step.iter().filter(|e| e.name == "path") {
            for (t, p) in &e.motions {
                let Some(t) = t else { continue };
                let end = path_end(p);
                let m = moved.entry(t.key()).or_insert((0.0, 0.0));
                *m = combine_paths(*m, end);
            }
        }
        apply_held(step, &mut held);
        let mut st = State {
            hidden: hidden.iter().cloned().collect(),
            moved: moved
                .iter()
                .map(|(k, (x, y))| (k.clone(), (round4(*x), round4(*y))))
                .collect(),
            ..State::default()
        };
        held_out(&held, &mut st);
        out.push(st);
    }
    out
}

// ---- the golden JSON ----

/// JSON with its keys in the order written: the contract's goldens are
/// `JSON.stringify(v, null, 2)`, compared byte for byte.
#[derive(Debug, Clone, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn s(v: &str) -> J {
        J::Str(v.to_string())
    }
    fn opt_s(v: Option<&str>) -> J {
        v.map_or(J::Null, J::s)
    }
    fn n(v: i64) -> J {
        J::Num(v as f64)
    }
    fn obj(pairs: Vec<(&str, J)>) -> J {
        J::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// `JSON.stringify(self, null, 2)` and a final newline.
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let pad = |out: &mut String, d: usize| {
            out.push('\n');
            for _ in 0..d {
                out.push_str("  ");
            }
        };
        match self {
            J::Null => out.push_str("null"),
            J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            J::Num(v) => out.push_str(&js_number_text(*v)),
            J::Str(s) => js_string(s, out),
            J::Arr(a) if a.is_empty() => out.push_str("[]"),
            J::Obj(o) if o.is_empty() => out.push_str("{}"),
            J::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    pad(out, depth + 1);
                    v.write(out, depth + 1);
                }
                pad(out, depth);
                out.push(']');
            }
            J::Obj(o) => {
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    pad(out, depth + 1);
                    js_string(k, out);
                    out.push_str(": ");
                    v.write(out, depth + 1);
                }
                pad(out, depth);
                out.push('}');
            }
        }
    }

    /// As a serde value, for lookups in tests and tools.
    pub fn value(&self) -> Value {
        match self {
            J::Null => Value::Null,
            J::Bool(b) => json!(b),
            J::Num(v) if v.fract() == 0.0 && v.abs() < 9.0e15 => json!(*v as i64),
            J::Num(v) => json!(v),
            J::Str(s) => json!(s),
            J::Arr(a) => Value::Array(a.iter().map(J::value).collect()),
            J::Obj(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), v.value())).collect()),
        }
    }
}

/// ECMAScript's `Number.prototype.toString` for a finite number.
pub(crate) fn js_number_text(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if !v.is_finite() {
        return "null".into();
    }
    let a = v.abs();
    if (1e-6..1e21).contains(&a) {
        // Rust prints the shortest digits that round-trip, as ECMAScript
        // does, without an exponent in this range.
        return format!("{v}");
    }
    let s = format!("{v:e}");
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

/// `JSON.stringify` of a string.
fn js_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn effect_json(e: &Effect) -> J {
    let mut m = vec![
        ("trigger", J::s(e.trigger.word())),
        ("start", J::n(e.start)),
        ("dur", e.dur.map_or(J::Null, J::n)),
        ("class", J::opt_s(e.class.as_deref())),
        ("preset", J::n(e.preset)),
        ("subtype", J::n(e.subtype)),
        ("effect", J::s(&e.name)),
        ("dir", J::opt_s(e.dir)),
        (
            "target",
            e.target.as_ref().map_or(J::Null, |t| J::Str(t.key())),
        ),
        (
            "sets",
            J::opt_s(e.sets.map(|v| if v { "visible" } else { "hidden" })),
        ),
    ];
    if e.name == "path" {
        m.push(("path", J::opt_s(e.path.as_deref())));
    }
    J::obj(m)
}

pub fn clr_json(c: &Clr) -> J {
    J::obj(vec![
        ("type", J::s(&c.ty)),
        (
            "attrs",
            J::Obj(c.attrs.iter().map(|(k, v)| (k.clone(), J::s(v))).collect()),
        ),
        (
            "mods",
            J::Arr(
                c.mods
                    .iter()
                    .map(|(n, v)| J::obj(vec![("name", J::s(n)), ("val", J::opt_s(v.as_deref()))]))
                    .collect(),
            ),
        ),
    ])
}

fn held_color_json(c: &HeldColor) -> J {
    let mut m = Vec::new();
    if let Some(to) = &c.to {
        m.push(("to", clr_json(to)));
    }
    if !c.by.is_empty() {
        m.push(("by", J::Arr(c.by.iter().map(|b| clr_json(b)).collect())));
    }
    if c.solid {
        m.push(("solid", J::Bool(true)));
    }
    if let Some(on) = c.on {
        m.push(("on", J::Bool(on)));
    }
    J::obj(m)
}

/// A state in the golden's form (R31: held maps only when not empty).
pub fn state_json(s: &State) -> J {
    let pair = |(x, y): (f64, f64)| J::Arr(vec![J::Num(x), J::Num(y)]);
    let mut m = vec![
        ("hidden", J::Arr(s.hidden.iter().map(|h| J::s(h)).collect())),
        (
            "moved",
            J::Obj(s.moved.iter().map(|(k, v)| (k.clone(), pair(*v))).collect()),
        ),
    ];
    if !s.scale.is_empty() {
        m.push((
            "scale",
            J::Obj(s.scale.iter().map(|(k, v)| (k.clone(), pair(*v))).collect()),
        ));
    }
    if !s.turn.is_empty() {
        m.push((
            "turn",
            J::Obj(
                s.turn
                    .iter()
                    .map(|(k, v)| (k.clone(), J::Num(*v)))
                    .collect(),
            ),
        ));
    }
    if !s.opacity.is_empty() {
        m.push((
            "opacity",
            J::Obj(
                s.opacity
                    .iter()
                    .map(|(k, v)| (k.clone(), J::Num(*v)))
                    .collect(),
            ),
        ));
    }
    if !s.color.is_empty() {
        m.push((
            "color",
            J::Obj(
                s.color
                    .iter()
                    .map(|(k, c)| {
                        let parts = c
                            .parts()
                            .into_iter()
                            .filter_map(|(n, p)| p.map(|p| (n.to_string(), held_color_json(p))))
                            .collect();
                        (k.clone(), J::Obj(parts))
                    })
                    .collect(),
            ),
        ));
    }
    J::obj(m)
}

/// One slide in the contract's golden format, keys in its order.
pub fn golden_slide_j(part: &str, id: u32, tl: &Timeline) -> J {
    let transition = tl.transition.as_ref().map_or(J::Null, |t| {
        J::obj(vec![
            ("kind", J::s(&t.kind)),
            ("dir", J::opt_s(t.dir.as_deref())),
            ("dur", J::n(t.dur)),
            ("advanceAfter", t.advance_after.map_or(J::Null, J::n)),
            ("advanceOnClick", J::Bool(t.advance_on_click)),
            ("morph", J::opt_s(t.morph.as_deref())),
        ])
    });
    let steps = J::Arr(
        tl.steps
            .iter()
            .map(|s| J::Arr(s.iter().map(effect_json).collect()))
            .collect(),
    );
    let mut m = vec![
        ("part", J::s(part)),
        ("id", J::n(i64::from(id))),
        ("transition", transition),
        ("steps", steps),
        (
            "states",
            J::Arr(states(tl).iter().map(state_json).collect()),
        ),
        ("interactive", J::n(tl.interactive.len() as i64)),
    ];
    if let Some(why) = tl.skipped {
        m.push(("approximate", J::s(why)));
    }
    J::obj(m)
}

/// One slide in the contract's golden format, as a value.
pub fn golden_slide(part: &str, id: u32, tl: &Timeline) -> Value {
    golden_slide_j(part, id, tl).value()
}

/// A deck's golden file, as the TypeScript parser writes it.
pub fn golden_deck_text(deck: &str, slides: &[(String, u32, &Timeline)]) -> String {
    J::obj(vec![
        ("deck", J::s(deck)),
        (
            "slides",
            J::Arr(
                slides
                    .iter()
                    .map(|(p, id, tl)| golden_slide_j(p, *id, tl))
                    .collect(),
            ),
        ),
    ])
    .pretty()
}

// ---- the timeline as text ----
//
// What the text carries, per effect: its step, trigger, own delay,
// duration (or `indefinite`), the vocabulary name with side and a subtype
// other than the usual one, a motion path's string, the target (shape id,
// paragraphs, background, `part` for a part of a shape), what it sets
// visibility to when its class doesn't say, and, shown read-only, a spin's
// angle and a grow/shrink's scale. Effects outside the vocabulary are `keep`
// lines: class and preset numbers, target, trigger and timing.
//
// What it does not carry: repeatCount and autoRev (only the duration they
// make), accelerate/decelerate, emphasis parameters other than spin angle
// and scale (colours, transparency amount, teeter's swings, …), motion-path
// attributes other than the path (origin, edit mode, rotation), the delays
// of intermediate containers (folded into each effect's start), build
// labels (`p:bldLst`), sounds, and anything a keep line stands for.
//
// So the rule for the writing stage: an effect whose text is unchanged
// keeps its original XML exactly; only a changed or new effect is written
// from a stencil, and a keep line is never rewritten.

/// Seconds and delays in the text: at most an hour, at most 3 decimals.
pub const TEXT_TIME_MAX: i64 = 3_600_000;
/// A name in quotes is cut to this many characters (it is a label only).
pub const NAME_MAX: usize = 80;
/// A motion path prints inline up to this long; longer is a keep line.
pub const PATH_TEXT_MAX: usize = 300;
const CLASSES: &[&str] = &["entr", "exit", "emph", "path", "verb", "mediacall"];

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

/// `0.25` → 250 ms: digits, at most 3 decimals, at most an hour.
fn parse_ms(t: &str) -> Result<i64, String> {
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    let ok = !int.is_empty()
        && int.len() <= 7
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
        && (t.contains('.') == !frac.is_empty());
    if !ok {
        return Err(format!("{t}: a time is like 0.5 (seconds)"));
    }
    if frac.len() > 3 {
        return Err(format!("{t}: at most 3 decimals (milliseconds)"));
    }
    let whole: i64 = int.parse().map_err(|_| format!("{t}: too large"))?;
    let mut f: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse().unwrap_or(0)
    };
    for _ in frac.len()..3 {
        f *= 10;
    }
    let v = whole
        .checked_mul(1000)
        .and_then(|v| v.checked_add(f))
        .ok_or_else(|| format!("{t}: too large"))?;
    if v > TEXT_TIME_MAX {
        return Err(format!("{t}s: over an hour"));
    }
    Ok(v)
}

/// Thousandths as a decimal: `360000` → `360`, `1500` → `1.5`.
fn milli(v: i64) -> String {
    secs(v)
}

fn parse_milli(t: &str) -> Result<i64, String> {
    let (neg, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t),
    };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    if int.is_empty()
        || int.len() > 9
        || !int.bytes().all(|b| b.is_ascii_digit())
        || frac.len() > 3
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || (body.contains('.') && frac.is_empty())
    {
        return Err(format!("{t}: a number with at most 3 decimals"));
    }
    let mut f: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse().unwrap_or(0)
    };
    for _ in frac.len()..3 {
        f *= 10;
    }
    let v = int.parse::<i64>().unwrap_or(0) * 1000 + f;
    Ok(if neg { -v } else { v })
}

/// A name or class in quotes, every control character escaped.
pub fn quote(name: &str) -> String {
    let mut s = String::from("\"");
    for c in name.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\t' => s.push_str("\\t"),
            c if c.is_control() => s.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

/// A label: quoted and cut to `NAME_MAX` characters.
pub fn label(name: &str) -> String {
    if name.chars().count() > NAME_MAX {
        quote(&format!(
            "{}…",
            name.chars().take(NAME_MAX - 1).collect::<String>()
        ))
    } else {
        quote(name)
    }
}

/// A motion path the text can carry inline.
fn path_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= PATH_TEXT_MAX
        && p.bytes().all(|b| {
            b.is_ascii_digit()
                || matches!(
                    b,
                    b'M' | b'L'
                        | b'C'
                        | b'Z'
                        | b'E'
                        | b'm'
                        | b'l'
                        | b'c'
                        | b'z'
                        | b' '
                        | b'.'
                        | b'-'
                        | b','
                )
        })
}

fn time_ok(e: &Effect) -> bool {
    e.delay <= TEXT_TIME_MAX && e.dur.is_none_or(|d| d <= TEXT_TIME_MAX)
}

impl Effect {
    /// Printed as a `keep` line: outside the vocabulary, no target, an
    /// unknown class, a path the text can't carry, or times over an hour.
    pub fn as_keep(&self) -> bool {
        self.kept()
            || self.keep
            || !CLASSES.contains(&self.class_str())
            || self.path.as_deref().is_some_and(|p| !path_ok(p))
            || !time_ok(self)
    }
}

fn param_text(p: Param) -> String {
    match p {
        Param::Spin(m) => format!("{}°", milli(m)),
        Param::Scale(x, y) if x == y => format!("{}%", milli(x)),
        Param::Scale(x, y) => format!("{}%x{}%", milli(x), milli(y)),
    }
}

fn delay_text(d: i64) -> String {
    if d > 0 && d <= TEXT_TIME_MAX {
        format!(" +{}s", secs(d))
    } else {
        String::new()
    }
}

struct Printer<'a> {
    names: &'a dyn Fn(u32) -> Option<String>,
    named: HashSet<String>,
}

impl Printer<'_> {
    /// `#5 "Body"` the first time an id appears on the slide, `#5` after.
    fn shape(&mut self, spid: &str) -> String {
        let mut s = format!("#{spid}");
        if self.named.insert(spid.to_string()) {
            if let Some(n) = spid
                .parse::<u32>()
                .ok()
                .and_then(|id| (self.names)(id))
                .filter(|n| !n.is_empty())
            {
                s.push(' ');
                s.push_str(&label(&n));
            }
        }
        s
    }

    fn effect(&mut self, e: &Effect) -> String {
        let mut s;
        if e.as_keep() {
            // `entr 25/0 #7 "Boomerang"`: class and preset numbers as written.
            s = match e.class_str() {
                "" => "none".to_string(),
                c if CLASSES.contains(&c) => c.to_string(),
                c => quote(c),
            };
            s.push_str(&format!(" {}/{}", e.preset, e.subtype));
            if let Some(p) = e.path.as_deref().filter(|p| path_ok(p)) {
                s.push_str(&format!(" [{p}]"));
            }
        } else {
            s = e.name.clone();
            if e.name == "path" && e.preset != 0 {
                s.push_str(&format!(":{}", e.preset));
            }
            if has_sides(&e.name) {
                if e.dir.is_none() {
                    s.push_str(&format!("/{}", e.subtype));
                }
            } else if e.subtype != usual_subtype(stem(&e.name)) {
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
            if let Some(p) = e.param {
                s.push(' ');
                s.push_str(&param_text(p));
            }
            if let Some(p) = &e.path {
                s.push_str(&format!(" [{p}]"));
            }
        }
        s.push(' ');
        s.push_str(&self.target(e.target.as_ref()));
        if e.part {
            s.push_str(" part");
        }
        if e.sets != sets_for(e.class_str()) {
            s.push_str(match e.sets {
                Some(true) => " sets=visible",
                Some(false) => " sets=hidden",
                None => " sets=none",
            });
        }
        match e.dur {
            None => s.push_str(" indefinite"),
            Some(0) => {}
            Some(d) if d <= TEXT_TIME_MAX => s.push_str(&format!(" {}s", secs(d))),
            Some(_) => {}
        }
        s
    }

    fn target(&mut self, t: Option<&Target>) -> String {
        match t {
            None => "#none".to_string(),
            Some(Target::Shape(id)) => self.shape(id),
            Some(Target::Bg(id)) => format!("{} ¶bg", self.shape(id)),
            Some(Target::Paras(id, a, b)) => {
                let sh = self.shape(id);
                if a == b {
                    format!("{sh} ¶{}", u64::from(*a) + 1)
                } else {
                    format!("{sh} ¶{}-{}", u64::from(*a) + 1, u64::from(*b) + 1)
                }
            }
        }
    }

    /// `with +0.2s: fade-in #3 0.5s` (the lead and the effect).
    fn segment(&mut self, lead: &str, e: &Effect) -> String {
        format!("{lead}{}: {}", delay_text(e.delay), self.effect(e))
    }

    /// A step's line, its segments; `max` cuts it ("… and N more effects").
    fn line(&mut self, head: &str, default: Trigger, effects: &[&Effect], max: usize) -> String {
        let mut s = String::from(head);
        for (i, e) in effects.iter().enumerate() {
            let lead = if i == 0 {
                if e.trigger != default {
                    format!(" {}", e.trigger.word())
                } else {
                    String::new()
                }
            } else {
                format!(" ; {}", e.trigger.word())
            };
            let seg = self.segment(&lead, e);
            if i > 0 && s.len() + seg.len() > max {
                s.push_str(&format!(" … and {} more effects", effects.len() - i));
                break;
            }
            s.push_str(&seg);
        }
        s
    }
}

pub fn transition_text(t: &Transition) -> String {
    let plain =
        |v: &str| !v.is_empty() && v.len() <= 16 && v.bytes().all(|b| b.is_ascii_alphanumeric());
    let mut s = format!("transition: {}", t.kind);
    if let Some(e) = t.element.as_deref().filter(|e| plain(e)) {
        s.push_str(&format!(":{e}"));
    }
    if let Some(d) = t.dir.as_deref().filter(|d| plain(d)) {
        s.push_str(&format!(" dir={d}"));
    }
    if let Some(m) = &t.morph {
        s.push_str(match m.as_str() {
            "byWord" => " by-word",
            "byChar" => " by-char",
            _ => " by-object",
        });
    }
    s.push_str(&format!(" {}s", secs(t.dur.min(TEXT_TIME_MAX))));
    if let Some(a) = t.advance_after {
        s.push_str(&format!(" after {}s", secs(a.min(TEXT_TIME_MAX))));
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
    render_within(tl, names, usize::MAX)
}

/// The text for people and agents to read: each line at most 400
/// characters, at most `lines` lines.
pub fn render_display(
    tl: &Timeline,
    names: &dyn Fn(u32) -> Option<String>,
    lines: usize,
) -> Vec<String> {
    let mut out = render_within(tl, names, 400);
    if out.len() > lines {
        let more = out.len() - (lines - 1);
        out.truncate(lines - 1);
        out.push(format!("… and {more} more lines"));
    }
    out
}

fn render_within(tl: &Timeline, names: &dyn Fn(u32) -> Option<String>, max: usize) -> Vec<String> {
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
        let shown: Vec<&Effect> = step.iter().filter(|e| !e.as_keep()).collect();
        if !shown.is_empty() {
            out.push(p.line(&head, default, &shown, max));
        }
        for (i, e) in step.iter().enumerate().filter(|(_, e)| e.as_keep()) {
            let lead = format!("keep {k}.{} {}", i + 1, e.trigger.word());
            out.push(p.segment(&lead, e));
        }
    }
    for i in &tl.interactive {
        let who = match &i.trigger {
            Some(id) => p.shape(id),
            None => "#none".to_string(),
        };
        for click in &i.clicks {
            let all: Vec<&Effect> = click.iter().collect();
            if !all.is_empty() {
                out.push(p.line(&format!("trigger {who}"), Trigger::Click, &all, max));
            }
        }
    }
    out
}

/// Each effect as text without its step or name labels, with step markers
/// (`» click`) between steps and `trigger` lines last: what the change
/// report aligns, so an inserted click doesn't move every later line.
pub fn effect_items(tl: &Timeline) -> Vec<String> {
    let mut p = Printer {
        names: &|_| None,
        named: HashSet::new(),
    };
    let mut out = Vec::new();
    for (k, step) in tl.steps.iter().enumerate() {
        if k > 0 {
            out.push("» click".to_string());
        }
        for e in step {
            let lead = if e.as_keep() {
                format!("keep {}", e.trigger.word())
            } else {
                e.trigger.word().to_string()
            };
            out.push(p.segment(&lead, e));
        }
    }
    for i in &tl.interactive {
        let who = i.trigger.as_deref().unwrap_or("none").to_string();
        for click in &i.clicks {
            for e in click {
                out.push(format!("trigger #{who} {}", p.segment(e.trigger.word(), e)));
            }
        }
    }
    out
}

// ---- reading the text back ----

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Word(String),
    Quoted(String),
    Path(String),
    Colon,
    Semi,
}

fn unescape(chars: &mut std::iter::Peekable<std::str::Chars>) -> Result<String, String> {
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Ok(out),
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    if chars.next() != Some('{') {
                        return Err("\\u needs {hex}".into());
                    }
                    let mut hex = String::new();
                    loop {
                        match chars.next() {
                            Some('}') => break,
                            Some(h) if h.is_ascii_hexdigit() && hex.len() < 6 => hex.push(h),
                            _ => return Err("\\u{…} holds up to 6 hex digits".into()),
                        }
                    }
                    let v =
                        u32::from_str_radix(&hex, 16).map_err(|_| "\\u{} is empty".to_string())?;
                    out.push(char::from_u32(v).ok_or("\\u{…} is not a character")?);
                }
                _ => return Err("a quote holds \\\" \\\\ \\n \\t or \\u{…}".into()),
            },
            c => out.push(c),
        }
    }
    Err("a quote isn't closed".into())
}

fn lex(line: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    let mut word = String::new();
    let flush = |w: &mut String, out: &mut Vec<Tok>| {
        if w.is_empty() {
            return;
        }
        if let Some(stem) = w.strip_suffix(':') {
            if !stem.is_empty() {
                out.push(Tok::Word(stem.to_string()));
            }
            out.push(Tok::Colon);
        } else {
            out.push(Tok::Word(w.clone()));
        }
        w.clear();
    };
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => flush(&mut word, &mut out),
            ';' => {
                flush(&mut word, &mut out);
                out.push(Tok::Semi);
            }
            '"' if word.is_empty() => out.push(Tok::Quoted(unescape(&mut chars)?)),
            '[' if word.is_empty() => {
                let mut p = String::new();
                loop {
                    match chars.next() {
                        Some(']') => break,
                        Some(c) => p.push(c),
                        None => return Err("a path's [ isn't closed".into()),
                    }
                }
                out.push(Tok::Path(p));
            }
            c => word.push(c),
        }
    }
    flush(&mut word, &mut out);
    Ok(out)
}

struct Toks {
    t: Vec<Tok>,
    i: usize,
}

impl Toks {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        t
    }
    fn word(&self) -> Option<&str> {
        match self.peek() {
            Some(Tok::Word(w)) => Some(w),
            _ => None,
        }
    }
    fn rest(&self) -> String {
        self.t[self.i.min(self.t.len())..]
            .iter()
            .map(|t| match t {
                Tok::Word(w) => w.clone(),
                Tok::Quoted(q) => quote(q),
                Tok::Path(p) => format!("[{p}]"),
                Tok::Colon => ":".into(),
                Tok::Semi => ";".into(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A preset or subtype: an optional `-` and 1–9 digits.
fn preset_num(s: &str) -> Option<i64> {
    let d = s.strip_prefix('-').unwrap_or(s);
    (!d.is_empty() && d.len() <= 9 && d.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())?
}

fn numbers_pair(w: &str) -> Option<(i64, i64)> {
    let (a, b) = w.split_once('/')?;
    Some((preset_num(a)?, preset_num(b)?))
}

/// The lead before `:`: trigger words and a `+0.2s` delay.
fn lead(t: &mut Toks, default: Trigger) -> Result<(Trigger, i64), String> {
    let mut trig = None;
    let mut delay = None;
    loop {
        match t.peek() {
            Some(Tok::Colon) => {
                t.next();
                return Ok((trig.unwrap_or(default), delay.unwrap_or(0)));
            }
            Some(Tok::Word(w)) => {
                if let Some(tr) = Trigger::from_word(w) {
                    if trig.is_some() || delay.is_some() {
                        return Err(format!("{w}: one trigger, before the delay"));
                    }
                    trig = Some(tr);
                } else if let Some(d) = w.strip_prefix('+').and_then(|d| d.strip_suffix('s')) {
                    if delay.is_some() {
                        return Err(format!("{w}: one delay"));
                    }
                    delay = Some(parse_ms(d)?);
                } else if w.starts_with('-') {
                    return Err(format!("{w}: a delay can't be negative"));
                } else {
                    return Err(format!("{w}: expected click, with, after, +0.5s or `:`"));
                }
                t.next();
            }
            _ => return Err(format!("expected `:` at \"{}\"", t.rest())),
        }
    }
}

fn blank_effect(trigger: Trigger, delay: i64) -> Effect {
    Effect {
        trigger,
        part: false,
        param: None,
        keep: false,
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
        accel: 0,
        decel: 0,
        auto_rev: false,
        repeat: Some(1000),
        fill: None,
        bhv: Vec::new(),
    }
}

fn effect_text(t: &mut Toks, trigger: Trigger, delay: i64) -> Result<Effect, String> {
    let mut e = blank_effect(trigger, delay);
    let head = t.next().ok_or("no effect after `:`")?;
    let raw_class = match &head {
        Tok::Quoted(c) => Some(c.clone()),
        Tok::Word(w) if w == "none" || CLASSES.contains(&w.as_str()) => {
            if t.word().is_some_and(|n| n.contains('/')) {
                Some(if w == "none" {
                    String::new()
                } else {
                    w.clone()
                })
            } else {
                None
            }
        }
        _ => None,
    };
    let head = match head {
        Tok::Word(w) => w,
        Tok::Quoted(_) => String::new(),
        other => return Err(format!("{other:?}: an effect starts with its name")),
    };
    if let Some(class) = raw_class {
        let nums = t.word().unwrap_or("").to_string();
        let (p, s) = numbers_pair(&nums)
            .ok_or_else(|| format!("{nums}: preset/subtype, 1–9 digits each"))?;
        t.next();
        e.class = (!class.is_empty()).then_some(class);
        e.preset = p;
        e.subtype = s;
        e.name = vocab(e.class_str(), p, s).0;
    } else {
        let (base, sub) = match head.split_once('/') {
            Some((b, s)) => (
                b.to_string(),
                Some(preset_num(s).ok_or_else(|| format!("{head}: /N is 1–9 digits"))?),
            ),
            None => (head.clone(), None),
        };
        let (name, preset) = match base.split_once(':') {
            Some((n, p)) => (
                n.to_string(),
                Some(preset_num(p).ok_or_else(|| format!("{head}: :N is 1–9 digits"))?),
            ),
            None => (base, None),
        };
        if preset.is_some() && name != "path" {
            return Err(format!("{head}: only path takes :N"));
        }
        let (class, pid) =
            unvocab(&name).ok_or_else(|| format!("{name}: not an effect Chimaera knows"))?;
        if t.word()
            .is_some_and(|n| numbers_pair(n).is_some() || n.contains('/'))
        {
            return Err(format!(
                "{name} is in the vocabulary: no preset numbers after it"
            ));
        }
        e.class = Some(class.into());
        e.preset = preset.unwrap_or(pid);
        e.subtype = sub.unwrap_or_else(|| usual_subtype(stem(&name)));
        if let Some(w) = t.word() {
            if let Some(sd) = w.strip_prefix("from-").or_else(|| w.strip_prefix("to-")) {
                if !has_sides(&name) {
                    return Err(format!("{name} has no side"));
                }
                if (class == "exit") != w.starts_with("to-") {
                    return Err(format!("{w}: an entrance comes from-, an exit goes to-"));
                }
                e.subtype = side_subtype(sd)
                    .ok_or_else(|| format!("{w}: a side is top, right, bottom or left"))?;
                t.next();
            } else if has_sides(&name) && sub.is_none() {
                return Err(format!("{name} needs a side (from-left, …) or /N"));
            }
        } else if has_sides(&name) && sub.is_none() {
            return Err(format!("{name} needs a side (from-left, …) or /N"));
        }
        if has_sides(&name) {
            e.dir = side(e.subtype);
        }
        if let Some(w) = t.word().map(str::to_string) {
            if name == "spin" {
                if let Some(d) = w.strip_suffix('°') {
                    e.param = Some(Param::Spin(parse_milli(d)?));
                    t.next();
                }
            } else if name == "grow-shrink" && w.ends_with('%') {
                let (x, y) = match w.split_once("%x") {
                    Some((x, y)) => (x.to_string(), y.strip_suffix('%').unwrap_or(y).to_string()),
                    None => {
                        let x = w.strip_suffix('%').unwrap_or(&w).to_string();
                        (x.clone(), x)
                    }
                };
                e.param = Some(Param::Scale(parse_milli(&x)?, parse_milli(&y)?));
                t.next();
            }
        }
        e.name = name;
    }
    if let Some(Tok::Path(p)) = t.peek() {
        if e.name != "path" && raw_class_is_none(&e) {
            return Err("only a path effect has a [path]".into());
        }
        if !path_ok(p) {
            return Err("a path holds M L C Z E, numbers, spaces, . - ,".into());
        }
        e.path = Some(p.clone());
        t.next();
    }
    let target = t.word().unwrap_or("").to_string();
    e.target = if target == "#none" {
        None
    } else {
        Some(Target::Shape(spid(target.strip_prefix('#')).ok_or_else(
            || format!("{target}: a shape is #id (1–10 digits)"),
        )?))
    };
    t.next();
    if let Some(Tok::Quoted(_)) = t.peek() {
        t.next();
    }
    let (mut paras, mut part, mut sets, mut dur) = (false, false, None, None);
    loop {
        let w = match t.peek() {
            None | Some(Tok::Semi) => break,
            Some(Tok::Word(w)) => w.clone(),
            Some(_) => return Err(format!("unexpected \"{}\"", t.rest())),
        };
        if let Some(p) = w.strip_prefix('¶') {
            if paras {
                return Err(format!("{w}: one ¶"));
            }
            paras = true;
            let id = e
                .target
                .as_ref()
                .ok_or("¶ needs a shape")?
                .spid()
                .to_string();
            e.target = Some(if p == "bg" {
                Target::Bg(id)
            } else {
                let (a, b) = p.split_once('-').unwrap_or((p, p));
                let num = |v: &str| -> Result<u32, String> {
                    if v.is_empty() || v.len() > 9 || !v.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(format!("{w}: ¶ takes numbers from 1"));
                    }
                    v.parse().map_err(|_| format!("{w}: too large"))
                };
                let (a, b) = (num(a)?, num(b)?);
                if a == 0 || b < a {
                    return Err(format!("{w}: ¶ counts from 1, low to high"));
                }
                Target::Paras(id, a - 1, b - 1)
            });
        } else if w == "part" {
            if part {
                return Err("one part".into());
            }
            part = true;
        } else if let Some(v) = w.strip_prefix("sets=") {
            if sets.is_some() {
                return Err("one sets=".into());
            }
            sets = Some(match v {
                "visible" => Some(true),
                "hidden" => Some(false),
                "none" => None,
                _ => return Err(format!("{w}: sets=visible, hidden or none")),
            });
        } else if w == "indefinite" || w.ends_with('s') {
            if dur.is_some() {
                return Err(format!("{w}: one duration"));
            }
            dur = Some(if w == "indefinite" {
                None
            } else {
                if w.starts_with('-') {
                    return Err(format!("{w}: a duration can't be negative"));
                }
                Some(parse_ms(&w[..w.len() - 1])?)
            });
        } else {
            return Err(format!("{w}: unexpected"));
        }
        t.next();
    }
    e.part = part;
    e.dur = dur.unwrap_or(Some(0));
    e.sets = sets.unwrap_or_else(|| sets_for(e.class_str()));
    if let Some(v) = e.sets {
        // As PowerPoint writes them: an entrance's set at 0, an exit's in
        // the effect's last millisecond.
        let end = if v {
            Some(0)
        } else {
            e.dur.map(|d| i128::from((d - 1).max(0)) * 1000)
        };
        e.vis.push(Vis {
            end,
            target: e.target.clone(),
            visible: v,
        });
    }
    if let Some(p) = &e.path {
        e.motions.push((e.target.clone(), p.clone()));
    }
    Ok(e)
}

fn raw_class_is_none(e: &Effect) -> bool {
    e.name != "other"
}

/// Effects separated by `;`, then nothing.
fn effects_line(t: &mut Toks, default: Trigger) -> Result<Vec<Effect>, String> {
    let mut out = Vec::new();
    let (tr, d) = lead(t, default)?;
    out.push(effect_text(t, tr, d)?);
    while let Some(Tok::Semi) = t.peek() {
        t.next();
        let (tr, d) = lead(t, Trigger::With)?;
        out.push(effect_text(t, tr, d)?);
    }
    if t.peek().is_some() {
        return Err(format!("unexpected \"{}\"", t.rest()));
    }
    Ok(out)
}

/// Starts from triggers, delays and durations, as PowerPoint lays them
/// out: a `with` starts with its group, an `after` (or a click) starts a
/// new group when everything before it has ended.
pub fn lay_out(effects: &mut [Effect]) {
    let (mut group_start, mut group_end) = (0i64, 0i64);
    for (i, e) in effects.iter_mut().enumerate() {
        if i > 0 && e.trigger != Trigger::With {
            group_start = group_end;
        }
        e.start = group_start.saturating_add(e.delay);
        if let Some(end) = e.end() {
            group_end = group_end.max(end);
        }
    }
}

fn parse_transition(t: &mut Toks) -> Result<Transition, String> {
    let mut tr = Transition {
        kind: String::new(),
        element: None,
        dir: None,
        dur: 0,
        advance_after: None,
        advance_on_click: true,
        morph: None,
    };
    let kind = t.word().ok_or("transition: which?")?.to_string();
    t.next();
    match kind.split_once(':') {
        Some(("other", e)) if !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()) => {
            tr.kind = "other".into();
            tr.element = Some(e.to_string());
        }
        Some(_) => return Err(format!("transition {kind}: only other takes :element")),
        None => tr.kind = kind.clone(),
    }
    if !matches!(
        tr.kind.as_str(),
        "none" | "fade" | "fade-black" | "push" | "wipe" | "cut" | "morph" | "other"
    ) {
        return Err(format!("transition {kind}: not one Chimaera knows"));
    }
    let mut seen: HashSet<&'static str> = HashSet::new();
    let mut once = |what: &'static str| -> Result<(), String> {
        if seen.insert(what) {
            Ok(())
        } else {
            Err(format!("transition: {what} twice"))
        }
    };
    while let Some(tok) = t.next() {
        let Tok::Word(w) = tok else {
            return Err(format!("transition: unexpected \"{}\"", t.rest()));
        };
        match w.as_str() {
            "after" => {
                once("after")?;
                let v = t
                    .word()
                    .and_then(|v| v.strip_suffix('s'))
                    .ok_or("after needs a time like 3s")?
                    .to_string();
                tr.advance_after = Some(parse_ms(&v)?);
                t.next();
            }
            "no-click" => {
                once("no-click")?;
                tr.advance_on_click = false;
            }
            "by-object" | "by-word" | "by-char" => {
                once("by-")?;
                if tr.kind != "morph" {
                    return Err(format!("{w}: only morph"));
                }
                tr.morph = Some(
                    match w.as_str() {
                        "by-word" => "byWord",
                        "by-char" => "byChar",
                        _ => "byObject",
                    }
                    .into(),
                );
            }
            w if w.starts_with("dir=") => {
                once("dir")?;
                let d = &w[4..];
                if d.is_empty() || d.len() > 16 || !d.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return Err(format!("{w}: dir=l, r, u, d …"));
                }
                tr.dir = Some(d.to_string());
            }
            w if w.ends_with('s') && !w.starts_with('-') => {
                once("duration")?;
                tr.dur = parse_ms(&w[..w.len() - 1])?;
            }
            w => return Err(format!("transition: {w}: unexpected")),
        }
    }
    if !seen.contains("duration") {
        return Err("transition: give its duration, like 0.5s".into());
    }
    if tr.kind == "morph" && tr.morph.is_none() {
        tr.morph = Some("byObject".into());
    }
    Ok(tr)
}

/// The text `render` writes, read back into a timeline. It refuses what it
/// would have to guess: each error names the line and the reason. Names in
/// quotes are labels only; ids carry the meaning.
pub fn parse_text(text: &str) -> Result<Timeline, String> {
    let mut tl = Timeline::default();
    let mut keeps: Vec<(usize, usize, Effect)> = Vec::new();
    let mut step_seen: HashSet<usize> = HashSet::new();
    let mut keep_seen: HashSet<(usize, usize)> = HashSet::new();
    let mut cur: Option<usize> = None;
    let mut triggers_started = false;
    for (n, line) in text.lines().enumerate() {
        let at = |e: String| format!("line {}: {e}", n + 1);
        let line = line.trim();
        // Empty, or derived (`= after click 2: …`, what emphasis holds):
        // nothing to read back.
        if line.is_empty() || line.starts_with('=') {
            continue;
        }
        let mut t = Toks {
            t: lex(line).map_err(at)?,
            i: 0,
        };
        let first = t.word().unwrap_or("").to_string();
        // Steps come in order: the same step again (its keep lines) or the next.
        let mut step_at = |k: usize, t_started: bool| -> Result<(), String> {
            if t_started {
                return Err("steps come before trigger lines".into());
            }
            let ok = match cur {
                None => k <= 1,
                Some(c) => k == c || k == c + 1,
            };
            if !ok {
                return Err(match cur {
                    Some(c) if k < c => format!("step {k} after step {c}: steps go in order"),
                    Some(c) => format!("step {k} after step {c}: a step is missing"),
                    None => format!("step {k} first: steps start at on-load or 1 click"),
                });
            }
            cur = Some(k);
            Ok(())
        };
        if first == "transition" && t.t.get(1) == Some(&Tok::Colon) {
            if tl.transition.is_some() {
                return Err(at("a second transition line".into()));
            }
            t.i = 2;
            tl.transition = Some(parse_transition(&mut t).map_err(at)?);
        } else if first == "keep" {
            t.next();
            let addr = t.word().unwrap_or("").to_string();
            t.next();
            let (k, i) = addr
                .split_once('.')
                .and_then(|(a, b)| {
                    let ok = |v: &str| {
                        !v.is_empty() && v.len() <= 4 && v.bytes().all(|c| c.is_ascii_digit())
                    };
                    (ok(a) && ok(b))
                        .then(|| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))?
                })
                .filter(|(_, i)| *i >= 1)
                .ok_or_else(|| at(format!("{addr}: keep is addressed step.index (from 1)")))?;
            if k > CLICKS_MAX {
                return Err(at(format!("more than {CLICKS_MAX} clicks")));
            }
            step_at(k, triggers_started).map_err(at)?;
            if !keep_seen.insert((k, i)) {
                return Err(at(format!("keep {k}.{i} twice")));
            }
            let (tr, d) = lead(&mut t, Trigger::Click).map_err(at)?;
            let mut e = effect_text(&mut t, tr, d).map_err(at)?;
            e.keep = true;
            if t.peek().is_some() {
                return Err(at(format!("unexpected \"{}\"", t.rest())));
            }
            keeps.push((k, i, e));
        } else if first == "trigger" {
            triggers_started = true;
            t.next();
            let who = t.word().unwrap_or("").to_string();
            let id = if who == "#none" {
                None
            } else {
                Some(spid(who.strip_prefix('#')).ok_or_else(|| at(format!("{who}: trigger #id")))?)
            };
            t.next();
            if let Some(Tok::Quoted(_)) = t.peek() {
                t.next();
            }
            let mut effects = effects_line(&mut t, Trigger::Click).map_err(at)?;
            lay_out(&mut effects);
            match tl.interactive.last_mut() {
                Some(last) if last.trigger == id => last.clicks.push(effects),
                _ => tl.interactive.push(Interactive {
                    trigger: id,
                    clicks: vec![effects],
                }),
            }
        } else {
            let (k, default) = if first == "on-load" {
                t.next();
                (0, Trigger::With)
            } else {
                let ok = !first.is_empty()
                    && first.len() <= 4
                    && first.bytes().all(|b| b.is_ascii_digit());
                let k = if ok {
                    first.parse::<usize>().unwrap_or(0)
                } else {
                    0
                };
                t.next();
                if !ok || k == 0 || t.word() != Some("click") {
                    return Err(at(format!(
                        "\"{line}\": a line is on-load:, N click:, keep N.i, trigger #id or transition:"
                    )));
                }
                t.next();
                (k, Trigger::Click)
            };
            if k > CLICKS_MAX {
                return Err(at(format!("more than {CLICKS_MAX} clicks")));
            }
            step_at(k, triggers_started).map_err(at)?;
            if !step_seen.insert(k) {
                return Err(at(format!(
                    "{} twice",
                    if k == 0 {
                        "on-load".to_string()
                    } else {
                        format!("{k} click")
                    }
                )));
            }
            let effects = effects_line(&mut t, default).map_err(at)?;
            if tl.steps.len() <= k {
                tl.steps.resize(k + 1, Vec::new());
            }
            tl.steps[k] = effects;
        }
    }
    keeps.sort_by_key(|(k, i, _)| (*k, *i));
    for (k, i, e) in keeps {
        if tl.steps.len() <= k {
            tl.steps.resize(k + 1, Vec::new());
        }
        let step = &mut tl.steps[k];
        if i - 1 > step.len() {
            return Err(format!(
                "keep {k}.{i}: step {k} has only {} effects before it",
                step.len()
            ));
        }
        step.insert(i - 1, e);
    }
    if tl.steps[0]
        .first()
        .is_some_and(|e| e.trigger == Trigger::Click)
    {
        return Err("on-load can't start with a click: put it in 1 click".into());
    }
    for (k, step) in tl.steps.iter().enumerate().skip(1) {
        if step.is_empty() {
            return Err(format!("{k} click has no effects"));
        }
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
        "emphasis",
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

    /// Every golden the TypeScript parser wrote, decks and cases: this
    /// parser must agree with each, and each input must have its golden.
    #[test]
    fn golden_parity() {
        let jsons = |dir: &str| -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|e| {
                    let p = e.unwrap().path();
                    (p.extension()? == "json")
                        .then(|| p.file_stem()?.to_str().map(str::to_string))?
                })
                .collect();
            v.sort();
            v
        };
        let inputs = |dir: &str, ext: &str| -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|e| {
                    let p = e.unwrap().path();
                    (p.extension()? == ext).then(|| p.file_stem()?.to_str().map(str::to_string))?
                })
                .collect();
            v.sort();
            v
        };
        let load = |p: String| -> Value {
            chimaera_plugin_api::serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap()
        };
        let check = |what: &str, got: &Value, want: &Value| {
            if same(got, want) {
                return;
            }
            if let (Some(g), Some(w)) = (got["slides"].as_array(), want["slides"].as_array()) {
                for (g, w) in g.iter().zip(w) {
                    assert!(same(g, w), "{what} {}:\n got {g}\nwant {w}", w["part"]);
                }
            }
            panic!("{what}:\n got {got}\nwant {want}");
        };
        // Decks, through their slide parts.
        let decks = jsons(&format!("{DIR}/goldens"));
        assert_eq!(
            decks,
            inputs(&format!("{DIR}/decks"), "pptx"),
            "a deck without a golden, or a golden without a deck"
        );
        for name in &decks {
            let path = format!("{DIR}/goldens/{name}.json");
            let want = load(path.clone());
            let deck = corpus(name);
            check(name, &golden_deck(name, &deck), &want);
            // Byte for byte, as the TypeScript parser wrote it.
            let slides: Vec<(String, u32, &Timeline)> = deck
                .slides
                .iter()
                .map(|s| (s.part.clone(), s.id, &s.timeline))
                .collect();
            let text = golden_deck_text(&format!("{name}.pptx"), &slides);
            assert_eq!(
                text,
                std::fs::read_to_string(&path).unwrap(),
                "{name}: bytes"
            );
        }
        // Cases, from the slide XML directly.
        let cases = jsons(&format!("{DIR}/goldens/cases"));
        assert_eq!(
            cases,
            inputs(&format!("{DIR}/cases"), "xml"),
            "a case without a golden, or a golden without a case"
        );
        for name in &cases {
            let xml = std::fs::read_to_string(format!("{DIR}/cases/{name}.xml")).unwrap();
            let tl = parse_xml(&xml);
            let got = golden_slide(&format!("{name}.xml"), 0, &tl);
            let path = format!("{DIR}/goldens/cases/{name}.json");
            let want = load(path.clone());
            check(name, &got, &want);
            assert_eq!(
                golden_slide_j(&format!("{name}.xml"), 0, &tl).pretty(),
                std::fs::read_to_string(&path).unwrap(),
                "{name}: bytes"
            );
        }
        assert_eq!((decks.len(), cases.len()), (13, 10));
    }

    /// R9: PowerPoint wrote every `after` to start when all before it ended.
    #[test]
    fn every_after_starts_when_the_step_has_ended() {
        for name in DECKS {
            for slide in &corpus(name).slides {
                for step in &slide.timeline.steps {
                    let mut ended = 0;
                    for e in step {
                        if e.trigger == Trigger::After {
                            assert_eq!(e.start - e.delay, ended, "{name} slide {}", slide.n);
                        }
                        if let Some(end) = e.end() {
                            ended = ended.max(end);
                        }
                    }
                }
            }
        }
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
        assert_eq!(eff(c1, 2).target, Some(Target::Shape("4".into())));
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
        assert_eq!(t.steps[1][1].target, Some(Target::Paras("2".into(), 1, 1)));
        assert_eq!(t.steps[2][0].target, Some(Target::Paras("2".into(), 3, 3)));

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
    /// What the text carries of an effect (the module's header says what
    /// it doesn't): a path only when it prints inline.
    fn essence(e: &Effect) -> String {
        format!(
            "{:?} d{} s{} {:?} {:?} {} {} {} {:?} {:?} {:?} {:?} {} {:?}",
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
            e.path.as_deref().filter(|p| path_ok(p)),
            e.part,
            e.param
        )
    }

    #[test]
    fn the_timeline_text_reads_back_what_it_carries_on_every_slide_and_case() {
        let mut lines = 0;
        for name in DECKS {
            for slide in &corpus(name).slides {
                let tl = &slide.timeline;
                let text = render(tl, &names(slide)).join("\n");
                let back =
                    parse_text(&text).unwrap_or_else(|e| panic!("{name} {}: {e}\n{text}", slide.n));
                let again = render(&back, &names(slide)).join("\n");
                assert_eq!(text, again, "{name} slide {}", slide.n);
                // What the text carries comes back.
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
                // Visibility and paths come back; what emphasis holds is
                // derived from behaviours the text doesn't carry (R24).
                let seen = |t: &Timeline| -> Vec<State> {
                    states(t)
                        .into_iter()
                        .map(|s| State {
                            hidden: s.hidden,
                            moved: s.moved,
                            ..State::default()
                        })
                        .collect()
                };
                assert_eq!(seen(tl), seen(&back), "{name} slide {}\n{text}", slide.n);
                lines += text.lines().count();
            }
        }
        assert!(lines > 40, "{lines}");
        for e in std::fs::read_dir(format!("{DIR}/cases")).unwrap() {
            let p = e.unwrap().path();
            let tl = parse_xml(&std::fs::read_to_string(&p).unwrap());
            let text = render(&tl, &|_| None).join("\n");
            let back = parse_text(&text).unwrap_or_else(|e| panic!("{p:?}: {e}\n{text}"));
            assert_eq!(render(&back, &|_| None).join("\n"), text, "{p:?}");
            for (a, b) in tl.steps.iter().flatten().zip(back.steps.iter().flatten()) {
                assert_eq!(essence(a), essence(b), "{p:?}\n{text}");
            }
        }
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
            texts.contains(&"transition: push dir=u 2s".to_string()),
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
    fn an_on_shape_click_sequence_is_counted_and_starts_hidden() {
        let xml = std::fs::read_to_string(format!("{DIR}/cases/interactive-trigger.xml")).unwrap();
        let tl = parse_xml(&xml);
        assert_eq!(tl.interactive.len(), 1);
        assert_eq!(tl.interactive[0].trigger.as_deref(), Some("2"));
        assert_eq!(golden_slide("x", 1, &tl)["interactive"], 1);
        assert!(states(&tl)[0].hidden.contains(&"3".to_string()));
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
        let tl = parse_xml(&xml);
        assert_eq!(tl.skipped, Some("too-deep"));
        assert_eq!(tl.steps, vec![Vec::<Effect>::new()]);
        assert!(golden_slide("x", 1, &tl).get("approximate").is_some());

        for odd in [
            "<p:timing/>",
            "<p:timing><p:tnLst><p:par><p:cTn nodeType=\"tmRoot\"><p:childTnLst><p:seq><p:cTn nodeType=\"mainSeq\"><p:childTnLst><p:par><p:cTn><p:childTnLst><p:par><p:cTn presetClass=\"entr\" presetID=\"x\" nodeType=\"clickEffect\"><p:childTnLst><p:set><p:cBhvr><p:cTn dur=\"-5\"/><p:tgtEl><p:spTgt spid=\"nope\"/></p:tgtEl></p:cBhvr></p:set><p:animMotion path=\"M 0 0 L\"/></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>",
            "<p:transition/>",
        ] {
            let xml = slide_with(odd);
            let tl = parse_xml(&xml);
            let _ = golden_slide("x", 1, &tl);
            let _ = render(&tl, &|_| None);
        }
        let xml = slide_with("<p:transition/>");
        assert_eq!(parse_xml(&xml).transition.unwrap().kind, "none");
        assert_eq!(parse_xml("<p:sld").skipped, Some("unreadable"));
    }

    #[test]
    fn paths_end_where_they_say() {
        assert_eq!(path_end("M 0 0 L 0.25 0 E"), (0.25, 0.0));
        assert_eq!(path_end("M 0 0 C 0.1 0 0.2 0.1 0.2 0.2 Z"), (0.0, 0.0));
        assert_eq!(path_end("M 0 0 l 0.1 0.1 l 0.1 0 E"), (0.2, 0.1));
        assert_eq!(path_end("garbage"), (0.0, 0.0));
        assert_eq!(path_end("M 0 0 0.1 0.1 Z"), (0.0, 0.0));
        assert_eq!(path_end("M 0 0 L 0.1 0.2 X 5 5 L 1 1 E"), (0.1, 0.2));
        assert_eq!(round4(-0.00001), 0.0);
        assert_eq!(round4(0.00025), 0.0003);
        assert_eq!(secs(1500), "1.5");
        assert_eq!(secs(2000), "2");
        assert_eq!(secs(1), "0.001");
        assert_eq!(parse_ms("0.25"), Ok(250));
    }

    #[test]
    fn spin_and_grow_show_their_amount_and_read_back() {
        let d = corpus("exits-emphasis");
        let s = &d.slides[1];
        let text = render(&s.timeline, &names(s));
        assert_eq!(text[0], "1 click: grow-shrink 150% #2 \"Grow\" 2s");
        assert_eq!(text[1], "2 click: spin 360° #3 \"Spin\" 2s");
        let back = parse_text(&text.join("\n")).unwrap();
        assert_eq!(back.steps[1][0].param, Some(Param::Scale(150_000, 150_000)));
        assert_eq!(back.steps[2][0].param, Some(Param::Spin(360_000)));
        let t =
            parse_text("1 click: grow-shrink 50%x120% #2 1s ; with: spin -90.5° #3 1s").unwrap();
        assert_eq!(t.steps[1][0].param, Some(Param::Scale(50_000, 120_000)));
        assert_eq!(t.steps[1][1].param, Some(Param::Spin(-90_500)));
    }

    #[test]
    fn a_part_of_a_shape_is_keyed_whole_and_marked() {
        let xml = slide_with(
            r#"<p:timing><p:tnLst><p:par><p:cTn nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn nodeType="mainSeq"><p:childTnLst><p:par><p:cTn><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn><p:childTnLst><p:par><p:cTn presetID="10" presetClass="entr" presetSubtype="0" nodeType="clickEffect"><p:childTnLst><p:set><p:cBhvr><p:cTn dur="1"/><p:tgtEl><p:spTgt spid="4"><p:graphicEl><a:chart xmlns:a="a" seriesIdx="0" categoryIdx="-3" bldStep="series"/></p:graphicEl></p:spTgt></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#,
        );
        let tl = parse_xml(&xml);
        let e = &tl.steps[1][0];
        assert_eq!(
            (e.target.as_ref().map(Target::key), e.part),
            (Some("4".into()), true)
        );
        assert_eq!(golden_slide("x", 0, &tl)["steps"][1][0]["target"], "4");
        let text = render(&tl, &|_| None);
        assert_eq!(text, ["1 click: fade-in #4 part"]);
        assert!(parse_text(&text[0]).unwrap().steps[1][0].part);
    }

    #[test]
    fn the_reader_refuses_what_it_would_have_to_guess() {
        let bad = [
            (
                "1 click: fade-in #2 0.5s\n1 click: fade-in #3 0.5s",
                "line 2",
                "twice",
            ),
            (
                "on-load: fade-in #2\non-load: fade-in #3",
                "line 2",
                "twice",
            ),
            (
                "transition: fade 1s\ntransition: fade 1s",
                "line 2",
                "second transition",
            ),
            (
                "1 click: fade-in #2\n3 click: fade-in #3",
                "line 2",
                "missing",
            ),
            ("2 click: fade-in #2", "line 1", "first"),
            (
                "1 click: fade-in #2\n2 click: fade-in #2\n1 click: fade-in #3",
                "line 3",
                "in order",
            ),
            (
                "on-load click: fade-in #2",
                "",
                "on-load can't start with a click",
            ),
            ("1 click: fade-in #2 -1s", "line 1", "negative"),
            ("1 click +-1s: fade-in #2", "line 1", ""),
            ("1 click: fade-in #2 0.1234s", "line 1", "3 decimals"),
            ("1 click: fade-in #2 3601s", "line 1", "hour"),
            ("1 click +4000s: fade-in #2", "line 1", "hour"),
            ("1 click: fade-in #2 NaNs", "line 1", "time"),
            ("1 click: fade-in #2 0.5s banana", "line 1", "banana"),
            ("1 click: fade-in #2 ¶1 ¶2", "line 1", "one ¶"),
            ("1 click: fade-in #2 0.5s 0.5s", "line 1", "one duration"),
            ("1 click: entr 1234567890/0 #2", "line 1", "1–9 digits"),
            ("1 click: fade-in 10/0 #2", "line 1", "vocabulary"),
            ("1 click: fade-in #2 ; ", "line 1", "expected `:`"),
            ("transition: fade 1s sparkle", "line 1", "sparkle"),
            ("transition: fade by-word 1s", "line 1", "only morph"),
            ("transition: morph by-word by-char 1s", "line 1", "twice"),
            ("transition: fade 1s 2s", "line 1", "twice"),
            ("transition: fade", "line 1", "duration"),
            ("trigger #2: ", "line 1", "no effect"),
            ("trigger two: appear #3", "line 1", "trigger #id"),
            ("1 click: fade-in #12345678901", "line 1", "1–10 digits"),
            (
                "1 click: fly-in from-left #2 ; with: fly-out from-left #3",
                "line 1",
                "to-",
            ),
            ("1 click: \"weird 1/0 #2", "line 1", "quote"),
        ];
        for (text, line, why) in bad {
            let err = parse_text(text)
                .err()
                .unwrap_or_else(|| panic!("accepted {text:?}"));
            assert!(err.contains(line) && err.contains(why), "{text:?}: {err}");
        }
        assert!(
            parse_text("1 click +0.5s: fade-in #2 0.5s ; after +0.25s: fade-in #3 3600s").is_ok()
        );
    }

    #[test]
    fn names_classes_and_paths_from_the_file_are_data() {
        let xml = std::fs::read_to_string(format!("{DIR}/cases/hostile-strings.xml")).unwrap();
        let tl = parse_xml(&xml);
        let hostile = "a \"b\" \\c\nd;e #3 ¶2\tf\u{7}";
        let names = |_| Some(hostile.to_string());
        let text = render(&tl, &names);
        let joined = text.join("\n");
        assert!(
            joined.contains(r#""a \"b\" \\c\nd;e #3 ¶2\tf\u{7}""#),
            "{joined}"
        );
        assert!(
            joined.contains(r#"keep 1.3 with: "__proto__" 1/0 #none"#),
            "{joined}"
        );
        let back = parse_text(&joined).unwrap();
        assert_eq!(render(&back, &names), text);
        assert_eq!(
            lex(&quote(hostile)).unwrap(),
            [Tok::Quoted(hostile.to_string())]
        );
        // A path the text can't carry inline is a keep line.
        let xml = std::fs::read_to_string(format!("{DIR}/cases/path-edges.xml")).unwrap();
        let text = render(&parse_xml(&xml), &|_| None);
        assert!(
            text.iter()
                .any(|l| l.starts_with("keep 2.1 click: path 0/0 #3")),
            "{text:?}"
        );
        assert!(!path_ok(&"M 0 0 ".repeat(60)));
    }

    #[test]
    fn display_lines_are_bounded() {
        let mut many = String::from("1 click: appear #2");
        for i in 3..2003 {
            many.push_str(&format!(" ; with: appear #{i}"));
        }
        let tl = parse_text(&many).unwrap();
        let long = "N".repeat(500);
        let names = |_| Some(long.clone());
        let full = render(&tl, &names);
        assert!(full[0].len() > 20_000);
        assert!(full[0].contains(&format!("\"{}…\"", "N".repeat(NAME_MAX - 1))));
        let shown = render_display(&tl, &names, 60);
        assert!(shown[0].chars().count() < 520, "{}", shown[0].len());
        assert!(shown[0].ends_with("more effects"), "{}", shown[0]);
    }

    #[test]
    fn huge_numbers_never_overflow() {
        let xml = slide_with(
            r#"<p:timing><p:tnLst><p:par><p:cTn nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn nodeType="mainSeq"><p:childTnLst><p:par><p:cTn><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn><p:stCondLst><p:cond delay="999999999"/></p:stCondLst><p:childTnLst><p:par><p:cTn presetID="8" presetClass="emph" nodeType="clickEffect" repeatCount="999999999" autoRev="1"><p:stCondLst><p:cond delay="999999999"/></p:stCondLst><p:childTnLst><p:animRot by="-999999999"><p:cBhvr><p:cTn dur="999999999" repeatCount="999999999" autoRev="1"><p:stCondLst><p:cond delay="999999999"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cBhvr></p:animRot></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#,
        );
        let tl = parse_xml(&xml);
        let e = &tl.steps[1][0];
        assert_eq!(e.start, 1_999_999_998);
        assert!(e.dur.is_some_and(|d| d > 0) || e.dur.is_none());
        // Past what the text carries: a keep line, and it reads back.
        let text = render(&tl, &|_| None).join("\n");
        assert!(text.starts_with("keep 1.1 click: emph 8/0 #2"), "{text}");
        assert!(parse_text(&text).is_ok(), "{text}");
        let _ = golden_slide("x", 0, &tl);
        let _ = states(&tl);
    }
    // ---- what emphasis holds: one test per rule, R24–R31 ----

    /// A behaviour: `tag` with its `p:cTn` attributes, on shape `spid`
    /// (attribute `attr`), and the element's own attributes and children.
    fn bh(tag: &str, own: &str, ctn: &str, spid: &str, attr: &str, inner: &str) -> String {
        let names = if attr.is_empty() {
            String::new()
        } else {
            format!("<p:attrNameLst><p:attrName>{attr}</p:attrName></p:attrNameLst>")
        };
        format!(
            r#"<p:{tag} {own}><p:cBhvr><p:cTn {ctn}/><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl>{names}</p:cBhvr>{inner}</p:{tag}>"#
        )
    }

    /// An effect node (emphasis, a click) with its attributes and behaviours.
    fn fx(attrs: &str, behaviours: &str) -> String {
        format!(
            r#"<p:par><p:cTn presetClass="emph" presetID="6" nodeType="clickEffect" {attrs}><p:childTnLst>{behaviours}</p:childTnLst></p:cTn></p:par>"#
        )
    }

    /// A slide whose clicks are these groups of effects.
    fn clicks(groups: &[Vec<String>]) -> Timeline {
        let body: String = groups
            .iter()
            .map(|g| {
                format!(
                    r#"<p:par><p:cTn fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst>{}</p:childTnLst></p:cTn></p:par>"#,
                    g.concat()
                )
            })
            .collect();
        parse_xml(&slide_with(&format!(
            r#"<p:timing><p:tnLst><p:par><p:cTn nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn nodeType="mainSeq"><p:childTnLst>{body}</p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
        )))
    }

    fn grow(ctn: &str, spid: &str, xy: u32) -> String {
        bh(
            "animScale",
            "",
            ctn,
            spid,
            "",
            &format!(r#"<p:by x="{xy}" y="{xy}"/>"#),
        )
    }

    fn last(tl: &Timeline) -> State {
        states(tl).pop().unwrap()
    }

    #[test]
    fn r24_only_a_held_or_never_ending_behaviour_stays() {
        let hold = r#"dur="500" fill="hold""#;
        let tl = clicks(&[
            vec![fx(r#"fill="hold""#, &grow(hold, "2", 150000))],
            // No fill with a dur is SMIL's remove.
            vec![fx("", &grow(r#"dur="500""#, "3", 150000))],
            // The effect node says remove: nothing under it holds.
            vec![fx(r#"fill="remove""#, &grow(hold, "4", 150000))],
            // Repeating forever never ends: nothing holds.
            vec![fx(r#"repeatCount="indefinite""#, &grow(hold, "5", 150000))],
            vec![fx("", &grow(r#"dur="500" fill="freeze""#, "6", 200000))],
            // A set that never ends holds without a fill.
            vec![fx(
                "",
                &bh(
                    "set",
                    "",
                    r#"dur="indefinite""#,
                    "7",
                    "style.opacity",
                    r#"<p:to><p:strVal val="0.5"/></p:to>"#,
                ),
            )],
            // A timed set without a fill doesn't.
            vec![fx(
                "",
                &bh(
                    "set",
                    "",
                    r#"dur="500""#,
                    "8",
                    "style.opacity",
                    r#"<p:to><p:strVal val="0.25"/></p:to>"#,
                ),
            )],
        ]);
        let s = last(&tl);
        assert_eq!(s.scale.keys().collect::<Vec<_>>(), ["2", "6"]);
        assert_eq!(s.scale["6"], (2.0, 2.0));
        assert_eq!(s.opacity.keys().collect::<Vec<_>>(), ["7"]);
        // A slide without emphasis holds nothing, and its golden has only
        // hidden and moved.
        let plain = corpus("triggers");
        for sl in &plain.slides {
            assert!(states(&sl.timeline).iter().all(|s| !s.holds()));
        }
    }

    #[test]
    fn r25_a_held_value_is_taken_at_its_effects_end() {
        let tl = clicks(&[
            // Plays back: ends where it began.
            vec![fx(
                "",
                &grow(r#"dur="500" fill="hold" autoRev="1""#, "2", 150000),
            )],
            // Back and forth three times on the effect node: back at 1.
            vec![fx(
                r#"repeatCount="3000" autoRev="1""#,
                &grow(r#"dur="500" fill="hold""#, "3", 150000),
            )],
            // One and a half turns: half a turn.
            vec![fx(
                "",
                &bh(
                    "animRot",
                    r#"by="21600000""#,
                    r#"dur="333" fill="hold" repeatCount="1500""#,
                    "4",
                    "r",
                    "",
                ),
            )],
            // Eased: the end is still the end.
            vec![fx(
                r#"accel="30000" decel="70000""#,
                &grow(
                    r#"dur="700" fill="hold" accel="50000" decel="50000""#,
                    "5",
                    300000,
                ),
            )],
            // Begins after its effect has ended: never begun.
            vec![fx(
                "",
                &[
                    grow(r#"dur="500" fill="hold""#, "6", 150000),
                    bh(
                        "animRot",
                        r#"by="5400000""#,
                        r#"dur="100" fill="hold""#,
                        "6",
                        "r",
                        "",
                    ),
                ]
                .concat(),
            )],
        ]);
        let s = last(&tl);
        assert!(!s.scale.contains_key("2"), "{s:?}");
        assert!(!s.scale.contains_key("3"), "{s:?}");
        assert_eq!(s.turn["4"], 180.0);
        assert_eq!(s.scale["5"], (3.0, 3.0));
        assert_eq!(s.turn["6"], 90.0);
        assert_eq!(progress(-1.0, 10.0, Some(1000.0), false, 0, 0), None);
        assert_eq!(progress(5.0, 0.0, Some(1000.0), true, 0, 0), Some(0.0));
        assert_eq!(warp(0.5, 0, 0), 0.5);
        assert_eq!(warp(1.0, 0, 100000), 1.0);
    }

    #[test]
    fn r26_grows_multiply_and_to_wins_over_by() {
        let h = r#"dur="500" fill="hold""#;
        let shrink = bh(
            "animScale",
            "",
            h,
            "2",
            "",
            r#"<p:by x="150000" y="150000"/><p:to x="50000" y="50000"/>"#,
        );
        let from = bh(
            "animScale",
            "",
            h,
            "3",
            "",
            r#"<p:from x="200000" y="100000"/><p:by x="150000" y="200000"/>"#,
        );
        let tl = clicks(&[
            vec![fx(r#"fill="hold""#, &grow(h, "2", 150000))],
            vec![fx(r#"fill="hold""#, &grow(h, "2", 150000))],
            vec![fx(r#"fill="hold""#, &shrink)],
            vec![fx(r#"fill="hold""#, &from)],
        ]);
        let st = states(&tl);
        assert_eq!(st[2].scale["2"], (2.25, 2.25));
        // The shrink is of the shape's own size.
        assert_eq!(st[3].scale["2"], (0.5, 0.5));
        assert_eq!(st[4].scale["3"], (3.0, 2.0));
        // ppt_w/ppt_h never hold.
        let w = bh(
            "anim",
            "",
            h,
            "4",
            "ppt_w",
            r#"<p:tavLst><p:tav tm="0"><p:val><p:fltVal val="2"/></p:val></p:tav></p:tavLst>"#,
        );
        assert!(!last(&clicks(&[vec![fx("", &w)]])).holds());
    }

    #[test]
    fn r27_turns_add_on_the_shapes_own_rotation() {
        let h = r#"dur="500" fill="hold""#;
        let spin = |by: i64| bh("animRot", &format!(r#"by="{by}""#), h, "2", "r", "");
        let boom = bh(
            "anim",
            r#"calcmode="lin" valueType="num""#,
            h,
            "3",
            "style.rotation",
            r#"<p:tavLst><p:tav tm="0"><p:val><p:fltVal val="-90"/></p:val></p:tav><p:tav tm="100000"><p:val><p:fltVal val="0"/></p:val></p:tav></p:tavLst>"#,
        );
        let to = bh("animRot", r#"from="0" to="-2700000""#, h, "4", "r", "");
        let tl = clicks(&[
            vec![fx("", &spin(5400000))],
            vec![fx("", &spin(16200000))],
            vec![fx("", &spin(-5400000))],
            vec![fx("", &boom)],
            vec![fx("", &to)],
        ]);
        let st = states(&tl);
        assert_eq!(st[1].turn["2"], 90.0);
        // 360° is upright again: left out.
        assert!(!st[2].turn.contains_key("2"));
        assert_eq!(st[3].turn["2"], 270.0);
        // Boomerang ends at its last value, 0: nothing held.
        assert!(!st[4].turn.contains_key("3"));
        assert_eq!(st[5].turn["4"], 315.0);
    }

    #[test]
    fn r28_opacity_is_replaced_not_multiplied() {
        let h = r#"dur="1000" fill="hold""#;
        let set = |v: &str, spid: &str| {
            bh(
                "set",
                "",
                r#"dur="indefinite""#,
                spid,
                "style.opacity",
                &format!(r#"<p:to><p:strVal val="{v}"/></p:to>"#),
            )
        };
        let anim = |tav: &str| {
            bh(
                "anim",
                "",
                h,
                "3",
                "style.opacity",
                &format!("<p:tavLst>{tav}</p:tavLst>"),
            )
        };
        let tl = clicks(&[
            vec![fx("", &set("0.5", "2"))],
            vec![fx("", &set("0.25", "2"))],
            // Spread evenly without tm; linear between; the end is the last.
            vec![fx(
                "",
                &anim(
                    r#"<p:tav><p:val><p:fltVal val="1"/></p:val></p:tav><p:tav><p:val><p:fltVal val="0.4"/></p:val></p:tav>"#,
                ),
            )],
            vec![fx("", &set("2", "4"))],
            vec![fx("", &set("nope", "5"))],
        ]);
        let st = states(&tl);
        assert_eq!(st[1].opacity["2"], 0.5);
        assert_eq!(st[2].opacity["2"], 0.25);
        assert_eq!(st[3].opacity["3"], 0.4);
        // Clamped to 1: left out. Not a number: nothing.
        assert!(!st[5].opacity.contains_key("4"));
        assert!(!st[5].opacity.contains_key("5"));
        // A formula makes the anim contribute nothing.
        let f =
            anim(r##"<p:tav tm="0" fmla="#ppt_x"><p:val><p:fltVal val="0.3"/></p:val></p:tav>"##);
        assert!(!last(&clicks(&[vec![fx("", &f)]])).holds());
        assert_eq!(anim_number(&[], 0.5), None);
    }

    #[test]
    fn r29_colours_to_replaces_by_appends_and_switches_are_kept() {
        let h = r#"dur="500" fill="hold""#;
        let clr = |attr: &str, spid: &str, inner: &str| {
            bh("animClr", r#"clrSpc="hsl""#, h, spid, attr, inner)
        };
        let to = r#"<p:to><a:schemeClr xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" val="accent2"><a:lumMod val="75000"/></a:schemeClr></p:to>"#;
        let by = r#"<p:by><p:hsl h="0" s="-12549" l="-25098"/></p:by>"#;
        let switch = |attr: &str, v: &str| {
            bh(
                "set",
                "",
                r#"dur="1" fill="hold""#,
                "2",
                attr,
                &format!(r#"<p:to><p:strVal val="{v}"/></p:to>"#),
            )
        };
        let tl = clicks(&[
            vec![fx(
                "",
                &[clr("FillColor", "2", by), switch("fill.type", "solid")].concat(),
            )],
            vec![fx(
                "",
                &[clr("fillcolor", "2", to), switch("fill.on", "true")].concat(),
            )],
            vec![fx("", &clr("fill.color", "2", by))],
            vec![fx(
                "",
                &[clr("stroke.color", "2", by), switch("stroke.on", "false")].concat(),
            )],
            vec![fx("", &clr("style.color", "3", to))],
            // Not at its end (it plays back): nothing.
            vec![fx(
                "",
                &bh(
                    "animClr",
                    "",
                    r#"dur="500" fill="hold" autoRev="1""#,
                    "4",
                    "fillcolor",
                    to,
                ),
            )],
            // A colour attribute it doesn't know: nothing.
            vec![fx("", &clr("ppt_c", "5", to))],
        ]);
        let st = states(&tl);
        let f = st[1].color["2"].fill.as_ref().unwrap();
        assert_eq!(
            (f.to.is_none(), f.by.len(), f.solid, f.on),
            (true, 1, true, None)
        );
        assert_eq!(f.by[0].ty, "hsl");
        assert_eq!(
            f.by[0].attrs,
            [
                ("h".into(), "0".into()),
                ("l".into(), "-25098".into()),
                ("s".into(), "-12549".into())
            ]
        );
        // `to` replaces and clears the changes; the switches stay.
        let f = st[2].color["2"].fill.as_ref().unwrap();
        assert_eq!(f.to.as_ref().unwrap().attr("val"), Some("accent2"));
        assert_eq!(
            f.to.as_ref().unwrap().mods,
            [("lumMod".into(), Some("75000".into()))]
        );
        assert!(f.by.is_empty() && f.solid && f.on == Some(true));
        assert_eq!(st[3].color["2"].fill.as_ref().unwrap().by.len(), 1);
        let l = st[4].color["2"].line.as_ref().unwrap();
        assert_eq!((l.by.len(), l.on), (1, Some(false)));
        assert!(st[5].color["3"].text.as_ref().unwrap().to.is_some());
        assert!(!st[7].color.contains_key("4"));
        assert!(!st[7].color.contains_key("5"));
        let j = state_json(&st[5]).pretty();
        assert!(j.contains("\"type\": \"schemeClr\""), "{j}");
    }

    #[test]
    fn r30_within_a_step_held_changes_apply_as_they_end() {
        // Both on #2 in one click: the scale that ends later (written
        // first) applies last, so `to 50%` after the grow is 50%, and the
        // grow written second but ending first multiplies 1, not 0.5.
        let late_to = bh(
            "animScale",
            "",
            r#"dur="900" fill="hold""#,
            "2",
            "",
            r#"<p:to x="50000" y="50000"/>"#,
        );
        let early_grow = grow(r#"dur="100" fill="hold""#, "2", 300000);
        let tl = clicks(&[vec![fx("", &[late_to, early_grow].concat())]]);
        assert_eq!(last(&tl).scale["2"], (0.5, 0.5));
        // A behaviour that never ends goes last.
        let forever = bh(
            "set",
            "",
            r#"dur="indefinite""#,
            "3",
            "style.opacity",
            r#"<p:to><p:strVal val="0.2"/></p:to>"#,
        );
        let timed = bh(
            "anim",
            "",
            r#"dur="500" fill="hold""#,
            "3",
            "style.opacity",
            r#"<p:tavLst><p:tav tm="0"><p:val><p:fltVal val="0.7"/></p:val></p:tav></p:tavLst>"#,
        );
        let tl = clicks(&[vec![fx("", &[forever, timed].concat())]]);
        assert_eq!(last(&tl).opacity["3"], 0.2);
        // Interactive sequences take no part.
        let xml = std::fs::read_to_string(format!("{DIR}/cases/interactive-trigger.xml")).unwrap();
        assert!(states(&parse_xml(&xml)).iter().all(|s| !s.holds()));
    }

    #[test]
    fn r31_the_written_form_rounds_and_leaves_identities_out() {
        let h = r#"dur="500" fill="hold""#;
        let third = bh(
            "animScale",
            "",
            h,
            "2",
            "",
            r#"<p:to x="33333" y="100000"/>"#,
        );
        let tl = clicks(&[
            vec![fx("", &third)],
            vec![fx("", &bh("animRot", r#"by="-60""#, h, "3", "r", ""))],
        ]);
        let s = last(&tl);
        assert_eq!(s.scale["2"], (0.3333, 1.0));
        assert_eq!(s.turn["3"], 359.999);
        let j = state_json(&s).pretty();
        assert!(j.contains("\"turn\": {\n    \"3\": 359.999\n  }"), "{j}");
        assert!(!j.contains("opacity") && !j.contains("color"), "{j}");
        // Numbers print as the TypeScript parser's JSON does.
        assert_eq!(js_number_text(2.0), "2");
        assert_eq!(js_number_text(-0.0), "0");
        assert_eq!(js_number_text(1e-7), "1e-7");
        assert_eq!(js_number_text(1e21), "1e+21");
        assert_eq!(js_number(" 0x10 "), Some(16.0));
        assert_eq!(js_number("1e"), None);
        assert_eq!(js_number("Infinity"), None);
        assert_eq!(js_number(".5"), Some(0.5));
    }

    /// A hostile part (one colour change with 60,000 empty transforms,
    /// then 299 clicks) once took 846 MB in `states()`: a colour keeps at
    /// most `CLR_MODS_MAX` transforms, a `by` chain at most `BY_MAX`, and
    /// every later state shares the colours instead of copying them.
    #[test]
    fn a_colour_with_many_transforms_stays_small_in_every_state() {
        let mods = "<a:x/>".repeat(60_000);
        let clr = bh(
            "animClr",
            r#"clrSpc="hsl""#,
            r#"dur="1" fill="hold""#,
            "2",
            "fillcolor",
            &format!(
                r#"<p:by><p:hsl xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" h="0" s="0" l="-10000">{mods}</p:hsl></p:by>"#
            ),
        );
        let mut groups = vec![vec![fx(r#"fill="hold""#, &clr)]];
        for _ in 0..298 {
            groups.push(vec![fx(
                "",
                &bh(
                    "set",
                    "",
                    r#"dur="1" fill="hold""#,
                    "3",
                    "style.visibility",
                    r#"<p:to><p:strVal val="visible"/></p:to>"#,
                ),
            )]);
        }
        // Many `by` changes on one part: the chain stops at BY_MAX.
        let small = bh(
            "animClr",
            "",
            r#"dur="1" fill="hold""#,
            "4",
            "fillcolor",
            r#"<p:by><p:hsl h="0" s="0" l="-100"/></p:by>"#,
        );
        groups.push((0..40).map(|_| fx("", &small)).collect());
        let t0 = std::time::Instant::now();
        let tl = clicks(&groups);
        assert_eq!(tl.skipped, None, "under the caps");
        let st = states(&tl);
        assert!(t0.elapsed().as_secs() < 5, "{:?}", t0.elapsed());
        let first = st[1].color["2"].fill.as_ref().unwrap();
        assert_eq!(first.by[0].mods.len(), CLR_MODS_MAX);
        let mods: usize = st
            .iter()
            .flat_map(|s| s.color.values())
            .flat_map(|c| c.parts().into_iter().flat_map(|(_, p)| p.into_iter()))
            .map(|p| p.by.iter().map(|b| b.mods.len()).sum::<usize>())
            .sum();
        // 301 states × at most a few colours × BY_MAX × CLR_MODS_MAX.
        assert!(mods < 301 * 2 * BY_MAX * CLR_MODS_MAX, "{mods}");
        assert_eq!(
            st.last().unwrap().color["4"]
                .fill
                .as_ref()
                .unwrap()
                .by
                .len(),
            BY_MAX
        );
        // Shared, not copied.
        let a = &st[1].color["2"].fill.as_ref().unwrap().by[0];
        let b = &st[299].color["2"].fill.as_ref().unwrap().by[0];
        assert!(Arc::ptr_eq(a, b));
    }
}
