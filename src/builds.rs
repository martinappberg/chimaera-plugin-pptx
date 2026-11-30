//! `render_slides builds`, the decisions without the host: which states an
//! answer shows at full size and which go on a contact sheet (at most
//! `PICTURES` pictures), what `clicks` applies to, the words around the
//! pictures, the problems that exist at only some builds, how a change
//! block survives a wait, how a page is recorded as drawn, how much drawing
//! one host call may start, and which cached files go.

use std::collections::{BTreeMap, BTreeSet};

use chimaera_plugin_api::serde_json::{json, Value};

use crate::checks::{self, Finding, Measured, Page};
use crate::frames;
use crate::pptx::{Deck, Slide};
use crate::timing::State;

/// Pictures in one answer (the host takes 8; one stays spare).
pub const PICTURES: usize = 7;
/// Slides one call shows the builds of.
pub const SLIDES_MAX: usize = 3;
/// States one slide draws in one call (and puts on a contact sheet).
pub const STATES_MAX: usize = 40;
/// Frame XML one drawing job holds in memory.
pub const XML_MAX: usize = 4 << 20;
/// Frames one LibreOffice job draws (its time grows with them); the rest
/// are drawn by the next call.
pub const JOB_FRAMES_MAX: usize = 30;

/// `builds` and `clicks` as given: a string, or a number.
pub fn arg_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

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

/// The states one slide considers: `clicks` when the slide has them, else
/// all (a window of `STATES_MAX`); the line saying why `clicks` did not
/// apply; whether it applied. `name` is how the answer calls the slide.
pub fn window(
    states: usize,
    clicks: Option<(usize, usize)>,
    name: &str,
) -> ((usize, usize), Option<String>, bool) {
    let last = states.saturating_sub(1);
    match clicks {
        Some((a, b)) if b <= last => {
            let start = if states > STATES_MAX { a } else { 0 };
            let end = (start + STATES_MAX - 1).min(last);
            ((start, end), None, true)
        }
        Some((a, b)) => (
            (0, last.min(STATES_MAX - 1)),
            Some(format!(
                "clicks {a}-{b} doesn't apply to {name}: its states are 0-{last} (0 is before click 1); all of them are shown"
            )),
            false,
        ),
        None => ((0, last.min(STATES_MAX - 1)), None, false),
    }
}

/// One chosen slide as the plan sees it: the states drawn (in order), and
/// the range asked for at full size (`clicks`, when it applies).
#[derive(Debug, Clone, Default)]
pub struct Want {
    pub drawn: Vec<usize>,
    pub asked: Option<(usize, usize)>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// (slide index, state) at full size, in order.
    pub full: Vec<(usize, usize)>,
    /// Slides on the contact sheet, each with the drawn states it shows.
    pub sheet: Vec<(usize, Vec<usize>)>,
}

/// What an answer shows. `pairs` pictures are taken first (Morph pairs).
/// Everything asked for fits at full size; else one contact sheet of the
/// slides not shown whole, beside full-size states: those `clicks` asked
/// for, else whole slides that fit. Only drawn states appear anywhere.
pub fn plan(want: &[Want], pairs: usize) -> Plan {
    let budget = PICTURES.saturating_sub(pairs);
    let asked = |w: &Want| -> Vec<usize> {
        match w.asked {
            Some((a, b)) => w
                .drawn
                .iter()
                .copied()
                .filter(|k| a <= *k && *k <= b)
                .collect(),
            None => w.drawn.clone(),
        }
    };
    let mut p = Plan::default();
    if want.iter().map(|w| asked(w).len()).sum::<usize>() <= budget {
        for (i, w) in want.iter().enumerate() {
            p.full.extend(asked(w).into_iter().map(|k| (i, k)));
        }
        return p;
    }
    let mut left = budget.saturating_sub(1);
    let mut whole = vec![false; want.len()];
    for (i, w) in want.iter().enumerate() {
        let ks = asked(w);
        if w.asked.is_some() {
            let take = ks.len().min(left);
            p.full.extend(ks[..take].iter().map(|k| (i, *k)));
            left -= take;
            whole[i] = take == w.drawn.len();
        } else if ks.len() <= left {
            p.full.extend(ks.iter().map(|k| (i, *k)));
            left -= ks.len();
            whole[i] = true;
        }
    }
    for (i, w) in want.iter().enumerate() {
        if !whole[i] && !w.drawn.is_empty() {
            p.sheet.push((i, w.drawn.clone()));
        }
    }
    p
}

