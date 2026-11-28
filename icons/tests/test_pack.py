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
        self.assertEqual(pack.meta["counts"]["icons"], 16)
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

    def test_reader_flag(self):
        src = H.make_fixture_source(self.tmp)
        rep = B.build(H.fixture_recipe(), src, self.tmp / "out", reader=True)
        with zipfile.ZipFile(rep["path"]) as zf:
            info = zf.getinfo("bin/deck-icons-fixture")
            script = zf.read(info).decode()
        self.assertEqual(info.external_attr >> 16, 0o100755)
        self.assertNotIn("eval", script)
        for net in ("curl", "wget", "http"):
            self.assertNotIn(net, script)
        self.assertIn("*[!a-z0-9-]*", script)
        self.assertEqual(P.load_pack(rep["path"]).meta["reader"], "bin/deck-icons-fixture")
        block = B.toml_block(rep)
        self.assertEqual(block.count("[[tools.artifacts]]"), 4)
        self.assertIn('programs = ["deck-icons-fixture"]', block)
        self.assertIn("icons-fixture-1.0.0/pptx-icons-fixture-1.0.0.zip", block)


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
        with self.assertRaisesRegex(P.PackError, r"1 icons rejected.*<script> element: 1 \(evil\)"):
            self.build(files)
        rep = self.build(files, max_rejected=1)
        self.assertEqual(rep["rejected"], {"<script> element": ["evil"]})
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

    def test_tampered_pack(self):
        folder = self.tmp / "pack"
        with zipfile.ZipFile(H.fixture_pack()) as zf:
            zf.extractall(folder)
        (folder / "svg" / "extra.svg").write_bytes(SVG)
        (folder / "svg" / "dna.svg").write_bytes(SVG.replace(b"<path", b'<path onclick="x()"'))
        with self.assertRaises(P.PackError) as cm:
            P.load_pack(folder)
        self.assertIn("unexpected files: ['svg/extra.svg']", str(cm.exception))
        (folder / "svg" / "extra.svg").unlink()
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

    def test_member_names(self):
        for bad in ("/etc/passwd", "a/../b", "..", "a//b", "C:/x", "a\\b", "./a"):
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
