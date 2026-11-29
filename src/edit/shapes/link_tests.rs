//! Links: `format_text`'s `link` on words and paragraphs, `set_link` on a
//! shape, the relationships they leave, and what `deck_read` prints of a
//! link, on decks PowerPoint saved (the timing corpus).

use chimaera_plugin_api::serde_json::{json, Value};

use crate::edit::testkit::{corpus, pkg_of};
use crate::edit::{rels, Cx, Done, Fail, NoFiles, Pkg, HYPERLINK};
use crate::pptx::Shape;
use crate::read;

fn run(pkg: &mut Pkg, op: &Value) -> Result<Done, Fail> {
    let mut cx = Cx::new(pkg, &NoFiles, 7);
    crate::edit::apply_one(&mut cx, op)
}

fn ok(pkg: &mut Pkg, op: Value) -> Done {
    let d = run(pkg, &op).unwrap_or_else(|e| panic!("{op}: {e:?}"));
    pkg.deck().expect("the deck still reads");
    d
}

fn bad(pkg: &mut Pkg, op: Value) -> String {
    let before = pkg.changes();
    match run(pkg, &op) {
        Err(Fail::Bad(s)) => {
            assert_eq!(pkg.changes(), before, "a refusal changed the package");
            s
        }
        other => panic!("{op}: expected Bad, got {other:?}"),
    }
}

fn part_of(pkg: &Pkg, slide: u32) -> String {
    crate::edit::slide_at(pkg, slide).unwrap().part
}

fn xml(pkg: &Pkg, slide: u32) -> String {
    pkg.text(&part_of(pkg, slide)).unwrap().to_string()
}

fn rels_xml(pkg: &Pkg, slide: u32) -> String {
    pkg.text(&crate::pptx::rels_name(&part_of(pkg, slide)))
        .unwrap()
        .to_string()
}

/// The slide's external hyperlink relationships: (id, target).
fn links(pkg: &Pkg, slide: u32) -> Vec<(String, String)> {
    rels(pkg, &part_of(pkg, slide))
        .unwrap()
        .into_iter()
        .filter(|r| r.external && r.kind == HYPERLINK)
        .map(|r| (r.id, r.target))
        .collect()
}

fn shape(pkg: &Pkg, slide: u32, id: u32) -> Shape {
    pkg.deck()
        .unwrap()
        .slides
        .iter()
        .find(|s| s.id == slide)
        .unwrap()
        .shapes
        .iter()
        .find(|s| s.id == id)
        .unwrap()
        .clone()
}

fn inventory(pkg: &Pkg, slide: u32) -> String {
    let deck = pkg.deck().unwrap();
    read::inventory(deck.slides.iter().find(|s| s.id == slide).unwrap()).join("\n")
}

/// A web link on words: the run split, `a:hlinkClick` in the run's
/// properties where the schema puts it, one external relationship with
/// the target escaped in XML, and the reader gives the target back as
/// written.
#[test]
fn a_web_link_on_words_is_written_where_powerpoint_writes_it() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let target = "https://example.org/a?b=1&c=\"2\"";
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "text": "Second", "link": target}),
    );
    assert!(
        d.line
            .contains("link \"https://example.org/a?b=1&c=\\\"2\\\"\""),
        "{}",
        d.line
    );
    let x = xml(&pkg, 256);
    let l = links(&pkg, 256);
    assert_eq!(l.len(), 1, "{l:?}");
    let (rid, t) = &l[0];
    assert_eq!(t, target);
    assert!(rels_xml(&pkg, 256).contains(
        "Target=\"https://example.org/a?b=1&amp;c=&quot;2&quot;\" TargetMode=\"External\""
    ));
    assert!(
        x.contains(&format!(
            "<a:r><a:rPr sz=\"2800\"><a:hlinkClick r:id=\"{rid}\"/></a:rPr><a:t>Second</a:t></a:r><a:r><a:rPr sz=\"2800\"/><a:t> point</a:t></a:r>"
        )),
        "{x}"
    );
    let s = shape(&pkg, 256, 3);
    assert_eq!(s.links.len(), 1);
    assert_eq!(s.links[0].para, Some(1));
    assert_eq!(s.links[0].text, "Second");
    assert_eq!(
        s.links[0].rel,
        Some(("hyperlink".into(), target.into(), true))
    );
    let inv = inventory(&pkg, 256);
    assert!(
        inv.contains("¶2 \"Second\" link \"https://example.org/a?b=1&c=\\\"2\\\"\""),
        "{inv}"
    );
    // The same target again, on other words: the relationship is reused.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 3, "link": target}),
    );
    assert_eq!(links(&pkg, 256).len(), 1);
    assert_eq!(shape(&pkg, 256, 3).links.len(), 2);
}

