//! The contract's golden JSON, written as the TypeScript parser writes it
//! (`JSON.stringify(v, null, 2)`, keys in the contract's order): the
//! golden tests compare it byte for byte. Test-only.

use super::*;

/// JSON with its keys in the order written: the contract's goldens are
/// `JSON.stringify(v, null, 2)`, compared byte for byte.
#[derive(Debug, Clone, PartialEq)]
pub enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

impl J {
    fn s(v: &str) -> J {
        J::Str(v.to_string())
    }
    fn opt_s(v: Option<&str>) -> J {
        v.map_or(J::Null, J::s)
    }
    fn n(v: i64) -> J {
        J::Num(v as f64)
    }
    fn obj(pairs: Vec<(&str, J)>) -> J {
        J::Obj(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// `JSON.stringify(self, null, 2)` and a final newline.
    pub fn pretty(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let pad = |out: &mut String, d: usize| {
            out.push('\n');
            for _ in 0..d {
                out.push_str("  ");
            }
        };
        match self {
            J::Null => out.push_str("null"),
            J::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            J::Num(v) => out.push_str(&js_number_text(*v)),
            J::Str(s) => js_string(s, out),
            J::Arr(a) if a.is_empty() => out.push_str("[]"),
            J::Obj(o) if o.is_empty() => out.push_str("{}"),
            J::Arr(a) => {
                out.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    pad(out, depth + 1);
                    v.write(out, depth + 1);
                }
                pad(out, depth);
                out.push(']');
            }
            J::Obj(o) => {
                out.push('{');
                for (i, (k, v)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    pad(out, depth + 1);
                    js_string(k, out);
                    out.push_str(": ");
                    v.write(out, depth + 1);
                }
                pad(out, depth);
                out.push('}');
            }
        }
    }

    /// As a serde value, for lookups in tests and tools.
    pub fn value(&self) -> Value {
        match self {
            J::Null => Value::Null,
            J::Bool(b) => json!(b),
            J::Num(v) if v.fract() == 0.0 && v.abs() < 9.0e15 => json!(*v as i64),
            J::Num(v) => json!(v),
            J::Str(s) => json!(s),
            J::Arr(a) => Value::Array(a.iter().map(J::value).collect()),
            J::Obj(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), v.value())).collect()),
        }
    }
}

/// ECMAScript's `Number.prototype.toString` for a finite number.
pub(crate) fn js_number_text(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if !v.is_finite() {
        return "null".into();
    }
    let a = v.abs();
    if (1e-6..1e21).contains(&a) {
        // Rust prints the shortest digits that round-trip, as ECMAScript
        // does, without an exponent in this range.
        return format!("{v}");
    }
    let s = format!("{v:e}");
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e}"),
        _ => s,
    }
}

/// `JSON.stringify` of a string.
fn js_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn effect_json(e: &Effect) -> J {
    let mut m = vec![
        ("trigger", J::s(e.trigger.word())),
        ("start", J::n(e.start)),
        ("dur", e.dur.map_or(J::Null, J::n)),
        ("class", J::opt_s(e.class.as_deref())),
        ("preset", J::n(e.preset)),
        ("subtype", J::n(e.subtype)),
        ("effect", J::s(&e.name)),
        ("dir", J::opt_s(e.dir)),
        (
            "target",
            e.target.as_ref().map_or(J::Null, |t| J::Str(t.key())),
        ),
        (
            "sets",
            J::opt_s(e.sets.map(|v| if v { "visible" } else { "hidden" })),
        ),
    ];
    if e.name == "path" {
        m.push(("path", J::opt_s(e.path.as_deref())));
    }
    J::obj(m)
}

pub fn clr_json(c: &Clr) -> J {
    J::obj(vec![
        ("type", J::s(&c.ty)),
        (
            "attrs",
            J::Obj(c.attrs.iter().map(|(k, v)| (k.clone(), J::s(v))).collect()),
        ),
        (
            "mods",
            J::Arr(
                c.mods
                    .iter()
                    .map(|(n, v)| J::obj(vec![("name", J::s(n)), ("val", J::opt_s(v.as_deref()))]))
                    .collect(),
            ),
        ),
    ])
}

fn held_color_json(c: &HeldColor) -> J {
    let mut m = Vec::new();
    if let Some(to) = &c.to {
        m.push(("to", clr_json(to)));
    }
    if !c.by.is_empty() {
        m.push(("by", J::Arr(c.by.iter().map(|b| clr_json(b)).collect())));
    }
    if c.solid {
        m.push(("solid", J::Bool(true)));
    }
    if let Some(on) = c.on {
        m.push(("on", J::Bool(on)));
    }
    J::obj(m)
}

