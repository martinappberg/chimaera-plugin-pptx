#!/usr/bin/env python3
"""Two probe decks that show which box PowerPoint and LibreOffice lay a gradient over.

    python svg/make_gradient_probes.py <folder>     writes svgr-gradprobe.pptx and svgr-linprobe.pptx
    soffice --headless --convert-to pdf --outdir <folder>/lo <folder>/svgr-*.pptx
    python svg/powerpoint_check.py export <folder>/svgr-gradprobe.pptx <folder>/svgr-linprobe.pptx

Every gradient has hard-edged stops, so where a colour changes can be read off a picture of the slide. What they showed on
2026-11-28 (LibreOffice 26.8.2, PowerPoint for Mac 16.115.2) is in docs/svg-to-shapes.md, "Gradients: which box, and what
shape"; crates/svgshape writes gradients by those findings.

svgr-gradprobe.pptx, a radial gradient (`path="circle"`, red to 30 %, white to 60 %, blue beyond) on:
  A  a 4:1 rectangle             B  a square freeform inside a 4:1 frame
  C  B with two corner marks of no area        D  B with two corner marks one EMU across
  E  a square                    F  a 1:3 rectangle

svgr-linprobe.pptx, a horizontal linear gradient in four equal bands on a stadium whose end handles reach 0 and 4,000,000
while the drawn curve reaches 250,000 and 3,750,000. Ticks above each shape mark where the bands change if the gradient's box
is the frame (4,000,000 wide):
  1  frame = the box of all points (handles too)        2  the same, with two corner marks one EMU across
  3  frame = the box of the drawn curve, the handles outside the path's box
"""
from __future__ import annotations

import sys
from pathlib import Path

NS = ('xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" '
      'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"')


def deck():
    from pptx import Presentation
    from pptx.util import Emu
    prs = Presentation()
    prs.slide_width, prs.slide_height = Emu(12192000), Emu(6858000)
    return prs, prs.slides.add_slide(prs.slide_layouts[6]).shapes._spTree


