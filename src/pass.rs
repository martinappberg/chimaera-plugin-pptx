//! The read tools' one pass over a deck: the file read by range from the
//! workspace (`zip::Ranged`, each part held to the directory's CRC-32), a
//! slide at a time (`pptx::read_each`), and from each slide what the call
//! needs: the look's snapshot, the checks, `deck_read`'s blocks, timeline
//! lines, the slides a builds render draws. A call holds the slide in hand
//! and the slide shown before it, never the deck's model, and never the
//! file: a deck of any size is read without a copy, with no job to wait for.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use crate::checks::{Checker, Finding, Measured, Measuring};
use crate::edit_tool::Host;
use crate::pptx::{self, Deck, Parts, Slide};
use crate::read::{Blocks, Plan};
use crate::snapshot::{self, SlideSnap, Snapshot, Taken};
use crate::zip;

/// A deck file's parts by range; a part that does not match its directory
/// entry is noted (`broke`), even where the reader carries on without it.
pub struct FileParts<'a> {
    pub zip: zip::Zip,
    pub src: zip::Ranged<'a>,
    broke: Cell<bool>,
}

impl<'a> FileParts<'a> {
    pub fn new(zip: zip::Zip, src: zip::Ranged<'a>) -> FileParts<'a> {
        FileParts {
            zip,
            src,
            broke: Cell::new(false),
        }
    }

    /// The parts as the directory lists them: name, size, CRC-32.
    pub fn listing(&self) -> Vec<(String, u64, u32)> {
        self.zip
            .entries
            .iter()
            .map(|e| (e.name.clone(), e.size, e.crc))
            .collect()
    }

    /// A part read so far did not match its directory entry.
    pub fn broke(&self) -> bool {
        self.broke.get()
    }

    fn note<T>(&self, r: Result<T, String>) -> Result<T, String> {
        if r.as_ref().is_err_and(|e| e.contains(zip::MISMATCH)) {
            self.broke.set(true);
        }
        r
    }
}

impl Parts for FileParts<'_> {
    fn text(&self, name: &str) -> Result<std::borrow::Cow<'_, str>, String> {
        self.note(self.zip.read_text(&self.src, name))
            .map(std::borrow::Cow::Owned)
    }
    fn stamp(&self, name: &str) -> Option<(u64, u32)> {
        self.zip.entry(name).map(|e| (e.size, e.crc))
    }
}

/// What reading by range says when the file kept changing under it.
pub fn changed(path: &str) -> String {
    format!("{path} changed while it was read; call again")
}

fn stamp_of(h: &dyn Host, path: &str) -> Option<String> {
    h.stat(path)
        .ok()
        .filter(|(_, _, dir)| !dir)
        .map(|(size, mtime, _)| format!("{size}:{mtime}"))
}

/// What `by_range` runs over the deck: its parts and the stamp they were
/// read under.
pub type Over<'f, T> = dyn FnMut(&FileParts, Option<&str>) -> Result<T, String> + 'f;

/// `f` over the deck at `path`, read by range, and the file's stamp: read
/// again when the file changed meanwhile (its stamp moved, or a part was of
/// another version). A file whose parts never match its directory while
/// its stamp stays is damaged: it is read as it is, as it always was.
pub fn by_range<T>(
    h: &dyn Host,
    path: &str,
    f: &mut Over<T>,
) -> Result<(T, Option<String>), String> {
    let mut steady_mismatch = 0;
    for attempt in 0..3 {
        let verify = attempt < 2 || steady_mismatch < 2;
        if attempt == 2 && verify {
            break;
        }
        let before = stamp_of(h, path);
        let len = h.stat(path)?.0;
        let file = path.to_string();
        let src = zip::Ranged::new(len, Box::new(move |at, cap| h.read_at(&file, at, cap)));
        let opened = zip::Zip::open(&src);
        let after_open = stamp_of(h, path);
        let mut z = match opened {
            Ok(z) => z,
            Err(_) if after_open != before => continue,
            Err(e) => return Err(format!("{path}: {e}")),
        };
        z.verify = verify;
        let parts = FileParts {
            zip: z,
            src,
            broke: Cell::new(false),
        };
        let r = f(&parts, before.as_deref());
        let after = stamp_of(h, path);
        if after != before {
            continue;
        }
        if parts.broke.get() || r.as_ref().is_err_and(|e| e.contains(zip::MISMATCH)) {
            steady_mismatch += 1;
            continue;
        }
        return r.map(|t| (t, after));
    }
    Err(changed(path))
}

