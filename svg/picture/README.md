# SVG pictures in .pptx

An SVG kept as a picture carries a PNG fallback beside the SVG. Apps that read the SVG extension draw the SVG with their own renderer: PowerPoint 2019/365 (checked on PowerPoint for Mac 16.115) and LibreOffice 26.8 both do, and neither ever showed the fallback in our probes. The fallback is what apps without SVG support show (older PowerPoint, and any consumer that reads only the blip). So what a picture looks like in PowerPoint depends on PowerPoint's SVG renderer, not on the fallback. This folder writes such pictures, checks which SVG features PowerPoint draws right, and warns about the ones it draws wrongly.

| File | What |
|---|---|
| `svg_picture.py` | `add_svg_picture(prs_or_slide, svg_bytes, png_bytes, left, top, width, height, name=...)`, `fit_box`, `svg_size`, `fallback_pixels`, `render_png` (resvg). CLI: `python svg/picture/svg_picture.py out.pptx a.svg [b.svg ...]` |
| `features.py` | `scan_svg(svg_bytes)`: every finding (code, count, severity, fallback, advice), driven by the `FEATURES` table at the top; `warnings(svg_bytes, include_differs=False)`: only what a check should warn about |
| `probes/` | 28 probe SVGs, one feature each, with `probes/README.md` saying what a correct render looks like |
| `make_probe_decks.py` | Builds `svgpic-probes.pptx`, `svgpic-marked.pptx` and `svgpic-manifest.json` into a folder outside git |
| `compare.py` | Compares an app's per-slide images with resvg's render of each probe; writes a markdown table and side-by-side pictures |

## The structure

The picture is an ordinary `p:pic`. Its blip points at the PNG and carries an extension pointing at the SVG:

```xml
<p:blipFill>
  <a:blip r:embed="rId2">                                    <!-- PNG fallback -->
    <a:extLst>
      <a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}">
        <asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rId3"/>
      </a:ext>
    </a:extLst>
  </a:blip>
  <a:stretch><a:fillRect/></a:stretch>
</p:blipFill>
```

Three places must agree:

1. The slide's `.rels`: `rId2` and `rId3` are both of type `.../relationships/image`, targeting `../media/imageN.png` and `../media/imageM.svg`.
2. `[Content_Types].xml`: the `.svg` part resolves to `image/svg+xml`. PowerPoint writes `<Default Extension="svg" ContentType="image/svg+xml"/>`; python-pptx writes one `<Override PartName="/ppt/media/imageM.svg" .../>` per part, which OPC resolves the same way (an Override wins over any Default).
3. The blip: the extension's `uri` is exactly `{96DAC541-7B7A-43D3-8B79-37D633B846F1}` and `svgBlip` is in the 2016 SVG namespace with `r:embed` naming the SVG relationship.

python-pptx cannot insert an SVG itself (Pillow cannot identify it), so `add_svg_picture` adds the PNG with python-pptx, adds the SVG as a second image part related from the same slide, and writes the extension with lxml. Identical SVG bytes share one part across the deck. The fallback is rendered by resvg at 200 px per inch of the placed size, longest side capped at 4000 px; `fit_box` fits the SVG's aspect into a box without stretching.

The fallback render never reads a file. resvg itself loads absolute and relative paths in `<image>`, `<feImage>` and `<use>`, so an SVG from the web could pull a local picture into the deck's PNG. `render_png` therefore renders a sanitised copy (`sanitize_for_render`): every href that is not a same-document `#fragment` or a raster `data:` URI (PNG, JPEG, GIF, WebP) is removed, including `data:image/svg+xml`, whose own hrefs would be resolved the same way. It also passes `--resources-dir` pointing at a fresh empty folder. The SVG embedded in the deck is left as given.

The fallback is only as right as resvg: resvg 0.47 ignores `var(--x)` (draws black), `foreignObject`, `@font-face` and `vector-effect="non-scaling-stroke"`, and external images are never drawn because the render has no file or network access, so for those the PNG fallback is wrong too. `FEATURES` records this in its `fallback` column.

## The probe decks

