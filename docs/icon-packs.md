# Icon packs

Agents search icon sets by words ("dna", "mouse", "arrow right") and insert an icon into a slide as native PowerPoint shapes. The sets cannot live in the component: the wasm is capped at 16 MiB. So each set is a **pack**, a version-pinned, sha256-pinned zip the host downloads when the user asks, carrying an offline search index, the SVGs and the licence texts. Science sets mix licences per icon (Bioicons: CC0, CC BY, MIT, each icon with its author), so licence and credit live per icon in the index.

This document is the format, the packs built so far, how a pack reaches the plugin, and the search. The builder, readers, validator and search are in `icons/` (see [icons/README.md](../icons/README.md)); which sets may ship and on what terms is [icon-sets.md](icon-sets.md). The plugin side (`deck_icons`, and `add_icon` in `deck_edit`) is in "How a pack reaches the plugin" and "In the plugin" below.

## Built packs

Built on 2026-11-28 into the session scratch folder (never in git), each twice with the same sha256, each passing the validator with every SVG checked. They were rebuilt after a review (provably safe stripping, licences read inside files, marks, file accounting); Lucide's bytes did not change, and the 151 Bioicons SVGs whose bytes changed differ only in the wording of their "modified" comment, element for element the same drawing.

| Set | Version | Icons (SVG files) | Excluded | Refused | Pack bytes | Index bytes (per icon) | sha256 |
|---|---|---|---|---|---|---|---|
| Lucide | 1.83.0 | 2,121 | 0 (19 deprecated skipped) | 0 | 786,022 | 352,198 (166) | `bd04d578fe25d62f1560e866bdf850424dbf1bc91f1b098a60ef15cf59347772` |
| Bioicons | 2026.11.18-30f1dd7 | 2,569 | 95 | 166 | 67,140,812 | 507,049 (197) | `da561cc778b164c370f0c92aaf5dd8cac5fbc9ff96e888d821e0908a2faed1dd` |
| Health Icons | 3.1.0 | 765 (1,530 in 2 styles) | 11 | 0 | 1,835,398 | 96,714 (126) | `a1486fafe0e70545798d2da705743a219f0405d301a4f59178badb404c8dd7f1` |
| Reactome icon library | 99-1515550 | 2,567 | 0 | 4 | 9,755,326 | 543,818 (212) | `c3abd2844062b12bcd3ce39d8a7dfaba1836a5da256a3d989774eb63ace81c9b` |
| Tabler Icons | 3.53.0 | 5,101 (6,113 in 2 styles) | 408 | 0 | 2,742,512 | 788,448 (155) | `5eb2cabd0482549170f562043ea42c2ef427b03f5d27f3c5c8bad651d652ee95` |
| Phosphor Icons | 2.1.1-2b75f3a | 1,430 (8,580 in 6 weights) | 82 | 0 | 3,562,325 | 171,338 (120) | `ad4e4271ce4881c64b68f4f4294b08643a1ef7fa97af296d6ec29b081e76b216` |
| Material Symbols | 2026.10.23-10ecc14.2 | 4,118 (24,708 in 6 styles) | 39 | 0 | 10,679,232 | 1,475,863 (358) | `98b405dc0b5ac340b3bc6ee62e023b81cc01dcda8b6d7a8de08a783e20f45c4d` |

Material Symbols was rebuilt the same day with tags and categories from Google Fonts' icon metadata (below); its SVGs are the same bytes as in the first build (`2026.10.23-10ecc14`, 10,390,099 bytes, index 225,272 bytes or 55 per icon, sha256 `fe2989af0b59bc51b59cc14b572c7563163444e9a5b71a732a0b0c9e4a192199`), and only `index.json` and `pack.json` changed. The version gained `.2` because the builder's output changed for the same upstream commit; the other recipes have no bump yet, so `.2` (the second build of this upstream) starts the convention.

Seven packs, one set each, every index under the 4 MiB cap: no set needs splitting. Seven packs fit the host's limit of 8 tools per plugin with one to spare.

**Every SVG file is accounted for.** The builder lists every SVG file in the folders a set's reader answers for, and each ends up included, excluded (with a rule's reason), refused (with a reason) or skipped as deprecated; a file in none stops the build. Each report ends with "unaccounted: 0". Bioicons: 2,830 files seen, 2,569 included, 95 excluded, 166 refused (one of them, `cc-by-4.0/General_items/scientific-article.svg`, has no author folder and is refused as outside the layout); Lucide 2,140 (19 skipped); Health Icons 1,552; Reactome 2,571; Tabler 6,563; Phosphor 9,072; Material Symbols 24,942.

