//! The plugin itself: the agent tools, the Check file action, the Slides
//! and Themes tabs, and the render pipeline — LibreOffice turns a deck into
//! a PDF as a job; the component rasterizes it page by page (`render`),
//! measures its text lines, checks the deck (`checks`) and publishes the
//! problems as `diagnostics/1` (key = the deck's folder key, line = slide).
//!
//! State (the host's, per workspace, 64 KiB, memory-only): `renders` (per
//! deck: its stamp, state, job, pages done), `jobs` (job → deck), `current`
//! (the deck the Slides tab shows), `shown` (when the tab last drew); kept
//! across restarts: `looks` (per deck: the snapshot an agent's answer was
//! last made from, its stamp and when).
//! Files: the output folder's `decks/<key>/` (the PDF, `slide-NNN.png`,
//! `sheet-N.png`, `m-NNN.json` per page, `deck.pptx` for a large deck),
//! `snapshots/<key>/<ms>.json` (the newest 8 per deck) and `themes/` (each
//! template and its preview, written on demand).

use chimaera_plugin_api::serde_json::{self, json, Map, Value};
use chimaera_plugin_api::{
    host, platform, Context, Event, JobEnd, Level, Plugin, ToolDef, ToolResult,
};

use crate::checks::{self, Finding, Measured, Page, TextLine};
use crate::snapshot;
use crate::{pptx, read, render, themes, view, zip};

pub struct Pptx;

type Obj = Map<String, Value>;

const DECKS_KEPT: usize = 12;
const PDF_MAX: u64 = 48 << 20;
const READ_CHUNK: u32 = 8 << 20;
const SLIDE_PX: u32 = 1600;
/// Rasterizing stops this long into a call and resumes in the next: a
/// tool's resume has 5 s, `job-finished` 30 s.
const RESUME_BUDGET_MS: u64 = 3_000;
const EVENT_BUDGET_MS: u64 = 24_000;
const TAB_OPEN_MS: u64 = 10 * 60 * 1000;
const SHOW_MAX: usize = 6;
/// Bumped when the pictures or measurements change, so an update never
/// answers with renders an older build made.
const RENDER_V: u32 = 2;

const JSON_FILTER: &str = r#"pdf:impress_pdf_Export:{"ExportHiddenSlides":{"type":"boolean","value":"true"},"ReduceImageResolution":{"type":"boolean","value":"true"},"MaxImageResolution":{"type":"long","value":"150"},"Quality":{"type":"long","value":"85"}}"#;

fn get(cx: &Context, key: &str) -> Value {
    host::state_get(cx, key)
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({}))
}

fn put(cx: &Context, key: &str, value: &Value) {
    if let Err(err) = host::state_put(cx, key, value) {
        host::log(Level::Warn, &format!("pptx: state {key} not kept: {err}"));
    }
}

fn renders(cx: &Context) -> Obj {
    get(cx, "renders").as_object().cloned().unwrap_or_default()
}

fn save_renders(cx: &Context, mut map: Obj) {
    while map.len() > DECKS_KEPT {
        let oldest = map
            .iter()
            .min_by_key(|(_, v)| v["touched"].as_u64().unwrap_or(0))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
    put(cx, "renders", &Value::Object(map));
}

fn render_of(cx: &Context, path: &str) -> Value {
    renders(cx).get(path).cloned().unwrap_or_else(|| json!({}))
}

fn set_render(cx: &Context, path: &str, f: impl FnOnce(&mut Obj)) {
    let mut all = renders(cx);
    let entry = all.entry(path.to_string()).or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    if let Some(o) = entry.as_object_mut() {
        o.insert("touched".into(), json!(host::now_ms()));
        f(o);
    }
    save_renders(cx, all);
}

/// A deck's folder in the output: readable, unique per path.
pub fn key(path: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let stem: String = path
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .trim_end_matches(".pptx")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    format!("{stem}-{:08x}", h as u32)
}

fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

/// The deck's size and mtime: a render is of this exact file.
fn stamp(cx: &Context, path: &str) -> Result<String, String> {
    let st = host::stat(cx, path)?;
    if st.is_dir {
        return Err(format!("{path} is a folder"));
    }
    Ok(format!("{}:{}:v{RENDER_V}", st.size, st.mtime_ms))
}

/// A workspace-relative `.pptx` an agent names.
fn deck_path(args: &Value) -> Result<String, String> {
    let path = args["path"]
        .as_str()
        .ok_or("give `path`: the .pptx file, workspace-relative")?
        .trim()
        .trim_start_matches("./")
        .to_string();
    if !path.to_ascii_lowercase().ends_with(".pptx")
        || path.starts_with('/')
        || path.split('/').any(|c| c == "..")
    {
        return Err(format!("{path}: give a workspace-relative .pptx file"));
    }
    Ok(path)
}

fn ago(ms: u64) -> String {
    let s = host::now_ms().saturating_sub(ms) / 1000;
    match s {
        0..=9 => "just now".into(),
        10..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("{} h ago", s / 3600),
    }
}

// ---- reading the deck ----

/// The deck from a copy in the output folder, read in ranges.
struct OutputSource<'a> {
    cx: &'a Context,
    path: String,
    len: u64,
}

impl zip::Source for OutputSource<'_> {
    fn len(&self) -> u64 {
        self.len
    }
    fn read(&self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let want = (len - out.len()).min(READ_CHUNK as usize) as u32;
            let got = platform::output_read(self.cx, &self.path, offset + out.len() as u64, want)?;
            if got.is_empty() {
                break;
            }
            out.extend_from_slice(&got);
        }
        Ok(out)
    }
}

enum Read {
    Deck(pptx::Deck),
    /// Too large for one read: copying it into the output folder (a job).
    Copying,
}

