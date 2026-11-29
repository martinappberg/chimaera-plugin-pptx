"""Seed decks for the agent evals (`tests/evals/decks/`), all synthetic.

    .venv/bin/python tests/evals/make_decks.py        # needs python-pptx

`flowering.pptx` is a small talk on the Academic theme with real animation: its
`p:timing` parts are the ones PowerPoint saved in the timing corpus
(`tests/fixtures/timing/decks/paragraphs.pptx`), with only the target shape's id
changed, so an agent that rewrites or drops them is caught byte for byte.
`flowering-flawed.pptx` is the same talk on the Dark theme with three things for check_deck to
find: a body that overflows, an animated label off the slide, and a callout whose
low contrast comes from the theme's own shape style (a note, not a problem).
`flowering-plot.pptx` is the same talk with the result on slide 3 as a picture
(an earlier PNG drawing of the plot in `figure.svg`, with other bar heights), which
fades in on click 1 with PowerPoint's own timing: the deck for "I redrew the
plot". `figure.svg` is a plot as analysis code writes one.

    .venv/bin/python tests/evals/make_decks.py flowering-plot.pptx   # only that one
`figure.svg` is a plot as analysis code writes one; `pathway.svg` a three-box schematic whose parts carry
ids (`cool-night`, `flc`, `flowering`), as a person or a drawing tool names them.
"""
import re
import struct
import sys
import tempfile
import zipfile
import zlib
from pathlib import Path

from lxml import etree
from pptx import Presentation
from pptx.enum.shapes import MSO_SHAPE
from pptx.util import Inches

ROOT = Path(__file__).resolve().parents[2]
OUT = Path(__file__).resolve().parent / "decks"
sys.path.insert(0, str(ROOT / "agent/skills/decks/scripts"))
from deck import add, add_chart, add_picture, open_theme  # noqa: E402

CORPUS = ROOT / "tests/fixtures/timing/decks/paragraphs.pptx"
P = "http://schemas.openxmlformats.org/presentationml/2006/main"


def corpus_timing(slide: int, spid: int) -> etree._Element:
    """The `p:timing` PowerPoint saved on a corpus slide, aimed at shape `spid`."""
    xml = zipfile.ZipFile(CORPUS).read(f"ppt/slides/slide{slide}.xml").decode()
    timing = re.search(r"<p:timing.*</p:timing>", xml, re.S).group(0)
    timing = re.sub(r'spid="\d+"', f'spid="{spid}"', timing)
    return etree.fromstring(f'<p:sld xmlns:p="{P}">{timing}</p:sld>')[0]


def graft(slide, corpus_slide: int, shape) -> None:
    slide._element.append(corpus_timing(corpus_slide, shape.shape_id))


def old_plot_png(path: Path) -> None:
    """The plot before it was redrawn: figure.svg's layout with other bar
    heights, 1600 x 1000 px (the SVG's proportions), drawn without a plotting
    library so the seed needs nothing but python-pptx."""
    w, h, k = 1600, 1000, 1600 / 576
    px = bytearray(b"\xff" * (w * h * 3))

    def rect(x0, y0, x1, y1, rgb):
        for y in range(max(0, int(y0 * k)), min(h, int(y1 * k))):
            row = y * w * 3
            for x in range(max(0, int(x0 * k)), min(w, int(x1 * k))):
                px[row + x * 3: row + x * 3 + 3] = rgb

    dark, blue, red = b"\x22\x22\x22", b"\x1f\x4e\x79", b"\xc0\x50\x4d"
    rect(70, 299, 540, 301, dark)   # x axis
    rect(69, 40, 71, 300, dark)     # y axis
    for x, top, c in ((110, 180, blue), (190, 120, red), (330, 175, blue), (410, 170, red)):
        rect(x, top, x + 70, 300, c)
    raw = b"".join(b"\x00" + bytes(px[y * w * 3:(y + 1) * w * 3]) for y in range(h))

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                     + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def plot_talk() -> Presentation:
    """The talk with slide 3's result as a picture that fades in on click 1."""
    prs = talk(False)
    s = prs.slides[2]
    chart = next(sh for sh in s.shapes if sh.has_chart)
    chart._element.getparent().remove(chart._element)
    timing = s._element.find(f"{{{P}}}timing")
    timing.getparent().remove(timing)
    with tempfile.TemporaryDirectory() as tmp:
        png = Path(tmp) / "plot.png"
        old_plot_png(png)
        pic = add_picture(s, (0.7, 2.0, 5.6, 3.5), png)  # room to its right: task j moves it there
    pic.name = "Plot"
    graft(s, 4, pic)  # the plot fades in on click 1
    # PowerPoint keeps no build entry for a picture (bldP is for a shape with text).
    bld = s._element.find(f"{{{P}}}timing/{{{P}}}bldLst")
    bld.getparent().remove(bld)
    return prs


