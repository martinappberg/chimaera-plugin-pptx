//! The pass over the SVG's source before usvg resolves it.
//!
//! usvg hands back a clean tree and says nothing about what it left out,
//! and it forgets what an element was called. So this pass (1) refuses
//! input over the limits before any expensive work, (2) counts what usvg
//! will drop without a word, (3) gives every drawable element an id, so a
//! node in usvg's tree can be traced back to the label, title or id the SVG
//! gave it, and (4) marks `currentColor` (see `paint::SENTINEL`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::paint::SENTINEL_CSS;
use crate::Limits;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// Elements usvg reads. Any other element in the SVG namespace is dropped
/// by it silently (and `foreignObject` is one of those).
const KNOWN: &[&str] = &[
    "a",
    "circle",
    "clipPath",
    "defs",
    "ellipse",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feImage",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
    "filter",
    "g",
    "image",
    "line",
    "linearGradient",
    "marker",
    "mask",
    "path",
    "pattern",
    "polygon",
    "polyline",
    "radialGradient",
    "rect",
    "stop",
    "style",
    "svg",
    "switch",
    "symbol",
    "text",
    "textPath",
    "tref",
    "tspan",
    "use",
];
/// Elements that draw nothing and lose nothing when skipped.
const QUIET: &[&str] = &[
    "title",
    "desc",
    "metadata",
    "script",
    "animate",
    "animateTransform",
    "animateMotion",
    "set",
    "mpath",
    "view",
    "cursor",
    "font",
    "font-face",
    "glyph",
    "missing-glyph",
    "hkern",
    "vkern",
    "font-face-src",
    "font-face-uri",
    "font-face-format",
    "font-face-name",
    "color-profile",
    "solidcolor",
    "namedview",
];
/// Elements that get an id so the converter can name what they become.
const NAMED: &[&str] = &[
    "g", "svg", "a", "switch", "use", "path", "rect", "circle", "ellipse", "line", "polyline",
    "polygon", "image", "text",
];

#[derive(Debug, Clone, Default)]
pub(crate) struct Named {
    /// A label meant for people: `data-name`, `data-part` (what the
    /// schematic-figure engine calls a part), Inkscape's label, `aria-label`
    /// or a `<title>` child.
    pub label: Option<String>,
    /// The id the SVG itself gave the element.
    pub orig: Option<String>,
    pub tag: String,
    /// A `<rect>`'s corner radii as written.
    pub round: Round,
}

/// What a `<rect>` says about its corners.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) enum Round {
    #[default]
    No,
    /// `rx` and `ry` in user units, as given (either may be absent).
    Radius(Option<f64>, Option<f64>),
    /// Set in a way this pass does not read (a percentage, CSS).
    Unknown,
}

fn round_of(n: roxmltree::Node) -> Round {
    let read = |name: &str| -> Result<Option<f64>, ()> {
        match n.attribute(name) {
            None => Ok(None),
            Some(v) => {
                let v = v.trim();
                let v = v.strip_suffix("px").unwrap_or(v);
                match v.parse::<f64>() {
                    Ok(x) if x.is_finite() && x >= 0.0 => Ok(Some(x)),
                    _ => Err(()),
                }
            }
        }
    };
    if n.attribute("style")
        .is_some_and(|s| s.contains("rx") || s.contains("ry"))
    {
        return Round::Unknown;
    }
    match (read("rx"), read("ry")) {
        (Ok(None), Ok(None)) => Round::No,
        (Ok(rx), Ok(ry)) => Round::Radius(rx, ry),
        _ => Round::Unknown,
    }
}

#[derive(Debug, Default)]
pub(crate) struct Names {
    map: HashMap<String, Named>,
    /// The root's own title, for the figure's name.
    pub title: Option<String>,
}

impl Names {
    /// What the SVG calls the element with this id in the prepared text.
    pub fn name(&self, id: &str) -> Option<String> {
        let n = self.map.get(id)?;
        n.label.clone().or_else(|| n.orig.clone())
    }

    pub fn tag(&self, id: &str) -> Option<&str> {
        self.map.get(id).map(|n| n.tag.as_str())
    }

