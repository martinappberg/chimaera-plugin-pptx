//! `add_picture {as: "shapes"}` on real decks (the timing corpus), with
//! SVGs written here. `SVGR_OUT=<folder>` also writes the edited decks
//! there, for the check in real PowerPoint (`svg/powerpoint_check.py`).

use std::collections::BTreeMap;

use chimaera_plugin_api::serde_json::{json, Value};

use crate::edit::testkit::{corpus, pkg_of, written};
use crate::edit::{self, Applied, Bytes, Cx, Done, End, Files, Pkg};

const FLAT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><title>Pathway</title><g id="receptor"><rect x="10" y="30" width="60" height="40" rx="8" fill="#2f7ed8"/><text x="40" y="55" font-size="12" text-anchor="middle" fill="#ffffff" font-family="Arial">EGFR</text></g><g id="kinase"><ellipse cx="150" cy="50" rx="35" ry="22" fill="#f28f43"/><text x="150" y="54" font-size="12" text-anchor="middle" font-family="Arial">RAF</text></g><path id="activation" d="M72 50 H112" fill="none" stroke="currentColor" stroke-width="2"/></svg>"##;
/// A blur merged over its shape (not under it, which would be a glow
/// PowerPoint can draw): nothing native draws it.
const GLOW: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><filter id="f"><feGaussianBlur stdDeviation="3" result="b"/><feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="b"/></feMerge></filter><circle cx="50" cy="50" r="30" fill="#c00" filter="url(#f)"/></svg>"##;
/// A 1 × 1 PNG.
const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

#[derive(Default, Clone)]
struct Fake {
    files: BTreeMap<String, Vec<u8>>,
    fallbacks: BTreeMap<String, Vec<u8>>,
}

impl Fake {
    fn with(mut self, path: &str, bytes: &[u8]) -> Fake {
        self.files.insert(path.into(), bytes.to_vec());
        self
    }
}

impl Files for Fake {
    fn stat(&self, path: &str) -> Result<(u64, u64), String> {
        let b = self
            .files
            .get(path)
            .ok_or_else(|| format!("{path}: no such file"))?;
        Ok((b.len() as u64, 1))
    }
    fn read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
        let b = self
            .files
            .get(path)
            .ok_or_else(|| format!("{path}: no such file"))?;
        let s = (offset as usize).min(b.len());
        let e = (s + cap as usize).min(b.len());
        Ok(b[s..e].to_vec())
    }
    fn fallback(&self, svg: &str) -> Option<(Bytes, Vec<u8>)> {
        let b = self.fallbacks.get(svg)?.clone();
        Some((Bytes::Mem(b.clone()), b))
    }
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().unwrap();
        wr.write_image_data(&vec![200u8; (w * h * 4) as usize])
            .unwrap();
    }
    out
}

fn files() -> Fake {
    let with_image = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect width="100" height="100" fill="none" stroke="black"/><image id="photo" x="10" y="10" width="40" height="40" href="data:image/png;base64,{DOT}"/></svg>"#
    );
    let mut f = Fake::default()
        .with("figs/pathway.svg", FLAT.as_bytes())
        .with("figs/glow.svg", GLOW.as_bytes())
        .with("figs/photo.svg", with_image.as_bytes())
        .with("figs/dot.png", &png(40, 30));
    f.fallbacks.insert("figs/glow.svg".into(), png(200, 200));
    f
}

fn run(pkg: &mut Pkg, f: &Fake, ops: Value) -> Result<Applied, String> {
    let mut cx = Cx::new(pkg, f, 7);
    edit::apply(&mut cx, ops.as_array().unwrap(), None)
}

fn done(a: &Applied, i: usize) -> &Done {
    match &a.ends[i].1 {
        End::Done(d) => d,
        End::Left(w) => panic!("left out: {w}"),
    }
}

fn first_slide(pkg: &Pkg) -> (u32, String) {
    let s = edit::slide_list(pkg).unwrap();
    (s[0].id, s[0].part.clone())
}

fn keep(name: &str, original: &[u8], pkg: &Pkg, f: &Fake) {
    let bytes = written(original, pkg, &|b| match b {
        Bytes::File(p) => f.files[p].clone(),
        Bytes::Mem(v) => v.clone(),
        Bytes::Output(p) => panic!("no output file {p} here"),
    });
    // The written deck reads back as a deck.
    let again = pkg_of(&bytes);
    again.deck().unwrap();
    if let Some(dir) = std::env::var_os("SVGR_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            std::path::Path::new(&dir).join(format!("svgr-{name}.pptx")),
            bytes,
        )
        .unwrap();
    }
}

