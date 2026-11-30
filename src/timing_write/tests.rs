//! Tests on the corpus decks PowerPoint saved.

use super::*;
use crate::edit::testkit::{corpus, pkg_of};

const DECKS: &[&str] = &[
    "entrances",
    "exits-emphasis",
    "emphasis",
    "filters",
    "paths",
    "triggers",
    "paragraphs",
    "autofit",
    "order",
    "objects",
    "interactive",
    "colours",
    "transitions",
    "morph",
    "agent-written",
    "exits-options",
    "paths-more",
    "blinds-vertical",
];

/// A corpus slide: its id, XML and shapes.
struct S {
    id: u32,
    xml: String,
    shapes: Vec<ShapeInfo>,
}

fn slides(deck: &str) -> Vec<S> {
    let pkg = pkg_of(&corpus(deck));
    let d = pkg.deck().unwrap();
    d.slides
        .iter()
        .map(|s| S {
            id: s.id,
            xml: pkg.text(&s.part).unwrap().to_string(),
            shapes: s
                .shapes
                .iter()
                .map(|sh| ShapeInfo {
                    id: sh.id,
                    name: sh.name.clone(),
                    paras: sh.paras.len() as u32,
                })
                .collect(),
        })
        .collect()
}

fn slide(deck: &str, n: usize) -> S {
    slides(deck).swap_remove(n - 1)
}

fn text_of(s: &S, xml: &str) -> String {
    let tl = timing::parse_xml(xml);
    let names = names_of(&s.shapes);
    timing::render(&tl, &names).join("\n")
}

/// The timeline without names.
fn plain(xml: &str) -> Vec<String> {
    timing::render(&timing::parse_xml(xml), &|_| None)
}

fn lines_of(s: &S, xml: &str) -> Vec<String> {
    let tl = timing::parse_xml(xml);
    let names = names_of(&s.shapes);
    timing::render(&tl, &names)
}

/// `p:timing`'s text in a slide.
fn timing_part(xml: &str) -> &str {
    match (xml.find("<p:timing>"), xml.find("</p:timing>")) {
        (Some(a), Some(b)) => &xml[a..b + "</p:timing>".len()],
        _ => "",
    }
}

fn bad(r: Result<Wrote, Fail>) -> String {
    match r {
        Err(Fail::Bad(s)) => s,
        other => panic!("expected Bad, got {other:?}"),
    }
}

// (a) Every slide set to the timeline it has: byte for byte the same.
#[test]
fn every_corpus_slide_keeps_its_xml_when_set_to_its_own_timeline() {
    for deck in DECKS {
        for s in slides(deck) {
            let text = text_of(&s, &s.xml);
            let w = set_timeline(&s.xml, &s.shapes, &text, Some(&text))
                .unwrap_or_else(|e| panic!("{deck} slide {}: {e:?}", s.id));
            assert_eq!(w.xml, s.xml, "{deck} slide {}", s.id);
        }
    }
}

/// The slide's own effects, removed and written again from the stencils:
/// PowerPoint's own save, byte for byte, where every effect is one the
/// writer has a stencil for.
#[test]
fn written_from_scratch_a_slide_is_what_powerpoint_saved() {
    let exact = [
        ("entrances", 1),
        ("entrances", 2),
        ("entrances", 3),
        ("exits-emphasis", 1),
        ("exits-emphasis", 2),
        ("exits-emphasis", 3),
        ("triggers", 1),
        ("triggers", 2),
        ("triggers", 3),
        ("paths", 1),
        ("paths", 2),
        ("paragraphs", 1),
        ("paragraphs", 2),
        ("paragraphs", 4),
        ("autofit", 1),
        ("autofit", 2),
        ("filters", 4),
        ("order", 2),
        ("order", 3),
        ("objects", 1),
        ("exits-options", 1),
        ("exits-options", 2),
        ("exits-options", 3),
        ("exits-options", 4),
        ("exits-options", 5),
        ("paths-more", 1),
        ("blinds-vertical", 1),
    ];
    let mut same = Vec::new();
    for deck in DECKS {
        for (n, s) in slides(deck).into_iter().enumerate() {
            let text = text_of(&s, &s.xml);
            let tl = timing::parse_xml(&s.xml);
            if !tl.interactive.is_empty() || tl.effects().count() == 0 {
                continue;
            }
            let bare = set_timeline(&s.xml, &s.shapes, "", None).unwrap();
            assert!(!bare.xml.contains("<p:timing>"), "{deck} {n}");
            match set_timeline(&bare.xml, &s.shapes, &text, None) {
                Ok(w) => {
                    assert_eq!(
                        lines_of(&s, &w.xml),
                        lines_of(&s, &s.xml),
                        "{deck} {}",
                        n + 1
                    );
                    if w.xml == s.xml {
                        same.push((deck.to_string(), n + 1));
                    }
                }
                Err(e) => {
                    // Only effects outside the stencils (keep lines, exits
                    // PowerPoint's corpus holds no save of) are refused.
                    assert!(
                        e.text().contains("keep lines")
                            || e.text().contains("can't be written yet")
                            || e.text().contains("not on the slide as written"),
                        "{deck} {}: {e:?}",
                        n + 1
                    );
                }
            }
        }
    }
    for (deck, n) in exact {
        if deck == "interactive" {
            continue;
        }
        assert!(
            same.contains(&(deck.to_string(), n)),
            "{deck} slide {n} is not written back as PowerPoint saved it; exact: {same:?}"
        );
    }
}

/// The written effect's `p:par` from a slide, by the effect's index in
/// document order.
fn effect_blocks(xml: &str) -> Vec<String> {
    let doc = Document::parse(xml).unwrap();
    doc.descendants()
        .filter(|n| n.tag_name().name() == "cTn" && n.attribute("presetClass").is_some())
        .filter_map(|n| n.parent())
        .map(|p| xml[p.range()].to_string())
        .collect()
}

fn slotted(block: &str) -> String {
    let mut s = String::new();
    let mut rest = block;
    // Ids, grpId and nodeType are slots: blank their values.
    for key in ["id=\"", "grpId=\"", "nodeType=\""] {
        s.clear();
        while let Some(at) = rest.find(key) {
            let before_ok =
                at == 0 || !rest[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == ':');
            s.push_str(&rest[..at + key.len()]);
            rest = &rest[at + key.len()..];
            if before_ok {
                let end = rest.find('"').unwrap();
                rest = &rest[end..];
            }
        }
        s.push_str(rest);
        let owned = s.clone();
        rest = Box::leak(owned.into_boxed_str());
    }
    rest.to_string()
}

// (b) Every stencil, written onto the slide it was recorded from with
// nothing else on it, is the corpus effect it came from.
#[test]
fn every_stencil_writes_the_effect_it_was_recorded_from() {
    for st in stencil::EFFECTS {
        let head = st.xml.lines().next().unwrap();
        let src = head
            .strip_prefix("<!-- recorded from ")
            .and_then(|h| h.split_once(';'))
            .map(|(s, _)| s)
            .unwrap();
        // `entrances.pptx slide 1, effect 2 (#3, …)`
        let (deck, rest) = src.split_once(".pptx slide ").unwrap();
        let (n, rest) = rest.split_once(", effect ").unwrap();
        let (i, _) = rest.split_once(' ').unwrap();
        let (n, i): (usize, usize) = (n.parse().unwrap(), i.parse().unwrap());
        let s = slide(deck, n);
        let tl = timing::parse_xml(&s.xml);
        let e = tl.effects().nth(i - 1).unwrap().1.clone();
        let original = effect_blocks(&s.xml)[i - 1].clone();
        let bare = set_timeline(&s.xml, &s.shapes, "", None).unwrap().xml;
        let names = names_of(&s.shapes);
        let mut e1 = e.clone();
        e1.trigger = Trigger::Click;
        e1.delay = 0;
        let w = add_effect(&bare, &s.shapes, None, &shown(&e1, &names))
            .unwrap_or_else(|f| panic!("{head}: {f:?}"));
        let written = effect_blocks(&w.xml);
        assert_eq!(written.len(), 1, "{head}");
        assert_eq!(slotted(&written[0]), slotted(&original), "{head}");
        let got = timing::parse_xml(&w.xml);
        assert_eq!(seg_of(&got.steps[1][0]), seg_of(&e1), "{head}");
    }
}

#[test]
fn effects_the_corpus_holds_no_save_of_are_refused_in_words() {
    let s = slide("paragraphs", 4);
    // Options no corpus deck has (zoom's older variants, wheel spokes
    // PowerPoint doesn't offer, fly's diagonals). Blinds' vertical (`/5`)
    // is written: `blinds-vertical.pptx`, set by hand in PowerPoint.
    for e in [
        "click: zoom-in/32 #3",
        "click: zoom-out/32 #3",
        "click: wheel-in/5 #3",
        "click: fly-in/9 #3",
    ] {
        let m = bad(add_effect(&s.xml, &s.shapes, None, e));
        assert!(m.contains("can't be written yet"), "{e}: {m}");
        assert!(m.contains("Animation Pane"), "{e}: {m}");
    }
    let m = bad(add_effect(
        &s.xml,
        &s.shapes,
        None,
        "click: path [M 0 0 L 0.1 0 E] #3",
    ));
    assert!(m.contains("63 line right"), "{m}");
    assert!(m.contains("24 loop de loop"), "{m}");
    let m = bad(add_effect(
        &s.xml,
        &s.shapes,
        None,
        "click: path:2 [M 0 0 L 0.1 0 E] #3",
    ));
    assert!(
        m.contains("path:2 is not one of PowerPoint's motion paths this tool writes"),
        "{m}"
    );
    let m = bad(add_effect(&s.xml, &s.shapes, None, "click: entr 25/0 #3"));
    assert!(m.contains("keep line"), "{m}");
    let m = bad(add_effect(&s.xml, &s.shapes, None, "click: fill-color #3"));
    assert!(m.contains("fill-color/2"), "{m}");
}

