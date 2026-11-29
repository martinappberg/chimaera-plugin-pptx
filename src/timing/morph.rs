//! Which shapes Morph pairs between two slides: the timing contract's R34,
//! read from the two slide parts alone, so `deck_read`, the deck checker
//! and Chimaera's viewer name the same pairs. Pure, capped, never panics.
//!
//! What PowerPoint's own films show (the contract cites each experiment):
//! a `!!` name pairs two shapes whatever they are; otherwise only shapes of
//! one kind and one content pair, the same look before any other, and
//! among equals the pairing with the least total squared distance between
//! centres. Plain names, shape ids and creation ids decide nothing.

use std::collections::{HashMap, HashSet};

use roxmltree::Node;

use super::{alternate, element_text_untrimmed, int, spid, NS_MC, NS_PML, PART_MAX};

/// Top-level shapes taking part (a valid id not seen before); past it the
/// slide's shapes are not read and its Morph fades (`too-many-shapes`).
pub const SHAPES_MAX: usize = 500;
/// Group levels below a top-level shape whose members count in its content.
pub const DEPTH_MAX: usize = 8;
/// Members of one group that count in its content (the first, in order).
pub const MEMBERS_MAX: usize = 256;
/// Shapes on either side of one candidate set matched exactly; a larger
/// set is matched nearest first.
pub const EXACT_MAX: usize = 8;

const NS_A: [&str; 2] = [
    "http://schemas.openxmlformats.org/drawingml/2006/main",
    "http://purl.oclc.org/ooxml/drawingml/main",
];
const NS_R: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];
const SHAPES: [&str; 5] = ["sp", "pic", "cxnSp", "grpSp", "graphicFrame"];
const NV: [&str; 5] = [
    "nvSpPr",
    "nvPicPr",
    "nvCxnSpPr",
    "nvGrpSpPr",
    "nvGraphicFramePr",
];

fn in_ns(n: Node, set: &[&str]) -> bool {
    n.is_element() && n.tag_name().namespace().is_some_and(|ns| set.contains(&ns))
}
fn is_p(n: Node, local: &str) -> bool {
    in_ns(n, &NS_PML) && n.tag_name().name() == local
}
fn is_a(n: Node, local: &str) -> bool {
    in_ns(n, &NS_A) && n.tag_name().name() == local
}
fn child_p<'a, 'i>(n: Node<'a, 'i>, local: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is_p(*c, local))
}
fn child_a<'a, 'i>(n: Node<'a, 'i>, local: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is_a(*c, local))
}
fn is_shape(n: Node) -> bool {
    in_ns(n, &NS_PML) && SHAPES.contains(&n.tag_name().name())
}

