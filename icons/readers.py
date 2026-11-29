"""Readers for upstream layouts: each turns an archive's members into icon candidates.

A reader says which members it wants (`want`), then turns them into
candidates, one per icon:

    {"name": upstream name (the id is made from it),
     "path": upstream path below the recipe's layout.base (index key "p"),
     "files": {style: member name},   # style "" for a set with one style
     "meta": {"name", "tags", "aliases", "categories", "licence", "author",
              "author_url", "credit", "deprecated", "group"}}

Readers parse metadata as JSON or as XML text with check_svg's rules (no DTD);
they never run anything. Everything after this (exclusions, the SVG check,
ids, licences, the index) is common, in build_pack.py.
"""

from __future__ import annotations

import hashlib
import json
import xml.etree.ElementTree as ET

from icons import pack as P
from icons import search as S


def fail(msg: str) -> None:
    raise P.PackError(msg)


class Pattern:
    """A path pattern: segments split by "/", each a literal or one {field} with a literal prefix and suffix.

    "static/icons/{group}/{category}/{author}/{name}.svg" matches one path
    segment per field; a field never spans a "/".
    """

    def __init__(self, text: str):
        self.text = text
        self.segments = []
        for seg in text.split("/"):
            if "{" in seg:
                a = seg.index("{")
                b = seg.index("}", a)
                if "{" in seg[b:]:
                    fail(f"pattern {text!r}: one field per segment")
                self.segments.append((seg[:a], seg[a + 1 : b], seg[b + 1 :]))
            else:
                self.segments.append((seg, None, ""))

    def match(self, path: str) -> dict[str, str] | None:
        parts = path.split("/")
        if len(parts) != len(self.segments):
            return None
        out = {}
        for part, (pre, fld, post) in zip(parts, self.segments):
            if fld is None:
                if part != pre:
                    return None
                continue
            if not (part.startswith(pre) and part.endswith(post) and len(part) > len(pre) + len(post)):
                return None
            value = part[len(pre) : len(part) - len(post)]
            if out.get(fld, value) != value:
                return None  # a field used twice must read the same both times
            out[fld] = value
        return out

    def fill(self, **fields: str) -> str:
        out = []
        for pre, fld, post in self.segments:
            out.append(pre if fld is None else pre + fields[fld] + post)
        return "/".join(out)


def as_list(v) -> list:
    if v is None:
        return []
    return v if isinstance(v, list) else [v]


def load_json(members: dict[str, bytes], name: str, what: str):
    if name not in members:
        fail(f"{what}: {name} is not in the archive")
    try:
        return json.loads(members[name])
    except (ValueError, RecursionError) as e:
        fail(f"{what}: {name} is not JSON ({e})")


def pattern_prefix(text: str) -> str:
    """The folder a path pattern lives in: everything up to the last "/" before its first field."""
    head = text.split("{", 1)[0]
    return head[: head.rfind("/") + 1]


class Reader:
    def __init__(self, recipe: dict):
        self.r = recipe
        lay = recipe["layout"]
        self.root = lay.get("root", "")
        self.base = lay.get("base", "")
        # The folders whose SVG files this reader answers for: every one of them
        # must end up included, excluded or refused (build_pack checks).
        patterns = []
        if "svg" in lay:
            for style in recipe.get("styles", [""]):
                patterns.append(lay["svg"].replace("{style}", style) if style else lay["svg"])
        patterns += list(lay.get("svg_styles", {}).values())
        self.scope = sorted({self.root + pattern_prefix(p) for p in patterns})
        self.refused_files: set[str] = set()  # SVGs the reader refused (bad metadata), with their reason

    def in_scope(self, name: str) -> bool:
        return name.endswith(".svg") and any(name.startswith(s) for s in self.scope)

    def rel(self, member: str) -> str:
        """The member's path below root and base: what the index stores as "p"."""
        path = member[len(self.root) :]
        return path[len(self.base) :] if path.startswith(self.base) else path


