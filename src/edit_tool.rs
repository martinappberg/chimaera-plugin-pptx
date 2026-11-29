//! `deck_edit`, the tool: read the package through the host, apply the
//! call's operations (`edit::apply`), check the result reads back, and
//! write what changed against the sha256 the agent's last look recorded,
//! so a person's saved work is never written over. While PowerPoint holds
//! the deck the edit queues (`queue`) and is replayed when it closes; the
//! last edit of a deck can be undone while the file is as it left it.
//!
//! Every host call goes through `Host`, so the whole flow runs natively in
//! tests with a fake; `CxHost` is the real one over a call's `Context`.

use std::collections::BTreeMap;

use chimaera_plugin_api::serde_json::{json, Value};
use chimaera_plugin_api::{
    host, platform, Context, HoldBy, Level, PackageEdit, PackageView, WriteOutcome,
};

use crate::edit::{self, Applied, Bytes, Changes, End, Listed, Made, Pkg};
pub use crate::picture::host::Prep;
use crate::pptx::Deck;
use crate::queue::{self, Entry, Kept, Queue, Undo};
use crate::snapshot::{self, Snapshot};
use crate::{read, themes, zip};

/// Bytes asked of one `package_read` (the host clamps to 8 MiB).
const READ_CAP: u32 = 8 << 20;
/// Names asked of one `package_read`.
const NAMES_MAX: usize = 64;
/// Slides whose timeline one answer prints.
const TIMELINES_MAX: usize = 8;
/// A queue file (8 entries of at most 256 KiB of operations).
const QUEUE_FILE_MAX: u32 = 4 << 20;
/// Parts the host takes in memory beside streamed ones in an undo (bytes).
const UNDO_MEM_MAX: u64 = 16 << 20;
/// The state key listing the decks with a queue (kept across restarts).
pub const QUEUES: &str = "queues";

/// What `deck_edit` asks of the host.
pub trait Host {
    /// The calling agent session.
    fn session(&self) -> Option<String>;
    fn now_ms(&self) -> u64;
    fn log(&self, message: &str);
    /// Size, mtime (ms), and whether it is a folder.
    fn stat(&self, path: &str) -> Result<(u64, u64, bool), String>;
    fn read_at(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String>;
    fn package_read(
        &self,
        path: &str,
        names: &[&str],
        offset: u64,
        cap: u32,
    ) -> Result<PackageView, String>;
    fn package_write(
        &self,
        target: &str,
        source: Option<&str>,
        expect: Option<&str>,
        edit: &PackageEdit,
    ) -> Result<WriteOutcome, String>;
    fn held(&self, path: &str) -> Result<Option<HoldBy>, String>;
    fn watch_hold(&self, path: &str) -> Result<(), String>;
    /// `status/1` above `path`; `null` removes it.
    fn status(&self, path: &str, data: &Value) -> Result<(), String>;
    fn output_read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String>;
    fn output_write(&self, path: &str, bytes: &[u8]) -> Result<(), String>;
    fn output_remove(&self, path: &str) -> Result<(), String>;
    /// Names in an output folder.
    fn output_list(&self, dir: &str) -> Vec<String>;
    /// A kept or in-memory state value (`null` when none).
    fn state_get(&self, key: &str) -> Value;
    /// Keep a state value across restarts.
    fn state_keep(&self, key: &str, value: &Value) -> Result<(), String>;
    fn setting(&self, key: &str) -> Option<Value>;
    /// The curated themes written into the output folder.
    fn ensure_themes(&self);
    /// Every SVG's PNG fallback the operations need, found or being made
    /// (`picture::host::prepare`).
    fn prepare_pictures(&self, ops: &[Value]) -> Result<Prep, String>;
    /// A picture job a queued replay waits for, remembered for this deck:
    /// when it ends, what waits is replayed.
    fn remember_job(&self, job: &str, path: &str);
}

/// The host itself, for one call.
pub struct CxHost<'a> {
    pub cx: &'a Context,
}

impl Host for CxHost<'_> {
    fn session(&self) -> Option<String> {
        self.cx.session.clone()
    }
    fn now_ms(&self) -> u64 {
        host::now_ms()
    }
    fn log(&self, message: &str) {
        host::log(Level::Warn, message)
    }
    fn stat(&self, path: &str) -> Result<(u64, u64, bool), String> {
        host::stat(self.cx, path).map(|s| (s.size, s.mtime_ms, s.is_dir))
    }
    fn read_at(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
        host::read_at(self.cx, path, offset, cap)
    }
    fn package_read(
        &self,
        path: &str,
        names: &[&str],
        offset: u64,
        cap: u32,
    ) -> Result<PackageView, String> {
        platform::package_read(self.cx, path, names, offset, cap)
    }
    fn package_write(
        &self,
        target: &str,
        source: Option<&str>,
        expect: Option<&str>,
        edit: &PackageEdit,
    ) -> Result<WriteOutcome, String> {
        platform::package_write(self.cx, target, source, expect, edit)
    }
    fn held(&self, path: &str) -> Result<Option<HoldBy>, String> {
        platform::held(self.cx, path)
    }
    fn watch_hold(&self, path: &str) -> Result<(), String> {
        platform::watch_hold(self.cx, path)
    }
    fn status(&self, path: &str, data: &Value) -> Result<(), String> {
        if data.is_null() {
            platform::unpublish(self.cx, "status/1", path)
        } else {
            platform::publish(self.cx, "status/1", path, data)
        }
    }
    fn output_read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
        platform::output_read(self.cx, path, offset, cap)
    }
    fn output_write(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
        platform::output_write(self.cx, path, bytes)
    }
    fn output_remove(&self, path: &str) -> Result<(), String> {
        platform::output_remove(self.cx, path)
    }
    fn output_list(&self, dir: &str) -> Vec<String> {
        platform::output_list(self.cx, dir, 256)
            .map(|v| v.into_iter().map(|e| e.name).collect())
            .unwrap_or_default()
    }
    fn state_get(&self, key: &str) -> Value {
        host::state_get(self.cx, key)
            .ok()
            .flatten()
            .unwrap_or(Value::Null)
    }
    fn state_keep(&self, key: &str, value: &Value) -> Result<(), String> {
        platform::state_keep(self.cx, key, value)
    }
    fn setting(&self, key: &str) -> Option<Value> {
        platform::setting(self.cx, key)
    }
    fn ensure_themes(&self) {
        crate::plugin::ensure_themes(self.cx)
    }
    fn prepare_pictures(&self, ops: &[Value]) -> Result<Prep, String> {
        crate::picture::host::prepare(self.cx, ops)
    }
    fn remember_job(&self, job: &str, path: &str) {
        crate::plugin::remember_job(self.cx, job, path, "edit")
    }
}

/// The looks, as the snapshot bookkeeping sees them, through `Host`.
struct Looks<'a>(&'a dyn Host);

impl snapshot::Store for Looks<'_> {
    fn read(&self, f: &str) -> Option<Vec<u8>> {
        self.0
            .output_read(f, 0, snapshot::BYTES_MAX as u32 + 1)
            .ok()
    }
    fn write(&mut self, f: &str, b: &[u8]) -> bool {
        self.0.output_write(f, b).is_ok()
    }
    fn remove(&mut self, p: &str) {
        let _ = self.0.output_remove(p);
    }
    fn list(&self, dir: &str) -> Vec<String> {
        self.0.output_list(dir)
    }
    fn looks(&self) -> Value {
        self.0.state_get("looks")
    }
    fn keep_looks(&mut self, v: &Value) -> bool {
        match self.0.state_keep("looks", v) {
            Ok(()) => true,
            Err(e) => {
                self.0.log(&format!("pptx: looks not kept: {e}"));
                false
            }
        }
    }
}

/// How the call's operations are applied: `edit::apply` in the plugin, a
/// stand-in in tests.
pub type ApplyFn<'f> = &'f dyn Fn(
    &mut edit::Cx<'_>,
    &[Value],
    Option<(&Snapshot, &Snapshot)>,
) -> Result<Applied, String>;

/// A tool's answer, in the host's three kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Text(String),
    Error(String),
    Wait { job: String, text: String },
}

impl Answer {
    fn led(self, head: &str) -> Answer {
        let b = |t: String| read::bound(&format!("{head}{t}"), read::ANSWER_MAX);
        match self {
            Answer::Text(t) => Answer::Text(b(t)),
            Answer::Error(t) => Answer::Error(b(t)),
            w => w,
        }
    }

    pub fn text(&self) -> &str {
        match self {
            Answer::Text(t) | Answer::Error(t) => t,
            Answer::Wait { text, .. } => text,
        }
    }
}

fn ago(now: u64, ms: u64) -> String {
    let s = now.saturating_sub(ms) / 1000;
    match s {
        0..=9 => "just now".into(),
        10..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("{} h ago", s / 3600),
    }
}

/// The deck `deck_edit` names: a workspace-relative `.pptx`; another
/// PowerPoint kind gets its own refusal.
pub fn tool_path(args: &Value) -> Result<String, String> {
    let raw = args["path"].as_str().unwrap_or("").trim();
    let low = raw.to_ascii_lowercase();
    for ext in [".pptm", ".ppsx", ".ppsm", ".potx", ".potm", ".ppt"] {
        if low.ends_with(ext) {
            return Err(format!(
                "{}: only .pptx decks are changed; save a copy as .pptx in PowerPoint",
                crate::timing::label(raw)
            ));
        }
    }
    crate::plugin::deck_path(args)
}

// ---- reading the package ----

/// A package read whole (its XML), at one sha256 and stamp.
pub struct Loaded {
    pub pkg: Pkg,
    pub sha: String,
    /// `size:mtime`, as the other tools stamp a deck.
    pub stamp: String,
    /// Every part: (name, size, crc).
    pub list: Vec<(String, u64, u32)>,
}

/// `deck_edit` loads XML parts, relationships and the content types.
pub fn loads(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".xml") || n.ends_with(".rels")
}

fn stamp_of(h: &dyn Host, path: &str) -> Option<String> {
    h.stat(path)
        .ok()
        .filter(|(_, _, dir)| !dir)
        .map(|(size, mtime, _)| format!("{size}:{mtime}"))
}

fn mib(n: u64) -> String {
    format!("{:.1} MiB", n as f64 / f64::from(1u32 << 20))
}

/// One part's bytes, read in pieces, while the file's sha256 is `sha`.
/// None: the file changed.
fn read_part(
    h: &dyn Host,
    path: &str,
    name: &str,
    sha: &str,
    mut have: Vec<u8>,
    max: u64,
) -> Result<Option<Vec<u8>>, String> {
    loop {
        let v = h.package_read(path, &[name], have.len() as u64, READ_CAP)?;
        if v.sha256 != sha {
            return Ok(None);
        }
        let Some(d) = v.data.into_iter().next() else {
            return Err(format!("{name} could not be read"));
        };
        if d.bytes.is_empty() && d.truncated {
            return Err(format!("{name} could not be read"));
        }
        have.extend_from_slice(&d.bytes);
        if have.len() as u64 > max {
            return Err(format!("{name} is over {}", mib(max)));
        }
        if !d.truncated {
            return Ok(Some(have));
        }
    }
}

/// The package's XML at one version; None when the file changed while it
/// was read.
#[allow(clippy::type_complexity)]
fn read_package(
    h: &dyn Host,
    path: &str,
) -> Result<Option<(Pkg, String, Vec<(String, u64, u32)>)>, String> {
    let view = h.package_read(path, &[], 0, 0)?;
    let sha = view.sha256.clone();
    let list: Vec<(String, u64, u32)> = view
        .parts
        .iter()
        .map(|p| (p.name.clone(), p.size, p.crc32))
        .collect();
    let wanted: Vec<(&str, u64)> = list
        .iter()
        .filter(|(n, _, _)| loads(n))
        .map(|(n, s, _)| (n.as_str(), *s))
        .collect();
    let total: u64 = wanted.iter().map(|(_, s)| *s).sum();
    if total > edit::XML_MAX {
        return Err(format!(
            "{path} has {} of XML: too large to edit here (at most {})",
            mib(total),
            mib(edit::XML_MAX)
        ));
    }
    let mut parts: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut batches: Vec<Vec<&str>> = Vec::new();
    let (mut cur, mut size): (Vec<&str>, u64) = (Vec::new(), 0);
    for (name, s) in &wanted {
        if !cur.is_empty() && (cur.len() >= NAMES_MAX || size + s > u64::from(READ_CAP)) {
            batches.push(std::mem::take(&mut cur));
            size = 0;
        }
        cur.push(name);
        size += s;
    }
    if !cur.is_empty() {
        batches.push(cur);
    }
    let mut read_total: u64 = 0;
    for names in batches {
        let v = h.package_read(path, &names, 0, READ_CAP)?;
        if v.sha256 != sha {
            return Ok(None);
        }
        for (i, name) in names.iter().enumerate() {
            let Some(d) = v.data.get(i).filter(|d| d.name == *name) else {
                return Err(format!("{name} could not be read"));
            };
            let bytes = if d.truncated {
                match read_part(h, path, name, &sha, d.bytes.clone(), edit::XML_MAX)? {
                    Some(b) => b,
                    None => return Ok(None),
                }
            } else {
                d.bytes.clone()
            };
            read_total += bytes.len() as u64;
            if read_total > edit::XML_MAX {
                return Err(format!(
                    "{path} has over {} of XML: too large to edit here",
                    mib(edit::XML_MAX)
                ));
            }
            parts.insert(name.to_string(), bytes);
        }
    }
    let listed = list
        .iter()
        .map(|(n, size, crc)| {
            (
                n.clone(),
                Listed {
                    size: *size,
                    crc: *crc,
                },
            )
        })
        .collect();
    Ok(Some((Pkg::new(listed, parts), sha, list)))
}

/// The package at one version (read again once when it changed meanwhile).
pub fn load(h: &dyn Host, path: &str) -> Result<Loaded, String> {
    for _ in 0..2 {
        let before = stamp_of(h, path);
        let Some((pkg, sha, list)) = read_package(h, path)? else {
            continue;
        };
        let after = stamp_of(h, path);
        if let (Some(a), Some(b)) = (&before, &after) {
            if a == b {
                return Ok(Loaded {
                    pkg,
                    sha,
                    stamp: b.clone(),
                    list,
                });
            }
        }
    }
    Err(format!("{path} keeps changing while it is read"))
}

