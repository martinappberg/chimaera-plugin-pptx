//! An SVG on a slide as native shapes: what `add_picture {as: "shapes"}`
//! and `add_icon` share.
//!
//! The converter (`deck_svgshape`) makes one group for the shape tree and
//! says what it made, dropped and approximated; the rule (`choose`, the
//! same one `svg/choose.py` is) decides from that report alone. Native
//! shapes only when nothing visible is lost and the figure stays easy to
//! edit; otherwise the caller keeps the SVG as a picture and says why in
//! one line. Asking for shapes never forces a lossy conversion.
//!
//! Pure: the SVG's text comes through `edit::Files`, the group is spliced
//! into the slide's XML, and a picture embedded in the SVG becomes a media
//! part held in memory (bounded).

#[cfg(test)]
mod tests;

use chimaera_plugin_api::serde_json::Value;
use deck_svgshape::{
    choose, convert, Choice, Converted, Frame, Mode, Options, Part, Prefer, Tint, SCHEMES,
    SHAPE_CAP,
};

use crate::edit::{self, Bytes, Cx, Fail, Splice};
use crate::picture;
use crate::pptx::Rect;
use crate::read::excerpt;
use crate::timing::label;

/// An SVG read whole into the component and converted to shapes, at most;
/// a larger one asked for as shapes is refused in words. Converting takes
/// ten to fifteen times the SVG (one of 4 MiB took 53 MiB, near the
/// component's 64); a 2 MiB line plot placed on the 1 MiB slide of a long
/// deck took 31 MiB for the whole call.
pub const SVG_MAX: u64 = 2 << 20;

fn mib(n: u64) -> String {
    format!("{:.1} MiB", n as f64 / f64::from(1u32 << 20))
}
/// Pictures embedded in one SVG, held in memory for the write, at most.
pub const MEDIA_MAX: usize = 8 << 20;
/// One read through the host.
const READ: u32 = 4 << 20;
/// Named parts listed in the answer.
const PARTS_SHOWN: usize = 12;

