//! The timeline as text (`render`) and that text read back (`parse_text`).

use super::*;

//
// What the text carries, per effect: its step, trigger, own delay,
// duration (or `indefinite`), the vocabulary name with side and a subtype
// other than the usual one, a motion path's string, the target (shape id,
// paragraphs, background, `part` for a part of a shape), what it sets
// visibility to when its class doesn't say, and, shown read-only, a spin's
// angle and a grow/shrink's scale. Effects outside the vocabulary are `keep`
// lines: class and preset numbers, target, trigger and timing.
//
// What it does not carry: repeatCount and autoRev (only the duration they
// make), accelerate/decelerate, emphasis parameters other than spin angle
// and scale (colours, transparency amount, teeter's swings, …), motion-path
// attributes other than the path (origin, edit mode, rotation), the delays
// of intermediate containers (folded into each effect's start), build
// labels (`p:bldLst`), sounds, and anything a keep line stands for.
//
// So the rule for the writing stage: an effect whose text is unchanged
// keeps its original XML exactly; only a changed or new effect is written
// from a stencil, and a keep line is never rewritten.

/// Seconds and delays in the text: at most an hour, at most 3 decimals.
pub const TEXT_TIME_MAX: i64 = 3_600_000;
/// A name in quotes is cut to this many characters (it is a label only).
pub const NAME_MAX: usize = 80;
/// A motion path prints inline up to this long; longer is a keep line.
pub const PATH_TEXT_MAX: usize = 300;
const CLASSES: &[&str] = &["entr", "exit", "emph", "path", "verb", "mediacall"];

/// Ms as seconds: `500` → `0.5`, `2000` → `2`.
pub fn secs(ms: i64) -> String {
    let neg = ms < 0;
    let ms = ms.unsigned_abs();
    let mut s = format!("{}.{:03}", ms / 1000, ms % 1000);
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if neg {
        format!("-{s}")
    } else {
        s
    }
}

/// `0.25` → 250 ms: digits, at most 3 decimals, at most an hour.
pub(super) fn parse_ms(t: &str) -> Result<i64, String> {
    let (int, frac) = t.split_once('.').unwrap_or((t, ""));
    let ok = !int.is_empty()
        && int.len() <= 7
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
        && (t.contains('.') == !frac.is_empty());
    let c = cut(t);
    if !ok {
        return Err(format!("{c}: a time is like 0.5 (seconds)"));
    }
    if frac.len() > 3 {
        return Err(format!("{c}: at most 3 decimals (milliseconds)"));
    }
    let whole: i64 = int.parse().map_err(|_| format!("{c}: too large"))?;
    let mut f: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse().unwrap_or(0)
    };
    for _ in frac.len()..3 {
        f *= 10;
    }
    let v = whole
        .checked_mul(1000)
        .and_then(|v| v.checked_add(f))
        .ok_or_else(|| format!("{c}: too large"))?;
    if v > TEXT_TIME_MAX {
        return Err(format!("{c}s: over an hour"));
    }
    Ok(v)
}

/// Thousandths as a decimal: `360000` → `360`, `1500` → `1.5`.
fn milli(v: i64) -> String {
    secs(v)
}

fn parse_milli(t: &str) -> Result<i64, String> {
    let (neg, body) = match t.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, t),
    };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    if int.is_empty()
        || int.len() > 9
        || !int.bytes().all(|b| b.is_ascii_digit())
        || frac.len() > 3
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || (body.contains('.') && frac.is_empty())
    {
        return Err(format!("{}: a number with at most 3 decimals", cut(t)));
    }
    let mut f: i64 = if frac.is_empty() {
        0
    } else {
        frac.parse().unwrap_or(0)
    };
    for _ in frac.len()..3 {
        f *= 10;
    }
    let v = int.parse::<i64>().unwrap_or(0) * 1000 + f;
    Ok(if neg { -v } else { v })
}

/// An agent's word repeated in a refusal is cut to this many characters:
/// a line may be 4 KiB, and the answer repeats only what locates the error.
pub const ECHO_MAX: usize = 40;

/// A word of the agent's as a refusal repeats it, cut to `ECHO_MAX`.
pub fn cut(w: &str) -> String {
    if w.chars().count() > ECHO_MAX {
        format!("{}…", w.chars().take(ECHO_MAX - 1).collect::<String>())
    } else {
        w.to_string()
    }
}

/// A name or class in quotes, every control character escaped.
pub fn quote(name: &str) -> String {
    let mut s = String::from("\"");
    for c in name.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\t' => s.push_str("\\t"),
            c if c.is_control() => s.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

/// A label: quoted and cut to `NAME_MAX` characters.
pub fn label(name: &str) -> String {
    if name.chars().count() > NAME_MAX {
        quote(&format!(
            "{}…",
            name.chars().take(NAME_MAX - 1).collect::<String>()
        ))
    } else {
        quote(name)
    }
}

/// A motion path the text can carry inline.
pub(super) fn path_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= PATH_TEXT_MAX
        && p.bytes().all(|b| {
            b.is_ascii_digit()
                || matches!(
                    b,
                    b'M' | b'L'
                        | b'C'
                        | b'Z'
                        | b'E'
                        | b'm'
                        | b'l'
                        | b'c'
                        | b'z'
                        | b' '
                        | b'.'
                        | b'-'
                        | b','
                )
        })
}

fn time_ok(e: &Effect) -> bool {
    e.delay <= TEXT_TIME_MAX && e.dur.is_none_or(|d| d <= TEXT_TIME_MAX)
}

impl Effect {
    /// Printed as a `keep` line: outside the vocabulary, no target, an
    /// unknown class, a path the text can't carry, or times over an hour.
    pub fn as_keep(&self) -> bool {
        self.kept()
            || self.keep
            || !CLASSES.contains(&self.class_str())
            || self.path.as_deref().is_some_and(|p| !path_ok(p))
            || !time_ok(self)
    }
}

fn param_text(p: Param) -> String {
    match p {
        Param::Spin(m) => format!("{}°", milli(m)),
        Param::Scale(x, y) if x == y => format!("{}%", milli(x)),
        Param::Scale(x, y) => format!("{}%x{}%", milli(x), milli(y)),
    }
}

fn delay_text(d: i64) -> String {
    if d > 0 && d <= TEXT_TIME_MAX {
        format!(" +{}s", secs(d))
    } else {
        String::new()
    }
}

struct Printer<'a> {
    names: &'a dyn Fn(u32) -> Option<String>,
    named: HashSet<String>,
}

