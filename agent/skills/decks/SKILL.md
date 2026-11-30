---
name: decks
description: Read, check, make or change PowerPoint decks (.pptx) so they look professional and a person's own edits survive. In a Chimaera workspace with the PowerPoint plugin, use this skill INSTEAD of a generic pptx or presentations skill for anything that touches a .pptx - reading what a deck or its animation does, reviewing or fixing a deck, creating a presentation, slide deck or slides, adding or changing slides in an existing deck, putting a chart, table, plot, SVG or schematic on a slide, or turning notes, a paper, a report or results into slides. It works through the plugin's tools (deck_read, render_slides, check_deck, deck_themes, deck_guide), changes existing decks in place, builds new ones from the layouts of the user's template or a curated theme (Academic, Journal, Classic, Editorial, Business, Minimal, Dark, Contrast) with native charts, and renders the slides to check them.
---

# Decks

Good decks come from a theme's layouts, not from text boxes placed on blank slides. A deck that already exists is changed in place, never rebuilt: the person edits it in PowerPoint between your turns, and their edits must survive.

## Inside Chimaera

When the PowerPoint plugin is on (you have `deck_read`, `deck_edit`, `render_slides`, `check_deck`, `deck_themes` and `deck_guide`, as `mcp__chimaera__…`; load them by name if they are deferred), call `deck_guide` first. It is the current version of this guidance, written by the plugin you are running; this file may be older. Use the plugin's tools instead of a generic pptx skill, unzipping the file, or rendering it yourself:

