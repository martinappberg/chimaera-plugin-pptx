//! The XML PowerPoint wrote, as stencils: each file under `stencils/` is one
//! element exactly as a corpus deck holds it (its first line says which deck,
//! slide and effect), with only its slots turned into markers:
//!
//! - `{ID}` each `p:cTn@id`, numbered as the writer hands them out;
//! - `{NODE}` the trigger (`clickEffect`, `withEffect`, `afterEffect`),
//!   `{DELAY}` the effect node's own start delay (ms), `{GRP}` its build
//!   group (`grpId`; the attribute goes when the target takes none);
//! - `{TGT}` the `p:spTgt` (a shape, `p:bg`, or `p:txEl/p:pRg`);
//! - `{D}` the effect's duration (ms), `{D-1}` the last millisecond (where
//!   an exit hides its shape), `{D*n/d}` a fixed share of it (teeter's
//!   swings): PowerPoint's own saves of one effect at several durations
//!   (fade at 250, 500 and 1500 ms, fly at 500 and 2000 ms) differ in
//!   exactly these;
//! - `{PATH}` and `{PRESET}` a motion path's string and preset id, `{SPIN}`
//!   a spin's `by` (60000ths of a degree), `{SX}` `{SY}` a grow/shrink's
//!   scale (100000ths);
//! - containers: `{BODY}` what they hold, `{T}` a group's start, `{MAIN}`
//!   the main sequence's id or element, `{BLD}` the build list;
//!   transitions: `{DUR}`, `{ADV}`, `{EL}`, `{OPT}`.
//!
//! The recordings were checked against every other save of the same effect
//! in the corpus: they slot to the same text, except that PowerPoint writes
//! no `grpId` on a picture, table, group or connector (`objects.pptx`,
//! `filters.pptx` slide 4, `emphasis.pptx` slide 1's group), which the
//! writer follows.

use crate::edit::Fail;
use crate::timing::Param;

/// One recorded effect: what the vocabulary calls it and its XML.
pub struct Stencil {
    pub class: &'static str,
    pub preset: i64,
    pub subtype: i64,
    /// `grow` or `shrink` for grow-shrink (PowerPoint writes a shrink with
    /// `p:to` beside the default `p:by`); empty otherwise.
    pub variant: &'static str,
    /// The duration it was recorded at (ms): the default for a new effect
    /// that gives none. None: it never ends (transparency).
    pub dur: Option<i64>,
    pub xml: &'static str,
}

macro_rules! st {
    ($class:expr, $preset:expr, $sub:expr, $var:expr, $dur:expr, $file:expr) => {
        Stencil {
            class: $class,
            preset: $preset,
            subtype: $sub,
            variant: $var,
            dur: $dur,
            xml: include_str!(concat!("stencils/", $file)),
        }
    };
}

