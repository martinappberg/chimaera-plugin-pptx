"""Build a six-slide deck on every theme with deck.py and check it.

    .venv/bin/python themes/test_deck.py [OUT_DIR]

Starts from each theme's *sample* deck so open_theme's slide removal is exercised,
then checks: six slides, no placeholder left empty, every shape on the slide, and
(when LibreOffice is installed) that the deck renders to six pages.
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw
from pptx import Presentation

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "agent" / "skills" / "decks" / "scripts"))
from deck import add, add_chart, add_picture, layouts, open_theme  # noqa: E402

SOFFICE = Path("/Applications/LibreOffice.app/Contents/MacOS/soffice")


def figure_png(path: Path):
    """A stand-in 'existing figure': a 4:3 micrograph-like picture."""
    im = Image.new("RGB", (1200, 900), "#20242B")
    d = ImageDraw.Draw(im)
    for i in range(14):
        x, y, r = 90 + (i * 233) % 1020, 80 + (i * 157) % 740, 40 + (i * 37) % 70
        d.ellipse([x - r, y - r, x + r, y + r], outline="#7FD3C4", width=6)
    im.save(path)


def build(theme: str, out: Path) -> Path:
    prs = open_theme(HERE / "out" / f"{theme}-sample.pptx", footer="Operations  ·  November 2026")
    assert len(prs.slides) == 0
    names = [n for n, _ in layouts(prs)]
    assert len(names) == 11 and names[0] == "Title" and names[-1] == "Closing", names
    add(prs, "Title", title="Quarterly review", p1=["Operations", "November 2026"])
    add(prs, "Title and Content", title="Shipping times fell by a third",
        p1=["Median delivery 2.1 days, down from 3.2", ("Largest gain in the north", 1),
            "Returns unchanged at 4%"], notes="Mention the new carrier contract.")
    add(prs, "Two Content", title="Two changes made the difference",
        p1=["A second warehouse", ("Opened in March", 1)], p2=["Same-day picking", ("Since May", 1)])
    s = add(prs, "Figure", title="Every month was faster than the last",
            p2="Figure 1. Median delivery time in days, January to October 2026.")
    add_chart(s, 1, "line", ["Jan", "Mar", "May", "Jul", "Sep"], {"North": [3.4, 3.0, 2.4, 2.0, 1.8],
                                                                  "South": [3.0, 2.9, 2.6, 2.4, 2.3]})
    s = add(prs, "Figure and Text", title="The new warehouse covers the north",
            p2=["One site within 200 km of 80% of orders", "Opened on 3 March"])
    png = out / f"{theme}-figure.png"
    figure_png(png)
    add_picture(s, 1, png)
    add(prs, "Closing", title="Next: same-day delivery in two cities", p1="Proposal in December")
    dest = out / f"{theme}-test.pptx"
    prs.save(str(dest))
    return dest


def check(path: Path):
    prs = Presentation(str(path))
    assert len(prs.slides) == 6, len(prs.slides)
    W, H = prs.slide_width, prs.slide_height
    for n, slide in enumerate(prs.slides, 1):
        for ph in slide.placeholders:
            if ph.has_text_frame and ph.placeholder_format.type.name not in ("SLIDE_NUMBER", "FOOTER"):
                assert ph.text_frame.text.strip(), f"slide {n}: empty placeholder {ph.name}"
        for sh in slide.shapes:
            if sh.width is not None:
                assert 0 <= sh.left and sh.left + sh.width <= W and 0 <= sh.top and sh.top + sh.height <= H, \
                    f"slide {n}: {sh.name} off the slide"


def render(path: Path) -> int:
    subprocess.run([str(SOFFICE), "--headless", "-env:UserInstallation=file:///tmp/lo-themes-profile",
                    "--convert-to", "pdf", "--outdir", str(path.parent), str(path)],
                   check=True, capture_output=True, timeout=180)
    pdf = path.with_suffix(".pdf")
    subprocess.run(["/opt/homebrew/bin/pdftoppm", "-png", "-r", "60", str(pdf), str(path.with_suffix(""))],
                   check=True)
    return len(list(path.parent.glob(path.stem + "-*.png")))


def template_and_made_theme(out: Path):
    """A .potx opens as a template; a theme made from a description keeps every layout."""
    import zipfile
    import themekit
    potx = out / "lab-template.potx"
    with zipfile.ZipFile(HERE / "out" / "academic.pptx") as src, zipfile.ZipFile(potx, "w") as dst:
        for item in src.infolist():
            data = src.read(item.filename)
            if item.filename == "[Content_Types].xml":
                data = data.replace(b"presentation.main+xml", b"template.main+xml")
            dst.writestr(item, data)
    prs = open_theme(potx)
    add(prs, "Title and Content", title="From a .potx", p1=["It opens"])
    prs.save(str(out / "from-potx.pptx"))
    notes = []
    spec = themekit.derive("classic", "Forest", accent="#1E5631", background="#F7F5EF", title_size=36,
                           cover="color", notes=notes)
    themekit.write_theme(spec, out / "forest.pptx", out / "forest-sample.pptx")
    check_sample = Presentation(str(out / "forest-sample.pptx"))
    assert len(check_sample.slides) == 11
    dark = themekit.derive("academic", "Night", accent="#9B8CFF", background="#140F2D", notes=notes)
    assert dark["dark"]
    themekit.write_theme(dark, out / "night.pptx")
    try:
        themekit.derive("academic", "Bad", body_size=10)
        raise AssertionError("a 10 pt body was accepted")
    except themekit.ThemeError:
        pass
    print(f"template and made themes: ok  ({'; '.join(notes) or 'no notes'})")


def main(argv):
    out = Path(argv[0]) if argv else Path(tempfile.mkdtemp(prefix="deck-test-"))
    out.mkdir(parents=True, exist_ok=True)
    for theme in ("academic", "classic", "business", "dark"):
        deck = build(theme, out)
        check(deck)
        pages = render(deck) if SOFFICE.exists() else None
        assert pages in (None, 6), f"{theme}: rendered {pages} pages"
        print(f"{theme}: ok  {deck}" + (f"  ({pages} pages rendered)" if pages else "  (LibreOffice not found)"))
    template_and_made_theme(out)


if __name__ == "__main__":
    main(sys.argv[1:])