| To | Use | Not |
|---|---|---|
| Read a deck | `deck_read {path}`: every slide by its id, titles, layouts, notes, transitions, the animation click by click; `slides: "3"` or `"id:257"` adds each shape by `#id` with its box and text, and each text's paragraphs with their bullets, level, alignment, size, bold and colour | unzip, a text dump, python-pptx just to look |
| See a deck, slide by slide and click by click | `render_slides {path}`; `slides: "3"` at full size; `builds: "3"` or `"id:262"` one picture per click, with what emphasis holds. Look at the pictures | your own `soffice` run; a helper deck, a copy of the deck or a preview folder in the workspace |
| Check a deck | `check_deck {path}` (the same list is under `render_slides`' pictures) | guessing from the XML |
| Change a deck that exists | `deck_edit {path, ops}` (below), after `deck_read` | python-pptx (it cannot touch animation, refuses SVG, and can write over a deck open in PowerPoint), rebuilding the deck, or editing an unpacked copy |
| Make a new deck | `deck_themes`, then the recipe below | pptxgenjs, blank slides with text boxes |
| Find and place an icon | `deck_icons {query}` (a numbered picture of the matches from the installed icon packs), then `deck_edit`'s `add_icon` | an emoji, a picture from the web, drawing it from rectangles |
| Add or change animation | `deck_edit`: `add_effect`, `set_timeline`, `remove_effect`, `set_transition`, `morph_from`, in the timeline text `deck_read` prints | writing `p:timing` yourself |

- What `check_deck` lists "to fix" is to fix, at its cause (shorter text, another layout). What it lists under "Notes" is for you to know: change nothing for a note unless the person asks.
- When an answer from these tools starts with "Changed since your last look (… ago), by you or someone else", any of those changes you did not make yourself are the person's edits (in PowerPoint or elsewhere): keep them, build on them, and tell the person in a line that you saw them. Call `deck_read` again before each new change.
- Several agents may write one deck at the same time (subagents, or several chats). No change is lost and no lock of your own is needed: `deck_edit` takes the calls in turn and applies each to the file as it is then, and every agent may read, check and render at any time. The way to fan out: one agent lays out every slide first, alone (each from its layout, in the talk's order, title only, hidden ones hidden), and gives each agent the ids of its slides; each agent then fills its own slides by id, renders them by id (`render_slides {path, slides: "id:261"}`) and adds, moves or deletes nothing; order, deletes, shared slides and any script that saves the deck are the leading agent's, when the others are done, and so is the end check (`deck_read`, `check_deck`, `render_slides` of the whole deck against the plan). "Changed since your last look … by other agents working on this deck" is their work: nothing to do. `deck_guide` has the rest under SEVERAL AGENTS ON ONE DECK.
- Never make a helper deck, a copy of the deck or a preview folder in the workspace to look at something or to try something: `dry_run`, `render_slides` and `builds` are for that. The workspace is the person's.
- After `render_slides` the pictures are in the tool's answer for you to look at; image links to the plugin's picture files are not drawn in the chat.
- To show the person a slide: `render_slides` (with `builds` too) is how you look; to show the person, write a reference to the deck itself in your reply, and the chat draws that state live from the real file. Neither needs a helper copy of the deck or a picture file in the workspace. `![caption](talks/deck.pptx#slide=3)` draws slide 3 (its place) with everything on it; `![caption](talks/deck.pptx#slide=id:257)` draws the slide whose id is 257 wherever it stands now (prefer ids: `deck_read` prints them). Add `&click=2` for that slide after two clicks, `&click=0` for it as it opens; a click past the last shows the last. The path is the deck's, workspace-relative, in `<…>` inside the link when it has spaces or parentheses. The same reference as a plain path in prose (`talks/deck.pptx#slide=3&click=2`) is a link whose hover shows that state. `render_slides` and `deck_edit` end their answers with these references ready to copy. To show a build click by click, one embed per line with nothing else in that paragraph (they draw as a strip, three across); for a slide with three clicks:

  ```markdown
  ![slide 257 before click 1](talks/deck.pptx#slide=id:257&click=0)
  ![slide 257 after click 1](talks/deck.pptx#slide=id:257&click=1)
  ![slide 257 after click 2](talks/deck.pptx#slide=id:257&click=2)
  ![slide 257 after click 3](talks/deck.pptx#slide=id:257&click=3)
  ```

  A Chimaera older than 0.79 shows a link that opens the deck.
- Timeline lines starting "=" are derived: what emphasis holds once that click has played. A "Not shown:" line under build pictures names what a picture draws differently from PowerPoint in a way that matters.

## Other deck skills, and when they are the right one

- **A generic pptx skill** (Anthropic's `pptx`, OpenAI's `presentations`), pptxgenjs, or unpack, edit XML, zip again: not where the PowerPoint plugin is on. An unpacked copy is out of date the moment the person saves from PowerPoint, and zipping it back overwrites their edits.
- **science-presentation** builds a research talk from a `build.py` with its own kit. Use it when the person names it, or when the deck was built by it (a `build.py` and `<name>.text.txt` beside the deck). Such a deck belongs to its script: change `build.py` and build again. Change it in place instead when its build refuses because the deck was edited by hand, or when the person asks for one small change to the file, and tell them the script no longer matches. Either way look at the result with `render_slides` and `check_deck`.
- **schematic-figure** (it ships beside this skill; it needs Node.js 22 or later and Chrome, Edge or Chromium, and cannot draw without them) draws a schematic as SVG, PDF and PNG. Use it to draw, in a folder of the workspace (`figures/<name>/`), never in `/tmp`: the person needs the figure's source beside the deck to revise it. It does not place a figure in a deck: its `svg2pptx.py` writes a new deck, so never point it at a deck that exists. Put the figure on the slide yourself (Figures, below) and tell the person where the source is. When the person names this skill, or you started it, its engine draws, a quick draft or three boxes too: write `figure/figure.js`, run its `render.mjs` and its gate (`check.mjs`), and place the SVG that wrote; an SVG you type yourself is not that skill's figure. When its parts will be animated or edited in PowerPoint, write `figure.js` for that: each thing in a group with a name (`const box = L.group(panel, {part: "flowering"})`, then draw into `box`), rendered with `--transparent` (no white page under the figure), flat fills and linear gradients only (a shaded oval, a blur, a blend mode or a soft mask keep the figure a picture).
- **Manimble** is a code-first deck format of its own. Only when the person asks for it; never pass a .pptx through it and back (its import drops animation and charts).

## Changing an existing deck

### With the plugin: `deck_edit`

Read the deck first (`deck_read`; `deck_edit` refuses a deck you have not read), then send small operations addressed by its ids. Each one changes only what it names in the file itself, so the person opens the same file in PowerPoint and goes on:

```json
{"path": "deck.pptx", "ops": [
  {"op": "set_text", "shape": "258/2", "text": "Warm days delay flowering"},
  {"op": "set_text", "shape": "258/3", "para": 4, "insert": true, "text": "A fourth bullet"},
  {"op": "format_text", "shape": "258/3", "paras": "1-4", "bullets": "•"},
  {"op": "format_text", "shape": "258/4", "text": "Contact us", "link": {"mail": "lab@example.org", "subject": "Data request"}},
  {"op": "add_slide", "layout": "Title and Content", "after": 258, "title": "What we do next", "body": ["One", "Two"]},
  {"op": "add_picture", "slide": "@2", "file": "figs/fit.svg", "box": {"x": 6.2, "y": 1.6, "w": 6, "h": 4.5}},
  {"op": "set_timeline", "slide": 258, "timeline": "1 click: fade-in #3 ¶1\n2 click: fade-in #3 ¶2"},
  {"op": "morph_from", "slide": 259, "duration": 1.5}
]}
```

- A slide is its id; a shape is `"<slide id>/<shape id>"`; `"@2"` is what operation 2 of the same call made. Boxes are inches. The tool's description lists every operation.
- Formatting is `format_text` (bullets `"•"`, `"–"`, `"number"`, `"none"`, `"layout"`; level, align, bold, italic, underline, size, color; `text` picks words inside a paragraph; `link`: a web address, a mail link `{"mail", "subject"?, …}` or `"none"`, and `set_link` for a whole shape); it leaves every word alone. A paragraph object given to `set_text`, `add_text` or `add_slide` takes the same properties; given beside `set_text`'s `text` they are every paragraph's it writes. A key an operation does not take is refused, never ignored. Never type a "• " into the text to make a bullet.
- To add a bullet or a line: `set_text` with `para` and `insert: true` (`para` = the count + 1 appends). Never retype a whole shape to add one line: it rewrites paragraphs the person may have just changed.
- A slide for new content is `add_slide` from a layout; a deck with only a Blank layout gets `add_slide "Blank"` and `add_text` with real bullets, or `duplicate_slide` with `keep_animation: false` and its text replaced. Never a duplicate that brings the source's animation along unasked.
- Animation is written in the timeline text `deck_read` prints (one effect per paragraph, `¶1`, `¶2`, for bullets one per click). A `keep` line is an effect this tool does not write: leave it and it stays as PowerPoint made it. `morph_from` copies a slide with a Morph transition; then move and resize shapes on the copy freely; to reword a shape or change its picture across the Morph, list it in `pair` (or give both the same `!!` name with `rename`).
- A plot drawn again: `replace_picture`, so it keeps its place, size and animation; across a Morph the new image pairs only by a `!!` name on both slides (`rename`). An SVG goes in as a real vector picture (`add_picture`), or as native, editable shapes whose parts you can animate (`add_picture` with `"as": "shapes"`: a schematic or diagram; it stays a picture, and says why, when shapes would lose something visible). An icon: `add_icon` with the reference `deck_icons` lists.
- The person's edits stand: an operation whose target they changed since your last look is left out and named; look at what is there now and decide with them. While PowerPoint has the deck open your changes are queued and apply when it closes: say so, don't send them again, and don't reach around the queue with python-pptx.
- `dry_run: true` shows what would change. To take an edit back, send the Undo line its answer gave you (`undo: true` with its `edit`): it works while that edit is still the deck's last one.
- Many changes a script worked out (new titles from a table, the same fix on 40 slides, 60 labels) go in one call from a file: `{"path": "deck.pptx", "ops_file": "plan/labels.json"}`. A file of operations is many `deck_edit` changes sent as one call, written by a script instead of typed: the operations `ops` takes, as a JSON list, or `{"planned": "<sha256 of the deck file the script read>", "ops": [...]}`. Send it with `dry_run: true` first when the plan is new, then for real, then render and look. Give `planned`, computed from the same bytes the script read the ids from (a version the plugin no longer knows is refused whole); without it a file not older than the deck is judged as typed operations are, an older one is refused. A file already applied to the deck is refused (the script run again writes a new plan, which is applied), `create` is not taken from a file, and one call may change only so much of a deck: past that it is refused, saying how many operations fit. Not for three changes: type those in `ops`.
- The one job left for python-pptx on such a deck is a native chart: open the file itself, add the chart, save under the same name, nothing else in that script, and not while PowerPoint has the deck open.

### Without the plugin: python-pptx, in place

Read it first, then change the file itself in one script, and save under the same name:

```python
from pptx import Presentation
import sys; sys.path.insert(0, "<this skill>/scripts")     # inside Chimaera: the path deck_guide prints
from deck import add, slide_by_id, shape_by_id

prs = Presentation("deck.pptx")
s = slide_by_id(prs, 258)                                   # deck_read's "slide 258"
shape_by_id(s, 2).text_frame.paragraphs[0].runs[0].text = "Warm days delay flowering"
shape_by_id(s, 3).text_frame.add_paragraph().text = "One more bullet, same look"
add(prs, "Title and Content", after=s, title="What we do next", p1=["One", "Two"])   # a new slide right behind s
prs.save("deck.pptx")
```

- Change only what was asked; keep every other slide, shape, note and setting as it is. Don't reorder slides, reword text or restyle a chart along the way: say what else you noticed and let the person decide.
- Never rebuild a deck from a script, and never work on a copy you unpacked earlier: everything the person did in PowerPoint since would be lost.
- A slide's id stays when slides move; its position doesn't, and `slide3.xml` inside the file is not "slide 3". Address slides and shapes by `deck_read`'s ids.
- Change a run's text to keep its formatting. Move or resize a shape with its `left`, `top`, `width`, `height`; don't delete it and make a new one.
- python-pptx has no API for animations or transitions, and keeps them as they are if you leave them alone. Don't touch `p:timing`, and don't delete and re-create an animated shape (its effects point at its id).
- Afterwards render, look, and fix what is listed to fix.

## Figures: a plot, an SVG, a schematic

- Numbers you have: a native chart (`add_chart`). It stays editable and takes the theme's colours.
- A PNG or JPG: `add_picture(slide, idx, path)` into a figure placeholder, or `add_picture(slide, (left, top, width, height), path)` with a box in inches on a slide that has no free figure box (take the free area from `deck_read`'s boxes; narrow the text box if you must; never over the text). The picture keeps its proportions.
- An SVG: with the plugin, `deck_edit`'s `add_picture` places it as a real vector picture beside a PNG fallback (Changing an existing deck, above). Without the plugin, python-pptx has no call that places an SVG: it goes on the slide as a PNG made from it, 2000 px wide or more, with the SVG kept in the workspace beside the deck; tell the person it is a picture, not editable shapes. Make the PNG from the plot's own code (`savefig(..., dpi=300)`), take the one the drawing tool already wrote (schematic-figure leaves `figure/out/<name>.png`), or convert: `rsvg-convert -w 2400 fig.svg -o fig.png`, `magick -density 300 fig.svg fig.png`, or `pip install pymupdf` and `pymupdf.open("fig.svg")[0].get_pixmap(dpi=300).save("fig.png")`. Look at the PNG before placing it.
- With the plugin, `add_picture` with `"as": "shapes"` places an SVG drawing as native PowerPoint shapes (editable, recolourable, parts named as the SVG names them so they can be animated; with `"group": false` its top-level parts lie loose on the slide under `!!` names, which a Morph between two versions of a drawing needs); `deck_icons` finds an icon in the installed icon packs and `add_icon` places it as shapes in the theme's colour, with its credit line in the notes where the licence asks for one.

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
- `add_chart(slide, idx, type, categories, series)`: `column`, `bar`, `stacked_column`, `stacked_bar`, `line`, `area`, `pie`, `doughnut`, `scatter` and `scatter_lines` (series of `(x, y)` pairs; `scatter_lines` joins each series' points, for values over days or doses). Options: `x_title=`, `y_title=` (what each axis measures, with its unit), `log_y=True`, `number_format='0"%"'`, `labels=True` (not for scatter), `legend=False`. Colours, type sizes, gridlines and legend come from the theme. It returns the python-pptx chart for further tweaks (axis range).
- `add_picture(slide, idx, path, fit="contain")`: the whole picture in the box (idx, or a box in inches as above); `fit="cover"` fills the box and crops the picture's edges evenly (the Picture layout, for a photograph; keep `contain` when the edges matter).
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
8. **Look.** Render after every change and look at every slide: nothing overflowing or clipped, edges aligned, nothing crowded. Every build counts, the one after a one-word fix too (`deck.py` says so each time it saves): you answer about the file you last looked at. With the plugin, run `check_deck` and fix each problem at its cause (shorter text, another layout).

## Common fixes

- Title wraps to three lines: shorten it.
- Too many bullets: split into two slides, or use Two Content.
- Two related plots: Two Figures. A plot and its explanation: Figure and Text.
- Numbers in a grid: Table with `add_table(s, rows, idx=1)`, or a chart if the trend is the point.
- Two or three headline figures: Key Numbers. Steps or dates in order: Timeline. Three parallel items: Three Columns.
- A text too long for a heading, label or number (deck.py warns): it belongs in the body, or needs fewer words.
- Comparing two options or models: Comparison, with parallel bullets on each side.
