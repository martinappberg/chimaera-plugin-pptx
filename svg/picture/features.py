'''Name the features in an SVG that PowerPoint's own SVG renderer draws wrongly.

scan_svg(svg_bytes) -> [Finding], every feature recognised; warnings(svg_bytes) -> only what a check should warn
about (severity "wrong", and "differs" on request). Pure: no files, no network, no rendering. Everything is driven
by FEATURES below.

Severities come from PowerPoint for Mac 16.115.2 (macOS 27.2.1), 2026-11-28: its slide show (movie export) and PDF
export of the probe decks in svg/picture/probes, compared side by side with each probe's own reference drawing
(svg/picture/README.md, "PowerPoint results"). Vocabulary: "wrong" (PowerPoint draws it wrongly or not at all),
"differs" (small, usually harmless), "ok" (drawn right), "unverified" (not probed). PowerPoint for Windows and
PowerPoint on the web are unverified: they have their own renderers.

The `fallback` column is what the PNG fallback shows: resvg 0.47 as svg_picture.render_png runs it (every href
that is not a #fragment or a raster data: URI removed, an empty resources dir), checked on the probes. "ignored"
means the PNG older apps show is wrong too.
'''

from __future__ import annotations

import re
from collections import Counter
from dataclasses import dataclass

from lxml import etree

MAX_BYTES = 20 * 1024 * 1024

# Fonts that both Windows and macOS PowerPoint have (Helvetica is mapped to Arial on Windows by font substitution).
SAFE_FONTS = {
    "arial", "helvetica", "helvetica neue", "calibri", "cambria", "candara", "consolas", "constantia", "corbel",
    "courier new", "georgia", "segoe ui", "tahoma", "times new roman", "trebuchet ms", "verdana", "aptos",
    "arial black", "arial narrow", "palatino linotype", "book antiqua", "garamond", "century gothic", "symbol",
}
GENERIC_FONTS = {"serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui", "ui-sans-serif",
                 "ui-serif", "ui-monospace", "math", "emoji"}

SEVERITIES = ("wrong", "differs", "ok", "unverified")