#[test]
fn a_flat_svg_goes_on_as_one_group_of_named_shapes() {
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, part) = first_slide(&pkg);
    let before = pkg.deck().unwrap();
    let n_before = before
        .slides
        .iter()
        .find(|s| s.id == slide)
        .unwrap()
        .shapes
        .len();
    let f = files();
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": slide, "file": "figs/pathway.svg", "as": "shapes", "color": "accent2",
                "box": {"x": 1, "y": 1, "w": 6, "h": 3}, "alt": "EGFR activates RAF"}]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(d.line.contains("SVG added as native shapes"), "{}", d.line);
    assert!(d.line.contains("\"Pathway\""), "{}", d.line);
    assert!(
        d.line
            .contains("3 shapes, 2 live text boxes, nothing dropped"),
        "{}",
        d.line
    );
    assert!(
        d.line.contains("6×3in") && d.line.contains("\"figs/pathway.svg\""),
        "{}",
        d.line
    );
    let note = d.notes.join(" | ");
    assert!(
        note.contains("\"receptor\" (group)")
            && note.contains("\"kinase\" (group)")
            && note.contains("\"activation\""),
        "{note}"
    );
    let xml = pkg.text(&part).unwrap();
    assert!(xml.contains("prst=\"roundRect\"") && xml.contains("prst=\"ellipse\""));
    assert!(xml.contains("<a:t>EGFR</a:t>"));
    assert!(
        xml.contains("schemeClr val=\"accent2\""),
        "currentColor took the theme colour"
    );
    assert!(xml.contains("descr=\"EGFR activates RAF\""));
    assert!(!xml.contains("svgshape-media"));
    // only the slide changed: no media part, no relationship
    let c = pkg.changes();
    assert_eq!(c.replaced.len(), 1);
    assert!(c.added.is_empty());
    // the deck reads, and the slide has the group's objects, ids unique
    let after = pkg.deck().unwrap();
    let shapes = &after.slides.iter().find(|s| s.id == slide).unwrap().shapes;
    assert!(shapes.len() > n_before);
    let mut ids: Vec<u32> = shapes.iter().map(|s| s.id).collect();
    ids.sort_unstable();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n, "shape ids are unique");
    let Some(edit::Made::Shape { id, .. }) = d.made else {
        panic!("made a shape")
    };
    assert!(shapes.iter().any(|s| s.id == id && s.name == "Pathway"));
    keep("pathway-shapes", &original, &pkg, &f);
}

#[test]
fn what_shapes_would_lose_stays_a_picture_and_says_why() {
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, part) = first_slide(&pkg);
    let f = files();
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": slide, "file": "figs/glow.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 3, "h": 3}}]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(d.line.contains("picture added"), "{}", d.line);
    assert_eq!(
        d.notes[0],
        "kept as a picture, not shapes: native shapes would drop glow filter (blur + merge) dropped"
    );
    let xml = pkg.text(&part).unwrap();
    assert!(
        xml.contains("svgBlip"),
        "the SVG itself is what PowerPoint draws"
    );
    assert!(!xml.contains("custGeom") || !xml.contains("name=\"SVG\""));
}

#[test]
fn a_picture_inside_the_svg_becomes_a_media_part() {
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, part) = first_slide(&pkg);
    let f = files();
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": slide, "file": "figs/photo.svg", "as": "shapes", "name": "Field photo", "box": {"x": 2, "y": 1, "w": 3, "h": 3}}]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(
        d.line.contains("1 shape, 1 picture, nothing dropped"),
        "{}",
        d.line
    );
    assert!(d.line.contains("\"Field photo\""));
    let c = pkg.changes();
    let media: Vec<&String> = c
        .added
        .iter()
        .map(|(n, _)| n)
        .filter(|n| n.starts_with("ppt/media/"))
        .collect();
    assert_eq!(
        media.len(),
        1,
        "{:?}",
        c.added.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );
    assert!(media[0].ends_with(".png"));
    let xml = pkg.text(&part).unwrap();
    assert!(
        !xml.contains("svgshape-media"),
        "the token became a relationship id"
    );
    let rels = edit::rels(&pkg, &part).unwrap();
    assert!(rels.iter().any(|r| edit::rel_target(&part, r) == *media[0]));
    assert!(
        d.notes.iter().any(|n| n.contains("\"photo\"")),
        "{:?}",
        d.notes
    );
    keep("photo-shapes", &original, &pkg, &f);
}

