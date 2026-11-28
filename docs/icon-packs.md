# Icon packs

Agents search icon sets by words ("dna", "mouse", "arrow right") and insert an icon into a slide as native PowerPoint shapes. The sets cannot live in the component: the wasm is capped at 16 MiB. So each set is a **pack**, a version-pinned, sha256-pinned zip the host downloads when the user clicks Install, carrying an offline search index, the SVGs and the licence texts. Science sets mix licences per icon (Bioicons: CC0, CC BY, CC BY-SA, MIT and BSD, each icon with its author), so licence and credit live per icon in the index.

This document is the format, how the host installs a pack, the two ways the plugin can read one, and the search. The builder, validator and search are in `icons/` (see [icons/README.md](../icons/README.md)); the plugin side (reading a pack, the insert tool) is not built yet.

## The pack

A pack is one zip, `pptx-icons-<set>-<version>.zip`, with every file at its root:

| Path | What |
|---|---|
| `pack.json` | What the pack is: set, versions, upstream pin, counts, the licences table |
| `index.json` | One compact entry per icon: what search and the insert tool need, nothing else |
| `svg/<id>.svg` | The icons, upstream's bytes (a plain DOCTYPE removed), one per index entry |
| `LICENSES/<file>` | The full licence texts the licences table points to |
| `bin/deck-icons-<set>` | Only with `--reader` (route A below): a POSIX `sh` reader, mode 0755 |

Nothing else is allowed: the validator refuses a missing or an extra file. Icon ids are lowercase ASCII letters, digits and single dashes, at most 64 characters, so an id is also a safe file name and a safe shell argument. The builder makes ids from upstream names (lowercased, every other character a dash) and stops if two names make the same id.

The zip is deterministic: entries sorted by name, every timestamp 1980-01-01 00:00, Unix mode 0644 (0755 for the reader), no directory entries, deflate level 9, and the build date in `pack.json` comes from the recipe, never the clock. The same recipe and archive give the same bytes: the test builds the fixture twice and compares, and the Lucide pack came out byte-identical under Python 3.9, 3.13 and 3.14 on this Mac. Deflate output depends on the zlib implementation, so a machine whose Python links zlib-ng or another deflate may produce other bytes; the builder prints its zlib version, and the published pack is the one CI or the maintainer built and pinned.

### pack.json

Indented JSON, small, read once.

