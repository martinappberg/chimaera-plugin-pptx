//! A Morph pair an edit breaks. Morph pairs a plain shape with its partner
//! only while its kind and content (its words, its image) stay the same, or
//! by a `!!` name on both (the timing contract's R34, `timing::morph`). An
//! agent that rewords a shape on a Morph copy, or gives it another picture,
//! makes it fade instead of morph: the answer says so at once, with the
//! rename that pairs it again. Nothing is renamed by itself.
//!
//! Only the slides a Morph compares are read (`pptx::morph_look`), never
//! the deck; and a slide's pairs are worked out once before its first
//! change and once after each change (`MorphSeen`, kept in `Cx`), so 64
//! edits of a Morph copy cost 65 pairings, not 128 and 64 deck reads.

use std::sync::Arc;

use chimaera_plugin_api::serde_json;

use crate::edit::Cx;
use crate::pptx::{self, MorphLook, SLIDES_MAX};
use crate::timing::morph::{self, Shapes};

/// Slides looked at, past this one and before it, for the next and the
/// previous slide shown (hidden ones in between): beyond it no note, never
/// a long walk.
const AHEAD_MAX: usize = 64;
/// A shape name's characters in the suggested `!!` name.
const NAME_CUT: usize = 60;

/// One Morph next to a slide, and its pairs.
struct Across {
    /// The other slide's id.
    other: u32,
    /// Its shapes as Morph reads them (a change of this slide doesn't
    /// touch them).
    shapes: Arc<Shapes>,
    /// This slide is the Morph slide (the other one is shown before it).
    this_is_morph: bool,
    /// (this slide's shape, the other's), indices into the two `Shapes`.
    pairs: Vec<(usize, usize)>,
}

/// A slide's Morphs and their pairs at one state of the package (`Cx::at`):
/// what the next change of that slide compares with, without pairing again.
pub(crate) struct MorphSeen {
    at: (u64, u64),
    slide: u32,
    hidden: bool,
    morph: bool,
    /// This slide's shapes as Morph reads them.
    shapes: Shapes,
    across: Vec<Across>,
}

/// One Morph the shape paired across before the change.
struct Side {
    /// The other slide's id.
    other: u32,
    /// The shape's partner there: its id.
    partner: String,
    /// This slide is the Morph slide (the other one is shown before it).
    this_is_morph: bool,
}

/// What `watch` saw before the change: the Morphs shape `shape` of slide
/// `slide` paired across, and the slide's pairs for `notes` to update.
pub(crate) struct Watch {
    slide: u32,
    shape: String,
    name: String,
    sides: Vec<Side>,
    seen: MorphSeen,
}

/// A slide part's XML holds a Morph transition element, or might: a cheap
/// look before anything is parsed.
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

/// `pairs(prev, cur)` as (this slide's index, the other's).
fn paired(this: &Shapes, other: &Shapes, this_is_morph: bool) -> Vec<(usize, usize)> {
    if this_is_morph {
        morph::pairs(other, this)
            .pairs
            .iter()
            .map(|(a, b, _)| (*b, *a))
            .collect()
    } else {
        morph::pairs(this, other)
            .pairs
            .iter()
            .map(|(a, b, _)| (*a, *b))
            .collect()
    }
}

/// The Morphs slide `k` of `list` is part of, as the reader's deck has
/// them: its own Morph from the slide shown before it, and the next slide
/// shown's Morph from it. Reads those slides alone.
fn seen_now(cx: &Cx, list: &[(u32, String)], k: usize) -> Option<MorphSeen> {
    let (slide, part) = list.get(k)?;
    let this = pptx::morph_look(cx.pkg, part)?;
    let mut across = Vec::new();
    let side = |other: u32, look: MorphLook, this_is_morph: bool| Across {
        other,
        pairs: paired(&this.shapes, &look.shapes, this_is_morph),
        shapes: Arc::new(look.shapes),
        this_is_morph,
    };
    if this.morph {
        for j in (k.saturating_sub(AHEAD_MAX)..k).rev() {
            let (id, p) = list.get(j)?;
            let look = pptx::morph_look(cx.pkg, p)?;
            if !look.hidden {
                across.push(side(*id, look, true));
                break;
            }
        }
    }
    if !this.hidden {
        for (id, p) in list.iter().take(SLIDES_MAX).skip(k + 1).take(AHEAD_MAX) {
            let look = pptx::morph_look(cx.pkg, p)?;
            if look.hidden {
                continue;
            }
            if look.morph {
                across.push(side(*id, look, false));
            }
            break;
        }
    }
    Some(MorphSeen {
        at: cx.at(),
        slide: *slide,
        hidden: this.hidden,
        morph: this.morph,
        shapes: this.shapes,
        across,
    })
}

