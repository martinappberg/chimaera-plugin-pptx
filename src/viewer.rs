//! What Chimaera's deck viewer plays other than as written: the notes its
//! slide-show tooltip lists (`pptxMotion.ts`'s `motionNotes`, at chimaera
//! 787ec1eb), worked out from the same behaviours, so `check_deck` tells an
//! agent exactly which effects the viewer falls back on. Geometry-free, as
//! the viewer's own list is. Emphasis that holds (R24–R31) is not on it:
//! the viewer draws a held grow, turn, transparency and colour.

use crate::timing::{js_number, BKind, Bhv, Effect, Timeline, Tv};

/// Most points a sampled motion path keeps (`PATH_MAX_POINTS`).
const PATH_MAX_POINTS: usize = 4096;
const CURVE_STEPS: usize = 16;
/// The viewer's unit shape (its notes are geometry-free).
const UNIT: [f64; 4] = [0.5, 0.5, 0.25, 0.25];

/// The effects of a slide the viewer plays other than as written, one note
/// each, deduplicated in order.
pub fn motion_notes(tl: &Timeline) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in tl.steps.iter().flatten() {
        if let Some(n) = note(e) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

fn bdur(b: &Bhv) -> Option<i64> {
    let d = b.dur?;
    Some(if matches!(b.kind, BKind::Set { .. }) && d == 1 {
        0
    } else {
        d
    })
}

/// `effectMotion(e).note`.
pub fn note(e: &Effect) -> Option<String> {
    let name = &e.name;
    if e.dur.is_none() {
        let instant = e.bhv.iter().all(|b| {
            (b.dur.is_some() && b.repeat.is_some())
                || matches!(b.kind, BKind::Set { .. })
                || matches!(&b.kind, BKind::Effect { filter: Some(f), .. } if f == "image")
        });
        return (!instant).then(|| format!("{name}: not animated (it never ends)"));
    }
    let dir: Option<bool> = if e.sets == Some(true) || e.class_str() == "entr" {
        Some(true)
    } else if e.sets == Some(false) || e.class_str() == "exit" {
        Some(false)
    } else {
        None
    };
    let fade = |why: &str| -> Option<String> {
        if dir.is_none() || e.target.is_none() || e.dur.is_none_or(|d| d <= 0) {
            return dir
                .is_none()
                .then(|| format!("{name}: not animated ({why})"));
        }
        Some(format!("{name}: plays as a fade ({why})"))
    };
    let going_out =
        |b: &Bhv| matches!(&b.kind, BKind::Effect { transition: Some(t), .. } if t == "out");
    let mut note: Option<String> = None;
    let mut colour = false;
    for b in &e.bhv {
        if b.target.is_none() && e.target.is_none() {
            continue;
        }
        match &b.kind {
            BKind::Other | BKind::Color { .. } => continue,
            BKind::Set { to } => {
                if b.attrs.iter().any(|a| a == "style.visibility") {
                    continue;
                }
                if b.attrs.iter().any(|a| a == "style.opacity") {
                    // `Number(b.to)` for a string: blank is 0.
                    let ok = match to {
                        Some(Tv::Num(v)) => v.is_finite(),
                        Some(Tv::Str(s)) => {
                            crate::timing::js_trim(s).is_empty() || js_number(s).is_some()
                        }
                        _ => false,
                    };
                    if !ok {
                        return fade("an opacity it can't read");
                    }
                }
                continue;
            }
            _ => {}
        }
        if bdur(b).is_none() || b.repeat.is_none() {
            return fade("a part that never ends");
        }
        match &b.kind {
            BKind::Effect { filter, .. } => {
                let full = filter.as_deref().map(crate::timing::js_trim).unwrap_or("");
                let fname: String = full
                    .chars()
                    .take_while(|c| c.is_ascii_lowercase())
                    .collect();
                if fname == "fade" || fname == "image" || fname.is_empty() {
                    continue;
                }
                if !has_region(full) {
                    note.get_or_insert(format!("{name}: plays as a fade ({fname})"));
                }
                let _ = going_out(b);
            }
            BKind::Anim {
                calcmode,
                value_type,
                by,
                from,
                to,
                tav,
            } => {
                let attr = b.attrs.first().map(String::as_str).unwrap_or("");
                let cur = match attr {
                    "ppt_x" => Some(UNIT[0]),
                    "ppt_y" => Some(UNIT[1]),
                    "ppt_w" => Some(UNIT[2]),
                    "ppt_h" => Some(UNIT[3]),
                    "style.opacity" => Some(1.0),
                    "style.rotation" | "r" | "ppt_r" => Some(0.0),
                    _ => None,
                };
                let Some(cur) = cur else {
                    if colour_attr(attr) {
                        colour = true;
                        continue;
                    }
                    let what = if attr.is_empty() {
                        "an attribute"
                    } else {
                        attr
                    };
                    return fade(&format!("{what} isn't animated here"));
                };
                if !anim_keys(calcmode, value_type, by, from, to, tav, cur) {
                    return fade(&format!("a value it can't read on {attr}"));
                }
            }
            BKind::Motion { path: Some(p) } if !path_fits(p) => {
                return fade("a path too long to follow");
            }
            _ => {}
        }
    }
    if colour {
        note.get_or_insert(format!(
            "{name}: a colour change on an attribute other than fill, line or text isn't shown"
        ));
    }
    note
}

/// `/^(fill|stroke|style\.color|fillcolor|ppt_c)/i`.
fn colour_attr(a: &str) -> bool {
    let l = a.to_ascii_lowercase();
    ["fill", "stroke", "style.color", "fillcolor", "ppt_c"]
        .iter()
        .any(|p| l.starts_with(p))
}

/// Whether the viewer draws a filter as a region (`regionOf`): a wipe,
/// blinds, wheel, barn door, box, circle, diamond or plus.
fn has_region(full: &str) -> bool {
    let (name, arg) = match full.split_once('(') {
        Some((n, rest)) => match rest.strip_suffix(')') {
            Some(a) if a.chars().all(|c| c.is_ascii_alphanumeric()) => (n, a),
            _ => return false,
        },
        None => (full, ""),
    };
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    match name {
        "wipe" => matches!(arg, "" | "left" | "right" | "up" | "down"),
        "blinds" => matches!(arg, "" | "horizontal" | "vertical"),
        "wheel" => {
            arg.is_empty() || (arg.len() == 1 && ('1'..='8').contains(&arg.chars().next().unwrap()))
        }
        "barn" => matches!(
            arg,
            "inVertical" | "inHorizontal" | "outVertical" | "outHorizontal"
        ),
        "box" | "circle" | "diamond" | "plus" => matches!(arg, "" | "in" | "out"),
        _ => false,
    }
}

/// `animKeys` returns keyframes (true) or null (false).
fn anim_keys(
    calcmode: &Option<String>,
    value_type: &Option<String>,
    by: &Option<String>,
    from: &Option<String>,
    to: &Option<String>,
    tav: &[crate::timing::Tav],
    cur: f64,
) -> bool {
    if value_type.as_deref().is_some_and(|v| v != "num") || calcmode.as_deref() == Some("fmla") {
        return false;
    }
    if !tav.is_empty() {
        let n = tav.len();
        let mut last: Option<f64> = None;
        for (i, t) in tav.iter().enumerate() {
            if t.fmla
                .as_deref()
                .is_some_and(|f| !crate::timing::js_trim(f).is_empty())
            {
                return false;
            }
            let v = match &t.val {
                Some(Tv::Num(v)) => v.is_finite().then_some(*v),
                Some(Tv::Str(s)) => formula(s),
                _ => None,
            };
            if v.is_none() {
                return false;
            }
            let at = match t.tm {
                Some(tm) => tm as f64 / 100000.0,
                None if n == 1 => 0.0,
                None => i as f64 / (n - 1) as f64,
            };
            if !(0.0..=1.0).contains(&at) || last.is_some_and(|l| at < l) {
                return false;
            }
            last = Some(at);
        }
        return true;
    }
    let from = match from {
        None => Some(cur),
        Some(f) => formula(f),
    };
    let Some(from) = from else { return false };
    if let Some(t) = to {
        return formula(t).is_some();
    }
    if let Some(b) = by {
        return formula(b).is_some_and(|v| (from + v).is_finite());
    }
    true
}

// ---- the time-value arithmetic (`pptxFormula.ts`) ----

const FORMULA_MAX_LENGTH: usize = 256;
const FORMULA_MAX_DEPTH: usize = 16;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Var(usize),
    Op(char),
}

