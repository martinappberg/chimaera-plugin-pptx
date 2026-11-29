"""Build PowerPoint decks from a theme's layouts (python-pptx).

    from deck import open_theme, add, add_chart, add_picture, add_table, add_steps
    prs = open_theme("academic", footer="A. Researcher  ·  Annual Meeting 2026")
                                    # any curated theme, or a path to any .pptx / .potx template
    s = add(prs, "Title and Content", title="Revenue doubled in Q3",
            p1=["Driven by two new markets", ("Germany: +140%", 1)])
    s = add(prs, "Figure", title="Mobile drove the gain", p2="Figure 1. Conversion by device.")
    add_chart(s, 1, "column", ["Q1", "Q2", "Q3"], {"Mobile": [2.1, 2.9, 4.4]}, y_title="Conversion (%)")
    prs.save("deck.pptx")

An existing deck is changed in place, never rebuilt (ids are deck_read's):

    prs = Presentation("deck.pptx")
    s = slide_by_id(prs, 258)
    shape_by_id(s, 2).text_frame.paragraphs[0].runs[0].text = "A new title"
    add(prs, "Title and Content", after=s, title="What we do next", p1=["One", "Two"])
    prs.save("deck.pptx")

    python deck.py layouts academic|path/to/template.potx   # layout names and placeholder idx

add() says on stderr (and in deck.WARNINGS) when a text will not fit its placeholder.
Every save of a .pptx by a script that imports this module says on stderr that the
build has not been looked at yet (deck.SAY_SAVED = False turns that off).
"""
from __future__ import annotations

import copy
import io
import math
import os
import re
import sys
import zipfile
from pathlib import Path

from lxml import etree
from pptx import Presentation
from pptx.chart.data import CategoryChartData, XyChartData
from pptx.dml.color import RGBColor
from pptx.enum.chart import (XL_CHART_TYPE, XL_LABEL_POSITION, XL_LEGEND_POSITION, XL_MARKER_STYLE,
                             XL_TICK_MARK)
from pptx.enum.dml import MSO_THEME_COLOR
from pptx.presentation import Presentation as _Deck
from pptx.enum.shapes import MSO_SHAPE, PP_PLACEHOLDER
from pptx.enum.text import MSO_ANCHOR, PP_ALIGN
from pptx.opc.constants import RELATIONSHIP_TYPE as RT
from pptx.util import Emu, Inches, Pt

THEMES = Path(__file__).resolve().parent.parent / "themes"
A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
C = "{http://schemas.openxmlformats.org/drawingml/2006/chart}"
_CHROME = {PP_PLACEHOLDER.SLIDE_NUMBER, PP_PLACEHOLDER.FOOTER, PP_PLACEHOLDER.DATE}
FIGURE_TYPES = {PP_PLACEHOLDER.OBJECT, PP_PLACEHOLDER.PICTURE, PP_PLACEHOLDER.CHART, PP_PLACEHOLDER.TABLE}
CHARTS = {
    "column": XL_CHART_TYPE.COLUMN_CLUSTERED, "stacked_column": XL_CHART_TYPE.COLUMN_STACKED,
    "bar": XL_CHART_TYPE.BAR_CLUSTERED, "stacked_bar": XL_CHART_TYPE.BAR_STACKED,
    "line": XL_CHART_TYPE.LINE, "area": XL_CHART_TYPE.AREA, "pie": XL_CHART_TYPE.PIE,
    "doughnut": XL_CHART_TYPE.DOUGHNUT, "scatter": XL_CHART_TYPE.XY_SCATTER,
    "scatter_lines": XL_CHART_TYPE.XY_SCATTER_LINES,
}
# How charts, tables and step rows are drawn; a curated theme changes some of
# these (its "chart", "table" and "steps" in themekit.THEMES).
CHART = {"tick": 16, "label": 16, "legend": 16, "axis_title": 16, "grid": True, "grid_mix": 0.14, "grid_pt": 0.75,
         "axis_mix": 0.5, "axis_pt": 1.0, "value_axis_line": False, "ticks": False, "line_pt": 3.0, "marker": 10,
         "gap": 60, "overlap": -8, "legend_pos": None}
TABLE = {"style": "fill", "size": 20, "row": 2.05, "rule_pt": 1.25, "band": True, "head_fill": "accent1",
         "head_text": "bg1"}
STEPS = {"marker": "oval", "line_pt": 2.0, "label": 22, "text": 20}
_SCHEME = {"bg1": MSO_THEME_COLOR.BACKGROUND_1, "tx1": MSO_THEME_COLOR.TEXT_1, "bg2": MSO_THEME_COLOR.BACKGROUND_2,
           "tx2": MSO_THEME_COLOR.TEXT_2, **{f"accent{i}": getattr(MSO_THEME_COLOR, f"ACCENT_{i}") for i in range(1, 7)}}
WARNINGS: list[str] = []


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


