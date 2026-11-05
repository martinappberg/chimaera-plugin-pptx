//! The curated themes, embedded: each template (masters and layouts, no
//! slides), its preview sheet and its pptxgenjs master description, plus
//! the one layout table every theme shares (`themes/layouts.json`).

pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub look: &'static str,
    pub fonts: &'static str,
    pub for_: &'static str,
    pub pptx: &'static [u8],
    pub preview: &'static [u8],
    pub json: &'static str,
}

pub const THEMES: &[Theme] = &[
    Theme {
        id: "clarity",
        name: "Clarity",
        look: "White, one cobalt accent, generous margins",
        fonts: "Arial / Arial",
        for_: "updates, proposals",
        pptx: include_bytes!("../themes/out/clarity.pptx"),
        preview: include_bytes!("../themes/out/clarity-preview.png"),
        json: include_str!("../themes/out/clarity.json"),
    },
    Theme {
        id: "ink",
        name: "Ink",
        look: "Near-black, warm white text, one amber accent",
        fonts: "Arial / Arial",
        for_: "talks, keynotes",
        pptx: include_bytes!("../themes/out/ink.pptx"),
        preview: include_bytes!("../themes/out/ink-preview.png"),
        json: include_str!("../themes/out/ink.json"),
    },
    Theme {
        id: "folio",
        name: "Folio",
        look: "Warm paper, serif headlines, thin rules",
        fonts: "Georgia / Arial",
        for_: "narrative, reviews",
        pptx: include_bytes!("../themes/out/folio.pptx"),
        preview: include_bytes!("../themes/out/folio-preview.png"),
        json: include_str!("../themes/out/folio.json"),
    },
    Theme {
        id: "lab",
        name: "Lab",
        look: "Light grey, figure-first layouts, numbered captions",
        fonts: "Calibri / Calibri",
        for_: "research talks, lab meetings",
        pptx: include_bytes!("../themes/out/lab.pptx"),
        preview: include_bytes!("../themes/out/lab-preview.png"),
        json: include_str!("../themes/out/lab.json"),
    },
];

pub const LAYOUTS: &str = include_str!("../themes/layouts.json");

/// The python-pptx helper the agent-side skill ships, written beside the
/// themes (`scripts/deck.py` finds `../themes/<name>.pptx`).
pub const DECK_PY: &str = include_str!("../agent/skills/decks/scripts/deck.py");

pub fn find(name: &str) -> Option<&'static Theme> {
    let want = name.trim().to_ascii_lowercase();
    THEMES
        .iter()
        .find(|t| t.id == want || t.name.eq_ignore_ascii_case(&want))
}

/// The shared layout table in words: one line per layout, each
/// placeholder's idx, type and what it is for.
pub fn layout_table() -> String {
    use chimaera_plugin_api::serde_json::{self, Value};
    let Ok(v) = serde_json::from_str::<Value>(LAYOUTS) else {
        return String::new();
    };
    let mut out = String::new();
    for l in v["layouts"].as_array().into_iter().flatten() {
        let phs: Vec<String> = l["placeholders"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| {
                format!(
                    "idx {} {} ({})",
                    p["idx"],
                    p["type"].as_str().unwrap_or(""),
                    p["purpose"].as_str().unwrap_or("")
                )
            })
            .collect();
        out.push_str(&format!(
            "- \"{}\": {}\n",
            l["name"].as_str().unwrap_or(""),
            phs.join("; ")
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pptx, zip};

    #[test]
    fn every_theme_is_a_template_with_the_shared_layouts() {
        let table = layout_table();
        assert!(table.contains("\"Title and Content\""), "{table}");
        for t in THEMES {
            let bytes = t.pptx.to_vec();
            let z = zip::Zip::open(&bytes).unwrap();
            assert!(z.has("ppt/presentation.xml"), "{}", t.id);
            let deck = pptx::read(&z, &bytes).unwrap();
            assert!(deck.slides.is_empty(), "{} ships slides", t.id);
            assert!(t.preview.starts_with(b"\x89PNG"), "{}", t.id);
            assert!(find(t.name).is_some());
        }
    }
}
