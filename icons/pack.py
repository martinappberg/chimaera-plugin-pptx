"""The icon pack format (docs/icon-packs.md): safe archive reading, the SVG check, and the validator.

    python icons/pack.py PACK          # validate a pack zip or folder; prints a summary or the errors

Everything here reads untrusted bytes (an upstream archive, or a pack someone
hands us), so nothing is extracted to disk, member names are checked before
use, every read is capped, and XML is parsed only after any DOCTYPE is gone.
"""

from __future__ import annotations

import hashlib
import json
import stat
import sys
import tarfile
import xml.etree.ElementTree as ET
import zipfile
from dataclasses import dataclass, field
from pathlib import Path

SCHEMA = 1

# The plugin reads index.json whole into a 64 MiB component; one output_read
# returns at most 8 MiB. 1 MiB for 6,000 icons is the design target, 4 MiB the
# hard cap the validator enforces.
INDEX_CAP = 4 << 20
INDEX_TARGET_PER_6000 = 1 << 20

SVG_CAP = 2 << 20  # one icon; a recipe may lower it
SVG_ELEMENTS_CAP = 20_000
SVG_DEPTH_CAP = 64
META_CAP = 256 << 10  # one sidecar JSON
MEMBER_COUNT_CAP = 200_000  # the host unpacker's entry limit
ARCHIVE_TOTAL_CAP = 1 << 30  # bytes read out of one upstream archive

ID_MAX = 64
TEXT_MAX = 200  # a tag, alias, category, author or credit line
LIST_MAX = 64  # tags, aliases or categories on one icon
VERSION_CHARS = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-+")

ICON_KEYS = {"i", "n", "t", "s", "c", "l", "a", "cr", "u", "b"}
INDEX_KEYS = {"v", "set", "ver", "l", "lic", "svg", "u", "icons"}
PACK_KEYS = {
    "schema", "set", "name", "version", "home", "built", "upstream", "index",
    "svg", "source", "counts", "licences", "reader",
}
LICENCE_KEYS = {"key", "spdx", "name", "url", "text", "attribution", "credit", "share_alike", "state_changes"}
SVG_PATH = "svg/{id}.svg"

SVG_NS = "http://www.w3.org/2000/svg"
XLINK_NS = "http://www.w3.org/1999/xlink"
XML_NS = "http://www.w3.org/XML/1998/namespace"
# Inkscape's and Sodipodi's editor data (sodipodi:namedview, inkscape:label):
# never drawn, and their attributes still go through every check below.
EDITOR_NS = {"http://www.inkscape.org/namespaces/inkscape", "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"}

# The SVG elements a static icon may use. Everything else is refused, the icon
# whole rather than repaired, so what ships is what upstream drew: script,
# foreignObject, every animation element (set, animate, animateMotion,
# animateTransform, discard: one can retarget an href), cursor, audio, video,
# iframe, and any element outside the SVG namespace (XHTML <img>, <link>).
SVG_ELEMENTS = {
    "svg", "g", "defs", "symbol", "use", "switch", "a", "view", "title", "desc", "metadata", "style",
    "path", "rect", "circle", "ellipse", "line", "polyline", "polygon",
    "text", "tspan", "textpath",
    "lineargradient", "radialgradient", "stop", "pattern", "clippath", "mask", "marker", "image",
    "filter", "feblend", "fecolormatrix", "fecomponenttransfer", "fecomposite", "feconvolvematrix",
    "fediffuselighting", "fedisplacementmap", "fedistantlight", "fedropshadow", "feflood", "fefunca",
    "fefuncb", "fefuncg", "fefuncr", "fegaussianblur", "feimage", "femerge", "femergenode",
    "femorphology", "feoffset", "fepointlight", "fespecularlighting", "fespotlight", "fetile", "feturbulence",
}


class PackError(Exception):
    """A pack, recipe or archive that must not be used; the message lists every problem."""


class SvgRejected(Exception):
    """One SVG refused; the message is the reason, counted in the build report."""


# --- names and archives ------------------------------------------------------


def check_member_name(name: str) -> str:
    """A relative, normalised path with no '..', or PackError."""
    if not name or "\x00" in name or "\\" in name:
        raise PackError(f"archive member {name!r}: empty, NUL or backslash in name")
    if name.startswith("/") or (len(name) > 1 and name[1] == ":"):
        raise PackError(f"archive member {name!r}: absolute path")
    parts = name.rstrip("/").split("/")
    for p in parts:
        if p in ("", ".", ".."):
            raise PackError(f"archive member {name!r}: '..', '.' or an empty part")
    return name


