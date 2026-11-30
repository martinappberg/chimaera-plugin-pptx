//! What `deck_edit` keeps between calls, pure: the edits waiting while
//! PowerPoint holds a deck (`edits/<key>/queue.json`, each entry's base
//! snapshot beside it), the results a replay leaves for the session that
//! queued them, the `queues` index in the plugin's kept state, the status
//! chip above the deck, and the undo record (`edits/<key>/undo.json`).
//! Every list and text here is bounded; deck strings are cleaned before
//! they reach the chip or the activity note.

use chimaera_plugin_api::serde_json::{json, Value};

/// Edits waiting per deck.
pub const ENTRIES_MAX: usize = 24;
/// Decks with something waiting (or results to hand back).
pub const DECKS_MAX: usize = 16;
/// Results kept per deck until their session's next call: one for each
/// session that may have an edit waiting, so that with many agents none is
/// left without "your queued changes were applied".
pub const RESULTS_MAX: usize = ENTRIES_MAX;
/// A result nobody collected is dropped after this long (ms).
pub const RESULT_TTL_MS: u64 = 7 * 24 * 3600 * 1000;
/// Decks the index keeps for their results alone (nothing waiting): past
/// this, the oldest are forgotten.
pub const RESULT_DECKS_MAX: usize = 32;
/// Replay attempts an entry may start: one found with this many started
/// (each cut off before it ended) is dropped.
pub const TRIES_MAX: u32 = 3;
/// One result's text.
pub const RESULT_BYTES: usize = 4 << 10;
/// Lines kept per entry (one per operation that ran; a call from files
/// has the most).
pub const LINES_MAX: usize = crate::edit::OPS_FROM_FILES_MAX;
/// One answer or chip line, in characters.
pub const LINE_CHARS: usize = 300;
/// The chip's `text`, `detail` and a status action's message (characters).
pub const CHIP_TEXT_MAX: usize = 120;
pub const CHIP_DETAIL_MAX: usize = 400;
pub const SHOW_MAX: usize = 600;
/// The activity note of one write (characters).
pub const NOTE_MAX: usize = 200;
/// Bytes an undo record keeps (the host takes 16 MiB of in-memory bytes
/// per write), and one kept part (an output file is at most 8 MiB).
pub const UNDO_BYTES_MAX: u64 = 16 << 20;
pub const UNDO_PART_MAX: u64 = 8 << 20;
/// The host's caps on one write's streamed parts.
pub const STREAMED_MAX: usize = 16;

/// The output folder of one deck's edits.
pub fn dir(deck_key: &str) -> String {
    format!("edits/{deck_key}")
}