    pub fn round(&self, id: &str) -> Round {
        self.map.get(id).map_or(Round::Unknown, |n| n.round)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Prepped {
    pub text: String,
    pub names: Names,
    /// Dropped (`warn`) and approximated (`approx`) things found here.
    pub warn: Vec<(String, u32)>,
    pub approx: Vec<(String, u32)>,
}

fn opts(limits: &Limits) -> roxmltree::ParsingOptions<'_> {
    roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: limits.nodes,
        ..roxmltree::ParsingOptions::default()
    }
}

fn clean(s: &str) -> Option<String> {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let t: String = t.chars().take(80).collect();
    (!t.is_empty()).then_some(t)
}

fn label_of(n: roxmltree::Node) -> Option<String> {
    for a in n.attributes() {
        let hit = matches!(
            (a.namespace(), a.name()),
            (None, "data-name" | "data-part" | "aria-label") | (Some(INKSCAPE_NS), "label")
        );
        if hit {
            if let Some(v) = clean(a.value()) {
                return Some(v);
            }
        }
    }
    if let Some(t) = n
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "title")
        .and_then(|t| t.text())
        .and_then(clean)
    {
        return Some(t);
    }
    // The page a drawing tool lays under its figure says so by its role.
    (n.attribute("data-role") == Some("background")).then(|| "background".to_string())
}

/// An id that says only where an element sits, not what it is: the group a
/// drawing tool wraps its whole figure in (`<g id="root">` directly under
/// the `<svg>`). Named, it would stand between the figure and its parts.
fn wrapper_id(n: roxmltree::Node, root: roxmltree::Node) -> bool {
    n.tag_name().name() == "g"
        && n.attribute("id") == Some("root")
        && n.parent().is_some_and(|p| p.id() == root.id())
}

fn href<'a>(n: roxmltree::Node<'a, '_>) -> Option<&'a str> {
    n.attribute((XLINK_NS, "href"))
        .or_else(|| n.attribute("href"))
}

/// Whether an element names a marker in its attributes or inline style.
fn names_marker(n: roxmltree::Node) -> bool {
    n.attributes().any(|a| {
        matches!(
            a.name(),
            "marker" | "marker-start" | "marker-mid" | "marker-end"
        ) || (a.name() == "style" && a.value().contains("marker"))
    })
}

/// Number tokens in path data or a points list, without parsing them.
fn numbers(s: &str) -> u64 {
    let mut n = 0u64;
    let mut inside = false;
    for b in s.bytes() {
        let digit = b.is_ascii_digit() || b == b'.';
        if digit && !inside {
            n += 1;
        }
        inside = digit || ((b == b'e' || b == b'E') && inside);
    }
    n
}

fn at_rules(css: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = css;
    while let Some(i) = rest.find('@') {
        let tail = &rest[i + 1..];
        let name: String = tail
            .chars()
            .take_while(|c| c.is_ascii_alphabetic() || *c == '-')
            .collect();
        // Rules that change nothing a slide can show are left uncounted.
        if !name.is_empty() && !matches!(name.as_str(), "charset" | "namespace" | "font-face") {
            out.push(format!("@{name}"));
        }
        rest = tail;
    }
    out
}

/// Distinct kinds of unknown element, and of CSS @-rule, counted each
/// under its own key; the rest share one key, so a hostile SVG cannot make
/// the report (and the rule's list of what was lost) any size it likes.
const KINDS_MAX: usize = 16;
/// The longest element or @-rule name a key quotes.
const KIND_CHARS: usize = 32;

/// Counts one more of a kind named in `key(name)`, or under `rest` once
/// `KINDS_MAX` kinds are listed already (`seen` holds them).
fn add_kind(
    list: &mut Vec<(String, u32)>,
    seen: &mut Vec<String>,
    name: &str,
    key: impl Fn(&str) -> String,
    rest: &str,
) {
    let name: String = name.chars().take(KIND_CHARS).collect();
    if seen.contains(&name) || seen.len() < KINDS_MAX {
        if !seen.contains(&name) {
            seen.push(name.clone());
        }
        add(list, &key(&name), 1);
    } else {
        add(list, rest, 1);
    }
}

fn add(list: &mut Vec<(String, u32)>, key: &str, n: u32) {
    if n == 0 {
        return;
    }
    match list.iter_mut().find(|(k, _)| k == key) {
        Some((_, c)) => *c = c.saturating_add(n),
        None => list.push((key.to_string(), n)),
    }
}