/// A link among the other run properties keeps the schema's order:
/// after the fill and the typeface, before `a:rtl` and `a:extLst`.
#[test]
fn a_link_lands_in_schema_order_among_other_run_properties() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let part = part_of(&pkg, 256);
    let t = pkg.text(&part).unwrap().replacen(
        "<a:rPr sz=\"2800\"/><a:t>Second point",
        "<a:rPr sz=\"2800\"><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill><a:latin typeface=\"Arial\"/><a:rtl val=\"0\"/></a:rPr><a:t>Second point",
        1,
    );
    pkg.set(&part, t.into_bytes()).unwrap();
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "link": "https://example.org"}),
    );
    let x = xml(&pkg, 256);
    let rid = &links(&pkg, 256)[0].0;
    assert!(
        x.contains(&format!(
            "<a:latin typeface=\"Arial\"/><a:hlinkClick r:id=\"{rid}\"/><a:rtl val=\"0\"/></a:rPr>"
        )),
        "{x}"
    );
}

/// A mail link built from its parts, then a web link in its place, then no
/// link: each relationship nothing refers to any more is dropped.
#[test]
fn a_mail_link_is_built_replaced_and_taken_off() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let before = rels_xml(&pkg, 256);
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 1, "link": {"mail": "ada@example.org", "subject": "Ada's slides"}}),
    );
    assert!(
        d.line
            .contains("mailto:ada@example.org?subject=Ada%E2%80%99s%20slides"),
        "{}",
        d.line
    );
    assert_eq!(
        links(&pkg, 256)
            .iter()
            .map(|l| l.1.as_str())
            .collect::<Vec<_>>(),
        ["mailto:ada@example.org?subject=Ada%E2%80%99s%20slides"]
    );
    let inv = inventory(&pkg, 256);
    assert!(inv.contains("¶1 \"First point\" mail link \"mailto:ada@example.org?subject=Ada%E2%80%99s%20slides\""), "{inv}");
    // A web link in its place: the mail relationship goes.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 1, "link": "https://example.org"}),
    );
    assert_eq!(
        links(&pkg, 256)
            .iter()
            .map(|l| l.1.as_str())
            .collect::<Vec<_>>(),
        ["https://example.org"]
    );
    // No link: the run's link and its relationship go; the slide is as it
    // was but for the run properties PowerPoint writes as it is.
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "link": "none"}),
    );
    assert!(d.line.contains("no link"), "{}", d.line);
    assert!(links(&pkg, 256).is_empty());
    assert!(!xml(&pkg, 256).contains("hlinkClick"));
    assert_eq!(rels_xml(&pkg, 256), before);
    assert!(shape(&pkg, 256, 3).links.is_empty());
}

