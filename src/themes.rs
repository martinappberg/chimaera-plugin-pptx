//! The curated themes, embedded: each template (masters and layouts, no
//! slides), its preview sheet and strip and its pptxgenjs master
//! description, plus the one layout table every theme shares
//! (`themes/layouts.json`: names, placeholder idx and purposes; where a
//! placeholder sits is each theme's own). None is the default: an agent
//! picks by what the deck is for, or asks.

pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub look: &'static str,
    pub fonts: &'static str,
    pub for_: &'static str,
    pub pptx: &'static [u8],
    /// Every layout of the sample deck on one sheet.
    pub preview: &'static [u8],
    /// Four of its slides in a row: enough to tell the themes apart in a list.
    pub strip: &'static [u8],
    pub json: &'static str,
}

/// Grouped by what a deck is for: research (Academic, Journal), words and
/// stories (Classic, Editorial), work (Business, Minimal), the room (Dark,
/// Contrast).
pub const THEMES: &[Theme] = &[
    Theme {
        id: "academic",
        name: "Academic",
        look: "White, a navy title slide and dividers, bold navy titles over a blue rule",
        fonts: "Arial",
        for_: "research talks to a mixed audience: conferences, seminars, defences",
        pptx: include_bytes!("../themes/out/academic.pptx"),
        preview: include_bytes!("../themes/out/academic-preview.png"),
        strip: include_bytes!("../themes/out/academic-strip.png"),
        json: include_str!("../themes/out/academic.json"),
    },
    Theme {
        id: "journal",
        name: "Journal",
        look: "White, a slim bold claim at the top and the figure down to the edge",
        fonts: "Arial",
        for_: "results talks where each slide is one figure and its claim: lab meetings, journal clubs, committee meetings",
        pptx: include_bytes!("../themes/out/journal.pptx"),
        preview: include_bytes!("../themes/out/journal-preview.png"),
        strip: include_bytes!("../themes/out/journal-strip.png"),
        json: include_str!("../themes/out/journal.json"),
    },
    Theme {
        id: "classic",
        name: "Classic",
        look: "White, centred serif title slides between ruled lines, serif headings, a burgundy accent",
        fonts: "Times New Roman / Arial",
        for_: "reports, reviews, and humanities, law and policy talks, where the argument is in words",
        pptx: include_bytes!("../themes/out/classic.pptx"),
        preview: include_bytes!("../themes/out/classic-preview.png"),
        strip: include_bytes!("../themes/out/classic-strip.png"),
        json: include_str!("../themes/out/classic.json"),
    },
    Theme {
        id: "editorial",
        name: "Editorial",
        look: "Warm paper, serif type throughout, a terracotta accent, quotations set large",
        fonts: "Times New Roman",
        for_: "talks that tell a story to a general audience: public lectures, teaching, outreach",
        pptx: include_bytes!("../themes/out/editorial.pptx"),
        preview: include_bytes!("../themes/out/editorial-preview.png"),
        strip: include_bytes!("../themes/out/editorial-strip.png"),
        json: include_str!("../themes/out/editorial.json"),
    },
    Theme {
        id: "business",
        name: "Business",
        look: "White content slides with a blue marker beside the title, blue title and section slides",
        fonts: "Arial",
        for_: "business updates, proposals and reviews: numbers, options and a decision",
        pptx: include_bytes!("../themes/out/business.pptx"),
        preview: include_bytes!("../themes/out/business-preview.png"),
        strip: include_bytes!("../themes/out/business-strip.png"),
        json: include_str!("../themes/out/business.json"),
    },
    Theme {
        id: "minimal",
        name: "Minimal",
        look: "White, very large black type, one red mark, nothing else",
        fonts: "Arial",
        for_: "talks with one idea per slide: keynotes, pitches, lightning talks",
        pptx: include_bytes!("../themes/out/minimal.pptx"),
        preview: include_bytes!("../themes/out/minimal-preview.png"),
        strip: include_bytes!("../themes/out/minimal-strip.png"),
        json: include_str!("../themes/out/minimal.json"),
    },
    Theme {
        id: "dark",
        name: "Dark",
        look: "Charcoal background, white type, a light-blue accent",
        fonts: "Arial",
        for_: "keynotes and talks in large, dim rooms, on a bright screen",
        pptx: include_bytes!("../themes/out/dark.pptx"),
        preview: include_bytes!("../themes/out/dark-preview.png"),
        strip: include_bytes!("../themes/out/dark-strip.png"),
        json: include_str!("../themes/out/dark.json"),
    },
    Theme {
        id: "contrast",
        name: "Contrast",
        look: "Black on white with no greys or tints, heavy rules, large bold type, black title slides",
        fonts: "Arial",
        for_: "a weak projector, a bright room or a shared screen, and viewers with low vision",
        pptx: include_bytes!("../themes/out/contrast.pptx"),
        preview: include_bytes!("../themes/out/contrast-preview.png"),
        strip: include_bytes!("../themes/out/contrast-strip.png"),
        json: include_str!("../themes/out/contrast.json"),
    },
];