**Excluded** are the rules from icon-sets.md, applied at build time and listed in each pack's `pack.json` (`excluded`, path and reason); the lists are in icon-sets.md's exclusion section. Bioicons 39 CC BY-SA, 3 BSD, 8 with "logo" in the file name, 7 product logos by path, 37 that contain an element whose id or class names a logo (PacBio, the SIB logo on SwissBioPics drawings; 21 of them would otherwise ship), and 1 whose embedded licence disagrees with its folder; Health Icons 6 logos and the 5 ICD and LOINC names; Tabler 378 `brand-*`, 18 company or product marks, 11 token marks, `mickey`; Phosphor 79 `-logo` names, `airplay`, `lego`, `lego-smiley`; Material Symbols 39 platform and product marks (`android*`, `google_*`, `youtube_*`, `gitlab`, `ios`, `logo_dev`, `home_app_logo`). Every rule must match at least one icon, or the build stops.

**Licence and creator inside the file.** For Bioicons and Reactome the builder reads the licence and creator an SVG states about itself (RDF `cc:license`, `dc:creator`, `dc:rights`, `<a rel="license">`) before stripping deletes them. A licence of another family than the folder's (a small table of known licence URLs; the old CC Public Domain Dedication counts as public domain like CC0) excludes the icon: `cc-0/General_items/OpenClipart/smartphone.svg` states the Free Art License. A creator other than the folder author is kept in the credit line, "by <creator>, in Bioicons under <folder author>": `NLRP3_Complex` (J_Alves, folder Qara), `camera` (flomar, folder OpenClipart), `dewar-big` (Jan Helebrant, folder OpenClipart), `pipeline` (MeV, folder Simon Dürr). Creators that are software ("Matplotlib v3.7.1, https://matplotlib.org/") are ignored. Reactome's SVGs state nothing. Bioicons' `retina_rod_cell` (author folder `ModifiedFrom_Servier`) is credited to Servier Medical Art with Servier's wording and "modified by a Bioicons contributor".

**Refused** icons fail the SVG check below. Bioicons: 110 embedded raster images (not vector), 45 larger than the 1 MiB cap after stripping, 4 not well-formed XML, 2 with `<script>`, 2 with more than 20,000 elements, 1 with `<color-profile>`, 1 with an HTML `<foreignObject>` a browser would draw (`fang-fangyang/intelligence`, no longer stripped), 1 outside the layout. Reactome: 3 larger than 1 MiB, 1 embedded raster. 518 Bioicons icons ship modified, with editor data stripped (see below): editor attributes 472, editor elements 444, Illustrator `<foreignObject>` branches 151, DTD text entities expanded 145, `<metadata>` 109, `@font-face` rules 30, `<flowRoot>` 6, transcoded from ISO-8859-1 3. Ids are made before the SVG check, so they never depend on which icons are refused: 46 Bioicons and 12 Reactome icons share a name with another and take the author (Bioicons) or the R-ICO number (Reactome) as an id suffix, and their display name stays the upstream name.

**Search on ten science queries** (`mouse`, `mitochondria`, `neuron`, `antibody`, `pipette`, `dna`, `virus`, `t cell`, `petri dish`, `microscope`). Bioicons: good for all ten; `t cell` ranks `t-cell-receptor` first and does not reach `t-lymphocyte` (no shared word). Reactome: good for `neuron`, `antibody`, `dna`, `t cell` (exact `t-cell`), `mitochondria` (now the exact `mitochondrion`, since the Latin singular and plural fold together); `mouse` and `pipette` find nothing (a molecular library), `petri dish` and `microscope` return weak partial or fuzzy fills. Health Icons: good for `dna`, `virus`, `microscope`, `antibody`, `neuron` (via neurology tags); `mouse` finds only `animal-rat`; `mitochondria`, `pipette`, `petri dish` find nothing. Material Symbols now carries Google Fonts' tags (see below): `dna` finds `biotech`, `genetics`, `immunology`; `microscope` finds `biotech`, `oncology`, `microbiology`; `antibody` finds `immunology`; `pipette` finds `dropper-eye`; `virus` finds 15 icons by tag, but `coronavirus` comes eleventh, because tag matches tie and the shorter id wins; `neuron` reaches `neurology` only through the shared synonym `brain`; `mitochondria` still finds nothing, `t cell` and `petri dish` only partial name matches. Name queries (`arrow right`, `warning`, `settings`, `download`, `heart`, `chart`, `lab`, `cell`) return the same top five as before. `oedema` and `edema` find Bioicons' oedema drawings either way; `viruses` finds Health Icons' `virus` exactly.

