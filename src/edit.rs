//! `deck_edit`'s core, pure: a package's XML parts in memory (`Pkg`), small
//! id-addressed operations applied to them as splices (everything outside a
//! touched span stays byte for byte), and what fits no longer when the file
//! changed since the agent last looked. No host calls here: the tool
//! (`edit_tool`) reads the package, calls `apply`, and writes what changed.
//!
//! Operations live beside this file: slides and notes (`edit/slides.rs`),
//! shapes, text and tables (`edit/shapes.rs`), pictures (`picture.rs`), and
//! animation (`timing_write.rs`, called through the wrappers at the end of
//! this file).

pub mod link;
pub mod shapes;
pub mod slides;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

use chimaera_plugin_api::serde_json::Value;
use roxmltree::{Document, Node};

use crate::pptx::{self, Deck, Slide};
use crate::snapshot::{self, ShapeSnap, SlideSnap, Snapshot};
use crate::timing;
use crate::zip;

/// Operations in one call, typed.
pub const OPS_MAX: usize = 64;
/// Operations in one call from files (`ops_file`): a script worked them out,
/// so the agent does not type them. Every count kept per call (a queued
/// entry's operations and lines, the SVGs prepared) follows this one.
pub const OPS_FROM_FILES_MAX: usize = 256;
/// One call's operations as JSON.
pub const OPS_BYTES_MAX: usize = 256 << 10;
/// Text given to one operation (a shape's text, notes, a timeline).
pub const TEXT_MAX: usize = 64 << 10;
/// Loaded XML of one package (the component has 64 MiB).
pub const XML_MAX: u64 = 12 << 20;
/// A text an answer quotes is cut to this many characters.
pub const QUOTE_MAX: usize = 60;

pub const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const NS_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
pub const CT_NAME: &str = "[Content_Types].xml";
pub const PRES: &str = "ppt/presentation.xml";

// ---- the package ----

/// Where a new or replaced part's bytes come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Bytes {
    Mem(Vec<u8>),
    /// A workspace file, streamed by the host.
    File(String),
    /// A file in the plugin's output folder, streamed by the host.
    Output(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Listed {
    pub size: u64,
    pub crc: u32,
}

/// What one write changes, in the host's terms.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Changes {
    pub replaced: Vec<(String, Bytes)>,
    pub added: Vec<(String, Bytes)>,
    pub removed: Vec<String>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.replaced.is_empty() && self.added.is_empty() && self.removed.is_empty()
    }
}

/// Where a package's parts are read from while it is edited: the file on
/// disk, at the version the edit started from.
pub trait Load {
    /// A part's bytes, whole; Err in words (the file changed meanwhile:
    /// `CHANGED`).
    fn load(&self, name: &str) -> Result<Vec<u8>, String>;
}

/// What a part load says when the file is no longer the version the edit
/// started from.
pub const CHANGED: &str = "the file changed while it was read";

/// `CHANGED`, naming the part that did not match the version listed.
pub fn changed_at(part: &str) -> String {
    format!("{CHANGED} ({part})")
}

/// Whether a load's error is `CHANGED` (with or without its part).
pub fn is_changed(e: &str) -> bool {
    e.starts_with(CHANGED)
}

/// The part a `changed_at` error names.
pub fn changed_part(e: &str) -> Option<&str> {
    e.strip_prefix(CHANGED)?
        .trim()
        .strip_prefix('(')?
        .strip_suffix(')')
}

/// Clean parts a package keeps loaded besides those it changed: they are
/// read again when evicted (`Pkg::trim`).
pub const CACHE_MAX: usize = 4 << 20;

/// A package being edited: every part's name as on disk, the XML parts
/// read so far, and what the edit changes so far. A package made with
/// `new` holds every XML part; one made with `lazy` reads a part from its
/// `Load` when an operation or the reader first asks for it, so an edit
/// holds the parts it touches, not the deck.
#[derive(Debug, Clone, Default)]
pub struct Pkg<'h> {
    /// Every part of the package on disk.
    pub listed: BTreeMap<String, Listed>,
    /// Loaded parts as they are now: all of them (`new`), or those this
    /// edit changed (`lazy`).
    parts: BTreeMap<String, Rc<[u8]>>,
    /// Clean parts read from `src` (`lazy`), with when each was last asked
    /// for. Entries are dropped only through `&mut self` (`trim`, a change):
    /// `bytes` hands out slices of them for as long as `self` is borrowed.
    cache: RefCell<Cache>,
    tick: std::cell::Cell<u64>,
    src: Src<'h>,
    /// The first load that failed: the edit's answer says it, not an
    /// operation's "is not in the deck".
    failed: RefCell<Option<String>>,
    /// A changed loaded part as it was on disk.
    before: BTreeMap<String, Rc<[u8]>>,
    /// Parts the package on disk lacks.
    added: BTreeMap<String, Bytes>,
    /// Parts on disk replaced by a streamed file (a picture).
    swapped: BTreeMap<String, Bytes>,
    removed: BTreeSet<String>,
    /// Counts changes: a model built at one count is stale at another.
    pub gen: u64,
    /// Bytes the edit's changes hold in memory: each changed part's old
    /// and new bytes, and each part added in memory (`changed_bytes`).
    held: u64,
}

/// Clean parts read, with when each was last asked for.
type Cache = BTreeMap<String, (Rc<[u8]>, u64)>;

#[derive(Clone, Default)]
struct Src<'h>(Option<Rc<dyn Load + 'h>>);

impl std::fmt::Debug for Src<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Src(lazy)"
        } else {
            "Src(none)"
        })
    }
}

/// Bytes as MiB, one decimal.
pub fn mib(n: u64) -> String {
    format!("{:.1} MiB", n as f64 / f64::from(1u32 << 20))
}

/// The bytes a part's new content holds in memory (a streamed file none).
fn mem_len(b: &Bytes) -> u64 {
    match b {
        Bytes::Mem(v) => v.len() as u64,
        _ => 0,
    }
}

/// A part the edit loads: XML, relationships, the content types.
fn loaded_kind(name: &str) -> bool {
    let n = lower(name);
    n.ends_with(".xml") || n.ends_with(".rels")
}

/// A part name as an answer quotes it: a relationship's `Target` can hold
/// anything (newlines, any length).
pub fn q(name: &str) -> String {
    timing::label(name)
}

fn is_rels(name: &str) -> bool {
    lower(name).ends_with(".rels")
}

fn lower(name: &str) -> String {
    name.to_ascii_lowercase()
}

impl<'h> Pkg<'h> {
    /// A package from its part list and the parts that were loaded.
    pub fn new(listed: BTreeMap<String, Listed>, parts: BTreeMap<String, Vec<u8>>) -> Pkg<'h> {
        Pkg {
            listed,
            parts: parts.into_iter().map(|(n, b)| (n, Rc::from(b))).collect(),
            ..Pkg::default()
        }
    }

    /// A package whose XML parts are read from `src` as they are asked for.
    pub fn lazy(listed: BTreeMap<String, Listed>, src: Rc<dyn Load + 'h>) -> Pkg<'h> {
        Pkg {
            listed,
            src: Src(Some(src)),
            ..Pkg::default()
        }
    }

    /// The first part that could not be read, and why.
    pub fn failed(&self) -> Option<String> {
        self.failed.borrow().clone()
    }

    /// The part exists now.
    pub fn has(&self, name: &str) -> bool {
        (self.listed.contains_key(name) && !self.removed.contains(name))
            || self.added.contains_key(name)
    }

    /// A clean part from the cache, or read now and kept there.
    fn cached(&self, name: &str) -> Option<&[u8]> {
        let src = self.src.0.as_ref()?;
        if !loaded_kind(name) || !self.listed.contains_key(name) || self.removed.contains(name) {
            return None;
        }
        let t = self.tick.get() + 1;
        self.tick.set(t);
        let mut cache = self.cache.borrow_mut();
        if !cache.contains_key(name) {
            match src.load(name) {
                Ok(b) => {
                    cache.insert(name.to_string(), (Rc::from(b), t));
                }
                Err(e) => {
                    self.failed.borrow_mut().get_or_insert(e);
                    return None;
                }
            }
        }
        let e = cache.get_mut(name)?;
        e.1 = t;
        let p: *const [u8] = &*e.0;
        // SAFETY: the bytes live in the `Rc`'s allocation, which does not
        // move when the map does. An entry leaves the cache (and its
        // allocation may be freed) only in methods taking `&mut self`, so
        // no slice handed out here outlives it.
        Some(unsafe { &*p })
    }

    /// A clean part read for the reader alone: from what is loaded, else
    /// from `src` without keeping it (a whole-deck read holds one slide's
    /// XML at a time).
    fn passing(&self, name: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        if let Some(b) = self.bytes_loaded(name) {
            return Some(std::borrow::Cow::Borrowed(b));
        }
        let src = self.src.0.as_ref()?;
        if !loaded_kind(name) || !self.has(name) || self.added.contains_key(name) {
            return None;
        }
        match src.load(name) {
            Ok(b) => Some(std::borrow::Cow::Owned(b)),
            Err(e) => {
                self.failed.borrow_mut().get_or_insert(e);
                None
            }
        }
    }

    /// What is in memory now, without reading.
    fn bytes_loaded(&self, name: &str) -> Option<&[u8]> {
        if self.removed.contains(name) {
            return None;
        }
        match self.added.get(name) {
            Some(Bytes::Mem(b)) => return Some(b),
            Some(_) => return None,
            None => {}
        }
        if let Some(b) = self.parts.get(name) {
            return Some(b);
        }
        let cache = self.cache.borrow();
        let p: *const [u8] = &*cache.get(name)?.0;
        // SAFETY: as in `cached`.
        Some(unsafe { &*p })
    }

    /// A loaded (or added in memory) part's bytes as they are now.
    pub fn bytes(&self, name: &str) -> Option<&[u8]> {
        self.bytes_loaded(name).or_else(|| self.cached(name))
    }

    /// A loaded part as text.
    pub fn text(&self, name: &str) -> Result<&str, String> {
        let b = self
            .bytes(name)
            .ok_or_else(|| format!("{} is not in the deck", q(name)))?;
        std::str::from_utf8(b).map_err(|_| format!("{} is not UTF-8", q(name)))
    }

    /// Clean parts dropped from memory, least recently asked for first,
    /// until at most `max` bytes of them stay. They are read again when
    /// asked for.
    pub fn trim(&mut self, max: usize) {
        let cache = self.cache.get_mut();
        let mut held: usize = cache.values().map(|(b, _)| b.len()).sum();
        while held > max {
            let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(n, _)| n.clone())
            else {
                break;
            };
            if let Some((b, _)) = cache.remove(&oldest) {
                held -= b.len();
            }
        }
    }

    /// Replace a part's content (a loaded part, or one added in this edit).
    pub fn set(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), String> {
        self.gen += 1;
        if let Some(a) = self.added.get_mut(name) {
            self.held = self.held.saturating_sub(mem_len(a)) + bytes.len() as u64;
            *a = Bytes::Mem(bytes);
            return Ok(());
        }
        if !self.has(name) {
            return Err(format!("{} is not in the deck", q(name)));
        }
        let old = match self.parts.remove(name) {
            Some(old) => Some(old),
            None => {
                let _ = self.cached(name);
                self.cache.get_mut().remove(name).map(|(b, _)| b)
            }
        };
        let Some(old) = old else {
            return Err(format!("{} was not loaded", q(name)));
        };
        // Changed before: its earlier new bytes give way to these; first
        // changed now: its old bytes are held too, for the undo.
        if self.before.contains_key(name) {
            self.held = self.held.saturating_sub(old.len() as u64);
        } else {
            self.held += old.len() as u64;
        }
        self.held += bytes.len() as u64;
        self.parts.insert(name.to_string(), Rc::from(bytes));
        self.before.entry(name.to_string()).or_insert(old);
        self.trim(CACHE_MAX);
        Ok(())
    }

    /// Replace a part on disk by a streamed file (a picture's bytes).
    pub fn swap(&mut self, name: &str, with: Bytes) -> Result<(), String> {
        self.gen += 1;
        if let Some(a) = self.added.get_mut(name) {
            self.held = self.held.saturating_sub(mem_len(a)) + mem_len(&with);
            *a = with;
            return Ok(());
        }
        if !self.has(name) {
            return Err(format!("{} is not in the deck", q(name)));
        }
        self.held += mem_len(&with);
        if let Some(was) = self.swapped.insert(name.to_string(), with) {
            self.held = self.held.saturating_sub(mem_len(&was));
        }
        Ok(())
    }

    /// What the edit's changes hold in memory so far, in bytes: every
    /// changed part's bytes as on disk and as they are now, and the parts
    /// added in memory. It is what a call's memory grows with (`apply`
    /// holds it to a budget).
    pub fn changed_bytes(&self) -> u64 {
        self.held
    }

    /// Add a part the package lacks. A name that was on disk (even removed
    /// in this edit) is refused: the host takes a name once per write.
    pub fn add(&mut self, name: &str, bytes: Bytes) -> Result<(), String> {
        let taken = |n: &String| lower(n) == lower(name);
        if self.listed.keys().any(taken) || self.added.keys().any(taken) {
            return Err(format!("{} is already in the deck", q(name)));
        }
        // A relationships part needs a content type: the `rels` default
        // most packages have, else an override of its own.
        if is_rels(name) && name != CT_NAME && self.has(CT_NAME) {
            ensure_rels_type(self, name)?;
        }
        self.gen += 1;
        self.held += mem_len(&bytes);
        self.added.insert(name.to_string(), bytes);
        Ok(())
    }

    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        if !self.has(name) {
            return Err(format!("{} is not in the deck", q(name)));
        }
        // A removed part must not keep an override.
        if is_rels(name) && self.has(CT_NAME) {
            drop_override(self, name)?;
        }
        self.gen += 1;
        match self.added.remove(name) {
            Some(b) => self.held = self.held.saturating_sub(mem_len(&b)),
            None => {
                self.removed.insert(name.to_string());
                if let Some(b) = self.swapped.remove(name) {
                    self.held = self.held.saturating_sub(mem_len(&b));
                }
            }
        }
        Ok(())
    }

    /// The first `<prefix><N><ext>` no part has or had (`ppt/slides/slide`,
    /// `.xml` → `ppt/slides/slide7.xml`), names compared without case.
    pub fn free_name(&self, prefix: &str, ext: &str) -> String {
        let used: BTreeSet<String> = self
            .listed
            .keys()
            .chain(self.added.keys())
            .map(|n| lower(n))
            .collect();
        (1u32..)
            .map(|n| format!("{prefix}{n}{ext}"))
            .find(|n| !used.contains(&lower(n)))
            .unwrap_or_default()
    }

    /// Bytes this edit holds in memory for added parts it does not load
    /// (copied workbooks): the host takes a bounded amount per write.
    pub fn added_binary(&self) -> u64 {
        self.added
            .iter()
            .filter(|(n, _)| !loaded_kind(n))
            .map(|(_, b)| match b {
                Bytes::Mem(v) => v.len() as u64,
                _ => 0,
            })
            .sum()
    }

    /// Every part name there is now.
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.listed
            .keys()
            .filter(|n| !self.removed.contains(*n))
            .chain(self.added.keys())
    }

    /// A changed part as it was on disk (None: unchanged or new).
    pub fn before(&self, name: &str) -> Option<&[u8]> {
        self.before.get(name).map(|b| &**b)
    }

    /// How many parts this edit streams from files (added, or replacing
    /// one on disk).
    pub fn streamed(&self) -> usize {
        let file = |b: &Bytes| !matches!(b, Bytes::Mem(_));
        self.added.values().filter(|b| file(b)).count()
            + self.swapped.values().filter(|b| file(b)).count()
    }

    /// The parts this edit added that it does not load (media, copied
    /// workbooks), with where their bytes come from.
    pub fn added_media(&self) -> Vec<(String, Bytes)> {
        self.added
            .iter()
            .filter(|(n, _)| !loaded_kind(n))
            .map(|(n, b)| (n.clone(), b.clone()))
            .collect()
    }

    /// What the edit changes. A part set back to its bytes is no change.
    pub fn changes(&self) -> Changes {
        let mut c = Changes::default();
        for (name, old) in &self.before {
            if self.removed.contains(name) {
                continue;
            }
            match self.parts.get(name) {
                Some(new) if new != old => {
                    c.replaced.push((name.clone(), Bytes::Mem(new.to_vec())));
                }
                _ => {}
            }
        }
        for (name, with) in &self.swapped {
            c.replaced.push((name.clone(), with.clone()));
        }
        c.added = self
            .added
            .iter()
            .map(|(n, b)| (n.clone(), b.clone()))
            .collect();
        c.removed = self.removed.iter().cloned().collect();
        c
    }

    /// What the edit changes, moved out of the package: each changed part's
    /// new bytes leave it as they go into the answer (`changes` copies
    /// them, and for that moment holds them twice). What it changed from
    /// stays (`before`, for the undo); nothing else may be asked of the
    /// package's changed parts afterwards.
    pub fn take_changes(&mut self) -> Changes {
        let mut c = Changes::default();
        let names: Vec<String> = self
            .before
            .keys()
            .filter(|n| !self.removed.contains(*n))
            .cloned()
            .collect();
        for name in names {
            let same = match (self.parts.get(&name), self.before.get(&name)) {
                (Some(new), Some(old)) => new == old,
                _ => true,
            };
            if same {
                continue;
            }
            // One part at a time: its Rc goes as its Vec is made.
            if let Some(new) = self.parts.remove(&name) {
                let v = new.to_vec();
                drop(new);
                c.replaced.push((name, Bytes::Mem(v)));
            }
        }
        for (name, with) in std::mem::take(&mut self.swapped) {
            c.replaced.push((name, with));
        }
        c.added = std::mem::take(&mut self.added).into_iter().collect();
        c.removed = self.removed.iter().cloned().collect();
        self.held = 0;
        c
    }

    /// The deck as the reader sees it now (loaded parts only: the reader
    /// needs no media). A lazy package reads each clean part it lacks and
    /// lets it go (`Passing`).
    pub fn deck(&self) -> Result<Deck, String> {
        let mut deck = pptx::read_parts(&Passing(self));
        if let Some(e) = self.failed() {
            deck = Err(e);
        }
        let mut deck = deck?;
        // A picture's image is not loaded: its stamp is the part list's, as
        // the file on disk has it (none for one this edit replaced or added).
        for sh in deck.slides.iter_mut().flat_map(|s| s.shapes.iter_mut()) {
            if let Some(name) = &sh.guard.image {
                sh.guard.image_stamp = self.stamp_of(name);
            }
        }
        Ok(deck)
    }

    /// The deck a slide at a time, as `deck` gives each (`pptx::read_each`),
    /// its pictures stamped; a lazy package holds one clean slide at a time.
    pub fn each_slide(
        &self,
        each: &mut dyn FnMut(&Deck, Slide) -> Result<(), String>,
    ) -> Result<Deck, String> {
        let shell = pptx::read_each(&Passing(self), &mut |d, mut s| {
            for sh in s.shapes.iter_mut() {
                if let Some(name) = &sh.guard.image {
                    sh.guard.image_stamp = self.stamp_of(name);
                }
            }
            each(d, s)
        });
        match self.failed() {
            Some(e) => Err(e),
            None => shell,
        }
    }

    /// One slide as `deck` gives it, read with its layout, master and
    /// theme from the parts as they are now, without the other slides
    /// (`pptx::read_slide`). None: no such slide.
    pub fn slide(&self, id: u32) -> Result<Option<Slide>, String> {
        let mut slide = pptx::read_slide(self, id)?;
        for sh in slide.iter_mut().flat_map(|s| s.shapes.iter_mut()) {
            if let Some(name) = &sh.guard.image {
                sh.guard.image_stamp = self.stamp_of(name);
            }
        }
        Ok(slide)
    }

    /// A part's size and CRC-32 on disk, while this edit has not replaced,
    /// removed or added it (names compared without case, as OPC does).
    pub fn stamp_of(&self, name: &str) -> Option<(u64, u32)> {
        let on_disk = self.listed.get_key_value(name).or_else(|| {
            let want = lower(name);
            self.listed.iter().find(|(n, _)| lower(n) == want)
        })?;
        let n = on_disk.0;
        let touched = self.removed.contains(n)
            || self.swapped.contains_key(n)
            || self.added.contains_key(n)
            || self.before.contains_key(n);
        (!touched).then_some((on_disk.1.size, on_disk.1.crc))
    }
}

