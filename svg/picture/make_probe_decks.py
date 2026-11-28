"""Build the two probe decks and their manifest.

python svg/picture/make_probe_decks.py OUT_DIR

OUT_DIR/svgpic-probes.pptx  one probe per slide, honest PNG fallback (resvg's render)
OUT_DIR/svgpic-marked.pptx  the same, with every fallback framed in magenta and stamped "PNG FALLBACK"
OUT_DIR/svgpic-manifest.json  picture box, slide-id code geometry and probe list, read by compare.py

Every slide advances after 1 s with no transition effect, so a movie export has one second per slide. A row of
black and white squares in the bottom-left corner encodes the slide number, so compare.py can tell frames apart
by their content whatever the movie's timing or resolution.
"""

from __future__ import annotations

import io
import json
import os
import sys

from lxml import etree
from PIL import Image, ImageDraw, ImageFont
from pptx import Presentation
from pptx.dml.color import RGBColor
from pptx.enum.shapes import MSO_SHAPE
from pptx.util import Emu, Pt

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from svg_picture import (EMU_PER_INCH, SLIDE_H, SLIDE_W, add_svg_picture, fallback_pixels, fit_box,  # noqa: E402
                         new_16x9, render_png, svg_size)

HERE = os.path.dirname(os.path.abspath(__file__))
PROBE_DIR = os.path.join(HERE, "probes")
P_NS = "http://schemas.openxmlformats.org/presentationml/2006/main"

# The picture box every probe is fitted into: 8 x 6 in, centred, i.e. x 0.2-0.8 and y 0.1-0.9 of the slide.
BOX = (2438400, 685800, 7315200, 5486400)
MAGENTA = (255, 0, 255)

# Slide-id code: guard, 7 bits of the slide number (LSB first), guard; the second row is the complement of the
# first so a frame caught mid-fade, or a slide without the code, is rejected instead of misread.
CELL = int(0.18 * EMU_PER_INCH)
CODE_X, CODE_Y = int(0.25 * EMU_PER_INCH), int(6.8 * EMU_PER_INCH)
CODE_BITS = 7

# (file stem, what it tests, scan_svg codes it must trigger, exactly)
PROBES = [
    ("01-baseline", "rects, circles, paths, strokes, dashes, opacity", []),
    ("02-gradient-linear", "linear gradients, gradientTransform, spreadMethod reflect/repeat", ["gradient-transform", "gradient-spread"]),
    ("03-gradient-radial", "radial gradients, focus, spreadMethod repeat, gradientTransform", ["gradient-transform", "gradient-spread", "gradient-focus"]),
    ("04-clip-path", "clipPath, convex and non-convex, on a group", ["clip-path"]),
    ("05-mask", "luminance mask with a gradient; black/white mask", ["mask"]),
    ("06-filter-shadow", "feDropShadow and feGaussianBlur+feOffset+feMerge", ["fe-drop-shadow", "filter"]),
    ("07-filter-blur-glow", "feGaussianBlur blur and a flood+composite glow", ["filter"]),
    ("08-filter-color-matrix", "feColorMatrix saturate 0 and a channel-swap matrix", ["filter"]),
    ("09-pattern", "pattern fill, userSpaceOnUse, patternTransform", ["pattern"]),
    ("10-markers", "marker-start/mid/end, orient auto", ["marker"]),
    ("11-use-symbol", "<use> of a <symbol> with viewBox and of a <g>, inherited fill", ["use-symbol"]),
    ("12-text-basics", "text-anchor, tspan dx/dy, rotate, letter-spacing, dominant-baseline, bold italic", ["text-baseline", "text-glyph-rotate", "text-layout"]),
    ("13-text-on-path", "textPath with startOffset 50% and text-anchor middle", ["text-on-path"]),
    ("14-font-system", "named system fonts (Helvetica, Arial, Times New Roman, Courier New, Georgia, Verdana)", []),
    ("15-font-generic", "generic families only (serif, sans-serif, monospace, cursive, fantasy)", ["generic-font"]),
    ("16-font-missing", "a made-up family with and without a fallback list", ["missing-font"]),
    ("17-font-external", "@font-face with a URL (never fetched)", ["external-font", "missing-font", "css-style-block"]),
    ("18-css", "<style> classes, style=\"\", var(--x), currentColor", ["css-style-block", "style-attribute", "css-variables", "current-color"]),
    ("19-foreign-object", "foreignObject with HTML", ["foreign-object"]),
    ("20-image-embedded", "data: URI PNG via xlink:href and via href", ["embedded-image", "href-without-xlink"]),
    ("21-image-external", "<image> with an http URL (never fetched)", ["external-image", "href-without-xlink"]),
    ("22-blend-mode", "mix-blend-mode multiply and screen", ["style-attribute", "blend-mode"]),
    ("23-paint-order", "paint-order stroke on text and a rect", ["paint-order"]),
    ("24-non-scaling-stroke", "vector-effect non-scaling-stroke under a 4x1 scale", ["non-scaling-stroke"]),
    ("25-nested-svg", "nested <svg> with preserveAspectRatio meet, none, slice", ["nested-svg"]),
    ("26-viewbox-origin", "viewBox with a non-zero origin", ["viewbox-offset"]),
    ("27-no-size", "root <svg> without width/height", ["no-intrinsic-size"]),
    ("28-matplotlib", "matplotlib line plot, live text, legend (real world)", ["clip-path", "css-style-block", "style-attribute", "use-symbol"]),
]


def code_cells(n: int) -> list[tuple[int, int, bool]]:
    """(column, row, black) for slide number n."""
    if not 0 < n < 2 ** CODE_BITS:
        raise ValueError(f"slide number {n} does not fit in {CODE_BITS} bits")
    bits = [True] + [bool(n >> i & 1) for i in range(CODE_BITS)] + [True]
    cells = [(i, 0, b) for i, b in enumerate(bits)]
    cells += [(i, 1, True if i in (0, len(bits) - 1) else not b) for i, b in enumerate(bits)]
    return cells


