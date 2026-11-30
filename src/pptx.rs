//! A deck as the checks and `deck_read` see it: slide size, each slide's
//! identity (`p:sldId@id`, its part) and shapes with theirs (`p:cNvPr@id`,
//! name, `a16:creationId`, z-order, group), their boxes and text resolved
//! through slide → layout → master → theme (sizes, typefaces, colours), the
//! background, speaker notes, the animation timeline (`timing`), and the
//! fonts the deck embeds. Pure: it reads parts through `Parts` (a
//! `zip::Zip`, or an edit's package), never the host. `read_slide` reads one
//! slide with its layout, master and theme alone, as `read` reads it.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use roxmltree::{Document, Node};

use crate::color::Palette;
use crate::timing::{self, Clr, Timeline};
use crate::zip::{Source, Zip};

const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// At most this many slides are read (a check of a larger deck says so).
pub const SLIDES_MAX: usize = 400;

/// Where the reader finds a package's parts: a zip file, or an edit's
/// package as it is now (`edit::Pkg`), so one slide can be read without
/// writing the whole deck out first.
pub trait Parts {
    /// A part as UTF-8 text (at most `zip::PART_MAX` bytes).
    fn text(&self, name: &str) -> Result<Cow<'_, str>, String>;
    /// A part's size and CRC-32, when the package holds it.
    fn stamp(&self, name: &str) -> Option<(u64, u32)>;
    /// A part's size alone (no CRC to work out).
    fn size(&self, name: &str) -> Option<u64> {
        self.stamp(name).map(|(size, _)| size)
    }
}

/// A zip file's parts.
pub struct Zipped<'a> {
    pub zip: &'a Zip,
    pub src: &'a dyn Source,
}

impl Parts for Zipped<'_> {
    fn text(&self, name: &str) -> Result<Cow<'_, str>, String> {
        self.zip.read_text(self.src, name).map(Cow::Owned)
    }

    fn stamp(&self, name: &str) -> Option<(u64, u32)> {
        self.zip.entry(name).map(|e| (e.size, e.crc))
    }
}

/// EMU: 914,400 an inch, 12,700 a point.
pub const EMU_PT: f64 = 12_700.0;
pub const EMU_IN: f64 = 914_400.0;
/// Speaker notes are kept up to this many characters.
pub const NOTES_MAX: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// A colour from the colour model, its channels rounded.
    pub fn of(c: crate::color::Rgba) -> Rgb {
        let b = crate::color::byte;
        Rgb(b(c.r) as u8, b(c.g) as u8, b(c.b) as u8)
    }

    pub fn css(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }

    /// WCAG relative luminance.
    pub fn luminance(self) -> f64 {
        let ch = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(self.0) + 0.7152 * ch(self.1) + 0.0722 * ch(self.2)
    }

    pub fn contrast(self, other: Rgb) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

impl Rect {
    pub fn right(&self) -> i64 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i64 {
        self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Text,
    Picture,
    /// A chart, table, diagram or other graphic frame.
    Frame,
    Line,
    /// A group: its children follow it, each with `group` set to its id.
    Group,
}

#[derive(Debug, Clone, Default)]
pub struct Run {
    pub text: String,
    /// Points.
    pub size: f32,
    pub font: String,
    pub color: Option<Rgb>,
    /// The colour element that paints it, as written where it is set (the
    /// run, a list style, the shape's style `fontRef`, the master), or
    /// `tx1` when nothing sets one.
    pub clr: Option<Clr>,
    pub bold: bool,
    pub italic: bool,
    /// Underlined (any `u` but `none`).
    pub underline: bool,
    /// Its colour is the shape's style's (`fontRef`) untouched: nothing on
    /// the run or in the shape's own list style sets one.
    pub themed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Para {
    pub level: u32,
    pub runs: Vec<Run>,
    /// Its spacing in absolute units, resolved through the list styles:
    /// what grows with a held grow.
    pub spacing: Spacing,
    /// Its bullet, resolved through the list styles (none when nothing
    /// says one).
    pub bullet: Bullet,
    /// The bullet is set on the paragraph itself (`a:pPr`), not inherited.
    pub bullet_own: bool,
    /// An inherited bullet comes from the layout's or the master's
    /// placeholder (not the shape's own list style, the master's text
    /// styles or the presentation's defaults).
    pub bullet_from_placeholder: bool,
    /// Its alignment as written (`l`, `ctr`, `r`, `just`, …), resolved;
    /// `l` when nothing says one.
    pub align: String,
    /// Its own `a:pPr` sets `marL` or `indent`.
    pub own_indent: bool,
    /// The paragraph itself sets its alignment, or a run of it bold,
    /// italic or underline on: a look of its own, not its layout's.
    pub own_look: bool,
    /// The first line's indent resolved (`indent`, EMU; negative hangs).
    pub indent: i64,
}

/// A paragraph's bullet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Bullet {
    #[default]
    None,
    /// `a:buChar`: the character (bounded).
    Char(String),
    /// `a:buAutoNum`: its type (`arabicPeriod`, …).
    Number(String),
    /// `a:buBlip`: a picture.
    Picture,
}

/// What a paragraph properties element (`a:pPr`, `a:lvl1pPr`) says of the
/// paragraph's look, each optional: bullet and alignment.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParaProps {
    pub bullet: Option<Bullet>,
    pub algn: Option<String>,
}

impl ParaProps {
    pub fn of(n: Node) -> ParaProps {
        let bullet = n.children().filter(|c| c.is_element()).find_map(|c| {
            Some(match c.tag_name().name() {
                "buNone" => Bullet::None,
                "buChar" => {
                    Bullet::Char(c.attribute("char").unwrap_or("").chars().take(4).collect())
                }
                "buAutoNum" => Bullet::Number(
                    c.attribute("type")
                        .unwrap_or("arabicPeriod")
                        .chars()
                        .take(24)
                        .collect(),
                ),
                "buBlip" => Bullet::Picture,
                _ => return None,
            })
        });
        ParaProps {
            bullet,
            algn: n.attribute("algn").map(|a| a.chars().take(12).collect()),
        }
    }

    fn under(self, more: &ParaProps) -> ParaProps {
        ParaProps {
            bullet: self.bullet.or_else(|| more.bullet.clone()),
            algn: self.algn.or_else(|| more.algn.clone()),
        }
    }
}

/// A paragraph's lengths that are absolute (not percentages): margin and
/// indent (EMU), line spacing and space before and after (`spcPts`, 100ths
/// of a point), bullet size (`buSzPts`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spacing {
    pub mar_l: Option<i64>,
    pub indent: Option<i64>,
    pub ln_spc: Option<i64>,
    pub spc_bef: Option<i64>,
    pub spc_aft: Option<i64>,
    pub bu_sz: Option<i64>,
    /// The line spacing in percent (`spcPct`, 1000ths of a percent) where
    /// the level that decides it gives one: 90000 for 90%.
    pub ln_pct: Option<i64>,
}

impl Spacing {
    pub const PERCENT: i64 = i64::MIN;

    /// A paragraph properties element's (`a:pPr`, `a:lvl1pPr`): a length
    /// given as a percentage is "none" here (it scales by itself), and
    /// stops an inherited one in points.
    fn of(n: Node) -> Spacing {
        // Given in points: Some(points); given another way (a percentage):
        // Some(PERCENT), which stops what it inherits and is not scaled.
        let pts = |name: &str| -> Option<i64> {
            let e = child(n, name)?;
            Some(
                child(e, "spcPts")
                    .and_then(|p| int(p, "val"))
                    .unwrap_or(Spacing::PERCENT),
            )
        };
        Spacing {
            mar_l: int(n, "marL"),
            indent: int(n, "indent"),
            ln_spc: pts("lnSpc"),
            spc_bef: pts("spcBef"),
            spc_aft: pts("spcAft"),
            bu_sz: child(n, "buSzPts").and_then(|b| int(b, "val")),
            ln_pct: child(n, "lnSpc")
                .and_then(|l| child(l, "spcPct"))
                .and_then(|p| int(p, "val")),
        }
    }

    fn under(self, more: &Spacing) -> Spacing {
        Spacing {
            mar_l: self.mar_l.or(more.mar_l),
            indent: self.indent.or(more.indent),
            ln_spc: self.ln_spc.or(more.ln_spc),
            spc_bef: self.spc_bef.or(more.spc_bef),
            spc_aft: self.spc_aft.or(more.spc_aft),
            bu_sz: self.bu_sz.or(more.bu_sz),
            // The percentage goes with the line spacing that decides.
            ln_pct: if self.ln_spc.is_some() {
                self.ln_pct
            } else {
                more.ln_pct
            },
        }
    }
}

impl Para {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Shape {
    /// `p:cNvPr@id`: unique on a slide unless a script repeated it (then
    /// `deck_read` addresses it as `id/name`).
    pub id: u32,
    pub name: String,
    pub kind: Kind,
    /// The element: `sp`, `pic`, `graphicFrame`, `cxnSp` or `grpSp`.
    pub elem: &'static str,
    /// `prstGeom@prst` (`rect`, `ellipse`, …), `custom` for a drawn shape.
    pub geom: Option<String>,
    /// A graphic frame's content: `table`, `chart`, `diagram` or `object`.
    pub frame: Option<&'static str>,
    /// `a16:creationId`: PowerPoint gives one to shapes made in it; it
    /// survives a save, an id change and a rename.
    pub creation_id: Option<String>,
    /// The icon this is (`lucide/dna`), when `add_icon` placed it: read
    /// from its alt text, which carries the icon's credit line.
    pub icon: Option<String>,
    /// The group (its id) this shape sits in, and how many groups deep.
    pub group: Option<u32>,
    pub depth: u32,
    /// Rotation in 60,000ths of a degree.
    pub rot: i64,
    /// The placeholder type (`title`, `body`, …) when it is one.
    pub ph: Option<String>,
    pub rect: Option<Rect>,
    pub paras: Vec<Para>,
    pub fill: Option<Rgb>,
    /// Every colour its fill paints (a gradient's stops), resolved: what
    /// its text is read against.
    pub fill_rgbs: Vec<Rgb>,
    /// The paint that fills it as drawn: its own fill element, else its
    /// style's (`phClr` filled in), else its layout's or master's
    /// placeholder's; a group fill is its group's paint.
    pub paint: Option<XEl>,
    /// The colour of its fill as written (a solid fill, a gradient's first
    /// stop), for colour arithmetic.
    pub fill_clr: Option<Clr>,
    /// Its outline's colour as written (`a:ln` solid fill, or `lnRef`).
    pub line_clr: Option<Clr>,
    /// It shrinks its text to fit (`normAutofit`).
    pub autofit: bool,
    /// Its text body's anchoring (`t`, `ctr`, `b`) and insets (left, top,
    /// right, bottom, EMU), its own else its placeholder's, else the
    /// defaults: where its text sits in its box.
    pub anchor: String,
    pub insets: (i64, i64, i64, i64),
    /// It is mirrored (`flipH` or `flipV` on its own box).
    pub flip: bool,
    /// Its text runs vertically (`bodyPr vert` other than `horz`), its own
    /// else its placeholder's.
    pub vert: bool,
    /// Its fill comes from its style (`p:style/a:fillRef`): the index and
    /// colour, so shapes sharing a style can be named together.
    pub style_fill: Option<StyleFill>,
    /// Where its element starts in its part (bytes): ties it to its Morph
    /// reading (`timing::morph::MorphShape::at`).
    pub at: usize,
    /// What a person can change that the rest of the model does not show:
    /// what `deck_edit` checks before it overwrites a shape.
    pub guard: Guard,
    /// Its links (its own first, then those on words of its text), at most
    /// `LINKS_KEPT`; `links_more` counts the rest.
    pub links: Vec<Link>,
    pub links_more: usize,
}

/// A link on a shape (its `p:cNvPr`) or on words of its text (a run's
/// `a:rPr`), as written: what it does is its action and its relationship.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Link {
    /// None: the shape's own; Some(i): on paragraph i (0-based).
    pub para: Option<usize>,
    /// The table cell (row, column, from 1) the paragraph is in.
    pub cell: Option<(usize, usize)>,
    /// The words it is on, cut at `LINK_TEXT_MAX` characters.
    pub text: String,
    /// On hover (`hlinkHover`, `hlinkMouseOver`), not on a click.
    pub hover: bool,
    /// `action` as written, cut at `LINK_TARGET_MAX`.
    pub action: Option<String>,
    /// Its relationship: the type's last segment, the target as written
    /// (cut at `LINK_TARGET_MAX`), and whether it is external.
    pub rel: Option<(String, String, bool)>,
    /// It names a relationship id the slide does not have.
    pub missing: bool,
}

/// Links a shape's model keeps; the rest are counted.
pub const LINKS_KEPT: usize = 16;
/// Links read per shape (the guard hashes these; the rest are counted).
const RAW_LINKS_MAX: usize = 1024;
/// A link's words, and its target, as the model keeps them (characters).
pub const LINK_TEXT_MAX: usize = 80;
pub const LINK_TARGET_MAX: usize = 400;

