# Icon sets: licence verification

Six sets may ship in downloadable packs: Lucide, Tabler Icons, Phosphor Icons, Material Symbols, Health Icons, and the Reactome icon library, each with its licence text and a per-icon credit line, and Bioicons may ship too, but only its CC0, CC BY and MIT groups (its 39 CC BY-SA icons and its 3 BSD icons, all product logos, stay out of the default pack). NIH BioArt is search-and-fetch only, because every entry carries its own licence that has to be read at fetch time. Servier Medical Art is left out as a separate source (no repository or API, and its site terms forbid automated access to "Site Content"), although 1,375 Servier drawings reach users through Bioicons' CC BY 3.0 group.

All facts below were read on 2026-11-28 from the sources linked. Licence texts and metadata were saved under the session scratch folder `dl/licences/<set>/`; no icon archive or icon file was downloaded, and icon counts come from repository trees or the sets' own search APIs.

| Set | Version checked | Icons | Licence (text read) | Conclusion | Attribution required | Modification allowed | Checked |
|---|---|---|---|---|---|---|---|
| Lucide | tag 1.83.0 | 2,140 SVGs | ISC, plus MIT for Feather-derived icons ([LICENSE@1.83.0](https://raw.githubusercontent.com/lucide-icons/lucide/1.83.0/LICENSE)) | PACK | Notice in pack: yes; credit in deck: recommended | yes | 2026-11-28 |
| Tabler Icons | tag v3.53.0 | 6,563 SVGs (5,509 outline, 1,054 filled) | MIT ([LICENSE@v3.53.0](https://github.com/tabler/tabler-icons/blob/v3.53.0/LICENSE)) | PACK (brand icons excluded) | Notice in pack: yes; credit in deck: recommended | yes | 2026-11-28 |
| Phosphor Icons | core 2.1.1 at commit 2b75f3a (last tag v2.0.8) | 1,512 icons x 6 weights | MIT ([LICENSE@2b75f3a](https://github.com/phosphor-icons/core/blob/2b75f3ad12b420c9504ef05df8d2564a28f8500e/LICENSE)) | PACK (logo icons excluded) | Notice in pack: yes; credit in deck: recommended | yes | 2026-11-28 |
| Material Symbols | google/material-design-icons commit 10ecc14 | 4,157 icon names | Apache-2.0 ([LICENSE@10ecc14](https://github.com/google/material-design-icons/blob/10ecc14790612ca8fd164e3f4ffe9c16fc50d5b7/LICENSE)) | PACK | Licence copy and modified-file notice in pack: yes; credit in deck: optional | yes | 2026-11-28 |
| Health Icons | tag v3.1.0 | 776 icons (2,128 SVG files over 4 styles) | CC0-1.0 ([LICENSE@v3.1.0](https://github.com/resolvetosavelives/healthicons/blob/v3.1.0/LICENSE)) | PACK (logo icons excluded) | no | yes | 2026-11-28 |
| Reactome icon library | Reactome release 98; illustrations repo VERSION 99 at commit 1515550 | 2,571 | CC-BY-4.0 ([reactome.org/license](https://reactome.org/license), section 1a) | PACK | yes | yes, changes must be indicated | 2026-11-28 |
| Bioicons | main at commit 30f1dd7 (last tag Nov2024) | 2,830 SVGs | per icon: CC0-1.0, CC-BY-3.0, CC-BY-4.0, CC-BY-SA-3.0, CC-BY-SA-4.0, MIT, BSD-3-Clause ([licence folders@30f1dd7](https://github.com/duerrsimon/bioicons/tree/30f1dd71314bf99d22668318769e5f91834660ee/static/icons)) | PACK for CC0, CC BY, MIT groups (logos excluded); CC BY-SA and BSD (3 product logos) excluded | yes for CC BY (2,260 icons), MIT and BSD; no for CC0 | yes (CC BY: must say it was modified) | 2026-11-28 |
| NIH BioArt | no public version | "2,000+" (site's own figure) | per entry; site terms at [bioart.niaid.nih.gov/terms](https://bioart.niaid.nih.gov/terms) | FETCH-ONLY | per entry | per entry | 2026-11-28 |
| Servier Medical Art | no public version | "more than 3,000" (site's own figure) | CC-BY-4.0 for images ([terms of use](https://smart.servier.com/terms-of-use/)) | LEFT OUT (as a direct source) | yes | yes, changes must be indicated | 2026-11-28 |

## Lucide

Verified on 2026-11-28 by the session that built the Lucide pack (it read the LICENSE at the tag and matched the archive's sha256 to the release's own digest); not re-checked in the pass that read the other eight. Tag 1.83.0 (published 2026-11-28, [release](https://github.com/lucide-icons/lucide/releases/tag/1.83.0)); the release asset `lucide-icons-1.83.0.zip` holds 2,140 SVGs, sha256 `784fecf81ce8876ef7fe5045c3f4465b9cb9144eb79c0302056f876ed5e91aa6`. The [LICENSE at the tag](https://raw.githubusercontent.com/lucide-icons/lucide/1.83.0/LICENSE) is the ISC License, "Copyright (c) 2026 Lucide Icons and Contributors", followed by a list of 100+ icons derived from Feather that are under the MIT License, "Copyright (c) 2013-present Cole Bemis".

Redistribution in a pack: allowed, provided the pack carries the whole LICENSE file (both notices). Modification (recolouring, conversion to shapes): allowed. Attribution: ISC and MIT require the copyright and permission notice in copies of the software; neither asks for a credit line in a work that uses an icon. Per-icon variation: the Feather-derived icons listed in LICENSE are MIT and the rest ISC; the pack index should record which. Brand icons: no company logos by file name in 1.83.0; technology marks remain (`bluetooth*`, `usb`, `nfc`, `bitcoin`), see Not verified.

Credit line for a deck: `Icons: Lucide (https://lucide.dev), ISC License; Feather-derived icons MIT License, Copyright (c) 2013-present Cole Bemis. Recoloured.`

Conclusion: PACK.

## Tabler Icons

Source: [tabler/tabler-icons](https://github.com/tabler/tabler-icons), latest release [v3.53.0](https://github.com/tabler/tabler-icons/releases/tag/v3.53.0) (published 2026-11-24, commit 999041d). The [LICENSE at v3.53.0](https://github.com/tabler/tabler-icons/blob/v3.53.0/LICENSE) is the MIT License, "Copyright (c) 2020-2026 Paweł Kuna". The README at the tag says "Tabler Icons is licensed under the MIT License" and gives the count as 6563, which matches the tree: 5,509 SVGs in `icons/outline` and 1,054 in `icons/filled` (GitHub git trees API, recursive, not truncated).

Redistribution in a pack: allowed with the MIT notice. Modification: allowed. Attribution: the MIT notice must travel with the pack; no credit line is required in a deck. Per-icon variation: none in the licence.

Trademarks: 413 icons are named `brand-*` (378 outline, 35 filled), for example `brand-angular`. They depict third-party logos; the MIT licence covers Tabler's drawing, not the marks, and MIT grants no trademark rights. Leave `brand-*` out of the default pack, or put them in a separate opt-in pack that tells the user that logo use is governed by each owner's brand rules.

Credit line for a deck: `Icons: Tabler Icons (https://tabler.io/icons), MIT License, Copyright (c) 2020-2026 Paweł Kuna. Recoloured.`

Conclusion: PACK, without `brand-*` icons by default.

## Phosphor Icons

Source: [phosphor-icons/core](https://github.com/phosphor-icons/core). The last git tag is v2.0.8 (1,248 icons per weight), but `main` is 26 commits ahead and its `package.json` and the npm registry's `@phosphor-icons/core` latest both say version 2.1.1; pin to `main` commit [2b75f3a](https://github.com/phosphor-icons/core/tree/2b75f3ad12b420c9504ef05df8d2564a28f8500e) (2026-01-06). At that commit `assets/regular` holds 1,512 SVGs, and the set has six weights (thin, light, regular, bold, fill, duotone), counted with the git trees API. The [LICENSE at 2b75f3a](https://github.com/phosphor-icons/core/blob/2b75f3ad12b420c9504ef05df8d2564a28f8500e/LICENSE) is the MIT License, "Copyright (c) 2023 Phosphor Icons", identical to the one at v2.0.8; the README ends with "MIT © Phosphor Icons".

Redistribution: allowed with the MIT notice. Modification: allowed. Attribution: MIT notice in the pack; no deck credit required.

Trademarks: 78 icons are named `*-logo` (for example `apple-logo`, `google-logo`, `microsoft-powerpoint-logo`, `open-ai-logo`, `paypal-logo`). Treat them as Tabler's brand icons: out of the default pack.

Credit line for a deck: `Icons: Phosphor Icons (https://phosphoricons.com), MIT License, Copyright (c) 2023 Phosphor Icons. Recoloured.`

Conclusion: PACK, without `*-logo` icons by default, pinned to a commit because 2.1.1 has no tag.

## Material Symbols (Google)

Source: [google/material-design-icons](https://github.com/google/material-design-icons), default branch `master` at commit [10ecc14](https://github.com/google/material-design-icons/tree/10ecc14790612ca8fd164e3f4ffe9c16fc50d5b7) ("Update Symbols", 2026-10-23). The newest release tag (4.0.0, 2020) predates Material Symbols, so pin to the commit. The README says the `symbols` and `variablefont` directories hold Material Symbols; `symbols/web` has 4,157 icon directories (git trees API), each with Outlined, Rounded and Sharp styles and fill, grade and size variants (504 SVG files for the first icon, `10k`, in the Outlined style alone). The [LICENSE](https://github.com/google/material-design-icons/blob/10ecc14790612ca8fd164e3f4ffe9c16fc50d5b7/LICENSE) is the Apache License 2.0. There is no NOTICE file at that commit (`NOTICE` returns 404), so section 4(d) adds nothing.

The README's licence section says the icons are under Apache 2.0, "Feel free to remix and re-share these icons", and "We'd love attribution in your app's *about* screen, but it's not required." The same README says Google "does not include 3rd-party logos among the Material Symbols or Material Icons due to legal reasons."

Redistribution: allowed. Apache-2.0 conditions for the pack: section 4(a) a copy of the licence goes in the pack; 4(b) any file we modify (an optimised or recoloured SVG) must carry a prominent notice that we changed it; 4(c) keep any copyright notices present in the source files; section 6 grants no right to Google's trademarks, so the pack must not present itself as Google's. Modification: allowed. Attribution in a deck: not required; a credit line is good practice.

Natural route: the repository (static SVGs), so no Google Fonts API terms apply; fetching from the Google Fonts API instead would bring in that API's terms, which were not read.

Credit line for a deck: `Icons: Material Symbols by Google (https://fonts.google.com/icons), Apache License 2.0. Recoloured.`

Conclusion: PACK.

## Health Icons

Source: [resolvetosavelives/healthicons](https://github.com/resolvetosavelives/healthicons), latest release [v3.1.0](https://github.com/resolvetosavelives/healthicons/releases/tag/v3.1.0) (published 2026-10-31, commit 1f03f29). The [LICENSE at v3.1.0](https://github.com/resolvetosavelives/healthicons/blob/v3.1.0/LICENSE) says the project "is made of two parts with different licenses": the icons (the SVG and PNG files in `public/icons`) and the npm packages are "in the public domain under CC0 1.0 Universal", and the website code is MIT. The README says "You don’t need to give credit and you can edit the icons however you want", and the site's licence page source (`src/pages/licenses.tsx` at the tag) says the icons can be used "for free, with no credit needed". GitHub shows the repository licence as NOASSERTION only because the file holds two licences.

Count: 776 icons, each in `filled` and `outline` (776 SVGs each), plus 288 each in `filled-24px` and `outline-24px`: 2,128 SVG files in all (git trees API at v3.1.0).

Redistribution: allowed. Modification: allowed. Attribution: none required. Per-icon variation: none.

Trademarks: six icons in `symbols/` are third-party logos: `FHIR-logo`, `HL7v2-logo`, `dhis2-logo`, `excel-logo`, `openMRS-logo`, `simple-logo`. CC0 waives copyright only (CC0 section 4(a) says trademark rights are not waived). Leave these six out of the default pack.

Credit line for a deck (courtesy, not required): `Icons: Health Icons (https://healthicons.org), CC0 1.0 public domain.`

Conclusion: PACK, without the six logo icons.

## Reactome icon library

Sources: the [icon library page](https://reactome.org/icon-lib) ("Library - 2,571 unique icons"), the [Reactome License Agreement](https://reactome.org/license), and the repository [reactome/reactome_illustrations](https://github.com/reactome/reactome_illustrations) at commit [1515550](https://github.com/reactome/reactome_illustrations/tree/1515550198fb4001936dc3e69d50cb796d2af46b) (VERSION file: 99), whose `icons/` folder holds 2,571 SVGs and 2,571 XML metadata files (git trees API). The Content Service reports database release 98 and its search facet also counts 2,571 icons.

Licence: section 1a of the License Agreement, headed "Pathway Illustrations, Icon Library, Art, and Branding Materials", says: "This Reactome content is licensed under the Creative Commons Attribution 4.0 International License (CC BY 4.0). User may copy, modify, and distribute these materials, provided that appropriate credit is given, a link to the license is included, and any modifications made by User are clearly indicated." The icon library page adds that the CC BY 4.0 grant is "provided that the software and information is correctly attributed to CSHL, OICR and EBI."

Conflict to note: the `reactome_illustrations` repository's own LICENSE file is Apache-2.0. Section 1b of the License Agreement applies Apache 2.0 to software and section 1a names the Icon Library explicitly, so treat the icons as CC BY 4.0 (the stricter of the two, and both allow packing and modification). Section 5 lets Reactome change the agreement at any time, so re-check before each pack build.

Per-icon credits: each icon's XML metadata names a designer and a curator, for example `R-ICO-013993` (ACE2): designer Cristoffer Sevilla, curator Marc Gillespie. Across all 2,571 icons (Content Service search API, field `iconDesignerName`): Cristoffer Sevilla 2,538, Junaid Haque 21, Sam Norwitz 11, David Eccles 1. Reactome publishes no citation text for the icons (its "Cite Us!" panel showed an error today).

Redistribution: allowed. Modification: allowed, and must be indicated. Attribution: required, with link to the licence.

Credit line for a deck (one per icon, or grouped by designer): `<icon name> icon by <designer>, Reactome icon library (https://reactome.org/icon-lib), CSHL, OICR and EBI, licensed under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/); recoloured and converted to shapes.`

Conclusion: PACK, taking SVG and XML from the repository at a pinned commit (the "SVG" download link on the icon page, `/icon/icon-lib-svg.tgz`, returned 404 today).

## Bioicons

Source: [duerrsimon/bioicons](https://github.com/duerrsimon/bioicons), `main` at commit [30f1dd7](https://github.com/duerrsimon/bioicons/tree/30f1dd71314bf99d22668318769e5f91834660ee) (2026-11-18); the last tag, Nov2024, is two years old, so pin to the commit. The repository LICENSE (MIT, "Simon Duerr (nuxt js based webapp)") covers the website only. Icons live at `static/icons/<licence>/<category>/<author>/<name>.svg`, and each licence folder has its own LICENSE file, all read today at that commit: [cc-0](https://github.com/duerrsimon/bioicons/blob/30f1dd71314bf99d22668318769e5f91834660ee/static/icons/cc-0/LICENSE) (CC0 1.0 text), [cc-by-3.0](https://github.com/duerrsimon/bioicons/blob/30f1dd71314bf99d22668318769e5f91834660ee/static/icons/cc-by-3.0/LICENSE) (CC BY 3.0 legal code), [cc-by-4.0](https://github.com/duerrsimon/bioicons/blob/30f1dd71314bf99d22668318769e5f91834660ee/static/icons/cc-by-4.0/LICENSE), [cc-by-sa-3.0](https://github.com/duerrsimon/bioicons/blob/30f1dd71314bf99d22668318769e5f91834660ee/static/icons/cc-by-sa-3.0/LICENSE), [cc-by-sa-4.0](https://github.com/duerrsimon/bioicons/blob/30f1dd71314bf99d22668318769e5f91834660ee/static/icons/cc-by-sa-4.0/LICENSE), [mit](https://github.com/duerrsimon/bioicons/blob/30f1dd71314bf99d22668318769e5f91834660ee/static/icons/mit/LICENSE) and [bsd](https://github.com/duerrsimon/bioicons/blob/30f1dd71314bf99d22668318769e5f91834660ee/static/icons/bsd/LICENSE) (three-clause BSD). The MIT and BSD files say the copyright holder "is the foldername that contains the svg files", that is, the author folder. `static/icons/authors.json` maps author names to URLs, and `static/icons/icons.json` lists name, category, licence and author per icon (2,804 entries, 26 fewer than the tree, so build the index from the tree and use the JSON only for author URLs).

The README says: "Please always cite the individual icons and their respective license. Credit to the platform itself is appreciated but not necessary." and "Note that if the icon is licensed as CC BY you still need attribute and state the modifications made." Its example citation: "bilharzie-egg icon by Servier https://smart.servier.com/ is licensed under CC-BY 3.0 Unported https://creativecommons.org/licenses/by/3.0/".

Per-licence SVG counts (git trees API at 30f1dd7) and authors:

| Group | SVGs | Authors (icon count) | Pack? |
|---|---|---|---|
| cc-0 | 488 | 74 author folders, largest B--Gideon-Bergheim 73, OpenClipart 57, Simon_Dürr 49, Marcel_Tisch 46, David-Eccles--gringer- 32 | yes, no credit needed (courtesy credit kept) |
| cc-by-3.0 | 1,376 | Servier 1,374, ModifiedFrom_Servier 1, Д.Ильин 1 | yes, per-icon credit and "modified" note |
| cc-by-4.0 | 885 | 44 folders, largest DBCLS 634, Helicase_11 52, SwissBioPics 32, Andi-Wilson 24, Margot_Riggi 20 | yes, per-icon credit and "modified" note |
| mit | 39 | dbs-sticky 30, Kathryn_Kananen 7, OpenMM 1, Michael-Swift 1 | yes, with MIT notice naming the author |
| bsd | 3 | Facebook (PyTorch), Google (Tensorflow), Jupyter (Jupyter) | no: all three are product logos |
| cc-by-sa-4.0 | 35 | Stefano-Vianello 15, Helicase_11 8, Rahel-Khdhr 4, Walber 3, five others 1 each | no (see below) |
| cc-by-sa-3.0 | 4 | Guillaume_Paumier 3, Fdardel 1 | no (see below) |

What each group needs. CC0: nothing. CC BY 3.0 (section 4(b)): the author's name, the title, the licence URI, and for an adaptation a credit that identifies the use of the work in it (for example "recoloured from"). CC BY 4.0 (section 3(a)): creator, a copyright notice if supplied, a link to the licence, a link to the source, and an indication that the material was modified. MIT and BSD: the copyright notice (author folder) and the licence text travel with the pack. The 2,260 CC BY icons are the bulk of the set, so per-icon credit is the normal case, not the exception.

CC BY-SA, said plainly: a recoloured or reshaped BY-SA icon is an adaptation, and anyone who shares a deck containing it must license that adapted icon under the same BY-SA licence (or a compatible one), with credit, and may not add terms or technical locks that stop others reusing it. Whether the whole slide or deck then also counts as an adaptation that must be BY-SA is not settled by the licence text: it depends on how tightly the icon is combined with the rest, and a slide built around the icon may well be caught. A user who shares a confidential or all-rights-reserved deck could breach the licence without noticing. Recommendation: exclude all 39 BY-SA icons from the default pack; if offered at all, offer them in a separate opt-in pack that warns about share-alike at insert time.

Trademarks inside Bioicons: besides the three BSD logos, `cc-0` holds product logos for Python, Rust, Julia, Google Colab, Galaxy, PubChem and NCBI GEO, and `cc-by-4.0` holds five nf-core logos (author Phil-Ewels). The licence covers the drawing, not the mark. Exclude files whose name or author marks them as a logo from the default pack (the pack build should keep an explicit exclusion list, as a review of all 2,830 names was not done here).

Servier icons in Bioicons are labelled CC BY 3.0 (as Servier licensed them when Bioicons copied them); Servier now publishes under CC BY 4.0. A CC grant does not expire, so the Bioicons copies can be used under CC BY 3.0 as labelled; credit them as Bioicons' README example does.

Credit lines for a deck, one per icon used:

- CC BY 3.0: `<icon> icon by <author> (<author URL>), via Bioicons (https://bioicons.com), licensed under CC BY 3.0 Unported (https://creativecommons.org/licenses/by/3.0/); recoloured and converted to shapes.` For Servier: `<icon> icon by Servier (https://smart.servier.com/), via Bioicons, licensed under CC BY 3.0 Unported (https://creativecommons.org/licenses/by/3.0/); recoloured and converted to shapes.`
- CC BY 4.0: `<icon> icon by <author> (<author URL>), via Bioicons (https://bioicons.com), licensed under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/); recoloured and converted to shapes.`
- MIT: `<icon> icon by <author>, via Bioicons, MIT License.`
- CC0: `<icon> icon by <author>, via Bioicons, CC0 1.0.` (courtesy)

Conclusion: PACK for the cc-0, cc-by-3.0, cc-by-4.0 and mit groups, minus logos, with per-icon licence id, author, author URL and source path in the index; cc-by-sa-3.0, cc-by-sa-4.0 and bsd stay out of the default pack.

## NIH BioArt

Sources: [home page](https://bioart.niaid.nih.gov/) ("2,000+ science and medical art visuals"), [Terms & Conditions](https://bioart.niaid.nih.gov/terms), [FAQs](https://bioart.niaid.nih.gov/faqs), [About](https://bioart.niaid.nih.gov/about). The terms say the content is "free for any use" including commercial use, and "Please review the license associated with the specific entry for any attribution requirements." The FAQ says "If the entry is licensed as "Public Domain" citation is appreciated but not required" and, for licences that require attribution, such as CC BY, recommends the entry DOI and the BioArt citation style. Section 6 of the terms asks users "to respect the integrity and intended use of the illustrations" and to "maintain the quality and accuracy of the content". No clause on redistribution, bulk download, automated access or an API was found, and no API is documented.

Citation formats given in the terms: publication `<BioArt Collection Name>. (<submission date>). <Entry Title>. NIAID NIH BioArt Source. bioart.niaid.nih.gov/bioart/###`; on-image `Illustration from NIAID NIH BioArt Source (bioart.niaid.nih.gov/bioart/###)`. Two entries sampled today, [10](https://bioart.niaid.nih.gov/bioart/10) and [500](https://bioart.niaid.nih.gov/bioart/500), are "Public Domain", collection "NIAID Visual & Medical Arts", credit "Courtesy of NIAID". A third-party article (University of Wisconsin BCRF, 2024) says the site's licence filter includes CC-BY, CC-BY-SA, CC-BY-NC and Public Domain; that was not confirmed on the official site.

Conclusion: FETCH-ONLY. On the person's click, read the entry's licence field; insert only Public Domain, CC0, CC BY and (with a share-alike warning) CC BY-SA entries; refuse NC and ND entries and anything unrecognised; write the entry's own citation into the deck. Credit line: `<Collection>. (<submission date>). <Entry Title>. NIAID NIH BioArt Source. bioart.niaid.nih.gov/bioart/<id>. <licence>; recoloured and converted to shapes.` Fetching by script needs a stable endpoint, which was not found; check that before building the fetcher.

## Servier Medical Art

Sources: [home page](https://smart.servier.com/), [How to cite](https://smart.servier.com/how-to-cite-servier-medical-art/), [Terms of use](https://smart.servier.com/terms-of-use/). Today the site says only CC BY 4.0: "Every image is free to use under the Creative Commons Attribution 4.0 license (CC BY 4.0)". The terms (section 3, "Medical Images – Servier Medical Art") allow sharing and adapting "for any purpose, including commercial use" and require: "You must give appropriate credit to Servier Medical Art, provide a link to the license, and indicate if changes were made." No date for the change from CC BY 3.0 is given anywhere read today.

Recommended credit (How to cite, section 2): `Image(s) provided by Servier Medical Art (https://smart.servier.com), licensed under CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/).` Slide example (section 3): `Illustrations from Servier Medical Art (https://smart.servier.com), used under CC BY 4.0 license (https://creativecommons.org/licenses/by/4.0/).` For a modified image the academic example uses "Adapted from Servier Medical Art".

Why left out as a direct source: there is no repository, archive or API; getting the set means scraping the site, and the terms say users must "Not use automated methods (bots, scrapers, etc.) to access or download Site Content", where "Site Content" includes "databases, and site structure". Whether the images themselves fall under that clause is unclear (the definition does not list images and says Site Content is not CC BY). Section 6 adds that the Site's "services and content ... cannot be used for the benefit of a company or any other organisation, or for professional, promotional, marketing or commercial purposes unless stated otherwise in the Creative Commons licence", which reads as deferring to CC BY but is ambiguous. Servier's trademarks and logos may not be reproduced.

Conclusion: LEFT OUT as a direct source. Servier drawings remain available through Bioicons' CC BY 3.0 group (1,375 icons), credited to Servier as above. If a direct fetch is wanted later, ask Servier in writing whether per-image download by a plugin on a user's click is acceptable.

## What a pack must carry

Each pack zip carries:

1. `LICENSES/` with the full text of every licence any icon in the pack uses, as fetched from the pinned upstream commit or tag: Lucide's LICENSE (ISC plus the Feather MIT block), Tabler's and Phosphor's MIT files, the Apache-2.0 text for Material Symbols, the CC0 1.0 text, the CC BY 3.0 and CC BY 4.0 legal code (Bioicons, Reactome), and the Bioicons MIT file. Never a summary in place of the text.
2. A per-icon record in the search index: icon id, set, upstream path, licence SPDX id (`ISC`, `MIT`, `Apache-2.0`, `CC0-1.0`, `CC-BY-3.0`, `CC-BY-4.0`), author or designer, author URL, source URL pinned to the upstream commit or tag, and the ready-made credit line from the sections above.
3. A `SOURCE` or manifest entry per set: upstream repository, commit or tag, date fetched, and sha256 of what was packed.
4. A "modified" note wherever the licence asks for one: every CC BY icon (3.0 and 4.0) and every Apache-2.0 file the build changes. The plugin's credit line says "recoloured and converted to shapes", and any SVG the build optimises carries a comment saying it was modified from the upstream file.
5. An exclusion list applied at build time: Tabler `brand-*`, Phosphor `*-logo`, the six Health Icons logos, Bioicons logo files and the whole Bioicons cc-by-sa-3.0, cc-by-sa-4.0 and bsd groups.

When the plugin inserts an icon it writes the icon's credit line into the slide's speaker notes or a credits slide, once per icon for CC BY and MIT sources and once per set for the rest.

## Not verified

- Lucide's licence was not re-read in the pass that read the other eight (it was read at the tag the same day, see its section). Its 2,140 file names were checked for brand logos: the company logos Lucide once had (github, twitter, facebook, chrome, figma, slack and the like) are gone in 1.83.0, but it still draws technology marks (`bluetooth*`, `usb`, `nfc`, `bitcoin`). The proof pack keeps them; whether a shipped pack should is for the maintainer to decide. The icons were not looked at one by one.
- NIH BioArt: the full set of per-entry licences, whether any entries are NC, ND or SA (only two entries were read, both Public Domain; the filter list comes from a third-party article), the exact item count, and whether a stable API or download endpoint exists.
- Servier: when the change from CC BY 3.0 to CC BY 4.0 happened, and whether the "automated methods" clause covers the images.
- Reactome: why the illustrations repository says Apache-2.0 while the License Agreement says CC BY 4.0; this document follows the License Agreement. The SVG archive link on the icon page returned 404 today.
- Bioicons: the logo exclusion list was built from file and author names, not a review of every icon; `icons.json` lists 2,804 icons against 2,830 in the tree. Whether each third-party contributor had the right to licence what they submitted was not checked.
- Material Symbols: Google Fonts API terms were not read, because the plan is to use the repository.
- Whether a slide that contains a recoloured CC BY-SA icon is itself an adaptation is a legal question this document does not settle; that is why BY-SA icons stay out.
