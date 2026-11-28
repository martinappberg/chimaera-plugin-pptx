//! `deck_read`'s answer, from the model alone (no LibreOffice): the deck,
//! each slide by its id with its title, layout, notes, transition and
//! timeline text; for chosen slides the shape inventory in z-order, and on
//! a Morph slide what pairs with the slide before and what changes. Pure.

use std::collections::HashMap;

use crate::pptx::{Deck, Shape, Slide, EMU_IN};
use crate::timing::{self, Target, Timeline};

/// Every tool answer stays under this (the host's cap is 256 KiB).
pub const ANSWER_MAX: usize = 96 << 10;

/// Slides shown with their shapes in one answer.
pub const FULL_MAX: usize = 8;
/// The overview stops (and says how to page) past this much text.
const TEXT_MAX: usize = 60;
const NOTES_EXCERPT: usize = 100;

/// Inches, at most two decimals: `1.25`, `8`, `-0.4`.
pub fn inches(emu: i64) -> String {
    let v = (emu as f64 / EMU_IN * 100.0).round() / 100.0;
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.to_string()
    }
}

/// The first `n` characters on one line, with `…` when cut.
pub fn excerpt(text: &str, n: usize) -> String {
    let one: String = text
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" / ");
    if one.chars().count() > n {
        format!("{}…", one.chars().take(n).collect::<String>())
    } else {
        one
    }
}

/// A name or text in quotes, escaped (names are cut at 80 characters).
fn quote(s: &str) -> String {
    timing::label(s)
}

/// `"2-5,9"`, `"3"`, `"id:257"` (mixed, comma-separated) → positions in
/// the show's order.
pub fn pick(spec: &str, deck: &Deck) -> Result<Vec<usize>, String> {
    let n = deck.slides.len();
    let valid = format!(
        "give positions 1-{n} (\"3\", \"2-5,9\") or slide ids (\"id:{}\")",
        deck.slides.first().map_or(256, |s| s.id)
    );
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if let Some(id) = part.strip_prefix("id:") {
            let id: u32 = id
                .trim()
                .parse()
                .map_err(|_| format!("{part}: a slide id is a number; {valid}"))?;
            let pos = deck
                .slides
                .iter()
                .position(|s| s.id == id)
                .ok_or_else(|| format!("no slide has id {id}; {valid}"))?;
            if !out.contains(&(pos + 1)) {
                out.push(pos + 1);
            }
            continue;
        }
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a.trim().parse::<usize>(), b.trim().parse::<usize>()),
            None => (part.parse::<usize>(), part.parse::<usize>()),
        };
        let (Ok(a), Ok(b)) = (a, b) else {
            return Err(format!("{part}: {valid}"));
        };
        if a == 0 || a > n || b < a {
            return Err(format!("{part}: {valid}"));
        }
        for p in a..=b.min(n) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    if out.is_empty() {
        return Err(format!("\"{spec}\" picks no slide: {valid}"));
    }
    Ok(out)
}

/// Cut a text to `max` bytes at a line, saying what was cut.
pub fn bound(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let lines: Vec<&str> = text.lines().collect();
    let room = max.saturating_sub(120);
    let mut out = String::new();
    let mut kept = 0;
    for l in &lines {
        if out.len() + l.len() + 1 > room {
            break;
        }
        out.push_str(l);
        out.push('\n');
        kept += 1;
    }
    if kept == 0 {
        // One line longer than everything: cut inside it.
        let mut end = room.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        out.push_str(&text[..end]);
        out.push('\n');
    }
    out.push_str(&format!(
        "… cut here: {} more lines; ask for fewer slides.\n",
        lines.len() - kept.max(1)
    ));
    out
}

/// `[3, 4, 5, 9]` → `3-5,9`.
pub fn ranges(list: &[usize]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < list.len() {
        let mut j = i;
        while j + 1 < list.len() && list[j + 1] == list[j] + 1 {
            j += 1;
        }
        out.push(if i == j {
            list[i].to_string()
        } else {
            format!("{}-{}", list[i], list[j])
        });
        i = j + 1;
    }
    out.join(",")
}