/// The element children of `n`, each `mc:AlternateContent` replaced by
/// the children of the branch R13 chooses.
fn resolved<'a, 'i>(n: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    let mut out = Vec::new();
    for c in n.children().filter(|c| c.is_element()) {
        if c.tag_name().name() == "AlternateContent" && c.tag_name().namespace() == Some(NS_MC) {
            if let Some(b) = alternate(c) {
                out.extend(b.children().filter(|k| k.is_element()));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A text's digest: two 64-bit lanes and its length in bytes. Equal texts
/// give equal digests, so a slide's source need not be kept; at least as
/// strong as the viewer's (two 32-bit lanes and the length), as R34 asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Digest(u64, u64, u64);

struct Hasher(u64, u64, u64);

impl Hasher {
    fn new() -> Hasher {
        Hasher(0xcbf2_9ce4_8422_2325, 0x9e37_79b9_7f4a_7c15, 0)
    }
    fn feed(&mut self, s: &[u8]) {
        for &c in s {
            self.0 = (self.0 ^ u64::from(c)).wrapping_mul(0x0000_0100_0000_01b3);
            self.1 = (self.1 ^ u64::from(c))
                .wrapping_mul(0xff51_afd7_ed55_8ccd)
                .rotate_left(31);
        }
        self.2 = self.2.wrapping_add(s.len() as u64);
    }
    /// A length-prefixed field: no field's text can read as the next one's.
    fn field(&mut self, s: &[u8]) {
        self.feed(&(s.len() as u64).to_le_bytes());
        self.feed(s);
    }
    fn digest(&mut self, d: Digest) {
        for v in [d.0, d.1, d.2] {
            self.feed(&v.to_le_bytes());
        }
    }
    fn finish(&self) -> Digest {
        Digest(self.0, self.1, self.2)
    }
}

fn digest_of(s: &str) -> Digest {
    let mut h = Hasher::new();
    h.feed(s.as_bytes());
    h.finish()
}

/// A top-level shape as Morph compares it.
#[derive(Debug, Clone, PartialEq)]
pub struct MorphShape {
    /// Its `p:cNvPr@id` (R3), as written.
    pub id: String,
    /// Where its element starts in its slide part (bytes): what ties it to
    /// the slide's other readings of the same shape.
    pub at: usize,
    /// Its name starts with `!!`.
    pub bang: bool,
    name: Digest,
    /// Its element and geometry.
    kind: Digest,
    /// Its words, image or group members.
    content: Digest,
    /// Its own source without its non-visual element and its `xfrm`.
    look: Digest,
    /// Twice its centre, in EMU (exact integers).
    cx2: i64,
    cy2: i64,
}

/// A slide's shapes in draw order, or why they weren't read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shapes {
    pub shapes: Vec<MorphShape>,
    /// `part-too-large`, `unreadable` or `too-many-shapes`: the Morph then
    /// has no pairs, and the viewer plays it as a fade.
    pub refused: Option<&'static str>,
}

impl Shapes {
    pub fn refused(why: &'static str) -> Shapes {
        Shapes {
            shapes: Vec::new(),
            refused: Some(why),
        }
    }

    /// A slide part's shapes from its text (`rels`: its relationships,
    /// id → target as written).
    pub fn of_text(xml: &str, rels: &HashMap<String, String>) -> Shapes {
        if xml.len() > PART_MAX {
            return Shapes::refused("part-too-large");
        }
        match roxmltree::Document::parse(xml) {
            Ok(doc) => Shapes::of(doc.root_element(), xml, rels),
            Err(_) => Shapes::refused("unreadable"),
        }
    }

    /// A slide part's top-level shapes, in draw order, from its root
    /// element and the text it was parsed from.
    pub fn of(root: Node, xml: &str, rels: &HashMap<String, String>) -> Shapes {
        if xml.len() > PART_MAX {
            return Shapes::refused("part-too-large");
        }
        let tree = root
            .children()
            .find(|c| is_p(*c, "cSld"))
            .and_then(|c| child_p(c, "spTree"));
        let Some(tree) = tree else {
            return Shapes::default();
        };
        let mut out = Shapes::default();
        let mut seen: HashSet<String> = HashSet::new();
        for el in resolved(tree) {
            if !is_shape(el) {
                continue;
            }
            let nv = el
                .children()
                .find(|c| in_ns(*c, &NS_PML) && NV.contains(&c.tag_name().name()));
            let pr = nv.and_then(|n| child_p(n, "cNvPr"));
            let (Some(nv), Some(pr)) = (nv, pr) else {
                continue;
            };
            // A shape without an id of its own, or with one an earlier
            // shape took, takes no part: nothing could name it.
            let Some(id) = spid(pr.attribute("id")) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            if out.shapes.len() >= SHAPES_MAX {
                return Shapes::refused("too-many-shapes");
            }
            let xf = xfrm_of(el);
            let name = pr.attribute("name").unwrap_or("");
            let num = |n: Option<Node>, a: &str| n.and_then(|n| int(n.attribute(a))).unwrap_or(0);
            let off = xf.and_then(|x| child_a(x, "off"));
            let ext = xf.and_then(|x| child_a(x, "ext"));
            out.shapes.push(MorphShape {
                id,
                at: el.range().start,
                bang: name.starts_with("!!"),
                name: digest_of(name),
                kind: kind_of(el),
                content: content_of(el, rels, 0),
                look: look_of(el, nv, xf, xml),
                cx2: 2 * num(off, "x") + num(ext, "cx"),
                cy2: 2 * num(off, "y") + num(ext, "cy"),
            });
        }
        out
    }
}

/// A shape's own `xfrm`: a graphic frame's `p:xfrm`, else the first
/// `a:xfrm` of its `p:spPr` (`p:grpSpPr` for a group).
fn xfrm_of<'a, 'i>(el: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    match el.tag_name().name() {
        "graphicFrame" => child_p(el, "xfrm"),
        "grpSp" => child_p(el, "grpSpPr").and_then(|p| child_a(p, "xfrm")),
        _ => child_p(el, "spPr").and_then(|p| child_a(p, "xfrm")),
    }
}

/// The look: the shape's source with its non-visual element and its own
/// `xfrm` cut out, compared as written (nothing normalised).
fn look_of(el: Node, nv: Node, xf: Option<Node>, xml: &str) -> Digest {
    let whole = el.range();
    let mut cuts = vec![nv.range()];
    cuts.extend(xf.map(|x| x.range()));
    cuts.sort_by_key(|r| r.start);
    let mut h = Hasher::new();
    let mut at = whole.start;
    for c in cuts {
        h.feed(xml.get(at..c.start).unwrap_or("").as_bytes());
        at = at.max(c.end);
    }
    h.feed(xml.get(at..whole.end).unwrap_or("").as_bytes());
    h.finish()
}

/// What must be equal for two shapes to pair without a `!!` name: the
/// element and, for a shape or connector, its geometry; for a graphic
/// frame, its graphic data's `uri`.
fn kind_of(el: Node) -> Digest {
    let local = el.tag_name().name();
    let mut h = Hasher::new();
    h.field(local.as_bytes());
    match local {
        "sp" | "cxnSp" => {
            let pr = child_p(el, "spPr");
            if let Some(g) = pr.and_then(|p| child_a(p, "prstGeom")) {
                h.field(b"prst");
                h.field(g.attribute("prst").unwrap_or("").as_bytes());
            } else if pr.and_then(|p| child_a(p, "custGeom")).is_some() {
                h.field(b"custom");
            } else {
                // No geometry of its own (a placeholder): a shape draws as
                // a rectangle, a connector as a line.
                h.field(b"prst");
                h.field(if local == "sp" { b"rect" } else { b"line" });
            }
        }
        "graphicFrame" => {
            let uri = child_a(el, "graphic")
                .and_then(|g| child_a(g, "graphicData"))
                .and_then(|d| d.attribute("uri"))
                .unwrap_or("");
            h.field(uri.as_bytes());
        }
        _ => {}
    }
    h.finish()
}

/// A shape's words: each paragraph's runs and fields, a line break a
/// vertical tab, paragraphs joined by a line feed; nothing when every
/// paragraph is empty.
fn words(el: Node) -> String {
    let Some(body) = child_p(el, "txBody") else {
        return String::new();
    };
    let mut lines: Vec<String> = Vec::new();
    let mut any = false;
    for p in body.children().filter(|c| is_a(*c, "p")) {
        let mut line = String::new();
        for r in p.children() {
            if is_a(r, "br") {
                line.push('\u{b}');
            } else if is_a(r, "r") || is_a(r, "fld") {
                if let Some(t) = child_a(r, "t") {
                    line.push_str(&element_text_untrimmed(t));
                }
            }
        }
        any |= !line.is_empty();
        lines.push(line);
    }
    if any {
        lines.join("\n")
    } else {
        String::new()
    }
}

/// The image a picture shows: its blip's `r:embed` relationship's target.
fn image<'r>(el: Node, rels: &'r HashMap<String, String>) -> &'r str {
    let Some(blip) = child_p(el, "blipFill").and_then(|f| child_a(f, "blip")) else {
        return "";
    };
    blip.attributes()
        .find(|a| a.name() == "embed" && a.namespace().is_some_and(|ns| NS_R.contains(&ns)))
        .and_then(|a| rels.get(a.value()))
        .map_or("", String::as_str)
}

/// A shape's content: its words, its image, or its group's members (each
/// member's kind and content, the first `MEMBERS_MAX`; none past
/// `DEPTH_MAX` levels). Recursion is bounded by `DEPTH_MAX`.
fn content_of(el: Node, rels: &HashMap<String, String>, depth: usize) -> Digest {
    match el.tag_name().name() {
        "sp" => digest_of(&words(el)),
        "pic" => digest_of(image(el, rels)),
        "grpSp" if depth < DEPTH_MAX => {
            let mut h = Hasher::new();
            for c in resolved(el)
                .into_iter()
                .filter(|c| is_shape(*c))
                .take(MEMBERS_MAX)
            {
                h.digest(kind_of(c));
                h.digest(content_of(c, rels, depth + 1));
            }
            h.finish()
        }
        _ => digest_of(""),
    }
}

/// The pass that made a pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Both named the same `!!` name.
    Name,
    /// Same kind, content and look.
    Look,
    /// Same kind and content; the look changes.
    Kind,
}