impl Printer<'_> {
    /// `#5 "Body"` the first time an id appears on the slide, `#5` after.
    fn shape(&mut self, spid: &str) -> String {
        let mut s = format!("#{spid}");
        if self.named.insert(spid.to_string()) {
            if let Some(n) = spid
                .parse::<u32>()
                .ok()
                .and_then(|id| (self.names)(id))
                .filter(|n| !n.is_empty())
            {
                s.push(' ');
                s.push_str(&label(&n));
            }
        }
        s
    }

    fn effect(&mut self, e: &Effect) -> String {
        let mut s;
        if e.as_keep() {
            // `entr 25/0 #7 "Boomerang"`: class and preset numbers as written.
            s = match e.class_str() {
                "" => "none".to_string(),
                c if CLASSES.contains(&c) => c.to_string(),
                c => quote(c),
            };
            s.push_str(&format!(" {}/{}", e.preset, e.subtype));
            if let Some(p) = e.path.as_deref().filter(|p| path_ok(p)) {
                s.push_str(&format!(" [{p}]"));
            }
        } else {
            s = e.name.clone();
            if e.name == "path" && e.preset != 0 {
                s.push_str(&format!(":{}", e.preset));
            }
            if has_sides(&e.name) {
                if e.dir.is_none() {
                    s.push_str(&format!("/{}", e.subtype));
                }
            } else if e.subtype != usual_subtype(stem(&e.name)) {
                s.push_str(&format!("/{}", e.subtype));
            }
            if let Some(d) = e.dir {
                s.push_str(if e.class_str() == "exit" {
                    " to-"
                } else {
                    " from-"
                });
                s.push_str(d);
            }
            if let Some(p) = e.param {
                s.push(' ');
                s.push_str(&param_text(p));
            }
            if let Some(p) = &e.path {
                s.push_str(&format!(" [{p}]"));
            }
        }
        s.push(' ');
        s.push_str(&self.target(e.target.as_ref()));
        if e.part {
            s.push_str(" part");
        }
        if e.sets != sets_for(e.class_str()) {
            s.push_str(match e.sets {
                Some(true) => " sets=visible",
                Some(false) => " sets=hidden",
                None => " sets=none",
            });
        }
        match e.dur {
            None => s.push_str(" indefinite"),
            Some(0) => {}
            Some(d) if d <= TEXT_TIME_MAX => s.push_str(&format!(" {}s", secs(d))),
            Some(_) => {}
        }
        s
    }

    fn target(&mut self, t: Option<&Target>) -> String {
        match t {
            None => "#none".to_string(),
            Some(Target::Shape(id)) => self.shape(id),
            Some(Target::Bg(id)) => format!("{} ¶bg", self.shape(id)),
            Some(Target::Paras(id, a, b)) => {
                let sh = self.shape(id);
                if a == b {
                    format!("{sh} ¶{}", u64::from(*a) + 1)
                } else {
                    format!("{sh} ¶{}-{}", u64::from(*a) + 1, u64::from(*b) + 1)
                }
            }
        }
    }

    /// `with +0.2s: fade-in #3 0.5s` (the lead and the effect).
    fn segment(&mut self, lead: &str, e: &Effect) -> String {
        format!("{lead}{}: {}", delay_text(e.delay), self.effect(e))
    }

    /// A step's line, its segments; `max` cuts it ("… and N more effects").
    fn line(&mut self, head: &str, default: Trigger, effects: &[&Effect], max: usize) -> String {
        let mut s = String::from(head);
        for (i, e) in effects.iter().enumerate() {
            let lead = if i == 0 {
                if e.trigger != default {
                    format!(" {}", e.trigger.word())
                } else {
                    String::new()
                }
            } else {
                format!(" ; {}", e.trigger.word())
            };
            let seg = self.segment(&lead, e);
            if i > 0 && s.len() + seg.len() > max {
                s.push_str(&format!(" … and {} more effects", effects.len() - i));
                break;
            }
            s.push_str(&seg);
        }
        s
    }
}

pub fn transition_text(t: &Transition) -> String {
    let plain =
        |v: &str| !v.is_empty() && v.len() <= 16 && v.bytes().all(|b| b.is_ascii_alphanumeric());
    let mut s = format!("transition: {}", t.kind);
    if let Some(e) = t.element.as_deref().filter(|e| plain(e)) {
        s.push_str(&format!(":{e}"));
    }
    if let Some(d) = t.dir.as_deref().filter(|d| plain(d)) {
        s.push_str(&format!(" dir={d}"));
    }
    if let Some(o) = t.orient.as_deref().filter(|o| plain(o)) {
        s.push_str(&format!(" orient={o}"));
    }
    if let Some(m) = &t.morph {
        s.push_str(match m.as_str() {
            "byWord" => " by-word",
            "byChar" => " by-char",
            _ => " by-object",
        });
    }
    s.push_str(&format!(" {}s", secs(t.dur.min(TEXT_TIME_MAX))));
    if let Some(a) = t.advance_after {
        s.push_str(&format!(" after {}s", secs(a.min(TEXT_TIME_MAX))));
    }
    if !t.advance_on_click {
        s.push_str(" no-click");
    }
    s
}

/// The timeline as text, one line each: the transition, the steps (with
/// `keep` lines for effects outside the vocabulary, addressed
/// `step.index`), and `trigger` lines for what a shape's click plays.
/// `names` gives a shape's name, printed the first time its id appears.
pub fn render(tl: &Timeline, names: &dyn Fn(u32) -> Option<String>) -> Vec<String> {
    render_within(tl, names, usize::MAX)
}

/// The text for people and agents to read: each line at most 400
/// characters, at most `lines` lines.
pub fn render_display(
    tl: &Timeline,
    names: &dyn Fn(u32) -> Option<String>,
    lines: usize,
) -> Vec<String> {
    let mut out = render_within(tl, names, 400);
    if out.len() > lines {
        let more = out.len() - (lines - 1);
        out.truncate(lines - 1);
        out.push(format!("… and {more} more lines"));
    }
    out
}

fn render_within(tl: &Timeline, names: &dyn Fn(u32) -> Option<String>, max: usize) -> Vec<String> {
    let mut p = Printer {
        names,
        named: HashSet::new(),
    };
    let mut out = Vec::new();
    if let Some(t) = &tl.transition {
        out.push(transition_text(t));
    }
    for (k, step) in tl.steps.iter().enumerate() {
        let (head, default) = if k == 0 {
            ("on-load".to_string(), Trigger::With)
        } else {
            (format!("{k} click"), Trigger::Click)
        };
        let shown: Vec<&Effect> = step.iter().filter(|e| !e.as_keep()).collect();
        if !shown.is_empty() {
            out.push(p.line(&head, default, &shown, max));
        }
        for (i, e) in step.iter().enumerate().filter(|(_, e)| e.as_keep()) {
            let lead = format!("keep {k}.{} {}", i + 1, e.trigger.word());
            out.push(p.segment(&lead, e));
        }
    }
    for i in &tl.interactive {
        let who = match &i.trigger {
            Some(id) => p.shape(id),
            None => "#none".to_string(),
        };
        for click in &i.clicks {
            let all: Vec<&Effect> = click.iter().collect();
            if !all.is_empty() {
                out.push(p.line(&format!("trigger {who}"), Trigger::Click, &all, max));
            }
        }
    }
    out
}

