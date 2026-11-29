//! `deck_read`'s answer, from the model alone (no LibreOffice): the deck,
//! each slide by its id with its title, layout, notes, transition and
//! timeline text; for chosen slides the shape inventory in z-order, and on
//! a Morph slide what pairs with the slide before and what changes. Pure.

use std::collections::HashMap;

use crate::color;
use crate::pptx::{Bullet, Deck, Para, Shape, Slide, EMU_IN};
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

/// Derived lines (what emphasis holds) shown per slide.
pub const HELD_LINES_MAX: usize = 40;

/// The slide's timeline as text to read, shape names from the slide, with
/// what emphasis holds after each step as derived lines (`= after click
/// 2: …`) under that step's lines. Derived lines are not timeline: the
/// reader skips them.
pub fn timeline_lines(slide: &Slide) -> Vec<String> {
    let mut lines = timing::render_display(
        &slide.timeline,
        &|id| slide.shape(id).map(|s| s.name.clone()),
        TIMELINE_LINES_MAX,
    );
    let held = held_lines(slide);
    let total: usize = held.iter().map(Vec::len).sum();
    if total == 0 || lines.last().is_some_and(|l| l.starts_with("… and ")) {
        return lines;
    }
    let mut budget = HELD_LINES_MAX;
    for (k, derived) in held.iter().enumerate().rev() {
        if derived.is_empty() {
            continue;
        }
        let head = if k == 0 {
            "on-load".to_string()
        } else {
            format!("{k} click")
        };
        let keep = format!("keep {k}.");
        let Some(at) = lines
            .iter()
            .rposition(|l| l.starts_with(&head) || l.starts_with(&keep))
        else {
            continue;
        };
        let take = derived.len().min(budget);
        budget -= take;
        let mut add: Vec<String> = derived[..take].to_vec();
        if take < derived.len() {
            add.push(format!(
                "= … and {} more held changes",
                derived.len() - take
            ));
        }
        lines.splice(at + 1..at + 1, add);
    }
    lines
}

fn trim_num(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    };
    if s == "-0" {
        "0".into()
    } else {
        s
    }
}

/// A word from the file as it is when it is a plain word (letters,
/// digits, `-` `_` `.` `#`, at most 40), else quoted and escaped: nothing a
/// deck says can break a line of an answer or pose as one.
pub fn plain_or_quoted(s: &str) -> String {
    let plain = !s.is_empty()
        && s.len() <= 40
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'#'));
    if plain {
        s.to_string()
    } else {
        quote(s)
    }
}

/// A colour as written, for people: `accent2`, `#C0504D`, `accent2 lumMod 75%`.
fn clr_name(c: &timing::Clr) -> String {
    let base = match c.ty.as_str() {
        "srgbClr" => format!("#{}", c.attr("val").unwrap_or("?")),
        "schemeClr" | "prstClr" | "sysClr" => c.attr("val").unwrap_or("?").to_string(),
        t => t.to_string(),
    };
    let base = plain_or_quoted(&base);
    let mods: Vec<String> = c
        .mods
        .iter()
        .map(
            |(n, v)| match v.as_deref().and_then(|v| v.parse::<f64>().ok()) {
                Some(v) if v.is_finite() => {
                    format!("{} {}%", plain_or_quoted(n), trim_num(v / 1000.0, 1))
                }
                _ => plain_or_quoted(n),
            },
        )
        .collect();
    if mods.is_empty() {
        base
    } else {
        format!("{base} {}", mods.join(" "))
    }
}