def bands(colours):
    """Hard-edged stops: each colour holds its share of the gradient line."""
    out, n = "", len(colours)
    for i, c in enumerate(colours):
        out += ('<a:gs pos="%d"><a:srgbClr val="%s"/></a:gs><a:gs pos="%d"><a:srgbClr val="%s"/></a:gs>'
                % (i * 100000 // n, c, (i + 1) * 100000 // n, c))
    return out


def marks(w, h, size):
    """Two corner marks: triangles `size` EMU across, or points when size is 0."""
    if size == 0:
        return ('<a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:close/><a:moveTo><a:pt x="%d" y="%d"/></a:moveTo><a:close/>'
                % (w, h))
    return ('<a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="%d" y="0"/></a:lnTo><a:lnTo><a:pt x="0" y="%d"/></a:lnTo>'
            '<a:close/><a:moveTo><a:pt x="%d" y="%d"/></a:moveTo><a:lnTo><a:pt x="%d" y="%d"/></a:lnTo><a:lnTo>'
            '<a:pt x="%d" y="%d"/></a:lnTo><a:close/>' % (size, size, w, h, w - size, h, w, h - size))


def shape(i, x, y, w, h, geom, fill, line='<a:ln><a:noFill/></a:ln>'):
    from pptx.oxml import parse_xml
    return parse_xml('<p:sp %s><p:nvSpPr><p:cNvPr id="%d" name="s%d"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm>'
                     '<a:off x="%d" y="%d"/><a:ext cx="%d" cy="%d"/></a:xfrm>%s%s%s</p:spPr></p:sp>'
                     % (NS, i, i, x, y, w, h, geom, fill, line))


def freeform(w, h, path):
    return ('<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="0" t="0" r="r" b="b"/><a:pathLst>'
            '<a:path w="%d" h="%d">%s</a:path></a:pathLst></a:custGeom>' % (w, h, path))


def radial_probe(out: Path):
    prs, tree = deck()
    rings = ('<a:gs pos="0"><a:srgbClr val="FF0000"/></a:gs><a:gs pos="30000"><a:srgbClr val="FF0000"/></a:gs>'
             '<a:gs pos="30000"><a:srgbClr val="FFFFFF"/></a:gs><a:gs pos="60000"><a:srgbClr val="FFFFFF"/></a:gs>'
             '<a:gs pos="60000"><a:srgbClr val="0000FF"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000FF"/></a:gs>')
    fill = ('<a:gradFill rotWithShape="1"><a:gsLst>%s</a:gsLst><a:path path="circle"><a:fillToRect l="50000" t="50000" '
            'r="50000" b="50000"/></a:path></a:gradFill>' % rings)
    rect = '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>'
    w, h = 4000000, 1000000
    square = ('<a:moveTo><a:pt x="1500000" y="0"/></a:moveTo><a:lnTo><a:pt x="2500000" y="0"/></a:lnTo><a:lnTo>'
              '<a:pt x="2500000" y="1000000"/></a:lnTo><a:lnTo><a:pt x="1500000" y="1000000"/></a:lnTo><a:close/>')
    tree.append(shape(10, 500000, 300000, w, h, rect, fill))
    tree.append(shape(11, 500000, 1700000, w, h, freeform(w, h, square), fill))
    tree.append(shape(12, 500000, 3100000, w, h, freeform(w, h, square + marks(w, h, 0)), fill))
    tree.append(shape(13, 500000, 4500000, w, h, freeform(w, h, square + marks(w, h, 1)), fill))
    tree.append(shape(14, 6000000, 300000, 1000000, 1000000, rect, fill))
    tree.append(shape(15, 7500000, 300000, 1000000, 3000000, rect, fill))
    prs.save(str(out / "svgr-gradprobe.pptx"))


def linear_probe(out: Path):
    from pptx.oxml import parse_xml
    prs, tree = deck()
    fill = ('<a:gradFill rotWithShape="1"><a:gsLst>%s</a:gsLst><a:lin ang="0" scaled="0"/></a:gradFill>'
            % bands(["FF0000", "FFFFFF", "0000FF", "00AA00"]))

    def stadium(dx=0):
        def pt(x, y):
            return '<a:pt x="%d" y="%d"/>' % (x - dx, y)
        return ('<a:moveTo>%s</a:moveTo><a:lnTo>%s</a:lnTo><a:cubicBezTo>%s%s%s</a:cubicBezTo><a:lnTo>%s</a:lnTo>'
                '<a:cubicBezTo>%s%s%s</a:cubicBezTo><a:close/>'
                % (pt(1000000, 0), pt(3000000, 0), pt(4000000, 0), pt(4000000, 2000000), pt(3000000, 2000000),
                   pt(1000000, 2000000), pt(0, 2000000), pt(0, 0), pt(1000000, 0)))

    def tick(i, x, y):
        return parse_xml('<p:cxnSp %s><p:nvCxnSpPr><p:cNvPr id="%d" name="t%d"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr>'
                         '<a:xfrm><a:off x="%d" y="%d"/><a:ext cx="0" cy="250000"/></a:xfrm><a:prstGeom prst="line"><a:avLst/>'
                         '</a:prstGeom><a:ln w="12700"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:ln></p:spPr>'
                         '</p:cxnSp>' % (NS, i, i, x, y))
    w, h, x = 4000000, 2000000, 1000000
    rows = [(300000, shape(10, x, 550000, w, h, freeform(w, h, stadium()), fill)),
            (2500000, shape(11, x, 2750000, w, h, freeform(w, h, stadium() + marks(w, h, 1)), fill)),
            (4700000, shape(12, x + 250000, 4900000, 3500000, h, freeform(3500000, h, stadium(250000)), fill))]
    n = 20
    for y, sp in rows:
        tree.append(sp)
        for at in (1000000, 2000000, 3000000):
            n += 1
            tree.append(tick(n, x + at, y))
    prs.save(str(out / "svgr-linprobe.pptx"))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    folder = Path(sys.argv[1])
    folder.mkdir(parents=True, exist_ok=True)
    radial_probe(folder)
    linear_probe(folder)
    print("wrote svgr-gradprobe.pptx and svgr-linprobe.pptx in", folder)