/// Every effect the corpus holds in the vocabulary, by (class, preset,
/// subtype). A path's preset is a slot (`PATHS`).
pub static EFFECTS: &[Stencil] = &[
    st!("entr", 1, 0, "", Some(0), "appear-entr-1-0.xml"),
    st!("entr", 10, 0, "", Some(500), "fade-in-entr-10-0.xml"),
    st!("entr", 2, 1, "", Some(500), "fly-in-entr-2-1.xml"),
    st!("entr", 2, 2, "", Some(500), "fly-in-entr-2-2.xml"),
    st!("entr", 2, 4, "", Some(500), "fly-in-entr-2-4.xml"),
    st!("entr", 2, 8, "", Some(500), "fly-in-entr-2-8.xml"),
    st!("entr", 22, 1, "", Some(500), "wipe-in-entr-22-1.xml"),
    st!("entr", 22, 2, "", Some(500), "wipe-in-entr-22-2.xml"),
    st!("entr", 22, 4, "", Some(500), "wipe-in-entr-22-4.xml"),
    st!("entr", 22, 8, "", Some(500), "wipe-in-entr-22-8.xml"),
    st!("entr", 23, 16, "", Some(500), "zoom-in-entr-23-16.xml"),
    st!("entr", 42, 0, "", Some(1000), "float-in-entr-42-0.xml"),
    st!("entr", 16, 21, "", Some(500), "split-in-entr-16-21.xml"),
    st!("entr", 21, 1, "", Some(2000), "wheel-in-entr-21-1.xml"),
    st!("entr", 6, 16, "", Some(2000), "circle-in-entr-6-16.xml"),
    st!("entr", 6, 32, "", Some(2000), "circle-in-entr-6-32.xml"),
    st!("entr", 4, 16, "", Some(2000), "box-in-entr-4-16.xml"),
    st!("entr", 3, 10, "", Some(500), "blinds-in-entr-3-10.xml"),
    st!("entr", 3, 5, "", Some(500), "blinds-in-entr-3-5.xml"),
    st!("entr", 9, 0, "", Some(500), "dissolve-in-entr-9-0.xml"),
    st!("entr", 16, 26, "", Some(500), "split-in-entr-16-26.xml"),
    st!("entr", 16, 42, "", Some(500), "split-in-entr-16-42.xml"),
    st!("entr", 16, 37, "", Some(500), "split-in-entr-16-37.xml"),
    st!("entr", 21, 2, "", Some(2000), "wheel-in-entr-21-2.xml"),
    st!("entr", 21, 3, "", Some(2000), "wheel-in-entr-21-3.xml"),
    st!("entr", 21, 4, "", Some(2000), "wheel-in-entr-21-4.xml"),
    st!("entr", 21, 8, "", Some(2000), "wheel-in-entr-21-8.xml"),
    st!("entr", 4, 32, "", Some(2000), "box-in-entr-4-32.xml"),
    st!("entr", 23, 528, "", Some(500), "zoom-in-entr-23-528.xml"),
    st!("exit", 1, 0, "", Some(0), "disappear-exit-1-0.xml"),
    st!("exit", 10, 0, "", Some(500), "fade-out-exit-10-0.xml"),
    st!("exit", 2, 1, "", Some(500), "fly-out-exit-2-1.xml"),
    st!("exit", 2, 2, "", Some(500), "fly-out-exit-2-2.xml"),
    st!("exit", 2, 4, "", Some(500), "fly-out-exit-2-4.xml"),
    st!("exit", 2, 8, "", Some(500), "fly-out-exit-2-8.xml"),
    st!("exit", 22, 1, "", Some(500), "wipe-out-exit-22-1.xml"),
    st!("exit", 22, 2, "", Some(500), "wipe-out-exit-22-2.xml"),
    st!("exit", 22, 4, "", Some(500), "wipe-out-exit-22-4.xml"),
    st!("exit", 22, 8, "", Some(500), "wipe-out-exit-22-8.xml"),
    st!("exit", 23, 16, "", Some(500), "zoom-out-exit-23-16.xml"),
    st!("exit", 23, 544, "", Some(500), "zoom-out-exit-23-544.xml"),
    st!("exit", 42, 0, "", Some(1000), "float-out-exit-42-0.xml"),
    st!("exit", 16, 21, "", Some(500), "split-out-exit-16-21.xml"),
    st!("exit", 16, 26, "", Some(500), "split-out-exit-16-26.xml"),
    st!("exit", 16, 42, "", Some(500), "split-out-exit-16-42.xml"),
    st!("exit", 16, 37, "", Some(500), "split-out-exit-16-37.xml"),
    st!("exit", 21, 1, "", Some(2000), "wheel-out-exit-21-1.xml"),
    st!("exit", 21, 2, "", Some(2000), "wheel-out-exit-21-2.xml"),
    st!("exit", 21, 3, "", Some(2000), "wheel-out-exit-21-3.xml"),
    st!("exit", 21, 4, "", Some(2000), "wheel-out-exit-21-4.xml"),
    st!("exit", 21, 8, "", Some(2000), "wheel-out-exit-21-8.xml"),
    st!("exit", 6, 16, "", Some(2000), "circle-out-exit-6-16.xml"),
    st!("exit", 6, 32, "", Some(2000), "circle-out-exit-6-32.xml"),
    st!("exit", 4, 16, "", Some(2000), "box-out-exit-4-16.xml"),
    st!("exit", 4, 32, "", Some(2000), "box-out-exit-4-32.xml"),
    st!("exit", 3, 10, "", Some(500), "blinds-out-exit-3-10.xml"),
    st!("exit", 3, 5, "", Some(500), "blinds-out-exit-3-5.xml"),
    st!("exit", 9, 0, "", Some(2000), "dissolve-out-exit-9-0.xml"),
    st!(
        "emph",
        6,
        0,
        "grow",
        Some(2000),
        "grow-shrink-emph-6-0-grow.xml"
    ),
    st!(
        "emph",
        6,
        0,
        "shrink",
        Some(2000),
        "grow-shrink-emph-6-0-shrink.xml"
    ),
    st!("emph", 8, 0, "", Some(2000), "spin-emph-8-0.xml"),
    st!("emph", 9, 0, "", None, "transparency-emph-9-0.xml"),
    st!("emph", 32, 0, "", Some(1000), "teeter-emph-32-0.xml"),
    st!("emph", 1, 2, "", Some(2000), "fill-color-emph-1-2.xml"),
    st!("emph", 24, 0, "", Some(500), "darken-emph-24-0.xml"),
    st!("path", 0, 0, "", Some(2000), "path.xml"),
];

