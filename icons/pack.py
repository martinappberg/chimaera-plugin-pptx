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
DIR_TOTAL_CAP = 2 << 30  # bytes hashed in a checked-out folder (the host's download cap)

ID_MAX = 64
TEXT_MAX = 200  # a tag, alias, category, author or credit line
LIST_MAX = 64  # tags, aliases or categories on one icon
VERSION_CHARS = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-+")

ICON_KEY_ORDER = ("i", "n", "t", "s", "c", "l", "a", "cr", "u", "p", "v", "b")
ICON_KEYS = set(ICON_KEY_ORDER)
INDEX_KEYS = {"v", "set", "ver", "l", "lic", "svg", "st", "vd", "u", "au", "icons"}
PACK_KEYS = {
    "schema", "set", "name", "version", "home", "built", "upstream", "index",
    "svg", "source", "counts", "licences", "excluded",
}
LICENCE_KEYS = {"key", "spdx", "name", "url", "text", "attribution", "credit", "share_alike", "state_changes"}
SVG_PATH = "svg/{id}.svg"
SVG_STYLE_PATH = "svg/{style}/{id}.svg"  # a set with styles (index "st"): one folder per style
STYLES_MAX = 16


def svg_file(icon_id: str, style: str) -> str:
    return f"svg/{style}/{icon_id}.svg" if style else f"svg/{icon_id}.svg"


def icon_styles(index: dict, entry: dict) -> list[str]:
    """The styles an icon has, default first: all of "st" its mask "v" (or the index's "vd") names."""
    st = index.get("st")
    if not st:
        return [""]
    mask = entry.get("v", index.get("vd", 0))
    return [s for k, s in enumerate(st) if mask >> k & 1]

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
    if not name or "\\" in name or any(ord(c) < 32 or ord(c) == 127 for c in name):
        raise PackError(f"archive member {name!r}: empty, a control character (newline, NUL) or a backslash in the name")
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


def read_archive(
    path: Path,
    fmt: str,
    want,
    total_cap: int = ARCHIVE_TOTAL_CAP,
    member_cap: int = SVG_CAP,
    oversize: dict[str, int] | None = None,
    pin: dict | None = None,
) -> dict[str, bytes]:
    """The members `want(name)` selects, read into memory with caps.

    Every member is checked, wanted or not: a link, device or bad name anywhere
    refuses the whole archive, because an archive that carries one is not the
    plain icon release the recipe pinned. A wanted member over member_cap is
    not read: it is recorded in `oversize` (name to size) when that is given,
    else it refuses the archive.
    """
    out: dict[str, bytes] = {}

    def too_big(name: str, size: int) -> None:
        if oversize is None:
            raise PackError(f"archive member {name!r}: larger than {member_cap} bytes")
        oversize[name] = size

    total = 0
    if fmt == "zip":
        with zipfile.ZipFile(path) as zf:
            infos = zf.infolist()
            if len(infos) > MEMBER_COUNT_CAP:
                raise PackError(f"{len(infos)} members, more than {MEMBER_COUNT_CAP}")
            names = [i.filename for i in infos]
            if len(set(names)) != len(names):
                raise PackError("archive has a member name twice (readers may disagree on which one counts)")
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
                if info.file_size > member_cap:
                    too_big(info.filename, info.file_size)
                    continue
                with zf.open(info) as f:
                    data = f.read(member_cap + 1)
                if len(data) > member_cap:
                    too_big(info.filename, len(data))
                    continue
                total += len(data)
                if total > total_cap:
                    raise PackError(f"more than {total_cap} bytes selected from the archive")
                out[info.filename] = data
    elif fmt in ("tar", "tar.gz", "tar.xz"):
        mode = {"tar": "r:", "tar.gz": "r:gz", "tar.xz": "r:xz"}[fmt]
        count = 0
        seen: set[str] = set()
        with tarfile.open(path, mode) as tf:
            for m in tf:
                count += 1
                if count > MEMBER_COUNT_CAP:
                    raise PackError(f"more than {MEMBER_COUNT_CAP} members")
                check_member_name(m.name)
                if m.name.rstrip("/") in seen:
                    raise PackError(f"archive member {m.name!r}: appears twice")
                seen.add(m.name.rstrip("/"))
                if m.isdir():
                    continue
                if not m.isreg():
                    raise PackError(f"archive member {m.name!r}: not a regular file")
                if not want(m.name):
                    continue
                if m.name in out:
                    raise PackError(f"archive member {m.name!r}: appears twice")
                if m.size > member_cap:
                    too_big(m.name, m.size)
                    continue
                f = tf.extractfile(m)
                data = f.read(member_cap + 1) if f else b""
                total += len(data)
                if total > total_cap:
                    raise PackError(f"more than {total_cap} bytes selected from the archive")
                out[m.name] = data
    elif fmt == "dir":
        # One pass: every file is hashed for the manifest as it is read, and a
        # wanted one kept, so what is checked against the pin is what is used.
        manifest = hashlib.sha256()
        size_all = 0
        for rel, full in walk_dir(path):
            h = hashlib.sha256()
            keep = want(rel)
            chunks: list[bytes] = []
            n = 0
            with open(full, "rb") as f:
                while chunk := f.read(1 << 20):
                    h.update(chunk)
                    n += len(chunk)
                    if keep and n <= member_cap:
                        chunks.append(chunk)
            size_all += n
            if size_all > DIR_TOTAL_CAP:
                raise PackError(f"more than {DIR_TOTAL_CAP} bytes in the folder")
            manifest.update(f"{h.hexdigest()}  {rel}\n".encode("utf-8"))
            if not keep:
                continue
            if n > member_cap:
                too_big(rel, n)
                continue
            total += n
            if total > total_cap:
                raise PackError(f"more than {total_cap} bytes selected from the folder")
            out[rel] = b"".join(chunks)
        if pin is not None and (manifest.hexdigest(), size_all) != (pin["sha256"], pin["size"]):
            raise PackError(
                f"{path}: manifest sha256 {manifest.hexdigest()} and {size_all} bytes; "
                f"the recipe pins {pin['sha256']} and {pin['size']}"
            )
    else:
        raise PackError(f"archive format {fmt!r} is not one of zip, tar, tar.gz, tar.xz, dir")
    return out


