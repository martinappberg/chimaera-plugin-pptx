//! Icons: searching the installed icon packs (`deck_icons`) and placing
//! one on a slide (`deck_edit`'s `add_icon`).
//!
//! A pack is a data pack of this plugin's `icons` tool (plugin API 0.6):
//! a version- and sha256-pinned download the person installs from the
//! extension's card, which the plugin can only read, one bounded file at a
//! time. The plugin never downloads anything, so with no pack installed
//! the answer says which packs there are and who installs them. A pack is
//! untrusted bytes: `deck_icons::pack` caps and checks everything it
//! parses, and an icon's SVG goes through the converter's own limits.
//!
//! An icon goes on as native shapes when the rule allows (`svgshapes`),
//! taking a theme colour where it draws in `currentColor` or in one colour;
//! otherwise as the SVG picture with a PNG drawn here beside it. Its credit
//! line is written into the slide's notes when the licence requires credit,
//! and into its alt text always, where `deck_read` finds it again.

use chimaera_plugin_api::serde_json::Value;
use deck_icons::{Cell, Credit, Pack, PackSource, Prepared, Synonyms};
use deck_svgshape::Tint;

use crate::edit::{self, Bytes, Cx, Done, Fail, Made, Splice};
use crate::picture;
use crate::pptx::Rect;
use crate::svgshapes;
use crate::timing::label;

/// The data tool's id in `plugin.toml`.
pub const TOOL: &str = "icons";
/// Hits shown when `limit` is left out, and at most.
pub const LIMIT: usize = 12;
pub const LIMIT_MAX: usize = 24;
/// The fallback PNG beside an icon kept as a picture, pixels a side.
const FALLBACK_PX: u32 = 1024;
/// What an icon's alt text starts with, so a reader knows it again.
pub const ALT_MARK: &str = "Icon ";

/// The packs there are, in the order an answer names them, each with a
/// phrase for what it holds.
pub const SETS: &[(&str, &str)] = &[
    ("lucide", "general line icons"),
    ("tabler", "general icons, outline and filled"),
    ("phosphor", "general icons in six weights"),
    ("material-symbols", "Google's interface symbols"),
    ("healthicons", "health and medicine"),
    (
        "bioicons",
        "science drawings in colour: cells, animals, lab equipment",
    ),
    (
        "reactome",
        "molecular biology drawings: proteins, organelles, pathways",
    ),
];

/// One pack as the host reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct PackInfo {
    pub id: String,
    pub name: String,
    /// Installed at the version the manifest declares, so readable.
    pub ready: bool,
    /// Installed at another version: the person updates it on the card.
    pub stale: bool,
    /// The download's size in bytes.
    pub size: u64,
}

/// Where packs are read: the host, or a test's folder.
pub trait Packs {
    /// `tool-state` for the data tool (`{"packs": [...]}`), or null.
    fn state(&self) -> Value;
    /// A file of an installed pack, whole, at most `max` bytes.
    fn read(&self, pack: &str, path: &str, max: usize) -> Result<Vec<u8>, String>;
}

/// The packs of a `tool-state` answer.
pub fn infos(state: &Value) -> Vec<PackInfo> {
    let mut out: Vec<PackInfo> = state["packs"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let id = p["pack"].as_str()?.to_string();
                    let installed = p["installed"].is_object();
                    let current = p["current"].as_bool() == Some(true);
                    Some(PackInfo {
                        name: p["name"].as_str().unwrap_or(&id).to_string(),
                        ready: installed && current,
                        stale: installed && !current,
                        size: p["download"]["size"].as_u64().unwrap_or(0),
                        id,
                    })
                })
                .take(32)
                .collect()
        })
        .unwrap_or_default();
    let place = |id: &str| {
        SETS.iter()
            .position(|(s, _)| *s == id)
            .unwrap_or(SETS.len())
    };
    out.sort_by_key(|p| place(&p.id));
    out
}

fn mb(bytes: u64) -> String {
    let m = bytes as f64 / 1_000_000.0;
    if m < 9.5 {
        format!("{m:.1} MB")
    } else {
        format!("{m:.0} MB")
    }
}

fn about(id: &str) -> &'static str {
    SETS.iter()
        .find(|(s, _)| *s == id)
        .map_or("icons", |(_, a)| a)
}

