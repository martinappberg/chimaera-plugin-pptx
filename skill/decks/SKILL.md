---
name: decks
description: Make or edit PowerPoint decks (.pptx) that look designed, not default. Use whenever you create a presentation, slide deck or slides as a .pptx file, add or change slides in an existing deck, put a chart in a deck, or turn notes, a report or results into slides. Starts from a curated theme (Clarity, Ink, Folio, Lab), fills its layouts by placeholder, uses native charts, and renders the slides to check them.
---

# Decks

Good decks come from a theme's layouts, not from text boxes placed on blank slides. Build every slide from a named layout, fill its placeholders, and look at the result after each change.

## Inside Chimaera

When the PowerPoint plugin is on, prefer its tools:

- `deck_themes` lists the themes and gives each template's path. Start from one.
- `render_slides` turns slides into pictures you can see. Use it after every change.
- `check_deck` reports overflowing text, shapes off the slide, missing fonts, low contrast, inconsistent type and crowded slides. Fix the cause of each problem.
- `deck_guide` has this checklist and the recipe.

## Elsewhere

The four themes are bundled in `themes/` next to this file: `clarity.pptx`, `ink.pptx`, `folio.pptx`, `lab.pptx`. To see slides, render with LibreOffice if it is installed:

```sh
soffice --headless --convert-to pdf --outdir out deck.pptx
pdftoppm -png -r 60 out/deck.pdf out/slide     # then look at every out/slide-*.png
```

If neither is available, say so: you have not seen the slides.

## Pick a theme

| Theme | Look | Fonts | For |
|---|---|---|---|
| Clarity | White, one cobalt accent, generous margins | Arial | Updates, proposals |
| Ink | Near-black, warm white type, one amber accent | Arial | Talks, keynotes |
| Folio | Warm paper, serif headlines, thin rules | Georgia / Arial | Narrative, reviews |
| Lab | Light grey, figure-first, numbered captions | Calibri | Research talks, lab meetings |

If the user already has a deck or template, use theirs: `open_theme("their.pptx")` works on any deck.

## The layouts

Every theme has the same eleven layouts with the same placeholder `idx`:

| Layout | Placeholders (idx) |
|---|---|
| Title | 0 title, 1 subtitle |
| Section | 0 title, 1 short kicker ("Part 2") |
| Title and Content | 0 title, 1 body |
| Two Content | 0 title, 1 left body, 2 right body |
| Comparison | 0 title, 1 left heading, 2 left body, 3 right heading, 4 right body |
| Title Only | 0 title (your own content below) |
| Statement | 0 one big sentence, 1 attribution or kicker |
| Big Number | 0 the number, 1 what it means |
| Figure | 0 title, 1 figure (chart or picture), 2 caption |
| Figure and Notes | 0 title, 1 figure (left, ~60%), 2 notes (right) |
| Closing | 0 title, 1 body |

`python scripts/deck.py layouts <theme>` prints the table for any deck.

## The recipe (python-pptx)

```python
import sys; sys.path.insert(0, "<this skill>/scripts")
from deck import open_theme, add, add_chart, add_picture

prs = open_theme("clarity")              # a bundled theme, or a path; sample slides removed
add(prs, "Title", title="Checkout, simplified", p1="Q3 results  ·  Payments team")
add(prs, "Title and Content", title="Conversion rose four points after the redesign",
    p1=["Time to pay fell from 94 to 51 seconds",
        ("Mobile gained most: +6.1 points", 1)],          # (text, level)
    notes="Detail for the speaker goes here.")
s = add(prs, "Figure", title="Conversion climbed every month after launch",
        p2="Figure 1. Checkout conversion by device, January to September.")
add_chart(s, 1, "line", ["Jan", "Feb", "Mar"], {"Mobile": [38, 41, 44], "Desktop": [52, 53, 54]})
s = add(prs, "Figure and Notes", title="The new warehouse covers the north", p2=["80% of orders within 200 km"])
add_picture(s, 1, "map.png")             # fitted inside the box, aspect ratio kept
prs.save("deck.pptx")
```

- `add` fills placeholders by idx (`title=` is idx 0, `p1=` idx 1, ...). A value is a string or a list of bullets; a bullet may be `(text, level)`. Unfilled text placeholders are removed, so nothing shows "Click to add". It copies the slide number.
- `add_chart(slide, idx, type, categories, series)`: `column`, `bar`, `stacked_column`, `stacked_bar`, `line`, `area`, `pie`, `doughnut`, `scatter` (series of `(x, y)` pairs). Options: `number_format='0"%"'`, `labels=True`, `legend=False`. It returns the python-pptx chart for further tweaks (axis range, axis titles).
- Node: `themes/<theme>.json` describes each theme for pptxgenjs (`defineSlideMaster` per layout, colours, fonts). The same rules apply.

## The checklist

1. **Start from a theme.** Every slide from a named layout; fill placeholders by idx. Never a blank slide with free text boxes. Never set fonts, sizes or colours on runs: the theme owns them. Title Only is the one place for your own shapes, and they use theme colours.
2. **Hierarchy.** One headline per slide that states the point ("Revenue doubled in Q3", not "Q3 revenue"). The takeaway first. At most one level of sub-bullets.
3. **Type.** The theme's two fonts only. Nothing under 14 pt (slide numbers excepted). If text does not fit, cut words or split the slide; never shrink the type.
4. **Contrast.** Theme colours on theme backgrounds. Never text over a busy photo without a solid scrim behind it.
5. **One idea per slide.** At most about six bullets or 60 words. Split rather than shrink; move detail to speaker notes.
6. **Charts are charts.** Use native charts from the data (`add_chart`), in the theme's accents, so they stay editable and match. A picture only for a figure that already exists (a micrograph, a map, a screenshot). Let the title say what the chart shows; label axes and units; one message per chart.
7. **Captions.** Figures get a caption that says what is shown and how it was measured; in Lab, number them ("Figure 1.").
8. **Look.** Render after every change and look at every slide: nothing overflowing or clipped, edges aligned, nothing crowded. With the plugin, run `check_deck` and fix each problem at its cause (shorter text, another layout).

## Common fixes

- Title wraps to three lines: shorten it to the claim.
- Too many bullets: split into two slides, or use Two Content.
- A number is the point: use Big Number.
- A quote or a recommendation: use Statement.
- Comparing two options: use Comparison, with parallel bullets on each side.
- A process or timeline: Title Only plus a few theme-coloured shapes, or bullets.
