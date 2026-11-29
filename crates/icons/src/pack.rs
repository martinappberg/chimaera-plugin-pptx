//! Reading a pack: `pack.json`, `index.json` and the SVG files, through the
//! host's bounded read.
//!
//! Every byte is untrusted. Reads are capped before parsing (index 4 MiB,
//! pack.json 1 MiB, an SVG 2 MiB), and the parsed values are held to the same
//! rules as the validator in `icons/pack.py`: at most 64,000 entries, lists of
//! at most 64 strings of at most 200 characters, ids of `[a-z0-9-]`, unknown
//! keys and unknown format versions refused. An icon's file path is built from
//! the index's template and checked to stay under `svg/`, so a crafted index
//! cannot point the host's read anywhere else in the pack.

use std::collections::BTreeMap;

use serde::de::IgnoredAny;
use serde::Deserialize;

/// The largest `index.json` read (the builder and the validator enforce it too).
pub const INDEX_CAP: usize = 4 << 20;
/// The largest `pack.json` read.
pub const META_CAP: usize = 1 << 20;
/// The largest SVG read (the validator's cap for one icon).
pub const SVG_CAP: usize = 2 << 20;
/// The most entries one index may hold.
pub const ENTRIES_MAX: usize = 64_000;
/// The most strings in one tag, alias or category list.
pub const LIST_MAX: usize = 64;
/// The most characters in a tag, alias, category, name, author or credit line.
pub const TEXT_MAX: usize = 200;
/// The most characters in an icon id.
pub const ID_MAX: usize = 64;

const STYLES_MAX: usize = 16;
const URL_MAX: usize = 2048;
const UPSTREAM_PATH_MAX: usize = 512;
const LICENCES_MAX: usize = 64;
const AUTHORS_MAX: usize = 64_000;
// A credit template may carry a copyright notice verbatim (MIT, ISC).
const TEMPLATE_MAX: usize = 2048;
const SVG_PATH: &str = "svg/{id}.svg";
const SVG_STYLE_PATH: &str = "svg/{style}/{id}.svg";

/// One pack's folder as the host exposes it: a bounded read by relative path.
pub trait PackSource {
    /// The file's bytes, or an error when it is missing or longer than `max` bytes.
    fn read(&self, path: &str, max: usize) -> Result<Vec<u8>, String>;
}

/// One entry of the licences table in `pack.json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Licence {
    pub key: String,
    pub spdx: String,
    pub name: String,
    pub url: String,
    /// Path of the full licence text inside the pack, under `LICENSES/`.
    pub text: String,
    /// The licence requires credit when the icon is used.
    pub attribution: bool,
    /// The credit line template: `{name}`, `{id}`, `{author}`, `{author_ref}`, `{set}`, `{version}`.
    pub credit: String,
    pub share_alike: bool,
    pub state_changes: bool,
}

/// What the tools need from `pack.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackMeta {
    pub set: String,
    pub name: String,
    pub version: String,
    /// Upstream's version, which credit lines name; None when pack.json has none.
    pub upstream_version: Option<String>,
    pub home: Option<String>,
    pub source: Option<String>,
    pub svg: String,
    pub licences: Vec<Licence>,
}

impl PackMeta {
    /// The licence with this key, if the table has it.
    pub fn licence(&self, key: &str) -> Option<&Licence> {
        self.licences.iter().find(|l| l.key == key)
    }
}

/// One icon of `index.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    /// Display name, only when it says more than the id.
    pub name: Option<String>,
    pub tags: Vec<String>,
    /// The set's own aliases (`s`).
    pub aliases: Vec<String>,
    pub categories: Vec<String>,
    /// Licence key, only when not the index default.
    pub licence: Option<String>,
    pub author: Option<String>,
    /// Credit line, only when it differs from the licence's template.
    pub credit: Option<String>,
    pub url: Option<String>,
    /// Upstream path, for the `{p}` source template.
    pub upstream_path: Option<String>,
    /// Style mask, only when it differs from the index default.
    pub mask: Option<u32>,
    /// Width and height of the viewBox.
    pub view_box: [f64; 2],
}