/// The checked, annotated SVG text, or why it is refused.
pub(crate) fn prepare(svg: &str, limits: &Limits) -> Result<Prepped, String> {
    if svg.len() > limits.bytes {
        return Err(format!(
            "the SVG is {} bytes, over the {} this reads",
            svg.len(),
            limits.bytes
        ));
    }
    let svg = svg.strip_prefix('\u{FEFF}').unwrap_or(svg);
    let doc = roxmltree::Document::parse_with_options(svg, opts(limits)).map_err(|e| match e {
        roxmltree::Error::NodesLimitReached => {
            format!("the SVG has more than {} XML nodes", limits.nodes)
        }
        e => format!("not readable XML ({e})"),
    })?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" || root.tag_name().namespace() != Some(SVG_NS) {
        return Err("the root element is not <svg> in the SVG namespace".into());
    }

    let mut out = Prepped::default();
    // The figure's own name: its <title>, or what the root is labelled.
    out.names.title = root
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "title")
        .and_then(|t| t.text())
        .and_then(clean)
        .or_else(|| label_of(root).filter(|_| root.attribute("data-role").is_none()));

    // ids by element, for `use` targets and so injected ids clash with none
    let mut by_id: HashMap<&str, roxmltree::NodeId> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    for n in doc.descendants().filter(roxmltree::Node::is_element) {
        if let Some(id) = n.attribute("id") {
            by_id.entry(id).or_insert(n.id());
            taken.insert(id.to_string());
        }
    }

    let mut inserts: Vec<(usize, String)> = Vec::new();
    let mut counter = 0u64;
    let (mut unknown_kinds, mut rule_kinds) = (Vec::new(), Vec::new());
    let mut marker_weight = 0u64;
    // Vertices of the elements a marker may be drawn on, by element, and
    // whether a marker may reach an element without its own or an
    // ancestor's attributes saying so (a stylesheet, a `use`).
    let mut vertices: HashMap<roxmltree::NodeId, u64> = HashMap::new();
    let mut markers_anywhere = false;
    let mut unmarked: Vec<(roxmltree::NodeId, u64)> = Vec::new();
    // (node, depth, whether it or an ancestor names a marker), without
    // recursion: nesting is checked, not trusted
    let mut stack: Vec<(roxmltree::Node, usize, bool)> = vec![(root, 1, false)];
    while let Some((n, depth, marked)) = stack.pop() {
        if depth > limits.depth {
            return Err(format!(
                "elements are nested more than {} deep",
                limits.depth
            ));
        }
        let marked = marked || names_marker(n);
        for c in n.children().filter(roxmltree::Node::is_element) {
            stack.push((c, depth + 1, marked));
        }
        let tag = n.tag_name().name();
        if n.tag_name().namespace() != Some(SVG_NS) {
            continue;
        }
        if !KNOWN.contains(&tag) && !QUIET.contains(&tag) {
            // Inside <metadata> and the like nothing is drawn anyway.
            let hidden = n
                .ancestors()
                .skip(1)
                .any(|a| matches!(a.tag_name().name(), "metadata" | "title" | "desc"));
            if !hidden {
                if tag == "foreignObject" {
                    add(&mut out.warn, "foreignObject dropped", 1);
                } else {
                    add_kind(
                        &mut out.warn,
                        &mut unknown_kinds,
                        &clean(tag).unwrap_or_default(),
                        |t| format!("unknown element <{t}> skipped"),
                        "unknown elements of other kinds skipped",
                    );
                }
            }
        }
        for a in n.attributes() {
            let v = a.value();
            if v.contains("var(") {
                add(&mut out.warn, "CSS var() not resolved", 1);
            }
            let name = a.name();
            if (name == "vector-effect" && v.trim() == "non-scaling-stroke")
                || (name == "style" && v.contains("non-scaling-stroke"))
            {
                add(
                    &mut out.approx,
                    "vector-effect non-scaling-stroke ignored (the stroke scales)",
                    1,
                );
            }
        }
        if matches!(tag, "path" | "line" | "polyline" | "polygon") {
            let v = ["d", "points"]
                .iter()
                .filter_map(|a| n.attribute(*a))
                .map(|v| numbers(v) / 2)
                .sum::<u64>()
                .max(2);
            if marked {
                vertices.insert(n.id(), v);
            } else {
                unmarked.push((n.id(), v));
            }
        }
        if tag == "use" && marked {
            markers_anywhere = true;
        }
        match tag {
            "style" => {
                let css: String = n.children().filter_map(|c| c.text()).collect();
                if css.contains("var(") {
                    add(&mut out.warn, "CSS var() not resolved", 1);
                }
                if css.contains("marker") {
                    markers_anywhere = true;
                }
                if css.contains("non-scaling-stroke") {
                    add(
                        &mut out.approx,
                        "vector-effect non-scaling-stroke ignored (the stroke scales)",
                        1,
                    );
                }
                for rule in at_rules(&css) {
                    add_kind(
                        &mut out.warn,
                        &mut rule_kinds,
                        &rule,
                        |r| format!("CSS @-rule dropped ({r})"),
                        "CSS @-rules of other kinds dropped",
                    );
                }
            }
            "image" => {
                let h = href(n).unwrap_or("").trim_start();
                let lower: String = h.chars().take(40).collect::<String>().to_ascii_lowercase();
                let raster = [
                    "data:image/png",
                    "data:image/jpeg",
                    "data:image/jpg",
                    "data:image/gif",
                ]
                .iter()
                .any(|p| lower.starts_with(p));
                if !raster {
                    add(&mut out.warn, "image: not a raster data URI, dropped", 1);
                }
            }
            "marker" => {
                marker_weight = marker_weight.saturating_add(n.descendants().count() as u64);
            }
            _ => {}
        }
        if NAMED.contains(&tag) && n.id() != root.id() {
            let orig = n.attribute("id").map(str::to_string);
            let named = Named {
                label: label_of(n),
                orig: orig
                    .clone()
                    .filter(|_| !wrapper_id(n, root))
                    .and_then(|s| clean(&s)),
                tag: tag.to_string(),
                round: if tag == "rect" {
                    round_of(n)
                } else {
                    Round::No
                },
            };
            match orig {
                Some(id) => {
                    out.names.map.entry(id).or_insert(named);
                }
                None => {
                    // After the tag name in the start tag, when the source
                    // really has this element there (not an entity's text).
                    let start = n.range().start;
                    let name_end = svg[start..]
                        .char_indices()
                        .skip(1)
                        .find(|(_, c)| c.is_whitespace() || *c == '/' || *c == '>')
                        .map(|(i, _)| start + i);
                    let ok = svg.as_bytes().get(start) == Some(&b'<');
                    if let (true, Some(end)) = (ok, name_end) {
                        if svg[start + 1..end].ends_with(tag) {
                            let id = loop {
                                counter += 1;
                                let id = format!("_d{counter}");
                                if !taken.contains(&id) {
                                    break id;
                                }
                            };
                            inserts.push((end, format!(" id=\"{id}\"")));
                            out.names.map.insert(id, named);
                        }
                    }
                }
            }
        }
    }

    // `use` can multiply its target: count what the expansion makes.
    let none = HashMap::new();
    let total = expanded(&doc, &by_id, limits.expanded, &none, 0)?;
    if total > limits.expanded {
        return Err(format!(
            "the SVG draws more than {} elements once every <use> is expanded",
            limits.expanded
        ));
    }
    // A marker's content is drawn at every vertex of every path that carries
    // it, and usvg makes each copy: the copies count against the same budget
    // as `use` expansion, multiplied by it where a `use` draws such a path.
    // Every marker's content is charged at each vertex, an upper bound.
    if marker_weight > 0 {
        if markers_anywhere {
            vertices.extend(unmarked);
        }
        let total = expanded(&doc, &by_id, limits.expanded, &vertices, marker_weight)?;
        if total > limits.expanded {
            return Err(format!(
                "the SVG's markers would be drawn too many times (more than {} elements)",
                limits.expanded
            ));
        }
    }

    // The root's colour, unless the SVG sets one itself.
    let has_color = root.attribute("color").is_some()
        || root.attribute("style").is_some_and(|s| {
            s.split(';').any(|d| {
                d.split_once(':')
                    .is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case("color"))
            })
        });
    if !has_color {
        let start = root.range().start;
        if let Some(end) = svg[start..]
            .char_indices()
            .skip(1)
            .find(|(_, c)| c.is_whitespace() || *c == '/' || *c == '>')
            .map(|(i, _)| start + i)
        {
            inserts.push((end, format!(" color=\"{SENTINEL_CSS}\"")));
        }
    }

    inserts.sort_by_key(|(at, _)| *at);
    let mut text =
        String::with_capacity(svg.len() + inserts.iter().map(|(_, s)| s.len()).sum::<usize>());
    let mut last = 0;
    for (at, s) in &inserts {
        text.push_str(&svg[last..*at]);
        text.push_str(s);
        last = *at;
    }
    text.push_str(&svg[last..]);
    out.text = text;
    Ok(out)
}

