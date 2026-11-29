"""Build a3-fixture-rich.pptx: what the timing corpus lacks, for deck_edit's tests.

Run with the plugin repository's Python (python-pptx installed):

    ~/dev/chimaera-plugin-pptx/.venv/bin/python tests/acceptance/make_rich_fixture.py <out-dir>

Six slides from the Academic theme: speaker notes on two, a PNG picture, a
table, a native chart (with its embedded workbook), a shape whose click jumps
to another slide, and two sections written into ppt/presentation.xml after
python-pptx saves, as PowerPoint writes them (`p14:sectionLst` in the
presentation's `p:extLst`). Then PowerPoint opens and saves it
(powerpoint_accept.py) and its saved version is kept as `rich.pptx`.
"""

import re
import struct
import sys
import zipfile
import zlib
from pathlib import Path

from pptx import Presentation
from pptx.chart.data import CategoryChartData
from pptx.enum.chart import XL_CHART_TYPE
from pptx.util import Inches

HERE = Path(__file__).resolve().parent
THEME = HERE.parent.parent / "themes/out/academic.pptx"


def png(w: int, h: int) -> bytes:
    """A small two-colour PNG (no Pillow needed)."""
    rows = b""
    for y in range(h):
        row = bytearray([0])
        for x in range(w):
            row += bytes((40, 90, 160) if (x // 16 + y // 16) % 2 else (230, 200, 80))
        rows += bytes(row)

    def chunk(kind: bytes, data: bytes) -> bytes:
        c = kind + data
        return struct.pack(">I", len(data)) + c + struct.pack(">I", zlib.crc32(c))

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def layout(prs, name):
    return next(l for l in prs.slide_layouts if l.name == name)


def build(out: Path) -> None:
    prs = Presentation(str(THEME))
    s1 = prs.slides.add_slide(layout(prs, "Title"))
    s1.shapes.title.text = "Rich fixture"
    s1.placeholders[1].text = "Notes, a picture, a table, a chart, a link, sections"
    s1.notes_slide.notes_text_frame.text = "Speaker notes on the title slide.\nA second paragraph."

    s2 = prs.slides.add_slide(layout(prs, "Title and Content"))
    s2.shapes.title.text = "What this deck holds"
    body = s2.placeholders[1].text_frame
    body.text = "Notes on slides 1 and 2"
    for t, lvl in [("A PNG picture on slide 3", 0), ("A table on slide 4", 0), ("A native chart", 1), ("A link to slide 6", 0)]:
        p = body.add_paragraph()
        p.text = t
        p.level = lvl
    s2.notes_slide.notes_text_frame.text = "Notes on the second slide."

    s3 = prs.slides.add_slide(layout(prs, "Title Only"))
    s3.shapes.title.text = "A picture"
    pic_path = out / "a3-fixture-rich.png"
    pic_path.write_bytes(png(128, 96))
    s3.shapes.add_picture(str(pic_path), Inches(3), Inches(2), Inches(4), Inches(3)).name = "Checker picture"
    pic_path.unlink()

    s4 = prs.slides.add_slide(layout(prs, "Title Only"))
    s4.shapes.title.text = "A table"
    tbl = s4.shapes.add_table(3, 3, Inches(1), Inches(2), Inches(8), Inches(2))
    tbl.name = "Results table"
    for r, row in enumerate([["Sample", "Reads", "Mapped"], ["A", "1.2M", "94%"], ["B", "0.9M", "91%"]]):
        for c, v in enumerate(row):
            tbl.table.cell(r, c).text = v

    s5 = prs.slides.add_slide(layout(prs, "Title Only"))
    s5.shapes.title.text = "A chart"
    data = CategoryChartData()
    data.categories = ["Jan", "Feb", "Mar"]
    data.add_series("Reads", (1.2, 0.9, 1.5))
    s5.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, Inches(1), Inches(1.8), Inches(8), Inches(4.5), data).name = "Reads chart"

    s6 = prs.slides.add_slide(layout(prs, "Closing"))
    s6.shapes.title.text = "The end"
    s6.placeholders[1].text = "Back to the start: click the box"
    back = s6.shapes.add_textbox(Inches(1), Inches(5.5), Inches(4), Inches(0.6))
    back.name = "Back link"
    back.text_frame.text = "Go to the chart slide"
    back.click_action.target_slide = s5

    path = out / "a3-fixture-rich.pptx"
    prs.save(str(path))
    add_sections(path, [("Introduction", [s1, s2]), ("Results", [s3, s4, s5, s6])])
    print(path)


def add_sections(path: Path, sections) -> None:
    """`p14:sectionLst` in the presentation's `p:extLst`, as PowerPoint writes it."""
    ids = {}
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        parts = {n: z.read(n) for n in names}
        infos = {n: z.getinfo(n) for n in names}
    xml = parts["ppt/presentation.xml"].decode("utf-8")
    for m in re.finditer(r'<p:sldId id="(\d+)" r:id="(rId\d+)"/>', xml):
        ids[m.group(2)] = m.group(1)
    rels = parts["ppt/_rels/presentation.xml.rels"].decode("utf-8")
    by_target = {}
    for m in re.finditer(r'<Relationship Id="(rId\d+)" Type="[^"]*/slide" Target="([^"]+)"/>', rels):
        by_target[m.group(2)] = m.group(1)
    guids = ["{5C7F1A2E-3B4D-4E6F-8A9B-0C1D2E3F4A5B}", "{6D8A2B3F-4C5E-4F70-9BAC-1D2E3F4A5B6C}"]
    sec = ""
    for (name, slides), guid in zip(sections, guids):
        sids = ""
        for s in slides:
            target = s.part.partname.lstrip("/").removeprefix("ppt/")
            sids += f'<p14:sldId id="{ids[by_target[target]]}"/>'
        sec += f'<p14:section name="{name}" id="{guid}"><p14:sldIdLst>{sids}</p14:sldIdLst></p14:section>'
    ext = (
        '<p:extLst><p:ext uri="{521415D9-36F7-43E2-AB2F-B90AF26B5E84}">'
        '<p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main">'
        f"{sec}</p14:sectionLst></p:ext></p:extLst>"
    )
    assert "<p:extLst>" not in xml
    xml = xml.replace("</p:presentation>", ext + "</p:presentation>")
    parts["ppt/presentation.xml"] = xml.encode("utf-8")
    tmp = path.with_suffix(".tmp")
    with zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as z:
        for n in names:
            z.writestr(infos[n], parts[n], compress_type=zipfile.ZIP_DEFLATED)
    tmp.replace(path)


if __name__ == "__main__":
    out = Path(sys.argv[1]).resolve()
    out.mkdir(parents=True, exist_ok=True)
    build(out)
