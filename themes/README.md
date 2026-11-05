# Themes

The four slide themes the PowerPoint plugin ships: **Clarity**, **Ink**, **Folio** and **Lab**. Each is one master and the same eleven layouts with the same placeholder `idx` (see `layouts.json`).

## Rebuild

```sh
python3 -m venv .venv && .venv/bin/pip install python-pptx lxml pillow
.venv/bin/python themes/build.py             # templates, samples, json, layouts.json
.venv/bin/python themes/build.py --preview   # + contact sheets (needs LibreOffice and poppler)
.venv/bin/python themes/build.py ink         # one theme only
.venv/bin/python themes/test_deck.py [DIR]   # a 6-slide deck per theme through deck.py, rendered
```

`build.py` asserts every text/background pair the themes define (title, body, accent as text, hyperlinks, and each layout's own background) at WCAG 4.5:1, each chart accent at 3:1 on both backgrounds, and that the six accents stay apart under simulated deuteranopia, protanopia and tritanopia.

## Files

| File | What |
|---|---|
| `specs.py` | The one spec per theme (colours, fonts, sizes, decor) and the shared layout geometry. A design fix is an edit here. |
| `build.py` | Turns the specs into OOXML, writes everything below, checks it. |
| `samples.py` | The sample deck per theme: a short story, one slide per layout, native charts. |
| `test_deck.py` | Builds a deck on each theme with `agent/skills/decks/scripts/deck.py` and renders it. |
| `layouts.json` | The layout table: names, placeholder idx, type, purpose and box (EMU). Identical in every theme. |
| `out/<theme>.pptx` | The template: master and layouts, no slides. Also copied to `agent/skills/decks/themes/`. |
| `out/<theme>-sample.pptx` | One slide per layout. |
| `out/<theme>.json` | Colours, fonts and per-layout masters for pptxgenjs `defineSlideMaster` (inches). Also copied to `agent/skills/decks/themes/`. |
| `out/<theme>-preview.png` | Contact sheet of the sample, rendered by LibreOffice. |

## Licence

The themes are this plugin's own work, under the plugin's licence. They are generated from python-pptx's default template (MIT): `build.py` replaces its theme, master and layouts, so what remains of it is the package skeleton. The fonts (Arial, Georgia, Calibri) are referenced by name, never shipped; each has a metric-compatible open twin (Liberation Sans, Gelasio, Carlito) that LibreOffice uses, so renders keep the real line breaks.
