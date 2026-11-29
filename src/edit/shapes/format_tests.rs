//! `format_text`, the paragraph properties on `set_text`, `add_text` and
//! `add_slide`, inserting and appending paragraphs, and `duplicate_slide`
//! without animation, on decks PowerPoint saved (the timing corpus) and
//! the curated themes' sample decks.

use chimaera_plugin_api::serde_json::{json, Value};

use crate::edit::testkit::{corpus, pkg_of};
use crate::edit::{Cx, Done, Fail, NoFiles, Pkg};
use crate::pptx::{Bullet, Deck, Shape};
use crate::read;

fn theme(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/themes/out/{name}-sample.pptx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn run(pkg: &mut Pkg, op: &Value) -> Result<Done, Fail> {
    let mut cx = Cx::new(pkg, &NoFiles, 7);
    crate::edit::apply_one(&mut cx, op)
}

fn ok(pkg: &mut Pkg, op: Value) -> Done {
    let d = run(pkg, &op).unwrap_or_else(|e| panic!("{op}: {e:?}"));
    pkg.deck().expect("the deck still reads");
    d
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
    let before = pkg.changes();
    match run(pkg, &op) {
        Err(Fail::Gone(s)) => {
            assert_eq!(pkg.changes(), before, "a refusal changed the package");
            s
        }
        other => panic!("{op}: expected Gone, got {other:?}"),
    }
}

fn part_of(pkg: &Pkg, slide: u32) -> String {
    crate::edit::slide_at(pkg, slide).unwrap().part
}

fn xml(pkg: &Pkg, slide: u32) -> String {
    pkg.text(&part_of(pkg, slide)).unwrap().to_string()
}

fn shape(deck: &Deck, slide: u32, id: u32) -> Shape {
    deck.slides
        .iter()
        .find(|s| s.id == slide)
        .unwrap()
        .shapes
        .iter()
        .find(|s| s.id == id)
        .unwrap()
        .clone()
}

/// The parts the edits changed (none added or removed).
fn changed(pkg: &Pkg) -> Vec<String> {
    let c = pkg.changes();
    assert!(c.added.is_empty() && c.removed.is_empty());
    let mut n: Vec<String> = c.replaced.into_iter().map(|(n, _)| n).collect();
    n.sort();
    n
}

/// The XML with every `a:pPr`, `a:rPr` and `a:endParaRPr` element taken
/// out: what a formatting change must leave byte for byte.
fn skeleton(xml: &str) -> String {
    let mut s = xml.to_string();
    for tag in ["a:pPr", "a:rPr", "a:endParaRPr"] {
        let open = format!("<{tag}");
        while let Some(at) = s.match_indices(&open).map(|(i, _)| i).find(|i| {
            let next = s.as_bytes()[i + open.len()];
            next == b' ' || next == b'/' || next == b'>'
        }) {
            let open_end = at + s[at..].find('>').unwrap() + 1;
            let end = if s[..open_end].ends_with("/>") {
                open_end
            } else {
                let close = format!("</{tag}>");
                open_end + s[open_end..].find(&close).unwrap() + close.len()
            };
            s.replace_range(at..end, "");
        }
    }
    s
}

/// The full view's lines of a slide.
fn lines(pkg: &Pkg, slide: u32) -> String {
    let d = pkg.deck().unwrap();
    let s = d.slides.iter().find(|s| s.id == slide).unwrap();
    read::inventory(s).join("\n")
}

// ---- format_text ----

#[test]
fn bullets_on_a_text_box_as_the_bullets_button_writes_them() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let before = xml(&pkg, 256);
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "bullets": "•"}),
    );
    assert_eq!(
        d.line,
        "slide 256 #3 \"Body\": ¶1-3 formatted (bullet •); now ¶1-3 bullet • · 28 pt · tx1"
    );
    let after = xml(&pkg, 256);
    assert!(after.contains("<a:p><a:pPr marL=\"285750\" indent=\"-285750\"><a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/></a:pPr><a:r><a:rPr sz=\"2800\"/><a:t>First point</a:t></a:r></a:p>"), "{after}");
    assert_eq!(skeleton(&before), skeleton(&after));
    assert_eq!(changed(&pkg), [part_of(&pkg, 256)]);
    let deck = pkg.deck().unwrap();
    let s = shape(&deck, 256, 3);
    assert!(s
        .paras
        .iter()
        .all(|p| p.bullet == Bullet::Char("•".into()) && p.bullet_own));
    let l = lines(&pkg, 256);
    assert!(
        l.contains("    ¶2 \"Second point\" · bullet • · 28 pt · tx1"),
        "{l}"
    );

    // Numbered, then none, then a dash on one paragraph each.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 1, "bullets": "number"}),
    );
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": "2", "bullets": "none"}),
    );
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": [3], "bullets": "–"}),
    );
    assert!(
        d.line.ends_with("now ¶3 bullet – · 28 pt · tx1"),
        "{}",
        d.line
    );
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:pPr marL=\"342900\" indent=\"-342900\"><a:buFont typeface=\"+mj-lt\"/><a:buAutoNum type=\"arabicPeriod\"/></a:pPr>"), "{x}");
    // Off: the hang the bullet brought goes with it.
    assert!(
        x.contains("<a:pPr marL=\"0\" indent=\"0\"><a:buNone/></a:pPr><a:r><a:rPr sz=\"2800\"/><a:t>Second point"),
        "{x}"
    );
    assert!(x.contains("<a:buChar char=\"–\"/>"));
    let l = lines(&pkg, 256);
    assert!(l.contains("¶1 \"First point\" · numbered · 28 pt"), "{l}");
    assert!(l.contains("¶2 \"Second point\" · no bullet · 28 pt"), "{l}");
    // Back to the layout's (a text box has none): the bullet buttons'
    // indents go too.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "bullets": "layout"}),
    );
    let x = xml(&pkg, 256);
    assert_eq!(x.matches("<a:pPr/>").count(), 3, "{x}");
    assert_eq!(skeleton(&before), skeleton(&x));
    let s = shape(&pkg.deck().unwrap(), 256, 3);
    assert!(s
        .paras
        .iter()
        .all(|p| p.bullet == Bullet::None && !p.bullet_own));
}