/// How each shape is addressed on its slide: `#5`; when the id repeats,
/// the name and order too: `#2 "Same" (1 of 2)`.
pub fn labels(slide: &Slide) -> Vec<String> {
    let mut ids: HashMap<u32, usize> = HashMap::new();
    for s in &slide.shapes {
        *ids.entry(s.id).or_default() += 1;
    }
    let mut seen: HashMap<u32, usize> = HashMap::new();
    slide
        .shapes
        .iter()
        .map(|s| {
            let all = ids[&s.id];
            if all < 2 {
                return format!("#{}", s.id);
            }
            let nth = seen.entry(s.id).or_default();
            *nth += 1;
            format!("#{} {} ({nth} of {all})", s.id, quote(&s.name))
        })
        .collect()
}

/// A shape's label with its name: `#5 "Body"` (a repeated id's label has it).
fn named(slide: &Slide, labels: &[String], i: usize) -> String {
    if labels[i].contains('"') {
        labels[i].clone()
    } else {
        format!("{} {}", labels[i], quote(&slide.shapes[i].name))
    }
}

/// The ids that appear on more than one shape.
pub fn repeated(slide: &Slide) -> Vec<u32> {
    let mut count: HashMap<u32, usize> = HashMap::new();
    for s in &slide.shapes {
        *count.entry(s.id).or_default() += 1;
    }
    let mut out: Vec<u32> = count
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(i, _)| i)
        .collect();
    out.sort_unstable();
    out
}

/// Timeline lines shown per slide (each at most 400 characters).
pub const TIMELINE_LINES_MAX: usize = 60;

/// The slide's timeline as text to read, shape names from the slide.
pub fn timeline_lines(slide: &Slide) -> Vec<String> {
    timing::render_display(
        &slide.timeline,
        &|id| slide.shape(id).map(|s| s.name.clone()),
        TIMELINE_LINES_MAX,
    )
}

/// `slide 257 · 2 · "Title" · layout "Title and Content" · hidden`.
pub fn slide_header(slide: &Slide) -> String {
    let mut s = format!("slide {} · position {}", slide.id, slide.n);
    if let Some(t) = slide.title() {
        s.push_str(&format!(" · {}", quote(&excerpt(&t, TEXT_MAX))));
    }
    if !slide.layout.is_empty() {
        s.push_str(&format!(" · layout {}", quote(&slide.layout)));
    }
    if let Some(why) = &slide.unread {
        s.push_str(&format!(" · not read: {why}"));
    }
    if slide.hidden {
        s.push_str(" · hidden");
    }
    s
}

/// The overview lines of one slide: header, notes, transition, timeline.
pub fn overview(slide: &Slide) -> Vec<String> {
    let mut out = vec![slide_header(slide)];
    if !slide.notes.trim().is_empty() {
        out.push(format!(
            "  notes: {}",
            quote(&excerpt(&slide.notes, NOTES_EXCERPT))
        ));
    }
    if let Some(code) = slide.timeline.skipped {
        out.push(format!(
            "  animation not read ({}): it plays as a plain slide in Chimaera's viewer",
            timing::skipped_reason(code)
        ));
    }
    for l in timeline_lines(slide) {
        out.push(format!("  {l}"));
    }
    out
}

fn step_name(k: usize) -> String {
    if k == 0 {
        "on load".into()
    } else {
        format!("click {k}")
    }
}

/// When (a step, or a click on a shape), which paragraphs, the background.
type When = (String, Option<(u32, u32)>, bool);

/// Whether Morph pairs two shapes by a rule.
type Matches = dyn Fn(&Shape, &Shape) -> bool;