**Material Symbols tags.** The repository has no tags, but its own update scripts (`update/update_symbols.py` at the pinned commit) build it from Google Fonts' icon metadata, `https://fonts.google.com/metadata/icons?incomplete=1&key=material_symbols`: a `)]}'` line, then JSON with one entry per icon and family set, each with `tags` (27 on average) and `categories`. Fetched 2026-11-29 02:07 UTC, 5,834,533 bytes, sha256 `6b798cf3f9162a3c55fad5ffcee3736acb2600433a647c780df90be3ca12e539`; it lists 3,944 names for the Material Symbols families and older entries for the classic Material Icons families. `icons/sets/make_material_tags.py` reduces it to `icons/sets/material-symbols-tags.json` (1,457,943 bytes, one icon per line, pinned by sha256 in the recipe): for each of the 4,118 icons the pack ships, the Material Symbols entry's tags and categories (3,895 icons), else the classic entry of the same name, tags only, since its categories are another vocabulary (113), else nothing (110). Tags are kept as the words search can use: search splits every tag into folded words, so each word is kept once (the shortest spelling of its folded form), words of the icon's own name and the stopwords are dropped, and a phrase adds only its words. Search results are the same as with the full tag lists (checked on 122 queries, the benchmark's 100 among them, top 20 each: identical ids, tiers and missed words); only a query of a stopword alone (`symbol`) would differ. The `styled` reader adds them as `t` and `c`, and the build stops if the file names an icon the source does not have. The licence reading is in icon-sets.md.

**Measured** (Python 3.13, this Mac): loading and validating a pack with every SVG checked takes 69 ms (Lucide) to 3.5 s (Bioicons, large SVGs); preparing the index 8 to 137 ms (Material Symbols, with tags); 100 queries 67 to 593 ms in all (Material Symbols), slowest single query 22 ms (Material Symbols).

## The pack

A pack is one zip, `pptx-icons-<set>-<version>.zip`, holding only `pack.json`, `index.json`, `LICENSES/` and `svg/`:

| Path | What |
|---|---|
| `pack.json` | What the pack is: set, versions, upstream pin, counts, the licences table, the exclusions |
| `index.json` | One compact entry per icon: what search and the insert tool need, nothing else |
| `svg/<id>.svg`, or `svg/<style>/<id>.svg` | The icons, one per index entry and style |
| `LICENSES/<file>` | The full licence texts the licences table points to |

A pack is data only. The validator refuses a missing or an extra file, any file outside those four places, and any file with an execute bit. Icon ids are lowercase ASCII letters, digits and single dashes, at most 64 characters, so an id is a safe file name. The builder makes ids from upstream names (accents folded, lowercased, every other character a dash; a name with no letters or digits falls back to its display name) and stops on a collision unless the recipe allows collisions, in which case the reader's tie-breaker (author, or Reactome's R-ICO number) is appended.

The zip is deterministic: entries sorted by name, every timestamp 1980-01-01 00:00, Unix mode 0644, no directory entries, deflate level 9, and the build date in `pack.json` comes from the recipe, never the clock. The same recipe and source give the same bytes: the tests build the fixture twice and compare, and the Lucide pack came out byte-identical under Python 3.9, 3.13 and 3.14 on this Mac. Deflate output depends on the zlib implementation, so a Python linked against zlib-ng may produce other bytes; the builder prints its zlib version (1.2.12 here), and the published pack is the one the maintainer built and pinned.

### pack.json

Indented JSON, small, read once.

| Key | Meaning |
|---|---|
| `schema` | Format version, `1` |
| `set`, `name`, `version` | Set id (`lucide`), display name, pack version (bump it when the builder's output changes for the same upstream) |
| `home` | The set's website (https) |
| `built` | `YYYY-MM-DD`, from the recipe |
| `upstream` | `version`, `url`, `sha256`, `size` of the source the pack was built from (for a checked-out folder: the manifest pin, below) |
| `index` | `path` (`index.json`), its `sha256` and `bytes`, checked by the validator |
| `svg` | `svg/{id}.svg`, or `svg/{style}/{id}.svg` for a set with styles |
| `source` | Optional URL template for an icon's upstream page or file: `{id}`, or `{p}` (the entry's upstream path) |
| `counts` | `icons`, icons per licence key (`licences`), `skipped_deprecated`, `rejected`, and when not zero `excluded` and `stripped` |
| `licences` | The licences table (below) |
| `excluded` | Only when something was excluded: `{path, reason}` per icon left out by a recipe rule |

Each licences entry has exactly these keys:

| Key | Meaning |
|---|---|
| `key` | Short id the index uses (`isc`, `mit-feather`, `cc-by-3.0-servier`); two entries may share an SPDX id when their credit differs |
| `spdx` | SPDX licence id (`ISC`, `MIT`, `CC-BY-4.0`, `Apache-2.0`, `CC0-1.0`) |
| `name` | Human name |
| `url` | Where the licence text is published |
| `text` | Path of the full text inside the pack, under `LICENSES/` |
| `attribution` | The licence requires credit when the icon is used |
| `credit` | Credit line template: `{name}`, `{id}`, `{author}`, `{author_ref}` (the author with the author's URL in brackets when the index has one), `{set}`, `{version}` (upstream's version) |
| `share_alike` | Adaptations must carry the same licence (CC BY-SA); no built pack has any |
| `state_changes` | The licence requires saying the icon was changed when it is (CC BY 4.0 section 3(a)(1)(B), CC BY 3.0 section 4(b), Apache-2.0 section 4(b)) |

### index.json

Compact JSON (no spaces), one object. The plugin reads it whole, so every byte counts: short keys, and anything the pack can say once is said once.

| Key | Meaning |
|---|---|
| `v` | Format version, `1` |
| `set`, `ver` | Same as `pack.json` |
| `l` | The default licence key: an icon without `l` has this one |
| `lic` | Licence key to SPDX id, so search can filter by either without `pack.json` |
| `svg` | The SVG path template, as in `pack.json` |
| `st` | Only for a set with styles: the style names, the default style first (`["outline","filled"]`, Phosphor's six weights, Material's six styles) |
| `vd` | With `st`: the style mask most icons have (bit k for `st[k]`) |
| `u` | Optional source URL template, `{id}` or `{p}` replaced |
| `au` | Optional author name to URL table (Bioicons, Reactome), used by `{author_ref}` |
| `icons` | The entries, sorted by id |

An entry:

| Key | Meaning | Present |
|---|---|---|
| `i` | Id (and file stem) | always |
| `n` | Display name | only when it says more than the id (not for a difference of case, dashes or underscores alone) |
| `t` | Tags, upstream's words and phrases (Bioicons: its category; Reactome: description and categories) | when any |
| `s` | Synonyms: the set's own aliases (old names, gene synonyms) | when any |
| `c` | Categories | when any |
| `l` | Licence key | only when not the default |
| `a` | Author (Bioicons: the author folder; Reactome: the designer) | when upstream names one |
| `cr` | Credit line | only when it differs from the licence's template rendered for this icon |
| `u` | Source URL | only when the template does not apply |
| `p` | Upstream path, for the `{p}` source template | sets whose recipe asks for it (Bioicons, Reactome, Material Symbols) |
| `v` | Style mask (bit k for `st[k]`) | only when it differs from `vd` |
| `b` | `[width, height]` of the viewBox, the same in every style | always |

Lists hold at most 64 strings of at most 200 characters; the validator refuses unknown keys, unsorted or duplicate ids, a licence key not in `lic`, an `l` equal to the default, a `v` equal to `vd`, and a `b` that is not two positive numbers. A style whose viewBox differs from the icon's first style is dropped from that icon and reported (none so far).

**Budget.** The component's linear memory is capped at 64 MiB per instance. The design target is at most 1 MiB of JSON for 6,000 icons (about 175 bytes per icon); the hard cap is 4 MiB, which the builder and the validator enforce. The validator warns above the target: Bioicons (197 bytes per icon, mostly the upstream path `p` and the display name), Reactome (212, gene synonyms and display names) and Material Symbols (358, Google's tags: about 300 bytes per icon after the reduction below) are over it; the largest, Material Symbols, is 1.41 MiB.

### Licences and credit

The licence is per icon: an icon's key is `l` or the index default, its credit line is `cr` or the licence's `credit` template rendered. The plugin shows the credit line when it inserts an icon with `attribution`, can filter search to licences the user accepts (`licences=["CC0-1.0", "MIT"]`), and keeps track of `share_alike` and `state_changes`. Credit wording follows icon-sets.md; where a licence asks that changes be indicated (CC BY 3.0 and 4.0), the line says "modified: recoloured and converted to shapes".

A recipe sets a default licence, maps per-icon licence values to keys (`licence_values`; Bioicons' licence folder), and lists overrides: names given in the recipe, names read from the licence text itself between two markers (Lucide's Feather list, matched by id or alias, every icon sharing an alias included), or an author (Bioicons' Servier icons take Servier's CC BY 4.0 wording while recording Bioicons' CC BY 3.0 label). An override name that matches nothing stops the build.

ISC and MIT ask that the copyright notice and permission notice appear "in all copies". Each pack carries the full licence file, and the MIT and ISC credit templates carry the copyright notices verbatim (a test compares Lucide's with its LICENSE). Whether a slide that shows an icon is a "copy" that needs the notice is a legal reading we do not settle; the plugin credits by default.

### What the builder refuses, and what it strips

The source is untrusted. The builder checks its size and sha256 against the recipe before opening it, reads it in memory with `zipfile` or `tarfile` (never extracting to disk, never running anything from it) and refuses the whole archive if any member has an absolute path, `..`, `.` or an empty part, a backslash or a control character (NUL, newline), is a link, device or FIFO, is encrypted, or appears twice (every name, wanted or not: two readers could keep different copies). Reads are capped per member (the recipe's `read_cap`; a member over it is reported as too large and skipped), in total (1 GiB) and in count (200,000). A checked-out folder (format `dir`, Material Symbols) is pinned instead by a manifest: sha256 over the lines `<sha256 of file>  <path>` in byte order of the path (`.git` left out), the same lines `shasum -a 256` prints, plus the total bytes. Each file is hashed as it is read, in one pass with the read cap, and the manifest is compared with the pin before anything read is used; links and special files refuse the folder. The validator applies the same name rules to a pack, and also refuses a name that appears twice in it.

Each SVG is checked by `check_svg` in `icons/pack.py`. An icon that fails any rule is refused whole, never repaired:

- **Encoding.** UTF-8 only: a NUL byte (UTF-16 and UTF-32 always have them), bytes that do not decode as UTF-8, or an XML declaration naming another encoding refuses it. A UTF-8 byte order mark is dropped.
- **DOCTYPE and entities.** `<!ENTITY` anywhere, a second DOCTYPE, or a DOCTYPE with an internal subset refuses it; a plain DOCTYPE (an SVG 1.1 public id) is removed. What ships is checked again to contain no `<!DOCTYPE` or `<!ENTITY`, and it is exactly what the parser reads.
- **Well-formed SVG.** It must parse as XML, with an `<svg>` root in the SVG namespace and a viewBox (or a plain width and height). A processing instruction anywhere (`<?xml-stylesheet?>`) refuses it.
- **Elements.** Allowed: these SVG elements only: `svg g defs symbol use switch a view title desc metadata style path rect circle ellipse line polyline polygon text tspan textPath linearGradient radialGradient stop pattern clipPath mask marker image filter` and the `fe*` filter primitives. Everything else is refused, among them `script`, `foreignObject`, `cursor`, `color-profile`, `font`, `audio`, `video`, `iframe` and every animation element (`set`, `animate`, `animateTransform`, `animateMotion`, `discard`). Elements in another namespace are refused (XHTML `<img>` or `<link>`), except Inkscape's and Sodipodi's, which are tolerated and checked like any element. A `<style>` holds text only: an element inside it is refused (text after such an element is style text too), and all its text, CDATA included, goes through the CSS rule.
- **Attributes.** Allowed in no namespace, in xlink, as `xml:space` or `xml:lang` (so `xml:base` is refused), or in the two editor namespaces. An event handler (`on` followed by letters only: `onload`, `onclick`; Inkscape's `only_selected` is not one) refuses the icon; an `href` or `xlink:href` not starting with `#` refuses it, a `data:` one as an embedded image (a raster is not vector).
- **CSS**, in every attribute value and `<style>`: a backslash (CSS escapes), a comment `/*`, `@import`, `javascript:`, `expression(`, `image-set(`, `src(`, `image(`, `element(`, `cross-fade(`, or a `url(` whose target does not start with `#`.
- **Size.** Larger than the recipe's `svg_cap` (after stripping), more than 20,000 elements, or nesting deeper than 64.

