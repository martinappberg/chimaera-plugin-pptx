//! A Morph pair an edit breaks. Morph pairs a plain shape with its partner
//! only while its kind and content (its words, its image) stay the same, or
//! by a `!!` name on both (the timing contract's R34, `timing::morph`). An
//! agent that rewords a shape on a Morph copy, or gives it another picture,
//! makes it fade instead of morph: the answer says so at once, with the
//! rename that pairs it again. Nothing is renamed by itself.

use std::collections::HashMap;

use chimaera_plugin_api::serde_json;

use crate::edit::{rels, slide_list, Cx};
use crate::timing::morph::{self, Shapes};

/// Slides looked at, past this one, for the next slide shown (hidden ones
/// in between): beyond it no note, never a long walk.
const AHEAD_MAX: usize = 64;
/// A shape name's characters in the suggested `!!` name.
const NAME_CUT: usize = 60;

/// One Morph the shape paired across before the change.
struct Side {
    /// The other slide's id.
    other: u32,
    /// Its shapes as Morph reads them (the change doesn't touch them).
    shapes: Shapes,
    /// The shape's partner there: its id.
    partner: String,
    /// This slide is the Morph slide (the other one is shown before it).
    this_is_morph: bool,
}

/// What `watch` saw before the change: the Morphs shape `shape` of slide
/// `slide` paired across.
pub(crate) struct Watch {
    slide: u32,
    shape: String,
    name: String,
    sides: Vec<Side>,
}

/// A slide part's XML holds a Morph transition element, or might: a cheap
/// look before the model is asked.
fn may_morph(xml: &str) -> bool {
    xml.contains(":morph")
}

/// A slide part's root says it is hidden (`show="0"`).
fn hidden(xml: &str) -> bool {
    let head = xml.get(..xml.len().min(2048)).unwrap_or("");
    let Some(at) = head.find(":sld ").or_else(|| head.find("<sld ")) else {
        return false;
    };
    let tag = head.get(at..).unwrap_or("");
    let tag = tag.get(..tag.find('>').unwrap_or(tag.len())).unwrap_or("");
    tag.contains("show=\"0\"") || tag.contains("show=\"false\"")
}

/// Before a change of shape `shape`'s words or picture: the Morphs it pairs
/// across now (this slide's Morph, and the next slide shown's Morph from
/// this one). None when no Morph is near, without reading the deck.
pub(crate) fn watch(cx: &mut Cx, slide: u32, shape: u32, name: &str) -> Option<Watch> {
    let list = slide_list(cx.pkg).ok()?;
    let k = list.iter().position(|s| s.id == slide)?;
    let mut near = cx.pkg.text(&list.get(k)?.part).is_ok_and(may_morph);
    if !near {
        for s in list.iter().skip(k + 1).take(AHEAD_MAX) {
            let Ok(x) = cx.pkg.text(&s.part) else {
                break;
            };
            if may_morph(x) {
                near = true;
                break;
            }
            if !hidden(x) {
                break;
            }
        }
    }
    if !near {
        return None;
    }
    let deck = cx.model().ok()?;
    let at = deck.slides.iter().position(|s| s.id == slide)?;
    let this = deck.slides.get(at)?;
    let id = shape.to_string();
    let mine = |m: &Shapes| m.shapes.iter().position(|x| x.id == id);
    let is_morph = |s: &crate::pptx::Slide| {
        s.timeline
            .transition
            .as_ref()
            .is_some_and(|t| t.kind == "morph")
    };
    let mut sides = Vec::new();
    if is_morph(this) {
        if let (Some(prev), Some(i)) = (deck.shown_before(this), mine(&this.morph)) {
            let p = morph::pairs(&prev.morph, &this.morph);
            let partner = p.pairs.iter().find(|(_, b, _)| *b == i).map(|(a, _, _)| *a);
            if let Some(x) = partner.and_then(|a| prev.morph.shapes.get(a)) {
                sides.push(Side {
                    other: prev.id,
                    shapes: prev.morph.clone(),
                    partner: x.id.clone(),
                    this_is_morph: true,
                });
            }
        }
    }
    let next = deck
        .slides
        .iter()
        .skip(at + 1)
        .take(AHEAD_MAX)
        .find(|s| !s.hidden);
    if let Some(next) = next.filter(|n| is_morph(n) && !this.hidden) {
        if let Some(i) = mine(&this.morph) {
            let p = morph::pairs(&this.morph, &next.morph);
            let partner = p.pairs.iter().find(|(a, _, _)| *a == i).map(|(_, b, _)| *b);
            if let Some(x) = partner.and_then(|b| next.morph.shapes.get(b)) {
                sides.push(Side {
                    other: next.id,
                    shapes: next.morph.clone(),
                    partner: x.id.clone(),
                    this_is_morph: false,
                });
            }
        }
    }
    if sides.is_empty() {
        return None;
    }
    Some(Watch {
        slide,
        shape: id,
        name: name.to_string(),
        sides,
    })
}

