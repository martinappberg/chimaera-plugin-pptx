Making a professional deck here (the PowerPoint plugin is on in this workspace)

AN EXISTING DECK (one the user has, or one you made earlier)
- Read it first: deck_read {path}. It lists every slide by its id (slide 257: the
  id stays when slides move; positions don't), titles, layouts, notes, transitions
  and each slide's animation timeline; deck_read {path, slides: "3"} (or "id:257")
  adds that slide's shapes back to front by #id, with their boxes, text and when
  each appears, and on a Morph slide which shapes pair with the slide before.
  Address slides and shapes by those ids, not by position or a guess at names.
- Change it in place: open it with python-pptx (Presentation(path)), change only
  what was asked, save it under the same name. Never regenerate a deck someone has
  touched from your script: their edits in PowerPoint would be lost.
- Leave the animation alone: python-pptx has no API for animations and keeps
  p:timing as it is if you don't touch it. Don't delete or re-create an animated
  shape (its effects point at its id); change its text or box instead. If the user
  wants animation changed, say you can read it but not change it yet, and tell
  them what to change in PowerPoint's Animation Pane.
- When deck_read, render_slides or check_deck starts with "Changed since your
  last look (… ago), by you or someone else", any of those changes you did not
  make yourself are the person's edits (in PowerPoint or elsewhere): keep them and
  build on them. If it warns that the deck looks regenerated, tell the user that
  edits made in PowerPoint may have been lost.

THE LOOP (a new deck)
1. Choose the look (deck_themes):
   - The user's words come first: a theme they name, their own template or deck
     ("use our lab template"), or a look they describe ("dark green, serif, our
     logo"). deck_themes also says if a theme or template is set for this workspace.
   - Otherwise pick by purpose: Academic for research talks to a mixed audience;
     Journal for results talks where each slide is one figure and its claim (lab
     meetings, journal clubs); Classic for reports, reviews, humanities and
     policy; Editorial for talks that tell a story to a general audience;
     Business for updates, proposals and reviews; Minimal for one idea per slide
     (keynotes, pitches); Dark for large, dim rooms; Contrast for a weak
     projector, a bright room or viewers with low vision.
   - Not clear (a talk or a document? for whom? what room?): ask in one short
     question.
2. Write the story first: one sentence per slide, what each slide shows.
3. Build the deck from the theme's layouts with python-pptx (recipe below).
4. render_slides {path}: LOOK at the contact sheet. Then look closely at slides
   that seem off: render_slides {path, slides: "3,7"}. A picture shows its slide
   with everything on it; the animation lines under the pictures say what appears
   on which click. A slide with builds (or one whose animation you changed):
   render_slides {path, builds: "3"} (or "id:257") shows it click by click, one
   picture per state, with what emphasis holds after each click (a grow at its
   size, a spin at its turn, transparency, fill, line and font colours, as
   PowerPoint keeps them until the slide is left); LOOK at every state (what
   appears, leaves, grows, covers, moves or changes colour). clicks: "3-6"
   picks states at full size when there are many. Timeline lines starting "="
   are derived: what emphasis holds once that click has played. A "Not shown:"
   line names what a picture draws differently from PowerPoint in a way that
   matters (a held colour not drawn, text at another size, emphasis no picture
   shows); the rest is as PowerPoint shows it after that click.
5. Fix every problem it lists, worst first, and anything that looks wrong in the
   pictures. Render again. Done = nothing to fix and every slide looks right.

A LOOK IN THE USER'S WORDS
themekit.py make (deck_themes gives the path and every option) builds a theme from
the closest curated one with their colours, fonts, sizes, cover style, bullets and
logo. Translate their words into those options: named colours to hex values, "big
titles" to --title-size 36 or more, "minimal" to --title-rule no --cover plain,
"our brand" to the colours and font they give (ask for them, or for a logo, if
they didn't). It keeps every layout and placeholder idx, so the recipe below works
unchanged; it adjusts colours too light to read and prints a note: tell the user.
Write the theme into the workspace and its sample with --sample; render the sample
and show it before building the deck.

THE USER'S OWN TEMPLATE
open_theme("<path>.pptx" or ".potx") opens it with its slides removed. Its layout
names and placeholder idx are its own: list them first with
python3 <output>/scripts/deck.py layouts <path>, then fill by those idx.

THE RULES
- Start from the theme. Every slide comes from one of its layouts and its text goes
  in the layout's placeholders. Never a blank slide with free text boxes, never
  shapes placed by hand to imitate a layout.
- The theme owns fonts, sizes and colours. Never set font names, sizes or colours
  on runs. If text doesn't fit, cut words or change layout; never shrink type.
- Titles say what the slide shows, in a line or two ("Cool nights delay flowering
  by 11 days" or "Experimental design"). The content carries the talk: figures,
  results, methods, tables. Statement and Big Number are for the one or two
  moments a talk turns on, not a way to fill slides.
- One topic per slide: at most ~6 bullets / ~40 words of body text, one level of
  sub-bullets. Split rather than cram; detail goes in the speaker notes
  (notes="...").
- Figures: draw data as native charts (add_chart) in the layout's figure box, with
  a caption that says what is shown and how it was measured ("Figure 1. ..."). A
  picture only for a figure that already exists (a plot from analysis code, a
  micrograph, a map). Two panels side by side: the Two Figures layout.
- Tables: the Table layout plus add_table(slide, rows, idx=1), a few rows and
  columns; its idx 2 is a line under the table (a source, an assumption).
- Each placeholder is sized for what it is for: a heading, a label or a number
  holds a few words. add() says on stderr when a text is too long for its
  placeholder: shorten it or put it where it belongs; never shrink the type.
- Cite on the slide in short form (Author et al., 2024); the full list goes on a
  References slide.
- A footer line (presenter · venue or date) on content slides: open_theme(...,
  footer="...").
- Fill or delete every placeholder: an empty one shows "Click to add text".

THE LAYOUTS (the same names and placeholder idx in every curated theme and every
theme made with themekit, so a script works on any of them)
Title · Section · Title and Content · Two Content · Comparison · Title Only ·
Figure · Figure and Text · Two Figures · References · Closing, and:
- Statement: one sentence that carries a slide (a question, a claim, a
  quotation), with an optional source. Sparingly.
- Big Number: one number the talk turns on, and what it measures.
- Key Numbers: two or three headline figures, each with what it measures.
- Picture: a photograph or micrograph edge to edge (add_picture(s, 1, path,
  fit="cover")), its title and caption beneath.
- Three Columns: three parallel items, a heading and a short paragraph each.
- Agenda: the outline, numbered by the layout, six items at most.
- Timeline: three to five steps or dates in a row (add_steps).
- Table: a table (add_table(s, rows, idx=1)) with a line under it.
- Figure and Takeaways: a figure, its caption, and two or three takeaways.
- Appendix: the divider before backup slides.
Placeholders are filled by idx; deck_themes {name} lists each layout's idx's and
shows a picture of every layout in that theme.

PYTHON-PPTX RECIPE
If `python3 -c "import pptx"` fails, make a venv in the project and use it:
python3 -m venv .venv && .venv/bin/pip install python-pptx (or uv run --with
python-pptx). Never install into the system Python.
deck_themes writes the helpers beside the templates: <output>/scripts/deck.py and
<output>/scripts/themekit.py (paths in its answer). deck.py fills layouts by
placeholder idx, removes what you leave empty, keeps slide numbers and the footer,
and styles native charts and tables in the theme's colours.

    import sys; sys.path.insert(0, "<output>/scripts")
    from deck import open_theme, add, add_chart, add_picture, add_table, add_steps

    prs = open_theme("academic", footer="A. Researcher  ·  Annual Meeting 2026")
    add(prs, "Title", title="Night temperature sets flowering time",
        p1=["A. Researcher, B. Colleague", "Department of Plant Biology  ·  Annual Meeting 2026"])
    add(prs, "Title and Content", title="Plants with cool nights flowered 11 days later",
        p1=["Same day length and day temperature in both chambers",
            ("n = 96 plants per condition", 1)],               # (text, level)
        notes="Detail for the speaker.")
    s = add(prs, "Figure", title="The colder the night, the later the flowering",
            p2="Figure 1. Days to bolting against night temperature.")
    add_chart(s, 1, "scatter", None, {"Col-0": [(10, 44.5), (16, 37.4), (22, 31.2)]},
              x_title="Night temperature (°C)", y_title="Days to bolting")
    s = add(prs, "Two Figures", title="Leaf number and bolting time agree",
            p2="Figure 2. Rosette leaves.", p4="Figure 3. Days to bolting.")
    add_chart(s, 1, "column", ["Col-0", "flc-3"], {"22 °C": [12.1, 11.8], "12 °C": [16.4, 12.0]})
    add_picture(s, 3, "figures/bolting.png")  # fitted in the box, aspect kept
    s = add(prs, "Table", title="Growth conditions", p2="All chambers: 16 h light.")
    add_table(s, [["Condition", "Day / night", "Plants"], ["Warm", "22 / 22 °C", "96"]], idx=1)
    add(prs, "Big Number", title="Ten degrees of night cooling cost eleven days",
        p1="11 days", p2="later flowering at 12 °C nights than at 22 °C")
    s = add(prs, "Timeline", title="The experiment ran for eight weeks")
    add_steps(s, 1, [("Week 0", "Sow"), ("Week 2", "Move to chambers"), ("Week 8", "Score")])
    add(prs, "References", title="References", p1=["Michaels SD, Amasino RM. Plant Cell. 1999;11:949–956."])
    prs.save("deck.pptx")                 # in the workspace

add(): title= is idx 0, p1= idx 1, p2= idx 2 …; a value is a string or a list of
bullets, a bullet may be (text, level). add_chart types: column, bar,
stacked_column, stacked_bar, line, area, pie, doughnut, scatter; options
x_title=, y_title= (what each axis measures, with its unit),
number_format='0"%"', labels=True (not for scatter), legend=False. Charts and
tables take the theme's colours, type sizes and style on their own.

NODE (pptxgenjs): pptxgenjs can't open a template. deck_themes writes each curated
theme as defineSlideMaster data (<theme>.json beside the template); define those
masters and add slides with { masterName }, placing text in their placeholders.

NEVER write the deck's pictures or PDF into the project yourself: render_slides
keeps them in the plugin's folder (paths in its answer); the user saves a PDF
beside the deck from the Slides tab when they want one.
