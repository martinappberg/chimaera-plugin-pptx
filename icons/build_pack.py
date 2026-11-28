"""Build an icon pack from a set recipe (docs/icon-packs.md).

    python -I icons/build_pack.py icons/sets/lucide.json --source lucide-icons-1.83.0.zip [--out DIR] [--reader]
    python -I icons/build_pack.py icons/sets/lucide.json --fetch NEW_EMPTY_DIR [--out DIR]

--source is an upstream archive already downloaded; its sha256 and size are
checked against the recipe before it is opened. --fetch downloads the pinned
URL itself (https only, size-capped, sha256 checked while it streams) into a
new empty folder. Nothing from the archive is extracted to disk or run.

Writes <out>/pptx-icons-<set>-<version>.zip (default out: icons/out/), a
deterministic zip: sorted entries, fixed timestamps and permissions, deflate
level 9. Prints its sha256, size, counts and a [[tools]] block for plugin.toml.
--reader adds bin/deck-icons-<set>, the shell reader for route A (off by default).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import tempfile
import urllib.request
import zipfile
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))  # isolated mode (-I) leaves the script's folder off sys.path

from icons import pack as P  # noqa: E402

RELEASES = "https://github.com/martinappberg/chimaera-plugin-pptx/releases/download"
PLATFORMS = ("linux-x86_64", "linux-aarch64", "macos-x86_64", "macos-aarch64")
ZIP_TIME = (1980, 1, 1, 0, 0, 0)
FILE_MODE = 0o100644
EXEC_MODE = 0o100755
DOWNLOAD_CAP = 2 << 30  # the host's per-artifact limit; a recipe's size is checked against it
FORBIDDEN_URL_PARTS = ("/latest/", "/daily/", "/nightly/", "/main/", "/master/")

RECIPE_KEYS = {
    "recipe", "set", "name", "version", "home", "built", "upstream", "layout", "skip_deprecated",
    "source", "svg_cap", "max_rejected", "licence_files", "licences", "default_licence",
    "licence_values", "overrides",
}

# Route A's reader (docs/icon-packs.md). Kept to what one can audit at a glance:
# no eval, no network, arguments limited to [a-z0-9-], copies only from this
# pack's own folder into the job's working directory.
READER = """#!/bin/sh
# deck-icons-{set}: copy files from this icon pack into the current directory.
#   deck-icons-{set} index           -> ./pack.json ./index.json
#   deck-icons-{set} svg ID [ID ...] -> ./ID.svg for each ID
# Never writes through a link: an existing destination must be a plain file.
set -eu
LC_ALL=C
export LC_ALL
me=deck-icons-{set}
pack=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
for a in "$@"; do
  case $a in
    '' | *[!abcdefghijklmnopqrstuvwxyz0123456789-]*) echo "$me: bad argument: $a" >&2; exit 2 ;;
  esac
done
put() {{
  if [ -L "./$2" ] || {{ [ -e "./$2" ] && [ ! -f "./$2" ]; }}; then
    echo "$me: ./$2 exists and is not a plain file" >&2; exit 1
  fi
  cp -- "$1" "./$2"
}}
case ${{1:-}} in
  index)
    [ $# -eq 1 ] || {{ echo "$me: index takes no arguments" >&2; exit 2; }}
    put "$pack/pack.json" pack.json
    put "$pack/index.json" index.json
    ;;
  svg)
    shift
    [ $# -ge 1 ] || {{ echo "$me: svg needs at least one icon id" >&2; exit 2; }}
    for id in "$@"; do
      [ -f "$pack/svg/$id.svg" ] || {{ echo "$me: no icon $id" >&2; exit 1; }}
    done
    for id in "$@"; do
      put "$pack/svg/$id.svg" "$id.svg"
    done
    ;;
  *)
    echo "usage: $me index | svg ID [ID ...]" >&2
    exit 2
    ;;
