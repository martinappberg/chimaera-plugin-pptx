"""Slide themes: the shared layouts, the curated themes, and a theme maker.

    python themekit.py list                                  # the curated themes
    python themekit.py make --name "Acme" --base business \\
        --accent "#0050A0" --heading-font "Arial" --body-font "Arial" \\
        --logo logo.png --out acme.pptx [--sample acme-sample.pptx]
    python themekit.py make --name "Forest" --base classic --background "#F7F5EF" \\
        --accent "#1E5631" --title-size 36 --cover color --out forest.pptx --sample forest-sample.pptx

Every theme has the same layouts, by name, with the same placeholder idx; what a
theme owns is where each placeholder sits, its type, its colours and the shapes
drawn behind it. `make` starts from a curated theme and changes what a brand or a
description asks for: colours (page, text, titles, accent, charts), fonts, title
and body sizes, bold titles, a rule under titles, plain or coloured cover slides,
bullets and a logo. The layout names and placeholder idx stay, so deck.py and
everything written for the curated themes works on the result. It checks text
contrast and that chart colours stay apart for colour-blind viewers, adjusting a
colour that is too light (or dark) to read and saying so.

Needs python-pptx (and lxml, which it brings). Units: inches for geometry,
points for type, hex RGB for colours. Colour names in decor and overrides are
scheme names after the master's colour map (bg1, tx1, bg2, tx2, accent1..6) or
a literal "#RRGGBB".
"""

from __future__ import annotations

import argparse
import copy
import itertools
import math
import sys
from io import BytesIO
from pathlib import Path
from xml.sax.saxutils import escape

from lxml import etree
from pptx import Presentation
from pptx.opc.constants import CONTENT_TYPE as CT
from pptx.opc.constants import RELATIONSHIP_TYPE as RT
from pptx.opc.packuri import PackURI
from pptx.oxml import parse_xml
from pptx.parts.slide import SlideLayoutPart

# --------------------------------------------------------------------------
# Geometry: the layouts every theme has
# --------------------------------------------------------------------------

SLIDE_W, SLIDE_H = 13.333, 7.5

# A theme's "geometry" overrides any of these (inches).
GEOMETRY = {
    "M": 0.7,             # left and right margin
    "gutter": 0.5,        # between columns
    "top": 0.42,          # top of a content slide's title box
    "title_h": 1.08,      # the title box: two lines of the title size
    "rule_gap": 0.12,     # from the title box to the rule under it
    "body_y": 1.95,       # top of the content
    "body_bottom": 6.55,  # bottom of the content
    "foot_y": 6.93,       # footer text and slide number
    "foot_h": 0.3,
    "caption_h": 0.72,    # two lines of caption
    "fig_y": None,        # top and bottom of figure layouts, when they may run closer to the
    "fig_bottom": None,   # title and the footer than text does (default: body_y, body_bottom)
    "head_h": 0.9,        # a column heading: two lines, sitting on its body
}

# role -> what the placeholder is for (also written to layouts.json)
PURPOSE = {
    "cover-title": "Talk or deck title",
    "subtitle": "Presenter(s), affiliation, venue and date, one per line",
    "section-label": "Optional short label above the section title, e.g. 'Part 2': a few words",
    "section-title": "Section title",
    "title": "Slide title: what this slide shows, one or two lines",
    "body": "Bullets: the main point first, at most one level of sub-bullets",
    "heading": "Column heading: a few words, two lines at most",
    "figure": "Native chart (add_chart) or a picture (add_picture); fills this box",
    "caption": "Caption: what is shown and how it was measured ('Figure 1. ...'), two lines at most",
    "text": "Text that goes with the figure: a few short bullets",
    "references": "References, one per paragraph (Author et al., Journal, Year)",
    "closing-title": "Closing line: thanks, questions, or the decision needed",
    "closing-body": "Acknowledgements, contact, next steps, one per line",
    "statement": "One sentence that carries the slide: a question, a claim or a quotation, four lines at most",
    "statement-source": "Optional: who said it, or one line of context",
    "number": "The number itself with its unit, a few characters ('11 days', '38%')",
    "number-label": "What the number measures, one or two lines",
    "key-number": "A number with its unit, a few characters ('+4.1 pts')",
    "key-label": "What that number measures, one or two lines",
    "picture": "A picture that fills the top of the slide edge to edge: add_picture(slide, 1, path, fit='cover')",
    "picture-title": "Slide title: what the picture shows, one or two lines",
    "picture-caption": "Optional caption: source, scale, how it was taken",
    "col-heading": "Column heading: a few words, two lines at most",
    "col-body": "A short paragraph, two or three lines",
    "agenda": "Agenda items, one per paragraph (numbered by the layout), six at most",
    "steps": "Steps in order: add_steps(slide, 1, [(label, text), ...]), three to five",
    "note": "Optional line under the steps or table: the takeaway, a source, an assumption",
    "table": "A table: add_table(slide, rows, idx=1), a few rows and columns",
    "takeaways": "Two or three takeaways, one short line each, one per paragraph",
    "appendix-title": "Appendix or backup section title",
    "appendix-label": "Optional short label above it, e.g. 'Backup'",
}

PROMPT = {
    "cover-title": "Presentation title",
    "subtitle": ["Presenter name", "Affiliation  ·  Venue  ·  Date"],
    "section-label": "Part 1",
    "section-title": "Section title",
    "title": "Slide title",
    "body": ["Main point", "Supporting detail"],
    "heading": "Column heading",
    "figure": "Chart or picture",
    "caption": "Figure 1. What the figure shows; how it was measured.",
    "text": ["What to notice", "Why it matters"],
    "references": "Author A, Author B. Title. Journal. Year;Volume:Pages.",
    "closing-title": "Thank you",
    "closing-body": ["Acknowledgements", "Contact"],
    "statement": "One sentence that carries the slide",
    "statement-source": "Source or context",
    "number": "42%",
    "number-label": "What the number measures",
    "key-number": "42%",
    "key-label": "What it measures",
    "picture": "Picture",
    "picture-title": "What the picture shows",
    "picture-caption": "Source, scale, how it was taken",
    "col-heading": "Column heading",
    "col-body": "A short paragraph",
    "agenda": ["First item", "Second item"],
    "steps": "Steps (add_steps)",
    "note": "The takeaway, a source or an assumption",
    "table": "Table (add_table)",
    "takeaways": ["First takeaway", "Second takeaway"],
    "appendix-title": "Appendix",
    "appendix-label": "Backup",
}

# The first eleven layouts and their placeholder idx are the contract older
# decks, the skill and the plugin's guide were written against: never renamed,
# renumbered or reordered. New layouts are added after them.
CONTRACT = {
    "Title": (0, 1), "Section": (0, 1), "Title and Content": (0, 1), "Two Content": (0, 1, 2),
    "Comparison": (0, 1, 2, 3, 4), "Title Only": (0,), "Figure": (0, 1, 2), "Figure and Text": (0, 1, 2),
    "Two Figures": (0, 1, 2, 3, 4), "References": (0, 1), "Closing": (0, 1),
}


def geometry(spec) -> dict:
    g = {**GEOMETRY, **(spec.get("geometry") or {})}
    g["CW"] = SLIDE_W - 2 * g["M"]
    g["half"] = (g["CW"] - g["gutter"]) / 2
    g["third"] = (g["CW"] - 2 * g["gutter"]) / 3
    g["rule_y"] = g["top"] + g["title_h"] + g["rule_gap"]
    g["foot_rule_y"] = g["foot_y"] - 0.1
    return g


def layouts(spec):
    """The layout set in a theme's own geometry.

    [(name, OOXML layout type, footer and slide number shown, placeholders)], each
    placeholder (idx, ph_type, name, role, (x, y, w, h)); ph_type None = object
    placeholder (chart, table, picture or steps). A theme moves a placeholder with
    overrides[layout]["boxes"][idx]; it cannot add, drop or renumber one.
    """
    g = geometry(spec)
    M, CW, half, third, gut = g["M"], g["CW"], g["half"], g["third"], g["gutter"]
    by, bb = g["body_y"], g["body_bottom"]
    bh = bb - by
    title = (M, g["top"], CW, g["title_h"])
    cap = g["caption_h"]
    hh = g["head_h"]
    x2 = M + half + gut
    cols = [M + i * (third + gut) for i in range(3)]
    fig_w = round(CW * 0.61, 2)
    side_x = M + fig_w + gut
    fy = by if g["fig_y"] is None else g["fig_y"]
    fb = bb if g["fig_bottom"] is None else g["fig_bottom"]
    fh = fb - fy
    out = [
        ("Title", "title", False, [
            (0, "ctrTitle", "Title", "cover-title", (M, 1.55, CW, 2.45)),
            (1, "subTitle", "Subtitle", "subtitle", (M, 4.45, CW, 1.9)),
        ]),
        ("Section", "secHead", False, [
            (0, "title", "Title", "section-title", (M, 3.2, CW, 2.2)),
            (1, "body", "Label", "section-label", (M, 2.25, CW, 0.75)),
        ]),
        ("Title and Content", "obj", True, [
            (0, "title", "Title", "title", title),
            (1, "body", "Body", "body", (M, by, CW, bh)),
        ]),
        ("Two Content", "twoObj", True, [
            (0, "title", "Title", "title", title),
            (1, "body", "Left Body", "body", (M, by, half, bh)),
            (2, "body", "Right Body", "body", (x2, by, half, bh)),
        ]),
        ("Comparison", "twoTxTwoObj", True, [
            (0, "title", "Title", "title", title),
            (1, "body", "Left Heading", "heading", (M, by, half, hh)),
            (2, "body", "Left Body", "body", (M, by + hh + 0.25, half, bh - hh - 0.25)),
            (3, "body", "Right Heading", "heading", (x2, by, half, hh)),
            (4, "body", "Right Body", "body", (x2, by + hh + 0.25, half, bh - hh - 0.25)),
        ]),
        ("Title Only", "titleOnly", True, [
            (0, "title", "Title", "title", title),
        ]),
        ("Figure", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, None, "Figure", "figure", (M, fy, CW, fh - cap - 0.1)),
            (2, "body", "Caption", "caption", (M, fb - cap, CW, cap)),
        ]),
        ("Figure and Text", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, None, "Figure", "figure", (M, fy, fig_w, fh)),
            (2, "body", "Text", "text", (side_x, fy, CW - fig_w - gut, fh)),
        ]),
        ("Two Figures", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, None, "Left Figure", "figure", (M, fy, half, fh - cap - 0.1)),
            (2, "body", "Left Caption", "caption", (M, fb - cap, half, cap)),
            (3, None, "Right Figure", "figure", (x2, fy, half, fh - cap - 0.1)),
            (4, "body", "Right Caption", "caption", (x2, fb - cap, half, cap)),
        ]),
        ("References", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, "body", "References", "references", (M, by, CW, bh)),
        ]),
        ("Closing", "cust", False, [
            (0, "title", "Title", "closing-title", (M, 1.55, CW, 2.45)),
            (1, "body", "Body", "closing-body", (M, 4.45, CW, 2.2)),
        ]),
        # ---- added after the first eleven ----
        ("Statement", "cust", False, [
            (0, "title", "Statement", "statement", (M, 1.3, CW * 0.86, 3.6)),
            (1, "body", "Source", "statement-source", (M, 5.25, CW * 0.86, 0.9)),
        ]),
        ("Big Number", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, "body", "Number", "number", (M, by, CW, 2.35)),
            (2, "body", "Label", "number-label", (M, by + 2.55, CW * 0.7, bh - 2.55)),
        ]),
        ("Key Numbers", "cust", True, [
            (0, "title", "Title", "title", title),
            *[ph for i, x in enumerate(cols) for ph in (
                (1 + 2 * i, "body", f"Number {i + 1}", "key-number", (x, by + 0.55, third, 1.4)),
                (2 + 2 * i, "body", f"Label {i + 1}", "key-label", (x, by + 2.3, third, bh - 2.3)))],
        ]),
        ("Picture", "cust", False, [
            (0, "title", "Title", "picture-title", (M, 5.95, CW, 0.8)),
            (1, "pic", "Picture", "picture", (0, 0, SLIDE_W, 5.75)),
            (2, "body", "Caption", "picture-caption", (M, 6.8, CW, 0.5)),
        ]),
        ("Three Columns", "cust", True, [
            (0, "title", "Title", "title", title),
            *[ph for i, x in enumerate(cols) for ph in (
                (1 + 2 * i, "body", f"Heading {i + 1}", "col-heading", (x, by, third, hh)),
                (2 + 2 * i, "body", f"Body {i + 1}", "col-body", (x, by + hh + 0.25, third, bh - hh - 0.25)))],
        ]),
        ("Agenda", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, "body", "Items", "agenda", (M, by, CW * 0.8, bh)),
        ]),
        ("Timeline", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, None, "Steps", "steps", (M, by + 0.25, CW, bh - cap - 0.5)),
            (2, "body", "Note", "note", (M, bb - cap, CW, cap)),
        ]),
        ("Table", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, "tbl", "Table", "table", (M, by, CW, bh - cap - 0.15)),
            (2, "body", "Note", "note", (M, bb - cap, CW, cap)),
        ]),
        ("Figure and Takeaways", "cust", True, [
            (0, "title", "Title", "title", title),
            (1, None, "Figure", "figure", (M, fy, fig_w, fh - cap - 0.1)),
            (2, "body", "Caption", "caption", (M, fb - cap, fig_w, cap)),
            (3, "body", "Takeaways", "takeaways", (side_x, fy, CW - fig_w - gut, fh)),
        ]),
        ("Appendix", "cust", False, [
            (0, "title", "Title", "appendix-title", (M, 3.2, CW, 2.2)),
            (1, "body", "Label", "appendix-label", (M, 2.25, CW, 0.75)),
        ]),
    ]
    moved = spec.get("overrides", {})
    result = []
    for name, ltype, footed, phs in out:
        o = moved.get(name, {})
        boxes = o.get("boxes", {})
        phs = [(idx, t, n, role, tuple(boxes.get(idx, box))) for idx, t, n, role, box in phs]
        result.append((name, ltype, o.get("footer", footed), phs))
    return result


LAYOUT_NAMES = [l[0] for l in layouts({})]
CONTENT = [name for name, _, footed, _ in layouts({}) if footed]
COVERS = ["Title", "Section", "Closing", "Statement", "Appendix"]  # what `--cover` recolours

# Text roles: the default style of each, before a theme's own. Keys: font
# (major|minor), color, sz, sz2 (second level), b, i, cap, spc (hundredths of a
# point), ln (line spacing %), before (pt), algn (l|ctr|r), anchor (t|ctr|b),
# bullets, num, hang (in), ins (left, top, right, bottom insets, in), panel (the
# box's own fill: a colour, or ("frame", colour, points) for an outline).
_BASE = {"font": "minor", "color": "tx2", "sz": 20, "algn": "l", "anchor": "t", "ln": 110}
ROLE = {
    "cover-title": {"font": "major", "color": "tx1", "sz": 48, "b": True, "ln": 92, "anchor": "b"},
    "subtitle": {"sz": 24, "ln": 125},
    "section-title": {"font": "major", "color": "tx1", "sz": 44, "b": True, "ln": 95},
    "section-label": {"sz": 20, "b": True, "color": "accent1", "anchor": "b", "cap": True, "spc": 150},
    "title": {"font": "major", "color": "tx1", "sz": 32, "b": True, "ln": 95, "anchor": "b"},
    "body": {"bullets": True},
    "text": {"bullets": True},
    "figure": {"bullets": True},
    "steps": {"bullets": True},
    "table": {"bullets": True},
    "picture": {},
    "heading": {"b": True, "color": "tx1", "anchor": "b", "ln": 100},
    "caption": {"sz": 18},
    "references": {"sz": 16, "hang": 0.35, "before": 8},
    "closing-title": {"font": "major", "color": "tx1", "sz": 44, "b": True, "ln": 95, "anchor": "b"},
    "closing-body": {"sz": 22, "ln": 125},
    "statement": {"font": "major", "color": "tx1", "sz": 44, "b": True, "ln": 105, "anchor": "ctr"},
    "statement-source": {"sz": 20},
    "number": {"font": "major", "color": "accent1", "sz": 115, "b": True, "ln": 85, "anchor": "b"},
    "number-label": {"sz": 26, "ln": 115},
    "key-number": {"font": "major", "color": "accent1", "sz": 60, "b": True, "ln": 90, "anchor": "b"},
    "key-label": {"sz": 22, "ln": 115},
    "picture-title": {"font": "major", "color": "tx1", "sz": 26, "b": True, "ln": 95},
    "picture-caption": {"sz": 16},
    "col-heading": {"b": True, "color": "tx1", "anchor": "b", "ln": 100},
    "col-body": {"sz": 22, "ln": 118},
    "agenda": {"sz": 28, "color": "tx1", "num": True, "before": 18},
    "note": {"sz": 18},
    "takeaways": {"sz": 24, "color": "tx1", "before": 20, "ln": 112, "anchor": "ctr", "panel": "bg2",
                  "ins": (0.35, 0.3, 0.3, 0.3)},
    "appendix-title": {"font": "major", "color": "tx1", "sz": 40, "b": True, "ln": 95},
    "appendix-label": {"sz": 20, "b": True, "color": "tx2", "anchor": "b", "cap": True, "spc": 150},
}
TITLE_ROLES = ("title", "cover-title", "section-title", "closing-title")
BULLETED = ("body", "text", "figure", "steps", "table")


