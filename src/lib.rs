//! PowerPoint for Chimaera (plugin API 0.2): agents see their slides
//! (`render_slides`: LibreOffice → PDF → pictures rasterized in this
//! component), build on curated themes (`deck_themes`, `deck_guide`), and
//! fix what the deck checker finds (`check_deck`, and `diagnostics/1` for
//! the Slides tab). Design: chimaera's docs/design/pptx-plugin-plan.md.

pub mod checks;
pub mod plugin;
pub mod pptx;
pub mod read;
pub mod render;
pub mod snapshot;
pub mod themes;
pub mod timing;
pub mod view;
pub mod zip;

use plugin::Pptx;
chimaera_plugin_api::export!(Pptx);

#[cfg(test)]
mod fixture_tests {
    use crate::{checks, pptx, render, zip};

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
        for theme in ["academic", "classic", "business", "dark"] {
            let bytes = std::fs::read(format!(
                "{}/themes/out/{theme}-sample.pptx",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            let z = zip::Zip::open(&bytes).unwrap();
            let deck = pptx::read(&z, &bytes).unwrap();
            assert_eq!(deck.slides.len(), 11, "{theme}");
            let bad: Vec<String> = checks::static_checks(&deck)
                .iter()
                .filter(|f| f.severity != "info")
                .map(checks::Finding::line)
                .collect();
            assert!(bad.is_empty(), "{theme}: {bad:#?}");
        }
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
}