def _items(value):
    items = value if isinstance(value, (list, tuple)) else str(value).split("\n")
    return [(str(i[0]), int(i[1])) if isinstance(i, tuple) else (str(i), 0) for i in items]


def _fill(ph, value):
    tf = ph.text_frame
    for n, (text, level) in enumerate(_items(value)):
        para = tf.paragraphs[0] if n == 0 else tf.add_paragraph()
        para.text, para.level = text, level


# ---- will the text fit? ----------------------------------------------------
# Advance widths of Arial and Times New Roman (regular, bold), characters 33 to
# 126, in steps of 12/1000 em: enough to wrap a line where PowerPoint does.
_ADVANCE = {
    ("sans", False): "8>OOkX0<<AQ8<88OOOOOOOOOO88QQQOuXX]]XSa]8JXOf]aXa]XS]XoXXS888HO<OOJOO8OO33J3fOOOO<J8OJ]JJJ<6<Q",
    ("sans", True): "<HOOk]4<<AQ8<88OOOOOOOOOO<<QQQSr]]]]XSa]8O]Sf]aXa]XS]XoXXS<8<QO<OSOSO<SS88O8kSSSSAO<SOaOOJA8AQ",
    ("serif", False): "<CJJfa0<<JP5<58JJJJJJJJJJ88PPPFm]XX]SO]]<A]Sk]]O]XOS]]o]]S<8<HJ<FJFJF<JJ88J8aJJJJ<A8JJ]JJFI1IN",
    ("serif", True): "<OJJtf8<<JP5<58JJJJJJJJJJ<<PPPJn]X]]XSaaAJaXo]aSa]OX]]t]]X<8<QJ<JOFOF<JO8<O8fOJOOFA<OJ]JJFA3AL",
}


def _advance(ch: str, face: str, bold: bool) -> float:
    """One character's width in em."""
    code = ord(ch)
    if ch == " " or code == 0xA0:
        return 0.278 if face == "sans" else 0.25
    if 33 <= code <= 126:
        return ((ord(_ADVANCE[(face, bold)][code - 33]) - 33) * 12 + 6) / 1000
    return 0.5 if code < 0x2E80 else 1.0