/// Each effect as text without its step or name labels, with step markers
/// (`» click`) between steps and `trigger` lines last: what the change
/// report aligns, so an inserted click doesn't move every later line.
pub fn effect_items(tl: &Timeline) -> Vec<String> {
    let mut p = Printer {
        names: &|_| None,
        named: HashSet::new(),
    };
    let mut out = Vec::new();
    for (k, step) in tl.steps.iter().enumerate() {
        if k > 0 {
            out.push("» click".to_string());
        }
        for e in step {
            let lead = if e.as_keep() {
                format!("keep {}", e.trigger.word())
            } else {
                e.trigger.word().to_string()
            };
            out.push(p.segment(&lead, e));
        }
    }
    for i in &tl.interactive {
        let who = i.trigger.as_deref().unwrap_or("none").to_string();
        for click in &i.clicks {
            for e in click {
                out.push(format!("trigger #{who} {}", p.segment(e.trigger.word(), e)));
            }
        }
    }
    out
}

// ---- reading the text back ----

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Tok {
    Word(String),
    Quoted(String),
    Path(String),
    Colon,
    Semi,
}

fn unescape(chars: &mut std::iter::Peekable<std::str::Chars>) -> Result<String, String> {
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Ok(out),
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    if chars.next() != Some('{') {
                        return Err("\\u needs {hex}".into());
                    }
                    let mut hex = String::new();
                    loop {
                        match chars.next() {
                            Some('}') => break,
                            Some(h) if h.is_ascii_hexdigit() && hex.len() < 6 => hex.push(h),
                            _ => return Err("\\u{…} holds up to 6 hex digits".into()),
                        }
                    }
                    let v =
                        u32::from_str_radix(&hex, 16).map_err(|_| "\\u{} is empty".to_string())?;
                    out.push(char::from_u32(v).ok_or("\\u{…} is not a character")?);
                }
                _ => return Err("a quote holds \\\" \\\\ \\n \\t or \\u{…}".into()),
            },
            c => out.push(c),
        }
    }
    Err("a quote isn't closed".into())
}

pub(super) fn lex(line: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    let mut word = String::new();
    let flush = |w: &mut String, out: &mut Vec<Tok>| {
        if w.is_empty() {
            return;
        }
        if let Some(stem) = w.strip_suffix(':') {
            if !stem.is_empty() {
                out.push(Tok::Word(stem.to_string()));
            }
            out.push(Tok::Colon);
        } else {
            out.push(Tok::Word(w.clone()));
        }
        w.clear();
    };
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => flush(&mut word, &mut out),
            ';' => {
                flush(&mut word, &mut out);
                out.push(Tok::Semi);
            }
            '"' if word.is_empty() => out.push(Tok::Quoted(unescape(&mut chars)?)),
            '[' if word.is_empty() => {
                let mut p = String::new();
                loop {
                    match chars.next() {
                        Some(']') => break,
                        Some(c) => p.push(c),
                        None => return Err("a path's [ isn't closed".into()),
                    }
                }
                out.push(Tok::Path(p));
            }
            c => word.push(c),
        }
    }
    flush(&mut word, &mut out);
    Ok(out)
}

struct Toks {
    t: Vec<Tok>,
    i: usize,
}

impl Toks {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.t.get(self.i).cloned();
        self.i += 1;
        t
    }
    fn word(&self) -> Option<&str> {
        match self.peek() {
            Some(Tok::Word(w)) => Some(w),
            _ => None,
        }
    }
    fn rest(&self) -> String {
        self.t[self.i.min(self.t.len())..]
            .iter()
            .map(|t| match t {
                Tok::Word(w) => w.clone(),
                Tok::Quoted(q) => quote(q),
                Tok::Path(p) => format!("[{p}]"),
                Tok::Colon => ":".into(),
                Tok::Semi => ";".into(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A preset or subtype: an optional `-` and 1–9 digits.
fn preset_num(s: &str) -> Option<i64> {
    let d = s.strip_prefix('-').unwrap_or(s);
    (!d.is_empty() && d.len() <= 9 && d.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())?
}

fn numbers_pair(w: &str) -> Option<(i64, i64)> {
    let (a, b) = w.split_once('/')?;
    Some((preset_num(a)?, preset_num(b)?))
}

/// What a refused line was about when it was refused: the writer answers
/// with the form that effect takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Within {
    /// The line's own frame (its step, its order, a transition).
    Line,
    /// An effect whose name was not read yet (its trigger, delay or name).
    Effect,
    /// An effect named so, outside the vocabulary.
    Unknown(String),
    /// A vocabulary effect: its name.
    Named(String),
}

/// Digits with an optional point: `50`, `0.5`.
fn bare_number(w: &str) -> bool {
    !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

/// An effect the text gives a duration: not an instant one (appear,
/// disappear) and not transparency, which holds until the slide ends. The
/// writer's stencils record the same (a test holds the two together).
pub fn takes_duration(name: &str) -> bool {
    !matches!(name, "appear" | "disappear" | "transparency")
}

/// A word where an effect's shape goes that isn't one. The lead says
/// what goes there, not what the word was meant to be: the form that
/// follows says the rest.
fn target_answer(w: &str, name: &str) -> String {
    let c = cut(w);
    if w.is_empty() {
        format!("{name} needs its shape, like #5")
    } else if w.contains('¶') {
        if w.starts_with('#') {
            format!("{c}: a space goes between the shape and ¶ (#id ¶2)")
        } else {
            format!("{c}: the shape comes first, then the paragraph (#id ¶2)")
        }
    } else if name == "fill-color" && colour_word(w) {
        colour_answer(w)
    } else if w.starts_with('#') {
        format!("{c}: a shape is #id (1–10 digits)")
    } else if amount_like(w)
        || (bare_number(w) && matches!(name, "spin" | "grow-shrink" | "transparency"))
    {
        amount_here(w, name)
    } else if bare_number(w) {
        if takes_duration(name) {
            format!(
                "{c}: the shape goes here, like #5 (a duration ends in s and comes after the shape)"
            )
        } else {
            format!("{c}: the shape goes here, like #5")
        }
    } else if let Some(m) = misplaced(w, name) {
        m
    } else if w.strip_suffix('s').is_some_and(|d| parse_ms(d).is_ok()) {
        format!("{c}: the duration comes after the shape ({name} #id {c})")
    } else {
        format!("{c}: the shape goes here, like #5")
    }
}

/// An effect with sides, written without one.
fn side_needed(name: &str, class: &str) -> String {
    let d = if class == "exit" { "to" } else { "from" };
    format!(
        "{name} needs its side right after the name: {d}-top, {d}-right, {d}-bottom or {d}-left"
    )
}

/// The side word an effect with sides takes: `from-` for an entrance,
/// `to-` for an exit (a name ending in `-out`).
fn side_kind(name: &str) -> &'static str {
    if name.ends_with("-out") {
        "to"
    } else {
        "from"
    }
}

/// Words that name an amount: `50%`, `150%x`, `90°`, `to=150%`, `to`, `by`.
fn amount_like(w: &str) -> bool {
    let key = w.split_once('=').map(|(k, _)| k);
    w.contains('%')
        || w.ends_with('°')
        || w.ends_with("deg")
        || matches!(w, "to" | "by")
        || key.is_some_and(|k| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "to" | "by"
                    | "amount"
                    | "scale"
                    | "size"
                    | "angle"
                    | "degrees"
                    | "opacity"
                    | "transparency"
                    | "percent"
                    | "color"
                    | "colour"
            )
        })
}

/// A colour an agent may give fill-color: a name, a hex colour, `accent2`,
/// `rgb(…)`, `color=…`.
fn colour_word(w: &str) -> bool {
    let low = w.to_ascii_lowercase();
    let (key, val) = low.split_once('=').unwrap_or(("", low.as_str()));
    if matches!(key, "color" | "colour" | "fill") {
        return true;
    }
    // `#ff0000`; one of digits only is a shape id and never reaches here.
    val.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    }) || val.starts_with("rgb(")
        || val
            .strip_prefix("accent")
            .is_some_and(|n| n.len() == 1 && n.bytes().all(|b| b.is_ascii_digit()))
        || matches!(
            val,
            "red"
                | "green"
                | "blue"
                | "yellow"
                | "orange"
                | "purple"
                | "violet"
                | "pink"
                | "brown"
                | "black"
                | "white"
                | "gray"
                | "grey"
                | "cyan"
                | "magenta"
                | "gold"
                | "teal"
                | "navy"
        )
}

