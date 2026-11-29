//! The shared search vectors (icons/tests/search_vectors.json) against the
//! committed fixture pack: same hits, same order, same id, tier and missed.

mod common;

use deck_icons::{load, search, Prepared, Synonyms};
use serde_json::Value;

#[test]
fn all_search_vectors_match_the_python_reference() {
    let pack = load(&common::fixture()).expect("fixture pack loads");
    let prepared = Prepared::new(pack.index, &Synonyms::shared().unwrap());
    let doc: Value = serde_json::from_slice(
        &std::fs::read(common::repo_file("icons/tests/search_vectors.json")).unwrap(),
    )
    .unwrap();
    let cases = doc["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 53);
    let mut failures = Vec::new();
    for case in cases {
        let query = case["query"].as_str().unwrap();
        let limit = case.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
        let licences: Option<Vec<String>> = case.get("licences").map(|l| {
            l.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect()
        });
        let hits = search(&prepared, query, limit, licences.as_deref());
        let got: Vec<Value> = hits
            .iter()
            .map(|h| serde_json::json!({"id": h.id, "tier": h.tier, "missed": h.missed}))
            .collect();
        if Value::Array(got.clone()) != case["expect"] {
            failures.push(format!(
                "{query:?} ({}): got {}, want {}",
                case["why"],
                Value::Array(got),
                case["expect"]
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of 53 cases differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
