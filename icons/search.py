"""Offline search over an icon pack's index (docs/icon-packs.md).

    search(index, "heart pulse")                 # ranked hits, each with why it matched
    search(index, "arrow", licences=["ISC"])     # only icons under these licences

    python icons/search.py PACK "query" [--limit N]   # PACK: a pack zip or folder
    python icons/search.py PACK --bench               # load time and latency of 100 queries

The algorithm is written to be ported to Rust line by line and held to
icons/tests/search_vectors.json: ASCII tokenising by hand, integer ranking
(coverage compared by cross-multiplication), one explicit comparator.

Ranking, best first:
  missed   how many query words this icon does not match (0 for a full match; partial
           matches only fill the list after every full match)
  tier     the worst tier among the icon's matched words:
           0 exact name, 1 name word or prefix, 2 tag, 3 synonym (the set's
           aliases, or the shared table icons/synonyms.json), 4 fuzzy
  partial  words matched only by a prefix (or fuzzily): whole words first
  style    an icon in the set's default style before one without it (sets with styles)
  coverage how much of the name the query covers (larger first)
  length   shorter id first
  id       byte order
Fuzzy (edit distance, same first letter) runs only when the full matches do not fill the list.
"""

from __future__ import annotations

import json
import sys
from functools import cmp_to_key
from pathlib import Path

HERE = Path(__file__).resolve().parent

TIER_NAMES = ("exact name", "name", "tag", "synonym", "fuzzy")
EXACT, NAME, TAG, SYNONYM, FUZZY = 0, 1, 2, 3, 4

# Words that carry nothing when other words are present ("mouse icon").
STOP = frozenset({"a", "an", "the", "of", "for", "and", "with", "icon", "icons", "symbol"})

# Plurals the suffix rules below get wrong; both sides of a match go through
# singular(), so a pair only has to agree with itself.
IRREGULAR = {
    "mice": "mouse",
    "people": "person",
    "children": "child",
    "teeth": "tooth",
    "feet": "foot",
    "geese": "goose",
    "men": "man",
    "women": "woman",
    "leaves": "leaf",
    "knives": "knife",
    "axes": "axis",
    "analyses": "analysis",
    "indices": "index",
    "matrices": "matrix",
    "vertices": "vertex",
    # Latin and Greek plurals a biologist types. Each pair folds to the form
    # whose prefix the adjective shares (bacteria/bacterial, mitochondria/mitochondrial).
    "bacterium": "bacteria",
    "mitochondrion": "mitochondria",
    "nuclei": "nucleus",
    "fungi": "fungus",
    "larvae": "larva",
    "vertebrae": "vertebra",
    "algae": "alga",
    "antennae": "antenna",
    "formulae": "formula",
    "criteria": "criterion",
    "phenomena": "phenomenon",
    "stimuli": "stimulus",
    "loci": "locus",
    "foci": "focus",
    "genera": "genus",
    "cacti": "cactus",
    # -uses plurals of -us words; the general rule would leave "viruse".
    "viruses": "virus",
    "sinuses": "sinus",
    "fetuses": "fetus",
    "foetuses": "fetus",
    "bonuses": "bonus",
    "campuses": "campus",
    "censuses": "census",
    "statuses": "status",
    "octopuses": "octopus",
    "buses": "bus",
    # Already singular though they end like plurals.
    "species": "species",
    "series": "series",
}

# A name prefix needs 2 letters, a tag or alias prefix 3: "ar" may mean
# arrow, but a 2-letter tag prefix matches half the set.
NAME_PREFIX_MIN = 2
OTHER_PREFIX_MIN = 3


def tokens(text: str) -> list[str]:
    """Lowercase ASCII words; every other character separates."""
    out: list[str] = []
    word: list[str] = []
    for ch in text:
        if "A" <= ch <= "Z":
            word.append(chr(ord(ch) + 32))
        elif "a" <= ch <= "z" or "0" <= ch <= "9":
            word.append(ch)
        elif word:
            out.append("".join(word))
            word = []
    if word:
        out.append("".join(word))
    return out


def singular(word: str) -> str:
    if word in IRREGULAR:
        return IRREGULAR[word]
    n = len(word)
    if n <= 3:
        return word
    if word.endswith("ies") and n > 4:
        return word[:-3] + "y"
    for end in ("sses", "shes", "ches", "xes", "zes"):
        if word.endswith(end):
            return word[:-2]
    if word.endswith("s") and not word.endswith(("ss", "us", "is")):
        return word[:-1]
    return word


