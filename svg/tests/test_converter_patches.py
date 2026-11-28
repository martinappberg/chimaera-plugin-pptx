"""The patches to upstream's svg2pptx_native.py (third_party/schematic-figure-patches), checked on tiny SVGs by reading
the slide XML they produce. The patches are applied to a temporary copy of the pinned submodule; nothing here needs
LibreOffice or PowerPoint.

Run from the repository root: python -m unittest discover -s svg/tests -t .
"""
import importlib.util
import io
import math
import random
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PATCHES = ROOT / 'third_party' / 'schematic-figure-patches'
UPSTREAM_TOOLS = (ROOT / 'third_party' / 'schematic-figure' / '.claude' / 'skills' / 'schematic-figure' / 'foundation'
                  / 'tools')

try:
    import lxml.etree as etree  # noqa: F401
    import pptx  # noqa: F401
    HAVE_LIBS = True
except ImportError:
    HAVE_LIBS = False

A = '{http://schemas.openxmlformats.org/drawingml/2006/main}'
P = '{http://schemas.openxmlformats.org/presentationml/2006/main}'
conv = None
_tmp = None


def setUpModule():
    global conv, _tmp
    if not HAVE_LIBS:
        raise unittest.SkipTest('python-pptx and lxml are needed')
    if not (UPSTREAM_TOOLS / 'svg2pptx_native.py').exists():
        raise unittest.SkipTest('the schematic-figure submodule is not checked out')
    spec = importlib.util.spec_from_file_location('patches_apply', PATCHES / 'apply.py')
    applier = importlib.util.module_from_spec(spec)
    sys.dont_write_bytecode, keep = True, sys.dont_write_bytecode     # no __pycache__ beside the patches
    try:
        spec.loader.exec_module(applier)
    finally:
        sys.dont_write_bytecode = keep
    _tmp = tempfile.mkdtemp(prefix='svg2pptx-patched-')
    tools = applier.apply(Path(_tmp) / 'patched')
    spec = importlib.util.spec_from_file_location('svg2pptx_native_patched', tools / 'svg2pptx_native.py')
    conv = importlib.util.module_from_spec(spec)
    sys.path.insert(0, str(tools))
    try:
        spec.loader.exec_module(conv)
    finally:
        sys.path.remove(str(tools))


def tearDownModule():
    if _tmp:
        shutil.rmtree(_tmp, ignore_errors=True)


def svg(body, view='0 0 100 100', extra=''):
    return ('<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
            'xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" viewBox="%s" %s>%s</svg>' % (view, extra, body))


class Result:
    def __init__(self, xml, stats, warn, approx, m0):
        self.xml, self.stats, self.warn, self.approx, self.m0 = xml, stats, warn, approx, m0

    def all(self, tag):
        return list(self.xml.iter(tag))

    def named(self, name):
        for c in self.xml.iter(P + 'cNvPr'):
            if c.get('name') == name:
                return c.getparent().getparent()
        return None

    def to_user(self, x, y):
        return (x - self.m0[4]) / self.m0[0], (y - self.m0[5]) / self.m0[3]


def convert(text, **kw):
    """Convert SVG text; check that the deck saves, reopens and is schema-ordered; return the slide XML and counts."""
    from pptx import Presentation
    from pptx.util import Mm
    d = tempfile.mkdtemp(prefix='svg2pptx-case-')
    try:
        path = Path(d) / 'case.svg'
        path.write_text(text, encoding='utf-8')
        prs = Presentation()
        prs.slide_width, prs.slide_height = Mm(conv.SLIDE_W_MM), Mm(conv.SLIDE_H_MM)
        stats, warn, approx = conv.build_slide(prs, path, **kw)
        buf = io.BytesIO()
        prs.save(buf)
        buf.seek(0)
        again = Presentation(buf)
        xml = again.slides[0]._element
        root = conv.etree.parse(str(path)).getroot()
        m0 = conv.Converter(root, None, prs.slide_width, prs.slide_height).m0
    finally:
        shutil.rmtree(d, ignore_errors=True)
    check_order(xml)
    return Result(xml, stats, warn, approx, m0)


# The child order the schema requires (a wrong order makes PowerPoint offer to repair the file).
ORDER = {
    A + 'ln': ['noFill', 'solidFill', 'gradFill', 'pattFill', 'prstDash', 'custDash', 'round', 'bevel', 'miter',
               'headEnd', 'tailEnd', 'extLst'],
    A + 'gradFill': ['gsLst', 'lin', 'path', 'tileRect'],
    P + 'spPr': ['xfrm', 'custGeom', 'prstGeom', 'noFill', 'solidFill', 'gradFill', 'blipFill', 'pattFill', 'grpFill',
                 'ln', 'effectLst', 'effectDag', 'scene3d', 'sp3d', 'extLst'],
    A + 'custGeom': ['avLst', 'gdLst', 'ahLst', 'cxnLst', 'rect', 'pathLst'],
    A + 'rPr': ['ln', 'noFill', 'solidFill', 'gradFill', 'effectLst', 'highlight', 'uLnTx', 'uLn', 'uFillTx', 'uFill',
                'latin', 'ea', 'cs', 'sym', 'hlinkClick'],
    P + 'blipFill': ['blip', 'srcRect', 'tile', 'stretch'],
    P + 'pic': ['nvPicPr', 'blipFill', 'spPr', 'style'],
    P + 'grpSp': None,
}


def check_order(xml):
    for tag, order in ORDER.items():
        for el in xml.iter(tag):
            if order is None:
                kids = [conv.local(k.tag) for k in el]
                assert kids[:2] == ['nvGrpSpPr', 'grpSpPr'], kids
                continue
            idx = [order.index(conv.local(k.tag)) for k in el]
            assert idx == sorted(idx), (tag, [conv.local(k.tag) for k in el])


def custgeom_points(sp, res):
    """The points of a freeform in user units (absolute)."""
    off = sp.find('.//' + A + 'off')
    ox, oy = int(off.get('x')), int(off.get('y'))
    return [res.to_user(ox + int(p.get('x')), oy + int(p.get('y'))) for p in sp.iter(A + 'pt')]