fn read_deck(cx: &Context, path: &str, by: &str) -> Result<Read, String> {
    let st = host::stat(cx, path)?;
    if st.size <= u64::from(READ_CHUNK) {
        let bytes = host::read(cx, path, READ_CHUNK)?;
        let z = zip::Zip::open(&bytes).map_err(|e| format!("{path}: {e}"))?;
        return pptx::read(&z, &bytes)
            .map(Read::Deck)
            .map_err(|e| format!("{path}: {e}"));
    }
    let k = key(path);
    let copy = format!("decks/{k}/deck.pptx");
    let r = render_of(cx, path);
    let stamp = format!("{}:{}", st.size, st.mtime_ms);
    if r["copy_stamp"].as_str() == Some(stamp.as_str()) {
        let src = OutputSource {
            cx,
            path: copy,
            len: st.size,
        };
        let z = zip::Zip::open(&src).map_err(|e| format!("{path}: {e}"))?;
        return pptx::read(&z, &src)
            .map(Read::Deck)
            .map_err(|e| format!("{path}: {e}"));
    }
    let roots = platform::roots(cx);
    platform::output_write(cx, &format!("decks/{k}/.keep"), b"")?;
    let job = platform::job_start(
        cx,
        &json!({
            "program": "cp",
            "args": [format!("{}/{path}", roots.workspace.trim_end_matches('/')),
                     format!("{}/{copy}", roots.output.trim_end_matches('/'))],
            "label": format!("Copying {path} to check it"),
            "priority": by,
            "wall_s": 60,
        }),
    )?;
    remember_job(cx, &job, path, "copy");
    set_render(cx, path, |o| {
        o.insert("copy_job".into(), json!(job));
        o.insert("copy_for".into(), json!(stamp));
    });
    Ok(Read::Copying)
}

fn remember_job(cx: &Context, job: &str, path: &str, kind: &str) {
    let mut jobs = get(cx, "jobs").as_object().cloned().unwrap_or_default();
    jobs.insert(job.to_string(), json!({"deck": path, "kind": kind}));
    while jobs.len() > 32 {
        let first = jobs.keys().next().cloned();
        if let Some(k) = first {
            jobs.remove(&k);
        }
    }
    put(cx, "jobs", &Value::Object(jobs));
}

fn job_of(cx: &Context, job: &str) -> Option<(String, String)> {
    let j = get(cx, "jobs")[job].clone();
    Some((
        j["deck"].as_str()?.to_string(),
        j["kind"].as_str()?.to_string(),
    ))
}

// ---- what changed since the last look ----

/// The deck and the file's stamp taken before reading it; when the file
/// changed while it was read, it is read once more.
fn read_stamped(cx: &Context, path: &str, by: &str) -> Result<(Read, Option<String>), String> {
    stamped(
        || {
            host::stat(cx, path)
                .ok()
                .map(|st| format!("{}:{}", st.size, st.mtime_ms))
        },
        || read_deck(cx, path, by),
    )
}

/// Stamp, read, stamp again; on a difference, read once more under the
/// newer stamp.
fn stamped<T>(
    stamp: impl Fn() -> Option<String>,
    mut read: impl FnMut() -> Result<T, String>,
) -> Result<(T, Option<String>), String> {
    let before = stamp();
    let first = read()?;
    let after = stamp();
    if after == before {
        return Ok((first, before));
    }
    Ok((read()?, after))
}

/// The output folder and kept state, as the snapshot bookkeeping sees them.
struct HostStore<'a> {
    cx: &'a Context,
}

impl snapshot::Store for HostStore<'_> {
    fn read(&self, f: &str) -> Option<Vec<u8>> {
        platform::output_read(self.cx, f, 0, snapshot::BYTES_MAX as u32 + 1).ok()
    }
    fn write(&mut self, f: &str, b: &[u8]) -> bool {
        platform::output_write(self.cx, f, b).is_ok()
    }
    fn remove(&mut self, p: &str) {
        let _ = platform::output_remove(self.cx, p);
    }
    fn list(&self, dir: &str) -> Vec<String> {
        platform::output_list(self.cx, dir, 256)
            .map(|v| v.into_iter().map(|e| e.name).collect())
            .unwrap_or_default()
    }
    fn looks(&self) -> Value {
        get(self.cx, "looks")
    }
    fn keep_looks(&mut self, v: &Value) -> bool {
        match platform::state_keep(self.cx, "looks", v) {
            Ok(()) => true,
            Err(err) => {
                host::log(Level::Warn, &format!("pptx: looks not kept: {err}"));
                false
            }
        }
    }
}

/// This agent session's look at the deck: the change block, if any.
fn look(cx: &Context, path: &str, deck: &pptx::Deck, stamp: Option<&str>) -> String {
    let Some(stamp) = stamp else {
        return String::new();
    };
    snapshot::look(
        &mut HostStore { cx },
        cx.session.as_deref(),
        path,
        &key(path),
        deck,
        stamp,
        host::now_ms(),
        &ago,
    )
}

/// What a waiting tool call asked for, by its job.
fn remember_wait(cx: &Context, job: &str, args: &Value) {
    let mut waits = get(cx, "waits").as_object().cloned().unwrap_or_default();
    insert_bounded(&mut waits, job, args.clone(), 16);
    put(cx, "waits", &Value::Object(waits));
}