def walk_dir(root: Path) -> list[tuple[str, Path]]:
    """A checked-out folder's files, sorted, .git left out; a link or special file refuses it."""
    out = []
    for p in sorted(root.rglob("*")):
        rel = p.relative_to(root).as_posix()
        if rel == ".git" or rel.startswith(".git/"):
            continue
        if p.is_symlink():
            raise PackError(f"{rel}: a link")
        if p.is_dir():
            continue
        if not p.is_file():
            raise PackError(f"{rel}: not a regular file")
        check_member_name(rel)
        out.append((rel, p))
        if len(out) > MEMBER_COUNT_CAP:
            raise PackError(f"more than {MEMBER_COUNT_CAP} files")
    # Byte order of the path string, as `LC_ALL=C sort` orders it (Path order
    # compares part by part and differs when a name holds "-" or ".").
    out.sort(key=lambda x: x[0].encode("utf-8"))
    return out


def dir_manifest(root: Path) -> tuple[str, int]:
    """The pin of a checked-out folder: sha256 over "<sha256 of file>  <path>" lines, sorted by path, and the total bytes.

    Same lines as `shasum -a 256` prints for each file, so the pin can be
    reproduced with standard tools: (cd DIR && find . -type f -not -path './.git/*'
    | sed 's|^./||' | LC_ALL=C sort | xargs shasum -a 256) | shasum -a 256.
    """
    h = hashlib.sha256()
    total = 0
    for rel, full in walk_dir(root):
        digest, n = sha256_file(full)
        total += n
        h.update(f"{digest}  {rel}\n".encode("utf-8"))
    return h.hexdigest(), total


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
        if name == "style":
            # Text after a child element is style text too (<style><g/>@import ...</style>):
            # a style holds text only, and all of it is checked.
            if len(el):
                raise SvgRejected("element inside <style>")
            _check_css("".join(el.itertext()), "<style>")
        for key, value in el.attrib.items():
            ans, k = _split(key)
            if ans == XML_NS and k not in ("space", "lang"):
                raise SvgRejected(f"attribute xml:{k}")
            if ans not in ("", XLINK_NS, XML_NS) and ans not in EDITOR_NS:
                raise SvgRejected(f"attribute {k} in namespace {ans}")
            # An event handler is on + letters (onload, onclick); Inkscape's
            # export attribute only_selected is not one.
            if k.startswith("on") and k[2:].isalpha() and k[2:].isascii():
                raise SvgRejected(f"event handler attribute {k}")
            if k == "href" and not value.strip().startswith("#"):
                if value.strip().lower().startswith("data:"):
                    raise SvgRejected("embedded image (data: URI): not vector")
                raise SvgRejected("external reference (href not starting with #)")
            _check_css(value, f"attribute {k}")
        for child in el:
            stack.append((child, depth + 1))
    return body, _view_box(root)


