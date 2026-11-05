"""Fixture decks for the plugin's native tests: `flawed.pptx` carries one of
each problem the checker should find. Rebuild with
`.venv/bin/python tests/make_decks.py`, then render the PDF the tests read:
`soffice --headless --convert-to pdf --outdir tests/decks tests/decks/flawed.pptx`."""
from pathlib import Path

from pptx import Presentation
from pptx.dml.color import RGBColor
from pptx.util import Inches, Pt

out = Path(__file__).parent / "decks"
prs = Presentation()
prs.slide_width, prs.slide_height = Inches(13.333), Inches(7.5)
title_only, content = prs.slide_layouts[5], prs.slide_layouts[1]

# 1: a body that overflows its placeholder.
s = prs.slides.add_slide(content)
s.shapes.title.text = "Quarterly results"
body = s.placeholders[1]
body.left, body.top, body.width, body.height = Inches(0.6), Inches(1.8), Inches(9), Inches(1.2)
body.text_frame.text = "Revenue grew in every region this quarter, led by the north"
for line in [
    "Costs fell as the new supplier contracts took effect in March",
    "Hiring stayed flat while output per person rose by a fifth",
    "Churn fell to its lowest level since the product launched",
    "The board approved the plan to open two new offices next year",
]:
    body.text_frame.add_paragraph().text = line

# 2: a shape off the slide, low-contrast text, a font nobody has, tiny type.
s = prs.slides.add_slide(title_only)
s.shapes.title.text = "Details"
box = s.shapes.add_textbox(Inches(11.5), Inches(2), Inches(3), Inches(1))
box.text_frame.text = "Off the edge"
pale = s.shapes.add_textbox(Inches(1), Inches(3), Inches(6), Inches(1))
run = pale.text_frame.paragraphs[0].add_run()
run.text = "Pale grey text on white"
run.font.color.rgb = RGBColor(0xC8, 0xC8, 0xC8)
run.font.size = Pt(10)
run.font.name = "Inter"

# 3: an empty body placeholder left from the layout.
s = prs.slides.add_slide(content)
s.shapes.title.text = "Next steps"

prs.save(out / "flawed.pptx")
print("wrote", out / "flawed.pptx")