def area(rings):
    return sum(0.5 * sum(r[i][0] * r[(i + 1) % len(r)][1] - r[(i + 1) % len(r)][0] * r[i][1] for i in range(len(r)))
               for r in rings)


class PolygonBoolean(unittest.TestCase):
    """The region boolean that cuts clip paths and rebuilds fills."""

    def sq(self, x, y, w, h):
        return [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]

    def inter(self, a, b):
        rings, ok = conv.boolean_rings(('and', [a, b]))
        self.assertTrue(ok)
        return abs(area(rings))

    def test_nasty_cases(self):
        R = conv.ring_region
        sq = self.sq
        cases = [
            ('overlap', R([sq(0, 0, 10, 10)]), R([sq(5, 5, 10, 10)]), 25),
            ('touching edges', R([sq(0, 0, 10, 10)]), R([sq(10, 0, 10, 10)]), 0),
            ('shared edge part', R([sq(0, 0, 10, 10)]), R([sq(0, 0, 10, 5)]), 50),
            ('clip inside subject', R([sq(0, 0, 10, 10)]), R([sq(2, 2, 3, 3)]), 9),
            ('subject outside', R([sq(0, 0, 10, 10)]), R([sq(20, 20, 3, 3)]), 0),
            ('identical', R([sq(0, 0, 10, 10)]), R([sq(0, 0, 10, 10)]), 100),
            ('shared vertex', R([sq(0, 0, 10, 10)]), R([[(10, 10), (20, 10), (20, 20)]]), 0),
            ('non-convex clip', R([sq(0, 0, 10, 10)]), R([[(0, 0), (10, 0), (10, 4), (4, 4), (4, 10), (0, 10)]]), 64),
            ('hole, evenodd', R([sq(0, 0, 10, 10), sq(3, 3, 4, 4)], 'evenodd'), R([sq(0, 0, 10, 10)]), 84),
            ('same-way hole, nonzero', R([sq(0, 0, 10, 10), sq(3, 3, 4, 4)]), R([sq(0, 0, 10, 10)]), 100),
            ('self-intersecting', R([[(0, 0), (10, 10), (10, 0), (0, 10)]]), R([sq(0, 0, 10, 10)]), 50),
        ]
        for name, a, b, want in cases:
            with self.subTest(name):
                self.assertAlmostEqual(self.inter(a, b), want, places=6)

    def test_result_rings_fill_the_region_point_for_point(self):
        rnd = random.Random(7)
        for grid in (False, True):
            for _ in range(60):
                def poly():
                    n = rnd.randint(3, 8)
                    if grid:
                        return [(rnd.randint(0, 4) * 2.5, rnd.randint(0, 4) * 2.5) for _ in range(n)]
                    return [(rnd.uniform(0, 10), rnd.uniform(0, 10)) for _ in range(n)]
                a = conv.ring_region([poly(), poly()], rnd.choice(['nonzero', 'evenodd']))
                b = conv.ring_region([poly()], rnd.choice(['nonzero', 'evenodd']))
                rings, ok = conv.boolean_rings(('and', [a, b]))
                self.assertTrue(ok)
                for rule in ('nonzero', 'evenodd'):          # the rings mean the same under either rule
                    res = conv.ring_region(rings, rule)
                    for _ in range(150):
                        p = (rnd.uniform(0, 10), rnd.uniform(0, 10))
                        self.assertEqual(conv.region_has(('and', [a, b]), p), conv.region_has(res, p))

    def test_polylines_are_cut_and_edges_kept(self):
        reg = conv.ring_region([self.sq(0, 0, 10, 10)])
        pieces = conv.clip_lines([[(-5, 5), (15, 5)]], reg)
        self.assertEqual(len(pieces), 1)
        self.assertAlmostEqual(pieces[0][0][0], 0.0)
        self.assertAlmostEqual(pieces[0][-1][0], 10.0)
        along = conv.clip_lines([[(0, 0), (10, 0)]], reg)        # on the edge: SVG keeps half the stroke
        self.assertEqual(len(along), 1)
        self.assertEqual(conv.clip_lines([[(20, 20), (30, 30)]], reg), [])

    def test_covers(self):
        reg = conv.ring_region([[(0, 0), (10, 0), (10, 4), (4, 4), (4, 10), (0, 10)]])
        self.assertTrue(conv.region_covers(reg, [self.sq(1, 1, 2, 2)], 'nonzero', []))
        self.assertFalse(conv.region_covers(reg, [self.sq(1, 1, 8, 8)], 'nonzero', []))     # corners in, notch out
        ring = conv.ring_region([self.sq(0, 0, 10, 10), self.sq(4, 4, 2, 2)], 'evenodd')
        self.assertFalse(conv.region_covers(ring, [self.sq(1, 1, 8, 8)], 'nonzero', []))    # the hole cuts it


class Markers(unittest.TestCase):
    MARKER = ('<defs><marker id="m" viewBox="0 0 10 10" refX="10" refY="5" markerWidth="4" markerHeight="4" '
              'orient="auto"><path d="M0 0 L10 5 L0 10 Z" fill="#c00"/></marker></defs>')

    def test_arrowhead_tip_and_angle(self):
        res = convert(svg(self.MARKER + '<line id="arrow1" x1="10" y1="10" x2="70" y2="90" stroke="#000" '
                          'stroke-width="2" marker-end="url(#m)"/>'))
        self.assertEqual(res.stats['markers drawn'], 1)
        group = res.named('arrow1')
        self.assertEqual(conv.local(group.tag), 'grpSp')
        head = res.named('Marker end')
        pts = custgeom_points(head, res)
        # markerUnits strokeWidth: 4 x 2 = 8 units long, tip (refX = 10) on the end point, along the line
        ang = math.atan2(80, 60)
        c, s = math.cos(ang), math.sin(ang)
        want = [(70 + c * (x - 8) - s * (y - 4), 90 + s * (x - 8) + c * (y - 4)) for x, y in ((0, 0), (8, 4), (0, 8))]
        for w in want:
            self.assertLess(min(math.hypot(w[0] - p[0], w[1] - p[1]) for p in pts), 0.02, (w, pts))

    def test_start_reverse_mid_and_curve_tangent(self):
        m = ('<defs><marker id="r" viewBox="0 0 10 10" refX="5" refY="5" markerWidth="3" markerHeight="3" '
             'markerUnits="userSpaceOnUse" orient="auto-start-reverse"><path d="M0 0 L10 5 L0 10 Z"/></marker></defs>')
        res = convert(svg(m + '<path d="M10 50 C10 50 40 20 50 50 L90 50" fill="none" stroke="#000" '
                          'marker-start="url(#r)" marker-mid="url(#r)" marker-end="url(#r)"/>'))
        self.assertEqual(res.stats['markers drawn'], 3)
        start = custgeom_points(res.named('Marker start'), res)
        # the first control point equals the start point: the tangent is towards the second, (30, -30); reversed
        tip = max(start, key=lambda p: (p[0] - 10) * -1 + (p[1] - 50) * 1)
        self.assertGreater(-(tip[0] - 10) + (tip[1] - 50), 0)
        self.assertIsNotNone(res.named('Marker mid'))

    def test_unknown_marker_is_counted(self):
        res = convert(svg('<line x1="0" y1="0" x2="50" y2="50" stroke="#000" marker-end="url(#nope)"/>'))
        self.assertEqual(res.warn['marker: unknown id'], 1)


