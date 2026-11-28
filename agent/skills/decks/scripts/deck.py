"""Build PowerPoint decks from a theme's layouts (python-pptx).

    from deck import open_theme, add, add_chart, add_picture, add_table
    prs = open_theme("academic", footer="A. Researcher  ·  Annual Meeting 2026")
                                    # or business, classic, dark, or a path to any .pptx / .potx template
    s = add(prs, "Title and Content", title="Revenue doubled in Q3",
            p1=["Driven by two new markets", ("Germany: +140%", 1)])
    s = add(prs, "Figure", title="Mobile drove the gain", p2="Figure 1. Conversion by device.")
    add_chart(s, 1, "column", ["Q1", "Q2", "Q3"], {"Mobile": [2.1, 2.9, 4.4]})
    prs.save("deck.pptx")

An existing deck is changed in place, never rebuilt (ids are deck_read's):

    prs = Presentation("deck.pptx")
    s = slide_by_id(prs, 258)
    shape_by_id(s, 2).text_frame.paragraphs[0].runs[0].text = "A new title"
    add(prs, "Title and Content", after=s, title="What we do next", p1=["One", "Two"])
    prs.save("deck.pptx")

    python deck.py layouts academic|path/to/template.potx   # layout names and placeholder idx
"""
from __future__ import annotations

import copy
import io
import sys
import zipfile
from pathlib import Path

from lxml import etree
from pptx import Presentation
from pptx.chart.data import CategoryChartData, XyChartData
from pptx.dml.color import RGBColor
from pptx.enum.chart import XL_CHART_TYPE, XL_LABEL_POSITION, XL_LEGEND_POSITION, XL_MARKER_STYLE
from pptx.enum.shapes import PP_PLACEHOLDER
from pptx.opc.constants import RELATIONSHIP_TYPE as RT
from pptx.enum.dml import MSO_THEME_COLOR
from pptx.util import Emu, Inches, Pt

THEMES = Path(__file__).resolve().parent.parent / "themes"
A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
_CHROME = {PP_PLACEHOLDER.SLIDE_NUMBER, PP_PLACEHOLDER.FOOTER, PP_PLACEHOLDER.DATE}
FIGURE_TYPES = {PP_PLACEHOLDER.OBJECT, PP_PLACEHOLDER.PICTURE, PP_PLACEHOLDER.CHART, PP_PLACEHOLDER.TABLE}
CHARTS = {
    "column": XL_CHART_TYPE.COLUMN_CLUSTERED, "stacked_column": XL_CHART_TYPE.COLUMN_STACKED,
    "bar": XL_CHART_TYPE.BAR_CLUSTERED, "stacked_bar": XL_CHART_TYPE.BAR_STACKED,
    "line": XL_CHART_TYPE.LINE, "area": XL_CHART_TYPE.AREA, "pie": XL_CHART_TYPE.PIE,
    "doughnut": XL_CHART_TYPE.DOUGHNUT, "scatter": XL_CHART_TYPE.XY_SCATTER,
}


def theme_path(name_or_path) -> Path:
    p = Path(name_or_path)
    return p if p.suffix.lower() in (".pptx", ".potx") else THEMES / f"{str(name_or_path).lower()}.pptx"


_TEMPLATE_TYPE = b"application/vnd.openxmlformats-officedocument.presentationml.template.main+xml"
_DECK_TYPE = b"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"
_FOOTERS: dict[int, str] = {}


def _load(path: Path):
    """A .pptx, or a .potx (a PowerPoint template) read as a deck."""
    if path.suffix.lower() != ".potx":
        return Presentation(str(path))
    buf = io.BytesIO()
    with zipfile.ZipFile(path) as src, zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as dst:
        for item in src.infolist():
            data = src.read(item.filename)
            if item.filename == "[Content_Types].xml":
                data = data.replace(_TEMPLATE_TYPE, _DECK_TYPE)
            dst.writestr(item, data)
    buf.seek(0)
    return Presentation(buf)


def open_theme(name_or_path, footer=None) -> Presentation:
    """Open a theme, or any deck or template (.pptx, .potx), with its slides removed.

    footer: a line for every content slide's footer (presenter, venue, date), when the
    template has a footer placeholder; add(..., footer=...) changes it for one slide.
    """
    path = theme_path(name_or_path)
    if not path.is_file():
        have = ", ".join(sorted(p.stem for p in THEMES.glob("*.pptx")))
        raise FileNotFoundError(f"no theme or template {name_or_path!r}; themes: {have}")
    prs = _load(path)
    lst = prs.slides._sldIdLst
    for sld in list(lst):
        rid = sld.rId
        lst.remove(sld)
        prs.part.drop_rel(rid)
    if footer:
        _FOOTERS[id(prs)] = str(footer)
    return prs


