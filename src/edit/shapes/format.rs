//! Text formatting: `format_text`, and the same paragraph properties on the
//! paragraphs `set_text`, `add_text` and `add_slide` write. Each change is
//! a splice of the touched `a:pPr` or `a:rPr` (or `a:endParaRPr`), written
//! where PowerPoint puts it: attributes and children in schema order, an
//! element that is not there made at its place. A run split by `text`
//! becomes up to three runs with the run's own properties. Words stay.
//!
//! What PowerPoint for Mac 16.115 wrote when its object model set these
//! (recorded 2026-11-28, `a3f-rec*.pptx`): `a:buChar` with
//! `indent="-285750"`, `a:buAutoNum type="arabicPeriod"` with
//! `indent="-342900"` in a text box (`marL="514350" indent="-514350"` and
//! `a:buFont typeface="Arial"` in a body placeholder), `a:buNone` alone in
//! a body placeholder, `lvl="1"`, `algn="ctr"`/`"r"`/`"just"`, `b="1"
//! i="1" u="sng"`, `sz="2400"` before an `a:solidFill` holding
//! `a:schemeClr val="accent2"` or `a:srgbClr val="1F4E79"`, a table cell
//! the same. The hanging indent's left margin (`marL`, which the object
//! model left out, so the bullet hung outside the box) and the bullet's
//! `a:buFont` are the Bullets button's, as the masters write them.
//!
//! `bullets: "none"`: PowerPoint, through scripting, wrote `a:buNone` alone
//! in a body placeholder. This code writes that, and also `marL="0"
//! indent="0"` when the paragraph would otherwise keep a hanging indent
//! (its own, or one it inherits), which is what PowerPoint's own Bullets
//! button leaves and what looks right: the text starts at the margin
//! instead of hanging from a bullet that is no longer there. That part is
//! mirrored from the Bullets button, not recorded.

use std::ops::Range;

use chimaera_plugin_api::serde_json::Value;
use roxmltree::{Document, Node};

use super::{kid, kids, node_at, parse, prefix, shape_at, start_tag, what, Cx, Fail, NS_A, NS_P};
use crate::edit::{attr_span, content_end, esc, esc_attr, splice, ShapeRef, Splice};
use crate::timing;

/// Paragraphs one `paras` argument may name.
const PARAS_ARG_MAX: usize = 1_000;
/// The left margin a bullet hangs from, per level step (EMU): half an inch.
const LEVEL_STEP: i64 = 457_200;
/// A character bullet's and a number's hanging indent (EMU).
const CHAR_HANG: i64 = 285_750;
const NUMBER_HANG: i64 = 342_900;

/// `a:pPr`'s attributes and children in the schema's order.
const PPR_ATTRS: &[&str] = &[
    "marL",
    "marR",
    "lvl",
    "indent",
    "algn",
    "defTabSz",
    "rtl",
    "eaLnBrk",
    "fontAlgn",
    "latinLnBrk",
    "hangingPunct",
];
const PPR_KIDS: &[&str] = &[
    "lnSpc",
    "spcBef",
    "spcAft",
    "buClrTx",
    "buClr",
    "buSzTx",
    "buSzPct",
    "buSzPts",
    "buFontTx",
    "buFont",
    "buNone",
    "buAutoNum",
    "buChar",
    "buBlip",
    "tabLst",
    "defRPr",
    "extLst",
];
/// `a:rPr`'s (and `a:endParaRPr`'s) attributes and children in order.
const RPR_ATTRS: &[&str] = &[
    "kumimoji",
    "lang",
    "altLang",
    "sz",
    "b",
    "i",
    "u",
    "strike",
    "kern",
    "cap",
    "spc",
    "normalizeH",
    "baseline",
    "noProof",
    "dirty",
    "err",
    "smtClean",
    "smtId",
    "bmk",
];
const RPR_KIDS: &[&str] = &[
    "ln",
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
    "effectLst",
    "effectDag",
    "highlight",
    "uLnTx",
    "uLn",
    "uFillTx",
    "uFill",
    "latin",
    "ea",
    "cs",
    "sym",
    "hlinkClick",
    "hlinkMouseOver",
    "rtl",
    "extLst",
];
const BULLET_KINDS: &[&str] = &["buNone", "buAutoNum", "buChar", "buBlip"];
const BULLET_LOOK: &[&str] = &[
    "buClrTx", "buClr", "buSzTx", "buSzPct", "buSzPts", "buFontTx", "buFont",
];
const FILLS: &[&str] = &[
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];