def role_style(spec, role, layout=None) -> dict:
    """The text style of one placeholder role in one layout of a theme."""
    t = spec["type"]
    s = {**_BASE, **ROLE[role]}
    if role in BULLETED:
        s.update(sz=t["body"], sz2=t["body2"])
    if role == "text":
        s.update(sz=t["body2"], sz2=max(14, t["body2"] - 2))
    if role in ("heading", "col-heading"):
        s["sz"] = t["body2"] + 2
    own = t.get(role)
    if isinstance(own, dict):
        s.update(own)
    o = spec.get("overrides", {}).get(layout, {})
    s.update(o.get("roles", {}).get(role, {}))
    if role in o.get("text", {}):
        s["color"] = o["text"][role]
    return s

# --------------------------------------------------------------------------
# The curated themes
# --------------------------------------------------------------------------
#
# A spec: label, for (the kind of talk it is for), look, fonts, dark, colors,
# rule (a hairline colour), geometry (overrides of GEOMETRY), type (body and
# body2 sizes, and a style per role), bullets, title_rule, foot_rule and
# col_rule ((points, colour) or None; col_rule sits under column headings), decor (shapes behind a layout, or behind every
# footed layout under "content"), overrides (per layout: bg, text colours, role
# styles, placeholder boxes), and chart, table and steps (how deck.py draws
# them). Fonts are Arial and Times New Roman only: both are on every Windows
# and macOS, and LibreOffice draws them with Liberation Sans and Liberation
# Serif, which it ships and which have the same advance widths glyph for glyph,
# so a picture made on a Linux host breaks lines where PowerPoint does.

W, H = SLIDE_W, SLIDE_H

