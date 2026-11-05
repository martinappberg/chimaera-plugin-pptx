"""Generate the PowerPoint plugin's slide themes from themes/specs.py.

    .venv/bin/python themes/build.py            # templates, samples, json
    .venv/bin/python themes/build.py --preview  # + render samples with LibreOffice

Starts from python-pptx's default template (MIT), rewrites its theme, master and
eleven layouts, and writes for each theme into themes/out/:

    <theme>.pptx          the template: one master, eleven layouts, zero slides
    <theme>-sample.pptx   one slide per layout, a short story, a native chart
    <theme>.json          a pptxgenjs defineSlideMaster-ready description
    <theme>-preview.png   contact sheet of the sample (with --preview)

and themes/layouts.json (the shared layout/placeholder table). The templates are
and the json are also copied to agent/skills/decks/themes/.
"""

from __future__ import annotations

import itertools
import json
import math
import shutil
import subprocess
import sys
import tempfile
from io import BytesIO
from pathlib import Path
from xml.sax.saxutils import escape

from lxml import etree
from pptx import Presentation
from pptx.opc.constants import RELATIONSHIP_TYPE as RT
from pptx.oxml import parse_xml

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = HERE / "out"
SKILL_THEMES = ROOT / "agent" / "skills" / "decks" / "themes"
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(ROOT / "agent" / "skills" / "decks" / "scripts"))

import specs  # noqa: E402
from specs import LAYOUTS, PROMPT, PURPOSE, SLIDE_H, SLIDE_W, SLDNUM, THEMES  # noqa: E402

EMU = 914400
NS_A = "http://schemas.openxmlformats.org/drawingml/2006/main"
NS_P = "http://schemas.openxmlformats.org/presentationml/2006/main"
NS_R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
NSDECL = f'xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"'
SOFFICE = "/Applications/LibreOffice.app/Contents/MacOS/soffice"


def emu(inches: float) -> int:
    return int(round(inches * EMU))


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


def check_colors(name, spec):
    """Assert every text/background pair the theme defines. Returns a report."""
    rows = []

    def need(label, fg, bg, floor):
        ratio = contrast(resolve(spec, fg), resolve(spec, bg))
        rows.append((label, fg, bg, round(ratio, 2), floor))
        assert ratio >= floor, f"{name}: {label} {fg} on {bg} = {ratio:.2f} < {floor}"

    for bg in ("bg1", "bg2"):
        need("title", "tx1", bg, 4.5)
        need("body", "tx2", bg, 4.5)
        need("accent as text", "accent1", bg, 4.5)
        need("hyperlink", "#" + spec["colors"]["hlink"], bg, 4.5)
        need("followed hyperlink", "#" + spec["colors"]["folHlink"], bg, 4.5)
        for i in range(1, 7):  # chart marks: WCAG 1.4.11 non-text contrast
            need(f"accent{i} as a chart mark", f"accent{i}", bg, 3.0)
    for layout, o in spec.get("overrides", {}).items():
        bg = o.get("bg", "bg1")
        for role, fg in o.get("text", {}).items():
            need(f"{layout} {role}", fg, bg, 4.5)
    acc = spec["colors"]["accents"]
    cvd = {"normal (6)": min_delta_e(acc)}
    assert cvd["normal (6)"] >= 20, f"{name}: accents too alike ({cvd})"
    for kind in _CVD:
        cvd[f"{kind} (first 4)"] = min_delta_e(acc[:4], kind)
        cvd[f"{kind} (6)"] = min_delta_e(acc, kind)
        assert cvd[f"{kind} (first 4)"] >= 12, f"{name}: first four accents collide under {kind}"
        assert cvd[f"{kind} (6)"] >= 2.5, f"{name}: accents indistinguishable under {kind}"
    return rows, cvd


