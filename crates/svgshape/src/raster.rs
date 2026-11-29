//! An SVG as pixels, for thumbnails (the icon contact sheet). The same
//! limits and the same closed doors as the converter: no files, no nested
//! SVG, a bounded picture.

use crate::{prep, Limits, Tint};

/// A picture a side of at most this many pixels.
pub const SIDE_MAX: u32 = 1024;

/// Straight (not premultiplied) RGBA, row by row.
#[derive(Debug, Clone, PartialEq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// The SVG fitted inside `side` × `side` pixels and centred, on a clear
/// ground. `ink` is what `currentColor` is drawn in (None: black).
pub fn thumbnail(svg: &str, side: u32, ink: Option<&Tint>) -> Result<Pixels, String> {
    draw(svg, side, ink, true)
}

/// The SVG in its own proportions, its longer side `longest` pixels, on a
/// clear ground: a picture of it that fills its box without being stretched.
pub fn picture(svg: &str, longest: u32, ink: Option<&Tint>) -> Result<Pixels, String> {
    draw(svg, longest, ink, false)
}

fn draw(svg: &str, side: u32, ink: Option<&Tint>, square: bool) -> Result<Pixels, String> {
    let side = side.clamp(1, SIDE_MAX);
    let limits = Limits::default();
    let prepped = prep::prepare(svg, &limits)?;
    // `currentColor` was given a marker colour for the converter; a picture
    // wants the real one.
    let colour = match ink {
        Some(Tint::Rgb(c)) => format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]),
        _ => "#000000".to_string(),
    };
    let text = prepped.text.replacen(
        &format!("color=\"{}\"", crate::paint::SENTINEL_CSS),
        &format!("color=\"{colour}\""),
        1,
    );
    let tree = prep::parse(&text, &limits)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    if !(w > 0.0 && h > 0.0) {
        return Err("the SVG has no size".into());
    }
    let k = (side as f32 / w).min(side as f32 / h);
    let (pw, ph) = if square {
        (side, side)
    } else {
        (
            ((w * k).round() as u32).clamp(1, side),
            ((h * k).round() as u32).clamp(1, side),
        )
    };
    let (dx, dy) = ((pw as f32 - w * k) / 2.0, (ph as f32 - h * k) / 2.0);
    let mut pm = resvg::tiny_skia::Pixmap::new(pw, ph).ok_or("no room for the picture")?;
    let ts = resvg::tiny_skia::Transform::from_scale(k, k).post_translate(dx, dy);
    resvg::render(&tree, ts, &mut pm.as_mut());
    let mut rgba = pm.take();
    // tiny-skia holds premultiplied colour.
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Ok(Pixels { w: pw, h: ph, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_fills_its_thumbnail_in_the_ink() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="currentColor"/></svg>"#;
        let p = thumbnail(svg, 16, Some(&Tint::Rgb([200, 10, 20]))).unwrap();
        assert_eq!((p.w, p.h), (16, 16));
        assert_eq!(&p.rgba[..4], &[200, 10, 20, 255]);
        let black = thumbnail(svg, 16, None).unwrap();
        assert_eq!(&black.rgba[..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn a_picture_keeps_the_figures_proportions() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10" fill="red"/></svg>"#;
        let p = picture(svg, 60, None).unwrap();
        assert_eq!((p.w, p.h), (60, 20));
        assert_eq!(&p.rgba[..4], &[255, 0, 0, 255], "no clear band above it");
        let tall = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1000"><rect width="1" height="1000"/></svg>"#;
        let t = picture(tall, 100, None).unwrap();
        assert_eq!((t.w, t.h), (1, 100));
    }

    #[test]
    fn a_wide_figure_is_centred_on_a_clear_ground() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><rect width="20" height="10" fill="red"/></svg>"#;
        let p = thumbnail(svg, 20, None).unwrap();
        assert_eq!(p.rgba[3], 0, "top row is clear");
        let mid = (10 * 20 + 10) * 4;
        assert_eq!(&p.rgba[mid..mid + 4], &[255, 0, 0, 255]);
    }
}