// (c) Each entrance removed, then added back where it was.
#[test]
fn entrances_removed_and_added_back_read_as_before() {
    for n in 1..=4 {
        let s = slide("entrances", n);
        let before = text_of(&s, &s.xml);
        let tl = timing::parse_xml(&s.xml);
        let names = names_of(&s.shapes);
        for (k, step) in tl.steps.iter().enumerate() {
            for (i, e) in step.iter().enumerate() {
                if e.as_keep() {
                    let m = bad(add_effect(
                        &remove_effect(&s.xml, &s.shapes, &format!("{k}.{}", i + 1), None)
                            .unwrap()
                            .xml,
                        &s.shapes,
                        Some(&format!("{k}.{}", i + 1)),
                        &shown(e, &names),
                    ));
                    assert!(m.contains("keep"), "{m}");
                    continue;
                }
                let at = format!("{k}.{}", i + 1);
                let from = shown(e, &names);
                let gone = remove_effect(&s.xml, &s.shapes, &at, Some(&from)).unwrap();
                assert_ne!(gone.xml, s.xml);
                // The click is gone with its only effect: add it back as
                // a new click at its place.
                let back = add_effect(&gone.xml, &s.shapes, Some(&at), &from)
                    .unwrap_or_else(|f| panic!("entrances {n} {at}: {f:?}"));
                assert_eq!(text_of(&s, &back.xml), before, "entrances {n} {at}");
                assert!(
                    back.line.starts_with(&format!("effect {at} added: ")),
                    "{}",
                    back.line
                );
            }
        }
    }
}

#[test]
fn a_moved_effect_keeps_its_xml_and_a_new_click_its_neighbours() {
    let s = slide("entrances", 1);
    let lines = lines_of(&s, &s.xml);
    // Swap click 2 and click 3.
    let mut l2 = lines.clone();
    let c2 = l2[1].replacen("2 click", "3 click", 1);
    let c3 = l2[2].replacen("3 click", "2 click", 1);
    l2[1] = c3;
    l2[2] = c2;
    let w = set_timeline(&s.xml, &s.shapes, &l2.join("\n"), None).unwrap();
    assert!(w.line.contains("2 moved"), "{}", w.line);
    let old = effect_blocks(&s.xml);
    let new = effect_blocks(&w.xml);
    assert_eq!(new[1], old[2]);
    assert_eq!(new[2], old[1]);
    assert_eq!(new[0], old[0]);
    // Click groups untouched stay byte for byte (click 1, 4 and 5).
    let groups = |x: &str| -> Vec<String> {
        let doc = Document::parse(x).unwrap();
        let main = doc
            .descendants()
            .find(|n| n.attribute("nodeType") == Some("mainSeq"))
            .unwrap();
        el(main, "childTnLst")
            .unwrap()
            .children()
            .filter(|c| c.is_element())
            .map(|c| x[c.range()].to_string())
            .collect()
    };
    let (g0, g1) = (groups(&s.xml), groups(&w.xml));
    assert_eq!(g0[0], g1[0]);
    assert_eq!(g0[3], g1[3]);
    assert_eq!(g0[4], g1[4]);
    // A new click at the start: the slide's groups follow unchanged.
    let w = add_effect(&s.xml, &s.shapes, Some("1.1"), "click: appear #6").unwrap();
    let g2 = groups(&w.xml);
    assert_eq!(&g2[1..], &g0[..]);
    assert!(w.line.contains("6 clicks"), "{}", w.line);
}

#[test]
fn a_trigger_or_delay_change_sets_only_those_slots() {
    let s = slide("triggers", 1);
    let lines = lines_of(&s, &s.xml);
    // `1 click: fade-in #2 … ; with: fade-in #3 … ; after: fade-in #4 …`
    let changed = lines[0].replacen("; with: fade-in #3", "; after +0.25s: fade-in #3", 1);
    assert_ne!(changed, lines[0]);
    let mut l2 = lines.clone();
    l2[0] = changed;
    let w = set_timeline(&s.xml, &s.shapes, &l2.join("\n"), None).unwrap();
    assert!(w.line.contains("1 retimed"), "{}", w.line);
    let old = effect_blocks(&s.xml)[1].clone();
    let new = effect_blocks(&w.xml)[1].clone();
    assert_eq!(
        new,
        old.replace("nodeType=\"withEffect\"", "nodeType=\"afterEffect\"")
            .replacen("<p:cond delay=\"0\"/>", "<p:cond delay=\"250\"/>", 1)
    );
    assert_eq!(lines_of(&s, &w.xml), l2);
}

// (d) Bullets by paragraph, one click each, on a slide that has none.
#[test]
fn bullets_by_paragraph_get_one_click_each_and_powerpoints_build_entry() {
    // paragraphs.pptx slide 1 as PowerPoint saved it: a body built by
    // paragraph, one fade per click.
    let s = slide("paragraphs", 1);
    let bare = set_timeline(&s.xml, &s.shapes, "", None).unwrap().xml;
    assert!(!bare.contains("<p:timing>"));
    let body = s.shapes.iter().find(|sh| sh.name == "Body").unwrap();
    assert!(body.paras >= 3);
    let mut xml = bare.clone();
    for p in 1..=body.paras {
        let w = add_effect(
            &xml,
            &s.shapes,
            None,
            &format!("click: fade-in #{} ¶{p} 0.5s", body.id),
        )
        .unwrap();
        xml = w.xml;
    }
    assert!(
        xml.contains(&format!(
            "<p:bldLst><p:bldP spid=\"{}\" grpId=\"0\" build=\"p\"/></p:bldLst>",
            body.id
        )),
        "{}",
        timing_part(&xml)
    );
    assert_eq!(
        xml, s.xml,
        "the paragraphs are written as PowerPoint wrote them"
    );
    // A filled shape built by paragraph gets animBg (order.pptx slide 2).
    let s2 = slide("order", 2);
    let bare2 = set_timeline(&s2.xml, &s2.shapes, "", None).unwrap().xml;
    let w = add_effect(&bare2, &s2.shapes, None, "click: fade-in #2 ¶1").unwrap();
    assert!(
        w.xml
            .contains("<p:bldP spid=\"2\" grpId=\"0\" build=\"p\" animBg=\"1\"/>"),
        "{}",
        timing_part(&w.xml)
    );
    // Past the shape's paragraphs, or a shape without text: refused.
    let m = bad(add_effect(
        &bare,
        &s.shapes,
        None,
        &format!("click: fade-in #{} ¶9", body.id),
    ));
    assert!(m.contains("paragraph"), "{m}");
}

#[test]
fn removing_the_last_effect_of_a_shape_takes_its_build_entry_and_then_the_timing() {
    let s = slide("triggers", 2);
    let tl = timing::parse_xml(&s.xml);
    assert!(s.xml.contains("<p:bldP spid=\"4\""));
    let last = tl.clicks();
    let w = remove_effect(&s.xml, &s.shapes, &format!("{last}.1"), None).unwrap();
    assert!(
        !w.xml.contains("<p:bldP spid=\"4\""),
        "{}",
        timing_part(&w.xml)
    );
    assert!(w.xml.contains("<p:bldP spid=\"2\""));
    let mut xml = w.xml;
    loop {
        let tl = timing::parse_xml(&xml);
        let Some((k, _)) = tl.effects().next() else {
            break;
        };
        xml = remove_effect(&xml, &s.shapes, &format!("{k}.1"), None)
            .unwrap()
            .xml;
    }
    assert!(!xml.contains("timing"), "{xml}");
    assert!(xml.ends_with("</p:clrMapOvr></p:sld>"));
}

