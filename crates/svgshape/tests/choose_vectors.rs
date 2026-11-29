//! The rule's Rust port against `svg/tests/choose_vectors.json`, which
//! `svg/choose.py` writes: the harness and the plugin give one answer.

use deck_svgshape::{choose, Mode, Prefer, Report};
use serde_json::Value;

fn counts(v: &Value) -> std::collections::BTreeMap<String, u32> {
    v.as_object()
        .map(|m| {
            m.iter()
                .map(|(k, n)| (k.clone(), n.as_u64().unwrap_or(0) as u32))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn every_vector_gets_the_python_rules_answer() {
    let text = include_str!("../../../svg/tests/choose_vectors.json");
    let v: Value = serde_json::from_str(text).expect("vectors are JSON");
    let cases = v["cases"].as_array().expect("cases");
    assert!(cases.len() >= 20);
    for (i, c) in cases.iter().enumerate() {
        let r = &c["report"];
        let report = Report {
            stats: counts(&r["stats"]),
            warn: counts(&r["warn"]),
            approx: counts(&r["approx"]),
            error: r["error"].as_str().map(str::to_string),
        };
        let prefer = if c["prefer"] == "picture" {
            Prefer::Picture
        } else {
            Prefer::Shapes
        };
        let got = choose(&report, prefer, c["cap"].as_u64().expect("cap") as u32);
        let want = &c["expect"];
        let mode = if got.mode == Mode::Shapes {
            "shapes"
        } else {
            "picture"
        };
        assert_eq!(mode, want["mode"].as_str().unwrap(), "case {i}: mode");
        assert_eq!(
            got.reason,
            want["reason"].as_str().unwrap(),
            "case {i}: reason"
        );
        assert_eq!(
            u64::from(got.objects),
            want["objects"].as_u64().unwrap(),
            "case {i}: objects"
        );
        let lost: Vec<&str> = want["lost"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        assert_eq!(got.lost, lost, "case {i}: lost");
    }
}
