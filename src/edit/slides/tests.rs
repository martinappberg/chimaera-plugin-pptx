use chimaera_plugin_api::serde_json::{json, Value};

use super::super::testkit::*;
use super::super::*;
use super::*;

/// The edit's changes as `~part` (replaced), `+part` (added), `-part`
/// (removed), sorted: every part not listed is byte for byte the original.
fn changed(pkg: &Pkg) -> Vec<String> {
    let c = pkg.changes();
    let mut out: Vec<String> = c
        .replaced
        .iter()
        .map(|(n, _)| format!("~{n}"))
        .chain(c.added.iter().map(|(n, _)| format!("+{n}")))
        .chain(c.removed.iter().map(|n| format!("-{n}")))
        .collect();
    out.sort();
    out
}

fn want(list: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = list.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

fn run(pkg: &mut Pkg, op: Value) -> Result<Done, Fail> {
    run_with(pkg, &NoFiles, op)
}

/// `run`, with the package's own parts readable (a chart's workbook).
fn run_with(pkg: &mut Pkg, files: &dyn Files, op: Value) -> Result<Done, Fail> {
    let name = op["op"].as_str().unwrap().to_string();
    let f = op_fn(&name).unwrap();
    crate::edit::check_keys(&op)?;
    // A seed per run, as the tool's clock gives one per call.
    static SEED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(7);
    let seed = SEED.fetch_add(0x9e37_79b9, std::sync::atomic::Ordering::Relaxed);
    let mut cx = Cx::new(pkg, files, seed);
    let keep = cx.pkg.clone();
    let r = f(&mut cx, &op);
    if r.is_err() {
        // As `apply` does.
        *cx.pkg = keep;
    }
    r
}

fn ids(pkg: &Pkg) -> Vec<u32> {
    slide_list(pkg).unwrap().iter().map(|s| s.id).collect()
}

fn model_ids(pkg: &Pkg) -> Vec<u32> {
    pkg.deck().unwrap().slides.iter().map(|s| s.id).collect()
}

fn bad(r: Result<Done, Fail>) -> String {
    match r {
        Err(Fail::Bad(s)) => s,
        other => panic!("expected Bad, got {other:?}"),
    }
}

fn theme_deck(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/themes/out/{name}.pptx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// Sections and a custom show spliced into a deck's presentation.xml, as
/// PowerPoint writes them (no corpus deck has them).
fn with_sections(pkg: &mut Pkg) {
    let xml = pkg.text(PRES).unwrap().to_string();
    let l = ids(pkg);
    let rids: Vec<String> = slide_list(pkg)
        .unwrap()
        .iter()
        .map(|s| s.rid.clone())
        .collect();
    let sec = |name: &str, n: u32, ids: &[u32]| {
        format!(
            "<p14:section name=\"{name}\" id=\"{{0000000{n}-0000-0000-0000-000000000000}}\"><p14:sldIdLst>{}</p14:sldIdLst></p14:section>",
            ids.iter().map(|i| format!("<p14:sldId id=\"{i}\"/>")).collect::<String>()
        )
    };
    let ext = format!(
        "<p:ext uri=\"{{521415D9-36F7-43E2-AB2F-B90AF26B5E84}}\"><p14:sectionLst xmlns:p14=\"http://schemas.microsoft.com/office/powerpoint/2010/main\">{}{}</p14:sectionLst></p:ext>",
        sec("One", 1, &l[..2]),
        sec("Two", 2, &l[2..])
    );
    let show = format!(
        "<p:custShowLst><p:custShow name=\"Short\" id=\"0\"><p:sldLst><p:sld r:id=\"{}\"/><p:sld r:id=\"{}\"/></p:sldLst></p:custShow></p:custShowLst>",
        rids[1], rids[0]
    );
    let xml = if xml.contains("<p:extLst>") {
        xml.replacen("<p:extLst>", &format!("<p:extLst>{ext}"), 1)
    } else {
        xml.replacen(
            "</p:presentation>",
            &format!("<p:extLst>{ext}</p:extLst></p:presentation>"),
            1,
        )
    };
    let xml = if xml.contains("<p:defaultTextStyle>") {
        xml.replacen(
            "<p:defaultTextStyle>",
            &format!("{show}<p:defaultTextStyle>"),
            1,
        )
    } else {
        xml.replacen("<p:extLst>", &format!("{show}<p:extLst>"), 1)
    };
    assert!(xml.contains("sectionLst") && xml.contains("custShowLst"));
    let mut p = pkg.clone();
    p.set(PRES, xml.into_bytes()).unwrap();
    *pkg = settle(&p);
    assert!(pkg.changes().is_empty());
}

/// The package as if it were on disk as it is now: no change pending.
fn settle(p: &Pkg) -> Pkg<'static> {
    let names: Vec<String> = p.names().cloned().collect();
    let listed = names
        .iter()
        .map(|n| {
            (
                n.clone(),
                p.listed
                    .get(n)
                    .copied()
                    .unwrap_or(Listed { size: 0, crc: 0 }),
            )
        })
        .collect();
    let parts = names
        .iter()
        .filter_map(|n| p.bytes(n).map(|b| (n.clone(), b.to_vec())))
        .collect();
    Pkg::new(listed, parts)
}

fn sections(pkg: &Pkg) -> Vec<Vec<u32>> {
    let xml = pkg.text(PRES).unwrap();
    let doc = roxmltree::Document::parse(xml).unwrap();
    doc.descendants()
        .filter(|n| n.has_tag_name((pres::NS_P14, "section")))
        .map(|s| {
            s.descendants()
                .filter(|d| d.has_tag_name((pres::NS_P14, "sldId")))
                .map(|d| d.attribute("id").unwrap().parse().unwrap())
                .collect()
        })
        .collect()
}

// ---- add_slide ----

#[test]
fn a_slide_is_added_from_a_layout_with_its_placeholders_and_texts() {
    let mut pkg = pkg_of(&corpus("agent-written"));
    let before: Vec<(String, Vec<u8>)> = slide_list(&pkg)
        .unwrap()
        .iter()
        .map(|s| (s.part.clone(), pkg.bytes(&s.part).unwrap().to_vec()))
        .collect();
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "title and content", "after": 256,
               "title": "Results",
               "body": ["First", {"text": "detail", "level": 1}, "Second"]}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 258 added at position 2, layout \"Title and Content\": #2 \"Title 1\", #3 \"Content Placeholder 2\""
    );
    assert_eq!(d.made, Some(Made::Slide(258)));
    assert_eq!(ids(&pkg), vec![256, 258, 257]);
    assert_eq!(model_ids(&pkg), vec![256, 258, 257]);
    assert_eq!(
        changed(&pkg),
        want(&[
            "~[Content_Types].xml",
            "~ppt/presentation.xml",
            "~ppt/_rels/presentation.xml.rels",
            "+ppt/slides/slide3.xml",
            "+ppt/slides/_rels/slide3.xml.rels",
        ])
    );
    for (part, bytes) in before {
        assert_eq!(pkg.bytes(&part).unwrap(), &bytes[..]);
    }
    let deck = pkg.deck().unwrap();
    let s = &deck.slides[1];
    assert_eq!(s.layout, "Title and Content");
    assert!(s.unread.is_none());
    let shapes: Vec<(u32, &str)> = s.shapes.iter().map(|x| (x.id, x.name.as_str())).collect();
    assert_eq!(shapes, vec![(2, "Title 1"), (3, "Content Placeholder 2")]);
    assert_eq!(s.shapes[0].text(), "Results");
    let levels: Vec<u32> = s.shapes[1].paras.iter().map(|p| p.level).collect();
    assert_eq!(levels, vec![0, 1, 0]);
    assert_eq!(s.shapes[1].text(), "First\ndetail\nSecond");
    // Boxes come from the layout.
    assert!(s.shapes.iter().all(|x| x.rect.is_some()));
    let xml = pkg.text("ppt/slides/slide3.xml").unwrap();
    assert!(
        xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<p:sld ")
    );
    assert!(xml.contains("<p:ph type=\"title\"/>") && xml.contains("<p:ph idx=\"1\"/>"));
    assert!(xml.contains("<p:extLst><p:ext uri=\"{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}\"><p14:creationId xmlns:p14=\"http://schemas.microsoft.com/office/powerpoint/2010/main\" val=\""));
    assert!(xml.ends_with("</p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"));
    assert!(
        xml.contains("<a:pPr lvl=\"1\"/><a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>detail</a:t>")
    );
    let rels = pkg.text("ppt/slides/_rels/slide3.xml.rels").unwrap();
    assert!(rels.contains("Target=\"../slideLayouts/slideLayout2.xml\""));
    assert!(pkg
        .text(CT_NAME)
        .unwrap()
        .contains("<Override PartName=\"/ppt/slides/slide3.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"));
}

