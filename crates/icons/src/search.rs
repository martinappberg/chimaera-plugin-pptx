//! Offline search over prepared indexes, a line-by-line port of
//! `icons/search.py` held to `icons/tests/search_vectors.json`.
//!
//! Ranking is one integer comparator, best first: missed query words, worst
//! tier (0 exact name, 1 name, 2 tag, 3 synonym, 4 fuzzy), partial matches,
//! default style, coverage of the name's letters (compared by
//! cross-multiplication, never by division), id length, then (across packs)
//! set id, then id. Within one set this is exactly the Python order.
//!
//! Costs, with Q query words (at most 8, from at most 200 query bytes), N
//! icons and W words per icon: the exact pass is O(N·Q·W) string compares.
//! The fuzzy pass runs only when full hits do not fill the list; it compares
//! each query word against the vocabulary words with the same first letter
//! (a sorted range, found by binary search), each distance bounded by the
//! length gap and stopped at the first row over the budget (at most 2 edits),
//! so O(Q·V_letter·L·2) for word length L; then one more O(N·Q·W) pass.
//! Results are sorted once (O(N log N)) and cut to at most 24 hits.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde::de::{Deserializer, MapAccess, Visitor};
use serde::Deserialize;

use crate::pack::Index;
use crate::words::{distance, fuzzy_budget, singular, tokens, words};

/// Query bytes read; the rest is ignored.
pub const QUERY_MAX_BYTES: usize = 200;
/// Query words kept after folding, stopwords and repeats.
pub const QUERY_WORDS_MAX: usize = 8;
/// The most hits one search returns.
pub const LIMIT_MAX: usize = 24;

const EXACT: u8 = 0;
const NAME: u8 = 1;
const TAG: u8 = 2;
const SYNONYM: u8 = 3;
const FUZZY: u8 = 4;
const TIER_NAMES: [&str; 5] = ["exact name", "name", "tag", "synonym", "fuzzy"];

// A name prefix needs 2 letters, a tag or alias prefix 3: "ar" may mean
// arrow, but a 2-letter tag prefix matches half the set.
const NAME_PREFIX_MIN: usize = 2;
const OTHER_PREFIX_MIN: usize = 3;

const STOP: [&str; 10] = [
    "a", "an", "the", "of", "for", "and", "with", "icon", "icons", "symbol",
];

const SHARED_SYNONYMS: &str = include_str!("../../../icons/synonyms.json");
const SYNONYM_KEYS_MAX: usize = 4096;

/// The tier's name: "exact name", "name", "tag", "synonym" or "fuzzy".
pub fn tier_name(tier: u8) -> &'static str {
    TIER_NAMES.get(tier as usize).copied().unwrap_or("fuzzy")
}

/// The shared synonym table, folded: query word to the words icon sets use instead, in file order.
#[derive(Debug, Clone, Default)]
pub struct Synonyms {
    map: HashMap<String, Vec<String>>,
}

impl Synonyms {
    /// The table built into the plugin (`icons/synonyms.json`).
    pub fn shared() -> Result<Synonyms, String> {
        Synonyms::parse(SHARED_SYNONYMS.as_bytes())
    }

    /// No synonyms.
    pub fn empty() -> Synonyms {
        Synonyms::default()
    }

    /// Parses a synonyms file (`{"words": {word: [targets]}}`), keeping its order.
    pub fn parse(bytes: &[u8]) -> Result<Synonyms, String> {
        #[derive(Deserialize)]
        struct File {
            words: Ordered,
        }
        let file: File = serde_json::from_slice(bytes)
            .map_err(|e| format!("the synonym table is not valid: {e}"))?;
        Ok(Synonyms::from_pairs(file.words.0))
    }

    /// The table from (word, targets) pairs, folded the way search.py's `Prepared` folds it.
    pub fn from_pairs<K: AsRef<str>, T: AsRef<str>>(
        pairs: impl IntoIterator<Item = (K, Vec<T>)>,
    ) -> Synonyms {
        let mut map: HashMap<String, Vec<String>> = HashMap::new();
        for (key, targets) in pairs {
            let k = singular(key.as_ref());
            let alts = map.entry(k.clone()).or_default();
            for t in targets {
                for w in words(t.as_ref()) {
                    if w != k && !alts.contains(&w) {
                        alts.push(w);
                    }
                }
            }
        }
        Synonyms { map }
    }