/// An `hsl`/`rgb` offset in words: `darker 25%, less saturated 13%`.
fn by_words(b: &timing::Clr) -> String {
    let v = |k: &str| b.attr(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    let mut w = Vec::new();
    if b.ty == "hsl" {
        let (h, sat, l) = (v("h") / 60000.0, v("s") / 1000.0, v("l") / 1000.0);
        if l != 0.0 {
            w.push(format!(
                "{} {}%",
                if l < 0.0 { "darker" } else { "lighter" },
                trim_num(l.abs(), 0)
            ));
        }
        if sat != 0.0 {
            w.push(format!(
                "{} saturated {}%",
                if sat < 0.0 { "less" } else { "more" },
                trim_num(sat.abs(), 0)
            ));
        }
        if h != 0.0 {
            w.push(format!(
                "hue {}{}°",
                if h < 0.0 { "-" } else { "+" },
                trim_num(h.abs(), 1)
            ));
        }
    } else {
        for k in ["r", "g", "b"] {
            if v(k) != 0.0 {
                w.push(format!("{k} {:+}%", trim_num(v(k) / 1000.0, 0)));
            }
        }
    }
    if w.is_empty() {
        "unchanged".into()
    } else {
        w.join(", ")
    }
}

/// One part's held colour in words, with the colour it lands on when the
/// slide's theme says: `fill → accent2 (#C0504D)`, `text #FFFFFF → #BFBFBF (darker 25%)`.
fn held_color_words(
    part: &str,
    h: &timing::HeldColor,
    drawn: Option<&timing::Clr>,
    slide: &Slide,
) -> String {
    let pal = &slide.palette;
    let hex = |c: color::Rgba| format!("#{}", color::hex(c));
    if h.on == Some(false) && h.to.is_none() && h.by.is_empty() {
        return format!("{part} off");
    }
    let mut s = String::from(part);
    if let Some(written) = &h.to {
        // R33: a held scheme colour is the plain scheme colour; say so when
        // the file asks for more, since PowerPoint shows it without.
        let to = color::held_to(written);
        s.push_str(&format!(" → {}", clr_name(&to)));
        if let Some(c) =
            color::resolve(&to, pal).filter(|_| to.ty != "srgbClr" || !to.mods.is_empty())
        {
            s.push_str(&format!(" ({})", hex(c)));
        }
        if to.mods.len() != written.mods.len() {
            s.push_str(&format!(
                ", not {}: PowerPoint holds a theme colour without its changes",
                clr_name(written)
            ));
        }
    }
    if !h.by.is_empty() {
        let words: Vec<String> = h.by.iter().map(|b| by_words(b)).collect();
        let from = match &h.to {
            Some(_) => None,
            None => drawn.and_then(|d| color::resolve(d, pal)),
        };
        match (from, color::held_color(from, h, pal)) {
            (Some(a), Some(b)) => s.push_str(&format!(
                " {} → {} ({})",
                hex(a),
                hex(b),
                words.join("; then ")
            )),
            (None, Some(b)) if h.to.is_some() => {
                s.push_str(&format!(" then {} = {}", words.join("; "), hex(b)))
            }
            _ => s.push_str(&format!(" {}", words.join("; then "))),
        }
    }
    s
}

/// What a state holds for one key, in words (empty when nothing).
fn held_words(st: &timing::State, key: &str, slide: &Slide) -> Vec<String> {
    let mut w = Vec::new();
    if let Some((x, y)) = st
        .scale
        .get(key)
        .filter(|(x, y)| !(x.is_finite() && y.is_finite()))
    {
        let _ = (x, y);
        w.push("holds a size that isn't a number (not drawn)".to_string());
    } else if let Some((x, y)) = st.scale.get(key) {
        if x == y {
            w.push(format!("stays {}%", trim_num(x * 100.0, 1)));
        } else {
            w.push(format!(
                "stays {}% wide, {}% high",
                trim_num(x * 100.0, 1),
                trim_num(y * 100.0, 1)
            ));
        }
    }
    if let Some(t) = st.turn.get(key) {
        if t.is_finite() {
            w.push(format!("turned {}°", trim_num(*t, 1)));
        } else {
            w.push("holds a turn that isn't a number (not drawn)".to_string());
        }
    }
    if let Some(o) = st.opacity.get(key) {
        if o.is_finite() {
            w.push(format!("{}% transparent", trim_num((1.0 - o) * 100.0, 1)));
        } else {
            w.push("holds a transparency that isn't a number (not drawn)".to_string());
        }
    }
    if let Some(c) = st.color.get(key) {
        let id: Option<u32> = key.split(':').next().and_then(|i| i.parse().ok());
        let shape = id.and_then(|i| slide.shape(i));
        let para: Option<usize> = key
            .split_once(":p")
            .and_then(|(_, r)| r.split('-').next()?.parse().ok());
        let run_clr = shape.and_then(|s| {
            let p = match para {
                Some(i) => s.paras.get(i),
                None => s.paras.iter().find(|p| !p.text().trim().is_empty()),
            }?;
            p.runs
                .iter()
                .find(|r| !r.text.trim().is_empty())?
                .clr
                .as_ref()
        });
        for (part, h) in c.parts() {
            let Some(h) = h else { continue };
            let drawn = match part {
                "fill" => shape.and_then(|s| s.fill_clr.as_ref()),
                "line" => shape.and_then(|s| s.line_clr.as_ref()),
                _ => run_clr,
            };
            w.push(held_color_words(part, h, drawn, slide));
        }
    }
    w
}

/// `#4 "Chart"`, `#7 ¶2`, `#5 box` for a target key.
fn key_label(slide: &Slide, key: &str) -> String {
    let (id, rest) = key.split_once(':').unwrap_or((key, ""));
    let name = id
        .parse::<u32>()
        .ok()
        .and_then(|i| slide.shape(i))
        .filter(|s| !s.name.is_empty())
        .map(|s| format!(" {}", quote(&s.name)))
        .unwrap_or_default();
    let part = if rest == "bg" {
        " box".to_string()
    } else if let Some(r) = rest.strip_prefix('p') {
        let span: Vec<u32> = r
            .split('-')
            .filter_map(|v| v.parse::<u32>().ok())
            .map(|v| v + 1)
            .collect();
        match span.as_slice() {
            [a, b] if a == b => format!(" ¶{a}"),
            [a, b] => format!(" ¶{a}-{b}"),
            _ => String::new(),
        }
    } else {
        String::new()
    };
    format!("#{id}{name}{part}")
}

/// Held keys in reading order: by shape id, the shape, its box, then its
/// paragraphs by number.
fn key_order(key: &str) -> (u64, u8, u64) {
    let (id, rest) = key.split_once(':').unwrap_or((key, ""));
    let id = id.parse().unwrap_or(u64::MAX);
    match rest {
        "" => (id, 0, 0),
        "bg" => (id, 1, 0),
        r => (
            id,
            2,
            r.strip_prefix('p')
                .and_then(|r| r.split('-').next()?.parse().ok())
                .unwrap_or(u64::MAX),
        ),
    }
}

/// (key, words) in reading order with neighbouring paragraphs that hold
/// the same folded into one range key (`7:p0-3`): the state keeps a change
/// on a range per paragraph (R31), the reader wants it once.
fn fold_paras(mut items: Vec<(String, String)>) -> Vec<(String, String)> {
    items.sort_by_key(|(k, _)| key_order(k));
    // (key, words, the paragraph range it stands for: id, first, last).
    type Run = (String, String, Option<(u64, u64, u64)>);
    let mut out: Vec<Run> = Vec::new();
    for (k, w) in items {
        let (id, kind, n) = key_order(&k);
        if kind == 2 && n != u64::MAX {
            if let Some((_, lw, Some((lid, _, b)))) = out.last_mut() {
                if *lid == id && *b + 1 == n && *lw == w {
                    *b = n;
                    continue;
                }
            }
            out.push((k, w, Some((id, n, n))));
        } else {
            out.push((k, w, None));
        }
    }
    out.into_iter()
        .map(|(k, w, r)| match r {
            Some((id, a, b)) if a != b => (format!("{id}:p{a}-{b}"), w),
            _ => (k, w),
        })
        .collect()
}

/// Per step, the derived lines saying what emphasis holds once it has
/// played: one line per target whose held values changed in it, with all
/// it holds then.
pub fn held_lines(slide: &Slide) -> Vec<Vec<String>> {
    let states = slide.states();
    let empty = timing::State::default();
    let mut out = Vec::new();
    for (k, st) in states.iter().enumerate() {
        let prev = if k == 0 { &empty } else { &states[k - 1] };
        let mut keys: Vec<&String> = st
            .scale
            .keys()
            .chain(st.turn.keys())
            .chain(st.opacity.keys())
            .chain(st.color.keys())
            .chain(prev.scale.keys())
            .chain(prev.turn.keys())
            .chain(prev.opacity.keys())
            .chain(prev.color.keys())
            .collect();
        keys.sort();
        keys.dedup();
        let when = if k == 0 {
            "on load".to_string()
        } else {
            format!("after click {k}")
        };
        let mut changed = Vec::new();
        for key in keys {
            let differs = st.scale.get(key) != prev.scale.get(key)
                || st.turn.get(key) != prev.turn.get(key)
                || st.opacity.get(key) != prev.opacity.get(key)
                || st.color.get(key) != prev.color.get(key);
            if !differs {
                continue;
            }
            let w = held_words(st, key, slide);
            let what = if w.is_empty() {
                "back as drawn".to_string()
            } else {
                w.join(" · ")
            };
            changed.push((key.clone(), what));
        }
        let lines = fold_paras(changed)
            .into_iter()
            // Bounded, as every display line is.
            .map(|(key, what)| {
                excerpt(&format!("= {when}: {} {what}", key_label(slide, &key)), 400)
            })
            .collect();
        out.push(lines);
    }
    out
}

/// What a shape holds at the end of its slide's builds, and since which
/// click: `holds 225% · turned 90° from click 8`; a paragraph's colour
/// too (`¶2 text → accent2 from click 7`).
pub fn held_note(slide: &Slide, id: u32) -> Option<String> {
    let states = slide.states();
    let last = states.last()?;
    let own = id.to_string();
    let pre = format!("{id}:");
    let mut keys: Vec<&String> = last
        .scale
        .keys()
        .chain(last.turn.keys())
        .chain(last.opacity.keys())
        .chain(last.color.keys())
        .filter(|k| **k == own || k.starts_with(&pre))
        .collect();
    keys.sort();
    keys.dedup();
    let mut items = Vec::new();
    for key in keys {
        let w = held_words(last, key, slide);
        if w.is_empty() {
            continue;
        }
        let get = |s: &timing::State| {
            (
                s.scale.get(key).copied(),
                s.turn.get(key).copied(),
                s.opacity.get(key).copied(),
                s.color.get(key).cloned(),
            )
        };
        let since = (1..states.len())
            .rev()
            .find(|k| get(&states[*k]) != get(&states[k - 1]))
            .unwrap_or(0);
        let what = w
            .iter()
            .map(|x| x.strip_prefix("stays ").unwrap_or(x).to_string())
            .collect::<Vec<_>>()
            .join(" · ");
        items.push((
            key.clone(),
            format!(
                "{what} {}",
                if since == 0 {
                    "from the start".to_string()
                } else {
                    format!("from click {since}")
                }
            ),
        ));
    }
    let mut parts = Vec::new();
    for (key, what) in fold_paras(items) {
        let label = key_label(slide, &key);
        let sub = label.split_once(' ').filter(|_| key != own).map(|(_, r)| r);
        let sub = sub.and_then(|r| {
            r.rsplit_once(' ')
                .map(|(_, p)| p.to_string())
                .or(Some(r.to_string()))
        });
        parts.push(format!(
            "{}{what}",
            sub.map(|p| format!("{p} ")).unwrap_or_default()
        ));
    }
    (!parts.is_empty()).then(|| format!("holds {}", parts.join(", ")))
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
        if list.last() == Some(&(when.clone(), para, bg)) {
            return;
        }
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

/// Where a shape's paths leave it once the slide's builds have played: an
/// offset from where it is laid out, as the path that ends last says (R18:
/// each path starts from the layout place, so a second one replaces the
/// first rather than adding to it). An offset that isn't a number, or is
/// more than ten slide sizes, is said in fixed words.
fn path_note(slide: &Slide, id: u32) -> Option<String> {
    let states = slide.states();
    let (x, y) = *states.last()?.moved.get(&id.to_string())?;
    Some(path_words(x, y))
}

/// Ten slide sizes: past this a picture draws the shape no further.
const PATH_FAR: f64 = 10.0;

fn path_words(x: f64, y: f64) -> String {
    if !(x.is_finite() && y.is_finite()) {
        return "ends at a place that isn't a number (not drawn)".into();
    }
    if x.abs() > PATH_FAR || y.abs() > PATH_FAR {
        return "ends more than ten slide sizes from where it is laid out".into();
    }
    let pct = |v: f64| trim_num((v.abs() * 100.0 * 10.0).round() / 10.0, 1);
    let across = (pct(x) != "0").then(|| {
        format!(
            "{}% of the slide's width to the {} of",
            pct(x),
            if x > 0.0 { "right" } else { "left" }
        )
    });
    let down = |whose: &str| {
        (pct(y) != "0").then(|| {
            format!(
                "{}% of {whose} height {}",
                pct(y),
                if y > 0.0 { "below" } else { "above" }
            )
        })
    };
    match (across, down("its")) {
        (Some(a), Some(d)) => format!("ends {a}, and {d}, where it is laid out"),
        (Some(a), None) => format!("ends {a} where it is laid out"),
        (None, Some(_)) => format!(
            "ends {} where it is laid out",
            down("the slide's").unwrap_or_default()
        ),
        (None, None) => "ends where it is laid out".into(),
    }
}

/// Shape lines listed per slide.
pub const SHAPES_MAX: usize = 200;
/// Paragraph lines listed per shape, and per slide.
pub const PARA_LINES_MAX: usize = 12;
pub const SLIDE_PARA_LINES_MAX: usize = 60;
/// A paragraph line quotes this many characters of its text.
pub const PARA_TEXT_MAX: usize = 160;

/// A paragraph's bullet in words: `no bullet`, `bullet •`, `numbered`,
/// with `(layout)` when it is inherited, not set on the paragraph.
pub fn bullet_words(p: &Para) -> String {
    let w = match &p.bullet {
        Bullet::None => return "no bullet".into(),
        Bullet::Char(c) => format!("bullet {}", plain_or_quoted_char(c)),
        Bullet::Number(t) if t == "arabicPeriod" => "numbered".into(),
        Bullet::Number(t) => format!("numbered {}", plain_or_quoted(t)),
        Bullet::Picture => "picture bullet".into(),
    };
    if p.bullet_own {
        w
    } else {
        format!("{w} (layout)")
    }
}

/// A bullet character as it is when it is one printable character, else
/// quoted.
fn plain_or_quoted_char(c: &str) -> String {
    let mut it = c.chars();
    match (it.next(), it.next()) {
        (Some(ch), None) if !ch.is_control() && !ch.is_whitespace() && ch != '"' => c.to_string(),
        _ => quote(c),
    }
}

/// One property of a paragraph's runs: the value when they agree, else
/// `mixed`; None when it has no runs.
fn agreed<T: PartialEq>(p: &Para, f: impl Fn(&crate::pptx::Run) -> T) -> Option<Result<T, ()>> {
    let mut it = p.runs.iter().filter(|r| r.text != "\n");
    let first = f(it.next()?);
    if it.all(|r| f(r) == first) {
        Some(Ok(first))
    } else {
        Some(Err(()))
    }
}

/// A run's colour in words: a theme colour's name, else `#RRGGBB`.
fn run_colour(r: &crate::pptx::Run) -> String {
    match &r.clr {
        Some(c) if c.ty == "schemeClr" && c.mods.is_empty() => {
            plain_or_quoted(c.attr("val").unwrap_or("?"))
        }
        _ => match r.color {
            Some(c) => format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2),
            None => "?".into(),
        },
    }
}

/// What a paragraph looks like, in `deck_read`'s words: bullet, level
/// (when not the first), alignment (when not left), size, bold, italic,
/// underline (when on), colour; `mixed` where its runs differ.
pub fn para_words(p: &Para) -> String {
    let mut w = vec![bullet_words(p)];
    if p.level > 0 {
        w.push(format!("level {}", p.level));
    }
    match p.align.as_str() {
        "l" => {}
        "ctr" => w.push("center".into()),
        "r" => w.push("right".into()),
        "just" => w.push("justify".into()),
        a => w.push(format!("align {}", plain_or_quoted(a))),
    }
    match agreed(p, |r| (r.size * 10.0).round() as i64) {
        Some(Ok(sz)) => w.push(format!("{} pt", trim_num(sz as f64 / 10.0, 1))),
        Some(Err(())) => w.push("size mixed".into()),
        None => {}
    }
    for (name, f) in [
        (
            "bold",
            (|r: &crate::pptx::Run| r.bold) as fn(&crate::pptx::Run) -> bool,
        ),
        ("italic", |r| r.italic),
        ("underline", |r| r.underline),
    ] {
        match agreed(p, f) {
            Some(Ok(true)) => w.push(name.into()),
            Some(Err(())) => w.push(format!("{name} mixed")),
            _ => {}
        }
    }
    match agreed(p, run_colour) {
        Some(Ok(c)) => w.push(c),
        Some(Err(())) => w.push("colour mixed".into()),
        None => {}
    }
    w.join(" · ")
}

/// A paragraph worth a line of its own: one that sets its bullet or its
/// alignment, is not on the first level, or has a run it makes bold,
/// italic or underlined.
fn para_says_more(p: &Para) -> bool {
    p.bullet_own || p.level > 0 || p.own_look
}

/// A body-like placeholder: where whether its text has bullets matters.
fn body_like(s: &Shape) -> bool {
    matches!(s.ph.as_deref(), Some("body" | "obj" | "subTitle"))
}

/// `    ¶2 "text" · bullet • (layout) · level 1 · 18 pt · bold · accent1`,
/// one per paragraph of a text shape that has more than one, or one worth
/// saying more of; `room` is the slide's lines left.
pub fn para_lines(s: &Shape, room: &mut usize) -> Vec<String> {
    let mut out = Vec::new();
    if s.paras.is_empty() || (s.paras.len() == 1 && !para_says_more(&s.paras[0])) {
        return out;
    }
    let pad = "  ".repeat(s.depth.min(8) as usize + 2);
    for (i, p) in s.paras.iter().enumerate() {
        if *room == 0 || i >= PARA_LINES_MAX {
            let left = s.paras.len() - i;
            out.push(format!(
                "{pad}… and {left} more paragraph{}",
                if left == 1 { "" } else { "s" }
            ));
            break;
        }
        *room -= 1;
        let text = p.text();
        let t = if text.trim().is_empty() {
            "(empty)".to_string()
        } else {
            timing::quote(&excerpt(&text, PARA_TEXT_MAX))
        };
        out.push(format!("{pad}¶{} {t} · {}", i + 1, para_words(p)));
    }
    out
}

/// One line per shape, back to front; group children indented under it.
pub fn inventory(slide: &Slide) -> Vec<String> {
    let labels = labels(slide);
    let mut out = Vec::new();
    let mut room = SLIDE_PARA_LINES_MAX;
    for (i, s) in slide.shapes.iter().enumerate().take(SHAPES_MAX) {
        let mut l = format!(
            "{}{} {}",
            "  ".repeat(s.depth.min(8) as usize + 1),
            named(slide, &labels, i),
            s.what()
        );
        if let Some(ph) = &s.ph {
            l.push_str(&format!(" ph:{}", plain_or_quoted(&excerpt(ph, 20))));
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
        let paras = if s.has_text() {
            para_lines(s, &mut room)
        } else {
            Vec::new()
        };
        if paras.is_empty() && body_like(s) && s.has_text() {
            if let Some(p) = s.paras.first() {
                l.push_str(&format!(" · {}", bullet_words(p)));
            }
        }
        let mut ev = events(&slide.timeline, s.id);
        if let Some(m) = path_note(slide, s.id) {
            if !ev.is_empty() {
                ev.push_str("; ");
            }
            ev.push_str(&m);
        }
        if let Some(h) = held_note(slide, s.id) {
            if !ev.is_empty() {
                ev.push_str("; ");
            }
            ev.push_str(&h);
        }
        if !ev.is_empty() {
            l.push_str(" — ");
            l.push_str(&excerpt(&ev, 300));
        }
        out.push(l);
        out.extend(paras);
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
    let mut legend_held = false;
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
        legend_held |= block.contains("\n  = ");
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
        if legend_held {
            t.push_str(" Lines starting \"=\" are derived, not timeline: what emphasis holds once that click has played (PowerPoint keeps a grow, a turn, transparency and colours until the slide is left), with all the shape holds then.");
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

    #[test]
    fn what_emphasis_holds_is_said_after_its_click_and_never_read_back() {
        let d = corpus("emphasis");
        let t = answer("e.pptx", &d, Some("1-4"), None, ANSWER_MAX).unwrap();
        if std::env::var("SHOW").is_ok() {
            println!("{t}");
        }
        for want in [
            "  = after click 1: #2 \"GrowTwice\" stays 150%\n",
            "  = after click 2: #2 \"GrowTwice\" stays 225%\n",
            "  = after click 4: #3 \"GrowShrink\" stays 50%\n",
            "  = after click 6: #5 \"Tilted\" turned 90°\n",
            "  = after click 1: #2 \"FillSolid\" fill → accent2 (#C0504D)\n",
            "  = after click 6: #7 \"FontParagraphs\" ¶1 text → accent2 (#C0504D)\n",
            "  = after click 6: #7 \"Transparency\" 50% transparent\n",
            "Lines starting \"=\" are derived",
        ] {
            assert!(t.contains(want), "{want}\n{t}");
        }
        // A pulse plays back: nothing held, no line.
        assert!(!t.contains("#6 \"Pulse\" stays"), "{t}");
        // A colour change on a gradient starts from its first stop (it turns solid).
        assert!(
            t.contains(
                "#2 \"Darken\" fill #3F7FCE → #254367 (darker 25%, less saturated 13%) · line #"
            ),
            "{t}"
        );
        // The inventory says what each shape ends with.
        assert!(t.contains("holds 225% from click 2"), "{t}");
        // The derived lines are skipped when the text is read back.
        for s in &d.slides {
            let lines = timeline_lines(s);
            let plain = timing::render(&s.timeline, &|id| s.shape(id).map(|x| x.name.clone()));
            let back = timing::parse_text(&lines.join("\n")).unwrap();
            assert_eq!(
                timing::render(&back, &|id| s.shape(id).map(|x| x.name.clone())),
                plain
            );
        }
    }

    /// R33's exception in the derived lines: a held scheme colour with
    /// modifiers is named as the plain scheme colour PowerPoint shows; an
    /// sRGB colour's shade is taken.
    #[test]
    fn a_held_theme_colour_is_named_without_its_changes() {
        let d = corpus("colours");
        let t = answer("c.pptx", &d, None, None, ANSWER_MAX).unwrap();
        if std::env::var("SHOW").is_ok() {
            println!("{t}");
        }
        assert!(
            t.contains("fill → accent2 (#C0504D), not accent2 tint 40%: PowerPoint holds a theme colour without its changes"),
            "{t}"
        );
        assert!(t.contains("fill → #00A000 shade 50% (#007400)"), "{t}");
        assert!(!t.contains("→ accent2 tint 40% ("), "{t}");
    }

    /// A colour value from the file can't break a derived line or pose as
    /// a timeline step.
    #[test]
    fn a_hostile_colour_name_stays_on_its_line() {
        let mut d = corpus("emphasis");
        let s = &mut d.slides[1];
        s.states_cache = Default::default();
        for b in s.timeline.steps[1][0].bhv.iter_mut() {
            if let timing::BKind::Color { to: Some(c), .. } = &mut b.kind {
                std::sync::Arc::make_mut(c).attrs =
                    vec![("val".into(), "accent2\n2 click: appear #9 \"Fake\"".into())];
            }
        }
        let lines = timeline_lines(s);
        assert!(lines.iter().all(|l| !l.contains('\n')), "{lines:?}");
        let held = lines
            .iter()
            .find(|l| l.starts_with("= after click 1"))
            .unwrap();
        assert!(held.contains(r#"fill → "accent2\n2 click"#), "{held}");
        assert!(!lines.iter().any(|l| l.starts_with("2 click: appear #9")));
    }

    /// R31/R32 in the derived lines: a split box's whole holds on its body
    /// (`box`), its paragraphs' changes fold into one range where they hold
    /// the same, and a font colour on its whole holds nothing.
    #[test]
    fn held_lines_fold_paragraphs_and_name_a_split_boxs_body() {
        let d = corpus("order");
        let s2 = held_lines(&d.slides[1]);
        let all2 = s2.concat().join("\n");
        assert!(
            all2.contains(r#"= after click 12: #4 "GrowParaThenBox" box stays 225%"#),
            "{all2}"
        );
        assert!(!all2.contains(r#"#4 "GrowParaThenBox" stays"#), "{all2}");
        let s1 = held_lines(&d.slides[0]);
        // Click 3 is a font colour on the whole box: nothing changes.
        assert!(s1[3].is_empty(), "{:?}", s1[3]);
        assert_eq!(s1[2].len(), 1);
        assert!(s1[2][0].contains("¶2 text →"), "{:?}", s1[2]);
        // Two paragraphs holding the same fold into one range.
        let items = vec![
            ("7:p1-1".to_string(), "x".to_string()),
            ("7:p0-0".to_string(), "x".to_string()),
            ("7:p10-10".to_string(), "x".to_string()),
            ("7:p2-2".to_string(), "y".to_string()),
            ("7".to_string(), "z".to_string()),
        ];
        assert_eq!(
            fold_paras(items),
            [
                ("7".to_string(), "z".to_string()),
                ("7:p0-1".to_string(), "x".to_string()),
                ("7:p2-2".to_string(), "y".to_string()),
                ("7:p10-10".to_string(), "x".to_string()),
            ]
        );
        let note = held_note(&d.slides[1], 4).unwrap();
        assert_eq!(
            note,
            "holds box 225% from click 12, ¶1 150% from click 10, ¶2 150% from click 11"
        );
    }

    /// R18 in the shape lines: where the last path leaves a shape, from
    /// its layout place (a second path replaces the first).
    #[test]
    fn a_shapes_paths_end_from_its_layout_place() {
        let d = corpus("order");
        let inv = inventory(&d.slides[2]).join("\n");
        assert!(
            inv.contains(r#"#2 "Chained" text 0.5,1.2 5.75×2.2in "Chained" — moves click 1, click 2; ends 25% of the slide's width to the right of, and 25% of its height below, where it is laid out"#),
            "{inv}"
        );
        assert!(
            inv.contains(
                "moves click 3, click 4; ends 25% of the slide's height below where it is laid out"
            ),
            "{inv}"
        );
        let inv = inventory(&corpus("paths").slides[1]).join("\n");
        assert!(
            inv.contains("ends 25% of the slide's height below where it is laid out"),
            "{inv}"
        );
        // Nothing a path says prints as a number it isn't.
        assert_eq!(
            path_words(f64::INFINITY, 0.0),
            "ends at a place that isn't a number (not drawn)"
        );
        assert_eq!(
            path_words(f64::NAN, 0.25),
            "ends at a place that isn't a number (not drawn)"
        );
        assert_eq!(
            path_words(1e298, 0.0),
            "ends more than ten slide sizes from where it is laid out"
        );
        assert_eq!(
            path_words(-0.5, 0.0),
            "ends 50% of the slide's width to the left of where it is laid out"
        );
        assert_eq!(
            path_words(0.0, -0.1),
            "ends 10% of the slide's height above where it is laid out"
        );
        assert_eq!(path_words(0.0001, 0.0), "ends where it is laid out");
    }
}

#[cfg(test)]
mod para_probe {
    use super::*;
    use crate::{pptx, zip};
    #[test]
    #[ignore]
    fn probe_para_lines() {
        for f in [
            "tests/fixtures/timing/decks/paragraphs.pptx",
            "themes/out/academic-sample.pptx",
        ] {
            let bytes = std::fs::read(format!("{}/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let z = zip::Zip::open(&bytes).unwrap();
            let d = pptx::read(&z, &bytes).unwrap();
            for s in d.slides.iter().take(4) {
                println!("--- {f} slide {}", s.id);
                println!("{}", inventory(s).join("\n"));
            }
        }
    }
}