# --- stripping editor data (builder only) ---------------------------------------

# Namespaces of editor and metadata data that no SVG renderer draws: Inkscape,
# Sodipodi, Adobe Illustrator (its namespaces, also as the unresolved entity
# names "&ns_ai;" that some exports carry), Affinity (Serif), PainterSVG, Figma,
# Sozi, and the RDF, Creative Commons and Dublin Core metadata vocabularies.
STRIP_NS_EXACT = {
    "http://www.inkscape.org/namespaces/inkscape",
    "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd",
    "http://www.serif.com/",
    "http://www.paintersvg.com/namespace.html",
    "http://www.figma.com/figma/ns",
    "http://sozi.baierouge.fr",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
    "http://purl.org/dc/elements/1.1/",
    "http://creativecommons.org/ns#",
    "http://web.resource.org/cc/",
}
STRIP_NS_PREFIX = ("http://ns.adobe.com/", "&ns_", "&#38;ns_")
# A <foreignObject> whose requiredExtensions names one of these is a branch no
# browser takes (Illustrator's private data): removing it cannot change the drawing.
UNSUPPORTED_EXTENSIONS = ("http://ns.adobe.com/",)

SINGLE_BYTE = {"iso-8859-1": "latin-1", "latin1": "latin-1", "latin-1": "latin-1", "us-ascii": "ascii", "ascii": "ascii", "windows-1252": "cp1252"}
ENTITY_VALUE_MAX = 512
ENTITIES_MAX = 32
PREDEFINED_ENTITIES = {"lt", "gt", "amp", "quot", "apos"}
TEXT_ELEMENTS = {"text", "tspan", "textpath"}


def _strippable_ns(ns: str) -> bool:
    return ns in STRIP_NS_EXACT or ns.startswith(STRIP_NS_PREFIX)


def _decode_for_cleaning(data: bytes, changes: list[str]) -> str:
    """UTF-8 as check_svg wants it, or a declared single-byte encoding (ISO-8859-1,
    Windows-1252, ASCII), accents included, transcoded to UTF-8 without its declaration."""
    if b"\x00" in data:
        raise SvgRejected("NUL byte (UTF-16 or UTF-32, or binary)")
    if data.startswith(b"<?xml"):
        end = data.find(b"?>")
        decl = data[: end + 2].decode("ascii", "replace").lower() if end > 0 else ""
        at = decl.find("encoding")
        if at >= 0:
            value = decl[at + 8 :].lstrip(" \t\r\n=").lstrip("'\"")
            name = value.split("'")[0].split('"')[0]
            codec = SINGLE_BYTE.get(name)
            if codec is not None:
                try:
                    text = data[end + 2 :].decode(codec)
                except UnicodeDecodeError:
                    raise SvgRejected(f"bytes not in the declared encoding {name}") from None
                changes.append(f"transcoded from {name} to UTF-8")
                return text
    return _utf8_text(data)


