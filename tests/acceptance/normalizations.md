# What PowerPoint changes on a plain save

A deck PowerPoint saved before, opened and saved again with nothing changed (one shape's name set to itself, so PowerPoint counts it as changed and writes it). Anything here is PowerPoint's doing, not the plugin's, and the comparison must list it, not fail on it.

## Run 1, 2026-11-28, PowerPoint for Mac 16.115.2

Evidence: `results/run1/` (`a3-corpus-morph.parts.json`, `a3-corpus-morph.compare.json`, the two `report.json` files). Deck: a copy of `tests/fixtures/timing/decks/morph.pptx` (4 slides, Morph transitions on slides 2 to 4, saved by PowerPoint on 2026-11-27).

### Seen by the reader (`accept_compare`): nothing

Slide ids and order, shape ids, names, creation ids, boxes, text, transitions and timelines all came back identical; the two report files are byte-identical. `NORMALIZATIONS` in `src/edit/accept.rs` is therefore empty.

### Below the reader: parts rewritten byte for byte

17 of 43 parts changed, none were added or dropped, and the zip's part order stayed the same.

- `docProps/core.xml`: `cp:revision` goes up by one, `dcterms:modified` is the save time.
- `docProps/thumbnail.jpeg`: drawn again.
- Every slide layout and the slide master: the cached text of the date field (`<a:fld type="datetimeFigureOut">`) becomes today's date (`11/27/26` → `11/28/26`). Only parts holding such a field change.
- Each slide whose transition sits in `mc:AlternateContent` (slides 2 to 4, Morph): PowerPoint moves the `xmlns:p159` declaration from `mc:Choice` up to `mc:AlternateContent` and writes `xmlns=""` on `mc:Fallback`. Same meaning, different bytes. A writer that copies the corpus's form is not wrong: PowerPoint itself wrote that form a day earlier, and rewrites it on every save.

Identical byte for byte: `[Content_Types].xml`, `_rels/.rels`, `docProps/app.xml`, `ppt/presentation.xml` and its relationships, every `.rels` part, `ppt/presProps.xml`, `ppt/viewProps.xml`, `ppt/tableStyles.xml`, the theme, and slide 1 (no date field, no `mc:AlternateContent`), even though its first shape was the one renamed to itself.

So a part `deck_edit` touched may legitimately differ after PowerPoint saves it for these reasons; compare decks through `accept_compare`, never through part bytes.


## Run 2, 2026-11-28: decks python-pptx wrote (the curated themes' sample decks)

Evidence: `results/run2-shapes/*.compare.json`. Six of the fifteen shapes decks are built on `themes/out/academic-sample.pptx`, which python-pptx wrote and PowerPoint never saved.

- **A slide-number field's cached text.** Such a deck carries the placeholder's `‹#›` as the field's cached text; PowerPoint writes the slide's number there on its first save (`slide 265 #8 "Slide Number" text "‹#›" → "10"`, one line per slide with a slide-number placeholder, 14 or 15 a deck). It is the same on slides the edit did not touch, and decks PowerPoint saved before (the corpus, `a3-fixture-rich` after its first save) show none. `NORMALIZATIONS` lists it as `slide-number-field`; nothing else differed in those six decks.
- `objects.pptx` (chart with embedded workbook, picture, table, SmartArt) and `paragraphs.pptx`, saved again: nothing the reader sees.
- A text box, a table and the hand-written sections of `a3-fixture-rich.pptx`: accepted, nothing the reader sees.

## Run A3L, 2026-11-29: an empty picture placeholder from `add_slide` (PowerPoint for Mac 16.115.2)

Evidence: the pair `a3l-picture-placeholder.pptx` (the Academic sample deck with `add_slide` on its "Picture" layout, title set, the picture and text placeholders left empty) and PowerPoint's save of it, `a3l-picture-placeholder-saved.pptx` (scratchpad `lanes/links/a3l/`).

- **The empty picture placeholder: kept exactly as written.** `add_slide` writes it with no text body (`<p:sp>…<p:ph type="pic" idx="1" hasCustomPrompt="1"/>…<p:spPr/></p:sp>`), and PowerPoint's save has it byte for byte the same: no text body and no paragraph was added to it.
- **The empty text placeholder beside it gets an end mark.** Its `<a:p/>` comes back as `<a:p><a:endParaRPr/></a:p>`: the same empty paragraph with an end-of-paragraph mark that carries no properties. Nothing else on the slide changed.
- `accept_compare`: the same, with no normalization for this slide (the 30 normalized lines are the deck's slide-number fields, `slide-number-field`, as in run 2). That is by design: the reader sees one empty paragraph either way, and an `a:endParaRPr` with no attributes or children is no formatting. `an_end_mark_powerpoint_adds_to_an_empty_paragraph_is_no_difference` in `src/edit/accept.rs` holds it, so no entry in `NORMALIZATIONS` is needed.