class Clips(unittest.TestCase):
    def test_non_convex_clip_result_stays_inside(self):
        clip = '<defs><clipPath id="L"><path d="M10 10 H90 V40 H40 V90 H10 Z"/></clipPath></defs>'
        res = convert(svg(clip + '<rect x="0" y="0" width="100" height="100" fill="#06c" clip-path="url(#L)"/>'))
        self.assertEqual(res.stats['shapes cut by a clip path'], 1)
        self.assertEqual(sum(res.warn.values()), 0)
        sps = [sp for sp in res.all(P + 'sp') if sp.find('.//' + A + 'custGeom') is not None]
        self.assertEqual(len(sps), 1)
        pts = custgeom_points(sps[0], res)
        reg = conv.ring_region([[(10, 10), (90, 10), (90, 40), (40, 40), (40, 90), (10, 90)]])
        for p in pts:
            self.assertTrue(any(conv.region_has(reg, (p[0] + dx, p[1] + dy)) for dx in (-0.01, 0, 0.01)
                                for dy in (-0.01, 0, 0.01)), p)
        self.assertAlmostEqual(abs(area([pts])), 80 * 30 + 30 * 50, delta=2)

    def test_clip_with_no_effect_leaves_shape_alone(self):
        clip = '<defs><clipPath id="big"><rect x="0" y="0" width="100" height="100"/></clipPath></defs>'
        res = convert(svg(clip + '<g clip-path="url(#big)"><circle cx="50" cy="50" r="20" fill="#06c"/></g>'))
        self.assertEqual(res.stats['clips with no effect'], 1)
        self.assertEqual(sum(res.warn.values()), 0)
        geoms = [g.get('prst') for g in res.all(A + 'prstGeom')]
        self.assertEqual(geoms, ['ellipse'])

    def test_bounding_box_units_and_text_clip(self):
        clip = ('<defs><clipPath id="t" clipPathUnits="objectBoundingBox"><circle cx="0.5" cy="0.5" r="0.5"/>'
                '</clipPath><clipPath id="txt"><text x="0" y="50">A</text></clipPath></defs>')
        res = convert(svg(clip + '<rect x="20" y="20" width="40" height="40" fill="#06c" clip-path="url(#t)"/>'
                          '<rect x="0" y="0" width="10" height="10" clip-path="url(#txt)"/>'))
        self.assertEqual(res.stats['shapes cut by a clip path'], 1)
        self.assertEqual(res.warn['clip-path dropped (text in a clip path)'], 1)


class Gradients(unittest.TestCase):
    def lin(self, res):
        lin = res.all(A + 'lin')
        self.assertEqual(len(lin), 1)
        return int(lin[0].get('ang')) / 60000.0

    def test_bounding_box_diagonal_on_a_wide_box(self):
        g = ('<defs><linearGradient id="g" x2="1" y2="1"><stop offset="0" stop-color="#f00"/>'
             '<stop offset="1" stop-color="#00f"/></linearGradient></defs>')
        res = convert(svg(g + '<rect x="0" y="0" width="200" height="100" fill="url(#g)"/>', '0 0 200 100'))
        # colour bands run corner to corner: the colour changes along (1/w, 1/h)
        self.assertAlmostEqual(self.lin(res), math.degrees(math.atan2(1 / 100.0, 1 / 200.0)), places=2)
        pos = [int(gs.get('pos')) for gs in res.all(A + 'gs')]
        self.assertEqual((pos[0], pos[-1]), (0, 100000))

    def test_rotated_gradient_angle_and_stops(self):
        g = ('<defs><linearGradient id="g" gradientTransform="rotate(90 0.5 0.5)"><stop offset="0.25" '
             'stop-color="#f00"/><stop offset="0.75" stop-color="#00f"/></linearGradient></defs>')
        res = convert(svg(g + '<rect x="0" y="0" width="100" height="100" fill="url(#g)"/>'))
        self.assertEqual(res.stats['gradient transforms applied'], 1)
        self.assertAlmostEqual(self.lin(res), 90.0, places=2)
        gs = [(int(x.get('pos')), x.find(A + 'srgbClr').get('val')) for x in res.all(A + 'gs')]
        for want in [(0, 'FF0000'), (25000, 'FF0000'), (75000, '0000FF'), (100000, '0000FF')]:
            self.assertIn(want, gs)
        inner = [g for g in gs if 25000 < g[0] < 75000]          # stops for sRGB blending (0018)
        self.assertTrue(inner)
        for p_, c in inner:                                      # positions are written to 1/100000: one level
            want = conv.mix_rgb('FF0000', '0000FF', (p_ - 25000) / 50000.0)
            self.assertLessEqual(max(abs(int(c[i:i + 2], 16) - int(want[i:i + 2], 16)) for i in (0, 2, 4)), 1)

    def test_href_inherits_coordinates_and_repeat(self):
        g = ('<defs><linearGradient id="s"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/>'
             '</linearGradient><linearGradient id="g" xlink:href="#s" x2="0.5" spreadMethod="repeat"/></defs>')
        res = convert(svg(g + '<rect x="0" y="0" width="100" height="100" fill="url(#g)"/>'))
        pos = [int(x.get('pos')) for x in res.all(A + 'gs')]
        self.assertIn(50000, pos)
        self.assertEqual(pos.count(50000), 2)                 # a hard stop where the repeat starts again

    def test_elliptical_radial_is_counted(self):
        g = ('<defs><radialGradient id="e" gradientUnits="userSpaceOnUse" cx="0" cy="0" r="1" '
             'gradientTransform="translate(50 50) rotate(30) scale(40 10)"><stop offset="0" stop-color="#fff"/>'
             '<stop offset="1" stop-color="#000"/></radialGradient></defs>')
        res = convert(svg(g + '<rect x="0" y="0" width="100" height="100" fill="url(#e)"/>'))
        self.assertEqual(res.approx['radial gradient: elliptical, drawn as a circle of the same area'], 1)
        self.assertEqual(len(res.all(A + 'fillToRect')), 1)


