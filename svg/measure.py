"""Measure an SVG-to-native-PowerPoint converter on the fixed test set in svg/testset/.

    python svg/measure.py --out <run folder> [--converter <dir with svg2pptx_native.py>] [--compare <other run folder>]
    python svg/measure.py --out <run folder> --combined-deck <svgm-name.pptx>
    python svg/measure.py --out <run folder> --rendered-pdf <deck.pdf> --renderer-name powerpoint --slide-order <slide-order.json>
    python svg/measure.py --out <run folder> --no-run --compare <other run folder>

Every test file becomes one slide of a single deck (fixed order: group, then file name), made by the converter's own
build_slide, which also hands back its three Counters (stats, warn, approx). The deck is drawn by LibreOffice (PDF,
then pdftoppm) or, with --rendered-pdf, taken from a PDF someone else rendered of the same deck (PowerPoint). The
original SVG is drawn by resvg into the same box the converter fits the figure into, so the pictures line up, and
the two are compared inside that box. Independently of the converter's Counters, the SVG's features are counted and
held against what the deck's XML holds, so a converter that drops something without counting it is still caught.

Writes into --out: report.json (machine-readable, the converter report), report.md (the table), slide-order.json,
deck.pptx, deck.pdf, render/ (per file: original and converted PNG), pictures/ (original | converted), and with
--compare: compare.md and compare/ (original | before | after). Nothing here depends on the clock, so a re-run of
the same converter on the same machine writes the same report.
"""
import argparse
import hashlib
import importlib.util
import json
import math
import os
import re
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path

import numpy as np
from lxml import etree
from PIL import Image, ImageDraw, ImageFilter, ImageFont

HERE = Path(__file__).resolve().parent
DEFAULT_CONVERTER = HERE.parent / "third_party/schematic-figure/.claude/skills/schematic-figure/foundation/tools"
DEFAULT_TESTSET = HERE / "testset"
SVGNS = "http://www.w3.org/2000/svg"
XLINK = "http://www.w3.org/1999/xlink"
NS = {"p": "http://schemas.openxmlformats.org/presentationml/2006/main",
      "a": "http://schemas.openxmlformats.org/drawingml/2006/main"}
# The converter's slide: 338.7 x 190.5 mm, as python-pptx's Mm() rounds it to EMU.
SLIDE_W_EMU, SLIDE_H_EMU = 12193200, 6858000
DIFF_LEVEL = 48          # a pixel differs when its largest channel difference exceeds this, after the blur
BLUR_RADIUS = 1.0        # Gaussian blur of both pictures before comparing, so anti-aliasing does not count
INK_LEVEL = 230          # a pixel is ink when its darkest channel is below this (in either picture)
TEXT_SEARCH_PX = 8       # how far a label's converted text is searched for around its original place
GLOBAL_SEARCH_PX = 3     # how far a uniform offset of the whole figure is searched for
# The label mask is the original's own text, grown by this much: LibreOffice was measured to draw labels 1 to 3 px
# from resvg (at 1600 px wide), and one more pixel covers the 1 px blur and the glyphs' anti-aliased edge.
TEXT_MASK_DILATE_PX = 4
TEXT_MASK_LEVEL = 8      # a pixel belongs to a label when removing the text changes it by more than this
EDGE_MARGIN_PX = 2       # anti-aliasing of a shape on the fit box's edge is not "ink outside the box"
SOFFICE_TIMEOUT = 900

# Containers whose children are not drawn where they stand (only when referenced).
NOT_DRAWN = {"defs", "clipPath", "mask", "marker", "symbol", "pattern", "linearGradient", "radialGradient", "filter",
             "title", "desc", "metadata", "style", "script"}
SHAPE_TAGS = {"rect", "circle", "ellipse", "line", "polyline", "polygon", "path"}
LINE_TAGS = {"line", "polyline", "polygon", "path"}
INHERITED = {"fill", "stroke", "stroke-width", "marker-start", "marker-mid", "marker-end", "font-family", "font-size",
             "dominant-baseline", "text-anchor"}