#[test]
fn add_slide_places_texts_by_index_and_skips_footers() {
    let mut pkg = pkg_of(&corpus("agent-written"));
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Comparison", "after": "start",
               "texts": {"0": "Two ways", "1": "Left", "2": "a\nb", "3": "Right", "4": ["c"]}}),
    )
    .unwrap();
    assert!(d.line.starts_with("slide 258 added at position 1, layout \"Comparison\": #2 \"Title 1\", #3 \"Text Placeholder 2\", #4 \"Content Placeholder 3\""), "{}", d.line);
    let deck = pkg.deck().unwrap();
    let texts: Vec<String> = deck.slides[0].shapes.iter().map(|s| s.text()).collect();
    assert_eq!(texts, vec!["Two ways", "Left", "a\nb", "Right", "c"]);
    let xml = pkg.text("ppt/slides/slide3.xml").unwrap();
    assert!(
        !xml.contains("type=\"dt\"") && !xml.contains("type=\"ftr\"") && !xml.contains("sldNum")
    );
    assert!(xml.contains("<p:ph sz=\"half\" idx=\"2\"/>"));
    // Title Slide: `body` fills the subtitle; Picture with Caption's
    // picture placeholder has no text body.
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title Slide", "title": "T", "body": "S"}),
    )
    .unwrap();
    assert!(
        d.line.contains("#2 \"Title 1\", #3 \"Subtitle 2\""),
        "{}",
        d.line
    );
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Picture with Caption"}),
    )
    .unwrap();
    assert!(
        d.line.contains("#3 \"Picture Placeholder 2\""),
        "{}",
        d.line
    );
    let xml = pkg.text("ppt/slides/slide5.xml").unwrap();
    assert!(xml.contains("<p:ph type=\"pic\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>"));
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title and Vertical Text"}),
    )
    .unwrap();
    assert!(
        d.line.contains("#3 \"Vertical Text Placeholder 2\""),
        "{}",
        d.line
    );
    let d = run(&mut pkg, json!({"op": "add_slide", "layout": "Blank"})).unwrap();
    assert_eq!(d.line, "slide 262 added at position 7, layout \"Blank\"");
    assert_eq!(ids(&pkg), vec![258, 256, 257, 259, 260, 261, 262]);
    assert_eq!(model_ids(&pkg), ids(&pkg));
}

#[test]
fn add_slide_refuses_what_the_layout_cannot_take() {
    let mut pkg = pkg_of(&corpus("agent-written"));
    let e = bad(run(&mut pkg, json!({"op": "add_slide", "layout": "Nope"})));
    assert!(
        e.contains("no layout \"Nope\"") && e.contains("\"Title and Content\""),
        "{e}"
    );
    let e = bad(run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Blank", "title": "x"}),
    ));
    assert!(e.contains("no title placeholder"), "{e}");
    let e = bad(run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title Only", "texts": {"7": "x"}}),
    ));
    assert!(e.contains("no placeholder \"7\""), "{e}");
    let e = bad(run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Picture with Caption", "texts": {"1": "x"}}),
    ));
    assert!(e.contains("\"pic\" placeholder"), "{e}");
    let e = bad(run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title Only", "title": "a", "texts": {"0": "b"}}),
    ));
    assert!(e.contains("twice"), "{e}");
    let e = bad(run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title Only", "title": [{"text": "a", "level": 9}]}),
    ));
    assert!(e.contains("0 to 8"), "{e}");
    assert!(matches!(
        run(
            &mut pkg,
            json!({"op": "add_slide", "layout": "Blank", "after": 999})
        ),
        Err(Fail::Gone(_))
    ));
    assert!(changed(&pkg).is_empty());
}

#[test]
fn add_slide_keeps_a_custom_prompt_and_joins_a_section() {
    let mut pkg = pkg_of(&theme_deck("business-sample"));
    with_sections(&mut pkg);
    let first = ids(&pkg);
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Key Numbers", "after": first[1], "title": "Q4"}),
    )
    .unwrap();
    let Some(Made::Slide(id)) = d.made else {
        panic!()
    };
    let xml = pkg.text(&slide_at(&pkg, id).unwrap().part).unwrap();
    assert!(xml.contains("<p:ph type=\"title\" hasCustomPrompt=\"1\"/>"));
    assert!(xml.contains("<p:ph type=\"body\" idx=\"6\" hasCustomPrompt=\"1\"/>"));
    let s = sections(&pkg);
    assert_eq!(s[0], vec![first[0], first[1], id]);
    assert_eq!(s[1], first[2..].to_vec());
    // At the start: the first section's start.
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title", "after": "start"}),
    )
    .unwrap();
    let Some(Made::Slide(id2)) = d.made else {
        panic!()
    };
    assert_eq!(sections(&pkg)[0][0], id2);
    assert_eq!(model_ids(&pkg), ids(&pkg));
}

#[test]
fn notes_with_a_new_slide_make_the_notes_master() {
    let mut pkg = pkg_of(&corpus("agent-written"));
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title Only", "title": "x", "notes": "Say this\nthen that"}),
    )
    .unwrap();
    assert!(
        d.line.ends_with(
            "; notes set, 2 paragraphs (a notes slide and the deck's notes master made)"
        ),
        "{}",
        d.line
    );
    assert_eq!(
        changed(&pkg),
        want(&[
            "~[Content_Types].xml",
            "~ppt/presentation.xml",
            "~ppt/_rels/presentation.xml.rels",
            "+ppt/slides/slide3.xml",
            "+ppt/slides/_rels/slide3.xml.rels",
            "+ppt/notesMasters/notesMaster1.xml",
            "+ppt/notesMasters/_rels/notesMaster1.xml.rels",
            "+ppt/theme/theme2.xml",
            "+ppt/notesSlides/notesSlide1.xml",
            "+ppt/notesSlides/_rels/notesSlide1.xml.rels",
        ])
    );
    let deck = pkg.deck().unwrap();
    assert_eq!(deck.slides[2].notes, "Say this\nthen that");
    let p = pkg.text(PRES).unwrap();
    assert!(p.contains("</p:sldMasterIdLst><p:notesMasterIdLst><p:notesMasterId r:id=\"rId"));
    assert_eq!(
        pkg.bytes("ppt/theme/theme2.xml").unwrap(),
        pkg.bytes("ppt/theme/theme1.xml").unwrap()
    );
    let ct = pkg.text(CT_NAME).unwrap();
    for (part, kind) in [
        ("notesMasters/notesMaster1.xml", "notesMaster"),
        ("notesSlides/notesSlide1.xml", "notesSlide"),
    ] {
        assert!(ct.contains(&format!("<Override PartName=\"/ppt/{part}\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.{kind}+xml\"/>")));
    }
    assert!(ct.contains("<Override PartName=\"/ppt/theme/theme2.xml\""));
    let m = pkg.text("ppt/notesMasters/notesMaster1.xml").unwrap();
    // A 16:9 deck: the slide image fitted.
    assert!(m.contains("<a:off x=\"685800\" y=\"1143000\"/><a:ext cx=\"5486400\" cy=\"3086100\"/>"));
    let n = pkg.text("ppt/notesSlides/notesSlide1.xml").unwrap();
    assert!(
        n.contains("name=\"Slide Image Placeholder 1\"")
            && n.contains("<p:ph type=\"sldImg\" idx=\"2\"/>")
    );
    assert!(
        n.contains("name=\"Notes Placeholder 2\"")
            && n.contains("<p:ph type=\"body\" sz=\"quarter\" idx=\"3\"/>")
    );
    let nr = pkg
        .text("ppt/notesSlides/_rels/notesSlide1.xml.rels")
        .unwrap();
    assert!(
        nr.contains("Target=\"../notesMasters/notesMaster1.xml\"")
            && nr.contains("Target=\"../slides/slide3.xml\"")
    );
    assert!(notes::stencil_ok());
}

