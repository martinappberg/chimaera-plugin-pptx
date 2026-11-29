//! `deck_icons` and `add_icon` on the fixture pack (`crates/icons/tests/
//! data/fixture`, drawn for the tests, CC0) and real corpus decks.
//! `SVGR_OUT=<folder>` also writes the edited decks there for the check in
//! real PowerPoint.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chimaera_plugin_api::serde_json::{json, Value};

use super::*;
use crate::edit::testkit::{corpus, pkg_of, written};
use crate::edit::{Applied, End, Files, Pkg};

/// Packs in folders on disk, some of them not installed, with files a test
/// replaces.
#[derive(Default)]
struct Fake {
    /// pack id -> (name, installed, current, download size)
    packs: Vec<(String, String, bool, bool, u64)>,
    replaced: BTreeMap<String, Vec<u8>>,
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("crates/icons/tests/data/fixture")
}

impl Fake {
    fn fixture() -> Fake {
        Fake {
            packs: vec![
                ("fixture".into(), "Fixture".into(), true, true, 9_000),
                (
                    "bioicons".into(),
                    "Bioicons".into(),
                    false,
                    false,
                    67_140_812,
                ),
                ("lucide".into(), "Lucide".into(), true, false, 786_022),
            ],
            ..Fake::default()
        }
    }

    fn with(mut self, path: &str, bytes: &[u8]) -> Fake {
        self.replaced.insert(path.into(), bytes.to_vec());
        self
    }

    /// The fixture with every licence requiring credit.
    fn crediting() -> Fake {
        let text = std::fs::read_to_string(fixture_dir().join("pack.json")).unwrap();
        let mut v: Value = chimaera_plugin_api::serde_json::from_str(&text).unwrap();
        for l in v["licences"].as_array_mut().unwrap() {
            l["attribution"] = json!(true);
        }
        Fake::fixture().with("pack.json", v.to_string().as_bytes())
    }
}

impl Packs for Fake {
    fn state(&self) -> Value {
        let packs: Vec<Value> = self
            .packs
            .iter()
            .map(|(id, name, installed, current, size)| {
                json!({"pack": id, "name": name, "version": "1.0.0", "installing": false,
                       "installed": if *installed { json!({"version": "1.0.0", "bytes": 1}) } else { Value::Null },
                       "current": current, "download": {"host": "example.org", "size": size}})
            })
            .collect();
        json!({"tool": "icons", "declared": true, "kind": "data", "packs": packs})
    }
    fn read(&self, pack: &str, path: &str, max: usize) -> Result<Vec<u8>, String> {
        if pack != "fixture" {
            return Err(format!("{pack} is not installed"));
        }
        let b = match self.replaced.get(path) {
            Some(b) => b.clone(),
            None => std::fs::read(fixture_dir().join(path))
                .map_err(|_| format!("{path}: no such file"))?,
        };
        if b.len() > max {
            return Err(format!("{path} is larger than {max} bytes"));
        }
        Ok(b)
    }
}

/// Workspace files: none; icons through the fake packs.
struct IconFiles<'a>(&'a Fake);

impl Files for IconFiles<'_> {
    fn stat(&self, path: &str) -> Result<(u64, u64), String> {
        Err(format!("{path}: no such file"))
    }
    fn read(&self, path: &str, _: u64, _: u32) -> Result<Vec<u8>, String> {
        Err(format!("{path}: no such file"))
    }
    fn fallback(&self, _: &str) -> Option<(Bytes, Vec<u8>)> {
        None
    }
    fn icon(&self, set: &str, id: &str, style: Option<&str>) -> Result<IconFile, String> {
        icon_file(self.0, set, id, style)
    }
}

fn run(pkg: &mut Pkg, f: &Fake, ops: Value) -> Result<Applied, String> {
    let files = IconFiles(f);
    let mut cx = Cx::new(pkg, &files, 7);
    edit::apply(&mut cx, ops.as_array().unwrap(), None)
}

fn done(a: &Applied, i: usize) -> &Done {
    match &a.ends[i].1 {
        End::Done(d) => d,
        End::Left(w) => panic!("left out: {w}"),
    }
}

fn first_slide(pkg: &Pkg) -> (u32, String) {
    let s = edit::slide_list(pkg).unwrap();
    (s[0].id, s[0].part.clone())
}

