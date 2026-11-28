//! The curated themes, embedded: each template (masters and layouts, no
//! slides), its preview sheet and its pptxgenjs master description, plus
//! the one layout table every theme shares (`themes/layouts.json`). None is
//! the default: an agent picks by what the deck is for, or asks.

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
        id: "academic",
        name: "Academic",
        look: "White, navy titles over a thin rule, a footer with presenter and venue",
        fonts: "Arial",
        for_: "research talks, conferences, lab meetings",
        pptx: include_bytes!("../themes/out/academic.pptx"),
        preview: include_bytes!("../themes/out/academic-preview.png"),
        json: include_str!("../themes/out/academic.json"),
    },
    Theme {
        id: "classic",
        name: "Classic",
        look: "White, serif headings, thin black rules, a burgundy accent",
        fonts: "Georgia / Arial",
        for_: "reports, reviews, humanities and policy talks",
        pptx: include_bytes!("../themes/out/classic.pptx"),
        preview: include_bytes!("../themes/out/classic-preview.png"),
        json: include_str!("../themes/out/classic.json"),
    },
    Theme {
        id: "business",
        name: "Business",
        look: "White content slides, blue title and section slides",
        fonts: "Arial",
        for_: "business updates, proposals, reviews",
        pptx: include_bytes!("../themes/out/business.pptx"),
        preview: include_bytes!("../themes/out/business-preview.png"),
        json: include_str!("../themes/out/business.json"),
    },
    Theme {
        id: "dark",
        name: "Dark",
        look: "Charcoal background, white text, a light-blue accent",
        fonts: "Arial",
        for_: "keynotes and talks in large, dim rooms",
        pptx: include_bytes!("../themes/out/dark.pptx"),
        preview: include_bytes!("../themes/out/dark-preview.png"),
        json: include_str!("../themes/out/dark.json"),
    },
];

pub const LAYOUTS: &str = include_str!("../themes/layouts.json");

/// The python-pptx helpers the agent-side skill ships, written beside the
/// themes (`scripts/deck.py` finds `../themes/<name>.pptx`; `themekit.py`
/// makes a theme from a description).
pub const DECK_PY: &str = include_str!("../agent/skills/decks/scripts/deck.py");
pub const THEMEKIT_PY: &str = include_str!("../agent/skills/decks/scripts/themekit.py");

/// Bumped when a theme's files change, so a copy written to the output
/// folder by an older version is replaced.
pub const VERSION: &str = "3";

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
