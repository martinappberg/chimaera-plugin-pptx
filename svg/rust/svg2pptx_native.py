"""The Rust converter (crates/svgshape) behind the interface svg/measure.py drives.

    cargo build --release --features raster --manifest-path crates/svgshape/Cargo.toml --target-dir target
    python svg/measure.py --out <run folder> --converter svg/rust [--compare <a run of the Python converter>]

measure.py loads a folder's svg2pptx_native.py and calls build_slide(prs, svg_path), which adds one slide and hands
back three Counters (made, dropped, approximated). This module does that with the converter the plugin ships: it runs
the `svgshape` command (SVGSHAPE_BIN, or target/release, or target/debug) and puts the group it prints onto a blank
slide, embedding the pictures the group refers to. Nothing here converts anything itself.
"""
from __future__ import annotations

import json
import os
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
NS_DECL = ('xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" '
           'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" '
           'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"')
TIMEOUT = 300


def binary():
    given = os.environ.get("SVGSHAPE_BIN")
    for c in (given, ROOT / "target" / "release" / "svgshape", ROOT / "target" / "debug" / "svgshape"):
        if c and Path(c).exists():
            return str(c)
    raise FileNotFoundError("no svgshape binary: build crates/svgshape with --features raster, or set SVGSHAPE_BIN")


def fit_box(fig_w, fig_h, slide_w, slide_h):
    """Where measure.py expects a figure: fitted inside the slide and centred; a 16:9 figure fills it."""
    k = min(slide_w / fig_w, slide_h / fig_h)
    if abs(fig_w / fig_h - 16 / 9) < 0.01:
        w, h = slide_w, slide_h
    else:
        w, h = round(fig_w * k), round(fig_h * k)
    return ((slide_w - w) // 2, (slide_h - h) // 2, w, h)


def convert(svg_path, frame, first_id, media_dir, theme_color=None, name=None):
    """Run the converter on one file; the JSON it prints, as a dict."""
    cmd = [binary(), "convert", str(svg_path), "--frame", ",".join(str(int(v)) for v in frame),
           "--first-id", str(first_id), "--media-dir", str(media_dir)]
    if theme_color:
        cmd += ["--tint", theme_color]
    if name:
        cmd += ["--name", name]
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=TIMEOUT)
    if r.returncode != 0:
        raise RuntimeError("svgshape failed (%d): %s" % (r.returncode, r.stderr.strip()[:300]))
    return json.loads(r.stdout)


def build_slide(prs, svg_path, report=True, theme_colors=None):
    """Add one slide with the native objects of svg_path. Returns (stats, warnings, approximations)."""
    from pptx.oxml import parse_xml
    slide = prs.slides.add_slide(prs.slide_layouts[6])
    tree = slide.shapes._spTree
    first_id = max([int(v) for v in tree.xpath(".//p:cNvPr/@id")] or [1]) + 1
    tint = (theme_colors or {}).get("currentColor")
    stats, warn, approx = Counter(), Counter(), Counter()
    with tempfile.TemporaryDirectory() as tmp:
        # The figure's own size decides the frame; the converter reports it, so ask once with the whole slide.
        out = convert(svg_path, (0, 0, prs.slide_width, prs.slide_height), first_id, tmp, tint)
        size = out.get("size") or [0, 0]
        if size[0] > 0 and size[1] > 0 and abs(size[0] / size[1] - 16 / 9) < 0.01:
            # measure.py's box for a 16:9 figure is the whole slide, stretched by under 1 %: nothing to redo.
            pass
        stats.update(out["report"]["stats"])
        warn.update(out["report"]["warn"])
        approx.update(out["report"]["approx"])
        if out["report"].get("error"):
            warn["conversion failed (%s): figure not drawn" % out["report"]["error"][:80]] += 1
        xml = out["xml"]
        if xml:
            for m in out["media"]:
                _, rid = slide.part.get_or_add_image_part(m["file"])
                xml = xml.replace(m["token"], rid)
            tree.append(parse_xml("<p:wrap %s>%s</p:wrap>" % (NS_DECL, xml))[0])
    cSld = slide._element.find("{http://schemas.openxmlformats.org/presentationml/2006/main}cSld")
    cSld.insert(0, parse_xml('<p:bg %s><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:effectLst/>'
                             "</p:bgPr></p:bg>" % NS_DECL))
    return stats, warn, approx
