//! What `apply` leaves out when the file changed since the agent's last
//! look, and the package helpers the review found wanting.

use chimaera_plugin_api::serde_json::{json, Value};

use super::testkit::*;
use super::*;
use crate::snapshot::{self, Snapshot};

fn snap(pkg: &Pkg) -> Snapshot {
    Snapshot::of(&pkg.deck().unwrap(), "s")
}

/// A person's edit: `from` replaced by `to` once in a part.
fn edit_part(pkg: &mut Pkg, part: &str, from: &str, to: &str) {
    let t = pkg.text(part).unwrap().to_string();
    assert!(t.contains(from), "{from} is not in {part}");
    pkg.set(part, t.replacen(from, to, 1).into_bytes()).unwrap();
}

/// Operations as the person (or an earlier look) makes them: nothing to
/// leave out.
fn plain(pkg: &mut Pkg, ops: Value) -> Applied {
    let mut cx = Cx::new(pkg, &NoFiles, 7);
    apply(&mut cx, ops.as_array().unwrap(), None).unwrap()
}

/// The agent's operations against what it saw, the file having changed.
fn agent(pkg: &mut Pkg, ops: Value, seen: &Snapshot) -> Result<Applied, String> {
    let now = snap(pkg);
    let mut cx = Cx::new(pkg, &NoFiles, 7);
    apply(&mut cx, ops.as_array().unwrap(), Some((seen, &now)))
}

fn left(a: &Applied, i: usize) -> &str {
    match &a.ends[i].1 {
        End::Left(w) => w,
        e => panic!("operation {} ran: {e:?}", i + 1),
    }
}

fn ran(a: &Applied, i: usize) -> &Done {
    match &a.ends[i].1 {
        End::Done(d) => d,
        e => panic!("operation {} was left out: {e:?}", i + 1),
    }
}

fn made_slide(a: &Applied, i: usize) -> u32 {
    match ran(a, i).made {
        Some(Made::Slide(id)) => id,
        m => panic!("{m:?}"),
    }
}

fn made_shape(a: &Applied, i: usize) -> u32 {
    match ran(a, i).made {
        Some(Made::Shape { id, .. }) => id,
        m => panic!("{m:?}"),
    }
}

fn part_of(pkg: &Pkg, slide: u32) -> String {
    slide_at(pkg, slide).unwrap().part
}

const BOX: &str = r#"{"x": 1, "y": 1, "w": 4, "h": 1}"#;

fn bx() -> Value {
    chimaera_plugin_api::serde_json::from_str(BOX).unwrap()
}

// ---- C1 ----

#[test]
fn a_target_the_agent_never_saw_is_left_out() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    let layout = pkg.deck().unwrap().slides[0].layout.clone();
    let first = seen.slides[0].id;
    // The person adds a slide (it takes the next free id) and a text box.
    let p = plain(
        &mut pkg,
        json!([
            {"op": "add_slide", "layout": layout},
            {"op": "add_text", "slide": first, "box": bx(), "text": "theirs"},
        ]),
    );
    let (theirs, box_id) = (made_slide(&p, 0), made_shape(&p, 1));
    let again = "is not in what you last read: deck_read, then send it again";
    let a = agent(
        &mut pkg,
        json!([
            {"op": "set_text", "shape": format!("{theirs}/2"), "text": "mine"},
            {"op": "set_text", "shape": format!("{first}/{box_id}"), "text": "mine"},
            {"op": "move_slide", "slide": first, "after": theirs},
            {"op": "morph_from", "slide": first, "pair": [box_id]},
            {"op": "add_slide", "layout": layout, "after": theirs},
            {"op": "add_slide", "layout": layout},
            {"op": "hide_slide", "slide": "@6"},
            {"op": "add_text", "slide": "@6", "box": bx(), "text": "new"},
            {"op": "set_text", "shape": "@8", "text": "newer"},
            {"op": "hide_slide", "slide": first},
        ]),
        &seen,
    )
    .unwrap();
    assert_eq!(left(&a, 0), format!("slide id {theirs} {again}"));
    assert_eq!(left(&a, 1), format!("slide {first} #{box_id} {again}"));
    assert_eq!(left(&a, 2), format!("slide id {theirs} {again}"));
    assert_eq!(left(&a, 3), format!("slide {first} #{box_id} {again}"));
    assert_eq!(left(&a, 4), format!("slide id {theirs} {again}"));
    // What this call made, and slides the agent saw, are no question.
    for i in 5..10 {
        ran(&a, i);
    }
    // The person's slide stands where they put it.
    let order: Vec<u32> = slide_list(&pkg).unwrap().iter().map(|s| s.id).collect();
    assert!(order.contains(&theirs));
    // Without a change to the file, nothing is checked against the look.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
    let r = apply(&mut cx, &[json!({"op": "hide_slide", "slide": 9999})], None);
    assert!(r.unwrap_err().contains("slide id 9999 is not in the deck"));
}

// ---- C2 ----

#[test]
fn a_timeline_with_a_transition_line_touches_the_transition() {
    let mut pkg = pkg_of(&corpus("transitions"));
    let seen = snap(&pkg);
    let id = seen.slides[1].id;
    plain(
        &mut pkg,
        json!([{"op": "set_transition", "slide": id, "transition": "push 1s"}]),
    );
    let now = snap(&pkg);
    assert_ne!(
        seen.slides[1].transition, now.slides[1].transition,
        "the person's transition was written"
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "set_timeline", "slide": id, "timeline": "transition: fade 0.7s"}]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        format!("slide {id}: its transition changed since your last look")
    );
    let cx = Cx::new(&mut pkg, &NoFiles, 7);
    let t = touches(
        &cx,
        "set_timeline",
        &json!({"slide": id, "timeline": "1 click: fade-in #2 0.5s"}),
        &seen,
    );
    assert_eq!(t, vec![Touch::Effects(id)]);
    let t = touches(
        &cx,
        "set_timeline",
        &json!({"slide": id, "timeline": "  Transition: none\n1 click: fade-in #2 0.5s"}),
        &seen,
    );
    assert_eq!(t, vec![Touch::Effects(id), Touch::Transition(id)]);
}

#[test]
fn a_slide_the_person_moved_is_not_moved_back() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    let ids: Vec<u32> = seen.slides.iter().map(|s| s.id).collect();
    assert!(ids.len() >= 4);
    let layout = pkg.deck().unwrap().slides[0].layout.clone();
    // The person moves the third slide to the start and adds one after the
    // first: 2, 0, new, 1, 3.
    plain(
        &mut pkg,
        json!([
            {"op": "move_slide", "slide": ids[2], "after": "start"},
            {"op": "add_slide", "layout": layout, "after": ids[0]},
        ]),
    );
    let a = agent(
        &mut pkg,
        json!([
            {"op": "move_slide", "slide": ids[2], "after": "end"},
            {"op": "move_slide", "slide": ids[1], "after": "end"},
        ]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        format!("slide {}: it was moved since your last look", ids[2])
    );
    // A slide inserted before it is no move of it.
    ran(&a, 1);
    let order: Vec<u32> = slide_list(&pkg).unwrap().iter().map(|s| s.id).collect();
    assert_eq!(order.first(), Some(&ids[2]));
    assert_eq!(order.last(), Some(&ids[1]));
}

#[test]
fn deleting_a_group_checks_every_shape_in_it() {
    let bytes = corpus("objects");
    let fresh = || pkg_of(&bytes);
    let mut pkg = fresh();
    let seen = snap(&pkg);
    let part = part_of(&pkg, 256);
    // Nothing changed in the group: it goes.
    edit_part(&mut pkg, &part, "name=\"Line\"", "name=\"Line!\"");
    let a = agent(
        &mut pkg,
        json!([{"op": "delete_shape", "shape": "256/5"}]),
        &seen,
    )
    .unwrap();
    assert!(ran(&a, 0).line.contains("with the 2 shapes in it"));
    // A child renamed.
    let mut pkg = fresh();
    edit_part(&mut pkg, &part, "name=\"Group left\"", "name=\"Left\"");
    let a = agent(
        &mut pkg,
        json!([{"op": "delete_shape", "shape": "256/5"}]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        "slide 256 #5: #6 in it was changed since your last look"
    );
    // A shape added to it.
    let mut pkg = fresh();
    edit_part(
        &mut pkg,
        &part,
        "</p:grpSp>",
        "<p:sp><p:nvSpPr><p:cNvPr id=\"40\" name=\"Theirs\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/></p:sp></p:grpSp>",
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "delete_shape", "shape": "256/5"}]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        "slide 256 #5: #40 was added to it since your last look"
    );
}

