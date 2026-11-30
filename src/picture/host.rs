//! The one part of the picture operations that calls the host: before
//! `deck_edit` applies its operations, every SVG among them gets the PNG
//! PowerPoint stores beside it (what apps without SVG support show).
//!
//! In this order: a PNG beside the SVG with the same name that is not
//! older than it (`fig.svg` → `fig.png`); else one the plugin made earlier
//! for this exact SVG (its path, size and mtime), `media/<key>/<stem>.png`
//! in the output folder; else one LibreOffice job that makes it there, and
//! the call waits for it. A job that made nothing is tried once more with
//! LibreOffice's plain PNG filter (an older LibreOffice refuses the
//! options); when that too makes nothing, the agent is told to put a PNG
//! beside the SVG. The newest `MEDIA_KEPT` folders stay.
//!
//! Natively the host imports abort, so the logic is in pure functions
//! (tested) and the calls are thin.

use std::collections::BTreeMap;

use chimaera_plugin_api::serde_json::{json, Value};
use chimaera_plugin_api::{host, platform, Context};

use super::{beside, clean_path, sniff, Kind, HEAD, SVG_HEAD};
use crate::edit::{self, Bytes};
use crate::timing::label;

/// Made fallbacks kept in the output folder's `media/`.
pub const MEDIA_KEPT: usize = 64;
/// A made fallback's width; a tall SVG's height is capped at `PX_TALL`.
pub const PX_WIDE: u32 = 2000;
pub const PX_TALL: u32 = 4000;
/// The host state key: `{"jobs": {key: {"job", "plain"}}, "order": [key…]}`.
const STATE: &str = "pictures";
const JOBS_KEPT: usize = 16;

pub enum Prep {
    /// Every SVG's fallback: where it is, and its first bytes.
    Ready(BTreeMap<String, (edit::Bytes, Vec<u8>)>),
    /// A fallback is being made: wait for this job, then prepare again.
    Wait { job: String, text: String },
}

