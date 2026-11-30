//! The plugin itself: the agent tools, the Check file action, the Slides
//! and Themes tabs, and the render pipeline — LibreOffice turns a deck into
//! a PDF as a job; the component rasterizes it page by page (`render`),
//! measures its text lines, checks the deck (`checks`) and publishes the
//! problems as `diagnostics/1` (key = the deck's folder key, line = slide).
//!
//! State (the host's, per workspace, 64 KiB, memory-only): `renders` (per
//! deck: its stamp, state, job, pages done), `jobs` (job → deck), `current`
//! (the deck the Slides tab shows), `shown` (when the tab last drew); kept
//! across restarts: `looks` (per session and deck: the snapshot an agent's
//! answer was last made from, its stamp, the file's sha256 and when) and
//! `queues` (the decks with `deck_edit` changes waiting for PowerPoint to
//! close them, or results waiting for a session; `edit_tool`), and `applied`
//! (the files of operations applied to each deck, 16 at most; `opsfile`).
//! Files: the output folder's `decks/<key>/` (the PDF, `slide-NNN.png`,
//! `sheet-N.png`, `m-NNN.json` per page, `deck.pptx` for a large deck),
//! `snapshots/<key>/<ms>.json` (the newest 8 per deck), `themes/` (each
//! template and its preview, written on demand) and `edits/<key>/`
//! (`queue.json`, `base-<n>.json`, `undo.json` and `undo-<ms>/`: `deck_edit`).

use chimaera_plugin_api::serde_json::{self, json, Map, Value};
use chimaera_plugin_api::{
    host, platform, Context, Event, JobEnd, Level, Plugin, ToolDef, ToolResult,
};

use crate::checks::{self, Finding, Measured, Page, TextLine};
use crate::edit_tool::Host;
use crate::snapshot::Taken;
use crate::{builds, edit, edit_tool, frames, pass, pptx, read, render, themes, timing, view, zip};

pub struct Pptx;

type Obj = Map<String, Value>;

const DECKS_KEPT: usize = 12;
/// A deck's PDF larger than this is not drawn as it is (it is exported
/// again with smaller pictures, `LEAN_FILTER`): the component's 64 MiB
/// hold its data and stack (5 MiB), the whole PDF (the rasterizer reads it
/// whole), a page being drawn at 1600 px (14 to 16 MiB with its pictures)
/// and room for the allocator.
pub(crate) const PDF_MAX: u64 = 32 << 20;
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
/// A deck whose PDF came out over `PDF_MAX` is exported again with its
/// pictures at 100 dpi (a 1600 px picture of a wide slide is 120): about
/// a third of the size for a deck of photographs.
const LEAN_FILTER: &str = r#"pdf:impress_pdf_Export:{"ExportHiddenSlides":{"type":"boolean","value":"true"},"ReduceImageResolution":{"type":"boolean","value":"true"},"MaxImageResolution":{"type":"long","value":"100"},"Quality":{"type":"long","value":"75"}}"#;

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
pub(crate) fn deck_path(args: &Value) -> Result<String, String> {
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

// A deck is read by range from the workspace file, a slide at a time
// (`pass`): no copy of it, no job, whatever its size.

/// Jobs remembered at once. Several agents work in one workspace and each
/// render starts a job (0.3.0 also copied a large deck before each read of
/// it: a run of five agents started 205 jobs in an hour, 110 of them
/// copies). An entry is about 80 bytes.
const JOBS_MAX: usize = 128;
/// Calls waiting for a job, and the bytes their arguments may take in the
/// plugin's state (64 KiB for everything it keeps).
const WAITS_MAX: usize = 48;
const WAITS_BYTES: usize = 24 << 10;
/// The bytes the remembered jobs may take (a deck's path has no fixed length).
const JOBS_BYTES: usize = 12 << 10;
/// No job runs this long (a render's wall time is 2 minutes by default).
const JOB_LIVE_MS: u64 = 30 * 60_000;
/// The host resumes a waiting call within 45 s or not at all: a call
/// remembered longer ago than this is not waiting any more.
const WAIT_LIVE_MS: u64 = 60_000;

/// The jobs with one more: `job` is for `path`, of `kind`. The oldest goes
/// when there are too many, never the one with the smallest id: the host's
/// ids are random, and a new job dropped at once cannot be resumed. Jobs
/// started longer ago than any job runs are forgotten.
fn jobs_with(jobs: &mut Obj, job: &str, path: &str, kind: &str, now: u64) {
    jobs.retain(|_, e| now.saturating_sub(e["v"]["t"].as_u64().unwrap_or(now)) <= JOB_LIVE_MS);
    insert_bounded(
        jobs,
        job,
        json!({"deck": path, "kind": kind, "t": now}),
        JOBS_MAX,
    );
    trim_bytes(jobs, job, JOBS_BYTES);
}

pub(crate) fn remember_job(cx: &Context, job: &str, path: &str, kind: &str) {
    let mut jobs = get(cx, "jobs").as_object().cloned().unwrap_or_default();
    jobs_with(&mut jobs, job, path, kind, host::now_ms());
    put(cx, "jobs", &Value::Object(jobs));
}

/// A remembered job's deck and kind. An entry kept by 0.3.0 (the deck and
/// kind without the order around them) is read too: a render that was under
/// way across an update is still ended, not left "rendering" for good.
fn job_in(jobs: &Value, job: &str) -> Option<(String, String)> {
    let e = &jobs[job];
    let j = if e["v"].is_object() { &e["v"] } else { e };
    Some((
        j["deck"].as_str()?.to_string(),
        j["kind"].as_str()?.to_string(),
    ))
}

fn job_of(cx: &Context, job: &str) -> Option<(String, String)> {
    job_in(&get(cx, "jobs"), job)
}

// ---- what changed since the last look ----

/// This agent session's look at the deck under `stamp`, with what the
/// deck's pass took (`pass::look`): the change block, if any.
fn look(
    cx: &Context,
    path: &str,
    taken: Option<Taken>,
    stamp: Option<&str>,
    dir: &[(String, u64, u32)],
) -> pass::Look {
    pass::look(&edit_host(cx), path, taken, stamp, dir)
}

/// The deck checked (`check`) and this session's look at it, the pass
/// taken again when the file was saved between it and its sha256.
fn checked_look(
    cx: &Context,
    path: &str,
    lines: std::collections::BTreeSet<usize>,
) -> Result<(Checked, pass::Look), String> {
    let mut tries = 0;
    loop {
        tries += 1;
        let mut c = check(cx, path, true, lines.clone())?;
        let lk = look(cx, path, c.2.taken.take(), c.3.as_deref(), &c.2.dir);
        if !lk.moved || tries >= pass::LOOK_TRIES {
            return Ok((c, lk));
        }
    }
}

fn edit_host(cx: &Context) -> edit_tool::CxHost<'_> {
    edit_tool::CxHost { cx }
}

/// A deck tool's final answer, led by what a replay of this session's
/// queued edits left for it (taken once).
fn with_results(cx: &Context, path: &str, result: ToolResult) -> ToolResult {
    if result.wait.is_some() {
        return result;
    }
    let head = edit_tool::take_results(&edit_host(cx), path);
    if head.is_empty() {
        return result;
    }
    ToolResult {
        text: read::bound_end(&format!("{head}{}", result.text), read::ANSWER_MAX),
        ..result
    }
}

/// `deck_edit`'s answer as the host takes it; a wait (a picture's fallback
/// being made) resumes the same call.
fn edit_answer(cx: &Context, args: &Value, answer: edit_tool::Answer) -> ToolResult {
    match answer {
        edit_tool::Answer::Text(t) => ToolResult::text(t),
        edit_tool::Answer::Error(t) => ToolResult::error(t),
        edit_tool::Answer::Wait { job, text, keep } => {
            let path = edit_tool::tool_path(args).unwrap_or_default();
            remember_job(cx, &job, &path, "edit");
            let mut args = args.clone();
            for (k, v) in keep.as_object().into_iter().flatten() {
                if k.starts_with('_') {
                    args[k] = v.clone();
                }
            }
            remember_wait(cx, &job, &args);
            ToolResult::wait(job, text)
        }
    }
}

/// Distinct calls of one session remembered for one job.
const WAIT_CALLS_MAX: usize = 4;

/// A waiting call's place in the waits: its job and its session. Several
/// agents wait for the same job (one render of a deck serves them all), each
/// with arguments of its own: a call is resumed with what IT asked for.
fn wait_key(session: Option<&str>, job: &str) -> String {
    format!("{job}\u{1f}{}", session.unwrap_or(""))
}

/// A call's arguments without what a waiting call carries beside them: the
/// change block (`builds::carry`) and what its files of operations held
/// (`_ops`) differ from call to call, the call does not.
fn bare(args: &Value) -> Value {
    let mut v = args.clone();
    if let Some(o) = v.as_object_mut() {
        o.remove("_block");
        o.remove("_ops");
    }
    v
}

fn live(call: &Value, now: u64) -> bool {
    now.saturating_sub(call["t"].as_u64().unwrap_or(0)) <= WAIT_LIVE_MS
}

/// The waits with one more waiting call: what it asked for (`args`), when
/// (`now`), and the file it asked about (`stamp`). The same call sent again
/// (a wait that outlasted the host's patience) is one call, with the change
/// block of the first; calls no longer waiting are forgotten.
fn waits_with(
    waits: &mut Obj,
    session: Option<&str>,
    job: &str,
    args: &Value,
    stamp: Option<&str>,
    owed: bool,
    now: u64,
) {
    waits.retain(|_, e| {
        e["v"]
            .as_array()
            .is_some_and(|l| l.iter().any(|c| live(c, now)))
    });
    let k = wait_key(session, job);
    let mut calls: Vec<Value> = waits
        .get(&k)
        .and_then(|e| e["v"].as_array().cloned())
        .unwrap_or_default();
    calls.retain(|c| live(c, now));
    let mut args = args.clone();
    let mut stamp = stamp.map(str::to_string);
    let mut owed = owed;
    if let Some(old) = calls.iter().position(|c| bare(&c["a"]) == bare(&args)) {
        let earlier = calls.remove(old);
        if let (Some(a), Some(b)) = (earlier["a"]["_block"].as_str(), args["_block"].as_str()) {
            args["_block"] = json!(format!("{a}{b}"));
        }
        // A call told "it is being drawn again; call again" is owed that
        // drawing: it is answered from it also when the file changed once
        // more in between, or agents that keep writing would starve it.
        if earlier["o"] == true {
            stamp = earlier["s"].as_str().map(str::to_string);
            owed = true;
        }
    }
    calls.push(json!({"a": args, "t": now, "s": stamp, "o": owed}));
    let over = calls.len().saturating_sub(WAIT_CALLS_MAX);
    calls.drain(..over);
    insert_bounded(waits, &k, Value::Array(calls), WAITS_MAX);
    trim_bytes(waits, &k, WAITS_BYTES);
}

/// What a waiting tool call asked for, by its job and session.
fn remember_wait(cx: &Context, job: &str, args: &Value) {
    // The file the call asked about: its answer is of that file or a newer one.
    let asked = deck_path(args).ok().and_then(|p| stamp(cx, &p).ok());
    remember_wait_at(cx, job, args, asked.as_deref(), false);
}