Recipes with `strip` (Bioicons, Health Icons, Reactome) run `clean_svg` first, which removes only what provably draws nothing and then hands the result to `check_svg`: `<metadata>`; every element and attribute in an editor or metadata namespace (Inkscape, Sodipodi, Adobe Illustrator, Affinity, PainterSVG, Figma, Sozi, RDF, Creative Commons, Dublin Core); Inkscape's `<flowRoot>` (SVG 1.2 flowed text, not drawn by browsers); a `<foreignObject>` that is a `<switch>` branch whose `requiredExtensions` only Illustrator implements, with a drawable fallback after it; `@font-face` rules (web fonts fetched by URL; text falls back to a local font); the external `href` of an `<a>` link (the drawing inside stays). It expands a DTD whose internal subset only declares plain text entities (Illustrator's namespace URIs: at most 32, values without `&`, `%`, `<` or quotes, none of the five predefined names, the expanded size bounded before anything is built) through the XML parser itself, so comments and CDATA are left alone; and it transcodes a declared ISO-8859-1, Windows-1252 or ASCII file, accented letters included, to UTF-8. Where stripping could change the drawing, the icon is refused instead, with the reason: an attribute in the SVG namespace under a prefix (`s:fill`, which would become live once re-serialised), text other than whitespace after an element to be removed, editor data inside text, SVG elements inside `<metadata>` or editor data (a `<style>` there still applies), a `<switch>` that would be left empty, a `<foreignObject>` a browser could take (HTML from draw.io), nesting deeper than 64. None of these occurred in the sources except one HTML `<foreignObject>` (Bioicons `intelligence`). Anything active or external stays refused. A file that changed is re-serialised and starts with a comment, `<!-- Modified from the upstream file by the pptx-icons build: ... -->`, which also serves Apache-2.0 section 4(b) and CC BY's "indicate changes"; a file that needed nothing ships as upstream's bytes.