def spelling(word: str) -> str:
    """British and American spellings folded to one form (both sides go through it).

    oe/ae inside a word to e (oedema, haemoglobin, foetus, anaemia; not at the
    end: canoe); a final -our to -or (tumour, colour); -ise, -ised, -ising,
    -isation and -yse to their -z- forms; a final -tre or -bre to -ter or -ber
    (centre, fibre). Short words stay (four, hour, noise, raise).
    """
    w = word
    if len(w) >= 5:
        w = w[:-2].replace("ae", "e").replace("oe", "e") + w[-2:]
    if len(w) >= 5 and w.endswith("our"):
        w = w[:-3] + "or"
    if len(w) >= 6:
        for a, b in (("isation", "ization"), ("ising", "izing"), ("ised", "ized"), ("ise", "ize"), ("yse", "yze")):
            if w.endswith(a):
                w = w[: -len(a)] + b
                break
    if len(w) >= 5 and w.endswith(("tre", "bre")):
        w = w[:-2] + "er"
    return w


def words(text: str) -> list[str]:
    return [spelling(singular(t)) for t in tokens(text)]


def fuzzy_budget(word: str) -> int:
    """Edits allowed for a query word: none for short words (too many neighbours)."""
    n = len(word)
    if n <= 4:
        return 0
    if n <= 8:
        return 1
    return 2


def distance(a: str, b: str, cap: int) -> int:
    """Optimal string alignment distance (a transposition counts 1); cap+1 when over cap."""
    if abs(len(a) - len(b)) > cap:
        return cap + 1
    prev2: list[int] = []
    prev = list(range(len(b) + 1))
    for i in range(1, len(a) + 1):
        cur = [i] + [0] * len(b)
        row_min = i
        for j in range(1, len(b) + 1):
            cost = 0 if a[i - 1] == b[j - 1] else 1
            v = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + cost)
            if i > 1 and j > 1 and a[i - 1] == b[j - 2] and a[i - 2] == b[j - 1]:
                v = min(v, prev2[j - 2] + 1)
            cur[j] = v
            if v < row_min:
                row_min = v
        if row_min > cap:
            return cap + 1
        prev2, prev = prev, cur
    return prev[len(b)]


class Icon:
    __slots__ = ("id", "name", "licence", "spdx", "name_words", "name_chars", "tags", "aliases", "styles", "default_style")

    def __init__(self, entry: dict, default_licence: str, spdx: dict[str, str], st=None, vd=0):
        self.id: str = entry["i"]
        self.name: str = entry.get("n") or self.id.replace("-", " ")
        self.licence: str = entry.get("l", default_licence)
        self.spdx: str = spdx.get(self.licence, "")
        # Styles (index "st", mask "v" or the index's "vd"): listed default first,
        # and an icon that has the set's default style ranks before one that lacks it.
        mask = entry.get("v", vd)
        self.styles: list[str] = [s for k, s in enumerate(st) if mask >> k & 1] if st else []
        self.default_style: int = 0 if not st or mask & 1 else 1
        self.name_words: list[str] = words(self.name)
        self.name_chars: int = sum(len(w) for w in self.name_words) or 1
        self.tags: list[str] = sorted({w for t in entry.get("t", ()) for w in words(t)})
        # With a display name ("n"), the id's words still find the icon, as aliases:
        # Health Icons' "war" is titled "Tank".
        alias_text = list(entry.get("s", ())) + ([self.id] if "n" in entry else [])
        self.aliases: list[str] = sorted({w for s in alias_text for w in words(s)})


class Prepared:
    """An index ready for queries: words split once, and the vocabulary fuzzy searches."""

    def __init__(self, index: dict, synonyms: dict[str, list[str]] | None = None):
        spdx = index.get("lic", {})
        default = index.get("l", "")
        self.icons = [Icon(e, default, spdx, index.get("st"), index.get("vd", 0)) for e in index["icons"]]
        vocab: set[str] = set()
        for icon in self.icons:
            vocab.update(icon.name_words, icon.tags, icon.aliases)
        self.vocab = sorted(vocab)
        table = load_synonyms() if synonyms is None else synonyms
        self.synonyms: dict[str, list[str]] = {}
        for key, targets in table.items():
            k = singular(key)
            alts = self.synonyms.setdefault(k, [])
            for t in targets:
                for w in words(t):
                    if w != k and w not in alts:
                        alts.append(w)


def load_synonyms(path: Path = HERE / "synonyms.json") -> dict[str, list[str]]:
    return json.loads(path.read_text(encoding="utf-8"))["words"]