/// A state in the golden's form (R31: held maps only when not empty).
pub fn state_json(s: &State) -> J {
    let pair = |(x, y): (f64, f64)| J::Arr(vec![J::Num(x), J::Num(y)]);
    let mut m = vec![
        ("hidden", J::Arr(s.hidden.iter().map(|h| J::s(h)).collect())),
        (
            "moved",
            J::Obj(s.moved.iter().map(|(k, v)| (k.clone(), pair(*v))).collect()),
        ),
    ];
    if !s.scale.is_empty() {
        m.push((
            "scale",
            J::Obj(s.scale.iter().map(|(k, v)| (k.clone(), pair(*v))).collect()),
        ));
    }
    if !s.turn.is_empty() {
        m.push((
            "turn",
            J::Obj(
                s.turn
                    .iter()
                    .map(|(k, v)| (k.clone(), J::Num(*v)))
                    .collect(),
            ),
        ));
    }
    if !s.opacity.is_empty() {
        m.push((
            "opacity",
            J::Obj(
                s.opacity
                    .iter()
                    .map(|(k, v)| (k.clone(), J::Num(*v)))
                    .collect(),
            ),
        ));
    }
    if !s.color.is_empty() {
        m.push((
            "color",
            J::Obj(
                s.color
                    .iter()
                    .map(|(k, c)| {
                        let parts = c
                            .parts()
                            .into_iter()
                            .filter_map(|(n, p)| p.map(|p| (n.to_string(), held_color_json(p))))
                            .collect();
                        (k.clone(), J::Obj(parts))
                    })
                    .collect(),
            ),
        ));
    }
    J::obj(m)
}

/// A Morph slide's R34 pairs in the golden's form: `from` the part of the
/// slide shown before, and both slides' shapes.
pub struct MorphOf<'a> {
    pub from: &'a str,
    pub prev: &'a morph::Shapes,
    pub cur: &'a morph::Shapes,
}

fn morph_json(m: &MorphOf) -> J {
    let p = morph::pairs(m.prev, m.cur);
    let id = |s: &morph::Shapes, i: usize| J::opt_s(s.shapes.get(i).map(|x| x.id.as_str()));
    let mut o = vec![
        ("from", J::s(m.from)),
        (
            "pairs",
            J::Arr(
                p.pairs
                    .iter()
                    .map(|(a, b, r)| J::Arr(vec![id(m.prev, *a), id(m.cur, *b), J::s(r.word())]))
                    .collect(),
            ),
        ),
        (
            "leave",
            J::Arr(p.leave.iter().map(|i| id(m.prev, *i)).collect()),
        ),
        (
            "arrive",
            J::Arr(p.arrive.iter().map(|i| id(m.cur, *i)).collect()),
        ),
    ];
    if let Some(why) = p.approximate {
        o.push(("approximate", J::s(why)));
    }
    J::obj(o)
}

/// One slide in the contract's golden format, keys in its order. `morph`:
/// for a Morph slide with a slide shown before it, the two slides' shapes.
pub fn golden_slide_j(part: &str, id: u32, tl: &Timeline, morph: Option<&MorphOf>) -> J {
    let transition = tl.transition.as_ref().map_or(J::Null, |t| {
        let mut o = vec![("kind", J::s(&t.kind)), ("dir", J::opt_s(t.dir.as_deref()))];
        if let Some(or) = &t.orient {
            o.push(("orient", J::s(or)));
        }
        o.extend([
            ("dur", J::n(t.dur)),
            ("advanceAfter", t.advance_after.map_or(J::Null, J::n)),
            ("advanceOnClick", J::Bool(t.advance_on_click)),
            ("morph", J::opt_s(t.morph.as_deref())),
        ]);
        J::obj(o)
    });
    let steps = J::Arr(
        tl.steps
            .iter()
            .map(|s| J::Arr(s.iter().map(effect_json).collect()))
            .collect(),
    );
    let mut m = vec![
        ("part", J::s(part)),
        ("id", J::n(i64::from(id))),
        ("transition", transition),
        ("steps", steps),
        (
            "states",
            J::Arr(states(tl).iter().map(state_json).collect()),
        ),
        ("interactive", J::n(tl.interactive.len() as i64)),
    ];
    if let Some(mo) = morph {
        m.push(("morphPairs", morph_json(mo)));
    }
    if let Some(why) = tl.skipped {
        m.push(("approximate", J::s(why)));
    }
    J::obj(m)
}

/// One slide in the contract's golden format, as a value.
pub fn golden_slide(part: &str, id: u32, tl: &Timeline, morph: Option<&MorphOf>) -> Value {
    golden_slide_j(part, id, tl, morph).value()
}

/// A deck's golden file, as the TypeScript parser writes it.
pub fn golden_deck_text(
    deck: &str,
    slides: &[(String, u32, &Timeline, Option<MorphOf>)],
) -> String {
    J::obj(vec![
        ("deck", J::s(deck)),
        (
            "slides",
            J::Arr(
                slides
                    .iter()
                    .map(|(p, id, tl, m)| golden_slide_j(p, *id, tl, m.as_ref()))
                    .collect(),
            ),
        ),
    ])
    .pretty()
}
