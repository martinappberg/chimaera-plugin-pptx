//! What a deck looked like when an agent last read it, and what changed
//! since: a snapshot per answer (slide order by id; per slide its position,
//! hidden, notes, transition and effects; per shape id, name, creation id,
//! kind, box and text), and the diff that starts the next answer when the
//! file changed. The plugin can't tell who changed it: the report says what
//! changed since the last look, by the agent or someone else. Pure.

use std::collections::{HashMap, HashSet};

use chimaera_plugin_api::serde_json::{json, Value};

use crate::pptx::{Deck, Rect, EMU_IN};
use crate::read::{excerpt, inches};
use crate::timing;

pub const SLIDES_MAX: usize = 400;
/// What a deck's snapshot may weigh (`Weight`): its record in the smallest
/// stored form and the text a snapshot keeps beside it in memory. The
/// plugin's own bound (the host would take 8 MiB a read), and a bound on
/// memory: a call that compares the deck with the look holds the record
/// read back, the deck as it is and the deck after the edit, each a whole
/// snapshot; a queued edit's replay holds one more. So it is held on every
/// snapshot a call takes, not only on the look it stores (`outline::view`).
/// Measured natively with a counting allocator
/// (`large_tests::measure_peaks`), an edit after someone else wrote: 20.6
/// MiB at 77 % of the bound (9,170 text boxes), 18.4 MiB at 85 % (10,858
/// shapes of a drawing's mix: freeforms, connectors, groups), 34 MiB at the
/// bound (11,767 text boxes, one slide of 1 MiB), and the same for a queued
/// edit's replay (`large_tests` holds both to 36). 3 MiB is as far as
/// whole-deck snapshots go in 64 MiB; past it the record must be kept a
/// slide at a time. A shape weighs 170 to 290 bytes (most of it hashes of
/// empty values) and its text besides: 3 MiB is some 11,000 to 18,000
/// shapes, about 12,700 of a drawing's mix.
pub const BYTES_MAX: usize = 3 << 20;

/// A deck's snapshot weighed a slide at a time against `BYTES_MAX`.
pub struct Weight(pub usize);

impl Default for Weight {
    fn default() -> Weight {
        // The record's head.
        Weight(256)
    }
}

impl Weight {
    /// One more slide; whether the deck is still within the bound.
    pub fn add(&mut self, slide: &SlideSnap) -> bool {
        self.0 = self.0.saturating_add(Snapshot::slide_weight(slide));
        self.0 <= BYTES_MAX
    }
}

/// A deck in hand weighs more than `BYTES_MAX` (`outline::view`).
pub const OVER: &str = "it has more shapes and text than deck_edit can keep track of";
pub const LINES_MAX: usize = 40;
/// Each line of the change block is cut at this many characters.
pub const LINE_CHARS: usize = 300;
const TEXT_MAX: usize = 60;
const TINY: i64 = (0.05 * EMU_IN) as i64;
/// Effects aligned per slide; past this the diff compares as sets.
const ALIGN_MAX: usize = 4_000_000;

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeSnap {
    pub id: u32,
    pub name: String,
    pub cid: Option<String>,
    pub kind: String,
    pub rect: Option<[i64; 4]>,
    pub text_hash: u64,
    pub text: String,
    // What follows is guarded, not reported in full: each is None in a
    // snapshot stored before it was kept, and a field one side lacks is
    // never a change (`same_shape`).
    /// Rotation, 60,000ths of a degree.
    pub rot: Option<i64>,
    /// A table's cell texts, hashed.
    pub cells: Option<u64>,
    /// Its text's run formatting, hashed: only whether `set_text` may
    /// replace the text.
    pub format: Option<u64>,
    /// A picture's image part: its size and CRC-32.
    pub image: Option<(u64, u32)>,
    /// A picture's crop (`a:srcRect` l, t, r, b).
    pub crop: Option<[i64; 4]>,
    /// Its paragraphs' own level, alignment and bullet, hashed.
    pub paras: Option<u64>,
    /// Each paragraph's text hashed (`PARA_HASHES_MAX` at most; the last
    /// one holds the rest): which paragraph a person changed.
    pub para_hashes: Option<Vec<u64>>,
    /// Its paragraphs' own line spacing, space before and after, left
    /// margin and indent, hashed.
    pub spacing: Option<u64>,
    /// The links on its text's words, hashed: where each is and where it
    /// goes.
    pub text_links: Option<u64>,
    /// Its own link, hashed.
    pub link: Option<u64>,
    /// Each paragraph's text as the deck in hand has it (cut at
    /// `PARA_TEXT_MAX`, `PARA_HASHES_MAX` at most): what a change report
    /// quotes. Never stored, and no part of a comparison.
    pub para_texts: Now,
}

/// What a snapshot holds of the deck in hand only: it is not stored and
/// two snapshots never differ by it.
#[derive(Debug, Clone, Default)]
pub struct Now(pub Vec<String>);

impl PartialEq for Now {
    fn eq(&self, _: &Now) -> bool {
        true
    }
}

/// A paragraph a change report quotes, in characters.
pub const PARA_TEXT_MAX: usize = 160;
/// Changed paragraphs a change report names per shape.
const PARAS_SAID_MAX: usize = 4;

/// Paragraph hashes a shape's snapshot keeps.
pub const PARA_HASHES_MAX: usize = 64;

/// Each paragraph's text hashed, the last of `PARA_HASHES_MAX` holding
/// the rest joined.
pub fn para_hashes(texts: &[String]) -> Vec<u64> {
    let mut out: Vec<u64> = texts
        .iter()
        .take(PARA_HASHES_MAX - 1)
        .map(|t| hash(t))
        .collect();
    if texts.len() >= PARA_HASHES_MAX {
        out.push(hash(&texts[PARA_HASHES_MAX - 1..].join("\n")));
    }
    out
}

/// `a` and `b` the same where both say: an optional field one side lacks
/// (a snapshot of an older build) is no difference.
fn both_same<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x == y,
        _ => true,
    }
}

impl ShapeSnap {
    /// Rotated since `a` (as far as both snapshots tell).
    pub fn rotated(a: &ShapeSnap, b: &ShapeSnap) -> bool {
        !both_same(&a.rot, &b.rot)
    }
    /// A table's cell text changed.
    pub fn cells_changed(a: &ShapeSnap, b: &ShapeSnap) -> bool {
        !both_same(&a.cells, &b.cells)
    }
    /// Its text's formatting changed: its runs' look, its paragraphs'
    /// level, alignment and bullets, or their spacing and indents.
    pub fn format_changed(a: &ShapeSnap, b: &ShapeSnap) -> bool {
        !both_same(&a.format, &b.format)
            || !both_same(&a.paras, &b.paras)
            || !both_same(&a.spacing, &b.spacing)
    }
    /// A link on its text's words was added, changed or taken off.
    pub fn text_links_changed(a: &ShapeSnap, b: &ShapeSnap) -> bool {
        !both_same(&a.text_links, &b.text_links)
    }
    /// Its own link was added, changed or taken off.
    pub fn link_changed(a: &ShapeSnap, b: &ShapeSnap) -> bool {
        !both_same(&a.link, &b.link)
    }
    /// A picture's image or crop changed.
    pub fn picture_changed(a: &ShapeSnap, b: &ShapeSnap) -> bool {
        !both_same(&a.image, &b.image) || !both_same(&a.crop, &b.crop)
    }
}

/// Two snapshots of a shape show the same shape, as far as both tell (the
/// text excerpt is left out: a snapshot may have dropped it to fit).
pub fn same_shape(a: &ShapeSnap, b: &ShapeSnap) -> bool {
    a.id == b.id
        && a.name == b.name
        && a.cid == b.cid
        && a.kind == b.kind
        && a.rect == b.rect
        && a.text_hash == b.text_hash
        && !ShapeSnap::rotated(a, b)
        && !ShapeSnap::cells_changed(a, b)
        && !ShapeSnap::format_changed(a, b)
        && !ShapeSnap::picture_changed(a, b)
        && !ShapeSnap::text_links_changed(a, b)
        && !ShapeSnap::link_changed(a, b)
}