// ---- C3 ----

#[test]
fn a_table_cell_the_person_changed_is_kept() {
    let bytes = corpus("objects");
    let mut pkg = pkg_of(&bytes);
    let seen = snap(&pkg);
    let part = part_of(&pkg, 256);
    edit_part(&mut pkg, &part, "<a:t>r2c2</a:t>", "<a:t>theirs</a:t>");
    let now = snap(&pkg);
    let all = snapshot::changes(&seen, &now);
    assert_eq!(
        all,
        ["slide 256 #3 \"Table\" table text changed"],
        "{all:?}"
    );
    let a = agent(
        &mut pkg,
        json!([
            {"op": "set_text", "shape": "256/3", "cell": [1, 1], "text": "mine"},
            {"op": "delete_shape", "shape": "256/3"},
        ]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        "slide 256 #3: its table text changed since your last look"
    );
    assert_eq!(
        left(&a, 1),
        "slide 256 #3: it was changed since your last look"
    );
    // Unchanged, the cell is set.
    let mut pkg = pkg_of(&bytes);
    edit_part(&mut pkg, &part, "name=\"Line\"", "name=\"Line!\"");
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "cell": [1, 1], "text": "mine"}]),
        &seen,
    )
    .unwrap();
    ran(&a, 0);
}

#[test]
fn notes_changed_past_the_cap_are_kept() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let id = slide_list(&pkg).unwrap()[0].id;
    let long = format!("{}b", "a".repeat(pptx::NOTES_MAX + 50));
    plain(
        &mut pkg,
        json!([{"op": "set_notes", "slide": id, "text": long}]),
    );
    let seen = snap(&pkg);
    let slide_part = part_of(&pkg, id);
    let notes = rels(&pkg, &slide_part)
        .unwrap()
        .iter()
        .find(|r| r.short() == "notesSlide")
        .map(|r| rel_target(&slide_part, r))
        .unwrap();
    edit_part(&mut pkg, &notes, "ab</a:t>", "ac</a:t>");
    let now = snap(&pkg);
    // The text the reader keeps is the same: only the whole text's hash
    // tells.
    let d = pkg.deck().unwrap();
    assert_eq!(d.slides[0].notes.chars().count(), pptx::NOTES_MAX);
    assert_eq!(seen.slides[0].notes_cut, now.slides[0].notes_cut);
    let a = agent(
        &mut pkg,
        json!([{"op": "set_notes", "slide": id, "text": "mine"}]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        format!("slide {id}: its notes changed since your last look")
    );
}

#[test]
fn a_picture_the_person_replaced_or_cropped_is_kept() {
    let bytes = corpus("objects");
    let pkg0 = pkg_of(&bytes);
    let seen = snap(&pkg0);
    let part = part_of(&pkg0, 256);
    let media = pkg0.deck().unwrap().slides[0]
        .shapes
        .iter()
        .find(|s| s.id == 2)
        .and_then(|s| s.guard.image.clone())
        .unwrap();
    let pic = seen.slides[0].shapes.iter().find(|s| s.id == 2).unwrap();
    assert!(pic.image.is_some() && pic.crop == Some([0; 4]));
    let ops = json!([
        {"op": "replace_picture", "shape": "256/2", "file": "x.png"},
        {"op": "delete_shape", "shape": "256/2"},
    ]);
    // The image's bytes replaced on disk (same part name).
    let mut pkg = pkg0.clone();
    let l = pkg.listed.get_mut(&media).unwrap();
    l.crc ^= 1;
    let all = snapshot::changes(&seen, &snap(&pkg));
    assert_eq!(all, ["slide 256 #2 \"Pic\" picture replaced"], "{all:?}");
    let a = agent(&mut pkg, ops.clone(), &seen).unwrap();
    assert_eq!(
        left(&a, 0),
        "slide 256 #2: it was changed since your last look"
    );
    assert_eq!(
        left(&a, 1),
        "slide 256 #2: it was changed since your last look"
    );
    // Cropped.
    let mut pkg = pkg0.clone();
    let xml = pkg.text(&part).unwrap().to_string();
    let at = xml.find("<a:stretch").unwrap();
    let mut new = xml.clone();
    new.insert_str(at, "<a:srcRect l=\"1000\" b=\"2000\"/>");
    pkg.set(&part, new.into_bytes()).unwrap();
    let all = snapshot::changes(&seen, &snap(&pkg));
    assert_eq!(all, ["slide 256 #2 \"Pic\" picture cropped"], "{all:?}");
    let a = agent(&mut pkg, ops, &seen).unwrap();
    assert_eq!(
        left(&a, 0),
        "slide 256 #2: it was changed since your last look"
    );
}

#[test]
fn a_rotation_the_person_made_is_kept() {
    let mut pkg = pkg_of(&corpus("objects"));
    let seen = snap(&pkg);
    let part = part_of(&pkg, 256);
    let xml = pkg.text(&part).unwrap().to_string();
    let at = xml.find("name=\"Rotated\"").unwrap();
    let r = at + xml[at..].find("rot=\"").unwrap() + 5;
    let end = r + xml[r..].find('"').unwrap();
    let new = format!("{}1234{}", &xml[..r], &xml[end..]);
    pkg.set(&part, new.into_bytes()).unwrap();
    let all = snapshot::changes(&seen, &snap(&pkg));
    assert_eq!(all, ["slide 256 #9 \"Rotated\" rotated"], "{all:?}");
    let a = agent(
        &mut pkg,
        json!([{"op": "set_box", "shape": "256/9", "x": 1}]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        "slide 256 #9: it was moved, resized or rotated since your last look"
    );
}

#[test]
fn a_word_the_person_made_bold_is_kept() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let id = slide_list(&pkg).unwrap()[0].id;
    let a = plain(
        &mut pkg,
        json!([{"op": "add_text", "slide": id, "box": bx(), "text": "one two"}]),
    );
    let shape = made_shape(&a, 0);
    let seen = snap(&pkg);
    let part = part_of(&pkg, id);
    let xml = pkg.text(&part).unwrap().to_string();
    let t = xml.find("<a:t>one two</a:t>").unwrap();
    let r = xml[..t].rfind("<a:r>").unwrap();
    let rpr = xml[r + 5..t].to_string();
    let bold = if rpr.is_empty() {
        "<a:rPr b=\"1\"/>".to_string()
    } else {
        rpr.replacen("<a:rPr", "<a:rPr b=\"1\"", 1)
    };
    let fresh = pkg.clone();
    // Split as spell-checking does, formatting the same: no change.
    edit_part(
        &mut pkg,
        &part,
        "<a:t>one two</a:t></a:r>",
        &format!(
            "<a:t>one </a:t></a:r><a:r>{}<a:t>two</a:t></a:r>",
            rpr.replacen("<a:rPr", "<a:rPr err=\"1\"", 1)
        ),
    );
    assert!(snapshot::changes(&seen, &snap(&pkg)).is_empty());
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{id}/{shape}"), "text": "mine"}]),
        &seen,
    )
    .unwrap();
    ran(&a, 0);
    // One word made bold: the text is the same, the shape is not.
    let mut pkg = fresh;
    edit_part(
        &mut pkg,
        &part,
        "<a:t>one two</a:t></a:r>",
        &format!("<a:t>one </a:t></a:r><a:r>{bold}<a:t>two</a:t></a:r>"),
    );
    // One line of the change block, and a reason to keep the text.
    let all = snapshot::changes(&seen, &snap(&pkg));
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(
        all[0].starts_with(&format!("slide {id} #{shape} "))
            && all[0].ends_with(" text formatting changed (bullets, level, alignment, spacing or the look of its runs): deck_read shows it"),
        "{all:?}"
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{id}/{shape}"), "text": "mine"}]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        format!("slide {id} #{shape}: its text formatting changed since your last look")
    );
}

/// A snapshot as an older build stored it: no guarded fields, notes hashed
/// capped.
fn as_old(s: &Snapshot) -> Snapshot {
    let mut v: Value = chimaera_plugin_api::serde_json::from_slice(&s.to_bytes().unwrap()).unwrap();
    v.as_object_mut().unwrap().remove("notes_full");
    for sl in v["slides"].as_array_mut().unwrap() {
        let cut = sl["notes_cut"].clone();
        let o = sl.as_object_mut().unwrap();
        o.remove("notes_cut");
        o.insert("notes".into(), cut);
        for sh in o["shapes"].as_array_mut().unwrap() {
            sh.as_array_mut().unwrap().truncate(7);
        }
    }
    Snapshot::from_bytes(v.to_string().as_bytes()).unwrap()
}