impl Entry {
    /// The display name: `n`, else the id with dashes as spaces.
    pub fn display_name(&self) -> String {
        match &self.name {
            Some(n) if !n.is_empty() => n.clone(),
            _ => self.id.replace('-', " "),
        }
    }
}

/// A parsed `index.json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Index {
    pub set: String,
    pub version: String,
    pub default_licence: String,
    /// Licence key to SPDX id.
    pub licences: BTreeMap<String, String>,
    pub svg: String,
    /// Style names, default first; empty for a set without styles.
    pub styles: Vec<String>,
    /// The style mask most icons have (0 without styles).
    pub default_mask: u32,
    pub source: Option<String>,
    /// Author name to URL, for `{author_ref}`.
    pub authors: BTreeMap<String, String>,
    /// Sorted by id, ids unique.
    pub icons: Vec<Entry>,
}

impl Index {
    /// The entry with this id (binary search: ids are sorted).
    pub fn find(&self, id: &str) -> Option<&Entry> {
        self.icons
            .binary_search_by(|e| e.id.as_str().cmp(id))
            .ok()
            .map(|k| &self.icons[k])
    }

    /// The icon's licence key: its own, else the index default.
    pub fn licence_of<'a>(&'a self, e: &'a Entry) -> &'a str {
        e.licence.as_deref().unwrap_or(&self.default_licence)
    }

    /// The SPDX id of the icon's licence ("" when the table lacks the key).
    pub fn spdx_of(&self, e: &Entry) -> &str {
        self.licences
            .get(self.licence_of(e))
            .map(String::as_str)
            .unwrap_or("")
    }

    /// The styles the icon has, the set's default first; empty for a set without styles.
    pub fn styles_of(&self, e: &Entry) -> Vec<&str> {
        let mask = e.mask.unwrap_or(self.default_mask);
        self.styles
            .iter()
            .enumerate()
            .filter(|(k, _)| mask >> k & 1 == 1)
            .map(|(_, s)| s.as_str())
            .collect()
    }

    /// The icon's SVG path inside the pack, in `style` or its first style; checked to stay under `svg/`.
    pub fn svg_path(&self, e: &Entry, style: Option<&str>) -> Result<String, String> {
        let style = if self.styles.is_empty() {
            if let Some(s) = style {
                return Err(format!(
                    "the {} set has no styles, so icon {} has no style {s}",
                    self.set, e.id
                ));
            }
            ""
        } else {
            let has = self.styles_of(e);
            match style {
                Some(s) if has.contains(&s) => s,
                Some(s) => {
                    return Err(format!(
                        "icon {} has no style {s}; it has: {}",
                        e.id,
                        has.join(", ")
                    ))
                }
                None => match has.first() {
                    Some(s) => s,
                    None => return Err(format!("icon {} has no style", e.id)),
                },
            }
        };
        let path = self.svg.replace("{id}", &e.id).replace("{style}", style);
        check_svg_path(&path)?;
        Ok(path)
    }

    /// The icon's upstream page: its own `u`, else the index's template with `{id}` or `{p}`.
    pub fn source_url(&self, e: &Entry) -> Option<String> {
        if let Some(u) = &e.url {
            return Some(u.clone());
        }
        let t = self.source.as_ref()?;
        if t.contains("{p}") {
            let p = e.upstream_path.as_ref()?;
            return Some(t.replace("{p}", p).replace("{id}", &e.id));
        }
        Some(t.replace("{id}", &e.id))
    }
}

/// A pack's metadata and index, checked against each other.
#[derive(Debug, Clone)]
pub struct Pack {
    pub meta: PackMeta,
    pub index: Index,
}