/// The motion path presets PowerPoint saved in the corpus, each with what
/// it is (the name PowerPoint's scripting gives it): `paths.pptx` and
/// `order.pptx` hold lines right (63), down (42) and diagonal (49), an arc
/// (44) and a circle (1); `paths-more.pptx` lines left (35) and up (64),
/// the other diagonal (56), arcs down (37), left (51) and right (58), turns
/// (36, 43, 50, 57) and a loop (24). All of them write the one path stencil
/// (`path.xml`: every save of every preset slots to it). The order deck's
/// `Chained` path (a string edited into PowerPoint's save under preset 42,
/// which PowerPoint kept on saving again) shows that the preset and the
/// string are independent.
pub const PATHS: &[(i64, &str)] = &[
    (63, "line right"),
    (35, "line left"),
    (64, "line up"),
    (42, "line down"),
    (49, "diagonal down right"),
    (56, "diagonal up right"),
    (44, "arc up"),
    (37, "arc down"),
    (51, "arc left"),
    (58, "arc right"),
    (36, "turn right"),
    (43, "turn up"),
    (50, "turn down"),
    (57, "turn up right"),
    (1, "circle"),
    (24, "loop de loop"),
];

/// A path preset PowerPoint saved.
pub fn path_preset(preset: i64) -> bool {
    PATHS.iter().any(|(p, _)| *p == preset)
}

pub static SKELETON: &str = include_str!("stencils/skeleton.xml");
pub static MAIN_SEQ: &str = include_str!("stencils/mainseq.xml");
pub static CLICK: &str = include_str!("stencils/click.xml");
pub static ON_LOAD: &str = include_str!("stencils/onload.xml");
pub static TIME_GROUP: &str = include_str!("stencils/timegroup.xml");
pub static TRANSITION: &str = include_str!("stencils/transition.xml");
pub static TRANSITION_1S: &str = include_str!("stencils/transition-1s.xml");
pub static MORPH: &str = include_str!("stencils/morph.xml");

/// A stencil's XML without its first line (where it was recorded).
pub fn body(s: &str) -> &str {
    let s = s.split_once('\n').map_or(s, |(_, rest)| rest);
    s.trim_end_matches(['\n', '\r'])
}

/// The stencil for an effect, or why it can't be written.
pub fn find(
    class: &str,
    preset: i64,
    subtype: i64,
    param: Option<Param>,
) -> Option<&'static Stencil> {
    let variant = match (class, preset, param) {
        ("emph", 6, Some(Param::Scale(x, y))) if x < 100_000 || y < 100_000 => "shrink",
        ("emph", 6, _) => "grow",
        _ => "",
    };
    EFFECTS.iter().find(|s| {
        s.class == class
            && s.variant == variant
            && if class == "path" {
                path_preset(preset) && subtype == 0
            } else {
                s.preset == preset && s.subtype == subtype
            }
    })
}

/// Hands out `p:cTn` ids: the next free one in the slide's timing.
pub struct Ids {
    pub next: u64,
}

impl Ids {
    pub fn take(&mut self) -> Result<u64, Fail> {
        let id = self.next;
        if id > u64::from(u32::MAX) {
            return Err(Fail::Bad(
                "the slide's animation ids are used up: save it once in PowerPoint".into(),
            ));
        }
        self.next += 1;
        Ok(id)
    }
}

/// What fills an effect stencil's slots.
pub struct Slots<'a> {
    pub node: &'a str,
    pub delay: i64,
    pub grp: Option<u32>,
    pub tgt: &'a str,
    pub dur: Option<i64>,
    pub path: Option<&'a str>,
    pub preset: i64,
    pub param: Option<Param>,
}

/// `{D*n/d}` of a duration, when it is a whole number of ms.
fn share(d: i64, n: i64, q: i64) -> Option<i64> {
    let v = d.checked_mul(n)?;
    (q > 0 && v % q == 0).then_some(v / q)
}