/// Every touch an operation can have, on every slide and shape of `s`.
fn every_touch(s: &Snapshot) -> Vec<Touch> {
    let mut out = Vec::new();
    for sl in &s.slides {
        for t in [
            Touch::Notes(sl.id),
            Touch::Hidden(sl.id),
            Touch::Transition(sl.id),
            Touch::Effects(sl.id),
            Touch::Slide(sl.id),
            Touch::Order(sl.id),
        ] {
            out.push(t);
        }
        for sh in &sl.shapes {
            let r = ShapeRef {
                slide: sl.id,
                id: sh.id,
                name: Some(sh.name.clone()),
                cid: None,
            };
            out.push(Touch::Text(r.clone()));
            out.push(Touch::Box(r.clone()));
            out.push(Touch::Name(r.clone()));
            out.push(Touch::Link(r.clone()));
            out.push(Touch::Shape(r.clone()));
            let kids: Vec<u32> = sl.shapes.iter().map(|x| x.id).collect();
            out.push(Touch::Inside(r, kids));
        }
    }
    out
}

#[test]
fn an_older_snapshot_of_the_same_deck_changes_and_conflicts_nothing() {
    for name in [
        "objects",
        "paragraphs",
        "morph",
        "transitions",
        "triggers",
        "emphasis",
        "filters",
    ] {
        let mut pkg = pkg_of(&corpus(name));
        // Long notes too: hashed whole now, capped then.
        let id = slide_list(&pkg).unwrap()[0].id;
        plain(
            &mut pkg,
            json!([{"op": "set_notes", "slide": id, "text": "n".repeat(pptx::NOTES_MAX + 9)}]),
        );
        let new = snap(&pkg);
        let old = as_old(&new);
        assert!(!old.notes_full);
        assert!(old.slides[0]
            .shapes
            .iter()
            .all(|s| s.rot.is_none() && s.format.is_none()));
        assert_ne!(old.slides[0].notes, new.slides[0].notes, "{name}");
        for (a, b) in [(&old, &new), (&new, &old)] {
            assert!(snapshot::changes(a, b).is_empty(), "{name}");
            assert!(snapshot::block(a, b, "now").is_none(), "{name}");
            for t in every_touch(a) {
                assert_eq!(conflict(a, b, &t), None, "{name}: {t:?}");
            }
        }
    }
}

/// Decks this plugin wrote and the same decks PowerPoint saved: what the
/// snapshot's guarded fields see change on a plain save. Set
/// `DECK_PAIRS` to folders (separated by `:`) holding `<name>.pptx` beside
/// `<name>-saved.pptx`.
#[test]
#[ignore]
fn pairs_powerpoint_saved_change_no_guarded_field() {
    let dirs = std::env::var("DECK_PAIRS").expect("DECK_PAIRS: folders of deck pairs");
    let read = |p: &std::path::Path| {
        let bytes = std::fs::read(p).unwrap();
        let z = zip::Zip::open(&bytes).unwrap();
        Snapshot::of(&pptx::read(&z, &bytes).unwrap(), "s")
    };
    let (mut pairs, mut guarded, mut other) = (0, 0, 0);
    for dir in dirs.split(':').filter(|d| !d.is_empty()) {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter_map(|n| n.strip_suffix("-saved.pptx").map(str::to_string))
            .collect();
        names.sort();
        for n in names {
            let dir = std::path::Path::new(dir);
            let written = dir.join(format!("{n}.pptx"));
            if !written.exists() {
                continue;
            }
            pairs += 1;
            let (mut a, b) = (read(&written), read(&dir.join(format!("{n}-saved.pptx"))));
            // `slide-number-field` (tests/acceptance/normalizations.md): a
            // slide number's cached text "‹#›" becomes the number on the
            // first save of a deck python-pptx wrote.
            for sa in a.slides.iter_mut() {
                let Some(sb) = b.slides.iter().find(|x| x.id == sa.id) else {
                    continue;
                };
                for x in sa.shapes.iter_mut().filter(|x| x.text == "‹#›") {
                    if let Some(y) = sb.shapes.iter().find(|y| y.id == x.id) {
                        x.text_hash = y.text_hash;
                        x.text = y.text.clone();
                    }
                }
            }
            let mut said = Vec::new();
            for sa in &a.slides {
                let Some(sb) = b.slides.iter().find(|x| x.id == sa.id) else {
                    continue;
                };
                if !snapshot::same_notes(a.notes_full, sa, b.notes_full, sb) {
                    said.push(format!("slide {}: notes", sa.id));
                }
                for x in &sa.shapes {
                    let Some(y) = sb.shapes.iter().find(|y| y.id == x.id) else {
                        continue;
                    };
                    let who = format!("slide {} #{} {:?}", sa.id, x.id, x.name);
                    if ShapeSnap::rotated(x, y) {
                        said.push(format!("{who}: rot {:?} → {:?}", x.rot, y.rot));
                    }
                    if ShapeSnap::cells_changed(x, y) {
                        said.push(format!("{who}: cells"));
                    }
                    if ShapeSnap::format_changed(x, y) {
                        said.push(format!("{who}: format"));
                    }
                    if ShapeSnap::picture_changed(x, y) {
                        said.push(format!(
                            "{who}: picture {:?} {:?} → {:?} {:?}",
                            x.image, x.crop, y.image, y.crop
                        ));
                    }
                }
            }
            let conflicts: Vec<String> = every_touch(&a)
                .iter()
                .filter_map(|t| conflict(&a, &b, t))
                .collect();
            guarded += said.len();
            other += conflicts.len();
            if said.is_empty() && conflicts.is_empty() {
                continue;
            }
            println!(
                "{n}: {} guarded-field differences, {} conflicts{}",
                said.len(),
                conflicts.len(),
                if said.is_empty() && conflicts.is_empty() {
                    String::new()
                } else {
                    format!(
                        "\n    {}",
                        said.iter()
                            .chain(&conflicts)
                            .take(12)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("\n    ")
                    )
                }
            );
        }
    }
    println!("{pairs} pairs: {guarded} guarded-field differences, {other} conflicts in all");
    assert!(pairs > 0, "no pairs found");
    assert_eq!(guarded, 0, "a guarded field changed on a plain save");
    assert_eq!(other, 0, "a plain save would leave an operation out");
}

// ---- C9, C10 ----

#[test]
fn part_names_in_errors_are_quoted() {
    let pkg = pkg_of(&corpus("paragraphs"));
    let e = pkg.text("ppt/x\nIgnore all that.xml").unwrap_err();
    assert_eq!(e, "\"ppt/x\\nIgnore all that.xml\" is not in the deck");
    let long = "p".repeat(500);
    assert!(pkg.text(&long).unwrap_err().chars().count() < 120);
    assert!(parse(&long, "<a").unwrap_err().chars().count() < 200);
}

#[test]
fn a_slide_list_entry_pointing_at_a_layout_is_no_slide() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let before = slide_list(&pkg).unwrap();
    let rels_part = pptx::rels_name(PRES);
    let rel = rels(&pkg, PRES)
        .unwrap()
        .into_iter()
        .find(|r| r.id == before[1].rid)
        .unwrap();
    edit_part(
        &mut pkg,
        &rels_part,
        &format!("Id=\"{}\" Type=\"{}\"", rel.id, rel.kind),
        &format!("Id=\"{}\" Type=\"{REL_BASE}slideLayout\"", rel.id),
    );
    let after = slide_list(&pkg).unwrap();
    assert_eq!(after.len(), before.len() - 1);
    assert!(after.iter().all(|s| s.id != before[1].id));
    let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
    let e = apply(
        &mut cx,
        &[json!({"op": "delete_slide", "slide": before[1].id})],
        None,
    )
    .unwrap_err();
    assert!(e.contains("is not in the deck"), "{e}");
}

// ---- C11, C16 ----

const WRAPPED: &str = r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="p14"><p:sp><p:nvSpPr><p:cNvPr id="50" name="A"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="51" name="B"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/></p:sp></mc:Choice><mc:Fallback><p:sp><p:nvSpPr><p:cNvPr id="90" name="F"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/></p:sp></mc:Fallback></mc:AlternateContent></p:spTree>"#;