/// A direction or other control character the host refuses in a chip.
pub(crate) fn refused(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// Plain text for the host: control and direction characters become spaces
/// (line breaks too, unless `lines`), at most `max` characters with `…`
/// when cut. Never empty.
pub fn clean(s: &str, max: usize, lines: bool) -> String {
    let mut t: String = s
        .chars()
        .map(|c| {
            if lines && c == '\n' {
                c
            } else if refused(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    t = t.trim().to_string();
    if t.chars().count() > max {
        t = format!(
            "{}…",
            t.chars().take(max.saturating_sub(1)).collect::<String>()
        );
    }
    if t.is_empty() {
        "-".into()
    } else {
        t
    }
}

/// A line cut to `LINE_CHARS` characters.
pub fn cut(line: &str) -> String {
    if line.chars().count() > LINE_CHARS {
        format!("{}…", line.chars().take(LINE_CHARS - 1).collect::<String>())
    } else {
        line.to_string()
    }
}

/// `1 change`, `3 changes`.
pub fn changes(n: usize) -> String {
    if n == 1 {
        "1 change".into()
    } else {
        format!("{n} changes")
    }
}

/// Bytes cut to at most `max` at a character boundary, with `…`.
fn cap_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max.saturating_sub(4);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// The keys of an operation that address what an earlier operation made
/// (`"@2"`, `"@2/5"`).
const REF_KEYS: &[&str] = &["slide", "shape", "after", "placeholder"];

/// The operations kept (`keep[i]`), their `@n` references renumbered to
/// the kept list. A reference to an operation left out is left as written
/// (it cannot occur: such an operation made nothing, and a reference to it
/// refuses the call).
pub fn renumber(ops: &[Value], keep: &[bool]) -> Vec<Value> {
    let mut new_of = vec![0usize; ops.len()];
    let mut k = 0;
    for (i, kept) in keep.iter().enumerate().take(ops.len()) {
        if *kept {
            k += 1;
            new_of[i] = k;
        }
    }
    let map = |s: &str| -> Option<String> {
        let rest = s.trim().strip_prefix('@')?;
        let (num, tail) = match rest.split_once('/') {
            Some((n, t)) => (n, format!("/{t}")),
            None => (rest, String::new()),
        };
        let i: usize = num.parse().ok()?;
        let to = *new_of.get(i.checked_sub(1)?)?;
        (to > 0).then(|| format!("@{to}{tail}"))
    };
    ops.iter()
        .zip(keep)
        .filter(|(_, k)| **k)
        .map(|(op, _)| {
            let mut op = op.clone();
            for key in REF_KEYS {
                if let Some(new) = op[*key].as_str().and_then(map) {
                    op[*key] = json!(new);
                }
            }
            op
        })
        .collect()
}

/// One call's operations waiting for PowerPoint to close the deck.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub n: u64,
    pub session: Option<String>,
    pub at: u64,
    pub ops: Vec<Value>,
    /// What each did when it was tried, as the answer said it.
    pub lines: Vec<String>,
    /// The file's sha256 a replay was about to write over: set before the
    /// write, cleared with the entry after it.
    pub applying: Option<String>,
    /// Replay attempts started and not ended (stored before each attempt,
    /// cleared when one ends in any orderly way).
    pub tries: u32,
    /// Queued behind earlier entries (not for PowerPoint holding the deck):
    /// its result says so.
    pub behind: bool,
}

/// What a replay left for one session.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub session: Option<String>,
    pub text: String,
    /// When it was left (ms); 0 in a record from before it was kept.
    pub at: u64,
}

/// One deck's queue file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Queue {
    /// The deck this queue belongs to (files are keyed by a hash of it).
    pub path: Option<String>,
    /// Why the entries still wait, as the last replay found (None: PowerPoint
    /// has the deck open, or nothing was tried yet).
    pub wait: Option<String>,
    pub next: u64,
    pub entries: Vec<Entry>,
    pub results: Vec<Outcome>,
    /// What no longer fit at the last replay (for the chip's Show).
    pub unfit: Vec<String>,
}

fn strs(v: &Value, max: usize) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_string))
        .take(max)
        .collect()
}

impl Queue {
    pub fn to_json(&self) -> Value {
        json!({
            "v": 1,
            "path": self.path,
            "wait": self.wait,
            "next": self.next,
            "entries": self.entries.iter().map(|e| json!({
                "n": e.n,
                "session": e.session,
                "at": e.at,
                "ops": e.ops,
                "lines": e.lines,
                "applying": e.applying,
                "tries": e.tries,
                "behind": e.behind,
            })).collect::<Vec<_>>(),
            "results": self.results.iter().map(|r| json!({
                "session": r.session,
                "text": r.text,
                "at": r.at,
            })).collect::<Vec<_>>(),
            "unfit": self.unfit,
        })
    }