THEMES = {
    "academic": {
        "label": "Academic",
        "for": "Research talks to a mixed audience: conferences, seminars, defences",
        "look": "White; a navy title panel on an orange band, navy dividers, bold navy titles on a blue rule, "
        "light-grid charts",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "13294B",
            "lt1": "FFFFFF",
            "dk2": "1F2328",
            "lt2": "F0F3F8",
            "accents": ["1D4F91", "D55E00", "0A8F6A", "B04A8F", "9A7A00", "4A5260"],
            "hlink": "1D4F91",
            "folHlink": "6B3FA0",
        },
        "rule": "D0D5DD",
        "type": {
            "body": 24,
            "body2": 20,
            "text": {"sz": 22, "sz2": 20},
            "section-title": {"sz": 54},
            "appendix-title": {"sz": 48},
            "agenda": {"sz": 30, "before": 22, "ln": 100, "anchor": "ctr"},
            "col-body": {"sz": 24},
            "key-number": {"sz": 66},
            "key-label": {"sz": 24},
            "number": {"sz": 130},
            "number-label": {"sz": 28},
            "statement-source": {"sz": 22},
            "statement": {"anchor": "b"},
        },
        "bullets": ("•", "–"),
        "title_rule": (2.0, "accent1"),
        "foot_rule": (0.75, "#D0D5DD"),
        "col_rule": (1.5, "accent1"),
        "decor": {
            "Title": [("rect", 0, 4.7, 13.333, 0.1, "accent2")],
            "Closing": [("rect", 0, 4.7, 13.333, 0.1, "accent2")],
            "Section": [("rect", 0.7, 2.45, 1.2, 0.1, "accent2")],
            "Statement": [("rect", 0.7, 2.35, 0.1, 3.0, "accent1")],
            "Appendix": [("rect", 0.7, 2.45, 1.2, 0.1, "accent1")],
        },
        "overrides": {
            "Title": {
                "boxes": {0: (0, 0, 13.333, 4.7), 1: (0.7, 5.2, 11.2, 1.8)},
                "roles": {"cover-title": {"color": "bg1", "panel": "tx1", "ins": (0.7, 0.9, 1.4, 0.45)}},
            },
            "Closing": {
                "boxes": {0: (0, 0, 13.333, 4.7), 1: (0.7, 5.2, 11.2, 1.9)},
                "roles": {"closing-title": {"color": "bg1", "panel": "tx1", "ins": (0.7, 0.9, 1.4, 0.45)}},
            },
            "Section": {
                "bg": "tx1",
                "text": {"section-title": "bg1", "section-label": "bg1"},
                "boxes": {1: (0.7, 2.7, 11.933, 0.75), 0: (0.7, 3.55, 11.933, 2.5)},
            },
            "Appendix": {"bg": "bg2", "boxes": {1: (0.7, 2.7, 11.933, 0.75), 0: (0.7, 3.55, 11.933, 2.5)}},
            "Statement": {"boxes": {0: (1.15, 1.2, 10.6, 3.3), 1: (1.15, 4.75, 10.6, 0.9)}},
            "Big Number": {"boxes": {1: (0.7, 2.2, 11.933, 2.6), 2: (0.7, 5.0, 8.94975, 1.5)}},
            "Key Numbers": {
                "boxes": {
                    1: (0.7, 2.55, 3.6443333333333334, 1.5),
                    3: (4.844333333333334, 2.55, 3.6443333333333334, 1.5),
                    5: (8.988666666666667, 2.55, 3.6443333333333334, 1.5),
                    2: (0.7, 4.4, 3.6443333333333334, 2.15),
                    4: (4.844333333333334, 4.4, 3.6443333333333334, 2.15),
                    6: (8.988666666666667, 4.4, 3.6443333333333334, 2.15),
                }
            },
            "Three Columns": {
                "boxes": {
                    1: (0.7, 2.45, 3.6443333333333334, 0.9),
                    3: (4.844333333333334, 2.45, 3.6443333333333334, 0.9),
                    5: (8.988666666666667, 2.45, 3.6443333333333334, 0.9),
                    2: (0.7, 3.65, 3.6443333333333334, 2.9),
                    4: (4.844333333333334, 3.65, 3.6443333333333334, 2.9),
                    6: (8.988666666666667, 3.65, 3.6443333333333334, 2.9),
                }
            },
            "Timeline": {"boxes": {1: (0.7, 2.5, 11.933, 3.25)}},
        },
        "geometry": {"fig_y": 1.8, "fig_bottom": 6.72},
    },
    "journal": {
        "label": "Journal",
        "for": "Results talks where each slide is one figure and its claim: lab meetings, journal clubs, committee "
        "meetings",
        "look": "White, a thin four-colour stripe on the top edge, a slim black claim, big axis-and-tick figures, "
        "ruled tables, pale grey dividers",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "16181D",
            "lt1": "FFFFFF",
            "dk2": "30343B",
            "lt2": "F2F3F5",
            "accents": ["0072B2", "D55E00", "009E73", "55606E", "AA4499", "8A6D00"],
            "hlink": "0072B2",
            "folHlink": "AA4499",
        },
        "rule": "C9CDD3",
        "geometry": {
            "M": 0.5,
            "gutter": 0.4,
            "top": 0.36,
            "title_h": 0.9,
            "body_y": 1.42,
            "body_bottom": 6.82,
            "foot_y": 7.08,
            "foot_h": 0.26,
            "caption_h": 0.58,
            "head_h": 0.78,
        },
        "type": {
            "body": 24,
            "body2": 20,
            "title": {"sz": 28, "anchor": "t"},
            "text": {"sz": 22, "sz2": 20},
            "cover-title": {"sz": 48},
            "subtitle": {"sz": 22},
            "section-title": {"sz": 54},
            "appendix-title": {"sz": 48},
            "closing-title": {"sz": 40},
            "caption": {"sz": 16},
            "note": {"sz": 18},
            "references": {"sz": 16},
            "statement": {"sz": 40},
            "takeaways": {"sz": 22, "panel": None, "ins": (0.3, 0.1, 0.1, 0.1)},
            "picture-title": {"sz": 24},
            "agenda": {"sz": 30, "before": 22, "ln": 100, "anchor": "ctr"},
            "col-body": {"sz": 24},
            "key-number": {"sz": 66},
            "key-label": {"sz": 24},
            "number": {"sz": 130},
            "number-label": {"sz": 28},
        },
        "footer": {"sz": 12},
        "bullets": ("•", "–"),
        "title_rule": None,
        "foot_rule": None,
        "col_rule": (1.0, "tx1"),
        "decor": {
            "content": [
                ("rect", 0.0, 0, 3.33325, 0.07, "accent1"),
                ("rect", 3.33325, 0, 3.33325, 0.07, "accent2"),
                ("rect", 6.6665, 0, 3.33325, 0.07, "accent3"),
                ("rect", 9.99975, 0, 3.33325, 0.07, "accent4"),
            ],
            "Picture": [
                ("rect", 0.0, 0, 3.33325, 0.07, "accent1"),
                ("rect", 3.33325, 0, 3.33325, 0.07, "accent2"),
                ("rect", 6.6665, 0, 3.33325, 0.07, "accent3"),
                ("rect", 9.99975, 0, 3.33325, 0.07, "accent4"),
            ],
            "Statement": [
                ("rect", 0.0, 0, 3.33325, 0.07, "accent1"),
                ("rect", 3.33325, 0, 3.33325, 0.07, "accent2"),
                ("rect", 6.6665, 0, 3.33325, 0.07, "accent3"),
                ("rect", 9.99975, 0, 3.33325, 0.07, "accent4"),
                ("rule", 0.5, 4.92, 1.2, 2.0, "accent1"),
            ],
            "Title": [
                ("rect", 0.0, 0, 3.33325, 0.16, "accent1"),
                ("rect", 3.33325, 0, 3.33325, 0.16, "accent2"),
                ("rect", 6.6665, 0, 3.33325, 0.16, "accent3"),
                ("rect", 9.99975, 0, 3.33325, 0.16, "accent4"),
                ("rule", 0.5, 4.75, 12.333, 1.0, "tx1"),
            ],
            "Closing": [
                ("rect", 0.0, 0, 3.33325, 0.16, "accent1"),
                ("rect", 3.33325, 0, 3.33325, 0.16, "accent2"),
                ("rect", 6.6665, 0, 3.33325, 0.16, "accent3"),
                ("rect", 9.99975, 0, 3.33325, 0.16, "accent4"),
                ("rule", 0.5, 4.75, 12.333, 1.0, "tx1"),
            ],
            "Section": [
                ("rect", 0.0, 0, 3.33325, 0.16, "accent1"),
                ("rect", 3.33325, 0, 3.33325, 0.16, "accent2"),
                ("rect", 6.6665, 0, 3.33325, 0.16, "accent3"),
                ("rect", 9.99975, 0, 3.33325, 0.16, "accent4"),
                ("rule", 0.5, 3.72, 12.333, 1.0, "tx1"),
            ],
            "Appendix": [
                ("rect", 0.0, 0, 3.33325, 0.16, "accent1"),
                ("rect", 3.33325, 0, 3.33325, 0.16, "accent2"),
                ("rect", 6.6665, 0, 3.33325, 0.16, "accent3"),
                ("rect", 9.99975, 0, 3.33325, 0.16, "accent4"),
                ("rule", 0.5, 3.72, 12.333, 1.0, "tx2"),
            ],
            "Figure and Takeaways": [("vrule", 8.42, 1.52, 0.75, 5.2, "#9AA1AB")],
        },
        "overrides": {
            "Title": {"boxes": {0: (0.5, 1.8, 11.6, 2.75), 1: (0.5, 4.95, 11.6, 1.9)}},
            "Closing": {"boxes": {0: (0.5, 1.8, 11.6, 2.75), 1: (0.5, 4.95, 11.6, 2.0)}},
            "Section": {"bg": "bg2", "boxes": {1: (0.5, 2.95, 12.333, 0.65), 0: (0.5, 3.85, 12.333, 2.4)}},
            "Appendix": {"bg": "bg2", "boxes": {1: (0.5, 2.95, 12.333, 0.65), 0: (0.5, 3.85, 12.333, 2.4)}},
            "Picture": {
                "boxes": {1: (0, 0.07, 13.333, 5.68), 0: (0.5, 5.95, 12.333, 0.8), 2: (0.5, 6.8, 12.333, 0.5)}
            },
            "Statement": {
                "boxes": {0: (0.5, 1.2, 10.60638, 3.6), 1: (0.5, 5.05, 10.60638, 0.9)},
                "roles": {"statement": {"anchor": "b"}},
            },
            "Big Number": {"boxes": {1: (0.5, 1.9, 12.333, 2.6), 2: (0.5, 4.7, 9.24975, 1.6)}},
            "Key Numbers": {
                "boxes": {
                    1: (0.5, 2.3, 3.844333333333333, 1.5),
                    3: (4.7443333333333335, 2.3, 3.844333333333333, 1.5),
                    5: (8.988666666666667, 2.3, 3.844333333333333, 1.5),
                    2: (0.5, 4.0, 3.844333333333333, 2.3),
                    4: (4.7443333333333335, 4.0, 3.844333333333333, 2.3),
                    6: (8.988666666666667, 4.0, 3.844333333333333, 2.3),
                }
            },
            "Three Columns": {
                "boxes": {
                    1: (0.5, 2.2, 3.844333333333333, 0.9),
                    3: (4.7443333333333335, 2.2, 3.844333333333333, 0.9),
                    5: (8.988666666666667, 2.2, 3.844333333333333, 0.9),
                    2: (0.5, 3.25, 3.844333333333333, 3.3),
                    4: (4.7443333333333335, 3.25, 3.844333333333333, 3.3),
                    6: (8.988666666666667, 3.25, 3.844333333333333, 3.3),
                }
            },
            "Timeline": {"boxes": {1: (0.5, 2.0, 12.333, 3.6)}},
        },
        "chart": {"grid": False, "value_axis_line": True, "ticks": True, "axis_mix": 0.85, "line_pt": 2.5},
        "table": {"style": "rule"},
        "steps": {"marker": "rect", "line_pt": 1.0},
    },
    "classic": {
        "label": "Classic",
        "for": "Reports, reviews, and humanities, law and policy talks, where the argument is in words",
        "look": "White; centred Times title, section and closing slides between double rules; left Times titles "
        "over thin black rules; a sparing burgundy accent",
        "fonts": {"major": "Times New Roman", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "1A1A1A",
            "lt1": "FFFFFF",
            "dk2": "333333",
            "lt2": "F5F2ED",
            "accents": ["8B1E2D", "2A5D8F", "8F6A10", "4E7D52", "7A4A86", "6F6A64"],
            "hlink": "8B1E2D",
            "folHlink": "7A4A86",
        },
        "rule": "B9B3AA",
        "geometry": {"top": 0.45, "title_h": 1.1, "body_y": 2.0, "fig_y": 1.85, "fig_bottom": 6.72},
        "type": {
            "body": 24,
            "body2": 20,
            "sldnum_font": "major",
            "title": {"sz": 36, "b": False, "ln": 90},
            "cover-title": {"sz": 58, "b": False, "ln": 90, "algn": "ctr"},
            "subtitle": {"sz": 22, "algn": "ctr"},
            "section-title": {"sz": 52, "b": False, "ln": 90, "algn": "ctr"},
            "section-label": {
                "font": "major",
                "i": True,
                "b": False,
                "cap": False,
                "spc": 0,
                "sz": 28,
                "algn": "ctr",
            },
            "closing-title": {"sz": 52, "b": False, "ln": 90, "algn": "ctr"},
            "closing-body": {"sz": 22, "algn": "ctr"},
            "statement": {"sz": 44, "b": False, "i": True, "ln": 100, "algn": "ctr", "anchor": "b"},
            "statement-source": {"sz": 22, "algn": "ctr"},
            "heading": {"font": "major", "b": False, "sz": 30},
            "col-heading": {"font": "major", "b": False, "sz": 30},
            "col-body": {"sz": 24},
            "number": {"b": False, "sz": 140},
            "number-label": {"sz": 26},
            "key-number": {"b": False, "sz": 72},
            "key-label": {"sz": 22},
            "agenda": {"sz": 28, "before": 22},
            "takeaways": {"sz": 24, "panel": None, "ins": (0, 0.25, 0, 0.25), "before": 22},
            "picture-title": {"b": False, "sz": 32},
            "picture-caption": {"sz": 18},
            "references": {"sz": 18, "before": 10},
            "appendix-title": {"sz": 46, "b": False, "ln": 90, "algn": "ctr"},
            "appendix-label": {
                "font": "major",
                "i": True,
                "b": False,
                "cap": False,
                "spc": 0,
                "sz": 26,
                "algn": "ctr",
            },
        },
        "bullets": ("–", "•"),
        "title_rule": (0.75, "tx1"),
        "foot_rule": None,
        "col_rule": (0.75, "tx1"),
        "decor": {
            "Title": [
                ("rule", 0.7, 0.6, 11.933, 2.5, "tx1"),
                ("rule", 0.7, 0.69, 11.933, 0.75, "tx1"),
                ("rule", 0.7, 6.81, 11.933, 0.75, "tx1"),
                ("rule", 0.7, 6.87, 11.933, 2.5, "tx1"),
                ("rule", 5.7665, 4.0, 1.8, 1.5, "accent1"),
            ],
            "Closing": [
                ("rule", 0.7, 0.6, 11.933, 2.5, "tx1"),
                ("rule", 0.7, 0.69, 11.933, 0.75, "tx1"),
                ("rule", 0.7, 6.81, 11.933, 0.75, "tx1"),
                ("rule", 0.7, 6.87, 11.933, 2.5, "tx1"),
                ("rule", 5.7665, 4.0, 1.8, 1.5, "accent1"),
            ],
            "Section": [
                ("rule", 0.7, 0.6, 11.933, 2.5, "tx1"),
                ("rule", 0.7, 0.69, 11.933, 0.75, "tx1"),
                ("rule", 0.7, 6.81, 11.933, 0.75, "tx1"),
                ("rule", 0.7, 6.87, 11.933, 2.5, "tx1"),
                ("rule", 5.7665, 3.4, 1.8, 1.5, "accent1"),
            ],
            "Appendix": [
                ("rule", 0.7, 0.6, 11.933, 2.5, "tx1"),
                ("rule", 0.7, 0.69, 11.933, 0.75, "tx1"),
                ("rule", 0.7, 6.81, 11.933, 0.75, "tx1"),
                ("rule", 0.7, 6.87, 11.933, 2.5, "tx1"),
                ("rule", 5.7665, 3.4, 1.8, 1.5, "tx2"),
            ],
            "Statement": [("rule", 5.7665, 4.45, 1.8, 1.5, "accent1")],
            "Figure and Takeaways": [
                ("rule", 8.48, 1.85, 4.153, 1.5, "tx1"),
                ("rule", 8.48, 5.899999999999999, 4.153, 0.75, "tx1"),
            ],
        },
        "overrides": {
            "Title": {"boxes": {0: (1.3, 0.95, 10.733, 2.8), 1: (1.3, 4.3, 10.733, 2.2)}},
            "Closing": {"boxes": {0: (1.3, 0.95, 10.733, 2.8), 1: (1.3, 4.3, 10.733, 2.3)}},
            "Section": {"boxes": {1: (1.3, 2.3, 10.733, 0.9), 0: (1.3, 3.6, 10.733, 2.4)}},
            "Appendix": {"boxes": {1: (1.3, 2.3, 10.733, 0.9), 0: (1.3, 3.6, 10.733, 2.4)}},
            "Statement": {"boxes": {0: (1.6, 0.6, 10.133, 3.5), 1: (1.6, 4.65, 10.133, 0.9)}},
            "Big Number": {"boxes": {1: (0.7, 2.2, 11.933, 2.6), 2: (0.7, 5.0, 8.35, 1.55)}},
            "Key Numbers": {
                "boxes": {
                    1: (0.7, 2.35, 3.644, 1.55),
                    2: (0.7, 4.25, 3.644, 2.3),
                    3: (4.844, 2.35, 3.644, 1.55),
                    4: (4.844, 4.25, 3.644, 2.3),
                    5: (8.989, 2.35, 3.644, 1.55),
                    6: (8.989, 4.25, 3.644, 2.3),
                }
            },
            "Three Columns": {
                "boxes": {
                    1: (0.7, 2.25, 3.644, 0.9),
                    2: (0.7, 3.4, 3.644, 3.15),
                    3: (4.844, 2.25, 3.644, 0.9),
                    4: (4.844, 3.4, 3.644, 3.15),
                    5: (8.989, 2.25, 3.644, 0.9),
                    6: (8.989, 3.4, 3.644, 3.15),
                }
            },
            "Timeline": {"boxes": {1: (0.7, 2.75, 11.933, 2.95)}},
            "Figure and Takeaways": {"boxes": {3: (8.48, 1.85, 4.153, 4.05)}},
        },
        "chart": {
            "axis_mix": 0.85,
            "axis_pt": 0.75,
            "grid_mix": 0.12,
            "grid_pt": 0.5,
            "line_pt": 2.5,
            "legend_pos": "t",
        },
        "table": {"style": "rule", "rule_pt": 1.0},
        "steps": {"marker": "oval", "line_pt": 1.0},
    },
    "editorial": {
        "label": "Editorial",
        "for": "Talks that tell a story to a general audience: public lectures, teaching, outreach, essays",
        "look": "Warm paper, Times throughout, bold left-set titles under a short terracotta rule, terracotta "
        "section pages, large quotations with a hanging quote mark",
        "fonts": {"major": "Times New Roman", "minor": "Times New Roman"},
        "dark": False,
        "colors": {
            "dk1": "26211C",
            "lt1": "F7F2E8",
            "dk2": "3B342D",
            "lt2": "ECE4D5",
            "accents": ["A4401C", "1F5A5E", "A07C12", "26211C", "5B4A8A", "7A7166"],
            "hlink": "A4401C",
            "folHlink": "5B4A8A",
        },
        "rule": "CDBFA8",
        "geometry": {
            "M": 1.0,
            "top": 0.68,
            "title_h": 1.22,
            "body_y": 2.25,
            "body_bottom": 6.5,
            "head_h": 0.95,
            "fig_y": 2.0,
            "fig_bottom": 6.72,
        },
        "type": {
            "body": 26,
            "body2": 22,
            "title": {"sz": 38, "anchor": "t", "ln": 92},
            "cover-title": {"sz": 66, "ln": 90},
            "subtitle": {"sz": 26, "i": True},
            "section-title": {"sz": 60, "ln": 92},
            "section-label": {"sz": 20, "spc": 200},
            "closing-title": {"sz": 50, "ln": 92, "anchor": "b"},
            "closing-body": {"sz": 24},
            "statement": {"sz": 44, "b": False, "i": True, "ln": 100, "anchor": "b"},
            "statement-source": {"sz": 22, "color": "accent1"},
            "heading": {"sz": 26},
            "col-heading": {"sz": 26},
            "col-body": {"sz": 24},
            "caption": {"sz": 18, "i": True},
            "picture-title": {"sz": 30},
            "picture-caption": {"sz": 18, "i": True},
            "note": {"sz": 18, "i": True},
            "takeaways": {"sz": 24, "ins": (0.35, 0.4, 0.3, 0.3)},
            "key-number": {"sz": 66},
            "number": {"sz": 150},
            "number-label": {"sz": 28},
            "agenda": {"sz": 28, "before": 22},
            "references": {"sz": 18},
            "appendix-title": {"sz": 54},
            "appendix-label": {"sz": 20, "spc": 200},
        },
        "bullets": ("–", "·"),
        "title_rule": None,
        "foot_rule": None,
        "decor": {
            "content": [("rule", 1.0, 0.5, 0.9, 4.5, "accent1")],
            "Title": [("rule", 1.0, 4.72, 1.3, 6, "accent1")],
            "Closing": [("rule", 1.0, 4.72, 1.3, 6, "accent1")],
            "Section": [("rule", 1.0, 4.22, 0.9, 3, "bg1")],
            "Appendix": [("rule", 1.0, 4.22, 0.9, 3, "tx2")],
            "Statement": [("text", 0.85, 2.55, 1.3, 1.9, "accent1", "“", {"sz": 200, "b": True})],
            "Figure and Takeaways": [("rect", 8.41, 2.0, 3.923, 0.09, "accent1")],
        },
        "overrides": {
            "Title": {"boxes": {0: (1.0, 0.9, 10.8, 3.6), 1: (1.0, 5.0, 10.8, 1.7)}},
            "Closing": {"boxes": {0: (1.0, 0.9, 10.8, 3.6), 1: (1.0, 5.0, 10.8, 1.8)}},
            "Section": {
                "bg": "accent1",
                "text": {"section-title": "bg1", "section-label": "bg1"},
                "boxes": {1: (1.0, 3.3, 11.0, 0.8), 0: (1.0, 4.4, 11.0, 2.3)},
            },
            "Statement": {"boxes": {0: (2.45, 1.5, 9.3, 3.1), 1: (2.45, 4.85, 9.3, 0.9)}},
            "Big Number": {"boxes": {1: (1.0, 2.25, 11.333, 2.55), 2: (1.0, 5.0, 8.0, 1.5)}},
            "Key Numbers": {
                "boxes": {
                    1: (1.0, 2.55, 3.444, 1.45),
                    2: (1.0, 4.2, 3.444, 2.3),
                    3: (4.944, 2.55, 3.444, 1.45),
                    4: (4.944, 4.2, 3.444, 2.3),
                    5: (8.889, 2.55, 3.444, 1.45),
                    6: (8.889, 4.2, 3.444, 2.3),
                }
            },
            "Three Columns": {
                "boxes": {
                    1: (1.0, 2.4, 3.444, 0.95),
                    2: (1.0, 3.55, 3.444, 2.95),
                    3: (4.944, 2.4, 3.444, 0.95),
                    4: (4.944, 3.55, 3.444, 2.95),
                    5: (8.889, 2.4, 3.444, 0.95),
                    6: (8.889, 3.55, 3.444, 2.95),
                }
            },
            "Figure and Takeaways": {"boxes": {3: (8.41, 2.09, 3.923, 4.63)}},
            "Appendix": {"bg": "bg2", "boxes": {1: (1.0, 3.3, 11.0, 0.8), 0: (1.0, 4.4, 11.0, 2.3)}},
        },
        "chart": {"grid_mix": 0.12, "grid_pt": 0.5, "axis_mix": 0.6, "line_pt": 2.75, "legend_pos": "t"},
        "table": {"style": "rule", "rule_pt": 1.0},
        "steps": {"marker": "oval", "line_pt": 1.5},
    },
    "business": {
        "label": "Business",
        "for": "Business updates, proposals and reviews: numbers, options and a decision",
        "look": "White slides with a blue tab beside bold dark titles, blue key numbers and table headers, light "
        "cards for options; two-tone blue title and closing slides, blue section slides",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "111827",
            "lt1": "FFFFFF",
            "dk2": "374151",
            "lt2": "F1F4F9",
            "accents": ["1F4FD1", "D9480F", "0E8C7F", "9B3FB5", "5B6577", "C2185B"],
            "hlink": "1F4FD1",
            "folHlink": "7A3FB5",
        },
        "rule": "D3D9E2",
        "geometry": {"top": 0.5, "title_h": 1.1, "fig_y": 1.75, "fig_bottom": 6.72},
        "type": {
            "body": 24,
            "body2": 20,
            "title": {"anchor": "t"},
            "cover-title": {"sz": 56},
            "section-title": {"sz": 48},
            "key-number": {"sz": 64, "anchor": "t"},
            "references": {"sz": 18},
            "col-body": {"sz": 24},
            "picture-caption": {"sz": 18},
            "agenda": {"sz": 30, "before": 26, "anchor": "ctr"},
            "statement": {"anchor": "b"},
            "closing-title": {"sz": 40},
        },
        "bullets": ("•", "–"),
        "title_rule": None,
        "foot_rule": None,
        "col_rule": None,
        "decor": {
            "content": [("rect", 0, 0.56, 0.2, 0.46, "accent1")],
            "Title": [("rect", 10.9, 0, 2.433, 7.5, "#1941B0"), ("rect", 0.7, 5.0, 1.2, 0.08, "bg1")],
            "Closing": [("rect", 10.9, 0, 2.433, 7.5, "#1941B0"), ("rect", 0.7, 5.0, 1.2, 0.08, "bg1")],
            "Section": [("rect", 0.7, 3.3, 1.2, 0.08, "bg1")],
            "Statement": [("rect", 0.7, 4.63, 1.2, 0.08, "bg1")],
            "Appendix": [("rect", 0.7, 3.3, 1.2, 0.08, "bg1")],
            "Key Numbers": [
                ("rule", 0.7, 2.75, 3.6443333333333334, 2.5, "accent1"),
                ("rule", 4.844333333333334, 2.75, 3.6443333333333334, 2.5, "accent1"),
                ("rule", 8.988666666666667, 2.75, 3.6443333333333334, 2.5, "accent1"),
            ],
            "Three Columns": [
                ("rect", 0.7, 2.1, 3.6443333333333334, 3.9999999999999996, "bg2"),
                ("rect", 0.7, 2.1, 3.6443333333333334, 0.07, "accent1"),
                ("rect", 4.844333333333334, 2.1, 3.6443333333333334, 3.9999999999999996, "bg2"),
                ("rect", 4.844333333333334, 2.1, 3.6443333333333334, 0.07, "accent1"),
                ("rect", 8.988666666666667, 2.1, 3.6443333333333334, 3.9999999999999996, "bg2"),
                ("rect", 8.988666666666667, 2.1, 3.6443333333333334, 0.07, "accent1"),
            ],
            "Comparison": [
                ("rect", 0.7, 2.1, 5.7165, 3.9999999999999996, "bg2"),
                ("rect", 0.7, 2.1, 5.7165, 0.07, "accent1"),
                ("rect", 6.9165, 2.1, 5.7165, 3.9999999999999996, "bg2"),
                ("rect", 6.9165, 2.1, 5.7165, 0.07, "accent1"),
            ],
        },
        "overrides": {
            "Title": {
                "bg": "accent1",
                "text": {"cover-title": "bg1", "subtitle": "bg1"},
                "boxes": {0: (0.7, 1.3, 9.6, 3.4), 1: (0.7, 5.35, 9.6, 1.6)},
            },
            "Closing": {
                "bg": "accent1",
                "text": {"closing-title": "bg1", "closing-body": "bg1"},
                "boxes": {0: (0.7, 1.3, 9.6, 3.4), 1: (0.7, 5.35, 9.6, 1.7)},
            },
            "Section": {
                "bg": "accent1",
                "text": {"section-title": "bg1", "section-label": "bg1"},
                "boxes": {1: (0.7, 2.3, 11.9, 0.85), 0: (0.7, 3.65, 11.9, 2.6)},
            },
            "Appendix": {
                "bg": "tx1",
                "boxes": {1: (0.7, 2.3, 11.9, 0.85), 0: (0.7, 3.65, 11.9, 2.6)},
                "text": {"appendix-title": "bg1", "appendix-label": "bg1"},
            },
            "Statement": {
                "boxes": {0: (0.7, 1.1, 10.6, 3.3), 1: (0.7, 4.95, 10.6, 0.9)},
                "bg": "accent1",
                "text": {"statement": "bg1", "statement-source": "bg1"},
            },
            "Agenda": {"boxes": {1: (0.7, 1.95, 9.5464, 4.6)}},
            "Key Numbers": {
                "boxes": {
                    1: (0.7, 2.9, 3.6443333333333334, 1.3),
                    3: (4.844333333333334, 2.9, 3.6443333333333334, 1.3),
                    5: (8.988666666666667, 2.9, 3.6443333333333334, 1.3),
                    2: (0.7, 4.25, 3.6443333333333334, 2.2),
                    4: (4.844333333333334, 4.25, 3.6443333333333334, 2.2),
                    6: (8.988666666666667, 4.25, 3.6443333333333334, 2.2),
                }
            },
            "Big Number": {"boxes": {1: (0.7, 2.1, 11.933, 2.5), 2: (0.7, 4.85, 8.3531, 1.65)}},
            "Three Columns": {
                "boxes": {
                    1: (1.0, 2.22, 3.0443333333333333, 0.9),
                    3: (5.144333333333334, 2.22, 3.0443333333333333, 0.9),
                    5: (9.288666666666668, 2.22, 3.0443333333333333, 0.9),
                    2: (1.0, 3.25, 3.0443333333333333, 2.9),
                    4: (5.144333333333334, 3.25, 3.0443333333333333, 2.9),
                    6: (9.288666666666668, 3.25, 3.0443333333333333, 2.9),
                }
            },
            "Comparison": {
                "boxes": {
                    1: (1.0, 2.22, 5.1165, 0.9),
                    2: (1.0, 3.25, 5.1165, 2.9),
                    3: (7.2165, 2.22, 5.1165, 0.9),
                    4: (7.2165, 3.25, 5.1165, 2.9),
                }
            },
        },
        "chart": {"legend": 18, "label": 18, "line_pt": 3.5, "grid_mix": 0.12, "gap": 55},
        "table": {"style": "fill", "band": True},
    },
    "minimal": {
        "label": "Minimal",
        "for": "Talks with one idea per slide: keynotes, pitches, lightning talks",
        "look": "White, very large black type, black section slides, one small red square as the only mark",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "111111",
            "lt1": "FFFFFF",
            "dk2": "3A3A3A",
            "lt2": "F3F3F1",
            "accents": ["C8321A", "2B2B2B", "8A8A8A", "1F5FA8", "0A8F6A", "9A7A00"],
            "hlink": "1F5FA8",
            "folHlink": "7A3E8E",
        },
        "rule": "D9D9D6",
        "geometry": {
            "M": 0.95,
            "gutter": 0.6,
            "top": 0.7,
            "title_h": 1.35,
            "body_y": 2.4,
            "body_bottom": 6.5,
            "head_h": 0.9,
            "caption_h": 0.78,
            "fig_y": 2.15,
            "fig_bottom": 6.72,
        },
        "type": {
            "body": 28,
            "body2": 22,
            "title": {"sz": 40, "anchor": "t", "ln": 92},
            "text": {"bucolor": "tx2"},
            "cover-title": {"sz": 72, "ln": 90},
            "subtitle": {"sz": 24},
            "section-title": {"sz": 64, "ln": 92},
            "section-label": {"color": "tx2"},
            "closing-title": {"sz": 64, "ln": 92},
            "statement": {"sz": 60, "ln": 98, "anchor": "b"},
            "number": {"sz": 170, "color": "tx1"},
            "key-number": {"sz": 60, "color": "tx1"},
            "key-label": {"sz": 22},
            "agenda": {"sz": 32, "bucolor": "tx2", "before": 24, "anchor": "ctr"},
            "caption": {"sz": 20},
            "note": {"sz": 20},
            "references": {"sz": 18},
            "picture-caption": {"sz": 18},
            "takeaways": {"sz": 26, "panel": None, "ins": (0.1, 0.05, 0.1, 0.05)},
            "col-heading": {"sz": 24},
            "col-body": {"sz": 24},
        },
        "bullets": ("–", "–"),
        "title_rule": None,
        "foot_rule": None,
        "decor": {
            "Title": [("rect", 0.95, 4.98, 0.3, 0.3, "accent1")],
            "Closing": [("rect", 0.95, 4.58, 0.3, 0.3, "accent1")],
            "Section": [("rect", 0.95, 3.32, 0.3, 0.3, "accent1")],
            "Statement": [("rect", 0.95, 5.02, 0.3, 0.3, "accent1")],
            "Appendix": [("rect", 0.95, 3.32, 0.3, 0.3, "tx2")],
        },
        "overrides": {
            "Title and Content": {"roles": {"body": {"bucolor": "tx2"}}},
            "Two Content": {"roles": {"body": {"bucolor": "tx2"}}},
            "Comparison": {
                "roles": {"body": {"bucolor": "tx2"}, "heading": {"anchor": "t"}},
                "boxes": {
                    1: (0.95, 2.4, 5.4165, 0.8),
                    2: (0.95, 3.15, 5.4165, 3.35),
                    3: (6.9665, 2.4, 5.4165, 0.8),
                    4: (6.9665, 3.15, 5.4165, 3.35),
                },
            },
            "Three Columns": {
                "roles": {"col-heading": {"anchor": "t"}},
                "boxes": {
                    1: (0.95, 2.75, 3.411, 0.8),
                    3: (4.961, 2.75, 3.411, 0.8),
                    5: (8.972, 2.75, 3.411, 0.8),
                    2: (0.95, 3.6, 3.411, 2.9),
                    4: (4.961, 3.6, 3.411, 2.9),
                    6: (8.972, 3.6, 3.411, 2.9),
                },
            },
            "Title": {"boxes": {0: (0.95, 1.1, 11.4, 3.6), 1: (0.95, 5.55, 11.4, 1.3)}},
            "Closing": {"boxes": {0: (0.95, 1.1, 11.4, 3.2), 1: (0.95, 5.15, 11.4, 1.8)}},
            "Section": {
                "bg": "tx1",
                "text": {"section-title": "bg1", "section-label": "bg1"},
                "boxes": {1: (0.95, 2.3, 11.4, 0.8), 0: (0.95, 3.85, 11.4, 2.8)},
            },
            "Statement": {"boxes": {0: (0.95, 0.9, 11.0, 3.9), 1: (0.95, 5.55, 11.0, 0.9)}},
            "Appendix": {"bg": "bg2", "boxes": {1: (0.95, 2.3, 11.4, 0.8), 0: (0.95, 3.85, 11.4, 2.8)}},
            "Big Number": {"boxes": {1: (0.95, 2.1, 11.4, 2.75), 2: (0.95, 5.0, 8.5, 1.5)}},
            "Key Numbers": {
                "boxes": {
                    1: (0.95, 2.9, 3.411, 1.5),
                    3: (4.961, 2.9, 3.411, 1.5),
                    5: (8.972, 2.9, 3.411, 1.5),
                    2: (0.95, 4.6, 3.411, 1.85),
                    4: (4.961, 4.6, 3.411, 1.85),
                    6: (8.972, 4.6, 3.411, 1.85),
                }
            },
        },
        "chart": {
            "grid": True,
            "legend_pos": "t",
            "label": 18,
            "line_pt": 3.5,
            "axis_mix": 0.35,
            "gap": 70,
            "grid_mix": 0.1,
        },
        "table": {"style": "rule"},
        "steps": {"marker": "rect", "line_pt": 1.0},
    },
    "dark": {
        "label": "Dark",
        "for": "Keynotes and talks in large, dim rooms, on a bright screen",
        "look": "Charcoal page, white type, a short light-blue bar over each title, lighter charcoal dividers and "
        "panels",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": True,
        "colors": {
            "dk1": "1C2026",
            "lt1": "F5F6F8",
            "dk2": "2A3038",
            "lt2": "C9CED6",
            "accents": ["6CB0F0", "F5A524", "7ED9B6", "E0508A", "B9A2FF", "A8A29A"],
            "hlink": "6CB0F0",
            "folHlink": "B9A2FF",
        },
        "rule": "3A414B",
        "geometry": {"top": 0.62, "title_h": 1.1, "body_y": 1.95, "fig_y": 1.85, "fig_bottom": 6.72},
        "type": {
            "body": 24,
            "body2": 20,
            "title": {"anchor": "t"},
            "cover-title": {"sz": 60},
            "section-title": {"sz": 48},
            "statement": {"sz": 46, "color": "accent1", "anchor": "b"},
            "references": {"sz": 18},
            "agenda": {"sz": 30, "before": 24},
            "key-number": {"sz": 66},
            "key-label": {"sz": 24},
            "col-body": {"sz": 24},
            "number": {"sz": 130},
            "picture-title": {"sz": 28},
            "picture-caption": {"sz": 18},
        },
        "bullets": ("•", "–"),
        "title_rule": None,
        "foot_rule": (0.75, "#3A414B"),
        "col_rule": (1.25, "#4A525E"),
        "decor": {
            "content": [("rect", 0.7, 0.38, 0.85, 0.07, "accent1")],
            "Title": [("rect", 0.7, 4.95, 1.4, 0.09, "accent1")],
            "Closing": [("rect", 0.7, 4.95, 1.4, 0.09, "accent1")],
            "Section": [("rect", 0, 0, 0.3, 7.5, "accent1")],
            "Appendix": [("rect", 0, 0, 0.3, 7.5, "#566070")],
            "Statement": [("rect", 0.7, 4.66, 1.4, 0.09, "tx2")],
        },
        "overrides": {
            "Title": {"boxes": {0: (0.7, 1.2, 11.2, 3.5), 1: (0.7, 5.35, 11.2, 1.6)}},
            "Closing": {"boxes": {0: (0.7, 1.2, 11.2, 3.5), 1: (0.7, 5.35, 11.2, 1.7)}},
            "Section": {"bg": "bg2", "boxes": {1: (1.0, 2.6, 11.6, 0.75), 0: (1.0, 3.55, 11.6, 2.4)}},
            "Appendix": {"bg": "bg2", "boxes": {1: (1.0, 2.6, 11.6, 0.75), 0: (1.0, 3.55, 11.6, 2.4)}},
            "Key Numbers": {
                "boxes": {
                    1: (0.7, 2.45, 3.644, 1.55),
                    3: (4.844, 2.45, 3.644, 1.55),
                    5: (8.989, 2.45, 3.644, 1.55),
                    2: (0.7, 4.3, 3.644, 2.2),
                    4: (4.844, 4.3, 3.644, 2.2),
                    6: (8.989, 4.3, 3.644, 2.2),
                }
            },
            "Three Columns": {
                "boxes": {
                    1: (0.7, 2.25, 3.644, 0.9),
                    3: (4.844, 2.25, 3.644, 0.9),
                    5: (8.989, 2.25, 3.644, 0.9),
                    2: (0.7, 3.45, 3.644, 3.05),
                    4: (4.844, 3.45, 3.644, 3.05),
                    6: (8.989, 3.45, 3.644, 3.05),
                }
            },
            "Statement": {"boxes": {0: (0.7, 1.2, 10.6, 3.3), 1: (0.7, 4.95, 10.6, 0.9)}},
            "Timeline": {"boxes": {1: (0.7, 2.3, 11.933, 3.4), 2: (0.7, 5.8, 11.933, 0.72)}},
        },
        "chart": {"line_pt": 3.5},
    },
    "contrast": {
        "label": "Contrast",
        "for": "Talks on a weak projector, in a bright room or on a shared screen, and for viewers with low vision",
        "look": "Pure black on white, heavy black rules, large type, square bullets; black title, section and "
        "closing slides with a yellow bar",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "000000",
            "lt1": "FFFFFF",
            "dk2": "000000",
            "lt2": "FFFFFF",
            "accents": ["0033A0", "C2410C", "000000", "0E7490", "831843", "5B4A00"],
            "hlink": "0033A0",
            "folHlink": "831843",
        },
        "rule": "000000",
        "geometry": {
            "top": 0.4,
            "title_h": 1.2,
            "body_y": 2.05,
            "body_bottom": 6.5,
            "foot_y": 6.9,
            "foot_h": 0.36,
            "caption_h": 0.8,
            "head_h": 1.0,
            "fig_y": 1.92,
            "fig_bottom": 6.7,
        },
        "type": {
            "body": 28,
            "body2": 24,
            "title": {"sz": 36},
            "cover-title": {"sz": 60},
            "subtitle": {"sz": 26},
            "section-title": {"sz": 54},
            "section-label": {"sz": 24, "color": "tx1"},
            "closing-title": {"sz": 48},
            "closing-body": {"sz": 26},
            "caption": {"sz": 20, "color": "tx1"},
            "note": {"sz": 20},
            "references": {"sz": 20},
            "statement": {"sz": 50, "anchor": "b"},
            "key-label": {"sz": 24},
            "col-body": {"sz": 24},
            "takeaways": {"sz": 26, "b": True, "panel": None, "ins": (0.35, 0.1, 0.1, 0.1)},
            "agenda": {"sz": 32, "b": True},
            "picture-title": {"sz": 30},
            "picture-caption": {"sz": 20},
            "key-number": {"sz": 64},
            "number": {"sz": 140},
            "statement-source": {"sz": 24, "color": "tx1"},
        },
        "footer": {"sz": 14, "color": "tx1"},
        "bullets": ("■", "–"),
        "title_rule": (4.5, "tx1"),
        "foot_rule": (1.5, "tx1"),
        "col_rule": (3.0, "tx1"),
        "decor": {
            "Title": [("rect", 0.7, 4.95, 2.2, 0.16, "#FFD400")],
            "Closing": [("rect", 0.7, 4.95, 2.2, 0.16, "#FFD400")],
            "Section": [("rect", 0.7, 3.37, 2.2, 0.16, "#FFD400")],
            "Statement": [("rect", 0.7, 2.3, 0.16, 3.1, "tx1")],
            "Appendix": [("rect", 0.7, 3.37, 2.2, 0.16, "bg1")],
            "Figure and Takeaways": [("vrule", 8.48, 1.92, 3, 4.78, "tx1")],
        },
        "overrides": {
            "Title": {
                "bg": "tx1",
                "text": {"cover-title": "bg1", "subtitle": "bg1"},
                "boxes": {0: (0.7, 1.1, 11.6, 3.6), 1: (0.7, 5.4, 11.6, 1.6)},
            },
            "Closing": {
                "bg": "tx1",
                "text": {"closing-title": "bg1", "closing-body": "bg1"},
                "boxes": {0: (0.7, 1.1, 11.6, 3.6), 1: (0.7, 5.4, 11.6, 1.7)},
            },
            "Section": {
                "bg": "tx1",
                "text": {"section-title": "bg1", "section-label": "#FFD400"},
                "boxes": {1: (0.7, 2.25, 11.9, 0.9), 0: (0.7, 3.8, 11.9, 2.6)},
            },
            "Appendix": {
                "bg": "tx1",
                "text": {"appendix-title": "bg1", "appendix-label": "bg1"},
                "boxes": {1: (0.7, 2.25, 11.9, 0.9), 0: (0.7, 3.8, 11.9, 2.6)},
            },
            "Statement": {"boxes": {0: (1.2, 1.2, 10.6, 3.3), 1: (1.2, 4.75, 10.6, 0.9)}},
            "Key Numbers": {
                "boxes": {
                    1: (0.7, 2.5, 3.644, 1.6),
                    3: (4.844, 2.5, 3.644, 1.6),
                    5: (8.989, 2.5, 3.644, 1.6),
                    2: (0.7, 4.45, 3.644, 2.05),
                    4: (4.844, 4.45, 3.644, 2.05),
                    6: (8.989, 4.45, 3.644, 2.05),
                }
            },
            "Three Columns": {
                "boxes": {
                    1: (0.7, 2.45, 3.644, 1.0),
                    3: (4.844, 2.45, 3.644, 1.0),
                    5: (8.989, 2.45, 3.644, 1.0),
                    2: (0.7, 3.8, 3.644, 2.7),
                    4: (4.844, 3.8, 3.644, 2.7),
                    6: (8.989, 3.8, 3.644, 2.7),
                }
            },
            "Timeline": {"boxes": {1: (0.7, 2.35, 11.933, 3.35), 2: (0.7, 5.7, 11.933, 0.8)}},
        },
        "chart": {
            "line_pt": 6.0,
            "grid": False,
            "value_axis_line": True,
            "ticks": True,
            "tick": 20,
            "label": 20,
            "legend": 20,
            "axis_title": 20,
            "axis_mix": 1.0,
            "axis_pt": 2.25,
            "marker": 14,
            "gap": 50,
        },
        "table": {"style": "rule", "rule_pt": 2.0, "size": 22},
        "steps": {"marker": "rect", "line_pt": 3.0},
    },
}
# More chart colours the theme maker may choose from when a custom accent clashes.
EXTRA_LIGHT = ["0072B2", "CC6677", "117733", "882255", "44AA99", "6B7280"]
EXTRA_DARK = ["F2A65A", "6FD3AE", "EE85AE", "A9B0BA", "FFD166", "4FC3F7", "C4E17F"]
BASE = "academic"  # what `make` starts from when no --base is given
# Which sample story shows a theme best.
STORY = {"academic": "research", "classic": "research", "journal": "research", "editorial": "research",
         "business": "general", "dark": "general", "minimal": "general", "contrast": "general"}

