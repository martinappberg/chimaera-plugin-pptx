"""Write the five hand-made schematic figures of the SVG test set into schematics/.

    python svg/testset/make_schematics.py

Each figure is 640 x 360 user units (16:9, so it fills the slide) and names in its <title> the SVG features it
tests, so a bad score points at a feature, not at a mystery. Text is Arial. The illustrated figure draws its
scatter of small parts from a fixed seed, so the output is the same bytes every time.
"""
import math
import random
from pathlib import Path

OUT = Path(__file__).resolve().parent / "schematics"
HEAD = ('<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="640" height="360" '
        'viewBox="0 0 640 360" font-family="Arial">\n')


def f(x):
    return ("%.2f" % x).rstrip("0").rstrip(".")


def write(name, title, body):
    OUT.mkdir(exist_ok=True)
    svg = HEAD + "  <title>%s</title>\n" % title + body + "</svg>\n"
    (OUT / name).write_text(svg, encoding="utf-8")


def label(x, y, s, anchor="middle", size=9, fill="#333333", extra=""):
    return '  <text x="%s" y="%s" font-size="%s" fill="%s" text-anchor="%s"%s>%s</text>\n' % (
        f(x), f(y), f(size), fill, anchor, extra, s)


# ---- 1. markers ---------------------------------------------------------------------------------------------
def markers():
    d = """  <defs>
    <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto">
      <path d="M0 0 L10 5 L0 10 Z" fill="#333333"/>
    </marker>
    <marker id="arrowRev" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M0 0 L10 5 L0 10 Z" fill="#1F77B4"/>
    </marker>
    <marker id="arrowUser" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="12" markerHeight="12" markerUnits="userSpaceOnUse" orient="auto">
      <path d="M0 0 L10 5 L0 10 Z" fill="#333333"/>
    </marker>
    <marker id="dot" viewBox="0 0 10 10" refX="5" refY="5" markerWidth="5" markerHeight="5">
      <circle cx="5" cy="5" r="4" fill="#D62728" stroke="#FFFFFF" stroke-width="1.5"/>
    </marker>
    <marker id="tbar" viewBox="0 0 4 12" refX="2" refY="6" markerWidth="2" markerHeight="6" orient="auto">
      <rect x="0" y="0" width="4" height="12" fill="#D62728"/>
    </marker>
    <marker id="open" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto">
      <path d="M1 1 L9 5 L1 9" fill="none" stroke="#2CA02C" stroke-width="1.5"/>
    </marker>
    <marker id="diamond" viewBox="0 0 10 10" refX="5" refY="5" markerWidth="5" markerHeight="5" orient="auto">
      <path d="M0 5 L5 0 L10 5 L5 10 Z" fill="#FF7F0E"/>
    </marker>
  </defs>
"""
    b = label(320, 24, "Arrowhead markers on lines and paths", size=14, fill="#000000", extra=' font-weight="bold"')
    # row 1: straight lines
    b += label(20, 62, "straight", anchor="start", size=10, fill="#000000", extra=' font-weight="bold"')
    b += '  <line x1="20" y1="80" x2="120" y2="80" stroke="#333333" stroke-width="1.5" marker-end="url(#arrow)"/>\n'
    b += label(70, 100, "end, orient auto")
    b += '  <line x1="150" y1="80" x2="260" y2="80" stroke="#1F77B4" stroke-width="1.5" marker-start="url(#arrowRev)" marker-end="url(#arrowRev)"/>\n'
    b += label(205, 100, "start+end, auto-start-reverse")
    b += '  <line x1="290" y1="80" x2="390" y2="80" stroke="#333333" stroke-width="4" marker-end="url(#arrow)"/>\n'
    b += label(340, 100, "width 4, strokeWidth units")
    b += '  <line x1="420" y1="80" x2="520" y2="80" stroke="#333333" stroke-width="4" marker-end="url(#arrowUser)"/>\n'
    b += label(470, 100, "width 4, userSpaceOnUse")
    b += '  <line x1="545" y1="105" x2="615" y2="60" stroke="#333333" stroke-width="1.5" marker-end="url(#arrow)"/>\n'
    b += label(615, 112, "diagonal", anchor="end")
    # row 2: curves
    b += label(20, 142, "curved", anchor="start", size=10, fill="#000000", extra=' font-weight="bold"')
    b += '  <path d="M20 200 C50 140 100 140 130 190" fill="none" stroke="#333333" stroke-width="1.5" marker-end="url(#arrow)"/>\n'
    b += label(75, 215, "cubic, end")
    b += '  <path d="M160 190 Q215 130 270 190" fill="none" stroke="#1F77B4" stroke-width="1.5" marker-start="url(#arrowRev)" marker-end="url(#arrowRev)"/>\n'
    b += label(215, 215, "quadratic, both ends")
    b += '  <path d="M300 195 A45 45 0 0 1 390 195" fill="none" stroke="#333333" stroke-width="1.5" marker-end="url(#arrow)"/>\n'
    b += label(345, 215, "arc, end")
    b += '  <path d="M420 190 C450 150 490 210 520 160" fill="none" stroke="#333333" stroke-width="1.5" stroke-dasharray="4 3" marker-end="url(#arrow)"/>\n'
    b += label(470, 215, "dashed cubic")
    b += '  <path d="M545 200 C560 150 600 150 615 170" fill="none" stroke="#2CA02C" stroke-width="1.5" marker-end="url(#open)"/>\n'
    b += label(615, 215, "open head (stroked marker)", anchor="end")
    # row 3: markers with their own paint, mid markers, inherited and CSS markers
    b += label(20, 252, "own paint, mid, inherited", anchor="start", size=10, fill="#000000", extra=' font-weight="bold"')
    b += '  <polyline points="20,320 60,280 100,310 140,270" fill="none" stroke="#555555" stroke-width="1.5" marker-start="url(#dot)" marker-mid="url(#dot)" marker-end="url(#arrow)"/>\n'
    b += label(80, 340, "polyline, red dot start/mid")
    b += '  <line x1="170" y1="295" x2="260" y2="295" stroke="#D62728" stroke-width="2" marker-end="url(#tbar)"/>\n'
    b += label(215, 340, "inhibition T-bar")
    b += '  <path d="M290 310 L340 280 L390 300" fill="none" stroke="#333333" stroke-width="1.5" style="marker-end: url(#diamond); marker-start: url(#diamond)"/>\n'
    b += label(340, 340, "markers set in style")
    b += '  <g stroke="#9467BD" stroke-width="1.5" marker-end="url(#arrow)">\n'
    b += '    <line x1="420" y1="275" x2="510" y2="275"/>\n    <line x1="420" y1="295" x2="510" y2="295"/>\n    <line x1="420" y1="315" x2="510" y2="315"/>\n  </g>\n'
    b += label(465, 340, "marker-end on the group")
    b += '  <polygon points="550,310 580,265 610,310" fill="#EEEEEE" stroke="#333333" marker-mid="url(#diamond)"/>\n'
    b += label(615, 340, "polygon, mid markers", anchor="end")
    write("markers.svg", "Markers: marker-end and marker-start on straight lines and curved paths (cubic, quadratic, arc, "
          "dashed), orient auto and auto-start-reverse, markerUnits strokeWidth and userSpaceOnUse, markers with their own "
          "fill (red dot, T-bar, diamond) and a stroked open head, marker-mid on a polyline, markers set in a style "
          "attribute and inherited from a group, marker-mid on a polygon. Labels: text-anchor start, middle, end.",
          d + b)


