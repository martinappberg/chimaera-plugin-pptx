//! The two tabs as `ui/1` trees: Slides (one deck's rendered slides and its
//! problems) and Themes (the gallery). Pure: data in, trees out.

use chimaera_plugin_api::serde_json::{json, Value};
use chimaera_plugin_api::ui;

use crate::themes;

/// What the Slides tab shows about one deck.
pub struct Deck<'a> {
    pub path: &'a str,
    pub key: &'a str,
    /// `rendering`, `done`, `failed`, `missing` (no LibreOffice), `new`.
    pub state: &'a str,
    pub pages: usize,
    pub errors: usize,
    pub warnings: usize,
    /// Problems per slide (index 0 = slide 1).
    pub per_slide: Vec<usize>,
    pub detail: Option<String>,
    pub pdf: Option<String>,
    pub narrow: bool,
    pub ago: Option<String>,
}

pub fn empty_slides() -> Value {
    ui::tree(json!({
        "type": "empty",
        "title": "No deck yet",
        "text": "Press Check on a .pptx file to see its slides and their problems here.",
    }))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn slides(d: &Deck) -> Value {
    let (state, label) = match d.state {
        "rendering" => ("busy", "Rendering…".to_string()),
        "missing" => ("warn", "No LibreOffice".to_string()),
        "failed" => ("bad", "Couldn't render".to_string()),
        "done" if d.errors > 0 => (
            "bad",
            format!("{} slides · {} to fix", d.pages, d.errors + d.warnings),
        ),
        "done" if d.warnings > 0 => (
            "warn",
            format!("{} slides · {} to fix", d.pages, d.warnings),
        ),
        "done" => ("ok", format!("{} slides · nothing to fix", d.pages)),
        _ => ("idle", "Not rendered".to_string()),
    };
    let mut status = json!({"type": "status", "text": label, "state": state});
    if let Some(ago) = &d.ago {
        status["detail"] = json!(ago);
    }
    let mut actions = vec![json!({
        "type": "button", "label": "Render again", "action": "render",
        "payload": {"file": d.path}, "icon": "refresh",
        "disabled": d.state == "rendering",
    })];
    if let Some(pdf) = &d.pdf {
        let beside = match d.path.rsplit_once('.') {
            Some((stem, _)) => format!("{stem}.pdf"),
            None => format!("{}.pdf", d.path),
        };
        actions.push(json!({
            "type": "button", "label": "Save PDF", "action": "save-to-workspace",
            "payload": {"from": pdf, "to": beside}, "icon": "download",
            "title": format!("Save the rendered PDF as {beside}"),
        }));
    }
    let head = json!({"type": "row", "align": "between", "children": [
        {"type": "row", "children": [
            {"type": "file", "path": d.path, "label": file_name(d.path)},
            status,
        ]},
        {"type": "row", "children": actions},
    ]});
    let mut children = vec![head];
    match d.state {
        "missing" => children.push(json!({
            "type": "callout",
            "tone": "warn",
            "title": "LibreOffice isn't on this host",
            "text": "Pictures of slides need LibreOffice. Install it, or load it in Environment settings (a `module load libreoffice` counts), then render again.",
            "actions": [{"type": "button", "label": "Get LibreOffice", "action": "open-url",
                         "payload": {"url": "https://www.libreoffice.org/download/download-libreoffice/"},
                         "icon": "external"}],
        })),
        "failed" => children.push(json!({
            "type": "callout",
            "tone": "bad",
            "title": "LibreOffice couldn't render this deck",
            "text": d.detail.clone().unwrap_or_else(|| "It stopped without saying why.".into()),
        })),
        _ => {}
    }
    if d.pages == 0 {
        if d.state == "rendering" {
            children
                .push(json!({"type": "progress", "label": "LibreOffice is rendering the deck"}));
        }
        return ui::tree(ui::stack(children));
    }
    let cells: Vec<Value> = (1..=d.pages.min(60))
        .map(|n| {
            let problems = d.per_slide.get(n - 1).copied().unwrap_or(0);
            let caption = match problems {
                0 => format!("{n}"),
                1 => format!("{n} · 1 problem"),
                p => format!("{n} · {p} problems"),
            };
            json!({"type": "stack", "gap": "small", "children": [
                {"type": "image", "src": format!("output:decks/{}/slide-{n:03}.png", d.key),
                 "alt": format!("Slide {n}")},
                {"type": "text", "text": caption, "size": "small",
                 "tone": if problems > 0 { "warn" } else { "neutral" }},
            ]})
        })
        .collect();
    let grid = json!({"type": "grid", "columns": if d.narrow { 1 } else { 2 }, "children": cells});
    let problems = json!({"type": "diagnostics", "key": d.key, "mine": true, "file": d.path,
                          "title": "Problems"});
    children.push(json!({"type": "split", "ratio": 0.62, "children": [grid, problems]}));
    ui::tree(ui::stack(children))
}

pub fn gallery(narrow: bool) -> Value {
    let cards: Vec<Value> = themes::THEMES
        .iter()
        .map(|t| {
            json!({"type": "card", "title": t.name, "children": [
                {"type": "image", "src": format!("output:themes/{}-preview.png", t.id),
                 "alt": format!("{}: sample slides", t.name)},
                {"type": "text", "text": format!("{} · {} · for {}", t.look, t.fonts, t.for_),
                 "size": "small"},
                {"type": "row", "children": [
                    {"type": "button", "label": "Ask agent", "action": "ask-agent", "icon": "bolt",
                     "payload": {"text": format!("Build a deck on the {} theme (deck_themes) about ", t.name)}},
                    {"type": "button", "label": "Save template", "action": "save-to-workspace",
                     "icon": "download", "tone": "neutral",
                     "payload": {"from": format!("output:themes/{}.pptx", t.id),
                                 "to": format!("{}.pptx", t.id)}},
                ]},
            ]})
        })
        .collect();
    ui::tree(ui::stack(vec![
        json!({"type": "grid", "columns": if narrow { 1 } else { 2 }, "children": cards}),
    ]))
}