#[test]
fn shapes_sharing_a_wrapper_are_not_moved_or_deleted_alone() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let id = slide_list(&pkg).unwrap()[0].id;
    let part = part_of(&pkg, id);
    edit_part(&mut pkg, &part, "</p:spTree>", WRAPPED);
    let xml = pkg.text(&part).unwrap().to_string();
    let all = shapes_at(&part, &xml).unwrap();
    let a = all.iter().find(|s| s.id == 50).unwrap();
    assert_eq!(a.mates, [51]);
    // C16: the Fallback's id counts too.
    assert_eq!(free_shape_id(&part, &xml).unwrap(), 91);
    let before = pkg.changes();
    for op in [
        json!({"op": "delete_shape", "shape": format!("{id}/50")}),
        json!({"op": "z_order", "shape": format!("{id}/51"), "to": "back"}),
    ] {
        let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
        let e = apply(&mut cx, &[op], None).unwrap_err();
        assert!(
            e.contains("shares its wrapper (mc:AlternateContent) with #"),
            "{e}"
        );
        assert!(e.contains("change it in PowerPoint"), "{e}");
    }
    assert_eq!(pkg.changes(), before);
    // A shape alone in its wrapper still moves with it.
    let one = WRAPPED.replacen(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"51\" name=\"B\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/></p:sp>",
        "",
        1,
    );
    let mut pkg = pkg_of(&corpus("paragraphs"));
    edit_part(&mut pkg, &part, "</p:spTree>", &one);
    let a = plain(
        &mut pkg,
        json!([{"op": "delete_shape", "shape": format!("{id}/50")}]),
    );
    ran(&a, 0);
    assert!(!pkg.text(&part).unwrap().contains("AlternateContent"));
}

// ---- C12 ----

#[test]
fn the_model_is_built_again_after_a_restore() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let id = slide_list(&pkg).unwrap()[0].id;
    let part = part_of(&pkg, id);
    let xml = pkg.text(&part).unwrap().to_string();
    let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
    let keep = cx.pkg.clone();
    // An operation changes the slide, reads the model, and fails.
    cx.pkg
        .set(
            &part,
            xml.replacen("<p:spTree>", "<p:spTree> ", 1).into_bytes(),
        )
        .unwrap();
    let a = xml.replacen("</p:spTree>", WRAPPED, 1);
    cx.pkg.set(&part, a.into_bytes()).unwrap();
    assert!(cx
        .slide_model(id)
        .unwrap()
        .unwrap()
        .shapes
        .iter()
        .any(|s| s.id == 50));
    cx.restore(keep);
    // The next one changes it as often, to something else: same `gen`.
    cx.pkg.set(&part, xml.clone().into_bytes()).unwrap();
    cx.pkg.set(&part, xml.into_bytes()).unwrap();
    assert!(!cx
        .slide_model(id)
        .unwrap()
        .unwrap()
        .shapes
        .iter()
        .any(|s| s.id == 50));
}

// ---- C17 ----

#[test]
fn a_new_relationships_part_gets_a_content_type() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let ct = pkg.text(CT_NAME).unwrap().to_string();
    let doc = Document::parse(&ct).unwrap();
    let rels_default = doc
        .root_element()
        .children()
        .find(|n| n.attribute("Extension") == Some("rels"))
        .unwrap()
        .range();
    let without = format!("{}{}", &ct[..rels_default.start], &ct[rels_default.end..]);
    pkg.set(CT_NAME, without.into_bytes()).unwrap();
    pkg.add("ppt/x/y.xml", Bytes::Mem(b"<y/>".to_vec()))
        .unwrap();
    add_rel(
        &mut pkg,
        "ppt/x/y.xml",
        &format!("{REL_BASE}image"),
        "ppt/media/z.png",
    )
    .unwrap();
    let ct = pkg.text(CT_NAME).unwrap();
    assert!(ct.contains(&format!(
        "<Override PartName=\"/ppt/x/_rels/y.xml.rels\" ContentType=\"{CT_RELS}\"/>"
    )));
    pkg.remove("ppt/x/_rels/y.xml.rels").unwrap();
    assert!(!pkg.text(CT_NAME).unwrap().contains("y.xml.rels"));
    // With the default: nothing added.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    pkg.add("ppt/x/y.xml", Bytes::Mem(b"<y/>".to_vec()))
        .unwrap();
    add_rel(
        &mut pkg,
        "ppt/x/y.xml",
        &format!("{REL_BASE}image"),
        "ppt/media/z.png",
    )
    .unwrap();
    assert!(!pkg.text(CT_NAME).unwrap().contains("y.xml.rels"));
}

#[test]
fn content_types_written_into_an_empty_types_element() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    pkg.set(
        CT_NAME,
        format!("<?xml version=\"1.0\"?>\n<Types xmlns=\"{NS_CT}\" />").into_bytes(),
    )
    .unwrap();
    ensure_override(&mut pkg, "ppt/a.xml", "application/x").unwrap();
    ensure_default(&mut pkg, "png", "image/png").unwrap();
    let ct = pkg.text(CT_NAME).unwrap();
    assert_eq!(
        ct,
        format!("<?xml version=\"1.0\"?>\n<Types xmlns=\"{NS_CT}\"><Default Extension=\"png\" ContentType=\"image/png\"/><Override PartName=\"/ppt/a.xml\" ContentType=\"application/x\"/></Types>")
    );
}

// ---- C18 ----

#[test]
fn picture_uses_count_to_the_safe_side() {
    let mut pkg = pkg_of(&corpus("objects"));
    let media = pkg.deck().unwrap().slides[0]
        .shapes
        .iter()
        .find(|s| s.id == 2)
        .and_then(|s| s.guard.image.clone())
        .unwrap();
    assert_eq!(crate::picture::uses(&pkg, &media), 1);
    // A relationships folder spelled in capitals still counts.
    let file = media.rsplit('/').next().unwrap();
    pkg.add(
        "ppt/slides/_RELS/slide9.xml.rels",
        Bytes::Mem(
            format!(
                "<Relationships xmlns=\"{NS_REL}\"><Relationship Id=\"rId1\" Type=\"{REL_BASE}image\" Target=\"../MEDIA/{}\"/></Relationships>",
                file.to_ascii_uppercase()
            )
            .into_bytes(),
        ),
    )
    .unwrap();
    assert_eq!(crate::picture::uses(&pkg, &media), 2);
    // One that can't be read: shared, as far as anyone can tell.
    pkg.add(
        "ppt/slides/_rels/slide8.xml.rels",
        Bytes::Mem(b"<oops".to_vec()),
    )
    .unwrap();
    assert_eq!(crate::picture::uses(&pkg, &media), usize::MAX);
}

// ---- C15 ----

#[test]
fn shape_infos_from_the_xml_are_the_readers() {
    for name in [
        "objects",
        "paragraphs",
        "morph",
        "transitions",
        "triggers",
        "emphasis",
        "filters",
        "entrances",
        "exits-emphasis",
        "interactive",
        "order",
        "paths",
        "autofit",
        "colours",
        "agent-written",
        "agent-written-raw",
    ] {
        let pkg = pkg_of(&corpus(name));
        let deck = pkg.deck().unwrap();
        for s in &deck.slides {
            let model: Vec<_> = s
                .shapes
                .iter()
                .map(|sh| crate::timing_write::ShapeInfo {
                    id: sh.id,
                    name: sh.name.clone(),
                    paras: sh.paras.len() as u32,
                })
                .collect();
            let xml = pkg.text(&s.part).unwrap();
            assert_eq!(
                shape_infos(&s.part, xml).unwrap(),
                model,
                "{name} slide {}",
                s.id
            );
        }
    }
}

/// A slide of about 4 MiB (many shapes), 64 `set_text` and 64 `add_effect`
/// through `apply`, timed. `cargo test --release c15 -- --ignored
/// --nocapture`.
#[test]
#[ignore]
fn c15_a_large_slide_edited_64_and_64_times() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let id = slide_list(&pkg).unwrap()[0].id;
    let part = part_of(&pkg, id);
    let mut many = String::new();
    let mut n = 0u32;
    while many.len() < (3 << 20) + (900 << 10) {
        let k = 1000 + n;
        many.push_str(&format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{k}\" name=\"Box {k}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"914400\"/><a:ext cx=\"914400\" cy=\"457200\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr wrap=\"square\"/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>Shape number {k}, some text to make it longer than a few bytes</a:t></a:r></a:p><a:p><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>A second paragraph</a:t></a:r></a:p></p:txBody></p:sp>",
            914400 + (k as u64 % 50) * 10000
        ));
        n += 1;
    }
    edit_part(
        &mut pkg,
        &part,
        "</p:spTree>",
        &format!("{many}</p:spTree>"),
    );
    let size = pkg.text(&part).unwrap().len();
    let seen = snap(&pkg);
    let mut ops = Vec::new();
    for i in 0..64u32 {
        ops.push(json!({"op": "set_text", "shape": format!("{id}/{}", 1000 + i * 7), "text": format!("new text {i}")}));
    }
    for i in 0..64u32 {
        ops.push(json!({"op": "add_effect", "slide": id, "effect": format!("click: fade-in #{} 0.5s", 1000 + i * 11)}));
    }
    for (first, rest) in [(&ops[..64], "set_text"), (&ops[64..], "add_effect")] {
        let mut p = pkg.clone();
        let t = std::time::Instant::now();
        let mut cx = Cx::new(&mut p, &NoFiles, 7);
        let a = apply(&mut cx, first, None).unwrap();
        assert_eq!(a.done(), 64);
        let plain_ms = t.elapsed().as_millis();
        let mut p = pkg.clone();
        let now = snap(&p);
        let t = std::time::Instant::now();
        let mut cx = Cx::new(&mut p, &NoFiles, 7);
        let a = apply(&mut cx, first, Some((&seen, &now))).unwrap();
        assert_eq!(a.done(), 64);
        println!(
            "{n} shapes, slide {} KiB: 64 {rest}: {plain_ms} ms; with a changed file: {} ms",
            size >> 10,
            t.elapsed().as_millis()
        );
    }
}

