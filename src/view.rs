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
    /// Contact sheets rendered (12 slides each).
    pub sheets: usize,
    /// What the picture shows: `all` (the sheets) or a slide number.
    pub pick: String,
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
    let head_left = json!({"type": "row", "children": [
        {"type": "link", "text": file_name(d.path), "file": d.path},
        status,
    ]});
    let mut children: Vec<Value> = Vec::new();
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
    let actions_row = json!({"type": "row", "children": actions});
    if d.pages == 0 {
        children.insert(
            0,
            json!({"type": "row", "align": "between", "children": [head_left, actions_row]}),
        );
        if d.state == "rendering" {
            children
                .push(json!({"type": "progress", "label": "LibreOffice is rendering the deck"}));
        }
        return ui::tree(ui::stack(children));
    }
    // One picture at a time: every slide numbered on a sheet, or one slide.
    let mut options =
        vec![json!({"value": "all", "label": "All", "title": "Every slide, numbered"})];
    options.extend((1..=d.pages).map(|n| {
        let problems = d.per_slide.get(n - 1).copied().unwrap_or(0);
        json!({
            "value": n.to_string(),
            "label": n.to_string(),
            "title": match problems {
                0 => format!("Slide {n}"),
                1 => format!("Slide {n} · 1 problem"),
                p => format!("Slide {n} · {p} problems"),
            },
        })
    }));
    let pick = if d.pick != "all"
        && d.pick
            .parse::<usize>()
            .is_ok_and(|n| n >= 1 && n <= d.pages)
    {
        d.pick.clone()
    } else {
        "all".to_string()
    };
    let switch = if d.pages <= 16 {
        json!({"type": "segmented", "name": "pick", "options": options, "value": pick,
               "action": "pick", "payload": {"file": d.path}, "label": "Show slide"})
    } else {
        json!({"type": "select", "name": "pick", "options": options, "value": pick,
               "action": "pick", "payload": {"file": d.path}, "label": "Show slide"})
    };
    children.insert(
        0,
        json!({"type": "row", "align": "between", "children": [
            {"type": "row", "children": [head_left, switch]},
            actions_row,
        ]}),
    );
    let mut pictures = Vec::new();
    if pick == "all" {
        for s in 1..=d.sheets.max(1) {
            pictures.push(json!({"type": "image",
                "src": format!("output:decks/{}/sheet-{s}.png", d.key),
                "alt": format!("Slides {}–{}", (s - 1) * 12 + 1, (s * 12).min(d.pages))}));
        }
    } else {
        pictures.push(json!({"type": "image",
            "src": format!("output:decks/{}/slide-{:03}.png", d.key, pick.parse::<usize>().unwrap_or(1)),
            "alt": format!("Slide {pick}")}));
    }
    let picture = json!({"type": "stack", "gap": "small", "children": pictures});
    let problems = json!({"type": "diagnostics", "key": d.key, "mine": true, "file": d.path,
                          "title": "Problems"});
    children.push(json!({"type": "split", "ratio": 0.66, "children": [picture, problems]}));
    let mut tree = ui::tree(ui::stack(children));
    // The pictures take the tab's height, as a file view's viewer does.
    tree["fill"] = json!(true);
    tree
}

/// The themes, one at a time: a switch, its sample slides large, and what
/// it is for beside them.
pub fn gallery(pick: &str) -> Value {
    let t = themes::find(pick).unwrap_or(&themes::THEMES[0]);
    let options: Vec<Value> = themes::THEMES
        .iter()
        .map(|t| json!({"value": t.id, "label": t.name}))
        .collect();
    let head = json!({"type": "row", "children": [
        {"type": "segmented", "name": "theme", "label": "Theme", "options": options,
         "value": t.id, "action": "theme"},
    ]});
    let preview = json!({"type": "stack", "children": [
        {"type": "image", "src": format!("output:themes/{}-preview.png", t.id),
         "alt": format!("{}: sample slides", t.name)},
    ]});
    let about = json!({"type": "stack", "children": [
        {"type": "heading", "text": t.name, "level": 2},
        {"type": "text", "text": format!("{}.", t.look)},
        {"type": "keyvalue", "items": [
            {"key": "Fonts", "value": t.fonts},
            {"key": "For", "value": t.for_},
            {"key": "Layouts", "value": "Title · Section · Title and Content · Two Content · Comparison · Title Only · Figure · Figure and Text · Two Figures · References · Closing"},
        ]},
        {"type": "row", "children": [
            {"type": "button", "label": "Ask agent", "action": "ask-agent", "icon": "bolt", "tone": "accent",
             "payload": {"text": format!("Build a deck on the {} theme about ", t.name)}},
            {"type": "button", "label": "Save template", "action": "save-to-workspace", "icon": "download",
             "payload": {"from": format!("output:themes/{}.pptx", t.id), "to": format!("{}.pptx", t.id)}},
        ]},
        {"type": "text", "text": "Something else? Describe the look, or give an agent your own template."},
        {"type": "row", "children": [
            {"type": "button", "label": "Describe a theme", "action": "ask-agent", "icon": "bolt",
             "payload": {"text": "Make a deck theme that looks like this: "}},
        ]},
    ]});
    let mut tree = ui::tree(ui::stack(vec![
        head,
        json!({"type": "split", "ratio": 0.7, "children": [preview, about]}),
    ]));
    tree["fill"] = json!(true);
    tree
}
