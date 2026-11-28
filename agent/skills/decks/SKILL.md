---
name: decks
description: Make or edit PowerPoint decks (.pptx) that look professional and normal. Use whenever you create a presentation, slide deck or slides as a .pptx file, add or change slides in an existing deck, put a chart or table in a deck, or turn notes, a paper, a report or results into slides. Uses the theme or template the user names or describes (or a curated one such as Academic, Journal, Classic, Editorial, Business, Minimal, Dark or Contrast), fills its layouts by placeholder, uses native charts, and renders the slides to check them.
---

# Decks

Good decks come from a theme's layouts, not from text boxes placed on blank slides. Build every slide from a named layout, fill its placeholders, and look at the result after each change.

## Inside Chimaera

When the PowerPoint plugin is on, prefer its tools:

- `deck_read` reads an existing deck precisely: every slide by its id, titles, layouts, notes, transitions and animation timelines, and for chosen slides (`slides: "3"` or `"id:257"`) every shape by `#id` with its box, text and when it appears. Call it before changing an existing deck, and address slides and shapes by the ids it prints.
- `deck_themes` says which theme or template the user set for the workspace, lists the themes, and gives each template's path and the helpers' paths. Start there for a new deck.
- `render_slides` turns slides into pictures you can see. Use it after every change. For a slide with builds, `render_slides {path, builds: "3"}` (or `"id:257"`) shows each state click by click (before click 1, after click 1, …), with what emphasis holds after each click (a grow at its size, a spin at its turn, transparency and colours stay until the slide is left): after changing animation or a slide with builds, call it and look at every state. Timeline lines starting "=" are derived: what emphasis holds once that click has played. A "Not shown:" line names what a picture draws differently from PowerPoint in a way that matters (a held colour not drawn, text at another size, emphasis no picture shows); the rest is as PowerPoint shows it after that click.
- `check_deck` reports overflowing text, shapes off the slide, missing fonts, low contrast, inconsistent type and crowded slides. Fix the cause of each problem; a note that calls something the theme's look (white text on the theme's own shape style, say) asks for no change unless the person wants one.
- `deck_guide` has this checklist and the recipe.

When an answer from these tools starts with "Changed since your last look (… ago), by you or someone else", any of those changes you did not make yourself are the person's edits (in PowerPoint or elsewhere): keep them and build on them.

## Changing an existing deck

Change a deck someone already has in place, never by regenerating it:

```python
from pptx import Presentation
prs = Presentation("deck.pptx")
slide = prs.slides[2]                          # or find it by slide.slide_id (deck_read's id)
shape = next(s for s in slide.shapes if s.shape_id == 5)   # deck_read's #5
shape.text_frame.paragraphs[0].runs[0].text = "Warm days delay flowering"
prs.save("deck.pptx")
```

- Change only what was asked; keep every other slide, shape, note and setting as it is. A deck rebuilt from a script loses everything the person did in PowerPoint.
- python-pptx has no API for animations or transitions, and keeps them as they are if you leave them alone. Don't touch `p:timing`, and don't delete and re-create an animated shape (its effects point at its id): change its text or box instead. If animation should change, say you can't do that yet and what to change in PowerPoint's Animation Pane.

## Elsewhere

The eight themes are bundled in `themes/` next to this file (`academic.pptx`, `journal.pptx`, ...). To see slides, render with LibreOffice if it is installed:

```sh
soffice --headless --convert-to pdf --outdir out deck.pptx
pdftoppm -png -r 60 out/deck.pdf out/slide     # then look at every out/slide-*.png
```

If neither is available, say so: you have not seen the slides.

## Choose the look

1. **The user's words come first.** A theme they name; their own template or a deck whose look they want (`open_theme("their.potx")` opens any `.pptx` or `.potx`; `python scripts/deck.py layouts their.potx` lists its layouts and placeholder idx); or a look they describe, which `scripts/themekit.py make` turns into a theme (below).
2. **Otherwise pick by purpose:**

| Theme | For | Look |
|---|---|---|
| Academic | Research talks to a mixed audience: conferences, seminars, defences | White, a navy title slide and dividers, bold navy titles over a blue rule |
| Journal | Results talks where each slide is one figure and its claim: lab meetings, journal clubs, committee meetings | White, a slim bold claim at the top, the figure down to the edge |
| Classic | Reports, reviews, and humanities, law and policy talks, where the argument is in words | White, centred serif title slides between ruled lines, a burgundy accent |
| Editorial | Talks that tell a story to a general audience: public lectures, teaching, outreach | Warm paper, serif throughout, a terracotta accent, quotations set large |
| Business | Business updates, proposals and reviews: numbers, options and a decision | White, a blue marker beside each title, blue title and section slides |
| Minimal | Talks with one idea per slide: keynotes, pitches, lightning talks | White, very large black type, one red mark |
| Dark | Keynotes and talks in large, dim rooms, on a bright screen | Charcoal, white type, a light-blue accent |
| Contrast | A weak projector, a bright room or a shared screen, and viewers with low vision | Black on white, no greys, heavy rules, large bold type |