class Text(unittest.TestCase):
    def body(self, res):
        sp = [s for s in res.all(P + 'sp') if s.find(P + 'txBody') is not None][0]
        return sp, sp.find(P + 'txBody').find(A + 'bodyPr')

    def test_label_box_never_wraps_or_shrinks_and_keeps_its_anchor(self):
        res = convert(svg('<text x="50" y="50" font-size="10" text-anchor="middle" font-family="Arial">Label</text>'))
        sp, bp = self.body(res)
        self.assertEqual(bp.get('wrap'), 'none')
        for k in ('lIns', 'tIns', 'rIns', 'bIns'):
            self.assertEqual(bp.get(k), '0')
        self.assertIsNotNone(bp.find(A + 'noAutofit'))
        self.assertEqual(bp.get('anchor'), 't')
        self.assertEqual(sp.find('.//' + A + 'pPr').get('algn'), 'ctr')
        off, ext = sp.find('.//' + A + 'off'), sp.find('.//' + A + 'ext')
        cx = res.to_user(int(off.get('x')) + int(ext.get('cx')) / 2.0, 0)[0]
        self.assertAlmostEqual(cx, 50.0, places=2)

    def test_dx_becomes_spacing_after_the_previous_character(self):
        res = convert(svg('<text x="10" y="50" font-size="10">ab<tspan dx="5">cd</tspan></text>'))
        runs = [(r.find(A + 't').text, r.find(A + 'rPr').get('spc')) for r in res.all(A + 'r')]
        self.assertEqual([t for t, _ in runs], ['a', 'b', 'cd'])
        self.assertGreater(int(runs[1][1]), 0)
        self.assertNotIn('tspan dx ignored', res.approx)

    def test_glyph_tspans_on_one_baseline_stay_one_line(self):
        t = ('<text><tspan x="0" y="50" style="font-size:10px;font-family:Arial">1</tspan>'
             '<tspan x="5.56" y="50" style="font-size:10px;font-family:Arial">0</tspan>'
             '<tspan x="11.2" y="46.4" style="font-size:7px;font-family:Arial">2</tspan></text>')
        res = convert(svg(t))
        self.assertEqual(len(res.all(A + 'p')), 1)
        runs = res.all(A + 'r')
        self.assertEqual(''.join(r.find(A + 't').text for r in runs), '102')
        self.assertIsNotNone(runs[-1].find(A + 'rPr').get('baseline'))

    def test_dominant_baseline_moves_the_box(self):
        a = convert(svg('<text x="10" y="50" font-size="10">x</text>'))
        b = convert(svg('<text x="10" y="50" font-size="10" dominant-baseline="central">x</text>'))
        ya = int(a.all(A + 'off')[0].get('y'))
        yb = int(b.all(A + 'off')[0].get('y'))
        self.assertGreater(yb, ya)
        self.assertEqual(b.stats['texts placed by dominant-baseline'], 1)

    def test_halo_is_an_outline_copy_behind(self):
        res = convert(svg('<text id="lab" x="10" y="50" font-size="10" stroke="#fff" stroke-width="3" '
                          'paint-order="stroke">Halo</text>'))
        self.assertEqual(res.stats['text halos (outline copy behind)'], 1)
        self.assertEqual(conv.local(res.named('lab').tag), 'grpSp')
        back = res.named('lab (halo)')
        self.assertIsNotNone(back.find('.//' + A + 'rPr/' + A + 'ln'))