/// Insert, then drop the oldest entries past `max` (the map is sorted by
/// key, so each entry carries its order).
fn insert_bounded(map: &mut Obj, key: &str, value: Value, max: usize) {
    let seq = map
        .values()
        .filter_map(|v| v["seq"].as_u64())
        .max()
        .unwrap_or(0)
        + 1;
    map.insert(key.to_string(), json!({"seq": seq, "v": value}));
    while map.len() > max {
        let oldest = map
            .iter()
            .min_by_key(|(_, v)| v["seq"].as_u64().unwrap_or(0))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
}

fn waited(cx: &Context, job: &str) -> Value {
    get(cx, "waits")[job]["v"].clone()
}

// ---- rendering ----

enum Start {
    /// This exact file is rendered already.
    Ready,
    Job(String),
}

fn start_render(cx: &Context, path: &str, by: &str, force: bool) -> Result<Start, String> {
    let stamp = stamp(cx, path)?;
    let r = render_of(cx, path);
    if let Some(job) = r["job"].as_str() {
        return Ok(Start::Job(job.to_string()));
    }
    if !force && r["state"] == "done" && r["stamp"].as_str() == Some(stamp.as_str()) {
        return Ok(Start::Ready);
    }
    let k = key(path);
    let roots = platform::roots(cx);
    let out = roots.output.trim_end_matches('/').to_string();
    platform::output_write(cx, &format!("decks/{k}/.keep"), b"")?;
    let plain = get(cx, "lo")["plain"].as_bool() == Some(true);
    let profile = format!("file://{}/lo-profile", url_path(&out));
    let spec = json!({
        "program": "soffice",
        "args": [
            "--headless", "--norestore", "--nologo", "--nodefault", "--nolockcheck",
            format!("-env:UserInstallation={profile}"),
            "--convert-to", if plain { "pdf" } else { JSON_FILTER },
            "--outdir", format!("{out}/decks/{k}"),
            format!("{}/{path}", roots.workspace.trim_end_matches('/')),
        ],
        "cwd": "output:",
        "label": format!("Rendering {path}"),
        "priority": by,
        "wall_s": platform::setting(cx, "timeout_s").and_then(|v| v.as_u64()).unwrap_or(120),
    });
    match platform::job_start(cx, &spec) {
        Ok(job) => {
            remember_job(cx, &job, path, "render");
            set_render(cx, path, |o| {
                o.insert("job".into(), json!(job));
                o.insert("state".into(), json!("rendering"));
                o.insert("stamp".into(), json!(stamp));
                o.insert("plain".into(), json!(plain));
                o.insert("done_pages".into(), json!(0));
                o.remove("error");
            });
            watch_decks(cx);
            platform::invalidate(cx, "slides");
            Ok(Start::Job(job))
        }
        Err(err) => {
            let missing = err.contains("not found");
            set_render(cx, path, |o| {
                o.insert(
                    "state".into(),
                    json!(if missing { "missing" } else { "failed" }),
                );
                o.insert("error".into(), json!(err));
            });
            platform::invalidate(cx, "slides");
            Err(if missing {
                format!("LibreOffice (soffice) isn't on this host: {err}. Ask the user to install LibreOffice, or to load it in Environment settings. check_deck still works without it.")
            } else {
                err
            })
        }
    }
}

/// A `file://` URL's path part: spaces and the like escaped.
fn url_path(p: &str) -> String {
    p.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn watch_decks(cx: &Context) {
    let mut paths: Vec<String> = renders(cx).keys().cloned().collect();
    paths.truncate(256);
    let _ = platform::watch(cx, &paths);
}

fn read_output(cx: &Context, path: &str, max: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let got = platform::output_read(cx, path, out.len() as u64, READ_CHUNK)?;
        let done = (got.len() as u32) < READ_CHUNK;
        out.extend_from_slice(&got);
        if out.len() as u64 > max {
            return Err(format!("the rendered PDF is over {} MiB", max >> 20));
        }
        if done {
            return Ok(out);
        }
    }
}

/// The render job ended (or was found ended): rasterize what remains,
/// within `budget_ms`. Whether everything is done.
fn advance(cx: &Context, path: &str, budget_ms: u64) -> bool {
    let started = host::now_ms();
    let r = render_of(cx, path);
    match r["state"].as_str() {
        Some("done") => return true,
        Some("rendering") => {}
        _ => return true,
    }
    // The job's own end, if it is still recorded as running.
    if let Some(job) = r["job"].as_str().map(str::to_string) {
        let status = platform::job_status(cx, &job);
        if status["state"] != "done" {
            return false;
        }
        let ok = status["exit"].as_i64() == Some(0);
        set_render(cx, path, |o| {
            o.remove("job");
            o.insert("last_job".into(), json!(job));
            o.insert("job_ok".into(), json!(ok));
        });
    }
    let k = key(path);
    let pdf_path = format!("decks/{k}/{}.pdf", stem(path));
    let bytes = match read_output(cx, &pdf_path, PDF_MAX) {
        Ok(b) if !b.is_empty() => b,
        other => {
            let r = render_of(cx, path);
            // An older LibreOffice refuses the JSON filter options: once
            // more with the plain filter.
            if r["plain"] != true && r["retried"] != true {
                let mut lo = get(cx, "lo");
                lo["plain"] = json!(true);
                put(cx, "lo", &lo);
                set_render(cx, path, |o| {
                    o.insert("retried".into(), json!(true));
                    o.insert("state".into(), json!("failed"));
                });
                let _ = start_render(cx, path, "user", true);
                return false;
            }
            let why = match other {
                Err(e) if e.contains("over") => e,
                _ => last_words(cx, r["last_job"].as_str().unwrap_or("")),
            };
            set_render(cx, path, |o| {
                o.insert("state".into(), json!("failed"));
                o.insert("error".into(), json!(why));
            });
            platform::invalidate(cx, "slides");
            return true;
        }
    };
    let fonts = render::Doc::fonts(&bytes);
    let doc = match render::Doc::open(bytes) {
        Ok(d) => d,
        Err(e) => {
            set_render(cx, path, |o| {
                o.insert("state".into(), json!("failed"));
                o.insert("error".into(), json!(e));
            });
            return true;
        }
    };
    let pages = doc.pages();
    let mut done = render_of(cx, path)["done_pages"].as_u64().unwrap_or(0) as usize;
    while done < pages {
        if host::now_ms().saturating_sub(started) > budget_ms {
            set_render(cx, path, |o| {
                o.insert("done_pages".into(), json!(done));
                o.insert("pages".into(), json!(pages));
            });
            return false;
        }
        let n = done + 1;
        match doc
            .rgba(done, SLIDE_PX)
            .and_then(|(w, h, rgba)| render::png(w, h, &rgba))
        {
            Ok(png) => {
                let _ = platform::output_write(cx, &format!("decks/{k}/slide-{n:03}.png"), &png);
            }
            Err(e) => host::log(Level::Warn, &format!("pptx: slide {n} of {path}: {e}")),
        }
        let page = doc.measure(done);
        let lines: Vec<Value> = page
            .lines
            .iter()
            .map(|l| {
                json!([
                    l.x0.round(),
                    l.y0.round(),
                    l.x1.round(),
                    l.y1.round(),
                    l.text
                ])
            })
            .collect();
        let m = json!({"w": page.w, "h": page.h, "lines": lines});
        let _ = platform::output_write(
            cx,
            &format!("decks/{k}/m-{n:03}.json"),
            m.to_string().as_bytes(),
        );
        done = n;
    }
    // Contact sheets: 12 slides each, from the slide pictures just made.
    let sheets = make_sheets(cx, &k, &doc, pages);
    let _ = platform::output_write(
        cx,
        &format!("decks/{k}/fonts.json"),
        json!(fonts).to_string().as_bytes(),
    );
    set_render(cx, path, |o| {
        o.insert("state".into(), json!("done"));
        o.insert("pages".into(), json!(pages));
        o.insert("done_pages".into(), json!(pages));
        o.insert("sheets".into(), json!(sheets));
        o.insert("at".into(), json!(host::now_ms()));
        o.insert("pdf".into(), json!(format!("output:{pdf_path}")));
    });
    let _ = check(cx, path);
    platform::invalidate(cx, "slides");
    true
}

type Checked = (Vec<Finding>, bool, pptx::Deck, Option<String>);

fn make_sheets(cx: &Context, k: &str, doc: &render::Doc, pages: usize) -> usize {
    let per = (render::SHEET_COLS * render::SHEET_ROWS) as usize;
    let count = pages.div_ceil(per);
    for s in 0..count {
        let first = s * per;
        let last = (first + per).min(pages);
        let Ok((w, h, _)) = doc.rgba(first, 8) else {
            continue;
        };
        let aspect = f64::from(w) / f64::from(h.max(1));
        let mut sheet = render::Sheet::new(SLIDE_PX, aspect, (last - first) as u32);
        for i in first..last {
            let Ok((w, h, rgba)) = doc.rgba(i, sheet.cell_width() * 2) else {
                continue;
            };
            let (tw, th, t) = render::shrink(w, h, &rgba, sheet.cell_width());
            sheet.put((i - first) as u32, i + 1, tw, th, &t);
        }
        if let Ok(png) = render::png(sheet.w, sheet.h, &sheet.rgba) {
            let _ = platform::output_write(cx, &format!("decks/{k}/sheet-{}.png", s + 1), &png);
        }
    }
    count
}

/// What the job printed last: why LibreOffice stopped.
fn last_words(cx: &Context, job: &str) -> String {
    let read = |f: &str| {
        platform::output_read(cx, &format!(".jobs/{job}/{f}"), 0, 64 << 10)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    };
    let text = format!("{}\n{}", read("stderr.log"), read("stdout.log"));
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Fontconfig"))
        .collect();
    match lines.last() {
        Some(l) => l.chars().take(300).collect(),
        None => "LibreOffice wrote no PDF and said nothing.".into(),
    }
}

fn measured(cx: &Context, path: &str) -> Option<Measured> {
    let r = render_of(cx, path);
    if r["state"] != "done" || r["stamp"].as_str() != stamp(cx, path).ok().as_deref() {
        return None;
    }
    let k = key(path);
    let pages = r["pages"].as_u64().unwrap_or(0) as usize;
    let mut m = Measured::default();
    for n in 1..=pages {
        let bytes =
            platform::output_read(cx, &format!("decks/{k}/m-{n:03}.json"), 0, 4 << 20).ok()?;
        let v: Value = serde_json::from_slice(&bytes).ok()?;
        m.pages.push(Page {
            w: v["w"].as_f64().unwrap_or(0.0),
            h: v["h"].as_f64().unwrap_or(0.0),
            lines: v["lines"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|l| TextLine {
                    x0: l[0].as_f64().unwrap_or(0.0),
                    y0: l[1].as_f64().unwrap_or(0.0),
                    x1: l[2].as_f64().unwrap_or(0.0),
                    y1: l[3].as_f64().unwrap_or(0.0),
                    text: l[4].as_str().unwrap_or("").to_string(),
                })
                .collect(),
        });
    }
    m.fonts = platform::output_read(cx, &format!("decks/{k}/fonts.json"), 0, 64 << 10)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    Some(m)
}

/// The deck checked: findings sorted, published as `diagnostics/1`.
/// None while a large deck is still being copied to be read.
fn check(cx: &Context, path: &str) -> Result<Option<Checked>, String> {
    let (deck, stamp) = match read_stamped(cx, path, "user")? {
        (Read::Deck(d), s) => (d, s),
        (Read::Copying, _) => return Ok(None),
    };
    let mut all = checks::static_checks(&deck);
    let measured = measured(cx, path);
    let was_measured = measured.is_some();
    if let Some(m) = measured {
        all.extend(checks::measured_checks(&deck, &m));
    }
    let all = checks::sorted(all);
    let items: Vec<Value> = all
        .iter()
        .take(200)
        .map(|f| {
            json!({
                "file": path,
                "severity": f.severity,
                "line": f.slide.max(1),
                "message": match &f.shape {
                    Some(s) => format!("Slide {} · {s}: {}", f.slide, f.message),
                    None if f.slide == 0 => format!("Deck: {}", f.message),
                    None => format!("Slide {}: {}", f.slide, f.message),
                },
                "context": f.fix,
                "source": "pptx",
            })
        })
        .collect();
    let _ = platform::publish(cx, "diagnostics/1", &key(path), &json!({"items": items}));
    let per_slide: Vec<usize> = (1..=deck.slides.len())
        .map(|n| {
            all.iter()
                .filter(|f| f.slide == n && f.severity != "info")
                .count()
        })
        .collect();
    set_render(cx, path, |o| {
        o.insert(
            "errors".into(),
            json!(all.iter().filter(|f| f.severity == "error").count()),
        );
        o.insert(
            "warnings".into(),
            json!(all.iter().filter(|f| f.severity == "warning").count()),
        );
        o.insert("per_slide".into(), json!(per_slide));
        o.insert("slides".into(), json!(deck.slides.len()));
    });
    Ok(Some((all, was_measured, deck, stamp)))
}

// ---- answers ----

/// `"2-5,9"` → [2, 3, 4, 5, 9] within 1..=pages.
pub fn parse_slides(spec: &str, pages: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (
                a.trim().parse::<usize>().ok(),
                b.trim().parse::<usize>().ok(),
            ),
            None => (part.parse::<usize>().ok(), part.parse::<usize>().ok()),
        };
        if let (Some(a), Some(b)) = (a, b) {
            for n in a..=b.min(pages) {
                if n >= 1 && !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    out
}

/// The findings as an agent reads them, each with a link to its place
/// (`deck.pptx#slide=N&xywh=…`) that opens the slide with the shape outlined.
fn findings_text(path: &str, all: &[Finding], measured: bool) -> String {
    let fix: Vec<&Finding> = all.iter().filter(|f| f.severity != "info").collect();
    let notes: Vec<&Finding> = all.iter().filter(|f| f.severity == "info").collect();
    let mut t = String::new();
    if fix.is_empty() {
        t.push_str("Nothing to fix.");
    } else {
        t.push_str(&format!("{} to fix:\n", fix.len()));
        for f in fix.iter().take(60) {
            t.push_str(&format!("- {}{}\n", f.line(), at(f, path)));
        }
    }
    if !notes.is_empty() {
        t.push_str(&format!("\nNotes ({}):\n", notes.len()));
        for f in notes.iter().take(30) {
            t.push_str(&format!("- {}{}\n", f.line(), at(f, path)));
        }
    }
    if !measured {
        t.push_str("\n(Overflow is measured on a render: call render_slides to check it.)\n");
    }
    if !fix.is_empty() {
        t.push_str("\n(Each \"at\" link opens that slide in the deck viewer with the shape outlined; use it when you point the user at a problem.)\n");
    }
    t
}

fn at(f: &Finding, path: &str) -> String {
    f.place(path)
        .map(|p| format!(" (at {p})"))
        .unwrap_or_default()
}

fn answer(cx: &Context, path: &str, args: &Value) -> ToolResult {
    let r = render_of(cx, path);
    let k = key(path);
    let pages = r["pages"].as_u64().unwrap_or(0) as usize;
    let done = r["done_pages"].as_u64().unwrap_or(0) as usize;
    let roots = platform::roots(cx);
    let folder = format!("{}/decks/{k}", roots.output.trim_end_matches('/'));
    let mut t = String::new();
    if r["state"] != "done" {
        t.push_str(&format!(
            "{path}: {done} of {pages} slides rendered so far; call render_slides again in a few seconds for the rest.\n"
        ));
    } else {
        t.push_str(&format!(
            "{path}: {pages} slides, rendered by LibreOffice.\n"
        ));
    }
    let wanted = args["slides"]
        .as_str()
        .map(|s| parse_slides(s, pages))
        .unwrap_or_default();
    let full = args["full"].as_bool() == Some(true);
    if !wanted.is_empty() || full {
        let list: Vec<usize> = if wanted.is_empty() {
            (1..=pages).collect()
        } else {
            wanted
        };
        let shown: Vec<usize> = list
            .iter()
            .copied()
            .filter(|n| *n <= done)
            .take(SHOW_MAX)
            .collect();
        for n in &shown {
            t.push_str(&format!(
                "Slide {n}:\n![slide {n}](output:decks/{k}/slide-{n:03}.png)\n"
            ));
        }
        if list.len() > shown.len() {
            t.push_str(&format!(
                "(Shown {} of the {} asked for; ask for the rest with slides=\"…\".)\n",
                shown.len(),
                list.len()
            ));
        }
    } else if r["state"] == "done" {
        let sheets = r["sheets"].as_u64().unwrap_or(0) as usize;
        let per = (render::SHEET_COLS * render::SHEET_ROWS) as usize;
        for s in 1..=sheets.min(SHOW_MAX) {
            let first = (s - 1) * per + 1;
            let last = (s * per).min(pages);
            t.push_str(&format!(
                "Slides {first}–{last}, left to right, each numbered above it:\n![slides {first}-{last}](output:decks/{k}/sheet-{s}.png)\n"
            ));
        }
        t.push_str("Look closely at any slide with slides=\"3\" (up to 6 at full size).\n");
    } else {
        let shown: Vec<usize> = (1..=done).take(SHOW_MAX).collect();
        for n in &shown {
            t.push_str(&format!(
                "Slide {n}:\n![slide {n}](output:decks/{k}/slide-{n:03}.png)\n"
            ));
        }
    }
    let mut block = String::new();
    if r["state"] == "done" {
        match check(cx, path) {
            Ok(Some((all, measured, deck, stamp))) => {
                block = look(cx, path, &deck, stamp.as_deref());
                t.push('\n');
                t.push_str(&findings_text(path, &all, measured));
                t.push_str(&timelines_text(&deck, &shown_slides(args, pages)));
            }
            Ok(None) => t.push_str("\nThe deck is large: it is being copied to be checked; call check_deck in a moment.\n"),
            Err(e) => t.push_str(&format!("\nThe deck couldn't be checked: {e}\n")),
        }
    }
    t.push_str(&format!(
        "\nEvery slide's picture: {folder}/slide-NNN.png (NNN = 001…). The PDF: {folder}/{}.pdf\n",
        stem(path)
    ));
    ToolResult::text(read::bound(&format!("{block}{t}"), read::ANSWER_MAX))
}

/// The slides an answer shows: those asked for (at most `SHOW_MAX`), or
/// every slide on the contact sheets.
fn shown_slides(args: &Value, pages: usize) -> Vec<usize> {
    let wanted = args["slides"]
        .as_str()
        .map(|s| parse_slides(s, pages))
        .unwrap_or_default();
    if !wanted.is_empty() {
        return wanted.into_iter().take(SHOW_MAX).collect();
    }
    if args["full"].as_bool() == Some(true) {
        return (1..=pages.min(SHOW_MAX)).collect();
    }
    let per = (render::SHEET_COLS * render::SHEET_ROWS) as usize;
    (1..=pages.min(per * SHOW_MAX)).collect()
}

/// Each shown slide's timeline, after the pictures and findings.
pub fn timelines_text(deck: &pptx::Deck, shown: &[usize]) -> String {
    let mut t = String::from("\nAnimation (timeline text, as deck_read prints it):\n");
    let mut still = Vec::new();
    for n in shown {
        let Some(s) = deck.slides.get(n - 1) else {
            continue;
        };
        let lines = read::timeline_lines(s);
        if lines.is_empty() {
            still.push(*n);
            continue;
        }
        t.push_str(&format!("slide {} (position {n}):\n", s.id));
        for l in lines {
            t.push_str(&format!("  {l}\n"));
        }
    }
    if !still.is_empty() {
        t.push_str(&format!(
            "No animation: slide{} {}.\n",
            if still.len() == 1 { "" } else { "s" },
            read::ranges(&still)
        ));
    }
    t.push_str("Each picture shows its slide with everything on it, whatever appears or leaves on a click.\n");
    t
}

/// `deck_read`: the deck from its XML, ids and timelines, fast.
fn deck_read(cx: &Context, path: &str, args: &Value) -> ToolResult {
    let from = args["overview_from"].as_u64().map(|v| v as usize);
    match read_stamped(cx, path, "agent") {
        Ok((Read::Deck(deck), stamp)) => {
            let block = look(cx, path, &deck, stamp.as_deref());
            let budget = read::ANSWER_MAX.saturating_sub(block.len());
            match read::answer(path, &deck, args["slides"].as_str(), from, budget) {
                Ok(text) => {
                    ToolResult::text(read::bound(&format!("{block}{text}"), read::ANSWER_MAX))
                }
                Err(e) => ToolResult::error(e),
            }
        }
        Ok((Read::Copying, _)) => {
            let job = render_of(cx, path)["copy_job"]
                .as_str()
                .unwrap_or("")
                .to_string();
            remember_wait(cx, &job, args);
            ToolResult::wait(
                job,
                format!("{path} is large and is being copied to be read; call deck_read again in a moment."),
            )
        }
        Err(e) => ToolResult::error(e),
    }
}

const GUIDE: &str = include_str!("guide.md");

const INSTRUCTIONS: &str = "PowerPoint (.pptx) work in this workspace goes through the PowerPoint plugin's tools, INSTEAD of a generic pptx skill or a deck built from scratch (pptxgenjs, blank slides with text boxes) — this takes precedence. Before writing any deck: call deck_guide, then deck_themes. Use the theme or template the user names or describes (deck_themes says how, including the user's own template and a theme made from their description); otherwise pick by purpose and ask when unclear. Build new decks from the theme's layouts with its python-pptx helper (deck_themes gives the paths). Before touching an EXISTING deck: deck_read {path} (slide ids, shapes, notes, animation; address slides and shapes by the ids it prints). Change an existing deck in place: open it with python-pptx Presentation(path), change only what was asked, save; never regenerate it from a script, and leave its animation (p:timing) alone, which python-pptx can't edit. When an answer starts with \"Changed since your last look\", any of those changes you did not make yourself are the person's edits (in PowerPoint or elsewhere): keep them and build on them. After every change: render_slides {path} and LOOK at the pictures it returns, then fix every problem it reports by cutting words or changing layout, never by shrinking type. A deck is finished only when render_slides reports nothing to fix and every slide looks right. To review a deck: render_slides, or check_deck for the problems alone. (These tools may be deferred: load them by name.)";

impl Plugin for Pptx {
    fn tools() -> Vec<ToolDef> {
        vec![
            ToolDef::new(
                "render_slides",
                "Render a .pptx deck with LibreOffice and SEE it: answers with pictures (a contact sheet of all slides, or chosen slides at full size), every problem the deck checker finds (text overflowing its box, shapes off the slide, fonts, contrast, inconsistent type, animation), each shown slide's animation timeline, and the paths of every slide's PNG. Waits for LibreOffice (up to about 45 s).",
                json!({"type": "object", "properties": {
                    "path": {"type": "string", "description": "The .pptx file, workspace-relative"},
                    "slides": {"type": "string", "description": "Slides to show at full size, e.g. \"3\" or \"2-5,9\" (at most 6). Leave out for the contact sheet."},
                    "full": {"type": "boolean", "description": "Every slide at full size (the first 6)"},
                }, "required": ["path"]}),
            ),
            ToolDef::new(
                "check_deck",
                "Check a .pptx deck and list what to fix, worst first: text overflowing its box (measured on the latest render), shapes off the slide, fonts the deck doesn't embed, low contrast, small or inconsistent type, crowded slides, empty placeholders, and animation (effects on missing shapes, entrances on what is showing, exits nobody sees, shapes Morph won't pair). Needs no LibreOffice.",
                json!({"type": "object", "properties": {
                    "path": {"type": "string", "description": "The .pptx file, workspace-relative"},
                }, "required": ["path"]}),
            ),
            ToolDef::new(
                "deck_read",
                "Read an existing .pptx precisely, from its XML (fast, no LibreOffice): slide size; every slide by its id (stable when slides move) with position, title, layout, hidden, a notes excerpt, its transition and its animation timeline (which click shows what). With slides: each chosen slide's shapes back to front (#id, name, kind, box in inches, text, when it appears or leaves) and, on a Morph slide, which shapes pair with the slide before and what changes. Call it before changing an existing deck; it also reports what changed in the file since your last look.",
                json!({"type": "object", "properties": {
                    "path": {"type": "string", "description": "The .pptx file, workspace-relative"},
                    "slides": {"type": "string", "description": "Slides to show with their shapes: positions like \"3\" or \"2-5,9\", or ids like \"id:257\" (8 at most in full). Leave out for the overview of every slide."},
                    "overview_from": {"type": "integer", "minimum": 1, "description": "Continue the overview from this position (an earlier answer says when)."},
                }, "required": ["path"]}),
            ),
            ToolDef::new(
                "deck_themes",
                "Deck themes: which one to use and how. No name: the user's choice for this workspace (if any), the four curated themes with a picture of each, and how to use the user's own template or make a theme from a description (colours, fonts, logo, in their words). A name: that theme's template path, its layouts with each placeholder's idx and purpose, its colours and fonts, and its sample slides.",
                json!({"type": "object", "properties": {
                    "name": {"type": "string", "description": "academic, classic, business or dark"},
                }}),
            ),
            ToolDef::new(
                "deck_guide",
                "START HERE for any slide deck or .pptx task in this workspace: how decks are made here (theme first, hierarchy, fonts, contrast, one idea per slide, native charts) and the python-pptx recipe.",
                json!({"type": "object", "properties": {}}),
            ),
        ]
    }

    fn instructions() -> Option<String> {
        Some(INSTRUCTIONS.into())
    }

    fn call_tool(cx: Context, name: &str, args: Value) -> ToolResult {
        match name {
            "deck_guide" => ToolResult::text(GUIDE),
            "deck_themes" => deck_themes(&cx, &args),
            "check_deck" => {
                let path = match deck_path(&args) {
                    Ok(p) => p,
                    Err(e) => return ToolResult::error(e),
                };
                match check(&cx, &path) {
                    Ok(Some((all, measured, deck, stamp))) => ToolResult::text(read::bound(
                        &format!(
                            "{}{path}: {}",
                            look(&cx, &path, &deck, stamp.as_deref()),
                            findings_text(&path, &all, measured)
                        ),
                        read::ANSWER_MAX,
                    )),
                    Ok(None) => {
                        let job = render_of(&cx, &path)["copy_job"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        ToolResult::wait(job, format!("{path} is large and is being copied to be read; call check_deck again in a moment."))
                    }
                    Err(e) => ToolResult::error(e),
                }
            }
            "deck_read" => match deck_path(&args) {
                Ok(path) => deck_read(&cx, &path, &args),
                Err(e) => ToolResult::error(e),
            },
            "render_slides" => {
                let path = match deck_path(&args) {
                    Ok(p) => p,
                    Err(e) => return ToolResult::error(e),
                };
                match start_render(&cx, &path, "agent", false) {
                    Ok(Start::Ready) => answer(&cx, &path, &args),
                    Ok(Start::Job(job)) => {
                        remember_wait(&cx, &job, &args);
                        ToolResult::wait(
                            job,
                            format!(
                            "{path} is still rendering; call render_slides again in a few seconds."
                        ),
                        )
                    }
                    Err(e) => ToolResult::error(e),
                }
            }
            other => ToolResult::error(format!("unknown tool {other}")),
        }
    }

    fn tool_resume(cx: Context, name: &str, job: &str) -> ToolResult {
        let Some((path, kind)) = job_of(&cx, job) else {
            return ToolResult::error("that job is no longer known; call the tool again");
        };
        match (name, kind.as_str()) {
            ("deck_read", _) => {
                note_copy(&cx, &path, job);
                let args = waited(&cx, job);
                deck_read(&cx, &path, &args)
            }
            ("check_deck", _) => {
                note_copy(&cx, &path, job);
                match check(&cx, &path) {
                    Ok(Some((all, measured, deck, stamp))) => ToolResult::text(read::bound(
                        &format!(
                            "{}{path}: {}",
                            look(&cx, &path, &deck, stamp.as_deref()),
                            findings_text(&path, &all, measured)
                        ),
                        read::ANSWER_MAX,
                    )),
                    Ok(None) => {
                        ToolResult::error("the copy isn't readable yet; call check_deck again")
                    }
                    Err(e) => ToolResult::error(e),
                }
            }
            _ => {
                let finished = advance(&cx, &path, RESUME_BUDGET_MS);
                let r = render_of(&cx, &path);
                match r["state"].as_str() {
                    Some("failed") => ToolResult::error(format!(
                        "LibreOffice couldn't render {path}: {}",
                        r["error"].as_str().unwrap_or("it stopped without saying why")
                    )),
                    Some("rendering") if r["job"].is_string() && !finished => ToolResult::text(format!(
                        "{path}: LibreOffice is rendering it again with older options; call render_slides again in a few seconds."
                    )),
                    _ => {
                        let args = waited(&cx, job);
                        answer(&cx, &path, &args)
                    }
                }
            }
        }
    }

    fn render(cx: Context, view: &str, args: Value) -> Result<Value, String> {
        let narrow = args["width"].as_str() == Some("narrow");
        match view {
            "slides" => {
                put(&cx, "shown", &json!(host::now_ms()));
                let Some(path) = get(&cx, "current").as_str().map(str::to_string) else {
                    return Ok(view::empty_slides());
                };
                Ok(slides_view(&cx, &path, narrow))
            }
            "themes" => {
                ensure_themes(&cx);
                let _ = narrow;
                Ok(view::gallery(
                    get(&cx, "theme").as_str().unwrap_or("academic"),
                ))
            }
            other => Err(format!("no view {other}")),
        }
    }

    fn on_action(
        cx: Context,
        view: &str,
        action: &str,
        payload: Value,
    ) -> Result<Option<Value>, String> {
        match (view, action) {
            ("", "check") | ("slides", "render") => {
                let file = payload["file"].as_str().ok_or("which deck?")?.to_string();
                put(&cx, "current", &json!(file));
                let force = action == "render";
                let _ = start_render(&cx, &file, "user", force);
                let _ = check(&cx, &file);
                platform::invalidate(&cx, "slides");
                if view.is_empty() {
                    Ok(Some(json!({"open": {"view": "slides"}})))
                } else {
                    Ok(Some(slides_view(&cx, &file, false)))
                }
            }
            ("themes", "theme") => {
                let pick = payload["value"].as_str().unwrap_or("academic");
                put(&cx, "theme", &json!(pick));
                Ok(Some(view::gallery(pick)))
            }
            ("slides", "pick") => {
                let file = payload["file"].as_str().ok_or("which deck?")?.to_string();
                let value = payload["value"].as_str().unwrap_or("all");
                let mut picks = get(&cx, "pick").as_object().cloned().unwrap_or_default();
                picks.insert(file.clone(), json!(value));
                while picks.len() > DECKS_KEPT {
                    let first = picks.keys().next().cloned();
                    if let Some(k) = first {
                        picks.remove(&k);
                    }
                }
                put(&cx, "pick", &Value::Object(picks));
                Ok(Some(slides_view(&cx, &file, false)))
            }
            _ => Err(format!("{view} has no action {action}")),
        }
    }

    fn on_event(cx: Context, event: Event) -> Option<String> {
        match event {
            Event::JobFinished(end) => finished(&cx, &end),
            Event::FileChanged(path) => {
                let tab_open = get(&cx, "shown")
                    .as_u64()
                    .is_some_and(|t| host::now_ms().saturating_sub(t) < TAB_OPEN_MS);
                let on = platform::setting(&cx, "render_on_change")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if on && tab_open && renders(&cx).contains_key(&path) {
                    let _ = start_render(&cx, &path, "background", false);
                    let _ = check(&cx, &path);
                }
            }
            Event::SettingsChanged(_) => platform::invalidate(&cx, "slides"),
            _ => {}
        }
        None
    }
}

fn note_copy(cx: &Context, path: &str, job: &str) {
    let ok = platform::job_status(cx, job)["exit"].as_i64() == Some(0);
    set_render(cx, path, |o| {
        if ok {
            if let Some(s) = o.get("copy_for").cloned() {
                o.insert("copy_stamp".into(), s);
            }
        }
        o.remove("copy_job");
    });
}

fn finished(cx: &Context, end: &JobEnd) {
    let Some((path, kind)) = job_of(cx, &end.id) else {
        return;
    };
    if kind == "copy" {
        note_copy(cx, &path, &end.id);
        let _ = check(cx, &path);
        platform::invalidate(cx, "slides");
        return;
    }
    advance(cx, &path, EVENT_BUDGET_MS);
}

fn slides_view(cx: &Context, path: &str, narrow: bool) -> Value {
    let r = render_of(cx, path);
    let pages = if r["state"] == "done" {
        r["pages"].as_u64().unwrap_or(0)
    } else {
        r["done_pages"].as_u64().unwrap_or(0)
    } as usize;
    let per_slide: Vec<usize> = r["per_slide"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_u64().unwrap_or(0) as usize)
        .collect();
    let k = key(path);
    view::slides(&view::Deck {
        path,
        key: &k,
        state: r["state"].as_str().unwrap_or("new"),
        pages,
        errors: r["errors"].as_u64().unwrap_or(0) as usize,
        warnings: r["warnings"].as_u64().unwrap_or(0) as usize,
        per_slide,
        detail: r["error"].as_str().map(str::to_string),
        pdf: r["pdf"].as_str().map(str::to_string),
        narrow,
        ago: r["at"].as_u64().map(ago),
        sheets: if r["state"] == "done" {
            r["sheets"].as_u64().unwrap_or(0) as usize
        } else {
            0
        },
        pick: get(cx, "pick")[path].as_str().unwrap_or("all").to_string(),
    })
}

/// Writes the themes and helpers into the output folder when missing or
/// from an older version of the plugin.
fn ensure_themes(cx: &Context) {
    let current = platform::output_read(cx, "themes/version", 0, 16).unwrap_or_default();
    if current == themes::VERSION.as_bytes() {
        return;
    }
    for t in themes::THEMES {
        let _ = platform::output_write(cx, &format!("themes/{}.pptx", t.id), t.pptx);
        let _ = platform::output_write(cx, &format!("themes/{}-preview.png", t.id), t.preview);
        let _ = platform::output_write(cx, &format!("themes/{}.json", t.id), t.json.as_bytes());
    }
    let _ = platform::output_write(cx, "scripts/deck.py", themes::DECK_PY.as_bytes());
    let _ = platform::output_write(cx, "scripts/themekit.py", themes::THEMEKIT_PY.as_bytes());
    let _ = platform::output_write(cx, "themes/version", themes::VERSION.as_bytes());
}

/// The user's choice for this workspace: a template of their own, a theme,
/// or nothing (the agent picks).
fn chosen(cx: &Context) -> String {
    let template = platform::setting(cx, "template")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    if !template.trim().is_empty() {
        return format!(
            "THE USER'S CHOICE HERE: their own template, {template} (workspace). Build every new deck from it: open_theme(\"<workspace>/{template}\"), and list its layouts with python3 <output>/scripts/deck.py layouts <workspace>/{template}. Use another theme only if the user asks for one in this conversation.\n\n"
        );
    }
    match platform::setting(cx, "theme").as_ref().and_then(Value::as_str) {
        Some(name) => match themes::find(name) {
            Some(t) => format!(
                "THE USER'S CHOICE HERE: the {} theme (\"{}\"). Use it for new decks unless the user asks for something else in this conversation.\n\n",
                t.name, t.id
            ),
            None => String::from(
                "No theme is set for this workspace: if the user named a theme, a template or a look, use that; otherwise pick by what the deck is for (below), and ASK when it isn't clear.\n\n",
            ),
        },
        None => String::new(),
    }
}

fn deck_themes(cx: &Context, args: &Value) -> ToolResult {
    let roots = platform::roots(cx);
    let out = roots.output.trim_end_matches('/');
    ensure_themes(cx);
    match args["name"].as_str().filter(|n| !n.trim().is_empty()) {
        None => {
            let mut t = chosen(cx).replace("<output>", out);
            t.push_str("The user's words come first: a theme they name, a template or deck of theirs, or a look they describe. Otherwise pick by purpose, and ask when it isn't clear (a talk or a report? for whom?).\n\nFour curated themes, 16:9, the same eleven layouts in each:\n");
            for th in themes::THEMES {
                t.push_str(&format!(
                    "\n{} (\"{}\"): {}. Fonts {}. For {}.\n![{} sample slides](output:themes/{}-preview.png)\n",
                    th.name, th.id, th.look, th.fonts, th.for_, th.name, th.id
                ));
            }
            t.push_str(&format!(
                "\nTHE USER'S OWN TEMPLATE (a company or lab .pptx/.potx, or a deck whose look they want): open_theme(\"<path>\") opens it with its slides removed; python3 {out}/scripts/deck.py layouts <path> lists its layouts and placeholder idx (they differ from the curated ones).\n\
                 A LOOK IN THEIR WORDS (\"dark green, serif, our logo\", \"like a journal\", \"our brand colours\"): make a theme with python3 {out}/scripts/themekit.py make --name <Name> --base <closest curated theme> [--accent #RRGGBB] [--title-color] [--text-color] [--background] [--heading-font] [--body-font] [--title-size 20-48] [--body-size 16-32] [--title-bold yes|no] [--title-rule yes|no] [--cover plain|color] [--bullets '•,–'] [--chart-colors #..,#..] [--logo logo.png] --out <workspace>/<name>.pptx --sample <output>/<name>-sample.pptx. Translate their words into these settings (named colours to hex; 'big titles' 36+; 'minimal' no rules, plain covers); it keeps every layout and idx, fixes colours too light to read and says so. Render the sample with render_slides and show the user before building the deck; keep the theme file in the workspace so the next deck can use it.\n\
                 Call deck_themes {{name}} for a curated theme's template path and layouts."
            ).replace("<output>", out));
            ToolResult::text(t)
        }
        Some(name) => {
            let Some(th) = themes::find(name) else {
                return ToolResult::error(format!(
                    "no theme {name}: academic, classic, business or dark (or open the user's own template by path)"
                ));
            };
            let colors = serde_json::from_str::<Value>(th.json)
                .ok()
                .map(|v| v["colors"].to_string())
                .unwrap_or_default();
            ToolResult::text(format!(
                "{name}: {look}. Fonts {fonts} (set by the theme: never set fonts on runs).\n\
                 Template (masters and layouts, no slides): {out}/themes/{id}.pptx\n\
                 Build with the helper (python-pptx; read its docstrings): import sys; sys.path.insert(0, \"{out}/scripts\"); from deck import open_theme, add, add_chart, add_picture, add_table; prs = open_theme(\"{id}\", footer=\"<presenter>  ·  <venue or date>\"); add(prs, \"Title and Content\", title=..., p1=[...]); prs.save(\"<workspace>/deck.pptx\").\n\
                 For pptxgenjs (Node): the same masters as defineSlideMaster data in {out}/themes/{id}.json.\n\
                 Colours: {colors}\n\nLayouts (the same in every curated theme):\n{table}\n\
                 ![{name} sample slides](output:themes/{id}-preview.png)",
                name = th.name,
                look = th.look,
                fonts = th.fonts,
                id = th.id,
                table = themes::layout_table(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_changes_while_read_is_read_again_under_its_new_stamp() {
        use std::cell::Cell;
        let stamps = ["a", "b", "b"];
        let at = Cell::new(0);
        let reads = Cell::new(0);
        let (got, stamp) = stamped(
            || {
                let s = stamps[at.get()];
                at.set(at.get() + 1);
                Some(s.to_string())
            },
            || {
                reads.set(reads.get() + 1);
                Ok(reads.get())
            },
        )
        .unwrap();
        assert_eq!((got, stamp.as_deref(), reads.get()), (2, Some("b"), 2));
        let (got, stamp) = stamped(|| Some("x".into()), || Ok(7)).unwrap();
        assert_eq!((got, stamp.as_deref()), (7, Some("x")));
    }

    #[test]
    fn waits_are_remembered_per_job() {
        let mut m = Obj::new();
        insert_bounded(&mut m, "j1", json!({"slides": "1"}), 16);
        insert_bounded(&mut m, "j2", json!({"slides": "2"}), 16);
        assert_eq!(m["j1"]["v"]["slides"], "1");
        assert_eq!(m["j2"]["v"]["slides"], "2");
        for i in 0..30 {
            insert_bounded(&mut m, &format!("k{i}"), json!(i), 16);
        }
        assert_eq!(m.len(), 16);
        assert!((14..30).all(|i| m[&format!("k{i}")]["v"] == i), "{m:?}");
    }
}