/// A shape's parts that `deck_edit`'s snapshot guards: a table's cell
/// texts, its text's run formatting, its paragraphs' properties, spacing
/// and indents, a picture's image and crop.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Guard {
    /// A table's cell texts, hashed (a graphic frame holding `a:tbl`).
    pub cells: Option<u64>,
    /// Its text's run formatting, hashed (`format_digest`).
    pub format: Option<u64>,
    /// Its paragraphs' own level, alignment and bullet, hashed
    /// (`para_digest`).
    pub paras: Option<u64>,
    /// Its paragraphs' own line spacing, space before and after, left
    /// margin and indent, hashed (`spacing_digest`).
    pub spacing: Option<u64>,
    /// A picture's image part (`a:blip@r:embed`, resolved).
    pub image: Option<String>,
    /// That part's size and CRC-32 as the package lists them.
    pub image_stamp: Option<(u64, u32)>,
    /// A picture's crop: `a:srcRect` left, top, right, bottom (0 where
    /// not written).
    pub crop: Option<[i64; 4]>,
    /// The links on its text's words, hashed (`link_digest`): where each
    /// is, its action and its relationship's target.
    pub text_links: Option<u64>,
    /// Its own link (on a click and on hover), hashed the same way.
    pub link: Option<u64>,
}

/// A fill from a shape's style (`p:style/a:fillRef`): the theme's fill
/// style by index, in the colour the reference names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleFill {
    pub idx: u32,
    pub clr: Option<Clr>,
}

impl StyleFill {
    /// `fill style 3, accent1`: the colour as written, quoted unless it is a
    /// plain word, so nothing the file says can break a line of an answer.
    pub fn name(&self) -> String {
        let what = self.clr.as_ref().map_or_else(
            || "?".to_string(),
            |c| crate::read::plain_or_quoted(c.attr("val").unwrap_or(&c.ty)),
        );
        format!("fill style {}, {what}", self.idx)
    }

    /// Its colour is one of the theme's (a scheme colour), not one the
    /// author wrote on the reference (`srgbClr`, `sysClr`, …).
    pub fn themed(&self) -> bool {
        self.clr.as_ref().is_some_and(|c| c.ty == "schemeClr")
    }
}