/// `0-11`, `0-2, 5-9`: a list of states as ranges.
pub fn ranges(ks: &[usize]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < ks.len() {
        let mut j = i;
        while j + 1 < ks.len() && ks[j + 1] == ks[j] + 1 {
            j += 1;
        }
        parts.push(if i == j {
            ks[i].to_string()
        } else {
            format!("{}-{}", ks[i], ks[j])
        });
        i = j + 1;
    }
    parts.join(", ")
}

/// A state's picture label: `slide 31 · before click 1`, the slide by its
/// place in the deck (the number a person sees), never its id.
pub fn label(slide: &Slide, k: usize, states: usize) -> String {
    format!("slide {} · {}", slide.n, frames::state_label(k, states))
}

/// The states of slide `i` an answer shows, at full size or on the sheet.
pub fn plan_states(plan: &Plan, i: usize) -> Vec<usize> {
    let mut ks: Vec<usize> = plan
        .full
        .iter()
        .filter(|(si, _)| *si == i)
        .map(|(_, k)| *k)
        .chain(
            plan.sheet
                .iter()
                .filter(|(si, _)| *si == i)
                .flat_map(|(_, ks)| ks.iter().copied()),
        )
        .collect();
    ks.sort_unstable();
    ks.dedup();
    ks
}

/// References one answer hands over for showing the person slides.
pub const SHOW_MAX: usize = 12;

