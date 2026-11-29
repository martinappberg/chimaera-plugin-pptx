//! Reading the fixture pack, refusing inconsistent or oversized ones, and credit lines.

mod common;

use std::collections::HashMap;

use deck_icons::pack::{parse_index, parse_meta, read_licence_text};
use deck_icons::{credit, load, read_svg, PackSource};

struct Mem(HashMap<String, Vec<u8>>);

impl PackSource for Mem {
    fn read(&self, path: &str, _max: usize) -> Result<Vec<u8>, String> {
        // Ignores `max` on purpose: the library must enforce it itself.
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| format!("{path} is missing"))
    }
}

fn fixture_mem() -> Mem {
    let src = common::fixture();
    Mem(["pack.json", "index.json"]
        .iter()
        .map(|p| (p.to_string(), src.read(p, 1 << 20).unwrap()))
        .collect())
}

#[test]
fn the_fixture_pack_loads() {
    let src = common::fixture();
    let pack = load(&src).unwrap();
    assert_eq!(pack.meta.set, "fixture");
    assert_eq!(pack.meta.name, "Fixture");
    assert_eq!(pack.meta.upstream_version.as_deref(), Some("1.0.0"));
    assert_eq!(pack.meta.licences.len(), 2);
    let ix = &pack.index;
    assert_eq!(ix.icons.len(), 24);
    assert_eq!(ix.styles, ["regular", "bold"]);
    let cap = ix.find("petri-cap").unwrap();
    assert_eq!(ix.styles_of(cap), ["bold"]);
    assert_eq!(ix.svg_path(cap, None).unwrap(), "svg/bold/petri-cap.svg");
    assert!(ix
        .svg_path(cap, Some("regular"))
        .unwrap_err()
        .contains("no style regular"));
    let heart = ix.find("heart").unwrap();
    assert_eq!(ix.svg_path(heart, None).unwrap(), "svg/regular/heart.svg");
    assert_eq!(
        ix.svg_path(heart, Some("bold")).unwrap(),
        "svg/bold/heart.svg"
    );
    assert!(read_svg(&src, ix, heart, Some("bold"))
        .unwrap()
        .contains("<svg"));
    assert_eq!(
        ix.source_url(heart).as_deref(),
        Some("https://example.invalid/fixture-icons/heart")
    );
    assert!(read_licence_text(&src, &pack.meta.licences[0])
        .unwrap()
        .contains("CC0"));
    let pill = ix.find("pill").unwrap();
    assert_eq!(pill.view_box, [32.0, 16.0]);
}

#[test]
fn an_inconsistent_or_oversized_pack_is_refused() {
    let mut m = fixture_mem();
    assert!(load(&m).is_ok());
    let idx = String::from_utf8(m.0["index.json"].clone()).unwrap();
    m.0.insert(
        "index.json".into(),
        idx.replace("\"ver\":\"1.0.0\"", "\"ver\":\"2.0.0\"")
            .into_bytes(),
    );
    assert!(load(&m).unwrap_err().contains("inconsistent"));
    let mut m = fixture_mem();
    m.0.insert(
        "index.json".into(),
        idx.replace("\"cc0-credit\":\"CC0-1.0\"", "\"cc0-credit\":\"MIT\"")
            .into_bytes(),
    );
    assert!(load(&m).unwrap_err().contains("licences differ"));
    let mut m = fixture_mem();
    m.0.insert("pack.json".into(), vec![b' '; (1 << 20) + 1]);
    assert!(load(&m).unwrap_err().contains("larger than"));
    let mut m = fixture_mem();
    m.0.remove("index.json");
    assert!(load(&m).unwrap_err().contains("missing"));
    // a hostile SVG path cannot come out of the template: ids are checked first
    let bad = idx.replace("\"i\":\"virus\"", "\"i\":\"../../x\"");
    assert!(parse_index(bad.as_bytes()).is_err());
}

