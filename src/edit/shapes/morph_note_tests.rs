//! The note a Morph pair an edit breaks gets, on the corpus's Morph decks
//! and on a `morph_from` copy.

use chimaera_plugin_api::serde_json::{json, Value};

use crate::edit::testkit::{corpus, pkg_of};
use crate::edit::{self, slide_list, Applied, Cx, Done, End, NoFiles, Pkg};

fn run(pkg: &mut Pkg, ops: Value) -> Applied {
    let mut cx = Cx::new(pkg, &NoFiles, 7);
    edit::apply(&mut cx, ops.as_array().unwrap(), None).unwrap()
}

fn done(a: &Applied, i: usize) -> &Done {
    match &a.ends[i].1 {
        End::Done(d) => d,
        End::Left(w) => panic!("left out: {w}"),
    }
}

fn ids(pkg: &Pkg) -> Vec<u32> {
    slide_list(pkg).unwrap().iter().map(|s| s.id).collect()
}

fn morph_notes(d: &Done) -> Vec<&String> {
    d.notes.iter().filter(|n| n.contains("Morph")).collect()
}

#[test]
fn rewording_a_plain_shape_on_a_morph_slide_says_it_fades() {
    let mut pkg = pkg_of(&corpus("morph"));
    let s = ids(&pkg);
    // Slide 2 is a Morph from slide 1; its #2 "Box" pairs by its words.
    let a = run(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{}/2", s[1]), "text": "Crate"}]),
    );
    let n = morph_notes(done(&a, 0));
    assert_eq!(
        n,
        vec![&format!(
            "across the Morph with slide {}, #2 no longer pairs (its words changed): it fades. To morph it, give it and its partner the same !! name: {{\"op\": \"rename\", \"shape\": \"{}/2\", \"to\": \"!!Box\"}} on both slides",
            s[0], s[1]
        )]
    );
    // Nothing was renamed: the name is the agent's to give.
    let deck = pkg.deck().unwrap();
    let sh = deck.slides[1].shapes.iter().find(|x| x.id == 2).unwrap();
    assert_eq!(sh.name, "Box");
}

#[test]
fn rewording_the_slide_before_a_morph_says_it_too() {
    let mut pkg = pkg_of(&corpus("morph"));
    let s = ids(&pkg);
    let a = run(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{}/3", s[0]), "text": "Spot"}]),
    );
    let n = morph_notes(done(&a, 0));
    assert_eq!(n.len(), 1, "{n:?}");
    assert!(
        n[0].starts_with(&format!(
            "across the Morph with slide {}, #3 no longer pairs (its words changed)",
            s[1]
        )),
        "{}",
        n[0]
    );
}

#[test]
fn a_bang_name_or_the_same_words_keep_the_pair_and_say_nothing() {
    let mut pkg = pkg_of(&corpus("morph"));
    let s = ids(&pkg);
    let a = run(
        &mut pkg,
        json!([
            {"op": "set_text", "shape": format!("{}/5", s[1]), "text": "Hero, reworded"},
            {"op": "set_text", "shape": format!("{}/2", s[1]), "text": "Box"},
            {"op": "format_text", "shape": format!("{}/3", s[1]), "bold": true},
        ]),
    );
    for i in 0..3 {
        assert!(morph_notes(done(&a, i)).is_empty(), "{:?}", done(&a, i));
    }
}

#[test]
fn a_shape_that_did_not_pair_gets_no_note() {
    let mut pkg = pkg_of(&corpus("morph"));
    let s = ids(&pkg);
    // Slide 3's "Label" has other words than slide 2's: it fades already.
    let a = run(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{}/2", s[2]), "text": "Delta"}]),
    );
    assert!(morph_notes(done(&a, 0)).is_empty());
}