# ---- pure helpers (unit tested) -----------------------------------------------------------------------------
def fit_box(fig_w, fig_h, slide_w=SLIDE_W_EMU, slide_h=SLIDE_H_EMU):
    """Box (x, y, w, h) on the slide the converter fits a figure of fig_w : fig_h into: inside the slide, centred,
    never stretched; a 16:9 figure (within 1 %) fills the slide. Same rule as svg2pptx_native.fit_box."""
    k = min(slide_w / fig_w, slide_h / fig_h)
    if abs(fig_w / fig_h - 16 / 9) < 0.01:
        w, h = slide_w, slide_h
    else:
        w, h = round(fig_w * k), round(fig_h * k)
    return ((slide_w - w) // 2, (slide_h - h) // 2, w, h)


def box_px(box_emu, width_px, slide_w=SLIDE_W_EMU):
    """The fit box in whole pixels of a render width_px wide: (x0, y0, x1, y1), x1 and y1 exclusive."""
    s = width_px / slide_w
    x, y, w, h = box_emu
    return (int(round(x * s)), int(round(y * s)), int(round((x + w) * s)), int(round((y + h) * s)))


def blur(img):
    return np.asarray(img.convert("RGB").filter(ImageFilter.GaussianBlur(BLUR_RADIUS)), dtype=np.float32)


def diff_metrics(a, b, text_mask=None):
    """Compare two RGB pictures of the same size. Returns diff_pct (share of pixels whose largest channel difference
    exceeds DIFF_LEVEL after a blur of both), ink_diff_pct (the same share among pixels that are ink in either
    picture, so a sparse icon on a white page is not flattered by its background) and mean_abs (0 to 255, on the
    blurred pictures). With text_mask (True where the original's labels are, see label_mask), also
    graphics_diff_pct: ink_diff_pct outside the labels, so two text renderers drawing the same label a pixel apart
    do not hide a lost arrowhead."""
    fa, fb = blur(a), blur(b)
    d = np.abs(fa - fb)
    over = d.max(axis=2) > DIFF_LEVEL
    ink = (fa.min(axis=2) < INK_LEVEL) | (fb.min(axis=2) < INK_LEVEL)
    n_ink = int(ink.sum())
    out = {
        "diff_pct": round(100.0 * float(over.mean()), 2),
        "ink_diff_pct": round(100.0 * float((over & ink).sum()) / n_ink, 2) if n_ink else 0.0,
        "mean_abs": round(float(d.mean()), 2),
    }
    if text_mask is not None:
        g = ink & ~text_mask
        n_g = int(g.sum())
        out["graphics_diff_pct"] = round(100.0 * float((over & g).sum()) / n_g, 2) if n_g else 0.0
    return out


def dilate(mask, px):
    """Grow a boolean mask by px pixels in every direction (a square neighbourhood)."""
    if px <= 0 or not mask.any():
        return mask.copy()
    im = Image.fromarray(mask.astype(np.uint8) * 255).filter(ImageFilter.MaxFilter(2 * px + 1))
    return np.asarray(im) > 0


def label_mask(with_text, without_text, px=TEXT_MASK_DILATE_PX):
    """True where the original's labels are: the pixels that change when the SVG's <text> is removed, grown by px.
    Made from the original alone, so every converter and every run of a file is scored with the same mask."""
    a = np.asarray(with_text.convert("RGB"), dtype=np.int16)
    b = np.asarray(without_text.convert("RGB"), dtype=np.int16)
    return dilate(np.abs(a - b).max(axis=2) > TEXT_MASK_LEVEL, px)


def strip_text(svg_path, dest):
    """A copy of the SVG without its labels: every <text> goes except those that shape a clip path or a mask
    (removing those would change the clipped graphics, not a label)."""
    tree = etree.parse(str(svg_path))
    for t in list(tree.getroot().iter("{%s}text" % SVGNS)):
        if any(local(a.tag) in ("clipPath", "mask") for a in t.iterancestors()):
            continue
        parent = t.getparent()
        tail = t.tail
        prev = t.getprevious()
        parent.remove(t)
        if tail:
            if prev is not None:
                prev.tail = (prev.tail or "") + tail
            else:
                parent.text = (parent.text or "") + tail
    tree.write(str(dest), xml_declaration=True, encoding="utf-8")
    return dest


def ink_outside(page, box, margin=EDGE_MARGIN_PX):
    """Pixels of ink on the page outside the fit box (grown by margin): what a converter drew where the figure is not."""
    a = np.asarray(page.convert("RGB"))
    ink = a.min(axis=2) < INK_LEVEL
    x0, y0, x1, y1 = box
    ink[max(0, y0 - margin):y1 + margin, max(0, x0 - margin):x1 + margin] = False
    return int(ink.sum())


def text_mask(boxes, crop_box, width, pad=4, slide_w=SLIDE_W_EMU):
    """Diagnostics only (graphics_diff_pct_deckmask): True over the deck's labels (their box, turned by their rotation, padded) inside crop_box (px)."""
    x0, y0, x1, y1 = crop_box
    m = np.zeros((y1 - y0, x1 - x0), dtype=bool)
    s = width / slide_w
    for b in boxes:
        bx0, by0, bx1, by1 = (v * s for v in b["box"])
        cx, cy = (bx0 + bx1) / 2, (by0 + by1) / 2
        hw, hh = (bx1 - bx0) / 2, (by1 - by0) / 2
        a = math.radians(b.get("rot", 0) / 60000.0)
        ex = abs(hw * math.cos(a)) + abs(hh * math.sin(a))
        ey = abs(hw * math.sin(a)) + abs(hh * math.cos(a))
        r0 = max(0, int(math.floor(cy - ey - pad)) - y0)
        r1 = min(y1 - y0, int(math.ceil(cy + ey + pad)) - y0)
        c0 = max(0, int(math.floor(cx - ex - pad)) - x0)
        c1 = min(x1 - x0, int(math.ceil(cx + ex + pad)) - x0)
        if r1 > r0 and c1 > c0:
            m[r0:r1, c0:c1] = True
    return m


def best_shift(ga, gb, box, search):
    """Integer (dx, dy) within +-search that moves picture b onto picture a best inside box (grey, blurred arrays):
    the converted content sits at original + (dx, dy). Returns (dx, dy, mean_abs at best, mean_abs at zero)."""
    x0, y0, x1, y1 = box
    h, w = ga.shape
    x0, y0 = max(x0, search), max(y0, search)
    x1, y1 = min(x1, w - search), min(y1, h - search)
    if x1 - x0 < 2 or y1 - y0 < 2:
        return 0, 0, 0.0, 0.0
    ref = ga[y0:y1, x0:x1]
    best = None
    zero = None
    for dy in range(-search, search + 1):
        for dx in range(-search, search + 1):
            m = float(np.abs(gb[y0 + dy:y1 + dy, x0 + dx:x1 + dx] - ref).mean())
            if dx == 0 and dy == 0:
                zero = m
            # ties go to the smaller shift, so a flat region reports no shift
            key = (round(m, 4), abs(dx) + abs(dy))
            if best is None or key < best[0]:
                best = (key, dx, dy, m)
    return best[1], best[2], best[3], zero


def local(tag):
    return etree.QName(tag).localname if isinstance(tag, str) else ""


def url_id(v):
    m = re.match(r"\s*url\(\s*['\"]?#([^)'\"]+)['\"]?\s*\)", v or "")
    return m.group(1) if m else None


def style_map(el):
    out = {}
    for part in (el.get("style") or "").split(";"):
        if ":" in part:
            k, v = part.split(":", 1)
            out[k.strip()] = v.strip()
    return out


def prop(el, name):
    """A presentation attribute or its CSS form on el itself (CSS wins, as in SVG)."""
    return style_map(el).get(name, el.get(name))


_NUM = re.compile(r"[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?")


def path_points(d, steps=8):
    """Sample a path's outline as subpaths of points (curves sampled, arcs by their end points). Used only to tell
    a convex clip from a non-convex one, so the arc shortcut is acceptable."""
    toks = re.findall(r"[MmLlHhVvCcSsQqTtAaZz]|" + _NUM.pattern, d or "")
    subs, pts = [], []
    i, cmd = 0, None
    cx = cy = sx = sy = 0.0
    lc = None

    def nums(k):
        nonlocal i
        v = [float(t) for t in toks[i:i + k]]
        i += k
        return v

    def cubic(p0, p1, p2, p3):
        for s in range(1, steps + 1):
            t = s / steps
            u = 1 - t
            pts.append((u ** 3 * p0[0] + 3 * u * u * t * p1[0] + 3 * u * t * t * p2[0] + t ** 3 * p3[0],
                        u ** 3 * p0[1] + 3 * u * u * t * p1[1] + 3 * u * t * t * p2[1] + t ** 3 * p3[1]))

    while i < len(toks):
        if re.match(r"[A-Za-z]", toks[i]):
            cmd = toks[i]
            i += 1
            if cmd in "Zz":
                if pts:
                    subs.append(pts)
                pts = []
                cx, cy = sx, sy
                continue
        if cmd is None or i >= len(toks):
            break
        up, rel = cmd.upper(), cmd.islower()
        ox, oy = (cx, cy) if rel else (0.0, 0.0)
        if up == "M":
            x, y = nums(2)
            if pts:
                subs.append(pts)
            cx, cy = x + ox, y + oy
            sx, sy = cx, cy
            pts = [(cx, cy)]
            cmd = "l" if rel else "L"
        elif up == "L" or up == "T":
            x, y = nums(2)
            cx, cy = x + ox, y + oy
            pts.append((cx, cy))
        elif up == "H":
            (x,) = nums(1)
            cx = x + ox
            pts.append((cx, cy))
        elif up == "V":
            (y,) = nums(1)
            cy = y + oy
            pts.append((cx, cy))
        elif up == "C":
            v = nums(6)
            p1, p2, p3 = (v[0] + ox, v[1] + oy), (v[2] + ox, v[3] + oy), (v[4] + ox, v[5] + oy)
            cubic((cx, cy), p1, p2, p3)
            lc = p2
            cx, cy = p3
        elif up == "S":
            v = nums(4)
            p1 = (2 * cx - lc[0], 2 * cy - lc[1]) if lc else (cx, cy)
            p2, p3 = (v[0] + ox, v[1] + oy), (v[2] + ox, v[3] + oy)
            cubic((cx, cy), p1, p2, p3)
            lc = p2
            cx, cy = p3
        elif up == "Q":
            v = nums(4)
            q, p3 = (v[0] + ox, v[1] + oy), (v[2] + ox, v[3] + oy)
            cubic((cx, cy), (cx + 2 / 3 * (q[0] - cx), cy + 2 / 3 * (q[1] - cy)),
                  (p3[0] + 2 / 3 * (q[0] - p3[0]), p3[1] + 2 / 3 * (q[1] - p3[1])), p3)
            cx, cy = p3
        elif up == "A":
            v = nums(7)
            cx, cy = v[5] + ox, v[6] + oy
            pts.append((cx, cy))
        else:
            break
        if up not in "CS":
            lc = None
    if pts:
        subs.append(pts)
    return subs


def is_convex(pts):
    p = [q for k, q in enumerate(pts) if k == 0 or q != pts[k - 1]]
    if len(p) > 1 and p[0] == p[-1]:
        p = p[:-1]
    if len(p) < 3:
        return False
    sign = 0
    turn = 0.0
    n = len(p)
    for k in range(n):
        a, b, c = p[k], p[(k + 1) % n], p[(k + 2) % n]
        cr = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
        if abs(cr) < 1e-9:
            continue
        s = 1 if cr > 0 else -1
        if sign and s != sign:
            return False
        sign = s
        turn += math.atan2(cr, (b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1]))
    # a star drawn in one turning direction still winds more than once
    return abs(turn) < 2 * math.pi + 0.5