// ---- set_notes ----

#[test]
fn notes_are_replaced_cleared_and_kept() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = run(
        &mut pkg,
        json!({"op": "set_notes", "slide": 257, "text": "One"}),
    )
    .unwrap();
    assert!(
        d.line.starts_with("slide 257: notes set, 1 paragraph"),
        "{}",
        d.line
    );
    // The second change touches the notes slide only.
    let base = pkg.clone();
    let mut pkg2 = settle(&base);
    let d = run(
        &mut pkg2,
        json!({"op": "set_notes", "slide": 257, "text": ["a", {"text": "b", "level": 1}]}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 257: notes set, 2 paragraphs");
    assert_eq!(changed(&pkg2), want(&["~ppt/notesSlides/notesSlide1.xml"]));
    assert_eq!(pkg2.deck().unwrap().slides[1].notes, "a\nb");
    let d = run(
        &mut pkg2,
        json!({"op": "set_notes", "slide": 257, "text": ""}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 257: notes cleared");
    assert!(pkg2.has("ppt/notesSlides/notesSlide1.xml"));
    assert_eq!(pkg2.deck().unwrap().slides[1].notes, "");
    // A second slide's notes reuse the master.
    let d = run(
        &mut pkg2,
        json!({"op": "set_notes", "slide": 258, "text": "x"}),
    )
    .unwrap();
    assert!(d.line.ends_with("(a notes slide made)"), "{}", d.line);
    assert!(!pkg2.has("ppt/notesMasters/notesMaster2.xml"));
    // Nothing to clear: no change.
    let mut pkg3 = pkg_of(&corpus("paragraphs"));
    let d = run(
        &mut pkg3,
        json!({"op": "set_notes", "slide": 256, "text": ""}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 256: no notes to clear");
    assert!(changed(&pkg3).is_empty());
    assert!(matches!(
        run(
            &mut pkg3,
            json!({"op": "set_notes", "slide": 300, "text": "x"})
        ),
        Err(Fail::Gone(_))
    ));
    bad(run(&mut pkg3, json!({"op": "set_notes", "slide": 256})));
}

// ---- duplicate_slide ----

#[test]
fn a_slide_with_a_picture_table_chart_and_animation_is_duplicated() {
    let bytes = corpus("objects");
    let mut pkg = pkg_of(&bytes);
    let src = pkg.text("ppt/slides/slide1.xml").unwrap().to_string();
    let d = run_with(
        &mut pkg,
        &ZipFiles(bytes.clone()),
        json!({"op": "duplicate_slide", "slide": 256}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 257 added at position 2, a copy of slide 256 WITH its animation (6 clicks) (keep_animation: false makes a copy without them) (1 chart copied with its own data workbook)"
    );
    assert_eq!(ids(&pkg), vec![256, 257]);
    assert_eq!(
        changed(&pkg),
        want(&[
            "~[Content_Types].xml",
            "~ppt/presentation.xml",
            "~ppt/_rels/presentation.xml.rels",
            "+ppt/slides/slide2.xml",
            "+ppt/slides/_rels/slide2.xml.rels",
            "+ppt/charts/chart2.xml",
            "+ppt/charts/_rels/chart2.xml.rels",
            "+ppt/embeddings/Microsoft_Excel_Worksheet1.xlsx",
        ])
    );
    let copy = pkg.text("ppt/slides/slide2.xml").unwrap();
    // The same XML but the creation id it now has.
    assert_ne!(copy, src);
    assert!(copy.contains("creationId"));
    let r = pkg.text("ppt/slides/_rels/slide2.xml.rels").unwrap();
    assert!(r.contains("Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart\" Target=\"../charts/chart2.xml\""));
    assert!(
        r.contains("Target=\"../media/image1.png\"")
            && r.contains("Target=\"../slideLayouts/slideLayout7.xml\"")
    );
    // The copy's chart points at its own workbook, the same bytes; the
    // content types' xlsx default covers it, as in PowerPoint's own saves.
    assert_eq!(
        pkg.text("ppt/charts/_rels/chart2.xml.rels").unwrap(),
        pkg.text("ppt/charts/_rels/chart1.xml.rels")
            .unwrap()
            .replace(
                "Microsoft_Excel_Worksheet.xlsx",
                "Microsoft_Excel_Worksheet1.xlsx"
            )
    );
    assert_eq!(
        pkg.bytes("ppt/embeddings/Microsoft_Excel_Worksheet1.xlsx")
            .unwrap(),
        ZipFiles(bytes.clone())
            .part("ppt/embeddings/Microsoft_Excel_Worksheet.xlsx", u64::MAX)
            .unwrap()
    );
    assert!(!pkg.text(CT_NAME).unwrap().contains("Worksheet1"));
    assert_eq!(
        pkg.bytes("ppt/charts/chart2.xml").unwrap(),
        pkg.bytes("ppt/charts/chart1.xml").unwrap()
    );
    assert!(pkg.text(CT_NAME).unwrap().contains("<Override PartName=\"/ppt/charts/chart2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawingml.chart+xml\"/>"));
    let deck = pkg.deck().unwrap();
    let names = |i: usize| -> Vec<(u32, String)> {
        deck.slides[i]
            .shapes
            .iter()
            .map(|s| (s.id, s.name.clone()))
            .collect()
    };
    assert_eq!(names(0), names(1));
    // The reader finds the copy's creation id where PowerPoint keeps it.
    assert!(deck.slides[1].creation_id.is_some());
    assert_ne!(deck.slides[1].creation_id, deck.slides[0].creation_id);
    assert_eq!(
        timing::render(&deck.slides[0].timeline, &|_| None),
        timing::render(&deck.slides[1].timeline, &|_| None)
    );
}

#[test]
fn duplicate_goes_where_it_is_told_and_copies_notes() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    run(
        &mut pkg,
        json!({"op": "set_notes", "slide": 257, "text": "N"}),
    )
    .unwrap();
    with_sections(&mut pkg);
    let d = run(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 257, "after": "end"}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 260 added at position 5, a copy of slide 257 WITH its animation (2 clicks) (keep_animation: false makes a copy without them) (notes copied)"
    );
    assert_eq!(ids(&pkg), vec![256, 257, 258, 259, 260]);
    assert_eq!(sections(&pkg), vec![vec![256, 257], vec![258, 259, 260]]);
    let deck = pkg.deck().unwrap();
    assert_eq!(deck.slides[4].notes, "N");
    let part = &slide_at(&pkg, 260).unwrap().part;
    let notes = notes::notes_of(&pkg, part).unwrap().unwrap();
    assert_ne!(notes, "ppt/notesSlides/notesSlide1.xml");
    let nr = pkg.text(&crate::pptx::rels_name(&notes)).unwrap();
    assert!(nr.contains(&format!(
        "Target=\"../slides/{}\"",
        part.rsplit('/').next().unwrap()
    )));
    assert_ne!(
        pkg.text(&notes).unwrap(),
        pkg.text("ppt/notesSlides/notesSlide1.xml").unwrap(),
        "its own creation id"
    );
    // The source's notes still point at the source.
    let r1 = pkg
        .text("ppt/notesSlides/_rels/notesSlide1.xml.rels")
        .unwrap();
    assert!(r1.contains("Target=\"../slides/slide2.xml\""));
    let d = run(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 256, "after": "start"}),
    )
    .unwrap();
    assert!(d.line.contains("at position 1"));
    assert_eq!(sections(&pkg)[0][0], 261);
    assert_eq!(model_ids(&pkg), ids(&pkg));
}

#[test]
fn a_theme_chart_slide_is_duplicated_with_its_own_chart() {
    let bytes = theme_deck("business-sample");
    let files = ZipFiles(bytes.clone());
    let mut pkg = pkg_of(&bytes);
    // slide10.xml holds two charts, on Sheet4 and Sheet5.
    let id = chart_slide(&pkg);
    let d = run_with(
        &mut pkg,
        &files,
        json!({"op": "duplicate_slide", "slide": id}),
    )
    .unwrap();
    assert!(
        d.line
            .ends_with("(2 charts copied with their own data workbooks)"),
        "{}",
        d.line
    );
    assert_eq!(
        changed(&pkg),
        want(&[
            "~[Content_Types].xml",
            "~ppt/presentation.xml",
            "~ppt/_rels/presentation.xml.rels",
            "+ppt/slides/slide22.xml",
            "+ppt/slides/_rels/slide22.xml.rels",
            "+ppt/charts/chart6.xml",
            "+ppt/charts/_rels/chart6.xml.rels",
            "+ppt/charts/chart7.xml",
            "+ppt/charts/_rels/chart7.xml.rels",
            "+ppt/embeddings/Microsoft_Excel_Sheet6.xlsx",
            "+ppt/embeddings/Microsoft_Excel_Sheet7.xlsx",
        ])
    );
    for (chart, own, original) in [
        ("chart6", "Sheet6", "Sheet4"),
        ("chart7", "Sheet7", "Sheet5"),
    ] {
        let r = pkg
            .text(&format!("ppt/charts/_rels/{chart}.xml.rels"))
            .unwrap();
        assert!(
            r.contains(&format!(
                "Target=\"../embeddings/Microsoft_Excel_{own}.xlsx\""
            )),
            "{r}"
        );
        assert_eq!(
            pkg.bytes(&format!("ppt/embeddings/Microsoft_Excel_{own}.xlsx"))
                .unwrap(),
            files
                .part(
                    &format!("ppt/embeddings/Microsoft_Excel_{original}.xlsx"),
                    u64::MAX
                )
                .unwrap()
        );
    }
    // The originals still point at theirs.
    assert!(pkg
        .text("ppt/charts/_rels/chart4.xml.rels")
        .unwrap()
        .contains("Microsoft_Excel_Sheet4.xlsx"));
    assert_eq!(model_ids(&pkg), ids(&pkg));
    // A copy of the copy reads its workbooks from this edit's memory.
    let copy = *ids(&pkg)
        .iter()
        .find(|i| **i != id && slide_at(&pkg, **i).unwrap().part == "ppt/slides/slide22.xml")
        .unwrap();
    let d = run(&mut pkg, json!({"op": "duplicate_slide", "slide": copy})).unwrap();
    assert!(
        d.line.ends_with("with their own data workbooks)"),
        "{}",
        d.line
    );
    assert_eq!(
        pkg.bytes("ppt/embeddings/Microsoft_Excel_Sheet8.xlsx")
            .unwrap(),
        pkg.bytes("ppt/embeddings/Microsoft_Excel_Sheet6.xlsx")
            .unwrap()
    );
}

/// The business theme sample's slide with two charts.
fn chart_slide(pkg: &Pkg) -> u32 {
    slide_list(pkg)
        .unwrap()
        .iter()
        .find(|s| s.part == "ppt/slides/slide10.xml")
        .unwrap()
        .id
}

/// Parts of the given sizes, as zeros: workbooks too large to make.
struct Sized(u64);

impl Files for Sized {
    fn stat(&self, path: &str) -> Result<(u64, u64), String> {
        Err(path.into())
    }
    fn read(&self, path: &str, _: u64, _: u32) -> Result<Vec<u8>, String> {
        Err(path.into())
    }
    fn fallback(&self, _: &str) -> Option<(Bytes, Vec<u8>)> {
        None
    }
    fn part(&self, _: &str, cap: u64) -> Result<Vec<u8>, String> {
        assert!(self.0 <= cap);
        Ok(vec![0; self.0 as usize])
    }
}

#[test]
fn a_chart_duplicate_is_refused_when_its_data_is_too_large_or_unreadable() {
    let bytes = theme_deck("business-sample");
    let base = pkg_of(&bytes);
    let id = chart_slide(&base);
    let books = [
        "ppt/embeddings/Microsoft_Excel_Sheet4.xlsx",
        "ppt/embeddings/Microsoft_Excel_Sheet5.xlsx",
    ];
    let sized = |n: u64| {
        let mut p = base.clone();
        for b in books {
            p.listed.get_mut(b).unwrap().size = n;
        }
        p
    };
    // One workbook over 4 MiB.
    let mut pkg = sized(6 << 20);
    let e = bad(run_with(
        &mut pkg,
        &Sized(6 << 20),
        json!({"op": "duplicate_slide", "slide": id}),
    ));
    assert_eq!(
        e,
        format!("slide {id}'s chart data is 6.0 MiB: duplicate it in PowerPoint")
    );
    assert!(changed(&pkg).is_empty());
    // Two copies fit one call (7 MiB); a third would hold 10.5 MiB beside them.
    let mut pkg = sized(7 << 19);
    let mut cx = Cx::new(&mut pkg, &Sized(7 << 19), 3);
    let ops = vec![
        json!({"op": "duplicate_slide", "slide": id}),
        json!({"op": "duplicate_slide", "slide": id}),
    ];
    let e = match apply(&mut cx, &ops, None) {
        Err(e) => e,
        Ok(_) => panic!("a third workbook pair fits"),
    };
    assert!(
        e.contains(&format!("slide {id}'s chart data is 7.0 MiB and this call already copies 7.0 MiB of chart data: duplicate it in another deck_edit call")),
        "{e}"
    );
    // Not readable here (no package access), or not the size listed.
    let mut pkg = base.clone();
    let e = bad(run(&mut pkg, json!({"op": "duplicate_slide", "slide": id})));
    assert!(
        e.starts_with(&format!("slide {id}'s chart data could not be read ("))
            && e.ends_with("): try again, or duplicate it in PowerPoint"),
        "{e}"
    );
    assert!(changed(&pkg).is_empty());
    let e = bad(run_with(
        &mut pkg,
        &Sized(10),
        json!({"op": "duplicate_slide", "slide": id}),
    ));
    assert!(e.contains("could not be read whole"), "{e}");
    assert!(changed(&pkg).is_empty());
}

#[test]
fn duplicate_refuses_what_it_cannot_copy() {
    for (kind, what) in [
        ("diagramData", "a SmartArt diagram"),
        ("oleObject", "an embedded object (OLE)"),
        ("package", "an embedded file"),
        ("control", "an ActiveX control"),
        (
            "frobnicator",
            "a part duplicate_slide cannot copy (\"frobnicator\")",
        ),
    ] {
        let mut pkg = pkg_of(&corpus("paragraphs"));
        add_rel(
            &mut pkg,
            "ppt/slides/slide2.xml",
            &format!("{REL_BASE}{kind}"),
            "ppt/x/y1.xml",
        )
        .unwrap();
        let before = pkg.clone();
        let e = bad(run(
            &mut pkg,
            json!({"op": "duplicate_slide", "slide": 257}),
        ));
        assert_eq!(
            e,
            format!("slide 257 holds {what}: duplicate it in PowerPoint")
        );
        assert_eq!(changed(&pkg), changed(&before));
    }
    let mut pkg = pkg_of(&corpus("objects"));
    add_rel(
        &mut pkg,
        "ppt/charts/chart1.xml",
        &format!("{REL_BASE}chartUserShapes"),
        "ppt/drawings/drawing1.xml",
    )
    .unwrap();
    let e = bad(run(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 256}),
    ));
    assert!(e.contains("a chart with shapes drawn on it"), "{e}");
    let mut pkg = pkg_of(&corpus("paragraphs"));
    assert!(matches!(
        run(&mut pkg, json!({"op": "duplicate_slide", "slide": 999})),
        Err(Fail::Gone(_))
    ));
}