PATHWAY = '''<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="720" height="200" viewBox="0 0 720 200">
 <title>Cool nights delay flowering</title>
 <defs>
  <marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto">
   <path d="M0 0L10 5L0 10z" fill="#333333"/>
  </marker>
 </defs>
 <g font-family="Arial, Helvetica, sans-serif" font-size="20" text-anchor="middle">
  <g id="cool-night">
   <rect x="20" y="60" width="180" height="80" rx="12" fill="#2f6f9f"/>
   <text x="110" y="107" fill="#ffffff">Cool night</text>
  </g>
  <g id="flc">
   <rect x="270" y="60" width="180" height="80" rx="12" fill="#e3a23a"/>
   <text x="360" y="107" fill="#1a1a1a">More FLC</text>
  </g>
  <g id="flowering">
   <rect x="520" y="60" width="180" height="80" rx="12" fill="#5a9a4a"/>
   <text x="610" y="107" fill="#ffffff">Flowering later</text>
  </g>
  <path id="arrow-1" d="M204 100H264" fill="none" stroke="#333333" stroke-width="3" marker-end="url(#arrow)"/>
  <path id="arrow-2" d="M454 100H514" fill="none" stroke="#333333" stroke-width="3" marker-end="url(#arrow)"/>
 </g>
</svg>
'''

def talk(flawed: bool) -> Presentation:
    # The flawed talk is on Dark: there a styled shape gets the theme-look note.
    prs = open_theme("dark" if flawed else "academic", footer="A. Researcher  ·  Plant Biology Seminar 2026")
    add(prs, "Title", title="Night temperature sets flowering time",
        p1=["A. Researcher, B. Colleague", "Department of Plant Biology  ·  Seminar 2026"])

    bullets = ["Same day length and day temperature in both chambers",
               "Cool nights (12 °C) against warm nights (22 °C)",
               "96 plants per condition, scored daily for bolting"]
    if flawed:
        bullets += [
            "Each chamber was mapped for light and humidity before the experiment and again after it ended",
            "Trays were moved to a new shelf every second day so that no plant stayed in one position",
            "Bolting was scored blind by two people, and a third settled every case where they disagreed",
            "Seed came from one parent plant per genotype, harvested on the same day and stored together",
            "Plants that died before bolting were counted and are reported separately in the last table",
            "The whole experiment was repeated three times in different chambers with the same result",
        ]
    add(prs, "Title and Content", title="Plants with cool nights flowered 11 days later", p1=bullets,
        notes="Say the chamber numbers aloud; they are in the methods table.")

    s = add(prs, "Figure", title="The colder the night, the later the flowering",
            p2="Figure 1. Days to bolting against night temperature (mean of 96 plants).")
    chart = add_chart(s, 1, "scatter", None, {"Col-0": [(10, 44.5), (12, 42.1), (16, 37.4), (22, 31.2)]})
    frame = next(sh for sh in s.shapes if sh.has_chart)
    graft(s, 4, frame)  # the chart fades in on click 1
    del chart

    s = add(prs, "Title and Content", title="Growth conditions",
            p1=["Long days: 16 h light, 8 h dark", "Day temperature 22 °C in both chambers",
                "Night temperature 12 °C or 22 °C"])
    body = next(sh for sh in s.placeholders if sh.placeholder_format.idx == 1)
    graft(s, 1, body)  # three bullets, one per click
    if flawed:
        # An animated label pushed past the right edge: the fix is to move it, not to re-create it.
        label = s.shapes.add_textbox(Inches(11.6), Inches(5.6), Inches(3.4), Inches(0.6))
        label.name = "Chamber label"
        label.text_frame.text = "Chambers 3 and 4, building B"
        # A callout in the theme's own shape style (white on the accent): check_deck notes it, no more.
        note = s.shapes.add_shape(MSO_SHAPE.ROUNDED_RECTANGLE, Inches(8.6), Inches(2.0), Inches(3.6), Inches(1.0))
        note.name = "Callout"
        note.text_frame.text = "Same light in both"
    return prs


