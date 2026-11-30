"""A synthetic deck with a given mix of shape kinds (counts only, every text made up here):
python3 tests/make_mix_deck.py OUT.pptx [--theme themes/out/academic.pptx] [--scale 1.0] [--slides 70]. Needs python-pptx, Pillow and Python 3.9."""
import argparse, io, random, sys
from pathlib import Path
from PIL import Image
from pptx import Presentation
from pptx.enum.shapes import MSO_SHAPE, MSO_CONNECTOR
from pptx.util import Inches, Pt, Emu

ap = argparse.ArgumentParser(); ap.add_argument("out"); ap.add_argument("--scale", type=float, default=1.0); ap.add_argument("--slides", type=int, default=70)
ap.add_argument("--theme", default=""); a = ap.parse_args()
rng = random.Random(7)
N_SHAPES, N_CONN, N_GROUPS, N_PICS = (round(x * a.scale) for x in (8265, 1428, 1142, 23))
prs = Presentation(a.theme) if a.theme else Presentation()
if a.theme:
    lst = prs.slides._sldIdLst
    for sld in list(lst):
        prs.part.drop_rel(sld.rId); lst.remove(sld)
layout = next((l for l in prs.slide_layouts if l.name in ("Title and Content", "Title Only")), prs.slide_layouts[5])
slides = [prs.slides.add_slide(layout) for _ in range(a.slides)]
words = "signal pathway kinase receptor ligand nucleus membrane sample control treated cluster marker fold change batch cohort variant locus".split()
made = {"shape": 0, "conn": 0, "group": 0, "pic": 0}
for i, s in enumerate(slides):
    s.shapes.title.text = f"Synthetic result {i + 1}: {rng.choice(words)} and {rng.choice(words)}"
    made["shape"] += len(s.shapes)   # the title and the layout's body placeholder, if any
def pos(): return Inches(0.3 + rng.random() * 8.5), Inches(1.2 + rng.random() * 5.2)
def one(shapes, k):
    """One shape of the kinds a drawing placed as native shapes is made of."""
    x, y = pos()
    r = rng.random()
    if r < 0.62:      # a freeform, no text, named as a drawing's part is
        ff = shapes.build_freeform(x, y, scale=1.0)
        ff.add_line_segments([(x + Inches(rng.random()), y + Inches(rng.random())) for _ in range(rng.randrange(4, 14))], close=True)
        sh = ff.convert_to_shape(); sh.name = f"{rng.choice(words)}-{k % 97}"
    elif r < 0.80:    # a plain rectangle or ellipse, no text
        sh = shapes.add_shape(rng.choice([MSO_SHAPE.RECTANGLE, MSO_SHAPE.OVAL, MSO_SHAPE.ROUNDED_RECTANGLE]), x, y, Inches(0.2 + rng.random()), Inches(0.2 + rng.random() * 0.6))
        sh.name = f"{rng.choice(words)} box {k % 211}"
    else:             # a label
        sh = shapes.add_textbox(x, y, Inches(1.2), Inches(0.3)); sh.name = f"label {k}"
        run = sh.text_frame.paragraphs[0].add_run(); run.text = " ".join(rng.choice(words) for _ in range(rng.randrange(1, 4))); run.font.size = Pt(10)
    return sh
# groups first (each holds 3 to 5 shapes), then loose shapes, connectors, pictures: spread over the slides
k = 0
for g in range(N_GROUPS):
    s = slides[g % a.slides]
    grp = s.shapes.add_group_shape(); grp.name = f"{rng.choice(words)} group {g % 53}"; made["group"] += 1
    for _ in range(rng.randrange(3, 6)):
        if made["shape"] >= N_SHAPES: break
        one(grp.shapes, k); k += 1; made["shape"] += 1
while made["shape"] < N_SHAPES:
    one(slides[k % a.slides].shapes, k); k += 1; made["shape"] += 1
for c in range(N_CONN):
    x, y = pos(); x2, y2 = pos()
    cn = slides[c % a.slides].shapes.add_connector(rng.choice([MSO_CONNECTOR.STRAIGHT, MSO_CONNECTOR.ELBOW]), x, y, x2, y2); cn.name = f"edge {c % 300}"; made["conn"] += 1
for p in range(N_PICS):
    im = Image.frombytes("RGB", (64, 64), rng.randbytes(64 * 64 * 3)); b = io.BytesIO(); im.save(b, "PNG"); b.seek(0)
    slides[(p * 3) % a.slides].shapes.add_picture(b, Inches(9.2), Inches(0.3), Emu(914400)); made["pic"] += 1
prs.save(a.out)
print(a.out, made, "total", sum(made.values()), f"{Path(a.out).stat().st_size / 2**20:.2f} MiB")