def prefix_hit(word: str, candidates: list[str], minimum: int) -> str | None:
    if len(word) < minimum:
        return None
    for c in candidates:
        if c.startswith(word):
            return c
    return None


def match_word(icon: Icon, q: str, alts: list[str], fuzzy: set[str] | None):
    """Best (tier, partial, reason, name letters covered) for one query word, or None.

    partial is 1 when the word matched only as a prefix or by edit distance:
    within a tier a whole word ranks first ("lab" the tag before "label").
    """
    if q in icon.name_words:
        return NAME, 0, f"name word '{q}'", len(q)
    hit = prefix_hit(q, icon.name_words, NAME_PREFIX_MIN)
    if hit is not None:
        return NAME, 1, f"name prefix '{hit}'", len(q)
    if q in icon.tags:
        return TAG, 0, f"tag '{q}'", 0
    hit = prefix_hit(q, icon.tags, OTHER_PREFIX_MIN)
    if hit is not None:
        return TAG, 1, f"tag prefix '{hit}'", 0
    if q in icon.aliases:
        return SYNONYM, 0, f"alias '{q}'", 0
    for alt in alts:
        if alt in icon.name_words:
            return SYNONYM, 0, f"synonym '{alt}' for '{q}' (name)", len(alt)
    for alt in alts:
        if alt in icon.tags or alt in icon.aliases:
            return SYNONYM, 0, f"synonym '{alt}' for '{q}' (tag)", 0
    hit = prefix_hit(q, icon.aliases, OTHER_PREFIX_MIN)
    if hit is not None:
        return SYNONYM, 1, f"alias prefix '{hit}'", 0
    if fuzzy:
        for w in icon.name_words:
            if w in fuzzy:
                return FUZZY, 1, f"fuzzy '{q}' ~ name word '{w}'", len(w)
        for w in icon.tags:
            if w in fuzzy:
                return FUZZY, 1, f"fuzzy '{q}' ~ tag '{w}'", 0
        for w in icon.aliases:
            if w in fuzzy:
                return FUZZY, 1, f"fuzzy '{q}' ~ alias '{w}'", 0
    return None


def score(icon: Icon, query: list[str], alts: list[list[str]], fuzzy: list[set[str]] | None):
    if icon.name_words == query:
        return {"missed": [], "tier": EXACT, "partial": 0, "cover": icon.name_chars, "reasons": ["exact name"]}
    tier = EXACT
    partial = 0
    cover = 0
    missed: list[str] = []
    reasons: list[str] = []
    for k, q in enumerate(query):
        m = match_word(icon, q, alts[k], fuzzy[k] if fuzzy else None)
        if m is None:
            missed.append(q)
            reasons.append(f"no match for '{q}'")
            continue
        t, p, why, c = m
        tier = max(tier, t)
        partial += p
        cover += c
        reasons.append(why)
    if len(missed) == len(query):
        return None
    return {"missed": missed, "tier": tier, "partial": partial, "cover": min(cover, icon.name_chars), "reasons": reasons}


def compare(a: tuple, b: tuple) -> int:
    """Order two (icon, score) pairs; integer only, so the Rust port orders the same."""
    ia, sa = a
    ib, sb = b
    if len(sa["missed"]) != len(sb["missed"]):
        return -1 if len(sa["missed"]) < len(sb["missed"]) else 1
    if sa["tier"] != sb["tier"]:
        return -1 if sa["tier"] < sb["tier"] else 1
    if sa["partial"] != sb["partial"]:
        return -1 if sa["partial"] < sb["partial"] else 1
    if ia.default_style != ib.default_style:
        return -1 if ia.default_style < ib.default_style else 1
    left = sa["cover"] * ib.name_chars
    right = sb["cover"] * ia.name_chars
    if left != right:
        return -1 if left > right else 1
    if len(ia.id) != len(ib.id):
        return -1 if len(ia.id) < len(ib.id) else 1
    if ia.id != ib.id:
        return -1 if ia.id < ib.id else 1
    return 0


def query_words(query: str) -> list[str]:
    raw = words(query)
    kept = [w for w in raw if w not in STOP] or raw
    out: list[str] = []
    for w in kept:
        if w not in out:
            out.append(w)
    return out