class NamesPaintAndCounts(unittest.TestCase):
    def test_names_from_the_svg(self):
        res = convert(svg('<g inkscape:label="Nucleus"><circle cx="20" cy="20" r="5"/><circle cx="40" cy="20" r="5"/>'
                          '</g><path aria-label="Membrane" d="M0 0 L10 10"/><g><title>Legend</title>'
                          '<rect width="5" height="5"/><rect x="10" width="5" height="5"/></g>'))
        for n in ('Nucleus', 'Membrane', 'Legend'):
            self.assertIsNotNone(res.named(n), n)

    def test_paint_on_the_root_and_current_color(self):
        res = convert(svg('<path d="M10 10 L90 90"/><circle cx="50" cy="50" r="20"/>', extra='fill="none" '
                          'stroke="currentColor" stroke-width="2" color="#1f77b4"'))
        for sp in res.all(P + 'sp'):
            sppr = sp.find(P + 'spPr')
            self.assertIsNotNone(sppr.find(A + 'noFill'))
            self.assertEqual(sppr.find(A + 'ln').find('.//' + A + 'srgbClr').get('val'), '1F77B4')

    def test_theme_colour_mapping(self):
        res = convert(svg('<circle cx="50" cy="50" r="20" fill="currentColor"/><rect width="5" height="5" '
                          'fill="#2ca02c"/>'), theme_colors={'currentColor': 'accent1', '#2ca02c': 'tx1'})
        self.assertEqual(sorted(c.get('val') for c in res.all(A + 'schemeClr')), ['accent1', 'tx1'])

    def test_symbol_use_and_mirrored_picture(self):
        png = ('iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP8z8DAwMDAxMDAwMDAAAANHQEDasKb6QAAAABJRU5ErkJggg==')
        res = convert(svg('<defs><symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="#c00"/>'
                          '</symbol></defs><use xlink:href="#s" x="10" y="10" width="20" height="20"/>'
                          '<image x="50" y="50" width="20" height="20" transform="matrix(1 0 0 -1 0 120)" '
                          'xlink:href="data:image/png;base64,%s"/>' % png))
        self.assertEqual(res.stats['symbols and nested svg drawn'], 1)
        self.assertEqual(res.stats['pictures mirrored (flipV)'], 1)
        self.assertEqual(res.all(P + 'pic')[0].find('.//' + A + 'xfrm').get('flipV'), '1')

    def test_overlapping_subpaths_are_filled_as_svg(self):
        two = 'M0,50 a25,25 0 1,0 50,0 a25,25 0 1,0 -50,0 Z M25,50 a25,25 0 1,0 50,0 a25,25 0 1,0 -50,0 Z'
        res = convert(svg('<path d="%s" fill="#06c"/>' % two))
        self.assertEqual(res.stats['fills rebuilt for their fill-rule'], 1)

    def test_css_rules_apply_and_unsupported_ones_are_counted(self):
        res = convert(svg('<style>.a{fill:#d62728} g > rect {fill:#000}</style><rect class="a" width="10" '
                          'height="10"/>'))
        self.assertEqual(res.all(A + 'srgbClr')[-1].get('val'), 'D62728')
        self.assertEqual(res.warn['CSS rule with an unsupported selector dropped'], 1)

    def test_visible_losses_are_counted(self):
        res = convert(svg('<defs><mask id="k"><rect width="10" height="10" fill="#888"/></mask>'
                          '<filter id="f"><feTurbulence/></filter></defs>'
                          '<rect width="50" height="50" mask="url(#k)"/><rect x="60" width="20" height="20" '
                          'filter="url(#f)"/><circle cx="50" cy="80" r="5" style="mix-blend-mode:multiply"/>'))
        self.assertEqual(res.warn['mask dropped'], 1)
        self.assertEqual(res.warn['filter dropped (feTurbulence)'], 1)
        self.assertEqual(res.warn['mix-blend-mode multiply dropped'], 1)



class NeverFails(unittest.TestCase):
    """The conversion never raises: what goes wrong is counted in warn."""

    def test_css_custom_and_vendor_properties(self):
        res = convert(svg('<style>.v{--c:#ff7f0e;-webkit-font-smoothing:antialiased} .u{fill:var(--c)}'
                          ' .n{fill:var(--missing)}</style><g class="v"><rect class="u" width="10" height="10"/>'
                          '<rect class="n" x="20" width="10" height="10"/></g>'))
        self.assertIn('FF7F0E', [c.get('val') for c in res.all(A + 'srgbClr')])
        self.assertEqual(res.warn['CSS var() with no value dropped (fill)'], 1)

    def test_root_variable_and_fallback(self):
        res = convert(svg('<style>:root{--a:#123456}</style><rect width="10" height="10" style="fill:var(--a)"/>'
                          '<rect x="20" width="10" height="10" fill="var(--b, #654321)"/>'))
        vals = [c.get('val') for c in res.all(A + 'srgbClr')]
        self.assertIn('123456', vals)
        self.assertIn('654321', vals)

    def test_zero_viewbox_draws_nothing(self):
        res = convert(svg('<rect width="10" height="10"/>', view='0 0 0 0'))
        self.assertEqual(res.all(P + 'sp'), [])
        self.assertEqual(sum(res.warn.values()), 0)

    def test_an_error_anywhere_is_counted(self):
        keep = conv.Converter.convert
        conv.Converter.convert = lambda self: 1 / 0
        try:
            res = convert(svg('<rect width="10" height="10"/>'))
        finally:
            conv.Converter.convert = keep
        self.assertEqual(res.warn['conversion failed (ZeroDivisionError): figure not drawn'], 1)

    def test_out_of_range_shapes_are_dropped_and_counted(self):
        # a shape is cut at the viewport first (0014), so a font size is what stays out of range
        res = convert(svg('<text x="1" y="99" font-size="1e9">A</text><rect width="5" height="5"/>'))
        self.assertEqual(res.warn['shape outside the drawable range dropped'], 1)
        self.assertEqual(len(res.all(P + 'sp')), 1)
        for e in res.xml.iter(A + 'rPr'):
            self.assertLessEqual(int(e.get('sz')), 400000)
        big = convert(svg('<g transform="scale(1e30)"><rect width="1" height="1"/></g>'))
        for e in big.xml.iter(A + 'ext'):
            self.assertLessEqual(int(e.get('cx')), 2147483647)

    def test_every_probe_and_test_file_converts(self):
        files = sorted((ROOT / 'svg' / 'picture' / 'probes').glob('*.svg')) + sorted(
            (ROOT / 'svg' / 'testset').glob('**/*.svg'))
        if not files:
            self.skipTest('no probe or test-set files')
        for f in files:
            with self.subTest(f.name):
                res = convert(f.read_text(encoding='utf-8'))
                self.assertFalse([k for k in res.warn if k.startswith('conversion failed')])