    fn get(&self, w: &str) -> &[String] {
        self.map.get(w).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// A JSON object read in file order (serde_json's map is sorted without `preserve_order`).
struct Ordered(Vec<(String, Vec<String>)>);

impl<'de> Deserialize<'de> for Ordered {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Ordered;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object of word lists")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Ordered, A::Error> {
                let mut out: Vec<(String, Vec<String>)> = Vec::new();
                while let Some((k, v)) = m.next_entry::<String, Vec<String>>()? {
                    if out.len() >= SYNONYM_KEYS_MAX {
                        return Err(serde::de::Error::custom("too many words"));
                    }
                    // A repeated key keeps its first place and its last value, as Python's json does.
                    match out.iter_mut().find(|(x, _)| *x == k) {
                        Some(slot) => slot.1 = v,
                        None => out.push((k, v)),
                    }
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(V)
    }
}

struct Icon {
    name: String,
    name_words: Vec<String>,
    name_chars: u64,
    tags: Vec<String>,
    aliases: Vec<String>,
    default_style: u8,
    licence: String,
    spdx: String,
}

/// An index ready for queries: words split once, and the sorted vocabulary the fuzzy pass reads.
pub struct Prepared {
    index: Index,
    icons: Vec<Icon>,
    vocab: Vec<String>,
    synonyms: Synonyms,
}

impl Prepared {
    /// Splits every icon's name, tags and aliases into folded words; O(index size).
    pub fn new(index: Index, synonyms: &Synonyms) -> Prepared {
        let mut vocab: HashSet<String> = HashSet::new();
        let icons: Vec<Icon> = index
            .icons
            .iter()
            .map(|e| {
                let name = e.display_name();
                let name_words = words(&name);
                let name_chars = name_words
                    .iter()
                    .map(|w| w.len() as u64)
                    .sum::<u64>()
                    .max(1);
                let tags = sorted_words(e.tags.iter().map(String::as_str));
                // With a display name, the id's words still find the icon, as
                // aliases: Health Icons' "war" is titled "Tank".
                let id_alias = e.name.as_ref().map(|_| e.id.as_str());
                let aliases = sorted_words(e.aliases.iter().map(String::as_str).chain(id_alias));
                let mask = e.mask.unwrap_or(index.default_mask);
                let default_style = u8::from(!index.styles.is_empty() && mask & 1 == 0);
                let licence = index.licence_of(e).to_string();
                let spdx = index.spdx_of(e).to_string();
                for w in name_words.iter().chain(&tags).chain(&aliases) {
                    if !vocab.contains(w) {
                        vocab.insert(w.clone());
                    }
                }
                Icon {
                    name,
                    name_words,
                    name_chars,
                    tags,
                    aliases,
                    default_style,
                    // Folded as the query's keys are, and as `icons/search.py`
                    // folds both (`str.lower`), not just ASCII.
                    licence: licence.to_lowercase(),
                    spdx: spdx.to_lowercase(),
                }
            })
            .collect();
        let mut vocab: Vec<String> = vocab.into_iter().collect();
        vocab.sort_unstable();
        Prepared {
            index,
            icons,
            vocab,
            synonyms: synonyms.clone(),
        }
    }

    /// The index this was prepared from.
    pub fn index(&self) -> &Index {
        &self.index
    }

    /// Vocabulary words starting with this word's first letter.
    fn same_letter(&self, w: &str) -> &[String] {
        let Some(&first) = w.as_bytes().first() else {
            return &[];
        };
        let lo = self
            .vocab
            .partition_point(|v| v.as_bytes().first() < Some(&first));
        let hi = self
            .vocab
            .partition_point(|v| v.as_bytes().first() <= Some(&first));
        &self.vocab[lo..hi]
    }
}

fn sorted_words<'a>(texts: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut out: Vec<String> = texts.flat_map(words).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Position of the pack in the slice given to `search_all` (0 for `search`).
    pub pack: usize,
    pub set: String,
    pub id: String,
    /// Display name.
    pub name: String,
    /// 0 exact name, 1 name, 2 tag, 3 synonym, 4 fuzzy.
    pub tier: u8,
    /// The folded query words this icon does not match, in query order.
    pub missed: Vec<String>,
    /// Why it matched, word by word, in plain words.
    pub reason: String,
    /// The styles the icon has, the set's default first; empty for a set without styles.
    pub styles: Vec<String>,
    /// Licence key, and its SPDX id.
    pub licence: String,
    pub spdx: String,
    /// Position of the entry in the pack's `Index::icons`, for its credit line and SVG path.
    pub entry: usize,
}

/// The ranked hits for `query` in one prepared index: at most `limit`, and
/// at most 24; none for a limit of 0, as in `icons/search.py`.
///
/// licences: None for all, else licence keys or SPDX ids (case-insensitive).
pub fn search(
    index: &Prepared,
    query: &str,
    limit: usize,
    licences: Option<&[String]>,
) -> Vec<Hit> {
    search_all(&[index], query, limit, licences)
}

/// The ranked hits for `query` across several packs, merged with the same comparator.
///
/// The fuzzy pass runs in every pack when the full hits of all packs together
/// do not fill the list, so a fuzzy hit never displaces an exact one elsewhere.
pub fn search_all(
    packs: &[&Prepared],
    query: &str,
    limit: usize,
    licences: Option<&[String]>,
) -> Vec<Hit> {
    let limit = limit.min(LIMIT_MAX);
    let q = query_words(query);
    if q.is_empty() || limit == 0 {
        return Vec::new();
    }
    let allowed: Option<Vec<String>> =
        licences.map(|l| l.iter().map(|x| x.to_lowercase()).collect());
    let ok = |icon: &Icon| match &allowed {
        None => true,
        Some(a) => a.contains(&icon.licence) || a.contains(&icon.spdx),
    };

    let run = |fuzzy: Option<&[Vec<HashSet<&str>>]>| -> Vec<Scored> {
        let mut found = Vec::new();
        for (p, prep) in packs.iter().enumerate() {
            let alts: Vec<&[String]> = q.iter().map(|w| prep.synonyms.get(w)).collect();
            let fz = fuzzy.map(|f| f[p].as_slice());
            for (k, icon) in prep.icons.iter().enumerate() {
                if !ok(icon) {
                    continue;
                }
                if let Some(s) = score(icon, &q, &alts, fz) {
                    found.push(Scored {
                        pack: p,
                        icon: k,
                        ..s
                    });
                }
            }
        }
        found
    };

    let mut found = run(None);
    let full = found.iter().filter(|s| s.missed == 0).count();
    if full < limit {
        let fuzzy: Vec<Vec<HashSet<&str>>> = packs
            .iter()
            .map(|prep| {
                q.iter()
                    .map(|w| {
                        let cap = fuzzy_budget(w);
                        let mut near = HashSet::new();
                        if cap > 0 {
                            // Same first letter: typos rarely hit it, and without
                            // this rule "mouse" finds every "house".
                            for v in prep.same_letter(w) {
                                if v != w && distance(w, v, cap) <= cap {
                                    near.insert(v.as_str());
                                }
                            }
                        }
                        near
                    })
                    .collect()
            })
            .collect();
        if fuzzy.iter().flatten().any(|s| !s.is_empty()) {
            found = run(Some(fuzzy.as_slice()));
        }
        found.sort_by(|a, b| compare(packs, a, b));
        found.truncate(limit);
        return found
            .iter()
            .map(|s| {
                hit(
                    packs,
                    &q,
                    &alts_of(packs[s.pack], &q),
                    Some(&fuzzy[s.pack]),
                    s,
                )
            })
            .collect();
    }
    found.sort_by(|a, b| compare(packs, a, b));
    found.truncate(limit);
    found
        .iter()
        .map(|s| hit(packs, &q, &alts_of(packs[s.pack], &q), None, s))
        .collect()
}

fn alts_of<'a>(prep: &'a Prepared, q: &[String]) -> Vec<&'a [String]> {
    q.iter().map(|w| prep.synonyms.get(w)).collect()
}