/// What fill-color writes, to a colour the agent gave it.
fn colour_answer(w: &str) -> String {
    format!(
        "{}: fill-color is written in the theme's accent 2 only, with no colour in the line (fill-color/2 #id)",
        cut(w)
    )
}

/// An amount in its place, right after the name, that isn't one this
/// effect takes there.
fn amount_here(w: &str, name: &str) -> String {
    let c = cut(w);
    match name {
        "grow-shrink" => format!(
            "{c}: grow-shrink's size is a percentage, like 150%, or a width and a height, like 150%x50% (under 100% shrinks)"
        ),
        "spin" => format!("{c}: spin's turn is in degrees, like 90°"),
        "transparency" | "fill-color" => amount_answer(w, name),
        _ => format!("{c}: {name} takes no amount"),
    }
}

/// An amount after the shape: where it goes, or that the effect takes none.
fn amount_answer(w: &str, name: &str) -> String {
    let c = cut(w);
    match name {
        "grow-shrink" => format!(
            "{c}: grow-shrink's size is a percentage right after the name, before the shape (grow-shrink 150%; under 100% shrinks)"
        ),
        "spin" => format!(
            "{c}: spin's turn is degrees right after the name, before the shape (spin 90°)"
        ),
        // What the writer writes (its stencil's `opacity: 0.5`).
        "transparency" => {
            format!("{c}: transparency's amount can't be chosen here (it is written at 50%)")
        }
        _ => format!("{c}: {name} takes no amount here"),
    }
}

/// A word that doesn't belong after an effect's shape, answered with
/// where it goes; None: no better answer than "unexpected". Only words the
/// text never accepts reach here.
fn misplaced(w: &str, name: &str) -> Option<String> {
    let low = w.to_ascii_lowercase();
    let key = low.split_once('=').map_or(low.as_str(), |(k, _)| k);
    let c = cut(w);
    if name == "fill-color" && colour_word(w) {
        return Some(colour_answer(w));
    }
    if amount_like(w) {
        return Some(amount_answer(w, name));
    }
    if w.starts_with('+') || matches!(key, "delay" | "wait" | "start") {
        return Some(format!(
            "{c}: a delay goes in front, before the colon (after +0.5s: {name} …)"
        ));
    }
    if low.strip_suffix("ms").is_some_and(bare_number) {
        return Some(format!(
            "{c}: a duration is in seconds (0.5s), after the shape"
        ));
    }
    if bare_number(w) {
        return Some(if name == "transparency" {
            amount_answer(w, name)
        } else if takes_duration(name) {
            format!("{c}: a duration ends in s ({c}s)")
        } else {
            format!("{c}: {name} is instant and takes no duration")
        });
    }
    if matches!(key, "dur" | "duration" | "time" | "length" | "speed") {
        return Some(format!("{c}: give the duration alone, like 0.5s"));
    }
    if [
        "repeat", "loop", "rewind", "autorev", "auto-rev", "accel", "decel", "smooth", "bounce",
    ]
    .iter()
    .any(|r| key.starts_with(r))
    {
        return Some(format!(
            "{c}: a repeat, rewind or smooth start/end can't be written here: set it in PowerPoint's Animation Pane (Timing, Effect Options)"
        ));
    }
    if key.starts_with("from-")
        || key.starts_with("to-")
        || matches!(key, "side" | "dir" | "direction" | "from")
    {
        return Some(if has_sides(name) {
            // The side the agent wrote, as the kind of word this effect takes.
            let d = side_kind(name);
            let given = key
                .strip_prefix("from-")
                .or_else(|| key.strip_prefix("to-"))
                .or_else(|| low.split_once('=').map(|(_, v)| v));
            let sd = given
                .filter(|s| matches!(*s, "top" | "right" | "bottom" | "left"))
                .unwrap_or("left");
            format!("{c}: the side comes right after the name ({name} {d}-{sd} #id)")
        } else {
            format!("{c}: {name} has no side")
        });
    }
    if matches!(
        key,
        "p" | "para" | "paras" | "paragraph" | "paragraphs" | "bullet" | "bullets"
    ) || (low.starts_with('p') && bare_number(&low[1..]))
    {
        return Some(format!(
            "{c}: a paragraph is ¶2, a range ¶2-4, or ¶bg (the box's background), after the shape"
        ));
    }
    if key.starts_with("part") {
        return Some(format!(
            "{c}: part takes nothing after it, and an effect on a part of a shape can't be written yet: animate the whole shape"
        ));
    }
    if Trigger::from_word(key).is_some()
        || matches!(
            key,
            "on-click"
                | "onclick"
                | "with-previous"
                | "withprevious"
                | "after-previous"
                | "afterprevious"
                | "trigger"
        )
    {
        return Some(format!(
            "{c}: the trigger goes in front, before the colon (with: {name} …)"
        ));
    }
    None
}