/// Theme colours by the names an agent gives, and what PowerPoint writes.
const THEME_COLOURS: &[(&str, &str)] = &[
    ("text1", "tx1"),
    ("text2", "tx2"),
    ("background1", "bg1"),
    ("background2", "bg2"),
    ("accent1", "accent1"),
    ("accent2", "accent2"),
    ("accent3", "accent3"),
    ("accent4", "accent4"),
    ("accent5", "accent5"),
    ("accent6", "accent6"),
    ("dark1", "dk1"),
    ("dark2", "dk2"),
    ("light1", "lt1"),
    ("light2", "lt2"),
    ("hyperlink", "hlink"),
    ("followedhyperlink", "folHlink"),
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Bullets {
    None,
    Layout,
    Char(char),
    Number,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Colour {
    Scheme(&'static str),
    Rgb(String),
}

/// The formatting an operation asks for; each property optional.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Fmt {
    pub bullets: Option<Bullets>,
    pub level: Option<u32>,
    /// `l`, `ctr`, `r`, `just`.
    pub align: Option<&'static str>,
    /// Line spacing in 1000ths of a percent (`a:spcPct`), 50% to 500%.
    pub line: Option<i64>,
    /// Space before and after in 100ths of a point (`a:spcPts`).
    pub before: Option<i64>,
    pub after: Option<i64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    /// Hundredths of a point.
    pub size: Option<i64>,
    pub color: Option<Colour>,
    /// A link put on the runs (`format_text`'s `link` only).
    pub link: Option<LinkSet>,
}

/// A link for runs: the relationship id to link to (None takes the run's
/// link off), the `a:hlinkClick` element for it as written where it goes
/// (`at_run`, with the prefixes in scope there), and what it is in words.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinkSet {
    pub rid: Option<String>,
    pub el: Option<String>,
    pub words: String,
}

/// `f` with its link element written for the run-like element `at` (a run,
/// a field, a line break): DrawingML's prefix and the relationships' as
/// they are in scope there, the latter declared inline when it is not.
fn at_run(f: &Fmt, at: Node) -> Fmt {
    let mut f = f.clone();
    if let Some(l) = f.link.as_mut() {
        l.el = l.rid.as_deref().map(|rid| crate::edit::hlink_el(at, rid));
    }
    f
}

/// The property names an operation's object may carry, for refusals.
pub(crate) const PROPS: &str = "bullets, level, align, bold, italic, underline, size, color, line_spacing, space_before, space_after";

impl Fmt {
    pub fn is_empty(&self) -> bool {
        *self == Fmt::default()
    }

    /// Anything for the paragraph's `a:pPr`.
    fn has_para(&self) -> bool {
        self.bullets.is_some()
            || self.level.is_some()
            || self.align.is_some()
            || self.line.is_some()
            || self.before.is_some()
            || self.after.is_some()
    }

    /// Anything for its runs.
    fn has_char(&self) -> bool {
        self.bold.is_some()
            || self.italic.is_some()
            || self.underline.is_some()
            || self.size.is_some()
            || self.color.is_some()
            || self.link.is_some()
    }

    /// Only the character properties.
    fn chars_only(&self) -> Fmt {
        Fmt {
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            size: self.size,
            color: self.color.clone(),
            link: self.link.clone(),
            ..Fmt::default()
        }
    }

    /// Each property this one leaves out taken from `d` (shape-wide
    /// defaults under a paragraph's own).
    pub fn or(&self, d: &Fmt) -> Fmt {
        Fmt {
            bullets: self.bullets.clone().or_else(|| d.bullets.clone()),
            level: self.level.or(d.level),
            align: self.align.or(d.align),
            line: self.line.or(d.line),
            before: self.before.or(d.before),
            after: self.after.or(d.after),
            bold: self.bold.or(d.bold),
            italic: self.italic.or(d.italic),
            underline: self.underline.or(d.underline),
            size: self.size.or(d.size),
            color: self.color.clone().or_else(|| d.color.clone()),
            link: self.link.clone().or_else(|| d.link.clone()),
        }
    }

    /// The properties in an operation's (or a paragraph's) object; `key`
    /// names it in refusals.
    pub fn of(a: &Value, key: &str) -> Result<Fmt, Fail> {
        let bad = |what: &str| Fail::Bad(format!("{key}: {what}"));
        let flag = |k: &str| -> Result<Option<bool>, Fail> {
            match &a[k] {
                Value::Null => Ok(None),
                Value::Bool(b) => Ok(Some(*b)),
                _ => Err(bad(&format!("{k}: true or false"))),
            }
        };
        let num = |k: &str| -> Result<Option<f64>, Fail> {
            match &a[k] {
                Value::Null => Ok(None),
                v => v
                    .as_f64()
                    .filter(|f| f.is_finite())
                    .map(Some)
                    .ok_or_else(|| bad(&format!("{k}: give a number"))),
            }
        };
        let bullets = match &a["bullets"] {
            Value::Null => None,
            Value::String(s) => Some(bullets_arg(s).ok_or_else(|| {
                bad("bullets: \"none\", \"layout\" (the layout's own), \"number\", or one character such as \"•\" or \"–\"")
            })?),
            _ => {
                return Err(bad(
                    "bullets: \"none\", \"layout\", \"number\", or one character such as \"•\"",
                ))
            }
        };
        let level = match &a["level"] {
            Value::Null => None,
            v => Some(
                v.as_u64()
                    .filter(|l| *l <= 8)
                    .ok_or_else(|| bad("level: 0 (the first level) to 8"))? as u32,
            ),
        };
        let align = match &a["align"] {
            Value::Null => None,
            Value::String(s) => Some(match s.trim().to_ascii_lowercase().as_str() {
                "left" => "l",
                "center" | "centre" => "ctr",
                "right" => "r",
                "justify" | "justified" => "just",
                _ => return Err(bad("align: left, center, right or justify")),
            }),
            _ => return Err(bad("align: left, center, right or justify")),
        };
        let size = match num("size")? {
            None => None,
            Some(s) if (1.0..=400.0).contains(&s) && (s * 2.0).fract() == 0.0 => {
                Some((s * 100.0).round() as i64)
            }
            Some(_) => return Err(bad("size: points, 1 to 400 (halves allowed, like 10.5)")),
        };
        let line = match num("line_spacing")? {
            None => None,
            Some(m) if (0.5..=5.0).contains(&m) => Some((m * 100_000.0).round() as i64),
            Some(_) => {
                return Err(bad(
                    "line_spacing: a multiple of single spacing, 0.5 to 5 (1.5 for one and a half lines)",
                ))
            }
        };
        let pts = |k: &str| -> Result<Option<i64>, Fail> {
            match num(k)? {
                None => Ok(None),
                Some(p) if (0.0..=400.0).contains(&p) => Ok(Some((p * 100.0).round() as i64)),
                Some(_) => Err(bad(&format!("{k}: points, 0 to 400"))),
            }
        };
        let color = match &a["color"] {
            Value::Null => None,
            Value::String(c) => Some(colour_arg(c).ok_or_else(|| {
                bad("color: a theme colour (text1, text2, background1, background2, accent1 to accent6, dark1, dark2, light1, light2, hyperlink) or six hex digits (\"1F4E79\")")
            })?),
            _ => return Err(bad("color: a theme colour name or six hex digits")),
        };
        Ok(Fmt {
            bullets,
            level,
            align,
            line,
            before: pts("space_before")?,
            after: pts("space_after")?,
            bold: flag("bold")?,
            italic: flag("italic")?,
            underline: flag("underline")?,
            size,
            color,
            link: None,
        })
    }

    /// What it sets, in words: `bullet •, bold, 24 pt`.
    pub fn words(&self) -> String {
        let mut w: Vec<String> = Vec::new();
        match &self.bullets {
            Some(Bullets::None) => w.push("no bullet".into()),
            Some(Bullets::Layout) => w.push("the layout's bullets".into()),
            Some(Bullets::Char(c)) => w.push(format!("bullet {c}")),
            Some(Bullets::Number) => w.push("numbered".into()),
            None => {}
        }
        if let Some(l) = self.level {
            w.push(format!("level {l}"));
        }
        if let Some(a) = self.align {
            w.push(
                match a {
                    "ctr" => "center",
                    "r" => "right",
                    "just" => "justify",
                    _ => "left",
                }
                .into(),
            );
        }
        for (name, v) in [
            ("bold", self.bold),
            ("italic", self.italic),
            ("underline", self.underline),
        ] {
            match v {
                Some(true) => w.push(name.into()),
                Some(false) => w.push(format!("not {name}")),
                None => {}
            }
        }
        if let Some(s) = self.size {
            w.push(format!("{} pt", s as f64 / 100.0));
        }
        match &self.color {
            Some(Colour::Scheme(n)) => w.push((*n).into()),
            Some(Colour::Rgb(h)) => w.push(format!("#{h}")),
            None => {}
        }
        if let Some(l) = self.line {
            w.push(format!("line spacing {}", l as f64 / 100_000.0));
        }
        if let Some(b) = self.before {
            w.push(format!("{} pt before", b as f64 / 100.0));
        }
        if let Some(b) = self.after {
            w.push(format!("{} pt after", b as f64 / 100.0));
        }
        if let Some(l) = &self.link {
            w.push(l.words.clone());
        }
        w.join(", ")
    }
}

fn bullets_arg(s: &str) -> Option<Bullets> {
    match s.trim().to_ascii_lowercase().as_str() {
        "none" => return Some(Bullets::None),
        "layout" => return Some(Bullets::Layout),
        "number" | "numbered" | "numbers" => return Some(Bullets::Number),
        _ => {}
    }
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) if bullet_char_ok(c) => Some(Bullets::Char(c)),
        _ => None,
    }
}