pub const LAYOUTS: &str = include_str!("../themes/layouts.json");

/// The python-pptx helpers the agent-side skill ships, written beside the
/// themes (`scripts/deck.py` finds `../themes/<name>.pptx`; `themekit.py`
/// makes a theme from a description).
pub const DECK_PY: &str = include_str!("../agent/skills/decks/scripts/deck.py");
pub const THEMEKIT_PY: &str = include_str!("../agent/skills/decks/scripts/themekit.py");

/// Bumped when a theme's files or the scripts beside them change, so a copy
/// written to the output folder by an older version is replaced.
pub const VERSION: &str = "5";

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
        assert_eq!(THEMES.len(), 8);
        for t in THEMES {
            let bytes = t.pptx.to_vec();
            let z = zip::Zip::open(&bytes).unwrap();
            assert!(z.has("ppt/presentation.xml"), "{}", t.id);
            let deck = pptx::read(&z, &bytes).unwrap();
            assert!(deck.slides.is_empty(), "{} ships slides", t.id);
            assert!(t.preview.starts_with(b"\x89PNG"), "{}", t.id);
            assert!(t.strip.starts_with(b"\x89PNG"), "{}", t.id);
            assert!(find(t.name).is_some());
        }
    }

    /// The contract decks, the skill and the guide were written against:
    /// the first eleven layouts by name, in order, each with the placeholder
    /// idx it has always had, in every theme. Layouts are only ever added
    /// after them.
    #[test]
    fn the_first_eleven_layouts_and_their_idx_never_change() {
        const CONTRACT: &[(&str, &[u32])] = &[
            ("Title", &[0, 1]),
            ("Section", &[0, 1]),
            ("Title and Content", &[0, 1]),
            ("Two Content", &[0, 1, 2]),
            ("Comparison", &[0, 1, 2, 3, 4]),
            ("Title Only", &[0]),
            ("Figure", &[0, 1, 2]),
            ("Figure and Text", &[0, 1, 2]),
            ("Two Figures", &[0, 1, 2, 3, 4]),
            ("References", &[0, 1]),
            ("Closing", &[0, 1]),
        ];
        // The shared table says so.
        let v: chimaera_plugin_api::serde_json::Value =
            chimaera_plugin_api::serde_json::from_str(LAYOUTS).unwrap();
        let listed = v["layouts"].as_array().unwrap();
        assert!(listed.len() >= CONTRACT.len());
        for (l, (name, idx)) in listed.iter().zip(CONTRACT) {
            assert_eq!(l["name"].as_str().unwrap(), *name);
            let got: Vec<u32> = l["placeholders"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["idx"].as_u64().unwrap() as u32)
                .collect();
            assert_eq!(&got, idx, "{name}");
        }
        // And every template is built that way: slideLayoutN.xml is the Nth
        // layout of the master, named so, with those placeholders.
        for t in THEMES {
            let bytes = t.pptx.to_vec();
            let z = zip::Zip::open(&bytes).unwrap();
            let master = z
                .read_text(&bytes, "ppt/slideMasters/slideMaster1.xml")
                .unwrap();
            let rels = z
                .read_text(&bytes, "ppt/slideMasters/_rels/slideMaster1.xml.rels")
                .unwrap();
            let rels = roxmltree::Document::parse(&rels).unwrap();
            let master = roxmltree::Document::parse(&master).unwrap();
            let order: Vec<String> = master
                .descendants()
                .filter(|n| n.has_tag_name("sldLayoutId"))
                .map(|n| {
                    let rid = n
                        .attributes()
                        .find(|a| a.name() == "id" && a.namespace().is_some())
                        .unwrap()
                        .value()
                        .to_string();
                    rels.descendants()
                        .find(|r| r.attribute("Id") == Some(rid.as_str()))
                        .unwrap()
                        .attribute("Target")
                        .unwrap()
                        .trim_start_matches("../")
                        .to_string()
                })
                .collect();
            assert!(order.len() >= CONTRACT.len(), "{}", t.id);
            for (part, (name, idx)) in order.iter().zip(CONTRACT) {
                let xml = z.read_text(&bytes, &format!("ppt/{part}")).unwrap();
                let doc = roxmltree::Document::parse(&xml).unwrap();
                let got = doc
                    .descendants()
                    .find(|n| n.has_tag_name("cSld"))
                    .and_then(|n| n.attribute("name"))
                    .unwrap();
                assert_eq!(got, *name, "{}: {part}", t.id);
                let have: Vec<u32> = doc
                    .descendants()
                    .filter(|n| n.has_tag_name("ph"))
                    .map(|n| n.attribute("idx").map_or(0, |v| v.parse().unwrap()))
                    .collect();
                for i in *idx {
                    assert!(have.contains(i), "{}: {name} lost idx {i}", t.id);
                }
            }
        }
    }
}
