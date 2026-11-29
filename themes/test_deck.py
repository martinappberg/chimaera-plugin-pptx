"""Check the themes the way an agent uses them.

    .venv/bin/python themes/test_deck.py [OUT_DIR]

For every theme: the layout contract (the first eleven layouts by name and order,
each with the placeholder idx it has always had), a six-slide deck built with
deck.py on the theme's *sample* deck (so open_theme's slide removal is exercised)
with no placeholder left empty and every shape on the slide, both decks of
samples.py without one fit warning, and what a wrong fill does: a text far too
long for a heading is reported, runs downward and moves its body, and never sits
above its own box. Then a .potx template and themes made from a description.
When LibreOffice is installed the six-slide decks are rendered too.
"""

from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw
from pptx import Presentation
from pptx.enum.text import MSO_ANCHOR

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "agent" / "skills" / "decks" / "scripts"))
sys.path.insert(0, str(HERE))
import deck  # noqa: E402
import samples  # noqa: E402
import themekit  # noqa: E402
from deck import add, add_chart, add_picture, layouts, open_theme  # noqa: E402

SOFFICE = shutil.which("soffice") or "/Applications/LibreOffice.app/Contents/MacOS/soffice"
PDFTOPPM = shutil.which("pdftoppm") or "/opt/homebrew/bin/pdftoppm"
LONG = ("This text is far too long for a short label and was put into the wrong placeholder by mistake, "
        "so it runs on for several lines where a few words were expected")


def figure_png(path: Path):
    """A stand-in 'existing figure': a 4:3 micrograph-like picture."""
    im = Image.new("RGB", (1200, 900), "#20242B")
    d = ImageDraw.Draw(im)
    for i in range(14):
        x, y, r = 90 + (i * 233) % 1020, 80 + (i * 157) % 740, 40 + (i * 37) % 70
        d.ellipse([x - r, y - r, x + r, y + r], outline="#7FD3C4", width=6)
    im.save(path)


def contract(theme: str):
    """The first eleven layouts, in order, each with the idx older decks fill."""
    prs = Presentation(str(HERE / "out" / f"{theme}.pptx"))
    found = layouts(prs)
    assert [n for n, _ in found] == themekit.LAYOUT_NAMES, f"{theme}: {[n for n, _ in found]}"
    for (name, phs), (want, idx) in zip(found, themekit.CONTRACT.items()):
        assert name == want, f"{theme}: layout {name!r} where {want!r} has always been"
        assert set(idx) <= {i for i, _, _ in phs}, f"{theme}: {name} lost a placeholder idx ({idx})"


def build(theme: str, out: Path) -> Path:
    prs = open_theme(HERE / "out" / f"{theme}-sample.pptx", footer="Operations  ·  November 2026")
    assert len(prs.slides) == 0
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


def normal_content_fits(theme: str, out: Path):
    """The two realistic decks give no fit warning on any theme."""
    before = len(deck.WARNINGS)
    tpl = HERE / "out" / f"{theme}.pptx"
    picture = themekit.sample_picture(out / "micrograph.png")
    samples.research_talk(deck, tpl, out, picture)
    samples.project_update(deck, tpl, out)
    assert deck.WARNINGS[before:] == [], f"{theme}: {deck.WARNINGS[before:]}"