class ColoursAndCounts(unittest.TestCase):
    def test_css_colours(self):
        for v, want in (('crimson', ('DC143C', 1.0)), ('rebeccapurple', ('663399', 1.0)),
                        ('darkslategray', ('2F4F4F', 1.0)), ('hsl(0,100%,50%)', ('FF0000', 1.0)),
                        ('hsl(120deg 100% 25% / 50%)', ('008000', 0.5)), ('rgb(100% 0% 0% / 0.5)', ('FF0000', 0.5)),
                        ('rgb(0 0 255)', ('0000FF', 1.0)), ('#f008', ('FF0000', 0x88 / 255.0)),
                        ('#11223344', ('112233', 0x44 / 255.0)), ('Canvas', ('FFFFFF', 1.0))):
            with self.subTest(v):
                c = conv.parse_color(v)
                self.assertEqual(c[0], want[0])
                self.assertAlmostEqual(c[1], want[1], places=3)
        self.assertEqual(len(conv.NAMED), 148)

    def test_unknown_paint_is_counted_not_black(self):
        res = convert(svg('<rect width="10" height="10" fill="notacolour"/>'))
        self.assertEqual(res.warn['paint: unknown colour notacolour'] > 0, True)
        sppr = res.all(P + 'sp')[0].find(P + 'spPr')
        self.assertIsNotNone(sppr.find(A + 'noFill'))
        self.assertEqual(list(sppr.iter(A + 'srgbClr')), [])

    def test_filter_primitives_beside_a_shadow_are_counted(self):
        res = convert(svg('<defs><filter id="f"><feColorMatrix type="saturate" values="0"/><feDropShadow dx="1" '
                          'dy="1"/></filter></defs><rect width="10" height="10" filter="url(#f)"/>'))
        self.assertEqual(res.warn['filter primitive dropped (feColorMatrix)'], 1)

    def test_stroke_under_a_non_uniform_scale(self):
        res = convert(svg('<rect width="10" height="10" fill="none" stroke="#000" transform="scale(4,1)"/>'))
        self.assertEqual(res.approx['stroke under a non-uniform scale: one width used'], 1)

    def test_font_shorthand(self):
        res = convert(svg('<style>.t{font:italic bold 20px Arial, sans-serif}</style>'
                          '<text class="t" x="10" y="50">Hi</text>'))
        rpr = res.all(A + 'rPr')[0]
        self.assertEqual((rpr.get('b'), rpr.get('i')), ('1', '1'))
        self.assertEqual(rpr.find(A + 'latin').get('typeface'), 'Arial')

    def test_dashoffset_is_inherited_and_counted(self):
        res = convert(svg('<g stroke-dashoffset="3"><line x1="0" y1="5" x2="90" y2="5" stroke="#000" '
                          'stroke-dasharray="4 2"/></g>'))
        self.assertEqual(res.approx['stroke-dashoffset ignored (dashes start at the line start)'], 1)

    def test_dash_shorter_than_the_width_is_counted(self):
        res = convert(svg('<line x1="0" y1="5" x2="90" y2="5" stroke="#000" stroke-width="4" '
                          'stroke-dasharray="1 6"/>'))
        self.assertEqual(res.approx['dash shorter than the line width: one width long, flat ends'], 1)



class RealIconGaps(unittest.TestCase):
    """0012-0017: what the icon packs showed."""

    def test_percent_encoded_fragment_ids(self):
        g = ('<defs><linearGradient id="名前_1"><stop offset="0" stop-color="#f00"/><stop offset="1" '
             'stop-color="#00f"/></linearGradient></defs>')
        res = convert(svg(g + '<rect width="50" height="50" style="fill:url(#%E5%90%8D%E5%89%8D_1)"/>'))
        self.assertEqual(len(res.all(A + 'gradFill')), 1)
        self.assertEqual(sum(res.warn.values()), 0)

    def test_evenodd_is_exact_and_large_nonzero_is_counted(self):
        frame = 'M0 0 H100 V100 H0 Z M20 20 H80 V80 H20 Z'
        res = convert(svg('<path d="%s" fill="#06c" fill-rule="evenodd"/>' % frame))
        self.assertEqual(sum(res.approx.values()), 0)
        self.assertNotIn('fills rebuilt for their fill-rule', res.stats)          # written as it is
        n = conv.BOOL_OBJECT_POINTS // 2 + 500
        ring = lambda cx: ' '.join('%s%.3f,%.3f' % ('M' if k == 0 else 'L', cx + 30 * math.cos(2 * math.pi * k / n),
                                   50 + 30 * math.sin(2 * math.pi * k / n)) for k in range(n)) + ' Z'
        big = convert(svg('<path d="%s %s" fill="#06c"/>' % (ring(40), ring(60))))
        self.assertEqual(big.approx['fill-rule nonzero: path too large to check, overlaps drawn even-odd'], 1)
        self.assertNotIn('fills rebuilt for their fill-rule', big.stats)

    def test_root_viewport_cuts_and_drops(self):
        res = convert(svg('<rect x="50" y="50" width="100" height="20" fill="#06c"/>'
                          '<rect x="200" y="200" width="10" height="10" fill="#c00"/>'
                          '<circle cx="50" cy="50" r="10" fill="#0c0"/>'))
        self.assertEqual(res.stats['objects cut by the viewport'], 1)
        self.assertEqual(res.stats['objects outside the viewport'], 1)
        self.assertEqual([g.get('prst') for g in res.all(A + 'prstGeom')], ['ellipse'])   # inside: untouched
        sp = [x for x in res.all(P + 'sp') if x.find('.//' + A + 'custGeom') is not None][0]
        self.assertLessEqual(max(p[0] for p in custgeom_points(sp, res)), 100.01)
        for extra in ('overflow="visible"', 'style="overflow:visible"'):   # ignored: an SVG image is always cut
            vis = convert(svg('<rect x="50" y="50" width="100" height="20"/>', extra=extra))
            sp = [x for x in vis.all(P + 'sp') if x.find('.//' + A + 'custGeom') is not None][0]
            self.assertLessEqual(max(p[0] for p in custgeom_points(sp, vis)), 100.01)

    def test_stroke_region_area(self):
        band = conv.stroke_region([([(0, 0), (10, 0)], False)], 1.0)
        rings, ok = conv.boolean_rings(band)
        self.assertTrue(ok)
        self.assertAlmostEqual(abs(area(rings)), 20.0, places=6)
        sq = conv.stroke_region([([(0, 0), (10, 0)], False)], 1.0, cap='square')
        self.assertAlmostEqual(abs(area(conv.boolean_rings(sq)[0])), 24.0, places=6)

    def test_strokes_are_cut_exactly_and_dashes_counted(self):
        clip = '<defs><clipPath id="h"><rect x="0" y="0" width="50" height="100"/></clipPath></defs>'
        res = convert(svg(clip + '<line x1="10" y1="50" x2="90" y2="50" stroke="#000" stroke-width="10" '
                          'clip-path="url(#h)"/>'))
        self.assertEqual(res.stats['strokes cut exactly (drawn as shapes)'], 1)
        sp = res.all(P + 'sp')[0]
        xs = [p[0] for p in custgeom_points(sp, res)]
        self.assertAlmostEqual(max(xs), 50.0, delta=0.01)
        self.assertAlmostEqual(min(xs), 10.0, delta=0.01)
        dashed = convert(svg(clip + '<line x1="10" y1="50" x2="90" y2="50" stroke="#000" stroke-width="10" '
                             'stroke-dasharray="5 5" clip-path="url(#h)"/>'))
        self.assertEqual(dashed.approx['clip: dashed stroke cut along its centre line'], 1)

    def test_masks_that_are_clips(self):
        m = ('<defs><mask id="w" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100">'
             '<rect width="50" height="100" fill="white"/></mask>'
             '<mask id="out" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100" fill="black">'
             '<rect fill="white" width="100" height="100"/><path d="M20 20 H80 V80 H20 Z"/></mask>'
             '<mask id="grey"><rect width="100" height="100" fill="#808080"/></mask></defs>')
        res = convert(svg(m + '<rect width="100" height="100" fill="#06c" mask="url(#w)"/>'
                          '<path d="M20 20 H80 V80 H20 Z" fill="none" stroke="#000" stroke-width="8" '
                          'mask="url(#out)"/><circle cx="50" cy="50" r="5" mask="url(#grey)"/>'))
        self.assertEqual(res.stats['masks applied as clips'], 2)
        self.assertEqual(res.warn['mask dropped'], 1)
        self.assertNotIn('clip-path dropped (geometry could not be cut)', res.warn)
        # the outside stroke: only the outer half (16..84) is left, the inner half is cut away
        band = [sp for sp in res.all(P + 'sp') if sp.find('.//' + A + 'custGeom') is not None][-1]
        pts = custgeom_points(band, res)
        self.assertAlmostEqual(min(p[0] for p in pts), 16.0, delta=0.02)
        inner = [p for p in pts if 20.5 < p[0] < 79.5 and 20.5 < p[1] < 79.5]
        self.assertEqual(inner, [])

    def test_an_elliptical_radial_gradient_stays_counted(self):
        # PowerPoint for Mac 16.115 does not stretch a path gradient with a:tileRect (it draws the circle), so an
        # ellipse along the box is still an approximation and must be counted, never written as if exact.
        g = ('<defs><radialGradient id="e" gradientUnits="userSpaceOnUse" cx="0" cy="0" r="1" '
             'gradientTransform="translate(50 50) scale(40 10)"><stop offset="0" stop-color="#fff"/>'
             '<stop offset="1" stop-color="#000"/></radialGradient></defs>')
        res = convert(svg(g + '<rect width="100" height="100" fill="url(#e)"/>'))
        self.assertEqual(res.all(A + 'tileRect'), [])
        self.assertEqual(res.approx['radial gradient: elliptical, drawn as a circle of the same area'], 1)



