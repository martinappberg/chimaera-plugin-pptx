//! The shape operations on decks PowerPoint saved (the timing corpus) and
//! on the curated themes' sample decks.

use std::ops::Range;

use chimaera_plugin_api::serde_json::{json, Value};

use crate::edit::testkit::{corpus, pkg_of, written};
use crate::edit::{shapes_at, Cx, Done, Fail, Made, NoFiles, Pkg, ShapeRef};
use crate::pptx::{self, Deck};

fn theme(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/themes/out/{name}-sample.pptx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn run(pkg: &mut Pkg, op: &Value) -> Result<Done, Fail> {
    let mut cx = Cx::new(pkg, &NoFiles, 7);
    let f = match op["op"].as_str().unwrap() {
        "set_text" => super::set_text,
        "set_box" => super::set_box,
        "rename" => super::rename,
        "delete_shape" => super::delete_shape,
        "z_order" => super::z_order,
        "add_text" => super::add_text,
        "add_table" => super::add_table,
        o => panic!("{o}"),
    };
    crate::edit::check_keys(op)?;
    f(&mut cx, op)
}

fn bad(pkg: &mut Pkg, op: Value) -> String {
    let before = pkg.changes();
    match run(pkg, &op) {
        Err(Fail::Bad(s)) => {
            assert_eq!(pkg.changes(), before, "a refusal changed the package");
            s
        }
        other => panic!("{op}: expected Bad, got {other:?}"),
    }
}

fn gone(pkg: &mut Pkg, op: Value) -> String {
    match run(pkg, &op) {
        Err(Fail::Gone(s)) => s,
        other => panic!("{op}: expected Gone, got {other:?}"),
    }
}

fn part_of(pkg: &Pkg, slide: u32) -> String {
    crate::edit::slide_at(pkg, slide).unwrap().part
}

fn xml(pkg: &Pkg, slide: u32) -> String {
    pkg.text(&part_of(pkg, slide)).unwrap().to_string()
}

fn range_of(pkg: &Pkg, slide: u32, id: u32) -> Range<usize> {
    let part = part_of(pkg, slide);
    crate::edit::shape_at(
        &part,
        pkg.text(&part).unwrap(),
        &ShapeRef {
            slide,
            id,
            name: None,
            cid: None,
        },
    )
    .unwrap()
    .range
}

fn shape(deck: &Deck, slide: u32, id: u32) -> Option<pptx::Shape> {
    deck.slides
        .iter()
        .find(|s| s.id == slide)?
        .shapes
        .iter()
        .find(|s| s.id == id)
        .cloned()
}

/// The parts the edit changed, sorted.
fn changed(pkg: &Pkg) -> Vec<String> {
    let c = pkg.changes();
    assert!(c.added.is_empty() && c.removed.is_empty());
    let mut n: Vec<String> = c.replaced.into_iter().map(|(n, _)| n).collect();
    n.sort();
    n
}

/// Everything outside `r` (of `old`) is in `new` byte for byte.
fn same_outside(old: &str, new: &str, r: Range<usize>) {
    assert!(
        new.starts_with(&old[..r.start]),
        "bytes before the shape changed"
    );
    assert!(
        new.ends_with(&old[r.end..]),
        "bytes after the shape changed"
    );
}

// ---- set_text ----

#[test]
fn set_text_on_a_title_keeps_everything_else() {
    let mut pkg = pkg_of(&theme("academic"));
    let old = xml(&pkg, 257);
    let r = range_of(&pkg, 257, 2);
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "257/2", "text": "Agenda", "from": " Outline\n"}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 257 #2 \"Title 1\": text set, 1 paragraph");
    let deck = pkg.deck().unwrap();
    assert_eq!(shape(&deck, 257, 2).unwrap().text(), "Agenda");
    assert_eq!(changed(&pkg), vec!["ppt/slides/slide2.xml"]);
    same_outside(&old, &xml(&pkg, 257), r);
    // The paragraph's `a:pPr` stays; bodyPr and lstStyle stay.
    assert!(xml(&pkg, 257).contains("<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr/><a:r><a:t>Agenda</a:t></a:r></a:p></p:txBody>"));
}

#[test]
fn set_text_on_an_animated_body_with_fewer_and_more_paragraphs() {
    let bytes = corpus("paragraphs");
    // Fewer: the effect on ¶3 now points at nothing.
    let mut pkg = pkg_of(&bytes);
    let old = xml(&pkg, 256);
    let r = range_of(&pkg, 256, 3);
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/3", "text": "One\nTwo"}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 256 #3 \"Body\": text set, 2 paragraphs");
    assert_eq!(
        d.notes,
        vec!["effects on ¶3 now point at nothing: set_timeline to fix"]
    );
    assert_eq!(d.timelines, vec![256]);
    let s = shape(&pkg.deck().unwrap(), 256, 3).unwrap();
    assert_eq!(s.text(), "One\nTwo");
    assert!(s.paras.iter().all(|p| p.runs[0].size == 28.0));
    same_outside(&old, &xml(&pkg, 256), r);
    assert_eq!(changed(&pkg), vec!["ppt/slides/slide1.xml"]);
    // More: the new ones take the last paragraph's formatting and levels.
    let mut pkg = pkg_of(&bytes);
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/3", "text": [
            "A", {"text": "B", "level": 1}, "C", "D", {"text": "E", "level": 2}
        ]}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 256 #3 \"Body\": text set, 5 paragraphs");
    // The build plays ¶1-3 one by one: ¶4-5 are in none of its effects.
    assert_eq!(d.notes.len(), 1, "{:?}", d.notes);
    assert!(
        d.notes[0].contains("the new ¶4-5 are in no effect of the build"),
        "{:?}",
        d.notes
    );
    assert_eq!(d.timelines, vec![256]);
    let s = shape(&pkg.deck().unwrap(), 256, 3).unwrap();
    assert_eq!(s.text(), "A\nB\nC\nD\nE");
    assert_eq!(
        s.paras.iter().map(|p| p.level).collect::<Vec<_>>(),
        vec![0, 1, 0, 0, 2]
    );
    assert!(s.paras.iter().all(|p| p.runs[0].size == 28.0));
    // Timing is untouched.
    let x = xml(&pkg, 256);
    assert_eq!(
        x[x.find("<p:timing>").unwrap()..],
        xml(&pkg_of(&bytes), 256)[xml(&pkg_of(&bytes), 256).find("<p:timing>").unwrap()..]
    );
}

