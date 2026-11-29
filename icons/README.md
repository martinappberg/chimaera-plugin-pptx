# Icon packs: builder, readers, validator, search

Groundwork for inserting icons into decks: the pack format, the built packs and how they reach the plugin are in [docs/icon-packs.md](../docs/icon-packs.md); which sets may ship and on what terms in [docs/icon-sets.md](../docs/icon-sets.md). Standard library Python only (3.9 or later); the search is the reference a Rust port in the plugin is held to. Packs are data only and are not wired into the plugin yet.

| Path | What |
|---|---|
| `build_pack.py` | Builds a pack from a set recipe and an upstream source; prints its sha256, size, counts, exclusions, stripping and refusals, and the `[[tools.packs]]` entry for `plugin.toml` |
| `readers.py` | One reader per upstream layout: `sidecar` (Lucide), `bioicons`, `catalog` (Health Icons, Tabler), `reactome`, `phosphor`, `styled` (Material Symbols) |
| `pack.py` | The format: safe archive and folder reading, the SVG check and stripping, the pack validator (`python icons/pack.py PACK`) |
| `search.py` | `search(index, query, limit=20, licences=None)`, and a CLI with `--bench` |
| `synonyms.json` | The shared query-synonym table (61 entries) |
| `sets/<set>.json` | Set recipes: the upstream pin, layout, styles, exclusions, licences and overrides |
| `sets/material-symbols-tags.json` | Material Symbols' tags and categories by icon name, reduced from Google Fonts' icon metadata by `sets/make_material_tags.py`; pinned by sha256 in the recipe |
| `sets/licences/` | The licence texts the packs ship (sha256 pinned in each recipe) |
| `tests/` | `unittest` tests; `search_vectors.json` for the Rust port; `fixture/`, 25 small icons drawn for the tests in two styles (CC0, made-up metadata); `test_readers.py` builds a tiny hand-made archive in each set's layout |

## Tests

From the repository root:

```sh
python -m unittest discover -s icons/tests -t .
LUCIDE_PACK=/path/to/pptx-icons-lucide-1.83.0.zip python -m unittest discover -s icons/tests -t .   # also checks the real pack
```

They need no download and hold no real icons.

## Rebuilding the packs

Every source goes into its own new, empty folder, from the set's official source at the pinned version; nothing downloaded is run. The builder checks size and sha256 (or, for a folder, the manifest) before reading, and reads with `-I` so the current folder and user site-packages stay off the import path.

```sh
D=~/packs/dl; O=~/packs/out; mkdir -p $O
get() { mkdir "$D/$1" && curl -fL --proto '=https' --proto-redir '=https' -o "$D/$1/$2" "$3" && shasum -a 256 "$D/$1/$2"; }

get lucide lucide-icons-1.83.0.zip https://github.com/lucide-icons/lucide/releases/download/1.83.0/lucide-icons-1.83.0.zip
get bioicons bioicons.tar.gz https://github.com/duerrsimon/bioicons/archive/30f1dd71314bf99d22668318769e5f91834660ee.tar.gz
get healthicons healthicons.tar.gz https://github.com/resolvetosavelives/healthicons/archive/refs/tags/v3.1.0.tar.gz
get reactome reactome.tar.gz https://github.com/reactome/reactome_illustrations/archive/1515550198fb4001936dc3e69d50cb796d2af46b.tar.gz
get tabler tabler.tgz https://registry.npmjs.org/@tabler/icons/-/icons-3.53.0.tgz
get phosphor phosphor.tar.gz https://github.com/phosphor-icons/core/archive/2b75f3ad12b420c9504ef05df8d2564a28f8500e.tar.gz

b() { python -I icons/build_pack.py icons/sets/$1.json --source "$2" --out $O; }
b lucide $D/lucide/lucide-icons-1.83.0.zip
b bioicons $D/bioicons/bioicons.tar.gz            # about 30 s
b healthicons $D/healthicons/healthicons.tar.gz
b reactome $D/reactome/reactome.tar.gz
b tabler $D/tabler/tabler.tgz
b phosphor $D/phosphor/phosphor.tar.gz
```

Tabler comes from its own npm package (`@tabler/icons`, published by the project with npm provenance): it holds the same `icons/outline` and `icons/filled` SVGs as the repository at v3.53.0 plus `icons.json` with every icon's tags and category, in 1.3 MB instead of the whole repository; the registry's sha512 integrity was checked on download.

Material Symbols lives in a repository of several GB, so only the default size and weight is fetched, by git, from the pinned commit: the commit's trees without blobs, then the 24,943 wanted blobs by id in one request, then written to a folder by `git cat-file`, each checked against its git id. The recipe pins the folder by its manifest.

```sh
mkdir -p $D/material && cd $D/material && git init -q repo && cd repo
git remote add origin https://github.com/google/material-design-icons.git
git config core.hooksPath /dev/null
C=10ecc14790612ca8fd164e3f4ffe9c16fc50d5b7
git fetch -q --depth 1 --filter=blob:none origin $C              # about 126 MB of trees, no blobs
git ls-tree -r $C symbols/web LICENSE > ../tree.txt
# keep LICENSE and, under symbols/web/<name>/materialsymbols{outlined,rounded,sharp}/,
# <name>_24px.svg and <name>_fill1_24px.svg; write "<oid>\t<path>" lines to ../wanted.tsv
cut -f1 ../wanted.tsv | git -c fetch.negotiationAlgorithm=noop fetch -q --no-tags --no-write-fetch-head --filter=blob:none --stdin origin
# then write each wanted blob to ../files/<path> with git cat-file --batch
cd - && python -I icons/build_pack.py icons/sets/material-symbols.json --source $D/material/files --out $O
```

