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

#[cfg(test)]
use chimaera_plugin_api::serde_json::{json, Value};
use roxmltree::Node;

/// The viewer's caps (the contract's): past one, the slide is not animated.
pub const TIMING_MAX: usize = 512 << 10;
pub const EFFECTS_MAX: usize = 2_000;
pub const CLICKS_MAX: usize = 300;
/// What the states may hold in all (R21): each main-sequence behaviour's
/// target keys (a paragraph range one per paragraph, at most
/// `HELD_PARAGRAPHS`) times the states from its step on.
pub const VALUES_MAX: u64 = 250_000;
pub const NEST_MAX: usize = 32;
/// A slide part over this many bytes isn't read for timing (R21).
pub const PART_MAX: usize = 4 << 20;

const NS_P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";
const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const NS_P159: &str = "http://schemas.microsoft.com/office/powerpoint/2015/09/main";
const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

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
    /// Its motion paths, each with its own target and its end in
    /// thousandths of a ms from the effect's start (R10; None: never), R18.
    pub motions: Vec<(Option<Target>, String, Option<i128>)>,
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
    /// R14: `none`, `fade`, `fade-black`, `cut`, `cut-black`, a name of
    /// `TRANSITION_KINDS` (`push`, `wipe`, `checker`, `split`, …), `morph`,
    /// `other`.
    pub kind: String,
    /// For `other`: the element PowerPoint wrote (`reveal`, `ripple`, …).
    pub element: Option<String>,
    /// The transition element's `dir` as written (`l`, `r`, `u`, `d`, …).
    pub dir: Option<String>,
    /// The transition element's `orient` as written (`p:split`: `vert`).
    pub orient: Option<String>,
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
        "colour-too-large" => {
            "a colour change in it has more than 8 attributes or transforms, or one shape's colour changes more than 16 times"
        }
        "too-many-values" => "what its emphasis would hold over its clicks is more than 250,000 values",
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
pub(crate) fn usual_subtype(stem: &str) -> i64 {
    match stem {
        "zoom" | "circle" | "box" => 16,
        "split" => 21,
        "wheel" => 1,
        "blinds" => 10,
        _ => 0,
    }
}

pub(crate) fn stem(name: &str) -> &str {
    name.strip_suffix("-in")
        .or_else(|| name.strip_suffix("-out"))
        .unwrap_or(name)
}

pub(crate) fn has_sides(name: &str) -> bool {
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

/// A name the timeline gives an effect: one of the vocabulary's, or
/// `other`.
pub(crate) fn known_name(name: &str) -> bool {
    name == "other" || unvocab(name).is_some()
}

/// A vocabulary name → (class, preset); `path` keeps the preset it's given.
pub(crate) fn unvocab(name: &str) -> Option<(&'static str, i64)> {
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
/// prefix (split at XML whitespace only, R23a) resolves to p14 or p159,
/// else the `mc:Fallback` (R13).
fn alternate<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let mc = |c: &Node, name: &str| {
        c.is_element() && c.tag_name().name() == name && c.tag_name().namespace() == Some(NS_MC)
    };
    for c in n.children().filter(|c| mc(c, "Choice")) {
        let mut req = c
            .attribute("Requires")
            .unwrap_or("")
            .split([' ', '\t', '\n', '\r'])
            .filter(|p| !p.is_empty())
            .peekable();
        if req.peek().is_some()
            && req.all(|p| {
                matches!(c.lookup_namespace_uri(Some(p)), Some(ns) if ns == NS_P14 || ns == NS_P159)
            })
        {
            return Some(c);
        }
    }
    n.children().find(|c| mc(c, "Fallback"))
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

/// ECMA-376's slide transitions whose kind is their element's local name
/// (R14); `fade` and `cut` are read apart, for `thruBlk`.
pub const TRANSITION_KINDS: &[&str] = &[
    "blinds",
    "checker",
    "circle",
    "comb",
    "cover",
    "diamond",
    "dissolve",
    "newsflash",
    "plus",
    "pull",
    "push",
    "random",
    "randomBar",
    "split",
    "strips",
    "wedge",
    "wheel",
    "wipe",
    "zoom",
];

/// The transition, from `p:transition` (R14, R15).
fn transition(t: Node) -> Transition {
    let dur = nonneg(t.attribute((NS_P14, "dur"))).unwrap_or(match t.attribute("spd") {
        Some("slow") => 1000,
        Some("med") => 750,
        _ => 500,
    });
    let pml = |n: Node| {
        n.tag_name()
            .namespace()
            .is_some_and(|ns| NS_PML.contains(&ns))
    };
    let kid = t
        .children()
        .filter(|c| c.is_element())
        .find(|c| !(pml(*c) && matches!(c.tag_name().name(), "sndAc" | "extLst")));
    let (kind, morph) = match kid {
        None => ("none".to_string(), None),
        Some(k) if k.tag_name().name() == "morph" && k.tag_name().namespace() == Some(NS_P159) => (
            "morph".to_string(),
            Some(k.attribute("option").unwrap_or("byObject").to_string()),
        ),
        Some(k) if pml(k) => {
            let black = matches!(k.attribute("thruBlk"), Some("1" | "true"));
            match k.tag_name().name() {
                "fade" if black => ("fade-black".to_string(), None),
                "cut" if black => ("cut-black".to_string(), None),
                n if n == "fade" || n == "cut" || TRANSITION_KINDS.contains(&n) => {
                    (n.to_string(), None)
                }
                _ => ("other".to_string(), None),
            }
        }
        Some(_) => ("other".to_string(), None),
    };
    Transition {
        element: (kind == "other")
            .then(|| kid.map(|k| k.tag_name().name().to_string()))
            .flatten(),
        kind,
        dir: kid.and_then(|k| k.attribute("dir")).map(str::to_string),
        orient: kid.and_then(|k| k.attribute("orient")).map(str::to_string),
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
    /// A colour past R21's cap.
    too_large: bool,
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
                .map(element_text)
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
            too_large: name == "animClr" && clr_too_large(b),
            bhv,
        });
    }
}

/// An element's text as XML gives it (R23a): XML's end-of-line handling
/// first (a literal CR LF pair or lone CR is a line feed; roxmltree does
/// it, and keeps `&#13;` a carriage return), comments and processing
/// instructions are not text, a child element's tags drop and its own text
/// stays in place (`textContent`), a CDATA section is its content as
/// written, references are decoded, then trimmed of XML's whitespace
/// (space, tab, CR, LF).
fn element_text(n: Node) -> String {
    element_text_untrimmed(n)
        .trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
        .to_string()
}

/// `element_text` before its trim (R34's words keep their spaces).
fn element_text_untrimmed(n: Node) -> String {
    n.descendants()
        .filter(|d| d.is_text())
        .filter_map(|d| d.text())
        .collect()
}

/// R2a: a plain decimal (an optional sign, digits with an optional
/// fraction or a fraction alone, an optional exponent), nothing around
/// it; None for anything else and for a value that isn't finite.
pub fn decimal(v: &str) -> Option<f64> {
    let b = v.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < b.len() && b[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - s
    };
    let int = digits(&mut i);
    let mut frac = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        frac = digits(&mut i);
    }
    if int + frac == 0 {
        return None;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    v.parse::<f64>().ok().filter(|x| x.is_finite())
}

fn num_of(v: Option<&str>) -> Option<f64> {
    v.and_then(decimal)
}

