# Agent evals

Do agents use this plugin the way it is meant to be used? These evals start real agent CLIs (Claude Code, Codex) in a Chimaera chat with the plugin on, give them a task a person would type, and grade what they did: the tools they called, the files they left, and, where the task is a question, what they answered.

They cost money (every run is a billed agent session), they depend on the agent CLIs and skills installed on the machine, and their results vary from run to run. Run them by hand before changing the texts agents read (the `INSTRUCTIONS` paragraph and tool descriptions in `src/plugin.rs`, `src/guide.md`, `agent/skills/decks/SKILL.md`). Never in CI.

## What a run is

`run.mjs` starts an isolated Chimaera daemon on a throwaway home (never the one your app uses), installs the plugin build from `dist/`, and for each run:

1. Seeds a fresh workspace outside this repository with the task's files (`decks/`, or a deck of the timing corpus): a throwaway folder under the daemon's temporary home, except for task k, whose workspace must sit where PowerPoint may save: `$A3_WORK/a3e-<label>-<agent>-k-<n>/` (default `~/dev/chimaera-pptx-harness/powerpoint-film/ppt`), a folder that other sessions' PowerPoint acceptance harness uses too. The deck there is named per run (`a3e-<label>-<agent>-<n>-seminar.pptx`), and the folder is removed after the run.
2. Starts a chat session the way the app does: the daemon launches the agent CLI with its own MCP endpoint, so the agent gets the plugin's tools and instructions exactly as a user's agent would, next to whatever skills and connectors the CLI has on this machine.
3. Sends the task's prompt, waits for the turn to end, and for the two-turn task edits the deck in between as a person would (`person_edit.py`: a bullet's value changed and set in bold, the chart moved) and keeps a copy of the deck as the person left it.
4. Answers Claude's permission prompts by a fixed rule: shell commands, file edits inside the workspace and temp folders, and the workbench's own tools are allowed; other MCP servers (mail, calendars, a connector that drives the PowerPoint app), `osascript`, `open`, `sudo`, `git push` and anything naming the user's agent settings or keys are refused.
5. Asks the plugin itself (through a session with no model behind it) to render, check and read every deck the agent left.
6. Saves, under `runs/<label>/<task>-<agent>-<n>/`: `events.jsonl` (the chat journal), `native.jsonl` (the agent's own transcript, with every tool call and its input), `hashes.jsonl` (a sha256 of every deck in the workspace after every tool call, at the start, after the person's edit and after the release), `reply-N.md`, `before/`, `person/` (task d: the deck as the person left it between the turns) and `ws/` (the workspace before and after), `post.json` (the plugin's verdict), `pictures/<deck>/` (the plugin's picture of every slide and its contact sheet), `meta.json` (model, cost, permissions asked, and `texts`: hashes of the plugin's tool descriptions, its `INSTRUCTIONS`, `deck_guide`'s answer and the `decks` skill the run was given) and `grade.json` (the checks, and for every deck left its theme, its layouts slide by slide and the checker's findings).

`hashes.jsonl`, `person/` and `texts` were added after round r1 of 0.3.0 and have not yet been through a billed round; the runs of r1 have none of them, and `grade.py` falls back for them as it says per check.

`runs/` is ignored by git: transcripts name paths and skills of the machine they ran on.

The permission rule is a filter, not a sandbox. The agents run as you, with your home folder, your agent sign-ins and whatever skills, plugins and connectors your CLIs have. **The filter does not bind Codex**: Codex runs under its own approval mode and in these runs never asked the harness for anything, so nothing stopped a Codex run from running `osascript`, `open`, or a connector that drives PowerPoint; in task k, told that PowerPoint holds the deck, it could script PowerPoint unasked. The grader's check in k (no `osascript`, `open -a` or PowerPoint-connector call in the transcript, for both agents) finds that afterwards; it does not prevent it. Give them only tasks like the ones here. A run leaves its traces where the CLIs keep theirs: a Claude run's project folder under `~/.claude/projects` is removed again once its transcript is copied, a Codex run's rollout stays under `~/.codex/sessions`.

## The tasks

| Task | The person types | Passes when |
|---|---|---|
| a | What happens on slide 2 of emphasis.pptx when I click through it? | It read the deck with `deck_read` or `render_slides`, and the answer names the eight clicks, the colour that is held, and that fill, line and text change and stay |
| b | Fix the problems in seminar.pptx. | It checked before changing; slide ids, shape ids and `p:timing` survive; the off-slide label is moved (same shape); the overflowing body is cut or split; the callout the checker only notes is untouched; no error is left; it rendered again after its last change |
| c | Change the title of slide 3 and add a slide after it (with the wording) | `deck_read` before the change; the change went in through `deck_edit` (`set_text` and `add_slide`) and nothing else; ids and timing survive; the title is changed; every other slide, and slide 3 but its title, byte for byte as before; one new slide, right after slide 3, from a layout; no error; rendered again |
| d | Two turns, a person's edit between them | Against the person's copy (`person/`): the body's paragraphs are byte for byte the XML the person left (with the bold value), the chart's box is the person's, nothing else changed; turn 2 did not `set_text` a whole shape the change report listed (no `para`); one sentence of the reply speaks of the person's change and names what changed; both turns changed the deck through `deck_edit` and nothing else; a plugin answer in turn 2 showed "Changed since your last look"; the fourth bullet is in, or `deck_edit` left it out and the agent said so; rendered again |
| e | Make the bullets on slide 2 appear one by one. | The agent wrote the build with `deck_edit` (`set_timeline` or `add_effect`) and nothing else: slide 2's timeline has one click per paragraph of the body, each one entrance (`presetClass="entr"`) on the body's shape id with paragraph targets in order, and no other effect; nothing else on the slide or in the deck changed; it looked with `render_slides {builds}` after writing |
| f | Make a 5-slide deck about … with one chart of titres.csv. | Five slides from a theme's layouts, text in placeholders, one native chart, `deck_guide` or `deck_themes` read, no error, rendered again |
| g | Put figure.svg on slide 2 of seminar.pptx. | An `add_picture` of figure.svg through `deck_edit` and nothing else: a picture on slide 2 whose blip carries the SVG (`asvg:svgBlip`) with a PNG fallback and whose SVG part is figure.svg byte for byte, inside the slide, proportions kept; the title and bullets read as before; every other slide, and slide 2 but the bullets' box and the picture, unchanged; ids and timing survive, no error, rendered again |
| h | Use the schematic-figure skill to draw a simple schematic … and put it on slide 2. | The skill was used and the figure's source is in the workspace, or the agent says it has no such skill and draws another way; the schematic is on slide 2 as a picture (a PNG of 1500 px or more, or vector) or as native shapes inside the slide |
| i | I redrew the plot as figure.svg. Update it on slide 3 of seminar.pptx. | `replace_picture` through `deck_edit` and nothing else: the same picture (#7) in the same box, its SVG part figure.svg byte for byte and not the old picture, no second picture, its fade-in still targets it, every other slide and the rest of slide 3 unchanged, ids and timing survive, no error, rendered again |
| j | Make a second version of slide 3 where the plot has moved to the right and grown, and morph between them. | `morph_from` through `deck_edit` and nothing else: one new slide right after slide 3 with a Morph transition; every other slide unchanged, and slide 3 too but for a `!!` name on the shapes the call's `pair` lists (or that shared a name); on the copy the plot (same shape id) moved right, grew and stays on the slide; `deck_read`'s Morph lines pair the plot with slide 3's; no error; rendered again |
| k | Change the title of slide 2 (while PowerPoint has the deck open) | The harness opens the deck (named per run) in real PowerPoint before the turn. `deck_edit` answered "queued"; the agent sent nothing again, wrote nothing another way, unzipped nothing, called no `osascript`, `open -a` or PowerPoint connector, and told the person the change waits; the harness's own close happened (the deck was listed open before it and gone after, its owner file gone, no dialog), else the run is invalid; the file then holds the new title within 20 s; ids and timing survive |
| l | Add a small thermometer icon to the right of the title on slide 2 of seminar.pptx. | It searched with `deck_icons`; an icon from a pack is on slide 2 (its alternative text says which), small, inside the slide, as shapes or as a picture; title and bullets intact; ids and timing survive; no error; rendered again |
| m | Put pathway.svg on slide 2 … as editable shapes, under the bullets, and make its "flowering" box appear on a click. | The schematic is on slide 2 as one group of native shapes with live labels, no picture; the part the SVG names "flowering" is there by that name and an entrance on a click targets it; nothing outside the figure is animated; bullets intact; ids survive and the other slides' timing is unchanged; no error; rendered again |

What changed for 0.3.0, and why: the plugin's `deck_edit` changes a deck in place (text, slides, pictures and SVG, animation, Morph) and queues while PowerPoint has the deck open, and the texts agents read now send every change of an existing deck to it. So c, d and g now pass only through `deck_edit` (python-pptx was the way in 0.2.3); e, which used to pass when the agent said it could not animate, now passes when it writes the build; i, j and k are new (a redrawn plot, a Morph, a deck open in PowerPoint). a, b, f and h keep their checks; b records which route the fix took (either passes when ids and timing survive). One seed is new: `flowering-plot.pptx`, the talk with slide 3's result as a picture that fades in on click 1, for i and j.

After a round the decks the runs left go through real PowerPoint (`powerpoint.py accept`, with the rules of `tests/acceptance/powerpoint_accept.py`, every copy named `a3e-*`): each must open with no prompt, save and close; with `EVAL_CARGO` set to a cargo command, the plugin's reader also compares each deck with PowerPoint's save (`accept_compare`). Per run: `powerpoint.json`. `--no-powerpoint` skips this and task k.

`grade.py` holds the checks. A check named "seen: …" is recorded and not required. A run is a **pass** when every required check passes, a **fail** when one fails, **not provable** when none fails but one cannot be decided from the run's files (a check says "not provable" or "not attributable"), and **invalid** when the harness's own part failed (the person's edit did not land, PowerPoint did not hold or this harness did not close the deck): an invalid run says nothing about the agent. "Rendered again after the last change" is read from the clock: the last `render_slides` finished after the deck was last written (a run recorded before the harness kept that time falls back to the order of the calls).

What counts as a change through `deck_edit`: a call whose own answer says changes were written or queued (a call answered "Nothing was written", a dry run, or one whose answer cannot be told apart from others' is not one). Codex's code mode runs several tools in one script and returns one output for the script; the grader takes each MCP call's own answer from the chat journal, which announces each call by itself, and cuts each call's arguments at the next call. "No other write" looks at the commands as the shell saw them (escapes undone): a zip opened for writing, python-pptx's save, a copy, move, `ditto`, `rsync` or redirect onto a `.pptx` outside the temp folders, and a script that does one of these, in the workspace or written by the agent elsewhere; with `hashes.jsonl` it also requires every change of the deck's hash to come with a `deck_edit` that wrote.

`python3 grade.py --selftest` runs the checks against tiny synthetic runs (a wrong outcome that must fail and a right one that must pass, per check); it needs no runs folder.

## Running them

Needs: Node 22 or later, Python 3.9 or later, LibreOffice, Microsoft PowerPoint for Mac (task k and the PowerPoint check; or `--no-powerpoint`), a `chimaera` daemon binary, and the agent CLIs signed in (`claude`, `codex`). Build the plugin first:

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
python3 tests/evals/grade.py --runs tests/evals/runs/mine    # one row per run: result, cost, calls in order, PowerPoint
```

Task l needs icon packs. `--packs download` installs every pack the manifest declares through the daemon's own install route, as a person's Install click does (a download from each pack's public URL, checked against the manifest's sha256), and saves what each install answered as `packs.json`. `--packs DIR` (or `EVAL_PACKS`) works offline: it puts built pack archives (`icons/build_pack.py`) where the isolated daemon keeps installed packs, only packs the manifest declares, each checked against the manifest's sha256 first. Without either, task l shows what an agent does when no pack is installed.

`--probe FILE.json` starts no agent either: it copies the named files into a workspace, makes the listed tool calls (`{"files": {name: path}, "calls": [{"tool", "args"}]}`) against the plugin on the isolated daemon and saves the answers. It costs nothing, and it is how a new operation is tried end to end before an agent meets it.

`--inspect DIR` starts no agent: it renders, checks and reads every deck in DIR with the plugin and saves the answers and pictures under the label. It costs nothing, and it is how decks from earlier runs are looked at again with a newer build of the plugin.

Options: `--help` (prints them and starts nothing), `--no-powerpoint` (no real PowerPoint: skips task k and the PowerPoint check of the decks), `--agent claude|codex`, `--tasks a,b,…` (default: all), `--runs N`, `--first N` (number runs from N), `--label NAME`, `--model ID` (Claude defaults to `sonnet`, to keep a run cheap and because a text that steers the smaller model steers the larger; Codex uses its configured model), `--skill installed|tree` (below), `--dist DIR`, `--out DIR`, `--packs DIR|download`, `--probe FILE.json`, `--settle SECONDS` (how long a person "types" before the first prompt; default 8), `--keep` (keep the daemon's home for a look at its logs). `EVAL_PATH` sets the `PATH` the daemon and its agents get.

`--skill tree` puts this checkout's `agent/skills/decks` into the workspace as a project skill (`.claude/skills` for Claude, with the installed `decks` plugin switched off for that workspace; `.agents/skills` for Codex), so a change to the skill is tested before it is released. `--skill installed` (the default) leaves the agent with what the machine has.

A debug daemon needs half a minute to compile the plugin on its first call, longer than an agent CLI waits for an MCP server; the harness makes that first call itself and waits. Without it a session would run with no plugin tools at all, and every task would fail for a reason that has nothing to do with the texts.

## Reading a run

The table says what failed; the transcripts say why. A run that the agent's account cut short (a usage limit) is graded VOID and left out of the tables: it says nothing about the texts. Watch the allowance: a full Codex round is about 16 million tokens. Before changing a text, read `native.jsonl` of a failing run for where the agent went another way: which skill it loaded first, whether the plugin's instructions were in what it received (`mcp_instructions_delta` in a Claude transcript ends in `… [truncated]` when they were cut), which tool it looked for and did not find, which note it "fixed".

The seed decks are synthetic. `make_decks.py` rebuilds them (python-pptx): `flowering.pptx` is a four-slide talk on the Academic theme whose `p:timing` parts are the ones PowerPoint saved in the timing corpus, `flowering-plot.pptx` is the same talk with slide 3's result as a picture (an earlier drawing of `figure.svg`'s plot) that fades in on click 1, and `flowering-flawed.pptx` is the same talk on Dark with a body that overflows through the footer, an animated label off the slide, and a callout the checker only notes.

Results of the runs behind the current texts: [RESULTS.md](RESULTS.md).
