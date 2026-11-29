# PowerPoint acceptance for decks `deck_edit` wrote

A deck the plugin wrote is **accepted** when real PowerPoint for Mac opens it with no prompt of any kind (no repair, no permission), saves it, and the plugin's own reader, reading PowerPoint's saved file again, finds the same deck: the same slide ids in the same order, the same shape ids and names (and creation ids where both files have one), the same text, boxes, transitions and animation timelines. Anything PowerPoint changes on every save is listed in `normalizations.md` and reported, not failed.

The loop is three parts: `powerpoint_accept.py` (opens, saves and closes the decks in PowerPoint), `accept_report` and `accept_compare` (ignored tests in `src/edit/accept.rs`, the reader's view and the comparison).

## Accept a folder of written decks

Name every deck `a3-<something>.pptx` and put them in one folder, `DIR`. From the plugin worktree (`SP` is the scratch root):

```sh
DIR=/absolute/path/to/decks
python3 tests/acceptance/powerpoint_accept.py prepare "$DIR"     # copy a3-*.pptx into the work folder
python3 tests/acceptance/powerpoint_accept.py run "$DIR"         # open, save, close each; writes DIR/acceptance.json
python3 tests/acceptance/powerpoint_accept.py parts "$DIR"       # optional: which zip parts PowerPoint rewrote, DIR/<name>.parts.json
A3_REPORT="$DIR" $SP/bin/cargo1 test accept_report -- --ignored --nocapture    # DIR/<name>.report.json for every deck
A3_COMPARE="$DIR" $SP/bin/cargo1 test accept_compare -- --ignored --nocapture  # DIR/<name>.compare.json; red unless every pair is the same
```

`run` takes `--only 'a3-slides-*'` (a glob on file names) and `--limit N` to run a few. It appends to `acceptance.json`, one record per deck: `{"deck", "opened", "seconds_to_open", "saved", "closed", "problem"}`. After each deck, PowerPoint's saved file is `DIR/<name>-saved.pptx` beside the written `DIR/<name>.pptx`. The run stops at the first problem.

A deck is accepted when its `acceptance.json` record has `opened`, `saved` and `closed` true and `problem` null, and its `compare.json` says `"same": true`. `compare.json` holds `differences` (the words `snapshot::changes` gives, as `deck_read` would report them), `strict` (exact checks the words don't cover: a box moved by under 0.05 in, creation ids, layouts, timeline lines, shape order), `normalized` (lines a known normalization explains), `ids_same` and `timelines_same`.

## How it treats PowerPoint (several sessions script the same one)

- Before every scripted step it lists the open presentations. While any name is not `a3-*` it waits (every 20 s, at most 10 minutes), then stops; a listing that fails counts as not safe.
- It opens with `open -g -a "Microsoft PowerPoint" <file>`, one deck at a time: LaunchServices hands PowerPoint access to the file itself, where a path sent by AppleScript (`open POSIX file`) made PowerPoint ask "Grant File Access" on the second deck of run 1 and block. That command has been seen to do nothing, so a deck counts as open only when PowerPoint lists its name and its `~$` owner file is beside it; it is opened once more if not listed after half the 45 s wait.
- PowerPoint writes only a presentation it counts as changed, so it sets the first shape's name on the first slide with shapes to itself, then `save`s in place, checks the file's bytes changed, and closes by name `saving no`. It never quits PowerPoint, never starts a slide show, never exports.
- Any window that is not an open presentation (a repair prompt, "Grant File Access", an untitled window), an open that isn't listed in 45 s, or an AppleScript call over its 60 s limit (75 s wall clock): recorded, left exactly as it is, and the run stops. It never clicks, dismisses or answers anything. That deck failed acceptance and a person must look; tell the person before running again.
- It never writes a deck; still, never feed it a deck with a negative line spacing (`<a:spcPct val="-…">`): that stops PowerPoint from opening anything at all.

Work folder: `~/dev/chimaera-pptx-harness/powerpoint-film/ppt/` (override with `A3_WORK`), a folder PowerPoint has saved decks in place in before. Only `a3-*` files there are this harness's; each is removed once copied back out. PowerPoint's own container (`~/Library/Group Containers/UBF8T346G9.Office/`) would need no folder permission at all, but this Mac refuses a terminal process there ("Operation not permitted", with or without Claude's sandbox), so the harness cannot copy decks in or out of it.

## What run 1 found (2026-11-28, PowerPoint for Mac 16.115.2)

Three corpus decks, copied as `a3-corpus-morph.pptx`, `a3-corpus-objects.pptx`, `a3-corpus-paragraphs.pptx`. Results in `results/run1/`.

- `a3-corpus-morph.pptx`: opened in 9.6 s with no prompt, saved, closed. `accept_compare`: same (no difference, nothing normalized); its two report files are byte-identical.
- `a3-corpus-objects.pptx`: the open did not answer in 60 s; PowerPoint showed **"Grant File Access"** ("Microsoft PowerPoint needs access to the file named "a3-corpus-objects.pptx". Select the item to grant access.", buttons Select… and Cancel), with no presentation open. The harness stopped and answered nothing. The deck is a corpus deck PowerPoint itself saved, in the same folder the Morph copy had just opened and saved from, so this is PowerPoint's file access, not the deck's content: an AppleScript `open` evidently does not always hand PowerPoint access to the file. A person has to answer the prompt (Cancel) before PowerPoint opens anything for anyone.
- `a3-corpus-paragraphs.pptx`: not run (the run stops at the first problem).

### Facts for the other lanes: a plain save, part by part

From the Morph deck (details and evidence in `normalizations.md`):

- Never changed by a plain save: `[Content_Types].xml`, `_rels/.rels`, every `.rels` part, `ppt/presentation.xml`, `docProps/app.xml`, `presProps.xml`, `viewProps.xml`, `tableStyles.xml`, the theme, and a slide with no date field and no `mc:AlternateContent`. The zip's part order is kept.
- Always rewritten: `docProps/core.xml` (revision + 1, modified time), `docProps/thumbnail.jpeg`.
- Rewritten when they hold a date field: layouts and masters (the field's cached text becomes today's date).
- Rewritten when it holds `mc:AlternateContent` (a Morph or other new transition): the slide, with the `mc:Choice` namespace declaration moved up to `mc:AlternateContent` and `xmlns=""` on `mc:Fallback`.
- So: compare decks with `accept_compare`, never by part bytes; a byte difference in those parts after PowerPoint's save is PowerPoint's.

## The rich fixture

`make_rich_fixture.py` builds `a3-fixture-rich.pptx` (six Academic-theme slides: notes on two, a PNG picture, a table, a native chart, a click that jumps to another slide, and two sections hand-written into `ppt/presentation.xml` as `p14:sectionLst`):

```sh
~/dev/chimaera-plugin-pptx/.venv/bin/python tests/acceptance/make_rich_fixture.py "$SP/lanes/fixtures"
python3 tests/acceptance/powerpoint_accept.py prepare "$SP/lanes/fixtures"
python3 tests/acceptance/powerpoint_accept.py run "$SP/lanes/fixtures"
cp "$SP/lanes/fixtures/a3-fixture-rich-saved.pptx" "$SP/lanes/fixtures/rich.pptx"
```

PowerPoint's saved version, `rich.pptx`, is the one other lanes' tests use. As of run 1 it has not been through PowerPoint yet (blocked by the prompt above).

## The final run (2026-11-28, PowerPoint for Mac 16.115.2)

`results/final.json` holds one record per deck: 58 decks, every one opened with no prompt, was saved by PowerPoint, closed, and read back the same in slide ids and order, shape ids, names, text, boxes, transitions and timelines.

| Set | Decks | What they cover |
|---|---|---|
| corpus | 3 | Copies of corpus decks PowerPoint saved before (Morph, objects, paragraphs): the harness's own control |
| fixture | 1 | Notes, a picture, a table, a native chart, a slide link and two hand-written sections |
| shapes | 17 | `set_text` (title, more and fewer paragraphs under animation, one paragraph, a table cell, line breaks), `set_box`, `rename`, `delete_shape` (plain, placeholder, animated, a group), `z_order`, `add_text`, `add_table` |
| slides | 11 | `add_slide` (corpus layouts and a curated theme), `duplicate_slide` (plain, a picture, two charts), `delete_slide`, `move_slide`, `hide_slide`, `set_notes` on a deck with no notes master, `morph_from`, a combination |
| timing | 9 | Every written entrance, exit, emphasis and path, paragraph builds, triggers and delays, every written transition, a Morph pair, edits around keep lines |
| picture | 14 | PNG, JPEG and SVG in a box (contain, cover) and in a placeholder, and each `replace_picture` route |
| live | 3 | Decks written through a real daemon's `package-write` (many edits each, a person's saves from PowerPoint in between, a deck made with `create`) |

What the runs found, and what changed because of it:

- **A duplicated chart slide raised PowerPoint's repair prompt** ("PowerPoint found a problem with content") while the copied charts pointed at the original's embedded workbooks. `duplicate_slide` now gives every copied chart its own copy of the workbook, and the same deck opens cleanly (`a3-slides-duplicate-charts.pptx`).
- **An effect left pointing at a paragraph that is gone** (`a3-shapes-text-fewer.pptx`) raised no prompt; `set_text` says so in a note.
- **A slide-number field's cached text** is filled in by PowerPoint on the first save of a deck python-pptx wrote: `normalizations.md`.
- **A path sent by AppleScript (`open POSIX file`) made PowerPoint ask "Grant File Access"** on the second deck and block every session; the harness opens through LaunchServices instead.
- **The repair prompt's window has a blank name**, and the first harness took it for no window: any dialog is a stop now.
- **A save can outlast 60 s** when the Mac is loaded (load 60): the limits are 180 s.