def classify_clip(cp):
    """'convex' (one rect, circle, ellipse, or a single convex polygon or path), 'non-convex', 'compound' (several
    shapes), 'text' (a text or a use inside), 'empty', or 'unread' (path data this reader cannot follow)."""
    kids = [c for c in cp if isinstance(c.tag, str) and local(c.tag) not in ("title", "desc")]
    if not kids:
        return "empty"
    if any(local(c.tag) in ("text", "use") for c in kids):
        return "text" if any(local(c.tag) == "text" for c in kids) else "compound"
    if len(kids) > 1:
        return "compound"
    k = kids[0]
    tag = local(k.tag)
    if tag in ("rect", "circle", "ellipse"):
        return "convex"
    if tag in ("polygon", "polyline"):
        v = [float(t) for t in _NUM.findall(k.get("points") or "")]
        subs = [list(zip(v[0::2], v[1::2]))]
    elif tag == "path":
        try:
            subs = path_points(k.get("d"))
        except (ValueError, IndexError):
            # Path data this small reader cannot follow (arc flags written without a separator, as real icon
            # sets do): the clip is counted, its shape just is not classified.
            return "unread"
    else:
        return "non-convex"
    if len(subs) != 1:
        return "compound"
    return "convex" if is_convex(subs[0]) else "non-convex"


def marker_kind(mk):
    """What a marker draws, in the words of PowerPoint's line ends: triangle, arrow (open), oval, diamond, bar, other."""
    kids = [c for c in mk if isinstance(c.tag, str) and local(c.tag) not in ("title", "desc")]
    if len(kids) != 1:
        return "other"
    k = kids[0]
    tag = local(k.tag)
    if tag in ("circle", "ellipse"):
        return "oval"
    if tag == "rect":
        return "bar"
    if tag in ("path", "polygon", "polyline"):
        if tag == "path":
            try:
                subs = path_points(k.get("d"), steps=1)
            except (ValueError, IndexError):
                return "other"
            closed = "z" in (k.get("d") or "").lower()
        else:
            v = [float(t) for t in _NUM.findall(k.get("points") or "")]
            subs = [list(zip(v[0::2], v[1::2]))]
            closed = tag == "polygon"
        pts = subs[0] if subs else []
        uniq = [q for k_, q in enumerate(pts) if k_ == 0 or q != pts[k_ - 1]]
        if closed and len(uniq) > 1 and uniq[0] == uniq[-1]:
            uniq = uniq[:-1]
        fill = prop(k, "fill")
        if not closed or fill == "none":
            return "arrow"
        if len(uniq) == 3:
            return "triangle"
        if len(uniq) == 4:
            return "diamond"
    return "other"


# ---- SVG features, counted independently of any converter -------------------------------------------------------
def svg_features(path):
    """Count what an SVG draws and which features it uses, as drawn (use expanded, defs skipped)."""
    root = etree.parse(str(path)).getroot()
    ids = {el.get("id"): el for el in root.iter() if isinstance(el.tag, str) and el.get("id")}
    elements = Counter()
    texts = []
    text_lines = []
    f = Counter()
    marker_ends = Counter()      # kind of each start/end marker on a line-like element
    clip_kinds = Counter()
    filters = Counter()
    grad_ids_with_transform = set()

    def grad_attr(g, name, seen=None):
        seen = seen or set()
        while g is not None and id(g) not in seen:
            seen.add(id(g))
            if g.get(name) is not None:
                return g.get(name)
            href = g.get("{%s}href" % XLINK) or g.get("href")
            g = ids.get(href[1:]) if href and href.startswith("#") else None
        return None

    def paint(v, which):
        gid = url_id(v)
        if not gid:
            return
        g = ids.get(gid)
        kind = local(g.tag) if g is not None else "missing"
        if kind in ("linearGradient", "radialGradient"):
            f["gradient paints"] += 1
            if which == "stroke":
                f["gradient on a stroke"] += 1
            if grad_attr(g, "gradientTransform"):
                f["gradient with gradientTransform"] += 1
                grad_ids_with_transform.add(gid)
            if (grad_attr(g, "spreadMethod") or "pad") != "pad":
                f["gradient spreadMethod reflect/repeat"] += 1
            if (grad_attr(g, "gradientUnits") or "objectBoundingBox") == "userSpaceOnUse":
                f["gradient in userSpaceOnUse"] += 1
        elif kind == "pattern":
            f["pattern paints"] += 1

    def walk(el, inh, depth):
        for ch in el:
            if not isinstance(ch.tag, str):
                continue
            tag = local(ch.tag)
            if tag in NOT_DRAWN:
                continue
            if prop(ch, "display") == "none":
                continue
            st = dict(inh)
            for k in INHERITED:
                v = prop(ch, k)
                if v is not None:
                    st[k] = v
            op = prop(ch, "opacity")
            if tag in ("g", "use", "svg", "a") and op is not None:
                try:
                    if float(op) < 0.999:
                        f["group opacity"] += 1
                except ValueError:
                    pass
            cp = url_id(prop(ch, "clip-path"))
            if cp:
                f["clip-path uses"] += 1
                cpel = ids.get(cp)
                kind = classify_clip(cpel) if cpel is not None else "missing"
                clip_kinds[kind] += 1
                if cpel is not None and cpel.get("clipPathUnits") == "objectBoundingBox":
                    f["clip in objectBoundingBox units"] += 1
            if url_id(prop(ch, "mask")):
                f["mask uses"] += 1
            fid = url_id(prop(ch, "filter"))
            if fid:
                flt = ids.get(fid)
                prims = [local(c.tag) for c in flt] if flt is not None else []
                if "feDropShadow" in prims or "feOffset" in prims:
                    filters["shadow"] += 1
                elif "feGaussianBlur" in prims and "feMerge" in prims:
                    filters["glow"] += 1
                elif prims == ["feGaussianBlur"]:
                    filters["blur"] += 1
                else:
                    filters["other"] += 1
            if tag in ("g", "a", "svg", "switch"):
                elements[tag] += 1
                walk(ch, st, depth + 1)
                continue
            if tag == "use":
                elements["use"] += 1
                href = ch.get("{%s}href" % XLINK) or ch.get("href") or ""
                tgt = ids.get(href[1:]) if href.startswith("#") else None
                if tgt is None or depth > 20:
                    continue
                holder = etree.Element("{%s}g" % SVGNS)
                if local(tgt.tag) == "symbol":
                    f["use of a symbol"] += 1
                    inner = etree.SubElement(holder, "{%s}g" % SVGNS)
                    for c in tgt:
                        inner.append(_copy(c))
                else:
                    holder.append(_copy(tgt))
                walk(holder, st, depth + 1)
                continue
            elements[tag] += 1
            if tag in SHAPE_TAGS:
                paint(st.get("fill"), "fill")
                paint(st.get("stroke"), "stroke")
                if tag != "line" and (st.get("fill") or "").strip() not in ("none", "transparent", ""):
                    f["filled shapes"] += 1
                sw = _NUM.match(str(st.get("stroke-width", "1")).strip())
                if (st.get("stroke") or "none").strip() not in ("none", "transparent") and (not sw or float(sw.group(0)) > 0):
                    f["stroked shapes"] += 1
            if tag in LINE_TAGS:
                for key in ("marker-start", "marker-end"):
                    mid = url_id(st.get(key))
                    if mid:
                        mk = ids.get(mid)
                        marker_ends[marker_kind(mk) if mk is not None else "missing"] += 1
                        if mk is not None and mk.get("orient") == "auto-start-reverse":
                            f["marker orient auto-start-reverse"] += 1
                        if mk is not None and mk.get("markerUnits") == "userSpaceOnUse":
                            f["marker in userSpaceOnUse"] += 1
                if url_id(st.get("marker-mid")):
                    f["marker-mid uses"] += 1
            elif url_id(st.get("marker-start")) or url_id(st.get("marker-end")) or url_id(st.get("marker-mid")):
                if tag in ("rect", "circle", "ellipse"):
                    f["markers on a basic shape"] += 1
            if tag == "text":
                s = re.sub(r"\s+", "", "".join(ch.itertext()))
                if s:
                    texts.append(s)
                    m_ = _NUM.match(str(st.get("font-size", "12")).strip())
                    text_lines.append(svg_text_lines(ch, float(m_.group(0)) if m_ else 12.0))
                if st.get("dominant-baseline"):
                    f["text dominant-baseline"] += 1
                if "rotate" in (ch.get("transform") or "") and not re.search(r"rotate\(\s*-?0(\s|\))", ch.get("transform") or ""):
                    f["rotated text"] += 1
                for t in ch.iter("{%s}tspan" % SVGNS):
                    if t.get("dx"):
                        f["tspan dx"] += 1
                    if t.get("dy"):
                        f["tspan dy"] += 1
                    if t.get("x") is not None or t.get("y") is not None:
                        f["tspan with own x/y"] += 1
                if ch.find("{%s}textPath" % SVGNS) is not None:
                    f["textPath"] += 1
            if tag == "image":
                f["raster images"] += 1

    # the root <svg> passes its own presentation attributes on, like any group (Lucide sets fill and stroke there)
    st0 = {"fill": "#000000"}
    for k in INHERITED:
        v = prop(root, k)
        if v is not None:
            st0[k] = v
    if any(prop(root, k) is not None for k in ("fill", "stroke", "stroke-width")):
        f["paint set on the root svg"] += 1
    walk(root, st0, 0)
    for k, v in clip_kinds.items():
        f["clip %s" % k] += v
    for k, v in filters.items():
        f["filter %s" % k] += v
    for k, v in marker_ends.items():
        f["marker end %s" % k] += v
    return {
        "elements": dict(sorted(elements.items())),
        "drawn_shapes": sum(elements[t] for t in SHAPE_TAGS),
        "texts": texts,
        "text_lines": text_lines,
        "features": dict(sorted(f.items())),
        "marker_ends": dict(sorted(marker_ends.items())),
        "filters": dict(sorted(filters.items())),
        "viewbox": svg_size(root),
    }


