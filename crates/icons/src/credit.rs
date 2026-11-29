//! Credit lines (docs/icon-packs.md, "Licences and credit").
//!
//! An icon's line is its index entry's `cr` when present, else its licence's
//! `credit` template rendered the way `render_credit` in `icons/build_pack.py`
//! renders it: the builder stores `cr` only where the two differ, so both
//! sides must render alike. Templates are checked when pack.json is read, so
//! rendering never fails.

use crate::pack::{Entry, Index, PackMeta};

const PLACEHOLDERS: [&str; 6] = ["name", "id", "author", "author_ref", "set", "version"];

/// What the plugin needs to credit one icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credit {
    /// The line to show with the icon.
    pub line: String,
    /// The licence requires the line wherever the icon is used.
    pub required: bool,
    pub licence_spdx: String,
    pub licence_name: String,
    /// The licence requires saying the icon was changed when it is (recoloured, converted).
    pub state_changes: bool,
    /// Adaptations must carry the same licence.
    pub share_alike: bool,
}

/// The credit line and licence terms for one icon of this pack.
pub fn credit(meta: &PackMeta, index: &Index, entry: &Entry) -> Credit {
    let key = index.licence_of(entry);
    let Some(lic) = meta.licence(key) else {
        // Not reachable for a pack that `load` accepted; credit conservatively.
        return Credit {
            line: entry.credit.clone().unwrap_or_else(|| {
                format!(
                    "{} icon: {} {}",
                    entry.display_name(),
                    meta.name,
                    meta.version
                )
            }),
            required: true,
            licence_spdx: index.spdx_of(entry).to_string(),
            licence_name: format!("licence {key}, not described by the pack"),
            state_changes: true,
            share_alike: false,
        };
    };
    let line = match &entry.credit {
        Some(cr) => cr.clone(),
        None => render(&lic.credit, meta, index, entry),
    };
    Credit {
        line,
        required: lic.attribution,
        licence_spdx: lic.spdx.clone(),
        licence_name: lic.name.clone(),
        state_changes: lic.state_changes,
        share_alike: lic.share_alike,
    }
}

/// The template rendered for this icon: `{name}`, `{id}`, `{author}`, `{author_ref}`, `{set}`, `{version}`; `{{` and `}}` are braces.
pub fn render(template: &str, meta: &PackMeta, index: &Index, entry: &Entry) -> String {
    let author = entry.author.as_deref().unwrap_or("");
    let author_ref = match index.authors.get(author) {
        Some(url) if !url.is_empty() => format!("{author} ({url})"),
        _ => author.to_string(),
    };
    let version = meta.upstream_version.as_deref().unwrap_or(&meta.version);
    let name = entry.display_name();
    let mut out = String::with_capacity(template.len() + 32);
    let mut rest = template;
    while let Some(k) = rest.find(['{', '}']) {
        out.push_str(&rest[..k]);
        let tail = &rest[k..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        if let (true, Some(end)) = (tail.starts_with('{'), tail.find('}')) {
            let value = match &tail[1..end] {
                "name" => Some(name.as_str()),
                "id" => Some(entry.id.as_str()),
                "author" => Some(author),
                "author_ref" => Some(author_ref.as_str()),
                "set" => Some(meta.name.as_str()),
                "version" => Some(version),
                _ => None,
            };
            if let Some(v) = value {
                out.push_str(v);
                rest = &tail[end + 1..];
                continue;
            }
        }
        // A lone brace (refused by `check_template`) is kept as written.
        out.push_str(&tail[..1]);
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

/// Checks a credit template the way Python's `str.format` would accept it with only the known placeholders.
pub fn check_template(template: &str) -> Result<(), String> {
    let mut rest = template;
    while let Some(k) = rest.find(['{', '}']) {
        let tail = &rest[k..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('}') {
            return Err("the credit template has an unmatched }".into());
        }
        let Some(end) = tail.find('}') else {
            return Err("the credit template has an unmatched {".into());
        };
        let name = &tail[1..end];
        if !PLACEHOLDERS.contains(&name) {
            return Err(format!(
                "the credit template uses {{{name}}}; only name, id, author, author_ref, set and version are known"
            ));
        }
        rest = &tail[end + 1..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates() {
        assert!(check_template("{name} icon: {set} {version} (CC0)").is_ok());
        assert!(check_template("a {{literal}} brace").is_ok());
        for bad in ["{nope}", "{name", "name}", "{0}", "{name!r}"] {
            assert!(check_template(bad).is_err(), "{bad}");
        }
    }
}