# code: (severity, fallback, advice). Detection for each code lives in _detect, keyed by the same code.
FEATURES: dict[str, tuple[str, str, str]] = {
    "fe-drop-shadow": ("wrong", "ok", "feDropShadow makes PowerPoint drop the whole element: write the shadow as feGaussianBlur + feOffset + feMerge, which PowerPoint draws."),
    "filter": ("ok", "ok", "Filters (blur, glow, colour matrix, blur+offset+merge shadow) are drawn by PowerPoint for Mac; Windows is unverified."),
    "mask": ("ok", "ok", "Masks (luminance and black/white) are drawn by PowerPoint for Mac."),
    "clip-path": ("ok", "ok", "Clip paths (convex, non-convex, on groups) are drawn by PowerPoint for Mac."),
    "foreign-object": ("wrong", "ignored", "foreignObject (HTML) is drawn by neither PowerPoint nor the fallback: replace it with <text> and <rect>."),
    "external-font": ("differs", "ignored", "@font-face with a URL is never fetched; PowerPoint falls back to a sans-serif, so text widths change: use a font PowerPoint has."),
    "embedded-font": ("unverified", "ignored", "@font-face with an embedded font: not probed; use a font PowerPoint has, or convert the text to paths."),
    "missing-font": ("differs", "ok", "Font PowerPoint may not have named first: it falls back to a sans-serif, so text widths change; put Arial or Helvetica first."),
    "generic-font": ("differs", "ok", "Generic family only: PowerPoint picks its own face (fantasy differs most); name a real font first, e.g. 'Times New Roman', serif."),
    "external-image": ("wrong", "ignored", "<image>/<feImage> pointing outside the file is not drawn by PowerPoint, and the fallback render is given no file access: embed it as a data: URI."),
    "embedded-image": ("ok", "ok", "Embedded raster images (href or xlink:href) are drawn by PowerPoint."),
    "href-without-xlink": ("ok", "ok", "SVG 2 href without xlink:href is read by PowerPoint for Mac; xlink:href is the safer spelling for older renderers."),
    "css-style-block": ("ok", "ok", "<style> class rules are applied by PowerPoint for Mac."),
    "style-attribute": ("ok", "ok", "style=\"...\" attributes are applied by PowerPoint for Mac."),
    "css-variables": ("wrong", "ignored", "CSS variables (var(--x)) are drawn black by PowerPoint and the fallback: write the resolved colour or length."),
    "current-color": ("ok", "ok", "currentColor is resolved by PowerPoint for Mac."),
    "blend-mode": ("wrong", "ok", "mix-blend-mode is ignored by PowerPoint (drawn as normal): draw the blended colours as plain fills."),
    "text-on-path": ("wrong", "ok", "textPath text is not drawn at all by PowerPoint: set the text on a straight baseline, or convert it to paths."),
    "pattern": ("ok", "ok", "Pattern fills are drawn by PowerPoint for Mac (resvg's tile phase can differ in the fallback)."),
    "marker": ("ok", "ok", "Markers (orient auto, start/mid/end) are drawn by PowerPoint for Mac."),
    "use-symbol": ("ok", "ok", "<use> of symbols and groups is drawn by PowerPoint for Mac."),
    "gradient-transform": ("ok", "ok", "gradientTransform is applied by PowerPoint for Mac."),
    "gradient-spread": ("ok", "ok", "spreadMethod reflect/repeat is applied by PowerPoint for Mac."),
    "gradient-focus": ("wrong", "ok", "Radial gradient focus (fx/fy) is ignored by PowerPoint (highlight drawn centred): move cx/cy instead, or accept a centred highlight."),
    "text-baseline": ("wrong", "ok", "dominant-baseline/alignment-baseline is ignored by PowerPoint (text sits on the alphabetic baseline): drop it and set y for the alphabetic baseline."),
    "text-glyph-rotate": ("wrong", "ok", "The per-glyph rotate attribute is ignored by PowerPoint: place turned letters as separate <text> elements with a transform."),
    "text-layout": ("differs", "ok", "tspan dx/dy, letter-spacing, word-spacing, textLength: dx/dy are right in PowerPoint; letter-spacing is applied with slightly different word gaps."),
    "paint-order": ("wrong", "ok", "paint-order is ignored by PowerPoint (a halo covers the letters): draw the stroke as a separate copy behind the filled shape or text."),
    "non-scaling-stroke": ("wrong", "ignored", "vector-effect non-scaling-stroke is ignored by PowerPoint and the fallback: apply the transform to the path data and give the final stroke width."),
    "nested-svg": ("ok", "ok", "Nested <svg> viewports with preserveAspectRatio are drawn by PowerPoint for Mac."),
    "viewbox-offset": ("ok", "ok", "A viewBox with a non-zero origin is honoured by PowerPoint for Mac."),
    "no-intrinsic-size": ("ok", "ok", "A root <svg> without width/height is placed by its viewBox in PowerPoint for Mac."),
    "bad-viewbox": ("unverified", "ignored", "The viewBox is not four numbers with a positive width and height: write viewBox=\"0 0 w h\"."),
    "unparsable": ("wrong", "ignored", "The SVG did not parse as XML (or is over the size cap): fix it before inserting."),
}



@dataclass(frozen=True)
class Finding:
    code: str
    count: int
    severity: str
    fallback: str
    advice: str

    def line(self) -> str:
        return f"{self.code} x{self.count} [{self.severity}]: {self.advice}"


def _local(el) -> str:
    return etree.QName(el).localname if isinstance(el.tag, str) else ""


def _style_decls(style: str) -> dict[str, str]:
    out = {}
    for decl in style.split(";"):
        if ":" in decl:
            k, v = decl.split(":", 1)
            out[k.strip().lower()] = v.strip()
    return out


def _families(value: str) -> list[str]:
    return [f.strip().strip("'\"").strip().lower() for f in value.split(",") if f.strip()]


