"""The builder and the validator: the fixture end to end, refusals, licence overrides, and the real Lucide pack."""

from __future__ import annotations

import hashlib
import io
import json
import os
import shutil
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

from icons import build_pack as B
from icons import pack as P
from icons import search as S
from icons.tests import helpers as H

SVG = b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M2 2h20"/></svg>'
META = b'{"tags": ["line"], "categories": ["shapes"]}'


class Temp(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="icons-test-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def archive(self, files: dict[str, bytes], name="up.zip") -> Path:
        path = self.tmp / name
        H.write_stored_zip(path, files)
        return path

    def build(self, files: dict[str, bytes], **recipe_changes):
        src = self.archive(files)
        r = H.recipe_for(src)
        r.update(recipe_changes)
        return B.build(r, src, self.tmp / "out")


class Fixture(Temp):
    def test_recipe_pins_the_fixture_archive(self):
        src = H.make_fixture_source(self.tmp)
        r = H.fixture_recipe()
        digest = hashlib.sha256(src.read_bytes()).hexdigest()
        self.assertEqual(
            (digest, src.stat().st_size),
            (r["upstream"]["sha256"], r["upstream"]["size"]),
            "fixture files changed: update sha256 and size in icons/tests/fixture/recipe.json",
        )

    def test_build_twice_same_bytes(self):
        src = H.make_fixture_source(self.tmp)
        a = B.build(H.fixture_recipe(), src, self.tmp / "a")
        b = B.build(H.fixture_recipe(), src, self.tmp / "b")
        self.assertEqual(a["sha256"], b["sha256"])
        self.assertEqual(a["path"].read_bytes(), b["path"].read_bytes())
        with zipfile.ZipFile(a["path"]) as zf:
            infos = zf.infolist()
        self.assertEqual([i.filename for i in infos], sorted(i.filename for i in infos))
        self.assertTrue(all(i.date_time == (1980, 1, 1, 0, 0, 0) for i in infos))
        self.assertTrue(all(i.external_attr >> 16 == 0o100644 for i in infos))

    def test_pack_validates_and_index_round_trips(self):
        rep_path = H.fixture_pack()
        pack = P.load_pack(rep_path)
        self.assertEqual(pack.meta["counts"]["icons"], 24)
        self.assertEqual(pack.meta["counts"]["skipped_deprecated"], 1)
        ids = [e["i"] for e in pack.index["icons"]]
        self.assertNotIn("flask-round", ids)  # deprecated upstream
        self.assertEqual(B.dumps(pack.index), zipfile.ZipFile(rep_path).read("index.json"))
        by_id = {e["i"]: e for e in pack.index["icons"]}
        self.assertEqual(by_id["pill"]["b"], [32, 16])
        self.assertEqual(by_id["cell"]["n"], "Cell (biology)")
        self.assertEqual(by_id["circle-arrow-right"]["s"], ["arrow-right-circle"])
        # unpacked to a folder, the same pack validates too
        folder = self.tmp / "unpacked"
        with zipfile.ZipFile(rep_path) as zf:
            for name in zf.namelist():
                (folder / name).parent.mkdir(parents=True, exist_ok=True)
                (folder / name).write_bytes(zf.read(name))
        self.assertEqual(P.load_pack(folder).index, pack.index)

    def test_licence_overrides_per_icon(self):
        index = json.loads(zipfile.ZipFile(H.fixture_pack()).read("index.json"))
        lic = {e["i"]: e.get("l", index["l"]) for e in index["icons"]}
        # dna and arrow-right by id, triangle-alert through its alias alert-triangle,
        # microbe through its own metadata's licence value
        credited = sorted(k for k, v in lic.items() if v == "cc0-credit")
        self.assertEqual(credited, ["arrow-right", "dna", "microbe", "triangle-alert"])
        microbe = next(e for e in index["icons"] if e["i"] == "microbe")
        self.assertEqual(microbe["a"], "A. Tester")
        self.assertIn("A. Tester", microbe["cr"])
        self.assertNotIn("cr", next(e for e in index["icons"] if e["i"] == "dna"))

    def test_unresolved_override_refuses(self):
        src = H.make_fixture_source(self.tmp)
        r = H.recipe_for(src)
        r["overrides"] = [{"licence": "cc0-credit", "names": ["no-such-icon"]}]
        with self.assertRaisesRegex(P.PackError, "no-such-icon"):
            B.build(r, src, self.tmp / "out")

    def test_toml_block_is_one_pack_of_the_data_tool(self):
        rep = B.build(H.fixture_recipe(), H.make_fixture_source(self.tmp), self.tmp / "out")
        block = B.toml_block(rep)
        self.assertEqual(block.count("[[tools.packs]]"), 1)
        self.assertIn('id = "fixture"', block)
        self.assertIn('platform = "any"', block)
        self.assertIn('sha256 = "%s"' % rep["sha256"], block)
        self.assertNotIn("programs", block)
        self.assertIn("icons-fixture-1.0.0/pptx-icons-fixture-1.0.0.zip", block)

    def test_validator_refuses_programs_and_stray_files(self):
        src = H.make_fixture_source(self.tmp)
        rep = B.build(H.fixture_recipe(), src, self.tmp / "out")
        with zipfile.ZipFile(rep["path"]) as zf:
            files = {i.filename: (zf.read(i), i.external_attr >> 16) for i in zf.infolist()}
        exe = dict(files)
        exe["svg/regular/dna.svg"] = (files["svg/regular/dna.svg"][0], 0o100755)
        B.write_zip(self.tmp / "exe.zip", exe)
        with self.assertRaisesRegex(P.PackError, "execute bit"):
            P.load_pack(self.tmp / "exe.zip")
        stray = dict(files)
        stray["bin/deck-icons-fixture"] = (b"#!/bin/sh\n", 0o100644)
        B.write_zip(self.tmp / "stray.zip", stray)
        with self.assertRaisesRegex(P.PackError, "outside pack.json"):
            P.load_pack(self.tmp / "stray.zip")

    def test_shared_alias_override_reaches_every_icon(self):
        files = H.fixture_files()
        files["icons/warning-sign.svg"] = SVG
        files["icons/warning-sign.json"] = b'{"tags": ["caution"], "aliases": ["alert-triangle"]}'
        rep = self.build(files)
        index = json.loads(zipfile.ZipFile(rep["path"]).read("index.json"))
        lic = {e["i"]: e.get("l", index["l"]) for e in index["icons"]}
        self.assertEqual(lic["triangle-alert"], "cc0-credit")
        self.assertEqual(lic["warning-sign"], "cc0-credit")
        o = rep["overrides"][0]
        self.assertEqual(o["shared_aliases"], {"alert-triangle": ["triangle-alert", "warning-sign"]})
        self.assertEqual(o["icons"], 4)

    def test_lucide_credit_carries_the_exact_notices(self):
        r = B.load_recipe(Path(__file__).resolve().parents[1] / "sets" / "lucide.json")
        text = (r["_dir"] / r["licence_files"]["LICENSES/lucide-LICENSE.txt"]["file"]).read_text()
        notices = [line.strip() for line in text.splitlines() if line.startswith("Copyright (c)")]
        self.assertEqual(len(notices), 2)
        credit = {lic["key"]: lic["credit"] for lic in r["licences"]}
        self.assertIn(notices[0], credit["isc"])
        self.assertIn(notices[1], credit["mit-feather"])
        for c in credit.values():
            self.assertIn("https://lucide.dev", c)


class Refusals(Temp):
    def test_wrong_sha256(self):
        src = H.make_fixture_source(self.tmp)
        r = H.fixture_recipe()
        r["upstream"]["sha256"] = "0" * 64
        with self.assertRaisesRegex(P.PackError, "refusing to open"):
            B.build(r, src, self.tmp / "out")

    def test_wrong_size(self):
        src = H.make_fixture_source(self.tmp)
        r = H.fixture_recipe()
        r["upstream"]["size"] += 1
        with self.assertRaisesRegex(P.PackError, "refusing to open"):
            B.build(r, src, self.tmp / "out")

    def test_dotdot_member(self):
        files = H.fixture_files()
        files["icons/../../evil.svg"] = SVG
        with self.assertRaisesRegex(P.PackError, r"'\.\.'"):
            self.build(files)

    def test_tar_link_member(self):
        path = self.tmp / "up.tar.gz"
        with tarfile.open(path, "w:gz") as tf:
            for name, data in H.fixture_files().items():
                ti = tarfile.TarInfo(name)
                ti.size = len(data)
                tf.addfile(ti, io.BytesIO(data))
            link = tarfile.TarInfo("icons/link.svg")
            link.type = tarfile.SYMTYPE
            link.linkname = "/etc/passwd"
            tf.addfile(link)
        r = H.recipe_for(path)
        r["upstream"]["format"] = "tar.gz"
        with self.assertRaisesRegex(P.PackError, "not a regular file"):
            B.build(r, path, self.tmp / "out")

    def test_script_svg(self):
        files = H.fixture_files()
        files["icons/evil.svg"] = SVG.replace(b"</svg>", b"<script>alert(1)</script></svg>")
        files["icons/evil.json"] = META
        with self.assertRaisesRegex(P.PackError, r"1 icons rejected.*<script> element: 1 \(icons/evil\.svg\)"):
            self.build(files)
        rep = self.build(files, max_rejected=1)
        self.assertEqual(rep["rejected"], {"<script> element": ["icons/evil.svg"]})
        self.assertNotIn("svg/evil.svg", zipfile.ZipFile(rep["path"]).namelist())

    def test_entity_bomb(self):
        bomb = (
            b'<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa">'
            + b"".join(b'<!ENTITY %c "&%c;&%c;&%c;&%c;&%c;&%c;&%c;&%c;&%c;&%c;">' % ((98 + k,) + (97 + k,) * 10) for k in range(8))
            + b']><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><text>&i;</text></svg>'
        )
        files = H.fixture_files()
        files["icons/bomb.svg"] = bomb
        files["icons/bomb.json"] = META
        with self.assertRaisesRegex(P.PackError, "rejected"):
            self.build(files)
        with self.assertRaises(P.SvgRejected):
            P.check_svg(bomb)

    def test_oversized_index_builder(self):
        with mock.patch.object(P, "INDEX_CAP", 500):
            with self.assertRaisesRegex(P.PackError, "over the 500 byte cap"):
                B.build(H.fixture_recipe(), H.make_fixture_source(self.tmp), self.tmp / "out")

    def test_oversized_index_validator(self):
        folder = self.tmp / "pack"
        with zipfile.ZipFile(H.fixture_pack()) as zf:
            zf.extractall(folder)  # our own pack: names already checked by load_pack
        index = folder / "index.json"
        index.write_bytes(index.read_bytes().rstrip(b"\n") + b" " * P.INDEX_CAP)
        with self.assertRaisesRegex(P.PackError, "larger than"):
            P.load_pack(folder)

    def test_duplicate_names(self):
        import warnings

        dup = self.tmp / "dup.zip"
        with warnings.catch_warnings():
            warnings.simplefilter("ignore")
            with zipfile.ZipFile(dup, "w") as zf:
                zf.writestr("icons/a.svg", SVG.replace(b"<path", b"<script>1</script><path"))
                zf.writestr("icons/a.svg", SVG)
        with self.assertRaisesRegex(P.PackError, "twice"):
            P.read_archive(dup, "zip", lambda n: True)
        pack = self.tmp / "duppack.zip"
        with zipfile.ZipFile(H.fixture_pack()) as src, warnings.catch_warnings():
            warnings.simplefilter("ignore")
            with zipfile.ZipFile(pack, "w") as zf:
                for info in src.infolist():
                    zf.writestr(info, src.read(info))
                zf.writestr("svg/regular/dna.svg", SVG)
        with self.assertRaisesRegex(P.PackError, "appears twice"):
            P.load_pack(pack)

    def test_tampered_pack(self):
        folder = self.tmp / "pack"
        with zipfile.ZipFile(H.fixture_pack()) as zf:
            zf.extractall(folder)
        (folder / "svg" / "regular" / "extra.svg").write_bytes(SVG)
        (folder / "svg" / "regular" / "dna.svg").write_bytes(SVG.replace(b"<path", b'<path onclick="x()"'))
        with self.assertRaises(P.PackError) as cm:
            P.load_pack(folder)
        self.assertIn("unexpected files: ['svg/regular/extra.svg']", str(cm.exception))
        (folder / "svg" / "regular" / "extra.svg").unlink()
        with self.assertRaisesRegex(P.PackError, "event handler"):
            P.load_pack(folder)

    def test_bad_index_entries(self):
        errors, warnings = [], []
        idx = {"v": 1, "set": "x", "ver": "1", "l": "a", "lic": {"a": "MIT"}, "svg": P.SVG_PATH,
               "icons": [{"i": "B", "b": [24, 24]}, {"i": "ok", "b": [0, 1], "zz": 1}, {"i": "ok", "b": [1, 1], "l": "a"}]}
        P.validate_index(idx, 100, errors, warnings)
        text = "\n".join(errors)
        for needle in ("'B' is not lowercase", "unknown keys ['zz']", "both positive", "unique and sorted", "equals the default"):
            self.assertIn(needle, text)


class SvgCheck(unittest.TestCase):
    def ok(self, svg: bytes):
        return P.check_svg(svg)

    def bad(self, svg: bytes, reason: str):
        with self.assertRaisesRegex(P.SvgRejected, reason):
            P.check_svg(svg)

    def test_accepts_plain_and_strips_plain_doctype(self):
        body, size = self.ok(SVG)
        self.assertEqual((body, size), (SVG, (24.0, 24.0)))
        doc = b'<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">'
        body, _ = self.ok(doc + SVG)
        self.assertEqual(body, SVG)
        _, size = self.ok(b'<svg xmlns="http://www.w3.org/2000/svg" width="32px" height="16"/>')
        self.assertEqual(size, (32.0, 16.0))
        self.ok(SVG.replace(b"<path", b'<path fill="url(#g)" style="stroke: url( \'#h\')"'))
        self.ok(SVG.replace(b"<path", b'<use href="#p"/><path'))

    def test_rejects(self):
        self.bad(SVG.replace(b"<path", b'<path onload="x()"'), "event handler")
        self.bad(SVG.replace(b"<path", b'<foreignObject/><path'), "foreignobject")
        self.bad(SVG.replace(b"<path", b'<image href="https://example.com/x.png"/><path'), "external reference")
        self.bad(SVG.replace(b"<path", b'<use xmlns:xlink="http://www.w3.org/1999/xlink" xlink:href="other.svg#a"/><path'), "external reference")
        self.bad(SVG.replace(b"<path", b'<path fill="url(http://example.com/f)"'), "external url")
        self.bad(SVG.replace(b"<path", b"<style>@import 'x.css';</style><path"), "@import")
        self.bad(SVG.replace(b"<path", b'<a href="javascript:x()"/><path'), "external reference")
        self.bad(b'<?xml-stylesheet href="x.css"?>' + SVG, "processing instruction")
        self.bad(b'<!DOCTYPE svg SYSTEM "x" [<!ENTITY e "x">]>' + SVG, "entity")
        self.bad(b"<html/>", "not an SVG")
        self.bad(b"<svg", "not well-formed")
        self.bad(SVG.replace(b'viewBox="0 0 24 24"', b'viewBox="0 0 0 24"'), "viewBox")
        with self.assertRaisesRegex(P.SvgRejected, "larger"):
            P.check_svg(SVG, cap=10)

    def test_rejects_animation(self):
        x = b' xmlns:xlink="http://www.w3.org/1999/xlink"'
        base = SVG.replace(b"<svg ", b"<svg" + x + b" ")
        self.bad(base.replace(b"<path", b'<image xlink:href="#a"><set attributeName="xlink:href" to="https://e.example/x.png"/></image><path'), "<set>")
        self.bad(base.replace(b"<path", b'<use href="#a"><animate attributeName="xlink:href" values="https://e.example/x.svg#a"/></use><path'), "<animate>")
        for el in (b"animateTransform", b"animateMotion", b"discard"):
            self.bad(SVG.replace(b"<path", b"<" + el + b"/><path"), "element")

    def test_rejects_css_tricks(self):
        self.bad(SVG.replace(b"<path", b"<style>rect{fill:u\\72l(https://e.example/x.svg#p)}</style><path"), "backslash")
        self.bad(SVG.replace(b"<path", b'<style>@\\69mport "https://e.example/x.css";</style><path'), "backslash")
        self.bad(SVG.replace(b"<path", b'<path style="fill:u\\rl(https://e.example/p)"'), "backslash")
        self.bad(SVG.replace(b"<path", b"<path fill=\"u/**/rl(https://e.example/p)\""), "comment")
        self.bad(SVG.replace(b"<path", b"<path style=\"fill:image-set('https://e.example/x.png' 1x)\""), "image-set")
        self.bad(SVG.replace(b"<path", b"<style>@font-face{src(https://e.example/f)}</style><path"), "src")

    def test_rejects_other_encodings(self):
        doc = '<?xml version="1.0" encoding="UTF-16"?><!DOCTYPE svg [<!ENTITY e "x">]>' + SVG.decode()
        self.bad(doc.encode("utf-16"), "NUL")
        self.bad(doc.encode("utf-32"), "NUL")
        self.bad(b'<?xml version="1.0" encoding="ISO-8859-1"?>' + SVG, "encoding other than UTF-8")
        self.bad(b"\xff\xfe" + SVG, "not UTF-8")
        self.bad(SVG.replace(b"M2", b"M\xe92"), "not UTF-8")
        body, _ = self.ok(b'\xef\xbb\xbf<?xml version="1.0" encoding="utf-8"?>' + SVG)
        self.assertTrue(body.startswith(b"<?xml"))  # the UTF-8 byte order mark is dropped
        doctype = b'<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "x.dtd">'
        body, _ = self.ok(doctype + SVG)
        self.assertNotIn(b"DOCTYPE", body.upper())

    def test_rejects_xml_base_and_foreign_namespaces(self):
        self.bad(SVG.replace(b"<path", b'<g xml:base="https://e.example/"><use href="#a"/></g><path'), "xml:base")
        self.bad(SVG.replace(b"<path", b'<div xmlns="http://www.w3.org/1999/xhtml"><img src="https://e.example/x.png"/></div><path'), "namespace")
        self.bad(SVG.replace(b"<path", b'<link xmlns="http://www.w3.org/1999/xhtml" rel="stylesheet" href="#x"/><path'), "namespace")
        self.bad(SVG.replace(b"<path", b'<x src="https://e.example/x"/><path'), "<x>")
        self.bad(SVG.replace(b"<path", b'<path xmlns:f="urn:f" f:href="x"'), "namespace urn:f")
        self.bad(SVG.replace(b"<path", b'<cursor href="#c"/><path'), "<cursor>")
        ok = SVG.replace(b"<svg ", b'<svg xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" xml:space="preserve" ')
        self.ok(ok.replace(b"<path", b'<path inkscape:label="line"'))
        self.ok(SVG.replace(b"<path", b'<metadata><title>t</title></metadata><path'))

    def test_style_holds_text_only(self):
        tail = SVG.replace(b"<path", b"<style><g/>@import url(https://e.example/x.css);</style><path")
        self.bad(tail, "element inside <style>")
        with self.assertRaisesRegex(P.SvgRejected, "element inside <style>"):
            P.clean_svg(tail)
        self.bad(SVG.replace(b"<path", b"<style>rect{}<![CDATA[@im]]><![CDATA[port url(https://e);]]></style><path"), "@import")

    def test_stripping_never_changes_the_drawing(self):
        ink = b'xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" inkscape:version="1" '
        base = SVG.replace(b"<svg ", b"<svg " + ink)

        def refused(svg: bytes, reason: str):
            with self.assertRaisesRegex(P.SvgRejected, reason):
                P.clean_svg(svg)

        refused(base.replace(b"<svg ", b'<svg xmlns:s="http://www.w3.org/2000/svg" ').replace(b"<path", b'<path s:fill="red"'), "prefixed SVG-namespace attribute")
        refused(base.replace(b"<path", b"<text>a<inkscape:x/>b</text><path"), "text after an element")
        refused(base.replace(b"<path", b"<metadata><style>rect{fill:red}</style></metadata><path"), "SVG elements inside metadata")
        refused(
            base.replace(b"<path", b'<switch><foreignObject requiredExtensions="http://ns.adobe.com/AdobeIllustrator/10.0/"/></switch><path'),
            "foreignobject",
        )
        refused(b'<!DOCTYPE svg [<!ENTITY lt "Q">]>' + SVG, "redefines the predefined entity lt")
        big = b'<!DOCTYPE svg [<!ENTITY a "' + b"x" * 500 + b'">]>' + SVG.replace(b"<path", b"<text>" + b"&a;" * 100 + b"</text><path")
        refused(big, "entity expansion too large")
        deep = base.replace(b"<path", b"<g>" * 3000 + b"</g>" * 3000 + b"<path")
        refused(deep, "nested deeper")
        # entities expand as XML does: not inside comments
        body, _, changes = P.clean_svg(b'<!DOCTYPE svg [<!ENTITY a "b">]>' + SVG.replace(b"<path", b"<!-- &a; --><text>&a;</text><path"))
        self.assertIn(b"<text>b</text>", body)
        self.assertIn("1 DTD text entities expanded", changes)

    def test_latin1_is_transcoded(self):
        data = ('<?xml version="1.0" encoding="ISO-8859-1"?>' + SVG.decode().replace("<path", "<title>caf\xe9</title><path")).encode("latin-1")
        body, _, changes = P.clean_svg(data)
        self.assertIn("café".encode(), body)
        self.assertIn("transcoded from iso-8859-1 to UTF-8", changes)

    def test_embedded_rights(self):
        data = (
            b'<svg xmlns="http://www.w3.org/2000/svg" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" '
            b'xmlns:cc="http://creativecommons.org/ns#" xmlns:dc="http://purl.org/dc/elements/1.1/" viewBox="0 0 1 1">'
            b'<metadata><rdf:RDF><cc:Work><dc:creator><cc:Agent><dc:title>Jan</dc:title></cc:Agent></dc:creator>'
            b'<dc:creator>Matplotlib v3.7.1, https://matplotlib.org/</dc:creator>'
            b'<cc:license rdf:resource="http://artlibre.org/licence/lal"/></cc:Work></rdf:RDF></metadata>'
            b'<a rel="license" href="https://creativecommons.org/licenses/by/4.0/deed.en"/></svg>'
        )
        info = P.embedded_rights(data)
        self.assertEqual(info["creators"], ["Jan"])
        self.assertEqual([P.licence_family(u) for u in info["licences"]], ["LAL-1.3", "CC-BY-4.0"])
        self.assertEqual(P.licence_family("http://creativecommons.org/licenses/publicdomain/"), "public-domain")
        self.assertIsNone(P.licence_family("https://example.org/my-licence"))

    def test_member_names(self):
        for bad in ("/etc/passwd", "a/../b", "..", "a//b", "C:/x", "a\\b", "./a", "a\nb", "a\x01b", "a\x7fb"):
            with self.subTest(bad=bad), self.assertRaises(P.PackError):
                P.check_member_name(bad)
        self.assertEqual(P.check_member_name("icons/a.svg"), "icons/a.svg")


class Fetch(Temp):
    def test_copy_verified(self):
        data = b"x" * 1000
        sha = hashlib.sha256(data).hexdigest()
        B.copy_verified(io.BytesIO(data), self.tmp / "ok", sha, 1000)
        self.assertEqual((self.tmp / "ok").read_bytes(), data)
        with self.assertRaisesRegex(P.PackError, "larger"):
            B.copy_verified(io.BytesIO(data + b"y"), self.tmp / "big", sha, 1000)
        self.assertFalse((self.tmp / "big").exists())
        with self.assertRaisesRegex(P.PackError, "pins"):
            B.copy_verified(io.BytesIO(b"z" * 1000), self.tmp / "bad", sha, 1000)
        self.assertFalse((self.tmp / "bad").exists())

    def test_fetch_refuses_unpinned_urls_and_used_folders(self):
        for url in ("http://x/a.zip", "https://x/releases/latest/a.zip", "https://x/main/a.zip"):
            with self.assertRaisesRegex(P.PackError, "pinned https"):
                B.fetch(url, self.tmp / "new", "0" * 64, 1)
        (self.tmp / "used").mkdir()
        (self.tmp / "used" / "f").write_bytes(b"")
        with self.assertRaisesRegex(P.PackError, "new or empty"):
            B.fetch("https://x/a.zip", self.tmp / "used", "0" * 64, 1)


@unittest.skipUnless(os.environ.get("LUCIDE_PACK"), "set LUCIDE_PACK to a built Lucide pack to run")
class Lucide(unittest.TestCase):
    def test_lucide_pack(self):
        pack = P.load_pack(Path(os.environ["LUCIDE_PACK"]))
        self.assertEqual(pack.meta["set"], "lucide")
        n = pack.meta["counts"]["icons"]
        self.assertGreater(n, 2000)
        self.assertLessEqual(pack.index_bytes, P.INDEX_CAP)
        self.assertLess(pack.index_bytes * 6000 // n, 1 << 20, "index would exceed 1 MiB at 6,000 icons")
        lic = {e["i"]: e.get("l", pack.index["l"]) for e in pack.index["icons"]}
        self.assertEqual(lic["dna"], "isc")
        self.assertEqual(lic["arrow-right"], "mit-feather")
        self.assertEqual(lic["circle-exclamation-point"], "mit-feather")  # Feather's alert-circle, by alias
        self.assertEqual(pack.meta["counts"]["licences"]["mit-feather"], 114)
        idx = S.Prepared(pack.index)
        self.assertEqual(S.search(idx, "dna")[0]["id"], "dna")
        self.assertEqual(S.search(idx, "microscpe")[0]["id"], "microscope")
        self.assertEqual(S.search(idx, "heart pulse")[0]["id"], "heart-pulse")
        self.assertEqual(S.search(idx, "mice")[0]["id"], "mouse")
        self.assertIn("germ", [h["id"] for h in S.search(idx, "bacteria", 5)])
        self.assertEqual(S.search(idx, "drug")[0]["id"], "pill")


if __name__ == "__main__":
    unittest.main()
