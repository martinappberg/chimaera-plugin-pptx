"""The search: words, plurals, edit distance, tiers, tie-breaks, and the shared vectors."""

from __future__ import annotations

import json
import unittest
from pathlib import Path

from icons import search as s

HERE = Path(__file__).resolve().parent


def entry(i, **kw):
    e = {"i": i, "b": [24, 24]}
    e.update(kw)
    return e


def index(*icons, lic=None):
    return {"v": 1, "set": "t", "ver": "1", "l": "a", "lic": lic or {"a": "CC0-1.0", "b": "MIT"}, "svg": "svg/{id}.svg", "icons": list(icons)}


def ids(hits):
    return [h["id"] for h in hits]


class Words(unittest.TestCase):
    def test_tokens(self):
        self.assertEqual(s.tokens("Arrow_Right-circle 2x"), ["arrow", "right", "circle", "2x"])
        self.assertEqual(s.tokens("  --  "), [])
        self.assertEqual(s.tokens("café"), ["caf"])  # non-ASCII separates: the port folds ASCII only

    def test_singular(self):
        for plural, one in [
            ("cells", "cell"), ("mice", "mouse"), ("batteries", "battery"), ("boxes", "box"),
            ("glasses", "glass"), ("virus", "virus"), ("axis", "axis"), ("axes", "axis"),
            ("bus", "bus"), ("keys", "key"), ("watches", "watch"), ("people", "person"),
        ]:
            self.assertEqual(s.singular(plural), one, plural)

    def test_biology_plurals_and_spelling(self):
        for word, folded in [
            ("viruses", "virus"), ("species", "species"), ("series", "series"), ("bacterium", "bacteria"),
            ("mitochondrion", "mitochondria"), ("nuclei", "nucleus"), ("fungi", "fungus"), ("larvae", "larva"),
            ("vertebrae", "vertebra"), ("data", "data"), ("oedema", "edema"), ("haemoglobin", "hemoglobin"),
            ("foetuses", "fetus"), ("anaemia", "anemia"), ("tumours", "tumor"), ("colour", "color"),
            ("organisation", "organization"), ("analyse", "analyze"), ("centres", "center"), ("fibre", "fiber"),
            ("canoe", "canoe"), ("four", "four"), ("noise", "noise"), ("houses", "house"),
        ]:
            self.assertEqual(s.words(word), [folded], word)

    def test_distance(self):
        self.assertEqual(s.distance("microscpe", "microscope", 2), 1)
        self.assertEqual(s.distance("chemestry", "chemistry", 2), 1)
        self.assertEqual(s.distance("ab", "ba", 2), 1)  # a transposition is one edit
        self.assertEqual(s.distance("kitten", "sitting", 2), 3)  # 3 edits: over the cap of 2
        self.assertEqual(s.distance("abc", "abcdef", 2), 3)  # length gap alone exceeds the cap

    def test_fuzzy_budget(self):
        self.assertEqual([s.fuzzy_budget(w) for w in ("hart", "mouse", "microscop", "microscope")], [0, 1, 2, 2])


