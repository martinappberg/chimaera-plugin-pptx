//! Decks of a real long talk's size profile (`largedeck`, made at test
//! time), through the tools' own code over a host that serves them as the
//! real one does: each call's peak heap held to a ceiling, the refusals in
//! words, the deck read by range with no copy and never as a mix of two
//! versions.
//!
//! A ceiling is a native peak over what the thread held when the call
//! began (`memtest`), about 15 % over what the call takes now: a change that
//! makes a call hold more fails here. It is not the component's size: the
//! WebAssembly instance has 64 MiB in all, of which its data and stack take
//! about 5 MiB, and its allocator rounds and fragments. Every ceiling here
//! is under 28 MiB, under half of what the instance has.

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
    h.file("huge.svg", &largedeck::svg(1200, 8, 5));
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
    for (what, ceiling, args, starts) in calls {
        // A look first, as an agent would take one.
        read(&h, json!({"path": PATH})).unwrap();
        let t = under(what, ceiling, || edit(&h, args));
        assert!(t.starts_with(starts), "{what}: {t}");
    }
    // And undo of the last edit, within a small deck's memory.
    let t = under("undo", 5.0, || {
        edit(&h, json!({"path": PATH, "undo": true}))
    });
    assert!(t.starts_with("Undone"), "{t}");
    // An SVG over 1 MiB is never converted: it is placed as a picture.
    read(&h, json!({"path": PATH})).unwrap();
    let t = under("add_picture of a 1.2 MiB SVG as shapes", 8.0, || {
        edit(
            &h,
            json!({"path": PATH, "ops": [{"op": "add_picture", "slide": SMALL, "file": "huge.svg", "as": "shapes", "box": {"x": 1, "y": 1, "w": 8, "h": 6}}]}),
        )
    });
    assert!(
        t.contains("kept as a picture, not shapes: the SVG is 1.2 MiB, more than the 1.0 MiB read as shapes"),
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
    assert!(
        t.starts_with("(This deck has 22808 shapes: deck_edit's record of what you read of it would take 2.1 MiB, more than the 2 MiB it keeps, so deck_edit can't change this deck"),
        "{t}"
    );
    assert!(t.contains("talk.pptx: 62 slides"), "{t}");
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
        t.starts_with("Nothing was written: talk.pptx has 22808 shapes, and deck_edit's record of what you read of it would take 2.1 MiB"),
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