def svg_text_lines(t, size):
    """The lines a <text> draws, whitespace removed: a tspan with its own x starts a new line when it also moves the
    baseline by more than 0.8 font sizes (a superscript in matplotlib's mathtext moves less and stays on its line)."""
    lines = [""]
    y = [float((_NUM.match(t.get("y") or "") or _NUM.match("0")).group(0))]

    def visit(node, top):
        if not top:
            ny = y[0]
            if node.get("y") is not None and _NUM.match(node.get("y")):
                ny = float(_NUM.match(node.get("y")).group(0))
            if node.get("dy") is not None and _NUM.match(node.get("dy")):
                ny += float(_NUM.match(node.get("dy")).group(0))
            if node.get("x") is not None and abs(ny - y[0]) > 0.8 * size:
                lines.append("")
            y[0] = ny
        lines[-1] += node.text or ""
        for c in node:
            if local(c.tag) in ("tspan", "textPath", "a"):
                visit(c, False)
            lines[-1] += c.tail or ""
    visit(t, True)
    return [re.sub(r"\s+", "", ln) for ln in lines if ln.strip()]


def _copy(el):
    import copy
    c = copy.deepcopy(el)
    c.tail = None
    return c


def svg_size(root):
    vb = root.get("viewBox")
    if vb:
        v = [float(t) for t in re.split(r"[\s,]+", vb.strip())]
        return v[2], v[3]

    def length(s, default):
        m = re.match(r"\s*([-+]?[\d.]+)", s or "")
        return float(m.group(1)) if m else default
    return length(root.get("width"), 100.0), length(root.get("height"), 100.0)


# ---- the deck, read back from its XML ----------------------------------------------------------------------------
LINE_END_KIND = {"triangle": "triangle", "stealth": "triangle", "arrow": "arrow", "oval": "oval", "diamond": "diamond"}