Fonts are Arial and Times New Roman only: every PowerPoint has them, and LibreOffice draws them with fonts of the same widths, so a picture made on any host breaks lines where PowerPoint does.

3. **Not clear?** Ask one short question (a talk or a document? for whom?).

### A look in the user's words

`themekit.py make` starts from the closest curated theme and changes what the user asked for, keeping every layout and placeholder idx:

```sh
python scripts/themekit.py make --name Forest --base classic \
    --background "#F7F5EF" --accent "#1E5631" --title-size 36 --cover color \
    --out forest.pptx --sample forest-sample.pptx
```

Options: `--accent`, `--title-color`, `--text-color`, `--background` (a dark one makes a dark theme), `--heading-font`, `--body-font`, `--title-size` (20–48), `--body-size` (16–32), `--title-bold yes|no`, `--title-rule yes|no`, `--cover plain|color`, `--bullets '•,–'`, `--chart-colors`, `--logo logo.png`. Translate the user's words: named colours to hex, "big titles" to 36 or more, "minimal" to `--title-rule no --cover plain`, "our brand" to the colours, font and logo they give (ask for them if missing). It adjusts colours too light to read and prints a note; tell the user. Render the sample, show it, then build the deck with `open_theme("forest.pptx")`.

## The layouts

Every curated theme, and every theme made with themekit, has the same layouts by name with the same placeholder `idx`, so a script written for one theme works on any other. Where each placeholder sits and how it looks is the theme's own.

| Layout | Placeholders (idx) | Use it for |
|---|---|---|
| Title | 0 title, 1 presenters, affiliation, venue, date (one per line) | The first slide |
| Section | 0 title, 1 optional label ("Part 2") | A divider between parts of a long talk |
| Title and Content | 0 title, 1 body | A point and its bullets |
| Two Content | 0 title, 1 left body, 2 right body | Two lists side by side |
| Comparison | 0 title, 1 left heading, 2 left body, 3 right heading, 4 right body | Two options or models, parallel bullets |
| Title Only | 0 title | Your own content below (a table with `add_table`) |
| Figure | 0 title, 1 figure (chart or picture), 2 caption | One figure: the default for a result |
| Figure and Text | 0 title, 1 figure (left, ~60%), 2 bullets (right) | A figure that needs a few explaining bullets |
| Two Figures | 0 title, 1 left figure, 2 left caption, 3 right figure, 4 right caption | Two related plots |
| References | 0 title, 1 references, one per paragraph | The full citations |
| Closing | 0 title, 1 acknowledgements, contact, next steps | The last slide, or the decision asked for |
| Statement | 0 the sentence (a question, claim or quotation), 1 optional source or context | One sentence that carries a slide; use sparingly |
| Big Number | 0 title, 1 the number ("11 days"), 2 what it measures | One number the talk turns on |
| Key Numbers | 0 title, 1/3/5 numbers, 2/4/6 what each measures | Two or three headline figures |
| Picture | 0 title, 1 picture (edge to edge), 2 optional caption | A photograph or micrograph: `add_picture(s, 1, path, fit="cover")` |
| Three Columns | 0 title, 1/3/5 headings, 2/4/6 a short paragraph each | Three parallel items |
| Agenda | 0 title, 1 items, one per paragraph (numbered by the layout) | The outline, six items at most |
| Timeline | 0 title, 1 steps (`add_steps`), 2 optional note | Three to five steps or dates in order |
| Table | 0 title, 1 table (`add_table(s, rows, idx=1)`), 2 optional note or source | A table with a line under it |
| Figure and Takeaways | 0 title, 1 figure, 2 caption, 3 two or three takeaways | A figure and what to conclude from it |
| Appendix | 0 title, 1 optional label ("Backup") | The divider before backup slides |

Content slides carry a footer (presenter · venue or date) and the slide number. Each placeholder is sized for what it is for: a heading, label or number holds a few words. `add` says on stderr when a text is too long for its placeholder; shorten it or use the body placeholder or another layout.

## The recipe (python-pptx)