/// A link to the shape itself: on a picture, a text shape and a group, in
/// `p:cNvPr` before its `a:extLst`; replaced, then taken off.
#[test]
fn a_link_on_a_shape_goes_in_its_non_visual_properties() {
    let mut pkg = pkg_of(&corpus("objects"));
    let d = ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/2", "link": "https://example.org/pic"}),
    );
    assert!(
        d.line
            .contains("a click on it opens \"https://example.org/pic\""),
        "{}",
        d.line
    );
    let rid = links(&pkg, 256)[0].0.clone();
    assert!(xml(&pkg, 256).contains(&format!(
        "<p:cNvPr id=\"2\" name=\"Pic\" descr=\"pptx-corpus-picture.png\"><a:hlinkClick r:id=\"{rid}\"/></p:cNvPr>"
    )));
    assert!(inventory(&pkg, 256).contains("· link \"https://example.org/pic\""));
    ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/5", "link": {"mail": ["a@example.org", "b@example.org"]}}),
    );
    assert!(inventory(&pkg, 256).contains("· mail link \"mailto:a@example.org,b@example.org\""));
    // A shape with an a:extLst in its cNvPr: the link goes before it.
    let part = part_of(&pkg, 256);
    let t = pkg.text(&part).unwrap().replacen(
        "<p:cNvPr id=\"9\" name=\"Rotated\"/>",
        "<p:cNvPr id=\"9\" name=\"Rotated\"><a:extLst><a:ext uri=\"{X}\"/></a:extLst></p:cNvPr>",
        1,
    );
    pkg.set(&part, t.into_bytes()).unwrap();
    ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/9", "link": "https://example.org/pic"}),
    );
    assert!(
        xml(&pkg, 256).contains(&format!(
            "<p:cNvPr id=\"9\" name=\"Rotated\"><a:hlinkClick r:id=\"{rid}\"/><a:extLst>"
        )),
        "the relationship is reused"
    );
    assert_eq!(links(&pkg, 256).len(), 2);
    // Replaced and taken off: what nothing refers to goes.
    ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/2", "link": "https://example.org/other"}),
    );
    assert_eq!(links(&pkg, 256).len(), 3, "the old one is still #9's");
    for id in [2, 5, 9] {
        ok(
            &mut pkg,
            json!({"op": "set_link", "shape": format!("256/{id}"), "link": "none"}),
        );
    }
    assert!(links(&pkg, 256).is_empty());
    assert!(!xml(&pkg, 256).contains("hlink"));
    let d = ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/2", "link": "none"}),
    );
    assert!(
        d.line.contains("it had no link; nothing changed"),
        "{}",
        d.line
    );
}

#[test]
fn a_link_that_is_not_web_or_mail_is_refused_and_changes_nothing() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    for (op, why) in [
        (
            json!({"op": "format_text", "shape": "256/3", "link": "file:///etc/passwd"}),
            "a link to a file",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "link": {"slide": 257}}),
            "another slide",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "link": "mailto:a@example.org?attach=/x"}),
            "subject, cc, bcc and body only",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "link": {"mail": "a@example.org", "body": "a\nb"}}),
            "one line",
        ),
        (
            json!({"op": "set_link", "shape": "256/3", "link": "javascript:alert(1)"}),
            "another program",
        ),
        (json!({"op": "set_link", "shape": "256/3"}), "give link"),
        (
            json!({"op": "format_text", "shape": "256/3", "text": "nowhere", "link": "https://example.org"}),
            "no paragraph holds",
        ),
    ] {
        let said = match run(&mut pkg, &op) {
            Err(Fail::Bad(s)) | Err(Fail::Gone(s)) => s,
            other => panic!("{op}: {other:?}"),
        };
        assert!(said.contains(why), "{op}: {said}");
        assert!(pkg.changes().is_empty(), "{op}");
    }
    // A key that is not the operation's is refused before anything runs.
    let e = bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": "x", "link": "https://example.org"}),
    );
    assert!(e.contains("has no \"link\""), "{e}");
}