/// The part with the list style of the shape after `after` replaced.
fn set_lst(pkg: &mut Pkg, part: &str, after: &str, lst: &str) {
    let x = pkg.text(part).unwrap().to_string();
    let at = x.find(after).unwrap();
    let from = at + x[at..].find("<a:lstStyle").unwrap();
    let to = if x[from..].starts_with("<a:lstStyle/>") {
        from + "<a:lstStyle/>".len()
    } else {
        from + x[from..].find("</a:lstStyle>").unwrap() + "</a:lstStyle>".len()
    };
    let mut y = x.clone();
    y.replace_range(from..to, lst);
    pkg.set(part, y.into_bytes()).unwrap();
}

/// R14: `(layout)` only for a bullet from the layout's or master's
/// placeholder; one from the shape's own list style or the master's text
/// styles is `(inherited)`.
#[test]
fn an_inherited_bullet_says_where_it_comes_from() {
    let first = "¶1 \"Same day length and day temperature in both chambers\" · bullet ";
    let body = "<p:ph type=\"body\" idx=\"1\"";
    // The layout's placeholder says it.
    let pkg = pkg_of(&theme("academic"));
    assert!(lines(&pkg, 259).contains(&format!("{first}• (layout)")));
    // Without it, the master's placeholder does.
    let mut pkg = pkg_of(&theme("academic"));
    set_lst(
        &mut pkg,
        "ppt/slideLayouts/slideLayout3.xml",
        body,
        "<a:lstStyle/>",
    );
    let l = lines(&pkg, 259);
    assert!(l.contains(&format!("{first}• (layout)")), "{l}");
    // Without both, the master's body text style: inherited.
    set_lst(
        &mut pkg,
        "ppt/slideMasters/slideMaster1.xml",
        body,
        "<a:lstStyle/>",
    );
    let l = lines(&pkg, 259);
    assert!(l.contains(&format!("{first}• (inherited)")), "{l}");
    assert!(
        l.contains("¶4 \"n = 96 plants per condition\" · bullet – (inherited) · level 1"),
        "{l}"
    );
    // The shape's own list style, over the layout's: inherited.
    let mut pkg = pkg_of(&theme("academic"));
    let part = part_of(&pkg, 259);
    set_lst(
        &mut pkg,
        &part,
        body,
        "<a:lstStyle><a:lvl1pPr><a:buChar char=\"◦\"/></a:lvl1pPr></a:lstStyle>",
    );
    let l = lines(&pkg, 259);
    assert!(l.contains(&format!("{first}◦ (inherited)")), "{l}");
    assert!(l.contains("· bullet – (layout) · level 1"), "{l}");
}

#[test]
fn a_body_placeholder_inherits_bullets_and_can_drop_them() {
    let mut pkg = pkg_of(&theme("academic"));
    let l = lines(&pkg, 259);
    assert!(
        l.contains("¶1 \"Same day length and day temperature in both chambers\" · bullet • (layout) · 24 pt · tx2"),
        "{l}"
    );
    assert!(
        l.contains("¶4 \"n = 96 plants per condition\" · bullet – (layout) · level 1"),
        "{l}"
    );
    let before = xml(&pkg, 259);
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "259/3", "paras": 1, "bullets": "none"}),
    );
    assert!(
        d.line.ends_with("now ¶1 no bullet · 24 pt · tx2"),
        "{}",
        d.line
    );
    let x = xml(&pkg, 259);
    // The layout's hang is undone with the bullet, as PowerPoint's
    // Bullets button leaves a body paragraph.
    assert!(
        x.contains("<a:p><a:pPr marL=\"0\" indent=\"0\"><a:buNone/></a:pPr><a:r><a:t>Same day"),
        "{x}"
    );
    // A character on a paragraph that already hangs keeps its indent.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "259/3", "paras": 2, "bullets": "■"}),
    );
    let x = xml(&pkg, 259);
    assert!(x.contains("<a:pPr><a:buFont typeface=\"Arial\"/><a:buChar char=\"■\"/></a:pPr><a:r><a:t>The delay"), "{x}");
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "259/3", "paras": "1-2", "bullets": "layout"}),
    );
    // Back to the layout's: the file is as it was.
    assert_eq!(xml(&pkg, 259), before);
    assert!(changed(&pkg).is_empty());
}

#[test]
fn levels_alignment_spacing_and_character_properties() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let before = xml(&pkg, 256);
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": "2-3", "level": 1, "align": "center",
               "bold": true, "italic": true, "underline": true, "size": 20.5, "color": "accent2",
               "line_spacing": 1.5, "space_before": 6}),
    );
    assert!(
        d.line.ends_with(
            "now ¶2-3 no bullet · level 1 · center · 20.5 pt · bold · italic · underline · accent2"
        ),
        "{}",
        d.line
    );
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:p><a:pPr lvl=\"1\" algn=\"ctr\"><a:lnSpc><a:spcPct val=\"150000\"/></a:lnSpc><a:spcBef><a:spcPts val=\"600\"/></a:spcBef></a:pPr><a:r><a:rPr sz=\"2050\" b=\"1\" i=\"1\" u=\"sng\"><a:solidFill><a:schemeClr val=\"accent2\"/></a:solidFill></a:rPr><a:t>Second point</a:t></a:r></a:p>"), "{x}");
    assert_eq!(skeleton(&before), skeleton(&x));
    // Off is written as off (an inherited bold must be switchable off); a
    // colour replaces the fill, never adds a second; level 0 drops lvl.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "bold": false, "underline": false,
               "color": "1f4e79", "level": 0, "align": "justify"}),
    );
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:pPr algn=\"just\">"), "{x}");
    assert!(x.contains("<a:rPr sz=\"2050\" b=\"0\" i=\"1\" u=\"none\"><a:solidFill><a:srgbClr val=\"1F4E79\"/></a:solidFill></a:rPr><a:t>Second point"), "{x}");
    let l = lines(&pkg, 256);
    assert!(
        l.contains("¶2 \"Second point\" · no bullet · justify · 20.5 pt · italic · #1F4E79"),
        "{l}"
    );
    assert_eq!(changed(&pkg), [part_of(&pkg, 256)]);
}

