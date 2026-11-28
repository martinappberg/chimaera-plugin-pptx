"""Tests for svg/picture: the SVG picture writer, the fit helper, the feature scanner and the probe decks.

Run from the repository root: python -m unittest discover -s svg/tests -t .
Tests that need resvg or soffice skip when the program is missing.
"""

import io
import os
import shutil
import subprocess
import tempfile
import unittest
import zipfile

import numpy as np
from lxml import etree
from PIL import Image
from pptx import Presentation

from svg.picture import features, make_probe_decks, svg_picture as sp

HERE = os.path.dirname(os.path.abspath(__file__))
PROBES = os.path.join(HERE, "..", "picture", "probes")
SVG = (b'<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">'
       b'<rect width="200" height="100" fill="#1f77b4"/></svg>')
SVG2 = SVG.replace(b"#1f77b4", b"#d62728")
NS = {"a": sp.A_NS, "r": sp.R_NS, "asvg": sp.ASVG_NS, "p": make_probe_decks.P_NS}


def tiny_png() -> bytes:
    out = io.BytesIO()
    Image.new("RGB", (4, 2), (31, 119, 180)).save(out, "PNG")
    return out.getvalue()


def build(svgs) -> str:
    prs = sp.new_16x9()
    for data in svgs:
        sp.add_svg_picture(prs, data, tiny_png(), 914400, 914400, 1828800, 914400, name="pic")
    path = os.path.join(tempfile.mkdtemp(prefix="svgpic-test-"), "svgpic-test.pptx")
    prs.save(path)
    return path


def content_type(z: zipfile.ZipFile, partname: str) -> str | None:
    ct = etree.fromstring(z.read("[Content_Types].xml"))
    q = "{http://schemas.openxmlformats.org/package/2006/content-types}"
    for o in ct.iter(q + "Override"):
        if o.get("PartName") == partname:
            return o.get("ContentType")
    ext = partname.rsplit(".", 1)[-1].lower()
    for d in ct.iter(q + "Default"):
        if d.get("Extension").lower() == ext:
            return d.get("ContentType")
    return None


class WriterXml(unittest.TestCase):
    def setUp(self):
        self.path = build([SVG])
        self.z = zipfile.ZipFile(self.path)
        self.slide = etree.fromstring(self.z.read("ppt/slides/slide1.xml"))
        self.rels = etree.fromstring(self.z.read("ppt/slides/_rels/slide1.xml.rels"))

    def tearDown(self):
        self.z.close()
        shutil.rmtree(os.path.dirname(self.path))

    def rel_target(self, rid):
        for r in self.rels:
            if r.get("Id") == rid:
                return r
        self.fail(f"no relationship {rid}")

    def test_blip_has_svg_extension(self):
        blips = self.slide.findall(".//a:blip", NS)
        self.assertEqual(len(blips), 1)
        exts = blips[0].findall("a:extLst/a:ext", NS)
        self.assertEqual([e.get("uri") for e in exts], [sp.SVG_EXT_URI])
        sb = exts[0].find("asvg:svgBlip", NS)
        self.assertIsNotNone(sb, "svgBlip must be in the 2016 SVG namespace")
        self.assertEqual(etree.QName(sb).namespace, "http://schemas.microsoft.com/office/drawing/2016/SVG/main")

    def test_relationships_png_and_svg(self):
        blip = self.slide.find(".//a:blip", NS)
        png = self.rel_target(blip.get(f"{{{sp.R_NS}}}embed"))
        svg = self.rel_target(blip.find(".//asvg:svgBlip", NS).get(f"{{{sp.R_NS}}}embed"))
        for r in (png, svg):
            self.assertTrue(r.get("Type").endswith("/relationships/image"))
        self.assertTrue(png.get("Target").endswith(".png"))
        self.assertTrue(svg.get("Target").endswith(".svg"))
        part = "/ppt/" + svg.get("Target").replace("../", "")
        self.assertEqual(content_type(self.z, part), "image/svg+xml")
        self.assertEqual(self.z.read(part.lstrip("/")), SVG)

    def test_python_pptx_reopens(self):
        prs = Presentation(self.path)
        self.assertEqual(len(prs.slides), 1)
        pic = prs.slides[0].shapes[0]
        self.assertEqual((pic.left, pic.top, pic.width, pic.height), (914400, 914400, 1828800, 914400))

    def test_same_svg_twice_one_part(self):
        path = build([SVG, SVG, SVG2])
        try:
            with zipfile.ZipFile(path) as z:
                svgs = [n for n in z.namelist() if n.endswith(".svg")]
            self.assertEqual(len(svgs), 2)
        finally:
            shutil.rmtree(os.path.dirname(path))

    def test_same_svg_twice_on_one_slide(self):
        prs = sp.new_16x9()
        slide = prs.slides.add_slide(prs.slide_layouts[6])
        a = sp.add_svg_picture(slide, SVG, tiny_png(), 0, 0, 100, 100)
        b = sp.add_svg_picture(slide, SVG, tiny_png(), 200, 0, 100, 100)
        rid = lambda p: p._element.find(".//asvg:svgBlip", NS).get(f"{{{sp.R_NS}}}embed")
        self.assertEqual(rid(a), rid(b))