# ---- 2. clip paths ------------------------------------------------------------------------------------------
def stripes(x, y, w, h, n=8):
    cols = ["#1F77B4", "#FF7F0E", "#2CA02C", "#D62728", "#9467BD", "#8C564B", "#E377C2", "#17BECF"]
    out = ""
    sw = w / n
    for i in range(n):
        out += '    <rect x="%s" y="%s" width="%s" height="%s" fill="%s"/>\n' % (f(x + i * sw), f(y), f(sw + 0.3), f(h), cols[i % 8])
    out += '    <circle cx="%s" cy="%s" r="%s" fill="#FFFFFF" fill-opacity="0.6"/>\n' % (f(x + w * 0.35), f(y + h * 0.4), f(h * 0.22))
    return out


def clips():
    kidney = ("M40 20 C80 -5 140 10 150 50 C160 90 120 110 95 90 C80 78 70 78 60 92 C35 120 -5 95 5 60 "
              "C10 40 20 30 40 20 Z")
    star = " ".join("%s %s,%s" % ("M" if i == 0 else "L", f(530 + (55 if i % 2 == 0 else 22) * math.cos(math.pi * i / 5 - math.pi / 2)),
                                  f(265 + (55 if i % 2 == 0 else 22) * math.sin(math.pi * i / 5 - math.pi / 2))) for i in range(10)) + " Z"
    d = """  <defs>
    <clipPath id="cConvex"><circle cx="110" cy="110" r="55"/></clipPath>
    <clipPath id="cKidney"><path transform="translate(245 50)" d="%s"/></clipPath>
    <clipPath id="cText"><text x="530" y="140" font-size="64" font-weight="bold" text-anchor="middle">CELL</text></clipPath>
    <clipPath id="cCompound"><circle cx="90" cy="265" r="45"/><circle cx="140" cy="265" r="45"/></clipPath>
    <clipPath id="cBBox" clipPathUnits="objectBoundingBox"><ellipse cx="0.5" cy="0.5" rx="0.5" ry="0.32"/></clipPath>
    <clipPath id="cStar" transform="rotate(10 530 265)"><path d="%s"/></clipPath>
  </defs>
""" % (kidney, star)
    b = label(320, 24, "Clip paths: convex, non-convex, text, compound, on a group, in bounding-box units", size=13, fill="#000000", extra=' font-weight="bold"')
    b += '  <g clip-path="url(#cConvex)">\n' + stripes(50, 50, 120, 120) + "  </g>\n"
    b += label(110, 185, "a  convex circle (one shape)")
    b += '  <g clip-path="url(#cKidney)">\n' + stripes(245, 45, 160, 125) + "  </g>\n"
    b += '  <path transform="translate(245 50)" d="%s" fill="none" stroke="#888888" stroke-width="0.8" stroke-dasharray="3 2"/>\n' % kidney
    b += label(325, 185, "b  kidney (non-convex path)")
    b += '  <g clip-path="url(#cText)">\n' + stripes(430, 70, 200, 85) + "  </g>\n"
    b += label(530, 185, "c  text as the clip")
    b += '  <g clip-path="url(#cCompound)">\n' + stripes(40, 215, 150, 100) + "  </g>\n"
    b += label(115, 335, "d  two circles (compound)")
    b += '  <g clip-path="url(#cBBox)">\n' + stripes(240, 215, 170, 100) + "  </g>\n"
    b += label(325, 335, "e  ellipse on a group, bbox units")
    b += '  <rect x="450" y="210" width="160" height="110" fill="#2CA02C" clip-path="url(#cStar)"/>\n'
    b += '  <circle cx="530" cy="265" r="30" fill="#FFDD57" clip-path="url(#cStar)"/>\n'
    b += label(530, 335, "f  rotated star, per element")
    write("clips.svg", "Clip paths: a single convex circle on a group (a), a non-convex kidney path (b), text as a clip "
          "(c), a compound clip of two circles (d), an ellipse in objectBoundingBox units on a group (e), and a non-convex "
          "star clip with its own transform (rotate) applied to single elements (f). Dashed outline "
          "in (b) marks the intended edge.", d + b)