#[test]
fn text_picks_words_and_splits_runs_at_their_ends() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let before = xml(&pkg, 256);
    // In the middle of a run.
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "text": "cond", "bold": true}),
    );
    assert!(
        d.line.contains("\"cond\" in ¶2 formatted (bold)"),
        "{}",
        d.line
    );
    assert!(d.line.ends_with("bold mixed · tx1"), "{}", d.line);
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:r><a:rPr sz=\"2800\"/><a:t>Se</a:t></a:r><a:r><a:rPr sz=\"2800\" b=\"1\"/><a:t>cond</a:t></a:r><a:r><a:rPr sz=\"2800\"/><a:t> point</a:t></a:r>"), "{x}");
    let s = shape(&pkg.deck().unwrap(), 256, 3);
    assert_eq!(s.paras[1].text(), "Second point");
    // At a run's start and end: the whole run, no split.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "text": "Se", "italic": true}),
    );
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "text": " point", "underline": true}),
    );
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:r><a:rPr sz=\"2800\" i=\"1\"/><a:t>Se</a:t></a:r><a:r><a:rPr sz=\"2800\" b=\"1\"/><a:t>cond</a:t></a:r><a:r><a:rPr sz=\"2800\" u=\"sng\"/><a:t> point</a:t></a:r>"), "{x}");
    // Across two runs: each one's part.
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "text": "ond po", "color": "accent1"}),
    );
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:t>c</a:t></a:r><a:r><a:rPr sz=\"2800\" b=\"1\"><a:solidFill><a:schemeClr val=\"accent1\"/></a:solidFill></a:rPr><a:t>ond</a:t></a:r><a:r><a:rPr sz=\"2800\" u=\"sng\"><a:solidFill><a:schemeClr val=\"accent1\"/></a:solidFill></a:rPr><a:t> po</a:t></a:r><a:r><a:rPr sz=\"2800\" u=\"sng\"/><a:t>int</a:t></a:r>"), "{x}");
    let s = shape(&pkg.deck().unwrap(), 256, 3);
    assert_eq!(s.text(), "First point\nSecond point\nThird point");
    // Outside the body nothing moved; the other paragraphs are untouched.
    let (a, b) = (
        before.find("Second").unwrap(),
        x.find("<a:r><a:rPr sz=\"2800\" i=\"1\"/>").unwrap(),
    );
    assert_eq!(
        before[..a - "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>".len()],
        x[..b - "<a:p>".len()]
    );
    assert!(x.ends_with(
        &before[before
            .find("</a:p><a:p><a:r><a:rPr sz=\"2800\"/><a:t>Third")
            .unwrap()
            + "</a:p>".len()..]
    ));
    // A paragraph without the words is gone, saying what it holds.
    let g = gone(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "text": "Third", "bold": true, "paras": "1-3"}),
    );
    assert!(g.contains("¶1 holds \"First point\""), "{g}");
    let g = gone(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "text": "warm", "bold": true}),
    );
    assert_eq!(
        g,
        "slide 256 #3 \"Body\": no paragraph holds \"warm\": deck_read shows its text now"
    );
}

/// R5: `text` without `paras` formats the paragraphs that hold it, and
/// says which; with `paras`, every one named must hold it.
#[test]
fn text_without_paras_formats_the_paragraphs_that_hold_it() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let before = xml(&pkg, 256);
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "text": "Second", "bold": true}),
    );
    assert!(
        d.line
            .starts_with("slide 256 #3 \"Body\": \"Second\" in ¶2 formatted (bold)"),
        "{}",
        d.line
    );
    let x = xml(&pkg, 256);
    assert!(
        x.contains("<a:rPr sz=\"2800\" b=\"1\"/><a:t>Second</a:t>"),
        "{x}"
    );
    assert_eq!(x.matches("b=\"1\"").count(), 1, "{x}");
    assert_eq!(
        before.replace("<a:t>Second point</a:t>", ""),
        x.replace(
            "<a:t>Second</a:t></a:r><a:r><a:rPr sz=\"2800\"/><a:t> point</a:t>",
            ""
        )
        .replace("<a:rPr sz=\"2800\" b=\"1\"/>", "<a:rPr sz=\"2800\"/>")
    );
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "text": "point", "italic": true}),
    );
    assert!(
        d.line.contains("\"point\" in ¶1-3 formatted (italic)"),
        "{}",
        d.line
    );
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "text": "ir", "underline": true}),
    );
    assert!(d.line.contains("\"ir\" in ¶1, ¶3 formatted"), "{}", d.line);
    // With `paras`, a named paragraph without it is refused as before.
    let g = gone(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": [1, 2], "text": "ir", "bold": true}),
    );
    assert!(
        g.contains("¶2 holds \"Second point\", which has no \"ir\""),
        "{g}"
    );
    // A table cell the same.
    let mut pkg = pkg_of(&corpus("objects"));
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "cell": [1, 2], "text": "c2", "bold": true}),
    );
    assert_eq!(
        d.line,
        "slide 256 #3 \"Table\": \"c2\" in cell 1,2 ¶1 formatted: bold"
    );
    let g = gone(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "cell": [1, 2], "text": "zz", "bold": true}),
    );
    assert_eq!(
        g,
        "slide 256 #3 \"Table\" cell 1,2: no paragraph holds \"zz\": deck_read shows its text now"
    );
}

/// R10: a paragraph-property edit whose splices collide is refused, not
/// dropped while the line says "formatted". (Two spaces before an
/// attribute, which PowerPoint never writes: the new `lvl` lands inside
/// the dropped `indent`'s span.)
#[test]
fn a_paragraph_property_edit_that_cannot_splice_is_refused() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let part = part_of(&pkg, 256);
    let x = xml(&pkg, 256);
    let at = x.find("<a:p><a:r><a:rPr sz=\"2800\"/><a:t>First").unwrap() + "<a:p>".len();
    let mut y = x.clone();
    y.insert_str(at, "<a:pPr marL=\"0\"  indent=\"0\"/>");
    pkg.set(&part, y.into_bytes()).unwrap();
    pkg.deck().unwrap();
    let b = bad(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 1, "bullets": "layout", "level": 2}),
    );
    assert!(
        b.starts_with("a paragraph's properties could not be changed (edits overlap"),
        "{b}"
    );
}