## Readers

Each set's layout has a reader in `icons/readers.py`; everything after it (exclusions, the SVG check, ids, licences, the index) is common. Readers parse JSON, XML (under the same no-DTD rules) or TypeScript as text; they never run anything.

| Reader | Sets | Layout and metadata |
|---|---|---|
| `sidecar` | Lucide, test fixture | `icons/<name>.svg` with `icons/<name>.json` (tags, categories, aliases, deprecated); Lucide's `$extends:` and `$group:` resolved |
| `bioicons` | Bioicons | `static/icons/<licence>/<category>/<author>/<name>.svg`; licence, category and author from the path, author URLs from `authors.json`; category also a tag |
| `catalog` | Health Icons, Tabler | one JSON catalogue (a list, or an object of entries) with id, title, tags and category; SVGs per style; tag prefixes dropped (`dhis2:`) |
| `reactome` | Reactome | `icons/R-ICO-<n>.svg` with `icons/R-ICO-<n>.xml`: name, description, categories, synonyms, designer (credited) |
| `phosphor` | Phosphor | `assets/<weight>/<name>[-<weight>].svg` and `src/icons.ts` read as text: name, alias, tags (`*new*` dropped), categories |
| `styled` | Material Symbols | one path pattern per style; tags and categories by name from an optional tags file the recipe pins by sha256 (`icons/sets/material-symbols-tags.json`) |