/// Reads and checks `pack.json` and `index.json` from one pack's folder.
pub fn load(src: &dyn PackSource) -> Result<Pack, String> {
    let meta = parse_meta(&bounded(src, "pack.json", META_CAP)?)?;
    let index = parse_index(&bounded(src, "index.json", INDEX_CAP)?)?;
    if index.set != meta.set || index.version != meta.version {
        return Err(format!(
            "the pack is inconsistent: index.json is for {} {} but pack.json says {} {}",
            index.set, index.version, meta.set, meta.version
        ));
    }
    if index.svg != meta.svg {
        return Err(
            "the pack is inconsistent: pack.json and index.json name different SVG paths".into(),
        );
    }
    let same = meta.licences.len() == index.licences.len()
        && meta
            .licences
            .iter()
            .all(|l| index.licences.get(&l.key) == Some(&l.spdx));
    if !same {
        return Err(
            "the pack is inconsistent: index.json's licences differ from pack.json's".into(),
        );
    }
    Ok(Pack { meta, index })
}

/// Reads one icon's SVG text (in `style`, or its default style), capped at 2 MiB and UTF-8 only.
pub fn read_svg(
    src: &dyn PackSource,
    index: &Index,
    e: &Entry,
    style: Option<&str>,
) -> Result<String, String> {
    let path = index.svg_path(e, style)?;
    let bytes = bounded(src, &path, SVG_CAP)?;
    String::from_utf8(bytes).map_err(|_| format!("{path} is not UTF-8 text"))
}

/// Reads a licence's full text from the pack, capped at 1 MiB.
pub fn read_licence_text(src: &dyn PackSource, licence: &Licence) -> Result<String, String> {
    check_licence_path(&licence.text)?;
    let bytes = bounded(src, &licence.text, META_CAP)?;
    String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8 text", licence.text))
}

fn bounded(src: &dyn PackSource, path: &str, max: usize) -> Result<Vec<u8>, String> {
    let bytes = src.read(path, max)?;
    if bytes.len() > max {
        return Err(format!("{path} is larger than {max} bytes"));
    }
    Ok(bytes)
}

// ---- pack.json

#[derive(Deserialize)]
struct RawUpstream {
    #[serde(default)]
    version: Option<String>,
}

#[derive(Deserialize)]
struct RawMeta {
    schema: u32,
    set: String,
    name: String,
    version: String,
    #[serde(default)]
    home: Option<String>,
    #[serde(default)]
    upstream: Option<RawUpstream>,
    svg: String,
    #[serde(default)]
    source: Option<String>,
    licences: Vec<Licence>,
}

