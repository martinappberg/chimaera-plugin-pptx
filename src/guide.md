Making a professional deck here (the PowerPoint plugin is on in this workspace)

THE LOOP
1. Pick a theme: deck_themes shows the four with pictures; deck_themes {name} gives
   its template's path and its layouts. Clarity (updates, proposals), Ink (talks),
   Folio (narrative, reviews), Lab (research talks, figures).
2. Write the story first: one sentence per slide, the point of each slide.
3. Build the deck from the template with python-pptx (recipe below).
4. render_slides {path}: LOOK at the contact sheet. Then look closely at slides
   that seem off: render_slides {path, slides: "3,7"}.
5. Fix every problem it lists, worst first, and anything that looks wrong in the
   pictures. Render again. Done = nothing to fix and every slide looks right.

THE RULES
- Start from the theme. Every slide comes from one of its layouts and its text goes
  in the layout's placeholders. Never a blank slide with free text boxes, never
  shapes placed by hand to imitate a layout.
- The theme owns fonts, sizes and colours. Never set font names, sizes or colours
  on runs. If text doesn't fit, cut words or change layout; never shrink type.
- Hierarchy: the title states the point as a sentence ("Churn fell by a third",
  not "Churn"). One level of bullets at most; the takeaway first.
- One idea per slide: at most ~6 bullets / ~40 words of body text. Split rather
  than cram; detail goes in the speaker notes (slide.notes_slide.notes_text_frame).
- Contrast: theme text colours on theme backgrounds. Text over a photo needs a
  dark or light band behind it.
- Charts are charts: draw data as native charts (python-pptx add_chart) placed in
  the layout's figure placeholder's box, not as pictures of charts and never as
  tables of numbers when the trend is the point. A picture only for a figure that
  already exists (a plot from analysis code: insert the PNG/SVG-rendered PNG).
- Fill or delete every placeholder: an empty one shows "Click to add text".
- Big Number and Statement layouts make a point land: use them for the one fact
  or sentence the audience should remember.

THE LAYOUTS (every theme)
Title · Section · Title and Content · Two Content · Comparison · Title Only ·
Statement · Big Number · Figure · Figure and Notes · Closing.
Placeholders are filled by idx; deck_themes {name} lists each layout's idx's.

PYTHON-PPTX RECIPE
If `python3 -c "import pptx"` fails, make a venv in the project and use it:
python3 -m venv .venv && .venv/bin/pip install python-pptx (or uv run --with
python-pptx). Never install into the system Python.
deck_themes writes a helper beside the templates: <output>/scripts/deck.py (the
path is in deck_themes {name}'s answer). It fills layouts by placeholder idx,
removes what you leave empty, keeps slide numbers, and styles native charts in
the theme's colours (dark themes included).

    import sys; sys.path.insert(0, "<output>/scripts")
    from deck import open_theme, add, add_chart, add_picture

    prs = open_theme("clarity")          # or a path to the user's own template
    add(prs, "Title", title="Checkout, simplified", p1="Q3 results · Payments team")
    add(prs, "Title and Content", title="Conversion rose four points after the redesign",
        p1=["Time to pay fell from 94 to 51 seconds",
            ("Mobile gained most: +6.1 points", 1)],          # (text, level)
        notes="Detail for the speaker.")
    s = add(prs, "Figure", title="Conversion climbed every month after launch",
            p2="Checkout conversion by device, January to September.")
    add_chart(s, 1, "line", ["Jan", "Feb", "Mar"],
              {"Mobile": [38, 41, 44], "Desktop": [52, 53, 54]})
    s = add(prs, "Figure and Notes", title="The new warehouse covers the north",
            p2=["80% of orders within 200 km"])
    add_picture(s, 1, "figures/map.png")  # fitted in the box, aspect kept
    prs.save("deck.pptx")                 # in the workspace

add(): title= is idx 0, p1= idx 1, p2= idx 2 …; a value is a string or a list of
bullets, a bullet may be (text, level). add_chart types: column, bar,
stacked_column, stacked_bar, line, area, pie, doughnut, scatter; options
number_format='0"%"', labels=True, legend=False.

Charts take the theme's accent colours on their own; keep one series highlighted
and the rest muted when one series is the point.

NODE (pptxgenjs): pptxgenjs can't open a template. deck_themes writes each theme
as defineSlideMaster data (<theme>.json beside the template); define those masters
and add slides with { masterName }, placing text in the masters' placeholders.

NEVER write the deck's pictures or PDF into the project yourself: render_slides
keeps them in the plugin's folder (paths in its answer); the user saves a PDF
beside the deck from the Slides tab when they want one.