class GradientBlend(unittest.TestCase):
    """0018: PowerPoint blends between stops in linear light; in-between stops make it follow SVG's sRGB ramp."""

    PAIRS = (('0000FF', 'FFFF00'), ('000000', 'FFFFFF'), ('FF0000', '00FF00'), ('005981', 'EEBA23'))

    def test_subdivision_reaches_the_tolerance(self):
        for a, b in self.PAIRS:
            with self.subTest(a + b):
                out, added, residual = conv.srgb_stops([(0.0, a, 1.0), (1.0, b, 1.0)])
                self.assertLessEqual(residual, conv.BLEND_TOL)
                self.assertGreater(added, 0)
                for (p0, c0, _), (p1, c1, _) in zip(out, out[1:]):
                    self.assertLessEqual(conv.blend_error(c0, c1, 1), conv.BLEND_TOL + 1.0)
                n = len(out) - 1
                self.assertLessEqual(conv.blend_error(a, b, n), conv.BLEND_TOL)

    def test_equal_colours_add_nothing(self):
        out, added, _ = conv.srgb_stops([(0.0, '336699', 0.0), (1.0, '336699', 1.0)])
        self.assertEqual(added, 0)
        self.assertEqual(len(out), 2)

    def test_stop_order_and_range_stay_valid(self):
        stops = [(0.0, 'FF0000', 1.0), (0.3, '0000FF', 0.5), (0.3, '00FF00', 0.5), (1.0, 'FFFFFF', 1.0)]
        out, added, _ = conv.srgb_stops(stops)
        pos = [p for p, _, _ in out]
        self.assertEqual(pos, sorted(pos))
        self.assertTrue(all(0.0 <= p <= 1.0 for p in pos))
        self.assertLessEqual(len(out), conv.BLEND_TOTAL_CAP)
        self.assertEqual([(p, c) for p, c, _ in out].count((0.3, '0000FF')), 1)     # the hard stop is kept

    def test_deck_has_in_between_stops_linear_rgb_too(self):
        g = ('<defs><linearGradient id="s"><stop offset="0" stop-color="#005981"/><stop offset="1" '
             'stop-color="#EEBA23"/></linearGradient><linearGradient id="l" color-interpolation="linearRGB">'
             '<stop offset="0" stop-color="#005981"/><stop offset="1" stop-color="#EEBA23"/></linearGradient></defs>')
        res = convert(svg(g + '<rect width="100" height="40" fill="url(#s)"/>'
                          '<rect y="50" width="100" height="40" fill="url(#l)"/>'))
        counts = [len(gl.findall(A + 'gs')) for gl in res.all(A + 'gsLst')]
        self.assertEqual(counts[0], counts[1])                 # color-interpolation is ignored (0019)
        self.assertGreater(counts[0], 8)
        self.assertEqual(res.stats['gradients given in-between stops for sRGB blending'], 2)
        mid = res.all(A + 'gsLst')[0].findall(A + 'gs')[len(res.all(A + 'gsLst')[0]) // 2]
        self.assertEqual(int(mid.get('pos')), 50000)
        self.assertEqual(mid.find(A + 'srgbClr').get('val'), conv.mix_rgb('005981', 'EEBA23', 0.5))



class ReviewFixes(unittest.TestCase):
    """0019: the fixes from the review of 0012-0018."""

    def test_hidden_mask_content_paints_nothing(self):
        for hide in ('visibility="hidden"', 'style="visibility:hidden"', 'class="h"'):
            with self.subTest(hide):
                res = convert(svg('<style>.h{visibility:hidden}</style><defs><mask id="m"><rect width="100" '
                                  'height="100" fill="white"/><rect width="50" height="100" fill="black" %s/>'
                                  '</mask></defs><rect width="100" height="100" fill="#36c" mask="url(#m)"/>' % hide))
                self.assertEqual(res.stats['masks applied as clips'], 1)
                self.assertEqual([g.get('prst') for g in res.all(A + 'prstGeom')], ['rect'])     # nothing cut
        inherited = convert(svg('<defs><mask id="m"><rect width="100" height="100" fill="white"/><g '
                                'visibility="hidden"><rect width="50" height="100" fill="black"/></g></mask></defs>'
                                '<rect width="100" height="100" fill="#36c" mask="url(#m)"/>'))
        self.assertEqual([g.get('prst') for g in inherited.all(A + 'prstGeom')], ['rect'])

    def test_hidden_clip_child_adds_nothing(self):
        res = convert(svg('<defs><clipPath id="c"><rect width="50" height="100"/><rect x="50" width="50" '
                          'height="100" visibility="hidden"/></clipPath></defs>'
                          '<rect width="100" height="100" fill="#36c" clip-path="url(#c)"/>'))
        sp = [x for x in res.all(P + 'sp') if x.find('.//' + A + 'custGeom') is not None][0]
        self.assertLessEqual(max(p[0] for p in custgeom_points(sp, res)), 50.01)

    def test_shadow_past_the_edge_is_counted(self):
        res = convert(svg('<defs><filter id="f"><feDropShadow dx="20" dy="20" stdDeviation="4"/></filter></defs>'
                          '<rect x="60" y="60" width="30" height="30" fill="#36c" filter="url(#f)"/>'))
        self.assertEqual(res.approx['shadow reaching past the edge of the figure kept'], 1)

    def test_point_budget_at_the_viewport(self):
        n = conv.BOOL_OBJECT_POINTS + 1000
        d = ' '.join('%s%.3f,%.3f' % ('M' if k == 0 else 'L', 60 + 50 * math.cos(2 * math.pi * k / n),
                                       50 + 50 * math.sin(2 * math.pi * k / n)) for k in range(n)) + ' Z'
        res = convert(svg('<path d="%s" fill="#06c"/>' % d))
        self.assertEqual(res.warn['object too large to cut at the viewport, drawn whole'], 1)

    def test_color_interpolation_is_ignored(self):
        g = ('<defs><linearGradient id="l" color-interpolation="linearRGB"><stop offset="0" stop-color="#005981"/>'
             '<stop offset="1" stop-color="#EEBA23"/></linearGradient></defs>')
        res = convert(svg(g + '<rect width="100" height="40" fill="url(#l)"/>'))
        self.assertGreater(len(res.all(A + 'gs')), 8)

    def test_stop_budget_goes_where_needed_and_small_residual_is_not_counted(self):
        stops = [(k / 11.0, '000000' if k % 2 else 'FFFFFF', 1.0) for k in range(12)]
        out, added, residual = conv.srgb_stops(stops)
        self.assertLessEqual(len(out), conv.BLEND_TOTAL_CAP)
        self.assertLessEqual(residual, conv.BLEND_VISIBLE)
        parts = [sum(1 for p_, _, _ in out if a[0] < p_ < b[0]) + 1 for a, b in zip(stops, stops[1:])]
        self.assertLessEqual(max(parts) - min(parts), 1)                  # spread evenly, not first come
        g = '<defs><linearGradient id="z">%s</linearGradient></defs>' % ''.join(
            '<stop offset="%g" stop-color="#%s"/>' % (p_, c) for p_, c, _ in stops)
        res = convert(svg(g + '<rect width="100" height="40" fill="url(#z)"/>'))
        self.assertFalse([k for k in res.approx if k.startswith('gradient blend')])

    def test_exact_id_first_and_ids_not_trimmed(self):
        res = convert(svg('<defs><clipPath id="cA"><rect width="50" height="100"/></clipPath><clipPath id="c%41">'
                          '<rect x="50" width="50" height="100"/></clipPath></defs>'
                          '<circle cx="50" cy="50" r="40" fill="#36c" clip-path="url(#c%41)"/>'))
        sp = [x for x in res.all(P + 'sp') if x.find('.//' + A + 'custGeom') is not None][0]
        self.assertGreaterEqual(min(p[0] for p in custgeom_points(sp, res)), 49.99)
        sp_ = convert(svg('<defs><linearGradient id=" g "><stop offset="0" stop-color="#f00"/><stop offset="1" '
                          'stop-color="#00f"/></linearGradient></defs><rect width="10" height="10" fill="url(#g)"/>'))
        self.assertEqual(sp_.all(A + 'gradFill'), [])
        self.assertEqual(sp_.warn['gradient: unknown id'], 1)

    def test_many_stop_gradient_is_kept(self):
        g = '<defs><linearGradient id="s">%s</linearGradient></defs>' % ''.join(
            '<stop offset="%g" stop-color="#%02X%02X80"/>' % (k / 191.0, k, 255 - k) for k in range(192))
        res = convert(svg(g + '<rect width="100" height="40" fill="url(#s)"/>'))
        self.assertEqual(sum(res.warn.values()), 0)
        self.assertEqual(sum(res.approx.values()), 0)
        self.assertLessEqual(len(res.all(A + 'gs')), 100)
        self.assertGreater(len(res.all(A + 'gs')), 1)

    def test_no_path_of_moves_alone(self):
        res = convert(svg('<path d="M10 10 M20 20 M30 30" fill="#06c" stroke="#000"/>'))
        for path in res.all(A + 'path'):
            self.assertTrue([k for k in path if conv.local(k.tag) != 'moveTo'])


if __name__ == '__main__':
    unittest.main()
