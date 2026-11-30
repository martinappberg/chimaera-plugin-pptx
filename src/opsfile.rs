//! `deck_edit`'s operations from files (`ops_file`): many changes a script
//! worked out, sent as one call instead of typed. Each file is a JSON list
//! of operations, or `{"planned": "<sha256 of the deck the script read>",
//! "ops": [...]}`; several files in one call are one edit, in the order
//! named, their `@k` renumbered so each still means operation k of its own
//! file. Every operation passes the checks a typed one does.
//!
//! Two guards a typed call does not need. A plan may be older than the
//! deck (a script planned, a person edited, the agent looked again): it is
//! applied only against the version it was planned from (`basis`). And a
//! file applied once is not applied again by mistake (an additive plan run
//! twice doubles every box): the content of each file applied is
//! remembered per deck in a small kept map (`APPLIED`).
//!
//! Every string from a file that reaches an answer is a path checked here
//! (shown plain, cut) or a label quoted by `timing::label`.

use chimaera_plugin_api::serde_json::{self, json, Map, Value};

use crate::edit;
use crate::edit_tool::Host;
use crate::snapshot;

/// Files one call may name.
pub const FILES_MAX: usize = 8;
/// One file's bytes.
pub const FILE_BYTES_MAX: u64 = 256 << 10;
/// The kept-state key of the files applied, and how many it remembers.
pub const APPLIED: &str = "applied";
pub const APPLIED_MAX: usize = 16;
/// A path is shown in an answer up to this many characters.
const SHOWN_MAX: usize = 120;

/// The keys of an operation that address what an earlier operation of the
/// call made (as `queue::renumber` finds them).
const REF_KEYS: &[&str] = &["slide", "shape", "after", "placeholder"];

/// One file of a call.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    /// As the call named it (checked: a workspace `.json` path).
    pub path: String,
    /// Its content's identity: a 64-bit hash of its bytes, with their
    /// length (not a secret: it tells one file's content from another's).
    pub id: String,
    /// The sha256 of the deck the script planned from, when it says.
    pub planned: Option<String>,
    /// Its mtime (ms).
    pub mtime: u64,
    /// Its operations' place in the joined list: `offset..offset + len`.
    pub offset: usize,
    pub len: usize,
}

/// The files of one call, read and checked, and their operations joined.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub files: Vec<File>,
    pub ops: Vec<Value>,
    /// What the call read, as one identity: a waiting call resumed later
    /// reads its files again and compares (`deck_edit`'s `_ops`).
    pub id: String,
}

/// A path as an answer shows it: checked to hold no control or direction
/// character, so shown plain, cut to `SHOWN_MAX` characters.
pub fn shown(path: &str) -> String {
    if path.chars().count() > SHOWN_MAX {
        format!("{}…", path.chars().take(SHOWN_MAX - 1).collect::<String>())
    } else {
        path.to_string()
    }
}

const HOW: &str = "a JSON list of operations, or {\"planned\": \"<sha256 of the deck the script read>\", \"ops\": [...]}";

/// The paths `ops_file` names: one string or a list of up to `FILES_MAX`,
/// each a workspace-relative `.json` file, none twice.
pub fn paths(v: &Value) -> Result<Vec<String>, String> {
    let raw: Vec<&Value> = match v {
        Value::String(_) => vec![v],
        Value::Array(l) => l.iter().collect(),
        _ => {
            return Err(
                "ops_file: give the path of a .json file of operations (from the workspace's root), or a list of up to 8 of them".into(),
            )
        }
    };
    if raw.is_empty() {
        return Err("ops_file is an empty list: name a .json file of operations".into());
    }
    if raw.len() > FILES_MAX {
        return Err(format!(
            "ops_file names {} files: at most {FILES_MAX} in one call (send the rest in the next call)",
            raw.len()
        ));
    }
    let mut out: Vec<String> = Vec::new();
    for r in raw {
        let s = r.as_str().unwrap_or("");
        let p = crate::picture::clean_path(s).filter(|p| {
            p.to_ascii_lowercase().ends_with(".json") && !p.chars().any(crate::queue::refused)
        });
        let Some(p) = p else {
            return Err(format!(
                "ops_file: {} is not a .json file inside this workspace: give its path from the workspace's root, without ..",
                crate::timing::label(&r.as_str().map_or_else(|| r.to_string(), str::to_string))
            ));
        };
        if out.contains(&p) {
            return Err(format!(
                "ops_file names {} twice: name each file once (they are applied in the order named)",
                shown(&p)
            ));
        }
        out.push(p);
    }
    Ok(out)
}