/// The SVG files the operations place or put in, cleaned as the
/// operations clean them, each once.
pub fn svgs(ops: &[Value]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for op in ops.iter().take(edit::OPS_FROM_FILES_MAX) {
        if !matches!(op["op"].as_str(), Some("add_picture" | "replace_picture")) {
            continue;
        }
        let Some(f) = op["file"].as_str().and_then(clean_path) else {
            continue;
        };
        if f.to_ascii_lowercase().ends_with(".svg") && !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// A made fallback's key: this exact SVG (path, size, mtime).
pub fn cache_key(path: &str, size: u64, mtime_ms: u64) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in format!("v1\0{path}\0{size}\0{mtime_ms}").bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Where LibreOffice writes the PNG for an SVG: `--outdir` is the key's
/// folder and the file keeps the SVG's stem.
pub fn made_path(key: &str, svg: &str) -> String {
    let name = svg.rsplit('/').next().unwrap_or(svg);
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    format!("media/{key}/{stem}.png")
}

/// The fallback's size in pixels: `PX_WIDE` wide in the SVG's proportions,
/// a tall one `PX_TALL` high at most.
pub fn px_size(w: f64, h: f64) -> (u32, u32) {
    let aspect = if w > 0.0 && h > 0.0 { w / h } else { 1.0 };
    let wide = f64::from(PX_WIDE);
    let (pw, ph) = if wide / aspect > f64::from(PX_TALL) {
        (f64::from(PX_TALL) * aspect, f64::from(PX_TALL))
    } else {
        (wide, wide / aspect)
    };
    (
        (pw.round() as u32).clamp(1, PX_TALL),
        (ph.round() as u32).clamp(1, PX_TALL),
    )
}

/// A `file://` URL's path part: spaces and the like escaped.
pub fn url_path(p: &str) -> String {
    p.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// LibreOffice's arguments: the SVG opened in Draw and its page exported
/// as a PNG of `px` with a transparent background (`Translucent`), or with
/// the plain filter (the SVG's own size in pixels, on white).
pub fn soffice_args(
    workspace: &str,
    output: &str,
    svg: &str,
    key: &str,
    px: (u32, u32),
    plain: bool,
) -> Vec<String> {
    let out = output.trim_end_matches('/');
    let filter = if plain {
        "png".to_string()
    } else {
        format!(
            r#"png:draw_png_Export:{{"PixelWidth":{{"type":"long","value":"{}"}},"PixelHeight":{{"type":"long","value":"{}"}},"Translucent":{{"type":"long","value":"1"}}}}"#,
            px.0, px.1
        )
    };
    vec![
        "--headless".into(),
        "--norestore".into(),
        "--nologo".into(),
        "--nodefault".into(),
        "--nolockcheck".into(),
        format!("-env:UserInstallation=file://{}/lo-profile", url_path(out)),
        "--convert-to".into(),
        filter,
        "--outdir".into(),
        format!("{out}/media/{key}"),
        format!("{}/{svg}", workspace.trim_end_matches('/')),
    ]
}

/// Folders of `media/` to remove so that one more fits in `keep`: folders
/// no record knows first, then the oldest recorded; never one in `hold`.
pub fn to_drop(dirs: &[String], order: &[String], keep: usize, hold: &[String]) -> Vec<String> {
    let room = keep.saturating_sub(1);
    if dirs.len() <= room {
        return Vec::new();
    }
    let mut ranked: Vec<&String> = dirs.iter().filter(|d| !order.contains(d)).collect();
    ranked.extend(order.iter().filter(|k| dirs.contains(k)));
    ranked
        .into_iter()
        .filter(|d| !hold.contains(d))
        .take(dirs.len() - room)
        .cloned()
        .collect()
}

/// Why a job made no PNG, from its status: LibreOffice's error line, else
/// the host's words.
pub fn why_failed(status: &Value) -> String {
    let text = |k: &str| status[k].as_str().unwrap_or("").to_string();
    for out in [text("stderr"), text("stdout")] {
        if let Some(line) = out
            .lines()
            .map(str::trim)
            .find(|l| l.to_ascii_lowercase().contains("error"))
        {
            return crate::read::excerpt(line, 160);
        }
    }
    if status["timed_out"] == true {
        return "LibreOffice ran out of time".into();
    }
    match status["error"].as_str() {
        Some(e) if !e.is_empty() => crate::read::excerpt(e, 160),
        _ => "LibreOffice made no PNG of it".into(),
    }
}

/// The refusal when no fallback can be had.
pub fn no_png(svg: &str, why: &str) -> String {
    let png = beside(svg);
    format!(
        "no PNG beside {} and none could be made: {why}. Put one beside it with the same name (for example `rsvg-convert -w 2400 {svg} -o {png}`), then call again",
        label(svg)
    )
}

fn wait_text(svg: &str) -> String {
    format!(
        "Making a PNG of {} with LibreOffice, to store beside the SVG (PowerPoint draws the SVG; apps without SVG support show the PNG). If this answer ends here, call deck_edit again with the same operations in a minute.",
        label(svg)
    )
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Record {
    pub jobs: BTreeMap<String, (String, bool)>,
    pub order: Vec<String>,
}

impl Record {
    pub fn of(v: &Value) -> Record {
        let jobs = v["jobs"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, j)| {
                        Some((
                            k.clone(),
                            (
                                j["job"].as_str()?.to_string(),
                                j["plain"].as_bool().unwrap_or(false),
                            ),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let order = v["order"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|k| k.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Record { jobs, order }
    }

    pub fn value(&self) -> Value {
        let jobs: chimaera_plugin_api::serde_json::Map<String, Value> = self
            .jobs
            .iter()
            .map(|(k, (job, plain))| (k.clone(), json!({"job": job, "plain": plain})))
            .collect();
        json!({"jobs": jobs, "order": self.order})
    }

    /// A job started for `key`: remembered, the key newest; both lists
    /// bounded.
    pub fn started(&mut self, key: &str, job: &str, plain: bool) {
        self.jobs.insert(key.to_string(), (job.to_string(), plain));
        self.order.retain(|k| k != key);
        self.order.push(key.to_string());
        // The job started longest ago goes (by `order`), never the one just
        // started: a key's place among the others says nothing of its age.
        while self.jobs.len() > JOBS_KEPT {
            let oldest = self
                .order
                .iter()
                .find(|k| k.as_str() != key && self.jobs.contains_key(*k))
                .cloned()
                .or_else(|| self.jobs.keys().find(|k| k.as_str() != key).cloned());
            match oldest {
                Some(k) => {
                    self.jobs.remove(&k);
                }
                None => break,
            }
        }
        let over = self.order.len().saturating_sub(MEDIA_KEPT * 2);
        self.order.drain(..over);
    }
}

fn record(cx: &Context) -> Record {
    Record::of(
        &host::state_get(cx, STATE)
            .ok()
            .flatten()
            .unwrap_or(Value::Null),
    )
}

fn keep(cx: &Context, r: &Record) {
    let _ = host::state_put(cx, STATE, &r.value());
}

/// Find or make every SVG's fallback (see the module's words).
pub fn prepare(cx: &Context, ops: &[Value]) -> Result<Prep, String> {
    let all = svgs(ops);
    let mut ready = BTreeMap::new();
    for svg in &all {
        // A missing or odd file: the operation says so in its own words.
        let Ok(st) = host::stat(cx, svg) else {
            continue;
        };
        if st.is_dir {
            continue;
        }
        let png = beside(svg);
        if let Ok(p) = host::stat(cx, &png) {
            if !p.is_dir && p.mtime_ms >= st.mtime_ms {
                if let Ok(head) = host::read_at(cx, &png, 0, HEAD) {
                    ready.insert(svg.clone(), (Bytes::File(png), head));
                    continue;
                }
            }
        }
        let key = cache_key(svg, st.size, st.mtime_ms);
        let made = made_path(&key, svg);
        if let Ok(head) = platform::output_read(cx, &made, 0, HEAD) {
            if !head.is_empty() {
                let mut r = record(cx);
                if r.jobs.remove(&key).is_some() {
                    keep(cx, &r);
                }
                ready.insert(svg.clone(), (Bytes::Output(made), head));
                continue;
            }
        }
        let r = record(cx);
        let plain = match r.jobs.get(&key) {
            Some((job, plain)) => {
                let status = platform::job_status(cx, job);
                if matches!(status["state"].as_str(), Some("queued" | "running")) {
                    return Ok(Prep::Wait {
                        job: job.clone(),
                        text: wait_text(svg),
                    });
                }
                if *plain {
                    return Err(no_png(svg, &why_failed(&status)));
                }
                true
            }
            None => false,
        };
        // The proportions to draw it in.
        let head = host::read_at(cx, svg, 0, SVG_HEAD).unwrap_or_default();
        let Ok(Some(s)) = sniff(&head, head.len() as u64 >= st.size) else {
            continue;
        };
        if s.kind != Kind::Svg {
            continue;
        }
        return start(cx, svg, &key, px_size(s.w, s.h), plain, &all);
    }
    Ok(Prep::Ready(ready))
}

fn start(
    cx: &Context,
    svg: &str,
    key: &str,
    px: (u32, u32),
    plain: bool,
    all: &[String],
) -> Result<Prep, String> {
    let mut r = record(cx);
    // Room in media/ first; never the folders this call uses.
    let dirs: Vec<String> = platform::output_list(cx, "media", 256)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.is_dir)
        .map(|e| e.name)
        .collect();
    let hold: Vec<String> = all
        .iter()
        .filter_map(|s| {
            host::stat(cx, s)
                .ok()
                .map(|st| cache_key(s, st.size, st.mtime_ms))
        })
        .collect();
    for d in to_drop(&dirs, &r.order, MEDIA_KEPT, &hold) {
        let _ = platform::output_remove(cx, &format!("media/{d}"));
        r.order.retain(|k| *k != d);
    }
    let _ = platform::output_remove(cx, &format!("media/{key}"));
    platform::output_write(cx, &format!("media/{key}/.keep"), b"")?;
    let roots = platform::roots(cx);
    let spec = json!({
        "program": "soffice",
        "args": soffice_args(&roots.workspace, &roots.output, svg, key, px, plain),
        "cwd": "output:",
        "label": format!("Making a PNG of {svg}"),
        "priority": "agent",
        "wall_s": platform::setting(cx, "timeout_s").and_then(|v| v.as_u64()).unwrap_or(120),
    });
    let job = platform::job_start(cx, &spec).map_err(|e| {
        if e.contains("not found") {
            no_png(svg, "LibreOffice (soffice) isn't on this host")
        } else {
            no_png(svg, &e)
        }
    })?;
    r.started(key, &job, plain);
    keep(cx, &r);
    Ok(Prep::Wait {
        job,
        text: wait_text(svg),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_svgs_of_a_call_are_found_once_and_cleaned() {
        let ops = vec![
            json!({"op": "add_picture", "file": "./figs/a.svg", "slide": 257}),
            json!({"op": "replace_picture", "file": "figs/a.svg", "shape": "257/2"}),
            json!({"op": "add_picture", "file": "figs/b.SVG"}),
            json!({"op": "add_picture", "file": "figs/c.png"}),
            json!({"op": "add_picture", "file": "../x.svg"}),
            json!({"op": "set_text", "file": "figs/d.svg"}),
        ];
        assert_eq!(svgs(&ops), vec!["figs/a.svg", "figs/b.SVG"]);
    }

    #[test]
    fn a_made_png_is_keyed_by_the_exact_svg() {
        let k = cache_key("figs/a.svg", 10, 20);
        assert_eq!(k.len(), 16);
        assert_ne!(k, cache_key("figs/a.svg", 10, 21));
        assert_ne!(k, cache_key("figs/a.svg", 11, 20));
        assert_ne!(k, cache_key("figs/b.svg", 10, 20));
        assert_eq!(
            made_path(&k, "figs/my.plot.svg"),
            format!("media/{k}/my.plot.png")
        );
        assert_eq!(beside("figs/a.svg"), "figs/a.png");
        assert_eq!(beside("figs/a.SVG"), "figs/a.png");
    }

    #[test]
    fn the_fallback_is_two_thousand_wide_in_the_svgs_proportions() {
        assert_eq!(px_size(400.0, 300.0), (2000, 1500));
        assert_eq!(px_size(160.0, 90.0), (2000, 1125));
        // Tall: the height is capped.
        assert_eq!(px_size(100.0, 400.0), (1000, 4000));
        assert_eq!(px_size(0.0, 0.0), (2000, 2000));
    }

    #[test]
    fn libreoffice_gets_its_own_profile_and_the_output_folder() {
        let a = soffice_args("/w/s p/", "/o/out", "figs/a.svg", "k1", (2000, 1500), false);
        assert_eq!(a[0], "--headless");
        assert!(a.contains(&"-env:UserInstallation=file:///o/out/lo-profile".to_string()));
        let f = &a[a.iter().position(|x| x == "--convert-to").unwrap() + 1];
        assert!(f.starts_with("png:draw_png_Export:{"), "{f}");
        assert!(
            f.contains(r#""PixelWidth":{"type":"long","value":"2000"}"#),
            "{f}"
        );
        assert!(
            f.contains(r#""PixelHeight":{"type":"long","value":"1500"}"#),
            "{f}"
        );
        assert!(f.contains(r#""Translucent""#), "{f}");
        assert_eq!(a[a.len() - 2], "/o/out/media/k1");
        assert_eq!(a[a.len() - 1], "/w/s p/figs/a.svg");
        let p = soffice_args("/w", "/o/my out", "a.svg", "k", (1, 1), true);
        assert!(p.contains(&"png".to_string()));
        assert!(p.contains(&"-env:UserInstallation=file:///o/my%20out/lo-profile".to_string()));
    }

    #[test]
    fn media_keeps_the_newest_and_never_what_the_call_uses() {
        let dirs: Vec<String> = ["a", "b", "c", "stray"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let order: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert!(to_drop(&dirs, &order, 8, &[]).is_empty());
        assert_eq!(to_drop(&dirs, &order, 3, &[]), vec!["stray", "a"]);
        assert_eq!(to_drop(&dirs, &order, 3, &["a".into()]), vec!["stray", "b"]);
    }

    #[test]
    fn the_record_is_bounded_and_round_trips() {
        let mut r = Record::default();
        for i in 0..200 {
            r.started(&format!("k{i}"), &format!("j{i}"), i % 2 == 0);
        }
        assert_eq!(r.jobs.len(), JOBS_KEPT);
        assert_eq!(r.order.len(), MEDIA_KEPT * 2);
        assert_eq!(r.order.last().unwrap(), "k199");
        // The newest jobs are the ones kept, whatever their keys' order
        // ("k199" sorts before "k2").
        assert!(
            (200 - JOBS_KEPT..200).all(|i| r.jobs.contains_key(&format!("k{i}"))),
            "{:?}",
            r.jobs.keys()
        );
        // A key that sorts before every other is kept when it is the newest.
        r.started("a-first", "j-new", true);
        assert!(r.jobs.contains_key("a-first") && r.jobs.len() == JOBS_KEPT);
        assert_eq!(Record::of(&r.value()), r);
        assert_eq!(Record::of(&Value::Null), Record::default());
    }

    #[test]
    fn a_failed_job_says_why_and_what_to_do() {
        let s = json!({"state": "done", "exit": 0, "stdout": "Fontconfig warning\nError: source file could not be loaded\n"});
        assert_eq!(why_failed(&s), "Error: source file could not be loaded");
        assert_eq!(
            why_failed(&json!({"timed_out": true})),
            "LibreOffice ran out of time"
        );
        assert_eq!(why_failed(&json!({})), "LibreOffice made no PNG of it");
        let t = no_png("figs/a.svg", "LibreOffice ran out of time");
        assert!(
            t.contains("rsvg-convert -w 2400 figs/a.svg -o figs/a.png"),
            "{t}"
        );
        assert!(
            t.starts_with("no PNG beside \"figs/a.svg\" and none could be made"),
            "{t}"
        );
    }
}