/// A character a bullet may be: not white space, not a control character
/// (which covers every character XML 1.0 forbids below U+0020; a lone
/// surrogate cannot be a Rust `char`), and not a Unicode noncharacter
/// (U+FDD0 to U+FDEF and every code point ending in FFFE or FFFF, U+FFFE
/// and U+FFFF among them, which XML 1.0 forbids too).
fn bullet_char_ok(c: char) -> bool {
    let u = u32::from(c);
    let nonchar = (0xFDD0..=0xFDEF).contains(&u) || u & 0xFFFE == 0xFFFE;
    !c.is_control() && !c.is_whitespace() && !nonchar
}

pub(crate) fn colour_arg(c: &str) -> Option<Colour> {
    let k = c.trim().to_ascii_lowercase().replace([' ', '_', '-'], "");
    if let Some((_, v)) = THEME_COLOURS
        .iter()
        .find(|(n, v)| *n == k || v.to_ascii_lowercase() == k)
    {
        return Some(Colour::Scheme(v));
    }
    let h = c.trim().strip_prefix('#').unwrap_or(c.trim());
    (h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| Colour::Rgb(h.to_ascii_uppercase()))
}

/// A `paras` argument: a number, `"2-4"`, or a list of either (1-based);
/// None: every paragraph.
pub(crate) fn paras_pick(a: &Value, count: usize, me: &str) -> Result<Vec<usize>, Fail> {
    let mut nums: Vec<usize> = Vec::new();
    match &a["paras"] {
        Value::Null => return Ok((0..count).collect()),
        Value::Array(list) => {
            if list.is_empty() || list.len() > PARAS_ARG_MAX {
                return Err(paras_bad());
            }
            for v in list {
                paras_one(v, &mut nums)?;
            }
        }
        v => paras_one(v, &mut nums)?,
    }
    nums.sort_unstable();
    nums.dedup();
    if let Some(n) = nums.iter().find(|n| **n > count) {
        return Err(Fail::Gone(format!(
            "{me} has {count} paragraph{}, no ¶{n}",
            if count == 1 { "" } else { "s" }
        )));
    }
    Ok(nums.into_iter().map(|n| n - 1).collect())
}

fn paras_bad() -> Fail {
    Fail::Bad("paras: a paragraph number (from 1), a range \"2-4\", or a list of them".into())
}

/// One entry of `paras` (1-based numbers added to `out`).
fn paras_one(v: &Value, out: &mut Vec<usize>) -> Result<(), Fail> {
    let (lo, hi) = match v.as_u64() {
        Some(n) => (n, n),
        None => {
            let s = v.as_str().ok_or_else(paras_bad)?.trim();
            let (lo, hi) = s.split_once('-').unwrap_or((s, s));
            let num = |t: &str| {
                t.trim()
                    .trim_start_matches('¶')
                    .parse::<u64>()
                    .map_err(|_| paras_bad())
            };
            (num(lo)?, num(hi)?)
        }
    };
    // Past the most paragraphs a text edited here has: the same refusal on
    // every target (a 32-bit one can't hold some of these numbers).
    let max = super::text::PARA_NUM_MAX;
    let num = |n: u64| {
        usize::try_from(n)
            .ok()
            .filter(|n| *n <= max)
            .ok_or_else(|| Fail::Bad(format!("paras: ¶{n} is past any paragraph (at most {max})")))
    };
    let (lo, hi) = (num(lo)?, num(hi)?);
    if lo == 0 || hi < lo || hi - lo >= PARAS_ARG_MAX || out.len() + (hi - lo) >= PARAS_ARG_MAX {
        return Err(paras_bad());
    }
    out.extend(lo..=hi);
    Ok(())
}

// ---- editing one element ----

/// An attribute change: Some(value) sets it, None removes it.
type AttrEdit<'s> = (&'s str, Option<String>);

/// The splices that edit element `n` in place: attributes set or dropped
/// (a new one at its schema place), children named in `drop` removed, the
/// new children `add` (`(name, xml)`) put at their schema place. A
/// self-closing element is opened when it gets children.
pub(super) fn edit_el(
    xml: &str,
    n: Node,
    attr_order: &[&str],
    attrs: &[AttrEdit],
    kid_order: &[&str],
    drop: &[&str],
    mut add: Vec<(&str, String)>,
) -> Vec<Splice> {
    let mut out = Vec::new();
    let tag = start_tag(xml, n);
    let closed = xml.get(tag.clone()).is_some_and(|t| t.ends_with("/>"));
    let tag_end = if closed { tag.end - 2 } else { tag.end - 1 };
    let rank = |order: &[&str], name: &str| order.iter().position(|o| *o == name);
    for (name, v) in attrs {
        match (v, attr_span(xml, n, name)) {
            (Some(v), Some(span)) => out.push(Splice::new(span, esc_attr(v))),
            (Some(v), None) => {
                // Before the first attribute that follows it in the schema.
                let mine = rank(attr_order, name).unwrap_or(usize::MAX);
                let at = n
                    .attributes()
                    .filter(|at| at.namespace().is_none())
                    .filter(|at| rank(attr_order, at.name()).is_some_and(|r| r > mine))
                    .filter_map(|at| {
                        let span = attr_span(xml, n, at.name())?;
                        let from = xml[..span.start].rfind(at.name())?;
                        // The space before the name.
                        Some(from.saturating_sub(1))
                    })
                    .min()
                    .filter(|at| {
                        *at > tag.start
                            && xml.as_bytes().get(*at).is_some_and(u8::is_ascii_whitespace)
                    })
                    .unwrap_or(tag_end);
                out.push(Splice::insert(at, format!(" {name}=\"{}\"", esc_attr(v))));
            }
            (None, Some(_)) => out.extend(crate::edit::drop_attr(xml, n, name)),
            (None, None) => {}
        }
    }
    let kids: Vec<Node> = n.children().filter(|c| c.is_element()).collect();
    for k in &kids {
        if drop.contains(&k.tag_name().name()) {
            out.push(Splice::new(k.range(), ""));
        }
    }
    if add.is_empty() {
        return out;
    }
    add.sort_by_key(|(name, _)| rank(kid_order, name).unwrap_or(usize::MAX));
    if closed {
        let name = &xml[tag.start + 1..]
            .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .next()
            .unwrap_or("")
            .to_string();
        let body: String = add.iter().map(|(_, x)| x.as_str()).collect();
        out.push(Splice::new(tag_end..tag.end, format!(">{body}</{name}>")));
        return out;
    }
    for (name, x) in add {
        let mine = rank(kid_order, name).unwrap_or(usize::MAX);
        let at = kids
            .iter()
            .filter(|k| !drop.contains(&k.tag_name().name()))
            .find(|k| rank(kid_order, k.tag_name().name()).is_none_or(|r| r > mine))
            .map(|k| k.range().start)
            .or_else(|| content_end(xml, n))
            .unwrap_or(tag.end);
        out.push(Splice::insert(at, x));
    }
    out
}