/// Parses `pack.json` (at most 1 MiB): set, name, versions and the licences table.
pub fn parse_meta(bytes: &[u8]) -> Result<PackMeta, String> {
    if bytes.len() > META_CAP {
        return Err(format!("pack.json is larger than {META_CAP} bytes"));
    }
    let raw: RawMeta = serde_json::from_slice(bytes)
        .map_err(|e| format!("pack.json is not a valid pack description: {e}"))?;
    if raw.schema != 1 {
        return Err(format!(
            "pack.json has format version {}; this plugin reads version 1",
            raw.schema
        ));
    }
    if !is_icon_id(&raw.set) {
        return Err(
            "pack.json: the set id must be lowercase letters, digits and single dashes".into(),
        );
    }
    if !is_version(&raw.version) {
        return Err(
            "pack.json: the version must be 1 to 64 ASCII letters, digits and . _ - +".into(),
        );
    }
    text(&raw.name, "pack.json: the name")?;
    if let Some(h) = &raw.home {
        https(h, "pack.json: home")?;
    }
    if let Some(s) = &raw.source {
        url_template(s, "pack.json: source")?;
    }
    if raw.svg != SVG_PATH && raw.svg != SVG_STYLE_PATH {
        return Err(format!(
            "pack.json: svg must be {SVG_PATH} or {SVG_STYLE_PATH}"
        ));
    }
    let upstream_version =
        match raw.upstream.and_then(|u| u.version) {
            Some(v) if is_version(&v) => Some(v),
            Some(_) => return Err(
                "pack.json: the upstream version must be 1 to 64 ASCII letters, digits and . _ - +"
                    .into(),
            ),
            None => None,
        };
    if raw.licences.is_empty() || raw.licences.len() > LICENCES_MAX {
        return Err(format!(
            "pack.json: the licences table must hold 1 to {LICENCES_MAX} licences"
        ));
    }
    for (k, l) in raw.licences.iter().enumerate() {
        text(&l.key, "pack.json: a licence key")?;
        if raw.licences[..k].iter().any(|o| o.key == l.key) {
            return Err(format!("pack.json: licence {} appears twice", l.key));
        }
        text(&l.spdx, "pack.json: a licence's SPDX id")?;
        text(&l.name, "pack.json: a licence's name")?;
        https(&l.url, "pack.json: a licence's url")?;
        check_licence_path(&l.text)?;
        if l.credit.chars().count() > TEMPLATE_MAX {
            return Err(format!(
                "pack.json: licence {}: the credit template is longer than {TEMPLATE_MAX} characters",
                l.key
            ));
        }
        crate::credit::check_template(&l.credit)
            .map_err(|e| format!("pack.json: licence {}: {e}", l.key))?;
    }
    Ok(PackMeta {
        set: raw.set,
        name: raw.name,
        version: raw.version,
        upstream_version,
        home: raw.home,
        source: raw.source,
        svg: raw.svg,
        licences: raw.licences,
    })
}

// ---- index.json