/// A file's content as one identity.
fn content_id(text: &str) -> String {
    format!("{:016x}{:x}", snapshot::hash(text), text.len())
}

/// The `planned` and operations a file holds, or why it holds none.
fn parse(p: &str, text: &str) -> Result<(Option<String>, Vec<Value>), String> {
    let v: Value = serde_json::from_str(text).map_err(|e| {
        format!(
            "{} is not JSON (line {}, column {}: {}): have the script write it with a JSON library (json.dump), as {HOW}",
            shown(p),
            e.line(),
            e.column(),
            crate::queue::cut(&reason(&e))
        )
    })?;
    match v {
        Value::Array(ops) => Ok((None, ops)),
        Value::Object(mut m) => {
            if let Some(k) = m.keys().find(|k| *k != "planned" && *k != "ops") {
                return Err(format!(
                    "{} has a key {} a file of operations does not take: it holds {HOW}",
                    shown(p),
                    crate::timing::label(k)
                ));
            }
            let planned = match m.remove("planned") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if snapshot::is_sha(&s.trim().to_ascii_lowercase()) => {
                    Some(s.trim().to_ascii_lowercase())
                }
                Some(_) => {
                    return Err(format!(
                        "{}: planned must be the sha256 of the deck file the script read, 64 hex digits (in Python: hashlib.sha256(open(deck, \"rb\").read()).hexdigest())",
                        shown(p)
                    ))
                }
            };
            match m.remove("ops") {
                Some(Value::Array(ops)) => Ok((planned, ops)),
                _ => Err(format!("{} has no \"ops\" list: it holds {HOW}", shown(p))),
            }
        }
        other => Err(format!(
            "{} holds {}, not operations: it holds {HOW}",
            shown(p),
            match other {
                Value::String(_) => "a string",
                Value::Number(_) => "a number",
                Value::Bool(_) => "true or false",
                _ => "null",
            }
        )),
    }
}

/// The parser's own words without the place it adds (said apart).
fn reason(e: &serde_json::Error) -> String {
    let t = e.to_string();
    match t.rfind(" at line ") {
        Some(i) => t[..i].to_string(),
        None => t,
    }
}

/// `ops` of one file, numbered from `offset` in the joined list: each
/// `@k` (operation k of this file) becomes `@<offset + k>`. A reference to
/// an operation that is not an earlier one of the same file is refused: a
/// file's numbers never reach into another file.
fn shift(p: &str, ops: Vec<Value>, offset: usize) -> Result<Vec<Value>, String> {
    let mut out = Vec::with_capacity(ops.len());
    for (i, mut op) in ops.into_iter().enumerate() {
        let k = i + 1;
        for key in REF_KEYS {
            let Some(s) = op[*key].as_str() else { continue };
            let Some(rest) = s.trim().strip_prefix('@') else {
                continue;
            };
            let (num, tail) = match rest.split_once('/') {
                Some((n, t)) => (n, format!("/{t}")),
                None => (rest, String::new()),
            };
            // Not a number: the operation says so in its own words.
            let Ok(n) = num.trim().parse::<usize>() else {
                continue;
            };
            if n == 0 || n >= k {
                return Err(format!(
                    "{} operation {k} ({}): {key} {} names operation {n}, which is not an earlier operation of this file: @n names what operation n of the same file made, and the files of one call are not numbered together",
                    shown(p),
                    crate::timing::label(op["op"].as_str().unwrap_or("")),
                    crate::timing::label(s)
                ));
            }
            op[*key] = json!(format!("@{}{tail}", n + offset));
        }
        out.push(op);
    }
    Ok(out)
}