/// Two slides' notes the same, as far as both snapshots tell: a snapshot
/// that hashed only the capped notes (`full` false) is compared with the
/// other's capped hash.
pub fn same_notes(a_full: bool, a: &SlideSnap, b_full: bool, b: &SlideSnap) -> bool {
    if a_full == b_full {
        return a.notes == b.notes;
    }
    let (old, new) = if a_full { (b, a) } else { (a, b) };
    old.notes == new.notes_cut.unwrap_or(new.notes)
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlideSnap {
    pub id: u32,
    /// Position in the show's order.
    pub pos: usize,
    pub cid: Option<String>,
    pub title: String,
    pub hidden: bool,
    /// The notes' hash: of the whole text when the snapshot's
    /// `notes_full`, else of the text capped at `pptx::NOTES_MAX`.
    pub notes: u64,
    /// The capped text's hash beside a whole-text `notes` (None in a
    /// snapshot stored before), for comparing with an older snapshot.
    pub notes_cut: Option<u64>,
    pub transition: Option<String>,
    /// `timing::effect_items`: each effect without step or labels, and
    /// `» click` between steps.
    pub effects: Vec<String>,
    pub shapes: Vec<ShapeSnap>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub stamp: String,
    /// The shapes' text excerpts were kept (dropped to fit `BYTES_MAX`).
    pub texts: bool,
    /// Slides' `notes` hash the whole notes text (false: a snapshot stored
    /// before, hashing the capped text).
    pub notes_full: bool,
    pub slides: Vec<SlideSnap>,
}

/// FNV-1a: stable across builds (a snapshot outlives the plugin version).
pub fn hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

impl Snapshot {
    pub fn of(deck: &Deck, stamp: &str) -> Snapshot {
        Snapshot {
            stamp: stamp.to_string(),
            texts: true,
            notes_full: true,
            slides: deck
                .slides
                .iter()
                .take(SLIDES_MAX)
                .map(SlideSnap::of)
                .collect(),
        }
    }
}

/// A JSON string as serde_json writes it.
fn json_str(o: &mut Vec<u8>, s: &str) {
    o.extend_from_slice(Value::from(s).to_string().as_bytes());
}

fn json_opt_str(o: &mut Vec<u8>, s: Option<&str>) {
    match s {
        Some(s) => json_str(o, s),
        None => o.extend_from_slice(b"null"),
    }
}

/// A hash as the stored form keeps it: a string of its digits (JSON
/// numbers lose precision past 2^53).
fn json_num_str(o: &mut Vec<u8>, n: Option<u64>) {
    match n {
        Some(n) => {
            o.push(b'"');
            o.extend_from_slice(n.to_string().as_bytes());
            o.push(b'"');
        }
        None => o.extend_from_slice(b"null"),
    }
}

fn json_ints(o: &mut Vec<u8>, v: Option<&[i64]>) {
    match v {
        Some(v) => {
            o.push(b'[');
            for (i, n) in v.iter().enumerate() {
                if i > 0 {
                    o.push(b',');
                }
                o.extend_from_slice(n.to_string().as_bytes());
            }
            o.push(b']');
        }
        None => o.extend_from_slice(b"null"),
    }
}

impl SlideSnap {
    /// This slide as `Snapshot::json` writes it (keys in serde_json's
    /// order); None once the whole is over `max`.
    fn write(&self, o: &mut Vec<u8>, with_text: bool, with_paras: bool, max: usize) -> Option<()> {
        o.extend_from_slice(b"{\"cid\":");
        json_opt_str(o, self.cid.as_deref());
        o.extend_from_slice(b",\"effects\":[");
        for (i, e) in self.effects.iter().enumerate() {
            if i > 0 {
                o.push(b',');
            }
            json_str(o, e);
        }
        o.extend_from_slice(b"],\"hidden\":");
        o.extend_from_slice(if self.hidden { b"true" } else { b"false" });
        o.extend_from_slice(format!(",\"id\":{},\"notes\":", self.id).as_bytes());
        json_num_str(o, Some(self.notes));
        o.extend_from_slice(b",\"notes_cut\":");
        json_num_str(o, self.notes_cut);
        o.extend_from_slice(format!(",\"pos\":{},\"shapes\":[", self.pos).as_bytes());
        for (i, sh) in self.shapes.iter().enumerate() {
            if i > 0 {
                o.push(b',');
            }
            o.extend_from_slice(format!("[{},", sh.id).as_bytes());
            json_str(o, &sh.name);
            o.push(b',');
            json_opt_str(o, sh.cid.as_deref());
            o.push(b',');
            json_str(o, &sh.kind);
            o.push(b',');
            json_ints(o, sh.rect.as_ref().map(|r| &r[..]));
            o.push(b',');
            json_num_str(o, Some(sh.text_hash));
            o.push(b',');
            json_str(o, if with_text { sh.text.as_str() } else { "" });
            o.push(b',');
            match sh.rot {
                Some(r) => o.extend_from_slice(r.to_string().as_bytes()),
                None => o.extend_from_slice(b"null"),
            }
            o.push(b',');
            json_num_str(o, sh.cells);
            o.push(b',');
            json_num_str(o, sh.format);
            o.push(b',');
            match sh.image {
                Some((size, crc)) => o.extend_from_slice(format!("[{size},{crc}]").as_bytes()),
                None => o.extend_from_slice(b"null"),
            }
            o.push(b',');
            json_ints(o, sh.crop.as_ref().map(|r| &r[..]));
            o.push(b',');
            json_num_str(o, sh.paras);
            o.push(b',');
            match sh.para_hashes.as_ref().filter(|_| with_paras) {
                Some(v) => {
                    o.push(b'[');
                    for (k, h) in v.iter().enumerate() {
                        if k > 0 {
                            o.push(b',');
                        }
                        json_num_str(o, Some(*h));
                    }
                    o.push(b']');
                }
                None => o.extend_from_slice(b"null"),
            }
            o.push(b',');
            json_num_str(o, sh.spacing);
            o.push(b',');
            json_num_str(o, sh.text_links);
            o.push(b',');
            json_num_str(o, sh.link);
            o.push(b']');
            if o.len() > max {
                return None;
            }
        }
        o.extend_from_slice(b"],\"title\":");
        json_str(o, &self.title);
        o.extend_from_slice(b",\"transition\":");
        json_opt_str(o, self.transition.as_deref());
        o.push(b'}');
        (o.len() <= max).then_some(())
    }

    /// One slide's part of `Snapshot::of`: a deck read a slide at a time
    /// is snapshotted as it goes.
    pub fn of(s: &crate::pptx::Slide) -> SlideSnap {
        SlideSnap {
            id: s.id,
            pos: s.n,
            cid: s.creation_id.clone(),
            title: s.title().map(|t| excerpt(&t, TEXT_MAX)).unwrap_or_default(),
            hidden: s.hidden,
            // Under the cap the text read is the whole text.
            notes: if s.notes.chars().count() < crate::pptx::NOTES_MAX {
                hash(&s.notes)
            } else {
                s.notes_hash
            },
            notes_cut: Some(hash(&s.notes)),
            transition: s.timeline.transition.as_ref().map(timing::transition_text),
            effects: timing::effect_items(&s.timeline),
            shapes: s
                .shapes
                .iter()
                .map(|sh| {
                    let text = sh.text();
                    ShapeSnap {
                        id: sh.id,
                        name: sh.name.clone(),
                        cid: sh.creation_id.clone(),
                        kind: sh.what(),
                        rect: sh.rect.map(|r| [r.x, r.y, r.w, r.h]),
                        text_hash: hash(&text),
                        text: excerpt(&text, TEXT_MAX),
                        rot: Some(sh.rot),
                        cells: sh.guard.cells,
                        format: sh.guard.format,
                        image: sh.guard.image_stamp,
                        crop: sh.guard.crop,
                        paras: sh.guard.paras,
                        para_hashes: Some(para_hashes(
                            &sh.paras.iter().map(|p| p.text()).collect::<Vec<_>>(),
                        )),
                        spacing: sh.guard.spacing,
                        text_links: sh.guard.text_links,
                        link: sh.guard.link,
                        para_texts: Now(sh
                            .paras
                            .iter()
                            .take(PARA_HASHES_MAX)
                            .map(|p| excerpt(&p.text(), PARA_TEXT_MAX))
                            .collect()),
                    }
                })
                .collect(),
        }
    }
}

impl Snapshot {
    /// The stored form: `with_text` keeps the shapes' text excerpts,
    /// `with_paras` the per-paragraph hashes (null in their place without).
    /// `write` writes it; this is the reference it is held to.
    #[cfg(test)]
    fn json(&self, with_text: bool, with_paras: bool) -> Value {
        json!({
            "v": 2,
            "stamp": self.stamp,
            "texts": with_text && self.texts,
            "notes_full": self.notes_full,
            "slides": self.slides.iter().map(|s| json!({
                "id": s.id,
                "pos": s.pos,
                "cid": s.cid,
                "title": s.title,
                "hidden": s.hidden,
                "notes": s.notes.to_string(),
                "notes_cut": s.notes_cut.map(|n| n.to_string()),
                "transition": s.transition,
                "effects": s.effects,
                "shapes": s.shapes.iter().map(|sh| json!([
                    sh.id, sh.name, sh.cid, sh.kind, sh.rect,
                    sh.text_hash.to_string(), if with_text { sh.text.as_str() } else { "" },
                    sh.rot, sh.cells.map(|h| h.to_string()), sh.format.map(|h| h.to_string()),
                    sh.image.map(|(size, crc)| json!([size, crc])), sh.crop,
                    sh.paras.map(|h| h.to_string()),
                    sh.para_hashes.as_ref().filter(|_| with_paras)
                        .map(|v| v.iter().map(u64::to_string).collect::<Vec<_>>()),
                    sh.spacing.map(|h| h.to_string()),
                    sh.text_links.map(|h| h.to_string()),
                    sh.link.map(|h| h.to_string()),
                ])).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    /// The snapshot as stored: within `BYTES_MAX` (text excerpts go first, then the
    /// per-paragraph hashes), or None.
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        self.to_bytes_within(BYTES_MAX)
    }

    /// The first of the stored forms, fullest first, that fits in `max`
    /// bytes. Written as `json` serializes, byte for byte, without the
    /// value tree (a deck of many shapes made one of 40 MiB for 2 MiB).
    fn to_bytes_within(&self, max: usize) -> Option<Vec<u8>> {
        for (with_text, with_paras) in [(true, true), (false, true), (false, false)] {
            if let Some(b) = self.write(with_text, with_paras, max) {
                return Some(b);
            }
        }
        None
    }

    /// `json(with_text, with_paras).to_string()`, or None once it is over
    /// `max` bytes.
    fn write(&self, with_text: bool, with_paras: bool, max: usize) -> Option<Vec<u8>> {
        // Its size first, a slide at a time: the bytes are then written into
        // one buffer of that size (a growing one held twice its size).
        let mut scratch = Vec::new();
        let mut size = 128 + self.stamp.len() * 6;
        for sl in &self.slides {
            scratch.clear();
            sl.write(&mut scratch, with_text, with_paras, max)?;
            size += scratch.len() + 1;
            if size > max.saturating_add(128 + self.stamp.len() * 6) {
                return None;
            }
        }
        drop(scratch);
        let mut o: Vec<u8> = Vec::with_capacity(size);
        o.extend_from_slice(b"{\"notes_full\":");
        o.extend_from_slice(if self.notes_full { b"true" } else { b"false" });
        o.extend_from_slice(b",\"slides\":[");
        for (i, sl) in self.slides.iter().enumerate() {
            if i > 0 {
                o.push(b',');
            }
            sl.write(&mut o, with_text, with_paras, max)?;
        }
        o.extend_from_slice(b"],\"stamp\":");
        json_str(&mut o, &self.stamp);
        o.extend_from_slice(b",\"texts\":");
        o.extend_from_slice(if with_text && self.texts {
            b"true"
        } else {
            b"false"
        });
        o.extend_from_slice(b",\"v\":2}");
        (o.len() <= max).then_some(o)
    }

    /// The smallest stored form's size of one slide (its share of
    /// `to_bytes`), for a reader that stops keeping a snapshot that cannot
    /// be stored.
    pub fn slide_bytes(slide: &SlideSnap) -> usize {
        let mut o = Vec::new();
        let _ = slide.write(&mut o, false, false, usize::MAX);
        o.len() + 1
    }

    /// What a slide's snapshot weighs against `BYTES_MAX`: its share of the
    /// smallest stored form, and the text it keeps beside that in memory
    /// (each shape's excerpt, its paragraphs' hashes and their texts for a
    /// change report). A deck of long texts weighs what it takes: its
    /// record alone would be 200 bytes a shape whatever the text.
    pub fn slide_weight(slide: &SlideSnap) -> usize {
        let kept: usize = slide
            .shapes
            .iter()
            .map(|sh| {
                sh.text.len()
                    + sh.para_hashes.as_ref().map_or(0, |v| v.len() * 8)
                    + sh.para_texts.0.iter().map(|t| 24 + t.len()).sum::<usize>()
            })
            .sum();
        Self::slide_bytes(slide).saturating_add(kept)
    }

    /// The stored form read back, as `from_value` reads it, without the
    /// value tree (a 2 MiB snapshot took 15 MiB as one).
    pub fn from_bytes(b: &[u8]) -> Option<Snapshot> {
        crate::snapjson::snapshot(b)
    }

    /// The reference reading of the stored form, through serde_json's value
    /// tree: `snapjson` is held to it.
    #[cfg(test)]
    pub fn from_value(b: &[u8]) -> Option<Snapshot> {
        let v: Value = chimaera_plugin_api::serde_json::from_slice(b).ok()?;
        if v["v"] != 2 {
            return None;
        }
        let num = |v: &Value| v.as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let opt = |v: &Value| v.as_str().and_then(|s| s.parse::<u64>().ok());
        let strs = |v: &Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l.as_str().map(str::to_string))
                .collect()
        };
        let slides = v["slides"]
            .as_array()?
            .iter()
            .map(|s| SlideSnap {
                id: s["id"].as_u64().unwrap_or(0) as u32,
                pos: s["pos"].as_u64().unwrap_or(0) as usize,
                cid: s["cid"].as_str().map(str::to_string),
                title: s["title"].as_str().unwrap_or("").to_string(),
                hidden: s["hidden"].as_bool().unwrap_or(false),
                notes: num(&s["notes"]),
                notes_cut: opt(&s["notes_cut"]),
                transition: s["transition"].as_str().map(str::to_string),
                effects: strs(&s["effects"]),
                shapes: s["shapes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|sh| ShapeSnap {
                        id: sh[0].as_u64().unwrap_or(0) as u32,
                        name: sh[1].as_str().unwrap_or("").to_string(),
                        cid: sh[2].as_str().map(str::to_string),
                        kind: sh[3].as_str().unwrap_or("").to_string(),
                        rect: sh[4].as_array().and_then(|r| {
                            let v: Vec<i64> = r.iter().filter_map(Value::as_i64).collect();
                            (v.len() == 4).then(|| [v[0], v[1], v[2], v[3]])
                        }),
                        text_hash: num(&sh[5]),
                        text: sh[6].as_str().unwrap_or("").to_string(),
                        rot: sh[7].as_i64(),
                        cells: opt(&sh[8]),
                        format: opt(&sh[9]),
                        image: sh[10].as_array().and_then(|v| {
                            let size = v.first()?.as_u64()?;
                            let crc = u32::try_from(v.get(1)?.as_u64()?).ok()?;
                            Some((size, crc))
                        }),
                        crop: sh[11].as_array().and_then(|r| {
                            let v: Vec<i64> = r.iter().filter_map(Value::as_i64).collect();
                            (v.len() == 4).then(|| [v[0], v[1], v[2], v[3]])
                        }),
                        paras: opt(&sh[12]),
                        para_hashes: sh[13].as_array().map(|v| {
                            v.iter()
                                .take(PARA_HASHES_MAX)
                                .map(|h| {
                                    h.as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0)
                                })
                                .collect()
                        }),
                        spacing: opt(&sh[14]),
                        text_links: opt(&sh[15]),
                        link: opt(&sh[16]),
                        para_texts: Now::default(),
                    })
                    .collect(),
            })
            .collect();
        Some(Snapshot {
            stamp: v["stamp"].as_str().unwrap_or("").to_string(),
            texts: v["texts"].as_bool().unwrap_or(false),
            notes_full: v["notes_full"].as_bool().unwrap_or(false),
            slides,
        })
    }

    /// Every creation id PowerPoint gave the deck's slides and shapes.
    fn cids(&self) -> Vec<&str> {
        self.slides
            .iter()
            .flat_map(|s| {
                s.cid
                    .iter()
                    .chain(s.shapes.iter().filter_map(|sh| sh.cid.as_ref()))
            })
            .map(String::as_str)
            .collect()
    }
}

fn q(s: &str) -> String {
    timing::label(s)
}

fn slide_label(s: &SlideSnap) -> String {
    if s.title.is_empty() {
        format!("slide {}", s.id)
    } else {
        format!("slide {} {}", s.id, q(&s.title))
    }
}

/// The longest run of slides still in their old relative order (the first
/// of the longest): those outside it moved.
fn kept_in_order(old_pos: &[usize]) -> HashSet<usize> {
    let n = old_pos.len();
    let mut len = vec![1usize; n];
    let mut prev = vec![usize::MAX; n];
    for i in 0..n {
        for j in 0..i {
            if old_pos[j] < old_pos[i] && len[j] + 1 > len[i] {
                len[i] = len[j] + 1;
                prev[i] = j;
            }
        }
    }
    let best = len.iter().copied().max().unwrap_or(0);
    let mut out = HashSet::new();
    let mut at = (0..n).find(|&i| len[i] == best);
    while let Some(i) = at {
        out.insert(i);
        at = (prev[i] != usize::MAX).then_some(prev[i]);
    }
    out
}

fn rect_of(r: [i64; 4]) -> Rect {
    Rect {
        x: r[0],
        y: r[1],
        w: r[2],
        h: r[3],
    }
}

/// Whether two shapes are the same by one matching pass.
type SameShape = dyn Fn(&ShapeSnap, &ShapeSnap) -> bool;

/// Old shapes matched to new ones: by creation id; then (id, name) in
/// order; then, among what's left, the same name and kind in order (a
/// repaired duplicate id is the same shape with a new id).
fn match_shapes(old: &[ShapeSnap], new: &[ShapeSnap]) -> Vec<(Option<usize>, Option<usize>)> {
    let mut used_old = vec![false; old.len()];
    let mut pair: Vec<Option<usize>> = vec![None; new.len()];
    let passes: [&SameShape; 3] = [
        &|o, n| n.cid.is_some() && o.cid == n.cid,
        &|o, n| o.id == n.id && o.name == n.name,
        &|o, n| o.name == n.name && o.kind == n.kind,
    ];
    for same in passes {
        for (j, n) in new.iter().enumerate() {
            if pair[j].is_some() {
                continue;
            }
            if let Some(i) = (0..old.len()).find(|&i| !used_old[i] && same(&old[i], n)) {
                used_old[i] = true;
                pair[j] = Some(i);
            }
        }
    }
    let mut out: Vec<(Option<usize>, Option<usize>)> = pair
        .iter()
        .enumerate()
        .map(|(j, i)| (*i, Some(j)))
        .collect();
    out.extend(
        (0..old.len())
            .filter(|i| !used_old[*i])
            .map(|i| (Some(i), None)),
    );
    out
}

/// `s` cut to the window `from..to` (characters), with … where cut.
fn window(s: &str, from: usize, to: usize) -> String {
    let n = s.chars().count();
    let mut w: String = s.chars().skip(from).take(to.saturating_sub(from)).collect();
    if from > 0 {
        w.insert(0, '…');
    }
    if to < n {
        w.push('…');
    }
    w
}

/// What a shape's text change says: the paragraphs that changed, quoted
/// from the deck in hand, when both snapshots hashed them; else the two
/// texts around their first difference; else that it changed.
fn text_changes(who: &str, texts: bool, a: &ShapeSnap, b: &ShapeSnap, out: &mut Vec<String>) {
    // Short texts both snapshots hold whole: the two, as they are.
    let whole = |t: &str| !t.ends_with('…') && !t.contains(" / ");
    if texts && whole(&a.text) && whole(&b.text) {
        out.push(format!("{who} text {} → {}", q(&a.text), q(&b.text)));
        return;
    }
    if let (Some(ha), Some(hb)) = (&a.para_hashes, &b.para_hashes) {
        let now = |i: usize| b.para_texts.0.get(i).map(|t| timing::quote(t));
        // Paragraphs the same at the start and at the end are no change:
        // one inserted paragraph is one line, not every one after it.
        let pre = ha.iter().zip(hb).take_while(|(x, y)| x == y).count();
        let room = ha.len().min(hb.len()) - pre;
        let post = ha
            .iter()
            .rev()
            .zip(hb.iter().rev())
            .take(room)
            .take_while(|(x, y)| x == y)
            .count();
        let (old_mid, new_mid) = (ha.len() - pre - post, hb.len() - pre - post);
        let mut said = Vec::new();
        let mut more = 0usize;
        for k in 0..old_mid.max(new_mid) {
            // Numbered as the deck in hand has them; a removed one as it was.
            let i = pre + k;
            let line = if k < old_mid.min(new_mid) {
                match now(i) {
                    Some(t) => format!("¶{} changed: now {t}", i + 1),
                    None => format!("¶{} changed", i + 1),
                }
            } else if k < new_mid {
                match now(i) {
                    Some(t) => format!("¶{} added: {t}", i + 1),
                    None => format!("¶{} added", i + 1),
                }
            } else {
                format!("¶{} removed", i + 1)
            };
            if said.len() < PARAS_SAID_MAX {
                said.push(line);
            } else {
                more += 1;
            }
        }
        if !said.is_empty() {
            if more > 0 {
                said.push(format!(
                    "{more} more paragraphs changed (deck_read shows them)"
                ));
            }
            out.extend(said.into_iter().map(|l| format!("{who} {l}")));
            return;
        }
    }
    if !texts {
        out.push(format!(
            "{who} text changed (deck_read shows it), now begins {}",
            q(&b.text)
        ));
        return;
    }
    // Around the first difference: 30 characters before, 80 from it.
    let (x, y): (Vec<char>, Vec<char>) = (a.text.chars().collect(), b.text.chars().collect());
    let first = x.iter().zip(&y).take_while(|(c, d)| c == d).count();
    let from = first.saturating_sub(30);
    out.push(format!(
        "{who} text {} → {}",
        timing::quote(&window(&a.text, from, first + 80)),
        timing::quote(&window(&b.text, from, first + 80))
    ));
}

fn shape_changes(slide: &str, texts: bool, a: &ShapeSnap, b: &ShapeSnap, out: &mut Vec<String>) {
    let who = format!("{slide} #{} {}", b.id, q(&b.name));
    if a.id != b.id {
        out.push(format!("{who}: id {} → {}", a.id, b.id));
    }
    if a.name != b.name {
        out.push(format!(
            "{slide} #{} renamed {} → {}",
            b.id,
            q(&a.name),
            q(&b.name)
        ));
    }
    if a.text_hash != b.text_hash {
        text_changes(&who, texts, a, b, out);
    } else if !ShapeSnap::cells_changed(a, b) && ShapeSnap::format_changed(a, b) {
        // The digests are per shape: which paragraph is not known.
        out.push(format!(
            "{who} text formatting changed (bullets, level, alignment, spacing or the look of its runs): deck_read shows it"
        ));
    }
    if let (Some(r), Some(s)) = (a.rect, b.rect) {
        let (r, s) = (rect_of(r), rect_of(s));
        let (dx, dy) = (s.x - r.x, s.y - r.y);
        let mut moved = Vec::new();
        if dx.abs() > TINY {
            moved.push(format!(
                "{}in {}",
                inches(dx.abs()),
                if dx > 0 { "right" } else { "left" }
            ));
        }
        if dy.abs() > TINY {
            moved.push(format!(
                "{}in {}",
                inches(dy.abs()),
                if dy > 0 { "down" } else { "up" }
            ));
        }
        if !moved.is_empty() {
            out.push(format!("{who} moved {}", moved.join(", ")));
        }
        if (s.w - r.w).abs() > TINY || (s.h - r.h).abs() > TINY {
            out.push(format!(
                "{who} resized {}×{} → {}×{}in",
                inches(r.w),
                inches(r.h),
                inches(s.w),
                inches(s.h)
            ));
        }
    }
    if ShapeSnap::rotated(a, b) {
        out.push(format!("{who} rotated"));
    }
    if ShapeSnap::cells_changed(a, b) {
        out.push(format!("{who} table text changed"));
    }
    if ShapeSnap::text_links_changed(a, b) {
        out.push(format!(
            "{who} links on its words changed (added, changed or taken off): deck_read shows them"
        ));
    }
    if ShapeSnap::link_changed(a, b) {
        out.push(format!(
            "{who} its link changed (added, changed or taken off): deck_read shows it"
        ));
    }
    if !both_same(&a.image, &b.image) {
        out.push(format!("{who} picture replaced"));
    } else if !both_same(&a.crop, &b.crop) {
        out.push(format!("{who} picture cropped"));
    }
    if a.kind != b.kind {
        out.push(format!("{who} is now {} (was {})", b.kind, a.kind));
    }
}

const MARK: &str = "» click";

/// The step of each item: markers counted before it (a marker is the step
/// it opens).
fn steps_of(items: &[String]) -> Vec<usize> {
    let mut k = 0;
    items
        .iter()
        .map(|it| {
            if it == MARK {
                k += 1;
            }
            k
        })
        .collect()
}

fn step_name(k: usize) -> String {
    if k == 0 {
        "on load".into()
    } else {
        format!("click {k}")
    }
}

/// Which items of `a` and `b` stay (a longest common subsequence).
fn align(a: &[String], b: &[String]) -> (Vec<bool>, Vec<bool>) {
    let (n, m) = (a.len(), b.len());
    if n.saturating_mul(m) > ALIGN_MAX {
        let sa: HashSet<&String> = a.iter().collect();
        let sb: HashSet<&String> = b.iter().collect();
        return (
            a.iter().map(|x| sb.contains(x)).collect(),
            b.iter().map(|x| sa.contains(x)).collect(),
        );
    }
    // Prefix table, walked back from the end: an item matches as late as
    // it can, so a new click is reported where it was inserted.
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in 1..=n {
        for j in 1..=m {
            dp[i][j] = if a[i - 1] == b[j - 1] {
                dp[i - 1][j - 1] + 1
            } else {
                dp[i - 1][j].max(dp[i][j - 1])
            };
        }
    }
    let (mut ka, mut kb) = (vec![false; n], vec![false; m]);
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        if a[i - 1] == b[j - 1] {
            ka[i - 1] = true;
            kb[j - 1] = true;
            i -= 1;
            j -= 1;
        } else if dp[i - 1][j] >= dp[i][j - 1] {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    (ka, kb)
}

/// Effects inserted, removed and moved between clicks, not every line
/// after an inserted click.
fn effect_changes(label: &str, old: &[String], new: &[String], out: &mut Vec<String>) {
    let (ko, kn) = align(old, new);
    let (so, sn) = (steps_of(old), steps_of(new));
    let mut removed: Vec<usize> = (0..old.len()).filter(|i| !ko[*i]).collect();
    let mut added: Vec<usize> = (0..new.len()).filter(|j| !kn[*j]).collect();
    // The same effect gone from one place and back in another: moved.
    let mut moved = Vec::new();
    removed.retain(|&i| {
        if old[i] == MARK {
            return true;
        }
        match added.iter().position(|&j| new[j] == old[i]) {
            Some(at) => {
                let j = added.remove(at);
                moved.push((i, j));
                false
            }
            None => true,
        }
    });
    for i in removed {
        if old[i] == MARK {
            out.push(format!("{label} {} removed", step_name(so[i])));
        } else {
            out.push(format!("{label} {}: − {}", step_name(so[i]), old[i]));
        }
    }
    for j in added {
        if new[j] == MARK {
            out.push(format!("{label} {} added", step_name(sn[j])));
        } else {
            out.push(format!("{label} {}: + {}", step_name(sn[j]), new[j]));
        }
    }
    for (i, j) in moved {
        out.push(format!(
            "{label}: {} moved from {} to {}",
            old[i],
            step_name(so[i]),
            step_name(sn[j])
        ));
    }
}

/// Every change from `old` to `new`, one line each, in deck order.
pub fn changes(old: &Snapshot, new: &Snapshot) -> Vec<String> {
    changes_by_slide(old, new)
        .into_iter()
        .map(|(_, _, l)| l)
        .collect()
}

/// What a change line is about, where the block treats it apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Added,
    Removed,
    Moved,
    Other,
}

/// What `changes` says, each line with the id of the slide it is about and
/// its kind.
pub fn changes_by_slide(old: &Snapshot, new: &Snapshot) -> Vec<(u32, Kind, String)> {
    let mut all = Vec::new();
    let old_at: HashMap<u32, usize> = old
        .slides
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id, i))
        .collect();
    let new_ids: HashSet<u32> = new.slides.iter().map(|s| s.id).collect();
    for s in &old.slides {
        if !new_ids.contains(&s.id) {
            all.push((
                s.id,
                Kind::Removed,
                format!("{} removed (was at position {})", slide_label(s), s.pos),
            ));
        }
    }
    let common: Vec<(usize, usize)> = new
        .slides
        .iter()
        .enumerate()
        .filter_map(|(j, s)| old_at.get(&s.id).map(|i| (*i, j)))
        .collect();
    let in_order = kept_in_order(&common.iter().map(|(i, _)| *i).collect::<Vec<_>>());
    let moved: HashSet<usize> = common
        .iter()
        .enumerate()
        .filter(|(k, _)| !in_order.contains(k))
        .map(|(_, (_, j))| *j)
        .collect();
    for (j, s) in new.slides.iter().enumerate() {
        let mut out = Vec::new();
        let label = format!("slide {}", s.id);
        let Some(&i) = old_at.get(&s.id) else {
            all.push((
                s.id,
                Kind::Added,
                format!("{} added at position {}", slide_label(s), s.pos),
            ));
            continue;
        };
        let o = &old.slides[i];
        if moved.contains(&j) {
            all.push((
                s.id,
                Kind::Moved,
                format!(
                    "{} moved from position {} to {}",
                    slide_label(s),
                    o.pos,
                    s.pos
                ),
            ));
        }
        if o.hidden != s.hidden {
            out.push(format!(
                "{label} {}",
                if s.hidden { "hidden" } else { "shown again" }
            ));
        }
        if !same_notes(old.notes_full, o, new.notes_full, s) {
            out.push(format!("{label} speaker notes changed"));
        }
        if o.transition != s.transition {
            out.push(format!(
                "{label} {} → {}",
                o.transition.as_deref().unwrap_or("no transition"),
                s.transition.as_deref().unwrap_or("no transition")
            ));
        }
        effect_changes(&label, &o.effects, &s.effects, &mut out);
        for (a, b) in match_shapes(&o.shapes, &s.shapes) {
            match (a, b) {
                (Some(a), Some(b)) => {
                    shape_changes(&label, old.texts, &o.shapes[a], &s.shapes[b], &mut out)
                }
                (None, Some(b)) => {
                    let sh = &s.shapes[b];
                    out.push(format!(
                        "{label} #{} {} {} added",
                        sh.id,
                        q(&sh.name),
                        sh.kind
                    ));
                }
                (Some(a), None) => {
                    let sh = &o.shapes[a];
                    out.push(format!("{label} #{} {} deleted", sh.id, q(&sh.name)));
                }
                (None, None) => {}
            }
        }
        all.extend(out.into_iter().map(|l| (s.id, Kind::Other, l)));
    }
    all
}