// ---- paragraphs ----

/// What a paragraph's bullet decision needs from the model: its first
/// line's indent as resolved (negative hangs).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Resolved {
    pub indent: i64,
}

fn num_attr(n: Node, k: &str) -> Option<i64> {
    n.attribute(k)?.trim().parse().ok()
}

/// The splices that set `f`'s paragraph properties on paragraph `p`.
fn ppr_splices(xml: &str, p: Node, a: &str, f: &Fmt, res: Resolved) -> Result<Vec<Splice>, Fail> {
    let ppr = kid(p, NS_A, "pPr");
    let level = f
        .level
        .or_else(|| ppr.and_then(|x| num_attr(x, "lvl")).map(|l| l as u32))
        .unwrap_or(0);
    let mut attrs: Vec<AttrEdit> = Vec::new();
    let mut drop: Vec<&str> = Vec::new();
    let mut add: Vec<(&str, String)> = Vec::new();
    if let Some(l) = f.level {
        let had = ppr.and_then(|x| x.attribute("lvl"));
        if l > 0 {
            attrs.push(("lvl", Some(l.to_string())));
        } else if had.is_some_and(|h| h != "0") {
            attrs.push(("lvl", None));
        }
    }
    if let Some(al) = f.align {
        attrs.push(("algn", Some(al.to_string())));
    }
    let own_mar = ppr.and_then(|x| num_attr(x, "marL"));
    let own_ind = ppr.and_then(|x| num_attr(x, "indent"));
    let has_own =
        ppr.is_some_and(|x| x.attribute("marL").is_some() || x.attribute("indent").is_some());
    // An indent the bullet buttons wrote (off: 0/0; on: a hang), which a
    // change of bullets may replace; any other is the person's.
    let toggled = |m: Option<i64>, i: Option<i64>| {
        let lv = i64::from(level);
        matches!((m, i), (Some(0) | None, Some(0) | None))
            || (m == Some(CHAR_HANG + lv * LEVEL_STEP) && i == Some(-CHAR_HANG))
            || (m == Some(NUMBER_HANG + lv * LEVEL_STEP) && i == Some(-NUMBER_HANG))
    };
    let hang = |h: i64, attrs: &mut Vec<AttrEdit>| {
        // A paragraph that already hangs (its own indent or its layout's)
        // keeps its indent.
        let hangs = match own_ind {
            Some(i) => i < 0 && !toggled(own_mar, own_ind),
            None => res.indent < 0,
        };
        if !hangs && (!has_own || toggled(own_mar, own_ind)) {
            attrs.push((
                "marL",
                Some((h + i64::from(level) * LEVEL_STEP).to_string()),
            ));
            attrs.push(("indent", Some((-h).to_string())));
        }
    };
    match &f.bullets {
        None => {}
        Some(Bullets::None) => {
            drop.extend(BULLET_KINDS);
            drop.extend(BULLET_LOOK);
            add.push(("buNone", format!("<{a}buNone/>")));
            // Text that hung from a bullet starts at the margin again, as
            // PowerPoint's Bullets button leaves it.
            let hangs = own_ind.map_or(res.indent < 0, |i| i < 0);
            if hangs && (!has_own || toggled(own_mar, own_ind) || own_ind.is_some_and(|i| i < 0)) {
                attrs.push(("marL", Some("0".into())));
                attrs.push(("indent", Some("0".into())));
            }
        }
        Some(Bullets::Layout) => {
            drop.extend(BULLET_KINDS);
            drop.extend(BULLET_LOOK);
            if has_own && toggled(own_mar, own_ind) {
                attrs.push(("marL", None));
                attrs.push(("indent", None));
            }
        }
        Some(Bullets::Char(c)) => {
            drop.extend(BULLET_KINDS);
            drop.extend(["buFontTx", "buFont"]);
            add.push(("buFont", format!("<{a}buFont typeface=\"Arial\"/>")));
            add.push((
                "buChar",
                format!("<{a}buChar char=\"{}\"/>", esc_attr(&c.to_string())),
            ));
            hang(CHAR_HANG, &mut attrs);
        }
        Some(Bullets::Number) => {
            drop.extend(BULLET_KINDS);
            drop.extend(["buFontTx", "buFont"]);
            add.push(("buFont", format!("<{a}buFont typeface=\"+mj-lt\"/>")));
            add.push((
                "buAutoNum",
                format!("<{a}buAutoNum type=\"arabicPeriod\"/>"),
            ));
            hang(NUMBER_HANG, &mut attrs);
        }
    }
    // A level change moves a hang the bullets wrote with it.
    if f.level.is_some() && f.bullets.is_none() && has_own {
        let old_lv = ppr.and_then(|x| num_attr(x, "lvl")).unwrap_or(0);
        for h in [CHAR_HANG, NUMBER_HANG] {
            if own_mar == Some(h + old_lv * LEVEL_STEP) && own_ind == Some(-h) {
                attrs.push((
                    "marL",
                    Some((h + i64::from(level) * LEVEL_STEP).to_string()),
                ));
            }
        }
    }
    for (name, v, unit) in [
        ("lnSpc", f.line, "spcPct"),
        ("spcBef", f.before, "spcPts"),
        ("spcAft", f.after, "spcPts"),
    ] {
        if let Some(v) = v {
            drop.push(name);
            add.push((
                name,
                format!("<{a}{name}><{a}{unit} val=\"{v}\"/></{a}{name}>"),
            ));
        }
    }
    // Attributes in schema order, so new ones land where PowerPoint puts them.
    attrs.sort_by_key(|(n, _)| PPR_ATTRS.iter().position(|o| o == n));
    attrs.dedup_by(|x, y| x.0 == y.0);
    match ppr {
        Some(n) => {
            // One splice for the element: one left with nothing in it is
            // written as PowerPoint writes an empty one.
            let sp = edit_el(xml, n, PPR_ATTRS, &attrs, PPR_KIDS, &drop, add);
            // A failed splice is never dropped: the line would say
            // "formatted" for a paragraph left as it was.
            let t = edited(xml, n.range(), sp).map_err(|e| {
                Fail::Bad(format!(
                    "a paragraph's properties could not be changed ({e}): format it in PowerPoint"
                ))
            })?;
            Ok(if t == format!("<{a}pPr></{a}pPr>") {
                vec![Splice::new(n.range(), format!("<{a}pPr/>"))]
            } else {
                vec![Splice::new(n.range(), t)]
            })
        }
        None => {
            if attrs.iter().all(|(_, v)| v.is_none()) && add.is_empty() {
                return Ok(Vec::new());
            }
            let mut s = format!("<{a}pPr");
            for (k, v) in &attrs {
                if let Some(v) = v {
                    s.push_str(&format!(" {k}=\"{}\"", esc_attr(v)));
                }
            }
            add.sort_by_key(|(name, _)| PPR_KIDS.iter().position(|o| o == name));
            if add.is_empty() {
                s.push_str("/>");
            } else {
                s.push('>');
                for (_, x) in &add {
                    s.push_str(x);
                }
                s.push_str(&format!("</{a}pPr>"));
            }
            Ok(vec![Splice::insert(start_tag(xml, p).end, s)])
        }
    }
}

