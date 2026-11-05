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

PYTHON-PPTX RECIPE (pip install python-pptx, or uv run --with python-pptx)

    from pptx import Presentation
    from pptx.chart.data import CategoryChartData
    from pptx.enum.chart import XL_CHART_TYPE

    prs = Presentation(TEMPLATE)          # the path deck_themes gave
    layout = {l.name: l for l in prs.slide_layouts}

    def add(name, **by_idx):
        s = prs.slides.add_slide(layout[name])
        for idx, value in by_idx.items():
            ph = s.placeholders[int(idx.lstrip("_"))]
            lines = value if isinstance(value, list) else [value]
            tf = ph.text_frame
            tf.text = lines[0]
            for line in lines[1:]:
                tf.add_paragraph().text = line
        for ph in list(s.placeholders):  # remove what you didn't fill
            if ph.placeholder_format.idx not in {int(k.lstrip("_")) for k in by_idx} \
               and ph.placeholder_format.type not in (13,):   # keep slide numbers
                ph._element.getparent().remove(ph._element)
        return s

    add("Title", _0="Quarterly review", _1="Operations · March 2026")
    add("Title and Content", _0="Costs fell as contracts renewed",
        _1=["Supplier contracts renewed in March", "Freight down 12%"])
    s = add("Figure", _0="Revenue doubled in Q3", _2="Revenue by quarter, $M")
    box = s.placeholders[1]          # the figure area: use its box, then remove it
    data = CategoryChartData(); data.categories = ["Q1", "Q2", "Q3"]
    data.add_series("Revenue", (1.2, 1.5, 3.1))
    s.shapes.add_chart(XL_CHART_TYPE.COLUMN_CLUSTERED, box.left, box.top,
                       box.width, box.height, data)
    box._element.getparent().remove(box._element)
    prs.save("deck.pptx")

Charts take the theme's accent colours on their own; keep one series highlighted
and the rest muted when one series is the point.

NODE (pptxgenjs): pptxgenjs can't open a template. deck_themes writes each theme
as defineSlideMaster data (<theme>.json beside the template); define those masters
and add slides with { masterName }, placing text in the masters' placeholders.

NEVER write the deck's pictures or PDF into the project yourself: render_slides
keeps them in the plugin's folder (paths in its answer); the user saves a PDF
beside the deck from the Slides tab when they want one.