/// The package's loaded parts as the reader takes them (`pptx::Parts`):
/// a name looked up exactly, then without case; over `zip::PART_MAX`
/// refused; media not there (`Pkg::slide` stamps them).
impl pptx::Parts for Pkg<'_> {
    fn text(&self, name: &str) -> Result<std::borrow::Cow<'_, str>, String> {
        let b = self
            .loaded(name)
            .ok_or_else(|| format!("the package has no {name}"))?;
        if b.len() as u64 > zip::PART_MAX {
            return Err(format!("{name} is over {} MiB", zip::PART_MAX >> 20));
        }
        std::str::from_utf8(b)
            .map(std::borrow::Cow::Borrowed)
            .map_err(|_| format!("{name} is not UTF-8 text"))
    }

    fn stamp(&self, name: &str) -> Option<(u64, u32)> {
        self.part_stamp(name)
    }

    fn size(&self, name: &str) -> Option<u64> {
        let n = self.loaded_name(name)?;
        match self.bytes_loaded(&n) {
            Some(b) => Some(b.len() as u64),
            None => self.listed.get(&n).map(|l| l.size),
        }
    }
}

/// A package's parts for a whole-deck read: as `Pkg`'s, but a clean part
/// not in memory is read and let go, never kept.
pub struct Passing<'p, 'h>(pub &'p Pkg<'h>);

impl pptx::Parts for Passing<'_, '_> {
    fn text(&self, name: &str) -> Result<std::borrow::Cow<'_, str>, String> {
        let p = self.0;
        let n = p
            .loaded_name(name)
            .ok_or_else(|| format!("the package has no {name}"))?;
        if p.listed.get(&n).is_some_and(|l| l.size > zip::PART_MAX) && p.bytes_loaded(&n).is_none()
        {
            return Err(format!("{name} is over {} MiB", zip::PART_MAX >> 20));
        }
        let b = p
            .passing(&n)
            .ok_or_else(|| format!("the package has no {name}"))?;
        if b.len() as u64 > zip::PART_MAX {
            return Err(format!("{name} is over {} MiB", zip::PART_MAX >> 20));
        }
        match b {
            std::borrow::Cow::Borrowed(b) => std::str::from_utf8(b)
                .map(std::borrow::Cow::Borrowed)
                .map_err(|_| format!("{name} is not UTF-8 text")),
            std::borrow::Cow::Owned(v) => String::from_utf8(v)
                .map(std::borrow::Cow::Owned)
                .map_err(|_| format!("{name} is not UTF-8 text")),
        }
    }

    fn stamp(&self, name: &str) -> Option<(u64, u32)> {
        self.0.part_stamp(name)
    }

    fn size(&self, name: &str) -> Option<u64> {
        pptx::Parts::size(self.0, name)
    }
}

impl Pkg<'_> {
    /// The name a loaded-kind part has in the package now, looked up as
    /// the reader looks it up: exactly, else without case.
    fn loaded_name(&self, name: &str) -> Option<String> {
        let exists = |n: &str| loaded_kind(n) && self.has(n) && self.present(n);
        if exists(name) {
            return Some(name.to_string());
        }
        let want = lower(name);
        self.names()
            .find(|n| lower(n) == want && exists(n))
            .cloned()
    }

    /// The part has bytes the reader can get: in memory, or on disk to
    /// read (an added part streamed from a file has none).
    fn present(&self, name: &str) -> bool {
        match self.added.get(name) {
            Some(Bytes::Mem(_)) => true,
            Some(_) => false,
            None => {
                self.parts.contains_key(name)
                    || self.cache.borrow().contains_key(name)
                    || (self.src.0.is_some() && self.listed.contains_key(name))
            }
        }
    }

    /// A loaded part's bytes as the reader finds them: by its exact name,
    /// else by its name without case.
    fn loaded(&self, name: &str) -> Option<&[u8]> {
        let n = self.loaded_name(name)?;
        self.bytes(&n)
    }

    /// A loaded-kind part's size and CRC-32 now: the part list's while
    /// the edit has not changed it (what its bytes would give), else its
    /// bytes'.
    fn part_stamp(&self, name: &str) -> Option<(u64, u32)> {
        let n = self.loaded_name(name)?;
        let untouched = !self.before.contains_key(&n) && !self.added.contains_key(&n);
        match (untouched, self.listed.get(&n)) {
            (true, Some(l)) if self.src.0.is_some() => Some((l.size, l.crc)),
            _ => self.bytes(&n).map(|b| (b.len() as u64, zip::crc32(b))),
        }
    }
}

/// Workspace files an operation reads (a picture's header), and pictures
/// the tool prepared before the edit ran.
pub trait Files {
    /// Size and mtime (ms).
    fn stat(&self, path: &str) -> Result<(u64, u64), String>;
    /// At most `cap` bytes from `offset`.
    fn read(&self, path: &str, offset: u64, cap: u32) -> Result<Vec<u8>, String>;
    /// The PNG to store beside an SVG (found beside it, or made by the
    /// tool before the edit): where it is and its first bytes.
    fn fallback(&self, svg: &str) -> Option<(Bytes, Vec<u8>)>;
    /// A part of the package being edited that is not loaded (a chart's
    /// workbook), whole; at most `cap` bytes, else an error.
    fn part(&self, name: &str, _cap: u64) -> Result<Vec<u8>, String> {
        Err(format!("{}: this part can't be read here", q(name)))
    }
    /// One icon of an installed icon pack (`icons::icon_file`), or why
    /// there is none, in a sentence for the agent.
    fn icon(
        &self,
        _set: &str,
        _id: &str,
        _style: Option<&str>,
    ) -> Result<crate::icons::IconFile, String> {
        Err("icon packs can't be read here".into())
    }
}

/// No files: for operations that read none.
pub struct NoFiles;

impl Files for NoFiles {
    fn stat(&self, path: &str) -> Result<(u64, u64), String> {
        Err(format!("{path}: no file access here"))
    }
    fn read(&self, path: &str, _: u64, _: u32) -> Result<Vec<u8>, String> {
        Err(format!("{path}: no file access here"))
    }
    fn fallback(&self, _: &str) -> Option<(Bytes, Vec<u8>)> {
        None
    }
}

// ---- XML as text: escapes and splices ----

/// Text content escaped; characters XML 1.0 forbids are dropped.
pub fn esc(text: &str) -> String {
    let mut s = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '\t' | '\n' | '\r' => s.push(c),
            c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => s.push(c),
        }
    }
    s
}

/// An attribute value escaped; characters XML 1.0 forbids are dropped.
pub fn esc_attr(v: &str) -> String {
    let clean: String = v
        .chars()
        .filter(|c| {
            matches!(c, '\t' | '\n' | '\r')
                || ((*c as u32) >= 0x20 && *c != '\u{fffe}' && *c != '\u{ffff}')
        })
        .collect();
    pptx::escape_attr(&clean)
}

/// A span of a part replaced by new text (an empty span inserts).
#[derive(Debug, Clone, PartialEq)]
pub struct Splice {
    pub at: Range<usize>,
    pub with: String,
}

impl Splice {
    pub fn new(at: Range<usize>, with: impl Into<String>) -> Splice {
        Splice {
            at,
            with: with.into(),
        }
    }
    pub fn insert(at: usize, with: impl Into<String>) -> Splice {
        Splice::new(at..at, with)
    }
}

/// `xml` with the splices applied. They may come in any order; two that
/// overlap, or one off a character boundary, are refused. Inserts at one
/// offset keep the order they were given in.
pub fn splice(xml: &str, mut splices: Vec<Splice>) -> Result<String, String> {
    splices.sort_by_key(|s| s.at.start);
    let mut out =
        String::with_capacity(xml.len() + splices.iter().map(|s| s.with.len()).sum::<usize>());
    let mut at = 0;
    for s in &splices {
        if s.at.start < at
            || s.at.end < s.at.start
            || s.at.end > xml.len()
            || !xml.is_char_boundary(s.at.start)
            || !xml.is_char_boundary(s.at.end)
        {
            return Err("edits overlap in the slide's XML".into());
        }
        out.push_str(&xml[at..s.at.start]);
        out.push_str(&s.with);
        at = s.at.end;
    }
    out.push_str(&xml[at..]);
    Ok(out)
}

/// A part parsed; a part that isn't well-formed XML is an error to report.
pub fn parse<'a>(name: &str, xml: &'a str) -> Result<Document<'a>, String> {
    Document::parse(xml).map_err(|e| format!("{}: {e}", q(name)))
}

/// The prefix an element's namespace has where `n` stands (`p`, `a`, …),
/// with its colon; empty for the default namespace.
pub fn prefix(n: Node, ns: &str) -> String {
    match n.lookup_prefix(ns) {
        Some(p) if !p.is_empty() => format!("{p}:"),
        _ => String::new(),
    }
}

/// The start tag's span (`<p:sp …>` or `<p:sp …/>`) of an element.
pub fn start_tag(xml: &str, n: Node) -> Range<usize> {
    let r = n.range();
    let mut quote = None;
    for (i, b) in xml.as_bytes()[r.start..r.end].iter().enumerate() {
        match (quote, *b) {
            (None, b'"') | (None, b'\'') => quote = Some(*b),
            (Some(q), b) if b == q => quote = None,
            (None, b'>') => return r.start..r.start + i + 1,
            _ => {}
        }
    }
    r
}

/// Where an element's content ends (the offset of its `</tag>`); None for
/// a self-closing element.
pub fn content_end(xml: &str, n: Node) -> Option<usize> {
    let r = n.range();
    let open = start_tag(xml, n);
    if xml[open.clone()].ends_with("/>") {
        return None;
    }
    xml[..r.end].rfind("</").filter(|at| *at >= open.end)
}