/// A package from a deck file's bytes (a curated theme).
pub fn pkg_of_zip(bytes: &[u8]) -> Result<Pkg, String> {
    let src = bytes.to_vec();
    let z = zip::Zip::open(&src)?;
    let mut listed = BTreeMap::new();
    let mut parts = BTreeMap::new();
    let mut total = 0u64;
    for e in &z.entries {
        listed.insert(
            e.name.clone(),
            Listed {
                size: e.size,
                crc: e.crc,
            },
        );
        if loads(&e.name) {
            total += e.size;
            if total > edit::XML_MAX {
                return Err("the template's XML is too large to edit here".into());
            }
            parts.insert(e.name.clone(), z.read(&src, &e.name)?);
        }
    }
    Ok(Pkg::new(listed, parts))
}

// ---- pictures and workspace files ----

/// Each SVG's PNG fallback, by the SVG's path, for `Files::fallback`.
type Prepared = BTreeMap<String, (Bytes, Vec<u8>)>;

/// Where the package being edited is read from, for its parts that were
/// not loaded (a chart's workbook a duplicate copies).
enum PartFrom<'a> {
    /// The deck on disk, as long as its sha256 is the one the edit loaded.
    Deck { path: &'a str, sha: String },
    /// A curated theme's bytes, built into the plugin.
    Zip(&'static [u8]),
}

/// Workspace files for the operations, through the host.
struct HostFiles<'a> {
    h: &'a dyn Host,
    prepared: &'a Prepared,
    from: PartFrom<'a>,
}

impl edit::Files for HostFiles<'_> {
    fn stat(&self, path: &str) -> Result<(u64, u64), String> {
        let (size, mtime, dir) = self.h.stat(path)?;
        if dir {
            return Err(format!("{path} is a folder"));
        }
        Ok((size, mtime))
    }
    fn read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
        self.h.read_at(path, offset, cap)
    }
    fn fallback(&self, svg: &str) -> Option<(Bytes, Vec<u8>)> {
        self.prepared.get(svg).cloned()
    }
    fn part(&self, name: &str, cap: u64) -> Result<Vec<u8>, String> {
        match &self.from {
            PartFrom::Deck { path, sha } => {
                match read_part(self.h, path, name, sha, Vec::new(), cap)? {
                    Some(b) => Ok(b),
                    None => Err("the file changed while it was read".into()),
                }
            }
            PartFrom::Zip(bytes) => {
                // The theme's bytes (well under 1 MiB) in the form the zip reader takes.
                let src = bytes.to_vec();
                let z = zip::Zip::open(&src)?;
                let size = z
                    .entries
                    .iter()
                    .find(|e| e.name == name)
                    .map(|e| e.size)
                    .ok_or_else(|| format!("{name} is not in the deck"))?;
                if size > cap {
                    return Err(format!("{name} is over {}", mib(cap)));
                }
                z.read(&src, name)
            }
        }
    }
}

// ---- after the operations ----

/// The edited package reads back: the deck, or why not.
fn self_check(pkg: &Pkg, before: &Deck, applied: &Applied) -> Result<Deck, String> {
    let after = pkg.deck()?;
    for (_, end) in &applied.ends {
        let End::Done(d) = end else { continue };
        match d.made {
            Some(Made::Slide(id)) if !after.slides.iter().any(|s| s.id == id) => {
                return Err(format!("slide {id} is not in it"));
            }
            Some(Made::Shape { slide, id })
                if !after
                    .slides
                    .iter()
                    .any(|s| s.id == slide && s.shapes.iter().any(|sh| sh.id == id)) =>
            {
                return Err(format!("slide {slide} #{id} is not in it"));
            }
            _ => {}
        }
    }
    for s in &after.slides {
        let was_read = before
            .slides
            .iter()
            .any(|b| b.id == s.id && b.unread.is_none());
        if let (Some(why), true) = (&s.unread, was_read) {
            return Err(format!("slide {} no longer reads: {why}", s.id));
        }
    }
    Ok(after)
}

/// What an answer says of the operations.
struct Body {
    text: String,
    /// `1 rename: …` per operation that ran.
    done: Vec<String>,
    /// `2 set_text: …` per operation left out.
    left: Vec<String>,
}

fn body(applied: &Applied, after: &Deck) -> Body {
    let mut b = Body {
        text: String::new(),
        done: Vec::new(),
        left: Vec::new(),
    };
    let mut timelines: Vec<u32> = Vec::new();
    for (i, (name, end)) in applied.ends.iter().enumerate() {
        match end {
            End::Done(d) => {
                let line = queue::cut(&format!("{} {name}: {}", i + 1, d.line));
                b.text.push_str(&format!("  {line}\n"));
                for n in d.notes.iter().take(8) {
                    b.text.push_str(&format!("    note: {}\n", queue::cut(n)));
                }
                b.done.push(line);
                for id in &d.timelines {
                    if !timelines.contains(id) {
                        timelines.push(*id);
                    }
                }
            }
            End::Left(why) => b.left.push(queue::cut(&format!("{} {name}: {why}", i + 1))),
        }
    }
    if !b.left.is_empty() {
        b.text.push_str(
            "Not applied (the file changed since your last look; what a person changed stands):\n",
        );
        for l in &b.left {
            b.text.push_str(&format!("  {l}\n"));
        }
    }
    for id in timelines.iter().take(TIMELINES_MAX) {
        let Some(s) = after.slides.iter().find(|s| s.id == *id) else {
            continue;
        };
        b.text.push_str(&format!("Slide {id}'s timeline now:\n"));
        let lines = read::timeline_lines(s);
        if lines.is_empty() {
            b.text.push_str("  (no animation)\n");
        }
        for l in lines {
            b.text.push_str(&format!("  {l}\n"));
        }
    }
    b
}

/// The operations that ran, for the activity log: `deck_edit: rename ×2,
/// add_slide`.
fn note_of(applied: &Applied, lead: &str) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for (name, end) in &applied.ends {
        if !matches!(end, End::Done(_)) || name == "create" {
            continue;
        }
        match counts.iter_mut().find(|(n, _)| n == name) {
            Some(c) => c.1 += 1,
            None => counts.push((name, 1)),
        }
    }
    let list: Vec<String> = counts
        .iter()
        .map(|(n, k)| {
            if *k == 1 {
                n.to_string()
            } else {
                format!("{n} ×{k}")
            }
        })
        .collect();
    queue::clean(
        &format!("{lead}{}", list.join(", ")),
        queue::NOTE_MAX,
        false,
    )
}

fn package_edit(c: Changes, note: &str) -> PackageEdit {
    let mut e = PackageEdit::new();
    for (n, b) in c.replaced {
        e = match b {
            Bytes::Mem(v) => e.replace(n, v),
            Bytes::File(p) => e.replace_file(n, p),
            Bytes::Output(p) => e.replace_output(n, p),
        };
    }
    for (n, b) in c.added {
        e = match b {
            Bytes::Mem(v) => e.add(n, v),
            Bytes::File(p) => e.add_file(n, p),
            Bytes::Output(p) => e.add_output(n, p),
        };
    }
    for n in c.removed {
        e = e.remove(n);
    }
    e.note(queue::clean(note, queue::NOTE_MAX, false))
}

fn done_count(applied: &Applied) -> usize {
    applied
        .ends
        .iter()
        .filter(|(n, e)| matches!(e, End::Done(_)) && n != "create")
        .count()
}

// ---- looks ----

fn record_look(h: &dyn Host, path: &str, snap: &Snapshot, sha: Option<&str>) -> bool {
    snapshot::record(
        &mut Looks(h),
        h.session().as_deref(),
        path,
        &crate::plugin::key(path),
        snap,
        sha,
        h.now_ms(),
    )
}

/// The look after this session's own write: kept only when the file is
/// still the one written.
fn record_written(h: &dyn Host, path: &str, after: &Deck, new: &str) {
    let Some(stamp) = stamp_of(h, path) else {
        return;
    };
    match h.package_read(path, &[], 0, 0) {
        Ok(v) if v.sha256 == new => {
            record_look(h, path, &Snapshot::of(after, &stamp), Some(new));
        }
        _ => {}
    }
}

// ---- the tool ----

/// `deck_edit {path, ops, dry_run?, undo?}`.
pub fn deck_edit(h: &dyn Host, args: &Value, apply: ApplyFn) -> Answer {
    let path = match tool_path(args) {
        Ok(p) => p,
        Err(e) => return Answer::Error(e),
    };
    settle(h, apply);
    let answer = if args["undo"].as_bool() == Some(true) {
        if args["ops"].as_array().is_some_and(|l| !l.is_empty()) {
            Answer::Error("undo takes no ops: send {path, undo: true} alone".into())
        } else {
            undo(h, &path)
        }
    } else {
        edit_call(h, &path, args, apply)
    };
    // A waiting answer resumes this call: what replays left waits for its
    // final answer.
    if matches!(answer, Answer::Wait { .. }) {
        return answer;
    }
    let head = take_results(h, &path);
    answer.led(&head)
}

fn edit_call(h: &dyn Host, path: &str, args: &Value, apply: ApplyFn) -> Answer {
    let ops = match edit::check_ops(&args["ops"]) {
        Ok(l) => l.clone(),
        Err(e) => return Answer::Error(e),
    };
    let dry = args["dry_run"].as_bool() == Some(true);
    if ops[0]["op"] == "create" {
        return create(h, path, &ops, dry, apply);
    }
    let session = h.session();
    let seen = snapshot::seen(&Looks(h), session.as_deref(), path);
    let Some((seen, seen_sha)) = seen.and_then(|s| {
        let sha = s.sha.clone()?;
        Some((s, sha))
    }) else {
        return Answer::Error(format!(
            "deck_edit changes a deck you have read: call deck_read {{\"path\": \"{path}\"}} first"
        ));
    };
    // An SVG's PNG fallback being made: this call waits for that job and
    // runs again when it ends (`tool_resume`), one SVG per job.
    let prepared = match h.prepare_pictures(&ops) {
        Ok(Prep::Ready(m)) => m,
        Ok(Prep::Wait { job, text }) => return Answer::Wait { job, text },
        Err(e) => return Answer::Error(format!("Nothing was written. {e}")),
    };
    let mut block = String::new();
    for attempt in 0..2 {
        let loaded = match load(h, path) {
            Ok(l) => l,
            Err(e) => return Answer::Error(format!("{block}Nothing was written. {e}")),
        };
        let mut pkg = loaded.pkg;
        let before = match pkg.deck() {
            Ok(d) => d,
            Err(e) => {
                return Answer::Error(format!(
                    "{block}Nothing was written: {path} does not read as a deck ({e})"
                ))
            }
        };
        let now = Snapshot::of(&before, &loaded.stamp);
        let changed = seen_sha != loaded.sha;
        block = if changed {
            snapshot::block(&seen.snap, &now, &ago(h.now_ms(), seen.at)).unwrap_or_default()
        } else {
            String::new()
        };
        // The agent has been told what changed: that is its look now.
        let told = |h: &dyn Host| {
            if !block.is_empty() {
                record_look(h, path, &now, Some(&loaded.sha));
            }
        };
        let files = HostFiles {
            h,
            prepared: &prepared,
            from: PartFrom::Deck {
                path,
                sha: loaded.sha.clone(),
            },
        };
        let applied = {
            let mut cx = edit::Cx::new(&mut pkg, &files, h.now_ms());
            apply(&mut cx, &ops, changed.then_some((&seen.snap, &now)))
        };
        let applied = match applied {
            Ok(a) => a,
            Err(e) => {
                told(h);
                return Answer::Error(format!("{block}Nothing was written. {e}"));
            }
        };
        let after = match self_check(&pkg, &before, &applied) {
            Ok(d) => d,
            Err(e) => {
                told(h);
                return Answer::Error(format!(
                    "{block}Nothing was written (the result did not read back: {e}). This is the plugin's fault, not yours: tell the person."
                ));
            }
        };
        let b = body(&applied, &after);
        let n = done_count(&applied);
        if dry {
            told(h);
            return Answer::Text(format!(
                "{block}Would change (dry run, nothing written): {path}, {}.\n{}",
                queue::changes(n),
                b.text
            ));
        }
        let changes = pkg.changes();
        if changes.is_empty() {
            record_look(h, path, &now, Some(&loaded.sha));
            return Answer::Text(format!(
                "{block}{path}: nothing to write ({} applied).\n{}",
                queue::changes(n),
                b.text
            ));
        }
        let key = crate::plugin::key(path);
        let kept = keep_for_undo(h, path, &key, &pkg, &changes, &loaded.sha);
        let edit = package_edit(changes, &note_of(&applied, "deck_edit: "));
        drop(pkg);
        match h.package_write(path, None, Some(&loaded.sha), &edit) {
            Ok(WriteOutcome::Written(new)) => {
                let undo_line = match kept {
                    Ok(k) => finish_undo(h, path, &key, k, &new, loaded.list),
                    Err(why) => {
                        clear_undo(h, &key);
                        format!("(No undo for this edit: {why}.)\n")
                    }
                };
                record_written(h, path, &after, &new);
                return Answer::Text(format!(
                    "{block}{path}: {} written.\n{}{undo_line}",
                    queue::changes(n),
                    b.text
                ));
            }
            other => {
                if let Ok(k) = &kept {
                    let _ = h.output_remove(&k.dir);
                }
                match other {
                    Ok(WriteOutcome::Changed(_)) if attempt == 0 => continue,
                    Ok(WriteOutcome::Changed(_)) => {
                        told(h);
                        return Answer::Error(format!(
                            "{block}{path}: the file keeps changing; nothing was written. Read it again (deck_read) and send your changes again."
                        ));
                    }
                    Ok(WriteOutcome::Held(by)) => {
                        return queue_held(
                            h,
                            Held {
                                path,
                                ops: &ops,
                                applied: &applied,
                                base: &now,
                                sha: &loaded.sha,
                                by,
                            },
                            &block,
                            &b,
                        );
                    }
                    Err(e) => {
                        told(h);
                        return Answer::Error(format!("{block}Nothing was written. {e}"));
                    }
                    Ok(WriteOutcome::Written(_)) => unreachable!("handled above"),
                }
            }
        }
    }
    Answer::Error(format!(
        "{block}{path}: the file keeps changing; nothing was written."
    ))
}

// ---- create ----