def is_icon_id(s: str) -> bool:
    if not s or len(s) > ID_MAX or s[0] == "-" or s[-1] == "-" or "--" in s:
        return False
    return all("a" <= c <= "z" or "0" <= c <= "9" or c == "-" for c in s)


def read_archive(path: Path, fmt: str, want, total_cap: int = ARCHIVE_TOTAL_CAP, member_cap: int = SVG_CAP) -> dict[str, bytes]:
    """The members `want(name)` selects, read into memory with caps.

    Every member is checked, wanted or not: a link, device or bad name anywhere
    refuses the whole archive, because an archive that carries one is not the
    plain icon release the recipe pinned.
    """
    out: dict[str, bytes] = {}
    total = 0
    if fmt == "zip":
        with zipfile.ZipFile(path) as zf:
            infos = zf.infolist()
            if len(infos) > MEMBER_COUNT_CAP:
                raise PackError(f"{len(infos)} members, more than {MEMBER_COUNT_CAP}")
            for info in infos:
                check_member_name(info.filename)
                if info.is_dir():
                    continue
                mode = info.external_attr >> 16
                if mode and not stat.S_ISREG(mode):
                    raise PackError(f"archive member {info.filename!r}: not a regular file (mode {mode:o})")
                if info.flag_bits & 0x1:
                    raise PackError(f"archive member {info.filename!r}: encrypted")
                if not want(info.filename):
                    continue
                if info.filename in out:
                    raise PackError(f"archive member {info.filename!r}: appears twice")
                with zf.open(info) as f:
                    data = f.read(member_cap + 1)
                if len(data) > member_cap:
                    raise PackError(f"archive member {info.filename!r}: larger than {member_cap} bytes")
                total += len(data)
                if total > total_cap:
                    raise PackError(f"more than {total_cap} bytes selected from the archive")
                out[info.filename] = data
    elif fmt in ("tar", "tar.gz", "tar.xz"):
        mode = {"tar": "r:", "tar.gz": "r:gz", "tar.xz": "r:xz"}[fmt]
        count = 0
        with tarfile.open(path, mode) as tf:
            for m in tf:
                count += 1
                if count > MEMBER_COUNT_CAP:
                    raise PackError(f"more than {MEMBER_COUNT_CAP} members")
                check_member_name(m.name)
                if m.isdir():
                    continue
                if not m.isreg():
                    raise PackError(f"archive member {m.name!r}: not a regular file")
                if not want(m.name):
                    continue
                if m.name in out:
                    raise PackError(f"archive member {m.name!r}: appears twice")
                if m.size > member_cap:
                    raise PackError(f"archive member {m.name!r}: larger than {member_cap} bytes")
                f = tf.extractfile(m)
                data = f.read(member_cap + 1) if f else b""
                total += len(data)
                if total > total_cap:
                    raise PackError(f"more than {total_cap} bytes selected from the archive")
                out[m.name] = data
    else:
        raise PackError(f"archive format {fmt!r} is not one of zip, tar, tar.gz, tar.xz")
    return out


def sha256_file(path: Path) -> tuple[str, int]:
    h = hashlib.sha256()
    n = 0
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
            n += len(chunk)
    return h.hexdigest(), n


# --- the SVG check -------------------------------------------------------------


def _utf8_text(data: bytes) -> str:
    """The file as text, only if it is UTF-8: a byte search for DOCTYPE or ENTITY
    sees nothing in UTF-16 or UTF-32, so those are refused, not decoded."""
    if b"\x00" in data:
        raise SvgRejected("NUL byte (UTF-16 or UTF-32, or binary)")
    if data.startswith(b"\xef\xbb\xbf"):
        data = data[3:]  # a UTF-8 byte order mark; dropped from what ships
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        raise SvgRejected("not UTF-8") from None
    if text.startswith("<?xml"):
        end = text.find("?>")
        decl = text[:end].lower() if end > 0 else ""
        at = decl.find("encoding")
        if at >= 0:
            value = decl[at + 8 :].lstrip(" \t\r\n=").lstrip("'\"")
            if not (value.startswith("utf-8") and value[5:6] in ("'", '"')):
                raise SvgRejected("XML declaration names an encoding other than UTF-8")
    return text