# --------------------------------------------------------------------------
# XML pieces
# --------------------------------------------------------------------------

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
    mj = "major"
    text = spec.get("overrides", {}).get(layout, {}).get("text", {})
    colour = lambda default: text.get(role, default)  # noqa: E731
    base = {"algn": "l", "anchor": "t", "font": "minor", "color": colour("tx2"), "ln": 110}
    if role in ("title", "cover-title", "section-title", "closing-title", "statement", "number"):
        s = dict(t[role])
        base.update(font=mj, color=colour("tx1"), ln=92, **s)
        if role == "number":
            base.update(color=colour("accent1"), anchor="b", ln=85)
        if role == "title":
            base["anchor"] = t.get("title_anchor", "t")
        if role in ("cover-title", "closing-title"):
            base["anchor"] = "b"
        if role == "statement":
            base.update(algn="ctr", anchor="b", ln=100)
        return base
    if role == "subtitle":
        base.update(sz=22, ln=120)
    elif role == "kicker":
        base.update(sz=16, b=t.get("kicker_b", True), cap=True, spc=200, color=colour("accent1"), anchor="b")
        if spec["label"] == "Folio":
            base.update(font="major", i=True, cap=False, spc=0, sz=20, b=False)
    elif role == "heading":
        base.update(sz=t["body"], b=True, color=colour("tx1"), anchor="b")
        if spec["label"] == "Folio":
            base.update(font="major", b=False, sz=t["body"] + 2)
    elif role == "attribution":
        base.update(sz=18, algn="ctr", ln=120)
    elif role == "label":
        base.update(sz=24, color=colour("tx1"), ln=115)
    elif role == "caption":
        base.update(sz=16, ln=110)
    elif role == "closing-body":
        base.update(sz=20, ln=130)
    elif role in ("body", "notes"):
        base.update(sz=t["body"] if role == "body" else 18, bullets=True)
    elif role == "figure":
        base.update(sz=t["body"], bullets=True)
    return base


def lst_style(spec, role, layout):
    s = role_style(spec, role, layout)
    if role in ("body", "figure"):
        return "<a:lstStyle/>"  # the master's bodyStyle
    if role == "notes":
        b1, b2 = spec["bullets"]
        return ("<a:lstStyle>" + ppr(1, marL=0.25, indent=-0.25, ln=110, before=10, bullet=b1, bucolor="accent1",
                                     rp=rpr(sz=18)) +
                ppr(2, marL=0.5, indent=-0.25, ln=110, before=4, bullet=b2, bucolor="tx2", rp=rpr(sz=16)) +
                "</a:lstStyle>")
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
        paras = "".join(
            f'<a:p><a:pPr lvl="{n}"/><a:r><a:rPr lang="en-US"/><a:t>{escape(p)}</a:t></a:r></a:p>'
            for n, p in enumerate(prompt))
    else:
        paras = f'<a:p><a:r><a:rPr lang="en-US"/><a:t>{escape(prompt)}</a:t></a:r></a:p>'
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{escape(name)}"/>'
            f'<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph {" ".join(attrs)}/></p:nvPr></p:nvSpPr>'
            f'<p:spPr>{xfrm(*box)}</p:spPr>'
            f'<p:txBody><a:bodyPr vert="horz" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="{s["anchor"]}">'
            f'<a:noAutofit/></a:bodyPr>{lst_style(spec, role, layout_name)}{paras}</p:txBody></p:sp>')


def sldnum_shape(spec, sid, idx, master=False):
    s = sldnum_style(spec)
    lst = (f"<a:lstStyle>{ppr(1, algn='r', rp=rpr(sz=s['sz'], color=s['color'], font=s['font']))}</a:lstStyle>"
           if master else "<a:lstStyle/>")
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="Slide Number"/>'
            f'<p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldNum" sz="quarter" idx="{idx}"/>'
            f'</p:nvPr></p:nvSpPr><p:spPr>{xfrm(*SLDNUM)}</p:spPr>'
            f'<p:txBody><a:bodyPr vert="horz" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="b"/>{lst}'
            f'<a:p><a:fld id="{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}" type="slidenum"><a:rPr lang="en-US"/>'
            f'<a:t>‹#›</a:t></a:fld><a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>')


def sldnum_style(spec):
    return {"sz": 12, "color": "tx2", "font": spec["type"].get("sldnum_font", "minor")}