def _font_codes(value: str) -> list[str]:
    fams = _families(value)
    if not fams:
        return []
    first = fams[0]
    if first in GENERIC_FONTS:
        return ["generic-font"]
    if first in SAFE_FONTS:
        return []
    return ["missing-font"]


def _font_shorthand_family(value: str) -> str | None:
    """The family list of a CSS `font:` shorthand: everything after the size (and optional /line-height)."""
    m = re.search(r"(?:^|\s)[\d.]+(?:px|pt|em|rem|%|ex|ch|in|cm|mm|pc|q)?(?:\s*/\s*\S+)?\s+(.+)$", value.strip(), re.I)
    return m.group(1) if m else None


PAINT_DEFAULT = ["fill", "stroke", "markers"]


def _paint_order_differs(value: str) -> bool:
    """Only an order that differs from fill, stroke, markers changes the drawing ("normal" is that order)."""
    toks = [t for t in value.lower().split() if t in PAINT_DEFAULT]
    order = toks + [t for t in PAINT_DEFAULT if t not in toks]
    return order != PAINT_DEFAULT


def _decl_codes(d: dict[str, str], c: Counter, text: bool) -> None:
    """Codes from property declarations, shared by attributes, style="" and <style> rules.

    `text` says whether the declarations can reach text (a text element, or an ancestor of one, or a CSS rule),
    because baseline and spacing properties are inherited down to the text that they move.
    """
    for prop, code in (("filter", "filter"), ("mask", "mask"), ("clip-path", "clip-path")):
        if d.get(prop, "none").lower() != "none":
            c[code] += 1
    if any(d.get(m, "none").lower() != "none" for m in ("marker-start", "marker-mid", "marker-end", "marker")):
        c["marker"] += 1
    if d.get("mix-blend-mode", "normal").lower() != "normal":
        c["blend-mode"] += 1
    if _paint_order_differs(d.get("paint-order", "normal")):
        c["paint-order"] += 1
    if d.get("vector-effect", "none").lower() == "non-scaling-stroke":
        c["non-scaling-stroke"] += 1
    if text:
        if any(d.get(p, "").lower() not in ("", "normal", "auto", "0", "baseline")
               for p in ("letter-spacing", "word-spacing", "baseline-shift")):
            c["text-layout"] += 1
        if any(d.get(p, "").lower() not in ("", "auto", "alphabetic", "baseline", "inherit")
               for p in ("dominant-baseline", "alignment-baseline")):
            c["text-baseline"] += 1
    vals = " ".join(d.values())
    if "var(--" in vals.replace(" ", "") or any(k.startswith("--") for k in d):
        c["css-variables"] += 1
    if "currentcolor" in vals.lower():
        c["current-color"] += 1
    families = [d["font-family"]] if "font-family" in d else []
    if "font" in d and (fam := _font_shorthand_family(d["font"])):
        families.append(fam)
    for fam in families:
        for code in _font_codes(fam):
            c[code] += 1


TEXT_TAGS = ("text", "tspan", "textPath")


