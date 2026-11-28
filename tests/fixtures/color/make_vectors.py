"""Writes vectors.json: the colour model of Chimaera's viewer
(web-ui/src/lib/previews/pptxColor.ts) run by Node on a broad table of
inputs, for src/color.rs to match bit for bit.

Inputs: every scheme slot (and the four mapped names, and phClr) of every
theme in the timing corpus and the curated themes, each bare and with each
modifier at a spread of values (the corpus's own combinations included);
every other colour type with edge values; every `by` transform in the
corpus's animClr elements plus edges, on every scheme colour; `to`/`by`
held parts; CSS strings; an RGB grid through HSL and back.

Usage (Node 23.6+, which runs TypeScript with its types stripped):
  python3 tests/fixtures/color/make_vectors.py <path to pptxColor.ts> <chimaera commit>
Doubles are written as their IEEE bits (16 hex digits) so nothing rounds
on the way."""
import glob, json, os, re, subprocess, sys, tempfile, zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "..", "..", "..")
ts, commit = os.path.abspath(sys.argv[1]), sys.argv[2]

decks = sorted(glob.glob(os.path.join(ROOT, "tests/fixtures/timing/decks/*.pptx"))) + sorted(
    glob.glob(os.path.join(ROOT, "themes/out/*.pptx")))
palettes, seen, bys = [], set(), []
for f in decks:
    z = zipfile.ZipFile(f)
    names = z.namelist()
    for t in sorted(n for n in names if re.match(r"ppt/theme/theme\d+\.xml$", n)):
        x = z.read(t).decode()
        scheme = {}
        cs = re.search(r"<a:clrScheme[^>]*>(.*?)</a:clrScheme>", x, re.S)
        for m in re.finditer(r"<a:(\w+)>\s*<a:(srgbClr|sysClr)([^>]*)/?>", cs.group(1) if cs else ""):
            attrs = dict(re.findall(r'(\w+)="([^"]*)"', m.group(3)))
            v = attrs.get("val") if m.group(2) == "srgbClr" else attrs.get("lastClr")
            if v:
                scheme[m.group(1)] = v
        cmap = {}
        for mp in (n for n in names if re.match(r"ppt/slideMasters/slideMaster\d+\.xml$", n)):
            cm = re.search(r"<p:clrMap ([^>]*)/>", z.read(mp).decode())
            if cm:
                cmap = dict(re.findall(r'(\w+)="([^"]*)"', cm.group(1)))
                break
        key = json.dumps([scheme, cmap], sort_keys=True)
        if key not in seen:
            seen.add(key)
            palettes.append({"scheme": scheme, "map": cmap})
    for n in names:
        if n.startswith("ppt/slides/slide") and n.endswith(".xml"):
            for m in re.finditer(r"<p:by>\s*<p:(hsl|rgb)([^>]*)/>", z.read(n).decode()):
                b = {"type": m.group(1), "attrs": dict(sorted(re.findall(r'(\w+)="([^"]*)"', m.group(2)))), "mods": []}
                if b not in bys:
                    bys.append(b)
for f in sorted(glob.glob(os.path.join(ROOT, "tests/fixtures/timing/cases/*.xml"))):
    for m in re.finditer(r"<p:by>\s*<p:(hsl|rgb)([^>]*)/>", open(f).read()):
        b = {"type": m.group(1), "attrs": dict(sorted(re.findall(r'(\w+)="([^"]*)"', m.group(2)))), "mods": []}
        if b not in bys:
            bys.append(b)

with tempfile.TemporaryDirectory() as d:
    # As .mts, so Node reads it as an ES module (its type-only import is erased).
    mts = os.path.join(d, "pptxColor.mts")
    open(mts, "w").write(open(ts).read())
    inp = os.path.join(d, "in.json")
    json.dump({"palettes": palettes, "bys": bys, "ts": mts, "commit": commit}, open(inp, "w"))
    out = subprocess.run(["node", os.path.join(HERE, "make_vectors.mjs"), inp], capture_output=True, text=True)
    if out.returncode != 0:
        sys.exit(out.stderr)
    open(os.path.join(HERE, "vectors.json"), "w").write(out.stdout)
v = json.load(open(os.path.join(HERE, "vectors.json")))
print("palettes", len(palettes), "corpus by transforms", len(bys), "vectors", v["count"],
      "bytes", os.path.getsize(os.path.join(HERE, "vectors.json")))