/// Before a change of shape `shape`'s words or picture: the Morphs it pairs
/// across now (this slide's Morph, and the next slide shown's Morph from
/// this one). None when no Morph is near, without reading a slide; the
/// slide's pairs are those `notes` left after the last change when nothing
/// changed since.
pub(crate) fn watch(cx: &mut Cx, slide: u32, shape: u32, name: &str) -> Option<Watch> {
    let list = pptx::slide_parts(cx.pkg).ok()?;
    let k = list.iter().position(|(id, _)| *id == slide)?;
    if k >= SLIDES_MAX {
        return None;
    }
    let mut near = cx.pkg.text(&list.get(k)?.1).is_ok_and(may_morph);
    if !near {
        for (_, p) in list.iter().skip(k + 1).take(AHEAD_MAX) {
            let Ok(x) = cx.pkg.text(p) else {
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
    let at = cx.at();
    let seen = match cx.morph_seen.take() {
        Some(m) if m.at == at && m.slide == slide => m,
        _ => {
            let m = seen_now(cx, &list, k)?;
            #[cfg(test)]
            {
                cx.pairings += m.across.len();
            }
            m
        }
    };
    if seen.across.is_empty() {
        return None;
    }
    let id = shape.to_string();
    let mut sides = Vec::new();
    if let Some(i) = seen.shapes.shapes.iter().position(|x| x.id == id) {
        for a in &seen.across {
            let partner = a.pairs.iter().find(|(x, _)| *x == i).map(|(_, y)| *y);
            if let Some(x) = partner.and_then(|y| a.shapes.shapes.get(y)) {
                sides.push(Side {
                    other: a.other,
                    partner: x.id.clone(),
                    this_is_morph: a.this_is_morph,
                });
            }
        }
    }
    Some(Watch {
        slide,
        shape: id,
        name: name.to_string(),
        sides,
        seen,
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
/// The slide's pairs as they are now stay in `cx` for its next change.
pub(crate) fn notes(cx: &mut Cx, w: Option<Watch>, what: &str) -> Vec<String> {
    let Some(w) = w else {
        return Vec::new();
    };
    let Ok((at, _)) = cx.slide_xml(w.slide) else {
        return Vec::new();
    };
    let Some(now) = pptx::morph_look(cx.pkg, &at.part) else {
        return Vec::new();
    };
    let Watch {
        slide,
        shape,
        name,
        sides,
        seen,
    } = w;
    let across: Vec<Across> = seen
        .across
        .into_iter()
        .map(|a| Across {
            pairs: paired(&now.shapes, &a.shapes, a.this_is_morph),
            ..a
        })
        .collect();
    #[cfg(test)]
    {
        cx.pairings += across.len();
    }
    let i = now.shapes.shapes.iter().position(|x| x.id == shape);
    let mut out = Vec::new();
    if let Some(i) = i {
        let base: String = name
            .trim_start_matches("!!")
            .chars()
            .take(NAME_CUT)
            .collect();
        let base = if base.trim().is_empty() {
            format!("Shape {shape}")
        } else {
            base
        };
        let to = serde_json::to_string(&format!("!!{base}")).unwrap_or_default();
        for s in &sides {
            let still = across
                .iter()
                .filter(|a| a.other == s.other && a.this_is_morph == s.this_is_morph)
                .any(|a| a.pairs.iter().any(|(x, _)| *x == i));
            if still {
                continue;
            }
            let mut n = format!(
                "across the Morph with slide {}, #{shape} no longer pairs ({what}): it fades. To morph it, give it and its partner the same !! name: {{\"op\": \"rename\", \"shape\": \"{slide}/{shape}\", \"to\": {to}}} on both slides",
                s.other
            );
            if s.partner != shape {
                n.push_str(&format!(
                    " (its partner is slide {} #{})",
                    s.other, s.partner
                ));
            }
            out.push(n);
        }
    }
    // The change kept the slide's place in its Morphs (words and pictures
    // don't hide a slide or change its transition): its pairs now are
    // what its next change compares with.
    if now.hidden == seen.hidden && now.morph == seen.morph {
        cx.morph_seen = Some(MorphSeen {
            at: cx.at(),
            slide,
            hidden: now.hidden,
            morph: now.morph,
            shapes: now.shapes,
            across,
        });
    }
    out
}
