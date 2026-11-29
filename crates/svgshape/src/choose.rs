//! Native shapes or an SVG picture: the rule, as a pure function of a
//! converter report. The same rule as `svg/choose.py`, line for line and
//! word for word (`svg/tests/choose_vectors.json` holds both to the same
//! answers), so the harness and the plugin never disagree.
//!
//! Native shapes are chosen only when nothing visible is lost and the
//! figure stays editable: the converter dropped nothing, every
//! approximation it made is on the short list of ones nobody sees, and it
//! made something and no more objects than the cap. Otherwise the SVG is
//! kept as a picture. Asking for shapes never forces a lossy conversion.

use std::collections::BTreeMap;

use crate::Report;

/// Objects on one slide past which native shapes are refused: the largest
/// figure measured in PowerPoint before each shape starts to cost more to
/// ungroup, recolour and move (`svg/choose.py` has the numbers).
pub const SHAPE_CAP: u32 = 800;

/// Approximations that change nothing a person sees. Everything else,
/// including one this rule has never heard of, stops native shapes.
pub const SMALL_APPROX: &[&str] = &["stroke-dashoffset ignored (dashes start at the line start)"];

pub fn is_visible(key: &str) -> bool {
    !SMALL_APPROX.contains(&key)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Shapes,
    Picture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefer {
    Shapes,
    Picture,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub mode: Mode,
    /// One line, for the agent.
    pub reason: String,
    /// Shapes, text boxes and pictures the converter made.
    pub objects: u32,
    /// What stopped native shapes, most frequent first.
    pub lost: Vec<String>,
}

fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn n_of(count: u32, noun: &str) -> String {
    let plural = if count == 1 {
        noun.to_string()
    } else if noun.ends_with('x') {
        format!("{noun}es")
    } else {
        format!("{noun}s")
    };
    format!("{} {plural}", thousands(count))
}

/// "a x3, b, and 2 more": most frequent first, then by name.
fn listed(items: &BTreeMap<String, u32>) -> (String, Vec<String>) {
    let mut order: Vec<(&String, &u32)> = items.iter().filter(|(_, v)| **v > 0).collect();
    order.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let names: Vec<String> = order
        .iter()
        .map(|(k, v)| {
            if **v > 1 {
                format!("{k} x{v}")
            } else {
                (*k).clone()
            }
        })
        .collect();
    let limit = 3;
    let mut shown = names
        .iter()
        .take(limit)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > limit {
        shown.push_str(&format!(", and {} more", names.len() - limit));
    }
    (shown, names)
}

/// What Python's `str.strip()` removes: Rust's white space and the four
/// information separators U+001C to U+001F.
fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Where Python's `str.splitlines()` ends a line (only the first line is
/// read, so `\r\n` needs no case of its own).
fn py_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r'
            | '\u{b}'
            | '\u{c}'
            | '\u{1c}'
            | '\u{1d}'
            | '\u{1e}'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

pub fn choose(report: &Report, prefer: Prefer, cap: u32) -> Choice {
    let objects = report.objects();
    let get = |k: &str| report.stats.get(k).copied().unwrap_or(0);
    if prefer == Prefer::Picture {
        return Choice {
            mode: Mode::Picture,
            reason: "picture: asked for (exact look, vector in PowerPoint, PNG fallback elsewhere)"
                .into(),
            objects,
            lost: Vec::new(),
        };
    }
    // An empty message is no error, as in Python, where "" is false.
    if let Some(e) = report.error.as_deref().filter(|e| !e.is_empty()) {
        let e = e.trim_matches(py_space);
        let first = if e.is_empty() {
            "no message".to_string()
        } else {
            e.split(py_line_break)
                .next()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect()
        };
        return Choice {
            mode: Mode::Picture,
            reason: format!("picture: the converter failed on this SVG ({first})"),
            objects,
            lost: vec!["converter failed".into()],
        };
    }
    if report.warn.values().any(|v| *v > 0) {
        let (shown, names) = listed(&report.warn);
        return Choice {
            mode: Mode::Picture,
            reason: format!("picture: native shapes would drop {shown}"),
            objects,
            lost: names,
        };
    }
    let visible: BTreeMap<String, u32> = report
        .approx
        .iter()
        .filter(|(k, v)| is_visible(k) && **v > 0)
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    if !visible.is_empty() {
        let (shown, names) = listed(&visible);
        return Choice {
            mode: Mode::Picture,
            reason: format!("picture: native shapes would draw it differently ({shown})"),
            objects,
            lost: names,
        };
    }
    if objects == 0 {
        return Choice {
            mode: Mode::Picture,
            reason: "picture: the converter found nothing it can draw as shapes".into(),
            objects: 0,
            lost: vec!["nothing drawn".into()],
        };
    }
    if objects > cap {
        return Choice {
            mode: Mode::Picture,
            reason: format!(
                "picture: {} objects is over the {} a slide stays easy to edit with",
                thousands(objects),
                thousands(cap)
            ),
            objects,
            lost: vec!["over the cap".into()],
        };
    }
    let mut parts = vec![n_of(get("shapes"), "shape")];
    if get("text boxes") > 0 {
        parts.push(n_of(get("text boxes"), "live text box"));
    }
    if get("pictures") > 0 {
        parts.push(n_of(get("pictures"), "picture"));
    }
    let minor: u32 = report.approx.values().sum();
    let tail = if minor == 0 {
        "nothing dropped".to_string()
    } else {
        format!("nothing dropped, {}", n_of(minor, "small approximation"))
    };
    Choice {
        mode: Mode::Shapes,
        reason: format!("shapes: {}, {tail}", parts.join(", ")),
        objects,
        lost: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(stats: &[(&str, u32)], warn: &[(&str, u32)], approx: &[(&str, u32)]) -> Report {
        let m = |x: &[(&str, u32)]| x.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        Report {
            stats: m(stats),
            warn: m(warn),
            approx: m(approx),
            error: None,
        }
    }

    #[test]
    fn a_clean_icon_is_shapes() {
        let c = choose(
            &report(&[("shapes", 11), ("groups", 1)], &[], &[]),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(c.mode, Mode::Shapes);
        assert_eq!(c.reason, "shapes: 11 shapes, nothing dropped");
        assert_eq!(c.objects, 11);
    }

    #[test]
    fn a_plot_says_its_text_is_live() {
        let c = choose(
            &report(
                &[
                    ("shapes", 66),
                    ("text boxes", 29),
                    ("pictures", 1),
                    ("groups", 12),
                ],
                &[],
                &[],
            ),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(
            c.reason,
            "shapes: 66 shapes, 29 live text boxes, 1 picture, nothing dropped"
        );
        assert_eq!(c.objects, 96);
        let one = choose(
            &report(&[("shapes", 1), ("text boxes", 1)], &[], &[]),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(
            one.reason,
            "shapes: 1 shape, 1 live text box, nothing dropped"
        );
    }

    #[test]
    fn anything_dropped_is_a_picture_and_names_it() {
        let c = choose(
            &report(
                &[("shapes", 200)],
                &[
                    ("mask dropped", 1),
                    ("clip-path dropped (not a single convex shape)", 276),
                ],
                &[],
            ),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(c.mode, Mode::Picture);
        assert_eq!(
            c.reason,
            "picture: native shapes would drop clip-path dropped (not a single convex shape) x276, mask dropped"
        );
        let many = choose(
            &report(
                &[("shapes", 5)],
                &[("a", 1), ("b", 1), ("c", 1), ("d", 1), ("e", 1)],
                &[],
            ),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(
            many.reason,
            "picture: native shapes would drop a, b, c, and 2 more"
        );
        assert_eq!(many.lost.len(), 5);
    }

    #[test]
    fn approximations_split_into_seen_and_unseen() {
        let seen = choose(
            &report(&[("shapes", 5)], &[], &[("some future shortcut", 1)]),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(
            seen.reason,
            "picture: native shapes would draw it differently (some future shortcut)"
        );
        let small = choose(
            &report(&[("shapes", 5)], &[], &[(SMALL_APPROX[0], 2)]),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(
            small.reason,
            "shapes: 5 shapes, nothing dropped, 2 small approximations"
        );
    }

    #[test]
    fn the_cap_an_error_nothing_and_a_wish() {
        let over = choose(
            &report(&[("shapes", 1547)], &[], &[]),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(
            over.reason,
            "picture: 1,547 objects is over the 800 a slide stays easy to edit with"
        );
        let at = choose(
            &report(&[("shapes", SHAPE_CAP)], &[], &[]),
            Prefer::Shapes,
            SHAPE_CAP,
        );
        assert_eq!(at.mode, Mode::Shapes);
        let none = choose(&report(&[], &[], &[]), Prefer::Shapes, SHAPE_CAP);
        assert_eq!(
            none.reason,
            "picture: the converter found nothing it can draw as shapes"
        );
        let mut failed = report(&[], &[], &[]);
        failed.error = Some("not readable XML (x)\nmore".into());
        assert_eq!(
            choose(&failed, Prefer::Shapes, SHAPE_CAP).reason,
            "picture: the converter failed on this SVG (not readable XML (x))"
        );
        let asked = choose(
            &report(&[("shapes", 3)], &[], &[]),
            Prefer::Picture,
            SHAPE_CAP,
        );
        assert_eq!(asked.mode, Mode::Picture);
        assert!(asked.reason.starts_with("picture: asked for"));
    }
}