```sh
S=<scratch folder>     # decks stay out of git
python svg/picture/probes/make_matplotlib_probe.py      # only when matplotlib changes
python svg/picture/make_probe_decks.py "$S/picture"
```

Both decks have one probe per slide, each fitted into the same box: 8 x 6 in centred on the 13.333 x 7.5 in slide, which is x 0.2 to 0.8 and y 0.1 to 0.9 of the slide (EMU: off 2438400, 685800; ext 7315200, 5486400). `svgpic-probes.pptx` carries resvg's render as an honest fallback; `svgpic-marked.pptx` has every fallback framed in magenta and stamped PNG FALLBACK, so any render shows whether the app drew the SVG or the fallback. Each slide has a native label "NN name" top left, and in the bottom-left corner two rows of black and white squares encoding the slide number (guard, 7 bits, guard; the second row is the complement), so frames are identified by content. Each slide advances after 1 s with no transition effect (`<p:transition advTm="1000"/>` after `p:clrMapOvr`); there are no animations and no notes.

## Running the checks

Tests:

```sh
python -m unittest discover -s svg/tests -t .
```

Most tests need neither program and always run, CI included: the package structure (blip extension, relationships, content type, python-pptx reopening, one part for the same SVG twice, built with a tiny Pillow PNG as the fallback), the slide timing and code shapes, the fallback marker, the sanitiser, `fit_box` and `svg_size`, and `scan_svg` and `warnings` on every probe and on edge cases. Tests that need resvg skip without it: the two probe decks (`Decks`) and the check that a render cannot read local files (`RenderNoLocalFiles`, with a control showing raw resvg does read them). The one test that needs soffice, a LibreOffice conversion of the probe deck, also needs resvg to build it.

LibreOffice, with a profile of its own because other sessions run soffice at the same time:

```sh
soffice -env:UserInstallation=file://$S/lo-picture --headless --convert-to pdf --outdir $S/picture/lo $S/picture/svgpic-marked.pptx $S/picture/svgpic-probes.pptx
mkdir -p $S/picture/lo/marked && pdftoppm -r 144 -png $S/picture/lo/svgpic-marked.pdf $S/picture/lo/marked/s
python svg/picture/compare.py $S/picture/lo/marked $S/picture/svgpic-manifest.json $S/picture/cmp-lo-marked --deck marked
```

From PowerPoint, export the deck to PDF and to a movie, then for the PDF:

```sh
mkdir -p $S/picture/ppt/marked-pdf && pdftoppm -r 144 -png $S/picture/ppt/svgpic-marked.pdf $S/picture/ppt/marked-pdf/s
python svg/picture/compare.py $S/picture/ppt/marked-pdf $S/picture/svgpic-manifest.json $S/picture/cmp-ppt-marked-pdf --deck marked --title "PowerPoint PDF, marked"
```

and for the movie, dump four frames a second and let `compare.py` keep the middle frame of each slide's run (works at any resolution and any slide duration):

```sh
mkdir -p $S/picture/ppt/marked-mov && ffmpeg -v error -i $S/picture/ppt/svgpic-marked.mov -vf fps=4 $S/picture/ppt/marked-mov/f%05d.png
python svg/picture/compare.py $S/picture/ppt/marked-mov $S/picture/svgpic-manifest.json $S/picture/cmp-ppt-marked-mov --deck marked --title "PowerPoint movie, marked"
```

If the movie really runs one second per slide, one frame from the middle of each slide is `for i in $(seq 0 27); do ffmpeg -v error -ss $i.5 -i movie.mov -frames:v 1 dir/s-$(printf %02d $((i+1))).png; done`. The same commands with `probes` in place of `marked` (and `--deck probes`) check the honest deck. In PowerPoint's movie export, keep "Use Recorded Timings and Narrations" on, so each slide's 1 s timing is used; without it every slide lasts the "seconds spent on each slide" value, which the frame dump above also handles.

`report.md` has one row per probe: drawn as (SVG or fallback, from the magenta frame), diff (share of pixels differing by more than 48 levels after a 1 px blur / mean absolute difference, at the best of a ±3 px shift), and a verdict (matches under 1%, close under 5%, else differs). Text in another font than resvg's always shows as a few percent: look at `side/NN-name.png` (resvg | app | difference) before trusting a verdict.

