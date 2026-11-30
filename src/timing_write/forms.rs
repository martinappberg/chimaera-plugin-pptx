//! The form each effect takes in the timeline text, said at the end of a
//! refusal with a line that would be written, so an agent's next call can
//! be right. Built from the stencils, so it names only what is written.

use crate::timing::{self, Within};

use super::stencil::{self, EFFECTS, PATHS};

/// Where a paragraph target goes, the same for every effect but a path.
const PARAS: &str = " [¶2|¶2-4|¶bg]";

/// A recorded duration as the text writes it (`[0.5s]`), or what an
/// effect without one takes.
fn dur_part(name: &str) -> String {
    match recorded(name).and_then(|s| s.dur) {
        Some(0) => " (instant: no duration)".into(),
        Some(d) => format!(" [{}s]", timing::secs(d)),
        None => String::new(),
    }
}

/// The stencil an effect name is written from by default.
fn recorded(name: &str) -> Option<&'static stencil::Stencil> {
    let (class, preset) = timing::unvocab(name)?;
    let usual = timing::usual_subtype(timing::stem(name));
    EFFECTS
        .iter()
        .filter(|s| s.class == class && (class == "path" || s.preset == preset))
        .find(|s| class == "path" || timing::has_sides(name) || s.subtype == usual)
        .or_else(|| {
            EFFECTS
                .iter()
                .find(|s| s.class == class && s.preset == preset)
        })
}

/// The subtypes written besides the usual one (`/26`), for a name
/// without sides.
fn variants(name: &str) -> Vec<i64> {
    let Some((class, preset)) = timing::unvocab(name) else {
        return Vec::new();
    };
    if class == "path" || timing::has_sides(name) {
        return Vec::new();
    }
    let usual = timing::usual_subtype(timing::stem(name));
    let mut v: Vec<i64> = EFFECTS
        .iter()
        .filter(|s| s.class == class && s.preset == preset && s.subtype != usual)
        .map(|s| s.subtype)
        .collect();
    let mut seen = Vec::new();
    v.retain(|s| {
        let fresh = !seen.contains(s);
        seen.push(*s);
        fresh
    });
    v
}

/// The name as it is written: `fill-color/2` where only another subtype
/// than the usual one is written.
fn written_name(name: &str) -> String {
    let usual = timing::usual_subtype(timing::stem(name));
    match recorded(name) {
        Some(s) if s.class != "path" && !timing::has_sides(name) && s.subtype != usual => {
            format!("{name}/{}", s.subtype)
        }
        _ => name.to_string(),
    }
}