/// The shape Morph pairs for `s` and what the note says changed: `s`
/// itself, or, for a member of a group, its top-level group (R34: a
/// group's content is its members' kinds and contents, so a member's new
/// words or picture can stop the whole group pairing). `thing`: "words"
/// or "picture"; the note's words come back with the shape's id and name:
/// "its words changed", or "the words of #7 in it changed".
pub(crate) fn whose(
    cx: &Cx,
    slide: u32,
    s: &crate::edit::ShapeAt,
    thing: &str,
) -> Option<(u32, String, String)> {
    let Some(mut g) = s.group else {
        return Some((s.id, s.name.clone(), format!("its {thing} changed")));
    };
    let (at, xml) = cx.slide_xml(slide).ok()?;
    let all = crate::edit::shapes_at(&at.part, &xml).ok()?;
    // Each step goes one group up; the reader nests no deeper.
    for _ in 0..=crate::pptx::GROUP_DEPTH_MAX {
        let up = all.iter().find(|x| x.id == g && x.elem == "grpSp")?;
        match up.group {
            Some(next) => g = next,
            None => {
                return Some((
                    up.id,
                    up.name.clone(),
                    format!("the {thing} of #{} in it changed", s.id),
                ))
            }
        }
    }
    None
}

/// After the change: a note for each Morph the shape paired across before
/// and no longer does. `what`: the words `whose` gave ("its words changed").
pub(crate) fn notes(cx: &Cx, w: Option<Watch>, what: &str) -> Vec<String> {
    let Some(w) = w else {
        return Vec::new();
    };
    let Ok((at, xml)) = cx.slide_xml(w.slide) else {
        return Vec::new();
    };
    let map: HashMap<String, String> = rels(cx.pkg, &at.part)
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.id, r.target))
        .collect();
    let now = Shapes::of_text(&xml, &map);
    let Some(i) = now.shapes.iter().position(|x| x.id == w.shape) else {
        return Vec::new();
    };
    let base: String = w
        .name
        .trim_start_matches("!!")
        .chars()
        .take(NAME_CUT)
        .collect();
    let base = if base.trim().is_empty() {
        format!("Shape {}", w.shape)
    } else {
        base
    };
    let to = serde_json::to_string(&format!("!!{base}")).unwrap_or_default();
    let mut out = Vec::new();
    for s in &w.sides {
        let still = if s.this_is_morph {
            morph::pairs(&s.shapes, &now)
                .pairs
                .iter()
                .any(|(_, b, _)| *b == i)
        } else {
            morph::pairs(&now, &s.shapes)
                .pairs
                .iter()
                .any(|(a, _, _)| *a == i)
        };
        if still {
            continue;
        }
        let mut n = format!(
            "across the Morph with slide {}, #{} no longer pairs ({what}): it fades. To morph it, give it and its partner the same !! name: {{\"op\": \"rename\", \"shape\": \"{}/{}\", \"to\": {to}}} on both slides",
            s.other, w.shape, w.slide, w.shape
        );
        if s.partner != w.shape {
            n.push_str(&format!(
                " (its partner is slide {} #{})",
                s.other, s.partner
            ));
        }
        out.push(n);
    }
    out
}
