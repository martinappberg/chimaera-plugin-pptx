"""The rule: native shapes only when nothing visible is lost and the figure stays editable."""
import unittest
from collections import Counter

from svg.choose import SHAPE_CAP, SMALL_APPROX, Choice, choose, is_visible


def report(stats=None, warn=None, approx=None):
    return {"stats": stats or {}, "warn": warn or {}, "approx": approx or {}}


class Chooses(unittest.TestCase):
    def test_a_clean_icon_is_shapes(self):
        c = choose(report({"shapes": 11, "groups": 1}))
        self.assertEqual(c.mode, "shapes")
        self.assertEqual(c.reason, "shapes: 11 shapes, nothing dropped")
        self.assertEqual(c.objects, 11)
        self.assertEqual(c.lost, ())

    def test_a_plot_with_labels_says_its_text_is_live(self):
        c = choose(report({"shapes": 66, "text boxes": 29, "pictures": 1, "groups": 12}))
        self.assertEqual(c.mode, "shapes")
        self.assertEqual(c.reason, "shapes: 66 shapes, 29 live text boxes, 1 picture, nothing dropped")
        self.assertEqual(c.objects, 96)

    def test_singular_words(self):
        c = choose(report({"shapes": 1, "text boxes": 1}))
        self.assertEqual(c.reason, "shapes: 1 shape, 1 live text box, nothing dropped")

    def test_anything_dropped_is_a_picture_and_names_it(self):
        c = choose(report({"shapes": 200}, warn={"mask dropped": 1,
                                                 "clip-path dropped (not a single convex shape)": 276}))
        self.assertEqual(c.mode, "picture")
        self.assertEqual(c.reason, "picture: native shapes would drop "
                                   "clip-path dropped (not a single convex shape) x276, mask dropped")
        self.assertEqual(c.lost[0], "clip-path dropped (not a single convex shape) x276")

    def test_a_long_list_of_losses_is_cut_to_three(self):
        c = choose(report({"shapes": 5}, warn={"a": 1, "b": 1, "c": 1, "d": 1, "e": 1}))
        self.assertEqual(c.reason, "picture: native shapes would drop a, b, c, and 2 more")
        self.assertEqual(len(c.lost), 5)

    def test_a_visible_approximation_is_a_picture(self):
        for key in ("gradientTransform ignored", "pattern fill: solid fallback", "marker -> triangle line end",
                    "blur filter -> soft edge", "group opacity pushed down to children",
                    "group filter applied to each child", "fill-rule evenodd: PowerPoint decides holes",
                    "rounded rect with elliptic corners: circular corners used",
                    "radial gradient: elliptical, drawn as a circle of the same area",
                    "text: dominant-baseline hanging ignored", "text: per-glyph x list, first value used"):
            with self.subTest(key=key):
                self.assertTrue(is_visible(key))
                c = choose(report({"shapes": 5}, approx={key: 2}))
                self.assertEqual(c.mode, "picture")
                self.assertIn(key + " x2", c.reason)

    def test_an_approximation_the_rule_has_never_heard_of_is_a_picture(self):
        c = choose(report({"shapes": 5}, approx={"some future shortcut": 1}))
        self.assertEqual(c.mode, "picture")
        self.assertEqual(c.reason, "picture: native shapes would draw it differently (some future shortcut)")

    def test_a_small_approximation_keeps_shapes_and_is_counted(self):
        key = "stroke-dashoffset ignored (dashes start at the line start)"
        self.assertEqual(SMALL_APPROX, {key})
        c = choose(report({"shapes": 5}, approx={key: 4}))
        self.assertEqual(c.mode, "shapes")
        self.assertEqual(c.reason, "shapes: 5 shapes, nothing dropped, 4 small approximations")
        self.assertEqual(choose(report({"shapes": 5}, approx={key: 1})).reason,
                         "shapes: 5 shapes, nothing dropped, 1 small approximation")

    def test_a_visible_approximation_beside_a_small_one_names_only_the_visible(self):
        c = choose(report({"shapes": 5}, approx={"stroke-dashoffset ignored (dashes start at the line start)": 9,
                                                 "pattern fill: solid fallback": 1}))
        self.assertEqual(c.reason, "picture: native shapes would draw it differently (pattern fill: solid fallback)")

    def test_the_cap_counts_every_selectable_object(self):
        at = choose(report({"shapes": SHAPE_CAP - 10, "text boxes": 10, "groups": 900}))
        self.assertEqual(at.mode, "shapes")
        over = choose(report({"shapes": SHAPE_CAP - 10, "text boxes": 10, "pictures": 1}))
        self.assertEqual(over.mode, "picture")
        self.assertEqual(over.reason, "picture: 801 objects is over the 800 a slide stays easy to edit with")
        self.assertEqual(over.lost, ("over the cap",))

    def test_a_big_figure_is_written_with_thousands(self):
        c = choose(report({"shapes": 2244}))
        self.assertIn("2,244 objects", c.reason)

    def test_the_cap_can_be_set(self):
        self.assertEqual(choose(report({"shapes": 50}), cap=40).mode, "picture")
        with self.assertRaises(ValueError):
            choose(report({"shapes": 1}), cap=0)

    def test_dropping_wins_over_the_cap(self):
        c = choose(report({"shapes": 5000}, warn={"mask dropped": 1}))
        self.assertTrue(c.reason.startswith("picture: native shapes would drop"))

    def test_a_failed_conversion_is_a_picture(self):
        c = choose({"stats": {"shapes": 9}, "warn": {}, "approx": {}, "error": "ValueError: Invalid attribute\n  at x"})
        self.assertEqual(c.mode, "picture")
        self.assertEqual(c.reason, "picture: the converter failed on this SVG (ValueError: Invalid attribute)")
        self.assertEqual(choose({"stats": {"shapes": 9}, "error": None}).mode, "shapes")

    def test_nothing_drawn_is_a_picture(self):
        c = choose(report({"groups": 3}))
        self.assertEqual(c.mode, "picture")
        self.assertEqual(c.objects, 0)
        self.assertEqual(c.reason, "picture: the converter found nothing it can draw as shapes")

    def test_asking_for_a_picture_gets_one(self):
        c = choose(report({"shapes": 3}), prefer="picture")
        self.assertEqual(c.mode, "picture")
        self.assertTrue(c.reason.startswith("picture: asked for"))
        with self.assertRaises(ValueError):
            choose(report({"shapes": 3}), prefer="native")

    def test_it_reads_the_converters_own_counters(self):
        stats, warn, approx = Counter(), Counter(), Counter()
        stats["shapes"] += 4
        warn["mask dropped"] += 0          # a Counter key touched but never counted is not a loss
        c = choose({"stats": stats, "warn": warn, "approx": approx})
        self.assertEqual(c.mode, "shapes")

    def test_a_malformed_report_never_chooses_shapes(self):
        for bad in ({}, {"stats": None}, {"stats": {"shapes": "many"}}, {"stats": {"shapes": True}}, None, []):
            with self.subTest(bad=bad):
                self.assertEqual(choose(bad).mode, "picture")

    def test_the_reason_is_one_line(self):
        for c in (choose(report({"shapes": 3})), choose(report({"shapes": 3}, warn={"x\ny": 1}))):
            self.assertIsInstance(c, Choice)
            self.assertNotIn("\n", c.reason.replace("x\ny", "xy"))




class Vectors(unittest.TestCase):
    def test_the_vectors_the_rust_port_is_held_to_are_what_this_rule_decides(self):
        from pathlib import Path

        from svg.tests.make_choose_vectors import text
        on_disk = Path(__file__).with_name("choose_vectors.json").read_text(encoding="utf-8")
        self.assertEqual(on_disk, text(), "run: python -m svg.tests.make_choose_vectors")

if __name__ == "__main__":
    unittest.main()