/// The new run properties' attribute edits and colour child.
fn rpr_parts(a: &str, f: &Fmt) -> (Vec<AttrEdit<'static>>, Vec<(&'static str, String)>) {
    let mut attrs: Vec<AttrEdit> = Vec::new();
    if let Some(s) = f.size {
        attrs.push(("sz", Some(s.to_string())));
    }
    if let Some(b) = f.bold {
        attrs.push(("b", Some(if b { "1" } else { "0" }.into())));
    }
    if let Some(b) = f.italic {
        attrs.push(("i", Some(if b { "1" } else { "0" }.into())));
    }
    if let Some(b) = f.underline {
        attrs.push(("u", Some(if b { "sng" } else { "none" }.into())));
    }
    let mut add = Vec::new();
    if let Some(c) = &f.color {
        let el = match c {
            Colour::Scheme(v) => format!("<{a}schemeClr val=\"{v}\"/>"),
            Colour::Rgb(h) => format!("<{a}srgbClr val=\"{h}\"/>"),
        };
        add.push(("solidFill", format!("<{a}solidFill>{el}</{a}solidFill>")));
    }
    if let Some(el) = f.link.as_ref().and_then(|l| l.el.clone()) {
        add.push(("hlinkClick", el));
    }
    (attrs, add)
}

/// Splices that set `f`'s character properties on an existing run
/// properties element.
fn rpr_edit(xml: &str, rpr: Node, a: &str, f: &Fmt) -> Vec<Splice> {
    let (attrs, add) = rpr_parts(a, f);
    let mut drop: Vec<&str> = Vec::new();
    if f.color.is_some() {
        drop.extend(FILLS);
    }
    if let Some(l) = &f.link {
        drop.push("hlinkClick");
        if l.rid.is_none() {
            drop.push("hlinkMouseOver");
        }
    }
    edit_el(xml, rpr, RPR_ATTRS, &attrs, RPR_KIDS, &drop, add)
}

/// A new run properties element (`rPr` or `endParaRPr`) with `f`'s.
fn rpr_new(a: &str, el: &str, f: &Fmt) -> String {
    let (attrs, add) = rpr_parts(a, f);
    let mut s = format!("<{a}{el}");
    for (k, v) in &attrs {
        if let Some(v) = v {
            s.push_str(&format!(" {k}=\"{v}\""));
        }
    }
    if add.is_empty() {
        s.push_str("/>");
    } else {
        s.push('>');
        for (_, x) in &add {
            s.push_str(x);
        }
        s.push_str(&format!("</{a}{el}>"));
    }
    s
}

/// An element's text with splices made inside it (offsets in `xml`).
fn edited(xml: &str, r: Range<usize>, splices: Vec<Splice>) -> Result<String, String> {
    let local: Vec<Splice> = splices
        .into_iter()
        .map(|s| Splice::new(s.at.start - r.start..s.at.end - r.start, s.with))
        .collect();
    splice(xml.get(r).unwrap_or(""), local)
}

/// The character properties set on a run-like element (`a:r`, `a:fld`):
/// its `a:rPr` edited, or one made first in it.
fn run_splices(xml: &str, r: Node, a: &str, f: &Fmt) -> Vec<Splice> {
    let f = &at_run(f, r);
    match kid(r, NS_A, "rPr") {
        Some(rpr) => rpr_tidy(xml, rpr, a, f),
        None => vec![Splice::insert(start_tag(xml, r).end, rpr_new(a, "rPr", f))],
    }
}

/// `rpr_edit` as one splice, an element left with nothing in it written
/// self-closing as PowerPoint writes one (`<a:rPr sz="2800"/>`, not
/// `<a:rPr sz="2800"></a:rPr>`, after its only link is taken off).
fn rpr_tidy(xml: &str, rpr: Node, a: &str, f: &Fmt) -> Vec<Splice> {
    let sp = rpr_edit(xml, rpr, a, f);
    if sp.is_empty() {
        return sp;
    }
    let Ok(t) = edited(xml, rpr.range(), sp.clone()) else {
        return sp;
    };
    let close = format!("></{a}rPr>");
    match t.strip_suffix(&close) {
        Some(head) if !head.contains('>') => vec![Splice::new(rpr.range(), format!("{head}/>"))],
        _ => vec![Splice::new(rpr.range(), t)],
    }
}

/// A line break's link, set or taken off with its paragraph's: PowerPoint
/// keeps a link on `a:br`'s run properties (a3l-br, 2026-11-29), and the
/// reader joins a link across a break only when the break carries it.
fn br_splices(xml: &str, br: Node, a: &str, f: &Fmt) -> Vec<Splice> {
    let lf = at_run(
        &Fmt {
            link: f.link.clone(),
            ..Fmt::default()
        },
        br,
    );
    match kid(br, NS_A, "rPr") {
        Some(rpr) => rpr_tidy(xml, rpr, a, &lf),
        // Nothing to take off; a link needs run properties to sit in.
        None if lf.link.as_ref().is_some_and(|l| l.el.is_some()) => {
            let tag = start_tag(xml, br);
            let rpr = rpr_new(a, "rPr", &lf);
            if xml.get(tag.clone()).is_some_and(|t| t.ends_with("/>")) {
                let head = &xml[tag.start..tag.end - 2];
                vec![Splice::new(
                    tag,
                    format!("{}>{rpr}</{a}br>", head.trim_end()),
                )]
            } else {
                vec![Splice::insert(tag.end, rpr)]
            }
        }
        None => Vec::new(),
    }
}

/// One text segment of a paragraph: a run, a field, a line break.
struct Seg<'a, 'i> {
    node: Node<'a, 'i>,
    /// Characters, from the paragraph's start.
    from: usize,
    text: String,
}

fn segs<'a, 'i>(p: Node<'a, 'i>) -> Vec<Seg<'a, 'i>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    for c in p.children().filter(|c| c.is_element()) {
        let text = match c.tag_name().name() {
            "r" | "fld" => kid(c, NS_A, "t")
                .and_then(|t| t.text())
                .unwrap_or("")
                .to_string(),
            "br" => "\n".to_string(),
            _ => continue,
        };
        let n = text.chars().count();
        out.push(Seg {
            node: c,
            from: at,
            text,
        });
        at += n;
    }
    out
}

