//! The converter on small SVGs written for one behaviour each, on hostile
//! input, and on the repository's test set (`svg/testset`), whose answers
//! are pinned in `tests/testset_expect.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use deck_svgshape::{
    choose, convert, Converted, Frame, Limits, Mode, Options, Prefer, Tint, SHAPE_CAP,
};

const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

fn opts() -> Options {
    Options::new(
        Frame {
            x: 914_400,
            y: 914_400,
            w: 4_572_000,
            h: 4_572_000,
        },
        2,
    )
}

fn svg(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 100 100">{body}</svg>"#
    )
}

fn run(body: &str) -> Converted {
    let c = convert(&svg(body), &opts());
    check_xml(&c);
    c
}

/// DrawingML's ranges for the numbers the converter writes: a value
/// outside one makes PowerPoint repair the file, or refuse it.
fn range(el: &str, attr: &str) -> Option<(i64, i64)> {
    const I32: i64 = 2_147_483_647;
    Some(match (el, attr) {
        ("off" | "chOff", "x" | "y") | ("pt", "x" | "y") => (-I32, I32),
        ("ext" | "chExt", "cx" | "cy") | ("path", "w" | "h") => (0, I32),
        ("ln", "w") => (0, 20_116_800),
        ("xfrm", "rot") => (0, 21_599_999),
        ("lin", "ang") | ("outerShdw", "dir") => (0, 21_599_999),
        ("outerShdw", "blurRad" | "dist") | ("softEdge", "rad") => (0, I32),
        ("gs", "pos") | ("alpha", "val") | ("alphaModFix", "amt") => (0, 100_000),
        ("rPr" | "endParaRPr", "sz") => (100, 400_000),
        ("rPr", "spc") => (-400_000, 400_000),
        ("rPr", "baseline") => (-I32, I32),
        ("pPr", "marL" | "marR") => (0, 51_206_400),
        ("spcPct", "val") => (0, 13_200_000),
        ("miter", "lim") | ("ds", "d" | "sp") => (0, I32),
        ("fillToRect", "l" | "t" | "r" | "b") => (-I32, I32),
        ("cNvPr", "id") => (1, I32),
        _ => return None,
    })
}

/// The XML is well formed, every number is a whole number in its range,
/// ids are unique and counted, and names are present.
fn check_xml(c: &Converted) {
    if c.xml.is_empty() {
        return;
    }
    let wrapped = format!("<p:wrap {NS}>{}</p:wrap>", c.xml);
    let doc = roxmltree::Document::parse(&wrapped)
        .unwrap_or_else(|e| panic!("not XML: {e}\n{}", &c.xml[..c.xml.len().min(600)]));
    let mut ids = Vec::new();
    for n in doc.descendants().filter(roxmltree::Node::is_element) {
        let el = n.tag_name().name();
        for a in n.attributes() {
            if let Some((lo, hi)) = range(el, a.name()) {
                let v: i64 = a.value().parse().unwrap_or_else(|_| {
                    panic!("{el}@{} is not a whole number: {:?}", a.name(), a.value())
                });
                assert!(
                    (lo..=hi).contains(&v),
                    "{el}@{} = {v} outside {lo}..={hi}",
                    a.name()
                );
            }
        }
        if el == "cNvPr" {
            ids.push(n.attribute("id").unwrap().parse::<u32>().unwrap());
            assert!(
                !n.attribute("name").unwrap_or("").is_empty(),
                "an object without a name"
            );
        }
        // Paths start with a move, and a freeform has at least one.
        if el == "path" && n.parent().is_some_and(|x| x.tag_name().name() == "pathLst") {
            let first = n
                .children()
                .find(roxmltree::Node::is_element)
                .map(|c| c.tag_name().name().to_string());
            assert_eq!(first.as_deref(), Some("moveTo"));
        }
    }
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), ids.len(), "duplicate shape ids");
    assert!(
        ids.iter().all(|i| *i >= 2 && *i < 2 + c.ids),
        "an id outside the range reported"
    );
    assert!(ids.contains(&c.id), "the top id is in the XML");
    assert_eq!(ids.len() as u32, c.ids, "every id counted is written");
    assert_eq!(c.parts.len(), ids.len(), "every object and group is listed");
}

fn mode(c: &Converted) -> Mode {
    choose(&c.report, Prefer::Shapes, SHAPE_CAP).mode
}

