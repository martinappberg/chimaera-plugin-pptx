"""A synthetic deck with the size profile of a real long talk, for memory and speed tests.

    python3 tests/make_large_deck.py OUT.pptx [--slides 62] [--slide-kib 125] [--big-slide-kib 1010]
                                              [--pictures 25] [--picture-kib 450] [--big-picture-kib 0]
                                              [--shape-kib 0] [--seed 1]

The default profile is the one a real multi-agent run failed on with 0.3.0 (sizes only, no content of
it): about 12 MB on disk and 20 MiB unpacked; 62 slides whose XML parts total about 8.6 MiB, the
largest near 1 MiB (as a drawing placed as native shapes makes it); 25 pictures totalling about
11 MiB that do not compress. Every text is made up here. Needs python-pptx and Pillow; nothing of it
is committed (the deck is made where a test needs it).

Two kinds of slide of the same bytes: by default MANY small text boxes (about 0.38 KiB each, some
20,000 shapes in all); with `--shape-kib K`, FEW large freeforms (custom geometry with long paths, as
a drawing placed as native shapes is) of about K KiB each. `--big-picture-kib` makes the first
picture that large (the real deck's largest was 2.25 MiB).
"""

from __future__ import annotations

import argparse
import io
import random
import sys
import zipfile
from pathlib import Path

from PIL import Image
from pptx import Presentation
from pptx.util import Emu, Inches, Pt

HERE = Path(__file__).resolve().parent
THEME = HERE.parent / "themes" / "out" / "academic.pptx"


def noise_png(rng: random.Random, kib: int) -> bytes:
    """A PNG of about `kib` KiB that a zip cannot shrink: random pixels."""
    side = max(16, int((kib * 1024 / 3) ** 0.5))
    im = Image.frombytes("RGB", (side, side), rng.randbytes(side * side * 3))
    buf = io.BytesIO()
    im.save(buf, "PNG")
    return buf.getvalue()


def fill(slide, rng: random.Random, kib: int, label: str):
    """Small text boxes until the slide's XML is about `kib` KiB (each is about 0.38 KiB)."""
    n = max(1, int(kib * 1024 / 390))
    for i in range(n):
        box = slide.shapes.add_textbox(Inches(0.3 + (i % 24) * 0.52), Inches(1.4 + ((i // 24) % 22) * 0.26),
                                       Inches(0.5), Inches(0.24))
        box.name = f"{label} part {i + 1}"
        run = box.text_frame.paragraphs[0].add_run()
        run.text = f"{rng.randrange(1000)}"
        run.font.size = Pt(6)


def fill_freeforms(slide, rng: random.Random, kib: int, shape_kib: int, label: str):
    """Freeforms of about `shape_kib` KiB each (a path point is about 46 bytes of XML) until the
    slide's XML is about `kib` KiB."""
    n = max(1, round(kib / shape_kib))
    points = max(3, int(shape_kib * 1024 / 46))
    for i in range(n):
        x0, y0 = Inches(0.4 + (i % 8) * 1.5), Inches(1.4 + ((i // 8) % 4) * 1.4)
        ff = slide.shapes.build_freeform(x0, y0, scale=1.0)
        span = Inches(1.3)
        ff.add_line_segments([(x0 + rng.randrange(span), y0 + rng.randrange(span)) for _ in range(points)],
                             close=True)
        sh = ff.convert_to_shape()
        sh.name = f"{label} drawing {i + 1}"


def main(argv):
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--slides", type=int, default=62)
    ap.add_argument("--slide-kib", type=int, default=125)
    ap.add_argument("--big-slide-kib", type=int, default=1010)
    ap.add_argument("--pictures", type=int, default=25)
    ap.add_argument("--picture-kib", type=int, default=450)
    ap.add_argument("--big-picture-kib", type=int, default=0)
    ap.add_argument("--shape-kib", type=int, default=0)
    ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args(argv)
    rng = random.Random(a.seed)
    prs = Presentation(str(THEME))
    lst = prs.slides._sldIdLst
    for sld in list(lst):
        prs.part.drop_rel(sld.rId)
        lst.remove(sld)
    layout = next(l for l in prs.slide_layouts if l.name == "Title and Content")
    every = max(1, a.slides // max(1, a.pictures))
    placed = 0
    for i in range(a.slides):
        s = prs.slides.add_slide(layout)
        s.shapes.title.text = f"Synthetic slide {i + 1}"
        s.placeholders[1].text_frame.text = f"Point {i + 1} a\nPoint {i + 1} b\nPoint {i + 1} c"
        kib = a.big_slide_kib if i == a.slides // 2 else a.slide_kib
        if a.shape_kib > 0:
            fill_freeforms(s, rng, kib, a.shape_kib, f"S{i + 1}")
        else:
            fill(s, rng, kib, f"S{i + 1}")
        if placed < a.pictures and i % every == 0:
            pk = a.big_picture_kib if placed == 0 and a.big_picture_kib > 0 else a.picture_kib
            s.shapes.add_picture(io.BytesIO(noise_png(rng, pk)), Inches(9.5), Inches(0.2), Emu(914400))
            placed += 1
    while placed < a.pictures:
        prs.slides[placed % a.slides].shapes.add_picture(io.BytesIO(noise_png(rng, a.picture_kib)), Inches(9.5), Inches(0.2), Emu(914400))
        placed += 1
    prs.save(a.out)
    with zipfile.ZipFile(a.out) as z:
        slides = [i for i in z.infolist() if i.filename.startswith("ppt/slides/slide") and i.filename.endswith(".xml")]
        media = [i for i in z.infolist() if i.filename.startswith("ppt/media/")]
        mib = lambda n: f"{n / (1 << 20):.2f} MiB"  # noqa: E731
        print(f"{a.out}: {mib(Path(a.out).stat().st_size)} on disk, {mib(sum(i.file_size for i in z.infolist()))} unpacked; "
              f"{len(slides)} slide parts {mib(sum(i.file_size for i in slides))} (largest {mib(max(i.file_size for i in slides))}); "
              f"{len(media)} media parts {mib(sum(i.file_size for i in media))} (largest {mib(max(i.file_size for i in media))})")
    shapes = sum(len(s.shapes) for s in prs.slides)
    print(f"{shapes} shapes, {max(len(s.shapes) for s in prs.slides)} on the largest slide")


if __name__ == "__main__":
    main(sys.argv[1:])
