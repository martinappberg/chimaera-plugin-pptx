# schematic-figure in the agent bundle

The `decks` agent plugin ships a second skill, **schematic-figure**: it draws a schematic or concept figure from code, as SVG, PDF and PNG. This document is where the copy comes from, what it needs, what its drawings are made of, and the whole path from a drawing to a slide a person can animate: the skill draws, `deck_edit` places the SVG as native PowerPoint shapes, the parts keep the names the drawing gave them, an effect reveals one on a click, and a Morph moves them between two versions. Measured on 2026-11-28 with PowerPoint for Mac 16.115.2 and LibreOffice 26.8.2.

## The copy

schematic-figure is by Jinchen Zhao and Logan Wright (LGW Lab, Yale University), MIT, at [lgwrightlab/schematic-figure](https://github.com/lgwrightlab/schematic-figure). It is not ours. The repository pins it as the submodule `third_party/schematic-figure` at commit `09d8b6e98d04b91de6e8b6632b3356b9fc237417`, and `agent/skills/schematic-figure/` is that commit's `.claude/skills/schematic-figure/` byte for byte: 76 files, 2.6 MB, of which the Latin Modern fonts are 1.1 MB, the drawing engine 0.7 MB and the Blender kits 0.3 MB. Two files are added beside them: `LICENSE` (upstream's, from its repository root) and `SOURCE` (the repository, the commit and the path). The fonts' own licence, the GUST Font License, is inside the folder at `foundation/fonts/`.

`third_party/sync_schematic_figure.py` makes the copy, and with `--check` fails when the copy differs from the pinned commit in any file, has a file upstream lacks, or names another commit in `SOURCE`. CI runs the check. **The copy is never edited.** A change we need goes upstream as a pull request and arrives by moving the pin and running the script. Upstream's second skill, `patent-drawing`, is not bundled; the skill's text mentions it once.

Both agent manifests (`agent/.claude-plugin/plugin.json`, `agent/.codex-plugin/plugin.json`) take every folder under `agent/skills/`, so Claude Code and Codex both get the skill with the `decks` plugin.

## What it needs

| To | It needs | Without it |
|---|---|---|
| Draw anything (`render.mjs`), run its checks (`check.mjs`), view or compare | Node.js 22 or later and a Chromium browser: Chrome, Edge or Chromium, found in the usual places or named by `CHROME`. No `npm install`. | **Nothing is drawn.** The engine runs inside the headless browser. The skill's references can still be read, and an SVG drawn another way is placed by `deck_edit` all the same. A cluster login node usually has no browser: the skill does not work there. |
| 3D parts rendered in Blender (the `blender` route) | Blender 4.x or 5.x | The flat and vector-3D routes still work. |
| Skeletal formulas (`molecule.py`) | Python with RDKit | Everything but molecules. |
| TIFF, EPS and its own PowerPoint export (`export.py`, `svg2pptx.py`) | Python with Pillow, lxml and python-pptx; `pdftops` or Ghostscript for EPS | SVG, PDF and PNG are still written. The plugin needs none of these: it places the SVG itself. |

On this Mac (Node 26.12, Chrome) the engine drew the figures below with no installation step.

## What the unpatched copy lacks

Our nineteen changes to upstream's SVG-to-PowerPoint converter (`foundation/tools/svg2pptx_native.py`: markers, clip paths, fill rules, gradients, text, `currentColor`, `use` and symbols, names, CSS, colours, never failing, exact stroke cuts; `third_party/schematic-figure-patches/`, upstream as [lgwrightlab/schematic-figure#1](https://github.com/lgwrightlab/schematic-figure/pull/1)) are **not** in the bundled copy. So the skill's own `python tools/svg2pptx.py --native` still drops clip paths and draws what the patches fix wrongly. That does not reach a deck made through the plugin: `deck_edit` converts with the plugin's own converter (`crates/svgshape`), and the guide tells agents never to point the skill's `svg2pptx.py` at a deck that exists (it writes a new deck). Nothing else in the skill is affected by the patches.

## What the skill's SVG is made of, and what becomes of each

Read from the engine's source and from eight real outputs: the two engine demos in the test set (`svg/testset/upstream-engine/`) and six schematics agents drew with the skill in earlier eval runs.

| The engine writes | On the slide |
|---|---|
| `data-part="…"` on a group or a shape: what the part is called (`L.group(parent, {part: "flowering"})`, or a library part's own name: `arrow`, `cell`, `laser`) | The group's or shape's name. A name wrapped around one ready-made part (`{part: "arrow-1"}` around the engine's `arrow`) is that part's name. |
| `data-name` on the `<svg>`: the figure's name | The figure's group's name. |
| One wrapper `<g id="root">` around everything, and panel groups (`data-panel`) | No group of their own: the parts are the figure's own children, so placing them loose (below) puts the parts on the slide, not one wrapper. |
| A page rectangle, `data-role="background"`, white (left out by `render.mjs --transparent`) | A rectangle named `background`. For a slide, render with `--transparent`. |
| `<text>` with one `<tspan>` per line, Arial, italics and subscripts as spans; a halo as `paint-order="stroke"` | Live text boxes, named `Text: <the text>`. |
| `rect` (with `rx`), `circle`, `ellipse`, `line`; `polygon`, `polyline`, `path` | Rounded rectangles, ovals and lines as such; freeforms. |
| Arrows: a shaft path and a filled head polygon in a group `arrow` (no SVG markers) | A group of two freeforms. |
| Linear gradients | The same gradient. |
| Radial gradients (`cell`, `sphere`, shaded ovals of the illustrated finish) | Exact on a round shape. On an oval, or stretched by a transform, the gradient is an ellipse on the slide, which neither PowerPoint nor LibreOffice draws: **the figure stays a picture**. |
| Clip paths | Cut exactly into the shapes. |
| A glow (`blur` of the shape merged under it: beams) | In one plain colour, a shadow of that colour with no offset. Otherwise a blurred copy of the shape under it (`a:blur`), which PowerPoint draws as the SVG does; LibreOffice draws no blur, so the plugin's own renders show the shape without its glow. |
| A drop shadow | An outer shadow. |
| A plain blur, a blend mode (`mix-blend-mode`), a mask that fades (the evanescent field in `bio-motors-trees`) | Nothing native draws them: **the figure stays a picture**, and the answer says which. |
| Pictures (`L.image`, a Blender render), inlined as data | A picture inside the group. |

Of the eight, six become native shapes when asked: `demo` with its three glows (it was a picture while a glow was dropped) and five of the six agent-drawn schematics. `bio-motors-trees` stays a picture: 1,123 objects is over the cap of 800, and it has a fading mask. The sixth agent-drawn schematic stays one too: it used the illustrated finish on two ovals.

**The glow, measured.** PowerPoint's `a:blur` with `grow="1"` on bars of four radii blurs like a Gaussian whose standard deviation is a third of the radius (2.97 to 3.05 across the four), so a glow of standard deviation σ is written with radius 3σ. Beside the original, PowerPoint's render of `demo` shows the beams' halo with its soft ends; with the glow written as a shadow in the gradient's mean colour it was visibly weaker, which is why a gradient shape gets the blurred copy.

**What an agent is told** (the guide and the `decks` skill): draw in a folder of the workspace; for a figure whose parts will be animated or edited, give each thing a named group and keep the finish flat (plain fills, linear gradients); place the SVG with `add_picture`, `as: "shapes"`; never use the skill's own `svg2pptx.py` on an existing deck.

## The whole path, in real PowerPoint

Two versions of one schematic were drawn with the bundled engine (`node …/foundation/tools/render.mjs --fig figure/figure.js --root . --transparent`): three boxes and two arrows, each in a group named with `{part: …}`; in the second version the last box sits lower and is red, and the arrow to it bends. A live daemon with this plugin then:

1. placed version 1 on one slide and version 2 on the next with `add_picture`, `as: "shapes"`, `"group": false`: five loose parts each (`!!cool-night`, `!!flc`, `!!flowering`, `!!arrow-1`, `!!arrow-2`), seven shapes and three live text boxes, nothing dropped;
2. gave the second slide `"transition": "morph 1.5s"`; `deck_read` lists each part paired with its namesake by its `!!` name (`flowering` moved 0.62 in down);
3. placed version 1 once more on a third slide as one group, and added `click: fade-in #14 0.5s` to its `flowering` part;
4. `check_deck`: nothing to fix on the figure (it does point out that the two Morph slides have different titles, which this probe leaves as they were).

PowerPoint opened the deck in 1.2 s with no repair prompt. Its own movie export shows the Morph: `flowering` moves down while its colour blends from green to red, the other boxes stay, and on the third slide the `flowering` part is not there until its click.

![Four frames of PowerPoint's movie: the last box moves down and turns from green to red while the rest stays](img/schematic-morph-film.png)

By script, PowerPoint ungrouped the third slide's figure, recoloured the `flowering` part, added an effect of its own to it and saved: the plugin's effect on the part is still in the saved file beside PowerPoint's.

**Why loose parts.** A first film compared three ways of placing the two versions. In one group each, PowerPoint pairs the two groups and stretches a ghost of the old picture into the new one. With the parts loose on the slide, each part is paired with its like and moves, with plain names and with `!!` names alike in that film. PowerPoint pairs plain shapes by kind and content, not by name (the timing contract's R34), so two versions of a part that differ too much would not pair; a `!!` shape pairs with its namesake whatever changed, and with nothing else. So `"group": false` puts the drawing's top-level parts loose and calls each of them the SVG named `!!<name>` (never two alike: a second one gets a number); parts with made-up names keep them. A drawing that is one group is opened into its parts first. A part inside another part stays inside it and moves with it, because Morph pairs top-level objects only: in the designed figure above the two rows would be the loose parts, not the genes and plants inside them. A thing that is to move on its own has to be drawn directly under the figure. A part whose own content changes shape (the arrow that bends) is stretched and cross-faded, as Morph does with any two different freeforms.

## A designed figure, on a slide

The probe figure above is three boxes on purpose. This one is drawn to be shown: the same pathway on a warm and on a cool night, with the skill's library at slide sizes ([examples/flc-mechanism/figure.js](examples/flc-mechanism/figure.js): 28 words, labels of 14 to 18 pt, every thing a talk might reveal in a named group, flat fills). The skill's own gate is green on it. Through a live daemon it went onto a new slide as 91 native shapes and 17 live text boxes, nothing dropped, its two rows as the parts `warm-night` and `cool-night`, and the cool-night row fades in on a click. `check_deck` first found two of its labels too pale on their coloured bands (it reads a label against the shape under it); they were darkened in the figure's source, and the check then found nothing to fix. PowerPoint opened the deck in 0.7 s with no repair prompt, and this is its own export of the slide:

![The slide as PowerPoint renders it: two rows, a warm night with FLC low and FT on and the plant in flower, a cool night with FLC high holding FT off and the plant still a rosette](img/schematic-slide-powerpoint.png)

By script PowerPoint then ungrouped the figure, added an effect of its own to the cool-night row and saved; the plugin's effect is still there beside it and all 17 labels are still text boxes. `crates/svgshape/tests/convert.rs` holds this figure to that outcome.

## Agents, with only the bundled skill

The schematic tasks used to pass because this Mac has a personal copy of the skill under `~/.claude/skills`, which Codex found too. `tests/evals/run.mjs --skill bundled` rules that out: the agent gets this checkout's `agent/skills` as project skills and none of the person's own (Claude starts without the user's settings and their skills; Codex starts with an empty home folder beside its own configuration), and the grader requires that the schematic-figure files the agent read are the workspace's and that no other copy was read. One run each, on the build before the `!!` names and the `--transparent` hint:

| Task | Claude (`sonnet`) | Codex (`gpt-6.1-sol`) |
|---|---|---|
| h: use the skill to draw a simple schematic and put it on slide 2 | pass (14 tool calls, 56 s, $0.32) | pass (85 tool calls, 351 s, 2.8 million tokens) |
| n: draw it with the skill, place it as editable shapes, one box appears on a click | pass (22 tool calls, 67 s, $0.48) | pass (50 tool calls, 182 s, 1.1 million tokens) |

What each did, from its transcript and its deck:

- **All four** read the skill from the workspace copy (Claude 3 and 6 of its files by path, Codex 30 and 43), drew in `figures/<name>/` in the workspace, named their parts in `figure.js` as the guide asks (`cool-night`, `flc` or `more-flc`, `flowering` or `flowering-later`, in n also `arrow-1` and `arrow-2`), and placed the SVG with `add_picture`, `as: "shapes"`: one group of native shapes with live labels, no picture. None ran the skill's own `svg2pptx.py`.
- **Task n:** Claude put the entrance on the `flowering-later` part and on the arrow that leads to it; Codex on the `flowering-later` part. Both rendered the slide's two states afterwards.
- **Codex in h** reported that the local Chrome renderer had stalled and went on with another installed browser; the figure then passed the skill's draft checks. Why Chrome stalled was not looked into (its home folder was the empty one).
- Three of the four left the white page rectangle (`background`) under the figure. The guide and the `decks` skill now say to render with `--transparent`; that sentence was written after these runs.
- Codex's own configuration folder is the real one (its login is there). It lists Codex's system skills and one of the person's (`scientific-writing`), none of them schematic-figure; the grader records the list.

These are quick drafts, as the prompts ask ("a quick draft is fine"): boxes, arrows and labels. They show the path works for an agent with only the bundled skill. They do not show that an agent draws a figure as good as the one above unasked; no eval measures that.

## Not verified

- No person drew with the bundled skill and then edited the result by hand in PowerPoint; PowerPoint for Windows and for the web; Chimaera's own viewer.
- The Blender route, molecules and the skill's TIFF, EPS and PowerPoint exports were not run from the bundled copy.
- A machine without Node or a browser: what the table says for it is read from the skill's code (it throws "No Chromium browser found"), not tried.
- The skill installed through the card's Install button and loaded as a plugin skill by Claude Code and Codex: the eval gives it to the agents as a project skill.