/// A word in front of the colon that is no trigger and no delay.
fn lead_answer(w: &str) -> String {
    let low = w.to_ascii_lowercase();
    let key = low.split_once('=').map_or(low.as_str(), |(k, _)| k);
    let c = cut(w);
    let number = |v: &str| bare_number(v.strip_suffix('s').unwrap_or(v));
    if w.starts_with('+') {
        format!("{c}: a delay is seconds with s, like +0.5s")
    } else if number(w) || matches!(key, "delay" | "wait") {
        format!("{c}: a delay is +0.5s, with its plus, before the colon (after +0.5s:)")
    } else if unvocab(w.split([':', '/']).next().unwrap_or(w)).is_some() {
        format!("{c}: a colon ends the trigger (click: {c} …)")
    } else {
        format!(
            "{c}: the trigger is click, with or after, then a delay like +0.5s if any, then `:`"
        )
    }
}

/// The lead before `:`: trigger words and a `+0.2s` delay.
fn lead(t: &mut Toks, default: Trigger) -> Result<(Trigger, i64), String> {
    let mut trig = None;
    let mut delay = None;
    loop {
        match t.peek() {
            Some(Tok::Colon) => {
                t.next();
                return Ok((trig.unwrap_or(default), delay.unwrap_or(0)));
            }
            Some(Tok::Word(w)) => {
                if let Some(tr) = Trigger::from_word(w) {
                    if trig.is_some() || delay.is_some() {
                        return Err(format!("{}: one trigger, before the delay", cut(w)));
                    }
                    trig = Some(tr);
                } else if let Some(d) = w.strip_prefix('+').and_then(|d| d.strip_suffix('s')) {
                    if delay.is_some() {
                        return Err(format!("{}: one delay", cut(w)));
                    }
                    delay = Some(parse_ms(d)?);
                } else if w.starts_with('-') {
                    return Err(format!("{}: a delay can't be negative", cut(w)));
                } else {
                    return Err(lead_answer(w));
                }
                t.next();
            }
            _ => return Err(format!("expected `:` at \"{}\"", cut(&t.rest()))),
        }
    }
}

fn blank_effect(trigger: Trigger, delay: i64) -> Effect {
    Effect {
        trigger,
        part: false,
        param: None,
        keep: false,
        delay,
        start: 0,
        dur: Some(0),
        class: None,
        preset: 0,
        subtype: 0,
        name: String::new(),
        dir: None,
        target: None,
        sets: None,
        path: None,
        vis: Vec::new(),
        motions: Vec::new(),
        accel: 0,
        decel: 0,
        auto_rev: false,
        repeat: Some(1000),
        fill: None,
        bhv: Vec::new(),
    }
}