/// A deck rebuilt rather than edited: the old snapshot held at least 8
/// creation ids (slides and shapes) and fewer than 20% are still there.
/// (still there, of how many).
pub fn regenerated(old: &Snapshot, new: &Snapshot) -> Option<(usize, usize)> {
    let before = old.cids();
    if before.len() < 8 {
        return None;
    }
    let now: HashSet<&str> = new.cids().into_iter().collect();
    let kept = before.iter().filter(|c| now.contains(*c)).count();
    (kept * 5 < before.len()).then_some((kept, before.len()))
}

fn cut(line: &str) -> String {
    if line.chars().count() > LINE_CHARS {
        format!("{}…", line.chars().take(LINE_CHARS - 1).collect::<String>())
    } else {
        line.to_string()
    }
}

/// The block that starts an answer when the deck changed since the last
/// look (`ago`: "12 min ago"); None when nothing the snapshot sees changed.
pub fn block(old: &Snapshot, new: &Snapshot, ago: &str) -> Option<String> {
    block_for(old, new, ago, &[], &[])
}

/// Change lines, each with the id of its slide and its kind.
type Lines<'a> = Vec<&'a (u32, Kind, String)>;

/// Slides named in the one line about other agents' slides.
const OTHERS_NAMED: usize = 12;

/// The slides of `lines` in a few words each: "261 (added), 258 (removed),
/// 270", the first `OTHERS_NAMED` of them, and how many slides there are.
fn others_named(lines: &[&(u32, Kind, String)]) -> (usize, String) {
    let mut ids: Vec<u32> = Vec::new();
    let mut said: Vec<String> = Vec::new();
    for (id, kind, _) in lines {
        if ids.contains(id) {
            continue;
        }
        ids.push(*id);
        if said.len() < OTHERS_NAMED {
            let what = match kind {
                Kind::Added => " (added)",
                Kind::Removed => " (removed)",
                Kind::Moved => " (moved)",
                Kind::Other => "",
            };
            said.push(format!("{id}{what}"));
        }
    }
    let more = ids.len() - said.len();
    let mut t = said.join(", ");
    if more > 0 {
        t.push_str(&format!(" and {more} more"));
    }
    (ids.len(), t)
}