/// The link elements on the runs of paragraph `p` that `text` covers (its
/// first occurrence; all of them without it): their `a:hlinkClick`, and
/// with `hover_too` their `a:hlinkMouseOver`.
fn links_on<'a, 'i>(p: Node<'a, 'i>, text: Option<&str>, hover_too: bool) -> Vec<Node<'a, 'i>> {
    let all = segs(p);
    let range = match text {
        None => None,
        Some(w) => {
            let t: String = all.iter().map(|s| s.text.as_str()).collect();
            let Some(b) = t.find(w) else {
                return Vec::new();
            };
            let lo = t[..b].chars().count();
            Some((lo, lo + w.chars().count()))
        }
    };
    all.iter()
        .filter(|s| {
            let n = s.text.chars().count();
            range.is_none_or(|(lo, hi)| n > 0 && s.from < hi && s.from + n > lo)
        })
        .filter_map(|s| kid(s.node, NS_A, "rPr"))
        .flat_map(|r| {
            r.children().filter(move |c| {
                c.has_tag_name((NS_A, "hlinkClick"))
                    || (hover_too && c.has_tag_name((NS_A, "hlinkMouseOver")))
            })
        })
        .collect()
}

/// A paragraph's text as the reader joins it.
pub(crate) fn para_text(p: Node) -> String {
    segs(p).into_iter().map(|s| s.text).collect()
}

/// The splices that put `f`'s character properties on the first `want`
/// in paragraph `p` only: runs split at its ends.
fn substring_splices(
    xml: &str,
    p: Node,
    a: &str,
    f: &Fmt,
    want: &str,
    where_: &str,
) -> Result<Vec<Splice>, Fail> {
    let all = segs(p);
    let text: String = all.iter().map(|s| s.text.as_str()).collect();
    let Some(byte) = text.find(want) else {
        return Err(Fail::Gone(format!(
            "{where_} holds {}, which has no {}",
            timing::label(&crate::read::excerpt(&text, crate::edit::QUOTE_MAX)),
            timing::label(want)
        )));
    };
    let lo = text[..byte].chars().count();
    let hi = lo + want.chars().count();
    let mut out = Vec::new();
    for s in &all {
        let n = s.text.chars().count();
        let (a0, a1) = (s.from, s.from + n);
        if a1 <= lo || a0 >= hi || n == 0 {
            continue;
        }
        match s.node.tag_name().name() {
            "br" => {
                return Err(Fail::Bad(format!(
                    "{where_}: {} runs over a line break; format each line's part on its own",
                    timing::label(want)
                )))
            }
            "fld" if a0 < lo || a1 > hi => {
                return Err(Fail::Bad(format!(
                    "{where_}: {} covers part of a field ({}); give text that holds the whole field or none of it",
                    timing::label(want),
                    timing::label(s.node.attribute("type").unwrap_or("field"))
                )))
            }
            "fld" => out.extend(run_splices(xml, s.node, a, f)),
            _ if a0 >= lo && a1 <= hi => out.extend(run_splices(xml, s.node, a, f)),
            _ => {
                // Split: before, inside, after; each with the run's own
                // properties, the inside one changed.
                let chars: Vec<char> = s.text.chars().collect();
                let cut = |x: usize, y: usize| -> String { chars[x..y].iter().collect() };
                let (i0, i1) = (lo.max(a0) - a0, hi.min(a1) - a0);
                let old_rpr = kid(s.node, NS_A, "rPr");
                let rpr_old = old_rpr
                    .and_then(|r| xml.get(r.range()))
                    .unwrap_or("")
                    .to_string();
                let f = &at_run(f, s.node);
                let rpr_mid = match old_rpr {
                    Some(r) => edited(xml, r.range(), rpr_edit(xml, r, a, f))?,
                    None => rpr_new(a, "rPr", f),
                };
                let t_open = kid(s.node, NS_A, "t")
                    .and_then(|t| xml.get(start_tag(xml, t)))
                    .filter(|t| !t.ends_with("/>"))
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("<{a}t>"));
                let run = |rpr: &str, t: &str| {
                    format!("<{a}r>{rpr}{t_open}{}</{a}t></{a}r>", esc(t))
                };
                let mut s2 = String::new();
                if i0 > 0 {
                    s2.push_str(&run(&rpr_old, &cut(0, i0)));
                }
                s2.push_str(&run(&rpr_mid, &cut(i0, i1)));
                if i1 < n {
                    s2.push_str(&run(&rpr_old, &cut(i1, n)));
                }
                out.push(Splice::new(s.node.range(), s2));
            }
        }
    }
    Ok(out)
}

/// The splices for one paragraph: its properties, its runs' (or the part
/// `text` names), its `a:endParaRPr`.
fn para_splices(
    xml: &str,
    p: Node,
    f: &Fmt,
    res: Resolved,
    text: Option<&str>,
    where_: &str,
) -> Result<Vec<Splice>, Fail> {
    let a = prefix(p, NS_A);
    let tag = start_tag(xml, p);
    // A paragraph's end mark takes the look, never a new link (it has no
    // words to click); one it has is taken off with the runs'.
    let end_f = Fmt {
        link: f.link.clone().filter(|l| l.rid.is_none()),
        ..f.chars_only()
    };
    if xml.get(tag.clone()).is_some_and(|t| t.ends_with("/>")) {
        // `<a:p/>`: written open, with what it gets.
        if let Some(w) = text {
            return Err(Fail::Gone(format!(
                "{where_} is empty: there is no {} in it",
                timing::label(w)
            )));
        }
        let mut s = format!("<{a}p>");
        if f.has_para() {
            // Made from the open form, then cut back to its content.
            let open = match a.strip_suffix(':') {
                Some(pre) => format!("<{a}p xmlns:{pre}=\"{NS_A}\"></{a}p>"),
                None => format!("<p xmlns=\"{NS_A}\"></p>"),
            };
            let doc = Document::parse(&open).map_err(|e| Fail::Bad(e.to_string()))?;
            let np = doc.root_element();
            let sp = ppr_splices(&open, np, &a, f, res)?;
            let made = splice(&open, sp)?;
            let inner_from = made.find('>').map_or(0, |i| i + 1);
            let inner_to = made.rfind("</").unwrap_or(made.len());
            s.push_str(made.get(inner_from..inner_to).unwrap_or(""));
        }
        if end_f.has_char() && end_f.link.is_none() {
            s.push_str(&rpr_new(&a, "endParaRPr", &end_f));
        }
        s.push_str(&format!("</{a}p>"));
        return Ok(vec![Splice::new(p.range(), s)]);
    }
    let mut out = Vec::new();
    if f.has_para() {
        out.extend(ppr_splices(xml, p, &a, f, res)?);
    }
    if f.has_char() {
        let cf = f.chars_only();
        match text {
            Some(w) => out.extend(substring_splices(xml, p, &a, &cf, w, where_)?),
            None => {
                for r in p
                    .children()
                    .filter(|c| c.has_tag_name((NS_A, "r")) || c.has_tag_name((NS_A, "fld")))
                {
                    out.extend(run_splices(xml, r, &a, &cf));
                }
                if cf.link.is_some() {
                    for br in kids(p, NS_A, "br") {
                        out.extend(br_splices(xml, br, &a, &cf));
                    }
                }
                match kid(p, NS_A, "endParaRPr") {
                    Some(e) => out.extend(rpr_edit(xml, e, &a, &end_f)),
                    // An empty paragraph keeps its look in one.
                    None if segs(p).is_empty() && end_f.has_char() && end_f.link.is_none() => {
                        let at = kids(p, NS_A, "extLst")
                            .next()
                            .map(|x| x.range().start)
                            .or_else(|| content_end(xml, p))
                            .unwrap_or(tag.end);
                        out.push(Splice::insert(at, rpr_new(&a, "endParaRPr", &end_f)));
                    }
                    None => {}
                }
            }
        }
    } else if let Some(w) = text {
        // The paragraph must still hold it, as asked.
        if !para_text(p).contains(w) {
            return Err(Fail::Gone(format!(
                "{where_} holds {}, which has no {}",
                timing::label(&crate::read::excerpt(&para_text(p), crate::edit::QUOTE_MAX)),
                timing::label(w)
            )));
        }
    }
    Ok(out)
}