/// R11: a bullet is never a character XML 1.0 forbids or a Unicode
/// noncharacter.
#[test]
fn a_bullet_is_never_a_character_xml_forbids_or_a_noncharacter() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    for c in [
        // Controls XML 1.0 forbids (and tab, LF, CR, which are white space).
        "\u{0}",
        "\u{1}",
        "\u{8}",
        "\u{B}",
        "\u{C}",
        "\u{1F}",
        "\t",
        "\n",
        "\r",
        // Other controls.
        "\u{7F}",
        "\u{85}",
        "\u{9F}",
        // U+FFFE and U+FFFF, which XML 1.0 forbids.
        "\u{FFFE}",
        "\u{FFFF}",
        // The noncharacter block.
        "\u{FDD0}",
        "\u{FDE7}",
        "\u{FDEF}",
        // Every plane's last two.
        "\u{1FFFE}",
        "\u{1FFFF}",
        "\u{AFFFE}",
        "\u{10FFFE}",
        "\u{10FFFF}",
    ] {
        let b = bad(
            &mut pkg,
            json!({"op": "format_text", "shape": "256/3", "bullets": c}),
        );
        assert!(b.contains("one character"), "{c:?}: {b}");
        let b = bad(
            &mut pkg,
            json!({"op": "set_text", "shape": "256/3", "text": [{"text": "x", "bullets": c}]}),
        );
        assert!(b.contains("one character"), "{c:?}: {b}");
    }
    // Their neighbours are bullets.
    for c in [
        "\u{FDCF}",
        "\u{FDF0}",
        "\u{FFFD}",
        "\u{1FFFD}",
        "\u{10FFFD}",
    ] {
        let mut p = pkg.clone();
        ok(
            &mut p,
            json!({"op": "format_text", "shape": "256/3", "bullets": c}),
        );
        assert!(xml(&p, 256).contains(&format!("<a:buChar char=\"{c}\"/>")));
    }
}

#[test]
fn a_table_cell_is_formatted_like_a_shape() {
    let mut pkg = pkg_of(&corpus("objects"));
    let before = xml(&pkg, 256);
    let d = ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "cell": [1, 2], "bold": true, "align": "center"}),
    );
    assert_eq!(
        d.line,
        "slide 256 #3 \"Table\": cell 1,2 ¶1 formatted: center, bold"
    );
    let x = xml(&pkg, 256);
    assert!(
        x.contains("<a:p><a:pPr algn=\"ctr\"/><a:r><a:rPr b=\"1\"/><a:t>r1c2</a:t></a:r></a:p>"),
        "{x}"
    );
    assert_eq!(skeleton(&before), skeleton(&x));
    let b = bad(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "bold": true}),
    );
    assert!(b.contains("give `cell`"), "{b}");
    gone(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "cell": [9, 1], "bold": true}),
    );
}

#[test]
fn format_text_refuses_what_it_cannot_do() {
    let mut pkg = pkg_of(&corpus("objects"));
    for (op, says) in [
        (
            json!({"op": "format_text", "shape": "256/4", "bold": true}),
            "is a chart",
        ),
        (
            json!({"op": "format_text", "shape": "256/2", "bold": true}),
            "is a picture",
        ),
        (
            json!({"op": "format_text", "shape": "256/5", "bold": true}),
            "is a group",
        ),
    ] {
        let b = bad(&mut pkg, op);
        assert!(b.contains(says), "{b}");
    }
    let mut pkg = pkg_of(&corpus("paragraphs"));
    for (op, says) in [
        (
            json!({"op": "format_text", "shape": "256/3"}),
            "give at least one of bullets",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "bullets": "ab"}),
            "\"none\", \"layout\"",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "bullets": " "}),
            "one character",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "size": 0.5}),
            "1 to 400",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "size": 10.25}),
            "halves",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "color": "purple"}),
            "six hex digits",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "level": 9}),
            "0 (the first level) to 8",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "align": "middle"}),
            "left, center",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "bold": "yes"}),
            "true or false",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "line_spacing": 0}),
            "0.5 to 5",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "line_spacing": -1}),
            "0.5 to 5",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "space_after": -2}),
            "0 to 400",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": 0, "bold": true}),
            "paras:",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": "3-1", "bold": true}),
            "paras:",
        ),
        // 2^32 + 1 (¶1 on a 32-bit target, were it cast): refused the same
        // on every target, as a number, a text, a range or in a list.
        (
            json!({"op": "format_text", "shape": "256/3", "paras": 4_294_967_297u64, "bold": true}),
            "paras: ¶4294967297 is past any paragraph (at most 10000)",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": "4294967297", "bold": true}),
            "paras: ¶4294967297 is past any paragraph (at most 10000)",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": "1-4294967297", "bold": true}),
            "paras: ¶4294967297 is past any paragraph (at most 10000)",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": [1, 4_294_967_297u64], "bold": true}),
            "paras: ¶4294967297 is past any paragraph (at most 10000)",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "text": "x", "align": "center"}),
            "the whole paragraph's",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "text": "", "bold": true}),
            "1 to 1000",
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "cell": [1, 1], "bold": true}),
            "not a table",
        ),
    ] {
        let b = bad(&mut pkg, op);
        assert!(b.contains(says), "{b}");
    }
    let g = gone(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 4, "bold": true}),
    );
    assert!(g.contains("has 3 paragraphs, no ¶4"), "{g}");
    let mut list = vec![json!(1); 1001];
    list[0] = json!(2);
    bad(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": list, "bold": true}),
    );
    // A placeholder with no text body gets nothing invented.
    let mut pkg = pkg_of(&theme("academic"));
    let part = part_of(&pkg, 259);
    let x = xml(&pkg, 259);
    let from = x
        .find("<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr/><a:r><a:t>Same")
        .unwrap();
    let to = from + x[from..].find("</p:txBody>").unwrap() + "</p:txBody>".len();
    let mut cut = x.clone();
    cut.replace_range(from..to, "");
    pkg.set(&part, cut.into_bytes()).unwrap();
    let b = bad(
        &mut pkg,
        json!({"op": "format_text", "shape": "259/3", "bullets": "•"}),
    );
    assert!(b.contains("it has no text yet: set_text first"), "{b}");
}

#[test]
fn an_empty_paragraph_is_opened_and_keeps_its_look() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": ["One", "", "Three"]}),
    );
    let before = xml(&pkg, 256);
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "bold": true, "bullets": "•"}),
    );
    let x = xml(&pkg, 256);
    let p2 = &x[x.find("One").unwrap()..x.find("Three").unwrap()];
    assert!(p2.contains("<a:p><a:pPr marL=\"285750\" indent=\"-285750\"><a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/></a:pPr><a:endParaRPr sz=\"2800\" b=\"1\"/></a:p>"), "{p2}");
    assert_eq!(skeleton(&before), skeleton(&x));
}

