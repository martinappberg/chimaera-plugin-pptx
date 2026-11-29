//! An SVG as native PowerPoint shapes.
//!
//! `convert` turns one SVG into a single `<p:grpSp>` for a slide's shape
//! tree: freeforms (`custGeom`) with solid and gradient fills and lines,
//! live text boxes for `<text>`, and pictures for embedded images. Groups
//! and shapes are named after the SVG's own labels, titles and ids, so a
//! part can be found, recoloured and animated.
//!
//! It also says what it made, dropped and approximated (`Report`), in the
//! same three counters the measuring harness (`svg/measure.py`) reads from
//! the Python converter this replaces inside the plugin; `choose` is the
//! one rule that decides from that report between native shapes and
//! keeping the SVG as a picture. Native shapes are only for a figure the
//! converter drops nothing visible of.
//!
//! The parser is `usvg`, which resolves CSS, inheritance, units,
//! transforms, `use`, markers and paint servers; what usvg leaves out
//! without saying so is found by a pass over the source first (`prep`) and
//! counted. The work on hostile input is bounded: bytes, elements, nesting,
//! `use` expansion, objects made, and the points polygon booleans visit.

pub mod choose;
mod ctx;
mod emit;
mod geom;
mod metrics;
mod paint;
mod prep;
#[cfg(feature = "raster")]
pub mod raster;
mod text;

use std::collections::BTreeMap;

pub use choose::{choose, Choice, Mode, Prefer, SHAPE_CAP};

/// Where a figure goes on the slide, in EMU. The figure keeps its
/// proportions: it is fitted inside and centred.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// The colour `currentColor` (and a one-colour icon's colour) becomes.
#[derive(Debug, Clone, PartialEq)]
pub enum Tint {
    /// A theme colour by its DrawingML name: `tx1`, `accent2`, …
    Scheme(String),
    Rgb([u8; 3]),
}

/// The theme colour names a `Tint::Scheme` may carry.
pub const SCHEMES: &[&str] = &[
    "bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink", "dk1", "lt1", "dk2", "lt2",
];

/// Bounds on the work one SVG may cost.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The SVG's size in bytes.
    pub bytes: usize,
    /// XML nodes (elements, text, comments) the parser may make.
    pub nodes: u32,
    /// Element nesting.
    pub depth: usize,
    /// Elements after every `use` is expanded.
    pub expanded: u64,
    /// Objects (shapes, text boxes, pictures) written; past it the
    /// conversion stops and reports an error.
    pub objects: usize,
    /// Points polygon booleans may visit for one object, and for the figure.
    pub object_points: usize,
    pub figure_points: usize,
    /// One embedded picture, and all of them together.
    pub picture_bytes: usize,
    pub pictures_bytes: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            bytes: 8 << 20,
            nodes: 400_000,
            depth: 128,
            expanded: 200_000,
            objects: 5_000,
            object_points: 20_000,
            figure_points: 400_000,
            picture_bytes: 16 << 20,
            pictures_bytes: 48 << 20,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    pub frame: Frame,
    /// The first shape id to use (1 or more); ids count up from it.
    pub first_id: u32,
    /// The name of the figure's top group (and its fallback for parts).
    pub name: Option<String>,
    pub tint: Option<Tint>,
    /// The slide's prefixes with their colon (`p:`, `a:`, `r:`).
    pub p: String,
    pub a: String,
    pub r: String,
    /// Namespace declarations for the top element, when the slide's root
    /// does not declare a prefix used here (` xmlns:r="…"`).
    pub decl: String,
    /// The figure's parts as top-level objects, not inside one group: what
    /// a Morph between two versions of a figure needs. Each part the SVG
    /// named is called `!!<name>` (PowerPoint's Morph pairs a `!!` shape
    /// with its namesake), the names made different from one another.
    pub loose: bool,
    pub limits: Limits,
}

impl Options {
    pub fn new(frame: Frame, first_id: u32) -> Options {
        Options {
            frame,
            first_id,
            name: None,
            tint: None,
            p: "p:".into(),
            a: "a:".into(),
            r: "r:".into(),
            decl: String::new(),
            loose: false,
            limits: Limits::default(),
        }
    }
}

