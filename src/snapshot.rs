//! What a deck looked like when an agent last read it, and what changed
//! since: a snapshot per answer (slide order by id; per slide hidden,
//! notes, transition and timeline; per shape id, name, creation id, kind,
//! box and text), and the diff that starts the next answer when the file
//! changed. The plugin can't tell who changed it, so the report says what
//! changed since the last look and leaves the who to the agent. Pure.

use std::collections::{HashMap, HashSet};

use chimaera_plugin_api::serde_json::{json, Value};

use crate::pptx::{Deck, Rect, EMU_IN};
use crate::read::{excerpt, inches};
use crate::timing;

pub const SLIDES_MAX: usize = 400;
pub const BYTES_MAX: usize = 2 << 20;
pub const LINES_MAX: usize = 40;
const TEXT_MAX: usize = 60;
const TINY: i64 = (0.05 * EMU_IN) as i64;

#[derive(Debug, Clone, PartialEq)]
pub struct ShapeSnap {
    pub id: u32,
    pub name: String,
    pub cid: Option<String>,
    pub kind: String,
    pub rect: Option<[i64; 4]>,
    pub text_hash: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SlideSnap {
    pub id: u32,
    pub title: String,
    pub hidden: bool,
    pub notes: u64,
    pub transition: Option<String>,
    pub timeline: Vec<String>,
    pub shapes: Vec<ShapeSnap>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Snapshot {
    pub stamp: String,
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
        let slides = deck
            .slides
            .iter()
            .take(SLIDES_MAX)
            .map(|s| {
                let names = |id: u32| s.shape(id).map(|sh| sh.name.clone());
                SlideSnap {
                    id: s.id,
                    title: s.title().map(|t| excerpt(&t, TEXT_MAX)).unwrap_or_default(),
                    hidden: s.hidden,
                    notes: hash(&s.notes),
                    transition: s.timeline.transition.as_ref().map(timing::transition_text),
                    timeline: timing::render(&s.timeline, &names)
                        .into_iter()
                        .filter(|l| !l.starts_with("transition:"))
                        .collect(),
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
                            }
                        })
                        .collect(),
                }
            })
            .collect();
        Snapshot {
            stamp: stamp.to_string(),
            slides,
        }
    }

    fn json(&self, with_text: bool) -> Value {
        json!({
            "v": 1,
            "stamp": self.stamp,
            "slides": self.slides.iter().map(|s| json!({
                "id": s.id,
                "title": s.title,
                "hidden": s.hidden,
                "notes": s.notes.to_string(),
                "transition": s.transition,
                "timeline": s.timeline,
                "shapes": s.shapes.iter().map(|sh| json!([
                    sh.id, sh.name, sh.cid, sh.kind, sh.rect,
                    sh.text_hash.to_string(), if with_text { sh.text.as_str() } else { "" },
                ])).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    /// The snapshot as stored: ≤ 2 MiB (text excerpts go first), or None.
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        for with_text in [true, false] {
            let b = self.json(with_text).to_string().into_bytes();
            if b.len() <= BYTES_MAX {
                return Some(b);
            }
        }
        None
    }

    pub fn from_bytes(b: &[u8]) -> Option<Snapshot> {
        let v: Value = chimaera_plugin_api::serde_json::from_slice(b).ok()?;
        if v["v"] != 1 {
            return None;
        }
        let num = |v: &Value| v.as_str().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let slides = v["slides"]
            .as_array()?
            .iter()
            .map(|s| SlideSnap {
                id: s["id"].as_u64().unwrap_or(0) as u32,
                title: s["title"].as_str().unwrap_or("").to_string(),
                hidden: s["hidden"].as_bool().unwrap_or(false),
                notes: num(&s["notes"]),
                transition: s["transition"].as_str().map(str::to_string),
                timeline: s["timeline"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l.as_str().map(str::to_string))
                    .collect(),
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
                    })
                    .collect(),
            })
            .collect();
        Some(Snapshot {
            stamp: v["stamp"].as_str().unwrap_or("").to_string(),
            slides,
        })
    }
}

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\\\""))
}

fn slide_label(s: &SlideSnap) -> String {
    if s.title.is_empty() {
        format!("slide {}", s.id)
    } else {
        format!("slide {} {}", s.id, q(&s.title))
    }
}