/// Elements drawn once every `use` is replaced by its target, stopping at
/// `cap`. A `use` chain that loops counts once (usvg skips it). An element
/// in `vertices` also counts `weight` for each of its vertices (the marker
/// copies drawn on it).
fn expanded(
    doc: &roxmltree::Document,
    by_id: &HashMap<&str, roxmltree::NodeId>,
    cap: u64,
    vertices: &HashMap<roxmltree::NodeId, u64>,
    weight: u64,
) -> Result<u64, String> {
    let mut memo: HashMap<roxmltree::NodeId, u64> = HashMap::new();
    let mut open: HashSet<roxmltree::NodeId> = HashSet::new();
    // (node, entered)
    let mut stack: Vec<(roxmltree::NodeId, bool)> = vec![(doc.root_element().id(), false)];
    let mut steps = 0u64;
    while let Some((id, entered)) = stack.pop() {
        steps += 1;
        if steps > 8_000_000 {
            return Err("the SVG's <use> references are too tangled to count".into());
        }
        let Some(n) = doc.get_node(id) else { continue };
        let target = (n.tag_name().name() == "use")
            .then(|| href(n))
            .flatten()
            .and_then(|h| h.strip_prefix('#'))
            .and_then(|h| by_id.get(h).copied());
        if entered {
            open.remove(&id);
            let mut w = vertices
                .get(&id)
                .map_or(0, |v| v.saturating_add(2).saturating_mul(weight))
                .saturating_add(1);
            for c in n.children().filter(roxmltree::Node::is_element) {
                w = w.saturating_add(memo.get(&c.id()).copied().unwrap_or(0));
            }
            if let Some(t) = target {
                w = w.saturating_add(memo.get(&t).copied().unwrap_or(0));
            }
            memo.insert(id, w.min(cap.saturating_mul(4)));
            continue;
        }
        if memo.contains_key(&id) || !open.insert(id) {
            continue;
        }
        stack.push((id, true));
        for c in n.children().filter(roxmltree::Node::is_element) {
            if !memo.contains_key(&c.id()) {
                stack.push((c.id(), false));
            }
        }
        if let Some(t) = target {
            if !memo.contains_key(&t) && !open.contains(&t) {
                stack.push((t, false));
            }
        }
    }
    Ok(memo.get(&doc.root_element().id()).copied().unwrap_or(0))
}