def _strip_doctype(text: str) -> str:
    low = text.lower()
    if "<!entity" in low:
        raise SvgRejected("entity declaration")
    at = low.find("<!doctype")
    if at < 0:
        return text
    if low.find("<!doctype", at + 1) >= 0:
        raise SvgRejected("two DOCTYPEs")
    end = low.find(">", at)
    if end < 0:
        raise SvgRejected("unterminated DOCTYPE")
    if "[" in low[at:end]:
        raise SvgRejected("DOCTYPE with an internal subset (entities)")
    # A plain DOCTYPE (an SVG 1.1 public id) only names a DTD; the parser never
    # fetches it, and dropping it means no entity can be declared at all.
    return text[:at] + text[end + 1 :]


def _split(name: str) -> tuple[str, str]:
    """(namespace, lowercased local name) of an ElementTree tag or attribute key."""
    if name.startswith("{"):
        ns, local = name[1:].split("}", 1)
        return ns, local.lower()
    return "", name.lower()


def _check_css(text: str, where: str) -> None:
    low = text.lower()
    # CSS escapes (u\72l, @\69mport) and comments (u/**/rl) can spell any word
    # past a plain search, and an icon needs neither.
    if "\\" in low:
        raise SvgRejected(f"backslash (CSS escape) in {where}")
    if "/*" in low:
        raise SvgRejected(f"CSS comment in {where}")
    if "@import" in low:
        raise SvgRejected(f"@import in {where}")
    if "javascript:" in low or "expression(" in low:
        raise SvgRejected(f"script in {where}")
    for fn in ("image-set(", "src(", "image(", "element(", "cross-fade("):
        if fn in low:
            raise SvgRejected(f"{fn[:-1]}() in {where}")
    at = low.find("url(")
    while at >= 0:
        rest = low[at + 4 :].lstrip(" \t\r\n'\"")
        if not rest.startswith("#"):
            raise SvgRejected(f"external url() in {where}")
        at = low.find("url(", at + 4)


def _view_box(root: ET.Element) -> tuple[float, float]:
    vb = root.get("viewBox")
    if vb is not None:
        parts = vb.replace(",", " ").split()
        try:
            nums = [float(p) for p in parts]
        except ValueError:
            nums = []
        if len(nums) != 4 or nums[2] <= 0 or nums[3] <= 0:
            raise SvgRejected(f"viewBox {vb!r} is not four numbers with a positive size")
        return nums[2], nums[3]
    try:
        w = float(root.get("width", "").removesuffix("px"))
        h = float(root.get("height", "").removesuffix("px"))
    except ValueError:
        raise SvgRejected("no viewBox and no plain width and height") from None
    if w <= 0 or h <= 0:
        raise SvgRejected("no viewBox and no positive width and height")
    return w, h


class _Builder(ET.TreeBuilder):
    """A tree builder that counts processing instructions anywhere, the prolog included."""

    def __init__(self):
        super().__init__(insert_comments=False, insert_pis=False)
        self.pis = 0

    def pi(self, target, data=None):
        self.pis += 1


def check_svg(data: bytes, cap: int = SVG_CAP) -> tuple[bytes, tuple[float, float]]:
    """The bytes to ship and the viewBox size, or SvgRejected.

    What ships is upstream's text as UTF-8 without a byte order mark or a plain
    DOCTYPE; it is re-checked to hold no DOCTYPE or ENTITY, and it is what the
    parser below reads.
    """
    if len(data) > cap:
        raise SvgRejected(f"larger than {cap} bytes")
    body = _strip_doctype(_utf8_text(data)).encode("utf-8")
    low = body.lower()
    if b"<!doctype" in low or b"<!entity" in low:
        raise SvgRejected("DOCTYPE or ENTITY left after stripping")
    builder = _Builder()
    parser = ET.XMLParser(target=builder)
    try:
        parser.feed(body)
        root = parser.close()
    except ET.ParseError as e:
        raise SvgRejected(f"not well-formed XML ({e})") from None
    if builder.pis:
        # <?xml-stylesheet?> before the root pulls in another document
        raise SvgRejected("processing instruction")
    if root.tag != "{" + SVG_NS + "}svg":
        raise SvgRejected(f"root element is {root.tag!r}, not an SVG <svg>")
    count = 0
    stack = [(root, 1)]
    while stack:
        el, depth = stack.pop()
        count += 1
        if count > SVG_ELEMENTS_CAP:
            raise SvgRejected(f"more than {SVG_ELEMENTS_CAP} elements")
        if depth > SVG_DEPTH_CAP:
            raise SvgRejected(f"nested deeper than {SVG_DEPTH_CAP}")
        ns, name = _split(el.tag)
        if ns == SVG_NS:
            if name not in SVG_ELEMENTS:
                raise SvgRejected(f"<{name}> element")
        elif ns not in EDITOR_NS:
            raise SvgRejected(f"element <{name}> in namespace {ns or '(none)'}")
        if name == "style" and el.text:
            _check_css(el.text, "<style>")
        for key, value in el.attrib.items():
            ans, k = _split(key)
            if ans == XML_NS and k not in ("space", "lang"):
                raise SvgRejected(f"attribute xml:{k}")
            if ans not in ("", XLINK_NS, XML_NS) and ans not in EDITOR_NS:
                raise SvgRejected(f"attribute {k} in namespace {ans}")
            if k.startswith("on"):
                raise SvgRejected(f"event handler attribute {k}")
            if k == "href" and not value.strip().startswith("#"):
                raise SvgRejected("external reference (href not starting with #)")
            _check_css(value, f"attribute {k}")
        for child in el:
            stack.append((child, depth + 1))
    return body, _view_box(root)


