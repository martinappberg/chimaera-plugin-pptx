# Results, 2026-11-28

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
- **What one run each does not show:** how often either agent takes another way (a picture where shapes were asked for, an icon drawn by hand), and what either does with no pack installed. Claude was run again on the final build, after the review's fixes: both tasks pass again. The Codex runs are from the build before those fixes.

Cost: Claude $0.40 for the two runs (15 s and 21 s) and $0.33 for the two on the final build, Codex 863,325 tokens (70 s and 87 s).

## Runs and cost

151 agent sessions were started; 139 ran (12 Codex sessions were stopped at the first turn by the account's usage limit).

- **Claude Code, `sonnet`: 88 runs, $17.82** as the CLI reports cost (16 baseline, 2 baseline of task h with its final prompt, 46 over three rounds of the texts, 16 final, 5 with the stale skill, 3 while building the harness), plus two one-line Haiku calls while debugging the MCP connection (under one cent).
- **Codex, `gpt-6.1-sol`: 51 runs, about 30.1 million tokens** as the CLI counts them, most of it cached input (18 baseline, 10 without the skill, 21 with it, 2 while building the harness). This used up the ChatGPT account's five-hour session allowance; its weekly allowance stood at 27 % when the limit was reached. The twelve confirmation runs after the reset took 7.5 million tokens: with the skill Codex reads one skill file and goes to the plugin, 0.1 to 0.6 million tokens a run (1.5 to 1.9 for the schematic), where a baseline run read 0.2 to 2 million.

A run takes 15 to 80 seconds for Claude and one to five minutes for Codex. A Codex run reads 0.2 to 2 million tokens, mostly its own skill files again on every step.
