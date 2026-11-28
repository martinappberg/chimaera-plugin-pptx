"""Insert an SVG into a .pptx as a picture the way PowerPoint 2019/365 stores one.

The picture is an ordinary p:pic whose a:blip points at a PNG fallback (what every other app shows) and carries an
extension pointing at the SVG part (what PowerPoint draws). Three things must agree:

1. the slide's relationships: one image relationship to the PNG, one to /ppt/media/imageN.svg;
2. [Content_Types].xml: the .svg part resolves to image/svg+xml (python-pptx writes a per-part Override, which
   OPC treats the same as PowerPoint's own <Default Extension="svg">);
3. the blip: a:blip/a:extLst/a:ext[@uri=SVG_EXT_URI]/asvg:svgBlip[@r:embed] names the SVG relationship.

CLI: python svg/picture/svg_picture.py out.pptx a.svg [b.svg ...]  (16:9 deck, one fitted SVG per slide)
"""

from __future__ import annotations

import hashlib
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile

from lxml import etree
from pptx import Presentation
from pptx.opc.constants import RELATIONSHIP_TYPE as RT
from pptx.opc.package import Part
from pptx.presentation import Presentation as PresentationType
from pptx.util import Emu

A_NS = "http://schemas.openxmlformats.org/drawingml/2006/main"
R_NS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
ASVG_NS = "http://schemas.microsoft.com/office/drawing/2016/SVG/main"
SVG_EXT_URI = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}"
SVG_CT = "image/svg+xml"
EMU_PER_INCH = 914400
SLIDE_W, SLIDE_H = 12192000, 6858000  # 13.333 x 7.5 in, PowerPoint's 16:9

# The fallback is what LibreOffice, Keynote, Google Slides and old PowerPoint show, so it is rendered sharp enough
# for a projector at the placed size; the cap keeps one picture from bloating the deck.
MIN_PPI = 200
MAX_PX = 4000
MAX_SVG_BYTES = 20 * 1024 * 1024


def _parse_svg_root(svg_bytes: bytes):
    if len(svg_bytes) > MAX_SVG_BYTES:
        raise ValueError(f"SVG is {len(svg_bytes)} bytes, over the {MAX_SVG_BYTES} byte cap")
    # No entity expansion, no network, no DTD: SVGs come from plotting code and the web alike.
    parser = etree.XMLParser(resolve_entities=False, no_network=True, load_dtd=False, huge_tree=False)
    return etree.fromstring(svg_bytes, parser)


def _length(value: str | None) -> float | None:
    if not value:
        return None
    m = re.match(r"\s*([0-9.eE+-]+)\s*(px|pt|in|cm|mm|pc)?\s*$", value)
    if not m:
        return None  # percentages and the like give no intrinsic size
    k = {"px": 1, None: 1, "pt": 96 / 72, "in": 96, "cm": 96 / 2.54, "mm": 96 / 25.4, "pc": 16}[m.group(2)]
    try:
        v = float(m.group(1)) * k
    except ValueError:
        return None  # "." or "1e": unreadable, so the other source of size is used
    return v if v > 0 else None


def _viewbox_size(vb: str | None) -> tuple[float, float] | None:
    if not vb:
        return None
    try:
        parts = [float(p) for p in re.split(r"[\s,]+", vb.strip())]
    except ValueError:
        return None
    if len(parts) == 4 and parts[2] > 0 and parts[3] > 0:
        return parts[2], parts[3]
    return None


def svg_size(svg_bytes: bytes) -> tuple[float, float]:
    """Width and height of the SVG in CSS px: the width/height attributes, else the viewBox.

    An unreadable width, height or viewBox is skipped and the other source used; with none readable the result is
    the CSS default 300 x 150. Only XML that does not parse raises (lxml.etree.XMLSyntaxError), or a file over
    MAX_SVG_BYTES (ValueError).
    """
    root = _parse_svg_root(svg_bytes)
    w, h = _length(root.get("width")), _length(root.get("height"))
    vbw, vbh = _viewbox_size(root.get("viewBox")) or (None, None)
    if w and h:
        return w, h
    if vbw:
        if w:
            return w, w * vbh / vbw
        if h:
            return h * vbw / vbh, h
        return vbw, vbh
    return 300.0, 150.0  # the CSS default replaced-element size


def fit_box(aspect_w: float, aspect_h: float, left: int, top: int, width: int, height: int) -> tuple[int, int, int, int]:
    """The largest box of aspect aspect_w:aspect_h centred inside (left, top, width, height), never stretched."""
    if aspect_w <= 0 or aspect_h <= 0:
        raise ValueError("aspect must be positive")
    k = min(width / aspect_w, height / aspect_h)
    w, h = round(aspect_w * k), round(aspect_h * k)
    return left + (width - w) // 2, top + (height - h) // 2, w, h


def fallback_pixels(width_emu: int, height_emu: int, min_ppi: int = MIN_PPI, max_px: int = MAX_PX) -> tuple[int, int]:
    """Pixel size for the PNG fallback: at least min_ppi at the placed size, longest side capped at max_px."""
    w_in, h_in = width_emu / EMU_PER_INCH, height_emu / EMU_PER_INCH
    pw, ph = w_in * min_ppi, h_in * min_ppi
    k = min(1.0, max_px / max(pw, ph))
    return max(1, round(pw * k)), max(1, round(ph * k))


