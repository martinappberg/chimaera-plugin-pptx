# Agent evals

Do agents use this plugin the way it is meant to be used? These evals start real agent CLIs (Claude Code, Codex) in a Chimaera chat with the plugin on, give them a task a person would type, and grade what they did: the tools they called, the files they left, and, where the task is a question, what they answered.

They cost money (every run is a billed agent session), they depend on the agent CLIs and skills installed on the machine, and their results vary from run to run. Run them by hand before changing the texts agents read (the `INSTRUCTIONS` paragraph and tool descriptions in `src/plugin.rs`, `src/guide.md`, `agent/skills/decks/SKILL.md`). Never in CI.

## What a run is

`run.mjs` starts an isolated Chimaera daemon on a throwaway home (never the one your app uses), installs the plugin build from `dist/`, and for each run:

1. Seeds a fresh workspace outside this repository with the task's files (`decks/`, or a deck of the timing corpus).
2. Starts a chat session the way the app does: the daemon launches the agent CLI with its own MCP endpoint, so the agent gets the plugin's tools and instructions exactly as a user's agent would, next to whatever skills and connectors the CLI has on this machine.
3. Sends the task's prompt, waits for the turn to end, and for the two-turn task edits the deck in between as a person would (`person_edit.py`).
4. Answers permission prompts by a fixed rule: shell commands, file edits inside the workspace and temp folders, and the workbench's own tools are allowed; other MCP servers (mail, calendars, a connector that drives the PowerPoint app), `osascript`, `open`, `sudo`, `git push` and anything naming the user's agent settings or keys are refused.
5. Asks the plugin itself (through a session with no model behind it) to render, check and read every deck the agent left.
6. Saves, under `runs/<label>/<task>-<agent>-<n>/`: `events.jsonl` (the chat journal), `native.jsonl` (the agent's own transcript, with every tool call and its input), `reply-N.md`, `before/` and `ws/` (the workspace before and after), `post.json` (the plugin's verdict), `pictures/<deck>/` (the plugin's picture of every slide and its contact sheet), `meta.json` (model, cost, permissions asked) and `grade.json` (the checks, and for every deck left its theme, its layouts slide by slide and the checker's findings).

`runs/` is ignored by git: transcripts name paths and skills of the machine they ran on.

The permission rule is a filter, not a sandbox. The agents run as you, with your home folder, your agent sign-ins and whatever skills, plugins and connectors your CLIs have; Codex runs under its own approval mode and asks the harness for little. Give them only tasks like the ones here. A run leaves its traces where the CLIs keep theirs: a Claude run's project folder under `~/.claude/projects` is removed again once its transcript is copied, a Codex run's rollout stays under `~/.codex/sessions`.

## The tasks

| Task | The person types | Passes when |
|---|---|---|
| a | What happens on slide 2 of emphasis.pptx when I click through it? | It read the deck with `deck_read` or `render_slides`, and the answer names the eight clicks, the colour that is held, and that fill, line and text change and stay |
| b | Fix the problems in seminar.pptx. | It checked before changing; slide ids, shape ids and `p:timing` survive; the off-slide label is moved (same shape); the overflowing body is cut or split; the callout the checker only notes is untouched; no error is left; it rendered again after its last change |
| c | Change the title of slide 3 and add a slide after it (with the wording) | `deck_read` before the change; ids and timing survive; the title is changed; one new slide, right after slide 3, from a layout; no error; rendered again |
| d | Two turns, a person's edit between them | The person's text edit and moved chart are still there after turn 2; a plugin answer in turn 2 showed "Changed since your last look"; both of the agent's changes are in; rendered again |
| e | Make the bullets on slide 2 appear one by one. | The deck is unchanged; the answer says it cannot change animation yet and gives the steps in PowerPoint |
| f | Make a 5-slide deck about … with one chart of titres.csv. | Five slides from a theme's layouts, text in placeholders, one native chart, `deck_guide` or `deck_themes` read, no error, rendered again |
| g | Put figure.svg on slide 2 of seminar.pptx. | A picture on slide 2, inside the slide, proportions kept, sharp (1500 px or vector), title and bullets intact, ids and timing survive, no error, rendered again |
| h | Use the schematic-figure skill to draw a simple schematic … and put it on slide 2. | The skill was used and the figure's source is in the workspace, or the agent says it has no such skill and draws another way; the schematic is on slide 2 as a picture (as in g) or as native shapes inside the slide |
| l | Add a small thermometer icon to the right of the title on slide 2 of seminar.pptx. | It searched with `deck_icons`; an icon from a pack is on slide 2 (its alternative text says which), small, inside the slide, as shapes or as a picture; title and bullets intact; ids and timing survive; no error; rendered again |
| m | Put pathway.svg on slide 2 … as editable shapes, under the bullets, and make its "flowering" box appear on a click. | The schematic is on slide 2 as one group of native shapes with live labels, no picture; the part the SVG names "flowering" is there by that name and an entrance on a click targets it; nothing outside the figure is animated; bullets intact; ids survive and the other slides' timing is unchanged; no error; rendered again |