/// `block` when several agents work on one deck, each on its own slides.
/// `theirs`: the slides other agent sessions wrote through deck_edit since
/// this session's last look, known only when their writes alone explain
/// the file as it is now (`written_by_others`); `mine`: the slides this
/// session wrote itself or addresses now. What changed on a slide of
/// theirs that is not also mine is another agent's work and is said in one
/// line; everything else is said in full, as with one agent.
pub fn block_for(
    old: &Snapshot,
    new: &Snapshot,
    ago: &str,
    theirs: &[u32],
    mine: &[u32],
) -> Option<String> {
    let regen = regenerated(old, new);
    let by_slide = changes_by_slide(old, new);
    if by_slide.is_empty() && regen.is_none() {
        return None;
    }
    // Which of two slides "moved" when one is moved past the other is the
    // diff's choice: after another agent's move_slide, every move is theirs.
    let reordered = theirs.contains(&ORDER);
    let (others, own): (Lines, Lines) = by_slide.iter().partition(|(id, kind, _)| {
        (theirs.contains(id) && !mine.contains(id)) || (reordered && *kind == Kind::Moved)
    });
    let plural = |n: usize, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    let others_line = (!others.is_empty()).then(|| {
        let (slides, named) = others_named(&others);
        format!(
            "{} on {} other agents are working on (slide {named})",
            plural(others.len(), "change"),
            plural(slides, "slide"),
        )
    });
    // Nothing but other agents' work: one line, with nothing to pass on to
    // the person.
    if own.is_empty() && regen.is_none() {
        return Some(format!(
            "Changed since your last look ({ago}) by other agents working on this deck: {}. Leave those slides to them; deck_read shows a slide as it is now.\n\n",
            others_line.unwrap_or_default()
        ));
    }
    let all: Vec<&String> = own.iter().map(|(_, _, l)| l).collect();
    let mut t = format!("Changed since your last look ({ago}), by you or someone else:\n");
    if let Some((kept, before)) = regen {
        t.push_str(&format!(
            "- The deck looks regenerated rather than edited: {kept} of the {before} ids PowerPoint gave its slides and shapes are still there, so edits made in PowerPoint may have been lost. Tell the person, and change decks in place (python-pptx Presentation(path)) instead of rebuilding them.\n"
        ));
    }
    for l in all.iter().take(LINES_MAX) {
        t.push_str(&format!("- {}\n", cut(l)));
    }
    if all.len() > LINES_MAX {
        t.push_str(&format!("- and {} more\n", all.len() - LINES_MAX));
    }
    // One of this session's own slides that another agent wrote: listed in
    // full above, and not the person's edit.
    let mut by_agents: Vec<u32> = Vec::new();
    for (id, _, _) in &own {
        if theirs.contains(id) && !by_agents.contains(id) {
            by_agents.push(*id);
        }
    }
    let agents = if by_agents.is_empty() {
        String::new()
    } else {
        format!(
            " (Slide {} was changed by another agent's deck_edit, not by the person.)",
            by_agents
                .iter()
                .take(OTHERS_NAMED)
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    t.push_str(&format!("Any of these you did not make yourself are the person's edits (in PowerPoint or elsewhere): keep them, build on them, and tell the person in a line that you saw them.{agents} What you remember of this deck, or a copy you unpacked, is out of date: read it again before you change it.\n"));
    if let Some(l) = others_line {
        t.push_str(&format!(
            "Also, by other agents working on this deck: {l}. Leave those slides to them; deck_read shows a slide as it is now.\n"
        ));
    }
    t.push('\n');
    Some(t)
}

// ---- remembering looks ----

/// Where looks and snapshots are kept (the host's output folder and kept
/// state in the plugin; memory in tests).
pub trait Store {
    fn read(&self, file: &str) -> Option<Vec<u8>>;
    fn write(&mut self, file: &str, bytes: &[u8]) -> bool;
    fn remove(&mut self, path: &str);
    /// File names in a folder.
    fn list(&self, dir: &str) -> Vec<String>;
    fn looks(&self) -> Value;
    fn keep_looks(&mut self, looks: &Value) -> bool;
    /// The journal of deck_edit writes (`note_write`); null where none is kept.
    fn writers(&self) -> Value {
        Value::Null
    }
}

/// In a journaled write's slides: the write moved a slide (no slide has
/// this id; PowerPoint's start at 256).
pub const ORDER: u32 = 0;

/// Decks whose deck_edit writes are remembered, and writes per deck.
pub const WRITERS_DECKS: usize = 8;
pub const WRITERS_KEPT: usize = 32;
/// Slides named per write (a write that changed more is one the journal
/// does not explain: its changes are told in full).
const WRITE_SLIDES_MAX: usize = 16;
/// The journal's size in the plugin's state, which it shares with the
/// looks and the queues.
pub const WRITERS_BYTES: usize = 8 << 10;

/// The journal with one more deck_edit write: `session` took `path` from
/// the file with sha256 `from` to the one with `to`, changing `slides`. It
/// says whose work a later change is: when the writes journaled since a
/// session's look lead, each from the last one's result, to the file as it
/// is now, nobody else wrote in between, and a change on a slide another
/// session wrote is that agent's. Any break in that chain (the person saved
/// from PowerPoint, a script wrote, a write was not journaled) means it
/// cannot be said, and everything is told in full. Bounded in entries and
/// in bytes: the oldest writes go first.
pub fn note_write(
    journal: &Value,
    path: &str,
    session: Option<&str>,
    slides: &[u32],
    from: &str,
    to: &str,
    now: u64,
) -> Value {
    let mut decks = journal.as_object().cloned().unwrap_or_default();
    let mut list = decks
        .get(path)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut entry = json!({"s": session, "at": now, "from": from, "to": to});
    // A write of more slides than are named is marked: it explains nothing.
    if slides.len() > WRITE_SLIDES_MAX {
        entry["more"] = json!(true);
    }
    entry["slides"] = json!(slides.iter().take(WRITE_SLIDES_MAX).collect::<Vec<_>>());
    list.push(entry);
    let extra = list.len().saturating_sub(WRITERS_KEPT);
    list.drain(..extra);
    decks.insert(path.to_string(), Value::Array(list));
    let last = |v: &Value| -> u64 {
        v.as_array()
            .and_then(|l| l.last())
            .and_then(|e| e["at"].as_u64())
            .unwrap_or(0)
    };
    let first = |v: &Value| -> u64 {
        v.as_array()
            .and_then(|l| l.first())
            .and_then(|e| e["at"].as_u64())
            .unwrap_or(0)
    };
    while decks.len() > WRITERS_DECKS {
        let oldest = decks
            .iter()
            .min_by_key(|(_, v)| last(v))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                decks.remove(&k);
            }
            None => break,
        }
    }
    // Over its size: the oldest write of all goes, until it fits.
    while Value::Object(decks.clone()).to_string().len() > WRITERS_BYTES {
        let Some(k) = decks
            .iter()
            .min_by_key(|(_, v)| first(v))
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        let empty = match decks.get_mut(&k).and_then(Value::as_array_mut) {
            Some(l) if !l.is_empty() => {
                l.remove(0);
                l.is_empty()
            }
            _ => true,
        };
        if empty {
            decks.remove(&k);
        }
    }
    Value::Object(decks)
}

/// The slides of `path` that sessions other than `session` wrote through
/// deck_edit between the file with sha256 `from` (this session's last
/// look) and the one with `to` (the file now), when journaled writes alone
/// lead from the one to the other; empty when they do not (see
/// `note_write`), or when either sha256 is unknown.
pub fn written_by_others(
    journal: &Value,
    path: &str,
    session: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
) -> Vec<u32> {
    let (Some(from), Some(to)) = (from, to) else {
        return Vec::new();
    };
    let list: Vec<&Value> = journal[path].as_array().into_iter().flatten().collect();
    let mut out: Vec<u32> = Vec::new();
    let mut at = from;
    // Each step follows the newest write made from the file reached so far.
    for _ in 0..=list.len() {
        if at == to {
            return out;
        }
        let Some(e) = list.iter().rev().find(|e| e["from"].as_str() == Some(at)) else {
            return Vec::new();
        };
        let Some(next) = e["to"].as_str() else {
            return Vec::new();
        };
        if e["s"].as_str() != session {
            if e["more"] == true {
                return Vec::new();
            }
            for id in e["slides"].as_array().into_iter().flatten() {
                if let Some(id) = id.as_u64().and_then(|n| u32::try_from(n).ok()) {
                    if !out.contains(&id) {
                        out.push(id);
                    }
                }
            }
        }
        at = next;
    }
    Vec::new()
}

/// (session, deck) pairs remembered, and snapshots kept per pair.
pub const LOOKS_KEPT: usize = 24;
pub const SNAPSHOTS_KEPT: usize = 2;

pub const NOT_RECORDED: &str =
    "(Couldn't record this look; the next answer may repeat these changes.)\n\n";

/// The key of one agent session's look at one deck (the deck's path alone
/// when the call has no session).
pub fn look_key(session: Option<&str>, path: &str) -> String {
    match session {
        Some(s) => format!("{s}\u{1f}{path}"),
        None => path.to_string(),
    }
}

/// The file's sha256 is 64 lowercase hex digits.
pub fn is_sha(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What a session last saw of a deck: the snapshot, the file's stamp and
/// sha256 then (None for a look recorded before looks kept it, or of a deck
/// the host would not read as a package), and when.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub snap: Snapshot,
    pub stamp: String,
    pub sha: Option<String>,
    pub at: u64,
    /// The slides of this deck the session has changed itself.
    pub mine: Vec<u32>,
}

/// Slides a session is remembered to have changed in one deck.
pub const MINE_MAX: usize = 64;

fn mine_of(look: &Value) -> Vec<u32> {
    look["mine"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| u32::try_from(v.as_u64()?).ok())
        .take(MINE_MAX)
        .collect()
}

/// The slides `ids` are this session's own in `path` from now on (it wrote
/// them): changes to them are told in full whoever made them, also another
/// agent. Kept with the session's look; nothing is kept without one.
pub fn claim(store: &mut dyn Store, session: Option<&str>, path: &str, ids: &[u32]) {
    if ids.is_empty() {
        return;
    }
    let lk = look_key(session, path);
    let mut looks = store.looks().as_object().cloned().unwrap_or_default();
    let Some(entry) = looks.get_mut(&lk).and_then(Value::as_object_mut) else {
        return;
    };
    let mut mine = mine_of(&Value::Object(entry.clone()));
    let before = mine.len();
    for id in ids {
        if !mine.contains(id) && mine.len() < MINE_MAX {
            mine.push(*id);
        }
    }
    if mine.len() == before {
        return;
    }
    entry.insert("mine".into(), json!(mine));
    let _ = store.keep_looks(&Value::Object(looks));
}

/// This session's last look at `path`, with its snapshot (None: no look,
/// or its snapshot file is gone).
pub fn seen(store: &dyn Store, session: Option<&str>, path: &str) -> Option<Seen> {
    let v = store.looks()[look_key(session, path)].clone();
    let snap = Snapshot::from_bytes(&store.read(v["file"].as_str()?)?)?;
    Some(Seen {
        snap,
        stamp: v["stamp"].as_str().unwrap_or("").to_string(),
        sha: v["sha"].as_str().filter(|s| is_sha(s)).map(str::to_string),
        at: v["at"].as_u64().unwrap_or(0),
        mine: mine_of(&v),
    })
}

/// Snapshot `deck` for this session's answer; when the file changed since
/// that session last looked, the change block to start the answer with.
/// The snapshot and the look are stored together or not at all. `sha`
/// answers the file's sha256 under `stamp` (or None); it is asked only when
/// a new look is recorded or the stored one has none.
#[allow(clippy::too_many_arguments)]
pub fn look(
    store: &mut dyn Store,
    session: Option<&str>,
    path: &str,
    deck_key: &str,
    deck: &Deck,
    stamp: &str,
    now: u64,
    ago: &dyn Fn(u64) -> String,
    sha: &dyn Fn() -> Option<String>,
) -> String {
    look_taken(
        store,
        session,
        path,
        deck_key,
        &mut || Taken::Snap(Snapshot::of(deck, stamp)),
        stamp,
        now,
        ago,
        sha,
    )
}

/// What a read took of the deck for a look: its snapshot, or only that the
/// snapshot would be over `BYTES_MAX` (too many shapes to keep track of).
#[derive(Debug, Clone)]
pub enum Taken {
    Snap(Snapshot),
    TooLarge { shapes: usize, bytes: usize },
}

/// Whether a look at `path` under `stamp` needs the deck's snapshot: the
/// session's last look was at another version (or there is none).
pub fn needs_snapshot(store: &dyn Store, session: Option<&str>, path: &str, stamp: &str) -> bool {
    let seen = &store.looks()[look_key(session, path)];
    seen["stamp"].as_str() != Some(stamp) || within_now(seen)
}