// ---- where the text is ----

/// A shape's text body: its `p:txBody`, or a table cell's `a:txBody`.
fn body_of<'a, 'i>(
    doc: &'a Document<'i>,
    node: Node<'a, 'i>,
    s: &crate::edit::ShapeAt,
    cell: Option<(usize, usize)>,
    me: &str,
) -> Result<Node<'a, 'i>, Fail> {
    let kind = what(doc, s);
    let none_yet = || Fail::Bad(format!("{me}: it has no text yet: set_text first"));
    match (s.elem.as_str(), cell) {
        ("sp", None) => kid(node, NS_P, "txBody").ok_or_else(none_yet),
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
            kid(tc, NS_A, "txBody").ok_or_else(|| {
                Fail::Bad(format!(
                    "{me}: cell {r},{c} has no text yet: set_text it first"
                ))
            })
        }
        (_, Some(_)) => Err(Fail::Bad(format!(
            "{me} is {kind}, not a table: `cell` is for a table's cells"
        ))),
        ("graphicFrame", None) if kind == "a table" => Err(Fail::Bad(format!(
            "{me} is a table: give `cell`: [row, column] (from 1)"
        ))),
        ("graphicFrame", None) if kind == "a chart" => Err(Fail::Bad(format!(
            "{me} is a chart: its text's look comes from the chart; change it in PowerPoint"
        ))),
        ("grpSp", None) => Err(Fail::Bad(format!("{me} is a group: format a shape in it"))),
        _ => Err(Fail::Bad(format!(
            "{me} is {kind}: it holds no text this tool formats"
        ))),
    }
}

/// A `cell` argument: `[row, col]` from 1.
pub(crate) fn cell_arg(a: &Value) -> Result<Option<(usize, usize)>, Fail> {
    match &a["cell"] {
        Value::Null => Ok(None),
        Value::Array(rc) if rc.len() == 2 => {
            let n = |v: &Value| {
                v.as_u64()
                    .filter(|n| *n >= 1 && *n <= 10_000)
                    .map(|n| n as usize)
            };
            match (rc.first().and_then(n), rc.get(1).and_then(n)) {
                (Some(r), Some(c)) => Ok(Some((r, c))),
                _ => Err(Fail::Bad("cell: give [row, column], from 1".into())),
            }
        }
        _ => Err(Fail::Bad("cell: give [row, column], from 1".into())),
    }
}