fn keep(name: &str, original: &[u8], pkg: &Pkg) {
    let bytes = written(original, pkg, &|b| match b {
        Bytes::Mem(v) => v.clone(),
        other => panic!("no file for {other:?} here"),
    });
    pkg_of(&bytes).deck().unwrap();
    if let Some(dir) = std::env::var_os("SVGR_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            std::path::Path::new(&dir).join(format!("svgr-{name}.pptx")),
            bytes,
        )
        .unwrap();
    }
}

#[test]
fn a_search_answers_with_numbered_hits_a_sheet_and_what_is_not_installed() {
    let f = Fake::fixture();
    let got = find(&f, &json!({"query": "dna"}));
    assert!(!got.error, "{}", got.text);
    assert!(got.text.starts_with("Icons for \"dna\" in Fixture (1 found), numbered as in the picture:\n{sheet}1. fixture/dna"), "{}", got.text);
    assert!(
        got.text
            .contains("· Fixture · CC0-1.0 · credit not required: dna icon: Fixture 1.0.0"),
        "{}",
        got.text
    );
    // an icon with more than one style lists them, the set's default first
    let heart = find(&f, &json!({"query": "heart", "limit": 1}));
    assert!(
        heart
            .text
            .contains("1. fixture/heart \"heart\" · Fixture · CC0-1.0 · styles: regular, bold · "),
        "{}",
        heart.text
    );
    assert!(got.text.contains("\"icon\": \"fixture/dna\""));
    assert!(got.text.contains("Not installed: Lucide (general line icons, 0.8 MB, installed in an older version: needs its update); Bioicons (science drawings in colour: cells, animals, lab equipment, 67 MB)."), "{}", got.text);
    assert!(got
        .text
        .contains("this extension cannot download one itself"));
    let png = got.sheet.expect("a contact sheet");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    // several hits, in the reference's order, a missed word said
    let many = find(&f, &json!({"query": "mouse pointer", "limit": 5}));
    assert!(
        many.text.contains("1. fixture/mouse-pointer")
            && many
                .text
                .contains("2. fixture/mouse \"mouse\" (without pointer)"),
        "{}",
        many.text
    );
    let none = find(&f, &json!({"query": "zeppelin"}));
    assert!(
        none.text
            .starts_with("No icon for \"zeppelin\" in Fixture."),
        "{}",
        none.text
    );
    assert!(none.sheet.is_none() && !none.error);
}

#[test]
fn with_no_pack_installed_the_answer_says_who_installs_one() {
    let mut f = Fake::fixture();
    for p in &mut f.packs {
        p.2 = false;
        p.3 = false;
    }
    let got = find(&f, &json!({"query": "dna"}));
    assert!(!got.error);
    assert!(
        got.text.starts_with(
            "No icon pack is installed yet, so there is nothing to search. Not installed: "
        ),
        "{}",
        got.text
    );
    assert!(got.text.contains(
        "A pack is installed by the person, from the PowerPoint extension's card in Plugins"
    ));
    // a host without the data tool at all
    let old = Fake::default();
    assert!(find(&old, &json!({"query": "dna"})).error);
    // one pack asked for that is not installed, and one that does not exist
    let f = Fake::fixture();
    assert!(find(&f, &json!({"query": "dna", "set": "bioicons"}))
        .text
        .starts_with("The Bioicons icon pack is not installed."));
    assert!(find(&f, &json!({"query": "dna", "set": "nope"})).error);
    assert!(find(&f, &json!({"query": " "}))
        .text
        .starts_with("Give `query`"));
}

#[test]
fn an_icon_goes_on_as_shapes_in_the_themes_colour() {
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, part) = first_slide(&pkg);
    let f = Fake::fixture();
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "add_icon", "slide": slide, "icon": "fixture/dna", "box": {"x": 1, "y": 1, "w": 1.5, "h": 1.5}},
            {"op": "add_icon", "slide": slide, "icon": "fixture/heart", "style": "bold", "color": "#C00000", "name": "Heart", "box": {"x": 3, "y": 1, "w": 1.5, "h": 1.5}}
        ]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(
        d.line.contains(
            "\"dna\": icon fixture/dna (Fixture) added as 4 native shapes at 1,1 1.5×1.5in"
        ),
        "{}",
        d.line
    );
    assert!(d.notes.iter().any(|n| n.starts_with("CC0-1.0: no credit required; its line, if you credit anyway: ")), "{:?}", d.notes);
    let xml = pkg.text(&part).unwrap();
    assert!(
        xml.contains("<a:schemeClr val=\"tx1\"/>"),
        "the theme's text colour"
    );
    assert!(
        xml.contains("descr=\"Icon fixture/dna: dna. "),
        "{}",
        &xml[xml.find("descr=").unwrap_or(0)..][..200.min(xml.len())]
    );
    assert!(done(&a, 1).line.contains("\"Heart\": icon fixture/heart"));
    assert!(xml.contains("C00000"));
    assert!(pkg.changes().added.is_empty(), "shapes need no media part");
    // deck_read names the icon on its line
    let deck = pkg.deck().unwrap();
    let inv =
        crate::read::inventory(deck.slides.iter().find(|s| s.id == slide).unwrap()).join("\n");
    assert!(
        inv.contains("\"dna\" group") && inv.contains(" icon:fixture/dna"),
        "{inv}"
    );
    assert!(inv.contains(" icon:fixture/heart"), "{inv}");
    // the alt text names the icon again
    assert_eq!(
        alt_icon("Icon fixture/dna: dna. dna icon: Fixture 1.0.0"),
        Some("fixture/dna")
    );
    assert_eq!(alt_icon("A photo of a dog"), None);
    keep("icons-shapes", &original, &pkg);
}