# --- loading and validating a pack ---------------------------------------------


@dataclass
class Pack:
    meta: dict
    index: dict
    index_bytes: int
    files: dict[str, int] = field(default_factory=dict)  # path -> size
    warnings: list[str] = field(default_factory=list)


class _Reader:
    """Uniform, capped access to a pack folder or zip."""

    def __init__(self, path: Path):
        self.path = path
        self.zip = None
        if path.is_dir():
            self.sizes = {}
            for p in sorted(path.rglob("*")):
                rel = p.relative_to(path).as_posix()
                if p.is_symlink():
                    raise PackError(f"{rel}: a link")
                if p.is_file():
                    self.sizes[rel] = p.stat().st_size
        else:
            self.zip = zipfile.ZipFile(path)
            self.sizes = {}
            for info in self.zip.infolist():
                check_member_name(info.filename)
                if info.is_dir():
                    continue
                mode = info.external_attr >> 16
                if mode and not stat.S_ISREG(mode):
                    raise PackError(f"{info.filename}: not a regular file")
                self.sizes[info.filename] = info.file_size

    def read(self, rel: str, cap: int) -> bytes:
        if rel not in self.sizes:
            raise PackError(f"{rel}: missing")
        if self.zip is not None:
            with self.zip.open(rel) as f:
                data = f.read(cap + 1)
        else:
            with open(self.path / rel, "rb") as f:
                data = f.read(cap + 1)
        if len(data) > cap:
            raise PackError(f"{rel}: larger than {cap} bytes")
        return data


def _text_list(v, where: str, errors: list[str]) -> None:
    if not isinstance(v, list) or not v or len(v) > LIST_MAX:
        errors.append(f"{where}: a non-empty list of at most {LIST_MAX} strings")
        return
    for s in v:
        if not isinstance(s, str) or not s.strip() or len(s) > TEXT_MAX:
            errors.append(f"{where}: {s!r} is not a non-empty string of at most {TEXT_MAX} characters")


def _https(v) -> bool:
    return isinstance(v, str) and v.startswith("https://") and len(v) <= 2048