fn effect_text(
    t: &mut Toks,
    trigger: Trigger,
    delay: i64,
    within: &mut Within,
) -> Result<Effect, String> {
    *within = Within::Effect;
    let mut e = blank_effect(trigger, delay);
    let head = t.next().ok_or("no effect after `:`")?;
    let raw_class = match &head {
        Tok::Quoted(c) => Some(c.clone()),
        Tok::Word(w) if w == "none" || CLASSES.contains(&w.as_str()) => {
            if t.word().is_some_and(|n| n.contains('/')) {
                Some(if w == "none" {
                    String::new()
                } else {
                    w.clone()
                })
            } else {
                None
            }
        }
        _ => None,
    };
    let head = match head {
        Tok::Word(w) => w,
        Tok::Quoted(_) => String::new(),
        other => {
            return Err(format!(
                "{}: an effect starts with its name",
                cut(&format!("{other:?}"))
            ))
        }
    };
    if let Some(class) = raw_class {
        let nums = t.word().unwrap_or("").to_string();
        let (p, s) = numbers_pair(&nums)
            .ok_or_else(|| format!("{}: preset/subtype, 1–9 digits each", cut(&nums)))?;
        t.next();
        e.class = (!class.is_empty()).then_some(class);
        e.preset = p;
        e.subtype = s;
        e.name = vocab(e.class_str(), p, s).0;
    } else {
        let (base, sub) = match head.split_once('/') {
            Some((b, s)) => {
                let Some(n) = preset_num(s) else {
                    let name = b.split(':').next().unwrap_or(b);
                    if unvocab(name).is_none() {
                        // `grow/shrink`: no name of the vocabulary before
                        // the slash, so the whole word is an unknown name.
                        *within = Within::Unknown(head.clone());
                        return Err(format!("{}: no effect has that name", cut(&head)));
                    }
                    // The refusal ends with that effect's own form.
                    *within = Within::Named(name.to_string());
                    let side_word = if has_sides(name) {
                        let d = side_kind(name);
                        let given = matches!(s, "top" | "right" | "bottom" | "left")
                            .then(|| format!(" ({name} {d}-{s} #id)"))
                            .unwrap_or_default();
                        format!(
                            "; a side is a word after the name: {d}-top, {d}-right, {d}-bottom or {d}-left{given}"
                        )
                    } else {
                        String::new()
                    };
                    return Err(format!(
                        "{}: after the / comes a number (PowerPoint's own variant of the effect){side_word}",
                        cut(&head)
                    ));
                };
                (b.to_string(), Some(n))
            }
            None => (head.clone(), None),
        };
        let (name, preset) = match base.split_once(':') {
            Some((n, p)) => (
                n.to_string(),
                Some(preset_num(p).ok_or_else(|| format!("{}: :N is 1–9 digits", cut(&head)))?),
            ),
            None => (base, None),
        };
        if preset.is_some() && name != "path" {
            return Err(format!("{}: only path takes :N", cut(&head)));
        }
        let Some((class, pid)) = unvocab(&name) else {
            *within = Within::Unknown(name.clone());
            return Err(format!("{}: no effect has that name", cut(&name)));
        };
        *within = Within::Named(name.clone());
        if t.word()
            .is_some_and(|n| numbers_pair(n).is_some() || n.contains('/'))
        {
            return Err(format!(
                "{name} is in the vocabulary: no preset numbers after it"
            ));
        }
        e.class = Some(class.into());
        e.preset = preset.unwrap_or(pid);
        e.subtype = sub.unwrap_or_else(|| usual_subtype(stem(&name)));
        if let Some(w) = t.word() {
            if let Some(sd) = w.strip_prefix("from-").or_else(|| w.strip_prefix("to-")) {
                if !has_sides(&name) {
                    return Err(format!("{}: {name} has no side", cut(w)));
                }
                if (class == "exit") != w.starts_with("to-") {
                    return Err(format!(
                        "{}: an entrance comes from-, an exit goes to-",
                        cut(w)
                    ));
                }
                e.subtype = side_subtype(sd)
                    .ok_or_else(|| format!("{}: a side is top, right, bottom or left", cut(w)))?;
                t.next();
            } else if has_sides(&name) && sub.is_none() {
                return Err(side_needed(&name, class));
            }
        } else if has_sides(&name) && sub.is_none() {
            return Err(side_needed(&name, class));
        }
        if has_sides(&name) {
            e.dir = side(e.subtype);
        }
        if let Some(w) = t.word().map(str::to_string) {
            if name == "spin" {
                if let Some(d) = w.strip_suffix('°') {
                    e.param = Some(Param::Spin(parse_milli(d)?));
                    t.next();
                }
            } else if name == "grow-shrink" && w.ends_with('%') {
                let (x, y) = match w.split_once("%x") {
                    Some((x, y)) => (x.to_string(), y.strip_suffix('%').unwrap_or(y).to_string()),
                    None => {
                        let x = w.strip_suffix('%').unwrap_or(&w).to_string();
                        (x.clone(), x)
                    }
                };
                // `150x50%`: not a size the text writes; the answer says
                // the forms it takes.
                let numeric = |v: &str| {
                    v.bytes()
                        .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
                };
                if !numeric(&x) || !numeric(&y) {
                    return Err(amount_here(&w, &name));
                }
                e.param = Some(Param::Scale(parse_milli(&x)?, parse_milli(&y)?));
                t.next();
            }
        }
        e.name = name;
    }
    if let Some(Tok::Path(p)) = t.peek() {
        if e.name != "path" && raw_class_is_none(&e) {
            return Err("only a path effect has a [path]".into());
        }
        if !path_ok(p) {
            return Err("a path holds M L C Z E, numbers, spaces, . - ,".into());
        }
        e.path = Some(p.clone());
        t.next();
    }
    let target = t.word().unwrap_or("").to_string();
    e.target = if target == "#none" {
        None
    } else {
        Some(Target::Shape(
            spid(target.strip_prefix('#')).ok_or_else(|| target_answer(&target, &e.name))?,
        ))
    };
    t.next();
    if let Some(Tok::Quoted(_)) = t.peek() {
        t.next();
    }
    let (mut paras, mut part, mut sets, mut dur) = (false, false, None, None);
    loop {
        let w = match t.peek() {
            None | Some(Tok::Semi) => break,
            Some(Tok::Word(w)) => w.clone(),
            Some(Tok::Path(_)) => {
                return Err(format!(
                    "a [path] comes right after path:N, before the shape: unexpected \"{}\"",
                    cut(&t.rest())
                ))
            }
            Some(_) => return Err(format!("unexpected \"{}\"", cut(&t.rest()))),
        };
        if let Some(p) = w.strip_prefix('¶') {
            if paras {
                return Err(format!("{}: one ¶", cut(&w)));
            }
            paras = true;
            let id = e
                .target
                .as_ref()
                .ok_or("¶ needs a shape")?
                .spid()
                .to_string();
            e.target = Some(if p == "bg" {
                Target::Bg(id)
            } else {
                let (a, b) = p.split_once('-').unwrap_or((p, p));
                let num = |v: &str| -> Result<u32, String> {
                    if v.is_empty() || v.len() > 9 || !v.bytes().all(|b| b.is_ascii_digit()) {
                        return Err(format!(
                            "{}: a paragraph is ¶2, a range ¶2-4, or ¶bg (the box's background)",
                            cut(&w)
                        ));
                    }
                    v.parse().map_err(|_| format!("{}: too large", cut(&w)))
                };
                let (a, b) = (num(a)?, num(b)?);
                if a == 0 || b < a {
                    return Err(format!("{}: ¶ counts from 1, low to high", cut(&w)));
                }
                Target::Paras(id, a - 1, b - 1)
            });
        } else if w == "part" {
            if part {
                return Err("one part".into());
            }
            part = true;
        } else if let Some(v) = w.strip_prefix("sets=") {
            if sets.is_some() {
                return Err("one sets=".into());
            }
            sets = Some(match v {
                "visible" => Some(true),
                "hidden" => Some(false),
                "none" => None,
                _ => return Err(format!("{}: sets=visible, hidden or none", cut(&w))),
            });
        } else if e.name == "fill-color" && colour_word(&w) {
            return Err(colour_answer(&w));
        } else if w.starts_with('#') {
            return Err(format!(
                "{}: one shape per effect (add another with `with:` for a second shape)",
                cut(&w)
            ));
        } else if let Some(m) = misplaced(&w, &e.name) {
            // Never a word the text accepts: a valid duration answers None.
            return Err(m);
        } else if w == "indefinite" || w.ends_with('s') {
            if dur.is_some() {
                return Err(format!("{}: one duration", cut(&w)));
            }
            dur = Some(if w == "indefinite" {
                None
            } else {
                if w.starts_with('-') {
                    return Err(format!("{}: a duration can't be negative", cut(&w)));
                }
                Some(parse_ms(&w[..w.len() - 1])?)
            });
        } else {
            return Err(format!("{}: unexpected", cut(&w)));
        }
        t.next();
    }
    e.part = part;
    e.dur = dur.unwrap_or(Some(0));
    e.sets = sets.unwrap_or_else(|| sets_for(e.class_str()));
    if let Some(v) = e.sets {
        // As PowerPoint writes them: an entrance's set at 0, an exit's in
        // the effect's last millisecond.
        let end = if v {
            Some(0)
        } else {
            e.dur.map(|d| i128::from((d - 1).max(0)) * 1000)
        };
        e.vis.push(Vis {
            end,
            target: e.target.clone(),
            visible: v,
        });
    }
    if let Some(p) = &e.path {
        // R18 orders paths by their behaviour's own end. The text has no
        // behaviour times (one line per effect, its duration only), so a
        // path read back ends with its effect: for the one `p:animMotion`
        // starting at 0 that a path effect is, as PowerPoint and the text
        // writer write it, the two are the same. An effect with several
        // timed behaviours is a `keep` line, kept as its XML.
        let end = e.dur.map(|d| i128::from(d) * 1000);
        e.motions.push((e.target.clone(), p.clone(), end));
    }
    Ok(e)
}

fn raw_class_is_none(e: &Effect) -> bool {
    e.name != "other"
}