#[test]
fn set_text_on_one_paragraph_and_the_from_check() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/3", "para": 2, "text": "Middle", "from": "Second point"}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 256 #3 \"Body\": ¶2 set");
    assert_eq!(
        shape(&pkg.deck().unwrap(), 256, 3).unwrap().text(),
        "First point\nMiddle\nThird point"
    );
    let g = gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 2, "text": "x", "from": "Second point"}),
    );
    assert!(g.contains("\"Middle\""), "{g}");
    let g = gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": "x", "from": "First point"}),
    );
    assert!(g.contains("First point / Middle / Third point"), "{g}");
    gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 5, "text": "x"}),
    );
    let b = bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 1, "text": "a\nb"}),
    );
    assert!(b.contains("one paragraph"), "{b}");
    bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 0, "text": "a"}),
    );
    bad(&mut pkg, json!({"op": "set_text", "shape": "256/3"}));
    bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": []}),
    );
    bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": [{"text": "a", "level": 9}]}),
    );
    gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/99", "text": "a"}),
    );
    gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "999/3", "text": "a"}),
    );
}

#[test]
fn set_text_in_a_table_cell() {
    let mut pkg = pkg_of(&corpus("objects"));
    let old = xml(&pkg, 256);
    let r = range_of(&pkg, 256, 3);
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/3", "cell": [2, 3], "text": "x < y", "from": "r2c3"}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 256 #3 \"Table\": cell 2,3 set, 1 paragraph");
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:p><a:r><a:t>x &lt; y</a:t></a:r></a:p>"));
    assert!(!x.contains("r2c3"));
    same_outside(&old, &x, r);
    pkg.deck().unwrap();
    gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "cell": [3, 1], "text": "a"}),
    );
    gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "cell": [1, 1], "text": "a", "from": "zzz"}),
    );
    let b = bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": "a"}),
    );
    assert!(b.contains("give `cell`"), "{b}");
    bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "cell": [0, 1], "text": "a"}),
    );
    let b = bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/9", "cell": [1, 1], "text": "a"}),
    );
    assert!(b.contains("not a table"), "{b}");
}

#[test]
fn set_text_refuses_what_holds_no_text() {
    let mut pkg = pkg_of(&corpus("objects"));
    for (id, word) in [
        (2, "a picture"),
        (4, "a chart"),
        (5, "a group"),
        (8, "a connector"),
    ] {
        let b = bad(
            &mut pkg,
            json!({"op": "set_text", "shape": format!("256/{id}"), "text": "a"}),
        );
        assert!(b.contains(word), "{b}");
    }
    // A shape in a group takes text.
    run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/6", "text": "Left"}),
    )
    .unwrap();
    let s = shape(&pkg.deck().unwrap(), 256, 6).unwrap();
    assert_eq!(s.text(), "Left");
    // Its paragraph had no run: the run takes its end properties.
    assert!(xml(&pkg, 256).contains(
        "<a:p><a:pPr algn=\"ctr\"/><a:r><a:rPr/><a:t>Left</a:t></a:r><a:endParaRPr/></a:p>"
    ));
}

#[test]
fn set_text_notes_fields_and_breaks() {
    let mut pkg = pkg_of(&theme("academic"));
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "257/5", "text": "7"}),
    )
    .unwrap();
    assert_eq!(
        d.notes,
        vec!["1 field was (\"slidenum\") replaced by plain text"]
    );
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "273/9", "text": "Week 0: sow"}),
    )
    .unwrap();
    assert!(
        d.notes[0].starts_with("1 line break was replaced"),
        "{:?}",
        d.notes
    );
    let s = shape(&pkg.deck().unwrap(), 273, 9).unwrap();
    assert_eq!(s.text(), "Week 0: sow");
    // The first run's properties carried over.
    assert_eq!(s.paras[0].runs[0].size, 22.0);
    assert!(s.paras[0].runs[0].bold);
}

#[test]
fn set_text_gives_a_placeholder_without_text_a_body() {
    let mut pkg = pkg_of(&theme("academic"));
    // Take the title's text body away, as a script might leave it.
    let part = part_of(&pkg, 257);
    let x = xml(&pkg, 257);
    let from = x.find("<p:txBody>").unwrap();
    let to = x.find("</p:txBody>").unwrap() + "</p:txBody>".len();
    let cut = format!("{}{}", &x[..from], &x[to..]);
    pkg.set(&part, cut.clone().into_bytes()).unwrap();
    run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "257/2", "text": "Back"}),
    )
    .unwrap();
    assert!(xml(&pkg, 257).contains("<p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Back</a:t></a:r></a:p></p:txBody></p:sp>"));
    assert_eq!(shape(&pkg.deck().unwrap(), 257, 2).unwrap().text(), "Back");
}

/// A hyperlink on the runs of 256/3's ¶2 and ¶3 (`paragraphs`), and its
/// relationship.
pub(super) fn linked_paras(pkg: &mut Pkg) {
    let part = part_of(pkg, 256);
    let mut x = xml(pkg, 256);
    for p in ["Second point", "Third point"] {
        x = x.replacen(
            &format!("<a:rPr sz=\"2800\"/><a:t>{p}"),
            &format!("<a:rPr sz=\"2800\"><a:hlinkClick r:id=\"rId9\"/><a:hlinkMouseOver r:id=\"rId9\"/></a:rPr><a:t>{p}"),
            1,
        );
    }
    pkg.set(&part, x.into_bytes()).unwrap();
    let rels = "ppt/slides/_rels/slide1.xml.rels";
    let r = pkg.text(rels).unwrap().replacen(
        "</Relationships>",
        "<Relationship Id=\"rId9\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"https://example.com/\" TargetMode=\"External\"/></Relationships>",
        1,
    );
    pkg.set(rels, r.into_bytes()).unwrap();
}