impl Shape {
    pub fn text(&self) -> String {
        self.paras
            .iter()
            .map(Para::text)
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn has_text(&self) -> bool {
        self.paras.iter().any(|p| !p.text().trim().is_empty())
    }
    pub fn is_title(&self) -> bool {
        matches!(self.ph.as_deref(), Some("title" | "ctrTitle"))
    }

    /// What it is, in a word: `text`, `shape` (with its geometry when not a
    /// rectangle), `picture`, `table`, `chart`, `diagram`, `line`, `group`.
    pub fn what(&self) -> String {
        let base = match self.elem {
            "pic" => "picture",
            "graphicFrame" => self.frame.unwrap_or("object"),
            "cxnSp" => "line",
            "grpSp" => "group",
            _ if self.has_text() => "text",
            _ => "shape",
        };
        match self.geom.as_deref() {
            Some(g) if self.elem == "sp" && g != "rect" => format!("{base}:{g}"),
            _ => base.to_string(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Slide {
    /// 1-based, in the deck's order.
    pub n: usize,
    /// `p:sldId@id`: survives saves and reordering (relationship ids don't).
    pub id: u32,
    /// The slide's part, `ppt/slides/slideN.xml`.
    pub part: String,
    pub layout: String,
    pub hidden: bool,
    pub shapes: Vec<Shape>,
    /// What the layout and master draw on this slide besides placeholders
    /// (rules, logos, fixed text): text found there is not overflow.
    pub chrome: Vec<Rect>,
    pub bg: Option<Rgb>,
    /// The speaker notes' text (the notes slide's body), capped.
    pub notes: String,
    /// The whole notes text, hashed (`snapshot::hash`): a change past the
    /// cap shows here.
    pub notes_hash: u64,
    pub timeline: Timeline,
    /// Shapes in groups nested deeper than `GROUP_DEPTH_MAX`: counted only.
    pub unlisted: usize,
    /// Why the slide's part wasn't read (it keeps its position).
    pub unread: Option<String>,
    /// `p14:creationId@val`: PowerPoint gives one to slides made in it.
    pub creation_id: Option<String>,
    /// Its theme colours and colour map, as the colour model reads them.
    pub palette: Palette,
    /// Its theme's fill and line styles (`p:style` refers to them).
    pub styles: Arc<Styles>,
    /// The state after each step, worked out once (`Slide::states`).
    pub states_cache: std::sync::OnceLock<Arc<Vec<timing::State>>>,
    /// Its top-level shapes as Morph compares them (R34), or why not.
    pub morph: timing::morph::Shapes,
}

/// A small owned XML element (DrawingML): the theme's styles, written into
/// a frame with the slide's own prefix.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct XEl {
    pub name: String,
    /// Whether it is in DrawingML's namespace (else written unprefixed).
    pub drawing: bool,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<XEl>,
}

pub const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

impl XEl {
    pub fn of(n: Node) -> XEl {
        XEl {
            name: n.tag_name().name().to_string(),
            drawing: n.tag_name().namespace() == Some(NS_A),
            attrs: n
                .attributes()
                .filter(|a| a.namespace().is_none())
                .map(|a| (a.name().to_string(), a.value().to_string()))
                .collect(),
            kids: n
                .children()
                .filter(|c| c.is_element())
                .map(XEl::of)
                .collect(),
        }
    }

    pub fn kid(&self, name: &str) -> Option<&XEl> {
        self.kids.iter().find(|k| k.name == name)
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The element as XML, DrawingML elements with prefix `a` (`a:`).
    pub fn xml(&self, a: &str) -> String {
        let mut s = String::new();
        self.write(a, &mut s);
        s
    }

    fn write(&self, a: &str, out: &mut String) {
        let name = if self.drawing {
            format!("{a}{}", self.name)
        } else {
            self.name.clone()
        };
        out.push('<');
        out.push_str(&name);
        for (k, v) in &self.attrs {
            out.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
        }
        if self.kids.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for k in &self.kids {
            k.write(a, out);
        }
        out.push_str(&format!("</{name}>"));
    }

    /// The colour element this is, when it is one.
    pub fn clr(&self) -> Clr {
        let mut attrs = self.attrs.clone();
        attrs.sort();
        Clr {
            ty: self.name.clone(),
            attrs,
            mods: self
                .kids
                .iter()
                .map(|m| (m.name.clone(), m.attr("val").map(str::to_string)))
                .collect(),
        }
    }
}

/// An attribute value escaped for XML.
pub fn escape_attr(v: &str) -> String {
    let mut s = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' => s.push_str("&quot;"),
            '\n' => s.push_str("&#10;"),
            '\t' => s.push_str("&#9;"),
            '\r' => s.push_str("&#13;"),
            c => s.push(c),
        }
    }
    s
}

/// The theme's format scheme: what `p:style`'s `fillRef` and `lnRef` name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Styles {
    pub fills: Vec<XEl>,
    pub bg_fills: Vec<XEl>,
    pub lines: Vec<XEl>,
    /// `effectStyleLst`: each style's `effectStyle` (its `effectLst`).
    pub effects: Vec<XEl>,
}

impl Styles {
    /// `fillRef@idx`: 1–999 the fill styles, 1001 and up the background
    /// fills; 0 is no fill.
    pub fn fill(&self, idx: u32) -> Option<&XEl> {
        match idx {
            0 => None,
            1..=999 => self.fills.get(idx as usize - 1),
            _ => self.bg_fills.get(idx as usize - 1001),
        }
    }
    pub fn line(&self, idx: u32) -> Option<&XEl> {
        idx.checked_sub(1).and_then(|i| self.lines.get(i as usize))
    }
    /// `effectRef@idx`: its style's effect list (0 is none).
    pub fn effect(&self, idx: u32) -> Option<&XEl> {
        idx.checked_sub(1)
            .and_then(|i| self.effects.get(i as usize))
            .and_then(|s| s.kid("effectLst"))
    }
}

/// A style's colour placeholder (`phClr`) replaced by the reference's
/// colour: its type and attributes, its transforms then the placeholder's.
pub fn subst_ph(c: &Clr, by: &Clr) -> Clr {
    if c.ty == "schemeClr" && c.attr("val") == Some("phClr") {
        let mut out = by.clone();
        out.mods.extend(c.mods.iter().cloned());
        return out;
    }
    c.clone()
}

impl Slide {
    /// The state after each step of its timeline, worked out the first time
    /// it is asked for and shared after (every answer reads it several
    /// times). Change `timeline` only before asking.
    pub fn states(&self) -> Arc<Vec<timing::State>> {
        self.states_cache
            .get_or_init(|| Arc::new(timing::states(&self.timeline)))
            .clone()
    }

    /// The title placeholder's text, on one line.
    pub fn title(&self) -> Option<String> {
        self.shapes
            .iter()
            .find(|s| s.is_title() && s.has_text())
            .map(|s| s.text().split_whitespace().collect::<Vec<_>>().join(" "))
    }

    /// The groups around a shape, nearest first (at most 64: a cycle in a
    /// broken file ends there).
    pub fn ancestors(&self, id: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut g = self.shape(id).and_then(|s| s.group);
        while let (Some(x), true) = (g, out.len() < 64) {
            out.push(x);
            g = self.shape(x).and_then(|s| s.group);
        }
        out
    }

    /// The shape with this id (the first, when a script repeated it).
    pub fn shape(&self, id: u32) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }

    /// The `k`-th shape (from 0) with this id, in the order the slide
    /// lists them: a repeated id addressed by its place; the first when
    /// there are fewer.
    pub fn nth_shape(&self, id: u32, k: usize) -> Option<&Shape> {
        self.shapes
            .iter()
            .filter(|s| s.id == id)
            .nth(k)
            .or_else(|| self.shape(id))
    }
}

impl Deck {
    /// The slide Morph compares this one with: the previous slide in the
    /// show that isn't hidden.
    pub fn shown_before(&self, slide: &Slide) -> Option<&Slide> {
        self.slides[..slide.n.saturating_sub(1).min(self.slides.len())]
            .iter()
            .rev()
            .find(|s| !s.hidden)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Deck {
    pub w: i64,
    pub h: i64,
    pub slides: Vec<Slide>,
    /// More slides than were read.
    pub more: usize,
    pub embedded: Vec<String>,
    pub major: String,
    pub minor: String,
}

impl Deck {
    /// Every typeface a run asks for.
    pub fn fonts(&self) -> BTreeSet<String> {
        self.slides
            .iter()
            .flat_map(|s| &s.shapes)
            .flat_map(|sh| &sh.paras)
            .flat_map(|p| &p.runs)
            .filter(|r| !r.text.trim().is_empty())
            .map(|r| r.font.clone())
            .collect()
    }
}

// ---- parts and relationships ----

fn dir_of(part: &str) -> &str {
    part.rsplit_once('/').map_or("", |(d, _)| d)
}

/// A relationship target, resolved against its source part.
pub fn resolve(base_part: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = dir_of(base_part)
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

pub fn rels_name(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    }
}

/// id → (type suffix, resolved target).
fn rels(parts: &dyn Parts, part: &str) -> HashMap<String, (String, String)> {
    let mut out = HashMap::new();
    let Ok(text) = parts.text(&rels_name(part)) else {
        return out;
    };
    let Ok(doc) = Document::parse(&text) else {
        return out;
    };
    for r in doc.descendants().filter(|n| n.has_tag_name("Relationship")) {
        if r.attribute("TargetMode") == Some("External") {
            continue;
        }
        if let (Some(id), Some(t), Some(target)) = (
            r.attribute("Id"),
            r.attribute("Type"),
            r.attribute("Target"),
        ) {
            let kind = t.rsplit('/').next().unwrap_or(t).to_string();
            out.insert(id.to_string(), (kind, resolve(part, target)));
        }
    }
    out
}

/// A part's relationships a link may name: id → (the type's last segment,
/// the target as written, external), external ones too.
fn link_rels(parts: &dyn Parts, part: &str) -> HashMap<String, (String, String, bool)> {
    let mut out = HashMap::new();
    let Ok(text) = parts.text(&rels_name(part)) else {
        return out;
    };
    let Ok(doc) = Document::parse(&text) else {
        return out;
    };
    for r in doc.descendants().filter(|n| n.has_tag_name("Relationship")) {
        if let (Some(id), Some(t), Some(target)) = (
            r.attribute("Id"),
            r.attribute("Type"),
            r.attribute("Target"),
        ) {
            let kind = t.rsplit('/').next().unwrap_or(t).to_string();
            let external = r.attribute("TargetMode") == Some("External");
            out.insert(id.to_string(), (kind, target.to_string(), external));
        }
    }
    out
}

/// A link element as written, before the slide's relationships resolve it.
#[derive(Debug, Clone)]
struct RawLink {
    para: Option<usize>,
    cell: Option<(usize, usize)>,
    /// Where its words start in the paragraph, and how many (characters; a
    /// field is one, as `format_digest` counts it).
    from: usize,
    len: usize,
    text: String,
    hover: bool,
    rid: Option<String>,
    action: Option<String>,
}

/// A shape's links as written: its own (in `nv`'s `p:cNvPr`), then those
/// on the words of its text body or of a table's cells (`table`).
fn raw_links(nv: Option<Node>, body: Option<Node>, table: Option<Node>) -> (Vec<RawLink>, usize) {
    let mut out = Vec::new();
    let mut total = 0usize;
    let mut push = |l: RawLink, out: &mut Vec<RawLink>| {
        total += 1;
        if out.len() < RAW_LINKS_MAX {
            out.push(l);
        }
    };
    let el = |e: Node| -> (Option<String>, Option<String>) {
        (
            e.attribute((NS_R, "id")).map(str::to_string),
            e.attribute("action").map(str::to_string),
        )
    };
    if let Some(c) = nv.and_then(|v| child(v, "cNvPr")) {
        for e in c.children().filter(|e| e.is_element()) {
            let hover = match e.tag_name().name() {
                "hlinkClick" => false,
                "hlinkHover" => true,
                _ => continue,
            };
            let (rid, action) = el(e);
            push(
                RawLink {
                    para: None,
                    cell: None,
                    from: 0,
                    len: 0,
                    text: String::new(),
                    hover,
                    rid,
                    action,
                },
                &mut out,
            );
        }
    }
    let mut bodies: Vec<(Option<(usize, usize)>, Node)> = Vec::new();
    if let Some(b) = body {
        bodies.push((None, b));
    }
    if let Some(tbl) = table.and_then(|n| path(n, &["graphic", "graphicData", "tbl"])) {
        for (r, tr) in children(tbl, "tr").enumerate() {
            for (c, tc) in children(tr, "tc").enumerate() {
                if let Some(b) = child(tc, "txBody") {
                    bodies.push((Some((r + 1, c + 1)), b));
                }
            }
        }
    }
    for (cell, b) in bodies {
        for (i, p) in children(b, "p").enumerate() {
            let mut at = 0usize;
            for r in p.children().filter(|c| c.is_element()) {
                let (len, text) = match r.tag_name().name() {
                    "r" => {
                        let t = child(r, "t").and_then(|t| t.text()).unwrap_or("");
                        (t.chars().count(), t)
                    }
                    "fld" => (1, child(r, "t").and_then(|t| t.text()).unwrap_or("")),
                    "br" => (1, ""),
                    _ => continue,
                };
                for e in child(r, "rPr")
                    .into_iter()
                    .flat_map(|rp| rp.children().filter(|e| e.is_element()))
                {
                    let hover = match e.tag_name().name() {
                        "hlinkClick" => false,
                        "hlinkMouseOver" => true,
                        _ => continue,
                    };
                    let (rid, action) = el(e);
                    push(
                        RawLink {
                            para: Some(i),
                            cell,
                            from: at,
                            len,
                            text: text.chars().take(LINK_TEXT_MAX).collect(),
                            hover,
                            rid,
                            action,
                        },
                        &mut out,
                    );
                }
                at += len;
            }
        }
    }
    (out, total)
}

/// Whether a link does nothing: no relationship and no action, or
/// `ppaction://noaction` (PowerPoint writes these for a link taken off).
fn inert(l: &RawLink) -> bool {
    let no_rel = l.rid.as_deref().is_none_or(str::is_empty);
    let action = l.action.as_deref().map(str::trim).unwrap_or("");
    no_rel && (action.is_empty() || action.eq_ignore_ascii_case("ppaction://noaction"))
}

/// A shape's links resolved against its slide's relationships: those kept
/// for the model (neighbouring runs with the same link joined: PowerPoint
/// splits and joins runs on a save), how many more there are, and the
/// hashes of its text's links and of its own (`Guard`).
fn links_of(
    raw: &(Vec<RawLink>, usize),
    rels: &HashMap<String, (String, String, bool)>,
) -> (Vec<Link>, usize, u64, u64) {
    let resolve = |l: &RawLink| -> Link {
        let rel = l
            .rid
            .as_deref()
            .filter(|r| !r.is_empty())
            .map(|r| rels.get(r));
        Link {
            para: l.para,
            cell: l.cell,
            text: l.text.clone(),
            hover: l.hover,
            action: l
                .action
                .as_deref()
                .filter(|a| !a.trim().is_empty())
                .map(|a| a.chars().take(LINK_TARGET_MAX).collect()),
            rel: rel
                .flatten()
                .map(|(k, t, e)| (k.clone(), t.chars().take(LINK_TARGET_MAX).collect(), *e)),
            missing: rel.is_some_and(|r| r.is_none()),
        }
    };
    // What a link is, whole (the model keeps its target and action cut):
    // what the guard hashes and what two neighbours are compared on.
    let whole = |l: &RawLink| -> (String, String) {
        let target = l
            .rid
            .as_deref()
            .filter(|r| !r.is_empty())
            .and_then(|r| rels.get(r))
            .map_or(String::new(), |(k, t, e)| format!("{k}\0{t}\0{e}"));
        (target, l.action.as_deref().unwrap_or("").trim().to_string())
    };
    // Joined: (link, where its words start and end, what it is whole).
    let mut joined: Vec<(Link, usize, usize, (String, String))> = Vec::new();
    for l in raw.0.iter().filter(|l| !inert(l)) {
        let r = resolve(l);
        let w = whole(l);
        if let Some((last, _, end, lw)) = joined.last_mut() {
            let same = last.para == r.para
                && last.cell == r.cell
                && last.hover == r.hover
                && *lw == w
                && last.missing == r.missing;
            if same && r.para.is_some() && *end == l.from {
                *end = l.from + l.len;
                if last.text.chars().count() < LINK_TEXT_MAX {
                    last.text.push_str(&l.text);
                    last.text = last.text.chars().take(LINK_TEXT_MAX).collect();
                }
                continue;
            }
        }
        joined.push((r, l.from, l.from + l.len, w));
    }
    let digest = |own: bool| {
        let mut h = Fnv::new();
        for (l, from, end, (target, action)) in joined.iter().filter(|j| j.0.para.is_none() == own)
        {
            h.byte(0x1e);
            if let Some((r, c)) = l.cell {
                h.num(r as u64);
                h.num(c as u64);
            }
            h.num(l.para.map_or(u64::MAX, |p| p as u64));
            h.num(*from as u64);
            h.num(*end as u64);
            h.byte(u8::from(l.hover));
            h.str(action);
            h.byte(0);
            if l.rel.is_some() {
                h.str(target);
                h.byte(1);
            } else {
                h.byte(if l.missing { 2 } else { 3 });
            }
        }
        h.num((raw.1 - raw.0.len()) as u64);
        h.0
    };
    let (text, own) = (digest(false), digest(true));
    let total = joined.len() + (raw.1 - raw.0.len());
    let kept: Vec<Link> = joined
        .into_iter()
        .take(LINKS_KEPT)
        .map(|(l, ..)| l)
        .collect();
    let more = total - kept.len();
    (kept, more, text, own)
}

/// A part's relationships as Morph reads them (R34): id → target as
/// written, external ones too; a repeated id keeps its last target.
fn raw_rels(parts: &dyn Parts, part: &str) -> HashMap<String, String> {
    let Ok(text) = parts.text(&rels_name(part)) else {
        return HashMap::new();
    };
    let Ok(doc) = Document::parse(&text) else {
        return HashMap::new();
    };
    doc.root_element()
        .children()
        .filter(|r| r.is_element() && r.tag_name().name() == "Relationship")
        .map(|r| {
            (
                r.attribute("Id").unwrap_or("").to_string(),
                r.attribute("Target").unwrap_or("").to_string(),
            )
        })
        .collect()
}

fn rel_of_kind(rels: &HashMap<String, (String, String)>, kind: &str) -> Option<String> {
    rels.values()
        .find(|(k, _)| k == kind)
        .map(|(_, t)| t.clone())
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

/// A slide's `p14:creationId@val`: PowerPoint writes it in
/// `p:sld/p:cSld/p:extLst`; `p:sld/p:extLst` is the second place looked.
fn slide_creation_id(sld: Node) -> Option<String> {
    let in_ext = |l: Node| {
        l.children()
            .filter(|e| e.is_element() && e.tag_name().name() == "ext")
            .flat_map(|e| e.children())
            .find(|d| d.is_element() && d.tag_name().name() == "creationId")
            .and_then(|d| d.attribute("val"))
            .map(str::to_string)
    };
    child(sld, "cSld")
        .and_then(|c| child(c, "extLst"))
        .and_then(in_ext)
        .or_else(|| child(sld, "extLst").and_then(in_ext))
}

fn children<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

fn path<'a, 'i>(n: Node<'a, 'i>, names: &[&str]) -> Option<Node<'a, 'i>> {
    names.iter().try_fold(n, |n, name| child(n, name))
}

fn int(n: Node, attr: &str) -> Option<i64> {
    n.attribute(attr)?.parse().ok()
}

// ---- theme and colours ----

#[derive(Debug, Clone, Default)]
struct Theme {
    /// Scheme name → hex as written (`srgbClr val`, `sysClr lastClr`).
    hex: HashMap<String, String>,
    styles: Arc<Styles>,
    major: String,
    minor: String,
}

fn parse_theme(text: &str) -> Theme {
    let mut t = Theme::default();
    let Ok(doc) = Document::parse(text) else {
        return t;
    };
    if let Some(scheme) = doc.descendants().find(|n| {
        n.has_tag_name((
            "http://schemas.openxmlformats.org/drawingml/2006/main",
            "clrScheme",
        ))
    }) {
        for c in scheme.children().filter(|c| c.is_element()) {
            let hex =
                c.children()
                    .filter(|x| x.is_element())
                    .find_map(|x| match x.tag_name().name() {
                        "srgbClr" => x.attribute("val"),
                        "sysClr" => x.attribute("lastClr"),
                        _ => None,
                    });
            if let Some(hex) = hex {
                t.hex
                    .insert(c.tag_name().name().to_string(), hex.to_string());
            }
        }
    }
    if let Some(fmt) = doc.descendants().find(|n| {
        n.has_tag_name((
            "http://schemas.openxmlformats.org/drawingml/2006/main",
            "fmtScheme",
        ))
    }) {
        let list = |name: &str| -> Vec<XEl> {
            child(fmt, name)
                .map(|l| {
                    l.children()
                        .filter(|c| c.is_element())
                        .map(XEl::of)
                        .collect()
                })
                .unwrap_or_default()
        };
        t.styles = Arc::new(Styles {
            fills: list("fillStyleLst"),
            bg_fills: list("bgFillStyleLst"),
            lines: list("lnStyleLst"),
            effects: list("effectStyleLst"),
        });
    }
    let face = |which: &str| {
        doc.descendants()
            .find(|n| n.tag_name().name() == which)
            .and_then(|n| child(n, "latin"))
            .and_then(|n| n.attribute("typeface"))
            .unwrap_or("")
            .to_string()
    };
    t.major = face("majorFont");
    t.minor = face("minorFont");
    t
}

/// The master's colour map (`tx1` → `dk1`, …), overridden by a slide's.
type ClrMap = HashMap<String, String>;

fn clr_map(n: Node) -> ClrMap {
    n.attributes()
        .map(|a| (a.name().to_string(), a.value().to_string()))
        .collect()
}

#[derive(Clone)]
struct Colors<'t> {
    theme: &'t Theme,
    map: ClrMap,
}

impl Colors<'_> {
    /// A theme colour by its scheme name (`tx1` through the colour map).
    fn scheme(&self, name: &str) -> Option<Rgb> {
        self.color_of(&Clr {
            ty: "schemeClr".into(),
            attrs: vec![("val".into(), name.into())],
            mods: Vec::new(),
        })
    }

    /// A colour element (`srgbClr`, `schemeClr`, …) with its modifiers,
    /// through the colour model.
    fn color(&self, n: Node) -> Option<Rgb> {
        self.color_of(&timing::clr_el(n))
    }

    /// A colour element read through the colour model (as the viewer does).
    fn color_of(&self, c: &Clr) -> Option<Rgb> {
        crate::color::resolve_in(c, &self.theme.hex, &self.map).map(Rgb::of)
    }

    /// The colour of a fill-carrying element (`solidFill` inside it).
    fn solid(&self, holder: Node) -> Option<Rgb> {
        let fill = child(holder, "solidFill")?;
        fill.children()
            .filter(|c| c.is_element())
            .find_map(|c| self.color(c))
    }
}

// ---- text styles ----

/// What a level's default run properties say (each optional).
#[derive(Debug, Clone, Default)]
struct RunStyle {
    size: Option<f32>,
    font: Option<String>,
    color: Option<Rgb>,
    clr: Option<Clr>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    /// A level's paragraph spacing (list styles only).
    sp: Spacing,
    /// A level's bullet and alignment (list styles only).
    pp: ParaProps,
}

impl RunStyle {
    fn from_rpr(n: Node, colors: &Colors) -> RunStyle {
        RunStyle {
            size: n
                .attribute("sz")
                .and_then(|v| v.parse::<f32>().ok())
                .map(|v| v / 100.0),
            font: child(n, "latin")
                .and_then(|l| l.attribute("typeface"))
                .map(str::to_string),
            color: colors.solid(n),
            clr: solid_clr(n),
            bold: n.attribute("b").map(|b| b == "1" || b == "true"),
            italic: n.attribute("i").map(|b| b == "1" || b == "true"),
            underline: n.attribute("u").map(|u| u != "none"),
            sp: Spacing::default(),
            pp: ParaProps::default(),
        }
    }