/// The files `args["ops_file"]` names, read through the host (each at most
/// `FILE_BYTES_MAX`), checked as typed operations are, and joined. At most
/// `OPS_FROM_FILES_MAX` operations and `OPS_BYTES_MAX` of them in all.
pub fn read(h: &dyn Host, args: &Value) -> Result<Plan, String> {
    let nothing = |e: String| format!("Nothing was written. {e}");
    let paths = paths(&args["ops_file"]).map_err(nothing)?;
    let mut plan = Plan {
        files: Vec::new(),
        ops: Vec::new(),
        id: String::new(),
    };
    let mut bytes = 0usize;
    for p in &paths {
        let (size, mtime, dir) = h.stat(p).map_err(|e| {
            nothing(format!(
                "{} can't be read ({}): check its path from the workspace's root, and that the script wrote it",
                shown(p),
                crate::queue::cut(&e)
            ))
        })?;
        if dir {
            return Err(nothing(format!(
                "{} is a folder: name the .json file of operations in it",
                shown(p)
            )));
        }
        let over = || {
            nothing(format!(
                "{} is over the {} KiB a file of operations may be: split it into smaller files (up to {FILES_MAX} in one call) or over two calls",
                shown(p),
                FILE_BYTES_MAX >> 10
            ))
        };
        if size > FILE_BYTES_MAX {
            return Err(over());
        }
        let raw = h.read_at(p, 0, FILE_BYTES_MAX as u32 + 1).map_err(|e| {
            nothing(format!(
                "{} can't be read ({})",
                shown(p),
                crate::queue::cut(&e)
            ))
        })?;
        if raw.len() as u64 > FILE_BYTES_MAX {
            return Err(over());
        }
        let text = String::from_utf8(raw).map_err(|_| {
            nothing(format!(
                "{} is not UTF-8 text: have the script write it as UTF-8 JSON",
                shown(p)
            ))
        })?;
        let id = content_id(&text);
        // One file under two spellings (plan/a.json and plan/A.json on a
        // disk that ignores case), or a copy of it: applied once, or twice.
        if let Some(f) = plan.files.iter().find(|f| f.id == id) {
            return Err(nothing(format!(
                "{} and {} hold the same operations: name the file once",
                shown(&f.path),
                shown(p)
            )));
        }
        // A byte-order mark some editors write is no part of the JSON.
        let (planned, ops) =
            parse(p, text.strip_prefix('\u{feff}').unwrap_or(&text)).map_err(nothing)?;
        drop(text);
        if ops.is_empty() {
            return Err(nothing(format!(
                "{} holds no operations: have the script write the changes it worked out into it",
                shown(p)
            )));
        }
        let total = plan.ops.len() + ops.len();
        if total > edit::OPS_FROM_FILES_MAX {
            return Err(nothing(format!(
                "the files hold {} operations or more: at most {} in one call from files (send the rest in the next call)",
                total,
                edit::OPS_FROM_FILES_MAX
            )));
        }
        if let Some(i) = ops.iter().position(|o| o["op"] == "create") {
            return Err(nothing(format!(
                "{} operation {}: create is not taken from a file: make the deck with create in ops, then send the file",
                shown(p),
                i + 1
            )));
        }
        edit::check_each(&ops).map_err(|e| nothing(format!("{} {e}", shown(p))))?;
        bytes += Value::Array(ops.clone()).to_string().len();
        if bytes > edit::OPS_BYTES_MAX {
            return Err(nothing(format!(
                "the operations in these files come to over {} KiB, more than one call takes: send them over two calls",
                edit::OPS_BYTES_MAX >> 10
            )));
        }
        let offset = plan.ops.len();
        let len = ops.len();
        plan.ops.extend(shift(p, ops, offset).map_err(nothing)?);
        plan.files.push(File {
            path: p.clone(),
            id,
            planned,
            mtime,
            offset,
            len,
        });
    }
    let ids: Vec<&str> = plan.files.iter().map(|f| f.id.as_str()).collect();
    plan.id = content_id(&ids.join(","));
    Ok(plan)
}