/// The copy's slide XML, from the operation's answer.
fn copy_xml(pkg: &Pkg, d: &Done) -> String {
    let Some(Made::Slide(id)) = d.made else {
        panic!("{d:?}")
    };
    let at = slide_at(pkg, id).unwrap();
    pkg.text(&at.part).unwrap().to_string()
}

/// The `interactive` deck's slide with its `p:timing` replaced by the
/// hand-written case's (R20), optionally without its main sequence: an
/// on-shape-click sequence alone.
fn with_case_timing(case: &str, main: bool) -> Pkg<'static> {
    let mut pkg = pkg_of(&corpus("interactive"));
    let part = "ppt/slides/slide1.xml";
    let xml = pkg.text(part).unwrap().to_string();
    let caset = std::fs::read_to_string(format!(
        "{}/tests/fixtures/timing/cases/{case}.xml",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let cut = |s: &str, from: &str, to: &str| {
        let a = s.find(from).unwrap();
        let b = a + s[a..].find(to).unwrap() + to.len();
        (a, b)
    };
    let (a, b) = cut(&caset, "<p:timing>", "</p:timing>");
    let mut timing = caset[a..b].to_string();
    if !main {
        let (a, b) = cut(
            &timing,
            "<p:seq concurrent=\"1\" nextAc=\"seek\">",
            "</p:seq>",
        );
        timing.replace_range(a..b, "");
        assert!(!timing.contains("mainSeq") && timing.contains("interactiveSeq"));
    }
    let (a, b) = cut(&xml, "<p:timing>", "</p:timing>");
    let mut new = xml.clone();
    new.replace_range(a..b, &timing);
    pkg.set(part, new.into_bytes()).unwrap();
    pkg
}

/// R4: `keep_animation: false` removes the slide's whole `p:timing`, an
/// on-shape-click sequence too; the answer words a slide whose only
/// animation plays when a shape is clicked as that.
#[test]
fn a_copy_without_animation_has_no_timing_at_all() {
    let mut pkg = pkg_of(&corpus("interactive"));
    assert!(pkg
        .text("ppt/slides/slide1.xml")
        .unwrap()
        .contains("<p:timing>"));
    let d = run(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 256, "keep_animation": false}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 257 added at position 2, a copy of slide 256 without the source's animation (1 click) (keep_animation: false)"
    );
    let x = copy_xml(&pkg, &d);
    assert!(!x.contains("timing"), "{x}");
    assert!(d.timelines.is_empty());
    pkg.deck().unwrap();

    // An on-shape-click sequence alone.
    let mut pkg = with_case_timing("interactive-trigger", false);
    let d = run(&mut pkg, json!({"op": "duplicate_slide", "slide": 256})).unwrap();
    assert_eq!(
        d.line,
        "slide 257 added at position 2, a copy of slide 256 WITH its animation (a shape on it plays it when clicked) (keep_animation: false makes a copy without them)"
    );
    assert!(copy_xml(&pkg, &d).contains("interactiveSeq"));
    let d = run(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 256, "keep_animation": false}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 258 added at position 2, a copy of slide 256 without the source's animation (a shape on it plays it when clicked) (keep_animation: false)"
    );
    let x = copy_xml(&pkg, &d);
    assert!(
        !x.contains("timing") && !x.contains("interactiveSeq"),
        "{x}"
    );
    pkg.deck().unwrap();

    // Both: clicks, and a shape that plays more.
    let mut pkg = with_case_timing("interactive-trigger", true);
    let d = run(&mut pkg, json!({"op": "duplicate_slide", "slide": 256})).unwrap();
    assert!(
        d.line
            .contains("WITH its animation (2 clicks, and a shape on it plays more when clicked)"),
        "{}",
        d.line
    );
}