/// An attribute's value span (between the quotes) in an element's start
/// tag, by the name as written (`id`, `r:id`).
pub fn attr_span(xml: &str, n: Node, written: &str) -> Option<Range<usize>> {
    let tag = start_tag(xml, n);
    let b = xml.as_bytes();
    let mut i = tag.start;
    // Skip the element's name.
    while i < tag.end && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
        i += 1;
    }
    while i < tag.end {
        while i < tag.end && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_at = i;
        while i < tag.end
            && b[i] != b'='
            && !b[i].is_ascii_whitespace()
            && b[i] != b'>'
            && b[i] != b'/'
        {
            i += 1;
        }
        let name = &xml[name_at..i];
        while i < tag.end && (b[i].is_ascii_whitespace() || b[i] == b'=') {
            i += 1;
        }
        if i >= tag.end || (b[i] != b'"' && b[i] != b'\'') {
            return None;
        }
        let q = b[i];
        let from = i + 1;
        i = from;
        while i < tag.end && b[i] != q {
            i += 1;
        }
        if name == written {
            return Some(from..i);
        }
        i += 1;
    }
    None
}

/// Set an attribute on an element's start tag: its value replaced when it
/// is there, else ` name="value"` added at the tag's end.
pub fn set_attr(xml: &str, n: Node, written: &str, value: &str) -> Splice {
    match attr_span(xml, n, written) {
        Some(span) => Splice::new(span, esc_attr(value)),
        None => {
            let tag = start_tag(xml, n);
            let at = if xml[tag.clone()].ends_with("/>") {
                tag.end - 2
            } else {
                tag.end - 1
            };
            Splice::insert(at, format!(" {written}=\"{}\"", esc_attr(value)))
        }
    }
}

/// Remove an attribute (with the space before it), if it is there.
pub fn drop_attr(xml: &str, n: Node, written: &str) -> Option<Splice> {
    let span = attr_span(xml, n, written)?;
    let from = xml[..span.start].rfind(written)?;
    let from = xml[..from]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_whitespace())
        .last()
        .map_or(from, |(i, _)| i);
    Some(Splice::new(from..span.end + 1, ""))
}

// ---- relationships and content types ----

#[derive(Debug, Clone, PartialEq)]
pub struct Rel {
    pub id: String,
    /// The full `Type` URI.
    pub kind: String,
    /// `Target` as written.
    pub target: String,
    pub external: bool,
}

impl Rel {
    /// The type's last segment: `slideLayout`, `image`, `notesSlide`, …
    pub fn short(&self) -> &str {
        self.kind.rsplit('/').next().unwrap_or(&self.kind)
    }
}

pub const REL_BASE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

/// A part's relationships (none when it has no relationships part).
pub fn rels(pkg: &Pkg, part: &str) -> Result<Vec<Rel>, String> {
    let name = pptx::rels_name(part);
    if !pkg.has(&name) {
        return Ok(Vec::new());
    }
    let text = pkg.text(&name)?;
    let doc = parse(&name, text)?;
    Ok(doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name((NS_REL, "Relationship")))
        .filter_map(|r| {
            Some(Rel {
                id: r.attribute("Id")?.to_string(),
                kind: r.attribute("Type")?.to_string(),
                target: r.attribute("Target")?.to_string(),
                external: r.attribute("TargetMode") == Some("External"),
            })
        })
        .collect())
}

/// The part a relationship of `part` points to (internal ones).
pub fn rel_target(part: &str, rel: &Rel) -> String {
    pptx::resolve(part, &rel.target)
}

/// `to` as a relationship target written in `from`'s relationships
/// (`ppt/slides/slide1.xml` → `ppt/media/image1.png` is `../media/image1.png`).
pub fn relative(from: &str, to: &str) -> String {
    let a: Vec<&str> = from.split('/').collect();
    let b: Vec<&str> = to.split('/').collect();
    let dir = &a[..a.len().saturating_sub(1)];
    let same = dir.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
    let mut out: Vec<&str> = vec![".."; dir.len() - same];
    out.extend(&b[same..]);
    out.join("/")
}

/// Add a relationship from `part` to the package part `to`; the id it got.
/// The relationships part is made when `part` has none.
pub fn add_rel(pkg: &mut Pkg, part: &str, kind: &str, to: &str) -> Result<String, String> {
    add_rel_as(pkg, part, kind, &relative(part, to), false)
}

/// Add a relationship with the target as given (`external`: a link).
pub fn add_rel_as(
    pkg: &mut Pkg,
    part: &str,
    kind: &str,
    target: &str,
    external: bool,
) -> Result<String, String> {
    let name = pptx::rels_name(part);
    let have = rels(pkg, part)?;
    // Nor an id the part already refers to with no relationship behind it:
    // a dangling picture or link would take the new target as its own.
    let used = match pkg.text(part) {
        Ok(xml) if pkg.has(part) => rel_refs(part, xml).unwrap_or_default(),
        _ => BTreeSet::new(),
    };
    let id = (1u32..)
        .map(|n| format!("rId{n}"))
        .find(|id| {
            have.iter().all(|r| !r.id.eq_ignore_ascii_case(id))
                && used.iter().all(|u| !u.eq_ignore_ascii_case(id))
        })
        .unwrap_or_default();
    let mode = if external {
        " TargetMode=\"External\""
    } else {
        ""
    };
    let rel = format!(
        "<Relationship Id=\"{id}\" Type=\"{}\" Target=\"{}\"{mode}/>",
        esc_attr(kind),
        esc_attr(target)
    );
    if !pkg.has(&name) {
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"{NS_REL}\">{rel}</Relationships>"
        );
        pkg.add(&name, Bytes::Mem(xml.into_bytes()))?;
        return Ok(id);
    }
    let text = pkg.text(&name)?.to_string();
    let new = {
        let doc = parse(&name, &text)?;
        let root = doc.root_element();
        match content_end(&text, root) {
            Some(at) => splice(&text, vec![Splice::insert(at, rel)])?,
            None => {
                let tag = start_tag(&text, root);
                let open = format!("{}>{rel}</Relationships>", &text[tag.start..tag.end - 2]);
                splice(&text, vec![Splice::new(tag, open)])?
            }
        }
    };
    pkg.set(&name, new.into_bytes())?;
    Ok(id)
}

/// Remove a relationship of `part` by id (nothing when it has none such).
pub fn drop_rel(pkg: &mut Pkg, part: &str, id: &str) -> Result<(), String> {
    let name = pptx::rels_name(part);
    if !pkg.has(&name) {
        return Ok(());
    }
    let text = pkg.text(&name)?.to_string();
    let cut = {
        let doc = parse(&name, &text)?;
        doc.root_element()
            .children()
            .find(|n| n.has_tag_name((NS_REL, "Relationship")) && n.attribute("Id") == Some(id))
            .map(|n| n.range())
    };
    if let Some(r) = cut {
        pkg.set(&name, splice(&text, vec![Splice::new(r, "")])?.into_bytes())?;
    }
    Ok(())
}

/// The hyperlink relationship type.
pub const HYPERLINK: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

/// The external hyperlink relationship of `part` to `target` (checked by
/// `link::want`): one it has with that target, else a new one; its id.
pub fn hyperlink_rel(pkg: &mut Pkg, part: &str, target: &str) -> Result<String, String> {
    if let Some(r) = rels(pkg, part)?
        .into_iter()
        .find(|r| r.external && r.kind == HYPERLINK && r.target == target)
    {
        return Ok(r.id);
    }
    add_rel_as(pkg, part, HYPERLINK, target, true)
}

/// The relationship ids a part's XML refers to: every attribute in the
/// relationships namespace (`r:id`, `r:embed`, `r:link`, …).
pub fn rel_refs(name: &str, xml: &str) -> Result<BTreeSet<String>, String> {
    let doc = parse(name, xml)?;
    Ok(doc
        .descendants()
        .filter(|n| n.is_element())
        .flat_map(|n| n.attributes())
        .filter(|a| a.namespace() == Some(NS_R))
        .map(|a| a.value().to_string())
        .collect())
}

/// Drop the external hyperlink relationships of `part` whose ids are in
/// `were` and that nothing in it refers to now: a link taken off or
/// replaced leaves no relationship behind. Others stay as they are.
pub fn drop_unused_links(pkg: &mut Pkg, part: &str, were: &BTreeSet<String>) -> Result<(), String> {
    let now = rel_refs(part, pkg.text(part)?)?;
    let gone: Vec<String> = rels(pkg, part)?
        .into_iter()
        .filter(|r| r.external && r.kind == HYPERLINK)
        .filter(|r| were.contains(&r.id) && !now.contains(&r.id))
        .map(|r| r.id)
        .collect();
    for id in gone {
        drop_rel(pkg, part, &id)?;
    }
    Ok(())
}

/// A link element (`hlinkClick`) to relationship `rid`, written with the
/// prefixes in scope at `at` (the element it goes into, or a sibling of
/// it): DrawingML's and the relationships' are declared on the element
/// itself when `at` has none for them.
pub fn hlink_el(at: Node, rid: &str) -> String {
    let (a, decl_a) = match at.lookup_prefix(NS_A) {
        Some("") => (String::new(), String::new()),
        Some(p) => (format!("{p}:"), String::new()),
        None => ("a:".to_string(), format!(" xmlns:a=\"{NS_A}\"")),
    };
    let (r, decl_r) = match at.lookup_prefix(NS_R) {
        Some(p) if !p.is_empty() => (p.to_string(), String::new()),
        _ => ("r".to_string(), format!(" xmlns:r=\"{NS_R}\"")),
    };
    format!(
        "<{a}hlinkClick{decl_a}{decl_r} {r}:id=\"{}\"/>",
        esc_attr(rid)
    )
}

/// Link elements an answer names at most.
const LINKS_SAID_MAX: usize = 4;

/// A link element as written (`hlinkClick`, `hlinkHover`,
/// `hlinkMouseOver` of part `part`) in `deck_read`'s words, resolved
/// through the part's relationships; None for one that does nothing (no
/// relationship and no action, or `ppaction://noaction`).
pub fn link_said(pkg: &Pkg, part: &str, el: Node) -> Option<String> {
    let hover = matches!(el.tag_name().name(), "hlinkHover" | "hlinkMouseOver");
    let rid = el.attribute((NS_R, "id")).filter(|r| !r.is_empty());
    let action = el
        .attribute("action")
        .map(str::trim)
        .filter(|a| !a.is_empty());
    if rid.is_none() && action.is_none_or(|a| a.eq_ignore_ascii_case("ppaction://noaction")) {
        return None;
    }
    let all = rels(pkg, part).unwrap_or_default();
    let rel = rid.map(|r| all.iter().find(|x| x.id == r));
    let cut = |t: &str| t.chars().take(pptx::LINK_TARGET_MAX).collect::<String>();
    let l = pptx::Link {
        hover,
        action: action.map(cut),
        rel: rel
            .flatten()
            .map(|x| (x.short().to_string(), cut(&x.target), x.external)),
        missing: rel.is_some_and(|r| r.is_none()),
        ..pptx::Link::default()
    };
    Some(crate::read::link_words(&l))
}

/// What an answer says of links taken off or replaced: each once, at most
/// `LINKS_SAID_MAX`, then how many more.
pub fn links_said(words: &[String]) -> String {
    let mut seen: Vec<&String> = Vec::new();
    for w in words {
        if !seen.contains(&w) {
            seen.push(w);
        }
    }
    let mut out: Vec<String> = seen
        .iter()
        .take(LINKS_SAID_MAX)
        .map(|w| w.to_string())
        .collect();
    if seen.len() > LINKS_SAID_MAX {
        out.push(format!("and {} more", seen.len() - LINKS_SAID_MAX));
    }
    out.join(", ")
}

fn content_types_edit(
    pkg: &mut Pkg,
    f: impl FnOnce(&str, Node) -> Option<Splice>,
) -> Result<(), String> {
    let text = pkg.text(CT_NAME)?.to_string();
    let s = {
        let doc = parse(CT_NAME, &text)?;
        f(&text, doc.root_element())
    };
    if let Some(s) = s {
        pkg.set(CT_NAME, splice(&text, vec![s])?.into_bytes())?;
    }
    Ok(())
}

/// A splice that puts `child` into `root`, first or last; a self-closing
/// root (`<Types …/>`) is opened up around it.
fn into_root(text: &str, root: Node, first: bool, child: String) -> Splice {
    let tag = start_tag(text, root);
    let written = text.get(tag.clone()).unwrap_or("");
    if let Some(head) = written.strip_suffix("/>") {
        let head = head.trim_end();
        let qname: String = head
            .get(1..)
            .unwrap_or("")
            .chars()
            .take_while(|c| !c.is_whitespace())
            .collect();
        return Splice::new(tag, format!("{head}>{child}</{qname}>"));
    }
    match content_end(text, root) {
        Some(at) if !first => Splice::insert(at, child),
        _ => Splice::insert(tag.end, child),
    }
}

pub const CT_RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";

/// A new relationships part's content type: nothing when the package has
/// a `rels` default, else an override for it.
pub fn ensure_rels_type(pkg: &mut Pkg, part: &str) -> Result<(), String> {
    let text = pkg.text(CT_NAME)?;
    let doc = parse(CT_NAME, text)?;
    let has_default = doc.root_element().children().any(|n| {
        n.has_tag_name((NS_CT, "Default"))
            && n.attribute("Extension")
                .is_some_and(|e| e.eq_ignore_ascii_case("rels"))
    });
    if has_default {
        return Ok(());
    }
    ensure_override(pkg, part, CT_RELS)
}

/// `<Default Extension=ext ContentType=…/>`, unless the extension has one.
pub fn ensure_default(pkg: &mut Pkg, ext: &str, content_type: &str) -> Result<(), String> {
    content_types_edit(pkg, |text, root| {
        let has = root.children().any(|n| {
            n.has_tag_name((NS_CT, "Default"))
                && n.attribute("Extension")
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        });
        if has {
            return None;
        }
        // Defaults come before overrides: right after the root's start tag.
        Some(into_root(
            text,
            root,
            true,
            format!(
                "<Default Extension=\"{}\" ContentType=\"{}\"/>",
                esc_attr(ext),
                esc_attr(content_type)
            ),
        ))
    })
}

/// `<Override PartName="/part" ContentType=…/>`, unless the part has one.
pub fn ensure_override(pkg: &mut Pkg, part: &str, content_type: &str) -> Result<(), String> {
    let want = format!("/{part}");
    content_types_edit(pkg, |text, root| {
        let has = root.children().any(|n| {
            n.has_tag_name((NS_CT, "Override"))
                && n.attribute("PartName")
                    .is_some_and(|p| p.eq_ignore_ascii_case(&want))
        });
        if has {
            return None;
        }
        Some(into_root(
            text,
            root,
            false,
            format!(
                "<Override PartName=\"{}\" ContentType=\"{}\"/>",
                esc_attr(&want),
                esc_attr(content_type)
            ),
        ))
    })
}

/// Remove a part's override (a removed part must not keep one).
pub fn drop_override(pkg: &mut Pkg, part: &str) -> Result<(), String> {
    let want = format!("/{part}");
    content_types_edit(pkg, |_, root| {
        root.children()
            .find(|n| {
                n.has_tag_name((NS_CT, "Override"))
                    && n.attribute("PartName")
                        .is_some_and(|p| p.eq_ignore_ascii_case(&want))
            })
            .map(|n| Splice::new(n.range(), ""))
    })
}