## LibreOffice result

LibreOffice 26.8 (macOS, headless PDF export) draws the SVG itself on every slide: no magenta frame appears on any of the 28 marked slides, so its PDF never shows the fallback. Its own SVG renderer differs from resvg in these ways, read from the side-by-side pictures:

| probe | LibreOffice 26.8 |
|---|---|
| 01 baseline | Correct. |
| 02 gradient-linear | Correct, including gradientTransform, reflect and repeat. |
| 03 gradient-radial | Correct; the focal highlight is slightly softer. |
| 04 clip-path | Correct, convex and non-convex on a group. |
| 05 mask | Correct. |
| 06 filter-shadow | Correct for both forms. |
| 07 filter-blur-glow | Blur correct; the glow is missing (sharp disc, no halo). |
| 08 filter-color-matrix | Correct. |
| 09 pattern | Dots correct; diagonal stripes drawn but out of phase with resvg's. |
| 10 markers | Correct. |
| 11 use-symbol | Wrong: a `use` of a `symbol` ignores the symbol's viewBox (triangles drawn tiny); a `use` of a group is correct. |
| 12 text-basics | letter-spacing ignored; anchors, dx/dy, rotate, baselines correct; labels in a serif font. |
| 13 text-on-path | Wrong: text follows the arc but is not centred (startOffset 50% with text-anchor middle) and runs past the end. |
| 14 font-system | Correct fonts when one family is named. |
| 15 font-generic | Wrong: every generic family drawn in the same serif font. |
| 16 font-missing | Wrong: a font-family list is not honoured; every line, the Helvetica fallback included, drawn serif. Any list (the probes' "Helvetica, Arial, sans-serif" labels) comes out serif. |
| 17 font-external | Falls back to serif, not to the listed Helvetica. |
| 18 css | Classes, style attributes and currentColor correct; var(--x) drawn black (as resvg). |
| 19 foreign-object | HTML not drawn (as resvg). |
| 20 image-embedded | Correct via both xlink:href and href. |
| 21 image-external | Correct: empty boxes, nothing else broken. |
| 22 blend-mode | Wrong: mix-blend-mode ignored, top rect drawn opaque. |
| 23 paint-order | Wrong: paint-order ignored, stroke drawn over the fill. |
| 24 non-scaling-stroke | Wrong: stroke scaled with the shape (as resvg). |
| 25 nested-svg | Correct for meet, none and slice. |
| 26 viewbox-origin | Correct. |
| 27 no-size | Correct. |
| 28 matplotlib | Correct (Arial text, clipping, markers, legend). |

## PowerPoint results

PowerPoint for Mac 16.115.2 on macOS 27.2.1, 2026-11-28. These results set the severities in `features.py`.

Three headline facts:

1. Both decks opened with no repair prompt, so the per-part `Override` content type python-pptx writes is accepted.
2. PowerPoint drew its own render of the SVG on all 28 slides and never showed the PNG fallback: no magenta in either the movie (its slide-show render) or the PDF. LibreOffice 26.8 also draws the SVG itself. The fallback is only what apps without SVG support show.
3. PDF export rasterises each SVG picture: the PDF holds a 2400 x 1800 image at 300 ppi of PowerPoint's own SVG render (seen with `pdfimages`), not vectors and not our fallback.

How it was run. The decks were exported by a local helper script, kept outside the repository. It opens one `svgpic-*` deck at a time in the background, and only when no other presentation is open. It saves the deck "as PDF" and "as movie" through PowerPoint's own export (1920 x 1080; 28.6 s, so the 1 s `advTm` timing was honoured), then closes it without saving and never clicks anything. The images were then made and compared with the commands under "Running the checks":

```sh
pdftoppm -r 144 -png $S/picture/ppt/svgpic-marked.pdf $S/picture/ppt/marked-pdf/s
python svg/picture/compare.py $S/picture/ppt/marked-pdf $S/picture/svgpic-manifest.json $S/picture/cmp-ppt-marked-pdf --deck marked
ffmpeg -v error -i $S/picture/ppt/svgpic-marked.mov -vf fps=4 $S/picture/ppt/marked-mov/f%05d.png
python svg/picture/compare.py $S/picture/ppt/marked-mov $S/picture/svgpic-manifest.json $S/picture/cmp-ppt-marked-mov --deck marked
```

The slide-number squares survived H.264: all 28 slides were identified among the 115 movie frames, and every frame was readable. The verdicts below come from the side-by-side pictures compared with each probe's own reference half, not from the diff alone. "Matches resvg" is not "right" where resvg is wrong too (18, 19, 21, 24). The movie and the PDF agree on every probe.

![resvg (left) and PowerPoint's slide show (right) for the probes PowerPoint draws wrongly](../../docs/img/svgpic-powerpoint-wrong.png)

| probe | drawn as | PowerPoint | note |
|---|---|---|---|
| 01 baseline | SVG | right | |
| 02 gradient-linear | SVG | right | gradientTransform, reflect and repeat included |
| 03 gradient-radial | SVG | wrong | focus fx/fy ignored, the highlight is drawn centred; repeat and gradientTransform right |
| 04 clip-path | SVG | right | convex, non-convex, on a group |
| 05 mask | SVG | right | luminance gradient mask and black/white mask |
| 06 filter-shadow | SVG | wrong | the element carrying feDropShadow is not drawn at all; the feGaussianBlur + feOffset + feMerge shadow is right |
| 07 filter-blur-glow | SVG | right | blur and flood + composite glow |
| 08 filter-color-matrix | SVG | right | |
| 09 pattern | SVG | right | equals the probe's own drawn reference; resvg's stripe phase is the one that differs |
| 10 markers | SVG | right | |
| 11 use-symbol | SVG | right | |
| 12 text-basics | SVG | wrong | dominant-baseline middle/hanging/central ignored (text sits on the alphabetic baseline); per-glyph rotate ignored; anchors, dx/dy, transform rotation, bold italic right; letter-spacing applied with slightly different word gaps |
| 13 text-on-path | SVG | wrong | textPath text not drawn at all |
| 14 font-system | SVG | right | each named font |
| 15 font-generic | SVG | differs | fantasy picks another face than resvg |
| 16 font-missing | SVG | differs | missing fonts fall back to a Helvetica-like sans (resvg: serif), so text widths change |
| 17 font-external | SVG | differs | the web font falls back to a sans-serif, as intended |
| 18 css | SVG | wrong | var(--x) drawn black (resvg too); classes, style attributes, currentColor right |
| 19 foreign-object | SVG | wrong | HTML not drawn (resvg neither, so the fallback is wrong too) |
| 20 image-embedded | SVG | right | via href and xlink:href |
| 21 image-external | SVG | wrong | the external image is not drawn (resvg neither); nothing else breaks |
| 22 blend-mode | SVG | wrong | mix-blend-mode ignored, drawn as normal |
| 23 paint-order | SVG | wrong | ignored: the stroke is painted over the fill, so a text halo covers the letters |
| 24 non-scaling-stroke | SVG | wrong | ignored, the stroke scales with the shape (resvg too) |
| 25 nested-svg | SVG | right | meet, none, slice |
| 26 viewbox-origin | SVG | right | |
| 27 no-size | SVG | right | |
| 28 matplotlib | SVG | right | 0.43% differing pixels in the movie, 0.95% in the PDF |

The matplotlib probe (`svg.fonttype: none`) uses only `clip-path`, `css-style-block`, `style-attribute` and `use-symbol`, all drawn right, so `features.warnings` finds nothing in it. Plots made this way need no change for PowerPoint. The test suite checks this.

Not tested:

- an embedded base64 `@font-face` (no probe; `embedded-font` stays `unverified`)
- PowerPoint for Windows
- PowerPoint on the web
- PowerPoint's editing view, as distinct from the slide show and the PDF export
- "Convert to Shape"
- an export of the honest deck `svgpic-probes.pptx` through `compare.py` (only the marked deck was compared)