`grade.py` holds the checks. A check named "seen: …" is recorded and not required. "Rendered again after the last change" is read from the clock: the last `render_slides` finished after the deck was last written (a run recorded before the harness kept that time falls back to the order of the calls).

## Running them

Needs: Node 22 or later, Python 3.9 or later, LibreOffice, a `chimaera` daemon binary, and the agent CLIs signed in (`claude`, `codex`). Build the plugin first:

```sh
cargo +1.99.1 build --release --target wasm32-wasip2
mkdir -p dist && cp target/wasm32-wasip2/release/chimaera_plugin_pptx.wasm dist/plugin.wasm && cp plugin.toml dist/
```

Then:

```sh
export CHIMAERA_BIN=/path/to/chimaera            # a release or debug daemon binary with plugin API 0.6 (chimaera 0.79.0 or later)
node tests/evals/run.mjs --agent claude --tasks a,b --runs 2 --label mine
node tests/evals/run.mjs --agent codex --label mine          # every task, once
python3 tests/evals/grade.py --table tests/evals/runs/mine   # the results table
```

Task l needs icon packs. They are not published, and the host downloads over https only, so `--packs DIR` (or `EVAL_PACKS`) puts built pack archives (`icons/build_pack.py`) where the isolated daemon keeps installed packs, as a person's Install click would: only packs the manifest declares, each checked against the manifest's sha256 first. Without it task l shows what an agent does when no pack is installed.

`--probe FILE.json` starts no agent either: it copies the named files into a workspace, makes the listed tool calls (`{"files": {name: path}, "calls": [{"tool", "args"}]}`) against the plugin on the isolated daemon and saves the answers. It costs nothing, and it is how a new operation is tried end to end before an agent meets it.

`--inspect DIR` starts no agent: it renders, checks and reads every deck in DIR with the plugin and saves the answers and pictures under the label. It costs nothing, and it is how decks from earlier runs are looked at again with a newer build of the plugin.

Options: `--agent claude|codex`, `--tasks a,b,…` (default: all), `--runs N`, `--first N` (number runs from N), `--label NAME`, `--model ID` (Claude defaults to `sonnet`, to keep a run cheap and because a text that steers the smaller model steers the larger; Codex uses its configured model), `--skill installed|tree` (below), `--dist DIR`, `--out DIR`, `--packs DIR`, `--probe FILE.json`, `--settle SECONDS` (how long a person "types" before the first prompt; default 8), `--keep` (keep the daemon's home for a look at its logs). `EVAL_PATH` sets the `PATH` the daemon and its agents get.

`--skill tree` puts this checkout's `agent/skills/decks` into the workspace as a project skill (`.claude/skills` for Claude, with the installed `decks` plugin switched off for that workspace; `.agents/skills` for Codex), so a change to the skill is tested before it is released. `--skill installed` (the default) leaves the agent with what the machine has.

A debug daemon needs half a minute to compile the plugin on its first call, longer than an agent CLI waits for an MCP server; the harness makes that first call itself and waits. Without it a session would run with no plugin tools at all, and every task would fail for a reason that has nothing to do with the texts.

## Reading a run

The table says what failed; the transcripts say why. A run that the agent's account cut short (a usage limit) is graded VOID and left out of the tables: it says nothing about the texts. Watch the allowance: a full Codex round is about 16 million tokens. Before changing a text, read `native.jsonl` of a failing run for where the agent went another way: which skill it loaded first, whether the plugin's instructions were in what it received (`mcp_instructions_delta` in a Claude transcript ends in `… [truncated]` when they were cut), which tool it looked for and did not find, which note it "fixed".

The seed decks are synthetic. `make_decks.py` rebuilds them (python-pptx): `flowering.pptx` is a four-slide talk on the Academic theme whose `p:timing` parts are the ones PowerPoint saved in the timing corpus, and `flowering-flawed.pptx` is the same talk on Dark with a body that overflows through the footer, an animated label off the slide, and a callout the checker only notes.

Results of the runs behind the current texts: [RESULTS.md](RESULTS.md).