// ---- slides and shapes, found in the XML ----

/// A slide in `ppt/presentation.xml`'s list.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideAt {
    pub id: u32,
    /// 1-based position in the show.
    pub pos: usize,
    pub part: String,
    /// Its relationship id in `ppt/_rels/presentation.xml.rels`.
    pub rid: String,
}

/// The deck's slides in the show's order.
pub fn slide_list(pkg: &Pkg) -> Result<Vec<SlideAt>, String> {
    let text = pkg.text(PRES)?;
    let doc = parse(PRES, text)?;
    let prels = rels(pkg, PRES)?;
    let Some(list) = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name((NS_P, "sldIdLst")))
    else {
        return Ok(Vec::new());
    };
    Ok(list
        .children()
        .filter(|n| n.has_tag_name((NS_P, "sldId")))
        .filter_map(|s| {
            let rid = s.attribute((NS_R, "id"))?;
            // Only a slide: a list entry that points at a master or a
            // layout is no slide to move or delete.
            let rel = prels
                .iter()
                .find(|r| r.id == rid && !r.external && r.short() == "slide")?;
            Some((
                s.attribute("id")?.parse().ok()?,
                rid.to_string(),
                rel_target(PRES, rel),
            ))
        })
        .enumerate()
        .map(|(i, (id, rid, part))| SlideAt {
            id,
            pos: i + 1,
            part,
            rid,
        })
        .collect())
}

/// The slide with this id.
pub fn slide_at(pkg: &Pkg, id: u32) -> Result<SlideAt, Fail> {
    slide_list(pkg)
        .map_err(Fail::Bad)?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| Fail::Gone(format!("slide id {id} is not in the deck")))
}

/// A shape element found in a slide's XML.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeAt {
    /// The whole element.
    pub range: Range<usize>,
    /// What to move or delete with it: the `mc:AlternateContent` that wraps
    /// it, else the element itself.
    pub outer: Range<usize>,
    /// `sp`, `pic`, `graphicFrame`, `cxnSp`, `grpSp` or `contentPart`.
    pub elem: String,
    pub id: u32,
    pub name: String,
    pub cid: Option<String>,
    /// The group (its id) it sits in.
    pub group: Option<u32>,
    /// It is a placeholder: `(type, idx)` as written (type `body` and idx 0
    /// when left out… as written: None for an attribute not there).
    pub ph: Option<(Option<String>, Option<String>)>,
    /// The other shapes its `mc:AlternateContent` wrapper holds at its
    /// level: what moving or deleting `outer` would take along.
    pub mates: Vec<u32>,
}

impl ShapeAt {
    /// Refused when its wrapper holds other shapes too: moving, deleting or
    /// replacing it would take them along.
    pub fn alone(&self, slide: u32) -> Result<(), Fail> {
        match self.mates.as_slice() {
            [] => Ok(()),
            m => Err(Fail::Bad(format!(
                "slide {slide} #{} shares its wrapper (mc:AlternateContent) with {}: change it in PowerPoint",
                self.id,
                m.iter()
                    .take(8)
                    .map(|i| format!("#{i}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }
}

fn is_shape(n: Node) -> bool {
    n.is_element()
        && matches!(
            n.tag_name().name(),
            "sp" | "pic" | "graphicFrame" | "cxnSp" | "grpSp" | "contentPart"
        )
}

fn nv<'a, 'i>(n: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name().starts_with("nv"))
}

fn shape_of(n: Node, outer: Range<usize>, group: Option<u32>) -> ShapeAt {
    let nvp = nv(n);
    let c = nvp.and_then(|v| v.children().find(|c| c.has_tag_name((NS_P, "cNvPr"))));
    let ph = nvp
        .and_then(|v| v.children().find(|c| c.has_tag_name((NS_P, "nvPr"))))
        .and_then(|v| v.children().find(|c| c.has_tag_name((NS_P, "ph"))))
        .map(|p| {
            (
                p.attribute("type").map(str::to_string),
                p.attribute("idx").map(str::to_string),
            )
        });
    ShapeAt {
        range: n.range(),
        outer,
        elem: n.tag_name().name().to_string(),
        id: c
            .and_then(|c| c.attribute("id"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        name: c
            .and_then(|c| c.attribute("name"))
            .unwrap_or("")
            .to_string(),
        cid: c.and_then(|c| {
            c.descendants()
                .find(|d| d.tag_name().name() == "creationId")
                .and_then(|d| d.attribute("id"))
                .map(str::to_string)
        }),
        group,
        ph,
        mates: Vec::new(),
    }
}

fn shapes_in(tree: Node, group: Option<u32>, depth: u32, out: &mut Vec<ShapeAt>) {
    for n in tree.children().filter(|c| c.is_element()) {
        if n.tag_name().name() == "AlternateContent" {
            // As the reader does: the first Choice's shapes, else the
            // Fallback's; the wrapper moves and goes with them.
            let before = out.len();
            for branch in ["Choice", "Fallback"] {
                if out.len() > before {
                    break;
                }
                if let Some(b) = n.children().find(|c| c.tag_name().name() == branch) {
                    shapes_in(b, group, depth, out);
                }
            }
            let level: Vec<u32> = out[before..]
                .iter()
                .filter(|s| s.group == group)
                .map(|s| s.id)
                .collect();
            for s in &mut out[before..] {
                if s.group == group {
                    s.outer = n.range();
                    if level.len() > 1 {
                        s.mates = level.iter().copied().filter(|i| *i != s.id).collect();
                    }
                }
            }
            continue;
        }
        if !is_shape(n) {
            continue;
        }
        let s = shape_of(n, n.range(), group);
        let id = s.id;
        out.push(s);
        if n.tag_name().name() == "grpSp" && depth < pptx::GROUP_DEPTH_MAX {
            shapes_in(n, Some(id), depth + 1, out);
        }
    }
}

/// The slide's `p:spTree`.
pub fn sp_tree<'a, 'i>(doc: &'a Document<'i>) -> Option<Node<'a, 'i>> {
    doc.root_element()
        .children()
        .find(|n| n.has_tag_name((NS_P, "cSld")))?
        .children()
        .find(|n| n.has_tag_name((NS_P, "spTree")))
}

/// Every shape of a slide (or layout) part, back to front, groups before
/// what they hold: the reader's order.
pub fn shapes_at(part: &str, xml: &str) -> Result<Vec<ShapeAt>, String> {
    let doc = parse(part, xml)?;
    let mut out = Vec::new();
    if let Some(tree) = sp_tree(&doc) {
        shapes_in(tree, None, 0, &mut out);
    }
    Ok(out)
}

/// What an operation says to pick one shape: `257/5`, with `name` and `cid`
/// as checks.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeRef {
    pub slide: u32,
    pub id: u32,
    pub name: Option<String>,
    pub cid: Option<String>,
}

/// The shape a reference names, in the slide's XML as it is now. A check
/// that fails, or an id two shapes share, says so.
pub fn shape_at(part: &str, xml: &str, r: &ShapeRef) -> Result<ShapeAt, Fail> {
    let all = shapes_at(part, xml).map_err(Fail::Bad)?;
    let mut hits: Vec<&ShapeAt> = all.iter().filter(|s| s.id == r.id).collect();
    if hits.is_empty() {
        return Err(Fail::Gone(format!(
            "slide {} has no shape #{}",
            r.slide, r.id
        )));
    }
    if hits.len() > 1 {
        if let Some(name) = &r.name {
            hits.retain(|s| s.name == *name);
        }
        if hits.len() != 1 {
            return Err(Fail::Bad(format!(
                "slide {}: {} shapes have id #{} (a script repeated it); name the one you mean with \"name\", or let PowerPoint repair the ids by saving the deck there",
                r.slide,
                all.iter().filter(|s| s.id == r.id).count(),
                r.id
            )));
        }
    }
    let s = hits[0];
    if let Some(name) = r.name.as_ref().filter(|n| **n != s.name) {
        return Err(Fail::Gone(format!(
            "slide {} #{} is named {}, not {}",
            r.slide,
            r.id,
            timing::label(&s.name),
            timing::label(name)
        )));
    }
    if let Some(cid) = r
        .cid
        .as_ref()
        .filter(|c| Some(c.as_str()) != s.cid.as_deref())
    {
        return Err(Fail::Gone(format!(
            "slide {} #{} has another creation id than {}: it is not the shape you read",
            r.slide,
            r.id,
            timing::label(cid)
        )));
    }
    Ok(s.clone())
}

/// A shape id no shape of the slide has: one more than the largest
/// `p:cNvPr@id` anywhere in the tree (the tree's own, groups deeper than the
/// reader lists, `mc:Fallback` branches).
pub fn free_shape_id(part: &str, xml: &str) -> Result<u32, String> {
    let doc = parse(part, xml)?;
    // `descendants` walks without recursion: no depth to bound.
    let max = sp_tree(&doc)
        .into_iter()
        .flat_map(|t| t.descendants())
        .filter(|n| n.has_tag_name((NS_P, "cNvPr")))
        .filter_map(|c| c.attribute("id")?.trim().parse::<u32>().ok())
        .max()
        .unwrap_or(1);
    max.checked_add(1)
        .filter(|v| *v < 0x7fff_ffff)
        .ok_or_else(|| "the slide's shape ids are used up".to_string())
}

// ---- operations ----

/// Why an operation didn't run.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// The request is wrong (a missing argument, a value out of range, a
    /// thing this tool doesn't do): nothing of the call is written.
    Bad(String),
    /// What it names isn't in the file (any more), or a check (`name`,
    /// `cid`, `from`) fails. When the file changed since the agent looked,
    /// only this operation is left out and said so; otherwise it is the
    /// agent's mistake, as `Bad`.
    Gone(String),
}

impl Fail {
    pub fn text(&self) -> &str {
        match self {
            Fail::Bad(s) | Fail::Gone(s) => s,
        }
    }
}

impl From<String> for Fail {
    fn from(s: String) -> Fail {
        Fail::Bad(s)
    }
}

/// What an operation made, for `@n` in later operations and the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    Slide(u32),
    Shape { slide: u32, id: u32 },
}

/// An operation that ran.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Done {
    /// What changed, one line, in `deck_read`'s words (`slide 258 #5 "Body":
    /// text is now "…"`). Deck strings in it are quoted with `timing::label`
    /// or cut with `read::excerpt`.
    pub line: String,
    pub made: Option<Made>,
    /// Things the agent should know (an effect now points at a paragraph
    /// that is gone, a picture was upscaled, …).
    pub notes: Vec<String>,
    /// Slides (ids) whose timeline the answer should print as it is now.
    pub timelines: Vec<u32>,
}

impl Done {
    pub fn line(line: impl Into<String>) -> Done {
        Done {
            line: line.into(),
            ..Done::default()
        }
    }
}

/// What operations work in: the package, files, and what earlier
/// operations of the call made.
pub struct Cx<'a, 'h> {
    pub pkg: &'a mut Pkg<'h>,
    pub files: &'a dyn Files,
    /// Randomness for new creation ids (from the clock; not a secret).
    pub seed: u64,
    /// `made[i]`: what operation i+1 made.
    pub made: Vec<Option<Made>>,
    /// Says when the call has used the time it may spend applying (the
    /// component is stopped at 5 s): `apply` then refuses the call in
    /// words instead of being cut off. None: no limit (tests).
    pub late: Option<&'a dyn Fn() -> bool>,
    /// The deck a file of operations was planned against, when that is not
    /// the version this session last looked at, and the deck now: an
    /// operation whose target changed between them is left out, as one
    /// whose target changed since the session's look is (`apply`).
    pub planned: Option<(&'a Snapshot, &'a Snapshot)>,
    /// The bytes the call's changes may hold (`Pkg::changed_bytes`); past
    /// them `apply` refuses the call in words. None: no limit (tests).
    pub budget: Option<u64>,
    /// One slide's model, its id and the (`restores`, `pkg.gen`) it was
    /// built at.
    model: Option<((u64, u64), u32, Option<Slide>)>,
    /// The Morph pairs of the slide last changed, as they are now
    /// (`shapes::morph_watch` and `morph_notes`).
    pub(crate) morph_seen: Option<shapes::MorphSeen>,
    /// Morphs paired by `morph_watch` and `morph_notes` (tests count them).
    #[cfg(test)]
    pub(crate) pairings: usize,
    /// Bumped each time `apply` puts the package back after a failed
    /// operation: `pkg.gen` goes back then, so it alone can't say a model
    /// is stale. Only ever goes up.
    restores: u64,
}

impl<'a, 'h> Cx<'a, 'h> {
    pub fn new(pkg: &'a mut Pkg<'h>, files: &'a dyn Files, seed: u64) -> Cx<'a, 'h> {
        Cx {
            pkg,
            files,
            seed,
            made: Vec::new(),
            late: None,
            planned: None,
            budget: None,
            model: None,
            morph_seen: None,
            #[cfg(test)]
            pairings: 0,
            restores: 0,
        }
    }

    /// When the package is as it was: what a model or Morph pairs built
    /// now are good for, until the next change or restore.
    pub(crate) fn at(&self) -> (u64, u64) {
        (self.restores, self.pkg.gen)
    }

    /// Slide `id` as the reader sees it now (inherited boxes and text
    /// styles, paragraph looks), read with its layout, master and theme
    /// but none of the other slides (`Pkg::slide`). Read again only after
    /// a change: ask for it when the XML alone doesn't say. None: no such
    /// slide.
    pub fn slide_model(&mut self, id: u32) -> Result<Option<&Slide>, String> {
        let at = self.at();
        if self
            .model
            .as_ref()
            .is_none_or(|(g, s, _)| *g != at || *s != id)
        {
            self.model = None;
            self.model = Some((at, id, self.pkg.slide(id)?));
        }
        match &self.model {
            Some((_, _, s)) => Ok(s.as_ref()),
            None => Err("the slide could not be read".into()),
        }
    }

    /// The package put back as it was before an operation that failed.
    fn restore(&mut self, keep: Pkg<'h>) {
        // A part that could not be read during the operation decides the
        // call's answer: it outlives the rollback.
        let failed = self.pkg.failed();
        *self.pkg = keep;
        if let Some(f) = failed {
            self.pkg.failed.borrow_mut().get_or_insert(f);
        }
        self.restores += 1;
        self.model = None;
        self.morph_seen = None;
    }

    /// The next pseudo-random number (xorshift), for ids.
    pub fn random(&mut self) -> u64 {
        let mut x = self.seed | 1;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        x
    }

    /// A slide argument: an id (`257`, `"257"`, `"id:257"`) or `"@2"`, the
    /// slide operation 2 of this call made.
    pub fn slide_arg(&self, a: &Value, key: &str) -> Result<u32, Fail> {
        let v = &a[key];
        if let Some(n) = v.as_u64() {
            return u32::try_from(n)
                .map_err(|_| Fail::Bad(format!("{key}: {n} is not a slide id")));
        }
        let s = v
            .as_str()
            .ok_or_else(|| {
                Fail::Bad(format!(
                    "give `{key}`: a slide id, as deck_read prints it (slide 257)"
                ))
            })?
            .trim();
        if let Some(n) = s.strip_prefix('@') {
            return match self.made_by(n)? {
                Made::Slide(id) => Ok(id),
                Made::Shape { slide, .. } => Ok(slide),
            };
        }
        s.strip_prefix("id:").unwrap_or(s).parse().map_err(|_| {
            Fail::Bad(format!(
                "{key}: {} is not a slide id (deck_read prints them: slide 257)",
                timing::label(s)
            ))
        })
    }

    fn made_by(&self, n: &str) -> Result<Made, Fail> {
        let i: usize = n
            .parse()
            .ok()
            .filter(|i| *i >= 1)
            .ok_or_else(|| Fail::Bad(format!("@{n}: give an operation's number, like @1")))?;
        self.made.get(i - 1).copied().flatten().ok_or_else(|| {
            Fail::Bad(format!(
                "@{i}: no earlier operation {i} of this call made a slide or shape"
            ))
        })
    }

    /// A shape argument: `"257/5"` (slide id / shape id), or `"@3"`, the
    /// shape operation 3 made; `name` and `cid` beside it are checks.
    pub fn shape_arg(&self, a: &Value, key: &str) -> Result<ShapeRef, Fail> {
        let s = a[key]
            .as_str()
            .ok_or_else(|| {
                Fail::Bad(format!(
                    "give `{key}`: \"<slide id>/<shape id>\", like \"257/5\""
                ))
            })?
            .trim();
        let (slide, id) = if let Some(n) = s.strip_prefix('@').filter(|n| !n.contains('/')) {
            match self.made_by(n)? {
                Made::Shape { slide, id } => (slide, id),
                Made::Slide(_) => {
                    return Err(Fail::Bad(format!(
                        "{key}: operation {n} made a slide, not a shape"
                    )))
                }
            }
        } else {
            let bad = || {
                Fail::Bad(format!(
                    "{key}: {} is not \"<slide id>/<shape id>\" (like \"257/5\")",
                    timing::label(s)
                ))
            };
            let (sl, sh) = s.split_once('/').ok_or_else(bad)?;
            let slide = if let Some(n) = sl.strip_prefix('@') {
                match self.made_by(n)? {
                    Made::Slide(id) => id,
                    Made::Shape { slide, .. } => slide,
                }
            } else {
                sl.strip_prefix("id:")
                    .unwrap_or(sl)
                    .parse()
                    .map_err(|_| bad())?
            };
            (
                slide,
                sh.trim_start_matches('#').parse().map_err(|_| bad())?,
            )
        };
        Ok(ShapeRef {
            slide,
            id,
            name: a["name"].as_str().map(str::to_string),
            cid: a["cid"].as_str().map(str::to_string),
        })
    }

    /// The slide's part and its XML now.
    pub fn slide_xml(&self, id: u32) -> Result<(SlideAt, String), Fail> {
        let at = slide_at(self.pkg, id)?;
        let xml = self.pkg.text(&at.part).map_err(Fail::Bad)?.to_string();
        Ok((at, xml))
    }
}

/// A text argument within `TEXT_MAX`.
pub fn text_arg<'v>(a: &'v Value, key: &str) -> Result<&'v str, Fail> {
    let s = a[key]
        .as_str()
        .ok_or_else(|| Fail::Bad(format!("give `{key}` (text)")))?;
    if s.len() > TEXT_MAX {
        return Err(Fail::Bad(format!(
            "{key}: over {} KiB of text",
            TEXT_MAX >> 10
        )));
    }
    Ok(s)
}

/// Inches → EMU, for a box argument (at most 100 in, at least -100).
pub fn emu_arg(v: &Value, what: &str) -> Result<i64, Fail> {
    let f = v
        .as_f64()
        .filter(|f| f.is_finite() && f.abs() <= 100.0)
        .ok_or_else(|| Fail::Bad(format!("{what}: give inches, like 1.25")))?;
    Ok((f * pptx::EMU_IN).round() as i64)
}

/// A `box` argument `{x, y, w, h}` in inches (as deck_read prints boxes).
pub fn box_arg(a: &Value, key: &str) -> Result<pptx::Rect, Fail> {
    let b = &a[key];
    if !b.is_object() {
        return Err(Fail::Bad(format!(
            "give `{key}`: {{\"x\": 1, \"y\": 1.5, \"w\": 6, \"h\": 3}} in inches"
        )));
    }
    let r = pptx::Rect {
        x: emu_arg(&b["x"], "box x")?,
        y: emu_arg(&b["y"], "box y")?,
        w: emu_arg(&b["w"], "box w")?,
        h: emu_arg(&b["h"], "box h")?,
    };
    if r.w <= 0 || r.h <= 0 {
        return Err(Fail::Bad("box: w and h must be over 0".into()));
    }
    Ok(r)
}

/// What an operation reads or changes: what a person's change since the
/// agent's last look would be overwritten by.
#[derive(Debug, Clone, PartialEq)]
enum Touch {
    /// The shape's text.
    Text(ShapeRef),
    /// Paragraphs added after the last one the agent saw: only that the
    /// shape is still there (a person's change to its other paragraphs
    /// stands beside them; `apply` puts them after the last one now).
    Append(ShapeRef),
    /// A paragraph written where the operation's `from` says: only that
    /// the shape is still there (the operation checks `from` against the
    /// paragraph there now).
    From(ShapeRef),
    /// Its box.
    Box(ShapeRef),
    /// Its name.
    Name(ShapeRef),
    /// Its own link.
    Link(ShapeRef),
    /// All of it (deleting it).
    Shape(ShapeRef),
    /// Every shape inside a group (deleting the group): the ids in it now.
    Inside(ShapeRef, Vec<u32>),
    /// The slide's place in the show: the slide before it.
    Order(u32),
    Notes(u32),
    Hidden(u32),
    Transition(u32),
    Effects(u32),
    /// Everything on the slide (deleting it).
    Slide(u32),
}

/// The operations, by name: what each touches (for the changed-file
/// check) and the function that runs it.
type Run = fn(&mut Cx, &Value) -> Result<Done, Fail>;

fn op_fn(name: &str) -> Option<Run> {
    Some(match name {
        "add_slide" => slides::add_slide,
        "duplicate_slide" => slides::duplicate_slide,
        "delete_slide" => slides::delete_slide,
        "move_slide" => slides::move_slide,
        "hide_slide" => slides::hide_slide,
        "set_notes" => slides::set_notes,
        "morph_from" => slides::morph_from,
        "set_text" => shapes::set_text,
        "format_text" => shapes::format_text,
        "set_link" => shapes::set_link,
        "set_box" => shapes::set_box,
        "rename" => shapes::rename,
        "delete_shape" => shapes::delete_shape,
        "z_order" => shapes::z_order,
        "add_text" => shapes::add_text,
        "add_table" => shapes::add_table,
        "add_picture" => crate::picture::add_picture,
        "add_icon" => crate::icons::add_icon,
        "replace_picture" => crate::picture::replace_picture,
        "set_transition" => set_transition,
        "add_effect" => add_effect,
        "remove_effect" => remove_effect,
        "set_timeline" => set_timeline,
        _ => return None,
    })
}

/// One operation run by its name (tests).
#[cfg(test)]
pub fn apply_one(cx: &mut Cx, op: &Value) -> Result<Done, Fail> {
    let run = op_fn(op["op"].as_str().unwrap_or(""))
        .ok_or_else(|| Fail::Bad("no such operation".into()))?;
    check_keys(op)?;
    run(cx, op)
}

/// Every operation's name, for the error that lists them.
pub const OPS: &[&str] = &[
    "add_slide",
    "duplicate_slide",
    "delete_slide",
    "move_slide",
    "hide_slide",
    "set_notes",
    "set_text",
    "format_text",
    "set_link",
    "set_box",
    "rename",
    "delete_shape",
    "z_order",
    "add_text",
    "add_table",
    "add_picture",
    "add_icon",
    "replace_picture",
    "set_transition",
    "morph_from",
    "add_effect",
    "remove_effect",
    "set_timeline",
];

/// A shape an operation addresses: `name` and `cid` beside it are checks.
const SHAPE_KEYS: &[&str] = &["shape", "name", "cid"];
/// `format_text`'s properties (`Fmt::of` reads them; `format::PROPS` says
/// them): what a paragraph object and `set_text` take too.
pub(crate) const FORMAT_KEYS: &[&str] = &[
    "bullets",
    "level",
    "align",
    "bold",
    "italic",
    "underline",
    "size",
    "color",
    "line_spacing",
    "space_before",
    "space_after",
];

/// Every operation's keys besides `op`, as `OP_LINES` documents them (a
/// test holds the two together): any other key is refused, so a misspelt
/// or misplaced one is never silently ignored. `create` is the tool's.
pub const OP_KEYS: &[(&str, &[&[&str]])] = &[
    (
        "add_slide",
        &[&["layout", "after", "title", "body", "texts", "notes"]],
    ),
    ("duplicate_slide", &[&["slide", "after", "keep_animation"]]),
    ("delete_slide", &[&["slide"]]),
    ("move_slide", &[&["slide", "after"]]),
    ("hide_slide", &[&["slide", "hidden"]]),
    ("set_notes", &[&["slide", "text"]]),
    ("morph_from", &[&["slide", "pair", "duration", "after"]]),
    (
        "set_text",
        &[
            SHAPE_KEYS,
            &["text", "para", "insert", "from", "cell"],
            FORMAT_KEYS,
        ],
    ),
    (
        "format_text",
        &[SHAPE_KEYS, &["paras", "cell", "text", "link"], FORMAT_KEYS],
    ),
    ("set_link", &[SHAPE_KEYS, &["link"]]),
    ("set_box", &[SHAPE_KEYS, &["x", "y", "w", "h", "rot"]]),
    ("rename", &[SHAPE_KEYS, &["to"]]),
    ("delete_shape", &[SHAPE_KEYS]),
    ("z_order", &[SHAPE_KEYS, &["to"]]),
    (
        "add_text",
        &[&[
            "slide",
            "box",
            "text",
            "name",
            "size",
            "bold",
            "italic",
            "underline",
            "color",
            "align",
            "bullets",
        ]],
    ),
    ("add_table", &[&["slide", "box", "rows", "header", "name"]]),
    // `name` names the new picture (beside `placeholder` it is no check).
    (
        "add_picture",
        &[&[
            "slide",
            "file",
            "box",
            "placeholder",
            "fit",
            "name",
            "alt",
            "as",
            "group",
            "color",
        ]],
    ),
    // `name` names the new icon.
    (
        "add_icon",
        &[&["slide", "icon", "box", "color", "style", "name"]],
    ),
    ("replace_picture", &[SHAPE_KEYS, &["file"]]),
    ("set_transition", &[&["slide", "transition", "from"]]),
    ("add_effect", &[&["slide", "effect", "at"]]),
    ("remove_effect", &[&["slide", "at", "from"]]),
    ("set_timeline", &[&["slide", "timeline", "from"]]),
    ("create", &[&["theme", "template"]]),
];

/// The keys operation `name` takes, `op` first (None: no such operation).
pub fn op_keys(name: &str) -> Option<Vec<&'static str>> {
    let (_, groups) = OP_KEYS.iter().find(|(n, _)| *n == name)?;
    let mut keys = vec!["op"];
    keys.extend(groups.iter().flat_map(|g| g.iter().copied()));
    Some(keys)
}

/// A paragraph object's keys: its text, its level and `format_text`'s
/// properties; in speaker notes, its text and level only (notes take no
/// formatting).
fn para_keys(notes: bool) -> Vec<&'static str> {
    let mut keys = vec!["text", "level"];
    if !notes {
        keys.extend(FORMAT_KEYS.iter().filter(|k| **k != "level"));
    }
    keys
}

