//! Decks of a real long talk's size profile (`largedeck`, made at test
//! time), through the tools' own code over a host that serves them as the
//! real one does: each call's peak heap held to a ceiling, the refusals in
//! words, the deck read by range with no copy and never as a mix of two
//! versions.
//!
//! A ceiling is a native peak over what the thread held when the call
//! began (`memtest`), 10 to 15 % over what the call takes now: a change that
//! makes a call hold more fails here. It is not the component's size: the
//! WebAssembly instance has 64 MiB in all, of which its data and stack take
//! about 5 MiB, and its allocator rounds and fragments. Most ceilings here
//! are under 28 MiB, under half of what the instance has; the largest are
//! for a 2 MiB drawing placed as shapes and for a deck at the look's bound
//! edited after someone else wrote.

use chimaera_plugin_api::serde_json::{json, Value};

use crate::edit_tool;
use crate::largedeck::{self, DiskHost, Kind, DRAWN};
use crate::memtest::{host_side, mib, peak};
use crate::{edit, pass};

const PATH: &str = "talk.pptx";
/// The largest slide (1 MiB of XML) and a small one.
const BIG: u32 = 288;
const SMALL: u32 = 260;

fn host(bytes: &[u8]) -> DiskHost {
    let h = DiskHost::new();
    h.put(PATH, host_side(|| bytes.to_vec()));
    h.file("drawing.svg", &largedeck::svg(457, 64, 7));
    h.file("drawing.png", &largedeck::png(800, 600));
    h.file("photo.png", &largedeck::png(400, 300));
    h.file("huge.svg", &largedeck::svg(2400, 8, 5));
    h.file("plot.svg", &largedeck::line_plot(12, 9_600, 3));
    h.file("plot.png", &largedeck::png(800, 600));
    let flat = String::from_utf8(largedeck::line_plot(12, 9_600, 3))
        .unwrap()
        .replace(r#" clip-path="url(#p1)""#, "");
    h.file("flat.svg", flat.as_bytes());
    h.file("huge.png", &largedeck::png(800, 600));
    h
}

fn read(h: &DiskHost, args: Value) -> Result<String, String> {
    pass::deck_read(h, PATH, &args)
}

fn edit(h: &DiskHost, args: Value) -> String {
    edit_tool::deck_edit(h, &args, &edit::apply)
        .text()
        .to_string()
}

/// `f`'s answer, held to `ceiling` MiB.
fn under<R>(what: &str, ceiling: f64, f: impl FnOnce() -> R) -> R {
    let (r, p) = peak(f);
    // SHOW_PEAKS=1 cargo test large_tests -- --nocapture: what each takes.
    if std::env::var_os("SHOW_PEAKS").is_some() {
        println!("PEAK {what}: {} (ceiling {ceiling} MiB)", mib(p));
    }
    let max = (ceiling * f64::from(1u32 << 20)) as usize;
    assert!(
        p <= max,
        "{what}: {} at its peak, over its ceiling of {ceiling} MiB",
        mib(p)
    );
    r
}

/// check_deck's pass, as the tool makes it.
fn check(h: &DiskHost) -> usize {
    let (p, _) = pass::by_range(h, PATH, &mut |parts, stamp| {
        let ids = pass::ids(parts)?;
        let want = pass::Want {
            snapshot: pass::needs_look(h, PATH, stamp),
            checks: true,
            ..pass::Want::default()
        };
        pass::pass(parts, &want, ids.len())
    })
    .unwrap();
    crate::checks::sorted(p.findings()).len()
}

/// The drawn kind (few freeforms of long paths): every tool works, each
/// call under its ceiling; an edit of a small slide holds about what a
/// small deck's does, one of the 1 MiB slide that slide's parse.
#[test]
fn every_tool_works_on_a_large_drawn_deck_within_its_ceiling() {
    let h = host(largedeck::deck(DRAWN));
    let t = under("deck_read", 5.0, || read(&h, json!({"path": PATH}))).unwrap();
    assert!(t.starts_with("talk.pptx: 62 slides"), "{t}");
    let t = under("deck_read slides=32", 5.0, || {
        read(&h, json!({"path": PATH, "slides": "32"}))
    })
    .unwrap();
    assert!(t.contains("S32 drawing 25"), "{t}");
    under("check_deck", 5.0, || check(&h));
    let shape = |s: u32, n: u32| format!("{s}/{n}");
    let calls: Vec<(&str, f64, Value, &str)> = vec![
        (
            "rename, dry run, the 1 MiB slide",
            16.0,
            json!({"path": PATH, "dry_run": true, "ops": [{"op": "rename", "shape": shape(BIG, 4), "to": "Renamed"}]}),
            "Would change (dry run, nothing written)",
        ),
        (
            "rename, the 1 MiB slide",
            16.0,
            json!({"path": PATH, "ops": [{"op": "rename", "shape": shape(BIG, 4), "to": "Renamed"}]}),
            "talk.pptx: 1 change written.",
        ),
        (
            "z_order, dry run, the 1 MiB slide",
            16.0,
            json!({"path": PATH, "dry_run": true, "ops": [{"op": "z_order", "shape": shape(BIG, 5), "to": "front"}]}),
            "Would change (dry run, nothing written)",
        ),
        (
            "two delete_shape, the 1 MiB slide",
            18.0,
            json!({"path": PATH, "ops": [{"op": "delete_shape", "shape": shape(BIG, 6)}, {"op": "delete_shape", "shape": shape(BIG, 7)}]}),
            "talk.pptx: 2 changes written.",
        ),
        (
            "rename, a small slide",
            5.0,
            json!({"path": PATH, "ops": [{"op": "rename", "shape": shape(SMALL, 4), "to": "Renamed"}]}),
            "talk.pptx: 1 change written.",
        ),
        (
            "set_text, a small slide",
            5.0,
            json!({"path": PATH, "ops": [{"op": "set_text", "shape": shape(SMALL, 2), "text": "A new title"}]}),
            "talk.pptx: 1 change written.",
        ),
        (
            "set_text, the 1 MiB slide",
            15.0,
            json!({"path": PATH, "ops": [{"op": "set_text", "shape": shape(BIG, 2), "text": "A new title"}]}),
            "talk.pptx: 1 change written.",
        ),
        (
            "add_slide",
            5.0,
            json!({"path": PATH, "ops": [{"op": "add_slide", "layout": "Title and Content", "title": "Added"}]}),
            "talk.pptx: 1 change written.",
        ),
        (
            "add_picture of a PNG, a small slide",
            5.0,
            json!({"path": PATH, "ops": [{"op": "add_picture", "slide": SMALL, "file": "photo.png", "box": {"x": 1, "y": 1, "w": 4, "h": 3}}]}),
            "talk.pptx: 1 change written.",
        ),
        (
            "add_picture of a 457 KB SVG as shapes, dry run, the 1 MiB slide",
            22.0,
            json!({"path": PATH, "dry_run": true, "ops": [{"op": "add_picture", "slide": BIG, "file": "drawing.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 8, "h": 6}}]}),
            "Would change (dry run, nothing written)",
        ),
        (
            "add_picture of a 457 KB SVG as shapes, the 1 MiB slide",
            22.0,
            json!({"path": PATH, "ops": [{"op": "add_picture", "slide": BIG, "file": "drawing.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 8, "h": 6}}]}),
            "talk.pptx: 1 change written.",
        ),
    ];
    let mut last = String::new();
    for (what, ceiling, args, starts) in calls {
        // A look first, as an agent would take one.
        read(&h, json!({"path": PATH})).unwrap();
        let t = under(what, ceiling, || edit(&h, args));
        assert!(t.starts_with(starts), "{what}: {t}");
        last = t;
    }
    // And undo of the last edit, named as its answer's Undo line names it,
    // within a small deck's memory.
    let line = last
        .lines()
        .find(|l| l.starts_with("Undo: deck_edit "))
        .unwrap_or_else(|| panic!("{last}"));
    let named: Value = chimaera_plugin_api::serde_json::from_str(
        line.trim_start_matches("Undo: deck_edit ")
            .split(", while")
            .next()
            .unwrap(),
    )
    .unwrap();
    let t = under("undo", 5.0, || edit(&h, named));
    assert!(t.starts_with("Undone"), "{t}");
    // An SVG over the cap asked for as shapes is refused in words.
    read(&h, json!({"path": PATH})).unwrap();
    let t = under("add_picture of a 2.3 MiB SVG as shapes", 8.0, || {
        edit(
            &h,
            json!({"path": PATH, "ops": [{"op": "add_picture", "slide": SMALL, "file": "huge.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 8, "h": 6}}]}),
        )
    });
    assert!(
        t.starts_with("Nothing was written.")
            && t.contains("huge.svg")
            && t.contains("is 2.3 MiB, more than the 2.0 MiB an SVG placed as shapes may be: place it as a picture (leave out `as`), or simplify the SVG"),
        "{t}"
    );
    // A 2 MiB line plot (as matplotlib writes one: few long paths) on the
    // 1 MiB slide: its conversion fits, kept a picture for its clip.
    read(&h, json!({"path": PATH})).unwrap();
    let t = under(
        "add_picture of a 1.9 MiB line plot as shapes, the 1 MiB slide",
        34.0,
        || {
            edit(
                &h,
                json!({"path": PATH, "dry_run": true, "ops": [{"op": "add_picture", "slide": BIG, "file": "plot.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 8, "h": 6}}]}),
            )
        },
    );
    assert!(
        t.starts_with("Would change (dry run, nothing written)"),
        "{t}"
    );
    // Without its clip it would be shapes, and the slide's XML would be
    // over what a slide is read at: refused in words.
    let t = under("the same plot unclipped", 34.0, || {
        edit(
            &h,
            json!({"path": PATH, "dry_run": true, "ops": [{"op": "add_picture", "slide": BIG, "file": "flat.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 8, "h": 6}}]}),
        )
    });
    assert!(
        t.starts_with("Nothing was written.")
            && t.contains("more than the 4.0 MiB a slide is read at: place it as a picture (leave out `as`), simplify the SVG, or put it on a slide of its own"),
        "{t}"
    );
}

/// The text-box kind (some 22,800 shapes): reads and checks work within
/// their ceilings; a look at it can't be kept (its record would be over
/// 2 MiB, as in 0.3.0), and deck_read and deck_edit say so in words.
#[test]
fn a_deck_of_many_shapes_is_read_and_checked_and_edits_are_refused_in_words() {
    let h = host(largedeck::deck(Kind::Boxes));
    let t = under("deck_read", 25.0, || read(&h, json!({"path": PATH}))).unwrap();
    // The answer's first line, then the note, once.
    let mut lines = t.lines();
    assert!(
        lines.next().unwrap().starts_with("talk.pptx: 62 slides"),
        "{t}"
    );
    assert!(
        lines
            .next()
            .unwrap()
            .starts_with("(deck_edit can't change this deck: it has 22,808 shapes: about 1."),
        "{t}"
    );
    assert!(t.contains(" times what deck_edit can keep track of. Reading, checking and rendering work. To change it: split it into smaller decks, or ask the person to make the change in PowerPoint.)"), "{t}");
    assert_eq!(t.matches("deck_edit can't change").count(), 1, "{t}");
    let t = under("deck_read slides=32", 25.0, || {
        read(&h, json!({"path": PATH, "slides": "32"}))
    })
    .unwrap();
    assert!(t.contains("slide 288 · position 32"), "{t}");
    let n = under("check_deck", 27.0, || check(&h));
    assert!(n > 20_000, "{n}");
    let t = under("deck_edit", 1.0, || {
        edit(
            &h,
            json!({"path": PATH, "ops": [{"op": "rename", "shape": "260/4", "to": "R"}]}),
        )
    });
    assert!(
        t.starts_with("Nothing was written: deck_edit can't change talk.pptx: it has 22,808 shapes: about 1.")
            && t.ends_with("To change it: split it into smaller decks, or ask the person to make the change in PowerPoint."),
        "{t}"
    );
}

/// The text-box kind with as many shapes as a look can keep (some 9,200):
/// edits work, each within its ceiling, the guard included.
#[test]
fn a_deck_of_as_many_shapes_as_a_look_keeps_is_edited_within_its_ceiling() {
    let mut p = largedeck::Profile::real(Kind::Boxes);
    p.slide_kib = 40;
    let bytes = host_side(|| largedeck::make(&p, 3));
    let h = host(&bytes);
    let t = under("deck_read", 24.0, || read(&h, json!({"path": PATH}))).unwrap();
    assert!(t.starts_with("talk.pptx: 62 slides"), "{t}");
    for (what, args) in [
        (
            "rename, dry run, the 1 MiB slide",
            json!({"path": PATH, "dry_run": true, "ops": [{"op": "rename", "shape": "288/4", "to": "R"}]}),
        ),
        (
            "rename, a small slide",
            json!({"path": PATH, "ops": [{"op": "rename", "shape": "260/4", "to": "R"}]}),
        ),
        (
            "z_order, the 1 MiB slide",
            json!({"path": PATH, "ops": [{"op": "z_order", "shape": "288/5", "to": "front"}]}),
        ),
    ] {
        read(&h, json!({"path": PATH})).unwrap();
        let t = under(what, 27.0, || edit(&h, args));
        assert!(t.contains("talk.pptx"), "{what}: {t}");
        assert!(!t.starts_with("Nothing was written"), "{what}: {t}");
    }
}

/// The text-box kind just under the look's bound (one slide of 1 MiB).
fn at_the_bound() -> Vec<u8> {
    let mut p = largedeck::Profile::real(Kind::Boxes);
    p.slide_kib = 56;
    let bytes = host_side(|| largedeck::make(&p, 3));
    let w = host_side(|| crate::snapshot::weight_of(&bytes));
    let share = w as f64 / crate::snapshot::BYTES_MAX as f64;
    assert!((0.9..=1.0).contains(&share), "{share}");
    bytes
}

/// A deck at the look's bound: read, edited, and edited after someone else
/// wrote, which holds the look read back beside the deck before and after.
#[test]
fn a_deck_at_the_bound_is_edited_after_someone_else_wrote_within_its_ceiling() {
    let bytes = at_the_bound();
    let h = host(&bytes);
    let t = under("deck_read", 25.0, || read(&h, json!({"path": PATH}))).unwrap();
    assert!(
        t.starts_with("talk.pptx: 62 slides") && !t.contains("can't change"),
        "{t}"
    );
    let t = under("an edit, the file as last seen", 29.0, || {
        edit(
            &h,
            json!({"path": PATH, "ops": [{"op": "rename", "shape": "260/4", "to": "R"}]}),
        )
    });
    assert!(t.starts_with("talk.pptx: 1 change written"), "{t}");
    // Someone else writes: the same bytes put back are a new version.
    h.put(PATH, host_side(|| h.bytes(PATH)));
    let t = under("an edit after someone else wrote", 36.0, || {
        edit(
            &h,
            json!({"path": PATH, "ops": [{"op": "rename", "shape": "261/4", "to": "R"}]}),
        )
    });
    assert!(t.contains("talk.pptx: 1 change written"), "{t}");
}

/// The same deck open in PowerPoint with three edits queued: when it closes,
/// the next call applies them one after another, each with its base read
/// back, the deck before and after, and the later entries' bases taken
/// through what it wrote. Held to the ceiling of an edit after someone else
/// wrote: the replay holds no more whole snapshots than that.
#[test]
fn queued_edits_of_a_deck_at_the_bound_are_applied_within_the_ceiling() {
    let bytes = at_the_bound();
    let h = host(&bytes);
    read(&h, json!({"path": PATH})).unwrap();
    h.hold.set(true);
    for (n, shape) in ["260/4", "261/4", "262/4"].iter().enumerate() {
        let t = under("an edit queued behind PowerPoint", 36.0, || {
            edit(
                &h,
                json!({"path": PATH, "ops": [{"op": "rename", "shape": shape, "to": format!("Q{n}")}]}),
            )
        });
        assert!(
            t.contains("PowerPoint has talk.pptx open") && !t.contains("nothing was written"),
            "{t}"
        );
    }
    // The person saves and closes: a new version, nothing of it changed.
    h.put(PATH, host_side(|| h.bytes(PATH)));
    h.hold.set(false);
    // What every tool call starts with: the queue is applied.
    under("the call that applies the queue", 36.0, || {
        edit_tool::settle(&h, &edit::apply, Some(PATH))
    });
    let t = read(&h, json!({"path": PATH, "slides": "4-6"})).unwrap();
    for n in 0..3 {
        assert!(t.contains(&format!("\"Q{n}\"")), "Q{n}: {t}");
    }
}

/// A deck that grew past the bound since the agent read it is not
/// snapshotted whole for the edit: refused in words, within the ceiling.
#[test]
fn a_deck_that_grew_past_the_bound_since_the_look_is_refused_in_words() {
    let small = at_the_bound();
    let h = host(&small);
    read(&h, json!({"path": PATH})).unwrap();
    let mut p = largedeck::Profile::real(Kind::Boxes);
    p.slide_kib = 110;
    h.put(PATH, host_side(|| largedeck::make(&p, 3)));
    let t = under("an edit of the grown deck", 34.0, || {
        edit(
            &h,
            json!({"path": PATH, "ops": [{"op": "rename", "shape": "260/4", "to": "R"}]}),
        )
    });
    assert!(
        t.contains("Nothing was written: deck_edit can't change talk.pptx as it is now: it has more shapes and text than deck_edit can keep track of (it grew since you read it)."),
        "{t}"
    );
}

/// A deck over 8 MiB (one host read) is read by range: no job, no copy in
/// the output folder, a window at a time.
#[test]
fn a_deck_over_one_read_is_read_by_range_without_a_copy() {
    let bytes = largedeck::deck(DRAWN);
    assert!(bytes.len() > 8 << 20);
    let h = host(bytes);
    h.reset_calls();
    let t = read(&h, json!({"path": PATH})).unwrap();
    assert!(t.starts_with("talk.pptx: 62 slides"), "{t}");
    let reads = h.calls_of("read_at");
    // One read a part read (its header and its bytes at once), the
    // directory's two; the pictures are never read.
    assert!((100..400).contains(&reads), "{reads} ranged reads");
    assert!(h.received.get() < 6 << 20, "{} received", h.received.get());
    assert_eq!(h.calls_of("package_read"), 1, "the look's sha256 only");
    assert!(host_side(|| h
        .output
        .borrow()
        .keys()
        .all(|k| !k.ends_with(".pptx"))));
}

/// A file saved again between two ranged reads is never read as a mix of
/// the two: the read starts over on the new version.
#[test]
fn a_file_that_changes_between_ranged_reads_is_read_again_not_mixed() {
    let small = crate::edit::testkit::corpus("transitions");
    let h = DiskHost::new();
    h.put(PATH, host_side(|| small.clone()));
    // The same deck with one slide's title changed, of the same size
    // where it matters: only the CRCs tell the versions apart.
    let other = host_side(|| {
        let z = crate::zip::Zip::open(&small).unwrap();
        let mut w = crate::zip::Writer::new();
        for e in &z.entries {
            let mut b = z.read(&small, &e.name).unwrap();
            if e.name == "ppt/slides/slide2.xml" {
                let t = String::from_utf8(b).unwrap();
                let i = t.find("<a:t>").unwrap() + 5;
                let mut t = t.into_bytes();
                t[i] = if t[i] == b'Z' { b'Y' } else { b'Z' };
                b = t;
            }
            w.stored(&e.name, &b).unwrap();
        }
        w.finish()
    });
    // A stored copy of the first version too, so offsets line up.
    let first = host_side(|| {
        let z = crate::zip::Zip::open(&small).unwrap();
        let mut w = crate::zip::Writer::new();
        for e in &z.entries {
            w.stored(&e.name, &z.read(&small, &e.name).unwrap())
                .unwrap();
        }
        w.finish()
    });
    assert_eq!(first.len(), other.len());
    h.put(PATH, host_side(|| first.clone()));
    let calls = std::cell::Cell::new(0);
    let swapped = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = swapped.clone();
    let other2 = other.clone();
    *h.on_read_at.borrow_mut() = Some(Box::new(move |h: &DiskHost, _| {
        // After the directory, the file is saved again under the reader.
        if !flag.get() {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                flag.set(true);
                // Same size, same mtime: only the parts' CRCs tell.
                host_side(|| {
                    let mut f = h.files.borrow_mut();
                    let e = f.get_mut(PATH).unwrap();
                    e.0 = other2.clone();
                });
            }
        }
    }));
    let t = read(&h, json!({"path": PATH, "slides": "2"})).unwrap();
    assert!(swapped.get());
    // What it read is the new version whole.
    let fresh = DiskHost::new();
    fresh.put(PATH, host_side(|| other.clone()));
    let want = read(&fresh, json!({"path": PATH, "slides": "2"})).unwrap();
    let body = |s: &str| {
        s.split_once("talk.pptx: ")
            .map(|(_, b)| b.to_string())
            .unwrap()
    };
    assert_eq!(body(&t), body(&want));
}

/// A corpus deck as a stored zip; `change` may rewrite a part's bytes
/// (keeping its length, so every offset holds).
fn stored(name: &str, change: &dyn Fn(&str, &mut Vec<u8>)) -> Vec<u8> {
    host_side(|| {
        let src = edit::testkit::corpus(name);
        let z = crate::zip::Zip::open(&src).unwrap();
        let mut w = crate::zip::Writer::new();
        for e in &z.entries {
            let mut b = z.read(&src, &e.name).unwrap();
            change(&e.name, &mut b);
            w.stored(&e.name, &b).unwrap();
        }
        w.finish()
    })
}

/// Where a part's local header is in a zip.
fn local_of(zip: &[u8], name: &str) -> u64 {
    let z = crate::zip::Zip::open(&zip.to_vec()).unwrap();
    let i = z.entries.iter().position(|e| e.name == name).unwrap();
    // The directory entry's offset field (46-byte records, as written).
    let tail = &zip[zip.len() - 22..];
    let cd = u32::from_le_bytes(tail[16..20].try_into().unwrap()) as usize;
    let mut at = cd;
    for _ in 0..i {
        let n = u16::from_le_bytes(zip[at + 28..at + 30].try_into().unwrap()) as usize;
        let x = u16::from_le_bytes(zip[at + 30..at + 32].try_into().unwrap()) as usize;
        let c = u16::from_le_bytes(zip[at + 32..at + 34].try_into().unwrap()) as usize;
        at += 46 + n + x + c;
    }
    u32::from_le_bytes(zip[at + 42..at + 46].try_into().unwrap()) as u64
}

/// A file saved again while an edit reads its result back, on both tries:
/// the answer is that the file keeps changing, not the plugin's fault.
#[test]
fn a_file_saved_during_each_read_back_keeps_changing() {
    let flip = |name: &str, b: &mut Vec<u8>| {
        if name == "ppt/slides/slide5.xml" {
            let i = b.windows(5).position(|w| w == b"<a:t>").unwrap() + 5;
            b[i] = if b[i] == b'Q' { b'R' } else { b'Q' };
        }
    };
    let a = stored("transitions", &|_, _| {});
    let b = stored("transitions", &flip);
    assert_eq!(a.len(), b.len());
    let at = local_of(&a, "ppt/slides/slide5.xml");
    let h = DiskHost::new();
    h.put(PATH, a.clone());
    read(&h, json!({"path": PATH})).unwrap();
    // Each attempt reads slide 5 twice (before the operations and when the
    // result is read back): the second read of each finds a new save.
    let n = std::cell::Cell::new(0);
    let (a2, b2) = (a.clone(), b.clone());
    *h.on_read_at.borrow_mut() = Some(Box::new(move |h: &DiskHost, off| {
        if off == at {
            n.set(n.get() + 1);
            if n.get() % 2 == 0 {
                let next = if n.get() % 4 == 2 {
                    b2.clone()
                } else {
                    a2.clone()
                };
                h.put(PATH, next);
            }
        }
    }));
    let t = edit(
        &h,
        json!({"path": PATH, "dry_run": true, "ops": [{"op": "hide_slide", "slide": 257}]}),
    );
    assert!(
        t.contains("the file keeps changing; nothing was written"),
        "{t}"
    );
    assert!(!t.contains("plugin's fault"), "{t}");
}

/// A part whose stored CRC-32 does not match its contents (some writers
/// do this) is said to be damaged, never "the file keeps changing": the
/// file did not change, and reading it again would not help.
#[test]
fn a_part_with_a_wrong_crc_is_said_to_be_damaged() {
    let mut z = stored("transitions", &|_, _| {});
    // The directory entry's CRC of slide 2 (and its local header's).
    let name = "ppt/slides/slide2.xml";
    let at = local_of(&z, name) as usize;
    z[at + 14] ^= 0xff;
    let tail = z.len() - 22;
    let cd = u32::from_le_bytes(z[tail + 16..tail + 20].try_into().unwrap()) as usize;
    let mut p = cd;
    loop {
        let n = u16::from_le_bytes(z[p + 28..p + 30].try_into().unwrap()) as usize;
        let x = u16::from_le_bytes(z[p + 30..p + 32].try_into().unwrap()) as usize;
        let c = u16::from_le_bytes(z[p + 32..p + 34].try_into().unwrap()) as usize;
        if &z[p + 46..p + 46 + n] == name.as_bytes() {
            z[p + 16] ^= 0xff;
            break;
        }
        p += 46 + n + x + c;
    }
    let h = DiskHost::new();
    h.put(PATH, z);
    // Reading it works, as it always did.
    let t = read(&h, json!({"path": PATH})).unwrap();
    assert!(t.starts_with("talk.pptx: 9 slides"), "{t}");
    let t = edit(
        &h,
        json!({"path": PATH, "ops": [{"op": "hide_slide", "slide": 257}]}),
    );
    assert!(
        t.contains("ppt/slides/slide2.xml")
            && t.contains("is damaged (its CRC-32 does not match its contents)"),
        "{t}"
    );
    assert!(t.starts_with("Nothing was written"), "{t}");
}

/// A file replaced between the pass and the host's sha256, with the same
/// size and mtime, is read again: the look pairs the snapshot with the
/// sha256 of the version it was taken of, never another's.
#[test]
fn a_look_never_pairs_one_version_with_anothers_sha() {
    let flip = |name: &str, b: &mut Vec<u8>| {
        if name == "ppt/slides/slide5.xml" {
            let i = b.windows(5).position(|w| w == b"<a:t>").unwrap() + 5;
            b[i] = b'Q';
        }
    };
    let a = stored("transitions", &|_, _| {});
    let b = stored("transitions", &flip);
    let count = DiskHost::new();
    count.put(PATH, a.clone());
    count.reset_calls();
    read(&count, json!({"path": PATH})).unwrap();
    let last = count.calls_of("read_at");
    let h = DiskHost::new();
    h.put(PATH, a);
    let n = std::cell::Cell::new(0);
    *h.on_read_at.borrow_mut() = Some(Box::new(move |h: &DiskHost, _| {
        n.set(n.get() + 1);
        if n.get() == last {
            // The pass's last read: the file is replaced right after it,
            // its size and mtime as they were.
            host_side(|| {
                let mut f = h.files.borrow_mut();
                let e = f.get_mut(PATH).unwrap();
                e.0 = b.clone();
                e.1 = format!("{:064x}", 0xbeefu32);
            });
        }
    }));
    read(&h, json!({"path": PATH})).unwrap();
    let seen = crate::snapshot::seen(&crate::edit_tool::Looks(&h), Some("A"), PATH).unwrap();
    assert_eq!(
        seen.sha.as_deref(),
        Some(format!("{:064x}", 0xbeefu32).as_str())
    );
    let s5 = &seen.snap.slides[4];
    assert!(
        s5.shapes.iter().any(|sh| sh.text.starts_with('Q')),
        "{:?}",
        s5.shapes.iter().map(|s| &s.text).collect::<Vec<_>>()
    );
}

/// 256 operations as a script would plan them for a whole long talk: each
/// slide's title and second bullet, a box moved and a text box added on
/// every slide (the 1 MiB one too), four new slides, four titles in bold.
fn a_scripts_plan(planned: Option<&str>, ids: std::ops::RangeInclusive<u32>) -> Vec<u8> {
    let (first, last) = (*ids.start(), *ids.end());
    let mut ops: Vec<Value> = Vec::new();
    for id in ids {
        ops.push(json!({"op": "set_text", "shape": format!("{id}/2"), "text": format!("Planned title {id}")}));
        ops.push(json!({"op": "set_text", "shape": format!("{id}/3"), "para": 2, "text": format!("Point {id} b, as planned")}));
        ops.push(json!({"op": "set_box", "shape": format!("{id}/4"), "x": 0.5}));
        ops.push(
            json!({"op": "add_text", "slide": id, "box": {"x": 9, "y": 6.6, "w": 3.5, "h": 0.5},
                        "text": format!("Source: run {id}"), "size": 10}),
        );
    }
    for n in 0..4 {
        ops.push(
            json!({"op": "add_slide", "layout": "Title and Content", "after": last - n,
                        "title": format!("Added {n}"), "body": ["One", "Two", "Three"]}),
        );
    }
    for id in [first, first + 1, first + 2, last] {
        ops.push(json!({"op": "format_text", "shape": format!("{id}/2"), "bold": true}));
    }
    assert!(ops.len() <= edit::OPS_FROM_FILES_MAX);
    let v = match planned {
        Some(p) => json!({"planned": p, "ops": ops}),
        None => Value::Array(ops),
    };
    v.to_string().into_bytes()
}

fn sha_of(h: &DiskHost) -> String {
    use crate::edit_tool::Host;
    h.package_read(PATH, &[], 0, 0).unwrap().sha256
}

/// The most operations a call takes from files, on the long drawn deck: as
/// last seen, after someone else wrote (each operation then judged against
/// the look, the package kept to roll one back), and from a plan made
/// before someone else's write with the agent's look moved since (the
/// version planned from read back too). Each within its ceiling; the time
/// each took is printed with SHOW_PEAKS.
#[test]
fn the_most_operations_from_files_apply_to_a_long_deck_within_their_ceiling() {
    let h = host(largedeck::deck(DRAWN));
    let timed = |what: &str, ceiling: f64, args: Value| -> String {
        let at = std::time::Instant::now();
        let t = under(what, ceiling, || edit(&h, args));
        if std::env::var_os("SHOW_PEAKS").is_some() {
            println!("TIME {what}: {} ms", at.elapsed().as_millis());
        }
        t
    };
    read(&h, json!({"path": PATH})).unwrap();
    h.file("plan/all.json", &a_scripts_plan(None, 257..=318));
    let t = timed(
        "256 operations from a file, the file as last seen",
        25.0,
        json!({"path": PATH, "ops_file": "plan/all.json"}),
    );
    assert!(
        t.starts_with("256 operations from plan/all.json.\ntalk.pptx: 256 changes written."),
        "{t:.600}"
    );
    // Someone else writes: the same bytes put back are a new version.
    read(&h, json!({"path": PATH})).unwrap();
    h.put(PATH, host_side(|| h.bytes(PATH)));
    h.file(
        "plan/again.json",
        &a_scripts_plan(None, 257..=318).replace_text("Planned", "Again"),
    );
    let t = timed(
        "256 operations from a file after someone else wrote",
        25.0,
        json!({"path": PATH, "ops_file": "plan/again.json"}),
    );
    assert!(t.contains("talk.pptx: 256 changes written."), "{t:.600}");
    // A plan from the deck as read, someone else's write, a look since, a
    // second write: judged against the version planned from and the look.
    read(&h, json!({"path": PATH})).unwrap();
    let planned = sha_of(&h);
    h.file(
        "plan/stale.json",
        &a_scripts_plan(Some(&planned), 257..=318).replace_text("Planned", "Stale"),
    );
    h.put(PATH, host_side(|| h.bytes(PATH)));
    read(&h, json!({"path": PATH})).unwrap();
    h.put(PATH, host_side(|| h.bytes(PATH)));
    let t = timed(
        "256 operations from a plan older than the look, after two writes",
        25.0,
        json!({"path": PATH, "ops_file": "plan/stale.json"}),
    );
    assert!(t.contains("talk.pptx: 256 changes written."), "{t:.600}");
}

/// A deck at the look's bound (some 9,200 text boxes), where a call's
/// snapshots are the largest and the change budget the smallest
/// (`edit_tool::change_budget`): a call just under the budget lands under
/// its ceiling, typed and from a file, also from a plan older than the
/// look; one that changes every slide is refused in words, typed and from
/// a file, before it holds more.
#[test]
fn the_change_budget_holds_a_call_on_a_deck_at_the_bound() {
    let bytes = at_the_bound();
    let fresh = || {
        let h = host(&bytes);
        read(&h, json!({"path": PATH})).unwrap();
        h.put(PATH, host_side(|| h.bytes(PATH)));
        h
    };
    // The most slides from the first whose old and new bytes stay under
    // 7.5 MiB: just under the budget, which is 8 MiB or more.
    let sizes = slide_sizes(&bytes);
    let mut sum = 0u64;
    let fit = sizes
        .iter()
        .take_while(|(_, n)| {
            sum += 2 * n + (4 << 10);
            sum < 15 << 19
        })
        .count();
    let last = sizes[fit - 1].0;
    assert!(fit > 30 && last >= 288, "{fit} slides fit, to {last}");
    let titles = |ids: std::ops::RangeInclusive<u32>| -> Vec<Value> {
        ids.map(|id| json!({"op": "set_text", "shape": format!("{id}/2"), "text": format!("Typed {id}")}))
            .collect()
    };
    let h = fresh();
    let t = under(
        "typed operations just under the budget after someone else wrote, a deck at the bound",
        43.0,
        || edit(&h, json!({"path": PATH, "ops": titles(257..=last)})),
    );
    assert!(
        t.contains(&format!("talk.pptx: {fit} changes written.")),
        "{t:.600}"
    );
    let h = fresh();
    let t = under(
        "62 typed operations on 62 slides, over the budget, a deck at the bound",
        34.0,
        || edit(&h, json!({"path": PATH, "ops": titles(257..=318)})),
    );
    let said = |t: &str| {
        t.starts_with("Nothing was written. ")
            && t.contains("with it these changes rewrite ")
            && t.contains("with it these changes rewrite more of the deck than one call may (")
            && t.contains("): send them in two or more calls (the ")
            && t.ends_with(" before it fit in one)")
    };
    assert!(said(&t), "{t}");
    let h = fresh();
    h.file("plan/half.json", &a_scripts_plan(None, 257..=last));
    let t = under(
        "operations from a file just under the budget after someone else wrote, a deck at the bound",
        43.0,
        || edit(&h, json!({"path": PATH, "ops_file": "plan/half.json"})),
    );
    assert!(
        t.contains(&format!("talk.pptx: {} changes written.", 4 * fit + 8)),
        "{t:.600}"
    );
    let h = fresh();
    h.file("plan/all.json", &a_scripts_plan(None, 257..=318));
    let t = under(
        "256 operations from a file, over the budget, a deck at the bound",
        34.0,
        || edit(&h, json!({"path": PATH, "ops_file": "plan/all.json"})),
    );
    assert!(said(&t) && t.contains("plan/all.json operation "), "{t}");
    // From a plan older than the look, after two writes: the version
    // planned from in hand instead of the look.
    let h = host(&bytes);
    read(&h, json!({"path": PATH})).unwrap();
    let planned = sha_of(&h);
    h.file(
        "plan/stale.json",
        &a_scripts_plan(Some(&planned), 257..=last),
    );
    h.put(PATH, host_side(|| h.bytes(PATH)));
    read(&h, json!({"path": PATH})).unwrap();
    h.put(PATH, host_side(|| h.bytes(PATH)));
    let t = under(
        "operations from a plan older than the look, just under the budget, after two writes, a deck at the bound",
        43.0,
        || edit(&h, json!({"path": PATH, "ops_file": "plan/stale.json"})),
    );
    assert!(
        t.contains(&format!("talk.pptx: {} changes written.", 4 * fit + 8)),
        "{t:.600}"
    );
}

trait ReplaceText {
    fn replace_text(&self, from: &str, to: &str) -> Vec<u8>;
}

impl ReplaceText for Vec<u8> {
    fn replace_text(&self, from: &str, to: &str) -> Vec<u8> {
        String::from_utf8_lossy(self).replace(from, to).into_bytes()
    }
}

/// By hand: what one call that changes a slide's title on many slides
/// holds, by the bytes of the slides it changes (old and new), as last
/// seen and after someone else wrote, on decks on disk and the made ones
/// (`MEASURE_DECKS=a.pptx,b.pptx cargo test measure_changed -- --ignored
/// --nocapture`; `made` for `largedeck`'s decks).
#[test]
#[ignore]
fn measure_changed() {
    let Ok(list) = std::env::var("MEASURE_DECKS") else {
        return;
    };
    for f in list.split(',') {
        let bytes = match f {
            "drawn" => largedeck::deck(DRAWN).clone(),
            "bound" => at_the_bound(),
            _ => std::fs::read(f).unwrap(),
        };
        let weight = host_side(|| crate::snapshot::weight_of(&bytes));
        let sizes: Vec<(u32, u64)> = host_side(|| slide_sizes(&bytes));
        println!(
            "{f}: {} slides, {:.1} MiB of slide XML, snapshot {:.0} % of the bound",
            sizes.len(),
            sizes.iter().map(|s| s.1).sum::<u64>() as f64 / 1048576.0,
            weight as f64 * 100.0 / crate::snapshot::BYTES_MAX as f64
        );
        let h = host(&bytes);
        for n in [1usize, 16, 32, 64, 128, 256] {
            let n = n.min(sizes.len());
            let changed: u64 = sizes[..n].iter().map(|s| 2 * s.1).sum();
            for (case, other) in [("as last seen", false), ("after someone else wrote", true)] {
                read(&h, json!({"path": PATH})).unwrap();
                if other {
                    h.put(PATH, host_side(|| h.bytes(PATH)));
                }
                let ops: Vec<Value> = sizes[..n]
                    .iter()
                    .map(|(id, _)| json!({"op": "set_text", "shape": format!("{id}/2"), "text": format!("T {n} {case}")}))
                    .collect();
                h.file("plan/m.json", Value::Array(ops).to_string().as_bytes());
                let (t, p) = peak(|| edit(&h, json!({"path": PATH, "ops_file": "plan/m.json"})));
                println!(
                    "  MEASURE {n} slides, {:.1} MiB changed, {case}: {} ({:.60})",
                    changed as f64 / 1048576.0,
                    mib(p),
                    t.lines().nth(1).unwrap_or("")
                );
                if n == sizes.len() && other {
                    break;
                }
            }
            if n == sizes.len() {
                break;
            }
        }
    }
}

/// Each slide's id and the bytes of its XML, in the deck's order.
fn slide_sizes(bytes: &[u8]) -> Vec<(u32, u64)> {
    let src = bytes.to_vec();
    let z = crate::zip::Zip::open(&src).unwrap();
    let text = |n: &str| String::from_utf8(z.read(&src, n).unwrap()).unwrap();
    let pres = text("ppt/presentation.xml");
    let rels = text("ppt/_rels/presentation.xml.rels");
    let mut out = Vec::new();
    for m in pres.split("<p:sldId ").skip(1) {
        let id: u32 = m
            .split("id=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        let rid = m
            .split("r:id=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string();
        let target = rels
            .split("<Relationship ")
            .find(|r| r.contains(&format!("Id=\"{rid}\"")))
            .and_then(|r| r.split("Target=\"").nth(1))
            .and_then(|t| t.split('"').next())
            .unwrap()
            .trim_start_matches('/')
            .trim_start_matches("ppt/")
            .to_string();
        let part = format!("ppt/{target}");
        let size = z
            .entries
            .iter()
            .find(|e| e.name == part)
            .map(|e| e.size)
            .unwrap_or(0);
        out.push((id, size));
    }
    out
}

/// By hand: what the look's record of decks on disk takes, by form and by
/// kind of shape, and what each call takes on them
/// (`MEASURE_DECKS=a.pptx,b.pptx cargo test measure_peaks -- --ignored --nocapture`;
/// `tests/make_mix_deck.py` and `tests/make_large_deck.py` make decks).
#[test]
#[ignore]
fn measure_peaks() {
    let Ok(list) = std::env::var("MEASURE_DECKS") else {
        return;
    };
    for f in list.split(',') {
        let bytes = std::fs::read(f).unwrap();
        println!("{f}");
        for line in crate::snapshot::measured(&bytes) {
            println!("  {line}");
        }
        let h = host(&bytes);
        let first = |r: Result<String, String>| {
            r.map(|t| t.lines().take(2).collect::<Vec<_>>().join(" | "))
                .unwrap_or_else(|e| e)
        };
        let (r, p) = peak(|| read(&h, json!({"path": PATH})));
        println!("  deck_read, the first look: {} ({:.90})", mib(p), first(r));
        let (t, p) = peak(|| {
            edit(
                &h,
                json!({"path": PATH, "ops": [{"op": "set_text", "shape": "256/2", "text": "One"}]}),
            )
        });
        println!("  deck_edit, the file as last seen: {} ({:.60})", mib(p), t);
        // Someone else writes: the same bytes put back are a new version.
        h.put(PATH, host_side(|| h.bytes(PATH)));
        let (t, p) = peak(|| {
            edit(
                &h,
                json!({"path": PATH, "ops": [{"op": "set_text", "shape": "257/2", "text": "Two"}]}),
            )
        });
        println!(
            "  deck_edit after someone else wrote: {} ({:.60})",
            mib(p),
            t
        );
        h.put(PATH, host_side(|| h.bytes(PATH)));
        let (r, p) = peak(|| read(&h, json!({"path": PATH, "slides": "3"})));
        println!(
            "  deck_read of a slide after someone else wrote: {} ({:.90})",
            mib(p),
            first(r)
        );
    }
}