# --------------------------------------------------------------------------
# Colour: resolution through the colour map, WCAG contrast, CVD distinctness
# --------------------------------------------------------------------------

def clr_map(spec):
    if spec["dark"]:
        return {"bg1": "dk1", "tx1": "lt1", "bg2": "dk2", "tx2": "lt2"}
    return {"bg1": "lt1", "tx1": "dk1", "bg2": "lt2", "tx2": "dk2"}


def resolve(spec, name: str) -> str:
    """Scheme name (after the colour map) or '#RRGGBB' -> 'RRGGBB'."""
    if name.startswith("#"):
        return name[1:].upper()
    c = spec["colors"]
    name = clr_map(spec).get(name, name)
    if name.startswith("accent"):
        return c["accents"][int(name[6:]) - 1]
    return c[name]


def _lin(v: float) -> float:
    v /= 255
    return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4


def _rgb(h: str):
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def luminance(h: str) -> float:
    r, g, b = (_lin(x) for x in _rgb(h))
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a: str, b: str) -> float:
    hi, lo = sorted((luminance(a), luminance(b)), reverse=True)
    return (hi + 0.05) / (lo + 0.05)


# Machado et al. (2009) full-severity simulation matrices, linear RGB.
_CVD = {
    "deuteranopia": ((0.367322, 0.860646, -0.227968), (0.280085, 0.672501, 0.047413), (-0.011820, 0.042940, 0.968881)),
    "protanopia": ((0.152286, 1.052583, -0.204868), (0.114503, 0.786281, 0.099216), (-0.003882, -0.048116, 1.051998)),
    "tritanopia": ((1.255528, -0.076749, -0.178779), (-0.078411, 0.930809, 0.147602), (0.004733, 0.691367, 0.303900)),
}