The build reads Material Symbols' tags from `icons/sets/material-symbols-tags.json`, which the recipe pins by sha256; rebuilding the pack needs nothing else. To refresh the tags, fetch Google Fonts' icon metadata (the URL google/material-design-icons' own `update/update_symbols.py` reads) into a new folder, reduce it, and put the new file's sha256 into the recipe's `layout.tags` and a new `version` (the pack's bytes change):

```sh
mkdir $D/material-tags && curl -fL --proto '=https' -o $D/material-tags/metadata.txt 'https://fonts.google.com/metadata/icons?incomplete=1&key=material_symbols'
python -I icons/sets/make_material_tags.py $D/material-tags/metadata.txt --source $D/material/files \
  --url 'https://fonts.google.com/metadata/icons?incomplete=1&key=material_symbols' --fetched 2026-11-29T02:07:17Z
shasum -a 256 icons/sets/material-symbols-tags.json
```

The endpoint has no pinned version: today's bytes differ from any earlier fetch, so the file's header records the URL, the time, the sha256 and size of what was fetched, and the licence reading. The script keeps, for each icon the pack ships, the Material Symbols entry's tags and categories, or the classic Material Icons entry's tags when the name has no Symbols entry, reduced to the words search can use.

The folder's pin can be checked with standard tools, which list the same lines the builder hashes (every file but `.git`, in byte order of the path): `(cd $D/material/files && find . -type f -not -path './.git/*' | sed 's|^./||' | LC_ALL=C sort | xargs shasum -a 256) | shasum -a 256` must print the recipe's `sha256`.

Validate and search any pack:

```sh
python -I icons/pack.py $O/pptx-icons-bioicons-2026.11.18-30f1dd7.zip
python -I icons/search.py $O/pptx-icons-bioicons-2026.11.18-30f1dd7.zip "petri dish"
python -I icons/search.py $O/pptx-icons-bioicons-2026.11.18-30f1dd7.zip --bench
```

The expected sha256 of every pack is in the table in docs/icon-packs.md (zlib 1.2.12). Without `--out` a pack goes to `icons/out/`, which git ignores. `--fetch NEW_EMPTY_DIR` in place of `--source` lets the builder download an archive itself (https only, size-capped, sha256 checked while it streams).

## What is in git and what is not

In git: the code, the recipes, the licence texts the packs ship, the synonym table, the test fixture and the vectors. Not in git: upstream archives and checkouts, built packs, and the archives the tests make in temporary folders. A pack would be published as a GitHub release asset at `https://github.com/martinappberg/chimaera-plugin-pptx/releases/download/icons-<set>-<version>/pptx-icons-<set>-<version>.zip`, once the host can deliver data-only downloads.

## Recipes

A recipe (`sets/<set>.json`) pins everything a build reads:

| Key | Meaning |
|---|---|
| `recipe` | `1` |
| `set`, `name`, `version` | Set id, display name, pack version (bump when the builder's output changes for the same upstream) |
| `home`, `source` | The set's site; optional icon URL template with `{id}` or `{p}` (the upstream path) |
| `built` | The build date written into `pack.json` (never the clock, so builds repeat) |
| `upstream` | `version`, `url`, `sha256`, `size`, `format` (`zip`, `tar`, `tar.gz`, `tar.xz`, or `dir` for a checked-out folder pinned by its manifest) |
| `layout` | `reader` (default `sidecar`), `root` (the archive's top folder), `base` (cut from the path the index stores), and the reader's own keys (see `readers.py`; `styled` takes `tags`: `{file, sha256}`, a tags file beside the recipe) |
| `styles` | For a set with styles: the style names, default first |
| `exclude` | Rules, each with a `reason` and one of `groups`, `name_prefix`, `name_contains` (case-insensitive), `names`, `path_suffixes`; each must match something |
| `strip` | Run `clean_svg`: remove editor and metadata data, resolve plain DTD text entities, before the SVG check |
| `svg_cap`, `read_cap` | Largest SVG shipped (after stripping); largest member read |
| `max_rejected` | How many icons may be refused before the build stops |
| `id_collisions` | Allow upstream names that make the same id (the reader's tie-breaker is appended) |
| `path_in_index` | Store each icon's upstream path (`p`) |
| `skip_deprecated` | Leave out icons whose metadata says `"deprecated": true` |
| `licence_files` | Pack path under `LICENSES/` to a `file` (beside the recipe) or archive `member`, each with its sha256 |
| `licences`, `default_licence` | The licences table (docs/icon-packs.md) and the key icons get by default |
| `licence_values` | Per-icon licence values from the reader mapped to keys |
| `overrides` | `{licence, names}`, `{licence, names_in_text: {file, after, before}}` (by id or alias) or `{licence, authors, from}` |
