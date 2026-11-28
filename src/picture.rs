//! Pictures on slides: PNG, JPEG and SVG (an SVG as PowerPoint stores it,
//! `asvg:svgBlip` beside a PNG fallback), placed in a box or a placeholder,
//! and a picture's bytes replaced in place.

use chimaera_plugin_api::serde_json::Value;

use crate::edit::{Cx, Done, Fail};

/// `add_picture {slide, file, box | placeholder, fit?, name?, alt?}`.
pub fn add_picture(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("add_picture is not built yet".into()))
}

/// `replace_picture {shape, file}`.
pub fn replace_picture(_cx: &mut Cx, _a: &Value) -> Result<Done, Fail> {
    Err(Fail::Bad("replace_picture is not built yet".into()))
}