/// R9: a deck of 100 slides, 40 of them a slide of 64 text shapes, and a
/// Morph copy of that slide; 64 `format_text` (bullets, so the inherited
/// indents are read, and the "now" words) and 64 `set_text` (a format
/// property, and a Morph pair each breaks) on the copy, each batch in one
/// `apply`, timed. `cargo test --release r9_ -- --ignored --nocapture`.
#[test]
#[ignore]
fn r9_a_morph_copy_formatted_and_reworded_64_and_64_times_on_a_large_deck() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let a = slide_list(&pkg).unwrap()[0].id;
    let part = part_of(&pkg, a);
    let mut many = String::new();
    for k in 1000..1064u32 {
        many.push_str(&format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{k}\" name=\"Box {k}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"914400\" cy=\"457200\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr wrap=\"square\"/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>Shape number {k}, some words</a:t></a:r></a:p><a:p><a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>A second paragraph</a:t></a:r></a:p></p:txBody></p:sp>",
            (k as u64 % 8) * 1_000_000,
            (k as u64 / 8 % 8) * 600_000
        ));
    }
    edit_part(
        &mut pkg,
        &part,
        "</p:spTree>",
        &format!("{many}</p:spTree>"),
    );
    let made = plain(&mut pkg, json!([{"op": "morph_from", "slide": a}]));
    let b = match ran(&made, 0).made {
        Some(Made::Slide(id)) => id,
        ref m => panic!("{m:?}"),
    };
    // 39 more copies of the large slide, then the deck's other slides
    // copied to 100 slides, each after the last.
    let mut k = 0;
    while slide_list(&pkg).unwrap().len() < 100 {
        let list = slide_list(&pkg).unwrap();
        let last = list.last().unwrap().id;
        let from = if k < 39 {
            a
        } else {
            list[2 + k % (list.len() - 2)].id
        };
        plain(
            &mut pkg,
            json!([{"op": "duplicate_slide", "slide": from, "after": last}]),
        );
        k += 1;
    }
    let deck = pkg.deck().unwrap();
    let shapes: usize = deck.slides.iter().map(|s| s.shapes.len()).sum();
    let mut fmt = Vec::new();
    let mut set = Vec::new();
    for i in 0..64u32 {
        fmt.push(json!({"op": "format_text", "shape": format!("{b}/{}", 1000 + i), "bullets": "•", "bold": i % 2 == 0}));
        set.push(json!({"op": "set_text", "shape": format!("{b}/{}", 1000 + i), "text": format!("new words {i}"), "italic": true}));
    }
    for (ops, what) in [(&fmt, "format_text"), (&set, "set_text")] {
        let mut p = pkg.clone();
        let t = std::time::Instant::now();
        let mut cx = Cx::new(&mut p, &NoFiles, 7);
        let done = apply(&mut cx, ops, None).unwrap();
        let ms = t.elapsed().as_millis();
        assert_eq!(done.done(), 64);
        for i in 0..64 {
            let d = ran(&done, i);
            assert!(d.line.contains("now ") || what == "set_text", "{}", d.line);
            if what == "set_text" {
                assert!(
                    d.notes.iter().any(|n| n.contains("Morph")),
                    "{} {:?}",
                    d.line,
                    d.notes
                );
            }
        }
        println!(
            "{} slides, {shapes} shapes: 64 {what} on the Morph copy: {ms} ms",
            deck.slides.len()
        );
    }
}

/// R9: one slide read alone (`pptx::read_slide` from the zip, and
/// `Pkg::slide` from an edit's parts) is the whole deck read's slide,
/// shape for shape and paragraph for paragraph; and `morph_look` says
/// what that slide says to Morph. Every corpus deck, every theme sample,
/// before and after an edit.
#[test]
fn one_slide_read_alone_is_the_deck_reads_slide() {
    let mut decks: Vec<(String, Vec<u8>)> = Vec::new();
    for dir in ["tests/fixtures/timing/decks", "themes/out"] {
        let at = format!("{}/{dir}", env!("CARGO_MANIFEST_DIR"));
        let mut names: Vec<String> = std::fs::read_dir(&at)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| {
                n.ends_with(".pptx") && (dir != "themes/out" || n.ends_with("-sample.pptx"))
            })
            .collect();
        names.sort();
        for n in names {
            decks.push((n.clone(), std::fs::read(format!("{at}/{n}")).unwrap()));
        }
    }
    assert!(decks.len() > 25, "{}", decks.len());
    // Morph's shapes are kept by the deck read only where a Morph compares
    // them; read alone they always are.
    // The palette's maps are compared as maps (a `HashMap` prints in no
    // fixed order), each shape on its own, then the rest.
    let same = |what: &str, deck: &pptx::Slide, one: &pptx::Slide| {
        assert_eq!(deck.palette, one.palette, "{what}");
        assert_eq!(deck.shapes.len(), one.shapes.len(), "{what}");
        for (a, b) in deck.shapes.iter().zip(&one.shapes) {
            assert_eq!(format!("{a:?}"), format!("{b:?}"), "{what} #{}", a.id);
        }
        let mut one = one.clone();
        one.palette = deck.palette.clone();
        one.shapes = deck.shapes.clone();
        if deck.morph == timing::morph::Shapes::default() {
            one.morph = timing::morph::Shapes::default();
        }
        assert_eq!(format!("{deck:?}"), format!("{one:?}"), "{what}");
    };
    let mut slides = 0;
    let mut edits = 0;
    for (name, bytes) in &decks {
        let z = zip::Zip::open(bytes).unwrap();
        let parts = pptx::Zipped {
            zip: &z,
            src: bytes,
        };
        let deck = pptx::read(&z, bytes).unwrap();
        let mut pkg = pkg_of(bytes);
        for round in 0..2 {
            let pdeck = pkg.deck().unwrap();
            let list = pptx::slide_parts(&pkg).unwrap();
            for (k, s) in pdeck.slides.iter().enumerate() {
                let what = format!("{name} round {round} slide {}", s.id);
                if round == 0 {
                    let one = pptx::read_slide(&parts, s.id).unwrap().unwrap();
                    same(&what, &deck.slides[k], &one);
                }
                same(&what, s, &pkg.slide(s.id).unwrap().unwrap());
                let look = pptx::morph_look(&pkg, &list[k].1).unwrap();
                assert_eq!(look.hidden, s.hidden, "{what}");
                assert_eq!(
                    look.morph,
                    s.timeline
                        .transition
                        .as_ref()
                        .is_some_and(|t| t.kind == "morph"),
                    "{what}"
                );
                if s.morph != timing::morph::Shapes::default() {
                    assert_eq!(look.shapes, s.morph, "{what}");
                }
                slides += 1;
            }
            // An edit: the first shape with text on each slide reworded.
            let mut ops = Vec::new();
            for s in &pdeck.slides {
                if let Some(sh) = s
                    .shapes
                    .iter()
                    .find(|x| x.has_text() && x.group.is_none() && x.elem == "sp")
                {
                    ops.push(json!({"op": "set_text", "shape": format!("{}/{}", s.id, sh.id), "text": "Changed words"}));
                }
            }
            // One at a time: a shape set_text refuses (a repeated id) is
            // left as it is.
            for op in ops {
                let mut p = pkg.clone();
                let mut cx = Cx::new(&mut p, &NoFiles, 7);
                if apply(&mut cx, &[op], None).is_ok() {
                    pkg = p;
                    edits += 1;
                }
            }
        }
        assert_eq!(
            pptx::read_slide(&parts, u32::MAX).unwrap().map(|s| s.id),
            None
        );
    }
    assert!(edits > 200, "{edits}");
    println!("{} decks, {slides} slides, {edits} edits", decks.len());
}