enum Source {
    Theme(&'static themes::Theme),
    Template(String),
}

fn theme_ids() -> String {
    themes::THEMES
        .iter()
        .map(|t| t.id)
        .collect::<Vec<_>>()
        .join(", ")
}

fn template_path(p: &str) -> Result<String, String> {
    let p = p.trim().trim_start_matches("./").to_string();
    let low = p.to_ascii_lowercase();
    if !(low.ends_with(".pptx") || low.ends_with(".potx"))
        || p.starts_with('/')
        || p.split('/').any(|c| c == "..")
    {
        return Err(format!(
            "create: template {} must be a workspace-relative .pptx or .potx",
            crate::timing::label(&p)
        ));
    }
    Ok(p)
}

fn pick_source(h: &dyn Host, op: &Value) -> Result<Source, String> {
    let theme = op["theme"].as_str().filter(|s| !s.trim().is_empty());
    let template = op["template"].as_str().filter(|s| !s.trim().is_empty());
    let find = |t: &str| {
        themes::find(t).map(Source::Theme).ok_or_else(|| {
            format!(
                "create: no theme {}; the themes are {}",
                crate::timing::label(t),
                theme_ids()
            )
        })
    };
    match (theme, template) {
        (Some(_), Some(_)) => Err("create: give theme or template, not both".into()),
        (Some(t), None) => find(t),
        (None, Some(p)) => template_path(p).map(Source::Template),
        (None, None) => {
            let set_template = h
                .setting("template")
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty());
            if let Some(p) = set_template {
                return template_path(&p).map(Source::Template);
            }
            match h
                .setting("theme")
                .and_then(|v| v.as_str().map(str::to_string))
                .and_then(|t| themes::find(&t))
            {
                Some(t) => Ok(Source::Theme(t)),
                None => Err(format!(
                    "create: no theme is set for this workspace: give theme (one of {}) or template (a .pptx or .potx in the workspace), as the person asked or as the deck is for (deck_themes shows them)",
                    theme_ids()
                )),
            }
        }
    }
}

const CT_TEMPLATE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml";
const CT_PRESENTATION: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";

fn create(h: &dyn Host, path: &str, ops: &[Value], dry: bool, apply: ApplyFn) -> Answer {
    if h.stat(path).is_ok() {
        return Answer::Error(format!(
            "{path} exists already: create makes a new file. To change this deck, read it (deck_read) and call deck_edit without create."
        ));
    }
    let source = match pick_source(h, &ops[0]) {
        Ok(s) => s,
        Err(e) => return Answer::Error(e),
    };
    let (mut pkg, from, label, parts) = match &source {
        Source::Theme(t) => match pkg_of_zip(t.pptx) {
            Ok(p) => (
                p,
                format!("output:themes/{}.pptx", t.id),
                format!("the {} theme", t.name),
                PartFrom::Zip(t.pptx),
            ),
            Err(e) => return Answer::Error(format!("Nothing was written. {e}")),
        },
        Source::Template(p) => match load(h, p) {
            Ok(l) => (
                l.pkg,
                p.clone(),
                format!("the template {p}"),
                PartFrom::Deck {
                    path: p.as_str(),
                    sha: l.sha,
                },
            ),
            Err(e) => return Answer::Error(format!("Nothing was written. {p}: {e}")),
        },
    };
    // A template's main part becomes a presentation's, as "Save as .pptx" does.
    if let Ok(ct) = pkg.text(edit::CT_NAME) {
        if ct.contains(CT_TEMPLATE) {
            let new = ct.replace(CT_TEMPLATE, CT_PRESENTATION).into_bytes();
            if let Err(e) = pkg.set(edit::CT_NAME, new) {
                return Answer::Error(format!("Nothing was written. {e}"));
            }
        }
    }
    let before = match pkg.deck() {
        Ok(d) => d,
        Err(e) => {
            return Answer::Error(format!("Nothing was written: {label} does not read ({e})"))
        }
    };
    let prepared = match h.prepare_pictures(ops) {
        Ok(Prep::Ready(m)) => m,
        Ok(Prep::Wait { job, text }) => return Answer::Wait { job, text },
        Err(e) => return Answer::Error(format!("Nothing was written. {e}")),
    };
    let files = HostFiles {
        h,
        prepared: &prepared,
        from: parts,
    };
    let applied = {
        let mut cx = edit::Cx::new(&mut pkg, &files, h.now_ms());
        apply(&mut cx, ops, None)
    };
    let applied = match applied {
        Ok(a) => a,
        Err(e) => return Answer::Error(format!("Nothing was written. {e}")),
    };
    let after = match self_check(&pkg, &before, &applied) {
        Ok(d) => d,
        Err(e) => {
            return Answer::Error(format!(
                "Nothing was written (the result did not read back: {e}). This is the plugin's fault, not yours: tell the person."
            ))
        }
    };
    let b = body(&applied, &after);
    let n = done_count(&applied);
    if dry {
        return Answer::Text(format!(
            "Would make (dry run, nothing written): {path} from {label}, then {}.\n{}",
            queue::changes(n),
            b.text
        ));
    }
    if matches!(source, Source::Theme(_)) {
        h.ensure_themes();
    }
    let edit = package_edit(
        pkg.changes(),
        &note_of(&applied, &format!("deck_edit: a new deck from {label}; ")),
    );
    match h.package_write(path, Some(&from), None, &edit) {
        Ok(WriteOutcome::Written(new)) => {
            record_written(h, path, &after, &new);
            Answer::Text(format!(
                "{path}: a new deck from {label}, {} written.\n{}",
                queue::changes(n),
                b.text
            ))
        }
        Ok(WriteOutcome::Changed(_)) => {
            Answer::Error(format!("{path} exists already: nothing was written."))
        }
        Ok(WriteOutcome::Held(_)) => Answer::Error(format!(
            "{path} is open in PowerPoint: nothing was written."
        )),
        Err(e) => Answer::Error(format!("Nothing was written. {e}")),
    }
}

// ---- undo ----

fn undo_file(key: &str) -> String {
    format!("{}/undo.json", queue::dir(key))
}

fn read_undo(h: &dyn Host, key: &str) -> Option<Undo> {
    h.output_read(&undo_file(key), 0, 4 << 20)
        .ok()
        .and_then(|b| Undo::from_bytes(&b))
}

fn clear_undo(h: &dyn Host, key: &str) {
    if let Some(u) = read_undo(h, key) {
        let _ = h.output_remove(&u.dir);
    }
    let _ = h.output_remove(&undo_file(key));
}

/// The old bytes of every part an edit replaces or removes, kept as output
/// files before the write (one part in memory at a time). Err: why this
/// edit has no undo.
fn keep_for_undo(
    h: &dyn Host,
    path: &str,
    key: &str,
    pkg: &Pkg,
    c: &Changes,
    sha: &str,
) -> Result<Undo, String> {
    let size_of = |name: &str| -> u64 {
        match pkg.before(name) {
            Some(b) => b.len() as u64,
            None => pkg.listed.get(name).map_or(0, |l| l.size),
        }
    };
    let names: Vec<(&str, bool)> = c
        .replaced
        .iter()
        .map(|(n, _)| (n.as_str(), true))
        .chain(c.removed.iter().map(|n| (n.as_str(), false)))
        .collect();
    let total: u64 = names.iter().map(|(n, _)| size_of(n)).sum();
    if total > queue::UNDO_BYTES_MAX {
        return Err(format!(
            "it changed {} of parts, more than the {} an undo keeps",
            mib(total),
            mib(queue::UNDO_BYTES_MAX)
        ));
    }
    if let Some((n, _)) = names
        .iter()
        .find(|(n, _)| size_of(n) > queue::UNDO_PART_MAX)
    {
        return Err(format!(
            "{n} is over {} (too large to keep)",
            mib(queue::UNDO_PART_MAX)
        ));
    }
    let dir = format!("{}/undo-{}", queue::dir(key), h.now_ms());
    let mut u = Undo {
        dir: dir.clone(),
        added: c.added.iter().map(|(n, _)| n.clone()).collect(),
        ..Undo::default()
    };
    for (i, (name, replaced)) in names.iter().enumerate() {
        let bytes = match pkg.before(name) {
            Some(b) => b.to_vec(),
            None => match read_part(h, path, name, sha, Vec::new(), queue::UNDO_PART_MAX) {
                Ok(Some(b)) => b,
                Ok(None) => {
                    let _ = h.output_remove(&dir);
                    return Err("the file changed while it was read".into());
                }
                Err(e) => {
                    let _ = h.output_remove(&dir);
                    return Err(e);
                }
            },
        };
        let file = format!("{dir}/{i}.bin");
        if let Err(e) = h.output_write(&file, &bytes) {
            let _ = h.output_remove(&dir);
            return Err(format!("its parts could not be kept ({e})"));
        }
        let k = Kept {
            part: name.to_string(),
            file,
            size: bytes.len() as u64,
        };
        if *replaced {
            u.replaced.push(k);
        } else {
            u.removed.push(k);
        }
    }
    Ok(u)
}

/// After a write: the undo record kept, the previous one gone. The answer's
/// line about it.
fn finish_undo(
    h: &dyn Host,
    path: &str,
    key: &str,
    mut u: Undo,
    new: &str,
    list: Vec<(String, u64, u32)>,
) -> String {
    let old = read_undo(h, key);
    u.sha = new.to_string();
    u.list = list;
    u.at = h.now_ms();
    if let Err(e) = h.output_write(&undo_file(key), &u.to_bytes()) {
        let _ = h.output_remove(&u.dir);
        if let Some(o) = old {
            let _ = h.output_remove(&o.dir);
        }
        let _ = h.output_remove(&undo_file(key));
        return format!("(No undo for this edit: it could not be kept ({e}).)\n");
    }
    if let Some(o) = old.filter(|o| o.dir != u.dir) {
        let _ = h.output_remove(&o.dir);
    }
    format!(
        "Undo: deck_edit {{\"path\": {}, \"undo\": true}}, while the file stays as it is now.\n",
        json!(path)
    )
}

fn undo(h: &dyn Host, path: &str) -> Answer {
    let key = crate::plugin::key(path);
    let Some(u) = read_undo(h, &key) else {
        return Answer::Error(format!(
            "There is no deck_edit of {path} to undo: only the last one is kept, while the file stays as it left it."
        ));
    };
    let mut edit = PackageEdit::new();
    let (mut mem, mut streamed) = (0u64, 0usize);
    let small = |k: &Kept| {
        let n = k.part.to_ascii_lowercase();
        n == "[content_types].xml" || n == "_rels/.rels" || k.size <= 64 << 10
    };
    let mut part = |k: &Kept, add: bool, mut e: PackageEdit| -> Result<PackageEdit, String> {
        if !small(k) && streamed < queue::STREAMED_MAX {
            streamed += 1;
            return Ok(if add {
                e.add_output(k.part.clone(), k.file.clone())
            } else {
                e.replace_output(k.part.clone(), k.file.clone())
            });
        }
        mem += k.size;
        if mem > UNDO_MEM_MAX {
            return Err("its parts are too large to put back in one write".into());
        }
        let b = h
            .output_read(&k.file, 0, READ_CAP)
            .map_err(|e| format!("a kept part is gone ({e})"))?;
        if b.len() as u64 != k.size {
            return Err("a kept part is not as it was kept".into());
        }
        e = if add {
            e.add(k.part.clone(), b)
        } else {
            e.replace(k.part.clone(), b)
        };
        Ok(e)
    };
    for k in &u.replaced {
        edit = match part(k, false, edit) {
            Ok(e) => e,
            Err(why) => return Answer::Error(format!("Not undone: {why}.")),
        };
    }
    for k in &u.removed {
        edit = match part(k, true, edit) {
            Ok(e) => e,
            Err(why) => return Answer::Error(format!("Not undone: {why}.")),
        };
    }
    for n in &u.added {
        edit = edit.remove(n.clone());
    }
    let edit = edit.note("deck_edit: undo of the last edit");
    match h.package_write(path, None, Some(&u.sha), &edit) {
        Ok(WriteOutcome::Written(new)) => {
            clear_undo(h, &key);
            let mut t = match h.package_read(path, &[], 0, 0) {
                Ok(v) => {
                    let now: Vec<(String, u64, u32)> = v
                        .parts
                        .iter()
                        .map(|p| (p.name.clone(), p.size, p.crc32))
                        .collect();
                    let diff = queue::list_diff(&u.list, &now);
                    if diff.is_empty() {
                        format!(
                            "Undone: all {} parts match the deck before that edit.\n",
                            u.list.len()
                        )
                    } else {
                        format!(
                            "Undone, but these parts differ from the deck before that edit: {}.\n",
                            diff.join(", ")
                        )
                    }
                }
                Err(_) => "Undone.\n".to_string(),
            };
            match load(h, path) {
                Ok(l) if l.sha == new => {
                    if let Ok(d) = l.pkg.deck() {
                        record_look(h, path, &Snapshot::of(&d, &l.stamp), Some(&new));
                    }
                }
                _ => t.push_str("(The file changed right after; read it again.)\n"),
            }
            Answer::Text(t)
        }
        Ok(WriteOutcome::Changed(_)) => Answer::Error(format!(
            "Not undone: {path} changed since that edit, by you or someone else: undoing would overwrite that. Read it (deck_read) and change it back with deck_edit instead."
        )),
        Ok(WriteOutcome::Held(_)) => Answer::Error(format!(
            "Not undone: PowerPoint has {path} open. Close it in PowerPoint first, then undo (an undo is not queued)."
        )),
        Err(e) => Answer::Error(format!("Not undone. {e}")),
    }
}

// ---- the queue while PowerPoint holds a deck ----

fn queue_file(key: &str) -> String {
    format!("{}/queue.json", queue::dir(key))
}

fn base_file(key: &str, n: u64) -> String {
    format!("{}/base-{n}.json", queue::dir(key))
}

fn load_queue(h: &dyn Host, key: &str) -> Queue {
    h.output_read(&queue_file(key), 0, QUEUE_FILE_MAX)
        .map(|b| Queue::from_bytes(&b))
        .unwrap_or_default()
}

/// The queue file and the index, as the queue now is.
fn store_queue(h: &dyn Host, path: &str, key: &str, q: &Queue) -> bool {
    let ok = if q.entries.is_empty() && q.results.is_empty() && q.unfit.is_empty() {
        let _ = h.output_remove(&queue_file(key));
        true
    } else {
        h.output_write(&queue_file(key), &q.to_bytes()).is_ok()
    };
    let index = queue::index_with(&h.state_get(QUEUES), path, q);
    let kept = h.state_keep(QUEUES, &index).is_ok();
    ok && kept
}

fn chip(h: &dyn Host, path: &str, q: &Queue) {
    let data = if !q.entries.is_empty() {
        queue::waiting_chip(q)
    } else if !q.unfit.is_empty() {
        queue::unfit_chip(&q.unfit)
    } else {
        Value::Null
    };
    if let Err(e) = h.status(path, &data) {
        h.log(&format!("pptx: the status above {path} not shown: {e}"));
    }
}

struct Held<'a> {
    path: &'a str,
    ops: &'a [Value],
    applied: &'a Applied,
    base: &'a Snapshot,
    sha: &'a str,
    by: HoldBy,
}