/// `a` and `b` one edit apart: one character added, dropped or changed,
/// or two neighbours swapped.
fn one_edit(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a == b || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let rest = |s: &[char], k: usize| s.get(head + k..).map(<[char]>::to_vec);
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => rest(&a, 0) == rest(&b, 1),
        std::cmp::Ordering::Greater => rest(&a, 1) == rest(&b, 0),
        std::cmp::Ordering::Equal => {
            rest(&a, 1) == rest(&b, 1)
                || (a.get(head) == b.get(head + 1)
                    && a.get(head + 1) == b.get(head)
                    && rest(&a, 2) == rest(&b, 2))
        }
    }
}

/// Keys longer than this are no one's misspelling.
const KEY_SAID_MAX: usize = 40;

/// The first key of `obj` not in `known`: the refusal, `what` naming the
/// object (`set_text`, `set_text's box`).
fn unknown_key(obj: &Value, known: &[&str], what: &str) -> Result<(), Fail> {
    let Some(m) = obj.as_object() else {
        return Ok(());
    };
    let Some(k) = m.keys().find(|k| !known.contains(&k.as_str())) else {
        return Ok(());
    };
    let near = (k.chars().count() <= KEY_SAID_MAX)
        .then(|| known.iter().find(|c| one_edit(k, c)))
        .flatten();
    Err(Fail::Bad(format!(
        "{what} has no {}: its keys are {}{}",
        timing::label(k),
        known.join(", "),
        near.map(|c| format!("; did you mean \"{c}\"?"))
            .unwrap_or_default()
    )))
}

/// The operation's keys checked against `OP_KEYS` before anything runs,
/// and those of the objects inside it the operations parse: paragraph
/// objects (`{"text", "level", …}`) and boxes (`{x, y, w, h}`). An unknown
/// operation passes here (`check_ops` names it).
pub fn check_keys(op: &Value) -> Result<(), Fail> {
    let name = op["op"].as_str().unwrap_or("");
    let Some(known) = op_keys(name) else {
        return Ok(());
    };
    unknown_key(op, &known, name)?;
    let paras = |key: &str, v: &Value, notes: bool| -> Result<(), Fail> {
        for p in v.as_array().into_iter().flatten() {
            unknown_key(
                p,
                &para_keys(notes),
                &format!("{name}'s {key}: a paragraph object"),
            )?;
        }
        Ok(())
    };
    match name {
        "set_text" | "add_text" => paras("text", &op["text"], false)?,
        "set_notes" => paras("text", &op["text"], true)?,
        "add_slide" => {
            paras("title", &op["title"], false)?;
            paras("body", &op["body"], false)?;
            paras("notes", &op["notes"], true)?;
            for v in op["texts"].as_object().into_iter().flat_map(|m| m.values()) {
                paras("texts", v, false)?;
            }
        }
        _ => {}
    }
    if known.contains(&"box") {
        unknown_key(&op["box"], &["x", "y", "w", "h"], &format!("{name}'s box"))?;
    }
    Ok(())
}