// ---- the paragraph properties on set_text, add_text, add_slide ----

#[test]
fn set_text_writes_each_paragraphs_formatting() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": [
            {"text": "Warm nights", "bullets": "•"},
            {"text": "Cool nights", "bullets": "•", "level": 1, "bold": true},
            {"text": "Done", "bullets": "none", "align": "right", "color": "text2"}
        ]}),
    );
    assert!(
        d.line
            .starts_with("slide 256 #3 \"Body\": text set, 3 paragraphs; "),
        "{}",
        d.line
    );
    let l = lines(&pkg, 256);
    assert!(
        l.contains("¶1 \"Warm nights\" · bullet • · 28 pt · tx1"),
        "{l}"
    );
    assert!(
        l.contains("¶2 \"Cool nights\" · bullet • · level 1 · 28 pt · bold · tx1"),
        "{l}"
    );
    assert!(
        l.contains("¶3 \"Done\" · no bullet · right · 28 pt · tx2"),
        "{l}"
    );
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:pPr marL=\"742950\" lvl=\"1\" indent=\"-285750\"><a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/></a:pPr><a:r><a:rPr sz=\"2800\" b=\"1\"/><a:t>Cool nights"), "{x}");
    // One paragraph with its own.
    ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 3, "text": [{"text": "Later", "italic": true}]}),
    );
    let l = lines(&pkg, 256);
    assert!(
        l.contains("¶3 \"Later\" · no bullet · right · 28 pt · italic · tx2"),
        "{l}"
    );
    let b = bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": [{"text": "x", "bullets": "xy"}]}),
    );
    assert!(b.contains("bullets"), "{b}");
}

#[test]
fn set_text_takes_formatting_at_its_top_for_every_paragraph() {
    // R8: `bullets` beside `text` was ignored ("text set", no bullets).
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": ["A", {"text": "B", "bullets": "–"}, "C"],
               "bullets": "•", "bold": true, "level": 1}),
    );
    assert!(
        d.line
            .starts_with("slide 256 #3 \"Body\": text set, 3 paragraphs; "),
        "{}",
        d.line
    );
    let l = lines(&pkg, 256);
    assert!(
        l.contains("¶1 \"A\" · bullet • · level 1 · 28 pt · bold · tx1"),
        "{l}"
    );
    // The paragraph object's own bullet wins; the rest are the top's.
    assert!(
        l.contains("¶2 \"B\" · bullet – · level 1 · 28 pt · bold · tx1"),
        "{l}"
    );
    assert!(
        l.contains("¶3 \"C\" · bullet • · level 1 · 28 pt · bold · tx1"),
        "{l}"
    );
    // One paragraph, appended: only it takes them.
    ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 4, "insert": true, "text": "D",
               "bullets": "none", "italic": true}),
    );
    let l = lines(&pkg, 256);
    assert!(l.contains("¶4 \"D\" · no bullet"), "{l}");
    assert!(l.contains("italic"), "{l}");
    assert!(
        l.contains("¶3 \"C\" · bullet • · level 1 · 28 pt · bold · tx1"),
        "{l}"
    );
    let b = bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": "x", "bullets": "xy"}),
    );
    assert!(b.starts_with("set_text: bullets"), "{b}");
    // The properties the refusals list are the key table's.
    assert_eq!(super::format::PROPS, crate::edit::FORMAT_KEYS.join(", "));
}

#[test]
fn add_text_makes_real_bullets() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = ok(
        &mut pkg,
        json!({"op": "add_text", "slide": 256, "box": {"x": 1, "y": 1, "w": 6, "h": 2},
               "text": ["Arabica", "Robusta", {"text": "Liberica", "bullets": "–", "bold": true}],
               "bullets": "•", "size": 20, "color": "accent1"}),
    );
    assert!(d.line.contains("added: text box at 1,1 6×2in, 3 paragraphs; ¶1-2 bullet • · 20 pt · accent1; ¶3 bullet – · 20 pt · bold · accent1"), "{}", d.line);
    let x = xml(&pkg, 256);
    assert!(x.contains("<a:p><a:pPr marL=\"285750\" indent=\"-285750\"><a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/></a:pPr><a:r><a:rPr sz=\"2000\"><a:solidFill><a:schemeClr val=\"accent1\"/></a:solidFill></a:rPr><a:t>Arabica</a:t></a:r></a:p>"), "{x}");
    assert!(!x.contains("• Arabica"));
    assert_eq!(changed(&pkg), [part_of(&pkg, 256)]);
}

#[test]
fn add_slide_paragraphs_take_their_formatting() {
    let mut pkg = pkg_of(&theme("academic"));
    let d = ok(
        &mut pkg,
        json!({"op": "add_slide", "layout": "Title and Content", "title": "Coffee",
               "body": [{"text": "Grown in the tropics", "bullets": "none"}, "Arabica", {"text": "Robusta", "level": 1, "italic": true}]}),
    );
    let id = match d.made {
        Some(crate::edit::Made::Slide(id)) => id,
        _ => panic!(),
    };
    assert!(d.line.contains("; #3 ¶1 no bullet"), "{}", d.line);
    let l = lines(&pkg, id);
    assert!(
        l.contains("¶1 \"Grown in the tropics\" · no bullet ·"),
        "{l}"
    );
    assert!(l.contains("¶2 \"Arabica\" · bullet • (layout)"), "{l}");
    assert!(
        l.contains("¶3 \"Robusta\" · bullet – (layout) · level 1 · 20 pt · italic"),
        "{l}"
    );
}

// ---- inserting and appending ----