#[test]
fn wrong_requests_are_refused_in_words() {
    let original = corpus("objects");
    let f = files();
    let slide = first_slide(&pkg_of(&original)).0;
    let fails = |op: Value| -> String {
        let mut pkg = pkg_of(&original);
        match run(&mut pkg, &f, json!([op])) {
            Err(e) => e,
            Ok(a) => panic!(
                "ran: {:?}",
                a.ends.iter().map(|(n, _)| n).collect::<Vec<_>>()
            ),
        }
    };
    let b = json!({"x": 1, "y": 1, "w": 3, "h": 3});
    assert!(fails(json!({"op": "add_picture", "slide": slide, "file": "figs/dot.png", "as": "shapes", "box": b})).contains("is for an SVG file"));
    assert!(fails(
        json!({"op": "add_picture", "slide": slide, "file": "figs/pathway.svg", "as": "shapes"})
    )
    .contains("needs `box`"));
    assert!(fails(json!({"op": "add_picture", "slide": slide, "file": "figs/pathway.svg", "as": "shapes", "fit": "cover", "box": b})).contains("contain"));
    assert!(fails(json!({"op": "add_picture", "slide": slide, "file": "figs/pathway.svg", "as": "vector", "box": b})).contains("`as` is"));
    assert!(fails(json!({"op": "add_picture", "slide": slide, "file": "figs/pathway.svg", "as": "shapes", "color": "mauve", "box": b})).contains("theme colour"));
    assert!(fails(json!({"op": "add_picture", "slide": slide, "file": "figs/none.svg", "as": "shapes", "box": b})).contains("can't be read"));
}

#[test]
fn the_decision_before_the_edit_is_the_operations() {
    let frame = crate::pptx::Rect {
        x: 914_400,
        y: 914_400,
        w: 5_486_400,
        h: 2_743_200,
    };
    assert_eq!(
        super::decide(FLAT, frame, None).mode,
        deck_svgshape::Mode::Shapes
    );
    let glow = super::decide(GLOW, frame, None);
    assert_eq!(glow.mode, deck_svgshape::Mode::Picture);
    assert_eq!(
        super::why(&glow),
        "native shapes would drop glow filter (blur + merge) dropped"
    );
    assert_eq!(
        super::decide("not an svg", frame, None).mode,
        deck_svgshape::Mode::Picture
    );
}

#[test]
fn a_color_is_a_theme_name_or_hex() {
    use deck_svgshape::Tint;
    assert_eq!(super::tint_arg(&json!({})).unwrap(), None);
    assert_eq!(
        super::tint_arg(&json!({"color": "tx1"})).unwrap(),
        Some(Tint::Scheme("tx1".into()))
    );
    assert_eq!(
        super::tint_arg(&json!({"color": "#1F6FEB"})).unwrap(),
        Some(Tint::Rgb([0x1F, 0x6F, 0xEB]))
    );
    assert_eq!(
        super::tint_arg(&json!({"color": "1f6feb"})).unwrap(),
        Some(Tint::Rgb([0x1F, 0x6F, 0xEB]))
    );
    assert!(super::tint_arg(&json!({"color": "blue"})).is_err());
    assert!(super::tint_arg(&json!({"color": 7})).is_err());
}

#[test]
fn a_large_figure_is_summed_up_in_the_reading_and_opens_on_request() {
    // 60 objects in six named clusters, then a title added after it.
    let mut body = String::new();
    for g in 0..6 {
        body.push_str(&format!("<g id=\"cluster-{}\">", g + 1));
        for i in 0..10 {
            body.push_str(&format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"4\" fill=\"#336699\"/>",
                10 + i * 12,
                10 + g * 12
            ));
        }
        body.push_str("</g>");
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 130 80"><title>Clusters</title>{body}</svg>"#
    );
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, _) = first_slide(&pkg);
    let f = files().with("figs/clusters.svg", svg.as_bytes());
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "add_picture", "slide": slide, "file": "figs/clusters.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 6, "h": 4}},
            {"op": "add_text", "slide": slide, "text": "Added after the figure", "box": {"x": 1, "y": 6, "w": 6, "h": 0.6}}
        ]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(d.line.contains("60 shapes"), "{}", d.line);
    let Some(edit::Made::Shape { id, .. }) = d.made else {
        panic!("made a shape")
    };
    let deck = pkg.deck().unwrap();
    let s = deck.slides.iter().find(|s| s.id == slide).unwrap();
    let inv = crate::read::inventory(s);
    let text = inv.join("\n");
    // the six clusters by name with their counts, not the sixty circles
    assert!(
        text.contains("\"cluster-1\" group") && text.contains("(10 objects inside)"),
        "{text}"
    );
    assert!(text.contains(&format!("#{id} holds 66 objects; its first 6 direct ones are listed. Add \"group\": {id} to list them all.")), "{text}");
    assert!(!text.contains("Oval"), "{text}");
    // what came after the figure is still listed
    assert!(text.contains("Added after the figure"), "{text}");
    assert!(!text.contains("more shapes"));
    let whole = crate::read::inventory_of(s, Some(id)).join("\n");
    assert_eq!(whole.matches("\"Oval ").count(), 60, "{whole}");
    assert!(whole.contains("Added after the figure"));
}