fn queue_held(h: &dyn Host, w: Held, block: &str, b: &Body) -> Answer {
    let path = w.path;
    let who = match w.by {
        HoldBy::Office => "PowerPoint has",
        HoldBy::App => "PowerPoint on the person's own computer has",
    };
    let keep: Vec<bool> = w
        .applied
        .ends
        .iter()
        .map(|(_, e)| matches!(e, End::Done(_)))
        .collect();
    let ops = queue::renumber(w.ops, &keep);
    let refuse = |why: String| {
        record_look(h, path, w.base, Some(w.sha));
        Answer::Error(format!("{block}{who} {path} open, and {why}"))
    };
    if Value::Array(ops.clone()).to_string().len() > edit::OPS_BYTES_MAX {
        return refuse("these changes are too large to queue: nothing was written.".into());
    }
    let key = crate::plugin::key(path);
    let mut q = load_queue(h, &key);
    if q.entries.len() >= queue::ENTRIES_MAX {
        return refuse(format!(
            "{} edits are already waiting for it to close: nothing was written. Wait until the person closes it, or ask them to apply or discard what waits (the line above the deck in Chimaera).",
            queue::ENTRIES_MAX
        ));
    }
    if !queue::room_for(&h.state_get(QUEUES), path) {
        return refuse(format!(
            "{} decks already have edits waiting for PowerPoint: nothing was written. Try again once one of them is closed.",
            queue::DECKS_MAX
        ));
    }
    let Some(base) = w.base.to_bytes() else {
        return refuse("the deck is too large to queue changes for: nothing was written.".into());
    };
    let n = q.next + 1;
    if h.output_write(&base_file(&key, n), &base).is_err() {
        return refuse("its changes could not be queued: nothing was written.".into());
    }
    q.next = n;
    q.entries.push(Entry {
        n,
        session: h.session(),
        at: h.now_ms(),
        ops,
        lines: b
            .done
            .iter()
            .map(|l| l.split_once(' ').map_or(l.as_str(), |(_, r)| r).to_string())
            .collect(),
        applying: None,
    });
    if !store_queue(h, path, &key, &q) {
        q.entries.pop();
        let _ = h.output_remove(&base_file(&key, n));
        store_queue(h, path, &key, &q);
        return refuse("its changes could not be queued: nothing was written.".into());
    }
    if let Err(e) = h.watch_hold(path) {
        h.log(&format!("pptx: no watch on {path}: {e}"));
    }
    chip(h, path, &q);
    record_look(h, path, w.base, Some(w.sha));
    let n = b.done.len();
    Answer::Text(format!(
        "{block}{who} {path} open: {} queued and will be applied when it closes, on top of what is saved then. Do not send {} again.\n{}",
        if n == 1 {
            "1 change is".to_string()
        } else {
            format!("{n} changes are")
        },
        if n == 1 { "it" } else { "them" },
        b.text
    ))
}

/// How one queued entry's replay ended.
enum One {
    Written {
        done: Vec<String>,
        left: Vec<String>,
        /// The file before and after (the same when nothing was written).
        before: Box<Snapshot>,
        after: Box<Snapshot>,
    },
    Held,
    /// The file kept changing, or the queue could not be stored: try later.
    Later,
    Failed(String),
}

fn replay_one(
    h: &dyn Host,
    path: &str,
    key: &str,
    q: &mut Queue,
    base: &Snapshot,
    apply: ApplyFn,
    over_hold: bool,
) -> One {
    let Some(entry) = q.entries.first().cloned() else {
        return One::Later;
    };
    // No agent waits on a replay: a fallback being made leaves the entry
    // queued, and the job's end (or the next settle) replays it.
    let prepared = match h.prepare_pictures(&entry.ops) {
        Ok(Prep::Ready(m)) => m,
        Ok(Prep::Wait { job, .. }) => {
            h.remember_job(&job, path);
            return One::Later;
        }
        Err(e) => return One::Failed(e),
    };
    for attempt in 0..2 {
        let loaded = match load(h, path) {
            Ok(l) => l,
            Err(e) => return One::Failed(e),
        };
        let mut pkg = loaded.pkg;
        let before = match pkg.deck() {
            Ok(d) => d,
            Err(e) => return One::Failed(format!("{path} does not read as a deck ({e})")),
        };
        let now = Snapshot::of(&before, &loaded.stamp);
        let files = HostFiles {
            h,
            prepared: &prepared,
            from: PartFrom::Deck {
                path,
                sha: loaded.sha.clone(),
            },
        };
        let applied = {
            let mut cx = edit::Cx::new(&mut pkg, &files, h.now_ms());
            apply(&mut cx, &entry.ops, Some((base, &now)))
        };
        let applied = match applied {
            Ok(a) => a,
            Err(e) => return One::Failed(e),
        };
        let after = match self_check(&pkg, &before, &applied) {
            Ok(d) => d,
            Err(e) => return One::Failed(format!("the result did not read back: {e}")),
        };
        let b = body(&applied, &after);
        let changes = pkg.changes();
        let after_snap = Box::new(Snapshot::of(&after, &loaded.stamp));
        if changes.is_empty() {
            return One::Written {
                done: b.done,
                left: b.left,
                before: Box::new(now.clone()),
                after: Box::new(now),
            };
        }
        // Marked before the write: a replay stopped between the write and
        // the next store must not run again on top of itself.
        if let Some(e) = q.entries.first_mut() {
            e.applying = Some(loaded.sha.clone());
        }
        if !store_queue(h, path, key, q) {
            return One::Later;
        }
        let edit =
            package_edit(changes, &note_of(&applied, "deck_edit, queued: ")).over_hold(over_hold);
        drop(pkg);
        let out = h.package_write(path, None, Some(&loaded.sha), &edit);
        if !matches!(out, Ok(WriteOutcome::Written(_))) {
            if let Some(e) = q.entries.first_mut() {
                e.applying = None;
            }
            store_queue(h, path, key, q);
        }
        match out {
            Ok(WriteOutcome::Written(_)) => {
                return One::Written {
                    done: b.done,
                    left: b.left,
                    before: Box::new(now),
                    after: after_snap,
                }
            }
            Ok(WriteOutcome::Held(_)) => return One::Held,
            Ok(WriteOutcome::Changed(_)) if attempt == 0 => continue,
            Ok(WriteOutcome::Changed(_)) => return One::Later,
            Err(e) => return One::Failed(e),
        }
    }
    One::Later
}

/// `base` with the changes from `before` to `after` (a replayed entry's own
/// write) taken in: slides and shapes that write changed, added or removed
/// read as it left them, so a later entry does not take them for a
/// person's change.
fn carry(base: &Snapshot, before: &Snapshot, after: &Snapshot) -> Snapshot {
    let mut out = base.clone();
    let find = |s: &Snapshot, id: u32| s.slides.iter().position(|x| x.id == id);
    for b in &before.slides {
        if find(after, b.id).is_none() {
            out.slides.retain(|x| x.id != b.id);
        }
    }
    for a in &after.slides {
        let old = find(before, a.id).map(|i| &before.slides[i]);
        if old == Some(a) {
            continue;
        }
        let Some(at) = find(&out, a.id) else {
            if old.is_none() {
                out.slides.push(a.clone());
            }
            continue;
        };
        let Some(old) = old else { continue };
        let s = &mut out.slides[at];
        if old.hidden != a.hidden {
            s.hidden = a.hidden;
        }
        if old.notes != a.notes {
            s.notes = a.notes;
        }
        if old.transition != a.transition {
            s.transition = a.transition.clone();
        }
        if old.effects != a.effects {
            s.effects = a.effects.clone();
        }
        for o in &old.shapes {
            if !a.shapes.iter().any(|x| x.id == o.id) {
                s.shapes.retain(|x| x.id != o.id);
            }
        }
        for sh in &a.shapes {
            if old.shapes.iter().any(|x| x == sh) {
                continue;
            }
            match s.shapes.iter_mut().find(|x| x.id == sh.id) {
                Some(x) => *x = sh.clone(),
                None => s.shapes.push(sh.clone()),
            }
        }
    }
    out
}

/// What a replay did.
#[derive(Debug, Default, PartialEq)]
pub struct Replayed {
    /// Operations written.
    pub applied: usize,
    /// Operations or entries that no longer fit.
    pub unfit: usize,
    /// Operations still waiting.
    pub waiting: usize,
}

/// Apply a deck's queued edits, oldest first, each against the file as it
/// is now (what the person changed while PowerPoint had it stands).
/// `over_hold`: the person chose Apply now.
pub fn replay(h: &dyn Host, path: &str, apply: ApplyFn, over_hold: bool) -> Replayed {
    let key = crate::plugin::key(path);
    let mut q = load_queue(h, &key);
    let mut r = Replayed::default();
    if q.entries.is_empty() {
        return r;
    }
    let when = if over_hold {
        "when the person chose Apply now in Chimaera"
    } else {
        "when it closed"
    };
    let mut unfit: Vec<String> = Vec::new();
    let drop_first = |q: &mut Queue, why: &str, unfit: &mut Vec<String>| {
        let e = q.entries.remove(0);
        q.tell(e.session.clone(), &queue::dropped_text(path, why, &e.lines));
        unfit.extend(e.lines.iter().cloned());
        let _ = h.output_remove(&base_file(&key, e.n));
        store_queue(h, path, &key, q);
    };
    while let Some(e) = q.entries.first().cloned() {
        if let Some(was) = &e.applying {
            let now = h.package_read(path, &[], 0, 0).map(|v| v.sha256);
            if now.as_ref() != Ok(was) {
                drop_first(
                    &mut q,
                    "may or may not have been applied (the plugin was interrupted while writing): read the deck and check",
                    &mut unfit,
                );
                r.unfit += e.ops.len();
                continue;
            }
        }
        let base = h
            .output_read(&base_file(&key, e.n), 0, snapshot::BYTES_MAX as u32 + 1)
            .ok()
            .and_then(|b| Snapshot::from_bytes(&b));
        let Some(base) = base else {
            drop_first(
                &mut q,
                "could not be applied: their record is gone",
                &mut unfit,
            );
            r.unfit += e.ops.len();
            continue;
        };
        match replay_one(h, path, &key, &mut q, &base, apply, over_hold) {
            One::Written {
                done,
                left,
                before,
                after,
            } => {
                let gone = q.entries.remove(0);
                // What this replay wrote is not a person's change to the
                // entries after it: their bases take it in.
                if before != after {
                    for later in &q.entries {
                        let f = base_file(&key, later.n);
                        let patched = h
                            .output_read(&f, 0, snapshot::BYTES_MAX as u32 + 1)
                            .ok()
                            .and_then(|b| Snapshot::from_bytes(&b))
                            .map(|b| carry(&b, &before, &after))
                            .and_then(|b| b.to_bytes());
                        if let Some(bytes) = patched {
                            let _ = h.output_write(&f, &bytes);
                        }
                    }
                }
                q.tell(
                    gone.session.clone(),
                    &queue::result_text(path, when, &done, &left),
                );
                r.applied += done.len();
                r.unfit += left.len();
                unfit.extend(left);
                // The entry and its result in one store.
                store_queue(h, path, &key, &q);
                let _ = h.output_remove(&base_file(&key, gone.n));
            }
            One::Held => {
                if let Err(e) = h.watch_hold(path) {
                    h.log(&format!("pptx: no watch on {path}: {e}"));
                }
                break;
            }
            One::Later => break,
            One::Failed(why) => {
                drop_first(
                    &mut q,
                    &format!("could not be applied: {}", queue::cut(&why)),
                    &mut unfit,
                );
                r.unfit += e.ops.len();
            }
        }
    }
    if !unfit.is_empty() {
        unfit.truncate(queue::LINES_MAX);
        q.unfit = unfit;
    }
    store_queue(h, path, &key, &q);
    r.waiting = q.waiting();
    chip(h, path, &q);
    r
}

/// Replay what waits for decks PowerPoint no longer holds; watch again the
/// ones it still does (watches do not survive a daemon restart). One state
/// read when nothing waits.
pub fn settle(h: &dyn Host, apply: ApplyFn) {
    for path in queue::waiting_decks(&h.state_get(QUEUES)) {
        match h.held(&path) {
            Ok(None) => {
                replay(h, &path, apply, false);
            }
            Ok(Some(_)) => {
                let _ = h.watch_hold(&path);
            }
            Err(_) => {}
        }
    }
}

/// What replays left for this session about `path`, taken (they start the
/// next answer of any deck tool, once).
pub fn take_results(h: &dyn Host, path: &str) -> String {
    let session = h.session();
    if !queue::has_results(&h.state_get(QUEUES), path, session.as_deref()) {
        return String::new();
    }
    let key = crate::plugin::key(path);
    let mut q = load_queue(h, &key);
    let texts = q.take(session.as_deref());
    store_queue(h, path, &key, &q);
    texts.concat()
}

/// A click on the chip above a deck: `apply`, `discard`, `show`, `dismiss`.
pub fn status_action(
    h: &dyn Host,
    path: &str,
    action: &str,
    apply: ApplyFn,
) -> Result<Option<Value>, String> {
    let key = crate::plugin::key(path);
    let message = |t: String| {
        Ok(Some(
            json!({"message": queue::clean(&t, queue::SHOW_MAX, true)}),
        ))
    };
    match action {
        "apply" => {
            let r = replay(h, path, apply, true);
            let mut t = if r.applied > 0 {
                format!(
                    "Applied {}. PowerPoint still shows the version it opened: close it there without saving, or its next save replaces these changes.",
                    queue::changes(r.applied)
                )
            } else {
                "Nothing was applied.".to_string()
            };
            if r.unfit > 0 {
                t.push_str(&format!(
                    " {} no longer fit (Show lists them).",
                    queue::changes(r.unfit)
                ));
            }
            if r.waiting > 0 {
                t.push_str(&format!(" {} still waiting.", queue::changes(r.waiting)));
            }
            message(t)
        }
        "discard" => {
            let mut q = load_queue(h, &key);
            let n = q.waiting();
            for e in std::mem::take(&mut q.entries) {
                q.tell(
                    e.session.clone(),
                    &queue::dropped_text(
                        path,
                        "were discarded by the person in Chimaera",
                        &e.lines,
                    ),
                );
                let _ = h.output_remove(&base_file(&key, e.n));
            }
            q.unfit.clear();
            store_queue(h, path, &key, &q);
            chip(h, path, &q);
            message(format!("Discarded {}.", queue::changes(n)))
        }
        "show" => message(queue::show_text(path, &load_queue(h, &key))),
        "dismiss" => {
            let mut q = load_queue(h, &key);
            q.unfit.clear();
            store_queue(h, path, &key, &q);
            chip(h, path, &q);
            message("Dismissed.".into())
        }
        other => Err(format!("the status above {path} has no action {other}")),
    }
}