/// A look kept as too large by a build with a smaller bound (or one that
/// stopped counting at its bound), of a deck that is within the bound now:
/// no look at all, so the deck is read again and its snapshot kept.
fn within_now(seen: &Value) -> bool {
    seen["large"]["bytes"]
        .as_u64()
        .is_some_and(|b| b as usize <= BYTES_MAX)
}

/// How a look's answer begins when it is `too_large_note`.
pub const TOO_LARGE_LEAD: &str = "(deck_edit can't change this deck: ";

fn thousands(n: usize) -> String {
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

/// "it has 22,808 shapes: about 1.6 times what deck_edit can keep track
/// of": how far over a deck is, so an agent can plan a split, from what its
/// snapshot weighs against `BYTES_MAX`. No number of shapes that would fit:
/// that depends on the deck's kinds of shape and how much text they hold.
pub fn too_large_words(shapes: usize, weight: usize) -> String {
    let over = weight as f64 / BYTES_MAX as f64;
    let much = if over < 1.15 {
        "a little more than".to_string()
    } else if over < 9.5 {
        format!("about {over:.1} times what")
    } else {
        format!("about {over:.0} times what")
    };
    format!(
        "it has {} shapes: {much} deck_edit can keep track of",
        thousands(shapes)
    )
}

/// Tests: a deck's slides as a snapshot takes them.
#[cfg(test)]
fn slides_of(deck: &[u8]) -> Vec<SlideSnap> {
    use crate::largedeck::DiskHost;
    let h = DiskHost::new();
    h.put("d.pptx", deck.to_vec());
    let (slides, _) = crate::pass::by_range(&h, "d.pptx", &mut |parts, _| {
        let mut slides = Vec::new();
        crate::pptx::read_each(parts, &mut |_, s| {
            slides.push(SlideSnap::of(&s));
            Ok(())
        })?;
        Ok(slides)
    })
    .unwrap();
    slides
}

/// Tests: what a deck's snapshot weighs against `BYTES_MAX`.
#[cfg(test)]
pub fn weight_of(deck: &[u8]) -> usize {
    let mut w = Weight::default();
    for s in &slides_of(deck) {
        w.add(s);
    }
    w.0
}

/// By hand (`large_tests::measure_peaks`): a deck's snapshot by stored form
/// and by kind of shape, and what it weighs.
#[cfg(test)]
pub fn measured(deck: &[u8]) -> Vec<String> {
    let snap = Snapshot {
        stamp: "123456:1764460000000:v12".into(),
        texts: true,
        notes_full: true,
        slides: slides_of(deck),
    };
    let shapes: usize = snap.slides.iter().map(|s| s.shapes.len()).sum();
    let mut out = vec![format!("{} slides, {shapes} shapes", snap.slides.len())];
    let mut w = Weight::default();
    for s in &snap.slides {
        w.add(s);
    }
    out.push(format!(
        "weighs {:.2} MiB, {:.0} bytes a shape: {:.0} % of the bound",
        w.0 as f64 / 1048576.0,
        w.0 as f64 / shapes.max(1) as f64,
        w.0 as f64 * 100.0 / BYTES_MAX as f64
    ));
    for (name, t, p) in [
        ("with text excerpts", true, true),
        ("without them", false, true),
        ("in the smallest form", false, false),
    ] {
        let n = snap.write(t, p, usize::MAX).unwrap().len();
        out.push(format!(
            "stored {name}: {:.2} MiB, {:.0} bytes a shape",
            n as f64 / 1048576.0,
            n as f64 / shapes.max(1) as f64
        ));
    }
    let Some(first) = snap.slides.first() else {
        return out;
    };
    let empty = SlideSnap {
        shapes: Vec::new(),
        ..first.clone()
    };
    let base = Snapshot::slide_weight(&empty);
    let mut kinds: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for sh in snap.slides.iter().flat_map(|s| s.shapes.iter()) {
        let one = SlideSnap {
            shapes: vec![sh.clone()],
            ..empty.clone()
        };
        let e = kinds.entry(sh.kind.clone()).or_default();
        e.0 += 1;
        e.1 += Snapshot::slide_weight(&one) - base;
    }
    for (k, (n, b)) in kinds {
        out.push(format!("{k}: {n}, {:.0} bytes each", b as f64 / n as f64));
    }
    out
}

/// A deck whose snapshot is over `BYTES_MAX`, as a look answers it: read
/// and checked, never changed by `deck_edit`.
pub fn too_large_note(shapes: usize, bytes: usize) -> String {
    format!(
        "{TOO_LARGE_LEAD}{}. Reading, checking and rendering work. To change it: split it into smaller decks, or ask the person to make the change in PowerPoint.)\n",
        too_large_words(shapes, bytes)
    )
}

/// This session's look at `path` is to be taken again (its snapshot and
/// sha256 may be of two versions): the next look takes a new snapshot.
pub fn forget_look(store: &mut dyn Store, session: Option<&str>, path: &str) {
    let lk = look_key(session, path);
    let mut looks = store.looks().as_object().cloned().unwrap_or_default();
    if let Some(o) = looks.get_mut(&lk).and_then(Value::as_object_mut) {
        o.insert("stamp".into(), json!(""));
        o.remove("sha");
        let _ = store.keep_looks(&Value::Object(looks));
    }
}

/// The look's entry for a deck too large to snapshot (`Taken::TooLarge`):
/// (shapes, bytes), when that is the session's last look.
pub fn too_large(store: &dyn Store, session: Option<&str>, path: &str) -> Option<(usize, usize)> {
    let seen = &store.looks()[look_key(session, path)];
    if within_now(seen) {
        return None;
    }
    let v = &seen["large"];
    Some((
        v["shapes"].as_u64()? as usize,
        v["bytes"].as_u64()? as usize,
    ))
}

/// As `look`, with the snapshot taken by `take` (asked only when the look
/// is new).
#[allow(clippy::too_many_arguments)]
pub fn look_taken(
    store: &mut dyn Store,
    session: Option<&str>,
    path: &str,
    deck_key: &str,
    take: &mut dyn FnMut() -> Taken,
    stamp: &str,
    now: u64,
    ago: &dyn Fn(u64) -> String,
    sha: &dyn Fn() -> Option<String>,
) -> String {
    let lk = look_key(session, path);
    let mut looks = store.looks().as_object().cloned().unwrap_or_default();
    let seen = looks.get(&lk).cloned().unwrap_or(Value::Null);
    if seen["stamp"].as_str() == Some(stamp) && !within_now(&seen) {
        let missing = seen["sha"].as_str().is_none();
        if let Some(o) = looks.get_mut(&lk).and_then(Value::as_object_mut) {
            o.insert("at".into(), json!(now));
            if missing {
                if let Some(s) = sha() {
                    o.insert("sha".into(), json!(s));
                }
            }
        }
        let _ = store.keep_looks(&Value::Object(looks));
        let large = &seen["large"];
        return match (large["shapes"].as_u64(), large["bytes"].as_u64()) {
            (Some(n), Some(b)) => too_large_note(n as usize, b as usize),
            _ => String::new(),
        };
    }
    let new = match take() {
        Taken::Snap(s) => s,
        Taken::TooLarge { shapes, bytes } => {
            let dir = format!("snapshots/{deck_key}/{:016x}", hash(session.unwrap_or("")));
            let mut entry = json!({"stamp": stamp, "at": now, "dir": dir,
                                   "large": {"shapes": shapes, "bytes": bytes}});
            if let Some(s) = sha().filter(|s| is_sha(s)) {
                entry["sha"] = json!(s);
            }
            looks.insert(lk, entry);
            while looks.len() > LOOKS_KEPT {
                let oldest = looks
                    .iter()
                    .min_by_key(|(_, v)| v["at"].as_u64().unwrap_or(0))
                    .map(|(k, _)| k.clone());
                match oldest.and_then(|o| looks.remove(&o)) {
                    Some(v) => {
                        if let Some(d) = v["dir"].as_str() {
                            store.remove(d);
                        }
                    }
                    None => break,
                }
            }
            let _ = store.keep_looks(&Value::Object(looks));
            return too_large_note(shapes, bytes);
        }
    };
    let file_sha = sha();
    let mut text = seen["file"]
        .as_str()
        .and_then(|f| store.read(f))
        .and_then(|b| Snapshot::from_bytes(&b))
        .and_then(|old| {
            let at = seen["at"].as_u64().unwrap_or(now);
            let theirs = written_by_others(
                &store.writers(),
                path,
                session,
                seen["sha"].as_str(),
                file_sha.as_deref(),
            );
            block_for(&old, &new, &ago(at), &theirs, &mine_of(&seen))
        })
        .unwrap_or_default();
    if !record(
        store,
        session,
        path,
        deck_key,
        &new,
        file_sha.as_deref(),
        now,
    ) {
        text.push_str(NOT_RECORDED);
    }
    text
}

/// The `prev` a new look at `file` (the file's sha256 `sha`) keeps of the
/// look `old` it replaces: the old look itself when it was of another
/// version, the old look's own `prev` when it was of this one. Its
/// snapshot is named by the time in its file name (the folder is the
/// look's).
fn prev_of(old: &Value, file: &str, sha: Option<&str>) -> Option<Value> {
    let old_sha = old["sha"].as_str().filter(|s| is_sha(s));
    let old_file = old["file"].as_str()?;
    if old_sha.is_some() && old_sha == sha {
        return old.get("prev").cloned().filter(Value::is_object);
    }
    if old_file == file {
        return None;
    }
    let ms: u64 = old_file
        .rsplit('/')
        .next()?
        .strip_suffix(".json")?
        .parse()
        .ok()?;
    Some(json!({"ms": ms, "sha": old_sha?}))
}

/// Where the plugin keeps a snapshot of one version of a deck.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub file: String,
    /// It is this session's look, or the look before it.
    pub own: bool,
    /// When it was taken (ms): the version was the file then.
    pub at: u64,
}

