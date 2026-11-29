# PowerPoint for Chimaera

A [Chimaera](https://github.com/martinappberg/chimaera) workbench plugin that helps agents make good `.pptx` decks, whichever agent you run.

- **Agents see their slides.** `render_slides` renders a deck with LibreOffice and answers with pictures (a contact sheet, or chosen slides at full size), so the agent sees overflowing text and broken layouts itself. With `builds` it sees a slide click by click: one picture per state of its animation (before click 1, after click 1, …), drawn from frames of the slide with that state applied, a contact sheet when there are many, the Morph pair side by side, and any overflow or off-slide shape that exists at only some clicks. A state shows what emphasis holds, as PowerPoint keeps it until the slide is left: a grow or shrink at its size about the shape's centre (text with it), a spin at its turn, transparency, and fill, line and font colours (a theme colour without its tint, shade or luminance changes, and a colour change on a gradient solid from its first stop, as PowerPoint holds them). A picture shows a state as PowerPoint shows it once that click has played (a path where it ends). A "Not shown:" line under the pictures names only a difference that could change what the agent decides: a held colour or transparency that isn't drawn (charts and diagrams, a colour shift on a picture fill), text drawn at another size than PowerPoint's (a grow wider than it is high), a part drawn whole (a chart built by series), and emphasis that ends where it began, which no picture shows. Smaller differences (a grown paragraph a few pixels off, the faint shadow edge of a transparent shape) go unsaid. Text grows with its shape (sizes, spacing, indents), tables grow by their grid and take held colours cell by cell. Pictures are cached by what they depend on (the frame's XML, the slide's relationships and the parts they reach, the LibreOffice that drew them), so asking again starts nothing; a page with more than 12,000 letters of text isn't rasterized (the component's memory) and is reported as such.
- **Themes.** Eight curated themes, each for a different kind of talk: **Academic** (research talks to a mixed audience), **Journal** (results talks where each slide is one figure and its claim), **Classic** (reports, reviews, humanities and policy), **Editorial** (talks that tell a story to a general audience), **Business** (updates, proposals and reviews), **Minimal** (one idea per slide), **Dark** (large, dim rooms) and **Contrast** (a weak projector, a bright room, low vision). Every theme has the same twenty-one layouts by name and placeholder index (figures with captions, two figures side by side, a figure with takeaways, tables, a statement, a big number, key numbers, a picture edge to edge, three columns, an agenda, a timeline, references, an appendix divider), so a deck's script works on any of them; each places and styles them its own way. Fonts are Arial and Times New Roman only, which every PowerPoint has and LibreOffice draws with fonts of the same widths; colours are checked for contrast and colour-blind-safe charts. A text too long for its placeholder is reported when the deck is built and runs downward, where the checker measures it, instead of up over the title. None is the default: the agent uses the theme you name, your own template (`.pptx` or `.potx`), or a look you describe in your own words, which `themekit.py make` turns into a theme of its own. Otherwise it picks by what the deck is for, or asks. Settings can pin a theme or a template for a workspace.
- **Agents read decks precisely.** `deck_read` reads an existing deck from its XML, fast and without LibreOffice: every slide by the id PowerPoint keeps (`slide 257`), its title, layout, notes, transition and animation timeline (`1 click: fly-in from-left #5 "Body" ¶1 0.5s ; with: fade-in #7 "Chart" 0.5s`), with what emphasis holds after each click as derived lines (`= after click 2: #4 "Chart" stays 150% · turned 90° · fill → accent2 (#C0504D)`), and for chosen slides every shape by `#id` with its box, text, when it appears and what it ends holding, plus which shapes Morph pairs with the slide before. When the file changed since an agent last looked, the next `deck_read`, `render_slides` or `check_deck` answer starts with what changed (slides added, moved or hidden, text edits, moved shapes, timeline lines), so the person's edits in PowerPoint are kept. Agents change an existing deck with `deck_edit`, below.
- **Agents change decks in place.** `deck_edit` changes an existing deck with small operations addressed by the ids `deck_read` prints: slides (add from a layout, duplicate, delete, move, hide, notes), text (a shape's, one paragraph's, a table cell's, formatting kept), boxes, names, z-order, deletions, new text boxes and tables, pictures (PNG, JPEG and SVG, in a box or a placeholder, or a picture's file replaced in place), animation timelines in the text `deck_read` prints them in, transitions, and Morph (`morph_from` copies a slide and pairs its shapes). Each operation splices the XML it touches; everything else in the file stays byte for byte, and new animation is written from stencils recorded from PowerPoint's own saves. An SVG is stored as PowerPoint stores one, beside a PNG fallback (one found beside it, or made with LibreOffice while the call waits). Every write is checked against the file the agent last read: a person's edits since then are never overwritten, an operation whose target they changed is left out, and the answer reports both. While PowerPoint has the deck open, the changes queue, a line above the deck in Chimaera says so (Apply now, Discard, Show), and they apply when it closes, on top of what the person saved. `undo` takes back the last edit while the file is as it left it; `create` makes a new deck from a theme or template in the same call. python-pptx stays for one job on a deck that exists, a new native chart (`deck.py` has the in-place helpers).
- **Deck checks.** `check_deck` finds text overflowing its box (measured on the render), shapes off the slide, fonts the deck doesn't embed, low contrast, small or inconsistent type, crowded slides and empty placeholders, and animation mistakes: effects on shapes that aren't there, entrances on what is already showing, exits nobody sees, emphasis on a shape that is never on screen, shapes Morph won't pair, too many clicks; and, click by click, what a held grow, turn or colour does: a shape taken off the slide or over another's text, text made unreadable. **Check** on any `.pptx` opens the Slides tab: its rendered slides beside their problems.

The deck viewer and slide references are built into Chimaera; this plugin is the opt-in authoring half, because it brings LibreOffice.

## What it runs

LibreOffice (`soffice`) is the one program: the one on your terminals' PATH (a `module load libreoffice` in Environment settings counts), or the macOS app in `/Applications`. It converts a deck to PDF as a job under Chimaera's limits; the plugin rasterizes the PDF itself ([hayro](https://github.com/LaurenzV/hayro)), so nothing else is needed. Renders stay in the plugin's own folder, never in your project. `cp` copies a deck over 8 MiB into that folder so it can be read in parts.

## Agent-side plugin (optional)

The same repository is a Claude Code and Codex marketplace with one plugin, `decks`: a skill with the themes, the checklist, `deck.py` and `themekit.py`, useful outside Chimaera too. The card offers to install it; or `claude plugin marketplace add martinappberg/chimaera-plugin-pptx && claude plugin install decks@chimaera-plugin-pptx`.

## What agents are told, and how it is tested

An agent meets this plugin through four texts: the paragraph the host puts at the head of its MCP instructions (`INSTRUCTIONS` in `src/plugin.rs`), the tool descriptions, the guide `deck_guide` returns (`src/guide.md`), and the `decks` skill. The paragraph has under 1 KB: in a chat the host shares the lead of its instructions between its own plan text and every plugin's paragraph, Claude Code keeps only the first 4 KB of a server's instructions, and a longer paragraph is moved behind the host's text where Claude never reads it (a test holds the size). So the paragraph says which tool reads, shows, checks and changes a deck and the rules that protect a person's work (change in place with `deck_edit`, only what was asked; your changes queue while PowerPoint has the deck open; keep what changed since your last look), and sends the agent to `deck_guide` for the rest, including which of the other deck tools an agent may have (a generic pptx skill, science-presentation, schematic-figure, Manimble) is the right one when.

`tests/evals/` runs real agents (Claude Code, Codex) against those texts through an isolated daemon and grades what they did. Billed, by hand, never in CI: [tests/evals/README.md](tests/evals/README.md), results in [tests/evals/RESULTS.md](tests/evals/RESULTS.md).

## Build

```sh
cargo +1.99.1 fmt --all --check
cargo +1.99.1 clippy --all-targets -- -D warnings
cargo +1.99.1 test
cargo +1.99.1 build --release --target wasm32-wasip2
mkdir -p dist && cp target/wasm32-wasip2/release/chimaera_plugin_pptx.wasm dist/plugin.wasm && cp plugin.toml dist/
chimaera plugin add --path "$PWD/dist"
```

The colour vectors also run inside the component: build with `--features vector-probe`, install that build on a test daemon and call `deck_themes {"vector_probe": true}` (never ship that build).

The Python groundwork has its own tests (python-pptx, lxml, pillow, numpy; the submodule checked out with `git submodule update --init`): `python -m unittest discover -s icons/tests -t .` and `python -m unittest discover -s svg/tests -t .`.

Themes: `.venv/bin/python themes/build.py --preview` (see [themes/README.md](themes/README.md)). Test decks: `tests/make_decks.py`. By hand, after `cargo test frames`: `tests/frames_check.py` (every frames pack opens and converts to one page per frame) and `tests/style_check.py` (hidden text leaves no pixel; held emphasis draws as a hand-written or independent control, pixel for pixel; and as PowerPoint's own film, within 8 levels at named points and in how bright text is, and 4 px where white text sits).

## Layout

| Path | What |
|---|---|
| `src/plugin.rs` | Tools, the Check action, the Slides and Themes tabs, the render pipeline |
| `src/pptx.rs` | The deck model: slide → layout → master → theme inheritance; slide and shape ids, notes |
| `src/timing.rs`, `src/timing/` | Animation and transitions as PowerPoint writes them and the state after each click (hidden, moved, and what emphasis holds), held to Chimaera's timing contract (`tests/fixtures/timing`) byte for byte; `text.rs` the timeline text and its reader, `golden.rs` the golden writer (tests only) |
| `src/color.rs` | The viewer's colour model (scheme colours, modifiers, `hsl`/`rgb` offsets), held to vectors the viewer's TypeScript wrote (`tests/fixtures/color`, rebuilt by `make_vectors.py <pptxColor.ts> <commit>`) |
| `src/read.rs` | `deck_read`'s answer: slides by id, shape inventory, Morph pairs |
| `src/snapshot.rs` | Snapshots of a deck and what changed between two of them |
| `src/edit.rs`, `src/edit/` | `deck_edit`'s core, pure: the package's XML in memory, splices, relationships and content types, id addressing (`257/5`, `@2`), the changed-file check, and the operations: `slides.rs` (slides, notes, `morph_from`), `shapes.rs` (text, boxes, names, z-order, deletions, text boxes, tables); `accept.rs` the PowerPoint acceptance reader and comparison (tests only) |
| `src/timing_write.rs`, `src/timing_write/` | Animation written from the timeline text: transitions, effects added or removed, a whole timeline; `stencil.rs` and `stencils/`, the XML of each effect as recorded from PowerPoint's saves |
| `src/picture.rs`, `src/picture/` | Pictures on slides: PNG, JPEG and SVG told by their bytes, placed in a box or a placeholder, or replaced in place; `host.rs` finds or makes an SVG's PNG fallback (LibreOffice) |
| `src/edit_tool.rs` | The `deck_edit` tool: reads the package through the host, applies the operations, writes against the sha256 of the agent's last look, undo, `create`, and the tool's manual |
| `src/queue.rs` | The edits waiting while PowerPoint holds a deck: entries, replay results, the status line's text, every bound |
| `src/checks.rs` | The checks (static, and measured on the render) |
| `src/render.rs` | PDF → PNG, contact sheets, rendered text lines |
| `src/frames.rs`, `src/builds.rs` | A slide's builds as frames (its XML with a state applied: hidden, moved, grown, turned, faded, recoloured) packed into a small deck for LibreOffice; which states an answer shows |
| `src/zip.rs` | A small range-reading zip reader, and a writer that copies parts as stored |
| `src/view.rs`, `src/themes.rs`, `src/guide.md` | Screens, embedded themes, the agent guide |
| `agent/skills/decks/scripts/themekit.py` | The layouts, the eight theme specs, the generator and `make` (a theme from a description) |
| `tests/fixtures/timing/` | Chimaera's timing contract, vendored at the commit in `SOURCE`: the corpus decks, cases and goldens both parsers must match |
| `tests/fixtures/film/` | Frames of PowerPoint's own movie export of corpus decks: `style_check.py` holds the pictures to them colour by colour |
| `themes/` | Builds the curated themes and their previews; `themes/out/` is what ships |
| `agent/` | The `decks` agent plugin (Claude Code and Codex) |
| `tests/evals/` | Agent evals: real agent CLIs through an isolated daemon, graded on what they did (by hand, billed) |
| `tests/acceptance/` | PowerPoint acceptance for decks `deck_edit` wrote: real PowerPoint opens and saves them, and the reader compares (by hand, on a Mac) |
| `docs/icon-sets.md`, `docs/icon-packs.md`, `icons/` | Groundwork for icons on slides: nine icon sets licence by licence, the pack format (a version-pinned, sha256-pinned download with an offline search index), its builder and validator, and the search with its vectors. No tool inserts icons yet |
| `docs/svg-to-shapes.md`, `svg/` | Groundwork for SVG on slides: how well SVG becomes native shapes, measured on a fixed test set (`svg/measure.py`, `svg/testset/`); the rule that picks native shapes or a picture (`svg/choose.py`); an SVG picture written as PowerPoint writes it, its probes and what PowerPoint draws wrongly (`svg/picture/`) |
| `third_party/schematic-figure` | Upstream [schematic-figure](https://github.com/lgwrightlab/schematic-figure) (MIT, not ours), a submodule pinned to one commit and never edited |
| `third_party/schematic-figure-patches/` | Our proposed changes to its SVG converter as patch files against that commit, with `apply.py` to patch a copy; sent upstream as [lgwrightlab/schematic-figure#1](https://github.com/lgwrightlab/schematic-figure/pull/1) |

MIT licensed. The themes are generated from python-pptx's default template (MIT); fonts are referenced, never shipped.
