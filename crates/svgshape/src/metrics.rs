//! Text widths without fonts. A text box never wraps and is anchored where
//! the SVG anchors its text, so a width only sizes the box and decides
//! whether a glyph placed by its own x continues the line before it: the
//! advance widths of the three metric families every office suite maps
//! fonts onto are enough.

/// Advance widths of the printable ASCII range (0x20..=0x7E), per 1000 em.
const SANS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
const SANS_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];
const SERIF: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611,
    556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722,
    722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500,
    278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Sans,
    Serif,
    Mono,
}

fn class_of(family: &str) -> (Class, f64) {
    let f = family.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| f.contains(w));
    if has(&["courier", "mono", "consolas", "menlo"]) {
        (Class::Mono, 1.0)
    } else if has(&[
        "times", "cambria", "georgia", "garamond", "roman", "serif", "palatino", "stix",
    ]) && !f.contains("sans")
    {
        (Class::Serif, 1.0)
    } else if has(&["dejavu", "verdana", "bitstream vera"]) {
        // Wider faces than Helvetica: matplotlib's default is one.
        (Class::Sans, 1.12)
    } else {
        (Class::Sans, 1.0)
    }
}

/// The width of `s` set in `family` at `size`, in the units of `size`.
pub(crate) fn text_width(s: &str, family: &str, size: f64, bold: bool) -> f64 {
    let (class, k) = class_of(family);
    let mut w = 0.0;
    for c in s.chars() {
        let u = c as u32;
        let adv = match class {
            Class::Mono => 600.0,
            _ if (0x20..=0x7E).contains(&u) => {
                let i = (u - 0x20) as usize;
                f64::from(match (class, bold) {
                    (Class::Serif, _) => SERIF[i],
                    (_, true) => SANS_BOLD[i],
                    _ => SANS[i],
                })
            }
            // East Asian wide characters take a full em.
            _ if (0x1100..=0x115F).contains(&u)
                || (0x2E80..=0xA4CF).contains(&u)
                || (0xAC00..=0xD7A3).contains(&u)
                || (0xF900..=0xFAFF).contains(&u)
                || (0xFF00..=0xFF60).contains(&u) =>
            {
                1000.0
            }
            // Combining marks and zero-width characters take none.
            _ if (0x0300..=0x036F).contains(&u)
                || (0x200B..=0x200F).contains(&u)
                || u == 0xFEFF =>
            {
                0.0
            }
            _ => 556.0,
        };
        w += adv;
    }
    w * k * size / 1000.0
}

/// (ascent, descent, x-height) as fractions of the size.
pub(crate) fn font_metrics(family: &str) -> (f64, f64, f64) {
    match class_of(family).0 {
        Class::Serif => (0.891, 0.216, 0.448),
        Class::Mono => (0.833, 0.300, 0.423),
        Class::Sans => (0.905, 0.212, 0.519),
    }
}

/// The family PowerPoint is given: the first one named, a generic name as
/// the face every Office install has.
pub(crate) fn family_name(families: &[usvg::FontFamily]) -> String {
    match families.first() {
        Some(usvg::FontFamily::Named(n)) if !n.trim().is_empty() => n.trim().to_string(),
        Some(usvg::FontFamily::Serif) => "Times New Roman".into(),
        Some(usvg::FontFamily::Monospace) => "Courier New".into(),
        _ => "Arial".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_follow_the_family() {
        let sans = text_width("Hello", "Arial", 10.0, false);
        assert!((sans - 22.78).abs() < 0.01, "{sans}");
        assert!(text_width("Hello", "Arial", 10.0, true) > sans);
        assert!(text_width("Hello", "Times New Roman", 10.0, false) < sans);
        assert!((text_width("abc", "Courier New", 10.0, false) - 18.0).abs() < 1e-9);
        assert!(text_width("Hello", "DejaVu Sans", 10.0, false) > sans);
    }
}
