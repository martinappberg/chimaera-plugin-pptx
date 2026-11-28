# Themes

The eight slide themes the PowerPoint plugin ships, each for a different kind of talk: **Academic**, **Journal**, **Classic**, **Editorial**, **Business**, **Minimal**, **Dark** and **Contrast**. Each is one master and the same twenty-one layouts, by name, with the same placeholder `idx` (see `layouts.json`); where a placeholder sits and how it looks is the theme's own. Their specs, the layouts and the generator live in [`agent/skills/decks/scripts/themekit.py`](../agent/skills/decks/scripts/themekit.py), which agents also run to make a theme from a description (`themekit.py make`).

## The contract

The first eleven layouts (Title, Section, Title and Content, Two Content, Comparison, Title Only, Figure, Figure and Text, Two Figures, References, Closing) and their placeholder idx are what older decks, the skill and the guide were written against. They are never renamed, renumbered or reordered; layouts are only added after them. `themekit.CONTRACT` states it, `verify_template` checks every built template against it, and `the_first_eleven_layouts_and_their_idx_never_change` in `src/themes.rs` checks the shipped templates.

## Rebuild

```sh
python3 -m venv .venv && .venv/bin/pip install python-pptx lxml pillow
.venv/bin/python themes/build.py             # templates, samples, json, layouts.json
.venv/bin/python themes/build.py --preview   # + contact sheets and strips (needs LibreOffice and poppler)
.venv/bin/python themes/build.py academic    # one theme only
.venv/bin/python themes/test_deck.py [DIR]   # contract, decks on every theme, over-long text, a .potx, made themes
.venv/bin/python themes/samples.py DIR       # a 12-slide research talk and a 10-slide project update on every theme
.venv/bin/python themes/font_proof.py DIR themes/out/*-sample.pptx   # the fonts' stand-ins give the same lines
```

A theme fails to build unless every text reaches WCAG 4.5:1 against what is behind it (the layout's background, or the placeholder's own panel), each chart colour 3:1 on both backgrounds, and the chart colours stay apart under simulated deuteranopia, protanopia and tritanopia. Bump `VERSION` in `src/themes.rs` when a theme's files change.

To check decks the way `check_deck` does (the static checks, and overflow measured on LibreOffice's PDF), list them in a file as `deck.pptx<TAB>deck.pdf` lines and run the ignored test:

```sh
CHECK_DECKS=/path/to/list cargo test check_the_decks_a_file_names -- --ignored --nocapture
```

## Changing a theme

Design by looking: build the sample (every layout), the two decks from `samples.py` and an over-filled deck, render them, and look at every slide after every change. A theme may move and style placeholders (`geometry`, `type`, `decor`, `overrides`); it may not add, drop or renumber one. Rules that keep a wrong fill from breaking a slide:

- Text never relies on a shape behind it for contrast. A band under text is the placeholder's own `panel`; a coloured slide is the layout's `bg`. `check_deck` reads a text against its own fill or the page.
- A box for a few words (a heading, a label, a number) holds two lines. `deck.py` warns when a text is too long for its placeholder, anchors it at the top so it runs downward (where `check_deck` measures it) and moves what is below; it grows upward only where the space above is free.
- No autofit: LibreOffice shrinks autofit text when it draws and PowerPoint only when someone types, so a picture would hide what PowerPoint shows.

## Files

| File | What |
|---|---|
| `build.py` | Builds each curated theme with themekit, its sample deck and its previews |
| `samples.py` | Two realistic decks per theme (a research talk, a project update), to judge a theme by |
| `test_deck.py` | The layout contract, decks built with `deck.py` on every theme, over-long text, a `.potx` template and made themes |
| `font_proof.py` | Renders decks with the fonts forced to their stand-ins and compares every word's place |
| `layouts.json` | The layout table: names, placeholder idx, type and purpose. The same in every theme. |
| `out/<theme>.pptx` | The template: master and layouts, no slides. Also copied to `agent/skills/decks/themes/`. |
| `out/<theme>-sample.pptx` | One slide per layout. |
| `out/<theme>.json` | Colours, fonts and per-layout masters for pptxgenjs `defineSlideMaster` (inches). Also copied to `agent/skills/decks/themes/`. |
| `out/<theme>-preview.png` | Contact sheet of the sample, rendered by LibreOffice. |
| `out/<theme>-strip.png` | Four of its slides in a row, for the list of themes. |

## Fonts

Arial and Times New Roman only. Both are on every Windows and macOS, and on a host with neither (a Linux host, or LibreOffice run headless on a Mac, which does not see the system's fonts) LibreOffice draws them with Liberation Sans and Liberation Serif, which it ships. Those have the same advance width for every glyph and the same ascent and descent (measured from the font files, regular and bold), so lines break where PowerPoint breaks them: in PowerPoint's own PDF of a sample deck every word of slide text sits on the same line as in LibreOffice's render. Georgia, which Classic used before, has no such twin in LibreOffice's fonts (it is drawn with Linux Libertine there, which is narrower), so it is no longer a theme font; `themekit.py make --heading-font Georgia` still makes a theme with it, and `check_deck` then notes the stand-in.

## Licence

The themes are this plugin's own work, under the plugin's licence. They are generated from python-pptx's default template (MIT): the generator replaces its theme, master and layouts, so what remains of it is the package skeleton. The fonts are referenced by name, never shipped. A theme contains no pictures or icons: everything drawn is a rectangle, a rule or type.
