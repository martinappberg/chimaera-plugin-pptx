//! `deck_read`'s answer, from the model alone (no LibreOffice): the deck,
//! each slide by its id with its title, layout, notes, transition and
//! timeline text; for chosen slides the shape inventory in z-order, and on
//! a Morph slide what pairs with the slide before and what changes. Pure.

use std::collections::HashMap;

use crate::color;
use crate::pptx::{Bullet, Deck, Para, Shape, Slide, EMU_IN};
use crate::timing::{self, morph, Target, Timeline};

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
    let ids: Vec<u32> = deck.slides.iter().map(|s| s.id).collect();
    pick_in(spec, &ids)
}

/// `pick` among slides known by their ids alone, in the deck's order.
pub fn pick_in(spec: &str, ids: &[u32]) -> Result<Vec<usize>, String> {
    let n = ids.len();
    let valid = format!(
        "give positions 1-{n} (\"3\", \"2-5,9\") or slide ids (\"id:{}\")",
        ids.first().copied().unwrap_or(256)
    );
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if let Some(id) = part.strip_prefix("id:") {
            let id: u32 = id
                .trim()
                .parse()
                .map_err(|_| format!("{part}: a slide id is a number; {valid}"))?;
            let pos = ids
                .iter()
                .position(|s| *s == id)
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
/// How the two closing lines that ask for a render begin (`deck_edit` after
/// a write, `check_deck` of a file changed since the session's render).
pub const RENDER_LINES: [&str; 2] = [
    "Not rendered since this change: ",
    "The file changed since you last rendered it: ",
];

/// The start of the Undo line a `deck_edit` answer ends with (before its
/// render line): kept by `bound_end` too.
pub const UNDO_LINE: &str = "Undo: deck_edit ";

/// `bound`, but an answer whose last lines ask for a render, or give the
/// Undo line, keeps them: they are what an agent must not lose to a long
/// answer.
pub fn bound_end(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let kept_last =
        |l: &str| RENDER_LINES.iter().any(|m| l.starts_with(m)) || l.starts_with(UNDO_LINE);
    let mut rest = text.trim_end_matches('\n');
    let mut tail: Vec<&str> = Vec::new();
    while tail.len() < 2 {
        match rest.rsplit_once('\n') {
            Some((r, last)) if kept_last(last) => {
                tail.insert(0, last);
                rest = r;
            }
            _ => break,
        }
    }
    if tail.is_empty() {
        return bound(text, max);
    }
    let room: usize = tail.iter().map(|l| l.len() + 2).sum();
    let mut t = bound(rest, max.saturating_sub(room));
    if !t.ends_with('\n') {
        t.push('\n');
    }
    for l in tail {
        t.push_str(l);
        t.push('\n');
    }
    t
}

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
/// with `(layout)` when it is inherited from the layout's or master's
/// placeholder, `(inherited)` when it comes from elsewhere (the shape's
/// own list style, the master's text styles, the presentation's defaults).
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
    } else if p.bullet_from_placeholder {
        format!("{w} (layout)")
    } else {
        format!("{w} (inherited)")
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

/// Link lines listed per shape, and per slide; a link's target is quoted
/// at most this many characters.
pub const LINK_LINES_MAX: usize = 8;
pub const SLIDE_LINK_LINES_MAX: usize = 40;
pub const LINK_SHOWN_MAX: usize = 120;

/// What a link does, in words: `link "https://…"`, `mail link
/// "mailto:…"`, `jumps to the next slide`, `link to a file or program
/// "…"`, `action "ppaction://…"`; `on hover:` in front of a hover link.
/// Every target is quoted and escaped, cut at `LINK_SHOWN_MAX`.
pub fn link_words(l: &crate::pptx::Link) -> String {
    let q = |t: &str| quote(&excerpt(t, LINK_SHOWN_MAX));
    let action = l.action.as_deref().map(str::trim).unwrap_or("");
    let low = action.to_ascii_lowercase();
    let target = l.rel.as_ref().map(|(_, t, _)| t.as_str());
    let w = if low.starts_with("ppaction://hlinksldjump") {
        match target {
            Some(t) => format!(
                "jumps to another slide ({})",
                q(t.rsplit('/').next().unwrap_or(t))
            ),
            None => "jumps to another slide".into(),
        }
    } else if let Some(jump) = low.strip_prefix("ppaction://hlinkshowjump?jump=") {
        match jump {
            "nextslide" => "jumps to the next slide".into(),
            "previousslide" => "jumps to the previous slide".into(),
            "firstslide" => "jumps to the first slide".into(),
            "lastslide" => "jumps to the last slide".into(),
            "lastslideviewed" => "jumps to the last slide viewed".into(),
            "endshow" => "ends the show".into(),
            _ => format!("action {}", q(action)),
        }
    } else if !action.is_empty() {
        match target {
            Some(t) => format!("action {} to {}", q(action), q(t)),
            None => format!("action {}", q(action)),
        }
    } else if l.missing {
        "link (its relationship is missing)".into()
    } else {
        match &l.rel {
            Some((_, t, true)) => {
                let tl = t.trim().to_ascii_lowercase();
                if tl.starts_with("http://") || tl.starts_with("https://") {
                    format!("link {}", q(t))
                } else if tl.starts_with("mailto:") {
                    format!("mail link {}", q(t))
                } else {
                    format!("link to a file or program {}", q(t))
                }
            }
            Some((_, t, false)) => format!("link to {} in the deck", q(t)),
            None => "link".into(),
        }
    };
    if l.hover {
        format!("on hover: {w}")
    } else {
        w
    }
}

/// The lines of the links on a shape's words, under its paragraph lines:
/// `    ¶2 "words" link "https://…"`; `room` is the slide's lines left.
pub fn link_lines(s: &Shape, room: &mut usize) -> Vec<String> {
    let pad = "  ".repeat(s.depth.min(8) as usize + 2);
    let words: Vec<&crate::pptx::Link> = s.links.iter().filter(|l| l.para.is_some()).collect();
    let mut out = Vec::new();
    let total = words.len() + s.links_more;
    for (i, l) in words.iter().enumerate() {
        if *room == 0 || i >= LINK_LINES_MAX {
            break;
        }
        *room -= 1;
        let cell = l
            .cell
            .map(|(r, c)| format!("cell {r},{c} "))
            .unwrap_or_default();
        out.push(format!(
            "{pad}{cell}¶{} {} {}",
            l.para.map_or(0, |p| p + 1),
            quote(&excerpt(&l.text, TEXT_MAX)),
            link_words(l)
        ));
    }
    let left = total - out.len();
    if left > 0 {
        out.push(format!(
            "{pad}… and {left} more link{}",
            if left == 1 { "" } else { "s" }
        ));
    }
    out
}

/// Objects of one group listed before the rest are summed up.
pub const GROUP_SHOWN: usize = 24;

/// One line per shape, back to front; group children indented under it.
pub fn inventory(slide: &Slide) -> Vec<String> {
    inventory_of(slide, None)
}

/// As `inventory`, with the group `open` (a shape id) listed whole. A
/// group of more than `GROUP_SHOWN` objects (an SVG placed as shapes) is
/// otherwise listed by what it directly holds, with a count, so one large
/// figure does not push the slide's other shapes off the list.
pub fn inventory_of(slide: &Slide, open: Option<u32>) -> Vec<String> {
    let labels = labels(slide);
    // Paragraph lines left on this slide (`para_lines`), and link lines.
    let mut room = SLIDE_PARA_LINES_MAX;
    let mut link_room = SLIDE_LINK_LINES_MAX;
    // A shape's line, and the lines of its paragraphs under it.
    let mut line = |i: usize| -> (String, Vec<String>) {
        let Some(s) = slide.shapes.get(i) else {
            return (String::new(), Vec::new());
        };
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
        if let Some(icon) = &s.icon {
            l.push_str(&format!(" icon:{icon}"));
        }
        for k in s.links.iter().filter(|k| k.para.is_none()) {
            l.push_str(&format!(" · {}", link_words(k)));
        }
        let mut paras = paras;
        paras.extend(link_lines(s, &mut link_room));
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
        (l, paras)
    };
    // The index after a group's last descendant.
    let end_of = |i: usize| -> usize {
        let d = slide.shapes.get(i).map_or(0, |s| s.depth);
        (i + 1..slide.shapes.len())
            .find(|j| slide.shapes.get(*j).is_some_and(|s| s.depth <= d))
            .unwrap_or(slide.shapes.len())
    };
    // The group asked for is listed whole, and so is every group around it
    // (or a large group inside a large group could never be reached).
    let opened = open.and_then(|id| {
        slide
            .shapes
            .iter()
            .position(|s| s.elem == "grpSp" && s.id == id)
    });
    let mut out = Vec::new();
    let mut listed = 0usize;
    // Shape lines written: paragraph lines have their own bound (`room`).
    let mut shape_lines = 0usize;
    let mut i = 0usize;
    while shape_lines < SHAPES_MAX {
        let Some(s) = slide.shapes.get(i) else {
            break;
        };
        let (l, paras) = line(i);
        out.push(l);
        out.extend(paras);
        shape_lines += 1;
        listed += 1;
        let end = if s.elem == "grpSp" { end_of(i) } else { i + 1 };
        let inside = end - i - 1;
        let is_open = opened.is_some_and(|o| i <= o && o < end);
        if inside > GROUP_SHOWN && !is_open {
            let indent = "  ".repeat(s.depth.min(8) as usize + 2);
            let mut shown = 0usize;
            let mut j = i + 1;
            while let Some(c) = slide.shapes.get(j).filter(|_| j < end) {
                let c_end = if c.elem == "grpSp" { end_of(j) } else { j + 1 };
                if shown < GROUP_SHOWN {
                    let (mut l, paras) = line(j);
                    if c_end - j > 1 {
                        l.push_str(&format!(" ({} objects inside)", c_end - j - 1));
                    }
                    out.push(l);
                    out.extend(paras);
                    shape_lines += 1;
                    shown += 1;
                }
                j = c_end;
            }
            out.push(format!(
                "{indent}… #{} holds {inside} objects; its first {shown} direct ones are listed. Add \"group\": {} to list them all.",
                s.id, s.id
            ));
            shape_lines += 1;
            listed += inside;
            i = end;
            continue;
        }
        i += 1;
    }
    if listed < slide.shapes.len() {
        out.push(format!("  and {} more shapes", slide.shapes.len() - listed));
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

/// One side of a Morph pair: the shape's place in its slide's `shapes`
/// when the slide lists it there, and its id as written.
pub type Who = (Option<usize>, String);

/// Morph's pairs between the slide shown before and this one: the timing
/// contract's R34 (`timing::morph`), the rule Chimaera's viewer plays.
#[derive(Debug, Default)]
pub struct Pairing {
    /// (on the slide before, on this slide, the pass that paired them), in
    /// this slide's draw order.
    pub pairs: Vec<(Who, Who, morph::Rule)>,
    /// Shapes that arrive (this slide) and leave (the slide before).
    pub arrive: Vec<Who>,
    pub leave: Vec<Who>,
    /// Either slide's shapes weren't read (R34's caps): no pairs.
    pub approximate: Option<&'static str>,
}

/// The listed shape a Morph shape is: the top-level shape whose element
/// starts where its does, else the first top-level one with its id.
pub(crate) fn who(slide: &Slide, i: usize) -> Who {
    let Some(m) = slide.morph.shapes.get(i) else {
        return (None, String::new());
    };
    let top = slide
        .shapes
        .iter()
        .enumerate()
        .filter(|(_, s)| s.group.is_none());
    let k = top
        .clone()
        .find(|(_, s)| s.at == m.at)
        .or_else(|| top.clone().find(|(_, s)| s.id.to_string() == m.id))
        .map(|(k, _)| k);
    (k, m.id.clone())
}

/// R34's pairs, top-level shapes only: `!!` names first, then the same
/// kind, content and look, then the same kind and content; the least total
/// squared distance between centres within each.
pub fn morph_pairs(prev: &Slide, cur: &Slide) -> Pairing {
    let p = morph::pairs(&prev.morph, &cur.morph);
    Pairing {
        pairs: p
            .pairs
            .iter()
            .map(|(a, b, r)| (who(prev, *a), who(cur, *b), *r))
            .collect(),
        arrive: p.arrive.iter().map(|i| who(cur, *i)).collect(),
        leave: p.leave.iter().map(|i| who(prev, *i)).collect(),
        approximate: p.approximate,
    }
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
    if let Some(why) = p.approximate {
        let (whose, refused) = match prev.morph.refused {
            Some(r) => (prev, r),
            None => (cur, why),
        };
        let reason = match refused {
            "part-too-large" => "its XML is over 4 MiB",
            "too-many-shapes" => "it has more than 500 shapes",
            _ => "its XML can't be read",
        };
        out.push(format!(
            "    none: slide {}'s shapes aren't compared ({reason}), so Chimaera's viewer plays this Morph as a fade",
            whose.id
        ));
        return out;
    }
    let name = |s: &Slide, l: &[String], w: &Who| match w.0 {
        Some(i) => named(s, l, i),
        None => format!("#{}", plain_or_quoted(&excerpt(&w.1, 12))),
    };
    for (a, b, rule) in p.pairs.iter().take(SHAPES_MAX) {
        let why = if *rule == morph::Rule::Name {
            " (!! name)"
        } else {
            ""
        };
        let mut ch = Vec::new();
        let both = (
            a.0.and_then(|i| prev.shapes.get(i)),
            b.0.and_then(|i| cur.shapes.get(i)),
        );
        if let (Some(sa), Some(sb)) = both {
            ch = changes(sa, sb);
            if sa.what() != sb.what() {
                ch.push(format!("{} → {}", sa.what(), sb.what()));
            }
        }
        // Paired by kind and content alone: its fill, outline, text colour
        // or another part of its look differs.
        if *rule == morph::Rule::Kind {
            ch.push("its look changes".into());
        }
        out.push(format!(
            "    {} ← {}{why}: {}",
            name(cur, &cl, b),
            name(prev, &pl, a),
            match (ch.is_empty(), both) {
                // Not compared: either shape isn't among the listed ones.
                (true, (None, _) | (_, None)) => "paired".to_string(),
                (true, _) => "unchanged".to_string(),
                (false, _) => ch.join("; "),
            }
        ));
    }
    if !p.arrive.is_empty() {
        out.push(format!(
            "    arrive (fade in): {}",
            p.arrive
                .iter()
                .take(SHAPES_MAX)
                .map(|w| name(cur, &cl, w))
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
                .map(|w| name(prev, &pl, w))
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
    full_of(deck, slide, None)
}

/// As `full`, with the group `open` listed whole.
pub fn full_of(deck: &Deck, slide: &Slide, open: Option<u32>) -> Vec<String> {
    full_after(deck.shown_before(slide), slide, open)
}

/// As `full_of`, given the slide shown before (`Deck::shown_before`).
pub fn full_after(prev: Option<&Slide>, slide: &Slide, open: Option<u32>) -> Vec<String> {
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
    out.extend(inventory_of(slide, open));
    if is_morph(slide) {
        if let Some(prev) = prev {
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
    answer_of(path, deck, slides, from, budget, None)
}

/// As `answer`, with the group `open` (a shape id on a chosen slide)
/// listed whole.
pub fn answer_of(
    path: &str,
    deck: &Deck,
    slides: Option<&str>,
    from: Option<usize>,
    budget: usize,
    open: Option<u32>,
) -> Result<String, String> {
    let ids: Vec<u32> = deck.slides.iter().map(|s| s.id).collect();
    let plan = Plan::new(&ids, slides, from)?;
    let mut blocks = Blocks::new(plan, budget, open);
    for slide in &deck.slides {
        blocks.slide(slide, deck.shown_before(slide));
    }
    Ok(blocks.answer(path, deck, budget))
}

/// Which slides `deck_read` covers, and how: chosen ones (the first
/// `FULL_MAX` with their shapes), else every slide's overview from `from`.
#[derive(Debug, Clone)]
pub struct Plan {
    n: usize,
    first_id: Option<u32>,
    chosen: Option<Vec<usize>>,
    list: Vec<usize>,
}

impl Plan {
    /// `ids`: the slides read, in the deck's order.
    pub fn new(ids: &[u32], slides: Option<&str>, from: Option<usize>) -> Result<Plan, String> {
        let n = ids.len();
        let chosen = match slides.map(str::trim).filter(|s| !s.is_empty()) {
            Some(spec) => Some(pick_in(spec, ids)?),
            None => None,
        };
        let start = from.unwrap_or(1);
        if chosen.is_none() && n > 0 && (start == 0 || start > n) {
            return Err(format!("overview_from={start}: the deck has slides 1-{n}"));
        }
        let list: Vec<usize> = chosen.clone().unwrap_or_else(|| (start..=n).collect());
        Ok(Plan {
            n,
            first_id: ids.first().copied(),
            chosen,
            list,
        })
    }

    /// Whether the slide at `pos` gets a block: Some(true) with its shapes.
    fn kind(&self, pos: usize) -> Option<bool> {
        let i = self.list.iter().position(|p| *p == pos)?;
        Some(self.chosen.is_some() && i < FULL_MAX)
    }
}

/// `deck_read`'s blocks, made a slide at a time (in the deck's order), and
/// the answer from them. A slide's block is all of it the answer keeps.
pub struct Blocks {
    plan: Plan,
    budget: usize,
    open: Option<u32>,
    made: std::collections::HashMap<usize, String>,
    /// Bytes of the blocks made after the first, in the overview's order:
    /// past the budget no block can be shown, so none is made.
    made_bytes: usize,
    animated: bool,
}

impl Blocks {
    /// `budget`: at most the answer's own (blocks past it are not made).
    pub fn new(plan: Plan, budget: usize, open: Option<u32>) -> Blocks {
        Blocks {
            plan,
            budget,
            open,
            made: Default::default(),
            made_bytes: 0,
            animated: false,
        }
    }

    /// One slide; `prev`: the slide shown before it.
    pub fn slide(&mut self, slide: &Slide, prev: Option<&Slide>) {
        self.animated |= slide.timeline.is_animated() || slide.timeline.transition.is_some();
        let Some(full) = self.plan.kind(slide.n) else {
            return;
        };
        if self.plan.chosen.is_none() && self.made_bytes > self.budget {
            return;
        }
        let lines = if full {
            full_after(prev, slide, self.open)
        } else {
            overview(slide)
        };
        let block = lines.join("\n");
        // The first block may be cut to fit and leave room after it: the
        // budget counts the blocks after it.
        if !self.made.is_empty() {
            self.made_bytes += block.len() + 1;
        }
        self.made.insert(slide.n, block);
    }

    /// The answer within the budget; `deck` gives the slide size and how
    /// many slides were not read (its slides are not used).
    pub fn answer(mut self, path: &str, deck: &Deck, budget: usize) -> String {
        let plan = std::mem::replace(
            &mut self.plan,
            Plan {
                n: 0,
                first_id: None,
                chosen: None,
                list: Vec::new(),
            },
        );
        let n = plan.n;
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
        let list = &plan.list;
        // Room for the paging line, the hint and the legend.
        let room = budget.saturating_sub(t.len() + 1_500);
        let mut used = 0;
        let mut shown = 0;
        let mut legend_keep = false;
        let mut legend_held = false;
        let mut legend_trigger = false;
        let mut cut_at = None;
        for (i, pos) in list.iter().enumerate() {
            if *pos == 0 || *pos > n {
                continue;
            }
            // A block not made lies past the budget: the answer is cut there.
            let Some(mut block) = self.made.remove(pos) else {
                cut_at = Some(i);
                break;
            };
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
            if plan.chosen.is_some() {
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
        if let Some(c) = &plan.chosen {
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
                plan.first_id.unwrap_or(0)
            ));
        }
        if self.animated {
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
        bound(&t, budget)
    }
}

#[cfg(test)]
mod tests {
    /// A long answer is cut in its middle, never at the line that asks for
    /// a render; an answer without one is cut as before.
    #[test]
    fn a_cut_answer_keeps_its_closing_render_line() {
        let body = "a line of the answer\n".repeat(200);
        for last in super::RENDER_LINES {
            let t = format!(
                "{body}{last}render_slides {{\"path\": \"d.pptx\"}} and look before you answer.\n"
            );
            let cut = super::bound_end(&t, 1000);
            assert!(cut.len() <= 1000, "{}", cut.len());
            assert!(cut.contains("… cut here: "), "{cut}");
            assert!(
                cut.ends_with("and look before you answer.\n")
                    && cut.lines().last().unwrap().starts_with(last),
                "{cut}"
            );
            assert_eq!(super::bound_end(&t, t.len()), t);
        }
        assert_eq!(super::bound_end(&body, 1000), super::bound(&body, 1000));
        // A deck_edit answer's Undo line, before its render line, stays too.
        let undo = "Undo: deck_edit {\"path\": \"d.pptx\", \"undo\": true, \"edit\": \"0123abcd\"}, while the file stays as it is now.";
        let render = "Not rendered since this change: render_slides {\"path\": \"d.pptx\"} and look before you answer.";
        let t = format!("{body}{undo}\n{render}\n");
        let cut = super::bound_end(&t, 1000);
        assert!(cut.len() <= 1000 && cut.contains("… cut here: "), "{cut}");
        assert!(cut.ends_with(&format!("{undo}\n{render}\n")), "{cut}");
    }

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
    /// `deck_read` names R34's pairs, the ones the `morph` golden carries:
    /// `!!` names, then the same look; other words never pair, whatever
    /// the names (PowerPoint's films disprove pairing by plain name).
    fn morph_pairs_are_the_contracts() {
        let d = corpus("morph");
        let p = morph_pairs(&d.slides[0], &d.slides[1]);
        assert_eq!(p.approximate, None);
        let name = |s: &Slide, w: &Who| w.0.map(|i| s.shapes[i].name.clone());
        let got: Vec<(Option<String>, Option<String>, morph::Rule)> = p
            .pairs
            .iter()
            .map(|(a, c, r)| (name(&d.slides[0], a), name(&d.slides[1], c), *r))
            .collect();
        let pair = |n: &str, r| (Some(n.to_string()), Some(n.to_string()), r);
        assert_eq!(
            got,
            vec![
                pair("Box", morph::Rule::Look),
                pair("Dot", morph::Rule::Look),
                pair("!!Hero", morph::Rule::Name),
            ]
        );
        // `Label`'s words change ("Alpha" → "Alpha beta"): it leaves and
        // arrives, as PowerPoint's film shows a text box of other words.
        let names = |s: &Slide, l: &[Who]| -> Vec<Option<String>> {
            l.iter().map(|w| name(s, w)).collect()
        };
        assert_eq!(
            names(&d.slides[1], &p.arrive),
            [Some("Label".into()), Some("Arrives".into())]
        );
        assert_eq!(
            names(&d.slides[0], &p.leave),
            [Some("Label".into()), Some("Leaves".into())]
        );
        let lines = morph_lines(&d.slides[0], &d.slides[1]).join("\n");
        assert!(
            lines.contains("shape:ellipse") || lines.contains("text:ellipse"),
            "{lines}"
        );
        assert!(lines.contains("moved "), "{lines}");
        assert!(lines.contains("arrive (fade in): #4 \"Label\""), "{lines}");
        // Morph by word (slides 3, 4): the words change, so `Label` leaves
        // and arrives under the same name and id.
        let p = morph_pairs(&d.slides[2], &d.slides[3]);
        assert!(p.pairs.is_empty(), "{p:?}");
        assert_eq!((p.leave.len(), p.arrive.len()), (1, 1));
        // A slide against itself: every shape pairs by its look.
        let p = morph_pairs(&d.slides[1], &d.slides[1]);
        assert!(
            p.pairs.len() == 5
                && p.pairs
                    .iter()
                    .all(|(a, b, r)| a == b && *r == morph::Rule::Look
                        || a == b && *r == morph::Rule::Name),
            "{p:?}"
        );
    }

    /// A pair whose shape isn't among the listed ones is not compared, so
    /// its line claims no change and no sameness.
    #[test]
    fn a_pair_not_compared_says_only_paired() {
        let d = corpus("morph");
        let lines = morph_lines(&d.slides[1], &d.slides[1]).join("\n");
        assert!(
            lines.contains("#3 \"Dot\" ← #3 \"Dot\": unchanged"),
            "{lines}"
        );
        let mut cur = d.slides[1].clone();
        cur.shapes.retain(|s| s.id != 3);
        let lines = morph_lines(&d.slides[1], &cur).join("\n");
        assert!(lines.contains("#3 ← #3 \"Dot\": paired\n"), "{lines}");
        assert!(
            lines.contains("#2 \"Box\" ← #2 \"Box\": unchanged"),
            "{lines}"
        );
    }

    /// Past R34's caps nothing pairs, and the answer says why.
    #[test]
    fn a_morph_past_its_caps_says_it_fades() {
        let d = corpus("morph");
        let mut prev = d.slides[0].clone();
        prev.morph = morph::Shapes::refused("too-many-shapes");
        let lines = morph_lines(&prev, &d.slides[1]).join("\n");
        assert!(
            lines
                .contains("none: slide 256's shapes aren't compared (it has more than 500 shapes)"),
            "{lines}"
        );
        assert!(!lines.contains("arrive"), "{lines}");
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
        let sp = |id: u32, geom: &str| {
            format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="S{id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="10" cy="10"/></a:xfrm>{geom}</p:spPr></p:sp>"#
            )
        };
        let sld = |body: String| {
            format!(
                r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree>{body}</p:spTree></p:cSld></p:sld>"#
            )
        };
        let none = HashMap::new();
        let prev = morph::Shapes::of_text(&sld(sp(2, "")), &none);
        let rect = morph::Shapes::of_text(&sld(sp(3, r#"<a:prstGeom prst="rect"/>"#)), &none);
        let oval = morph::Shapes::of_text(&sld(sp(3, r#"<a:prstGeom prst="ellipse"/>"#)), &none);
        // The same kind, another look (its source differs): paired by kind.
        assert_eq!(
            morph::pairs(&prev, &rect).pairs,
            vec![(0, 0, morph::Rule::Kind)]
        );
        assert!(morph::pairs(&prev, &oval).pairs.is_empty());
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