def resvg_path() -> str | None:
    return shutil.which("resvg") or (p if os.path.exists(p := os.path.expanduser("~/.cargo/bin/resvg")) else None)


RASTER_DATA = ("data:image/png", "data:image/jpeg", "data:image/jpg", "data:image/gif", "data:image/webp")
XLINK_HREF = "{http://www.w3.org/1999/xlink}href"


def sanitize_for_render(svg_bytes: bytes) -> bytes:
    """A copy of the SVG for resvg in which no reference can reach a file: only same-document #fragments and
    raster data: URIs are kept.

    resvg loads absolute and relative paths in <image>, <feImage> and <use>, so an SVG from the web could pull a
    local picture into the fallback. A data: SVG image is dropped too, because its own hrefs would be resolved the
    same way. The SVG embedded in the deck is left as it was; only the fallback render sees this copy.
    """
    root = _parse_svg_root(svg_bytes)
    for el in root.iter():
        if not isinstance(el.tag, str):
            continue
        for attr in (XLINK_HREF, "href"):
            v = el.get(attr)
            if v is None:
                continue
            ref = v.strip()
            if ref.startswith("#") or ref.lower().startswith(RASTER_DATA):
                continue
            del el.attrib[attr]
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8")


def render_png(svg_bytes: bytes, width_px: int, resvg: str | None = None) -> bytes:
    """Render the SVG with resvg at width_px (height follows the SVG's own aspect). Transparent background."""
    exe = resvg or resvg_path()
    if not exe:
        raise FileNotFoundError("resvg not found on PATH or in ~/.cargo/bin")
    with tempfile.TemporaryDirectory() as d, tempfile.TemporaryDirectory() as empty:
        src, out = os.path.join(d, "in.svg"), os.path.join(d, "out.png")
        with open(src, "wb") as f:
            f.write(sanitize_for_render(svg_bytes))
        # An empty resources dir: a relative href that slipped through resolves to nothing, not to our files.
        subprocess.run([exe, "--resources-dir", empty, "-w", str(width_px), src, out],
                       check=True, capture_output=True, timeout=120)
        with open(out, "rb") as f:
            return f.read()


def fallback_png(svg_bytes: bytes, width_emu: int, height_emu: int) -> bytes:
    return render_png(svg_bytes, fallback_pixels(width_emu, height_emu)[0])


def _svg_part(package, svg_bytes: bytes) -> Part:
    digest = hashlib.sha1(svg_bytes).hexdigest()
    for part in package.iter_parts():
        if part.content_type == SVG_CT and hashlib.sha1(part.blob).hexdigest() == digest:
            return part
    return Part(package.next_image_partname("svg"), SVG_CT, package, svg_bytes)


def add_svg_picture(prs_or_slide, svg_bytes: bytes, png_bytes: bytes, left: int, top: int, width: int, height: int,
                    name: str | None = None):
    """Add an SVG picture with a PNG fallback; returns the python-pptx Picture.

    A Presentation gets a new blank slide (layout 6 when it exists). The same SVG bytes added twice, on any slide,
    share one /ppt/media part; python-pptx already shares identical PNGs.
    """
    if isinstance(prs_or_slide, PresentationType):
        layouts = prs_or_slide.slide_layouts
        slide = prs_or_slide.slides.add_slide(layouts[6] if len(layouts) > 6 else layouts[-1])
    else:
        slide = prs_or_slide
    pic = slide.shapes.add_picture(io.BytesIO(png_bytes), Emu(left), Emu(top), Emu(width), Emu(height))
    if name:
        pic.name = name
    part = _svg_part(slide.part.package, svg_bytes)
    rid = slide.part.relate_to(part, RT.IMAGE)
    blip = pic._element.find(f".//{{{A_NS}}}blip")
    ext_lst = blip.find(f"{{{A_NS}}}extLst")
    if ext_lst is None:
        ext_lst = etree.SubElement(blip, f"{{{A_NS}}}extLst")
    ext = etree.SubElement(ext_lst, f"{{{A_NS}}}ext", uri=SVG_EXT_URI)
    sb = etree.SubElement(ext, f"{{{ASVG_NS}}}svgBlip", nsmap={"asvg": ASVG_NS})
    sb.set(f"{{{R_NS}}}embed", rid)
    return pic


def new_16x9() -> Presentation:
    prs = Presentation()
    prs.slide_width, prs.slide_height = Emu(SLIDE_W), Emu(SLIDE_H)
    return prs


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        print(__doc__.strip().splitlines()[-1], file=sys.stderr)
        return 2
    out, paths = argv[0], argv[1:]
    prs = new_16x9()
    margin = EMU_PER_INCH // 2
    for p in paths:
        with open(p, "rb") as f:
            data = f.read()
        box = fit_box(*svg_size(data), margin, margin, SLIDE_W - 2 * margin, SLIDE_H - 2 * margin)
        add_svg_picture(prs, data, fallback_png(data, box[2], box[3]), *box, name=os.path.basename(p))
    prs.save(out)
    print(f"wrote {out}: {len(paths)} slides")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