#[derive(Deserialize)]
struct RawVersion {
    v: Option<serde_json::Number>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIndex {
    #[allow(dead_code)]
    v: IgnoredAny,
    set: String,
    ver: String,
    l: String,
    lic: BTreeMap<String, String>,
    svg: String,
    #[serde(default)]
    st: Option<Vec<String>>,
    #[serde(default)]
    vd: Option<u32>,
    #[serde(default)]
    u: Option<String>,
    #[serde(default)]
    au: Option<BTreeMap<String, String>>,
    icons: Vec<RawEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    i: String,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    t: Option<Vec<String>>,
    #[serde(default)]
    s: Option<Vec<String>>,
    #[serde(default)]
    c: Option<Vec<String>>,
    #[serde(default)]
    l: Option<String>,
    #[serde(default)]
    a: Option<String>,
    #[serde(default)]
    cr: Option<String>,
    #[serde(default)]
    u: Option<String>,
    #[serde(default)]
    p: Option<String>,
    #[serde(default)]
    v: Option<u32>,
    b: [f64; 2],
}

/// Parses the compact `index.json` (at most 4 MiB, at most 64,000 entries) into an `Index`.
pub fn parse_index(bytes: &[u8]) -> Result<Index, String> {
    if bytes.len() > INDEX_CAP {
        return Err(format!("index.json is larger than {INDEX_CAP} bytes"));
    }
    // The format version first, so a newer index is named as such rather than
    // failing on whatever its new shape is.
    let ver: RawVersion = serde_json::from_slice(bytes)
        .map_err(|e| format!("index.json is not a valid icon index: {e}"))?;
    match ver.v.as_ref().and_then(|n| n.as_u64()) {
        Some(1) => {}
        Some(n) => {
            return Err(format!(
                "index.json has format version {n}; this plugin reads version 1"
            ))
        }
        None => return Err("index.json has no format version (v)".into()),
    }
    let raw: RawIndex = serde_json::from_slice(bytes)
        .map_err(|e| format!("index.json is not a valid icon index: {e}"))?;

    if !is_icon_id(&raw.set) {
        return Err(
            "index.json: the set id must be lowercase letters, digits and single dashes".into(),
        );
    }
    if !is_version(&raw.ver) {
        return Err(
            "index.json: the version must be 1 to 64 ASCII letters, digits and . _ - +".into(),
        );
    }
    if raw.lic.is_empty() || raw.lic.len() > LICENCES_MAX {
        return Err(format!(
            "index.json: lic must map 1 to {LICENCES_MAX} licence keys to SPDX ids"
        ));
    }
    for (k, v) in &raw.lic {
        text(k, "index.json: a licence key")?;
        text(v, "index.json: an SPDX id")?;
    }
    if !raw.lic.contains_key(&raw.l) {
        return Err("index.json: the default licence (l) is not in lic".into());
    }
    let styles = match raw.st {
        None => {
            if raw.svg != SVG_PATH || raw.vd.is_some() {
                return Err(format!(
                    "index.json: without styles, svg must be {SVG_PATH} and vd absent"
                ));
            }
            Vec::new()
        }
        Some(st) => {
            let distinct = st.iter().enumerate().all(|(k, s)| !st[..k].contains(s));
            if !(2..=STYLES_MAX).contains(&st.len())
                || !distinct
                || !st.iter().all(|s| is_icon_id(s))
            {
                return Err(format!(
                    "index.json: st must list 2 to {STYLES_MAX} distinct style names (lowercase letters, digits, dashes)"
                ));
            }
            if raw.svg != SVG_STYLE_PATH {
                return Err(format!(
                    "index.json: with styles, svg must be {SVG_STYLE_PATH}"
                ));
            }
            st
        }
    };
    let all_styles = (1u32 << styles.len()) - 1;
    let default_mask = match (styles.is_empty(), raw.vd) {
        (true, _) => 0,
        (false, Some(vd)) if vd > 0 && vd <= all_styles => vd,
        (false, _) => return Err("index.json: vd must be a mask of the styles in st".into()),
    };
    if let Some(u) = &raw.u {
        url_template(u, "index.json: u")?;
    }
    let authors = raw.au.unwrap_or_default();
    if authors.len() > AUTHORS_MAX {
        return Err(format!(
            "index.json: the author table holds more than {AUTHORS_MAX} names"
        ));
    }
    for (name, url) in &authors {
        if name.chars().count() > TEXT_MAX
            || !(url.starts_with("https://") || url.starts_with("http://"))
            || url.len() > URL_MAX
        {
            return Err("index.json: au must map author names to http(s) URLs".into());
        }
    }
    if raw.icons.is_empty() || raw.icons.len() > ENTRIES_MAX {
        return Err(format!("index.json must hold 1 to {ENTRIES_MAX} icons"));
    }

    let mut icons: Vec<Entry> = Vec::with_capacity(raw.icons.len());
    for e in raw.icons {
        if !is_icon_id(&e.i) {
            return Err(format!(
                "index.json: an icon id is not 1 to {ID_MAX} lowercase letters, digits and single dashes"
            ));
        }
        let id = e.i;
        if let Some(prev) = icons.last() {
            if prev.id >= id {
                return Err(format!(
                    "index.json: icon ids must be unique and sorted ({id} comes after {})",
                    prev.id
                ));
            }
        }
        let at = |what: &str| format!("index.json: icon {id}: {what}");
        if let Some(n) = &e.n {
            text(n, &at("the name"))?;
        }
        for (list, what) in [(&e.t, "tags"), (&e.s, "aliases"), (&e.c, "categories")] {
            if let Some(list) = list {
                text_list(list, &at(what))?;
            }
        }
        if let Some(l) = &e.l {
            if !raw.lic.contains_key(l) || *l == raw.l {
                return Err(at("its licence key is unknown or equals the default"));
            }
        }
        if let Some(a) = &e.a {
            text(a, &at("the author"))?;
        }
        if let Some(cr) = &e.cr {
            text(cr, &at("the credit line"))?;
        }
        if let Some(u) = &e.u {
            https(u, &at("the source URL"))?;
        }
        if let Some(p) = &e.p {
            if p.is_empty() || p.chars().count() > UPSTREAM_PATH_MAX {
                return Err(at("the upstream path must be 1 to 512 characters"));
            }
        }
        if let Some(v) = e.v {
            if styles.is_empty() || v == 0 || v > all_styles || v == default_mask {
                return Err(at(
                    "its style mask (v) must name styles in st and differ from vd",
                ));
            }
        }
        if !e.b.iter().all(|x| x.is_finite() && *x > 0.0) {
            return Err(at("the viewBox size (b) must be two positive numbers"));
        }
        icons.push(Entry {
            id,
            name: e.n,
            tags: e.t.unwrap_or_default(),
            aliases: e.s.unwrap_or_default(),
            categories: e.c.unwrap_or_default(),
            licence: e.l,
            author: e.a,
            credit: e.cr,
            url: e.u,
            upstream_path: e.p,
            mask: e.v,
            view_box: e.b,
        });
    }
    Ok(Index {
        set: raw.set,
        version: raw.ver,
        default_licence: raw.l,
        licences: raw.lic,
        svg: raw.svg,
        styles,
        default_mask,
        source: raw.u,
        authors,
        icons,
    })
}

// ---- checks shared by both files

/// True for an icon id: 1 to 64 of `[a-z0-9]` and single dashes, no dash at either end.
pub fn is_icon_id(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= ID_MAX
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
        && !s.contains("--")
        && b.iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn is_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-' | b'+'))
}

fn text(s: &str, what: &str) -> Result<(), String> {
    if s.trim().is_empty() || s.chars().count() > TEXT_MAX {
        return Err(format!(
            "{what} must be a non-empty text of at most {TEXT_MAX} characters"
        ));
    }
    Ok(())
}

fn text_list(list: &[String], what: &str) -> Result<(), String> {
    if list.is_empty() || list.len() > LIST_MAX {
        return Err(format!("{what} must be a list of 1 to {LIST_MAX} texts"));
    }
    list.iter().try_for_each(|s| text(s, what))
}

fn https(s: &str, what: &str) -> Result<(), String> {
    if !s.starts_with("https://") || s.len() > URL_MAX {
        return Err(format!("{what} must be an https URL"));
    }
    Ok(())
}

fn url_template(s: &str, what: &str) -> Result<(), String> {
    https(s, what)?;
    if !s.contains("{id}") && !s.contains("{p}") {
        return Err(format!("{what} must contain {{id}} or {{p}}"));
    }
    Ok(())
}

/// A relative path of plain parts: no `..`, `.`, empty part, backslash or control character.
fn plain_relative(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.bytes().any(|c| c < 0x20 || c == 0x7f)
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

fn check_svg_path(path: &str) -> Result<(), String> {
    if !plain_relative(path) || !path.starts_with("svg/") || !path.ends_with(".svg") {
        return Err(format!("the icon path {path} is not a file under svg/"));
    }
    Ok(())
}

fn check_licence_path(path: &str) -> Result<(), String> {
    if !plain_relative(path) || !path.starts_with("LICENSES/") {
        return Err(format!(
            "the licence text path {path} is not a file under LICENSES/"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index_json(extra_top: &str, icons: &str) -> String {
        format!(
            r#"{{"v":1,"set":"t","ver":"1","l":"a","lic":{{"a":"CC0-1.0","b":"MIT"}},"svg":"svg/{{id}}.svg"{extra_top},"icons":[{icons}]}}"#
        )
    }

    #[test]
    fn a_plain_index_parses() {
        let ix = parse_index(
            index_json(
                "",
                r#"{"i":"cat","t":["pet"],"b":[24,24]},{"i":"dog","l":"b","b":[24,12.5]}"#,
            )
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(ix.icons.len(), 2);
        assert_eq!(ix.spdx_of(&ix.icons[1]), "MIT");
        assert_eq!(ix.svg_path(&ix.icons[0], None).unwrap(), "svg/cat.svg");
        assert!(ix.svg_path(&ix.icons[0], Some("bold")).is_err());
        assert_eq!(ix.find("dog").unwrap().view_box, [24.0, 12.5]);
        assert!(ix.find("cow").is_none());
    }

    #[test]
    fn malformed_and_hostile_indexes_are_refused_with_a_sentence() {
        let bad = [
            ("not json".to_string(), "not a valid icon index"),
            (r#"{"v":2,"icons":7}"#.to_string(), "format version 2"),
            (r#"{"set":"t"}"#.to_string(), "no format version"),
            (index_json("", r#"{"i":"Cat","b":[1,1]}"#), "icon id"),
            (index_json("", r#"{"i":"../x","b":[1,1]}"#), "icon id"),
            (
                index_json("", r#"{"i":"b","b":[1,1]},{"i":"a","b":[1,1]}"#),
                "sorted",
            ),
            (
                index_json("", r#"{"i":"a","b":[1,1]},{"i":"a","b":[1,1]}"#),
                "sorted",
            ),
            (
                index_json("", r#"{"i":"a","zz":1,"b":[1,1]}"#),
                "unknown field",
            ),
            (index_json("", r#"{"i":"a","b":[0,1]}"#), "viewBox"),
            (index_json("", r#"{"i":"a","b":[1]}"#), "not a valid"),
            (
                index_json("", r#"{"i":"a","l":"a","b":[1,1]}"#),
                "licence key",
            ),
            (
                index_json("", r#"{"i":"a","l":"zz","b":[1,1]}"#),
                "licence key",
            ),
            (index_json("", r#"{"i":"a","t":[],"b":[1,1]}"#), "tags"),
            (index_json("", r#"{"i":"a","t":[" "],"b":[1,1]}"#), "tags"),
            (
                index_json(
                    "",
                    &format!(r#"{{"i":"a","n":"{}","b":[1,1]}}"#, "x".repeat(201)),
                ),
                "name",
            ),
            (index_json("", r#"{"i":"a","v":1,"b":[1,1]}"#), "style mask"),
            (
                index_json(r#","st":["a","b"],"vd":1"#, r#"{"i":"a","b":[1,1]}"#),
                "svg must be",
            ),
            (index_json("", ""), "1 to 64000 icons"),
        ];
        for (json, want) in bad {
            let err = parse_index(json.as_bytes()).unwrap_err();
            assert!(err.contains(want), "{json}: {err}");
        }
        let tags = format!(
            r#"{{"i":"a","t":[{}],"b":[1,1]}}"#,
            vec!["\"x\""; 65].join(",")
        );
        assert!(parse_index(index_json("", &tags).as_bytes()).is_err());
        assert!(parse_index(&vec![b' '; INDEX_CAP + 1])
            .unwrap_err()
            .contains("larger"));
        // deep nesting is an error, not a stack overflow
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        assert!(parse_index(deep.as_bytes()).is_err());
    }

    #[test]
    fn paths_stay_under_svg() {
        for p in ["svg/a.svg", "svg/bold/a-b.svg"] {
            assert!(check_svg_path(p).is_ok(), "{p}");
        }
        for p in [
            "svg/../a.svg",
            "/svg/a.svg",
            "svg//a.svg",
            "LICENSES/a.svg",
            "svg/a.txt",
            "svg\\a.svg",
            "svg/./a.svg",
        ] {
            assert!(check_svg_path(p).is_err(), "{p}");
        }
        assert!(check_licence_path("LICENSES/x.txt").is_ok());
        assert!(check_licence_path("LICENSES/../pack.json").is_err());
    }

    #[test]
    fn ids() {
        for ok in ["a", "a-b", "x9", &"a".repeat(64)] {
            assert!(is_icon_id(ok), "{ok}");
        }
        for bad in ["", "-a", "a-", "a--b", "A", "a_b", "é", &"a".repeat(65)] {
            assert!(!is_icon_id(bad), "{bad}");
        }
    }
}
