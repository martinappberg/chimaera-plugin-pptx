//! Shape operations: text, box, name, delete, z-order, a new text box, a
//! simple table.

use chimaera_plugin_api::serde_json::Value;

use super::{Cx, Done, Fail};

/// `set_text {shape, text, para?, from?}`.
pub fn set_text(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("set_text is not built yet".into()))
}

/// `set_box {shape, x?, y?, w?, h?, rot?}`.
pub fn set_box(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("set_box is not built yet".into()))
}

/// `rename {shape, to}`.
pub fn rename(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("rename is not built yet".into()))
}

/// `delete_shape {shape}`.
pub fn delete_shape(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("delete_shape is not built yet".into()))
}

/// `z_order {shape, to}`.
pub fn z_order(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("z_order is not built yet".into()))
}

/// `add_text {slide, box, text, …}`.
pub fn add_text(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("add_text is not built yet".into()))
}

/// `add_table {slide, box, rows, header?}`.
pub fn add_table(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("add_table is not built yet".into()))
}