#[test]
fn a_required_credit_goes_into_the_notes_once() {
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, _) = first_slide(&pkg);
    let f = Fake::crediting();
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "add_icon", "slide": slide, "icon": "fixture/microbe", "box": {"x": 1, "y": 1, "w": 1, "h": 1}},
            {"op": "add_icon", "slide": slide, "icon": "fixture/microbe", "box": {"x": 3, "y": 1, "w": 1, "h": 1}},
            {"op": "add_icon", "slide": slide, "icon": "fixture/dna", "box": {"x": 5, "y": 1, "w": 1, "h": 1}}
        ]),
    )
    .unwrap();
    let first = done(&a, 0).notes.join(" | ");
    assert!(
        first.contains("credit (CC0-1.0 requires it) added to the slide's notes: "),
        "{first}"
    );
    assert!(done(&a, 1)
        .notes
        .iter()
        .any(|n| n == "its credit line is already in the slide's notes"));
    let deck = pkg.deck().unwrap();
    let notes = &deck.slides.iter().find(|s| s.id == slide).unwrap().notes;
    assert_eq!(
        notes.matches("Microbe icon by A. Tester").count(),
        1,
        "{notes}"
    );
    assert!(notes.contains("dna icon"), "{notes}");
    keep("icons-credit", &original, &pkg);
}

/// The notes a person wrote are longer than the deck model keeps (4,000
/// characters) and have paragraphs: the credit is one paragraph more, and
/// not one byte of theirs changes.
#[test]
fn the_credit_is_added_after_long_notes_without_rewriting_them() {
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, _) = first_slide(&pkg);
    let f = Fake::crediting();
    let long = "word ".repeat(1000);
    run(
        &mut pkg,
        &f,
        json!([{"op": "set_notes", "slide": slide, "text": ["First point", long.trim(), "THE LAST LINE"]}]),
    )
    .unwrap();
    let part = pkg
        .names()
        .find(|n| n.contains("notesSlides/") && n.ends_with(".xml"))
        .unwrap()
        .clone();
    let before = pkg.text(&part).unwrap().to_string();
    let a = run(
        &mut pkg,
        &f,
        json!([
            {"op": "add_icon", "slide": slide, "icon": "fixture/microbe", "box": {"x": 1, "y": 1, "w": 1, "h": 1}},
            {"op": "add_icon", "slide": slide, "icon": "fixture/microbe", "box": {"x": 3, "y": 1, "w": 1, "h": 1}}
        ]),
    )
    .unwrap();
    assert!(done(&a, 0)
        .notes
        .join(" ")
        .contains("added to the slide's notes"));
    assert!(done(&a, 1)
        .notes
        .iter()
        .any(|n| n == "its credit line is already in the slide's notes"));
    let after = pkg.text(&part).unwrap().to_string();
    let cut = before.rfind("</a:p>").unwrap() + "</a:p>".len();
    assert_eq!(&after[..cut], &before[..cut], "what was there is unchanged");
    assert_eq!(&after[after.len() - (before.len() - cut)..], &before[cut..]);
    let added = &after[cut..after.len() - (before.len() - cut)];
    assert_eq!(
        added.matches("<a:p>").count() + added.matches("<a:p ").count(),
        1,
        "{added}"
    );
    assert!(added.contains("Microbe icon by A. Tester"), "{added}");
    assert_eq!(after.matches("Microbe icon by A. Tester").count(), 1);
    assert!(after.contains("THE LAST LINE"));
}