esac
"""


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
    if up.get("format") not in ("zip", "tar", "tar.gz", "tar.xz"):
        errors.append("upstream.format must be zip, tar, tar.gz or tar.xz")
    lay = r.get("layout", {})
    for k in ("svg", "meta"):
        if k in lay and lay[k].count("{name}") != 1:
            errors.append(f"layout.{k} must contain {{name}} once")
    if "svg" not in lay:
        errors.append("layout.svg is required")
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


def split_pattern(pattern: str) -> tuple[str, str]:
    a, b = pattern.split("{name}")
    return a, b


def match_pattern(name: str, pattern: tuple[str, str]) -> str | None:
    a, b = pattern
    if name.startswith(a) and name.endswith(b) and len(name) > len(a) + len(b):
        mid = name[len(a) : len(name) - len(b)]
        if "/" not in mid:
            return mid
    return None


def slug(name: str) -> str:
    out = []
    for ch in name.lower():
        if "a" <= ch <= "z" or "0" <= ch <= "9":
            out.append(ch)
        elif out and out[-1] != "-":
            out.append("-")
    return "".join(out).strip("-")


# --- reading the upstream archive ------------------------------------------------


def verify_source(path: Path, upstream: dict) -> None:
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


def expand(metas: dict[str, dict], stem: str, key: str, counts: dict[str, int], depth: int = 0) -> list:
    """An icon's tags or categories with Lucide's directives resolved.

    "$extends:<icon>" takes that icon's list (recursively, at most 8 deep, so a
    cycle ends); "$group:<name>" becomes the tag "<name>" with dashes as spaces
    (the group tables are not in the release archive, its name is the meaning).
    """
    out = []
    for v in as_list(metas.get(stem, {}).get(key)):
        if isinstance(v, str) and v.startswith("$extends:"):
            counts["extends"] += 1
            target = v[len("$extends:") :]
            if depth < 8 and target in metas and target != stem:
                out += expand(metas, target, key, counts, depth + 1)
        elif isinstance(v, str) and v.startswith("$group:"):
            counts["group"] += 1
            out.append(v[len("$group:") :].replace("-", " "))
        else:
            out.append(v)
    return out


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


def build(r: dict, source: Path, out_dir: Path, reader: bool = False) -> dict:
    """Build the pack; returns the report (also the data the tests check)."""
    up = r["upstream"]
    verify_source(source, up)
    lay = r["layout"]
    svg_pat = split_pattern(lay["svg"])
    meta_pat = split_pattern(lay["meta"]) if "meta" in lay else None
    extra_members = {s["member"] for s in r["licence_files"].values() if "member" in s}
    svg_cap = r.get("svg_cap", P.SVG_CAP)

    def want(name: str) -> bool:
        return (
            match_pattern(name, svg_pat) is not None
            or (meta_pat is not None and match_pattern(name, meta_pat) is not None)
            or name in extra_members
        )

    members = P.read_archive(source, up["format"], want, member_cap=max(svg_cap, P.META_CAP))
    licence_files = read_licence_files(r, members)
    licences = {lic["key"]: lic for lic in r["licences"]}
    default = r["default_licence"]

    rejected: dict[str, list[str]] = {}
    skipped: list[str] = []
    icons: dict[str, dict] = {}
    bodies: dict[str, bytes] = {}
    alias_of: dict[str, list[str]] = {}
    upstream_names: dict[str, str] = {}
    stems = {}
    for name in sorted(members):
        stem = match_pattern(name, svg_pat)
        if stem is not None:
            stems[stem] = name
    metas: dict[str, dict] = {}
    meta_errors: dict[str, str] = {}
    for stem in stems:
        metas[stem] = {}
        if meta_pat is None:
            continue
        mname = meta_pat[0] + stem + meta_pat[1]
        if mname not in members:
            if lay.get("meta_required", False):
                meta_errors[stem] = "no metadata"
            continue
        try:
            meta = json.loads(members[mname])
        except (ValueError, RecursionError):
            meta_errors[stem] = "metadata not JSON"
            continue
        if not isinstance(meta, dict):
            meta_errors[stem] = "metadata not an object"
            continue
        metas[stem] = meta
    directives = {"extends": 0, "group": 0}

    for stem, name in stems.items():
        if stem in meta_errors:
            rejected.setdefault(meta_errors[stem], []).append(stem)
            continue
        meta = metas[stem]
        icon_id = slug(stem)
        if not P.is_icon_id(icon_id):
            rejected.setdefault("name gives no usable id", []).append(stem)
            continue
        if icon_id in icons:
            fail(f"{stem} and {upstream_names[icon_id]} both become id {icon_id}")
        if r.get("skip_deprecated") and meta.get("deprecated") is True:
            skipped.append(icon_id)
            continue
        try:
            body, (w, h) = P.check_svg(members[name], svg_cap)
        except P.SvgRejected as e:
            rejected.setdefault(str(e), []).append(icon_id)
            continue

        display = meta.get("name") if isinstance(meta.get("name"), str) else None
        entry: dict = {"i": icon_id}
        if display and " ".join(display.split()) != icon_id.replace("-", " "):
            entry["n"] = " ".join(display.split())[: P.TEXT_MAX]
        name_text = entry.get("n", icon_id.replace("-", " ")).lower()
        tags = clean_texts(expand(metas, stem, "tags", directives), {name_text})
        aliases = clean_texts(as_list(meta.get("aliases")), {icon_id, name_text})
        cat_key = "categories" if "categories" in meta else "category"
        cats = clean_texts(expand(metas, stem, cat_key, directives))
        if tags:
            entry["t"] = tags
        if aliases:
            entry["s"] = aliases
        if cats:
            entry["c"] = cats
        lic = default
        upstream_lic = meta.get("licence", meta.get("license"))
        if upstream_lic is not None:
            mapped = r.get("licence_values", {}).get(str(upstream_lic))
            if mapped is None:
                rejected.setdefault(f"unknown licence {upstream_lic!r}", []).append(icon_id)
                continue
            lic = mapped
        entry["_lic"] = lic
        author = meta.get("author")
        if isinstance(author, str) and author.strip():
            entry["a"] = " ".join(author.split())[: P.TEXT_MAX]
        if isinstance(meta.get("credit"), str):
            entry["_credit"] = " ".join(meta["credit"].split())
        entry["b"] = [_num(w), _num(h)]
        icons[icon_id] = entry
        bodies[icon_id] = body
        upstream_names[icon_id] = stem
        for a in aliases:
            if icon_id not in alias_of.setdefault(slug(a), []):
                alias_of[slug(a)].append(icon_id)

    n_rejected = sum(len(v) for v in rejected.values())
    if n_rejected > r.get("max_rejected", 0):
        detail = "; ".join(f"{k}: {len(v)} ({', '.join(v[:5])})" for k, v in sorted(rejected.items()))
        fail(f"{n_rejected} icons rejected, the recipe allows {r.get('max_rejected', 0)}: {detail}")

    # Per-icon licence overrides: by id, or by an alias (Lucide's Feather list
    # uses the old names, which are aliases now). An unresolved name stops the
    # build: a licence list that no longer matches the set is a recipe bug. An
    # alias two icons share gives the licence to both, and the report says so.
    override_report = []
    for o in r.get("overrides", []):
        names = list(o.get("names", []))
        if "names_in_text" in o:
            spec = o["names_in_text"]
            text = licence_files[spec["file"]].decode("utf-8")
            names += names_in_text(text, spec["after"], spec["before"])
        direct = via_alias = 0
        unresolved = []
        shared: dict[str, list[str]] = {}
        hit: set[str] = set()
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
            elif s in skipped or any(s in v for v in rejected.values()):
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

    index_icons = []
    per_licence: dict[str, int] = {}
    for icon_id in sorted(icons):
        e = icons[icon_id]
        lic = e.pop("_lic")
        per_licence[lic] = per_licence.get(lic, 0) + 1
        if lic != default:
            e["l"] = lic
        # The credit line is stored only where it differs from the licence's
        # template, which the plugin renders the same way.
        template = licences[lic]["credit"]
        credit = e.pop("_credit", None)
        if "{author}" in template and not e.get("a"):
            if not credit:
                fail(f"icon {icon_id}: licence {lic} credits {{author}} but the icon has none")
            e["cr"] = credit[: P.TEXT_MAX]
        else:
            rendered = render_credit(template, e, r)
            if credit and credit != rendered:
                e["cr"] = credit[: P.TEXT_MAX]
        ordered = {k: e[k] for k in ("i", "n", "t", "s", "c", "l", "a", "cr", "u", "b") if k in e}
        index_icons.append(ordered)

    index = {
        "v": P.SCHEMA,
        "set": r["set"],
        "ver": r["version"],
        "l": default,
        "lic": {lic["key"]: lic["spdx"] for lic in r["licences"]},
        "svg": P.SVG_PATH,
    }
    if r.get("source"):
        index["u"] = r["source"]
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
    meta["svg"] = P.SVG_PATH
    if r.get("source"):
        meta["source"] = r["source"]
    meta["counts"] = {
        "icons": len(index_icons),
        "licences": dict(sorted(per_licence.items())),
        "skipped_deprecated": len(skipped),
        "rejected": n_rejected,
    }
    meta["licences"] = [{k: lic[k] for k in sorted(P.LICENCE_KEYS)} for lic in r["licences"]]
    if reader:
        meta["reader"] = f"bin/deck-icons-{r['set']}"

    files: dict[str, tuple[bytes, int]] = {
        "pack.json": (dumps(meta, indent=True), FILE_MODE),
        "index.json": (index_bytes, FILE_MODE),
    }
    for dest, data in licence_files.items():
        files[dest] = (data, FILE_MODE)
    for icon_id in sorted(icons):
        files[f"svg/{icon_id}.svg"] = (bodies[icon_id], FILE_MODE)
    if reader:
        files[meta["reader"]] = (READER.format(set=r["set"]).encode("ascii"), EXEC_MODE)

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
        "index_bytes": len(index_bytes),
        "licences": meta["counts"]["licences"],
        "skipped_deprecated": skipped,
        "rejected": rejected,
        "overrides": override_report,
        "directives": directives,
        "warnings": pack.warnings,
        "recipe": r,
        "reader": reader,
    }


def render_credit(template: str, entry: dict, r: dict) -> str:
    """The credit template's placeholders: {name} {id} {author} {set} {version} (upstream's)."""
    return template.format(
        name=entry.get("n", entry["i"].replace("-", " ")),
        id=entry["i"],
        author=entry.get("a", ""),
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
    r = rep["recipe"]
    url = f"{RELEASES}/icons-{r['set']}-{r['version']}/pptx-icons-{r['set']}-{r['version']}.zip"
    lines = []
    if not rep["reader"]:
        lines.append("# Route B (needs the host change: programs optional for a data tool).")
        lines.append("# Today's host requires programs: build with --reader for route A.")
    lines += [
        "[[tools]]",
        f'id = "icons-{r["set"]}"',
        f'name = "{r["name"]} icons"',
        f'version = "{r["version"]}"',
        f'programs = ["deck-icons-{r["set"]}"]' if rep["reader"] else "programs = []",
    ]
    if r.get("home"):
        lines.append(f'home = "{r["home"]}"')
    for plat in PLATFORMS:
        lines += [
            "",
            "[[tools.artifacts]]",
            f'platform = "{plat}"',
            f'url = "{url}"',
            f'sha256 = "{rep["sha256"]}"',
            f"size = {rep['size']}",
            'unpack = "zip"',
        ]
        if rep["reader"]:
            lines.append('bin = "bin"')
    if rep["reader"]:
        lines += ["", "[[programs]]", f'name = "deck-icons-{r["set"]}"']
    return "\n".join(lines)


def print_report(rep: dict) -> None:
    n = rep["icons"]
    print(f"pack     {rep['path']}")
    print(f"sha256   {rep['sha256']}")
    print(f"size     {rep['size']} bytes")
    print(f"icons    {n}  ({', '.join(f'{k} {v}' for k, v in rep['licences'].items())})")
    print(f"index    {rep['index_bytes']} bytes ({rep['index_bytes'] / n:.0f} per icon; cap {P.INDEX_CAP})")
    print(f"skipped  {len(rep['skipped_deprecated'])} deprecated")
    print(f"rejected {sum(len(v) for v in rep['rejected'].values())}")
    for reason, ids in sorted(rep["rejected"].items()):
        print(f"  {reason}: {len(ids)} ({', '.join(ids[:8])}{' ...' if len(ids) > 8 else ''})")
    for o in rep["overrides"]:
        print(
            f"override {o['licence']}: {o['names']} names ({o['by_id']} by id, {o['by_alias']} by alias)"
            f" -> {o['icons']} icons"
        )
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
    ap.add_argument("--reader", action="store_true", help="add bin/deck-icons-<set> (route A)")
    args = ap.parse_args(argv)
    try:
        r = load_recipe(args.recipe)
        source = args.source
        if args.fetch:
            up = r["upstream"]
            source = fetch(up["url"], args.fetch, up["sha256"], up["size"])
        rep = build(r, source, args.out, reader=args.reader)
    except P.PackError as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    print_report(rep)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