/// What a call needs of the deck.
#[derive(Default)]
pub struct Want<'a> {
    /// The look's snapshot (`snapshot::needs_snapshot`).
    pub snapshot: bool,
    /// The static checks, and the measured ones on this render.
    pub checks: bool,
    pub measured: Option<&'a Measured>,
    /// Positions whose id and timeline text are kept.
    pub lines: BTreeSet<usize>,
    /// `deck_read`'s blocks: its plan and open group.
    pub answer: Option<(Plan, Option<u32>)>,
    /// Positions kept whole, each with the slide shown before it; the
    /// others as stubs (`Passed::deck`). None: no slide is kept.
    pub keep: Option<BTreeSet<usize>>,
}

/// What the pass took.
#[derive(Default)]
pub struct Passed {
    /// The deck without its slides (size, fonts, slides not read), or with
    /// `Want::keep`'s slides whole and stubs for the rest.
    pub deck: Deck,
    /// Every slide read, by position: its id.
    pub ids: Vec<u32>,
    pub hidden: Vec<bool>,
    pub taken: Option<Taken>,
    pub statics: Vec<Finding>,
    pub measured: Vec<Finding>,
    pub lines: BTreeMap<usize, (u32, Vec<String>)>,
    pub blocks: Option<Blocks>,
    /// The parts the pass read the deck by (`FileParts::listing`), set by
    /// the caller.
    pub dir: Vec<(String, u64, u32)>,
    /// Some slide has clicks.
    pub clicks: bool,
}

impl Passed {
    /// The findings as `checks::sorted` takes them: the static ones, then
    /// those measured on the render.
    pub fn findings(&self) -> Vec<Finding> {
        let mut all = self.statics.clone();
        all.extend(self.measured.iter().cloned());
        all
    }
}

/// A stub of a slide: where it is and what it is called, nothing on it.
fn stub(s: &Slide) -> Slide {
    Slide {
        n: s.n,
        id: s.id,
        part: s.part.clone(),
        layout: s.layout.clone(),
        hidden: s.hidden,
        unread: s.unread.clone(),
        creation_id: s.creation_id.clone(),
        ..Slide::default()
    }
}

/// The ids of the slides a read gives, in order, from the presentation's
/// list alone (no slide is parsed).
pub fn ids(parts: &dyn Parts) -> Result<Vec<u32>, String> {
    Ok(pptx::slide_parts(parts)?
        .into_iter()
        .take(pptx::SLIDES_MAX)
        .map(|(id, _)| id)
        .collect())
}

/// One pass over `parts` for `want`. `read`: how many slides it gives
/// (`ids`), for the measured checks' pages.
pub fn pass(parts: &dyn Parts, want: &Want, read: usize) -> Result<Passed, String> {
    let mut out = Passed::default();
    let mut snaps: Option<Vec<SlideSnap>> = want.snapshot.then(Vec::new);
    let (mut weight, mut shapes) = (snapshot::Weight::default(), 0usize);
    let mut checker = want.checks.then(Checker::default);
    let mut measuring = want.measured.map(|m| Measuring::new(m, read));
    let mut blocks = want
        .answer
        .clone()
        .map(|(p, o)| Blocks::new(p, crate::read::ANSWER_MAX, o));
    let mut whole: Vec<bool> = Vec::new();
    let mut prev: Option<Slide> = None;
    let mut kept: Vec<Slide> = Vec::new();
    let shell = pptx::read_each(parts, &mut |deck, s| {
        out.ids.push(s.id);
        out.hidden.push(s.hidden);
        out.clicks |= s.timeline.clicks() > 0;
        shapes += s.shapes.len();
        if want.snapshot {
            // Counted to the end also once it is too large to keep: the
            // answer says how far over the deck is.
            let ss = SlideSnap::of(&s);
            if !weight.add(&ss) {
                snaps = None;
            } else if let Some(v) = snaps.as_mut() {
                v.push(ss);
            }
        }
        if let Some(c) = checker.as_mut() {
            c.slide(deck, &s, prev.as_ref());
        }
        if let Some(m) = measuring.as_mut() {
            m.slide(deck, &s);
        }
        if let Some(b) = blocks.as_mut() {
            b.slide(&s, prev.as_ref());
        }
        if want.lines.contains(&s.n) {
            out.lines
                .insert(s.n, (s.id, crate::read::timeline_lines(&s)));
        }
        if let Some(keep) = &want.keep {
            if keep.contains(&s.n) {
                // The slide shown before a kept one is kept whole too.
                if let Some(p) = &prev {
                    if whole.get(p.n - 1) == Some(&false) {
                        kept[p.n - 1] = p.clone();
                        whole[p.n - 1] = true;
                    }
                }
                kept.push(s.clone());
                whole.push(true);
            } else {
                kept.push(stub(&s));
                whole.push(false);
            }
        }
        if !s.hidden {
            prev = Some(s);
        }
        Ok(())
    })?;
    drop(prev);
    out.taken = match (want.snapshot, snaps) {
        (false, _) => None,
        (true, Some(slides)) => Some(Taken::Snap(Snapshot {
            stamp: String::new(),
            texts: true,
            notes_full: true,
            slides,
        })),
        (true, None) => Some(Taken::TooLarge {
            shapes,
            bytes: weight.0,
        }),
    };
    if let Some(c) = checker {
        let fonts = c.fonts().clone();
        out.statics = c.finish(&shell, out.ids.len());
        if let Some(m) = measuring {
            out.measured = m.finish(&fonts);
        }
    }
    out.blocks = blocks;
    out.deck = shell;
    out.deck.slides = kept;
    Ok(out)
}

