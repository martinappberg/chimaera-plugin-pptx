"""Each set's reader on a tiny archive in that set's layout, drawn here (no real icons in git)."""

from __future__ import annotations

import copy
import hashlib
import json
import shutil
import tempfile
import unittest
import zipfile
from pathlib import Path

from icons import build_pack as B
from icons import pack as P
from icons import readers as R
from icons import search as S
from icons.tests import helpers as H

SETS = Path(__file__).resolve().parents[1] / "sets"

PLAIN = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}"><circle cx="5" cy="5" r="4"/></svg>'


def svg(w=10, h=10) -> bytes:
    return PLAIN.format(w=w, h=h).encode()


INKSCAPE = b"""<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
     xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"
     xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:cc="http://creativecommons.org/ns#"
     viewBox="0 0 20 10" sodipodi:docname="cell.svg" inkscape:export-filename="C:\\Users\\x\\cell.png">
  <sodipodi:namedview id="nv" pagecolor="#ffffff"/>
  <metadata><rdf:RDF><cc:Work rdf:about=""><cc:license rdf:resource="http://creativecommons.org/licenses/by/4.0/"/></cc:Work></rdf:RDF></metadata>
  <g inkscape:label="Layer 1" inkscape:groupmode="layer"><rect width="20" height="10"/></g>
</svg>
"""

ILLUSTRATOR = b"""<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd" [
\t<!ENTITY ns_extend "http://ns.adobe.com/Extensibility/1.0/">
\t<!ENTITY ns_ai "http://ns.adobe.com/AdobeIllustrator/10.0/">
]>
<svg xmlns:x="&ns_extend;" xmlns:i="&ns_ai;" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">
<switch>
\t<foreignObject requiredExtensions="&ns_ai;" x="0" y="0" width="1" height="1"><i:pgfRef xlink:href="#adobe_illustrator_pgf" xmlns:xlink="http://www.w3.org/1999/xlink"/></foreignObject>
\t<g i:extraneous="self"><rect width="10" height="10"/></g>
</switch>
<i:pgf id="adobe_illustrator_pgf"><![CDATA[eJzLSM3JyQcABiwCFQ==]]></i:pgf>
</svg>
"""

RASTER = b'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 10 10"><image xlink:href="data:image/png;base64,iVBORw0KGgo=" width="10" height="10"/></svg>'

def rdf(licence: str, creator: str = "") -> bytes:
    who = f"<dc:creator><cc:Agent><dc:title>{creator}</dc:title></cc:Agent></dc:creator>" if creator else ""
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" '
        'xmlns:cc="http://creativecommons.org/ns#" xmlns:dc="http://purl.org/dc/elements/1.1/" viewBox="0 0 10 10">'
        f'<metadata><rdf:RDF><cc:Work rdf:about="">{who}<cc:license rdf:resource="{licence}"/></cc:Work></rdf:RDF></metadata>'
        '<rect width="10" height="10"/></svg>'
    ).encode()


LOGO = b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="9" height="9"/><g id="SIB_logo"><path d="M1 1h2"/></g></svg>'

BOMB = b'<!DOCTYPE svg [<!ENTITY a "aaaa"><!ENTITY b "&a;&a;&a;">]><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><text>&b;</text></svg>'