class Fit(unittest.TestCase):
    def test_wide_into_square(self):
        self.assertEqual(sp.fit_box(2, 1, 0, 0, 1000, 1000), (0, 250, 1000, 500))

    def test_tall_into_wide(self):
        self.assertEqual(sp.fit_box(1, 2, 100, 0, 1000, 500), (475, 0, 250, 500))

    def test_same_aspect_fills(self):
        self.assertEqual(sp.fit_box(4, 3, 10, 20, 800, 600), (10, 20, 800, 600))

    def test_bad_aspect(self):
        with self.assertRaises(ValueError):
            sp.fit_box(0, 1, 0, 0, 10, 10)

    def test_svg_size(self):
        self.assertEqual(sp.svg_size(SVG), (200, 100))
        self.assertEqual(sp.svg_size(b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="5 5 40 30"/>'), (40, 30))
        self.assertEqual(sp.svg_size(b'<svg xmlns="http://www.w3.org/2000/svg" width="72pt" viewBox="0 0 2 1"/>'),
                         (96, 48))

    def test_svg_size_unreadable_values(self):
        svg = b'<svg xmlns="http://www.w3.org/2000/svg" %s/>'
        self.assertEqual(sp.svg_size(svg % b'width="80" height="40" viewBox="a b c d"'), (80, 40))
        self.assertEqual(sp.svg_size(svg % b'viewBox="a b c d"'), (300, 150))
        self.assertEqual(sp.svg_size(svg % b'width="." height="50" viewBox="0 0 2 1"'), (100, 50))
        self.assertEqual(sp.svg_size(svg % b'width="." height="1e"'), (300, 150))
        self.assertEqual(sp.svg_size(svg % b'viewBox="1e 0 1 1"'), (300, 150))

    def test_fallback_pixels(self):
        w, h = sp.fallback_pixels(8 * 914400, 6 * 914400)
        self.assertEqual((w, h), (1600, 1200))
        w, h = sp.fallback_pixels(40 * 914400, 10 * 914400)
        self.assertEqual(w, sp.MAX_PX)


class Scan(unittest.TestCase):
    def test_each_probe_triggers_its_codes(self):
        for stem, _, codes in make_probe_decks.PROBES:
            with self.subTest(stem):
                with open(os.path.join(PROBES, stem + ".svg"), "rb") as f:
                    found = {x.code for x in features.scan_svg(f.read())}
                self.assertEqual(found, set(codes))

    def test_baseline_triggers_none(self):
        with open(os.path.join(PROBES, "01-baseline.svg"), "rb") as f:
            self.assertEqual(features.scan_svg(f.read()), [])

    def test_every_probe_listed(self):
        on_disk = sorted(f[:-4] for f in os.listdir(PROBES) if f.endswith(".svg"))
        self.assertEqual(on_disk, sorted(p[0] for p in make_probe_decks.PROBES))

    def test_no_wrong_in_baseline_or_matplotlib(self):
        for stem in ("01-baseline", "14-font-system", "28-matplotlib"):
            with self.subTest(stem), open(os.path.join(PROBES, stem + ".svg"), "rb") as f:
                self.assertEqual(features.warnings(f.read()), [])

    def test_wrong_probes_warn(self):
        expect = {"03-gradient-radial": {"gradient-focus"}, "06-filter-shadow": {"fe-drop-shadow"},
                  "12-text-basics": {"text-baseline", "text-glyph-rotate"}, "13-text-on-path": {"text-on-path"},
                  "18-css": {"css-variables"}, "19-foreign-object": {"foreign-object"},
                  "21-image-external": {"external-image"}, "22-blend-mode": {"blend-mode"},
                  "23-paint-order": {"paint-order"}, "24-non-scaling-stroke": {"non-scaling-stroke"}}
        for stem, _, _ in make_probe_decks.PROBES:
            with self.subTest(stem), open(os.path.join(PROBES, stem + ".svg"), "rb") as f:
                self.assertEqual({x.code for x in features.warnings(f.read())}, expect.get(stem, set()))

    def test_differs_on_request(self):
        with open(os.path.join(PROBES, "12-text-basics.svg"), "rb") as f:
            data = f.read()
        self.assertNotIn("text-layout", {x.code for x in features.warnings(data)})
        self.assertIn("text-layout", {x.code for x in features.warnings(data, include_differs=True)})
        self.assertEqual(len(features.scan_svg(data)), 3)

    def test_severity_vocabulary(self):
        for code, (severity, fallback, advice) in features.FEATURES.items():
            with self.subTest(code):
                self.assertIn(severity, features.SEVERITIES)
                self.assertIn(fallback, ("ok", "ignored"))
                self.assertTrue(advice)

    def test_drop_shadow_split_from_filter(self):
        blur = (b'<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><filter id="f">'
                b'<feGaussianBlur stdDeviation="1"/></filter><rect width="5" height="5" filter="url(#f)"/></svg>')
        self.assertEqual(features.warnings(blur), [])
        drop = blur.replace(b'<feGaussianBlur stdDeviation="1"/>', b'<feDropShadow dx="1" dy="1"/>')
        self.assertEqual([x.code for x in features.warnings(drop)], ["fe-drop-shadow"])

    def test_baseline_values(self):
        tpl = b'<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><text dominant-baseline="%s">a</text></svg>'
        self.assertEqual(features.scan_svg(tpl % b"alphabetic"), [])
        self.assertEqual(features.scan_svg(tpl % b"auto"), [])
        self.assertEqual([x.code for x in features.scan_svg(tpl % b"central")], ["text-baseline"])

    def codes(self, body: bytes, root: bytes = b'width="10" height="10"') -> set:
        svg = b'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" ' + root + b">" + body + b"</svg>"
        return {x.code for x in features.scan_svg(svg)}

    def test_inherited_text_properties(self):
        self.assertIn("text-baseline", self.codes(b'<g dominant-baseline="middle"><text>a</text></g>'))
        self.assertIn("text-baseline", self.codes(b'<g style="dominant-baseline: hanging"><g><text>a</text></g></g>'))
        self.assertIn("text-layout", self.codes(b'<g letter-spacing="3"><text>a</text></g>'))
        self.assertNotIn("text-baseline", self.codes(b'<g dominant-baseline="middle"><rect width="1" height="1"/></g>'))

    def test_style_block_properties(self):
        css = (b"<style>.a{dominant-baseline:central} .b{mix-blend-mode:multiply} .c{paint-order:stroke}"
               b" .d{vector-effect:non-scaling-stroke} .e{filter:url(#f)} .f{font:bold 12px/1.2 'Comic Sans MS', serif}"
               b" .g{fill:var(--x)}</style>")
        found = self.codes(css)
        for code in ("text-baseline", "blend-mode", "paint-order", "non-scaling-stroke", "filter", "missing-font",
                     "css-variables", "css-style-block"):
            self.assertIn(code, found)

    def test_fe_image_external(self):
        found = self.codes(b'<filter id="f"><feImage href="https://example.invalid/x.png"/></filter>')
        self.assertIn("external-image", found)
        self.assertNotIn("external-image", self.codes(b'<filter id="f"><feImage xlink:href="#r"/></filter>'))

    def test_font_shorthand(self):
        self.assertIn("missing-font", self.codes(b'<text style="font: 12px &quot;Comic Sans MS&quot;">a</text>'))
        self.assertIn("generic-font", self.codes(b'<text style="font: italic 12px serif">a</text>'))
        self.assertEqual(self.codes(b'<text style="font: 12px Arial, sans-serif">a</text>'), {"style-attribute"})

    def test_paint_order_default_not_flagged(self):
        for value in (b"normal", b"fill stroke markers", b"fill", b"fill stroke"):
            with self.subTest(value):
                self.assertNotIn("paint-order", self.codes(b'<rect width="1" height="1" paint-order="%s"/>' % value))
        for value in (b"stroke", b"markers", b"fill markers stroke"):
            with self.subTest(value):
                self.assertIn("paint-order", self.codes(b'<rect width="1" height="1" paint-order="%s"/>' % value))

    def test_bad_viewbox_is_its_own_finding(self):
        for vb in (b"1e 0 1 1", b"0 0 10", b"0 0 -1 5", b"a b c d"):
            with self.subTest(vb):
                found = self.codes(b"", b'width="10" height="10" viewBox="%s"' % vb)
                self.assertEqual(found, {"bad-viewbox"})

    def test_findings_are_table_rows(self):
        with open(os.path.join(PROBES, "18-css.svg"), "rb") as f:
            for x in features.scan_svg(f.read()):
                self.assertEqual((x.severity, x.fallback, x.advice), features.FEATURES[x.code])
                self.assertGreater(x.count, 0)

    def test_no_entity_expansion(self):
        bomb = (b'<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa">'
                b'<!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]>'
                b'<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><text>&b;</text></svg>')
        codes = [x.code for x in features.scan_svg(bomb)]
        self.assertNotIn("unparsable", codes)

    def test_unparsable_and_oversized(self):
        self.assertEqual([x.code for x in features.scan_svg(b"<svg")], ["unparsable"])
        big = b"<svg>" + b" " * (features.MAX_BYTES + 1) + b"</svg>"
        self.assertEqual([x.code for x in features.scan_svg(big)], ["unparsable"])

    def test_foreign_object_content_not_scanned(self):
        svg = (b'<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><foreignObject>'
               b'<div xmlns="http://www.w3.org/1999/xhtml" style="font-family: Zorblax"/></foreignObject></svg>')
        self.assertEqual([x.code for x in features.scan_svg(svg)], ["foreign-object"])


LIME = (0, 255, 0)


def secret_svg(ref: str) -> bytes:
    return (b'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="40" height="40">'
            b'<rect width="40" height="40" fill="#ffffff"/>'
            b'<image xlink:href="%s" x="0" y="0" width="40" height="40"/>'
            b'<image href="%s" x="0" y="0" width="40" height="40"/></svg>') % (ref.encode(), ref.encode())


class Sanitize(unittest.TestCase):
    """The fallback render never reads a file: needs no program, so it always runs."""

    def hrefs(self, svg: bytes) -> list:
        root = etree.fromstring(sp.sanitize_for_render(svg))
        return [v for el in root.iter() for k, v in el.attrib.items() if k.endswith("href")]

    def test_paths_and_urls_removed(self):
        for ref in ("/etc/secret.png", "secret.png", "../x/secret.png", "file:///etc/secret.png",
                    "https://example.invalid/x.png", "data:image/svg+xml;base64,PHN2Zy8+", "other.svg#frag"):
            with self.subTest(ref):
                self.assertEqual(self.hrefs(secret_svg(ref)), [])

    def test_fragments_and_raster_data_kept(self):
        self.assertEqual(len(self.hrefs(secret_svg("#r"))), 2)
        self.assertEqual(len(self.hrefs(secret_svg("data:image/png;base64,iVBORw0KGgo="))), 2)

    def test_fe_image_and_use(self):
        svg = (b'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">'
               b'<filter id="f"><feImage href="/etc/a.png"/></filter><use xlink:href="/etc/b.svg#x"/></svg>')
        self.assertEqual(self.hrefs(svg), [])


@unittest.skipUnless(sp.resvg_path(), "resvg not installed")
class RenderNoLocalFiles(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="svgpic-secret-")
        self.png = os.path.join(self.dir, "secret.png")
        Image.new("RGB", (8, 8), LIME).save(self.png)
        self.cwd = os.getcwd()
        os.chdir(self.dir)  # a relative href would resolve here if the render looked at the working directory

    def tearDown(self):
        os.chdir(self.cwd)
        shutil.rmtree(self.dir)

    def lime_share(self, png: bytes) -> float:
        a = np.asarray(Image.open(io.BytesIO(png)).convert("RGB")).astype(int)
        return float(((a[..., 1] > 200) & (a[..., 0] < 60) & (a[..., 2] < 60)).mean())

    def test_control_raw_resvg_reads_absolute_path(self):
        src = os.path.join(self.dir, "raw.svg")
        with open(src, "wb") as f:
            f.write(secret_svg(self.png))
        out = os.path.join(self.dir, "raw.png")
        subprocess.run([sp.resvg_path(), src, out], check=True, capture_output=True)
        with open(out, "rb") as f:
            self.assertGreater(self.lime_share(f.read()), 0.5, "control: unsanitised resvg should read the file")

    def test_absolute_and_relative_paths_not_rendered(self):
        for ref in (self.png, "secret.png", "./secret.png"):
            with self.subTest(ref):
                self.assertEqual(self.lime_share(sp.render_png(secret_svg(ref), 40)), 0.0)


class SlideTiming(unittest.TestCase):
    """The deck structure make_probe_decks writes, without rendering: always runs."""

    def test_transition_after_clr_map_ovr(self):
        prs = sp.new_16x9()
        slide = prs.slides.add_slide(prs.slide_layouts[6])
        sp.add_svg_picture(slide, SVG, tiny_png(), 0, 0, 100, 100)
        make_probe_decks.add_label(slide, "01 test")
        make_probe_decks.add_code(slide, 1)
        make_probe_decks.set_auto_advance(slide, 1000)
        make_probe_decks.set_auto_advance(slide, 1000)  # idempotent
        self.assertEqual([etree.QName(c).localname for c in slide._element], ["cSld", "clrMapOvr", "transition"])
        path = os.path.join(tempfile.mkdtemp(prefix="svgpic-test-"), "svgpic-t.pptx")
        try:
            prs.save(path)
            self.assertEqual(len(Presentation(path).slides[0].shapes), 2 + 2 * (make_probe_decks.CODE_BITS + 2))
        finally:
            shutil.rmtree(os.path.dirname(path))

    def test_mark_png(self):
        im = Image.open(io.BytesIO(make_probe_decks.mark_png(_png(200, 150))))
        self.assertEqual(im.convert("RGB").getpixel((1, 75)), make_probe_decks.MAGENTA)


def _png(w, h) -> bytes:
    out = io.BytesIO()
    Image.new("RGBA", (w, h), (255, 255, 255, 0)).save(out, "PNG")
    return out.getvalue()


class SlideCode(unittest.TestCase):
    def test_roundtrip_through_a_drawn_frame(self):
        man_code = {"x_frac": make_probe_decks.CODE_X / sp.SLIDE_W, "y_frac": make_probe_decks.CODE_Y / sp.SLIDE_H,
                    "cell_w_frac": make_probe_decks.CELL / sp.SLIDE_W,
                    "cell_h_frac": make_probe_decks.CELL / sp.SLIDE_H, "bits": make_probe_decks.CODE_BITS}
        from svg.picture import compare
        for n in (1, 5, 28, 127):
            for W, H in ((1920, 1080), (1280, 720)):
                im = Image.new("RGB", (W, H), "white")
                px = im.load()
                for col, row, black in make_probe_decks.code_cells(n):
                    x0 = int((man_code["x_frac"] + col * man_code["cell_w_frac"]) * W)
                    y0 = int((man_code["y_frac"] + row * man_code["cell_h_frac"]) * H)
                    for x in range(x0, int(x0 + man_code["cell_w_frac"] * W)):
                        for y in range(y0, int(y0 + man_code["cell_h_frac"] * H)):
                            px[x, y] = (0, 0, 0) if black else (255, 255, 255)
                self.assertEqual(compare.decode(im, man_code), n)
        self.assertIsNone(compare.decode(Image.new("RGB", (1280, 720), "white"), man_code))
        self.assertIsNone(compare.decode(Image.new("RGB", (1280, 720), "black"), man_code))


@unittest.skipUnless(sp.resvg_path(), "resvg not installed")
class Decks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.dir = tempfile.mkdtemp(prefix="svgpic-test-")
        cls.man = make_probe_decks.build(cls.dir)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.dir)

    def test_transition_position_and_content(self):
        for deck in ("svgpic-probes", "svgpic-marked"):
            with zipfile.ZipFile(os.path.join(self.dir, deck + ".pptx")) as z:
                for i in range(1, len(make_probe_decks.PROBES) + 1):
                    sld = etree.fromstring(z.read(f"ppt/slides/slide{i}.xml"))
                    names = [etree.QName(c).localname for c in sld]
                    self.assertEqual(names, ["cSld", "clrMapOvr", "transition"])
                    self.assertEqual(sld.find("p:transition", NS).attrib, {"advTm": "1000"})
                    self.assertFalse(any(n.startswith("ppt/notesSlides") for n in z.namelist()))

    def test_marked_fallback_has_magenta_frame(self):
        with zipfile.ZipFile(os.path.join(self.dir, "svgpic-marked.pptx")) as z:
            pngs = [n for n in z.namelist() if n.endswith(".png")]
            im = Image.open(io.BytesIO(z.read(pngs[0]))).convert("RGB")
        self.assertEqual(im.getpixel((2, im.height // 2)), make_probe_decks.MAGENTA)

    def test_honest_fallback_is_resvg(self):
        with zipfile.ZipFile(os.path.join(self.dir, "svgpic-probes.pptx")) as z:
            pngs = [n for n in z.namelist() if n.endswith(".png")]
            im = Image.open(io.BytesIO(z.read(pngs[0])))
        self.assertEqual(im.size, (1600, 1200))

    @unittest.skipUnless(shutil.which("soffice"), "soffice not installed")
    def test_libreoffice_converts(self):
        profile = tempfile.mkdtemp(prefix="svgpic-lo-")
        try:
            subprocess.run(["soffice", f"-env:UserInstallation=file://{profile}", "--headless", "--convert-to",
                            "pdf", "--outdir", self.dir, os.path.join(self.dir, "svgpic-probes.pptx")],
                           check=True, capture_output=True, timeout=300)
            self.assertGreater(os.path.getsize(os.path.join(self.dir, "svgpic-probes.pdf")), 10000)
        finally:
            shutil.rmtree(profile, ignore_errors=True)


if __name__ == "__main__":
    unittest.main()
