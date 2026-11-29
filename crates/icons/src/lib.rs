//! Icon packs for decks (docs/icon-packs.md): reading a pack through a bounded
//! source, the offline search ported from `icons/search.py`, credit lines, and
//! a numbered contact sheet an agent looks at to choose an icon.
//!
//! A pure library: no host calls and no file system. Everything read from a
//! pack is untrusted, so every parser is capped and returns a plain sentence
//! instead of panicking.

pub mod credit;
pub mod pack;
pub mod search;
pub mod sheet;
pub mod words;

pub use credit::{credit, Credit};
pub use pack::{load, read_svg, Entry, Index, Licence, Pack, PackMeta, PackSource};
pub use search::{search, search_all, tier_name, Hit, Prepared, Synonyms};
pub use sheet::{contact_sheet, Cell};