## How a pack reaches the plugin

Plugin API 0.6 (chimaera commit f798a2ad, expected in v0.79.0) has data packs: a `[[tools]]` entry with `kind = "data"` holds `[[tools.packs]]`, each an archive the host downloads on the person's click, checks against the sha256 in the manifest while it streams, unpacks into the plugin's own folder and never runs. The component reads a pack through one bounded import, `tool_read(tool, pack, path, offset, cap)`: at most 8 MiB a call, 600 reads a minute, paths plain and relative inside that one pack, no link followed, and only a copy that is the one the manifest names. The host's limits (16 packs a plugin; unpacked, 512 MiB, 65,536 entries and 16 MiB a file) hold all seven packs: the largest unpacked is Bioicons at 224 MiB, the most files Material Symbols at 24,711.

This is the route this document asked the host for; the request went to the session working on the plugin API on 2026-11-28 and landed the same day. A reader script inside each pack, run as a job, was the alternative and was rejected: it would make a data pack a program the daemon runs. The validator still refuses a pack with an executable file or anything outside `pack.json`, `index.json`, `LICENSES/` and `svg/`.

`plugin.toml` declares one data tool, `icons`, with the seven packs. The builder prints each pack's entry:

```toml
# One pack of the data tool `icons` in plugin.toml (plugin API 0.6).
[[tools.packs]]
id = "lucide"
name = "Lucide"
version = "1.83.0"
platform = "any"
url = "https://github.com/martinappberg/chimaera-plugin-pptx/releases/download/icons-lucide-1.83.0/pptx-icons-lucide-1.83.0.zip"
sha256 = "bd04d578fe25d62f1560e866bdf850424dbf1bc91f1b098a60ef15cf59347772"
size = 786022
unpack = "zip"
```

What follows from the host's rules:

- **Each pack is one capability, sha256 included.** A new version of any pack is a plugin release that asks every user for trust again. Seven packs are seven lines on the plugin's card, each with its own Install.
- **One release per pack**, tagged `icons-<set>-<version>`, so a pack's URL never moves. The plugin's release workflow runs on `v*` tags only, so these tags start nothing.
- **Only a person installs.** An agent that searches with no pack installed is told which packs exist and that the person installs them from the plugin's card; it cannot fetch one.
- **The plugin needs chimaera 0.79.0 or later** (`[requires]` in the manifest), where 0.6 ships.

### Published, and installed through the host

The seven packs are public since 2026-11-28, one release each in this repository (`icons-<set>-<version>`, the maintainer's upload, none marked as the repository's latest release). Each public download was fetched again and is byte for byte what `plugin.toml` pins.