    fn under(self, more: &RunStyle) -> RunStyle {
        RunStyle {
            size: self.size.or(more.size),
            font: self.font.or_else(|| more.font.clone()),
            color: self.color.or(more.color),
            clr: self.clr.or_else(|| more.clr.clone()),
            bold: self.bold.or(more.bold),
            italic: self.italic.or(more.italic),
            underline: self.underline.or(more.underline),
            sp: self.sp.under(&more.sp),
            pp: self.pp.under(&more.pp),
        }
    }
}

/// The colour element of a holder's `solidFill`, as written.
fn solid_clr(holder: Node) -> Option<Clr> {
    let fill = child(holder, "solidFill")?;
    fill.children().find(|c| c.is_element()).map(timing::clr_el)
}

/// A shape's own fill element in its properties (`spPr`, `grpSpPr`).
fn own_fill<'a, 'i>(pr: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    pr.children().filter(|c| c.is_element()).find(|c| {
        matches!(
            c.tag_name().name(),
            "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill"
        )
    })
}

/// A style's paint with its placeholder colour (`phClr`) filled in.
pub fn subst_paint(x: &XEl, ph: &Clr) -> XEl {
    let mut out = x.clone();
    out.kids = x
        .kids
        .iter()
        .map(|k| {
            if COLOR_ELS.contains(&k.name.as_str()) {
                clr_xel(&subst_ph(&k.clr(), ph))
            } else {
                subst_paint(k, ph)
            }
        })
        .collect();
    out
}

/// The colour elements DrawingML has.
pub const COLOR_ELS: &[&str] = &[
    "srgbClr",
    "schemeClr",
    "sysClr",
    "prstClr",
    "hslClr",
    "scrgbClr",
];

/// DrawingML's colour transforms: the only children a colour is written with.
pub const COLOR_MODS: &[&str] = &[
    "tint", "shade", "comp", "inv", "gray", "alpha", "alphaOff", "alphaMod", "hue", "hueOff",
    "hueMod", "sat", "satOff", "satMod", "lum", "lumOff", "lumMod", "red", "redOff", "redMod",
    "green", "greenOff", "greenMod", "blue", "blueOff", "blueMod", "gamma", "invGamma",
];

/// A colour as an element, as it may be written into a slide: a prefixed
/// attribute (another namespace) or an unknown transform from the file is
/// left out. Its type is the caller's to check (`COLOR_ELS`).
pub fn clr_xel(c: &Clr) -> XEl {
    XEl {
        name: c.ty.clone(),
        drawing: true,
        attrs: c
            .attrs
            .iter()
            .filter(|(k, _)| !k.contains(':'))
            .cloned()
            .collect(),
        kids: c
            .mods
            .iter()
            .filter(|(n, _)| COLOR_MODS.contains(&n.as_str()))
            .map(|(n, v)| XEl {
                name: n.clone(),
                drawing: true,
                attrs: v.iter().map(|v| ("val".to_string(), v.clone())).collect(),
                kids: Vec::new(),
            })
            .collect(),
    }
}

/// Every colour a paint paints: a solid fill's, a gradient's stops, a
/// pattern's two.
pub fn paint_clrs(x: &XEl) -> Vec<Clr> {
    let colour = |e: &XEl| {
        e.kids
            .iter()
            .find(|k| COLOR_ELS.contains(&k.name.as_str()))
            .map(XEl::clr)
    };
    match x.name.as_str() {
        "solidFill" => colour(x).into_iter().collect(),
        "gradFill" => x
            .kid("gsLst")
            .map(|l| {
                l.kids
                    .iter()
                    .filter(|g| g.name == "gs")
                    .filter_map(colour)
                    .collect()
            })
            .unwrap_or_default(),
        "pattFill" => ["fgClr", "bgClr"]
            .iter()
            .filter_map(|k| x.kid(k).and_then(colour))
            .collect(),
        _ => Vec::new(),
    }
}

/// The one colour a fill stands for: a solid fill's, a gradient's first
/// stop (what PowerPoint shifts a colour change from), a pattern's
/// foreground; None for no fill or a picture.
pub fn paint_clr(x: &XEl) -> Option<Clr> {
    let colour = |e: &XEl| {
        e.kids
            .iter()
            .find(|k| {
                matches!(
                    k.name.as_str(),
                    "srgbClr" | "schemeClr" | "sysClr" | "prstClr" | "hslClr" | "scrgbClr"
                )
            })
            .map(XEl::clr)
    };
    match x.name.as_str() {
        "solidFill" => colour(x),
        "gradFill" => x
            .kid("gsLst")?
            .kids
            .iter()
            .filter(|g| g.name == "gs")
            .min_by_key(|g| {
                g.attr("pos")
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(0)
            })
            .and_then(colour),
        "pattFill" => x.kid("fgClr").and_then(colour),
        _ => None,
    }
}

/// A `p:style` reference's colour element (`fillRef`, `lnRef`, `fontRef`)
/// and its index.
pub(crate) fn style_ref(n: Node, name: &str) -> Option<(u32, Option<Clr>)> {
    let r = path(n, &["style", name])?;
    Some((
        r.attribute("idx")?.parse().ok()?,
        r.children().find(|c| c.is_element()).map(timing::clr_el),
    ))
}

/// A list style (`lstStyle`, `titleStyle`, …): level (1–9) → its defaults.
type ListStyle = HashMap<u32, RunStyle>;

fn list_style(n: Option<Node>, colors: &Colors) -> ListStyle {
    let mut out = ListStyle::new();
    let Some(n) = n else {
        return out;
    };
    for lvl in n.children().filter(|c| c.is_element()) {
        let name = lvl.tag_name().name();
        let Some(level) = name
            .strip_prefix("lvl")
            .and_then(|r| r.strip_suffix("pPr"))
            .and_then(|d| d.parse::<u32>().ok())
        else {
            continue;
        };
        let mut st = child(lvl, "defRPr")
            .map(|d| RunStyle::from_rpr(d, colors))
            .unwrap_or_default();
        st.sp = Spacing::of(lvl);
        st.pp = ParaProps::of(lvl);
        out.insert(level, st);
    }
    out
}

// ---- shapes in a part ----

/// A paragraph as declared: level, own spacing, own bullet and alignment
/// (and whether it sets its own indent), runs with their own style.
type RawPara = (u32, Spacing, (ParaProps, bool), Vec<(String, RunStyle)>);

/// A shape as a part declares it, before inheritance.
#[derive(Debug, Clone)]
struct RawShape {
    id: u32,
    name: String,
    kind: Kind,
    elem: &'static str,
    geom: Option<String>,
    frame: Option<&'static str>,
    creation_id: Option<String>,
    icon: Option<String>,
    group: Option<u32>,
    depth: u32,
    rot: i64,
    ph: Option<(String, Option<u32>)>,
    rect: Option<Rect>,
    lst: ListStyle,
    /// Paragraphs: level and runs' own properties.
    paras: Vec<RawPara>,
    /// Its fill as drawn from its own part (own fill element, else style).
    paint: Option<XEl>,
    line_clr: Option<Clr>,
    /// `p:style/a:fontRef`'s colour: the text's colour unless the run or
    /// the shape's list style says one.
    font_ref: Option<Clr>,
    autofit: bool,
    has_body: bool,
    anchor: Option<String>,
    insets: [Option<i64>; 4],
    flip: bool,
    vert: Option<String>,
    style_fill: Option<StyleFill>,
    /// `cells`, `format` and `crop`; `image` holds the blip's relationship
    /// id until the slide's relationships resolve it.
    guard: Guard,
    /// Its links as written, and how many there are in all.
    links: (Vec<RawLink>, usize),
    at: usize,
}

/// A group's child space mapped into its parent's.
#[derive(Clone, Copy)]
struct Map {
    sx: f64,
    sy: f64,
    dx: f64,
    dy: f64,
}

impl Map {
    const ID: Map = Map {
        sx: 1.0,
        sy: 1.0,
        dx: 0.0,
        dy: 0.0,
    };
    fn rect(&self, r: Rect) -> Rect {
        Rect {
            x: (r.x as f64 * self.sx + self.dx).round() as i64,
            y: (r.y as f64 * self.sy + self.dy).round() as i64,
            w: (r.w as f64 * self.sx).round() as i64,
            h: (r.h as f64 * self.sy).round() as i64,
        }
    }
}

/// A transform that mirrors (`flipH` or `flipV`).
fn flipped(x: Node) -> bool {
    ["flipH", "flipV"]
        .iter()
        .any(|a| matches!(x.attribute(*a), Some("1" | "true")))
}

fn xfrm_rect(x: Node) -> Option<Rect> {
    let off = child(x, "off")?;
    let ext = child(x, "ext")?;
    Some(Rect {
        x: int(off, "x")?,
        y: int(off, "y")?,
        w: int(ext, "cx")?,
        h: int(ext, "cy")?,
    })
}

/// The icon a shape's alt text names (`icons::alt_text`), if it is one.
fn icon_of(nv: Option<Node>) -> Option<String> {
    let descr = nv.and_then(|v| child(v, "cNvPr"))?.attribute("descr")?;
    crate::icons::alt_icon(descr).map(str::to_string)
}

/// `p:cNvPr` of a shape or group: id, name, creation id.
fn identity(nv: Option<Node>) -> (u32, String, Option<String>) {
    let c = nv.and_then(|v| child(v, "cNvPr"));
    let id = c
        .and_then(|c| c.attribute("id"))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let name = c
        .and_then(|c| c.attribute("name"))
        .unwrap_or("")
        .to_string();
    let creation_id = c.and_then(|c| {
        c.descendants()
            .find(|d| d.tag_name().name() == "creationId")
            .and_then(|d| d.attribute("id"))
            .map(str::to_string)
    });
    (id, name, creation_id)
}

/// Groups nested deeper than this are counted, not listed.
pub const GROUP_DEPTH_MAX: u32 = 16;

/// The shapes of a tree; returns how many sat too deep to list.
fn raw_shapes(tree: Node, map: Map, colors: &Colors, out: &mut Vec<RawShape>) -> usize {
    let mut unlisted = 0;
    raw_shapes_in(tree, map, colors, None, 0, out, &mut unlisted);
    unlisted
}

fn is_shape(n: Node) -> bool {
    n.is_element()
        && matches!(
            n.tag_name().name(),
            "sp" | "pic" | "graphicFrame" | "cxnSp" | "grpSp" | "contentPart"
        )
}

fn raw_shapes_in(
    tree: Node,
    map: Map,
    colors: &Colors,
    group: Option<u32>,
    depth: u32,
    out: &mut Vec<RawShape>,
    unlisted: &mut usize,
) {
    for n in tree.children().filter(|c| c.is_element()) {
        let tag = n.tag_name().name();
        if tag == "AlternateContent" {
            // Equations, ink, 3D models: the first Choice's shapes, or the
            // Fallback's when the Choice has none.
            let mut tmp = Vec::new();
            if let Some(c) = children(n, "Choice").next() {
                raw_shapes_in(c, map, colors, group, depth, &mut tmp, unlisted);
            }
            if tmp.is_empty() {
                if let Some(f) = child(n, "Fallback") {
                    raw_shapes_in(f, map, colors, group, depth, &mut tmp, unlisted);
                }
            }
            out.extend(tmp);
            continue;
        }
        if tag == "grpSp" && depth >= GROUP_DEPTH_MAX {
            *unlisted += 1 + n.descendants().filter(|d| *d != n && is_shape(*d)).count();
            continue;
        }
        if tag == "grpSp" {
            let (id, name, creation_id) = identity(child(n, "nvGrpSpPr"));
            let icon = icon_of(child(n, "nvGrpSpPr"));
            let xfrm = path(n, &["grpSpPr", "xfrm"]);
            out.push(RawShape {
                id,
                name,
                kind: Kind::Group,
                elem: "grpSp",
                geom: None,
                frame: None,
                creation_id,
                icon,
                group,
                depth,
                rot: xfrm.and_then(|x| int(x, "rot")).unwrap_or(0),
                ph: None,
                rect: xfrm.and_then(xfrm_rect).map(|r| map.rect(r)),
                lst: ListStyle::new(),
                paras: Vec::new(),
                paint: path(n, &["grpSpPr"]).and_then(own_fill).map(|f| XEl::of(f)),
                line_clr: None,
                font_ref: None,
                autofit: false,
                has_body: false,
                anchor: None,
                insets: [None; 4],
                flip: xfrm.is_some_and(flipped),
                vert: None,
                style_fill: None,
                guard: Guard::default(),
                links: raw_links(child(n, "nvGrpSpPr"), None, None),
                at: n.range().start,
            });
            let inner = xfrm
                .and_then(|x| {
                    let r = xfrm_rect(x)?;
                    let ch_off = child(x, "chOff")?;
                    let ch_ext = child(x, "chExt")?;
                    let (cx, cy) = (int(ch_off, "x")?, int(ch_off, "y")?);
                    let (cw, chh) = (int(ch_ext, "cx")?, int(ch_ext, "cy")?);
                    let r = map.rect(r);
                    let sx = if cw > 0 { r.w as f64 / cw as f64 } else { 1.0 };
                    let sy = if chh > 0 {
                        r.h as f64 / chh as f64
                    } else {
                        1.0
                    };
                    Some(Map {
                        sx,
                        sy,
                        dx: r.x as f64 - cx as f64 * sx,
                        dy: r.y as f64 - cy as f64 * sy,
                    })
                })
                .unwrap_or(map);
            raw_shapes_in(n, inner, colors, Some(id), depth + 1, out, unlisted);
            continue;
        }
        let (kind, elem, nv, xfrm) = match tag {
            "sp" => (Kind::Text, "sp", "nvSpPr", path(n, &["spPr", "xfrm"])),
            "pic" => (Kind::Picture, "pic", "nvPicPr", path(n, &["spPr", "xfrm"])),
            "graphicFrame" => (
                Kind::Frame,
                "graphicFrame",
                "nvGraphicFramePr",
                child(n, "xfrm"),
            ),
            "cxnSp" => (Kind::Line, "cxnSp", "nvCxnSpPr", path(n, &["spPr", "xfrm"])),
            _ => continue,
        };
        let nv = child(n, nv);
        let (id, name, creation_id) = identity(nv);
        let icon = icon_of(nv);
        let geom = child(n, "spPr").and_then(|sp| {
            if let Some(p) = child(sp, "prstGeom") {
                p.attribute("prst").map(str::to_string)
            } else {
                child(sp, "custGeom").map(|_| "custom".to_string())
            }
        });
        let frame = (elem == "graphicFrame").then(|| {
            let uri = path(n, &["graphic", "graphicData"])
                .and_then(|g| g.attribute("uri"))
                .unwrap_or("");
            if uri.ends_with("/table") {
                "table"
            } else if uri.contains("chart") {
                "chart"
            } else if uri.contains("diagram") {
                "diagram"
            } else {
                "object"
            }
        });
        let ph = nv.and_then(|v| path(v, &["nvPr", "ph"])).map(|p| {
            (
                p.attribute("type").unwrap_or("obj").to_string(),
                p.attribute("idx").and_then(|i| i.parse().ok()),
            )
        });
        let body = child(n, "txBody");
        let mut paras = Vec::new();
        let mut lst = ListStyle::new();
        let mut autofit = false;
        let mut anchor: Option<String> = None;
        let mut insets: [Option<i64>; 4] = [None; 4];
        let mut vert: Option<String> = None;
        if let Some(body) = body {
            lst = list_style(child(body, "lstStyle"), colors);
            autofit = child(body, "bodyPr")
                .and_then(|b| child(b, "normAutofit"))
                .is_some();
            if let Some(bp) = child(body, "bodyPr") {
                anchor = bp.attribute("anchor").map(str::to_string);
                insets = ["lIns", "tIns", "rIns", "bIns"].map(|a| int(bp, a));
                vert = bp.attribute("vert").map(str::to_string);
            }
            for p in children(body, "p") {
                let level = child(p, "pPr")
                    .and_then(|pp| pp.attribute("lvl"))
                    .and_then(|l| l.parse::<u32>().ok())
                    .unwrap_or(0);
                let mut runs = Vec::new();
                for r in p.children().filter(|c| c.is_element()) {
                    match r.tag_name().name() {
                        "r" | "fld" => {
                            let text: String = child(r, "t")
                                .and_then(|t| t.text())
                                .unwrap_or("")
                                .to_string();
                            let style = child(r, "rPr")
                                .map(|rp| RunStyle::from_rpr(rp, colors))
                                .unwrap_or_default();
                            runs.push((text, style));
                        }
                        "br" => runs.push(("\n".to_string(), RunStyle::default())),
                        _ => {}
                    }
                }
                let ppr = child(p, "pPr");
                let sp = ppr.map(Spacing::of).unwrap_or_default();
                let pp = ppr.map(ParaProps::of).unwrap_or_default();
                let own_indent = ppr.is_some_and(|x| {
                    x.attribute("marL").is_some() || x.attribute("indent").is_some()
                });
                paras.push((level, sp, (pp, own_indent), runs));
            }
        }
        let sp_pr = child(n, "spPr");
        let paint = match sp_pr.and_then(own_fill) {
            Some(f) => Some(XEl::of(f)),
            // The style's fill, its placeholder colour the reference's.
            None => style_ref(n, "fillRef").and_then(|(idx, c)| {
                if idx == 0 {
                    return Some(XEl {
                        name: "noFill".into(),
                        drawing: true,
                        ..XEl::default()
                    });
                }
                let x = colors.theme.styles.fill(idx)?;
                Some(match c {
                    Some(c) => subst_paint(x, &c),
                    None => x.clone(),
                })
            }),
        };
        let line_clr = match sp_pr.and_then(|sp| child(sp, "ln")) {
            Some(ln) if child(ln, "noFill").is_some() => None,
            Some(ln) if child(ln, "solidFill").is_some() => solid_clr(ln),
            _ => style_ref(n, "lnRef").and_then(|(idx, c)| {
                let c = c?;
                match colors.theme.styles.line(idx) {
                    Some(x) => x
                        .kids
                        .iter()
                        .find(|k| k.name == "solidFill")
                        .and_then(paint_clr)
                        .map(|p| subst_ph(&p, &c)),
                    None if idx > 0 => Some(c),
                    None => None,
                }
            }),
        };
        out.push(RawShape {
            id,
            name,
            kind,
            elem,
            geom,
            frame,
            creation_id,
            icon,
            group,
            depth,
            rot: xfrm.and_then(|x| int(x, "rot")).unwrap_or(0),
            ph,
            rect: xfrm.and_then(xfrm_rect).map(|r| map.rect(r)),
            lst,
            paras,
            paint,
            line_clr,
            // `fontRef@idx` names a font (`minor`), not a number.
            font_ref: path(n, &["style", "fontRef"])
                .and_then(|r| r.children().find(|c| c.is_element()))
                .map(timing::clr_el),
            autofit,
            has_body: body.is_some(),
            anchor,
            insets,
            flip: xfrm.is_some_and(flipped),
            vert,
            style_fill: if sp_pr.and_then(own_fill).is_none() {
                style_ref(n, "fillRef")
                    .filter(|(idx, _)| *idx > 0)
                    .map(|(idx, clr)| StyleFill { idx, clr })
            } else {
                None
            },
            guard: guard_of(n, elem, frame, body),
            links: raw_links(nv, body, (frame == Some("table")).then_some(n)),
            at: n.range().start,
        });
    }
}

/// What a shape element holds that `Guard` keeps (the image as its
/// relationship id).
fn guard_of(n: Node, elem: &str, frame: Option<&str>, body: Option<Node>) -> Guard {
    let mut g = Guard::default();
    if frame == Some("table") {
        if let Some(tbl) = path(n, &["graphic", "graphicData", "tbl"]) {
            let bodies = || {
                children(tbl, "tr")
                    .flat_map(|tr| children(tr, "tc"))
                    .filter_map(|tc| child(tc, "txBody"))
            };
            let mut h = Fnv::new();
            for tr in children(tbl, "tr") {
                h.byte(0x1e);
                for tc in children(tr, "tc") {
                    h.byte(0x1f);
                    for p in tc
                        .children()
                        .filter(|c| c.has_tag_name((NS_A, "txBody")))
                        .flat_map(|b| children(b, "p"))
                    {
                        h.byte(b'\n');
                        for t in p.descendants().filter(|d| d.has_tag_name((NS_A, "t"))) {
                            h.str(t.text().unwrap_or(""));
                        }
                    }
                }
            }
            g.cells = Some(h.0);
            g.format = Some(format_digest(bodies().flat_map(|b| children(b, "p"))));
            g.paras = Some(para_digest(bodies().flat_map(|b| children(b, "p"))));
            g.spacing = Some(spacing_digest(bodies().flat_map(|b| children(b, "p"))));
        }
    } else if let Some(b) = body {
        g.format = Some(format_digest(children(b, "p")));
        g.paras = Some(para_digest(children(b, "p")));
        g.spacing = Some(spacing_digest(children(b, "p")));
    }
    if elem == "pic" {
        g.image = path(n, &["blipFill", "blip"])
            .and_then(|b| b.attribute((NS_R, "embed")))
            .map(str::to_string);
        let crop = path(n, &["blipFill", "srcRect"]);
        g.crop = Some(["l", "t", "r", "b"].map(|k| crop.and_then(|c| int(c, k)).unwrap_or(0)));
    }
    g
}

/// FNV-1a, streamed: the snapshot's hash (`snapshot::hash`), stable across
/// builds.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn byte(&mut self, b: u8) {
        self.0 ^= u64::from(b);
        self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
    }
    fn str(&mut self, s: &str) {
        s.bytes().for_each(|b| self.byte(b));
    }
    fn num(&mut self, n: u64) {
        n.to_le_bytes().iter().for_each(|b| self.byte(*b));
    }
}