class Temp(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="icons-readers-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def recipe(self, set_name: str, files: dict[str, bytes], name="up.zip", fmt="zip", **changes) -> tuple[dict, Path]:
        """The committed recipe, re-pinned to a hand-made archive."""
        src = self.tmp / name
        H.write_stored_zip(src, files)
        r = B.load_recipe(SETS / f"{set_name}.json")
        r = copy.deepcopy(r)
        r["upstream"].update(sha256=hashlib.sha256(src.read_bytes()).hexdigest(), size=src.stat().st_size, format=fmt)
        for k, v in changes.items():
            if isinstance(v, dict) and isinstance(r.get(k), dict):
                r[k].update(v)
            else:
                r[k] = v
        return r, src


class Bioicons(Temp):
    ROOT = "bioicons-x/"

    def files(self) -> dict[str, bytes]:
        base = self.ROOT + "static/icons/"
        authors = {"Simon Dürr": "https://example.org/simon", "Servier": "https://smart.servier.com/"}
        return {
            base + "authors.json": json.dumps(authors).encode(),
            base + "cc-0/Cell_types/Simon_Dürr/T_cell.svg": svg(),
            base + "cc-0/Animals/Simon_Dürr/mouse.svg": svg(),
            base + "cc-by-4.0/Animals/DBCLS/mouse.svg": svg(),
            base + "cc-by-4.0/Cell_types/DBCLS/cell.svg": INKSCAPE,
            base + "cc-by-4.0/Cell_types/DBCLS/membrane.svg": ILLUSTRATOR,
            base + "cc-by-4.0/Cell_types/DBCLS/photo.svg": RASTER,
            base + "cc-by-4.0/Cell_types/DBCLS/bomb.svg": BOMB,
            base + "cc-by-3.0/Human_physiology/Servier/heart.svg": svg(),
            base + "cc-by-3.0/Human_physiology/Other_Person/lung.svg": svg(),
            base + "mit/Scientific_graphs/dbs-sticky/area.svg": svg(),
            base + "cc-by-sa-4.0/Lab_apparatus/Someone/incubator.svg": svg(),
            base + "bsd/Machine_Learning/Facebook/PyTorch.svg": svg(),
            base + "cc-0/Genetics/NCBI/GEO_logo.svg": svg(),
            base + "cc-0/Chemo-_and_Bioinformatics/Galaxy/galaxy.svg": svg(),
            base + "cc-by-3.0/Cell_types/ModifiedFrom_Servier/retina_rod_cell.svg": svg(),
            base + "cc-by-4.0/Microbiology/SwissBioPics/Animal_cells.svg": LOGO,
            base + "cc-0/General_items/OpenClipart/smartphone.svg": rdf("http://artlibre.org/licence/lal", "Someone Else"),
            base + "cc-0/General_items/OpenClipart/camera.svg": rdf("http://creativecommons.org/licenses/publicdomain/", "flomar"),
            base + "cc-0/General_items/OpenClipart/document.svg": rdf("http://creativecommons.org/licenses/publicdomain/"),
            base + "cc-by-4.0/General_items/scientific-article.svg": svg(),
            base + "cc-0/Human_physiology/Simon_Dürr/basalGanglia.svg": svg(),
            base + "cc-0/Cell_types/Simon_Dürr/sperm.svg": RASTER,
            base + "cc-by-4.0/Cell_types/DBCLS/sperm.svg": svg(),
        }

    def build(self, **changes):
        r, src = self.recipe(
            "bioicons",
            self.files(),
            layout={"root": self.ROOT},
            exclude=[
                {"reason": "share-alike", "groups": ["cc-by-sa-3.0", "cc-by-sa-4.0"]},
                {"reason": "bsd logos", "groups": ["bsd"]},
                {"reason": "logo", "name_contains": "logo"},
                {"reason": "named logo", "path_suffixes": ["cc-0/Chemo-_and_Bioinformatics/Galaxy/galaxy.svg"]},
                {"reason": "contains a logo", "element_contains": "logo"},
            ],
            **changes,
        )
        return B.build(r, src, self.tmp / "out")

    def test_bioicons_pack(self):
        rep = self.build()
        pack = P.load_pack(rep["path"])
        by_id = {e["i"]: e for e in pack.index["icons"]}
        lic = {i: e.get("l", pack.index["l"]) for i, e in by_id.items()}
        lic = {i: e.get("l", pack.index["l"]) for i, e in by_id.items()}
        # exclusions, by rule, reported
        self.assertEqual(
            sorted(x["reason"] for x in rep["excluded"]),
            ["bsd logos", "contains a logo", "licence in the file disagrees with its folder", "logo", "named logo", "share-alike"],
        )
        self.assertEqual(rep["licence_disagreements"], [{"path": "cc-0/General_items/OpenClipart/smartphone.svg", "folder": "CC0-1.0", "file": "http://artlibre.org/licence/lal"}])
        self.assertEqual([x["creator"] for x in rep["creator_differences"]], ["flomar"])
        lics = {x["key"]: x for x in pack.meta["licences"]}
        self.assertIn("flomar, in Bioicons under OpenClipart", by_id["camera"]["cr"])
        self.assertNotIn("cr", by_id["document"])
        self.assertEqual(by_id["retina-rod-cell"]["l"], "cc-by-3.0-servier-modified")
        self.assertIn("Servier Medical Art", lics["cc-by-3.0-servier-modified"]["credit"])
        self.assertIn("general-items/scientific-article.svg".replace("general-items", "General_items"), rep["rejected"]["SVG file outside the set's layout"][0])
        fc = rep["file_counts"]
        self.assertEqual(sum(fc.values()), rep["seen_files"])
        self.assertEqual(by_id["basalganglia"]["n"], "basalGanglia")
        # ids do not depend on refusals: the other "sperm" is refused, this one keeps its suffix
        self.assertIn("sperm-dbcls", by_id)
        # refused: an embedded raster and an entity bomb; stripped: Inkscape and Illustrator files
        self.assertEqual(sorted(rep["rejected"]), ["DOCTYPE with an internal subset", "SVG file outside the set's layout", "embedded image (data: URI): not vector"])
        self.assertEqual(rep["n_stripped"], 4)  # Inkscape, Illustrator, and the two RDF files kept
        self.assertIn("removed metadata", rep["stripped"])
        self.assertIn("DTD text entities expanded", rep["stripped"])
        cell = zipfile.ZipFile(rep["path"]).read("svg/cell.svg")
        self.assertTrue(cell.startswith(b"<!-- Modified from the upstream file"))
        for gone in (b"sodipodi", b"inkscape", b"rdf:", b"metadata", b"C:\\"):
            self.assertNotIn(gone, cell.split(b"-->", 1)[1])
        membrane = zipfile.ZipFile(rep["path"]).read("svg/membrane.svg").split(b"-->", 1)[1]
        self.assertNotIn(b"adobe", membrane.lower())
        self.assertNotIn(b"foreignObject", membrane)
        self.assertIn(b"<rect", membrane)
        # colliding names take the author; per-icon licence, author and author URL
        self.assertIn("mouse-dbcls", by_id)
        self.assertIn("mouse-simon-durr", by_id)
        self.assertEqual(by_id["mouse-dbcls"]["n"], "mouse")
        self.assertEqual(lic["mouse-simon-durr"], "cc0")
        self.assertEqual(lic["heart"], "cc-by-3.0-servier")
        self.assertEqual(lic["lung"], "cc-by-3.0")
        self.assertEqual(lic["area"], "mit")
        self.assertEqual(by_id["t-cell"]["a"], "Simon Dürr")
        self.assertEqual(pack.index["au"]["Simon Dürr"], "https://example.org/simon")
        self.assertEqual(by_id["t-cell"]["p"], "cc-0/Cell_types/Simon_Dürr/T_cell.svg")
        self.assertEqual(by_id["t-cell"]["t"], ["Cell types"])
        # credit: CC BY names the author with URL and says modified
        lics = {x["key"]: x for x in pack.meta["licences"]}
        e = dict(by_id["cell"])
        line = B.render_credit(lics[lic["cell"]]["credit"], e, B.load_recipe(SETS / "bioicons.json"), pack.index.get("au"))
        self.assertIn("cell icon by DBCLS, via Bioicons", line)
        self.assertIn("modified", line)
        self.assertTrue(all(lics[k]["state_changes"] for k in ("cc-by-4.0", "cc-by-3.0", "cc-by-3.0-servier")))
        hits = S.search(S.Prepared(pack.index), "t cell")
        self.assertEqual(hits[0]["id"], "t-cell")

    def test_bioicons_size_cap(self):
        rep = self.build(svg_cap=200)
        self.assertIn("cc-by-4.0/Cell_types/DBCLS/cell.svg", rep["rejected"]["larger than 200 bytes"])

    def test_bioicons_rule_that_matches_nothing_stops(self):
        r, src = self.recipe("bioicons", self.files(), layout={"root": self.ROOT}, exclude=[{"reason": "x", "names": ["nothing"]}])
        with self.assertRaisesRegex(P.PackError, "matches no icon"):
            B.build(r, src, self.tmp / "out")


class HealthIcons(Temp):
    ROOT = "healthicons-x/"

    def test_healthicons_pack(self):
        base = self.ROOT + "public/icons/"
        catalog = [
            {"id": "war", "category": "vehicles", "path": "vehicles/war", "tags": ["Tank", "dhis2:war"], "title": "Tank", "formats": ["48px"]},
            {"id": "virus", "category": "conditions", "path": "conditions/virus", "tags": ["Germ"], "title": "Virus", "formats": ["48px"]},
            {"id": "lungs", "category": "body", "path": "body/lungs", "tags": [], "title": "Lungs", "formats": ["48px"]},
            {"id": "!", "category": "typography", "path": "typography/!", "tags": [], "title": "Exclamation", "formats": ["48px"]},
            {"id": "FHIR-logo", "category": "symbols", "path": "symbols/FHIR-logo", "tags": [], "title": "FHIR", "formats": ["48px"]},
            {"id": "icd", "category": "symbols", "path": "symbols/icd", "tags": [], "title": "ICD", "formats": ["48px"]},
        ]
        files = {base + "meta-data.json": json.dumps(catalog).encode()}
        for e in catalog:
            for style in ("filled", "outline"):
                if not (e["id"] == "lungs" and style == "filled"):  # one icon in one style only
                    files[base + f"svg/{style}/{e['path']}.svg"] = svg(48, 48)
        files[base + "svg/filled-24px/body/lungs.svg"] = svg(24, 24)
        r, src = self.recipe(
            "healthicons",
            files,
            layout={"root": self.ROOT},
            exclude=[
                {"reason": "logo", "name_contains": "logo"},
                {"reason": "icd", "names": ["icd"]},
            ],
        )
        rep = B.build(r, src, self.tmp / "out")
        pack = P.load_pack(rep["path"])
        idx = pack.index
        by_id = {e["i"]: e for e in idx["icons"]}
        self.assertEqual(sorted(by_id), ["exclamation", "lungs", "virus", "war"])
        self.assertEqual(idx["st"], ["filled", "outline"])
        self.assertEqual(idx["vd"], 3)
        self.assertEqual(by_id["lungs"]["v"], 2)  # outline only
        self.assertEqual(P.icon_styles(idx, by_id["lungs"]), ["outline"])
        self.assertEqual(by_id["war"]["n"], "Tank")
        self.assertNotIn("t", by_id["war"])  # its only word tag repeats the title
        self.assertNotIn("dhis2:war", json.dumps(by_id["war"]))
        names = zipfile.ZipFile(rep["path"]).namelist()
        self.assertIn("svg/filled/war.svg", names)
        self.assertIn("svg/outline/lungs.svg", names)
        self.assertNotIn("svg/filled/lungs.svg", names)
        self.assertEqual(len(rep["excluded"]), 2)
        prepared = S.Prepared(idx)
        self.assertEqual(S.search(prepared, "tank")[0]["id"], "war")
        self.assertEqual(S.search(prepared, "war")[0]["id"], "war")  # the id still finds it
        self.assertEqual(S.search(prepared, "lungs")[0]["styles"], ["outline"])
        self.assertEqual(S.search(prepared, "virus")[0]["styles"], ["filled", "outline"])


class Tabler(Temp):
    def test_tabler_pack(self):
        catalog = {
            "heart": {"name": "heart", "category": "Health", "tags": ["love", "like"], "styles": {"outline": {}, "filled": {}}},
            "dna": {"name": "dna", "category": "Health", "tags": ["genetics"], "styles": {"outline": {}}},
            "brand-github": {"name": "brand-github", "category": "Brand", "tags": [], "styles": {"outline": {}}},
            "pacman": {"name": "pacman", "category": "Games", "tags": [], "styles": {"outline": {}}},
        }
        files = {"package/icons.json": json.dumps(catalog).encode(), "package/LICENSE": b"MIT"}
        for name, e in catalog.items():
            for style in e["styles"]:
                files[f"package/icons/{style}/{name}.svg"] = svg(24, 24)
        r, src = self.recipe(
            "tabler",
            files,
            name="icons.tgz",
            exclude=[{"reason": "brand", "name_prefix": "brand-"}, {"reason": "mark", "names": ["pacman"]}],
        )
        tgz = self.tmp / "icons.tgz"
        import io
        import tarfile

        with tarfile.open(tgz, "w:gz") as tf:
            for name in sorted(files):
                ti = tarfile.TarInfo(name)
                ti.size = len(files[name])
                ti.mtime = 0
                tf.addfile(ti, io.BytesIO(files[name]))
        r["upstream"].update(sha256=hashlib.sha256(tgz.read_bytes()).hexdigest(), size=tgz.stat().st_size, format="tar.gz")
        rep = B.build(r, tgz, self.tmp / "out")
        pack = P.load_pack(rep["path"])
        by_id = {e["i"]: e for e in pack.index["icons"]}
        self.assertEqual(sorted(by_id), ["dna", "heart"])
        self.assertEqual(pack.index["st"], ["outline", "filled"])
        self.assertEqual(P.icon_styles(pack.index, by_id["heart"]), ["outline", "filled"])
        self.assertEqual(P.icon_styles(pack.index, by_id["dna"]), ["outline"])
        self.assertEqual(sorted(x["reason"] for x in rep["excluded"]), ["brand", "mark"])
        self.assertEqual(S.search(S.Prepared(pack.index), "genetics")[0]["id"], "dna")


class Phosphor(Temp):
    ICONS_TS = """import { IconEntry, IconCategory, FigmaCategory } from "./types";

export const icons = (<const>[
  {
    name: "asclepius",
    pascal_name: "Asclepius",
    alias: { name: "caduceus", pascal_name: "Caduceus" },
    categories: [IconCategory.HEALTH],
    figma_category: FigmaCategory.HEALTH,
    tags: [
      "*new*",
      "staff",
      "medicine",
    ],
    codepoint: 1,
  },
  {
    name: "dna",
    pascal_name: "Dna",
    categories: [IconCategory.HEALTH, IconCategory.SCIENCE],
    figma_category: FigmaCategory.HEALTH,
    tags: ["genetics", "helix"],
    codepoint: 2,
  },
  {
    name: "google-logo",
    pascal_name: "GoogleLogo",
    categories: [IconCategory.BRAND],
    figma_category: FigmaCategory.BRAND,
    tags: ["logos"],
    codepoint: 3,
  },
]) satisfies readonly IconEntry[];
"""

    def test_phosphor_pack(self):
        root = "core-x/"
        files = {root + "src/icons.ts": self.ICONS_TS.encode()}
        weights = {"regular": "", "thin": "-thin", "light": "-light", "bold": "-bold", "fill": "-fill", "duotone": "-duotone"}
        for name in ("asclepius", "dna", "google-logo"):
            for w, sfx in weights.items():
                if not (name == "dna" and w == "duotone"):
                    files[root + f"assets/{w}/{name}{sfx}.svg"] = svg(256, 256)
        lay = {"root": root}
        r, src = self.recipe("phosphor", files, layout=lay, exclude=[{"reason": "logo", "name_contains": "-logo"}])
        rep = B.build(r, src, self.tmp / "out")
        pack = P.load_pack(rep["path"])
        by_id = {e["i"]: e for e in pack.index["icons"]}
        self.assertEqual(sorted(by_id), ["asclepius", "dna"])
        self.assertEqual(by_id["asclepius"]["s"], ["caduceus"])
        self.assertEqual(by_id["asclepius"]["t"], ["staff", "medicine"])  # "*new*" dropped
        self.assertEqual(by_id["dna"]["c"], ["health", "science"])
        self.assertEqual(len(P.icon_styles(pack.index, by_id["asclepius"])), 6)
        self.assertEqual(P.icon_styles(pack.index, by_id["dna"]), ["regular", "thin", "light", "bold", "fill"])
        self.assertIn("svg/duotone/asclepius.svg", zipfile.ZipFile(rep["path"]).namelist())
        self.assertEqual(S.search(S.Prepared(pack.index), "caduceus")[0]["id"], "asclepius")


class MaterialSymbols(Temp):
    def checkout(self, names=("add_circle", "biotech")) -> Path:
        folder = self.tmp / "checkout"
        for name in names:
            for style in ("outlined", "rounded", "sharp"):
                for fill in ("", "_fill1"):
                    p = folder / f"symbols/web/{name}/materialsymbols{style}/{name}{fill}_24px.svg"
                    p.parent.mkdir(parents=True, exist_ok=True)
                    p.write_bytes(svg(960, 960))
        (folder / "LICENSE").write_bytes(b"Apache")
        return folder

    def recipe_for(self, folder: Path, tags: dict | None) -> dict:
        """The committed recipe, re-pinned to the folder, with a made-up tags file (or none)."""
        r = copy.deepcopy(B.load_recipe(SETS / "material-symbols.json"))
        digest, size = P.dir_manifest(folder)
        r["upstream"].update(sha256=digest, size=size)
        r["exclude"] = []
        r["layout"].pop("tags", None)
        if tags is not None:
            data = json.dumps({"source": {"url": "https://example.org/meta"}, "icons": tags}).encode()
            (self.tmp / "tags.json").write_bytes(data)
            # an absolute path, so the recipe's own folder still serves its licence files
            r["layout"]["tags"] = {"file": str(self.tmp / "tags.json"), "sha256": hashlib.sha256(data).hexdigest()}
        return r

    def test_tag_words_keep_only_what_search_can_use(self):
        tags = ["add", "Circles", "plus", "items", "new item", "the", "symbol", "item", "test tube", "tube"]
        # name words (add, circle), stopwords and repeated folded words go; phrases become their words
        self.assertEqual(R.tag_words("add_circle", tags), ["item", "new", "plus", "test", "tube"])
        self.assertEqual(R.tag_words("x", []), [])

    def test_tags_file_gives_tags_and_categories(self):
        folder = self.checkout()
        tags = {
            "biotech": {"t": ["microscope", "Science lab", "biotech", "sciences"], "c": ["Activities"]},
            "add_circle": {"c": ["UI actions"]},
        }
        rep = B.build(self.recipe_for(folder, tags), folder, self.tmp / "out")
        self.assertEqual(rep["tags_file"], {"file": str(self.tmp / "tags.json"), "tagged": 1, "categorised": 2, "untagged": 1})
        pack = P.load_pack(rep["path"])
        by_id = {e["i"]: e for e in pack.index["icons"]}
        self.assertEqual(by_id["biotech"]["t"], ["lab", "microscope", "science"])
        self.assertEqual(by_id["biotech"]["c"], ["Activities"])
        self.assertNotIn("t", by_id["add-circle"])
        self.assertEqual(by_id["add-circle"]["c"], ["UI actions"])
        prepared = S.Prepared(pack.index)
        self.assertEqual(S.search(prepared, "microscope")[0]["id"], "biotech")
        self.assertEqual(S.search(prepared, "lab")[0]["tier"], S.TAG)

    def test_tags_file_is_pinned_and_must_name_icons_in_the_source(self):
        folder = self.checkout()
        r = self.recipe_for(folder, {"biotech": {"t": ["microscope"]}, "gone_icon": {"t": ["x"]}})
        with self.assertRaisesRegex(P.PackError, "not icons in the source"):
            B.build(r, folder, self.tmp / "out")
        r = self.recipe_for(folder, {"biotech": {"t": ["microscope"]}})
        r["layout"]["tags"]["sha256"] = "0" * 64
        with self.assertRaisesRegex(P.PackError, "the recipe pins"):
            B.build(r, folder, self.tmp / "out")
        for bad in ({"biotech": {"t": ["x"] * 65}}, {"biotech": {"t": ["x" * 201]}}, {"biotech": {"z": []}}):
            r = self.recipe_for(folder, bad)
            with self.assertRaisesRegex(P.PackError, "tags file"):
                B.build(r, folder, self.tmp / "out")

    def test_make_material_tags(self):
        from icons.sets import make_material_tags as M

        folder = self.checkout(("biotech", "add_circle", "old_name", "untagged", "google_home"))
        sym = ["Material Icons", "Material Icons Outlined"]
        icons_only = ["Material Symbols Outlined", "Material Symbols Rounded", "Material Symbols Sharp"]
        meta = {
            "host": "example.org",
            "icons": [
                {"name": "biotech", "unsupported_families": sym, "tags": ["Microscope", "biotech", "lab", "labs"], "categories": ["Activities"]},
                {"name": "biotech", "unsupported_families": icons_only, "tags": ["older"], "categories": ["content"]},
                {"name": "add_circle", "unsupported_families": sym, "tags": ["add", "circle"], "categories": ["UI actions"]},
                {"name": "old_name", "unsupported_families": icons_only, "tags": ["classic word"], "categories": ["action"]},
                {"name": "google_home", "unsupported_families": sym, "tags": ["speaker"], "categories": ["Home"]},
                {"name": "not_in_source", "unsupported_families": sym, "tags": ["x"], "categories": ["Text"]},
            ],
        }
        raw = self.tmp / "meta.txt"
        raw.write_bytes(b")]}'\n" + json.dumps(meta).encode())
        recipe = json.loads((SETS / "material-symbols.json").read_text())
        recipe["exclude"] = [{"reason": "mark", "name_prefix": "google_"}]
        (self.tmp / "recipe.json").write_text(json.dumps(recipe))
        out = self.tmp / "tags.json"
        args = [str(raw), "--source", str(folder), "--url", "https://example.org/meta", "--fetched", "2026-01-01T00:00:00Z"]
        args += ["--recipe", str(self.tmp / "recipe.json"), "--out", str(out)]
        import contextlib
        import io

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(M.main(args), 0)
        first = out.read_bytes()
        doc = json.loads(first)
        self.assertEqual(doc["source"]["sha256"], hashlib.sha256(raw.read_bytes()).hexdigest())
        self.assertEqual(doc["source"]["bytes"], raw.stat().st_size)
        self.assertEqual(doc["source"]["licence"], "Apache-2.0")
        self.assertEqual(
            doc["icons"],
            {
                "add_circle": {"c": ["UI actions"]},  # its only tags repeat its name
                "biotech": {"c": ["Activities"], "t": ["lab", "microscope"]},  # the Symbols entry, not the classic one
                "old_name": {"t": ["classic", "word"]},  # classic entry: tags only
            },
        )
        self.assertEqual(doc["counts"], {"icons": 4, "symbols_entry": 2, "material_icons_entry": 1, "no_entry": 1, "tagged": 2})
        with contextlib.redirect_stdout(io.StringIO()):
            M.main(args)
        self.assertEqual(out.read_bytes(), first)  # deterministic
        raw.write_bytes(json.dumps(meta).encode())  # no ")]}'" line
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(M.main(args), 1)

    def test_material_symbols_pack_from_a_folder(self):
        folder = self.tmp / "checkout"
        files = {}
        for name in ("add_circle", "biotech"):
            for style in ("outlined", "rounded", "sharp"):
                for fill in ("", "_fill1"):
                    if name == "biotech" and style == "sharp":
                        continue
                    files[f"symbols/web/{name}/materialsymbols{style}/{name}{fill}_24px.svg"] = svg(960, 960)
                files[f"symbols/web/{name}/materialsymbols{style}/{name}_wght700_24px.svg"] = svg(960, 960)  # not wanted
        files["LICENSE"] = b"Apache"
        for rel, data in files.items():
            (folder / rel).parent.mkdir(parents=True, exist_ok=True)
            (folder / rel).write_bytes(data)
        (folder / ".git").mkdir()
        (folder / ".git" / "HEAD").write_bytes(b"ignored")
        r = copy.deepcopy(B.load_recipe(SETS / "material-symbols.json"))
        digest, size = P.dir_manifest(folder)
        r["upstream"].update(sha256=digest, size=size)
        r["max_rejected"] = 6
        r["exclude"] = []
        r["layout"].pop("tags", None)  # names only, as without a tags file
        rep = B.build(r, folder, self.tmp / "out")
        # weights the recipe does not take are in scope, so they are accounted for as refused
        self.assertEqual(len(rep["rejected"]["SVG file outside the set's layout"]), 6)
        self.assertEqual(rep["file_counts"], {"included": 10, "excluded": 0, "refused": 6, "skipped": 0})
        pack = P.load_pack(rep["path"])
        by_id = {e["i"]: e for e in pack.index["icons"]}
        self.assertEqual(sorted(by_id), ["add-circle", "biotech"])
        self.assertEqual(by_id["add-circle"]["p"], "add_circle")
        self.assertEqual(P.icon_styles(pack.index, by_id["biotech"]), ["outlined", "rounded", "outlined-fill", "rounded-fill"])
        self.assertEqual(rep["files"], 10)
        # a changed file changes the pin and stops the build
        (folder / "LICENSE").write_bytes(b"Apache!")
        with self.assertRaisesRegex(P.PackError, "manifest sha256"):
            B.build(r, folder, self.tmp / "out2")


class Reactome(Temp):
    ROOT = "reactome_illustrations-x/"

    @staticmethod
    def xml(name, designer="Ada Designer", url="https://example.org/ada", synonyms=(), desc="", cats=("protein",)):
        syn = "".join(f"<synonym>{s}</synonym>" for s in synonyms)
        cat = "".join(f"<category>{c}</category>" for c in cats)
        return (
            f'<metadata><categories>{cat}</categories><person role="curator">Cora Curator</person>'
            f'<person role="designer" url="{url}">{designer}</person><name>{name}</name>'
            f"<description>{desc}</description><synonyms>{syn}</synonyms></metadata>"
        ).encode()

    def test_reactome_pack(self):
        base = self.ROOT + "icons/"
        files = {
            base + "R-ICO-000001.svg": svg(),
            base + "R-ICO-000001.xml": self.xml("ACE2", synonyms=["ACEH"], desc="Angiotensin-converting enzyme 2", cats=("receptor", "protein")),
            base + "R-ICO-000002.svg": svg(),
            base + "R-ICO-000002.xml": self.xml("BDNF"),
            base + "R-ICO-000003.svg": svg(),
            base + "R-ICO-000003.xml": self.xml("BDNF", designer="Sam Second", url=""),
            base + "R-ICO-000004.svg": svg(),
            base + "R-ICO-000004.xml": b'<!DOCTYPE m [<!ENTITY e "x">]><metadata><name>&e;</name></metadata>',
            base + "R-ICO-000005.svg": RASTER,
            base + "R-ICO-000005.xml": self.xml("Photo"),
            self.ROOT + "ehld/R-HSA-1.svg": svg(),
        }
        r, src = self.recipe("reactome", files, layout={"root": self.ROOT})
        rep = B.build(r, src, self.tmp / "out")
        pack = P.load_pack(rep["path"])
        by_id = {e["i"]: e for e in pack.index["icons"]}
        self.assertEqual(sorted(by_id), ["ace2", "bdnf-000002", "bdnf-000003"])
        self.assertEqual(by_id["ace2"]["a"], "Ada Designer")  # the designer, not the curator
        self.assertEqual(by_id["ace2"]["p"], "R-ICO-000001")
        self.assertEqual(by_id["ace2"]["s"], ["ACEH"])
        self.assertIn("Angiotensin-converting enzyme 2", by_id["ace2"]["t"])
        self.assertEqual(pack.index["au"], {"Ada Designer": "https://example.org/ada"})
        self.assertEqual(sorted(rep["rejected"]), ["embedded image (data: URI): not vector", "metadata: entity declaration"])
        lic = pack.meta["licences"][0]
        line = B.render_credit(lic["credit"], by_id["bdnf-000003"], r, pack.index["au"])
        self.assertTrue(line.startswith("BDNF icon by Sam Second, Reactome icon library"))
        self.assertIn("modified", line)
        self.assertTrue(lic["state_changes"])
        prepared = S.Prepared(pack.index)
        self.assertEqual(S.search(prepared, "angiotensin")[0]["id"], "ace2")
        self.assertEqual(S.search(prepared, "aceh")[0]["id"], "ace2")


if __name__ == "__main__":
    unittest.main()