def _lab_from_linear(r, g, b):
    x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047
    y = 0.2126 * r + 0.7152 * g + 0.0722 * b
    z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883
    f = lambda t: t ** (1 / 3) if t > 0.008856 else 7.787 * t + 16 / 116  # noqa: E731
    return 116 * f(y) - 16, 500 * (f(x) - f(y)), 200 * (f(y) - f(z))


def _lab(h: str, cvd: str | None):
    lin = [_lin(v) for v in _rgb(h)]
    if cvd:
        m = _CVD[cvd]
        lin = [min(max(sum(m[i][j] * lin[j] for j in range(3)), 0.0), 1.0) for i in range(3)]
    return _lab_from_linear(*lin)


def min_delta_e(colors, cvd=None):
    labs = [_lab(c, cvd) for c in colors]
    return min(math.dist(a, b) for a, b in itertools.combinations(labs, 2))


class ThemeError(ValueError):
    pass


def check_colors(name, spec):
    """Check every text/background pair the theme defines. Returns (rows, cvd) or raises ThemeError."""
    rows = []

    def need(label, fg, bg, floor):
        ratio = contrast(resolve(spec, fg), resolve(spec, bg))
        rows.append((label, fg, bg, round(ratio, 2), floor))
        if ratio < floor:
            raise ThemeError(f"{name}: {label} ({resolve(spec, fg)}) on {bg} ({resolve(spec, bg)}) "
                             f"has contrast {ratio:.2f}, needs {floor}")

    for bg in ("bg1", "bg2"):
        need("title", "tx1", bg, 4.5)
        need("body", "tx2", bg, 4.5)
        need("accent as text", "accent1", bg, 4.5)
        need("hyperlink", "#" + spec["colors"]["hlink"], bg, 4.5)
        need("followed hyperlink", "#" + spec["colors"]["folHlink"], bg, 4.5)
        for i in range(1, 7):  # chart marks: WCAG 1.4.11 non-text contrast
            need(f"chart colour {i}", f"accent{i}", bg, 3.0)
    # Every placeholder of every layout, on what is behind it: its own panel,
    # else the layout's background. Text never relies on a decor shape for its
    # contrast (check_deck reads a text against its own fill or the page).
    for layout, _, footed, phs in layouts(spec):
        page = spec.get("overrides", {}).get(layout, {}).get("bg", "bg1")
        for _, _, _, role, _ in phs:
            s = role_style(spec, role, layout)
            panel = s.get("panel")
            need(f"{layout} {role}", s["color"], panel if isinstance(panel, str) else page, 4.5)
        if footed:
            need(f"{layout} footer", small_style(spec)["color"], page, 4.5)
    acc = spec["colors"]["accents"]
    cvd = {"normal (6)": min_delta_e(acc)}
    if cvd["normal (6)"] < 20:
        raise ThemeError(f"{name}: two chart colours are too alike; pick more distinct --chart-colors")
    for kind in _CVD:
        cvd[f"{kind} (first 4)"] = min_delta_e(acc[:4], kind)
        cvd[f"{kind} (6)"] = min_delta_e(acc, kind)
        if cvd[f"{kind} (first 4)"] < 12 or cvd[f"{kind} (6)"] < 2.5:
            raise ThemeError(f"{name}: chart colours look alike under {kind}; "
                             "pick more distinct --chart-colors (vary lightness, not only hue)")
    return rows, cvd

# --------------------------------------------------------------------------
# XML pieces
# --------------------------------------------------------------------------

EMU = 914400
NS_A = "http://schemas.openxmlformats.org/drawingml/2006/main"
NS_P = "http://schemas.openxmlformats.org/presentationml/2006/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NSDECL = f'xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"'


def emu(inches: float) -> int:
    return int(round(inches * EMU))


def fill(name: str) -> str:
    if name.startswith("#"):
        return f'<a:solidFill><a:srgbClr val="{name[1:].upper()}"/></a:solidFill>'
    return f'<a:solidFill><a:schemeClr val="{name}"/></a:solidFill>'


def xfrm(x, y, w, h) -> str:
    return f'<a:xfrm><a:off x="{emu(x)}" y="{emu(y)}"/><a:ext cx="{emu(w)}" cy="{emu(h)}"/></a:xfrm>'


def rpr(sz=None, b=None, i=None, cap=None, spc=None, color=None, font=None, tag="a:defRPr") -> str:
    attrs = []
    if sz is not None:
        attrs.append(f'sz="{int(round(sz * 100))}"')
    if b is not None:
        attrs.append(f'b="{1 if b else 0}"')
    if i is not None:
        attrs.append(f'i="{1 if i else 0}"')
    if cap:
        attrs.append('cap="all"')
    if spc:
        attrs.append(f'spc="{int(spc)}"')
    inner = fill(color) if color else ""
    if font:
        f = "+mj" if font == "major" else "+mn"
        inner += f'<a:latin typeface="{f}-lt"/><a:ea typeface="{f}-ea"/><a:cs typeface="{f}-cs"/>'
    return f'<{tag} {" ".join(attrs)}>{inner}</{tag}>'


def ppr(lvl=1, algn="l", marL=0, indent=0, ln=None, before=None, after=None, bullet=None,
        bucolor=None, num=False, rp="") -> str:
    """lvlNpPr with children in schema order."""
    kids = ""
    if ln:
        kids += f'<a:lnSpc><a:spcPct val="{int(ln * 1000)}"/></a:lnSpc>'
    if before is not None:
        kids += f'<a:spcBef><a:spcPts val="{int(before * 100)}"/></a:spcBef>'
    if after is not None:
        kids += f'<a:spcAft><a:spcPts val="{int(after * 100)}"/></a:spcAft>'
    if bullet or num:
        if bucolor:
            kids += f'<a:buClr>{fill(bucolor)[len("<a:solidFill>"):-len("</a:solidFill>")]}</a:buClr>'
        kids += '<a:buSzPct val="100000"/>'
        if num:
            kids += '<a:buFont typeface="+mj-lt"/><a:buAutoNum type="arabicPeriod"/>'
        else:
            kids += f'<a:buFont typeface="Arial"/><a:buChar char="{escape(bullet)}"/>'
    else:
        kids += "<a:buNone/>"
    kids += rp
    return (f'<a:lvl{lvl}pPr marL="{emu(marL)}" indent="{emu(indent)}" algn="{algn}" '
            f'defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1">{kids}</a:lvl{lvl}pPr>')


def levels(spec, s) -> str:
    """The paragraph levels of one role's style, as the children of a lstStyle or bodyStyle."""
    b1, b2 = spec["bullets"]

    def run(sz):
        return rpr(sz=sz, b=s.get("b"), i=s.get("i"), cap=s.get("cap"), spc=s.get("spc"), color=s["color"],
                   font=s["font"])

    sz, ln = s["sz"], s["ln"]
    if s.get("bullets"):
        sz2 = s.get("sz2", max(14, sz - 4))
        hang = round(sz * 0.014, 2)  # the bullet's hanging indent grows with the type
        out = ppr(1, marL=hang, indent=-hang, ln=ln, before=round(sz * 0.55), bullet=b1,
                  bucolor=s.get("bucolor", "accent1"), rp=run(sz))
        for lvl in range(2, 6):
            small = sz2 if lvl == 2 else max(14, sz2 - 2)
            out += ppr(lvl, marL=hang * lvl, indent=-hang * 0.9, ln=ln, before=round(sz2 * 0.3), bullet=b2,
                       bucolor=s.get("bucolor2", "tx2"), rp=run(small))
        return out
    if s.get("num"):
        hang = round(sz * 0.026, 2)
        one = ppr(1, marL=hang, indent=-hang, ln=ln, before=s.get("before", 0), num=True,
                  bucolor=s.get("bucolor", "accent1"), rp=run(sz))
        return one + "".join(ppr(lvl, marL=hang, indent=0, ln=ln, before=4, rp=run(max(14, sz - 8)))
                             for lvl in range(2, 6))
    hang = s.get("hang", 0)
    return "".join(ppr(lvl, algn=s["algn"], marL=hang, indent=-hang, ln=ln, before=s.get("before", 0), rp=run(sz))
                   for lvl in range(1, 6))


def lst_style(spec, role, layout):
    return f"<a:lstStyle>{levels(spec, role_style(spec, role, layout))}</a:lstStyle>"


def ph_shape(spec, layout_name, sid, idx, ph_type, name, role, box):
    s = role_style(spec, role, layout_name)
    attrs = []
    if ph_type:
        attrs.append(f'type="{ph_type}"')
    if idx:
        attrs.append(f'idx="{idx}"')
    attrs.append('hasCustomPrompt="1"')
    prompt = PROMPT[role]
    if isinstance(prompt, list):
        lvl = bool(s.get("bullets"))
        paras = "".join(
            f'<a:p><a:pPr lvl="{n if lvl else 0}"/><a:r><a:rPr lang="en-US"/><a:t>{escape(p)}</a:t></a:r></a:p>'
            for n, p in enumerate(prompt))
    else:
        paras = f'<a:p><a:r><a:rPr lang="en-US"/><a:t>{escape(prompt)}</a:t></a:r></a:p>'
    li, ti, ri, bi = (emu(v) for v in s.get("ins", (0, 0, 0, 0)))
    # A panel is the placeholder's own fill (or outline), not a shape behind it:
    # it goes when the placeholder is left empty, moves with it, and check_deck
    # reads the text against it.
    panel = s.get("panel")
    paint = ""
    if isinstance(panel, str):
        paint = f'<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{fill(panel)}'
    elif panel:
        paint = (f'<a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/><a:ln w="{int(panel[2] * 12700)}">'
                 f'{fill(panel[1])}<a:miter lim="800000"/></a:ln>')
    # No autofit, on purpose: LibreOffice shrinks autofit text when it draws and
    # PowerPoint only when someone types, so a picture would hide what PowerPoint
    # shows. Text that does not fit stays its size and is seen (and reported).
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{escape(name)}"/>'
            f'<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph {" ".join(attrs)}/></p:nvPr></p:nvSpPr>'
            f'<p:spPr>{xfrm(*box)}{paint}</p:spPr>'
            f'<p:txBody><a:bodyPr vert="horz" wrap="square" lIns="{li}" tIns="{ti}" rIns="{ri}" bIns="{bi}" '
            f'rtlCol="0" anchor="{s["anchor"]}"><a:noAutofit/></a:bodyPr>{lst_style(spec, role, layout_name)}'
            f'{paras}</p:txBody></p:sp>')


def small_style(spec):
    f = spec.get("footer", {})
    return {"sz": f.get("sz", 12), "color": f.get("color", "tx2"),
            "font": f.get("font", spec["type"].get("sldnum_font", "minor"))}


def sldnum_box(spec):
    g = geometry(spec)
    return (SLIDE_W - g["M"] - 1.0, g["foot_y"], 1.0, g["foot_h"])


def footer_box(spec):
    """The footer's box, moved right of a logo when the theme has one."""
    g = geometry(spec)
    x, y, w, h = g["M"], g["foot_y"], 8.5, g["foot_h"]
    logo = spec.get("logo")
    if logo:
        shift = logo["w"] + 0.25
        x, w = x + shift, w - shift
    return (x, y, w, h)


def sldnum_shape(spec, sid, idx, master=False):
    s = small_style(spec)
    lst = (f"<a:lstStyle>{ppr(1, algn='r', rp=rpr(sz=s['sz'], color=s['color'], font=s['font']))}</a:lstStyle>"
           if master else "<a:lstStyle/>")
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="Slide Number"/>'
            f'<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldNum" sz="quarter" idx="{idx}"/>'
            f'</p:nvPr></p:nvSpPr><p:spPr>{xfrm(*sldnum_box(spec))}</p:spPr>'
            f'<p:txBody><a:bodyPr vert="horz" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="ctr"/>{lst}'
            f'<a:p><a:fld id="{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}" type="slidenum"><a:rPr lang="en-US"/>'
            f'<a:t>‹#›</a:t></a:fld><a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>')


def footer_shape(spec, sid, idx, master=False):
    s = small_style(spec)
    lst = (f"<a:lstStyle>{ppr(1, rp=rpr(sz=s['sz'], color=s['color'], font=s['font']))}</a:lstStyle>"
           if master else "<a:lstStyle/>")
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="Footer"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>'
            f'<p:nvPr><p:ph type="ftr" sz="quarter" idx="{idx}"/></p:nvPr></p:nvSpPr>'
            f'<p:spPr>{xfrm(*footer_box(spec))}</p:spPr>'
            f'<p:txBody><a:bodyPr vert="horz" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="ctr"/>{lst}'
            f'<a:p><a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>')


_EMPTY_TEXT = ('<p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p>'
               '</p:txBody>')


def decor_box(item):
    """A decor item's box in inches: rules give their thickness in points."""
    kind, x, y, w, h = item[:5]
    if kind == "rule":
        h = h / 72.0
    elif kind == "vrule":
        w = w / 72.0
    return x, y, w, h


def decor_shape(sid, item):
    """One shape drawn behind a layout's placeholders.

    ("rect" | "oval", x, y, w, h, colour)      a filled shape
    ("rule", x, y, w, points, colour)          a horizontal rule
    ("vrule", x, y, points, h, colour)         a vertical rule
    ("frame", x, y, w, h, colour, points)      an outline, no fill
    ("text", x, y, w, h, colour, text, style)  fixed text (a quotation mark); style: sz, font, b, i, algn
    """
    kind, colour = item[0], item[5]
    box = decor_box(item)
    name = {"rect": "Band", "rule": "Rule", "vrule": "Rule", "oval": "Dot", "frame": "Frame", "text": "Mark"}[kind]
    head = (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{name} {sid}"/><p:cNvSpPr/><p:nvPr userDrawn="1"/>'
            f'</p:nvSpPr><p:spPr>{xfrm(*box)}<a:prstGeom prst="{"ellipse" if kind == "oval" else "rect"}">'
            f'<a:avLst/></a:prstGeom>')
    if kind == "frame":
        return (f'{head}<a:noFill/><a:ln w="{int(item[6] * 12700)}">{fill(colour)}<a:miter lim="800000"/></a:ln>'
                f'</p:spPr>{_EMPTY_TEXT}</p:sp>')
    if kind == "text":
        text, st = item[6], (item[7] if len(item) > 7 else {})
        run = rpr(sz=st.get("sz", 96), b=st.get("b", False), i=st.get("i"), color=colour,
                  font=st.get("font", "major"), tag="a:rPr").replace("<a:rPr ", '<a:rPr lang="en-US" ')
        return (f'{head}<a:noFill/><a:ln><a:noFill/></a:ln></p:spPr><p:txBody><a:bodyPr vert="horz" wrap="none" '
                f'lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="t"><a:noAutofit/></a:bodyPr><a:lstStyle/>'
                f'<a:p><a:pPr algn="{st.get("algn", "l")}"><a:lnSpc><a:spcPct val="80000"/></a:lnSpc></a:pPr>'
                f'<a:r>{run}<a:t>{escape(text)}</a:t></a:r></a:p></p:txBody></p:sp>')
    return f'{head}{fill(colour)}<a:ln><a:noFill/></a:ln></p:spPr>{_EMPTY_TEXT}</p:sp>'