def wrong_fill_degrades(theme: str):
    """Text far too long for a heading: reported, anchored at the top, its body moved below it."""
    prs = open_theme(HERE / "out" / f"{theme}.pptx")
    lay = {p.placeholder_format.idx: p for p in deck._layout(prs, "Comparison").placeholders}
    before = len(deck.WARNINGS)
    s = add(prs, "Comparison", title="Two options", p1=LONG, p2=["One", "Two"], p3="Short", p4=["One", "Two"])
    told = deck.WARNINGS[before:]
    assert len(told) == 1 and 'idx 1 "Left Heading"' in told[0], f"{theme}: {told}"
    del deck.WARNINGS[before:]
    ph = {p.placeholder_format.idx: p for p in s.placeholders}
    anchor = ph[1].text_frame.vertical_anchor or lay[1].text_frame.vertical_anchor  # its own, else the layout's
    assert anchor == MSO_ANCHOR.TOP, f"{theme}: the long heading still grows upward"
    assert ph[2].top > lay[2].top, f"{theme}: the body under the long heading did not move"
    assert ph[4].top == lay[4].top and ph[0].top == lay[0].top, f"{theme}: something else moved"
    assert ph[2].top + ph[2].height <= prs.slide_height, f"{theme}: the body left the slide"
    # A title far too long pushes the headings down, and a heading anchored at its bottom then starts at
    # its new top: its text is under the title's, not where it was.
    s = add(prs, "Comparison", title=LONG + " " + LONG, p1="Left", p2=["One"], p3="Right", p4=["Two"])
    ph = {p.placeholder_format.idx: p for p in s.placeholders}
    assert ph[1].top > lay[1].top and ph[3].top > lay[3].top, f"{theme}: headings under a long title did not move"
    for idx in (1, 3):
        assert (ph[idx].text_frame.vertical_anchor or lay[idx].text_frame.vertical_anchor) == MSO_ANCHOR.TOP, \
            f"{theme}: a pushed heading kept its text at the bottom"
    del deck.WARNINGS[before:]
    # Text in a picture placeholder is said, and a step row with too much text too.
    add(prs, "Picture", title="A picture", p1="text in the picture placeholder")
    assert any("is for a picture" in w for w in deck.WARNINGS[before:]), f"{theme}: {deck.WARNINGS[before:]}"
    del deck.WARNINGS[before:]
    s = add(prs, "Timeline", title="Steps")
    deck.add_steps(s, 1, [("Step", LONG + " " + LONG)] * 4)
    assert any("add_steps" in w for w in deck.WARNINGS[before:]), f"{theme}: no warning for steps that do not fit"
    del deck.WARNINGS[before:]
    try:
        deck.add_steps(add(prs, "Timeline", title="No steps"), 1, [])
        raise AssertionError("add_steps took an empty list")
    except ValueError:
        pass


def helpers_together(out: Path):
    """The in-place helpers and the chart options work on the new themes and with each other."""
    prs = open_theme(HERE / "out" / "journal.pptx", footer="Titre study")
    first = add(prs, "Title", title="Titres", p1="A. Researcher")
    s = add(prs, "Figure", title="Titres rose a hundredfold", p2="Figure 1. Titre by day.")
    chart = add_chart(s, 1, "scatter_lines", None, {"A": [(0, 20), (7, 180), (14, 2400)]}, x_title="Days",
                      y_title="Titre", log_y=True)
    scaling = chart.value_axis._element.find(f"{deck.C}scaling")
    assert scaling[0].tag == f"{deck.C}logBase", "the log base is not the first child of the axis scaling"
    assert chart.category_axis.minimum_scale is None, "a range was set on an axis whose data starts at zero"
    inserted = add(prs, "Title and Content", after=first, title="Inserted", p1=["One"])
    assert [sl.slide_id for sl in prs.slides][1] == inserted.slide_id, "after= did not place the slide"
    assert deck.slide_by_id(prs, s.slide_id) is not None and deck.shape_by_id(s, s.shapes[0].shape_id) is not None
    png = out / "helpers-figure.png"
    figure_png(png)
    add_picture(inserted, (7.0, 2.0, 5.0, 3.5), png)
    try:
        add_picture(inserted, (7.0, 2.0, 5.0, 3.5), out / "figure.svg")
        raise AssertionError("an SVG was accepted")
    except ValueError:
        pass
    prs.save(str(out / "helpers.pptx"))
    print("in-place helpers and chart options: ok")