/// Links of other kinds a deck already has are named as what they are,
/// quoted and escaped, never dropped; a slide's link lines are bounded.
#[test]
fn deck_read_names_every_kind_of_link_and_bounds_them() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let part = part_of(&pkg, 256);
    let rels_part = crate::pptx::rels_name(&part);
    let r = pkg.text(&rels_part).unwrap().replacen(
        "</Relationships>",
        "<Relationship Id=\"rId90\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slide2.xml\"/><Relationship Id=\"rId91\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"file:///C:/x&quot;.docx\" TargetMode=\"External\"/></Relationships>",
        1,
    );
    pkg.set(&rels_part, r.into_bytes()).unwrap();
    let t = pkg
        .text(&part)
        .unwrap()
        .replacen(
            "<a:rPr sz=\"2800\"/><a:t>First point",
            "<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"rId90\" action=\"ppaction://hlinksldjump\"/></a:rPr><a:t>First point",
            1,
        )
        .replacen(
            "<a:rPr sz=\"2800\"/><a:t>Second point",
            "<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"rId91\"/></a:rPr><a:t>Second point",
            1,
        )
        .replacen(
            "<a:rPr sz=\"2800\"/><a:t>Third point",
            "<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"\" action=\"ppaction://hlinkshowjump?jump=nextslide\"/><a:hlinkMouseOver r:id=\"rId99\"/></a:rPr><a:t>Third point",
            1,
        )
        .replacen(
            "<p:cNvPr id=\"3\" name=\"Body\"/>",
            "<p:cNvPr id=\"3\" name=\"Body\"><a:hlinkClick r:id=\"\" action=\"ppaction://program\"/></p:cNvPr>",
            1,
        );
    pkg.set(&part, t.into_bytes()).unwrap();
    let inv = inventory(&pkg, 256);
    for want in [
        "· action \"ppaction://program\"",
        "¶1 \"First point\" jumps to another slide (\"slide2.xml\")",
        "¶2 \"Second point\" link to a file or program \"file:///C:/x\\\".docx\"",
        "¶3 \"Third point\" jumps to the next slide",
        "¶3 \"Third point\" on hover: link (its relationship is missing)",
    ] {
        assert!(inv.contains(want), "{want}\n{inv}");
    }
    // Many links: the shape's are cut at LINK_LINES_MAX with a count.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let text: Vec<String> = (0..30).map(|i| format!("w{i}")).collect();
    ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": text.join("\n")}),
    );
    for i in 0..30 {
        ok(
            &mut pkg,
            json!({"op": "format_text", "shape": "256/3", "paras": i + 1, "link": format!("https://example.org/{i}")}),
        );
    }
    let s = shape(&pkg, 256, 3);
    assert_eq!(s.links.len(), crate::pptx::LINKS_KEPT);
    assert_eq!(s.links_more, 30 - crate::pptx::LINKS_KEPT);
    let inv = inventory(&pkg, 256);
    assert_eq!(
        inv.matches(" link \"https://example.org/").count(),
        read::LINK_LINES_MAX
    );
    assert!(
        inv.contains(&format!("… and {} more links", 30 - read::LINK_LINES_MAX)),
        "{inv}"
    );
}

// ---- review findings ----

/// Replace `from` by `to` once in a part.
fn edit_part(pkg: &mut Pkg, part: &str, from: &str, to: &str) {
    let t = pkg.text(part).unwrap().to_string();
    assert!(t.contains(from), "{from} is not in {part}");
    pkg.set(part, t.replacen(from, to, 1).into_bytes()).unwrap();
}

/// Finding 1: a new relationship id is never one the slide already refers
/// to with no relationship behind it (a dangling picture or link).
#[test]
fn a_new_link_never_takes_an_id_the_slide_refers_to_already() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let part = part_of(&pkg, 256);
    // rId2 is the lowest free id; the slide refers to it twice, dangling.
    edit_part(
        &mut pkg,
        &part,
        "<a:rPr sz=\"2800\"/><a:t>Third point",
        "<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"rId2\"/></a:rPr><a:t>Third point",
    );
    assert!(inventory(&pkg, 256).contains("link (its relationship is missing)"));
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 1, "link": "https://example.org/new"}),
    );
    let l = links(&pkg, 256);
    assert_eq!(l.len(), 1);
    assert_ne!(l[0].0, "rId2", "{l:?}");
    // The dangling one is still dangling, not the agent's link.
    let inv = inventory(&pkg, 256);
    assert!(
        inv.contains("¶3 \"Third point\" link (its relationship is missing)"),
        "{inv}"
    );
    // A dangling picture id, on a shape link.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    edit_part(
        &mut pkg,
        &part,
        "<p:cNvPr id=\"2\" name=\"Title\"/>",
        "<p:cNvPr id=\"2\" name=\"Title\"><a:hlinkClick r:id=\"rId2\" action=\"ppaction://hlinksldjump\"/></p:cNvPr>",
    );
    ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/3", "link": "https://example.org/x"}),
    );
    assert_ne!(links(&pkg, 256)[0].0, "rId2");
}