/// When a shape appears, leaves, moves or is emphasised:
/// `appears click 1 ¶1-3, click 2 ¶4; leaves click 3`.
pub fn events(tl: &Timeline, id: u32) -> String {
    // verb → [(step, paragraph range)]
    let mut by_verb: Vec<(&'static str, Vec<When>)> = Vec::new();
    let mut add = |verb: &'static str, when: String, t: &Target| {
        let (para, bg) = match t {
            Target::Paras(_, a, b) => (Some((a + 1, b + 1)), false),
            Target::Bg(_) => (None, true),
            Target::Shape(_) => (None, false),
        };
        let at = match by_verb.iter().position(|(v, _)| *v == verb) {
            Some(i) => i,
            None => {
                by_verb.push((verb, Vec::new()));
                by_verb.len() - 1
            }
        };
        let list = &mut by_verb[at].1;
        if let (Some(last), Some((a, b))) = (list.last_mut(), para) {
            if last.0 == when {
                if let Some((la, lb)) = last.1 {
                    if a == lb + 1 {
                        last.1 = Some((la, b));
                        return;
                    }
                }
            }
        }
        list.push((when, para, bg));
    };
    let verb = |class: &str| match class {
        "entr" => "appears",
        "exit" => "leaves",
        "emph" => "is emphasised",
        "path" => "moves",
        _ => "animates",
    };
    for (k, e) in tl.effects() {
        if let Some(t) = e.target.as_ref().filter(|t| t.id() == Some(id)) {
            add(verb(e.class_str()), step_name(k), t);
        }
    }
    for i in &tl.interactive {
        for e in i.clicks.iter().flatten() {
            if let Some(t) = e.target.as_ref().filter(|t| t.id() == Some(id)) {
                let who = i
                    .trigger
                    .as_ref()
                    .map_or("a shape".to_string(), |t| format!("#{t}"));
                add(verb(e.class_str()), format!("when {who} is clicked"), t);
            }
        }
    }
    by_verb
        .into_iter()
        .map(|(v, list)| {
            let items: Vec<String> = list
                .into_iter()
                .map(|(when, para, bg)| match (para, bg) {
                    (Some((a, b)), _) if a == b => format!("{when} ¶{a}"),
                    (Some((a, b)), _) => format!("{when} ¶{a}-{b}"),
                    (None, true) => format!("{when} ¶bg"),
                    _ => when,
                })
                .collect();
            format!("{v} {}", items.join(", "))
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn box_text(s: &Shape) -> String {
    match s.rect {
        Some(r) => format!(
            "{},{} {}×{}in",
            inches(r.x),
            inches(r.y),
            inches(r.w),
            inches(r.h)
        ),
        None => "(no box)".into(),
    }
}

fn degrees(rot: i64) -> String {
    let d = rot as f64 / 60_000.0;
    let s = format!("{d:.1}");
    format!("{}°", s.trim_end_matches('0').trim_end_matches('.'))
}

/// Shape lines listed per slide.
pub const SHAPES_MAX: usize = 200;

/// One line per shape, back to front; group children indented under it.
pub fn inventory(slide: &Slide) -> Vec<String> {
    let labels = labels(slide);
    let mut out = Vec::new();
    for (i, s) in slide.shapes.iter().enumerate().take(SHAPES_MAX) {
        let mut l = format!(
            "{}{} {}",
            "  ".repeat(s.depth.min(8) as usize + 1),
            named(slide, &labels, i),
            s.what()
        );
        if let Some(ph) = &s.ph {
            l.push_str(&format!(" ph:{}", excerpt(ph, 20)));
        }
        l.push(' ');
        l.push_str(&box_text(s));
        if s.rot != 0 {
            l.push_str(&format!(" rot {}", degrees(s.rot)));
        }
        if s.has_text() {
            l.push(' ');
            l.push_str(&quote(&excerpt(&s.text(), TEXT_MAX)));
        }
        let ev = events(&slide.timeline, s.id);
        if !ev.is_empty() {
            l.push_str(" — ");
            l.push_str(&excerpt(&ev, 200));
        }
        out.push(l);
    }
    if slide.shapes.len() > SHAPES_MAX {
        out.push(format!(
            "  and {} more shapes",
            slide.shapes.len() - SHAPES_MAX
        ));
    }
    if slide.unlisted > 0 {
        out.push(format!(
            "  ({} shapes in groups nested deeper than {} aren't listed)",
            slide.unlisted,
            crate::pptx::GROUP_DEPTH_MAX
        ));
    }
    out
}

/// How Morph pairs a shape on this slide with one on the slide before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Both named the same, starting with `!!`: paired whatever their kind.
    Bang,
    SameName,
    /// Same kind and same text: Morph likely pairs them.
    SameText,
}

#[derive(Debug, Default)]
pub struct Pairing {
    /// (index on the slide before, index on this slide, rule).
    pub pairs: Vec<(usize, usize, Option<Rule>)>,
    /// Shapes that arrive (this slide) and leave (the slide before).
    pub arrive: Vec<usize>,
    pub leave: Vec<usize>,
}

/// Morph's pairs, top-level shapes only: `!!` names first, then the same
/// name and kind, then the same kind and text (likely).
pub fn morph_pairs(prev: &Slide, cur: &Slide) -> Pairing {
    let top = |s: &Slide| -> Vec<usize> {
        s.shapes
            .iter()
            .enumerate()
            .filter(|(_, sh)| sh.group.is_none())
            .map(|(i, _)| i)
            .collect()
    };
    let (pv, cv) = (top(prev), top(cur));
    let mut used_p = vec![false; prev.shapes.len()];
    let mut used_c = vec![false; cur.shapes.len()];
    let mut out = Pairing::default();
    let rules: [(Rule, &Matches); 3] = [
        (Rule::Bang, &|a, b| {
            a.name.starts_with("!!") && a.name == b.name
        }),
        (Rule::SameName, &|a, b| {
            !a.name.is_empty() && a.name == b.name && a.morph_kind() == b.morph_kind()
        }),
        (Rule::SameText, &|a, b| {
            a.has_text() && a.morph_kind() == b.morph_kind() && a.text() == b.text()
        }),
    ];
    for (rule, f) in rules {
        for &c in &cv {
            if used_c[c] {
                continue;
            }
            if let Some(&p) = pv
                .iter()
                .find(|&&p| !used_p[p] && f(&prev.shapes[p], &cur.shapes[c]))
            {
                used_p[p] = true;
                used_c[c] = true;
                out.pairs.push((p, c, Some(rule)));
            }
        }
    }
    out.pairs.sort_by_key(|(_, c, _)| *c);
    out.arrive = cv.into_iter().filter(|c| !used_c[*c]).collect();
    out.leave = pv.into_iter().filter(|p| !used_p[*p]).collect();
    out
}

const TINY: i64 = (0.05 * EMU_IN) as i64;

/// What changes from `a` to `b`: moved, resized, rotated, text.
pub fn changes(a: &Shape, b: &Shape) -> Vec<String> {
    let mut out = Vec::new();
    if let (Some(r), Some(q)) = (a.rect, b.rect) {
        let (dx, dy) = (q.x - r.x, q.y - r.y);
        let mut moved = Vec::new();
        if dx.abs() > TINY {
            moved.push(format!(
                "{}in {}",
                inches(dx.abs()),
                if dx > 0 { "right" } else { "left" }
            ));
        }
        if dy.abs() > TINY {
            moved.push(format!(
                "{}in {}",
                inches(dy.abs()),
                if dy > 0 { "down" } else { "up" }
            ));
        }
        if !moved.is_empty() {
            out.push(format!("moved {}", moved.join(", ")));
        }
        if (q.w - r.w).abs() > TINY || (q.h - r.h).abs() > TINY {
            out.push(format!(
                "resized {}×{} → {}×{}in",
                inches(r.w),
                inches(r.h),
                inches(q.w),
                inches(q.h)
            ));
        }
    }
    if a.rot != b.rot {
        out.push(format!("rotated {} → {}", degrees(a.rot), degrees(b.rot)));
    }
    if a.text() != b.text() {
        out.push(format!(
            "text {} → {}",
            quote(&excerpt(&a.text(), 40)),
            quote(&excerpt(&b.text(), 40))
        ));
    }
    out
}

/// The Morph section of a slide whose transition is Morph.
pub fn morph_lines(prev: &Slide, cur: &Slide) -> Vec<String> {
    let p = morph_pairs(prev, cur);
    let (pl, cl) = (labels(prev), labels(cur));
    let mut out = vec![format!(
        "  morph from slide {} (position {}): pairs, back to front",
        prev.id, prev.n
    )];
    for (a, b, rule) in p.pairs.iter().take(SHAPES_MAX) {
        let (sa, sb) = (&prev.shapes[*a], &cur.shapes[*b]);
        let why = match rule {
            Some(Rule::Bang) => " (!! name)",
            Some(Rule::SameText) => " (same text: likely)",
            _ => "",
        };
        let mut ch = changes(sa, sb);
        if sa.what() != sb.what() {
            ch.push(format!("{} → {}", sa.what(), sb.what()));
        }
        out.push(format!(
            "    {} ← {}{why}: {}",
            named(cur, &cl, *b),
            named(prev, &pl, *a),
            if ch.is_empty() {
                "unchanged".to_string()
            } else {
                ch.join("; ")
            }
        ));
    }
    if !p.arrive.is_empty() {
        out.push(format!(
            "    arrive (fade in): {}",
            p.arrive
                .iter()
                .take(SHAPES_MAX)
                .map(|i| named(cur, &cl, *i))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !p.leave.is_empty() {
        out.push(format!(
            "    leave (fade out): {}",
            p.leave
                .iter()
                .take(SHAPES_MAX)
                .map(|i| named(prev, &pl, *i))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out
}

fn is_morph(slide: &Slide) -> bool {
    slide
        .timeline
        .transition
        .as_ref()
        .is_some_and(|t| t.kind == "morph")
}

/// The full block of one slide: overview, shapes, Morph pairs.
pub fn full(deck: &Deck, slide: &Slide) -> Vec<String> {
    let mut out = overview(slide);
    let rep = repeated(slide);
    out.push(
        "  shapes, back to front (box: left,top width×height from the slide's top-left):".into(),
    );
    if !rep.is_empty() {
        out.push(format!(
            "  (ids repeat here: {}. Those shapes are told apart by name and order, \"(1 of 2)\"; PowerPoint gives the later one a new id when it saves.)",
            rep.iter().take(20).map(u32::to_string).collect::<Vec<_>>().join(", ")
        ));
    }
    out.extend(inventory(slide));
    if is_morph(slide) {
        if let Some(prev) = deck.shown_before(slide) {
            out.extend(morph_lines(prev, slide));
        }
    }
    out
}

/// `deck_read`'s answer within `budget` bytes. `slides` picks the slides
/// it covers (the first `FULL_MAX` with their shapes); without it, every
/// slide's overview from position `from`.
pub fn answer(
    path: &str,
    deck: &Deck,
    slides: Option<&str>,
    from: Option<usize>,
    budget: usize,
) -> Result<String, String> {
    let n = deck.slides.len();
    let chosen = match slides.map(str::trim).filter(|s| !s.is_empty()) {
        Some(spec) => Some(pick(spec, deck)?),
        None => None,
    };
    let start = from.unwrap_or(1);
    if chosen.is_none() && n > 0 && (start == 0 || start > n) {
        return Err(format!("overview_from={start}: the deck has slides 1-{n}"));
    }
    let mut t = format!(
        "{path}: {n} slide{}, {} × {} in.",
        if n == 1 { "" } else { "s" },
        inches(deck.w),
        inches(deck.h)
    );
    if deck.more > 0 {
        t.push_str(&format!(
            " Only the first {n} slides are read ({} more).",
            deck.more
        ));
    }
    t.push_str(" A slide is addressed by its id (slide 257, or slides=\"id:257\"), which stays when slides move; a shape by #id on its slide.\n\n");
    let list: Vec<usize> = chosen.clone().unwrap_or_else(|| (start..=n).collect());
    // Room for the paging line, the hint and the legend.
    let room = budget.saturating_sub(t.len() + 1_500);
    let mut used = 0;
    let mut shown = 0;
    let mut legend_keep = false;
    let mut legend_trigger = false;
    let mut cut_at = None;
    for (i, pos) in list.iter().enumerate() {
        let Some(slide) = deck.slides.get(pos - 1) else {
            continue;
        };
        let lines = if chosen.is_some() && i < FULL_MAX {
            full(deck, slide)
        } else {
            overview(slide)
        };
        let mut block = lines.join("\n");
        if used + block.len() > room {
            if shown > 0 {
                cut_at = Some(i);
                break;
            }
            // The first block alone is too large: it is cut to fit.
            block = bound(&block, room);
            block.truncate(block.trim_end().len());
        }
        legend_keep |= block.contains("\n  keep ");
        legend_trigger |= block.contains("\n  trigger ");
        used += block.len() + 1;
        shown += 1;
        t.push_str(&block);
        t.push('\n');
    }
    if let Some(i) = cut_at {
        let rest = &list[i..];
        let s = if rest.len() == 1 { "" } else { "s" };
        if chosen.is_some() {
            t.push_str(&format!(
                "\n{} more slide{s}: deck_read slides=\"{}\" (the first {FULL_MAX} of them with their shapes)\n",
                rest.len(),
                ranges(rest)
            ));
        } else {
            t.push_str(&format!(
                "\n{} more slide{s}: deck_read overview_from={}\n",
                rest.len(),
                rest[0]
            ));
        }
    }
    if let Some(c) = &chosen {
        if c.len() > FULL_MAX && shown > FULL_MAX {
            t.push_str(&format!(
                "\nShapes of the other {}: deck_read slides=\"{}\"\n",
                c.len() - FULL_MAX,
                ranges(&c[FULL_MAX..])
            ));
        }
    } else if n > 0 {
        t.push_str(&format!(
            "\nShapes, boxes and Morph pairs of a slide: deck_read slides=\"3\" or \"id:{}\" (up to {FULL_MAX} at once).\n",
            deck.slides[0].id
        ));
    }
    if deck
        .slides
        .iter()
        .any(|s| s.timeline.is_animated() || s.timeline.transition.is_some())
    {
        t.push_str("\nTimeline lines: \"N click\" plays on the Nth click, \"on-load\" when the slide appears; \"with\" starts with the effect before it, \"after\" when everything before it has ended (+ a delay); ¶ counts paragraphs from 1; a duration ends each effect; \"part\" is a part of the shape (a chart series, a diagram node).");
        if legend_keep {
            t.push_str(" \"keep step.index\" lines are PowerPoint effects the text doesn't spell out (class preset/subtype as PowerPoint numbers them), kept as they are.");
        }
        if legend_trigger {
            t.push_str(" \"trigger #id\" lines play when that shape is clicked.");
        }
        t.push('\n');
    }
    Ok(bound(&t, budget))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pptx, zip};

    fn corpus(name: &str) -> pptx::Deck {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/{name}.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = zip::Zip::open(&bytes).unwrap();
        pptx::read(&z, &bytes).unwrap()
    }

    #[test]
    fn slides_are_picked_by_position_or_id() {
        let d = corpus("transitions");
        assert_eq!(pick("2-4,9", &d).unwrap(), [2, 3, 4, 9]);
        assert_eq!(pick("id:257, 1", &d).unwrap(), [2, 1]);
        assert!(pick("id:999", &d).is_err());
        assert!(pick("0", &d).is_err());
        let e = pick("5-3", &d).unwrap_err();
        assert!(e.contains("give positions 1-9"), "{e}");
        assert!(pick(" , ", &d).unwrap_err().contains("picks no slide"));
        assert_eq!(ranges(&[3, 4, 5, 9, 11, 12]), "3-5,9,11-12");
    }

    #[test]
    fn a_repeated_id_is_addressed_by_id_and_name() {
        let raw = corpus("agent-written-raw");
        let s = &raw.slides[1];
        assert_eq!(s.id, 257);
        assert_eq!(repeated(s), [2]);
        assert_eq!(
            labels(s),
            ["#2 \"Same\" (1 of 2)", "#2 \"Same\" (2 of 2)", "#4"]
        );
        let text = full(&raw, s).join("\n");
        assert!(text.contains("  #2 \"Same\" (2 of 2) text"), "{text}");
        assert!(text.contains("  #4 \"Other\" text"), "{text}");
        assert!(text.contains("ids repeat here: 2"), "{text}");
        // PowerPoint repaired it on save: the later shape got id 3.
        let saved = corpus("agent-written");
        assert!(repeated(&saved.slides[1]).is_empty());
        assert_eq!(labels(&saved.slides[1]), ["#2", "#3", "#4"]);
        assert_eq!(saved.slides[1].id, 257);
    }

    #[test]
    fn the_inventory_says_what_each_shape_is_and_when_it_appears() {
        let d = corpus("paragraphs");
        let inv = inventory(&d.slides[1]);
        assert!(inv[0].starts_with("  #2 \"Body\" text "), "{inv:#?}");
        assert!(
            inv[0].ends_with("— appears click 1 ¶1-3, click 2 ¶4-5"),
            "{inv:#?}"
        );
        let d = corpus("objects");
        let inv = inventory(&d.slides[0]).join("\n");
        for want in [
            "#2 \"Pic\" picture",
            "#3 \"Table\" table",
            "#4 \"Chart\" chart",
            "#5 \"Group\" group",
            "    #6 \"Group left\"",
            "#8 \"Line\" line",
            "rot ",
        ] {
            assert!(inv.contains(want), "{want}\n{inv}");
        }
        let d = corpus("exits-emphasis");
        let inv = inventory(&d.slides[2]);
        assert!(
            inv[0].ends_with("— appears click 1; is emphasised click 2; leaves click 3"),
            "{inv:#?}"
        );
    }

    #[test]
    fn morph_pairs_by_bang_name_then_name_then_text() {
        let d = corpus("morph");
        let p = morph_pairs(&d.slides[0], &d.slides[1]);
        let names = |s: &Slide, i: usize| s.shapes[i].name.clone();
        let got: Vec<(String, Option<Rule>)> = p
            .pairs
            .iter()
            .map(|(_, c, r)| (names(&d.slides[1], *c), *r))
            .collect();
        assert!(
            got.contains(&("!!Hero".into(), Some(Rule::Bang))),
            "{got:?}"
        );
        assert!(
            got.contains(&("Box".into(), Some(Rule::SameName))),
            "{got:?}"
        );
        assert!(
            got.contains(&("Label".into(), Some(Rule::SameName))),
            "{got:?}"
        );
        assert_eq!(p.arrive.len(), 1);
        assert_eq!(names(&d.slides[1], p.arrive[0]), "Arrives");
        assert_eq!(names(&d.slides[0], p.leave[0]), "Leaves");
        let lines = morph_lines(&d.slides[0], &d.slides[1]).join("\n");
        assert!(lines.contains("rotated 0° → 45°"), "{lines}");
        assert!(lines.contains("text \"Alpha\" → \"Alpha beta\""), "{lines}");
        assert!(
            lines.contains("shape:ellipse") || lines.contains("text:ellipse"),
            "{lines}"
        );
        assert!(lines.contains("moved "), "{lines}");
        // Same kind and text, different names: likely.
        // Morph by word (slides 3, 4): same name, the text changes.
        let p = morph_pairs(&d.slides[2], &d.slides[3]);
        assert_eq!(p.pairs[0].2, Some(Rule::SameName));
        let mut b = d.slides[2].clone();
        b.shapes[0].name = "Renamed".into();
        let p = morph_pairs(&d.slides[2], &b);
        assert_eq!(p.pairs[0].2, Some(Rule::SameText));
    }

    #[test]
    fn a_long_deck_pages() {
        let mut d = corpus("transitions");
        let one = d.slides[0].clone();
        d.slides = (0..3000)
            .map(|i| {
                let mut s = one.clone();
                s.n = i + 1;
                s.id = 256 + i as u32;
                s.notes = "n".repeat(90);
                s
            })
            .collect();
        let t = answer("big.pptx", &d, None, None, ANSWER_MAX).unwrap();
        assert!(t.len() <= ANSWER_MAX, "{}", t.len());
        assert!(
            t.contains("more slides: deck_read overview_from="),
            "{}",
            &t[t.len() - 400..]
        );
    }

    #[test]
    fn the_triggers_deck_reads_as_documented() {
        let d = corpus("triggers");
        let t = answer("talk/triggers.pptx", &d, None, None, ANSWER_MAX).unwrap();
        assert!(
            t.starts_with("talk/triggers.pptx: 3 slides, 13.33 × 7.5 in."),
            "{t}"
        );
        assert!(t.contains("\nslide 256 · position 1 · layout \"Blank\"\n  1 click: fade-in #2 \"A\" 0.5s ; with: fade-in #3 \"B\" 0.5s ; after: fade-in #4 \"C\" 0.5s\n"), "{t}");
        assert!(t.contains("  transition: fade 2s after 3s\n"), "{t}");
        let full = answer("talk/triggers.pptx", &d, Some("id:257"), None, ANSWER_MAX).unwrap();
        assert!(full.contains("#2 \"OnLoad\" text "), "{full}");
        assert!(full.contains("— appears on load"), "{full}");
        eprintln!("{t}\n----\n{full}");
    }

    #[test]
    fn paging_continues_the_overview() {
        let mut d = corpus("transitions");
        let one = d.slides[0].clone();
        d.slides = (0..3000)
            .map(|i| {
                let mut s = one.clone();
                s.n = i + 1;
                s.id = 256 + i as u32;
                s.notes = "n".repeat(90);
                s
            })
            .collect();
        let t = answer("big.pptx", &d, None, None, ANSWER_MAX).unwrap();
        let from: usize = t
            .split("overview_from=")
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let next = answer("big.pptx", &d, None, Some(from), ANSWER_MAX).unwrap();
        assert!(
            next.contains(&format!("\nslide {} · position {from} ", 255 + from)),
            "{}",
            &next[..400]
        );
        assert!(!next.contains("shapes, back to front"));
        assert!(answer("big.pptx", &d, None, Some(9999), ANSWER_MAX).is_err());
    }

    #[test]
    fn huge_slides_stay_within_the_budget() {
        // 5,000 shapes with long names, and 2,000 effects.
        let mut d = corpus("triggers");
        let base = d.slides[0].shapes[0].clone();
        d.slides[0].shapes = (0..5000)
            .map(|i| {
                let mut s = base.clone();
                s.id = 2 + i;
                s.name = format!("{i} {}", "x".repeat(300));
                s.depth = i % 30;
                s
            })
            .collect();
        let mut text = String::from("1 click: appear #2");
        for i in 3..2002 {
            text.push_str(&format!(" ; with: fade-in #{i} 0.5s"));
        }
        for k in 2..120 {
            text.push_str(&format!("\n{k} click: appear #2"));
        }
        d.slides[0].timeline = timing::parse_text(&text).unwrap();
        let inv = inventory(&d.slides[0]);
        assert_eq!(inv.len(), SHAPES_MAX + 1);
        assert_eq!(inv[SHAPES_MAX], "  and 4800 more shapes");
        assert!(
            inv.iter().all(|l| l.len() < 900),
            "{}",
            inv.iter().map(|l| l.len()).max().unwrap()
        );
        assert!(inv.iter().all(|l| !l.starts_with(&" ".repeat(19))));
        let tl = timeline_lines(&d.slides[0]);
        assert_eq!(tl.len(), TIMELINE_LINES_MAX);
        assert!(tl.iter().all(|l| l.len() < 520));
        for spec in [None, Some("1"), Some("1-3")] {
            let t = answer("big.pptx", &d, spec, None, ANSWER_MAX).unwrap();
            assert!(t.len() <= ANSWER_MAX, "{spec:?}: {}", t.len());
        }
        let small = answer("big.pptx", &d, Some("1"), None, 20_000).unwrap();
        assert!(small.len() <= 20_000);
        eprintln!("{}", &small[small.len() - 900..]);
        assert!(
            small.contains("… cut here: "),
            "{}",
            &small[small.len() - 300..]
        );
    }

    #[test]
    fn morph_compares_with_the_previous_shown_slide() {
        let mut d = corpus("morph");
        // Slide 2 hidden: slide 3 (by word) compares with slide 1.
        d.slides[1].hidden = true;
        let t = full(&d, &d.slides[2]).join("\n");
        assert!(t.contains("morph from slide 256 (position 1)"), "{t}");
    }

    #[test]
    fn a_shape_without_a_preset_geometry_morphs_as_a_rectangle() {
        let d = corpus("morph");
        let mut prev = d.slides[0].clone();
        let cur = d.slides[1].clone();
        let b = prev.shapes.iter_mut().find(|s| s.name == "Box").unwrap();
        b.geom = None;
        let p = morph_pairs(&prev, &cur);
        assert!(
            p.pairs
                .iter()
                .any(|(_, c, r)| cur.shapes[*c].name == "Box" && *r == Some(Rule::SameName)),
            "{p:?}"
        );
    }
}