/// The whole text of an SVG file in the workspace.
pub fn read_svg(files: &dyn edit::Files, file: &str) -> Result<String, Fail> {
    let cant = |e: String| {
        Fail::Bad(format!(
            "{} can't be read: {}",
            label(file),
            excerpt(&e, 160)
        ))
    };
    let (size, _) = files.stat(file).map_err(cant)?;
    if size == 0 {
        return Err(Fail::Bad(format!("{} is empty", label(file))));
    }
    if size > SVG_MAX {
        return Err(Fail::Bad(format!(
            "{} is {}, more than the {} an SVG placed as shapes may be: place it as a picture (leave out `as`), or simplify the SVG",
            label(file),
            mib(size),
            mib(SVG_MAX)
        )));
    }
    let mut bytes: Vec<u8> = Vec::with_capacity(size as usize);
    while (bytes.len() as u64) < size {
        let got = files.read(file, bytes.len() as u64, READ).map_err(cant)?;
        if got.is_empty() {
            break;
        }
        bytes.extend(got);
        if bytes.len() as u64 > SVG_MAX {
            return Err(Fail::Bad(format!(
                "{} grew while it was read: call again",
                label(file)
            )));
        }
    }
    // No second copy of a large file unless its bytes are not UTF-8.
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// The SVG is over `SVG_MAX`: `read_svg` refuses it as shapes, in words.
pub fn too_large(files: &dyn edit::Files, file: &str) -> bool {
    files.stat(file).is_ok_and(|(size, _)| size > SVG_MAX)
}

/// `color`: a theme colour by name (`tx1`, `accent2`, …) or `#RRGGBB`.
pub fn tint_arg(a: &Value) -> Result<Option<Tint>, Fail> {
    let v = &a["color"];
    if v.is_null() {
        return Ok(None);
    }
    let bad = || {
        Fail::Bad(format!(
            "`color` is a theme colour ({}) or a hex colour like \"#1F6FEB\"",
            SCHEMES[..10].join(", ")
        ))
    };
    let s = v.as_str().ok_or_else(bad)?.trim();
    if SCHEMES.contains(&s) {
        return Ok(Some(Tint::Scheme(s.to_string())));
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        let n = u32::from_str_radix(hex, 16).map_err(|_| bad())?;
        return Ok(Some(Tint::Rgb([(n >> 16) as u8, (n >> 8) as u8, n as u8])));
    }
    Err(bad())
}

fn frame_of(r: Rect) -> Frame {
    Frame {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
    }
}

/// What the converter makes of `svg` in `frame`, and what the rule decides.
/// The decision does not depend on `first_id`, the name or the prefixes, so
/// the tool can ask before the edit runs and the operation gets the same
/// answer from the rule.
pub fn decide(svg: &str, frame: Rect, tint: Option<&Tint>) -> Choice {
    decided(svg, frame, tint).0
}

fn decided(svg: &str, frame: Rect, tint: Option<&Tint>) -> (Choice, bool) {
    let mut opt = Options::new(frame_of(frame), 2);
    opt.tint = tint.cloned();
    let c = convert(svg, &opt);
    (
        choose(&c.report, Prefer::Shapes, SHAPE_CAP),
        !c.media.is_empty(),
    )
}

/// Whether placing this SVG as shapes is certain, so no PNG fallback need
/// be prepared for it: the rule picks shapes, and the figure embeds no
/// picture. One that does can still be kept a picture by `place` (the
/// write's budget for media, which earlier operations of the same call
/// share), and then needs its fallback.
pub fn surely_shapes(svg: &str, frame: Rect, tint: Option<&Tint>) -> bool {
    let (choice, media) = decided(svg, frame, tint);
    choice.mode == Mode::Shapes && !media
}

/// An SVG placed as shapes on a slide.
pub struct Placed {
    /// The top shape's id and name (a group, or the one shape there is; the
    /// first of them when the parts were placed loose).
    pub id: u32,
    pub name: String,
    /// The top-level objects made: one, or with `loose` the figure's parts.
    pub tops: usize,
    pub placed: Rect,
    pub choice: Choice,
    /// How `color` was used: `currentColor`, `single colour`, or not.
    pub tinted: Option<&'static str>,
    pub parts: Vec<Part>,
    pub groups: u32,
}

/// Convert `svg` and splice it into slide `part` as its last objects.
/// `Ok(Err(choice))` when the rule keeps this SVG a picture: nothing has
/// changed then, and the choice says why.
pub fn place(
    cx: &mut Cx,
    part: &str,
    svg: &str,
    frame: Rect,
    name: Option<&str>,
    tint: Option<&Tint>,
    loose: bool,
) -> Result<Result<Placed, Choice>, Fail> {
    let xml = cx.pkg.text(part).map_err(Fail::Bad)?.to_string();
    let first_id = edit::free_shape_id(part, &xml).map_err(Fail::Bad)?;
    let x = {
        let doc = edit::parse(part, &xml).map_err(Fail::Bad)?;
        let tree = edit::sp_tree(&doc)
            .ok_or_else(|| Fail::Bad(format!("{} has no shape tree", edit::q(part))))?;
        picture::Pfx::at(tree)
    };
    let mut opt = Options::new(frame_of(frame), first_id);
    opt.name = name.map(str::to_string);
    opt.tint = tint.cloned();
    opt.loose = loose;
    opt.p = x.p.clone();
    opt.a = x.a.clone();
    opt.r = x.r.clone();
    opt.decl = x.decl.clone();
    let c: Converted = convert(svg, &opt);
    let choice = choose(&c.report, Prefer::Shapes, SHAPE_CAP);
    if choice.mode != Mode::Shapes {
        return Ok(Err(choice));
    }
    let Some(placed) = c.placed else {
        return Ok(Err(choice));
    };
    // The last id the group uses must still be a shape id.
    if first_id.checked_add(c.ids).is_none_or(|v| v >= 0x7fff_ffff) {
        return Err(Fail::Bad("the slide's shape ids are used up".into()));
    }
    let held: usize = c.media.iter().map(|m| m.bytes.len()).sum();
    if held > MEDIA_MAX || cx.pkg.added_binary() + held as u64 > MEDIA_MAX as u64 {
        let mut ch = choice;
        ch.mode = Mode::Picture;
        ch.reason = format!(
            "picture: the SVG embeds {} MiB of pictures, more than a write carries as shapes",
            (held >> 20).max(1)
        );
        return Ok(Err(ch));
    }
    let mut group = c.xml;
    for m in &c.media {
        let name = picture::free_media(cx.pkg, m.ext);
        cx.pkg
            .add(&name, Bytes::Mem(m.bytes.clone()))
            .map_err(Fail::Bad)?;
        edit::ensure_default(cx.pkg, m.ext, m.content_type).map_err(Fail::Bad)?;
        let rid = picture::image_rel(cx.pkg, part, &name)?;
        group = group.replace(&m.token, &edit::esc_attr(&rid));
    }
    // A slide over the reader's limit is not read (its shapes would be
    // gone from every answer): refused in words before it is written.
    let size = xml.len() + group.len();
    if size > crate::timing::PART_MAX {
        return Err(Fail::Bad(format!(
            "as shapes, the SVG would make the slide's XML {}, more than the {} a slide is read at: place it as a picture (leave out `as`), simplify the SVG, or put it on a slide of its own",
            mib(size as u64),
            mib(crate::timing::PART_MAX as u64)
        )));
    }
    let end = picture::tree_end(part, &xml)?;
    let new_xml = edit::splice(&xml, vec![Splice::insert(end, group)]).map_err(Fail::Bad)?;
    cx.pkg.set(part, new_xml.into_bytes()).map_err(Fail::Bad)?;
    let top = c
        .parts
        .first()
        .map_or_else(|| name.unwrap_or("SVG").to_string(), |p| p.name.clone());
    Ok(Ok(Placed {
        id: c.id,
        name: top,
        tops: c.tops.len(),
        placed: Rect {
            x: placed.x,
            y: placed.y,
            w: placed.w,
            h: placed.h,
        },
        choice,
        tinted: c.tinted,
        groups: c.report.stats.get("groups").copied().unwrap_or(0),
        parts: c.parts,
    }))
}

/// The parts an agent can address (animate, recolour, rename), one line:
/// groups and the shapes the SVG named, by id. None for a single shape.
pub fn parts_note(slide: u32, parts: &[Part], loose: bool) -> Option<String> {
    if parts.len() < 2 {
        return None;
    }
    // In one group the first part is the group itself.
    let skip = usize::from(!loose);
    // Names the SVG gave come first; made-up ones ("Freeform 12") say
    // nothing an agent can use to pick a part.
    let made_up = |n: &str| {
        [
            "Freeform ",
            "Rectangle ",
            "Oval ",
            "Line ",
            "Picture ",
            "Group ",
            "Marker ",
            "Glow ",
        ]
        .iter()
        .any(|p| {
            n.strip_prefix(p)
                .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_digit()))
        })
    };
    let mut named: Vec<&Part> = parts
        .iter()
        .skip(skip)
        .filter(|p| !made_up(&p.name))
        .collect();
    named.sort_by_key(|p| (p.depth, p.kind != "group"));
    if named.is_empty() {
        return Some(format!(
            "its {} parts have no names of their own in the SVG: deck_read lists them by id (slide {slide})",
            parts.len() - skip
        ));
    }
    let shown: Vec<String> = named
        .iter()
        .take(PARTS_SHOWN)
        .map(|p| {
            format!(
                "#{} {}{}",
                p.id,
                label(&p.name),
                if p.kind == "group" { " (group)" } else { "" }
            )
        })
        .collect();
    let more = named.len().saturating_sub(PARTS_SHOWN);
    Some(format!(
        "parts you can animate or recolour by id: {}{}",
        shown.join(", "),
        if more > 0 {
            format!(", and {more} more (deck_read lists them)")
        } else {
            String::new()
        }
    ))
}

/// The rule's reason without its leading word, for a sentence.
pub fn why(choice: &Choice) -> &str {
    choice
        .reason
        .strip_prefix("picture: ")
        .or_else(|| choice.reason.strip_prefix("shapes: "))
        .unwrap_or(&choice.reason)
}