/// A font with no drawn glyphs. usvg keeps a `<text>` only when some font
/// lays it out; the converter writes live text and never draws glyphs.
const BLANK_FONT: &[u8] = include_bytes!("../assets/blank.ttf");

fn sniff(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("gif")
    } else {
        None
    }
}

/// usvg's tree of the prepared text. No files are read and no nested SVG is
/// loaded: a picture is PNG, JPEG or GIF bytes in a data URI, by its first
/// bytes, or it is left out (and `prepare` has counted it).
pub(crate) fn parse(text: &str, limits: &Limits) -> Result<usvg::Tree, String> {
    let mut db = usvg::fontdb::Database::new();
    db.load_font_data(BLANK_FONT.to_vec());
    let face = db.faces().next().map(|f| f.id);
    let mut opt = usvg::Options {
        fontdb: Arc::new(db),
        ..usvg::Options::default()
    };
    opt.font_resolver = usvg::FontResolver {
        select_font: Box::new(move |_, _| face),
        select_fallback: Box::new(|_, _, _| None),
    };
    opt.image_href_resolver = usvg::ImageHrefResolver {
        resolve_data: Box::new(|_mime, data, _| match sniff(&data) {
            Some("png") => Some(usvg::ImageKind::PNG(data)),
            Some("jpeg") => Some(usvg::ImageKind::JPEG(data)),
            Some("gif") => Some(usvg::ImageKind::GIF(data)),
            _ => None,
        }),
        resolve_string: Box::new(|_, _| None),
    };
    let doc = roxmltree::Document::parse_with_options(text, opts(limits))
        .map_err(|e| format!("not readable XML ({e})"))?;
    usvg::Tree::from_xmltree(&doc, &opt).map_err(|e| format!("not a readable SVG ({e})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prep(svg: &str) -> Prepped {
        prepare(svg, &Limits::default()).expect("prepares")
    }

    #[test]
    fn elements_get_ids_and_keep_their_names() {
        let p = prep(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><g id="cell"><title>The cell</title><rect width="1" height="1"/></g><path aria-label="arrow" d="M0 0L1 1"/></svg>"#,
        );
        assert_eq!(p.names.name("cell").as_deref(), Some("The cell"));
        assert!(p.text.contains(r#"<rect id="_d"#), "{}", p.text);
        assert!(p.text.contains(r##"color="#010203""##));
        let arrow = p.names.map.iter().find(|(_, n)| n.tag == "path").unwrap();
        assert_eq!(p.names.name(arrow.0).as_deref(), Some("arrow"));
        // the prepared text is still XML usvg reads
        assert!(parse(&p.text, &Limits::default()).is_ok());
    }

    #[test]
    fn a_root_colour_is_left_alone() {
        let p = prep(
            r#"<svg xmlns="http://www.w3.org/2000/svg" color="red"><rect width="1" height="1"/></svg>"#,
        );
        assert!(!p.text.contains("#010203"));
        // A property that only starts with "color" is not the colour.
        let p = prep(
            r#"<svg xmlns="http://www.w3.org/2000/svg" style="color-interpolation-filters: sRGB"><rect width="1" height="1"/></svg>"#,
        );
        assert!(p.text.contains("#010203"), "{}", p.text);
        let p = prep(
            r#"<svg xmlns="http://www.w3.org/2000/svg" style="fill:red; COLOR : blue"><rect width="1" height="1"/></svg>"#,
        );
        assert!(!p.text.contains("#010203"), "{}", p.text);
    }

    #[test]
    fn silent_drops_are_counted() {
        let p = prep(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><foreignObject/><blink/><image xlink:href="http://x/y.png"/><style>@media print { rect { fill: red } } @font-face { }</style><rect fill="var(--c)" width="1" height="1"/></svg>"#,
        );
        let has = |k: &str| p.warn.iter().any(|(w, _)| w == k);
        assert!(has("foreignObject dropped"));
        assert!(has("unknown element <blink> skipped"));
        assert!(has("image: not a raster data URI, dropped"));
        assert!(has("CSS @-rule dropped (@media)"));
        assert!(has("CSS var() not resolved"));
        assert!(!p.warn.iter().any(|(w, _)| w.contains("font-face")));
    }

    #[test]
    fn a_use_bomb_is_refused_before_it_is_expanded() {
        let mut svg = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><defs><g id="a0"><rect width="1" height="1"/></g>"#,
        );
        for i in 1..40 {
            svg.push_str(&format!(
                "<g id=\"a{i}\"><use href=\"#a{}\"/><use href=\"#a{}\"/></g>",
                i - 1,
                i - 1
            ));
        }
        svg.push_str("</defs><use href=\"#a39\"/></svg>");
        let e = prepare(&svg, &Limits::default()).unwrap_err();
        assert!(e.contains("<use> is expanded"), "{e}");
    }

    #[test]
    fn a_use_loop_and_deep_nesting_end() {
        let looped = r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g></svg>"##;
        assert!(prepare(looped, &Limits::default()).is_ok());
        let mut deep = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg">"#);
        for _ in 0..200 {
            deep.push_str("<g>");
        }
        for _ in 0..200 {
            deep.push_str("</g>");
        }
        deep.push_str("</svg>");
        assert!(prepare(&deep, &Limits::default())
            .unwrap_err()
            .contains("nested"));
    }

    #[test]
    fn size_and_shape_of_the_input_are_checked() {
        let lim = Limits {
            bytes: 10,
            ..Limits::default()
        };
        assert!(prepare("<svg xmlns='http://www.w3.org/2000/svg'/>", &lim).is_err());
        assert!(prepare("<html/>", &Limits::default()).is_err());
        assert!(prepare("<svg", &Limits::default()).is_err());
    }
}