/// A run's own formatting as written, in a form PowerPoint's saves keep:
/// bold, italic, underline, strike, size, baseline, caps, typefaces,
/// colour and highlight. Not what a save rewrites (`lang`, `dirty`, `err`,
/// spell-check marks), and a "no" written out is the same as none.
fn run_key(rpr: Option<Node>) -> u64 {
    let mut h = Fnv::new();
    let Some(r) = rpr else {
        return h.0;
    };
    let on = |k: &str| matches!(r.attribute(k), Some("1" | "true"));
    let val = |k: &str, none: &[&str]| r.attribute(k).filter(|v| !none.contains(v));
    for (k, v) in [
        ("b", on("b").then_some("1")),
        ("i", on("i").then_some("1")),
        ("u", val("u", &["none"])),
        ("strike", val("strike", &["noStrike"])),
        ("sz", r.attribute("sz")),
        ("baseline", val("baseline", &["0"])),
        ("cap", val("cap", &["none"])),
    ] {
        if let Some(v) = v {
            h.str(k);
            h.byte(b'=');
            h.str(v);
            h.byte(0);
        }
    }
    for k in ["latin", "ea", "cs", "sym"] {
        if let Some(f) = child(r, k).and_then(|f| f.attribute("typeface")) {
            h.str(k);
            h.byte(b'=');
            h.str(f);
            h.byte(0);
        }
    }
    for k in ["solidFill", "highlight"] {
        let Some(c) = child(r, k).and_then(|f| f.children().find(|c| c.is_element())) else {
            continue;
        };
        let c = timing::clr_el(c);
        h.str(k);
        h.byte(b'=');
        h.str(&c.ty);
        for (a, v) in &c.attrs {
            h.str(a);
            h.byte(b'=');
            h.str(v);
        }
        for (m, v) in &c.mods {
            h.str(m);
            h.byte(b'=');
            h.str(v.as_deref().unwrap_or(""));
        }
        h.byte(0);
    }
    h.0
}

/// The text's run formatting as one number: per paragraph, each run's
/// `run_key` with its length in characters, neighbours of equal formatting
/// merged (PowerPoint splits and joins runs on a save), a field counted as
/// one character (PowerPoint writes a slide number's cached text anew).
fn format_digest<'a, 'i: 'a>(paras: impl Iterator<Item = Node<'a, 'i>>) -> u64 {
    let mut h = Fnv::new();
    for p in paras {
        h.byte(b'\n');
        let mut cur: Option<(u64, u64)> = None;
        for r in p.children().filter(|c| c.is_element()) {
            let len = match r.tag_name().name() {
                "r" => child(r, "t")
                    .and_then(|t| t.text())
                    .map_or(0, |t| t.chars().count() as u64),
                "fld" => 1,
                _ => continue,
            };
            if len == 0 {
                continue;
            }
            let key = run_key(child(r, "rPr"));
            cur = match cur {
                Some((k, n)) if k == key => Some((k, n + len)),
                Some((k, n)) => {
                    h.num(k);
                    h.num(n);
                    Some((key, len))
                }
                None => Some((key, len)),
            };
        }
        if let Some((k, n)) = cur {
            h.num(k);
            h.num(n);
        }
    }
    h.0
}