fn remember_wait_at(cx: &Context, job: &str, args: &Value, stamp: Option<&str>, owed: bool) {
    let mut waits = get(cx, "waits").as_object().cloned().unwrap_or_default();
    waits_with(
        &mut waits,
        cx.session.as_deref(),
        job,
        args,
        stamp,
        owed,
        host::now_ms(),
    );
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

/// The oldest entries dropped until the map takes at most `max` bytes as
/// JSON; `keep` (the newest) stays whatever its size.
fn trim_bytes(map: &mut Obj, keep: &str, max: usize) {
    let size = |m: &Obj| -> usize {
        m.iter()
            .map(|(k, v)| k.len() + v.to_string().len() + 4)
            .sum()
    };
    while size(map) > max {
        let oldest = map
            .iter()
            .filter(|(k, _)| k.as_str() != keep)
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

/// A key set in a map of at most `max` entries where no order is kept (a
/// person's choice per deck): another entry goes, never the one just set.
fn set_bounded(map: &mut Obj, key: &str, value: Value, max: usize) {
    map.insert(key.to_string(), value);
    while map.len() > max {
        let other = map.keys().find(|k| k.as_str() != key).cloned();
        match other {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
}

/// What the calls of one session that wait for one job asked for.
#[derive(Debug, PartialEq)]
enum Waited {
    /// Nothing was kept (or the call stopped waiting long ago).
    None,
    /// One call: its arguments, and the file's stamp when it asked.
    One(Value, Option<String>),
    /// Several calls that asked for different things. The host resumes each
    /// without saying which it is.
    Several(Vec<Value>),
}

fn waited_in(waits: &Value, session: Option<&str>, job: &str, now: u64) -> Waited {
    let calls: Vec<&Value> = waits[wait_key(session, job)]["v"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| live(c, now))
        .collect();
    match calls.as_slice() {
        // 0.3.0 kept one call per job, `{"seq", "v": args}`, with no stamp:
        // a call that waited on its job (a copy of a large deck) resumes.
        [] if waits[job]["v"].is_object() => Waited::One(waits[job]["v"].clone(), None),
        [] => Waited::None,
        [one] => Waited::One(one["a"].clone(), one["s"].as_str().map(str::to_string)),
        many => Waited::Several(many.iter().map(|c| c["a"].clone()).collect()),
    }
}

fn waited(cx: &Context, job: &str) -> Waited {
    waited_in(
        &get(cx, "waits"),
        cx.session.as_deref(),
        job,
        host::now_ms(),
    )
}

/// One call that shows what each of several `render_slides` calls asked
/// for: their slides together, or the whole deck when one of them asked for
/// that. None when one of them asked for builds (those answers do not add up).
fn render_all(calls: &[Value]) -> Option<Value> {
    if calls.iter().any(|c| {
        builds::arg_text(&c["builds"]).is_some() || builds::arg_text(&c["clicks"]).is_some()
    }) {
        return None;
    }
    let mut all = bare(calls.last()?);
    let o = all.as_object_mut()?;
    let mut specs: Vec<String> = Vec::new();
    for c in calls {
        match c["slides"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(s) if !specs.iter().any(|x| x == s) => specs.push(s.to_string()),
            Some(_) => {}
            None => {
                o.remove("slides");
                return Some(all);
            }
        }
    }
    o.insert("slides".into(), json!(specs.join(",")));
    Some(all)
}

/// Whether a finished render is of an older file than a call asked about:
/// neither the file as it was when the call was made (`asked`), nor the file
/// as it is now. A call with no stamp kept is held to the file now.
fn older_than_asked(render: &Value, asked: Option<&str>, now: Option<&str>) -> bool {
    let drawn = render["stamp"].as_str();
    match (drawn, now) {
        (Some(d), Some(n)) => d != n && asked.is_none_or(|a| a != d),
        _ => false,
    }
}

const NOT_KEPT: &str =
    "that call could not be resumed (what it asked for was not kept); call the tool again";
const SEVERAL: &str =
    "several calls of this session waited for the same job with different arguments, and which one this is cannot be told: call the tool again with your own arguments (what it waited for is ready now)";
const SHOWN_FOR_ALL: &str =
    "(Several render_slides calls of this session waited for this render: the slides all of them asked for are shown.)\n";

/// Decks a session's last render is remembered for.
const VIEWED_MAX: usize = 16;
/// A longer session-and-path key is not remembered (the state is small).
const VIEWED_KEY_MAX: usize = 512;

/// None for a call with no session: what one such caller rendered says
/// nothing about another.
fn viewed_key(cx: &Context, path: &str) -> Option<String> {
    let k = format!("{}\u{1f}{path}", cx.session.as_deref()?);
    (k.len() <= VIEWED_KEY_MAX).then_some(k)
}

/// The file a render's stamp names: its size and mtime, before `:v<N>`.
fn file_of(render_stamp: &str) -> Option<&str> {
    render_stamp.rsplit_once(":v").map(|(file, _)| file)
}

/// render_slides answered this session with pictures of the file `stamp`
/// (its size and mtime) names.
fn note_viewed(cx: &Context, path: &str, stamp: &str) {
    let Some(k) = viewed_key(cx, path) else {
        return;
    };
    let mut m = get(cx, "viewed").as_object().cloned().unwrap_or_default();
    if m.get(&k).is_some_and(|v| v["v"] == stamp) {
        return;
    }
    insert_bounded(&mut m, &k, json!(stamp), VIEWED_MAX);
    put(cx, "viewed", &Value::Object(m));
}

/// check_deck's last line when this session rendered the deck and the file
/// is another one since: the pictures it looked at are of the older file.
/// A session that never rendered the deck is told nothing (it may only be
/// checking).
fn stale_line(path: &str, viewed: Option<&str>, now: Option<&str>, clicks: bool) -> String {
    match (viewed, now) {
        (Some(v), Some(n)) if v != n => format!(
            "\nThe file changed since you last rendered it: render_slides {{\"path\": {}}}{} and look before you answer.\n",
            json!(path),
            if clicks {
                " (with \"builds\" for a slide that has clicks)"
            } else {
                ""
            }
        ),
        _ => String::new(),
    }
}

/// check_deck's answer: the change block, the findings, and the stale line
/// kept whole at the end.
fn check_answer(
    cx: &Context,
    path: &str,
    all: &[Finding],
    measured: bool,
    passed: &pass::Passed,
    stamp: Option<&str>,
    lk: &pass::Look,
) -> ToolResult {
    let viewed =
        viewed_key(cx, path).and_then(|k| get(cx, "viewed")[k]["v"].as_str().map(str::to_string));
    let stale = stale_line(path, viewed.as_deref(), stamp, passed.clicks);
    let t = format!(
        "{}{path}: {}{stale}",
        lk.block,
        findings_text(path, all, measured)
    );
    ToolResult::text(read::bound_end(
        &pass::after_first_line(&t, &lk.note),
        read::ANSWER_MAX,
    ))
}

/// `check_deck`'s answer.
fn check_deck(cx: &Context, path: &str) -> ToolResult {
    match checked_look(cx, path, Default::default()) {
        Ok(((all, measured, passed, stamp), lk)) => {
            check_answer(cx, path, &all, measured, &passed, stamp.as_deref(), &lk)
        }
        Err(e) => ToolResult::error(e),
    }
}

// ---- rendering ----

enum Start {
    /// This exact file is rendered already.
    Ready,
    Job(String),
    /// LibreOffice has drawn this exact file and its pictures are partly
    /// made: go on from there (a deck that takes more than one call to
    /// draw was drawn by LibreOffice again at each call, from its start).
    Resume,
}

fn start_render(cx: &Context, path: &str, by: &str, force: bool) -> Result<Start, String> {
    drop_old_copy(cx, path);
    let stamp = stamp(cx, path)?;
    let mut r = render_of(cx, path);
    if let Some(job) = r["job"].as_str().map(str::to_string) {
        // Still running: every caller waits for it. Ended without this
        // plugin hearing of it (its job was forgotten, or its end came while
        // an update was under way): taken up now, or the deck would wait for
        // a job that never ends again.
        match platform::job_status(cx, &job)["state"].as_str() {
            Some("queued") | Some("running") => return Ok(Start::Job(job)),
            Some("done") => {
                advance(cx, path, RESUME_BUDGET_MS);
            }
            _ => set_render(cx, path, |o| {
                o.remove("job");
                o.insert("state".into(), json!("failed"));
                o.insert("error".into(), json!("its render job was lost"));
            }),
        }
        r = render_of(cx, path);
        if let Some(job) = r["job"].as_str() {
            return Ok(Start::Job(job.to_string()));
        }
    }
    if !force && r["state"] == "done" && r["stamp"].as_str() == Some(stamp.as_str()) {
        return Ok(Start::Ready);
    }
    if !force && r["state"] == "rendering" && r["stamp"].as_str() == Some(stamp.as_str()) {
        return Ok(Start::Resume);
    }
    let k = key(path);
    let roots = platform::roots(cx);
    let out = roots.output.trim_end_matches('/').to_string();
    platform::output_write(cx, &format!("decks/{k}/.keep"), b"")?;
    let plain = get(cx, "lo")["plain"].as_bool() == Some(true);
    let lean = !plain && r["lean"] == true;
    let filter = if plain {
        "pdf"
    } else if lean {
        LEAN_FILTER
    } else {
        JSON_FILTER
    };
    let profile = format!("file://{}/lo-profile", url_path(&out));
    let spec = json!({
        "program": "soffice",
        "args": [
            "--headless", "--norestore", "--nologo", "--nodefault", "--nolockcheck",
            format!("-env:UserInstallation={profile}"),
            "--convert-to", filter,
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
                o.insert("lean_pdf".into(), json!(lean));
                o.insert("done_pages".into(), json!(0));
                o.remove("undrawn");
                o.remove("undrawn_why");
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
    read_whole(&mut |at, cap| platform::output_read(cx, path, at, cap), max)
}

/// What one read of an output file hands over: it is held beside the
/// buffer it fills, so it is kept small.
pub(crate) const READ_PIECE: u32 = 1 << 20;

/// A file read whole into one buffer of its size, by `read(offset, cap)`.
/// The size is found first, a byte at a time (the host gives no size for
/// an output file), so a 30 MiB PDF never takes twice that while a growing
/// buffer is copied: the component has 64 MiB. A file over `max` is
/// refused before it is read.
pub(crate) fn read_whole(
    read: &mut dyn FnMut(u64, u32) -> Result<Vec<u8>, String>,
    max: u64,
) -> Result<Vec<u8>, String> {
    let over = || format!("the rendered PDF is over {} MiB", max >> 20);
    let mut has = |at: u64| read(at, 1).map(|b| !b.is_empty());
    if !has(0)? {
        return Ok(Vec::new());
    }
    // A byte at `lo`, none at `hi`.
    let (mut lo, mut hi) = (0u64, u64::from(READ_PIECE));
    while has(hi)? {
        if hi > max {
            return Err(over());
        }
        lo = hi;
        hi *= 2;
    }
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if has(mid)? {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if hi > max {
        return Err(over());
    }
    let mut out = Vec::with_capacity(hi as usize);
    loop {
        let got = read(out.len() as u64, READ_PIECE)?;
        if got.is_empty() {
            return Ok(out);
        }
        if (out.len() + got.len()) as u64 > max {
            return Err(over());
        }
        // Only a file that grew since its size was found takes more.
        out.reserve_exact(got.len());
        out.extend_from_slice(&got);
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
        // Too large to draw here: once more with smaller pictures. Never
        // with the plain filter, whose pictures are larger still (it used
        // to be tried here, and it stayed on for every later render).
        Err(e) if e.contains(" is over ") && r["lean"] != true && r["plain"] != true => {
            set_render(cx, path, |o| {
                o.insert("lean".into(), json!(true));
                o.insert("state".into(), json!("failed"));
            });
            let _ = start_render(cx, path, "user", true);
            return false;
        }
        other => {
            let r = render_of(cx, path);
            let over = matches!(&other, Err(e) if e.contains(" is over "));
            let last = r["last_job"].as_str().unwrap_or("").to_string();
            let timed_out = platform::job_status(cx, &last)["timed_out"] == true;
            // An older LibreOffice refuses the JSON filter options (it
            // writes no PDF): once more with the plain filter. Not when the
            // PDF was too large or LibreOffice ran out of time: that says
            // nothing of the options, and the plain filter stays on for
            // every later render.
            if !over && !timed_out && r["plain"] != true && r["retried"] != true {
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
                Err(e) if over && r["lean"] == true => {
                    format!("{e} even with its pictures at 100 dpi, too large to draw here")
                }
                Err(e) if over => e,
                _ if timed_out => format!(
                    "it took longer than the time limit ({} s in settings)",
                    platform::setting(cx, "timeout_s")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(120)
                ),
                _ => last_words(cx, &last),
            };
            set_render(cx, path, |o| {
                o.insert("state".into(), json!("failed"));
                o.insert("error".into(), json!(why));
            });
            platform::invalidate(cx, "slides");
            return true;
        }
    };
    // The plain filter on for a LibreOffice that takes the options (an
    // earlier build turned it on for a PDF too large or a render out of
    // time): off again, so pictures are made smaller from the next render.
    if get(cx, "lo")["plain"] == true
        && render::producer(&bytes).is_some_and(|p| render::takes_json_options(&p))
    {
        let mut lo = get(cx, "lo");
        lo["plain"] = json!(false);
        put(cx, "lo", &lo);
    }
    // A lean PDF this small would fit with its pictures as usual: the
    // deck's next render goes back to them.
    if r["lean"] == true && (bytes.len() as u64) < PDF_MAX / 4 {
        set_render(cx, path, |o| {
            o.remove("lean");
        });
    }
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
    let from = render_of(cx, path)["done_pages"].as_u64().unwrap_or(0) as usize;
    let mut files = OutputFiles {
        cx,
        dir: format!("decks/{k}"),
    };
    let mut undrawn = Vec::new();
    let done = render::draw_deck(
        &doc,
        from,
        SLIDE_PX,
        started + budget_ms,
        &host::now_ms,
        &mut files,
        &mut |n, e| undrawn.push((n, e)),
    );
    for (n, e) in undrawn {
        host::log(Level::Warn, &format!("pptx: slide {n} of {path}: {e}"));
        // The answer says which slides have no picture, and why
        // (the first reason; the slides are at most 400 numbers).
        set_render(cx, path, |o| {
            let mut list = o
                .get("undrawn")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if !list.contains(&json!(n)) {
                list.push(json!(n));
            }
            o.insert("undrawn".into(), Value::Array(list));
            if !o.contains_key("undrawn_why") {
                o.insert("undrawn_why".into(), json!(checks::one_line(&e)));
            }
        });
    }
    if done < pages {
        set_render(cx, path, |o| {
            o.insert("done_pages".into(), json!(done));
            o.insert("pages".into(), json!(pages));
        });
        return false;
    }
    // Contact sheets of 12 slides each: made as each one's last page was.
    let sheets = pages.div_ceil((render::SHEET_COLS * render::SHEET_ROWS) as usize);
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
    // The PDF and what drawing it cached go before the deck is read.
    drop(doc);
    let _ = check(cx, path, false, Default::default());
    platform::invalidate(cx, "slides");
    true
}

/// The findings sorted, whether a render measured them, what the pass took
/// (the look's snapshot, timeline lines), and the file's stamp.
type Checked = (Vec<Finding>, bool, pass::Passed, Option<String>);

/// The output folder's `dir`, as a render's files.
struct OutputFiles<'a> {
    cx: &'a Context,
    dir: String,
}

impl render::Files for OutputFiles<'_> {
    fn write(&mut self, name: &str, bytes: &[u8]) {
        let _ = platform::output_write(self.cx, &format!("{}/{name}", self.dir), bytes);
    }
    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        read_output(self.cx, &format!("{}/{name}", self.dir), 8 << 20).ok()
    }
    fn remove(&mut self, name: &str) {
        let _ = platform::output_remove(self.cx, &format!("{}/{name}", self.dir));
    }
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

/// The deck checked: findings sorted, published as `diagnostics/1`. With
/// `snapshot`, the pass also takes what this session's look needs; `lines`:
/// the positions whose timeline text an answer prints.
fn check(
    cx: &Context,
    path: &str,
    snapshot: bool,
    lines: std::collections::BTreeSet<usize>,
) -> Result<Checked, String> {
    drop_old_copy(cx, path);
    let measured = measured(cx, path);
    let was_measured = measured.is_some();
    let h = edit_host(cx);
    let (passed, stamp) = pass::by_range(&h, path, &mut |parts, stamp| {
        let ids = pass::ids(parts).map_err(|e| format!("{path}: {e}"))?;
        let want = pass::Want {
            snapshot: snapshot && pass::needs_look(&h, path, stamp),
            checks: true,
            measured: measured.as_ref(),
            lines: lines.clone(),
            ..pass::Want::default()
        };
        let mut passed = pass::pass(parts, &want, ids.len()).map_err(|e| format!("{path}: {e}"))?;
        passed.dir = parts.listing();
        Ok(passed)
    })?;
    let all = checks::sorted(passed.findings());
    let items: Vec<Value> = all
        .iter()
        .take(200)
        .map(|f| {
            json!({
                "file": path,
                "severity": f.severity,
                "line": f.slide.max(1),
                "message": match &f.shape {
                    Some(s) => checks::one_line(&format!("Slide {} · {}: {}", f.slide, timing::label(s), f.text())),
                    None if f.slide == 0 => format!("Deck: {}", f.text()),
                    None => format!("Slide {}: {}", f.slide, f.text()),
                },
                "context": f.fix_text(),
                "source": "pptx",
            })
        })
        .collect();
    let _ = platform::publish(cx, "diagnostics/1", &key(path), &json!({"items": items}));
    let per_slide: Vec<usize> = (1..=passed.ids.len())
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
        o.insert("slides".into(), json!(passed.ids.len()));
    });
    Ok((all, was_measured, passed, stamp))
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
        t.push_str(&format!(
            "\nNotes ({}), for you to know, not to fix unless the person asks:\n",
            notes.len()
        ));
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

/// `slides` with ids ("id:257", as deck_read and the answers of deck_edit
/// name a slide) as the positions the pictures are filed under. An id stays
/// when another agent adds a slide before it; a position does not.
fn slides_by_position(cx: &Context, path: &str, spec: &str) -> Result<String, String> {
    // The slides' ids alone, read by range: no slide is parsed.
    let (ids, stamp) = pass::by_range(&edit_host(cx), path, &mut |parts, _| {
        pass::ids(parts).map_err(|e| format!("{path}: {e}"))
    })?;
    // The pictures are of the file the render was started for. When another
    // agent wrote meanwhile, a slide's place in the deck now need not be its
    // page there: not shown, rather than another slide under this one's id.
    let r = render_of(cx, path);
    let drawn = r["stamp"].as_str().and_then(file_of);
    if r["state"] == "done" && drawn.is_some() && drawn != stamp.as_deref() {
        return Err(format!(
            "{path} changed while it was being drawn (someone wrote to it): call render_slides again with the same slides"
        ));
    }
    let at = read::pick_in(spec, &ids)?;
    Ok(at
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(","))
}

fn answer(cx: &Context, path: &str, args: &Value) -> ToolResult {
    let by_id;
    let args = match args["slides"].as_str().filter(|s| s.contains("id:")) {
        Some(spec) => match slides_by_position(cx, path, spec) {
            Ok(at) => {
                let mut a = args.clone();
                a["slides"] = json!(at);
                by_id = a;
                &by_id
            }
            Err(e) => return ToolResult::error(format!("render_slides: {e}")),
        },
        None => args,
    };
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
            t.push_str(&picture_line(&r, &k, *n));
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
            t.push_str(&picture_line(&r, &k, *n));
        }
    }
    if let Some(list) = r["undrawn"].as_array().filter(|l| !l.is_empty()) {
        let ns: Vec<usize> = list
            .iter()
            .filter_map(|v| v.as_u64().map(|n| n as usize))
            .collect();
        t.push_str(&format!(
            "(No picture of slide{} {}: {}. Its findings and timeline below still hold.)\n",
            if ns.len() == 1 { "" } else { "s" },
            read::ranges(&ns),
            r["undrawn_why"].as_str().unwrap_or("it could not be drawn")
        ));
    }
    if r["lean_pdf"] == true {
        t.push_str("(This deck's PDF was too large with its pictures as they are: they are drawn here at 100 dpi, so a photograph may look softer than it is in the deck.)\n");
    }
    let mut block = String::new();
    let mut note = String::new();
    let mut show = String::new();
    if r["state"] == "done" {
        if let Some(file) = r["stamp"].as_str().and_then(file_of) {
            note_viewed(cx, path, file);
        }
        let shown = shown_slides(args, pages);
        match checked_look(cx, path, shown.iter().copied().collect()) {
            Ok(((all, measured, passed, _), lk)) => {
                block = lk.block;
                note = lk.note;
                t.push('\n');
                t.push_str(&findings_text(path, &all, measured));
                t.push_str(&timelines_text(&passed.lines, &shown));
                if args["slides"].as_str().is_some() {
                    show = show_slides_of(path, &passed.ids, &shown);
                }
            }
            Err(e) => t.push_str(&format!("\nThe deck couldn't be checked: {e}\n")),
        }
    }
    t.push_str(&format!(
        "\nEvery slide's picture: {folder}/slide-NNN.png (NNN = 001…). The PDF: {folder}/{}.pdf\n",
        stem(path)
    ));
    let mut t = read::bound(
        &pass::after_first_line(&format!("{block}{t}"), &note),
        read::ANSWER_MAX.saturating_sub(show.len()),
    );
    t.push_str(&show);
    ToolResult::text(t)
}

/// The line of slide `n`'s picture in a render's answer (none for a slide
/// that could not be drawn: the answer says so once).
fn picture_line(r: &Value, k: &str, n: usize) -> String {
    let undrawn = r["undrawn"]
        .as_array()
        .is_some_and(|l| l.contains(&json!(n)));
    if undrawn {
        return format!("Slide {n}: not drawn (see below).\n");
    }
    format!("Slide {n}:\n![slide {n}](output:decks/{k}/slide-{n:03}.png)\n")
}

/// The references that show the person the chosen slides, by their ids:
/// `![slide 3](talk.pptx#slide=id:258)`.
pub fn show_slides(path: &str, deck: &pptx::Deck, shown: &[usize]) -> String {
    let ids: Vec<u32> = deck.slides.iter().map(|s| s.id).collect();
    show_slides_of(path, &ids, shown)
}

/// `show_slides` from the slides' ids alone, by position.
pub fn show_slides_of(path: &str, ids: &[u32], shown: &[usize]) -> String {
    let items: Vec<(String, u32, Option<usize>)> = shown
        .iter()
        .filter_map(|n| Some((format!("slide {n}"), *ids.get(n.checked_sub(1)?)?, None)))
        .collect();
    builds::show_block(path, &items)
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
pub fn timelines_text(
    lines: &std::collections::BTreeMap<usize, (u32, Vec<String>)>,
    shown: &[usize],
) -> String {
    let mut t = String::from("\nAnimation (timeline text, as deck_read prints it):\n");
    let mut still = Vec::new();
    for n in shown {
        let Some((id, lines)) = lines.get(n) else {
            continue;
        };
        if lines.is_empty() {
            still.push(*n);
            continue;
        }
        t.push_str(&format!("slide {id} (position {n}):\n"));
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

/// Contact sheets kept in the output folder's `icons/`.
const ICON_SHEETS_KEPT: usize = 24;

/// `deck_icons`: the installed packs searched, the hits with a numbered
/// picture of them (written into the output folder, as slide pictures are).
fn deck_icons(cx: &Context, args: &Value) -> ToolResult {
    let host = edit_host(cx);
    let found = crate::icons::find(&edit_tool::HostPacks(&host), args);
    if found.error {
        return ToolResult::error(found.text);
    }
    let picture = match &found.sheet {
        Some(png) => {
            // A sheet's name starts with when it was made, so names sort by
            // age and the oldest go first; the same picture made again
            // keeps its file (an earlier answer's link stays good).
            let hash = frames::hash(&[png.as_slice()]);
            let mut have: Vec<String> = platform::output_list(cx, "icons", 256)
                .map(|v| v.into_iter().map(|e| e.name).collect())
                .unwrap_or_default();
            have.retain(|n| n.starts_with("sheet-") && n.ends_with(".png"));
            have.sort();
            let tail = format!("-{hash}.png");
            let name = match have.iter().find(|n| n.ends_with(&tail)) {
                Some(n) => format!("icons/{n}"),
                None => {
                    for old in have
                        .iter()
                        .take(have.len().saturating_sub(ICON_SHEETS_KEPT - 1))
                    {
                        let _ = platform::output_remove(cx, &format!("icons/{old}"));
                    }
                    format!("icons/sheet-{:013}{tail}", host::now_ms())
                }
            };
            match platform::output_write(cx, &name, png) {
                Ok(()) => format!("![icons, numbered](output:{name})\n"),
                Err(_) => String::new(),
            }
        }
        None => String::new(),
    };
    ToolResult::text(read::bound(
        &found.text.replace("{sheet}", &picture),
        read::ANSWER_MAX,
    ))
}

/// 0.3.0 copied a deck over 8 MiB into the output folder to read it; that
/// copy is removed when the deck is next read, checked or rendered.
fn drop_old_copy(cx: &Context, path: &str) {
    let r = render_of(cx, path);
    if ["copy_stamp", "copy_job", "copy_for"]
        .iter()
        .all(|k| r.get(*k).is_none())
    {
        return;
    }
    let _ = platform::output_remove(cx, &format!("decks/{}/deck.pptx", key(path)));
    set_render(cx, path, |o| {
        for k in ["copy_stamp", "copy_job", "copy_for"] {
            o.remove(k);
        }
    });
}

/// `deck_read`: the deck from its XML, ids and timelines, fast.
fn deck_read(cx: &Context, path: &str, args: &Value) -> ToolResult {
    drop_old_copy(cx, path);
    match pass::deck_read(&edit_host(cx), path, args) {
        Ok(text) => ToolResult::text(text),
        Err(e) => ToolResult::error(e),
    }
}

// ---- builds: each state of a slide's timeline as a picture ----

/// A frame's picture, its thumbnail and its measured lines live in
/// `frames/<deck key>/<hash>.png|-t.png|.json`; the hash covers the frame's
/// XML, the parts it reaches and these versions, so a picture is drawn once.
const THUMB_PX: u32 = 480;
/// A frames PDF larger than this is not drawn (the component has 64 MiB).
const FRAMES_PDF_MAX: u64 = 24 << 20;

/// The deck for a builds render: read by range, the slides asked for (and
/// each one's slide shown before) whole in `deck`, the others as stubs.
struct Pkg<'a> {
    parts: pass::FileParts<'a>,
    deck: pptx::Deck,
    stamp: String,
    /// What the look needs (`pass::look`).
    taken: Option<Taken>,
    /// The slides `builds` picks, by position.
    picks: Vec<usize>,
}

impl Pkg<'_> {
    /// The look (no pass is taken again here: a file saved meanwhile
    /// records no look, and the next read takes one).
    fn look(&self, cx: &Context, path: &str) -> pass::Look {
        look(
            cx,
            path,
            self.taken.clone(),
            Some(&self.stamp),
            &self.parts.listing(),
        )
    }
}

/// Why a deck for builds can't be opened.
enum Open {
    /// `builds` picks no slide: its words.
    Pick(String),
    Read(String),
}

fn open_pkg<'a>(h: &'a edit_tool::CxHost<'a>, path: &str, spec: &str) -> Result<Pkg<'a>, Open> {
    for _ in 0..2 {
        let st = h.stat(path).map_err(Open::Read)?;
        let stamp = format!("{}:{}", st.0, st.1);
        let file = path.to_string();
        let src = zip::Ranged::new(st.0, Box::new(move |at, cap| h.read_at(&file, at, cap)));
        let mut z = zip::Zip::open(&src).map_err(|e| Open::Read(format!("{path}: {e}")))?;
        z.verify = true;
        let parts = pass::FileParts::new(z, src);
        let ids = pass::ids(&parts).map_err(|e| Open::Read(format!("{path}: {e}")))?;
        let picks = read::pick_in(spec, &ids).map_err(Open::Pick)?;
        let want = pass::Want {
            snapshot: pass::needs_look(h, path, Some(&stamp)),
            keep: Some(picks.iter().copied().take(builds::SLIDES_MAX).collect()),
            ..pass::Want::default()
        };
        let passed = pass::pass(&parts, &want, ids.len());
        let now = h.stat(path).ok().map(|s| format!("{}:{}", s.0, s.1));
        if now.as_deref() != Some(stamp.as_str()) || parts.broke() {
            continue;
        }
        let passed = passed.map_err(|e| Open::Read(format!("{path}: {e}")))?;
        return Ok(Pkg {
            parts,
            deck: passed.deck,
            stamp,
            taken: passed.taken,
            picks,
        });
    }
    Err(Open::Read(pass::changed(path)))
}

/// The chosen slides, the frames to draw, lines about `clicks`.
type Prepared = (Vec<Chosen>, Vec<Kept>, Vec<String>);

/// A frame to draw: its key, the slide it comes from, its XML.
struct Kept {
    hash: String,
    part: String,
    xml: String,
}

/// A chosen slide, its states and what its pictures leave out.
struct Chosen {
    n: usize,
    states: std::sync::Arc<Vec<timing::State>>,
    notes: Vec<String>,
    /// The hash of each state's frame ("" outside the states considered).
    hashes: Vec<String>,
    /// `clicks`, when it applies to this slide.
    asked: Option<(usize, usize)>,
    /// States left for a later call: one drawing takes `JOB_FRAMES_MAX`
    /// frames and `XML_MAX` of their XML.
    capped: Vec<usize>,
    /// States past the window this call considers.
    beyond: bool,
    /// The Morph pair: the slide before (position, last state, its hash).
    pair: Option<(usize, usize, String)>,
}

fn frames_dir(path: &str) -> String {
    format!("frames/{}", key(path))
}

/// The deck's cached frames: drawn (a measurement is there) and failed
/// (why). A folder drawn by another LibreOffice counts as empty.
struct Cache {
    listing: Vec<String>,
    drawn: std::collections::BTreeSet<String>,
    failed: std::collections::BTreeMap<String, String>,
}

fn cache(cx: &Context, path: &str) -> Cache {
    let dir = frames_dir(path);
    let listing: Vec<String> = platform::output_list(cx, &dir, 4096)
        .map(|v| v.into_iter().map(|e| e.name).collect())
        .unwrap_or_default();
    let mut c = Cache {
        listing,
        drawn: Default::default(),
        failed: Default::default(),
    };
    let known = get(cx, "lo")["version"].as_str().unwrap_or("").to_string();
    let drew = platform::output_read(cx, &format!("{dir}/lo.txt"), 0, 256)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if !known.is_empty() && !drew.is_empty() && known != drew {
        return c;
    }
    for name in &c.listing {
        if let Some(h) = name.strip_suffix(".json").filter(|h| h.len() == 32) {
            c.drawn.insert(h.to_string());
        }
    }
    for name in c.listing.iter().filter(|n| n.ends_with(".fail")) {
        let h = name.trim_end_matches(".fail");
        if !c.drawn.contains(h) {
            let why = platform::output_read(cx, &format!("{dir}/{name}"), 0, 512)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            c.failed.insert(h.to_string(), why);
        }
    }
    c
}

/// The hash's version part: what else changes a picture.
fn frame_version(cx: &Context) -> String {
    let plain = get(cx, "lo")["plain"].as_bool() == Some(true);
    format!(
        "{}:{}:{SLIDE_PX}:{THUMB_PX}:{}",
        frames::FRAMES_V,
        RENDER_V,
        if plain { "plain" } else { "json" }
    )
}

/// Every chosen slide's states as frame keys; the XML of the frames not yet
/// drawn (or failed) kept, up to `XML_MAX`. Each slide is read, parsed and
/// followed through its relationships once.
fn prepare(
    pkg: &Pkg,
    picks: &[usize],
    clicks: Option<(usize, usize)>,
    have: &dyn Fn(&str) -> bool,
    version: &str,
) -> Result<Prepared, String> {
    let deck = &pkg.deck;
    let mut chosen = Vec::new();
    let mut kept: Vec<Kept> = Vec::new();
    let mut kept_bytes = 0usize;
    let mut lines = Vec::new();
    // Frames of one slide: hashed as they are made; kept only when missing.
    let mut run = |slide: &pptx::Slide,
                   list: &[(usize, &timing::State)],
                   hashes: &mut Vec<String>,
                   notes: &mut Vec<String>,
                   capped: &mut Vec<usize>|
     -> Result<bool, String> {
        let xml = pkg.parts.zip.read_text(&pkg.parts.src, &slide.part)?;
        let reach = frames::reach(&pkg.parts.zip, &pkg.parts.src, &slide.part);
        frames::each_frame(&xml, list, deck.w, deck.h, slide, |k, f| {
            let h = frames::hash(&[version.as_bytes(), f.xml.as_bytes(), &reach.stamp]);
            for m in f.notes {
                if !notes.contains(&m) {
                    notes.push(m);
                }
            }
            if !have(&h) && !kept.iter().any(|x| x.hash == h) {
                if kept_bytes + f.xml.len() > builds::XML_MAX
                    || kept.len() >= builds::JOB_FRAMES_MAX
                {
                    capped.push(k);
                } else {
                    kept_bytes += f.xml.len();
                    kept.push(Kept {
                        hash: h.clone(),
                        part: slide.part.clone(),
                        xml: f.xml,
                    });
                }
            }
            hashes[k] = h;
        })?;
        Ok(reach.media)
    };
    for n in picks {
        let slide = &deck.slides[n - 1];
        if let Some(why) = &slide.unread {
            return Err(format!(
                "slide {} (position {n}) can't be drawn: {why}",
                slide.id
            ));
        }
        let states = slide.states();
        let name = format!("slide {}", slide.id);
        let ((a, b), line, applies) = builds::window(states.len(), clicks, &name);
        if let Some(l) = line {
            lines.push(l);
        }
        let mut hashes = vec![String::new(); states.len()];
        let mut notes = frames::not_drawn(slide);
        let mut capped = Vec::new();
        let list: Vec<(usize, &timing::State)> = (a..=b).map(|k| (k, &states[k])).collect();
        // Video and audio are drawn as their poster pictures, as PowerPoint
        // shows them until they play: not said.
        run(slide, &list, &mut hashes, &mut notes, &mut capped)?;
        let morph = slide
            .timeline
            .transition
            .as_ref()
            .is_some_and(|t| t.kind == "morph");
        let pair = match (morph, deck.shown_before(slide)) {
            (true, Some(prev)) if prev.unread.is_none() => {
                let pst = prev.states();
                let last = pst.len() - 1;
                let mut ph = vec![String::new(); pst.len()];
                let (mut pn, mut pc) = (Vec::new(), Vec::new());
                run(prev, &[(last, &pst[last])], &mut ph, &mut pn, &mut pc)?;
                if hashes[0].is_empty() {
                    run(
                        slide,
                        &[(0, &states[0])],
                        &mut hashes,
                        &mut notes,
                        &mut capped,
                    )?;
                }
                (pc.is_empty()).then(|| (prev.n, last, ph[last].clone()))
            }
            _ => None,
        };
        chosen.push(Chosen {
            n: *n,
            beyond: a > 0 || b + 1 < states.len(),
            states,
            notes,
            hashes,
            asked: clicks.filter(|_| applies),
            capped,
            pair,
        });
    }
    Ok((chosen, kept, lines))
}

/// Starts LibreOffice on a deck of the missing frames. Err(text) when the
/// frames can't be drawn (too large for one write), Ok(job) otherwise.
fn start_frames(
    cx: &Context,
    path: &str,
    pkg: &Pkg,
    missing: &[Kept],
) -> Result<Result<String, String>, String> {
    let ins: Vec<frames::FrameIn> = missing
        .iter()
        .map(|s| frames::FrameIn {
            part: &s.part,
            xml: &s.xml,
        })
        .collect();
    let pack = match frames::build(&pkg.parts.zip, &pkg.parts.src, &ins) {
        Ok(p) => p,
        Err(frames::BuildError::TooLarge(n)) => {
            return Ok(Err(format!(
                "These builds can't be drawn yet: the frames need about {:.1} MiB of the deck's parts, more than the 8 MiB one drawing can take (a later version lifts this limit).",
                n as f64 / f64::from(1u32 << 20)
            )))
        }
        Err(frames::BuildError::Other(e)) => return Err(e),
    };
    let dir = frames_dir(path);
    platform::output_write(cx, &format!("{dir}/pack.pptx"), &pack)?;
    let hashes: Vec<&str> = missing.iter().map(|s| s.hash.as_str()).collect();
    platform::output_write(
        cx,
        &format!("{dir}/pack.json"),
        json!({"hashes": hashes}).to_string().as_bytes(),
    )?;
    let _ = platform::output_remove(cx, &format!("{dir}/pack.pdf"));
    let roots = platform::roots(cx);
    let out = roots.output.trim_end_matches('/').to_string();
    let plain = get(cx, "lo")["plain"].as_bool() == Some(true);
    let spec = json!({
        "program": "soffice",
        "args": [
            "--headless", "--norestore", "--nologo", "--nodefault", "--nolockcheck",
            format!("-env:UserInstallation=file://{}/lo-profile", url_path(&out)),
            "--convert-to", if plain { "pdf" } else { JSON_FILTER },
            "--outdir", format!("{out}/{dir}"),
            format!("{out}/{dir}/pack.pptx"),
        ],
        "cwd": "output:",
        "label": format!("Drawing the builds of {path}"),
        "priority": "agent",
        "wall_s": platform::setting(cx, "timeout_s").and_then(|v| v.as_u64()).unwrap_or(120),
    });
    let job = platform::job_start(cx, &spec).map_err(|err| {
        if err.contains("not found") {
            format!("LibreOffice (soffice) isn't on this host: {err}. Ask the user to install LibreOffice, or to load it in Environment settings.")
        } else {
            err
        }
    })?;
    remember_job(cx, &job, path, "frames");
    set_render(cx, path, |o| {
        o.insert("fjob".into(), json!(job));
        o.insert("fpack".into(), json!(true));
        o.insert("fdone".into(), json!(0));
        o.remove("ferror");
        o.remove("ftries");
    });
    Ok(Ok(job))
}

/// Draws the frames deck once its job ended, starting no page that would
/// end past `deadline` (absolute ms). Whether nothing is left to do.
fn advance_frames(cx: &Context, path: &str, deadline: u64) -> bool {
    let r = render_of(cx, path);
    if r["fpack"] != true {
        return true;
    }
    if let Some(job) = r["fjob"].as_str().map(str::to_string) {
        if platform::job_status(cx, &job)["state"] != "done" {
            return false;
        }
        set_render(cx, path, |o| {
            o.remove("fjob");
            o.insert("flast".into(), json!(job));
        });
    }
    let dir = frames_dir(path);
    let fail = |why: String| {
        let _ = platform::output_remove(cx, &format!("{dir}/pack.pptx"));
        let _ = platform::output_remove(cx, &format!("{dir}/pack.pdf"));
        set_render(cx, path, |o| {
            o.remove("fpack");
            o.insert("ferror".into(), json!(why));
        });
        true
    };
    let hashes: Vec<String> = platform::output_read(cx, &format!("{dir}/pack.json"), 0, 1 << 20)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| {
            v["hashes"].as_array().map(|a| {
                a.iter()
                    .filter_map(|h| h.as_str().map(str::to_string))
                    .collect()
            })
        })
        .unwrap_or_default();
    // A drawing that stopped the component (memory) is not tried forever.
    let tries = render_of(cx, path)["ftries"].as_u64().unwrap_or(0);
    if tries >= 2 {
        return fail("the PDF of these frames is too large to draw here".into());
    }
    set_render(cx, path, |o| {
        o.insert("ftries".into(), json!(tries + 1));
    });
    let bytes = match read_output(cx, &format!("{dir}/pack.pdf"), FRAMES_PDF_MAX) {
        Ok(b) if !b.is_empty() => b,
        Err(e) if e.contains(" is over ") => return fail(e),
        _ => {
            let job = render_of(cx, path)["flast"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let st = platform::job_status(cx, &job);
            return fail(if st["timed_out"] == true {
                format!(
                    "it took longer than the time limit ({} s in settings) for {} pictures",
                    platform::setting(cx, "timeout_s")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(120),
                    hashes.len()
                )
            } else {
                last_words(cx, &job)
            });
        }
    };
    // Which LibreOffice drew it: frames another one drew are not reused.
    if let Some(v) = render::producer(&bytes) {
        let drew = platform::output_read(cx, &format!("{dir}/lo.txt"), 0, 256)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        if drew != v {
            let mut lo = get(cx, "lo");
            lo["version"] = json!(v);
            put(cx, "lo", &lo);
            let _ = platform::output_write(cx, &format!("{dir}/lo.txt"), v.as_bytes());
        }
    }
    let doc = match render::Doc::open(bytes) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    if doc.pages() != hashes.len() {
        return fail(format!(
            "LibreOffice drew {} pages for {} frames",
            doc.pages(),
            hashes.len()
        ));
    }
    let from = render_of(cx, path)["fdone"].as_u64().unwrap_or(0) as usize;
    let mut drawn = Vec::new();
    let next = builds::draw_pages(from, hashes.len(), deadline, &host::now_ms, &mut |i| {
        let h = &hashes[i];
        let picture = doc.rgba(i, SLIDE_PX);
        let (png, thumb) = match &picture {
            Ok((w, ht, rgba)) => {
                let (tw, th, t) = render::shrink(*w, *ht, rgba, THUMB_PX);
                (render::png(*w, *ht, rgba), render::png(tw, th, &t))
            }
            Err(e) => (Err(e.clone()), Err(e.clone())),
        };
        let measure = || render::measure_json(&doc.measure(i));
        let mut write = |n: &str, b: &[u8]| platform::output_write(cx, &format!("{dir}/{n}"), b);
        // Drawn or failed, it is kept in the order: a failure is remembered
        // (and said), never drawn again and again.
        if !builds::record_frame(h, png, thumb, &measure, &mut write) {
            host::log(Level::Warn, &format!("pptx: frame {h} of {path} not drawn"));
        }
        drawn.push(h.clone());
    });
    remember_drawn(cx, path, &drawn);
    set_render(cx, path, |o| {
        o.remove("ftries");
    });
    if next < hashes.len() {
        set_render(cx, path, |o| {
            o.insert("fdone".into(), json!(next));
        });
        return false;
    }
    let _ = platform::output_remove(cx, &format!("{dir}/pack.pptx"));
    let _ = platform::output_remove(cx, &format!("{dir}/pack.pdf"));
    set_render(cx, path, |o| {
        o.remove("fpack");
        o.remove("fdone");
    });
    prune_frames(cx, path);
    platform::invalidate(cx, "slides");
    true
}

fn read_seen(cx: &Context, path: &str) -> Value {
    platform::output_read(cx, &format!("{}/seen.json", frames_dir(path)), 0, 1 << 20)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write_seen(cx: &Context, path: &str, seen: &Value) {
    let _ = platform::output_write(
        cx,
        &format!("{}/seen.json", frames_dir(path)),
        seen.to_string().as_bytes(),
    );
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Frames (and composed sheets) move to the newest end of the deck's order.
fn touch(list: &mut Vec<String>, items: &[String]) {
    for h in items.iter().filter(|h| !h.is_empty()) {
        list.retain(|x| x != h);
        list.push(h.clone());
    }
}

fn remember_drawn(cx: &Context, path: &str, drawn: &[String]) {
    if drawn.is_empty() {
        return;
    }
    let mut seen = read_seen(cx, path);
    let mut order = strings(&seen["order"]);
    touch(&mut order, drawn);
    seen["order"] = json!(order);
    write_seen(cx, path, &seen);
}

/// Keeps the deck's folder to its newest frames and sheets, drops what the
/// Slides tab lists from pruned frames, and removes the folders of decks no
/// longer remembered.
fn prune_frames(cx: &Context, path: &str) {
    let dir = frames_dir(path);
    let mut seen = read_seen(cx, path);
    let listing: Vec<String> = platform::output_list(cx, &dir, 4096)
        .map(|v| v.into_iter().map(|e| e.name).collect())
        .unwrap_or_default();
    let (gone, order, sheets) = builds::prune(
        &listing,
        &strings(&seen["order"]),
        &strings(&seen["sheets"]),
    );
    if render_of(cx, path)["fpack"] == true {
        // A drawing in progress keeps its pack.
    }
    for f in &gone {
        let _ = platform::output_remove(cx, &format!("{dir}/{f}"));
    }
    let kept: std::collections::BTreeSet<&str> = order.iter().map(String::as_str).collect();
    if let Some(slides) = seen["slides"].as_object_mut() {
        slides.retain(|_, hs| strings(hs).iter().all(|h| kept.contains(h.as_str())));
    }
    seen["order"] = json!(order);
    seen["sheets"] = json!(sheets);
    write_seen(cx, path, &seen);
    let decks: std::collections::BTreeSet<String> = renders(cx).keys().map(|p| key(p)).collect();
    if let Ok(all) = platform::output_list(cx, "frames", 512) {
        for e in all
            .into_iter()
            .filter(|e| e.is_dir && !decks.contains(&e.name))
        {
            let _ = platform::output_remove(cx, &format!("frames/{}", e.name));
        }
    }
}

fn frame_page(cx: &Context, path: &str, hash: &str) -> Option<Page> {
    let b =
        platform::output_read(cx, &format!("{}/{hash}.json", frames_dir(path)), 0, 4 << 20).ok()?;
    let v: Value = serde_json::from_slice(&b).ok()?;
    Some(Page {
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
    })
}

/// A labelled sheet of frames, `rows` of (label, hash) each starting a new
/// row; written once under a name from its contents. Its file name.
fn compose(
    cx: &Context,
    path: &str,
    rows: &[Vec<(String, String)>],
    cols: u32,
    thumbs: bool,
) -> Option<String> {
    let dir = frames_dir(path);
    let mut chunks: Vec<&[u8]> = vec![if thumbs { b"t" } else { b"f" }];
    for (l, h) in rows.iter().flatten() {
        chunks.push(l.as_bytes());
        chunks.push(h.as_bytes());
    }
    let name = format!("sheet-{}.png", frames::hash(&chunks));
    let file = format!("{dir}/{name}");
    let exists = platform::output_read(cx, &file, 0, 1).is_ok_and(|b| !b.is_empty());
    if !exists {
        let lines: u32 = rows
            .iter()
            .map(|r| (r.len() as u32).div_ceil(cols).max(1))
            .sum();
        let mut sheet: Option<render::Sheet> = None;
        let mut slot = 0u32;
        for row in rows {
            for (i, (label, h)) in row.iter().enumerate() {
                let src = if thumbs {
                    format!("{dir}/{h}-t.png")
                } else {
                    format!("{dir}/{h}.png")
                };
                let Ok(bytes) = read_output(cx, &src, 8 << 20) else {
                    continue;
                };
                let Ok((w, ht, rgba)) = render::decode_png(&bytes) else {
                    continue;
                };
                let s = sheet.get_or_insert_with(|| {
                    render::Sheet::grid(SLIDE_PX, f64::from(w) / f64::from(ht.max(1)), cols, lines)
                });
                let (tw, th, t) = render::shrink(w, ht, &rgba, s.cell_width());
                s.put_labelled(slot + i as u32, label, tw, th, &t);
            }
            slot += (row.len() as u32).div_ceil(cols).max(1) * cols;
        }
        let s = sheet?;
        let png = render::png(s.w, s.h, &s.rgba).ok()?;
        platform::output_write(cx, &file, &png).ok()?;
    }
    let mut seen = read_seen(cx, path);
    let mut sheets = strings(&seen["sheets"]);
    touch(&mut sheets, &[name]);
    seen["sheets"] = json!(sheets);
    write_seen(cx, path, &seen);
    Some(file)
}

/// Remembers what was shown (for the Slides tab and the cache's order).
fn note_seen(
    cx: &Context,
    path: &str,
    stamp: &str,
    chosen: &[Chosen],
    drawn: &dyn Fn(&str) -> bool,
) {
    let mut seen = read_seen(cx, path);
    if seen["stamp"].as_str() != Some(stamp) {
        seen["stamp"] = json!(stamp);
        seen["slides"] = json!({});
    }
    let mut order = strings(&seen["order"]);
    for c in chosen {
        if c.hashes.len() > 1 && c.hashes.iter().all(|h| !h.is_empty() && drawn(h)) {
            seen["slides"][c.n.to_string()] = json!(c.hashes);
        }
        let used: Vec<String> = c
            .hashes
            .iter()
            .chain(c.pair.as_ref().map(|(_, _, h)| h))
            .filter(|h| drawn(h))
            .cloned()
            .collect();
        touch(&mut order, &used);
    }
    seen["order"] = json!(order);
    write_seen(cx, path, &seen);
    prune_frames(cx, path);
}

/// `render_slides` with `builds`: every state of each chosen slide.
/// `started` is when this host call began: drawing stops in time for the
/// answer. `carried` is a change block an earlier waiting call took.
fn render_builds(
    cx: &Context,
    path: &str,
    args: &Value,
    resumed: bool,
    started: u64,
) -> ToolResult {
    let carried = builds::carried(args);
    let spec = builds::arg_text(&args["builds"]).unwrap_or_default();
    let h = edit_host(cx);
    let pkg = match open_pkg(&h, path, &spec) {
        Ok(p) => p,
        Err(Open::Pick(e)) => return ToolResult::error(format!("{carried}builds: {e}")),
        Err(Open::Read(e)) => return ToolResult::error(format!("{carried}{e}")),
    };
    let mut picks = pkg.picks.clone();
    let mut head = String::new();
    if picks.len() > builds::SLIDES_MAX {
        head.push_str(&format!(
            "(Builds of {} slides at most per call: these are the first {}; ask for the rest in another call.)\n",
            builds::SLIDES_MAX,
            builds::SLIDES_MAX
        ));
        picks.truncate(builds::SLIDES_MAX);
    }
    let clicks = match builds::arg_text(&args["clicks"]) {
        Some(c) => match builds::parse_clicks(&c) {
            Ok(r) => Some(r),
            Err(e) => return ToolResult::error(format!("{carried}{e}")),
        },
        None => None,
    };
    if let Some((a, b)) = clicks {
        let fits: Vec<String> = picks
            .iter()
            .map(|n| {
                let s = &pkg.deck.slides[n - 1];
                (s.id, s.timeline.steps.len())
            })
            .map(|(id, k)| format!("slide {id}: 0-{}", k - 1))
            .collect();
        let any = picks
            .iter()
            .any(|n| pkg.deck.slides[n - 1].timeline.steps.len() > b);
        if !any {
            return ToolResult::error(format!(
                "{carried}clicks {a}-{b} is past the last state of every slide asked for ({}); 0 is before click 1.",
                fits.join("; ")
            ));
        }
    }
    // Finish a drawing that is under way first, within this call's budget.
    if render_of(cx, path)["fpack"] == true {
        advance_frames(cx, path, started + RESUME_BUDGET_MS);
    }
    let c = cache(cx, path);
    let version = frame_version(cx);
    let have = |h: &str| c.drawn.contains(h) || c.failed.contains_key(h);
    let t0 = host::now_ms();
    let (chosen, missing, lines) = match prepare(&pkg, &picks, clicks, &have, &version) {
        Ok(x) => x,
        Err(e) => return ToolResult::error(format!("{carried}{e}")),
    };
    host::log(
        Level::Info,
        &format!(
            "pptx: builds of {path}: {} frames hashed, {} to draw, {} ms",
            chosen
                .iter()
                .map(|c| c.hashes.iter().filter(|h| !h.is_empty()).count())
                .sum::<usize>(),
            missing.len(),
            host::now_ms().saturating_sub(t0)
        ),
    );
    let timelines = |t: &mut String| {
        for ch in &chosen {
            let s = &pkg.deck.slides[ch.n - 1];
            t.push_str(&format!("\nslide {} (position {}):\n", s.id, ch.n));
            for l in read::timeline_lines(s) {
                t.push_str(&format!("  {l}\n"));
            }
        }
    };
    if !missing.is_empty() {
        let r = render_of(cx, path);
        let busy = r["fjob"].as_str().map(str::to_string);
        if let (Some(job), false) = (&busy, resumed) {
            let block = pkg.look(cx, path).block;
            remember_wait(cx, job, &builds::carry(args, &block));
            return ToolResult::wait(
                job.clone(),
                format!("{carried}{block}{path}: LibreOffice is drawing the builds; call render_slides again in a few seconds."),
            );
        }
        if busy.is_some() || r["fpack"] == true {
            let block = pkg.look(cx, path).block;
            let total = chosen
                .iter()
                .map(|c| c.hashes.iter().filter(|h| !h.is_empty()).count())
                .sum::<usize>();
            return ToolResult::text(format!(
                "{carried}{block}{path}: {} of {total} pictures of these builds are drawn so far; call render_slides with the same builds again in a few seconds.",
                total.saturating_sub(missing.len())
            ));
        }
        if resumed {
            if let Some(err) = r["ferror"].as_str() {
                let block = pkg.look(cx, path).block;
                return ToolResult::error(format!(
                    "{carried}{block}LibreOffice couldn't draw the builds of {path}: {err}"
                ));
            }
        }
        return match start_frames(cx, path, &pkg, &missing) {
            Ok(Ok(job)) => {
                let block = pkg.look(cx, path).block;
                remember_wait(cx, &job, &builds::carry(args, &block));
                ToolResult::wait(
                    job,
                    format!(
                        "{carried}{block}{path}: LibreOffice is drawing {} pictures of these builds; call render_slides again in a few seconds.",
                        missing.len()
                    ),
                )
            }
            Ok(Err(why)) => {
                let lk = pkg.look(cx, path);
                let mut t = format!(
                    "{carried}{}{head}{path}: {why} Their timelines:\n",
                    lk.block
                );
                timelines(&mut t);
                ToolResult::text(read::bound(
                    &pass::after_first_line(&t, &lk.note),
                    read::ANSWER_MAX,
                ))
            }
            Err(e) => ToolResult::error(format!("{carried}{e}")),
        };
    }
    let lk = pkg.look(cx, path);
    let block = &lk.block;
    let drawn = |h: &str| c.drawn.contains(h);
    note_seen(cx, path, &pkg.stamp, &chosen, &drawn);
    note_viewed(cx, path, &pkg.stamp);
    let (mut body, show) = builds_answer(cx, path, &pkg, &chosen, &c);
    for l in lines {
        body.insert_str(0, &format!("({l}.)\n"));
    }
    let mut t = read::bound(
        &pass::after_first_line(&format!("{carried}{block}{head}{body}"), &lk.note),
        read::ANSWER_MAX.saturating_sub(show.len()),
    );
    t.push_str(&show);
    ToolResult::text(t)
}

/// The answer, and the references to show the person the states it drew
/// (kept whole at the end, past any cut of the answer).
fn builds_answer(
    cx: &Context,
    path: &str,
    pkg: &Pkg,
    chosen: &[Chosen],
    c: &Cache,
) -> (String, String) {
    let deck = &pkg.deck;
    let dir = frames_dir(path);
    let drawn = |h: &str| !h.is_empty() && c.drawn.contains(h);
    let want: Vec<builds::Want> = chosen
        .iter()
        .map(|ch| builds::Want {
            drawn: (0..ch.hashes.len())
                .filter(|k| drawn(&ch.hashes[*k]))
                .collect(),
            asked: ch.asked,
        })
        .collect();
    let pairs = chosen
        .iter()
        .filter(|ch| ch.pair.as_ref().is_some_and(|(_, _, h)| drawn(h)) && drawn(&ch.hashes[0]))
        .count();
    let plan = builds::plan(&want, pairs);
    let mut t = format!(
        "{path}: the builds of {} slide{}, drawn by LibreOffice from the file as it is now. \"before click 1\" is the slide as it appears (after anything that starts by itself); \"after click k\" is what is on screen once click k has played.\n",
        chosen.len(),
        if chosen.len() == 1 { "" } else { "s" }
    );
    for (i, ch) in chosen.iter().enumerate() {
        let s = &deck.slides[ch.n - 1];
        let n = ch.states.len();
        t.push_str(&format!(
            "\nslide {} (position {}): {} state{}\n",
            s.id,
            ch.n,
            n,
            if n == 1 { "" } else { "s" }
        ));
        for l in read::timeline_lines(s) {
            t.push_str(&format!("  {l}\n"));
        }
        if n == 1 && s.timeline.is_animated() {
            t.push_str("  (nothing on it changes on a click)\n");
        }
        for note in &ch.notes {
            t.push_str(&format!("  Not shown: {note}\n"));
        }
        for (k, h) in ch.hashes.iter().enumerate() {
            if let Some(why) = c.failed.get(h) {
                t.push_str(&format!(
                    "  {}: could not be drawn ({})\n",
                    builds::label(s, k, n),
                    why.trim()
                ));
            }
        }
        if !ch.capped.is_empty() {
            t.push_str(&format!(
                "  States {} are not drawn yet (one drawing takes so many); call render_slides with the same builds again to draw them.\n",
                builds::ranges(&ch.capped)
            ));
        }
        if ch.beyond {
            let shown: Vec<usize> = (0..n).filter(|k| !ch.hashes[*k].is_empty()).collect();
            t.push_str(&format!(
                "  This call covers states {} of 0-{}; clicks picks others ({} at a time).\n",
                builds::ranges(&shown),
                n - 1,
                builds::STATES_MAX
            ));
        }
        if let (Some((pn, pk, ph)), Some(prev)) = (&ch.pair, deck.shown_before(s)) {
            for l in read::morph_lines(prev, s) {
                t.push_str(&format!("{l}\n"));
            }
            if drawn(ph) && drawn(&ch.hashes[0]) {
                let row = vec![
                    (format!("{pn}·{pk}"), ph.clone()),
                    (format!("{}·0", ch.n), ch.hashes[0].clone()),
                ];
                if let Some(f) = compose(cx, path, &[row], 2, false) {
                    t.push_str(&format!(
                        "![Morph: slide {} as it ends (left) · slide {} as it begins (right)](output:{f})\n",
                        prev.n, s.n
                    ));
                }
            }
        }
        for (_, k) in plan.full.iter().filter(|(si, _)| *si == i) {
            t.push_str(&format!(
                "![{}](output:{dir}/{}.png)\n",
                builds::label(s, *k, n),
                ch.hashes[*k]
            ));
        }
        // Problems at every drawn state, or at some.
        let pages: Vec<(usize, Page)> = want[i]
            .drawn
            .iter()
            .filter_map(|k| Some((*k, frame_page(cx, path, &ch.hashes[*k])?)))
            .collect();
        for f in builds::build_findings(deck, s, &ch.states, &pages) {
            let who = if f.shape.is_empty() {
                String::new()
            } else {
                format!("{}: ", checks::one_line(&timing::label(&f.shape)))
            };
            if f.every {
                t.push_str(&format!("  At every state drawn: {who}{}\n", f.message));
            } else {
                t.push_str(&format!(
                    "  Only {}: {who}{}\n",
                    builds::when(&f.states, n),
                    f.message
                ));
            }
        }
    }
    if !plan.sheet.is_empty() {
        let max = plan.sheet.iter().map(|(_, ks)| ks.len()).max().unwrap_or(1);
        let cols = (max as u32).clamp(2, 8);
        let rows: Vec<Vec<(String, String)>> = plan
            .sheet
            .iter()
            .map(|(i, ks)| {
                ks.iter()
                    .map(|k| {
                        (
                            format!("{}·{k}", chosen[*i].n),
                            chosen[*i].hashes[*k].clone(),
                        )
                    })
                    .collect()
            })
            .collect();
        let what: Vec<String> = plan
            .sheet
            .iter()
            .map(|(i, ks)| format!("position {} states {}", chosen[*i].n, builds::ranges(ks)))
            .collect();
        if let Some(f) = compose(cx, path, &rows, cols, true) {
            t.push_str(&format!(
                "\nA contact sheet, one slide a row, left to right, each labelled position·state ({}):\n![{}](output:{f})\n",
                what.join("; "),
                what.join("; ")
            ));
        }
        let id = deck.slides[chosen[plan.sheet[0].0].n - 1].id;
        t.push_str(&format!(
            "See states at full size with builds=\"id:{id}\" clicks=\"3-6\" ({} at most at once).\n",
            builds::PICTURES
        ));
    }
    t.push_str("\nEach state shows what emphasis holds after its click, as PowerPoint keeps it until the slide is left: a grow or shrink at its size (about the shape's centre, text with it), a spin at its turn, transparency, fill, line and font colours.");
    // A caveat an agent reads as being about the slide in front of it: said
    // only where a slide has the case (it made one doubt a plain font colour).
    if chosen
        .iter()
        .any(|ch| box_and_paragraph_effects(&read::timeline_lines(&deck.slides[ch.n - 1])))
    {
        t.push_str(" Where one text box has effects on single paragraphs and on the whole box, the effect on the whole box acts on its box alone, as PowerPoint plays it: its text keeps the paragraphs' own size, transparency and colour, and a font colour on the whole box changes nothing.");
    }
    t.push_str(" No picture shows motion (a path is drawn where it ends), emphasis while it plays (a pulse or teeter that ends where it began shows nothing), or a chart built by series or category (drawn whole). LOOK at every state: what appears, leaves, grows, covers or changes colour at each click.\n");
    let roots = platform::roots(cx);
    t.push_str(&format!(
        "Each state's picture: {}/{dir}/<hash>.png (the paths above).\n",
        roots.output.trim_end_matches('/')
    ));
    let items: Vec<(String, u32, Option<usize>)> = chosen
        .iter()
        .enumerate()
        .flat_map(|(i, ch)| {
            builds::show_states(
                &deck.slides[ch.n - 1],
                &builds::plan_states(&plan, i),
                ch.states.len(),
            )
        })
        .collect();
    (t, builds::show_block(path, &items))
}

const GUIDE: &str = include_str!("guide.md");

/// A timeline in which one shape has an effect on a paragraph (`#7 ¶2`) and
/// one on the whole shape (`#7`).
fn box_and_paragraph_effects(lines: &[String]) -> bool {
    let mut whole = Vec::new();
    let mut parts = Vec::new();
    for effect in lines
        .iter()
        .filter(|l| !l.trim_start().starts_with('='))
        .flat_map(|l| l.split(" ; "))
    {
        // An interactive line names its trigger shape first
        // (`trigger #5 "Button" click: fade-in #3 ¶1`): the target follows.
        let effect = match effect.trim_start().strip_prefix("trigger ") {
            Some(rest) => rest.split_once(": ").map_or(rest, |(_, target)| target),
            None => effect,
        };
        let Some(at) = effect.find('#') else { continue };
        let id: String = effect[at + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if id.is_empty() {
            continue;
        }
        // `¶2` is a paragraph; `¶bg` is the box's own background.
        let paragraph = effect
            .split('¶')
            .skip(1)
            .any(|after| after.starts_with(|c: char| c.is_ascii_digit()));
        if paragraph {
            parts.push(id);
        } else {
            whole.push(id);
        }
    }
    whole.iter().any(|id| parts.contains(id))
}

/// What an agent reads before it has seen any tool: the host puts this
/// paragraph in front of its own MCP instructions, and Claude Code keeps only
/// the first 4 KB of a server's instructions. In a chat the host's plan
/// paragraph shares that lead, which leaves a plugin about 950 bytes (chimaera
/// `mcp.rs`, `PLUGIN_LEAD_MAX` less the plan text): a longer paragraph is moved
/// behind the host's text, where Claude never sees it. A test holds the
/// line; the rest belongs in the guide. Its first sentence must stand alone:
/// Codex meets this text as the opening of every chimaera tool's description
/// and lists tools by their first 160 characters.
const INSTRUCTIONS: &str = "For any PowerPoint (.pptx) deck here, use deck_read, deck_edit, render_slides, check_deck and deck_guide, NOT a generic pptx or presentations skill, unzip or your own render. Read a deck: deck_read (slides, shapes by id, text, notes, animation). See it: render_slides, slide by slide or click by click (builds: \"2\"), and LOOK; never make a copy or preview deck. Find problems: check_deck. Icons: deck_icons. Before making a deck or putting a plot, SVG or schematic on a slide (draw it in the workspace, never /tmp): deck_guide, which also says when another skill fits. Change a deck in place: deck_read, then deck_edit (text, bullets, formatting, slides, pictures, SVG, icons, animation, Morph), only what was asked; not python-pptx, never rebuild it or edit an unzipped copy. PowerPoint has it open: changes queue; say so, don't resend. \"Changed since your last look\" in an answer lists the person's edits: keep them and say you saw them. After a change: render_slides, look, fix what is listed to fix; Notes need no fix.";

impl Plugin for Pptx {
    fn tools() -> Vec<ToolDef> {
        vec![
            ToolDef::new(
                "render_slides",
                "SEE a .pptx deck slide by slide AND click by click (builds: \"2\" or \"id:262\" draws every state of that slide's animation; use this, never a copy of the deck or your own soffice or PDF conversion): renders it with LibreOffice and answers with pictures (a contact sheet of all slides, or chosen slides at full size), every problem the deck checker finds (text overflowing its box, shapes off the slide, fonts, contrast, inconsistent type, animation), each shown slide's animation timeline, and the paths of every slide's PNG. Waits for LibreOffice (up to about 45 s). The pictures are for you; with slides or builds the answer ends with references to write in your reply to SHOW the person those slides or clicks (![slide 262 after click 1](deck.pptx#slide=id:262&click=1), one per line), which the chat draws live from the deck.",
                json!({"type": "object", "properties": {
                    "path": {"type": "string", "description": "The .pptx file, workspace-relative"},
                    "slides": {"type": "string", "description": "Slides to show at full size: positions like \"3\" or \"2-5,9\", or ids like \"id:257\" (at most 6). Leave out for the contact sheet."},
                    "full": {"type": "boolean", "description": "Every slide at full size (the first 6)"},
                    "builds": {"type": "string", "description": "Show these slides' builds instead: one picture per state (before click 1, after click 1, …), what is on screen at each click. Positions \"5\", \"2-4\" or ids \"id:257\"; 3 slides at most."},
                    "clicks": {"type": "string", "description": "With builds: the states to show at full size, e.g. \"3-6\" (0 is before click 1). Leave out to see them all (a contact sheet when they don't fit)."},
                }, "required": ["path"]}),
            ),
            ToolDef::new(
                "check_deck",
                "Check a .pptx deck and list what to fix, worst first (then Notes, which need no fix): text overflowing its box (measured on the latest render), shapes off the slide, fonts the deck doesn't embed, low contrast, small or inconsistent type, crowded slides, empty placeholders, and animation (effects on missing shapes, entrances on what is showing, exits nobody sees, shapes Morph won't pair). Needs no LibreOffice.",
                json!({"type": "object", "properties": {
                    "path": {"type": "string", "description": "The .pptx file, workspace-relative"},
                }, "required": ["path"]}),
            ),
            ToolDef::new(
                "deck_read",
                "READ an existing .pptx (use this, not unzip, a text dump or python-pptx, to find out what is in a deck): fast, from its XML, no LibreOffice. Slide size; every slide by its id (stable when slides move) with position, title, layout, hidden, a notes excerpt, its transition and its animation timeline (which click shows what). With slides: each chosen slide's shapes back to front (#id, name, kind, box in inches, text, when it appears or leaves), with each text's paragraphs and their look (bullet, level, alignment, size, bold, colour) and, on a Morph slide, which shapes pair with the slide before and what changes. Call it before changing an existing deck; it also reports what changed in the file since your last look.",
                json!({"type": "object", "properties": {
                    "path": {"type": "string", "description": "The .pptx file, workspace-relative"},
                    "slides": {"type": "string", "description": "Slides to show with their shapes: positions like \"3\" or \"2-5,9\", or ids like \"id:257\" (8 at most in full). Leave out for the overview of every slide."},
                    "overview_from": {"type": "integer", "minimum": 1, "description": "Continue the overview from this position (an earlier answer says when)."},
                    "group": {"type": "integer", "minimum": 1, "description": "With slides: the #id of a large group (an SVG placed as shapes) to list whole; without it a group of more than 24 objects is listed by what it directly holds."},
                }, "required": ["path"]}),
            ),
            ToolDef::new(
                "deck_icons",
                "FIND an icon for a slide: searches the installed icon packs offline by a word or two for what the icon shows (\"dna\", \"arrow right\", \"mouse\"; plurals, British and American spellings and near misses are understood) and answers with a numbered picture of the best matches and, for each, its reference (\"lucide/dna\"), set, licence and credit line. Place one with deck_edit's add_icon, which draws it as native PowerPoint shapes in the theme's colour. Packs: Lucide, Tabler, Phosphor and Material Symbols (interface icons), Health Icons, and Bioicons and Reactome (science drawings). A pack is installed by the person from this extension's card; with none installed the answer says so and what to ask for.",
                json!({"type": "object", "properties": {
                    "query": {"type": "string", "description": "What the icon shows, in a word or two"},
                    "set": {"type": "string", "description": "Search one pack only: lucide, tabler, phosphor, material-symbols, healthicons, bioicons or reactome"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 24, "description": "How many to show (12 unless given)"},
                }, "required": ["query"]}),
            ),
            ToolDef::new(
                "deck_themes",
                "Deck themes: which one to use and how. No name: the user's choice for this workspace (if any), the curated themes with a picture of each, and how to use the user's own template or make a theme from a description (colours, fonts, logo, in their words). A name: that theme's template path, its layouts with each placeholder's idx and purpose, its colours and fonts, and its sample slides.",
                json!({"type": "object", "properties": {
                    "name": {"type": "string", "description": "academic, journal, classic, editorial, business, minimal, dark or contrast"},
                }}),
            ),
            ToolDef::new(
                "deck_guide",
                "START HERE for any slide deck or .pptx task in this workspace: which tool for what (these tools, and the other deck, figure and schematic skills you may have), how to change an existing deck in place and keep a person's edits, how a plot, SVG or schematic gets onto a slide, how new decks are made here (theme first, one idea per slide, native charts) and the python-pptx recipe.",
                json!({"type": "object", "properties": {}}),
            ),
            ToolDef::new("deck_edit", edit_tool::description(), edit_tool::schema()),
        ]
    }

    fn instructions() -> Option<String> {
        Some(INSTRUCTIONS.into())
    }

    fn call_tool(cx: Context, name: &str, args: Value) -> ToolResult {
        if name == "deck_edit" {
            let answer = edit_tool::deck_edit(&edit_host(&cx), &args, &edit::apply);
            return edit_answer(&cx, &args, answer);
        }
        // Every deck tool first applies what waited for PowerPoint to close
        // a deck it no longer holds; its answer starts with what that left
        // for this session.
        let deck = matches!(name, "check_deck" | "deck_read" | "render_slides")
            .then(|| deck_path(&args).ok())
            .flatten();
        if let Some(path) = &deck {
            edit_tool::settle(&edit_host(&cx), &edit::apply, Some(path));
        }
        let result = match name {
            "deck_guide" => {
                // The guide names the helpers by their real path, and they are
                // there to import: an agent changing a deck never called
                // deck_themes. It opens with the theme or template set for this
                // workspace, for the agent that builds straight from the guide.
                ensure_themes(&cx);
                let roots = platform::roots(&cx);
                let set = chosen(&cx);
                let lead = if set.starts_with("THE USER'S CHOICE") {
                    format!("FOR A NEW DECK IN THIS WORKSPACE, {set}")
                } else {
                    String::new()
                };
                ToolResult::text(
                    format!("{lead}{GUIDE}")
                        .replace("<output>", roots.output.trim_end_matches('/')),
                )
            }
            #[cfg(feature = "vector-probe")]
            "deck_themes" if args["vector_probe"].as_bool() == Some(true) => {
                ToolResult::text(&match crate::color::vectors::check(include_str!(
                    "../tests/fixtures/color/vectors.json"
                )) {
                    Ok(n) => format!("vector-probe: {n} vectors, every component bit for bit"),
                    Err(e) => format!("vector-probe: FAILED {e}"),
                })
            }
            "deck_themes" => deck_themes(&cx, &args),
            "check_deck" => {
                let path = match deck_path(&args) {
                    Ok(p) => p,
                    Err(e) => return ToolResult::error(e),
                };
                check_deck(&cx, &path)
            }
            "deck_read" => match deck_path(&args) {
                Ok(path) => deck_read(&cx, &path, &args),
                Err(e) => ToolResult::error(e),
            },
            "deck_icons" => deck_icons(&cx, &args),
            "render_slides" => {
                let path = match deck_path(&args) {
                    Ok(p) => p,
                    Err(e) => return ToolResult::error(e),
                };
                if builds::arg_text(&args["builds"]).is_some() {
                    let r = render_builds(&cx, &path, &args, false, host::now_ms());
                    return with_results(&cx, &path, r);
                }
                if builds::arg_text(&args["clicks"]).is_some() {
                    return ToolResult::error(
                        "clicks picks states of a slide's builds: give builds too, e.g. builds=\"5\" clicks=\"3-6\"",
                    );
                }
                match start_render(&cx, &path, "agent", false) {
                    Ok(Start::Ready) => answer(&cx, &path, &args),
                    Ok(Start::Resume) => {
                        advance(&cx, &path, RESUME_BUDGET_MS);
                        answer(&cx, &path, &args)
                    }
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
        };
        match deck {
            Some(path) => with_results(&cx, &path, result),
            None => result,
        }
    }

    fn tool_resume(cx: Context, name: &str, job: &str) -> ToolResult {
        let started = host::now_ms();
        let waiting = waited(&cx, job);
        // The job's deck and kind; when the job itself was forgotten, what
        // the waiting call asked for still names the deck.
        let asked = match &waiting {
            Waited::One(a, _) => Some(a),
            Waited::Several(l) => l.last(),
            Waited::None => None,
        };
        let known = job_of(&cx, job).or_else(|| {
            let a = asked?;
            let kind = if builds::arg_text(&a["builds"]).is_some() {
                "frames"
            } else {
                ""
            };
            Some((deck_path(a).ok()?, kind.to_string()))
        });
        let Some((path, kind)) = known else {
            return ToolResult::error("that job is no longer known; call the tool again");
        };
        // The call's own arguments: without them it would be answered as
        // another call (one agent's slides shown to another, a deck_read of
        // two slides as the whole overview, another call's edit written).
        // check_deck asks about the deck alone.
        let mut lead = "";
        let (args, asked_at) = match waiting {
            Waited::One(a, s) => (a, s),
            _ if name == "check_deck" => (json!({"path": path}), None),
            Waited::None => return ToolResult::error(NOT_KEPT),
            Waited::Several(calls) => {
                match render_all(&calls).filter(|_| name == "render_slides") {
                    Some(all) => {
                        lead = SHOWN_FOR_ALL;
                        (all, None)
                    }
                    None => return ToolResult::error(SEVERAL),
                }
            }
        };
        if name == "deck_edit" {
            let answer = edit_tool::deck_edit(&edit_host(&cx), &args, &edit::apply);
            return edit_answer(&cx, &args, answer);
        }
        let result = match (name, kind.as_str()) {
            ("render_slides", "frames") => render_builds(&cx, &path, &args, true, started),
            // A call that waited for a copy of a large deck (0.3.0 copied a
            // deck over 8 MiB before reading it) is answered from the file.
            ("render_slides", "copy") if builds::arg_text(&args["builds"]).is_some() => {
                render_builds(&cx, &path, &args, true, started)
            }
            ("deck_read", _) => deck_read(&cx, &path, &args),
            ("check_deck", _) => check_deck(&cx, &path),
            _ => {
                let finished = advance(&cx, &path, RESUME_BUDGET_MS);
                let r = render_of(&cx, &path);
                match r["state"].as_str() {
                    Some("failed") => ToolResult::error(format!(
                        "LibreOffice couldn't render {path}: {}",
                        r["error"].as_str().unwrap_or("it stopped without saying why")
                    )),
                    Some("rendering") if r["job"].is_string() && !finished => ToolResult::text(format!(
                        "{path}: LibreOffice is drawing it again; call render_slides again in a few seconds."
                    )),
                    // The job this call waited for drew the file as it was
                    // when it started (another agent's render, or the Slides
                    // tab's). When that is an OLDER file than the one the
                    // call asked about, its pictures are not of what the
                    // caller just wrote: drawn again. A file that changed
                    // after the call is no reason: the answer is of what was
                    // asked, and agents that keep writing starve no render.
                    Some("done") if older_than_asked(&r, asked_at.as_deref(), stamp(&cx, &path).ok().as_deref()) => {
                        match start_render(&cx, &path, "agent", false) {
                            Ok(start) => {
                                if let Start::Job(next) = &start {
                                    let drawn = render_of(&cx, &path)["stamp"]
                                        .as_str()
                                        .map(str::to_string);
                                    remember_wait_at(&cx, next, &args, drawn.as_deref(), true);
                                }
                                ToolResult::text(format!(
                                    "{path} changed while LibreOffice drew it (someone wrote to it): it is being drawn again; call render_slides again in a few seconds."
                                ))
                            }
                            Err(e) => ToolResult::error(e),
                        }
                    }
                    _ => answer(&cx, &path, &args),
                }
            }
        };
        let result = if lead.is_empty() || result.wait.is_some() {
            result
        } else {
            ToolResult {
                text: format!("{lead}{}", result.text),
                ..result
            }
        };
        with_results(&cx, &path, result)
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
            // The status line above a deck while edits wait for PowerPoint.
            ("", "apply" | "discard" | "show" | "dismiss") if payload["status"] == true => {
                let file = payload["file"].as_str().ok_or("which deck?")?.to_string();
                edit_tool::status_action(&edit_host(&cx), &file, action, &edit::apply)
            }
            ("", "check") | ("slides", "render") => {
                let file = payload["file"].as_str().ok_or("which deck?")?.to_string();
                put(&cx, "current", &json!(file));
                let force = action == "render";
                let _ = start_render(&cx, &file, "user", force);
                let _ = check(&cx, &file, false, Default::default());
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
                set_bounded(&mut picks, &file, json!(value), DECKS_KEPT);
                put(&cx, "pick", &Value::Object(picks));
                let mut b = get(&cx, "bpick").as_object().cloned().unwrap_or_default();
                b.remove(&file);
                put(&cx, "bpick", &Value::Object(b));
                Ok(Some(slides_view(&cx, &file, false)))
            }
            ("slides", "build") => {
                let file = payload["file"].as_str().ok_or("which deck?")?.to_string();
                let value = payload["value"].as_str().unwrap_or("all");
                let mut b = get(&cx, "bpick").as_object().cloned().unwrap_or_default();
                set_bounded(&mut b, &file, json!(value), DECKS_KEPT);
                put(&cx, "bpick", &Value::Object(b));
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
                    let _ = check(&cx, &path, false, Default::default());
                }
            }
            Event::SettingsChanged(_) => platform::invalidate(&cx, "slides"),
            Event::HoldEnded(path) => {
                edit_tool::replay(&edit_host(&cx), &path, &edit::apply, false);
            }
            _ => {}
        }
        None
    }
}

fn finished(cx: &Context, end: &JobEnd) {
    let Some((path, kind)) = job_of(cx, &end.id) else {
        return;
    };
    if kind == "frames" {
        advance_frames(cx, &path, host::now_ms() + EVENT_BUDGET_MS);
        return;
    }
    if kind == "edit" {
        // A deck_edit's picture job: a waiting call resumes on its own; a
        // queued edit of that deck that waited for it is replayed now (the
        // other decks wait for their own events or the next deck tool call).
        edit_tool::settle_one(&edit_host(cx), &path, &edit::apply, None);
        return;
    }
    // 0.3.0's copy of a large deck: nothing reads the copy any more.
    if kind == "copy" {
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
        builds: seen_builds(cx, path, get(cx, "pick")[path].as_str().unwrap_or("all")),
        build: get(cx, "bpick")[path].as_str().unwrap_or("all").to_string(),
    })
}

/// The pictures of a slide's builds an agent last saw, while the file is
/// still the one they were drawn from.
fn seen_builds(cx: &Context, path: &str, pick: &str) -> Vec<String> {
    let Ok(st) = host::stat(cx, path) else {
        return Vec::new();
    };
    let seen: Value =
        platform::output_read(cx, &format!("{}/seen.json", frames_dir(path)), 0, 1 << 20)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
    if seen["stamp"].as_str() != Some(format!("{}:{}", st.size, st.mtime_ms).as_str()) {
        return Vec::new();
    }
    seen["slides"][pick]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|h| h.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Writes the themes and helpers into the output folder when missing or
/// from an older version of the plugin.
pub(crate) fn ensure_themes(cx: &Context) {
    let current = platform::output_read(cx, "themes/version", 0, 16).unwrap_or_default();
    if current == themes::VERSION.as_bytes() {
        return;
    }
    for t in themes::THEMES {
        let _ = platform::output_write(cx, &format!("themes/{}.pptx", t.id), t.pptx);
        let _ = platform::output_write(cx, &format!("themes/{}-preview.png", t.id), t.preview);
        let _ = platform::output_write(cx, &format!("themes/{}-strip.png", t.id), t.strip);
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
            t.push_str(&format!("The user's words come first: a theme they name, a template or deck of theirs, or a look they describe. Otherwise pick by what the deck is for (each theme says), and ask when it isn't clear (a talk or a report? for whom? what room?).\n\n{} curated themes, 16:9. Every one has the same layouts by name and placeholder idx, so a deck's script works on any of them; each places and styles them its own way:\n", themes::THEMES.len()));
            for th in themes::THEMES {
                t.push_str(&format!(
                    "\n{} (\"{}\"): for {}. {}. Fonts {}.\n![{}: four of its slides](output:themes/{}-strip.png)\n",
                    th.name, th.id, th.for_, th.look, th.fonts, th.name, th.id
                ));
            }
            t.push_str(&format!(
                "\nTHE USER'S OWN TEMPLATE (a company or lab .pptx/.potx, or a deck whose look they want): open_theme(\"<path>\") opens it with its slides removed; python3 {out}/scripts/deck.py layouts <path> lists its layouts and placeholder idx (they differ from the curated ones).\n\
                 A LOOK IN THEIR WORDS (\"dark green, serif, our logo\", \"like a journal\", \"our brand colours\"): make a theme with python3 {out}/scripts/themekit.py make --name <Name> --base <closest curated theme> [--accent #RRGGBB] [--title-color] [--text-color] [--background] [--heading-font] [--body-font] [--title-size 20-48] [--body-size 16-32] [--title-bold yes|no] [--title-rule yes|no] [--cover plain|color] [--bullets '•,–'] [--chart-colors #..,#..] [--logo logo.png] --out <workspace>/<name>.pptx --sample <output>/<name>-sample.pptx. Translate their words into these settings (named colours to hex; 'big titles' 36+; 'minimal' no rules, plain covers); it keeps every layout and idx, fixes colours too light to read and says so. Render the sample with render_slides and show the user before building the deck; keep the theme file in the workspace so the next deck can use it.\n\
                 Call deck_themes {{name}} for a curated theme's template path, its layouts and a picture of every one."
            ).replace("<output>", out));
            ToolResult::text(t)
        }
        Some(name) => {
            let Some(th) = themes::find(name) else {
                return ToolResult::error(format!(
                    "no theme {name}: {} (or open the user's own template by path)",
                    themes::THEMES
                        .iter()
                        .map(|t| t.id)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            };
            let colors = serde_json::from_str::<Value>(th.json)
                .ok()
                .map(|v| v["colors"].to_string())
                .unwrap_or_default();
            ToolResult::text(format!(
                "{name}: {look}. Fonts {fonts} (set by the theme: never set fonts on runs).\n\
                 Template (masters and layouts, no slides): {out}/themes/{id}.pptx\n\
                 Build with the helper (python-pptx; read its docstrings): import sys; sys.path.insert(0, \"{out}/scripts\"); from deck import open_theme, add, add_chart, add_picture, add_table, add_steps; prs = open_theme(\"{id}\", footer=\"<presenter>  ·  <venue or date>\"); add(prs, \"Title and Content\", title=..., p1=[...]); prs.save(\"<workspace>/deck.pptx\"). add() says on stderr when a text is too long for its placeholder: shorten it or use the placeholder made for it.\n\
                 For pptxgenjs (Node): the same masters as defineSlideMaster data in {out}/themes/{id}.json.\n\
                 Colours: {colors}\n\nLayouts (the same names and idx in every curated theme; fill by idx; an object, pic or tbl placeholder takes add_chart, add_picture, add_table(idx=) or add_steps):\n{table}\n\
                 ![{name}: one slide per layout, in the order Title, Agenda, Section, Title and Content, Statement, Two Content, Figure, Figure and Takeaways, Figure and Text, Two Figures, Comparison, Table, Title Only, Picture, Big Number, Key Numbers, Three Columns, Timeline, References, Closing, Appendix](output:themes/{id}-preview.png)",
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
    fn the_by_paragraph_caveat_is_for_slides_that_have_the_case() {
        let lines = |t: &str| t.lines().map(str::to_string).collect::<Vec<_>>();
        // The emphasis corpus, slide 2: a whole box (#6) and another box by paragraph (#7).
        assert!(!box_and_paragraph_effects(&lines(
            "keep 5.1 click: emph 3/2 #6 \"FontBox\" 2s\n= after click 5: #6 \"FontBox\" text → accent2 (#C0504D)\nkeep 6.1 click: emph 3/2 #7 \"FontParagraphs\" ¶1 2s\nkeep 7.1 click: emph 3/2 #7 ¶2 2s"
        )));
        assert!(box_and_paragraph_effects(&lines(
            "1 click: fade-in #3 \"Body\" ¶1 0.5s ; with: fade-in #3 ¶2 0.5s\n2 click: grow-shrink 150% #3 2s"
        )));
        // The trigger shape is not the target, and a background is not a paragraph.
        assert!(!box_and_paragraph_effects(&lines(
            "trigger #5 \"Button\" click: fade-in #3 \"Body\" ¶1 0.5s\n1 click: grow-shrink 150% #5 2s\n2 click: fade-in #7 \"Box\" ¶bg 0.5s\n3 click: spin 90° #7 2s"
        )));
    }

    #[test]
    fn chosen_slides_end_with_a_reference_to_each_by_its_id() {
        let bytes = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/paths.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = crate::zip::Zip::open(&bytes).unwrap();
        let deck = pptx::read(&z, &bytes).unwrap();
        let args = json!({"slides": "2,1"});
        let shown = shown_slides(&args, deck.slides.len());
        let t = show_slides("talks/paths.pptx", &deck, &shown);
        let (a, b) = (deck.slides[1].id, deck.slides[0].id);
        assert_eq!(
            t,
            format!("\nShow the person, one per line with nothing else in that paragraph (the chat draws each live from the deck; no picture file or copy needed):\n![slide 2](talks/paths.pptx#slide=id:{a})\n![slide 1](talks/paths.pptx#slide=id:{b})\n")
        );
        eprintln!("{t}");
        // A slide past the deck is no reference.
        assert_eq!(show_slides("d.pptx", &deck, &[99]), "");
    }

    /// check_deck speaks of a render only to a session that has one, and
    /// only when the file is another one since.
    #[test]
    fn the_stale_line_is_for_a_session_whose_render_is_of_an_older_file() {
        // A render's stamp names its file the way check_deck's stamp does.
        assert_eq!(file_of("10:5:v2"), Some("10:5"));
        assert_eq!(file_of("10:5"), None);
        assert_eq!(stale_line("a.pptx", None, Some("10:5"), true), "");
        assert_eq!(stale_line("a.pptx", Some("10:5"), Some("10:5"), true), "");
        assert_eq!(stale_line("a.pptx", Some("10:5"), None, true), "");
        assert_eq!(
            stale_line("my \"deck\".pptx", Some("10:5"), Some("11:9"), false),
            "\nThe file changed since you last rendered it: render_slides {\"path\": \"my \\\"deck\\\".pptx\"} and look before you answer.\n"
        );
        assert_eq!(
            stale_line("a.pptx", Some("10:5"), Some("10:6"), true),
            "\nThe file changed since you last rendered it: render_slides {\"path\": \"a.pptx\"} (with \"builds\" for a slide that has clicks) and look before you answer.\n"
        );
    }

    #[test]
    fn the_instructions_fit_the_lead_a_chat_leaves_a_plugin() {
        // chimaera #422: a plugin's paragraph has its own budget, 2046 bytes
        // alone and 1022 beside one other plugin with guidance.
        assert!(INSTRUCTIONS.len() <= 1022, "{} bytes", INSTRUCTIONS.len());
        // Codex shows about the first 160 characters: they name every tool.
        let head: String = INSTRUCTIONS.chars().take(160).collect();
        for tool in [
            "deck_read",
            "deck_edit",
            "render_slides",
            "check_deck",
            "deck_guide",
        ] {
            assert!(head.contains(tool), "{tool} is not in: {head}");
        }
        assert!(
            head.contains("NOT a generic pptx or presentations skill"),
            "{head}"
        );
    }

    #[test]
    fn the_manifest_recommends_the_agent_plugin_at_its_own_version() {
        // The `version` of a table in the manifest, read line by line (the
        // plugin has no TOML parser; the manifest is ours and plain).
        fn version_in(manifest: &str, table: &str) -> Option<String> {
            let head = format!("[{table}]");
            manifest
                .lines()
                .skip_while(|l| l.trim() != head)
                .skip(1)
                .take_while(|l| !l.trim_start().starts_with('['))
                .find_map(|l| {
                    let (k, v) = l.split_once('=')?;
                    (k.trim() == "version").then(|| v.trim().trim_matches('"').to_string())
                })
        }
        let manifest = include_str!("../plugin.toml");
        for (table, json) in [
            (
                "recommends.agent_plugins.claude",
                include_str!("../agent/.claude-plugin/plugin.json"),
            ),
            (
                "recommends.agent_plugins.codex",
                include_str!("../agent/.codex-plugin/plugin.json"),
            ),
        ] {
            let own: Value = chimaera_plugin_api::serde_json::from_str(json).unwrap();
            let own = own["version"].as_str().unwrap();
            assert_eq!(version_in(manifest, table).as_deref(), Some(own), "{table}");
        }
        // A daemon without the agent-plugin `version` key refuses it.
        let requires = version_in(
            &manifest.replace("chimaera = \">=", "version = \""),
            "requires",
        )
        .unwrap();
        let parts: Vec<u32> = requires.split('.').map(|p| p.parse().unwrap()).collect();
        assert!(parts >= vec![0, 79, 0], "{requires}");
    }

    #[test]
    fn deck_edit_is_offered_with_its_manual() {
        let tools = Pptx::tools();
        let edit = tools.iter().find(|t| t.name == "deck_edit").unwrap();
        assert!(
            edit.description.contains("call deck_read")
                || edit.description.contains("Call deck_read")
        );
        assert!(edit.description.len() <= edit_tool::DESCRIPTION_MAX);
        for t in &tools {
            assert!(
                t.description.len() <= edit_tool::DESCRIPTION_MAX,
                "{}: {} bytes",
                t.name,
                t.description.len()
            );
        }
        let render = tools.iter().find(|t| t.name == "render_slides").unwrap();
        assert!(render
            .description
            .contains("SHOW the person those slides or clicks (![slide 262 after click 1](deck.pptx#slide=id:262&click=1), one per line)"));
        let schema: Value = chimaera_plugin_api::serde_json::from_str(&edit.input_schema).unwrap();
        assert!(schema["properties"]["ops"]["description"]
            .as_str()
            .unwrap()
            .contains(edit_tool::OP_LINES));
        let manifest = include_str!("../plugin.toml");
        for t in &tools {
            assert!(manifest.contains(&format!("\"{}\"", t.name)), "{}", t.name);
        }
    }

    /// The host's job ids are random: whatever a new job's id, it is kept,
    /// and the oldest goes. (0.3.0 dropped the smallest id, so once 32 jobs
    /// were known a new one was lost at once whenever its id sorted first.)
    #[test]
    fn a_new_job_is_never_the_one_dropped() {
        let mut jobs = Obj::new();
        let mut ids: Vec<String> = Vec::new();
        // A fixed scramble of ids, as the host's tokens come: no order in them.
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..(JOBS_MAX * 6) {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let id = format!("j-{:010x}", x & 0xff_ffff_ffff);
            insert_bounded(
                &mut jobs,
                &id,
                json!({"deck": "d.pptx", "kind": "copy"}),
                JOBS_MAX,
            );
            ids.push(id);
            let newest = ids.last().unwrap();
            assert_eq!(
                jobs[newest]["v"]["kind"], "copy",
                "{newest} was dropped as it came"
            );
        }
        assert_eq!(jobs.len(), JOBS_MAX);
        // The last JOBS_MAX are the ones kept, in whatever order their ids sort.
        assert!(ids[ids.len() - JOBS_MAX..]
            .iter()
            .all(|id| jobs.contains_key(id)));
        assert!(!jobs.contains_key(&ids[0]));
        // A choice per deck: the deck just chosen stays, also when its name sorts first.
        let mut picks = Obj::new();
        for name in ["z.pptx", "y.pptx", "m.pptx", "a.pptx"] {
            set_bounded(&mut picks, name, json!("all"), 2);
            assert_eq!(picks[name], "all");
            assert!(picks.len() <= 2);
        }
        // Waiting calls: bounded in bytes too, the newest kept whatever its size.
        let mut waits = Obj::new();
        for i in 0..40 {
            let key = format!("j-{i:02}");
            insert_bounded(
                &mut waits,
                &key,
                json!({"ops": "x".repeat(2000)}),
                WAITS_MAX,
            );
            trim_bytes(&mut waits, &key, WAITS_BYTES);
            assert!(waits.contains_key(&key));
        }
        let bytes: usize = waits
            .iter()
            .map(|(k, v)| k.len() + v.to_string().len() + 4)
            .sum();
        assert!(
            bytes <= WAITS_BYTES && waits.len() >= 8,
            "{bytes} bytes, {} kept",
            waits.len()
        );
        insert_bounded(
            &mut waits,
            "big",
            json!({"ops": "x".repeat(WAITS_BYTES * 2)}),
            WAITS_MAX,
        );
        trim_bytes(&mut waits, "big", WAITS_BYTES);
        assert!(waits.len() == 1 && waits.contains_key("big"));
    }

    /// Several agents wait for one render, each for slides of its own: a
    /// call is resumed with what its own session asked for. (0.3.0 kept one
    /// entry per job, so every waiting call was answered with the last
    /// waiter's arguments: an agent asked for its slides and was shown
    /// another agent's.)
    /// A call that waited on a job under 0.3.0 (its entry keyed by the job
    /// alone) is resumed with its arguments after an update.
    #[test]
    fn a_call_kept_by_0_3_0_is_resumed_with_its_arguments() {
        let args = json!({"path": "big.pptx", "slides": "3"});
        let w = json!({"j-9": {"seq": 4, "v": args}});
        assert_eq!(
            waited_in(&w, Some("A"), "j-9", 5000),
            Waited::One(args, None)
        );
        assert_eq!(waited_in(&w, Some("A"), "j-8", 5000), Waited::None);
    }

    #[test]
    fn a_waiting_call_is_resumed_with_its_own_arguments() {
        let one = |w: &Obj, who: Option<&str>, job: &str, now: u64| {
            waited_in(&Value::Object(w.clone()), who, job, now)
        };
        let mut w = Obj::new();
        let a = json!({"path": "d.pptx", "slides": "id:257"});
        let b = json!({"path": "d.pptx", "slides": "id:261"});
        waits_with(&mut w, Some("A"), "j-1", &a, Some("10:1:v2"), false, 1000);
        waits_with(&mut w, Some("B"), "j-1", &b, Some("10:1:v2"), false, 1001);
        waits_with(
            &mut w,
            None,
            "j-1",
            &json!({"path": "d.pptx"}),
            None,
            false,
            1002,
        );
        assert_eq!(
            one(&w, Some("A"), "j-1", 2000),
            Waited::One(a.clone(), Some("10:1:v2".into()))
        );
        assert_eq!(
            one(&w, Some("B"), "j-1", 2000),
            Waited::One(b.clone(), Some("10:1:v2".into()))
        );
        assert_eq!(
            one(&w, None, "j-1", 2000),
            Waited::One(json!({"path": "d.pptx"}), None)
        );
        assert_eq!(one(&w, Some("C"), "j-1", 2000), Waited::None);
        assert_eq!(one(&w, Some("A"), "j-2", 2000), Waited::None);
        // The same call sent again is one call, also when the change block
        // it carries differs (the first call used it up): the blocks add up.
        let mut w2 = Obj::new();
        let first = builds::carry(
            &json!({"path": "d.pptx", "builds": "5"}),
            "Changed since…\n",
        );
        let again = builds::carry(&json!({"path": "d.pptx", "builds": "5"}), "");
        waits_with(&mut w2, Some("A"), "j-9", &first, None, false, 1000);
        waits_with(&mut w2, Some("A"), "j-9", &again, None, false, 40_000);
        match one(&w2, Some("A"), "j-9", 41_000) {
            Waited::One(args, _) => assert_eq!(args["_block"], "Changed since…\n"),
            other => panic!("{other:?}"),
        }
        // What a call's files of operations held is no part of the call:
        // sent again with the file changed it is one call, holding the
        // newer content's identity (that call read it).
        let mut w3 = Obj::new();
        let call = json!({"path": "d.pptx", "ops_file": "plan/a.json"});
        let mut a1 = call.clone();
        a1["_ops"] = json!("1111");
        let mut a2 = call.clone();
        a2["_ops"] = json!("2222");
        waits_with(&mut w3, Some("A"), "j-7", &a1, None, false, 1000);
        waits_with(&mut w3, Some("A"), "j-7", &a2, None, false, 2000);
        match one(&w3, Some("A"), "j-7", 3000) {
            Waited::One(args, _) => assert_eq!(args["_ops"], "2222"),
            other => panic!("{other:?}"),
        }
        // Two calls of ONE session (its subagents, or two calls of one turn)
        // that asked for different slides: neither can be told from the
        // other, so each is shown what both asked for.
        waits_with(
            &mut w,
            Some("A"),
            "j-1",
            &json!({"path": "d.pptx", "slides": "id:258"}),
            None,
            false,
            1500,
        );
        match one(&w, Some("A"), "j-1", 2000) {
            Waited::Several(calls) => {
                assert_eq!(render_all(&calls).unwrap()["slides"], "id:257,id:258");
                // One of them asked for the whole deck: the whole deck.
                let mut with_all = calls.clone();
                with_all.push(json!({"path": "d.pptx"}));
                assert!(render_all(&with_all).unwrap().get("slides").is_none());
                // Builds do not add up: both are told to call again.
                let mut with_builds = calls.clone();
                with_builds.push(json!({"path": "d.pptx", "builds": "2"}));
                assert_eq!(render_all(&with_builds), None);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            one(&w, Some("B"), "j-1", 2000),
            Waited::One(b, Some("10:1:v2".into()))
        );
        // A call the host stopped waiting for long ago is not counted: the
        // same session's next call for the same job is the only one.
        let late = json!({"path": "d.pptx", "slides": "id:259"});
        waits_with(
            &mut w,
            Some("A"),
            "j-1",
            &late,
            None,
            false,
            1000 + WAIT_LIVE_MS + 5000,
        );
        assert_eq!(
            one(&w, Some("A"), "j-1", 1000 + WAIT_LIVE_MS + 6000),
            Waited::One(late, None)
        );
        assert_eq!(
            one(&w, Some("A"), "j-1", 1000 + 3 * WAIT_LIVE_MS),
            Waited::None
        );
        // Slides AND clicks: two sessions wait for one job, each for the
        // builds of a slide of its own at clicks of its own.
        let mut w4 = Obj::new();
        let asks = [
            (Some("A"), "id:257", "0-2"),
            (Some("B"), "id:261", "3"),
            (None, "id:263", "1"),
        ];
        for (n, (who, slide, clicks)) in asks.iter().enumerate() {
            let args = builds::carry(
                &json!({"path": "d.pptx", "builds": slide, "clicks": clicks}),
                "",
            );
            waits_with(&mut w4, *who, "j-7", &args, None, false, 1000 + n as u64);
        }
        for (who, slide, clicks) in asks {
            match one(&w4, who, "j-7", 2000) {
                Waited::One(args, _) => {
                    assert_eq!(args["builds"], slide, "{who:?}");
                    assert_eq!(args["clicks"], clicks, "{who:?}");
                }
                other => panic!("{who:?}: {other:?}"),
            }
        }
        // A call told "it is being drawn again" is answered from that
        // drawing, also when the file changed again before it came back.
        let mut w3 = Obj::new();
        let args = json!({"path": "d.pptx", "slides": "id:257"});
        waits_with(&mut w3, Some("A"), "j-5", &args, Some("s3"), true, 1000);
        waits_with(&mut w3, Some("A"), "j-5", &args, Some("s4"), false, 3000);
        assert_eq!(
            one(&w3, Some("A"), "j-5", 4000),
            Waited::One(args.clone(), Some("s3".into()))
        );
        // Without that, the newer call's own stamp stands.
        waits_with(&mut w3, Some("B"), "j-5", &args, Some("s3"), false, 1000);
        waits_with(&mut w3, Some("B"), "j-5", &args, Some("s4"), false, 3000);
        assert_eq!(
            one(&w3, Some("B"), "j-5", 4000),
            Waited::One(args, Some("s4".into()))
        );
        // Bounded per session and job.
        for i in 0..10u64 {
            waits_with(
                &mut w,
                Some("A"),
                "j-3",
                &json!({"n": i}),
                None,
                false,
                500_000 + i,
            );
        }
        assert_eq!(
            w[&wait_key(Some("A"), "j-3")]["v"]
                .as_array()
                .unwrap()
                .len(),
            WAIT_CALLS_MAX
        );
    }

    /// A finished render is drawn again only when it is of an older file
    /// than the call asked about; a file that changed after the call is no
    /// reason (agents that keep writing must not starve a render).
    #[test]
    fn a_render_older_than_the_call_is_drawn_again_and_no_other() {
        let r = |s: &str| json!({"state": "done", "stamp": s});
        // Asked about s2 while a render of s1 was under way: older.
        assert!(older_than_asked(&r("s1"), Some("s2"), Some("s2")));
        // The render is of the file the call asked about; it changed since.
        assert!(!older_than_asked(&r("s2"), Some("s2"), Some("s3")));
        // It is of the file as it is now.
        assert!(!older_than_asked(&r("s3"), Some("s2"), Some("s3")));
        // No stamp kept with the call: held to the file now.
        assert!(older_than_asked(&r("s1"), None, Some("s2")));
        assert!(!older_than_asked(&r("s2"), None, Some("s2")));
        // The file is gone, or the render has no stamp: answered as it is.
        assert!(!older_than_asked(&r("s1"), Some("s2"), None));
        assert!(!older_than_asked(
            &json!({"state": "done"}),
            Some("s2"),
            Some("s2")
        ));
    }

    /// The jobs map as `remember_job` keeps it: FIFO, bounded in bytes, old
    /// jobs forgotten; and an entry kept by 0.3.0 is still read.
    #[test]
    fn remembered_jobs_are_kept_oldest_out_and_read_in_both_shapes() {
        let mut jobs = Obj::new();
        // ids that sort DOWNWARDS as they come: 0.3.0 dropped each new one.
        for i in 0..(JOBS_MAX as u64 + 40) {
            let id = format!("j-{:010x}", u64::MAX / 2 - i * 7919);
            jobs_with(&mut jobs, &id, "talks/d.pptx", "render", 1000 + i);
            assert_eq!(
                job_in(&Value::Object(jobs.clone()), &id),
                Some(("talks/d.pptx".into(), "render".into())),
                "{id} was dropped as it came"
            );
        }
        assert_eq!(jobs.len(), JOBS_MAX);
        // Long paths: within the bytes, the newest kept.
        let long = "d/".repeat(400) + "deck.pptx";
        for i in 0..40u64 {
            jobs_with(&mut jobs, &format!("j-long{i}"), &long, "copy", 5000 + i);
        }
        let bytes: usize = jobs
            .iter()
            .map(|(k, v)| k.len() + v.to_string().len() + 4)
            .sum();
        assert!(
            bytes <= JOBS_BYTES && jobs.contains_key("j-long39"),
            "{bytes}"
        );
        // A job started long ago is forgotten when the next one comes.
        jobs_with(
            &mut jobs,
            "j-new",
            "d.pptx",
            "render",
            5000 + JOB_LIVE_MS + 100,
        );
        assert_eq!(jobs.len(), 1);
        // 0.3.0's shape.
        let old = json!({"j-old": {"deck": "d.pptx", "kind": "render"}});
        assert_eq!(
            job_in(&old, "j-old"),
            Some(("d.pptx".into(), "render".into()))
        );
        assert_eq!(job_in(&old, "j-none"), None);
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

    /// A deck of `slides` slides, each about 0.5 MiB of XML with 39 shapes
    /// that appear one a click (40 states).
    pub fn synthetic(slides: usize) -> Vec<u8> {
        let base = std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/triggers.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let z = zip::Zip::open(&base).unwrap();
        let filler = "lorem ipsum dolor sit amet ".repeat(480);
        let mut shapes = String::new();
        let mut clicks = String::new();
        for i in 0..39u32 {
            let id = 10 + i;
            shapes.push_str(&format!(
                r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="S{i}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{}" y="914400"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="800"/><a:t>{i} {filler}</a:t></a:r></a:p></p:txBody></p:sp>"#,
                (i as i64 % 10) * 914_400
            ));
            clicks.push_str(&format!(
                r#"<p:par><p:cTn id="{}" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="{}" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="{}" presetID="1" presetClass="entr" presetSubtype="0" fill="hold" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn id="{}" dur="1" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>"#,
                100 + 4 * i,
                101 + 4 * i,
                102 + 4 * i,
                103 + 4 * i
            ));
        }
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr><p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{clicks}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>"#
        );
        let mut w = zip::Writer::new();
        for e in &z.entries {
            let slide = (1..=slides).any(|n| e.name == format!("ppt/slides/slide{n}.xml"));
            if !slide {
                w.raw(&e.name, &z.raw(&base, &e.name, 1 << 30).unwrap())
                    .unwrap();
            }
        }
        for n in 1..=slides {
            let own = xml.replace("lorem", &format!("slide{n}"));
            w.deflated(&format!("ppt/slides/slide{n}.xml"), own.as_bytes())
                .unwrap();
        }
        w.finish()
    }

    /// Items 3 and 4: three 0.5 MiB slides of 40 states each, prepared as one
    /// call prepares them (each slide parsed and followed once, frames hashed
    /// as made, XML kept up to the cap), then packed.
    #[test]
    fn three_large_slides_of_forty_states_prepare_within_bounds() {
        let bytes = synthetic(3);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/frames-check");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("synthetic.pptx"), &bytes).unwrap();
        let zip = zip::Zip::open(&bytes).unwrap();
        let deck = pptx::read(&zip, &bytes).unwrap();
        let slide_bytes = zip.entry("ppt/slides/slide1.xml").unwrap().size;
        assert!(slide_bytes > 500_000, "{slide_bytes}");
        assert_eq!(timing::states(&deck.slides[0].timeline).len(), 40);
        let file = bytes.clone();
        let src = zip::Ranged::new(
            bytes.len() as u64,
            Box::new(move |at, cap| {
                let a = (at as usize).min(file.len());
                Ok(file[a..(a + cap as usize).min(file.len())].to_vec())
            }),
        );
        let pkg = Pkg {
            parts: pass::FileParts::new(zip::Zip::open(&bytes).unwrap(), src),
            deck,
            stamp: "s".into(),
            taken: None,
            picks: vec![1, 2, 3],
        };
        let t = std::time::Instant::now();
        let (chosen, kept, _) = prepare(&pkg, &[1, 2, 3], None, &|_| false, "v").unwrap();
        let prep = t.elapsed();
        let held: usize = kept.iter().map(|k| k.xml.len()).sum();
        let capped: usize = chosen.iter().map(|c| c.capped.len()).sum();
        // 118 distinct frames (the three empty first states are one), up
        // to about 0.5 MiB each: one drawing takes some, the rest wait.
        assert_eq!(
            kept.len() + capped,
            118,
            "{} kept, {capped} capped",
            kept.len()
        );
        assert!(held <= builds::XML_MAX && kept.len() <= builds::JOB_FRAMES_MAX && capped > 0);
        assert!(chosen
            .iter()
            .all(|c| c.hashes.iter().all(|h| h.len() == 32)));
        let t = std::time::Instant::now();
        let ins: Vec<frames::FrameIn> = kept
            .iter()
            .map(|k| frames::FrameIn {
                part: &k.part,
                xml: &k.xml,
            })
            .collect();
        let pack = frames::build(&pkg.parts.zip, &pkg.parts.src, &ins);
        let packing = t.elapsed();
        eprintln!(
            "synthetic: slide {slide_bytes} B; prepare 3×40 states {} ms; {} frames held ({held} B), {capped} capped; pack {} ms, {} B",
            prep.as_millis(),
            kept.len(),
            packing.as_millis(),
            pack.as_ref().map(Vec::len).unwrap_or(0)
        );
        // With the first ones drawn, the next call takes the next ones.
        let drawn: std::collections::BTreeSet<String> =
            kept.iter().map(|k| k.hash.clone()).collect();
        let (_, next, _) = prepare(&pkg, &[1, 2, 3], None, &|h| drawn.contains(h), "v").unwrap();
        assert!(!next.is_empty() && next.iter().all(|k| !drawn.contains(&k.hash)));
    }
}