fn tokens(src: &str) -> Option<Vec<Tok>> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i..].iter().all(|c| crate::timing::js_ws(*c)) {
            break;
        }
        while i < b.len() && crate::timing::js_ws(b[i]) {
            i += 1;
        }
        let c = b[i];
        if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let s = i;
            if c == '.' {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            } else {
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                if i < b.len() && b[i] == '.' {
                    i += 1;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            if i < b.len() && (b[i] == 'e' || b[i] == 'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == '+' || b[j] == '-') {
                    j += 1;
                }
                let d = j;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j > d {
                    i = j;
                }
            }
            let v = js_number(&b[s..i].iter().collect::<String>())?;
            out.push(Tok::Num(v));
        } else if c == '#' || c.is_ascii_alphabetic() || c == '_' {
            let s = i;
            if c == '#' {
                i += 1;
                if !(i < b.len() && (b[i].is_ascii_alphabetic() || b[i] == '_')) {
                    return None;
                }
            }
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            let name: String = b[s..i].iter().collect();
            let name = name.trim_start_matches('#');
            let v = ["ppt_x", "ppt_y", "ppt_w", "ppt_h"]
                .iter()
                .position(|n| *n == name)?;
            out.push(Tok::Var(v));
        } else if "+-*/()".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else {
            return None;
        }
    }
    Some(out)
}