/// The stencil's text with its slots filled. `name` is for messages.
pub fn fill(
    st: &Stencil,
    s: &Slots,
    ids: &mut Ids,
    name: &str,
    pfx: (&str, &str),
) -> Result<String, Fail> {
    let mut src = prefixed(body(st.xml), pfx.0, pfx.1);
    if s.grp.is_none() {
        src = src.replace(" grpId=\"{GRP}\"", "");
    }
    let mut out = String::with_capacity(src.len() + 64);
    let mut rest = src.as_str();
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('}') else {
            return Err(Fail::Bad(format!("{name}: a stencil is broken")));
        };
        let slot = &rest[at + 1..at + end];
        rest = &rest[at + end + 1..];
        let dur = || {
            s.dur
                .ok_or_else(|| Fail::Bad(format!("{name} needs a duration, like 0.5s")))
        };
        let v = match slot {
            "ID" => ids.take()?.to_string(),
            "NODE" => s.node.to_string(),
            "DELAY" => s.delay.to_string(),
            "GRP" => s.grp.unwrap_or(0).to_string(),
            "TGT" => s.tgt.to_string(),
            "PATH" => crate::edit::esc_attr(s.path.unwrap_or("")),
            "PRESET" => s.preset.to_string(),
            "SPIN" => match s.param {
                Some(Param::Spin(m)) => m
                    .checked_mul(60)
                    // The reader takes 1–9 digits (R2).
                    .filter(|v| v.unsigned_abs() <= 999_999_999)
                    .ok_or_else(|| Fail::Bad(format!("{name}: that angle is too large")))?
                    .to_string(),
                _ => return Err(Fail::Bad(format!("{name} needs its angle, like 360°"))),
            },
            "SX" | "SY" => match s.param {
                Some(Param::Scale(x, y)) => {
                    let v = if slot == "SX" { x } else { y };
                    if !(1..=100_000_000).contains(&v) {
                        return Err(Fail::Bad(format!(
                            "{name}: a scale is between 0.001% and 100000%"
                        )));
                    }
                    v.to_string()
                }
                _ => return Err(Fail::Bad(format!("{name} needs its scale, like 150%"))),
            },
            "D" => dur()?.to_string(),
            "D-1" => (dur()? - 1).max(0).to_string(),
            other => {
                let frac = other
                    .strip_prefix("D*")
                    .and_then(|f| f.split_once('/'))
                    .and_then(|(n, q)| Some((n.parse::<i64>().ok()?, q.parse::<i64>().ok()?)));
                let Some((n, q)) = frac else {
                    return Err(Fail::Bad(format!("{name}: a stencil is broken")));
                };
                let d = dur()?;
                share(d, n, q).ok_or_else(|| {
                    let step = q / gcd(n, q);
                    Fail::Bad(format!(
                        "{name} at {}s would need parts of a millisecond: give a duration that is a multiple of {}s",
                        crate::timing::secs(d),
                        crate::timing::secs(step)
                    ))
                })?
                .to_string()
            }
        };
        out.push_str(&v);
    }
    out.push_str(rest);
    Ok(out)
}

fn gcd(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

/// A container stencil filled: `{ID}` from `ids`, the named slots from
/// `with` (each value inserted as is).
pub fn container(
    st: &str,
    ids: &mut Ids,
    with: &[(&str, &str)],
    pfx: (&str, &str),
) -> Result<String, Fail> {
    let src = prefixed(body(st), pfx.0, pfx.1);
    let src = src.as_str();
    let mut out =
        String::with_capacity(src.len() + with.iter().map(|(_, v)| v.len()).sum::<usize>());
    let mut rest = src;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('}') else {
            return Err(Fail::Bad("a stencil is broken".into()));
        };
        let slot = &rest[at + 1..at + end];
        rest = &rest[at + end + 1..];
        if let Some((_, v)) = with.iter().find(|(k, _)| *k == slot) {
            out.push_str(v);
        } else if slot == "ID" {
            out.push_str(&ids.take()?.to_string());
        } else {
            return Err(Fail::Bad("a stencil is broken".into()));
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// Recorded text with PowerPoint's own prefixes (`p:`, `a:`) changed to the
/// ones the slide declares. Only stencil text goes through here, before
/// anything from the slide is put in it.
pub fn prefixed(s: &str, p: &str, a: &str) -> String {
    let mut s = s.to_string();
    if p != "p:" {
        s = s
            .replace("<p:", &format!("<{p}"))
            .replace("</p:", &format!("</{p}"));
    }
    if a != "a:" {
        s = s
            .replace("<a:", &format!("<{a}"))
            .replace("</a:", &format!("</{a}"));
    }
    s
}