fn touches(cx: &Cx, name: &str, a: &Value, seen: &Snapshot) -> Vec<Touch> {
    let slide = |k: &str| cx.slide_arg(a, k).ok();
    let shape = || cx.shape_arg(a, "shape").ok();
    let one = |t: Option<Touch>| t.into_iter().collect();
    match name {
        "delete_slide" => one(slide("slide").map(Touch::Slide)),
        "hide_slide" => one(slide("slide").map(Touch::Hidden)),
        "set_notes" => one(slide("slide").map(Touch::Notes)),
        // Paragraph numbers are the agent's look's: only an append after
        // the last paragraph it saw stands beside a person's change. Any
        // other `para` lands by number, so the text must be as seen, unless
        // `from` names what is there now.
        "set_text" => {
            let Some(r) = shape() else {
                return Vec::new();
            };
            vec![if a["para"].is_null() {
                Touch::Text(r)
            } else if appends_seen(seen, &r, a) {
                Touch::Append(r)
            } else if !a["from"].is_null() {
                Touch::From(r)
            } else {
                Touch::Text(r)
            }]
        }
        "format_text" => one(shape().map(Touch::Text)),
        "set_link" => one(shape().map(Touch::Link)),
        "set_box" => one(shape().map(Touch::Box)),
        "rename" => one(shape().map(Touch::Name)),
        "move_slide" => one(slide("slide").map(Touch::Order)),
        "delete_shape" => {
            let Some(r) = shape() else {
                return Vec::new();
            };
            let mut out = vec![Touch::Shape(r.clone())];
            let kids = group_kids(cx, &r);
            if !kids.is_empty() {
                out.push(Touch::Inside(r, kids));
            }
            out
        }
        // A placeholder a person filled or deleted since the look stays
        // theirs. `name` there names the new picture: it is no check.
        "add_picture" if !a["placeholder"].is_null() => {
            one(cx.shape_arg(a, "placeholder").ok().map(|r| {
                Touch::Shape(ShapeRef {
                    name: None,
                    cid: None,
                    ..r
                })
            }))
        }
        "replace_picture" => one(shape().map(Touch::Shape)),
        "set_transition" => one(slide("slide").map(Touch::Transition)),
        // A `transition:` line in a timeline sets the transition too.
        "set_timeline" => {
            let Some(id) = slide("slide") else {
                return Vec::new();
            };
            let sets_transition = a["timeline"].as_str().is_some_and(|t| {
                t.lines().any(|l| {
                    l.trim_start()
                        .to_ascii_lowercase()
                        .starts_with("transition:")
                })
            });
            let mut out = vec![Touch::Effects(id)];
            if sets_transition {
                out.push(Touch::Transition(id));
            }
            out
        }
        "add_effect" | "remove_effect" => one(slide("slide").map(Touch::Effects)),
        _ => Vec::new(),
    }
}

/// The ids of the shapes inside the group `r` names, as the slide is now
/// (none when it is no group, or can't be found).
fn group_kids(cx: &Cx, r: &ShapeRef) -> Vec<u32> {
    let Ok((at, xml)) = cx.slide_xml(r.slide) else {
        return Vec::new();
    };
    let Ok(g) = shape_at(&at.part, &xml, r) else {
        return Vec::new();
    };
    if g.elem != "grpSp" {
        return Vec::new();
    }
    shapes_at(&at.part, &xml)
        .unwrap_or_default()
        .iter()
        .filter(|x| x.range.start >= g.range.start && x.range.end <= g.range.end)
        .filter(|x| x.range != g.range)
        .map(|x| x.id)
        .collect()
}

/// How many paragraphs the agent saw in the text `set_text` names (None:
/// not known: a table cell, a snapshot of an older build, or more than its
/// paragraph hashes count exactly).
fn seen_paras(seen: &Snapshot, r: &ShapeRef, a: &Value) -> Option<usize> {
    if !a["cell"].is_null() {
        return None;
    }
    find_shape(seen, r)?
        .para_hashes
        .as_ref()
        .map(Vec::len)
        .filter(|n| *n < snapshot::PARA_HASHES_MAX)
}

/// `set_text`'s `para` is one past the last paragraph the agent saw (with
/// `insert`, or after at least one paragraph): an append.
fn appends_seen(seen: &Snapshot, r: &ShapeRef, a: &Value) -> bool {
    // "end" is an append by its word, whatever was seen.
    if a["para"].as_str().is_some_and(|p| p.trim() == "end") {
        return a["insert"] == Value::Bool(true);
    }
    let (Some(n), Some(c)) = (a["para"].as_u64(), seen_paras(seen, r, a)) else {
        return false;
    };
    let insert = a["insert"] == Value::Bool(true);
    usize::try_from(n).is_ok_and(|n| n == c + 1 && (insert || c > 0))
}

/// A `set_text` with `para` against a file that changed since the look,
/// as it runs on the file now: an append after the last paragraph the
/// agent saw goes after the last one now (`Ok(Some)`: the operation to
/// run instead); `para` one past the last one now, meant to replace a
/// paragraph the agent saw, is left out (`Err`: why). `Ok(None)`: run it
/// as it is.
fn set_text_now(cx: &Cx, a: &Value, seen: &Snapshot) -> Result<Option<Value>, String> {
    let (Ok(r), Some(n), true) = (
        cx.shape_arg(a, "shape"),
        a["para"].as_u64(),
        a["cell"].is_null(),
    ) else {
        return Ok(None);
    };
    let Some(now) = shapes::para_count(cx, &r) else {
        return Ok(None);
    };
    let insert = a["insert"] == Value::Bool(true);
    let end = now + 1;
    if appends_seen(seen, &r, a) {
        if usize::try_from(n).is_ok_and(|n| n == end) && insert {
            return Ok(None);
        }
        let mut v = a.clone();
        if let Some(o) = v.as_object_mut() {
            o.insert("para".into(), Value::from(end as u64));
            o.insert("insert".into(), Value::Bool(true));
        }
        return Ok(Some(v));
    }
    let saw = seen_paras(seen, &r, a);
    let one_past = usize::try_from(n).is_ok_and(|n| n == end) && now > 0 && !insert;
    // Without `from` the text was checked as seen: the counts agree unless
    // the snapshot says otherwise.
    if one_past && (!a["from"].is_null() || saw.is_some_and(|m| m != now)) {
        let s = |k: usize| if k == 1 { "" } else { "s" };
        return Err(format!(
            "slide {} #{}: it has {now} paragraph{} now{}, so ¶{n} is no paragraph to set: deck_read, then send it again",
            r.slide,
            r.id,
            s(now),
            saw.map(|m| format!(", you saw {m}")).unwrap_or_default()
        ));
    }
    Ok(None)
}

/// A raw argument that names something an earlier operation of this call
/// made (`@2`, `@3`, `@2/5`): no check against the last look.
fn by_op(a: &Value, key: &str) -> bool {
    a[key].as_str().is_some_and(|s| s.trim().starts_with('@'))
}

/// The first slide or shape an operation names (its `slide`, `shape`,
/// `after`, `placeholder` and `pair` entries) that is not in what the agent
/// last read: an id it never saw may be a person's new slide or shape that
/// took the number since. None: every one was seen.
fn unseen(cx: &Cx, a: &Value, seen: &Snapshot) -> Option<String> {
    let again = "deck_read, then send it again";
    let slide_seen = |id: u32| find_slide(seen, id).is_some();
    let shape_seen = |slide: u32, id: u32| {
        find_slide(seen, slide).is_some_and(|s| s.shapes.iter().any(|x| x.id == id))
    };
    let slide_said = |id: u32| format!("slide id {id} is not in what you last read: {again}");
    let shape_said = |slide: u32, id: u32| {
        if slide_seen(slide) {
            format!("slide {slide} #{id} is not in what you last read: {again}")
        } else {
            slide_said(slide)
        }
    };
    for key in ["slide", "after"] {
        if a[key].is_null() || by_op(a, key) {
            continue;
        }
        // `after: "start"` / `"end"` name no slide.
        if let Ok(id) = cx.slide_arg(a, key) {
            if !slide_seen(id) {
                return Some(slide_said(id));
            }
        }
    }
    for key in ["shape", "placeholder"] {
        if a[key].is_null() || by_op(a, key) {
            continue;
        }
        if let Ok(r) = cx.shape_arg(a, key) {
            if !shape_seen(r.slide, r.id) {
                return Some(shape_said(r.slide, r.id));
            }
        }
    }
    if let (Some(pairs), false) = (a["pair"].as_array(), by_op(a, "slide")) {
        if let Ok(src) = cx.slide_arg(a, "slide") {
            for v in pairs.iter().take(OPS_PAIRS_MAX) {
                if let Ok(id) = slides::pair_id(v, src) {
                    if !shape_seen(src, id) {
                        return Some(shape_said(src, id));
                    }
                }
            }
        }
    }
    None
}

/// `pair` entries checked against the last look (`morph_from` takes no
/// more).
const OPS_PAIRS_MAX: usize = 4096;

/// The slide before `id` among the slides both snapshots hold (None: it is
/// first, or not in both): slides added or removed elsewhere don't move it.
fn before_in(s: &Snapshot, other: &Snapshot, id: u32) -> Option<Option<u32>> {
    let both: Vec<u32> = s
        .slides
        .iter()
        .map(|x| x.id)
        .filter(|x| find_slide(other, *x).is_some())
        .collect();
    let at = both.iter().position(|x| *x == id)?;
    Some(at.checked_sub(1).and_then(|i| both.get(i).copied()))
}

fn find_slide(s: &Snapshot, id: u32) -> Option<&SlideSnap> {
    s.slides.iter().find(|x| x.id == id)
}

fn find_shape<'s>(s: &'s Snapshot, r: &ShapeRef) -> Option<&'s ShapeSnap> {
    let mut hits = find_slide(s, r.slide)?
        .shapes
        .iter()
        .filter(|x| x.id == r.id && r.name.as_ref().is_none_or(|n| *n == x.name));
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

fn cut(s: &str) -> String {
    timing::label(&crate::read::excerpt(s, QUOTE_MAX))
}

/// What changed, between what the agent saw (`seen`) and the file now
/// (`now`), in the thing an operation touches: the reason to leave the
/// operation out. None: nothing it would overwrite changed.
fn conflict(seen: &Snapshot, now: &Snapshot, t: &Touch) -> Option<String> {
    let slide_gone = |id: u32| {
        (find_slide(seen, id).is_some() && find_slide(now, id).is_none())
            .then(|| format!("slide id {id} was deleted since your last look"))
    };
    let shape = |r: &ShapeRef, what: &dyn Fn(&ShapeSnap, &ShapeSnap) -> Option<String>| {
        if let Some(gone) = slide_gone(r.slide) {
            return Some(gone);
        }
        let old = find_shape(seen, r)?;
        match find_shape(now, r) {
            None => Some(format!(
                "slide {} #{} {} was deleted or renumbered since your last look",
                r.slide,
                r.id,
                timing::label(&old.name)
            )),
            Some(new) => what(old, new),
        }
    };
    let who = |r: &ShapeRef| format!("slide {} #{}", r.slide, r.id);
    match t {
        Touch::Text(r) => shape(r, &|a, b| {
            if a.text_hash != b.text_hash {
                Some(format!(
                    "{}: its text changed since your last look (now {})",
                    who(r),
                    cut(&b.text)
                ))
            } else if ShapeSnap::cells_changed(a, b) {
                Some(format!(
                    "{}: its table text changed since your last look",
                    who(r)
                ))
            } else if ShapeSnap::text_links_changed(a, b) {
                Some(format!(
                    "{}: a link on its words was added, changed or taken off since your last look",
                    who(r)
                ))
            } else if ShapeSnap::format_changed(a, b) {
                Some(format!(
                    "{}: its text formatting changed since your last look",
                    who(r)
                ))
            } else {
                None
            }
        }),
        Touch::Append(r) | Touch::From(r) => shape(r, &|_, _| None),
        Touch::Box(r) => shape(r, &|a, b| {
            (a.rect != b.rect || ShapeSnap::rotated(a, b)).then(|| {
                format!(
                    "{}: it was moved, resized or rotated since your last look",
                    who(r)
                )
            })
        }),
        Touch::Link(r) => shape(r, &|a, b| {
            ShapeSnap::link_changed(a, b).then(|| {
                format!(
                    "{}: its link was added, changed or taken off since your last look",
                    who(r)
                )
            })
        }),
        Touch::Name(r) => shape(r, &|a, b| {
            (a.name != b.name).then(|| {
                format!(
                    "{}: it was renamed since your last look (now {})",
                    who(r),
                    timing::label(&b.name)
                )
            })
        }),
        Touch::Shape(r) => shape(r, &|a, b| {
            (!snapshot::same_shape(a, b))
                .then(|| format!("{}: it was changed since your last look", who(r)))
        }),
        Touch::Inside(r, kids) => {
            let (old, new) = (find_slide(seen, r.slide)?, find_slide(now, r.slide)?);
            kids.iter().find_map(|k| {
                fn one(s: &SlideSnap, k: u32) -> Option<&ShapeSnap> {
                    let mut hits = s.shapes.iter().filter(|x| x.id == k);
                    let first = hits.next()?;
                    hits.next().is_none().then_some(first)
                }
                match (one(old, *k), one(new, *k)) {
                    (Some(a), Some(b)) if snapshot::same_shape(a, b) => None,
                    (Some(_), Some(_)) => Some(format!(
                        "{}: #{k} in it was changed since your last look",
                        who(r)
                    )),
                    // Two shapes with that id: no telling them apart.
                    _ if old.shapes.iter().any(|x| x.id == *k) => None,
                    _ => Some(format!(
                        "{}: #{k} was added to it since your last look",
                        who(r)
                    )),
                }
            })
        }
        Touch::Order(id) => slide_gone(*id).or_else(|| {
            let (a, b) = (before_in(seen, now, *id)?, before_in(now, seen, *id)?);
            (a != b).then(|| format!("slide {id}: it was moved since your last look"))
        }),
        Touch::Notes(id) => slide_gone(*id).or_else(|| {
            let (a, b) = (find_slide(seen, *id)?, find_slide(now, *id)?);
            (!snapshot::same_notes(seen.notes_full, a, now.notes_full, b))
                .then(|| format!("slide {id}: its notes changed since your last look"))
        }),
        Touch::Hidden(id) => slide_gone(*id).or_else(|| {
            let (a, b) = (find_slide(seen, *id)?, find_slide(now, *id)?);
            (a.hidden != b.hidden).then(|| {
                format!(
                    "slide {id}: it was {} since your last look",
                    if b.hidden { "hidden" } else { "shown again" }
                )
            })
        }),
        Touch::Transition(id) => slide_gone(*id).or_else(|| {
            let (a, b) = (find_slide(seen, *id)?, find_slide(now, *id)?);
            (a.transition != b.transition)
                .then(|| format!("slide {id}: its transition changed since your last look"))
        }),
        Touch::Effects(id) => slide_gone(*id).or_else(|| {
            let (a, b) = (find_slide(seen, *id)?, find_slide(now, *id)?);
            (a.effects != b.effects)
                .then(|| format!("slide {id}: its animation changed since your last look"))
        }),
        Touch::Slide(id) => slide_gone(*id).or_else(|| {
            let (a, b) = (find_slide(seen, *id)?, find_slide(now, *id)?);
            let same = a.hidden == b.hidden
                && snapshot::same_notes(seen.notes_full, a, now.notes_full, b)
                && a.transition == b.transition
                && a.effects == b.effects
                && a.shapes.len() == b.shapes.len()
                && a.shapes
                    .iter()
                    .zip(&b.shapes)
                    .all(|(x, y)| snapshot::same_shape(x, y));
            (!same).then(|| format!("slide {id}: it was changed since your last look"))
        }),
    }
}