def search(index, query: str, limit: int = 20, licences=None) -> list[dict]:
    """Ranked hits for `query` in `index` (a loaded index.json, or a Prepared one).

    licences: None for all, else licence keys or SPDX ids (case-insensitive).
    Each hit: id, name, tier (0..4), match (tier name), reason, licence, and
    missed: the query words (folded, in query order) this icon does not match.
    """
    prepared = index if isinstance(index, Prepared) else Prepared(index)
    q = query_words(query)
    if not q or limit <= 0:
        return []
    allowed = None if licences is None else {x.lower() for x in licences}
    icons = [
        i
        for i in prepared.icons
        if allowed is None or i.licence.lower() in allowed or i.spdx.lower() in allowed
    ]
    alts = [prepared.synonyms.get(w, []) for w in q]

    def run(fuzzy):
        found = []
        for icon in icons:
            s = score(icon, q, alts, fuzzy)
            if s is not None:
                found.append((icon, s))
        return found

    found = run(None)
    if sum(1 for _, s in found if not s["missed"]) < limit:
        fuzzy = []
        for w in q:
            cap = fuzzy_budget(w)
            near = set()
            if cap > 0:
                for v in prepared.vocab:
                    # Same first letter: typos rarely hit it, and without this
                    # rule "mouse" finds every "house".
                    if v != w and v[:1] == w[:1] and distance(w, v, cap) <= cap:
                        near.add(v)
            fuzzy.append(near)
        if any(fuzzy):
            found = run(fuzzy)
    found.sort(key=cmp_to_key(compare))
    return [
        {
            "id": icon.id,
            "name": icon.name,
            "tier": s["tier"],
            "match": TIER_NAMES[s["tier"]],
            "reason": "; ".join(s["reasons"]),
            "licence": icon.licence,
            "missed": s["missed"],
            "styles": icon.styles,
        }
        for icon, s in found[:limit]
    ]


BENCH_QUERIES = (
    "dna", "gene", "mouse", "mice", "rat", "arrow", "arrow right", "arrow-left", "Arrow_Up", "chevron down",
    "heart", "heart pulse", "pulse", "microscope", "microscpe", "flask", "beaker", "test tube", "pipette", "lab",
    "bacteria", "virus", "germ", "bug", "drug", "pill", "syringe", "vaccine", "hospital", "stethoscope",
    "warning", "alert", "error", "check", "delete", "trash", "search", "zoom in", "settings", "user",
    "users", "team", "person", "brain", "neuron", "eye", "bone", "skull", "atom", "molecule",
    "chart", "bar chart", "pie chart", "line chart", "scatter", "histogram", "statistics", "data", "database", "table",
    "file", "document", "paper", "book", "publication", "pen", "pencil", "edit", "calendar", "clock",
    "time", "timer", "globe", "earth", "map", "pin", "location", "cloud", "server", "cpu",
    "computer", "laptop", "phone", "mail", "email", "message", "lightbulb", "idea", "target", "trophy",
    "thermometer", "temperature", "snowflake", "flame", "leaf", "tree", "plant", "fish", "bird", "rocket",
)


def main(argv: list[str]) -> int:
    import argparse
    import time

    sys.path.insert(0, str(HERE.parent))
    from icons import pack as packmod

    ap = argparse.ArgumentParser(description="Search an icon pack offline.")
    ap.add_argument("pack", help="a pack zip or folder")
    ap.add_argument("query", nargs="?", default="")
    ap.add_argument("--limit", type=int, default=20)
    ap.add_argument("--licence", action="append", help="only these licence keys or SPDX ids")
    ap.add_argument("--bench", action="store_true", help="time loading and 100 queries")
    args = ap.parse_args(argv)

    t0 = time.perf_counter()
    loaded = packmod.load_pack(Path(args.pack))
    t1 = time.perf_counter()
    prepared = Prepared(loaded.index)
    t2 = time.perf_counter()
    if args.bench:
        times = []
        for q in BENCH_QUERIES:
            s = time.perf_counter()
            search(prepared, q, args.limit)
            times.append(time.perf_counter() - s)
        times.sort()
        print(f"icons {len(prepared.icons)}  index {loaded.index_bytes} bytes")
        print(f"load and validate {1000 * (t1 - t0):.1f} ms  prepare {1000 * (t2 - t1):.1f} ms")
        print(
            f"{len(times)} queries: total {1000 * sum(times):.1f} ms  median {1000 * times[len(times) // 2]:.2f} ms"
            f"  p95 {1000 * times[int(len(times) * 0.95)]:.2f} ms  max {1000 * times[-1]:.2f} ms"
        )
        return 0
    for hit in search(prepared, args.query, args.limit, args.licence):
        print(f"{hit['id']:32} {hit['match']:10} {hit['licence']:12} {hit['reason']}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
