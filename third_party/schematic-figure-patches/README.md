# Patches to upstream's SVG to native PowerPoint converter

These are proposed changes to `svg2pptx_native.py` in [lgwrightlab/schematic-figure](https://github.com/lgwrightlab/schematic-figure) (MIT), the converter that turns an SVG into native PowerPoint shapes, live text boxes and groups. The project is not ours: it is pinned as the submodule `third_party/schematic-figure`, and that copy is never edited in place. Each patch here is one topic, written as a commit for upstream's maintainers; whether any of them is sent upstream as a pull request is the maintainer's decision. Nothing here has been sent, filed or discussed with the authors.

Base commit: `09d8b6e98d04b91de6e8b6632b3356b9fc237417` ("Release the schematic-figure skill"). The patches apply in order with `git am` (or `git apply`) to that commit, each after the ones before it. Every patch touches only `.claude/skills/schematic-figure/foundation/tools/svg2pptx_native.py`, adds no dependency (lxml, python-pptx and Pillow as before) and keeps the converter's rule that it never fails the conversion.

## Using them

`apply.py` (standard library and the `git` program) copies the submodule's `foundation/tools` and `foundation/fonts` folders to a destination and applies every patch with `git apply`, stopping with exit status 1 at the first that does not apply. It prints the folder that holds the patched converter:

```sh
python third_party/schematic-figure-patches/apply.py /tmp/patched            # -> /tmp/patched/tools (a new folder,
                                                                              #    or one apply.py made before)
python third_party/schematic-figure-patches/apply.py /tmp/patched --upto 4   # only 0001 to 0004
python svg/measure.py --converter /tmp/patched/tools --out /tmp/after --compare /tmp/before
```

The series was sent upstream on 2026-11-28 as one pull request, eleven commits at first and eighteen after the icon packs were tested (0012 to 0018 were pushed to the same branch the same day), [lgwrightlab/schematic-figure#1](https://github.com/lgwrightlab/schematic-figure/pull/1), from the branch `svg2pptx-native-fixes` of the fork `martinappberg/schematic-figure`; the patch files here are `git format-patch` of that branch. When upstream merges, move the submodule to the merged commit and delete the patches that landed. To send a patch on its own: clone upstream, check out the base commit, `git am 0001-markers.patch` (and the ones before the one you want), push a branch and open the pull request yourself; the commit message is the description. The tests are `svg/tests/test_converter_patches.py` (run `python -m unittest discover -s svg/tests -t .` from the repository root): they apply the patches to a temporary copy and read the slide XML that tiny SVGs produce; they skip when the submodule or python-pptx/lxml is missing.

## The patches

Numbers below are from `svg/measure.py` on the 39-file test set, LibreOffice 26.8 against resvg 0.47, `graphics_diff_pct` (ink pixels that differ, labels left out) before and after the patches (0010 and 0011 leave the test-set slides byte-identical). LibreOffice stands in for PowerPoint; see the last section for what only PowerPoint can confirm.

### 0001 markers: draw SVG markers from their own geometry

Problem: `marker-start`/`marker-end` became PowerPoint's medium triangle line end whatever the marker looked like, and `marker-mid` was not read; dots, T-bars, diamonds, open heads, markers in user units and markers on curves came out wrong or missing.

Change: every marker is drawn from its own content at each vertex it applies to, with `markerWidth`/`markerHeight`, `viewBox` and `preserveAspectRatio`, `refX`/`refY` (numbers or keywords), `markerUnits` (`strokeWidth`, `userSpaceOnUse`), `orient` (`auto`, `auto-start-reverse`, angles in deg/rad/grad/turn) and `overflow` (cut at the viewport unless visible). The direction at a vertex is the segment's tangent (for a curve the first control point that differs from the end point), the bisector at middle vertices and at the start of a closed subpath; points inside an arc command are not vertices. Marker content takes its style from the marker's ancestors, `context-fill`/`context-stroke` from the element. The line and its markers become one group named after the element ("Arrow" otherwise), its children "Marker start", "Marker end", "Marker mid", so an arrow stays one editable, animatable object. New stats key: `markers drawn`.

Why not PowerPoint's own line ends: `a:headEnd`/`a:tailEnd` offer five shapes in three sizes, all in multiples of the line width, placed by PowerPoint's own rule (the line is shortened under the head); an SVG marker matches one of them only by chance, and a near match still differs in size or tip position by a visible amount on a thick line. Drawing the geometry is exact in every case, keeps the head's own colour, and the group keeps the arrow one object. A detector that writes `headEnd` when the marker is within tolerance of a preset would make the heads restylable from PowerPoint's arrow menu; it is not in this patch.

Evidence: `schematics/markers.svg` 24.7 to 0.4, `schematics/pathway.svg` 3.9 to 0.3.

Limits: markers on `rect`, `circle` and `ellipse` (SVG 2; browsers do not draw them) are not drawn. A stroked marker cut by `overflow` keeps the half of its stroke past the viewport edge.

### 0002 clip-paths: apply any clip path by cutting the geometry exactly

Problem: a clip was applied only when it was one convex shape; non-convex, compound, `clip-rule`, `objectBoundingBox`, clip-on-clipPath and most nested clips were dropped (shaded art spilled out of its outline), a clip on a picture was ignored without a count.

Change: a polygon boolean in plain Python. A clip is a region (rings with a fill rule, combined with and/or); every edge is split where it meets another (crossings, touching vertices, collinear overlaps), the pieces with the region on one side only are linked into rings. The rings never cross and keep the region on their left, so they fill it exactly under either fill rule, holes and several pieces included; curves are flattened to within 200 EMU (0.016 pt). The region is built from every child of the clipPath (shapes and `use`, transforms, `clip-rule`, a child's own clip), the clipPath's `transform`, `objectBoundingBox` units and `clip-path` on the clipPath; ancestors' clips intersect. A shape inside its clip is left alone with its curves (`clips with no effect`); a shape cut by it becomes a freeform fill plus clipped stroke polylines (`shapes cut by a clip path`, as before); a shape wholly outside is not drawn (`objects hidden by their clip`). A picture partly outside its clip gets the clip as its `custGeom` outline, so it is cropped exactly and stays a picture (`pictures cut to their clip`). Text wholly inside or outside its clip is kept or left out; text cut by a clip, and a clip made of text, are drawn unclipped and counted in `warn`.

Evidence: unit tests on touching edges, shared vertices, a clip inside the subject, a subject outside, identical squares, self-intersecting input under both rules, and 120 random and grid-snapped pairs compared point by point (no mismatch, every ring closed). `schematics/clips.svg` 57.9 to 23.5 (the remainder is the text-as-clip panel, counted); `schematics/illustrated-cell.svg` 18.1 to 17.5.

Limits: a clip made of text, and text partly cut by a clip, are not applied (counted in `warn`). The per-group picture fallback is not included (see below). Where a clip cuts a stroke, the stroke is cut along its centre line, so half its width can show past the clip edge (`approx: clip: stroke reaching past the clip edge kept` when the shape is otherwise inside).

### 0003 fill-rule: fill overlapping and self-crossing paths as SVG does

Problem: PowerPoint has no fill-rule; a freeform with several subpaths is filled by alternation (LibreOffice too), so nonzero paths whose subpaths overlap lost their overlap, and evenodd paths were only noted.

Change: for a filled path whose subpaths' boxes overlap or whose single subpath crosses itself, the area is computed under both rules with the boolean of 0002. Equal areas: the shape is written as before, curves kept. Different areas: the fill is rebuilt as rings bounding the SVG area (correct under any rule), drawn under the original path, which keeps the stroke, as one group (`fills rebuilt for their fill-rule`). Paths over 4,000 flattened points keep the old `approx` key.

Evidence: two circles in one path, a pentagram under both rules and a two-clockwise-ring evenodd frame: 5.9 to 0.4 mean pixel difference on that sheet. Icon paths with counter-wound holes are untouched.

### 0004 gradients: map gradient space, gradientTransform and spreadMethod

Problem: `gradientTransform` was ignored, the linear angle was taken from x1y1 to x2y2 in the box (wrong whenever the gradient space is not a similarity of the box: a bounding-box diagonal on a wide box, any skew), attributes inherited through `href` were lost, `reflect`/`repeat` were drawn as pad, radial stops past the box collapsed to 100 %.

Change: gradient space (bounding-box units, `gradientTransform`, the element's matrix, the shape's own rotation) is one affine map onto the unrotated box. A linear gradient's colour parameter is a linear function on the box: its gradient gives PowerPoint's angle (`lin scaled="0"`, `rotWithShape`), its values at the corners the span PowerPoint fills, so each stop lands where SVG puts it, with end stops of the colour SVG has at the corners; skew is exact. `reflect`/`repeat` are written out as repeated stops up to 40 periods (more: pad, counted in `warn`). Offsets are clamped non-decreasing as in SVG. A radial gradient's centre, focus and radius are mapped into box fractions; PowerPoint's circle path grows from `fillToRect` to the farthest box corner (upstream's 0.7071 calibration is the centred case), stops are scaled by radius over that distance, the colour at the corner added. Approximations counted: an elliptical result is drawn as the circle of the same area, a focus away from the centre is drawn from the focus, `fr` is ignored, a centre outside the box is moved to its edge. New stats key: `gradient transforms applied`. Strokes use the same code.

Evidence: a sheet of 12 cases (bounding-box diagonal, rotation, user space via href, skewX, repeat, reflect, centred, small, elliptical and off-centre radial, gradient strokes) 19.2 to 2.6 mean pixel difference; every linear case matches. `schematics/gradients-effects.svg` 40.1 to 19.6.

Limits: radial gradients are as close as `a:path`/`fillToRect` allows (see the PowerPoint checks).

### 0005 text: place text as SVG does

Problem: tspan `dx` dropped; `dx`/`dy` on `<text>` ignored; a per-glyph x/y list put the text at 0; tspan `style` ignored (size, weight, colour, family); `line-through`, `small-caps`, `baseline-shift` dropped silently; matplotlib's mathtext (one tspan per glyph, grouped by font) became one line per glyph, scrambled; `dominant-baseline` ignored; lines with another x drawn at the first x; halos dropped; text stroke, `fill="none"` text, gradient text fill and filters on text lost without a count.

Change: `dx` at a line start moves the line, inside a line it becomes `spc` on the character before it (PowerPoint adds `spc` after each character), so the next run starts where SVG puts it. `run_style` reads tspan attributes and style. A tspan placed by x that continues the line (its baseline or a script shift, not before the line's end) joins it: the gap becomes spacing, a raised glyph a baseline offset; glyphs placed one by one are read left to right. `dominant-baseline` moves the baseline by the font's ascent, descent or x-height (Arial's when the font file is missing). Lines with another x get `marL`/`marR` chosen by the anchor. A text stroke is the run outline (`a:ln`); a halo is an outline-only copy behind the filled text, grouped under the label's name. The box itself is unchanged: `wrap="none"`, `noAutofit`, zero insets, top anchor, alignment from `text-anchor`, so editing keeps the anchor point; the calibration constants are not touched. New stats keys: `text runs joined on one line`, `texts placed by dominant-baseline`, `text halos (outline copy behind)`.

Evidence: `plots/two-panel.svg` 38.4 to 17.7: every mathtext label reads as one line in order with its scripts (75 tspans joined, none split). A text sheet (dx both signs, three dominant-baselines, styled tspans, a shifted second line, baseline-shift scripts) matches resvg in LibreOffice.

Limits: textLength, per-glyph rotate, overline, a gradient on text (middle colour), textPath (chord, as before).

### 0006 root-paint-currentcolor-theme: paint on the root `<svg>`, currentColor, theme colours

Problem: presentation attributes and style on the root `<svg>` were never read; icon sets put `fill="none" stroke="currentColor" stroke-width="2"` there, so every such icon became black blobs, uncounted. `currentColor` was black whatever `color` said.

Change: conversion starts from the root's style; `color` is inherited and `currentColor` resolves to the painted element's `color` (black by default), in tspans and stops too. Optional theme colours: `Converter(..., theme_colors={colour or 'currentColor': 'tx1' | 'accent1' | ...})`, `build_slide`/`convert(theme_colors=...)`, `--theme-color currentColor=tx1` on the command line (repeatable): that paint is written as `a:schemeClr`, so an icon follows the deck's theme. New stats key: `paints written as theme colours`.

Evidence: the 20 Lucide icons 61 to 83 before, 0.0 to 0.9 after.

### 0007 use-symbol-nested-svg-images: symbols, nested svg, mirrored and letterboxed pictures

Problem: `<use>` of a `<symbol>` drew nothing, uncounted; a nested `<svg>` was dropped; matplotlib's `imshow` pictures (written with `scale(1 -1)`) were dropped as "sheared or mirrored"; `preserveAspectRatio` on images was ignored.

Change: a symbol or nested svg is a group in its own viewport (width/height from the use, else the element, else the viewBox; viewBox with `preserveAspectRatio`; cut at the viewport). A mirrored picture is written with `flipV` plus rotation (only a true shear is still dropped). `meet` letterboxes the picture, `slice` crops it with `a:srcRect`. A small picture with `image-rendering: pixelated` is scaled up by whole pixels before embedding, since PowerPoint smooths. New stats keys: `symbols and nested svg drawn`, `pictures mirrored (flipV)`.

Evidence: `plots/heatmap.svg` 77.6 to 2.2; a symbol at two aspect ratios, a nested svg, a letterboxed and a mirrored sliced picture match resvg.

### 0008 names: names from inkscape:label, aria-label and `<title>`

Problem: only `data-name`, `id` and the engine's data attributes named objects.

Change: `data-name`, `inkscape:label`, `aria-label`, the first `<title>` child, then `id` and the engine's attributes; text boxes use the same rule before "Text: content". Parts can be found in the selection pane and animated by name.

### 0009 css-and-dropped-counts: `<style>` sheets, style properties, and counting what is still dropped

Problem: `<style>` sheets were skipped (Illustrator paints through `.cls-1{fill:...}`); non-inherited properties in `style=""` were ignored (`display:none` elements drawn); `non-scaling-stroke` ignored; `<switch>` (every draw.io label) dropped; dash offset, blend modes, shape paint-order, vertical writing-mode, dashes shorter than the line width, a stroke under a non-uniform scale and filter primitives beside a drop shadow changed the picture without a count; weight 600 drawn regular.

Change: rules with simple selectors (tag, `*`, `:root`, `.class`, `#id`, compounds, comma lists) are applied by specificity as attributes (beating presentation attributes, losing to inline style); other rules and @-rules are counted in `warn`. The `font` shorthand is expanded (style, weight, small-caps, size, family; one it cannot read is counted). Custom properties (`--name`) inherit and `var(--name, fallback)` is replaced by their value; a `var()` with neither is counted and its property dropped. Vendor properties (`-webkit-...`) are ignored, and no property name that is not an XML name is written as an attribute. Non-inherited style properties are copied onto attributes. `non-scaling-stroke` uses the figure's scale. `<switch>` draws its first unconditioned child. Counted in `approx`: `stroke-dashoffset` (an inherited property), a dash shorter than the line width (drawn one width long with flat ends), a stroke under a non-uniform scale (one width), paint-order on filled shapes. Counted in `warn`: blend modes, vertical writing-mode, every filter primitive a drop shadow is drawn without (`feColorMatrix` beside `feDropShadow`).

Evidence: the repository's probe `svg/picture/probes/18-css.svg` (classes, inline style, a custom property set by a class on a group, currentColor) converts with every rectangle in its colour (it raised `ValueError` before the custom-property handling).

### 0010 colours: read every CSS colour; count a paint it cannot read

Problem: `parse_color` knew 28 names and drew every other name (`crimson`, `rebeccapurple`, `darkslategray`), every `hsl()` colour and the space-separated `rgb()` form as black, with nothing counted; `fill="inherit"` replaced the parent's paint with black.

Change: the full CSS keyword table (147 SVG/X11 names and `rebeccapurple`), CSS system colours, `hsl()`/`hsla()` with any angle unit, `rgb()`/`rgba()` with numbers or percentages in the comma form and the space form with `/ alpha`, `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`. A value it still cannot read is not drawn (no black fallback) and is counted in `warn` as `paint: unknown colour <value>`; a gradient stop or shadow flood with an unreadable colour uses black, as SVG does for an invalid `stop-color`, and is counted the same way. `inherit` keeps the parent's value.

### 0011 never-fail-and-ranges: never fail a conversion; write no number PowerPoint cannot read

Problem: an error outside the per-element guard (set-up, viewBox, a style sheet) raised out of `build_slide` with no report; `viewBox="0 0 0 0"` raised `ZeroDivisionError`; `scale(1e30)` wrote extents of 35 digits into `a:ext`, far outside DrawingML's ranges.

Change: `build_slide` guards the whole figure and counts an exception in `warn` (`conversion failed (<type>): figure not drawn`); `SVG2PPTX_DEBUG=1` raises instead. An object whose XML cannot be read is dropped and counted. A malformed viewBox is ignored; a viewBox or size with no area draws nothing, as in SVG. Every object is checked against the DrawingML ranges, kept within 32-bit integers (positions, extents not negative, path sizes, line widths 0 to 20116800, font sizes 100 to 400000, spacing, margins, angles below 21600000, stop positions 0 to 100000, alpha, line spacing, dash and shadow lengths, crop and focus rectangles): an object with a value outside its range, or not an integer, is not written and is counted in `warn` (`shape outside the drawable range dropped`).

Evidence: 133 SVGs (the test set, the probe files and edge cases: zero viewBox, a 1e30 scale, overflowing path numbers, control characters, custom properties) convert with no exception; every deck saves and reopens; the 39 test-set slides are byte-identical to those before 0009's amendment, 0010 and 0011.

### After the first eleven: 0012 to 0017

These seven came from a fixed sample of 118 real icons (Bioicons, Reactome, Health Icons, Tabler, Phosphor, Material Symbols) and are not in the open pull request; they apply on top of it. On that sample the plugin's rule sends 31 of 40 Bioicons (was 24) and 26 of 30 Reactome icons (was 18) to native shapes; the other packs were already all native. On the 39-file test set no file got worse: `plots/kaplan-meier.svg` 3.3 to 2.8, `schematics/gradients-effects.svg` 19.6 to 15.8, the rest unchanged.

### 0012 percent-encoded-ids: find ids referenced through percent-encoded fragments

Problem: Illustrator names gradients after their layer; a non-ASCII name gives `id="名称未設定グラデーション_10"` while the reference is a URL fragment, `url(#%E5%90%8D...)`. The lookup compared the encoded text with the id and dropped every such paint ("gradient: unknown id").

Change: `frag()` turns every local reference (`url(#...)` and `href="#..."`) into the id it names: percent-escapes decoded as UTF-8, XML white space trimmed; ids are trimmed when indexed. With duplicate ids the first element wins, as in browsers.

Evidence: a Bioicons server-room icon draws its 12 rack gradients. resvg leaves such references unresolved, so the harness's reference picture for that icon is wrong (its racks are white), and its score against resvg got worse while the drawing became right.

### 0013 fill-rule-evenodd-exact: evenodd paths are exact in PowerPoint; check large nonzero paths too

Problem: PowerPoint fills a freeform with several subpaths by even-odd alternation, whatever their winding (checked in PowerPoint for Mac 16.115; LibreOffice does the same). An evenodd path is therefore exact as it is, but one over 4,000 flattened points was counted as `fill-rule evenodd: PowerPoint decides holes`, and a nonzero path with overlapping subpaths above that limit was not counted at all. The point test of the boolean read every edge for each point (1.5 s for a 2,600-point path).

Change: an evenodd path is written as it is, never rebuilt, never counted. A nonzero path whose subpaths may overlap is rebuilt when its two areas differ; the limit is 40,000 points, above which it is counted as `fill-rule nonzero: path too large to check, overlaps drawn even-odd`. Regions sort their edges into horizontal bands, so a point test reads only the edges at its height (the largest path of the sample: 3.5 s to 0.18 s).

### 0014 root-viewport: cut the drawing at the root viewport, as SVG does

Problem: SVG clips everything to the outermost viewport (`overflow` hidden on the root unless `visible`). Icon packs draw past their viewBox, and the converter drew it all, uncounted: 11 of 40 Bioicons and some Reactome icons spilled out of their box.

Change: the root viewport (the viewBox, or with an absolute width and height the area they show under `preserveAspectRatio` meet or slice) is a clip. A shape whose control points, widened by its stroke, lie inside is written as before at no cost; only one reaching past the edge goes through the clip code: outside it is not written (`objects outside the viewport`), across the edge it is cut (`objects cut by the viewport`), a picture is cropped through its outline. Text is tested by its ink; text crossing the edge is kept whole and counted in `approx` (`text crossing the edge of the figure drawn whole`).

### 0015 strokes-cut-exactly: cut a stroke exactly where a clip crosses or touches it

Problem: a clipped stroke was cut along its centre line, so where the clip edge runs along the stroke (Figma's inside and outside strokes are exactly that) or crosses it, the whole width was kept or cut square; when only the stroke reached past the clip, it was kept and counted as the small `clip: stroke reaching past the clip edge kept`, which is half a stroke width, large for a thick line.

Change: the area a solid stroke covers (a quadrilateral per segment; miter, bevel or round joins; butt, square or round caps; smooth vertices of a flattened curve share their miter edge) is cut with the clip and drawn as a filled shape in the stroke's paint (`strokes cut exactly (drawn as shapes)`), the fill under it unchanged when it lies inside. Such a stroke is no longer a line in PowerPoint (its width cannot be restyled), which is the price of drawing it right. A dashed stroke is still cut along its centre line and counted in `approx`. The boolean retries on grids of 1e-6, 1e-5 and 1e-4 of the extent (under a fifth of a pixel) when nearly coincident edges leave a ring open.

### 0016 masks-as-clips: apply a mask that is a clip in disguise

Problem: every mask was dropped. Figma and Illustrator write many masks that are exact clips: a luminance mask of opaque white shapes, a white rectangle with the shape painted black on it (an outside or inside stroke), an alpha mask with opaque paint, a `<use>` of a path; 9 of 30 Reactome icons were refused for them.

Change: the mask's content is read in painting order; full coverage (white, or any opaque paint for `mask-type: alpha`, or a gradient whose stops all give the same) adds its area, none (black) takes it away, all cut to the mask's rectangle (`maskUnits`, `maskContentUnits`), and the result is applied as a clip (`masks applied as clips`). Region expressions gain "not". Grey levels, varying gradients or opacity, strokes, images, text and clips or filters inside the mask stay `mask dropped`.

Evidence: Reactome t3-t4 40.2 to 0.06, carbovir-triphosphate 22.9 to 0.03, trastuzumab 21.0 to 0.0, bilirubin-monoglucuronide 14.0 to 0.0, uric-acid 13.0 to 0.09, dolichol 12.6 to 0.01, adipocyte 9.8 to 0.07 (`graphics_diff_pct`).

### Tried and dropped: an elliptical radial gradient through `a:tileRect`

DrawingML describes a path gradient inside its tile rectangle, which suggested that a tile with the ellipse's proportions would draw an axis-aligned elliptical gradient exactly. PowerPoint for Mac 16.115.2 does not do that: with the tile set, its PDF export still shows the circle (checked on a sheet of three ellipses, 2026-11-28), and LibreOffice ignores the tile too. The patch was removed, so an elliptical radial gradient is still drawn as the circle of the same area and counted in `approx`, and the rule keeps such a figure as a picture.

### 0017 gradient-many-stops: keep gradients with many stops

Problem: a gradient written as many samples (192 stops in a Bioicons cell) passed the 100-stop guard of the spreadMethod code and was dropped under a wrong name, "spreadMethod pad with too many repeats".

Change: stops whose colour lies on the line between the stops kept on either side (within 1/255) are dropped first, which is exact to the colour's rounding; a pad gradient still over 100 stops is sampled at 100 positions and counted in `approx`.

### 0018 gradient-srgb-blend: give gradients in-between stops so PowerPoint blends them as SVG does

Problem: PowerPoint blends between gradient stops in linear light (scRGB); SVG blends in sRGB unless the gradient says `color-interpolation="linearRGB"`. Between strongly different colours PowerPoint's middle is much lighter: Reactome dcp1's teal (#005981) to yellow (#EEBA23) has an olive middle in SVG and LibreOffice (#799E41 at the midpoint) and a sand-coloured one in PowerPoint for Mac (about #B2B05E); dcp1 and idua scored 0.0 and 0.1 in LibreOffice but 25 in PowerPoint, with the geometry and stop positions right.

Change: between neighbouring stops of different colours, stops are added at the sRGB-interpolated colours until PowerPoint's linear-light blend between consecutive written stops stays within 2 levels of 255 per channel of the sRGB ramp (the error is computed for each candidate count at a quarter, half and three quarters of every part). Caps: 32 parts per pair, 100 stops per gradient; when a cap keeps the error above 2 levels, `approx` counts `gradient blend: stop limit reached, colours between stops off by more than 2 levels`. Equal colours get none (a transparent-to-opaque ramp of one colour stays one colour); alpha is blended linearly by both, and the added stops carry SVG's alpha there. It applies to linear and radial gradients, gradient strokes, the stops written for reflect and repeat and the clamped end stops, after 0017's thinning. A gradient with `color-interpolation="linearRGB"` is blended by PowerPoint exactly as SVG asks, so nothing is added. New stats key: `gradients given in-between stops for sRGB blending`.

Evidence: strongly different pairs (blue to yellow, black to white, red to green) need 12 parts (worst error 73 levels without, 1.6 with); the dcp1 pair needs 11 (69 to 2.0); dcp1's two-stop gradient is written as 13 stops. LibreOffice blends in sRGB, so its renders do not change: on the test set and the 108-icon sample no score got worse and only the new stats key appears (illustrated-cell 17.5 to 15.5, gradients-effects 19.6 to 19.3, epor 2.86 to 2.76). The probe `gradient-gamma.svg` (gradient bars over strips of 16 flat cells of SVG's colours, a linearRGB row, a radial gradient) is for PowerPoint: right when every bar matches its strip, the linearRGB row included (resvg and LibreOffice draw that row in sRGB).

## Counters after the patches

No existing key was renamed. Keys that can no longer occur: `marker -> triangle line end`, `gradientTransform ignored`, `tspan dx ignored`, `multi-line text with different x: first x used`, `text halo (paint-order stroke) dropped`, `clip-path dropped (not a single convex shape)`, `text outside its clip path dropped`, and after 0013 and 0015 `fill-rule evenodd: PowerPoint decides holes` and `clip: stroke reaching past the clip edge kept`.

New `stats`: `markers drawn`, `clips with no effect`, `objects hidden by their clip`, `pictures cut to their clip`, `fills rebuilt for their fill-rule`, `gradient transforms applied`, `text runs joined on one line`, `texts placed by dominant-baseline`, `text halos (outline copy behind)`, `paints written as theme colours`, `symbols and nested svg drawn`, `pictures mirrored (flipV)`, and from 0014 to 0017 `objects cut by the viewport`, `objects outside the viewport`, `strokes cut exactly (drawn as shapes)`, `masks applied as clips`, and from 0018 `gradients given in-between stops for sRGB blending`. Baked clips keep the old key `shapes cut by a clip path`.

New `warn`: `marker: unknown id`, `marker: drawn inside itself, skipped`, `clip-path dropped (unknown id)`, `clip-path dropped (text in a clip path)`, `clip-path dropped (objectBoundingBox of an element with no area)`, `clip-path dropped (geometry could not be cut)`, `clip-path dropped (text partly clipped, drawn whole)`, `gradient spreadMethod <m> with too many repeats: drawn as pad`, `filter on text dropped`, `filter primitive dropped (<primitives>)`, `text: per-glyph rotate dropped`, `CSS @-rule dropped (<rule>)`, `CSS rule with an unsupported selector dropped`, `CSS font shorthand not understood`, `CSS var() with no value dropped (<property>)`, `mix-blend-mode <m> dropped`, `vertical writing-mode drawn horizontally`, `paint: unknown colour <value>`, `conversion failed (<type>): figure not drawn`, `object with unreadable XML dropped`, `shape outside the drawable range dropped`.

New `approx`, each marked small (at most about a pixel, or a dash phase) or look (changes what a person sees):

| key | effect |
|---|---|
| `stroke-dashoffset ignored (dashes start at the line start)` | small: the dashes have the right lengths and gaps and only their phase along the line differs |
| `clip: dashed stroke reaching past the clip edge kept`, `clip: dashed stroke cut along its centre line` | look: up to half the stroke width shows past the clip edge, or is missing inside it (0015 draws solid strokes exactly; these remain for dashed ones) |
| `fill-rule nonzero: path too large to check, overlaps drawn even-odd`, `fill-rule nonzero: overlaps could not be checked, drawn even-odd` | look: overlapping parts may come out as holes |
| `text crossing the edge of the figure drawn whole` | look: SVG cuts the glyphs at the edge |
| `gradient with more than 100 stops: sampled at 100` | look: a smooth gradient is unchanged, but hard stops between samples are lost |
| `gradient blend: stop limit reached, colours between stops off by more than 2 levels` | look: some of PowerPoint's linear-light lightening remains between stops |
| `dash shorter than the line width: one width long, flat ends` | look: round dots become squares, short dashes grow |
| `stroke under a non-uniform scale: one width used` | look: SVG's stroke is wider in the stretched direction |
| `radial gradient: elliptical, drawn as a circle of the same area` | look (shaded art) |
| `radial gradient: focal point away from the centre, drawn from the focus` | look |
| `radial gradient: centre outside the shape, moved to its edge` | look |
| `radial gradient: focal radius ignored` | look |
| `text: gradient fill drawn in its middle colour`, `text: gradient stroke drawn in solid colour` | look |
| `text: per-glyph <x/y/dx/dy> list, first value used` | look |
| `text: chunks on one baseline at different x drawn as lines` | look |
| `text: textLength ignored (natural width used)` | look |
| `text: overline dropped`, `text: dominant-baseline <v> ignored` | look |
| `paint-order stroke on a shape: stroke drawn over the fill` | look |

Of upstream's own approx keys, `pattern fill: solid fallback`, `textPath -> straight text along the chord`, `sheared or mirrored text drawn unsheared`, `group opacity pushed down to children`, `blur filter -> soft edge`, `rounded rect with elliptic corners: circular corners used` and (before 0013) `fill-rule evenodd: PowerPoint decides holes` all change the look. After 0015 only `stroke-dashoffset ignored (dashes start at the line start)` is small: `clip: stroke reaching past the clip edge kept` no longer occurs, and its excess (half a stroke width) was not small for thick strokes.

New `warn` keys from 0012 to 0018: none (those patches only remove warnings: references found, masks applied, many-stop gradients kept).

## What was checked in real PowerPoint, and what still needs it

PowerPoint for Mac 16.115.2, 2026-11-28 (details and the table: [docs/svg-to-shapes.md](../../docs/svg-to-shapes.md), "In real PowerPoint"). Every deck from the patched converter opened with no repair prompt and exported to PDF, including all 39 test files in one deck and single slides of 1,123 and 1,547 objects; that covers the pictures with `flipV`, `a:srcRect` and a clip outline, gradient strokes and repeated stops as far as opening goes. Scored against resvg, PowerPoint is closer than LibreOffice on almost every file (icons 0.00%, markers 0.03%), and labels sit within 1 px at 1600 px slide width, including labels with a raised run: LibreOffice lowers such a line, PowerPoint does not.

The unpatched converter writes a negative line spacing for matplotlib math text, and PowerPoint for Mac cannot open a deck that holds one (it then opens no other file until restarted). Patches 0005 and 0011 remove it.

PowerPoint for Mac 16.115 fills a freeform with several subpaths by even-odd alternation whatever the winding (a test file of nested and overlapping subpaths wound both ways); 0013 relies on that.

Checked in PowerPoint since: gradient colours between stops (0018: a sheet of gradients beside strips of the expected colours matches, and Reactome dcp1 went from 25.1% to 0.0%), the fill rule of a freeform with several subpaths (even-odd, 0013), and that a tile rectangle does not stretch a radial gradient (the dropped patch). Still not inspected one by one in PowerPoint: text outlines and halos (`a:ln` in `a:rPr`), `dominant-baseline` offsets and the `spc` used for `dx`, the radial gradient model (off-centre `fillToRect`), and hard stops in `reflect`/`repeat`. PowerPoint for Windows and the web are unchecked.

## What the patches still do not handle

- The per-group picture fallback (keep the smallest group that needs it as a picture: text clips, masks, glow and blur filters). Upstream's only rasteriser is headless Chrome driven by `render.mjs`/`lib/cdp.mjs` (Node 22 and a local Chrome), built to render a whole figure module; reusing it per group from the Python converter means starting a browser and a server per conversion and a new page script, which could not be made solid within this work. Those cases stay counted in `warn` (`mask dropped`, `glow filter (blur + merge) dropped`, `filter dropped (...)`, the clip keys above), so a caller can choose a picture for the whole figure.
- Masks other than the clip-like ones of 0016 (grey levels, fades, images), glow and other filters except drop shadow and plain blur; patterns (solid colour); text on a path (straight along the chord); group opacity (pushed to children).
- Rotated elliptical and strongly off-centre radial gradients are approximated (counted).
- Dashed strokes cut by a clip are cut along their centre line (counted).
- CSS selectors with combinators, attributes or pseudo-classes, and `@media` rules (counted).
- matplotlib scatter plots draw one shape per point; each point is a `<use>` of one marker path inside a collection group, so grouping each collection as one PowerPoint group (instead of flattening it past the depth limit) would be cheap, but is not done here.