def _lines(text: str, width_pt: float, size: float, face: str, bold: bool, spc: float = 0.0) -> int:
    """How many lines a paragraph takes in a column, wrapping at spaces."""
    if width_pt <= 0:
        return 1
    lines, used = 1, 0.0
    space = _advance(" ", face, bold) * size + spc
    for word in text.split(" "):
        w = sum(_advance(ch, face, bold) * size + spc for ch in word)
        if used and used + space + w > width_pt:
            lines, used = lines + 1, w
        else:
            used += (space if used else 0) + w
        if w > width_pt:  # a word longer than the line breaks inside
            lines += int(w // width_pt)
            used = w % width_pt
    return lines


def _wrap(text: str, width_pt: float, size: float, face: str, bold: bool) -> list[str]:
    """The text as the lines it takes in a column, broken at spaces and after hyphens and dashes."""
    pieces = [p for word in text.split(" ") for p in re.findall(r"[^-\u2013\u2014]+[-\u2013\u2014]?|[-\u2013\u2014]", word + " ")]
    lines, cur = [], ""
    for piece in pieces:
        if cur and sum(_advance(ch, face, bold) for ch in (cur + piece).rstrip()) * size > width_pt:
            lines.append(cur.rstrip())
            cur = piece
        else:
            cur += piece
    return lines + [cur.rstrip()] if cur.strip() else lines or [""]


def _text_style(layout_ph, theme):
    """(size, bold, caps, spacing, line spacing, left indent, face) per level from a layout placeholder's
    own list style; None when the layout leaves the size to its master (someone's own template)."""
    lst = layout_ph._element.find(f"{P}txBody/{A}lstStyle")
    if lst is None:
        return None
    out = {}
    for lvl in range(1, 6):
        ppr = lst.find(f"{A}lvl{lvl}pPr")
        rpr = ppr.find(f"{A}defRPr") if ppr is not None else None
        if rpr is None or not rpr.get("sz"):
            break
        latin = rpr.find(f"{A}latin")
        name = (latin.get("typeface") if latin is not None else "") or "+mn-lt"
        name = (theme.get("major" if name.startswith("+mj") else "font") or "") if name.startswith("+") else name
        ln = ppr.find(f"{A}lnSpc/{A}spcPct")
        before = ppr.find(f"{A}spcBef/{A}spcPts")
        out[lvl - 1] = {
            "sz": int(rpr.get("sz")) / 100, "b": rpr.get("b") == "1", "cap": rpr.get("cap") == "all",
            "spc": int(rpr.get("spc") or 0) / 100, "ln": int(ln.get("val")) / 100000 if ln is not None else 1.0,
            "before": int(before.get("val")) / 100 if before is not None else 0.0,
            "marL": int(ppr.get("marL") or 0) / 12700,
            "face": "serif" if any(k in name.lower() for k in ("times", "serif", "georgia", "garamond")) else "sans",
        }
    return out or None


def _fit(layout_ph, value, theme):
    """How a text sits in its placeholder: the lines it needs, the lines the box holds, the type size and
    how far past the box it runs (EMU, 0 when it fits); None when the layout does not say its size."""
    style = _text_style(layout_ph, theme)
    if style is None or not layout_ph.height:
        return None
    body = layout_ph._element.find(f"{P}txBody/{A}bodyPr")
    ins = [int(body.get(k, d)) / 12700 for k, d in (("lIns", 91440), ("rIns", 91440), ("tIns", 45720),
                                                    ("bIns", 45720))]
    width = layout_ph.width / 12700 - ins[0] - ins[1]
    room = layout_ph.height / 12700 - ins[2] - ins[3]
    need_pt, need_lines = 0.0, 0
    for n, (text, level) in enumerate(_items(value)):
        s = style.get(min(level, max(style)), style[0])
        text = text.upper() if s["cap"] else text
        lines = sum(_lines(part, width - s["marL"], s["sz"], s["face"], s["b"], s["spc"])
                    for part in text.split("\n"))
        need_lines += lines
        need_pt += lines * s["sz"] * 1.17 * s["ln"] + (s["before"] if n else 0)
    first = style[0]
    line = first["sz"] * 1.17 * first["ln"]
    # One line too many is a miss; a few points over is the last line's descenders.
    over = need_pt - room if need_pt > room + line * 0.25 else 0
    return {"need": need_lines, "room": max(1, int((room + line * 0.25) // line)), "size": first["sz"],
            "over": int(over * 12700), "anchor": body.get("anchor", "t")}


def _settle(slide, ph, fit, grown, anchors):
    """Where a text that is too long goes: never over what is above it.

    A box anchored at its bottom or middle grows upward. When the space above is free (a cover title, a
    label over a section title) that is left alone; otherwise the box is anchored at its top, so the text
    runs downward where check_deck measures it, and what sits below moves down to make room.
    """
    others = [o for o in slide.placeholders if o is not ph and o.placeholder_format.type not in _CHROME
              and o.left < ph.left + ph.width and o.left + o.width > ph.left]
    over = fit["over"]
    if fit["anchor"] == "b":
        # What is above reaches as far as its text does: a box above that is itself too full ends lower.
        ceiling = max([o.top + o.height + grown.get(o.shape_id, 0) for o in others
                       if o.top + o.height <= ph.top + Inches(0.05)], default=0)
        if ph.top - over >= ceiling + Inches(0.3):
            return
    grown[ph.shape_id] = over
    if fit["anchor"] in ("b", "ctr"):
        ph.text_frame.vertical_anchor = MSO_ANCHOR.TOP
    foot = slide.part.package.presentation_part.presentation.slide_height
    for o in sorted(others, key=lambda o: o.top):
        if o.top >= ph.top + ph.height - Inches(0.05):
            left, top, width, height = o.left, o.top, o.width, o.height
            o.left, o.top, o.width = left, top + over, width
            o.height = max(height - over, min(height, Inches(0.4)), 0)
            # What was pushed starts at its new top: a box anchored at its bottom would leave its text
            # where it was, under the text that now runs down to it.
            if anchors.get(o.placeholder_format.idx, "t") != "t" and o.has_text_frame:
                o.text_frame.vertical_anchor = MSO_ANCHOR.TOP
            if o.top + o.height > foot:  # pushed past the slide: keep its box on it, its text shows the rest
                o.top = max(top, foot - o.height)


def _warn(message: str):
    WARNINGS.append(message)
    print(f"deck.py: {message}", file=sys.stderr)


SAY_SAVED = True


def saved_line(file, slides: int) -> str | None:
    """What a save says: None for anything but a .pptx file on disk.

    The deck is named by its whole path: a script may run in any folder, and a
    name relative to that folder could be another deck's name in the workspace.
    """
    try:
        path = os.fspath(file)
    except TypeError:
        return None
    if not isinstance(path, str) or not path.lower().endswith(".pptx"):
        return None
    shown = os.path.abspath(path).replace(os.sep, "/")
    return (f"deck.py: saved {shown}, {slides} slide{'' if slides == 1 else 's'}. Not rendered since this build: "
            "render it and look before you answer (the PowerPoint plugin's render_slides tool, with the deck's "
            "path in the workspace; without the plugin, LibreOffice).")


def _say_saved():
    """A deck built or changed by a script passes through no tool that could say
    it is unseen, so the save says it: once per save, for every script that
    imports this module (a build with open_theme, a change in place). Saying it
    never fails a save that worked."""
    if not getattr(_Deck.save, "_says_saved", False):
        plain = _Deck.save

        def save(self, file):
            plain(self, file)
            try:
                # Every copy of this module in the process may switch the line off.
                if sys.stderr is None or not all(g.get("SAY_SAVED", True) for g in save._copies):
                    return
                ids = self._element.sldIdLst
                line = saved_line(file, len(ids) if ids is not None else 0)
                if line:
                    print(line, file=sys.stderr)
            except Exception:  # a gone working folder, a closed stderr: the deck is saved all the same
                pass

        save._says_saved = True
        save._copies = []
        _Deck.save = save
    if globals() not in _Deck.save._copies:
        _Deck.save._copies.append(globals())


_say_saved()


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
    add_chart / add_picture / add_table / add_steps. The layout's slide number is copied
    onto the slide, and its footer with the deck's footer line (open_theme(footer=...))
    or this slide's. A text too long for its placeholder is reported (stderr and
    deck.WARNINGS) and set to run downward, moving what is below it, so it is seen and
    check_deck measures it: shorten it or pick the placeholder or layout made for it.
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
    number_in_deck = [s.slide_id for s in prs.slides].index(slide.slide_id) + 1
    by_idx = {ph.placeholder_format.idx: ph for ph in layout.placeholders}
    theme, long = None, []
    for ph in list(slide.placeholders):
        idx = ph.placeholder_format.idx
        if idx in values:
            value = values.pop(idx)
            if ph.placeholder_format.type in FIGURE_TYPES - {PP_PLACEHOLDER.OBJECT}:
                _warn(f"slide {number_in_deck} ({layout_name}): idx {idx} \"{ph.name}\" is for a picture, chart or "
                      "table (add_picture, add_chart, add_table), and got text.")
            _fill(ph, value)
            if theme is None:
                try:
                    theme = theme_colors(slide)
                except Exception:  # a template whose theme this cannot read: no fit check, the deck still builds
                    theme = {}
            fit = _fit(by_idx[idx], value, theme) if idx in by_idx and theme else None
            if fit and fit["over"]:
                long.append((ph, fit))
                _warn(f"slide {number_in_deck} ({layout_name}): idx {idx} \"{by_idx[idx].name}\" holds about "
                      f"{fit['room']} line{'' if fit['room'] == 1 else 's'} of {fit['size']:g} pt and this text "
                      f"needs {fit['need']}. Shorten it, or use the placeholder or layout made for longer text; "
                      f"never shrink the type.")
        elif ph.placeholder_format.type not in FIGURE_TYPES:
            ph._element.getparent().remove(ph._element)
    if values:
        raise KeyError(f"{layout_name!r} has no placeholder idx {sorted(values)}; see layouts()")
    grown: dict[int, int] = {}
    anchors = {i: (p._element.find(f"{P}txBody/{A}bodyPr").get("anchor", "t")
                   if p._element.find(f"{P}txBody/{A}bodyPr") is not None else "t") for i, p in by_idx.items()}
    for ph, fit in sorted(long, key=lambda item: item[0].top):
        _settle(slide, ph, fit, grown, anchors)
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


def _take(slide, idx):
    """A placeholder's box, with the placeholder removed: what replaces it sits there."""
    ph = _placeholder(slide, idx)
    box = (ph.left, ph.top, ph.width, ph.height)
    ph._element.getparent().remove(ph._element)
    return box


def _pull_up(slide, box, bottom):
    """A note under a table or a row of steps follows what was drawn: the layout puts it at the foot
    of the box, and a short table would leave it stranded there."""
    left, top, width, height = box
    for ph in slide.placeholders:
        if ph.placeholder_format.type in _CHROME or ph.placeholder_format.idx == 0:
            continue
        if ph.top >= top + height - Inches(0.05) and ph.left < left + width and ph.left + ph.width > left:
            lower = bottom + Inches(0.22)
            if lower < ph.top:
                ph.left, ph.top, ph.width, ph.height = ph.left, lower, ph.width, ph.height


def theme_colors(slide) -> dict:
    """Scheme colour name (bg1, tx1, bg2, tx2, accent1..6) -> RGBColor, through the master's colour map;
    plus "font" and "major" (the body and heading fonts) and "family" (the curated theme it is or came from)."""
    master = slide.slide_layout.slide_master
    theme = etree.fromstring(master.part.part_related_by(RT.THEME).blob)
    scheme = {el.tag[len(A):]: (el[0].get("val") if el[0].tag == f"{A}srgbClr" else el[0].get("lastClr"))
              for el in theme.find(f"{A}themeElements/{A}clrScheme")}
    cmap = master._element.find(f"{P}clrMap").attrib
    out = {k: RGBColor.from_string(scheme[cmap.get(k, k)]) for k in ("bg1", "tx1", "bg2", "tx2")}
    out.update({f"accent{i}": RGBColor.from_string(scheme[f"accent{i}"]) for i in range(1, 7)})
    out["font"] = theme.find(f"{A}themeElements/{A}fontScheme/{A}minorFont/{A}latin").get("typeface")
    out["major"] = theme.find(f"{A}themeElements/{A}fontScheme/{A}majorFont/{A}latin").get("typeface")
    fmt = theme.find(f"{A}themeElements/{A}fmtScheme")
    out["family"] = fmt.get("name") if fmt is not None else ""
    return out


def _style(colors: dict, kind: str) -> dict:
    """How a curated theme (or a theme made from one) wants its charts, tables or steps drawn."""
    base = dict({"chart": CHART, "table": TABLE, "steps": STEPS}[kind])
    try:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import themekit
        for spec in themekit.THEMES.values():
            if spec["label"] == colors.get("family"):
                base.update(spec.get(kind, {}))
    except Exception:  # someone's own template, or deck.py used without themekit beside it
        pass
    return base


def _nice_range(values):
    """(low, high, step) for an axis around these values: round numbers, half a step of air at each end.
    None when the values sit at or around zero (the chart's own range is right then)."""
    lo, hi = min(values), max(values)
    if lo <= 0 or hi <= lo:
        return None
    raw = (hi - lo) / 6  # five to seven steps across the data
    mag = 10 ** math.floor(math.log10(raw))
    step = next(m for m in (1, 2, 5, 10) if m * mag >= raw * 0.999) * mag
    low = round(math.floor((lo - step / 2) / step) * step, 10)
    return (low, round(math.ceil((hi + step / 2) / step) * step, 10), step) if low > 0 else None


def _mix(a: RGBColor, b: RGBColor, t: float) -> RGBColor:
    return RGBColor(*(round(x + (y - x) * t) for x, y in zip(a, b)))


def add_chart(slide, idx, chart_type, categories, series, number_format=None, legend=None, labels=False,
              x_title=None, y_title=None, log_y=False):
    """Native chart in placeholder idx's box, in the theme's colours and type.

    chart_type: column, stacked_column, bar, stacked_bar, line, area, pie, doughnut, scatter,
    scatter_lines (x is a number, such as days or a dose, and the points of a series are joined)
    series: {name: [values]} (scatter, scatter_lines: {name: [(x, y), ...]}; categories ignored).
    x_title, y_title: what each axis measures, with its unit ("Night temperature (°C)").
    log_y=True: a logarithmic value axis (titres, counts over orders of magnitude).
    labels=True writes the values on the marks and drops the value axis (not for scatter); legend=False
    hides the legend.
    Returns the python-pptx chart, for an axis range (chart.value_axis.minimum_scale = 0).
    """
    box = _take(slide, idx)
    kind = CHARTS[chart_type] if isinstance(chart_type, str) else chart_type
    scatter = kind in (XL_CHART_TYPE.XY_SCATTER, XL_CHART_TYPE.XY_SCATTER_LINES)
    joined = kind == XL_CHART_TYPE.XY_SCATTER_LINES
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
    if labels and scatter:
        _warn("add_chart: labels=True is not available for a scatter chart; drawn without them")
        labels = False
    c = theme_colors(slide)
    st = _style(c, "chart")
    ink = c["tx2"]
    grid = _mix(c["bg1"], c["tx2"], st["grid_mix"])
    axis_ink = _mix(c["bg1"], c["tx2"], st["axis_mix"])
    chart.font.name, chart.font.size, chart.font.color.rgb = c["font"], Pt(st["tick"]), ink
    pie = chart_type in ("pie", "doughnut")
    lines = chart_type == "line" or scatter
    chart.has_title = False  # the slide title states the point
    chart.has_legend = legend if legend is not None else (pie or len(data) > 1)
    if chart.has_legend:
        where = st["legend_pos"] or ("r" if pie else "t")
        chart.legend.position = {"t": XL_LEGEND_POSITION.TOP, "r": XL_LEGEND_POSITION.RIGHT,
                                 "b": XL_LEGEND_POSITION.BOTTOM}[where]
        chart.legend.include_in_layout = False
        chart.legend.font.size, chart.legend.font.color.rgb = Pt(st["legend"]), ink
    plot = chart.plots[0]
    if hasattr(plot, "gap_width"):
        plot.gap_width = st["gap"]
        if chart_type in ("column", "bar"):
            plot.overlap = st["overlap"]
    plot.vary_by_categories = pie
    if chart_type == "doughnut":
        hole = plot._element.find(f"{C}holeSize")
        if hole is None:
            hole = etree.SubElement(plot._element, f"{C}holeSize")
        hole.set("val", "58")
    marks = list(plot.series[0].points) if pie else plot.series
    for i, s in enumerate(marks):
        colour = c[f"accent{i % 6 + 1}"]
        if lines:
            s.format.line.color.rgb, s.format.line.width, s.smooth = colour, Pt(st["line_pt"]), False
            s.marker.style = XL_MARKER_STYLE.CIRCLE if scatter else XL_MARKER_STYLE.NONE
            if scatter:
                if not joined:
                    s.format.line.fill.background()
                s.marker.size = st["marker"] if not joined else max(5, st["marker"] - 3)
                s.marker.format.fill.solid()
                s.marker.format.fill.fore_color.rgb = colour
                s.marker.format.line.fill.background()
        else:
            s.format.fill.solid()
            s.format.fill.fore_color.rgb = colour
            if pie:
                s.format.line.color.rgb, s.format.line.width = c["bg1"], Pt(2)
            else:
                s.format.line.fill.background()
    if labels:
        plot.has_data_labels = True
        dl = plot.data_labels
        dl.font.size, dl.font.color.rgb = Pt(st["label"]), ink
        if chart_type == "pie":
            dl.position = XL_LABEL_POSITION.OUTSIDE_END
        elif chart_type == "doughnut":
            dl.font.color.rgb, dl.font.bold = c["bg1"], True  # on the ring, in the page colour
        elif chart_type in ("column", "bar"):
            dl.position = XL_LABEL_POSITION.OUTSIDE_END
        if number_format:
            dl.number_format, dl.number_format_is_linked = number_format, False
    if not pie:
        for axis in (chart.category_axis, chart.value_axis):
            axis.format.line.color.rgb, axis.format.line.width = axis_ink, Pt(st["axis_pt"])
            axis.tick_labels.font.size, axis.tick_labels.font.color.rgb = Pt(st["tick"]), ink
            axis.major_tick_mark = XL_TICK_MARK.OUTSIDE if st["ticks"] else XL_TICK_MARK.NONE
            axis.minor_tick_mark = XL_TICK_MARK.NONE
        va = chart.value_axis
        if not st["value_axis_line"]:
            va.format.line.fill.background()
        va.visible = not labels  # data labels make the value axis redundant
        va.has_major_gridlines = st["grid"] and not labels
        if va.has_major_gridlines:
            va.major_gridlines.format.line.color.rgb = grid
            va.major_gridlines.format.line.width = Pt(st["grid_pt"])
        if scatter:
            chart.category_axis.has_major_gridlines = False
            # PowerPoint starts a scatter axis at zero and LibreOffice near the data: say the range, so
            # both draw the same chart and the points use the plot.
            points = [p for _, vals in (series.items() if isinstance(series, dict) else series) for p in vals]
            for axis, vals in ((chart.category_axis, [p[0] for p in points]), (va, [p[1] for p in points])):
                span = _nice_range(vals) if vals and not (log_y and axis is va) else None
                if span:
                    axis.minimum_scale, axis.maximum_scale, axis.major_unit = span
        if number_format:
            va.tick_labels.number_format, va.tick_labels.number_format_is_linked = number_format, False
        if log_y:
            # Whole decades around the data: PowerPoint would start the axis at 1, LibreOffice at the
            # decade under the smallest value.
            ys = [v[1] if scatter else v for _, vals in (series.items() if isinstance(series, dict) else series)
                  for v in vals]
            ys = [float(y) for y in ys if y is not None]
            if any(y <= 0 for y in ys):
                _warn(f"add_chart: log_y cannot draw {sum(y <= 0 for y in ys)} value(s) at or under zero")
            ys = [y for y in ys if y > 0]
            if ys:
                low = math.floor(math.log10(min(ys)) + 1e-9)
                va.minimum_scale = 10.0 ** low
                va.maximum_scale = 10.0 ** max(low + 1, math.ceil(math.log10(max(ys)) - 1e-9))
            # python-pptx has no call for a log axis; logBase is the first child of c:scaling
            va._element.find(f"{C}scaling").insert(0, etree.Element(f"{C}logBase", val="10"))
        for axis, text in ((chart.category_axis, x_title), (va, y_title)):
            if text:
                axis.has_title = True
                tf = axis.axis_title.text_frame
                tf.text = str(text)
                run = tf.paragraphs[0].runs[0]
                run.font.size, run.font.bold, run.font.color.rgb = Pt(st["axis_title"]), False, ink
    return chart


def add_picture(slide, idx, path, fit="contain"):
    """A picture in placeholder idx's box, aspect ratio kept.

    fit="contain": the whole picture, centred in the box (a plot, a diagram, a micrograph).
    fit="cover": the box filled edge to edge, the picture cropped evenly at its edges (a photograph; the
    Picture layout, which cuts about a tenth off the top and bottom of a 16:9 picture). Use "contain"
    when the edges matter: a scale bar in a corner, labels, a plot.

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
        left, top, width, height = _take(slide, idx)
    pic = slide.shapes.add_picture(str(path), left, top)
    w, h = pic.width, pic.height
    if fit not in ("contain", "cover"):
        raise ValueError(f"fit is 'contain' or 'cover', not {fit!r}")
    if fit == "cover":
        scale = max(width / w, height / h)
        cut_w, cut_h = 1 - width / (w * scale), 1 - height / (h * scale)
        if max(cut_w, cut_h) > 0.3:
            _warn(f"add_picture: fit='cover' cuts {max(cut_w, cut_h):.0%} off this picture to fill the box; "
                  "use fit='contain' when its edges matter")
        pic.crop_left = pic.crop_right = cut_w / 2
        pic.crop_top = pic.crop_bottom = cut_h / 2
        pic.left, pic.top, pic.width, pic.height = left, top, width, height
    else:
        scale = min(width / w, height / h)
        pic.width, pic.height = int(w * scale), int(h * scale)
        pic.left, pic.top = left + (width - pic.width) // 2, top + (height - pic.height) // 2
    return pic


def _numeric(text: str) -> bool:
    t = text.strip().replace(",", "").replace("−", "-").replace("%", "").replace("€", "").replace("$", "")
    t = t.replace("£", "").lstrip("+-").replace(".", "", 1)
    return t.isdigit()


def _border(cell, side: str, colour: str, points: float):
    """A cell edge (side: T or B) in a scheme colour; python-pptx has no API for cell borders."""
    tc_pr = cell._tc.get_or_add_tcPr()
    for old in tc_pr.findall(f"{A}ln{side}"):
        tc_pr.remove(old)
    ln = etree.Element(f"{A}ln{side}", w=str(int(points * 12700)), cap="flat", cmpd="sng", algn="ctr")
    etree.SubElement(etree.SubElement(ln, f"{A}solidFill"), f"{A}schemeClr", val=colour)
    etree.SubElement(ln, f"{A}prstDash", val="solid")
    # Schema order inside tcPr: lnL, lnR, lnT, lnB, then the fill.
    at = sum(1 for kid in tc_pr if kid.tag in (f"{A}lnL", f"{A}lnR", f"{A}lnT") or
             (side == "B" and kid.tag == f"{A}lnB"))
    tc_pr.insert(at, ln)


def add_table(slide, rows, widths=None, header=True, size=None, idx=None):
    """A table in the theme's colours: in placeholder idx's box (the Table layout: idx=1). With idx None it
    takes the slide's table placeholder when the layout has one, else sits under the title (Title Only).

    rows: a list of rows, each a list of cell texts; the first row is the header.
    widths: relative column widths (e.g. [3, 1, 1]); size: font size in points (the theme's,
    20 by default; two points less over 6 rows). Columns of numbers are set flush right.
    Keep tables short: a few rows and columns.
    """
    c = theme_colors(slide)
    st = _style(c, "table")
    n_rows, n_cols = len(rows), max(len(r) for r in rows)
    size = size or (st["size"] - 2 if n_rows > 6 else st["size"])
    row_h = Pt(size * st["row"])
    if idx is None:
        idx = next((ph.placeholder_format.idx for ph in slide.placeholders
                    if ph.placeholder_format.type == PP_PLACEHOLDER.TABLE), None)
    if idx is not None:
        left, top, width, room = _take(slide, idx)
        _pull_up(slide, (left, top, width, room), top + row_h * n_rows)
        if row_h * n_rows > room:
            _warn(f"add_table: {n_rows} rows of {size:g} pt need more height than the layout's table box; "
                  "cut rows or split the table over two slides")
    else:
        title = next((ph for ph in slide.placeholders if ph.placeholder_format.idx == 0), None)
        W = slide.part.package.presentation_part.presentation.slide_width
        left = title.left if title is not None else Inches(0.7)
        top = (title.top + title.height + Inches(0.45)) if title is not None else Inches(1.7)
        width = title.width if title is not None else W - 2 * left
    shape = slide.shapes.add_table(n_rows, n_cols, left, top, width, Emu(row_h * n_rows))
    table = shape.table
    # "No Style, No Grid": every fill and rule below is the theme's, not a built-in table style's.
    shape._element.graphic.graphicData.tbl.tblPr.find(f"{A}tableStyleId").text = \
        "{2D5ABB26-0587-4C30-8999-92F81FD0307C}"
    widths = widths or [1] * n_cols
    total = sum(widths)
    for i, w in enumerate(widths[:n_cols]):
        table.columns[i].width = Emu(int(width * w / total))
    table.first_row = header
    table.horz_banding = False
    ruled = st["style"] == "rule"
    flush_right = [all(_numeric(str(r[col])) for r in rows[1 if header else 0:] if col < len(r) and str(r[col]))
                   and n_rows > 1 for col in range(n_cols)]
    for r, row in enumerate(rows):
        table.rows[r].height = Emu(row_h)
        head = header and r == 0
        for col in range(n_cols):
            cell = table.cell(r, col)
            cell.text = str(row[col]) if col < len(row) else ""
            cell.margin_left = cell.margin_right = Inches(0.14)
            cell.vertical_anchor = MSO_ANCHOR.MIDDLE
            if ruled:
                cell.fill.background()
            else:
                cell.fill.solid()
                cell.fill.fore_color.theme_color = _SCHEME[st["head_fill"]] if head else (
                    MSO_THEME_COLOR.BACKGROUND_2 if st["band"] and r % 2 == 0 else MSO_THEME_COLOR.BACKGROUND_1)
            for para in cell.text_frame.paragraphs:
                if flush_right[col]:
                    para.alignment = PP_ALIGN.RIGHT
                for run in para.runs:
                    run.font.size, run.font.bold = Pt(size), head
                    run.font.color.theme_color = (_SCHEME[st["head_text"]] if head and not ruled
                                                  else MSO_THEME_COLOR.TEXT_1)
            if ruled:  # a book table: a heavy rule above and below, a lighter one under the header
                if r == 0:
                    _border(cell, "T", "tx1", st["rule_pt"] * 1.5)
                if head:
                    _border(cell, "B", "tx1", st["rule_pt"])
                elif r == n_rows - 1:
                    _border(cell, "B", "tx1", st["rule_pt"] * 1.5)
                else:
                    _border(cell, "B", "tx2", 0.5)
    return table


def add_steps(slide, idx, steps):
    """Steps in a row, in order, in placeholder idx's box (the Timeline layout: idx=1).

    steps: [(label, text), ...], three to five: label is a few words (a date, a phase, "Step 1"),
    text one short line under it. Drawn with the theme's colours and fonts: a line, a mark at
    each step, the label and its text beneath.
    """
    steps = [(str(a), str(b)) for a, b in steps]
    if not steps:
        raise ValueError("add_steps needs steps: [(label, text), ...]")
    if not 2 <= len(steps) <= 6:
        _warn(f"add_steps: {len(steps)} steps; three to five read well in a row")
    left, top, width, height = _take(slide, idx)
    c = theme_colors(slide)
    st = _style(c, "steps")
    n = len(steps)
    col = width // n
    gap = Inches(0.3)
    mark = Inches(0.34)
    # Five or six steps are narrow columns: their type goes down a step, never under 16 pt.
    small = max(16, st["text"] - (0 if n <= 4 else 2))
    big = max(18, st["label"] - (0 if n <= 4 else 2))
    # A label too long for its column is broken here, a little early, so every renderer breaks it at
    # the same place and the texts under the labels can be lined up.
    labels = [_wrap(label, (col - gap) / 12700 * 0.94, big, "sans", True) for label, _ in steps]
    label_rows = max(len(lines) for lines in labels)
    rows = label_rows + max(_lines(text, (col - gap) / 12700, small, "sans", False) for _, text in steps)
    used = mark + Inches(0.28) + Pt((rows + 0.4) * big * 1.3)
    if used > height:
        _warn(f"add_steps: the steps' text needs about {used / 914400:.1f} in and the layout's box is "
              f"{height / 914400:.1f} in high. Shorten each step to a few words and one short line.")
    _pull_up(slide, (left, top, width, height), top + max(0, height - used) // 3 + used)
    top += max(0, height - used) // 3  # a short row sits a third of the way down its box, not at its top
    height = used
    line_y = top + mark // 2
    rule = slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, left, line_y - Pt(st["line_pt"]) // 2,
                                  width, Pt(st["line_pt"]))
    rule.fill.solid()
    rule.fill.fore_color.rgb = _mix(c["bg1"], c["tx2"], 0.35 if st["marker"] == "oval" else 1.0)
    rule.line.fill.background()
    rule.name = "Steps line"
    for i, (label, text) in enumerate(steps):
        x = left + col * i
        dot = slide.shapes.add_shape(MSO_SHAPE.OVAL if st["marker"] == "oval" else MSO_SHAPE.RECTANGLE,
                                     x, top, mark, mark)
        dot.fill.solid()
        dot.fill.fore_color.theme_color = MSO_THEME_COLOR.ACCENT_1
        dot.line.fill.background()
        dot.name = f"Step {i + 1} mark"
        box = slide.shapes.add_textbox(x, top + mark + Inches(0.28), col - gap, height - mark - Inches(0.28))
        box.name = f"Step {i + 1}"
        tf = box.text_frame
        tf.word_wrap = True
        tf.margin_left = tf.margin_right = tf.margin_top = tf.margin_bottom = 0
        # One paragraph a step (label, line break, text): a step is one item, not two bullets.
        para = tf.paragraphs[0]
        for k, line in enumerate(labels[i]):
            if k:
                para.add_line_break()
            head = para.add_run()
            head.text = line
            head.font.size, head.font.bold = Pt(big), True
            head.font.color.theme_color = MSO_THEME_COLOR.TEXT_1
        # A label that takes fewer lines than the longest gets the difference, so the texts line up.
        for _ in range(1 + label_rows - len(labels[i])):
            para.add_line_break()
        # A line break has a size of its own (18 pt unless told): every break here is a label line.
        for br in para._p.findall(f"{A}br"):
            if br.find(f"{A}rPr") is None:
                etree.SubElement(br, f"{A}rPr", lang="en-US", sz=str(int(big * 100)), b="1")
        body = para.add_run()
        body.text = text
        body.font.size = Pt(small)
        body.font.color.theme_color = MSO_THEME_COLOR.TEXT_2
        para.line_spacing = 1.12
    return slide


def main(argv):
    if len(argv) == 2 and argv[0] == "layouts":
        prs = _load(theme_path(argv[1]))
        for name, phs in layouts(prs):
            print(f"{name}\n" + "".join(f"  idx {i:<2} {t.lower():<10} {n}\n" for i, t, n in phs), end="")
        return 0
    print("python deck.py layouts academic|path/to/template.potx   # layout names and placeholder idx",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