def bg_xml(colour):
    return f"<p:bg><p:bgPr>{fill(colour)}<a:effectLst/></p:bgPr></p:bg>"


TREE_HEAD = ('<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr>'
             '<a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/>'
             '</a:xfrm></p:grpSpPr>')


def decor_items(spec, name, footed, phs):
    """Everything drawn behind one layout's placeholders, back to front."""
    g = geometry(spec)
    d = spec.get("decor", {})
    items = list(d.get("all", []))
    has_title = any(role == "title" for _, _, _, role, _ in phs)
    if has_title and spec.get("title_rule"):
        pt, colour = spec["title_rule"][:2]
        w = spec["title_rule"][2] if len(spec["title_rule"]) > 2 else g["CW"]
        items.append(("rule", g["M"], g["rule_y"], w, pt, colour))
    if footed:
        if spec.get("foot_rule"):
            pt, colour = spec["foot_rule"]
            items.append(("rule", g["M"], g["foot_rule_y"], g["CW"], pt, colour))
        items += d.get("content", [])
    items += d.get(name, [])
    for _, _, _, role, box in phs:
        if role in ("heading", "col-heading", "key-number") and spec.get("col_rule"):
            pt, colour = spec["col_rule"]  # the heading or number sits on a rule; its text is below
            items.append(("rule", box[0], box[1] + box[3] + 0.1, box[2], pt, colour))
    return items


def layout_xml(spec, name, ltype, footed, phs):
    o = spec.get("overrides", {}).get(name, {})
    shapes, sid = [], 2
    # Decor first so placeholders (and their content) sit above it.
    for item in decor_items(spec, name, footed, phs):
        shapes.append(decor_shape(sid, item))
        sid += 1
    for idx, ph_type, ph_name, role, box in phs:
        shapes.append(ph_shape(spec, name, sid, idx, ph_type, ph_name, role, box))
        sid += 1
    if footed:
        shapes.append(footer_shape(spec, sid, 11))
        shapes.append(sldnum_shape(spec, sid + 1, 12))
    bg = bg_xml(o["bg"]) if "bg" in o else ""
    return (f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<p:sldLayout {NSDECL} type="{ltype}" preserve="1"><p:cSld name="{escape(name)}">{bg}<p:spTree>'
            f'{TREE_HEAD}{"".join(shapes)}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>'
            f'</p:sldLayout>')


def master_xml(spec, layout_id_lst):
    g = geometry(spec)
    title = role_style(spec, "title")
    title_rpr = rpr(sz=title["sz"], b=title.get("b", False), i=title.get("i"), spc=title.get("spc"),
                    color="tx1", font="major")
    title_style = f"<p:titleStyle>{ppr(1, ln=title['ln'], before=0, rp=title_rpr)}</p:titleStyle>"
    body = levels(spec, role_style(spec, "body"))
    body += "".join(ppr(lvl, marL=0.4 * lvl, indent=-0.3, ln=110, before=4, bullet=spec["bullets"][1], bucolor="tx2",
                        rp=rpr(sz=16, color="tx2", font="minor")) for lvl in range(6, 10))
    other = "".join(ppr(lvl, marL=0.5 * (lvl - 1), rp=rpr(sz=18, color="tx1", font="minor")) for lvl in range(1, 10))
    other = f'<p:otherStyle><a:defPPr><a:defRPr lang="en-US"/></a:defPPr>{other}</p:otherStyle>'
    small = small_style(spec)
    small_rpr = rpr(sz=small["sz"], color=small["color"], font=small["font"])
    title_box = (g["M"], g["top"], g["CW"], g["title_h"])
    shapes = [
        ph_shape(spec, None, 2, 0, "title", "Title Placeholder", "title", title_box),
        ph_shape(spec, None, 3, 1, "body", "Text Placeholder", "body",
                 (g["M"], g["body_y"], g["CW"], g["body_bottom"] - g["body_y"])),
        (f'<p:sp><p:nvSpPr><p:cNvPr id="4" name="Date Placeholder"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>'
         f'<p:nvPr><p:ph type="dt" sz="half" idx="2"/></p:nvPr></p:nvSpPr><p:spPr>'
         f'{xfrm(8.5, g["foot_y"], 2.6, g["foot_h"])}'
         f'</p:spPr><p:txBody><a:bodyPr vert="horz" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="ctr"/>'
         f'<a:lstStyle>{ppr(1, algn="r", rp=small_rpr)}</a:lstStyle><a:p>'
         f'<a:fld id="{{0E3A2C1B-7D55-4C5E-9C1A-3D8E2B6F4A10}}" type="datetimeFigureOut"><a:rPr lang="en-US"/>'
         f'<a:t>1/1/2027</a:t></a:fld><a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>'),
        footer_shape(spec, 5, 3, master=True),
        sldnum_shape(spec, 6, 4, master=True),
    ]
    # Custom prompts belong to layouts; the master's placeholders stay plain, as PowerPoint writes them.
    shapes = [sh.replace(' hasCustomPrompt="1"', "") for sh in shapes]
    cm = clr_map(spec)
    clrmap = (f'<p:clrMap bg1="{cm["bg1"]}" tx1="{cm["tx1"]}" bg2="{cm["bg2"]}" tx2="{cm["tx2"]}" accent1="accent1" '
              'accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" '
              'hlink="hlink" folHlink="folHlink"/>')
    return (f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
            f'<p:sldMaster {NSDECL}><p:cSld>{bg_xml("bg1")}<p:spTree>{TREE_HEAD}{"".join(shapes)}</p:spTree></p:cSld>'
            f'{clrmap}{layout_id_lst}<p:txStyles>{title_style}<p:bodyStyle>{body}</p:bodyStyle>{other}</p:txStyles>'
            f'</p:sldMaster>')


FMT_SCHEME = (
    '<a:fmtScheme name="{name}"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
    '<a:solidFill><a:schemeClr val="phClr"><a:tint val="60000"/></a:schemeClr></a:solidFill>'
    '<a:solidFill><a:schemeClr val="phClr"><a:shade val="80000"/></a:schemeClr></a:solidFill></a:fillStyleLst>'
    '<a:lnStyleLst><a:ln w="9525" cap="flat" cmpd="sng" algn="ctr"><a:solidFill><a:schemeClr val="phClr"/>'
    '</a:solidFill><a:prstDash val="solid"/><a:miter lim="800000"/></a:ln><a:ln w="19050" cap="flat" cmpd="sng" '
    'algn="ctr"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:prstDash val="solid"/><a:miter '
    'lim="800000"/></a:ln><a:ln w="28575" cap="flat" cmpd="sng" algn="ctr"><a:solidFill><a:schemeClr '
    'val="phClr"/></a:solidFill><a:prstDash val="solid"/><a:miter lim="800000"/></a:ln></a:lnStyleLst>'
    '<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle>'
    '<a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr '
    'val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"><a:tint val="95000"/></a:schemeClr>'
    '</a:solidFill><a:solidFill><a:schemeClr val="phClr"><a:shade val="90000"/></a:schemeClr></a:solidFill>'
    '</a:bgFillStyleLst></a:fmtScheme>')


def family(spec) -> str:
    """The curated theme this one is, or was made from: deck.py styles charts and tables by it."""
    return THEMES[spec["base"]]["label"] if spec.get("base") in THEMES else spec["label"]


def theme_xml(spec, original: bytes) -> bytes:
    root = etree.fromstring(original)
    a = f"{{{NS_A}}}"
    label = spec["label"]
    root.set("name", label)
    c = spec["colors"]
    scheme = root.find(f"{a}themeElements/{a}clrScheme")
    scheme.set("name", label)
    for el in list(scheme):
        scheme.remove(el)
    order = [("dk1", c["dk1"]), ("lt1", c["lt1"]), ("dk2", c["dk2"]), ("lt2", c["lt2"])]
    order += [(f"accent{i + 1}", v) for i, v in enumerate(c["accents"])]
    order += [("hlink", c["hlink"]), ("folHlink", c["folHlink"])]
    for tag, val in order:
        el = etree.SubElement(scheme, f"{a}{tag}")
        etree.SubElement(el, f"{a}srgbClr", val=val)
    fonts = root.find(f"{a}themeElements/{a}fontScheme")
    fonts.set("name", label)
    for part, face in (("majorFont", spec["fonts"]["major"]), ("minorFont", spec["fonts"]["minor"])):
        el = fonts.find(f"{a}{part}")
        for kid in list(el):
            el.remove(kid)
        etree.SubElement(el, f"{a}latin", typeface=face)
        etree.SubElement(el, f"{a}ea", typeface="")
        etree.SubElement(el, f"{a}cs", typeface="")
    fmt = root.find(f"{a}themeElements/{a}fmtScheme")
    # The format scheme's name carries the curated theme a made theme started
    # from, so deck.py can give its charts and tables that theme's style.
    new_fmt = etree.fromstring(f'<x xmlns:a="{NS_A}">{FMT_SCHEME.format(name=escape(family(spec)))}</x>')[0]
    fmt.getparent().replace(fmt, new_fmt)
    # Text on an inserted shape sits on an accent fill: light accents (a dark
    # theme's) need dark text.
    if spec["dark"]:
        for font_ref in root.iter(f"{a}fontRef"):
            clr = font_ref.find(f"{a}schemeClr")
            if clr is not None and clr.get("val") == "lt1":
                clr.set("val", "dk1")
    return etree.tostring(root, xml_declaration=True, encoding="UTF-8", standalone=True)


APP_XML = (
    '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'
    '<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" '
    'xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><TotalTime>0</TotalTime>'
    '<Words>0</Words><Application>Microsoft Office PowerPoint</Application><PresentationFormat>Widescreen'
    '</PresentationFormat><Paragraphs>0</Paragraphs><Slides>0</Slides><Notes>0</Notes><HiddenSlides>0'
    '</HiddenSlides><MMClips>0</MMClips><ScaleCrop>false</ScaleCrop><HeadingPairs><vt:vector size="2" '
    'baseType="variant"><vt:variant><vt:lpstr>Theme</vt:lpstr></vt:variant><vt:variant><vt:i4>1</vt:i4>'
    '</vt:variant></vt:vector></HeadingPairs><TitlesOfParts><vt:vector size="1" baseType="lpstr"><vt:lpstr>'
    '{label}</vt:lpstr></vt:vector></TitlesOfParts><LinksUpToDate>false</LinksUpToDate><SharedDoc>false'
    '</SharedDoc><HyperlinksChanged>false</HyperlinksChanged><AppVersion>16.0000</AppVersion></Properties>')

# --------------------------------------------------------------------------
# Template
# --------------------------------------------------------------------------

def thumbnail(spec) -> bytes | None:
    """The Title layout in miniature: its background, its shapes, a bar where the title sits."""
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        return None
    w, h = 256, 144
    s = w / SLIDE_W
    name, _, footed, phs = layouts(spec)[0]
    o = spec.get("overrides", {}).get(name, {})
    im = Image.new("RGB", (w, h), "#" + resolve(spec, o.get("bg", "bg1")))
    d = ImageDraw.Draw(im)
    panels = [("rect", *box, role_style(spec, role, name)["panel"]) for _, _, _, role, box in phs
              if isinstance(role_style(spec, role, name).get("panel"), str)]
    for item in panels + decor_items(spec, name, footed, phs):
        if item[0] in ("rect", "rule", "vrule"):
            x, y, bw, bh = decor_box(item)
            d.rectangle([int(x * s), int(y * s), int((x + bw) * s), max(int((y + bh) * s), int(y * s) + 1)],
                        fill="#" + resolve(spec, item[5]))
    st = role_style(spec, "cover-title", name)
    li, ti, ri, bi = st.get("ins", (0, 0, 0, 0))
    x, y, bw, bh = phs[0][4]
    x, y, bw, bh = x + li, y + ti, bw - li - ri, bh - ti - bi
    bar = 0.55
    top = y + bh - bar if st["anchor"] == "b" else y
    left = x + (bw - bw * 0.62) / 2 if st["algn"] == "ctr" else x
    d.rectangle([int(left * s), int(top * s), int((left + bw * 0.62) * s), int((top + bar) * s)],
                fill="#" + resolve(spec, st["color"]))
    buf = BytesIO()
    im.save(buf, "JPEG", quality=90)
    return buf.getvalue()


def _pic_xml(sid, rid, box, name="Logo"):
    return (f'<p:pic {NSDECL}><p:nvPicPr><p:cNvPr id="{sid}" name="{name}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/>'
            f'</p:cNvPicPr><p:nvPr userDrawn="1"/></p:nvPicPr><p:blipFill><a:blip r:embed="{rid}"/><a:stretch>'
            f'<a:fillRect/></a:stretch></p:blipFill><p:spPr>{xfrm(*box)}<a:prstGeom prst="rect"><a:avLst/>'
            f'</a:prstGeom></p:spPr></p:pic>')


def _add_logo(part, spec, name, footed):
    """The logo on one layout: in the footer row of content slides, larger on the title and closing slides.
    Left off slides with their own background colour (a logo is drawn for a light page)."""
    logo = spec.get("logo")
    if not logo or "bg" in spec.get("overrides", {}).get(name, {}):
        return
    g = geometry(spec)
    if footed:
        box = (g["M"], g["foot_y"] + g["foot_h"] / 2 - logo["h"] / 2, logo["w"], logo["h"])
    elif name in ("Title", "Closing"):
        scale = 2.0
        w, h = logo["w"] * scale, logo["h"] * scale
        box = (SLIDE_W - g["M"] - w, SLIDE_H - 0.5 - h, w, h)
    else:
        return
    _, rid = part.get_or_add_image_part(logo["path"])
    tree = part._element.find(f"{{{NS_P}}}cSld/{{{NS_P}}}spTree")
    tree.append(parse_xml(_pic_xml(900, rid, box)))


def build_template(spec) -> Presentation:
    prs = Presentation()
    prs.slide_width, prs.slide_height = 12192000, 6858000  # PowerPoint's Widescreen, exactly
    sld_sz = prs.part._element.find(f"{{{NS_P}}}sldSz")
    sld_sz.attrib.pop("type", None)
    master = prs.slide_masters[0]
    mpart = master.part
    theme_part = mpart.part_related_by(RT.THEME)
    theme_part._blob = theme_xml(spec, theme_part.blob)

    # python-pptx's template brings eleven layout parts: reuse them in order,
    # then add a part for each layout after the eleventh.
    lst = master._element.find(f"{{{NS_P}}}sldLayoutIdLst")
    rids = [el.get(f"{{{NS_R}}}id") for el in lst]
    rid_to_part = {r.rId: r.target_part for r in mpart.rels.values() if r.reltype == RT.SLIDE_LAYOUT}
    parts = [rid_to_part[rid] for rid in rids]
    table = layouts(spec)
    assert len(parts) == 11 <= len(table)
    for n, (name, ltype, footed, phs) in enumerate(table):
        xml = layout_xml(spec, name, ltype, footed, phs).encode()
        if n < len(parts):
            parts[n]._element = parse_xml(xml)
        else:
            part = SlideLayoutPart.load(PackURI(f"/ppt/slideLayouts/slideLayout{n + 1}.xml"), CT.PML_SLIDE_LAYOUT,
                                        prs.part.package, xml)
            part.relate_to(mpart, RT.SLIDE_MASTER)
            rids.append(mpart.relate_to(part, RT.SLIDE_LAYOUT))
            parts.append(part)
        _add_logo(parts[n], spec, name, footed)
    id_lst = "<p:sldLayoutIdLst>" + "".join(
        f'<p:sldLayoutId id="{2147483649 + n}" r:id="{rid}"/>' for n, rid in enumerate(rids)) + "</p:sldLayoutIdLst>"
    mpart._element = parse_xml(master_xml(spec, id_lst).encode())

    thumb = thumbnail(spec)
    for part in prs.part.package.iter_parts():
        if str(part.partname) == "/docProps/app.xml":
            part._blob = APP_XML.format(label=escape(spec["label"])).encode()
        elif str(part.partname) == "/docProps/thumbnail.jpeg" and thumb:
            part._blob = thumb
    cp = prs.core_properties
    cp.title, cp.author, cp.last_modified_by = f"{spec['label']} theme", "Chimaera", "Chimaera"
    # Core properties hold 255 characters at most.
    cp.subject = f"{spec['look']}. For {spec['for'][0].lower()}{spec['for'][1:]}."[:255]
    cp.revision = 1
    return prs


