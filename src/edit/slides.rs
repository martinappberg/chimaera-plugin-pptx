//! Slide operations: add, duplicate, delete, move, hide, notes, and
//! `morph_from` (a duplicate with a Morph transition and paired names).

use chimaera_plugin_api::serde_json::Value;

use super::{Cx, Done, Fail};

/// `add_slide {layout, after?, title?, body?, texts?, notes?}`.
pub fn add_slide(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("add_slide is not built yet".into()))
}

/// `duplicate_slide {slide, after?}`.
pub fn duplicate_slide(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("duplicate_slide is not built yet".into()))
}

/// `delete_slide {slide}`.
pub fn delete_slide(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("delete_slide is not built yet".into()))
}

/// `move_slide {slide, after}`.
pub fn move_slide(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("move_slide is not built yet".into()))
}

/// `hide_slide {slide, hidden?}`.
pub fn hide_slide(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("hide_slide is not built yet".into()))
}

/// `set_notes {slide, text}`.
pub fn set_notes(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("set_notes is not built yet".into()))
}

/// `morph_from {slide, pair?, duration?}`.
pub fn morph_from(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("morph_from is not built yet".into()))
}