impl Plan {
    /// The file operation `i` (0-based, joined) came from, and its number
    /// in that file (1-based).
    pub fn place(&self, i: usize) -> Option<(&File, usize)> {
        self.files
            .iter()
            .find(|f| (f.offset..f.offset + f.len).contains(&i))
            .map(|f| (f, i - f.offset + 1))
    }

    /// How an answer numbers operation `i`: its number in its file, after
    /// the file's path when the call named several.
    pub fn num(&self, i: usize) -> String {
        match self.place(i) {
            Some((f, k)) if self.files.len() > 1 => format!("{} {k}", shown(&f.path)),
            Some((_, k)) => k.to_string(),
            None => (i + 1).to_string(),
        }
    }

    /// The answer's first line: how many operations came from which file.
    pub fn head(&self) -> String {
        let one = |f: &File| {
            format!(
                "{} operation{} from {}",
                f.len,
                if f.len == 1 { "" } else { "s" },
                shown(&f.path)
            )
        };
        match self.files.as_slice() {
            [f] => format!("{}.\n", one(f)),
            many => format!(
                "{} operations from {} files, as one edit: {}.\n",
                many.iter().map(|f| f.len).sum::<usize>(),
                many.len(),
                many.iter().map(one).collect::<Vec<_>>().join(", ")
            ),
        }
    }

    /// A refusal of the joined operations (`apply`'s "operation 14
    /// (set_text): …") named by file and its number there, its `@k` back in
    /// that file's numbers.
    pub fn relabel(&self, e: &str) -> String {
        let Some(rest) = e.strip_prefix("operation ") else {
            return e.to_string();
        };
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let Some((f, k)) = rest[..digits]
            .parse::<usize>()
            .ok()
            .and_then(|g| self.place(g.checked_sub(1)?))
        else {
            return e.to_string();
        };
        let tail = back(&rest[digits..], f.offset, f.len).replace(" of this call", " of this file");
        format!("{} operation {k}{tail}", shown(&f.path))
    }
}

/// `@n` and `operation n` in `text` for n in `offset+1..=offset+len`, in the
/// file's own numbers: only where a word starts, and never inside quotes
/// (an answer quotes deck text, as `timing::label` does, and "cooperation
/// 12" or a title "@12" is no reference).
fn back(text: &str, offset: usize, len: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut quoted, mut escaped, mut prev) = (false, false, ' ');
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap_or(' ');
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
        } else if c == '"' {
            quoted = true;
        } else if !prev.is_alphanumeric() {
            let lead = ["@", "operation "]
                .into_iter()
                .find(|l| rest.starts_with(l));
            if let Some(lead) = lead {
                let after = &rest[lead.len()..];
                let digits = after.bytes().take_while(u8::is_ascii_digit).count();
                if let Ok(n) = after[..digits].parse::<usize>() {
                    if n > offset && n <= offset + len {
                        out.push_str(&format!("{lead}{}", n - offset));
                        i += lead.len() + digits;
                        prev = '0';
                        continue;
                    }
                }
            }
        }
        out.push(c);
        prev = c;
        i += c.len_utf8();
    }
    out
}

/// What a call's files are checked against.
#[derive(Debug, Clone, PartialEq)]
pub enum Basis {
    /// The deck as it is now (and the session's look, as typed operations).
    Now,
    /// The deck at this sha256: an earlier version the files were planned from.
    Old(String),
}

