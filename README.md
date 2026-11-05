# PowerPoint for Chimaera

A [Chimaera](https://github.com/martinappberg/chimaera) workbench plugin that helps agents make good `.pptx` decks, whichever agent you run.

- **Agents see their slides.** `render_slides` renders a deck with LibreOffice and answers with pictures (a contact sheet, or chosen slides at full size), so the agent sees overflowing text and broken layouts itself.
- **Themes.** Four curated themes (Clarity, Ink, Folio, Lab), each with the same eleven layouts and placeholders, fonts every PowerPoint has, and colours checked for contrast and colour-blind-safe charts. `deck_themes` hands an agent a template and a python-pptx helper; `deck_guide` teaches building from layouts instead of free text boxes.
- **Deck checks.** `check_deck` finds text overflowing its box (measured on the render), shapes off the slide, fonts the deck doesn't embed, low contrast, small or inconsistent type, crowded slides and empty placeholders. **Check** on any `.pptx` opens the Slides tab: its rendered slides beside their problems.

The deck viewer and slide references are built into Chimaera; this plugin is the opt-in authoring half, because it brings LibreOffice.

## What it runs

LibreOffice (`soffice`) is the one program: the one on your terminals' PATH (a `module load libreoffice` in Environment settings counts), or the macOS app in `/Applications`. It converts a deck to PDF as a job under Chimaera's limits; the plugin rasterizes the PDF itself ([hayro](https://github.com/LaurenzV/hayro)), so nothing else is needed. Renders stay in the plugin's own folder, never in your project. `cp` copies a deck over 8 MiB into that folder so it can be read in parts.

## Agent-side plugin (optional)

The same repository is a Claude Code and Codex marketplace with one plugin, `decks`: a skill with the themes, the checklist and `deck.py`, useful outside Chimaera too. The card offers to install it; or `claude plugin marketplace add martinappberg/chimaera-plugin-pptx && claude plugin install decks@chimaera-plugin-pptx`.

## Build

```sh
cargo +1.99.1 fmt --all --check
cargo +1.99.1 clippy --all-targets -- -D warnings
cargo +1.99.1 test
cargo +1.99.1 build --release --target wasm32-wasip2
mkdir -p dist && cp target/wasm32-wasip2/release/chimaera_plugin_pptx.wasm dist/plugin.wasm && cp plugin.toml dist/
chimaera plugin add --path "$PWD/dist"
```

Themes: `.venv/bin/python themes/build.py --preview` (see [themes/README.md](themes/README.md)). Test decks: `tests/make_decks.py`.

## Layout

| Path | What |
|---|---|
| `src/plugin.rs` | Tools, the Check action, the Slides and Themes tabs, the render pipeline |
| `src/pptx.rs` | The deck model: slide → layout → master → theme inheritance |
| `src/checks.rs` | The checks (static, and measured on the render) |
| `src/render.rs` | PDF → PNG, contact sheets, rendered text lines |
| `src/zip.rs` | A small range-reading zip reader |
| `src/view.rs`, `src/themes.rs`, `src/guide.md` | Screens, embedded themes, the agent guide |
| `themes/` | Theme specs and generator; `themes/out/` is what ships |
| `agent/` | The `decks` agent plugin (Claude Code and Codex) |

MIT licensed. The themes are generated from python-pptx's default template (MIT); fonts are referenced, never shipped.