def validate_index(index, size: int, errors: list[str], warnings: list[str]) -> None:
    if size > INDEX_CAP:
        errors.append(f"index.json is {size} bytes, over the {INDEX_CAP} byte cap")
    if not isinstance(index, dict):
        errors.append("index.json: not an object")
        return
    extra = set(index) - INDEX_KEYS
    if extra:
        errors.append(f"index.json: unknown keys {sorted(extra)}")
    if index.get("v") != SCHEMA:
        errors.append(f"index.json: v must be {SCHEMA}")
    lic = index.get("lic")
    if not isinstance(lic, dict) or not lic:
        errors.append("index.json: lic must map licence keys to SPDX ids")
        lic = {}
    if index.get("l") not in lic:
        errors.append("index.json: l (the default licence) is not in lic")
    if index.get("svg") != SVG_PATH:
        errors.append(f"index.json: svg must be {SVG_PATH!r}")
    if "u" in index and not (_https(index["u"]) and "{id}" in index["u"]):
        errors.append("index.json: u must be an https URL template containing {id}")
    icons = index.get("icons")
    if not isinstance(icons, list) or not icons:
        errors.append("index.json: icons must be a non-empty list")
        return
    n = len(icons)
    if size > INDEX_TARGET_PER_6000 * max(n, 1) // 6000 and size > 64 << 10:
        warnings.append(f"index.json is {size} bytes for {n} icons, above the 1 MiB per 6,000 icons target")
    prev = ""
    for k, e in enumerate(icons):
        where = f"icons[{k}]"
        if not isinstance(e, dict):
            errors.append(f"{where}: not an object")
            continue
        extra = set(e) - ICON_KEYS
        if extra:
            errors.append(f"{where}: unknown keys {sorted(extra)}")
        i = e.get("i")
        if not isinstance(i, str) or not is_icon_id(i):
            errors.append(f"{where}: id {i!r} is not lowercase letters, digits and single dashes, at most {ID_MAX}")
            continue
        where = f"icon {i}"
        if i <= prev:
            errors.append(f"{where}: ids must be unique and sorted (after {prev!r})")
        prev = i
        if "n" in e and (not isinstance(e["n"], str) or not e["n"].strip() or len(e["n"]) > TEXT_MAX):
            errors.append(f"{where}: n must be a short non-empty string")
        for key in ("t", "s", "c"):
            if key in e:
                _text_list(e[key], f"{where}.{key}", errors)
        if "l" in e and (e["l"] not in lic or e["l"] == index.get("l")):
            errors.append(f"{where}: l {e['l']!r} is unknown or equals the default (omit it)")
        for key in ("a", "cr"):
            if key in e and (not isinstance(e[key], str) or not e[key].strip() or len(e[key]) > TEXT_MAX):
                errors.append(f"{where}.{key}: a short non-empty string")
        if "u" in e and not _https(e["u"]):
            errors.append(f"{where}.u: an https URL")
        b = e.get("b")
        if (
            not isinstance(b, list)
            or len(b) != 2
            or not all(isinstance(x, (int, float)) and not isinstance(x, bool) and x > 0 for x in b)
        ):
            errors.append(f"{where}.b: [width, height] of the viewBox, both positive")


def validate_meta(meta, errors: list[str]) -> None:
    if not isinstance(meta, dict):
        errors.append("pack.json: not an object")
        return
    extra = set(meta) - PACK_KEYS
    if extra:
        errors.append(f"pack.json: unknown keys {sorted(extra)}")
    if meta.get("schema") != SCHEMA:
        errors.append(f"pack.json: schema must be {SCHEMA}")
    if not is_icon_id(meta.get("set", "")):
        errors.append("pack.json: set must be lowercase letters, digits and dashes")
    v = meta.get("version", "")
    if not isinstance(v, str) or not v or len(v) > 64 or not set(v) <= VERSION_CHARS:
        errors.append("pack.json: version must be 1-64 of ASCII letters, digits and ._-+")
    if not isinstance(meta.get("name"), str) or not meta["name"].strip():
        errors.append("pack.json: name missing")
    if "home" in meta and not _https(meta["home"]):
        errors.append("pack.json: home must be https")
    built = meta.get("built", "")
    if not (isinstance(built, str) and len(built) == 10 and built[4] == "-" and built[7] == "-"):
        errors.append("pack.json: built must be a YYYY-MM-DD date (from the recipe)")
    up = meta.get("upstream")
    if not isinstance(up, dict) or not _https(up.get("url")) or not _is_sha(up.get("sha256")):
        errors.append("pack.json: upstream needs an https url and a sha256")
    idx = meta.get("index")
    if not isinstance(idx, dict) or idx.get("path") != "index.json" or not _is_sha(idx.get("sha256")):
        errors.append("pack.json: index needs path index.json, sha256 and bytes")
    if meta.get("svg") != SVG_PATH:
        errors.append(f"pack.json: svg must be {SVG_PATH!r}")
    if "source" in meta and not (_https(meta["source"]) and "{id}" in meta["source"]):
        errors.append("pack.json: source must be an https URL template containing {id}")
    lics = meta.get("licences")
    if not isinstance(lics, list) or not lics:
        errors.append("pack.json: licences must be a non-empty list")
        return
    for k, lic in enumerate(lics):
        if not isinstance(lic, dict) or set(lic) != LICENCE_KEYS:
            errors.append(f"pack.json: licences[{k}] must have exactly the keys {sorted(LICENCE_KEYS)}")
            continue
        if not _https(lic["url"]):
            errors.append(f"pack.json: licence {lic['key']}: url must be https")
        for flag in ("attribution", "share_alike", "state_changes"):
            if not isinstance(lic[flag], bool):
                errors.append(f"pack.json: licence {lic['key']}: {flag} must be true or false")
        if not (isinstance(lic["text"], str) and lic["text"].startswith("LICENSES/")):
            errors.append(f"pack.json: licence {lic['key']}: text must be a path under LICENSES/")


