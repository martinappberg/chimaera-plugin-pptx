//! Link targets `deck_edit` writes: a web address or a mail link, checked
//! here so an agent gets the reason in this tool's words before the host
//! refuses the write. Pure: no package, no host.
//!
//! The host (`package-write`, Chimaera 0.79.0 and later) adds a new
//! external `hyperlink` relationship only for an http or https address or
//! a mail link that holds plain addresses and at most one `subject`, `cc`,
//! `bcc` and `body` of one line (chimaera #435). Everything accepted here
//! is accepted there; where the host's rule is loose (a web address is
//! anything after `http://`), this is stricter: a host name or address, no
//! user name in front of it, printable ASCII, `WEB_MAX` bytes.

use chimaera_plugin_api::serde_json::Value;

use crate::timing;

/// The longest web address written, in bytes.
pub const WEB_MAX: usize = 2048;
/// The longest mail link (the host's own bound).
pub const MAIL_MAX: usize = 1024;
/// Addresses in one mail link, all its lists together (the host takes 32
/// per list).
pub const ADDRESSES_MAX: usize = 32;
/// A target quoted in an answer, in characters.
pub const SHOWN_MAX: usize = 120;

/// What `link` asks for: a target to write, or no link.
#[derive(Debug, Clone, PartialEq)]
pub enum Want {
    To(String),
    None,
}

impl Want {
    /// The target in an answer: quoted, cut at `SHOWN_MAX`.
    pub fn words(&self) -> String {
        match self {
            Want::To(t) => format!("link {}", shown(t)),
            Want::None => "no link".into(),
        }
    }

    /// A mail link (for the hint when an older host refuses one).
    pub fn is_mail(&self) -> bool {
        matches!(self, Want::To(t) if is_mail(t))
    }
}

/// A target as an answer quotes it: escaped, cut at `SHOWN_MAX`.
pub fn shown(t: &str) -> String {
    timing::quote(&crate::read::excerpt(t, SHOWN_MAX))
}

const FORMS: &str = "a web address (\"https://…\"), a mail link ({\"mail\": \"name@host.org\", \"subject\": \"…\"}), or \"none\" to take the link off";

fn bad(why: impl std::fmt::Display) -> String {
    format!("link: {why}. A link is {FORMS}")
}

/// Whether `t` names the `mailto:` scheme (valid or not).
pub fn is_mail(t: &str) -> bool {
    t.get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
}

/// A `link` argument: what to write, or the refusal in words.
pub fn want(v: &Value) -> Result<Want, String> {
    match v {
        Value::String(s) => {
            let t = s.as_str();
            if t.trim().eq_ignore_ascii_case("none") {
                return Ok(Want::None);
            }
            if t.is_empty() {
                return Err(bad("it is empty"));
            }
            if t.trim() != t {
                return Err(bad("it has spaces around it"));
            }
            let low = t.to_ascii_lowercase();
            if low.starts_with("http://") || low.starts_with("https://") {
                web(t).map_err(|w| {
                    bad(format!(
                        "{} is not a web address this tool writes: {w}",
                        shown(t)
                    ))
                })?;
                return Ok(Want::To(t.to_string()));
            }
            if is_mail(t) {
                mail(t).map_err(|w| {
                    format!(
                        "link: {} is not a mail link a write may add: {w}. Give it as {{\"mail\": \"name@host.org\", \"subject\": \"…\"}} and this tool writes it",
                        shown(t)
                    )
                })?;
                return Ok(Want::To(t.to_string()));
            }
            Err(bad(other_words(t)))
        }
        Value::Object(o) => {
            if o.contains_key("slide") {
                return Err(bad(
                    "a link to another slide of the deck is not written by this tool: add it in PowerPoint",
                ));
            }
            if !o.contains_key("mail") {
                return Err(bad("an object names a mail link by \"mail\""));
            }
            if let Some(k) = o
                .keys()
                .find(|k| !matches!(k.as_str(), "mail" | "subject" | "cc" | "bcc" | "body"))
            {
                return Err(bad(format!(
                    "a mail link takes mail, subject, cc, bcc and body, no {}",
                    timing::label(k)
                )));
            }
            build_mail(v).map(Want::To).map_err(bad)
        }
        _ => Err(bad("give a string or a mail object")),
    }
}