/// `formulaValue` on the viewer's unit shape: None when it isn't the
/// grammar or isn't a finite number.
fn formula(src: &str) -> Option<f64> {
    if src.encode_utf16().count() > FORMULA_MAX_LENGTH {
        return None;
    }
    let t = tokens(src)?;
    if t.is_empty() {
        return None;
    }
    let mut i = 0;
    let v = expr(&t, &mut i, 0)?;
    (i == t.len() && v.is_finite()).then_some(v)
}

fn peek_op(t: &[Tok], i: usize) -> Option<char> {
    match t.get(i) {
        Some(Tok::Op(c)) => Some(*c),
        _ => None,
    }
}

fn expr(t: &[Tok], i: &mut usize, depth: usize) -> Option<f64> {
    let mut a = term(t, i, depth)?;
    while let Some(op @ ('+' | '-')) = peek_op(t, *i) {
        *i += 1;
        let b = term(t, i, depth)?;
        a = if op == '+' { a + b } else { a - b };
    }
    Some(a)
}

fn term(t: &[Tok], i: &mut usize, depth: usize) -> Option<f64> {
    let mut a = unary(t, i, depth)?;
    while let Some(op @ ('*' | '/')) = peek_op(t, *i) {
        *i += 1;
        let b = unary(t, i, depth)?;
        a = if op == '*' { a * b } else { a / b };
    }
    Some(a)
}

fn unary(t: &[Tok], i: &mut usize, depth: usize) -> Option<f64> {
    if depth > FORMULA_MAX_DEPTH {
        return None;
    }
    match t.get(*i)? {
        Tok::Op(op @ ('-' | '+')) => {
            let neg = *op == '-';
            *i += 1;
            let a = unary(t, i, depth + 1)?;
            Some(if neg { -a } else { a })
        }
        Tok::Num(v) => {
            *i += 1;
            Some(*v)
        }
        Tok::Var(k) => {
            *i += 1;
            Some(UNIT[*k])
        }
        Tok::Op('(') => {
            *i += 1;
            let inner = expr(t, i, depth + 1)?;
            if peek_op(t, *i) != Some(')') {
                return None;
            }
            *i += 1;
            Some(inner)
        }
        Tok::Op(_) => None,
    }
}