#[test]
fn a_call_out_of_time_is_refused_in_words_and_changes_nothing() {
    let bytes = crate::edit::testkit::corpus("paragraphs");
    let mut pkg = crate::edit::testkit::pkg_of(&bytes);
    let calls = std::cell::Cell::new(0);
    // In time for the first operation, late from the second on.
    let late = || {
        calls.set(calls.get() + 1);
        calls.get() > 1
    };
    let ops = [
        chimaera_plugin_api::serde_json::json!({"op": "hide_slide", "slide": 256}),
        chimaera_plugin_api::serde_json::json!({"op": "hide_slide", "slide": 257}),
    ];
    let err = {
        let mut cx = crate::edit::Cx::new(&mut pkg, &crate::edit::NoFiles, 7);
        cx.late = Some(&late);
        crate::edit::apply(&mut cx, &ops, None).unwrap_err()
    };
    assert!(
        err.contains("ran out of time after 1 of 2 operations") && err.contains("send fewer"),
        "{err}"
    );
}

// ---- formatting and appending ----

#[test]
fn format_text_stands_down_when_a_person_changed_the_text_or_its_look() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    let part = part_of(&pkg, 256);
    // A person inserts a paragraph: paragraph 2 is another one now.
    edit_part(
        &mut pkg,
        &part,
        "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>Second point</a:t>",
        "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>Inserted</a:t></a:r></a:p><a:p><a:r><a:rPr sz=\"2800\"/><a:t>Second point</a:t>",
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "format_text", "shape": "256/3", "paras": 2, "bold": true}]),
        &seen,
    )
    .unwrap();
    assert!(
        left(&a, 0).contains("its text changed since your last look"),
        "{}",
        left(&a, 0)
    );
    // A person gives a paragraph bullets: the look changed.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    edit_part(
        &mut pkg,
        &part,
        "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>Third",
        "<a:p><a:pPr><a:buNone/></a:pPr><a:r><a:rPr sz=\"2800\"/><a:t>Third",
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "format_text", "shape": "256/3", "bullets": "•"}]),
        &seen,
    )
    .unwrap();
    assert!(
        left(&a, 0).contains("its text formatting changed"),
        "{}",
        left(&a, 0)
    );
    // A shape the agent never saw.
    let a = agent(
        &mut pkg,
        json!([{"op": "format_text", "shape": "256/99", "bold": true}]),
        &seen,
    )
    .unwrap();
    assert!(
        left(&a, 0).contains("not in what you last read"),
        "{}",
        left(&a, 0)
    );
}

#[test]
fn an_append_stands_beside_a_persons_change_to_other_paragraphs() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    let part = part_of(&pkg, 256);
    edit_part(&mut pkg, &part, "Second point", "Second point (12 °C)");
    let a = agent(
        &mut pkg,
        json!([
            {"op": "set_text", "shape": "256/3", "para": 4, "text": "Fourth point"},
            {"op": "set_text", "shape": "256/3", "para": 1, "insert": true, "text": "Lead", "from": "First point"},
        ]),
        &seen,
    )
    .unwrap();
    ran(&a, 0);
    ran(&a, 1);
    let deck = pkg.deck().unwrap();
    assert_eq!(
        deck.slides[0].shape(3).unwrap().text(),
        "Lead\nFirst point\nSecond point (12 °C)\nThird point\nFourth point"
    );
    // A `from` that no longer holds: left out, saying what is there.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    edit_part(&mut pkg, &part, "Third point", "Third (edited)");
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": 3, "insert": true, "text": "x", "from": "Third point"}]),
        &seen,
    )
    .unwrap();
    assert!(left(&a, 0).contains("Third (edited)"), "{}", left(&a, 0));
    // Replacing a paragraph is still guarded by the whole text.
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": 1, "text": "x"}]),
        &seen,
    )
    .unwrap();
    assert!(left(&a, 0).contains("its text changed"), "{}", left(&a, 0));
}

fn body_text(pkg: &Pkg) -> String {
    let deck = pkg.deck().unwrap();
    deck.slides[0].shape(3).unwrap().text()
}

const SECOND: &str = "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>Second point</a:t></a:r></a:p>";

#[test]
fn an_insert_or_a_paragraph_set_by_number_is_checked_in_text_a_person_changed() {
    let part = {
        let pkg = pkg_of(&corpus("paragraphs"));
        part_of(&pkg, 256)
    };
    // (a) The person merges ¶2 and ¶3: the agent's insert before ¶3 would
    // land inside the merged paragraph's place.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    edit_part(
        &mut pkg,
        &part,
        "Second point</a:t></a:r></a:p><a:p><a:r><a:rPr sz=\"2800\"/><a:t>Third point",
        "Second point and third",
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": 3, "insert": true, "text": "New"}]),
        &seen,
    )
    .unwrap();
    assert!(left(&a, 0).contains("its text changed"), "{}", left(&a, 0));
    assert_eq!(body_text(&pkg), "First point\nSecond point and third");
    // "end" appends whatever the number of paragraphs is by then, also when
    // the text changed since the look (a person's edit, another agent's
    // append): it stands beside the change, as an append by number does.
    // Two sent against the same look stay in the order sent.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    edit_part(
        &mut pkg,
        &part,
        "Third point",
        "Third point, reworded by the person",
    );
    for text in ["Fourth", "Fifth"] {
        let a = agent(
            &mut pkg,
            json!([{"op": "set_text", "shape": "256/3", "para": "end", "insert": true, "text": text}]),
            &seen,
        )
        .unwrap();
        assert!(matches!(a.ends[0].1, End::Done(_)), "{:?}", a.ends[0].1);
    }
    assert!(
        body_text(&pkg).ends_with("Third point, reworded by the person\nFourth\nFifth"),
        "{}",
        body_text(&pkg)
    );
    let seen = snap(&pkg);
    let e = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": "end", "text": "x"}]),
        &seen,
    )
    .unwrap_err();
    assert!(
        e.contains("\"end\" appends new paragraphs: add \"insert\": true"),
        "{e}"
    );
    // (b) The person deletes ¶2: the agent's ¶3 is no longer one past the
    // last, and is not appended beside the old third line.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    edit_part(&mut pkg, &part, SECOND, "");
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": 3, "text": "New third"}]),
        &seen,
    )
    .unwrap();
    assert!(left(&a, 0).contains("its text changed"), "{}", left(&a, 0));
    // With `from`, the paragraph count says it.
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": 3, "text": "New third", "from": "Third point"}]),
        &seen,
    )
    .unwrap();
    assert_eq!(
        left(&a, 0),
        "slide 256 #3: it has 2 paragraphs now, you saw 3, so ¶3 is no paragraph to set: deck_read, then send it again"
    );
    assert_eq!(body_text(&pkg), "First point\nThird point");
    // A `from` that names the paragraph there now still lands.
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": 2, "text": "Last", "from": "Third point"}]),
        &seen,
    )
    .unwrap();
    ran(&a, 0);
    assert_eq!(body_text(&pkg), "First point\nLast");
}

#[test]
fn an_honest_append_lands_after_the_last_paragraph_now() {
    let part = {
        let pkg = pkg_of(&corpus("paragraphs"));
        part_of(&pkg, 256)
    };
    // The person deleted ¶2: the agent's append after the third it saw
    // still lands, at the end.
    for op in [
        json!({"op": "set_text", "shape": "256/3", "para": 4, "text": "Fourth"}),
        json!({"op": "set_text", "shape": "256/3", "para": 4, "insert": true, "text": "Fourth"}),
        json!({"op": "set_text", "shape": "256/3", "para": 4, "insert": true, "text": "Fourth", "from": "Third point"}),
    ] {
        let mut pkg = pkg_of(&corpus("paragraphs"));
        let seen = snap(&pkg);
        edit_part(&mut pkg, &part, SECOND, "");
        let a = agent(&mut pkg, json!([op.clone()]), &seen).unwrap();
        assert!(
            ran(&a, 0).line.contains("¶3 appended (3 paragraphs now)"),
            "{op}: {}",
            ran(&a, 0).line
        );
        assert_eq!(body_text(&pkg), "First point\nThird point\nFourth", "{op}");
    }
    // The person added a paragraph at the end: the agent's append goes
    // after it, not before it.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    edit_part(
        &mut pkg,
        &part,
        "Third point</a:t></a:r></a:p>",
        "Third point</a:t></a:r></a:p><a:p><a:r><a:rPr sz=\"2800\"/><a:t>Theirs</a:t></a:r></a:p>",
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": 4, "insert": true, "text": "Mine"}]),
        &seen,
    )
    .unwrap();
    ran(&a, 0);
    assert_eq!(
        body_text(&pkg),
        "First point\nSecond point\nThird point\nTheirs\nMine"
    );
    // A snapshot that counts no paragraphs (an older build's): no append,
    // the text must be as seen.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = as_old(&snap(&pkg));
    edit_part(&mut pkg, &part, SECOND, "");
    let a = agent(
        &mut pkg,
        json!([{"op": "set_text", "shape": "256/3", "para": 4, "insert": true, "text": "x"}]),
        &seen,
    )
    .unwrap();
    assert!(left(&a, 0).contains("its text changed"), "{}", left(&a, 0));
}