/// Effects separated by `;`, then nothing.
fn effects_line(
    t: &mut Toks,
    default: Trigger,
    within: &mut Within,
) -> Result<Vec<Effect>, String> {
    let mut out = Vec::new();
    *within = Within::Effect;
    let (tr, d) = lead(t, default)?;
    out.push(effect_text(t, tr, d, within)?);
    while let Some(Tok::Semi) = t.peek() {
        t.next();
        *within = Within::Effect;
        let (tr, d) = lead(t, Trigger::With)?;
        out.push(effect_text(t, tr, d, within)?);
    }
    *within = Within::Line;
    if t.peek().is_some() {
        return Err(format!("unexpected \"{}\"", cut(&t.rest())));
    }
    Ok(out)
}

/// A `with:` or `after:` effect written on a line of its own (`t` at its
/// trigger word; `line` may lead with a step number): it belongs on the
/// line of the click it plays in, after ` ; `. The answer ends with that
/// line, which is written; an effect that can't be read says why instead.
fn lone_effect(
    t: &mut Toks,
    line: &str,
    step: Option<&(usize, String)>,
    within: &mut Within,
) -> String {
    let rest = if t.i == 0 {
        line
    } else {
        line.split_once(char::is_whitespace)
            .map_or(line, |(_, r)| r.trim_start())
    };
    let what = format!(
        "\"{}\": a with: or after: effect continues the line of the click it plays in, after \" ; \"",
        cut(line)
    );
    if let Err(e) = effects_line(t, Trigger::With, within) {
        return format!("{what}; and {e}");
    }
    *within = Within::Line;
    match step {
        Some((n, s)) => format!("{what}: line {n} as \"{s} ; {rest}\""),
        // Its trigger word becomes the on-load step's lead: `with +0.5s:`
        // reads `on-load +0.5s:`, `after:` reads `on-load after:`.
        None => {
            let open = match rest.strip_prefix("with") {
                Some(r) => format!("on-load{r}"),
                None => format!("on-load {rest}"),
            };
            format!("{what}; with no click before it, it plays as the slide opens: \"{open}\"")
        }
    }
}

/// Starts from triggers, delays and durations, as PowerPoint lays them
/// out: a `with` starts with its group, an `after` (or a click) starts a
/// new group when everything before it has ended.
pub fn lay_out(effects: &mut [Effect]) {
    let (mut group_start, mut group_end) = (0i64, 0i64);
    for (i, e) in effects.iter_mut().enumerate() {
        if i > 0 && e.trigger != Trigger::With {
            group_start = group_end;
        }
        e.start = group_start.saturating_add(e.delay);
        if let Some(end) = e.end() {
            group_end = group_end.max(end);
        }
    }
}

fn parse_transition(t: &mut Toks) -> Result<Transition, String> {
    let mut tr = Transition {
        kind: String::new(),
        element: None,
        dir: None,
        orient: None,
        dur: 0,
        advance_after: None,
        advance_on_click: true,
        morph: None,
    };
    let kind = t.word().ok_or("transition: which?")?.to_string();
    t.next();
    match kind.split_once(':') {
        // Before R14 named it, the writer took checkerboard as
        // `other:checker`: that text still reads as `checker`. No other
        // kind was written so; its options would be dropped, so say its
        // name instead.
        Some(("other", "checker")) => tr.kind = "checker".into(),
        Some(("other", e)) if TRANSITION_KINDS.contains(&e) => {
            return Err(format!("transition {kind}: write {e}, the name it has now"))
        }
        Some(("other", e)) if !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()) => {
            tr.kind = "other".into();
            tr.element = Some(e.to_string());
        }
        Some(_) => return Err(format!("transition {kind}: only other takes :element")),
        None => tr.kind = kind.clone(),
    }
    if !(matches!(
        tr.kind.as_str(),
        "none" | "fade" | "fade-black" | "cut" | "cut-black" | "morph" | "other"
    ) || TRANSITION_KINDS.contains(&tr.kind.as_str()))
    {
        return Err(format!("transition {kind}: not one Chimaera knows"));
    }
    let mut seen: HashSet<&'static str> = HashSet::new();
    let mut once = |what: &'static str| -> Result<(), String> {
        if seen.insert(what) {
            Ok(())
        } else {
            Err(format!("transition: {what} twice"))
        }
    };
    while let Some(tok) = t.next() {
        let Tok::Word(w) = tok else {
            return Err(format!("transition: unexpected \"{}\"", t.rest()));
        };
        match w.as_str() {
            "after" => {
                once("after")?;
                let v = t
                    .word()
                    .and_then(|v| v.strip_suffix('s'))
                    .ok_or("after needs a time like 3s")?
                    .to_string();
                tr.advance_after = Some(parse_ms(&v)?);
                t.next();
            }
            "no-click" => {
                once("no-click")?;
                tr.advance_on_click = false;
            }
            "by-object" | "by-word" | "by-char" => {
                once("by-")?;
                if tr.kind != "morph" {
                    return Err(format!("{w}: only morph"));
                }
                tr.morph = Some(
                    match w.as_str() {
                        "by-word" => "byWord",
                        "by-char" => "byChar",
                        _ => "byObject",
                    }
                    .into(),
                );
            }
            w if w.starts_with("dir=") => {
                once("dir")?;
                let d = &w[4..];
                if d.is_empty() || d.len() > 16 || !d.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return Err(format!("{w}: dir=l, r, u, d …"));
                }
                tr.dir = Some(d.to_string());
            }
            w if w.starts_with("orient=") => {
                once("orient")?;
                let o = &w[7..];
                if o.is_empty() || o.len() > 16 || !o.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return Err(format!("{w}: orient=horz or vert"));
                }
                tr.orient = Some(o.to_string());
            }
            w if w.ends_with('s') && !w.starts_with('-') => {
                once("duration")?;
                tr.dur = parse_ms(&w[..w.len() - 1])?;
            }
            w => return Err(format!("transition: {w}: unexpected")),
        }
    }
    if !seen.contains("duration") {
        return Err("transition: give its duration, like 0.5s".into());
    }
    if tr.kind == "morph" && tr.morph.is_none() {
        tr.morph = Some("byObject".into());
    }
    Ok(tr)
}

/// The text `render` writes, read back into a timeline. It refuses what it
/// would have to guess: each error names the line and the reason. Names in
/// quotes are labels only; ids carry the meaning.
pub fn parse_text(text: &str) -> Result<Timeline, String> {
    parse_text_within(text).map_err(|(m, _)| m)
}

/// `parse_text`, a refusal with what it was about.
pub fn parse_text_within(text: &str) -> Result<Timeline, (String, Within)> {
    let mut within = Within::Line;
    parse_lines(text, &mut within).map_err(|m| (m, within))
}