def layouts(prs):
    """[(layout name, [(idx, type, name), ...]), ...] — slide-number placeholders left out."""
    return [(l.name, [(p.placeholder_format.idx, p.placeholder_format.type.name if p.placeholder_format.type
                       else "OBJECT", p.name) for p in l.placeholders
                      if p.placeholder_format.type not in _CHROME])
            for l in prs.slide_layouts]


def _layout(prs, name):
    for l in prs.slide_layouts:
        if l.name == name:
            return l
    raise KeyError(f"no layout {name!r}; have: {', '.join(l.name for l in prs.slide_layouts)}")


def _fill(ph, value):
    items = value if isinstance(value, (list, tuple)) else str(value).split("\n")
    tf = ph.text_frame
    for n, item in enumerate(items):
        text, level = item if isinstance(item, tuple) else (item, 0)
        para = tf.paragraphs[0] if n == 0 else tf.add_paragraph()
        para.text, para.level = str(text), int(level)


def _copy_chrome(slide, layout_ph, text=None):
    el = copy.deepcopy(layout_ph._element)
    el.find(f"{P}nvSpPr/{P}cNvPr").set("id", str(slide.shapes._next_shape_id))
    el.find(f"{P}spPr").clear()  # inherit the layout's position and style
    if text is not None:
        body = el.find(f"{P}txBody")
        for para in body.findall(f"{A}p"):
            body.remove(para)
        para = etree.SubElement(body, f"{A}p")
        run = etree.SubElement(para, f"{A}r")
        etree.SubElement(run, f"{A}rPr", lang="en-US")
        etree.SubElement(run, f"{A}t").text = text
    slide.shapes._spTree.append(el)


def slide_by_id(prs, slide_id):
    """The slide deck_read calls `slide <id>` (the id stays when slides move; positions don't)."""
    for slide in prs.slides:
        if slide.slide_id == int(slide_id):
            return slide
    raise KeyError(f"no slide with id {slide_id}; have: {[s.slide_id for s in prs.slides]}")


def shape_by_id(slide, shape_id):
    """The shape deck_read calls `#<id>` on that slide."""
    for shape in slide.shapes:
        if shape.shape_id == int(shape_id):
            return shape
    raise KeyError(f"slide {slide.slide_id} has no shape #{shape_id}; have: {[s.shape_id for s in slide.shapes]}")


def _footer_of(slide):
    for ph in slide.placeholders:
        if ph.placeholder_format.type == PP_PLACEHOLDER.FOOTER and ph.has_text_frame:
            return ph.text_frame.text or None
    return None


def add(prs, layout_name, fill=None, notes=None, number=True, footer=None, after=None, **kw):
    """Add a slide from a named layout and fill its placeholders by idx.

    after: in an existing deck, the slide (or its id) the new one goes right behind;
    without it the slide goes last. The new slide takes that slide's footer line.

    fill: {idx: text}; or keywords title=... (idx 0) and p1=..., p2=... A value is a
    string (newlines split paragraphs) or a list of bullets, each a string or (text, level).
    Text placeholders left unfilled are removed; figure placeholders stay for
    add_chart / add_picture. The layout's slide number is copied onto the slide, and
    its footer with the deck's footer line (open_theme(footer=...)) or this slide's.
    """
    values = dict(fill or {})
    for k, v in kw.items():
        values[0 if k == "title" else int(k.lstrip("p_"))] = v
    layout = _layout(prs, layout_name)
    if after is not None and not hasattr(after, "slide_id"):
        after = slide_by_id(prs, after)
    slide = prs.slides.add_slide(layout)
    if after is not None:
        # Only the order changes: every other slide keeps its id and its part.
        order = prs.slides._sldIdLst
        entry = order[-1]
        order.remove(entry)
        order.insert([s.slide_id for s in prs.slides].index(after.slide_id) + 1, entry)
    for ph in list(slide.placeholders):
        idx = ph.placeholder_format.idx
        if idx in values:
            _fill(ph, values.pop(idx))
        elif ph.placeholder_format.type not in FIGURE_TYPES:
            ph._element.getparent().remove(ph._element)
    if values:
        raise KeyError(f"{layout_name!r} has no placeholder idx {sorted(values)}; see layouts()")
    line = footer if footer is not None else _FOOTERS.get(id(prs))
    if line is None and after is not None:
        line = _footer_of(after)
    for ph in layout.placeholders:
        kind = ph.placeholder_format.type
        if kind == PP_PLACEHOLDER.SLIDE_NUMBER and number:
            _copy_chrome(slide, ph)
        elif kind == PP_PLACEHOLDER.FOOTER and line:
            _copy_chrome(slide, ph, line)
    if notes:
        slide.notes_slide.notes_text_frame.text = notes
    return slide


