# SVG on a slide: native shapes or a picture

Groundwork for stage A5 (icons and drawn figures as real PowerPoint shapes). Nothing here writes into a deck from the plugin yet: this is the measurement, the converter patches, and the rule the later insert tool applies. Measured on 2026-11-28 with LibreOffice 26.8.2, resvg 0.47 and PowerPoint for Mac 16.115.2.

## In short

- **Line icons convert exactly, once the converter reads the root `<svg>`.** Upstream's converter ignores presentation attributes on the root element, where Lucide and most icon sets put `fill="none" stroke="currentColor"`: all 20 test icons came out as black blobs, and the converter counted nothing as dropped. With the patches they match the original (0 to 0.9% of the drawn pixels in LibreOffice, 0.00% in PowerPoint), and so does every sampled icon from Health Icons, Tabler, Phosphor and Material Symbols.
- **Science icons mostly convert.** On a sample of the full-colour drawings in the two science packs, 31 of 40 Bioicons and 24 of 30 Reactome icons become native shapes that match the original in PowerPoint (median 1.3% and 0.01% of drawn pixels). The rest stay pictures: too many objects, an elliptical gradient, or a mask that is a real fade. Before the last seven patches it was 24 and 18.
- **Plots convert well, with live text.** Four of the five test plots are native after the patches (a heatmap's image is kept, math text stays on one line), and in real PowerPoint their labels sit where the original has them (median offset 0 px vertically at 1600 px slide width). A plot that draws every point (1,500 points, 1,547 objects) is over the cap and stays a picture.
- **Flat schematics convert well; shaded art does not, and says so.** Arrowheads are drawn from the marker's own geometry, non-convex clips are baked into the shapes, gradient transforms are applied. What still has no PowerPoint form (glow, masks, text used as a clip, patterns) is counted, and the rule keeps those figures as pictures.
- **An SVG kept as a picture works in PowerPoint.** No repair prompt; PowerPoint and LibreOffice both draw the SVG itself, not the PNG fallback. PowerPoint draws eleven SVG features wrongly (list below); matplotlib writes none of them.
- **A negative line spacing makes PowerPoint for Mac unable to open a deck, and upstream's converter writes one.** For matplotlib math text (a raised glyph placed by its own `y`) upstream writes `<a:lnSpc><a:spcPct val="-13780"/>`. A single-slide deck holding it never opens, and PowerPoint then opens nothing else until restarted; inside a larger deck the PDF export writes nothing and the presentation closes. Reproduced twice. The patched converter keeps such a label on one line and checks every value against its range: its decks open, including single slides of 1,123 and 1,547 objects and the whole 39-slide set. Size was not the cause.
- **PowerPoint blends gradients in linear light, SVG in sRGB.** A two-colour gradient that is exact in LibreOffice was 25% off in PowerPoint (a teal to yellow ramp with a sand middle instead of olive). Patch 0018 writes in-between stops so PowerPoint draws the SVG's colours; LibreOffice is unchanged.

## What was measured

The fixed test set is `svg/testset/` (39 SVGs, 0.6 MB with its generators): 2 controls, 20 Lucide icons (stroke icons, ISC), 5 filled icons, 5 matplotlib plots with live text, 5 schematic figures written to exercise markers, clip paths, gradients, filters and text layout, and 2 figures made by upstream's own engine. `svg/measure.py` converts each file to a one-slide deck, renders the deck (LibreOffice to PDF, `pdftoppm` to PNG at 1600 px), renders the original SVG with resvg into the same box, and compares. Details and the noise floor are in [svg/README.md](../svg/README.md).

- **Graphics differ**: share of the drawn pixels (labels left out) that differ by more than 48 levels after a 1 px blur. Identical shapes score 0.0. This is the number to read. The label regions come from the original SVG alone (resvg's render with and without its `<text>`, grown by 4 px), so two converters are scored over the same pixels. Only the figure's box is scored; ink outside it is reported separately and was zero everywhere.
- **All pixels differ**: the same over the whole figure box. Text drawn by two renderers alone scores about 1 (LibreOffice sets labels 1 to 3 px lower than resvg), so a faithful plot scores about 1.7.
- **Dropped, counted**: the converter's own `warn` counter. **Visible approximations**: its `approx` entries that change the look. **Dropped, not counted**: what the harness finds in the SVG but not in the deck, independently of the converter.
- **Rule**: what `svg/choose.py` decides from the converter's report alone.

LibreOffice stands in for PowerPoint in this table: it cannot tell us where PowerPoint puts a label to the pixel, and it opened without complaint the deck that PowerPoint cannot open. The patched converter's decks were therefore scored in real PowerPoint too: see "In real PowerPoint" below.

## Before and after the patches

"Before" is the pinned upstream converter (`third_party/schematic-figure` at `09d8b6e9`), "after" the same with the nineteen patches of `third_party/schematic-figure-patches/` applied.

| File | Objects | Dropped, counted | Visible approximations | Graphics differ (%) | In PowerPoint, after (%) | Label offset in PowerPoint (px: x, y) | Rule |
|---|---|---|---|---|---|---|---|
| icons: 20 Lucide | 1 to 11 | 0 → 0 | 0 → 0 | 61.54 to 83 → 0 to 0.89 | 0 | no text | shapes (wrongly) → shapes |
| control/labels | 6 | 0 → 0 | 0 → 0 | 0.08 → 0.08 | 0 | 0, -2 | shapes → shapes |
| control/rects | 5 | 0 → 0 | 0 → 0 | 0 → 0 | 0 | no text | shapes → shapes |
| icons-filled/cell | 8 | 0 → 0 | 0 → 0 | 0 → 0 | 0 | no text | shapes → shapes |
| icons-filled/flask | 6 | 0 → 0 | 0 → 0 | 0.01 → 0.01 | 0 | no text | shapes → shapes |
| icons-filled/mitochondrion | 3 | 0 → 0 | 0 → 0 | 0 → 0 | 0 | no text | shapes → shapes |
| icons-filled/mouse | 7 | 0 → 0 | 0 → 0 | 0 → 0 | 0 | no text | shapes → shapes |
| icons-filled/petri-dish | 9 | 0 → 0 | 0 → 0 | 0 → 0 | 0 | no text | shapes → shapes |
| plots/grouped-bars | 123 | 0 → 0 | 0 → 0 | 3.48 → 3.48 | 2.15 | 0, 0 | shapes → shapes |
| plots/heatmap | 111 → 113 | 2 → 0 | 0 → 0 | 77.58 → 2.22 | 1.47 | 0, 0 | picture → shapes |
| plots/kaplan-meier | 72 | 0 → 0 | 0 → 0 | 3.33 → 2.82 | 2.29 | 0, 0 | shapes → shapes |
| plots/two-panel | 128 | 0 → 0 | 10 → 0 | 32.46 → 18.64 | 16.19 | -1, 0 | picture → shapes |
| plots/volcano | 1,547 | 0 → 0 | 2 → 3 | 13.56 → 11.69 | 11.63 | 0, 0 | picture → picture |
| schematics/clips | 46 → 55 | 5 → 1 | 0 → 0 | 57.93 → 23.51 | 23.5 | 0, -1 | picture → picture |
| schematics/gradients-effects | 31 → 37 | 3 → 3 | 6 → 6 | 40.09 → 19.26 | 13.85 | 0, 0 | picture → picture |
| schematics/illustrated-cell | 208 → 192 | 2 → 1 | 29 → 18 | 18.08 → 15.45 | 9.4 | 0, -1 | picture → picture |
| schematics/markers | 36 → 60 | 0 → 0 | 20 → 0 | 24.82 → 0.34 | 0.01 | 0, 0 | picture → shapes |
| schematics/pathway | 66 → 82 | 0 → 0 | 17 → 0 | 4.37 → 0.23 | 0.02 | 0, -1 | picture → shapes |
| upstream-engine/bio-motors-trees | 1,123 | 2 → 2 | 0 → 0 | 1.01 → 0.96 | 1.23 | 0, 0 | picture → picture |
| upstream-engine/demo | 223 | 3 → 3 | 0 → 0 | 9.08 → 9.08 | 10.01 | 1, 0 | picture → picture |

"Graphics differ" is LibreOffice's render before → after; the next column is PowerPoint's render of the same after deck. Every label is live text before and after (before, 10 of `two-panel`'s 31 labels and 2 of `volcano`'s 24 were split one glyph to a line). `volcano` stays a picture twice over: three dashed strokes cross a clip edge (the reason the rule gives, since it reads approximations before it counts objects), and it has 1,547 objects. Both tables in this document are printed by `svg/tables.py` from the run folders, so the numbers are the runs'.

Notes on the harness's independent column. For the 33 files the rule sends to native shapes it is empty after the patches, except for three readings of its own: `two-panel` reports "live text 26 of 31", because the patched converter writes a mathtext label in reading order ("Dose (μM)") while the harness matches the SVG's document order ("Dose (M)μ"): the labels are live and whole. `markers` and `pathway` report "fills the SVG lacks", and `kaplan-meier` "strokes", because a drawn arrowhead is a filled shape where the SVG's line has no fill, and a stroke cut exactly at a clip edge is written as its filled outline: those are the arrowhead and the cut line, not faults. For the six files that stay pictures it still lists what the converter also counts (filters, the pattern, and in `illustrated-cell` shapes hidden entirely by their clip).

What the rule decides over the 39 files: before, 29 as shapes (20 of them the broken icons) and 10 as pictures; after, 33 as shapes and 6 as pictures, and every one of the 33 is within 3.5% graphics difference except `two-panel` (18.6% in LibreOffice, which lowers a whole line that holds a superscript; 16.2% in PowerPoint, where the labels sit about right and the remainder was not tracked down).

Pictures, each row `original | before | after`:

- Icons: [img/shapes-icons.jpg](img/shapes-icons.jpg)
- Plots (heatmap, two-panel, Kaplan-Meier): [img/shapes-plots.jpg](img/shapes-plots.jpg)
- Schematics (markers, pathway, clips, gradients and effects, illustrated cell): [img/shapes-schematics.jpg](img/shapes-schematics.jpg)
- Upstream's own figures: [img/shapes-upstream.jpg](img/shapes-upstream.jpg)

Every file's picture and the full reports are rebuilt by the commands in [svg/README.md](../svg/README.md); they are not in git.

## What the patches change

Nineteen patches against upstream, one topic each except the last, in [third_party/schematic-figure-patches/](../third_party/schematic-figure-patches/README.md) with a description per patch ready for an upstream pull request. Upstream is a pinned submodule and is never edited; `apply.py` applies the patches to a copy. The maintainer decided to send them: they are upstream as one pull request of nineteen commits, [lgwrightlab/schematic-figure#1](https://github.com/lgwrightlab/schematic-figure/pull/1), opened 2026-11-28. Until it is merged the plugin must use a patched copy; when it is, the submodule moves to the merged commit and the patch files that landed are deleted.

| Patch | What it fixes | Graphics differ, before → after |
|---|---|---|
| 0001 markers | Arrowheads and other markers drawn from the marker's own geometry (start, mid, end), grouped with their line. Upstream draws every marker as one fixed triangle, so a T-bar (inhibition) reads as an arrow. | markers 24.8 → 0.36, pathway 4.4 → 0.25 |
| 0002 clip-paths | Non-convex, compound, nested, transformed and bounding-box clips baked into the geometry by a polygon boolean in plain Python; clips with no effect detected. | clips 57.9 → 23.5 (the rest is text used as a clip, counted) |
| 0003 fill-rule | Fills rebuilt where nonzero and evenodd differ. | |
| 0004 gradients | `gradientTransform`, the true gradient line in the box, `href` inheritance, reflect and repeat. | gradients-effects 40.1 → 19.3 |
| 0005 text | `dx`, tspan styles, mathtext kept on one line, `dominant-baseline`, halos. | two-panel 32.5 → 18.6 |
| 0006 root paint, currentColor, theme | Paint on the root `<svg>`, `currentColor`, and an optional mapping of a colour to a theme colour (`--theme-color currentColor=tx1`), so an icon follows the deck's theme. | Lucide icons 61 to 83 → 0 to 0.9 |
| 0007 use, symbol, nested svg, images | `<use>` of a symbol, nested svg, mirrored images (matplotlib's `imshow`) kept with `flipV`. | heatmap 77.6 → 2.2 |
| 0008 names | Shape and group names from `inkscape:label`, `aria-label` and `<title>`, so parts can be addressed and animated. | |
| 0009 css and dropped counts | `<style>` rules with simple selectors, custom properties and `var()`, the `font` shorthand, and counts for what is still dropped (filter primitives beside a shadow, dash offsets, non-uniform stroke scale). | |
| 0010 colours | The full CSS colour names, `hsl()`, modern `rgb()`, `#rgba`. Upstream knows 28 names and draws any other as black without a count; an unknown paint is now counted and not drawn. | |
| 0011 never fail, ranges | A zero viewBox or any exception inside a figure is counted instead of raised; objects outside the DrawingML coordinate ranges are dropped and counted. | |
| 0012 percent-encoded ids | `url(#%E5%90%8D…)` found when the id is the decoded text (Illustrator with non-Latin layer names). | |
| 0013 evenodd is exact | PowerPoint fills a freeform with several subpaths by even-odd alternation, as LibreOffice does (checked in PowerPoint), so an `evenodd` path is exact and no longer counted; large nonzero paths are rebuilt up to 40,000 points. | 7 of 40 sampled Bioicons no longer refused |
| 0014 root viewport | The drawing is cut at the root viewport, as SVG does: many exported icons have ink outside their viewBox. | 12 of 40 sampled Bioicons had ink outside their viewBox |
| 0015 strokes cut exactly | A solid stroke crossed by a clip is written as its filled outline, so nothing shows past the edge (it loses line restyling; dashed strokes stay counted). | |
| 0016 masks as clips | A mask made only of opaque white and black shapes is a clip in disguise and is applied as one; real fades stay `mask dropped`. | Reactome t3-t4 40.2 → 0.06 |
| 0017 many-stop gradients | A gradient with more than 100 stops was dropped under a wrong warning. | |
| 0018 sRGB blend | In-between stops so PowerPoint, which blends stops in linear light, draws the colours SVG defines (within 2 levels of 255, at most 100 stops per gradient; `color-interpolation` is ignored, as other renderers ignore it). | Reactome dcp1 in PowerPoint 25.1 → 0.0 |
| 0019 review fixes | From the review of 0012 to 0018: hidden content inside a mask or clip paints nothing; the root viewport always cuts, whatever its `overflow`; a shadow reaching past the edge is counted; the polygon boolean has a point budget (20,000 an object, 100,000 a figure) and counts what it leaves uncut; an id matches exactly before it is percent-decoded. | |

Not done: a per-group fallback to a picture (the smallest group that cannot be drawn kept as a picture while the rest stays native). Upstream's only rasteriser is headless Chrome driven for whole figures, and a per-group use of it could not be made solid, so text clips, masks, glow and blur stay counted in `warn` and the whole figure becomes a picture. In the plugin this is easier than upstream: it already has a rasteriser.

Tried and dropped: an axis-aligned elliptical radial gradient through `a:tileRect`. PowerPoint for Mac does not stretch the gradient with the tile, so elliptical radial gradients stay counted and such figures stay pictures.

## The rule

`svg/choose.py`, a pure function of the converter's report, tested in `svg/tests/test_choose.py`:

```python
from svg.choose import choose
c = choose({"stats": {...}, "warn": {...}, "approx": {...}})   # what build_slide returns
c.mode      # "shapes" or "picture"
c.reason    # "shapes: 57 shapes, 54 live text boxes, 2 pictures, nothing dropped"
            # "picture: native shapes would drop glow filter (blur + merge) dropped x2, mask dropped"
            # "picture: 1,547 objects is over the 400 a slide stays easy to edit with"
```

Native shapes only when (1) the converter dropped nothing, (2) every approximation it made is on a short list of ones nobody sees, and (3) it made at least one object and no more than the cap. Otherwise the SVG is kept as a picture (`asvg:svgBlip` beside a PNG fallback). Asking for shapes never forces a lossy conversion; asking for a picture always gets one (plots default to a picture in the plan); a report that carries an error is a picture.

The list in (2) is an allowlist of one (`SMALL_APPROX`: a dash pattern's phase). Every other approximation stops native shapes, including one the rule has never heard of, so a converter that learns a new shortcut cannot slip it past the rule. This is deliberately strict: group opacity pushed down to children, or a rounded rectangle with elliptic corners, sends a figure to a picture although it often looks the same. Loosening it is a later choice with examples in hand.

**The rule is only as good as the converter's counting.** It reads the report and nothing else. On the unpatched upstream converter it says "shapes: nothing dropped" for all 20 Lucide icons, which are in fact drawn as black blobs, because upstream counts nothing there. The patches close every silent loss found so far: on this test set the harness's independent column is empty after them (apart from its two reading artefacts), and the review of this work found further ones (colour names drawn black, filter primitives beside a shadow, coordinates out of range, a crash on CSS custom properties) that patches 0009 to 0011 now count. That is evidence, not proof, that nothing else is dropped silently. So the rule ships with the patched converter or not at all, and a later insert tool should keep the harness's independent check as a test on the converter it bundles.

**The cap: 400 objects** (shapes, text boxes and pictures; groups are not counted). On the test set, icons make 1 to 11 objects, flat schematics 37 to 82, plots 72 to 128, a shaded illustration 192 to 223, and two files are over 1,000 (a 1,500-point scatter, a dense figure from upstream's engine). PowerPoint opens and exports both, so the cap is about what stays pleasant to select, edit and animate, not about what PowerPoint can load. Nothing in the set lies between 223 and 1,123, so 400 is a choice inside that gap, taken from the plan's figure: it has not been tuned by editing figures of 300 to 800 shapes in PowerPoint.

## SVG as a picture

`svg/picture/svg_picture.py` writes the structure PowerPoint itself writes (python-pptx refuses SVG): a `p:pic` whose blip embeds the PNG fallback and carries the `asvg:svgBlip` extension pointing at the SVG part. Twenty-eight probe SVGs, each isolating one feature, were put on slides twice: with an honest fallback, and with a fallback marked by a magenta frame so that any render shows which of the two an app drew. Full table: [svg/picture/README.md](../svg/picture/README.md).

- **PowerPoint for Mac 16.115.2**: both decks open with no repair prompt. In the slide show (its movie export) and in its PDF export it draws the SVG itself on all 28 slides, never the fallback. In the PDF each SVG picture is a 300 ppi raster of PowerPoint's own render, not vector.
- **LibreOffice 26.8**: also draws the SVG itself, never the fallback. The plan assumed LibreOffice shows the fallback; it does not.
- So the PNG fallback is what older apps show, and the look in PowerPoint is PowerPoint's SVG renderer's.

Drawn right by PowerPoint: gradients with transforms and spread methods, clip paths, masks, blur, glow, colour matrices, the blur + offset + merge shadow, patterns, markers, `<use>`, embedded images, `<style>` blocks, `currentColor`, nested svg, and a matplotlib plot with live text.

Drawn wrongly by PowerPoint (`svg/picture/features.py` reports each with what to change; picture: [img/svgpic-powerpoint-wrong.png](img/svgpic-powerpoint-wrong.png)):

| Feature | What PowerPoint does |
|---|---|
| `feDropShadow` | the whole element carrying the filter is not drawn |
| `textPath` | the text is not drawn |
| `foreignObject` | not drawn (resvg neither, so the fallback is wrong too) |
| CSS `var(--x)` | black (resvg too) |
| external `<image>` URL | not drawn |
| `mix-blend-mode` | ignored |
| `paint-order` | ignored: a text halo covers the letters |
| `vector-effect="non-scaling-stroke"` | ignored, the stroke scales |
| `dominant-baseline` other than alphabetic | ignored: the label shifts vertically |
| per-glyph `rotate` on text | ignored |
| radial gradient focus (`fx`, `fy`) | ignored, drawn centred |

A missing or web font falls back to a sans-serif, so label widths change. The earlier list of suspects (filters, masks, foreignObject, external fonts) was half right: masks and most filters are fine, `feDropShadow` and `textPath` are the ones that lose content.

## In real PowerPoint

PowerPoint for Mac 16.115.2 on macOS 27.2, scripted with AppleScript: each deck opened in the background, exported with `save as PDF` beside itself, and closed by name without saving. The PDF was scored by the same harness (`--rendered-pdf`) against the same resvg reference; the numbers are in the table above.

Every deck from the final converter (all nineteen patches) opened and exported: one deck per test group, all 39 files in one deck (39 pages), the 1,123-object and 1,547-object figures each alone on a slide, one deck per pack for the 108 sampled icons below, and two gradient probes, one of them a gradient with 100 stops. "Opened" means the deck appeared in PowerPoint's list of open presentations within seconds of `open` and its export wrote the PDF; a repair prompt would have stopped the script, as the file-access prompt did once. Nobody watched the screen.

PowerPoint is the closer of the two renderers on almost every file. Labels: the median offset from the original is 0 or 1 px on every file except the five-label control (2 px high), at 1600 px slide width (1 px is 0.6 pt on a 13.33 inch slide); single labels are up to 3 px off, and one in `two-panel` 7 px. The superscript labels that LibreOffice lowers sit right ([img/shapes-two-panel-powerpoint.jpg](img/shapes-two-panel-powerpoint.jpg): original, patched in LibreOffice, patched in PowerPoint).

Three things only PowerPoint could show:

- **Gradient colours.** PowerPoint interpolates between gradient stops in linear light, SVG and LibreOffice in sRGB. Before patch 0018 an icon with one teal to yellow gradient scored 0.0% in LibreOffice and 25.1% in PowerPoint; after it, 0.0% in both ([img/shapes-gradient-blend-powerpoint.jpg](img/shapes-gradient-blend-powerpoint.jpg): top before, bottom after; original, LibreOffice, PowerPoint). A sheet of gradients beside strips of the expected colours matches in PowerPoint by eye (it was not scored), and so does a gradient written with the full 100 stops.
- **Fill rule.** A freeform with several subpaths is filled by even-odd alternation in PowerPoint, as in LibreOffice, whatever the winding (one probe, looked at, not scored). So `evenodd` paths are exact, and overlapping `nonzero` subpaths are what must be rebuilt (0003, 0013).
- **Tile rectangles do not stretch a radial gradient** (one probe, looked at), which is why the elliptical-gradient patch was dropped.

## Real icons from the packs

A fixed sample from the six packs built after the first measurement (every n-th icon by name; 108 files), converted with the nineteen patches. "Native" is what the rule decides. The three figures are the median, the 90th percentile (nearest rank) and the worst "graphics differ" over the native icons, against resvg's render of the SVG.

| Pack | Sampled | Native | LibreOffice (%) | PowerPoint (%) | Kept as pictures because |
|---|---|---|---|---|---|
| Bioicons | 40 | 31 | 1.22 / 5.27 / 10.06 | 1.27 / 5.22 / 9.18 | 6 have 401 to 1,636 objects, 1 has an elliptical radial gradient, 1 a gradient id the converter cannot resolve, 1 group opacity over its children |
| Reactome | 30 | 24 | 0.04 / 0.77 / 3.17 | 0.01 / 0.29 / 0.97 | 4 have an elliptical radial gradient, 2 have a mask that is a real fade |
| Health Icons | 12 | 12 | 0 / 0 / 0 | 0 / 0 / 0 |  |
| Material Symbols | 12 | 12 | 0 / 0 / 0 | 0 / 0 / 0 |  |
| Tabler | 12 | 12 | 0 / 0.35 / 0.64 | 0 / 0 / 0 |  |
| Phosphor | 2 | 2 | 0 / 0 / 0 | 0 / 0 / 0 |  |

With the first eleven patches the same sample gave 24 native Bioicons and 18 native Reactome icons; patches 0012 to 0018 came from what those icons showed, and 0019 from the review of them. The worst native Bioicons scores are thin outlines a fraction of a pixel off, not missing parts ([img/shapes-real-icons.jpg](img/shapes-real-icons.jpg): original and converted for four of them). Only two Phosphor icons were sampled because the sampling kept one file per name across its six weights. The sample was taken from the packs as first built; the later rebuild changed which icons are excluded, not the drawings.

Bioicons is the set where the cap matters: 6 of the 40 sampled icons are detailed drawings of 401 to 1,636 objects. Those go onto a slide as SVG pictures.


**What made PowerPoint hang.** The unpatched converter's `plots/two-panel` slide, and only that one of the 39: 58 paragraphs with a negative line spacing (`a:spcPct` down to -13780), which upstream derives from the upward step between math-text glyphs. As a single-slide deck it never appeared after `open`, and PowerPoint opened no other file afterwards (an untitled window with no presentation is left behind) until it was quit and started again. Inside a 5-slide or 39-slide deck the deck opened, `save as PDF` returned at once and wrote nothing, and the presentation closed by itself. Seen twice, the second time on purpose with one slide at a time; the other four unpatched plots opened and exported. The schema's range for that value starts at 0, and patch 0011 now refuses to write anything outside its range.

To repeat the scoring:

```sh
python third_party/schematic-figure-patches/apply.py /tmp/svgm/patched
python svg/measure.py --out /tmp/svgm/after --converter /tmp/svgm/patched/tools --combined-deck /tmp/svgm/svgm-after.pptx
# open svgm-after.pptx in PowerPoint, File > Export > PDF beside it, then
python svg/measure.py --out /tmp/svgm/after-ppt --converter /tmp/svgm/patched/tools \
  --rendered-pdf /tmp/svgm/svgm-after.pdf --renderer-name powerpoint --slide-order /tmp/svgm/svgm-after.slide-order.json \
  --compare /tmp/svgm/after
python svg/tables.py testset --before /tmp/svgm/before --after /tmp/svgm/after --powerpoint /tmp/svgm/after-ppt
```

## Not verified

- In PowerPoint the patched decks were checked through its PDF export and the harness's numbers, plus a look at the plots, two gradient sheets and the icons that scored worst. Text outlines and halos, flipped pictures and the radial gradient mapping were not each inspected by eye, and nothing was edited by hand in PowerPoint (ungrouping, recolouring, animating a part).
- What resvg takes for truth where renderers differ: a fragment written with percent-encoding (`url(#my%20grad)`) is resolved by the converter, as browsers do, and not by resvg, so such an icon scores as different although it is drawn as a browser draws it.
- Very large paths: one object of more than 20,000 points, or a figure needing more than 100,000 in cuts, is left uncut and counted, so it becomes a picture; the budget keeps the slowest measured object under 3 s and was not tuned further.
- Whether other out-of-range values also hang PowerPoint. One was found (negative line spacing); patch 0011 keeps every value it writes inside its DrawingML range, but only that one was tried in PowerPoint.
- PowerPoint for Windows and PowerPoint on the web, for both the SVG picture and the converted shapes. PowerPoint's editing view as distinct from the slide show. "Convert to Shape" on an SVG picture.
- Chimaera's own viewer on any of these decks.
- The cap of 400 (see above).
- The test schematics were written for this measurement by the same session that wrote the patches. The pack icons are the independent check: the first eleven patches were not written against them, and the last seven were written from a sample of 108, so the other 18,000 icons in the packs are the untested ones.
- Exporting from PowerPoint into a folder it has not been given access to raises a "Grant File Access" prompt and blocks it until someone answers; scripted checks must export into a folder that has already worked.