def verify_template(path, spec=None):
    """A template has no slides, every layout by name in order, and each layout's placeholder idx."""
    prs = Presentation(str(path))
    assert len(prs.slides) == 0, f"{path}: has slides"
    table = layouts(spec or {})
    names = [l.name for l in prs.slide_layouts]
    assert names == [l[0] for l in table], names
    assert names[:len(CONTRACT)] == list(CONTRACT), names
    for layout, (name, _, footed, phs) in zip(prs.slide_layouts, table):
        got = {(p.placeholder_format.idx) for p in layout.placeholders}
        want = {p[0] for p in phs} | ({11, 12} if footed else set())
        assert got == want, f"{name}: placeholders {got} != {want}"
        assert set(CONTRACT.get(name, ())) <= got, f"{name}: lost a placeholder older decks fill"
        sids = [int(e.get("id")) for e in layout._element.iter(f"{{{NS_P}}}cNvPr")]
        assert len(sids) == len(set(sids)), f"{name}: duplicate shape ids"
        for p in layout.placeholders:
            assert 0 <= p.left and p.left + p.width <= prs.slide_width + 1 and 0 <= p.top \
                and p.top + p.height <= prs.slide_height + 1, f"{name}: {p.name} is off the slide"


def layouts_table():
    out = []
    for name, _, footed, phs in layouts({}):
        items = [{"idx": idx, "type": ph_type or "obj", "name": ph_name, "purpose": PURPOSE[role]}
                 for idx, ph_type, ph_name, role, b in phs]
        out.append({"name": name, "footer": footed, "placeholders": items})
    return {"slide": {"width": 12192000, "height": 6858000},
            "note": "Layout names, placeholder idx and purposes are the same in every theme; where each "
                    "placeholder sits is the theme's own (see <theme>.json). Fill placeholders by idx; the footer "
                    "(idx 11) and slide number (idx 12) are set by deck.py, not listed.", "layouts": out}


def pptxgenjs(spec):
    """The theme as pptxgenjs defineSlideMaster data (pptxgenjs can't open a template)."""
    def hexc(name):
        return resolve(spec, name)

    fonts = spec["fonts"]
    masters = []
    for name, _, footed, phs in layouts(spec):
        o = spec.get("overrides", {}).get(name, {})
        objects = []
        for item in decor_items(spec, name, footed, phs):
            if item[0] in ("frame", "text"):
                continue
            x, y, w, h = decor_box(item)
            objects.append({"rect": {"x": round(x, 3), "y": round(y, 3), "w": round(w, 3), "h": round(h, 4),
                                     "fill": {"color": hexc(item[5])}}})
        for idx, ph_type, ph_name, role, (x, y, w, h) in phs:
            s = role_style(spec, role, name)
            opts = {"name": ph_name.lower().replace(" ", "-"),
                    "type": "title" if ph_type in ("title", "ctrTitle") else (
                        "pic" if ph_type in (None, "pic", "tbl") else "body"),
                    "x": round(x, 3), "y": round(y, 3), "w": round(w, 3), "h": round(h, 3),
                    "fontFace": fonts["major" if s["font"] == "major" else "minor"], "fontSize": s.get("sz", 20),
                    "color": hexc(s["color"]), "align": {"l": "left", "ctr": "center", "r": "right"}[s["algn"]],
                    "valign": {"t": "top", "b": "bottom", "ctr": "middle"}[s["anchor"]],
                    "margin": [round(v * 72) for v in s["ins"]] if "ins" in s else 0,
                    "lineSpacingMultiple": round(s["ln"] / 100, 2)}
            if isinstance(s.get("panel"), str):
                opts["fill"] = {"color": hexc(s["panel"])}
            if s.get("b"):
                opts["bold"] = True
            if s.get("i"):
                opts["italic"] = True
            if s.get("bullets"):
                opts["bullet"] = {"characterCode": format(ord(spec["bullets"][0]), "04X"),
                                  "indent": round(s["sz"] * 0.014 * 72)}
            elif s.get("num"):
                opts["bullet"] = {"type": "number"}
            prompt = PROMPT[role]
            objects.append({"placeholder": {"options": opts,
                                            "text": prompt if isinstance(prompt, str) else prompt[0]}})
        m = {"title": name, "background": {"color": hexc(o.get("bg", "bg1"))}, "objects": objects}
        if footed:
            sn = small_style(spec)
            bx = sldnum_box(spec)
            m["slideNumber"] = {"x": round(bx[0], 3), "y": round(bx[1], 3), "w": bx[2], "h": bx[3],
                                "fontFace": fonts["major" if sn["font"] == "major" else "minor"],
                                "fontSize": sn["sz"], "color": hexc(sn["color"]), "align": "right"}
        masters.append(m)
    c = spec["colors"]
    return {
        "name": spec["label"], "for": spec["for"], "look": spec["look"],
        "layout": {"name": "LAYOUT_WIDE", "width": SLIDE_W, "height": SLIDE_H},
        "fonts": {"heading": fonts["major"], "body": fonts["minor"]},
        "colors": {"background": hexc("bg1"), "panel": hexc("bg2"), "title": hexc("tx1"), "text": hexc("tx2"),
                   "accent": c["accents"][0], "accents": c["accents"], "rule": spec["rule"],
                   "hyperlink": c["hlink"]},
        **{k: spec[k] for k in ("chart", "table") if k in spec},
        "usage": "pptx.layout = 'LAYOUT_WIDE'; for (const m of theme.masters) pptx.defineSlideMaster(m); "
                 "then pptx.addSlide({ masterName: 'Title and Content' }).addText(text, { placeholder: 'body' }).",
        "masters": masters,
    }

# --------------------------------------------------------------------------
# Making a theme
# --------------------------------------------------------------------------

def _hex(value: str) -> str:
    v = value.strip().lstrip("#").upper()
    if len(v) == 3:
        v = "".join(ch * 2 for ch in v)
    if len(v) != 6 or any(ch not in "0123456789ABCDEF" for ch in v):
        raise ThemeError(f"not a colour: {value!r} (use #RRGGBB)")
    return v


def _darken(h: str, t: float) -> str:
    return "".join(f"{round(x * (1 - t)):02X}" for x in _rgb(h))


def _readable(h: str, bgs) -> str:
    """The colour, darkened (or lightened for dark pages) until it reads as text on every background."""
    dark_page = all(luminance(b) < 0.2 for b in bgs)
    for step in range(0, 21):
        t = step * 0.05
        c = h if step == 0 else ("".join(f"{round(x + (255 - x) * t):02X}" for x in _rgb(h)) if dark_page
                                 else _darken(h, t))
        if all(contrast(c, b) >= 4.5 for b in bgs):
            return c
    return h


def _mix(a: str, b: str, t: float) -> str:
    return "".join(f"{round(x + (y - x) * t):02X}" for x, y in zip(_rgb(a), _rgb(b)))


def _yes(value) -> bool | None:
    if value is None:
        return None
    if isinstance(value, bool):
        return value
    v = str(value).strip().lower()
    if v in ("yes", "y", "true", "on", "1"):
        return True
    if v in ("no", "n", "false", "off", "0"):
        return False
    raise ThemeError(f"not yes or no: {value!r}")


def _recolour_covers(spec, coloured: bool):
    """Title, section, closing, statement and appendix slides on the accent, or on the page.

    Each theme composes these slides its own way, so this keeps the composition
    and changes what would stop reading: a panel that covers much of the slide
    goes (a decor panel, or a placeholder's own), and marks drawn in the colour of the new background
    take its opposite.
    """
    table = {name: phs for name, _, _, phs in layouts(spec)}
    for name in COVERS:
        o = spec.setdefault("overrides", {}).setdefault(name, {})
        for style in o.get("roles", {}).values():
            style.pop("color", None)
            style.pop("panel", None)  # a band that was the placeholder's own fill goes with its colour
        marks = []
        for item in spec.setdefault("decor", {}).get(name, []):
            x, y, w, h = decor_box(item)
            if item[0] == "rect" and w * h > 0.05 * SLIDE_W * SLIDE_H:
                continue  # a panel or band: a tone of the cover it was drawn for
            colour = item[5]
            if coloured and not colour.startswith("#"):
                colour = "bg1"
            elif not coloured and colour == "bg1":
                colour = "accent1"
            marks.append((*item[:5], colour, *item[6:]))
        spec["decor"][name] = marks
        if coloured:
            o["bg"] = "accent1"
            o["text"] = {role: "bg1" for _, _, _, role, _ in table[name]}
        else:
            o.pop("bg", None)
            o["text"] = {}


def derive(base: str, name: str, accent=None, title_color=None, heading_font=None, body_font=None,
           chart_colors=None, logo=None, notes=None, background=None, text_color=None, title_size=None,
           body_size=None, title_bold=None, title_rule=None, cover=None, bullets=None):
    """A theme from a curated one, changed by what a brand or a description asks for.

    Everything is optional except base and name: background and text colours, an accent,
    fonts, title and body sizes, bold titles, a rule under titles, coloured or plain cover
    slides (title, section, closing, statement, appendix), bullet characters, chart colours
    and a logo. The layouts and placeholder idx never change.
    """
    if base not in THEMES:
        raise ThemeError(f"no theme {base!r}; have: {', '.join(THEMES)}")
    spec = copy.deepcopy(THEMES[base])
    spec["label"] = name.strip() or "Custom"
    spec["for"] = f"Made from {THEMES[base]['label']}"
    spec["base"] = base
    notes = notes if notes is not None else []
    c = spec["colors"]

    if background:
        bg = _hex(background)
        dark = luminance(bg) < 0.2
        if dark != spec["dark"]:
            # Switching between a light and a dark page: start from the curated palette of that kind.
            donor = THEMES["dark" if dark else "academic"]
            spec["colors"] = c = copy.deepcopy(donor["colors"])
            spec["dark"] = dark
            spec["rule"] = donor["rule"]
            if spec.get("foot_rule"):
                spec["foot_rule"] = (spec["foot_rule"][0], "#" + donor["rule"])
        if dark:
            c["dk1"], c["dk2"] = bg, _mix(bg, "FFFFFF", 0.07)
        else:
            c["lt1"], c["lt2"] = bg, _mix(bg, "000000", 0.05)
    bgs = [resolve(spec, "bg1"), resolve(spec, "bg2")]
    if text_color:
        key = "lt2" if spec["dark"] else "dk2"
        t = _hex(text_color)
        readable = _readable(t, bgs)
        if readable != t:
            notes.append(f"text colour #{t} adjusted to #{readable} so it reads on the page")
        c[key] = readable
    if title_color:
        key = "lt1" if spec["dark"] else "dk1"
        t = _hex(title_color)
        readable = _readable(t, bgs)
        if readable != t:
            notes.append(f"title colour #{t} adjusted to #{readable} so it reads on the page")
        c[key] = readable
    if chart_colors:
        given = [_hex(x) for x in chart_colors][:6]
        c["accents"] = given + c["accents"][len(given):]
    if accent:
        a = _hex(accent)
        readable = _readable(a, bgs)
        if readable != a:
            notes.append(f"accent #{a} adjusted to #{readable} so it reads as text")
        c["accents"][0] = readable
        c["hlink"] = readable
    for key in ("hlink", "folHlink"):
        if all(contrast(c[key], b) < 4.5 for b in bgs[:1]):
            c[key] = c["accents"][0]

    if heading_font:
        spec["fonts"]["major"] = heading_font.strip()
    if body_font:
        spec["fonts"]["minor"] = body_font.strip()
    t = spec["type"]
    if title_size:
        size = int(title_size)
        if not 20 <= size <= 48:
            raise ThemeError("--title-size is 20 to 48 points")
        was = role_style(spec, "title")["sz"]
        for role in ("cover-title", "section-title", "closing-title", "statement", "appendix-title"):
            t.setdefault(role, {})["sz"] = round(role_style(spec, role)["sz"] * size / was)
        t.setdefault("title", {})["sz"] = size
        # The title box holds two lines of the new size.
        g = geometry(spec)
        grow = max(0.0, 2 * size * role_style(spec, "title")["ln"] / 100 * 1.2 / 72 + 0.05 - g["title_h"])
        if grow:
            spec.setdefault("geometry", {}).update(title_h=g["title_h"] + grow, body_y=g["body_y"] + grow)
    if body_size:
        size = int(body_size)
        if not 16 <= size <= 32:
            raise ThemeError("--body-size is 16 to 32 points (under 16 is too small to read in a room)")
        t["body"], t["body2"] = size, max(14, size - 4)
    bold = _yes(title_bold)
    if bold is not None:
        for role in TITLE_ROLES:
            t.setdefault(role, {})["b"] = bold
    if bullets:
        marks = [b.strip() for b in str(bullets).split(",") if b.strip()]
        if not marks or any(len(b) > 2 for b in marks):
            raise ThemeError("--bullets is one or two characters, comma-separated, e.g. '•,–'")
        spec["bullets"] = (marks[0], marks[1] if len(marks) > 1 else marks[0])

    rule = _yes(title_rule)
    if rule is not None:
        spec["title_rule"] = (spec.get("title_rule") or (1.5, "accent1")) if rule else None
        if rule:
            t.setdefault("title", {})["anchor"] = "b"  # a one-line title sits on its rule
    if cover:
        cover = cover.strip().lower()
        if cover not in ("plain", "color", "colour"):
            raise ThemeError("--cover is plain or color")
        _recolour_covers(spec, cover != "plain")

    look = "dark" if spec["dark"] else "light"
    spec["look"] = f"{name.strip()}: {look} page, {spec['fonts']['major']} headings, accent #{c['accents'][0]}"
    if logo:
        path = Path(logo)
        if not path.is_file():
            raise ThemeError(f"no logo file at {logo}")
        try:
            from PIL import Image
            with Image.open(path) as im:
                px_w, px_h = im.size
        except ImportError:
            px_w, px_h = 4, 1
        h = 0.32
        w = min(h * px_w / px_h, 2.4)
        spec["logo"] = {"path": str(path), "w": w, "h": w * px_h / px_w}

    # Chart colours that fail on the new page or for colour-blind viewers: try the curated
    # palettes of the same kind before giving up (unless the caller chose them).
    try:
        check_colors(spec["label"], spec)
    except ThemeError as first:
        if chart_colors or "chart colour" not in str(first) and "alike" not in str(first):
            raise
        keep = c["accents"][0]
        pool = []
        for donor in THEMES.values():
            if donor["dark"] == spec["dark"]:
                pool += [x for x in donor["colors"]["accents"][1:] if x not in pool]
        pool += [x for x in (EXTRA_DARK if spec["dark"] else EXTRA_LIGHT) if x not in pool]
        pool = [x for x in pool if all(contrast(x, b) >= 3.0 for b in bgs)]
        best = None
        for combo in itertools.combinations(pool, 5):
            acc = [keep, *combo]
            if min_delta_e(acc) < 20 or any(min_delta_e(acc, k) < 2.5 for k in _CVD):
                continue
            score = min(min_delta_e(acc[:4], k) for k in _CVD)
            if score >= 12 and (best is None or score > best[0]):
                best = (score, acc)
        if best is None:
            raise first
        c["accents"] = best[1]
        check_colors(spec["label"], spec)
        notes.append("chart colours chosen to stay readable and distinct next to the accent")
    return spec


def write_theme(spec, out: Path, sample: Path | None = None):
    """Check, build and save a theme; optionally a sample deck that shows every layout."""
    rows, cvd = check_colors(spec["label"], spec)
    prs = build_template(spec)
    out.parent.mkdir(parents=True, exist_ok=True)
    prs.save(str(out))
    verify_template(out, spec)
    if sample:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        from deck import open_theme  # noqa: F401  (fails early with a clear error when python-pptx is missing)
        sample_deck(out, sample, story=STORY.get(spec.get("base", ""), "general"))
    return rows, cvd