/// Set formatting on paragraphs of a shape (or a table cell) as the slide
/// is now: `which` names them (0-based) with what each gets; `text` limits
/// the character properties to its first occurrence in each. The new XML
/// is stored. The paragraph count of the body.
pub(crate) fn apply(
    cx: &mut Cx,
    r: &ShapeRef,
    cell: Option<(usize, usize)>,
    which: &[(usize, Fmt)],
    text: Option<&str>,
) -> Result<usize, Fail> {
    let (at, xml) = cx.slide_xml(r.slide)?;
    let s = shape_at(&at.part, &xml, r)?;
    let me = super::who(r.slide, &s);
    // The model's indents, only when a bullet decision needs them.
    let needs_model = cell.is_none()
        && which.iter().any(|(_, f)| {
            matches!(
                f.bullets,
                Some(Bullets::Char(_) | Bullets::Number | Bullets::None)
            )
        });
    let indents: Vec<i64> = if needs_model {
        cx.slide_model(r.slide)
            .map_err(Fail::Bad)?
            .and_then(|sl| sl.shapes.iter().find(|m| m.id == s.id && m.name == s.name))
            .map(|m| m.paras.iter().map(|p| p.indent).collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let (new, count) = {
        let doc = parse(&at.part, &xml)?;
        let node = node_at(&doc, &s.range).ok_or_else(|| Fail::Bad("the shape moved".into()))?;
        let body = body_of(&doc, node, &s, cell, &me)?;
        let paras: Vec<Node> = kids(body, NS_A, "p").collect();
        if paras.is_empty() {
            return Err(Fail::Bad(format!(
                "{me}: it has no text yet: set_text first"
            )));
        }
        let mut sp = Vec::new();
        for (i, f) in which {
            let p = paras.get(*i).ok_or_else(|| {
                Fail::Gone(format!(
                    "{me} has {} paragraph{}, no ¶{}",
                    paras.len(),
                    if paras.len() == 1 { "" } else { "s" },
                    i + 1
                ))
            })?;
            let where_ = match cell {
                Some((rr, cc)) => format!("{me} cell {rr},{cc} ¶{}", i + 1),
                None => format!("{me} ¶{}", i + 1),
            };
            let res = Resolved {
                indent: indents.get(*i).copied().unwrap_or(0),
            };
            sp.extend(para_splices(&xml, *p, f, res, text, &where_)?);
        }
        (splice(&xml, sp)?, paras.len())
    };
    cx.pkg.set(&at.part, new.into_bytes()).map_err(Fail::Bad)?;
    Ok(count)
}

/// `¶1-3` / `¶2`: a run of paragraph numbers (0-based in).
fn span_words(from: usize, to: usize) -> String {
    if from == to {
        format!("¶{}", from + 1)
    } else {
        format!("¶{}-{}", from + 1, to + 1)
    }
}

/// What the paragraphs `picked` (0-based) look like now, in `deck_read`'s
/// words, neighbours that look alike together: `¶1-3 bullet • · 28 pt ·
/// tx1`. None when the model does not hold the shape's paragraphs.
pub(crate) fn now_words(cx: &mut Cx, r: &ShapeRef, picked: &[usize]) -> Option<String> {
    let sh = cx
        .slide_model(r.slide)
        .ok()??
        .shapes
        .iter()
        .find(|s| s.id == r.id)?;
    let mut groups: Vec<(usize, usize, String)> = Vec::new();
    for i in picked {
        let w = crate::read::para_words(sh.paras.get(*i)?);
        match groups.last_mut() {
            Some((_, to, last)) if *to + 1 == *i && *last == w => *to = *i,
            _ => groups.push((*i, *i, w)),
        }
    }
    let shown: Vec<String> = groups
        .iter()
        .take(6)
        .map(|(f, t, w)| format!("{} {w}", span_words(*f, *t)))
        .collect();
    let mut s = shown.join("; ");
    if groups.len() > 6 {
        s.push_str(&format!("; and {} more", groups.len() - 6));
    }
    Some(s)
}

/// The paragraph numbers picked, in words: `¶1-3, ¶5`.
fn picked_words(picked: &[usize]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < picked.len() && out.len() < 12 {
        let mut j = i;
        while j + 1 < picked.len() && picked[j + 1] == picked[j] + 1 {
            j += 1;
        }
        out.push(span_words(picked[i], picked[j]));
        i = j + 1;
    }
    if i < picked.len() {
        out.push("…".into());
    }
    out.join(", ")
}

/// Text a `text` argument may hold.
const FIND_MAX: usize = 1_000;

/// `format_text {shape, paras?, cell?, text?, …properties}`.
pub fn format_text(cx: &mut Cx, a: &Value) -> Result<crate::edit::Done, Fail> {
    let mut f = Fmt::of(a, "format_text")?;
    let want = match &a["link"] {
        Value::Null => None,
        v => Some(crate::edit::link::want(v).map_err(Fail::Bad)?),
    };
    if f.is_empty() && want.is_none() {
        return Err(Fail::Bad(format!(
            "format_text: give at least one of {PROPS}, link"
        )));
    }
    let cell = cell_arg(a)?;
    let text = match &a["text"] {
        Value::Null => None,
        Value::String(s) if !s.is_empty() && s.chars().count() <= FIND_MAX => Some(s.as_str()),
        _ => {
            return Err(Fail::Bad(format!(
                "text: the words to format inside each paragraph (1 to {FIND_MAX} characters)"
            )))
        }
    };
    if text.is_some() && !f.has_char() && want.is_none() {
        return Err(Fail::Bad(
            "text: picks words for bold, italic, underline, size, color or link; the other properties are the whole paragraph's"
                .into(),
        ));
    }
    let r = cx.shape_arg(a, "shape")?;
    // The paragraphs, which hold `text`, which hold words at all, and the
    // link element's prefixes.
    let (count, holds, worded, me, part, mut were) = {
        let (at, xml) = cx.slide_xml(r.slide)?;
        let s = shape_at(&at.part, &xml, &r)?;
        let me = super::who(r.slide, &s);
        let doc = parse(&at.part, &xml)?;
        let node = node_at(&doc, &s.range).ok_or_else(|| Fail::Bad("the shape moved".into()))?;
        let body = body_of(&doc, node, &s, cell, &me)?;
        let holds: Vec<bool> = match text {
            Some(w) => kids(body, NS_A, "p")
                .map(|p| para_text(p).contains(w))
                .collect(),
            None => Vec::new(),
        };
        let worded: Vec<bool> = kids(body, NS_A, "p")
            .map(|p| !para_text(p).trim().is_empty())
            .collect();
        let were = match want {
            Some(_) => crate::edit::rel_refs(&at.part, &xml)?,
            None => Default::default(),
        };
        (
            kids(body, NS_A, "p").count(),
            holds,
            worded,
            me,
            at.part.clone(),
            were,
        )
    };
    if count == 0 {
        return Err(Fail::Bad(format!(
            "{me}: it has no text yet: set_text first"
        )));
    }
    let mut picked = paras_pick(a, count, &me)?;
    // `text` without `paras`: the paragraphs that hold it. With `paras`,
    // every one named must (`para_splices` says which does not).
    if let (Some(w), Value::Null) = (text, &a["paras"]) {
        picked.retain(|i| holds.get(*i).copied().unwrap_or(false));
        if picked.is_empty() {
            let place = match cell {
                Some((rr, cc)) => format!("{me} cell {rr},{cc}"),
                None => me.clone(),
            };
            return Err(Fail::Gone(format!(
                "{place}: no paragraph holds {}: deck_read shows its text now",
                timing::label(w)
            )));
        }
    }
    if let Some(w) = &want {
        if *w != crate::edit::link::Want::None
            && !picked
                .iter()
                .any(|i| worded.get(*i).copied().unwrap_or(false))
        {
            return Err(Fail::Bad(format!(
                "{me} {}: no words to put a link on",
                picked_words(&picked)
            )));
        }
        let rid = match w {
            crate::edit::link::Want::To(t) => {
                let rid = crate::edit::hyperlink_rel(cx.pkg, &part, t).map_err(Fail::Bad)?;
                were.insert(rid.clone());
                Some(rid)
            }
            crate::edit::link::Want::None => None,
        };
        f.link = Some(LinkSet {
            rid,
            el: None,
            words: w.words(),
        });
    }
    // The links this takes off or replaces, named in the answer.
    let gone: Vec<String> = match f.link.as_ref() {
        None => Vec::new(),
        Some(l) => {
            let (at, xml) = cx.slide_xml(r.slide)?;
            let s = shape_at(&at.part, &xml, &r)?;
            let doc = parse(&at.part, &xml)?;
            let node =
                node_at(&doc, &s.range).ok_or_else(|| Fail::Bad("the shape moved".into()))?;
            let body = body_of(&doc, node, &s, cell, &me)?;
            let paras: Vec<Node> = kids(body, NS_A, "p").collect();
            picked
                .iter()
                .filter_map(|i| paras.get(*i))
                .flat_map(|p| links_on(*p, text, l.rid.is_none()))
                .filter(|k| {
                    !(l.rid.is_some()
                        && k.attribute((crate::edit::NS_R, "id")) == l.rid.as_deref()
                        && k.attribute("action").is_none_or(|x| x.trim().is_empty()))
                })
                .filter_map(|k| crate::edit::link_said(cx.pkg, &part, k))
                .collect()
        }
    };
    let which: Vec<(usize, Fmt)> = picked.iter().map(|i| (*i, f.clone())).collect();
    apply(cx, &r, cell, &which, text)?;
    if want.is_some() {
        // A link replaced or taken off leaves no relationship behind.
        crate::edit::drop_unused_links(cx.pkg, &part, &were).map_err(Fail::Bad)?;
    }
    let whose = match (cell, text) {
        (Some((rr, cc)), Some(w)) => format!(
            "{} in cell {rr},{cc} {}",
            timing::label(w),
            picked_words(&picked)
        ),
        (Some((rr, cc)), None) => format!("cell {rr},{cc} {}", picked_words(&picked)),
        (None, Some(w)) => format!("{} in {}", timing::label(w), picked_words(&picked)),
        (None, None) => picked_words(&picked),
    };
    let now = match cell {
        None => now_words(cx, &r, &picked),
        Some(_) => None,
    };
    let mut line = match now {
        Some(n) => format!("{me}: {whose} formatted ({}); now {n}", f.words()),
        None => format!("{me}: {whose} formatted: {}", f.words()),
    };
    if !gone.is_empty() {
        let said = crate::edit::links_said(&gone);
        match f.link.as_ref().and_then(|l| l.rid.as_ref()) {
            Some(_) => line.push_str(&format!("; it replaced: {said}")),
            None => line.push_str(&format!("; taken off: {said}")),
        }
    }
    Ok(crate::edit::Done::line(line))
}
