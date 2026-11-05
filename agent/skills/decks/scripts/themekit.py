"""Slide themes: the shared layouts, the curated themes, and a theme maker.

    python themekit.py list                                  # the curated themes
    python themekit.py make --name "Acme" --base business \\
        --accent "#0050A0" --heading-font "Helvetica" --body-font "Helvetica" \\
        --logo logo.png --out acme.pptx [--sample acme-sample.pptx]
    python themekit.py make --name "Forest" --base classic --background "#F7F5EF" \\
        --accent "#1E5631" --title-size 36 --cover color --out forest.pptx --sample forest-sample.pptx

`make` starts from a curated theme and changes what a brand or a description
asks for: colours (page, text, titles, accent, charts), fonts, title and body
sizes, bold titles, a rule under titles, plain or coloured cover slides,
bullets and a logo. The layouts and placeholder idx stay, so deck.py and
everything written for the curated themes works on the result. It checks text
contrast and that chart colours stay apart for colour-blind viewers, adjusting
a colour that is too light (or dark) to read and saying so.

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
from pptx.opc.constants import RELATIONSHIP_TYPE as RT
from pptx.oxml import parse_xml

# --------------------------------------------------------------------------
# Geometry: one layout set for every theme
# --------------------------------------------------------------------------

SLIDE_W, SLIDE_H = 13.333, 7.5
M = 0.7  # left/right margin
CW = SLIDE_W - 2 * M  # content width
GUTTER = 0.5
HALF = (CW - GUTTER) / 2

TITLE_Y, TITLE_H = 0.38, 0.95  # anchored at the bottom: one- and two-line titles share a baseline
RULE_Y = TITLE_Y + TITLE_H + 0.1  # the rule under a content slide's title
BODY_Y, BODY_BOTTOM = 1.72, 6.6
FOOT_Y, FOOT_H = 6.98, 0.28  # footer text and slide number
FOOT_RULE_Y = 6.86
SLDNUM = (SLIDE_W - M - 1.0, FOOT_Y, 1.0, FOOT_H)
FOOTER = (M, FOOT_Y, 8.5, FOOT_H)
TITLE_BOX = (M, TITLE_Y, CW, TITLE_H)
COVER_RULE_Y = 4.08  # under the title on the Title and Closing slides

FIG_H = 4.3
COMP_HEAD_H = 0.55
COMP_BODY_Y = BODY_Y + COMP_HEAD_H + 0.2
TWO_FIG_H = 4.05

# role -> what the placeholder is for (also written to layouts.json)
PURPOSE = {
    "cover-title": "Talk or deck title",
    "subtitle": "Presenter(s), affiliation, venue and date, one per line",
    "section-label": "Optional short label above the section title, e.g. 'Part 2'",
    "section-title": "Section title",
    "title": "Slide title: what this slide shows, one or two lines",
    "body": "Bullets: the main point first, at most one level of sub-bullets",
    "heading": "Column heading, a few words",
    "figure": "Native chart (add_chart) or a picture (add_picture); fills this box",
    "caption": "Caption: what is shown and how it was measured ('Figure 1. ...')",
    "text": "Text that goes with the figure: a few short bullets",
    "references": "References, one per paragraph (Author et al., Journal, Year)",
    "closing-title": "Closing line: thanks, questions, or the decision needed",
    "closing-body": "Acknowledgements, contact, next steps",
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
}

# The shared layout set: name, OOXML layout type, footer and slide number shown,
# placeholders. Placeholder: (idx, ph_type, name, role, (x, y, w, h)); ph_type
# None = object placeholder (chart, table or picture).
LAYOUTS = [
    ("Title", "title", False, [
        (0, "ctrTitle", "Title", "cover-title", (M, 1.7, CW, 2.25)),
        (1, "subTitle", "Subtitle", "subtitle", (M, COVER_RULE_Y + 0.3, CW, 1.9)),
    ]),
    ("Section", "secHead", False, [
        (0, "title", "Title", "section-title", (M, 3.2, CW, 1.7)),
        (1, "body", "Label", "section-label", (M, 2.45, CW, 0.55)),
    ]),
    ("Title and Content", "obj", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, "body", "Body", "body", (M, BODY_Y, CW, BODY_BOTTOM - BODY_Y)),
    ]),
    ("Two Content", "twoObj", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, "body", "Left Body", "body", (M, BODY_Y, HALF, BODY_BOTTOM - BODY_Y)),
        (2, "body", "Right Body", "body", (M + HALF + GUTTER, BODY_Y, HALF, BODY_BOTTOM - BODY_Y)),
    ]),
    ("Comparison", "twoTxTwoObj", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, "body", "Left Heading", "heading", (M, BODY_Y, HALF, COMP_HEAD_H)),
        (2, "body", "Left Body", "body", (M, COMP_BODY_Y, HALF, BODY_BOTTOM - COMP_BODY_Y)),
        (3, "body", "Right Heading", "heading", (M + HALF + GUTTER, BODY_Y, HALF, COMP_HEAD_H)),
        (4, "body", "Right Body", "body", (M + HALF + GUTTER, COMP_BODY_Y, HALF, BODY_BOTTOM - COMP_BODY_Y)),
    ]),
    ("Title Only", "titleOnly", True, [
        (0, "title", "Title", "title", TITLE_BOX),
    ]),
    ("Figure", "cust", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, None, "Figure", "figure", (M, BODY_Y, CW, FIG_H)),
        (2, "body", "Caption", "caption", (M, BODY_Y + FIG_H + 0.12, CW, BODY_BOTTOM - BODY_Y - FIG_H - 0.12)),
    ]),
    ("Figure and Text", "cust", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, None, "Figure", "figure", (M, BODY_Y, 7.3, BODY_BOTTOM - BODY_Y)),
        (2, "body", "Text", "text", (M + 7.3 + 0.5, BODY_Y, CW - 7.8, BODY_BOTTOM - BODY_Y)),
    ]),
    ("Two Figures", "cust", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, None, "Left Figure", "figure", (M, BODY_Y, HALF, TWO_FIG_H)),
        (2, "body", "Left Caption", "caption", (M, BODY_Y + TWO_FIG_H + 0.12, HALF, BODY_BOTTOM - BODY_Y - TWO_FIG_H - 0.12)),
        (3, None, "Right Figure", "figure", (M + HALF + GUTTER, BODY_Y, HALF, TWO_FIG_H)),
        (4, "body", "Right Caption", "caption",
         (M + HALF + GUTTER, BODY_Y + TWO_FIG_H + 0.12, HALF, BODY_BOTTOM - BODY_Y - TWO_FIG_H - 0.12)),
    ]),
    ("References", "cust", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, "body", "References", "references", (M, BODY_Y, CW, BODY_BOTTOM - BODY_Y)),
    ]),
    ("Closing", "cust", False, [
        (0, "title", "Title", "closing-title", (M, 1.7, CW, 2.25)),
        (1, "body", "Body", "closing-body", (M, COVER_RULE_Y + 0.3, CW, 2.2)),
    ]),
]
CONTENT = [name for name, _, footed, _ in LAYOUTS if footed]

# --------------------------------------------------------------------------
# The curated themes
# --------------------------------------------------------------------------

def _content(*items):
    return {name: list(items) for name in CONTENT}


THEMES = {
    "academic": {
        "label": "Academic",
        "for": "Research talks, conferences, lab meetings",
        "look": "White, navy titles with a rule beneath, figures and captions first",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "13294B", "lt1": "FFFFFF", "dk2": "1F2328", "lt2": "F2F4F7",
            "accents": ["1D4F91", "D55E00", "0A8F6A", "B04A8F", "9A7A00", "4A5260"],
            "hlink": "1D4F91", "folHlink": "6B3FA0",
        },
        "rule": "D0D5DD",
        "type": {
            "title": {"sz": 30, "b": True},
            "cover-title": {"sz": 40, "b": True},
            "section-title": {"sz": 40, "b": True},
            "closing-title": {"sz": 40, "b": True},
            "body": 24, "body2": 20,
        },
        "bullets": ("•", "–"),
        "decor": {
            **_content(("rule", M, RULE_Y, CW, 1.5, "accent1"), ("rule", M, FOOT_RULE_Y, CW, 0.75, "#D0D5DD")),
            "Title": [("rect", 0, 0, SLIDE_W, 0.28, "accent1"), ("rule", M, COVER_RULE_Y, CW, 1.5, "accent1")],
            "Section": [("rect", 0, 0, SLIDE_W, 0.28, "accent1"), ("rule", M, 3.08, CW, 1.5, "accent1")],
            "Closing": [("rect", 0, 0, SLIDE_W, 0.28, "accent1"), ("rule", M, COVER_RULE_Y, CW, 1.5, "accent1")],
        },
        "overrides": {"Section": {"text": {"section-label": "accent1"}}},
    },
    "business": {
        "label": "Business",
        "for": "Business updates, proposals, reviews",
        "look": "White, blue title and section slides, plain content slides",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "111827", "lt1": "FFFFFF", "dk2": "374151", "lt2": "F3F4F6",
            "accents": ["1F4FD1", "D9480F", "0E8C7F", "9B3FB5", "5B6577", "C2185B"],
            "hlink": "1F4FD1", "folHlink": "7A3FB5",
        },
        "rule": "D3D9E2",
        "type": {
            "title": {"sz": 30, "b": True},
            "cover-title": {"sz": 44, "b": True},
            "section-title": {"sz": 40, "b": True},
            "closing-title": {"sz": 40, "b": True},
            "body": 22, "body2": 18,
        },
        "bullets": ("•", "–"),
        "decor": {
            **_content(("rule", M, FOOT_RULE_Y, CW, 0.75, "#D3D9E2")),
            "Title": [("rule", M, COVER_RULE_Y, 1.2, 3.0, "bg1")],
            "Section": [("rule", M, 3.08, 1.2, 3.0, "bg1")],
            "Closing": [("rule", M, COVER_RULE_Y, 1.2, 3.0, "bg1")],
        },
        "overrides": {
            "Title": {"bg": "accent1", "text": {"cover-title": "bg1", "subtitle": "bg1"}},
            "Section": {"bg": "accent1", "text": {"section-title": "bg1", "section-label": "bg1"}},
            "Closing": {"bg": "accent1", "text": {"closing-title": "bg1", "closing-body": "bg1"}},
        },
    },
    "classic": {
        "label": "Classic",
        "for": "Reports, reviews, humanities and policy talks",
        "look": "White, serif headings, thin black rules, burgundy accent",
        "fonts": {"major": "Georgia", "minor": "Arial"},
        "dark": False,
        "serif_labels": True,
        "colors": {
            "dk1": "1A1A1A", "lt1": "FFFFFF", "dk2": "3A3A3A", "lt2": "F5F2ED",
            "accents": ["8B1E2D", "2A5D8F", "8F6A10", "4E7D52", "7A4A86", "6F6A64"],
            "hlink": "8B1E2D", "folHlink": "7A4A86",
        },
        "rule": "B9B3AA",
        "type": {
            "title": {"sz": 32},
            "cover-title": {"sz": 44},
            "section-title": {"sz": 40},
            "closing-title": {"sz": 40},
            "body": 22, "body2": 20, "sldnum_font": "major",
        },
        "bullets": ("–", "•"),
        "decor": {
            **_content(("rule", M, RULE_Y, CW, 0.75, "tx1")),
            "Title": [("rule", M, COVER_RULE_Y, CW, 0.75, "tx1")],
            "Section": [("rule", M, 3.08, CW, 0.75, "tx1")],
            "Closing": [("rule", M, COVER_RULE_Y, CW, 0.75, "tx1")],
        },
        "overrides": {"Section": {"text": {"section-label": "accent1"}}},
    },
    "dark": {
        "label": "Dark",
        "for": "Keynotes and talks in large, dim rooms",
        "look": "Charcoal background, white type, light-blue accent",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": True,
        # Dark theme: the master maps bg1->dk1, tx1->lt1 (as PowerPoint's dark themes do).
        "colors": {
            "dk1": "1C2026", "lt1": "F5F6F8", "dk2": "2A3038", "lt2": "C9CED6",
            "accents": ["6CB0F0", "F5A524", "7ED9B6", "E0508A", "B9A2FF", "A8A29A"],
            "hlink": "6CB0F0", "folHlink": "B9A2FF",
        },
        "rule": "3A414B",
        "type": {
            "title": {"sz": 30, "b": True},
            "cover-title": {"sz": 44, "b": True},
            "section-title": {"sz": 40, "b": True},
            "closing-title": {"sz": 40, "b": True},
            "body": 24, "body2": 20,
        },
        "bullets": ("•", "–"),
        "decor": {
            **_content(("rule", M, FOOT_RULE_Y, CW, 0.75, "#3A414B")),
            "Title": [("rule", M, COVER_RULE_Y, 1.2, 3.0, "accent1")],
            "Section": [("rule", M, 3.08, 1.2, 3.0, "accent1")],
            "Closing": [("rule", M, COVER_RULE_Y, 1.2, 3.0, "accent1")],
        },
        "overrides": {"Section": {"text": {"section-label": "accent1"}}},
    },
}
# More chart colours the theme maker may choose from when a custom accent clashes.
EXTRA_LIGHT = ["0072B2", "CC6677", "117733", "882255", "44AA99", "6B7280"]
EXTRA_DARK = ["F2A65A", "6FD3AE", "EE85AE", "A9B0BA", "FFD166", "4FC3F7", "C4E17F"]
BASE = "academic"  # what `make` starts from when no --base is given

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
    for layout, o in spec.get("overrides", {}).items():
        bg = o.get("bg", "bg1")
        for role, fg in o.get("text", {}).items():
            need(f"{layout} {role}", fg, bg, 4.5)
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
TITLE_ROLES = ("title", "cover-title", "section-title", "closing-title")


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
        attrs.append(f'sz="{int(sz * 100)}"')
    if b is not None:
        attrs.append(f'b="{1 if b else 0}"')
    if i is not None:
        attrs.append(f'i="{1 if i else 0}"')
    if cap:
        attrs.append('cap="all"')
    if spc:
        attrs.append(f'spc="{spc}"')
    inner = fill(color) if color else ""
    if font:
        f = "+mj" if font == "major" else "+mn"
        inner += f'<a:latin typeface="{f}-lt"/><a:ea typeface="{f}-ea"/><a:cs typeface="{f}-cs"/>'
    return f'<{tag} {" ".join(attrs)}>{inner}</{tag}>'


def ppr(lvl=1, algn="l", marL=0, indent=0, ln=None, before=None, after=None, bullet=None,
        bucolor=None, rp="") -> str:
    """lvlNpPr with children in schema order."""
    kids = ""
    if ln:
        kids += f'<a:lnSpc><a:spcPct val="{int(ln * 1000)}"/></a:lnSpc>'
    if before is not None:
        kids += f'<a:spcBef><a:spcPts val="{int(before * 100)}"/></a:spcBef>'
    if after is not None:
        kids += f'<a:spcAft><a:spcPts val="{int(after * 100)}"/></a:spcAft>'
    if bullet:
        if bucolor:
            kids += f'<a:buClr>{fill(bucolor)[len("<a:solidFill>"):-len("</a:solidFill>")]}</a:buClr>'
        kids += '<a:buSzPct val="100000"/><a:buFont typeface="Arial"/>'
        kids += f'<a:buChar char="{escape(bullet)}"/>'
    else:
        kids += "<a:buNone/>"
    kids += rp
    return (f'<a:lvl{lvl}pPr marL="{emu(marL)}" indent="{emu(indent)}" algn="{algn}" '
            f'defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1">{kids}</a:lvl{lvl}pPr>')


def role_style(spec, role, layout=None):
    """The text style of one placeholder role: dict used for lstStyle and json."""
    t = spec["type"]
    text = spec.get("overrides", {}).get(layout, {}).get("text", {})
    colour = lambda default: text.get(role, default)  # noqa: E731
    base = {"algn": "l", "anchor": "t", "font": "minor", "color": colour("tx2"), "ln": 110}
    if role in TITLE_ROLES:
        base.update(font="major", color=colour("tx1"), ln=95, **t[role])
        base["anchor"] = "t" if role == "section-title" else "b"
        return base
    if role == "subtitle":
        base.update(sz=22, ln=125)
    elif role == "section-label":
        base.update(sz=20, b=True, color=colour("accent1"), anchor="b")
        if spec.get("serif_labels"):
            base.update(font="major", i=True, b=False)
    elif role == "heading":
        base.update(sz=t["body2"] + 2, b=True, color=colour("tx1"), anchor="b")
        if spec.get("serif_labels"):
            base.update(font="major", b=False, sz=t["body2"] + 4)
    elif role == "caption":
        base.update(sz=16, ln=110)
    elif role == "references":
        base.update(sz=14, ln=110)
    elif role == "closing-body":
        base.update(sz=20, ln=125)
    elif role in ("body", "text"):
        base.update(sz=t["body"] if role == "body" else t["body2"], bullets=True)
    elif role == "figure":
        base.update(sz=t["body"], bullets=True)
    return base


def lst_style(spec, role, layout):
    s = role_style(spec, role, layout)
    b1, b2 = spec["bullets"]
    if role in ("body", "figure"):
        return "<a:lstStyle/>"  # the master's bodyStyle
    if role == "text":
        sz = spec["type"]["body2"]
        return ("<a:lstStyle>" + ppr(1, marL=0.28, indent=-0.28, ln=110, before=10, bullet=b1, bucolor="accent1",
                                     rp=rpr(sz=sz)) +
                ppr(2, marL=0.56, indent=-0.28, ln=110, before=4, bullet=b2, bucolor="tx2", rp=rpr(sz=sz - 2)) +
                "</a:lstStyle>")
    if role == "references":
        return ("<a:lstStyle>" + ppr(1, marL=0.3, indent=-0.3, ln=110, before=6,
                                     rp=rpr(sz=s["sz"], color=s["color"], font=s["font"])) + "</a:lstStyle>")
    r = rpr(sz=s.get("sz"), b=s.get("b"), i=s.get("i"), cap=s.get("cap"), spc=s.get("spc"), color=s["color"],
            font=s["font"])
    return f"<a:lstStyle>{ppr(1, algn=s['algn'], ln=s['ln'], before=0, rp=r)}</a:lstStyle>"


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
        lvl = role in ("body", "text")
        paras = "".join(
            f'<a:p><a:pPr lvl="{n if lvl else 0}"/><a:r><a:rPr lang="en-US"/><a:t>{escape(p)}</a:t></a:r></a:p>'
            for n, p in enumerate(prompt))
    else:
        paras = f'<a:p><a:r><a:rPr lang="en-US"/><a:t>{escape(prompt)}</a:t></a:r></a:p>'
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{escape(name)}"/>'
            f'<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph {" ".join(attrs)}/></p:nvPr></p:nvSpPr>'
            f'<p:spPr>{xfrm(*box)}</p:spPr>'
            f'<p:txBody><a:bodyPr vert="horz" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="{s["anchor"]}">'
            f'<a:noAutofit/></a:bodyPr>{lst_style(spec, role, layout_name)}{paras}</p:txBody></p:sp>')


def small_style(spec):
    return {"sz": 12, "color": "tx2", "font": spec["type"].get("sldnum_font", "minor")}


def footer_box(spec):
    """The footer's box, moved right of a logo when the theme has one."""
    x, y, w, h = FOOTER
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
            f'</p:nvPr></p:nvSpPr><p:spPr>{xfrm(*SLDNUM)}</p:spPr>'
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