impl Rule {
    pub fn word(self) -> &'static str {
        match self {
            Rule::Name => "name",
            Rule::Look => "look",
            Rule::Kind => "kind",
        }
    }
}

/// The pairs of one Morph, as indices into the two `Shapes`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pairs {
    /// (on the slide before, on this slide, rule), in this slide's draw order.
    pub pairs: Vec<(usize, usize, Rule)>,
    /// Shapes of the slide before with no partner (they fade out).
    pub leave: Vec<usize>,
    /// Shapes of this slide with no partner (they fade in).
    pub arrive: Vec<usize>,
    /// Either slide was refused (the slide before checked first): no pairs.
    pub approximate: Option<&'static str>,
}

/// Squared distance between two doubled centres, exact.
fn far(a: &MorphShape, b: &MorphShape) -> i128 {
    let dx = i128::from(a.cx2) - i128::from(b.cx2);
    let dy = i128::from(a.cy2) - i128::from(b.cy2);
    dx * dx + dy * dy
}

/// The exact assignment's search: each source in order picks a target in
/// draw order, then none; the first strictly best total is kept.
struct Walk {
    cost: Vec<Vec<i128>>,
    targets: usize,
    n: usize,
    best: Option<i128>,
    best_pick: Vec<Option<usize>>,
    pick: Vec<Option<usize>>,
    used: Vec<bool>,
}