class Sidecar(Reader):
    """One SVG per icon with an optional JSON beside it (Lucide, the test fixture).

    layout: svg "icons/{name}.svg" (or svg_styles, one pattern per style, as
    the test fixture has), meta "icons/{name}.json", meta_required. Lucide's "$extends:<icon>" (take that icon's tags or categories) and
    "$group:<name>" (the group's name as a tag) are resolved here.
    """

    def __init__(self, recipe: dict):
        super().__init__(recipe)
        lay = recipe["layout"]
        if "svg_styles" in lay:
            self.styles = {s: Pattern(self.root + p) for s, p in lay["svg_styles"].items()}
        else:
            self.styles = {"": Pattern(self.root + lay["svg"])}
        self.meta = Pattern(self.root + lay["meta"]) if "meta" in lay else None
        self.directives = {"extends": 0, "group": 0}

    def want(self, name: str) -> bool:
        return (
            self.in_scope(name)
            or any(p.match(name) is not None for p in self.styles.values())
            or (self.meta is not None and self.meta.match(name) is not None)
        )

    def candidates(self, members: dict[str, bytes], rejected: dict[str, list[str]]) -> list[dict]:
        found: dict[str, dict[str, str]] = {}
        for name in sorted(members):
            for style, pat in self.styles.items():
                m = pat.match(name)
                if m is not None:
                    found.setdefault(m["name"], {})[style] = name
        stems = {stem: next(iter(files.values())) for stem, files in sorted(found.items())}
        metas: dict[str, dict] = {}
        bad: dict[str, str] = {}
        for stem in stems:
            metas[stem] = {}
            if self.meta is None:
                continue
            mname = self.meta.fill(name=stem)
            if mname not in members:
                if self.r["layout"].get("meta_required", False):
                    bad[stem] = "no metadata"
                continue
            try:
                meta = json.loads(members[mname])
            except (ValueError, RecursionError):
                bad[stem] = "metadata not JSON"
                continue
            if not isinstance(meta, dict):
                bad[stem] = "metadata not an object"
                continue
            metas[stem] = meta
        out = []
        for stem, member in stems.items():
            if stem in bad:
                rejected.setdefault(bad[stem], []).append(stem)
                self.refused_files.update(found[stem].values())
                continue
            meta = metas[stem]
            cat_key = "categories" if "categories" in meta else "category"
            out.append(
                {
                    "name": stem,
                    "path": self.rel(member),
                    "files": {s: found[stem][s] for s in self.styles if s in found[stem]},
                    "meta": {
                        "name": meta.get("name") if isinstance(meta.get("name"), str) else None,
                        "tags": self.expand(metas, stem, "tags"),
                        "aliases": as_list(meta.get("aliases")),
                        "categories": self.expand(metas, stem, cat_key),
                        "licence": meta.get("licence", meta.get("license")),
                        "author": meta.get("author"),
                        "author_url": None,
                        "credit": meta.get("credit"),
                        "deprecated": meta.get("deprecated") is True,
                        "group": None,
                    },
                }
            )
        return out

    def expand(self, metas: dict[str, dict], stem: str, key: str, depth: int = 0) -> list:
        """Tags or categories with "$extends:" followed (at most 8 deep, so a cycle ends) and "$group:" named."""
        out = []
        for v in as_list(metas.get(stem, {}).get(key)):
            if isinstance(v, str) and v.startswith("$extends:"):
                self.directives["extends"] += 1
                target = v[len("$extends:") :]
                if depth < 8 and target in metas and target != stem:
                    out += self.expand(metas, target, key, depth + 1)
            elif isinstance(v, str) and v.startswith("$group:"):
                self.directives["group"] += 1
                out.append(v[len("$group:") :].replace("-", " "))
            else:
                out.append(v)
        return out


