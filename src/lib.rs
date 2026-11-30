//! PowerPoint for Chimaera (plugin API 0.5): agents see their slides
//! (`render_slides`: LibreOffice → PDF → pictures rasterized in this
//! component), read decks by id (`deck_read`), change them in place
//! (`deck_edit`: `edit`, `edit_tool`, `queue`), build on curated themes
//! (`deck_themes`, `deck_guide`), and fix what the deck checker finds
//! (`check_deck`, and `diagnostics/1` for the Slides tab). Design:
//! chimaera's docs/design/pptx-plugin-plan.md.

pub mod builds;
pub mod checks;
pub mod color;
pub mod edit;
pub mod edit_tool;
pub mod frames;
pub mod icons;
pub mod opsfile;
pub mod outline;
pub mod pass;
pub mod picture;
pub mod plugin;
pub mod pptx;
pub mod queue;
pub mod read;
pub mod render;
pub mod snapjson;
pub mod snapshot;
pub mod svgshapes;
pub mod themes;
pub mod timing;
pub mod timing_write;
pub mod view;
pub mod zip;

#[cfg(test)]
mod large_tests;
#[cfg(test)]
pub mod largedeck;
#[cfg(test)]
pub mod memtest;

use plugin::Pptx;
chimaera_plugin_api::export!(Pptx);

#[cfg(test)]
mod fixture_tests {
    use crate::{checks, pptx, read, render, snapshot, themes, zip};

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/decks/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn the_flawed_deck_shows_each_problem() {
        let bytes = fixture("flawed.pptx");
        let z = zip::Zip::open(&bytes).unwrap();
        let deck = pptx::read(&z, &bytes).unwrap();
        assert_eq!(deck.slides.len(), 3);
        assert_eq!(deck.slides[0].layout, "Title and Content");
        let body = deck.slides[0]
            .shapes
            .iter()
            .find(|s| s.ph.as_deref() == Some("obj"))
            .unwrap();
        assert!(body.rect.is_some() && body.paras[0].runs[0].size > 0.0);

        let mut all = checks::static_checks(&deck);
        let pdf = fixture("flawed.pdf");
        let doc = render::Doc::open(pdf.clone()).unwrap();
        assert_eq!(doc.pages(), 3);
        let measured = checks::Measured {
            pages: (0..doc.pages()).map(|i| doc.measure(i)).collect(),
            fonts: render::Doc::fonts(&pdf),
        };
        all.extend(checks::measured_checks(&deck, &measured));
        let all = checks::sorted(all);
        let lines: Vec<String> = all.iter().map(checks::Finding::line).collect();
        let has = |slide: usize, code: &str| all.iter().any(|f| f.slide == slide && f.code == code);
        assert!(has(1, "overflow"), "{lines:#?}");
        assert!(has(2, "off-slide"), "{lines:#?}");
        assert!(has(2, "contrast"), "{lines:#?}");
        assert!(has(2, "small-type"), "{lines:#?}");
        assert!(has(0, "font-not-embedded"), "{lines:#?}");
        assert!(has(3, "empty-placeholder"), "{lines:#?}");
        assert!(!has(3, "overflow"), "{lines:#?}");
        assert_eq!(all[0].severity, "error");
        // A shape's finding links to the shape: its slide and its box in points.
        let off = all
            .iter()
            .find(|f| f.slide == 2 && f.code == "off-slide")
            .unwrap();
        let place = off.place("flawed.pptx").unwrap();
        assert!(place.starts_with("flawed.pptx#slide=2&xywh="), "{place}");
        assert_eq!(
            place.rsplit('=').next().unwrap().split(',').count(),
            4,
            "{place}"
        );
        let deck_wide = all.iter().find(|f| f.slide == 0).unwrap();
        assert!(deck_wide.place("flawed.pptx").is_none());
        eprintln!("{}", lines.join("\n"));
    }