# ---- 3. gradients and effects ---------------------------------------------------------------------------------
def gradients():
    d = """  <defs>
    <linearGradient id="gRot" x1="0" y1="0" x2="1" y2="0" gradientTransform="rotate(45 0.5 0.5)">
      <stop offset="0" stop-color="#1F77B4"/><stop offset="1" stop-color="#FFDD57"/>
    </linearGradient>
    <linearGradient id="gScale" x1="0" y1="0" x2="1" y2="0" gradientTransform="scale(0.5 1)" spreadMethod="reflect">
      <stop offset="0" stop-color="#D62728"/><stop offset="1" stop-color="#FFFFFF"/>
    </linearGradient>
    <linearGradient id="gMatrix" x1="0" y1="0" x2="1" y2="0" gradientTransform="matrix(0.6 0.4 -0.3 0.8 0.2 0)">
      <stop offset="0" stop-color="#2CA02C"/><stop offset="0.5" stop-color="#FFFFFF"/><stop offset="1" stop-color="#9467BD"/>
    </linearGradient>
    <linearGradient id="gUser" gradientUnits="userSpaceOnUse" x1="500" y1="0" x2="530" y2="0" spreadMethod="repeat">
      <stop offset="0" stop-color="#17BECF"/><stop offset="1" stop-color="#08306B"/>
    </linearGradient>
    <radialGradient id="rFocal" cx="0.5" cy="0.5" r="0.5" fx="0.3" fy="0.3">
      <stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#E4572E"/>
    </radialGradient>
    <radialGradient id="rXform" cx="0.5" cy="0.5" r="0.5" gradientTransform="translate(0.5 0.5) rotate(30) scale(1 0.4) translate(-0.5 -0.5)">
      <stop offset="0" stop-color="#FFDD57"/><stop offset="1" stop-color="#8C564B"/>
    </radialGradient>
    <radialGradient id="rUser" gradientUnits="userSpaceOnUse" cx="385" cy="120" r="30" spreadMethod="reflect">
      <stop offset="0" stop-color="#E377C2"/><stop offset="1" stop-color="#FFFFFF"/>
    </radialGradient>
    <linearGradient id="gStroke" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#D62728"/><stop offset="1" stop-color="#1F77B4"/>
    </linearGradient>
    <linearGradient id="gMask" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#000000"/>
    </linearGradient>
    <filter id="fDrop" x="-30%" y="-30%" width="160%" height="160%">
      <feDropShadow dx="3" dy="3" stdDeviation="2.5" flood-color="#000000" flood-opacity="0.45"/>
    </filter>
    <filter id="fGlow" x="-50%" y="-50%" width="200%" height="200%">
      <feGaussianBlur in="SourceGraphic" stdDeviation="4" result="b"/>
      <feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
    <filter id="fClassic" x="-30%" y="-30%" width="160%" height="160%">
      <feGaussianBlur in="SourceAlpha" stdDeviation="2.5"/>
      <feOffset dx="3" dy="4" result="o"/>
      <feMerge><feMergeNode in="o"/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
    <pattern id="pDots" width="10" height="10" patternUnits="userSpaceOnUse">
      <rect width="10" height="10" fill="#FFF4D6"/>
      <circle cx="5" cy="5" r="2.5" fill="#E4572E"/>
    </pattern>
    <mask id="mFade" maskContentUnits="objectBoundingBox"><rect width="1" height="1" fill="url(#gMask)"/></mask>
    <symbol id="sCell" viewBox="0 0 40 40">
      <circle cx="20" cy="20" r="18" fill="#9ECAE1" stroke="#08519C" stroke-width="2"/>
      <circle cx="17" cy="18" r="7" fill="#6A51A3"/>
    </symbol>
  </defs>
"""
    b = label(320, 22, "Gradients, filters, opacity, pattern, mask, symbol", size=13, fill="#000000", extra=' font-weight="bold"')
    # row 1: linear gradients
    b += '  <rect x="30" y="40" width="100" height="70" fill="url(#gRot)"/>\n' + label(80, 124, "linear, rotate(45)")
    b += '  <rect x="150" y="40" width="100" height="70" fill="url(#gScale)"/>\n' + label(200, 124, "scale(0.5), reflect")
    b += '  <rect x="270" y="40" width="100" height="70" fill="url(#gMatrix)"/>\n' + label(320, 124, "matrix(...), 3 stops")
    b += '  <rect x="390" y="40" width="100" height="70" fill="url(#rUser)"/>\n' + label(440, 124, "radial, user units, reflect")
    b += '  <rect x="510" y="40" width="100" height="70" fill="url(#gUser)"/>\n' + label(560, 124, "linear, user units, repeat")
    # row 2: radial and stroke gradients, symbol
    b += '  <circle cx="80" cy="175" r="35" fill="url(#rFocal)"/>\n' + label(80, 228, "radial, focal point")
    b += '  <rect x="150" y="140" width="100" height="70" fill="url(#rXform)"/>\n' + label(200, 228, "radial, rotate+scale")
    b += '  <circle cx="320" cy="175" r="28" fill="none" stroke="url(#gStroke)" stroke-width="10"/>\n' + label(320, 228, "gradient on a stroke")
    b += '  <use xlink:href="#sCell" x="395" y="145" width="40" height="40"/>\n'
    b += '  <use xlink:href="#sCell" x="440" y="150" width="30" height="30"/>\n'
    b += '  <use xlink:href="#sCell" x="472" y="175" width="20" height="20"/>\n' + label(440, 228, "use of a symbol (x3)")
    b += '  <rect x="510" y="140" width="100" height="70" fill="url(#pDots)" stroke="#333333"/>\n' + label(560, 228, "pattern fill")
    # row 3: filters, opacity, mask
    b += '  <rect x="40" y="255" width="80" height="55" rx="6" fill="#9ECAE1" filter="url(#fDrop)"/>\n' + label(80, 335, "feDropShadow")
    b += '  <rect x="160" y="255" width="80" height="55" rx="6" fill="#FDD0A2" filter="url(#fClassic)"/>\n' + label(200, 335, "blur+offset+merge shadow")
    b += '  <circle cx="320" cy="282" r="24" fill="#FFDD57" filter="url(#fGlow)"/>\n' + label(320, 335, "glow (blur+merge)")
    b += ('  <g opacity="0.5">\n    <circle cx="425" cy="282" r="24" fill="#D62728"/>\n'
          '    <circle cx="455" cy="282" r="24" fill="#1F77B4"/>\n  </g>\n') + label(440, 335, "group opacity 0.5")
    b += '  <rect x="510" y="255" width="100" height="55" fill="#2CA02C" mask="url(#mFade)"/>\n' + label(560, 335, "luminance mask fade")
    write("gradients-effects.svg", "Gradients and effects: linear gradients with gradientTransform rotate, scale "
          "(spreadMethod reflect) and matrix; userSpaceOnUse gradients with spreadMethod repeat and reflect; radial "
          "gradients with a focal point and with gradientTransform rotate+scale; a gradient on a stroke; use of a "
          "symbol with a viewBox (three sizes); a pattern fill; feDropShadow, a blur+offset+merge shadow and a glow "
          "(blur+merge) filter; group opacity over overlapping children; a luminance mask.", d + b)