#[test]
fn basic_shapes_stay_what_they_are() {
    let c = run(
        r#"<rect id="r" x="10" y="10" width="30" height="20" fill="red"/><circle cx="70" cy="30" r="10" fill="blue"/><rect x="10" y="50" width="40" height="20" rx="5" fill="green"/><line x1="10" y1="90" x2="90" y2="80" stroke="black" stroke-width="2"/><path d="M60 60 L90 60 L75 80 Z" fill="orange"/>"#,
    );
    assert_eq!(mode(&c), Mode::Shapes);
    assert_eq!(c.report.objects(), 5);
    assert_eq!(c.xml.matches("prst=\"rect\"").count(), 1);
    assert_eq!(c.xml.matches("prst=\"ellipse\"").count(), 1);
    assert_eq!(c.xml.matches("prst=\"roundRect\"").count(), 1);
    assert!(
        c.xml.contains("<a:gd name=\"adj\" fmla=\"val 25000\"/>"),
        "5 of a 20 high rect is a quarter"
    );
    assert_eq!(c.xml.matches("<p:cxnSp>").count(), 1);
    assert!(c.xml.contains("flipV=\"1\""), "the line runs upward");
    assert_eq!(c.xml.matches("<a:custGeom>").count(), 1);
    assert!(c.xml.contains("name=\"r\""));
    // 100 user units are 4,572,000 EMU: the rect is 30 × 20 at (10, 10).
    assert!(
        c.xml
            .contains(r#"<a:off x="1371600" y="1371600"/><a:ext cx="1371600" cy="914400"/>"#),
        "{}",
        c.xml
    );
}

#[test]
fn a_figure_is_one_group_named_after_its_title_and_parts_after_their_labels() {
    let c = convert(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" viewBox="0 0 10 10"><title>Cell cycle</title><g id="nucleus"><title>The nucleus</title><rect width="4" height="4"/><rect x="5" width="4" height="4"/></g><g inkscape:label="Membrane" id="g7"><path aria-label="outer" d="M0 5h9"  stroke="black"/><path d="M0 7h9" stroke="black"/></g><g><rect y="8" width="1" height="1"/></g></svg>"#,
        &opts(),
    );
    check_xml(&c);
    let names: Vec<(&str, &str, u32)> = c
        .parts
        .iter()
        .map(|p| (p.kind, p.name.as_str(), p.depth))
        .collect();
    assert_eq!(names[0], ("group", "Cell cycle", 0));
    assert!(names.contains(&("group", "The nucleus", 1)));
    assert!(names.contains(&("group", "Membrane", 1)));
    assert!(names.contains(&("shape", "outer", 2)));
    // an unnamed group of one thing is not a group
    assert_eq!(c.parts.iter().filter(|p| p.kind == "group").count(), 3);
    assert!(c.xml.starts_with("<p:grpSp>"));
    let mut named = opts();
    named.name = Some("Figure 1 & more".into());
    let c = convert(
        &svg(r#"<rect width="5" height="5"/><rect x="6" width="5" height="5"/>"#),
        &named,
    );
    check_xml(&c);
    assert!(c.xml.contains(r#"name="Figure 1 &amp; more""#));
}

#[test]
fn current_colour_and_a_single_colour_take_the_tint() {
    let line_icon = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 4h16"/><circle cx="12" cy="14" r="4"/></svg>"#;
    let mut o = opts();
    let plain = convert(line_icon, &o);
    assert!(
        plain.xml.contains("srgbClr val=\"000000\""),
        "currentColor is black when nothing says otherwise"
    );
    assert!(!plain.xml.contains("010203"));
    assert_eq!(plain.tinted, None);
    o.tint = Some(Tint::Scheme("accent2".into()));
    let themed = convert(line_icon, &o);
    check_xml(&themed);
    assert_eq!(themed.tinted, Some("currentColor"));
    assert_eq!(
        themed.xml.matches("<a:schemeClr val=\"accent2\"/>").count(),
        2
    );
    assert!(!themed.xml.contains("srgbClr"));

    let filled = svg(
        r##"<path d="M0 0h10v10z" fill="#333"/><path d="M20 0h10v10z" fill="#333" fill-opacity="0.5"/>"##,
    );
    let c = convert(&filled, &o);
    assert_eq!(c.tinted, Some("single colour"));
    assert!(c
        .xml
        .contains("<a:schemeClr val=\"accent2\"><a:alpha val=\"50000\"/></a:schemeClr>"));
    o.tint = Some(Tint::Rgb([10, 20, 30]));
    assert!(convert(&filled, &o).xml.contains("0A141E"));

    // two colours: the tint is not forced on a drawing with colours of its own
    o.tint = Some(Tint::Scheme("tx1".into()));
    let two = convert(
        &svg(
            r#"<rect width="5" height="5" fill="red"/><rect x="6" width="5" height="5" fill="blue"/>"#,
        ),
        &o,
    );
    assert_eq!(two.tinted, None);
    assert!(!two.xml.contains("schemeClr"));
    o.tint = Some(Tint::Scheme("nope".into()));
    assert!(convert(&filled, &o)
        .report
        .error
        .unwrap()
        .contains("unknown theme colour"));
}

#[test]
fn fill_rules_are_baked_in_only_when_they_differ() {
    // A ring drawn with both squares in one direction: nonzero fills the hole.
    let same = run(r#"<path d="M0 0H40V40H0Z M10 10H30V30H10Z" fill="black"/>"#);
    assert_eq!(
        same.report.stats.get("fills rebuilt for their fill-rule"),
        Some(&1)
    );
    assert_eq!(
        same.xml.matches("<a:moveTo>").count(),
        1,
        "one solid square is left"
    );
    // The inner square the other way round: a real hole under either rule.
    let hole = run(r#"<path d="M0 0H40V40H0Z M10 10V30H30V10Z" fill="black"/>"#);
    assert_eq!(
        hole.report.stats.get("fills rebuilt for their fill-rule"),
        None
    );
    assert_eq!(hole.xml.matches("<a:moveTo>").count(), 2);
    let evenodd =
        run(r#"<path fill-rule="evenodd" d="M0 0H40V40H0Z M10 10H30V30H10Z" fill="black"/>"#);
    assert_eq!(
        evenodd
            .report
            .stats
            .get("fills rebuilt for their fill-rule"),
        None
    );
    // curves stay curves when nothing has to be rebuilt
    let curve = run(r#"<path d="M10 10 C 20 0, 40 0, 50 10 S 60 40, 30 40 Z" fill="teal"/>"#);
    assert!(curve.xml.contains("<a:cubicBezTo>"));
    assert_eq!(mode(&curve), Mode::Shapes);
}

#[test]
fn clips_cut_only_what_they_cross() {
    let inside = run(
        r#"<clipPath id="c"><rect width="50" height="50"/></clipPath><g clip-path="url(#c)"><circle cx="25" cy="25" r="10" fill="red"/></g>"#,
    );
    assert!(
        inside.xml.contains("prst=\"ellipse\""),
        "a clip that cuts nothing leaves the circle a circle"
    );
    let cut = run(
        r#"<clipPath id="c"><rect width="50" height="50"/></clipPath><g clip-path="url(#c)"><circle cx="50" cy="25" r="10" fill="red" stroke="blue" stroke-width="2"/></g>"#,
    );
    assert!(!cut.xml.contains("prst=\"ellipse\""));
    assert_eq!(
        cut.report
            .stats
            .get("strokes cut exactly (drawn as shapes)"),
        Some(&1)
    );
    assert_eq!(cut.report.objects(), 2, "the half disc and its cut outline");
    assert!(cut.report.warn.is_empty() && cut.report.approx.is_empty());
    let gone = run(
        r#"<clipPath id="c"><rect width="10" height="10"/></clipPath><g clip-path="url(#c)"><circle cx="70" cy="70" r="10" fill="red"/></g><rect width="5" height="5"/>"#,
    );
    assert_eq!(gone.report.objects(), 1, "what a clip hides is not written");
    let text = run(
        r#"<clipPath id="c"><text x="0" y="20">A</text></clipPath><rect clip-path="url(#c)" width="50" height="50"/>"#,
    );
    assert_eq!(
        text.report
            .warn
            .get("clip-path dropped (text in a clip path)"),
        Some(&1)
    );
    assert_eq!(mode(&text), Mode::Picture);
}

#[test]
fn the_figure_edge_cuts_like_svg_does() {
    let c = run(r#"<circle cx="100" cy="50" r="20" fill="red"/>"#);
    assert_eq!(
        c.report.stats.get("shapes cut at the edge of the figure"),
        Some(&1)
    );
    assert!(c.report.warn.is_empty());
    // nothing reaches past the frame: 914,400 + 4,572,000
    for cap in c.xml.split("<a:off x=\"").skip(1) {
        let x: i64 = cap.split('"').next().unwrap().parse().unwrap();
        assert!(x <= 914_400 + 4_572_000);
    }
    let out = run(r#"<rect x="200" y="200" width="10" height="10"/><rect width="5" height="5"/>"#);
    assert_eq!(out.report.objects(), 1);
}

#[test]
fn gradients_map_onto_the_box() {
    let lin = run(
        r##"<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><rect width="60" height="30" fill="url(#g)"/>"##,
    );
    assert!(lin.xml.contains("<a:lin ang=\"0\" scaled=\"0\"/>"));
    assert!(lin
        .xml
        .contains("<a:gs pos=\"0\"><a:srgbClr val=\"FF0000\"/></a:gs>"));
    assert!(lin
        .xml
        .contains("<a:gs pos=\"100000\"><a:srgbClr val=\"0000FF\"/></a:gs>"));
    assert!(
        lin.xml.matches("<a:gs ").count() > 2,
        "in-between stops for PowerPoint's linear-light blend"
    );
    assert_eq!(mode(&lin), Mode::Shapes);
    // A circular gradient on a wide rectangle: both programs draw a circle
    // to the far corner, so the rectangle's own box serves and stays one.
    let rad = run(
        r##"<defs><radialGradient id="g" gradientUnits="userSpaceOnUse" cx="30" cy="15" r="20"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#000000"/></radialGradient></defs><rect width="60" height="30" fill="url(#g)"/>"##,
    );
    assert!(rad.report.approx.is_empty(), "{:?}", rad.report.approx);
    assert!(rad.xml.contains("path=\"circle\"") && rad.xml.contains("prst=\"rect\""));
    // the gradient's edge (r = 20) lies 20 / 33.54 of the way to the far corner
    assert!(
        rad.xml
            .contains("<a:gs pos=\"59628\"><a:srgbClr val=\"000000\"/></a:gs>"),
        "{}",
        rad.xml
    );
    assert_eq!(mode(&rad), Mode::Shapes);
    // centred outside the shape: a frame that holds the centre, marked at its corners
    let off = run(
        r##"<defs><radialGradient id="g" gradientUnits="userSpaceOnUse" cx="80" cy="15" r="60"><stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#000000"/></radialGradient></defs><rect width="60" height="30" fill="url(#g)"/>"##,
    );
    assert_eq!(
        off.report
            .stats
            .get("radial gradients given a frame both programs measure alike"),
        Some(&1)
    );
    assert!(off.report.approx.is_empty(), "{:?}", off.report.approx);
    assert!(
        off.xml.contains(r#"<a:ext cx="3657600" cy="1371600"/>"#),
        "80 × 30 units: {}",
        off.xml
    );
    assert!(off.xml.contains("fillToRect l=\"100000\" t=\"50000\""));
    // an ellipse on the slide has no form in either program
    let oval = run(
        r##"<defs><radialGradient id="g"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs><rect width="60" height="30" fill="url(#g)"/>"##,
    );
    assert!(oval.report.approx.contains_key(
        "radial gradient: an ellipse on the slide, drawn as a circle of the same area"
    ));
    assert_eq!(mode(&oval), Mode::Picture);
    let own = run(
        r##"<defs><radialGradient id="g"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs><circle cx="50" cy="50" r="20" fill="url(#g)"/>"##,
    );
    assert!(own.report.approx.is_empty());
    assert!(own.xml.contains("prst=\"ellipse\""));
}

/// A freeform's box is the box of the curve as drawn: PowerPoint lays a
/// gradient over that box and LibreOffice over the frame, so the frame is
/// set to it and a handle beyond it is a point outside the path's box.
#[test]
fn a_freeforms_frame_is_the_drawn_curve_not_its_handles() {
    // a stadium whose end handles reach 0 and 100 while the curve reaches 6.25 and 93.75
    let c = run(
        r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs><path d="M25 20 H75 C100 20 100 60 75 60 H25 C0 60 0 20 25 20 Z" fill="url(#g)"/>"##,
    );
    assert!(c.report.warn.is_empty() && c.report.approx.is_empty());
    // 87.5 units wide from 6.25: 4,000,500 EMU from 1,200,150
    assert!(
        c.xml
            .contains(r#"<a:off x="1200150" y="1828800"/><a:ext cx="4000500" cy="1828800"/>"#),
        "{}",
        c.xml
    );
    assert!(c.xml.contains(r#"<a:path w="4000500" h="1828800">"#));
    assert!(
        c.xml.contains(r#"<a:pt x="-285750" y="1828800"/>"#),
        "a handle left of the frame: {}",
        c.xml
    );
    assert!(
        c.xml.contains(r#"<a:pt x="4286250" y="0"/>"#),
        "a handle right of it"
    );
}

#[test]
fn text_is_live_and_anchored() {
    let c = run(
        r##"<text x="50" y="40" font-size="10" text-anchor="middle" font-family="Georgia, serif" fill="#123456" font-weight="bold">Hello <tspan font-style="italic">there</tspan></text><text x="10" y="80" font-size="8">H<tspan baseline-shift="sub">2</tspan>O</text>"##,
    );
    assert_eq!(c.report.stats.get("text boxes"), Some(&2));
    assert!(c.xml.contains("txBox=\"1\""));
    assert!(c.xml.contains("algn=\"ctr\""));
    assert!(c.xml.contains("<a:t>Hello </a:t>") && c.xml.contains("<a:t>there</a:t>"));
    assert!(c.xml.contains("typeface=\"Georgia\""));
    assert!(c.xml.contains("b=\"1\"") && c.xml.contains("i=\"1\""));
    assert!(c.xml.contains("123456"));
    assert!(c.xml.contains("baseline=\"-"), "a subscript run");
    assert!(c.xml.contains("wrap=\"none\""));
    assert!(c
        .parts
        .iter()
        .any(|p| p.kind == "text" && p.name == "Text: Hello there"));
    assert_eq!(mode(&c), Mode::Shapes);
    // a font size of 10 user units on a 4,572,000 EMU wide figure of 100 units is 36 pt
    assert!(c.xml.contains("sz=\"3600\""), "{}", c.xml);
}

#[test]
fn an_embedded_picture_is_handed_back_with_a_token() {
    // a 1 × 1 PNG
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let c = run(&format!(
        r#"<image x="10" y="10" width="20" height="20" href="data:image/png;base64,{png}"/><image x="40" y="10" width="20" height="20" xlink:href="data:image/png;base64,{png}"/><image href="https://example.org/x.png" width="5" height="5"/>"#
    ));
    assert_eq!(c.report.stats.get("pictures"), Some(&2));
    assert_eq!(c.media.len(), 1, "the same bytes are one media part");
    assert_eq!(c.media[0].ext, "png");
    assert_eq!(c.xml.matches(&c.media[0].token).count(), 2);
    assert_eq!(
        c.report.warn.get("image: not a raster data URI, dropped"),
        Some(&1)
    );
}

#[test]
fn what_cannot_be_drawn_is_counted_never_silent() {
    let cases: &[(&str, &str)] = &[
        (
            // the blur over the shape, not under it: no glow PowerPoint has
            r#"<filter id="f"><feGaussianBlur stdDeviation="2" result="b"/><feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="b"/></feMerge></filter><rect filter="url(#f)" width="50" height="50"/>"#,
            "glow filter (blur + merge) dropped",
        ),
        (
            r#"<mask id="m"><rect width="50" height="50" fill="gray"/></mask><rect mask="url(#m)" width="50" height="50"/>"#,
            "mask dropped",
        ),
        (
            r#"<g style="mix-blend-mode:multiply"><rect width="50" height="50"/></g>"#,
            "mix-blend-mode multiply dropped",
        ),
        (
            r#"<foreignObject width="10" height="10"/><rect width="5" height="5"/>"#,
            "foreignObject dropped",
        ),
        (
            r#"<rect width="5" height="5" fill="var(--brand)"/>"#,
            "CSS var() not resolved",
        ),
    ];
    for (body, key) in cases {
        let c = run(body);
        assert!(c.report.warn.contains_key(*key), "{key}: {:?}", c.report);
        assert_eq!(mode(&c), Mode::Picture, "{key}");
    }
    let approx = run(
        r#"<g opacity="0.5"><rect width="30" height="30" fill="red"/><rect x="10" y="10" width="30" height="30" fill="blue"/></g>"#,
    );
    assert!(approx
        .report
        .approx
        .contains_key("group opacity pushed down to children"));
    assert_eq!(mode(&approx), Mode::Picture);
    // the same opacity over shapes that do not overlap changes nothing
    let apart = run(
        r#"<g opacity="0.5"><rect width="30" height="30" fill="red"/><rect x="50" y="50" width="30" height="30" fill="blue"/></g>"#,
    );
    assert!(apart.report.approx.is_empty());
    assert!(apart.xml.contains("<a:alpha val=\"50000\"/>"));
    // a mask of opaque white and black shapes is a clip
    let clip = run(
        r#"<mask id="m"><rect width="100" height="100" fill="white"/><circle cx="50" cy="50" r="10" fill="black"/></mask><rect mask="url(#m)" x="20" y="20" width="60" height="60" fill="red"/>"#,
    );
    assert_eq!(clip.report.stats.get("masks applied as clips"), Some(&1));
    assert!(clip.report.warn.is_empty());
    assert_eq!(mode(&clip), Mode::Shapes);
}

#[test]
fn hostile_input_ends_with_an_error_or_a_count_never_a_panic() {
    let o = opts();
    // not SVG, not XML, empty, no size
    for bad in [
        "",
        "<svg",
        "<html/>",
        "\u{0}\u{1}",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="0"/>"#,
    ] {
        let c = convert(bad, &o);
        assert!(c.xml.is_empty());
        assert!(
            c.report.error.is_some() || c.report.objects() == 0,
            "{bad:?}"
        );
        assert_eq!(mode(&c), Mode::Picture);
    }
    // numbers that are not finite, or beyond any slide
    let wild = convert(
        &svg(
            r#"<rect x="1e400" y="NaN" width="inf" height="10"/><path d="M 1e38 1e38 L -1e38 5 L 3e38 3e38 Z"/><circle cx="1e30" cy="1e30" r="1e30"/><rect transform="matrix(1e300 0 0 1e300 0 0)" width="5" height="5"/><rect transform="scale(0)" width="5" height="5"/><rect width="5" height="5"/><text x="1e30" y="5" font-size="1e30">x</text>"#,
        ),
        &o,
    );
    check_xml(&wild);
    // too many objects
    let mut many = String::new();
    for i in 0..6000 {
        many.push_str(&format!(
            r#"<rect x="{}" y="{}" width="1" height="1"/>"#,
            i % 100,
            i / 100
        ));
    }
    let c = convert(&svg(&many), &o);
    assert!(c.report.error.unwrap().contains("more than 5000 objects"));
    // one path with far too many points
    let mut d = String::from("M0 0");
    for i in 0..200_000 {
        d.push_str(&format!("L{} {}", i % 97, i % 89));
    }
    let c = convert(
        &svg(&format!(r#"<path d="{d}" fill="none" stroke="black"/>"#)),
        &o,
    );
    assert!(
        c.xml.is_empty()
            || c.report
                .warn
                .contains_key("path with too many points dropped")
            || c.report.error.is_some()
    );
    assert_eq!(mode(&c), Mode::Picture);
    // a frame that is no frame
    let mut none = opts();
    none.frame.w = 0;
    assert!(convert(&svg("<rect width='5' height='5'/>"), &none)
        .report
        .error
        .is_some());
    // the byte limit
    let small = Options {
        limits: Limits {
            bytes: 64,
            ..Limits::default()
        },
        ..opts()
    };
    assert!(convert(&svg("<rect width='5' height='5'/>"), &small)
        .report
        .error
        .unwrap()
        .contains("bytes"));
}

#[test]
fn ids_written_are_the_ids_counted() {
    // One object: no top group, so no id is spent on one.
    let one = run(r#"<rect width="10" height="10" fill="red"/>"#);
    assert_eq!((one.id, one.ids), (2, 1));
    // Several: the top group takes the last id.
    let two = run(r#"<rect width="10" height="10"/><rect x="20" width="10" height="10"/>"#);
    assert_eq!(two.ids, 3);
    assert_eq!(two.id, 4);
    assert_eq!(two.parts[0].id, 4);
    // Id 0 is no shape id, and ids do not wrap past u32::MAX.
    let three = svg(
        r#"<rect width="5" height="5"/><rect x="10" width="5" height="5"/><rect x="20" width="5" height="5"/>"#,
    );
    let zero = convert(&three, &Options::new(opts().frame, 0));
    assert!(zero.xml.is_empty());
    assert!(zero.report.error.unwrap().contains("id is 0"));
    let near = convert(&three, &Options::new(opts().frame, u32::MAX - 1));
    assert!(near.xml.is_empty());
    assert!(near.report.error.unwrap().contains("ids past"));
    let last = convert(
        &svg(r#"<rect width="5" height="5"/>"#),
        &Options::new(opts().frame, u32::MAX),
    );
    assert_eq!((last.id, last.ids), (u32::MAX, 1));
    assert!(last.report.error.is_none());
}

#[test]
fn svg_text_never_holds_a_media_token() {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let c = run(&format!(
        r#"<title>{{{{svgshape-media-1}}}}</title><image width="20" height="20" href="data:image/png;base64,{png}"/><rect id="{{{{svgshape-media-1}}}}" x="50" width="10" height="10"/><text x="10" y="80" font-size="8">{{{{{{svgshape-media-1}}}}}}</text>"#
    ));
    assert_eq!(c.media.len(), 1);
    let token = &c.media[0].token;
    assert_eq!(token, "{{svgshape-media-1}}", "the token keeps its form");
    assert_eq!(c.xml.matches(token.as_str()).count(), 1, "only the picture");
    assert!(!c.xml.replace(token.as_str(), "").contains("{{"));
    // The text reads back as written.
    let wrapped = format!("<p:wrap {NS}>{}</p:wrap>", c.xml);
    let doc = roxmltree::Document::parse(&wrapped).unwrap();
    let t: String = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "t")
        .filter_map(|n| n.text())
        .collect();
    assert_eq!(t, "{{{svgshape-media-1}}}");
    assert!(doc
        .descendants()
        .any(|n| n.attribute("name") == Some("{{svgshape-media-1}}")));
}

#[test]
fn a_root_style_with_a_color_prefix_still_gets_the_tint() {
    let text = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" style="color-interpolation-filters:sRGB"><rect width="10" height="10" fill="currentColor"/></svg>"#;
    let mut o = opts();
    o.tint = Some(Tint::Scheme("accent1".into()));
    let c = convert(text, &o);
    check_xml(&c);
    assert_eq!(c.tinted, Some("currentColor"));
    assert!(c.xml.contains("schemeClr val=\"accent1\""), "{}", c.xml);
}

#[test]
fn stretched_text_is_counted() {
    let c = run(r#"<text transform="scale(4 1)" x="5" y="40" font-size="8">wide</text>"#);
    assert!(
        c.report
            .approx
            .contains_key("text stretched unevenly set at one size (glyphs not stretched)"),
        "{:?}",
        c.report
    );
    assert_eq!(mode(&c), Mode::Picture);
    let squeezed = convert(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="100" viewBox="0 0 100 100" preserveAspectRatio="none"><text x="5" y="40" font-size="8">wide</text></svg>"#,
        &opts(),
    );
    assert_eq!(mode(&squeezed), Mode::Picture, "{:?}", squeezed.report);
    // A uniform scale is no approximation.
    let even = run(r#"<text transform="scale(2)" x="5" y="20" font-size="8">wide</text>"#);
    assert!(even.report.approx.is_empty(), "{:?}", even.report);
}

#[test]
fn an_inner_filter_that_replaces_an_outer_one_is_counted() {
    let c = run(
        r#"<filter id="o"><feDropShadow dx="1" dy="1" stdDeviation="1"/></filter><filter id="i"><feDropShadow dx="2" dy="2" stdDeviation="1"/></filter><g filter="url(#o)"><g filter="url(#i)"><rect width="20" height="20"/></g></g>"#,
    );
    assert!(
        c.report
            .warn
            .contains_key("filter dropped (an outer filter, replaced by an inner one)"),
        "{:?}",
        c.report
    );
    assert_eq!(mode(&c), Mode::Picture);
    let alone = run(
        r#"<filter id="i"><feDropShadow dx="2" dy="2" stdDeviation="1"/></filter><g><g filter="url(#i)"><rect width="20" height="20"/></g></g>"#,
    );
    assert!(alone.report.warn.is_empty(), "{:?}", alone.report);
}

#[test]
fn a_see_through_stroke_over_its_fill_in_an_opacity_group_is_counted() {
    let c = run(
        r#"<g opacity="0.5"><rect x="10" y="10" width="40" height="40" fill="red" stroke="blue" stroke-opacity="0.5" stroke-width="6"/></g>"#,
    );
    assert!(
        c.report
            .approx
            .contains_key("group opacity pushed down to children"),
        "{:?}",
        c.report
    );
    assert_eq!(mode(&c), Mode::Picture);
    // An opaque stroke is cut from the fill and drawn exactly.
    let opaque = run(
        r#"<g opacity="0.5"><rect x="10" y="10" width="40" height="40" fill="red" stroke="blue" stroke-width="6"/></g>"#,
    );
    assert!(opaque.report.approx.is_empty(), "{:?}", opaque.report);
}

#[test]
fn unknown_kinds_are_counted_under_bounded_keys() {
    let mut body = String::new();
    for i in 0..200 {
        body.push_str(&format!("<x{i}/>"));
    }
    body.push_str(&format!("<{}/>", "y".repeat(500)));
    body.push_str("<style>");
    for i in 0..200 {
        body.push_str(&format!("@r{} {{}} ", "q".repeat(i)));
    }
    body.push_str("</style><rect width=\"5\" height=\"5\"/>");
    let c = run(&body);
    let unknown: Vec<&String> = c
        .report
        .warn
        .keys()
        .filter(|k| k.starts_with("unknown element"))
        .collect();
    let rules: Vec<&String> = c
        .report
        .warn
        .keys()
        .filter(|k| k.starts_with("CSS @-rule"))
        .collect();
    assert_eq!(unknown.len(), 16 + 1, "{unknown:?}");
    assert_eq!(rules.len(), 16 + 1, "{rules:?}");
    assert!(
        c.report.warn.keys().all(|k| k.len() < 80),
        "{:?}",
        c.report.warn
    );
    assert_eq!(
        c.report.warn.get("unknown elements of other kinds skipped"),
        Some(&185)
    );
    assert_eq!(
        c.report.warn.get("CSS @-rules of other kinds dropped"),
        Some(&184)
    );
    assert!(choose(&c.report, Prefer::Shapes, SHAPE_CAP).lost.len() <= 40);
}

#[test]
fn text_placed_glyph_by_glyph_joins_in_linear_time() {
    // usvg makes one chunk per absolutely placed glyph; each joins the line.
    let n = 12_000;
    let xs: Vec<String> = (0..n).map(|i| format!("{:.2}", i as f64 * 0.6)).collect();
    let text = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8000 20"><text x="{}" y="10" font-size="1">{}</text></svg>"#,
        xs.join(" "),
        "a".repeat(n)
    );
    let t = std::time::Instant::now();
    let c = convert(&text, &opts());
    assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
    check_xml(&c);
    assert_eq!(c.report.stats.get("text boxes"), Some(&1), "{:?}", c.report);
    assert_eq!(
        c.report.stats.get("text runs joined on one line"),
        Some(&(n as u32 - 1))
    );
    // Past the bound on pieces, the text is dropped and counted.
    let n = 20_001;
    let xs: Vec<String> = (0..n).map(|i| format!("{}", i)).collect();
    let text = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30000 20"><text x="{}" y="10" font-size="1">{}</text></svg>"#,
        xs.join(" "),
        "a".repeat(n)
    );
    let c = convert(&text, &opts());
    assert!(
        c.report
            .warn
            .contains_key("text in too many separately placed pieces dropped"),
        "{:?}",
        c.report
    );
}

#[test]
fn a_marker_on_every_vertex_of_a_long_path_is_refused() {
    let mut marker = String::from(r#"<marker id="m" markerWidth="2" markerHeight="2">"#);
    for _ in 0..99 {
        marker.push_str(r#"<rect width="1" height="1"/>"#);
    }
    marker.push_str("</marker>");
    let mut d = String::from("M0 0");
    for i in 0..39_000 {
        d.push_str(&format!("L{} {}", i % 97, i % 89));
    }
    let t = std::time::Instant::now();
    let c = convert(
        &svg(&format!(
            r#"<defs>{marker}</defs><path d="{d}" fill="none" stroke="black" marker-mid="url(#m)"/>"#
        )),
        &opts(),
    );
    assert!(
        c.report
            .error
            .as_deref()
            .is_some_and(|e| e.contains("markers would be drawn too many times")),
        "{:?}",
        c.report
    );
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    // The same marker on a short path, and a long path with no marker, are drawn.
    let ok = run(&format!(
        r#"<defs>{marker}</defs><path id="p" d="M0 0L10 10L20 0" fill="none" stroke="black" marker-mid="url(#m)"/>"#
    ));
    assert!(ok.report.error.is_none());
    let plain = convert(
        &svg(&format!(
            r#"<defs>{marker}</defs><path d="{d}" fill="none" stroke="black"/>"#
        )),
        &opts(),
    );
    assert!(plain.report.error.is_none(), "{:?}", plain.report);
}

#[test]
fn a_picture_drawn_twice_is_charged_once() {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let o = Options {
        limits: Limits {
            pictures_bytes: 100,
            ..Limits::default()
        },
        ..opts()
    };
    let c = convert(
        &svg(&format!(
            r##"<defs><image id="i" width="20" height="20" href="data:image/png;base64,{png}"/></defs><use href="#i"/><use href="#i" x="30"/><image x="60" width="20" height="20" href="data:image/png;base64,{png}"/>"##
        )),
        &o,
    );
    check_xml(&c);
    assert_eq!(c.report.stats.get("pictures"), Some(&3), "{:?}", c.report);
    assert!(c.report.warn.is_empty(), "{:?}", c.report);
    assert_eq!(c.media.len(), 1);
}

fn testset() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../svg/testset")
}

/// Every file of the test set: what the rule decides, how many objects,
/// and the names of what was dropped or approximated. Run with
/// `UPDATE_EXPECT=1` to rewrite the file after a deliberate change.
#[test]
fn the_test_set_gets_the_pinned_answers() {
    let mut got: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut groups: Vec<PathBuf> = std::fs::read_dir(testset())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    groups.sort();
    for g in groups {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&g)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "svg"))
            .collect();
        files.sort();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            let c = convert(
                &text,
                &Options::new(
                    Frame {
                        x: 0,
                        y: 0,
                        w: 12_193_200,
                        h: 6_858_000,
                    },
                    2,
                ),
            );
            check_xml(&c);
            let ch = choose(&c.report, Prefer::Shapes, SHAPE_CAP);
            let id = format!(
                "{}/{}",
                g.file_name().unwrap().to_string_lossy(),
                f.file_name().unwrap().to_string_lossy()
            );
            got.insert(
                id,
                serde_json::json!({
                    "mode": if ch.mode == Mode::Shapes { "shapes" } else { "picture" },
                    "shapes": c.report.stats.get("shapes").copied().unwrap_or(0),
                    "text boxes": c.report.stats.get("text boxes").copied().unwrap_or(0),
                    "pictures": c.report.stats.get("pictures").copied().unwrap_or(0),
                    "warn": c.report.warn.keys().collect::<Vec<_>>(),
                    "approx": c.report.approx.keys().collect::<Vec<_>>(),
                }),
            );
        }
    }
    assert_eq!(got.len(), 39, "the test set has 39 files");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/testset_expect.json");
    let text = serde_json::to_string_pretty(&got).unwrap() + "\n";
    if std::env::var_os("UPDATE_EXPECT").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let want = std::fs::read_to_string(&path)
        .expect("tests/testset_expect.json (UPDATE_EXPECT=1 writes it)");
    let want: BTreeMap<String, serde_json::Value> = serde_json::from_str(&want).unwrap();
    for (id, g) in &got {
        assert_eq!(Some(g), want.get(id), "{id}");
    }
    let shapes = got.values().filter(|v| v["mode"] == "shapes").count();
    // One more than the Python converter's 33: the schematic-figure
    // engine's demo, whose glows are drawn here and dropped there.
    assert_eq!(
        shapes, 34,
        "34 of the 39 are native shapes, 5 stay pictures"
    );
}

/// What the schematic-figure engine writes: parts named by `data-part`, the
/// page under the figure marked by its role, everything inside one wrapper
/// group with the id "root", the figure's name on the `<svg>` itself.
#[test]
fn a_schematic_engines_parts_keep_their_names() {
    let c = convert(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40" data-name="cool-night"><rect width="100" height="40" fill="#fff" data-role="background"/><g id="root"><g data-part="flowering"><rect x="60" y="10" width="30" height="20" fill="#5a9a4a"/><text x="75" y="22" font-size="6" text-anchor="middle" data-role="label">Flowering later</text></g><g data-part="arrow"><path data-part="arrow-shaft" d="M40 20H55" stroke="#333" fill="none"/><polygon data-part="arrowhead" points="55,18 59,20 55,22" fill="#333"/></g></g></svg>"##,
        &opts(),
    );
    check_xml(&c);
    assert_eq!(mode(&c), Mode::Shapes, "{:?}", c.report);
    let names: Vec<(&str, &str, u32)> = c
        .parts
        .iter()
        .map(|p| (p.name.as_str(), p.kind, p.depth))
        .collect();
    assert_eq!(names[0], ("cool-night", "group", 0), "{names:?}");
    // the wrapper is no part: the parts are the figure's own children
    assert!(!names.iter().any(|n| n.0 == "root"), "{names:?}");
    // a name wrapped around one ready-made group is that group's name
    let wrapped = run(
        r##"<g data-part="arrow-1"><g data-part="arrow"><path d="M40 20H55" stroke="#333" fill="none"/><polygon points="55,18 59,20 55,22" fill="#333"/></g></g><rect width="5" height="5"/>"##,
    );
    assert!(wrapped
        .parts
        .iter()
        .any(|p| p.name == "arrow-1" && p.kind == "group"));
    assert!(!wrapped.parts.iter().any(|p| p.name == "arrow"));
    for want in [
        ("background", "shape", 1),
        ("flowering", "group", 1),
        ("arrow", "group", 1),
        ("arrow-shaft", "shape", 2),
        ("arrowhead", "shape", 2),
    ] {
        assert!(names.contains(&want), "{want:?} in {names:?}");
    }
}

/// A glow is the shape's own blur under it. In one plain colour that is a
/// shadow with no offset; anything else gets a blurred copy of itself.
#[test]
fn a_glow_is_a_shadow_or_a_blurred_copy_under_the_shape() {
    let filter = r#"<filter id="g" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="2" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>"#;
    let plain = run(&format!(
        r##"{filter}<rect x="20" y="20" width="40" height="10" fill="#e8322b" filter="url(#g)"/>"##
    ));
    check_xml(&plain);
    assert_eq!(mode(&plain), Mode::Shapes, "{:?}", plain.report);
    assert_eq!(
        plain
            .report
            .stats
            .get("glows -> a shadow of the shape's colour"),
        Some(&1)
    );
    assert!(plain.xml.contains("outerShdw") && plain.xml.contains("dist=\"0\""));
    assert!(plain.xml.contains("E8322B"));
    assert_eq!(plain.ids, 1);

    let shaded = run(&format!(
        r##"<linearGradient id="l" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#e8322b" stop-opacity="0"/><stop offset="0.5" stop-color="#e8322b"/><stop offset="1" stop-color="#e8322b" stop-opacity="0"/></linearGradient>{filter}<rect x="20" y="20" width="40" height="10" fill="url(#l)" filter="url(#g)"/>"##
    ));
    check_xml(&shaded);
    assert_eq!(mode(&shaded), Mode::Shapes, "{:?}", shaded.report);
    assert_eq!(
        shaded
            .report
            .stats
            .get("glows -> a blurred copy under the shape"),
        Some(&1)
    );
    // two shapes in a group: the blurred one first (under), then the sharp one
    assert_eq!(shaded.ids, 3);
    assert_eq!(shaded.report.stats.get("shapes"), Some(&2));
    let blur = shaded.xml.find("<a:blur ").expect("a blur");
    let second = shaded.xml.rfind("<p:sp>").unwrap();
    assert!(blur < second, "the blurred copy is drawn first");
    assert_eq!(shaded.xml.matches("<a:blur ").count(), 1);
    assert_eq!(
        shaded.xml.matches("gradFill").count(),
        4,
        "both keep the gradient"
    );
    // grow: the blur reaches past the shape, as the SVG's does; its radius
    // is three standard deviations (2 user units each, in EMU on the slide)
    let rad: f64 = shaded.xml[blur..]
        .split("rad=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .unwrap()
        .parse()
        .unwrap();
    let per_unit = shaded.placed.unwrap().w as f64 / shaded.size.0;
    assert!(
        (rad / (6.0 * per_unit) - 1.0).abs() < 0.01,
        "{rad} for {per_unit}"
    );
    assert!(shaded.xml[blur..].starts_with("<a:blur rad=") && shaded.xml.contains("grow=\"1\""));
}

/// With `loose` the figure's parts are top-level elements, each with the
/// declarations it needs, and no two share a name.
#[test]
fn loose_parts_lie_on_the_slide_with_names_of_their_own() {
    let body = r##"<g id="box"><rect width="10" height="10" fill="#246"/></g><g data-part="arrow"><path d="M12 5H20" stroke="#333" fill="none"/><path d="M12 7H20" stroke="#333" fill="none"/></g><g data-part="arrow"><path d="M22 5H30" stroke="#333" fill="none"/><path d="M22 7H30" stroke="#333" fill="none"/></g>"##;
    let mut o = opts();
    o.loose = true;
    o.decl =
        r#" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#.into();
    let c = convert(&svg(body), &o);
    assert_eq!(mode(&c), Mode::Shapes, "{:?}", c.report);
    assert_eq!(c.tops.len(), 3);
    assert_eq!(c.id, c.tops[0]);
    let tops: Vec<&str> = c
        .parts
        .iter()
        .filter(|p| p.depth == 0)
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(tops, ["!!box", "!!arrow", "!!arrow 2"]);
    // a part the SVG did not name keeps its made-up name: no `!!`
    let mixed = convert(
        &svg(
            r#"<g id="box"><rect width="10" height="10"/></g><rect x="20" width="5" height="5"/>"#,
        ),
        &o,
    );
    let names: Vec<&str> = mixed.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names[0], "!!box");
    assert!(names[1].starts_with("Rectangle"), "{names:?}");
    // each top element is well formed alone, with the declaration it was given
    assert_eq!(c.xml.matches("xmlns:r=").count(), 3);
    let wrapped = format!(
        r#"<w xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">{}</w>"#,
        c.xml
    );
    let doc = roxmltree::Document::parse(&wrapped).unwrap();
    assert_eq!(
        doc.root_element()
            .children()
            .filter(|n| n.is_element())
            .count(),
        3
    );
    // every id from first_id is used once, and no group was made around them
    let mut ids: Vec<u32> = doc
        .descendants()
        .filter(|n| {
            n.has_tag_name((
                "http://schemas.openxmlformats.org/presentationml/2006/main",
                "cNvPr",
            ))
        })
        .map(|n| n.attribute("id").unwrap().parse().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, (o.first_id..o.first_id + c.ids).collect::<Vec<_>>());
    // one object stays one object
    let one = convert(&svg(r#"<rect width="10" height="10"/>"#), &o);
    assert_eq!(one.tops, vec![one.id]);
}

/// A designed slide figure drawn with the schematic-figure engine
/// (docs/examples/flc-mechanism/figure.js): all of it native, its two rows
/// and their parts by the names the drawing gave them, every label live.
#[test]
fn a_designed_schematic_is_all_native_with_its_parts_named() {
    let svg = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/flc-mechanism.svg"),
    )
    .unwrap();
    let c = convert(&svg, &opts());
    check_xml(&c);
    assert_eq!(mode(&c), Mode::Shapes, "{:?}", c.report);
    assert!(
        c.report.warn.is_empty() && c.report.approx.is_empty(),
        "{:?}",
        c.report
    );
    assert_eq!(c.report.stats.get("text boxes"), Some(&17));
    assert_eq!(c.parts[0].name, "flc-mechanism");
    let rows: Vec<&str> = c
        .parts
        .iter()
        .filter(|p| p.depth == 1)
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(rows, ["warm-night", "cool-night"]);
    for part in [
        "night",
        "thermometer",
        "flc-gene",
        "flc-transcripts",
        "flc-blocks-ft",
        "ft-gene",
        "plant",
        "rosette",
    ] {
        assert!(
            c.parts.iter().any(|p| p.name == part && p.kind == "group"),
            "{part}"
        );
    }
}

/// Loose names are never shared, whatever the SVG calls its parts: a part
/// already called like another one's numbered name, a name that only
/// differs by a leading `!`, and names as long as a name may be.
#[test]
fn loose_names_never_collide() {
    let mut o = opts();
    o.loose = true;
    let tops = |body: &str| -> Vec<String> {
        let c = convert(&svg(body), &o);
        assert!(c.report.error.is_none(), "{:?}", c.report);
        c.parts
            .iter()
            .filter(|p| p.depth == 0)
            .map(|p| p.name.clone())
            .collect()
    };
    let unique = |names: &[String]| {
        let mut seen = std::collections::HashSet::new();
        assert!(names.iter().all(|n| seen.insert(n.clone())), "{names:?}");
        assert!(
            names
                .iter()
                .all(|n| n.starts_with("!!") && n.chars().count() <= 80),
            "{names:?}"
        );
    };
    let part = |name: &str, x: u32| {
        format!(
            r#"<g data-part="{name}"><rect x="{x}" width="5" height="5"/><rect x="{x}" y="10" width="5" height="5"/></g>"#
        )
    };
    let numbered = tops(&[part("arrow", 0), part("arrow", 10), part("arrow 2", 20)].concat());
    unique(&numbered);
    assert_eq!(numbered[..2], ["!!arrow", "!!arrow 2"]);
    unique(&tops(
        &[part("a", 0), part("!a", 10), part("!!a", 20)].concat(),
    ));
    let long = "n".repeat(80);
    unique(&tops(
        &[
            part(&long, 0),
            part(&long, 10),
            part(&format!("{}xy", &long[..78]), 20),
        ]
        .concat(),
    ));
}

/// A figure drawn as one named group is opened up when its parts are to lie
/// loose: the parts are that group's children, not the one group.
#[test]
fn a_figure_that_is_one_group_is_opened_up_when_loose() {
    let body = r#"<g data-part="pathway"><g data-part="a"><rect width="5" height="5"/><rect y="10" width="5" height="5"/></g><g data-part="b"><rect x="20" width="5" height="5"/><rect x="20" y="10" width="5" height="5"/></g></g>"#;
    let grouped = run(body);
    assert_eq!(grouped.parts[0].name, "pathway");
    let mut o = opts();
    o.loose = true;
    let c = convert(&svg(body), &o);
    check_ids(&c, &o);
    let tops: Vec<&str> = c
        .parts
        .iter()
        .filter(|p| p.depth == 0)
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(tops, ["!!a", "!!b"]);
    assert_eq!(c.tops.len(), 2);
    assert!(!c.xml.contains("pathway"));
}

/// Every id written is one of the ids counted, once.
fn check_ids(c: &Converted, o: &Options) {
    let wrapped = format!(
        r#"<w xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">{}</w>"#,
        c.xml
    );
    let doc = roxmltree::Document::parse(&wrapped).unwrap();
    let mut seen = std::collections::HashSet::new();
    for n in doc.descendants().filter(|n| n.tag_name().name() == "cNvPr") {
        let id: u32 = n.attribute("id").unwrap().parse().unwrap();
        assert!(id >= o.first_id && id < o.first_id + c.ids, "{id}");
        assert!(seen.insert(id), "id {id} twice");
    }
}

/// A glow's blurred copies hold the path's points a second time, and the
/// figure's point budget counts them.
#[test]
fn blurred_copies_count_against_the_point_budget() {
    let filter = r##"<filter id="g" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="1" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter><linearGradient id="l"><stop offset="0" stop-color="#e00"/><stop offset="1" stop-color="#00e"/></linearGradient>"##;
    // one saw-edged strip of about 9,000 points (it never crosses itself, so
    // every point is written), drawn ten times: under the budget of 150,000
    // plain, over it when every one glows
    let mut d = String::from("M0 8");
    for i in 0..9000 {
        d.push_str(&format!(" L{:.2} {}", f64::from(i) * 0.01, i % 2));
    }
    d.push_str(" L90 8 Z");
    let many = |glow: bool| -> String {
        let f = if glow { r#" filter="url(#g)""# } else { "" };
        (0..10)
            .map(|k| format!(r#"<path d="{d}" transform="translate(0 {k})" fill="url(#l)"{f}/>"#))
            .collect()
    };
    let plain = convert(&svg(&format!("{filter}{}", many(false))), &opts());
    assert!(plain.report.error.is_none(), "{:?}", plain.report.error);
    let glowing = convert(&svg(&format!("{filter}{}", many(true))), &opts());
    let why = glowing.report.error.expect("over the point budget");
    assert!(why.contains("points"), "{why}");
}

/// A name around one drawn line with markers is not the line's name: the
/// line keeps its own.
#[test]
fn a_wrapping_name_renames_a_group_not_a_line_with_markers() {
    let c = run(
        r#"<defs><marker id="m" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto"><path d="M0 0L10 5L0 10z"/></marker></defs><g id="arrows"><line id="main" x1="5" y1="5" x2="60" y2="5" stroke="black" marker-end="url(#m)"/></g><rect y="20" width="5" height="5"/>"#,
    );
    assert!(c.parts.iter().any(|p| p.name == "main"), "{:?}", c.parts);
    assert!(!c.parts.iter().any(|p| p.name == "arrows"), "{:?}", c.parts);
}

/// A filter on a picture is not drawn, and is counted.
#[test]
fn a_filter_on_a_picture_is_counted() {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let c = run(&format!(
        r#"<filter id="s"><feDropShadow dx="1" dy="1" stdDeviation="1"/></filter><image filter="url(#s)" width="10" height="10" href="data:image/png;base64,{png}"/>"#
    ));
    assert!(
        c.report.warn.contains_key("filter on a picture dropped"),
        "{:?}",
        c.report
    );
    assert_eq!(mode(&c), Mode::Picture);
}