def save_says_unseen(out: Path):
    """A deck a script saves passes through no tool: the save itself says the build is unseen."""
    import contextlib
    import io
    import os

    def said(prs, file, cwd=None):
        err = io.StringIO()
        here = os.getcwd()
        try:
            if cwd:
                os.chdir(cwd)
            with contextlib.redirect_stderr(err):
                prs.save(file)
        finally:
            os.chdir(here)
        return err.getvalue()

    prs = open_theme("academic")
    add(prs, "Title", title="T", p1="A. Researcher")
    add(prs, "Title and Content", title="One", p1=["a"])
    whole = str((out / "said.pptx").resolve()).replace(os.sep, "/")
    tail = ("Not rendered since this build: render it and look before you answer (the PowerPoint plugin's "
            "render_slides tool, with the deck's path in the workspace; without the plugin, LibreOffice).\n")
    other = tempfile.mkdtemp(prefix="deck-test-other-")
    deck.SAY_SAVED = True
    try:
        # The deck is named by its whole path, wherever the script runs and however it named the file.
        assert said(prs, "said.pptx", cwd=out) == f"deck.py: saved {whole}, 2 slides. {tail}"
        assert said(prs, str(out.resolve() / "said.pptx"), cwd=other).startswith(f"deck.py: saved {whole}, 2 slides.")
        # A change in place by plain python-pptx says it too: the script imports this module.
        again = Presentation(str(out / "said.pptx"))
        assert f"saved {whole}, 2 slides" in said(again, Path("said.pptx"), cwd=out)
        # Not a deck on disk: nothing. One line per save.
        assert said(prs, io.BytesIO()) == "" and deck.saved_line("theme.potx", 1) is None
        assert said(prs, "said.pptx", cwd=out).count("\n") == 1
        # Saying it never fails a save that worked: a closed stderr, no stderr at all.
        real = sys.stderr
        closed = io.StringIO()
        closed.close()
        for err in (closed, None):
            sys.stderr = err
            try:
                prs.save(str(out / "said.pptx"))
            finally:
                sys.stderr = real
        deck.SAY_SAVED = False
        assert said(prs, "said.pptx", cwd=out) == ""
    finally:
        deck.SAY_SAVED = False
        shutil.rmtree(other, ignore_errors=True)
    print("a save says the build is unseen: ok")


def render(path: Path) -> int:
    subprocess.run([SOFFICE, "--headless", f"-env:UserInstallation=file://{path.parent.resolve()}/lo-profile",
                    "--convert-to", "pdf", "--outdir", str(path.parent), str(path)],
                   check=True, capture_output=True, timeout=300)
    pdf = path.with_suffix(".pdf")
    subprocess.run([PDFTOPPM, "-png", "-r", "60", str(pdf), str(path.with_suffix(""))], check=True)
    return len(list(path.parent.glob(path.stem + "-*.png")))


def template_and_made_theme(out: Path):
    """A .potx opens as a template; a theme made from a description keeps every layout."""
    import zipfile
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
    assert len(check_sample.slides) == len(themekit.LAYOUT_NAMES)
    dark = themekit.derive("academic", "Night", accent="#9B8CFF", background="#140F2D", notes=notes)
    assert dark["dark"]
    themekit.write_theme(dark, out / "night.pptx")
    # Every curated theme takes every option of `make` and still builds and passes its colour checks.
    for base in themekit.THEMES:
        for cover in ("plain", "color"):
            made = themekit.derive(base, "Made", accent="#0B6E4F", cover=cover, title_rule="yes", title_size=30,
                                   body_size=22, bullets="■,–", notes=notes)
            themekit.write_theme(made, out / f"made-{base}-{cover}.pptx")
    try:
        themekit.derive("academic", "Bad", body_size=10)
        raise AssertionError("a 10 pt body was accepted")
    except themekit.ThemeError:
        pass
    print(f"template and made themes: ok  ({len(notes)} notes)")


def main(argv):
    deck.SAY_SAVED = False  # the builds below are looked at by this script; save_says_unseen turns it on
    out = Path(argv[0]) if argv else Path(tempfile.mkdtemp(prefix="deck-test-"))
    out.mkdir(parents=True, exist_ok=True)
    for theme in themekit.THEMES:
        contract(theme)
        made = build(theme, out)
        check(made)
        normal_content_fits(theme, out)
        wrong_fill_degrades(theme)
        pages = render(made) if Path(SOFFICE).exists() else None
        assert pages in (None, 6), f"{theme}: rendered {pages} pages"
        print(f"{theme}: ok  {made}" + (f"  ({pages} pages rendered)" if pages else "  (LibreOffice not found)"))
    helpers_together(out)
    template_and_made_theme(out)
    save_says_unseen(out)


if __name__ == "__main__":
    main(sys.argv[1:])