```python
import sys; sys.path.insert(0, "<this skill>/scripts")
from deck import open_theme, add, add_chart, add_picture, add_table, add_steps

prs = open_theme("academic", footer="A. Researcher  ·  Annual Meeting 2026")  # or a path to a template
add(prs, "Title", title="Night temperature sets flowering time",
    p1=["A. Researcher, B. Colleague", "Department of Plant Biology  ·  Annual Meeting 2026"])
add(prs, "Title and Content", title="Plants with cool nights flowered 11 days later",
    p1=["Same day length and day temperature in both chambers",
        ("n = 96 plants per condition", 1)],          # (text, level)
    notes="Detail for the speaker goes here.")
s = add(prs, "Figure", title="The colder the night, the later the flowering",
        p2="Figure 1. Days to bolting against night temperature.")
add_chart(s, 1, "scatter", None, {"Col-0": [(10, 44.5), (16, 37.4), (22, 31.2)]},
          x_title="Night temperature (°C)", y_title="Days to bolting")
s = add(prs, "Two Figures", title="Leaf number and bolting time agree",
        p2="Figure 2. Rosette leaves.", p4="Figure 3. Days to bolting.")
add_chart(s, 1, "column", ["Col-0", "flc-3"], {"22 °C": [12.1, 11.8], "12 °C": [16.4, 12.0]})
add_picture(s, 3, "bolting.png")            # fitted inside the box, aspect ratio kept
s = add(prs, "Table", title="Growth conditions", p2="All chambers: 16 h light.")
add_table(s, [["Condition", "Day / night", "Plants"], ["Warm", "22 / 22 °C", "96"], ["Cool", "22 / 12 °C", "96"]], idx=1)
add(prs, "Big Number", title="Ten degrees of night cooling cost eleven days",
    p1="11 days", p2="later flowering at 12 °C nights than at 22 °C")
s = add(prs, "Timeline", title="The experiment ran for eight weeks")
add_steps(s, 1, [("Week 0", "Sow"), ("Week 2", "Move to chambers"), ("Week 8", "Score bolting")])
add(prs, "References", title="References", p1=["Michaels SD, Amasino RM. Plant Cell. 1999;11:949–956."])
prs.save("deck.pptx")
```

- `add` fills placeholders by idx (`title=` is idx 0, `p1=` idx 1, ...). A value is a string or a list of bullets; a bullet may be `(text, level)`. Unfilled text placeholders are removed, so nothing shows "Click to add". It copies the slide number and the footer. A text too long for its placeholder is reported on stderr (and in `deck.WARNINGS`) and set to run downward, pushing what is below it, so you see it and `check_deck` measures it: fix it by shortening.
- `add_chart(slide, idx, type, categories, series)`: `column`, `bar`, `stacked_column`, `stacked_bar`, `line`, `area`, `pie`, `doughnut`, `scatter` (series of `(x, y)` pairs). Options: `x_title=`, `y_title=` (what each axis measures, with its unit), `number_format='0"%"'`, `labels=True` (not for scatter), `legend=False`. Colours, type sizes, gridlines and legend come from the theme. It returns the python-pptx chart for further tweaks (axis range).
- `add_picture(slide, idx, path, fit="contain")`: the whole picture in the box; `fit="cover"` fills the box and crops evenly (the Picture layout).
- `add_table(slide, rows, widths=None, idx=None)`: a short table in the theme's style, columns of numbers flush right. `idx=1` on the Table layout; without `idx`, under the title of a Title Only slide.
- `add_steps(slide, idx, [(label, text), ...])`: three to five steps in a row on the Timeline layout.
- Node: `themes/<theme>.json` describes each curated theme for pptxgenjs (`defineSlideMaster` per layout, colours, fonts). The same rules apply.

## The checklist

1. **Start from the theme.** Every slide from a named layout; fill placeholders by idx. Never a blank slide with free text boxes. Never set fonts, sizes or colours on runs: the theme owns them.
2. **Titles say what the slide shows**, in a line or two. The content carries the talk: figures, results, methods, tables. Statement and Big Number are for the one or two moments a talk turns on, not a way to fill slides.
3. **Type.** The theme's fonts only. Nothing under 14 pt (footer and slide numbers excepted). If text does not fit, cut words or split the slide; never shrink the type.
4. **Contrast.** Theme colours on theme backgrounds. Never text over a busy photo without a solid band behind it.
5. **One topic per slide.** At most about six bullets or 40 words. Split rather than shrink; move detail to speaker notes.
6. **Figures.** Native charts from the data (`add_chart`), in the theme's colours, with a caption that says what is shown and how it was measured. A picture only for a figure that already exists (a plot from analysis code, a micrograph, a map). Label axes and units.
7. **Citations.** Short form on the slide (Author et al., 2024); the full list on a References slide.
8. **Look.** Render after every change and look at every slide: nothing overflowing or clipped, edges aligned, nothing crowded. With the plugin, run `check_deck` and fix each problem at its cause (shorter text, another layout).

## Common fixes

- Title wraps to three lines: shorten it.
- Too many bullets: split into two slides, or use Two Content.
- Two related plots: Two Figures. A plot and its explanation: Figure and Text.
- Numbers in a grid: Table with `add_table(s, rows, idx=1)`, or a chart if the trend is the point.
- Two or three headline figures: Key Numbers. Steps or dates in order: Timeline. Three parallel items: Three Columns.
- A text too long for a heading, label or number (deck.py warns): it belongs in the body, or needs fewer words.
- Comparing two options or models: Comparison, with parallel bullets on each side.