// ---- the tool's definition ----

/// One line per operation, with its arguments: the agent's reference.
/// Kept in one place so it can follow the operations as they are built.
pub const OP_LINES: &str = "\
add_slide {layout, after?, title?, body?, texts?, notes?}: a new slide from a layout of this deck, by its name, with the layout's placeholders (not date, footer or slide number); after: a slide id, \"start\" or \"end\" (default); title fills the title placeholder, body the first body, content or subtitle one; texts: {\"<placeholder idx>\": text}; a text is a string (\\n between paragraphs) or a list of paragraphs, each a string or {\"text\", \"level\"} (level 0 to 8, 0 the first); the answer names the new slide's id and its placeholders' ids.
duplicate_slide {slide, after?}: a copy (right after it by default) with its own notes and a copy of each chart's workbook; pictures are shared; shapes keep their ids and names, so Morph pairs them.
delete_slide {slide}: with its notes, and out of its sections and custom shows; refused while another slide links to it.
move_slide {slide, after}: after a slide id, \"start\" or \"end\".
hide_slide {slide, hidden?}: hidden (default true), or false to show it again.
set_notes {slide, text}: the speaker notes, a text as in add_slide (\"\" clears them).
morph_from {slide, pair?, duration?, after?}: a copy of the slide (right after it by default) with a Morph transition, duration in seconds (default 2); pair: shape ids on the slide to pair by !! names on both slides; shapes that share a name always get them; change the copy in the same call through \"@n/<shape id>\".
set_text {shape, text, para?, from?, cell?}: the shape's text (a text as in add_slide), or only paragraph para (1-based, one paragraph), or a table cell: [row, col] (1-based); paragraph i keeps old paragraph i's formatting (added ones take the last one's); from: the text you read, checked first; a chart's text is refused.
set_box {shape, x?, y?, w?, h?, rot?}: at least one; inches as deck_read prints them, rot in degrees; a shape in a group is refused (move the group).
rename {shape, to}.
delete_shape {shape}: a group with what it holds; the effects that target it go too.
z_order {shape, to}: front, back, forward or backward, within its slide or group.
add_text {slide, box, text, name?, size?, bold?, italic?, color?, align?}: a text box; text as in add_slide; size in points (1 to 400); bold, italic: true or false; color: six hex digits (\"1F4E79\"); align: left, center or right.
add_table {slide, box, rows, header?, name?}: rows: lists of cell texts (50 rows, 20 columns at most; short rows are padded); header (default true) styles the first row as a header.
add_picture {slide, file, box | placeholder, fit?, name?, alt?}: a PNG, JPEG or SVG from the workspace, in a box or in an empty picture, content or body placeholder (\"257/4\"); fit: contain (default, all of it inside) or cover (fills, cropped); alt: alt text; an SVG is stored with a PNG fallback: the PNG beside it with the same name, else one LibreOffice makes (the call waits for it).
replace_picture {shape, file}: a picture's file (or a shape filled with a picture, PNG or JPEG only); place, size, crop, name, animation and Morph pairing stay.
set_transition {slide, transition, from?}: as deck_read prints it (\"fade 0.7s\", \"push dir=u 1s after 3s\", \"morph by-object 1.5s\") or \"none\"; written: fade, fade-black, push, wipe, cut, other:checker and morph; from: the transition you read, checked first.
add_effect {slide, effect, at?}: one effect as a timeline line writes it, its trigger in front (\"click: fly-in from-left #5 ¶2 0.5s\", \"with: fade-in #7\", \"after +0.2s: spin 90° #7 2s\"); at: \"2\" appends to click 2, \"2.1\" inserts before click 2's first effect, \"0\" is the on-load step; no at: a click effect opens a new click at the end, a with or after effect joins the last step; an effect this tool can't write yet (some exits and variants) is refused, saying which it writes.
remove_effect {slide, at, from?}: at: \"step.index\" as keep lines number them (\"2.1\": click 2's first effect, keep effects counted); from: the effect as you read it, checked first.
set_timeline {slide, timeline, from?}: the slide's whole timeline in deck_read's text: = lines are skipped, a transition: line sets the transition, trigger lines stay as they are or are left out; keep lines stay as they are; from: the timeline you read, checked first.";

/// The host offers at most this much of a tool's description
/// (`TOOL_DESCRIPTION_MAX` in Chimaera's plugin runtime); the rest is cut.
pub const DESCRIPTION_MAX: usize = 2 << 10;
/// A tool's input schema over this refuses the plugin (`TOOL_SCHEMA_MAX`).
pub const SCHEMA_MAX: usize = 16 << 10;

/// `deck_edit`'s description: how it works, within what the host offers.
/// Each operation's arguments (`OP_LINES`) ride in the `ops` parameter's
/// description, which the host does not cut.
pub fn description() -> String {
    format!(
        "CHANGE an existing .pptx IN PLACE: use this for a deck that exists, not python-pptx (which cannot write animation or SVG pictures, and can write over a deck open in PowerPoint). Call deck_read on the deck first: deck_edit refuses a deck you have not read. A slide is its id as deck_read prints it (257), a shape \"<slide id>/<shape id>\" (\"257/5\"; name and cid beside it are checks), and what an earlier operation of the same call made \"@2\" (\"@2/3\": shape 3 on the slide operation 2 made). Boxes are {{x, y, w, h}} in inches. Each operation is a small change; the rest of the file stays byte for byte, and the person can keep working on it in PowerPoint. The answer names every new id and prints the timeline of each slide whose animation changed. When the file changed since your last look, the answer starts with what changed: the person's changes stay, an operation whose target they changed is left out and says so, the others apply. While PowerPoint has the deck open, the changes queue and apply when it closes, on top of what was saved then (the answer says so: do not send them again). dry_run: true says what would change and writes nothing. undo: true (no ops) takes back this deck's last deck_edit while the file is as it left it. A first operation {{\"op\": \"create\", \"theme\": \"<id>\"}} or {{\"op\": \"create\", \"template\": \"<workspace .pptx or .potx>\"}} makes a new deck at path (the workspace's template or theme when neither is given; themes: {}); the operations after it fill it. Operations: {}. Each one's arguments are in the description of ops.",
        theme_ids(),
        edit::OPS.join(", ")
    )
}

pub fn schema() -> Value {
    json!({"type": "object", "properties": {
        "path": {"type": "string", "description": "The .pptx file, workspace-relative"},
        "ops": {"type": "array", "items": {"type": "object"}, "description": format!("The operations, in order (64 at most), each {{\"op\": \"<name>\", …}}, like {{\"op\": \"set_text\", \"shape\": \"257/5\", \"text\": \"…\"}}:\n{OP_LINES}")},
        "dry_run": {"type": "boolean", "description": "Say what would change; write nothing"},
        "undo": {"type": "boolean", "description": "Take back this deck's last deck_edit (no ops)"},
    }, "required": ["path"]})
}

#[cfg(test)]
mod tests {
    //! The whole flow on a fake host: packages in memory with a made-up
    //! sha256 that changes on every write, an output folder, state, a clock,
    //! holds, and the chips published. The operations are stand-ins
    //! (`fake_apply`) under real operation names, so these tests do not
    //! depend on the operation lanes.
    use super::*;
    use crate::edit::testkit::corpus;
    use chimaera_plugin_api::{PartBytes, PartInfo, PartSource};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeSet;

    const PATH: &str = "talk.pptx";
    const SLIDE: &str = "ppt/slides/slide1.xml";

    #[derive(Clone)]
    struct File {
        parts: Vec<(String, Vec<u8>)>,
        sha: String,
        mtime: u64,
    }

    #[derive(Default)]
    struct Fake {
        files: RefCell<BTreeMap<String, File>>,
        output: RefCell<BTreeMap<String, Vec<u8>>>,
        state: RefCell<BTreeMap<String, Value>>,
        held: RefCell<BTreeSet<String>>,
        chips: RefCell<Vec<(String, Value)>>,
        watched: RefCell<Vec<String>>,
        /// Writes that find the file saved by someone else first.
        tamper: Cell<usize>,
        writes: Cell<usize>,
        over_hold: Cell<usize>,
        clock: Cell<u64>,
        seq: Cell<u64>,
        session: RefCell<Option<String>>,
        notes: RefCell<Vec<String>>,
        settings: RefCell<BTreeMap<String, Value>>,
        /// Workspace files beside the decks: bytes and mtime.
        ws: RefCell<BTreeMap<String, (Vec<u8>, u64)>>,
        /// Picture jobs started (each makes one SVG's PNG fallback).
        jobs: RefCell<Vec<String>>,
        /// Jobs a queued replay waits for, with their deck.
        remembered: RefCell<Vec<(String, String)>>,
    }

    fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let src = bytes.to_vec();
        let z = zip::Zip::open(&src).unwrap();
        z.entries
            .iter()
            .map(|e| (e.name.clone(), z.read(&src, &e.name).unwrap()))
            .collect()
    }

    impl Fake {
        fn new() -> Fake {
            let f = Fake::default();
            f.clock.set(1_000_000);
            *f.session.borrow_mut() = Some("A".into());
            f
        }
        fn next_sha(&self) -> (String, u64) {
            let n = self.seq.get() + 1;
            self.seq.set(n);
            (format!("{n:064x}"), n)
        }
        fn put(&self, path: &str, parts: Vec<(String, Vec<u8>)>) {
            let (sha, mtime) = self.next_sha();
            self.files
                .borrow_mut()
                .insert(path.into(), File { parts, sha, mtime });
        }
        fn deck(&self) {
            self.put(PATH, unzip(&corpus("paragraphs")));
        }
        fn sha(&self, path: &str) -> String {
            self.files.borrow()[path].sha.clone()
        }
        fn parts(&self, path: &str) -> BTreeMap<String, Vec<u8>> {
            self.files.borrow()[path].parts.iter().cloned().collect()
        }
        fn part(&self, name: &str) -> String {
            String::from_utf8(self.parts(PATH)[name].clone()).unwrap()
        }
        /// The file saved again, as it was.
        fn bump(&self, path: &str) {
            let (sha, mtime) = self.next_sha();
            if let Some(f) = self.files.borrow_mut().get_mut(path) {
                f.sha = sha;
                f.mtime = mtime;
            }
        }
        /// A person's edit, saved: `from` replaced by `to` in a part.
        fn person(&self, name: &str, from: &str, to: &str) {
            {
                let mut files = self.files.borrow_mut();
                let f = files.get_mut(PATH).unwrap();
                let p = f.parts.iter_mut().find(|(n, _)| n == name).unwrap();
                let text = String::from_utf8(p.1.clone()).unwrap();
                assert!(text.contains(from), "{from}");
                p.1 = text.replacen(from, to, 1).into_bytes();
            }
            self.bump(PATH);
        }
        /// A workspace file written (again): a new mtime.
        fn file(&self, path: &str, bytes: &[u8]) {
            let (_, mtime) = self.next_sha();
            self.ws
                .borrow_mut()
                .insert(path.into(), (bytes.to_vec(), mtime));
        }
        fn last_chip(&self) -> Value {
            self.chips
                .borrow()
                .last()
                .map(|(_, v)| v.clone())
                .unwrap_or(Value::Null)
        }
    }

    impl Host for Fake {
        fn session(&self) -> Option<String> {
            self.session.borrow().clone()
        }
        fn now_ms(&self) -> u64 {
            self.clock.set(self.clock.get() + 1);
            self.clock.get()
        }
        fn log(&self, _: &str) {}
        fn stat(&self, path: &str) -> Result<(u64, u64, bool), String> {
            if let Some((b, mtime)) = self.ws.borrow().get(path) {
                return Ok((b.len() as u64, *mtime, false));
            }
            let files = self.files.borrow();
            let f = files.get(path).ok_or(format!("{path}: no such file"))?;
            let size = f.parts.iter().map(|(_, b)| b.len() as u64).sum();
            Ok((size, f.mtime, false))
        }
        fn read_at(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
            let ws = self.ws.borrow();
            let (b, _) = ws.get(path).ok_or(format!("{path}: no such file"))?;
            let from = (offset as usize).min(b.len());
            Ok(b[from..(from + cap as usize).min(b.len())].to_vec())
        }
        fn package_read(
            &self,
            path: &str,
            names: &[&str],
            offset: u64,
            cap: u32,
        ) -> Result<PackageView, String> {
            let files = self.files.borrow();
            let f = files.get(path).ok_or(format!("{path}: no such file"))?;
            assert!(names.len() <= NAMES_MAX);
            let mut left = cap.min(8 << 20) as usize;
            let mut data = Vec::new();
            for (i, n) in names.iter().enumerate() {
                let (_, b) = f
                    .parts
                    .iter()
                    .find(|(p, _)| p == n)
                    .ok_or(format!("{n}: no such part"))?;
                let from = if i == 0 { offset as usize } else { 0 };
                let avail = b.len().saturating_sub(from);
                let take = avail.min(left);
                left -= take;
                data.push(PartBytes {
                    name: n.to_string(),
                    offset: from as u64,
                    bytes: b[from.min(b.len())..from.min(b.len()) + take].to_vec(),
                    truncated: take < avail,
                });
            }
            Ok(PackageView {
                sha256: f.sha.clone(),
                size: f.parts.iter().map(|(_, b)| b.len() as u64).sum(),
                parts: f
                    .parts
                    .iter()
                    .map(|(n, b)| PartInfo {
                        name: n.clone(),
                        size: b.len() as u64,
                        crc32: zip::crc32(b),
                    })
                    .collect(),
                data,
            })
        }
        fn package_write(
            &self,
            target: &str,
            source: Option<&str>,
            expect: Option<&str>,
            edit: &PackageEdit,
        ) -> Result<WriteOutcome, String> {
            if self.held.borrow().contains(target) && !edit.over_hold {
                return Ok(WriteOutcome::Held(HoldBy::Office));
            }
            let mut parts = match source {
                Some(src) => {
                    if self.files.borrow().contains_key(target) {
                        return Ok(WriteOutcome::Changed(None));
                    }
                    match src.strip_prefix("output:") {
                        Some(o) => unzip(
                            self.output
                                .borrow()
                                .get(o)
                                .ok_or(format!("{src}: no such file"))?,
                        ),
                        None => self.files.borrow()[src].parts.clone(),
                    }
                }
                None => {
                    if self.tamper.get() > 0 {
                        self.tamper.set(self.tamper.get() - 1);
                        self.bump(target);
                    }
                    let files = self.files.borrow();
                    let Some(f) = files.get(target) else {
                        return Ok(WriteOutcome::Changed(None));
                    };
                    if Some(f.sha.as_str()) != expect {
                        return Ok(WriteOutcome::Changed(Some(f.sha.clone())));
                    }
                    f.parts.clone()
                }
            };
            let bytes_of = |s: &PartSource| -> Result<Vec<u8>, String> {
                match s {
                    PartSource::Bytes(v) => Ok(v.clone()),
                    PartSource::Output(p) => self
                        .output
                        .borrow()
                        .get(p.trim_start_matches("output:"))
                        .cloned()
                        .ok_or(format!("{p}: no such output file")),
                    PartSource::File(p) => self
                        .ws
                        .borrow()
                        .get(p)
                        .map(|(b, _)| b.clone())
                        .ok_or(format!("{p}: no such workspace file")),
                }
            };
            for w in &edit.replace {
                let i = parts
                    .iter()
                    .position(|(n, _)| *n == w.name)
                    .ok_or(format!("replace {}: not in the package", w.name))?;
                parts[i].1 = bytes_of(&w.source)?;
            }
            for w in &edit.add {
                if parts.iter().any(|(n, _)| *n == w.name) {
                    return Err(format!("add {}: in the package already", w.name));
                }
                parts.push((w.name.clone(), bytes_of(&w.source)?));
            }
            for n in &edit.remove {
                let i = parts
                    .iter()
                    .position(|(p, _)| p == n)
                    .ok_or(format!("remove {n}: not in the package"))?;
                parts.remove(i);
            }
            if let Some(n) = &edit.note {
                assert!(n.chars().count() <= 200);
                self.notes.borrow_mut().push(n.clone());
            }
            self.writes.set(self.writes.get() + 1);
            if edit.over_hold {
                self.over_hold.set(self.over_hold.get() + 1);
            }
            self.put(target, parts);
            Ok(WriteOutcome::Written(self.sha(target)))
        }
        fn held(&self, path: &str) -> Result<Option<HoldBy>, String> {
            Ok(self.held.borrow().contains(path).then_some(HoldBy::Office))
        }
        fn watch_hold(&self, path: &str) -> Result<(), String> {
            if !self.held.borrow().contains(path) {
                return Err(format!("{path} is not held"));
            }
            self.watched.borrow_mut().push(path.into());
            Ok(())
        }
        fn status(&self, path: &str, data: &Value) -> Result<(), String> {
            if let Some(t) = data["text"].as_str() {
                assert!(t.chars().count() <= 120 && !t.chars().any(char::is_control));
            }
            self.chips.borrow_mut().push((path.into(), data.clone()));
            Ok(())
        }
        fn output_read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
            let out = self.output.borrow();
            let b = out.get(path).ok_or(format!("{path}: no such file"))?;
            let from = (offset as usize).min(b.len());
            Ok(b[from..(from + cap as usize).min(b.len())].to_vec())
        }
        fn output_write(&self, path: &str, bytes: &[u8]) -> Result<(), String> {
            assert!(bytes.len() <= 8 << 20);
            self.output.borrow_mut().insert(path.into(), bytes.to_vec());
            Ok(())
        }
        fn output_remove(&self, path: &str) -> Result<(), String> {
            let under = format!("{path}/");
            self.output
                .borrow_mut()
                .retain(|k, _| k != path && !k.starts_with(&under));
            Ok(())
        }
        fn output_list(&self, dir: &str) -> Vec<String> {
            let under = format!("{dir}/");
            let mut names: Vec<String> = self
                .output
                .borrow()
                .keys()
                .filter_map(|k| k.strip_prefix(&under))
                .map(|r| r.split('/').next().unwrap_or(r).to_string())
                .collect();
            names.dedup();
            names
        }
        fn state_get(&self, key: &str) -> Value {
            self.state.borrow().get(key).cloned().unwrap_or(Value::Null)
        }
        fn state_keep(&self, key: &str, value: &Value) -> Result<(), String> {
            assert!(value.to_string().len() < 64 << 10);
            self.state.borrow_mut().insert(key.into(), value.clone());
            Ok(())
        }
        fn setting(&self, key: &str) -> Option<Value> {
            self.settings.borrow().get(key).cloned()
        }
        fn ensure_themes(&self) {
            for t in themes::THEMES {
                self.output
                    .borrow_mut()
                    .insert(format!("themes/{}.pptx", t.id), t.pptx.to_vec());
            }
        }
        /// As `picture::host::prepare` does, with LibreOffice's job made
        /// up: an SVG with no PNG made for this exact file starts a job
        /// (one per call), and the PNG is there when it ends.
        fn prepare_pictures(&self, ops: &[Value]) -> Result<Prep, String> {
            use crate::picture::host::{cache_key, made_path, svgs};
            let mut ready = BTreeMap::new();
            for svg in svgs(ops) {
                let Some((size, mtime)) = self
                    .ws
                    .borrow()
                    .get(&svg)
                    .map(|(b, m)| (b.len() as u64, *m))
                else {
                    continue;
                };
                let made = made_path(&cache_key(&svg, size, mtime), &svg);
                if let Some(b) = self.output.borrow().get(&made) {
                    ready.insert(svg, (Bytes::Output(made.clone()), b.clone()));
                    continue;
                }
                let job = format!("job-{}", self.jobs.borrow().len() + 1);
                self.jobs.borrow_mut().push(job.clone());
                self.output.borrow_mut().insert(made, png(40, 30));
                return Ok(Prep::Wait {
                    job,
                    text: format!("Making a PNG of {svg}"),
                });
            }
            Ok(Prep::Ready(ready))
        }
        fn remember_job(&self, job: &str, path: &str) {
            self.remembered.borrow_mut().push((job.into(), path.into()));
        }
    }

    /// A PNG of `w`×`h` pixels.
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = ::png::Encoder::new(&mut out, w, h);
            enc.set_color(::png::ColorType::Rgb);
            enc.set_depth(::png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(&vec![0x5a; (w * h * 3) as usize])
                .unwrap();
        }
        out
    }

    /// Stand-ins under real operation names: `rename` renames (and is left
    /// out when the shape was renamed since the agent's look), `add_text`
    /// adds a part `name` with `text`, `delete_slide` removes a part `name`,
    /// `hide_slide` changes nothing, `duplicate_slide` claims a slide that
    /// is not there, `z_order` fails.
    fn fake_apply(
        cx: &mut edit::Cx<'_>,
        ops: &[Value],
        changed: Option<(&Snapshot, &Snapshot)>,
    ) -> Result<Applied, String> {
        let mut out = Applied::default();
        for (i, op) in ops.iter().enumerate() {
            let name = op["op"].as_str().unwrap_or("").to_string();
            let bad = |f: edit::Fail| f.text().to_string();
            let end = match name.as_str() {
                "create" => End::Done(edit::Done::line("a new deck")),
                "rename" => {
                    let r = cx.shape_arg(op, "shape").map_err(bad)?;
                    let name_in = |s: &Snapshot| {
                        s.slides
                            .iter()
                            .find(|x| x.id == r.slide)
                            .and_then(|x| x.shapes.iter().find(|sh| sh.id == r.id))
                            .map(|sh| sh.name.clone())
                    };
                    if changed.is_some_and(|(seen, now)| name_in(seen) != name_in(now)) {
                        End::Left(format!(
                            "slide {} #{}: it was renamed since your last look",
                            r.slide, r.id
                        ))
                    } else {
                        let (at, xml) = cx.slide_xml(r.slide).map_err(bad)?;
                        let s = edit::shape_at(&at.part, &xml, &r).map_err(bad)?;
                        let from =
                            s.range.start + xml[s.range.clone()].find("name=\"").unwrap() + 6;
                        let to = from + xml[from..].find('"').unwrap();
                        let new = edit::splice(
                            &xml,
                            vec![edit::Splice::new(
                                from..to,
                                edit::esc_attr(op["to"].as_str().unwrap()),
                            )],
                        )?;
                        cx.pkg.set(&at.part, new.into_bytes())?;
                        End::Done(edit::Done {
                            line: format!("slide {} #{} renamed to {}", r.slide, r.id, op["to"]),
                            timelines: vec![r.slide],
                            ..edit::Done::default()
                        })
                    }
                }
                "add_text" => {
                    cx.pkg.add(
                        op["name"].as_str().unwrap(),
                        Bytes::Mem(op["text"].as_str().unwrap().as_bytes().to_vec()),
                    )?;
                    End::Done(edit::Done::line("a part added"))
                }
                "delete_slide" => {
                    cx.pkg.remove(op["name"].as_str().unwrap())?;
                    End::Done(edit::Done::line("a part removed"))
                }
                "hide_slide" => End::Done(edit::Done::line("nothing")),
                "duplicate_slide" => End::Done(edit::Done {
                    line: "slide 9999 added".into(),
                    made: Some(Made::Slide(9999)),
                    ..edit::Done::default()
                }),
                "z_order" => return Err(format!("operation {} (z_order): it fails", i + 1)),
                other => return Err(format!("{other}: no stand-in")),
            };
            cx.made.push(match &end {
                End::Done(d) => d.made,
                End::Left(_) => None,
            });
            out.ends.push((name, end));
        }
        Ok(out)
    }

    fn run(f: &Fake, args: Value) -> Answer {
        deck_edit(f, &args, &fake_apply)
    }

    fn rename(shape: &str, to: &str) -> Value {
        json!({"op": "rename", "shape": shape, "to": to})
    }

    fn ok(a: Answer) -> String {
        match a {
            Answer::Text(t) => t,
            other => panic!("not a text answer: {other:?}"),
        }
    }

    fn err(a: Answer) -> String {
        match a {
            Answer::Error(t) => t,
            other => panic!("not an error: {other:?}"),
        }
    }

    /// What deck_read's look records.
    fn read_deck(f: &Fake, path: &str) {
        let l = load(f, path).unwrap();
        let d = l.pkg.deck().unwrap();
        assert!(record_look(
            f,
            path,
            &Snapshot::of(&d, &l.stamp),
            Some(&l.sha)
        ));
    }

    fn seen_sha(f: &Fake, path: &str) -> Option<String> {
        snapshot::seen(&Looks(f), Some("A"), path).and_then(|s| s.sha)
    }

    #[test]
    fn a_write_lands_and_the_look_moves() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Heading")]}),
        ));
        assert!(
            t.starts_with(
                "talk.pptx: 1 change written.\n  1 rename: slide 256 #2 renamed to \"Heading\"\n"
            ),
            "{t}"
        );
        assert!(t.contains("Slide 256's timeline now:"), "{t}");
        assert!(
            t.ends_with("Undo: deck_edit {\"path\": \"talk.pptx\", \"undo\": true}, while the file stays as it is now.\n"),
            "{t}"
        );
        assert!(f.part(SLIDE).contains("name=\"Heading\""));
        assert_eq!(seen_sha(&f, PATH), Some(f.sha(PATH)));
        assert_eq!(f.notes.borrow().as_slice(), ["deck_edit: rename"]);
        // The next edit starts from that look: no change block.
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "Text"), rename("256/2", "H2")]}),
        ));
        assert!(t.starts_with("talk.pptx: 2 changes written."), "{t}");
        assert_eq!(f.notes.borrow()[1], "deck_edit: rename ×2");
        assert_eq!(f.writes.get(), 2);
    }

    #[test]
    fn no_look_no_edit() {
        let f = Fake::new();
        f.deck();
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "X")]}),
        ));
        assert!(
            e.contains("call deck_read {\"path\": \"talk.pptx\"} first"),
            "{e}"
        );
        // A look from before looks kept the file's sha is not enough.
        let l = load(&f, PATH).unwrap();
        record_look(
            &f,
            PATH,
            &Snapshot::of(&l.pkg.deck().unwrap(), &l.stamp),
            None,
        );
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "X")]}),
        ));
        assert!(e.contains("call deck_read"), "{e}");
        // Nor is another session's.
        read_deck(&f, PATH);
        *f.session.borrow_mut() = Some("B".into());
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "X")]}),
        ));
        assert!(e.contains("call deck_read"), "{e}");
        assert_eq!(f.writes.get(), 0);
    }

    #[test]
    fn a_persons_change_is_reported_kept_and_wins() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.person(SLIDE, "name=\"Title\"", "name=\"Mine\"");
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Agent"), rename("256/3", "Body2")]}),
        ));
        assert!(t.starts_with("Changed since your last look"), "{t}");
        assert!(t.contains("slide 256 #2 \"Mine\""), "{t}");
        assert!(t.contains("talk.pptx: 1 change written."), "{t}");
        assert!(t.contains("Not applied (the file changed since your last look; what a person changed stands):\n  1 rename: slide 256 #2: it was renamed since your last look\n"), "{t}");
        let xml = f.part(SLIDE);
        assert!(
            xml.contains("name=\"Mine\"")
                && xml.contains("name=\"Body2\"")
                && !xml.contains("Agent")
        );
        // Told once: the next answer has no block.
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "B3")]}),
        ));
        assert!(!t.contains("Changed since"), "{t}");
    }

    #[test]
    fn a_failed_or_unreadable_edit_writes_nothing() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "X"), {"op": "z_order"}]}),
        ));
        assert!(
            e.starts_with("Nothing was written. operation 2 (z_order): it fails"),
            "{e}"
        );
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [{"op": "duplicate_slide"}]}),
        ));
        assert!(
            e.contains(
                "Nothing was written (the result did not read back: slide 9999 is not in it)"
            ),
            "{e}"
        );
        let e = err(run(&f, json!({"path": PATH, "ops": [{"op": "nope"}]})));
        assert!(e.contains("is not an operation"), "{e}");
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [{"op": "hide_slide"}]}),
        ));
        assert!(t.starts_with("talk.pptx: nothing to write"), "{t}");
        assert_eq!(f.writes.get(), 0);
    }

    #[test]
    fn a_save_between_read_and_write_is_read_again_once() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.tamper.set(1);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "X")]}),
        ));
        assert!(
            t.contains("1 change written") && !t.contains("Changed since"),
            "{t}"
        );
        assert_eq!(f.writes.get(), 1);
        read_deck(&f, PATH);
        f.tamper.set(2);
        let before = f.parts(PATH);
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Y")]}),
        ));
        assert!(
            e.contains("the file keeps changing; nothing was written"),
            "{e}"
        );
        assert_eq!((f.writes.get(), f.parts(PATH)), (1, before));
    }

    #[test]
    fn a_dry_run_writes_nothing_and_keeps_the_look() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let at = snapshot::seen(&Looks(&f), Some("A"), PATH).unwrap().at;
        let t = ok(run(
            &f,
            json!({"path": PATH, "dry_run": true, "ops": [rename("256/2", "X")]}),
        ));
        assert!(
            t.starts_with(
                "Would change (dry run, nothing written): talk.pptx, 1 change.\n  1 rename:"
            ),
            "{t}"
        );
        assert_eq!(f.writes.get(), 0);
        assert!(f.part(SLIDE).contains("name=\"Title\""));
        assert_eq!(snapshot::seen(&Looks(&f), Some("A"), PATH).unwrap().at, at);
        // With a change block shown, the look moves (the agent was told).
        f.person(SLIDE, "name=\"Body\"", "name=\"Mine\"");
        let t = ok(run(
            &f,
            json!({"path": PATH, "dry_run": true, "ops": [rename("256/2", "X")]}),
        ));
        assert!(t.starts_with("Changed since"), "{t}");
        assert_eq!(seen_sha(&f, PATH), Some(f.sha(PATH)));
    }

    /// A held deck with one rename of `shape` queued.
    fn queued(f: &Fake, shape: &str, to: &str) -> String {
        f.held.borrow_mut().insert(PATH.into());
        ok(run(f, json!({"path": PATH, "ops": [rename(shape, to)]})))
    }

    #[test]
    fn a_held_deck_queues_and_replays_on_top_of_what_was_saved() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let t = queued(&f, "256/3", "Queued");
        assert!(t.starts_with("PowerPoint has talk.pptx open: 1 change is queued and will be applied when it closes, on top of what is saved then. Do not send it again.\n  1 rename:"), "{t}");
        assert_eq!(f.writes.get(), 0);
        assert_eq!(
            f.last_chip()["text"],
            "1 change waiting until PowerPoint closes"
        );
        assert_eq!(f.last_chip()["actions"][0]["id"], "apply");
        assert!(f.last_chip()["detail"].as_str().unwrap().contains("rename"));
        assert_eq!(f.watched.borrow().as_slice(), [PATH]);
        assert_eq!(queue::waiting_decks(&f.state_get(QUEUES)), [PATH]);
        // While it is open the person changes another shape and saves.
        f.person(SLIDE, "name=\"Title\"", "name=\"Person\"");
        // A deck tool while it is still held: nothing applies, the watch is
        // asked for again (watches do not survive a restart).
        settle(&f, &fake_apply);
        assert_eq!((f.writes.get(), f.watched.borrow().len()), (0, 2));
        // PowerPoint closes it.
        f.held.borrow_mut().clear();
        let r = replay(&f, PATH, &fake_apply, false);
        assert_eq!((r.applied, r.unfit, r.waiting), (1, 0, 0));
        let xml = f.part(SLIDE);
        assert!(xml.contains("name=\"Person\"") && xml.contains("name=\"Queued\""));
        assert_eq!(f.over_hold.get(), 0);
        assert!(f.last_chip().is_null());
        // A replay does not move the look: the next read reports both changes.
        assert_ne!(seen_sha(&f, PATH), Some(f.sha(PATH)));
        // Its session's next deck tool answer starts with the result, once.
        let res = take_results(&f, PATH);
        assert!(res.starts_with("While PowerPoint had talk.pptx open, your queued changes were applied when it closed:\n  1 rename: slide 256 #3"), "{res}");
        assert_eq!(take_results(&f, PATH), "");
        // Never twice: a second hold-ended or settle does nothing.
        assert_eq!(replay(&f, PATH, &fake_apply, false), Replayed::default());
        settle(&f, &fake_apply);
        assert_eq!(f.writes.get(), 1);
        assert!(queue::waiting_decks(&f.state_get(QUEUES)).is_empty());
        assert!(f.output.borrow().keys().all(|k| !k.contains("/base-")));
    }

    #[test]
    fn a_queued_change_whose_target_the_person_changed_is_left_out() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        queued(&f, "256/2", "Agent");
        f.person(SLIDE, "name=\"Title\"", "name=\"Mine\"");
        f.held.borrow_mut().clear();
        // The agent's next call, on any deck tool, settles first.
        read_deck(&f, PATH);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "B")]}),
        ));
        assert!(t.starts_with("While PowerPoint had talk.pptx open, none of your queued changes could be applied when it closed:\nNot applied (what the person changed while it was open stands):\n  1 rename: slide 256 #2: it was renamed since your last look\n"), "{t}");
        assert!(t.contains("talk.pptx: 1 change written."), "{t}");
        assert!(f.part(SLIDE).contains("name=\"Mine\""));
        // The chip says what no longer fits until the person dismisses it.
        let chips = f.chips.borrow().clone();
        let unfit = chips.iter().rev().find(|(_, v)| !v.is_null()).unwrap();
        assert_eq!(unfit.1["text"], "1 queued change no longer fits");
        assert_eq!(unfit.1["actions"][1]["id"], "dismiss");
        let m = status_action(&f, PATH, "show", &fake_apply)
            .unwrap()
            .unwrap();
        assert!(
            m["message"].as_str().unwrap().contains("No longer fit"),
            "{m}"
        );
        status_action(&f, PATH, "dismiss", &fake_apply).unwrap();
        assert!(f.last_chip().is_null());
        assert!(f.state_get(QUEUES).as_object().unwrap().is_empty());
    }

    #[test]
    fn an_entry_caught_mid_write_is_never_applied_twice() {
        let set_applying = |f: &Fake, sha: String| {
            let key = crate::plugin::key(PATH);
            let mut q = load_queue(f, &key);
            q.entries[0].applying = Some(sha);
            assert!(store_queue(f, PATH, &key, &q));
        };
        // The sha moved since the mark: it may have landed. Dropped, said.
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        queued(&f, "256/3", "Q");
        set_applying(&f, "f".repeat(64));
        f.held.borrow_mut().clear();
        settle(&f, &fake_apply);
        assert_eq!(f.writes.get(), 0);
        let res = take_results(&f, PATH);
        assert!(res.contains("may or may not have been applied (the plugin was interrupted while writing): read the deck and check"), "{res}");
        assert!(queue::waiting_decks(&f.state_get(QUEUES)).is_empty());
        // Still the sha it marked: the write did not land. Replayed.
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        queued(&f, "256/3", "Q");
        set_applying(&f, f.sha(PATH));
        f.held.borrow_mut().clear();
        settle(&f, &fake_apply);
        assert_eq!(f.writes.get(), 1);
        assert!(f.part(SLIDE).contains("name=\"Q\""));
    }

    #[test]
    fn the_chip_applies_discards_and_shows() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        queued(&f, "256/3", "Q");
        let m = status_action(&f, PATH, "show", &fake_apply)
            .unwrap()
            .unwrap();
        let m = m["message"].as_str().unwrap();
        assert!(
            m.starts_with("Waiting until PowerPoint closes talk.pptx:\nrename: slide 256 #3"),
            "{m}"
        );
        // Apply now writes over the hold.
        let m = status_action(&f, PATH, "apply", &fake_apply)
            .unwrap()
            .unwrap();
        assert!(m["message"].as_str().unwrap().starts_with("Applied 1 change. PowerPoint still shows the version it opened: close it there without saving, or its next save replaces these changes."), "{m}");
        assert_eq!((f.writes.get(), f.over_hold.get()), (1, 1));
        assert!(f.last_chip().is_null());
        let res = take_results(&f, PATH);
        assert!(
            res.contains("applied when the person chose Apply now in Chimaera"),
            "{res}"
        );
        // Discard drops what waits and tells its session.
        queued(&f, "256/2", "D");
        let m = status_action(&f, PATH, "discard", &fake_apply)
            .unwrap()
            .unwrap();
        assert_eq!(m["message"], "Discarded 1 change.");
        assert_eq!(f.writes.get(), 1);
        assert!(f.last_chip().is_null());
        f.held.borrow_mut().clear();
        settle(&f, &fake_apply);
        assert_eq!(f.writes.get(), 1);
        let t = take_results(&f, PATH);
        assert!(
            t.contains("were discarded by the person in Chimaera:\n  rename"),
            "{t}"
        );
        assert!(status_action(&f, PATH, "explode", &fake_apply).is_err());
    }

    #[test]
    fn the_queue_is_bounded() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        for i in 0..queue::ENTRIES_MAX {
            queued(&f, "256/3", &format!("Q{i}"));
        }
        assert_eq!(
            f.last_chip()["text"],
            "8 changes waiting until PowerPoint closes"
        );
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "more")]}),
        ));
        assert!(e.contains("PowerPoint has talk.pptx open, and 8 edits are already waiting for it to close: nothing was written."), "{e}");
        // They replay in order: the last name stands.
        f.held.borrow_mut().clear();
        let r = replay(&f, PATH, &fake_apply, false);
        assert_eq!(r.applied, 8);
        assert!(f.part(SLIDE).contains("name=\"Q7\""));
        // Too many operations, a deck too large, another kind of deck.
        let many: Vec<Value> = (0..65).map(|_| rename("256/3", "x")).collect();
        let e = err(run(&f, json!({"path": PATH, "ops": many})));
        assert!(e.contains("at most 64"), "{e}");
        let e = err(run(
            &f,
            json!({"path": "talk.pptm", "ops": [rename("256/3", "x")]}),
        ));
        assert_eq!(
            e,
            "\"talk.pptm\": only .pptx decks are changed; save a copy as .pptx in PowerPoint"
        );
        assert!(
            err(run(&f, json!({"path": "/abs/x.pptx", "ops": []}))).contains("workspace-relative")
        );
    }

    #[test]
    fn large_parts_are_read_in_pieces_and_too_much_xml_is_refused() {
        let f = Fake::new();
        let mut parts = unzip(&corpus("paragraphs"));
        let big = format!("<x>{}</x>", "a".repeat(9 << 20));
        parts.push(("ppt/big.xml".into(), big.clone().into_bytes()));
        f.put(PATH, parts.clone());
        let l = load(&f, PATH).unwrap();
        assert_eq!(l.pkg.bytes("ppt/big.xml").unwrap().len(), big.len());
        assert_eq!(l.list.len(), parts.len());
        parts.push(("ppt/big2.xml".into(), vec![b' '; 4 << 20]));
        f.put(PATH, parts);
        let e = load(&f, PATH).err().unwrap();
        assert!(e.contains("too large to edit here"), "{e}");
    }

    #[test]
    fn a_part_that_is_not_loaded_is_read_whole_at_the_loaded_sha() {
        use crate::edit::Files;
        let f = Fake::new();
        let mut parts = unzip(&corpus("paragraphs"));
        let book: Vec<u8> = (0..(9u32 << 20)).map(|i| (i % 251) as u8).collect();
        let name = "ppt/embeddings/Microsoft_Excel_Sheet1.xlsx";
        parts.push((name.into(), book.clone()));
        f.put(PATH, parts);
        let l = load(&f, PATH).unwrap();
        assert!(l.pkg.bytes(name).is_none(), "a workbook is not loaded");
        let prepared = BTreeMap::new();
        let files = HostFiles {
            h: &f,
            prepared: &prepared,
            from: PartFrom::Deck {
                path: PATH,
                sha: l.sha.clone(),
            },
        };
        // Over 8 MiB: two reads by offset.
        assert_eq!(files.part(name, 16 << 20).unwrap(), book);
        assert!(files.part(name, 1 << 20).unwrap_err().contains("is over"));
        assert!(files.part("ppt/nothing.bin", 1 << 20).is_err());
        f.bump(PATH);
        assert_eq!(
            files.part(name, 16 << 20).unwrap_err(),
            "the file changed while it was read"
        );
        // A new deck from a curated theme reads the theme's own bytes.
        let t = &themes::THEMES[0];
        let files = HostFiles {
            h: &f,
            prepared: &prepared,
            from: PartFrom::Zip(t.pptx),
        };
        let z = zip::Zip::open(&t.pptx.to_vec()).unwrap();
        let ct = z.read(&t.pptx.to_vec(), "[Content_Types].xml").unwrap();
        assert_eq!(files.part("[Content_Types].xml", 1 << 20).unwrap(), ct);
        assert!(files
            .part("[Content_Types].xml", 10)
            .unwrap_err()
            .contains("is over"));
        assert!(files.part("ppt/nothing.bin", 1 << 20).is_err());
    }

    #[test]
    fn undo_puts_every_part_back_and_only_over_that_edit() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let e = err(run(&f, json!({"path": PATH, "undo": true})));
        assert!(
            e.starts_with("There is no deck_edit of talk.pptx to undo"),
            "{e}"
        );
        let before = f.parts(PATH);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [
                rename("256/2", "X"),
                {"op": "add_text", "name": "ppt/extra.xml", "text": "<a/>"},
                {"op": "delete_slide", "name": "docProps/thumbnail.jpeg"},
                {"op": "delete_slide", "name": "docProps/app.xml"},
            ]}),
        ));
        assert!(
            t.contains("4 changes written") && t.contains("Undo:"),
            "{t}"
        );
        assert_ne!(f.parts(PATH), before);
        let t = ok(run(&f, json!({"path": PATH, "undo": true})));
        assert_eq!(
            t,
            format!(
                "Undone: all {} parts match the deck before that edit.\n",
                before.len()
            )
        );
        assert_eq!(f.parts(PATH), before);
        // The record is gone, and the look is the file now.
        assert!(err(run(&f, json!({"path": PATH, "undo": true}))).contains("no deck_edit"));
        assert_eq!(seen_sha(&f, PATH), Some(f.sha(PATH)));
        assert!(f.output.borrow().keys().all(|k| !k.contains("/undo")));
        // Another change since the edit: undo refuses.
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Y")]}),
        ));
        f.person(SLIDE, "name=\"Body\"", "name=\"Mine\"");
        let e = err(run(&f, json!({"path": PATH, "undo": true})));
        assert!(
            e.contains(
                "changed since that edit, by you or someone else: undoing would overwrite that"
            ),
            "{e}"
        );
        assert!(f.part(SLIDE).contains("name=\"Mine\""));
        // An undo is not queued.
        read_deck(&f, PATH);
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Z")]}),
        ));
        f.held.borrow_mut().insert(PATH.into());
        let e = err(run(&f, json!({"path": PATH, "undo": true})));
        assert!(e.contains("Close it in PowerPoint first"), "{e}");
        assert!(err(run(
            &f,
            json!({"path": PATH, "undo": true, "ops": [rename("256/2", "Z")]})
        ))
        .contains("undo takes no ops"));
    }

    #[test]
    fn create_makes_a_new_deck_and_never_replaces_one() {
        let f = Fake::new();
        f.deck();
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [{"op": "create", "theme": "academic"}]}),
        ));
        assert!(e.starts_with("talk.pptx exists already"), "{e}");
        let e = err(run(
            &f,
            json!({"path": "new.pptx", "ops": [{"op": "create"}]}),
        ));
        assert!(
            e.contains("no theme is set for this workspace") && e.contains("academic"),
            "{e}"
        );
        let e = err(run(
            &f,
            json!({"path": "new.pptx", "ops": [{"op": "create", "theme": "nope"}]}),
        ));
        assert!(e.contains("no theme \"nope\""), "{e}");
        let t = ok(run(
            &f,
            json!({"path": "new.pptx", "dry_run": true, "ops": [{"op": "create", "theme": "academic"}]}),
        ));
        assert!(
            t.starts_with(
                "Would make (dry run, nothing written): new.pptx from the Academic theme"
            ),
            "{t}"
        );
        assert_eq!(f.writes.get(), 0);
        let t = ok(run(
            &f,
            json!({"path": "new.pptx", "ops": [{"op": "create", "theme": "academic"}]}),
        ));
        assert!(
            t.starts_with("new.pptx: a new deck from the Academic theme, 0 changes written."),
            "{t}"
        );
        assert_eq!(
            f.parts("new.pptx").len(),
            unzip(themes::THEMES[0].pptx).len()
        );
        // No deck_read needed before editing what it just made.
        assert_eq!(seen_sha(&f, "new.pptx"), Some(f.sha("new.pptx")));
        // The workspace's theme setting, and a template in the workspace.
        f.settings
            .borrow_mut()
            .insert("theme".into(), json!("Dark"));
        let t = ok(run(
            &f,
            json!({"path": "dark.pptx", "ops": [{"op": "create"}]}),
        ));
        assert!(t.contains("the Dark theme"), "{t}");
        let t = ok(run(
            &f,
            json!({"path": "copy.pptx", "ops": [{"op": "create", "template": PATH}]}),
        ));
        assert!(
            t.starts_with("copy.pptx: a new deck from the template talk.pptx"),
            "{t}"
        );
        assert_eq!(f.parts("copy.pptx"), f.parts(PATH));
    }

    #[test]
    fn the_manual_names_every_operation() {
        let d = description();
        for op in edit::OPS {
            assert!(
                OP_LINES.lines().any(|l| l.starts_with(&format!("{op} {{"))),
                "{op}"
            );
        }
        for word in [
            "deck_read",
            "python-pptx",
            "dry_run",
            "undo",
            "create",
            "PowerPoint has the deck open",
            "academic",
        ] {
            assert!(d.contains(word), "{word}");
        }
        assert_eq!(schema()["required"], json!(["path"]));
        assert_eq!(schema()["properties"]["ops"]["items"]["type"], "object");
        // All of it reaches the agent: the host cuts a description over
        // 2 KiB and refuses a schema over 16 KiB.
        assert!(d.len() <= DESCRIPTION_MAX, "{} bytes", d.len());
        for op in edit::OPS {
            assert!(d.contains(op), "{op}");
        }
        let ops = schema()["properties"]["ops"]["description"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(ops.ends_with(OP_LINES));
        assert!(schema().to_string().len() <= SCHEMA_MAX);
    }

    // ---- the real operations through the tool ----

    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"400\" height=\"300\"><rect width=\"400\" height=\"300\" fill=\"#c00\"/></svg>";

    fn real(f: &Fake, args: &Value) -> Answer {
        deck_edit(f, args, &edit::apply)
    }

    fn job_of(a: Answer) -> String {
        match a {
            Answer::Wait { job, .. } => job,
            other => panic!("not a wait: {other:?}"),
        }
    }

    fn add_svg(file: &str, x: f64) -> Value {
        json!({"op": "add_picture", "slide": 256, "file": file,
               "box": {"x": x, "y": 1, "w": 4, "h": 3}})
    }

    /// The written deck's media parts with these bytes.
    fn media_with(f: &Fake, ext: &str, bytes: &[u8]) -> Vec<String> {
        f.parts(PATH)
            .into_iter()
            .filter(|(n, b)| n.starts_with("ppt/media/") && n.ends_with(ext) && b == bytes)
            .map(|(n, _)| n)
            .collect()
    }

    fn file_deck(f: &Fake) -> Deck {
        load(f, PATH).unwrap().pkg.deck().unwrap()
    }

    #[test]
    fn an_svg_waits_for_its_fallback_then_lands_with_both_parts() {
        let f = Fake::new();
        f.deck();
        f.file("figs/plot.svg", SVG.as_bytes());
        read_deck(&f, PATH);
        let args = json!({"path": PATH, "ops": [add_svg("figs/plot.svg", 1.0)]});
        // The first answer waits for the job that makes the PNG; the host
        // runs the same call again when it ends.
        assert_eq!(job_of(real(&f, &args)), "job-1");
        assert_eq!(f.writes.get(), 0);
        let t = ok(real(&f, &args));
        assert!(t.starts_with("talk.pptx: 1 change written."), "{t}");
        assert!(t.contains("PNG fallback (40×30)"), "{t}");
        assert_eq!(f.jobs.borrow().len(), 1);
        // Both parts: the SVG from the workspace, the PNG from the output
        // folder; the picture carries the SVG beside its PNG blip.
        assert_eq!(media_with(&f, ".svg", SVG.as_bytes()).len(), 1);
        assert_eq!(media_with(&f, ".png", &png(40, 30)).len(), 1);
        let xml = f.part(SLIDE);
        assert!(xml.contains("<p:pic>"), "{xml}");
        assert!(xml.contains("<asvg:svgBlip "), "{xml}");
        assert_eq!(file_deck(&f).slides[0].shapes.len(), 3);
        // Two SVGs: one job each, across two waits.
        let f = Fake::new();
        f.deck();
        f.file("figs/a.svg", SVG.as_bytes());
        f.file("figs/b.svg", SVG.replace("#c00", "#00c").as_bytes());
        read_deck(&f, PATH);
        let args =
            json!({"path": PATH, "ops": [add_svg("figs/a.svg", 1.0), add_svg("figs/b.svg", 6.0)]});
        assert_eq!(job_of(real(&f, &args)), "job-1");
        assert_eq!(job_of(real(&f, &args)), "job-2");
        let t = ok(real(&f, &args));
        assert!(t.starts_with("talk.pptx: 2 changes written."), "{t}");
        assert_eq!(f.part(SLIDE).matches("<asvg:svgBlip ").count(), 2);
        // The made PNG is the same bytes for both: two parts or one shared,
        // never none.
        assert!(!media_with(&f, ".png", &png(40, 30)).is_empty());
    }

    #[test]
    fn a_queued_svg_whose_fallback_is_not_made_yet_stays_queued() {
        let f = Fake::new();
        f.deck();
        f.file("figs/plot.svg", SVG.as_bytes());
        read_deck(&f, PATH);
        f.held.borrow_mut().insert(PATH.into());
        let args = json!({"path": PATH, "ops": [add_svg("figs/plot.svg", 1.0)]});
        assert_eq!(job_of(real(&f, &args)), "job-1");
        let t = ok(real(&f, &args));
        assert!(
            t.starts_with("PowerPoint has talk.pptx open: 1 change is queued"),
            "{t}"
        );
        // While PowerPoint has it, the SVG is saved again: its PNG is made
        // anew when the queued edit replays.
        let newer = SVG.replace("#c00", "#0c0");
        f.file("figs/plot.svg", newer.as_bytes());
        f.held.borrow_mut().clear();
        let r = replay(&f, PATH, &edit::apply, false);
        assert_eq!((r.applied, r.unfit, r.waiting), (0, 0, 1));
        assert_eq!(f.writes.get(), 0);
        assert_eq!(
            f.remembered.borrow().as_slice(),
            [("job-2".to_string(), PATH.to_string())]
        );
        assert_eq!(queue::waiting_decks(&f.state_get(QUEUES)), [PATH]);
        // The job's end replays what waits.
        settle(&f, &edit::apply);
        assert_eq!(f.writes.get(), 1);
        assert_eq!(media_with(&f, ".svg", newer.as_bytes()).len(), 1);
        assert!(queue::waiting_decks(&f.state_get(QUEUES)).is_empty());
        let res = take_results(&f, PATH);
        assert!(res.contains("add_picture"), "{res}");
    }

    /// One call of every kind of operation on objects.pptx: a slide from a
    /// layout, a Morph copy, a picture's bytes, an animated group deleted
    /// on the copy.
    fn big_call(f: &Fake) -> String {
        f.put(PATH, unzip(&corpus("objects")));
        f.file("figs/new.png", &png(300, 220));
        read_deck(f, PATH);
        ok(real(
            f,
            &json!({"path": PATH, "ops": [
                {"op": "add_slide", "layout": "Title and Content", "title": "Results",
                 "body": ["First", "Second", "Third"]},
                {"op": "morph_from", "slide": 256},
                {"op": "replace_picture", "shape": "256/2", "file": "figs/new.png"},
                {"op": "delete_shape", "shape": "@2/5"}
            ]}),
        ))
    }

    fn line_of(t: &str, n: usize) -> String {
        let head = format!("  {n} ");
        t.lines()
            .find(|l| l.starts_with(&head))
            .unwrap_or_else(|| panic!("no line {n} in {t}"))
            .to_string()
    }

    fn timeline_in(t: &str, slide: u32) -> Vec<String> {
        let head = format!("Slide {slide}'s timeline now:");
        t.lines()
            .skip_while(|l| *l != head)
            .skip(1)
            .take_while(|l| l.starts_with("  "))
            .map(|l| l.trim().to_string())
            .collect()
    }

    #[test]
    fn the_real_operations_through_the_tool_then_undo() {
        let f = Fake::new();
        let t = big_call(&f);
        assert!(t.starts_with("talk.pptx: 4 changes written.\n"), "{t}");
        let deck = file_deck(&f);
        assert_eq!(
            deck.slides.iter().map(|s| s.id).collect::<Vec<_>>(),
            [256, 258, 257]
        );
        // The answer names every new id.
        let added = deck.slides.iter().find(|s| s.id == 257).unwrap();
        let l1 = line_of(&t, 1);
        assert!(
            l1.starts_with("  1 add_slide: slide 257 added at position 2"),
            "{l1}"
        );
        for sh in &added.shapes {
            assert!(l1.contains(&format!("#{} ", sh.id)), "{l1}");
        }
        assert!(
            line_of(&t, 2).starts_with(
                "  2 morph_from: slide 258 added at position 2, a Morph copy of slide 256"
            ),
            "{t}"
        );
        assert!(
            line_of(&t, 3).contains("slide 256 #2 \"Pic\": picture replaced"),
            "{t}"
        );
        assert!(
            line_of(&t, 4).starts_with("  4 delete_shape: slide 258 #5 \"Group\" deleted"),
            "{t}"
        );
        // The copy is a Morph slide without the group or its effects; the
        // source keeps both.
        let (src, copy) = (&deck.slides[0], &deck.slides[1]);
        assert_eq!(
            crate::timing::transition_text(copy.timeline.transition.as_ref().unwrap()),
            "transition: morph by-object 2s"
        );
        assert!(src.shape(5).is_some() && copy.shape(5).is_none());
        let on = |s: &crate::pptx::Slide, id: &str| {
            s.timeline
                .effects()
                .filter(|(_, e)| e.target.as_ref().is_some_and(|t| t.spid() == id))
                .count()
        };
        assert!(on(src, "5") > 0);
        assert_eq!(on(copy, "5"), 0);
        assert_eq!(timeline_in(&t, 258), read::timeline_lines(copy));
        // The picture's bytes, in place.
        assert_eq!(media_with(&f, ".png", &png(300, 220)).len(), 1);
        let after_one = f.parts(PATH);

        // The agent reads the new ids in the answer and animates the bullets
        // by paragraph.
        let body = added
            .shapes
            .iter()
            .find(|s| s.text() == "First\nSecond\nThird")
            .unwrap()
            .id;
        let ask = format!(
            "1 click: fade-in #{body} ¶1\n2 click: fade-in #{body} ¶2\n3 click: fade-in #{body} ¶3"
        );
        let t = ok(real(
            &f,
            &json!({"path": PATH, "ops": [{"op": "set_timeline", "slide": 257, "timeline": ask}]}),
        ));
        assert!(t.starts_with("talk.pptx: 1 change written.\n"), "{t}");
        let printed = timeline_in(&t, 257);
        assert_eq!(printed.len(), 3, "{t}");
        for (k, l) in printed.iter().enumerate() {
            assert!(
                l.starts_with(&format!("{} click: fade-in #{body} ", k + 1))
                    && l.contains(&format!("¶{}", k + 1)),
                "{l}"
            );
        }
        let deck = file_deck(&f);
        let s = deck.slides.iter().find(|s| s.id == 257).unwrap();
        assert_eq!(printed, read::timeline_lines(s));
        let paras: Vec<_> = s
            .timeline
            .effects()
            .map(|(_, e)| e.target.clone())
            .collect();
        let b = body.to_string();
        assert_eq!(
            paras,
            (0..3)
                .map(|k| Some(crate::timing::Target::Paras(b.clone(), k, k)))
                .collect::<Vec<_>>()
        );

        // Undo takes back the timeline: every part as the first call left it.
        let t = ok(real(&f, &json!({"path": PATH, "undo": true})));
        assert!(t.starts_with("Undone: all "), "{t}");
        assert_eq!(f.parts(PATH), after_one);

        // And the big call undone on its own: every part as before it.
        let f = Fake::new();
        big_call(&f);
        let t = ok(real(&f, &json!({"path": PATH, "undo": true})));
        assert!(t.starts_with("Undone: all "), "{t}");
        assert_eq!(
            f.parts(PATH),
            unzip(&corpus("objects"))
                .into_iter()
                .collect::<BTreeMap<_, _>>()
        );
    }

    #[test]
    fn a_persons_text_wins_over_the_real_set_text() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.person(
            SLIDE,
            "<a:t>First point</a:t>",
            "<a:t>The person's point</a:t>",
        );
        let t = ok(real(
            &f,
            &json!({"path": PATH, "ops": [
                {"op": "set_text", "shape": "256/3", "text": "Agent body"},
                {"op": "set_text", "shape": "256/2", "text": "Agent title"},
                {"op": "add_slide", "layout": "Title Only", "title": "New"}
            ]}),
        ));
        assert!(t.starts_with("Changed since your last look"), "{t}");
        assert!(t.contains("talk.pptx: 2 changes written."), "{t}");
        assert!(
            t.contains("Not applied (the file changed since your last look; what a person changed stands):\n  1 set_text: slide 256 #3: its text changed since your last look (now \"The person's point"),
            "{t}"
        );
        let xml = f.part(SLIDE);
        assert!(xml.contains("The person's point"), "{xml}");
        assert!(
            xml.contains("Agent title") && !xml.contains("Agent body"),
            "{xml}"
        );
        let deck = file_deck(&f);
        assert_eq!(deck.slides.len(), 5);
        assert_eq!(deck.slides[4].title().as_deref(), Some("New"));
    }
}