/// The longest run of slides still in their old relative order: those
/// outside it moved.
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
    let mut out = HashSet::new();
    // The first of the longest runs: what moved is what came later.
    let best = len.iter().copied().max().unwrap_or(0);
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

/// Old shapes matched to new ones: by creation id, then (id, name) in order.
fn match_shapes(old: &[ShapeSnap], new: &[ShapeSnap]) -> Vec<(Option<usize>, Option<usize>)> {
    let mut used_old = vec![false; old.len()];
    let mut pair: Vec<Option<usize>> = vec![None; new.len()];
    for (j, n) in new.iter().enumerate() {
        if let Some(c) = &n.cid {
            if let Some(i) =
                (0..old.len()).find(|&i| !used_old[i] && old[i].cid.as_ref() == Some(c))
            {
                used_old[i] = true;
                pair[j] = Some(i);
            }
        }
    }
    for (j, n) in new.iter().enumerate() {
        if pair[j].is_some() {
            continue;
        }
        if let Some(i) =
            (0..old.len()).find(|&i| !used_old[i] && old[i].id == n.id && old[i].name == n.name)
        {
            used_old[i] = true;
            pair[j] = Some(i);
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

fn shape_changes(slide: &str, a: &ShapeSnap, b: &ShapeSnap, out: &mut Vec<String>) {
    let who = format!("{slide} #{} {}", b.id, q(&b.name));
    if a.name != b.name {
        out.push(format!(
            "{slide} #{} renamed {} → {}",
            b.id,
            q(&a.name),
            q(&b.name)
        ));
    }
    if a.text_hash != b.text_hash {
        out.push(format!("{who} text {} → {}", q(&a.text), q(&b.text)));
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
    if a.kind != b.kind {
        out.push(format!("{who} is now {} (was {})", b.kind, a.kind));
    }
}

/// Every change from `old` to `new`, one line each, in deck order.
pub fn changes(old: &Snapshot, new: &Snapshot) -> Vec<String> {
    let mut out = Vec::new();
    let old_at: HashMap<u32, usize> = old
        .slides
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id, i))
        .collect();
    let new_ids: HashSet<u32> = new.slides.iter().map(|s| s.id).collect();
    for (i, s) in old.slides.iter().enumerate() {
        if !new_ids.contains(&s.id) {
            out.push(format!(
                "{} removed (was at position {})",
                slide_label(s),
                i + 1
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
        let label = format!("slide {}", s.id);
        let Some(&i) = old_at.get(&s.id) else {
            out.push(format!("{} added at position {}", slide_label(s), j + 1));
            continue;
        };
        let o = &old.slides[i];
        if moved.contains(&j) {
            out.push(format!(
                "{} moved from position {} to {}",
                slide_label(s),
                i + 1,
                j + 1
            ));
        }
        if o.hidden != s.hidden {
            out.push(format!(
                "{label} {}",
                if s.hidden { "hidden" } else { "shown again" }
            ));
        }
        if o.notes != s.notes {
            out.push(format!("{label} speaker notes changed"));
        }
        if o.transition != s.transition {
            out.push(format!(
                "{label} {} → {}",
                o.transition.as_deref().unwrap_or("no transition"),
                s.transition.as_deref().unwrap_or("no transition")
            ));
        }
        for l in o.timeline.iter().filter(|l| !s.timeline.contains(l)) {
            out.push(format!("{label} timeline: − {l}"));
        }
        for l in s.timeline.iter().filter(|l| !o.timeline.contains(l)) {
            out.push(format!("{label} timeline: + {l}"));
        }
        for (a, b) in match_shapes(&o.shapes, &s.shapes) {
            match (a, b) {
                (Some(a), Some(b)) => shape_changes(&label, &o.shapes[a], &s.shapes[b], &mut out),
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
    }
    out
}

/// Most slide ids are new while the count is about the same: a script
/// rebuilt the deck instead of editing it.
pub fn regenerated(old: &Snapshot, new: &Snapshot) -> Option<(usize, usize)> {
    if old.slides.is_empty() || new.slides.is_empty() {
        return None;
    }
    let old_ids: HashSet<u32> = old.slides.iter().map(|s| s.id).collect();
    let fresh = new
        .slides
        .iter()
        .filter(|s| !old_ids.contains(&s.id))
        .count();
    let (a, b) = (old.slides.len() as i64, new.slides.len() as i64);
    let similar = (a - b).abs() <= (a / 5).max(2);
    (similar && fresh * 10 >= new.slides.len() * 6).then_some((fresh, new.slides.len()))
}

/// The block that starts an answer when the deck changed since the last
/// look (`ago`: "12 min ago"); None when nothing the snapshot sees changed.
pub fn block(old: &Snapshot, new: &Snapshot, ago: &str) -> Option<String> {
    if let Some((fresh, all)) = regenerated(old, new) {
        return Some(format!(
            "Changed outside since your last look ({ago}): the deck was regenerated rather than edited ({fresh} of {all} slides have new ids). Edits made in PowerPoint since then may have been lost: tell the person, and from now on change the deck in place (open it with python-pptx, change only what was asked, save) instead of rebuilding it.\n\n"
        ));
    }
    let all = changes(old, new);
    if all.is_empty() {
        return None;
    }
    let mut t = format!("Changed outside since your last look ({ago}):\n");
    for l in all.iter().take(LINES_MAX) {
        t.push_str(&format!("- {l}\n"));
    }
    if all.len() > LINES_MAX {
        t.push_str(&format!("- and {} more\n", all.len() - LINES_MAX));
    }
    t.push_str("Changes you didn't make yourself are the person's edits (in PowerPoint or elsewhere): keep them and build on them.\n\n");
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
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
        d.slides[0].hidden = true;
        // On slide 256: a text edit, a move, a deleted shape, a new effect.
        let s = &mut d.slides[0];
        s.shapes[0].paras[0].runs[0].text = "Warm days".into();
        if let Some(r) = s.shapes[1].rect.as_mut() {
            r.x += (1.2 * EMU_IN) as i64;
        }
        s.shapes.remove(3);
        s.notes = "new notes".into();
        s.timeline =
            timing::parse_text("1 click: fade-in #2 0.5s\n2 click: fade-in #4 1s").unwrap();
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
        assert!(
            has("slide 256 timeline: + 2 click: fade-in #4 \"C\" 1s"),
            "{all:#?}"
        );
        assert!(
            has("slide 256 timeline: − 2 click: fly-in from-left #5 \"D\" 2s"),
            "{all:#?}"
        );
        let b = block(&old, &new, "3 min ago").unwrap();
        assert!(
            b.starts_with("Changed outside since your last look (3 min ago):\n- "),
            "{b}"
        );
        assert!(b.contains("keep them and build on them"), "{b}");
    }

    #[test]
    fn shapes_match_by_creation_id_then_id_and_name() {
        let mut deck = corpus("morph");
        deck.slides.truncate(1);
        for (i, sh) in deck.slides[0].shapes.iter_mut().enumerate() {
            sh.creation_id = Some(format!("{{C{i}}}"));
        }
        let old = Snapshot::of(&deck, "a");
        // PowerPoint changed an id and the person renamed it: still the same shape.
        let sh = &mut deck.slides[0].shapes[0];
        sh.id = 77;
        sh.name = "Renamed".into();
        let all = changes(&old, &Snapshot::of(&deck, "b"));
        assert_eq!(
            all,
            ["slide 256 #77 renamed \"Box\" → \"Renamed\""],
            "{all:#?}"
        );
    }

    #[test]
    fn a_rebuilt_deck_is_called_regenerated_and_long_reports_are_cut() {
        let deck = corpus("transitions");
        let old = Snapshot::of(&deck, "a");
        let mut d = deck.clone();
        for (i, s) in d.slides.iter_mut().enumerate() {
            s.id = 1000 + i as u32;
        }
        let b = block(&old, &Snapshot::of(&d, "b"), "now").unwrap();
        assert!(b.contains("regenerated rather than edited (9 of 9"), "{b}");
        let mut d = deck.clone();
        for s in d.slides.iter_mut() {
            for sh in s.shapes.iter_mut() {
                if let Some(r) = sh.rect.as_mut() {
                    r.y += EMU_IN as i64;
                    r.w += EMU_IN as i64;
                }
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
    }
}