/// What the converter made (`stats`), dropped (`warn`) and approximated
/// (`approx`), by name. `error` when the SVG could not be converted at all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub stats: BTreeMap<String, u32>,
    pub warn: BTreeMap<String, u32>,
    pub approx: BTreeMap<String, u32>,
    pub error: Option<String>,
}

impl Report {
    pub(crate) fn stat(&mut self, key: &str) {
        *self.stats.entry(key.to_string()).or_insert(0) += 1;
    }
    pub(crate) fn stat_n(&mut self, key: &str, n: u32) {
        if n > 0 {
            *self.stats.entry(key.to_string()).or_insert(0) += n;
        }
    }
    pub(crate) fn warn(&mut self, key: &str) {
        *self.warn.entry(key.to_string()).or_insert(0) += 1;
    }
    pub(crate) fn warn_n(&mut self, key: &str, n: u32) {
        if n > 0 {
            *self.warn.entry(key.to_string()).or_insert(0) += n;
        }
    }
    pub(crate) fn approx(&mut self, key: &str) {
        *self.approx.entry(key.to_string()).or_insert(0) += 1;
    }

    /// Shapes, text boxes and pictures: what a person selects.
    pub fn objects(&self) -> u32 {
        ["shapes", "text boxes", "pictures"]
            .iter()
            .map(|k| self.stats.get(*k).copied().unwrap_or(0))
            .sum()
    }

    /// The report as JSON, as `svg/measure.py` and `svg/choose.py` read it.
    pub fn json(&self) -> String {
        fn map(m: &BTreeMap<String, u32>) -> String {
            let items: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{}: {v}", json_str(k)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
        let mut s = format!(
            "{{\"stats\": {}, \"warn\": {}, \"approx\": {}",
            map(&self.stats),
            map(&self.warn),
            map(&self.approx)
        );
        if let Some(e) = &self.error {
            s.push_str(&format!(", \"error\": {}", json_str(e)));
        }
        s.push('}');
        s
    }
}

pub fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// An embedded picture the group refers to: the caller adds it as a media
/// part and replaces `token` in the XML with the relationship id.
#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    pub token: String,
    pub bytes: Vec<u8>,
    /// `png`, `jpeg` or `gif`.
    pub ext: &'static str,
    pub content_type: &'static str,
}

/// A named part of the figure, for a listing an agent reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub id: u32,
    pub name: String,
    /// `group`, `shape`, `text` or `picture`.
    pub kind: &'static str,
    /// Nesting below the figure's top group (1 = a direct child).
    pub depth: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Converted {
    /// One element for the shape tree (a group, or the one shape there
    /// is), or with `loose` the top-level elements one after another; empty
    /// when nothing was drawn.
    pub xml: String,
    /// The top element's id (the first of them with `loose`), and how many
    /// ids were taken: every id written lies from `first_id` to
    /// `first_id + ids - 1` and is used once. Without `loose` every one of
    /// them is written, the top group (when there is one) taking the last;
    /// with `loose` the ids of groups that were opened up are left out.
    pub id: u32,
    pub ids: u32,
    /// The ids of the top-level elements, in drawing order.
    pub tops: Vec<u32>,
    pub media: Vec<Media>,
    pub report: Report,
    /// Where the figure sits (EMU), inside the frame asked for.
    pub placed: Option<Frame>,
    /// The figure's size in its own units (CSS px).
    pub size: (f64, f64),
    /// Every object and group made, in drawing order.
    pub parts: Vec<Part>,
    /// How `tint` was used: `currentColor`, `single colour`, or None when
    /// the SVG has its own colours and no `currentColor`.
    pub tinted: Option<&'static str>,
}

/// Convert one SVG. Never fails: an SVG that cannot be read or is over a
/// limit yields a report with `error` and no XML.
pub fn convert(svg: &str, opt: &Options) -> Converted {
    match emit::run(svg, opt) {
        Ok(c) => c,
        Err(e) => {
            let mut c = Converted::default();
            c.report.error = Some(e);
            c
        }
    }
}

/// An SVG's size in CSS px, as the converter reads it (None: unreadable).
pub fn size_of(svg: &str) -> Option<(f64, f64)> {
    let limits = Limits::default();
    let prepped = prep::prepare(svg, &limits).ok()?;
    let tree = prep::parse(&prepped.text, &limits).ok()?;
    Some((
        f64::from(tree.size().width()),
        f64::from(tree.size().height()),
    ))
}