/// A large figure summed up and a text's paragraph lines on one slide: both
/// are read, each within its own bound.
#[test]
fn a_summed_up_figure_and_paragraph_lines_are_read_together() {
    let mut body = String::new();
    for i in 0..40 {
        body.push_str(&format!(
            "<circle cx=\"{}\" cy=\"10\" r=\"2\" fill=\"#336699\"/>",
            5 + i * 3
        ));
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 130 20"><title>Dots</title>{body}</svg>"#
    );
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, _) = first_slide(&pkg);
    let f = files().with("figs/dots.svg", svg.as_bytes());
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "add_picture", "slide": slide, "file": "figs/dots.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 6, "h": 1}},
            {"op": "add_text", "slide": slide, "text": "Dots\nMore dots\nThe most dots", "bullets": "•", "box": {"x": 1, "y": 3, "w": 6, "h": 2}}
        ]),
    )
    .unwrap();
    let Some(edit::Made::Shape { id, .. }) = done(&a, 0).made else {
        panic!("made a shape")
    };
    let deck = pkg.deck().unwrap();
    let s = deck.slides.iter().find(|s| s.id == slide).unwrap();
    let text = crate::read::inventory(s).join("\n");
    assert!(
        text.contains(&format!(
            "#{id} holds 40 objects; its first 24 direct ones are listed."
        )),
        "{text}"
    );
    for (n, words) in [(1, "Dots"), (2, "More dots"), (3, "The most dots")] {
        assert!(
            text.contains(&format!("¶{n} \"{words}\" · bullet •")),
            "¶{n}: {text}"
        );
    }
    assert!(!text.contains("more shapes"), "{text}");
}

/// A large group inside a large group: asking for the inner one lists it,
/// and the outer one around it, whole.
#[test]
fn a_large_group_inside_a_large_group_can_be_listed() {
    let mut body = String::from(r#"<g id="swarm">"#);
    for i in 0..30 {
        body.push_str(&format!(
            r##"<circle cx="{}" cy="10" r="1" fill="#246"/>"##,
            5 + i * 4
        ));
    }
    body.push_str("</g>");
    for i in 0..26 {
        body.push_str(&format!(
            r##"<rect x="{}" y="30" width="2" height="2" fill="#a52"/>"##,
            5 + i * 4
        ));
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 130 40"><title>Nested</title>{body}</svg>"#
    );
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, _) = first_slide(&pkg);
    let f = files().with("figs/nested.svg", svg.as_bytes());
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": slide, "file": "figs/nested.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 6, "h": 2}}]),
    )
    .unwrap();
    let Some(edit::Made::Shape { id, .. }) = done(&a, 0).made else {
        panic!("made a shape")
    };
    let deck = pkg.deck().unwrap();
    let s = deck.slides.iter().find(|s| s.id == slide).unwrap();
    let inner = s
        .shapes
        .iter()
        .find(|sh| sh.elem == "grpSp" && sh.name == "swarm")
        .unwrap()
        .id;
    let outer = crate::read::inventory_of(s, Some(id)).join("\n");
    assert_eq!(outer.matches("\"Rectangle ").count(), 26, "{outer}");
    assert!(
        outer.contains(&format!("Add \"group\": {inner} to list them all.")),
        "{outer}"
    );
    let whole = crate::read::inventory_of(s, Some(inner)).join("\n");
    assert_eq!(whole.matches("\"Oval ").count(), 30, "{whole}");
    assert_eq!(whole.matches("\"Rectangle ").count(), 26, "{whole}");
    assert!(!whole.contains("to list them all"), "{whole}");
}

