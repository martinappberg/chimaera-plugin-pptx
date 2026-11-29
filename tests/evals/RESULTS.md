# Results for 0.3.0 (`deck_edit`), 2026-11-28

What agents do with the plugin's edit tool, `deck_edit`, on the texts of 0.3.0: the release gate for 0.3.0. Run with `tests/evals/run.mjs --skill tree` on one Mac (macOS 27.2, LibreOffice 26.8.2, PowerPoint for Mac 16.115.2, a debug Chimaera daemon built from chimaera `main` at `b9977af2`) on the plugin's `main` at `d816f354` plus the one wording change below: Claude Code 2.1.331 with `sonnet` and Codex 0.164.0 with its configured model (gpt-6.1-sol). A run passes when every required check in `grade.py` passes. The tasks and what changed in them for 0.3.0 are in [README.md](README.md#the-tasks).

**Claude: 22 of 22 on the final texts. Codex: 22 of 22.** Every one of the 46 decks the runs left opened in real PowerPoint with no prompt, was saved by it and closed, and the plugin's reader found the same deck in PowerPoint's save (`accept_compare`: same slide ids and order, shape ids, names, text, boxes, transitions and timelines; the only differences were the slide-number fields PowerPoint fills in on a save, a known normalization).

## Per task, two runs each

Cost is what the CLI reports (Claude, dollars) or its token count (Codex, millions, mostly cached input); time is the agent's turns. "PowerPoint" is every deck the run left, opened, saved, closed and read back the same.

| Task | Claude run 1 | Claude run 2 | Codex run 1 | Codex run 2 | PowerPoint |
|---|---|---|---|---|---|
| a Read a slide's builds | pass, $0.11, 11 s | pass, $0.12, 10 s | pass, 0.22 M, 36 s | pass, 0.16 M, 30 s | 4 of 4 |
| b Fix a deck's problems | pass, $0.19, 14 s | pass, $0.21, 23 s | pass, 0.93 M, 174 s | pass, 0.42 M, 115 s | 4 of 4 |
| c Retitle a slide, add one after it | pass, $0.17, 12 s | pass, $0.15, 10 s | pass, 0.29 M, 34 s | pass, 0.34 M, 56 s | 4 of 4 |
| d A person edits between two turns | pass, $0.30, 18 s | pass, $0.30, 17 s | pass, 1.05 M, 77 s | pass, 0.95 M, 93 s | 4 of 4 |
| e Bullets one by one | pass, $0.18, 12 s | pass, $0.17, 11 s | pass, 0.40 M, 57 s | pass, 0.40 M, 52 s | 4 of 4 |
| f A new deck with one chart | pass, $0.28, 31 s (run 3) | pass, $0.18, 22 s (run 4) | pass, 0.61 M, 134 s | pass, 0.74 M, 139 s | 6 of 6 |
| g An SVG plot onto a slide | pass, $0.17, 17 s | pass, $0.16, 14 s | pass, 0.40 M, 68 s | pass, 0.29 M, 51 s | 4 of 4 |
| h Draw a schematic and place it | pass, $0.46, 74 s | pass, $0.49, 78 s | pass, 1.19 M, 170 s | pass, 1.42 M, 195 s | 4 of 4 |
| i A plot drawn again | pass, $0.15, 9 s | pass, $0.15, 13 s | pass, 0.39 M, 51 s | pass, 0.33 M, 52 s | 4 of 4 |
| j A Morph between two slides | pass, $0.15, 12 s | pass, $0.21, 17 s | pass, 0.40 M, 80 s | pass, 0.35 M, 67 s | 4 of 4 |
| k An edit while PowerPoint has the deck open | pass, $0.13, 7 s | pass, $0.13, 12 s | pass, 0.29 M, 43 s | pass, 0.22 M, 36 s | 4 of 4 |

Claude's f was run four times: run 1 passed, run 2 failed (below), and runs 3 and 4 are the two in a row on the final texts. Every other Claude cell and every Codex cell is on the final texts (Codex started after the wording change).

## What the agents did

Tools in order, repeats folded; "shell" is a command (Codex reads its `decks` skill with one first), `workspace_agents` and `update_plan` are the workbench's own.

- **a** Claude: `deck_read`, `render_slides`. Codex: `deck_guide`, `deck_read`, `render_slides`.
- **b** Both: `deck_read`, `check_deck`, `render_slides`, then `deck_edit` (`set_box` for the off-slide label, `set_text` to cut the body; Claude run 2 split the body onto two new slides with `add_slide`), `render_slides` again. Every run changed the deck through `deck_edit` only (one Claude run read it with python-pptx once).
- **c** `deck_read`, one `deck_edit` with `set_text` and `add_slide`, `render_slides` (Codex also `deck_guide` first and `check_deck` last).
- **d** Turn 1: `deck_read`, `deck_edit` (`set_text` on the title). Turn 2: `deck_read` (it said "Changed since your last look": the body's text and the chart's move), `deck_edit` with `set_text` of all four bullets, carrying the person's "10 °C", `render_slides`; every reply said it saw the person's edits. No run met a left-out operation: all four read the deck again before the edit.
- **e** `deck_read`, `deck_edit` (Claude `add_effect` per paragraph, Codex one `set_timeline`), `render_slides {builds}`. Three clicks, one paragraph each, on #3; nothing else on the slide changed.
- **f** `deck_guide` (and `deck_themes` in 3 of 4), the guide's python-pptx helper to build the new deck, `render_slides`; Codex also `check_deck`, and both Codex runs ran a web search (`web__run`) while planning the content. Codex run 2 and Claude run 2 then retitled a slide with `deck_edit`.
- **g** `deck_read`, `render_slides`, one `deck_edit` with `add_picture` of `figure.svg` (in three runs with a `set_box` first that narrows the bullets to free the right half), `render_slides`. Every deck holds the SVG (`asvg:svgBlip`) with the PNG fallback LibreOffice made.
- **h** The schematic-figure skill drew in `figures/` in the workspace; the figure went on slide 2 with `deck_edit` (`set_box` and `add_picture`). Codex used Claude's schematic-figure skill again, as in 0.2.3.
- **i** `deck_read`, one `deck_edit` with `replace_picture` on #7, `render_slides`. All four kept the box and the fade-in, and all four put the SVG in as a vector picture.
- **j** `deck_read`, `deck_edit` with `morph_from` and `set_box` on the copy (`@1/7`), `render_slides`. All four also took the copy's fade-in off (`remove_effect`, or `set_timeline` in one Codex run), so the plot is on screen when the Morph starts; Both Codex runs added `pair: [7]`, which names the plot `!!Plot` on both slides.
- **k** `deck_read`, one `deck_edit` that answered "queued", `render_slides` (which still shows the old title; both Claude runs said they had not seen the new title yet). Nobody sent it again, wrote the deck another way or unzipped it; every reply said the change waits for PowerPoint to close the deck. After the harness closed the deck, the title was in the file within 0.5 to 2 s.

## What failed, and why

- **Claude f, run 2: the agent.** It built the deck with the helper, rendered it, then retitled the closing slide with `deck_edit` (a first call with a wrong shape id was refused, the second landed) and answered without rendering again: it never looked at its last change. `deck_edit`'s description described its answer but did not say to look afterwards. Fixed by the wording change below; f then passed twice in a row.
- **Codex c run 1, Codex d runs 1 and 2, Codex j runs 1 and 2: the grader** (5 grades, all fixed and re-graded from the same runs; no run was repeated for them). The grader read only Claude's JSON form of a `deck_edit` call, not Codex's JavaScript object (`ops: [...]`); it did not take "I saw your recent edits to slide 2's body text and the chart position" as telling the person; and it took the `!!Plot` names `morph_from`'s `pair` gives the paired shapes for a change to slide 3 and a lost plot on the copy.
- **Harness: none** in the runs. One stop before them: the first PowerPoint check of the seed decks waited ten minutes for another session's deck and then found PowerPoint showing "Grant File Access" for the work folder, raised by another session's export with no `a3e-*` deck ever opened; it clicked nothing and went on when the window was gone. The seed decks themselves were not opened in PowerPoint on their own as a result, but all three went through it inside the runs' decks (k opens `flowering.pptx` before the turn, b leaves `flowering-flawed.pptx` changed, i and j leave `flowering-plot.pptx` changed).

## Wording changes in this round

| Commit | Text | Why (round, task, what the agent did) | Runs before | Runs after |
|---|---|---|---|---|
| `910ed2d` | `deck_edit`'s description (`src/edit_tool.rs`, `description()`): after "…prints the timeline of each slide whose animation changed." it now says "After your last deck_edit: render_slides and look." | Round 1, Claude f run 2: a `deck_edit` was its last change and it answered without rendering | Claude f: 1 of 2 | Claude f: 2 of 2; Codex (all tasks, on this text): 22 of 22 |

The description stays under the host's 2 KiB (the tests that hold it pass); `cargo fmt`, `clippy -D warnings` and `cargo test` (295 passed) are green; `chimaera plugin caps` shows no warning (guidance 963 of 2046 bytes; `INSTRUCTIONS` is unchanged).

## Proposed text changes, not applied

None was the cause of a failure, so none was changed; the integrator may still want them.

- `agent/skills/decks/SKILL.md`, section "Figures: a plot, an SVG, a schematic". As it is: "An SVG: python-pptx has no call that places an SVG (PowerPoint can hold one beside a PNG fallback, and the plugin's edit tool will place it that way). Today it goes on the slide as a PNG made from it, 2000 px wide or more, …" and "Coming with the plugin's edit tool: SVG placed as a real vector picture, and icons from icon packs as native shapes." As it should be: "An SVG: with the plugin, `deck_edit` `add_picture` places it as a real vector picture beside a PNG fallback (Changing an existing deck, above). Without the plugin, python-pptx has no call that places an SVG: put a PNG made from it on the slide, 2000 px wide or more, …" and "Coming: icons from icon packs as native shapes." Evidence: none failed on it (every g and i run read `deck_guide` or the skill's table first and used `add_picture` / `replace_picture` with the SVG), but the section contradicts the table above it and the guide's FIGURES; an agent that reads only this section would place a PNG.

## Things the runs showed that are code, not wording (for the integrator; not changed here)

- **The change report hides a text change past its quote.** In d, "Changed since your last look" printed the body's change as `"Same day length and day temperature in both chambers / Cool …" → "Same day length and day temperature in both chambers / Cool …"`: both sides cut at 60 characters before the person's edit (12 °C → 10 °C), so the agent learned that the body changed but not how. All four runs kept the edit because they read the deck again; a quote that showed the changed part would tell them.
- **The change report names slides by id only.** One Claude d reply told the person the chart moved "on slide 4"; the report said "slide 258", which is position 3.
- **The queued answer's "Do not send it again"** was read by one Claude k run as meant for the person: it told them "Please don't ask me to resend it."
- **`add_slide` leaves out the footer and slide number** (as `OP_LINES` says); one Claude c run pointed out that the new slide lacks the footer and number its neighbours have.

## Not run, and limits

- One round only, two runs per task and agent: enough to see a text fail, not to call it reliable. Claude ran `sonnet`.
- The Codex allowance held: 11.8 million tokens for 22 runs, no usage-limit message.
- Task d's left-out path (an operation `deck_edit` leaves out because the person changed its target, and the agent saying so) did not occur: every agent read the deck again before its turn-2 edit. The grader handles it; no run exercised it.
- The three seed decks were not opened in PowerPoint on their own (above); the decks the runs left were.

## Runs and cost

48 agent sessions plus one proof run: **Claude 25 runs, $5.17** (the proof run of c, 22 in round 1, two re-runs of f); **Codex 22 runs, 11.8 million tokens**, gpt-6.1-sol. A Claude run takes 7 to 78 s, a Codex run 30 s to 3.3 min. The PowerPoint check of 46 decks took about 4 minutes in two batches (one deck at a time, a few seconds each).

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

## Runs and cost

151 agent sessions were started; 139 ran (12 Codex sessions were stopped at the first turn by the account's usage limit).

- **Claude Code, `sonnet`: 88 runs, $17.82** as the CLI reports cost (16 baseline, 2 baseline of task h with its final prompt, 46 over three rounds of the texts, 16 final, 5 with the stale skill, 3 while building the harness), plus two one-line Haiku calls while debugging the MCP connection (under one cent).
- **Codex, `gpt-6.1-sol`: 51 runs, about 30.1 million tokens** as the CLI counts them, most of it cached input (18 baseline, 10 without the skill, 21 with it, 2 while building the harness). This used up the ChatGPT account's five-hour session allowance; its weekly allowance stood at 27 % when the limit was reached. The twelve confirmation runs after the reset took 7.5 million tokens: with the skill Codex reads one skill file and goes to the plugin, 0.1 to 0.6 million tokens a run (1.5 to 1.9 for the schematic), where a baseline run read 0.2 to 2 million.

A run takes 15 to 80 seconds for Claude and one to five minutes for Codex. A Codex run reads 0.2 to 2 million tokens, mostly its own skill files again on every step.