/// What to tell an agent about packs that are not installed.
pub fn not_installed(all: &[PackInfo]) -> Option<String> {
    let missing: Vec<String> = all
        .iter()
        .filter(|p| !p.ready)
        .map(|p| {
            format!(
                "{} ({}, {}{})",
                p.name,
                about(&p.id),
                mb(p.size),
                if p.stale {
                    ", installed in an older version: needs its update"
                } else {
                    ""
                }
            )
        })
        .collect();
    if missing.is_empty() {
        return None;
    }
    Some(format!(
        "Not installed: {}. A pack is installed by the person, from the PowerPoint extension's card in Plugins (Icon packs: Install); this extension cannot download one itself.",
        missing.join("; ")
    ))
}

struct One<'a> {
    packs: &'a dyn Packs,
    pack: &'a str,
}

impl PackSource for One<'_> {
    fn read(&self, path: &str, max: usize) -> Result<Vec<u8>, String> {
        self.packs.read(self.pack, path, max)
    }
}

fn load(packs: &dyn Packs, pack: &str) -> Result<Pack, String> {
    deck_icons::load(&One { packs, pack })
        .map_err(|e| format!("the {pack} pack does not read ({e})"))
}

/// An icon by its reference, `set/id` (as `deck_icons` lists it).
pub fn icon_ref(s: &str) -> Option<(&str, &str)> {
    let (set, id) = s.trim().split_once('/')?;
    (deck_icons::pack::is_icon_id(set) && deck_icons::pack::is_icon_id(id)).then_some((set, id))
}

/// One icon read from its pack.
#[derive(Debug, Clone)]
pub struct IconFile {
    pub set: String,
    pub id: String,
    /// The icon's and the set's names for people.
    pub name: String,
    pub set_name: String,
    /// The style read, for a set with styles.
    pub style: Option<String>,
    pub svg: String,
    pub credit: Credit,
}

/// Read one icon, or say in a sentence why not.
pub fn icon_file(
    packs: &dyn Packs,
    set: &str,
    id: &str,
    style: Option<&str>,
) -> Result<IconFile, String> {
    let all = infos(&packs.state());
    let Some(info) = all.iter().find(|p| p.id == set) else {
        let known: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        return Err(format!(
            "there is no icon pack {}: the packs are {}",
            label(set),
            if known.is_empty() {
                "none (this Chimaera has no icon packs)".to_string()
            } else {
                known.join(", ")
            }
        ));
    };
    if !info.ready {
        return Err(format!(
            "the {} icon pack is not installed{}: ask the person to install it from the PowerPoint extension's card in Plugins (this extension cannot download it), then call again",
            info.name,
            if info.stale { " in the version this extension reads" } else { "" }
        ));
    }
    let pack = load(packs, set)?;
    let Some(entry) = pack.index.find(id) else {
        return Err(format!(
            "{} has no icon {}: search with deck_icons {{\"query\": \"…\", \"set\": \"{set}\"}}",
            info.name,
            label(id)
        ));
    };
    let styles = pack.index.styles_of(entry);
    if let Some(want) = style {
        if !styles.contains(&want) {
            return Err(format!(
                "{set}/{id} has no style {}: {}",
                label(want),
                if styles.is_empty() {
                    "this set has one style".to_string()
                } else {
                    format!("its styles are {}", styles.join(", "))
                }
            ));
        }
    }
    let style = style
        .map(str::to_string)
        .or_else(|| styles.first().map(|s| s.to_string()));
    let svg = deck_icons::read_svg(
        &One { packs, pack: set },
        &pack.index,
        entry,
        style.as_deref(),
    )
    .map_err(|e| format!("{set}/{id} could not be read from its pack ({e})"))?;
    Ok(IconFile {
        set: set.to_string(),
        id: id.to_string(),
        name: entry.display_name(),
        set_name: pack.meta.name.clone(),
        style,
        svg,
        credit: deck_icons::credit(&pack.meta, &pack.index, entry),
    })
}

/// `deck_icons`' answer: the text, and the contact sheet's PNG.
pub struct Found {
    pub text: String,
    pub sheet: Option<Vec<u8>>,
    pub error: bool,
}

fn fail(text: String) -> Found {
    Found {
        text,
        sheet: None,
        error: true,
    }
}