/// Why a string that is no web or mail target is refused.
fn other_words(t: &str) -> String {
    let low = t.trim().to_ascii_lowercase();
    let scheme = low.split_once(':').map(|(s, _)| s).filter(|s| {
        !s.is_empty()
            && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    match scheme {
        Some(s) if s.starts_with("ppaction") => {
            "an action (a slide jump, a program, a macro) is not written by this tool: a link to another slide is added in PowerPoint".into()
        }
        Some("file") => "a link to a file is not written: only web and mail links are".into(),
        Some(_) => format!(
            "{} is a link to another program or scheme: only web (http, https) and mail links are written",
            shown(t)
        ),
        None if low.starts_with("www.") => format!(
            "{} has no scheme: write it as \"https://{}\"",
            shown(t),
            crate::read::excerpt(t.trim(), SHOWN_MAX)
        ),
        None if low.starts_with('#') || low.contains("slide") => {
            "a link to another slide of the deck is not written by this tool: add it in PowerPoint".into()
        }
        None => format!(
            "{} is no web address or mail link (a file or a path is not linked)",
            shown(t)
        ),
    }
}

/// A web address this tool writes: `http://` or `https://` (any case), a
/// host (a name of letters, digits, hyphens and dots, or a bracketed IPv6
/// address) with an optional port, no user name or password in front of
/// it, then anything printable; ASCII only, no space, at most `WEB_MAX`
/// bytes (an address with other characters is percent-encoded).
pub fn web(t: &str) -> Result<(), &'static str> {
    if t.len() > WEB_MAX {
        return Err("it is longer than 2,048 bytes");
    }
    if !t.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err("it holds a space, a control character or a character that is not ASCII (percent-encode it)");
    }
    let low = t.to_ascii_lowercase();
    let rest = low
        .strip_prefix("https://")
        .or_else(|| low.strip_prefix("http://"))
        .ok_or("it does not start with http:// or https://")?;
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    if auth.contains('@') {
        return Err("it names a user before the host");
    }
    let (host, port) = match auth.strip_prefix('[') {
        Some(v6) => {
            let (addr, after) = v6
                .split_once(']')
                .ok_or("its host is not a name or an address")?;
            if addr.is_empty()
                || !addr
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
            {
                return Err("its host is not a name or an address");
            }
            match after {
                "" => ("v6", None),
                p => (
                    "v6",
                    Some(
                        p.strip_prefix(':')
                            .ok_or("its host is not a name or an address")?,
                    ),
                ),
            }
        }
        None => match auth.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (auth, None),
        },
    };
    if let Some(p) = port {
        if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err("its port is not a number");
        }
    }
    if host != "v6" {
        let label = |l: &str| {
            !l.is_empty()
                && l.len() <= 63
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        };
        if host.is_empty() || host.len() > 253 || !host.split('.').all(label) {
            return Err("it has no host name");
        }
    }
    Ok(())
}

/// The characters a subject or body may not hold once decoded (the host's
/// list: quote marks and characters a mail program has been tricked with).
const PROSE_REFUSED: &[char] = &['\'', '"', '`', '&', '<', '>', '\\', '|', '$'];

/// The invisible formatting characters the host refuses in a subject or
/// body (bidi, zero-width, fillers, variation selectors, tags).
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}'
        | '\u{13430}'..='\u{1343f}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}'
        | '\u{e0020}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}')
}