class Ranking(unittest.TestCase):
    def test_tier_order(self):
        idx = index(
            entry("target"),
            entry("target-arrow"),
            entry("bullseye", t=["target"]),
            entry("aim", s=["target-old"]),
            entry("goal"),
        )
        hits = s.search(s.Prepared(idx, {"target": ["goal"]}), "target")
        # within the synonym tier, goal (a synonym that is its whole name) covers more than aim's alias
        self.assertEqual(ids(hits), ["target", "target-arrow", "bullseye", "goal", "aim"])
        self.assertEqual([h["tier"] for h in hits], [0, 1, 2, 3, 3])

    def test_fuzzy_only_fills(self):
        idx = s.Prepared(index(entry("microscope"), entry("micro-chip")), {})
        self.assertEqual(ids(s.search(idx, "microscpe")), ["microscope"])
        # a full non-fuzzy match that fills the list keeps fuzzy out
        self.assertEqual(ids(s.search(idx, "micro", limit=1)), ["micro-chip"])

    def test_whole_word_before_prefix(self):
        idx = s.Prepared(index(entry("tag", t=["label"]), entry("beaker", t=["lab"])), {})
        self.assertEqual(ids(s.search(idx, "lab")), ["beaker", "tag"])

    def test_coverage_then_length_then_id(self):
        idx = s.Prepared(index(entry("arrow-up-right"), entry("arrow-big"), entry("arrow-up"), entry("arrow-on")), {})
        # coverage: arrow-up and arrow-on 5/7, arrow-big 5/8, arrow-up-right 5/12; then id
        self.assertEqual(ids(s.search(idx, "arrow")), ["arrow-on", "arrow-up", "arrow-big", "arrow-up-right"])

    def test_full_match_before_partial(self):
        idx = s.Prepared(index(entry("heart"), entry("activity", t=["heart rate", "pulse"])), {})
        hits = s.search(idx, "heart pulse")
        self.assertEqual(ids(hits), ["activity", "heart"])
        self.assertEqual([h["missed"] for h in hits], [[], ["pulse"]])

    def test_default_style_first(self):
        idx = index(entry("cat-a", v=2), entry("cat-b"))
        idx.update(svg="svg/{style}/{id}.svg", st=["regular", "bold"], vd=3)
        hits = s.search(s.Prepared(idx, {}), "cat")
        self.assertEqual(ids(hits), ["cat-b", "cat-a"])
        self.assertEqual(hits[1]["styles"], ["bold"])

    def test_licence_filter(self):
        idx = s.Prepared(index(entry("one"), entry("one-more", l="b")), {})
        self.assertEqual(ids(s.search(idx, "one", licences=["MIT"])), ["one-more"])
        self.assertEqual(ids(s.search(idx, "one", licences=["a"])), ["one"])
        self.assertEqual(ids(s.search(idx, "one", licences=[])), [])

    def test_reason_names_the_match(self):
        idx = s.Prepared(index(entry("dna", t=["helix"])), {"gene": ["dna"]})
        self.assertIn("synonym 'dna' for 'gene'", s.search(idx, "gene")[0]["reason"])

    def test_shared_table_is_well_formed(self):
        table = s.load_synonyms()
        self.assertTrue(40 <= len(table) <= 80, len(table))
        for k, targets in table.items():
            self.assertEqual(s.tokens(k), [k], k)
            self.assertTrue(targets, k)
            for t in targets:
                self.assertEqual(s.tokens(t), [t], (k, t))
                self.assertNotEqual(s.singular(t), s.singular(k), k)


class Vectors(unittest.TestCase):
    def test_vectors(self):
        from icons.tests import helpers

        doc = json.loads((HERE / "search_vectors.json").read_text())
        idx = s.Prepared(helpers.fixture_index())
        self.assertGreaterEqual(len(doc["cases"]), 50)
        for case in doc["cases"]:
            hits = s.search(idx, case["query"], case.get("limit", 20), case.get("licences"))
            got = [{"id": h["id"], "tier": h["tier"], "missed": h["missed"]} for h in hits]
            with self.subTest(query=case["query"], why=case["why"]):
                self.assertEqual(got, case["expect"])

    def test_vectors_cover_the_edges(self):
        doc = json.loads((HERE / "search_vectors.json").read_text())
        by_query = {c["query"]: c["expect"] for c in doc["cases"]}
        self.assertEqual(s.distance("muose", "mouse", 1), 1)  # only as a transposition
        self.assertEqual(by_query["muose"][0], {"id": "mouse", "tier": 4, "missed": []})
        self.assertEqual(by_query["mikroskope"][0]["tier"], 4)
        self.assertEqual(s.distance("mikroskope", "microscope", 2), 2)
        self.assertEqual(by_query["mikroskoppe"], [])
        self.assertEqual(by_query["dna microscope"][0]["missed"], ["microscope"])
        # each rule a port could skip is pinned by a case that fails without it
        self.assertEqual([h["id"] for h in by_query["petri"]], ["petri-dish", "petri-cap"])  # default style first
        self.assertEqual(by_query["rx"], [{"id": "rx", "tier": 3, "missed": []}])  # id words as aliases
        for q in ("house", "nouse", "kicroscope"):  # same first letter for fuzzy
            self.assertEqual(by_query[q], [])
        self.assertEqual(by_query["edema"][0]["id"], "oedema")  # spelling folding
        self.assertEqual(by_query["viruses"][0], {"id": "virus", "tier": 0, "missed": []})  # -uses plurals


if __name__ == "__main__":
    unittest.main()
