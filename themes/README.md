# Themes

The four slide themes the PowerPoint plugin ships: **Academic**, **Classic**, **Business** and **Dark**. Each is one master and the same eleven layouts with the same placeholder `idx` (see `layouts.json`). Their specs, the layouts and the generator live in [`agent/skills/decks/scripts/themekit.py`](../agent/skills/decks/scripts/themekit.py), which agents also run to make a theme from a description (`themekit.py make`).

## Rebuild

```sh
python3 -m venv .venv && .venv/bin/pip install python-pptx lxml pillow
.venv/bin/python themes/build.py             # templates, samples, json, layouts.json
.venv/bin/python themes/build.py --preview   # + contact sheets (needs LibreOffice and poppler)
.venv/bin/python themes/build.py academic    # one theme only
.venv/bin/python themes/test_deck.py [DIR]   # a 6-slide deck per theme, a .potx template, two made themes
```

A theme fails to build unless every text/background pair it defines (titles, body, accent as text, links, and each layout's own background) reaches WCAG 4.5:1, each chart colour 3:1 on both backgrounds, and the chart colours stay apart under simulated deuteranopia, protanopia and tritanopia. Bump `VERSION` in `src/themes.rs` when a theme's files change.

## Files

| File | What |
|---|---|
| `build.py` | Builds each curated theme with themekit, its sample deck and its preview |
| `test_deck.py` | Builds decks with `deck.py` on each theme, a `.potx` template and made themes, and renders them |
| `layouts.json` | The layout table: names, placeholder idx, type, purpose and box (EMU). Identical in every theme. |
| `out/<theme>.pptx` | The template: master and layouts, no slides. Also copied to `agent/skills/decks/themes/`. |
| `out/<theme>-sample.pptx` | One slide per layout. |
| `out/<theme>.json` | Colours, fonts and per-layout masters for pptxgenjs `defineSlideMaster` (inches). Also copied to `agent/skills/decks/themes/`. |
| `out/<theme>-preview.png` | Contact sheet of the sample, rendered by LibreOffice. |

## Licence

The themes are this plugin's own work, under the plugin's licence. They are generated from python-pptx's default template (MIT): the generator replaces its theme, master and layouts, so what remains of it is the package skeleton. The fonts (Arial, Georgia) are referenced by name, never shipped; each has a metric-compatible open twin (Liberation Sans, Gelasio) that LibreOffice uses, so renders keep the real line breaks.
