//! What one conversion carries: the options, the report, ids, the names
//! the SVG gives its elements, and the budgets.

use std::collections::HashMap;

use crate::geom::BBox;
use crate::prep::Names;
use crate::{Media, Options, Report};

pub(crate) struct Ctx<'a> {
    pub opt: &'a Options,
    pub rep: Report,
    /// Wider than an id, so ids past `u32::MAX` are seen, not repeated.
    pub next_id: u64,
    pub media: Vec<Media>,
    /// Each media part's length and hash, by index in `media`.
    pub media_keys: Vec<(usize, u64)>,
    /// usvg's picture buffers by address, to the media part holding them.
    pub media_by_addr: HashMap<usize, usize>,
    pub media_bytes: usize,
    pub names: &'a Names,
    /// Region points the figure may still spend.
    pub budget: usize,
    /// The figure's edge on the slide: SVG cuts everything at it.
    pub viewport: BBox,
    /// The one colour a one-colour icon uses, when the caller gave a tint.
    pub single: Option<[u8; 3]>,
    /// Curves are cut into lines no further from them than this (EMU).
    pub tol: f64,
    pub objects: usize,
    /// Set when the object limit was passed: the walk stops.
    pub over: bool,
}

impl Ctx<'_> {
    /// The next shape id. Past `u32::MAX` it repeats the last one, and the
    /// conversion is refused when it ends (`emit::run`).
    pub fn new_id(&mut self) -> u32 {
        let id = u32::try_from(self.next_id).unwrap_or(u32::MAX);
        self.next_id += 1;
        id
    }

    /// Charge `n` points of region work to one object and the figure.
    /// False when either budget does not cover it.
    pub fn afford(&mut self, n: usize) -> bool {
        if n > self.opt.limits.object_points || n > self.budget {
            return false;
        }
        self.budget -= n;
        true
    }

    /// The most points `afford` could still grant one object: work that
    /// would make more is refused before it is done.
    pub fn room(&self) -> usize {
        self.opt.limits.object_points.min(self.budget)
    }

    /// Count one more object; false (and `over`) past the limit.
    pub fn object(&mut self, kind: &str) -> bool {
        if self.objects >= self.opt.limits.objects {
            self.over = true;
            return false;
        }
        self.objects += 1;
        self.rep.stat(kind);
        true
    }
}

/// Text for an XML attribute or element; characters XML 1.0 forbids go.
///
/// The caller swaps each media token (`{{svgshape-media-N}}`) for a
/// relationship id by plain string replace, so no text from the SVG may
/// hold `{{`: a brace after a brace is written as a character reference,
/// which reads back as the same text.
pub(crate) fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '{' if out.ends_with('{') => out.push_str("&#123;"),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(' '),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// A name as PowerPoint's selection pane shows it: one line, not too long.
/// The longest name written, in characters.
pub(crate) const NAME_MAX: usize = 80;

pub(crate) fn clean_name(s: &str) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(NAME_MAX).collect()
}