    pub fn from_json(v: &Value) -> Queue {
        if v["v"] != 1 {
            return Queue::default();
        }
        Queue {
            path: v["path"].as_str().map(str::to_string),
            wait: v["wait"].as_str().map(|w| clean(w, LINE_CHARS, false)),
            next: v["next"].as_u64().unwrap_or(0),
            entries: v["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .take(ENTRIES_MAX)
                .map(|e| Entry {
                    n: e["n"].as_u64().unwrap_or(0),
                    session: e["session"].as_str().map(str::to_string),
                    at: e["at"].as_u64().unwrap_or(0),
                    ops: e["ops"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .take(crate::edit::OPS_FROM_FILES_MAX)
                        .collect(),
                    lines: strs(&e["lines"], LINES_MAX),
                    applying: e["applying"].as_str().map(str::to_string),
                    tries: e["tries"]
                        .as_u64()
                        .map_or(0, |t| u32::try_from(t).unwrap_or(u32::MAX)),
                    behind: e["behind"].as_bool().unwrap_or(false),
                })
                .collect(),
            results: v["results"]
                .as_array()
                .into_iter()
                .flatten()
                .take(RESULTS_MAX)
                .map(|r| Outcome {
                    session: r["session"].as_str().map(str::to_string),
                    text: cap_bytes(r["text"].as_str().unwrap_or(""), RESULT_BYTES),
                    at: r["at"].as_u64().unwrap_or(0),
                })
                .collect(),
            unfit: strs(&v["unfit"], LINES_MAX),
        }
    }

    pub fn from_bytes(b: &[u8]) -> Queue {
        chimaera_plugin_api::serde_json::from_slice(b)
            .map(|v: Value| Queue::from_json(&v))
            .unwrap_or_default()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.to_json().to_string().into_bytes()
    }

    /// Operations waiting, over every entry.
    pub fn waiting(&self) -> usize {
        self.entries.iter().map(|e| e.ops.len()).sum()
    }

    /// A result for a session, left at `now`, the oldest dropped past
    /// `RESULTS_MAX`.
    pub fn tell(&mut self, session: Option<String>, text: &str, now: u64) {
        self.results.push(Outcome {
            session,
            text: cap_bytes(text, RESULT_BYTES),
            at: now,
        });
        while self.results.len() > RESULTS_MAX {
            self.results.remove(0);
        }
    }

    /// Results older than `RESULT_TTL_MS` dropped; one from a record that
    /// did not keep its time counts from `now`.
    pub fn expire(&mut self, now: u64) {
        for r in &mut self.results {
            if r.at == 0 {
                r.at = now;
            }
        }
        self.results
            .retain(|r| now.saturating_sub(r.at) <= RESULT_TTL_MS);
    }

    /// The newest result's time (0: none).
    pub fn newest(&self) -> u64 {
        self.results.iter().map(|r| r.at).max().unwrap_or(0)
    }

    /// The results for `session`, taken out of the queue.
    pub fn take(&mut self, session: Option<&str>) -> Vec<String> {
        let (mine, rest): (Vec<Outcome>, Vec<Outcome>) = std::mem::take(&mut self.results)
            .into_iter()
            .partition(|r| r.session.as_deref() == session);
        self.results = rest;
        mine.into_iter().map(|r| r.text).collect()
    }

    /// The sessions with results waiting.
    pub fn sessions(&self) -> Vec<Option<String>> {
        let mut out: Vec<Option<String>> = Vec::new();
        for r in &self.results {
            if !out.contains(&r.session) {
                out.push(r.session.clone());
            }
        }
        out
    }
}

// ---- the `queues` index (kept state) ----

/// The decks the index names as having edits waiting.
pub fn waiting_decks(index: &Value) -> Vec<String> {
    index
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(_, v)| v["n"].as_u64().unwrap_or(0) > 0)
                .map(|(k, _)| k.clone())
                .take(DECKS_MAX)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `session` has results waiting for `path`.
pub fn has_results(index: &Value, path: &str, session: Option<&str>) -> bool {
    index[path]["for"]
        .as_array()
        .is_some_and(|l| l.iter().any(|s| s.as_str() == session))
}

fn waits(v: &Value) -> bool {
    v["n"].as_u64().unwrap_or(0) > 0
}

/// Whether a deck may start a queue: it has edits waiting already, or
/// fewer than `DECKS_MAX` decks do (decks holding only results do not
/// count).
pub fn room_for(index: &Value, path: &str) -> bool {
    let m = index.as_object();
    m.is_some_and(|m| m.get(path).is_some_and(waits))
        || m.map_or(0, |m| m.values().filter(|v| waits(v)).count()) < DECKS_MAX
}

/// The index with `path`'s entry as the queue now is (gone when the queue
/// has neither entries nor results). Decks holding only results are
/// forgotten once those are older than `RESULT_TTL_MS`, and past
/// `RESULT_DECKS_MAX` the oldest of them.
pub fn index_with(index: &Value, path: &str, q: &Queue, now: u64) -> Value {
    let mut m = index.as_object().cloned().unwrap_or_default();
    if q.entries.is_empty() && q.results.is_empty() {
        m.remove(path);
    } else {
        m.insert(
            path.to_string(),
            json!({"n": q.entries.len(), "for": q.sessions(), "at": q.newest()}),
        );
    }
    let at = |v: &Value| v["at"].as_u64().unwrap_or(0);
    m.retain(|k, v| k == path || waits(v) || now.saturating_sub(at(v)) <= RESULT_TTL_MS);
    let mut only: Vec<(u64, String)> = m
        .iter()
        .filter(|(_, v)| !waits(v))
        .map(|(k, v)| (at(v), k.clone()))
        .collect();
    if only.len() > RESULT_DECKS_MAX {
        only.sort();
        let over = only.len() - RESULT_DECKS_MAX;
        for (_, k) in only.iter().filter(|(_, k)| k != path).take(over) {
            m.remove(k);
        }
    }
    Value::Object(m)
}

// ---- the chip ----

/// The chip while edits wait.
pub fn waiting_chip(q: &Queue) -> Value {
    let n = q.waiting();
    let lines: Vec<String> = q.entries.iter().flat_map(|e| e.lines.clone()).collect();
    let text = match q.wait {
        Some(_) => format!("{} waiting to be applied", changes(n)),
        None => format!("{} waiting until PowerPoint closes", changes(n)),
    };
    json!({
        "text": clean(&text, CHIP_TEXT_MAX, false),
        "tone": "warn",
        "detail": clean(&lines.join("\n"), CHIP_DETAIL_MAX, true),
        "actions": [
            {"id": "apply", "label": "Apply now", "tone": "primary"},
            {"id": "discard", "label": "Discard", "tone": "danger"},
            {"id": "show", "label": "Show"},
        ],
    })
}

/// The chip after a replay that left something out.
pub fn unfit_chip(unfit: &[String]) -> Value {
    let n = unfit.len().max(1);
    let text = if n == 1 {
        "1 queued change no longer fits".to_string()
    } else {
        format!("{n} queued changes no longer fit")
    };
    json!({
        "text": clean(&text, CHIP_TEXT_MAX, false),
        "tone": "warn",
        "detail": clean(&unfit.join("\n"), CHIP_DETAIL_MAX, true),
        "actions": [
            {"id": "show", "label": "Show"},
            {"id": "dismiss", "label": "Dismiss"},
        ],
    })
}

/// What the chip's Show says: one line (the host shows a message as one),
/// its parts separated by ` · `.
pub fn show_text(path: &str, q: &Queue) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !q.entries.is_empty() {
        let head = match &q.wait {
            Some(w) => format!("Waiting for {path} ({w}):"),
            None => format!("Waiting until PowerPoint closes {path}:"),
        };
        let lines: Vec<&str> = q
            .entries
            .iter()
            .flat_map(|e| e.lines.iter())
            .map(String::as_str)
            .collect();
        parts.push(format!("{head} {}", lines.join(" · ")));
    }
    if !q.unfit.is_empty() {
        parts.push(format!(
            "No longer fit (what the person changed stands): {}",
            q.unfit.join(" · ")
        ));
    }
    if parts.is_empty() {
        parts.push(format!("Nothing is waiting for {path}."));
    }
    clean(&parts.join(" · "), SHOW_MAX, false)
}

/// A replay's result for the session that queued the entry (`behind`: it
/// queued behind earlier entries, not for PowerPoint holding the deck).
pub fn result_text(
    path: &str,
    when: &str,
    applied: &[String],
    left: &[String],
    behind: bool,
) -> String {
    let mut t = match (behind, applied.is_empty()) {
        (false, false) => {
            format!("While PowerPoint had {path} open, your queued changes were applied {when}")
        }
        (false, true) => format!(
            "While PowerPoint had {path} open, none of your queued changes could be applied {when}"
        ),
        (true, false) => {
            format!("Your changes queued for {path} behind earlier ones were applied after them")
        }
        (true, true) => format!(
            "None of your changes queued for {path} behind earlier ones could be applied after them"
        ),
    };
    t.push_str(":\n");
    for l in applied {
        t.push_str(&format!("  {}\n", cut(l)));
    }
    if !left.is_empty() {
        t.push_str(if behind {
            "Not applied (what a person changed meanwhile stands):\n"
        } else {
            "Not applied (what the person changed while it was open stands):\n"
        });
        for l in left {
            t.push_str(&format!("  {}\n", cut(l)));
        }
    }
    t.push_str("Read the deck again (deck_read) before you change it further.\n\n");
    cap_bytes(&t, RESULT_BYTES)
}

/// A result for an entry that was not applied at all.
pub fn dropped_text(path: &str, why: &str, lines: &[String], behind: bool) -> String {
    let mut t = if behind {
        format!("Your changes queued for {path} behind earlier ones {why}:\n")
    } else {
        format!("While PowerPoint had {path} open, your queued changes {why}:\n")
    };
    for l in lines {
        t.push_str(&format!("  {}\n", cut(l)));
    }
    t.push('\n');
    cap_bytes(&t, RESULT_BYTES)
}

// ---- undo ----

/// What takes back a deck's last edit: the parts as they were, kept as
/// output files, and the package's part list before the edit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Undo {
    /// The deck it belongs to (files are keyed by a hash of it).
    pub path: String,
    /// The file's sha256 the edit produced: undo runs only while it is so.
    pub sha: String,
    /// The output folder holding the kept parts.
    pub dir: String,
    /// Each part the edit replaced, as it was.
    pub replaced: Vec<Kept>,
    /// Parts the edit added (an undo removes them).
    pub added: Vec<String>,
    /// Each part the edit removed.
    pub removed: Vec<Kept>,
    /// (name, size, crc) of every part before the edit.
    pub list: Vec<(String, u64, u32)>,
    pub at: u64,
    /// The agent session that made the edit (None: a call with no session,
    /// or a record kept before sessions were).
    pub session: Option<String>,
}