#[test]
fn hostile_pack_json_is_refused() {
    let meta = String::from_utf8(common::fixture().read("pack.json", 1 << 20).unwrap()).unwrap();
    assert!(parse_meta(meta.as_bytes()).is_ok());
    for (from, to, want) in [
        ("\"schema\": 1", "\"schema\": 2", "format version 2"),
        (
            "LICENSES/fixture-LICENSE.txt",
            "LICENSES/../pack.json",
            "LICENSES/",
        ),
        (
            "{name} icon: {set} {version} (CC0)",
            "{name} {__class__}",
            "only name, id",
        ),
        (
            "\"attribution\": false",
            "\"attribution\": \"no\"",
            "not a valid",
        ),
        (
            "\"share_alike\": false,",
            "\"share_alike\": false, \"extra\": 1,",
            "unknown field",
        ),
        ("\"set\": \"fixture\"", "\"set\": \"Fix Ture\"", "set id"),
    ] {
        assert!(meta.contains(from), "{from}");
        let err = parse_meta(meta.replacen(from, to, 1).as_bytes()).unwrap_err();
        assert!(err.contains(want), "{to}: {err}");
    }
}

#[test]
fn credit_lines_on_the_fixture() {
    let pack = load(&common::fixture()).unwrap();
    let (m, ix) = (&pack.meta, &pack.index);
    let c = |id: &str| credit(m, ix, ix.find(id).unwrap());
    let heart = c("heart");
    assert_eq!(heart.line, "heart icon: Fixture 1.0.0 (CC0)");
    assert!(!heart.required && !heart.state_changes && !heart.share_alike);
    assert_eq!(heart.licence_spdx, "CC0-1.0");
    assert_eq!(heart.licence_name, "CC0 1.0 Universal");
    assert_eq!(
        c("dna").line,
        "dna icon: Fixture 1.0.0, drawn for the plugin's tests (CC0)"
    );
    assert_eq!(c("dna").licence_name, "CC0 1.0 Universal, courtesy credit");
    assert_eq!(c("rx").line, "Prescription icon: Fixture 1.0.0 (CC0)");
    assert_eq!(
        c("triangle-alert").line,
        "triangle alert icon: Fixture 1.0.0, drawn for the plugin's tests (CC0)"
    );
    // the stored line wins over the template
    assert_eq!(
        c("microbe").line,
        "Microbe icon by A. Tester (CC0), test fixture"
    );
}

#[test]
fn credit_lines_with_authors_and_their_urls() {
    let meta = parse_meta(
        br#"{"schema":1,"set":"bio","name":"Bioicons","version":"2026.1","upstream":{"version":"abc"},"svg":"svg/{id}.svg",
        "licences":[
          {"key":"by","spdx":"CC-BY-4.0","name":"Creative Commons Attribution 4.0","url":"https://creativecommons.org/licenses/by/4.0/","text":"LICENSES/by.txt","attribution":true,"credit":"{name} by {author_ref}, from {set} {version} ({id}), CC BY 4.0; modified: recoloured {{shapes}}","share_alike":false,"state_changes":true},
          {"key":"mit","spdx":"MIT","name":"MIT","url":"https://opensource.org/license/mit","text":"LICENSES/mit.txt","attribution":true,"credit":"{name} by {author}, {set}","share_alike":false,"state_changes":false}
        ]}"#,
    )
    .unwrap();
    let ix = parse_index(
        br#"{"v":1,"set":"bio","ver":"2026.1","l":"by","lic":{"by":"CC-BY-4.0","mit":"MIT"},"svg":"svg/{id}.svg",
        "au":{"Jane Roe":"https://example.invalid/jane"},
        "icons":[
          {"i":"cell","n":"Cell","a":"Jane Roe","b":[1,1]},
          {"i":"neuron","a":"Bob","b":[1,1]},
          {"i":"pipette","a":"Jane Roe","l":"mit","b":[1,1]},
          {"i":"tube","a":"Bob","cr":"Tube by Bob, after a drawing by Ann","b":[1,1]}
        ]}"#,
    )
    .unwrap();
    let c = |id: &str| credit(&meta, &ix, ix.find(id).unwrap());
    let cell = c("cell");
    assert_eq!(
        cell.line,
        "Cell by Jane Roe (https://example.invalid/jane), from Bioicons abc (cell), CC BY 4.0; modified: recoloured {shapes}"
    );
    assert!(cell.required && cell.state_changes && !cell.share_alike);
    assert_eq!(cell.licence_spdx, "CC-BY-4.0");
    assert_eq!(
        c("neuron").line,
        "neuron by Bob, from Bioicons abc (neuron), CC BY 4.0; modified: recoloured {shapes}"
    );
    let pip = c("pipette");
    assert_eq!(pip.line, "pipette by Jane Roe, Bioicons");
    assert!(!pip.state_changes);
    assert_eq!(pip.licence_spdx, "MIT");
    assert_eq!(c("tube").line, "Tube by Bob, after a drawing by Ann");
    assert!(c("tube").required);
}