/// `deck_icons {query, set?, limit?}`: search the installed packs' indexes
/// and answer with the hits, numbered as on the contact sheet. The sheet's
/// picture is referenced by the caller (`{sheet}` in the text).
pub fn find(packs: &dyn Packs, args: &Value) -> Found {
    let all = infos(&packs.state());
    if all.is_empty() {
        return fail("This Chimaera has no icon packs for the PowerPoint extension (it needs plugin API 0.6). Draw the icon yourself as an SVG file and place it with deck_edit add_picture {as: \"shapes\"}.".into());
    }
    let query = args["query"].as_str().unwrap_or("").trim();
    let ready: Vec<&PackInfo> = all.iter().filter(|p| p.ready).collect();
    if ready.is_empty() {
        return Found {
            text: format!(
                "No icon pack is installed yet, so there is nothing to search. {} Until then, draw the icon yourself as an SVG file and place it with deck_edit add_picture {{as: \"shapes\"}}.",
                not_installed(&all).unwrap_or_default()
            ),
            sheet: None,
            error: false,
        };
    }
    if query.is_empty() {
        let have: Vec<String> = ready
            .iter()
            .map(|p| format!("{} ({})", p.name, about(&p.id)))
            .collect();
        return Found {
            text: format!(
                "Give `query`: what the icon shows, in a word or two (\"dna\", \"arrow right\", \"mouse\"). Installed: {}. {}",
                have.join("; "),
                not_installed(&all).unwrap_or_default()
            ),
            sheet: None,
            error: false,
        };
    }
    let want_set = args["set"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(s) = want_set {
        match all.iter().find(|p| p.id == s) {
            None => {
                return fail(format!(
                    "there is no icon pack {}: `set` is one of {}",
                    label(s),
                    all.iter()
                        .map(|p| p.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }
            Some(p) if !p.ready => {
                return Found {
                    text: format!(
                        "The {} icon pack is not installed. {}",
                        p.name,
                        not_installed(&all).unwrap_or_default()
                    ),
                    sheet: None,
                    error: false,
                }
            }
            Some(_) => {}
        }
    }
    let limit = args["limit"]
        .as_u64()
        .map_or(LIMIT, |v| (v as usize).clamp(1, LIMIT_MAX));
    let synonyms = match Synonyms::shared() {
        Ok(s) => s,
        Err(e) => return fail(format!("the synonym table does not read ({e})")),
    };
    // Each pack's index is read and prepared for this call: a few hundred
    // milliseconds for all seven, and nothing is held between calls.
    let mut loaded: Vec<(&PackInfo, Pack)> = Vec::new();
    let mut unread: Vec<String> = Vec::new();
    for p in ready.iter().filter(|p| want_set.is_none_or(|s| s == p.id)) {
        match load(packs, &p.id) {
            Ok(pack) => loaded.push((p, pack)),
            Err(e) => unread.push(e),
        }
    }
    if loaded.is_empty() {
        return fail(format!(
            "no installed pack could be read: {}",
            unread.join("; ")
        ));
    }
    let metas: Vec<deck_icons::PackMeta> = loaded.iter().map(|(_, p)| p.meta.clone()).collect();
    let prepared: Vec<Prepared> = loaded
        .into_iter()
        .map(|(_, p)| Prepared::new(p.index, &synonyms))
        .collect();
    let refs: Vec<&Prepared> = prepared.iter().collect();
    let hits = deck_icons::search_all(&refs, query, limit, None);
    let searched: Vec<&str> = metas.iter().map(|m| m.name.as_str()).collect();
    let tail = not_installed(&all)
        .map(|t| format!("\n{t}"))
        .unwrap_or_default();
    if hits.is_empty() {
        return Found {
            text: format!(
                "No icon for {} in {}. Try another word for what it shows (one or two words; a thing, not a sentence).{tail}",
                label(query),
                searched.join(", ")
            ),
            sheet: None,
            error: false,
        };
    }
    let mut lines = Vec::new();
    let mut cells = Vec::new();
    for (n, h) in hits.iter().enumerate() {
        let index = prepared[h.pack].index();
        let meta = &metas[h.pack];
        let Some(entry) = index.icons.get(h.entry) else {
            continue;
        };
        let credit = deck_icons::credit(meta, index, entry);
        let mut l = format!("{}. {}/{} {}", n + 1, h.set, h.id, label(&h.name));
        if !h.missed.is_empty() {
            l.push_str(&format!(" (without {})", h.missed.join(", ")));
        }
        l.push_str(&format!(" · {} · {}", meta.name, credit.licence_spdx));
        if h.styles.len() > 1 {
            l.push_str(&format!(" · styles: {}", h.styles.join(", ")));
        }
        l.push_str(if credit.required {
            " · credit required: "
        } else {
            " · credit not required: "
        });
        l.push_str(&credit.line);
        lines.push(l);
        let svg = deck_icons::read_svg(
            &One {
                packs,
                pack: &h.set,
            },
            index,
            entry,
            h.styles.first().map(String::as_str),
        )
        .unwrap_or_default();
        cells.push(Cell {
            number: (n + 1) as u32,
            svg,
        });
    }
    let sheet = deck_icons::contact_sheet(&cells).ok();
    let mut text = format!(
        "Icons for {} in {} ({}), numbered as in the picture:\n{{sheet}}{}\n\nPlace one with deck_edit: {{\"op\": \"add_icon\", \"slide\": 257, \"icon\": \"{}/{}\", \"box\": {{\"x\": 1, \"y\": 1.5, \"w\": 1.2, \"h\": 1.2}}}}. `color` is a theme colour (default tx1, the theme's text colour) or #RRGGBB for an icon drawn in one colour; `style` picks one of an icon's styles. A required credit line is written into the slide's notes for you.",
        label(query),
        searched.join(", "),
        if hits.len() == 1 { "1 found".to_string() } else { format!("the best {}", hits.len()) },
        lines.join("\n"),
        hits[0].set,
        hits[0].id,
    );
    if !unread.is_empty() {
        text.push_str(&format!("\nNot searched: {}.", unread.join("; ")));
    }
    text.push_str(&tail);
    Found {
        text,
        sheet,
        error: false,
    }
}

// ---- add_icon ----

/// The icon as a PNG in its own proportions (the picture's box has them
/// too, so the fallback is not stretched).
fn png_of(svg: &str, ink: Option<&Tint>) -> Result<Vec<u8>, String> {
    let px = deck_svgshape::raster::picture(svg, FALLBACK_PX, ink)?;
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, px.w, px.h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&px.rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

/// The alt text an icon carries: what it is and where it is from, so the
/// credit stays with the shape and `deck_read` can show it.
pub fn alt_text(f: &IconFile) -> String {
    format!(
        "{ALT_MARK}{}/{}: {}. {}",
        f.set,
        f.id,
        f.name,
        f.credit.line.trim_end_matches('.')
    )
}

/// The icon reference in an alt text this module wrote (`lucide/dna`).
pub fn alt_icon(alt: &str) -> Option<&str> {
    let rest = alt.strip_prefix(ALT_MARK)?;
    let (r, _) = rest.split_once(':')?;
    icon_ref(r).map(|_| r)
}

/// The SVG as a picture: the SVG part and a PNG drawn here beside it.
fn as_picture(
    cx: &mut Cx,
    part: &str,
    f: &IconFile,
    frame: Rect,
    name: &str,
    tint: Option<&Tint>,
) -> Result<(u32, Rect), Fail> {
    let (w, h) = deck_svgshape::size_of(&f.svg)
        .ok_or_else(|| Fail::Bad(format!("{}/{} does not read as an SVG", f.set, f.id)))?;
    let png = png_of(&f.svg, tint)
        .map_err(|e| Fail::Bad(format!("{}/{} could not be drawn ({e})", f.set, f.id)))?;
    let xml = cx.pkg.text(part).map_err(Fail::Bad)?.to_string();
    let id = edit::free_shape_id(part, &xml).map_err(Fail::Bad)?;
    let x = {
        let doc = edit::parse(part, &xml).map_err(Fail::Bad)?;
        let tree = edit::sp_tree(&doc)
            .ok_or_else(|| Fail::Bad(format!("{} has no shape tree", edit::q(part))))?;
        picture::Pfx::at(tree)
    };
    let png_part = picture::free_media(cx.pkg, "png");
    cx.pkg.add(&png_part, Bytes::Mem(png)).map_err(Fail::Bad)?;
    edit::ensure_default(cx.pkg, "png", "image/png").map_err(Fail::Bad)?;
    let svg_part = picture::free_media(cx.pkg, "svg");
    cx.pkg
        .add(&svg_part, Bytes::Mem(f.svg.clone().into_bytes()))
        .map_err(Fail::Bad)?;
    edit::ensure_default(cx.pkg, "svg", "image/svg+xml").map_err(Fail::Bad)?;
    let rid = picture::image_rel(cx.pkg, part, &png_part)?;
    let svg_rid = picture::image_rel(cx.pkg, part, &svg_part)?;
    let placed = picture::contain(w / h, frame);
    let (p, a) = (&x.p, &x.a);
    let el = format!(
        "<{p}pic{decl}><{p}nvPicPr><{p}cNvPr id=\"{id}\" name=\"{}\"/><{p}cNvPicPr><{a}picLocks noChangeAspect=\"1\"/></{p}cNvPicPr><{p}nvPr/></{p}nvPicPr>{}<{p}spPr>{}<{a}prstGeom prst=\"rect\"><{a}avLst/></{a}prstGeom></{p}spPr></{p}pic>",
        edit::esc_attr(name),
        picture::blip_fill(&x, &rid, Some(&svg_rid), picture::Crop::default()),
        picture::xfrm(a, placed),
        decl = x.decl
    );
    let end = picture::tree_end(part, &xml)?;
    let new_xml = edit::splice(&xml, vec![Splice::insert(end, el)]).map_err(Fail::Bad)?;
    cx.pkg.set(part, new_xml.into_bytes()).map_err(Fail::Bad)?;
    Ok((id, placed))
}

/// The credit line added to the slide's notes as a paragraph of its own,
/// unless they hold it already. The notes a person wrote are not rewritten.
fn credit_notes(cx: &mut Cx, slide: u32, line: &str) -> Result<bool, Fail> {
    edit::slides::append_notes_line(cx, slide, line)
}

/// `add_icon {slide, icon, box, color?, style?, name?}`.
pub fn add_icon(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let slide = cx.slide_arg(a, "slide")?;
    let frame = edit::box_arg(a, "box")?;
    let want = a["icon"].as_str().unwrap_or("");
    let Some((set, id)) = icon_ref(want) else {
        return Err(Fail::Bad(
            "give `icon`: a set and an icon id as deck_icons lists them, like \"lucide/dna\" (search first: deck_icons {\"query\": \"dna\"})".into(),
        ));
    };
    let style = match &a["style"] {
        Value::Null => None,
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => {
            return Err(Fail::Bad(
                "`style` is one of the icon's styles, as deck_icons lists them".into(),
            ))
        }
    };
    let name = match &a["name"] {
        Value::Null => None,
        Value::String(s) if !s.trim().is_empty() && s.len() <= 255 => Some(s.trim().to_string()),
        _ => return Err(Fail::Bad("`name` is the shape's name, a short text".into())),
    };
    // An icon follows the deck: the theme's text colour unless asked.
    let tint = svgshapes::tint_arg(a)?.unwrap_or_else(|| Tint::Scheme("tx1".into()));
    let (at, _) = cx.slide_xml(slide)?;
    let f = cx
        .files
        .icon(set, id, style.as_deref())
        .map_err(Fail::Bad)?;
    let name = name.unwrap_or_else(|| f.name.clone());
    let mut notes = Vec::new();
    let (shape, placed, how) =
        match svgshapes::place(cx, &at.part, &f.svg, frame, Some(&name), Some(&tint), false)? {
            Ok(p) => {
                if p.tinted.is_none() && !a["color"].is_null() {
                    notes.push("`color` was not used: this icon has colours of its own".into());
                }
                let n = p.choice.objects;
                (
                    p.id,
                    p.placed,
                    format!("as {n} native shape{}", if n == 1 { "" } else { "s" }),
                )
            }
            Err(choice) => {
                let (id, placed) = as_picture(cx, &at.part, &f, frame, &name, Some(&tint))?;
                notes.push(format!(
                    "kept as a picture, not shapes: {}",
                    svgshapes::why(&choice)
                ));
                if !a["color"].is_null() {
                    // PowerPoint draws an SVG picture in the file's own
                    // colours (`currentColor` as black), whatever is asked.
                    notes
                        .push("`color` was not used: a picture keeps the SVG's own colours".into());
                }
                (id, placed, "as an SVG picture".to_string())
            }
        };
    picture::set_descr(cx, &at.part, shape, &alt_text(&f))?;
    if f.credit.required {
        if credit_notes(cx, slide, &f.credit.line)? {
            notes.push(format!(
                "credit ({} requires it) added to the slide's notes: {}",
                f.credit.licence_spdx, f.credit.line
            ));
        } else {
            notes.push("its credit line is already in the slide's notes".into());
        }
    } else {
        notes.push(format!(
            "{}: no credit required; its line, if you credit anyway: {}",
            f.credit.licence_spdx, f.credit.line
        ));
    }
    Ok(Done {
        line: format!(
            "slide {slide} #{shape} {}: icon {}/{} ({}) added {how} at {}",
            label(&name),
            f.set,
            f.id,
            f.set_name,
            picture::box_text(placed),
        ),
        made: Some(Made::Shape { slide, id: shape }),
        notes,
        ..Done::default()
    })
}

#[cfg(test)]
mod tests;