/// A part's old bytes, kept as an output file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kept {
    pub part: String,
    pub file: String,
    pub size: u64,
}

/// Parts in one package (the host's cap).
const PARTS_MAX: usize = 4096;

impl Undo {
    pub fn to_bytes(&self) -> Vec<u8> {
        let kept = |l: &[Kept]| -> Vec<Value> {
            l.iter().map(|k| json!([k.part, k.file, k.size])).collect()
        };
        json!({
            "v": 1,
            "path": self.path,
            "sha": self.sha,
            "dir": self.dir,
            "replaced": kept(&self.replaced),
            "added": self.added,
            "removed": kept(&self.removed),
            "list": self.list.iter().map(|(n, s, c)| json!([n, s, c])).collect::<Vec<_>>(),
            "at": self.at,
            "session": self.session,
        })
        .to_string()
        .into_bytes()
    }

    /// The short name of the edit this record takes back, as its answer's
    /// Undo line gives it: the last 8 hex digits of the sha256 the edit
    /// produced.
    pub fn edit(&self) -> &str {
        self.sha
            .get(self.sha.len().saturating_sub(8)..)
            .unwrap_or("")
    }

    pub fn from_bytes(b: &[u8]) -> Option<Undo> {
        let v: Value = chimaera_plugin_api::serde_json::from_slice(b).ok()?;
        if v["v"] != 1 {
            return None;
        }
        let kept = |v: &Value| -> Vec<Kept> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    Some(Kept {
                        part: p[0].as_str()?.to_string(),
                        file: p[1].as_str()?.to_string(),
                        size: p[2].as_u64()?,
                    })
                })
                .take(PARTS_MAX)
                .collect()
        };
        Some(Undo {
            path: v["path"].as_str().unwrap_or("").to_string(),
            sha: v["sha"].as_str()?.to_string(),
            dir: v["dir"].as_str()?.to_string(),
            replaced: kept(&v["replaced"]),
            added: strs(&v["added"], PARTS_MAX),
            removed: kept(&v["removed"]),
            list: v["list"]
                .as_array()
                .into_iter()
                .flatten()
                .take(PARTS_MAX)
                .filter_map(|p| {
                    Some((
                        p[0].as_str()?.to_string(),
                        p[1].as_u64()?,
                        u32::try_from(p[2].as_u64()?).ok()?,
                    ))
                })
                .collect(),
            at: v["at"].as_u64().unwrap_or(0),
            session: v["session"].as_str().map(str::to_string),
        })
    }
}