class Bioicons(Reader):
    """Bioicons: static/icons/<licence>/<category>/<author>/<name>.svg, no per-icon metadata file.

    The licence folder is the icon's licence ("group"), the author folder its
    author (underscores read as spaces, as the site shows them), and
    static/icons/authors.json maps author names to URLs. icons.json is not used:
    it lists 26 fewer icons than the tree. The category becomes a tag too, so
    "cell" finds the Cell_types group.
    """

    def __init__(self, recipe: dict):
        super().__init__(recipe)
        lay = recipe["layout"]
        self.svg = Pattern(self.root + lay["svg"])
        self.authors_member = self.root + lay["authors"]

    def want(self, name: str) -> bool:
        return self.in_scope(name) or name == self.authors_member or self.svg.match(name) is not None

    def candidates(self, members: dict[str, bytes], rejected: dict[str, list[str]]) -> list[dict]:
        authors = load_json(members, self.authors_member, "authors")
        if not isinstance(authors, dict):
            fail("authors.json: not an object")
        out = []
        for name in sorted(members):
            m = self.svg.match(name)
            if m is None:
                continue
            folder = m["author"]
            author = folder.replace("_", " ")
            url = authors.get(folder, authors.get(author))
            category = m["category"].replace("_", " ")
            out.append(
                {
                    "name": m["name"],
                    "path": self.rel(name),
                    "files": {"": name},
                    "meta": {
                        "name": m["name"].replace("_", " "),
                        "tags": [category],
                        "aliases": [],
                        "categories": [category],
                        "licence": m["group"],
                        "author": author,
                        "author_url": url if isinstance(url, str) and url.startswith(("https://", "http://")) else None,
                        "credit": None,
                        "deprecated": False,
                        "group": m["group"],
                    },
                }
            )
        return out


class Catalog(Reader):
    """One JSON catalogue listing every icon, SVGs per style (Health Icons, Tabler).

    The catalogue is a list of entries, or an object whose values are entries
    (Tabler's icons.json).

    layout: catalog (the JSON list's member), svg ("public/icons/svg/{style}/{path}.svg",
    where {path} is the catalogue entry's path field, which may hold a "/"),
    fields (catalogue key for id, name, tags, category, path), drop_tag_prefixes
    (tags that are codes, not words: Health Icons' "dhis2:war").
    """

    def __init__(self, recipe: dict):
        super().__init__(recipe)
        lay = recipe["layout"]
        self.catalog = self.root + lay["catalog"]
        self.svg = self.root + lay["svg"]
        self.fields = lay.get("fields", {})
        self.drop = tuple(lay.get("drop_tag_prefixes", ()))
        head = self.svg.split("{style}")[0]
        self.head = head

    def want(self, name: str) -> bool:
        return self.in_scope(name) or name == self.catalog

    def candidates(self, members: dict[str, bytes], rejected: dict[str, list[str]]) -> list[dict]:
        entries = load_json(members, self.catalog, "catalog")
        if isinstance(entries, dict):
            entries = [entries[k] for k in sorted(entries)]
        if not isinstance(entries, list):
            fail("catalog: not a list or object")
        f = self.fields
        out = []
        for e in entries:
            if not isinstance(e, dict) or not isinstance(e.get(f.get("id", "id")), str):
                fail(f"catalog: an entry without an id: {str(e)[:80]}")
            path = e.get(f.get("path", "path"), e[f.get("id", "id")])
            if ".." in path.split("/"):
                fail(f"catalog: path {path!r}")
            files = {}
            for style in self.r.get("styles", [""]):
                member = self.svg.replace("{style}", style).replace("{path}", path)
                if member in members:
                    files[style] = member
            if not files:
                rejected.setdefault("no SVG for a catalogue entry", []).append(path)
                continue
            tags = [t for t in as_list(e.get(f.get("tags", "tags"))) if isinstance(t, str) and not t.startswith(self.drop)]
            cat = e.get(f.get("category", "category"))
            out.append(
                {
                    "name": e[f.get("id", "id")],
                    "path": path,
                    "files": files,
                    "meta": {
                        "name": e.get(f.get("name", "name")),
                        "tags": tags,
                        "aliases": [],
                        "categories": [cat] if isinstance(cat, str) else [],
                        "licence": None,
                        "author": None,
                        "author_url": None,
                        "credit": None,
                        "deprecated": False,
                        "group": None,
                    },
                }
            )
        return out