def deck_slide_facts(slide_el):
    """Count what one slide of the deck holds, and where its text boxes are on the slide (EMU)."""
    tree = slide_el.find(".//p:cSld/p:spTree", NS)
    c = Counter()
    ends = Counter()
    boxes = []

    def xfrm_of(el):
        x = el.find("p:spPr/a:xfrm", NS)
        if x is None:
            x = el.find("p:grpSpPr/a:xfrm", NS)
        return x

    def walk(node, T):
        for ch in node:
            tag = local(ch.tag)
            if tag == "grpSp":
                c["groups"] += 1
                x = xfrm_of(ch)
                T2 = T
                if x is not None:
                    off, ext = x.find("a:off", NS), x.find("a:ext", NS)
                    choff, chext = x.find("a:chOff", NS), x.find("a:chExt", NS)
                    if off is not None and ext is not None and choff is not None and chext is not None:
                        sx = int(ext.get("cx")) / max(1, int(chext.get("cx")))
                        sy = int(ext.get("cy")) / max(1, int(chext.get("cy")))
                        tx = int(off.get("x")) - int(choff.get("x")) * sx
                        ty = int(off.get("y")) - int(choff.get("y")) * sy
                        T2 = (T[0] * sx, T[1] * sy, T[0] * tx + T[2], T[1] * ty + T[3])
                walk(ch, T2)
                continue
            if tag not in ("sp", "cxnSp", "pic", "graphicFrame"):
                continue
            name = ""
            cnv = ch.find(".//p:cNvPr", NS)
            if cnv is not None:
                name = cnv.get("name") or ""
            is_text = ch.find("p:nvSpPr/p:cNvSpPr[@txBox='1']", NS) is not None
            body = ch.find("p:txBody", NS)
            text = "".join(t.text or "" for t in ch.iter("{%s}t" % NS["a"])) if body is not None else ""
            if tag == "pic":
                c["pictures"] += 1
            elif is_text or (tag == "sp" and text.strip() and ch.find("p:spPr/a:noFill", NS) is not None):
                c["text boxes"] += 1
            else:
                c["shapes"] += 1
                if "marker" in name.lower():
                    c["marker shapes"] += 1
            if text.strip():
                x = xfrm_of(ch)
                if x is not None and x.find("a:off", NS) is not None:
                    off, ext = x.find("a:off", NS), x.find("a:ext", NS)
                    x0 = T[0] * int(off.get("x")) + T[2]
                    y0 = T[1] * int(off.get("y")) + T[3]
                    paras = ["".join(t.text or "" for t in para.iter("{%s}t" % NS["a"])) for para in body.iter("{%s}p" % NS["a"])]
                    boxes.append({"text": text, "paragraphs": paras, "rot": int(x.get("rot", "0")),
                                  "box": (x0, y0, x0 + T[0] * int(ext.get("cx")), y0 + T[1] * int(ext.get("cy")))})
            for e in ch.iter("{%s}headEnd" % NS["a"], "{%s}tailEnd" % NS["a"]):
                t = e.get("type", "none")
                if t != "none":
                    ends[LINE_END_KIND.get(t, t)] += 1
            spPr = ch.find("p:spPr", NS)
            if spPr is not None and tag in ("sp", "cxnSp") and not is_text:
                if any(spPr.find("a:%s" % k, NS) is not None for k in ("solidFill", "gradFill", "pattFill", "blipFill")):
                    c["filled shapes"] += 1
                ln = spPr.find("a:ln", NS)
                if ln is not None and ln.find("a:noFill", NS) is None and ln.get("w") != "0":
                    c["stroked shapes"] += 1
            if spPr is not None:
                c["gradient fills"] += len(spPr.findall(".//a:gradFill", NS))
                c["pattern fills"] += len(spPr.findall(".//a:pattFill", NS))
                c["picture fills"] += len(spPr.findall(".//a:blipFill", NS))
                for eff in ("outerShdw", "innerShdw", "glow", "softEdge", "blur"):
                    c["effect %s" % eff] += len(spPr.findall(".//a:effectLst/a:%s" % eff, NS))

    walk(tree, (1.0, 1.0, 0.0, 0.0))
    texts = [re.sub(r"\s+", "", b["text"]) for b in boxes]
    paragraphs = [re.sub(r"\s+", "", p) for b in boxes for p in b["paragraphs"]]
    return {"counts": dict(sorted((k, v) for k, v in c.items() if v)), "line_ends": dict(sorted(ends.items())),
            "text_boxes": boxes, "texts": texts, "paragraphs": paragraphs}


def independent_findings(feat, deck, n_texts_live):
    """What the SVG has that the deck lacks (dropped, provable from the XML) and what the SVG uses that a
    PowerPoint shape cannot hold as such (at risk: whether it survived shows only in the pictures)."""
    fe = feat["features"]
    dc = deck["counts"]
    dropped = {}
    # a shape cut by a clip may become two (fill and stroke apart), so a deficit is a floor on what went missing
    if feat.get("drawn_shapes", 0) > dc.get("shapes", 0):
        dropped["shapes"] = [feat["drawn_shapes"] - dc.get("shapes", 0), feat["drawn_shapes"]]
    want = sum(feat["marker_ends"].values())
    have = sum(deck["line_ends"].values()) + dc.get("marker shapes", 0)
    if want > have:
        dropped["marker ends"] = [want - have, want]
    if want and have:
        # an end drawn, but not of the marker's kind (a dot drawn as a triangle)
        shape_wrong = sum(max(0, n - deck["line_ends"].get(k, 0)) for k, n in feat["marker_ends"].items()) - max(0, want - have)
        if shape_wrong > 0 and not dc.get("marker shapes"):
            dropped["marker end shape"] = [shape_wrong, want]
    m = len(feat["texts"])
    if m > n_texts_live:
        dropped["live text"] = [m - n_texts_live, m]
    imgs = fe.get("raster images", 0)
    if imgs > dc.get("pictures", 0):
        dropped["images"] = [imgs - dc.get("pictures", 0), imgs]
    g = fe.get("gradient paints", 0)
    if g > dc.get("gradient fills", 0):
        dropped["gradients"] = [g - dc.get("gradient fills", 0), g]
    nf = sum(feat["filters"].values())
    ne = sum(v for k, v in dc.items() if k.startswith("effect "))
    if nf > ne:
        dropped["filters"] = [nf - ne, nf]
    if fe.get("stroked shapes", 0) > dc.get("stroked shapes", 0):
        dropped["strokes"] = [fe.get("stroked shapes", 0) - dc.get("stroked shapes", 0), fe.get("stroked shapes", 0)]
    if dc.get("filled shapes", 0) > fe.get("filled shapes", 0):
        # painted where the SVG paints nothing: missing/present reads as extra/filled in the deck
        dropped["fills the SVG lacks"] = [dc.get("filled shapes", 0) - fe.get("filled shapes", 0), dc.get("filled shapes", 0)]
    pat = fe.get("pattern paints", 0)
    if pat > dc.get("pattern fills", 0) + dc.get("picture fills", 0):
        dropped["patterns (as patterns)"] = [pat - dc.get("pattern fills", 0) - dc.get("picture fills", 0), pat]
    at_risk = {k: v for k, v in fe.items() if k in (
        "clip non-convex", "clip compound", "clip text", "clip in objectBoundingBox units", "mask uses",
        "gradient with gradientTransform", "gradient spreadMethod reflect/repeat", "group opacity", "marker-mid uses",
        "use of a symbol", "paint set on the root svg", "tspan dx", "tspan with own x/y", "text dominant-baseline", "textPath", "filter glow",
        "filter other", "pattern paints", "marker orient auto-start-reverse", "marker in userSpaceOnUse",
        "markers on a basic shape")}
    return dropped, dict(sorted(at_risk.items()))


def live_text(svg_texts, deck_texts, deck_paragraphs=None, svg_lines=None):
    """How many of the SVG's labels are found, whitespace aside, inside some text box of the deck; and how many of
    those have a line that no single paragraph of the deck holds (a one-line label broken over several lines)."""
    svg_lines = svg_lines or [[s] for s in svg_texts]
    live = [k for k, s in enumerate(svg_texts) if any(s in d for d in deck_texts)]
    n = len(live)
    m = len(svg_texts)
    split = 0
    if deck_paragraphs is not None:
        split = sum(1 for k in live if not all(any(ln in p for p in deck_paragraphs) for ln in svg_lines[k]))
    if m == 0:
        word = "-"
    elif n == m:
        word = "yes"
    elif n == 0:
        word = "no"
    else:
        word = "%d of %d" % (n, m)
    if split:
        word += " (%d split over lines)" % split
    return n, m, word, split


# ---- running things ----------------------------------------------------------------------------------------------
def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def find_resvg(given):
    for c in (given, shutil.which("resvg"), os.path.expanduser("~/.cargo/bin/resvg")):
        if c and os.path.exists(c):
            return c
    sys.exit("resvg not found: pass --resvg")


def tool_version(cmd):
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
        return (r.stdout or r.stderr).strip().splitlines()[0]
    except Exception as e:  # a missing version is not a reason to stop
        return "unknown (%s)" % type(e).__name__