/// A line break or control character, however a field holds it.
fn breaks(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// A mail link as the host reads it: `mailto:` in any case; one or more
/// plain addresses; at most a `subject`, `cc`, `bcc` and `body`, each
/// once, each with a value; printable ASCII, every `%` two hex digits, no
/// line break or control character however encoded, no fragment, at most
/// `MAIL_MAX` bytes; a subject or body without the characters the host
/// refuses in one.
pub fn mail(t: &str) -> Result<(), String> {
    if t.len() > MAIL_MAX {
        return Err("it is longer than 1,024 bytes".into());
    }
    if !t.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
        return Err(
            "it holds a space, a control character or a character that is not ASCII".into(),
        );
    }
    if !is_mail(t) {
        return Err("it is not a mailto: link".into());
    }
    let rest = &t[7..];
    if rest.contains('#') {
        return Err("it holds a fragment (#)".into());
    }
    let (to, query) = match rest.split_once('?') {
        Some((to, q)) => (to, Some(q)),
        None => (rest, None),
    };
    let mut n = addresses(&decoded(to)?, "its address")?;
    let mut seen: Vec<String> = Vec::new();
    for field in query.into_iter().flat_map(|q| q.split('&')) {
        let (name, value) = field
            .split_once('=')
            .filter(|(_, v)| !v.is_empty())
            .ok_or("a field of it has no value")?;
        let name = name.to_ascii_lowercase();
        if seen.contains(&name) {
            return Err(format!("it names {name} twice"));
        }
        match name.as_str() {
            "subject" | "body" => prose(&decoded(value)?, &name)?,
            "cc" | "bcc" => n += addresses(&decoded(value)?, &name)?,
            _ => {
                return Err(format!(
                    "it names {}: a mail link may hold subject, cc, bcc and body only",
                    timing::label(&name)
                ))
            }
        }
        if n > ADDRESSES_MAX {
            return Err(format!("it names more than {ADDRESSES_MAX} addresses"));
        }
        seen.push(name);
    }
    Ok(())
}

/// A percent-encoded field decoded: every `%` two hex digits, UTF-8, no
/// line break or control character.
fn decoded(v: &str) -> Result<String, String> {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = |x: Option<&u8>| x.and_then(|x| (*x as char).to_digit(16));
            match (hex(b.get(i + 1)), hex(b.get(i + 2))) {
                (Some(h), Some(l)) => out.push((h * 16 + l) as u8),
                _ => return Err("a % in it is not followed by two hex digits".into()),
            }
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(out).map_err(|_| "it does not decode to UTF-8".to_string())?;
    if text.chars().any(breaks) {
        return Err("it holds a line break or a control character".into());
    }
    Ok(text)
}

/// A subject or body, decoded: none of `PROSE_REFUSED`, no invisible
/// formatting character, no line break.
fn prose(text: &str, what: &str) -> Result<(), String> {
    if let Some(c) = text.chars().find(|c| breaks(*c)) {
        return Err(format!(
            "its {what} holds a line break or a control character (U+{:04X}): a mail link's {what} is one line",
            c as u32
        ));
    }
    if let Some(c) = text.chars().find(|c| PROSE_REFUSED.contains(c)) {
        return Err(format!(
            "its {what} holds {}, which a mail link may not carry (none of ' \" ` & < > \\ | $; write ’ for an apostrophe)",
            timing::quote(&c.to_string())
        ));
    }
    if let Some(c) = text.chars().find(|c| invisible(*c)) {
        return Err(format!(
            "its {what} holds an invisible formatting character (U+{:04X})",
            c as u32
        ));
    }
    Ok(())
}

/// A comma-separated list of plain `name@host.domain` addresses: how many.
fn addresses(list: &str, what: &str) -> Result<usize, String> {
    let mut n = 0;
    for a in list.split(',') {
        n += 1;
        if n > ADDRESSES_MAX {
            return Err(format!("it names more than {ADDRESSES_MAX} addresses"));
        }
        address(a).map_err(|why| format!("{what} {}: {why}", shown(a)))?;
    }
    Ok(n)
}

/// One plain address: a name of 1 to 64 letters, digits and `. _ + -`, an
/// `@`, a host of two or more labels of letters, digits and inner hyphens.
fn address(a: &str) -> Result<(), &'static str> {
    let (name, host) = a
        .split_once('@')
        .ok_or("is not a plain name@host.domain address")?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-');
    if name.is_empty() || name.len() > 64 || !name.chars().all(plain) {
        return Err(
            "is not a plain name@host.domain address (the name: letters, digits and . _ + -)",
        );
    }
    let labels: Vec<&str> = host.split('.').collect();
    let label = |l: &&str| {
        !l.is_empty()
            && l.len() <= 63
            && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    if host.len() > 253 || labels.len() < 2 || !labels.iter().all(label) {
        return Err(
            "is not a plain name@host.domain address (the host: two or more dot-separated labels)",
        );
    }
    Ok(())
}