/// The paragraphs' own properties `deck_edit` sets, as one number: level,
/// alignment and bullet as each paragraph's `a:pPr` writes them; a level 0,
/// a left alignment or an empty `a:pPr` written out is the same as none
/// (PowerPoint's save drops an empty one). Spacing and indents are
/// `spacing_digest`'s.
fn para_digest<'a, 'i: 'a>(paras: impl Iterator<Item = Node<'a, 'i>>) -> u64 {
    let mut h = Fnv::new();
    for p in paras {
        h.byte(b'\n');
        let Some(ppr) = child(p, "pPr") else {
            continue;
        };
        if let Some(l) = ppr.attribute("lvl").filter(|l| *l != "0") {
            h.str("lvl=");
            h.str(l);
            h.byte(0);
        }
        if let Some(a) = ppr.attribute("algn").filter(|a| *a != "l") {
            h.str("algn=");
            h.str(a);
            h.byte(0);
        }
        match ParaProps::of(ppr).bullet {
            None => {}
            Some(Bullet::None) => h.str("buNone"),
            Some(Bullet::Char(c)) => {
                h.str("buChar=");
                h.str(&c);
            }
            Some(Bullet::Number(t)) => {
                h.str("buAutoNum=");
                h.str(&t);
            }
            Some(Bullet::Picture) => h.str("buBlip"),
        }
    }
    h.0
}

/// The paragraphs' own spacing and indents, as one number: `lnSpc`,
/// `spcBef` and `spcAft` as unit and value (`spcPct` or `spcPts`), `marL`
/// and `indent` as each paragraph's `a:pPr` writes them. A value is kept as
/// written (an explicit 0 can override an inherited indent), and a spacing
/// element without a readable value is none. Kept apart from `para_digest`
/// so a snapshot stored before it lacks the field rather than differing.
fn spacing_digest<'a, 'i: 'a>(paras: impl Iterator<Item = Node<'a, 'i>>) -> u64 {
    let mut h = Fnv::new();
    for p in paras {
        h.byte(b'\n');
        let Some(ppr) = child(p, "pPr") else {
            continue;
        };
        for k in ["marL", "indent"] {
            if let Some(v) = ppr.attribute(k) {
                h.str(k);
                h.byte(b'=');
                h.str(v.trim());
                h.byte(0);
            }
        }
        for k in ["lnSpc", "spcBef", "spcAft"] {
            let Some(s) = child(ppr, k) else {
                continue;
            };
            for unit in ["spcPct", "spcPts"] {
                if let Some(v) = child(s, unit).and_then(|u| u.attribute("val")) {
                    h.str(k);
                    h.byte(b'=');
                    h.str(unit);
                    h.byte(b':');
                    h.str(v.trim());
                    h.byte(0);
                }
            }
        }
    }
    h.0
}

/// A part's own background colour, if it says one.
fn background(csld: Node, colors: &Colors) -> Option<Option<Rgb>> {
    let bg = child(csld, "bg")?;
    if let Some(pr) = child(bg, "bgPr") {
        // A gradient or picture: no single colour to check against.
        return Some(colors.solid(pr));
    }
    let r = child(bg, "bgRef")?;
    Some(
        r.children()
            .filter(|c| c.is_element())
            .find_map(|c| colors.color(c)),
    )
}

struct Part {
    unlisted: usize,
    shapes: Vec<RawShape>,
    bg: Option<Option<Rgb>>,
    show_master: bool,
    name: String,
    map: Option<ClrMap>,
}

fn part(text: &str, colors: &Colors) -> Result<Part, String> {
    let doc = Document::parse(text).map_err(|e| format!("not XML: {e}"))?;
    part_of(&doc, colors)
}

/// `part` of a part already parsed: a slide's XML is parsed once.
fn part_of(doc: &Document, colors: &Colors) -> Result<Part, String> {
    let root = doc.root_element();
    let csld = child(root, "cSld").ok_or("no cSld")?;
    // A part's own colour mapping, when it overrides the master's.
    let map = path(root, &["clrMapOvr", "overrideClrMapping"])
        .or_else(|| child(root, "clrMap"))
        .map(clr_map);
    let local = Colors {
        theme: colors.theme,
        map: match &map {
            Some(m) if !m.is_empty() => m.clone(),
            _ => colors.map.clone(),
        },
    };
    let mut shapes = Vec::new();
    let unlisted = match child(csld, "spTree") {
        Some(tree) => raw_shapes(tree, Map::ID, &local, &mut shapes),
        None => 0,
    };
    Ok(Part {
        unlisted,
        shapes,
        bg: background(csld, &local),
        show_master: root.attribute("showMasterSp") != Some("0"),
        name: csld.attribute("name").unwrap_or("").to_string(),
        map,
    })
}

/// A placeholder on the layout (or master) that a slide's one inherits from.
fn matching<'a>(
    shapes: &'a [RawShape],
    ty: &str,
    idx: Option<u32>,
    by_type_only: bool,
) -> Option<&'a RawShape> {
    fn family(t: &str) -> &str {
        match t {
            "ctrTitle" | "title" => "title",
            "subTitle" | "obj" | "body" => "body",
            other => other,
        }
    }
    let phs = || shapes.iter().filter_map(|s| s.ph.as_ref().map(|p| (s, p)));
    if !by_type_only {
        if let Some(i) = idx {
            if let Some((s, _)) = phs().find(|(_, (_, pi))| *pi == Some(i)) {
                return Some(s);
            }
        }
    }
    phs()
        .find(|(_, (pt, _))| pt == ty)
        .or_else(|| phs().find(|(_, (pt, _))| family(pt) == family(ty)))
        .map(|(s, _)| s)
}

struct Master {
    shapes: Vec<RawShape>,
    bg: Option<Option<Rgb>>,
    title: ListStyle,
    body: ListStyle,
    other: ListStyle,
    map: ClrMap,
}

/// Everything read from the package, shared by its slides.
pub fn read(zip: &Zip, src: &dyn Source) -> Result<Deck, String> {
    read_in(&Zipped { zip, src }, None)
}

/// A part's text as the reader parses it: the points of each custom
/// geometry (`a:pathLst`'s content) blanked to spaces, byte for byte, so
/// every element keeps its place (`Shape::at`, Morph's ranges into the
/// text as written). Nothing the reader keeps is in them, and a drawing
/// placed as native shapes is mostly points: parsed, they took ten times
/// their text. Content that is not plain well-formed markup stays.
pub fn unpathed(text: &str) -> Cow<'_, str> {
    const OPEN: &str = "pathLst>";
    let b = text.as_bytes();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while let Some(i) = text[at..].find(OPEN).map(|i| i + at) {
        let end_open = i + OPEN.len();
        // `<pathLst>` or `<x:pathLst>`, never a closing tag.
        let start = text[..i].rfind('<');
        let ok = start.is_some_and(|st| {
            let name = &text[st + 1..i];
            !name.starts_with('/') && !name.contains(|c: char| c.is_whitespace() || c == '>')
        });
        if !ok {
            at = end_open;
            continue;
        }
        let prefix = &text[start.unwrap_or(0) + 1..i];
        let close = format!("</{prefix}pathLst>");
        let Some(c) = text[end_open..].find(&close).map(|c| c + end_open) else {
            break;
        };
        if plain_markup(&text[end_open..c]) {
            spans.push((end_open, c));
        }
        at = c + close.len();
    }
    if spans.iter().all(|(a, z)| z - a < 4096) {
        return Cow::Borrowed(text);
    }
    let mut out = b.to_vec();
    for (a, z) in spans {
        for x in &mut out[a..z] {
            if *x != b'\n' {
                *x = b' ';
            }
        }
    }
    // Only ASCII went in where the spans were.
    Cow::Owned(String::from_utf8(out).unwrap_or_else(|_| text.to_string()))
}

/// Elements and whitespace only, nested and closed in order, attribute
/// values quoted: what blanking can not turn from broken into readable.
fn plain_markup(s: &str) -> bool {
    let mut stack: Vec<&str> = Vec::new();
    let mut rest = s;
    loop {
        let Some(lt) = rest.find('<') else {
            return stack.is_empty() && rest.trim().is_empty();
        };
        if !rest[..lt].trim().is_empty() {
            return false;
        }
        let Some(gt) = rest[lt..].find('>').map(|g| g + lt) else {
            return false;
        };
        let tag = &rest[lt + 1..gt];
        if tag.contains('<') || tag.starts_with('!') || tag.starts_with('?') {
            return false;
        }
        if !tag.matches('"').count().is_multiple_of(2)
            || !tag.matches('\'').count().is_multiple_of(2)
        {
            return false;
        }
        if let Some(name) = tag.strip_prefix('/') {
            if stack.pop() != Some(name.trim()) {
                return false;
            }
        } else if !tag.ends_with('/') {
            let name = tag.split_whitespace().next().unwrap_or("");
            if name.is_empty() {
                return false;
            }
            stack.push(name);
        }
        rest = &rest[gt + 1..];
    }
}

/// `read` of any package's parts (an edit's `Pkg`).
pub fn read_parts(parts: &dyn Parts) -> Result<Deck, String> {
    read_in(parts, None)
}

/// One slide (by `p:sldId@id`) as `read` reads it, with its layout,
/// master, theme and the presentation's text defaults, and nothing of the
/// other slides: an edit asks this after each change instead of reading
/// the whole deck again. Its Morph shapes are always read (`read` keeps
/// them only where a Morph compares them). None: no such slide among the
/// first `SLIDES_MAX`.
pub fn read_slide(parts: &dyn Parts, id: u32) -> Result<Option<Slide>, String> {
    Ok(read_in(parts, Some(id))?.slides.pop())
}

/// The slides `ppt/presentation.xml` lists, as `read` takes them: id and
/// part, in the show's order (all of them; `read` reads `SLIDES_MAX`).
pub fn slide_parts(parts: &dyn Parts) -> Result<Vec<(u32, String)>, String> {
    let pres_part = "ppt/presentation.xml";
    let pres_text = parts.text(pres_part)?;
    let pres = Document::parse(&pres_text).map_err(|e| format!("presentation.xml: {e}"))?;
    Ok(listed_slides(parts, pres.root_element()))
}