/// A deck reference as a Markdown link destination: as given, inside `<…>`
/// when it holds a space, a parenthesis or a control character (a bare
/// destination ends there), with `<`, `>` and `\` escaped by a backslash.
pub fn link_dest(target: &str) -> String {
    let mut out = String::with_capacity(target.len() + 2);
    for c in target.chars() {
        if matches!(c, '<' | '>' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    if target
        .chars()
        .any(|c| matches!(c, ' ' | '(' | ')' | '<' | '>') || c.is_control())
    {
        format!("<{out}>")
    } else {
        out
    }
}

/// `![caption](talk.pptx#slide=id:262&click=0)`: the chat draws that state
/// of the slide live from the deck itself.
pub fn show_embed(path: &str, caption: &str, id: u32, click: Option<usize>) -> String {
    let click = click.map(|k| format!("&click={k}")).unwrap_or_default();
    format!(
        "![{caption}]({})",
        link_dest(&format!("{path}#slide=id:{id}{click}"))
    )
}

/// The ready-made references an answer ends with: one embed per line, at
/// most `SHOW_MAX`. `items` are (caption, slide id, click).
pub fn show_block(path: &str, items: &[(String, u32, Option<usize>)]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut t = String::from(
        "\nShow the person, one per line with nothing else in that paragraph (the chat draws each live from the deck; no picture file or copy needed):\n",
    );
    for (caption, id, click) in items.iter().take(SHOW_MAX) {
        t.push_str(&show_embed(path, caption, *id, *click));
        t.push('\n');
    }
    if items.len() > SHOW_MAX {
        t.push_str(&format!(
            "(The first {SHOW_MAX} of {}; the rest in the same form.)\n",
            items.len()
        ));
    }
    t
}

/// The references for the states of one slide's builds an answer showed:
/// `slide 31 before click 1` … with `click=k`; a slide of one state
/// without a click. The caption names the slide by its place (a person
/// reads it as the slide's number), the link by its id (it survives a
/// reorder).
pub fn show_states(
    slide: &Slide,
    shown: &[usize],
    states: usize,
) -> Vec<(String, u32, Option<usize>)> {
    let mut ks: Vec<usize> = shown.to_vec();
    ks.sort_unstable();
    ks.dedup();
    ks.into_iter()
        .map(|k| {
            let caption = format!("slide {} {}", slide.n, frames::state_label(k, states));
            (caption, slide.id, (states > 1).then_some(k))
        })
        .collect()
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

/// A problem seen on the drawn states: the states it is in (every one, or
/// some), the shape, and its words at the first of them.
#[derive(Debug, PartialEq)]
pub struct BuildFinding {
    pub states: Vec<usize>,
    pub every: bool,
    pub shape: String,
    pub message: String,
}

/// Overflow and off-slide problems of each drawn state, grouped by shape id
/// and kind (their measurements differ from state to state).
pub fn build_findings(
    deck: &Deck,
    slide: &Slide,
    states: &[State],
    pages: &[(usize, Page)],
) -> Vec<BuildFinding> {
    type Key = (u32, String, &'static str);
    let mut seen: BTreeMap<Key, (Vec<usize>, String)> = BTreeMap::new();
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
            let e = seen
                .entry((f.id.unwrap_or(0), who, f.code))
                .or_insert_with(|| (Vec::new(), f.text()));
            if !e.0.contains(k) {
                e.0.push(*k);
            }
        }
    }
    let drawn: BTreeSet<usize> = pages.iter().map(|(k, _)| *k).collect();
    seen.into_iter()
        .map(|((_, who, _), (mut ks, message))| {
            ks.sort_unstable();
            BuildFinding {
                every: ks.len() == drawn.len(),
                states: ks,
                shape: who,
                message,
            }
        })
        .collect()
}

// ---- the change block across a wait ----

/// The remembered arguments of a waiting call, with the change block that
/// call took (and any carried before it), for the answer that follows.
pub fn carry(args: &Value, block: &str) -> Value {
    let mut v = if args.is_object() {
        args.clone()
    } else {
        json!({})
    };
    let before = carried(args);
    v["_block"] = json!(format!("{before}{block}"));
    v
}

/// The block a remembered wait carries.
pub fn carried(args: &Value) -> String {
    args["_block"].as_str().unwrap_or("").to_string()
}

// ---- drawing within one host call ----

/// A page's drawing time when none has been timed yet in this call.
pub const PAGE_GUESS_MS: u64 = 600;

/// Draws pages `from..total` while one more fits before `deadline` (judged,
/// before each page, by the slowest page so far); the next page to draw.
pub fn draw_pages(
    from: usize,
    total: usize,
    deadline: u64,
    now: &dyn Fn() -> u64,
    draw: &mut dyn FnMut(usize),
) -> usize {
    let mut est = PAGE_GUESS_MS;
    let mut i = from;
    while i < total {
        let t = now();
        if t.saturating_add(est) > deadline {
            break;
        }
        draw(i);
        est = est.max(now().saturating_sub(t));
        i += 1;
    }
    i
}

type Write<'a> = dyn FnMut(&str, &[u8]) -> Result<(), String> + 'a;

/// One frame's files, in an order that never claims what wasn't made: the
/// picture, its thumbnail, then the measurement that marks it drawn. A
/// picture that fails leaves `<hash>.fail` (why) and no measurement.
pub fn record_frame(
    hash: &str,
    png: Result<Vec<u8>, String>,
    thumb: Result<Vec<u8>, String>,
    measure: &dyn Fn() -> Vec<u8>,
    write: &mut Write,
) -> bool {
    let fail = |why: String, write: &mut Write| {
        let _ = write(&format!("{hash}.fail"), why.as_bytes());
        false
    };
    let png = match png {
        Ok(p) => p,
        Err(e) => return fail(e, write),
    };
    if let Err(e) = write(&format!("{hash}.png"), &png) {
        return fail(e, write);
    }
    if let Ok(t) = thumb {
        let _ = write(&format!("{hash}-t.png"), &t);
    }
    match write(&format!("{hash}.json"), &measure()) {
        Ok(()) => true,
        Err(e) => fail(e, write),
    }
}

// ---- the cache ----

/// Frames a deck keeps (the least recently drawn or shown go first).
pub const FRAMES_KEPT: usize = 400;
/// Composed pictures (contact sheets, Morph pairs) a deck keeps.
pub const SHEETS_KEPT: usize = 24;
/// Files a deck's folder keeps besides frames and sheets.
pub const FIXED: &[&str] = &["seen.json", "lo.txt", "pack.pptx", "pack.json", "pack.pdf"];

/// The frame a cached file belongs to (`<hash>.png`, `-t.png`, `.json`, `.fail`).
pub fn frame_of_file(name: &str) -> Option<&str> {
    let stem = name
        .strip_suffix("-t.png")
        .or_else(|| name.strip_suffix(".png"))
        .or_else(|| name.strip_suffix(".json"))
        .or_else(|| name.strip_suffix(".fail"))?;
    (stem.len() == 32 && stem.bytes().all(|b| b.is_ascii_hexdigit())).then_some(stem)
}

/// What to remove from a deck's folder: everything but the newest
/// `FRAMES_KEPT` frames of `order`, the newest `SHEETS_KEPT` of `sheets`
/// and the fixed files. Returns (files to remove, kept order, kept sheets).
pub fn prune(
    listing: &[String],
    order: &[String],
    sheets: &[String],
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let order: Vec<String> = order[order.len().saturating_sub(FRAMES_KEPT)..].to_vec();
    let sheets: Vec<String> = sheets[sheets.len().saturating_sub(SHEETS_KEPT)..].to_vec();
    let keep_frames: BTreeSet<&str> = order.iter().map(String::as_str).collect();
    let keep_sheets: BTreeSet<&str> = sheets.iter().map(String::as_str).collect();
    let gone = listing
        .iter()
        .filter(|f| {
            if FIXED.contains(&f.as_str()) || keep_sheets.contains(f.as_str()) {
                return false;
            }
            match frame_of_file(f) {
                Some(h) => !keep_frames.contains(h),
                None => true,
            }
        })
        .cloned()
        .collect();
    (gone, order, sheets)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(drawn: usize, asked: Option<(usize, usize)>) -> Want {
        Want {
            drawn: (0..drawn).collect(),
            asked,
        }
    }

    #[test]
    fn a_deck_path_is_a_link_destination_as_given_or_in_angle_brackets() {
        assert_eq!(
            link_dest("talks/deck.pptx#slide=id:262&click=0"),
            "talks/deck.pptx#slide=id:262&click=0"
        );
        assert_eq!(
            show_embed(
                "my talks/deck (v2).pptx",
                "slide 262 before click 1",
                262,
                Some(0)
            ),
            "![slide 262 before click 1](<my talks/deck (v2).pptx#slide=id:262&click=0>)"
        );
        assert_eq!(
            show_embed("a(b).pptx", "slide 3", 258, None),
            "![slide 3](<a(b).pptx#slide=id:258>)"
        );
        assert_eq!(link_dest("a<b>\\c.pptx"), "<a\\<b\\>\\\\c.pptx>");
        assert_eq!(link_dest("a\\b.pptx"), "a\\\\b.pptx");
    }

    #[test]
    fn a_build_answer_ends_with_a_reference_for_each_state_it_showed() {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/paths.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = crate::zip::Zip::open(&bytes).unwrap();
        let deck = crate::pptx::read(&z, &bytes).unwrap();
        let slide = &deck.slides[1];
        let n = slide.states().len();
        assert!(n >= 3, "{n}");
        // Every state fits at full size: each has its reference.
        let p = plan(&[w(n, None)], 0);
        let items = show_states(slide, &plan_states(&p, 0), n);
        let t = show_block("talks/paths deck.pptx", &items);
        let (id, n_at) = (slide.id, slide.n);
        assert_ne!(id as usize, n_at);
        let mut want = String::from("\nShow the person, one per line with nothing else in that paragraph (the chat draws each live from the deck; no picture file or copy needed):\n");
        want.push_str(&format!(
            "![slide {n_at} before click 1](<talks/paths deck.pptx#slide=id:{id}&click=0>)\n"
        ));
        for k in 1..n {
            want.push_str(&format!(
                "![slide {n_at} after click {k}](<talks/paths deck.pptx#slide=id:{id}&click={k}>)\n"
            ));
        }
        assert_eq!(t, want);
        eprintln!("{t}");
        // Only the states shown: `clicks` 1-2 shows those two.
        let p = plan(&[w(n, Some((1, 2)))], 0);
        let items = show_states(slide, &plan_states(&p, 0), n);
        assert_eq!(
            items.iter().map(|(_, _, k)| *k).collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );
        // A contact sheet's states count, and twelve lines at most.
        let p = plan(&[w(20, None), w(20, None)], 0);
        assert!(!p.sheet.is_empty());
        let items: Vec<_> = (0..2)
            .flat_map(|i| show_states(slide, &plan_states(&p, i), 20))
            .collect();
        assert_eq!(items.len(), 40);
        let t = show_block("d.pptx", &items);
        assert_eq!(t.lines().filter(|l| l.starts_with("![")).count(), SHOW_MAX);
        assert!(
            t.ends_with("(The first 12 of 40; the rest in the same form.)\n"),
            "{t}"
        );
        // One state: no click.
        assert_eq!(show_states(slide, &[0], 1)[0].2, None);
        assert_eq!(show_block("d.pptx", &[]), "");
    }

    #[test]
    fn what_fits_is_shown_whole() {
        let p = plan(&[w(3, None), w(4, None)], 0);
        assert_eq!(p.full.len(), 7);
        assert!(p.sheet.is_empty());
    }

    #[test]
    fn a_slide_that_does_not_fit_goes_on_the_sheet_with_what_was_drawn() {
        let p = plan(&[w(3, None), w(12, None)], 0);
        assert_eq!(p.full, vec![(0, 0), (0, 1), (0, 2)]);
        assert_eq!(p.sheet, vec![(1, (0..12).collect())]);
        // A Morph pair takes a picture first.
        let p = plan(&[w(7, None)], 1);
        assert!(p.full.is_empty());
        assert_eq!(p.sheet.len(), 1);
        // States that weren't drawn are on neither.
        let gappy = Want {
            drawn: vec![0, 1, 2, 5, 6, 7, 8, 9],
            asked: None,
        };
        let p = plan(&[gappy], 0);
        assert_eq!(p.sheet, vec![(0, vec![0, 1, 2, 5, 6, 7, 8, 9])]);
        assert_eq!(ranges(&p.sheet[0].1), "0-2, 5-9");
    }

    #[test]
    fn clicks_pick_the_full_size_states_where_they_apply() {
        let p = plan(&[w(12, Some((3, 6)))], 0);
        assert_eq!(p.full, vec![(0, 3), (0, 4), (0, 5), (0, 6)]);
        assert!(p.sheet.is_empty());
        let p = plan(&[w(20, Some((2, 19)))], 0);
        assert_eq!(p.full.len(), 6);
        assert_eq!(p.sheet.len(), 1);
        // A window past a slide's end: a line, all its states, no clamp.
        let ((a, b), line, applies) = window(3, Some((3, 6)), "slide 258");
        assert_eq!(((a, b), applies), ((0, 2), false));
        assert!(line.unwrap().contains("its states are 0-2"));
        assert_eq!(window(60, Some((45, 59)), "s"), ((45, 59), None, true));
        assert_eq!(window(60, None, "s").0, (0, 39));
        assert_eq!(parse_clicks("3-6").unwrap(), (3, 6));
        assert_eq!(parse_clicks(" 4 ").unwrap(), (4, 4));
        assert!(parse_clicks("6-3").is_err() && parse_clicks("x").is_err());
        assert_eq!(arg_text(&json!(5)).as_deref(), Some("5"));
        assert_eq!(arg_text(&json!(" 2-4 ")).as_deref(), Some("2-4"));
        assert_eq!(arg_text(&json!("")), None);
    }

    #[test]
    fn a_change_block_survives_a_wait_and_is_printed_once() {
        // The call that waits took the block; the remembered arguments
        // carry it; the answer after the wait prints it with any newer one.
        let args = json!({"path": "a.pptx", "builds": "2"});
        let waiting = carry(&args, "Changed since your last look: X\n");
        assert_eq!(waiting["builds"], "2");
        assert_eq!(carried(&waiting), "Changed since your last look: X\n");
        // Waiting again keeps the first block.
        let again = carry(&waiting, "");
        assert_eq!(carried(&again), "Changed since your last look: X\n");
        let later = carry(&again, "Changed since your last look: Y\n");
        assert_eq!(
            carried(&later),
            "Changed since your last look: X\nChanged since your last look: Y\n"
        );
        assert_eq!(carried(&args), "");
    }

    #[test]
    fn a_problem_is_grouped_by_shape_and_kind_and_named_by_its_clicks() {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/paths.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = crate::zip::Zip::open(&bytes).unwrap();
        let deck = crate::pptx::read(&z, &bytes).unwrap();
        let slide = &deck.slides[1];
        let mut states = (*slide.states()).clone();
        // As if the last two paths ran the shape off the right edge, by
        // different amounts (different words, one problem).
        states[2].moved.insert("2".into(), (0.9, 0.0));
        states[3].moved.insert("2".into(), (0.95, 0.0));
        let page = Page {
            w: 960.0,
            h: 540.0,
            lines: Vec::new(),
        };
        let pages: Vec<(usize, Page)> = (0..states.len()).map(|k| (k, page.clone())).collect();
        let found = build_findings(&deck, slide, &states, &pages);
        assert_eq!(found.len(), 1, "{found:?}");
        let f = &found[0];
        assert_eq!(
            (f.states.as_slice(), f.shape.as_str(), f.every),
            ([2, 3].as_slice(), "Mover", false)
        );
        assert!(f.message.contains("off the slide"), "{}", f.message);
        assert_eq!(when(&f.states, states.len()), "after clicks 2–3");
        // At every state: one problem, no "only".
        for s in states.iter_mut() {
            s.moved.insert("2".into(), (0.9, 0.0));
            s.hidden.clear();
        }
        let found = build_findings(&deck, slide, &states, &pages);
        assert!(found.len() == 1 && found[0].every, "{found:?}");
    }

    #[test]
    fn drawing_stops_before_a_page_that_would_pass_the_deadline() {
        use std::cell::Cell;
        let clock = Cell::new(0u64);
        let mut drawn = Vec::new();
        // 700 ms a page, 3000 ms in all: pages start at 0, 700, 1400, 2100
        // (ends 2800); a fifth would end at 3500, so it doesn't start.
        let next = draw_pages(0, 10, 3000, &|| clock.get(), &mut |i| {
            drawn.push(i);
            clock.set(clock.get() + 700);
        });
        assert_eq!((next, drawn.len()), (4, 4));
        assert!(clock.get() <= 3000);
        // A slow first page: the estimate follows it.
        clock.set(0);
        let next = draw_pages(0, 10, 3000, &|| clock.get(), &mut |_| {
            clock.set(clock.get() + 1800);
        });
        assert_eq!(next, 1, "a second would end at 3600");
        // Too close to the deadline already: nothing starts.
        clock.set(2600);
        assert_eq!(
            draw_pages(3, 10, 3000, &|| clock.get(), &mut |_| panic!()),
            3
        );
    }

    #[test]
    fn a_page_that_fails_is_never_recorded_as_drawn() {
        let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut write = |n: &str, b: &[u8]| -> Result<(), String> {
            files.insert(n.to_string(), b.to_vec());
            Ok(())
        };
        let h = "0123456789abcdef0123456789abcdef";
        let g = "f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0";
        assert!(!record_frame(
            h,
            Err("no pixels".into()),
            Ok(vec![1]),
            &|| b"{}".to_vec(),
            &mut write
        ));
        assert!(record_frame(
            g,
            Ok(vec![1]),
            Err("x".into()),
            &|| b"{}".to_vec(),
            &mut write
        ));
        assert!(
            files.contains_key(&format!("{h}.fail")) && !files.contains_key(&format!("{h}.json"))
        );
        assert!(files.contains_key(&format!("{g}.json")));
        // A picture that can't be written: no measurement either.
        let mut seen = Vec::new();
        let mut refuse = |n: &str, _: &[u8]| -> Result<(), String> {
            seen.push(n.to_string());
            if n.ends_with(".png") {
                Err("full".into())
            } else {
                Ok(())
            }
        };
        assert!(!record_frame(
            h,
            Ok(vec![1]),
            Ok(vec![1]),
            &|| b"{}".to_vec(),
            &mut refuse
        ));
        assert!(!seen.iter().any(|n| n.ends_with(".json")), "{seen:?}");
    }

    #[test]
    fn the_cache_keeps_the_newest_frames_and_sheets_and_nothing_else() {
        let h = |i: usize| format!("{i:032x}");
        let order: Vec<String> = (0..450).map(h).collect();
        let sheets: Vec<String> = (0..30).map(|i| format!("sheet-{}.png", h(i))).collect();
        let mut listing: Vec<String> = FIXED.iter().map(|s| s.to_string()).collect();
        for i in 0..450 {
            for ext in [".png", "-t.png", ".json"] {
                listing.push(format!("{}{ext}", h(i)));
            }
        }
        listing.extend(sheets.iter().cloned());
        listing.push(format!("{}.fail", h(9999)));
        // A failure in the order is kept like a drawn frame.
        listing.push(format!("{}.fail", h(449)));
        listing.push("stray.tmp".into());
        let (gone, kept, kept_sheets) = prune(&listing, &order, &sheets);
        assert_eq!(kept.len(), FRAMES_KEPT);
        assert_eq!(kept[0], h(50));
        assert_eq!(kept_sheets.len(), SHEETS_KEPT);
        assert_eq!(gone.len(), 50 * 3 + 6 + 2);
        assert!(
            gone.contains(&format!("{}.png", h(49))) && !gone.contains(&format!("{}.png", h(50)))
        );
        assert!(gone.contains(&"stray.tmp".to_string()));
        assert!(!gone.iter().any(|g| FIXED.contains(&g.as_str())));
        assert!(listing.len() - gone.len() < 1_500);
    }
}