/// One operation's end.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    Done(Done),
    /// Left out: it no longer fits the file (a person's change stands).
    Left(String),
}

/// A call's operations applied to the package.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Applied {
    /// One per operation, in order: its name and its end.
    pub ends: Vec<(String, End)>,
    /// The operation that ran in place of the one sent, by its index (an
    /// append moved after the last paragraph now): what a queued edit keeps.
    pub ran: Vec<(usize, Value)>,
}

impl Applied {
    pub fn done(&self) -> usize {
        self.ends
            .iter()
            .filter(|(_, e)| matches!(e, End::Done(_)))
            .count()
    }
    pub fn left(&self) -> usize {
        self.ends.len() - self.done()
    }
}

/// The call's operations checked before anything runs: a list of 1 to
/// `OPS_MAX` objects, each naming a known `op`.
pub fn check_ops(ops: &Value) -> Result<&Vec<Value>, String> {
    let list = ops
        .as_array()
        .filter(|l| !l.is_empty())
        .ok_or("give `ops`: a list of operations, like [{\"op\": \"set_text\", \"shape\": \"257/5\", \"text\": \"…\"}]")?;
    if list.len() > OPS_MAX {
        return Err(format!(
            "{} operations: at most {OPS_MAX} in one call (send the rest in the next)",
            list.len()
        ));
    }
    if ops.to_string().len() > OPS_BYTES_MAX {
        return Err(format!(
            "the operations are over {} KiB",
            OPS_BYTES_MAX >> 10
        ));
    }
    check_each(list)?;
    Ok(list)
}

/// Each operation of a list names a known `op` with known keys (`create`
/// only first); the refusal names the operation by its place in `list`.
pub fn check_each(list: &[Value]) -> Result<(), String> {
    for (i, op) in list.iter().enumerate() {
        let name = op["op"].as_str().unwrap_or("");
        if name != "create" && op_fn(name).is_none() {
            return Err(format!(
                "operation {}: {} is not an operation. They are: create, {}",
                i + 1,
                timing::label(name),
                OPS.join(", ")
            ));
        }
        if name == "create" && i > 0 {
            return Err("create starts a new deck: it must be the first operation".into());
        }
        check_keys(op).map_err(|f| format!("operation {}: {}", i + 1, f.text()))?;
    }
    Ok(())
}

/// A reason to leave an operation out, found against the version a file of
/// operations was planned from, in the words of a plan: what changed since
/// the plan was made, not since the agent's look.
pub fn as_planned(why: &str) -> String {
    why.replace("since your last look", "since the plan was made")
        .replace(
            "is not in what you last read: deck_read, then send it again",
            "is not in the deck the plan was made from: run the script again on the deck as it is",
        )
}

/// Why `op` is left out, judged against `seen` (what was read or planned
/// from) and `now`; `op_now`: a `set_text` to run instead (an append
/// moved after the last paragraph now).
fn left_out(
    cx: &Cx,
    name: &str,
    op: &Value,
    seen: &Snapshot,
    now: &Snapshot,
    op_now: &mut Option<Value>,
) -> Option<String> {
    let why = unseen(cx, op, seen).or_else(|| {
        touches(cx, name, op, seen)
            .iter()
            .find_map(|t| conflict(seen, now, t))
    });
    match (why, name) {
        (Some(why), _) => Some(why),
        (None, "set_text") => match set_text_now(cx, op, seen) {
            Ok(v) => {
                if v.is_some() {
                    *op_now = v;
                }
                None
            }
            Err(why) => Some(why),
        },
        _ => None,
    }
}

/// Apply `ops` (after `check_ops`; a leading `create` is the tool's and is
/// skipped here) to the package. `changed`: the file is not the one the
/// agent last looked at, as `(seen, now)` snapshots; then an operation
/// whose target a person changed, or whose target is gone, is left out and
/// said so, and the rest run. Without it any failure refuses the call:
/// `Err` with the operation's number, nothing to write.
pub fn apply(
    cx: &mut Cx,
    ops: &[Value],
    changed: Option<(&Snapshot, &Snapshot)>,
) -> Result<Applied, String> {
    // The tool checked the keys (`check_ops`); a queued call was checked
    // when it was queued. Tests reach `apply` directly: their operations
    // must pass the same table.
    #[cfg(test)]
    for (i, op) in ops.iter().enumerate() {
        check_keys(op).map_err(|f| format!("operation {}: {}", i + 1, f.text()))?;
    }
    let mut out = Applied::default();
    for (i, op) in ops.iter().enumerate() {
        let name = op["op"].as_str().unwrap_or("").to_string();
        if name == "create" {
            cx.made.push(None);
            out.ends.push((name, End::Done(Done::line("a new deck"))));
            continue;
        }
        let run = op_fn(&name).ok_or_else(|| format!("operation {}: unknown", i + 1))?;
        if cx.late.is_some_and(|late| late()) {
            return Err(format!(
                "the call ran out of time after {i} of {} operations (a very large slide takes long to change): send fewer operations in one call",
                ops.len()
            ));
        }
        let mut now_op = None;
        // Judged against the version a file was planned from (its paragraph
        // numbers are that version's), or the session's own look, as every
        // typed operation is (the tool gives one of them: both, for a test).
        let planned = cx.planned;
        let why = planned
            .and_then(|(p, now)| left_out(cx, &name, op, p, now, &mut now_op))
            .map(|w| as_planned(&w))
            .or_else(|| {
                let (seen, now) = changed?;
                // An append already moved for the plan is not moved again.
                let mut again = None;
                let w = left_out(cx, &name, op, seen, now, &mut again);
                if now_op.is_none() {
                    now_op = again;
                }
                w
            });
        if let Some(why) = why {
            cx.made.push(None);
            out.ends.push((name, End::Left(why)));
            continue;
        }
        let op = now_op.as_ref().unwrap_or(op);
        let lenient = changed.is_some() || planned.is_some();
        // An operation that fails leaves the package as it was: kept only
        // when the call goes on after a failure (otherwise any failure
        // refuses the whole call, and nothing of it is written).
        let keep = lenient.then(|| cx.pkg.clone());
        match run(cx, op) {
            Ok(done) => {
                cx.made.push(done.made);
                out.ends.push((name, End::Done(done)));
                if let Some(v) = &now_op {
                    out.ran.push((i, v.clone()));
                }
                // What a call holds grows with the parts it changes: past the
                // budget it is refused before it holds more.
                let held = cx.pkg.changed_bytes();
                if let Some(max) = cx.budget.filter(|m| held > *m) {
                    let name = &out.ends[i].0;
                    // The budget alone is said: the total so far can round
                    // to the same figure.
                    return Err(format!(
                        "operation {} ({name}): with it these changes rewrite more of the deck than one call may ({} at once in a deck this large): send them in two or more calls{}",
                        i + 1,
                        mib(max),
                        match i {
                            0 => String::new(),
                            1 => " (the one before it fits in a call)".to_string(),
                            n => format!(" (the {n} before it fit in one)"),
                        }
                    ));
                }
            }
            Err(Fail::Gone(why)) if lenient => {
                if let Some(keep) = keep {
                    cx.restore(keep);
                }
                cx.made.push(None);
                out.ends.push((name, End::Left(why)));
            }
            Err(f) => {
                return Err(format!("operation {} ({name}): {}", i + 1, f.text()));
            }
        }
    }
    Ok(out)
}

// ---- animation operations: thin wrappers over timing_write ----

/// What the timeline writer needs to know of a slide's shapes, as the
/// reader lists them (`pptx::read`), from the slide's XML alone: building
/// the whole deck's model after every change made a large slide's 64
/// effects take minutes.
fn shape_infos(part: &str, xml: &str) -> Result<Vec<crate::timing_write::ShapeInfo>, Fail> {
    // A part the reader does not parse lists no shapes (R21).
    if xml.len() > timing::PART_MAX {
        return Ok(Vec::new());
    }
    let doc = parse(part, xml).map_err(Fail::Bad)?;
    let mut out = Vec::new();
    if let Some(tree) = sp_tree(&doc) {
        infos_in(tree, 0, &mut out);
    }
    Ok(out)
}

/// `shapes_in`'s walk with the reader's limits: a group past
/// `GROUP_DEPTH_MAX` is not listed, nor a `contentPart`; paragraphs are the
/// `a:p` of the shape's own `txBody`.
fn infos_in(tree: Node, depth: u32, out: &mut Vec<crate::timing_write::ShapeInfo>) {
    fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
        n.children()
            .find(|c| c.is_element() && c.tag_name().name() == name)
    }
    for n in tree.children().filter(|c| c.is_element()) {
        let tag = n.tag_name().name();
        if tag == "AlternateContent" {
            let before = out.len();
            if let Some(c) = n.children().find(|c| c.tag_name().name() == "Choice") {
                infos_in(c, depth, out);
            }
            if out.len() == before {
                if let Some(f) = child(n, "Fallback") {
                    infos_in(f, depth, out);
                }
            }
            continue;
        }
        if !is_shape(n)
            || tag == "contentPart"
            || (tag == "grpSp" && depth >= pptx::GROUP_DEPTH_MAX)
        {
            continue;
        }
        let s = shape_of(n, n.range(), None);
        let paras = child(n, "txBody").map_or(0, |b| {
            b.children()
                .filter(|c| c.is_element() && c.tag_name().name() == "p")
                .count() as u32
        });
        out.push(crate::timing_write::ShapeInfo {
            id: s.id,
            name: s.name,
            paras: if tag == "grpSp" { 0 } else { paras },
        });
        if tag == "grpSp" {
            infos_in(n, depth + 1, out);
        }
    }
}

fn timing_op(
    cx: &mut Cx,
    a: &Value,
    what: &str,
    f: impl FnOnce(&str, &[crate::timing_write::ShapeInfo]) -> Result<crate::timing_write::Wrote, Fail>,
) -> Result<Done, Fail> {
    let id = cx.slide_arg(a, "slide")?;
    let (at, xml) = cx.slide_xml(id)?;
    let infos = shape_infos(&at.part, &xml)?;
    let wrote = f(&xml, &infos)?;
    cx.pkg
        .set(&at.part, wrote.xml.into_bytes())
        .map_err(Fail::Bad)?;
    Ok(Done {
        line: format!("slide {id}: {what}{}", wrote.line),
        notes: wrote.notes,
        timelines: vec![id],
        ..Done::default()
    })
}

fn from_arg(a: &Value) -> Result<Option<&str>, Fail> {
    match &a["from"] {
        Value::Null => Ok(None),
        _ => text_arg(a, "from").map(Some),
    }
}

/// `set_transition {slide, transition: "morph by-object 1.5s" | "none", from?}`.
fn set_transition(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let text = text_arg(a, "transition")?;
    let from = from_arg(a)?;
    timing_op(cx, a, "transition ", |xml, _| {
        crate::timing_write::set_transition(xml, text, from)
    })
}

/// `add_effect {slide, effect, at?}`.
fn add_effect(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let effect = text_arg(a, "effect")?;
    let at = at_arg(a, false)?;
    timing_op(cx, a, "", |xml, shapes| {
        crate::timing_write::add_effect(xml, shapes, at.as_deref(), effect)
    })
}

/// `at`: a click ("2", or the number 2) or click.effect, which is text
/// only ("2.10"): a JSON number is a double, and 2.10 arrives as 2.1, click
/// 2's effect 1. `remove`: remove_effect's `at`, which names one effect
/// and can't be left out.
fn at_arg(a: &Value, remove: bool) -> Result<Option<String>, Fail> {
    let what = if remove {
        "at: the effect to remove, as text, like \"2.1\" (click 2's first effect)"
    } else {
        "at: a click, as a number or text (2 or \"2\"), or a click's effect as text (\"2.1\"); leave it out to add at the end"
    };
    match &a["at"] {
        Value::Null if remove => Err(Fail::Bad(format!("remove_effect needs {what}"))),
        Value::Null => Ok(None),
        Value::String(s) if s.len() <= 32 => Ok(Some(s.clone())),
        Value::Number(n) => {
            let whole = n.as_u64().or_else(|| {
                n.as_f64()
                    .filter(|f| f.fract() == 0.0 && (0.0..=1e9).contains(f))
                    .map(|f| f as u64)
            });
            match whole {
                Some(k) => Ok(Some(k.to_string())),
                None if n.as_f64().is_some_and(|f| f > 0.0 && f.fract() != 0.0) => {
                    Err(Fail::Bad(
                        "at: a click's effect is text, like \"2.10\" (as a number, 2.10 loses its last digit and names effect 1)".into(),
                    ))
                }
                None => Err(Fail::Bad(what.into())),
            }
        }
        _ => Err(Fail::Bad(what.into())),
    }
}

/// `remove_effect {slide, at, from?}`.
fn remove_effect(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let at = at_arg(a, true)?.unwrap_or_default();
    let from = from_arg(a)?;
    timing_op(cx, a, "", |xml, shapes| {
        crate::timing_write::remove_effect(xml, shapes, &at, from)
    })
}

/// `set_timeline {slide, timeline, from?}`.
fn set_timeline(cx: &mut Cx, a: &Value) -> Result<Done, Fail> {
    let text = text_arg(a, "timeline")?;
    let from = from_arg(a)?;
    timing_op(cx, a, "", |xml, shapes| {
        crate::timing_write::set_timeline(xml, shapes, text, from)
    })
}

#[cfg(test)]
#[cfg(test)]
mod restore_tests {
    use super::*;

    struct Broken;
    impl Load for Broken {
        fn load(&self, name: &str) -> Result<Vec<u8>, String> {
            Err(changed_at(name))
        }
    }

    /// An operation rolled back after a part could not be read leaves the
    /// failure for the call's answer.
    #[test]
    fn a_failed_read_outlives_the_rollback() {
        let listed: BTreeMap<String, Listed> = [(
            "ppt/slides/slide1.xml".to_string(),
            Listed { size: 10, crc: 1 },
        )]
        .into();
        let mut pkg = Pkg::lazy(listed, std::rc::Rc::new(Broken));
        let mut cx = Cx::new(&mut pkg, &NoFiles, 1);
        let keep = cx.pkg.clone();
        assert!(cx.pkg.bytes("ppt/slides/slide1.xml").is_none());
        cx.restore(keep);
        let f = cx.pkg.failed().unwrap();
        assert!(is_changed(&f), "{f}");
        assert_eq!(changed_part(&f), Some("ppt/slides/slide1.xml"));
    }
}

pub mod testkit {
    //! A package from a deck file, and back to bytes, for the lanes' tests.
    use super::*;

    /// The parts `deck_edit` loads: XML and relationships.
    pub fn loads(name: &str) -> bool {
        let n = name.to_ascii_lowercase();
        n.ends_with(".xml") || n.ends_with(".rels")
    }