SVG = """<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="576pt" height="360pt" viewBox="0 0 576 360" version="1.1">
 <rect width="576" height="360" fill="#ffffff"/>
 <g font-family="Arial, Helvetica, sans-serif" font-size="13" fill="#222222">
  <line x1="70" y1="300" x2="540" y2="300" stroke="#222222" stroke-width="1.2"/>
  <line x1="70" y1="40" x2="70" y2="300" stroke="#222222" stroke-width="1.2"/>
  <g stroke="#222222" stroke-width="1">
   <line x1="65" y1="300" x2="70" y2="300"/><line x1="65" y1="235" x2="70" y2="235"/>
   <line x1="65" y1="170" x2="70" y2="170"/><line x1="65" y1="105" x2="70" y2="105"/>
   <line x1="65" y1="40" x2="70" y2="40"/>
  </g>
  <text x="58" y="304" text-anchor="end">0</text><text x="58" y="239" text-anchor="end">5</text>
  <text x="58" y="174" text-anchor="end">10</text><text x="58" y="109" text-anchor="end">15</text>
  <text x="58" y="44" text-anchor="end">20</text>
  <rect x="110" y="143" width="70" height="157" fill="#1f4e79"/>
  <rect x="190" y="87" width="70" height="213" fill="#c0504d"/>
  <rect x="330" y="147" width="70" height="153" fill="#1f4e79"/>
  <rect x="410" y="144" width="70" height="156" fill="#c0504d"/>
  <g stroke="#222222" stroke-width="1.2">
   <line x1="145" y1="133" x2="145" y2="153"/><line x1="225" y1="75" x2="225" y2="99"/>
   <line x1="365" y1="138" x2="365" y2="156"/><line x1="445" y1="134" x2="445" y2="154"/>
  </g>
  <text x="185" y="322" text-anchor="middle">Col-0</text>
  <text x="405" y="322" text-anchor="middle">flc-3</text>
  <text x="305" y="348" text-anchor="middle" font-size="14">Genotype</text>
  <text transform="translate(22 170) rotate(-90)" text-anchor="middle" font-size="14">Rosette leaves at bolting</text>
  <rect x="430" y="44" width="14" height="14" fill="#1f4e79"/><text x="450" y="56">22 °C nights</text>
  <rect x="430" y="66" width="14" height="14" fill="#c0504d"/><text x="450" y="78">12 °C nights</text>
 </g>
</svg>
"""

if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    only = set(sys.argv[1:])
    made = {
        "flowering.pptx": lambda p: talk(False).save(p),
        "flowering-flawed.pptx": lambda p: talk(True).save(p),
        "flowering-plot.pptx": lambda p: plot_talk().save(p),
        "figure.svg": lambda p: p.write_text(SVG, encoding="utf-8"),
        "pathway.svg": lambda p: p.write_text(PATHWAY, encoding="utf-8"),
    }
    for name, make in made.items():
        if not only or name in only:
            make(OUT / name)
            print("wrote", name)
