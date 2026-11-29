#!/usr/bin/env python3
"""The file-side checks of the several-writers test (tests/writers/README.md).

    check.py <deck.pptx> <expect.json|->   prints one JSON object (with every marker's count); exit 0 when nothing failed

Two kinds of check:

- structure, from the package alone: no duplicate zip entries; every part has a
  content type and no override names a missing part; every internal
  relationship's target exists; no part is left over that no relationship
  reaches from the package root (an orphan); the slide list of
  ppt/presentation.xml has unique ids and r:ids and names exactly the slide
  parts in the file; shape ids are unique on every slide; every shape an
  animation targets exists on its slide.
- expectations, from what the writers were told (expect.json, written by
  rounds.mjs): every marker text answered as written is in the file exactly
  once (`text_once`), none answered as refused is in it (`text_absent`), the
  ones a later write may have replaced may be there or not (`text_any`), the
  same for shape names (`name_once`, `name_absent`), no marker is in the file
  that no answer accounts for, and per-round `checks` (below).

Standard library and lxml only.
"""
from __future__ import annotations

import json
import posixpath
import re
import sys
import zipfile
from collections import Counter

from lxml import etree

NS = {
    "p": "http://schemas.openxmlformats.org/presentationml/2006/main",
    "a": "http://schemas.openxmlformats.org/drawingml/2006/main",
    "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "pr": "http://schemas.openxmlformats.org/package/2006/relationships",
    "ct": "http://schemas.openxmlformats.org/package/2006/content-types",
    "asvg": "http://schemas.microsoft.com/office/drawing/2016/SVG/main",
}
R_ID = f"{{{NS['r']}}}id"
R_EMBED = f"{{{NS['r']}}}embed"
SLIDE_PART = re.compile(r"^ppt/slides/slide\d+\.xml$")
MARK = re.compile(r"\[W\d+-R\w+-B\w+(?:-[A-Z0-9]+)?\]")


def rels_of(z: zipfile.ZipFile, part: str) -> list[dict]:
    """The relationships of `part` ("" is the package root), targets resolved."""
    d, b = posixpath.split(part)
    name = posixpath.join(d, "_rels", b + ".rels") if part else "_rels/.rels"
    if name not in z.namelist():
        return []
    out = []
    for rel in etree.fromstring(z.read(name)).findall("pr:Relationship", NS):
        external = rel.get("TargetMode") == "External"
        t = rel.get("Target", "")
        if not external:
            t = t.lstrip("/") if t.startswith("/") else posixpath.normpath(posixpath.join(d, t))
        out.append({"id": rel.get("Id"), "type": rel.get("Type", "").rsplit("/", 1)[-1], "target": t, "external": external, "rels": name})
    return out


def structure(z: zipfile.ZipFile) -> tuple[list[str], dict]:
    problems: list[str] = []
    names = z.namelist()
    for n, c in Counter(names).items():
        if c > 1:
            problems.append(f"zip entry {n} is there {c} times")
    parts = {n for n in names if not n.endswith("/")}
    ct = etree.fromstring(z.read("[Content_Types].xml"))
    defaults = {d.get("Extension", "").lower() for d in ct.findall("ct:Default", NS)}
    overrides = {o.get("PartName", "").lstrip("/") for o in ct.findall("ct:Override", NS)}
    for p in sorted(parts - {"[Content_Types].xml"}):
        if p not in overrides and p.rsplit(".", 1)[-1].lower() not in defaults:
            problems.append(f"part {p} has no content type")
    for o in sorted(overrides - parts):
        problems.append(f"content-type override for {o}, which is not in the file")
    # Every internal relationship target exists; reachability from the root.
    reached = set()
    todo = [""]
    while todo:
        part = todo.pop()
        for rel in rels_of(z, part):
            if rel["external"]:
                continue
            if rel["target"] not in parts:
                problems.append(f"{rel['rels']} {rel['id']} ({rel['type']}) points at {rel['target']}, which is not in the file")
                continue
            if rel["target"] not in reached:
                reached.add(rel["target"])
                todo.append(rel["target"])
    # Relationship parts of parts nobody reaches are checked too.
    for n in sorted(parts):
        if n.endswith(".rels") and n != "_rels/.rels":
            src = posixpath.join(posixpath.dirname(posixpath.dirname(n)), posixpath.basename(n)[:-5])
            if src not in parts:
                problems.append(f"{n} belongs to {src}, which is not in the file")
    orphans = sorted(p for p in parts if p not in reached and p != "[Content_Types].xml" and not p.endswith(".rels"))
    for o in orphans:
        problems.append(f"orphan part {o}: no relationship reaches it")
    # The slide list.
    pres = etree.fromstring(z.read("ppt/presentation.xml"))
    prels = {r["id"]: r for r in rels_of(z, "ppt/presentation.xml")}
    ids = [s.get("id") for s in pres.findall("p:sldIdLst/p:sldId", NS)]
    rids = [s.get(R_ID) for s in pres.findall("p:sldIdLst/p:sldId", NS)]
    for v, c in Counter(ids).items():
        if c > 1:
            problems.append(f"slide id {v} is in the slide list {c} times")
    for v, c in Counter(rids).items():
        if c > 1:
            problems.append(f"r:id {v} is in the slide list {c} times")
    order = []
    for sid, rid in zip(ids, rids):
        rel = prels.get(rid)
        if not rel:
            problems.append(f"slide id {sid}: r:id {rid} is no relationship of presentation.xml")
            continue
        order.append((int(sid), rel["target"]))
    listed = [t for _, t in order]
    for t, c in Counter(listed).items():
        if c > 1:
            problems.append(f"slide part {t} is listed {c} times")
    in_file = {p for p in parts if SLIDE_PART.match(p)}
    for p in sorted(in_file - set(listed)):
        problems.append(f"slide part {p} is in the file but not in the slide list")
    for p in sorted(set(listed) - in_file):
        problems.append(f"the slide list names {p}, which is not in the file")
    # Shape ids per slide, and the shapes animations target.
    for sid, part in order:
        if part not in parts:
            continue
        root = etree.fromstring(z.read(part))
        sp_ids = [c.get("id") for c in root.iter(f"{{{NS['p']}}}cNvPr")]
        for v, c in Counter(sp_ids).items():
            if c > 1:
                problems.append(f"slide {sid}: shape id {v} is used {c} times")
        for t in root.iter(f"{{{NS['p']}}}spTgt"):
            if t.get("spid") not in sp_ids:
                problems.append(f"slide {sid}: the timeline targets shape {t.get('spid')}, which is not on the slide")
    return problems, {"slides": order, "orphans": orphans}


