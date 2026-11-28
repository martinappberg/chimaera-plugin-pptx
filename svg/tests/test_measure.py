"""The pure parts of svg/measure.py: the fit box, the pixel metrics, the SVG feature counter, the text checks."""
import tempfile
import unittest
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

from svg import measure as M


def svg_file(body, w=200, h=100):
    d = tempfile.mkdtemp()
    p = Path(d) / "t.svg"
    p.write_text('<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
                 'width="%d" height="%d" viewBox="0 0 %d %d">%s</svg>' % (w, h, w, h, body))
    return p


def page(w=200, h=120, rects=()):
    im = Image.new("RGB", (w, h), "white")
    d = ImageDraw.Draw(im)
    for r, col in rects:
        d.rectangle(r, fill=col)
    return im


class FitBox(unittest.TestCase):
    def test_a_16_9_figure_fills_the_slide(self):
        self.assertEqual(M.fit_box(640, 360), (0, 0, M.SLIDE_W_EMU, M.SLIDE_H_EMU))

    def test_a_square_is_centred_and_not_stretched(self):
        x, y, w, h = M.fit_box(24, 24)
        self.assertEqual((y, w, h), (0, M.SLIDE_H_EMU, M.SLIDE_H_EMU))
        self.assertEqual(x, (M.SLIDE_W_EMU - M.SLIDE_H_EMU) // 2)

    def test_a_wide_figure_is_fitted_by_its_width(self):
        x, y, w, h = M.fit_box(400, 100)
        self.assertEqual((x, w), (0, M.SLIDE_W_EMU))
        self.assertAlmostEqual(h, M.SLIDE_W_EMU / 4, delta=1)
        self.assertEqual(y, (M.SLIDE_H_EMU - h) // 2)

    def test_box_in_pixels(self):
        self.assertEqual(M.box_px(M.fit_box(640, 360), 1600), (0, 0, 1600, 900))
        x0, y0, x1, y1 = M.box_px(M.fit_box(24, 24), 1600)
        self.assertEqual((y0, y1), (0, 900))
        self.assertEqual(x1 - x0, 900)


class Metrics(unittest.TestCase):
    def test_identical_pictures_score_zero(self):
        a = page(rects=[((20, 20, 80, 60), "#1F77B4")])
        m = M.diff_metrics(a, a.copy())
        self.assertEqual((m["diff_pct"], m["ink_diff_pct"], m["mean_abs"]), (0.0, 0.0, 0.0))

    def test_anti_aliasing_a_quarter_pixel_apart_does_not_count(self):
        a = page(800, 480, [((80, 80, 320, 240), "#000000")]).resize((200, 120), Image.BOX)
        b = page(800, 480, [((81, 81, 321, 241), "#000000")]).resize((200, 120), Image.BOX)
        self.assertEqual(M.diff_metrics(a, b)["diff_pct"], 0.0)

    def test_a_whole_pixel_offset_of_a_sharp_edge_counts_only_along_the_edge(self):
        a = page(rects=[((20, 20, 79, 59), "#000000")])
        b = page(rects=[((21, 20, 80, 59), "#000000")])
        m = M.diff_metrics(a, b)
        # two edge columns of 40 px each, a little wider for the blur: about 2 px x 40 of 24,000
        self.assertLess(m["diff_pct"], 1.2)
        self.assertGreater(m["diff_pct"], 0.0)

    def test_a_missing_shape_counts_all_its_pixels(self):
        a = page(rects=[((20, 20, 79, 59), "#000000")])
        b = page()
        m = M.diff_metrics(a, b)
        # 60 x 40 of 200 x 120 pixels, give or take the blurred edge
        self.assertAlmostEqual(m["diff_pct"], 100.0 * 60 * 40 / (200 * 120), delta=1.0)
        self.assertGreater(m["ink_diff_pct"], 90.0)
        self.assertGreater(m["mean_abs"], 20.0)

    def test_a_faint_colour_change_stays_under_the_level(self):
        a = page(rects=[((20, 20, 80, 60), "#808080")])
        b = page(rects=[((20, 20, 80, 60), "#909090")])
        self.assertEqual(M.diff_metrics(a, b)["diff_pct"], 0.0)

    def test_graphics_diff_ignores_the_labels(self):
        a = page(rects=[((20, 20, 60, 40), "#000000"), ((120, 80, 180, 100), "#000000")])
        b = page(rects=[((24, 24, 64, 44), "#000000"), ((120, 80, 180, 100), "#000000")])
        box = {"text": "x", "rot": 0, "box": tuple(v * M.SLIDE_W_EMU / 200 for v in (15, 15, 70, 50))}
        mask = M.text_mask([box], (0, 0, 200, 120), 200)
        m = M.diff_metrics(a, b, mask)
        self.assertGreater(m["ink_diff_pct"], 5.0)
        self.assertEqual(m["graphics_diff_pct"], 0.0)

    def test_label_mask_is_the_text_grown_by_the_dilation(self):
        with_text = page(rects=[((50, 50, 59, 59), "#000000"), ((120, 20, 160, 60), "#1F77B4")])
        without = page(rects=[((120, 20, 160, 60), "#1F77B4")])
        m = M.label_mask(with_text, without, 4)
        self.assertEqual(int(m.sum()), (10 + 8) * (10 + 8))
        self.assertTrue(m[46, 46] and m[63, 63] and not m[45, 50] and not m[40, 140])
        self.assertFalse(M.label_mask(without, without.copy(), 4).any())

    def test_strip_text_keeps_clip_and_mask_text(self):
        p = svg_file('<defs><clipPath id="c"><text x="0" y="10">CLIP</text></clipPath>'
                     '<mask id="m"><text x="0" y="10">MASK</text></mask>'
                     '<symbol id="s"><text x="0" y="10">SYM</text></symbol></defs>'
                     '<g clip-path="url(#c)"><rect width="10" height="10"/></g><text x="5" y="50">Label</text>tail')
        out = M.strip_text(p, p.with_name("bare.svg"))
        kept = [t.text for t in M.etree.parse(str(out)).getroot().iter("{%s}text" % M.SVGNS)]
        self.assertEqual(kept, ["CLIP", "MASK"])

    def test_ink_outside_the_box(self):
        im = page(rects=[((20, 20, 80, 60), "#000000"), ((150, 10, 159, 19), "#000000")])
        self.assertEqual(M.ink_outside(im, (10, 10, 100, 100)), 100)
        self.assertEqual(M.ink_outside(page(rects=[((20, 20, 101, 60), "#000000")]), (10, 10, 100, 100)), 0)

    def test_runs_measured_differently_are_not_compared(self):
        def run(width, mask):
            return {"render": {"width": width, "height": 900, "diff_level": 48, "blur_px": 1.0, "ink_level": 230,
                               "reference": "resvg 0.47.0", "label_mask_dilate_px": 4, "label_mask_level": 8},
                    "files": [{"id": "a/b.svg", "pixels": {"label_mask_sha256": mask}}]}
        self.assertEqual(M.comparable(run(1600, "x"), run(1600, "x")), [])
        self.assertEqual(M.comparable(run(1600, "x"), run(1200, "x")), ["width: 1600 vs 1200"])
        self.assertEqual(M.comparable(run(1600, "x"), run(1600, "y")), ["label mask of a/b.svg"])

    def test_best_shift_finds_a_uniform_offset(self):
        a = page(rects=[((40, 40, 80, 70), "#000000")])
        b = page(rects=[((42, 39, 82, 69), "#000000")])
        ga = np.asarray(a.convert("L"), dtype=np.float32)
        gb = np.asarray(b.convert("L"), dtype=np.float32)
        dx, dy, best, zero = M.best_shift(ga, gb, (0, 0, 200, 120), 3)
        self.assertEqual((dx, dy), (2, -1))
        self.assertLess(best, zero)


class Features(unittest.TestCase):
    def test_markers_clips_gradients_and_filters_are_counted(self):
        p = svg_file("""
<defs>
 <marker id="tri" orient="auto"><path d="M0 0 L10 5 L0 10 Z" fill="#000"/></marker>
 <marker id="dot"><circle cx="5" cy="5" r="4" fill="red"/></marker>
 <clipPath id="c1"><circle cx="10" cy="10" r="5"/></clipPath>
 <clipPath id="c2"><path d="M0 0 L10 0 L5 3 L10 10 L0 10 Z"/></clipPath>
 <clipPath id="c3"><circle cx="1" cy="1" r="1"/><circle cx="3" cy="1" r="1"/></clipPath>
 <clipPath id="c4"><text x="0" y="10">AB</text></clipPath>
 <linearGradient id="g0" gradientTransform="rotate(30)"><stop offset="0"/><stop offset="1" stop-color="#fff"/></linearGradient>
 <linearGradient id="g1" xlink:href="#g0"/>
 <filter id="glow"><feGaussianBlur stdDeviation="2"/><feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge></filter>
 <mask id="m"><rect width="10" height="10" fill="#fff"/></mask>
 <symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10"/><circle cx="5" cy="5" r="2"/></symbol>
</defs>
<g marker-end="url(#tri)"><line x1="0" y1="0" x2="10" y2="0"/><path d="M0 5 C5 0 5 10 10 5"/></g>
<polyline points="0,0 5,5 10,0" marker-start="url(#dot)" marker-mid="url(#dot)"/>
<rect width="5" height="5" clip-path="url(#c1)"/>
<rect width="5" height="5" clip-path="url(#c2)"/>
<g clip-path="url(#c3)"><rect width="5" height="5"/></g>
<g clip-path="url(#c4)" opacity="0.5"><rect width="5" height="5" fill="url(#g1)" filter="url(#glow)" mask="url(#m)"/></g>
<use xlink:href="#s" x="0" y="0" width="10" height="10"/>
<text x="1" y="1">Hello world</text>
""")
        f = M.svg_features(p)
        fe = f["features"]
        self.assertEqual(f["marker_ends"], {"oval": 1, "triangle": 2})
        self.assertEqual(fe["marker-mid uses"], 1)
        self.assertEqual((fe["clip convex"], fe["clip non-convex"], fe["clip compound"], fe["clip text"]), (1, 1, 1, 1))
        self.assertEqual(fe["gradient with gradientTransform"], 1)
        self.assertEqual(fe["filter glow"], 1)
        self.assertEqual(fe["mask uses"], 1)
        self.assertEqual(fe["group opacity"], 1)
        self.assertEqual(fe["use of a symbol"], 1)
        self.assertEqual(f["texts"], ["Helloworld"])
        # 4 rects, line, path, polyline, and the symbol's rect and circle; the clip's text is not drawn
        self.assertEqual(f["drawn_shapes"], 9)
        self.assertEqual(f["viewbox"], (200.0, 100.0))

    def test_convexity(self):
        self.assertTrue(M.is_convex([(0, 0), (10, 0), (10, 10), (0, 10)]))
        self.assertFalse(M.is_convex([(0, 0), (10, 0), (5, 3), (10, 10), (0, 10)]))
        star = [(0.5, 0), (0.62, 0.34), (0.98, 0.35), (0.69, 0.56), (0.79, 0.9), (0.5, 0.7), (0.21, 0.9), (0.31, 0.56),
                (0.02, 0.35), (0.38, 0.34)]
        self.assertFalse(M.is_convex(star))
        # a pentagram drawn as one self-crossing outline turns one way only but winds twice
        penta = [(0.5, 0), (0.79, 0.9), (0.02, 0.35), (0.98, 0.35), (0.21, 0.9)]
        self.assertFalse(M.is_convex(penta))

    def test_path_sampling_follows_relative_commands(self):
        subs = M.path_points("m10 10 h10 v10 h-10 z", steps=1)
        self.assertEqual(subs, [[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)]])

    def test_marker_kinds(self):
        from lxml import etree
        mk = etree.fromstring('<marker xmlns="http://www.w3.org/2000/svg"><path d="M1 1 L9 5 L1 9" fill="none"/></marker>')
        self.assertEqual(M.marker_kind(mk), "arrow")
        mk = etree.fromstring('<marker xmlns="http://www.w3.org/2000/svg"><path d="M0 5 L5 0 L10 5 L5 10 Z"/></marker>')
        self.assertEqual(M.marker_kind(mk), "diamond")
        mk = etree.fromstring('<marker xmlns="http://www.w3.org/2000/svg"><rect width="4" height="12"/></marker>')
        self.assertEqual(M.marker_kind(mk), "bar")


class Text(unittest.TestCase):
    def test_mathtext_superscript_is_one_line_and_tspan_lines_are_two(self):
        from lxml import etree
        sup = etree.fromstring('<text xmlns="http://www.w3.org/2000/svg"><tspan x="0" y="-0.8">1</tspan>'
                               '<tspan x="5.5" y="-0.8">0</tspan><tspan x="11" y="-5">2</tspan></text>')
        self.assertEqual(M.svg_text_lines(sup, 10), ["102"])
        two = etree.fromstring('<text xmlns="http://www.w3.org/2000/svg" y="10"><tspan x="0" dy="0">Dashed:</tspan>'
                               '<tspan x="0" dy="11">feedback</tspan></text>')
        self.assertEqual(M.svg_text_lines(two, 9), ["Dashed:", "feedback"])

    def test_live_text_and_split_labels(self):
        self.assertEqual(M.live_text([], []), (0, 0, "-", 0))
        self.assertEqual(M.live_text(["Ab", "Cd"], ["xAby", "Cd"], ["xAby", "Cd"]), (2, 2, "yes", 0))
        self.assertEqual(M.live_text(["Ab", "Cd"], ["Ab"], ["Ab"]), (1, 2, "1 of 2", 0))
        self.assertEqual(M.live_text(["Ab"], ["Zz"], ["Zz"]), (0, 1, "no", 0))
        # a one-line label the deck holds only across two paragraphs
        self.assertEqual(M.live_text(["log2fc"], ["log2fc"], ["log", "2fc"], [["log2fc"]]),
                         (1, 1, "yes (1 split over lines)", 1))
        # a two-line label held as two paragraphs is not split
        self.assertEqual(M.live_text(["ab"], ["ab"], ["a", "b"], [["a", "b"]])[3], 0)

    def test_independent_findings(self):
        feat = {"features": {"raster images": 2, "gradient paints": 3, "mask uses": 1}, "marker_ends": {"triangle": 2, "oval": 1},
                "filters": {"glow": 1}, "texts": ["a", "b"]}
        deck = {"counts": {"pictures": 0, "gradient fills": 3}, "line_ends": {"triangle": 3}}
        dropped, at_risk = M.independent_findings(feat, deck, 1)
        self.assertEqual(dropped["images"], [2, 2])
        self.assertEqual(dropped["live text"], [1, 2])
        self.assertEqual(dropped["filters"], [1, 1])
        self.assertEqual(dropped["marker end shape"], [1, 3])
        self.assertNotIn("gradients", dropped)
        self.assertNotIn("marker ends", dropped)
        self.assertEqual(at_risk, {"mask uses": 1})

    def test_shapes_strokes_and_fills_are_held_against_the_deck(self):
        feat = {"features": {"stroked shapes": 3, "filled shapes": 0}, "marker_ends": {}, "filters": {}, "texts": [],
                "drawn_shapes": 5}
        deck = {"counts": {"shapes": 3, "filled shapes": 3}, "line_ends": {}}
        dropped, _ = M.independent_findings(feat, deck, 0)
        self.assertEqual(dropped["shapes"], [2, 5])
        self.assertEqual(dropped["strokes"], [3, 3])
        self.assertEqual(dropped["fills the SVG lacks"], [3, 3])

    def test_paint_on_the_root_svg_is_inherited(self):
        p = Path(tempfile.mkdtemp()) / "icon.svg"
        p.write_text('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" '
                     'stroke-width="2"><circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/></svg>')
        fe = M.svg_features(p)["features"]
        self.assertEqual(fe["stroked shapes"], 2)
        self.assertNotIn("filled shapes", fe)
        self.assertEqual(fe["paint set on the root svg"], 1)


if __name__ == "__main__":
    unittest.main()