# ---- 4. shaded illustrated cell ------------------------------------------------------------------------------
def blob(cx, cy, r, k, rng, n=10, aspect=1.35):
    pts = []
    for i in range(n):
        a = 2 * math.pi * i / n
        rr = r * (1 + k * (rng.random() - 0.5))
        pts.append((cx + rr * math.cos(a) * aspect, cy + rr * math.sin(a)))
    d = "M%s %s " % (f((pts[0][0] + pts[-1][0]) / 2), f((pts[0][1] + pts[-1][1]) / 2))
    for i in range(n):
        p, q = pts[i], pts[(i + 1) % n]
        d += "Q%s %s %s %s " % (f(p[0]), f(p[1]), f((p[0] + q[0]) / 2), f((p[1] + q[1]) / 2))
    return d + "Z"


def illustrated():
    rng = random.Random(7)
    cell = blob(300, 185, 120, 0.35, rng, 11)
    nuc = blob(270, 175, 42, 0.25, rng, 8, aspect=1.15)
    d = ["  <defs>"]
    d.append('    <radialGradient id="bg" cx="0.5" cy="0.45" r="0.7"><stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#E8EEF5"/></radialGradient>')
    d.append('    <radialGradient id="cyto" cx="0.5" cy="0.5" r="0.5" fx="0.38" fy="0.32" gradientTransform="translate(0.5 0.5) rotate(-15) scale(1 0.8) translate(-0.5 -0.5)">'
             '<stop offset="0" stop-color="#FFF3E0"/><stop offset="0.7" stop-color="#FFD8A8"/><stop offset="1" stop-color="#F4A261"/></radialGradient>')
    d.append('    <linearGradient id="memb" x1="0" y1="0" x2="1" y2="1" gradientTransform="rotate(20 0.5 0.5)"><stop offset="0" stop-color="#E76F51"/><stop offset="1" stop-color="#9C3D24"/></linearGradient>')
    d.append('    <radialGradient id="nucG" cx="0.5" cy="0.5" r="0.55" fx="0.35" fy="0.3" gradientTransform="matrix(1.1 0.15 -0.1 0.9 -0.03 0)">'
             '<stop offset="0" stop-color="#C8B6E2"/><stop offset="1" stop-color="#5E3C99"/></radialGradient>')
    d.append('    <linearGradient id="hl" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FFFFFF" stop-opacity="0.75"/><stop offset="1" stop-color="#FFFFFF" stop-opacity="0"/></linearGradient>')
    d.append('    <clipPath id="clipCell"><path d="%s"/></clipPath>' % cell)
    d.append('    <clipPath id="clipNuc"><path d="%s"/></clipPath>' % nuc)
    d.append('    <filter id="shadow" x="-20%" y="-20%" width="140%" height="140%"><feDropShadow dx="4" dy="6" stdDeviation="6" flood-color="#5A3A1A" flood-opacity="0.35"/></filter>')
    d.append('    <filter id="glow" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="3" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>')
    d.append('    <marker id="lead" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="5" markerHeight="5" orient="auto"><path d="M0 0 L10 5 L0 10 Z" fill="#333333"/></marker>')
    mito_pos = [(380, 120, 25), (395, 235, -30), (205, 255, 60), (360, 280, 10), (185, 130, -50), (420, 175, 80)]
    for i, _ in enumerate(mito_pos):
        d.append('    <linearGradient id="mg%d" x1="0" y1="0" x2="0" y2="1" gradientTransform="rotate(%d 0.5 0.5)">'
                 '<stop offset="0" stop-color="#F7A072"/><stop offset="1" stop-color="#C0392B"/></linearGradient>' % (i, 15 * i - 30))
        d.append('    <clipPath id="mc%d"><ellipse cx="0" cy="0" rx="22" ry="9"/></clipPath>' % i)
    for i in range(4):
        d.append('    <radialGradient id="vg%d" cx="0.5" cy="0.5" r="0.5" fx="0.3" fy="0.3" gradientTransform="rotate(%d 0.5 0.5)">'
                 '<stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="%s"/></radialGradient>' % (i, 40 * i, ["#2A9D8F", "#E9C46A", "#90BE6D", "#577590"][i]))
    d.append("  </defs>")
    b = ['  <rect x="0" y="0" width="640" height="360" fill="url(#bg)"/>']
    b.append('  <path d="%s" fill="url(#cyto)" stroke="url(#memb)" stroke-width="6" filter="url(#shadow)"/>' % cell)
    # everything inside the cell is clipped to the non-convex cell outline
    b.append('  <g clip-path="url(#clipCell)">')
    for i in range(14):
        y = 80 + i * 18
        b.append('    <path d="M120 %s C200 %s 300 %s 480 %s" fill="none" stroke="#E9A06B" stroke-width="2.2" stroke-opacity="0.55"/>'
                 % (f(y), f(y - 14 + rng.random() * 8), f(y + 12 - rng.random() * 8), f(y + 4)))
    for _ in range(90):
        x, y = 160 + rng.random() * 290, 80 + rng.random() * 210
        b.append('    <circle cx="%s" cy="%s" r="%s" fill="#6D597A"/>' % (f(x), f(y), f(1.2 + rng.random() * 0.8)))
    b.append('    <ellipse cx="250" cy="105" rx="150" ry="26" fill="url(#hl)" transform="rotate(-8 250 105)"/>')
    b.append("  </g>")
    for i, (x, y, a) in enumerate(mito_pos):
        b.append('  <g transform="translate(%d %d) rotate(%d)">' % (x, y, a))
        b.append('    <ellipse cx="0" cy="0" rx="22" ry="9" fill="url(#mg%d)" stroke="#8E2A1D" stroke-width="1.2"/>' % i)
        b.append('    <g clip-path="url(#mc%d)">' % i)
        b.append('      <path d="M-20 0 C-17 -9 -14 9 -11 0 C-8 -9 -5 9 -2 0 C1 -9 4 9 7 0 C10 -9 13 9 16 0 C18 -6 20 4 22 0" fill="none" stroke="#FCE1D4" stroke-width="1.4"/>')
        b.append('      <ellipse cx="-4" cy="-6" rx="16" ry="3" fill="#FFFFFF" fill-opacity="0.45"/>')
        b.append("    </g>")
        b.append("  </g>")
    for i in range(14):
        a = rng.random() * 2 * math.pi
        x, y = 300 + math.cos(a) * (60 + rng.random() * 75), 185 + math.sin(a) * (40 + rng.random() * 55)
        r = 5 + rng.random() * 5
        b.append('  <circle cx="%s" cy="%s" r="%s" fill="url(#vg%d)" stroke="#264653" stroke-width="0.6"/>' % (f(x), f(y), f(r), i % 4))
        b.append('  <ellipse cx="%s" cy="%s" rx="%s" ry="%s" fill="#FFFFFF" fill-opacity="0.7"/>' % (f(x - r * 0.35), f(y - r * 0.4), f(r * 0.35), f(r * 0.2)))
    b.append('  <path d="%s" fill="url(#nucG)" stroke="#3F2A6B" stroke-width="2" filter="url(#glow)"/>' % nuc)
    b.append('  <g clip-path="url(#clipNuc)">')
    for i in range(10):
        b.append('    <path d="M%s %s c10 -6 18 6 28 0 s16 6 26 0" fill="none" stroke="#3F2A6B" stroke-width="1" stroke-opacity="0.5"/>' % (f(225 + rng.random() * 20), f(150 + i * 6)))
    b.append('    <ellipse cx="258" cy="152" rx="40" ry="10" fill="url(#hl)"/>')
    b.append("  </g>")
    b.append('  <circle cx="285" cy="185" r="10" fill="#2D1B4E"/>')
    b.append('  <circle cx="282" cy="181" r="3" fill="#FFFFFF" fill-opacity="0.5"/>')
    # membrane proteins along the outline
    for i in range(28):
        a = 2 * math.pi * i / 28
        x, y = 300 + math.cos(a) * 160, 185 + math.sin(a) * 118
        b.append('  <rect x="%s" y="%s" width="6" height="12" rx="2" fill="#2A9D8F" stroke="#1D6F65" stroke-width="0.6" transform="rotate(%s %s %s)"/>'
                 % (f(x - 3), f(y - 6), f(math.degrees(a) + 90), f(x), f(y)))
    labels = [("Nucleus", 270, 175, 70, 60, "end"), ("Mitochondrion", 380, 120, 560, 60, "start"),
              ("Vesicle", 330, 255, 560, 330, "start"), ("Plasma membrane", 176, 252, 60, 335, "start"),
              ("ER membrane", 440, 205, 560, 200, "start"), ("Ribosomes", 230, 220, 60, 250, "end")]
    for text, x, y, lx, ly, anchor in labels:
        b.append('  <line x1="%d" y1="%d" x2="%d" y2="%d" stroke="#333333" stroke-width="0.8" marker-end="url(#lead)"/>'
                 % (lx, ly - 4, x, y))
        b.append(label(lx, ly - 8, text, anchor=anchor, size=10, fill="#222222").rstrip())
    b.append(label(320, 24, "A eukaryotic cell (shaded illustration)", size=13, fill="#000000", extra=' font-weight="bold"').rstrip())
    write("illustrated-cell.svg", "Shaded illustrated finish (over 150 elements): radial and linear gradients with "
          "gradientTransform (rotate, scale, matrix) and focal points, a gradient stroke, highlights and texture clipped "
          "to non-convex organic outlines (cell, nucleus) and to rotated ellipses (mitochondria cristae), a drop shadow "
          "and a glow filter, semi-transparent highlights, leader lines with arrowhead markers, labels start and end anchored.",
          "\n".join(d) + "\n" + "\n".join(b) + "\n")