def load_converter(folder):
    path = Path(folder).resolve() / "svg2pptx_native.py"
    if not path.exists():
        sys.exit("no svg2pptx_native.py in %s" % folder)
    sys.path.insert(0, str(path.parent))
    spec = importlib.util.spec_from_file_location("svg2pptx_native_under_test", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod, path


def test_files(testset):
    """Every SVG of the test set, by group (sub-folder) then file name: the fixed slide order."""
    out = []
    for g in sorted(p for p in Path(testset).iterdir() if p.is_dir()):
        for f in sorted(g.glob("*.svg")):
            out.append({"id": "%s/%s" % (g.name, f.name), "group": g.name, "file": f.name, "path": f})
    return out


def build_deck(mod, files, deck_path):
    from pptx import Presentation
    from pptx.util import Mm
    prs = Presentation()
    prs.slide_width, prs.slide_height = Mm(338.7), Mm(190.5)
    results = []
    for it in files:
        n0 = len(prs.slides)
        res = {"stats": {}, "warn": {}, "approx": {}, "error": None}
        try:
            stats, warn, approx = mod.build_slide(prs, it["path"])[:3]
            res.update(stats=dict(sorted(stats.items())), warn=dict(sorted(warn.items())),
                       approx=dict(sorted(approx.items())))
        except Exception as e:  # one failing file must not stop the measurement of the others
            res["error"] = "%s: %s" % (type(e).__name__, e)
        if len(prs.slides) == n0:
            prs.slides.add_slide(prs.slide_layouts[6])
        results.append(res)
    prs.save(str(deck_path))
    return prs, results


def soffice_pdf(deck, outdir, profile):
    """LibreOffice headless, with its own profile: other sessions on this machine run soffice at the same time."""
    cmd = ["soffice", "--headless", "--norestore", "--nologo", "--nodefault", "--nolockcheck",
           "-env:UserInstallation=file://%s" % Path(profile).resolve(), "--convert-to", "pdf", "--outdir", str(outdir), str(deck)]
    subprocess.run(cmd, capture_output=True, timeout=SOFFICE_TIMEOUT)
    pdf = Path(outdir) / (Path(deck).stem + ".pdf")
    if not pdf.exists():
        sys.exit("LibreOffice wrote no PDF for %s" % deck)
    return pdf


def pdf_pages(pdf, width, height, workdir):
    """Every page of the PDF as a PNG of exactly width x height (the slide is 16:9, so nothing is stretched)."""
    workdir.mkdir(parents=True, exist_ok=True)
    for old in workdir.glob("page-*.png"):
        old.unlink()
    subprocess.run(["pdftoppm", "-png", "-scale-to-x", str(width), "-scale-to-y", str(height), str(pdf),
                    str(workdir / "page")], check=True, capture_output=True)
    pages = sorted(workdir.glob("page-*.png"), key=lambda p: int(re.findall(r"\d+", p.stem)[-1]))
    return pages


def render_original(resvg, svg, box_emu, width, height, out_png):
    """resvg draws the SVG into the converter's fit box, on a white page of the deck render's size."""
    x0, y0, x1, y1 = box_px(box_emu, width)
    tmp = out_png.with_suffix(".resvg.png")
    subprocess.run([resvg, "--background", "white", "-w", str(x1 - x0), "-h", str(y1 - y0), str(svg), str(tmp)],
                   check=True, capture_output=True)
    fig = Image.open(tmp).convert("RGB")
    if fig.size != (x1 - x0, y1 - y0):
        fig = fig.resize((x1 - x0, y1 - y0), Image.LANCZOS)
    page = Image.new("RGB", (width, height), "white")
    page.paste(fig, (x0, y0))
    page.save(out_png)
    tmp.unlink()
    return page


def text_shifts(orig, conv, boxes, width):
    """Per label, the offset (px) at which the converted label best matches the original around its text box."""
    ga = np.asarray(orig.convert("L").filter(ImageFilter.GaussianBlur(BLUR_RADIUS)), dtype=np.float32)
    gb = np.asarray(conv.convert("L").filter(ImageFilter.GaussianBlur(BLUR_RADIUS)), dtype=np.float32)
    s = width / SLIDE_W_EMU
    out = []
    for b in boxes:
        if b["rot"]:
            continue
        x0, y0, x1, y1 = (int(round(v * s)) for v in b["box"])
        pad = 4
        box = (x0 - pad, y0 - pad, x1 + pad, y1 + pad)
        crop = ga[max(0, box[1]):box[3], max(0, box[0]):box[2]]
        if crop.size == 0 or (crop < INK_LEVEL).sum() < 10:
            continue
        dx, dy, m, m0 = best_shift(ga, gb, box, TEXT_SEARCH_PX)
        out.append({"text": b["text"][:40], "dx": dx, "dy": dy})
    return out


# ---- pictures ----------------------------------------------------------------------------------------------------
def _font(size):
    try:
        return ImageFont.load_default(size=size)
    except TypeError:
        return ImageFont.load_default()


def labelled_row(panels, titles, box, margin=12):
    x0, y0, x1, y1 = box
    crop = (max(0, x0 - margin), max(0, y0 - margin), min(panels[0].width, x1 + margin), min(panels[0].height, y1 + margin))
    tiles = [p.crop(crop) for p in panels]
    w, h = tiles[0].size
    head = 34
    sheet = Image.new("RGB", (w * len(tiles) + 8 * (len(tiles) - 1), h + head), "#DDDDDD")
    d = ImageDraw.Draw(sheet)
    for k, (t, title) in enumerate(zip(tiles, titles)):
        sheet.paste(t, (k * (w + 8), head))
        d.text((k * (w + 8) + 6, 6), title, fill="#000000", font=_font(20))
    return sheet


# ---- report ----------------------------------------------------------------------------------------------------
def fmt_dropped(d):
    return ", ".join(("%s %d/%d" % (k, v[0], v[1])) if isinstance(v, list) else ("%s %d" % (k, v)) for k, v in d.items()) or "-"


def md_table(report):
    r = report
    lines = ["# SVG converter measurement: %s" % r["run"], "",
             "Converter: `%s` (sha256 %s). Renderer: %s. Reference: %s. Picture width %d px." % (
                 r["converter"]["path"], r["converter"]["sha256"][:12], r["render"]["renderer"], r["render"]["reference"],
                 r["render"]["width"]), "",
             "dropped (converter) is the converter's own warn total, with its approx total in brackets; dropped "
             "(independent) is what the SVG has and the deck's XML lacks, as missing/present. diff_pct and ink_diff_pct "
             "are percentages of pixels (all, and ink only) that differ by more than %d levels after a %g px blur; "
             "graphics_diff_pct is ink_diff_pct outside the original's labels (the SVG's text, grown %d px, the same mask for every run); mean_abs is 0 to 255; text shift is the median offset of the labels in px (at %d px wide). Only the fit box is scored: "
             "ink a converter draws outside it shows as `ink outside the fit box (px)` under dropped (independent)." % (
                 DIFF_LEVEL, BLUR_RADIUS, r["render"].get("label_mask_dilate_px", TEXT_MASK_DILATE_PX), r["render"]["width"]), "",
             "| group | file | shapes | text boxes | groups | dropped (converter) | dropped (independent) | diff_pct | ink_diff_pct | graphics_diff_pct | mean_abs | text shift | live text |",
             "|---|---|---:|---:|---:|---|---|---:|---:|---:|---:|---:|---|"]
    for f in r["files"]:
        c = f["converter"]
        st = c["stats"]
        px = f.get("pixels") or {}
        ts = f.get("text_shift_px")
        lines.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            f["group"], f["file"], st.get("shapes", 0), st.get("text boxes", 0), st.get("groups", 0),
            ("error" if c["error"] else "%d (+%d)" % (sum(c["warn"].values()), sum(c["approx"].values()))),
            fmt_dropped(f["independent"]["dropped"]), px.get("diff_pct", "-"), px.get("ink_diff_pct", "-"),
            px.get("graphics_diff_pct", "-"), px.get("mean_abs", "-"), "-" if ts is None else ts["median"], f["text"]["live"]))
    lines += ["", "## By group", "", "| group | files | mean diff_pct | mean ink_diff_pct | mean graphics_diff_pct | max diff_pct | labels live |", "|---|---:|---:|---:|---:|---:|---|"]
    for g, s in r["groups"].items():
        lines.append("| %s | %d | %s | %s | %s | %s | %d of %d |" % (g, s["files"], s["mean_diff_pct"], s["mean_ink_diff_pct"],
                                                                   s["mean_graphics_diff_pct"], s["max_diff_pct"], s["labels_live"], s["labels"]))
    lines += ["", "## What each file's converter said and what it uses", ""]
    for f in r["files"]:
        c = f["converter"]
        bits = []
        if c["error"]:
            bits.append("ERROR %s" % c["error"])
        bits += ["warn: %s x%d" % (k, v) for k, v in c["warn"].items()]
        bits += ["approx: %s x%d" % (k, v) for k, v in c["approx"].items()]
        risk = ", ".join("%s %d" % (k, v) for k, v in f["independent"]["at_risk"].items())
        lines.append("- **%s**: %s%s" % (f["id"], "; ".join(bits) or "nothing dropped or approximated",
                                          ("; at risk: " + risk) if risk else ""))
    return "\n".join(lines) + "\n"


