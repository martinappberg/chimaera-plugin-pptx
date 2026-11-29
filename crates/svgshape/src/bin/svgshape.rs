//! The converter from the command line, for the measuring harness and for
//! looking at one file. Not part of the plugin.
//!
//!     svgshape convert <in.svg> --frame x,y,w,h --first-id N [--tint tx1|RRGGBB] [--name NAME] [--loose yes] [--media-dir DIR]
//!
//!     svgshape survey <folder> [--tint tx1]
//!
//! `convert` prints one JSON object: `xml` (the group), `report` (stats, warn,
//! approx, error), `choice` (mode, reason, objects), `placed`, `ids`,
//! `media` (token, file, content type; the bytes are written into
//! `--media-dir`), and `parts`. `survey` converts every `.svg` under a
//! folder into a one-inch frame and prints one tab-separated line per file:
//! path, mode, objects, milliseconds, reason (a panic is a line too).

use std::path::PathBuf;

use deck_svgshape::{choose, convert, json_str, Frame, Mode, Options, Prefer, Tint, SHAPE_CAP};

fn fail(msg: &str) -> ! {
    eprintln!("svgshape: {msg}");
    std::process::exit(2);
}

fn svgs(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            svgs(&p, out);
        } else if p.extension().is_some_and(|e| e == "svg") {
            out.push(p);
        }
    }
}

fn survey(dir: &str, tint: Option<Tint>) {
    let mut files = Vec::new();
    svgs(std::path::Path::new(dir), &mut files);
    std::panic::set_hook(Box::new(|_| {}));
    for f in files {
        let Ok(bytes) = std::fs::read(&f) else {
            continue;
        };
        let svg = String::from_utf8_lossy(&bytes).into_owned();
        let mut opt = Options::new(
            Frame {
                x: 914_400,
                y: 914_400,
                w: 914_400,
                h: 914_400,
            },
            2,
        );
        opt.tint = tint.clone();
        let t0 = std::time::Instant::now();
        let got = std::panic::catch_unwind(|| {
            let c = convert(&svg, &opt);
            let ch = choose(&c.report, Prefer::Shapes, SHAPE_CAP);
            (ch, c.xml.len(), c.tinted)
        });
        let ms = t0.elapsed().as_millis();
        match got {
            Ok((ch, bytes, tinted)) => println!(
                "{}\t{}\t{}\t{ms}\t{bytes}\t{}\t{}",
                f.display(),
                if ch.mode == Mode::Shapes {
                    "shapes"
                } else {
                    "picture"
                },
                ch.objects,
                tinted.unwrap_or("-"),
                ch.reason
            ),
            Err(_) => println!(
                "{}\tPANIC\t0\t{ms}\t0\t-\tthe converter panicked",
                f.display()
            ),
        }
    }
}

fn tint_of(val: &str) -> Tint {
    let hex = val.trim_start_matches('#');
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        let n = u32::from_str_radix(hex, 16).unwrap_or(0);
        Tint::Rgb([(n >> 16) as u8, (n >> 8) as u8, n as u8])
    } else {
        Tint::Scheme(val.to_string())
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("survey") && args.len() >= 2 {
        let tint = match (args.get(2).map(String::as_str), args.get(3)) {
            (Some("--tint"), Some(v)) => Some(tint_of(v)),
            _ => None,
        };
        survey(&args[1], tint);
        return;
    }
    if args.first().map(String::as_str) != Some("convert") || args.len() < 2 {
        fail("usage: svgshape convert <in.svg> --frame x,y,w,h --first-id N [--tint tx1|RRGGBB] [--name NAME] [--loose yes] [--media-dir DIR]\n       svgshape survey <folder> [--tint tx1]");
    }
    let input = PathBuf::from(&args[1]);
    let mut frame = Frame {
        x: 0,
        y: 0,
        w: 12_192_000,
        h: 6_858_000,
    };
    let mut first_id = 2u32;
    let mut tint = None;
    let mut name = None;
    let mut loose = false;
    let mut media_dir: Option<PathBuf> = None;
    let mut i = 2;
    while i < args.len() {
        let val = args
            .get(i + 1)
            .cloned()
            .unwrap_or_else(|| fail("a flag needs a value"));
        match args[i].as_str() {
            "--frame" => {
                let v: Vec<i64> = val
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .collect();
                if v.len() != 4 {
                    fail("--frame is x,y,w,h in EMU");
                }
                frame = Frame {
                    x: v[0],
                    y: v[1],
                    w: v[2],
                    h: v[3],
                };
            }
            "--first-id" => {
                first_id = val
                    .parse()
                    .unwrap_or_else(|_| fail("--first-id is a number"))
            }
            "--tint" => tint = Some(tint_of(&val)),
            "--name" => name = Some(val),
            "--loose" => loose = val == "yes",
            "--media-dir" => media_dir = Some(PathBuf::from(val)),
            other => fail(&format!("unknown flag {other}")),
        }
        i += 2;
    }
    let svg = match std::fs::read(&input) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => fail(&format!("{}: {e}", input.display())),
    };
    let mut opt = Options::new(frame, first_id);
    opt.tint = tint;
    opt.name = name;
    opt.loose = loose;
    let c = convert(&svg, &opt);
    let choice = choose(&c.report, Prefer::Shapes, SHAPE_CAP);

    let mut media = Vec::new();
    for (n, m) in c.media.iter().enumerate() {
        let file = match &media_dir {
            Some(dir) => {
                let path = dir.join(format!("media{}.{}", n + 1, m.ext));
                if let Err(e) =
                    std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, &m.bytes))
                {
                    fail(&format!("{}: {e}", path.display()));
                }
                path.display().to_string()
            }
            None => String::new(),
        };
        media.push(format!(
            "{{\"token\": {}, \"file\": {}, \"content_type\": {}, \"bytes\": {}}}",
            json_str(&m.token),
            json_str(&file),
            json_str(m.content_type),
            m.bytes.len()
        ));
    }
    let parts: Vec<String> = c
        .parts
        .iter()
        .map(|p| {
            format!(
                "{{\"id\": {}, \"name\": {}, \"kind\": {}, \"depth\": {}}}",
                p.id,
                json_str(&p.name),
                json_str(p.kind),
                p.depth
            )
        })
        .collect();
    let placed = match c.placed {
        Some(f) => format!("[{}, {}, {}, {}]", f.x, f.y, f.w, f.h),
        None => "null".into(),
    };
    println!(
        "{{\"xml\": {}, \"report\": {}, \"choice\": {{\"mode\": {}, \"reason\": {}, \"objects\": {}}}, \"placed\": {placed}, \"size\": [{}, {}], \"id\": {}, \"ids\": {}, \"tinted\": {}, \"media\": [{}], \"parts\": [{}]}}",
        json_str(&c.xml),
        c.report.json(),
        json_str(if choice.mode == Mode::Shapes { "shapes" } else { "picture" }),
        json_str(&choice.reason),
        choice.objects,
        c.size.0,
        c.size.1,
        c.id,
        c.ids,
        c.tinted.map_or("null".to_string(), json_str),
        media.join(", "),
        parts.join(", "),
    );
}