The Install click was then run for every pack on an isolated daemon with plugin API 0.6 (`tests/evals/run.mjs --packs download`, which calls the daemon's own install route):

| Pack | Downloaded (bytes) | Unpacked (bytes) | Seconds |
|---|---|---|---|
| Lucide 1.83.0 | 786,022 | 1,208,099 | 0.5 |
| Tabler Icons 3.53.0 | 2,742,512 | 4,409,209 | 1.3 |
| Phosphor Icons 2.1.1-2b75f3a | 3,562,325 | 4,642,417 | 1.5 |
| Material Symbols 2026.10.23-10ecc14.2 | 10,679,232 | 13,924,739 | 3.9 |
| Health Icons 3.1.0 | 1,835,398 | 3,827,908 | 0.6 |
| Bioicons 2026.11.18-30f1dd7 | 67,140,812 | 224,276,779 | 7.0 |
| Reactome icon library 99-1515550 | 9,755,326 | 29,092,122 | 2.5 |

All seven installed, each download the size the manifest names. `deck_icons` then searched all seven (310 ms for "dna"), and `add_icon` placed a Lucide and a Bioicons icon from them. With a manifest whose Lucide sha256 was changed by one digit the daemon answered "the download is not the file its plugin names (its checksum differs), so it wasn't installed", left nothing installed for that pack, and installed the pack beside it.

**Update and Remove**, on the same kind of daemon with two packs (`EVAL_STALE_PACKS=lucide`, and a `DELETE` in the probe). An older copy of Lucide was put in place first (version `0.0.0`, another sha256, as an earlier release of the plugin would have left): the daemon listed it as installed and not current, and the plugin did not read it. Install then downloaded 1.83.0 and made it current. On the daemon of that day the old version's folder stayed on disk beside the new one; the host removes it since chimaera #437, checked again on a daemon built from that commit (below). Remove answered `removed: true`; the daemon then listed the pack as not installed, `deck_icons` with `set: "lucide"` answered "The Lucide icon pack is not installed" and who installs one, and a search without `set` went on over the pack that was left. The older copy was made by hand: no pack has two published versions yet, so a real update between two releases was not run.

**What is left on disk** (a daemon built from chimaera `a8ac6063`, which has #437; `{"ls": "tools"}` in the probe lists the plugin's tools folder):

| Step | The Lucide slot afterwards |
|---|---|
| Update from the older copy | `1.83.0`, `current -> 1.83.0`: the old version's folder is gone |
| Install again, same version | `1.83.0+31b06a9c58`, `current` pointing at it: one folder, the earlier one gone |
| Daemon start with an old version's folder planted beside the current one (`EVAL_LEFTOVER_PACKS=lucide`) | `1.83.0`, `current -> 1.83.0`: the leftover is gone at the first listing after the daemon started, before any install (the harness lists before the start and at the first probe call, about two seconds after it) |
| Remove | the slot is gone; the other pack's slot is untouched |

`deck_icons` answered from the installed copy after every step, and after Remove said the pack is not installed while still searching the pack that was left.

## In the plugin

`crates/icons` (`deck-icons`) is the pack reader, the search (a port of `icons/search.py`, held to the 53 vectors), the credit line and the contact sheet; `src/icons.rs` is the two things an agent sees.

**`deck_icons {query, set?, limit?}`** reads `pack.json` and `index.json` of every installed pack (or the one named), searches them together, and answers with at most 24 icons (12 unless asked): one line each with the number on the contact sheet, the reference to insert it by (`set/id`), its styles when it has more than one (`add_icon` takes one as `style`), its name, the licence, and the credit line when the licence asks for one. The contact sheet is one PNG of numbered thumbnails drawn in the component from the icons' own SVGs, written to the plugin's output folder (the newest 24 sheets are kept). Hits from several packs are ranked by the same comparator as within a pack; a full tie between icons of two packs goes to the set id earlier in byte order (`bioicons` before `lucide`), then the icon id. On a live daemon with all seven packs installed a search took 260 to 280 ms, 30 ms with one pack named; the indexes are read and prepared on every call, with no cache between calls.

**`add_icon {slide, icon, box, color?, style?, name?}`** in `deck_edit` reads the icon's SVG from its pack and places it through the SVG converter ([svg-to-shapes.md](svg-to-shapes.md)): native shapes in the theme's text colour (`tx1`) unless `color` names another theme colour or a hex colour, for an icon drawn in `currentColor` or in one colour; an icon in several colours keeps them. When the rule keeps an icon a picture (a Bioicons or Reactome illustration with an effect shapes cannot draw, or over 800 objects), it goes in as an SVG picture with a 1,024-pixel PNG fallback drawn in the component, and the answer says why in one line.

**Credit.** Every placed icon carries `Icon <set>/<id>: <name>` in its alternative text, with the credit line after it when the licence asks for one, so `deck_read` lists it as `icon:<set>/<id>` and a later reader can tell where a drawing came from. When the licence asks for credit, the credit line is also appended to the slide's notes, once per distinct line. Which licences ask is the recipes' `attribution` flag: CC BY and CC BY-SA do; MIT and ISC are flagged too, because their notices travel "in all copies" and this document does not settle whether a slide is a copy; Apache-2.0 (Material Symbols) and CC0 are not.

**Tests without a pack.** The crate's tests read the fixture pack unpacked in `crates/icons/tests/data/fixture/` (25 icons drawn for the tests), which `icons/tests/rust_fixture.py` builds and a Python test keeps equal to the builder's output. The eval harness either installs the published packs through the daemon (`run.mjs --packs download`) or, offline, puts built archives into its isolated daemon's data folder (`run.mjs --packs DIR`), checking each archive's sha256 against the manifest.

## Search

`icons/search.py` is the reference; the Rust port in the plugin is held to `icons/tests/search_vectors.json` (53 cases on the fixture index, with `icons/synonyms.json`). For each case the port must return exactly the expected list: the same hits in the same order, and for each hit its `id`, its `tier` (0 to 4) and its `missed` words (the folded query words the icon does not match, in query order; empty for a full match). The free-text `reason`, the hit's `styles` and the case's `why` are not part of the vector contract. The cases include an adjacent transposition that only optimal string alignment counts as one edit (`muose`), a 10-letter word at distance 2 (`mikroskope`), one just past the budget (`mikroskoppe`), fuzzy candidates with another first letter (`house`, `nouse`, `kicroscope`), tag-prefix choices (`heal`, `chem`, `he`), multi-word queries with missed words (`dna microscope`, `lab mouse`), the default style ranked first (`petri`: `petri-dish` has the default style and comes before `petri-cap`, which has more coverage but only the bold style), an id's words as aliases (`rx`, titled "Prescription"), spelling and plural folding (`edema`, `oedemas`, `tumor`, `viruses`, `mitochondrion`, `species`), and a shared synonym (`flow cytometry`). The fixture has two styles (regular and bold) for that. Written to port line by line: ASCII tokenising by hand, no regular expressions, integer ranking only.

**Words.** Text is lowercased ASCII split on every character that is not a letter or digit (`Arrow_Right` and `arrow-right` are `arrow right`). Each word is folded to a singular by an irregular table (mice, people, teeth, axes; the Latin and Greek plurals a biologist types: bacteria and bacterium, mitochondria and mitochondrion, nuclei, fungi, larvae, vertebrae, criteria, loci and more, each pair folding to the form an adjective shares a prefix with; `-uses` plurals such as viruses and fetuses; species and series, which stay) and suffix rules (`-ies` to `-y`, `-sses`/`-shes`/`-ches`/`-xes`/`-zes` drop `es`, a final `s` drops unless `ss`, `us` or `is`; words of 3 letters or fewer stay). Then British and American spellings fold to one form, in words of 5 letters or more: `oe` and `ae` inside a word to `e` (oedema, haemoglobin, foetus, anaemia; not at the end, so canoe stays), a final `-our` to `-or` (tumour), `-ise`, `-ised`, `-ising`, `-isation` and `-yse` to their `-z-` forms (6 letters or more), a final `-tre` or `-bre` to `-ter` or `-ber` (centre, fibre). Both sides go through the same folding, and the fuzzy first-letter rule applies to the folded word. Stopwords (`a`, `an`, `the`, `of`, `for`, `and`, `with`, `icon`, `icons`, `symbol`) are dropped unless nothing else is left; repeated words count once. An icon's name words come from `n` when present, else from the id; with `n` present, the id's words count as alias words (Health Icons' `war` is titled "Tank").

**Matching one query word against one icon**, first that applies: a name word (tier 1), a name prefix of at least 2 letters (tier 1, partial), a tag word (tier 2), a tag prefix of at least 3 letters (tier 2, partial), an alias word (tier 3), a shared-table synonym that is a name word (tier 3, covers its letters), a shared-table synonym that is a tag or alias word (tier 3), an alias prefix (tier 3, partial), and only in the fuzzy pass, a name, tag or alias word within the edit budget (tier 4, partial). The whole query equal to the name's words is tier 0.

**Ranking**, best first, with one comparator:

1. `missed`: how many query words the icon does not match. Every word must match for a full hit; icons matching some words follow all full hits;
2. `tier`: the worst tier among the matched words;
3. `partial`: words matched only by a prefix or fuzzily, fewer first;
4. default style: in a set with styles, an icon that has the default style (`st[0]`) before one that lacks it;
5. coverage: name letters covered by the query over the name's letters, larger first, compared by cross-multiplication;
6. shorter id;
7. id, byte order.

Each hit lists its `styles`, default first, so the insert tool uses the set's default style unless asked otherwise.

**Fuzzy** is optimal string alignment distance (a transposition is one edit), allowed 0 edits for words of 4 letters or fewer, 1 for 5 to 8, 2 for 9 or more, only against vocabulary words with the same first letter. It runs only when the full hits do not fill the list.

**The shared synonym table** (`icons/synonyms.json`, 61 entries) maps words a scientist types to words icon sets use: gene, genome and sequencing to dna; bacteria to bug, germ and microbe; drug to pill and capsule; warning, caution and error to alert and exclamation; ecg to activity and pulse; histogram and regression to chart. An entry stays only when it finds icons the word alone does not.

## Open

- `deck_icons` has no filter by licence (the Python search has `licences=`); an agent sees each icon's licence and chooses.
- Every search reads and prepares the indexes again (about 270 ms for all seven packs); the component keeps nothing between calls.
- Material Symbols' tags come from Google Fonts' metadata fetched on 2026-11-29 (UTC), a month after the pinned commit; 151 of 4,118 icons still have no tags (110 have no entry in today's metadata, 41 only tags that repeat their name). The endpoint states no licence of its own; the tags are taken under the repository's Apache-2.0 reading (icon-sets.md). A refetch changes the tags file's sha256 and so the pack version.
- Material Symbols' index (358 bytes per icon) is twice the design target. Keeping only the rarer tag words per icon would bring it under, at the cost of common words like `arrow` or `chart` on icons whose name lacks them; not done.
- Among icons that match a query only by tag, search ranks by id length, so in a large tagged set the most specific icon can come late (`virus`: `coronavirus` eleventh). A better tie-break would change the search vectors and both implementations.
- The marks excluded after review (Bioicons logo elements, Tabler `mickey`, Phosphor `lego`, Material Symbols' platform and product names) wait for a person to decide whether any comes back; Material's `reg_logo_ift` is kept because its drawing could not be tied to a company.
- Licences read inside files are compared by a small table of known licence URLs; an unrecognised URL would be reported and kept (none occurred).
- Bioicons' 24 drawings of named commercial instruments and the UNECE GHS pictograms are kept as icon-sets.md says, without the visual review it asks for; no icon was looked at one by one.
- GitHub archive bytes (Bioicons, Health Icons, Reactome, Phosphor) are pinned by the sha256 downloaded on 2026-11-28; GitHub does not promise that a regenerated archive keeps the same bytes, so a later rebuild may need a re-pin after checking the content.
- Reactome's `<skip>true</skip>` (314 icons) is not documented; those icons are in the pack, as they are in the 2,571 the icon library counts.
- `state_changes` and `share_alike` are recorded. The credit line of a CC BY icon already says "modified: recoloured and converted to shapes"; nothing stops or warns when a share-alike icon goes into a deck.
- The agent runs and the first live probe had the packs put in place on disk; only the install run above downloaded them.
