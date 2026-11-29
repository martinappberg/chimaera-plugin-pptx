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