| Key | Meaning |
|---|---|
| `schema` | Format version, `1` |
| `set`, `name`, `version` | Set id (`lucide`), display name, pack version (also the `[[tools]]` version; bump it when the builder's output changes for the same upstream) |
| `home` | The set's website (https) |
| `built` | `YYYY-MM-DD`, from the recipe |
| `upstream` | `version`, `url`, `sha256`, `size` of the archive the pack was built from |
| `index` | `path` (`index.json`), its `sha256` and `bytes`, checked by the validator |
| `svg` | `svg/{id}.svg`, the path template for every icon |
| `source` | Optional URL template for an icon's upstream page, `{id}` replaced |
| `counts` | `icons`, icons per licence key (`licences`), `skipped_deprecated`, `rejected` |
| `licences` | The licences table (below) |
| `reader` | `bin/deck-icons-<set>` when the pack carries the route A reader |

Each licences entry has exactly these keys:

| Key | Meaning |
|---|---|
| `key` | Short id the index uses (`isc`, `mit-feather`, `cc-by-4.0`); two entries may share an SPDX id when their credit differs |
| `spdx` | SPDX licence id (`ISC`, `MIT`, `CC-BY-4.0`) |
| `name` | Human name |
| `url` | Where the licence text is published |
| `text` | Path of the full text inside the pack, under `LICENSES/` |
| `attribution` | The licence requires credit when the icon is used |
| `credit` | Credit line template: `{name}`, `{id}`, `{author}`, `{set}`, `{version}` (upstream's version) |
| `share_alike` | Adaptations must carry the same licence (CC BY-SA): an agent that edits such an icon makes the slide's copy BY-SA |
| `state_changes` | The licence requires saying the icon was changed when it is (CC BY 4.0 section 3(a)(1)(B)): the plugin adds "modified" to the credit line when an agent recolours, crops or edits the icon. Whether converting the drawing to PowerPoint shapes alone is a change is a judgement for the maintainer; CC 4.0 treats pure format shifting as permitted technical modification |

### index.json

Compact JSON (no spaces), one object. The plugin reads it whole, so every byte counts: short keys, and anything the pack can say once is said once.

| Key | Meaning |
|---|---|
| `v` | Format version, `1` |
| `set`, `ver` | Same as `pack.json` |
| `l` | The default licence key: an icon without `l` has this one |
| `lic` | Licence key to SPDX id, so search can filter by either without `pack.json` |
| `svg` | `svg/{id}.svg` (an icon's SVG path; never stored per icon) |
| `u` | Optional source URL template, `{id}` replaced |
| `icons` | The entries, sorted by id |

An entry:

| Key | Meaning | Present |
|---|---|---|
| `i` | Id (and file stem) | always |
| `n` | Display name | only when it is not the id with dashes as spaces |
| `t` | Tags, upstream's words and phrases | when any |
| `s` | Synonyms: the set's own aliases (old names, alternative names) | when any |
| `c` | Categories | when any |
| `l` | Licence key | only when not the default |
| `a` | Author | when upstream names one |
| `cr` | Credit line | only when it differs from the licence's template rendered for this icon |
| `u` | Source URL | only when the template does not apply |
| `b` | `[width, height]` of the viewBox | always |

Lists hold at most 64 strings of at most 200 characters; the validator refuses unknown keys, unsorted or duplicate ids, a licence key not in `lic`, an `l` equal to the default, and a `b` that is not two positive numbers.

**Budget.** The component's linear memory is capped at 64 MiB per instance and one `output_read` returns at most 8 MiB. The design target is at most 1 MiB of JSON for a set of 6,000 icons (about 175 bytes per icon); the hard cap is 4 MiB, which the builder and the validator enforce (the validator reads at most 4 MiB of `index.json` and refuses more). The validator warns above the target. Measured on Lucide 1.83.0: **352,198 bytes for 2,121 icons, 166 bytes per icon**, so 6,000 such icons would be about 996 KB. Lucide's tags are long (its `$extends` directives copy a parent's tags into each variant); a set with sparser metadata, like Bioicons (name, category, author, licence), will be well under.

### Licences and credit

The licence is per icon: an icon's key is `l` or the index default, its credit line is `cr` or the licence's `credit` template rendered with the icon's name, id, author, the set's name and upstream version. The plugin shows the credit line when it inserts an icon with `attribution`, can filter search to licences the user accepts (`licences=["CC0-1.0", "MIT"]`), and keeps track of `share_alike` and `state_changes`.

A recipe sets a default licence, maps per-icon licence values in upstream metadata to keys (`licence_values`), and lists overrides: names given in the recipe, or read from the licence text itself between two markers. Lucide is ISC except the icons its LICENSE lists as derived from Feather, which are MIT, Copyright (c) 2013-present Cole Bemis. That list uses Feather's names; 28 of its 115 names are now aliases in Lucide (`alert-circle` is `circle-exclamation-point`), so an override matches an id or an alias, and a name that matches neither stops the build. When two icons share the alias an override names, both take the licence and the build report lists the alias and the icons (none in Lucide 1.83.0). `trash` and `trash-2` are both on the list and are one Lucide icon today, so 115 names give 114 MIT icons. The LICENSE text ships in the pack.

ISC and MIT ask that the copyright notice and permission notice appear "in all copies". The pack carries the full LICENSE, and the credit templates carry the copyright notices verbatim from it (a test compares them), so the line the plugin puts in a deck's notes reads, for an ISC icon, "dna icon from Lucide 1.83.0, https://lucide.dev, ISC License, Copyright (c) 2026 Lucide Icons and Contributors", and for a Feather-derived one names the MIT License with "Copyright (c) 2013-present Cole Bemis" and Lucide's ISC notice for Lucide's changes. Whether a slide that shows an icon is a "copy" that needs the notice is a legal reading we do not settle; the plugin credits by default.

### What the builder refuses

The upstream archive is untrusted. The builder checks its size and sha256 against the recipe before opening it, reads it in memory with `zipfile` or `tarfile` (never extracting to disk, never running anything from it) and refuses the whole archive if any member has an absolute path, `..`, `.` or an empty part, a backslash or NUL, is a link, device or FIFO, is encrypted, or appears twice; reads are capped per member (the recipe's `svg_cap`, default 2 MiB; 256 KiB for metadata), in total (1 GiB) and in count (200,000).

Each SVG is checked by `check_svg` in `icons/pack.py`. An icon that fails any rule is rejected whole, never repaired, so what ships is what upstream drew. The rules, in order:

- **Encoding.** The file must be UTF-8: a NUL byte (UTF-16 and UTF-32 always have them), bytes that do not decode as UTF-8, or an XML declaration naming any encoding other than UTF-8 rejects it. A UTF-8 byte order mark is dropped. A byte search for DOCTYPE or ENTITY cannot see through UTF-16, so other encodings are refused rather than decoded.
- **DOCTYPE and entities.** On the decoded text, `<!ENTITY` anywhere, a second DOCTYPE, or a DOCTYPE with an internal subset (`[`) rejects the icon; a plain DOCTYPE (an SVG 1.1 public id) is removed. What ships is that text encoded as UTF-8, checked again to contain no `<!DOCTYPE` or `<!ENTITY`, and it is exactly what the parser reads, so no entity can be declared and an entity bomb never reaches the parser.
- **Well-formed SVG.** It must parse as XML, with an `<svg>` root in the SVG namespace and a viewBox (or a plain width and height). A processing instruction anywhere, the prolog included (`<?xml-stylesheet?>`), rejects it; the XML declaration is not one.
- **Elements.** Allowed: these SVG-namespace elements only: `svg g defs symbol use switch a view title desc metadata style path rect circle ellipse line polyline polygon text tspan textPath linearGradient radialGradient stop pattern clipPath mask marker image filter` and the `fe*` filter primitives. Everything else in the SVG namespace is refused, among them `script`, `foreignObject`, `cursor`, `audio`, `video`, `iframe` and every animation element (`set`, `animate`, `animateTransform`, `animateMotion`, `discard`): a static icon has none, and an animation can retarget an `href`. Elements in any other namespace are refused (XHTML `<img>` or `<link>`), except the inert editor namespaces of Inkscape (`http://www.inkscape.org/namespaces/inkscape`) and Sodipodi (`http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd`), which are tolerated and still checked like any element. RDF, Creative Commons and Dublin Core metadata (common in Inkscape exports) are not tolerated yet.
- **Attributes.** Allowed in no namespace, in xlink, as `xml:space` or `xml:lang` (so `xml:base` is refused), or in the two editor namespaces; any other namespace is refused. An `on*` attribute, and an `href` or `xlink:href` whose value does not start with `#` (after trimming spaces), reject the icon.
- **CSS**, in every attribute value and every `<style>` element: a backslash (CSS escapes such as `u\72l(` or `@\69mport`), a comment `/*`, `@import`, `javascript:`, `expression(`, `image-set(`, `src(`, `image(`, `element(` or `cross-fade(`, or a `url(` whose target does not start with `#`.
- **Size.** Larger than the recipe's `svg_cap`, more than 20,000 elements, or nesting deeper than 64.

Rejections are counted by reason and listed; the build stops if there are more than the recipe's `max_rejected` (0 for Lucide, which has none). The validator runs the same check over every SVG in a pack.

## How the host installs a pack

Facts from the host's code, `crates/chimaera-server/src/plugins/{platform,toolchain,capabilities,runtime,hostfns}.rs` at chimaera commit ba9fdc84.

A plugin's `plugin.toml` declares side downloads as `[[tools]]`, at most 8 per plugin:

- `id` (lowercase letters, digits, dashes), `name`, `version` (ASCII alphanumerics and `._-+`, at most 64 bytes);
- `programs`: required and non-empty, each named in a `[[programs]]` entry. The mechanism is shaped for programs, not data;
- optional `home` (https) and optional `setup` steps (run once after unpacking, as jobs of the tool's own programs);
- `[[tools.artifacts]]`, one per platform: `platform` (`linux-x86_64`, `linux-aarch64`, `macos-x86_64`, `macos-aarch64`; there is no "any", so a data pack lists the same URL and sha256 four times), `url` (https only, and none of `/latest/`, `/latest`, `/daily/`, `/nightly/`, `/main/`, `/master/`), `sha256` (64 hex, required, checked while the download streams), `size` (bytes; the download stops past it; at most 2 GiB), `unpack` (`tar`, `tar.gz`, `tar.xz`, `zip`, `none`) and optional `bin` (a relative folder in the unpacked tree that joins the PATH of this plugin's jobs only).

The unpacker is trusted host code. It extracts into a fresh empty folder, refuses absolute paths, `..`, hard links, devices and FIFOs, allows only relative symlinks that stay inside, keeps a file's execute bits (a zip entry's Unix mode with any execute bit becomes 0755, else 0644) and stops at 4 GiB or 200,000 entries. A tool lands in `<data dir>/tools/<plugin>/<tool>/<version>/` behind an atomic `current` link, with two versions kept; a host setting can move that root. Tools install only on the user's click (the card's Install, or an `install-tool` action from the plugin's screen). `tool_state(tool)` tells the plugin `installed {version, bytes}`, `current`, `installing` and `progress`, but not the folder's path.

**Trust.** Every artifact adds an atom `["download", id, name, version, platform, host, sha256]` to the plugin's capability set. The capability digest is the SHA-256 of the sorted atoms; the lock records the digest the maintainers approved, and a user's trust answer covers one digest. So adding a pack, or bumping a pack's version or sha256, changes the digest and asks every user for trust again, and the card gains the line "Downloads <name> <version> from <host> when you ask, into its own folder (nothing else on the system changes)". `download` is a privileged kind; this plugin is already privileged (it declares the programs `soffice` and `cp`), so its tier does not change. This is expected, and each pack release is a trust prompt by design.

**The gap.** The wasm component cannot read a tool's folder. It can read workspace files (`host.read`) and its own per-workspace output folder (`output_read(path, offset, cap)`, at most 8 MiB per call; 1 GiB per plugin), and it can start a job of a declared program with `cwd` in the workspace or the output folder and an installed tool's `bin` on that job's PATH. Its memory is capped at 64 MiB per instance.

## Two ways to reach a pack's files

The pack format serves both; neither plugin side is built.

**A. Works with today's host: a reader program in the pack.** The builder's `--reader` flag (off by default) adds `bin/deck-icons-<set>`, a POSIX `sh` script of about 40 lines. `deck-icons-<set> index` copies `pack.json` and `index.json`, `deck-icons-<set> svg ID...` copies the named SVGs, from the pack's own folder into the job's working directory, which the plugin sets to its output folder, where `output_read` reads them. What it guarantees: it runs with `LC_ALL=C` and refuses any argument with a character outside the spelled-out set `abcdefghijklmnopqrstuvwxyz0123456789-` (no locale-dependent ranges), so no argument can be a path; it refuses an unknown id before copying anything; it never writes through a link: a destination that exists as a symlink, or as anything but a plain file, stops it (`[ -L ]`, checked just before each copy, so not atomic against a concurrent writer in the output folder, which only the plugin's own jobs write); it has no `eval`, no network, no variables in command position, and copies only from its own folder. The tests run it against the fixture pack, links included. The `[[tools]]` entry names it in `programs` with `bin = "bin"`, plus a `[[programs]]` entry `name = "deck-icons-<set>"`. Costs: a shell script inside a downloaded archive that the host runs (auditable at a glance, but it is downloaded code that executes); one more `[[programs]]` entry, a new `program` atom, per pack; a job per read (the index once per pack version, then SVGs as they are inserted, each cached in the output folder afterwards); and a copy of what was read in the output folder. Unverified: how the card presents a declared program that exists only once its tool is installed.

**B. A small host addition: data tools.** Three changes in the host: `programs` optional for a tool that declares no `bin` (a data tool), a platform-independent artifact (`platform = "any"`, one atom instead of four identical ones), and a bounded `tool_read(tool, path, offset, cap)` beside `output_read`, reading below the tool's `current` folder with the unpacker's path rules and the same 8 MiB per call. The plugin then reads `index.json` and SVGs directly; the pack needs no script and nothing from it ever runs. Cost: a host API change and a version of the plugin API that requires it.

**Recommendation: B.** A pack is data, and B keeps it data: nothing downloaded ever executes, the trust card can say so, there is no job per read and no copy in the output folder, and one artifact replaces four duplicates. The host is maintained alongside this plugin and the change is small and self-contained (an optional field, one platform value, one read call shaped like one that exists). A is the fallback if packs must ship before the host changes: build with `--reader`, and drop the script in the next pack version once `tool_read` exists. Both routes read the same `pack.json`, `index.json` and `svg/`, so the plugin's search and insert code is the same either way.

### The [[tools]] block

The builder prints it. For the Lucide pack built without the reader (route B; today's host refuses `programs = []`):

```toml
[[tools]]
id = "icons-lucide"
name = "Lucide icons"
version = "1.83.0"
programs = []
home = "https://lucide.dev"

[[tools.artifacts]]
platform = "linux-x86_64"
url = "https://github.com/martinappberg/chimaera-plugin-pptx/releases/download/icons-lucide-1.83.0/pptx-icons-lucide-1.83.0.zip"
sha256 = "bd04d578fe25d62f1560e866bdf850424dbf1bc91f1b098a60ef15cf59347772"
size = 786022
unpack = "zip"

# ... the same artifact for linux-aarch64, macos-x86_64, macos-aarch64
```

With `--reader` the block names `programs = ["deck-icons-lucide"]`, adds `bin = "bin"` to each artifact and prints the `[[programs]]` entry; the pack's sha256 differs.

## Search

`icons/search.py` is the reference; the Rust port in the plugin is held to `icons/tests/search_vectors.json` (38 cases on the fixture index, with `icons/synonyms.json`). For each case the port must return exactly the expected list: the same hits in the same order, and for each hit its `id`, its `tier` (0 to 4) and its `missed` words (the folded query words the icon does not match, in query order; empty for a full match). The free-text `reason` and the case's `why` are not part of the contract. The cases include an adjacent transposition that only optimal string alignment counts as one edit (`muose`), a 10-letter word at distance 2 (`mikroskope`), one just past the budget with no hit (`mikroskoppe`), tag-prefix choices (`heal`, `chem`, and `he`, where a 2-letter tag prefix does not count), and multi-word queries with missed words (`dna microscope`, `lab mouse`). Written to port line by line: ASCII tokenising by hand, no regular expressions, integer ranking only.

**Words.** Text is lowercased ASCII split on every character that is not a letter or digit (`Arrow_Right` and `arrow-right` are `arrow right`). Each word is folded to a singular by a small irregular table (mice, people, teeth, axes, ...) and suffix rules (`-ies` to `-y`, `-sses`/`-shes`/`-ches`/`-xes`/`-zes` drop `es`, a final `s` drops unless `ss`, `us` or `is`; words of 3 letters or fewer stay). Both sides go through the same folding, so a rule only has to agree with itself. Stopwords (`a`, `an`, `the`, `of`, `for`, `and`, `with`, `icon`, `icons`, `symbol`) are dropped unless nothing else is left; repeated words count once.

**Matching one query word against one icon**, first that applies: a name word (tier 1), a name prefix of at least 2 letters (tier 1, partial), a tag word (tier 2), a tag prefix of at least 3 letters (tier 2, partial), an alias word (tier 3), a shared-table synonym that is a name word (tier 3, covers its letters), a shared-table synonym that is a tag or alias word (tier 3), an alias prefix (tier 3, partial), and only in the fuzzy pass, a name, tag or alias word within the edit budget (tier 4, partial). The whole query equal to the name's words is tier 0.

**Ranking**, best first, with one comparator:

1. `missed`: query words the icon does not match. Every word must match for a full hit; icons matching some words follow all full hits, so they only fill the list;
2. `tier`: the worst tier among the matched words (0 exact name, 1 name, 2 tag, 3 synonym, 4 fuzzy);
3. `partial`: words matched only by a prefix or fuzzily, fewer first (so the tag `lab` ranks before the tag prefix of `label`);
4. coverage: name letters covered by the query over the name's letters, larger first, compared by cross-multiplication;
5. shorter id;
6. id, byte order.

Steps 1 and 3 extend the order given in the brief (exact name, name word or prefix, tag, synonym, fuzzy; then coverage, shorter name, id): without them, "lab" put `tag` and `tags` (tag prefix of "label") above `beaker` (tag "lab").

**Fuzzy** is optimal string alignment distance (a transposition is one edit), allowed 0 edits for words of 4 letters or fewer, 1 for 5 to 8, 2 for 9 or more. It runs only when the full hits do not fill the list, against the index's vocabulary (each distinct word once), so "microscpe" finds `microscope` and "hart" finds nothing.

**The shared synonym table** (`icons/synonyms.json`, 60 entries) maps words a scientist types to words icon sets use: gene, genome and sequencing to dna; bacteria to bug, germ and microbe; drug to pill and capsule; warning, caution and error to alert and exclamation; ecg to activity and pulse; histogram and regression to chart. An entry stays only when it finds icons the word alone does not, on Lucide or (for words such as microbe, zebrafish and nematode) in the vocabulary science sets name icons by; candidates whose words Lucide already tags (blood, data, statistics, team) were dropped.

**Measured** on the Lucide pack, Python 3.13 on this Mac: loading and validating the pack (every SVG checked) 69 ms, preparing the index for search 24 ms, 100 typical queries 453 ms in all (median 2.7 ms, slowest 15 ms; the slow ones are the fuzzy pass over the 4,566-word vocabulary). The Rust port should be well under that.

## Open

- The plugin side: reading the index and SVGs by route A or B, caching the prepared index, the insert tool (SVG paths to DrawingML), and how credit lines reach the slide or its notes.
- Bioicons needs a reader for its catalogue layout (one JSON list of name, category, author and licence) instead of Lucide's one sidecar JSON per icon, and its licence strings mapped to keys; the index format already carries per-icon licence, author and credit.
- `state_changes` and `share_alike` are recorded; what the plugin does with them when an agent recolours an icon is not decided.
- The Lucide licence URL in the recipe points at the 1.83.0 tag; the shipped text is a copy fetched from that URL on 2026-11-28 and committed under `icons/sets/licences/` (sha256 pinned in the recipe); the builder does not fetch it again.
- Packs are not published: the release `icons-lucide-1.83.0` and its asset do not exist yet, and `plugin.toml` is unchanged.