def _entity_subset(text: str, changes: list[str]) -> tuple[str, str | None]:
    """Split off a DOCTYPE whose internal subset only declares plain text entities.

    Adobe Illustrator writes namespace URIs as entities (<!ENTITY ns_ai
    "http://ns.adobe.com/AdobeIllustrator/10.0/">). Allowed: at most 32
    `<!ENTITY name "value">` declarations whose values hold no &, %, < or quote
    (so no entity refers to another), none of the five predefined names, no
    SYSTEM, PUBLIC or parameter entity, nothing else in the subset. Returns the
    text without the DOCTYPE and a minimal DOCTYPE holding only those
    declarations, which the parser then expands as XML does (in content and
    attribute values, never in comments or CDATA). The expanded size is
    bounded before anything is built.
    """
    low = text.lower()
    at = low.find("<!doctype")
    if at < 0 or low.find("<!doctype", at + 1) >= 0:
        return text, None
    open_ = text.find("[", at)
    gt = text.find(">", at)
    if open_ < 0 or gt < open_:
        return text, None  # no internal subset: check_svg drops a plain DOCTYPE itself
    close = text.find("]", open_)
    if close < 0:
        raise SvgRejected("unterminated DOCTYPE internal subset")
    end = text.find(">", close)
    if end < 0 or text[close + 1 : end].strip():
        raise SvgRejected("DOCTYPE with an internal subset (entities)")
    entities: dict[str, str] = {}
    rest = text[open_ + 1 : close].strip()
    while rest:
        if not rest.startswith("<!ENTITY") or len(entities) >= ENTITIES_MAX:
            raise SvgRejected("DOCTYPE with an internal subset (entities)")
        stop = rest.find(">")
        parts = rest[len("<!ENTITY") : stop].strip().split(None, 1) if stop > 0 else []
        if len(parts) != 2:
            raise SvgRejected("DOCTYPE with an internal subset (entities)")
        name, value = parts[0], parts[1].strip()
        ok_name = name.isascii() and all(c.isalnum() or c in "_.-" for c in name)
        if not (ok_name and len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'"):
            raise SvgRejected("DOCTYPE with an internal subset (entities)")
        value = value[1:-1]
        if any(c in value for c in "&%<\"'") or len(value) > ENTITY_VALUE_MAX:
            raise SvgRejected("DOCTYPE with an internal subset (entities)")
        if name in PREDEFINED_ENTITIES:
            raise SvgRejected(f"DOCTYPE redefines the predefined entity {name}")
        entities[name] = value
        rest = rest[stop + 1 :].strip()
    body = text[:at] + text[end + 1 :]
    grow = sum(body.count(f"&{n};") * len(v) for n, v in entities.items())
    if grow > len(body) + 4096:
        raise SvgRejected("entity expansion too large")
    decls = "".join(f'<!ENTITY {n} "{v}">' for n, v in entities.items())
    changes.append(f"{len(entities)} DTD text entities expanded")
    return body, f"<!DOCTYPE svg [{decls}]>"


def _parse_for_cleaning(data: bytes, changes: list[str]) -> ET.Element:
    """Parse untrusted SVG bytes for cleaning or for reading embedded rights."""
    text = _decode_for_cleaning(data, changes)
    body, doctype = _entity_subset(text, changes)
    if doctype is None:
        body = _strip_doctype(body)
    else:
        if "<!entity" in body.lower() or "<!doctype" in body.lower():
            raise SvgRejected("entity declaration")
        # The minimal DOCTYPE goes right after an XML declaration, else first.
        if body.startswith("<?xml"):
            e = body.find("?>") + 2
            body = body[:e] + doctype + body[e:]
        else:
            body = doctype + body
    builder = _Builder()
    parser = ET.XMLParser(target=builder)
    try:
        parser.feed(body.encode("utf-8"))
        root = parser.close()
    except ET.ParseError as e:
        raise SvgRejected(f"not well-formed XML ({e})") from None
    if builder.pis:
        raise SvgRejected("processing instruction")
    return root


def _clean_css(text: str) -> tuple[str, bool]:
    """Drop @font-face rules (web fonts fetched by URL; text falls back to a local font)."""
    out = []
    changed = False
    low = text.lower()
    i = 0
    while True:
        at = low.find("@font-face", i)
        if at < 0:
            out.append(text[i:])
            break
        open_ = low.find("{", at)
        close = low.find("}", open_) if open_ >= 0 else -1
        if close < 0:
            out.append(text[i:])
            break
        out.append(text[i:at])
        i = close + 1
        changed = True
    return "".join(out), changed


def _has_svg_descendant(el: ET.Element) -> bool:
    return any(_split(d.tag)[0] == SVG_NS for d in el.iter() if d is not el)


def clean_svg(data: bytes, cap: int = SVG_CAP) -> tuple[bytes, tuple[float, float], list[str]]:
    """check_svg after removing what provably draws nothing; returns (bytes, viewBox size, changes).

    Removed: <metadata>; elements and attributes in an editor or metadata
    namespace (STRIP_NS_*); Inkscape's <flowRoot> (SVG 1.2 flowed text, which
    browsers do not draw); a <foreignObject> that is a <switch> branch only
    Illustrator takes, with a drawable fallback after it; @font-face rules; the
    external href of an <a> link (the drawing inside stays). A DTD of plain text
    entities is expanded by the parser (_entity_subset); a declared single-byte
    encoding is transcoded.

    Stripping must never change what is drawn, so the icon is refused instead
    when it would: an attribute in the SVG namespace under a prefix (it would
    become a live attribute once re-serialised), text other than whitespace
    after a removed element, any removed element inside text, SVG elements
    inside <metadata> or editor data (a <style> there still applies), a
    <foreignObject> any browser could take. Everything active or external is
    left to check_svg, which then runs on the result. A changed file is
    re-serialised with a comment saying it was modified; an unchanged one ships
    as check_svg returns upstream's bytes.
    """
    if len(data) > cap:
        raise SvgRejected(f"larger than {cap} bytes")
    changes: list[str] = []
    root = _parse_for_cleaning(data, changes)
    removed: dict[str, int] = {}

    def note(what: str) -> None:
        removed[what] = removed.get(what, 0) + 1

    count = 0
    stack = [(root, 1)]
    while stack:
        el, depth = stack.pop()
        count += 1
        if count > SVG_ELEMENTS_CAP:
            raise SvgRejected(f"more than {SVG_ELEMENTS_CAP} elements")
        if depth > SVG_DEPTH_CAP:
            raise SvgRejected(f"nested deeper than {SVG_DEPTH_CAP}")
        el_ns, el_name = _split(el.tag)
        kids = list(el)
        for k, child in enumerate(kids):
            ns, name = _split(child.tag)
            drop = None
            if _strippable_ns(ns):
                drop = "editor elements"
            elif ns == SVG_NS and name == "metadata":
                drop = "metadata"
            elif ns == SVG_NS and name == "flowroot":
                drop = "flowRoot text"
            elif ns == SVG_NS and name == "foreignobject" and el_name == "switch" and el_ns == SVG_NS:
                ext = child.get("requiredExtensions", "").strip()
                later = [c for c in kids[k + 1 :] if _split(c.tag)[0] == SVG_NS and _split(c.tag)[1] not in ("metadata", "title", "desc")]
                if ext and all(e.startswith(UNSUPPORTED_EXTENSIONS) for e in ext.split()) and later:
                    drop = "Illustrator foreignObject branches"
            if not drop:
                stack.append((child, depth + 1))
                continue
            if drop != "flowRoot text" and _has_svg_descendant(child):
                raise SvgRejected(f"SVG elements inside {name} (stripping would change the drawing)")
            if child.tail and child.tail.strip():
                raise SvgRejected("text after an element that would be stripped")
            if el_ns == SVG_NS and el_name in TEXT_ELEMENTS:
                raise SvgRejected("editor data inside text (stripping would change the text)")
            el.remove(child)
            note(drop)
        if el_ns == SVG_NS and el_name == "switch" and kids and not len(el):
            raise SvgRejected("stripping would leave a <switch> empty")
        for key in list(el.attrib):
            ns, k = _split(key)
            if ns == SVG_NS:
                raise SvgRejected(f"prefixed SVG-namespace attribute {k} (it would become live once stripped)")
            if _strippable_ns(ns):
                del el.attrib[key]
                note("editor attributes")
            elif k == "href" and (el_ns, el_name) == (SVG_NS, "a") and not el.attrib[key].strip().startswith("#"):
                del el.attrib[key]
                note("external link hrefs")
        if (el_ns, el_name) == (SVG_NS, "style"):
            if len(el):
                raise SvgRejected("element inside <style>")
            if el.text:
                el.text, changed = _clean_css(el.text)
                if changed:
                    note("@font-face rules")
    if removed:
        changes.append("removed " + ", ".join(f"{v} {k}" for k, v in sorted(removed.items())))
    if not changes:
        body_bytes, size = check_svg(data, cap)
        return body_bytes, size, []
    ET.register_namespace("", SVG_NS)
    ET.register_namespace("xlink", XLINK_NS)
    out = ET.tostring(root, encoding="unicode")
    note_text = "Modified from the upstream file by the pptx-icons build: " + "; ".join(changes)
    out = "<!-- " + note_text.replace("--", "- -") + " -->\n" + out + "\n"
    encoded = out.encode("utf-8")
    body_bytes, size = check_svg(encoded, max(cap, len(encoded)))
    return body_bytes, size, changes


# --- licence and creator written inside an SVG ---------------------------------

RDF_NS = "http://www.w3.org/1999/02/22-rdf-syntax-ns#"
DC_NS = "http://purl.org/dc/elements/1.1/"

# Licence URLs an SVG may embed, by family: a file whose embedded licence is in
# another family than its folder's is excluded by the builder.
KNOWN_LICENCE_URLS = {
    "creativecommons.org/publicdomain/zero/1.0": "public-domain",
    "creativecommons.org/licenses/publicdomain": "public-domain",
    "creativecommons.org/publicdomain/mark/1.0": "public-domain",
    "creativecommons.org/licenses/by/3.0": "CC-BY-3.0",
    "creativecommons.org/licenses/by/4.0": "CC-BY-4.0",
    "creativecommons.org/licenses/by-sa/3.0": "CC-BY-SA-3.0",
    "creativecommons.org/licenses/by-sa/4.0": "CC-BY-SA-4.0",
    "creativecommons.org/licenses/by-nc/4.0": "CC-BY-NC-4.0",
    "creativecommons.org/licenses/by-nd/4.0": "CC-BY-ND-4.0",
    "artlibre.org/licence/lal": "LAL-1.3",
    "opensource.org/licenses/mit": "MIT",
}
SPDX_FAMILY = {"CC0-1.0": "public-domain"}


def licence_family(url: str) -> str | None:
    u = url.strip().lower()
    for pre in ("https://", "http://"):
        if u.startswith(pre):
            u = u[len(pre) :]
    u = u.removeprefix("www.").split("#")[0].rstrip("/")
    for tail in ("/legalcode", "/deed.en", "/deed"):
        if u.endswith(tail):
            u = u[: -len(tail)]
    for known, fam in KNOWN_LICENCE_URLS.items():
        if u == known or u.startswith(known + "/"):
            return fam
    return None


def embedded_rights(data: bytes) -> dict:
    """The licence URLs and creators an SVG states about itself (RDF metadata, <a rel="license">).

    Read before stripping removes them. Creators that are software (a URL in
    the name, as "Matplotlib v3.7.1, https://matplotlib.org/") are left out. An
    SVG that does not parse states nothing.
    """
    out = {"licences": [], "creators": [], "rights": []}
    try:
        root = _parse_for_cleaning(data, [])
    except SvgRejected:
        return out
    for el in root.iter():
        ns, name = _split(el.tag)
        if name == "license" and ns in ("http://creativecommons.org/ns#", "http://web.resource.org/cc/"):
            url = el.get("{" + RDF_NS + "}resource") or "".join(el.itertext()).strip()
            if url and url not in out["licences"]:
                out["licences"].append(url)
        elif ns == SVG_NS and name == "a" and "license" in el.get("rel", "").lower().split():
            url = el.get("href") or el.get("{" + XLINK_NS + "}href") or ""
            if url and url not in out["licences"]:
                out["licences"].append(url)
        elif ns == DC_NS and name in ("creator", "rights"):
            text = " ".join("".join(el.itertext()).split())
            key = "creators" if name == "creator" else "rights"
            if text and "://" not in text and text not in out[key]:
                out[key].append(text[:TEXT_MAX])
    return out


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
        self.executable: list[str] = []
        if path.is_dir():
            self.sizes = {}
            for p in sorted(path.rglob("*")):
                rel = p.relative_to(path).as_posix()
                if p.is_symlink():
                    raise PackError(f"{rel}: a link")
                if p.is_file():
                    st = p.stat()
                    self.sizes[rel] = st.st_size
                    if st.st_mode & 0o111:
                        self.executable.append(rel)
        else:
            self.zip = zipfile.ZipFile(path)
            self.sizes = {}
            names = [i.filename for i in self.zip.infolist()]
            if len(set(names)) != len(names):
                raise PackError("a file name appears twice in the pack (an unpacker may keep the other copy)")
            for info in self.zip.infolist():
                check_member_name(info.filename)
                if info.is_dir():
                    continue
                mode = info.external_attr >> 16
                if mode and not stat.S_ISREG(mode):
                    raise PackError(f"{info.filename}: not a regular file")
                if mode & 0o111:
                    self.executable.append(info.filename)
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
    st = index.get("st")
    if st is None:
        if index.get("svg") != SVG_PATH or "vd" in index:
            errors.append(f"index.json: svg must be {SVG_PATH!r} (and no vd) without styles")
    else:
        if (
            not isinstance(st, list)
            or not 1 < len(st) <= STYLES_MAX
            or len(set(st)) != len(st)
            or not all(isinstance(x, str) and is_icon_id(x) for x in st)
        ):
            errors.append(f"index.json: st must list 2 to {STYLES_MAX} distinct style names (lowercase, digits, dashes)")
            st = None
        if index.get("svg") != SVG_STYLE_PATH:
            errors.append(f"index.json: svg must be {SVG_STYLE_PATH!r} with styles")
        vd = index.get("vd")
        if st and not (isinstance(vd, int) and not isinstance(vd, bool) and 0 < vd < 1 << len(st)):
            errors.append("index.json: vd must be a mask of the styles in st")
    if "u" in index and not (_https(index["u"]) and ("{id}" in index["u"] or "{p}" in index["u"])):
        errors.append("index.json: u must be an https URL template containing {id} or {p}")
    au = index.get("au", {})
    if not isinstance(au, dict) or not all(
        isinstance(k, str) and isinstance(v, str) and v.startswith(("https://", "http://")) and len(v) <= 2048
        for k, v in au.items()
    ):
        errors.append("index.json: au must map author names to http(s) URLs")
        au = {}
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
        if "p" in e and (not isinstance(e["p"], str) or not e["p"] or len(e["p"]) > 512):
            errors.append(f"{where}.p: the upstream path, a short non-empty string")
        if "v" in e:
            st = index.get("st")
            v = e["v"]
            if not st or not isinstance(v, int) or isinstance(v, bool) or not 0 < v < 1 << len(st) or v == index.get("vd"):
                errors.append(f"{where}.v: a mask of the styles in st, other than vd (omit it then)")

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
    if meta.get("svg") not in (SVG_PATH, SVG_STYLE_PATH):
        errors.append(f"pack.json: svg must be {SVG_PATH!r} or {SVG_STYLE_PATH!r}")
    if "source" in meta and not (_https(meta["source"]) and ("{id}" in meta["source"] or "{p}" in meta["source"])):
        errors.append("pack.json: source must be an https URL template containing {id} or {p}")
    ex = meta.get("excluded", [])
    if not isinstance(ex, list) or not all(isinstance(x, dict) and set(x) == {"path", "reason"} for x in ex):
        errors.append("pack.json: excluded must list {path, reason} objects")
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
    if meta["svg"] != index["svg"]:
        errors.append("pack.json: svg differs from index.json")
    svgs = {svg_file(e["i"], style) for e in index["icons"] for style in icon_styles(index, e)}
    expected = {"pack.json", "index.json"} | svgs | {lic["text"] for lic in meta["licences"]}
    outside = [f for f in reader.sizes if f not in ("pack.json", "index.json") and not f.startswith(("LICENSES/", "svg/"))]
    if outside:
        errors.append(f"files outside pack.json, index.json, LICENSES/ and svg/: {sorted(outside)[:10]}")
    if reader.executable:
        errors.append(f"files with an execute bit (a pack is data only): {reader.executable[:10]}")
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
            for style in icon_styles(index, e):
                rel = svg_file(e["i"], style)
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