/// Finding 3: a whole paragraph's link takes in its soft line breaks, set
/// and taken off alike, so the reader sees one link and none after.
#[test]
fn a_link_over_a_soft_break_is_one_link_and_goes_whole() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let part = part_of(&pkg, 256);
    edit_part(
        &mut pkg,
        &part,
        "<a:r><a:rPr sz=\"2800\"/><a:t>Second point</a:t></a:r>",
        "<a:r><a:rPr sz=\"2800\"/><a:t>Second</a:t></a:r><a:br><a:rPr sz=\"2800\"/></a:br><a:r><a:rPr sz=\"2800\"/><a:t>point</a:t></a:r>",
    );
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "link": "https://example.org/br"}),
    );
    let rid = links(&pkg, 256)[0].0.clone();
    let x = xml(&pkg, 256);
    assert!(
        x.contains(&format!(
            "<a:br><a:rPr sz=\"2800\"><a:hlinkClick r:id=\"{rid}\"/></a:rPr></a:br>"
        )),
        "{x}"
    );
    let s = shape(&pkg, 256, 3);
    assert_eq!(s.links.len(), 1, "{:?}", s.links);
    assert_eq!(s.links[0].text, "Secondpoint");
    // A break with no run properties gets them.
    let mut pkg2 = pkg_of(&corpus("paragraphs"));
    edit_part(
        &mut pkg2,
        &part,
        "<a:r><a:rPr sz=\"2800\"/><a:t>Second point</a:t></a:r>",
        "<a:r><a:rPr sz=\"2800\"/><a:t>Second</a:t></a:r><a:br/><a:r><a:rPr sz=\"2800\"/><a:t>point</a:t></a:r>",
    );
    ok(
        &mut pkg2,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "link": "https://example.org/br"}),
    );
    let rid2 = links(&pkg2, 256)[0].0.clone();
    assert!(xml(&pkg2, 256).contains(&format!(
        "<a:br><a:rPr><a:hlinkClick r:id=\"{rid2}\"/></a:rPr></a:br>"
    )));
    assert_eq!(shape(&pkg2, 256, 3).links.len(), 1);
    // Taken off: from the break too, and the relationship goes.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "link": "none"}),
    );
    assert!(!xml(&pkg, 256).contains("hlinkClick"));
    assert!(links(&pkg, 256).is_empty());
    assert!(shape(&pkg, 256, 3).links.is_empty());
    // Written back as PowerPoint writes run properties with nothing in them.
    assert!(xml(&pkg, 256).contains(
        "<a:r><a:rPr sz=\"2800\"/><a:t>Second</a:t></a:r><a:br><a:rPr sz=\"2800\"/></a:br><a:r><a:rPr sz=\"2800\"/><a:t>point</a:t></a:r>"
    ), "{}", xml(&pkg, 256));
}

/// Finding 4: the link element is written with the DrawingML prefix in
/// scope where it goes, not the slide root's (here the root declares none).
#[test]
fn a_link_is_written_in_drawingml_where_the_slide_declares_it_below_its_root() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let part = part_of(&pkg, 256);
    let a = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";
    let t = pkg.text(&part).unwrap().to_string();
    assert!(t.contains(&format!("<p:sld {a} ")));
    let t = t
        .replacen(&format!("<p:sld {a} "), "<p:sld ", 1)
        .replacen("<p:cSld>", &format!("<p:cSld {a}>"), 1)
        .replace("<p:clrMapOvr>", &format!("<p:clrMapOvr {a}>"));
    // The text body binds DrawingML to another prefix.
    let t = t.replacen(
        "<p:txBody><a:bodyPr",
        "<p:txBody xmlns:d=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:bodyPr",
        1,
    );
    pkg.set(&part, t.into_bytes()).unwrap();
    pkg.deck().unwrap();
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "link": "https://example.org/ns"}),
    );
    ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/2", "link": "https://example.org/shape"}),
    );
    let x = xml(&pkg, 256);
    assert!(!x.contains("<hlinkClick"), "{x}");
    let s = shape(&pkg, 256, 3);
    assert_eq!(s.links.len(), 1, "{x}");
    assert_eq!(shape(&pkg, 256, 2).links.len(), 1, "{x}");
    // And with no relationships prefix in scope at all: declared inline.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let t = pkg.text(&part).unwrap().replacen(
        " xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"",
        "",
        1,
    );
    pkg.set(&part, t.into_bytes()).unwrap();
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 1, "link": "https://example.org/r"}),
    );
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:hlinkClick xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:id="), "{x}");
    assert_eq!(shape(&pkg, 256, 3).links.len(), 1);
}