def decor_shape(sid, item):
    kind, x, y, w, h, colour = item
    name = {"rect": "Accent", "rule": "Rule", "panel": "Figure Panel"}[kind]
    if kind == "rule":
        h = h / 72.0  # points -> inches
    line = '<a:ln w="9525">' + fill("#D5D9E0") + "</a:ln>" if kind == "panel" else "<a:ln><a:noFill/></a:ln>"
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{name} {sid}"/><p:cNvSpPr/><p:nvPr userDrawn="1"/>'
            f'</p:nvSpPr><p:spPr>{xfrm(x, y, w, h)}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{fill(colour)}'
            f'{line}</p:spPr><p:txBody><a:bodyPr rtlCol="0" anchor="ctr"/><a:lstStyle/><a:p>'
            f'<a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>')


def bg_xml(colour):
    return f"<p:bg><p:bgPr>{fill(colour)}<a:effectLst/></p:bgPr></p:bg>"


TREE_HEAD = ('<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr>'
             '<a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/>'
             '</a:xfrm></p:grpSpPr>')


def layout_xml(spec, name, ltype, show_num, phs):
    o = spec.get("overrides", {}).get(name, {})
    shapes, sid = [], 2
    # Decor first so placeholders (and their content) sit above it.
    for item in spec["decor"].get(name, []):
        shapes.append(decor_shape(sid, item))
        sid += 1
    for idx, ph_type, ph_name, role, box in phs:
        shapes.append(ph_shape(spec, name, sid, idx, ph_type, ph_name, role, box))
        sid += 1
    if show_num:
        shapes.append(sldnum_shape(spec, sid, 12))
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
    title_style = f"<p:titleStyle>{ppr(1, ln=92, before=0, rp=title_rpr)}</p:titleStyle>"
    body = ""
    for lvl in range(1, 10):
        if lvl == 1:
            body += ppr(1, marL=0.3, indent=-0.3, ln=110, before=12, bullet=b1, bucolor="accent1",
                        rp=rpr(sz=t["body"], color="tx2", font="minor"))
        else:
            body += ppr(lvl, marL=0.3 + 0.3 * (lvl - 1), indent=-0.3, ln=110, before=6,
                        bullet=b2, bucolor="tx2", rp=rpr(sz=t["body2"] if lvl == 2 else 16, color="tx2", font="minor"))
    other = "".join(ppr(lvl, marL=0.5 * (lvl - 1), rp=rpr(sz=18, color="tx1", font="minor")) for lvl in range(1, 10))
    other = f'<p:otherStyle><a:defPPr><a:defRPr lang="en-US"/></a:defPPr>{other}</p:otherStyle>'
    small = sldnum_style(spec)
    small_rpr = rpr(sz=small["sz"], color=small["color"], font=small["font"])
    shapes = [
        ph_shape(spec, None, 2, 0, "title", "Title Placeholder", "title", specs.TITLE_BOX),
        ph_shape(spec, None, 3, 1, "body", "Text Placeholder", "body",
                 (specs.M, specs.BODY_Y, specs.CW, specs.BODY_BOTTOM - specs.BODY_Y)),
        (f'<p:sp><p:nvSpPr><p:cNvPr id="4" name="Date Placeholder"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>'
         f'<p:nvPr><p:ph type="dt" sz="half" idx="2"/></p:nvPr></p:nvSpPr><p:spPr>{xfrm(8.333, SLDNUM[1], 2.8, SLDNUM[3])}'
         f'</p:spPr><p:txBody><a:bodyPr vert="horz" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="b"/>'
         f'<a:lstStyle>{ppr(1, algn="r", rp=small_rpr)}</a:lstStyle><a:p>'
         f'<a:fld id="{{0E3A2C1B-7D55-4C5E-9C1A-3D8E2B6F4A10}}" type="datetimeFigureOut"><a:rPr lang="en-US"/>'
         f'<a:t>11/4/2026</a:t></a:fld><a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>'),
        (f'<p:sp><p:nvSpPr><p:cNvPr id="5" name="Footer Placeholder"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr>'
         f'<p:nvPr><p:ph type="ftr" sz="quarter" idx="3"/></p:nvPr></p:nvSpPr><p:spPr>{xfrm(specs.M, SLDNUM[1], 7.0, SLDNUM[3])}'
         f'</p:spPr><p:txBody><a:bodyPr vert="horz" lIns="0" tIns="0" rIns="0" bIns="0" rtlCol="0" anchor="b"/>'
         f'<a:lstStyle>{ppr(1, rp=small_rpr)}</a:lstStyle><a:p><a:endParaRPr lang="en-US"/></a:p></p:txBody></p:sp>'),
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
    new_fmt = etree.fromstring(f'<x xmlns:a="{NS_A}">{FMT_SCHEME.format(name=label)}</x>')[0]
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

def thumbnail(spec) -> bytes:
    from PIL import Image, ImageDraw
    w, h = 256, 144
    im = Image.new("RGB", (w, h), "#" + resolve(spec, "bg1"))
    d = ImageDraw.Draw(im)
    s = w / SLIDE_W
    d.rectangle([int(0.8 * s), int(3.2 * s), int(8.5 * s), int(3.75 * s)], fill="#" + resolve(spec, "tx1"))
    d.rectangle([int(0.8 * s), int(4.4 * s), int(1.7 * s), int(4.48 * s)], fill="#" + resolve(spec, "accent1"))
    buf = BytesIO()
    im.save(buf, "JPEG", quality=90)
    return buf.getvalue()


def build_template(key, spec) -> Presentation:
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
    for part, (name, ltype, show_num, phs) in zip(ordered, LAYOUTS):
        part._element = parse_xml(layout_xml(spec, name, ltype, show_num, phs).encode())

    for part in prs.part.package.iter_parts():
        if str(part.partname) == "/docProps/app.xml":
            part._blob = APP_XML.format(label=spec["label"]).encode()
        elif str(part.partname) == "/docProps/thumbnail.jpeg":
            part._blob = thumbnail(spec)
    cp = prs.core_properties
    cp.title, cp.author, cp.last_modified_by = f"{spec['label']} theme", "Chimaera", "Chimaera"
    cp.subject = f"{spec['look']}. For {spec['for'].lower()}."
    cp.revision = 1
    return prs


# --------------------------------------------------------------------------
# layouts.json and the pptxgenjs description
# --------------------------------------------------------------------------

def layouts_table():
    out = []
    for name, ltype, show_num, phs in LAYOUTS:
        items = [{"idx": idx, "type": ph_type or "obj", "name": ph_name, "purpose": PURPOSE[role],
                  "box": {"x": emu(b[0]), "y": emu(b[1]), "w": emu(b[2]), "h": emu(b[3])}}
                 for idx, ph_type, ph_name, role, b in phs]
        out.append({"name": name, "slide_number": show_num, "placeholders": items})
    return {"slide": {"width": 12192000, "height": 6858000}, "units": "EMU (914400 per inch)",
            "note": "Identical in every theme. Fill placeholders by idx; slide-number placeholders "
                    "(type sldNum, idx 12) are not listed.", "layouts": out}


def pptxgenjs(key, spec):
    def hexc(name):
        return resolve(spec, name)

    fonts = spec["fonts"]
    masters = []
    for name, ltype, show_num, phs in LAYOUTS:
        o = spec.get("overrides", {}).get(name, {})
        objects = []
        for kind, x, y, w, h, colour in spec["decor"].get(name, []):
            if kind == "rule":
                h = round(h / 72.0, 4)
            r = {"x": round(x, 3), "y": round(y, 3), "w": round(w, 3), "h": round(h, 4), "fill": {"color": hexc(colour)}}
            if kind == "panel":
                r["line"] = {"color": "D5D9E0", "width": 0.75}
            objects.append({"rect": r})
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
            if s.get("spc"):
                opts["charSpacing"] = round(s["spc"] / 100, 2)
            if s.get("bullets"):
                opts["bullet"] = {"characterCode": format(ord(spec["bullets"][0]), "04X"), "indent": 22}
            prompt = PROMPT[role]
            objects.append({"placeholder": {"options": opts,
                                            "text": prompt if isinstance(prompt, str) else prompt[0]}})
        m = {"title": name, "background": {"color": hexc(o.get("bg", "bg1"))}, "objects": objects}
        if show_num:
            sn = sldnum_style(spec)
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
# Verification and preview
# --------------------------------------------------------------------------

def verify_template(path, spec):
    prs = Presentation(str(path))
    assert len(prs.slides) == 0, f"{path}: has slides"
    names = [l.name for l in prs.slide_layouts]
    assert names == [l[0] for l in LAYOUTS], names
    ids = set()
    for layout, (name, _, show_num, phs) in zip(prs.slide_layouts, LAYOUTS):
        got = {(p.placeholder_format.idx) for p in layout.placeholders}
        want = {p[0] for p in phs} | ({12} if show_num else set())
        assert got == want, f"{name}: placeholders {got} != {want}"
        sids = [int(e.get("id")) for e in layout._element.iter(f"{{{NS_P}}}cNvPr")]
        assert len(sids) == len(set(sids)), f"{name}: duplicate shape ids"
        assert layout.slide_master is prs.slide_masters[0]
    lst = prs.slide_masters[0]._element.find(f"{{{NS_P}}}sldLayoutIdLst")
    for el in lst:
        ids.add(int(el.get("id")))
    assert len(ids) == 11 and min(ids) > 2147483648


def render(pptx_path: Path, outdir: Path, dpi=110):
    """pptx -> pdf (LibreOffice) -> png per slide (pdftoppm). Returns PNG paths."""
    outdir.mkdir(parents=True, exist_ok=True)
    subprocess.run([SOFFICE, "--headless", "-env:UserInstallation=file:///tmp/lo-themes-profile",
                    "--convert-to", "pdf", "--outdir", str(outdir), str(pptx_path)],
                   check=True, capture_output=True, timeout=180)
    pdf = outdir / (pptx_path.stem + ".pdf")
    prefix = outdir / pptx_path.stem
    subprocess.run(["/opt/homebrew/bin/pdftoppm", "-png", "-r", str(dpi), str(pdf), str(prefix)], check=True)
    return sorted(outdir.glob(pptx_path.stem + "-*.png"))


def contact_sheet(pngs, dest: Path, width=1600, cols=3, gap=16, bg="#E6E7EA"):
    from PIL import Image
    tw = (width - gap * (cols + 1)) // cols
    th = round(tw * SLIDE_H / SLIDE_W)
    rows = math.ceil(len(pngs) / cols)
    sheet = Image.new("RGB", (width, rows * th + (rows + 1) * gap), bg)
    for n, p in enumerate(pngs):
        im = Image.open(p).convert("RGB").resize((tw, th), Image.LANCZOS)
        x = gap + (n % cols) * (tw + gap)
        y = gap + (n // cols) * (th + gap)
        sheet.paste(Image.new("RGB", (tw + 2, th + 2), "#C9CCD2"), (x - 1, y - 1))
        sheet.paste(im, (x, y))
    # Slides are flat colour: a 256-colour palette keeps them sharp at a third of the size.
    sheet.quantize(colors=256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).save(dest, optimize=True)


def main(argv):
    OUT.mkdir(exist_ok=True)
    SKILL_THEMES.mkdir(parents=True, exist_ok=True)
    import samples

    (HERE / "layouts.json").write_text(json.dumps(layouts_table(), indent=2) + "\n")
    only = [a for a in argv if not a.startswith("--")]
    for key, spec in THEMES.items():
        if only and key not in only:
            continue
        rows, cvd = check_colors(key, spec)
        prs = build_template(key, spec)
        tpl = OUT / f"{key}.pptx"
        prs.save(str(tpl))
        verify_template(tpl, spec)
        shutil.copy(tpl, SKILL_THEMES / tpl.name)
        (OUT / f"{key}.json").write_text(json.dumps(pptxgenjs(key, spec), indent=2) + "\n")
        shutil.copy(OUT / f"{key}.json", SKILL_THEMES / f"{key}.json")
        sample = OUT / f"{key}-sample.pptx"
        samples.build(key, tpl, sample)
        s = Presentation(str(sample))
        assert len(s.slides) == 11
        worst = min(r[3] for r in rows if r[4] == 4.5)
        print(f"{key}: ok  (lowest text contrast {worst}:1, "
              f"CVD first-4 min dE {min(v for k, v in cvd.items() if 'first 4' in k):.1f})")
        if "--preview" in argv:
            with tempfile.TemporaryDirectory() as tmp:
                pngs = render(sample, Path(tmp))
                assert len(pngs) == 11, f"{key}: rendered {len(pngs)} pages"
                contact_sheet(pngs, OUT / f"{key}-preview.png")
            print(f"{key}: preview -> {OUT / (key + '-preview.png')}")


if __name__ == "__main__":
    main(sys.argv[1:])
