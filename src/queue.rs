//! What `deck_edit` keeps between calls, pure: the edits waiting while
//! PowerPoint holds a deck (`edits/<key>/queue.json`, each entry's base
//! snapshot beside it), the results a replay leaves for the session that
//! queued them, the `queues` index in the plugin's kept state, the status
//! chip above the deck, and the undo record (`edits/<key>/undo.json`).
//! Every list and text here is bounded; deck strings are cleaned before
//! they reach the chip or the activity note.

use chimaera_plugin_api::serde_json::{json, Map, Value};

/// Edits waiting per deck.
pub const ENTRIES_MAX: usize = 8;
/// Decks with something waiting (or results to hand back).
pub const DECKS_MAX: usize = 16;
/// Results kept per deck until their session's next call.
pub const RESULTS_MAX: usize = 8;
/// One result's text.
pub const RESULT_BYTES: usize = 4 << 10;
/// Lines kept per entry (one per operation that ran).
pub const LINES_MAX: usize = crate::edit::OPS_MAX;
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
fn refused(c: char) -> bool {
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
}

/// What a replay left for one session.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub session: Option<String>,
    pub text: String,
}

/// One deck's queue file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Queue {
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
            "next": self.next,
            "entries": self.entries.iter().map(|e| json!({
                "n": e.n,
                "session": e.session,
                "at": e.at,
                "ops": e.ops,
                "lines": e.lines,
                "applying": e.applying,
            })).collect::<Vec<_>>(),
            "results": self.results.iter().map(|r| json!({
                "session": r.session,
                "text": r.text,
            })).collect::<Vec<_>>(),
            "unfit": self.unfit,
        })
    }

    pub fn from_json(v: &Value) -> Queue {
        if v["v"] != 1 {
            return Queue::default();
        }
        Queue {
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
                        .take(crate::edit::OPS_MAX)
                        .collect(),
                    lines: strs(&e["lines"], LINES_MAX),
                    applying: e["applying"].as_str().map(str::to_string),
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

    /// A result for a session, the oldest dropped past `RESULTS_MAX`.
    pub fn tell(&mut self, session: Option<String>, text: &str) {
        self.results.push(Outcome {
            session,
            text: cap_bytes(text, RESULT_BYTES),
        });
        while self.results.len() > RESULTS_MAX {
            self.results.remove(0);
        }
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

/// Whether a deck may start a queue: it has one, or fewer than `DECKS_MAX`
/// decks do.
pub fn room_for(index: &Value, path: &str) -> bool {
    let m = index.as_object();
    m.is_some_and(|m| m.contains_key(path)) || m.map_or(0, Map::len) < DECKS_MAX
}

/// The index with `path`'s entry as the queue now is (gone when the queue
/// has neither entries nor results).
pub fn index_with(index: &Value, path: &str, q: &Queue) -> Value {
    let mut m = index.as_object().cloned().unwrap_or_default();
    if q.entries.is_empty() && q.results.is_empty() {
        m.remove(path);
    } else {
        m.insert(
            path.to_string(),
            json!({"n": q.entries.len(), "for": q.sessions()}),
        );
    }
    Value::Object(m)
}

// ---- the chip ----

/// The chip while edits wait.
pub fn waiting_chip(q: &Queue) -> Value {
    let n = q.waiting();
    let lines: Vec<String> = q.entries.iter().flat_map(|e| e.lines.clone()).collect();
    json!({
        "text": clean(&format!("{} waiting until PowerPoint closes", changes(n)), CHIP_TEXT_MAX, false),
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

/// What the chip's Show says.
pub fn show_text(path: &str, q: &Queue) -> String {
    let mut t = String::new();
    if !q.entries.is_empty() {
        t.push_str(&format!(
            "Waiting until PowerPoint closes {path}:\n{}",
            q.entries
                .iter()
                .flat_map(|e| e.lines.iter())
                .map(|l| format!("{l}\n"))
                .collect::<String>()
        ));
    }
    if !q.unfit.is_empty() {
        t.push_str(&format!(
            "No longer fit (what the person changed stands):\n{}",
            q.unfit.iter().map(|l| format!("{l}\n")).collect::<String>()
        ));
    }
    if t.is_empty() {
        t = format!("Nothing is waiting for {path}.");
    }
    clean(&t, SHOW_MAX, true)
}

/// A replay's result for the session that queued the entry.
pub fn result_text(path: &str, when: &str, applied: &[String], left: &[String]) -> String {
    let mut t =
        format!("While PowerPoint had {path} open, your queued changes were applied {when}");
    if applied.is_empty() {
        t = format!(
            "While PowerPoint had {path} open, none of your queued changes could be applied {when}"
        );
    }
    t.push_str(":\n");
    for l in applied {
        t.push_str(&format!("  {}\n", cut(l)));
    }
    if !left.is_empty() {
        t.push_str("Not applied (what the person changed while it was open stands):\n");
        for l in left {
            t.push_str(&format!("  {}\n", cut(l)));
        }
    }
    t.push_str("Read the deck again (deck_read) before you change it further.\n\n");
    cap_bytes(&t, RESULT_BYTES)
}

/// A result for an entry that was not applied at all.
pub fn dropped_text(path: &str, why: &str, lines: &[String]) -> String {
    let mut t = format!("While PowerPoint had {path} open, your queued changes {why}:\n");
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
            "sha": self.sha,
            "dir": self.dir,
            "replaced": kept(&self.replaced),
            "added": self.added,
            "removed": kept(&self.removed),
            "list": self.list.iter().map(|(n, s, c)| json!([n, s, c])).collect::<Vec<_>>(),
            "at": self.at,
        })
        .to_string()
        .into_bytes()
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
        });
        for i in 0..10 {
            q.tell(
                Some(if i % 2 == 0 { "A" } else { "B" }.into()),
                &"y".repeat(9000),
            );
        }
        assert_eq!(q.results.len(), RESULTS_MAX);
        assert!(q.results.iter().all(|r| r.text.len() <= RESULT_BYTES));
        let back = Queue::from_bytes(&q.to_bytes());
        assert_eq!(back, q);
        let mut back = back;
        assert_eq!(back.take(Some("A")).len(), 4);
        assert_eq!(back.take(Some("A")).len(), 0);
        assert_eq!(back.sessions(), vec![Some("B".to_string())]);
        let idx = index_with(&json!({}), "d.pptx", &back);
        assert_eq!(waiting_decks(&idx), vec!["d.pptx".to_string()]);
        assert!(has_results(&idx, "d.pptx", Some("B")) && !has_results(&idx, "d.pptx", Some("A")));
        let empty = index_with(&idx, "d.pptx", &Queue::default());
        assert!(empty.as_object().unwrap().is_empty());
        let mut full = json!({});
        for i in 0..DECKS_MAX {
            full = index_with(&full, &format!("{i}.pptx"), &back);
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
            sha: "a".repeat(64),
            dir: "edits/k/undo-1".into(),
            replaced: vec![k("ppt/slides/slide1.xml", "edits/k/undo-1/0.bin", 10)],
            added: vec!["ppt/slides/slide9.xml".into()],
            removed: vec![k("ppt/notesSlides/n.xml", "edits/k/undo-1/1.bin", 3)],
            list: vec![("a".into(), 3, 7), ("b".into(), 4, u32::MAX)],
            at: 9,
        };
        assert_eq!(Undo::from_bytes(&u.to_bytes()), Some(u.clone()));
        let mut after = u.list.clone();
        after[1].1 = 5;
        assert_eq!(list_diff(&u.list, &after), vec!["b".to_string()]);
        assert!(list_diff(&u.list, &u.list).is_empty());
    }
}
