//! Writing animation: a slide's `p:timing` and `p:transition` changed from
//! the timeline text agents read. An effect whose text is unchanged keeps
//! its XML exactly; a new or changed one is written from a stencil recorded
//! from decks PowerPoint saved; a `keep` line is never rewritten. Pure: slide
//! XML in, slide XML out, and the writer reads its own result back with the
//! parser before it answers.

use crate::edit::Fail;

/// What the writer needs to know of a slide's shapes.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeInfo {
    pub id: u32,
    pub name: String,
    /// Paragraphs of its text (0: no text).
    pub paras: u32,
}

/// A slide's XML after a change.
#[derive(Debug, Clone, PartialEq)]
pub struct Wrote {
    pub xml: String,
    /// What changed, for the answer's line after `slide <id>: ` (deck
    /// strings quoted with `timing::label`).
    pub line: String,
    pub notes: Vec<String>,
}

fn not_built(what: &str) -> Fail {
    Fail::Bad(format!("{what} is not built yet"))
}

/// The slide's transition set from its text (`morph by-object 1.5s`,
/// `fade 0.7s`, `none`), as `timing::transition_text` prints one. `from`:
/// the transition the agent read; another one there now is `Fail::Gone`.
pub fn set_transition(_slide_xml: &str, _text: &str, _from: Option<&str>) -> Result<Wrote, Fail> {
    Err(not_built("set_transition"))
}

/// One effect added. `effect`: an effect as the timeline text writes it,
/// with its trigger (`click: fly-in from-left #5 ¶2 0.5s`, `with: fade-in
/// #7`). `at`: `"2.1"` puts it before click 2's effect 1, `"2"` at the end
/// of click 2, None in a new click at the end.
pub fn add_effect(
    _slide_xml: &str,
    _shapes: &[ShapeInfo],
    _at: Option<&str>,
    _effect: &str,
) -> Result<Wrote, Fail> {
    Err(not_built("add_effect"))
}

/// The effect at `at` (`"2.1"`) removed. `from`: that effect's text as the
/// agent read it; another effect there now is `Fail::Gone`.
pub fn remove_effect(
    _slide_xml: &str,
    _shapes: &[ShapeInfo],
    _at: &str,
    _from: Option<&str>,
) -> Result<Wrote, Fail> {
    Err(not_built("remove_effect"))
}

/// The slide's whole timeline set from its text (what `deck_read` prints
/// for the slide, derived `=` lines ignored). `from`: the timeline the
/// agent read; another one there now is `Fail::Gone`.
pub fn set_timeline(
    _slide_xml: &str,
    _shapes: &[ShapeInfo],
    _text: &str,
    _from: Option<&str>,
) -> Result<Wrote, Fail> {
    Err(not_built("set_timeline"))
}

/// The slide's XML without the effects (and build entries) that target
/// shape `spid`, for a shape being deleted; None when nothing targets it.
pub fn drop_shape(_slide_xml: &str, _spid: u32) -> Result<Option<String>, Fail> {
    Err(not_built("drop_shape"))
}
