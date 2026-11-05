"""Build the curated slide themes (agent/skills/decks/scripts/themekit.py) and their previews.

    .venv/bin/python themes/build.py             # templates, samples, json, layouts.json
    .venv/bin/python themes/build.py --preview   # + contact sheets (needs LibreOffice and poppler)
    .venv/bin/python themes/build.py academic    # one theme only

Writes into themes/out/ for each theme:

    <theme>.pptx          the template: one master, eleven layouts, zero slides
    <theme>-sample.pptx   one slide per layout, a short story, native charts
    <theme>.json          a pptxgenjs defineSlideMaster-ready description
    <theme>-preview.png   contact sheet of the sample (with --preview)

and themes/layouts.json (the shared layout/placeholder table). The templates and
the json are also copied to agent/skills/decks/themes/.
"""

from __future__ import annotations

import json
import math
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
OUT = HERE / "out"
SCRIPTS = ROOT / "agent" / "skills" / "decks" / "scripts"
SKILL_THEMES = ROOT / "agent" / "skills" / "decks" / "themes"
sys.path.insert(0, str(SCRIPTS))

import themekit  # noqa: E402
from themekit import SLIDE_H, SLIDE_W, THEMES  # noqa: E402

SOFFICE = "/Applications/LibreOffice.app/Contents/MacOS/soffice"
STORY = {"academic": "research", "classic": "research", "business": "general", "dark": "general"}


def render(pptx_path: Path, outdir: Path, dpi=110):
    """pptx -> pdf (LibreOffice) -> png per slide (pdftoppm). Returns PNG paths."""
    outdir.mkdir(parents=True, exist_ok=True)
    subprocess.run([SOFFICE, "--headless", "-env:UserInstallation=file:///tmp/lo-themes-profile",
                    "--convert-to", "pdf", "--outdir", str(outdir), str(pptx_path)],
                   check=True, capture_output=True, timeout=180)
    pdf = outdir / (pptx_path.stem + ".pdf")
    prefix = outdir / pptx_path.stem
    subprocess.run(["/opt/homebrew/bin/pdftoppm", "-png", "-r", str(dpi), str(pdf), str(prefix)], check=True)
    return sorted(outdir.glob(pptx_path.stem + "-*.png"))


def contact_sheet(pngs, dest: Path, width=1600, cols=3, gap=16, bg="#E6E7EA"):
    from PIL import Image
    tw = (width - gap * (cols + 1)) // cols
    th = round(tw * SLIDE_H / SLIDE_W)
    rows = math.ceil(len(pngs) / cols)
    sheet = Image.new("RGB", (width, rows * th + (rows + 1) * gap), bg)
    for n, p in enumerate(pngs):
        im = Image.open(p).convert("RGB").resize((tw, th), Image.LANCZOS)
        x = gap + (n % cols) * (tw + gap)
        y = gap + (n // cols) * (th + gap)
        sheet.paste(Image.new("RGB", (tw + 2, th + 2), "#C9CCD2"), (x - 1, y - 1))
        sheet.paste(im, (x, y))
    # Slides are flat colour: a 256-colour palette keeps them sharp at a third of the size.
    sheet.quantize(colors=256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.NONE).save(dest, optimize=True)


def main(argv):
    OUT.mkdir(exist_ok=True)
    SKILL_THEMES.mkdir(parents=True, exist_ok=True)
    (HERE / "layouts.json").write_text(json.dumps(themekit.layouts_table(), indent=2) + "\n")
    only = [a for a in argv if not a.startswith("--")]
    for key, spec in THEMES.items():
        if only and key not in only:
            continue
        tpl = OUT / f"{key}.pptx"
        rows, cvd = themekit.write_theme(spec, tpl)
        shutil.copy(tpl, SKILL_THEMES / tpl.name)
        (OUT / f"{key}.json").write_text(json.dumps(themekit.pptxgenjs(spec), indent=2) + "\n")
        shutil.copy(OUT / f"{key}.json", SKILL_THEMES / f"{key}.json")
        sample = OUT / f"{key}-sample.pptx"
        themekit.sample_deck(tpl, sample, story=STORY[key])
        worst = min(r[3] for r in rows if r[4] == 4.5)
        print(f"{key}: ok  (lowest text contrast {worst}:1, "
              f"CVD first-4 min dE {min(v for k, v in cvd.items() if 'first 4' in k):.1f})")
        if "--preview" in argv:
            with tempfile.TemporaryDirectory() as tmp:
                pngs = render(sample, Path(tmp))
                assert len(pngs) == 11, f"{key}: rendered {len(pngs)} pages"
                contact_sheet(pngs, OUT / f"{key}-preview.png")
            print(f"{key}: preview -> {OUT / (key + '-preview.png')}")


if __name__ == "__main__":
    main(sys.argv[1:])
