//! `render_slides builds`: which states an answer shows at full size and
//! which go on a contact sheet (at most `PICTURES` pictures an answer), the
//! words around them, and the problems that exist at only some builds.
//! Pure: the plugin draws, this decides.

use std::collections::BTreeMap;

use crate::checks::{self, Finding, Measured, Page};
use crate::frames;
use crate::pptx::{Deck, Slide};
use crate::timing::State;

/// Pictures in one answer (the host takes 8; one stays spare).
pub const PICTURES: usize = 7;
/// Slides one call shows the builds of.
pub const SLIDES_MAX: usize = 3;
/// States one slide puts on a contact sheet.
pub const SHEET_STATES_MAX: usize = 40;

/// `"3-6"` / `"4"` → an inclusive range of states (click numbers).
pub fn parse_clicks(spec: &str) -> Result<(usize, usize), String> {
    let bad = || {
        format!("clicks: give a click number or a range, like \"3\" or \"3-6\" (0 is before click 1), not {spec:?}")
    };
    let s = spec.trim();
    let (a, b) = match s.split_once('-') {
        Some((a, b)) => (a.trim(), b.trim()),
        None => (s, s),
    };
    let a: usize = a.parse().map_err(|_| bad())?;
    let b: usize = b.parse().map_err(|_| bad())?;
    if a > b {
        return Err(bad());
    }
    Ok((a, b))
}

/// One chosen slide: how many states it has.
#[derive(Debug, Clone)]
pub struct Want {
    pub states: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// (slide index, state) at full size, in order.
    pub full: Vec<(usize, usize)>,
    /// Slides on the contact sheet, with the states it shows (a range).
    pub sheet: Vec<(usize, usize, usize)>,
    /// Some states asked for are shown on neither.
    pub more: bool,
}

/// What an answer shows. `pairs` pictures are taken first (Morph pairs);
/// everything fits at full size, else one contact sheet of the slides that
/// don't, beside full-size states: the `clicks` asked for, or whole slides
/// that fit.
pub fn plan(want: &[Want], clicks: Option<(usize, usize)>, pairs: usize) -> Plan {
    let budget = PICTURES.saturating_sub(pairs);
    let range = |w: &Want| -> (usize, usize) {
        match clicks {
            Some((a, b)) => (a.min(w.states - 1), b.min(w.states - 1)),
            None => (0, w.states - 1),
        }
    };
    let asked: usize = want
        .iter()
        .map(|w| {
            let (a, b) = range(w);
            b - a + 1
        })
        .sum();
    let mut p = Plan::default();
    if asked <= budget {
        for (i, w) in want.iter().enumerate() {
            let (a, b) = range(w);
            p.full.extend((a..=b).map(|k| (i, k)));
        }
        return p;
    }
    let mut left = budget.saturating_sub(1);
    let mut whole = vec![false; want.len()];
    for (i, w) in want.iter().enumerate() {
        let (a, b) = range(w);
        let n = b - a + 1;
        if clicks.is_none() {
            if n <= left {
                p.full.extend((a..=b).map(|k| (i, k)));
                left -= n;
                whole[i] = true;
            }
        } else {
            let take = n.min(left);
            p.full.extend((a..a + take).map(|k| (i, k)));
            left -= take;
            whole[i] = take == n;
        }
    }
    for (i, w) in want.iter().enumerate() {
        if whole[i] {
            continue;
        }
        let start = match clicks {
            Some((a, _)) if w.states > SHEET_STATES_MAX => a.min(w.states - 1),
            _ => 0,
        };
        let end = (start + SHEET_STATES_MAX).min(w.states) - 1;
        if start > 0 || end + 1 < w.states {
            p.more = true;
        }
        p.sheet.push((i, start, end));
    }
    if p.sheet.is_empty() && want.iter().enumerate().any(|(i, _)| !whole[i]) {
        p.more = true;
    }
    p
}

/// A state's picture label: `slide 257 · before click 1`.
pub fn label(slide: &Slide, k: usize, states: usize) -> String {
    format!("slide {} · {}", slide.id, frames::state_label(k, states))
}

/// `after click 2`, `after clicks 2–3`, `before click 1 and after click 4`.
pub fn when(ks: &[usize], states: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < ks.len() {
        let mut j = i;
        while j + 1 < ks.len() && ks[j + 1] == ks[j] + 1 {
            j += 1;
        }
        let (a, b) = (ks[i], ks[j]);
        if a == 0 {
            parts.push(frames::state_label(0, states));
            if b > 0 {
                parts.push(span(1, b));
            }
        } else {
            parts.push(span(a, b));
        }
        i = j + 1;
    }
    parts.join(" and ")
}