impl Walk {
    fn walk(&mut self, s: usize, total: i128, paired: usize) {
        if self.best.is_some_and(|b| total >= b) {
            return;
        }
        let Some(row) = self.cost.get(s) else {
            if paired == self.n {
                self.best = Some(total);
                self.best_pick = self.pick.clone();
            }
            return;
        };
        let row = row.clone();
        for (t, c) in row.iter().enumerate().take(self.targets) {
            if self.used.get(t).copied().unwrap_or(true) {
                continue;
            }
            self.used[t] = true;
            self.pick.push(Some(t));
            self.walk(s + 1, total + c, paired + 1);
            self.pick.pop();
            self.used[t] = false;
        }
        // Staying unpaired, only while the sources left can still fill
        // every pair.
        if self.cost.len() - s > self.n.saturating_sub(paired) {
            self.pick.push(None);
            self.walk(s + 1, total, paired);
            self.pick.pop();
        }
    }
}

/// One-to-one pairs between `src` (the slide before) and `dst` (this
/// slide), as many as the smaller holds: the least total squared distance,
/// ties to the first in the order that lists each source's choice (targets
/// in draw order, then none). Past `EXACT_MAX` on either side: nearest
/// pair first, ties to the earlier source, then target.
fn assign(src: &[&MorphShape], dst: &[&MorphShape]) -> Vec<(usize, usize)> {
    let n = src.len().min(dst.len());
    if n == 0 {
        return Vec::new();
    }
    if src.len() > EXACT_MAX || dst.len() > EXACT_MAX {
        let mut all: Vec<(i128, usize, usize)> = Vec::with_capacity(src.len() * dst.len());
        for (s, a) in src.iter().enumerate() {
            for (t, b) in dst.iter().enumerate() {
                all.push((far(a, b), s, t));
            }
        }
        all.sort_unstable();
        let mut used_s = vec![false; src.len()];
        let mut used_t = vec![false; dst.len()];
        let mut out = Vec::with_capacity(n);
        for (_, s, t) in all {
            if used_s[s] || used_t[t] {
                continue;
            }
            used_s[s] = true;
            used_t[t] = true;
            out.push((s, t));
            if out.len() == n {
                break;
            }
        }
        out.sort_unstable();
        return out;
    }
    let mut w = Walk {
        cost: src
            .iter()
            .map(|a| dst.iter().map(|b| far(a, b)).collect())
            .collect(),
        targets: dst.len(),
        n,
        best: None,
        best_pick: Vec::new(),
        pick: Vec::with_capacity(src.len()),
        used: vec![false; dst.len()],
    };
    w.walk(0, 0, 0);
    w.best_pick
        .iter()
        .enumerate()
        .filter_map(|(s, t)| t.map(|t| (s, t)))
        .collect()
}