/// A time value as a number (R28): a `fltVal`/`intVal`, or a `strVal`
/// whose text is an R2a decimal; a `boolVal` never is.
pub fn decimal_of(v: Option<&Tv>) -> Option<f64> {
    match v? {
        Tv::Num(n) => n.is_finite().then_some(*n),
        Tv::Str(s) => decimal(s),
        Tv::Bool(_) => None,
    }
}

/// PresentationML's namespaces, transitional and strict.
const NS_PML: [&str; 2] = [NS_P, "http://purl.oclc.org/ooxml/presentationml/main"];

/// A holder's (`p:to`, `p:val`) value element (R28): its first element,
/// when that is a PresentationML `strVal`, `fltVal`, `intVal` or `boolVal`
/// under any prefix; any other element is no value.
fn value_element<'a, 'i>(holder: Option<Node<'a, 'i>>) -> Option<Node<'a, 'i>> {
    let v = holder?.children().find(|c| c.is_element())?;
    let ns = v.tag_name().namespace()?;
    let named = matches!(
        v.tag_name().name(),
        "strVal" | "fltVal" | "intVal" | "boolVal"
    );
    (named && NS_PML.contains(&ns)).then_some(v)
}

/// A time value holder's value (R28).
fn time_value(holder: Option<Node>) -> Option<Tv> {
    let v = value_element(holder)?;
    let val = v.attribute("val");
    match v.tag_name().name() {
        "strVal" => Some(Tv::Str(val.unwrap_or("").to_string())),
        "fltVal" | "intVal" => num_of(val).map(Tv::Num),
        _ => Some(Tv::Bool(matches!(val, Some("1" | "true")))),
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
fn clr_of(holder: Option<Node>) -> Option<Clr> {
    let c = holder?.children().find(|c| c.is_element())?;
    Some(clr_el(c))
}

/// R21's colour caps: a colour element in a `p:animClr` with more
/// unprefixed attributes or child transforms than `CLR_PARTS_MAX`, or more
/// `p:by` changes than `BY_MAX` for one target key and first `attrName`
/// over the main sequence, makes the slide play plain (`colour-too-large`).
pub const CLR_PARTS_MAX: usize = 8;
pub const BY_MAX: usize = 16;

/// Whether an `p:animClr`'s `p:to`, `p:by` or `p:from` colour is past R21's
/// cap.
fn clr_too_large(b: Node) -> bool {
    ["to", "by", "from"].iter().any(|h| {
        el(b, h)
            .and_then(|h| h.children().find(|c| c.is_element()))
            .is_some_and(|c| {
                c.attributes().filter(|a| a.namespace().is_none()).count() > CLR_PARTS_MAX
                    || c.children().filter(|m| m.is_element()).count() > CLR_PARTS_MAX
            })
    })
}

/// A colour element as written (`a:schemeClr val="accent2"` with its
/// mods). A shape's own colours are read with this too: there, past
/// `CLR_PARTS_MAX` the first ones are kept (a real colour carries a value or
/// three and a handful of transforms).
pub(crate) fn clr_el(c: Node) -> Clr {
    // A prefixed attribute (another namespace) is never part of a colour.
    let mut attrs: Vec<(String, String)> = c
        .attributes()
        .filter(|a| a.namespace().is_none())
        .take(CLR_PARTS_MAX)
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
            .take(CLR_PARTS_MAX)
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
    let names_it = b.bhv.attrs.iter().any(|a| a == "style.visibility");
    if !names_it {
        return None;
    }
    match value_element(el(b.node, "to"))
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

fn effect(ctn: Node, start: i64, first: bool) -> Result<Effect, &'static str> {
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
    if bs.iter().any(|b| b.too_large) {
        return Err("colour-too-large");
    }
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
    let motions: Vec<(Option<Target>, String, Option<i128>)> = bs
        .iter()
        .filter(|b| b.node.tag_name().name() == "animMotion")
        .filter_map(|b| {
            b.node
                .attribute("path")
                .map(|p| (b.target.clone(), p.to_string(), b.end))
        })
        .collect();
    let path = if name == "path" {
        motions.first().map(|(_, p, _)| p.clone())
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
    Ok(Effect {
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
    })
}

/// The effects under one click group, in document order, each started at
/// the summed delays on its path below the group (R6, R9).
fn click_group(group_ctn: Node) -> Result<Vec<Effect>, &'static str> {
    fn visit(list: Option<Node>, offset: i64, out: &mut Vec<Effect>) -> Result<(), &'static str> {
        let Some(list) = list else { return Ok(()) };
        for n in list.children().filter(|c| is_container(*c)) {
            let Some(ctn) = el(n, "cTn") else { continue };
            let at = offset.saturating_add(delay_of(ctn));
            if is_effect(ctn) {
                let first = out.is_empty();
                out.push(effect(ctn, at, first)?);
            } else {
                visit(el(ctn, "childTnLst"), at, out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    visit(el(group_ctn, "childTnLst"), 0, &mut out)?;
    Ok(out)
}

/// Click groups' effects, empty groups dropped (R6).
fn read_groups(groups: Vec<Node>) -> Result<Vec<Vec<Effect>>, &'static str> {
    let mut out = Vec::new();
    for g in groups {
        let g = click_group(g)?;
        if !g.is_empty() {
            out.push(g);
        }
    }
    Ok(out)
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
    let mut steps = read_groups(groups)?;
    // R8: a first group that doesn't open with a click runs on entry.
    let starts_itself = steps
        .first()
        .and_then(|g| g.first())
        .is_some_and(|e| e.trigger != Trigger::Click);
    if !starts_itself {
        steps.insert(0, Vec::new());
    }
    let mut interactive = Vec::new();
    for c in seqs
        .iter()
        .filter(|c| c.attribute("nodeType") == Some("interactiveSeq"))
    {
        interactive.push(Interactive {
            trigger: el(*c, "stCondLst")
                .into_iter()
                .flat_map(|l| els(l, "cond"))
                .filter(|cd| cd.attribute("evt") == Some("onClick"))
                .find_map(|cd| target_in(el(cd, "tgtEl")))
                .map(|t| t.spid().to_string()),
            clicks: read_groups(groups_of(*c))?,
        });
    }
    // R21: a `by` chain on one target key and first attribute is bounded,
    // each sequence on its own (the main one and every interactive one).
    for seq in std::iter::once(&steps).chain(interactive.iter().map(|i| &i.clicks)) {
        let mut chains: BTreeMap<(String, String), usize> = BTreeMap::new();
        for b in seq.iter().flatten().flat_map(|e| &e.bhv) {
            let (BKind::Color { by: Some(_), .. }, Some(t)) = (&b.kind, &b.target) else {
                continue;
            };
            let first = b.attrs.first().map_or(String::new(), |a| a.to_lowercase());
            let n = chains.entry((t.key(), first)).or_insert(0);
            *n += 1;
            if *n > BY_MAX {
                return Err("colour-too-large");
            }
        }
    }
    // R21: what the states would hold, bounded before any is built: each
    // main-sequence behaviour's keys times the states from its step on. A
    // behaviour without its own target writes nothing (R3) and counts 0.
    let mut values: u64 = 0;
    for (k, step) in steps.iter().enumerate() {
        let left = (steps.len() - k) as u64;
        for e in step {
            for b in &e.bhv {
                let keys = match b.target.as_ref() {
                    None => continue,
                    Some(Target::Paras(_, st, end)) => u64::from(
                        (end.saturating_sub(*st) + 1).min(HELD_PARAGRAPHS) * u32::from(end >= st),
                    ),
                    Some(_) => 1,
                };
                values = values.saturating_add(keys * left);
                if values > VALUES_MAX {
                    return Err("too-many-values");
                }
            }
        }
    }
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
#[cfg(test)]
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

/// `p:anim`'s keyframes (R28): progress (0–1) → value, in document order;
/// None when it has no value (a `valueType` other than `num`, `calcmode`
/// `fmla`, a `tav` with a formula, a value that isn't a decimal, a time
/// outside 0–1 or before the one before it). Without `tav`s, `from` (else
/// `cur`, the value held so far) to `to`, or to `from + by`, or to `cur`.
pub fn anim_keys(b: &Bhv, cur: f64) -> Option<Vec<(f64, f64)>> {
    let BKind::Anim {
        calcmode,
        value_type,
        by,
        from,
        to,
        tav,
    } = &b.kind
    else {
        return None;
    };
    if value_type.as_deref().is_some_and(|v| v != "num") || calcmode.as_deref() == Some("fmla") {
        return None;
    }
    if !tav.is_empty() {
        let n = tav.len();
        let mut keys: Vec<(f64, f64)> = Vec::with_capacity(n);
        for (i, t) in tav.iter().enumerate() {
            if t.fmla.as_deref().is_some_and(|f| !f.is_empty()) {
                return None;
            }
            let v = decimal_of(t.val.as_ref())?;
            let at = match t.tm {
                Some(tm) => tm as f64 / 100000.0,
                None if n == 1 => 0.0,
                None => i as f64 / (n - 1) as f64,
            };
            if !(0.0..=1.0).contains(&at) || keys.last().is_some_and(|k| at < k.0) {
                return None;
            }
            keys.push((at, v));
        }
        return Some(keys);
    }
    let from = match from {
        None => cur,
        Some(f) => decimal(f)?,
    };
    let to = match (to, by) {
        (Some(t), _) => decimal(t)?,
        (None, Some(by)) => from + decimal(by)?,
        (None, None) => cur,
    };
    Some(vec![(0.0, from), (1.0, to)])
}

/// The keyframes' value at progress `q` (R28): the first before the
/// first, the last after the last; at a time several share, the last of
/// them; between two, linear (`discrete`: the earlier one).
pub fn key_value(keys: &[(f64, f64)], q: f64, discrete: bool) -> f64 {
    if q < keys[0].0 {
        return keys[0].1;
    }
    let mut i = 0;
    while i + 1 < keys.len() && keys[i + 1].0 <= q {
        i += 1;
    }
    let (a_at, a_v) = keys[i];
    match keys.get(i + 1) {
        Some(&(z_at, z_v)) if q != a_at && !discrete => {
            a_v + ((z_v - a_v) * (q - a_at)) / (z_at - a_at)
        }
        _ => a_v,
    }
}

/// A held `p:anim`'s value at `q` from `cur`, the value held so far.
fn anim_held(b: &Bhv, q: f64, cur: f64) -> Option<f64> {
    let keys = anim_keys(b, cur)?;
    let discrete = matches!(&b.kind, BKind::Anim { calcmode: Some(c), .. } if c == "discrete");
    Some(key_value(&keys, q, discrete))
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
    AnimTurn(&'a Bhv, f64),
    AnimOpacity(&'a Bhv, f64),
    Opacity(f64),
    Color(&'static str, &'a Bhv),
    Switch(&'static str, bool, bool),
}

/// The held change one behaviour makes, if any (R26–R29). `body`: it is on
/// the whole of a split shape, whose text takes no colour (R32).
fn change_of(b: &Bhv, q: f64, body: bool) -> Option<Change<'_>> {
    let has = |a: &str| b.attrs.iter().any(|x| x == a);
    match &b.kind {
        BKind::Scale { .. } => Some(Change::Scale(b, q)),
        BKind::Rot { .. } => Some(Change::Rot(b, q)),
        BKind::Anim { .. } if b.attrs.iter().any(|a| ROTATION_ATTRS.contains(&a.as_str())) => {
            Some(Change::AnimTurn(b, q))
        }
        BKind::Anim { .. } if has("style.opacity") => Some(Change::AnimOpacity(b, q)),
        BKind::Set { to } if has("style.opacity") => decimal_of(to.as_ref()).map(Change::Opacity),
        BKind::Color { to, by, .. } if q == 1.0 => {
            let part = b.attrs.iter().find_map(|a| color_part(a))?;
            (!(body && part == "text") && (to.is_some() || by.is_some()))
                .then_some(Change::Color(part, b))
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

/// Sets a held number unless it isn't finite (R31: the value stays).
fn set_finite(m: &mut BTreeMap<String, f64>, key: &str, v: f64) {
    if v.is_finite() {
        m.insert(key.to_string(), v);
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
            let next = (axis(0), axis(1));
            if next.0.is_finite() && next.1.is_finite() {
                held.scale.insert(key.to_string(), next);
            }
        }
        Change::Rot(b, q) => {
            let BKind::Rot { by, from, to } = &b.kind else {
                return;
            };
            let cur = held.turn.get(key).copied().unwrap_or(0.0);
            let from = from.map_or(cur, |f| f as f64 / 60000.0);
            if let Some(to) = to {
                set_finite(
                    &mut held.turn,
                    key,
                    from + (*to as f64 / 60000.0 - from) * q,
                );
            } else if let Some(by) = by {
                set_finite(&mut held.turn, key, from + (*by as f64 / 60000.0) * q);
            }
        }
        Change::AnimTurn(b, q) => {
            let cur = held.turn.get(key).copied().unwrap_or(0.0);
            if let Some(v) = anim_held(b, *q, cur) {
                set_finite(&mut held.turn, key, v);
            }
        }
        Change::AnimOpacity(b, q) => {
            let cur = held.opacity.get(key).copied().unwrap_or(1.0);
            if let Some(v) = anim_held(b, *q, cur) {
                set_finite(&mut held.opacity, key, v);
            }
        }
        Change::Opacity(v) => set_finite(&mut held.opacity, key, *v),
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
                c.by.push(by.clone());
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

/// Most paragraphs one held change on a paragraph range reaches (R31).
pub const HELD_PARAGRAPHS: u32 = 256;

/// R32: the shapes whose text the main sequence animates by paragraph.
/// PowerPoint draws their text apart from their body, and a change on the
/// whole shape acts on the body alone.
pub fn split_shapes(tl: &Timeline) -> BTreeSet<String> {
    tl.steps
        .iter()
        .flatten()
        .flat_map(|e| &e.bhv)
        .filter_map(|b| match &b.target {
            Some(Target::Paras(id, _, _)) => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// The keys a held change on `t` is kept under (R31, R32): each paragraph
/// of a range (the first `HELD_PARAGRAPHS`), a split shape's body for its
/// whole, else its own key.
pub fn held_keys(t: &Target, split: &BTreeSet<String>) -> Vec<String> {
    match t {
        Target::Paras(id, st, end) => (*st..=*end)
            .take(HELD_PARAGRAPHS as usize)
            .map(|n| format!("{id}:p{n}-{n}"))
            .collect(),
        Target::Shape(id) if split.contains(id) => vec![format!("{id}:bg")],
        _ => vec![t.key()],
    }
}

/// One step's held changes, in the order their behaviours end (R30).
fn apply_held(step: &[Effect], held: &mut Held, split: &BTreeSet<String>) {
    let mut changes: Vec<(Option<i128>, usize, String, Change)> = Vec::new();
    let mut order = 0;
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
            let body = matches!(t, Target::Shape(id) if split.contains(id));
            let at = b.end.map(|end| i128::from(e.start) * 1000 + end);
            order += 1;
            for key in held_keys(t, split) {
                if let Some(c) = change_of(b, q, body) {
                    changes.push((at, order, key, c));
                }
            }
        }
    }
    changes.sort_by(|a, b| end_order((a.0, a.1), (b.0, b.1)));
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

/// R19's words: the path split at XML whitespace and commas, empty words
/// dropped; each is one ASCII letter (a command) or an R2a decimal. The
/// first word that is neither, or a number that isn't finite (`decimal`
/// refuses both), ends the string there.
fn path_tokens(path: &str) -> Vec<&str> {
    path.split([' ', '\t', '\n', '\r', ','])
        .filter(|w| !w.is_empty())
        .take_while(|w| {
            (w.len() == 1 && w.as_bytes()[0].is_ascii_alphabetic()) || decimal(w).is_some()
        })
        .collect()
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
            .map(|k| toks.get(i + k).and_then(|v| decimal(v)))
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
/// strings), each target's path offset from its layout place, and what emphasis holds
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

/// The order changes in a step apply in (R17, R18, R30): by when they end
/// (thousandths of a ms into the step; None, never, goes last), ties in
/// document order.
fn end_order(a: (Option<i128>, usize), b: (Option<i128>, usize)) -> std::cmp::Ordering {
    match (a.0, b.0) {
        (Some(x), Some(y)) => x.cmp(&y).then(a.1.cmp(&b.1)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.1.cmp(&b.1),
    }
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
    ev.sort_by(|a, b| end_order((a.0, a.1), (b.0, b.1)));
    ev.into_iter().map(|(_, _, k, v)| (k, v)).collect()
}

/// A step's motion paths in the order they end (R18; one that never ends
/// goes last, ties in document order): (target key, end point).
pub fn step_paths(step: &[Effect]) -> Vec<(String, (f64, f64))> {
    type Path = (Option<i128>, usize, String, (f64, f64));
    let mut ps: Vec<Path> = Vec::new();
    for e in step.iter().filter(|e| e.name == "path") {
        for (t, p, end) in &e.motions {
            let Some(t) = t else { continue };
            let at = end.map(|end| i128::from(e.start) * 1000 + end);
            ps.push((at, ps.len(), t.key(), path_end(p)));
        }
    }
    ps.sort_by(|a, b| end_order((a.0, a.1), (b.0, b.1)));
    ps.into_iter().map(|(_, _, k, end)| (k, end)).collect()
}

pub fn states(tl: &Timeline) -> Vec<State> {
    let mut hidden = initially_hidden(tl);
    let mut moved: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut held = Held::default();
    let split = split_shapes(tl);
    let mut out = Vec::new();
    for step in &tl.steps {
        for (key, visible) in step_events(step) {
            if visible {
                hidden.remove(&key);
            } else {
                hidden.insert(key);
            }
        }
        // A path is an offset from its target's layout place: the one that
        // ends last replaces any before it (R18).
        for (key, end) in step_paths(step) {
            moved.insert(key, end);
        }
        apply_held(step, &mut held, &split);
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

#[cfg(test)]
mod golden;
#[cfg(test)]
pub use golden::*;

pub mod morph;
mod text;
pub use text::*;
#[cfg(test)]
use text::{lex, parse_ms, path_ok, Tok};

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

    /// Every corpus deck in the contract's folder, sorted: what the golden
    /// test reads, so a test over the corpus misses none.
    fn decks() -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(format!("{DIR}/decks"))
            .unwrap()
            .filter_map(|e| {
                let p = e.unwrap().path();
                (p.extension()? == "pptx").then(|| p.file_stem()?.to_str().map(str::to_string))?
            })
            .collect();
        v.sort();
        assert_eq!(v.len(), 21, "{v:?}");
        v
    }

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

    /// R34's two slides for a Morph slide: the slide shown before it.
    pub(crate) fn morph_of<'a>(deck: &'a pptx::Deck, s: &'a pptx::Slide) -> Option<MorphOf<'a>> {
        let morph = s
            .timeline
            .transition
            .as_ref()
            .is_some_and(|t| t.kind == "morph");
        let prev = deck.shown_before(s).filter(|_| morph)?;
        Some(MorphOf {
            from: &prev.part,
            prev: &prev.morph,
            cur: &s.morph,
        })
    }

    pub(crate) fn golden_deck(name: &str, deck: &pptx::Deck) -> Value {
        json!({
            "deck": format!("{name}.pptx"),
            "slides": deck
                .slides
                .iter()
                .map(|s| golden_slide(&s.part, s.id, &s.timeline, morph_of(deck, s).as_ref()))
                .collect::<Vec<_>>(),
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
            let slides: Vec<(String, u32, &Timeline, Option<MorphOf>)> = deck
                .slides
                .iter()
                .map(|s| (s.part.clone(), s.id, &s.timeline, morph_of(&deck, s)))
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
            // R34: `cases/before/<case>.xml` is the slide shown before it
            // (no relationships), not a case of its own.
            let before = std::fs::read_to_string(format!("{DIR}/cases/before/{name}.xml")).ok();
            let none = std::collections::HashMap::new();
            let shapes = |x: &str| morph::Shapes::of_text(x, &none);
            let (prev, cur) = (before.as_deref().map(shapes), shapes(&xml));
            let from = format!("before/{name}.xml");
            let morph = prev
                .as_ref()
                .filter(|_| tl.transition.as_ref().is_some_and(|t| t.kind == "morph"))
                .map(|prev| MorphOf {
                    from: &from,
                    prev,
                    cur: &cur,
                });
            let got = golden_slide(&format!("{name}.xml"), 0, &tl, morph.as_ref());
            let path = format!("{DIR}/goldens/cases/{name}.json");
            let want = load(path.clone());
            check(name, &got, &want);
            assert_eq!(
                golden_slide_j(&format!("{name}.xml"), 0, &tl, morph.as_ref()).pretty(),
                std::fs::read_to_string(&path).unwrap(),
                "{name}: bytes"
            );
        }
        // Every golden with `morphPairs` was compared above; the two decks
        // and the cases R34 added are among them.
        assert_eq!((decks.len(), cases.len()), (21, 35));
    }

    /// R9: PowerPoint wrote every `after` to start when all before it ended.
    #[test]
    fn every_after_starts_when_the_step_has_ended() {
        for name in &decks() {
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

        // paths 2: a second path replaces the first (PowerPoint's film:
        // the shape snaps back to its layout x and ends 0.25 below it).
        let t = &corpus("paths").slides[1].timeline;
        let last = states(t).pop().unwrap();
        assert_eq!(last.moved["2"], (0.0, 0.25));
        // order 3: `Chained` (its second path starts where the first
        // ended) ends 0.25 right and down; `Restart` 0.25 down.
        let st = states(&corpus("order").slides[2].timeline);
        assert_eq!(st[2].moved["2"], (0.25, 0.25));
        assert_eq!(st[4].moved["3"], (0.0, 0.25));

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
        for name in &decks() {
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
                // derived from behaviours the text doesn't carry (R24), and
                // a keep line's path stays in the slide's XML, not the text
                // (`paths-more` slide 2: a loop too long to print).
                let kept: BTreeSet<String> = tl
                    .effects()
                    .map(|(_, e)| e)
                    .filter(|e| e.as_keep() && e.path.is_some())
                    .filter_map(|e| e.target.as_ref().map(Target::key))
                    .collect();
                let seen = |t: &Timeline| -> Vec<State> {
                    states(t)
                        .into_iter()
                        .map(|s| State {
                            hidden: s.hidden,
                            moved: s
                                .moved
                                .into_iter()
                                .filter(|(k, _)| !kept.contains(k))
                                .collect(),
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
            // `cases/before/` holds R34's slides shown before, not cases.
            if p.is_dir() {
                continue;
            }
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
        // R14 names checkerboard by its element (it was `other:checker`);
        // the old text still reads back as the kind.
        assert!(
            texts.contains(&"transition: checker 2s".to_string()),
            "{texts:#?}"
        );
        assert_eq!(
            parse_text("transition: other:checker 2s")
                .unwrap()
                .transition
                .map(|t| transition_text(&t)),
            Some("transition: checker 2s".to_string())
        );
        assert!(
            texts.contains(&"transition: fade 2s after 2s".to_string()),
            "{texts:#?}"
        );
        // Kinds R14 added, `orient` included.
        let kinds: Vec<String> = corpus("transition-kinds")
            .slides
            .iter()
            .filter_map(|s| s.timeline.transition.as_ref().map(transition_text))
            .collect();
        for want in [
            "transition: split dir=in orient=vert 1s",
            "transition: cut-black 1s",
            "transition: pull dir=lu 1s",
            "transition: other:reveal dir=r 1s",
        ] {
            assert!(kinds.contains(&want.to_string()), "{want}: {kinds:#?}");
        }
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
        assert_eq!(golden_slide("x", 1, &tl, None)["interactive"], 1);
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
        assert!(golden_slide("x", 1, &tl, None).get("approximate").is_some());

        for odd in [
            "<p:timing/>",
            "<p:timing><p:tnLst><p:par><p:cTn nodeType=\"tmRoot\"><p:childTnLst><p:seq><p:cTn nodeType=\"mainSeq\"><p:childTnLst><p:par><p:cTn><p:childTnLst><p:par><p:cTn presetClass=\"entr\" presetID=\"x\" nodeType=\"clickEffect\"><p:childTnLst><p:set><p:cBhvr><p:cTn dur=\"-5\"/><p:tgtEl><p:spTgt spid=\"nope\"/></p:tgtEl></p:cBhvr></p:set><p:animMotion path=\"M 0 0 L\"/></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>",
            "<p:transition/>",
        ] {
            let xml = slide_with(odd);
            let tl = parse_xml(&xml);
            let _ = golden_slide("x", 1, &tl, None);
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
        assert_eq!(
            golden_slide("x", 0, &tl, None)["steps"][1][0]["target"],
            "4"
        );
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
        let _ = golden_slide("x", 0, &tl, None);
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
    }

    /// R2a: a number is a plain decimal and nothing else.
    #[test]
    fn r2a_numbers_are_plain_decimals() {
        for (v, want) in [
            ("1", Some(1.0)),
            ("-2.5", Some(-2.5)),
            ("+.5", Some(0.5)),
            ("5.", Some(5.0)),
            ("1e3", Some(1000.0)),
            ("1E-2", Some(0.01)),
            ("150000", Some(150000.0)),
            ("", None),
            (" 1", None),
            ("1 ", None),
            ("\u{a0}1", None),
            ("0x10", None),
            ("0o7", None),
            ("0b1", None),
            ("Infinity", None),
            ("NaN", None),
            ("1e", None),
            (".", None),
            ("+", None),
            ("1e400", None),
            ("1,5", None),
        ] {
            assert_eq!(decimal(v), want, "{v:?}");
        }
        // A blank or hexadecimal scale point is absent: the grow holds
        // nothing.
        for xy in ["", "0x30000", " 150000"] {
            let g = bh(
                "animScale",
                "",
                r#"dur="500" fill="hold""#,
                "2",
                "",
                &format!(r#"<p:by x="{xy}" y="{xy}"/>"#),
            );
            assert!(
                !last(&clicks(&[vec![fx(r#"fill="hold""#, &g)]])).holds(),
                "{xy:?}"
            );
        }
    }

    /// R21: a colour past its caps, or a `by` chain past 16 on one target
    /// and attribute, makes the slide plain; the transition stays.
    #[test]
    fn r21_a_colour_past_its_caps_makes_the_slide_plain() {
        let clr = |inner: &str| {
            bh(
                "animClr",
                r#"clrSpc="hsl""#,
                r#"dur="500" fill="hold""#,
                "2",
                "fillcolor",
                inner,
            )
        };
        let a = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
        let mods = |n: usize| r#"<a:lumMod val="50000"/>"#.repeat(n);
        let attrs = |n: usize| (0..n).map(|i| format!(r#" k{i}="1""#)).collect::<String>();
        let ok = clicks(&[vec![fx(
            "",
            &clr(&format!(
                r#"<p:to><a:srgbClr {a} val="FF0000"{}>{}</a:srgbClr></p:to>"#,
                attrs(7),
                mods(8)
            )),
        )]]);
        assert_eq!(ok.skipped, None);
        // 8 own attributes and a prefixed one: under the cap.
        let prefixed = clicks(&[vec![fx(
            "",
            &clr(&format!(
                r#"<p:to><a:srgbClr {a} xmlns:x="urn:x" x:e="1" val="FF0000"{}/></p:to>"#,
                attrs(7)
            )),
        )]]);
        assert_eq!(prefixed.skipped, None);
        let st = last(&prefixed);
        let to = st.color["2"].fill.as_ref().unwrap().to.as_ref().unwrap();
        assert!(to.attrs.iter().all(|(k, _)| !k.contains(':')), "{to:?}");
        for inner in [
            format!(r#"<p:to><a:srgbClr {a} val="FF0000"{}/></p:to>"#, attrs(8)),
            format!(
                r#"<p:by><a:srgbClr {a} val="FF0000">{}</a:srgbClr></p:by>"#,
                mods(9)
            ),
            format!(
                r#"<p:from><a:srgbClr {a} val="FF0000">{}</a:srgbClr></p:from>"#,
                mods(9)
            ),
            // 60,000 transforms once took 846 MB in `states()`.
            format!(
                r#"<p:by><p:hsl {a} h="0" s="0" l="1">{}</p:hsl></p:by>"#,
                "<a:x/>".repeat(60_000)
            ),
        ] {
            assert_eq!(
                clicks(&[vec![fx("", &clr(&inner))]]).skipped,
                Some("colour-too-large")
            );
        }
        // A `by` chain: 16 on one target and attribute is fine, 17 is not;
        // other targets or another first attribute count apart.
        let by = |spid: &str, attr: &str| {
            bh(
                "animClr",
                "",
                r#"dur="1" fill="hold""#,
                spid,
                attr,
                r#"<p:by><p:hsl h="0" s="0" l="-100"/></p:by>"#,
            )
        };
        let chain = |n: usize, other: &str| {
            let mut g: Vec<String> = (0..n).map(|_| fx("", &by("4", "fillcolor"))).collect();
            g.extend((0..16).map(|_| fx("", &by(other, "fill.color"))));
            g.extend((0..16).map(|_| fx("", &by("4", "FILL.color"))));
            clicks(&[g])
        };
        assert_eq!(chain(16, "5").skipped, None);
        assert_eq!(chain(17, "5").skipped, Some("colour-too-large"));
        let st = last(&chain(16, "5"));
        // `fillcolor` and `fill.color` both colour the fill: one chain.
        assert_eq!(st.color["4"].fill.as_ref().unwrap().by.len(), 32);
        // In an on-shape-click sequence the colour caps hold too, and the
        // transition is still read.
        let big = clr(&format!(
            r#"<p:to><a:srgbClr {a} val="FF0000">{}</a:srgbClr></p:to>"#,
            mods(9)
        ));
        let tl = parse_xml(&slide_with(&format!(
            r#"<p:transition spd="slow"><p:fade/></p:transition><p:timing><p:tnLst><p:par><p:cTn nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn nodeType="interactiveSeq"><p:stCondLst><p:cond evt="onClick"><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cond></p:stCondLst><p:childTnLst><p:par><p:cTn><p:childTnLst>{}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#,
            fx("", &big)
        )));
        assert_eq!(tl.skipped, Some("colour-too-large"));
        assert_eq!(tl.transition.as_ref().map(|t| t.dur), Some(1000));
        assert_eq!(tl.steps, vec![Vec::new()]);
    }

    /// R21's values cap: each main-sequence behaviour's keys (a range one
    /// per paragraph, at most 256) times the states from its step on; past
    /// 250,000 the slide plays plain before any state is built.
    #[test]
    fn what_a_slide_holds_is_bounded() {
        let para = |spid: &str| {
            format!(
                r#"<p:par><p:cTn presetClass="emph" presetID="6" nodeType="clickEffect" fill="hold"><p:childTnLst><p:animScale><p:cBhvr><p:cTn dur="500" fill="hold"/><p:tgtEl><p:spTgt spid="{spid}"><p:txEl><p:pRg st="0" end="1000"/></p:txEl></p:spTgt></p:tgtEl></p:cBhvr><p:by x="150000" y="150000"/></p:animScale></p:childTnLst></p:cTn></p:par>"#
            )
        };
        let mut groups: Vec<Vec<String>> = vec![(2..12).map(|s| para(&s.to_string())).collect()];
        let st = last(&clicks(&groups));
        // The first 256 paragraphs of each range.
        assert_eq!(st.scale.len(), 10 * 256);
        assert!(st.scale.contains_key("2:p255-255") && !st.scale.contains_key("2:p256-256"));
        for _ in 0..299 {
            groups.push(vec![fx("", &grow(r#"dur="1" fill="hold""#, "99", 150000))]);
        }
        // 10 × 256 keys × 300 states from click 1 on, past the cap.
        let t0 = std::time::Instant::now();
        let tl = clicks(&groups);
        assert_eq!(tl.skipped, Some("too-many-values"));
        assert_eq!(states(&tl).len(), 1);
        assert!(t0.elapsed().as_secs() < 5, "{:?}", t0.elapsed());
    }

    /// R21 with R3: a behaviour without its own `p:tgtEl` writes nothing,
    /// so it counts nothing towards the values cap, whatever its effect
    /// targets.
    #[test]
    fn r21_an_untargeted_behaviour_counts_no_values() {
        let untargeted = r#"<p:animScale><p:cBhvr><p:cTn dur="500" fill="hold"/></p:cBhvr><p:by x="150000" y="150000"/></p:animScale>"#;
        // An entrance on 256 paragraphs (256 × 300 values), then 1000
        // behaviours with no target of their own: counted by the effect's
        // target they would be far past 250,000.
        let show = r#"<p:set><p:cBhvr><p:cTn dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="2"><p:txEl><p:pRg st="0" end="255"/></p:txEl></p:spTgt></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set>"#;
        let fx_para = format!(
            r#"<p:par><p:cTn presetClass="entr" presetID="1" nodeType="clickEffect" fill="hold"><p:childTnLst>{show}{}</p:childTnLst></p:cTn></p:par>"#,
            untargeted.repeat(1000)
        );
        let mut groups = vec![vec![fx_para]];
        for _ in 0..299 {
            groups.push(vec![fx("", &grow(r#"dur="1" fill="hold""#, "9", 150000))]);
        }
        let tl = clicks(&groups);
        assert_eq!(tl.skipped, None);
        assert_eq!(tl.clicks(), 300);
        // And they hold nothing either.
        assert!(!last(&tl).scale.keys().any(|k| k.starts_with("2")));
    }

    /// R28/R29: only PresentationML `strVal`, `fltVal`, `intVal` and
    /// `boolVal` are values, under any prefix.
    #[test]
    fn r28_only_presentationml_value_elements_are_values() {
        let set = |spid: &str, attr: &str, to: &str| {
            fx(
                "",
                &bh(
                    "set",
                    "",
                    r#"dur="1" fill="hold""#,
                    spid,
                    attr,
                    &format!("<p:to>{to}</p:to>"),
                ),
            )
        };
        let tl = clicks(&[vec![
            set("2", "style.opacity", r#"<p:clrVal val="0.5"/>"#),
            set(
                "3",
                "style.opacity",
                r#"<x:fltVal xmlns:x="urn:x" val="0.5"/>"#,
            ),
            set(
                "4",
                "style.opacity",
                r#"<q:fltVal xmlns:q="http://schemas.openxmlformats.org/presentationml/2006/main" val="0.5"/>"#,
            ),
            set("5", "style.opacity", r#"<p:intVal val="0"/>"#),
            set("6", "fill.on", r#"<p:foo val="true"/>"#),
            set("7", "fill.on", r#"<p:boolVal val="false"/>"#),
            set(
                "8",
                "stroke.on",
                r#"<x:strVal xmlns:x="urn:x" val="true"/>"#,
            ),
            set("9", "stroke.on", r#"<p:strVal val="true"/>"#),
        ]]);
        let s = last(&tl);
        assert_eq!(s.opacity.keys().collect::<Vec<_>>(), ["4", "5"]);
        assert_eq!(s.opacity["4"], 0.5);
        assert_eq!(s.color.keys().collect::<Vec<_>>(), ["7", "9"]);
        assert_eq!(s.color["7"].fill.as_ref().unwrap().on, Some(false));
        assert_eq!(s.color["9"].line.as_ref().unwrap().on, Some(true));
    }

    /// R19's grammar: words at XML whitespace and commas, each a letter or
    /// an R2a decimal; the first other word, or a non-finite number, ends
    /// the string.
    #[test]
    fn r19_a_path_is_words_of_letters_and_decimals() {
        assert_eq!(path_end("M 0 0 L 0.5 ? 0.5"), (0.0, 0.0));
        assert_eq!(path_end("M0 0L.5.5"), (0.0, 0.0));
        assert_eq!(path_end("M 0 0 L 1e999 1 L 0.2 0.2"), (0.0, 0.0));
        assert_eq!(path_end("M 0,0 L 0.25,0.1 E"), (0.25, 0.1));
        assert_eq!(path_end("M\t0\r\n0\nL ,, .5 +.25"), (0.5, 0.25));
        assert_eq!(path_end("M 0 0 L 0.1 0.1 L 0.2 0.2x L 1 1"), (0.1, 0.1));
        assert_eq!(path_end("M 0 0 L 0.1 0.1 L 1. 0.3"), (1.0, 0.3));
        assert_eq!(path_end("M 0 0 L 0.1 0.1 L 0.3 0.3\u{a0}"), (0.1, 0.1));
    }

    /// R23a: a CR LF pair or lone CR in an element's text is a line feed; a
    /// child element's tags drop and its text stays.
    #[test]
    fn r23a_element_text_is_its_text_content() {
        let doc = roxmltree::Document::parse(
            "<a>  style.<x:b xmlns:x=\"u\">visi</x:b>bility<!-- c --><?pi x?>\r\n</a>",
        )
        .unwrap();
        assert_eq!(element_text(doc.root_element()), "style.visibility");
        for (src, want) in [
            ("<a>x\r\ny</a>", "x\ny"),
            ("<a>x\ry</a>", "x\ny"),
            ("<a>x&#13;y</a>", "x\ry"),
            ("<a><![CDATA[x\r\ny]]></a>", "x\ny"),
            ("<a>&#xa0;x </a>", "\u{a0}x"),
        ] {
            let doc = roxmltree::Document::parse(src).unwrap();
            assert_eq!(element_text(doc.root_element()), want, "{src:?}");
        }
    }

    /// R18: a path is an offset from the layout place; within a step the
    /// path that ends last decides, ties in document order.
    #[test]
    fn r18_the_path_that_ends_last_decides() {
        let path = |p: &str, ctn: &str, spid: &str| {
            format!(
                r#"<p:par><p:cTn presetClass="path" presetID="0" nodeType="clickEffect"><p:childTnLst><p:animMotion origin="layout" path="{p}"><p:cBhvr><p:cTn {ctn}/><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl></p:cBhvr></p:animMotion></p:childTnLst></p:cTn></p:par>"#
            )
        };
        // Across steps: the second replaces the first.
        let tl = clicks(&[
            vec![path("M 0 0 L 0.25 0 E", r#"dur="500""#, "2")],
            vec![path("M 0 0 L 0 0.25 E", r#"dur="500""#, "2")],
        ]);
        let st = states(&tl);
        assert_eq!(st[1].moved["2"], (0.25, 0.0));
        assert_eq!(st[2].moved["2"], (0.0, 0.25));
        // Chained: written to start where the first ended.
        let tl = clicks(&[
            vec![path("M 0 0 L 0.25 0 E", r#"dur="500""#, "2")],
            vec![path("M 0.25 0 L 0.25 0.25 E", r#"dur="500""#, "2")],
        ]);
        assert_eq!(last(&tl).moved["2"], (0.25, 0.25));
        // Within a step: the later end wins, whatever the document order;
        // one that never ends goes last; ties keep document order.
        let tl = clicks(&[vec![
            path("M 0 0 L 0.5 0 E", r#"dur="2000""#, "2"),
            path("M 0 0 L 0 0.5 E", r#"dur="500""#, "2"),
            path("M 0 0 L 0.1 0 E", r#"dur="indefinite""#, "3"),
            path("M 0 0 L 0.2 0 E", r#"dur="500""#, "3"),
            path("M 0 0 L 0.3 0 E", r#"dur="700""#, "4"),
            path("M 0 0 L 0.4 0 E", r#"dur="700""#, "4"),
        ]]);
        let s = last(&tl);
        assert_eq!(s.moved["2"], (0.5, 0.0));
        assert_eq!(s.moved["3"], (0.1, 0.0));
        assert_eq!(s.moved["4"], (0.4, 0.0));
    }

    /// R28: `p:anim`'s value at `q`, each branch.
    #[test]
    fn r28_anim_values_follow_their_keys() {
        let k = |keys: &[(f64, f64)], q: f64| key_value(keys, q, false);
        let keys = [(0.2, 1.0), (0.5, 2.0), (0.5, 3.0), (1.0, 5.0)];
        assert_eq!(k(&keys, 0.0), 1.0);
        assert_eq!(k(&keys, 0.35), 1.5);
        // A time several keys share: the last of them.
        assert_eq!(k(&keys, 0.5), 3.0);
        assert_eq!(k(&keys, 0.75), 4.0);
        assert_eq!(k(&keys, 2.0), 5.0);
        assert_eq!(key_value(&keys, 0.35, true), 1.0);
        let anim = |own: &str, tavs: &str| Bhv {
            target: None,
            delay: 0,
            dur: Some(500),
            repeat: Some(1000),
            auto_rev: false,
            accel: 0,
            decel: 0,
            fill: None,
            attrs: vec!["style.opacity".into()],
            end: None,
            kind: {
                let xml = format!(
                    r#"<p:anim xmlns:p="{NS_P}" {own}><p:tavLst>{tavs}</p:tavLst></p:anim>"#
                );
                let doc = roxmltree::Document::parse(&xml).unwrap();
                behaviour_kind(doc.root_element())
            },
        };
        let tav = |tm: &str, v: &str| format!(r#"<p:tav {tm}><p:val>{v}</p:val></p:tav>"#);
        let flt = |v: &str| format!(r#"<p:fltVal val="{v}"/>"#);
        let two = format!(
            "{}{}",
            tav(r#"tm="0""#, &flt("0")),
            tav(r#"tm="100000""#, &flt("1"))
        );
        assert_eq!(anim_held(&anim("", &two), 0.5, 9.0), Some(0.5));
        assert_eq!(
            anim_held(&anim(r#"valueType="num""#, &two), 0.5, 9.0),
            Some(0.5)
        );
        assert_eq!(
            anim_held(&anim(r#"calcmode="discrete""#, &two), 0.5, 9.0),
            Some(0.0)
        );
        assert_eq!(anim_held(&anim(r#"valueType="clr""#, &two), 0.5, 9.0), None);
        assert_eq!(anim_held(&anim(r#"calcmode="fmla""#, &two), 0.5, 9.0), None);
        // A strVal decimal is a number; a boolVal never is.
        let s = format!(
            "{}{}",
            tav(r#"tm="0""#, r#"<p:strVal val="0.2"/>"#),
            tav(r#"tm="100000""#, &flt("0.4"))
        );
        assert!((anim_held(&anim("", &s), 0.5, 9.0).unwrap() - 0.3).abs() < 1e-12);
        let b = format!(
            "{}{}",
            tav(r#"tm="0""#, r#"<p:boolVal val="1"/>"#),
            tav(r#"tm="100000""#, &flt("1"))
        );
        assert_eq!(anim_held(&anim("", &b), 0.5, 9.0), None);
        // Out of 0–1, or before the one before: no value.
        let out = format!(
            "{}{}",
            tav(r#"tm="0""#, &flt("0")),
            tav(r#"tm="100001""#, &flt("1"))
        );
        assert_eq!(anim_held(&anim("", &out), 0.5, 9.0), None);
        let back = format!(
            "{}{}",
            tav(r#"tm="50000""#, &flt("0")),
            tav(r#"tm="10000""#, &flt("1"))
        );
        assert_eq!(anim_held(&anim("", &back), 0.5, 9.0), None);
        // Without times: spread evenly; a single one at 0.
        let even = format!(
            "{}{}{}",
            tav("", &flt("0")),
            tav("", &flt("1")),
            tav("", &flt("0"))
        );
        assert_eq!(anim_held(&anim("", &even), 0.75, 9.0), Some(0.5));
        assert_eq!(
            anim_held(&anim("", &tav("", &flt("0.3"))), 0.5, 9.0),
            Some(0.3)
        );
        // Without tavs: from/to/by, from the value held so far.
        assert_eq!(
            anim_held(&anim(r#"from="0" to="1""#, ""), 0.25, 9.0),
            Some(0.25)
        );
        assert_eq!(anim_held(&anim(r#"to="1""#, ""), 0.5, 0.0), Some(0.5));
        assert_eq!(
            anim_held(&anim(r#"from="1" by="-0.5""#, ""), 0.5, 9.0),
            Some(0.75)
        );
        assert_eq!(
            anim_held(&anim(r#"by="-0.5""#, ""), 1.0, 0.8),
            Some(0.30000000000000004)
        );
        assert_eq!(anim_held(&anim("", ""), 0.5, 0.6), Some(0.6));
        assert_eq!(anim_held(&anim(r#"to="x""#, ""), 0.5, 0.6), None);
        assert_eq!(anim_held(&anim(r#"from="0x1" to="1""#, ""), 0.5, 0.6), None);
    }

    /// R31: a change whose result isn't finite is dropped and the value
    /// stays.
    #[test]
    fn r31_a_change_that_is_not_finite_is_dropped() {
        let h = r#"dur="500" fill="hold""#;
        let tl = clicks(&[
            vec![fx(r#"fill="hold""#, &grow(h, "2", 150000))],
            vec![fx(
                r#"fill="hold""#,
                &bh(
                    "animScale",
                    "",
                    h,
                    "2",
                    "",
                    r#"<p:by x="1e308" y="1e308"/>"#,
                ),
            )],
            vec![fx(
                r#"fill="hold""#,
                &bh(
                    "animScale",
                    "",
                    h,
                    "2",
                    "",
                    r#"<p:by x="1e308" y="1e308"/>"#,
                ),
            )],
        ]);
        let st = states(&tl);
        assert_eq!(st[1].scale["2"], (1.5, 1.5));
        assert_eq!(st[2].scale["2"].0, round4(1.5 * (1.0 + (1e303 - 1.0))));
        assert_eq!(st[3].scale["2"], st[2].scale["2"]);
    }

    /// R32: on a shape built by paragraph, a whole-shape change acts on its
    /// body (`:bg`); its text colour holds nothing; paragraph keys are
    /// kept per paragraph and the later change wins where ranges overlap.
    #[test]
    fn r32_a_split_shapes_whole_acts_on_its_body() {
        let h = r#"dur="500" fill="hold""#;
        let a = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
        let tgt = |rng: &str| {
            if rng.is_empty() {
                r#"<p:spTgt spid="2"/>"#.to_string()
            } else if rng == "bg" {
                r#"<p:spTgt spid="2"><p:bg/></p:spTgt>"#.to_string()
            } else {
                format!(r#"<p:spTgt spid="2"><p:txEl><p:pRg {rng}/></p:txEl></p:spTgt>"#)
            }
        };
        let b = |tag: &str, rng: &str, attr: &str, inner: &str| {
            fx(
                r#"fill="hold""#,
                &format!(
                    r#"<p:{tag}><p:cBhvr><p:cTn {h}/><p:tgtEl>{}</p:tgtEl><p:attrNameLst><p:attrName>{attr}</p:attrName></p:attrNameLst></p:cBhvr>{inner}</p:{tag}>"#,
                    tgt(rng)
                ),
            )
        };
        let grow = r#"<p:by x="150000" y="150000"/>"#;
        let red = format!(r#"<p:to><a:srgbClr {a} val="FF0000"/></p:to>"#);
        let blue = format!(r#"<p:to><a:srgbClr {a} val="0000FF"/></p:to>"#);
        let tl = clicks(&[
            vec![b("animScale", "bg", "", grow)],
            vec![b("animScale", r#"st="0" end="1""#, "", grow)],
            vec![b("animScale", "", "", grow)],
            vec![b("animClr", "", "style.color", &red)],
            vec![b("animClr", "", "fillcolor", &red)],
            vec![b("animClr", r#"st="0" end="2""#, "style.color", &red)],
            vec![b("animClr", r#"st="1" end="1""#, "style.color", &blue)],
        ]);
        let st = states(&tl);
        // The body grows twice; the paragraphs once; no key on the whole.
        assert_eq!(st[3].scale["2:bg"], (2.25, 2.25));
        assert_eq!(st[3].scale["2:p0-0"], (1.5, 1.5));
        assert_eq!(st[3].scale["2:p1-1"], (1.5, 1.5));
        assert!(!st[3].scale.contains_key("2") && !st[3].scale.contains_key("2:p0-1"));
        // A whole-shape font colour holds nothing; its fill goes on the body.
        assert!(!st[4].color.contains_key("2") && !st[4].color.contains_key("2:bg"));
        assert!(st[5].color["2:bg"].fill.is_some());
        let text = |s: &State, k: &str| {
            s.color[k].text.as_ref().unwrap().to.as_ref().unwrap().attrs[0]
                .1
                .clone()
        };
        assert_eq!(text(&st[6], "2:p2-2"), "FF0000");
        // The later, narrower range wins on the paragraph they share.
        assert_eq!(text(&st[7], "2:p1-1"), "0000FF");
        assert_eq!(text(&st[7], "2:p0-0"), "FF0000");
        // A shape never built by paragraph keeps its own key.
        let tl = clicks(&[vec![fx(r#"fill="hold""#, &grow_on("3"))]]);
        assert_eq!(last(&tl).scale["3"], (1.5, 1.5));
        assert_eq!(split_shapes(&tl).len(), 0);
    }

    fn grow_on(spid: &str) -> String {
        grow(r#"dur="500" fill="hold""#, spid, 150000)
    }

    /// R23a: attribute values normalise literal whitespace, `&#10;` stays
    /// a line feed; an attrName's comments and PIs are not text.
    #[test]
    fn r23a_xml_text_is_read_as_xml_gives_it() {
        let x = |attr_name: &str, val: &str| {
            let a = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
            last(&clicks(&[vec![fx(
                r#"fill="hold""#,
                &bh(
                    "animClr",
                    "",
                    r#"dur="500" fill="hold""#,
                    "2",
                    attr_name,
                    &format!(r#"<p:to><a:schemeClr {a} val="{val}"/></p:to>"#),
                ),
            )]]))
        };
        let v = |s: &State| {
            s.color["2"]
                .fill
                .as_ref()
                .unwrap()
                .to
                .as_ref()
                .unwrap()
                .attrs[0]
                .1
                .clone()
        };
        assert_eq!(v(&x("fillcolor", "accent2&#10;")), "accent2\n");
        assert_eq!(v(&x("fillcolor", "accent2\n")), "accent2 ");
        assert_eq!(v(&x("fillcolor", "accent2\r\n")), "accent2 ");
        assert_eq!(v(&x("fill<!--c-->color<?p i?>", "a")), "a");
        assert_eq!(v(&x(" <![CDATA[fillcolor]]> ", "a")), "a");
        assert!(x("<![CDATA[ fillcolor]]>x", "a").color.is_empty());
    }
}