# ---- 5. flat pathway -----------------------------------------------------------------------------------------
def pathway():
    d = """  <defs>
    <marker id="arr" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto">
      <path d="M0 0 L10 5 L0 10 Z" fill="#333333"/>
    </marker>
    <marker id="inh" viewBox="0 0 4 12" refX="2" refY="6" markerWidth="2" markerHeight="6" orient="auto">
      <rect width="4" height="12" fill="#C0392B"/>
    </marker>
  </defs>
"""
    b = '  <rect x="20" y="58" width="600" height="18" fill="#F6D7A7"/>\n'
    b += '  <line x1="20" y1="58" x2="620" y2="58" stroke="#C99A4A" stroke-width="1.5"/>\n'
    b += '  <line x1="20" y1="76" x2="620" y2="76" stroke="#C99A4A" stroke-width="1.5"/>\n'
    b += '  <text x="14" y="200" font-size="10" fill="#7A5A1E" text-anchor="middle" transform="rotate(-90 14 200)">Cytoplasm</text>\n'
    b += label(320, 22, "Growth-factor signalling (flat pathway)", size=13, fill="#000000", extra=' font-weight="bold"')
    b += label(630, 71, "plasma membrane", anchor="end", size=8, fill="#7A5A1E")
    boxes = {
        "EGF": (110, 36, "#F4A261"), "EGFR": (110, 67, "#E76F51"), "GRB2": (110, 110, "#90BE6D"),
        "SOS": (190, 110, "#90BE6D"), "RAS": (190, 150, "#43AA8B"), "RAF": (190, 190, "#4D908E"),
        "MEK": (190, 230, "#577590"), "ERK": (190, 270, "#277DA1"), "PI3K": (330, 110, "#F9C74F"),
        "AKT": (430, 150, "#F8961E"), "mTOR": (430, 190, "#F3722C"), "S6K": (430, 230, "#F94144"),
        "FOXO": (540, 150, "#B5838D"), "MYC": (330, 320, "#6D597A"),
    }
    for name, (x, y, col) in boxes.items():
        b += '  <rect x="%d" y="%d" width="56" height="22" rx="6" fill="%s"/>\n' % (x - 28, y - 11, col)
        b += '  <text x="%d" y="%d" font-size="10" fill="#FFFFFF" font-weight="bold" text-anchor="middle" dominant-baseline="central">%s</text>\n' % (x, y, name)
    edges = [("EGF", "EGFR", "arr"), ("EGFR", "GRB2", "arr"), ("GRB2", "SOS", "arr"), ("SOS", "RAS", "arr"),
             ("RAS", "RAF", "arr"), ("RAF", "MEK", "arr"), ("MEK", "ERK", "arr"), ("AKT", "mTOR", "arr"),
             ("mTOR", "S6K", "arr"), ("AKT", "FOXO", "inh")]
    for a, c, m in edges:
        (x1, y1, _), (x2, y2, _) = boxes[a], boxes[c]
        if x1 == x2:
            p = (x1, y1 + 11, x2, y2 - 13)
        elif y1 == y2:
            p = (x1 + 28, y1, x2 - 30, y2)
        else:
            p = (x1, y1 + 11, x2 - 30, y2)
        col = "#C0392B" if m == "inh" else "#333333"
        b += '  <line x1="%d" y1="%d" x2="%d" y2="%d" stroke="%s" stroke-width="1.4" marker-end="url(#%s)"/>\n' % (p + (col, m))
    curves = [
        ("M218 150 C270 150 300 135 330 122", "arr", "#333333", ""),          # RAS -> PI3K
        ("M358 110 C400 110 430 120 430 137", "arr", "#333333", ""),          # PI3K -> AKT
        ("M218 270 C300 270 330 290 330 307", "arr", "#333333", ""),          # ERK -> MYC
        ("M162 270 C100 270 80 140 90 78", "inh", "#C0392B", ' stroke-dasharray="4 3"'),  # ERK feedback on EGFR
        ("M458 230 C520 230 540 110 520 80", "inh", "#C0392B", ' stroke-dasharray="4 3"'),  # S6K feedback
    ]
    for dd, m, col, extra in curves:
        b += '  <path d="%s" fill="none" stroke="%s" stroke-width="1.4" marker-end="url(#%s)"%s/>\n' % (dd, col, m, extra)
    # drug with an inhibition bar
    b += '  <rect x="250" y="216" width="50" height="18" rx="9" fill="#FFFFFF" stroke="#C0392B" stroke-width="1.2"/>\n'
    b += '  <text x="275" y="229" font-size="9" fill="#C0392B" text-anchor="middle">MEKi</text>\n'
    b += '  <line x1="250" y1="225" x2="222" y2="229" stroke="#C0392B" stroke-width="1.4" marker-end="url(#inh)"/>\n'
    # phosphorylation tags
    for x, y in ((218, 222), (218, 262), (458, 142), (138, 60)):
        b += '  <circle cx="%d" cy="%d" r="6" fill="#FFDD57" stroke="#333333" stroke-width="0.6"/>\n' % (x, y)
        b += '  <text x="%d" y="%d" font-size="7" font-weight="bold" text-anchor="middle" dominant-baseline="middle">P</text>\n' % (x, y)
    # tspan with dy (superscript, subscript) and dx (kerning nudge)
    b += '  <text x="330" y="150" font-size="10" fill="#333333" text-anchor="middle">PIP<tspan dy="3" font-size="7">3</tspan><tspan dy="-3" dx="2"> on membrane</tspan></text>\n'
    b += '  <text x="560" y="270" font-size="10" fill="#333333" text-anchor="middle">Ca<tspan dy="-4" font-size="7">2+</tspan><tspan dy="4"> release</tspan></text>\n'
    b += '  <text x="620" y="300" font-size="9" fill="#555555" text-anchor="end"><tspan x="620" dy="0">Dashed: negative</tspan><tspan x="620" dy="11">feedback loops</tspan></text>\n'
    b += label(40, 330, "Arrow: activation", anchor="start", size=9, fill="#333333")
    b += label(40, 344, "Bar: inhibition", anchor="start", size=9, fill="#C0392B")
    b += '  <text x="400" y="320" font-size="9" fill="#555555" text-anchor="start" transform="rotate(-20 400 320)">cell growth, proliferation</text>\n'
    write("pathway.svg", "Flat pathway diagram: rounded-rect nodes with centred labels (dominant-baseline central and "
          "middle), many straight and curved arrows with marker-end, inhibition T-bar markers, dashed feedback curves, "
          "tspan with dy (superscript, subscript) and dx, multi-line text with tspan x/dy, rotated text (-90 and -20 "
          "degrees), text-anchor start, middle and end.", d + b)


def main():
    markers()
    clips()
    gradients()
    illustrated()
    pathway()


if __name__ == "__main__":
    main()