/// R4: a timing the reader skipped (here nested deeper than 32) is said in
/// the answer: copied as it is by default, removed with `keep_animation:
/// false`.
#[test]
fn a_copy_says_when_the_source_animation_could_not_be_read() {
    let mut pkg = with_case_timing("over-nesting", true);
    let tl = &pkg.deck().unwrap().slides[0].timeline;
    assert_eq!(tl.skipped, Some("too-deep"));
    assert!(!tl.is_animated());
    let d = run(&mut pkg, json!({"op": "duplicate_slide", "slide": 256})).unwrap();
    assert_eq!(
        d.line,
        "slide 257 added at position 2, a copy of slide 256; the source's animation could not be read (its animation nests deeper than 32), so it was copied as it is (keep_animation: false makes a copy without it)"
    );
    assert!(copy_xml(&pkg, &d).contains("<p:timing>"));
    let d = run(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 256, "keep_animation": false}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 258 added at position 2, a copy of slide 256; the source's animation could not be read (its animation nests deeper than 32); the copy has none (keep_animation: false)"
    );
    let x = copy_xml(&pkg, &d);
    assert!(!x.contains("timing"), "{x}");
    pkg.deck().unwrap();
}

/// R4: the timing inside `mc:AlternateContent` goes with its wrapper; a
/// slide without one is spliced to itself.
#[test]
fn drop_timing_takes_a_wrapped_timing_and_nothing_else() {
    let ns = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
    let x = format!(
        "<p:sld {ns}><p:cSld/><mc:AlternateContent><mc:Choice Requires=\"p14\"><p:timing/></mc:Choice><mc:Fallback><p:timing/></mc:Fallback></mc:AlternateContent><p:extLst/></p:sld>"
    );
    assert_eq!(
        drop_timing("s", &x).unwrap(),
        format!("<p:sld {ns}><p:cSld/><p:extLst/></p:sld>")
    );
    let y = format!("<p:sld {ns}><p:cSld/><p:transition/></p:sld>");
    assert_eq!(drop_timing("s", &y).unwrap(), y);
}

// ---- delete_slide ----

#[test]
fn a_slide_is_deleted_with_its_notes_sections_and_shows() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    run(
        &mut pkg,
        json!({"op": "set_notes", "slide": 258, "text": "N"}),
    )
    .unwrap();
    with_sections(&mut pkg);
    let others: Vec<(String, Vec<u8>)> = [
        "ppt/slides/slide1.xml",
        "ppt/slides/slide2.xml",
        "ppt/slides/slide4.xml",
    ]
    .iter()
    .map(|p| (p.to_string(), pkg.bytes(p).unwrap().to_vec()))
    .collect();
    let d = run(&mut pkg, json!({"op": "delete_slide", "slide": 258})).unwrap();
    assert_eq!(
        d.line,
        "slide 258 deleted (it was at position 3), with its notes"
    );
    assert_eq!(ids(&pkg), vec![256, 257, 259]);
    assert_eq!(model_ids(&pkg), vec![256, 257, 259]);
    assert_eq!(sections(&pkg), vec![vec![256, 257], vec![259]]);
    assert_eq!(
        changed(&pkg),
        want(&[
            "~[Content_Types].xml",
            "~ppt/presentation.xml",
            "~ppt/_rels/presentation.xml.rels",
            "-ppt/slides/slide3.xml",
            "-ppt/slides/_rels/slide3.xml.rels",
            "-ppt/notesSlides/notesSlide1.xml",
            "-ppt/notesSlides/_rels/notesSlide1.xml.rels",
        ])
    );
    for (p, b) in others {
        assert_eq!(pkg.bytes(&p).unwrap(), &b[..]);
    }
    let ct = pkg.text(CT_NAME).unwrap();
    assert!(!ct.contains("/ppt/slides/slide3.xml") && !ct.contains("notesSlide1"));
    assert!(!pkg
        .text("ppt/_rels/presentation.xml.rels")
        .unwrap()
        .contains("slides/slide3.xml"));
    // The custom show lists slides 257 and 256: deleting 257 leaves 256.
    let d = run(&mut pkg, json!({"op": "delete_slide", "slide": 257})).unwrap();
    assert_eq!(
        d.line,
        "slide 257 deleted (it was at position 2); 1 custom show no longer lists it"
    );
    let p = pkg.text(PRES).unwrap();
    assert_eq!(p.matches("<p:sld r:id=").count(), 1);
    // A slide added after a delete gets a new part name and a new id.
    let d = run(&mut pkg, json!({"op": "add_slide", "layout": "Blank"})).unwrap();
    assert!(
        d.line.starts_with("slide 260 added at position 3"),
        "{}",
        d.line
    );
    assert!(pkg.has("ppt/slides/slide5.xml"));
}