#[test]
fn a_new_paragraph_takes_its_neighbours_look_but_not_its_link() {
    let link = "<a:hlinkClick r:id=\"rId9\"/>";
    for op in [
        json!({"op": "set_text", "shape": "256/3", "para": 4, "text": "Next"}),
        json!({"op": "set_text", "shape": "256/3", "para": 4, "insert": true, "text": "Next\nLast"}),
        json!({"op": "set_text", "shape": "256/3", "para": 3, "insert": true, "text": "Next"}),
        json!({"op": "set_text", "shape": "256/3", "text": "One\nTwo\nThree\nNext"}),
    ] {
        let mut pkg = pkg_of(&corpus("paragraphs"));
        linked_paras(&mut pkg);
        let keeps = op["para"].is_number();
        run(&mut pkg, &op).unwrap();
        let x = xml(&pkg, 256);
        // The paragraphs that had the link keep it (a whole-shape set_text
        // rewrites ¶2 and ¶3 from themselves); a new one, written from a
        // linked one, has none, its size kept.
        assert_eq!(x.matches(link).count(), 2, "{op}: {x}");
        assert_eq!(x.matches("hlinkMouseOver").count(), 2, "{op}: {x}");
        assert!(
            x.contains("<a:rPr sz=\"2800\"></a:rPr><a:t>Next</a:t>"),
            "{op}: {x}"
        );
        let s = shape(&pkg.deck().unwrap(), 256, 3).unwrap();
        assert!(s.paras.iter().all(|p| p.runs[0].size == 28.0));
        if keeps {
            assert!(s.text().contains("Third point"), "{op}");
        }
    }
}

#[test]
fn a_paragraph_number_past_any_paragraph_is_refused_the_same_on_every_target() {
    // 2^32 + 1: ¶1 on a 32-bit target, were it cast.
    let big = 4_294_967_297u64;
    let mut pkg = pkg_of(&corpus("paragraphs"));
    for op in [
        json!({"op": "set_text", "shape": "256/3", "para": big, "text": "x"}),
        json!({"op": "set_text", "shape": "256/3", "para": big, "insert": true, "text": "x"}),
        json!({"op": "set_text", "shape": "256/3", "para": big, "text": "x", "from": "First point"}),
    ] {
        let b = bad(&mut pkg, op);
        assert!(b.contains("at most 10000"), "{b}");
    }
    let mut pkg = pkg_of(&corpus("objects"));
    for cell in [json!([big, 1]), json!([1, big])] {
        bad(
            &mut pkg,
            json!({"op": "set_text", "shape": "256/3", "cell": cell, "text": "x"}),
        );
    }
    // Through `apply`, a refusal of the whole call (with a look or not).
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let seen = crate::snapshot::Snapshot::of(&pkg.deck().unwrap(), "s");
    let ops = [json!({"op": "set_text", "shape": "256/3", "para": big, "text": "x"})];
    for look in [false, true] {
        let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
        let e = crate::edit::apply(&mut cx, &ops, look.then_some((&seen, &seen))).unwrap_err();
        assert!(e.contains("at most 10000"), "{e}");
    }
}

/// 256/2's text replaced by one empty paragraph, as an empty placeholder
/// holds it.
fn emptied_title(pkg: &mut Pkg) {
    let part = part_of(pkg, 256);
    let x = xml(pkg, 256).replacen(
        "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>Builds by paragraph</a:t></a:r></a:p>",
        "<a:p><a:endParaRPr sz=\"2800\" dirty=\"0\"/></a:p>",
        1,
    );
    pkg.set(&part, x.into_bytes()).unwrap();
}

#[test]
fn text_added_to_a_single_empty_paragraph_replaces_it() {
    for (op, line) in [
        (
            json!({"op": "set_text", "shape": "256/2", "para": 2, "text": "Hello"}),
            "slide 256 #2 \"Title\": ¶1 appended (1 paragraph now)",
        ),
        (
            json!({"op": "set_text", "shape": "256/2", "para": 1, "insert": true, "text": "Hello"}),
            "slide 256 #2 \"Title\": ¶1 appended (1 paragraph now)",
        ),
        (
            json!({"op": "set_text", "shape": "256/2", "para": 2, "insert": true, "text": ["Hello", {"text": "World", "bold": true}]}),
            "slide 256 #2 \"Title\": ¶1-2 appended (2 paragraphs now)",
        ),
    ] {
        let mut pkg = pkg_of(&corpus("paragraphs"));
        emptied_title(&mut pkg);
        let d = run(&mut pkg, &op).unwrap();
        assert!(d.line.starts_with(line), "{op}: {}", d.line);
        let s = shape(&pkg.deck().unwrap(), 256, 2).unwrap();
        let want = if op["text"].is_array() {
            "Hello\nWorld"
        } else {
            "Hello"
        };
        assert_eq!(s.text(), want, "{op}");
        // The empty paragraph's size is the new text's.
        assert!(s.paras.iter().all(|p| p.runs[0].size == 28.0), "{op}");
        if op["text"].is_array() {
            assert!(s.paras[1].runs[0].bold && !s.paras[0].runs[0].bold);
        }
    }
    // A paragraph that is not empty stays beside what is added.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/2", "para": 2, "text": "Hello"}),
    )
    .unwrap();
    assert_eq!(
        shape(&pkg.deck().unwrap(), 256, 2).unwrap().text(),
        "Builds by paragraph\nHello"
    );
}

