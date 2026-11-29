//! `format_text` and the paragraph properties, on decks PowerPoint saved
//! (the timing corpus) and the curated themes' sample decks.

use chimaera_plugin_api::serde_json::{json, Value};

use crate::edit::testkit::{corpus, pkg_of};
use crate::edit::{Cx, Done, Fail, NoFiles, Pkg};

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

fn part_of(pkg: &Pkg, slide: u32) -> String {
    crate::edit::slide_at(pkg, slide).unwrap().part
}

fn xml(pkg: &Pkg, slide: u32) -> String {
    pkg.text(&part_of(pkg, slide)).unwrap().to_string()
}

#[test]
#[ignore]
fn probe() {
    let mut pkg = pkg_of(&corpus("paragraphs"));
    let d = run(
        &mut pkg,
        &json!({"op": "format_text", "shape": "256/3", "bullets": "•", "paras": "1-2"}),
    )
    .unwrap();
    println!("{}", d.line);
    let d = run(&mut pkg, &json!({"op": "format_text", "shape": "256/3", "bold": true, "color": "accent2", "text": "cond", "paras": 2})).unwrap();
    println!("{}", d.line);
    let d = run(&mut pkg, &json!({"op": "format_text", "shape": "256/3", "align": "center", "level": 1, "size": 20.5, "paras": [3]})).unwrap();
    println!("{}", d.line);
    let x = xml(&pkg, 256);
    println!(
        "{}",
        &x[x.find("name=\"Body\"").unwrap()..]
            .split("</p:sp>")
            .next()
            .unwrap()
    );
    let mut pkg = pkg_of(&theme("academic"));
    let d = run(
        &mut pkg,
        &json!({"op": "format_text", "shape": "259/3", "bullets": "none", "paras": 1}),
    )
    .unwrap();
    println!("{}", d.line);
    let d = run(
        &mut pkg,
        &json!({"op": "format_text", "shape": "259/3", "bullets": "number", "paras": 2}),
    )
    .unwrap();
    println!("{}", d.line);
    let d = run(&mut pkg, &json!({"op": "format_text", "shape": "259/3", "bullets": "layout", "paras": "1-2", "italic": true})).unwrap();
    println!("{}", d.line);
    let x = xml(&pkg, 259);
    println!(
        "{}",
        &x[x.find("Text Placeholder 2").unwrap()..]
            .split("</p:sp>")
            .next()
            .unwrap()
    );
}