/// What the files were planned from, given the deck's sha256 and mtime now:
/// a file that states `planned` names the version; one that does not is
/// taken as planned from the deck now only when it was written after the
/// deck last changed. Files of one call planned from different versions
/// are refused: they are one edit. `ago` says how long before now a time
/// was.
pub fn basis(
    plan: &Plan,
    deck: &str,
    sha_now: &str,
    deck_mtime: u64,
    ago: &dyn Fn(u64) -> String,
) -> Result<Basis, String> {
    let mut bases: Vec<(Basis, &File)> = Vec::new();
    for f in &plan.files {
        let b = match &f.planned {
            Some(s) if s == sha_now => Basis::Now,
            Some(s) => Basis::Old(s.clone()),
            // Not before (>=, not >): a file system that keeps mtimes to the
            // second gives a plan written in the second the deck was read the
            // deck's own time, and an honest plan would be refused.
            None if f.mtime >= deck_mtime => Basis::Now,
            None => {
                // How long ago each was is said only when the two differ
                // in words ("just now" for both says nothing).
                let (deck_ago, file_ago) = (ago(deck_mtime), ago(f.mtime));
                let when = if deck_ago == file_ago {
                    String::new()
                } else {
                    format!(" (the deck {deck_ago}, the file {file_ago})")
                };
                return Err(format!(
                    "Nothing was written: {deck} was saved after {} was written{when}, so the file may be a plan of an older deck. Run the script again on the deck as it is, or have it state \"planned\": the sha256 of the deck file it read.",
                    shown(&f.path)
                ));
            }
        };
        bases.push((b, f));
    }
    let (first, f1) = bases[0].clone();
    if let Some((_, f2)) = bases.iter().find(|(b, _)| *b != first) {
        return Err(format!(
            "Nothing was written: {} and {} were planned from different versions of {deck}, and the files of one call are one edit, planned from one version. Run the script again on the deck as it is.",
            shown(&f1.path),
            shown(&f2.path)
        ));
    }
    Ok(first)
}

/// The refusal of a plan from a version of the deck the plugin no longer
/// knows.
pub fn unknown(plan: &Plan, deck: &str) -> String {
    let f = plan
        .files
        .iter()
        .find(|f| f.planned.is_some())
        .unwrap_or(&plan.files[0]);
    format!(
        "Nothing was written: {} was planned from another version of {deck} than it is now (its \"planned\" is not the sha256 of the deck now), and the plugin no longer keeps that version to check the plan against: the deck changed since the plan was made. Run the script again on the deck as it is.",
        shown(&f.path)
    )
}

fn deck_id(path: &str) -> String {
    format!("{:016x}", snapshot::hash(path))
}

/// A mark's key: the deck and the file's content, so that one plan applied
/// to two decks is two marks.
fn mark_key(path: &str, id: &str) -> String {
    format!("{}:{id}", deck_id(path))
}

/// The end of a deck's sha256 an applied mark keeps (an Undo line names an
/// edit by fewer of its digits).
fn sha_end(sha: &str) -> String {
    sha.get(sha.len().saturating_sub(16)..)
        .unwrap_or("")
        .to_string()
}

/// The refusal of a call one of whose files was applied to `path` already
/// (as remembered in `applied`, the kept map), or None.
pub fn already(
    applied: &Value,
    plan: &Plan,
    path: &str,
    ago: &dyn Fn(u64) -> String,
) -> Option<String> {
    plan.files.iter().find_map(|f| {
        let e = applied.get(mark_key(path, &f.id))?;
        let n = e["n"].as_u64().unwrap_or(0) as usize;
        let done = if e["q"].is_u64() { "queued" } else { "written" };
        // The count is the whole edit's: with other files beside it, this
        // file did not make them alone.
        let what = if e["k"].as_u64().unwrap_or(1) > 1 {
            format!("as part of an edit of {} {done}", crate::queue::changes(n))
        } else {
            format!("{} {done}", crate::queue::changes(n))
        };
        Some(format!(
            "Nothing was written: {} was already applied to {path} {} ({what}). To apply the same changes again on purpose, send them in ops, or have the script write a new plan.",
            shown(&f.path),
            ago(e["at"].as_u64().unwrap_or(0))
        ))
    })
}