#[test]
fn an_append_to_a_shape_built_by_paragraph_says_how_to_build_it() {
    for op in [
        json!({"op": "set_text", "shape": "256/3", "para": 4, "text": "Fourth point"}),
        json!({"op": "set_text", "shape": "256/3", "para": 4, "insert": true, "text": "Fourth point"}),
    ] {
        let mut pkg = pkg_of(&corpus("paragraphs"));
        let d = run(&mut pkg, &op).unwrap();
        assert_eq!(d.timelines, vec![256], "{op}");
        assert_eq!(d.notes.len(), 1, "{:?}", d.notes);
        let note = &d.notes[0];
        assert!(
            note.starts_with("slide 256 #3 \"Body\" is built paragraph by paragraph, and the new ¶4 is in no effect of the build: it shows from the start. Add it to the build with add_effect {\"slide\": 256, \"effect\": \""),
            "{note}"
        );
        // The add_effect it gives runs and builds ¶4 like ¶3.
        let call = note.split_once("add_effect ").unwrap().1;
        let mut add: Value = chimaera_plugin_api::serde_json::from_str(call).unwrap();
        assert!(add["effect"].as_str().unwrap().contains("#3 ¶4"), "{note}");
        add["op"] = json!("add_effect");
        let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
        crate::edit::apply(&mut cx, &[add], None).unwrap();
        let tl = &pkg
            .deck()
            .unwrap()
            .slides
            .iter()
            .find(|s| s.id == 256)
            .unwrap()
            .timeline
            .clone();
        let fourth = tl
            .effects()
            .filter(|(_, e)| e.target == Some(crate::timing::Target::Paras("3".into(), 3, 3)));
        assert_eq!(fourth.count(), 1);
    }
    // An insert in the middle says what moved instead; a shape not built
    // by paragraph gets no note.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/3", "para": 2, "insert": true, "text": "x"}),
    )
    .unwrap();
    assert!(
        d.notes
            .iter()
            .all(|n| !n.contains("no effect of the build")),
        "{:?}",
        d.notes
    );
    let d = run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/2", "para": 2, "text": "x"}),
    )
    .unwrap();
    assert!(d.notes.is_empty(), "{:?}", d.notes);
}

// ---- set_box ----

#[test]
fn set_box_gives_an_inheriting_placeholder_its_own_box() {
    let mut pkg = pkg_of(&theme("academic"));
    let was = shape(&pkg.deck().unwrap(), 257, 2).unwrap().rect.unwrap();
    let old = xml(&pkg, 257);
    let r = range_of(&pkg, 257, 2);
    let d = run(
        &mut pkg,
        &json!({"op": "set_box", "shape": "257/2", "x": 1.5}),
    )
    .unwrap();
    let now = shape(&pkg.deck().unwrap(), 257, 2).unwrap().rect.unwrap();
    assert_eq!(now.x, 1_371_600);
    assert_eq!((now.y, now.w, now.h), (was.y, was.w, was.h));
    assert_eq!(
        d.line,
        format!(
            "slide 257 #2 \"Title 1\": box now 1.5,{} {}×{}in",
            crate::read::inches(was.y),
            crate::read::inches(was.w),
            crate::read::inches(was.h)
        )
    );
    assert!(xml(&pkg, 257).contains(&format!(
        "<p:spPr><a:xfrm><a:off x=\"1371600\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm></p:spPr>",
        was.y, was.w, was.h
    )));
    same_outside(&old, &xml(&pkg, 257), r);
    assert_eq!(changed(&pkg), vec!["ppt/slides/slide2.xml"]);
}