type Key = (Digest, Digest, Digest);

/// One pass over the shapes not yet paired: candidate sets by key, each
/// assigned on its own (sets share no shape, so their order is free).
fn pass(
    prev: &[MorphShape],
    cur: &[MorphShape],
    from: &mut [Option<(usize, Rule)>],
    taken: &mut [bool],
    rule: Rule,
    key: fn(&MorphShape) -> Option<Key>,
) {
    let mut sets: HashMap<Key, (Vec<usize>, Vec<usize>)> = HashMap::new();
    for (i, s) in cur.iter().enumerate() {
        if from.get(i).is_some_and(|f| f.is_none()) {
            if let Some(k) = key(s) {
                sets.entry(k).or_default().1.push(i);
            }
        }
    }
    for (i, s) in prev.iter().enumerate() {
        if !taken.get(i).copied().unwrap_or(true) {
            if let Some(set) = key(s).and_then(|k| sets.get_mut(&k)) {
                set.0.push(i);
            }
        }
    }
    for (src, dst) in sets.into_values() {
        let a: Vec<&MorphShape> = src.iter().filter_map(|&i| prev.get(i)).collect();
        let b: Vec<&MorphShape> = dst.iter().filter_map(|&i| cur.get(i)).collect();
        for (s, t) in assign(&a, &b) {
            if let (Some(&ps), Some(&ct)) = (src.get(s), dst.get(t)) {
                if let (Some(f), Some(tk)) = (from.get_mut(ct), taken.get_mut(ps)) {
                    *f = Some((ps, rule));
                    *tk = true;
                }
            }
        }
    }
}

/// R34: the pairs between the slide shown before (`prev`) and this one.
pub fn pairs(prev: &Shapes, cur: &Shapes) -> Pairs {
    if let Some(why) = prev.refused.or(cur.refused) {
        return Pairs {
            approximate: Some(why),
            ..Pairs::default()
        };
    }
    let (p, c) = (&prev.shapes, &cur.shapes);
    let mut from: Vec<Option<(usize, Rule)>> = vec![None; c.len()];
    let mut taken = vec![false; p.len()];
    pass(p, c, &mut from, &mut taken, Rule::Name, |s| {
        s.bang
            .then_some((s.name, Digest::default(), Digest::default()))
    });
    // A `!!` shape pairs with its own name or with nothing.
    pass(p, c, &mut from, &mut taken, Rule::Look, |s| {
        (!s.bang).then_some((s.kind, s.content, s.look))
    });
    pass(p, c, &mut from, &mut taken, Rule::Kind, |s| {
        (!s.bang).then_some((s.kind, s.content, Digest::default()))
    });
    let mut out = Pairs::default();
    for (i, f) in from.iter().enumerate() {
        match f {
            Some((j, r)) => out.pairs.push((*j, i, *r)),
            None => out.arrive.push(i),
        }
    }
    out.leave = (0..p.len())
        .filter(|i| !taken.get(*i).copied().unwrap_or(false))
        .collect();
    out
}