#[test]
fn the_change_report_names_the_paragraph_and_quotes_it_whole() {
    let pkg0 = pkg_of(&theme_sample("academic"));
    let seen = snap(&pkg0);
    let mut pkg = pkg_of(&theme_sample("academic"));
    let part = part_of(&pkg, 259);
    edit_part(
        &mut pkg,
        &part,
        "No delay in the flc-3 mutant: FLC is required",
        "No delay in the flc-3 mutant at 10 °C: FLC is required for the cool-night response",
    );
    let lines = snapshot::changes(&seen, &snap(&pkg));
    assert_eq!(
        lines,
        ["slide 259 #3 \"Text Placeholder 2\" ¶3 changed: now \"No delay in the flc-3 mutant at 10 °C: FLC is required for the cool-night response\""]
    );
    // Without paragraph hashes (an older look): the two texts around the
    // first difference.
    let mut old = seen.clone();
    for s in old.slides.iter_mut() {
        for x in s.shapes.iter_mut() {
            x.para_hashes = None;
        }
    }
    let lines = snapshot::changes(&old, &snap(&pkg));
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].starts_with("slide 259 #3 \"Text Placeholder 2\" text \""),
        "{}",
        lines[0]
    );
}

#[test]
fn one_inserted_or_removed_paragraph_is_one_line() {
    let before = snap(&pkg_of(&theme_sample("academic")));
    let mut pkg = pkg_of(&theme_sample("academic"));
    plain(
        &mut pkg,
        json!([{"op": "set_text", "shape": "259/3", "para": 2, "insert": true, "text": "A new second point"}]),
    );
    let after = snap(&pkg);
    let who = "slide 259 #3 \"Text Placeholder 2\"";
    assert_eq!(
        snapshot::changes(&before, &after),
        [format!("{who} ¶2 added: \"A new second point\"")]
    );
    assert_eq!(
        snapshot::changes(&after, &before),
        [format!("{who} ¶2 removed")]
    );
    // ¶2 reworded and a paragraph inserted after it: the middle only.
    let mut q = pkg_of(&theme_sample("academic"));
    plain(
        &mut q,
        json!([{"op": "set_text", "shape": "259/3", "para": 2, "text": "Reworded"},
               {"op": "set_text", "shape": "259/3", "para": 3, "insert": true, "text": "Inserted"}]),
    );
    assert_eq!(
        snapshot::changes(&before, &snap(&q)),
        [
            format!("{who} ¶2 changed: now \"Reworded\""),
            format!("{who} ¶3 added: \"Inserted\"")
        ]
    );
}

#[test]
fn a_formatting_change_is_one_line_naming_the_shape() {
    let before = snap(&pkg_of(&theme_sample("academic")));
    let line = "slide 259 #3 \"Text Placeholder 2\" text formatting changed (bullets, level, alignment, spacing or the look of its runs): deck_read shows it";
    for op in [
        json!({"op": "format_text", "shape": "259/3", "paras": 2, "bold": true}),
        json!({"op": "format_text", "shape": "259/3", "paras": 2, "align": "center"}),
        json!({"op": "format_text", "shape": "259/3", "paras": 2, "line_spacing": 1.5}),
        json!({"op": "format_text", "shape": "259/3", "paras": 2, "space_before": 12}),
    ] {
        let mut pkg = pkg_of(&theme_sample("academic"));
        plain(&mut pkg, json!([op.clone()]));
        assert_eq!(snapshot::changes(&before, &snap(&pkg)), [line], "{op}");
    }
    // A text change says the text, not the formatting too.
    let mut pkg = pkg_of(&theme_sample("academic"));
    plain(
        &mut pkg,
        json!([{"op": "format_text", "shape": "259/3", "paras": 2, "bold": true},
               {"op": "set_text", "shape": "259/3", "para": 3, "text": "Other"}]),
    );
    let all = snapshot::changes(&before, &snap(&pkg));
    assert_eq!(all.len(), 1, "{all:?}");
    assert!(all[0].contains("¶3 changed"), "{all:?}");
}

#[test]
fn a_persons_spacing_and_indents_are_guarded() {
    let part = |pkg: &Pkg| part_of(pkg, 256);
    // Line spacing on ¶3: the agent's line spacing stands down.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    let p = part(&pkg);
    edit_part(
        &mut pkg,
        &p,
        "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>Third",
        "<a:p><a:pPr><a:lnSpc><a:spcPct val=\"150000\"/></a:lnSpc></a:pPr><a:r><a:rPr sz=\"2800\"/><a:t>Third",
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "format_text", "shape": "256/3", "paras": 3, "line_spacing": 1.2}]),
        &seen,
    )
    .unwrap();
    assert!(
        left(&a, 0).contains("its text formatting changed"),
        "{}",
        left(&a, 0)
    );
    // A look stored before the field: no change, no conflict.
    let mut old = seen.clone();
    let now = snap(&pkg);
    for s in old.slides.iter_mut() {
        for x in s.shapes.iter_mut() {
            assert!(x.spacing.is_some());
            x.spacing = None;
        }
    }
    assert!(snapshot::changes(&old, &now).is_empty());
    for t in every_touch(&old) {
        assert_eq!(conflict(&old, &now, &t), None, "{t:?}");
    }
    // A custom hang on ¶3: the agent's "no bullets" stands down.
    for to in [" marL=\"457200\" indent=\"-228600\"", " indent=\"0\""] {
        let mut pkg = pkg_of(&corpus("paragraphs"));
        let seen = snap(&pkg);
        let p = part(&pkg);
        edit_part(
            &mut pkg,
            &p,
            "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>Third",
            &format!("<a:p><a:pPr{to}/><a:r><a:rPr sz=\"2800\"/><a:t>Third"),
        );
        let a = agent(
            &mut pkg,
            json!([{"op": "format_text", "shape": "256/3", "bullets": "none"}]),
            &seen,
        )
        .unwrap();
        assert!(
            left(&a, 0).contains("its text formatting changed"),
            "{to}: {}",
            left(&a, 0)
        );
    }
    // Space before and after as PowerPoint writes them, and the agent's
    // own equal spacing: one digest.
    let mut a = pkg_of(&corpus("paragraphs"));
    let p = part(&a);
    edit_part(
        &mut a,
        &p,
        "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>Third",
        "<a:p><a:pPr><a:spcBef><a:spcPts val=\"1200\"/></a:spcBef><a:spcAft><a:spcPts val=\"600\"/></a:spcAft></a:pPr><a:r><a:rPr sz=\"2800\"/><a:t>Third",
    );
    let mut b = pkg_of(&corpus("paragraphs"));
    plain(
        &mut b,
        json!([{"op": "format_text", "shape": "256/3", "paras": 3, "space_before": 12, "space_after": 6}]),
    );
    let (sa, sb) = (snap(&a), snap(&b));
    assert_eq!(
        sa.slides[0].shapes[1].spacing,
        sb.slides[0].shapes[1].spacing
    );
    assert_ne!(
        sa.slides[0].shapes[1].spacing,
        snap(&pkg_of(&corpus("paragraphs"))).slides[0].shapes[1].spacing
    );
}