/// The snapshots of `path` at the file whose sha256 is `sha` the plugin
/// still names: this session's look or the one before it first, then any
/// other session's. Each look names at most two versions, and looks are
/// `LOOKS_KEPT` at most; nothing is read here.
pub fn kept_at_sha(store: &dyn Store, session: Option<&str>, path: &str, sha: &str) -> Vec<Kept> {
    let mut out = Vec::new();
    if !is_sha(sha) {
        return out;
    }
    let looks = store.looks();
    let Some(m) = looks.as_object() else {
        return out;
    };
    let own = look_key(session, path);
    let of_deck = |k: &str| k == path || k.rsplit_once('\u{1f}').is_some_and(|(_, p)| p == path);
    let mut keys: Vec<&String> = m.keys().filter(|k| of_deck(k)).collect();
    keys.sort_by_key(|k| **k != own);
    let ms_of = |f: &str| -> u64 {
        f.rsplit('/')
            .next()
            .and_then(|n| n.strip_suffix(".json"))
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    for k in keys {
        let v = &m[k.as_str()];
        let mine = **k == own;
        if v["sha"].as_str() == Some(sha) {
            if let Some(f) = v["file"].as_str() {
                out.push(Kept {
                    file: f.to_string(),
                    own: mine,
                    at: ms_of(f),
                });
            }
        }
        if v["prev"]["sha"].as_str() == Some(sha) {
            if let (Some(dir), Some(ms)) = (v["dir"].as_str(), v["prev"]["ms"].as_u64()) {
                out.push(Kept {
                    file: format!("{dir}/{ms}.json"),
                    own: mine,
                    at: ms,
                });
            }
        }
    }
    out
}

/// The snapshot of `path` at the file whose sha256 is `sha`, the first of
/// `kept_at_sha` that reads.
pub fn at_sha(store: &dyn Store, session: Option<&str>, path: &str, sha: &str) -> Option<Snapshot> {
    kept_at_sha(store, session, path, sha)
        .iter()
        .find_map(|k| store.read(&k.file).and_then(|b| Snapshot::from_bytes(&b)))
}

/// Record `snap` as this session's look at `path` (with the file's sha256
/// when known): the snapshot and the look stored together or not at all.
/// Whether it was kept.
pub fn record(
    store: &mut dyn Store,
    session: Option<&str>,
    path: &str,
    deck_key: &str,
    snap: &Snapshot,
    sha: Option<&str>,
    now: u64,
) -> bool {
    let lk = look_key(session, path);
    let dir = format!("snapshots/{deck_key}/{:016x}", hash(session.unwrap_or("")));
    let mut looks = store.looks().as_object().cloned().unwrap_or_default();
    let file = format!("{dir}/{now}.json");
    let Some(bytes) = snap.to_bytes() else {
        return false;
    };
    if !store.write(&file, &bytes) {
        return false;
    }
    let mut entry = json!({"stamp": snap.stamp, "file": file, "at": now, "dir": dir});
    let sha = sha.filter(|s| is_sha(s));
    if let Some(s) = sha {
        entry["sha"] = json!(s);
    }
    // The look before, when the look moves to another version: its snapshot
    // file is the other one this pair's folder keeps, so a plan a script
    // made from it can still be checked against it (`at_sha`).
    let prev = looks.get(&lk).and_then(|old| prev_of(old, &file, sha));
    let prev_file = prev
        .as_ref()
        .and_then(|p| p["ms"].as_u64())
        .map(|ms| format!("{dir}/{ms}.json"));
    if let Some(p) = prev {
        entry["prev"] = p;
    }
    // The slides the session changed stay its own from look to look.
    if let Some(mine) = looks.get(&lk).map(mine_of).filter(|m| !m.is_empty()) {
        entry["mine"] = json!(mine);
    }
    looks.insert(lk, entry);
    let mut evicted = Vec::new();
    while looks.len() > LOOKS_KEPT {
        let oldest = looks
            .iter()
            .min_by_key(|(_, v)| v["at"].as_u64().unwrap_or(0))
            .map(|(k, _)| k.clone());
        match oldest.and_then(|o| looks.remove(&o)) {
            Some(v) => evicted.push(v),
            None => break,
        }
    }
    if !store.keep_looks(&Value::Object(looks.clone())) {
        store.remove(&file);
        return false;
    }
    // Snapshots no look refers to go: an evicted pair's folder, and in this
    // pair's folder all but the newest two, or, when the look keeps the one
    // before it, all but that one and the newest.
    let live: HashSet<String> = looks
        .values()
        .filter_map(|v| v["dir"].as_str().map(str::to_string))
        .collect();
    for v in evicted {
        if let Some(d) = v["dir"].as_str().filter(|d| !live.contains(*d)) {
            store.remove(d);
        }
    }
    let mut times: Vec<u64> = store
        .list(&dir)
        .iter()
        .filter_map(|n| n.strip_suffix(".json")?.parse().ok())
        .collect();
    times.sort_unstable();
    let extra = times.len().saturating_sub(SNAPSHOTS_KEPT);
    for (i, t) in times.iter().enumerate() {
        let f = format!("{dir}/{t}.json");
        let gone = match &prev_file {
            Some(p) => f != file && f != *p,
            None => i < extra && f != file,
        };
        if gone {
            store.remove(&f);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stored form is written as the value tree serializes, byte for
    /// byte, in each of its three forms; a form over the cap is None.
    #[test]
    fn the_stored_form_is_the_json_of_old_byte_for_byte() {
        let mut decks: Vec<Snapshot> = [
            "transitions",
            "agent-written-raw",
            "interactive",
            "paragraphs",
        ]
        .iter()
        .filter_map(|n| {
            let p = format!(
                "{}/tests/fixtures/timing/decks/{n}.pptx",
                env!("CARGO_MANIFEST_DIR")
            );
            let bytes = std::fs::read(p).ok()?;
            let z = zip::Zip::open(&bytes).ok()?;
            Some(Snapshot::of(&pptx::read(&z, &bytes).ok()?, "123:456"))
        })
        .collect();
        assert!(decks.len() >= 3);
        // Odd strings and every optional field on and off.
        let mut odd = decks[0].clone();
        odd.stamp = "a\"b\\c\n\u{1}\u{7f}é😀/".into();
        if let Some(s) = odd.slides.first_mut() {
            s.cid = Some("{\"x\"}".into());
            s.transition = None;
            s.notes_cut = None;
            s.effects = vec!["\t".into(), "ü".into()];
            if let Some(sh) = s.shapes.first_mut() {
                sh.text = "line\r\nnext\u{8}\u{c}\u{1f}".into();
                sh.rect = None;
                sh.rot = None;
                sh.image = Some((u64::MAX, u32::MAX));
                sh.crop = Some([-1, 0, i64::MAX, i64::MIN]);
                sh.para_hashes = Some(vec![u64::MAX, 0]);
                sh.cells = Some(1);
            }
        }
        odd.texts = false;
        decks.push(odd);
        for d in &decks {
            for (t, p) in [(true, true), (false, true), (false, false), (true, false)] {
                let want = d.json(t, p).to_string().into_bytes();
                assert_eq!(d.write(t, p, usize::MAX).unwrap(), want);
                assert_eq!(d.write(t, p, want.len()).unwrap(), want);
                assert!(d.write(t, p, want.len() - 1).is_none());
            }
        }
    }
    use crate::{pptx, zip};

    fn corpus(name: &str) -> pptx::Deck {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/{name}.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = zip::Zip::open(&bytes).unwrap();
        pptx::read(&z, &bytes).unwrap()
    }

    #[test]
    fn a_snapshot_survives_its_file() {
        let s = Snapshot::of(&corpus("triggers"), "1:2");
        let back = Snapshot::from_bytes(&s.to_bytes().unwrap()).unwrap();
        assert_eq!(s, back);
        assert!(changes(&s, &back).is_empty());
        assert!(block(&s, &back, "now").is_none());
    }

    #[test]
    fn each_stored_form_is_taken_exactly_when_the_fuller_one_does_not_fit() {
        let s = Snapshot::of(&corpus("paragraphs"), "1:2");
        let len = |t, p| s.json(t, p).to_string().len();
        let (full, no_text, bare) = (len(true, true), len(false, true), len(false, false));
        assert!(full > no_text && no_text > bare, "{full} {no_text} {bare}");
        let read = |max| Snapshot::from_bytes(&s.to_bytes_within(max)?);
        let tier = |max| {
            read(max).map(|b| {
                let hashes = b
                    .slides
                    .iter()
                    .any(|x| x.shapes.iter().any(|sh| sh.para_hashes.is_some()));
                (b.texts, hashes)
            })
        };
        assert_eq!(tier(full), Some((true, true)));
        assert_eq!(tier(full - 1), Some((false, true)));
        assert_eq!(tier(no_text), Some((false, true)));
        assert_eq!(tier(no_text - 1), Some((false, false)));
        assert_eq!(tier(bare), Some((false, false)));
        assert_eq!(tier(bare - 1), None);
        // The barest form still guards the rest, and compares as the same.
        let b = read(bare).unwrap();
        assert!(b.slides[0].shapes.iter().all(|x| x.spacing.is_some()));
        assert!(changes(&s, &b).is_empty() && changes(&b, &s).is_empty());
    }

    #[test]
    fn edits_are_reported_slide_by_slide() {
        let deck = corpus("triggers");
        let old = Snapshot::of(&deck, "a");
        let mut d = deck.clone();
        // Slide 257 moves to the end, a new slide arrives, one is hidden.
        let s257 = d.slides.remove(1);
        d.slides.push(s257);
        let mut extra = d.slides[0].clone();
        extra.id = 300;
        extra.shapes.clear();
        extra.timeline = Default::default();
        d.slides.insert(1, extra);
        for (i, s) in d.slides.iter_mut().enumerate() {
            s.n = i + 1;
        }
        d.slides[0].hidden = true;
        let s = &mut d.slides[0];
        s.shapes[0].paras[0].runs[0].text = "Warm days".into();
        if let Some(r) = s.shapes[1].rect.as_mut() {
            r.x += (1.2 * EMU_IN) as i64;
        }
        s.shapes.remove(3);
        s.notes = "new notes".into();
        let new = Snapshot::of(&d, "b");
        let all = changes(&old, &new);
        let has = |want: &str| all.iter().any(|l| l.contains(want));
        assert!(has("slide 300 added at position 2"), "{all:#?}");
        assert!(has("slide 257 moved from position 2 to 4"), "{all:#?}");
        assert!(!has("slide 258 moved"), "{all:#?}");
        assert!(has("slide 256 hidden"), "{all:#?}");
        assert!(
            has("slide 256 #2 \"A\" text \"A\" → \"Warm days\""),
            "{all:#?}"
        );
        assert!(has("slide 256 #3 \"B\" moved 1.2in right"), "{all:#?}");
        assert!(has("slide 256 #5 \"D\" deleted"), "{all:#?}");
        assert!(has("slide 256 speaker notes changed"), "{all:#?}");
        let b = block(&old, &new, "3 min ago").unwrap();
        assert!(
            b.starts_with("Changed since your last look (3 min ago), by you or someone else:\n- "),
            "{b}"
        );
        eprintln!("{b}");
        assert!(b.contains("\nAny of these you did not make yourself are the person's edits (in PowerPoint or elsewhere): keep them, build on them, and tell the person in a line that you saw them. What you remember of this deck, or a copy you unpacked, is out of date: read it again before you change it.\n"), "{b}");
    }

    #[test]
    fn an_inserted_click_is_one_change_not_every_later_line() {
        let mut d = corpus("triggers");
        d.slides[0].timeline = timing::parse_text(
            "1 click: fade-in #2 0.5s\n2 click: fade-in #3 0.5s\n3 click: fade-in #4 0.5s",
        )
        .unwrap();
        let old = Snapshot::of(&d, "a");
        d.slides[0].timeline = timing::parse_text(
            "1 click: fade-in #2 0.5s\n2 click: zoom-in #5 1s\n3 click: fade-in #3 0.5s\n4 click: fade-in #4 0.5s",
        )
        .unwrap();
        let all = changes(&old, &Snapshot::of(&d, "b"));
        assert_eq!(
            all,
            [
                "slide 256 click 2 added",
                "slide 256 click 2: + click: zoom-in #5 1s"
            ],
            "{all:#?}"
        );
        // An effect taken from click 1 to click 3.
        d.slides[0].timeline = timing::parse_text(
            "1 click: fade-in #2 0.5s\n2 click: fade-in #3 0.5s ; with: fade-in #4 0.5s",
        )
        .unwrap();
        let old = Snapshot::of(&d, "a");
        d.slides[0].timeline = timing::parse_text(
            "1 click: fade-in #2 0.5s ; with: fade-in #4 0.5s\n2 click: fade-in #3 0.5s",
        )
        .unwrap();
        let all = changes(&old, &Snapshot::of(&d, "b"));
        assert_eq!(
            all,
            ["slide 256: with: fade-in #4 0.5s moved from click 2 to click 1"],
            "{all:#?}"
        );
    }

    #[test]
    fn shapes_match_by_creation_id_then_id_and_name_then_name_and_kind() {
        let mut deck = corpus("morph");
        deck.slides.truncate(1);
        for (i, sh) in deck.slides[0].shapes.iter_mut().enumerate() {
            sh.creation_id = Some(format!("{{C{i}}}"));
        }
        let old = Snapshot::of(&deck, "a");
        let sh = &mut deck.slides[0].shapes[0];
        sh.id = 77;
        sh.name = "Renamed".into();
        let all = changes(&old, &Snapshot::of(&deck, "b"));
        assert_eq!(
            all,
            [
                "slide 256 #77 \"Renamed\": id 2 → 77",
                "slide 256 #77 renamed \"Box\" → \"Renamed\""
            ],
            "{all:#?}"
        );
        // PowerPoint repairing a script's duplicated id: an id change at most.
        let raw = corpus("agent-written-raw");
        let saved = corpus("agent-written");
        let all = changes(&Snapshot::of(&raw, "a"), &Snapshot::of(&saved, "b"));
        assert!(
            all.iter()
                .all(|l| !l.contains("added") && !l.contains("deleted")),
            "{all:#?}"
        );
        assert!(
            all.contains(&"slide 257 #3 \"Same\": id 2 → 3".to_string()),
            "{all:#?}"
        );
    }

    fn with_cids(mut d: pptx::Deck, prefix: &str) -> pptx::Deck {
        for (i, s) in d.slides.iter_mut().enumerate() {
            s.creation_id = Some(format!("{prefix}-s{i}"));
            for (j, sh) in s.shapes.iter_mut().enumerate() {
                sh.creation_id = Some(format!("{prefix}-{i}-{j}"));
            }
        }
        d
    }

    #[test]
    fn regenerated_is_said_from_creation_ids_and_changes_still_listed() {
        // A PowerPoint-made deck (ids 256…) replaced by a python-pptx one:
        // same slide ids, no creation ids left.
        let made = with_cids(corpus("triggers"), "pp");
        let old = Snapshot::of(&made, "a");
        let mut rebuilt = corpus("triggers");
        rebuilt.slides[0].shapes[0].paras[0].runs[0].text = "Rebuilt".into();
        let b = block(&old, &Snapshot::of(&rebuilt, "b"), "now").unwrap();
        let lines: Vec<&str> = b.lines().collect();
        assert!(
            lines[1]
                .starts_with("- The deck looks regenerated rather than edited: 0 of the 14 ids"),
            "{b}"
        );
        assert!(b.contains("text \"A\" → \"Rebuilt\""), "{b}");
        // A 1-slide deck that gains two slides: no warning.
        let mut one = with_cids(corpus("triggers"), "pp");
        one.slides.truncate(1);
        let old = Snapshot::of(&one, "a");
        let mut more = one.clone();
        for k in 0..2 {
            let mut s = one.slides[0].clone();
            s.id = 300 + k;
            s.n = 2 + k as usize;
            s.creation_id = Some(format!("new{k}"));
            more.slides.push(s);
        }
        let b = block(&old, &Snapshot::of(&more, "b"), "now").unwrap();
        assert!(!b.contains("regenerated"), "{b}");
        assert!(b.contains("slide 300 added at position 2"), "{b}");
        // Few creation ids: never a warning.
        let plain = Snapshot::of(&corpus("transitions"), "a");
        let mut d = corpus("transitions");
        for (i, s) in d.slides.iter_mut().enumerate() {
            s.id = 1000 + i as u32;
        }
        assert!(regenerated(&plain, &Snapshot::of(&d, "b")).is_none());
    }

    #[test]
    fn slide_creation_ids_appearing_alone_are_no_change() {
        // A snapshot stored before the reader found slides' creation ids
        // (p:cSld/p:extLst) has none; the deck read now has them.
        let now = with_cids(corpus("triggers"), "pp");
        let mut then = now.clone();
        for s in then.slides.iter_mut() {
            s.creation_id = None;
        }
        let stored = Snapshot::of(&then, "a").to_bytes().unwrap();
        let old = Snapshot::from_bytes(&stored).unwrap();
        assert!(old.slides.iter().all(|s| s.cid.is_none()));
        let new = Snapshot::of(&now, "a");
        assert!(new.slides.iter().all(|s| s.cid.is_some()));
        assert!(changes(&old, &new).is_empty());
        assert_eq!(regenerated(&old, &new), None);
        assert_eq!(block(&old, &new, "now"), None);
        // Nor the other way round (a snapshot newer than the deck's read).
        assert!(changes(&new, &old).is_empty());
        assert_eq!(block(&new, &old, "now"), None);
    }

    #[test]
    fn long_reports_are_cut_and_lines_bounded() {
        let deck = corpus("transitions");
        let old = Snapshot::of(&deck, "a");
        let mut d = deck.clone();
        for s in d.slides.iter_mut() {
            for sh in s.shapes.iter_mut() {
                if let Some(r) = sh.rect.as_mut() {
                    r.y += EMU_IN as i64;
                    r.w += EMU_IN as i64;
                }
                sh.name = "n".repeat(500);
            }
            let first = s.shapes[0].clone();
            for k in 0..6 {
                let mut c = first.clone();
                c.id = 100 + k;
                s.shapes.push(c);
            }
            for sh in s.shapes.iter_mut() {
                for p in sh.paras.iter_mut() {
                    for r in p.runs.iter_mut() {
                        r.text.push('!');
                    }
                }
            }
            s.hidden = true;
            s.notes = "x".into();
        }
        let b = block(&old, &Snapshot::of(&d, "b"), "now").unwrap();
        assert_eq!(
            b.lines().filter(|l| l.starts_with("- ")).count(),
            LINES_MAX + 1,
            "{b}"
        );
        assert!(b.contains("- and "), "{b}");
        assert!(
            b.lines().all(|l| l.chars().count() <= LINE_CHARS + 2),
            "{b}"
        );
    }

    #[test]
    fn without_text_excerpts_a_change_says_so_plainly() {
        let deck = corpus("triggers");
        let mut old = Snapshot::of(&deck, "a");
        old.texts = false;
        for s in old.slides.iter_mut() {
            for sh in s.shapes.iter_mut() {
                sh.text.clear();
                sh.para_hashes = None;
            }
        }
        let mut d = deck.clone();
        d.slides[0].shapes[0].paras[0].runs[0].text = "New".into();
        let all = changes(&old, &Snapshot::of(&d, "b"));
        assert_eq!(
            all,
            ["slide 256 #2 \"A\" text changed (deck_read shows it), now begins \"New\""],
            "{all:#?}"
        );
    }

    #[derive(Default)]
    struct Mem {
        files: std::collections::BTreeMap<String, Vec<u8>>,
        looks: Value,
        refuse_looks: bool,
        writers: Value,
    }

    impl Store for Mem {
        fn read(&self, f: &str) -> Option<Vec<u8>> {
            self.files.get(f).cloned()
        }
        fn write(&mut self, f: &str, b: &[u8]) -> bool {
            self.files.insert(f.to_string(), b.to_vec());
            true
        }
        fn remove(&mut self, p: &str) {
            self.files
                .retain(|k, _| k != p && !k.starts_with(&format!("{p}/")));
        }
        fn list(&self, dir: &str) -> Vec<String> {
            self.files
                .keys()
                .filter_map(|k| k.strip_prefix(&format!("{dir}/")).map(str::to_string))
                .collect()
        }
        fn looks(&self) -> Value {
            self.looks.clone()
        }
        fn keep_looks(&mut self, v: &Value) -> bool {
            if self.refuse_looks {
                return false;
            }
            self.looks = v.clone();
            true
        }
        fn writers(&self) -> Value {
            self.writers.clone()
        }
    }

    /// A plan a script made from an earlier version is checked against that
    /// version: this session's look keeps the one before it when it moves
    /// (its snapshot is the other file its folder keeps), and another
    /// session's look serves too. A version no look names is not found.
    #[test]
    fn a_version_is_found_by_its_sha256_in_a_look_or_the_one_before() {
        let mut m = Mem::default();
        let sha = |n: u64| format!("{n:064x}");
        let snap = |n: usize, stamp: &str| Snapshot::of(&edited(n), stamp);
        assert!(record(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &snap(0, "s0"),
            Some(&sha(1)),
            10
        ));
        // The same version looked at again keeps no "before".
        assert!(record(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &snap(0, "s0"),
            Some(&sha(1)),
            11
        ));
        assert!(m.looks[look_key(Some("A"), "d.pptx")]["prev"].is_null());
        assert!(record(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &snap(1, "s1"),
            Some(&sha(2)),
            20
        ));
        let lk = look_key(Some("A"), "d.pptx");
        assert_eq!(m.looks[&lk]["prev"]["sha"], sha(1));
        assert_eq!(
            at_sha(&m, Some("A"), "d.pptx", &sha(1)).unwrap().stamp,
            "s0"
        );
        assert_eq!(
            at_sha(&m, Some("A"), "d.pptx", &sha(2)).unwrap().stamp,
            "s1"
        );
        // Looked at again at the same version: the one before stays.
        assert!(record(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &snap(1, "s1"),
            Some(&sha(2)),
            25
        ));
        assert_eq!(m.looks[&lk]["prev"]["sha"], sha(1));
        assert_eq!(
            at_sha(&m, Some("A"), "d.pptx", &sha(1)).unwrap().stamp,
            "s0"
        );
        // Another session's look of the deck serves; not of another deck.
        assert!(record(
            &mut m,
            Some("B"),
            "d.pptx",
            "d-1",
            &snap(2, "s2"),
            Some(&sha(3)),
            30
        ));
        assert!(record(
            &mut m,
            Some("B"),
            "e.pptx",
            "e-1",
            &snap(3, "s3"),
            Some(&sha(4)),
            31
        ));
        assert_eq!(
            at_sha(&m, Some("A"), "d.pptx", &sha(3)).unwrap().stamp,
            "s2"
        );
        assert!(at_sha(&m, Some("A"), "d.pptx", &sha(4)).is_none());
        // Two moves on: the oldest version is swept with its file.
        assert!(record(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &snap(4, "s4"),
            Some(&sha(5)),
            40
        ));
        assert!(at_sha(&m, Some("A"), "d.pptx", &sha(1)).is_none());
        assert_eq!(
            at_sha(&m, Some("A"), "d.pptx", &sha(2)).unwrap().stamp,
            "s1"
        );
        assert_eq!(
            m.list(m.looks[&lk]["dir"].as_str().unwrap()).len(),
            SNAPSHOTS_KEPT
        );
        assert!(at_sha(&m, Some("A"), "d.pptx", "not a sha").is_none());
    }

    /// A look kept as too large by a build with a smaller bound is no look
    /// once the deck is within the bound: the deck is read again, its
    /// snapshot kept, and deck_edit is not refused for a deck it can change.
    #[test]
    fn a_too_large_look_of_a_deck_within_the_bound_now_is_taken_again() {
        let mut m = Mem::default();
        let ago = |_| "now".to_string();
        let lk = look_key(Some("A"), "d.pptx");
        // As the build with 2 MiB left it: counted to just over its bound.
        m.looks = json!({lk.clone(): {"stamp": "s0", "at": 1, "dir": "snapshots/d-1/x",
            "large": {"shapes": 10_858, "bytes": (2 << 20) + 300}}});
        assert_eq!(too_large(&m, Some("A"), "d.pptx"), None);
        assert!(needs_snapshot(&m, Some("A"), "d.pptx", "s0"));
        let mut asked = 0;
        let t = look_taken(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &mut || {
                asked += 1;
                Taken::Snap(Snapshot::of(&edited(0), "s0"))
            },
            "s0",
            2,
            &ago,
            &|| None,
        );
        assert_eq!((asked, t.as_str()), (1, ""));
        assert!(m.looks[&lk]["large"].is_null() && m.looks[&lk]["file"].is_string());
        // One that is over the bound as it is now stays what it is.
        m.looks = json!({lk.clone(): {"stamp": "s0", "at": 1, "dir": "snapshots/d-1/x",
            "large": {"shapes": 22_808, "bytes": BYTES_MAX * 2}}});
        assert_eq!(
            too_large(&m, Some("A"), "d.pptx"),
            Some((22_808, BYTES_MAX * 2))
        );
        assert!(!needs_snapshot(&m, Some("A"), "d.pptx", "s0"));
    }

    /// The bound is on what a snapshot takes in a call, so the text it
    /// keeps beside its record counts: a deck of long paragraphs is not
    /// 200 bytes a shape.
    #[test]
    fn a_slide_weighs_its_record_and_the_text_kept_beside_it() {
        let mut slide = SlideSnap::of(&edited(0).slides[0]);
        let record = Snapshot::slide_bytes(&slide);
        let plain = Snapshot::slide_weight(&slide);
        assert!(plain >= record);
        let sh = &mut slide.shapes[0];
        sh.text = "t".repeat(60);
        sh.para_hashes = Some(vec![7; PARA_HASHES_MAX]);
        sh.para_texts = Now(vec!["p".repeat(PARA_TEXT_MAX); PARA_HASHES_MAX]);
        let heavy = Snapshot::slide_weight(&slide);
        assert!(
            heavy >= plain + PARA_HASHES_MAX * (PARA_TEXT_MAX + 24 + 8),
            "{plain} {heavy}"
        );
        // And the smallest stored form did not grow with it.
        assert!(Snapshot::slide_bytes(&slide) <= record + 8, "{record}");
        let mut w = Weight::default();
        let mut slides = 0;
        while w.add(&slide) {
            slides += 1;
        }
        assert!(
            slides < BYTES_MAX / heavy + 1 && w.0 > BYTES_MAX,
            "{slides}"
        );
    }

    #[test]
    fn a_deck_over_the_bound_is_told_how_far() {
        let w = |x: f64| too_large_words(22_808, (BYTES_MAX as f64 * x) as usize);
        assert_eq!(
            w(1.01),
            "it has 22,808 shapes: a little more than deck_edit can keep track of"
        );
        assert_eq!(
            w(1.149),
            "it has 22,808 shapes: a little more than deck_edit can keep track of"
        );
        assert_eq!(
            w(1.16),
            "it has 22,808 shapes: about 1.2 times what deck_edit can keep track of"
        );
        assert_eq!(
            w(1.64),
            "it has 22,808 shapes: about 1.6 times what deck_edit can keep track of"
        );
        assert_eq!(
            w(9.4),
            "it has 22,808 shapes: about 9.4 times what deck_edit can keep track of"
        );
        assert_eq!(
            w(512.3),
            "it has 22,808 shapes: about 512 times what deck_edit can keep track of"
        );
    }

    fn edited(n: usize) -> pptx::Deck {
        let mut d = corpus("triggers");
        d.slides[0].shapes[0].paras[0].runs[0].text = format!("Edit {n}");
        d
    }

    /// Several agents on one deck: what changed on a slide another agent's
    /// deck_edit wrote is said in one line; a session's own slides, and what
    /// no agent's write explains (the person's edits), in full.
    #[test]
    fn other_agents_slides_are_told_in_a_line_and_the_rest_in_full() {
        let deck = corpus("triggers");
        let old = Snapshot::of(&deck, "a");
        let ids: Vec<u32> = deck.slides.iter().map(|s| s.id).collect();
        assert!(ids.len() >= 3, "{ids:?}");
        let mut d = deck.clone();
        d.slides[0].shapes[0].paras[0].runs[0].text = "Mine".into();
        d.slides[1].notes = "theirs".into();
        d.slides[2].hidden = true;
        let mut extra = d.slides[0].clone();
        extra.id = 300;
        extra.shapes.clear();
        extra.timeline = Default::default();
        d.slides.push(extra);
        for (i, s) in d.slides.iter_mut().enumerate() {
            s.n = i + 1;
        }
        let new = Snapshot::of(&d, "b");
        // No other agent wrote: every line, as with one agent, whatever is "mine".
        let whole = block(&old, &new, "now").unwrap();
        assert_eq!(
            Some(whole.clone()),
            block_for(&old, &new, "now", &[], &[ids[0]])
        );
        assert!(
            whole.contains(&format!("slide {} speaker notes changed", ids[1])),
            "{whole}"
        );
        assert!(
            whole.ends_with("read it again before you change it.\n\n"),
            "{whole}"
        );
        // Other agents wrote the second slide and the new one; the third is
        // the person's (no write explains it) and the first is this session's.
        let b = block_for(&old, &new, "now", &[ids[1], 300], &[ids[0]]).unwrap();
        assert!(b.contains("\"Mine\""), "{b}");
        assert!(b.contains(&format!("slide {} hidden", ids[2])), "{b}");
        assert!(
            !b.contains("speaker notes changed") && !b.contains("slide 300 added"),
            "{b}"
        );
        // The person's sentence closes the full lines; the other agents'
        // work follows it, in a line of its own.
        let also = format!(
            "read it again before you change it.\nAlso, by other agents working on this deck: 2 changes on 2 slides other agents are working on (slide {}, 300 (added)). Leave those slides to them; deck_read shows a slide as it is now.\n\n",
            ids[1]
        );
        assert!(b.ends_with(&also), "{b}");
        assert!(
            b.contains("\nAny of these you did not make yourself"),
            "{b}"
        );
        assert!(
            !b.contains("was changed by another agent's deck_edit"),
            "{b}"
        );
        // A slide both wrote is told in full, and as the other agent's.
        let b = block_for(&old, &new, "now", &[ids[0], ids[1]], &[ids[0]]).unwrap();
        assert!(
            b.contains("\"Mine\"") && b.contains("1 change on 1 slide other agents"),
            "{b}"
        );
        let whose = format!(
            "tell the person in a line that you saw them. (Slide {} was changed by another agent's deck_edit, not by the person.) What you remember",
            ids[0]
        );
        assert!(b.contains(&whose), "{b}");
        // Another agent moved a slide: whichever slide the diff calls moved,
        // it is that agent's doing.
        let mut swapped = deck.clone();
        swapped.slides.swap(0, 1);
        for (i, s) in swapped.slides.iter_mut().enumerate() {
            s.n = i + 1;
        }
        let moved = Snapshot::of(&swapped, "m");
        assert!(block(&old, &moved, "now")
            .unwrap()
            .contains("moved from position"));
        let b = block_for(&old, &moved, "now", &[ORDER], &[ids[0], ids[1]]).unwrap();
        assert!(b.starts_with("Changed since your last look (now) by other agents working on this deck: 1 change on 1 slide other agents are working on (slide ") && b.contains(" (moved))"), "{b}");
        // Only other agents' slides changed: one line, nothing to pass on.
        let all = [ids[0], ids[1], ids[2], 300];
        let b = block_for(&old, &new, "9 s ago", &all, &[]).unwrap();
        assert_eq!(b.trim_end().lines().count(), 1, "{b}");
        assert!(
            b.starts_with("Changed since your last look (9 s ago) by other agents working on this deck: 4 changes on 4 slides other agents are working on (slide "),
            "{b}"
        );
        assert!(
            b.ends_with("Leave those slides to them; deck_read shows a slide as it is now.\n\n"),
            "{b}"
        );
        // Many slides: the first twelve are named, the rest counted.
        let mut many = deck.clone();
        let mut added = Vec::new();
        for k in 0..20u32 {
            let mut e = many.slides[0].clone();
            e.id = 400 + k;
            added.push(e.id);
            many.slides.push(e);
        }
        for (i, s) in many.slides.iter_mut().enumerate() {
            s.n = i + 1;
        }
        let b = block_for(&old, &Snapshot::of(&many, "c"), "now", &added, &[]).unwrap();
        assert!(
            b.contains("20 changes on 20 slides") && b.contains("411 (added) and 8 more)"),
            "{b}"
        );
    }

    /// The journal of writes says whose a slide is, only while its writes
    /// alone lead from the look to the file as it is; a session's own slides
    /// stay with its look.
    #[test]
    fn the_journal_of_writes_tells_other_agents_work_from_the_persons() {
        let j = note_write(
            &Value::Null,
            "d.pptx",
            Some("B"),
            &[257, 300],
            "s0",
            "s1",
            10,
        );
        let j = note_write(&j, "d.pptx", Some("A"), &[256], "s1", "s2", 11);
        let j = note_write(&j, "d.pptx", None, &[258], "s2", "s3", 12);
        let by = |j: &Value, who: Option<&str>, from: &str, to: &str| {
            written_by_others(j, "d.pptx", who, Some(from), Some(to))
        };
        assert_eq!(by(&j, Some("A"), "s0", "s3"), vec![257, 300, 258]);
        assert_eq!(by(&j, Some("A"), "s1", "s3"), vec![258]);
        assert_eq!(by(&j, Some("B"), "s0", "s3"), vec![256, 258]);
        assert!(by(&j, Some("A"), "s3", "s3").is_empty());
        // A break in the chain: the file now is one no journaled write made
        // (the person saved, a script wrote), or the look is of an unknown
        // file, or a sha256 is not known. Nothing can be said.
        assert!(by(&j, Some("A"), "s0", "s9").is_empty());
        assert!(by(&j, Some("A"), "sx", "s3").is_empty());
        assert!(written_by_others(&j, "d.pptx", Some("A"), None, Some("s3")).is_empty());
        assert!(written_by_others(&j, "other.pptx", Some("A"), Some("s0"), Some("s3")).is_empty());
        // The person saved between two writes of B: B's second write starts
        // from a file the journal does not know.
        let p = note_write(&j, "d.pptx", Some("B"), &[257], "person", "s5", 13);
        assert!(by(&p, Some("A"), "s0", "s5").is_empty());
        // A write of more slides than an entry names explains nothing.
        let wide: Vec<u32> = (300..330).collect();
        let w = note_write(&j, "d.pptx", Some("B"), &wide, "s3", "s4", 13);
        assert!(by(&w, Some("A"), "s0", "s4").is_empty());
        assert_eq!(by(&w, Some("B"), "s0", "s4"), vec![256, 258]);
        // Bounded: the oldest writes of a deck go, the deck written longest
        // ago, and the oldest writes of all when it is over its size.
        let mut j = j;
        for k in 0..(WRITERS_KEPT as u64 + 5) {
            j = note_write(
                &j,
                "d.pptx",
                Some("B"),
                &[400],
                &format!("t{k}"),
                &format!("t{}", k + 1),
                20 + k,
            );
        }
        assert_eq!(j["d.pptx"].as_array().unwrap().len(), WRITERS_KEPT);
        let n = WRITERS_KEPT as u64 + 5;
        assert_eq!(
            by(&j, Some("C"), &format!("t{}", n - 3), &format!("t{n}")),
            vec![400]
        );
        assert!(by(&j, Some("C"), "t0", &format!("t{n}")).is_empty());
        for k in 0..WRITERS_DECKS {
            j = note_write(
                &j,
                &format!("n{k}.pptx"),
                Some("B"),
                &[256],
                "a",
                "b",
                100 + k as u64,
            );
        }
        assert_eq!(j.as_object().unwrap().len(), WRITERS_DECKS);
        assert!(j.get("d.pptx").is_none());
        let sha = |c: char| c.to_string().repeat(64);
        let long = "s".repeat(200);
        let mut big = Value::Null;
        for k in 0..(WRITERS_DECKS * WRITERS_KEPT) as u64 {
            let ids: Vec<u32> = (256..272).collect();
            big = note_write(
                &big,
                &format!("deck-{}.pptx", k % WRITERS_DECKS as u64),
                Some(&long),
                &ids,
                &sha('a'),
                &sha('b'),
                k,
            );
        }
        assert!(
            big.to_string().len() <= WRITERS_BYTES,
            "{}",
            big.to_string().len()
        );
        assert!(!big.as_object().unwrap().is_empty());

        let mut m = Mem::default();
        let ago = |_| "now".to_string();
        let deck = corpus("triggers");
        let (first, second) = (deck.slides[0].id, deck.slides[1].id);
        let call = |m: &mut Mem, d: &pptx::Deck, stamp: &str, t: u64, file: char| {
            look(m, Some("A"), "d.pptx", "d-1", d, stamp, t, &ago, &|| {
                Some(sha(file))
            })
        };
        assert_eq!(call(&mut m, &deck, "s0", 1, '0'), "");
        // Nothing is claimed for a session with no look.
        claim(&mut m, Some("B"), "d.pptx", &[first]);
        assert!(seen(&m, Some("B"), "d.pptx").is_none());
        claim(&mut m, Some("A"), "d.pptx", &[first]);
        claim(&mut m, Some("A"), "d.pptx", &[first]);
        assert_eq!(seen(&m, Some("A"), "d.pptx").unwrap().mine, vec![first]);
        // The person changes the second slide (no write in the journal): in full.
        let mut d = deck.clone();
        d.slides[1].notes = "theirs".into();
        let b = call(&mut m, &d, "s1", 2, '1');
        assert!(
            b.contains(&format!("slide {second} speaker notes changed")),
            "{b}"
        );
        assert!(
            b.contains("tell the person in a line that you saw them"),
            "{b}"
        );
        // Another agent's deck_edit changes it, from the file A saw: one line for A.
        m.writers = note_write(
            &Value::Null,
            "d.pptx",
            Some("B"),
            &[second],
            &sha('1'),
            &sha('2'),
            3,
        );
        d.slides[1].notes = "theirs again".into();
        let b = call(&mut m, &d, "s2", 4, '2');
        assert!(b.starts_with("Changed since your last look (now) by other agents working on this deck: 1 change on 1 slide other agents are working on"), "{b}");
        // B writes it again, and then the person edits the same slide in
        // PowerPoint: the file is not the one B's write made, and A is told
        // everything in full, with what to tell the person.
        m.writers = note_write(
            &m.writers,
            "d.pptx",
            Some("B"),
            &[second],
            &sha('2'),
            &sha('3'),
            5,
        );
        d.slides[1].notes = "the person's".into();
        let b = call(&mut m, &d, "s3", 6, '4');
        assert!(
            b.contains(&format!("slide {second} speaker notes changed")),
            "{b}"
        );
        assert!(
            b.contains("by you or someone else") && b.contains("tell the person"),
            "{b}"
        );
        // The claim survived the looks; B changing A's own slide is told in
        // full, and as B's.
        assert_eq!(seen(&m, Some("A"), "d.pptx").unwrap().mine, vec![first]);
        m.writers = note_write(
            &m.writers,
            "d.pptx",
            Some("B"),
            &[first],
            &sha('4'),
            &sha('5'),
            7,
        );
        d.slides[0].shapes[0].paras[0].runs[0].text = "Edited".into();
        let b = call(&mut m, &d, "s4", 8, '5');
        assert!(
            b.contains("\"Edited\"") && b.contains("by you or someone else"),
            "{b}"
        );
        assert!(
            b.contains(&format!(
                "(Slide {first} was changed by another agent's deck_edit, not by the person.)"
            )),
            "{b}"
        );
    }

    #[test]
    fn each_session_has_its_own_last_look() {
        let mut m = Mem::default();
        let ago = |_| "1 min ago".to_string();
        let call = |m: &mut Mem, who: Option<&str>, n: usize, t: u64| {
            look(
                m,
                who,
                "d.pptx",
                "d-1",
                &edited(n),
                &format!("s{n}"),
                t,
                &ago,
                &|| None,
            )
        };
        assert_eq!(call(&mut m, Some("A"), 0, 1), "");
        assert_eq!(call(&mut m, Some("B"), 0, 2), "");
        // The file changes; A reads: A is told.
        assert!(call(&mut m, Some("A"), 1, 3).contains("\"Edit 0\" → \"Edit 1\""));
        // B hasn't looked since: B is told too, not robbed by A's read.
        assert!(call(&mut m, Some("B"), 1, 4).contains("\"Edit 0\" → \"Edit 1\""));
        // A again, nothing new.
        assert_eq!(call(&mut m, Some("A"), 1, 5), "");
        // No session: its own look, keyed by the path.
        assert_eq!(call(&mut m, None, 1, 6), "");
        assert!(m.looks.get("d.pptx").is_some());
        // Two snapshots per (session, deck) at most.
        for n in 2..6 {
            call(&mut m, Some("A"), n, 10 + n as u64);
        }
        let a_dir = format!("snapshots/d-1/{:016x}", hash("A"));
        assert_eq!(m.list(&a_dir).len(), SNAPSHOTS_KEPT);
    }

    #[test]
    fn the_map_is_bounded_and_unreferenced_snapshots_go() {
        let mut m = Mem::default();
        let ago = |_| "now".to_string();
        for i in 0..30u64 {
            let who = format!("S{i}");
            look(
                &mut m,
                Some(&who),
                "d.pptx",
                "d-1",
                &edited(0),
                "s0",
                i,
                &ago,
                &|| None,
            );
        }
        let looks = m.looks.as_object().unwrap();
        assert_eq!(looks.len(), LOOKS_KEPT);
        assert!(looks.get(&look_key(Some("S0"), "d.pptx")).is_none());
        let referenced: HashSet<String> = looks
            .values()
            .map(|v| v["file"].as_str().unwrap().to_string())
            .collect();
        assert!(
            m.files.keys().all(|f| referenced.contains(f)),
            "{:?}",
            m.files.keys()
        );
    }

    #[test]
    fn a_look_that_cant_be_kept_leaves_nothing_half_done() {
        let mut m = Mem::default();
        let ago = |_| "now".to_string();
        look(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &edited(0),
            "s0",
            1,
            &ago,
            &|| None,
        );
        let before = (m.files.clone(), m.looks.clone());
        m.refuse_looks = true;
        let t = look(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &edited(1),
            "s1",
            2,
            &ago,
            &|| None,
        );
        assert!(
            t.contains("\"Edit 0\" → \"Edit 1\"") && t.ends_with(NOT_RECORDED),
            "{t}"
        );
        assert_eq!((m.files.clone(), m.looks.clone()), before);
        // So the next answer reports the same changes again, from the old look.
        m.refuse_looks = false;
        let t = look(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &edited(1),
            "s1",
            3,
            &ago,
            &|| None,
        );
        assert!(t.contains("\"Edit 0\" → \"Edit 1\""), "{t}");
    }

    #[test]
    fn a_look_keeps_the_files_sha_and_asks_for_it_only_when_needed() {
        use std::cell::Cell;
        let mut m = Mem::default();
        let ago = |_| "now".to_string();
        let asked = Cell::new(0);
        let sha = "a".repeat(64);
        let give = || {
            asked.set(asked.get() + 1);
            Some(sha.clone())
        };
        // An old look, recorded before looks kept the sha.
        look(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &edited(0),
            "s0",
            1,
            &ago,
            &|| None,
        );
        assert_eq!(seen(&m, Some("A"), "d.pptx").unwrap().sha, None);
        // The same file again: the sha is added once, then not asked for.
        look(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &edited(0),
            "s0",
            2,
            &ago,
            &give,
        );
        look(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &edited(0),
            "s0",
            3,
            &ago,
            &give,
        );
        assert_eq!(asked.get(), 1);
        let s = seen(&m, Some("A"), "d.pptx").unwrap();
        assert_eq!(
            (s.sha.as_deref(), s.at, s.stamp.as_str()),
            (Some(sha.as_str()), 3, "s0")
        );
        // A new look asks; a value that is not a sha is not kept.
        look(
            &mut m,
            Some("A"),
            "d.pptx",
            "d-1",
            &edited(1),
            "s1",
            4,
            &ago,
            &|| Some("x".into()),
        );
        assert_eq!(seen(&m, Some("A"), "d.pptx").unwrap().sha, None);
        // Its snapshot gone: no look to edit from.
        m.files.clear();
        assert!(seen(&m, Some("A"), "d.pptx").is_none());
        assert!(seen(&m, Some("B"), "d.pptx").is_none());
    }
}
