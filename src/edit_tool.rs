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
use crate::outline::{self, View};
pub use crate::picture::host::Prep;
use crate::queue::{self, Entry, Kept, Queue, Undo};
use crate::snapshot::{self, Snapshot};
use crate::{opsfile, read, themes, zip};

/// Bytes asked of one `package_read` (the host clamps to 8 MiB).
const READ_CAP: u32 = 8 << 20;
/// Names asked of one `package_read`.
#[cfg(test)]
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
    /// The icon packs as the host reports them (`tool-state` of the data
    /// tool); null where there are none.
    fn pack_state(&self) -> Value {
        Value::Null
    }
    /// A file of an installed icon pack, whole, at most `max` bytes.
    fn pack_read(&self, _pack: &str, _path: &str, _max: usize) -> Result<Vec<u8>, String> {
        Err("icon packs can't be read here".into())
    }
}

/// The icon packs through a `Host`.
pub struct HostPacks<'a>(pub &'a dyn Host);

impl crate::icons::Packs for HostPacks<'_> {
    fn state(&self) -> Value {
        self.0.pack_state()
    }
    fn read(&self, pack: &str, path: &str, max: usize) -> Result<Vec<u8>, String> {
        self.0.pack_read(pack, path, max)
    }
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
    fn pack_state(&self) -> Value {
        platform::tool_state(self.cx, crate::icons::TOOL)
    }
    fn pack_read(&self, pack: &str, path: &str, max: usize) -> Result<Vec<u8>, String> {
        platform::tool_read_all(self.cx, crate::icons::TOOL, pack, path, max)
    }
}

/// The looks, as the snapshot bookkeeping sees them, through `Host`.
pub(crate) struct Looks<'a>(pub &'a dyn Host);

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
    fn writers(&self) -> Value {
        self.0.state_get(WRITERS)
    }
}

/// The state key of the journal of deck_edit writes (`snapshot::note_write`).
pub const WRITERS: &str = "writers";

/// A deck_edit write by `session` took `path` from the file with sha256
/// `from` to the one with `to`, changing `slides`: remembered, so the other
/// agents on this deck are told of it in a line and not as the person's
/// edit. Not kept: they are told in full, as before.
fn journal_write(
    h: &dyn Host,
    path: &str,
    session: Option<&str>,
    slides: &[u32],
    from: &str,
    to: &str,
) {
    let j = snapshot::note_write(
        &h.state_get(WRITERS),
        path,
        session,
        slides,
        from,
        to,
        h.now_ms(),
    );
    if let Err(e) = h.state_keep(WRITERS, &j) {
        h.log(&format!("pptx: the write to {path} was not journaled: {e}"));
    }
}

/// How the call's operations are applied: `edit::apply` in the plugin, a
/// stand-in in tests.
pub type ApplyFn<'f> = &'f dyn Fn(
    &mut edit::Cx<'_, '_>,
    &[Value],
    Option<(&Snapshot, &Snapshot)>,
) -> Result<Applied, String>;

/// A tool's answer, in the host's three kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Text(String),
    Error(String),
    /// `keep`: what the remembered call carries beside its own arguments
    /// (an object of `_` keys; null for none).
    Wait {
        job: String,
        text: String,
        keep: Value,
    },
}

impl Answer {
    fn led(self, head: &str) -> Answer {
        let b = |t: String| read::bound_end(&format!("{head}{t}"), read::ANSWER_MAX);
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

/// A package at one sha256 and stamp: its part list, and its XML parts
/// read as they are asked for (`Pkg::lazy`).
pub struct Loaded<'h> {
    pub pkg: Pkg<'h>,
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

/// The deck's parts read by range from the workspace file (the host's
/// ranged read, a window at a time), each held to the part list the host
/// gave with the file's sha256: a part of any other version is refused
/// (`edit::CHANGED`), so an edit never mixes two versions.
struct DeckParts<'h> {
    src: zip::Ranged<'h>,
    zip: zip::Zip,
}

impl edit::Load for DeckParts<'_> {
    fn load(&self, name: &str) -> Result<Vec<u8>, String> {
        let e = self
            .zip
            .entry(name)
            .ok_or_else(|| format!("{} is not in the deck", edit::q(name)))?;
        if e.size > edit::XML_MAX {
            return Err(format!("{name} is over {}", mib(edit::XML_MAX)));
        }
        self.zip.read(&self.src, name).map_err(|e| {
            if e.contains(zip::MISMATCH) {
                edit::changed_at(name)
            } else {
                e
            }
        })
    }
}

/// The package at one version, its XML read as it is asked for; None when
/// the file changed while its list was read.
#[allow(clippy::type_complexity)]
fn read_package<'h>(
    h: &'h dyn Host,
    path: &str,
) -> Result<Option<(Pkg<'h>, String, Vec<(String, u64, u32)>)>, String> {
    let view = h.package_read(path, &[], 0, 0)?;
    let sha = view.sha256.clone();
    let list: Vec<(String, u64, u32)> = view
        .parts
        .iter()
        .map(|p| (p.name.clone(), p.size, p.crc32))
        .collect();
    drop(view);
    let total: u64 = list
        .iter()
        .filter(|(n, _, _)| loads(n))
        .map(|(_, s, _)| *s)
        .sum();
    if total > edit::XML_MAX {
        return Err(format!(
            "{path} has {} of XML: too large to edit here (at most {})",
            mib(total),
            mib(edit::XML_MAX)
        ));
    }
    let listed: BTreeMap<String, Listed> = list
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
    let Some((len, _, _)) = h.stat(path).ok() else {
        return Ok(None);
    };
    let file = path.to_string();
    let src = zip::Ranged::new(len, Box::new(move |at, cap| h.read_at(&file, at, cap)));
    let mut z = match zip::Zip::open(&src) {
        Ok(z) => z,
        // A file the host reads as a package reads as a zip by range,
        // unless it changed meanwhile.
        Err(e) => {
            return match h.package_read(path, &[], 0, 0) {
                Ok(v) if v.sha256 == sha => Err(format!("{path}: {e}")),
                _ => Ok(None),
            }
        }
    };
    z.verify = true;
    // The directory read by range is the one listed with the sha256.
    let same = z.entries.len() == listed.len()
        && z.entries.iter().all(|e| {
            listed
                .get(&e.name)
                .is_some_and(|l| l.size == e.size && l.crc == e.crc)
        });
    if !same {
        return Ok(None);
    }
    let parts = DeckParts { src, zip: z };
    Ok(Some((
        Pkg::lazy(listed, std::rc::Rc::new(parts)),
        sha,
        list,
    )))
}

/// The package at one version (read again once when it changed meanwhile).
pub fn load<'h>(h: &'h dyn Host, path: &str) -> Result<Loaded<'h>, String> {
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
pub fn pkg_of_zip(bytes: &[u8]) -> Result<Pkg<'static>, String> {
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
    fn icon(
        &self,
        set: &str,
        id: &str,
        style: Option<&str>,
    ) -> Result<crate::icons::IconFile, String> {
        crate::icons::icon_file(&HostPacks(self.h), set, id, style)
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
                    .ok_or_else(|| format!("{} is not in the deck", edit::q(name)))?;
                if size > cap {
                    return Err(format!("{name} is over {}", mib(cap)));
                }
                z.read(&src, name)
            }
        }
    }
}

/// Workspace files alone, for a look at an SVG before the edit runs.
struct WorkspaceFiles<'a>(&'a dyn Host);

impl edit::Files for WorkspaceFiles<'_> {
    fn stat(&self, path: &str) -> Result<(u64, u64), String> {
        let (size, mtime, dir) = self.0.stat(path)?;
        if dir {
            return Err(format!("{path} is a folder"));
        }
        Ok((size, mtime))
    }
    fn read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
        self.0.read_at(path, offset, cap)
    }
    fn fallback(&self, _: &str) -> Option<(Bytes, Vec<u8>)> {
        None
    }
}

/// The operations a PNG fallback is prepared for. An SVG asked for as
/// shapes that is certain to be placed as shapes needs none, so no
/// LibreOffice job is started (and waited for) on its account: its
/// operation is left out here. The operation itself decides again, from the
/// same SVG, and gets the same answer. Anything that can still end as a
/// picture stays in: one the rule keeps a picture, one that embeds pictures
/// (the write's media budget may refuse them), one too large to read.
fn picture_ops(h: &dyn Host, ops: &[Value]) -> Vec<Value> {
    ops.iter()
        .take(edit::OPS_FROM_FILES_MAX)
        .map(|op| {
            let shapes = op["op"] == "add_picture" && op["as"] == "shapes";
            let file = op["file"].as_str().and_then(crate::picture::clean_path);
            let (true, Some(file)) = (shapes, file) else {
                return op.clone();
            };
            let Ok(frame) = edit::box_arg(op, "box") else {
                return op.clone();
            };
            let Ok(tint) = crate::svgshapes::tint_arg(op) else {
                return op.clone();
            };
            // Refused in words by the operation: no fallback to make.
            if crate::svgshapes::too_large(&WorkspaceFiles(h), &file) {
                return Value::Null;
            }
            match crate::svgshapes::read_svg(&WorkspaceFiles(h), &file) {
                Ok(svg) if crate::svgshapes::surely_shapes(&svg, frame, tint.as_ref()) => {
                    Value::Null
                }
                _ => op.clone(),
            }
        })
        .collect()
}

// ---- after the operations ----

/// The slides whose timeline an answer prints (`body`): those the
/// operations changed, the first `TIMELINES_MAX`.
fn timeline_ids(applied: &Applied) -> Vec<u32> {
    let mut ids: Vec<u32> = Vec::new();
    for (_, end) in &applied.ends {
        if let End::Done(d) = end {
            for id in &d.timelines {
                if !ids.contains(id) {
                    ids.push(*id);
                }
            }
        }
    }
    ids.truncate(TIMELINES_MAX);
    ids
}

/// The deck before the operations, read slide by slide; the answer when it
/// does not read (`lead` before it).
fn view_before(pkg: &Pkg, stamp: &str, path: &str, lead: &str) -> Result<View, String> {
    outline::view(pkg, stamp, &[]).map_err(|e| {
        if edit::is_changed(&e) {
            e
        } else if e == snapshot::OVER {
            format!("{lead}Nothing was written: deck_edit can't change {path} as it is now: {e} (it grew since you read it). To change it: split it into smaller decks, or ask the person to make the change in PowerPoint.")
        } else {
            format!("{lead}Nothing was written: {path} does not read as a deck ({e})")
        }
    })
}

/// A part of the version the edit started from did not match its listed
/// size and CRC-32 on a second read too. When the host still lists that
/// version, the file did not change: the part itself is damaged.
fn damaged(h: &dyn Host, path: &str, sha: &str, e: &str) -> Option<String> {
    let part = edit::changed_part(e)?;
    let v = h.package_read(path, &[], 0, 0).ok()?;
    (v.sha256 == sha).then(|| {
        format!(
            "Nothing was written: {} in {path} is damaged (its CRC-32 does not match its contents), so deck_edit can't read it. Opening the deck in PowerPoint and saving it repairs it; then read it again (deck_read) and send your changes again.",
            edit::q(part)
        )
    })
}

/// The answer for a file that changed while it was read, twice.
fn keeps_changing(h: &dyn Host, path: &str, sha: &str, e: &str) -> String {
    damaged(h, path, sha, e).unwrap_or_else(|| {
        format!("{path}: the file keeps changing; nothing was written. Read it again (deck_read) and send your changes again.")
    })
}

fn later_or_damaged(h: &dyn Host, path: &str, sha: &str, e: &str) -> One {
    match damaged(h, path, sha, e) {
        Some(why) => One::Failed(why),
        None => One::Later(WAIT_CHANGING),
    }
}

/// The edited package reads back: the deck, or why not.
fn self_check(
    pkg: &Pkg,
    stamp: &str,
    before: &[outline::Outline],
    applied: &Applied,
) -> Result<View, String> {
    let after = outline::view(pkg, stamp, &timeline_ids(applied))?;
    for (_, end) in &applied.ends {
        let End::Done(d) = end else { continue };
        match d.made {
            Some(Made::Slide(id)) if after.slide(id).is_none() => {
                return Err(format!("slide id {id} is not in it"));
            }
            Some(Made::Shape { slide, id }) if !after.has_shape(slide, id) => {
                return Err(format!("slide {slide} #{id} is not in it"));
            }
            _ => {}
        }
    }
    for s in &after.slides {
        let was_read = before.iter().any(|b| b.id == s.id && b.unread.is_none());
        if let (Some(why), true) = (&s.unread, was_read) {
            return Err(format!("slide {} no longer reads: {why}", s.id));
        }
    }
    Ok(after)
}

/// Slides `render_slides` shows at full size in one answer.
const LOOK_MAX: usize = 6;

/// The names of the parts an edit replaces or adds.
fn changed_parts(c: &Changes) -> Vec<String> {
    c.replaced
        .iter()
        .chain(c.added.iter())
        .map(|(n, _)| n.clone())
        .collect()
}

/// The last line of an answer that wrote the file: no picture the agent has
/// seen is of this file, and the moment to say so is now (in agent runs the
/// last small change of a turn went unlooked at, though the description asks
/// for a look). It gives the call: the slides whose own part or
/// relationships the edit changed, by position as `slides` takes them, and
/// those of them that have clicks by id with `builds` (click by click), when
/// they are few enough for one answer each; else the whole deck. An edit
/// of speaker notes alone changes no picture and gets no line (`visible`).
/// The slides of `after` whose own part or relationships are among `parts`.
fn changed_slides<'d>(parts: &[String], after: &'d View) -> Vec<&'d outline::Outline> {
    let rels = |part: &str| match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    };
    after
        .slides
        .iter()
        .filter(|s| {
            let r = rels(&s.part);
            parts.iter().any(|n| *n == s.part || *n == r)
        })
        .collect()
}

/// The slides a call's operations change by number: `slide` and the slide
/// of a `"<slide>/<shape>"` (not `@k`, a slide the call itself makes).
fn ops_targets(ops: &[Value]) -> Vec<u32> {
    slides_named(ops, &["slide", "shape", "placeholder"])
}

/// The slides a call's operations name at all: its targets, and the slide
/// a new one goes `after` (a neighbour it does not change).
fn ops_slides(ops: &[Value]) -> Vec<u32> {
    slides_named(ops, &["slide", "shape", "placeholder", "after"])
}

fn slides_named(ops: &[Value], keys: &[&str]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let mut add = |v: &Value| {
        let id = match v {
            Value::Number(n) => n.as_u64(),
            Value::String(s) => s.split('/').next().and_then(|n| n.trim().parse().ok()),
            _ => None,
        };
        if let Some(id) = id.and_then(|n| u32::try_from(n).ok()) {
            if !out.contains(&id) && out.len() < snapshot::MINE_MAX {
                out.push(id);
            }
        }
    };
    for op in ops {
        for k in keys {
            add(&op[*k]);
        }
    }
    out
}

fn look_line(path: &str, parts: &[String], after: Option<&View>) -> String {
    let changed: Vec<&outline::Outline> =
        after.map(|d| changed_slides(parts, d)).unwrap_or_default();
    let p = json!(path);
    let list = |v: &[String]| v.join(",");
    // A position is a page of the render only while no hidden slide comes
    // before it: an older LibreOffice leaves hidden slides out of the PDF.
    let last = changed.iter().map(|s| s.n).max().unwrap_or(0);
    let hidden_before = after.is_some_and(|d| d.slides.iter().any(|s| s.hidden && s.n < last));
    let call = if changed.is_empty() || changed.len() > LOOK_MAX || hidden_before {
        format!("render_slides {{\"path\": {p}}}")
    } else {
        let built: Vec<String> = changed
            .iter()
            .filter(|s| s.clicks > 0)
            .map(|s| format!("id:{}", s.id))
            .collect();
        // By id, not by position: a position moves when another agent adds
        // or removes a slide before the render is asked for.
        let plain: Vec<String> = changed
            .iter()
            .filter(|s| s.clicks == 0)
            .map(|s| format!("id:{}", s.id))
            .collect();
        if built.is_empty() || built.len() > crate::builds::SLIDES_MAX {
            let all: Vec<String> = changed.iter().map(|s| format!("id:{}", s.id)).collect();
            format!(
                "render_slides {{\"path\": {p}, \"slides\": \"{}\"}}",
                list(&all)
            )
        } else {
            let clicks = format!(
                "render_slides {{\"path\": {p}, \"builds\": \"{}\"}} (click by click)",
                list(&built)
            );
            if plain.is_empty() {
                clicks
            } else {
                format!(
                    "render_slides {{\"path\": {p}, \"slides\": \"{}\"}}, {clicks}",
                    list(&plain)
                )
            }
        }
    };
    format!("Not rendered since this change: {call} and look before you answer.\n")
}

/// Whether an edit changed anything a render shows: every operation that
/// ran but `set_notes`.
fn visible(applied: &Applied) -> bool {
    applied
        .ends
        .iter()
        .any(|(name, end)| matches!(end, End::Done(_)) && name != "set_notes")
}

/// How an answer names the operations: `num(i)` numbers operation `i`
/// (0-based), `planned`: they were checked against the version a file was
/// planned from.
#[derive(Clone, Copy)]
struct Words<'a> {
    num: &'a dyn Fn(usize) -> String,
    planned: bool,
}

fn by_number(i: usize) -> String {
    (i + 1).to_string()
}

/// Typed operations' words: numbered in the call, checked against the look.
const TYPED: Words<'static> = Words {
    num: &by_number,
    planned: false,
};

/// What an answer says of the operations.
struct Body {
    text: String,
    /// `1 rename: …` per operation that ran.
    done: Vec<String>,
    /// `rename: …` per operation that ran (a queued entry's lines).
    bare: Vec<String>,
    /// `2 set_text: …` per operation left out.
    left: Vec<String>,
}