def _is_sha(v) -> bool:
    return isinstance(v, str) and len(v) == 64 and all(c in "0123456789abcdef" for c in v)


def load_pack(path: Path, deep: bool = True) -> Pack:
    """Load and validate a pack folder or zip; PackError lists every problem found.

    deep: also run every SVG through check_svg (what the builder shipped must
    still pass) and check each viewBox against the index.
    """
    reader = _Reader(Path(path))
    errors: list[str] = []
    warnings: list[str] = []
    try:
        meta = json.loads(reader.read("pack.json", 1 << 20))
    except (ValueError, PackError) as e:
        raise PackError(f"pack.json: {e}") from None
    validate_meta(meta, errors)
    raw = reader.read("index.json", INDEX_CAP)
    try:
        index = json.loads(raw)
    except ValueError as e:
        raise PackError(f"index.json: {e}") from None
    validate_index(index, len(raw), errors, warnings)
    if errors:
        raise PackError("\n".join(errors))

    idx = meta["index"]
    if hashlib.sha256(raw).hexdigest() != idx["sha256"] or len(raw) != idx.get("bytes"):
        errors.append("pack.json: index sha256 or bytes do not match index.json")
    if index["set"] != meta["set"] or index["ver"] != meta["version"]:
        errors.append("index.json: set or ver differs from pack.json")
    keys = {lic["key"]: lic for lic in meta["licences"]}
    if set(keys) != set(index["lic"]) or any(keys[k]["spdx"] != index["lic"][k] for k in keys):
        errors.append("index.json: lic differs from pack.json's licences")
    for lic in meta["licences"]:
        if lic["text"] not in reader.sizes:
            errors.append(f"licence {lic['key']}: {lic['text']} missing")
    if index.get("u") != meta.get("source"):
        errors.append("index.json: u differs from pack.json source")

    ids = [e["i"] for e in index["icons"]]
    svgs = {f"svg/{i}.svg" for i in ids}
    expected = {"pack.json", "index.json"} | svgs | {lic["text"] for lic in meta["licences"]}
    if meta.get("reader"):
        expected.add(meta["reader"])
        if meta["reader"] != f"bin/deck-icons-{meta['set']}":
            errors.append(f"pack.json: reader must be bin/deck-icons-{meta['set']}")
    missing = sorted(expected - set(reader.sizes))
    extra = sorted(set(reader.sizes) - expected)
    if missing:
        errors.append(f"missing files: {missing[:10]}{' ...' if len(missing) > 10 else ''}")
    if extra:
        errors.append(f"unexpected files: {extra[:10]}{' ...' if len(extra) > 10 else ''}")

    counts = meta.get("counts", {})
    per_licence: dict[str, int] = {}
    for e in index["icons"]:
        k = e.get("l", index["l"])
        per_licence[k] = per_licence.get(k, 0) + 1
    if counts.get("icons") != len(ids) or counts.get("licences") != per_licence:
        errors.append(f"pack.json: counts {counts} do not match the index ({len(ids)} icons, {per_licence})")

    if deep and not missing:
        for e in index["icons"]:
            rel = f"svg/{e['i']}.svg"
            try:
                _, (w, h) = check_svg(reader.read(rel, SVG_CAP))
            except SvgRejected as r:
                errors.append(f"{rel}: {r}")
                continue
            if [w, h] != [float(x) for x in e["b"]]:
                errors.append(f"{rel}: viewBox size {w}x{h} differs from the index {e['b']}")
            if len(errors) > 50:
                break
    if errors:
        raise PackError("\n".join(errors))
    return Pack(meta=meta, index=index, index_bytes=len(raw), files=dict(reader.sizes), warnings=warnings)


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    try:
        p = load_pack(Path(argv[0]))
    except PackError as e:
        print(f"invalid pack:\n{e}", file=sys.stderr)
        return 1
    n = len(p.index["icons"])
    print(f"{p.meta['set']} {p.meta['version']}: {n} icons, index {p.index_bytes} bytes ({p.index_bytes / n:.0f} per icon)")
    print(f"licences: {p.meta['counts']['licences']}")
    for w in p.warnings:
        print(f"warning: {w}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