class Reactome(Reader):
    """Reactome's icon library: icons/R-ICO-<n>.svg with icons/R-ICO-<n>.xml beside it.

    The XML gives name, description, categories, synonyms and the people: the
    designer is the icon's author (CC BY 4.0 credits the designer), the curator
    is not credited. The R-ICO number tells apart icons that share a name. The
    description becomes a tag so "angiotensin" finds ACE2.
    """

    def __init__(self, recipe: dict):
        super().__init__(recipe)
        lay = recipe["layout"]
        self.svg = Pattern(self.root + lay["svg"])
        self.meta = Pattern(self.root + lay["meta"])

    def want(self, name: str) -> bool:
        return self.in_scope(name) or self.svg.match(name) is not None or self.meta.match(name) is not None

    def candidates(self, members: dict[str, bytes], rejected: dict[str, list[str]]) -> list[dict]:
        out = []
        for member in sorted(members):
            m = self.svg.match(member)
            if m is None:
                continue
            code = m["name"]
            xml_name = self.meta.fill(name=code)
            if xml_name not in members:
                rejected.setdefault("no metadata", []).append(code)
                self.refused_files.add(member)
                continue
            try:
                x = parse_xml_meta(members[xml_name], xml_name)
            except (P.PackError, P.SvgRejected) as e:
                rejected.setdefault(f"metadata: {e}", []).append(code)
                self.refused_files.add(member)
                continue
            name = " ".join((x.findtext("name") or "").split())
            if not name:
                rejected.setdefault("metadata without a name", []).append(code)
                self.refused_files.add(member)
                continue
            designer = x.find("person[@role='designer']")
            author = " ".join((designer.text or "").split()) if designer is not None else None
            url = designer.get("url") if designer is not None else None
            cats = [" ".join((c.text or "").replace("_", " ").split()) for c in x.iter("category")]
            cats = [c for c in cats if c]
            desc = " ".join((x.findtext("description") or "").split())
            synonyms = [" ".join((s.text or "").split()) for s in x.iter("synonym")]
            out.append(
                {
                    "name": name,
                    "path": code,
                    "disambig": code.rsplit("-", 1)[-1],
                    "files": {"": member},
                    "meta": {
                        "name": name,
                        "tags": ([desc] if desc else []) + cats,
                        "aliases": [s for s in synonyms if s],
                        "categories": cats,
                        "licence": None,
                        "author": author or None,
                        "author_url": url if isinstance(url, str) and url.startswith(("https://", "http://")) else None,
                        "credit": None,
                        "deprecated": False,
                        "group": None,
                    },
                }
            )
        return out