    /// A deck file's bytes as a package.
    pub fn pkg_of(bytes: &[u8]) -> Pkg<'static> {
        let bytes = &bytes.to_vec();
        let z = zip::Zip::open(bytes).unwrap();
        let mut listed = BTreeMap::new();
        let mut parts = BTreeMap::new();
        for e in &z.entries {
            listed.insert(
                e.name.clone(),
                Listed {
                    size: e.size,
                    crc: e.crc,
                },
            );
            if loads(&e.name) {
                parts.insert(e.name.clone(), z.read(bytes, &e.name).unwrap());
            }
        }
        Pkg::new(listed, parts)
    }

    /// A deck file's parts for `Files::part` (workspace files: none).
    pub struct ZipFiles(pub Vec<u8>);

    impl Files for ZipFiles {
        fn stat(&self, path: &str) -> Result<(u64, u64), String> {
            Err(format!("{path}: no workspace files here"))
        }
        fn read(&self, path: &str, _: u64, _: u32) -> Result<Vec<u8>, String> {
            Err(format!("{path}: no workspace files here"))
        }
        fn fallback(&self, _: &str) -> Option<(Bytes, Vec<u8>)> {
            None
        }
        fn part(&self, name: &str, cap: u64) -> Result<Vec<u8>, String> {
            let z = zip::Zip::open(&self.0)?;
            let e = z
                .entries
                .iter()
                .find(|e| e.name == name)
                .ok_or_else(|| format!("{} is not in the deck", q(name)))?;
            if e.size > cap {
                return Err(format!("{} is over {cap} bytes", q(name)));
            }
            z.read(&self.0, name)
        }
    }

    /// A corpus deck (`tests/fixtures/timing/decks/<name>.pptx`).
    pub fn corpus(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/tests/fixtures/timing/decks/{name}.pptx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    /// The edited package as a deck file: untouched parts copied as stored
    /// in `original`, changed and new ones deflated; `files` gives the
    /// bytes of a streamed part by its path.
    pub fn written(original: &[u8], pkg: &Pkg, files: &dyn Fn(&Bytes) -> Vec<u8>) -> Vec<u8> {
        let original = &original.to_vec();
        let z = zip::Zip::open(original).unwrap();
        let c = pkg.changes();
        let mut w = zip::Writer::new();
        let get = |b: &Bytes| match b {
            Bytes::Mem(v) => v.clone(),
            other => files(other),
        };
        for e in &z.entries {
            if c.removed.contains(&e.name) {
                continue;
            }
            if let Some((_, b)) = c.replaced.iter().find(|(n, _)| *n == e.name) {
                w.deflated(&e.name, &get(b)).unwrap();
            } else {
                let raw = z.raw(original, &e.name, u64::MAX).unwrap();
                w.raw(&e.name, &raw).unwrap();
            }
        }
        for (name, b) in &c.added {
            w.deflated(name, &get(b)).unwrap();
        }
        w.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::*;
    use super::*;
    use chimaera_plugin_api::serde_json::json;

    fn keys_refused(op: Value) -> String {
        match check_keys(&op) {
            Err(Fail::Bad(s)) => s,
            other => panic!("{op}: expected Bad, got {other:?}"),
        }
    }

    #[test]
    fn every_operation_refuses_a_key_it_does_not_take() {
        // R8: `"colour"` (and any key no operation reads) was ignored.
        let e = check_ops(
            &json!([{"op": "set_text", "shape": "258/3", "text": "A", "colour": "accent1"}]),
        )
        .unwrap_err();
        assert_eq!(
            e,
            "operation 1: set_text has no \"colour\": its keys are op, shape, name, cid, text, para, insert, from, cell, bullets, level, align, bold, italic, underline, size, color, line_spacing, space_before, space_after; did you mean \"color\"?"
        );
        let names: Vec<&str> = OP_KEYS.iter().map(|(n, _)| *n).collect();
        let mut want: Vec<&str> = OPS.to_vec();
        want.push("create");
        assert_eq!(names.len(), want.len());
        for n in &want {
            assert!(names.contains(n), "{n} has no row");
        }
        for (name, _) in OP_KEYS {
            let e = keys_refused(json!({"op": name, "zzz": 1}));
            assert!(
                e.starts_with(&format!("{name} has no \"zzz\": its keys are op, ")),
                "{e}"
            );
            assert!(!e.contains("did you mean"), "{e}");
            // Every key of its row passes.
            let mut all = json!({});
            for k in op_keys(name).unwrap() {
                all[k] = json!(name);
            }
            check_keys(&all).unwrap();
        }
        // A transposition, a dropped and an added letter.
        assert!(
            keys_refused(json!({"op": "set_box", "shape": "1/2", "rto": 3}))
                .ends_with("did you mean \"rot\"?")
        );
        assert!(
            keys_refused(json!({"op": "add_slide", "layout": "x", "tile": "T"}))
                .ends_with("did you mean \"title\"?")
        );
        assert!(
            keys_refused(json!({"op": "morph_from", "slide": 1, "pairs": [2]}))
                .ends_with("did you mean \"pair\"?")
        );
        // `set_text_now` rewrites a set_text with `para` and `insert`: keys
        // it takes.
        let keys = op_keys("set_text").unwrap();
        assert!(keys.contains(&"para") && keys.contains(&"insert"));
        // `dry_run` and `undo` are the tool's, not an operation's.
        assert!(
            keys_refused(json!({"op": "delete_slide", "slide": 1, "dry_run": true}))
                .starts_with("delete_slide has no \"dry_run\"")
        );
    }

    #[test]
    fn objects_inside_an_operation_refuse_unknown_keys() {
        let e = keys_refused(
            json!({"op": "set_text", "shape": "1/2", "text": [{"text": "A", "bolt": true}]}),
        );
        assert_eq!(e, "set_text's text: a paragraph object has no \"bolt\": its keys are text, level, bullets, align, bold, italic, underline, size, color, line_spacing, space_before, space_after; did you mean \"bold\"?");
        let e = keys_refused(
            json!({"op": "add_slide", "layout": "x", "texts": {"1": [{"text": "A", "levle": 1}]}}),
        );
        assert!(
            e.starts_with("add_slide's texts: a paragraph object has no \"levle\""),
            "{e}"
        );
        assert!(e.ends_with("did you mean \"level\"?"), "{e}");
        // Notes take no formatting: a bold there was silently dropped.
        let e = keys_refused(
            json!({"op": "set_notes", "slide": 1, "text": [{"text": "A", "bold": true}]}),
        );
        assert_eq!(
            e,
            "set_notes's text: a paragraph object has no \"bold\": its keys are text, level"
        );
        let e = keys_refused(
            json!({"op": "add_slide", "layout": "x", "notes": [{"text": "A", "size": 9}]}),
        );
        assert!(
            e.starts_with("add_slide's notes: a paragraph object has no \"size\""),
            "{e}"
        );
        let e = keys_refused(
            json!({"op": "add_text", "slide": 1, "text": "A", "box": {"x": 1, "y": 1, "w": 2, "height": 1}}),
        );
        assert_eq!(
            e,
            "add_text's box has no \"height\": its keys are x, y, w, h"
        );
        let e = keys_refused(
            json!({"op": "add_picture", "slide": 1, "file": "a.png", "box": {"x": 1, "y": 1, "w": 2, "hh": 1}}),
        );
        assert!(e.ends_with("did you mean \"h\"?"), "{e}");
        check_keys(&json!({"op": "add_slide", "layout": "x", "title": [{"text": "T", "bold": true, "level": 0}],
            "body": ["a", {"text": "b", "bullets": "•"}], "texts": {"13": "c"}, "notes": [{"text": "n", "level": 1}]}))
        .unwrap();
        // A key past KEY_SAID_MAX is quoted cut and given no guess.
        let mut op = json!({"op": "rename", "shape": "1/2", "to": "x"});
        op["c".repeat(200).as_str()] = json!(1);
        let e = keys_refused(op);
        assert!(!e.contains("did you mean") && e.len() < 400, "{e}");
    }

    #[test]
    fn one_edit_is_one_character_or_one_swap() {
        for (a, b) in [
            ("colour", "color"),
            ("color", "colour"),
            ("colr", "color"),
            ("cloor", "color"),
            ("colos", "color"),
            ("x", "w"),
            ("pra", "para"),
        ] {
            assert!(one_edit(a, b), "{a} {b}");
        }
        for (a, b) in [
            ("color", "color"),
            ("clr", "color"),
            ("ocolr", "color"),
            ("abc", "xyz"),
            ("", "ab"),
            ("text", "next1"),
        ] {
            assert!(!one_edit(a, b), "{a} {b}");
        }
    }

    #[test]
    fn splices_apply_in_order_and_refuse_overlap() {
        let s = splice(
            "abcdef",
            vec![
                Splice::new(4..5, "E"),
                Splice::insert(0, "<"),
                Splice::new(1..2, ""),
            ],
        )
        .unwrap();
        assert_eq!(s, "<acdEf");
        assert!(splice("abc", vec![Splice::new(0..2, ""), Splice::new(1..3, "")]).is_err());
        assert!(splice("é", vec![Splice::new(1..2, "")]).is_err());
    }

    #[test]
    fn attributes_are_set_in_place_added_and_dropped() {
        let xml2 = r#"<a x="1" y='2'><b/></a>"#;
        let doc = Document::parse(xml2).unwrap();
        let a = doc.root_element();
        assert_eq!(&xml2[attr_span(xml2, a, "y").unwrap()], "2");
        let set = splice(xml2, vec![set_attr(xml2, a, "x", "<9>")]).unwrap();
        assert_eq!(set, r#"<a x="&lt;9&gt;" y='2'><b/></a>"#);
        let add = splice(xml2, vec![set_attr(xml2, a, "z", "3")]).unwrap();
        assert_eq!(add, r#"<a x="1" y='2' z="3"><b/></a>"#);
        let b = a.first_element_child().unwrap();
        let add = splice(xml2, vec![set_attr(xml2, b, "k", "v")]).unwrap();
        assert_eq!(add, r#"<a x="1" y='2'><b k="v"/></a>"#);
        let gone = splice(xml2, vec![drop_attr(xml2, a, "y").unwrap()]).unwrap();
        assert_eq!(gone, r#"<a x="1"><b/></a>"#);

        // Spaces around `=`, single quotes, an entity, a prefixed name.
        let xml = r#"<a xmlns:ns="u" x="1" ns:id = 'q&amp;' ><b/></a>"#;
        let doc = Document::parse(xml).unwrap();
        let a = doc.root_element();
        assert_eq!(a.attribute(("u", "id")), Some("q&"));
        assert_eq!(&xml[attr_span(xml, a, "ns:id").unwrap()], "q&amp;");
        assert_eq!(&xml[attr_span(xml, a, "x").unwrap()], "1");
        assert!(attr_span(xml, a, "id").is_none());
        let set = splice(xml, vec![set_attr(xml, a, "ns:id", "r&s")]).unwrap();
        assert_eq!(set, r#"<a xmlns:ns="u" x="1" ns:id = 'r&amp;s' ><b/></a>"#);
        assert_eq!(
            Document::parse(&set)
                .unwrap()
                .root_element()
                .attribute(("u", "id")),
            Some("r&s")
        );
        let add = splice(xml, vec![set_attr(xml, a, "z", "3")]).unwrap();
        // Added at the tag's end, after the space written there.
        assert_eq!(
            add,
            r#"<a xmlns:ns="u" x="1" ns:id = 'q&amp;'  z="3"><b/></a>"#
        );
        let gone = splice(xml, vec![drop_attr(xml, a, "ns:id").unwrap()]).unwrap();
        assert_eq!(gone, r#"<a xmlns:ns="u" x="1" ><b/></a>"#);
        Document::parse(&gone).unwrap();

        // A value holding `>` (and `/>`): the tag doesn't end there.
        let xml = r#"<a v="1>2/>" w='x>' k="0"/>"#;
        let doc = Document::parse(xml).unwrap();
        let a = doc.root_element();
        assert_eq!(start_tag(xml, a), 0..xml.len());
        assert_eq!(&xml[attr_span(xml, a, "w").unwrap()], "x>");
        assert_eq!(&xml[attr_span(xml, a, "k").unwrap()], "0");
        let set = splice(xml, vec![set_attr(xml, a, "k", "1")]).unwrap();
        assert_eq!(set, r#"<a v="1>2/>" w='x>' k="1"/>"#);
        let add = splice(xml, vec![set_attr(xml, a, "n", "2")]).unwrap();
        assert_eq!(add, r#"<a v="1>2/>" w='x>' k="0" n="2"/>"#);
        let gone = splice(xml, vec![drop_attr(xml, a, "w").unwrap()]).unwrap();
        assert_eq!(gone, r#"<a v="1>2/>" k="0"/>"#);
        let gone = splice(xml, vec![drop_attr(xml, a, "v").unwrap()]).unwrap();
        assert_eq!(gone, r#"<a w='x>' k="0"/>"#);
    }

    #[test]
    fn a_package_knows_its_slides_shapes_and_changes() {
        let bytes = corpus("paragraphs");
        let mut pkg = pkg_of(&bytes);
        let slides = slide_list(&pkg).unwrap();
        let deck = pkg.deck().unwrap();
        assert_eq!(slides.len(), deck.slides.len());
        for (a, b) in slides.iter().zip(&deck.slides) {
            assert_eq!((a.id, a.pos, &a.part), (b.id, b.n, &b.part));
            let xml = pkg.text(&a.part).unwrap();
            let ids: Vec<u32> = shapes_at(&a.part, xml)
                .unwrap()
                .iter()
                .map(|s| s.id)
                .collect();
            let model: Vec<u32> = b.shapes.iter().map(|s| s.id).collect();
            assert_eq!(ids, model, "slide {}", a.id);
        }
        assert!(pkg.changes().is_empty());
        // A relationship, a content type, a new part: three changes, and
        // the written deck reads back.
        let part = slides[0].part.clone();
        pkg.add("ppt/media/zz1.png", Bytes::Mem(vec![1, 2, 3]))
            .unwrap();
        let rid = add_rel(
            &mut pkg,
            &part,
            &format!("{REL_BASE}image"),
            "ppt/media/zz1.png",
        )
        .unwrap();
        assert!(rels(&pkg, &part)
            .unwrap()
            .iter()
            .any(|r| r.id == rid && r.target == "../media/zz1.png"));
        ensure_default(&mut pkg, "png", "image/png").unwrap();
        ensure_override(&mut pkg, "ppt/slides/slide99.xml", "application/x").unwrap();
        drop_override(&mut pkg, "ppt/slides/slide99.xml").unwrap();
        let c = pkg.changes();
        assert_eq!(c.added.len(), 1);
        assert!(c.replaced.iter().any(|(n, _)| *n == pptx::rels_name(&part)));
        assert!(pkg.add("PPT/media/ZZ1.png", Bytes::Mem(vec![])).is_err());
        assert_eq!(pkg.free_name("ppt/media/zz", ".png"), "ppt/media/zz2.png");
        let out = written(&bytes, &pkg, &|_| Vec::new());
        let z = zip::Zip::open(&out).unwrap();
        assert_eq!(
            pptx::read(&z, &out).unwrap().slides.len(),
            deck.slides.len()
        );
        drop_rel(&mut pkg, &part, &rid).unwrap();
        assert!(rels(&pkg, &part).unwrap().iter().all(|r| r.id != rid));
    }
}

#[cfg(test)]
mod accept;

#[cfg(test)]
mod guard_tests;