def group_summary(files):
    out = {}
    for f in files:
        g = out.setdefault(f["group"], {"files": 0, "d": [], "i": [], "gr": [], "labels": 0, "labels_live": 0})
        g["files"] += 1
        if f.get("pixels"):
            g["d"].append(f["pixels"]["diff_pct"])
            g["i"].append(f["pixels"]["ink_diff_pct"])
            g["gr"].append(f["pixels"].get("graphics_diff_pct", 0.0))
        g["labels"] += f["text"]["svg_texts"]
        g["labels_live"] += f["text"]["live_texts"]
    for g in out.values():
        d, i, gr = g.pop("d"), g.pop("i"), g.pop("gr")
        g["mean_graphics_diff_pct"] = round(sum(gr) / len(gr), 2) if gr else None
        g["mean_diff_pct"] = round(sum(d) / len(d), 2) if d else None
        g["mean_ink_diff_pct"] = round(sum(i) / len(i), 2) if i else None
        g["max_diff_pct"] = max(d) if d else None
    return out


COMPARABLE = ("width", "height", "diff_level", "blur_px", "ink_level", "reference", "label_mask_dilate_px",
              "label_mask_level")


def comparable(a, b):
    """What differs between two runs' measurement settings (not the converter or renderer, which a comparison is for)."""
    bad = ["%s: %s vs %s" % (k, a["render"].get(k), b["render"].get(k)) for k in COMPARABLE
           if a["render"].get(k) != b["render"].get(k)]
    ma = {f["id"]: (f.get("pixels") or {}).get("label_mask_sha256") for f in a["files"]}
    for f in b["files"]:
        if f["id"] in ma and ma[f["id"]] != (f.get("pixels") or {}).get("label_mask_sha256"):
            bad.append("label mask of %s" % f["id"])
    return bad


def compare_runs(out, report, other_dir):
    other = json.loads((Path(other_dir) / "report.json").read_text())
    bad = comparable(other, report)
    if bad:
        sys.exit("not comparing %s with %s: the runs were measured differently (%s); rerun one of them"
                 % (other["run"], report["run"], "; ".join(bad)))
    by_id = {f["id"]: f for f in other["files"]}
    (out / "compare").mkdir(exist_ok=True)
    a, b = other["run"], report["run"]
    lines = ["# %s (before) against %s (after)" % (a, b), "",
             "Before: converter sha256 %s, renderer %s. After: converter sha256 %s, renderer %s." % (
                 other["converter"]["sha256"][:12], other["render"]["renderer"], report["converter"]["sha256"][:12],
                 report["render"]["renderer"]), "",
             "| group | file | shapes | dropped (converter) | dropped (independent) | diff_pct | ink_diff_pct | graphics_diff_pct | text shift | live text |",
             "|---|---|---|---|---|---|---|---|---|---|"]

    def pair(x, y):
        return "%s → %s" % (x, y)
    for f in report["files"]:
        o = by_id.get(f["id"])
        if o is None:
            continue
        po, pn = o.get("pixels") or {}, f.get("pixels") or {}
        tso, tsn = o.get("text_shift_px"), f.get("text_shift_px")
        lines.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            f["group"], f["file"], pair(o["converter"]["stats"].get("shapes", 0), f["converter"]["stats"].get("shapes", 0)),
            pair(sum(o["converter"]["warn"].values()), sum(f["converter"]["warn"].values())),
            pair(fmt_dropped(o["independent"]["dropped"]), fmt_dropped(f["independent"]["dropped"])),
            pair(po.get("diff_pct", "-"), pn.get("diff_pct", "-")), pair(po.get("ink_diff_pct", "-"), pn.get("ink_diff_pct", "-")),
            pair(po.get("graphics_diff_pct", "-"), pn.get("graphics_diff_pct", "-")),
            pair("-" if tso is None else tso["median"], "-" if tsn is None else tsn["median"]),
            pair(o["text"]["live"], f["text"]["live"])))
        key = f["id"].replace("/", "__")[:-4]
        orig = out / "render" / (key + ".original.png")
        before = Path(other_dir) / "render" / (key + ".converted.png")
        after = out / "render" / (key + ".converted.png")
        if orig.exists() and before.exists() and after.exists():
            sheet = labelled_row([Image.open(orig).convert("RGB"), Image.open(before).convert("RGB"), Image.open(after).convert("RGB")],
                                 ["original (resvg)", "before: %s, %s%% differ" % (a, po.get("diff_pct", "-")),
                                  "after: %s, %s%% differ" % (b, pn.get("diff_pct", "-"))], tuple(f["box_px"]))
            sheet.save(out / "compare" / (key + ".png"))
    (out / "compare.md").write_text("\n".join(lines) + "\n")


