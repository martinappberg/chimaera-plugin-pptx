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

## Not yet measured

`objects.pptx` (a chart with its embedded workbook, a picture, a table) and `paragraphs.pptx` were not saved in run 1: the open of the objects copy stopped at a "Grant File Access" prompt (see `README.md`). Their normalizations, if any, are still to be measured.