def _placeholder(slide, idx):
    for ph in slide.placeholders:
        if ph.placeholder_format.idx == idx:
            return ph
    raise KeyError(f"slide has no placeholder idx {idx} (already filled?)")


def theme_colors(slide) -> dict:
    """Scheme colour name (bg1, tx1, bg2, tx2, accent1..6) -> RGBColor, through the master's colour map."""
    master = slide.slide_layout.slide_master
    theme = etree.fromstring(master.part.part_related_by(RT.THEME).blob)
    scheme = {el.tag[len(A):]: (el[0].get("val") if el[0].tag == f"{A}srgbClr" else el[0].get("lastClr"))
              for el in theme.find(f"{A}themeElements/{A}clrScheme")}
    cmap = master._element.find(f"{P}clrMap").attrib
    out = {k: RGBColor.from_string(scheme[cmap.get(k, k)]) for k in ("bg1", "tx1", "bg2", "tx2")}
    out.update({f"accent{i}": RGBColor.from_string(scheme[f"accent{i}"]) for i in range(1, 7)})
    out["font"] = theme.find(f"{A}themeElements/{A}fontScheme/{A}minorFont/{A}latin").get("typeface")
    return out


def _mix(a: RGBColor, b: RGBColor, t: float) -> RGBColor:
    return RGBColor(*(round(x + (y - x) * t) for x, y in zip(a, b)))


def add_chart(slide, idx, chart_type, categories, series, number_format=None, legend=None, labels=False):
    """Native chart in placeholder idx's box, coloured with the theme's accents.

    chart_type: column, stacked_column, bar, stacked_bar, line, area, pie, doughnut, scatter
    series: {name: [values]} (scatter: {name: [(x, y), ...]}; categories ignored).
    """
    ph = _placeholder(slide, idx)
    box = (ph.left, ph.top, ph.width, ph.height)
    ph._element.getparent().remove(ph._element)
    kind = CHARTS[chart_type] if isinstance(chart_type, str) else chart_type
    scatter = kind == XL_CHART_TYPE.XY_SCATTER
    data = XyChartData() if scatter else CategoryChartData(number_format=number_format or "General")
    flip = chart_type in ("bar", "stacked_bar")  # bars draw bottom-up; keep the first category on top
    if not scatter:
        data.categories = list(categories)[::-1] if flip else list(categories)
    for name, values in (series.items() if isinstance(series, dict) else series):
        values = list(values)[::-1] if flip else values
        if scatter:
            s = data.add_series(name)
            for x, y in values:
                s.add_data_point(x, y)
        else:
            data.add_series(name, list(values))
    chart = slide.shapes.add_chart(kind, *box, data).chart
    c = theme_colors(slide)
    ink, grid = c["tx2"], _mix(c["bg1"], c["tx2"], 0.18)
    chart.font.name, chart.font.size, chart.font.color.rgb = c["font"], Pt(14), ink
    pie = chart_type in ("pie", "doughnut")
    chart.has_title = False  # the slide title states the point
    chart.has_legend = legend if legend is not None else (pie or len(data) > 1)
    if chart.has_legend:
        chart.legend.position, chart.legend.include_in_layout = XL_LEGEND_POSITION.TOP, False
    plot = chart.plots[0]
    if hasattr(plot, "gap_width"):
        plot.gap_width, plot.overlap = 60, (-10 if chart_type in ("column", "bar") else plot.overlap)
    plot.vary_by_categories = pie
    marks = list(plot.series[0].points) if pie else plot.series
    for i, s in enumerate(marks):
        colour = c[f"accent{i % 6 + 1}"]
        if chart_type in ("line", "scatter"):
            s.format.line.color.rgb, s.format.line.width, s.smooth = colour, Pt(2.75), False
            s.marker.style = XL_MARKER_STYLE.CIRCLE if scatter else XL_MARKER_STYLE.NONE
            if scatter:
                s.format.line.fill.background()
                s.marker.size = 9
                s.marker.format.fill.solid()
                s.marker.format.fill.fore_color.rgb = colour
                s.marker.format.line.fill.background()
        else:
            s.format.fill.solid()
            s.format.fill.fore_color.rgb = colour
            if pie:
                s.format.line.color.rgb = c["bg1"]
            else:
                s.format.line.fill.background()
    if labels:
        plot.has_data_labels = True
        plot.data_labels.font.size, plot.data_labels.font.color.rgb = Pt(14), ink
        if chart_type == "pie":
            plot.data_labels.position = XL_LABEL_POSITION.OUTSIDE_END
        if number_format:
            plot.data_labels.number_format, plot.data_labels.number_format_is_linked = number_format, False
    if not pie:
        for axis in (chart.category_axis, chart.value_axis):
            axis.format.line.color.rgb = grid
            axis.tick_labels.font.size, axis.tick_labels.font.color.rgb = Pt(14), ink
        va = chart.value_axis
        va.format.line.fill.background()
        va.has_major_gridlines = va.visible = not labels  # data labels make the value axis redundant
        if not labels:
            va.major_gridlines.format.line.color.rgb, va.major_gridlines.format.line.width = grid, Pt(0.75)
        if number_format:
            va.tick_labels.number_format, va.tick_labels.number_format_is_linked = number_format, False
    return chart