fn parse_lines(text: &str, within: &mut Within) -> Result<Timeline, String> {
    let mut tl = Timeline::default();
    let mut keeps: Vec<(usize, usize, Effect)> = Vec::new();
    let mut step_seen: HashSet<usize> = HashSet::new();
    let mut keep_seen: HashSet<(usize, usize)> = HashSet::new();
    let mut cur: Option<usize> = None;
    let mut triggers_started = false;
    // The step lines read: (step, line number, text).
    let mut step_lines: Vec<(usize, usize, String)> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let at = |e: String| format!("line {}: {e}", n + 1);
        *within = Within::Line;
        let line = line.trim();
        // Empty, or derived (`= after click 2: …`, what emphasis holds):
        // nothing to read back.
        if line.is_empty() || line.starts_with('=') {
            continue;
        }
        let mut t = Toks {
            t: lex(line).map_err(at)?,
            i: 0,
        };
        let first = t.word().unwrap_or("").to_string();
        // Steps come in order: the same step again (its keep lines) or the next.
        let mut step_at = |k: usize, t_started: bool| -> Result<(), String> {
            if t_started {
                return Err("steps come before trigger lines".into());
            }
            let ok = match cur {
                None => k <= 1,
                Some(c) => k == c || k == c + 1,
            };
            if !ok {
                return Err(match cur {
                    Some(c) if k < c => format!("step {k} after step {c}: steps go in order"),
                    Some(c) => format!("step {k} after step {c}: a step is missing"),
                    None => format!("step {k} first: steps start at on-load or 1 click"),
                });
            }
            cur = Some(k);
            Ok(())
        };
        if first == "transition" && t.t.get(1) == Some(&Tok::Colon) {
            if tl.transition.is_some() {
                return Err(at("a second transition line".into()));
            }
            t.i = 2;
            tl.transition = Some(parse_transition(&mut t).map_err(at)?);
        } else if first == "keep" {
            t.next();
            let addr = t.word().unwrap_or("").to_string();
            t.next();
            let (k, i) = addr
                .split_once('.')
                .and_then(|(a, b)| {
                    let ok = |v: &str| {
                        !v.is_empty() && v.len() <= 4 && v.bytes().all(|c| c.is_ascii_digit())
                    };
                    (ok(a) && ok(b))
                        .then(|| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))?
                })
                .filter(|(_, i)| *i >= 1)
                .ok_or_else(|| {
                    at(format!(
                        "{}: keep is addressed step.index (from 1)",
                        cut(&addr)
                    ))
                })?;
            if k > CLICKS_MAX {
                return Err(at(format!("more than {CLICKS_MAX} clicks")));
            }
            step_at(k, triggers_started).map_err(at)?;
            if !keep_seen.insert((k, i)) {
                return Err(at(format!("keep {k}.{i} twice")));
            }
            *within = Within::Effect;
            let (tr, d) = lead(&mut t, Trigger::Click).map_err(at)?;
            let mut e = effect_text(&mut t, tr, d, within).map_err(at)?;
            *within = Within::Line;
            e.keep = true;
            if t.peek().is_some() {
                return Err(at(format!("unexpected \"{}\"", cut(&t.rest()))));
            }
            keeps.push((k, i, e));
        } else if first == "trigger" {
            triggers_started = true;
            t.next();
            let who = t.word().unwrap_or("").to_string();
            let id = if who == "#none" {
                None
            } else {
                Some(
                    spid(who.strip_prefix('#'))
                        .ok_or_else(|| at(format!("{}: trigger #id", cut(&who))))?,
                )
            };
            t.next();
            if let Some(Tok::Quoted(_)) = t.peek() {
                t.next();
            }
            let mut effects = effects_line(&mut t, Trigger::Click, within).map_err(at)?;
            lay_out(&mut effects);
            match tl.interactive.last_mut() {
                Some(last) if last.trigger == id => last.clicks.push(effects),
                _ => tl.interactive.push(Interactive {
                    trigger: id,
                    clicks: vec![effects],
                }),
            }
        } else {
            let (k, default) = if first == "on-load" {
                t.next();
                (0, Trigger::With)
            } else {
                let ok = !first.is_empty()
                    && first.len() <= 4
                    && first.bytes().all(|b| b.is_ascii_digit());
                let k = if ok {
                    first.parse::<usize>().unwrap_or(0)
                } else {
                    0
                };
                t.next();
                // `with: …` or `2 with: …` on a line of its own: an effect
                // that plays with or after another continues that one's line.
                let lone = |w: Option<&str>| {
                    matches!(
                        w.and_then(Trigger::from_word),
                        Some(Trigger::With | Trigger::After)
                    )
                };
                if lone(Some(&first)) || (ok && lone(t.word())) {
                    let numbered = !lone(Some(&first));
                    t.i = if numbered { 1 } else { 0 };
                    // `2 with:` continues step 2's line when there is one,
                    // otherwise (and bare) the last step line.
                    let step = step_lines
                        .iter()
                        .rfind(|(s, _, _)| numbered && *s == k)
                        .or(step_lines.last())
                        .map(|(_, n, l)| (*n, l.clone()));
                    return Err(at(lone_effect(&mut t, line, step.as_ref(), within)));
                }
                if !ok || k == 0 || t.word() != Some("click") {
                    return Err(at(format!(
                        "\"{}\": a line is on-load:, N click:, keep N.i, trigger #id or transition:",
                        cut(line)
                    )));
                }
                t.next();
                (k, Trigger::Click)
            };
            if k > CLICKS_MAX {
                return Err(at(format!("more than {CLICKS_MAX} clicks")));
            }
            step_at(k, triggers_started).map_err(at)?;
            if !step_seen.insert(k) {
                return Err(at(format!(
                    "{} twice",
                    if k == 0 {
                        "on-load".to_string()
                    } else {
                        format!("{k} click")
                    }
                )));
            }
            let effects = effects_line(&mut t, default, within).map_err(at)?;
            if tl.steps.len() <= k {
                tl.steps.resize(k + 1, Vec::new());
            }
            tl.steps[k] = effects;
            step_lines.push((k, n + 1, line.to_string()));
        }
    }
    *within = Within::Line;
    keeps.sort_by_key(|(k, i, _)| (*k, *i));
    for (k, i, e) in keeps {
        if tl.steps.len() <= k {
            tl.steps.resize(k + 1, Vec::new());
        }
        let step = &mut tl.steps[k];
        if i - 1 > step.len() {
            return Err(format!(
                "keep {k}.{i}: step {k} has only {} effects before it",
                step.len()
            ));
        }
        step.insert(i - 1, e);
    }
    if tl.steps[0]
        .first()
        .is_some_and(|e| e.trigger == Trigger::Click)
    {
        return Err("on-load can't start with a click: put it in 1 click".into());
    }
    for (k, step) in tl.steps.iter().enumerate().skip(1) {
        if step.is_empty() {
            return Err(format!("{k} click has no effects"));
        }
    }
    for step in &mut tl.steps {
        lay_out(step);
    }
    Ok(tl)
}