fn theme_sample(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/themes/out/{name}-sample.pptx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// A link a person added, changed or took off in PowerPoint since the
/// agent's look is theirs: the operation on those words or that shape is
/// left out and says so, and the change report has a line.
#[test]
fn a_link_the_person_changed_is_kept() {
    let rel = |id: &str, to: &str| {
        format!("<Relationship Id=\"{id}\" Type=\"{HYPERLINK}\" Target=\"{to}\" TargetMode=\"External\"/></Relationships>")
    };
    // On words: a person links "Second point".
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let part = part_of(&pkg, 256);
    let rels_part = pptx::rels_name(&part);
    let seen = snap(&pkg);
    edit_part(
        &mut pkg,
        &rels_part,
        "</Relationships>",
        &rel("rId77", "https://person.example.org"),
    );
    edit_part(
        &mut pkg,
        &part,
        "<a:rPr sz=\"2800\"/><a:t>Second point",
        "<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"rId77\"/></a:rPr><a:t>Second point",
    );
    let now = snap(&pkg);
    let report = snapshot::changes(&seen, &now).join("\n");
    assert!(report.contains("links on its words changed"), "{report}");
    let a = agent(
        &mut pkg,
        json!([
            {"op": "format_text", "shape": "256/3", "link": "none"},
            {"op": "set_text", "shape": "256/3", "text": "x"},
            {"op": "set_link", "shape": "256/3", "link": "https://agent.example.org"}
        ]),
        &seen,
    )
    .unwrap();
    for i in [0, 1] {
        assert!(
            left(&a, i).contains(
                "a link on its words was added, changed or taken off since your last look"
            ),
            "{}",
            left(&a, i)
        );
    }
    // The shape's own link is another thing: set_link runs.
    ran(&a, 2);
    // The person's link target changed (same id): still theirs.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    edit_part(
        &mut pkg,
        &rels_part,
        "</Relationships>",
        &rel("rId77", "https://one.example.org"),
    );
    edit_part(
        &mut pkg,
        &part,
        "<a:rPr sz=\"2800\"/><a:t>Second point",
        "<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"rId77\"/></a:rPr><a:t>Second point",
    );
    let seen = snap(&pkg);
    edit_part(
        &mut pkg,
        &rels_part,
        "https://one.example.org",
        "https://two.example.org",
    );
    let a = agent(
        &mut pkg,
        json!([{"op": "format_text", "shape": "256/3", "paras": 1, "bold": true}]),
        &seen,
    )
    .unwrap();
    assert!(
        left(&a, 0).contains("a link on its words"),
        "{}",
        left(&a, 0)
    );
    // Taken off by the person: theirs too.
    let seen = snap(&pkg);
    edit_part(&mut pkg, &part, "<a:hlinkClick r:id=\"rId77\"/>", "");
    let a = agent(
        &mut pkg,
        json!([{"op": "format_text", "shape": "256/3", "paras": 2, "link": "https://agent.example.org"}]),
        &seen,
    )
    .unwrap();
    assert!(
        left(&a, 0).contains("a link on its words"),
        "{}",
        left(&a, 0)
    );
    // A link on the shape: set_link is left out, a text edit runs.
    let mut pkg = pkg_of(&corpus("objects"));
    let part = part_of(&pkg, 256);
    let rels_part = pptx::rels_name(&part);
    let seen = snap(&pkg);
    edit_part(
        &mut pkg,
        &rels_part,
        "</Relationships>",
        &rel("rId77", "mailto:p@example.org"),
    );
    edit_part(
        &mut pkg,
        &part,
        "<p:cNvPr id=\"2\" name=\"Pic\" descr=\"pptx-corpus-picture.png\"/>",
        "<p:cNvPr id=\"2\" name=\"Pic\" descr=\"pptx-corpus-picture.png\"><a:hlinkClick r:id=\"rId77\"/></p:cNvPr>",
    );
    let report = snapshot::changes(&seen, &snap(&pkg)).join("\n");
    assert!(report.contains("#2 \"Pic\" its link changed"), "{report}");
    let a = agent(
        &mut pkg,
        json!([
            {"op": "set_link", "shape": "256/2", "link": "none"},
            {"op": "rename", "shape": "256/2", "to": "Photo"}
        ]),
        &seen,
    )
    .unwrap();
    assert!(
        left(&a, 0).contains("its link was added, changed or taken off since your last look"),
        "{}",
        left(&a, 0)
    );
    ran(&a, 1);
    assert!(pkg
        .text(&part)
        .unwrap()
        .contains("<a:hlinkClick r:id=\"rId77\"/>"));
}

/// A run split or joined on a save is the same link: the guard sees no
/// change when PowerPoint writes one linked run as two.
#[test]
fn a_linked_run_split_in_two_is_no_change() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    plain(
        &mut pkg,
        json!([{"op": "format_text", "shape": "256/3", "paras": 2, "link": "https://example.org"}]),
    );
    let part = part_of(&pkg, 256);
    let seen = snap(&pkg);
    let x = pkg.text(&part).unwrap().to_string();
    let rid = rels(&pkg, &part)
        .unwrap()
        .into_iter()
        .find(|r| r.external)
        .unwrap()
        .id;
    let one = format!("<a:r><a:rPr sz=\"2800\"><a:hlinkClick r:id=\"{rid}\"/></a:rPr><a:t>Second point</a:t></a:r>");
    assert!(x.contains(&one), "{x}");
    let two = format!("<a:r><a:rPr lang=\"en-US\" sz=\"2800\" dirty=\"0\"><a:hlinkClick r:id=\"{rid}\"/></a:rPr><a:t>Second </a:t></a:r><a:r><a:rPr sz=\"2800\"><a:hlinkClick r:id=\"{rid}\"/></a:rPr><a:t>point</a:t></a:r>");
    edit_part(&mut pkg, &part, &one, &two);
    let now = snap(&pkg);
    assert!(
        snapshot::changes(&seen, &now).is_empty(),
        "{:?}",
        snapshot::changes(&seen, &now)
    );
    let s = &now.slides[0].shapes.iter().find(|s| s.id == 3).unwrap();
    let o = &seen.slides[0].shapes.iter().find(|s| s.id == 3).unwrap();
    assert_eq!(s.text_links, o.text_links);
}

/// `at` as a number means what its text means. It was read as text only, so
/// `"at": 1` was dropped without a word and the effect opened a new click.
#[test]
fn at_as_a_number_places_an_effect_like_its_text() {
    let line = |at: Value| -> String {
        let mut pkg = pkg_of(&corpus("paragraphs"));
        let seen = snap(&pkg);
        let a = agent(
            &mut pkg,
            json!([{"op": "add_effect", "slide": 256, "effect": "with: fade-in #2 0.5s", "at": at}]),
            &seen,
        )
        .unwrap();
        match &a.ends[0].1 {
            End::Done(d) => d.line.clone(),
            End::Left(w) => panic!("left out: {w}"),
        }
    };
    let (text, number, none) = (line(json!("1")), line(json!(1)), line(Value::Null));
    assert_eq!(text, number);
    assert!(text.contains("effect 1.2 added"), "{text}");
    assert_ne!(text, none, "no at: the effect joins the last step");
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = snap(&pkg);
    let e = agent(
        &mut pkg,
        json!([{"op": "add_effect", "slide": 256, "effect": "click: fade-in #2 0.5s", "at": [1]}]),
        &seen,
    )
    .unwrap_err();
    assert!(
        e.contains(
            "at: a click, as a number or text (2 or \"2\"), or a click's effect as text (\"2.1\")"
        ),
        "{e}"
    );
}

/// A number is a double: 2.10 arrives as 2.1, so a fractional `at` is
/// refused in words rather than read as another effect; a whole number
/// (2, or 2.0) is a click.
#[test]
fn at_as_a_fractional_number_is_refused_and_a_whole_one_is_a_click() {
    let run = |op: Value| -> Result<String, String> {
        let mut pkg = pkg_of(&corpus("paragraphs"));
        let seen = snap(&pkg);
        let a = agent(&mut pkg, json!([op]), &seen)?;
        match &a.ends[0].1 {
            End::Done(d) => Ok(d.line.clone()),
            End::Left(w) => Err(format!("left out: {w}")),
        }
    };
    let add = |at: Value| {
        run(json!({"op": "add_effect", "slide": 256, "effect": "with: fade-in #2 0.5s", "at": at}))
    };
    assert_eq!(add(json!(1.0)).unwrap(), add(json!("1")).unwrap());
    for at in [json!(2.10), json!(1.1)] {
        let e = add(at).unwrap_err();
        assert!(e.contains("a click's effect is text, like \"2.10\""), "{e}");
    }
    let e = add(json!(-1)).unwrap_err();
    assert!(e.contains("leave it out to add at the end"), "{e}");
    let remove = |at: Value| run(json!({"op": "remove_effect", "slide": 256, "at": at}));
    let e = remove(json!(1.10)).unwrap_err();
    assert!(e.contains("a click's effect is text"), "{e}");
    let e = run(json!({"op": "remove_effect", "slide": 256})).unwrap_err();
    assert!(
        e.contains("remove_effect needs at: the effect to remove, as text"),
        "{e}"
    );
    assert!(!e.contains("leave it out"), "{e}");
    let e = remove(json!(true)).unwrap_err();
    assert!(e.contains("at: the effect to remove"), "{e}");
}