#[test]
fn insert_and_append_leave_the_other_paragraphs_byte_for_byte() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let before = xml(&pkg, 256);
    let p = |x: &str, t: &str| -> String {
        let at = x.find(&format!("<a:t>{t}</a:t>")).unwrap();
        let from = x[..at].rfind("<a:p>").unwrap();
        let to = at + x[at..].find("</a:p>").unwrap() + 6;
        x[from..to].to_string()
    };
    let d = ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 4, "text": "Fourth point"}),
    );
    assert!(
        d.line
            .starts_with("slide 256 #3 \"Body\": ¶4 appended (4 paragraphs now)"),
        "{}",
        d.line
    );
    // Paragraphs 1-3 are animated one per click: no effect plays ¶4, and
    // the note says how to build it like ¶3.
    assert_eq!(
        d.notes,
        vec!["slide 256 #3 \"Body\" is built paragraph by paragraph, and the new ¶4 is in no effect of the build: it shows from the start. Add it to the build with add_effect {\"slide\": 256, \"effect\": \"click: fade-in #3 ¶4 0.5s\"}"]
    );
    assert_eq!(d.timelines, vec![256]);
    let d = ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 2, "insert": true, "text": "New A\nNew B", "from": "Second point"}),
    );
    assert!(
        d.line
            .starts_with("slide 256 #3 \"Body\": ¶2-3 inserted (6 paragraphs now)"),
        "{}",
        d.line
    );
    assert_eq!(d.notes, ["effects on ¶2-3 now play on the paragraphs there now (2 new ones pushed the old ones down): set_timeline to fix"]);
    assert_eq!(d.timelines, [256]);
    let x = xml(&pkg, 256);
    for t in ["First point", "Second point", "Third point"] {
        assert_eq!(p(&x, t), p(&before, t), "{t}");
    }
    // A new one takes the formatting of the one it follows.
    assert_eq!(
        p(&x, "New A"),
        "<a:p><a:r><a:rPr sz=\"2800\"/><a:t>New A</a:t></a:r></a:p>"
    );
    let s = shape(&pkg.deck().unwrap(), 256, 3);
    assert_eq!(
        s.text(),
        "First point\nNew A\nNew B\nSecond point\nThird point\nFourth point"
    );
    // Inserted with formatting of its own.
    ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 1, "insert": true, "text": [{"text": "Lead", "bold": true}]}),
    );
    assert!(lines(&pkg, 256).contains("¶1 \"Lead\" · no bullet · 28 pt · bold · tx1"));
    // Past the end, or `from` that no longer holds: gone.
    let g = gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 9, "insert": true, "text": "x"}),
    );
    assert!(g.contains("insert at ¶1 to ¶8"), "{g}");
    gone(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 8, "insert": true, "text": "x", "from": "Third point"}),
    );
    let b = bad(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "insert": true, "text": "x"}),
    );
    assert!(b.contains("give `para`"), "{b}");
    assert_eq!(changed(&pkg), [part_of(&pkg, 256)]);
}

// ---- duplicate_slide ----

#[test]
fn duplicate_slide_says_it_brings_animation_or_leaves_it() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = ok(&mut pkg, json!({"op": "duplicate_slide", "slide": 256}));
    assert!(
        d.line.starts_with("slide 260 added at position 2, a copy of slide 256 WITH its animation (3 clicks) (keep_animation: false makes a copy without them)"),
        "{}",
        d.line
    );
    let d = ok(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 256, "keep_animation": false}),
    );
    let id = match d.made {
        Some(crate::edit::Made::Slide(id)) => id,
        _ => panic!(),
    };
    assert!(
        d.line.contains("without the source's animation (3 clicks)"),
        "{}",
        d.line
    );
    let x = xml(&pkg, id);
    assert!(
        !x.contains("<p:timing") && !x.contains("<p:transition"),
        "{x}"
    );
    let deck = pkg.deck().unwrap();
    let s = deck.slides.iter().find(|s| s.id == id).unwrap();
    assert!(!s.timeline.is_animated() && s.timeline.transition.is_none());
    assert_eq!(s.shapes.len(), 2);
    // A source with no animation says nothing of it.
    let mut pkg = pkg_of(&theme("academic"));
    let d = ok(&mut pkg, json!({"op": "duplicate_slide", "slide": 259}));
    assert!(!d.line.contains("animation"), "{}", d.line);
    bad(
        &mut pkg,
        json!({"op": "duplicate_slide", "slide": 259, "keep_animation": "no"}),
    );
}

// ---- reading ----

#[test]
fn paragraph_lines_are_bounded() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let many: Vec<String> = (1..=20).map(|i| format!("Line {i}")).collect();
    ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "text": many.join("\n")}),
    );
    let l = lines(&pkg, 256);
    assert!(l.contains("¶12 \"Line 12\""), "{l}");
    assert!(!l.contains("¶13 "), "{l}");
    assert!(l.contains("… and 8 more paragraphs"), "{l}");
    // A paragraph's text is quoted up to 160 characters.
    let long = "x".repeat(200);
    ok(
        &mut pkg,
        json!({"op": "set_text", "shape": "256/3", "para": 1, "text": long}),
    );
    let l = lines(&pkg, 256);
    assert!(l.contains(&format!("¶1 \"{}…\"", "x".repeat(160))), "{l}");
}

#[test]
fn the_formatting_digest_guards_paragraph_properties() {
    let pkg0 = pkg_of(&corpus("paragraphs"));
    let mut pkg = pkg_of(&corpus("paragraphs"));
    ok(
        &mut pkg,
        json!({"op": "format_text", "shape": "256/3", "paras": 2, "bullets": "•"}),
    );
    let snap = |p: &Pkg| crate::snapshot::Snapshot::of(&p.deck().unwrap(), "x");
    let (a, b) = (snap(&pkg0), snap(&pkg));
    let (sa, sb) = (&a.slides[0].shapes[1], &b.slides[0].shapes[1]);
    assert_eq!(sa.format, sb.format, "the runs did not change");
    assert!(crate::snapshot::ShapeSnap::format_changed(sa, sb));
    // A stored snapshot without the fields: no change.
    let mut old = sa.clone();
    old.paras = None;
    old.spacing = None;
    assert!(!crate::snapshot::ShapeSnap::format_changed(&old, sb));
    for (op, p) in [
        (
            json!({"op": "format_text", "shape": "256/3", "paras": 2, "level": 1}),
            0,
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": 2, "align": "right"}),
            0,
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": 2, "underline": true}),
            1,
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": 2, "line_spacing": 1.5}),
            0,
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": 2, "space_before": 6}),
            0,
        ),
        (
            json!({"op": "format_text", "shape": "256/3", "paras": 2, "space_after": 6}),
            0,
        ),
    ] {
        let mut q = pkg_of(&corpus("paragraphs"));
        ok(&mut q, op.clone());
        let s = snap(&q);
        let sq = &s.slides[0].shapes[1];
        assert!(crate::snapshot::ShapeSnap::format_changed(sa, sq), "{op}");
        assert_eq!(sa.format != sq.format, p == 1, "{op}");
    }
}