/// `queued`: the edit is not written yet; timelines are as it will leave
/// them once applied.
fn body(applied: &Applied, after: &View, queued: bool, path: &str, w: Words) -> Body {
    let mut b = Body {
        text: String::new(),
        done: Vec::new(),
        bare: Vec::new(),
        left: Vec::new(),
    };
    let mut timelines: Vec<u32> = Vec::new();
    for (i, (name, end)) in applied.ends.iter().enumerate() {
        match end {
            End::Done(d) => {
                let line = queue::cut(&format!("{} {name}: {}", (w.num)(i), d.line));
                b.text.push_str(&format!("  {line}\n"));
                b.bare.push(queue::cut(&format!("{name}: {}", d.line)));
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
            End::Left(why) => b
                .left
                .push(queue::cut(&format!("{} {name}: {why}", (w.num)(i)))),
        }
    }
    if !b.left.is_empty() {
        b.text.push_str(if w.planned {
            "Not applied (the deck changed since the plan was made; what a person changed stands):\n"
        } else {
            "Not applied (the file changed since your last look; what a person changed stands):\n"
        });
        for l in &b.left {
            b.text.push_str(&format!("  {l}\n"));
        }
    }
    for id in timelines.iter().take(TIMELINES_MAX) {
        let Some(s) = after.slide(*id) else {
            continue;
        };
        let when = if queued { "once applied" } else { "now" };
        b.text
            .push_str(&format!("Timeline of slide {} (id {id}) {when}:\n", s.n));
        let lines = s.lines.clone().unwrap_or_default();
        if lines.is_empty() {
            b.text.push_str("  (no animation)\n");
        }
        for l in lines {
            b.text.push_str(&format!("  {l}\n"));
        }
        let clicks = s.clicks;
        if clicks > 0 {
            // The last click's reference: the slide fully built; the others
            // differ only in the number. The call that renders the clicks is
            // the answer's last line, once, after a write (`look_line`).
            b.text.push_str(&format!(
                "  Show the person each click: {} (click=0 to {clicks}, one per line)\n",
                crate::builds::show_embed(
                    path,
                    &format!("slide {} after click {clicks}", s.n),
                    *id,
                    Some(clicks)
                )
            ));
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
fn record_written(h: &dyn Host, path: &str, after: View, new: &str) {
    let Some(stamp) = stamp_of(h, path) else {
        return;
    };
    match h.package_read(path, &[], 0, 0) {
        Ok(v) if v.sha256 == new => {
            let mut snap = after.snap;
            snap.stamp = stamp;
            record_look(h, path, &snap, Some(new));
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
    settle(h, apply, Some(&path));
    let from_files = !args["ops_file"].is_null();
    let typed = !args["ops"].is_null() && args["ops"].as_array().is_none_or(|l| !l.is_empty());
    let answer = if from_files && args["undo"].as_bool() == Some(true) {
        Answer::Error(
            "undo takes no ops_file: send the Undo line alone, {path, undo: true, edit}".into(),
        )
    } else if from_files && typed {
        Answer::Error(
            "give ops or ops_file, not both: a file of operations is many deck_edit changes in one call, so send typed ones in a call of their own"
                .into(),
        )
    } else if args["undo"].as_bool() == Some(true) {
        if args["ops"].as_array().is_some_and(|l| !l.is_empty()) {
            Answer::Error(
                "undo takes no ops: send the Undo line alone, {path, undo: true, edit}".into(),
            )
        } else if args["dry_run"].as_bool() == Some(true) {
            Answer::Error(
                "undo has no dry run: it restores the parts the last edit replaced. Send the Undo line alone, {path, undo: true, edit}."
                    .into(),
            )
        } else {
            undo(h, &path, args["edit"].as_str())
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
    if args["ops_file"].is_null() {
        let ops = match edit::check_ops(&args["ops"]) {
            Ok(l) => l.clone(),
            Err(e) => return Answer::Error(e),
        };
        let dry = args["dry_run"].as_bool() == Some(true);
        if ops[0]["op"] == "create" {
            return create(h, path, &ops, dry, apply);
        }
        return edit_ops(h, path, args, &ops, None, apply);
    }
    let mut plan = match opsfile::read(h, args) {
        Ok(p) => p,
        Err(e) => return Answer::Error(e),
    };
    // A call resumed after a picture was made reads its files again: the
    // operations it applies are the ones it was sent with, or none.
    if let Some(was) = args["_ops"].as_str() {
        if was != plan.id {
            return Answer::Error(format!(
                "Nothing was written: {} changed while a picture for this call was being made, so this is not the plan it was sent with. Send the call again (it reads the files as they are then).",
                plan.files
                    .iter()
                    .map(|f| opsfile::shown(&f.path))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ));
        }
    }
    let now = h.now_ms();
    if let Some(t) = opsfile::already(&h.state_get(opsfile::APPLIED), &plan, path, &|ms| {
        ago(now, ms)
    }) {
        return Answer::Error(t);
    }
    let ops = std::mem::take(&mut plan.ops);
    match edit_ops(h, path, args, &ops, Some(&plan), apply) {
        Answer::Text(t) => Answer::Text(format!("{}{t}", plan.head())),
        other => other,
    }
}

/// The kept marks of files applied, as `f` leaves them.
fn mark_applied(h: &dyn Host, f: impl FnOnce(&Value) -> Value) {
    let v = f(&h.state_get(opsfile::APPLIED));
    if let Err(e) = h.state_keep(opsfile::APPLIED, &v) {
        h.log(&format!("pptx: the files applied were not kept: {e}"));
    }
}

/// The deck's mtime in a `size:mtime` stamp.
fn stamp_mtime(stamp: &str) -> u64 {
    stamp
        .split(':')
        .nth(1)
        .and_then(|m| m.parse().ok())
        .unwrap_or(0)
}

/// `ops` (checked) applied to the deck at `path`; `plan`: they came from
/// these files.
fn edit_ops(
    h: &dyn Host,
    path: &str,
    args: &Value,
    ops: &[Value],
    plan: Option<&opsfile::Plan>,
    apply: ApplyFn,
) -> Answer {
    let dry = args["dry_run"].as_bool() == Some(true);
    let plain = |i: usize| (i + 1).to_string();
    let by_file = |i: usize| plan.map_or_else(|| plain(i), |p| p.num(i));
    let num: &dyn Fn(usize) -> String = &by_file;
    let relabel = |e: String| plan.map_or_else(|| e.clone(), |p| p.relabel(&e));
    let session = h.session();
    let seen = snapshot::seen(&Looks(h), session.as_deref(), path);
    // The slides this session has changed before, and the ones this call
    // addresses: changes to those are told in full, the rest in a line.
    let addressed = ops_slides(ops);
    let Some((seen, seen_sha)) = seen.and_then(|s| {
        let sha = s.sha.clone()?;
        Some((s, sha))
    }) else {
        // The last look found too many shapes to keep track of: reading
        // again would not change that.
        if let Some((shapes, bytes)) = snapshot::too_large(&Looks(h), session.as_deref(), path) {
            return Answer::Error(format!(
                "Nothing was written: deck_edit can't change {path}: {}. To change it: split it into smaller decks, or ask the person to make the change in PowerPoint.",
                snapshot::too_large_words(shapes, bytes)
            ));
        }
        return Answer::Error(format!(
            "deck_edit changes a deck you have read: call deck_read {{\"path\": \"{path}\"}} first"
        ));
    };
    // An SVG's PNG fallback being made: this call waits for that job and
    // runs again when it ends (`tool_resume`), one SVG per job.
    let prepared = match h.prepare_pictures(&picture_ops(h, ops)) {
        Ok(Prep::Ready(m)) => m,
        // The files are read again when the call resumes: what they held
        // now is kept to compare.
        Ok(Prep::Wait { job, text }) => {
            return Answer::Wait {
                job,
                text,
                keep: plan.map_or(Value::Null, |p| json!({"_ops": p.id})),
            }
        }
        Err(e) => return Answer::Error(format!("Nothing was written. {e}")),
    };
    // What `settle` left queued for this deck (a replay that waits for a
    // picture, or a file that kept changing): this edit goes behind it.
    let (waiting, waiting_why) = if queue::waiting_decks(&h.state_get(QUEUES))
        .iter()
        .any(|d| d == path)
    {
        let q = load_queue(h, &crate::plugin::key(path), path);
        (
            q.waiting(),
            q.wait.unwrap_or_else(|| WAIT_UNKNOWN.to_string()),
        )
    } else {
        (0, String::new())
    };
    let seen_at = seen.at;
    let seen_mine = seen.mine.clone();
    let mut seen_snap = Some(seen.snap);
    let mut block = String::new();
    // The version a file of operations was planned from, when it is
    // neither the deck now nor this session's look (read once).
    let mut planned: Option<(String, Snapshot)> = None;
    for attempt in 0..2 {
        let loaded = match load(h, path) {
            Ok(l) => l,
            Err(e) => return Answer::Error(format!("{block}Nothing was written. {e}")),
        };
        let changed = seen_sha != loaded.sha;
        // What the agent saw is compared only with a file that changed
        // since: otherwise it is let go before the deck is read.
        if !changed {
            seen_snap = None;
        } else if seen_snap.is_none() {
            seen_snap = snapshot::seen(&Looks(h), session.as_deref(), path).map(|s| s.snap);
        }
        let seen_now = match (changed, seen_snap.as_ref()) {
            (true, None) => {
                return Answer::Error(format!(
                    "{block}deck_edit changes a deck you have read: call deck_read {{\"path\": \"{path}\"}} first"
                ))
            }
            (_, s) => s,
        };
        let mut pkg = loaded.pkg;
        let before = match view_before(&pkg, &loaded.stamp, path, &block) {
            Ok(v) => v,
            Err(e) if edit::is_changed(&e) && attempt == 0 => continue,
            Err(e) if edit::is_changed(&e) => {
                return Answer::Error(format!(
                    "{block}{}",
                    keeps_changing(h, path, &loaded.sha, &e)
                ))
            }
            Err(e) => return Answer::Error(e),
        };
        let View {
            snap: now,
            slides: before,
        } = before;
        block = match seen_now {
            Some(seen) => {
                // The journal and the session's own slides are small state:
                // read only when the file changed, as the seen snapshot is.
                let mine: Vec<u32> = seen_mine.iter().chain(&addressed).copied().collect();
                let theirs = snapshot::written_by_others(
                    &h.state_get(WRITERS),
                    path,
                    session.as_deref(),
                    Some(&seen_sha),
                    Some(&loaded.sha),
                );
                snapshot::block_for(seen, &now, &ago(h.now_ms(), seen_at), &theirs, &mine)
                    .unwrap_or_default()
            }
            None => String::new(),
        };
        // The agent has been told what changed: that is its look now.
        let told = |h: &dyn Host| {
            if !block.is_empty() {
                record_look(h, path, &now, Some(&loaded.sha));
            }
        };
        // Another deck under the same path: nothing the agent read of it
        // addresses what is there now.
        if seen_now.is_some_and(|seen| replaced(seen, &now)) {
            record_look(h, path, &now, Some(&loaded.sha));
            return Answer::Error(format!("{block}Nothing was written: {}.", no_longer(path)));
        }
        // A plan is checked against the version it was planned from. When
        // that is the deck now, or the session's look, the look does it, as
        // for typed operations.
        if let Some(p) = plan {
            let now_ms = h.now_ms();
            let at = |ms: u64| ago(now_ms, ms);
            match opsfile::basis(p, path, &loaded.sha, stamp_mtime(&loaded.stamp), &at) {
                Err(e) => {
                    told(h);
                    return Answer::Error(format!("{block}{e}"));
                }
                Ok(opsfile::Basis::Old(sha)) if sha != seen_sha => {
                    // The look is let go before the planned version is read:
                    // never three whole snapshots in hand.
                    seen_snap = None;
                    if planned.as_ref().is_none_or(|(s, _)| *s != sha) {
                        let kept = snapshot::kept_at_sha(&Looks(h), session.as_deref(), path, &sha);
                        // Another session's look is a version this session
                        // may never have read: taken only when it is older
                        // than this session's look (a change between it and
                        // the look is then judged too). A newer one would let
                        // a person's earlier change through unjudged.
                        let older = |k: &snapshot::Kept| k.own || k.at < seen_at;
                        let newer = kept.iter().any(|k| !older(k));
                        planned = kept
                            .iter()
                            .filter(|k| older(k))
                            .find_map(|k| {
                                h.output_read(&k.file, 0, snapshot::BYTES_MAX as u32 + 1)
                                    .ok()
                                    .and_then(|b| Snapshot::from_bytes(&b))
                            })
                            .map(|snap| (sha.clone(), snap));
                        if planned.is_none() && newer {
                            told(h);
                            return Answer::Error(format!(
                                "{block}Nothing was written: {} was made from a version of {path} newer than the one you last read: read it (deck_read {{\"path\": {}}}), then send the file again.",
                                opsfile::shown(
                                    &p.files
                                        .iter()
                                        .find(|f| f.planned.as_deref() == Some(sha.as_str()))
                                        .unwrap_or(&p.files[0])
                                        .path
                                ),
                                json!(path)
                            ));
                        }
                    }
                    let Some((_, snap)) = &planned else {
                        told(h);
                        return Answer::Error(format!("{block}{}", opsfile::unknown(p, path)));
                    };
                    if replaced(snap, &now) {
                        told(h);
                        return Answer::Error(format!(
                            "{block}Nothing was written: {path} is no longer the deck the plan was made from (most of its slides were replaced). Run the script again on the deck as it is."
                        ));
                    }
                }
                Ok(_) => planned = None,
            }
        }
        // Judged against the version planned from, a plan needs no other
        // basis: what changed since the session's look changed since that
        // version too (unless put back as planned), and a version the script
        // read after the look is the one to judge by. The look is let go: a
        // third whole snapshot in hand would be too many on a large deck.
        let seen_now = if planned.is_some() {
            seen_snap = None;
            None
        } else {
            seen_snap.as_ref()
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
            let from = h.now_ms();
            let late = || h.now_ms().saturating_sub(from) > APPLY_BUDGET_MS;
            let mut cx = edit::Cx::new(&mut pkg, &files, from);
            cx.late = Some(&late);
            cx.budget = Some(change_budget(&now));
            cx.planned = planned.as_ref().map(|(_, p)| (p, &now));
            apply(&mut cx, ops, seen_now.map(|seen| (seen, &now))).map_err(relabel)
        };
        // A part that could not be read decides the answer, not what an
        // operation made of its absence.
        let applied = match pkg.failed() {
            Some(e) if edit::is_changed(&e) && attempt == 0 => continue,
            Some(e) if edit::is_changed(&e) => {
                told(h);
                return Answer::Error(format!(
                    "{block}{}",
                    keeps_changing(h, path, &loaded.sha, &e)
                ));
            }
            Some(e) => Err(e),
            None => applied,
        };
        let applied = match applied {
            Ok(a) => a,
            Err(e) => {
                told(h);
                // A call is checked against the file as it is: what a queued
                // edit will make is not there yet.
                let queued = if waiting > 0 {
                    format!(
                        " ({} sent earlier {} still queued and not in the file yet: what {} will make, a paragraph, a shape or a slide, cannot be built on until then. To add a paragraph after queued ones: \"para\": \"end\" with insert.)",
                        queue::changes(waiting),
                        if waiting == 1 { "is" } else { "are" },
                        if waiting == 1 { "it" } else { "they" },
                    )
                } else {
                    String::new()
                };
                return Answer::Error(format!("{block}Nothing was written. {e}{queued}"));
            }
        };
        pkg.trim(0);
        let after = match self_check(&pkg, &loaded.stamp, &before, &applied) {
            Ok(d) => d,
            Err(e) if edit::is_changed(&e) && attempt == 0 => continue,
            Err(e) if edit::is_changed(&e) => {
                told(h);
                return Answer::Error(format!(
                    "{block}{}",
                    keeps_changing(h, path, &loaded.sha, &e)
                ));
            }
            Err(e) if e == snapshot::OVER => {
                told(h);
                return Answer::Error(format!(
                    "{block}Nothing was written: with these changes {path} would have more shapes and text than deck_edit can keep track of, and it could not change the deck again. Put what is new in another deck, or split this one first."
                ));
            }
            Err(e) => {
                told(h);
                return Answer::Error(format!(
                    "{block}Nothing was written (the result did not read back: {e}). This is the plugin's fault, not yours: tell the person."
                ));
            }
        };
        drop(before);
        let words = Words {
            num,
            planned: planned.is_some(),
        };
        let b = body(&applied, &after, false, path, words);
        let n = b.done.len();
        if dry {
            told(h);
            let behind = if waiting > 0 {
                format!(
                    "(Sent for real, {} would queue behind the {} still waiting to be applied, and apply after them.)\n",
                    if n == 1 { "it" } else { "they" },
                    queue::changes(waiting)
                )
            } else {
                String::new()
            };
            return Answer::Text(format!(
                "{block}Would change (dry run, nothing written): {path}, {}.\n{}{behind}",
                queue::changes(n),
                b.text
            ));
        }
        let changes = pkg.take_changes();
        if changes.is_empty() {
            record_look(h, path, &now, Some(&loaded.sha));
            return Answer::Text(format!(
                "{block}{path}: nothing to write ({} applied).\n{}",
                queue::changes(n),
                b.text
            ));
        }
        // Earlier queued edits still wait: this one goes behind them, never
        // before (a direct write would land first and theirs on top of it).
        if waiting > 0 {
            let why = match h.held(path) {
                Ok(Some(by)) => Why::Held(by),
                _ => Why::Behind {
                    n: waiting,
                    why: waiting_why.clone(),
                },
            };
            return queue_held(
                h,
                Held {
                    path,
                    ops,
                    applied: &applied,
                    base: &now,
                    sha: &loaded.sha,
                    why,
                    plan,
                },
                &block,
                &body(&applied, &after, true, path, words),
            );
        }
        let key = crate::plugin::key(path);
        let kept = keep_for_undo(h, path, &key, &pkg, &changes, &loaded.sha);
        let look = if visible(&applied) {
            look_line(path, &changed_parts(&changes), Some(&after))
        } else {
            String::new()
        };
        // The slides this write changes or makes are this session's own.
        let wrote: Vec<u32> = changed_slides(&changed_parts(&changes), &after)
            .iter()
            .map(|s| s.id)
            .collect();
        let own: Vec<u32> = wrote.iter().copied().chain(ops_targets(ops)).collect();
        let moved = ops.iter().any(|o| o["op"] == "move_slide");
        let edit = package_edit(changes, &note_of(&applied, "deck_edit: "));
        drop(pkg);
        match h.package_write(path, None, Some(&loaded.sha), &edit) {
            Ok(WriteOutcome::Written(new)) => {
                // First, before anything else the call still does: a call
                // stopped after the write must not leave its files unmarked.
                if let Some(p) = plan {
                    let at = h.now_ms();
                    mark_applied(h, |v| opsfile::marked(v, p, path, n, Some(&new), None, at));
                }
                let undo_line = match kept {
                    Ok(k) => finish_undo(h, path, &key, k, &new, loaded.list),
                    Err(why) => {
                        clear_undo(h, &key, path);
                        format!("(No undo for this edit: {why}.)\n")
                    }
                };
                record_written(h, path, after, &new);
                snapshot::claim(&mut Looks(h), session.as_deref(), path, &own);
                // Also the slides it only addressed: a delete, a move or a
                // hide changes no slide's own part.
                let mut said = own.clone();
                if moved {
                    said.push(snapshot::ORDER);
                }
                journal_write(h, path, session.as_deref(), &said, &loaded.sha, &new);
                return Answer::Text(format!(
                    "{block}{path}: {} written.\n{}{undo_line}{look}",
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
                                ops,
                                applied: &applied,
                                base: &now,
                                sha: &loaded.sha,
                                why: Why::Held(by),
                                plan,
                            },
                            &block,
                            &body(&applied, &after, true, path, words),
                        );
                    }
                    Err(e) => {
                        told(h);
                        return Answer::Error(format!(
                            "{block}Nothing was written. {e}{}{}",
                            copy_hint(ops),
                            mail_hint(ops, &e.to_string())
                        ));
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
    let before = match outline::view(&pkg, "", &[]) {
        Ok(d) => d,
        Err(e) => {
            return Answer::Error(format!("Nothing was written: {label} does not read ({e})"))
        }
    };
    let prepared = match h.prepare_pictures(&picture_ops(h, ops)) {
        Ok(Prep::Ready(m)) => m,
        Ok(Prep::Wait { job, text }) => {
            return Answer::Wait {
                job,
                text,
                keep: Value::Null,
            }
        }
        Err(e) => return Answer::Error(format!("Nothing was written. {e}")),
    };
    let files = HostFiles {
        h,
        prepared: &prepared,
        from: parts,
    };
    let applied = {
        let from = h.now_ms();
        let late = || h.now_ms().saturating_sub(from) > APPLY_BUDGET_MS;
        let mut cx = edit::Cx::new(&mut pkg, &files, from);
        cx.late = Some(&late);
        cx.budget = Some(change_budget(&before.snap));
        apply(&mut cx, ops, None)
    };
    let applied = match pkg.failed() {
        Some(e) => Err(e),
        None => applied,
    };
    let applied = match applied {
        Ok(a) => a,
        Err(e) => return Answer::Error(format!("Nothing was written. {e}")),
    };
    let after = match self_check(&pkg, "", &before.slides, &applied) {
        Ok(d) => d,
        Err(e) => {
            return Answer::Error(format!(
                "Nothing was written (the result did not read back: {e}). This is the plugin's fault, not yours: tell the person."
            ))
        }
    };
    let b = body(&applied, &after, false, path, TYPED);
    // What is listed is what is counted (`create` is one of the lines).
    let n = b.done.len();
    if dry {
        return Answer::Text(format!(
            "Would make (dry run, nothing written): {path} from {label}, {}.\n{}",
            queue::changes(n),
            b.text
        ));
    }
    if matches!(source, Source::Theme(_)) {
        h.ensure_themes();
    }
    // Every slide of a new deck is unseen, the template's own too.
    let look = look_line(path, &[], None);
    let edit = package_edit(
        pkg.take_changes(),
        &note_of(&applied, &format!("deck_edit: a new deck from {label}; ")),
    );
    match h.package_write(path, Some(&from), None, &edit) {
        Ok(WriteOutcome::Written(new)) => {
            record_written(h, path, after, &new);
            Answer::Text(format!(
                "{path}: a new deck from {label}, {} written.\n{}{look}",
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

/// The undo record in `path`'s folder: None when there is none (or it does
/// not read), Some(None) when it is another deck's whose path hashes alike.
fn undo_on_disk(h: &dyn Host, key: &str, path: &str) -> Option<Option<Undo>> {
    let u = h
        .output_read(&undo_file(key), 0, 4 << 20)
        .ok()
        .and_then(|b| Undo::from_bytes(&b))?;
    Some((u.path == path).then_some(u))
}

/// `path`'s undo record; another deck's under the same key is treated as
/// absent.
fn read_undo(h: &dyn Host, key: &str, path: &str) -> Option<Undo> {
    match undo_on_disk(h, key, path)? {
        Some(u) => Some(u),
        None => {
            h.log(&format!(
                "pptx: {} holds another deck's undo record; {path} has none",
                undo_file(key)
            ));
            None
        }
    }
}

/// `path`'s undo record removed (never another deck's).
fn clear_undo(h: &dyn Host, key: &str, path: &str) {
    match undo_on_disk(h, key, path) {
        Some(None) => return,
        Some(Some(u)) => {
            let _ = h.output_remove(&u.dir);
        }
        None => {}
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
    let old = match undo_on_disk(h, key, path) {
        Some(None) => {
            let _ = h.output_remove(&u.dir);
            return "(No undo for this edit: another deck's undo record is kept in its place.)\n"
                .into();
        }
        Some(Some(o)) => Some(o),
        None => None,
    };
    u.path = path.to_string();
    u.sha = new.to_string();
    u.list = list;
    u.at = h.now_ms();
    u.session = h.session();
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
        "Undo: deck_edit {{\"path\": {}, \"undo\": true, \"edit\": {}}}, while the file stays as it is now.\n",
        json!(path),
        json!(u.edit())
    )
}

/// `edit`: the edit the caller means to take back, as its answer's Undo line
/// named it. Several agents may be writing one deck (in sessions of their
/// own, or as subagents of one session): only the deck's last edit can be
/// taken back, and only by the one who made it.
fn undo(h: &dyn Host, path: &str, edit: Option<&str>) -> Answer {
    let key = crate::plugin::key(path);
    let Some(u) = read_undo(h, &key, path) else {
        return Answer::Error(format!(
            "There is no deck_edit of {path} to undo: only the last one is kept, while the file stays as it left it."
        ));
    };
    let back = "change it back with deck_edit instead";
    // Its name is the end of the sha256 it produced: 8 hex digits in the
    // Undo line, more of them or the whole of it accepted.
    let named = |e: &str| {
        let e = e.trim().to_ascii_lowercase();
        e.len() >= 8 && u.sha.ends_with(&e)
    };
    match edit {
        Some(e) if !named(e) => {
            return Answer::Error(format!(
                "Not undone: that edit is no longer the last deck_edit of {path} (another one followed it, yours or another agent's), and only the last is kept. To take yours back, {back}."
            ));
        }
        // An edit of this build was answered with its name: without it,
        // which edit is meant cannot be told (subagents of one session are
        // one caller), and one would take back another's.
        None if u.session.is_some() => {
            return Answer::Error(format!(
                "Not undone: say which edit. Send the Undo line of that edit's answer as it was given, {{\"path\": {}, \"undo\": true, \"edit\": \"…\"}}: only the deck's last edit can be taken back, and only by naming it.",
                json!(path)
            ));
        }
        _ => {}
    }
    if u.session.is_some() && u.session != h.session() {
        return Answer::Error(format!(
            "Not undone: the last deck_edit of {path} was made by another agent's session, not by you. Yours is no longer the last one: {back}."
        ));
    }
    // Only a session that has seen what that edit made takes it back: its
    // own edit's answer, or a read since.
    let seen = snapshot::seen(&Looks(h), h.session().as_deref(), path).and_then(|s| s.sha);
    if seen.as_deref() != Some(u.sha.as_str()) {
        return Answer::Error(format!(
            "Not undone: the last deck_edit of {path} is not one you have seen the result of. Read the deck first (deck_read {{\"path\": {}}}), then undo if it is still what you want to take back.",
            json!(path)
        ));
    }
    // Queued edits came after that edit: taking it back under them would
    // reorder what was asked.
    let waiting = load_queue(h, &key, path).waiting();
    if waiting > 0 {
        return Answer::Error(format!(
            "Not undone: {} queued after that edit {} still waiting to be applied to {path}. Undo once they are applied (or the person discards them with the line above the deck), or change it back with deck_edit instead.",
            queue::changes(waiting),
            if waiting == 1 { "is" } else { "are" }
        ));
    }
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
            clear_undo(h, &key, path);
            // A file of operations that edit applied may be applied again.
            mark_applied(h, |v| opsfile::unmarked(v, path, Some(&u.sha), None));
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
            // The slides whose parts it put back, journaled as this
            // session's write, so that others are not told the person did it.
            let mut undone: Vec<u32> = Vec::new();
            match load(h, path) {
                Ok(l) if l.sha == new => {
                    if let Ok(v) = outline::view(&l.pkg, &l.stamp, &[]) {
                        let parts: Vec<String> = u
                            .replaced
                            .iter()
                            .map(|k| k.part.clone())
                            .chain(u.removed.iter().map(|k| k.part.clone()))
                            .collect();
                        undone = changed_slides(&parts, &v).iter().map(|s| s.id).collect();
                        record_look(h, path, &v.snap, Some(&new));
                    }
                }
                _ => t.push_str("(The file changed right after; read it again.)\n"),
            }
            journal_write(h, path, h.session().as_deref(), &undone, &u.sha, &new);
            t.push_str(&look_line(path, &[], None));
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

/// The queue file in `path`'s folder: None when there is none, Some(None)
/// when it belongs to another deck whose path hashes alike.
fn queue_on_disk(h: &dyn Host, key: &str, path: &str) -> Option<Option<Queue>> {
    let b = h.output_read(&queue_file(key), 0, QUEUE_FILE_MAX).ok()?;
    let q = Queue::from_bytes(&b);
    if q.path.as_deref().is_some_and(|p| p != path) {
        return Some(None);
    }
    Some(Some(q))
}

/// `path`'s queue (results older than a week dropped). A file another deck
/// keeps under the same key is treated as absent.
fn load_queue(h: &dyn Host, key: &str, path: &str) -> Queue {
    let mut q = match queue_on_disk(h, key, path) {
        Some(Some(q)) => q,
        Some(None) => {
            h.log(&format!(
                "pptx: {} holds another deck's queue; {path} has none",
                queue_file(key)
            ));
            Queue::default()
        }
        None => Queue::default(),
    };
    q.path = Some(path.to_string());
    q.expire(h.now_ms());
    q
}

/// The queue file and the index, as the queue now is. Never over another
/// deck's queue file.
fn store_queue(h: &dyn Host, path: &str, key: &str, q: &Queue) -> bool {
    if matches!(queue_on_disk(h, key, path), Some(None)) {
        h.log(&format!(
            "pptx: {} holds another deck's queue: {path}'s is not stored",
            queue_file(key)
        ));
        return false;
    }
    let ok = if q.entries.is_empty() && q.results.is_empty() && q.unfit.is_empty() {
        let _ = h.output_remove(&queue_file(key));
        true
    } else {
        let mut q = q.clone();
        q.path = Some(path.to_string());
        h.output_write(&queue_file(key), &q.to_bytes()).is_ok()
    };
    let index = queue::index_with(&h.state_get(QUEUES), path, q, h.now_ms());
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

/// Why an edit queues instead of being written.
enum Why {
    /// PowerPoint has the deck open.
    Held(HoldBy),
    /// Earlier queued edits still wait (`n` operations; `why` they wait):
    /// writing now would put this edit before them.
    Behind { n: usize, why: String },
}

/// Why queued entries wait, when it is not PowerPoint holding the deck.
const WAIT_PICTURE: &str = "a PNG of an SVG they add is still being made";
const WAIT_CHANGING: &str = "the file kept changing while they were applied";
const WAIT_STORE: &str = "the plugin could not store its queue";
const WAIT_TIME: &str = "they are applied at the next deck tool call";
const WAIT_UNKNOWN: &str = "whether PowerPoint has it open could not be checked";

struct Held<'a> {
    path: &'a str,
    ops: &'a [Value],
    applied: &'a Applied,
    base: &'a Snapshot,
    sha: &'a str,
    why: Why,
    /// The files the operations came from: applied once queued.
    plan: Option<&'a opsfile::Plan>,
}

/// The line a queued answer adds when it made slides or shapes.
const IDS_UNSETTLED: &str = "Ids of new slides and shapes may differ once applied (the person may add some first): read the deck again before you address them.\n";

fn queue_held(h: &dyn Host, w: Held, block: &str, b: &Body) -> Answer {
    let path = w.path;
    let lead = match &w.why {
        Why::Held(HoldBy::Office) => format!("PowerPoint has {path} open"),
        Why::Held(HoldBy::App) => {
            format!("PowerPoint on the person's own computer has {path} open")
        }
        Why::Behind { n, .. } => format!(
            "{path} has {} waiting to be applied",
            if *n == 1 {
                "1 earlier change".to_string()
            } else {
                format!("{n} earlier changes")
            }
        ),
    };
    let keep: Vec<bool> = w
        .applied
        .ends
        .iter()
        .map(|(_, e)| matches!(e, End::Done(_)))
        .collect();
    // What ran, not what was sent: an append moved after the last paragraph
    // now is kept as moved, so a replay onto a save with a paragraph more
    // does not land on that paragraph.
    let mut ran: Vec<Value> = w.ops.to_vec();
    for (i, op) in &w.applied.ran {
        if let Some(slot) = ran.get_mut(*i) {
            *slot = op.clone();
        }
    }
    let ops = queue::renumber(&ran, &keep);
    drop(ran);
    let refuse = |why: String| {
        record_look(h, path, w.base, Some(w.sha));
        Answer::Error(format!("{block}{lead}, and {why}"))
    };
    // Never more than a call may send: what is queued is the operations
    // themselves, so a file changed later does not change them.
    if Value::Array(ops.clone()).to_string().len() > edit::OPS_BYTES_MAX {
        return refuse("these changes are too large to queue: nothing was written.".into());
    }
    let key = crate::plugin::key(path);
    // Another deck's queue under the same key: its base files are not
    // written over.
    if matches!(queue_on_disk(h, &key, path), Some(None)) {
        h.log(&format!(
            "pptx: {} holds another deck's queue: {path}'s edit is not queued",
            queue_file(&key)
        ));
        return refuse("its changes could not be queued: nothing was written.".into());
    }
    let mut q = load_queue(h, &key, path);
    if q.entries.len() >= queue::ENTRIES_MAX {
        // Whose they are: an agent among several must know that what it
        // sent before still waits, and that this one edit does not.
        let session = h.session();
        let mine = q.entries.iter().filter(|e| e.session == session).count();
        return refuse(format!(
            "{} edits are already waiting for it to close ({}): nothing was written, and this edit does not wait. Stop sending edits for this deck, tell the person it is open in PowerPoint, and send this one again when it is closed (or they may apply or discard what waits: the line above the deck in Chimaera).",
            queue::ENTRIES_MAX,
            match mine {
                0 => "none of them yours".to_string(),
                n if n == q.entries.len() => "all of them yours".to_string(),
                n => format!("{n} of them yours, the rest other agents'"),
            }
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
    // The look below is written from the snapshot again: not both at once.
    drop(base);
    q.next = n;
    q.entries.push(Entry {
        n,
        session: h.session(),
        at: h.now_ms(),
        ops,
        lines: b.bare.clone(),
        applying: None,
        tries: 0,
        behind: matches!(w.why, Why::Behind { .. }),
    });
    if matches!(w.why, Why::Held(_)) {
        q.wait = None;
    }
    // The queue file is read back whole (`QUEUE_FILE_MAX`): an entry that
    // would take it past that is not queued, rather than lose the others.
    if q.to_bytes().len() > QUEUE_FILE_MAX as usize {
        q.entries.pop();
        let _ = h.output_remove(&base_file(&key, n));
        return refuse(format!(
            "the changes already waiting and these are more than its queue holds: nothing was written, and this edit does not wait. Send it again once PowerPoint has closed the deck{}.",
            if w.plan.is_some() {
                " (the same file then), or send fewer operations in one call"
            } else {
                ", or send fewer operations in one call"
            }
        ));
    }
    if !store_queue(h, path, &key, &q) {
        q.entries.pop();
        let _ = h.output_remove(&base_file(&key, n));
        store_queue(h, path, &key, &q);
        return refuse("its changes could not be queued: nothing was written.".into());
    }
    // It will be applied: its files are not to be applied again (the mark
    // goes if the entry is dropped or discarded).
    if let Some(p) = w.plan {
        let done = b.done.len();
        let at = h.now_ms();
        mark_applied(h, |v| opsfile::marked(v, p, path, done, None, Some(n), at));
    }
    if matches!(w.why, Why::Held(_)) {
        if let Err(e) = h.watch_hold(path) {
            h.log(&format!("pptx: no watch on {path}: {e}"));
        }
    }
    chip(h, path, &q);
    record_look(h, path, w.base, Some(w.sha));
    let n = b.done.len();
    let these = if n == 1 {
        "1 change is".to_string()
    } else {
        format!("{n} changes are")
    };
    let it = if n == 1 { "it" } else { "them" };
    let made = w
        .applied
        .ends
        .iter()
        .any(|(_, e)| matches!(e, End::Done(d) if d.made.is_some()));
    let what = match &w.why {
        Why::Held(_) => format!(
            "{lead}: {these} queued and will be applied when it closes, on top of what is saved then. Do not send {it} again."
        ),
        Why::Behind { why, .. } => format!(
            "{lead} ({why}): {these} queued behind them and will be applied in order, on top of the file as it is then. Do not send {it} again."
        ),
    };
    Answer::Text(format!(
        "{block}{what}\n{}{}",
        b.text,
        if made { IDS_UNSETTLED } else { "" }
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
    /// A picture is being made, the file kept changing, or the queue could
    /// not be stored: try later (why, for the chip and the next edit).
    Later(&'static str),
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
        return One::Later(WAIT_TIME);
    };
    // No agent waits on a replay: a fallback being made leaves the entry
    // queued, and the job's end (or the next settle) replays it.
    let prepared = match h.prepare_pictures(&picture_ops(h, &entry.ops)) {
        Ok(Prep::Ready(m)) => m,
        Ok(Prep::Wait { job, .. }) => {
            h.remember_job(&job, path);
            return One::Later(WAIT_PICTURE);
        }
        Err(e) => return One::Failed(e),
    };
    for attempt in 0..2 {
        let loaded = match load(h, path) {
            Ok(l) => l,
            Err(e) => return One::Failed(e),
        };
        let mut pkg = loaded.pkg;
        let before = match outline::view(&pkg, &loaded.stamp, &[]) {
            Ok(v) => v,
            Err(e) if edit::is_changed(&e) && attempt == 0 => continue,
            Err(e) if edit::is_changed(&e) => return later_or_damaged(h, path, &loaded.sha, &e),
            Err(e) if e == snapshot::OVER => {
                return One::Failed(format!(
                    "{path} grew while it was open: {e} now, so the queued changes can't be applied"
                ))
            }
            Err(e) => return One::Failed(format!("{path} does not read as a deck ({e})")),
        };
        let View {
            snap: now,
            slides: before,
        } = before;
        if replaced(base, &now) {
            return One::Failed(no_longer(path));
        }
        let files = HostFiles {
            h,
            prepared: &prepared,
            from: PartFrom::Deck {
                path,
                sha: loaded.sha.clone(),
            },
        };
        let applied = {
            let from = h.now_ms();
            let late = || h.now_ms().saturating_sub(from) > APPLY_BUDGET_MS;
            let mut cx = edit::Cx::new(&mut pkg, &files, from);
            cx.late = Some(&late);
            cx.budget = Some(change_budget(&now));
            apply(&mut cx, &entry.ops, Some((base, &now)))
        };
        let applied = match pkg.failed() {
            Some(e) if edit::is_changed(&e) && attempt == 0 => continue,
            Some(e) if edit::is_changed(&e) => return later_or_damaged(h, path, &loaded.sha, &e),
            Some(e) => Err(e),
            None => applied,
        };
        let applied = match applied {
            Ok(a) => a,
            Err(e) => return One::Failed(e),
        };
        pkg.trim(0);
        let after = match self_check(&pkg, &loaded.stamp, &before, &applied) {
            Ok(d) => d,
            Err(e) if edit::is_changed(&e) && attempt == 0 => continue,
            Err(e) if edit::is_changed(&e) => return later_or_damaged(h, path, &loaded.sha, &e),
            Err(e) if e == snapshot::OVER => {
                return One::Failed(format!(
                    "with these changes {path} would have more shapes and text than deck_edit can keep track of"
                ))
            }
            Err(e) => return One::Failed(format!("the result did not read back: {e}")),
        };
        drop(before);
        let b = body(&applied, &after, false, path, TYPED);
        let changes = pkg.take_changes();
        let wrote: Vec<u32> = changed_slides(&changed_parts(&changes), &after)
            .iter()
            .map(|s| s.id)
            .chain(ops_targets(&entry.ops))
            .chain(
                entry
                    .ops
                    .iter()
                    .any(|o| o["op"] == "move_slide")
                    .then_some(snapshot::ORDER),
            )
            .collect();
        let after_snap = Box::new(after.snap);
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
            return One::Later(WAIT_STORE);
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
            Ok(WriteOutcome::Written(new)) => {
                let by = q.entries.first().and_then(|e| e.session.clone());
                journal_write(h, path, by.as_deref(), &wrote, &loaded.sha, &new);
                let own: Vec<u32> = wrote
                    .iter()
                    .copied()
                    .filter(|id| *id != snapshot::ORDER)
                    .collect();
                snapshot::claim(&mut Looks(h), by.as_deref(), path, &own);
                return One::Written {
                    done: b.done,
                    left: b.left,
                    before: Box::new(now),
                    after: after_snap,
                };
            }
            Ok(WriteOutcome::Held(_)) => return One::Held,
            Ok(WriteOutcome::Changed(_)) if attempt == 0 => continue,
            Ok(WriteOutcome::Changed(_)) => return One::Later(WAIT_CHANGING),
            Err(e) => {
                let hint = mail_hint(&entry.ops, &e);
                return One::Failed(format!("{e}{hint}"));
            }
        }
    }
    One::Later(WAIT_CHANGING)
}

/// Whether `now` is another deck than `seen` under the same path: it looks
/// regenerated (few of the creation ids left), or fewer than half of the
/// slide ids `seen` had are still there. A person who deleted some slides
/// and added others still has the deck they had.
pub fn replaced(seen: &Snapshot, now: &Snapshot) -> bool {
    if snapshot::regenerated(seen, now).is_some() {
        return true;
    }
    if seen.slides.is_empty() {
        return false;
    }
    let ids: std::collections::HashSet<u32> = now.slides.iter().map(|s| s.id).collect();
    let kept = seen.slides.iter().filter(|s| ids.contains(&s.id)).count();
    kept * 2 < seen.slides.len()
}

fn no_longer(path: &str) -> String {
    format!(
        "this is no longer the deck you read (most of its slides were replaced): deck_read {{\"path\": {}}} first",
        json!(path)
    )
}

/// `base` with the changes from `before` to `after` (a replayed entry's own
/// write) taken in: slides and shapes that write changed, added or removed
/// read as it left them, so a later entry does not take them for a
/// person's change.
fn carry(base: Snapshot, before: &Snapshot, after: &Snapshot) -> Snapshot {
    // Changed in place: a copy would be one more whole snapshot in hand.
    let mut out = base;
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
    replay_until(h, path, apply, over_hold, None)
}

/// `replay`, starting no entry after the first once the host clock reaches
/// `until`.
fn replay_until(
    h: &dyn Host,
    path: &str,
    apply: ApplyFn,
    over_hold: bool,
    until: Option<u64>,
) -> Replayed {
    let key = crate::plugin::key(path);
    let mut q = load_queue(h, &key, path);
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
    // `written`: the entry may have been written (a replay cut off in its
    // write): its files stay marked as applied.
    let drop_first = |q: &mut Queue, why: &str, unfit: &mut Vec<String>, written: bool| {
        let e = q.entries.remove(0);
        let now = h.now_ms();
        q.tell(
            e.session.clone(),
            &queue::dropped_text(path, why, &e.lines, e.behind),
            now,
        );
        unfit.extend(e.lines.iter().cloned());
        let _ = h.output_remove(&base_file(&key, e.n));
        store_queue(h, path, &key, q);
        if !written {
            mark_applied(h, |v| opsfile::unmarked(v, path, None, Some(e.n)));
        }
    };
    let mut first = true;
    while let Some(e) = q.entries.first().cloned() {
        if !first && until.is_some_and(|u| h.now_ms() >= u) {
            q.wait = Some(WAIT_TIME.into());
            break;
        }
        first = false;
        if let Some(was) = &e.applying {
            let now = h.package_read(path, &[], 0, 0).map(|v| v.sha256);
            if now.as_ref() != Ok(was) {
                drop_first(
                    &mut q,
                    "may or may not have been applied (the plugin was interrupted while writing): read the deck and check",
                    &mut unfit,
                    true,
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
                false,
            );
            r.unfit += e.ops.len();
            continue;
        };
        // Each attempt is counted before it starts: an entry whose replays
        // were cut off (the call ran out of time) is not tried forever.
        if e.tries >= queue::TRIES_MAX {
            drop_first(
                &mut q,
                "could not be applied (replaying them ran out of time three times): send them again in smaller pieces",
                &mut unfit,
                false,
            );
            r.unfit += e.ops.len();
            continue;
        }
        if let Some(first) = q.entries.first_mut() {
            first.tries = e.tries + 1;
        }
        if !store_queue(h, path, &key, &q) {
            q.wait = Some(WAIT_STORE.into());
            break;
        }
        let end = replay_one(h, path, &key, &mut q, &base, apply, over_hold);
        // Let go before the later entries' bases are read: what is written
        // comes back as two more whole snapshots (before and after).
        drop(base);
        // Any end but a cut-off is orderly: the count starts again.
        if let Some(first) = q.entries.first_mut() {
            first.tries = 0;
        }
        match end {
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
                            .map(|b| carry(b, &before, &after))
                            .and_then(|b| b.to_bytes());
                        if let Some(bytes) = patched {
                            let _ = h.output_write(&f, &bytes);
                        }
                    }
                }
                q.tell(
                    gone.session.clone(),
                    &queue::result_text(path, when, &done, &left, gone.behind),
                    h.now_ms(),
                );
                // Nothing of it applied: its files were not applied after all.
                if done.is_empty() {
                    mark_applied(h, |v| opsfile::unmarked(v, path, None, Some(gone.n)));
                }
                r.applied += done.len();
                r.unfit += left.len();
                unfit.extend(left);
                // The entry and its result in one store.
                store_queue(h, path, &key, &q);
                let _ = h.output_remove(&base_file(&key, gone.n));
            }
            One::Held => {
                q.wait = None;
                if let Err(e) = h.watch_hold(path) {
                    h.log(&format!("pptx: no watch on {path}: {e}"));
                }
                break;
            }
            One::Later(why) => {
                q.wait = Some(why.into());
                break;
            }
            One::Failed(why) => {
                drop_first(
                    &mut q,
                    &format!("could not be applied: {}", queue::cut(&why)),
                    &mut unfit,
                    false,
                );
                r.unfit += e.ops.len();
            }
        }
    }
    if q.entries.is_empty() {
        q.wait = None;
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

/// Host time one call spends replaying the queues of decks it does not
/// name (checked between entries).
pub const SETTLE_BUDGET_MS: u64 = 1500;

/// Replay what waits for decks PowerPoint no longer holds; watch again the
/// ones it still does (watches do not survive a daemon restart). The deck
/// the call names (`first`) is settled first and whole; the others while
/// `SETTLE_BUDGET_MS` lasts, and past it only their watches are armed
/// again. One state read when nothing waits.
pub fn settle(h: &dyn Host, apply: ApplyFn, first: Option<&str>) {
    let decks = queue::waiting_decks(&h.state_get(QUEUES));
    if decks.is_empty() {
        return;
    }
    let until = h.now_ms().saturating_add(SETTLE_BUDGET_MS);
    if let Some(p) = first.filter(|p| decks.iter().any(|d| d == p)) {
        settle_one(h, p, apply, None);
    }
    for path in decks.iter().filter(|d| Some(d.as_str()) != first) {
        if h.now_ms() >= until {
            if let Ok(Some(_)) = h.held(path) {
                let _ = h.watch_hold(path);
            }
            continue;
        }
        settle_one(h, path, apply, Some(until));
    }
}

/// One deck's queue: replayed when PowerPoint no longer holds it (starting
/// no entry after the first past `until`), its watch armed again when it
/// does.
pub fn settle_one(h: &dyn Host, path: &str, apply: ApplyFn, until: Option<u64>) {
    match h.held(path) {
        Ok(None) => {
            replay_until(h, path, apply, false, until);
        }
        Ok(Some(_)) => {
            let _ = h.watch_hold(path);
        }
        Err(e) => h.log(&format!("pptx: whether {path} is held is unknown: {e}")),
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
    let mut q = load_queue(h, &key, path);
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
            let mut q = load_queue(h, &key, path);
            let n = q.waiting();
            for e in std::mem::take(&mut q.entries) {
                q.tell(
                    e.session.clone(),
                    &queue::dropped_text(
                        path,
                        "were discarded by the person in Chimaera",
                        &e.lines,
                        e.behind,
                    ),
                    h.now_ms(),
                );
                let _ = h.output_remove(&base_file(&key, e.n));
                mark_applied(h, |v| opsfile::unmarked(v, path, None, Some(e.n)));
            }
            q.unfit.clear();
            q.wait = None;
            store_queue(h, path, &key, &q);
            chip(h, path, &q);
            message(format!("Discarded {}.", queue::changes(n)))
        }
        "show" => message(queue::show_text(path, &load_queue(h, &key, path))),
        "dismiss" => {
            let mut q = load_queue(h, &key, path);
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
add_slide {layout, after?, title?, body?, texts?, notes?}: a new slide from a layout of this deck, by its name, with the layout's placeholders (not date, footer or slide number); after: a slide id, \"start\" or \"end\" (default); title fills the title placeholder, body the first body, content or subtitle one; texts: {\"<placeholder idx>\": text}; notes as in set_notes; a text is a string (\\n between paragraphs) or a list of paragraphs, each a string or {\"text\", \"level\", …} with format_text's properties (level 0 to 8, 0 the first); the answer names the new slide's id and its placeholders' ids. A deck whose only layout is Blank: add_slide \"Blank\", then add_text with bullets.
duplicate_slide {slide, after?, keep_animation?}: a copy (right after it by default) with its own notes and a copy of each chart's workbook; pictures are shared; shapes keep their ids and names, and Morph pairs each with its copy while its words and picture stay the same; it keeps the source's animation and transition unless keep_animation: false (for a slide of new content).
delete_slide {slide}: with its notes, and out of its sections and custom shows; refused while another slide links to it.
move_slide {slide, after}: after a slide id, \"start\" or \"end\".
hide_slide {slide, hidden?}: hidden (default true), or false to show it again.
set_notes {slide, text}: the speaker notes, a text as in add_slide whose paragraph objects take text and level only (\"\" clears them).
morph_from {slide, pair?, duration?, after?}: a copy of the slide (right after it by default) with a Morph transition, duration in seconds (default 2); pair: shape ids on the slide to pair by !! names on both slides (a shape not listed whose words or picture change on the copy stops pairing and fades); shapes that share a name always get them; change the copy in the same call through \"@n/<shape id>\".
set_text {shape, text, para?, insert?, from?, cell?, bullets?, level?, align?, bold?, italic?, underline?, size?, color?, line_spacing?, space_before?, space_after?}: the shape's text (a text as in add_slide), or only paragraph para (1-based, one paragraph), or a table cell: [row, col] (1-based); paragraph i keeps old paragraph i's formatting (added ones take the last one's); format_text's properties given here are every written paragraph's (a paragraph object's own win); insert: true puts the text's paragraphs before paragraph para, para = count + 1 or \"end\" appends (so does para = count + 1 without insert): the other paragraphs stay as they are, so add a bullet this way, never by retyping the shape; from: the text you read (with insert, of paragraph para, or the last one when appending), checked first; a chart's text is refused.
format_text {shape, paras?, cell?, text?, bullets?, level?, align?, bold?, italic?, underline?, size?, color?, line_spacing?, space_before?, space_after?, link?}: formatting only, the words stay; paras: 2, \"2-4\" or a list (1-based; all when left out); text: the words whose bold, italic, underline, size, color or link change, the first time they occur in each paragraph (without paras, in the paragraphs that hold them); bullets: \"none\", \"layout\" (back to the layout's), \"number\" or one character (\"•\", \"–\"); level 0 to 8; align: left, center, right, justify; bold, italic, underline: true or false; size: points; color: text1, text2, background1, background2, accent1 to accent6 or six hex digits; line_spacing: a multiple (1.2); space_before, space_after: points; link: a web address (\"https://…\"), a mail link {\"mail\": an address or a list, \"subject\"?, \"cc\"?, \"bcc\"?, \"body\"? (one line)}, or \"none\" to take it off (hover links too); the answer names a link it takes off or replaces.
set_link {shape, link}: a click on the shape (a box, a picture, a group) opens link, as in format_text; a link to another slide is made in PowerPoint.
set_box {shape, x?, y?, w?, h?, rot?}: at least one; inches as deck_read prints them, rot in degrees; a shape in a group is refused (move the group).
rename {shape, to}.
delete_shape {shape}: a group with what it holds; the effects that target it go too.
z_order {shape, to}: front, back, forward or backward, within its slide or group.
add_text {slide, box, text, name?, size?, bold?, italic?, underline?, color?, align?, bullets?}: a text box; text as in add_slide (paragraph objects take format_text's properties); size in points (1 to 400); bold, italic, underline: true or false; color as in format_text; align: left, center, right or justify; bullets as in format_text, for every paragraph: a list gets real bullets, never typed \"• \".
add_table {slide, box, rows, header?, name?}: rows: lists of cell texts (50 rows, 20 columns at most; short rows are padded); header (default true) styles the first row as a header.
add_picture {slide, file, box | placeholder, fit?, name?, alt?, as?, group?, color?}: a PNG, JPEG or SVG from the workspace, in a box or in an empty picture, content or body placeholder (\"257/4\"); fit: contain (default, all of it inside) or cover (fills, cropped); alt: alt text; an SVG is stored with a PNG fallback: the PNG beside it with the same name, else one LibreOffice makes (the call waits for it). as: \"shapes\" (an SVG file, with `box`) places the drawing as native PowerPoint shapes in one group: editable, its labels live text, its parts named as the SVG names them (an id, a title, a label, schematic-figure's data-part) so you can animate or recolour one (the answer lists them); group: false (with as: \"shapes\"; no name or alt then) puts the drawing's top-level parts on the slide loose instead of in one group, each named one called \"!!<name>\", which is what a Morph between two versions of a drawing needs (Morph pairs a top-level !! shape with its namesake on the other slide; one group fades as a whole, and a part inside another part moves with it); it does this only when nothing visible would be lost (flat drawings, icons, plots up to 800 objects), and otherwise places the picture and says why in one line. color (with as: \"shapes\"): a theme colour (tx1, accent1…) or #RRGGBB for what the SVG draws in currentColor.
add_icon {slide, icon, box, color?, style?, name?}: an icon from an installed icon pack, by the reference deck_icons lists (\"lucide/dna\"), fitted inside `box` as native shapes (one group, or one shape) that take the theme's text colour, or `color` (a theme colour like accent1, or #RRGGBB), where the icon is drawn in one colour; a drawing with colours of its own keeps them. `style`: one of the icon's styles. An icon the rule would not draw faithfully as shapes goes on as an SVG picture, and the answer says why. Its credit line is written into the slide's notes when its licence requires credit, and the answer says so.
replace_picture {shape, file}: a picture's file (or a shape filled with a picture, PNG or JPEG only); place, size, crop, name and animation stay; the new image pairs across a Morph only by a !! name on both slides (rename).
set_transition {slide, transition, from?}: as deck_read prints it (\"fade 0.7s\", \"push dir=u 1s after 3s\", \"morph by-object 1.5s\") or \"none\"; written: fade, fade-black, cut, cut-black, push, wipe, cover, pull, split, randomBar, zoom, checker and morph; from: the transition you read, checked first.
add_effect {slide, effect, at?}: one effect as a timeline line writes it, its trigger in front (\"click: fly-in from-left #5 ¶2 0.5s\", \"with: fade-in #7\", \"after +0.2s: spin 90° #7 2s\"); at: \"2\" appends to click 2, \"2.1\" inserts before click 2's first effect, \"0\" is the on-load step; no at: a click effect opens a new click at the end, a with or after effect joins the last step; an amount goes right after the name (\"click: grow-shrink 150% #7 2s\", under 100% shrinks; \"with: spin 90° #7\"); transparency is written at 50% and fill-color/2 in accent 2, no other amount or colour; an effect line's refusal ends with the form that effect takes and a line that is written.
remove_effect {slide, at, from?}: at: \"step.index\" as keep lines number them (\"2.1\": click 2's first effect, keep effects counted); from: the effect as you read it, checked first.
set_timeline {slide, timeline, from?}: the slide's whole timeline in deck_read's text (\"1 click: fade-in #3 ¶1\\n2 click: fade-in #3 ¶2\"), each effect as add_effect takes it: = lines are skipped, a transition: line sets the transition, trigger and keep lines stay as they are or are left out; from: the timeline you read, checked first.";

/// The host offers at most this much of a tool's description
/// (`TOOL_DESCRIPTION_MAX` in Chimaera's plugin runtime); the rest is cut.
pub const DESCRIPTION_MAX: usize = 2 << 10;
/// A tool's input schema over this refuses the plugin (`TOOL_SCHEMA_MAX`).
pub const SCHEMA_MAX: usize = 16 << 10;

/// What one call's changes may hold (`Pkg::changed_bytes`: each changed
/// part's old and new bytes) on a deck with no snapshot to speak of, and on
/// one at the look's bound.
pub const CHANGE_BUDGET_LIGHT: u64 = 24 << 20;
pub const CHANGE_BUDGET_AT_BOUND: u64 = 8 << 20;

/// The bytes one call's changes may hold on the deck whose snapshot is
/// `snap`. A call holds what the deck's snapshots take (two whole ones and
/// the deck after, when someone else wrote) and about as much again as it
/// changes: measured natively, a deck of text boxes at 99 % of the bound
/// holds 33.5 MiB with one slide changed, 41.2 MiB with all 8.9 MiB of its
/// slides; a deck of drawings at 99 % 20.3 and 40.3 MiB with 20.8 MiB
/// changed; a light deck 3.9 MiB with one slide, 21 MiB with 16.8 MiB.
/// So the budget shrinks with the snapshot's weight, from 24 MiB to 8 MiB
/// at the bound: the worst call stays near 40 MiB of the instance's 64.
pub fn change_budget(snap: &Snapshot) -> u64 {
    let w: usize = snap.slides.iter().map(Snapshot::slide_weight).sum();
    let share = w.min(snapshot::BYTES_MAX) as u64;
    let span = CHANGE_BUDGET_LIGHT - CHANGE_BUDGET_AT_BOUND;
    CHANGE_BUDGET_LIGHT - span * share / snapshot::BYTES_MAX as u64
}

/// Guest time one call may spend applying operations, by the host clock:
/// past it `apply` refuses the call in words (the component is stopped at
/// 5 s, and reading the deck and checking the result take their share).
pub const APPLY_BUDGET_MS: u64 = 2_500;

/// What to do when the host refuses a write that copied a slide: the copy
/// repeats the slide's relationships, and a host may refuse to ADD an
/// external link other than a web or mail link, a linked picture or film,
/// or an action. A mail link the deck already has is a repeat, which every
/// host takes (one older than Chimaera 0.79.0 refuses only a new one).
fn copy_hint(ops: &[Value]) -> &'static str {
    let copies = ops
        .iter()
        .any(|o| matches!(o["op"].as_str(), Some("duplicate_slide" | "morph_from")));
    if copies {
        " If it refused something the copied slide holds (a file link, a linked picture or film, an action button): make that copy in PowerPoint, or take the link off the slide first."
    } else {
        ""
    }
}

/// The first Chimaera whose `package-write` adds a mail link (chimaera
/// #435, in v0.79.0).
const MAIL_LINKS_FROM: &str = "0.79.0";

/// What to say when the host refused a write that adds a mail link this
/// tool built: a host older than `MAIL_LINKS_FROM` refuses every new one
/// (its refusal names the `mailto:` target without saying what a mail
/// link may hold, which a newer host adds).
fn mail_hint(ops: &[Value], refusal: &str) -> String {
    let mails = ops.iter().any(|o| {
        matches!(o["op"].as_str(), Some("format_text" | "set_link"))
            && edit::link::want(&o["link"]).is_ok_and(|w| w.is_mail())
    });
    // The older host's own words for a new mail hyperlink: "a link to
    // mailto:… (hyperlink relationship in …" (seen live on chimaera
    // 80bd51ea), the target quoted or not. A newer host adds what a mail
    // link may hold; its refusal of a mail address used as a picture,
    // media or data source is about something else.
    let low = refusal.to_ascii_lowercase();
    let old_refusal = ["a link to mailto:", "a link to \"mailto:"]
        .iter()
        .any(|w| low.contains(w))
        && low.contains("hyperlink")
        && low.contains("relationship in");
    if mails
        && old_refusal
        && !low.contains("a mail link may hold")
        && !low.contains("used as a picture, media or data source")
    {
        let stop = if refusal.trim_end().ends_with('.') {
            ""
        } else {
            "."
        };
        format!(
            "{stop} This Chimaera does not take mail links yet (Chimaera {MAIL_LINKS_FROM} or later does): send the operations again without the mail link, or with a web link, or update Chimaera."
        )
    } else {
        String::new()
    }
}

/// `deck_edit`'s description: how it works, within what the host offers.
/// Each operation's arguments (`OP_LINES`) ride in the `ops` parameter's
/// description, which the host does not cut.
pub fn description() -> String {
    format!(
        "CHANGE an existing .pptx IN PLACE: use this for a deck that exists, not python-pptx (which cannot write animation or SVG pictures, and can write over a deck open in PowerPoint). Call deck_read on the deck first: deck_edit refuses a deck you have not read. A slide is its id as deck_read prints it (257), a shape \"<slide id>/<shape id>\" (\"257/5\"; name and cid beside it are checks), and what an earlier operation of the same call made \"@2\" (\"@2/3\": shape 3 on the slide operation 2 made). Boxes are {{x, y, w, h}} in inches. Each operation is a small change; the rest of the file stays byte for byte, and the person can keep working on it in PowerPoint. The answer names every new id and prints the timeline of each slide whose animation changed. After your last deck_edit: render_slides and look. When the file changed since your last look, the answer starts with what changed: the person's changes stay, an operation whose target they changed is left out and says so, the others apply. While PowerPoint has the deck open, the changes queue and apply when it closes, on top of what was saved then (the answer says so: do not send them again). dry_run: true says what would change and writes nothing. undo: true with edit (the Undo line of an edit's answer, no ops) takes that edit back while it is the deck's last and the file is as it left it. A first operation {{\"op\": \"create\", \"theme\": \"<id>\"}} or {{\"op\": \"create\", \"template\": \"<workspace .pptx or .potx>\"}} makes a new deck at path (the workspace's template or theme when neither is given; themes: {}); the operations after it fill it. Operations: {}. Each one's arguments are in the description of ops. Many changes a script worked out: ops_file.",
        theme_ids(),
        edit::OPS.join(", ")
    )
}

/// The `ops_file` parameter: when to use it, the loop, the two safety rules.
const OPS_FILE_SAID: &str = "Many deck_edit changes sent as one call, written by a script instead of typed: use it when a script has already worked out the changes (new titles from a table, the same fix on 40 slides), not for a few (type those in ops). Give a workspace .json file, or up to 8 that are applied as one edit in the order given; 256 operations in all. A file holds what ops holds, without create: a list of operations, or {\"planned\": \"<sha256 of the deck file the script read>\", \"ops\": [...]}; \"@2\" in a file is what operation 2 of that file made. The loop: the script reads the deck and writes the file; send it with dry_run: true when the plan is new, then without; then render_slides and look. What keeps it safe: state planned, computed from the same bytes the script read. An operation whose target someone changed since then is left out and named, and the rest land; a plan from a version that is no longer known is refused, and so is a file older than the deck that states no planned. A file is applied to a deck once: sent again it is refused (run the script again for a new plan, or type the changes in ops). A call that would rewrite too much of a large deck at once is refused and says how many operations fit: send the rest in the next call.";

pub fn schema() -> Value {
    json!({"type": "object", "properties": {
        "path": {"type": "string", "description": "The .pptx file, workspace-relative"},
        "ops": {"type": "array", "items": {"type": "object"}, "description": format!("The operations, in order (64 at most), each {{\"op\": \"<name>\", …}}, like {{\"op\": \"set_text\", \"shape\": \"257/5\", \"text\": \"…\"}}:\n{OP_LINES}")},
        "ops_file": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}], "description": OPS_FILE_SAID},
        "dry_run": {"type": "boolean", "description": "Say what would change; write nothing"},
        "undo": {"type": "boolean", "description": "Take back this deck's last deck_edit (no ops), named by edit"},
        "edit": {"type": "string", "description": "With undo: which edit, as its answer's Undo line names it (required); refused once another edit followed"},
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
        /// Host time one package write takes (ms on the clock).
        write_ms: Cell<u64>,
        /// Workspace folders.
        dirs: RefCell<BTreeSet<String>>,
        /// A state key whose keeping stops the call (a panic): the call was
        /// cut off there.
        stop_at: RefCell<Option<String>>,
    }

    /// A deck's file as a zip of its parts, stored.
    fn zip_of(f: &File) -> Vec<u8> {
        let mut w = zip::Writer::new();
        for (n, b) in &f.parts {
            w.stored(n, b).unwrap();
        }
        w.finish()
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
            if self.dirs.borrow().contains(path) {
                return Ok((0, 1, true));
            }
            if let Some((b, mtime)) = self.ws.borrow().get(path) {
                return Ok((b.len() as u64, *mtime, false));
            }
            let files = self.files.borrow();
            let f = files.get(path).ok_or(format!("{path}: no such file"))?;
            Ok((zip_of(f).len() as u64, f.mtime, false))
        }
        fn read_at(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String> {
            // A deck is read by range as the zip it is on disk.
            if let Some(f) = self.files.borrow().get(path) {
                let b = zip_of(f);
                let from = (offset as usize).min(b.len());
                return Ok(b[from..(from + cap as usize).min(b.len())].to_vec());
            }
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
            self.clock.set(self.clock.get() + self.write_ms.get());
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
            if self.stop_at.borrow().as_deref() == Some(key) {
                panic!("the call is cut off at {key}");
            }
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
        cx: &mut edit::Cx<'_, '_>,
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
                    cx.pkg.remove(op["slide"].as_str().unwrap())?;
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

    /// The Undo line of the deck's last edit, as its answer gave it (no
    /// `edit` when there is no record: the call says so).
    fn undo_args(f: &Fake) -> Value {
        let key = crate::plugin::key(PATH);
        match read_undo(f, &key, PATH) {
            Some(u) => json!({"path": PATH, "undo": true, "edit": u.edit()}),
            None => json!({"path": PATH, "undo": true}),
        }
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
        assert!(t.contains("Timeline of slide 1 (id 256) now:"), "{t}");
        // The Undo line names the edit by the end of the sha256 it produced.
        let edit = f.sha(PATH)[56..].to_string();
        assert!(
            t.ends_with(&format!("Undo: deck_edit {{\"path\": \"talk.pptx\", \"undo\": true, \"edit\": \"{edit}\"}}, while the file stays as it is now.\nNot rendered since this change: render_slides {{\"path\": \"talk.pptx\", \"builds\": \"id:256\"}} (click by click) and look before you answer.\n")),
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
                "Nothing was written (the result did not read back: slide id 9999 is not in it)"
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

    /// The render line ends an answer that wrote the file, and only that:
    /// a dry run and a queued edit changed nothing an agent could look at.
    #[test]
    fn only_an_answer_that_wrote_ends_with_the_render_line() {
        const LINE: &str = "Not rendered since this change: render_slides {\"path\": \"talk.pptx\"";
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let dry = ok(run(
            &f,
            json!({"path": PATH, "dry_run": true, "ops": [rename("256/2", "Heading")]}),
        ));
        assert!(!dry.contains("Not rendered"), "{dry}");
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Heading")]}),
        ));
        assert_eq!(t.matches("Not rendered").count(), 1, "{t}");
        assert!(
            t.ends_with(&format!(
                "{LINE}, \"builds\": \"id:256\"}} (click by click) and look before you answer.\n"
            )),
            "{t}"
        );
        let u = ok(run(&f, undo_args(&f)));
        assert!(
            u.ends_with(&format!("{LINE}}} and look before you answer.\n")),
            "{u}"
        );
        let q = queued(&f, "256/3", "Queued");
        assert!(!q.contains("Not rendered"), "{q}");
    }

    /// The line names the slides whose part or relationships changed: by
    /// position with `slides`, those with clicks by id with `builds`; none
    /// (an order change) or more than one answer shows, and it asks for the
    /// deck.
    #[test]
    fn the_render_line_names_the_changed_slides_and_their_clicks() {
        const END: &str = " and look before you answer.\n";
        let mut deck = edit::testkit::pkg_of(&edit::testkit::corpus("emphasis"))
            .deck()
            .unwrap();
        assert!(deck.slides.len() == 4 && deck.slides.iter().all(|s| s.timeline.clicks() > 0));
        // More slides with clicks than one builds answer shows: at full size.
        let four: Vec<String> = deck.slides.iter().map(|s| s.part.clone()).collect();
        assert!(four.len() > crate::builds::SLIDES_MAX);
        assert_eq!(
            look_line("d.pptx", &four, Some(&View::of_deck(&deck))),
            format!("Not rendered since this change: render_slides {{\"path\": \"d.pptx\", \"slides\": \"id:{},id:{},id:{},id:{}\"}}{END}", deck.slides[0].id, deck.slides[1].id, deck.slides[2].id, deck.slides[3].id)
        );
        // Slide 1 without clicks, slides 2 to 4 with.
        deck.slides[0].timeline.steps.clear();
        let part = |n: usize| deck.slides[n].part.clone();
        let rels = |n: usize| {
            "ppt/slides/_rels/".to_string() + part(n).rsplit('/').next().unwrap() + ".rels"
        };
        let id = |n: usize| deck.slides[n].id;
        // A plain slide, found by its relationships part: by id, as every slide.
        assert_eq!(
            look_line("a \"b\".pptx", &[rels(0)], Some(&View::of_deck(&deck))),
            format!("Not rendered since this change: render_slides {{\"path\": \"a \\\"b\\\".pptx\", \"slides\": \"id:{}\"}}{END}", id(0))
        );
        // A slide with clicks: click by click, by id.
        assert_eq!(
            look_line("d.pptx", &[part(1)], Some(&View::of_deck(&deck))),
            format!("Not rendered since this change: render_slides {{\"path\": \"d.pptx\", \"builds\": \"id:{}\"}} (click by click){END}", id(1))
        );
        // Both kinds: both calls, one line.
        let both = look_line("d.pptx", &[part(0), part(2)], Some(&View::of_deck(&deck)));
        assert_eq!(
            both,
            format!("Not rendered since this change: render_slides {{\"path\": \"d.pptx\", \"slides\": \"id:{}\"}}, render_slides {{\"path\": \"d.pptx\", \"builds\": \"id:{}\"}} (click by click){END}", id(0), id(2))
        );
        assert_eq!(both.lines().count(), 1);
        // No slide's own part (an order change), or no deck (an undo): the deck.
        for t in [
            look_line(
                "d.pptx",
                &["ppt/presentation.xml".into()],
                Some(&View::of_deck(&deck)),
            ),
            look_line("d.pptx", &[], None),
        ] {
            assert_eq!(
                t,
                format!(
                    "Not rendered since this change: render_slides {{\"path\": \"d.pptx\"}}{END}"
                )
            );
        }
        // A hidden slide before a named one: its place in the show may not
        // be the render's page, so the deck. A changed slide that is itself
        // the hidden one is still named.
        let (p1, p2) = (part(0), part(2));
        deck.slides[1].hidden = true;
        assert_eq!(
            look_line("d.pptx", &[p2], Some(&View::of_deck(&deck))),
            format!("Not rendered since this change: render_slides {{\"path\": \"d.pptx\"}}{END}")
        );
        assert!(look_line("d.pptx", &[p1], Some(&View::of_deck(&deck)))
            .contains(&format!("\"slides\": \"id:{}\"", deck.slides[0].id)));
        // Speaker notes change no picture; anything else does.
        let ran = |names: &[&str]| Applied {
            ends: names
                .iter()
                .map(|n| (n.to_string(), End::Done(edit::Done::line("x"))))
                .collect(),
            ..Applied::default()
        };
        assert!(!visible(&ran(&["set_notes", "set_notes"])));
        assert!(visible(&ran(&["set_notes", "set_text"])));
        assert!(!visible(&Applied {
            ends: vec![("set_text".into(), End::Left("changed".into()))],
            ..Applied::default()
        }));
        // More changed slides than one answer shows at full size: the deck.
        let wide = edit::testkit::pkg_of(&edit::testkit::corpus("transitions"))
            .deck()
            .unwrap();
        let every: Vec<String> = wide.slides.iter().map(|s| s.part.clone()).collect();
        assert!(every.len() > LOOK_MAX);
        assert_eq!(
            look_line("d.pptx", &every, Some(&View::of_deck(&wide))),
            format!("Not rendered since this change: render_slides {{\"path\": \"d.pptx\"}}{END}")
        );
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
        settle(&f, &fake_apply, None);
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
        settle(&f, &fake_apply, None);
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
            let mut q = load_queue(f, &key, PATH);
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
        settle(&f, &fake_apply, None);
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
        settle(&f, &fake_apply, None);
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
            m.starts_with("Waiting until PowerPoint closes talk.pptx: rename: slide 256 #3"),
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
        settle(&f, &fake_apply, None);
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
            format!(
                "{} changes waiting until PowerPoint closes",
                queue::ENTRIES_MAX
            )
        );
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "more")]}),
        ));
        assert!(e.contains(&format!("PowerPoint has talk.pptx open, and {} edits are already waiting for it to close (all of them yours): nothing was written, and this edit does not wait.", queue::ENTRIES_MAX)), "{e}");
        // An edit that does not fit the file as it is says that queued edits are not in it yet.
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/99", "none")]}),
        ));
        assert!(e.contains("still queued and not in the file yet"), "{e}");
        // They replay in order: the last name stands.
        f.held.borrow_mut().clear();
        let r = replay(&f, PATH, &fake_apply, false);
        assert_eq!(r.applied, queue::ENTRIES_MAX);
        assert!(f
            .part(SLIDE)
            .contains(&format!("name=\"Q{}\"", queue::ENTRIES_MAX - 1)));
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
        let e = err(run(&f, undo_args(&f)));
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
                {"op": "delete_slide", "slide": "docProps/thumbnail.jpeg"},
                {"op": "delete_slide", "slide": "docProps/app.xml"},
            ]}),
        ));
        assert!(
            t.contains("4 changes written") && t.contains("Undo:"),
            "{t}"
        );
        assert_ne!(f.parts(PATH), before);
        let t = ok(run(&f, undo_args(&f)));
        assert_eq!(
            t,
            format!(
                "Undone: all {} parts match the deck before that edit.\nNot rendered since this change: render_slides {{\"path\": \"talk.pptx\"}} and look before you answer.\n",
                before.len()
            )
        );
        assert_eq!(f.parts(PATH), before);
        // The record is gone, and the look is the file now.
        assert!(err(run(&f, undo_args(&f))).contains("no deck_edit"));
        assert_eq!(seen_sha(&f, PATH), Some(f.sha(PATH)));
        assert!(f.output.borrow().keys().all(|k| !k.contains("/undo")));
        // Another change since the edit: undo refuses.
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Y")]}),
        ));
        f.person(SLIDE, "name=\"Body\"", "name=\"Mine\"");
        let e = err(run(&f, undo_args(&f)));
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
        let e = err(run(&f, undo_args(&f)));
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
        // What is listed is what is counted: `create` is the one line.
        assert!(
            t.starts_with(
                "new.pptx: a new deck from the Academic theme, 1 change written.\n  1 create: a new deck\n"
            ),
            "{t}"
        );
        assert_eq!(t.lines().filter(|l| l.starts_with("  ")).count(), 1, "{t}");
        let t = ok(run(
            &f,
            json!({"path": "two.pptx", "ops": [
                {"op": "create", "theme": "academic"},
                {"op": "add_text", "name": "ppt/extra.xml", "text": "<a/>"},
            ]}),
        ));
        assert!(
            t.starts_with("two.pptx: a new deck from the Academic theme, 2 changes written.\n  1 create: a new deck\n  2 add_text:"),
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

    /// A host older than Chimaera 0.79.0 refuses every new mail link: the
    /// refusal of one `deck_edit` built says so; a newer host's refusal
    /// (it says what a mail link may hold) and a web link's get nothing.
    #[test]
    fn a_refused_mail_link_names_the_chimaera_that_takes_one() {
        let mail =
            [json!({"op": "format_text", "shape": "1/2", "link": {"mail": "a@example.org"}})];
        let web = [json!({"op": "set_link", "shape": "1/2", "link": "https://example.org"})];
        let old = "deck.pptx: the write adds active content Office could run or open: a link to \"mailto:a@example.org\" (\"hyperlink\" relationship in ppt/slides/_rels/slide1.xml.rels). A write may change …; nothing was written";
        let new = "… a link to \"mailto:a@example.org\" (hyperlink relationship in …; a mail link may hold plain addresses and one subject, cc, bcc and body of one line, nothing else) …";
        let h = mail_hint(&mail, old);
        assert!(h.starts_with(". This Chimaera"), "{h}");
        assert!(
            h.contains(
                "This Chimaera does not take mail links yet (Chimaera 0.79.0 or later does)"
            ),
            "{h}"
        );
        assert_eq!(mail_hint(&mail, new), "");
        // Seen live on chimaera 80bd51ea: the target unquoted.
        let live = "seminar.pptx: the write adds active content Office could run or open: a link to mailto:a.researcher@example.org?subject=Flowering%20seminar (hyperlink relationship in ppt/slides/_rels/slide1.xml.rels). A write may change any text, …; nothing was written";
        assert!(mail_hint(&mail, live).starts_with(". This Chimaera"));
        // A 0.79 host's refusal of a mail address used as a picture source.
        let source = "deck.pptx: the write adds active content Office could run or open: a mail address used as a picture, media or data source (mailto:a@example.org in ppt/slides/slide1.xml). A write may change …; nothing was written";
        assert_eq!(mail_hint(&mail, source), "");
        assert_eq!(mail_hint(&web, old), "");
        assert_eq!(mail_hint(&mail, "a link to \"file:///x\""), "");
        assert!(!copy_hint(&[json!({"op": "duplicate_slide", "slide": 1})]).contains("mail"));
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

    #[test]
    fn the_manual_and_the_key_table_name_the_same_keys() {
        // Each OP_LINES line's {…} is its row of edit::OP_KEYS, less `op`,
        // and less `name` and `cid` beside a `shape` (checks the
        // description explains once).
        for line in OP_LINES.lines() {
            let (name, rest) = line.split_once(" {").unwrap();
            let inner = rest.split_once('}').unwrap().0;
            let mut said: Vec<&str> = inner
                .split([',', '|'])
                .map(|k| k.trim().trim_end_matches('?'))
                .collect();
            let mut keys = edit::op_keys(name).unwrap_or_else(|| panic!("{name}: no row"));
            keys.retain(|k| *k != "op");
            if said.contains(&"shape") {
                said.extend(["name", "cid"]);
            }
            said.sort_unstable();
            said.dedup();
            keys.sort_unstable();
            assert_eq!(said, keys, "{name}");
        }
        assert_eq!(OP_LINES.lines().count(), edit::OPS.len());
        assert_eq!(
            edit::op_keys("create").unwrap(),
            ["op", "theme", "template"]
        );
    }

    /// Every JSON object in `text` that starts with `{"<first>"` (it may
    /// span lines), as written.
    fn objects_in<'t>(text: &'t str, first: &str) -> Vec<&'t str> {
        let open = format!("{{\"{first}\"");
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(at) = text[from..].find(&open).map(|i| i + from) {
            let (mut depth, mut quoted, mut escaped) = (0i32, false, false);
            let mut end = None;
            for (i, c) in text[at..].char_indices() {
                match c {
                    _ if escaped => escaped = false,
                    '\\' if quoted => escaped = true,
                    '"' => quoted = !quoted,
                    '{' if !quoted => depth += 1,
                    '}' if !quoted => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(at + i + 1);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let end = end.unwrap_or_else(|| panic!("unclosed: {}", &text[at..]));
            out.push(&text[at..end]);
            from = end;
        }
        out
    }

    #[test]
    fn every_example_operation_in_the_guide_and_the_skill_takes_known_keys() {
        let guide = include_str!("guide.md");
        let skill = include_str!("../agent/skills/decks/SKILL.md");
        let ops_said = schema()["properties"]["ops"]["description"]
            .as_str()
            .unwrap()
            .to_string();
        let texts = [
            ("guide.md", guide.to_string(), 16),
            ("SKILL.md", skill.to_string(), 7),
            ("deck_edit's description", description(), 2),
            ("the ops parameter", ops_said, 1),
        ];
        for (whose, text, least) in &texts {
            // `{"op": "<name>", …}` is the pattern, not an example.
            let ops: Vec<&str> = objects_in(text, "op")
                .into_iter()
                .filter(|ex| !ex.starts_with("{\"op\": \"<name>\""))
                .collect();
            assert!(ops.len() >= *least, "{whose}: {} examples", ops.len());
            for ex in ops {
                let op: Value = chimaera_plugin_api::serde_json::from_str(ex)
                    .unwrap_or_else(|e| panic!("{whose}: {ex} is no JSON: {e}"));
                if let Err(f) = edit::check_keys(&op) {
                    panic!("{whose}: {ex}: {}", f.text());
                }
                let name = op["op"].as_str().unwrap_or("");
                assert!(edit::op_keys(name).is_some(), "{whose}: {ex}: no such op");
                if !op["link"].is_null() {
                    if let Err(e) = edit::link::want(&op["link"]) {
                        panic!("{whose}: {ex}: {e}");
                    }
                }
            }
            // A paragraph object shown on its own.
            for ex in objects_in(text, "text") {
                let Ok(p) = chimaera_plugin_api::serde_json::from_str::<Value>(ex) else {
                    continue;
                };
                let op = json!({"op": "set_text", "shape": "1/2", "text": [p]});
                if let Err(f) = edit::check_keys(&op) {
                    panic!("{whose}: {ex}: {}", f.text());
                }
            }
        }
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

    fn file_deck(f: &Fake) -> crate::pptx::Deck {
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
        settle(&f, &edit::apply, None);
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
        let head = format!("(id {slide}) now:");
        t.lines()
            .skip_while(|l| !(l.starts_with("Timeline of slide ") && l.ends_with(&head)))
            .skip(1)
            .take_while(|l| l.starts_with("  "))
            .map(|l| l.trim().to_string())
            .filter(|l| !l.starts_with("Show the person each click: "))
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
        assert!(
            t.contains("  Show the person each click: ![slide 2 after click 5](talk.pptx#slide=id:258&click=5) (click=0 to 5, one per line)\n"),
            "{t}"
        );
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
        // A with: effect on a line of its own is refused with its click's
        // line, the effect after " ; ".
        let lone = format!("1 click: fade-in #{body} ¶1\nwith: fade-in #{body} ¶2");
        let m = err(real(
            &f,
            &json!({"path": PATH, "ops": [{"op": "set_timeline", "slide": 257, "timeline": lone}]}),
        ));
        assert!(
            m.starts_with("Nothing was written. operation 1 (set_timeline): line 2: ")
                && m.contains(&format!(
                    "line 1 as \"1 click: fade-in #{body} ¶1 ; with: fade-in #{body} ¶2\""
                )),
            "{m}"
        );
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
        let t = ok(real(&f, &undo_args(&f)));
        assert!(t.starts_with("Undone: all "), "{t}");
        assert_eq!(f.parts(PATH), after_one);

        // And the big call undone on its own: every part as before it.
        let f = Fake::new();
        big_call(&f);
        let t = ok(real(&f, &undo_args(&f)));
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

    // ---- the review's findings ----

    /// A deck at `path` (made once), read, held, and one rename queued.
    fn queue_on(f: &Fake, path: &str, to: &str) {
        if !f.files.borrow().contains_key(path) {
            f.put(path, unzip(&corpus("paragraphs")));
        }
        read_deck(f, path);
        f.held.borrow_mut().insert(path.into());
        let t = ok(run(f, json!({"path": path, "ops": [rename("256/3", to)]})));
        assert!(t.contains("queued"), "{t}");
    }

    fn named(f: &Fake, path: &str, name: &str) -> bool {
        String::from_utf8(f.parts(path)[SLIDE].clone())
            .unwrap()
            .contains(&format!("name=\"{name}\""))
    }

    /// T4: the deck a call names settles first and whole; the others only
    /// while the budget lasts, checked between entries; held ones are
    /// watched again either way.
    #[test]
    fn settling_names_its_own_deck_first_and_spends_a_budget_on_the_rest() {
        let f = Fake::new();
        queue_on(&f, "a.pptx", "Q1");
        queue_on(&f, "a.pptx", "Q2");
        for p in ["b.pptx", "c.pptx", "d.pptx"] {
            queue_on(&f, p, "Q1");
        }
        f.held.borrow_mut().clear();
        f.held.borrow_mut().insert("d.pptx".into());
        let watched = f.watched.borrow().len();
        // Each write takes a second of the host's time.
        f.write_ms.set(1000);
        settle(&f, &fake_apply, Some("c.pptx"));
        // c first; then a's first entry (1 s spent); its second, and b, are
        // past the 1.5 s.
        assert_eq!(f.writes.get(), 2);
        assert!(named(&f, "c.pptx", "Q1") && named(&f, "a.pptx", "Q1"));
        assert!(!named(&f, "b.pptx", "Q1") && !named(&f, "a.pptx", "Q2"));
        assert_eq!(f.watched.borrow().len(), watched + 1);
        assert_eq!(f.watched.borrow().last().unwrap(), "d.pptx");
        assert_eq!(
            queue::waiting_decks(&f.state_get(QUEUES)),
            ["a.pptx", "b.pptx", "d.pptx"]
        );
        // What is left waits for the next call, and goes then.
        f.write_ms.set(0);
        settle(&f, &fake_apply, Some("b.pptx"));
        assert!(named(&f, "b.pptx", "Q1") && named(&f, "a.pptx", "Q2"));
        assert_eq!(queue::waiting_decks(&f.state_get(QUEUES)), ["d.pptx"]);
    }

    fn cut_off(
        _: &mut edit::Cx<'_, '_>,
        _: &[Value],
        _: Option<(&Snapshot, &Snapshot)>,
    ) -> Result<Applied, String> {
        panic!("the call ran out of time here (expected in this test)")
    }

    /// T4: an attempt is counted before it starts; three cut off, and the
    /// entry is dropped with a result, not tried forever. Held again and
    /// a picture or a changing file are orderly ends: never counted.
    #[test]
    fn a_replay_cut_off_three_times_is_dropped_and_said() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        queued(&f, "256/3", "Q");
        let key = crate::plugin::key(PATH);
        let tries = |f: &Fake| load_queue(f, &key, PATH).entries[0].tries;
        // Still held, or the file keeps changing: the count starts again.
        for _ in 0..5 {
            replay(&f, PATH, &fake_apply, false);
            assert_eq!(tries(&f), 0);
        }
        f.held.borrow_mut().clear();
        for _ in 0..5 {
            f.tamper.set(2);
            settle(&f, &fake_apply, Some(PATH));
            assert_eq!(tries(&f), 0);
        }
        assert_eq!(f.writes.get(), 0);
        // Three calls cut off while replaying it.
        for k in 1..=3 {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                settle(&f, &cut_off, Some(PATH))
            }));
            assert!(r.is_err());
            assert_eq!(tries(&f), k);
        }
        settle(&f, &fake_apply, Some(PATH));
        assert_eq!(f.writes.get(), 0);
        let res = take_results(&f, PATH);
        assert!(res.contains("your queued changes could not be applied (replaying them ran out of time three times): send them again in smaller pieces:\n  rename: slide 256 #3"), "{res}");
        assert!(queue::waiting_decks(&f.state_get(QUEUES)).is_empty());
        // One cut off, then an orderly end: applied, never dropped.
        queued(&f, "256/3", "R");
        f.held.borrow_mut().clear();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            settle(&f, &cut_off, Some(PATH))
        }));
        assert!(r.is_err() && tries(&f) == 1);
        settle(&f, &fake_apply, Some(PATH));
        assert!(named(&f, PATH, "R"));
    }

    /// T5: what settle leaves queued is never overtaken by a direct write.
    #[test]
    fn an_edit_queues_behind_what_still_waits() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        queued(&f, "256/3", "Q");
        f.held.borrow_mut().clear();
        // The next call's settle finds the file changing: Q waits on.
        f.tamper.set(2);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "R")]}),
        ));
        assert_eq!(f.writes.get(), 0, "{t}");
        assert!(t.contains("talk.pptx has 1 earlier change waiting to be applied (the file kept changing while they were applied): 1 change is queued behind them and will be applied in order, on top of the file as it is then. Do not send it again.\n  1 rename: slide 256 #3"), "{t}");
        assert_eq!(f.last_chip()["text"], "2 changes waiting to be applied");
        // A dry run says what it would change, and that it would wait too.
        f.tamper.set(2);
        let t = ok(run(
            &f,
            json!({"path": PATH, "dry_run": true, "ops": [rename("256/2", "D")]}),
        ));
        assert!(t.contains("(Sent for real, it would queue behind the 2 changes still waiting to be applied, and apply after them.)"), "{t}");
        assert_eq!(f.writes.get(), 0);
        // Once the file holds still, both apply in their order: R stands.
        settle(&f, &fake_apply, Some(PATH));
        assert_eq!(f.writes.get(), 2);
        assert!(named(&f, PATH, "R"));
        let res = take_results(&f, PATH);
        // Each result says why it waited: PowerPoint, or the edits before it.
        assert!(res.starts_with("While PowerPoint had talk.pptx open, your queued changes were applied when it closed:\n  1 rename: slide 256 #3"), "{res}");
        assert!(res.contains("\nYour changes queued for talk.pptx behind earlier ones were applied after them:\n  1 rename: slide 256 #3"), "{res}");
        assert_eq!(res.matches("While PowerPoint had").count(), 1, "{res}");
    }

    /// T5: an undo is not taken under edits queued after it.
    #[test]
    fn undo_waits_for_what_is_queued_after_the_edit() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "X")]}),
        ));
        queued(&f, "256/3", "Q");
        let e = err(run(&f, undo_args(&f)));
        assert!(e.contains("Not undone: 1 change queued after that edit is still waiting to be applied to talk.pptx."), "{e}");
        assert_eq!(f.writes.get(), 1);
    }

    /// A deck at `path` with these slide ids (by `<p:sldId id=…>`), saved.
    fn ids(f: &Fake, from: &[u32], to: &[u32]) {
        for (a, b) in from.iter().zip(to) {
            f.person(
                "ppt/presentation.xml",
                &format!("<p:sldId id=\"{a}\""),
                &format!("<p:sldId id=\"{b}\""),
            );
        }
    }

    /// T6: another file under the deck's path is refused whole and said; a
    /// deck a person reworked is still the deck.
    #[test]
    fn another_deck_under_the_same_path_is_refused_whole() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        // One slide of four replaced: the same deck.
        ids(&f, &[259], &[903]);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "B")]}),
        ));
        assert!(t.contains("1 change written"), "{t}");
        // Three of four: another deck.
        ids(&f, &[256, 257, 258], &[900, 901, 902]);
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("900/3", "C")]}),
        ));
        assert!(e.contains("Nothing was written: this is no longer the deck you read (most of its slides were replaced): deck_read {\"path\": \"talk.pptx\"} first."), "{e}");
        assert_eq!(f.writes.get(), 1);
        // The agent has been told (with the change block): that is its look.
        assert!(e.starts_with("Changed since your last look"), "{e}");
        assert_eq!(seen_sha(&f, PATH), Some(f.sha(PATH)));
        // In a replay: the entry is dropped, and its session told.
        queued(&f, "900/3", "Q");
        ids(&f, &[900, 901, 902], &[950, 951, 952]);
        f.held.borrow_mut().clear();
        settle(&f, &fake_apply, Some(PATH));
        assert_eq!(f.writes.get(), 1);
        let res = take_results(&f, PATH);
        assert!(
            res.contains("could not be applied: this is no longer the deck you read"),
            "{res}"
        );
    }

    /// T6: where the line falls, on snapshots of ten slides.
    #[test]
    fn a_reworked_deck_is_the_deck_and_a_replaced_one_is_not() {
        let one = Snapshot::of(
            &load(
                &{
                    let f = Fake::new();
                    f.deck();
                    f
                },
                PATH,
            )
            .unwrap()
            .pkg
            .deck()
            .unwrap(),
            "s",
        );
        let slide = |id: u32| {
            let mut s = one.slides[0].clone();
            s.id = id;
            s.cid = Some(format!("cid-{id}"));
            for sh in &mut s.shapes {
                sh.cid = None;
            }
            s
        };
        let deck = |ids: &[u32]| Snapshot {
            slides: ids.iter().map(|i| slide(*i)).collect(),
            ..one.clone()
        };
        let ten: Vec<u32> = (256..266).collect();
        let seen = deck(&ten);
        // Two deleted, three added: the person's deck still.
        let mut kept: Vec<u32> = ten[2..].to_vec();
        kept.extend([300, 301, 302]);
        assert!(!replaced(&seen, &deck(&kept)));
        // Half kept: still the deck; fewer: another.
        assert!(!replaced(
            &seen,
            &deck(&[256, 257, 258, 259, 260, 400, 401])
        ));
        assert!(replaced(&seen, &deck(&[256, 257, 258, 259, 400, 401, 402])));
        // The same slide ids with none of their creation ids: regenerated.
        let mut regen = deck(&ten);
        for s in &mut regen.slides {
            s.cid = Some(format!("new-{}", s.id));
        }
        assert!(replaced(&seen, &regen));
        assert!(!replaced(&seen, &seen));
    }

    /// T8: no dry run of an undo; only a session that has seen the edit's
    /// result takes it back.
    #[test]
    fn undo_needs_a_look_at_what_it_takes_back() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "A1")]}),
        ));
        let e = err(run(
            &f,
            json!({"path": PATH, "undo": true, "dry_run": true}),
        ));
        assert!(
            e.starts_with("undo has no dry run: it restores the parts the last edit replaced"),
            "{e}"
        );
        let a1 = f.sha(PATH)[56..].to_string();
        // Another session: the last edit is not its own, read or not.
        *f.session.borrow_mut() = Some("B".into());
        let e = err(run(&f, undo_args(&f)));
        assert!(e.contains("made by another agent's session"), "{e}");
        // A record kept before sessions were: any session that has seen the
        // edit's result may take it back, and only such a one.
        let key = crate::plugin::key(PATH);
        let with = f.output_read(&undo_file(&key), 0, 1 << 20).unwrap();
        let mut legacy = Undo::from_bytes(&with).unwrap();
        legacy.session = None;
        f.output_write(&undo_file(&key), &legacy.to_bytes())
            .unwrap();
        let e = err(run(&f, undo_args(&f)));
        assert!(e.contains("Read the deck first"), "{e}");
        f.output_write(&undo_file(&key), &with).unwrap();
        // B reads and edits: the last edit is B's now.
        read_deck(&f, PATH);
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "B1")]}),
        ));
        let b1 = f.sha(PATH)[56..].to_string();
        // A cannot take B's edit back, before or after reading the deck, and
        // its own is no longer the last.
        *f.session.borrow_mut() = Some("A".into());
        let e = err(run(&f, undo_args(&f)));
        assert!(e.contains("made by another agent's session"), "{e}");
        read_deck(&f, PATH);
        let e = err(run(&f, undo_args(&f)));
        assert!(e.contains("made by another agent's session"), "{e}");
        let e = err(run(&f, json!({"path": PATH, "undo": true, "edit": a1})));
        assert!(
            e.contains("no longer the last deck_edit of talk.pptx"),
            "{e}"
        );
        assert_eq!(f.writes.get(), 2);
        assert!(named(&f, PATH, "B1"));
        // B takes its own back, naming it as its answer did.
        *f.session.borrow_mut() = Some("B".into());
        let t = ok(run(&f, json!({"path": PATH, "undo": true, "edit": b1})));
        assert!(t.starts_with("Undone: all "), "{t}");
        assert!(!named(&f, PATH, "B1") && named(&f, PATH, "A1"));
    }

    /// Two agent sessions on one deck, each on its own slide, and the person:
    /// another agent's write is told in one line, the person's edit in full.
    #[test]
    fn another_agents_write_is_told_in_a_line_and_the_persons_edit_in_full() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        *f.session.borrow_mut() = Some("B".into());
        read_deck(&f, PATH);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("257/2", "Theirs")]}),
        ));
        assert!(t.starts_with("talk.pptx: 1 change written."), "{t}");
        // A writes its own slide: B's work is one line, and A's write lands.
        *f.session.borrow_mut() = Some("A".into());
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Mine")]}),
        ));
        // (A rename is two lines of the full block: the name, and the effect that names the shape.)
        assert!(
            t.starts_with("Changed since your last look (just now) by other agents working on this deck: 2 changes on 1 slide other agents are working on (slide 257). Leave those slides to them; deck_read shows a slide as it is now.\n\ntalk.pptx: 1 change written.\n"),
            "{t}"
        );
        assert_eq!(t.matches("Changed since").count(), 1, "{t}");
        let second = String::from_utf8(f.parts(PATH)["ppt/slides/slide2.xml"].clone()).unwrap();
        assert!(
            named(&f, PATH, "Mine") && second.contains("name=\"Theirs\""),
            "{second}"
        );
        // B is told of A's slide in a line too, and of nothing twice.
        *f.session.borrow_mut() = Some("B".into());
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("257/2", "Theirs 2")]}),
        ));
        assert!(
            t.starts_with(
                "Changed since your last look (just now) by other agents working on this deck: "
            ) && t.contains(" on 1 slide other agents are working on (slide 256). Leave"),
            "{t}"
        );
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("257/2", "Theirs 3")]}),
        ));
        assert!(t.starts_with("talk.pptx: 1 change written."), "{t}");
        // The person renames a shape on A's slide in PowerPoint, and B writes:
        // the file is no longer one the agents' writes alone explain, so A
        // is told everything in full, with what to do about the person's
        // edit; nothing of it is put down to "other agents".
        f.person(SLIDE, "name=\"Body\"", "name=\"Person\"");
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("257/2", "Theirs 4")]}),
        ));
        *f.session.borrow_mut() = Some("A".into());
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Mine 2")]}),
        ));
        assert!(
            t.starts_with(
                "Changed since your last look (just now), by you or someone else:\n- slide 256 #3"
            ),
            "{t}"
        );
        assert!(t.contains("\"Person\""), "{t}");
        assert!(
            t.contains("- slide 257 #2") && !t.contains("other agents"),
            "{t}"
        );
        assert!(
            t.contains("tell the person in a line that you saw them"),
            "{t}"
        );
        // B deletes its slide: no slide's own part changes, and A is still
        // told of it as another agent's work.
        *f.session.borrow_mut() = Some("B".into());
        read_deck(&f, PATH);
        ok(real(
            &f,
            &json!({"path": PATH, "ops": [{"op": "delete_slide", "slide": 257}]}),
        ));
        *f.session.borrow_mut() = Some("A".into());
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Mine 2b")]}),
        ));
        assert!(t.starts_with("Changed since your last look (just now) by other agents working on this deck: 1 change on 1 slide other agents are working on (slide 257 (removed)). Leave"), "{t}");
        // B changes A's own slide: A is told in full.
        *f.session.borrow_mut() = Some("B".into());
        read_deck(&f, PATH);
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "B was here")]}),
        ));
        *f.session.borrow_mut() = Some("A".into());
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Mine 3")]}),
        ));
        assert!(
            t.contains("\"B was here\"") && t.contains("by you or someone else"),
            "{t}"
        );
    }

    /// Several agents as subagents of ONE session look like one caller: the
    /// edit an answer named is taken back only while it is the deck's last.
    #[test]
    fn undo_names_its_edit_so_one_of_several_writers_cannot_take_back_anothers() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "First")]}),
        ));
        let first = f.sha(PATH)[56..].to_string();
        assert!(
            t.contains(&format!("\"undo\": true, \"edit\": \"{first}\"}}")),
            "{t}"
        );
        // Without its name an edit is not taken back: which one is meant
        // cannot be told between subagents of one session.
        let e = err(run(&f, json!({"path": PATH, "undo": true})));
        assert!(
            e.starts_with("Not undone: say which edit. Send the Undo line of that edit's answer as it was given, {\"path\": \"talk.pptx\", \"undo\": true, \"edit\": \"…\"}"),
            "{e}"
        );
        assert!(named(&f, PATH, "First"));
        // The whole sha256, or more of its end, names it too; fewer than 8
        // digits do not.
        let e = err(run(
            &f,
            json!({"path": PATH, "undo": true, "edit": &first[4..]}),
        ));
        assert!(e.contains("no longer the last deck_edit"), "{e}");
        // The same session writes again (another subagent of it).
        ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "Second")]}),
        ));
        let e = err(run(&f, json!({"path": PATH, "undo": true, "edit": first})));
        assert!(
            e.starts_with("Not undone: that edit is no longer the last deck_edit of talk.pptx (another one followed it, yours or another agent's)"),
            "{e}"
        );
        assert!(named(&f, PATH, "First") && named(&f, PATH, "Second"));
        let second = f.sha(PATH)[56..].to_string();
        let t = ok(run(&f, json!({"path": PATH, "undo": true, "edit": second})));
        assert!(t.starts_with("Undone: all "), "{t}");
        assert!(named(&f, PATH, "First") && !named(&f, PATH, "Second"));
    }

    /// T13: a queue or undo record of another deck whose path hashes alike
    /// is neither used nor written over.
    #[test]
    fn another_decks_records_under_the_same_key_are_left_alone() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let key = crate::plugin::key(PATH);
        let mut other = Queue {
            path: Some("other.pptx".into()),
            next: 1,
            ..Queue::default()
        };
        other.entries.push(Entry {
            n: 1,
            session: Some("A".into()),
            at: 0,
            ops: vec![rename("256/3", "Other")],
            lines: vec!["rename: other".into()],
            applying: None,
            tries: 0,
            behind: false,
        });
        let theirs = other.to_bytes();
        f.output_write(&queue_file(&key), &theirs).unwrap();
        let undo_theirs = Undo {
            path: "other.pptx".into(),
            sha: "e".repeat(64),
            dir: format!("{}/undo-1", queue::dir(&key)),
            ..Undo::default()
        }
        .to_bytes();
        f.output_write(&undo_file(&key), &undo_theirs).unwrap();
        // Even an index that names this deck replays nothing of the other's.
        f.state_keep(QUEUES, &json!({PATH: {"n": 1, "for": []}}))
            .unwrap();
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "Mine")]}),
        ));
        assert!(t.contains("1 change written"), "{t}");
        assert!(
            t.contains("(No undo for this edit: another deck's undo record is kept in its place.)"),
            "{t}"
        );
        assert!(!named(&f, PATH, "Other") && named(&f, PATH, "Mine"));
        let e = err(run(&f, undo_args(&f)));
        assert!(
            e.starts_with("There is no deck_edit of talk.pptx to undo"),
            "{e}"
        );
        // Held: its edit cannot queue without writing over the other's.
        f.held.borrow_mut().insert(PATH.into());
        let e = err(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/3", "Q")]}),
        ));
        assert!(
            e.contains("its changes could not be queued: nothing was written."),
            "{e}"
        );
        assert_eq!(f.output.borrow()[&queue_file(&key)], theirs);
        assert_eq!(f.output.borrow()[&undo_file(&key)], undo_theirs);
        // And a stored queue names its deck.
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        queued(&f, "256/3", "Q");
        let q = Queue::from_bytes(&f.output.borrow()[&queue_file(&key)]);
        assert_eq!(q.path.as_deref(), Some(PATH));
    }

    /// T-a: a queued answer speaks of the future: timelines once applied,
    /// and new ids not settled yet.
    #[test]
    fn a_queued_answer_says_what_is_not_settled_yet() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let t = queued(&f, "256/3", "Q");
        assert!(
            t.contains("Timeline of slide 1 (id 256) once applied:") && !t.contains(") now:"),
            "{t}"
        );
        assert!(!t.contains("Ids of new"), "{t}");
        let t = ok(real(
            &f,
            &json!({"path": PATH, "ops": [{"op": "add_slide", "layout": "Title Only", "title": "New"}]}),
        ));
        assert!(
            t.contains("2 changes waiting") || t.contains("queued"),
            "{t}"
        );
        assert!(t.ends_with(IDS_UNSETTLED), "{t}");
        // A written answer's timeline is as it is now.
        f.held.borrow_mut().clear();
        read_deck(&f, PATH);
        let t = ok(run(
            &f,
            json!({"path": PATH, "ops": [rename("256/2", "W")]}),
        ));
        assert!(t.contains("Timeline of slide 1 (id 256) now:"), "{t}");
    }

    // ---- operations from files ----

    const SLIDE2: &str = "ppt/slides/slide2.xml";

    /// A file of operations the script wrote now: `ops` alone, or with the
    /// deck's sha256 it planned from.
    fn plan(f: &Fake, name: &str, planned: Option<&str>, ops: Value) {
        let v = match planned {
            Some(p) => json!({"planned": p, "ops": ops}),
            None => ops,
        };
        f.file(name, v.to_string().as_bytes());
    }

    fn from_files(f: &Fake, files: Value) -> Answer {
        real(f, &json!({"path": PATH, "ops_file": files}))
    }

    fn set_text(shape: &str, text: &str) -> Value {
        json!({"op": "set_text", "shape": shape, "text": text})
    }

    /// The three operations a script planned from the deck as read: slide
    /// 256's title and body, and slide 257's body.
    fn three() -> Value {
        json!([
            set_text("256/2", "Planned title"),
            set_text("256/3", "Planned body"),
            set_text("257/2", "Planned 257"),
        ])
    }

    /// The deck read, a plan made from it (with `planned`), then a person's
    /// change to `part`, and the agent's look again since: its look is
    /// fresh, the plan is not.
    fn stale_plan(f: &Fake, part: &str, from: &str, to: &str) -> String {
        f.deck();
        read_deck(f, PATH);
        plan(f, "plan/a.json", Some(&f.sha(PATH)), three());
        f.person(part, from, to);
        read_deck(f, PATH);
        ok(from_files(f, json!("plan/a.json")))
    }

    #[test]
    fn a_plan_made_before_a_persons_edit_to_the_same_shape_leaves_that_operation_out() {
        let f = Fake::new();
        let t = stale_plan(&f, SLIDE, "Builds by paragraph", "The person's title");
        assert!(t.starts_with("3 operations from plan/a.json.\n"), "{t}");
        assert!(t.contains("talk.pptx: 2 changes written.\n"), "{t}");
        assert!(
            t.contains("Not applied (the deck changed since the plan was made; what a person changed stands):\n  1 set_text: slide 256 #2: its text changed since the plan was made (now \"The person's title\")"),
            "{t}"
        );
        let xml = f.part(SLIDE);
        assert!(
            xml.contains("The person's title") && !xml.contains("Planned title"),
            "{xml}"
        );
        assert!(xml.contains("Planned body"), "{xml}");
        assert!(f.part(SLIDE2).contains("Planned 257"));
    }

    #[test]
    fn a_plan_made_before_a_persons_edit_to_another_shape_of_the_slide_lands() {
        let f = Fake::new();
        // The person changed slide 256's body's last paragraph; the plan
        // sets its title (and the body, which is left out).
        let t = stale_plan(&f, SLIDE, "Third point", "Third, the person's");
        assert!(t.contains("talk.pptx: 2 changes written."), "{t}");
        assert!(
            t.contains("2 set_text: slide 256 #3: its text changed since the plan was made"),
            "{t}"
        );
        assert!(f.part(SLIDE).contains("Planned title"));
        assert!(f.part(SLIDE).contains("Third, the person's"));
    }

    #[test]
    fn a_plan_made_before_a_persons_edit_to_another_slide_lands_whole() {
        let f = Fake::new();
        let t = stale_plan(&f, "ppt/slides/slide3.xml", "Top one", "The person's top");
        assert!(t.contains("talk.pptx: 3 changes written."), "{t}");
        assert!(!t.contains("Not applied"), "{t}");
        assert!(f.part(SLIDE).contains("Planned title"));
        assert!(f.part("ppt/slides/slide3.xml").contains("The person's top"));
    }

    #[test]
    fn a_plan_made_before_a_persons_edit_the_agent_has_not_seen_is_judged_by_the_look() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        plan(&f, "plan/a.json", Some(&f.sha(PATH)), three());
        f.person(SLIDE, "Builds by paragraph", "The person's title");
        // No look since: the session's look is the version planned from.
        let t = ok(from_files(&f, json!("plan/a.json")));
        assert!(t.contains("2 changes written"), "{t}");
        assert!(
            t.contains("1 set_text: slide 256 #2: its text changed since your last look"),
            "{t}"
        );
    }

    #[test]
    fn a_plan_from_a_version_the_plugin_does_not_know_is_refused_whole() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        plan(&f, "plan/a.json", Some(&"ab".repeat(32)), three());
        let t = err(from_files(&f, json!("plan/a.json")));
        assert_eq!(
            t,
            "Nothing was written: plan/a.json was planned from another version of talk.pptx than it is now (its \"planned\" is not the sha256 of the deck now), and the plugin no longer keeps that version to check the plan against: the deck changed since the plan was made. Run the script again on the deck as it is."
        );
        assert_eq!(f.writes.get(), 0);
        // Uppercase hex is the same sha256: the deck as it is now.
        plan(
            &f,
            "plan/b.json",
            Some(&f.sha(PATH).to_ascii_uppercase()),
            three(),
        );
        let t = ok(from_files(&f, json!("plan/b.json")));
        assert!(t.contains("3 changes written"), "{t}");
    }

    #[test]
    fn a_plan_without_planned_lands_only_when_it_is_newer_than_the_deck() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        plan(&f, "plan/a.json", None, three());
        f.person(SLIDE, "Builds by paragraph", "The person's title");
        read_deck(&f, PATH);
        let t = err(from_files(&f, json!("plan/a.json")));
        assert!(
            t.starts_with("Nothing was written: talk.pptx was saved after plan/a.json was written")
                && t.ends_with(", so the file may be a plan of an older deck. Run the script again on the deck as it is, or have it state \"planned\": the sha256 of the deck file it read."),
            "{t}"
        );
        assert_eq!(f.writes.get(), 0);
        // The script runs again: the plan is newer than the deck.
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "Planned body")]),
        );
        let t = ok(from_files(&f, json!("plan/a.json")));
        assert!(t.starts_with("1 operation from plan/a.json.\n"), "{t}");
        assert!(t.contains("talk.pptx: 1 change written."), "{t}");
    }

    #[test]
    fn the_same_file_is_not_applied_twice_until_undone() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let ops = json!([set_text("256/3", "Planned body")]);
        plan(&f, "plan/a.json", None, ops.clone());
        // A dry run marks nothing.
        let t = ok(real(
            &f,
            &json!({"path": PATH, "ops_file": "plan/a.json", "dry_run": true}),
        ));
        assert!(t.starts_with("1 operation from plan/a.json.\nWould change (dry run, nothing written): talk.pptx, 1 change."), "{t}");
        assert!(ok(from_files(&f, json!("plan/a.json"))).contains("1 change written"));
        let t = err(from_files(&f, json!("plan/a.json")));
        assert_eq!(
            t,
            "Nothing was written: plan/a.json was already applied to talk.pptx just now (1 change written). To apply the same changes again on purpose, send them in ops, or have the script write a new plan."
        );
        // The same content under another name is the same plan.
        plan(&f, "plan/b.json", None, ops.clone());
        assert!(
            err(from_files(&f, json!("plan/b.json"))).contains("plan/b.json was already applied")
        );
        // Undone: the plan may be applied again (the script wrote it again,
        // after the deck's last change).
        let u = ok(real(&f, &undo_args(&f)));
        assert!(u.starts_with("Undone"), "{u}");
        plan(&f, "plan/a.json", None, ops);
        let t = ok(from_files(&f, json!("plan/a.json")));
        assert!(t.contains("1 change written"), "{t}");
    }

    #[test]
    fn two_files_are_one_edit_and_each_numbers_its_own_operations() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        plan(
            &f,
            "plan/a.json",
            None,
            json!([
                {"op": "duplicate_slide", "slide": 257},
                {"op": "rename", "shape": "@1/2", "to": "Copy A"}
            ]),
        );
        plan(
            &f,
            "plan/b.json",
            None,
            json!([
                {"op": "duplicate_slide", "slide": 258},
                {"op": "rename", "shape": "@1/2", "to": "Copy B"}
            ]),
        );
        let t = ok(from_files(&f, json!(["plan/a.json", "plan/b.json"])));
        assert!(
            t.starts_with("4 operations from 2 files, as one edit: 2 operations from plan/a.json, 2 operations from plan/b.json.\ntalk.pptx: 4 changes written.\n"),
            "{t}"
        );
        assert!(t.contains("  plan/b.json 2 rename: "), "{t}");
        assert_eq!(f.writes.get(), 1);
        let d = file_deck(&f);
        let names: Vec<String> = d
            .slides
            .iter()
            .flat_map(|s| s.shapes.iter().map(|x| x.name.clone()))
            .collect();
        assert!(
            names.contains(&"Copy A".to_string()) && names.contains(&"Copy B".to_string()),
            "{names:?}"
        );
        // The originals keep their names: each @1 was its own file's.
        assert!(f.part(SLIDE2).contains("name=\"Body\""));
        assert!(f.part("ppt/slides/slide3.xml").contains("name=\"Body\""));
        // One undo takes back both.
        let u = ok(real(&f, &undo_args(&f)));
        assert!(u.starts_with("Undone"), "{u}");
        assert_eq!(file_deck(&f).slides.len(), 4);
    }

    #[test]
    fn every_refusal_of_a_file_names_it_and_says_what_to_do() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.dirs.borrow_mut().insert("plan/dir.json".into());
        f.file("plan/big.json", &vec![b' '; (256 << 10) + 1]);
        f.file(
            "plan/latin1.json",
            b"[{\"op\": \"set_text\", \"shape\": \"256/2\", \"text\": \"caf\xe9\"}]",
        );
        f.file(
            "plan/broken.json",
            b"[\n  {\"op\": \"set_text\"\n  \"shape\": \"256/2\"}\n]",
        );
        f.file("plan/string.json", b"\"set the titles\"");
        f.file(
            "plan/extra.json",
            br#"{"planned": null, "ops": [], "deck": "talk.pptx"}"#,
        );
        f.file("plan/noops.json", br#"{"planned": null}"#);
        f.file("plan/empty.json", b"[]");
        f.file(
            "plan/badsha.json",
            br#"{"planned": "abc", "ops": [{"op": "hide_slide", "slide": 256}]}"#,
        );
        plan(
            &f,
            "plan/badop.json",
            None,
            json!([set_text("256/2", "x"), {"op": "set_txt", "shape": "256/2"}]),
        );
        plan(
            &f,
            "plan/badkey.json",
            None,
            json!([{"op": "rename", "shape": "256/2", "to": "x", "colour": "red"}]),
        );
        plan(
            &f,
            "plan/create.json",
            None,
            json!([{"op": "create", "theme": "minimal"}]),
        );
        plan(
            &f,
            "plan/across.json",
            None,
            json!([{"op": "rename", "shape": "@2/2", "to": "x"}]),
        );
        plan(
            &f,
            "plan/gone.json",
            None,
            json!([set_text("256/3", "y"), set_text("256/99", "x")]),
        );
        plan(&f, "plan/ok.json", None, json!([set_text("256/3", "fine")]));
        let many: Vec<Value> = (0..200)
            .map(|i| set_text("256/3", &format!("v{i}")))
            .collect();
        plan(&f, "plan/200.json", None, Value::Array(many.clone()));
        plan(
            &f,
            "plan/200b.json",
            None,
            Value::Array(many[..57].to_vec()),
        );
        let cases: Vec<(Value, &str)> = vec![
            (json!("plan/missing.json"), "Nothing was written. plan/missing.json can't be read (plan/missing.json: no such file): check its path from the workspace's root, and that the script wrote it"),
            (json!("plan/dir.json"), "Nothing was written. plan/dir.json is a folder: name the .json file of operations in it"),
            (json!("plan/big.json"), "Nothing was written. plan/big.json is over the 256 KiB a file of operations may be: split it into smaller files (up to 8 in one call) or over two calls"),
            (json!("plan/latin1.json"), "Nothing was written. plan/latin1.json is not UTF-8 text: have the script write it as UTF-8 JSON"),
            (json!("plan/broken.json"), "Nothing was written. plan/broken.json is not JSON (line 3, column 3: expected `,` or `}`): have the script write it with a JSON library (json.dump), as a JSON list of operations, or {\"planned\": \"<sha256 of the deck the script read>\", \"ops\": [...]}"),
            (json!("plan/string.json"), "Nothing was written. plan/string.json holds a string, not operations: it holds a JSON list of operations, or {\"planned\": \"<sha256 of the deck the script read>\", \"ops\": [...]}"),
            (json!("plan/extra.json"), "Nothing was written. plan/extra.json has a key \"deck\" a file of operations does not take: it holds a JSON list of operations, or {\"planned\": \"<sha256 of the deck the script read>\", \"ops\": [...]}"),
            (json!("plan/noops.json"), "Nothing was written. plan/noops.json has no \"ops\" list: it holds a JSON list of operations, or {\"planned\": \"<sha256 of the deck the script read>\", \"ops\": [...]}"),
            (json!("plan/empty.json"), "Nothing was written. plan/empty.json holds no operations: have the script write the changes it worked out into it"),
            (json!("plan/badsha.json"), "Nothing was written. plan/badsha.json: planned must be the sha256 of the deck file the script read, 64 hex digits (in Python: hashlib.sha256(open(deck, \"rb\").read()).hexdigest())"),
            (json!("plan/badop.json"), "Nothing was written. plan/badop.json operation 2: \"set_txt\" is not an operation."),
            (json!("plan/badkey.json"), "Nothing was written. plan/badkey.json operation 1: "),
            (json!("plan/create.json"), "Nothing was written. plan/create.json operation 1: create is not taken from a file: make the deck with create in ops, then send the file"),
            (json!(["plan/ok.json", "plan/across.json"]), "Nothing was written. plan/across.json operation 1 (\"rename\"): shape \"@2/2\" names operation 2, which is not an earlier operation of this file: @n names what operation n of the same file made, and the files of one call are not numbered together"),
            (json!(["plan/ok.json", "plan/gone.json"]), "Nothing was written. plan/gone.json operation 2 (set_text): "),
            (json!(["plan/200.json", "plan/200b.json"]), "Nothing was written. the files hold 257 operations or more: at most 256 in one call from files (send the rest in the next call)"),
            (json!([]), "Nothing was written. ops_file is an empty list: name a .json file of operations"),
            (json!(["a.json", "b.json", "c.json", "d.json", "e.json", "f.json", "g.json", "h.json", "i.json"]), "Nothing was written. ops_file names 9 files: at most 8 in one call (send the rest in the next call)"),
            (json!(["plan/ok.json", "./plan/ok.json"]), "Nothing was written. ops_file names plan/ok.json twice: name each file once (they are applied in the order named)"),
            (json!("../secret.json"), "Nothing was written. ops_file: \"../secret.json\" is not a .json file inside this workspace: give its path from the workspace's root, without .."),
            (json!("plan/a.txt"), "Nothing was written. ops_file: \"plan/a.txt\" is not a .json file inside this workspace"),
            (json!(7), "Nothing was written. ops_file: give the path of a .json file of operations"),
        ];
        for (files, starts) in cases {
            let t = err(from_files(&f, files.clone()));
            assert!(t.starts_with(starts), "{files}:\n{t}\nnot:\n{starts}");
        }
        // 256 operations from two files are taken.
        plan(
            &f,
            "plan/200b.json",
            None,
            Value::Array(many[..56].to_vec()),
        );
        let t = ok(real(
            &f,
            &json!({"path": PATH, "ops_file": ["plan/200.json", "plan/200b.json"], "dry_run": true}),
        ));
        assert!(
            t.starts_with("256 operations from 2 files, as one edit"),
            "{t}"
        );
        // Typed operations stay at 64.
        let t = err(real(&f, &json!({"path": PATH, "ops": many[..65].to_vec()})));
        assert!(
            t.starts_with("65 operations: at most 64 in one call"),
            "{t}"
        );
        // Over 256 KiB of operations in all.
        let long = "w".repeat(60 << 10);
        for n in 0..5 {
            plan(
                &f,
                &format!("plan/long{n}.json"),
                None,
                json!([set_text("256/3", &format!("{n}{long}"))]),
            );
        }
        let t = err(from_files(
            &f,
            json!([
                "plan/long0.json",
                "plan/long1.json",
                "plan/long2.json",
                "plan/long3.json",
                "plan/long4.json"
            ]),
        ));
        assert_eq!(t, "Nothing was written. the operations in these files come to over 256 KiB, more than one call takes: send them over two calls");
        // ops and ops_file together, and undo with ops_file.
        let t = err(real(
            &f,
            &json!({"path": PATH, "ops_file": "plan/ok.json", "ops": [set_text("256/3", "x")]}),
        ));
        assert!(t.starts_with("give ops or ops_file, not both"), "{t}");
        let t = err(real(
            &f,
            &json!({"path": PATH, "ops_file": "plan/ok.json", "undo": true}),
        ));
        assert!(t.starts_with("undo takes no ops_file"), "{t}");
        assert_eq!(f.writes.get(), 0);
        // Files planned from different versions are one edit of neither.
        plan(
            &f,
            "plan/now.json",
            Some(&f.sha(PATH)),
            json!([set_text("256/3", "a")]),
        );
        plan(
            &f,
            "plan/old.json",
            Some(&"cd".repeat(32)),
            json!([set_text("257/2", "b")]),
        );
        let t = err(from_files(&f, json!(["plan/now.json", "plan/old.json"])));
        assert_eq!(t, "Nothing was written: plan/now.json and plan/old.json were planned from different versions of talk.pptx, and the files of one call are one edit, planned from one version. Run the script again on the deck as it is.");
        assert_eq!(f.writes.get(), 0);
    }

    #[test]
    fn a_queued_file_call_keeps_its_operations_when_the_file_changes() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.held.borrow_mut().insert(PATH.into());
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "As planned")]),
        );
        let t = ok(from_files(&f, json!("plan/a.json")));
        assert!(
            t.starts_with(
                "1 operation from plan/a.json.\nPowerPoint has talk.pptx open: 1 change is queued"
            ),
            "{t}"
        );
        // Queued: it will be applied, so the file is marked.
        let t = err(from_files(&f, json!("plan/a.json")));
        assert!(
            t.contains("was already applied to talk.pptx just now (1 change queued)"),
            "{t}"
        );
        // The script writes the file again; the queued edit stands as sent.
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "Rewritten")]),
        );
        f.held.borrow_mut().clear();
        let r = replay(&f, PATH, &edit::apply, false);
        assert_eq!((r.applied, r.unfit, r.waiting), (1, 0, 0));
        let xml = f.part(SLIDE);
        assert!(
            xml.contains("As planned") && !xml.contains("Rewritten"),
            "{xml}"
        );
    }

    #[test]
    fn a_discarded_queued_file_call_may_be_sent_again() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.held.borrow_mut().insert(PATH.into());
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "As planned")]),
        );
        ok(from_files(&f, json!("plan/a.json")));
        status_action(&f, PATH, "discard", &edit::apply).unwrap();
        f.held.borrow_mut().clear();
        read_deck(&f, PATH);
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "As planned")]),
        );
        let t = ok(from_files(&f, json!("plan/a.json")));
        assert!(t.contains("1 change written"), "{t}");
    }

    #[test]
    fn a_waiting_file_call_whose_file_changed_is_refused_when_it_resumes() {
        let f = Fake::new();
        f.deck();
        f.file("figs/plot.svg", SVG.as_bytes());
        read_deck(&f, PATH);
        plan(
            &f,
            "plan/a.json",
            None,
            json!([add_svg("figs/plot.svg", 1.0)]),
        );
        let args = json!({"path": PATH, "ops_file": "plan/a.json"});
        let (job, keep) = match real(&f, &args) {
            Answer::Wait { job, keep, .. } => (job, keep),
            other => panic!("{other:?}"),
        };
        assert_eq!(job, "job-1");
        // The host resumes the call with what it carried.
        let mut resumed = args.clone();
        resumed["_ops"] = keep["_ops"].clone();
        assert!(resumed["_ops"].is_string());
        // Meanwhile the script wrote the file again.
        plan(
            &f,
            "plan/a.json",
            None,
            json!([add_svg("figs/plot.svg", 2.0)]),
        );
        let t = err(real(&f, &resumed));
        assert_eq!(t, "Nothing was written: plan/a.json changed while a picture for this call was being made, so this is not the plan it was sent with. Send the call again (it reads the files as they are then).");
        assert_eq!(f.writes.get(), 0);
        // Unchanged, it resumes and lands.
        let mut again = args.clone();
        again["_ops"] = json!(opsfile::read(&f, &args).unwrap().id);
        let t = ok(real(&f, &again));
        assert!(
            t.starts_with("1 operation from plan/a.json.\ntalk.pptx: 1 change written."),
            "{t}"
        );
    }

    // ---- operations from files: after review ----

    fn as_session(f: &Fake, s: &str) {
        *f.session.borrow_mut() = Some(s.into());
    }

    /// A paragraph after slide 256's body's last one, as a person types it.
    fn person_adds(f: &Fake, after: &str, text: &str) {
        f.person(
            SLIDE,
            &format!("<a:t>{after}</a:t></a:r></a:p>"),
            &format!("<a:t>{after}</a:t></a:r></a:p><a:p><a:r><a:rPr sz=\"2800\"/><a:t>{text}</a:t></a:r></a:p>"),
        );
    }

    fn body_paras(f: &Fake) -> Vec<String> {
        let d = file_deck(f);
        let s = d.slides.iter().find(|s| s.id == 256).unwrap();
        let b = s.shapes.iter().find(|x| x.id == 3).unwrap();
        b.paras
            .iter()
            .map(|p| p.runs.iter().map(|r| r.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn one_plan_applied_to_two_decks_is_still_refused_on_the_first() {
        let f = Fake::new();
        f.deck();
        f.put("b.pptx", unzip(&corpus("paragraphs")));
        read_deck(&f, PATH);
        read_deck(&f, "b.pptx");
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "Planned body")]),
        );
        ok(from_files(&f, json!("plan/a.json")));
        let t = ok(real(
            &f,
            &json!({"path": "b.pptx", "ops_file": "plan/a.json"}),
        ));
        assert!(t.contains("1 change written"), "{t}");
        let t = err(from_files(&f, json!("plan/a.json")));
        assert!(t.contains("was already applied to talk.pptx"), "{t}");
        let t = err(real(
            &f,
            &json!({"path": "b.pptx", "ops_file": "plan/a.json"}),
        ));
        assert!(t.contains("was already applied to b.pptx"), "{t}");
    }

    #[test]
    fn an_svg_as_operation_70_of_a_file_gets_its_fallback() {
        let f = Fake::new();
        f.deck();
        f.file("figs/plot.svg", SVG.as_bytes());
        read_deck(&f, PATH);
        let mut ops: Vec<Value> = (0..69)
            .map(|i| set_text("256/3", &format!("v{i}")))
            .collect();
        ops.push(add_svg("figs/plot.svg", 1.0));
        plan(&f, "plan/a.json", None, Value::Array(ops));
        let args = json!({"path": PATH, "ops_file": "plan/a.json"});
        let Answer::Wait { keep, .. } = real(&f, &args) else {
            panic!("no wait for the SVG's PNG")
        };
        let mut resumed = args.clone();
        resumed["_ops"] = keep["_ops"].clone();
        let t = ok(real(&f, &resumed));
        assert!(t.contains("talk.pptx: 70 changes written."), "{t:.300}");
        assert_eq!(f.part(SLIDE).matches("<asvg:svgBlip ").count(), 1);
    }

    /// An append the call moved after a paragraph a person added is queued
    /// as moved: replayed onto a save with yet another paragraph, it lands
    /// after both, never on the person's.
    #[test]
    fn a_queued_append_keeps_its_place_after_a_persons_paragraphs() {
        for from_file in [false, true] {
            let f = Fake::new();
            f.deck();
            read_deck(&f, PATH);
            person_adds(&f, "Third point", "The person's fourth");
            f.held.borrow_mut().insert(PATH.into());
            let op =
                json!({"op": "set_text", "shape": "256/3", "para": 4, "text": "The agent's line"});
            let t = if from_file {
                plan(&f, "plan/a.json", None, json!([op]));
                ok(from_files(&f, json!("plan/a.json")))
            } else {
                ok(real(&f, &json!({"path": PATH, "ops": [op]})))
            };
            assert!(t.contains("1 change is queued"), "{t}");
            // While it waits the person adds one more, saves and closes.
            person_adds(&f, "The person's fourth", "The person's fifth");
            f.held.borrow_mut().clear();
            let r = replay(&f, PATH, &edit::apply, false);
            assert_eq!((r.applied, r.unfit), (1, 0), "from a file: {from_file}");
            assert_eq!(
                body_paras(&f),
                [
                    "First point",
                    "Second point",
                    "Third point",
                    "The person's fourth",
                    "The person's fifth",
                    "The agent's line"
                ],
                "from a file: {from_file}"
            );
        }
    }

    /// A plan taken from another session's look of a version newer than this
    /// session's look is refused (the person's change before it would pass
    /// unjudged); after a read it is older than the look, and judged.
    #[test]
    fn a_plan_from_a_version_newer_than_the_look_is_refused_until_read() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.person(SLIDE, "Builds by paragraph", "The person's title");
        as_session(&f, "B");
        read_deck(&f, PATH);
        let s1 = f.sha(PATH);
        as_session(&f, "A");
        plan(
            &f,
            "plan/a.json",
            Some(&s1),
            json!([
                set_text("256/2", "Planned title"),
                set_text("257/2", "Planned 257")
            ]),
        );
        f.person("ppt/slides/slide3.xml", "Top one", "The person's top");
        let t = err(from_files(&f, json!("plan/a.json")));
        assert!(
            t.ends_with("\n\nNothing was written: plan/a.json was made from a version of talk.pptx newer than the one you last read: read it (deck_read {\"path\": \"talk.pptx\"}), then send the file again."),
            "{t}"
        );
        assert_eq!(f.writes.get(), 0);
        read_deck(&f, PATH);
        let t = ok(from_files(&f, json!("plan/a.json")));
        assert!(t.contains("2 changes written"), "{t}");
        assert!(f.part(SLIDE).contains("Planned title"));
    }

    /// The other order: another session's look of the version planned from
    /// is older than this session's look, and the plan is judged against it.
    #[test]
    fn a_plan_from_another_sessions_older_look_is_judged_against_it() {
        let f = Fake::new();
        f.deck();
        as_session(&f, "B");
        read_deck(&f, PATH);
        let s0 = f.sha(PATH);
        as_session(&f, "A");
        f.person(SLIDE, "Builds by paragraph", "The person's title");
        read_deck(&f, PATH);
        plan(&f, "plan/a.json", Some(&s0), three());
        f.person("ppt/slides/slide2.xml", "Top one", "The person's top");
        let t = ok(from_files(&f, json!("plan/a.json")));
        assert!(t.contains("talk.pptx: 1 change written."), "{t}");
        assert!(
            t.contains("1 set_text: slide 256 #2: its text changed since the plan was made"),
            "{t}"
        );
        assert!(
            t.contains("3 set_text: slide 257 #2: its text changed since the plan was made"),
            "{t}"
        );
        assert!(
            f.part(SLIDE).contains("Planned body") && f.part(SLIDE).contains("The person's title")
        );
    }

    #[test]
    fn a_plan_whose_version_was_swept_is_refused_whole() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let s0 = f.sha(PATH);
        f.person(SLIDE, "Builds by paragraph", "Once");
        read_deck(&f, PATH);
        f.person(SLIDE, "Once", "Twice");
        read_deck(&f, PATH);
        plan(&f, "plan/a.json", Some(&s0), three());
        let t = err(from_files(&f, json!("plan/a.json")));
        assert!(t.contains("the plugin no longer keeps that version"), "{t}");
    }

    #[test]
    fn a_plan_of_a_deck_replaced_under_its_path_is_refused() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let s0 = f.sha(PATH);
        plan(
            &f,
            "plan/a.json",
            Some(&s0),
            json!([set_text("256/3", "x")]),
        );
        f.put(PATH, unzip(&corpus("objects")));
        read_deck(&f, PATH);
        let t = err(from_files(&f, json!("plan/a.json")));
        assert!(
            t.contains("is no longer the deck the plan was made from"),
            "{t}"
        );
    }

    #[test]
    fn an_interrupted_replay_keeps_its_files_marked_and_a_replay_that_did_nothing_clears_them() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.held.borrow_mut().insert(PATH.into());
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "As planned")]),
        );
        ok(from_files(&f, json!("plan/a.json")));
        // Cut off in its write: the file moved on from what it was about to write over.
        let key = crate::plugin::key(PATH);
        let mut q = load_queue(&f, &key, PATH);
        q.entries[0].applying = Some(f.sha(PATH));
        assert!(store_queue(&f, PATH, &key, &q));
        f.bump(PATH);
        f.held.borrow_mut().clear();
        replay(&f, PATH, &edit::apply, false);
        assert!(err(from_files(&f, json!("plan/a.json"))).contains("was already applied"));
        // Every operation left out: nothing of it applied, not marked.
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        f.held.borrow_mut().insert(PATH.into());
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "As planned")]),
        );
        ok(from_files(&f, json!("plan/a.json")));
        f.person(SLIDE, "Second point", "The person's second");
        f.held.borrow_mut().clear();
        let r = replay(&f, PATH, &edit::apply, false);
        assert_eq!((r.applied, r.unfit), (0, 1));
        read_deck(&f, PATH);
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "As planned")]),
        );
        let t = ok(from_files(&f, json!("plan/a.json")));
        assert!(t.contains("1 change written"), "{t}");
    }

    #[test]
    fn a_call_cut_off_after_its_write_has_marked_its_files() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        plan(
            &f,
            "plan/a.json",
            None,
            json!([set_text("256/3", "Planned body")]),
        );
        *f.stop_at.borrow_mut() = Some(WRITERS.into());
        let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            from_files(&f, json!("plan/a.json"))
        }));
        assert!(cut.is_err());
        assert_eq!(f.writes.get(), 1);
        *f.stop_at.borrow_mut() = None;
        assert!(err(from_files(&f, json!("plan/a.json"))).contains("was already applied"));
    }

    #[test]
    fn one_file_named_twice_by_two_spellings_is_refused_and_a_bom_is_taken() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let ops = json!([set_text("256/3", "x")]).to_string();
        f.file("plan/a.json", ops.as_bytes());
        f.file("plan/A.json", ops.as_bytes());
        let t = err(from_files(&f, json!(["plan/a.json", "plan/A.json"])));
        assert_eq!(t, "Nothing was written. plan/a.json and plan/A.json hold the same operations: name the file once");
        f.file("plan/bom.json", format!("\u{feff}{ops}").as_bytes());
        let t = ok(from_files(&f, json!("plan/bom.json")));
        assert!(t.contains("1 change written"), "{t}");
    }

    /// Two stale files of one call: what is left out is named by file and
    /// number; one undo of the call clears both files' marks.
    #[test]
    fn two_files_of_a_stale_plan_name_what_is_left_out_and_one_undo_clears_both() {
        let f = Fake::new();
        f.deck();
        read_deck(&f, PATH);
        let s0 = f.sha(PATH);
        plan(
            &f,
            "plan/a.json",
            Some(&s0),
            json!([set_text("257/2", "A's"), set_text("256/2", "A's title")]),
        );
        plan(
            &f,
            "plan/b.json",
            Some(&s0),
            json!([set_text("256/3", "B's body")]),
        );
        f.person(SLIDE, "Builds by paragraph", "The person's title");
        read_deck(&f, PATH);
        let t = ok(from_files(&f, json!(["plan/a.json", "plan/b.json"])));
        assert!(t.contains("talk.pptx: 2 changes written."), "{t}");
        assert!(
            t.contains(
                "  plan/a.json 2 set_text: slide 256 #2: its text changed since the plan was made"
            ),
            "{t}"
        );
        let t = err(from_files(&f, json!("plan/b.json")));
        assert!(t.contains("plan/b.json was already applied to talk.pptx just now (as part of an edit of 2 changes written)"), "{t}");
        ok(real(&f, &undo_args(&f)));
        // Undone: neither file is marked any more (the deck has moved on
        // twice since the version they name, so they are refused for that).
        let t = err(from_files(&f, json!(["plan/a.json", "plan/b.json"])));
        assert!(
            !t.contains("already applied") && t.contains("no longer keeps that version"),
            "{t}"
        );
        let t = err(from_files(&f, json!("plan/b.json")));
        assert!(!t.contains("already applied"), "{t}");
    }
}