def para_text(p) -> str:
    return "".join(t.text or "" for t in p.iter(f"{{{NS['a']}}}t"))


def is_title(sp) -> bool:
    ph = sp.find("p:nvSpPr/p:nvPr/p:ph", NS)
    return ph is not None and ph.get("type") in ("title", "ctrTitle")


def expectations(z: zipfile.ZipFile, slides: list, expect: dict) -> tuple[list[str], dict]:
    problems: list[str] = []
    texts: Counter = Counter()
    names: Counter = Counter()
    where: dict[str, list] = {}
    by_id = {}
    for pos, (sid, part) in enumerate(slides, 1):
        if part not in z.namelist():
            continue
        root = etree.fromstring(z.read(part))
        by_id[sid] = {"pos": pos, "root": root, "part": part}
        for p in root.iter(f"{{{NS['a']}}}p"):
            for m in MARK.findall(para_text(p)):
                texts[m] += 1
                where.setdefault(m, []).append(sid)
        for c in root.iter(f"{{{NS['p']}}}cNvPr"):
            for m in MARK.findall(c.get("name", "")):
                names[m] += 1
    for m in expect.get("text_once", []):
        if texts[m] != 1:
            problems.append(f"text {m}: answered as written, in the file {texts[m]} times{' (slides ' + ','.join(map(str, where.get(m, []))) + ')' if texts[m] else ''}")
    for m in expect.get("text_absent", []):
        if texts[m]:
            problems.append(f"text {m}: answered as refused, in the file {texts[m]} times (slides {','.join(map(str, where[m]))})")
    for m in expect.get("name_once", []):
        if names[m] != 1:
            problems.append(f"shape name {m}: answered as written, in the file {names[m]} times")
    for m in expect.get("name_absent", []):
        if names[m]:
            problems.append(f"shape name {m}: answered as refused, in the file {names[m]} times")
    known_t = set(expect.get("text_once", [])) | set(expect.get("text_absent", [])) | set(expect.get("text_any", []))
    known_n = set(expect.get("name_once", [])) | set(expect.get("name_absent", [])) | set(expect.get("name_any", []))
    for m in sorted(set(texts) - known_t):
        problems.append(f"text {m} is in the file ({texts[m]} times) and no answer accounts for it")
    for m in sorted(set(names) - known_n):
        problems.append(f"shape name {m} is in the file and no answer accounts for it")

    def shape(sid, shid):
        s = by_id.get(int(sid))
        if not s:
            return None
        for c in s["root"].iter(f"{{{NS['p']}}}cNvPr"):
            if c.get("id") == str(shid):
                return c.getparent().getparent()
        return None

    for c in expect.get("checks", []):
        k = c["kind"]
        sid = c.get("slide")
        if k == "slide_absent":
            if int(sid) in by_id:
                problems.append(f"slide {sid}: answered as deleted, still in the deck at position {by_id[int(sid)]['pos']}")
        elif k == "slide_present":
            if int(sid) not in by_id:
                problems.append(f"slide {sid}: should be in the deck ({c.get('why', '')}), is not")
        elif k == "slide_position":
            pos = by_id.get(int(sid), {}).get("pos")
            want = len(slides) if c["pos"] == -1 else c["pos"]
            if pos != want:
                problems.append(f"slide {sid}: at position {pos}, the answers say {want}")
        elif k == "slides_in_order":
            pos = [by_id.get(int(s), {}).get("pos") for s in c["slides"]]
            if None in pos or pos != list(range(pos[0], pos[0] + len(pos))):
                problems.append(f"slides {c['slides']} should follow one another in that order; positions {pos}")
        elif k == "slide_has":
            s = by_id.get(int(sid))
            if not s or c["marker"] not in "".join(para_text(p) for p in s["root"].iter(f"{{{NS['a']}}}p")):
                problems.append(f"slide {sid}: should hold {c['marker']}, does not")
        elif k == "title":
            s = by_id.get(int(sid))
            got = None
            if s:
                for sp in s["root"].iter(f"{{{NS['p']}}}sp"):
                    if is_title(sp):
                        got = "\n".join(para_text(p) for p in sp.iter(f"{{{NS['a']}}}p"))
            if got != c["text"]:
                problems.append(f"slide {sid}: title {got!r}, the last write answered as written set {c['text']!r}")
        elif k == "box_x":
            sh = shape(sid, c["shape"])
            off = sh.find(".//a:xfrm/a:off", NS) if sh is not None else None
            got = int(off.get("x")) if off is not None else None
            if got is None or abs(got - c["emu"]) > 2:
                problems.append(f"shape {sid}/{c['shape']}: x {got} EMU, the last write answered as written set {c['emu']}")
        elif k == "para_format":
            hit = False
            for s in by_id.values():
                for p in s["root"].iter(f"{{{NS['a']}}}p"):
                    if para_text(p) == c["marker"]:
                        hit = True
                        rprs = p.findall("a:r/a:rPr", NS)
                        ok = rprs and all(r.get("b") == "1" and r.get("sz") == str(c["size"] * 100) for r in rprs)
                        if not ok:
                            problems.append(f"paragraph {c['marker']}: runs {[dict(r.attrib) for r in rprs]}, the write set bold and {c['size']} pt")
            if not hit:
                problems.append(f"paragraph {c['marker']}: not found for its format check")
        elif k == "clicks":
            s = by_id.get(int(sid))
            n = 0
            if s:
                n = sum(1 for t in s["root"].iter(f"{{{NS['p']}}}cTn") if t.get("nodeType") == "clickEffect")
            if n != c["n"]:
                problems.append(f"slide {sid}: {n} click effects, the answers say {c['n']} ({c.get('why', '')})")
        elif k == "order":
            sh = shape(sid, c["shape"])
            seen = [m for p in (sh.iter(f"{{{NS['a']}}}p") if sh is not None else []) for m in MARK.findall(para_text(p))]
            seen = [m for m in seen if m in c["markers"]]
            if seen != c["markers"]:
                problems.append(f"shape {sid}/{c['shape']}: markers in the order {seen}, written in the order {c['markers']}")
        elif k == "svg_picture":
            found = 0
            for s in by_id.values():
                rels = {r["id"]: r for r in rels_of(z, s["part"])}
                for pic in s["root"].iter(f"{{{NS['p']}}}pic"):
                    nv = pic.find("p:nvPicPr/p:cNvPr", NS)
                    if nv is None or nv.get("name") != c["name"]:
                        continue
                    found += 1
                    blip = pic.find(".//a:blip", NS)
                    svg = pic.find(".//asvg:svgBlip", NS)
                    if blip is None or svg is None:
                        problems.append(f"picture {c['name']}: blip {blip is not None}, svgBlip {svg is not None}")
                        continue
                    png = rels.get(blip.get(R_EMBED))
                    sv = rels.get(svg.get(R_EMBED))
                    if not png or png["target"] not in z.namelist():
                        problems.append(f"picture {c['name']}: its PNG fallback is missing")
                    if not sv or sv["target"] not in z.namelist():
                        problems.append(f"picture {c['name']}: its SVG part is missing")
                    elif z.read(sv["target"]) != open(c["svg"], "rb").read():
                        problems.append(f"picture {c['name']}: its SVG part {sv['target']} is not {c['svg']} byte for byte")
            if found != 1:
                problems.append(f"picture {c['name']}: {found} pictures by that name")
        else:
            problems.append(f"unknown check {k}")
    return problems, {"markers_in_file": len(texts), "names_in_file": len(names), "marker_counts": dict(texts), "name_counts": dict(names)}


def main() -> int:
    deck, exp = sys.argv[1], sys.argv[2]
    expect = json.load(open(exp)) if exp != "-" else {}
    out: dict = {"deck": deck}
    try:
        with zipfile.ZipFile(deck) as z:
            s_problems, info = structure(z)
            e_problems, counts = expectations(z, info["slides"], expect)
            out.update(structure=s_problems, expect=e_problems, slides=len(info["slides"]), **counts)
    except Exception as e:  # a deck that does not open is the finding
        out.update(structure=[f"the deck does not open: {e!r}"], expect=[])
    out["ok"] = not out["structure"] and not out["expect"]
    print(json.dumps(out, indent=1))
    return 0 if out["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