#[test]
fn set_box_on_a_rotated_shape_a_group_and_refusals() {
    let mut pkg = pkg_of(&corpus("objects"));
    let old = xml(&pkg, 256);
    let r = range_of(&pkg, 256, 9);
    let d = run(
        &mut pkg,
        &json!({"op": "set_box", "shape": "256/9", "w": 3, "rot": -15}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 256 #9 \"Rotated\": box now 8.6,4.6 3×1.4in, rotated 345°"
    );
    let s = shape(&pkg.deck().unwrap(), 256, 9).unwrap();
    assert_eq!((s.rect.unwrap().w, s.rot), (2_743_200, 20_700_000));
    same_outside(&old, &xml(&pkg, 256), r);
    run(
        &mut pkg,
        &json!({"op": "set_box", "shape": "256/9", "rot": 0}),
    )
    .unwrap();
    assert!(xml(&pkg, 256).contains("<a:xfrm><a:off x=\"7863840\""));
    // A group moves with its children's frame (chOff, chExt) as it was.
    run(
        &mut pkg,
        &json!({"op": "set_box", "shape": "256/5", "y": 4.5}),
    )
    .unwrap();
    assert!(xml(&pkg, 256).contains("<a:off x=\"548640\" y=\"4114800\"/><a:ext cx=\"2743200\" cy=\"2011680\"/><a:chOff x=\"548640\" y=\"3840480\"/>"));
    pkg.deck().unwrap();
    let b = bad(&mut pkg, json!({"op": "set_box", "shape": "256/6", "x": 1}));
    assert!(b.contains("in group #5"), "{b}");
    bad(
        &mut pkg,
        json!({"op": "set_box", "shape": "256/3", "rot": 10}),
    );
    bad(&mut pkg, json!({"op": "set_box", "shape": "256/9"}));
    bad(&mut pkg, json!({"op": "set_box", "shape": "256/9", "w": 0}));
    bad(
        &mut pkg,
        json!({"op": "set_box", "shape": "256/9", "h": -1}),
    );
    bad(
        &mut pkg,
        json!({"op": "set_box", "shape": "256/9", "x": "left"}),
    );
    // A table frame moves (`p:xfrm`).
    run(
        &mut pkg,
        &json!({"op": "set_box", "shape": "256/3", "x": 4}),
    )
    .unwrap();
    assert!(xml(&pkg, 256).contains("<p:xfrm><a:off x=\"3657600\" y=\"914400\"/>"));
}

// ---- rename ----

#[test]
fn rename_sets_the_name_only() {
    let mut pkg = pkg_of(&corpus("objects"));
    let old = xml(&pkg, 256);
    let d = run(
        &mut pkg,
        &json!({"op": "rename", "shape": "256/2", "to": "Photo & map"}),
    )
    .unwrap();
    assert_eq!(d.line, "slide 256 #2 \"Pic\": renamed \"Photo & map\"");
    assert_eq!(
        shape(&pkg.deck().unwrap(), 256, 2).unwrap().name,
        "Photo & map"
    );
    let new = xml(&pkg, 256);
    assert_eq!(new, old.replace("name=\"Pic\"", "name=\"Photo &amp; map\""));
    assert_eq!(changed(&pkg), vec!["ppt/slides/slide1.xml"]);
    let d = run(
        &mut pkg,
        &json!({"op": "rename", "shape": "256/2", "to": "Photo & map"}),
    )
    .unwrap();
    assert!(d.line.ends_with("nothing changed"));
    bad(
        &mut pkg,
        json!({"op": "rename", "shape": "256/2", "to": ""}),
    );
    bad(
        &mut pkg,
        json!({"op": "rename", "shape": "256/2", "to": "a\nb"}),
    );
    bad(
        &mut pkg,
        json!({"op": "rename", "shape": "256/2", "to": "x".repeat(256)}),
    );
    bad(&mut pkg, json!({"op": "rename", "shape": "256/2"}));
    gone(
        &mut pkg,
        json!({"op": "rename", "shape": "256/2", "name": "Pic", "to": "Again"}),
    );
}

// ---- delete_shape ----

#[test]
fn delete_a_picture_drops_its_relationship() {
    let mut pkg = pkg_of(&corpus("objects"));
    let d = run(&mut pkg, &json!({"op": "delete_shape", "shape": "256/2"})).unwrap();
    assert_eq!(d.line, "slide 256 #2 \"Pic\" deleted");
    assert!(shape(&pkg.deck().unwrap(), 256, 2).is_none());
    assert_eq!(
        changed(&pkg),
        vec!["ppt/slides/_rels/slide1.xml.rels", "ppt/slides/slide1.xml"]
    );
    let rels = crate::edit::rels(&pkg, "ppt/slides/slide1.xml").unwrap();
    assert!(rels.iter().all(|r| r.id != "rId2"));
    assert!(rels.iter().any(|r| r.id == "rId3"));
    // The picture's bytes stay in the package.
    assert!(pkg.has("ppt/media/image1.png"));
    // A picture nothing animates: no timeline writer needed.
    let mut pkg = pkg_of(&theme("academic"));
    let old = xml(&pkg, 269);
    let r = range_of(&pkg, 269, 5);
    let d = run(&mut pkg, &json!({"op": "delete_shape", "shape": "269/5"})).unwrap();
    assert_eq!(d.line, "slide 269 #5 \"Picture 4\" deleted");
    assert_eq!(
        changed(&pkg),
        vec![
            "ppt/slides/_rels/slide14.xml.rels",
            "ppt/slides/slide14.xml"
        ]
    );
    assert_eq!(
        xml(&pkg, 269),
        format!("{}{}", &old[..r.start], &old[r.end..])
    );
    let rels = crate::edit::rels(&pkg, "ppt/slides/slide14.xml").unwrap();
    assert_eq!(rels.len(), 1);
    assert!(shape(&pkg.deck().unwrap(), 269, 5).is_none());
}

#[test]
fn delete_a_group_takes_its_children() {
    let mut pkg = pkg_of(&corpus("objects"));
    let before = effects(&pkg.deck().unwrap(), 256);
    let d = run(&mut pkg, &json!({"op": "delete_shape", "shape": "256/5"})).unwrap();
    assert_eq!(
        d.line,
        "slide 256 #5 \"Group\" deleted, with the 2 shapes in it"
    );
    let deck = pkg.deck().unwrap();
    for id in [5, 6, 7] {
        assert!(shape(&deck, 256, id).is_none());
    }
    assert!(shape(&deck, 256, 8).is_some());
    assert_eq!(changed(&pkg), vec!["ppt/slides/slide1.xml"]);
    // The group's effects went with it; the rest of the timeline stays.
    assert_eq!(d.timelines, vec![256]);
    assert_eq!(effects(&deck, 256), without(&before, &["5", "6", "7"]));
    assert!(before.len() > effects(&deck, 256).len());
    // A shape in a group that nothing animates: the writer is not called.
    let mut pkg = pkg_of(&corpus("objects"));
    let d = run(&mut pkg, &json!({"op": "delete_shape", "shape": "256/7"})).unwrap();
    assert_eq!(d.line, "slide 256 #7 \"Group right\" deleted");
    assert!(d.timelines.is_empty());
    assert!(shape(&pkg.deck().unwrap(), 256, 6).is_some());
    // A placeholder may go too.
    let mut pkg = pkg_of(&theme("academic"));
    run(&mut pkg, &json!({"op": "delete_shape", "shape": "257/3"})).unwrap();
    assert!(shape(&pkg.deck().unwrap(), 257, 3).is_none());
}

/// A slide's effects as what they do and to what (triggers and starts
/// shift when a click's first effect goes, so they are left out).
type Eff = (
    Option<String>,
    i64,
    i64,
    String,
    Option<crate::timing::Target>,
    Option<i64>,
);

fn effects(deck: &Deck, slide: u32) -> Vec<Eff> {
    deck.slides
        .iter()
        .find(|s| s.id == slide)
        .unwrap()
        .timeline
        .effects()
        .map(|(_, e)| {
            (
                e.class.clone(),
                e.preset,
                e.subtype,
                e.name.clone(),
                e.target.clone(),
                e.dur,
            )
        })
        .collect()
}

fn without(all: &[Eff], spids: &[&str]) -> Vec<Eff> {
    all.iter()
        .filter(|e| !e.4.as_ref().is_some_and(|t| spids.contains(&t.spid())))
        .cloned()
        .collect()
}

#[test]
fn delete_an_animated_shape_goes_through_the_timeline_writer() {
    // The only animated shape of the slide: the timing goes with it.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    assert!(!effects(&pkg.deck().unwrap(), 256).is_empty());
    let d = run(&mut pkg, &json!({"op": "delete_shape", "shape": "256/3"})).unwrap();
    assert_eq!(
        d.notes,
        vec!["its effects were taken off the slide's timeline"]
    );
    assert_eq!(d.timelines, vec![256]);
    assert!(!xml(&pkg, 256).contains("<p:timing>"));
    let deck = pkg.deck().unwrap();
    assert!(shape(&deck, 256, 3).is_none());
    assert!(effects(&deck, 256).is_empty());
    assert_eq!(changed(&pkg), vec!["ppt/slides/slide1.xml"]);
    // One animated shape among several: its effects go, the others' stay
    // as they were, in order.
    let mut pkg = pkg_of(&corpus("entrances"));
    let deck = pkg.deck().unwrap();
    let sid = deck.slides[0].id;
    let before = effects(&deck, sid);
    assert!(before
        .iter()
        .any(|e| e.4.as_ref().is_some_and(|t| t.spid() == "3")));
    let d = run(
        &mut pkg,
        &json!({"op": "delete_shape", "shape": format!("{sid}/3")}),
    )
    .unwrap();
    assert_eq!(d.timelines, vec![sid]);
    let after = pkg.deck().unwrap();
    assert!(shape(&after, sid, 3).is_none());
    let left = effects(&after, sid);
    assert_eq!(left, without(&before, &["3"]));
    assert!(!left.is_empty());
    assert!(!xml(&pkg, sid).contains("spid=\"3\""));
    // A shape nothing animates leaves the timing alone.
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let old = xml(&pkg, 256);
    let d = run(&mut pkg, &json!({"op": "delete_shape", "shape": "256/2"})).unwrap();
    assert!(d.timelines.is_empty());
    let t = |x: &str| x[x.find("<p:timing>").unwrap()..].to_string();
    assert_eq!(t(&xml(&pkg, 256)), t(&old));
}

// ---- z_order ----

fn order(pkg: &Pkg, slide: u32) -> Vec<u32> {
    let part = part_of(pkg, slide);
    shapes_at(&part, pkg.text(&part).unwrap())
        .unwrap()
        .iter()
        .map(|s| s.id)
        .collect()
}

#[test]
fn z_order_moves_within_the_parent() {
    let mut pkg = pkg_of(&corpus("objects"));
    assert_eq!(order(&pkg, 256), vec![2, 3, 4, 5, 6, 7, 8, 9]);
    let d = run(
        &mut pkg,
        &json!({"op": "z_order", "shape": "256/3", "to": "front"}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 256 #3 \"Table\": brought to the front on the slide"
    );
    assert_eq!(order(&pkg, 256), vec![2, 4, 5, 6, 7, 8, 9, 3]);
    let deck = pkg.deck().unwrap();
    let ids: Vec<u32> = deck.slides[0].shapes.iter().map(|s| s.id).collect();
    assert_eq!(ids, vec![2, 4, 5, 6, 7, 8, 9, 3]);
    assert_eq!(changed(&pkg), vec!["ppt/slides/slide1.xml"]);
    run(
        &mut pkg,
        &json!({"op": "z_order", "shape": "256/3", "to": "back"}),
    )
    .unwrap();
    assert_eq!(order(&pkg, 256), vec![3, 2, 4, 5, 6, 7, 8, 9]);
    let d = run(
        &mut pkg,
        &json!({"op": "z_order", "shape": "256/3", "to": "forward"}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 256 #3 \"Table\": brought forward, now in front of #2 \"Pic\""
    );
    assert_eq!(order(&pkg, 256), vec![2, 3, 4, 5, 6, 7, 8, 9]);
    run(
        &mut pkg,
        &json!({"op": "z_order", "shape": "256/3", "to": "backward"}),
    )
    .unwrap();
    assert_eq!(order(&pkg, 256), vec![3, 2, 4, 5, 6, 7, 8, 9]);
    // In a group: among its children only.
    run(
        &mut pkg,
        &json!({"op": "z_order", "shape": "256/6", "to": "forward"}),
    )
    .unwrap();
    assert_eq!(order(&pkg, 256), vec![3, 2, 4, 5, 7, 6, 8, 9]);
    let before = xml(&pkg, 256);
    let d = run(
        &mut pkg,
        &json!({"op": "z_order", "shape": "256/6", "to": "front"}),
    )
    .unwrap();
    assert!(d.line.ends_with("nothing changed"), "{}", d.line);
    let d = run(
        &mut pkg,
        &json!({"op": "z_order", "shape": "256/3", "to": "backward"}),
    )
    .unwrap();
    assert!(d.line.contains("already behind"), "{}", d.line);
    assert_eq!(xml(&pkg, 256), before);
    bad(
        &mut pkg,
        json!({"op": "z_order", "shape": "256/3", "to": "top"}),
    );
    pkg.deck().unwrap();
}

// ---- add_text ----

#[test]
fn add_text_makes_a_text_box_as_powerpoint_does() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let old = xml(&pkg, 256);
    let d = run(
        &mut pkg,
        &json!({"op": "add_text", "slide": 256, "box": {"x": 1, "y": 6, "w": 5, "h": 0.6},
                "text": ["Source: field data", {"text": "n = 96", "level": 1}, ""],
                "size": 14, "bold": true, "italic": true, "color": "#1f4e79", "align": "right"}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 256 #4 \"TextBox 3\" added: text box at 1,6 5×0.6in, 3 paragraphs"
    );
    assert_eq!(d.made, Some(Made::Shape { slide: 256, id: 4 }));
    let s = shape(&pkg.deck().unwrap(), 256, 4).unwrap();
    assert_eq!(s.text(), "Source: field data\nn = 96\n");
    assert_eq!(s.rect.unwrap().w, 4_572_000);
    assert_eq!(s.paras[1].level, 1);
    let r = &s.paras[0].runs[0];
    assert!(r.bold && r.size == 14.0);
    assert_eq!(r.color, Some(pptx::Rgb(0x1f, 0x4e, 0x79)));
    let new = xml(&pkg, 256);
    // Appended last in the tree, nothing else moved.
    let tail = old.find("</p:spTree>").unwrap();
    assert!(new.starts_with(&old[..tail]));
    assert!(new.ends_with(&old[tail..]));
    assert!(new.contains("<p:cNvSpPr txBox=\"1\"/>"));
    assert!(new.contains("<a:pPr lvl=\"1\" algn=\"r\"/><a:r><a:rPr sz=\"1400\" b=\"1\" i=\"1\"><a:solidFill><a:srgbClr val=\"1F4E79\"/></a:solidFill></a:rPr><a:t>n = 96</a:t>"));
    assert_eq!(changed(&pkg), vec!["ppt/slides/slide1.xml"]);
    // Plain, named.
    let d = run(
        &mut pkg,
        &json!({"op": "add_text", "slide": "256", "box": {"x": 1, "y": 1, "w": 2, "h": 1}, "text": "Hi", "name": "Label"}),
    )
    .unwrap();
    assert!(d.line.starts_with("slide 256 #5 \"Label\" added"));
    let box_ = json!({"x": 1, "y": 1, "w": 2, "h": 1});
    for extra in [
        json!({"size": 0}),
        json!({"size": 401}),
        json!({"color": "red"}),
        json!({"color": "12345"}),
        json!({"align": "middle"}),
        json!({"bold": "yes"}),
        json!({"name": ""}),
    ] {
        let mut op = json!({"op": "add_text", "slide": 256, "box": box_, "text": "x"});
        for (k, v) in extra.as_object().unwrap() {
            op[k] = v.clone();
        }
        bad(&mut pkg, op);
    }
    bad(
        &mut pkg,
        json!({"op": "add_text", "slide": 256, "text": "x"}),
    );
    bad(
        &mut pkg,
        json!({"op": "add_text", "slide": 256, "box": {"x": 1, "y": 1, "w": 0, "h": 1}, "text": "x"}),
    );
    gone(
        &mut pkg,
        json!({"op": "add_text", "slide": 9, "box": box_, "text": "x"}),
    );
}

// ---- add_table ----

#[test]
fn add_table_makes_an_even_table() {
    let mut pkg = pkg_of(&corpus("objects"));
    let d = run(
        &mut pkg,
        &json!({"op": "add_table", "slide": 256, "box": {"x": 1, "y": 1, "w": 6, "h": 2},
                "rows": [["Condition", "Plants", "Days"], ["Warm", 96], ["Cool & dry", "96", "a\nb"]]}),
    )
    .unwrap();
    assert_eq!(
        d.line,
        "slide 256 #10 \"Table 9\" added: table, 3 rows × 3 columns at 1,1 6×2in, header row"
    );
    assert_eq!(d.made, Some(Made::Shape { slide: 256, id: 10 }));
    let deck = pkg.deck().unwrap();
    let s = shape(&deck, 256, 10).unwrap();
    assert_eq!(s.frame, Some("table"));
    let x = xml(&pkg, 256);
    let at = x.find("name=\"Table 9\"").unwrap();
    let t = &x[at..];
    assert!(t.contains("<a:tblPr firstRow=\"1\" bandRow=\"1\"><a:tableStyleId>{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}</a:tableStyleId>"));
    assert_eq!(t.matches("<a:tr ").count(), 3);
    assert_eq!(t.matches("<a:tc>").count(), 9);
    let widths: i64 = t
        .match_indices("<a:gridCol w=\"")
        .map(|(i, m)| {
            let v = &t[i + m.len()..];
            v[..v.find('"').unwrap()].parse::<i64>().unwrap()
        })
        .sum();
    assert_eq!(widths, 5_486_400);
    let heights: i64 = t
        .match_indices("<a:tr h=\"")
        .map(|(i, m)| {
            let v = &t[i + m.len()..];
            v[..v.find('"').unwrap()].parse::<i64>().unwrap()
        })
        .sum();
    assert_eq!(heights, 1_828_800);
    assert!(t.contains("<a:t>Cool &amp; dry</a:t>"));
    assert!(t.contains("<a:p><a:r><a:t>a</a:t></a:r></a:p><a:p><a:r><a:t>b</a:t></a:r></a:p>"));
    // The padded cell is empty.
    assert!(t.contains("<a:p><a:endParaRPr/></a:p>"));
    // Its cells take set_text.
    run(
        &mut pkg,
        &json!({"op": "set_text", "shape": "256/10", "cell": [2, 3], "text": "31", "from": ""}),
    )
    .unwrap();
    // No header.
    let d = run(
        &mut pkg,
        &json!({"op": "add_table", "slide": 256, "box": {"x": 1, "y": 4, "w": 3, "h": 1},
                "rows": [["a"]], "header": false, "name": "Key"}),
    )
    .unwrap();
    assert!(d
        .line
        .starts_with("slide 256 #11 \"Key\" added: table, 1 row × 1 column"));
    assert!(xml(&pkg, 256).contains("<a:tblPr bandRow=\"1\">"));
    pkg.deck().unwrap();
    let box_ = json!({"x": 1, "y": 1, "w": 6, "h": 2});
    bad(
        &mut pkg,
        json!({"op": "add_table", "slide": 256, "box": box_, "rows": []}),
    );
    bad(
        &mut pkg,
        json!({"op": "add_table", "slide": 256, "box": box_, "rows": [[]]}),
    );
    bad(
        &mut pkg,
        json!({"op": "add_table", "slide": 256, "box": box_, "rows": vec![json!(["a"]); 51]}),
    );
    bad(
        &mut pkg,
        json!({"op": "add_table", "slide": 256, "box": box_, "rows": [vec!["a"; 21]]}),
    );
    bad(
        &mut pkg,
        json!({"op": "add_table", "slide": 256, "box": box_, "rows": [["x".repeat(2001)]]}),
    );
    bad(
        &mut pkg,
        json!({"op": "add_table", "slide": 256, "box": box_, "rows": [[{"a": 1}]]}),
    );
    bad(
        &mut pkg,
        json!({"op": "add_table", "slide": 256, "box": box_, "rows": [["a"]], "header": 1}),
    );
}

// ---- decks for PowerPoint's acceptance run ----

/// Writes `a3-shapes-<case>.pptx` and `a3-shapes.json` into `$A3_OUT`.
#[test]
#[ignore]
fn accept_shapes_decks() {
    let Ok(out) = std::env::var("A3_OUT") else {
        eprintln!("A3_OUT is not set: nothing written");
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let sources: Vec<(&str, Vec<u8>)> = vec![
        ("academic-sample", theme("academic")),
        ("paragraphs", corpus("paragraphs")),
        ("objects", corpus("objects")),
    ];
    let src = |n: &str| sources.iter().find(|(k, _)| *k == n).unwrap().1.clone();
    let from_name = |n: &str| {
        if n.ends_with("-sample") {
            format!("themes/out/{n}.pptx")
        } else {
            format!("tests/fixtures/timing/decks/{n}.pptx")
        }
    };
    let cases: Vec<(&str, &str, &str, Value)> = vec![
        ("text-title", "academic-sample", "a title's text replaced", json!([
            {"op": "set_text", "shape": "257/2", "text": "Agenda for today"}])),
        ("text-fewer", "paragraphs", "an animated bulleted body cut from 3 to 2 paragraphs (the ¶3 effect then points at nothing: expect PowerPoint to drop or repair it)", json!([
            {"op": "set_text", "shape": "256/3", "text": "One\nTwo"}])),
        ("text-more", "paragraphs", "an animated bulleted body grown from 3 to 5 paragraphs, levels 0-2", json!([
            {"op": "set_text", "shape": "256/3", "text": ["A", {"text": "B", "level": 1}, "C", "D", {"text": "E", "level": 2}]}])),
        ("text-para", "paragraphs", "one paragraph of an animated body replaced", json!([
            {"op": "set_text", "shape": "256/3", "para": 2, "text": "Middle point"}])),
        ("text-cell", "objects", "a table cell's text", json!([
            {"op": "set_text", "shape": "256/3", "cell": [2, 3], "text": "x < y & z"}])),
        ("text-breaks", "academic-sample", "a text box with a line break and a slide-number field replaced", json!([
            {"op": "set_text", "shape": "273/9", "text": "Week 0: sow"},
            {"op": "set_text", "shape": "257/5", "text": "7"}])),
        ("box-placeholder", "academic-sample", "a title placeholder that inherits its box given its own, moved right and narrowed", json!([
            {"op": "set_box", "shape": "257/2", "x": 2, "w": 8}])),
        ("box-rotated", "objects", "a rotated shape widened and turned to 345°; the group moved down", json!([
            {"op": "set_box", "shape": "256/9", "w": 3, "rot": -15},
            {"op": "set_box", "shape": "256/5", "y": 4.5}])),
        ("rename", "objects", "the picture renamed \"Photo & map\"", json!([
            {"op": "rename", "shape": "256/2", "to": "Photo & map"}])),
        ("delete-plain", "academic-sample", "a picture nothing animates deleted (its image relationship dropped, the image part kept)", json!([
            {"op": "delete_shape", "shape": "269/5"}])),
        ("delete-animated", "paragraphs", "an animated body deleted, its effects with it", json!([
            {"op": "delete_shape", "shape": "256/3"}])),
        ("delete-group", "objects", "an animated group of two shapes deleted, its effects with it", json!([
            {"op": "delete_shape", "shape": "256/5"}])),
        ("delete-placeholder", "academic-sample", "a body placeholder deleted", json!([
            {"op": "delete_shape", "shape": "257/3"}])),
        ("zorder", "objects", "the table brought to the front; a group child brought forward", json!([
            {"op": "z_order", "shape": "256/3", "to": "front"},
            {"op": "z_order", "shape": "256/6", "to": "forward"},
            {"op": "z_order", "shape": "256/9", "to": "back"}])),
        ("textbox", "paragraphs", "text boxes: every option, and a plain one", json!([
            {"op": "add_text", "slide": 256, "box": {"x": 1, "y": 5.6, "w": 6, "h": 1},
             "text": ["Source: field data", {"text": "n = 96", "level": 1}, ""],
             "size": 14, "bold": true, "italic": true, "color": "1F4E79", "align": "right"},
            {"op": "add_text", "slide": 257, "box": {"x": 8, "y": 6, "w": 4, "h": 0.8}, "text": "Plain", "name": "Note"},
            {"op": "add_text", "slide": 258, "box": {"x": 1, "y": 6, "w": 4, "h": 0.8}, "text": "Centred", "align": "center", "size": 20.5}])),
        ("table-header", "paragraphs", "a 3×3 table with a header row (one short row padded)", json!([
            {"op": "add_table", "slide": 259, "box": {"x": 1, "y": 1.5, "w": 8, "h": 2.4},
             "rows": [["Condition", "Plants", "Days"], ["Warm", 96], ["Cool & dry", "96", "two\nlines"]]}])),
        ("table-plain", "academic-sample", "a 2×4 table without a header row", json!([
            {"op": "add_table", "slide": 271, "box": {"x": 1, "y": 4.5, "w": 10, "h": 1.2},
             "rows": [["a", "b", "c", "d"], ["1", "2", "3", "4"]], "header": false}])),
    ];
    let mut list = Vec::new();
    for (case, from, what, ops) in cases {
        let bytes = src(from);
        let mut pkg = pkg_of(&bytes);
        {
            let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
            for op in ops.as_array().unwrap() {
                let name = op["op"].as_str().unwrap();
                let f = match name {
                    "set_text" => super::set_text,
                    "set_box" => super::set_box,
                    "rename" => super::rename,
                    "delete_shape" => super::delete_shape,
                    "z_order" => super::z_order,
                    "add_text" => super::add_text,
                    _ => super::add_table,
                };
                match f(&mut cx, op) {
                    Ok(d) => {
                        cx.made.push(d.made);
                    }
                    Err(e) => panic!("{case}: {e:?}"),
                }
            }
        }
        pkg.deck().unwrap();
        let deck = format!("a3-shapes-{case}.pptx");
        std::fs::write(
            format!("{out}/{deck}"),
            written(&bytes, &pkg, &|_| Vec::new()),
        )
        .unwrap();
        list.push(json!({"deck": deck, "from": from_name(from), "what": what, "ops": ops}));
    }
    std::fs::write(
        format!("{out}/a3-shapes.json"),
        chimaera_plugin_api::serde_json::to_string_pretty(&Value::Array(list)).unwrap(),
    )
    .unwrap();
}