fn listed_slides(parts: &dyn Parts, root: Node) -> Vec<(u32, String)> {
    let pres_rels = rels(parts, "ppt/presentation.xml");
    child(root, "sldIdLst")
        .map(|l| {
            children(l, "sldId")
                .filter_map(|s| {
                    let id = s.attribute("id").and_then(|v| v.parse().ok()).unwrap_or(0);
                    let part = pres_rels.get(s.attribute((NS_R, "id"))?)?.1.clone();
                    Some((id, part))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What Morph needs of one slide, as `read` gives it: whether it is
/// hidden, whether its transition is Morph, and its shapes as Morph
/// compares them (always read). None when `read` would fail on it.
pub struct MorphLook {
    pub hidden: bool,
    pub morph: bool,
    pub shapes: timing::morph::Shapes,
}

/// `MorphLook` of the slide part `slide_part`, from its XML and
/// relationships alone (no layout, master or theme is read).
pub fn morph_look(parts: &dyn Parts, slide_part: &str) -> Option<MorphLook> {
    let srels = rels(parts, slide_part);
    let too_large = parts
        .size(slide_part)
        .is_some_and(|size| size > timing::PART_MAX as u64);
    let laid_out = rel_of_kind(&srels, "slideLayout").is_some();
    if too_large {
        // `read`'s unread slide: shown, no transition.
        return Some(MorphLook {
            hidden: false,
            morph: false,
            shapes: timing::morph::Shapes::refused("part-too-large"),
        });
    }
    let text = match parts.text(slide_part) {
        Ok(t) => t,
        Err(_) if !laid_out => {
            return Some(MorphLook {
                hidden: false,
                morph: false,
                shapes: timing::morph::Shapes::refused("unreadable"),
            })
        }
        Err(_) => return None,
    };
    let parsed = unpathed(&text);
    let doc = match Document::parse(&parsed) {
        Ok(d) => d,
        Err(_) if !laid_out => {
            return Some(MorphLook {
                hidden: false,
                morph: false,
                shapes: timing::morph::Shapes::refused("unreadable"),
            })
        }
        Err(_) => return None,
    };
    let root = doc.root_element();
    let hidden = matches!(root.attribute("show"), Some("0" | "false"));
    // A slide without a layout is unread: no timeline, so no Morph.
    let morph = laid_out
        && timing::parse_sized(root, text.len())
            .transition
            .is_some_and(|t| t.kind == "morph");
    Some(MorphLook {
        hidden,
        morph,
        shapes: timing::morph::Shapes::of(root, &text, &raw_rels(parts, slide_part)),
    })
}

/// `read`, of every slide or of slide `only`.
fn read_in(parts: &dyn Parts, only: Option<u32>) -> Result<Deck, String> {
    let mut slides: Vec<Slide> = Vec::new();
    let mut deck = read_each_in(parts, only, &mut |_, s| {
        slides.push(s);
        // Morph's shapes are let go as the deck is read; one slide read
        // alone keeps its own.
        if only.is_none() {
            release_morph(&mut slides);
        }
        Ok(())
    })?;
    // The last slide shown is no slide's "shown before" past the end.
    if let Some(j) = slides
        .iter()
        .rposition(|s| !s.hidden)
        .filter(|_| only.is_none())
    {
        if !morph_needed(&slides, j) {
            if let Some(s) = slides.get_mut(j) {
                s.morph = timing::morph::Shapes::default();
            }
        }
    }
    deck.slides = slides;
    Ok(deck)
}

/// `read`, a slide at a time: `each` gets the deck read so far (no slides:
/// its size, embedded fonts, theme fonts) and each slide as `read` gives it,
/// with its Morph shapes always kept, and owns it: a caller that lets each
/// slide go holds one slide's model at a time, never the deck's. The deck
/// returned has no slides.
pub fn read_each(
    parts: &dyn Parts,
    each: &mut dyn FnMut(&Deck, Slide) -> Result<(), String>,
) -> Result<Deck, String> {
    read_each_in(parts, None, each)
}

fn read_each_in(
    parts: &dyn Parts,
    only: Option<u32>,
    each: &mut dyn FnMut(&Deck, Slide) -> Result<(), String>,
) -> Result<Deck, String> {
    let pres_part = "ppt/presentation.xml";
    let pres_text = parts.text(pres_part)?;
    let pres = Document::parse(&pres_text).map_err(|e| format!("presentation.xml: {e}"))?;
    let root = pres.root_element();
    let (w, h) = child(root, "sldSz")
        .map(|s| {
            (
                int(s, "cx").unwrap_or(12_192_000),
                int(s, "cy").unwrap_or(6_858_000),
            )
        })
        .unwrap_or((12_192_000, 6_858_000));
    let embedded: Vec<String> = child(root, "embeddedFontLst")
        .map(|l| {
            l.descendants()
                .filter(|n| n.tag_name().name() == "font")
                .filter_map(|n| n.attribute("typeface").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let empty_theme = Theme::default();
    let default_colors = Colors {
        theme: &empty_theme,
        map: ClrMap::new(),
    };
    let defaults = list_style(child(root, "defaultTextStyle"), &default_colors);
    let slide_parts = listed_slides(parts, root);

    let mut themes: HashMap<String, Theme> = HashMap::new();
    let mut masters: HashMap<String, Master> = HashMap::new();
    let mut layouts: HashMap<String, (String, Part)> = HashMap::new();
    let mut deck = Deck {
        w,
        h,
        embedded,
        more: slide_parts.len().saturating_sub(SLIDES_MAX),
        ..Deck::default()
    };

    for (i, (slide_id, slide_part)) in slide_parts.iter().take(SLIDES_MAX).enumerate() {
        if only.is_some_and(|o| o != *slide_id) {
            continue;
        }
        let srels = rels(parts, slide_part);
        // A slide that can't be read keeps its place: positions are the
        // show's order everywhere.
        let unread = |why: &str| Slide {
            n: i + 1,
            id: *slide_id,
            part: slide_part.clone(),
            unread: Some(why.to_string()),
            ..Slide::default()
        };
        // R21: a part over 4 MiB isn't handed to the XML parser.
        let too_large = parts
            .size(slide_part)
            .is_some_and(|size| size > timing::PART_MAX as u64);
        let Some(layout_part) = rel_of_kind(&srels, "slideLayout") else {
            let mut s = unread("it has no layout");
            // Morph reads the slide's shapes all the same (R34), and skips
            // it when it is hidden.
            s.morph = timing::morph::Shapes::refused(if too_large {
                "part-too-large"
            } else {
                "unreadable"
            });
            if !too_large {
                if let Ok(t) = parts.text(slide_part) {
                    if let Ok(doc) = Document::parse(&t) {
                        let root = doc.root_element();
                        s.hidden = matches!(root.attribute("show"), Some("0" | "false"));
                        s.morph = timing::morph::Shapes::of(root, &t, &raw_rels(parts, slide_part));
                    }
                }
            }
            each(&deck, s)?;
            continue;
        };
        if too_large {
            let mut s = unread("its XML is over 4 MiB");
            s.timeline.skipped = Some("part-too-large");
            s.morph = timing::morph::Shapes::refused("part-too-large");
            each(&deck, s)?;
            continue;
        }
        if !layouts.contains_key(&layout_part) {
            let lrels = rels(parts, &layout_part);
            let master_part = rel_of_kind(&lrels, "slideMaster").unwrap_or_default();
            if !masters.contains_key(&master_part) {
                let mrels = rels(parts, &master_part);
                let theme_part = rel_of_kind(&mrels, "theme").unwrap_or_default();
                let theme = themes
                    .entry(theme_part.clone())
                    .or_insert_with(|| {
                        parts
                            .text(&theme_part)
                            .map(|t| parse_theme(&t))
                            .unwrap_or_default()
                    })
                    .clone();
                let mtext = parts.text(&master_part)?;
                let mparsed = unpathed(&mtext);
                let mdoc = Document::parse(&mparsed).map_err(|e| format!("{master_part}: {e}"))?;
                let map = child(mdoc.root_element(), "clrMap")
                    .map(clr_map)
                    .unwrap_or_default();
                if deck.major.is_empty() {
                    deck.major = theme.major.clone();
                    deck.minor = theme.minor.clone();
                }
                let theme_ref: &Theme = themes.get(&theme_part).unwrap_or(&empty_theme);
                let colors = Colors {
                    theme: theme_ref,
                    map: map.clone(),
                };
                let p = part_of(&mdoc, &colors)?;
                let tx = child(mdoc.root_element(), "txStyles");
                masters.insert(
                    master_part.clone(),
                    Master {
                        shapes: p.shapes,
                        bg: p.bg,
                        title: list_style(tx.and_then(|t| child(t, "titleStyle")), &colors),
                        body: list_style(tx.and_then(|t| child(t, "bodyStyle")), &colors),
                        other: list_style(tx.and_then(|t| child(t, "otherStyle")), &colors),
                        map,
                    },
                );
            }
            let m = &masters[&master_part];
            let theme_part = rel_of_kind(&rels(parts, &master_part), "theme").unwrap_or_default();
            let colors = Colors {
                theme: themes.get(&theme_part).unwrap_or(&empty_theme),
                map: m.map.clone(),
            };
            let ltext = parts.text(&layout_part)?;
            layouts.insert(
                layout_part.clone(),
                (master_part, part(&unpathed(&ltext), &colors)?),
            );
        }
        let (master_part, layout) = &layouts[&layout_part];
        let master = &masters[master_part];
        let theme_part = rel_of_kind(&rels(parts, master_part), "theme").unwrap_or_default();
        let theme = themes.get(&theme_part).unwrap_or(&empty_theme);
        let base_map = layout
            .map
            .clone()
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| master.map.clone());
        let colors = Colors {
            theme,
            map: base_map,
        };
        let stext = parts.text(slide_part)?;
        let sparsed = unpathed(&stext);
        let sdoc = Document::parse(&sparsed).map_err(|e| format!("{slide_part}: {e}"))?;
        let hidden = matches!(sdoc.root_element().attribute("show"), Some("0" | "false"));
        let timeline = timing::parse_sized(sdoc.root_element(), stext.len());
        let morph =
            timing::morph::Shapes::of(sdoc.root_element(), &stext, &raw_rels(parts, slide_part));
        let slide_cid = slide_creation_id(sdoc.root_element());
        let (notes, notes_hash) = rel_of_kind(&srels, "notesSlide")
            .map(|p| notes_text(parts, &p))
            .unwrap_or_else(|| (String::new(), crate::snapshot::hash("")));
        let slide = part_of(&sdoc, &colors)?;
        drop(sdoc);
        let colors = Colors {
            theme,
            map: slide
                .map
                .clone()
                .filter(|m| !m.is_empty())
                .unwrap_or(colors.map.clone()),
        };
        let _ = &colors;

        let mut chrome = Vec::new();
        if slide.show_master {
            chrome.extend(
                layout
                    .shapes
                    .iter()
                    .filter(|s| s.ph.is_none() && s.kind != Kind::Group)
                    .filter_map(|s| s.rect),
            );
            if layout.show_master {
                chrome.extend(
                    master
                        .shapes
                        .iter()
                        .filter(|s| s.ph.is_none() && s.kind != Kind::Group)
                        .filter_map(|s| s.rect),
                );
            }
        }
        let bg = slide.bg.or(layout.bg).or(master.bg).flatten();

        let mut shapes = Vec::new();
        let lrels = link_rels(parts, slide_part);
        for s in &slide.shapes {
            let (lay, mas) = match &s.ph {
                Some((ty, idx)) => (
                    matching(&layout.shapes, ty, *idx, false),
                    matching(&master.shapes, ty, *idx, true),
                ),
                None => (None, None),
            };
            let rect = s
                .rect
                .or(lay.and_then(|l| l.rect))
                .or(mas.and_then(|m| m.rect));
            let txstyle = match s.ph.as_ref().map(|(t, _)| t.as_str()) {
                Some("title" | "ctrTitle") => &master.title,
                Some("dt" | "ftr" | "sldNum" | "hdr") => &master.other,
                Some(_) => &master.body,
                None => &master.other,
            };
            let is_title = matches!(
                s.ph.as_ref().map(|(t, _)| t.as_str()),
                Some("title" | "ctrTitle")
            );
            let mut paras = Vec::new();
            for (level, own_sp, (own_pp, own_indent), runs) in &s.paras {
                let lvl = level + 1;
                let mut chain = RunStyle::default();
                if let Some(st) = s.lst.get(&lvl) {
                    chain = chain.under(st);
                }
                // A shape's style colours its text unless the shape's own
                // list style does (PowerPoint's inserted shapes: `lt1`).
                if let Some(c) = &s.font_ref {
                    chain = chain.under(&RunStyle {
                        color: colors.color_of(c),
                        clr: Some(c.clone()),
                        ..RunStyle::default()
                    });
                }
                for ls in [
                    lay.map(|l| &l.lst),
                    mas.map(|m| &m.lst),
                    Some(txstyle),
                    Some(&defaults),
                ]
                .into_iter()
                .flatten()
                {
                    if let Some(st) = ls.get(&lvl) {
                        chain = chain.under(st);
                    }
                }
                let own_lst = s
                    .lst
                    .get(&lvl)
                    .is_some_and(|st| st.color.is_some() || st.clr.is_some());
                let own_look = own_pp.algn.is_some()
                    || runs.iter().any(|(_, r)| {
                        r.bold == Some(true) || r.italic == Some(true) || r.underline == Some(true)
                    });
                let runs: Vec<Run> = runs
                    .iter()
                    .map(|(text, own)| {
                        // The style's text colour, and one of the theme's.
                        let themed = s.font_ref.as_ref().is_some_and(|c| c.ty == "schemeClr")
                            && !own_lst
                            && own.color.is_none()
                            && own.clr.is_none();
                        let st = own.clone().under(&chain);
                        let font = st.font.unwrap_or_else(|| {
                            if is_title {
                                "+mj-lt".into()
                            } else {
                                "+mn-lt".into()
                            }
                        });
                        let font = match font.as_str() {
                            "+mj-lt" | "+mj-ea" | "+mj-cs" => theme.major.clone(),
                            "+mn-lt" | "+mn-ea" | "+mn-cs" => theme.minor.clone(),
                            _ => font,
                        };
                        Run {
                            text: text.clone(),
                            size: st.size.unwrap_or(18.0),
                            font,
                            color: st.color.or_else(|| colors.scheme("tx1")),
                            clr: st.clr.or_else(|| {
                                Some(Clr {
                                    ty: "schemeClr".into(),
                                    attrs: vec![("val".into(), "tx1".into())],
                                    mods: Vec::new(),
                                })
                            }),
                            bold: st.bold.unwrap_or(false),
                            italic: st.italic.unwrap_or(false),
                            underline: st.underline.unwrap_or(false),
                            themed,
                        }
                    })
                    .collect();
                let pp = own_pp.clone().under(&chain.pp);
                let spacing = own_sp.under(&chain.sp);
                // Where an inherited bullet comes from: the first list
                // style of the chain's order that says one.
                let says = |ls: Option<&ListStyle>| {
                    ls.and_then(|l| l.get(&lvl))
                        .is_some_and(|st| st.pp.bullet.is_some())
                };
                let bullet_from_placeholder =
                    !says(Some(&s.lst)) && (says(lay.map(|l| &l.lst)) || says(mas.map(|m| &m.lst)));
                paras.push(Para {
                    level: *level,
                    runs,
                    spacing,
                    bullet: pp.bullet.unwrap_or_default(),
                    bullet_own: own_pp.bullet.is_some(),
                    bullet_from_placeholder,
                    align: pp.algn.unwrap_or_else(|| "l".into()),
                    own_indent: *own_indent,
                    own_look,
                    indent: spacing.indent.unwrap_or(0),
                });
            }
            // The paint: its own, else its layout's or master's placeholder's;
            // a group fill takes its group's.
            let mut paint = s
                .paint
                .clone()
                .or_else(|| lay.and_then(|l| l.paint.clone()))
                .or_else(|| mas.and_then(|m| m.paint.clone()));
            if paint.as_ref().is_some_and(|p| p.name == "grpFill") {
                paint = s
                    .group
                    .and_then(|g| shapes.iter().rev().find(|x: &&Shape| x.id == g))
                    .and_then(|g| g.paint.clone());
            }
            let fill_clr = paint.as_ref().and_then(paint_clr);
            let kind = if s.kind == Kind::Text && !s.has_body && s.ph.is_none() {
                Kind::Line
            } else {
                s.kind
            };
            let (links, links_more, text_links, own_link) = links_of(&s.links, &lrels);
            shapes.push(Shape {
                id: s.id,
                name: s.name.clone(),
                kind,
                elem: s.elem,
                geom: s.geom.clone(),
                frame: s.frame,
                creation_id: s.creation_id.clone(),
                icon: s.icon.clone(),
                group: s.group,
                depth: s.depth,
                rot: s.rot,
                ph: s.ph.as_ref().map(|(t, _)| t.clone()),
                rect,
                paras,
                fill: fill_clr.as_ref().and_then(|c| colors.color_of(c)),
                fill_rgbs: paint
                    .as_ref()
                    .map(|p| {
                        paint_clrs(p)
                            .iter()
                            .filter_map(|c| colors.color_of(c))
                            .collect()
                    })
                    .unwrap_or_default(),
                fill_clr,
                paint,
                line_clr: s.line_clr.clone(),
                autofit: s.autofit || lay.is_some_and(|l| l.autofit),
                anchor: s
                    .anchor
                    .clone()
                    .or_else(|| lay.and_then(|l| l.anchor.clone()))
                    .or_else(|| mas.and_then(|m| m.anchor.clone()))
                    .unwrap_or_else(|| "t".into()),
                insets: {
                    let pick = |i: usize, d: i64| {
                        s.insets[i]
                            .or(lay.and_then(|l| l.insets[i]))
                            .or(mas.and_then(|m| m.insets[i]))
                            .unwrap_or(d)
                    };
                    (
                        pick(0, 91440),
                        pick(1, 45720),
                        pick(2, 91440),
                        pick(3, 45720),
                    )
                },
                flip: s.flip,
                vert: s
                    .vert
                    .as_deref()
                    .or(lay.and_then(|l| l.vert.as_deref()))
                    .or(mas.and_then(|m| m.vert.as_deref()))
                    .is_some_and(|v| v != "horz"),
                style_fill: s.style_fill.clone(),
                guard: {
                    let mut g = s.guard.clone();
                    // The blip's relationship id → the part, and its stamp.
                    if let Some(rid) = g.image.take() {
                        if let Some((_, part)) = srels.get(&rid) {
                            g.image_stamp = parts.stamp(part);
                            g.image = Some(part.clone());
                        }
                    }
                    g.text_links = Some(text_links);
                    g.link = Some(own_link);
                    g
                },
                links,
                links_more,
                at: s.at,
            });
        }
        let s = Slide {
            n: i + 1,
            id: *slide_id,
            part: slide_part.clone(),
            layout: layout.name.clone(),
            hidden,
            shapes,
            chrome,
            bg,
            notes,
            notes_hash,
            timeline,
            unlisted: slide.unlisted,
            unread: None,
            creation_id: slide_cid,
            palette: Palette {
                scheme: theme.hex.clone(),
                map: colors.map.clone(),
            },
            styles: theme.styles.clone(),
            states_cache: std::sync::OnceLock::new(),
            morph,
        };
        each(&deck, s)?;
    }
    Ok(deck)
}

fn is_morph(s: &Slide) -> bool {
    s.timeline
        .transition
        .as_ref()
        .is_some_and(|t| t.kind == "morph")
}

/// Whether slide `j`'s Morph shapes are read (R34): its transition is
/// Morph, or it is shown and a Morph slide follows before the next slide
/// shown (that one included).
fn morph_needed(slides: &[Slide], j: usize) -> bool {
    let Some(s) = slides.get(j) else {
        return false;
    };
    if is_morph(s) {
        return true;
    }
    if s.hidden {
        return false;
    }
    for t in slides.iter().skip(j + 1) {
        if is_morph(t) {
            return true;
        }
        if !t.hidden {
            break;
        }
    }
    false
}

/// Called as each slide is read: keeps Morph's shapes (up to 500 a slide)
/// only where a Morph compares them, so a deck holds them for its Morph
/// slides, the slides shown before those, and the last slide shown.
fn release_morph(slides: &mut [Slide]) {
    let Some(i) = slides.len().checked_sub(1) else {
        return;
    };
    let drop = match slides.get(i) {
        Some(s) if s.hidden => Some(i),
        // A slide shown: the slide shown before it is no later slide's.
        Some(_) => slides
            .get(..i)
            .and_then(|b| b.iter().rposition(|s| !s.hidden)),
        None => None,
    };
    if let Some(j) = drop.filter(|&j| !morph_needed(slides, j)) {
        if let Some(s) = slides.get_mut(j) {
            s.morph = timing::morph::Shapes::default();
        }
    }
}

/// The speaker notes: the notes slide's body placeholder, paragraph by
/// paragraph, capped at `NOTES_MAX` characters; and the whole text's hash.
fn notes_text(parts: &dyn Parts, part: &str) -> (String, u64) {
    let none = || (String::new(), crate::snapshot::hash(""));
    let Ok(text) = parts.text(part) else {
        return none();
    };
    let Ok(doc) = Document::parse(&text) else {
        return none();
    };
    let body = doc.descendants().find(|n| {
        n.tag_name().name() == "sp"
            && path(*n, &["nvSpPr", "nvPr", "ph"]).and_then(|p| p.attribute("type")) == Some("body")
    });
    let Some(tx) = body.and_then(|b| child(b, "txBody")) else {
        return none();
    };
    let paras: Vec<String> = children(tx, "p")
        .map(|p| {
            p.descendants()
                .filter(|d| d.tag_name().name() == "t")
                .filter_map(|t| t.text())
                .collect::<String>()
        })
        .collect();
    let all = paras.join("\n").trim().to_string();
    let h = crate::snapshot::hash(&all);
    if all.chars().count() > NOTES_MAX {
        (all.chars().take(NOTES_MAX).collect(), h)
    } else {
        (all, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line spacing's percentage goes with the level that decides it: a
    /// paragraph with none takes its list style's 90%; one in points has
    /// no percentage, whatever the list style says.
    #[test]
    fn line_spacing_percent_resolves_with_its_level() {
        let a = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
        let parse = |x: String| {
            let d = Document::parse(&x).unwrap();
            Spacing::of(d.root_element())
        };
        let list = parse(format!(
            r#"<a:lvl1pPr {a}><a:lnSpc><a:spcPct val="90000"/></a:lnSpc></a:lvl1pPr>"#
        ));
        let bare = parse(format!(r#"<a:pPr {a}/>"#)).under(&list);
        assert_eq!(
            (bare.ln_spc, bare.ln_pct),
            (Some(Spacing::PERCENT), Some(90_000))
        );
        let pts = parse(format!(
            r#"<a:pPr {a}><a:lnSpc><a:spcPts val="2400"/></a:lnSpc></a:pPr>"#
        ))
        .under(&list);
        assert_eq!((pts.ln_spc, pts.ln_pct), (Some(2400), None));
    }

    #[test]
    fn targets_resolve_against_their_part() {
        assert_eq!(
            resolve("ppt/slides/slide1.xml", "../slideLayouts/slideLayout2.xml"),
            "ppt/slideLayouts/slideLayout2.xml"
        );
        assert_eq!(
            resolve("ppt/presentation.xml", "slides/slide3.xml"),
            "ppt/slides/slide3.xml"
        );
        assert_eq!(
            resolve("ppt/slides/slide1.xml", "/ppt/media/a.png"),
            "ppt/media/a.png"
        );
        assert_eq!(
            rels_name("ppt/slides/slide1.xml"),
            "ppt/slides/_rels/slide1.xml.rels"
        );
    }

    #[test]
    fn contrast_is_wcag() {
        let black = Rgb(0, 0, 0);
        let white = Rgb(255, 255, 255);
        assert!((black.contrast(white) - 21.0).abs() < 0.01);
        assert!((Rgb(0x77, 0x77, 0x77).contrast(white) - 4.48).abs() < 0.02);
    }

    #[test]
    fn luminance_modifiers_darken_and_lighten() {
        let theme = Theme {
            hex: HashMap::from([("accent1".to_string(), "4472C4".to_string())]),
            ..Theme::default()
        };
        let colors = Colors {
            theme: &theme,
            map: ClrMap::new(),
        };
        let doc = Document::parse(
            r#"<a:schemeClr xmlns:a="x" val="accent1"><a:lumMod val="50000"/></a:schemeClr>"#,
        )
        .unwrap();
        let dark = colors.color(doc.root_element()).unwrap();
        assert!(dark.luminance() < Rgb(0x44, 0x72, 0xC4).luminance());
    }

    #[test]
    fn a_shape_keeps_its_id_name_and_creation_id() {
        let doc = Document::parse(
            r#"<p:nvSpPr xmlns:p="p" xmlns:a="a" xmlns:a16="x"><p:cNvPr id="7" name="Chart 3"><a:extLst><a:ext uri="{FF2B5EF4}"><a16:creationId id="{A1B2-C3}"/></a:ext></a:extLst></p:cNvPr></p:nvSpPr>"#,
        )
        .unwrap();
        let (id, name, cid) = identity(Some(doc.root_element()));
        assert_eq!(
            (id, name.as_str(), cid.as_deref()),
            (7, "Chart 3", Some("{A1B2-C3}"))
        );
    }

    #[test]
    fn a_slide_creation_id_is_read_where_powerpoint_writes_it() {
        let src = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/timing/decks/paragraphs.pptx"
        ))
        .unwrap();
        let z = Zip::open(&src).unwrap();
        assert_eq!(read(&z, &src).unwrap().slides[0].creation_id, None);
        // As PowerPoint saves it: after p:spTree, in p:cSld's own extLst.
        let ext = |v: &str| {
            format!(
                r#"<p:extLst><p:ext uri="{{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}}"><p14:creationId xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" val="{v}"/></p:ext></p:extLst>"#
            )
        };
        let with = |xml: String| {
            let mut w = crate::zip::Writer::new();
            for e in &z.entries {
                let b = if e.name == "ppt/slides/slide1.xml" {
                    xml.clone().into_bytes()
                } else {
                    z.read(&src, &e.name).unwrap()
                };
                w.deflated(&e.name, &b).unwrap();
            }
            let out = w.finish();
            let z2 = Zip::open(&out).unwrap();
            read(&z2, &out).unwrap().slides[0].creation_id.clone()
        };
        let xml = z.read_text(&src, "ppt/slides/slide1.xml").unwrap();
        assert!(xml.contains("</p:spTree></p:cSld>"));
        let in_csld = xml.replace(
            "</p:spTree></p:cSld>",
            &format!("</p:spTree>{}</p:cSld>", ext("395608555")),
        );
        assert_eq!(with(in_csld.clone()).as_deref(), Some("395608555"));
        // The second place: p:sld's own extLst.
        let end = xml.rfind("</p:sld>").unwrap();
        let in_sld = format!("{}{}</p:sld>", &xml[..end], ext("7"));
        assert_eq!(with(in_sld).as_deref(), Some("7"));
        // Both: PowerPoint's place wins.
        let end = in_csld.rfind("</p:sld>").unwrap();
        let both = format!("{}{}</p:sld>", &in_csld[..end], ext("7"));
        assert_eq!(with(both).as_deref(), Some("395608555"));
    }

    #[test]
    fn slides_keep_their_ids_parts_and_notes() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/decks/agent-h1.pptx"
        ))
        .unwrap();
        let z = Zip::open(&bytes).unwrap();
        let deck = read(&z, &bytes).unwrap();
        assert!(deck
            .slides
            .iter()
            .all(|s| s.id >= 256 && s.part.starts_with("ppt/slides/")));
        assert!(deck.slides.iter().any(|s| !s.notes.is_empty()));
        assert!(deck
            .slides
            .iter()
            .all(|s| s.notes.chars().count() <= NOTES_MAX));
        let ids: Vec<u32> = deck.slides[0].shapes.iter().map(|s| s.id).collect();
        assert!(ids.iter().all(|i| *i > 1), "{ids:?}");
    }
}