/// Whether `pathPolyline` keeps a path (at most `PATH_MAX_POINTS` points).
fn path_fits(path: &str) -> bool {
    let b = path.as_bytes();
    let mut toks: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphabetic() {
            toks.push(&path[i..i + 1]);
            i += 1;
            continue;
        }
        let s = i;
        let mut j = i;
        if b[j] == b'-' || b[j] == b'+' {
            j += 1;
        }
        let d0 = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        let int = j > d0;
        let mut ok = false;
        if int {
            ok = true;
            if j < b.len() && b[j] == b'.' {
                j += 1;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
            }
        } else if j < b.len() && b[j] == b'.' && b.get(j + 1).is_some_and(u8::is_ascii_digit) {
            ok = true;
            j += 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
        }
        if !ok {
            i = s + 1;
            continue;
        }
        if j < b.len() && (b[j] == b'e' || b[j] == b'E') {
            let mut k = j + 1;
            if k < b.len() && (b[k] == b'+' || b[k] == b'-') {
                k += 1;
            }
            let d = k;
            while k < b.len() && b[k].is_ascii_digit() {
                k += 1;
            }
            if k > d {
                j = k;
            }
        }
        toks.push(&path[s..j]);
        i = j;
    }
    let mut pts = 1usize;
    let mut cmd = String::new();
    let mut i = 0;
    while i < toks.len() {
        if pts > PATH_MAX_POINTS {
            return false;
        }
        let tok = toks[i];
        if tok.len() == 1 && tok.as_bytes()[0].is_ascii_alphabetic() {
            i += 1;
            match tok {
                "E" | "e" => break,
                "Z" | "z" => {
                    pts += 1;
                    cmd.clear();
                    continue;
                }
                _ => {}
            }
            if !matches!(tok.to_ascii_uppercase().as_str(), "M" | "L" | "C") {
                break;
            }
            cmd = tok.to_string();
            continue;
        }
        let arity = match cmd.to_ascii_uppercase().as_str() {
            "M" | "L" => 2,
            "C" => 6,
            _ => break,
        };
        if i + arity > toks.len() {
            break;
        }
        if toks[i..i + arity].iter().any(|t| js_number(t).is_none()) {
            break;
        }
        i += arity;
        if cmd.eq_ignore_ascii_case("c") {
            pts += CURVE_STEPS - 1;
        }
        pts += 1;
        if cmd == "M" {
            cmd = "L".into();
        } else if cmd == "m" {
            cmd = "l".into();
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(name: &str) -> crate::pptx::Deck {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/{name}.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = crate::zip::Zip::open(&bytes).unwrap();
        crate::pptx::read(&z, &bytes).unwrap()
    }

    #[test]
    fn emphasis_is_off_the_list_and_rare_filters_fade() {
        // Every emphasis in the corpus plays (or holds): no note.
        for name in ["emphasis", "exits-emphasis"] {
            for s in &deck(name).slides {
                let notes = motion_notes(&s.timeline);
                assert!(
                    notes.iter().all(|n| !n.starts_with("transparency")
                        && !n.starts_with("fill-color")
                        && !n.starts_with("darken")
                        && !n.starts_with("grow-shrink")
                        && !n.starts_with("spin")),
                    "{name} {}: {notes:?}",
                    s.n
                );
            }
        }
        // Dissolve has no region: a fade.
        let all: Vec<String> = deck("entrances")
            .slides
            .iter()
            .flat_map(|s| motion_notes(&s.timeline))
            .collect();
        assert!(
            all.iter()
                .any(|n| n == "dissolve-in: plays as a fade (dissolve)"),
            "{all:?}"
        );
    }

    #[test]
    fn formulas_are_the_viewers_grammar() {
        assert_eq!(formula("#ppt_x+.1"), Some(0.6));
        assert_eq!(formula("0-#ppt_w/2"), Some(-0.125));
        assert_eq!(formula("4*ppt_h"), Some(1.0));
        assert_eq!(formula("1/(ppt_x-0.5)"), None);
        assert_eq!(formula("sin(1)"), None);
        assert_eq!(formula("$"), None);
        assert_eq!(formula(""), None);
        assert!(
            has_region("wipe(down)") && has_region("barn(inVertical)") && !has_region("dissolve")
        );
        assert!(path_fits("M 0 0 L 1 1 E"));
        let long: String = std::iter::repeat_n("C 0 0 0 0 1 1 ", 300).collect();
        assert!(!path_fits(&format!("M 0 0 {long}")));
    }
}