#[test]
fn an_icon_shapes_would_lose_goes_on_as_an_svg_picture() {
    let glow = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><filter id="f"><feGaussianBlur stdDeviation="1" result="b"/><feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="b"/></feMerge></filter><circle cx="12" cy="12" r="7" fill="#7a3" filter="url(#f)"/></svg>"##;
    let original = corpus("objects");
    let mut pkg = pkg_of(&original);
    let (slide, part) = first_slide(&pkg);
    let f = Fake::fixture().with("svg/regular/virus.svg", glow.as_bytes());
    let a = run(
        &mut pkg,
        &f,
        json!([{"op": "add_icon", "slide": slide, "icon": "fixture/virus", "box": {"x": 1, "y": 1, "w": 2, "h": 2}}]),
    )
    .unwrap();
    let d = done(&a, 0);
    assert!(d.line.contains("added as an SVG picture"), "{}", d.line);
    assert_eq!(d.notes[0], "kept as a picture, not shapes: native shapes would drop glow filter (blur + merge) dropped");
    let xml = pkg.text(&part).unwrap();
    assert!(xml.contains("svgBlip"));
    let c = pkg.changes();
    let mut media: Vec<&str> = c
        .added
        .iter()
        .map(|(n, _)| n.as_str())
        .filter(|n| n.starts_with("ppt/media/"))
        .collect();
    media.sort_unstable();
    assert_eq!(media.len(), 2, "{media:?}");
    assert!(media.iter().any(|m| m.ends_with(".png")) && media.iter().any(|m| m.ends_with(".svg")));
    let png = c
        .added
        .iter()
        .find(|(n, _)| n.ends_with(".png"))
        .map(|(_, b)| b.clone())
        .unwrap();
    let Bytes::Mem(png) = png else {
        panic!("the PNG is drawn here")
    };
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    keep("icons-picture", &original, &pkg);
}

#[test]
fn wrong_icons_are_refused_in_words() {
    let original = corpus("objects");
    let slide = first_slide(&pkg_of(&original)).0;
    let f = Fake::fixture();
    let fails = |op: Value| -> String {
        let mut pkg = pkg_of(&original);
        run(&mut pkg, &f, json!([op])).unwrap_err()
    };
    let b = json!({"x": 1, "y": 1, "w": 1, "h": 1});
    assert!(
        fails(json!({"op": "add_icon", "slide": slide, "icon": "dna", "box": b}))
            .contains("like \"lucide/dna\"")
    );
    assert!(
        fails(json!({"op": "add_icon", "slide": slide, "icon": "fixture/zeppelin", "box": b}))
            .contains("Fixture has no icon \"zeppelin\"")
    );
    assert!(
        fails(json!({"op": "add_icon", "slide": slide, "icon": "bioicons/dna", "box": b}))
            .contains("the Bioicons icon pack is not installed: ask the person")
    );
    assert!(
        fails(json!({"op": "add_icon", "slide": slide, "icon": "lucide/dna", "box": b}))
            .contains("not installed in the version this extension reads")
    );
    assert!(
        fails(json!({"op": "add_icon", "slide": slide, "icon": "tabler/dna", "box": b}))
            .contains("there is no icon pack \"tabler\"")
    );
    assert!(fails(json!({"op": "add_icon", "slide": slide, "icon": "fixture/heart", "style": "thin", "box": b})).contains("its styles are regular, bold"));
    assert!(
        fails(json!({"op": "add_icon", "slide": slide, "icon": "fixture/dna"})).contains("box")
    );
    assert!(fails(
        json!({"op": "add_icon", "slide": slide, "icon": "fixture/dna", "color": "mauve", "box": b})
    )
    .contains("theme colour"));
}

#[test]
fn a_pack_that_lies_is_refused_not_trusted() {
    // an index naming a path outside svg/, and one that is not JSON
    let bad = Fake::fixture().with("index.json", b"{\"v\":1,\"set\":\"fixture\"");
    let got = find(&bad, &json!({"query": "dna"}));
    assert!(
        got.error && got.text.contains("does not read"),
        "{}",
        got.text
    );
    let huge = Fake::fixture().with("svg/regular/dna.svg", &vec![b'x'; 3 << 20]);
    let e = icon_file(&huge, "fixture", "dna", None).unwrap_err();
    assert!(e.contains("could not be read from its pack"), "{e}");
    // an SVG that is not one still gets a cell on the sheet (a placeholder), not a failure
    let junk = Fake::fixture().with("svg/regular/dna.svg", b"<html/>");
    assert!(find(&junk, &json!({"query": "dna"})).sheet.is_some());
}