/// The query's folded words: stopwords dropped unless nothing else is left, repeats once, at most 8.
pub fn query_words(query: &str) -> Vec<String> {
    let bytes = query.as_bytes();
    let bytes = &bytes[..bytes.len().min(QUERY_MAX_BYTES)];
    let raw: Vec<String> = tokens(bytes)
        .iter()
        .map(|t| crate::words::spelling(&singular(t)))
        .collect();
    let kept: Vec<&String> = raw.iter().filter(|w| !STOP.contains(&w.as_str())).collect();
    let kept = if kept.is_empty() {
        raw.iter().collect()
    } else {
        kept
    };
    let mut out: Vec<String> = Vec::new();
    for w in kept {
        if !out.contains(w) {
            out.push(w.clone());
        }
    }
    out.truncate(QUERY_WORDS_MAX);
    out
}

struct Scored {
    pack: usize,
    icon: usize,
    missed: usize,
    tier: u8,
    partial: u32,
    cover: u64,
}

struct Match<'a> {
    tier: u8,
    partial: u32,
    cover: u64,
    why: Why<'a>,
}

enum Why<'a> {
    NameWord(&'a str),
    NamePrefix(&'a str),
    Tag(&'a str),
    TagPrefix(&'a str),
    Alias(&'a str),
    SynonymName(&'a str),
    SynonymTag(&'a str),
    AliasPrefix(&'a str),
    FuzzyName(&'a str),
    FuzzyTag(&'a str),
    FuzzyAlias(&'a str),
}

fn prefix_hit<'a>(word: &str, candidates: &'a [String], minimum: usize) -> Option<&'a str> {
    if word.len() < minimum {
        return None;
    }
    candidates
        .iter()
        .find(|c| c.starts_with(word))
        .map(String::as_str)
}

fn has(list: &[String], w: &str) -> bool {
    list.iter().any(|x| x == w)
}

/// The best match of one query word against one icon, first rule that applies.
fn match_word<'a>(
    icon: &'a Icon,
    q: &str,
    alts: &'a [String],
    fuzzy: Option<&HashSet<&str>>,
) -> Option<Match<'a>> {
    let m = |tier, partial, cover: usize, why| {
        Some(Match {
            tier,
            partial,
            cover: cover as u64,
            why,
        })
    };
    if let Some(w) = icon.name_words.iter().find(|w| *w == q) {
        return m(NAME, 0, q.len(), Why::NameWord(w));
    }
    if let Some(hit) = prefix_hit(q, &icon.name_words, NAME_PREFIX_MIN) {
        return m(NAME, 1, q.len(), Why::NamePrefix(hit));
    }
    if let Some(w) = icon.tags.iter().find(|w| *w == q) {
        return m(TAG, 0, 0, Why::Tag(w));
    }
    if let Some(hit) = prefix_hit(q, &icon.tags, OTHER_PREFIX_MIN) {
        return m(TAG, 1, 0, Why::TagPrefix(hit));
    }
    if let Some(w) = icon.aliases.iter().find(|w| *w == q) {
        return m(SYNONYM, 0, 0, Why::Alias(w));
    }
    for alt in alts {
        if has(&icon.name_words, alt) {
            return m(SYNONYM, 0, alt.len(), Why::SynonymName(alt));
        }
    }
    for alt in alts {
        if has(&icon.tags, alt) || has(&icon.aliases, alt) {
            return m(SYNONYM, 0, 0, Why::SynonymTag(alt));
        }
    }
    if let Some(hit) = prefix_hit(q, &icon.aliases, OTHER_PREFIX_MIN) {
        return m(SYNONYM, 1, 0, Why::AliasPrefix(hit));
    }
    if let Some(fuzzy) = fuzzy.filter(|f| !f.is_empty()) {
        if let Some(w) = icon.name_words.iter().find(|w| fuzzy.contains(w.as_str())) {
            return m(FUZZY, 1, w.len(), Why::FuzzyName(w));
        }
        if let Some(w) = icon.tags.iter().find(|w| fuzzy.contains(w.as_str())) {
            return m(FUZZY, 1, 0, Why::FuzzyTag(w));
        }
        if let Some(w) = icon.aliases.iter().find(|w| fuzzy.contains(w.as_str())) {
            return m(FUZZY, 1, 0, Why::FuzzyAlias(w));
        }
    }
    None
}

fn score(
    icon: &Icon,
    q: &[String],
    alts: &[&[String]],
    fuzzy: Option<&[HashSet<&str>]>,
) -> Option<Scored> {
    let base = Scored {
        pack: 0,
        icon: 0,
        missed: 0,
        tier: EXACT,
        partial: 0,
        cover: 0,
    };
    if icon.name_words == q {
        return Some(Scored {
            cover: icon.name_chars,
            ..base
        });
    }
    let mut s = base;
    for (k, w) in q.iter().enumerate() {
        match match_word(icon, w, alts[k], fuzzy.map(|f| &f[k])) {
            None => s.missed += 1,
            Some(m) => {
                s.tier = s.tier.max(m.tier);
                s.partial += m.partial;
                s.cover += m.cover;
            }
        }
    }
    if s.missed == q.len() {
        return None;
    }
    s.cover = s.cover.min(icon.name_chars);
    Some(s)
}

fn compare(packs: &[&Prepared], a: &Scored, b: &Scored) -> Ordering {
    let (pa, pb) = (packs[a.pack], packs[b.pack]);
    let (ia, ib) = (&pa.icons[a.icon], &pb.icons[b.icon]);
    let (ida, idb) = (&pa.index.icons[a.icon].id, &pb.index.icons[b.icon].id);
    a.missed
        .cmp(&b.missed)
        .then(a.tier.cmp(&b.tier))
        .then(a.partial.cmp(&b.partial))
        .then(ia.default_style.cmp(&ib.default_style))
        // Larger coverage first: a.cover/ia.chars against b.cover/ib.chars.
        .then((b.cover * ia.name_chars).cmp(&(a.cover * ib.name_chars)))
        .then(ida.len().cmp(&idb.len()))
        .then(pa.index.set.cmp(&pb.index.set))
        .then(ida.cmp(idb))
}

/// The hit for a scored icon, with its reason rebuilt word by word (only for the hits returned).
fn hit(
    packs: &[&Prepared],
    q: &[String],
    alts: &[&[String]],
    fuzzy: Option<&[HashSet<&str>]>,
    s: &Scored,
) -> Hit {
    let prep = packs[s.pack];
    let icon = &prep.icons[s.icon];
    let entry = &prep.index.icons[s.icon];
    let mut missed = Vec::new();
    let reason = if icon.name_words == q {
        "exact name".to_string()
    } else {
        let mut parts = Vec::new();
        for (k, w) in q.iter().enumerate() {
            match match_word(icon, w, alts[k], fuzzy.map(|f| &f[k])) {
                None => {
                    missed.push(w.clone());
                    parts.push(format!("no match for '{w}'"));
                }
                Some(m) => parts.push(match m.why {
                    Why::NameWord(x) => format!("name word '{x}'"),
                    Why::NamePrefix(x) => format!("name prefix '{x}'"),
                    Why::Tag(x) => format!("tag '{x}'"),
                    Why::TagPrefix(x) => format!("tag prefix '{x}'"),
                    Why::Alias(x) => format!("alias '{x}'"),
                    Why::SynonymName(x) => format!("synonym '{x}' for '{w}' (name)"),
                    Why::SynonymTag(x) => format!("synonym '{x}' for '{w}' (tag)"),
                    Why::AliasPrefix(x) => format!("alias prefix '{x}'"),
                    Why::FuzzyName(x) => format!("fuzzy '{w}' ~ name word '{x}'"),
                    Why::FuzzyTag(x) => format!("fuzzy '{w}' ~ tag '{x}'"),
                    Why::FuzzyAlias(x) => format!("fuzzy '{w}' ~ alias '{x}'"),
                }),
            }
        }
        parts.join("; ")
    };
    Hit {
        pack: s.pack,
        set: prep.index.set.clone(),
        id: entry.id.clone(),
        name: icon.name.clone(),
        tier: s.tier,
        missed,
        reason,
        styles: prep
            .index
            .styles_of(entry)
            .into_iter()
            .map(String::from)
            .collect(),
        licence: prep.index.licence_of(entry).to_string(),
        spdx: prep.index.spdx_of(entry).to_string(),
        entry: s.icon,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::parse_index;

    fn prep(icons: &str, extra: &str, syn: &[(&str, &[&str])]) -> Prepared {
        let json = format!(
            r#"{{"v":1,"set":"t","ver":"1","l":"a","lic":{{"a":"CC0-1.0","b":"MIT"}},"svg":"svg/{{id}}.svg"{extra},"icons":[{icons}]}}"#
        );
        let json = if extra.is_empty() {
            json
        } else {
            json.replace("svg/{id}.svg", "svg/{style}/{id}.svg")
        };
        let syn = Synonyms::from_pairs(syn.iter().map(|(k, v)| (*k, v.to_vec())));
        Prepared::new(parse_index(json.as_bytes()).unwrap(), &syn)
    }

    fn ids(hits: &[Hit]) -> Vec<&str> {
        hits.iter().map(|h| h.id.as_str()).collect()
    }

    #[test]
    fn tier_order() {
        let p = prep(
            r#"{"i":"aim","s":["target-old"],"b":[1,1]},{"i":"bullseye","t":["target"],"b":[1,1]},{"i":"goal","b":[1,1]},{"i":"target","b":[1,1]},{"i":"target-arrow","b":[1,1]}"#,
            "",
            &[("target", &["goal"])],
        );
        let hits = search(&p, "target", 20, None);
        assert_eq!(
            ids(&hits),
            ["target", "target-arrow", "bullseye", "goal", "aim"]
        );
        assert_eq!(
            hits.iter().map(|h| h.tier).collect::<Vec<_>>(),
            [0, 1, 2, 3, 3]
        );
    }

    #[test]
    fn fuzzy_only_fills() {
        let p = prep(
            r#"{"i":"micro-chip","b":[1,1]},{"i":"microscope","b":[1,1]}"#,
            "",
            &[],
        );
        assert_eq!(ids(&search(&p, "microscpe", 20, None)), ["microscope"]);
        assert_eq!(ids(&search(&p, "micro", 1, None)), ["micro-chip"]);
    }

    #[test]
    fn whole_word_before_prefix_and_coverage() {
        let p = prep(
            r#"{"i":"beaker","t":["lab"],"b":[1,1]},{"i":"tag","t":["label"],"b":[1,1]}"#,
            "",
            &[],
        );
        assert_eq!(ids(&search(&p, "lab", 20, None)), ["beaker", "tag"]);
        let p = prep(
            r#"{"i":"arrow-big","b":[1,1]},{"i":"arrow-on","b":[1,1]},{"i":"arrow-up","b":[1,1]},{"i":"arrow-up-right","b":[1,1]}"#,
            "",
            &[],
        );
        assert_eq!(
            ids(&search(&p, "arrow", 20, None)),
            ["arrow-on", "arrow-up", "arrow-big", "arrow-up-right"]
        );
    }

    #[test]
    fn full_before_partial_and_reasons() {
        let p = prep(
            r#"{"i":"activity","t":["heart rate","pulse"],"b":[1,1]},{"i":"heart","b":[1,1]}"#,
            "",
            &[],
        );
        let hits = search(&p, "heart pulse", 20, None);
        assert_eq!(ids(&hits), ["activity", "heart"]);
        assert_eq!(hits[1].missed, ["pulse"]);
        let p = prep(
            r#"{"i":"dna","t":["helix"],"b":[1,1]}"#,
            "",
            &[("gene", &["dna"])],
        );
        assert!(search(&p, "gene", 20, None)[0]
            .reason
            .contains("synonym 'dna' for 'gene'"));
    }

    #[test]
    fn default_style_first() {
        let p = prep(
            r#"{"i":"cat-a","v":2,"b":[1,1]},{"i":"cat-b","b":[1,1]}"#,
            r#","st":["regular","bold"],"vd":3"#,
            &[],
        );
        let hits = search(&p, "cat", 20, None);
        assert_eq!(ids(&hits), ["cat-b", "cat-a"]);
        assert_eq!(hits[1].styles, ["bold"]);
        assert_eq!(hits[0].styles, ["regular", "bold"]);
    }

    #[test]
    fn licence_filter() {
        let p = prep(
            r#"{"i":"one","b":[1,1]},{"i":"one-more","l":"b","b":[1,1]}"#,
            "",
            &[],
        );
        let f = |l: &[&str]| -> Vec<String> {
            let l: Vec<String> = l.iter().map(|s| s.to_string()).collect();
            search(&p, "one", 20, Some(&l))
                .into_iter()
                .map(|h| h.id)
                .collect()
        };
        assert_eq!(f(&["mit"]), ["one-more"]);
        assert_eq!(f(&["A"]), ["one"]);
        assert!(f(&[]).is_empty());
        // Keys are folded past ASCII on both sides, as Python's str.lower does.
        let json = r#"{"v":1,"set":"t","ver":"1","l":"ÉTALAB","lic":{"ÉTALAB":"Licence-Ouverte-ÉTALAB"},"svg":"svg/{id}.svg","icons":[{"i":"one","b":[1,1]}]}"#;
        let p = Prepared::new(parse_index(json.as_bytes()).unwrap(), &Synonyms::empty());
        let g = |l: &str| search(&p, "one", 20, Some(&[l.to_string()])).len();
        assert_eq!(g("étalab"), 1);
        assert_eq!(g("ÉTALAB"), 1);
        assert_eq!(g("licence-ouverte-étalab"), 1);
    }

    #[test]
    fn bounds() {
        let p = prep(r#"{"i":"a1","b":[1,1]},{"i":"a2","b":[1,1]}"#, "", &[]);
        assert!(
            search(&p, "a1", 0, None).is_empty(),
            "limit 0 finds nothing, as in Python"
        );
        assert_eq!(search(&p, "a1", 1, None).len(), 1);
        assert!(search(&p, "", 20, None).is_empty());
        let long = format!("{} a1", "x ".repeat(100));
        assert!(
            search(&p, &long, 20, None).is_empty(),
            "words past 200 bytes are not read"
        );
        let many = "b c d e f g h i a1";
        assert_eq!(query_words(many).len(), 8);
        assert!(
            search(&p, many, 20, None).is_empty(),
            "the ninth word is dropped"
        );
        assert_eq!(query_words("the mouse icon"), ["mouse"]);
        assert_eq!(query_words("the"), ["the"]);
        assert_eq!(query_words("mice mouse"), ["mouse"]);
    }

    #[test]
    fn packs_merge_by_the_same_comparator() {
        let a = prep(
            r#"{"i":"mouse","b":[1,1]},{"i":"mouse-pointer","b":[1,1]}"#,
            "",
            &[],
        );
        let b = {
            let json = r#"{"v":1,"set":"b","ver":"1","l":"a","lic":{"a":"MIT"},"svg":"svg/{id}.svg","icons":[{"i":"mouse","b":[1,1]},{"i":"rodent","t":["mouse"],"b":[1,1]}]}"#;
            Prepared::new(parse_index(json.as_bytes()).unwrap(), &Synonyms::empty())
        };
        let hits = search_all(&[&a, &b], "mouse", 20, None);
        let got: Vec<(String, String, usize)> = hits
            .iter()
            .map(|h| (h.set.clone(), h.id.clone(), h.pack))
            .collect();
        assert_eq!(
            got,
            [
                ("b".into(), "mouse".into(), 1),
                ("t".into(), "mouse".into(), 0),
                ("t".into(), "mouse-pointer".into(), 0),
                ("b".into(), "rodent".into(), 1),
            ]
        );
        assert_eq!(b.index().icons[hits[3].entry].id, "rodent");
    }

    #[test]
    fn the_shared_table_parses_in_file_order() {
        let s = Synonyms::shared().unwrap();
        assert_eq!(s.get("gene"), ["dna"]);
        assert_eq!(s.get("bacteria"), ["bug", "germ", "microbe"]);
        assert!(Synonyms::parse(b"{\"words\": 3}").is_err());
        assert!(Synonyms::parse(b"[").is_err());
    }
}