/// Text percent-encoded as UTF-8: every byte outside `A-Z a-z 0-9 - . _ ~`.
fn encode(text: &str) -> String {
    let mut s = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

/// The addresses of one field (`mail`, `cc`, `bcc`): a string or a list
/// of strings, each checked.
fn address_arg(v: &Value, key: &str) -> Result<Vec<String>, String> {
    let list: Vec<&Value> = match v {
        Value::String(_) => vec![v],
        Value::Array(l) if !l.is_empty() && l.len() <= ADDRESSES_MAX => l.iter().collect(),
        Value::Array(l) if l.len() > ADDRESSES_MAX => {
            return Err(format!("{key}: at most {ADDRESSES_MAX} addresses"))
        }
        _ => {
            return Err(format!(
                "{key}: an address (\"name@host.org\") or a list of them"
            ))
        }
    };
    let mut out = Vec::new();
    for a in list {
        let a = a
            .as_str()
            .ok_or_else(|| format!("{key}: an address (\"name@host.org\") or a list of them"))?
            .trim();
        // One address per string: a list is given as a list.
        address(a).map_err(|why| format!("{key}: {} {why}", shown(a)))?;
        out.push(a.to_string());
    }
    Ok(out)
}

/// A subject or body as given: typographic apostrophes for `'`, and the
/// refusal (with the character) for what the host refuses; a line break
/// is refused, not turned into a space (a mail link's body is one line).
fn prose_arg(v: &Value, key: &str) -> Result<Option<String>, String> {
    let s = match v {
        Value::Null => return Ok(None),
        Value::String(s) => s,
        _ => return Err(format!("{key}: give text")),
    };
    if s.trim().is_empty() {
        return Err(format!("{key}: give text, or leave {key} out"));
    }
    let s = s.replace('\'', "\u{2019}");
    if s.chars()
        .any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
    {
        return Err(format!(
            "{key}: one line: a mail link cannot carry a line break (write it as one line, or shorter)"
        ));
    }
    prose(&s, key)?;
    Ok(Some(s))
}

/// A mail link built from `{"mail", "subject"?, "cc"?, "bcc"?, "body"?}`:
/// the fields named, in that order, nothing else; checked whole by `mail`.
pub fn build_mail(v: &Value) -> Result<String, String> {
    let to = address_arg(&v["mail"], "mail")?;
    let mut fields: Vec<(&str, String)> = Vec::new();
    let mut n = to.len();
    if let Some(s) = prose_arg(&v["subject"], "subject")? {
        fields.push(("subject", encode(&s)));
    }
    for key in ["cc", "bcc"] {
        if !v[key].is_null() {
            let l = address_arg(&v[key], key)?;
            n += l.len();
            fields.push((key, l.join(",")));
        }
    }
    if n > ADDRESSES_MAX {
        return Err(format!(
            "a mail link names at most {ADDRESSES_MAX} addresses in all"
        ));
    }
    if let Some(s) = prose_arg(&v["body"], "body")? {
        fields.push(("body", encode(&s)));
    }
    let mut t = format!("mailto:{}", to.join(","));
    for (i, (k, val)) in fields.iter().enumerate() {
        t.push(if i == 0 { '?' } else { '&' });
        t.push_str(k);
        t.push('=');
        t.push_str(val);
    }
    if t.len() > MAIL_MAX {
        return Err(format!(
            "the mail link would be {} bytes, over {MAIL_MAX}: shorten the subject or body",
            t.len()
        ));
    }
    mail(&t)?;
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chimaera_plugin_api::serde_json::json;

    fn to(v: Value) -> String {
        match want(&v) {
            Ok(Want::To(t)) => t,
            other => panic!("{v}: {other:?}"),
        }
    }

    fn refused(v: Value, why: &str) {
        let e = want(&v).expect_err(&v.to_string());
        assert!(e.contains(why), "{v}: {e}");
    }

    #[test]
    fn web_addresses_are_checked_as_written() {
        for t in [
            "https://example.org",
            "HTTP://Example.org/a/b?c=d&e=f#g",
            "https://sub.example.co.uk:8443/path",
            "http://[2001:db8::1]:80/x",
            "https://example.org/%E2%9C%93",
            "http://localhost/x",
        ] {
            assert_eq!(to(json!(t)), t);
        }
        let long = format!("https://example.org/{}", "a".repeat(WEB_MAX));
        for (t, why) in [
            ("https://", "no host"),
            ("https:///path", "no host"),
            ("https://exa mple.org", "a space"),
            (" https://example.org", "spaces around"),
            ("https://example.org\u{a0}", "spaces around"),
            ("https://example.org/\u{a0}x", "not ASCII"),
            ("https://example.org/\u{e9}", "not ASCII"),
            ("https://user:pw@example.org", "user"),
            ("https://-bad-.org", "no host"),
            ("https://example.org:http", "port"),
            ("https://[zz]/", "address"),
            ("https://example.org\n", "spaces around"),
            ("https://example.org\u{7f}", "control"),
            (long.as_str(), "2,048"),
        ] {
            refused(json!(t), why);
        }
    }

    #[test]
    fn other_targets_are_refused_naming_what_is_written() {
        for (t, why) in [
            ("", "empty"),
            ("file:///etc/passwd", "a file"),
            ("javascript:alert(1)", "another program"),
            ("ftp://example.org", "another program"),
            ("ppaction://hlinksldjump", "an action"),
            ("slide3.xml", "another slide"),
            ("#slide=3", "another slide"),
            ("../secret.docx", "no web address"),
            ("C:\\x.exe", "another program"),
            ("www.example.org", "https://www.example.org"),
        ] {
            refused(json!(t), why);
            refused(json!(t), "A link is a web address");
        }
        refused(json!({"slide": 3}), "another slide");
        refused(json!({"url": "https://x.org"}), "\"mail\"");
        refused(json!(3), "a string");
        refused(json!(["https://x.org"]), "a string");
        assert_eq!(want(&json!("none")).unwrap(), Want::None);
        assert_eq!(want(&json!(" None ")).unwrap(), Want::None);
    }

    #[test]
    fn a_mail_link_is_built_from_its_parts() {
        assert_eq!(to(json!({"mail": "a@example.org"})), "mailto:a@example.org");
        assert_eq!(
            to(
                json!({"mail": ["a@example.org", "b.c+d@mail.example.co.uk"], "subject": "Slides from the talk"})
            ),
            "mailto:a@example.org,b.c+d@mail.example.co.uk?subject=Slides%20from%20the%20talk"
        );
        // Every field, in a fixed order, whatever order they were given.
        assert_eq!(
            to(json!({"body": "See slide 2 ✓", "bcc": "c@example.org", "cc": ["b@example.org"], "subject": "Hi", "mail": "a@example.org"})),
            "mailto:a@example.org?subject=Hi&cc=b@example.org&bcc=c@example.org&body=See%20slide%202%20%E2%9C%93"
        );
        // ' becomes ’; every byte outside A-Z a-z 0-9 - . _ ~ is encoded.
        assert_eq!(
            to(json!({"mail": "a@example.org", "subject": "Martin's slides: part 1 (draft) ~ok_-."})),
            "mailto:a@example.org?subject=Martin%E2%80%99s%20slides%3A%20part%201%20%28draft%29%20~ok_-."
        );
        assert_eq!(
            to(json!({"mail": "a@example.org", "subject": "Café, 50% + more?=#"})),
            "mailto:a@example.org?subject=Caf%C3%A9%2C%2050%25%20%2B%20more%3F%3D%23"
        );
        // Every built link passes the host's rule as this module mirrors it.
        for v in [
            json!({"mail": "a@example.org", "subject": "x", "body": "y"}),
            json!({"mail": "a@example.org", "body": "a, b; c: d = e?"}),
        ] {
            mail(&to(v)).unwrap();
        }
    }

    #[test]
    fn a_mail_object_is_refused_with_the_reason() {
        let many: Vec<String> = (0..=ADDRESSES_MAX)
            .map(|i| format!("a{i}@example.org"))
            .collect();
        let half: Vec<String> = (0..20).map(|i| format!("a{i}@example.org")).collect();
        for (v, why) in [
            (
                json!({"mail": "a@example.org", "body": "one\ntwo"}),
                "one line",
            ),
            (
                json!({"mail": "a@example.org", "body": "one\r\ntwo"}),
                "one line",
            ),
            (
                json!({"mail": "a@example.org", "body": "a\u{2028}b"}),
                "one line",
            ),
            (
                json!({"mail": "a@example.org", "subject": "tab\there"}),
                "control character (U+0009)",
            ),
            (
                json!({"mail": "a@example.org", "subject": "say \"hi\""}),
                "\"\\\"\"",
            ),
            (json!({"mail": "a@example.org", "body": "a & b"}), "\"&\""),
            (json!({"mail": "a@example.org", "body": "<b>"}), "\"<\""),
            (json!({"mail": "a@example.org", "body": "$(id)"}), "\"$\""),
            (json!({"mail": "a@example.org", "body": "a|b"}), "\"|\""),
            (json!({"mail": "a@example.org", "body": "a\\b"}), "\"\\\\\""),
            (json!({"mail": "a@example.org", "body": "`x`"}), "\"`\""),
            (
                json!({"mail": "a@example.org", "subject": "ab\u{202e}cd"}),
                "invisible formatting character (U+202E)",
            ),
            (
                json!({"mail": "a@example.org", "body": "a\u{200b}b"}),
                "U+200B",
            ),
            (json!({"mail": "a@example.org", "subject": ""}), "give text"),
            (json!({"mail": "a@example.org", "subject": 3}), "give text"),
            (
                json!({"mail": "a@example.org", "attach": "/etc/passwd"}),
                "no \"attach\"",
            ),
            (
                json!({"mail": "a@example.org", "to": "b@example.org"}),
                "no \"to\"",
            ),
            (
                json!({"mail": "Martin <a@example.org>"}),
                "plain name@host.domain",
            ),
            (
                json!({"mail": "\"quoted name\"@example.org"}),
                "plain name@host.domain",
            ),
            (json!({"mail": "a@localhost"}), "plain name@host.domain"),
            (
                json!({"mail": "a@-bad-.example.org"}),
                "plain name@host.domain",
            ),
            (json!({"mail": "a@b@example.org"}), "plain name@host.domain"),
            (
                json!({"mail": "a@example.org,b@example.org"}),
                "plain name@host.domain",
            ),
            (
                json!({"mail": "andré@example.org"}),
                "plain name@host.domain",
            ),
            (json!({"mail": ""}), "plain name@host.domain"),
            (json!({"mail": []}), "a list of them"),
            (json!({"mail": many}), "at most 32"),
            (
                json!({"mail": half.clone(), "cc": half}),
                "at most 32 addresses in all",
            ),
            (
                json!({"mail": "a@example.org", "cc": "nope"}),
                "cc: \"nope\"",
            ),
            (
                json!({"mail": "a@example.org", "body": "x".repeat(MAIL_MAX)}),
                "over 1024",
            ),
        ] {
            refused(v, why);
        }
    }

    /// The host's own cases (chimaera #435's tests): every one it accepts
    /// passes here, every one it refuses is refused here too.
    #[test]
    fn a_mailto_string_passes_only_when_the_host_takes_it() {
        for t in [
            "mailto:someone@example.org",
            "MAILTO:Some.One+tag@mail.example.org",
            "mailto:a@example.org,b_c@example.co.uk",
            "mailto:a@example.org?subject=Slides%20from%20the%20talk",
            "mailto:a@example.org?subject=Hi&cc=b@example.org&bcc=c@example.org&body=See%20slide%202%20%E2%9C%93",
            "mailto:a%40example.org?BODY=one%2C%20two",
            "mailto:a@example.org?subject=Martin%E2%80%99s%20slides%3A%20part%201%20(draft)",
        ] {
            mail(t).unwrap_or_else(|w| panic!("{t}: {w}"));
            assert_eq!(to(json!(t)), t);
        }
        let long = format!("mailto:a@example.org?body={}", "x".repeat(MAIL_MAX));
        let many = format!(
            "mailto:{}",
            vec!["a@example.org"; ADDRESSES_MAX + 1].join(",")
        );
        for (t, why) in [
            (
                "mailto:a@example.org?attach=C:%5Csecret.txt",
                "subject, cc, bcc and body only",
            ),
            (
                "mailto:a@example.org?subject=x&ATTACH=/etc/passwd",
                "subject, cc, bcc and body only",
            ),
            (
                "mailto:a@example.org?attachment=/etc/passwd",
                "subject, cc, bcc and body only",
            ),
            (
                "mailto:a@example.org?to=b@example.org",
                "subject, cc, bcc and body only",
            ),
            (
                "mailto:a@example.org?X-Header=1",
                "subject, cc, bcc and body only",
            ),
            ("mailto:a@example.org?subject=a&subject=b", "twice"),
            ("mailto:a@example.org?subject", "no value"),
            ("mailto:a@example.org?subject=", "no value"),
            ("mailto:a@example.org?", "no value"),
            (
                "mailto:a@example.org?subject=x%0D%0ABcc:%20evil@example.org",
                "line break",
            ),
            ("mailto:a@example.org?body=line%0Aline", "line break"),
            ("mailto:a@example.org?body=x%00y", "line break"),
            ("mailto:a@example.org?body=%E2%80%A8", "line break"),
            ("mailto:a@example.org%0A", "line break"),
            ("mailto:a@example.org?body=50%", "two hex digits"),
            ("mailto:a@example.org?body=%ZZ", "two hex digits"),
            ("mailto:a@example.org?body=%FF", "UTF-8"),
            ("mailto:a@example.org#frag", "fragment"),
            ("mailto:a@example.org?body=two words", "a space"),
            ("mailto:a@example.org?body=caf\u{e9}", "not ASCII"),
            ("mailto:a@example.org\u{202e}", "not ASCII"),
            ("mailto:", "plain name@host.domain"),
            ("mailto:?subject=x", "plain name@host.domain"),
            ("mailto:someone", "plain name@host.domain"),
            ("mailto:a@localhost", "plain name@host.domain"),
            ("mailto:a@-bad-.example.org", "plain name@host.domain"),
            ("mailto:a@b@example.org", "plain name@host.domain"),
            (
                "mailto:%22quoted%20name%22@example.org",
                "plain name@host.domain",
            ),
            ("mailto:a@example.org,", "plain name@host.domain"),
            (
                "mailto:a@example.org?cc=not-an-address",
                "plain name@host.domain",
            ),
            (
                "mailto:a@example.org?bcc=b@example.org%2C%3Cc@example.org%3E",
                "plain name@host.domain",
            ),
            ("mailto://a@example.org", "plain name@host.domain"),
            ("mailto:a@example.org/../../x", "plain name@host.domain"),
            (long.as_str(), "longer than"),
            (many.as_str(), "more than 32"),
            ("mailto:a@example.org ", "a space"),
            ("mailto:a@example.org\u{85}", "not ASCII"),
            (
                "mailto:a@example.org?body=x%27%2Cattachment%3D%27file%3A%2F%2F%2Fetc%2Fpasswd",
                "\"'\"",
            ),
            ("mailto:a@example.org?subject=it%27s", "\"'\""),
            ("mailto:a@example.org?subject=%22x%22", "\"\\\"\""),
            (
                "mailto:a@example.org?body=a%26attach%3D%2Fetc%2Fpasswd",
                "\"&\"",
            ),
            ("mailto:a@example.org?body=%3Cimg%20src%3Dx%3E", "\"<\""),
            ("mailto:a@example.org?body=%24(id)", "\"$\""),
            ("mailto:a@example.org?body=a%5Cb", "\"\\\\\""),
            ("mailto:a@example.org?subject=abc%E2%80%AEdef", "invisible"),
            ("mailto:a@example.org?body=a%E2%80%8Bb", "invisible"),
            ("mailto:a@example.org?body=%EF%BB%BFx", "invisible"),
            ("mailto:a@example.org?body=a%EF%B8%8Fb", "invisible"),
            ("mailto:a@example.org?subject=a%E1%A0%8Eb", "invisible"),
        ] {
            let said = mail(t).expect_err(t);
            assert!(said.contains(why), "{t}: {said}");
            if t.trim() == t {
                refused(json!(t), "is not a mail link a write may add");
                refused(json!(t), "{\"mail\"");
            } else {
                refused(json!(t), "spaces around");
            }
        }
        // Spaces around it, or a scheme the host would not take.
        refused(json!(" mailto:a@example.org"), "spaces around");
        refused(json!("xmailto:a@example.org"), "another program");
        refused(json!("mail to:a@example.org"), "no web address");
    }
}