#[test]
fn appending_a_paragraph_breaks_the_pair_too() {
    let mut pkg = pkg_of(&corpus("morph-pairs"));
    let s = ids(&pkg);
    // Slide 4 is a Morph from slide 3: #2 "T2" pairs with "T1" by its words.
    let a = run(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{}/2", s[3]), "para": 2, "insert": true, "text": "Lima"}]),
    );
    let n = morph_notes(done(&a, 0));
    assert_eq!(n.len(), 1, "{:?}", done(&a, 0));
    assert!(
        n[0].contains(&format!(
            "across the Morph with slide {}, #2 no longer pairs (its words changed)",
            s[2]
        )) && n[0].contains("\"to\": \"!!T2\""),
        "{}",
        n[0]
    );
    // A shape named `!!` keeps its pair.
    let a = run(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{}/4", s[3]), "text": "Alpha beta gamma"}]),
    );
    assert!(morph_notes(done(&a, 0)).is_empty());
}

/// The pairs (by shape id) Morph makes from slide `k - 1` to slide `k`.
fn pairs_at(pkg: &Pkg, k: usize) -> Vec<(String, String)> {
    let deck = pkg.deck().unwrap();
    let (a, b) = (&deck.slides[k - 1].morph, &deck.slides[k].morph);
    crate::timing::morph::pairs(a, b)
        .pairs
        .iter()
        .map(|(i, j, _)| (a.shapes[*i].id.clone(), b.shapes[*j].id.clone()))
        .collect()
}

/// R13: a group pairs by its members' contents (R34), so rewording a
/// member breaks its top-level group's pair: the note names the group.
#[test]
fn rewording_a_group_member_names_the_group_that_fades() {
    let mut pkg = pkg_of(&corpus("morph-pairs"));
    let s = ids(&pkg);
    // Slide 6 is a Morph from slide 5: group #6 "g4" pairs with "g1" (#4).
    let pair = ("4".to_string(), "6".to_string());
    assert!(pairs_at(&pkg, 5).contains(&pair));
    let a = run(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{}/7", s[5]), "text": "Left"}]),
    );
    assert!(!pairs_at(&pkg, 5).contains(&pair));
    let n = morph_notes(done(&a, 0));
    assert_eq!(
        n,
        vec![&format!(
            "across the Morph with slide {}, #6 no longer pairs (the words of #7 in it changed): it fades. To morph it, give it and its partner the same !! name: {{\"op\": \"rename\", \"shape\": \"{}/6\", \"to\": \"!!g4\"}} on both slides (its partner is slide {} #4)",
            s[4], s[5], s[4]
        )]
    );
}

/// R13: a table pairs whatever its cells say (R34 gives a graphic frame
/// empty content), so a cell's new words keep the pair and get no note.
#[test]
fn rewording_a_table_cell_keeps_the_table_pair_and_says_nothing() {
    let mut pkg = pkg_of(&corpus("morph-pairs"));
    let s = ids(&pkg);
    // Slide 6's table #9 "tb2" pairs with slide 5's #7 "tb1".
    let pair = ("7".to_string(), "9".to_string());
    assert!(pairs_at(&pkg, 5).contains(&pair));
    let a = run(
        &mut pkg,
        json!([{"op": "set_text", "shape": format!("{}/9", s[5]), "cell": [1, 1], "text": "Other words"}]),
    );
    assert!(pairs_at(&pkg, 5).contains(&pair));
    assert!(morph_notes(done(&a, 0)).is_empty(), "{:?}", done(&a, 0));
}

#[test]
fn a_morph_from_copy_reworded_says_so_unless_the_shape_is_in_pair() {
    // Without pair: the reworded copy's label fades, and the answer says so.
    let mut pkg = pkg_of(&corpus("morph"));
    let s = ids(&pkg);
    let a = run(
        &mut pkg,
        json!([
            {"op": "morph_from", "slide": s[0]},
            {"op": "set_text", "shape": "@1/4", "text": "Alpha, then more"},
        ]),
    );
    let copy = match done(&a, 0).made {
        Some(edit::Made::Slide(id)) => id,
        ref m => panic!("{m:?}"),
    };
    let n = morph_notes(done(&a, 1));
    assert_eq!(n.len(), 1, "{:?}", done(&a, 1));
    assert!(
        n[0].starts_with(&format!(
            "across the Morph with slide {}, #4 no longer pairs (its words changed): it fades.",
            s[0]
        )) && n[0].contains(&format!("\"shape\": \"{copy}/4\", \"to\": \"!!Label\"")),
        "{}",
        n[0]
    );

    // With the shape in pair: it pairs by its !! name, and no note.
    let mut pkg = pkg_of(&corpus("morph"));
    let a = run(
        &mut pkg,
        json!([
            {"op": "morph_from", "slide": s[0], "pair": [4]},
            {"op": "set_text", "shape": "@1/4", "text": "Alpha, then more"},
        ]),
    );
    let line = &done(&a, 0).line;
    assert!(line.contains("!!"), "{line}");
    assert!(morph_notes(done(&a, 1)).is_empty(), "{:?}", done(&a, 1));
}