/// Finding 5: what a link operation takes off or replaces is named, in
/// deck_read's words: a slide jump replaced, a hover link taken off.
#[test]
fn a_replaced_or_removed_link_is_named_in_the_answer() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let part = part_of(&pkg, 256);
    let rels_part = crate::pptx::rels_name(&part);
    edit_part(
        &mut pkg,
        &rels_part,
        "</Relationships>",
        "<Relationship Id=\"rId90\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slide2.xml\"/><Relationship Id=\"rId91\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"https://hover.example.org/&quot;x\" TargetMode=\"External\"/></Relationships>",
    );
    edit_part(
        &mut pkg,
        &part,
        "<p:cNvPr id=\"2\" name=\"Title\"/>",
        "<p:cNvPr id=\"2\" name=\"Title\"><a:hlinkClick r:id=\"rId90\" action=\"ppaction://hlinksldjump\"/><a:hlinkHover r:id=\"rId91\"/></p:cNvPr>",
    );
    edit_part(
        &mut pkg,
        &part,
        "<a:rPr sz=\"2800\"/><a:t>Second point",
        "<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"rId90\" action=\"ppaction://hlinksldjump\"/><a:hlinkMouseOver r:id=\"rId91\"/></a:rPr><a:t>Second point",
    );
    let d = ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/2", "link": "https://example.org/new"}),
    );
    assert!(
        d.line
            .ends_with("(it replaced: jumps to another slide (\"slide2.xml\"))"),
        "{}",
        d.line
    );
    let d = ok(
        &mut pkg,
        json!({"op": "set_link", "shape": "256/2", "link": "none"}),
    );
    assert!(
        d.line.ends_with("its link taken off (link \"https://example.org/new\", on hover: link \"https://hover.example.org/\\\"x\")"),
        "{}",
        d.line
    );
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "text": "Second", "link": "https://example.org/w"}),
    );
    assert!(
        d.line
            .ends_with("; it replaced: jumps to another slide (\"slide2.xml\")"),
        "{}",
        d.line
    );
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "link": "none"}),
    );
    assert!(
        d.line.contains("; taken off: link \"https://example.org/w\", on hover: link \"https://hover.example.org/\\\"x\", jumps to another slide (\"slide2.xml\")"),
        "{}",
        d.line
    );
    assert!(!xml(&pkg, 256).contains("hlink"));
}

/// Finding 6: a person's change past the 400 characters the model keeps of
/// a long web address is still a change to the guard.
#[test]
fn a_change_far_into_a_long_address_is_seen() {
    let long = format!("https://example.org/{}", "a".repeat(500));
    let mut pkg = pkg_of(&corpus("paragraphs"));
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 1, "link": format!("{long}1")}),
    );
    let before = shape(&pkg, 256, 3).guard.text_links;
    let rels_part = crate::pptx::rels_name(&part_of(&pkg, 256));
    edit_part(
        &mut pkg,
        &rels_part,
        &format!("{long}1"),
        &format!("{long}2"),
    );
    let after = shape(&pkg, 256, 3);
    assert_eq!(
        after.links[0].rel.as_ref().unwrap().1.chars().count(),
        crate::pptx::LINK_TARGET_MAX
    );
    assert_ne!(before, after.guard.text_links);
}

// ---- decks for PowerPoint's acceptance run ----