/// `"group": false`: the drawing's parts go on the slide loose, by the
/// names the SVG gave them, so PowerPoint's Morph pairs them with the same
/// parts of another version on the next slide.
#[test]
fn loose_parts_pair_by_name_with_another_version_on_the_next_slide() {
    let version = |y: u32, colour: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><g data-part="cool-night"><rect x="10" y="30" width="50" height="30" fill="#2f6f9f"/><text x="35" y="50" font-size="8" text-anchor="middle" fill="#fff">Cool night</text></g><g data-part="flowering"><rect x="130" y="{y}" width="60" height="30" fill="{colour}"/><text x="160" y="{}" font-size="8" text-anchor="middle" fill="#fff">Flowering later</text></g><g data-part="arrow"><path d="M62 45H125" stroke="#333" fill="none"/></g><g data-part="arrow"><path d="M62 55H125" stroke="#333" fill="none"/></g></svg>"##,
            y + 20
        )
    };
    let original = corpus("morph");
    let mut pkg = pkg_of(&original);
    let slides = edit::slide_list(&pkg).unwrap();
    let (first, second) = (slides[0].id, slides[1].id);
    let f = files()
        .with("figs/v1.svg", version(30, "#5a9a4a").as_bytes())
        .with("figs/v2.svg", version(60, "#b0392e").as_bytes());
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "add_picture", "slide": first, "file": "figs/v1.svg", "as": "shapes", "group": false, "box": {"x": 1, "y": 1, "w": 6, "h": 3}},
            {"op": "add_picture", "slide": second, "file": "figs/v2.svg", "as": "shapes", "group": false, "box": {"x": 1, "y": 1, "w": 6, "h": 3}}
        ]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(d.line.contains("as 4 loose parts"), "{}", d.line);
    let note = d.notes.join(" | ");
    assert!(
        note.contains("\"!!cool-night\" (group)") && note.contains("\"!!arrow 2\""),
        "{note}"
    );
    let deck = pkg.deck().unwrap();
    let slide = |id: u32| deck.slides.iter().find(|s| s.id == id).unwrap();
    let ours = ["!!cool-night", "!!flowering", "!!arrow", "!!arrow 2"];
    let tops = |id: u32| -> Vec<String> {
        slide(id)
            .shapes
            .iter()
            .filter(|s| s.group.is_none())
            .map(|s| s.name.clone())
            .filter(|n| ours.contains(&n.as_str()))
            .collect()
    };
    assert_eq!(tops(first), ours);
    assert_eq!(tops(second), ours);
    // Morph's pairing as deck_read reports it (the timing contract): each
    // part with its namesake, by its `!!` name, though one moved and
    // changed colour.
    let pairs = crate::read::morph_pairs(slide(first), slide(second));
    let mut by_name = Vec::new();
    for ((p, _), (c, _), rule) in &pairs.pairs {
        let (Some(p), Some(c)) = (p, c) else { continue };
        let (a, b) = (&slide(first).shapes[*p], &slide(second).shapes[*c]);
        if ours.contains(&b.name.as_str()) {
            assert_eq!(a.name, b.name);
            assert_eq!(*rule, crate::timing::morph::Rule::Name, "{}", b.name);
            by_name.push(b.name.clone());
        }
    }
    by_name.sort();
    assert_eq!(
        by_name,
        ["!!arrow", "!!arrow 2", "!!cool-night", "!!flowering"]
    );
    // one alt text cannot describe several objects
    let refused = run(
        &mut pkg,
        &f,
        json!([{"op": "add_picture", "slide": first, "file": "figs/v1.svg", "as": "shapes", "group": false, "alt": "A pathway", "box": {"x": 1, "y": 4, "w": 6, "h": 3}}]),
    );
    assert!(refused.is_err());
}

/// `group` and `name` are refused where they would be ignored.
#[test]
fn group_and_name_are_refused_where_they_would_do_nothing() {
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, _) = first_slide(&pkg);
    let f = files().with("figs/flat.svg", FLAT.as_bytes());
    let bad = |pkg: &mut edit::Pkg, op: Value| -> String {
        match run(pkg, &f, json!([op])) {
            Err(e) => format!("{e:?}"),
            Ok(_) => "accepted".into(),
        }
    };
    let no_shapes = bad(
        &mut pkg,
        json!({"op": "add_picture", "slide": slide, "file": "figs/flat.svg", "group": false, "box": {"x": 1, "y": 1, "w": 3, "h": 3}}),
    );
    assert!(no_shapes.contains("`group` goes with"), "{no_shapes}");
    let named = bad(
        &mut pkg,
        json!({"op": "add_picture", "slide": slide, "file": "figs/flat.svg", "as": "shapes", "group": false, "name": "Figure", "box": {"x": 1, "y": 1, "w": 3, "h": 3}}),
    );
    assert!(named.contains("`name` names one object"), "{named}");
}
