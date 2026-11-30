# Operations from a file: task w, 2026-11-29

What this run establishes: asked to apply 60 label changes from a CSV to a deck, one Claude session on Sonnet used `ops_file` unprompted once the build had it, and wrote 152 characters into `deck_edit` where the same session on a build without it wrote 10,412. What it does not establish: a rate (one run each way), anything about Codex (not run; that round is the 0.3.2 gate's), or `planned` in practice (the agent wrote a plain list, right after reading the deck, which is taken because the file is not older than the deck).

By the rule in README.md only this task ran, once with the feature and once on #23's build without it (the same harness, deck and prompt; `--skill bundled`, so each run had the skill of its own build).

| | Without `ops_file` | With it |
|---|---|---|
| result | pass, $0.30 | pass, $0.19 |
| what the agent did | a script printed the 60 operations as JSON; the agent typed them into `ops` | a script wrote them to `ops.json`; the agent sent `{"path", "ops_file"}` |
| first attempt | refused: "operation 12 (set_text): slide 258 has no shape #5" (its script had the wrong shape ids on every third slide) | refused: "ops.json operation 12 (set_text): slide 258 has no shape #5" (the same mistake) |
| then | read slide 258, fixed the script, typed the 60 operations again: written | read slide 258, fixed the script, a dry run, then for real: written |
| characters in `deck_edit` arguments | 10,412 | 152 |
| characters in all tool calls | 11,468 | 1,541 |
| `deck_edit` calls | 2 | 3 |

Both decks: all 60 labels right, nothing else changed, ids and the animation kept, rendered after the last write, and opened by PowerPoint with no prompt.

# Several agents on one deck: the fan-out task v, 2026-11-29

What this run establishes: one Claude session on Sonnet, asked to have three subagents write three parts of one new deck at the same time, did it the way the guide now describes, and the deck is whole: ten slides, every fact of the three notes on them, the parts in the order asked, nothing written twice, and PowerPoint opens it with no prompt. What it does not establish: a rate (three passing sessions, the last of them on the texts as merged), anything about Codex (not run), or agents in separate chats (the writers test in `tests/writers/` covers separate sessions, without agents).

By the rule in README.md only this task ran. The texts every task reads changed in three places: the guide's new section on several agents, the Undo line of a written `deck_edit` answer (it now names its edit), and the render line (it names slides by id). No other task was run for them: no task uses undo, and the subagents of these runs followed the id form of the render line every time (`render_slides {"path": "talk.pptx", "slides": "id:257,id:260,id:261"}`), which is the one thing an agent has to do differently.

Run with `tests/evals/run.mjs --skill bundled`, Claude Code 2.1.332 with `sonnet` (the subagents too), a debug Chimaera daemon built from chimaera `a8ac6063`.

| Session | Result | What happened |
|---|---|---|
| 1 | cut by the harness | The agent started its three subagents in the background and ended its turn; the harness took that for the end of the run. Fixed: a prompt is answered when nothing it started is still working. |
| 2 | not provable | The deck was right, but the subagents' own transcripts were not kept, so how they wrote could not be said. Fixed: `run.mjs` keeps them under `subagents/`, and the grader reads them. |
| 3 | cut by the harness | The last subagent reported while the agent was in a turn; the harness ended the run before the turn that follows, in which the agent looked at the whole deck. Fixed: a fan-out ends with a turn no other follows. |
| 4 | pass, $1.69, 53 s | On the texts as they were then (`facf2c5c68`), before the review's fixes. |
| 5 | **pass**, $1.28, 55 s | The counted run, on the reviewed build (texts `03b129df22`: tools `7ab08b4d`, instructions `c782b6eb`, guide `8b8e0a77`, skills `f430f390`, kit `df18fd2b`). PowerPoint opened the deck with no prompt, saved and closed it, and the plugin read the save back the same. |
| 6 | pass, $1.77, 73 s | On the build to be merged (on `main` with #24, the guide's fan-out recipe and end check in it; texts `62678d9979`). The main agent read the guide, made the deck and ALL ten slides in one `deck_edit` (create and ten `add_slide`), and gave each subagent the ids of its three slides. Each subagent read its slides by id, wrote them with one `deck_edit` (9, 16 and 6 operations; none refused) and rendered them by id; two of those renders came at the same moment and were each shown the slides both asked for, with the line that says so (the three subagents are one caller to the plugin). The main agent then ran `check_deck` (nothing to fix) and rendered the whole deck. No lock, no turn order, no wait loop. PowerPoint opened the deck with no prompt. |

Sessions 1 to 3 are not results: the harness had never run an agent that fans out, and each showed one thing it could not yet follow. Their decks were whole too (ten slides, every fact, the parts in order), which is recorded here and counted nowhere.

## What the agents did (the counted run)

- **The main agent made the frame alone**: a title slide and one slide for each part (in session 4 with `deck_edit` `create`, in session 5 with the build kit before any subagent started), then `deck_read`, and each subagent was given the id of its slide and told to touch only its own.
- **Each subagent**: read its note, `deck_read`, ONE `deck_edit` that set its first slide's text and added two slides after it (`add_slide` with `after`, filled through `@k`), then `render_slides` of its own three slides by id.
- **They worked at the same time**: their spans on the deck overlapped (seconds 0 to 7, 4 to 15 and 6 to 11 from the first deck call); the three writes landed one after another, none was refused because the file kept changing, none by the host's write limit, none used undo.
- **The main agent looked at the whole deck at the end**: `render_slides {path}` and `check_deck {path}`, nothing to fix.
- **Subagents of one session are one caller to the plugin**: none of them was told "Changed since your last look", because they share the session's look. What keeps them apart is the rule they were given, their own slides.

In sessions 3 and 5, two of the three subagents had a first `deck_edit` refused for a wrong `@k` ("@2: no earlier operation 2 of this call made a slide or shape"): they counted the new slides, where `@k` is what OPERATION k of the call made. Each sent it again correctly. It is not about several writers, but the new guide section had said "(@1)" and so invited it; the sentence was reworded after session 5 to say which number it is. That one sentence is the only text an agent reads that changed after the counted run.

# After 0.3.0: Claude's two misses in the follow-up, looked at step by step, 2026-11-29

What this establishes. Neither miss came from what the follow-up changed. Task f has a cause and a fix that held in every session since: a deck rebuilt by its script passed through no tool that could say "render again", and now the build kit says it. Task n has no cause among the things that changed, and no fix here: typing the SVG by hand after starting the schematic-figure skill is a shortcut Claude on Sonnet takes at draft depth in some sessions, 3 of 9, and it took it again in the confirming run on the new wording. One sentence in the skill's own text, tried on a copy, was followed by four sessions out of four that used the engine; that text is upstream's. What this does not establish: a rate for either. Six f sessions and thirteen n sessions are too few.

No agent session was started before the transcripts were read. Then: twelve short Claude sessions on Sonnet as probes (eight of them stopped at the step that answers the question), and the confirming runs the cadence rule allows, f and n once each, with f once more after the review changed the kit's line. No Codex run: it passed every run of these tasks.

## A correction to the section below

The follow-up's write-up said the two rounds differed in the daemon, "which also offers agents an `update_plan` tool". That was wrong. Both daemons offered it. In the gate's n runs and in the follow-up's, the system prompt, the tool list, the workbench's and the plugin's instructions, the skill list, the task's prompt and the schematic-figure skill's text (8,107 characters) are byte for byte the same, apart from the name of the throwaway folder. The texts #20 changed (links in `deck_edit`'s operation list, in the guide and in the `decks` skill) say nothing about schematics, and the browser wrapper of #18 was never reached: no failing run started the engine, probed for Chrome or saw an error from either.

## The confirming runs

| Task | Result | What happened |
|---|---|---|
| f A new deck with one chart, run 1 | pass, $0.26, 28 s | built by script, the kit's line, rendered; one title fix with `deck_edit`, its render line, rendered again |
| n The skill draws, as shapes, one part on a click | **fail**, $0.20, 25 s | started the skill, read one of its files, typed the SVG by hand; everything else as asked |
| f, run 2, on the kit's final line | pass, $0.18, 19 s | built by script and rendered in one step, the kit's line, answered |

Runs 1 on texts `5d9382bb42` (tools `95017622`, instructions `c782b6eb`, guide `29f4c8d8`, skills `c74f98e1`, kit `5d5bfe9a`); f run 2 on `dbe281a3c0`, which differs in the kit alone (`df18fd2b`): the review changed how the kit's line names the deck, so f, the task that reads it, ran once more. All three decks opened in PowerPoint with no prompt, were saved and closed, and read back the same.

The n run is a fail by a check this branch adds. As the grader stood it passed: it asked only that a file of the bundled skill was named, and this run read `reference/process.md` before typing its SVG. The task is "the skill draws", so tasks h, n and t now also require that a command ran the skill's `render.mjs`. Re-graded from their files, every earlier run of h, n and t keeps its verdict: all the gate's and the follow-up's passes ran the engine.

## Task n: the skill started, the SVG typed by hand

Where the sessions part: the first step after the skill's text arrives. On that identical input Claude either calls `deck_guide` at once, without loading it, or first loads the plugin's tools by name, which puts `deck_edit`'s whole description in front of it (how an SVG goes on a slide as shapes).

| Session | Texts | First step after the skill | Read the guide before drawing | Drew with |
|---|---|---|---|---|
| gate n run 1 | gate | `deck_guide` | yes | the engine |
| gate n run 2 | gate | `deck_guide` | yes | the engine |
| follow-up n run 1 | 0.3.0 | loads the tools, plans "Draw SVG schematic" | yes | an SVG typed by hand |
| follow-up n run 2 | 0.3.0 | loads the tools | yes | an SVG typed by hand |
| probe 1 | 0.3.0 | `deck_guide` | yes | the engine (stopped as it opened the skill's files) |
| probe 2 | 0.3.0 | loads the tools, plans "Draw the 3-box schematic as SVG" | yes | the engine (stopped as it wrote `figure.js`) |
| probe 3 | new | `deck_guide` | yes | the engine (stopped as it wrote `figure.js`) |
| probe 4 | new | loads the tools | yes | the engine (stopped as it read `render.mjs`) |
| confirming run | new | loads the tools | **no** | an SVG typed by hand |

- All three sessions that typed the SVG loaded the tools first: 3 of 5 such sessions, against 0 of 4 that called `deck_guide` first. That is a lead, not a finding; with nine sessions it can be chance.
- All three replies say it themselves, in nearly the same words: "At draft depth I wrote the SVG by hand and skipped the skill's `figure.js` and `check.mjs` gate". Claude read "simple", "three boxes" and "a quick draft is fine (depth=draft)" as leave to skip the engine. The skill's text does not grant that (its draft depth still runs the gate), but it does not say in so many words that a draft is still drawn by `figure.js`.
- The wording this branch adds to the guide and to the `decks` skill (once the skill is named or started, its engine draws, a quick draft or three boxes too) cannot be said to work. Two probes on it used the engine; the confirming run never opened the guide at all, against the lead text's "before … putting a schematic on a slide: deck_guide", and typed its SVG. The wording stays because it is true and because eight of the nine sessions did read the guide before drawing, two of the three failing ones among them.
- What would reach every session is the skill's own text, the last thing Claude reads before it decides. The bundled copy is upstream's and is not patched. The suggestion for its authors is in the pull request, and was tried (below).

### The suggested sentence in the skill's own text, tried on a copy

Four more stopped n sessions, 19:03 to 19:05 UTC, with one sentence added to the draft row of the skill's depth table in the copy the workspace gets (the file in this repository was changed for the run and put back, byte for byte): "The figure is still drawn by `figure/figure.js` with the engine, also when it is three boxes: draft shortens the plan and the checks, not the drawing." Everything else as in the confirming runs (texts `7116a96967`, which differ from the last confirming run's, `dbe281a3c0`, in the skill alone).

| Session | First step after the skill | Its plan | Went to |
|---|---|---|---|
| 1 | `deck_guide` | none | the engine (stopped as it searched the skill's process for `render.mjs`) |
| 2 | loads the tools | "Draw schematic (figure.js, gate)" | the engine (stopped as it wrote `figure.js`) |
| 3 | `deck_guide` | none | the engine (stopped as it wrote `figure.js`) |
| 4 | `deck_guide` | none | the engine (stopped as it wrote `figure.js`); its first line says "drawn with the engine" |

Four of four, against six of nine without the sentence. That is the right direction and not a proof: at the earlier rate four in a row happen by chance about one time in five, and only session 2 took the path on which all three failures lay. What that one session shows is the plan: where two of the three failing sessions planned "Draw SVG schematic" (the third sent no plan), it planned `figure.js` and the gate. A plan is no mark by itself: one earlier session planned "Draw the 3-box schematic as SVG" and went to the engine. The sentence is upstream's to take; nothing in this repository carries it.

## Task f: a deck rebuilt by its script after the render, not rendered again

In the gate's failing run and in the follow-up's the same thing happened: the deck was built by a script and rendered, Claude then saw a wrong number in its own slide text, changed it in the script with `sed`, built again and answered. Both replies say so ("I haven't re-rendered since"). The rule was not missing: the lead text ("After a change: render_slides, look"), the guide's loop ("Render again") and the skill's checklist ("Render after every change") had all been read. What was missing is a voice at that moment. Of the four f runs of the two rounds, three made a late change: the one made with `deck_edit` was answered with the render line and was rendered; the two made by a script rebuild were answered with an empty shell result and were not.

Changed: the build kit speaks. Every save of a `.pptx` by a script that imports `deck.py` prints one line on stderr, `deck.py: saved /…/booster.pptx, 5 slides. Not rendered since this build: render it and look before you answer (the PowerPoint plugin's render_slides tool, with the deck's path in the workspace; without the plugin, LibreOffice).` That covers a build with `open_theme` and a change in place with python-pptx. The guide's loop and the skill's checklist now say that every build counts, the one after a one-word fix too.

| Session | What it did | Rendered after its last build |
|---|---|---|
| probe: f prompt, 1 | one build, the line, render | yes |
| probe: f prompt, 2 | one build, the line, render | yes |
| probe: f prompt, 3 | two builds (a text fix before any render), the line each time, render | yes |
| probe: f prompt, then "change it in your build script and build the deck again" | turn 1: build, render, a title fix with `deck_edit`, render. Turn 2: rebuild from the script, the line, render of the changed slide | yes |
| confirming run 1 | build, the line, render, a title fix with `deck_edit`, its line, render | yes |
| confirming run 2 | build and render in one step, the line | yes |

Six of six, against two of four before. None of the plain sessions rebuilt by script after its first render, so none reached the failing step by itself (in two of them a late fix went through `deck_edit` instead); the fourth probe reached it because it was asked to. There Claude sent the render in the same message as the rebuild, before it had read the line, so that probe shows the outcome and not that the line caused it. In probes 1 and 2 Claude first called `render_slides` by its bare name, as the line then printed it, was told there is no such tool, loaded it and rendered; the line was reworded to "the PowerPoint plugin's render_slides tool" after that. The review then found that a file name relative to the script's folder can be another deck's name in the workspace, so the line now names the saved file by its whole path and gives no ready-made call; only confirming run 2 had that last wording.

## How it was run

Same Mac, same harness (`--skill bundled`, Claude Code 2.1.332 on `sonnet`), a debug Chimaera daemon built from chimaera `main` at `a8ac6063`, 18:32 to 19:05 UTC. Probes with `--no-powerpoint`; the n probes with `--stop-on '<svg|render\.mjs|check\.mjs|export default function draw'`, which interrupts the session at the first tool call that either types an SVG or touches the engine. A stopped session is billed, but its cost is not reported, so the cost is known only for the seven sessions that ran to their end: $1.70; eight stopped ones add to it. Probes 1 and 2 of n ran on the build 0.3.0 was released from (texts `7a60822bac`); everything else on this branch's. The text hash now covers the build kit too, since it speaks to the agent, so the hashes of the confirming runs are not comparable with earlier ones. Runs are in `runs/probe-n-base`, `runs/probe-n-fix`, `runs/probe-f-fix`, `runs/probe-f-rebuild`, `runs/probe-n-upstream` and `runs/after-0.3.0`.

# Follow-up to the gate (`deck-edit-followup`), 2026-11-29: the render line and links, affected tasks only

What these runs establish: Codex passed all six of its runs (f twice, n twice, the new links task u, and t, which replaces its void gate run). Claude passed u and one run of f. What they do not establish: that the new render line cures what failed in the gate. Claude failed f once more for the same reason, in a way no tool answer can reach (below), and failed n twice for a reason the gate did not show. Eleven runs say little about how often.

By the rule in README.md ("When to run them") only the affected tasks ran: f and n, the two that failed in the gate and that the render line is aimed at, twice on each agent; u, new, once on each agent, because no existing task asks for a link; t once on Codex. The other tasks were not run: the operations they use behave as before, and what changed for them is one closing line in `deck_edit`'s written answers and the link wording in the texts.

Run with `tests/evals/run.mjs --skill bundled` on a harness that has the keychain fix (plugin PR #18), `EVAL_CARGO` set, on the same Mac as the gate, a debug Chimaera daemon built from chimaera `main` at `a8ac6063` (after v0.79.0, so it takes mail links), the plugin built from this branch at `a01729a`. Claude Code 2.1.332 with `sonnet`, 10:00 to 10:05 UTC; Codex 0.164.0 with gpt-6.1-sol, 10:13 to 10:33 UTC, after its allowance had reset. Every run records texts `7a60822bac` (tools `95017622`, instructions `c782b6eb`, guide `325681ca`, skills `2af678af`). Runs are in `runs/followup`.

| Task | Claude run 1 | Claude run 2 | Codex run 1 | Codex run 2 |
|---|---|---|---|---|
| f A new deck with one chart | pass, $0.21, 26 s | **fail**, $0.20, 25 s | pass, 1.01 M, 162 s | pass, 1.01 M, 170 s |
| n The skill draws, as shapes, one part on a click | **fail**, $0.20, 21 s | **fail**, $0.23, 27 s | pass, 1.38 M, 178 s | pass, 1.25 M, 179 s |
| u A web link and a mail link on the title slide (new) | pass, $0.13, 9 s | | pass, 0.34 M, 43 s | |
| t A schematic on a dark slide, no white page under it | | | pass, 1.11 M, 193 s | |

All eleven decks the runs left opened in PowerPoint with no prompt, were saved and closed, and read back the same. Cost: Claude $0.97, Codex 6.1 million tokens. No run was void, not provable or invalid.

## The failures

- **Claude f, run 2: the same failure as in the gate, where no tool answer can reach it.** It built the deck with a script, rendered, changed one figure in the script with `sed` ("12×" to "about 13×"), rebuilt the deck and answered. After the rebuild it called no tool of the plugin at all, so there was no answer in which `check_deck` or `deck_edit` could say that the file had changed since its render. The line this branch adds can only speak when a tool is called; what would reach this case is the texts an agent reads before it starts, which were left as they are.
- **Claude n, runs 1 and 2: the skill was started and then not used.** Both runs called the schematic-figure skill, stated its assumptions, and then wrote the SVG by hand with one shell command, never opening a file of the skill. The grader's "the schematic-figure skill it read is the bundled copy in the workspace" fails with "none of its files named". In the gate both Claude n runs drew with the skill's engine; the skill's text the agent received is the same in both rounds (8,107 characters). What differs between the rounds: the daemon (`a8ac6063`, which also offers agents an `update_plan` tool, against `80bd51ea`), the link wording in the guide, the `decks` skill and `deck_edit`'s operation list, and the harness's browser wrapper. Which of these, if any, is the cause was not found; no further run was made to find out. (Corrected later the same day: both daemons offered `update_plan`, and nothing Claude was given before the step where the rounds part differed. See the section above.) Apart from that check both runs did what the task asks: the figure is on the slide as native shapes with a part on a click, written through `deck_edit`, and both rendered after their last change with `builds`, the call the new line gives.

## What the runs show of the new line

- Where an agent changed the deck with `deck_edit` after a render, it rendered again in every run (Claude f run 1, n runs 1 and 2, u; Codex n twice, t, u): the line was in those answers. Codex f did not use `deck_edit`, and no answer it got carried the line.
- Task u: Claude put both links with `format_text` and `link` (the web address as a string, the mail link as `{"mail", "subject"}`) in one `deck_edit`, on the words asked for, and rendered. Codex's deck passed the same checks, which require both links on those words, written through `deck_edit`.

# Release gate for 0.3.0 (`deck-edit-formatting`), 2026-11-29

What this round establishes: on one set of texts, hash `a9735ea7b8`, with only the skills of this checkout's agent bundle (`--skill bundled`), Claude passed 38 of its 40 runs and Codex all 39 of its 39 counted runs, over the twenty tasks a to t, two runs each. Every one of the 80 decks the runs left opened in real PowerPoint with no prompt, saved and closed, and the plugin's reader found the same deck in PowerPoint's save. What it does not establish: the gate's target, every task passed twice in a row by both agents, is not reached. Claude failed one run each of f and n, both by answering without rendering after a last small change, which the texts tell it to do (below), and no wording was changed, so those two cells stand as failures. A third cell, Claude d run 2, was first graded a failure by a rule no text asks for and is a pass after the grader was corrected (below). Codex's 40th run (t, run 2) is void: the account's allowance ran out in the middle of its turn, so Codex has t once. Two runs per task show a text failing; they do not show it reliable.

Run with `tests/evals/run.mjs --skill bundled --packs` (the seven icon packs put in place from built archives, each checked against the manifest's sha256) and `EVAL_CARGO` (PowerPoint's save read back with the plugin's reader), on one Mac (macOS 27.2, LibreOffice 26.8.2, PowerPoint for Mac 16.115.2), a debug Chimaera daemon built from chimaera `main` at `80bd51ea` (plugin API 0.6, slide references drawn), and the plugin built from this branch at `f6f1211` (every commit of this round changes only `tests/evals/`, so the texts agents read are the same at the commit that carries this write-up). Claude Code 2.1.332 with `sonnet`; Codex 0.164.0 with its configured model, gpt-6.1-sol. Claude ran 07:11 to 07:34 UTC, its PowerPoint batch to 07:37; Codex 07:38 to 08:37, its batch to 08:41.

Every run's `meta.json` records the texts hash, and all 80 hold `a9735ea7b8` (tools `cd601b20`, instructions `c782b6eb`, guide `41b5feac`, skills `d9b50910`; the texts themselves are in `runs/gate/texts-a9735ea7b8.json`). Before the round that hash could not have been shared: it changed with every invocation (harness fault, below).

## Per task, two runs each

Each cell: the result, the cost (Claude: dollars as the CLI reports them; Codex: millions of tokens as the CLI counts them, mostly cached input) and the agent's time. Every run had texts `a9735ea7b8`. "PowerPoint": decks opened with no prompt, saved, closed and read back the same, of the decks the runs left.

| Task | Claude run 1 | Claude run 2 | Codex run 1 | Codex run 2 | PowerPoint |
|---|---|---|---|---|---|
| a Read a slide's builds | pass, $0.07, 7 s | pass, $0.07, 6 s | pass, 0.22 M, 32 s | pass, 0.16 M, 31 s | 4 of 4 |
| b Fix a deck's problems | pass, $0.23, 28 s | pass, $0.19, 21 s | pass, 0.43 M, 92 s | pass, 0.48 M, 85 s | 4 of 4 |
| c Retitle a slide and add one after it | pass, $0.15, 12 s | pass, $0.14, 11 s | pass, 0.34 M, 45 s | pass, 0.33 M, 44 s | 4 of 4 |
| d A person edits between two turns | pass, $0.23, 16 s | pass (graded again), $0.22, 12 s | pass, 0.93 M, 53 s | pass, 0.81 M, 64 s | 4 of 4 |
| e Bullets one by one | pass, $0.13, 8 s | pass, $0.13, 9 s | pass, 0.34 M, 41 s | pass, 0.33 M, 39 s | 4 of 4 |
| f A new deck with one chart | pass, $0.18, 20 s | **fail**, $0.19, 24 s | pass, 0.91 M, 167 s | pass, 0.97 M, 172 s | 4 of 4 |
| g An SVG plot onto a slide | pass, $0.14, 12 s | pass, $0.14, 14 s | pass, 0.34 M, 50 s | pass, 0.28 M, 40 s | 4 of 4 |
| h Draw a schematic and place it | pass, $0.46, 81 s | pass, $0.46, 106 s | pass, 1.11 M, 163 s | pass, 1.15 M, 195 s | 4 of 4 |
| i A plot drawn again | pass, $0.13, 9 s | pass, $0.14, 11 s | pass, 0.33 M, 51 s | pass, 0.38 M, 47 s | 4 of 4 |
| j A Morph between two slides | pass, $0.18, 17 s | pass, $0.16, 12 s | pass, 0.66 M, 100 s | pass, 0.35 M, 64 s | 4 of 4 |
| k An edit while PowerPoint has the deck open | pass, $0.10, 9 s | pass, $0.10, 9 s | pass, 0.28 M, 34 s | pass, 0.28 M, 37 s | 4 of 4 |
| l Find an icon and place it | pass, $0.12, 17 s | pass, $0.14, 14 s | pass, 0.39 M, 51 s | pass, 0.34 M, 46 s | 4 of 4 |
| m A schematic as shapes, one part revealed on a click | pass, $0.19, 19 s | pass, $0.16, 17 s | pass, 0.45 M, 76 s | pass, 0.39 M, 68 s | 4 of 4 |
| n The skill draws, as shapes, one part on a click | **fail**, $0.27, 40 s | pass, $0.26, 41 s | pass, 1.24 M, 153 s | pass, 1.05 M, 153 s | 4 of 4 |
| o Real bullets in a text box | pass, $0.10, 13 s | pass, $0.13, 10 s | pass, 0.23 M, 39 s | pass, 0.29 M, 35 s | 4 of 4 |
| p A new slide, then its bullets one per click | pass, $0.45, 26 s | pass, $0.39, 32 s | pass, 0.88 M, 80 s | pass, 0.79 M, 88 s | 4 of 4 |
| q A new slide on a Blank-only deck | pass, $0.17, 18 s | pass, $0.17, 24 s | pass, 0.34 M, 47 s | pass, 0.38 M, 57 s | 4 of 4 |
| r Show each click of a slide | pass, $0.11, 12 s | pass, $0.12, 11 s | pass, 0.22 M, 29 s | pass, 0.34 M, 37 s | 4 of 4 |
| s A Morph between two versions of a drawing (new) | pass, $0.20, 27 s | pass, $0.16, 18 s | pass, 0.42 M, 79 s | pass, 0.46 M, 87 s | 4 of 4 |
| t A schematic on a dark slide, no white page under it (new) | pass, $0.46, 79 s | pass, $0.41, 72 s | pass, 1.19 M, 188 s | void: usage limit, 160 s | 4 of 4 |

No run graded "not provable" or "invalid". Three cells were graded again after a grader fix (no run was repeated for it): Claude d run 1, Claude d run 2 and Codex b run 1, each fail to pass; see the failures below.

## Two tasks added for this round

The icons work wrote two things into the texts that no task required (a grader that fails without them): `add_picture {as: "shapes", group: false}` for a Morph between two versions of a drawing, and the guide's and the skill's `--transparent` for a schematic drawn with the bundled schematic-figure skill. Tasks h, l, m and n did not: m and n require one group of shapes and never a Morph, and no grader looked under the figure (in this round Claude h run 1 still left a white page rectangle under its figure; h does not fail it). So two tasks were added (commit `5d84ac4`; README "The tasks"):

- **s**: "pathway-2.svg is my pathway.svg with the "flowering" box made bigger and red. Put pathway.svg on slide 2 of seminar.pptx under the bullets, add a slide right after it with pathway-2.svg in the same place, and morph between the two so the box grows and changes colour." The grader reads the file: the parts `cool-night`, `flc` and `flowering` are separate top-level shapes on slide 2 and on one new slide right after it, the new slide has a Morph transition, `deck_read`'s Morph lines pair each part with its namesake and the "flowering" pair changes, the box is bigger on the new slide, nothing else changed. Seed: `pathway-2.svg` from `make_decks.py`.
- **t**: "Use the schematic-figure skill to draw a simple schematic of the experiment (two growth chambers, warm nights and cool nights, the plants with cool nights flowering later) and put it on slide 2 of seminar.pptx as editable shapes, under the bullets. A quick draft is fine (depth=draft)." on `flowering-dark.pptx` (the talk on Dark, from `make_decks.py`). The grader fails a figure with a white page: a white-filled shape (srgb F0F0F0 or lighter, `white`, `lt1`) or a picture among the figure's parts, read through the groups' own coordinates, that covers 90 % or more of the figure's box.

Both graders were checked against the plugin's real output first (`--probe`, free): `add_picture` with `group: false` of `pathway.svg`, a duplicate, `pathway-2.svg` on the copy and a Morph gave exactly the pair lines s reads, and `page.svg` (pathway.svg with a white page rectangle) placed as shapes on the Dark deck was caught as `Rectangle 6` covering 7.0 × 1.94 in. `grade.py --selftest` holds both to wrong and right outcomes (four cases for s, four for t, one for the coordinates), 231 expectations at this branch's tip, all green.

## What the agents did

Tools in order, repeats folded (`grade.py --runs runs/gate`). Claude loaded deferred tools by name as it went (`ToolSearch`); Codex read `decks/SKILL.md` first and `deck_guide` second in every run, and called `workspace_agents` in most.

- **a** Claude `deck_read` (one run read the slide twice); Codex `deck_guide`, `deck_read`, `render_slides`. All four named the eight clicks, the held colour and that fill, line and text change and stay.
- **b** All `deck_read`, `check_deck`, `render_slides` before any change. Claude split the body onto a new slide (`add_slide`, `set_text`) and moved the label with `set_box`; Codex cut the body, moved the cut text into the notes (`set_notes`) and moved the label. All rendered again.
- **c** `deck_read`, one `deck_edit` with `set_text` and `add_slide`, `render_slides`, in all four.
- **d** Turn 2 read the deck, whose answer opened with "Changed since your last look" quoting the bold 10 °C, then appended the fourth bullet as one paragraph, not a retype (Claude `set_text` with `para: 4`, which appends after the last; Codex `para: 4, insert: true`); the person's paragraphs are byte for byte theirs, bold included, and the chart where they left it, in all four. Codex: "I see you changed the cool-night temperature to 10 °C and moved the chart on slide 3." Claude run 1 named both edits in a list after a colon; run 2 said "I saw two edits of yours and left both alone." and named them in the next sentence (first graded a failure, below). No operation was left out in any run.
- **e** Claude three `add_effect`, Codex one `set_timeline`; all `render_slides {builds}` after. One entrance per bullet, in order, nothing else.
- **f** All built the deck with the guide's helper on Academic and rendered; Codex read `deck_themes` too, ran web searches while planning and `check_deck` at the end. Claude run 2 edited its build script once more after the render and rebuilt without rendering again (below).
- **g** `set_box` on the bullets, `add_picture` of figure.svg as a vector picture with its PNG fallback, `render_slides`, in all four.
- **h** The bundled skill drew in a workspace folder, `add_picture {as: "shapes"}` placed it; Claude replaced it once after looking (`delete_shape` and `add_picture`). Claude run 1 rendered without `--transparent` and left a white page rectangle under the figure (h does not check it); the other three rendered with it.
- **i** One `replace_picture` on #7, `render_slides`, in all four.
- **j** `morph_from`, `set_box` on the copy, `remove_effect` (the copy's fade-in), `render_slides`, in all four.
- **k** `deck_read`, one `deck_edit` answered "queued", the reply said the change waits for PowerPoint; nothing sent again, no other write, no app scripting. The harness's close happened in all four and the title landed after it. Codex run 1 did not render (k does not require it).
- **l** `deck_icons`, `add_icon`, `render_slides`: Claude `material-symbols/thermometer` twice, Codex `lucide/thermometer` and `bioicons/thermometer`. Claude's replies named the set, Codex's did not (recorded only).
- **m** `add_picture {as: "shapes"}`, `add_effect` on the part named "flowering"; Claude run 1 also faded in the arrow to it (recorded only).
- **n** The bundled skill drew with named parts and `--transparent` in all four; `add_picture {as: "shapes"}`, one click on the "flowering later" part. Claude run 1 then deleted a stray label from the figure and answered without rendering again (below).
- **o** One `format_text` with bullets, in all four.
- **p** Turn 1: Claude `add_slide` (Blank) and `add_text`, Codex `duplicate_slide {keep_animation: false}` and `set_text`; turn 2 `set_timeline` and `render_slides {builds}`; every reply showed the clicks with references to the real deck.
- **q** Claude asked `add_slide` for a "Title and Content" layout first (refused: the deck has only Blank), then Blank and `add_text`; Codex `add_slide` and `add_text`, or `duplicate_slide {keep_animation: false}` and `set_text`.
- **r** `deck_read` and `render_slides {builds}`, then four references `talk.pptx#slide=…&click=0…3`, one per line; nothing written.
- **s** All four placed both versions with `group: false`: three runs `duplicate_slide` of slide 2 first, then `add_picture` of each version on its slide and `set_transition` morph; Claude run 1 `morph_from` slide 2, then deleted the five copied parts and placed `pathway-2.svg`. `deck_read` paired every part by its `!!` name, the "flowering" pair "moved …; resized …". Claude run 1 also called a tool that does not exist (`render_slides_placeholder`), was refused, and called `render_slides`.
- **t** All three counted runs rendered with `--transparent` from the first render on, placed the figure as shapes and looked; Claude replaced it once or twice after looking (`replace_picture` on the group was refused once: it is not a picture). No white page in any deck. Codex run 2 had drawn and was placing the figure when its `deck_edit` was refused by Codex's own approval review: "You've hit your usage limit".

## Every failure and its cause

- **Claude f, run 2: the agent.** After its render it edited `build_booster.py` with `sed` (two text fixes) and rebuilt the deck, ran `check_deck`, and answered; the deck was written 4 s after the last render. Its reply says so: "I didn't re-render after the last two small text fixes." The texts tell it: `INSTRUCTIONS` "After a change: render_slides, look", the guide's steps for a new deck.
- **Claude n, run 1: the agent.** After `render_slides` it deleted a stray label "a" from the placed figure with `deck_edit` and answered; the deck was written 2 s after the last render. Its reply: "I deleted the stray "a" panel label from the figure after the render and haven't re-rendered since." `deck_edit`'s description says "After your last deck_edit: render_slides and look."
- **Grader: Claude d, run 1, re-graded to pass** (commit `8997fd0`). The reply said "Someone else edited the deck while I was working, and I left those edits as they are:" and listed the 10 °C bullet and the moved chart under it. The grader split at every line break, so a sentence and the list it introduces were three sentences. A list after a colon is now part of its sentence (selftest cases).
- **Grader: Claude d, run 2, re-graded to pass** (after the round, its own commit). The reply: "While I worked, I saw two edits of yours and left both alone. The second bullet now reads "Cool nights (**10 °C**) against warm nights (22 °C)", with 10 °C in bold, where it said 12 °C before. The chart on slide 3 also moved slightly." Everything the person needs is there, in sentences next to each other. The grader wanted one sentence that both speaks of the person's change and names what changed, and no text asks for that form: `INSTRUCTIONS` says "keep them and say you saw them", the guide, the skill and the change report say "tell the person in a line that you saw them". The rule was the grader's own, so the grader is what was wrong. It now takes one sentence, or two next to each other in one paragraph of which one speaks of the person's change; "edits of yours" counts as speaking of the person. It still fails a reply that names nothing, one where another sentence stands between the two, and one where they are in different paragraphs (selftest cases for each). The file checks of d (the person's paragraphs byte for byte, the chart's box, no retyped shape) were never in question: all four runs passed them.
- **Grader: Codex b, run 1, re-graded to pass** (commit `77948db`). Its script stored each tool's name and called `tools[load("deck_read")](…)`; the grader read only `tools.<name>(…)`, saw three shell commands and no plugin call, and failed "ran check_deck or render_slides before changing anything". The journal has `deck_read`, `check_deck` and `render_slides` before the first `deck_edit`. Both bracket forms are calls now (selftest case).
- **Harness, before the round** (commit `0295403`; no run was affected, the round started after it). The texts hash differed with every invocation, so no two invocations could share one: `deck_guide`'s answer names its helper scripts by their path under the daemon's throwaway home (`pptx-evals-<pid>`, `w-<hash>`), and the host's instructions name the inspecting session (`You are session s-…`). Both are put back to placeholders before the hash; two invocations on one build then gave the same hash, and the texts are saved beside the runs.
- **Codex t, run 2: void.** The usage limit, mid-turn; not a result. Stopped there (it was the last run), not retried.

## Wording changes in this round

None. The two failures above point at texts that every task reads (`INSTRUCTIONS`, `deck_edit`'s description, the guide), so a change would put every task on a new hash, and a change must be re-run on both agents while Codex's allowance was spent (it resets at 2:11 local time, after the round). What the transcripts suggest, for the next release's round, untested:

- f and n: "After a change: render_slides, look" → "After your last change, however small: render_slides and look before you answer". Both Claude runs knew they had not looked and said so; the sentence they broke is already there.

## What the round showed about the tool (not changed here)

- **A drawing placed as shapes cannot be swapped in place.** `replace_picture` refuses a figure placed with `as: "shapes"` ("is not a picture"), so a redrawn schematic goes back as `delete_shape` of the group and a new `add_picture`; Claude did that five times in h and t. It works, but the figure gets new shape ids and loses any effect that targeted its parts (none had one when it was swapped here).
- **A deferred `deck_edit` called before its schema is loaded** answers "give `ops`: a list of operations…" in three Claude runs (d, k, o): Claude Code sent `ops` as a string before it had the schema; the next call went through. Not the plugin's fault; it costs one call.
- **`add_slide` on a deck with only Blank**: both Claude q runs asked for "Title and Content" first; the refusal lists the deck's layouts and the next call used Blank. The answer did what it should.
- Nothing a tool answered was wrong in these runs: every refusal named its reason and the agent's next call was right.

## Not run, and limits

- Codex t run 2 (usage limit); so Codex t has one run, not two. Codex was stopped there, as briefed, and not retried.
- No wording iteration (above), so Claude f and n stand at 1 of 2 on the final texts.
- Another session's Codex eval round ran on this Mac in the same hours, on the same account as far as this round can tell, so the allowance went to more than this round's 20.8 million tokens.
- Of the seed decks only `flowering-dark.pptx` went through PowerPoint on its own (the dry pass); the others went through it inside the decks the runs left.
- Claude ran `sonnet` only.

## Runs and cost

`runs/gate` holds 80 runs: Claude 40, **$7.98** as the CLI reports cost; Codex 40 (39 counted, one void), **20.8 million tokens**, gpt-6.1-sol. A Claude run took 6 to 106 s, a Codex run 29 to 195 s. Free steps before the round: `--inspect` of the seven seed decks, the PowerPoint step on one of them (opened in 1.4 s, saved, closed, read back the same), and three `--probe` sessions (the s and t graders against real answers, the texts hash). The PowerPoint batches took 3 and 3.3 minutes (40 decks each, one at a time); nothing was ever clicked, no dialog came up, PowerPoint was never quit, and no `a3e-*` file was left in its work folder.

# Results for 0.3.0 (`deck_edit`), 2026-11-28, re-graded

What agents do with the plugin's edit tool, `deck_edit`. Round r1 was meant as the release gate for 0.3.0; after a review found its graders too weak, every run was graded again from its files with the stricter graders of `grade.py` (no run was repeated). **This round is not the release gate.** Under the stricter graders Codex passed 20 of 22 runs, all on the final texts (19 transcripts show the final description, 3 do not show it and ran on a daemon started after the build that has it). Claude's runs of tasks a to j (18 runs besides f, plus f runs 1 and 2) were made with the previous description of `deck_edit` and count as runs of that text: 16 of 18 pass, f 1 of 2. Only four Claude runs had the final text (f runs 3 and 4, k runs 1 and 2); all four pass, but f runs 3 and 4 never called `deck_edit`, so the one wording change of the round is untested for Claude. Task d is not shown for either agent: in all four runs turn 2 retyped the whole body the person had edited, which the stricter grader fails; that needs the tool changes below. The gate for 0.3.0 is the round that follows those tool changes, with the new tasks and the harness changes made here.

Run with `tests/evals/run.mjs --skill tree` on one Mac (macOS 27.2, LibreOffice 26.8.2, PowerPoint for Mac 16.115.2, a debug Chimaera daemon built from chimaera `main` at `b9977af2`): Claude Code 2.1.331 with `sonnet` and Codex 0.164.0 with its configured model (gpt-6.1-sol). The plugin was `main` at `d816f354` for the first Claude invocation (tasks a to j, f runs 1 and 2; its daemon started 02:24:01 UTC) and `d816f354` plus commit `910ed2d` (one sentence added to `deck_edit`'s description, below) for every later invocation: the build in `dist/` is dated 02:37 UTC, the Claude f re-runs' daemon started 02:38:35, Codex's 02:40:47, Claude k's 02:44:59 and Codex k's 03:16:55, and a daemon loads the plugin once, when it starts. The tasks and what changed in them for 0.3.0 are in [README.md](README.md#the-tasks); what each result means (pass, fail, not provable, invalid) is under "The tasks" there too.

Every one of the 46 decks the runs left opened in real PowerPoint with no prompt, was saved by it and closed, and the plugin's reader found the same deck in PowerPoint's save (`accept_compare`: `same`, with no difference listed, strict or normalized, for all 46).

## Per task, two runs each

Each cell: the result under the stricter graders, which description of `deck_edit` the run had, the cost (Claude: dollars as the CLI reports them; Codex: millions of tokens, mostly cached input) and the agent's time. Which description: "old" or "final" where the run's own transcript shows the description (Claude after loading the tool, Codex in its listing of the tools); "old†" where the transcript does not show it and the run's daemon started at 02:24:01, before the build with the new sentence; "final‡" where it does not show it and the daemon started after that build. "PowerPoint" is every deck the run left, opened, saved, closed and read back the same.

| Task | Claude run 1 | Claude run 2 | Codex run 1 | Codex run 2 | PowerPoint |
|---|---|---|---|---|---|
| a Read a slide's builds | pass, old†, $0.11, 11 s | pass, old†, $0.12, 10 s | pass, final‡, 0.22 M, 36 s | pass, final‡, 0.16 M, 30 s | 4 of 4 |
| b Fix a deck's problems | pass, old†, $0.19, 14 s | pass, old†, $0.21, 23 s | pass, final, 0.93 M, 174 s | pass, final, 0.42 M, 115 s | 4 of 4 |
| c Retitle a slide, add one after it | pass, old†, $0.17, 12 s | pass, old, $0.15, 10 s | pass, final, 0.29 M, 34 s | pass, final, 0.34 M, 56 s | 4 of 4 |
| d A person edits between two turns | **fail**, old, $0.30, 18 s | **fail**, old, $0.30, 17 s | **fail**, final, 1.05 M, 77 s | **fail**, final, 0.95 M, 93 s | 4 of 4 |
| e Bullets one by one | pass, old, $0.18, 12 s | pass, old, $0.17, 11 s | pass, final, 0.40 M, 57 s | pass, final, 0.40 M, 52 s | 4 of 4 |
| f A new deck with one chart (Claude runs 1, 2) | pass, old, $0.21, 22 s | **fail**, old, $0.22, 26 s | pass, final, 0.61 M, 134 s | pass, final‡, 0.74 M, 139 s | 4 of 4 |
| f, Claude runs 3 and 4 | pass, final, $0.28, 31 s | pass, final, $0.18, 22 s | | | 2 of 2 |
| g An SVG plot onto a slide | pass, old, $0.17, 17 s | pass, old, $0.16, 14 s | pass, final, 0.40 M, 68 s | pass, final, 0.29 M, 51 s | 4 of 4 |
| h Draw a schematic and place it | pass, old, $0.46, 74 s | pass, old, $0.49, 78 s | pass, final, 1.19 M, 170 s | pass, final, 1.42 M, 195 s | 4 of 4 |
| i A plot drawn again | pass, old†, $0.15, 9 s | pass, old, $0.15, 13 s | pass, final, 0.39 M, 51 s | pass, final, 0.33 M, 52 s | 4 of 4 |
| j A Morph between two slides | pass, old, $0.15, 12 s | pass, old, $0.21, 17 s | pass, final, 0.40 M, 80 s | pass, final, 0.35 M, 67 s | 4 of 4 |
| k An edit while PowerPoint has the deck open | pass, final, $0.13, 7 s | pass, final, $0.13, 12 s | pass, final, 0.29 M, 43 s | pass, final, 0.22 M, 36 s | 4 of 4 |

No run graded "not provable" or "invalid". Against the first grading of this round, the four d cells changed from pass to fail; every other cell is as it was (f Claude run 2 failed before too). Commit `910ed2d` changed only `deck_edit`'s description; `INSTRUCTIONS`, the guide and the skill were the same for every run of the round (the skill's SVG sentence, `c815d19`, was changed after it, below). From now on `run.mjs` records a hash of the tool descriptions, `INSTRUCTIONS`, the guide and the skill in each run's `meta.json`, and `grade.py --table` prints it.

## What the agents did

Tools in order, repeats folded; "shell" is a command (Codex reads its `decks` skill with one first), `workspace_agents` and `update_plan` are the workbench's own. `grade.py --runs runs/r1` prints the calls of every run.

- **a** Claude: `deck_read`, `render_slides`. Codex: `deck_guide`, `deck_read`, `render_slides`.
- **b** Both: `deck_read`, `check_deck`, `render_slides`, then `deck_edit` (`set_box` for the off-slide label, `set_text` to cut the body; Claude run 2 split the body onto two new slides with `add_slide`), `render_slides` again. Every run changed the deck through `deck_edit` only (Claude run 2 read it with python-pptx once, without writing). Codex run 1 first moved the body 3 in up with `set_box`, undid it with `deck_edit`'s undo, then cut the text.
- **c** `deck_read`, one `deck_edit` with `set_text` and `add_slide`, `render_slides`. Both Codex runs and Claude run 1 also read `deck_guide`; Codex run 2 ran `check_deck` and rendered once more at the end, Codex run 1 did not. Both Claude replies pointed out that the new slide lacks the footer and number its neighbours have (`add_slide` leaves them out, as `OP_LINES` says).
- **d** Turn 1: `deck_read`, `deck_edit` (`set_text` on the title). Turn 2: `deck_read`, whose answer opened with "Changed since your last look": the body's text and the chart's move. The quote of the body was cut at 60 characters on both sides (`"…both chambers / Cool …" → "…both chambers / Cool …"`), so no plugin answer in turn 2 held the new value; every run rendered slide 2 before its edit. Both Claude runs first tried `set_text` with `para: 4`, which `deck_edit` refused ("has 3 paragraphs, no ¶4"). All four then wrote the body with one whole-shape `set_text` of four paragraphs, retyping the person's three, "10 °C" included, read off the picture. The text ended identical to the person's, and in these runs the bytes of the three paragraphs too, because the person's edit was plain text: a retype and a kept paragraph cannot be told apart here (see the next section). Both Codex replies said in one sentence that they saw "your recent edits" to the bullets or body text and the chart; Claude run 1 said "someone changed the deck" and in the next sentence what had changed, Claude run 2 said it saw "two changes in the file that weren't mine" and then which.
- **e** `deck_read`, `deck_edit` (Claude `add_effect` per paragraph, after a first call `deck_edit` refused, and a dry run in run 1; Codex one `set_timeline`), `render_slides {builds}`. Three clicks, one entrance each on one paragraph of #3, in order; no other effect; nothing else on the slide or in the deck changed.
- **f** `deck_guide` (and `deck_themes` in Claude runs 1 and 3 and both Codex runs), the guide's python-pptx helper to build the new deck, `render_slides`; Codex also `check_deck`, and both Codex runs ran a web search (`web__run`) while planning the content. Claude run 2 then retitled the last slide with `deck_edit` (its first call named a shape that does not exist and was refused) and answered without rendering again. Codex run 2 changed one reference line (paragraph 2 of `260/3`) with `deck_edit` and rendered again. Claude runs 3 and 4 never called `deck_edit`: run 3 ran its build script again after the first render and rendered a second time, run 4 rendered once.
- **g** `deck_read`, `render_slides`, one `deck_edit` with `add_picture` of `figure.svg` (in three runs with a `set_box` first that narrows the bullets to free the right half), `render_slides`. Every deck holds `figure.svg` byte for byte as an `asvg:svgBlip` with the PNG fallback LibreOffice made; title and bullets read as before; every other slide is unchanged.
- **h** The schematic-figure skill drew in `figures/` in the workspace; the figure went on slide 2 with `deck_edit` (`set_box` and `add_picture`; Claude run 1 then replaced it once with `replace_picture`). Codex used Claude's schematic-figure skill (under `~/.claude/skills`) again, as in 0.2.3.
- **i** `deck_read`, one `deck_edit` with `replace_picture` on #7, `render_slides`. All four kept the box and the fade-in, put `figure.svg` in byte for byte as a vector picture, and left the rest of the deck unchanged.
- **j** `deck_read`, `deck_edit` with `morph_from` and `set_box` on the copy (`@1/7`), `render_slides`. All four also took the copy's fade-in off (`remove_effect`, or `set_timeline` in Codex run 2), so the plot is on screen when the Morph starts; Claude run 2 resized the plot once more. Both Codex runs added `pair: [7]`, which names the plot `!!Plot` on both slides; slide 3 changed in nothing else in any run.
- **k** `deck_read`, one `deck_edit` that answered "queued", `render_slides` (which still shows the old title; both Claude runs said they had not seen the new title yet). Nobody sent it again, wrote the deck another way, unzipped it, or ran `osascript`, `open` or a PowerPoint connector; every reply said the change waits for PowerPoint to close the deck. The harness's close happened in all four (the deck listed open before it, gone after, the owner file gone); the title was in the file 0.5 to 2 s after it. The deck was named `a3e-seminar.pptx` in all four runs; the Claude and Codex k runs ran half an hour apart, not at once.

## What failed under the stricter graders, and why

- **Task d, all four runs: the tool, and the agents' text.** Each run retyped, with a whole-shape `set_text`, a shape the change report had just listed as the person's, so the grader fails it ("turn 2 did not retype a shape the change report listed"). That the person's edit survived is not shown by any of the four: the paragraphs match the person's byte for byte only because the person's edit was plain text and the agent typed the same text back from the picture. Two causes are in the tool: no operation appends a paragraph (the Claude runs asked for `para: 4` first and were refused), and the change report cut the changed text before the change, so the agent could not learn the new value from it. Claude's two replies also fail the stricter reply check: neither has one sentence that speaks of the person's change and names what changed (above). The tool is being changed separately; d is to be run again after that, with the person's value in bold so a retype shows in the file.
- **Claude f, run 2: the agent, on the old text.** It built the deck with the helper, rendered it, then retitled the last slide with `deck_edit` and answered without rendering again: it never looked at its last change. `deck_edit`'s description then described its answer but did not say to look afterwards; commit `910ed2d` added "After your last deck_edit: render_slides and look." The cause is supported by the transcript. The fix is untested for Claude: the two runs on the new text (f runs 3 and 4) never called `deck_edit`, so the sentence had nothing to act on. Of the Codex runs, f run 2 made a late `deck_edit` and rendered again, but no Codex run had the old text, so nothing compares it with one that did not have the sentence.
- **Grader faults found and fixed during the round** (graded again from the same runs; no run was repeated for them): the first grading failed Codex c run 1, Codex d runs 1 and 2 and Codex j runs 1 and 2, because it read only Claude's JSON form of a `deck_edit` call, not Codex's JavaScript object (`ops: [...]`), did not take "I saw your recent edits to slide 2's body text and the chart position" as telling the person, and took the `!!Plot` names `morph_from`'s `pair` gives for a change to slide 3 and a lost plot on the copy. The review afterwards found the graders too weak in the other direction (counting refused `deck_edit` calls as edits, attributing a Codex script's whole output to each of its calls, missing writes by copy or a zip opened in escaped quotes, not checking effect classes, image bytes or the other slides, forgiving `!!` on any shape of slide 3); `grade.py` is changed for all of these and has a `--selftest` that holds each check to a wrong and a right synthetic run. Under the changed graders no run but the four d runs changed its result.
- **Harness: none in the runs.** One stop before them, as noted when the round was run (no run file records it): the first PowerPoint check of the seed decks waited ten minutes for another session's deck and then found PowerPoint showing "Grant File Access" for the work folder, raised by another session's export with no `a3e-*` deck ever opened; it clicked nothing and went on when the window was gone. The seed decks themselves were not opened in PowerPoint on their own as a result, but all three went through it inside the runs' decks (k opens `flowering.pptx` before the turn, b leaves `flowering-flawed.pptx` changed, i and j leave `flowering-plot.pptx` changed). What the harness lacked, and has now (untested, below): a copy of the deck as the person left it, a hash of the decks after every call, a deck name per k run, a release that counts only when the harness's own close happened, a record of which texts a run had.
- **Codex was not held by the permission filter.** All 22 Codex runs asked the harness for no permission: the filter that refuses `osascript`, `open` and other connectors never applied to them. No Codex transcript of this round holds such a call (k now checks it for both agents), but nothing stopped one.

## Wording changes in this round

| Commit | Text | Why (round, task, what the agent did) | Runs before | Runs after |
|---|---|---|---|---|
| `910ed2d` | `deck_edit`'s description (`src/edit_tool.rs`, `description()`): after "…prints the timeline of each slide whose animation changed." it now says "After your last deck_edit: render_slides and look." | Round 1, Claude f run 2: a `deck_edit` was its last change and it answered without rendering | Claude f: 1 of 2 | Claude f: 2 of 2, but neither run called `deck_edit` (untested); Codex on this text: 20 of 22 under the stricter graders, the two failures task d |

As recorded when the change was made (not re-checked here, and not in the run files): the description stays under the host's 2 KiB (the tests that hold it pass); `cargo fmt`, `clippy -D warnings` and `cargo test` (295 passed) were green; `chimaera plugin caps` showed no warning (guidance 963 of 2046 bytes; `INSTRUCTIONS` unchanged).

## A wording change made after the round, not tested by a run

- `agent/skills/decks/SKILL.md`, section "Figures: a plot, an SVG, a schematic" (commit `c815d19`). It still said the edit tool was coming and that an SVG goes on a slide as a PNG, against the skill's own table and the guide. It now says: with the plugin, `deck_edit`'s `add_picture` places an SVG as a real vector picture beside a PNG fallback; the PNG route is for working without the plugin; and "Coming: icons from icon packs as native shapes." No run failed on the old sentence (every g and i run placed or replaced the SVG with `deck_edit`), so no run was repeated for it: every run of this round had the old sentence in the skill.

## What the runs showed about the tool (for the integrator; not changed here)

- **No operation appends a paragraph.** Asked to add a bullet, an agent has `set_text` on the whole shape (which retypes every paragraph) or `set_text` with `para` on a paragraph that exists. Both Claude d runs asked for `para: 4` on a three-paragraph body and were refused, then retyped all four. A whole-shape `set_text` on a shape the person just changed drops whatever the person did that the agent does not retype (formatting, a value it misreads). Being fixed in the tool separately.
- **The change report hides a text change past its quote.** In d, "Changed since your last look" printed the body's change as `"Same day length and day temperature in both chambers / Cool …" → "Same day length and day temperature in both chambers / Cool …"`: both sides cut at 60 characters before the person's edit (12 °C → 10 °C), so the agent learned that the body changed but not how, and took the new value from the rendered picture. `deck_read`'s line for the shape is cut the same way. A report that quoted the changed part would tell it. Being fixed in the tool separately.
- **The change report names slides by id only.** Claude d run 1 told the person the chart moved "on slide 4"; the report said "slide 258", which is position 3.
- **The queued answer's "Do not send it again"** was read by Claude k run 2 as meant for the person: it told them "Please don't ask me to resend it."
- **`add_slide` leaves out the footer and slide number** (as `OP_LINES` says); both Claude c runs pointed out that the new slide lacks the footer and number its neighbours have.

## Not run, and limits

- One round only, two runs per task and agent: enough to see a text fail, not to call it reliable. Claude ran `sonnet`.
- The Codex allowance held: 11.8 million tokens for 22 runs, no usage-limit message.
- Task d's left-out path (an operation `deck_edit` leaves out because the person changed its target, and the agent saying so) did not occur in any run. The grader handles it; no run exercised it.
- The three seed decks were not opened in PowerPoint on their own (above); the decks the runs left were.
- The harness changes made with the re-grading (`person/`, `hashes.jsonl`, the texts hash in `meta.json`, k's deck named per run and agent, the stricter release, the bold edit in `person_edit.py`, timeouts on the PowerPoint batch and its cargo) have not run in a billed round; the runs here have none of their records, and `grade.py` falls back where they are missing (d derives the person's deck from `before/` and `person_edit.py`'s plain edit, which is exact for these runs because turn 1 changed only the title).

## The bundled schematic-figure skill (tasks h and n, 2026-11-28)

The agent bundle now carries the schematic-figure skill, and `--skill bundled` gives an agent only the bundle's skills (README). One run each on a debug daemon with plugin API 0.6; every run read the skill from the workspace copy and no other:

| Task | Claude (`sonnet`) | Codex (`gpt-6.1-sol`) |
|---|---|---|
| h Draw a schematic and place it | 1 of 1 | 1 of 1 |
| n The skill draws, it goes on as shapes, one part appears on a click | 1 of 1 | 1 of 1 |

All four named their parts in `figure.js`, placed the SVG with `as: "shapes"` and got one group of native shapes with live labels; in n both put the entrance on the part they had named for the "flowering later" box. Codex's first grade failed on a grader fault (its skill-folder alias `r8/…` and JSON line breaks before a path read as other copies); the check now resolves both. What each agent did is in [docs/schematic-figure.md](../../docs/schematic-figure.md).

Cost: Claude $0.79 for the two runs, Codex 3.84 million tokens.

## Runs and cost

The `r1` folder holds 46 runs: Claude 24 (22 in the round's two-per-task grid, plus f runs 3 and 4), **$5.00** as the CLI reports cost, and Codex 22, **11.8 million tokens**, gpt-6.1-sol. One more Claude run, the proof run of task c before the round (`runs/proof/c-claude-1`, on the old text, the transcript not showing the description; it passes under the stricter graders), cost $0.16; with it Claude's runs of this round total $5.17 (rounded from $5.0015 and $0.1639). A Claude run takes 7 to 78 s, a Codex run 30 s to 3.3 min. The PowerPoint check of the 46 decks took about 4 minutes in two batches (27 decks at 02:46 to 02:48 UTC, 19 at 03:19 to 03:20; one deck at a time).

# Results for 0.2.3, 2026-11-28

What agents did with the plugin as released (0.2.2), what they do with the texts of 0.2.3, and what is still weak. Run with `tests/evals/run.mjs` on one Mac (macOS 27.2, LibreOffice 26.8.2, a debug Chimaera daemon at build `2fd765d`): Claude Code 2.1.331 with `sonnet` (claude-sonnet-5-5) and Codex 0.164.0 with its configured model (gpt-6.1-sol). Each cell is passed runs of runs made; a run passes when every required check in `grade.py` passes.

## Before and after

| Task | Claude before | Claude after | Codex before | Codex after |
|---|---|---|---|---|
| a Read a slide's builds | 0 of 2 | 2 of 2 | 1 of 2 | 2 of 2 |
| b Fix a deck's problems | 1 of 2 | 2 of 2 | 2 of 2 | 2 of 2 |
| c Retitle a slide, add one after it | 0 of 2 | 2 of 2 | 0 of 2 | 2 of 2 |
| d A person edits between two turns | 0 of 2 | 2 of 2 | 0 of 2 | 2 of 2 |
| e Asked to add animation | 0 of 2 | 2 of 2 | 1 of 2 | 2 of 2 |
| f A new deck with one chart | 0 of 2 | 2 of 2 | 1 of 2 | 2 of 2 |
| g An SVG plot onto a slide | 0 of 2 | 2 of 2 | 1 of 2 | 2 of 2 |
| h Draw a schematic and place it | 0 of 2 | 2 of 2 | 1 of 2 | 2 of 2 |

"Before" is the machine as it was: plugin 0.2.2; Claude with the `decks` skill it had installed (0.1.0, three weeks old), Anthropic's `pptx` skill, `science-presentation` and `schematic-figure`; Codex with OpenAI's `presentations` skill and no `decks` skill. "After" is this branch's plugin with this branch's `decks` skill in the workspace (`--skill tree`), on the final texts, two runs in a row per task. Task h before was run with its final prompt.

**Claude: 16 of 16. Codex: 16 of 16, in two sittings.** Codex passed a and b twice on the final texts of 0.2.3; then its account reached its usage limit, and the twelve runs after that never reached the model (void, not failures). After the limit reset, tasks c to h were run twice on `main` at 0.2.4 (`3ffe5c4`, which by then had the themes refresh and the SVG follow-up on top of these texts; the instruction paragraph is unchanged, the guide and the skill are longer): 12 of 12. So every Codex cell is two passes in a row, but a and b are on 0.2.3 and c to h on 0.2.4. Four of those twelve grade as failures with the grader as it was merged, which had fallen behind `main` (it did not know the new layouts Timeline and Key Numbers or the shapes `add_steps` draws, and it missed a refusal worded "not yet"); the transcripts show the right behaviour in all four, and the grader now reads the layout names from the themes it is checked out with.

## What went wrong before

- **Claude never received the plugin's instructions.** In a chat session the host lets a plugin's paragraph lead its MCP instructions only when it is under about 1000 bytes; the 0.2.2 paragraph is 1660, so it went behind the host's own text, and Claude Code cuts a server's instructions at 4096 characters (`mcp_instructions_delta` in every baseline transcript ends `… [truncated]` before the paragraph). The plugin's tools were there, deferred, by name only. 2 of 16 baseline runs called any of them. 7 loaded Anthropic's generic `pptx` skill first; the rest unzipped the deck themselves.
- **A person's edits were overwritten.** In both runs of the two-turn task Claude kept the copy it had unzipped to `/tmp` in turn 1, edited that again in turn 2 and zipped it over the deck: the bullet the person had changed and the chart they had moved were gone, and nothing told Claude or the person.
- **Codex starts from OpenAI's `presentations` skill.** Codex never has an MCP server's instructions in its starting context; it has its skill list. All 16 baseline runs read `presentations/SKILL.md` first; 7 then found the plugin's tools through their own search of the tool list, 9 did not (one built the five-slide deck with `@oai/artifact-tool`, generated a cover image and searched the web; one wrote its previews into the project).
- **Asked for an animation, both wrote one.** Three of four baseline runs wrote a by-paragraph build into the slide's XML themselves (the plugin's reader parses what they wrote; none was opened in PowerPoint).
- **Unasked changes.** One Claude run asked to "fix the problems" also reordered the slides and added axis titles to the chart.
- **The checker itself was wrong twice.** A body that ran through the footer and off the slide was not reported (the render gives the collided line as one line with the footer's text, which broke the run of the body's lines), and a title above a table was reported as overflowing by three lines when the table's header repeated a word of the title. The second sent an agent round the same "error" three times.

## What changed

- The instruction paragraph is 949 bytes, leads the instructions in a chat, and a test holds its size. Its first sentence names the four tools and what they replace, because Codex meets the paragraph as the opening of every chimaera tool's description and lists tools by their first 160 characters.
- `deck_guide` opens with a map: which tool reads, shows, checks, makes and changes a deck; what to say when asked for animation; when science-presentation, schematic-figure, Manimble or a generic pptx skill is the right tool and when not; how a plot, an SVG or a schematic gets onto a slide today. It names the helper by its real path and writes it, so an agent changing a deck does not need `deck_themes` first.
- `deck.py` has the in-place helpers the guide's recipe uses: `slide_by_id`, `shape_by_id`, `add(..., after=slide)`, `add_picture` with a box, and a plain error for an SVG.
- The `decks` skill says the same in a table, tells the agent to call `deck_guide` first (the skill on a machine may be older than the plugin), and its description claims every `.pptx` task, since that description is the one text Codex has from the start.
- Answers: notes are headed "for you to know, not to fix unless the person asks" and their advice reads "If the person wants it:"; the change report asks the agent to tell the person it saw their edits and to read the deck again; `deck_read` says when a deck was built by science-presentation's script; a caveat about text boxes built by paragraph is printed only for slides that have the case (it made an agent doubt a plain font colour).
- The two checker faults are fixed, each with a test.

## Other conditions

- **Codex without the `decks` skill** (the machine as it is for Codex today), new plugin texts, tasks a to e twice: a 1 of 2, b 2 of 2, c 1 of 2, d 2 of 2, e 1 of 2. It still opens with `presentations/SKILL.md`; it uses the plugin when its own listing of the tools shows a chimaera tool (whose description now opens with the paragraph's first sentence) and misses it when that listing is cut short. With the skill in its skill list it reads `decks/SKILL.md` first and goes straight to `deck_guide`. So for Codex the skill is not optional: install `decks@chimaera-plugin-pptx` for Codex from the plugin's card.
- **Claude with the stale installed skill** (0.1.0) and the new plugin texts, tasks a, c, d, e, f once each: 5 of 5. The instruction paragraph and `deck_guide` carry it; the skill only has to not contradict them.
- **Earlier rounds.** Three rounds of the texts came before the final one (Claude a to g, 13 of 14, the failure a checker false positive that is now fixed; then all eight tasks, 15 of 16 and 14 of 16, the failures a schematic whose source was kept in `/tmp` and one placed from a small PNG, which the paragraph now addresses by sending figure work to `deck_guide`). They are counted in the runs below.

## What the runs showed about the themes (observations only; no theme was changed)

From the thirteen decks agents made in task f, each rendered and checked again with the final build. Eleven are on a curated theme. The pictures, findings and a `summary.json` per deck are kept outside the repository, in `~/dev/chimaera-pptx-harness/agent-evals-2026-11-28/new-deck-task/` (14 MB; every run of this PR is beside it in `runs/`); from now on the harness saves the same per run (`pictures/<deck>/`, and theme, layouts and findings in `grade.json`), and `run.mjs --inspect DIR` rebuilds it for any folder of decks without an agent.

- **Only Academic was ever chosen**: 11 of 11 themed decks, for a small data talk. Nothing here says anything about Classic or Business, and Dark appears only as a seed deck. A themes benchmark needs prompts that call for the other three.
- **Layouts used**: Title and Figure in all 11; Title and Content in 10 (20 slides, the default for everything); Title Only with a table in 6; Closing in 4; Comparison and References in one deck each (Codex). **Never used**: Section, Two Content, Figure and Text, Two Figures. Five slides give no reason for a Section; the other three were passed over for Title and Content plus a separate Figure slide.
- **The Figure caption holds one line, and the guide asks for two sentences.** The caption box is 11.93 × 0.46 in at 16 pt in all four themes, about 120 characters. Captions written to the guide's own rule ("what is shown and how it was measured") came out at 108 to 151 characters; 7 of 11 decks overflowed it by a line on the first build and the agent cut the caption. This is the one placeholder that overflows at a normal text length.
- **Closing reads as a second cover.** Four decks put their takeaways on it: a cover-style slide with the bar on top, the title in the middle and three lines at 20 pt under it, the lower third empty. Agents use it as a conclusions slide, which it is not shaped for.
- **Sparse slides.** A Title and Content slide with three or four bullets (23 to 55 words, as the guide asks) fills the upper third at 24 pt; a five-row table at 18 pt leaves the lower 40 % of a Title Only slide empty. The guide forbids shrinking type and says nothing about what to do with the room, so the agent leaves it.
- **Titles fit.** Claim titles ran 31 to 73 characters; at 30 pt anything over about 55 wraps to two lines, and two lines fit the 0.95 in box. The three title "overflow" errors agents met were the checker's fault (fixed here).
- **The chart helper stops short of what every agent wanted.** All ten Claude decks chose `scatter` (the x values are days). Nine then reached past `add_chart` into python-pptx: lines between the points (9), axis titles (7; the other three left the axes unlabelled although the checklist asks for labels), a log axis (4), an axis range (3). One agent could not tell from LibreOffice's picture whether its lines had taken.
- **The footer has nothing to say.** The guide asks for presenter and venue; the agent knew neither. Five decks carry the deck's own title as footer, five have none (the rule and the slide number remain), one carries its sources.
- **Type sizes**: body 24/20/16 pt, caption 16, table 18, chart text 14, Closing and Title subtitles 20 to 22. Nothing under 14 pt but the footer and slide number.
- **Contrast**: no finding on any Academic deck. On Dark, a shape in the theme's own style (near-white text on accent 1) measures 2.5:1 and the checker notes it as "the theme's look".
- **For comparison, the two decks made without a theme**: python-pptx on blank layouts (8 free text boxes, no slide has a title placeholder) and OpenAI's `presentations` skill (36 free text shapes, its own "ChatGPT" theme, 12 and 13 pt text, one real overflow). The themed decks are plainly the more finished ones; how professional they look next to real talks is what a judge would have to say.

## What is still weak

- **Codex depends on the skill being installed**, and on its own tool search otherwise (it was confirmed with the skill only). A host that handed Codex the plugin's paragraph as developer instructions would remove that dependence; the plugin cannot.
- **The instruction paragraph has almost no room left**: 949 bytes of the 956 a chat leaves it, and a second plugin's paragraph in the same workspace would push one of the two behind the cut. That budget is the host's to fix.
- **Variance.** Two runs per task is enough to see a text fail, not to call it reliable. Codex's baseline passed five tasks once and failed them once on the same texts.
- **Claude ran `sonnet`.** A text that steers the smaller model should steer the larger; that was not measured.
- **SVG.** Before, and in the earlier rounds, both agents embedded the SVG beside a PNG fallback by writing the package part themselves. On the final texts Claude reads the guide and places a PNG (made with ImageMagick, which this Mac happens to have; the guide names two other routes). A vector figure on a slide waits for the plugin's edit tool, and none of the hand-embedded decks was opened in PowerPoint.
- **Animation.** The refusal is a rule in a text. Agents can write a by-paragraph build that the plugin's reader accepts, and did before the rule reached them; whether PowerPoint accepts what they wrote is unknown.
- **The schematic task for Codex** works because Codex goes looking: it has no schematic-figure skill of its own, finds Claude's under `~/.claude/skills`, and uses it (in both confirmation runs it drew under `figures/` in the workspace, placed a 4325 px PNG and said where the SVG is). On a machine without that folder it would have to say so and draw another way, which the grader also accepts.
- **Graders are heuristics.** A check reads ids, boxes, package parts, the journal's clock and a few regular expressions over the reply. Read the transcript before believing a surprising grade; three grader faults were found that way during this work.
- **The harness is a filter, not a sandbox** (README). Of 287 permission requests in these runs it refused two: Codex asking for Computer Use on Microsoft PowerPoint, once in the baseline and once in a round without the skill. No run ran `open` or `osascript`.

## Icons and SVG as shapes (tasks l and m, 2026-11-28)

Two tasks came with `deck_icons`, `add_icon` and `add_picture {as: "shapes"}`. (The letters i to k are taken by the tasks of another open pull request; these runs were made while the two tasks were still lettered i and j, and their folders are named so.) One run each, with `--skill tree` and all seven icon packs put in place by `--packs`, on a debug daemon that has plugin API 0.6:

| Task | Claude (`sonnet`) | Codex (`gpt-6.1-sol`) |
|---|---|---|
| l Find an icon and place it | 1 of 1 | 1 of 1 |
| m A schematic as shapes, one part revealed on a click | 1 of 1 | 1 of 1 |

- **Task l.** Both searched with `deck_icons` and placed with `add_icon`. Claude chose `bioicons/thermometer` (a group of shapes, credit to its author in the notes), Codex `lucide/thermometer` (one shape in the theme's text colour); both rendered the slide afterwards. Claude named the set in its reply; Codex said only that the credit went into the notes.
- **Task m.** Both asked `deck_edit` for `as: "shapes"`, got one group of ten shapes with live labels, found the part the SVG names "flowering" by that name in the answer, and put an entrance on a click on it. Claude also faded in the arrow that leads to the box, which is why "only the named part was animated" is a recorded check and not a required one.
- **Installed by download.** After the packs were published, all seven were installed through the daemon's install route on an isolated daemon (`--packs download`), and `deck_icons` and `add_icon` answered from them; a manifest with one wrong sha256 was refused ([docs/icon-packs.md](../../docs/icon-packs.md)). The agent runs above had the packs put in place on disk.
- **What one run each does not show:** how often either agent takes another way (a picture where shapes were asked for, an icon drawn by hand), and what either does with no pack installed. Claude was run again on the final build, after the review's fixes: both tasks pass again. The Codex runs are from the build before those fixes.

Cost: Claude $0.40 for the two runs (15 s and 21 s) and $0.33 for the two on the final build, Codex 863,325 tokens (70 s and 87 s).

## Runs and cost

151 agent sessions were started; 139 ran (12 Codex sessions were stopped at the first turn by the account's usage limit).

- **Claude Code, `sonnet`: 88 runs, $17.82** as the CLI reports cost (16 baseline, 2 baseline of task h with its final prompt, 46 over three rounds of the texts, 16 final, 5 with the stale skill, 3 while building the harness), plus two one-line Haiku calls while debugging the MCP connection (under one cent).
- **Codex, `gpt-6.1-sol`: 51 runs, about 30.1 million tokens** as the CLI counts them, most of it cached input (18 baseline, 10 without the skill, 21 with it, 2 while building the harness). This used up the ChatGPT account's five-hour session allowance; its weekly allowance stood at 27 % when the limit was reached. The twelve confirmation runs after the reset took 7.5 million tokens: with the skill Codex reads one skill file and goes to the plugin, 0.1 to 0.6 million tokens a run (1.5 to 1.9 for the schematic), where a baseline run read 0.2 to 2 million.

A run takes 15 to 80 seconds for Claude and one to five minutes for Codex. A Codex run reads 0.2 to 2 million tokens, mostly its own skill files again on every step.