fn theme(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/themes/out/{name}-sample.pptx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// Writes `a3l-<case>.pptx` and `a3l.json` into `$A3_OUT`.
#[test]
#[ignore]
fn accept_link_decks() {
    let Ok(out) = std::env::var("A3_OUT") else {
        eprintln!("A3_OUT is not set: nothing written");
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let cases: Vec<(&str, &str, Value)> = vec![
        (
            "web-words",
            "paragraphs",
            json!([
            {"op": "format_text", "shape": "256/3", "text": "Second", "link": "https://example.org/a?b=1&c=2"},
            {"op": "format_text", "shape": "256/3", "paras": 3, "link": "HTTP://Example.org/x%20y"}]),
        ),
        (
            "mail-words",
            "paragraphs",
            json!([
            {"op": "format_text", "shape": "256/3", "text": "First", "link": {"mail": "ada@example.org", "subject": "Ada's slides: part 1 (draft)", "cc": ["b@example.org"], "body": "See slide 2 ✓"}},
            {"op": "format_text", "shape": "257/2", "paras": 1, "link": "mailto:lab@example.org?subject=Hello"}]),
        ),
        (
            "shape-links",
            "objects",
            json!([
            {"op": "set_link", "shape": "256/2", "link": "https://example.org/picture"},
            {"op": "set_link", "shape": "256/9", "link": {"mail": "ada@example.org", "subject": "Rotated"}},
            {"op": "set_link", "shape": "256/5", "link": "https://example.org/group"},
            {"op": "format_text", "shape": "256/3", "cell": [1, 1], "link": "https://example.org/cell"}]),
        ),
        (
            "link-removed",
            "paragraphs",
            json!([
            {"op": "format_text", "shape": "256/3", "paras": "1-2", "link": "https://example.org/kept"},
            {"op": "format_text", "shape": "256/3", "paras": 2, "link": "none"},
            {"op": "set_link", "shape": "256/2", "link": "https://example.org/gone"},
            {"op": "set_link", "shape": "256/2", "link": "none"}]),
        ),
        (
            "duplicate-both",
            "paragraphs",
            json!([
            {"op": "format_text", "shape": "256/3", "text": "point", "link": "https://example.org/dup"},
            {"op": "set_link", "shape": "256/2", "link": {"mail": "ada@example.org", "subject": "Copied"}},
            {"op": "duplicate_slide", "slide": 256}]),
        ),
        (
            "picture-placeholder",
            "academic-sample",
            json!([
            {"op": "add_slide", "layout": "Picture", "title": "An empty picture placeholder"}]),
        ),
    ];
    let mut list = Vec::new();
    for (case, from, ops) in cases {
        let bytes = if from == "academic-sample" {
            theme("academic")
        } else {
            corpus(from)
        };
        let mut pkg = pkg_of(&bytes);
        let lines: Vec<String> = {
            let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
            let done = crate::edit::apply(&mut cx, ops.as_array().unwrap(), None)
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(done.left(), 0, "{case}");
            done.ends
                .iter()
                .map(|(_, e)| match e {
                    crate::edit::End::Done(d) => d.line.clone(),
                    crate::edit::End::Left(w) => w.clone(),
                })
                .collect()
        };
        pkg.deck().unwrap();
        let deck = format!("a3l-{case}.pptx");
        std::fs::write(
            format!("{out}/{deck}"),
            crate::edit::testkit::written(&bytes, &pkg, &|_| Vec::new()),
        )
        .unwrap();
        list.push(json!({"deck": deck, "from": from, "ops": ops, "lines": lines}));
    }
    std::fs::write(
        format!("{out}/a3l.json"),
        chimaera_plugin_api::serde_json::to_string_pretty(&Value::Array(list)).unwrap(),
    )
    .unwrap();
}

/// Every link, as the reader resolves it and `deck_read` says it, the
/// same in each written deck and PowerPoint's save of it: `A3_COMPARE`.
#[test]
#[ignore]
fn accept_links_kept() {
    let Ok(dir) = std::env::var("A3_COMPARE") else {
        return;
    };
    let read_deck = |p: &std::path::Path| {
        let b = std::fs::read(p).unwrap();
        let z = crate::zip::Zip::open(&b).unwrap();
        crate::pptx::read(&z, &b).unwrap()
    };
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix("-saved.pptx").map(str::to_string))
        .collect();
    names.sort();
    let mut bad = Vec::new();
    for n in &names {
        let p = std::path::Path::new(&dir);
        let (a, b) = (
            read_deck(&p.join(format!("{n}.pptx"))),
            read_deck(&p.join(format!("{n}-saved.pptx"))),
        );
        let mut count = 0;
        for sa in &a.slides {
            let sb = b.slides.iter().find(|s| s.id == sa.id).unwrap();
            for x in &sa.shapes {
                let Some(y) = sb.shapes.iter().find(|y| y.id == x.id) else {
                    continue;
                };
                count += x.links.len();
                let w = |s: &Shape| -> Vec<String> {
                    s.links
                        .iter()
                        .map(|l| {
                            format!(
                                "{:?} {:?} {} {}",
                                l.cell,
                                l.para,
                                l.text,
                                read::link_words(l)
                            )
                        })
                        .collect()
                };
                if w(x) != w(y)
                    || x.guard.text_links != y.guard.text_links
                    || x.guard.link != y.guard.link
                {
                    bad.push(format!(
                        "{n} slide {} #{}: {:?} → {:?}",
                        sa.id,
                        x.id,
                        w(x),
                        w(y)
                    ));
                }
            }
        }
        println!("{n}: {count} links compared");
    }
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(!names.is_empty(), "no pairs in {dir}");
}

/// Writes the review fixes' decks, `a3l-r-<case>.pptx`, into `$A3_OUT`: a
/// link set over soft breaks and one taken off again, links on a slide
/// that declares DrawingML below its root, on one with no relationships
/// prefix, and a link added beside a dangling relationship id.
#[test]
#[ignore]
fn accept_link_review_decks() {
    let Ok(out) = std::env::var("A3_OUT") else {
        eprintln!("A3_OUT is not set: nothing written");
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let a = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";
    let r = " xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
    type Setup = fn(&mut Pkg, &str);
    let cases: Vec<(&str, Setup, Value)> = vec![
        (
            "br",
            |pkg, part| {
                edit_part(pkg, part, "<a:r><a:rPr sz=\"2800\"/><a:t>Second point</a:t></a:r>",
                    "<a:r><a:rPr sz=\"2800\"/><a:t>Second</a:t></a:r><a:br><a:rPr sz=\"2800\"/></a:br><a:r><a:rPr sz=\"2800\"/><a:t>point</a:t></a:r>");
                edit_part(pkg, part, "<a:r><a:rPr sz=\"2800\"/><a:t>Third point</a:t></a:r>",
                    "<a:r><a:rPr sz=\"2800\"/><a:t>Third</a:t></a:r><a:br/><a:r><a:rPr sz=\"2800\"/><a:t>point</a:t></a:r>");
            },
            json!([
                {"op": "format_text", "shape": "256/3", "paras": "2-3", "link": "https://example.org/br"},
                {"op": "format_text", "shape": "256/3", "paras": 3, "link": "none"}]),
        ),
        (
            "ns-below-root",
            |pkg, part| {
                let a = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";
                let t = pkg.text(part).unwrap().to_string();
                let t = t
                    .replacen(&format!("<p:sld {a} "), "<p:sld ", 1)
                    .replacen("<p:cSld>", &format!("<p:cSld {a}>"), 1)
                    .replace("<p:clrMapOvr>", &format!("<p:clrMapOvr {a}>"));
                pkg.set(part, t.into_bytes()).unwrap();
            },
            json!([
                {"op": "format_text", "shape": "256/3", "paras": 2, "link": "https://example.org/ns"},
                {"op": "set_link", "shape": "256/2", "link": {"mail": "ada@example.org", "subject": "Below the root"}}]),
        ),
        (
            "no-r-prefix",
            |pkg, part| {
                let r = " xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
                let t = pkg.text(part).unwrap().replacen(r, "", 1);
                pkg.set(part, t.into_bytes()).unwrap();
            },
            json!([
                {"op": "format_text", "shape": "256/3", "paras": 1, "link": "https://example.org/r"},
                {"op": "set_link", "shape": "256/2", "link": "https://example.org/title"}]),
        ),
        (
            "dangling-id",
            |pkg, part| {
                edit_part(
                    pkg,
                    part,
                    "<a:rPr sz=\"2800\"/><a:t>Third point",
                    "<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"rId2\"/></a:rPr><a:t>Third point",
                );
            },
            json!([
                {"op": "format_text", "shape": "256/3", "paras": 1, "link": "https://example.org/dangling"}]),
        ),
    ];
    let _ = (a, r);
    let bytes = corpus("paragraphs");
    let mut list = Vec::new();
    for (case, setup, ops) in cases {
        let mut pkg = pkg_of(&bytes);
        let part = part_of(&pkg, 256);
        setup(&mut pkg, &part);
        let lines: Vec<String> = {
            let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
            let done = crate::edit::apply(&mut cx, ops.as_array().unwrap(), None)
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(done.left(), 0, "{case}");
            done.ends
                .iter()
                .map(|(_, e)| match e {
                    crate::edit::End::Done(d) => d.line.clone(),
                    crate::edit::End::Left(w) => w.clone(),
                })
                .collect()
        };
        pkg.deck().unwrap();
        let deck = format!("a3l-r-{case}.pptx");
        std::fs::write(
            format!("{out}/{deck}"),
            crate::edit::testkit::written(&bytes, &pkg, &|_| Vec::new()),
        )
        .unwrap();
        list.push(json!({"deck": deck, "ops": ops, "lines": lines, "slide": xml(&pkg, 256)}));
    }
    std::fs::write(
        format!("{out}/a3l-r.json"),
        chimaera_plugin_api::serde_json::to_string_pretty(&Value::Array(list)).unwrap(),
    )
    .unwrap();
}