// ---- decks for PowerPoint's acceptance run ----

/// Writes `a3f-format-<case>.pptx` and `a3f-format.json` into `$A3_OUT`.
#[test]
#[ignore]
fn accept_format_decks() {
    let Ok(out) = std::env::var("A3_OUT") else {
        eprintln!("A3_OUT is not set: nothing written");
        return;
    };
    std::fs::create_dir_all(&out).unwrap();
    let src = |n: &str| match n {
        "academic-sample" => theme("academic"),
        n => corpus(n),
    };
    let cases: Vec<(&str, &str, &str, Value)> = vec![
        ("bullets-textbox", "paragraphs", "a text box's paragraphs: a character bullet, numbered, none; a dash then back to the layout's", json!([
            {"op": "format_text", "shape": "256/3", "paras": 1, "bullets": "•"},
            {"op": "format_text", "shape": "256/3", "paras": 2, "bullets": "number"},
            {"op": "format_text", "shape": "256/3", "paras": 3, "bullets": "none"},
            {"op": "format_text", "shape": "257/2", "bullets": "–"},
            {"op": "format_text", "shape": "257/2", "paras": "4-5", "bullets": "layout"}])),
        ("bullets-placeholder", "academic-sample", "a body placeholder that inherits bullets: none on ¶1, numbered ¶2, a square ¶3; another slide's back to the layout's after none", json!([
            {"op": "format_text", "shape": "259/3", "paras": 1, "bullets": "none"},
            {"op": "format_text", "shape": "259/3", "paras": 2, "bullets": "number"},
            {"op": "format_text", "shape": "259/3", "paras": 3, "bullets": "■"},
            {"op": "format_text", "shape": "257/3", "paras": 1, "bullets": "none"},
            {"op": "format_text", "shape": "257/3", "paras": 1, "bullets": "layout"}])),
        ("levels", "paragraphs", "bulleted paragraphs on levels 0, 1 and 2", json!([
            {"op": "format_text", "shape": "256/3", "bullets": "•"},
            {"op": "format_text", "shape": "256/3", "paras": 2, "level": 1},
            {"op": "format_text", "shape": "256/3", "paras": 3, "level": 2, "bullets": "–"}])),
        ("align-spacing", "paragraphs", "center, right and justify; 1.5 line spacing, 6 pt before and 12 pt after", json!([
            {"op": "format_text", "shape": "256/3", "paras": 1, "align": "center", "line_spacing": 1.5},
            {"op": "format_text", "shape": "256/3", "paras": 2, "align": "right", "space_before": 6, "space_after": 12},
            {"op": "format_text", "shape": "256/3", "paras": 3, "align": "justify"}])),
        ("chars-whole", "paragraphs", "whole paragraphs bold, italic, underlined, 20.5 pt, accent2, #1F4E79; then bold switched off", json!([
            {"op": "format_text", "shape": "256/3", "paras": 1, "bold": true, "italic": true, "underline": true},
            {"op": "format_text", "shape": "256/3", "paras": 2, "size": 20.5, "color": "accent2"},
            {"op": "format_text", "shape": "256/3", "paras": 3, "color": "1F4E79", "bold": true},
            {"op": "format_text", "shape": "256/3", "paras": 3, "bold": false}])),
        ("chars-substring", "paragraphs", "words inside a run and across two runs: bold, accent1, underlined", json!([
            {"op": "format_text", "shape": "256/3", "paras": 2, "text": "cond", "bold": true},
            {"op": "format_text", "shape": "256/3", "paras": 2, "text": "ond po", "color": "accent1"},
            {"op": "format_text", "shape": "256/3", "paras": 1, "text": "First", "underline": true}])),
        ("add-text", "paragraphs", "a formatted text box: bullets for all, one paragraph a dash and bold, a theme colour", json!([
            {"op": "add_text", "slide": 259, "box": {"x": 1, "y": 5.6, "w": 6, "h": 1.4},
             "text": ["Arabica", "Robusta", {"text": "Liberica", "bullets": "–", "bold": true, "level": 1}],
             "bullets": "•", "size": 18, "color": "accent1"}])),
        ("table-cell", "objects", "a table cell bold and centred, another cell's word italic", json!([
            {"op": "format_text", "shape": "256/3", "cell": [1, 2], "bold": true, "align": "center"},
            {"op": "format_text", "shape": "256/3", "cell": [2, 1], "text": "c1", "italic": true}])),
        ("set-text", "paragraphs", "set_text with paragraph properties; a paragraph inserted and one appended", json!([
            {"op": "set_text", "shape": "257/2", "text": [
                {"text": "Warm nights", "bullets": "•"},
                {"text": "Cool nights", "bullets": "•", "level": 1, "bold": true},
                {"text": "Done", "bullets": "none", "align": "right", "color": "text2"}]},
            {"op": "set_text", "shape": "256/3", "para": 2, "insert": true, "text": "Inserted"},
            {"op": "set_text", "shape": "256/3", "para": 5, "text": "Appended"}])),
        ("add-slide", "academic-sample", "a new slide whose body paragraphs carry their own bullets and look", json!([
            {"op": "add_slide", "layout": "Title and Content", "title": "Coffee",
             "body": [{"text": "Grown in the tropics", "bullets": "none"}, "Arabica", {"text": "Robusta", "level": 1, "italic": true}]}])),
        ("duplicate-keep", "paragraphs", "a slide with a by-paragraph build duplicated with its animation", json!([
            {"op": "duplicate_slide", "slide": 256}])),
        ("duplicate-plain", "paragraphs", "the same slide duplicated without its animation and transition", json!([
            {"op": "duplicate_slide", "slide": 256, "keep_animation": false}])),
        ("chars-no-paras", "paragraphs", "format_text with text and no paras: the paragraphs holding \"point\" italic, \"Second\" bold, \"ir\" underlined", json!([
            {"op": "format_text", "shape": "256/3", "text": "point", "italic": true},
            {"op": "format_text", "shape": "256/3", "text": "Second", "bold": true},
            {"op": "format_text", "shape": "256/3", "text": "ir", "underline": true}])),
        ("set-text-top", "paragraphs", "set_text with formatting at its top for every paragraph (a paragraph object's own bullet wins), then an insert taking its own", json!([
            {"op": "set_text", "shape": "256/3", "text": ["A", {"text": "B", "bullets": "–"}, "C"],
             "bullets": "•", "bold": true, "level": 1, "color": "accent2"},
            {"op": "set_text", "shape": "256/3", "para": 2, "insert": true, "text": "Inserted",
             "bullets": "none", "italic": true, "align": "center"},
            {"op": "set_text", "shape": "257/2", "text": "One\nTwo", "size": 24, "space_after": 6}])),
        ("insert-by-link", "paragraphs (¶2 and ¶3 of 256/3 linked to https://example.com/ in the test)", "paragraphs inserted next to a paragraph whose runs carry a hyperlink: the new ones take its look but no link", json!([
            {"op": "set_text", "shape": "256/3", "para": 3, "insert": true, "text": "Inserted before a link"},
            {"op": "set_text", "shape": "256/3", "para": 5, "insert": true, "text": "Inserted after a link"}])),
        ("append-empty", "academic-sample", "a new slide's body placeholder left with one empty paragraph, then text appended to it (it replaces the empty paragraph)", json!([
            {"op": "add_slide", "layout": "Title and Content", "title": "Empty body"},
            {"op": "set_text", "shape": "@1/3", "para": 2, "text": "Appended into the empty body"}])),
        ("built-append", "paragraphs", "a paragraph appended to a shape built by paragraph, then the add_effect the answer suggests", json!([
            {"op": "set_text", "shape": "256/3", "para": 4, "text": "Fourth point"},
            {"op": "add_effect", "slide": 256, "effect": "click: fade-in #3 ¶4 0.5s"}])),
    ];
    let mut list = Vec::new();
    for (case, from, what, ops) in cases {
        let bytes = src(from.split(' ').next().unwrap());
        let mut pkg = pkg_of(&bytes);
        if case == "insert-by-link" {
            super::tests::linked_paras(&mut pkg);
        }
        let lines: Vec<String> = {
            let mut cx = Cx::new(&mut pkg, &NoFiles, 7);
            // Through `apply`, so every operation passes the key table.
            let done = crate::edit::apply(&mut cx, ops.as_array().unwrap(), None)
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(done.left(), 0, "{case}");
            done.ends
                .iter()
                .flat_map(|(_, e)| match e {
                    crate::edit::End::Done(d) => std::iter::once(d.line.clone())
                        .chain(d.notes.clone())
                        .collect(),
                    crate::edit::End::Left(w) => vec![w.clone()],
                })
                .collect()
        };
        let deck_now = pkg.deck().unwrap();
        match case {
            // R17: the answer to the append names the add_effect run next.
            "built-append" => assert!(
                lines.iter().any(|l| l.contains(
                    "add_effect {\"slide\": 256, \"effect\": \"click: fade-in #3 ¶4 0.5s\"}"
                )),
                "{lines:#?}"
            ),
            // R7: the two linked paragraphs keep their link, the new ones have none.
            "insert-by-link" => {
                let x = xml(&pkg, 256);
                assert_eq!(x.matches("<a:hlinkClick").count(), 2, "{x}");
                let s = deck_now.slides[0]
                    .shapes
                    .iter()
                    .find(|s| s.id == 3)
                    .unwrap();
                assert_eq!(
                    s.text(),
                    "First point\nSecond point\nInserted before a link\nThird point\nInserted after a link"
                );
            }
            // R16: one paragraph, the appended one.
            "append-empty" => {
                let s = deck_now.slides.last().unwrap();
                let body = s.shapes.iter().find(|s| s.id == 3).unwrap();
                assert_eq!(body.paras.len(), 1, "{lines:#?}");
                assert_eq!(body.text(), "Appended into the empty body");
            }
            _ => {}
        }
        let deck = format!("a3f-format-{case}.pptx");
        std::fs::write(
            format!("{out}/{deck}"),
            crate::edit::testkit::written(&bytes, &pkg, &|_| Vec::new()),
        )
        .unwrap();
        list.push(json!({"deck": deck, "from": from, "what": what, "ops": ops, "lines": lines}));
    }
    std::fs::write(
        format!("{out}/a3f-format.json"),
        chimaera_plugin_api::serde_json::to_string_pretty(&Value::Array(list)).unwrap(),
    )
    .unwrap();
}

