"""Build an icon pack from a set recipe (docs/icon-packs.md).

    python -I icons/build_pack.py icons/sets/lucide.json --source lucide-icons-1.83.0.zip [--out DIR]
    python -I icons/build_pack.py icons/sets/lucide.json --fetch NEW_EMPTY_DIR [--out DIR]

--source is an upstream archive already downloaded; its sha256 and size are
checked against the recipe before it is opened. --fetch downloads the pinned
URL itself (https only, size-capped, sha256 checked while it streams) into a
new empty folder. Nothing from the archive is extracted to disk or run.

Writes <out>/pptx-icons-<set>-<version>.zip (default out: icons/out/), a
deterministic zip: sorted entries, fixed timestamps and permissions, deflate
level 9. Prints its sha256, size, counts and a [[tools]] block for plugin.toml.
Packs are data only: no program, no file with an execute bit (docs/icon-packs.md).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import tempfile
import unicodedata
import urllib.request
import zipfile
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))  # isolated mode (-I) leaves the script's folder off sys.path

from icons import pack as P  # noqa: E402
from icons import readers as R  # noqa: E402

RELEASES = "https://github.com/martinappberg/chimaera-plugin-pptx/releases/download"
ZIP_TIME = (1980, 1, 1, 0, 0, 0)
FILE_MODE = 0o100644
DOWNLOAD_CAP = 2 << 30  # the host's per-artifact limit; a recipe's size is checked against it
FORBIDDEN_URL_PARTS = ("/latest/", "/daily/", "/nightly/", "/main/", "/master/")

RECIPE_KEYS = {
    "recipe", "set", "name", "version", "home", "built", "upstream", "layout", "skip_deprecated",
    "source", "svg_cap", "max_rejected", "licence_files", "licences", "default_licence",
    "licence_values", "overrides", "exclude", "styles", "strip", "read_cap", "id_collisions",
    "path_in_index", "embedded_rights",
}

def fail(msg: str) -> None:
    raise P.PackError(msg)


# --- the recipe ----------------------------------------------------------------


def load_recipe(path: Path) -> dict:
    try:
        r = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        fail(f"{path}: {e}")
    check_recipe(r)
    r["_dir"] = path.resolve().parent
    return r


def check_recipe(r: dict) -> None:
    errors = []
    extra = set(r) - RECIPE_KEYS - {"_dir"}
    if extra:
        errors.append(f"unknown keys {sorted(extra)}")
    if r.get("recipe") != 1:
        errors.append("recipe must be 1")
    if not P.is_icon_id(r.get("set", "")):
        errors.append("set must be lowercase letters, digits and dashes")
    v = r.get("version", "")
    if not v or len(v) > 64 or not set(v) <= P.VERSION_CHARS:
        errors.append("version must be 1-64 of ASCII letters, digits and ._-+")
    up = r.get("upstream", {})
    if not P._https(up.get("url")) or not P._is_sha(up.get("sha256")):
        errors.append("upstream needs an https url and a lowercase hex sha256")
    if not isinstance(up.get("size"), int) or not 0 < up["size"] <= DOWNLOAD_CAP:
        errors.append("upstream.size must be the archive's bytes")
    if up.get("format") not in ("zip", "tar", "tar.gz", "tar.xz", "dir"):
        errors.append("upstream.format must be zip, tar, tar.gz, tar.xz or dir")
    lay = r.get("layout", {})
    if lay.get("reader", "sidecar") in ("sidecar", "bioicons", "reactome") and "svg" in lay:
        for k in ("svg", "meta"):
            if k in lay and lay[k].count("{name}") != 1:
                errors.append(f"layout.{k} must contain {{name}} once")
    if "svg" not in lay and "svg_styles" not in lay:
        errors.append("layout.svg (or svg_styles) is required")
    if lay.get("reader", "sidecar") not in R.READERS:
        errors.append(f"layout.reader must be one of {sorted(R.READERS)}")
    keys = [lic.get("key") for lic in r.get("licences", [])]
    if not keys or len(set(keys)) != len(keys):
        errors.append("licences must be a non-empty list with unique keys")
    if r.get("default_licence") not in keys:
        errors.append("default_licence must be one of the licences")
    for lic in r.get("licences", []):
        if set(lic) != P.LICENCE_KEYS:
            errors.append(f"licence {lic.get('key')}: needs exactly {sorted(P.LICENCE_KEYS)}")
        elif lic["text"] not in r.get("licence_files", {}):
            errors.append(f"licence {lic['key']}: text {lic['text']} is not in licence_files")
    for lic in r.get("licences", []):
        try:
            render_credit(lic.get("credit", ""), {"i": "x"}, {"name": "", "version": "", "upstream": {}})
        except (KeyError, IndexError, ValueError):
            errors.append(f"licence {lic.get('key')}: credit uses a placeholder other than name, id, author, set, version")
    for o in r.get("overrides", []):
        if o.get("licence") not in keys:
            errors.append(f"override licence {o.get('licence')!r} is not one of the licences")
    if errors:
        fail("recipe: " + "; ".join(errors))


def slug(name: str) -> str:
    """Lowercase ASCII letters and digits with single dashes; accents folded (Dürr -> durr)."""
    folded = "".join(c for c in unicodedata.normalize("NFKD", name) if not unicodedata.combining(c))
    out = []
    for ch in folded.lower():
        if "a" <= ch <= "z" or "0" <= ch <= "9":
            out.append(ch)
        elif out and out[-1] != "-":
            out.append("-")
    return "".join(out).strip("-")


# --- reading the upstream archive ------------------------------------------------


def verify_source(path: Path, upstream: dict) -> None:
    if upstream["format"] == "dir":
        # A sparse checkout of a pinned commit (Material Symbols): git checked
        # every blob against the commit; the recipe pins what was checked out.
        # every file is checked against the manifest pin as it is read (read_archive)
        if not path.is_dir():
            fail(f"{path}: the recipe's format is dir, not a folder")
        return
    size = path.stat().st_size
    if size != upstream["size"]:
        fail(f"{path}: {size} bytes, the recipe pins {upstream['size']}; refusing to open it")
    digest, _ = P.sha256_file(path)
    if digest != upstream["sha256"]:
        fail(f"{path}: sha256 {digest}, the recipe pins {upstream['sha256']}; refusing to open it")


def fetch(url: str, dest_dir: Path, sha256: str, size: int) -> Path:
    """Download url into a new empty dest_dir, checking size and sha256 while it streams."""
    if not url.startswith("https://") or any(p in url for p in FORBIDDEN_URL_PARTS) or url.endswith("/latest"):
        fail(f"{url}: not a pinned https URL")
    if dest_dir.exists() and any(dest_dir.iterdir()):
        fail(f"{dest_dir}: must be new or empty")
    dest_dir.mkdir(parents=True, exist_ok=True)

    class HttpsOnly(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            if not newurl.startswith("https://"):
                raise P.PackError(f"redirect to {newurl}: not https")
            return super().redirect_request(req, fp, code, msg, headers, newurl)

    opener = urllib.request.build_opener(HttpsOnly)
    out = dest_dir / url.rsplit("/", 1)[-1]
    with opener.open(url, timeout=60) as resp:
        copy_verified(resp, out, sha256, size)
    return out


def copy_verified(stream, out: Path, sha256: str, size: int) -> None:
    h = hashlib.sha256()
    n = 0
    with open(out, "xb") as f:
        while chunk := stream.read(1 << 16):
            n += len(chunk)
            if n > size:
                f.close()
                out.unlink()
                fail(f"download is larger than the pinned {size} bytes")
            h.update(chunk)
            f.write(chunk)
    if n != size or h.hexdigest() != sha256:
        out.unlink()
        fail(f"download is {n} bytes with sha256 {h.hexdigest()}; the recipe pins {size} and {sha256}")


def read_licence_files(r: dict, members: dict[str, bytes]) -> dict[str, bytes]:
    out = {}
    for dest, spec in r["licence_files"].items():
        P.check_member_name(dest)
        if not dest.startswith("LICENSES/"):
            fail(f"licence file {dest}: must be under LICENSES/")
        if "file" in spec:
            path = (r["_dir"] / spec["file"]).resolve()
            data = path.read_bytes()
        elif "member" in spec:
            if spec["member"] not in members:
                fail(f"licence file {dest}: {spec['member']} is not in the archive")
            data = members[spec["member"]]
        else:
            fail(f"licence file {dest}: needs file or member")
        got = hashlib.sha256(data).hexdigest()
        if got != spec["sha256"]:
            fail(f"licence file {dest}: sha256 {got}, the recipe pins {spec['sha256']}")
        out[dest] = data
    return out


def names_in_text(text: str, after: str, before: str) -> list[str]:
    """The comma-separated names between two markers (Lucide's list of Feather-derived icons)."""
    a = text.find(after)
    if a < 0:
        fail(f"override list: {after!r} not in the licence text")
    rest = text[a + len(after) :]
    b = rest.find(before)
    if b < 0:
        fail(f"override list: {before!r} not after {after!r}")
    names = [n.strip() for n in rest[:b].replace("\n", " ").split(",")]
    names = [n for n in names if n]
    if not names:
        fail("override list: empty")
    return names


def as_list(v) -> list:
    if v is None:
        return []
    return v if isinstance(v, list) else [v]


def clean_texts(values, drop: set[str] | None = None) -> list[str]:
    out: list[str] = []
    seen = set(drop or ())
    for v in values:
        if isinstance(v, dict):
            v = v.get("name")
        if not isinstance(v, str):
            continue
        t = " ".join(v.split())
        if not t or len(t) > P.TEXT_MAX or t.lower() in seen:
            continue
        seen.add(t.lower())
        out.append(t)
    return out[: P.LIST_MAX]


# --- building --------------------------------------------------------------------


def build(r: dict, source: Path, out_dir: Path) -> dict:
    """Build the pack; returns the report (also the data the tests check)."""
    up = r["upstream"]
    verify_source(source, up)
    rd = R.READERS[r["layout"].get("reader", "sidecar")](r)
    extra_members = {s["member"] for s in r["licence_files"].values() if "member" in s}
    svg_cap = r.get("svg_cap", P.SVG_CAP)
    read_cap = r.get("read_cap", svg_cap)
    styles = r.get("styles", [""])
    strip = bool(r.get("strip", False))

    oversize: dict[str, int] = {}
    members = P.read_archive(
        source, up["format"], lambda n: rd.want(n) or n in extra_members, member_cap=max(read_cap, P.META_CAP), oversize=oversize,
        pin=up if up["format"] == "dir" else None
    )
    licence_files = read_licence_files(r, members)
    licences = {lic["key"]: lic for lic in r["licences"]}
    default = r["default_licence"]

    rejected: dict[str, list[str]] = {}
    candidates = rd.candidates(members, rejected)

    # Every SVG file the reader can see ends up included, excluded or refused,
    # each with a reason: a file in scope that no candidate claims is refused.
    seen = sorted(m for m in members if rd.in_scope(m)) + sorted(m for m in oversize if rd.in_scope(m))
    claimed = {f for c in candidates for f in c["files"].values()} | rd.refused_files
    for m in seen:
        if m not in claimed:
            rejected.setdefault("SVG file outside the set's layout", []).append(rd.rel(m))
    disposition: dict[str, str] = {m: "refused" for m in seen if m not in claimed or m in rd.refused_files}

    def settle(c: dict, what: str) -> None:
        for f in c["files"].values():
            disposition[f] = what

    # Exclusions: rules from the recipe (docs/icon-sets.md), each must match
    # something, so a rule that no longer fits the set stops the build.
    excluded: list[dict] = []
    kept = []
    rules = r.get("exclude", [])
    hits = [0] * len(rules)
    for c in candidates:
        why = None
        for k, rule in enumerate(rules):
            if exclusion_matches(rule, c, members):
                why = rule["reason"]
                hits[k] += 1
                break
        if why:
            excluded.append({"path": c["path"], "reason": why})
            settle(c, "excluded")
        else:
            kept.append(c)
    for k, rule in enumerate(rules):
        if hits[k] == 0:
            fail(f"exclusion rule {rule} matches no icon")

    # Licence and creator written inside the file (RDF metadata), read before
    # stripping deletes them: a licence of another family than the folder's
    # excludes the icon; a creator other than the folder author is credited.
    disagreements: list[dict] = []
    creators: list[dict] = []
    unknown_licences: list[dict] = []
    if r.get("embedded_rights"):
        still = []
        for c in kept:
            first = next(iter(c["files"].values()))
            info = P.embedded_rights(members[first]) if first in members else {"licences": [], "creators": [], "rights": []}
            folder_key = r.get("licence_values", {}).get(str(c["meta"]["licence"]), r["default_licence"])
            spdx = licences_by_key(r)[folder_key]["spdx"]
            folder_family = P.SPDX_FAMILY.get(spdx, spdx)
            other = []
            for url in info["licences"]:
                fam = P.licence_family(url)
                if fam is None:
                    unknown_licences.append({"path": c["path"], "licence": url})
                elif fam != folder_family:
                    other.append(url)
            if other:
                reason = "licence in the file disagrees with its folder"
                excluded.append({"path": c["path"], "reason": reason})
                disagreements.append({"path": c["path"], "folder": spdx, "file": ", ".join(other)})
                settle(c, "excluded")
                continue
            author = c["meta"]["author"] or ""
            for name in info["creators"]:
                if _same_person(name, author):
                    continue
                c["embedded_creator"] = name
                creators.append({"path": c["path"], "creator": name, "folder_author": author})
                break
            still.append(c)
        kept = still

    skipped: list[str] = []
    live = []
    for c in kept:
        if r.get("skip_deprecated") and c["meta"]["deprecated"]:
            skipped.append(slug(c["name"]))
            settle(c, "skipped")
        else:
            live.append(c)

    # Ids, before the SVG check so they never depend on which icons are refused:
    # the upstream name made safe. Names that collide take the reader's
    # tie-breaker (Bioicons' author, Reactome's R-ICO number) when the recipe
    # allows, then a number, in path order; otherwise a collision stops the build.
    by_base: dict[str, list] = {}
    for c in live:
        # A name with no letters or digits ("!") falls back to the display name.
        base = (slug(c["name"]) or slug(c["meta"]["name"] or ""))[: P.ID_MAX].strip("-")
        if not P.is_icon_id(base):
            rejected.setdefault("name gives no usable id", []).append(c["path"])
            settle(c, "refused")
            continue
        by_base.setdefault(base, []).append(c)
    renamed: list[str] = []
    named: list[tuple[str, dict]] = []
    taken: set[str] = set()
    for base in sorted(by_base):
        group = sorted(by_base[base], key=lambda c: c["path"])
        if len(group) > 1 and not r.get("id_collisions"):
            fail(f"{[c['path'] for c in group]} all become id {base}")
        for c in group:
            icon_id = base
            if len(group) > 1:
                suffix = slug(c.get("disambig") or c["meta"]["author"] or "")
                icon_id = (base[: P.ID_MAX - len(suffix) - 1] + "-" + suffix).strip("-")
                n = 2
                while icon_id in taken or icon_id in by_base:
                    icon_id = f"{base}-{n}"
                    n += 1
                renamed.append(f"{c['path']} -> {icon_id}")
            taken.add(icon_id)
            named.append((icon_id, c))

    stripped: dict[str, int] = {}
    n_stripped = 0
    dropped_styles: dict[str, list[str]] = {}
    icons: dict[str, dict] = {}
    files_of: dict[str, dict[str, bytes]] = {}
    alias_of: dict[str, list[str]] = {}
    authors: dict[str, str] = {}
    for icon_id, c in sorted(named):
        label = c["path"]
        bodies: dict[str, bytes] = {}
        box = None
        why = None
        changed = False
        for style in styles:
            member = c["files"].get(style)
            if member is None:
                continue
            disposition[member] = "refused"
            if member in oversize:
                why = why or f"larger than {read_cap} bytes upstream"
                continue
            try:
                if strip:
                    body, (w, h), changes = P.clean_svg(members[member], read_cap)
                else:
                    body, (w, h) = P.check_svg(members[member], read_cap)
                    changes = []
            except P.SvgRejected as e:
                why = why or str(e)
                continue
            if len(body) > svg_cap:
                why = why or f"larger than {svg_cap} bytes"
                continue
            if box is None:
                box = [_num(w), _num(h)]
            elif [_num(w), _num(h)] != box:
                dropped_styles.setdefault(f"viewBox differs from the first style ({style})", []).append(label)
                continue
            bodies[style] = body
            disposition[member] = "included"
            if changes:
                changed = True
                for what in change_kinds(changes):
                    stripped[what] = stripped.get(what, 0) + 1
        if not bodies:
            rejected.setdefault(_reason(why or "no SVG in any style"), []).append(label)
            continue
        if why and len(bodies) < len([s for s in styles if s in c["files"]]):
            dropped_styles.setdefault(_reason(why), []).append(label)
        if changed:
            n_stripped += 1
        meta = c["meta"]
        entry: dict = {"i": icon_id}
        display = " ".join((meta["name"] or "").split())
        # The upstream name keeps its case and word breaks for display (and the
        # credit line) whenever it differs from the id in any way.
        if display and display != icon_id.replace("-", " "):
            entry["n"] = display[: P.TEXT_MAX]
        name_text = entry.get("n", icon_id.replace("-", " ")).lower()
        tags = clean_texts(meta["tags"], {name_text})
        aliases = clean_texts(meta["aliases"], {icon_id, name_text})
        cats = clean_texts(meta["categories"])
        if tags:
            entry["t"] = tags
        if aliases:
            entry["s"] = aliases
        if cats:
            entry["c"] = cats
        lic = default
        if meta["licence"] is not None:
            mapped = r.get("licence_values", {}).get(str(meta["licence"]))
            if mapped is None:
                rejected.setdefault(f"unknown licence {meta['licence']!r}", []).append(c["path"])
                for f in c["files"].values():
                    disposition[f] = "refused"
                continue
            lic = mapped
        entry["_lic"] = lic
        entry["_author_raw"] = meta["author"]
        if isinstance(meta["author"], str) and meta["author"].strip():
            entry["a"] = " ".join(meta["author"].split())[: P.TEXT_MAX]
            if meta["author_url"]:
                authors[entry["a"]] = meta["author_url"]
        if isinstance(meta["credit"], str):
            entry["_credit"] = " ".join(meta["credit"].split())
        if c.get("embedded_creator"):
            entry["_creator"] = c["embedded_creator"]
        if r.get("path_in_index"):
            entry["p"] = c["path"]
        if styles != [""]:
            entry["v"] = sum(1 << k for k, s in enumerate(styles) if s in bodies)
        entry["b"] = box
        icons[icon_id] = entry
        files_of[icon_id] = bodies
        for a in aliases:
            if icon_id not in alias_of.setdefault(slug(a), []):
                alias_of[slug(a)].append(icon_id)

    unaccounted = [m for m in seen if m not in disposition]
    if unaccounted:
        fail(f"{len(unaccounted)} SVG files neither included, excluded nor refused: {unaccounted[:5]}")
    file_counts = {k: sum(1 for v in disposition.values() if v == k) for k in ("included", "excluded", "refused", "skipped")}

    n_rejected = sum(len(v) for v in rejected.values())
    if n_rejected > r.get("max_rejected", 0):
        detail = "; ".join(f"{k}: {len(v)} ({', '.join(v[:5])})" for k, v in sorted(rejected.items()))
        fail(f"{n_rejected} icons rejected, the recipe allows {r.get('max_rejected', 0)}: {detail}")

    # Per-icon licence overrides: by id, or by an alias (Lucide's Feather list
    # uses the old names, which are aliases now), or by author. An unresolved
    # name stops the build: a licence list that no longer matches the set is a
    # recipe bug. An alias two icons share gives the licence to both, and the
    # report says so.
    override_report = []
    for o in r.get("overrides", []):
        hit: set[str] = set()
        if "authors" in o:
            wanted = set(o["authors"])
            for icon_id, e in icons.items():
                if e["_author_raw"] in wanted and e["_lic"] == o.get("from", e["_lic"]):
                    e["_lic"] = o["licence"]
                    hit.add(icon_id)
            if not hit:
                fail(f"override {o['licence']}: no icon by {sorted(wanted)}")
            override_report.append(
                {"licence": o["licence"], "names": 0, "by_id": 0, "by_alias": 0, "shared_aliases": {}, "icons": len(hit)}
            )
            continue
        names = list(o.get("names", []))
        if "names_in_text" in o:
            spec = o["names_in_text"]
            text = licence_files[spec["file"]].decode("utf-8")
            names += names_in_text(text, spec["after"], spec["before"])
        direct = via_alias = 0
        unresolved = []
        shared: dict[str, list[str]] = {}
        for n in names:
            s = slug(n)
            if s in icons:
                icons[s]["_lic"] = o["licence"]
                hit.add(s)
                direct += 1
            elif s in alias_of:
                for icon_id in alias_of[s]:
                    icons[icon_id]["_lic"] = o["licence"]
                    hit.add(icon_id)
                if len(alias_of[s]) > 1:
                    shared[n] = list(alias_of[s])
                via_alias += 1
            elif s in skipped or any(n in v or s in v for v in rejected.values()):
                unresolved.append(f"{n} (skipped or rejected)")
            else:
                unresolved.append(n)
        if unresolved:
            fail(f"override {o['licence']}: names not in the set: {unresolved}")
        override_report.append(
            {
                "licence": o["licence"],
                "names": len(names),
                "by_id": direct,
                "by_alias": via_alias,
                "shared_aliases": shared,
                "icons": len(hit),
            }
        )

    if not icons:
        fail("no icons found; check layout.svg against the archive")

    au = dict(sorted(authors.items()))
    index_icons = []
    per_licence: dict[str, int] = {}
    mask_count: dict[int, int] = {}
    for e in icons.values():
        if "v" in e:
            mask_count[e["v"]] = mask_count.get(e["v"], 0) + 1
    vd = max(sorted(mask_count), key=lambda m: mask_count[m]) if mask_count else None
    for icon_id in sorted(icons):
        e = icons[icon_id]
        lic = e.pop("_lic")
        e.pop("_author_raw")
        per_licence[lic] = per_licence.get(lic, 0) + 1
        if lic != default:
            e["l"] = lic
        if "v" in e and e["v"] == vd:
            del e["v"]
        # The credit line is stored only where it differs from the licence's
        # template, which the plugin renders the same way.
        template = licences[lic]["credit"]
        credit = e.pop("_credit", None)
        creator = e.pop("_creator", None)
        if ("{author}" in template or "{author_ref}" in template) and not e.get("a"):
            if not credit:
                fail(f"icon {icon_id}: licence {lic} credits {{author}} but the icon has none")
            e["cr"] = credit[: P.TEXT_MAX]
        elif creator and ("{author}" in template or "{author_ref}" in template):
            # The file names its creator: "by <creator>, in Bioicons under <folder author>".
            e["cr"] = render_credit(template, e, r, au, creator=creator)[: P.TEXT_MAX * 2]
        else:
            rendered = render_credit(template, e, r, au)
            if credit and credit != rendered:
                e["cr"] = credit[: P.TEXT_MAX]
        ordered = {k: e[k] for k in P.ICON_KEY_ORDER if k in e}
        index_icons.append(ordered)

    svg_path = P.SVG_PATH if styles == [""] else P.SVG_STYLE_PATH
    index = {
        "v": P.SCHEMA,
        "set": r["set"],
        "ver": r["version"],
        "l": default,
        "lic": {lic["key"]: lic["spdx"] for lic in r["licences"]},
        "svg": svg_path,
    }
    if styles != [""]:
        index["st"] = styles
        index["vd"] = vd
    if r.get("source"):
        index["u"] = r["source"]
    if au:
        index["au"] = au
    index["icons"] = index_icons
    index_bytes = dumps(index)
    if len(index_bytes) > P.INDEX_CAP:
        fail(f"index.json would be {len(index_bytes)} bytes, over the {P.INDEX_CAP} byte cap")

    meta = {
        "schema": P.SCHEMA,
        "set": r["set"],
        "name": r["name"],
        "version": r["version"],
    }
    if r.get("home"):
        meta["home"] = r["home"]
    meta["built"] = r["built"]
    meta["upstream"] = {k: up[k] for k in ("version", "url", "sha256", "size") if k in up}
    meta["index"] = {"path": "index.json", "sha256": hashlib.sha256(index_bytes).hexdigest(), "bytes": len(index_bytes)}
    meta["svg"] = svg_path
    if r.get("source"):
        meta["source"] = r["source"]
    meta["counts"] = {
        "icons": len(index_icons),
        "licences": dict(sorted(per_licence.items())),
        "skipped_deprecated": len(skipped),
        "rejected": n_rejected,
    }
    if excluded:
        meta["counts"]["excluded"] = len(excluded)
    if n_stripped:
        meta["counts"]["stripped"] = n_stripped
    meta["licences"] = [{k: lic[k] for k in sorted(P.LICENCE_KEYS)} for lic in r["licences"]]
    if excluded:
        meta["excluded"] = sorted(excluded, key=lambda x: x["path"])

    files: dict[str, tuple[bytes, int]] = {
        "pack.json": (dumps(meta, indent=True), FILE_MODE),
        "index.json": (index_bytes, FILE_MODE),
    }
    for dest, data in licence_files.items():
        files[dest] = (data, FILE_MODE)
    for icon_id in sorted(icons):
        for style, body in files_of[icon_id].items():
            files[P.svg_file(icon_id, style)] = (body, FILE_MODE)

    out_dir.mkdir(parents=True, exist_ok=True)
    out = out_dir / f"pptx-icons-{r['set']}-{r['version']}.zip"
    write_zip(out, files)
    pack = P.load_pack(out)
    digest, size = P.sha256_file(out)
    return {
        "path": out,
        "sha256": digest,
        "size": size,
        "icons": len(index_icons),
        "files": sum(len(b) for b in files_of.values()),
        "index_bytes": len(index_bytes),
        "licences": meta["counts"]["licences"],
        "skipped_deprecated": skipped,
        "rejected": rejected,
        "excluded": excluded,
        "stripped": stripped,
        "n_stripped": n_stripped,
        "dropped_styles": dropped_styles,
        "renamed": renamed,
        "file_counts": file_counts,
        "seen_files": len(seen),
        "licence_disagreements": disagreements,
        "creator_differences": creators,
        "unknown_embedded_licences": unknown_licences,
        "candidates": len(candidates),
        "overrides": override_report,
        "directives": getattr(rd, "directives", {"extends": 0, "group": 0}),
        "warnings": pack.warnings,
        "recipe": r,
    }


def change_kinds(changes: list[str]) -> list[str]:
    """clean_svg's change notes without their counts: "removed 3 metadata" -> "removed metadata"."""
    out = []
    for ch in changes:
        if ch.startswith("removed "):
            out += ["removed " + part.split(" ", 1)[1] for part in ch[len("removed ") :].split(", ")]
        elif ch[:1].isdigit():
            out.append(ch.split(" ", 1)[1])
        else:
            out.append(ch)
    return out


def _reason(text: str) -> str:
    """A rejection reason without the per-file detail, so the report groups them."""
    cut = text.find(" (")
    return text if cut < 0 or text.startswith("embedded") else text[:cut]


def licences_by_key(r: dict) -> dict[str, dict]:
    return {lic["key"]: lic for lic in r["licences"]}


def _same_person(a: str, b: str) -> bool:
    """Names equal up to case, spaces, dashes and underscores."""
    def key(x: str) -> str:
        return "".join(ch for ch in x.lower() if ch.isalnum())
    return key(a) == key(b)


def contains_logo_element(data: bytes, word: str) -> bool:
    """An element whose id or class contains `word` (an SIB or PacBio logo drawn into the icon)."""
    try:
        root = P._parse_for_cleaning(data, [])
    except P.SvgRejected:
        return False
    for el in root.iter():
        for attr in ("id", "class"):
            if word in (el.get(attr) or "").lower():
                return True
    return False


def exclusion_matches(rule: dict, c: dict, members: dict[str, bytes] | None = None) -> bool:
    """One exclusion rule: groups, name_prefix, name_contains (case-insensitive), names, path_suffixes,
    element_contains (an element id or class in the default file)."""
    name = c["name"]
    if "element_contains" in rule:
        first = next(iter(c["files"].values()))
        return bool(members) and first in members and contains_logo_element(members[first], rule["element_contains"].lower())
    if "groups" in rule:
        return c["meta"]["group"] in rule["groups"]
    if "name_prefix" in rule:
        return name.lower().startswith(rule["name_prefix"].lower())
    if "name_contains" in rule:
        return rule["name_contains"].lower() in name.lower()
    if "names" in rule:
        return name in rule["names"]
    if "path_suffixes" in rule:
        return any(c["path"].endswith(sfx) for sfx in rule["path_suffixes"])
    fail(f"exclusion rule {rule}: needs groups, name_prefix, name_contains, names or path_suffixes")
    return False


def render_credit(
    template: str, entry: dict, r: dict, authors: dict[str, str] | None = None, creator: str | None = None
) -> str:
    """The credit template's placeholders: {name} {id} {author} {author_ref} {set} {version} (upstream's).

    {author_ref} is "author (author URL)" when the index's author table has a
    URL for the author, else the author alone. With `creator` (named inside the
    file), both read "<creator>, in Bioicons under <author ref>".
    """
    author = entry.get("a", "")
    url = (authors or {}).get(author)
    ref = f"{author} ({url})" if url else author
    if creator:
        author = ref = f"{creator}, in {r['name']} under {ref}"
    return template.format(
        name=entry.get("n", entry["i"].replace("-", " ")),
        id=entry["i"],
        author=author,
        author_ref=ref,
        set=r["name"],
        version=r["upstream"].get("version", r["version"]),
    )


def _num(x: float):
    return int(x) if float(x).is_integer() else x


def dumps(obj, indent: bool = False) -> bytes:
    if indent:
        text = json.dumps(obj, ensure_ascii=False, indent=1, sort_keys=False)
    else:
        text = json.dumps(obj, ensure_ascii=False, separators=(",", ":"), sort_keys=False)
    return (text + "\n").encode("utf-8")


def write_zip(out: Path, files: dict[str, tuple[bytes, int]]) -> None:
    """Same files in, same bytes out: sorted names, fixed time, Unix modes, deflate level 9."""
    fd, tmp = tempfile.mkstemp(prefix=".pack-", dir=out.parent)
    os.close(fd)
    try:
        with zipfile.ZipFile(tmp, "w") as zf:
            for name in sorted(files):
                data, mode = files[name]
                zi = zipfile.ZipInfo(name, ZIP_TIME)
                zi.compress_type = zipfile.ZIP_DEFLATED
                zi.create_system = 3
                zi.external_attr = mode << 16
                zf.writestr(zi, data, compresslevel=9)
        os.replace(tmp, out)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise


# --- the report ------------------------------------------------------------------


def toml_block(rep: dict) -> str:
    """The [[tools]] entry the planned host addition would take: a data-only
    download, no programs, one platform-independent artifact. Today's host
    refuses it (programs required, one artifact per platform); see docs/icon-packs.md."""
    r = rep["recipe"]
    url = f"{RELEASES}/icons-{r['set']}-{r['version']}/pptx-icons-{r['set']}-{r['version']}.zip"
    lines = [
        "# Proposed shape for the host's planned data-only tools; today's host does not accept it.",
        "[[tools]]",
        f'id = "icons-{r["set"]}"',
        f'name = "{r["name"] if "icon" in r["name"].lower() else r["name"] + " icons"}"',
        f'version = "{r["version"]}"',
    ]
    if r.get("home"):
        lines.append(f'home = "{r["home"]}"')
    lines += [
        "",
        "[[tools.artifacts]]",
        'platform = "any"',
        f'url = "{url}"',
        f'sha256 = "{rep["sha256"]}"',
        f"size = {rep['size']}",
        'unpack = "zip"',
    ]
    return "\n".join(lines)


def print_report(rep: dict) -> None:
    n = rep["icons"]
    print(f"pack     {rep['path']}")
    print(f"sha256   {rep['sha256']}")
    print(f"size     {rep['size']} bytes")
    print(f"icons    {n}  ({', '.join(f'{k} {v}' for k, v in rep['licences'].items())})")
    if rep["recipe"].get("styles", [""]) != [""]:
        print(f"svgs     {rep['files']} over styles {', '.join(rep['recipe']['styles'])}")
    print(f"index    {rep['index_bytes']} bytes ({rep['index_bytes'] / n:.0f} per icon; cap {P.INDEX_CAP})")
    print(f"upstream {rep['candidates']} icons found")
    by_reason: dict[str, int] = {}
    for x in rep["excluded"]:
        by_reason[x["reason"]] = by_reason.get(x["reason"], 0) + 1
    print(f"excluded {len(rep['excluded'])}")
    for reason, count in by_reason.items():
        print(f"  {count:5}  {reason}")
    print(f"skipped  {len(rep['skipped_deprecated'])} deprecated")
    print(f"stripped {rep['n_stripped']} icons shipped modified (editor data removed)")
    for what, count in sorted(rep["stripped"].items(), key=lambda kv: (-kv[1], kv[0])):
        print(f"  {count:5}  {what}")
    print(f"rejected {sum(len(v) for v in rep['rejected'].values())}")
    for reason, ids in sorted(rep["rejected"].items(), key=lambda kv: (-len(kv[1]), kv[0])):
        print(f"  {len(ids):5}  {reason} ({', '.join(ids[:3])}{' ...' if len(ids) > 3 else ''})")
    for reason, ids in sorted(rep["dropped_styles"].items()):
        print(f"style dropped: {reason}: {len(ids)} ({', '.join(ids[:3])}{' ...' if len(ids) > 3 else ''})")
    fc = rep["file_counts"]
    print(
        f"files    {rep['seen_files']} SVG files seen: {fc['included']} included, {fc['excluded']} excluded,"
        f" {fc['refused']} refused, {fc['skipped']} skipped; unaccounted: 0"
    )
    if rep["licence_disagreements"]:
        print("licence in the file disagrees with its folder (excluded):")
        for x in rep["licence_disagreements"]:
            print(f"         {x['path']}: folder {x['folder']}, file {x['file']}")
    if rep["creator_differences"]:
        print("creator named in the file differs from the folder author (credited both):")
        for x in rep["creator_differences"]:
            print(f"         {x['path']}: {x['creator']} (folder {x['folder_author']})")
    for x in rep["unknown_embedded_licences"]:
        print(f"unrecognised embedded licence (kept): {x['path']}: {x['licence']}")
    if rep["renamed"]:
        print(f"renamed  {len(rep['renamed'])} icons whose names collide (author or number added)")
    for o in rep["overrides"]:
        if o["names"]:
            print(
                f"override {o['licence']}: {o['names']} names ({o['by_id']} by id, {o['by_alias']} by alias)"
                f" -> {o['icons']} icons"
            )
        else:
            print(f"override {o['licence']}: {o['icons']} icons by author")
        for alias, ids in o["shared_aliases"].items():
            print(f"  alias {alias} is shared by {len(ids)} icons, all take {o['licence']}: {', '.join(ids)}")
    d = rep["directives"]
    if d["extends"] or d["group"]:
        print(f"resolved {d['extends']} $extends and {d['group']} $group directives")
    for w in rep["warnings"]:
        print(f"warning  {w}")
    print(f"zlib     {zlib.ZLIB_VERSION} (byte-identical rebuilds need the same deflate implementation)")
    print()
    print(toml_block(rep))


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Build an icon pack from a set recipe.")
    ap.add_argument("recipe", type=Path)
    src = ap.add_mutually_exclusive_group(required=True)
    src.add_argument("--source", type=Path, help="the upstream archive, already downloaded")
    src.add_argument("--fetch", type=Path, metavar="DIR", help="download the pinned archive into this new empty folder")
    ap.add_argument("--out", type=Path, default=HERE / "out")
    args = ap.parse_args(argv)
    try:
        r = load_recipe(args.recipe)
        source = args.source
        if args.fetch:
            up = r["upstream"]
            source = fetch(up["url"], args.fetch, up["sha256"], up["size"])
        rep = build(r, source, args.out)
    except P.PackError as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    print_report(rep)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