#[test]
fn delete_refuses_a_slide_another_slide_jumps_to() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    add_rel(
        &mut pkg,
        "ppt/slides/slide1.xml",
        &format!("{REL_BASE}slide"),
        "ppt/slides/slide3.xml",
    )
    .unwrap();
    let e = bad(run(&mut pkg, json!({"op": "delete_slide", "slide": 258})));
    assert!(e.starts_with("slide 256 links to slide 258"), "{e}");
    assert!(run(&mut pkg, json!({"op": "delete_slide", "slide": 256})).is_ok());
    assert!(matches!(
        run(&mut pkg, json!({"op": "delete_slide", "slide": 256})),
        Err(Fail::Gone(_))
    ));
}

#[test]
fn the_last_slide_can_go_and_the_list_comes_back() {
    let mut pkg = pkg_of(&corpus("objects"));
    run(&mut pkg, json!({"op": "delete_slide", "slide": 256})).unwrap();
    assert!(!pkg.text(PRES).unwrap().contains("sldIdLst"));
    // Media and charts stay: another slide may use them.
    assert!(pkg.has("ppt/media/image1.png") && pkg.has("ppt/charts/chart1.xml"));
    assert_eq!(pkg.deck().unwrap().slides.len(), 0);
    let d = run(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title Slide", "title": "Again"}),
    )
    .unwrap();
    assert_eq!(d.made, Some(Made::Slide(257)));
    assert!(pkg
        .text(PRES)
        .unwrap()
        .contains("</p:sldMasterIdLst><p:sldIdLst><p:sldId id=\"257\" r:id=\"rId"));
}

// ---- move_slide ----

