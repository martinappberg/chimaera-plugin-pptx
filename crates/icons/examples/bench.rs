//! Load time and search latency on unpacked packs (release build):
//!
//!     cargo run --release --example bench -- PACK_DIR [PACK_DIR ...]
//!     cargo run --release --example bench -- PACK_DIR --query "petri dish"

#[path = "../tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::time::Instant;

use deck_icons::{credit, load, search, search_all, Prepared, Synonyms};

const QUERIES: &[&str] = &[
    "dna",
    "gene",
    "mouse",
    "mice",
    "rat",
    "arrow",
    "arrow right",
    "arrow-left",
    "Arrow_Up",
    "chevron down",
    "heart",
    "heart pulse",
    "pulse",
    "microscope",
    "microscpe",
    "flask",
    "beaker",
    "test tube",
    "pipette",
    "lab",
    "bacteria",
    "virus",
    "germ",
    "bug",
    "drug",
    "pill",
    "syringe",
    "vaccine",
    "hospital",
    "stethoscope",
    "warning",
    "alert",
    "error",
    "check",
    "delete",
    "trash",
    "search",
    "zoom in",
    "settings",
    "user",
    "users",
    "team",
    "person",
    "brain",
    "neuron",
    "eye",
    "bone",
    "skull",
    "atom",
    "molecule",
    "chart",
    "bar chart",
    "pie chart",
    "line chart",
    "scatter",
    "histogram",
    "statistics",
    "data",
    "database",
    "table",
    "file",
    "document",
    "paper",
    "book",
    "publication",
    "pen",
    "pencil",
    "edit",
    "calendar",
    "clock",
    "time",
    "timer",
    "globe",
    "earth",
    "map",
    "pin",
    "location",
    "cloud",
    "server",
    "cpu",
    "computer",
    "laptop",
    "phone",
    "mail",
    "email",
    "message",
    "lightbulb",
    "idea",
    "target",
    "trophy",
    "thermometer",
    "temperature",
    "snowflake",
    "flame",
    "leaf",
    "tree",
    "plant",
    "fish",
    "bird",
    "rocket",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dirs, query) = match args.iter().position(|a| a == "--query") {
        Some(k) => (args[..k].to_vec(), args.get(k + 1).cloned()),
        None => (args, None),
    };
    let syn = Synonyms::shared().unwrap();
    let mut prepared = Vec::new();
    let mut metas = Vec::new();
    for d in &dirs {
        let src = common::DirSource(PathBuf::from(d));
        let t0 = Instant::now();
        let pack = match load(&src) {
            Ok(p) => p,
            Err(e) => {
                println!("{d}: {e}");
                continue;
            }
        };
        let t1 = Instant::now();
        let n = pack.index.icons.len();
        metas.push(pack.meta);
        let p = Prepared::new(pack.index, &syn);
        let t2 = Instant::now();
        let mut times = Vec::new();
        for q in QUERIES {
            let s = Instant::now();
            std::hint::black_box(search(&p, q, 20, None));
            times.push(s.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(|a, b| a.total_cmp(b));
        println!(
            "{:<12} icons {:>5}  load+parse {:>6.2} ms  prepare {:>6.2} ms  100 queries {:>7.2} ms  median {:.3} ms  p95 {:.3} ms  max {:.3} ms",
            p.index().set,
            n,
            (t1 - t0).as_secs_f64() * 1000.0,
            (t2 - t1).as_secs_f64() * 1000.0,
            times.iter().sum::<f64>(),
            times[times.len() / 2],
            times[times.len() * 95 / 100],
            times[times.len() - 1],
        );
        prepared.push(p);
    }
    let refs: Vec<&Prepared> = prepared.iter().collect();
    if refs.len() > 1 {
        let s = Instant::now();
        for q in QUERIES {
            std::hint::black_box(search_all(&refs, q, 20, None));
        }
        println!(
            "all packs: 100 merged queries {:.2} ms",
            s.elapsed().as_secs_f64() * 1000.0
        );
    }
    if let Some(q) = query {
        for h in search_all(&refs, &q, 24, None) {
            let p = refs[h.pack];
            let c = credit(&metas[h.pack], p.index(), &p.index().icons[h.entry]);
            println!(
                "{:<10} {:<32} {:<10} {:<12} {} | {}",
                h.set,
                h.id,
                deck_icons::tier_name(h.tier),
                h.spdx,
                h.reason,
                c.line
            );
        }
    }
}