// ---- the read tools, over any host ----

/// "just now", "12 s ago", as the answers say when a look was.
fn ago(h: &dyn Host, ms: u64) -> String {
    let s = h.now_ms().saturating_sub(ms) / 1000;
    match s {
        0..=9 => "just now".into(),
        10..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("{} h ago", s / 3600),
    }
}

/// What a look said: the change block that leads an answer, the note for a
/// deck too large to edit (after the answer's first line), and whether the
/// file was saved again between the pass and its sha256 (the pass is then
/// taken again: nothing was recorded of it).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Look {
    pub block: String,
    pub note: String,
    pub moved: bool,
}

/// This session's look at the deck under `stamp` with what the pass took:
/// the change block, if any (`snapshot::look`). `dir`: the parts the pass
/// read the deck by (name, size, CRC-32); the sha256 is kept only for a
/// package the host lists with exactly those parts.
pub fn look(
    h: &dyn Host,
    path: &str,
    taken: Option<Taken>,
    stamp: Option<&str>,
    dir: &[(String, u64, u32)],
) -> Look {
    let Some(stamp) = stamp else {
        return Look::default();
    };
    // The file's sha256, kept only while the file is still the one read
    // under `stamp` and the one the pass read: deck_edit writes against it.
    // A deck the host won't read as a package (macro-enabled, Strict,
    // encrypted) has none.
    let moved = Cell::new(false);
    let sha = || {
        let v = h.package_read(path, &[], 0, 0).ok()?;
        if stamp_of(h, path).as_deref() != Some(stamp) {
            return None;
        }
        let mut listed: Vec<(&str, u64, u32)> = v
            .parts
            .iter()
            .map(|p| (p.name.as_str(), p.size, p.crc32))
            .collect();
        let mut read: Vec<(&str, u64, u32)> =
            dir.iter().map(|(n, s, c)| (n.as_str(), *s, *c)).collect();
        listed.sort_unstable();
        read.sort_unstable();
        if listed != read {
            moved.set(true);
            return None;
        }
        Some(v.sha256)
    };
    let mut taken = taken;
    let mut take = || match taken.take() {
        Some(Taken::Snap(mut s)) => {
            s.stamp = stamp.to_string();
            Taken::Snap(s)
        }
        Some(t) => t,
        // The look moved after the pass chose not to snapshot: once more.
        None => snapshot_only(h, path, stamp),
    };
    let session = h.session();
    let text = snapshot::look_taken(
        &mut crate::edit_tool::Looks(h),
        session.as_deref(),
        path,
        &crate::plugin::key(path),
        &mut take,
        stamp,
        h.now_ms(),
        &|ms| ago(h, ms),
        &sha,
    );
    if moved.get() {
        snapshot::forget_look(&mut crate::edit_tool::Looks(h), session.as_deref(), path);
        return Look {
            moved: true,
            ..Look::default()
        };
    }
    if text.starts_with(snapshot::TOO_LARGE_LEAD) {
        Look {
            note: text,
            ..Look::default()
        }
    } else {
        Look {
            block: text,
            ..Look::default()
        }
    }
}