class Phosphor(Reader):
    """Phosphor core: assets/<weight>/<name>[-<weight>].svg and the catalogue src/icons.ts.

    icons.ts is TypeScript, read as text and never run: each top-level entry
    is a block between a line "  {" and a line "  },"; inside it the reader takes
    name: "...", alias: { name: "..." }, the quoted strings of tags: [...] and
    the IconCategory.X names of categories: [...]. Tags in asterisks
    ("*new*", "*updated*") are release notes, not words, and are dropped.
    layout: catalog (icons.ts), svg_styles ({weight: path pattern with {name}}).
    """

    def __init__(self, recipe: dict):
        super().__init__(recipe)
        lay = recipe["layout"]
        self.catalog = self.root + lay["catalog"]
        self.styles = {s: Pattern(self.root + p) for s, p in lay["svg_styles"].items()}

    def want(self, name: str) -> bool:
        return self.in_scope(name) or name == self.catalog or any(p.match(name) is not None for p in self.styles.values())

    @staticmethod
    def quoted(text: str) -> list[str]:
        out = []
        i = 0
        while True:
            a = text.find('"', i)
            if a < 0:
                return out
            b = text.find('"', a + 1)
            if b < 0:
                fail("icons.ts: an unterminated string")
            out.append(text[a + 1 : b])
            i = b + 1

    @staticmethod
    def bracket(block: str, key: str) -> str:
        at = block.find(key + ": [")
        if at < 0:
            return ""
        end = block.find("]", at)
        if end < 0:
            fail(f"icons.ts: {key} without a closing bracket")
        return block[at + len(key) + 3 : end]

    def entries(self, text: str) -> list[dict]:
        out = []
        block: list[str] | None = None
        for line in text.splitlines():
            if line == "  {":
                block = []
            elif line == "  }," and block is not None:
                b = "\n".join(block)
                name_line = next((x for x in block if x.startswith("    name: ")), None)
                if name_line is None:
                    fail("icons.ts: an entry without a name")
                alias_line = next((x for x in block if x.startswith("    alias: ")), "")
                cats = []
                for part in self.bracket(b, "categories").split(","):
                    part = part.strip()
                    if part.startswith("IconCategory."):
                        cats.append(part[len("IconCategory.") :].lower().replace("_", " "))
                out.append(
                    {
                        "name": self.quoted(name_line)[0],
                        "alias": self.quoted(alias_line)[:1],
                        "tags": [t for t in self.quoted(self.bracket(b, "tags")) if not t.startswith("*")],
                        "categories": cats,
                    }
                )
                block = None
            elif block is not None:
                block.append(line)
        return out

    def candidates(self, members: dict[str, bytes], rejected: dict[str, list[str]]) -> list[dict]:
        if self.catalog not in members:
            fail(f"catalog: {self.catalog} is not in the archive")
        entries = self.entries(members[self.catalog].decode("utf-8"))
        if not entries:
            fail("icons.ts: no entries found")
        out = []
        for e in entries:
            files = {}
            for style, pat in self.styles.items():
                member = pat.fill(name=e["name"])
                if member in members:
                    files[style] = member
            if not files:
                rejected.setdefault("no SVG for a catalogue entry", []).append(e["name"])
                continue
            out.append(
                {
                    "name": e["name"],
                    "path": e["name"],
                    "files": files,
                    "meta": {
                        "name": None,
                        "tags": e["tags"],
                        "aliases": e["alias"],
                        "categories": e["categories"],
                        "licence": None,
                        "author": None,
                        "author_url": None,
                        "credit": None,
                        "deprecated": False,
                        "group": None,
                    },
                }
            )
        return out


def tag_words(name: str, tags: list[str]) -> list[str]:
    """The words of `tags` a search can use beyond the icon's name, sorted.

    Search splits tags into folded words (icons/search.py), so this keeps
    exactly what search can match: each word once by its folded form (the
    shortest spelling wins: "pill" over "pills"), none of the name's own words
    (a name word already matches at a better tier), and no stopwords ("symbol",
    "icon"). A phrase whose words all survive elsewhere adds nothing.
    """
    drop = set(S.words(name.replace("_", " "))) | S.STOP
    seen: dict[str, str] = {}
    for tag in tags:
        if not isinstance(tag, str):
            continue
        for raw, folded in zip(S.tokens(tag), S.words(tag)):
            if folded in drop:
                continue
            if folded not in seen or (len(raw), raw) < (len(seen[folded]), seen[folded]):
                seen[folded] = raw
    return sorted(set(seen.values()))


