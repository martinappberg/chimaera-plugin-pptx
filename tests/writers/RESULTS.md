# Several writers on one deck: what the test found, 2026-11-29

What this establishes: 2, 6 and 12 agent sessions can change one deck at the same moment through the plugin, each on its own slides, and no change is lost, doubled or misplaced; the package stays whole and PowerPoint opens every deck with no prompt. It also found four things the plugin did wrong with several writers, all fixed in the same pull request, and three limits of the host that remain. What it does not establish: anything about agents that change the SAME slide, a deck larger than a few hundred kilobytes, or more than one workspace.

Run with `tests/evals/run.mjs --writers tests/writers/rounds.mjs --n 2,6,12` on a debug Chimaera daemon built from chimaera `a8ac6063`, no agent and nothing billed. "Before" is the plugin at `main` (`a22ef67`): all ten rounds once (`runs/writers`), and rounds r3, r7 and r9 once more (`runs/writers-rerun`). "After" is this pull request's final build: all ten rounds once, with PowerPoint (`runs/writers-final2`). Between the two, parts of the test ran on builds that were still changing (`runs/writers-after`, `-after-ppt`, `-after-r9`, `-final`); they are how the last faults were found and are not counted here.

## In numbers

| | 2 writers | 6 writers | 12 writers |
|---|---|---|---|
| `deck_edit` calls, before / after | 84 / 86 | 218 / 226 | 423 / 454 |
| refused with "the file keeps changing", before and after | 0 | 0 | 0 |
| refused by the host's write limit (30 a minute), before and after | 0 | 0 | 7 of 56 unpaced calls, each landed on its second try |
| refused because the host's job queue was full (SVG pictures), before / after | 0 / 0 | 0 / 0 | 6 / 11 of 24 writes, each landed by its third try |
| integrity of the file after every round, before and after | pass | pass | pass |
| answers of landed writes that carried the "Changed since your last look" block, before / after | 41 of 75 / 48 of 78 | 165 of 200 / 170 of 210 | 338 of 376 / 351 of 396 |
| lines of that block, median and longest, before | 5, 12 | 11, 38 | 20, 43 (cut at its 40 lines in 25 answers) |
| lines of that block, median and longest, after | 1, 1 | 1, 1 | 1, 1 |
| longest answer of a landed write (characters), before / after | 1,508 / 1,288 | 2,627 / 1,671 | 3,416 / 3,041 |
| one writer's undo took back another writer's edit, before | yes | yes | yes |
| the same, after | refused | refused | refused |
| edits sent while PowerPoint had the deck open, before: queued, refused for good | 2, 4 | 6, 12 | 8, 28 (16 for an append after the writer's own queued one, 12 because 8 were waiting) |
| the same, after: queued, refused for good | 6, 0 | 18, 0 | 24, 12 (24 were waiting) |
| slowest `deck_edit`, median `deck_edit` (ms), before | 2,699, 50 | 4,121, 171 | 11,591, 435 |
| the same, after | 1,625, 35 | 6,073, 153 | 16,502, 328 |

- **No writer was ever refused because another was writing.** The daemon runs one plugin's calls one after another for a workspace, whatever the session: the calls' times add up to a burst's wall time (6.8 times the wall time for 12 writers before and 6.6 after, where 6.5 means one after another and 12 means all at once). So the retry `deck_edit` has for a file that changed under it was never needed between agents; it is for PowerPoint and scripts.
- **Every change answered as written is in the file exactly once, none answered as refused is in it**, in every round at every N, before and after. Slide ids and relationship ids are unique, every relationship's target exists, no part is left over, shape ids are unique per slide, and each new slide stands right after the anchor its writer named.
- **PowerPoint for Mac opened, saved and closed every final deck with no prompt**: 36 before, 30 after. For the 30 after, the plugin's reading before and after PowerPoint's save was compared too: the same.

## What the plugin did wrong, and does no longer

1. **An undo took back another writer's edit.** `undo` meant "the deck's last `deck_edit`", for any session that had read the deck since. Writer 0, told "not one you have seen the result of: read the deck first, then undo", read and undid writer 1's edit. Now each answer's Undo line names its edit (`"edit": "0fae5302"`, the end of the sha256 it produced), an undo must name its edit, and it is refused once another edit followed or when another session made the last one. The name is what protects subagents of ONE session, which the plugin cannot tell apart.
2. **The change block filled with the other writers' changes.** With 12 writers a write's answer began with up to 43 lines about slides the writer had not touched, and the line that mattered (a refusal by the host's write limit) stood under them. The plugin now journals its own writes per deck: which session took the file from which sha256 to which, and which slides it changed. When those writes alone lead from a session's last look to the file as it is, a change on a slide another session wrote is told in one line. When they do not (the person saved from PowerPoint, a script wrote), everything is told in full as before, with the sentence about telling the person.
3. **The render line named slides by position.** A position is stale as soon as another writer adds a slide before it. `render_slides` now takes ids in `slides`, the line gives them, and a render asked by id says so when the deck changed while it was being drawn.
4. **While PowerPoint held the deck, 8 edits could queue.** Three writers fill that with three calls each. The queue now holds 24. And an append sent while the writer's own earlier append was still queued was refused for a paragraph that "does not exist", then, sent at the number the refusal named, landed before the earlier one. `set_text` now takes `"para": "end"` with `insert`, which appends whatever the number of paragraphs is when the edit is applied; the refusal names it, and says that queued edits are not in the file yet.

## What remains, outside the plugin

- **30 package writes a minute for a workspace**, counted per attempt: 12 writers with no pause were refused 7 times in 56 calls ("too many package writes … try again shortly"); each landed on its second try. The guide tells agents to put many operations in one call.
- **1 GiB of package bytes per 10 minutes for a workspace, each write counted as the whole file.** Not reached here (the test decks are small); a 50 MB deck allows about 20 writes in 10 minutes, with one agent or twelve.
- **The host's job queue**: one job runs per plugin and 8 wait. Twelve writers adding an SVG picture at the same moment: 6 of the 24 writes before and 11 after were refused at first ("already has 8 jobs waiting; try again when one has run") and landed by the third try.
- **A call waits for every call before it, with no limit.** The slowest `deck_edit` with 12 writers took 11.6 s before and 16.5 s after (the SVG round, where calls wait for picture jobs); the median was under half a second.

## Still not safe in parallel (the guide says so)

- A script that saves the deck (python-pptx, a build script) while others write: it reads the file, works, and writes the whole file back, over what was written meanwhile. The host's check does not cover it.
- Two agents on the same slide: the second is told, an operation whose target the first changed is left out and says so, but that is a stop, not a merge.
- `move_slide`, `delete_slide` and shared slides while others write: nothing breaks in the file (round r6), but the others' picture of the deck's order is stale; they belong to one agent, at the end.
- Subagents of one session are one caller to the plugin: they share one "last look", so the plugin cannot warn one of them that another changed its slide. Keeping to their own slides is all that protects them.