/// `text` with `note` after its first line (a note never leads an answer:
/// its first line is what an agent and the logs see first).
pub fn after_first_line(text: &str, note: &str) -> String {
    if note.is_empty() {
        return text.to_string();
    }
    match text.find('\n') {
        Some(i) => format!("{}{note}{}", &text[..=i], &text[i + 1..]),
        None => format!("{text}\n{note}"),
    }
}

fn snapshot_only(h: &dyn Host, path: &str, stamp: &str) -> Taken {
    let want = Want {
        snapshot: true,
        ..Want::default()
    };
    let r = by_range(h, path, &mut |p, _| pass(p, &want, 0));
    match r {
        Ok((p, _)) => match p.taken {
            Some(Taken::Snap(mut s)) => {
                s.stamp = stamp.to_string();
                Taken::Snap(s)
            }
            Some(t) => t,
            // `want.snapshot` is set: the pass always says what it took.
            None => Taken::Snap(Snapshot {
                stamp: stamp.to_string(),
                texts: true,
                notes_full: true,
                slides: Vec::new(),
            }),
        },
        Err(_) => Taken::Snap(Snapshot {
            stamp: stamp.to_string(),
            texts: true,
            notes_full: true,
            slides: Vec::new(),
        }),
    }
}

/// Whether this session's look needs a snapshot of the file under `stamp`.
pub fn needs_look(h: &dyn Host, path: &str, stamp: Option<&str>) -> bool {
    stamp.is_some_and(|s| {
        snapshot::needs_snapshot(&crate::edit_tool::Looks(h), h.session().as_deref(), path, s)
    })
}

/// A deck the science-presentation skill built has its build's hash beside it
/// (`.<name>.pptx.buildhash`, written by that skill's `deckkit.py`): such a deck
/// is its script's output, and the agent should know before it edits the file.
pub fn built_by_a_script(h: &dyn Host, path: &str) -> &'static str {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let sep = if dir.is_empty() { "" } else { "/" };
    if h.stat(&format!("{dir}{sep}.{name}.buildhash")).is_err() {
        return "";
    }
    "This deck was built by a script (the science-presentation skill: a build.py beside it writes it, and its build hash is here). Change it through build.py and build again with that skill's kit. Change this file in place only if the person asks for that, or if the build refuses because the deck was edited by hand; then tell them the script no longer matches the deck.\n\n"
}

/// `deck_read`: the deck from its XML, ids and timelines; Err: the answer
/// is an error.
pub fn deck_read(
    h: &dyn Host,
    path: &str,
    args: &chimaera_plugin_api::serde_json::Value,
) -> Result<String, String> {
    let from = args["overview_from"].as_u64().map(|v| v as usize);
    let open = args["group"].as_u64().and_then(|v| u32::try_from(v).ok());
    let slides = args["slides"].as_str();
    // A file saved again between the pass and its sha256 is read again.
    for attempt in 0..LOOK_TRIES {
        let (got, stamp) = by_range(h, path, &mut |parts, stamp| {
            let ids = ids(parts).map_err(|e| format!("{path}: {e}"))?;
            let plan = Plan::new(&ids, slides, from);
            let want = Want {
                snapshot: needs_look(h, path, stamp),
                answer: plan.as_ref().ok().map(|p| (p.clone(), open)),
                ..Want::default()
            };
            let mut passed = pass(parts, &want, ids.len()).map_err(|e| format!("{path}: {e}"))?;
            passed.dir = parts.listing();
            Ok((passed, plan.err()))
        })?;
        let (mut passed, plan_err) = got;
        let lk = look(h, path, passed.taken.take(), stamp.as_deref(), &passed.dir);
        if lk.moved && attempt + 1 < LOOK_TRIES {
            continue;
        }
        let block = format!("{}{}", lk.block, built_by_a_script(h, path));
        if let Some(e) = plan_err {
            return Err(e);
        }
        let budget = crate::read::ANSWER_MAX.saturating_sub(block.len() + lk.note.len());
        let text = match passed.blocks.take() {
            Some(b) => b.answer(path, &passed.deck, budget),
            None => String::new(),
        };
        let text = after_first_line(&format!("{block}{text}"), &lk.note);
        return Ok(crate::read::bound(&text, crate::read::ANSWER_MAX));
    }
    Err(changed(path))
}

/// Passes a read takes to pair its snapshot with the file's sha256.
pub const LOOK_TRIES: usize = 2;
