# Icon packs: builder, validator, search

Groundwork for inserting icons into decks: the pack format and why it looks the way it does are in [docs/icon-packs.md](../docs/icon-packs.md). Standard library Python only (3.9 or later); the search is the reference a Rust port in the plugin is held to.

| Path | What |
|---|---|
| `build_pack.py` | Builds a pack from a set recipe and an upstream archive; prints its sha256, size, counts and a `[[tools]]` block |
| `pack.py` | The format: safe archive reading, the SVG check, the pack validator (`python icons/pack.py PACK`) |
| `search.py` | `search(index, query, limit=20, licences=None)`, and a CLI with `--bench` |
| `synonyms.json` | The shared query-synonym table (60 entries) |
| `sets/<set>.json` | Set recipes: the upstream pin, layout, licences and overrides |
| `sets/licences/` | Licence texts a recipe ships that the upstream archive lacks (sha256 pinned in the recipe) |
| `tests/` | `unittest` tests, `search_vectors.json` for the Rust port, and `fixture/`: 17 small icons drawn for the tests (CC0, made-up metadata, one deprecated) |

## Tests

From the repository root:

```sh
python -m unittest discover -s icons/tests -t .
LUCIDE_PACK=/path/to/pptx-icons-lucide-1.83.0.zip python -m unittest discover -s icons/tests -t .   # also checks the real pack
```

They need no download: the fixture's upstream archive is made from `tests/fixture/upstream/` as a stored zip, whose sha256 `tests/fixture/recipe.json` pins (a test says so when the fixture changes and the pin must follow).

## Rebuilding the Lucide pack

Download the pinned release asset once, into a new empty folder, and check it (the builder checks again before opening it):

```sh
mkdir -p ~/packs/dl ~/packs/out
curl -fL --proto '=https' -o ~/packs/dl/lucide-icons-1.83.0.zip \
  https://github.com/lucide-icons/lucide/releases/download/1.83.0/lucide-icons-1.83.0.zip
shasum -a 256 ~/packs/dl/lucide-icons-1.83.0.zip   # 784fecf81ce8876ef7fe5045c3f4465b9cb9144eb79c0302056f876ed5e91aa6, 1628829 bytes
```

Or let the builder fetch it (https only, size-capped, sha256 checked while it streams): `--fetch ~/packs/dl-new` in place of `--source`.

Build, validate, search:

```sh
python -I icons/build_pack.py icons/sets/lucide.json --source ~/packs/dl/lucide-icons-1.83.0.zip --out ~/packs/out
python -I icons/pack.py ~/packs/out/pptx-icons-lucide-1.83.0.zip
python -I icons/search.py ~/packs/out/pptx-icons-lucide-1.83.0.zip "heart pulse"
python -I icons/search.py ~/packs/out/pptx-icons-lucide-1.83.0.zip --bench
```

`-I` keeps the current folder and user site-packages off the import path while the downloaded archive is read. Add `--reader` for a pack with the route A reader script (docs/icon-packs.md). Expected for Lucide 1.83.0 without `--reader`, on a Python whose zlib is 1.2.12:

```
sha256   2ef716890c56f90f9e3db6fec1a1807705bd9f0af21e8fb5ff67792de4952332
size     785992 bytes
icons    2121  (isc 2007, mit-feather 114)
index    352198 bytes (166 per icon; cap 4194304)
skipped  19 deprecated
rejected 0
override mit-feather: 115 names (87 by id, 28 by alias) -> 114 icons
```

Without `--out` the pack goes to `icons/out/`, which git ignores.

## What is in git and what is not

In git: the code, the recipes, the Lucide LICENSE text (`sets/licences/lucide-LICENSE.txt`), the synonym table, the fixture (its SVGs, metadata, licence and recipe) and the vectors. Not in git: upstream archives, built packs (`icons/out/` or wherever `--out` points) and the fixture's archive, which the tests make in a temporary folder. A pack is published as a GitHub release asset at `https://github.com/martinappberg/chimaera-plugin-pptx/releases/download/icons-<set>-<version>/pptx-icons-<set>-<version>.zip`, and its sha256 and size go into `plugin.toml` from the printed block.

## Recipes

A recipe (`sets/<set>.json`) pins everything a build reads:

| Key | Meaning |
|---|---|
| `recipe` | `1` |
| `set`, `name`, `version` | Set id, display name, pack version (bump when the builder's output changes for the same upstream) |
| `home`, `source` | The set's site; optional icon page URL template with `{id}` |
| `built` | The build date written into `pack.json` (never the clock, so builds repeat) |
| `upstream` | `version`, `url` (https), `sha256`, `size`, `format` (`zip`, `tar`, `tar.gz`, `tar.xz`) |
| `layout` | `svg` and optional `meta` member patterns with `{name}` (`icons/{name}.svg`, `icons/{name}.json`), `meta_required` |
| `skip_deprecated` | Leave out icons whose metadata says `"deprecated": true` |
| `svg_cap`, `max_rejected` | Largest SVG accepted; how many icons may be rejected before the build stops |
| `licence_files` | Pack path under `LICENSES/` to a `file` (beside the recipe) or archive `member`, each with its sha256 |
| `licences`, `default_licence` | The licences table (docs/icon-packs.md) and the key icons get by default |
| `licence_values` | Per-icon `licence`/`license` values in upstream metadata mapped to keys |
| `overrides` | `{licence, names}` or `{licence, names_in_text: {file, after, before}}`: icons by id or alias that take another licence |

Sidecar metadata may carry `name`, `tags`, `categories` (or `category`), `aliases` (strings or `{name}`), `deprecated`, `author`, `credit` and `licence`/`license`. Lucide's `$extends:<icon>` (take that icon's tags or categories) and `$group:<name>` (the group's name as a tag) are resolved at build time.
