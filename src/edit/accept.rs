//! The PowerPoint acceptance harness's Rust half (test-only): what the
//! plugin's own reader sees in a deck, as stable JSON (`accept_report`),
//! and whether a deck PowerPoint saved still holds what was written
//! (`accept_compare`). `tests/acceptance/README.md` has the whole loop.
//!
//! Both tests are ignored and driven by an environment variable naming a
//! folder, like `check_the_decks_a_file_names` in `src/lib.rs`:
//!
//! - `A3_REPORT=<dir>`: every `.pptx` in it gets `<name>.report.json`.
//! - `A3_COMPARE=<dir>`: every pair `<name>.pptx` (as written) and
//!   `<name>-saved.pptx` (as PowerPoint saved it) gets
//!   `<name>.compare.json`; the test fails unless every pair is the same.

use std::path::{Path, PathBuf};

use chimaera_plugin_api::serde_json::{json, to_string_pretty, Value};

use crate::pptx::{self, Deck};
use crate::snapshot::{self, Snapshot};
use crate::{timing, zip};

/// The deck a file holds, as the plugin reads it.
pub fn deck_of(path: &Path) -> Result<Deck, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let z = zip::Zip::open(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    pptx::read(&z, &bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// One slide's timeline as `deck_read` prints it (shape names included).
fn timeline_lines(s: &pptx::Slide) -> Vec<String> {
    let names = |id: u32| {
        s.shapes
            .iter()
            .find(|sh| sh.id == id)
            .map(|sh| sh.name.clone())
    };
    timing::render(&s.timeline, &names)
}

/// What the reader sees, as stable JSON: the snapshot's fields plus each
/// slide's layout and its timeline lines.
pub fn report(deck: &Deck) -> Value {
    let snap = Snapshot::of(deck, "");
    let slides: Vec<Value> = snap
        .slides
        .iter()
        .zip(&deck.slides)
        .map(|(s, d)| {
            json!({
                "id": s.id,
                "pos": s.pos,
                "hidden": s.hidden,
                "cid": s.cid,
                "layout": d.layout,
                "title": s.title,
                "notes_hash": s.notes.to_string(),
                "transition": s.transition,
                "timeline": timeline_lines(d),
                "effects": s.effects,
                "unread": d.unread,
                "shapes": s.shapes.iter().map(|sh| json!({
                    "id": sh.id,
                    "name": sh.name,
                    "cid": sh.cid,
                    "kind": sh.kind,
                    "box": sh.rect,
                    "text_hash": sh.text_hash.to_string(),
                    "text": sh.text,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "size": [deck.w, deck.h],
        "slides": slides,
        "more": deck.more,
    })
}

/// A difference PowerPoint makes on every plain save of a deck it saved
/// before, with the evidence in `tests/acceptance/normalizations.md`: it is
/// listed, never a failure. (name, does this line of the comparison match)
type Normalization = (&'static str, fn(&str) -> bool);

/// In run 1 PowerPoint 16.115.2 saved the corpus Morph
/// deck again with no difference the reader sees (what it does rewrite,
/// dates and namespace placement, is below the reader). A rule joins only
/// with evidence in `tests/acceptance/normalizations.md`.
const NORMALIZATIONS: &[Normalization] = &[("slide-number-field", slide_number_field)];

/// A slide-number field's cached text: a deck python-pptx wrote carries the
/// placeholder's `‹#›`, and PowerPoint writes the slide's number there on
/// its first save (`text "‹#›" → "10"`).
fn slide_number_field(line: &str) -> bool {
    line.split_once("text \"‹#›\" → \"")
        .and_then(|(_, rest)| rest.strip_suffix('"'))
        .is_some_and(|n| !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
}

pub struct Compared {
    pub deck: String,
    /// `snapshot::changes`, in words.
    pub differences: Vec<String>,
    /// Exact checks the words don't cover (no 0.05 in tolerance, creation
    /// ids, layouts, timeline lines, shape order).
    pub strict: Vec<String>,
    /// Lines a known normalization explains: listed, not failing.
    pub normalized: Vec<String>,
    pub ids_same: bool,
    pub timelines_same: bool,
}

impl Compared {
    pub fn same(&self) -> bool {
        self.differences.is_empty() && self.strict.is_empty()
    }

    pub fn json(&self) -> Value {
        json!({
            "deck": self.deck,
            "same": self.same(),
            "differences": self.differences,
            "strict": self.strict,
            "normalized": self.normalized,
            "timelines_same": self.timelines_same,
            "ids_same": self.ids_same,
        })
    }
}

fn lines_diff(label: &str, a: &[String], b: &[String], out: &mut Vec<String>) {
    let n = a.len().max(b.len());
    for i in 0..n {
        let (x, y) = (a.get(i), b.get(i));
        if x != y {
            out.push(format!(
                "{label} line {}: {} → {}",
                i + 1,
                x.map_or("(none)".into(), |s| timing::label(s)),
                y.map_or("(none)".into(), |s| timing::label(s))
            ));
        }
    }
}

/// `written` (as the plugin wrote it) against `saved` (as PowerPoint saved
/// it): slide ids and order, shape ids, names and order, creation ids where
/// both have one, text, boxes, transitions and timelines, and what the
/// snapshot guards (rotation, table text, pictures, run formatting, whole
/// notes).
pub fn compare(deck: &str, written: &Deck, saved: &Deck) -> Compared {
    let (a, b) = (Snapshot::of(written, ""), Snapshot::of(saved, ""));
    let differences = snapshot::changes(&a, &b);
    let mut strict = Vec::new();
    let ids = |s: &Snapshot| s.slides.iter().map(|s| s.id).collect::<Vec<_>>();
    let mut ids_same = ids(&a) == ids(&b);
    if !ids_same {
        strict.push(format!("slide order {:?} → {:?}", ids(&a), ids(&b)));
    }
    let mut timelines_same = true;
    for (sa, da) in a.slides.iter().zip(&written.slides) {
        let Some((sb, db)) = b
            .slides
            .iter()
            .zip(&saved.slides)
            .find(|(s, _)| s.id == sa.id)
        else {
            continue;
        };
        let label = format!("slide {}", sa.id);
        if let (Some(x), Some(y)) = (&sa.cid, &sb.cid) {
            if x != y {
                strict.push(format!("{label} creation id {x} → {y}"));
            }
        }
        if da.layout != db.layout {
            strict.push(format!("{label} layout {} → {}", da.layout, db.layout));
        }
        if sa.transition != sb.transition || sa.effects != sb.effects {
            timelines_same = false;
        }
        let (ta, tb) = (timeline_lines(da), timeline_lines(db));
        if ta != tb {
            timelines_same = false;
            lines_diff(&format!("{label} timeline"), &ta, &tb, &mut strict);
        }
        let sids = |s: &snapshot::SlideSnap| s.shapes.iter().map(|x| x.id).collect::<Vec<_>>();
        if sids(sa) != sids(sb) {
            ids_same = false;
            strict.push(format!("{label} shape ids {:?} → {:?}", sids(sa), sids(sb)));
        }
        for x in &sa.shapes {
            let Some(y) = sb.shapes.iter().find(|y| y.id == x.id) else {
                continue;
            };
            let who = format!("{label} #{} {}", x.id, timing::label(&x.name));
            if x.name != y.name {
                strict.push(format!("{who} name → {}", timing::label(&y.name)));
            }
            if let (Some(p), Some(q)) = (&x.cid, &y.cid) {
                if p != q {
                    strict.push(format!("{who} creation id {p} → {q}"));
                }
            }
            if x.rect != y.rect {
                strict.push(format!("{who} box {:?} → {:?} (EMU)", x.rect, y.rect));
            }
            if x.text_hash != y.text_hash {
                strict.push(format!(
                    "{who} text {} → {}",
                    timing::label(&x.text),
                    timing::label(&y.text)
                ));
            }
            if x.kind != y.kind {
                strict.push(format!("{who} kind {} → {}", x.kind, y.kind));
            }
            // The snapshot's guarded run formatting (rotation, table text
            // and pictures are in `differences`): a plain save keeps it.
            if snapshot::ShapeSnap::format_changed(x, y) {
                strict.push(format!("{who} run formatting changed"));
            }
            // Its links, where they are and where they go.
            if snapshot::ShapeSnap::text_links_changed(x, y)
                || snapshot::ShapeSnap::link_changed(x, y)
            {
                strict.push(format!("{who} links changed"));
            }
        }
    }
    let mut normalized = Vec::new();
    let mut keep = |lines: Vec<String>| -> Vec<String> {
        lines
            .into_iter()
            .filter(|l| match NORMALIZATIONS.iter().find(|(_, m)| m(l)) {
                Some((name, _)) => {
                    normalized.push(format!("{l} [{name}]"));
                    false
                }
                None => true,
            })
            .collect()
    };
    let differences = keep(differences);
    let strict = keep(strict);
    Compared {
        deck: deck.to_string(),
        differences,
        strict,
        normalized,
        ids_same,
        timelines_same,
    }
}

fn pptx_in(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "pptx")
                && !p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("~$"))
        })
        .collect();
    all.sort();
    all
}

fn write_json(path: &Path, v: &Value) {
    let mut s = to_string_pretty(v).unwrap();
    s.push('\n');
    std::fs::write(path, s).unwrap();
}

#[test]
#[ignore = "set A3_REPORT to a folder of decks"]
fn accept_report() {
    let Ok(dir) = std::env::var("A3_REPORT") else {
        return;
    };
    for p in pptx_in(Path::new(&dir)) {
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        let v = match deck_of(&p) {
            Ok(d) => report(&d),
            Err(e) => json!({"error": e}),
        };
        let out = p.with_file_name(format!("{stem}.report.json"));
        write_json(&out, &v);
        println!("{}", out.display());
    }
}

#[test]
#[ignore = "set A3_COMPARE to a folder of <name>.pptx + <name>-saved.pptx pairs"]
fn accept_compare() {
    let Ok(dir) = std::env::var("A3_COMPARE") else {
        return;
    };
    let mut failed = Vec::new();
    let mut pairs = 0;
    for p in pptx_in(Path::new(&dir)) {
        let stem = p.file_stem().unwrap().to_string_lossy().to_string();
        if stem.ends_with("-saved") {
            continue;
        }
        let saved = p.with_file_name(format!("{stem}-saved.pptx"));
        if !saved.exists() {
            println!("{stem}: no {stem}-saved.pptx (not saved by PowerPoint), skipped");
            continue;
        }
        pairs += 1;
        let out = p.with_file_name(format!("{stem}.compare.json"));
        let c = match (deck_of(&p), deck_of(&saved)) {
            (Ok(a), Ok(b)) => compare(&stem, &a, &b),
            (a, b) => {
                let why: Vec<String> = [a.err(), b.err()].into_iter().flatten().collect();
                Compared {
                    deck: stem.clone(),
                    differences: vec![],
                    strict: why.iter().map(|e| format!("unreadable: {e}")).collect(),
                    normalized: vec![],
                    ids_same: false,
                    timelines_same: false,
                }
            }
        };
        write_json(&out, &c.json());
        if c.same() {
            println!("{stem}: same ({} normalized)", c.normalized.len());
        } else {
            println!("{stem}: DIFFERENT");
            failed.push(stem.clone());
        }
        for l in c.differences.iter().chain(&c.strict) {
            println!("  - {l}");
        }
        for l in &c.normalized {
            println!("  ~ {l}");
        }
    }
    println!("{pairs} pairs, {} different", failed.len());
    assert!(
        failed.is_empty(),
        "not the same after PowerPoint saved: {failed:?}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::testkit::corpus;

    fn read(bytes: Vec<u8>) -> Deck {
        let bytes = &bytes;
        let z = zip::Zip::open(bytes).unwrap();
        pptx::read(&z, bytes).unwrap()
    }

    #[test]
    fn a_deck_compares_the_same_with_itself() {
        for name in ["paragraphs", "morph", "objects"] {
            let d = read(corpus(name));
            let c = compare(name, &d, &d);
            assert!(c.same() && c.ids_same && c.timelines_same, "{name}");
            let r = report(&d);
            assert_eq!(
                r["slides"].as_array().unwrap().len(),
                d.slides.len(),
                "{name}"
            );
        }
    }

    /// What PowerPoint did on saving `add_slide`'s "Picture" slide
    /// (a3l-picture-placeholder, 2026-11-29): the empty picture
    /// placeholder kept as written (no text body), the empty text
    /// placeholder's `<a:p/>` written `<a:p><a:endParaRPr/></a:p>`. The
    /// reader sees one empty paragraph either way and an end mark with no
    /// properties is no formatting, so the comparison is the same with no
    /// normalization: by design, not by accident.
    #[test]
    fn an_end_mark_powerpoint_adds_to_an_empty_paragraph_is_no_difference() {
        use crate::edit::testkit::{pkg_of, written};
        use chimaera_plugin_api::serde_json::json;
        let theme = std::fs::read(format!(
            "{}/themes/out/academic-sample.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let mut pkg = pkg_of(&theme);
        {
            let mut cx = crate::edit::Cx::new(&mut pkg, &crate::edit::NoFiles, 7);
            let ops = json!([{"op": "add_slide", "layout": "Picture", "title": "An empty picture placeholder"}]);
            crate::edit::apply(&mut cx, ops.as_array().unwrap(), None).unwrap();
        }
        let ours = written(&theme, &pkg, &|_| Vec::new());
        let part = crate::edit::slide_list(&pkg)
            .unwrap()
            .last()
            .unwrap()
            .part
            .clone();
        let x = pkg.text(&part).unwrap().to_string();
        assert!(x.contains("<p:ph type=\"pic\" idx=\"1\" hasCustomPrompt=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>"), "{x}");
        assert_eq!(x.matches("<a:p/>").count(), 1, "{x}");
        let mut saved = pkg_of(&ours);
        saved
            .set(
                &part,
                x.replace("<a:p/>", "<a:p><a:endParaRPr/></a:p>")
                    .into_bytes(),
            )
            .unwrap();
        let theirs = written(&ours, &saved, &|_| Vec::new());
        let c = compare("picture", &read(ours), &read(theirs));
        assert!(c.same() && c.normalized.is_empty(), "{:#?}", c.json());
    }

    #[test]
    fn a_repaired_id_and_a_nudge_are_differences() {
        // PowerPoint repaired a script's duplicated shape id.
        let raw = read(corpus("agent-written-raw"));
        let saved = read(corpus("agent-written"));
        let c = compare("agent-written", &raw, &saved);
        assert!(!c.same() && !c.ids_same, "{:#?}", c.json());
        // A box moved by one EMU is below the words' tolerance, not below
        // the strict check's.
        let a = read(corpus("objects"));
        let mut b = a.clone();
        let sh = b.slides[0]
            .shapes
            .iter_mut()
            .find(|s| s.rect.is_some())
            .unwrap();
        sh.rect.as_mut().unwrap().x += 1;
        let c = compare("objects", &a, &b);
        assert!(c.differences.is_empty(), "{:#?}", c.json());
        assert_eq!(c.strict.len(), 1, "{:#?}", c.json());
        assert!(!c.same());
    }
}