def decor_shape(sid, item):
    kind, x, y, w, h, colour = item
    name = {"rect": "Band", "rule": "Rule"}[kind]
    if kind == "rule":
        h = h / 72.0  # points -> inches
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{name} {sid}"/><p:cNvSpPr/><p:nvPr userDrawn="1"/>'
            f'</p:nvSpPr><p:spPr>{xfrm(x, y, w, h)}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{fill(colour)}'
            f'<a:ln><a:noFill/></a:ln></p:spPr><p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p>'
            f'<a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>')


def bg_xml(colour):
    return f"<p:bg><p:bgPr>{fill(colour)}<a:effectLst/></p:bgPr></p:bg>"


TREE_HEAD = ('<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr>'
             '<a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/>'
             '</a:xfrm></p:grpSpPr>')


def layout_xml(spec, name, ltype, footed, phs):
    o = spec.get("overrides", {}).get(name, {})
    shapes, sid = [], 2
    # Decor first so placeholders (and their content) sit above it.
    for item in spec["decor"].get(name, []):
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
    t = spec["type"]
    b1, b2 = spec["bullets"]
    title = role_style(spec, "title")
    title_rpr = rpr(sz=title["sz"], b=title.get("b", False), i=title.get("i"), spc=title.get("spc"),
                    color="tx1", font="major")
    title_style = f"<p:titleStyle>{ppr(1, ln=95, before=0, rp=title_rpr)}</p:titleStyle>"
    body = ""
    for lvl in range(1, 10):
        if lvl == 1:
            body += ppr(1, marL=0.32, indent=-0.32, ln=110, before=14, bullet=b1, bucolor="accent1",
                        rp=rpr(sz=t["body"], color="tx2", font="minor"))
        else:
            body += ppr(lvl, marL=0.32 + 0.32 * (lvl - 1), indent=-0.3, ln=110, before=6,
                        bullet=b2, bucolor="tx2", rp=rpr(sz=t["body2"] if lvl == 2 else 16, color="tx2", font="minor"))
    other = "".join(ppr(lvl, marL=0.5 * (lvl - 1), rp=rpr(sz=18, color="tx1", font="minor")) for lvl in range(1, 10))
    other = f'<p:otherStyle><a:defPPr><a:defRPr lang="en-US"/></a:defPPr>{other}</p:otherStyle>'
    small = small_style(spec)
    small_rpr = rpr(sz=small["sz"], color=small["color"], font=small["font"])
    shapes = [
        ph_shape(spec, None, 2, 0, "title", "Title Placeholder", "title", TITLE_BOX),
        ph_shape(spec, None, 3, 1, "body", "Text Placeholder", "body", (M, BODY_Y, CW, BODY_BOTTOM - BODY_Y)),
        (f'<p:sp><p:nvSpPr><p:cNvPr id="4" name="Date Placeholder"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>'
         f'<p:nvPr><p:ph type="dt" sz="half" idx="2"/></p:nvPr></p:nvSpPr><p:spPr>{xfrm(8.5, FOOT_Y, 2.6, FOOT_H)}'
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
    new_fmt = etree.fromstring(f'<x xmlns:a="{NS_A}">{FMT_SCHEME.format(name=escape(label))}</x>')[0]
    fmt.getparent().replace(fmt, new_fmt)
    # Text on an inserted shape sits on an accent fill: light accents (the dark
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
    try:
        from PIL import Image, ImageDraw
    except ImportError:
        return None
    w, h = 256, 144
    o = spec.get("overrides", {}).get("Title", {})
    im = Image.new("RGB", (w, h), "#" + resolve(spec, o.get("bg", "bg1")))
    d = ImageDraw.Draw(im)
    s = w / SLIDE_W
    fg = o.get("text", {}).get("cover-title", "tx1")
    d.rectangle([int(M * s), int(3.2 * s), int(8.5 * s), int(3.85 * s)], fill="#" + resolve(spec, fg))
    d.rectangle([int(M * s), int(COVER_RULE_Y * s), int(2.0 * s), int((COVER_RULE_Y + 0.06) * s)],
                fill="#" + resolve(spec, "accent1" if "bg" not in o else "bg1"))
    buf = BytesIO()
    im.save(buf, "JPEG", quality=90)
    return buf.getvalue()


def _pic_xml(sid, rid, box, name="Logo"):
    return (f'<p:pic {NSDECL}><p:nvPicPr><p:cNvPr id="{sid}" name="{name}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/>'
            f'</p:cNvPicPr><p:nvPr userDrawn="1"/></p:nvPicPr><p:blipFill><a:blip r:embed="{rid}"/><a:stretch>'
            f'<a:fillRect/></a:stretch></p:blipFill><p:spPr>{xfrm(*box)}<a:prstGeom prst="rect"><a:avLst/>'
            f'</a:prstGeom></p:spPr></p:pic>')


def _add_logo(part, spec, name):
    """The logo on one layout: in the footer row of content slides, larger on the cover and closing slides.
    Left off slides with their own background colour (a logo is drawn for a light page)."""
    logo = spec.get("logo")
    if not logo or "bg" in spec.get("overrides", {}).get(name, {}):
        return
    if name in CONTENT:
        box = (M, FOOT_Y + FOOT_H / 2 - logo["h"] / 2, logo["w"], logo["h"])
    else:
        scale = 2.0
        w, h = logo["w"] * scale, logo["h"] * scale
        box = (SLIDE_W - M - w, SLIDE_H - 0.5 - h, w, h)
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

    layout_parts = [l.part for l in master.slide_layouts]
    assert len(layout_parts) == len(LAYOUTS) == 11
    # Keep the master's existing layout relationships (and ids), in LAYOUTS order.
    lst = master._element.find(f"{{{NS_P}}}sldLayoutIdLst")
    id_lst = etree.tostring(lst).decode()
    mpart._element = parse_xml(master_xml(spec, id_lst).encode())
    rid_to_part = {r.rId: r.target_part for r in mpart.rels.values() if r.reltype == RT.SLIDE_LAYOUT}
    ordered = [rid_to_part[el.get(f"{{{NS_R}}}id")] for el in mpart._element.find(f"{{{NS_P}}}sldLayoutIdLst")]
    for part, (name, ltype, footed, phs) in zip(ordered, LAYOUTS):
        part._element = parse_xml(layout_xml(spec, name, ltype, footed, phs).encode())
        _add_logo(part, spec, name)

    thumb = thumbnail(spec)
    for part in prs.part.package.iter_parts():
        if str(part.partname) == "/docProps/app.xml":
            part._blob = APP_XML.format(label=escape(spec["label"])).encode()
        elif str(part.partname) == "/docProps/thumbnail.jpeg" and thumb:
            part._blob = thumb
    cp = prs.core_properties
    cp.title, cp.author, cp.last_modified_by = f"{spec['label']} theme", "Chimaera", "Chimaera"
    cp.subject = f"{spec['look']}. For {spec['for'][0].lower()}{spec['for'][1:]}."
    cp.revision = 1
    return prs


def verify_template(path):
    prs = Presentation(str(path))
    assert len(prs.slides) == 0, f"{path}: has slides"
    names = [l.name for l in prs.slide_layouts]
    assert names == [l[0] for l in LAYOUTS], names
    for layout, (name, _, footed, phs) in zip(prs.slide_layouts, LAYOUTS):
        got = {(p.placeholder_format.idx) for p in layout.placeholders}
        want = {p[0] for p in phs} | ({11, 12} if footed else set())
        assert got == want, f"{name}: placeholders {got} != {want}"
        sids = [int(e.get("id")) for e in layout._element.iter(f"{{{NS_P}}}cNvPr")]
        assert len(sids) == len(set(sids)), f"{name}: duplicate shape ids"


def layouts_table():
    out = []
    for name, _, footed, phs in LAYOUTS:
        items = [{"idx": idx, "type": ph_type or "obj", "name": ph_name, "purpose": PURPOSE[role],
                  "box": {"x": emu(b[0]), "y": emu(b[1]), "w": emu(b[2]), "h": emu(b[3])}}
                 for idx, ph_type, ph_name, role, b in phs]
        out.append({"name": name, "footer": footed, "placeholders": items})
    return {"slide": {"width": 12192000, "height": 6858000}, "units": "EMU (914400 per inch)",
            "note": "Identical in every theme. Fill placeholders by idx; the footer (idx 11) and slide number "
                    "(idx 12) are set by deck.py, not listed.", "layouts": out}


def pptxgenjs(spec):
    """The theme as pptxgenjs defineSlideMaster data (pptxgenjs can't open a template)."""
    def hexc(name):
        return resolve(spec, name)

    fonts = spec["fonts"]
    masters = []
    for name, _, footed, phs in LAYOUTS:
        o = spec.get("overrides", {}).get(name, {})
        objects = []
        for kind, x, y, w, h, colour in spec["decor"].get(name, []):
            if kind == "rule":
                h = round(h / 72.0, 4)
            objects.append({"rect": {"x": round(x, 3), "y": round(y, 3), "w": round(w, 3), "h": round(h, 4),
                                     "fill": {"color": hexc(colour)}}})
        for idx, ph_type, ph_name, role, (x, y, w, h) in phs:
            s = role_style(spec, role, name)
            opts = {"name": ph_name.lower().replace(" ", "-"),
                    "type": "title" if ph_type in ("title", "ctrTitle") else ("pic" if ph_type is None else "body"),
                    "x": round(x, 3), "y": round(y, 3), "w": round(w, 3), "h": round(h, 3),
                    "fontFace": fonts["major" if s["font"] == "major" else "minor"], "fontSize": s.get("sz", 20),
                    "color": hexc(s["color"]), "align": {"l": "left", "ctr": "center"}[s["algn"]],
                    "valign": {"t": "top", "b": "bottom", "ctr": "middle"}[s["anchor"]], "margin": 0,
                    "lineSpacingMultiple": round(s["ln"] / 100, 2)}
            if s.get("b"):
                opts["bold"] = True
            if s.get("i"):
                opts["italic"] = True
            if s.get("bullets"):
                opts["bullet"] = {"characterCode": format(ord(spec["bullets"][0]), "04X"), "indent": 22}
            prompt = PROMPT[role]
            objects.append({"placeholder": {"options": opts,
                                            "text": prompt if isinstance(prompt, str) else prompt[0]}})
        m = {"title": name, "background": {"color": hexc(o.get("bg", "bg1"))}, "objects": objects}
        if footed:
            sn = small_style(spec)
            m["slideNumber"] = {"x": round(SLDNUM[0], 3), "y": round(SLDNUM[1], 3), "w": SLDNUM[2], "h": SLDNUM[3],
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


def derive(base: str, name: str, accent=None, title_color=None, heading_font=None, body_font=None,
           chart_colors=None, logo=None, notes=None, background=None, text_color=None, title_size=None,
           body_size=None, title_bold=None, title_rule=None, cover=None, bullets=None):
    """A theme from a curated one, changed by what a brand or a description asks for.

    Everything is optional except base and name: background and text colours, an accent,
    fonts, title and body sizes, bold titles, a rule under titles, coloured or plain cover
    slides (title, section, closing), bullet characters, chart colours and a logo. The
    layouts and placeholder idx never change.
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
        t["title"]["sz"] = size
        for role in ("cover-title", "section-title", "closing-title"):
            t[role]["sz"] = round(size * 1.33)
    if body_size:
        size = int(body_size)
        if not 16 <= size <= 32:
            raise ThemeError("--body-size is 16 to 32 points (under 16 is too small to read in a room)")
        t["body"], t["body2"] = size, max(14, size - 4)
    bold = _yes(title_bold)
    if bold is not None:
        for role in TITLE_ROLES:
            t[role]["b"] = bold
    if bullets:
        marks = [b.strip() for b in str(bullets).split(",") if b.strip()]
        if not marks or any(len(b) > 2 for b in marks):
            raise ThemeError("--bullets is one or two characters, comma-separated, e.g. '•,–'")
        spec["bullets"] = (marks[0], marks[1] if len(marks) > 1 else marks[0])

    rule = _yes(title_rule)
    if rule is not None:
        for name_ in CONTENT:
            items = [d for d in spec["decor"].get(name_, []) if not (d[0] == "rule" and d[2] == RULE_Y)]
            if rule:
                items.insert(0, ("rule", M, RULE_Y, CW, 1.5 if base != "classic" else 0.75,
                                 "accent1" if base != "classic" else "tx1"))
            spec["decor"][name_] = items
    if cover:
        cover = cover.strip().lower()
        if cover not in ("plain", "color", "colour"):
            raise ThemeError("--cover is plain or color")
        roles = {"Title": ("cover-title", "subtitle"), "Section": ("section-title", "section-label"),
                 "Closing": ("closing-title", "closing-body")}
        rule_y = {"Title": COVER_RULE_Y, "Section": 3.08, "Closing": COVER_RULE_Y}
        for layout, (r1, r2) in roles.items():
            o = spec.setdefault("overrides", {}).setdefault(layout, {})
            if cover == "plain":
                o.pop("bg", None)
                o["text"] = {r2: "accent1"} if layout == "Section" else {}
                spec["decor"][layout] = [("rule", M, rule_y[layout], CW, 1.5, "accent1")]
            else:
                o["bg"] = "accent1"
                o["text"] = {r1: "bg1", r2: "bg1"}
                spec["decor"][layout] = [("rule", M, rule_y[layout], 1.2, 3.0, "bg1")]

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
    verify_template(out)
    if sample:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        from deck import open_theme  # noqa: F401  (fails early with a clear error when python-pptx is missing)
        sample_deck(out, sample, story="research" if spec.get("base") in ("academic", "classic") else "general")
    return rows, cvd


def sample_deck(template: Path, out: Path, story: str = "research", footer: str | None = None):
    """One slide per layout, real-looking content, native charts: to see a theme."""
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from deck import add, add_chart, add_table, open_theme

    research = story == "research"
    prs = open_theme(str(template), footer=footer or (
        "A. Researcher  ·  Annual Meeting 2026" if research else "Q3 review  ·  November 2026"))
    if research:
        add(prs, "Title", title="Night temperature sets flowering time in Arabidopsis",
            p1=["A. Researcher, B. Colleague, C. Principal Investigator",
                "Department of Plant Biology  ·  Annual Meeting 2026"])
        add(prs, "Section", title="Results", p1="Part 2")
        add(prs, "Title and Content", title="Plants with cool nights flowered 11 days later", p1=[
            "Same day length and day temperature in both chambers",
            "The delay held across three independent sowings",
            "No delay in the flc-3 mutant: FLC is required", ("n = 96 plants per condition", 1)])
        add(prs, "Two Content", title="Experimental design",
            p1=["Growth conditions", ("16 h days at 22 °C", 1), ("Nights at 12 °C or 22 °C", 1)],
            p2=["Lines and readouts", ("Col-0 wild type and flc-3", 1), ("Days to bolting, leaf number", 1)])
        add(prs, "Comparison", title="Two models fit the timing; only one fits the mutant",
            p1="Model A: slower growth", p2=["Predicts a delay in every genotype", "Rejected: flc-3 is not delayed"],
            p3="Model B: FLC repression", p4=["Predicts no delay without FLC", "Consistent with all three sowings"])
        s = add(prs, "Title Only", title="Growth conditions and sample sizes")
        add_table(s, [["Condition", "Day / night", "Genotypes", "Plants"],
                      ["Warm nights", "22 °C / 22 °C", "Col-0, flc-3", "96"],
                      ["Cool nights", "22 °C / 12 °C", "Col-0, flc-3", "96"],
                      ["Night series", "22 °C / 10–22 °C", "Col-0, flc-3", "112"]], widths=[2, 2, 2, 1])
        s = add(prs, "Figure", title="The colder the night, the later the flowering",
                p2="Figure 1. Days to bolting against night temperature; mean of 16 plants per point.")
        ch = add_chart(s, 1, "scatter", None, {
            "Col-0": [(10, 44.5), (12, 42.1), (14, 39.8), (16, 37.4), (18, 35.0), (20, 33.1), (22, 31.2)],
            "flc-3": [(10, 31.0), (12, 31.4), (14, 30.8), (16, 31.2), (18, 30.9), (20, 31.1), (22, 30.6)]})
        ch.value_axis.minimum_scale, ch.value_axis.maximum_scale = 25, 50
        s = add(prs, "Figure and Text", title="FLC expression rises within two cold nights",
                p2=["qPCR on leaf tissue, three biological replicates", "Expression plateaus after day 4",
                    "The timing matches the flowering delay"])
        add_chart(s, 1, "column", ["Day 0", "Day 1", "Day 2", "Day 4", "Day 8"],
                  {"12 °C nights": [1.0, 1.6, 2.8, 3.4, 3.5], "22 °C nights": [1.0, 1.1, 0.9, 1.0, 1.1]})
        s = add(prs, "Two Figures", title="Leaf number and bolting time agree",
                p2="Figure 2. Rosette leaves at bolting.", p4="Figure 3. Days to bolting.")
        add_chart(s, 1, "column", ["Col-0", "flc-3"], {"22 °C": [12.1, 11.8], "12 °C": [16.4, 12.0]})
        add_chart(s, 3, "column", ["Col-0", "flc-3"], {"22 °C": [31.2, 30.6], "12 °C": [42.1, 31.4]})
        add(prs, "References", title="References", p1=[
            "Michaels SD, Amasino RM. FLOWERING LOCUS C encodes a novel MADS domain protein that acts as a "
            "repressor of flowering. Plant Cell. 1999;11:949–956.",
            "Balasubramanian S, et al. Potent induction of Arabidopsis thaliana flowering by elevated growth "
            "temperature. PLoS Genet. 2006;2:e106.",
            "Kumar SV, et al. Transcription factor PIF4 controls the thermosensory activation of flowering. "
            "Nature. 2012;484:242–245."])
        add(prs, "Closing", title="Thank you  ·  Questions?",
            p1=["Funded by the Plant Science Foundation", "a.researcher@example.org"])
    else:
        add(prs, "Title", title="Checkout, simplified",
            p1=["Q3 results and a proposal for Q4", "Payments team  ·  4 November 2026"])
        add(prs, "Section", title="What changed in Q3", p1="Part 1")
        add(prs, "Title and Content", title="The redesign lifted checkout conversion by four points", p1=[
            "Median time to pay fell from 94 to 51 seconds",
            "Drop-off at the address step halved once autofill shipped",
            "Payment-error tickets fell 38% quarter on quarter",
            ("Mobile gained most: +6.1 points, against +2.2 on desktop", 1)])
        add(prs, "Two Content", title="Two constraints now limit further gains",
            p1=["Three payment providers", ("Each needs its own retry and fraud logic", 1),
                ("Provider outages touched 1 in 40 checkouts", 1)],
            p2=["A legacy tax service", ("Adds 900 ms to every price quote", 1),
                ("Blocks launch in two new markets", 1)])
        add(prs, "Comparison", title="One provider costs less and fails less",
            p1="Keep three providers",
            p2=["€2.1M a year in fees and upkeep", "Three integrations to test", "Failover rarely exercised"],
            p3="Move to one provider",
            p4=["€0.7M a year after the volume discount", "One integration, one fraud model",
                "99.99% uptime in contract"])
        s = add(prs, "Title Only", title="The migration takes four steps over two quarters")
        add_table(s, [["Step", "When", "What"],
                      ["Sign", "November", "Contract and sandbox access"],
                      ["Shadow", "December", "Mirror 5% of traffic, compare outcomes"],
                      ["Ramp", "January–February", "Market by market, smallest first"],
                      ["Retire", "March", "Switch off the old providers"]], widths=[1, 1.4, 3])
        s = add(prs, "Figure", title="Conversion climbed every month after the June launch",
                p2="Checkout conversion by device, January to September 2026.")
        months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep"]
        ch = add_chart(s, 1, "line", months, {
            "Mobile": [38.2, 38.0, 38.6, 38.4, 38.9, 41.5, 43.0, 44.1, 44.5],
            "Desktop": [52.1, 52.4, 51.9, 52.3, 52.6, 53.4, 54.0, 54.3, 54.5]}, number_format='0"%"')
        ch.value_axis.minimum_scale, ch.value_axis.maximum_scale = 30, 60
        s = add(prs, "Figure and Text", title="Mobile drop-off fell at every step",
                p2=["Address autofill removed the largest drop", "Wallet payments cut card-entry errors",
                    "The review step barely moved: next to fix"])
        add_chart(s, 1, "column", ["Cart", "Address", "Payment", "Review"],
                  {"Before": [18, 24, 15, 6], "After": [14, 11, 9, 5]}, number_format='0"%"', labels=True)
        s = add(prs, "Two Figures", title="Both regions improved",
                p2="Europe: conversion by quarter.", p4="North America: conversion by quarter.")
        add_chart(s, 1, "column", ["Q1", "Q2", "Q3"], {"Conversion": [41, 42, 46]}, number_format='0"%"', labels=True)
        add_chart(s, 3, "column", ["Q1", "Q2", "Q3"], {"Conversion": [44, 44, 47]}, number_format='0"%"', labels=True)
        add(prs, "References", title="Sources", p1=[
            "Checkout analytics, January–September 2026 (internal dashboard).",
            "Provider contracts and quotes, October 2026.",
            "Customer support ticket export, Q2 and Q3 2026."])
        add(prs, "Closing", title="Decision needed by 20 November",
            p1=["Approve the single-provider migration", "Owner: Payments team  ·  payments@example.com"])
    out.parent.mkdir(parents=True, exist_ok=True)
    prs.save(str(out))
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
            print(f"{key:<10} {t['label']:<10} {t['look']}. For {t['for'].lower()}.")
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