def load_tags_file(recipe: dict, spec: dict) -> dict[str, dict]:
    """A recipe's tags file (Material Symbols): {"source": {...}, "icons": {name: {"t": [...], "c": [...]}}}.

    Pinned by sha256 like a licence file, read as JSON only, and checked for
    shape and the index's list limits before anything uses it.
    """
    if not isinstance(spec, dict) or not isinstance(spec.get("file"), str) or not isinstance(spec.get("sha256"), str):
        fail("layout.tags needs file and sha256")
    path = (recipe["_dir"] / spec["file"]).resolve()
    try:
        data = path.read_bytes()
    except OSError as e:
        fail(f"tags file {spec['file']}: {e}")
    got = hashlib.sha256(data).hexdigest()
    if got != spec["sha256"]:
        fail(f"tags file {spec['file']}: sha256 {got}, the recipe pins {spec['sha256']}")
    try:
        doc = json.loads(data)
    except (ValueError, RecursionError) as e:
        fail(f"tags file {spec['file']}: not JSON ({e})")
    if not isinstance(doc, dict) or not isinstance(doc.get("source"), dict) or not isinstance(doc.get("icons"), dict):
        fail(f"tags file {spec['file']}: needs a source object and an icons object")
    for name, e in doc["icons"].items():
        if not isinstance(e, dict) or set(e) - {"t", "c"}:
            fail(f"tags file {spec['file']}: {name}: an object with t and c only")
        for k in ("t", "c"):
            v = e.get(k, [])
            if not isinstance(v, list) or len(v) > P.LIST_MAX or not all(
                isinstance(s, str) and s.strip() and len(s) <= P.TEXT_MAX for s in v
            ):
                fail(f"tags file {spec['file']}: {name}.{k}: at most {P.LIST_MAX} strings of at most {P.TEXT_MAX} characters")
    return doc["icons"]


class Styled(Reader):
    """SVGs only, one pattern per style, metadata from an optional tags file (Material Symbols).

    layout: svg_styles ({style: "symbols/web/{name}/materialsymbolsoutlined/{name}_24px.svg"}),
    tags ({"file": beside the recipe, "sha256"}: tags and categories by upstream
    name, made by icons/sets/make_material_tags.py from Google Fonts' metadata).
    The name's underscores read as spaces. Every name in the tags file must be
    an icon in the source, so a stale file stops the build.
    """

    def __init__(self, recipe: dict):
        super().__init__(recipe)
        self.styles = {s: Pattern(self.root + p) for s, p in recipe["layout"]["svg_styles"].items()}
        spec = recipe["layout"].get("tags")
        self.tags = load_tags_file(recipe, spec) if spec is not None else None
        self.tags_report = None

    def want(self, name: str) -> bool:
        return self.in_scope(name) or any(p.match(name) is not None for p in self.styles.values())

    def candidates(self, members: dict[str, bytes], rejected: dict[str, list[str]]) -> list[dict]:
        found: dict[str, dict[str, str]] = {}
        for member in sorted(members):
            for style, pat in self.styles.items():
                m = pat.match(member)
                if m is not None:
                    found.setdefault(m["name"], {})[style] = member
        if self.tags is not None:
            stale = sorted(set(self.tags) - set(found))
            if stale:
                fail(f"tags file: {len(stale)} names are not icons in the source: {stale[:5]}")
            self.tags_report = {
                "file": self.r["layout"]["tags"]["file"],
                "tagged": sum(1 for n in found if self.tags.get(n, {}).get("t")),
                "categorised": sum(1 for n in found if self.tags.get(n, {}).get("c")),
                "untagged": sum(1 for n in found if not self.tags.get(n, {}).get("t")),
            }
        out = []
        for name in sorted(found):
            extra = (self.tags or {}).get(name, {})
            out.append(
                {
                    "name": name,
                    "path": name,
                    "files": found[name],
                    "meta": {
                        "name": None,
                        "tags": tag_words(name, extra.get("t", [])),
                        "aliases": [],
                        "categories": list(extra.get("c", [])),
                        "licence": None,
                        "author": None,
                        "author_url": None,
                        "credit": None,
                        "deprecated": False,
                        "group": None,
                    },
                }
            )
        return out


READERS = {"styled": Styled, "sidecar": Sidecar, "bioicons": Bioicons, "catalog": Catalog, "reactome": Reactome, "phosphor": Phosphor}


def parse_xml_meta(data: bytes, what: str) -> ET.Element:
    """Metadata XML under check_svg's text rules: UTF-8, no DTD, no entities."""
    text = P._strip_doctype(P._utf8_text(data))
    try:
        return ET.fromstring(text.encode("utf-8"))
    except ET.ParseError as e:
        fail(f"{what}: not well-formed XML ({e})")