/// Which parts differ between the list before an edit and the list after
/// its undo (by name, size and crc), at most 8 named.
pub fn list_diff(before: &[(String, u64, u32)], after: &[(String, u64, u32)]) -> Vec<String> {
    let a: std::collections::BTreeSet<&(String, u64, u32)> = before.iter().collect();
    let b: std::collections::BTreeSet<&(String, u64, u32)> = after.iter().collect();
    let mut names: Vec<&str> = a
        .symmetric_difference(&b)
        .map(|(n, _, _)| n.as_str())
        .collect();
    names.dedup();
    names.into_iter().take(8).map(str::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chip_text_is_plain_and_counted_in_characters() {
        let s = clean("a\u{202e}b\u{7}c\nd", 100, false);
        assert_eq!(s, "a b c d");
        assert_eq!(clean("x\ny", 100, true), "x\ny");
        let long = "é".repeat(500);
        let c = clean(&long, CHIP_DETAIL_MAX, true);
        assert_eq!(c.chars().count(), CHIP_DETAIL_MAX);
        assert!(c.ends_with('…'));
        assert_eq!(clean("\u{2066}", 10, false), "-");
        let mut q = Queue::default();
        q.entries.push(Entry {
            n: 1,
            session: None,
            at: 0,
            ops: vec![json!({}), json!({})],
            lines: vec!["1 rename: slide 256 #2 \"\u{202e}evil\"".into(); 40],
            applying: None,
            tries: 0,
            behind: false,
        });
        let chip = waiting_chip(&q);
        assert_eq!(chip["text"], "2 changes waiting until PowerPoint closes");
        let detail = chip["detail"].as_str().unwrap();
        assert!(detail.chars().count() <= CHIP_DETAIL_MAX && !detail.contains('\u{202e}'));
        assert_eq!(
            unfit_chip(&["x".into()])["text"],
            "1 queued change no longer fits"
        );
        assert!(show_text("d.pptx", &q).chars().count() <= SHOW_MAX);
    }

    #[test]
    fn show_is_one_line_its_parts_apart() {
        let mut q = Queue::default();
        q.entries.push(Entry {
            n: 1,
            session: None,
            at: 0,
            ops: vec![json!({}), json!({})],
            lines: vec![
                "set_text: slide 256 #3: text set, 1 paragraph".into(),
                "add_effect: slide 256: click 2".into(),
            ],
            applying: None,
            tries: 0,
            behind: false,
        });
        q.unfit = vec!["rename: slide 257 #2".into()];
        let t = show_text("d.pptx", &q);
        assert_eq!(
            t,
            "Waiting until PowerPoint closes d.pptx: set_text: slide 256 #3: text set, 1 paragraph · add_effect: slide 256: click 2 · No longer fit (what the person changed stands): rename: slide 257 #2"
        );
        q.wait = Some("a PNG of an SVG is still being made".into());
        assert!(show_text("d.pptx", &q)
            .starts_with("Waiting for d.pptx (a PNG of an SVG is still being made): set_text"));
        assert_eq!(waiting_chip(&q)["text"], "2 changes waiting to be applied");
    }

    #[test]
    fn decks_with_only_results_neither_block_queues_nor_stay_forever() {
        let day = 24 * 3600 * 1000;
        let now = 100 * day;
        let mut only = Queue::default();
        only.tell(Some("A".into()), "done", now);
        // Sixteen decks whose results nobody collected: a new deck still
        // finds room to queue.
        let mut idx = json!({});
        for i in 0..DECKS_MAX {
            idx = index_with(&idx, &format!("{i}.pptx"), &only, now);
        }
        assert!(room_for(&idx, "new.pptx"));
        assert!(waiting_decks(&idx).is_empty());
        // Sixteen with edits waiting: no room.
        let mut waiting = only.clone();
        waiting.entries.push(Entry {
            n: 1,
            session: None,
            at: 0,
            ops: vec![json!({})],
            lines: vec![],
            applying: None,
            tries: 0,
            behind: false,
        });
        for i in 0..DECKS_MAX {
            idx = index_with(&idx, &format!("w{i}.pptx"), &waiting, now);
        }
        assert!(!room_for(&idx, "new.pptx") && room_for(&idx, "w3.pptx"));
        // A week later the results-only decks leave the index, at the next
        // store of any deck.
        let later = now + 8 * day;
        let idx2 = index_with(&idx, "w0.pptx", &waiting, later);
        let m = idx2.as_object().unwrap();
        assert_eq!(m.len(), DECKS_MAX, "{idx2}");
        assert!(m.keys().all(|k| k.starts_with('w')));
        // And past RESULT_DECKS_MAX, the oldest go.
        let mut idx = json!({});
        for i in 0..RESULT_DECKS_MAX + 5 {
            let mut q = Queue::default();
            q.tell(None, "x", now + i as u64);
            idx = index_with(&idx, &format!("r{i}.pptx"), &q, now + i as u64);
        }
        let m = idx.as_object().unwrap();
        assert_eq!(m.len(), RESULT_DECKS_MAX);
        assert!(!m.contains_key("r0.pptx") && m.contains_key("r36.pptx"));
        // The queue file drops results older than a week; one from a record
        // that kept no time counts from now.
        let mut q = Queue::default();
        q.tell(Some("A".into()), "old", now);
        q.tell(Some("B".into()), "new", now + 6 * day);
        q.results.push(Outcome {
            session: None,
            text: "untimed".into(),
            at: 0,
        });
        q.expire(now + 8 * day);
        let texts: Vec<&str> = q.results.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["new", "untimed"]);
        assert_eq!(q.results[1].at, now + 8 * day);
    }

    #[test]
    fn references_follow_the_operations_kept() {
        let ops = vec![
            json!({"op": "set_text", "shape": "256/2", "text": "@1"}),
            json!({"op": "add_slide", "layout": "Title Only"}),
            json!({"op": "add_text", "slide": "@2", "text": "@2"}),
            json!({"op": "set_text", "shape": "@3", "text": "x"}),
            json!({"op": "set_box", "shape": "@2/4", "x": 1}),
        ];
        let kept = renumber(&ops, &[false, true, true, true, true]);
        assert_eq!(kept.len(), 4);
        assert_eq!(kept[1]["slide"], "@1");
        // Text is never rewritten.
        assert_eq!(kept[1]["text"], "@2");
        assert_eq!(kept[2]["shape"], "@2");
        assert_eq!(kept[3]["shape"], "@1/4");
    }

    #[test]
    fn a_queue_survives_its_file_and_results_go_to_their_session() {
        let mut q = Queue {
            path: Some("d.pptx".into()),
            wait: Some("the file kept changing".into()),
            next: 3,
            ..Queue::default()
        };
        q.entries.push(Entry {
            n: 2,
            session: Some("A".into()),
            at: 5,
            ops: vec![json!({"op": "rename"})],
            lines: vec!["1 rename: x".into()],
            applying: Some("f".repeat(64)),
            tries: 2,
            behind: true,
        });
        for i in 0..RESULTS_MAX + 2 {
            q.tell(
                Some(if i % 2 == 0 { "A" } else { "B" }.into()),
                &"y".repeat(9000),
                7 + i as u64,
            );
        }
        assert_eq!(q.results.len(), RESULTS_MAX);
        assert!(q.results.iter().all(|r| r.text.len() <= RESULT_BYTES));
        let back = Queue::from_bytes(&q.to_bytes());
        assert_eq!(back, q);
        let mut back = back;
        assert_eq!(back.take(Some("A")).len(), RESULTS_MAX / 2);
        assert_eq!(back.take(Some("A")).len(), 0);
        assert_eq!(back.sessions(), vec![Some("B".to_string())]);
        let idx = index_with(&json!({}), "d.pptx", &back, 20);
        assert_eq!(waiting_decks(&idx), vec!["d.pptx".to_string()]);
        assert!(has_results(&idx, "d.pptx", Some("B")) && !has_results(&idx, "d.pptx", Some("A")));
        let empty = index_with(&idx, "d.pptx", &Queue::default(), 20);
        assert!(empty.as_object().unwrap().is_empty());
        let mut full = json!({});
        for i in 0..DECKS_MAX {
            full = index_with(&full, &format!("{i}.pptx"), &back, 20);
        }
        assert!(!room_for(&full, "new.pptx") && room_for(&full, "3.pptx"));
    }

    #[test]
    fn an_undo_record_survives_its_file() {
        let k = |p: &str, f: &str, size| Kept {
            part: p.into(),
            file: f.into(),
            size,
        };
        let u = Undo {
            path: "talk.pptx".into(),
            sha: "a".repeat(64),
            dir: "edits/k/undo-1".into(),
            replaced: vec![k("ppt/slides/slide1.xml", "edits/k/undo-1/0.bin", 10)],
            added: vec!["ppt/slides/slide9.xml".into()],
            removed: vec![k("ppt/notesSlides/n.xml", "edits/k/undo-1/1.bin", 3)],
            list: vec![("a".into(), 3, 7), ("b".into(), 4, u32::MAX)],
            at: 9,
            session: Some("s-1".into()),
        };
        assert_eq!(Undo::from_bytes(&u.to_bytes()), Some(u.clone()));
        let mut after = u.list.clone();
        after[1].1 = 5;
        assert_eq!(list_diff(&u.list, &after), vec!["b".to_string()]);
        assert!(list_diff(&u.list, &u.list).is_empty());
    }
}