fn span(a: usize, b: usize) -> String {
    if a == b {
        format!("after click {a}")
    } else {
        format!("after clicks {a}–{b}")
    }
}

/// Overflow and off-slide problems of each drawn state, and those that exist
/// at some states but not all: (states, shape, message).
pub fn build_findings(
    deck: &Deck,
    slide: &Slide,
    states: &[State],
    pages: &[(usize, Page)],
) -> Vec<(Vec<usize>, String, String)> {
    let mut seen: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (k, page) in pages {
        let Some(st) = states.get(*k) else { continue };
        let mut frame = frames::frame_slide(slide, st, deck.w, deck.h);
        frame.n = 1;
        let one = Deck {
            w: deck.w,
            h: deck.h,
            slides: vec![frame.clone()],
            ..Deck::default()
        };
        let mut found: Vec<Finding> = checks::measured_checks(
            &one,
            &Measured {
                pages: vec![page.clone()],
                fonts: Vec::new(),
            },
        )
        .into_iter()
        .filter(|f| f.code == "overflow")
        .collect();
        checks::off_slide(&one, &frame, &mut found);
        for f in found {
            let who = f.shape.clone().unwrap_or_default();
            seen.entry((who, f.message.clone())).or_default().push(*k);
        }
    }
    let drawn = pages.len();
    seen.into_iter()
        .filter(|(_, ks)| ks.len() < drawn)
        .map(|((who, msg), mut ks)| {
            ks.sort_unstable();
            ks.dedup();
            (ks, who, msg)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(n: &[usize]) -> Vec<Want> {
        n.iter().map(|&s| Want { states: s }).collect()
    }

    #[test]
    fn what_fits_is_shown_whole() {
        let p = plan(&w(&[3, 4]), None, 0);
        assert_eq!(p.full.len(), 7);
        assert!(p.sheet.is_empty() && !p.more);
    }

    #[test]
    fn a_slide_that_does_not_fit_goes_on_the_sheet() {
        let p = plan(&w(&[3, 12]), None, 0);
        assert_eq!(p.full, vec![(0, 0), (0, 1), (0, 2)]);
        assert_eq!(p.sheet, vec![(1, 0, 11)]);
        // A Morph pair takes a picture first.
        let p = plan(&w(&[7]), None, 1);
        assert!(p.full.is_empty());
        assert_eq!(p.sheet, vec![(0, 0, 6)]);
    }

    #[test]
    fn clicks_pick_the_full_size_states() {
        let p = plan(&w(&[12]), Some((3, 6)), 0);
        assert_eq!(p.full, vec![(0, 3), (0, 4), (0, 5), (0, 6)]);
        assert!(p.sheet.is_empty());
        let p = plan(&w(&[20]), Some((2, 19)), 0);
        assert_eq!(p.full.len(), 6);
        assert_eq!(p.sheet, vec![(0, 0, 19)]);
        let p = plan(&w(&[60]), Some((45, 59)), 0);
        assert_eq!(p.sheet, vec![(0, 45, 59)]);
        assert!(p.more);
        assert_eq!(parse_clicks("3-6").unwrap(), (3, 6));
        assert_eq!(parse_clicks(" 4 ").unwrap(), (4, 4));
        assert!(parse_clicks("6-3").is_err() && parse_clicks("x").is_err());
    }

    #[test]
    fn a_problem_at_one_build_only_is_reported_with_its_click() {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/paths.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = crate::zip::Zip::open(&bytes).unwrap();
        let deck = crate::pptx::read(&z, &bytes).unwrap();
        let slide = &deck.slides[1];
        let mut states = crate::timing::states(&slide.timeline);
        // As if the last path ran the shape off the slide's right edge.
        states[3].moved.insert("2".into(), (0.9, 0.0));
        let page = Page {
            w: 960.0,
            h: 540.0,
            lines: Vec::new(),
        };
        let pages: Vec<(usize, Page)> = (0..states.len()).map(|k| (k, page.clone())).collect();
        let found = build_findings(&deck, slide, &states, &pages);
        assert_eq!(found.len(), 1, "{found:?}");
        let (ks, who, msg) = &found[0];
        assert_eq!((ks.as_slice(), who.as_str()), ([3].as_slice(), "Mover"));
        assert!(msg.contains("off the slide"), "{msg}");
        assert_eq!(when(ks, states.len()), "after click 3");
    }

    #[test]
    fn states_are_named_as_clicks() {
        assert_eq!(when(&[0, 1, 2], 4), "before click 1 and after clicks 1–2");
        assert_eq!(when(&[2], 4), "after click 2");
        assert_eq!(when(&[1, 3, 4], 5), "after click 1 and after clicks 3–4");
    }
}