def _font(size: int):
    for path in ("/System/Library/Fonts/Helvetica.ttc", "/Library/Fonts/Arial.ttf",
                 "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"):
        if os.path.exists(path):
            return ImageFont.truetype(path, size)
    return ImageFont.load_default(size=size)


def mark_png(png: bytes) -> bytes:
    """Burn a magenta frame and the words PNG FALLBACK into a fallback image."""
    im = Image.open(io.BytesIO(png)).convert("RGBA")
    bg = Image.new("RGBA", im.size, (255, 255, 255, 255))
    im = Image.alpha_composite(bg, im)
    d = ImageDraw.Draw(im)
    w, h = im.size
    t = max(4, round(0.03 * min(w, h)))
    d.rectangle([0, 0, w - 1, h - 1], outline=MAGENTA, width=t)
    f = _font(max(12, h // 12))
    text = "PNG FALLBACK"
    l, tp, r, b = d.textbbox((0, 0), text, font=f)
    x, y = (w - (r - l)) // 2, h - t - (b - tp) - h // 20
    d.rectangle([x - 12, y - 8 + tp, x + (r - l) + 12, y + b + 8], fill=(255, 255, 255, 255), outline=MAGENTA, width=3)
    d.text((x - l, y), text, font=f, fill=MAGENTA)
    out = io.BytesIO()
    im.convert("RGB").save(out, "PNG", optimize=True)
    return out.getvalue()


def set_auto_advance(slide, ms: int = 1000) -> None:
    """<p:transition advTm=ms/> right after p:clrMapOvr (the schema order is cSld, clrMapOvr, transition, timing)."""
    sld = slide._element
    for old in sld.findall(f"{{{P_NS}}}transition"):
        sld.remove(old)
    tr = etree.Element(f"{{{P_NS}}}transition", advTm=str(ms))
    anchor = sld.find(f"{{{P_NS}}}clrMapOvr")
    if anchor is None:
        anchor = sld.find(f"{{{P_NS}}}cSld")
    anchor.addnext(tr)


def add_label(slide, text: str) -> None:
    tb = slide.shapes.add_textbox(Emu(int(0.25 * EMU_PER_INCH)), Emu(int(0.2 * EMU_PER_INCH)),
                                  Emu(int(2.1 * EMU_PER_INCH)), Emu(int(0.4 * EMU_PER_INCH)))
    tb.name = "probe label"
    run = tb.text_frame.paragraphs[0].add_run()
    run.text = text
    run.font.size, run.font.name = Pt(14), "Arial"
    run.font.color.rgb = RGBColor(0x40, 0x40, 0x40)


def add_code(slide, n: int) -> None:
    for col, row, black in code_cells(n):
        s = slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, Emu(CODE_X + col * CELL), Emu(CODE_Y + row * CELL),
                                   Emu(CELL), Emu(CELL))
        s.name = f"slide code {col},{row}"
        s.fill.solid()
        s.fill.fore_color.rgb = RGBColor(0, 0, 0) if black else RGBColor(0xFF, 0xFF, 0xFF)
        s.line.fill.background()
        s.shadow.inherit = False


def build(out_dir: str) -> dict:
    os.makedirs(out_dir, exist_ok=True)
    decks = {"svgpic-probes": new_16x9(), "svgpic-marked": new_16x9()}
    manifest = {
        "slide_emu": [SLIDE_W, SLIDE_H],
        "box_emu": list(BOX),
        "box_frac": [BOX[0] / SLIDE_W, BOX[1] / SLIDE_H, BOX[2] / SLIDE_W, BOX[3] / SLIDE_H],
        "code": {"x_frac": CODE_X / SLIDE_W, "y_frac": CODE_Y / SLIDE_H, "cell_w_frac": CELL / SLIDE_W,
                 "cell_h_frac": CELL / SLIDE_H, "bits": CODE_BITS},
        "advance_ms": 1000,
        "probes": [],
    }
    for n, (stem, what, codes) in enumerate(PROBES, 1):
        path = os.path.join(PROBE_DIR, stem + ".svg")
        with open(path, "rb") as f:
            data = f.read()
        box = fit_box(*svg_size(data), *BOX)
        png = render_png(data, fallback_pixels(box[2], box[3])[0])
        name = stem.split("-", 1)[1]
        for key, prs in decks.items():
            fallback = mark_png(png) if key == "svgpic-marked" else png
            slide = prs.slides.add_slide(prs.slide_layouts[6])
            add_svg_picture(slide, data, fallback, *box, name=f"{stem} (SVG)")
            add_label(slide, f"{n:02d} {name}")
            add_code(slide, n)
            set_auto_advance(slide, manifest["advance_ms"])
        manifest["probes"].append({"slide": n, "stem": stem, "name": name, "feature": what, "codes": codes,
                                   "svg": os.path.relpath(path, HERE),
                                   "box_frac": [box[0] / SLIDE_W, box[1] / SLIDE_H, box[2] / SLIDE_W, box[3] / SLIDE_H]})
    for key, prs in decks.items():
        out = os.path.join(out_dir, key + ".pptx")
        prs.save(out)
        Presentation(out)  # reopen: python-pptx must still read what was written
        print("wrote", out, os.path.getsize(out), "bytes")
    with open(os.path.join(out_dir, "svgpic-manifest.json"), "w") as f:
        json.dump(manifest, f, indent=1)
    return manifest


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print(__doc__.strip().splitlines()[2], file=sys.stderr)
        sys.exit(2)
    build(sys.argv[1])