/// Writes `a3m-morph-note.pptx` and `a3m-morph-note.json` into `$A3_OUT`: the
/// corpus's Morph deck with one pair broken (slide 2's "Box" reworded, the
/// note said) and one kept (slide 2's "Dot" renamed "!!Dot" on both slides,
/// then reworded, no note), for PowerPoint's acceptance run.
#[test]
#[ignore]
fn accept_morph_note_deck() {
    let Ok(out) = std::env::var("A3_OUT") else {
        eprintln!("A3_OUT is not set: nothing written");
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let bytes = corpus("morph");
    let mut pkg = pkg_of(&bytes);
    let s = ids(&pkg);
    let ops = json!([
        {"op": "set_text", "shape": format!("{}/2", s[1]), "text": "Crate"},
        {"op": "rename", "shape": format!("{}/3", s[0]), "to": "!!Dot"},
        {"op": "rename", "shape": format!("{}/3", s[1]), "to": "!!Dot"},
        {"op": "set_text", "shape": format!("{}/3", s[1]), "text": "Spot"},
    ]);
    let a = run(&mut pkg, ops.clone());
    assert_eq!(morph_notes(done(&a, 0)).len(), 1);
    assert!(morph_notes(done(&a, 3)).is_empty());
    let notes: Vec<Value> = (0..4)
        .map(|i| json!({"line": done(&a, i).line, "notes": done(&a, i).notes}))
        .collect();
    pkg.deck().unwrap();
    std::fs::write(
        format!("{out}/a3m-morph-note.pptx"),
        crate::edit::testkit::written(&bytes, &pkg, &|_| Vec::new()),
    )
    .unwrap();
    std::fs::write(
        format!("{out}/a3m-morph-note.json"),
        chimaera_plugin_api::serde_json::to_string_pretty(&json!({"ops": ops, "answers": notes}))
            .unwrap(),
    )
    .unwrap();
}

/// R9: a slide's pairs are worked out once before its first change and
/// once after each change, never again before the next one: three
/// rewordings of one Morph slide in a call pair it four times (one's, two).
/// The pairs kept are the ones after the change: a shape reworded twice
/// gets its note once.
#[test]
fn a_morph_slide_changed_again_pairs_once_more_and_says_what_is_true_now() {
    let pairings = |ops: Value| {
        let mut pkg = pkg_of(&corpus("morph"));
        let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
        let a = edit::apply(&mut cx, ops.as_array().unwrap(), None).unwrap();
        (cx.pairings, a)
    };
    let s = ids(&pkg_of(&corpus("morph")));
    let (one, _) =
        pairings(json!([{"op": "set_text", "shape": format!("{}/2", s[1]), "text": "Crate"}]));
    let (three, a) = pairings(json!([
        {"op": "set_text", "shape": format!("{}/2", s[1]), "text": "Crate"},
        {"op": "set_text", "shape": format!("{}/3", s[1]), "text": "Spot"},
        {"op": "set_text", "shape": format!("{}/2", s[1]), "text": "Crate again"},
    ]));
    assert!(one > 0);
    assert_eq!(three, 2 * one);
    assert_eq!(morph_notes(done(&a, 0)).len(), 1, "{:?}", done(&a, 0));
    assert_eq!(morph_notes(done(&a, 1)).len(), 1, "{:?}", done(&a, 1));
    assert!(morph_notes(done(&a, 2)).is_empty(), "{:?}", done(&a, 2));
}