def add_picture(slide, idx, path):
    """Picture fitted inside placeholder idx's box, aspect ratio kept, centred.

    idx may be a box instead, (left, top, width, height) in inches, for a slide with
    no free figure placeholder: the free area deck_read's boxes leave, clear of the text.
    """
    if str(path).lower().endswith((".svg", ".svgz")):
        raise ValueError(
            f"{path}: python-pptx can't place an SVG. Make a PNG of it at 2000 px wide or more and place that "
            "(save the plot as PNG at dpi=300 from its code, or convert the SVG: deck_guide, FIGURES), "
            "and keep the SVG beside the deck.")
    if isinstance(idx, (tuple, list)):
        left, top, width, height = (Inches(v) for v in idx)
    else:
        ph = _placeholder(slide, idx)
        left, top, width, height = ph.left, ph.top, ph.width, ph.height
        ph._element.getparent().remove(ph._element)
    pic = slide.shapes.add_picture(str(path), left, top)
    scale = min(width / pic.width, height / pic.height)
    pic.width, pic.height = int(pic.width * scale), int(pic.height * scale)
    pic.left, pic.top = left + (width - pic.width) // 2, top + (height - pic.height) // 2
    return pic


def add_table(slide, rows, widths=None, header=True, size=None):
    """A table under the title of a Title Only slide, in the theme's colours.

    rows: a list of rows, each a list of cell texts; the first row is the header.
    widths: relative column widths (e.g. [3, 1, 1]); size: font size in points
    (default 18, 16 for tables over 8 rows). Keep tables short: a few rows and columns.
    """
    title = next((ph for ph in slide.placeholders if ph.placeholder_format.idx == 0), None)
    W = slide.part.package.presentation_part.presentation.slide_width
    left = title.left if title is not None else Inches(0.7)
    top = (title.top + title.height + Inches(0.4)) if title is not None else Inches(1.7)
    width = title.width if title is not None else W - 2 * left
    n_rows, n_cols = len(rows), max(len(r) for r in rows)
    size = size or (16 if n_rows > 8 else 18)
    row_h = Pt(size * 2.1)
    shape = slide.shapes.add_table(n_rows, n_cols, left, top, width, Emu(row_h * n_rows))
    table = shape.table
    widths = widths or [1] * n_cols
    total = sum(widths)
    for i, w in enumerate(widths[:n_cols]):
        table.columns[i].width = Emu(int(width * w / total))
    table.first_row = header
    table.horz_banding = False
    for r, row in enumerate(rows):
        table.rows[r].height = Emu(row_h)
        for c in range(n_cols):
            cell = table.cell(r, c)
            cell.text = str(row[c]) if c < len(row) else ""
            cell.margin_left = cell.margin_right = Inches(0.12)
            head = header and r == 0
            cell.fill.solid()
            cell.fill.fore_color.theme_color = MSO_THEME_COLOR.ACCENT_1 if head else (
                MSO_THEME_COLOR.BACKGROUND_2 if r % 2 == 0 else MSO_THEME_COLOR.BACKGROUND_1)
            for para in cell.text_frame.paragraphs:
                for run in para.runs:
                    run.font.size, run.font.bold = Pt(size), head
                    run.font.color.theme_color = MSO_THEME_COLOR.BACKGROUND_1 if head else MSO_THEME_COLOR.TEXT_1
    return table


def main(argv):
    if len(argv) == 2 and argv[0] == "layouts":
        prs = _load(theme_path(argv[1]))
        for name, phs in layouts(prs):
            print(f"{name}\n" + "".join(f"  idx {i:<2} {t.lower():<10} {n}\n" for i, t, n in phs), end="")
        return 0
    print(__doc__.strip().splitlines()[-1].strip(), file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