/// The path presets: `63 line right, 35 line left, …`.
fn presets() -> String {
    PATHS
        .iter()
        .map(|(p, n)| format!("{p} {n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A vocabulary effect's form: what follows the trigger, in brackets what
/// may be left out.
pub(super) fn form(name: &str) -> Option<String> {
    let (class, _) = timing::unvocab(name)?;
    recorded(name)?;
    let dur = dur_part(name);
    Some(match name {
        "grow-shrink" => format!(
            "grow-shrink [150%|150%x50%] #id{PARAS}{dur}: the size right after the name, 150% if none (under 100% shrinks)"
        ),
        "spin" => format!(
            "spin [90°] #id{PARAS}{dur}: the turn in degrees right after the name, 360° if none"
        ),
        "transparency" => format!(
            "transparency #id{PARAS}: it fades the shape to 50% and holds that until the slide ends; this tool writes no other amount and no duration (another amount: PowerPoint's Animation Pane)"
        ),
        "teeter" => format!("teeter #id{PARAS}{dur}: a duration in hundredths of a second"),
        "fill-color" => format!(
            "fill-color/2 #id{PARAS}{dur}: it fills the shape with the theme's accent 2; this tool writes no other colour (another: PowerPoint's Animation Pane)"
        ),
        "path" => format!(
            "path:N [M 0 0 L 0.25 0 E] #id{dur}: N is one of PowerPoint's presets ({}); the path in fractions of the slide from where the shape is, in M L C Z E and numbers",
            presets()
        ),
        _ if timing::has_sides(name) => {
            let d = if class == "exit" { "to" } else { "from" };
            format!("{name} {d}-top|{d}-right|{d}-bottom|{d}-left #id{PARAS}{dur}")
        }
        _ => {
            let v = variants(name);
            let alts: String = v.iter().map(|s| format!("|/{s}")).collect();
            if v.is_empty() {
                format!("{} #id{PARAS}{dur}", written_name(name))
            } else {
                format!("{name}[{}] #id{PARAS}{dur}", &alts[1..])
            }
        }
    })
}

/// A line the writer takes for this effect on shape `id`.
pub(super) fn example(name: &str, id: u32) -> Option<String> {
    let (class, _) = timing::unvocab(name)?;
    let st = recorded(name)?;
    let dur = match st.dur {
        Some(0) | None => String::new(),
        Some(d) => format!(" {}s", timing::secs(d)),
    };
    Some(match name {
        "grow-shrink" => format!("click: grow-shrink 150% #{id}{dur}"),
        "spin" => format!("click: spin 90° #{id}{dur}"),
        "path" => format!("click: path:63 [M 0 0 L 0.25 0 E] #{id}{dur}"),
        _ if timing::has_sides(name) => {
            let d = if class == "exit" { "to" } else { "from" };
            format!("click: {name} {d}-left #{id}{dur}")
        }
        _ => format!("click: {} #{id}{dur}", written_name(name)),
    })
}

/// Every name the writer writes, as the text writes it.
pub(super) fn names() -> String {
    let mut out: Vec<String> = Vec::new();
    for s in EFFECTS {
        let n = if s.class == "path" {
            "path:N".to_string()
        } else {
            let (n, _) = timing::vocab(s.class, s.preset, s.subtype);
            written_name(&n)
        };
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out.join(", ")
}

/// A vocabulary name close to an unknown one.
fn suggest(name: &str) -> Option<String> {
    let low = name.to_ascii_lowercase();
    let case = if low == name {
        ""
    } else {
        " (names are lower case)"
    };
    if timing::unvocab(&low).is_some() {
        return Some(format!("{low}{case}"));
    }
    if timing::unvocab(&format!("{low}-in")).is_some() {
        return Some(format!("{low}-in or {low}-out{case}"));
    }
    // `fly-in-left`, `fly-in-from-left`: the side is a word of its own.
    for n in ["fly-in", "fly-out", "wipe-in", "wipe-out"] {
        if let Some(rest) = low.strip_prefix(n).and_then(|r| r.strip_prefix('-')) {
            let d = if n.ends_with("out") { "to" } else { "from" };
            let side = rest.rsplit('-').next().unwrap_or("left");
            let side = if matches!(side, "top" | "right" | "bottom" | "left") {
                side
            } else {
                "left"
            };
            return Some(format!("{n} {d}-{side} (the side is a word of its own)"));
        }
    }
    let to = match low.as_str() {
        "grow" | "shrink" | "scale" | "resize" | "pulse" | "grow/shrink" | "growshrink"
        | "grow-and-shrink" => "grow-shrink",
        "rotate" | "turn" | "rotation" | "spin-in" => "spin",
        "transparent" | "opacity" | "fade-to" => "transparency",
        "move" | "motion" | "motion-path" | "line" | "slide" => "path:N",
        "color" | "colour" | "fill" | "recolor" | "recolour" | "fill-colour" => "fill-color/2",
        "dim" | "darker" => "darken",
        "wobble" | "shake" | "wiggle" => "teeter",
        _ => return None,
    };
    Some(to.to_string())
}

/// A refusal `m` with its `tail`, a sentence of its own.
pub(super) fn ended(m: &str, tail: &str) -> String {
    if tail.is_empty() || m.ends_with('.') {
        format!("{m}{tail}")
    } else {
        format!("{m}.{tail}")
    }
}

/// What a refusal ends with: the form, and a line that would be written
/// on shape `id` (None: no example, the slide has no shape to animate).
/// `lead`: in a timeline, what starts the refused line's step in place of
/// `click: ` (`2 click: `), so an example is a line the timeline takes.
pub(super) fn tail(within: &Within, id: Option<u32>, lead: Option<&str>) -> String {
    let as_line = |ex: String| match (lead, ex.strip_prefix("click: ")) {
        (Some(l), Some(rest)) => format!("{l}{rest}"),
        _ => ex,
    };
    let general = || {
        let mut s = String::from(
            " An effect line: click|with|after [+0.5s]: <name> [side or amount] #id [¶2|¶2-4|¶bg] [0.5s]",
        );
        if let Some(id) = id {
            match lead {
                Some(l) => s.push_str(&format!(
                    ", like \"{l}fade-in #{id} 0.5s\" or \"{l}fade-in #{id} 0.5s; with +0.5s: grow-shrink 150% #{id} 2s\""
                )),
                None => s.push_str(&format!(
                    ", like \"click: fade-in #{id} 0.5s\" or \"with +0.5s: grow-shrink 150% #{id} 2s\""
                )),
            }
        }
        s.push('.');
        s
    };
    match within {
        Within::Line => String::new(),
        Within::Effect => general(),
        Within::Unknown(n) => {
            let mut s = String::new();
            if let Some(m) = suggest(n) {
                s.push_str(&format!(" The name may be {m}."));
            }
            s.push_str(&general());
            s.push_str(&format!(" Names written: {}.", names()));
            s
        }
        Within::Named(n) => match form(n) {
            Some(f) => {
                let mut s = format!(" {n} is written as: {f}");
                if let Some(ex) = id.and_then(|id| example(n, id)) {
                    s.push_str(&format!("; like \"{}\"", as_line(ex)));
                }
                s.push('.');
                s
            }
            // A name whose every variant is unwritten: say what is.
            None => format!(" Names written: {}.", names()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_has_a_form_and_an_example() {
        for n in names().split(", ") {
            let base = n.split(['/', ':']).next().unwrap();
            assert!(form(base).is_some(), "{n}");
            let ex = example(base, 5).unwrap();
            assert!(ex.starts_with("click: "), "{ex}");
        }
    }

    /// The text's own word on which effects take a duration agrees with
    /// what the writer's stencils record.
    #[test]
    fn the_text_knows_which_effects_take_a_duration() {
        for n in names().split(", ") {
            let base = n.split(['/', ':']).next().unwrap();
            let d = recorded(base).unwrap().dur;
            assert_eq!(
                timing::takes_duration(base),
                matches!(d, Some(d) if d > 0),
                "{base}: {d:?}"
            );
        }
    }
}