def _detect(root) -> Counter:
    c: Counter = Counter()
    xlink = "{http://www.w3.org/1999/xlink}href"
    css_text = []
    skip = set()
    for el in root.iter():
        if _local(el) == "foreignObject":
            # HTML inside foreignObject is reported once as foreign-object, not feature by feature.
            skip.update(d for d in el.iterdescendants())
    for el in root.iter():
        if el in skip or not isinstance(el.tag, str):
            continue
        tag = _local(el)
        attrs = {etree.QName(k).localname if k != xlink else "xlink:href": v for k, v in el.attrib.items()}
        style = attrs.get("style")
        if style is not None:
            c["style-attribute"] += 1
        props = {k.lower(): v for k, v in attrs.items()}
        props.update(_style_decls(style or ""))
        if tag == "style":
            css_text.append(el.text or "")
            c["css-style-block"] += 1
        if tag == "foreignObject":
            c["foreign-object"] += 1
        if tag == "textPath":
            c["text-on-path"] += 1
        if tag == "pattern":
            c["pattern"] += 1
        if tag == "use":
            c["use-symbol"] += 1
        if tag == "svg" and el is not root:
            c["nested-svg"] += 1
        if tag == "feDropShadow":
            c["fe-drop-shadow"] += 1
        if tag in ("linearGradient", "radialGradient"):
            if "gradientTransform" in attrs:
                c["gradient-transform"] += 1
            if attrs.get("spreadMethod", "pad") in ("reflect", "repeat"):
                c["gradient-spread"] += 1
            if tag == "radialGradient" and ("fx" in attrs or "fy" in attrs):
                c["gradient-focus"] += 1
        if tag in ("image", "feImage"):
            href = (attrs.get("xlink:href") or attrs.get("href") or "").strip()
            if href.startswith("data:"):
                c["embedded-image"] += 1
            elif href and not href.startswith("#"):
                c["external-image"] += 1
        if "href" in attrs and "xlink:href" not in attrs and tag in ("use", "image", "feImage", "textPath", "a",
                                                                       "pattern", "linearGradient",
                                                                       "radialGradient", "filter"):
            c["href-without-xlink"] += 1
        if tag in ("text", "tspan"):
            if "dx" in attrs or "dy" in attrs or "textLength" in attrs:
                c["text-layout"] += 1
            if "rotate" in attrs:
                c["text-glyph-rotate"] += 1
        reaches_text = tag in TEXT_TAGS or any(_local(d) in TEXT_TAGS for d in el.iterdescendants())
        _decl_codes(props, c, reaches_text)
    _detect_css("\n".join(css_text), c)
    vb = root.get("viewBox")
    if vb is not None:
        try:
            nums = [float(n) for n in re.split(r"[\s,]+", vb.strip())]
        except ValueError:
            nums = []
        if len(nums) != 4 or nums[2] <= 0 or nums[3] <= 0:
            c["bad-viewbox"] += 1
        elif nums[0] != 0 or nums[1] != 0:
            c["viewbox-offset"] += 1
    w, h = root.get("width"), root.get("height")
    if not w or not h or "%" in w or "%" in h:
        c["no-intrinsic-size"] += 1
    return c


def _detect_css(css: str, c: Counter) -> None:
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    for block in re.findall(r"@font-face\s*\{([^}]*)\}", css, flags=re.I):
        for url in re.findall(r"url\(\s*['\"]?([^'\")]+)", block, flags=re.I):
            c["embedded-font" if url.strip().startswith("data:") else "external-font"] += 1
    rules = re.sub(r"@font-face\s*\{[^}]*\}", "", css, flags=re.I)
    for body in re.findall(r"\{([^}]*)\}", rules):
        _decl_codes(_style_decls(body), c, True)


def scan_svg(svg_bytes: bytes, severities: tuple[str, ...] | None = None) -> list[Finding]:
    """Findings in FEATURES order, all of them, or only those whose severity is in `severities`."""
    if len(svg_bytes) > MAX_BYTES:
        counts = Counter({"unparsable": 1})
    else:
        parser = etree.XMLParser(resolve_entities=False, no_network=True, load_dtd=False, huge_tree=False)
        try:
            counts = _detect(etree.fromstring(svg_bytes, parser))
        except (etree.XMLSyntaxError, ValueError):
            counts = Counter({"unparsable": 1})
    found = [Finding(code, counts[code], *FEATURES[code]) for code in FEATURES if counts[code]]
    return found if severities is None else [f for f in found if f.severity in severities]


def warnings(svg_bytes: bytes, include_differs: bool = False) -> list[Finding]:
    """What a check should warn about: features PowerPoint draws wrongly (and, on request, slightly differently)."""
    return scan_svg(svg_bytes, ("wrong", "differs") if include_differs else ("wrong",))


if __name__ == "__main__":
    import sys

    for path in sys.argv[1:]:
        with open(path, "rb") as f:
            found = scan_svg(f.read())
        print(f"{path}: {', '.join(f'{x.code} ({x.severity})' for x in found) or 'nothing recognised'}")