/// `applied` with the call's files marked as applied to `path` at `now`:
/// `n` changes, written as the file with sha256 `after`, or queued as entry
/// `queued`. The oldest marks go past `APPLIED_MAX`.
pub fn marked(
    applied: &Value,
    plan: &Plan,
    path: &str,
    n: usize,
    after: Option<&str>,
    queued: Option<u64>,
    now: u64,
) -> Value {
    let mut m: Map<String, Value> = applied.as_object().cloned().unwrap_or_default();
    for f in &plan.files {
        let mut e = json!({"d": deck_id(path), "at": now, "n": n, "k": plan.files.len()});
        if let Some(s) = after {
            e["e"] = json!(sha_end(s));
        }
        if let Some(q) = queued {
            e["q"] = json!(q);
        }
        m.insert(mark_key(path, &f.id), e);
    }
    bounded(m)
}

fn bounded(mut m: Map<String, Value>) -> Value {
    // Each entry is about 120 bytes: no other bound is needed.
    while m.len() > APPLIED_MAX {
        let oldest = m
            .iter()
            .min_by_key(|(_, v)| v["at"].as_u64().unwrap_or(0))
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                m.remove(&k);
            }
            None => break,
        }
    }
    Value::Object(m)
}

/// `applied` without the marks of the edit of `path` that produced the
/// file with sha256 `sha` (it was undone), or of the queued entry `queued`
/// (it was dropped or discarded): those files may be applied again.
pub fn unmarked(applied: &Value, path: &str, sha: Option<&str>, queued: Option<u64>) -> Value {
    let d = deck_id(path);
    let end = sha.map(sha_end);
    let mut m: Map<String, Value> = applied.as_object().cloned().unwrap_or_default();
    m.retain(|_, e| {
        let ours = e["d"].as_str() == Some(d.as_str());
        let by_sha = end.is_some() && e["e"].as_str() == end.as_deref();
        let by_queue = queued.is_some() && e["q"].as_u64() == queued;
        !(ours && (by_sha || by_queue))
    });
    bounded(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_stay_within_their_file() {
        let ops = vec![
            json!({"op": "add_slide", "layout": "Title Only"}),
            json!({"op": "add_text", "slide": "@1", "text": "x", "box": {"x": 1, "y": 1, "w": 2, "h": 1}}),
            json!({"op": "set_text", "shape": "@2", "text": "y"}),
            json!({"op": "set_box", "shape": "@1/4", "x": 1}),
        ];
        let out = shift("b.json", ops.clone(), 10).unwrap();
        assert_eq!(out[1]["slide"], "@11");
        assert_eq!(out[2]["shape"], "@12");
        assert_eq!(out[3]["shape"], "@11/4");
        // Text is never rewritten.
        assert_eq!(out[1]["text"], "x");
        let mut bad = ops;
        bad[1]["slide"] = json!("@3");
        let e = shift("b.json", bad, 10).unwrap_err();
        assert!(e.starts_with("b.json operation 2 (\"add_text\"): slide \"@3\" names operation 3, which is not an earlier operation of this file"), "{e}");
    }

    #[test]
    fn a_refusal_is_named_by_file_and_number() {
        let f = |p: &str, offset, len| File {
            path: p.into(),
            id: String::new(),
            planned: None,
            mtime: 0,
            offset,
            len,
        };
        let plan = Plan {
            files: vec![f("plan/a.json", 0, 10), f("plan/b.json", 10, 5)],
            ops: vec![Value::Null; 15],
            id: String::new(),
        };
        assert_eq!(
            plan.relabel("operation 14 (set_text): @12: no earlier operation 12 of this call made a slide or shape"),
            "plan/b.json operation 4 (set_text): @2: no earlier operation 2 of this file made a slide or shape"
        );
        assert_eq!(
            plan.relabel("operation 3 (rename): x"),
            "plan/a.json operation 3 (rename): x"
        );
        assert_eq!(
            plan.relabel("the call ran out of time"),
            "the call ran out of time"
        );
        // Not inside quoted deck text, nor inside a word.
        assert_eq!(
            plan.relabel("operation 12 (set_text): its text changed (now \"@12 and operation 13\") with cooperation 12"),
            "plan/b.json operation 2 (set_text): its text changed (now \"@12 and operation 13\") with cooperation 12"
        );
        assert_eq!(plan.num(12), "plan/b.json 3");
        assert_eq!(
            plan.head(),
            "15 operations from 2 files, as one edit: 10 operations from plan/a.json, 5 operations from plan/b.json.\n"
        );
    }

    #[test]
    fn the_applied_map_is_bounded_and_cleared_by_undo_or_drop() {
        let file = |i: usize| File {
            path: format!("p{i}.json"),
            id: format!("{i:016x}10"),
            planned: None,
            mtime: 0,
            offset: 0,
            len: 1,
        };
        let plan = |i| Plan {
            files: vec![file(i)],
            ops: vec![Value::Null],
            id: String::new(),
        };
        let long = format!("{}.pptx", "d".repeat(900));
        let mut m = json!({});
        for i in 0..APPLIED_MAX + 9 {
            let sha = format!("{i:064x}");
            m = marked(&m, &plan(i), &long, 256, Some(&sha), None, 1000 + i as u64);
        }
        let o = m.as_object().unwrap();
        assert_eq!(o.len(), APPLIED_MAX);
        assert!(
            !o.contains_key(&mark_key(&long, &file(0).id))
                && o.contains_key(&mark_key(&long, &file(APPLIED_MAX + 8).id))
        );
        // A deck's path is kept as a hash: an entry stays small whatever the path.
        assert!(
            m.to_string().len() <= APPLIED_MAX * 130,
            "{}",
            m.to_string().len()
        );
        let ago = |_| "just now".to_string();
        let last = APPLIED_MAX + 8;
        assert!(already(&m, &plan(last), &long, &ago).is_some());
        assert!(already(&m, &plan(last), "other.pptx", &ago).is_none());
        let m2 = unmarked(&m, &long, Some(&format!("{last:064x}")), None);
        assert!(already(&m2, &plan(last), &long, &ago).is_none());
        assert_eq!(m2.as_object().unwrap().len(), APPLIED_MAX - 1);
        let q = marked(&json!({}), &plan(1), "d.pptx", 3, None, Some(7), 5);
        let t = already(&q, &plan(1), "d.pptx", &ago).unwrap();
        assert!(t.contains("(3 changes queued)"), "{t}");
        assert!(already(
            &unmarked(&q, "d.pptx", None, Some(7)),
            &plan(1),
            "d.pptx",
            &ago
        )
        .is_none());
    }

    /// One plan applied to two decks is two marks: applied to a, then b, it
    /// is still refused on a; and a mark of a call of several files says the
    /// count is the whole edit's.
    #[test]
    fn a_plan_applied_to_two_decks_stays_marked_on_each() {
        let f = |id: &str, p: &str| File {
            path: p.into(),
            id: id.into(),
            planned: None,
            mtime: 0,
            offset: 0,
            len: 1,
        };
        let one = Plan {
            files: vec![f("aa10", "plan/a.json")],
            ops: vec![],
            id: String::new(),
        };
        let ago = |_| "just now".to_string();
        let m = marked(
            &json!({}),
            &one,
            "a.pptx",
            2,
            Some(&"1".repeat(64)),
            None,
            1,
        );
        let m = marked(&m, &one, "b.pptx", 2, Some(&"2".repeat(64)), None, 2);
        assert!(already(&m, &one, "a.pptx", &ago).is_some());
        assert!(already(&m, &one, "b.pptx", &ago).is_some());
        // Undone on b: still applied to a.
        let m = unmarked(&m, "b.pptx", Some(&"2".repeat(64)), None);
        assert!(already(&m, &one, "a.pptx", &ago).is_some());
        assert!(already(&m, &one, "b.pptx", &ago).is_none());
        let two = Plan {
            files: vec![f("aa10", "plan/a.json"), f("bb10", "plan/b.json")],
            ops: vec![],
            id: String::new(),
        };
        let m = marked(
            &json!({}),
            &two,
            "c.pptx",
            7,
            Some(&"3".repeat(64)),
            None,
            3,
        );
        let t = already(&m, &one, "c.pptx", &ago).unwrap();
        assert!(
            t.contains("(as part of an edit of 7 changes written)"),
            "{t}"
        );
    }
}