    #[test]
    fn every_themes_sample_deck_passes_its_own_checks() {
        for theme in themes::THEMES.iter().map(|t| t.id) {
            let bytes = std::fs::read(format!(
                "{}/themes/out/{theme}-sample.pptx",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            let z = zip::Zip::open(&bytes).unwrap();
            let deck = pptx::read(&z, &bytes).unwrap();
            // One slide for every layout.
            assert_eq!(deck.slides.len(), 21, "{theme}");
            let bad: Vec<String> = checks::static_checks(&deck)
                .iter()
                .filter(|f| f.severity != "info")
                .map(checks::Finding::line)
                .collect();
            assert!(bad.is_empty(), "{theme}: {bad:#?}");
        }
    }

    /// Any decks, checked as `check_deck` checks them, for whoever changes a
    /// theme: `CHECK_DECKS` names a file of lines `deck.pptx<TAB>deck.pdf`
    /// (the PDF is LibreOffice's render; leave it out for the static checks
    /// alone). Prints every finding, notes included, and how many ask for a
    /// fix. `themes/README.md` has the commands.
    #[test]
    #[ignore = "set CHECK_DECKS to a list of decks"]
    fn check_the_decks_a_file_names() {
        let Ok(list) = std::env::var("CHECK_DECKS") else {
            return;
        };
        let mut fix = 0;
        for line in std::fs::read_to_string(list).unwrap().lines() {
            let (deck_path, pdf_path) = line.split_once('\t').unwrap_or((line, ""));
            let bytes = std::fs::read(deck_path).unwrap();
            let z = zip::Zip::open(&bytes).unwrap();
            let deck = pptx::read(&z, &bytes).unwrap();
            let mut all = checks::static_checks(&deck);
            if !pdf_path.is_empty() {
                let pdf = std::fs::read(pdf_path).unwrap();
                let doc = render::Doc::open(pdf.clone()).unwrap();
                let measured = checks::Measured {
                    pages: (0..doc.pages()).map(|i| doc.measure(i)).collect(),
                    fonts: render::Doc::fonts(&pdf),
                };
                all.extend(checks::measured_checks(&deck, &measured));
            }
            for f in checks::sorted(all) {
                fix += usize::from(f.severity != "info");
                println!("{deck_path}\t{}\t{}", f.severity, f.line());
            }
        }
        println!("to fix: {fix}");
    }

    #[test]
    fn an_agents_themed_deck_measures_clean() {
        // Built by an agent in a live run (an earlier theme, a native chart
        // whose "May" label sits under a title that says May).
        let bytes = fixture("agent-h1.pptx");
        let z = zip::Zip::open(&bytes).unwrap();
        let deck = pptx::read(&z, &bytes).unwrap();
        let pdf = fixture("agent-h1.pdf");
        let doc = render::Doc::open(pdf.clone()).unwrap();
        let measured = checks::Measured {
            pages: (0..doc.pages()).map(|i| doc.measure(i)).collect(),
            fonts: render::Doc::fonts(&pdf),
        };
        let found: Vec<String> = checks::measured_checks(&deck, &measured)
            .iter()
            .chain(checks::static_checks(&deck).iter())
            .filter(|f| f.severity != "info")
            .map(checks::Finding::line)
            .collect();
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn pages_render_to_pictures_and_a_sheet() {
        let doc = render::Doc::open(fixture("agent-h1.pdf")).unwrap();
        let (w, h, rgba) = doc.rgba(0, 1600).unwrap();
        assert_eq!(w, 1600);
        assert!(h > 850 && h < 950, "{h}");
        let png = render::png(w, h, &rgba).unwrap();
        let mut sheet = render::Sheet::new(1600, f64::from(w) / f64::from(h), 7);
        for i in 0..7 {
            let (w, h, rgba) = doc.rgba(i, 800).unwrap();
            let (tw, th, t) = render::shrink(w, h, &rgba, sheet.cell_width());
            sheet.put(i as u32, i + 1, tw, th, &t);
        }
        let sheet_png = render::png(sheet.w, sheet.h, &sheet.rgba).unwrap();
        let dir = std::env::temp_dir().join("pptx-plugin-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("slide-1.png"), &png).unwrap();
        std::fs::write(dir.join("sheet.png"), &sheet_png).unwrap();
        eprintln!("wrote {}", dir.display());
    }

    /// A corpus deck with some parts replaced, repacked stored.
    fn repack(name: &str, replace: &[(&str, String)]) -> Vec<u8> {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/{name}.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = zip::Zip::open(&bytes).unwrap();
        let (mut out, mut cd) = (Vec::new(), Vec::new());
        let n = z.entries.len();
        for e in &z.entries {
            let data = match replace.iter().find(|(p, _)| *p == e.name) {
                Some((_, x)) => x.clone().into_bytes(),
                None => z.read(&bytes, &e.name).unwrap(),
            };
            let off = out.len() as u32;
            let name = e.name.as_bytes();
            let head = |sig: u32, central: bool| {
                let mut h = sig.to_le_bytes().to_vec();
                if central {
                    h.extend(20u16.to_le_bytes());
                }
                h.extend(20u16.to_le_bytes()); // version
                h.extend([0u8; 4]); // flags, method (stored)
                h.extend([0u8; 4]); // time, date
                h.extend([0u8; 4]); // crc (not checked)
                h.extend((data.len() as u32).to_le_bytes());
                h.extend((data.len() as u32).to_le_bytes());
                h.extend((name.len() as u16).to_le_bytes());
                h.extend(0u16.to_le_bytes());
                if central {
                    h.extend([0u8; 10]); // comment, disk, attributes
                    h.extend(off.to_le_bytes());
                }
                h.extend(name);
                h
            };
            out.extend(head(0x0403_4b50, false));
            out.extend(&data);
            cd.extend(head(0x0201_4b50, true));
        }
        let cd_off = out.len() as u32;
        out.extend(&cd);
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0u8; 4]);
        out.extend((n as u16).to_le_bytes());
        out.extend((n as u16).to_le_bytes());
        out.extend((cd.len() as u32).to_le_bytes());
        out.extend(cd_off.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main""#;

    fn sp(id: u32, name: &str, x: i64) -> String {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="914400"/><a:ext cx="1828800" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>{name}</a:t></a:r></a:p></p:txBody></p:sp>"#
        )
    }

    /// An equation as PowerPoint writes it: the shape in mc:Choice (a14),
    /// a picture of it in mc:Fallback.
    fn equation(x: i64) -> String {
        format!(
            r#"<mc:AlternateContent><mc:Choice Requires="a14">{}</mc:Choice><mc:Fallback><p:pic><p:nvPicPr><p:cNvPr id="6" name="Equation"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill/><p:spPr><a:xfrm><a:off x="{x}" y="0"/><a:ext cx="10" cy="10"/></a:xfrm></p:spPr></p:pic></mc:Fallback></mc:AlternateContent>"#,
            sp(6, "Equation", x)
        )
    }

    fn deep_groups(levels: usize) -> String {
        let mut s = String::new();
        for i in 0..levels {
            s.push_str(&format!(r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{}" name="G{i}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#, 100 + i));
        }
        s.push_str(&sp(99, "Deep", 0));
        for _ in 0..levels {
            s.push_str("</p:grpSp>");
        }
        s
    }

    fn slide(body: &str, timing: &str, transition: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld {NS}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{body}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>{transition}{timing}</p:sld>"#
        )
    }

    #[test]
    fn shapes_in_alternate_content_are_in_the_model() {
        let appear6 = r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4"><p:childTnLst><p:par><p:cTn id="5" presetID="1" presetClass="entr" presetSubtype="0" nodeType="clickEffect"><p:childTnLst><p:set><p:cBhvr><p:cTn id="6" dur="1"/><p:tgtEl><p:spTgt spid="6"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#;
        let morph = r#"<mc:AlternateContent><mc:Choice xmlns:p159="http://schemas.microsoft.com/office/powerpoint/2015/09/main" Requires="p159"><p:transition><p159:morph option="byObject"/></p:transition></mc:Choice><mc:Fallback><p:transition><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>"#;
        let s1 = slide(
            &format!(
                "{}{}{}",
                sp(2, "Title", 0),
                equation(914_400),
                deep_groups(20)
            ),
            appear6,
            "",
        );
        let s2 = slide(
            &format!("{}{}", sp(2, "Title", 0), equation(3 * 914_400)),
            "",
            morph,
        );
        let bytes = repack(
            "triggers",
            &[("ppt/slides/slide1.xml", s1), ("ppt/slides/slide2.xml", s2)],
        );
        let z = zip::Zip::open(&bytes).unwrap();
        let deck = pptx::read(&z, &bytes).unwrap();
        let s = &deck.slides[0];
        let eq = s.shapes.iter().find(|x| x.id == 6).unwrap();
        assert_eq!((eq.elem, eq.name.as_str()), ("sp", "Equation"));
        // 16 groups listed; the rest (4 groups and the shape) counted.
        assert_eq!(s.unlisted, 5);
        assert!(s.shapes.iter().all(|x| x.depth < pptx::GROUP_DEPTH_MAX));
        let codes: Vec<&str> = checks::static_checks(&deck)
            .iter()
            .map(|f| f.code)
            .collect();
        assert!(!codes.contains(&"anim-missing-target"), "{codes:?}");
        let inv = read::inventory(s).join("\n");
        assert!(
            inv.contains("#6 \"Equation\" text") && inv.contains("— appears click 1"),
            "{inv}"
        );
        assert!(
            inv.contains("5 shapes in groups nested deeper than 16"),
            "{inv}"
        );
        let m = read::morph_lines(&deck.slides[0], &deck.slides[1]).join("\n");
        assert!(
            m.contains("#6 \"Equation\" ← #6 \"Equation\": moved 2in right"),
            "{m}"
        );
        let snap = snapshot::Snapshot::of(&deck, "x");
        assert!(snap.slides[0].shapes.iter().any(|x| x.id == 6));
    }

    #[test]
    fn a_slide_part_over_4_mib_keeps_its_place_and_isnt_parsed() {
        let big = slide(&format!("<!--{}-->", "x".repeat(4 << 20)), "", "");
        let bytes = repack("triggers", &[("ppt/slides/slide2.xml", big)]);
        let z = zip::Zip::open(&bytes).unwrap();
        let deck = pptx::read(&z, &bytes).unwrap();
        assert_eq!(deck.slides.len(), 3);
        assert_eq!((deck.slides[1].n, deck.slides[1].id), (2, 257));
        assert_eq!(deck.slides[1].timeline.skipped, Some("part-too-large"));
        assert_eq!(deck.slides[2].n, 3);
        let t = read::answer("t.pptx", &deck, None, None, read::ANSWER_MAX).unwrap();
        assert!(
            t.contains("slide 257 · position 2 · not read: its XML is over 4 MiB"),
            "{t}"
        );
    }

    /// A corpus deck's part, as text.
    fn corpus_part(name: &str, part: &str) -> String {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/{name}.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = zip::Zip::open(&bytes).unwrap();
        String::from_utf8(z.read(&bytes, part).unwrap()).unwrap()
    }

    /// A corpus deck with some parts edited (`from` → `to` in each), read.
    fn edited(name: &str, edits: &[(&str, &str, &str)]) -> pptx::Deck {
        let mut parts: Vec<(&str, String)> = Vec::new();
        for (part, from, to) in edits {
            let k = match parts.iter().position(|(p, _)| p == part) {
                Some(k) => k,
                None => {
                    parts.push((part, corpus_part(name, part)));
                    parts.len() - 1
                }
            };
            let x = &mut parts[k].1;
            assert!(x.contains(from), "{part}: {from}");
            *x = x.replacen(from, to, 1);
        }
        let bytes = repack(name, &parts);
        let z = zip::Zip::open(&bytes).unwrap();
        pptx::read(&z, &bytes).unwrap()
    }

    fn morph_findings(deck: &pptx::Deck) -> Vec<checks::Finding> {
        checks::static_checks(deck)
            .into_iter()
            .filter(|f| f.code == "morph-kind")
            .collect()
    }

    /// R34: a same-named shape of another kind fades, and the check says so.
    #[test]
    fn a_same_named_shape_of_another_kind_wont_morph() {
        // Slide 2's "Box" drawn as an ellipse: its first geometry.
        let x = corpus_part("morph", "ppt/slides/slide2.xml");
        let at = x.find(r#"name="Box""#).unwrap();
        let geom = at + x[at..].find(r#"prst="rect""#).unwrap();
        let mut y = x.clone();
        y.replace_range(geom..geom + r#"prst="rect""#.len(), r#"prst="ellipse""#);
        let bytes = repack("morph", &[("ppt/slides/slide2.xml", y)]);
        let z = zip::Zip::open(&bytes).unwrap();
        let d = pptx::read(&z, &bytes).unwrap();
        let f: Vec<_> = morph_findings(&d)
            .into_iter()
            .filter(|f| f.shape.as_deref() == Some("Box"))
            .collect();
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].slide, 2);
        assert!(
            f[0].message
                .starts_with("\"Box\" is a text:ellipse here and a text on slide 1"),
            "{}",
            f[0].message
        );
        assert!(
            f[0].fix.contains("\"!!Box\"") && f[0].fix.contains("same kind"),
            "{}",
            f[0].fix
        );
    }

    /// R34: a picture's kind is the element alone. Cropped to an ellipse
    /// and named as the picture before, it still pairs (the same image):
    /// nothing to say. Another image under that name fades: said.
    #[test]
    fn a_same_named_picture_pairs_by_its_image_not_its_crop() {
        let crop = edited(
            "morph-pairs",
            &[
                ("ppt/slides/slide6.xml", r#"name="p3""#, r#"name="p1""#),
                (
                    "ppt/slides/slide6.xml",
                    r#"cy="1097280"/></a:xfrm><a:prstGeom prst="rect">"#,
                    r#"cy="1097280"/></a:xfrm><a:prstGeom prst="ellipse">"#,
                ),
            ],
        );
        let pairs = read::morph_pairs(&crop.slides[4], &crop.slides[5]);
        assert!(pairs
            .pairs
            .iter()
            .any(|(a, b, _)| (a.1.as_str(), b.1.as_str()) == ("2", "2")));
        assert!(
            morph_findings(&crop).iter().all(|f| f.slide != 6),
            "{:#?}",
            morph_findings(&crop)
        );
        let other = edited(
            "morph-pairs",
            &[
                ("ppt/slides/slide6.xml", r#"name="p3""#, r#"name="p1""#),
                (
                    "ppt/slides/_rels/slide6.xml.rels",
                    "../media/image1.png",
                    "../media/image9.png",
                ),
            ],
        );
        let f: Vec<_> = morph_findings(&other)
            .into_iter()
            .filter(|f| f.slide == 6)
            .collect();
        assert_eq!(f.len(), 1, "{f:#?}");
        assert!(
            f[0].message
                .starts_with("\"p1\" shows another picture here than on slide 5"),
            "{}",
            f[0].message
        );
        assert!(f[0].fix.contains("\"!!p1\""), "{}", f[0].fix);
    }

    /// A hidden slide read without a layout is still hidden: Morph skips
    /// it for the slide shown before (R34).
    #[test]
    fn a_hidden_slide_without_a_layout_is_not_the_slide_shown_before() {
        let d = edited(
            "morph-pairs",
            &[(
                "ppt/slides/_rels/slide14.xml.rels",
                "/slideLayout\" Target=\"../slideLayouts/slideLayout7.xml\"",
                "/notesSlide\" Target=\"../notesSlides/none.xml\"",
            )],
        );
        let s14 = &d.slides[13];
        assert_eq!(s14.unread.as_deref(), Some("it has no layout"));
        assert!(s14.hidden);
        let before = d.shown_before(&d.slides[14]).unwrap();
        assert_eq!(before.part, "ppt/slides/slide13.xml");
    }

    /// Morph's shapes are kept only where a Morph compares them: on Morph
    /// slides and the slides shown before them.
    #[test]
    fn morph_shapes_are_kept_only_where_a_morph_reads_them() {
        let d = {
            let bytes = std::fs::read(format!(
                "{}/tests/fixtures/timing/decks/morph-pairs.pptx",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            let z = zip::Zip::open(&bytes).unwrap();
            pptx::read(&z, &bytes).unwrap()
        };
        let kept: Vec<usize> = d
            .slides
            .iter()
            .filter(|s| !s.morph.shapes.is_empty())
            .map(|s| s.n)
            .collect();
        // Slide 14 is hidden and no Morph's: its shape is not kept; slide
        // 13 is, for slide 15 (Morph) across it.
        assert_eq!(kept, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15]);
        for name in ["triggers", "transitions", "paths"] {
            let bytes = std::fs::read(format!(
                "{}/tests/fixtures/timing/decks/{name}.pptx",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            let z = zip::Zip::open(&bytes).unwrap();
            let d = pptx::read(&z, &bytes).unwrap();
            assert!(d.slides.iter().all(|s| s.morph.shapes.is_empty()), "{name}");
        }
    }
}
