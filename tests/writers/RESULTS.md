# Several writers on one deck: what the test found, 2026-11-29

What this establishes: 2, 6 and 12 agent sessions can change one deck at the same moment through the plugin, each on its own slides, and no change is lost, doubled or misplaced; the package stays whole and PowerPoint opens every deck with no prompt. It also found four things the plugin did wrong with several writers, all fixed in the same pull request, and three limits of the host that remain. What it does not establish: anything about agents that change the SAME slide, a deck larger than a few hundred kilobytes, or more than one workspace.

Run with `tests/evals/run.mjs --writers tests/writers/rounds.mjs --n 2,6,12` on a debug Chimaera daemon built from chimaera `a8ac6063`, no agent and nothing billed. "Before" is the plugin at `main` (`a22ef67`): all ten rounds once (`runs/writers`), and rounds r3, r7 and r9 once more (`runs/writers-rerun`). "After" is this pull request's final build: all ten rounds once, with PowerPoint (`runs/writers-final2`). Between the two, parts of the test ran on builds that were still changing (`runs/writers-after`, `-after-ppt`, `-after-r9`, `-final`); they are how the last faults were found and are not counted here.

**Run once more on the build as it is merged** (on `main` with #24: the waiting-calls fix and the large-deck memory change under it), all thirteen rounds with PowerPoint (`runs/writers-main`): every file check and every plugin check passes at 2, 6 and 12 writers (1,188 calls, 791 of them `deck_edit`), no write was refused with "the file keeps changing", the change block is one line in every answer that has one, and PowerPoint opened, saved and closed all 39 final decks with no prompt, the plugin's reading the same before and after its save. The numbers in the first table below are from `runs/writers-final2`; the full run changes none of its statements except the held-deck row, which is better (see 4). After #25 was merged too (the look's bound on every snapshot a call takes, which changes the edit path and the queue's replay), the rounds it touches ran once more on the tree as merged (`runs/writers-main25`: r1, r3, r7 and r9 at 2, 6 and 12 writers, 312 writes): every check passes, an undo of another writer's edit is refused, with the deck held at 12 writers 24 edits queued and 12 were refused, all 12 writers were told what was applied, and PowerPoint accepted the 12 decks.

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

## What agents believed, and what is true

A run of five agents on one deck made the agents build a lock of their own and take strict turns, on two beliefs: that a write may be lost when two agents write at once, and that only one `render_slides` may run at a time. Three rounds answer them (`runs/writers-turns`, once at each N on a quiet machine, on the build with the waiting-calls fix of #24 in it; the full run `runs/writers-main` repeated them with the same counts: no render failed, no turn was refused, every end check as planned. Its times at 12 writers are slower, median 4.0 s and slowest 5.2 s for a render during writes, because the machine was building at the time; one render asked alone right after a write answered "call again" once there, for a render of the older file still under way).

| | 2 writers | 6 writers | 12 writers |
|---|---|---|---|
| **Renders at once, during writes (ra)**: `render_slides` calls for a writer's own slides, 4, 8 and all at once, each right after a write | 6 | 16 | 24 |
| of those: failed, answered "call again", showed another writer's slides | 0, 0, 0 | 0, 0, 0 | 0, 0, 0 |
| median and slowest (ms) | 2,713, 2,810 | 1,844, 2,184 | 2,588, 2,906 |
| a render asked right after a write, a render of the older file under way: "call again" answers, time until the pictures (ms), of the file with the write | 1, 4,375, yes | 1, 3,918, yes | 1, 4,580, yes |
| all writers ask for the whole deck at once, nobody writing: median (ms) | 23 | 32 | 79 |
| **Strict turns (rt)**: turns (read its slides, write, render one), refused or told to call again | 4, 0 | 12, 0 | 24, 0 |
| answer length in characters, median: `deck_read` of its two slides, `deck_edit`, `render_slides` | 1,330, 598, 846 | 1,373, 598, 847 | 1,395, 598, 851 |
| lines about the others' work in those answers, most | 1, 0, 0 | 1, 0, 0 | 1, 0, 0 |
| **Fan-out by slide ids (rf)**: writes by the filling sessions, refused | 2, 0 | 10, 0 | 22, 0 |
| end check by the leading session: slides in the overview, in the planned order, titles as reported, `check_deck` | 6, yes, yes, nothing to fix | 18, yes, yes, nothing to fix | 36, yes, yes, nothing to fix |
| end check: characters of the overview, time of all three calls (ms) | 885, 1,346 | 1,821, 1,643 | 3,108, 2,915 |

- **No change is lost and no lock is needed.** The numbers above the line say it for writes at the same moment; the turns round says that taking turns costs nothing extra in the answers either: with 12 sessions in turn an edit's answer is 598 characters and names nobody else's work, and the read before it carries one line about the others.
- **Several `render_slides` may run at once.** One LibreOffice run draws the deck for every call that waits for it, and each is answered with its own slides: 46 renders by up to 12 sessions at once, each right after that session's own write, none failed, none was told to call again, the slowest took 2.9 s. The one case that answers "call again" is a render already under way for the file BEFORE the caller's change: once, and the pictures then are of the file with the change in it.
- **The end check an orchestrator can ask for exists**: `deck_read {path}` lists every slide's id, place, title and layout (3,108 characters for 36 slides), which is what a plan is compared with; `check_deck` and the contact sheet complete it in under 3 s. What is not in one answer: a count of shapes per slide (each filler's own `deck_edit` answers and `deck_read` of its slides say what it made).

## Two more scenarios (`renders-at-once.mjs`, `large-deck.mjs`)

Run the same way (`--writers tests/writers/renders-at-once.mjs --n 2,5 --no-powerpoint`; `LARGE_DECK=deck.pptx WRITERS_CHECK=tests/writers/check.py … --writers tests/writers/large-deck.mjs --n 2,6,12`). They found and then confirmed the fixes of #24.

| Sessions rendering at once, each a slide of its own | 0.3.0 | `main` with #24 |
|---|---|---|
| answers that showed another session's slide, 2 sessions / 5 sessions | 3 of 6 / 12 of 15 | 0 of 6 / 0 of 15 |
| one click of a session's own slide (`builds`, `clicks`), 2 / 5 sessions, twice | 4 of 4 / 10 of 10 right | 4 of 4 / 10 of 10 right |
| a render asked right after a write, a render of the older file under way | the slide BEFORE the write, nothing said | "call again" once, then the slide with the write (2.9 s) |
| two calls of ONE session at once, for slides 2 and 3 | both shown slide 3 | both shown 2 and 3, with a line saying so |
| three renders while 4 other sessions write 20 times in 3 s | not run | none told to call again; 1.2 s, 1.4 s, 0.05 s |

On a synthetic deck with a long talk's size profile (12 MB, 62 slides of 8.4 MiB of XML, one slide of 1 MiB; `tests/make_large_deck.py --shape-kib 40`), 2, 6 and 12 sessions each wrote their own slide three times at the same moment, one of them also the 1 MiB slide, with reads and renders in between: 69 edits sent, 60 written, 9 refused by the host's limit of 30 writes a minute (12 sessions, unpaced, also on their retries), none lost or doubled, the file whole each time. An edit took 1.1 / 2.2 / 2.2 s at the median and 6.7 s at most, because calls run one after another; a read of one slide 0.9 / 2.3 / 4.2 s; `check_deck` 0.16 s. On 0.3.0 the same deck faults the plugin.

## What the plugin did wrong, and does no longer

1. **An undo took back another writer's edit.** `undo` meant "the deck's last `deck_edit`", for any session that had read the deck since. Writer 0, told "not one you have seen the result of: read the deck first, then undo", read and undid writer 1's edit. Now each answer's Undo line names its edit (`"edit": "0fae5302"`, the end of the sha256 it produced), an undo must name its edit, and it is refused once another edit followed or when another session made the last one. The name is what protects subagents of ONE session, which the plugin cannot tell apart.
2. **The change block filled with the other writers' changes.** With 12 writers a write's answer began with up to 43 lines about slides the writer had not touched, and the line that mattered (a refusal by the host's write limit) stood under them. The plugin now journals its own writes per deck: which session took the file from which sha256 to which, and which slides it changed. When those writes alone lead from a session's last look to the file as it is, a change on a slide another session wrote is told in one line. When they do not (the person saved from PowerPoint, a script wrote), everything is told in full as before, with the sentence about telling the person.
3. **The render line named slides by position.** A position is stale as soon as another writer adds a slide before it. `render_slides` now takes ids in `slides`, the line gives them, and a render asked by id says so when the deck changed while it was being drawn.
4. **While PowerPoint held the deck, 8 edits could queue, and 8 sessions were told what became of theirs.** Three writers fill that with three calls each. The queue now holds 24, every session with an edit in it is told on its next call which of its changes were applied (12 of 12 writers in `runs/writers-main`; it was 8 of 12), and a full queue's refusal says whose edits wait and that this one does not: "24 edits are already waiting for it to close (2 of them yours, the rest other agents'): nothing was written, and this edit does not wait. Stop sending edits for this deck, tell the person it is open in PowerPoint, and send this one again when it is closed". And an append sent while the writer's own earlier append was still queued was refused for a paragraph that "does not exist", then, sent at the number the refusal named, landed before the earlier one. `set_text` now takes `"para": "end"` with `insert`, which appends whatever the number of paragraphs is when the edit is applied; the refusal names it, and says that queued edits are not in the file yet.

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