# ---- main --------------------------------------------------------------------------------------------------------
def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--out", required=True, help="run folder (outside git); its name is the run's name")
    ap.add_argument("--converter", default=str(DEFAULT_CONVERTER), help="folder holding svg2pptx_native.py")
    ap.add_argument("--testset", default=str(DEFAULT_TESTSET))
    ap.add_argument("--name", help="run name (default: the --out folder's name)")
    ap.add_argument("--width", type=int, default=1600, help="picture width in px (height follows the 16:9 slide)")
    ap.add_argument("--only", help="only files whose id (group/file.svg) contains this text")
    ap.add_argument("--lo-profile", help="LibreOffice profile folder (default: lo-measure beside --out)")
    ap.add_argument("--resvg", help="resvg executable")
    ap.add_argument("--combined-deck", help="also write the run's deck (every test file, one slide each) to this path")
    ap.add_argument("--rendered-pdf", help="score this PDF of the combined deck (one page per slide) instead of LibreOffice")
    ap.add_argument("--renderer-name", default=None, help="who rendered --rendered-pdf (e.g. powerpoint)")
    ap.add_argument("--slide-order", help="slide-order.json of the run whose deck --rendered-pdf shows (checked)")
    ap.add_argument("--compare", help="another run folder: write compare.md and original | before | after pictures")
    ap.add_argument("--no-run", action="store_true", help="reuse report.json in --out; only redo --compare")
    a = ap.parse_args(argv)

    out = Path(a.out).resolve()
    if a.no_run:
        report = json.loads((out / "report.json").read_text())
        if a.compare:
            compare_runs(out, report, a.compare)
        return 0
    for sub in ("render", "pictures", "pages"):
        (out / sub).mkdir(parents=True, exist_ok=True)
    width = a.width
    height = int(round(width * SLIDE_H_EMU / SLIDE_W_EMU))
    resvg = find_resvg(a.resvg)
    mod, conv_path = load_converter(a.converter)
    files = test_files(a.testset)
    if a.only:
        files = [f for f in files if a.only in f["id"]]
    conv_sha = sha256(conv_path)

    deck = out / "deck.pptx"
    prs, conv_results = build_deck(mod, files, deck)
    order = {"converter_sha256": conv_sha,
             "slides": [{"slide": k + 1, "id": f["id"], "svg_sha256": sha256(f["path"])} for k, f in enumerate(files)]}
    (out / "slide-order.json").write_text(json.dumps(order, indent=1) + "\n")
    if a.combined_deck:
        cd = Path(a.combined_deck).resolve()
        cd.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(deck, cd)
        cd.with_name(cd.stem + ".slide-order.json").write_text(json.dumps(order, indent=1) + "\n")

    if a.rendered_pdf:
        renderer = a.renderer_name or "external PDF"
        if a.slide_order:
            given = json.loads(Path(a.slide_order).read_text())
            if [s["id"] for s in given["slides"]] != [s["id"] for s in order["slides"]]:
                sys.exit("--slide-order lists other files or another order than this test set: rerun with the same --only")
            stale = [s["id"] for s, t in zip(given["slides"], order["slides"]) if s["svg_sha256"] != t["svg_sha256"]]
            if stale:
                print("warning: test files changed since that deck was made: %s" % ", ".join(stale), file=sys.stderr)
            if given["converter_sha256"] != conv_sha:
                sys.exit("--slide-order was written by another converter (sha256 %s), not %s: pass the same --converter"
                         % (given["converter_sha256"][:12], conv_sha[:12]))
        pdf = Path(a.rendered_pdf).resolve()
    else:
        renderer = "libreoffice: " + tool_version(["soffice", "--version"])
        profile = Path(a.lo_profile) if a.lo_profile else out.parent / "lo-measure"
        pdf = soffice_pdf(deck, out, profile)
    pages = pdf_pages(pdf, width, height, out / "pages")
    if len(pages) != len(files):
        sys.exit("the PDF has %d pages for %d test files" % (len(pages), len(files)))

    report = {"run": a.name or out.name,
              "converter": {"path": str(conv_path), "sha256": conv_sha},
              "render": {"renderer": renderer, "pdf": str(pdf), "reference": "resvg " + tool_version([resvg, "--version"]),
                         "width": width, "height": height, "diff_level": DIFF_LEVEL, "blur_px": BLUR_RADIUS,
                         "ink_level": INK_LEVEL, "label_mask_dilate_px": TEXT_MASK_DILATE_PX,
                         "label_mask_level": TEXT_MASK_LEVEL},
              "files": []}
    for k, (it, res, page) in enumerate(zip(files, conv_results, pages)):
        key = it["id"].replace("/", "__")[:-4]
        feat = svg_features(it["path"])
        box = fit_box(*feat["viewbox"])
        bpx = box_px(box, width)
        facts = deck_slide_facts(prs.slides[k]._element)
        n, m, word, split = live_text(feat["texts"], facts["texts"], facts["paragraphs"], feat["text_lines"])
        dropped, at_risk = independent_findings(feat, facts, n)
        orig = render_original(resvg, it["path"], box, width, height, out / "render" / (key + ".original.png"))
        conv = Image.open(page).convert("RGB")
        conv.save(out / "render" / (key + ".converted.png"))
        x0, y0, x1, y1 = bpx
        bare = render_original(resvg, strip_text(it["path"], out / "render" / (key + ".notext.svg")), box, width, height,
                               out / "render" / (key + ".notext.png"))
        lmask = label_mask(orig, bare)
        Image.fromarray(lmask.astype(np.uint8) * 255).save(out / "render" / (key + ".labelmask.png"))
        crop_mask = lmask[y0:y1, x0:x1]
        px = diff_metrics(orig.crop(bpx), conv.crop(bpx), crop_mask)
        px["graphics_diff_pct_deckmask"] = diff_metrics(orig.crop(bpx), conv.crop(bpx),
                                                        text_mask(facts["text_boxes"], bpx, width))["graphics_diff_pct"]
        px["label_mask_px"] = int(crop_mask.sum())
        px["label_mask_sha256"] = hashlib.sha256(np.packbits(crop_mask).tobytes()).hexdigest()
        outside = ink_outside(conv, bpx)
        px["ink_outside_box_px"] = outside
        if outside:
            dropped["ink outside the fit box (px)"] = outside
        ga = np.asarray(orig.convert("L").filter(ImageFilter.GaussianBlur(BLUR_RADIUS)), dtype=np.float32)
        gb = np.asarray(conv.convert("L").filter(ImageFilter.GaussianBlur(BLUR_RADIUS)), dtype=np.float32)
        dx, dy, _, _ = best_shift(ga, gb, bpx, GLOBAL_SEARCH_PX)
        px["global_shift_px"] = [dx, dy]
        # the same metric with the converted picture moved back by that uniform offset: how much of diff_pct is
        # a whole-figure offset between the two renderers rather than a difference in what is drawn
        moved = Image.new("RGB", conv.size, "white")
        moved.paste(conv, (-dx, -dy))
        px["diff_pct_aligned"] = diff_metrics(orig.crop(bpx), moved.crop(bpx))["diff_pct"]
        shifts = text_shifts(orig, conv, facts["text_boxes"], width)
        ts = None
        if shifts:
            mags = sorted(math.hypot(s["dx"], s["dy"]) for s in shifts)
            ts = {"median": round(mags[len(mags) // 2], 1), "max": round(mags[-1], 1), "labels": shifts}
        labelled_row([orig, conv], ["original (resvg)", "converted (%s): %s%% differ" % (renderer.split(":")[0], px["diff_pct"])],
                     bpx).save(out / "pictures" / (key + ".png"))
        report["files"].append({
            "id": it["id"], "group": it["group"], "file": it["file"], "slide": k + 1, "svg_sha256": sha256(it["path"]),
            "converter": res, "deck": {"counts": facts["counts"], "line_ends": facts["line_ends"]},
            "svg": {"elements": feat["elements"], "drawn_shapes": feat["drawn_shapes"], "features": feat["features"],
                    "texts": len(feat["texts"])},
            "independent": {"dropped": dropped, "at_risk": at_risk},
            "text": {"svg_texts": m, "live_texts": n, "split_texts": split, "live": word, "deck_text_boxes": len(facts["text_boxes"])},
            "box_emu": list(box), "box_px": list(bpx), "pixels": px, "text_shift_px": ts,
        })
        print("%-40s diff %6.2f%%  ink %6.2f%%  graphics %6.2f%%  live %s" % (it["id"], px["diff_pct"], px["ink_diff_pct"], px["graphics_diff_pct"], word))
    report["groups"] = group_summary(report["files"])
    (out / "report.json").write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
    (out / "report.md").write_text(md_table(report))
    if a.compare:
        compare_runs(out, report, a.compare)
    return 0


if __name__ == "__main__":
    sys.exit(main())