#[test]
fn removing_a_clicks_first_effect_makes_the_next_one_the_click() {
    let s = slide("triggers", 1);
    let w = remove_effect(&s.xml, &s.shapes, "1.1", Some("click: fade-in #2 0.5s")).unwrap();
    assert_eq!(w.notes.len(), 1);
    let lines = lines_of(&s, &w.xml);
    assert!(lines[0].starts_with("1 click: fade-in #3"), "{lines:?}");
    // `from` that isn't what is there: Gone, saying what is.
    match remove_effect(&s.xml, &s.shapes, "1.1", Some("fade-in #3 0.5s")) {
        Err(Fail::Gone(m)) => assert!(m.contains("fade-in #2"), "{m}"),
        other => panic!("{other:?}"),
    }
    match remove_effect(&s.xml, &s.shapes, "7.1", None) {
        Err(Fail::Gone(m)) => assert!(m.contains("click 7"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn add_effect_places_by_at_and_refuses_what_has_no_place() {
    let s = slide("triggers", 1);
    // with: at the end of click 1.
    let w = add_effect(&s.xml, &s.shapes, Some("1"), "with: fade-in #5").unwrap();
    let l = plain(&w.xml);
    assert!(l[0].ends_with("; with: fade-in #5 0.5s"), "{l:?}");
    // after with a delay, before effect 2.
    let w = add_effect(&s.xml, &s.shapes, Some("1.2"), "after +0.2s: spin #5").unwrap();
    let l = plain(&w.xml);
    assert!(
        l[0].contains("; after +0.2s: spin 360° #5 2s ; with: fade-in #3"),
        "{l:?}"
    );
    // No at, with: joins the last step.
    let w = add_effect(&s.xml, &s.shapes, None, "with: grow-shrink #2").unwrap();
    assert!(plain(&w.xml)
        .last()
        .unwrap()
        .ends_with("; with: grow-shrink 150% #2 2s"));
    // A click in the middle of a step, a with before a click, nowhere.
    assert!(bad(add_effect(
        &s.xml,
        &s.shapes,
        Some("1.2"),
        "click: fade-in #5"
    ))
    .contains("own step"));
    assert!(bad(add_effect(
        &s.xml,
        &s.shapes,
        Some("1.1"),
        "with: fade-in #5"
    ))
    .contains("1.2"));
    assert!(bad(add_effect(
        &s.xml,
        &s.shapes,
        Some("9"),
        "click: fade-in #5"
    ))
    .contains("at most"));
    assert!(bad(add_effect(&s.xml, &s.shapes, Some("x"), "fade-in #5")).contains("click"));
    assert!(bad(add_effect(&s.xml, &s.shapes, None, "click: fade-in #99")).contains("#2"));
    assert!(bad(add_effect(
        &s.xml,
        &s.shapes,
        None,
        "click: fade-in #5 ; with: fade-in #4"
    ))
    .contains("one effect"));
    assert!(bad(add_effect(&s.xml, &s.shapes, None, "click: appear #5 2s")).contains("instant"));
    assert!(bad(add_effect(
        &s.xml,
        &s.shapes,
        None,
        "click: transparency #5 2s"
    ))
    .contains("indefinite"));
    assert!(bad(add_effect(
        &s.xml,
        &s.shapes,
        None,
        "click: teeter #5 0.333s"
    ))
    .contains("multiple"));
    assert!(bad(add_effect(
        &s.xml,
        &s.shapes,
        None,
        "click: fade-in #5 sets=hidden"
    ))
    .contains("sets="));
    assert!(bad(add_effect(&s.xml, &s.shapes, None, "click: blorp #5")).contains("blorp"));
    // A shape's on-load start: on a slide without clicks.
    let p = slide("paragraphs", 4);
    let bare = set_timeline(&p.xml, &p.shapes, "", None).unwrap().xml;
    let w = add_effect(&bare, &p.shapes, None, "with: fade-in #3").unwrap();
    assert!(plain(&w.xml)[0].starts_with("on-load: fade-in #3"));
    assert!(w.xml.contains("evt=\"onBegin\""));
}

#[test]
fn emphasis_and_paths_take_their_amounts_from_the_text() {
    let s = slide("paragraphs", 4);
    let bare = set_timeline(&s.xml, &s.shapes, "", None).unwrap().xml;
    let t = "1 click: spin 90° #3 1s\n2 click: grow-shrink 50% #3 1s\n3 click: path:44 [M 0 0 L 0.5 0.25 E] #3 3s\n4 click: teeter #3 2s\n5 click: fill-color/2 #3\n6 click: darken #3\n7 click: transparency #3";
    let w = set_timeline(&bare, &s.shapes, t, None).unwrap();
    let got = plain(&w.xml).join("\n");
    assert!(got.contains("spin 90° #3"), "{got}");
    assert!(got.contains("grow-shrink 50% #3 1s"), "{got}");
    assert!(got.contains("path:44 [M 0 0 L 0.5 0.25 E] #3 3s"), "{got}");
    assert!(got.contains("teeter #3 2s"), "{got}");
    assert!(got.contains("transparency #3 indefinite"), "{got}");
    assert!(w.xml.contains("<p:animRot by=\"5400000\">"));
    assert!(w.xml.contains("<p:to x=\"50000\" y=\"50000\"/>"));
    // Fill colour writes no build group, the others one each.
    assert!(
        timing_part(&w.xml).contains("<p:bldP spid=\"3\" grpId=\"5\"/>"),
        "{}",
        timing_part(&w.xml)
    );
}

// (e) Transitions.
#[test]
fn every_corpus_transition_is_written_as_powerpoint_saved_it() {
    // The transition as saved: its p14 (or p159) Choice, or, at 1 s, the
    // bare `p:transition` PowerPoint writes then.
    let carrier = |x: &str| -> String {
        if let Some(a) = x.find("<mc:AlternateContent") {
            let b = x.find("</mc:AlternateContent>").unwrap();
            return x[a..b + "</mc:AlternateContent>".len()].to_string();
        }
        let a = x.find("<p:transition").unwrap();
        let b = x.find("</p:transition>").unwrap();
        x[a..b + "</p:transition>".len()].to_string()
    };
    let plain = slide("transitions", 1);
    assert!(!plain.xml.contains("transition"));
    let mut written = Vec::new();
    for deck in ["transitions", "transition-kinds", "morph", "triggers"] {
        for s in slides(deck) {
            let tl = timing::parse_xml(&s.xml);
            let Some(t) = &tl.transition else { continue };
            let text = timing::transition_text(t);
            if t.kind == "other" {
                // `p14:reveal` (transition-kinds slides 12 and 13).
                let m = bad(set_transition(&plain.xml, &text, None));
                assert!(m.contains("reveal transition can't be written yet"), "{m}");
                continue;
            }
            let w = set_transition(&plain.xml, &text, Some("none")).unwrap();
            assert_eq!(
                timing::parse_xml(&w.xml).transition.as_ref(),
                Some(t),
                "{deck} {}: {text}",
                s.id
            );
            written.push(text.clone());
            assert_eq!(carrier(&w.xml), carrier(&s.xml), "{deck} {}: {text}", s.id);
            assert!(w.line.ends_with("(was none)"), "{}", w.line);
            // Changed on a slide that has one, then removed.
            let w2 = set_transition(&s.xml, "cut 0.5s", Some(&text)).unwrap();
            assert_eq!(
                timing::transition_text(timing::parse_xml(&w2.xml).transition.as_ref().unwrap()),
                "transition: cut 0.5s"
            );
            let w3 = set_transition(&w2.xml, "none", None).unwrap();
            assert!(!w3.xml.contains("<p:transition"), "{}", w3.xml);
            assert!(!w3.xml.contains("AlternateContent"), "{}", w3.xml);
            assert_eq!(timing::parse_xml(&w3.xml).steps, tl.steps);
            assert!(w3.line.starts_with("removed"));
        }
    }
    for want in [
        "transition: checker 2s",
        "transition: cover dir=rd 1s",
        "transition: pull dir=lu 1s",
        "transition: split dir=in 1s",
        "transition: split 1s",
        "transition: split dir=in orient=vert 1s",
        "transition: split orient=vert 1s",
        "transition: cut-black 1s",
        "transition: randomBar dir=vert 1s",
        "transition: zoom dir=in 1s",
        "transition: zoom 1s",
    ] {
        assert!(written.iter().any(|w| w == want), "{want}: {written:#?}");
    }
    // The old spelling of checkerboard, as an agent may still send it.
    let w = set_transition(&plain.xml, "other:checker 2s", None).unwrap();
    assert_eq!(
        w.xml,
        set_transition(&plain.xml, "checker 2s", None).unwrap().xml
    );
    assert!(w.line.starts_with("checker 2s"), "{}", w.line);
    // Only checker had that spelling: another named kind is refused in
    // words naming it, not read with its options dropped.
    let e = bad(set_transition(&plain.xml, "other:split dir=in 1s", None));
    assert!(e.contains("other:split: write split"), "{e}");
    assert!(timing::parse_text("transition: other:cover dir=lu 1s").is_err());
    assert!(timing::parse_text("transition: other:checker 1s").is_ok());
    // Morph on a slide with animation goes before its timing.
    let s = slide("triggers", 1);
    let w = set_transition(&s.xml, "morph by-char 2s", None).unwrap();
    assert!(w.xml.find("</mc:AlternateContent>").unwrap() < w.xml.find("<p:timing>").unwrap());
    assert_eq!(
        timing::parse_xml(&w.xml).steps,
        timing::parse_xml(&s.xml).steps
    );
    // What the corpus doesn't hold, and a stale from.
    assert!(bad(set_transition(&plain.xml, "fade 1s no-click", None)).contains("click"));
    assert!(bad(set_transition(&plain.xml, "other:ripple 1s", None)).contains("ripple"));
    assert!(bad(set_transition(&plain.xml, "fade dir=l 1s", None)).contains("no dir"));
    assert!(bad(set_transition(&plain.xml, "sparkle 1s", None)).contains("sparkle"));
    // Named kinds the corpus holds no save of, and options it doesn't.
    for (t, m) in [
        ("blinds 1s", "can't be written yet"),
        ("wheel 2s", "can't be written yet"),
        ("newsflash 1s", "can't be written yet"),
        ("split dir=out 1s", "dir=in"),
        ("split orient=horz 1s", "orient=vert"),
        ("cover dir=in 1s", "lu"),
        ("zoom dir=out 1s", "dir=in"),
        ("randomBar dir=horz 1s", "dir=vert"),
        ("push orient=vert 1s", "no orient"),
        (
            "checker dir=vert 1s",
            "no save of a checker with a direction",
        ),
        ("cut dir=l 1s", "cut has no dir"),
    ] {
        let got = bad(set_transition(&plain.xml, t, None));
        assert!(got.contains(m), "{t}: {got}");
    }
    match set_transition(&s.xml, "fade 1s", Some("fade 2s")) {
        Err(Fail::Gone(m)) => assert!(m.contains("none"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn set_timeline_sets_a_transition_line_and_leaves_one_out_alone() {
    let s = slide("triggers", 3);
    let lines = lines_of(&s, &s.xml);
    assert!(lines[0].starts_with("transition: fade"));
    let without: Vec<String> = lines[1..].to_vec();
    let w = set_timeline(&s.xml, &s.shapes, &without.join("\n"), None).unwrap();
    assert_eq!(w.xml, s.xml);
    let mut with = lines.clone();
    with[0] = "transition: push dir=u 1s".into();
    let w = set_timeline(&s.xml, &s.shapes, &with.join("\n"), None).unwrap();
    assert_eq!(lines_of(&s, &w.xml), with);
    assert!(
        w.line
            .contains("transition push dir=u 1s (was fade 2s after 3s)"),
        "{}",
        w.line
    );
}

// (f) Keep lines.
#[test]
fn keep_lines_stay_byte_for_byte_and_refuse_change() {
    let s = slide("entrances", 4);
    let lines = lines_of(&s, &s.xml);
    let keep_at = lines.iter().position(|l| l.starts_with("keep ")).unwrap();
    let keep_block = effect_blocks(&s.xml)
        .into_iter()
        .find(|b| b.contains("presetID=\"25\""))
        .unwrap();
    // Remove the effect before it, add one after it: the keep's XML stays.
    let w = remove_effect(&s.xml, &s.shapes, "1.1", None).unwrap();
    assert!(w.xml.contains(&keep_block));
    let w2 = add_effect(&w.xml, &s.shapes, None, "click: fade-in #2").unwrap();
    assert!(w2.xml.contains(&keep_block));
    // In a click with other effects: the keep moves with its click.
    let mut l = lines.clone();
    l.insert(0, "1 click: appear #2".into());
    for line in l.iter_mut().skip(1) {
        if let Some((n, rest)) = line.split_once(" click") {
            if let Ok(k) = n.parse::<usize>() {
                *line = format!("{} click{rest}", k + 1);
            }
        }
    }
    // The keep line left at 6.1 would join another click: refused.
    let m = bad(set_timeline(&s.xml, &s.shapes, &l.join("\n"), None));
    assert!(m.contains("keep"), "{m}");
    // Renumbered with its click (a click inserted before it): fine.
    let l: Vec<String> = l
        .into_iter()
        .map(|x| x.replacen("keep 6.1", "keep 7.1", 1))
        .collect();
    let w = set_timeline(&s.xml, &s.shapes, &l.join("\n"), None).unwrap();
    assert!(w.xml.contains(&keep_block));
    // Its trigger or delay changed: refused.
    let mut l = lines.clone();
    l[keep_at] = l[keep_at].replacen(" click:", " click +0.5s:", 1);
    let m = bad(set_timeline(&s.xml, &s.shapes, &l.join("\n"), None));
    assert!(m.contains("trigger and delay"), "{m}");
    // A keep line that isn't on the slide.
    let mut l = lines.clone();
    l[keep_at] = l[keep_at].replace("25/0", "26/0");
    let m = bad(set_timeline(&s.xml, &s.shapes, &l.join("\n"), None));
    assert!(m.contains("not on the slide"), "{m}");
    // Removed: allowed.
    let mut l = lines.clone();
    l.remove(keep_at);
    let w = set_timeline(&s.xml, &s.shapes, &l.join("\n"), None).unwrap();
    assert!(!w.xml.contains("presetID=\"25\""));
    assert!(w.line.contains("1 removed"), "{}", w.line);
}

#[test]
fn interactive_sequences_are_copied_through_and_their_lines_checked() {
    let xml = std::fs::read_to_string(format!(
        "{}/tests/fixtures/timing/cases/interactive-trigger.xml",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let shapes: Vec<ShapeInfo> = (2..=4)
        .map(|id| ShapeInfo {
            id,
            name: format!("S{id}"),
            paras: 1,
        })
        .collect();
    let tl = timing::parse_xml(&xml);
    assert!(!tl.interactive.is_empty());
    let names = names_of(&shapes);
    let lines = timing::render(&tl, &names);
    let seq_at = xml.find("nodeType=\"interactiveSeq\"").unwrap();
    let seq = &xml[xml[..seq_at].rfind("<p:seq").unwrap()..];
    let seq = &seq[..seq.find("</p:seq>").unwrap() + 8];
    // Add a click: the interactive sequence stays as it was.
    let mut l = lines.clone();
    let at = l.iter().position(|x| x.starts_with("trigger ")).unwrap();
    l.insert(at, format!("{} click: fade-in #4", tl.clicks() + 1));
    let w = set_timeline(&xml, &shapes, &l.join("\n"), None).unwrap();
    assert!(w.xml.contains(seq));
    // Trigger lines left out: kept. Changed: refused.
    let no_trig: Vec<String> = lines
        .iter()
        .filter(|x| !x.starts_with("trigger "))
        .cloned()
        .collect();
    assert_eq!(
        set_timeline(&xml, &shapes, &no_trig.join("\n"), None)
            .unwrap()
            .xml,
        xml
    );
    let mut l = lines.clone();
    let at = l.iter().position(|x| x.starts_with("trigger ")).unwrap();
    l[at] = l[at].replace("0.5s", "0.7s");
    assert!(bad(set_timeline(&xml, &shapes, &l.join("\n"), None)).contains("trigger lines"));
    // Dropping the trigger shape takes its sequence.
    let trig = tl.interactive[0].trigger.clone().unwrap();
    let out = drop_shape(&xml, trig.parse().unwrap()).unwrap().unwrap();
    assert!(!out.contains("interactiveSeq"), "{out}");
}

// (g) drop_shape.
#[test]
fn drop_shape_takes_a_shapes_effects_and_build_entries() {
    let s = slide("entrances", 1);
    let out = drop_shape(&s.xml, 3).unwrap().unwrap();
    assert!(!out.contains("spid=\"3\""), "{}", timing_part(&out));
    let before = lines_of(&s, &s.xml);
    let after = lines_of(&s, &out);
    assert_eq!(after.len(), before.len() - 1);
    assert_eq!(after[0], before[0]);
    // Groups that didn't hold #3 are the same bytes.
    assert!(out.contains(&effect_blocks(&s.xml)[2]));
    // Nothing targets #1 (the tree) or a shape not there.
    assert_eq!(drop_shape(&s.xml, 1).unwrap(), None);
    assert_eq!(drop_shape(&slide("transitions", 2).xml, 2).unwrap(), None);
    // The only animated shape: the timing goes.
    let p = slide("paragraphs", 1);
    let out = drop_shape(&p.xml, 3).unwrap().unwrap();
    assert!(!out.contains("<p:timing"));
    // A shape with a with-effect behind its click: the next one becomes
    // the click.
    let t = slide("triggers", 1);
    let out = drop_shape(&t.xml, 2).unwrap().unwrap();
    assert!(lines_of(&t, &out)[0].starts_with("1 click: fade-in #3"));
    // Paragraph and background targets go too (order.pptx slide 2).
    let o = slide("order", 2);
    let out = drop_shape(&o.xml, 2).unwrap().unwrap();
    assert!(!out.contains("spid=\"2\""));
    assert!(timing::parse_xml(&out).skipped.is_none());
}

// (h) Hostile input.
#[test]
fn hostile_input_is_bounded_and_refused_in_words() {
    let s = slide("triggers", 1);
    let big = "1 click: fade-in #2\n".repeat((TIMELINE_TEXT_MAX / 20) + 10);
    assert!(bad(set_timeline(&s.xml, &s.shapes, &big, None)).contains("KiB"));
    // 2,001 effects: over the cap.
    let mut t = String::from("1 click: fade-in #2");
    for _ in 0..2000 {
        t.push_str(" ; with: fade-in #3");
    }
    assert!(bad(set_timeline(&s.xml, &s.shapes, &t, None)).contains("at most"));
    // 2,000 effects in 300 clicks fit the caps but not the parser's 512 KiB.
    let mut t = String::new();
    for k in 1..=300 {
        t.push_str(&format!("{k} click: fade-in #2"));
        for _ in 0..5 {
            t.push_str(" ; with: fade-in #3");
        }
        t.push('\n');
    }
    match set_timeline(&s.xml, &s.shapes, &t, None) {
        Ok(w) => assert_eq!(timing::parse_xml(&w.xml).effects().count(), 1800),
        Err(Fail::Bad(m)) => assert!(m.contains("nothing was written"), "{m}"),
        Err(e) => panic!("{e:?}"),
    }
    // 301 clicks.
    let t: String = (1..=301)
        .map(|k| format!("{k} click: fade-in #2\n"))
        .collect();
    assert!(!bad(set_timeline(&s.xml, &s.shapes, &t, None)).is_empty());
    // Ids not on the slide, names with quotes, broken text.
    assert!(bad(set_timeline(
        &s.xml,
        &s.shapes,
        "1 click: fade-in #4000000000",
        None
    ))
    .contains("not a shape"));
    assert!(bad(set_timeline(
        &s.xml,
        &s.shapes,
        "1 click: fade-in #99999999999",
        None
    ))
    .contains("#id"));
    let w = set_timeline(
        &s.xml,
        &s.shapes,
        "1 click: fade-in #2 \"a \\\"quoted\\\" \\\\ name\" 0.5s",
        None,
    )
    .unwrap();
    assert_eq!(timing::parse_xml(&w.xml).effects().count(), 1);
    assert!(!bad(set_timeline(
        &s.xml,
        &s.shapes,
        "1 click: fade-in #2 \"open",
        None
    ))
    .is_empty());
    assert!(!bad(set_timeline(&s.xml, &s.shapes, "1 click: [M 0 0", None)).is_empty());
    assert!(!bad(add_effect(&s.xml, &s.shapes, None, &"x".repeat(5000))).is_empty());
    assert!(!bad(add_effect(&s.xml, &s.shapes, None, "")).is_empty());
    assert!(!bad(add_effect(
        &s.xml,
        &s.shapes,
        None,
        "click: fade-in #2\n2 click: x"
    ))
    .is_empty());
    assert!(!bad(remove_effect(&s.xml, &s.shapes, "1.99999", None)).is_empty());
    assert!(!bad(set_transition(&s.xml, &"fade ".repeat(2000), None)).is_empty());
    assert!(!bad(set_timeline("<p:sld", &s.shapes, "", None)).is_empty());
    match set_timeline(
        &s.xml,
        &s.shapes,
        "1 click: fade-in #2",
        Some("garbage line"),
    ) {
        Err(Fail::Bad(_)) => {}
        other => panic!("{other:?}"),
    }
    match set_timeline(
        &s.xml,
        &s.shapes,
        "1 click: fade-in #2",
        Some("1 click: fade-in #5"),
    ) {
        Err(Fail::Gone(m)) => assert!(m.contains("it is now"), "{m}"),
        other => panic!("{other:?}"),
    }
    // Every hand-written case: set to itself, never a panic.
    let dir = format!("{}/tests/fixtures/timing/cases", env!("CARGO_MANIFEST_DIR"));
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "xml") {
            let xml = std::fs::read_to_string(&p).unwrap();
            let tl = timing::parse_xml(&xml);
            let text = timing::render(&tl, &|_| None).join("\n");
            let _ = set_timeline(&xml, &[], &text, None);
            let _ = drop_shape(&xml, 2);
            let _ = add_effect(&xml, &[], None, "click: fade-in #2");
        }
    }
}

#[test]
fn shapes_without_a_build_get_no_group_and_charts_a_graphic_build() {
    let s = slide("objects", 1);
    let bare = set_timeline(&s.xml, &s.shapes, "", None).unwrap().xml;
    let pic = s.shapes.iter().find(|x| x.name == "Pic").unwrap().id;
    let chart = s.shapes.iter().find(|x| x.name == "Chart").unwrap().id;
    let w = set_timeline(
        &bare,
        &s.shapes,
        &format!("1 click: fade-in #{pic}\n2 click: fade-in #{chart}"),
        None,
    )
    .unwrap();
    let tm = timing_part(&w.xml);
    assert!(
        tm.contains(&format!(
            "<p:bldGraphic spid=\"{chart}\" grpId=\"0\"><p:bldAsOne/></p:bldGraphic>"
        )),
        "{tm}"
    );
    assert!(!tm.contains(&format!("spid=\"{pic}\" grpId")), "{tm}");
    assert!(bad(add_effect(
        &bare,
        &s.shapes,
        None,
        &format!("click: fade-in #{pic} ¶1")
    ))
    .contains("whole shape"));
}

/// Decks for PowerPoint's own acceptance run: `A3_OUT=<folder> cargo test
/// accept_timing_decks -- --ignored`.
#[test]
#[ignore]
fn accept_timing_decks() {
    use crate::edit::testkit::written;
    use chimaera_plugin_api::serde_json::{json, Value};
    let Ok(out) = std::env::var("A3_OUT") else {
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let mut index: Vec<Value> = Vec::new();
    // Each case: (name, corpus deck, what, ops as (slide number, op) pairs).
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        Vec<(usize, Value)>,
    );
    let mut cases: Vec<Case> = Vec::new();
    // One deck per effect family: every stencil on its own click.
    // `#S`: the animated shape, paragraphs.pptx slide 4's "Whole" (#2).
    let families: &[(&str, &[&str])] = &[
        (
            "entrances",
            &[
                "appear #S",
                "fade-in #S",
                "fly-in from-top #S",
                "fly-in from-right #S",
                "fly-in from-bottom #S",
                "fly-in from-left #S 1s",
                "wipe-in from-top #S",
                "wipe-in from-right #S",
                "wipe-in from-bottom #S",
                "wipe-in from-left #S",
                "zoom-in #S",
                "float-in #S",
                "split-in #S",
                "wheel-in #S",
                "circle-in #S",
                "circle-in/32 #S",
                "box-in #S",
                "blinds-in #S",
                "dissolve-in #S",
            ],
        ),
        (
            "exits",
            &[
                "disappear #S",
                "fade-out #S",
                "fly-out to-left #S",
                "wipe-out to-top #S",
                "zoom-out #S",
                "dissolve-out #S 1s",
            ],
        ),
        (
            "exit-sides",
            &[
                "fly-out to-top #S",
                "fly-out to-right #S",
                "fly-out to-bottom #S 1s",
                "wipe-out to-right #S",
                "wipe-out to-bottom #S",
                "wipe-out to-left #S 1s",
            ],
        ),
        (
            "exit-filters",
            &[
                "float-out #S",
                "split-out #S",
                "split-out/26 #S",
                "split-out/42 #S",
                "split-out/37 #S",
                "wheel-out #S",
                "wheel-out/2 #S",
                "wheel-out/3 #S",
                "wheel-out/4 #S",
                "wheel-out/8 #S 1s",
                "circle-out #S",
                "circle-out/32 #S",
                "box-out #S",
                "box-out/32 #S",
                "blinds-out #S",
                "zoom-out/544 #S",
            ],
        ),
        (
            "entrance-options",
            &[
                "split-in/26 #S",
                "split-in/42 #S",
                "split-in/37 #S 1s",
                "wheel-in/2 #S",
                "wheel-in/3 #S",
                "wheel-in/4 #S",
                "wheel-in/8 #S",
                "box-in/32 #S",
                "zoom-in/528 #S",
            ],
        ),
        (
            "emphasis",
            &[
                "grow-shrink #S",
                "grow-shrink 50% #S",
                "spin #S",
                "spin 90° #S 1s",
                "transparency #S",
                "teeter #S",
                "teeter #S 2s",
                "fill-color/2 #S",
                "darken #S",
            ],
        ),
        (
            "paths",
            &[
                "path:63 [M 0 0 L 0.25 0 E] #S",
                "path:42 [M 0 0 L 0 0.25 E] #S",
                "path:49 [M 0 0 L 0.25 0.25 E] #S",
                "path:44 [M 0 0 L 0.1 -0.1 L 0.2 0 E] #S",
                "path:1 [M 0 0 L 0.1 0.1 Z] #S",
            ],
        ),
        (
            "paths-more",
            &[
                "path:35 [M 0 0 L -0.25 0 E] #S",
                "path:64 [M 0 0 L 0 -0.25 E] #S",
                "path:56 [M 0 0 L 0.25 -0.25 E] #S",
                "path:37 [M 0 0 L 0.067 0.04 C 0.081 0.049 0.102 0.054 0.124 0.054 C 0.149 0.054 0.169 0.049 0.183 0.04 L 0.25 0 E] #S",
                "path:51 [M 0 0 L -0.04 0.067 C -0.049 0.081 -0.054 0.102 -0.054 0.124 C -0.054 0.149 -0.049 0.169 -0.04 0.183 L 0 0.25 E] #S",
                "path:58 [M 0 0 L 0.04 0.067 C 0.049 0.081 0.054 0.102 0.054 0.124 C 0.054 0.149 0.049 0.169 0.04 0.183 L 0 0.25 E] #S",
                "path:36 [M 0 0 L 0 0.125 C 0 0.181 0.069 0.25 0.125 0.25 L 0.25 0.25 E] #S",
                "path:43 [M 0 0 L 0.125 0 C 0.181 0 0.25 -0.069 0.25 -0.125 L 0.25 -0.25 E] #S",
                "path:50 [M 0 0 L 0.125 0 C 0.181 0 0.25 0.069 0.25 0.125 L 0.25 0.25 E] #S",
                "path:57 [M 0 0 L 0 -0.125 C 0 -0.181 0.069 -0.25 0.125 -0.25 L 0.25 -0.25 E] #S",
                "path:24 [M 0 0 L 0.05 0.05 L 0 0.1 L -0.05 0.05 Z] #S 1s",
            ],
        ),
        (
            "blinds-vertical",
            &[
                "blinds-in/5 #S",
                "blinds-out/5 #S",
                "blinds-in/5 #S 1s",
                "blinds-out/5 #S 1s",
            ],
        ),
    ];
    for (fam, names) in families {
        let mut ops = Vec::new();
        for n in names.iter() {
            let effect = format!("click: {}", n.replace("#S", "#2"));
            // An exit gets an entrance before it, so it has something to hide.
            if fam.starts_with("exit") {
                ops.push((4, json!({"op": "add_effect", "effect": "click: appear #2"})));
            }
            ops.push((4, json!({"op": "add_effect", "effect": effect})));
        }
        cases.push((
            Box::leak(format!("effects-{fam}").into_boxed_str()),
            "paragraphs",
            Box::leak(
                format!("every {fam} effect the writer has, one click each").into_boxed_str(),
            ),
            ops,
        ));
    }
    cases.push((
        "paragraph-builds",
        "paragraphs",
        "a bulleted body animated by paragraph, one click each, on a slide that had none",
        vec![(4, json!({"op": "set_timeline", "timeline": "1 click: fade-in #3 ¶1\n2 click: fade-in #3 ¶2\n3 click: fade-in #3 ¶3"}))],
    ));
    cases.push((
        "triggers",
        "triggers",
        "mixed triggers and delays: with, after, delays, an on-load start",
        vec![
            (
                1,
                json!({"op": "add_effect", "effect": "after +0.5s: spin 90° #5 1s", "at": "1"}),
            ),
            (
                1,
                json!({"op": "add_effect", "effect": "with +0.25s: grow-shrink #2", "at": "2"}),
            ),
            (
                2,
                json!({"op": "add_effect", "effect": "after: fade-out #2 1s", "at": "0"}),
            ),
        ],
    ));
    let trans: Vec<(usize, Value)> = [
        "fade 0.7s",
        "fade-black 1.5s",
        "push 1s",
        "push dir=u 1s",
        "wipe dir=r 1s",
        "cut 0.5s",
        "other:checker 2s",
        "fade 2s after 2s",
    ]
    .iter()
    .enumerate()
    .map(|(i, t)| (i + 1, json!({"op": "set_transition", "transition": t})))
    .collect();
    cases.push((
        "transitions",
        "transitions",
        "each transition the writer has, set on the corpus slides in order (slide 1 had none)",
        trans,
    ));
    // transition-kinds.pptx: each slide set to a kind or option other than
    // the one PowerPoint saved there (slide 1 had none, 12 and 13 reveal).
    let kinds: Vec<(usize, Value)> = [
        "pull 1s",
        "pull dir=r 2s",
        "cover dir=u 1s",
        "split orient=vert 1.5s",
        "split dir=in orient=vert 2s",
        "split dir=in 0.5s",
        "split 1s",
        "cut-black 2s after 1s",
        "randomBar 1s",
        "zoom 2s",
        "zoom dir=in 1.5s",
        "checker 1s",
        "cover dir=ld 2s",
    ]
    .iter()
    .enumerate()
    .map(|(i, t)| (i + 1, json!({"op": "set_transition", "transition": t})))
    .collect();
    cases.push((
        "transition-kinds",
        "transition-kinds",
        "each transition kind and option the writer has beyond the transitions deck, one per slide",
        kinds,
    ));
    cases.push((
        "morph",
        "morph",
        "a Morph pair: slide 2 set by-object 2s, slide 3 by-word, slide 4 removed then by-char",
        vec![
            (
                2,
                json!({"op": "set_transition", "transition": "morph by-object 2s"}),
            ),
            (
                3,
                json!({"op": "set_transition", "transition": "morph by-word 1s"}),
            ),
            (4, json!({"op": "set_transition", "transition": "none"})),
            (
                4,
                json!({"op": "set_transition", "transition": "morph by-char 1.5s"}),
            ),
        ],
    ));
    cases.push((
        "keep-lines",
        "entrances",
        "edits around a keep line (boomerang): the effect before it removed, one added after it",
        vec![
            (4, json!({"op": "remove_effect", "at": "1.1"})),
            (
                4,
                json!({"op": "add_effect", "effect": "click: fade-in #2"}),
            ),
        ],
    ));
    for (name, from, what, ops) in cases {
        let bytes = corpus(from);
        let mut pkg = pkg_of(&bytes);
        let ids: Vec<u32> = pkg.deck().unwrap().slides.iter().map(|s| s.id).collect();
        let mut applied = Vec::new();
        for (n, mut op) in ops {
            op["slide"] = json!(ids[n - 1]);
            applied.push(op.clone());
            let mut cx = edit::Cx::new(&mut pkg, &edit::NoFiles, 7);
            let r = edit::apply(&mut cx, &[op.clone()], None).unwrap();
            assert_eq!(r.left(), 0, "{name}: {op}");
            if let Some((_, edit::End::Done(_))) = r.ends.first() {
            } else {
                panic!("{name}: {op}: {:?}", r.ends);
            }
        }
        let deck = pkg.deck().unwrap();
        let mut timelines = serde_map();
        // The slides the operations changed, as deck_read prints them.
        for s in deck
            .slides
            .iter()
            .filter(|s| applied.iter().any(|o| o["slide"] == json!(s.id)))
        {
            timelines.insert(s.id.to_string(), json!(crate::read::timeline_lines(s)));
        }
        let file = format!("a3-timing-{name}.pptx");
        std::fs::write(
            format!("{out}/{file}"),
            written(&bytes, &pkg, &|_| Vec::new()),
        )
        .unwrap();
        index.push(json!({
            "deck": file,
            "from": format!("{from}.pptx"),
            "what": what,
            "ops": applied,
            "timelines": Value::Object(timelines),
        }));
    }
    std::fs::write(
        format!("{out}/a3-timing.json"),
        chimaera_plugin_api::serde_json::to_string_pretty(&index).unwrap(),
    )
    .unwrap();
}

fn serde_map(
) -> chimaera_plugin_api::serde_json::Map<String, chimaera_plugin_api::serde_json::Value> {
    chimaera_plugin_api::serde_json::Map::new()
}

/// `paths-more` slide 2: its four turns written from their text are
/// PowerPoint's own save; its loop (preset 24) is a path of 520 characters,
/// past what the timeline text carries (`PATH_TEXT_MAX`), so it reads as a
/// keep line, and the preset written with a path of its own is PowerPoint's
/// effect but for that path.
#[test]
fn turns_and_the_loop_preset_write_powerpoints_own_effects() {
    let s = slide("paths-more", 2);
    let text = text_of(&s, &s.xml);
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[4].starts_with("keep 5.1 click: path 24/0 #6"),
        "{text}"
    );
    let bare = set_timeline(&s.xml, &s.shapes, "", None).unwrap().xml;
    let w = set_timeline(&bare, &s.shapes, &lines[..4].join("\n"), None).unwrap();
    let (got, want) = (effect_blocks(&w.xml), effect_blocks(&s.xml));
    assert_eq!(got.len(), 4);
    assert_eq!(got[..], want[..4]);
    let no_path = |b: &str| {
        let a = b.find(" path=\"").unwrap() + 7;
        let z = a + b[a..].find('"').unwrap();
        slotted(&format!("{}{}", &b[..a], &b[z..]))
    };
    let w = add_effect(
        &bare,
        &s.shapes,
        None,
        "click: path:24 [M 0 0 C 0.05 0.05 0.1 0 0.05 -0.05 Z] #6 2s",
    )
    .unwrap();
    let got = effect_blocks(&w.xml);
    assert_eq!(got.len(), 1);
    assert_eq!(no_path(&got[0]), no_path(&want[4]));
}

/// Every quoted effect line in `text` (`"click: …"`, `"with …"`,
/// `"after …"`): what a refusal or a description offers to be copied.
fn quoted_lines(text: &str) -> Vec<String> {
    text.split('"')
        .skip(1)
        .step_by(2)
        .filter(|q| ["click", "with", "after"].iter().any(|w| q.starts_with(w)))
        .map(str::to_string)
        .collect()
}

/// A wrong line an agent sent, the refusal it gets and what that refusal
/// offers: each offered line is written on the same slide.
#[test]
fn a_refused_effect_line_ends_with_its_form_and_a_line_that_is_written() {
    let s = slide("paragraphs", 4);
    let cases: &[(&str, &[&str])] = &[
        // The amounts an agent guessed at, as seen in a real run.
        (
            "click: transparency 50% #3",
            &[
                "can't be chosen here (it is written at 50%)",
                "PowerPoint's Animation Pane",
                "click: transparency #3",
            ],
        ),
        (
            "click: grow-shrink #3 to=150%",
            &[
                "right after the name, before the shape",
                "grow-shrink [150%|150%x50%] #id",
                "click: grow-shrink 150% #3 2s",
            ],
        ),
        (
            "click: grow-shrink #3 150%",
            &["right after the name", "click: grow-shrink 150% #3 2s"],
        ),
        (
            "click: grow-shrink #3 to 150%",
            &["to: grow-shrink's size", "click: grow-shrink 150% #3 2s"],
        ),
        ("click: grow-shrink to 150% #3", &["to: grow-shrink's size"]),
        (
            "click: grow-shrink 150 #3",
            &["150: grow-shrink's size is a percentage"],
        ),
        (
            "click: spin #3 90°",
            &[
                "spin's turn is degrees right after the name",
                "click: spin 90° #3 2s",
            ],
        ),
        ("click: spin 90deg #3", &["spin's turn"]),
        (
            "click: fade-in 50% #3",
            &["fade-in takes no amount", "click: fade-in #3 0.5s"],
        ),
        ("fade-in #3 50%", &["fade-in takes no amount"]),
        // Sides.
        (
            "with: wipe-in/up #3",
            &[
                "after the / comes a number",
                "a side is a word after the name: from-top, from-right, from-bottom or from-left",
                "wipe-in is written as:",
            ],
        ),
        (
            "click: fade-in/x #3",
            &["after the / comes a number", "fade-in is written as:"],
        ),
        (
            "click: fade #3",
            &["fade: no effect has that name", "fade-in"],
        ),
        (
            "click: path:999 [M 0 0 L 0.25 0 E] #3",
            &[
                "path:999 is not one of PowerPoint's motion paths this tool writes",
                "path:63 [M 0 0 L 0.25 0 E]",
            ],
        ),
        (
            "click: fly-in #3 from-left",
            &[
                "side right after the name",
                "click: fly-in from-left #3 0.5s",
            ],
        ),
        (
            "click: fly-in left #3",
            &["from-top, from-right, from-bottom or from-left"],
        ),
        (
            "click: fly-in from-up #3",
            &["a side is top, right, bottom or left"],
        ),
        (
            "click: fly-out from-left #3",
            &["an exit goes to-", "click: fly-out to-left #3 0.5s"],
        ),
        ("click: fade-in from-left #3", &["fade-in has no side"]),
        // Durations.
        ("click: fade-in #3 0.5", &["a duration ends in s (0.5s)"]),
        ("click: fade-in #3 500ms", &["a duration is in seconds"]),
        ("click: fade-in #3 dur=0.5s", &["give the duration alone"]),
        (
            "click: fade-in #3 slow",
            &["slow: unexpected", "fade-in #id [¶2|¶2-4|¶bg] [0.5s]"],
        ),
        ("click: fade-in #3 indefinite", &["needs a duration"]),
        ("click: appear #3 0.5s", &["instant", "click: appear #3\""]),
        ("click: transparency #3 2s", &["indefinite", "no duration"]),
        (
            "click: teeter #3 0.333s",
            &["multiple of 0.01s", "click: teeter #3 1s"],
        ),
        // Delays and triggers.
        (
            "click +0.5: fade-in #3",
            &[
                "a delay is seconds with s, like +0.5s",
                "click|with|after [+0.5s]:",
            ],
        ),
        ("after 0.5s: fade-in #3", &["with its plus"]),
        ("delay=0.5s: fade-in #3", &["with its plus"]),
        (
            "click: fade-in #3 +0.5s",
            &["a delay goes in front, before the colon"],
        ),
        (
            "with-previous: fade-in #3",
            &["the trigger is click, with or after"],
        ),
        (
            "on-click: fade-in #3",
            &["the trigger is click, with or after"],
        ),
        ("click fade-in #3", &["a colon ends the trigger"]),
        ("click: fade-in #3 with", &["the trigger goes in front"]),
        // Repeat, paragraphs, part, sets=.
        (
            "click: fade-in #3 repeat=2",
            &["can't be written here", "Animation Pane"],
        ),
        ("click: fade-in #3 loop", &["can't be written here"]),
        (
            "click: fade-in #3¶2",
            &["a space goes between the shape and ¶"],
        ),
        ("click: fade-in ¶2 #3", &["the shape comes first"]),
        (
            "click: fade-in #3 p2",
            &["a paragraph is ¶2, a range ¶2-4, or ¶bg"],
        ),
        (
            "click: fade-in #3 ¶2,4",
            &["a paragraph is ¶2, a range ¶2-4, or ¶bg"],
        ),
        ("click: fade-in #3 ¶0", &["counts from 1"]),
        (
            "click: fade-in #3 ¶9",
            &["has 3 paragraphs", "click: fade-in #3 0.5s"],
        ),
        (
            "click: fade-in #3 part",
            &["part of #3 can't be written yet"],
        ),
        ("click: fade-in #3 part=2", &["part takes nothing after it"]),
        ("click: fade-in #3 sets=hidden", &["leave sets= out"]),
        (
            "click: fade-in #3 sets=show",
            &["sets=visible, hidden or none"],
        ),
        // Names.
        (
            "click: fade #3",
            &["fade-in or fade-out", "Names written: appear, fade-in"],
        ),
        (
            "click: fly-in-left #3",
            &["fly-in from-left (the side is a word of its own)"],
        ),
        ("click: grow #3", &["The name may be grow-shrink"]),
        (
            "click: blorp #3",
            &[
                "Names written:",
                "fill-color/2",
                "path:N",
                "click: fade-in #3 0.5s",
            ],
        ),
        (
            "click: fill-color #3",
            &[
                "the person can add it in PowerPoint's Animation Pane. Written here: fill-color/2; if you use it instead, say so",
                "accent 2",
                "click: fill-color/2 #3 2s",
            ],
        ),
        (
            "click: fill-color/2 #3 red",
            &[
                "red: fill-color is written in the theme's accent 2 only",
                "no other colour",
            ],
        ),
        (
            "click: zoom-in/32 #3",
            &["Written here: zoom-in or zoom-in/528; if you use one instead, say so"],
        ),
        ("click: entr 25/0 #3", &["keep line", "An effect line:"]),
        // Paths.
        (
            "click: path #3",
            &[
                "needs its path",
                "63 line right",
                "click: path:63 [M 0 0 L 0.25 0 E] #3 2s",
            ],
        ),
        (
            "click: path [M 0 0 L 0.1 0 E] #3",
            &[
                "a motion path is written with the number of one of PowerPoint's own paths",
                "24 loop de loop",
            ],
        ),
        (
            "click: path:63 #3 [M 0 0 L 0.1 0 E]",
            &["comes right after path:N, before the shape"],
        ),
        // Shapes.
        (
            "click: fade-in #99",
            &["not a shape on this slide", "click: fade-in #2 0.5s"],
        ),
        ("click: fade-in", &["needs its shape"]),
        ("click: fade-in #3 #4", &["one shape per effect"]),
        (
            "click: grow-shrink 0% #3",
            &[
                "between 0.001% and 100000%",
                "click: grow-shrink 150% #3 2s",
            ],
        ),
        // An exit's side is a to- word, whatever the agent wrote.
        (
            "click: fly-out #3 to-left",
            &[
                "fly-out needs its side right after the name: to-top, to-right, to-bottom or to-left",
                "click: fly-out to-left #3 0.5s",
            ],
        ),
        (
            "click: fly-out/4 #3 from-right",
            &["from-right: the side comes right after the name (fly-out to-right #id)"],
        ),
        (
            "click: fly-in/4 #3 to-top",
            &["to-top: the side comes right after the name (fly-in from-top #id)"],
        ),
        (
            "click: fly-out/left #3",
            &[
                "a side is a word after the name: to-top, to-right, to-bottom or to-left (fly-out to-left #id)",
                "fly-out is written as: fly-out to-top|to-right|to-bottom|to-left",
            ],
        ),
        // A step copied from deck_read.
        (
            "2 click: fade-in #3",
            &[
                "2: the step goes in at, not in the line: \"at\": \"2.1\" makes it click 2",
                "the line starts with its trigger: \"click: fade-in #3\"",
            ],
        ),
        (
            "1 with: fade-in #3",
            &["\"at\": 1 adds it at the end of click 1", "\"with: fade-in #3\""],
        ),
        (
            "2 click: fade-in #3 50%",
            &["2: the step goes in at (\"at\": 2)", "fade-in takes no amount"],
        ),
        // Names.
        (
            "click: grow/shrink #3",
            &["grow/shrink: no effect has that name", "The name may be grow-shrink."],
        ),
        (
            "click: Fade-In #3",
            &["Fade-In: no effect has that name", "The name may be fade-in (names are lower case)."],
        ),
        (
            "click: Fade #3",
            &["The name may be fade-in or fade-out (names are lower case)."],
        ),
        // A number where the shape goes, or after it.
        (
            "click: transparency 50 #3",
            &["50: transparency's amount can't be chosen here (it is written at 50%)"],
        ),
        (
            "click: transparency #3 50",
            &["50: transparency's amount can't be chosen here"],
        ),
        (
            "click: fade-in 50 #3",
            &["50: the shape goes here, like #5 (a duration ends in s and comes after the shape)"],
        ),
        ("click: appear 50 #3", &["50: the shape goes here, like #5."]),
        (
            "click: appear #3 0.5",
            &["0.5: appear is instant and takes no duration", "click: appear #3\""],
        ),
        ("click: teeter #3 5", &["5: a duration ends in s (5s)"]),
        // Words the lead must not guess at.
        (
            "click: fill-color red #3",
            &["red: fill-color is written in the theme's accent 2 only", "fill-color/2 #id"],
        ),
        (
            "click: fill-color/2 accent3 #3",
            &["accent3: fill-color is written in the theme's accent 2 only"],
        ),
        (
            "click: fill-color/2 #3 #ff0000",
            &["#ff0000: fill-color is written in the theme's accent 2 only"],
        ),
        ("click: fade-in blue #3", &["blue: the shape goes here, like #5"]),
        (
            "click: grow-shrink 150%x #3",
            &["150%x: grow-shrink's size is a percentage, like 150%, or a width and a height, like 150%x50%"],
        ),
        (
            "click: grow-shrink 150x50% #3",
            &["150x50%: grow-shrink's size is a percentage, like 150%"],
        ),
    ];
    for (line, wants) in cases {
        let m = bad(add_effect(&s.xml, &s.shapes, None, line));
        for w in *wants {
            assert!(m.contains(w), "{line}: {m:?} lacks {w:?}");
        }
        assert!(m.len() < 1200, "{line}: {} bytes", m.len());
        for ex in quoted_lines(&m) {
            add_effect(&s.xml, &s.shapes, None, &ex)
                .unwrap_or_else(|e| panic!("{line}: offered {ex:?}, refused: {e:?}"));
        }
    }
    // The same in a whole timeline: the line it was about, and its form.
    let m = bad(set_timeline(
        &s.xml,
        &s.shapes,
        "1 click: fade-in #2\n2 click: transparency 50% #3",
        None,
    ));
    assert!(m.starts_with("line 2: 50%: transparency's amount"), "{m}");
    assert!(m.contains("\"2 click: transparency #3\""), "{m}");
    let m = bad(set_timeline(
        &s.xml,
        &s.shapes,
        "1 click: spin #2 90°",
        None,
    ));
    assert!(m.contains("\"1 click: spin 90° #2 2s\""), "{m}");
    // A refused `at` says the form it takes.
    let m = bad(add_effect(
        &s.xml,
        &s.shapes,
        Some("click 2"),
        "with: fade-in #3",
    ));
    assert!(m.contains("(\"2.1\")") && m.contains("leave at out"), "{m}");
}

/// Every form's example is written, on every name the writer writes.
#[test]
fn every_form_example_is_written() {
    let s = slide("paragraphs", 4);
    for n in forms::names().split(", ") {
        let base = n.split(['/', ':']).next().unwrap();
        let ex = forms::example(base, 3).unwrap();
        add_effect(&s.xml, &s.shapes, None, &ex).unwrap_or_else(|e| panic!("{ex}: {e:?}"));
        let tail = forms::tail(&timing::Within::Named(base.into()), Some(3), None);
        assert!(tail.contains(&ex), "{tail}");
    }
}

/// The effect lines the guide and deck_edit's operation lines show are
/// written (their shape ids moved to one on the test slide).
#[test]
fn every_effect_line_the_descriptions_show_is_written() {
    let s = slide("paragraphs", 4);
    let on_slide = |l: &str| {
        let mut out = String::new();
        let mut rest = l;
        while let Some(at) = rest.find('#') {
            out.push_str(&rest[..=at]);
            rest = rest[at + 1..].trim_start_matches(|c: char| c.is_ascii_digit());
            out.push('3');
        }
        out.push_str(rest);
        out
    };
    let guide = include_str!("../guide.md").replace("\n  ", " ");
    let ops: String = crate::edit_tool::OP_LINES
        .lines()
        .filter(|l| l.starts_with("add_effect") || l.starts_with("set_timeline"))
        .collect();
    let mut n = 0;
    for (whose, text) in [("guide.md", guide.as_str()), ("OP_LINES", ops.as_str())] {
        for q in text.split('"').skip(1).step_by(2) {
            let line = on_slide(q);
            if ["click", "with", "after"].iter().any(|w| q.starts_with(w)) && q.contains(':') {
                add_effect(&s.xml, &s.shapes, None, &line)
                    .unwrap_or_else(|e| panic!("{whose}: {q:?}: {e:?}"));
                n += 1;
            } else if q.starts_with("1 click:") {
                set_timeline(&s.xml, &s.shapes, &line.replace("\\n", "\n"), None)
                    .unwrap_or_else(|e| panic!("{whose}: {q:?}: {e:?}"));
                n += 1;
            }
        }
    }
    assert!(n >= 12, "{n} lines");
}

/// A refusal repeats an agent's word cut short: a line may be 4 KiB.
#[test]
fn a_refusal_repeats_a_long_word_cut_short() {
    let s = slide("paragraphs", 4);
    let long = "x".repeat(1500);
    for line in [
        format!("click: fade-in #3 {long}"),
        format!("click: fade-in {long} #3"),
        format!("click: {long} #3"),
        format!("click: fade-in/{long} #3"),
        format!("{long}: fade-in #3"),
        format!("click: grow-shrink {long}% #3"),
        format!("click: fade-in #3 0.5s {long} {long}"),
    ] {
        let m = bad(add_effect(&s.xml, &s.shapes, None, &line));
        assert!(m.contains("…"), "{m}");
        assert!(m.len() < 1400, "{} bytes: {m}", m.len());
    }
    let m = bad(set_timeline(
        &s.xml,
        &s.shapes,
        &format!("1 click: fade-in #3 {long}"),
        None,
    ));
    assert!(m.len() < 1400, "{} bytes", m.len());
}

/// A shape that isn't on the slide: the shapes it has, at most 8 of
/// them, and how many more, before the form.
#[test]
fn a_missing_shape_lists_a_few_of_the_slides_shapes() {
    let s = slide("paragraphs", 4);
    let mut shapes = s.shapes.clone();
    for id in 100..130 {
        shapes.push(ShapeInfo {
            id,
            name: format!("{} {id}", "a long shape name ".repeat(5)),
            paras: 1,
        });
    }
    let named = shapes
        .iter()
        .filter(|s| s.paras > 0 || !s.name.is_empty())
        .count();
    let m = bad(add_effect(&s.xml, &shapes, None, "click: fade-in #99"));
    assert!(m.contains(&format!("and {} more", named - 8)), "{m}");
    assert_eq!(m.matches(", #").count(), 7, "{m}");
    assert!(m.contains("fade-in is written as:"), "{m}");
}

/// grow-shrink's width and height, as its form offers them, are written.
#[test]
fn a_grow_shrink_of_width_and_height_is_written() {
    let s = slide("paragraphs", 4);
    let w = add_effect(&s.xml, &s.shapes, None, "click: grow-shrink 150%x50% #3").unwrap();
    assert!(w.line.contains("grow-shrink 150%x50% #3"), "{}", w.line);
}

/// One form's choices as lines: `a|b`, `[optional]` and the `/N` variants
/// it lists, each line on shape #3.
fn form_lines(form: &str) -> Vec<String> {
    let (head, _) = form.split_once(": ").unwrap_or((form, ""));
    // The path's [M …] is the path itself, not an optional part.
    let head = head.replace("[M 0 0 L 0.25 0 E]", "PATH");
    let mut lines = vec![String::new()];
    for tok in head.split_whitespace() {
        let choices: Vec<String> = if tok == "PATH" {
            vec!["[M 0 0 L 0.25 0 E]".into()]
        } else if tok == "#id" {
            vec!["#3".into()]
        } else if tok.starts_with('(') {
            // `(instant: no duration)` is said, not written.
            break;
        } else if let Some(inner) = tok.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            std::iter::once(String::new())
                .chain(inner.split('|').map(str::to_string))
                .collect()
        } else if let Some((base, alts)) = tok.split_once('[') {
            // `zoom-in[/528]`: the name, or the name with a variant.
            std::iter::once(base.to_string())
                .chain(
                    alts.trim_end_matches(']')
                        .split('|')
                        .map(|a| format!("{base}{a}")),
                )
                .collect()
        } else {
            tok.split('|').map(str::to_string).collect()
        };
        lines = lines
            .iter()
            .flat_map(|l| {
                choices.iter().map(move |c| {
                    if c.is_empty() {
                        l.clone()
                    } else if l.is_empty() {
                        c.clone()
                    } else {
                        format!("{l} {c}")
                    }
                })
            })
            .collect();
    }
    lines
}

/// Every form's choices are written: the forms are bound to the parser
/// and the writer, not only their examples.
#[test]
fn every_choice_a_form_offers_is_written() {
    let s = slide("paragraphs", 4);
    let mut n = 0;
    for name in forms::names().split(", ") {
        let base = name.split(['/', ':']).next().unwrap();
        let form = forms::form(base).unwrap();
        let mut lines = form_lines(&form);
        if base == "path" {
            // `path:N`: N is each preset the form lists.
            lines = stencil::PATHS
                .iter()
                .flat_map(|(p, _)| {
                    lines
                        .iter()
                        .map(move |l| l.replace("path:N", &format!("path:{p}")))
                })
                .collect();
        }
        assert!(!lines.is_empty(), "{form}");
        for l in lines {
            // The test slide's #3 has 3 paragraphs: a range within them.
            let line = format!("click: {}", l.replace("¶2-4", "¶2-3"));
            add_effect(&s.xml, &s.shapes, None, &line)
                .unwrap_or_else(|e| panic!("{form}\n{line}: {e:?}"));
            n += 1;
        }
    }
    assert!(n > 200, "{n} lines");
}

/// In a timeline, a refusal's example is the line its step would be:
/// put in place of the refused line, the timeline is written.
#[test]
fn a_timeline_refusal_gives_its_example_as_a_timeline_line() {
    let s = slide("paragraphs", 4);
    for (text, bad_line) in [
        ("1 click: fade-in #2\n2 click: transparency 50% #3", 2),
        ("1 click: fade-in #2\n2 click: blorp #3", 2),
        ("1 click: spin #2 90°", 1),
        ("1 click: fade-in #2\n2 click: appear #3 0.5s", 2),
        ("1 click: fade-in #2\n2 click: fill-color #3", 2),
        ("1 click: fade-in #2\n2 click: fade-in #99", 2),
    ] {
        let m = bad(set_timeline(&s.xml, &s.shapes, text, None));
        let offered = m
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|q| q.starts_with(&format!("{bad_line} click: ")))
            .map(str::to_string)
            .collect::<Vec<_>>();
        assert!(!offered.is_empty(), "{text}: {m}");
        assert!(
            !m.contains("\"click: ") && !m.contains("\"with +0.5s:"),
            "{text}: an add_effect line offered: {m}"
        );
        for ex in offered {
            let mut lines: Vec<&str> = text.lines().collect();
            lines[bad_line - 1] = &ex;
            set_timeline(&s.xml, &s.shapes, &lines.join("\n"), None)
                .unwrap_or_else(|e| panic!("{text}: offered {ex:?}, refused: {e:?}"));
        }
    }
}

/// A with: or after: effect on a line of its own (as an agent wrote it,
/// bare and after its click's number) is answered with where it goes: the
/// line of its click, after " ; ", given whole; that line is written.
#[test]
fn a_lone_with_line_is_answered_with_the_line_of_its_click() {
    let s = slide("paragraphs", 4);
    // (refused text, the line the answer ends with, the text with it in place)
    for (text, offered, fixed) in [
        (
            "1 click: fade-in #2 0.5s\nwith: fade-in #3 0.5s",
            "1 click: fade-in #2 0.5s ; with: fade-in #3 0.5s",
            "",
        ),
        (
            "1 click: fade-in #2 0.5s\n1 with: fade-in #3 0.5s",
            "1 click: fade-in #2 0.5s ; with: fade-in #3 0.5s",
            "",
        ),
        (
            "1 click: fade-in #2\n2 click: appear #2\nafter +0.5s: fade-in #3",
            "2 click: appear #2 ; after +0.5s: fade-in #3",
            "1 click: fade-in #2\n2 click: appear #2 ; after +0.5s: fade-in #3",
        ),
        // `1 with:` continues click 1, not the last click.
        (
            "1 click: fade-in #2\n2 click: appear #2\n1 with: fade-in #3",
            "1 click: fade-in #2 ; with: fade-in #3",
            "1 click: fade-in #2 ; with: fade-in #3\n2 click: appear #2",
        ),
        (
            "1 click: fade-in #2\n2 click: appear #2\n1 with: transparency 30% #3",
            "1 click: fade-in #2 ; with: transparency #3",
            "1 click: fade-in #2 ; with: transparency #3\n2 click: appear #2",
        ),
        (
            "on-load: fade-in #2\nwith: fade-in #3",
            "on-load: fade-in #2 ; with: fade-in #3",
            "",
        ),
        ("with: fade-in #3 0.5s", "on-load: fade-in #3 0.5s", ""),
        (
            "after +0.5s: fade-in #3",
            "on-load after +0.5s: fade-in #3",
            "",
        ),
        ("with +0.5s: fade-in #3", "on-load +0.5s: fade-in #3", ""),
        // The effect itself can't be read: that is said, and the form's
        // example continues the click's line.
        (
            "1 click: fade-in #2\nwith: transparency 30% #3",
            "1 click: fade-in #2 ; with: transparency #3",
            "",
        ),
    ] {
        let m = bad(set_timeline(&s.xml, &s.shapes, text, None));
        assert!(m.contains("continues the line of the click"), "{text}: {m}");
        assert!(
            m.trim_end_matches('.').ends_with(&format!("\"{offered}\"")),
            "{text}: {m}"
        );
        let fixed = if fixed.is_empty() { offered } else { fixed };
        set_timeline(&s.xml, &s.shapes, fixed, None)
            .unwrap_or_else(|e| panic!("{text}: offered {fixed:?}, refused: {e:?}"));
    }
}