/// Every paragraph's look, as `deck_read` says it, the same in each
/// written deck and PowerPoint's save of it: `A3_COMPARE=<folder>`.
#[test]
#[ignore]
fn accept_format_kept() {
    let Ok(dir) = std::env::var("A3_COMPARE") else {
        return;
    };
    let read_deck = |p: &std::path::Path| {
        let b = std::fs::read(p).unwrap();
        let z = crate::zip::Zip::open(&b).unwrap();
        crate::pptx::read(&z, &b).unwrap()
    };
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix("-saved.pptx").map(str::to_string))
        .collect();
    names.sort();
    let mut bad = Vec::new();
    for n in &names {
        let (a, b) = (
            read_deck(&std::path::Path::new(&dir).join(format!("{n}.pptx"))),
            read_deck(&std::path::Path::new(&dir).join(format!("{n}-saved.pptx"))),
        );
        let mut paras = 0;
        for sa in &a.slides {
            let sb = b.slides.iter().find(|s| s.id == sa.id).unwrap();
            for x in &sa.shapes {
                let Some(y) = sb.shapes.iter().find(|y| y.id == x.id) else {
                    continue;
                };
                for (i, (p, q)) in x.paras.iter().zip(&y.paras).enumerate() {
                    paras += 1;
                    let (wp, wq) = (read::para_words(p), read::para_words(q));
                    // A slide number's cached text is PowerPoint's to fill.
                    if wp != wq || (p.text() != q.text() && p.text() != "‹#›") {
                        bad.push(format!(
                            "{n} slide {} #{} ¶{}: {wp} → {wq}",
                            sa.id,
                            x.id,
                            i + 1
                        ));
                    }
                }
                if x.paras.len() != y.paras.len() {
                    bad.push(format!("{n} slide {} #{}: paragraph count", sa.id, x.id));
                }
            }
        }
        println!("{n}: {paras} paragraphs compared");
    }
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(!names.is_empty(), "no pairs in {dir}");
}
