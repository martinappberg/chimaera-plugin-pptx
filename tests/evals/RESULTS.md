# Results, 2026-11-28

What agents did with the plugin as released (0.2.2), what they do with the texts of 0.2.3, and what is still weak. Run with `tests/evals/run.mjs` on one Mac (macOS 27.2, LibreOffice 26.8.2, a debug Chimaera daemon at build `2fd765d`): Claude Code 2.1.331 with `sonnet` (claude-sonnet-5-5) and Codex 0.164.0 with its configured model (gpt-6.1-sol). Each cell is passed runs of runs made; a run passes when every required check in `grade.py` passes.

## Before and after

| Task | Claude before | Claude after | Codex before | Codex after |
|---|---|---|---|---|
RESULTS_TABLE

"Before" is the machine as it was: plugin 0.2.2; Claude with the `decks` skill it had installed (0.1.0, three weeks old), Anthropic's `pptx` skill, `science-presentation` and `schematic-figure`; Codex with OpenAI's `presentations` skill and no `decks` skill. "After" is this branch's plugin with this branch's `decks` skill in the workspace (`--skill tree`), on the final texts, two runs in a row per task and agent. Task h before was run with its final prompt.

## What went wrong before

- **Claude never received the plugin's instructions.** In a chat session the host lets a plugin's paragraph lead its MCP instructions only when it is under about 1000 bytes; the 0.2.2 paragraph is 1660, so it went behind the host's own text, and Claude Code cuts a server's instructions at 4096 characters (`mcp_instructions_delta` in every baseline transcript ends `… [truncated]` before the paragraph). The plugin's tools were there, deferred, by name only. 2 of 16 baseline runs called any of them. 7 loaded Anthropic's generic `pptx` skill first; the rest unzipped the deck themselves.
- **A person's edits were overwritten.** In both runs of the two-turn task Claude kept the copy it had unzipped to `/tmp` in turn 1, edited that again in turn 2 and zipped it over the deck: the bullet the person had changed and the chart they had moved were gone, and nothing told Claude or the person.
- **Codex starts from OpenAI's `presentations` skill.** Codex never has an MCP server's instructions in its starting context; it has its skill list. All 16 baseline runs read `presentations/SKILL.md` first; 7 then found the plugin's tools through their own search of the tool list, 9 did not (one built the five-slide deck with `@oai/artifact-tool`, generated a cover image and searched the web; one wrote its previews into the project).
- **Asked for an animation, both wrote one.** Three of four baseline runs wrote a by-paragraph build into the slide's XML themselves (the plugin's reader parses what they wrote; none was opened in PowerPoint).
- **Unasked changes.** One Claude run asked to "fix the problems" also reordered the slides and added axis titles to the chart.
- **The checker itself was wrong twice.** A body that ran through the footer and off the slide was not reported (the render gives the collided line as one line with the footer's text, which broke the run of the body's lines), and a title above a table was reported as overflowing by three lines when the table's header repeated a word of the title. The second sent an agent round the same "error" three times.

## What changed

- The instruction paragraph is 909 bytes, leads the instructions in a chat, and a test holds its size. Its first sentence names the four tools and what they replace, because Codex meets the paragraph as the opening of every chimaera tool's description and lists tools by their first 160 characters.
- `deck_guide` opens with a map: which tool reads, shows, checks, makes and changes a deck; what to say when asked for animation; when science-presentation, schematic-figure, Manimble or a generic pptx skill is the right tool and when not; how a plot, an SVG or a schematic gets onto a slide today. It names the helper by its real path and writes it, so an agent changing a deck does not need `deck_themes` first.
- `deck.py` has the in-place helpers the guide's recipe uses: `slide_by_id`, `shape_by_id`, `add(..., after=slide)`, `add_picture` with a box, and a plain error for an SVG.
- The `decks` skill says the same in a table, tells the agent to call `deck_guide` first (the skill on a machine may be older than the plugin), and its description claims every `.pptx` task, since that description is the one text Codex has from the start.
- Answers: notes are headed "for you to know, not to fix unless the person asks" and their advice reads "If the person wants it:"; the change report asks the agent to tell the person it saw their edits and to read the deck again; `deck_read` says when a deck was built by science-presentation's script; a caveat about text boxes built by paragraph is printed only for slides that have the case (it made an agent doubt a plain font colour).
- The two checker faults are fixed, each with a test.

## Other conditions

OTHER_CONDITIONS

## What is still weak

STILL_WEAK

## Runs and cost

RUNS_COST
