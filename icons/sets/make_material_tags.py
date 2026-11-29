"""Reduce Google Fonts' icon metadata to the tags file the Material Symbols recipe pins.

    python3 -I icons/sets/make_material_tags.py METADATA --source CHECKOUT \
        --url URL --fetched 2026-11-29T02:07:17Z [--recipe icons/sets/material-symbols.json] [--out FILE]

METADATA is the body of https://fonts.google.com/metadata/icons?incomplete=1&key=material_symbols
saved as downloaded (the URL google/material-design-icons' own update/update_symbols.py
reads): a ")]}'" line, then JSON with one entry per icon and family set. It is
untrusted: read as JSON only, size-capped, checked for shape. CHECKOUT is the
recipe's source folder; only its folder names are listed, to know which icons
the pack ships (the recipe's exclusion rules applied).

For each icon the pack ships: the entry for the Material Symbols families
(tags and categories); when the metadata has no Symbols entry for the name but
has a Material Icons entry of the same name, that entry's tags only (its
categories are another vocabulary). Tags are reduced to the words search can
use (icons/readers.py tag_words), so the file holds no word search would ignore.
Output is sorted and deterministic: the same metadata gives the same bytes.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))  # isolated mode (-I) leaves the script's folder off sys.path

from icons import build_pack as B  # noqa: E402
from icons import pack as P  # noqa: E402
from icons import readers as R  # noqa: E402

PREFIX = b")]}'\n"
METADATA_CAP = 64 << 20
SYMBOLS = frozenset({"Material Symbols Outlined", "Material Symbols Rounded", "Material Symbols Sharp"})
LICENCE = {
    "spdx": "Apache-2.0",
    "basis": (
        "The endpoint states no licence of its own. google/material-design-icons' README puts the icons "
        "and documentation under Apache-2.0, and its update scripts build the repository from this metadata; "
        "Google's Material Symbols guide says Material Symbols are available under Apache-2.0."
    ),
}


def fail(msg: str) -> None:
    raise P.PackError(msg)


def parse_metadata(data: bytes) -> list[dict]:
    if len(data) > METADATA_CAP:
        fail(f"metadata is {len(data)} bytes, over the {METADATA_CAP} byte cap")
    if not data.startswith(PREFIX):
        fail("metadata does not start with the )]}' line")
    try:
        doc = json.loads(data[len(PREFIX) :])
    except (ValueError, RecursionError) as e:
        fail(f"metadata is not JSON ({e})")
    if not isinstance(doc, dict) or not isinstance(doc.get("icons"), list):
        fail("metadata: no icons list")
    out = []
    for e in doc["icons"]:
        ok = (
            isinstance(e, dict)
            and isinstance(e.get("name"), str)
            and all(isinstance(e.get(k), list) and all(isinstance(x, str) for x in e[k]) for k in ("tags", "categories", "unsupported_families"))
        )
        if not ok:
            fail(f"metadata: an entry of the wrong shape: {str(e)[:120]}")
        out.append(e)
    return out


def shipped_names(recipe: dict, source: Path) -> list[str]:
    """Icon names in the checkout that have a file in some style and no exclusion rule."""
    root = recipe["layout"].get("root", "")
    patterns = list(recipe["layout"]["svg_styles"].values())
    styles = [R.Pattern(root + p) for p in patterns]
    web = source / (root + R.pattern_prefix(patterns[0]))  # "symbols/web/": one folder per icon name
    names = []
    for d in sorted(web.iterdir()):
        if d.is_symlink() or not d.is_dir():
            continue
        files = {}
        for k, pat in enumerate(styles):
            rel = pat.fill(name=d.name)
            if (source / rel).is_file():
                files[str(k)] = rel
        if not files:
            continue
        c = {"name": d.name, "path": d.name, "files": files, "meta": {"group": None}}
        if not any(B.exclusion_matches(rule, c) for rule in recipe.get("exclude", [])):
            names.append(d.name)
    return names


def reduce(entries: list[dict], names: list[str]) -> tuple[dict, dict]:
    symbols: dict[str, dict] = {}
    classic: dict[str, dict] = {}
    for e in entries:
        target = symbols if SYMBOLS - set(e["unsupported_families"]) else classic
        if e["name"] in target and target is symbols:
            fail(f"metadata: two Material Symbols entries for {e['name']}")
        target.setdefault(e["name"], e)
    icons: dict[str, dict] = {}
    counts = {"icons": len(names), "symbols_entry": 0, "material_icons_entry": 0, "no_entry": 0}
    for name in names:
        if name in symbols:
            e, cats = symbols[name], True
            counts["symbols_entry"] += 1
        elif name in classic:
            e, cats = classic[name], False
            counts["material_icons_entry"] += 1
        else:
            counts["no_entry"] += 1
            continue
        out = {}
        tags = R.tag_words(name, e["tags"])
        if len(tags) > P.LIST_MAX:
            fail(f"{name}: {len(tags)} tag words, over {P.LIST_MAX}")
        if tags:
            out["t"] = tags
        if cats:
            c = sorted({" ".join(x.split()) for x in e["categories"] if x.strip()})
            if c:
                out["c"] = c[: P.LIST_MAX]
        if out:
            icons[name] = out
    return icons, counts


def render(header: dict, icons: dict) -> bytes:
    """One icon per line, keys sorted: small diffs when the metadata changes."""
    lines = ["{", '"source": ' + json.dumps(header["source"], sort_keys=True) + ",", '"counts": ' + json.dumps(header["counts"], sort_keys=True) + ",", '"icons": {']
    items = sorted(icons.items())
    for k, (name, e) in enumerate(items):
        lines.append(json.dumps(name) + ": " + json.dumps(e, sort_keys=True) + ("," if k < len(items) - 1 else ""))
    lines += ["}", "}"]
    return ("\n".join(lines) + "\n").encode("ascii")


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Reduce Google Fonts' icon metadata to Material Symbols tags.")
    ap.add_argument("metadata", type=Path)
    ap.add_argument("--source", type=Path, required=True, help="the recipe's checked-out source folder")
    ap.add_argument("--url", required=True, help="the URL the metadata was fetched from")
    ap.add_argument("--fetched", required=True, help="when it was fetched (UTC, ISO 8601)")
    ap.add_argument("--recipe", type=Path, default=ROOT / "icons" / "sets" / "material-symbols.json")
    ap.add_argument("--out", type=Path, default=ROOT / "icons" / "sets" / "material-symbols-tags.json")
    args = ap.parse_args(argv)
    try:
        if not args.url.startswith("https://"):
            fail("--url must be https")
        data = args.metadata.read_bytes()
        entries = parse_metadata(data)
        recipe = json.loads(args.recipe.read_text(encoding="utf-8"))
        names = shipped_names(recipe, args.source)
        icons, counts = reduce(entries, names)
    except P.PackError as e:
        print(f"refused: {e}", file=sys.stderr)
        return 1
    counts["tagged"] = sum(1 for e in icons.values() if "t" in e)
    header = {
        "source": {
            "url": args.url,
            "fetched": args.fetched,
            "sha256": hashlib.sha256(data).hexdigest(),
            "bytes": len(data),
            "licence": LICENCE["spdx"],
            "licence_basis": LICENCE["basis"],
        },
        "counts": counts,
    }
    out = render(header, icons)
    json.loads(out)  # what we write must read back
    args.out.write_bytes(out)
    print(f"wrote {args.out}: {len(out)} bytes, sha256 {hashlib.sha256(out).hexdigest()}")
    print(json.dumps(counts, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