def sample_picture(path: Path, dark="#11161C", ring="#7FD3C4", dot="#F2B84B"):
    """A stand-in for a picture that already exists: a 16:9 micrograph-like field of cells."""
    from PIL import Image, ImageDraw
    w, h = 1920, 1080
    im = Image.new("RGB", (w, h), dark)
    d = ImageDraw.Draw(im)
    for i in range(46):
        x, y = (i * 733 + 211) % w, (i * 419 + 97) % h
        r = 34 + (i * 53) % 74
        d.ellipse([x - r, y - r, x + r, y + r], outline=ring, width=5)
        if i % 3 == 0:
            q = r // 3
            d.ellipse([x - q, y - q, x + q, y + q], fill=dot)
    d.rectangle([w - 520, h - 270, w - 220, h - 256], fill="#FFFFFF")  # scale bar, inset as on a micrograph
    im.save(path)
    return path


def sample_deck(template: Path, out: Path, story: str = "research", footer: str | None = None):
    """One slide per layout, real-looking content, native charts: to see a theme."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from deck import add, add_chart, add_picture, add_steps, add_table, open_theme

    research = story == "research"
    prs = open_theme(str(template), footer=footer or (
        "A. Researcher  ·  Annual Meeting 2026" if research else "Q3 review  ·  November 2026"))
    out.parent.mkdir(parents=True, exist_ok=True)
    try:
        picture = sample_picture(out.with_name(out.stem + "-picture.png"))
    except ImportError:
        picture = None

    def picture_slide(title, caption):
        if picture:
            s = add(prs, "Picture", title=title, p2=caption)
            add_picture(s, 1, picture, fit="cover")

    if research:
        add(prs, "Title", title="Night temperature sets flowering time in Arabidopsis",
            p1=["A. Researcher, B. Colleague, C. Principal Investigator",
                "Department of Plant Biology  ·  Annual Meeting 2026"])
        add(prs, "Agenda", title="Outline",
            p1=["Why night temperature", "Cool nights delay flowering", "FLC is required", "What it means"])
        add(prs, "Section", title="Results", p1="Part 2")
        add(prs, "Title and Content", title="Plants with cool nights flowered 11 days later", p1=[
            "Same day length and day temperature in both chambers",
            "The delay held across three independent sowings",
            "No delay in the flc-3 mutant: FLC is required", ("n = 96 plants per condition", 1)])
        add(prs, "Statement", title="Does a plant measure the temperature of its nights?",
            p1="The question this talk answers")
        add(prs, "Two Content", title="Experimental design",
            p1=["Growth conditions", ("16 h days at 22 °C", 1), ("Nights at 12 °C or 22 °C", 1)],
            p2=["Lines and readouts", ("Col-0 wild type and flc-3", 1), ("Days to bolting, leaf number", 1)])
        s = add(prs, "Figure", title="The colder the night, the later the flowering",
                p2="Figure 1. Days to bolting against night temperature; mean of 16 plants per point.")
        add_chart(s, 1, "scatter", None, {
            "Col-0": [(10, 44.5), (12, 42.1), (14, 39.8), (16, 37.4), (18, 35.0), (20, 33.1), (22, 31.2)],
            "flc-3": [(10, 31.0), (12, 31.4), (14, 30.8), (16, 31.2), (18, 30.9), (20, 31.1), (22, 30.6)]},
            x_title="Night temperature (°C)", y_title="Days to bolting")
        s = add(prs, "Figure and Takeaways", title="FLC expression rises within two cold nights",
                p2="Figure 2. FLC transcript relative to day 0; qPCR, three biological replicates.",
                p3=["Up 2.8-fold by day 2", "Plateau after day 4", "Flat in warm nights"])
        add_chart(s, 1, "column", ["Day 0", "Day 1", "Day 2", "Day 4", "Day 8"],
                  {"12 °C nights": [1.0, 1.6, 2.8, 3.4, 3.5], "22 °C nights": [1.0, 1.1, 0.9, 1.0, 1.1]},
                  y_title="FLC, fold change")
        s = add(prs, "Figure and Text", title="The delay grows with every degree",
                p2=["About one day per degree", "Linear from 22 °C down to 10 °C", "No threshold in this range"])
        add_chart(s, 1, "line", ["22", "20", "18", "16", "14", "12", "10"],
                  {"Delay (days)": [0, 1.9, 3.8, 6.2, 8.6, 10.9, 13.3]}, x_title="Night temperature (°C)")
        s = add(prs, "Two Figures", title="Leaf number and bolting time agree",
                p2="Figure 3. Rosette leaves at bolting.", p4="Figure 4. Days to bolting.")
        add_chart(s, 1, "column", ["Col-0", "flc-3"], {"22 °C": [12.1, 11.8], "12 °C": [16.4, 12.0]})
        add_chart(s, 3, "column", ["Col-0", "flc-3"], {"22 °C": [31.2, 30.6], "12 °C": [42.1, 31.4]})
        add(prs, "Comparison", title="Two models fit the timing; only one fits the mutant",
            p1="Model A: slower growth", p2=["Predicts a delay in every genotype", "Rejected: flc-3 is not delayed"],
            p3="Model B: FLC repression", p4=["Predicts no delay without FLC", "Consistent with all three sowings"])
        s = add(prs, "Table", title="Growth chambers and sample sizes",
                p2="All chambers: 16 h light, 65% humidity.")
        add_table(s, [["Condition", "Day / night", "Genotypes", "Plants"],
                      ["Warm nights", "22 °C / 22 °C", "Col-0, flc-3", "96"],
                      ["Cool nights", "22 °C / 12 °C", "Col-0, flc-3", "96"],
                      ["Night series", "22 °C / 10–22 °C", "Col-0, flc-3", "112"]], widths=[2, 2, 2, 1], idx=1)
        s = add(prs, "Title Only", title="The same table on a Title Only slide")
        add_table(s, [["Sowing", "Month", "Delay (days)"], ["First", "March", "10.6"], ["Second", "June", "11.2"],
                      ["Third", "October", "10.9"]], widths=[2, 2, 1])
        picture_slide("FLC reporter lights up in the leaf veins after two cold nights",
                      "pFLC::GFP, rosette leaf 6, day 2 at 12 °C nights. Scale bar 100 µm.")
        add(prs, "Big Number", title="Ten degrees of night cooling cost eleven days",
            p1="11 days", p2="later flowering at 12 °C nights than at 22 °C, in three independent sowings")
        add(prs, "Key Numbers", title="The effect is large, quick and specific",
            p1="11 days", p2="delay at 12 °C nights", p3="2 nights", p4="until FLC rises",
            p5="0 days", p6="delay without FLC")
        add(prs, "Three Columns", title="Three things we still do not know",
            p1="The sensor", p2="What reads the temperature at night?",
            p3="The memory", p4="How long does one cold night last?",
            p5="The field", p6="Does it hold outside the chamber?")
        s = add(prs, "Timeline", title="The experiment ran for eight weeks",
                p2="Three sowings, each with both night temperatures.")
        add_steps(s, 1, [("Week 0", "Sow and stratify"), ("Week 2", "Move to chambers"),
                         ("Week 4", "Sample for qPCR"), ("Week 8", "Score bolting")])
        add(prs, "References", title="References", p1=[
            "Michaels SD, Amasino RM. FLOWERING LOCUS C encodes a novel MADS domain protein that acts as a "
            "repressor of flowering. Plant Cell. 1999;11:949–956.",
            "Balasubramanian S, et al. Potent induction of Arabidopsis thaliana flowering by elevated growth "
            "temperature. PLoS Genet. 2006;2:e106.",
            "Kumar SV, et al. Transcription factor PIF4 controls the thermosensory activation of flowering. "
            "Nature. 2012;484:242–245."])
        add(prs, "Closing", title="Thank you  ·  Questions?",
            p1=["Funded by the Plant Science Foundation", "a.researcher@example.org"])
        add(prs, "Appendix", title="Backup slides", p1="Appendix")
    else:
        add(prs, "Title", title="Checkout, simplified",
            p1=["Q3 results and a proposal for Q4", "Payments team  ·  4 November 2026"])
        add(prs, "Agenda", title="Today",
            p1=["What changed in Q3", "Where the gains came from", "What limits us now", "The proposal"])
        add(prs, "Section", title="What changed in Q3", p1="Part 1")
        add(prs, "Title and Content", title="The redesign lifted checkout conversion by four points", p1=[
            "Median time to pay fell from 94 to 51 seconds",
            "Drop-off at the address step halved once autofill shipped",
            "Payment-error tickets fell 38% quarter on quarter",
            ("Mobile gained most: +6.1 points", 1)])
        add(prs, "Statement", title="Every extra field costs us one customer in forty.",
            p1="Checkout analytics, January to September 2026")
        add(prs, "Two Content", title="Two constraints now limit further gains",
            p1=["Three payment providers", ("Each needs its own retry logic", 1),
                ("Outages touched 1 in 40 checkouts", 1)],
            p2=["A legacy tax service", ("Adds 900 ms to every quote", 1),
                ("Blocks launch in two markets", 1)])
        s = add(prs, "Figure", title="Conversion climbed every month after the June launch",
                p2="Checkout conversion by device, January to September 2026.")
        months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep"]
        ch = add_chart(s, 1, "line", months, {
            "Mobile": [38.2, 38.0, 38.6, 38.4, 38.9, 41.5, 43.0, 44.1, 44.5],
            "Desktop": [52.1, 52.4, 51.9, 52.3, 52.6, 53.4, 54.0, 54.3, 54.5]}, number_format='0"%"')
        ch.value_axis.minimum_scale, ch.value_axis.maximum_scale = 30, 60
        s = add(prs, "Figure and Takeaways", title="Mobile drop-off fell at every step",
                p2="Share of sessions leaving at each step, before and after the redesign.",
                p3=["Address: more than halved", "Payment: down by a third", "Review: next to fix"])
        add_chart(s, 1, "column", ["Cart", "Address", "Payment", "Review"],
                  {"Before": [18, 24, 15, 6], "After": [14, 11, 9, 5]}, number_format='0"%"', labels=True)
        s = add(prs, "Figure and Text", title="Wallets now carry a third of payments",
                p2=["Cards fell below half in August", "Wallets fail four times less often",
                    "Bank transfer is flat"])
        add_chart(s, 1, "doughnut", ["Cards", "Wallets", "Bank transfer", "Other"], {"Share": [47, 34, 14, 5]},
                  number_format='0"%"', labels=True)
        s = add(prs, "Two Figures", title="Both regions improved",
                p2="Europe: conversion by quarter.", p4="North America: conversion by quarter.")
        add_chart(s, 1, "column", ["Q1", "Q2", "Q3"], {"Conversion": [41, 42, 46]}, number_format='0"%"', labels=True)
        add_chart(s, 3, "column", ["Q1", "Q2", "Q3"], {"Conversion": [44, 44, 47]}, number_format='0"%"', labels=True)
        add(prs, "Comparison", title="One provider costs less and fails less",
            p1="Keep three providers",
            p2=["€2.1M a year in fees and upkeep", "Three integrations to test"],
            p3="Move to one provider",
            p4=["€0.7M a year after the discount", "One integration, one fraud model"])
        s = add(prs, "Table", title="Where the €1.4M saving comes from",
                p2="Quotes from October 2026; volumes as in Q3.")
        add_table(s, [["Cost, € thousand a year", "Three providers", "One provider"],
                      ["Processing fees", "1,420", "540"], ["Integration upkeep", "510", "120"],
                      ["Fraud tooling", "170", "40"], ["Total", "2,100", "700"]], widths=[2.2, 1.2, 1.2], idx=1)
        s = add(prs, "Title Only", title="The same table on a Title Only slide")
        add_table(s, [["Market", "Launch", "Share of volume"], ["Netherlands", "January", "6%"],
                      ["Spain", "February", "11%"], ["Germany", "March", "31%"]], widths=[2, 2, 1.4])
        picture_slide("The new checkout fits on one phone screen",
                      "Stand-in picture: a product screenshot or photograph goes here.")
        add(prs, "Big Number", title="The redesign paid for itself in six weeks",
            p1="€1.4M", p2="saved a year by moving to one payment provider, at Q3 volumes")
        add(prs, "Key Numbers", title="The redesign paid off within one quarter",
            p1="+4.1 pts", p2="checkout conversion", p3="51 s", p4="median time to pay",
            p5="−38%", p6="payment-error tickets")
        add(prs, "Three Columns", title="Two of the three steps did the work",
            p1="Address", p2="Autofill halved the drop-off.",
            p3="Payment", p4="Wallets cut card errors by a third.",
            p5="Review", p6="Barely moved: next to redesign.")
        s = add(prs, "Timeline", title="The migration takes four steps over two quarters",
                p2="Each step can be rolled back within a day.")
        add_steps(s, 1, [("November", "Sign, get sandbox access"), ("December", "Mirror 5% of traffic"),
                         ("January", "Ramp market by market"), ("March", "Retire the old providers")])
        add(prs, "References", title="Sources", p1=[
            "Checkout analytics, January–September 2026 (internal dashboard).",
            "Provider contracts and quotes, October 2026.",
            "Customer support ticket export, Q2 and Q3 2026."])
        add(prs, "Closing", title="Decision needed by 20 November",
            p1=["Approve the single-provider migration", "Owner: Payments team  ·  payments@example.com"])
        add(prs, "Appendix", title="Backup", p1="Cost detail and assumptions")
    prs.save(str(out))
    if picture:
        picture.unlink()
    return out


def main(argv):
    ap = argparse.ArgumentParser(prog="themekit.py", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("list", help="the curated themes")
    mk = sub.add_parser("make", help="a theme from a curated one, with a brand's colours, fonts and logo")
    mk.add_argument("--name", required=True, help="theme name, e.g. 'Acme'")
    mk.add_argument("--base", default=BASE, choices=sorted(THEMES), help=f"start from (default {BASE})")
    mk.add_argument("--accent", help="main colour (#RRGGBB): rules, bullets, links, first chart colour")
    mk.add_argument("--title-color", help="title colour (#RRGGBB)")
    mk.add_argument("--heading-font", help="font for titles")
    mk.add_argument("--body-font", help="font for text")
    mk.add_argument("--chart-colors", help="comma-separated chart colours, up to six (#RRGGBB,...)")
    mk.add_argument("--background", help="page colour (#RRGGBB); a dark one makes a dark theme")
    mk.add_argument("--text-color", help="body text colour (#RRGGBB)")
    mk.add_argument("--title-size", type=int, help="slide title size in points (20-48); cover titles scale with it")
    mk.add_argument("--body-size", type=int, help="first-level text size in points (16-32)")
    mk.add_argument("--title-bold", help="bold titles: yes or no")
    mk.add_argument("--title-rule", help="a rule under each slide title: yes or no")
    mk.add_argument("--cover", help="title, section and closing slides: plain (page colour) or color (accent)")
    mk.add_argument("--bullets", help="bullet characters for level 1 and 2, e.g. '•,–' or '■,–'")
    mk.add_argument("--logo", help="logo picture (PNG); shown small in the footer, larger on the cover")
    mk.add_argument("--out", required=True, help="where to write the template (.pptx)")
    mk.add_argument("--sample", help="also write a sample deck with every layout (.pptx), to render and look at")
    args = ap.parse_args(argv)
    if args.cmd == "list":
        for key, t in THEMES.items():
            print(f"{key:<10} {t['label']:<10} {t['look']}. For {t['for'][0].lower()}{t['for'][1:]}.")
        return 0
    notes: list[str] = []
    try:
        spec = derive(args.base, args.name, accent=args.accent, title_color=args.title_color,
                      heading_font=args.heading_font, body_font=args.body_font,
                      chart_colors=args.chart_colors.split(",") if args.chart_colors else None,
                      logo=args.logo, notes=notes, background=args.background, text_color=args.text_color,
                      title_size=args.title_size, body_size=args.body_size, title_bold=args.title_bold,
                      title_rule=args.title_rule, cover=args.cover, bullets=args.bullets)
        write_theme(spec, Path(args.out), Path(args.sample) if args.sample else None)
    except ThemeError as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    for n in notes:
        print(f"note: {n}")
    print(f"wrote {args.out}" + (f" and {args.sample}" if args.sample else ""))
    print("use it: open_theme(" + repr(str(args.out)) + ") in deck.py; every layout and idx is the same "
          "as in the curated themes")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