#[test]
fn slides_move_and_keep_their_bytes() {
    let mut pkg = pkg_of(&corpus("transitions"));
    let d = run(
        &mut pkg,
        json!({"op": "move_slide", "slide": 256, "after": 258}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 256 moved from position 1 to position 3");
    assert_eq!(&ids(&pkg)[..4], &[257, 258, 256, 259]);
    assert_eq!(changed(&pkg), want(&["~ppt/presentation.xml"]));
    assert!(pkg
        .text(PRES)
        .unwrap()
        .contains("<p:sldId id=\"258\" r:id=\"rId4\"/><p:sldId id=\"256\" r:id=\"rId2\"/>"));
    let d = run(
        &mut pkg,
        json!({"op": "move_slide", "slide": 264, "after": "start"}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 264 moved from position 9 to position 1");
    let d = run(
        &mut pkg,
        json!({"op": "move_slide", "slide": 264, "after": "start"}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 264 stays at position 1");
    let d = run(
        &mut pkg,
        json!({"op": "move_slide", "slide": 257, "after": 264}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 257 stays at position 2");
    run(
        &mut pkg,
        json!({"op": "move_slide", "slide": 264, "after": "end"}),
    )
    .unwrap();
    assert_eq!(*ids(&pkg).last().unwrap(), 264);
    assert_eq!(model_ids(&pkg), ids(&pkg));
    bad(run(
        &mut pkg,
        json!({"op": "move_slide", "slide": 257, "after": 257}),
    ));
    bad(run(&mut pkg, json!({"op": "move_slide", "slide": 257})));
    assert!(matches!(
        run(
            &mut pkg,
            json!({"op": "move_slide", "slide": 257, "after": 999})
        ),
        Err(Fail::Gone(_))
    ));
}

#[test]
fn a_moved_slide_joins_its_new_neighbours_section() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    with_sections(&mut pkg);
    run(
        &mut pkg,
        json!({"op": "move_slide", "slide": 256, "after": 258}),
    )
    .unwrap();
    assert_eq!(sections(&pkg), vec![vec![257], vec![258, 256, 259]]);
    run(
        &mut pkg,
        json!({"op": "move_slide", "slide": 259, "after": "start"}),
    )
    .unwrap();
    assert_eq!(sections(&pkg), vec![vec![259, 257], vec![258, 256]]);
    assert_eq!(ids(&pkg), vec![259, 257, 258, 256]);
}

// ---- hide_slide ----

#[test]
fn slides_hide_and_show() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = run(&mut pkg, json!({"op": "hide_slide", "slide": 257})).unwrap();
    assert!(d.line.starts_with("slide 257 hidden"));
    assert_eq!(changed(&pkg), want(&["~ppt/slides/slide2.xml"]));
    assert!(pkg.deck().unwrap().slides[1].hidden);
    assert!(pkg.text("ppt/slides/slide2.xml").unwrap().contains("<p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" show=\"0\">"));
    let d = run(&mut pkg, json!({"op": "hide_slide", "slide": 257})).unwrap();
    assert_eq!(d.line, "slide 257 is already hidden");
    let d = run(
        &mut pkg,
        json!({"op": "hide_slide", "slide": 257, "hidden": false}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 257 shown again");
    assert!(changed(&pkg).is_empty(), "back to its bytes");
    bad(run(
        &mut pkg,
        json!({"op": "hide_slide", "slide": 257, "hidden": "yes"}),
    ));
}

// ---- morph_from ----

fn morph(pkg: &mut Pkg, op: Value) -> Result<Done, Fail> {
    let mut cx = Cx::new(pkg, &NoFiles, 7);
    morph_from(&mut cx, &op)
}

#[test]
fn morph_from_pairs_listed_and_ambiguous_shapes_on_both_slides() {
    let mut pkg = pkg_of(&corpus("morph"));
    // Two shapes named alike: Morph could not tell them apart.
    let xml = pkg
        .text("ppt/slides/slide1.xml")
        .unwrap()
        .replace("name=\"Dot\"", "name=\"Box\"");
    pkg.set("ppt/slides/slide1.xml", xml.into_bytes()).unwrap();
    let d = morph(
        &mut pkg,
        json!({"op": "morph_from", "slide": 256, "pair": [4, "#5"], "duration": 1.5}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 260 added at position 2, a Morph copy of slide 256 (morph by-object 1.5s): renamed on both slides to pair #2 \"!!Box #2\", #3 \"!!Box #3\", #4 \"!!Label\""
    );
    assert_eq!(d.timelines, vec![260]);
    assert_eq!(ids(&pkg), vec![256, 260, 257, 258, 259]);
    let deck = pkg.deck().unwrap();
    let names = |i: usize| -> Vec<String> {
        deck.slides[i]
            .shapes
            .iter()
            .map(|s| s.name.clone())
            .collect()
    };
    assert_eq!(names(0), names(1));
    assert_eq!(
        &names(0)[..4],
        &["!!Box #2", "!!Box #3", "!!Label", "!!Hero"]
    );
    assert_eq!(
        timing::transition_text(deck.slides[1].timeline.transition.as_ref().unwrap()),
        "transition: morph by-object 1.5s"
    );
    let pairs = crate::read::morph_pairs(&deck.slides[0], &deck.slides[1]);
    assert!(pairs.arrive.is_empty() && pairs.leave.is_empty());
    // Default duration, no pairs asked, unique names: nothing renamed.
    let mut pkg = pkg_of(&corpus("morph"));
    let d = morph(
        &mut pkg,
        json!({"op": "morph_from", "slide": 257, "after": "end"}),
    )
    .unwrap();
    assert!(
        d.line
            .ends_with("(morph by-object 2s): shapes pair while their words and pictures stay the same; a shape you will reword or give another picture needs to be in pair (a !! name)"),
        "{}",
        d.line
    );
    assert!(!changed(&pkg).contains(&"~ppt/slides/slide2.xml".to_string()));
}

#[test]
fn morph_from_gives_a_copied_chart_its_own_workbook() {
    let bytes = corpus("objects");
    let mut pkg = pkg_of(&bytes);
    let files = ZipFiles(bytes);
    let mut cx = Cx::new(&mut pkg, &files, 7);
    let d = morph_from(&mut cx, &json!({"op": "morph_from", "slide": 256})).unwrap();
    assert!(d.line.starts_with("slide 257 added"), "{}", d.line);
    assert!(changed(&pkg).contains(&"+ppt/embeddings/Microsoft_Excel_Worksheet1.xlsx".to_string()));
    assert!(pkg
        .text("ppt/charts/_rels/chart2.xml.rels")
        .unwrap()
        .contains("Target=\"../embeddings/Microsoft_Excel_Worksheet1.xlsx\""));
}

#[test]
fn morph_from_refusals() {
    let mut pkg = pkg_of(&corpus("objects"));
    let e = bad(morph(
        &mut pkg,
        json!({"op": "morph_from", "slide": 256, "pair": [6]}),
    ));
    assert!(e.contains("inside group #5"), "{e}");
    assert!(matches!(
        morph(
            &mut pkg,
            json!({"op": "morph_from", "slide": 256, "pair": [42]})
        ),
        Err(Fail::Gone(_))
    ));
    bad(morph(
        &mut pkg,
        json!({"op": "morph_from", "slide": 256, "duration": 0}),
    ));
    bad(morph(
        &mut pkg,
        json!({"op": "morph_from", "slide": 256, "pair": ["999/2"]}),
    ));
    assert!(changed(&pkg).is_empty());
    // With the real transition writer, and the chart's workbook readable.
    let d = run_with(
        &mut pkg,
        &ZipFiles(corpus("objects")),
        json!({"op": "morph_from", "slide": 256}),
    )
    .unwrap();
    assert!(d.line.contains("(morph by-object 2s)"), "{}", d.line);
}

// ---- a whole call through `apply` ----

#[test]
fn morph_from_through_apply_then_the_copy_changed_by_at_one() {
    let bytes = corpus("morph");
    let mut pkg = pkg_of(&bytes);
    let ops = json!([
        {"op": "morph_from", "slide": 256, "pair": [4], "duration": 1.2},
        {"op": "set_box", "shape": "@1/4", "x": 5, "y": 2},
        {"op": "set_text", "shape": "@1/4", "text": "Beta"}
    ]);
    let mut cx = Cx::new(&mut pkg, &NoFiles, 11);
    let done = apply(&mut cx, ops.as_array().unwrap(), None).unwrap();
    assert_eq!(done.done(), 3);
    let End::Done(d) = &done.ends[0].1 else {
        panic!()
    };
    assert_eq!(d.made, Some(Made::Slide(260)));
    assert!(
        d.line
            .contains("(morph by-object 1.2s): renamed on both slides to pair #4 \"!!Label\""),
        "{}",
        d.line
    );
    assert_eq!(ids(&pkg), vec![256, 260, 257, 258, 259]);
    let deck = pkg.deck().unwrap();
    let (src, copy) = (&deck.slides[0], &deck.slides[1]);
    assert_eq!(
        timing::transition_text(copy.timeline.transition.as_ref().unwrap()),
        "transition: morph by-object 1.2s"
    );
    assert!(src.timeline.transition.is_none());
    // Every shape pairs, the listed one by its !! name on both slides.
    let p = crate::read::morph_pairs(src, copy);
    assert!(p.arrive.is_empty() && p.leave.is_empty(), "{p:?}");
    assert_eq!(
        p.pairs.len(),
        src.shapes.iter().filter(|s| s.group.is_none()).count()
    );
    let at =
        |s: &crate::pptx::Slide, id: u32| s.shapes.iter().find(|x| x.id == id).unwrap().clone();
    let (a, b) = (at(src, 4), at(copy, 4));
    assert_eq!((a.name.as_str(), b.name.as_str()), ("!!Label", "!!Label"));
    let id_of =
        |s: &crate::pptx::Slide, k: Option<usize>| k.and_then(|k| s.shapes.get(k)).map(|x| x.id);
    assert!(p
        .pairs
        .iter()
        .any(|((i, _), (j, _), r)| id_of(src, *i) == Some(4)
            && id_of(copy, *j) == Some(4)
            && *r == crate::timing::morph::Rule::Name));
    // The copy's shape moved and retexted; the source's is as it was.
    assert_eq!(
        (a.text(), b.text()),
        ("Alpha".to_string(), "Beta".to_string())
    );
    let (ra, rb) = (a.rect.unwrap(), b.rect.unwrap());
    assert_eq!((rb.x, rb.y), (5 * 914_400, 2 * 914_400));
    assert_eq!((rb.w, rb.h), (ra.w, ra.h));
    assert_ne!((ra.x, ra.y), (rb.x, rb.y));
    // The package as written reads back.
    let out = written(&bytes, &pkg, &|_| Vec::new());
    let z = crate::zip::Zip::open(&out).unwrap();
    assert_eq!(crate::pptx::read(&z, &out).unwrap().slides.len(), 5);
}

#[test]
fn several_operations_in_one_call() {
    let bytes = corpus("morph");
    let mut pkg = pkg_of(&bytes);
    let ops = json!([
        {"op": "add_slide", "layout": "Title and Content", "after": 256, "title": "New", "notes": "n"},
        {"op": "duplicate_slide", "slide": "@1", "after": "end"},
        {"op": "move_slide", "slide": 259, "after": "start"},
        {"op": "hide_slide", "slide": "@2"},
        {"op": "set_notes", "slide": 257, "text": "notes"},
        {"op": "delete_slide", "slide": 258}
    ]);
    let mut cx = Cx::new(&mut pkg, &NoFiles, 11);
    let done = apply(&mut cx, ops.as_array().unwrap(), None).unwrap();
    assert_eq!(done.done(), 6);
    assert_eq!(ids(&pkg), vec![259, 256, 260, 257, 261]);
    let deck = pkg.deck().unwrap();
    assert!(deck.slides[4].hidden);
    assert_eq!(deck.slides[4].notes, "n");
    assert_eq!(deck.slides[3].notes, "notes");
    let out = written(&bytes, &pkg, &|_| Vec::new());
    let z = crate::zip::Zip::open(&out).unwrap();
    assert_eq!(crate::pptx::read(&z, &out).unwrap().slides.len(), 5);
}

// ---- decks for PowerPoint's acceptance run ----

/// `A3_OUT=<folder> cargo test accept_slides_decks -- --ignored` writes
/// `a3-slides-<case>.pptx` and `a3-slides.json` there.
#[test]
#[ignore]
fn accept_slides_decks() {
    let Ok(out) = std::env::var("A3_OUT") else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let cases: Vec<(&str, Vec<u8>, &str, &str, Value)> = vec![
        (
            "add",
            corpus("agent-written"),
            "agent-written",
            "five slides added from five layouts, with titles, levelled body text, texts by index, and notes (the deck had no notes master)",
            json!([
                {"op": "add_slide", "layout": "Title Slide", "after": "start", "title": "Added first", "body": "a subtitle"},
                {"op": "add_slide", "layout": "Title and Content", "title": "Bullets", "body": ["One", {"text": "one point one", "level": 1}, {"text": "deeper", "level": 2}, "Two"], "notes": "Say this.\nThen that."},
                {"op": "add_slide", "layout": "Comparison", "after": 256, "texts": {"0": "Compare", "1": "Left head", "2": "left body", "3": "Right head", "4": ["right body", "more"]}},
                {"op": "add_slide", "layout": "Picture with Caption", "title": "Empty picture placeholder", "texts": {"2": "caption"}},
                {"op": "add_slide", "layout": "Blank", "notes": "Notes on a blank slide"}
            ]),
        ),
        (
            "add-theme",
            theme_deck("business-sample"),
            "themes/out/business-sample",
            "slides added from a curated theme's layouts with custom prompts, some placeholders left empty",
            json!([
                {"op": "add_slide", "layout": "Key Numbers", "after": "start", "title": "Key numbers", "texts": {"1": "42%"}},
                {"op": "add_slide", "layout": "Three Columns"},
                {"op": "add_slide", "layout": "Figure and Takeaways", "title": "A figure", "texts": {"2": "takeaway"}, "notes": "speaker notes"}
            ]),
        ),
        (
            "duplicate",
            corpus("objects"),
            "objects",
            "the slide with a picture, a table, a chart, a group and animation duplicated twice (the chart copied each time, each copy with its own workbook)",
            json!([
                {"op": "duplicate_slide", "slide": 256},
                {"op": "duplicate_slide", "slide": 256, "after": "end"}
            ]),
        ),
        (
            "duplicate-plain",
            corpus("paragraphs"),
            "paragraphs",
            "a plain animated text slide duplicated to the end, and another with notes duplicated right after itself",
            json!([
                {"op": "duplicate_slide", "slide": 256, "after": "end"},
                {"op": "set_notes", "slide": 258, "text": "notes to be copied"},
                {"op": "duplicate_slide", "slide": 258}
            ]),
        ),
        (
            "duplicate-charts",
            theme_deck("business-sample"),
            "themes/out/business-sample",
            "a slide with two charts (each copy with its own workbook) and a slide with a picture duplicated",
            json!([
                {"op": "duplicate_slide", "slide": 265},
                {"op": "duplicate_slide", "slide": 269}
            ]),
        ),
        (
            "delete",
            corpus("transitions"),
            "transitions",
            "slides 2, 5 and the last deleted",
            json!([
                {"op": "delete_slide", "slide": 257},
                {"op": "delete_slide", "slide": 260},
                {"op": "delete_slide", "slide": 264}
            ]),
        ),
        (
            "move",
            corpus("transitions"),
            "transitions",
            "the first slide moved to after the third, the last to the start, slide 260 to the end",
            json!([
                {"op": "move_slide", "slide": 256, "after": 258},
                {"op": "move_slide", "slide": 264, "after": "start"},
                {"op": "move_slide", "slide": 260, "after": "end"}
            ]),
        ),
        (
            "hide",
            corpus("paragraphs"),
            "paragraphs",
            "slides 2 and 4 hidden, slide 4 shown again, slide 3 hidden",
            json!([
                {"op": "hide_slide", "slide": 257},
                {"op": "hide_slide", "slide": 259},
                {"op": "hide_slide", "slide": 259, "hidden": false},
                {"op": "hide_slide", "slide": 258}
            ]),
        ),
        (
            "notes",
            corpus("morph"),
            "morph",
            "notes on a deck without a notes master: two slides get notes (one with levels), a third gets notes then has them cleared",
            json!([
                {"op": "set_notes", "slide": 256, "text": "First slide's notes.\nSecond paragraph."},
                {"op": "set_notes", "slide": 257, "text": ["Top", {"text": "indented", "level": 1}]},
                {"op": "set_notes", "slide": 258, "text": "to be cleared"},
                {"op": "set_notes", "slide": 258, "text": ""}
            ]),
        ),
        (
            "morph",
            corpus("morph"),
            "morph",
            "a Morph copy of the first slide (shape #4 paired by a !! name on both slides, 1.2 s), its #4 moved and retexted on the copy in the same call",
            json!([
                {"op": "morph_from", "slide": 256, "pair": [4], "duration": 1.2},
                {"op": "set_box", "shape": "@1/4", "x": 5, "y": 2},
                {"op": "set_text", "shape": "@1/4", "text": "Beta"}
            ]),
        ),
        (
            "combination",
            corpus("morph"),
            "morph",
            "add, duplicate the new slide, move, hide, notes and delete in one call",
            json!([
                {"op": "add_slide", "layout": "Title and Content", "after": 256, "title": "New", "body": "body", "notes": "n"},
                {"op": "duplicate_slide", "slide": "@1", "after": "end"},
                {"op": "move_slide", "slide": 259, "after": "start"},
                {"op": "hide_slide", "slide": "@2"},
                {"op": "set_notes", "slide": 257, "text": "notes"},
                {"op": "delete_slide", "slide": 258}
            ]),
        ),
        (
            "duplicate-interactive-plain",
            corpus("interactive"),
            "interactive, its slide's timing the case interactive-trigger's (a click effect and a sequence a shape click plays), spliced in by the test",
            "a slide with clicks and an on-shape-click sequence duplicated with keep_animation: false: the copy has no p:timing at all",
            json!([
                {"op": "duplicate_slide", "slide": 256, "keep_animation": false}
            ]),
        ),
    ];
    let mut index = Vec::new();
    for (case, bytes, from, what, ops) in cases {
        let mut pkg = if case == "duplicate-interactive-plain" {
            with_case_timing("interactive-trigger", true)
        } else {
            pkg_of(&bytes)
        };
        let files = ZipFiles(bytes.clone());
        let mut cx = Cx::new(&mut pkg, &files, 0x5eed_0000 + index.len() as u64);
        let done = apply(&mut cx, ops.as_array().unwrap(), None).unwrap();
        assert_eq!(done.left(), 0);
        if case == "duplicate-interactive-plain" {
            // R4: the source keeps both sequences, the copy has no timing.
            let (src, copy) = (
                pkg.text("ppt/slides/slide1.xml").unwrap(),
                pkg.text("ppt/slides/slide2.xml").unwrap(),
            );
            assert!(src.contains("interactiveSeq") && src.contains("mainSeq"));
            assert!(!copy.contains("timing"), "{copy}");
        }
        pkg.deck().unwrap();
        let deck = format!("a3-slides-{case}.pptx");
        std::fs::write(
            format!("{out}/{deck}"),
            written(&bytes, &pkg, &|_| Vec::new()),
        )
        .unwrap();
        let lines: Vec<String> = done
            .ends
            .iter()
            .map(|(_, e)| match e {
                End::Done(d) => d.line.clone(),
                End::Left(w) => w.clone(),
            })
            .collect();
        index.push(json!({"deck": deck, "from": from, "what": what, "ops": ops, "lines": lines}));
    }
    std::fs::write(
        format!("{out}/a3-slides.json"),
        chimaera_plugin_api::serde_json::to_string_pretty(&Value::Array(index)).unwrap(),
    )
    .unwrap();
}

/// The evals' Blank-only seed (tasks m and n) reads as the tasks say: one
/// layout, Blank; slide 1 fades in by paragraph, one per click, after a fade
/// transition; a duplicate without its animation is a plain slide.
#[test]
fn the_evals_blank_only_seed_reads_as_its_tasks_say() {
    let bytes = std::fs::read(format!(
        "{}/tests/evals/decks/blank-only.pptx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let mut pkg = pkg_of(&bytes);
    let deck = pkg.deck().unwrap();
    let s1 = &deck.slides[0];
    assert_eq!(s1.layout, "Blank");
    assert_eq!(
        s1.timeline.transition.as_ref().map(|t| t.kind.as_str()),
        Some("fade")
    );
    assert_eq!(s1.timeline.clicks(), 3);
    let d = run(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 256, "keep_animation": false}),
    )
    .unwrap();
    let Some(Made::Slide(id)) = d.made else {
        panic!("{d:?}")
    };
    let deck = pkg.deck().unwrap();
    let copy = deck.slides.iter().find(|s| s.id == id).unwrap();
    assert!(
        copy.timeline.transition.is_none(),
        "{:?}",
        copy.timeline.transition
    );
    assert!(copy.timeline.clicks() == 0);
    assert_eq!(copy.layout, "Blank");
}
