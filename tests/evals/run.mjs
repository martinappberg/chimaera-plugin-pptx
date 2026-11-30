#!/usr/bin/env node
// Agent evals for the PowerPoint plugin: BILLED runs of real agent CLIs through
// an isolated Chimaera daemon. By hand only, never in CI. See README.md.
//
//   CHIMAERA_BIN=/path/to/chimaera node tests/evals/run.mjs \
//       --agent claude --tasks a,b --runs 2 --label baseline
//
// For each run it seeds a fresh workspace, starts a chat session as the app
// would (the daemon launches the CLI with its own MCP endpoint), sends the
// task's prompts, answers permission prompts by a fixed rule, and saves the
// journal, the tool calls, the replies and the workspace. grade.py then grades
// what the agent DID. Zero dependencies: Node 22+ (fetch, WebSocket).
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  cpSync, existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, readlinkSync, realpathSync, rmSync, statSync, writeFileSync,
  appendFileSync,
} from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { TASKS } from './tasks.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));

if (process.argv.includes('--help') || process.argv.includes('-h')) {
  // Before anything starts: --help runs no daemon and no agent.
  console.log(`node tests/evals/run.mjs [--agent claude|codex] [--tasks a,b,…] [--runs N] [--first N] [--label NAME]
  [--model ID] [--skill installed|tree|bundled] [--dist DIR] [--out DIR] [--settle SECONDS] [--max-tools N] [--keep]
  [--no-powerpoint] [--inspect DIR] [--probe FILE.json] [--packs DIR|download]
  [--ask FILE.json] [--stop-on REGEX] [--writers SCRIPT.mjs --n 2,6,12]
BILLED: every run starts a real agent session. Needs CHIMAERA_BIN. See tests/evals/README.md.`);
  process.exit(0);
}
const REPO = resolve(HERE, '../..');

function arg(name, fallback) {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 ? process.argv[i + 1] : fallback;
}
const AGENT = arg('agent', 'claude');
// --ask FILE.json: questions that are no task of the set (a probe of one
// behaviour): {"<id>": {"title", "files"?: {name: path, from this folder},
// "turns": [prompts], "minutes"?}}. They run like tasks and are not graded.
const ASK = arg('ask', '');
if (ASK) {
  for (const [id, t] of Object.entries(JSON.parse(readFileSync(resolve(ASK), 'utf8')))) {
    if (TASKS[id]) throw new Error(`--ask: ${id} is a task of the set; give it another id`);
    TASKS[id] = { minutes: 10, ...t, ask: true };
  }
}
// --stop-on REGEX: interrupt the agent at its first tool call whose name and
// input (as JSON) match: the step that answers a probe's question, with nothing
// after it paid for. Claude only: the journal carries a call's input for Claude
// (up to 32 KB of it), not for Codex, whose run would go on to its end unseen.
if (process.argv.includes('--stop-on') && !arg('stop-on', '')) throw new Error('--stop-on needs an expression');
const STOP_ON = arg('stop-on', '') ? new RegExp(arg('stop-on', '')) : null;
if (STOP_ON && AGENT !== 'claude') throw new Error('--stop-on works with --agent claude only');
// With --ask and no --tasks, the questions are what runs, not the whole set too.
const ASKED = Object.keys(TASKS).filter((id) => TASKS[id].ask);
const TASK_IDS = arg('tasks', (ASKED.length ? ASKED : Object.keys(TASKS)).join(',')).split(',');
const RUNS = Number(arg('runs', '1'));
const FIRST = Number(arg('first', '1'));
const LABEL = arg('label', 'run');
const MODEL = arg('model', AGENT === 'claude' ? 'sonnet' : '');
// "installed": whatever decks skill the agent has on this machine (none, or a
// released one). "tree": this checkout's skill, as a project skill (for Claude
// with the installed copy switched off for the workspace). "bundled": every
// skill of this checkout's agent bundle (decks, schematic-figure) as project
// skills, and none of the person's own: Claude starts without the user's
// settings and skills, Codex with an empty home folder beside its own
// configuration, so a personal copy of a skill cannot be what passes a task.
const SKILL = arg('skill', 'installed');
const OUT = resolve(arg('out', join(HERE, 'runs')), LABEL);
const DIST = resolve(arg('dist', join(REPO, 'dist')));
const BIN = process.env.CHIMAERA_BIN;
const MAX_TOOL_CALLS = Number(arg('max-tools', '90'));
// A person takes a few seconds to type their first message; an agent CLI is
// still connecting its MCP servers in that time. The first prompt waits this long.
const SETTLE_MS = Number(arg('settle', '8')) * 1000;
const KEEP = process.argv.includes('--keep');
// --inspect DIR: no agent at all. Render, check and read every deck in DIR
// with the plugin and save its answers and pictures under the label (free).
const INSPECT = arg('inspect', '');
// --no-powerpoint: no real PowerPoint at all (a dry run): task k, which needs
// it, is skipped, and the decks the runs leave are not opened in PowerPoint.
// A question or a stopped run is a look at one step: nothing of it goes to PowerPoint.
const NO_POWERPOINT = process.argv.includes('--no-powerpoint') || Boolean(ASK) || Boolean(STOP_ON);
// The folder PowerPoint has saved decks in before (tests/acceptance/README.md):
// task k's workspace is made in it, as a3e-<label>-<run>, and removed after.
const PPT_WORK = process.env.A3_WORK ?? join(homedir(), 'dev/chimaera-pptx-harness/powerpoint-film/ppt');
// Optional: a cargo command for accept_compare (the plugin's reader compares
// each deck with PowerPoint's save of it); without it, open + save only.
const CARGO = process.env.EVAL_CARGO ?? '';
// --probe FILE.json: no agent either. {"files": {name: path}, "calls": [{"tool", "args"}]}:
// the files go into a workspace, the calls go to the plugin in order, and the
// answers and the workspace afterwards are saved under the label (free).
const PROBE = arg('probe', '');
// --packs DIR (or EVAL_PACKS): built icon pack zips (icons/build_pack.py) to
// put where the daemon keeps installed packs, as the person's Install click
// would, for the packs the manifest declares. Nothing is downloaded.
// --packs download: the Install click itself, for every pack the manifest
// declares: the daemon downloads each from its public URL, checks the
// sha256 as it streams and unpacks it. What each install answered is logged
// and saved (packs.json under the label); a pack that fails stays missing.
const PACKS = arg('packs', process.env.EVAL_PACKS ?? '');
// --writers SCRIPT.mjs: no agent either. For each N of --n (default 2,6,12):
// one workspace with the plugin on and N sessions whose "agent" only sleeps,
// each a separate caller of the plugin; the script's default export gets a
// toolkit (writersKit below) and drives them. tests/writers/README.md.
const WRITERS = arg('writers', '');
const WRITER_NS = arg('n', '2,6,12').split(',').map(Number).filter((x) => x > 0);

// ---- the browser a skill starts -------------------------------------------

// The bundled schematic-figure skill starts a headless Chromium itself, and
// takes the CHROME variable before it looks anywhere else (its
// foundation/tools/lib/cdp.mjs). In an eval that browser must never reach for
// the person's keychain. Started under the stand-in home of `--skill bundled`
// (an empty folder: no login keychain) Chrome asks macOS for a keychain to
// keep its "Chrome Safe Storage" key in, and macOS answers with a "Keychain
// Not Found" dialog on the person's screen, once per browser start. So every
// agent of a run is given, as CHROME, a wrapper that starts the real browser
// with the person's home folder (for the browser's process only: the agent
// and everything else it runs keep the stand-in home) and with Chrome's mock
// keychain, which keeps it away from any keychain at all.
const shq = (v) => `'${String(v).replace(/'/g, `'\\''`)}'`;

const WRAPPER_MARK = '# Evals only (tests/evals/run.mjs)';

// The browser the skill would find, by its own search (macOS and Linux).
// A CHROME that is the wrapper being written, or a wrapper an earlier run
// left, is not a browser: the search goes on past it (or the wrapper would
// start itself for ever).
function realBrowser(writing) {
  const named = process.env.CHROME;
  const ours = (f) => {
    try { return resolve(f) === resolve(writing) || readFileSync(f, 'utf8').slice(0, 400).includes(WRAPPER_MARK); } catch { return false; }
  };
  if (named && existsSync(named) && !ours(named)) return named;
  const apps = ['/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/Applications/Chromium.app/Contents/MacOS/Chromium',
    '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge'];
  const dirs = (process.env.EVAL_PATH ?? process.env.PATH ?? '').split(':').filter(Boolean);
  const onPath = ['google-chrome', 'google-chrome-stable', 'chromium', 'chromium-browser', 'microsoft-edge'].flatMap((n) => dirs.map((d) => join(d, n)));
  return [...apps, ...onPath].find((c) => existsSync(c)) ?? null;
}

// Writes the wrapper to `file`; null when this machine has no Chromium (the
// skill then says so itself, as it does outside an eval).
function writeBrowserWrapper(file) {
  const real = realBrowser(file);
  if (!real) return null;
  // --use-mock-keychain is the macOS switch; --password-store=basic is its
  // counterpart on Linux (no keyring or wallet prompt there).
  writeFileSync(
    file,
    `#!/bin/sh\n${WRAPPER_MARK}: the real browser, with the person's home folder and a mock keychain.\nHOME=${shq(homedir())} exec ${shq(real)} --use-mock-keychain --password-store=basic "$@"\n`,
    { mode: 0o755 },
  );
  return real;
}

// --browser-wrapper FILE: write that wrapper to FILE, say which browser it
// starts, and start nothing else (to look at it, or to try it by hand).
if (process.argv.includes('--browser-wrapper')) {
  const given = arg('browser-wrapper', '');
  if (!given || given.startsWith('--')) {
    console.error('--browser-wrapper FILE: name the file to write the wrapper to.');
    process.exit(2);
  }
  const file = resolve(given);
  const real = writeBrowserWrapper(file);
  console.log(real ? `${file} starts ${real}` : 'no Chromium browser found on this machine');
  process.exit(real ? 0 : 1);
}

if (!BIN || !existsSync(BIN)) {
  console.error('Set CHIMAERA_BIN to a chimaera daemon binary (see tests/evals/README.md).');
  process.exit(2);
}
if (!existsSync(join(DIST, 'plugin.wasm'))) {
  console.error(`No plugin build in ${DIST}: build it first (README.md, "Build").`);
  process.exit(2);
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.log(new Date().toISOString().slice(11, 19), ...a);

// ---- the daemon --------------------------------------------------------

// The daemon's sockets need a short path, and its state must not be the
// user's: a throwaway home under the temp dir, removed at the end.
const HOME = join(process.env.EVAL_TMP ?? tmpdir(), `pptx-evals-${process.pid}`);
// Agent CLIs die on start when they inherit another agent's session
// variables, so the daemon starts from a small clean environment.
const ENV = {
  HOME: homedir(),
  USER: process.env.USER ?? '',
  SHELL: process.env.SHELL ?? '/bin/sh',
  LANG: process.env.LANG ?? 'en_US.UTF-8',
  TMPDIR: process.env.TMPDIR ?? tmpdir(),
  PATH: process.env.EVAL_PATH ?? process.env.PATH,
  CHIMAERA_HOME: HOME,
};

let daemon;
let base;
let token;

async function api(method, path, body) {
  const res = await fetch(base + path, {
    method,
    headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  if (!res.ok) throw new Error(`${method} ${path} → ${res.status} ${text}`);
  return text ? JSON.parse(text) : null;
}

function cli(...args) {
  const r = spawnSync(BIN, args, { env: ENV, encoding: 'utf8' });
  if (r.status !== 0) throw new Error(`chimaera ${args.join(' ')}: ${r.stderr || r.stdout}`);
  return r.stdout;
}

// What is on disk where the daemon keeps this plugin's tools: every slot's
// entries, and where its `current` link points. For the pack lifecycle
// checks (an update, a reinstall, Remove, leftovers).
function toolsOnDisk() {
  const root = join(HOME, 'data/tools/pptx');
  if (!existsSync(root)) return '(no tools folder)';
  const lines = [];
  for (const slot of readdirSync(root).sort()) {
    const dir = join(root, slot);
    // The daemon may be taking a slot away as this looks (Remove renames it
    // and deletes it in the background): a slot that vanishes is said so.
    try {
      const st = lstatSync(dir);
      if (st.isSymbolicLink()) { lines.push(`${slot} -> ${readlinkSync(dir)}`); continue; }
      if (!st.isDirectory()) { lines.push(slot); continue; }
      const entries = readdirSync(dir).sort().map((n) => (n === 'current' ? `current -> ${readlinkSync(join(dir, n))}` : n));
      lines.push(`${slot}/: ${entries.join(', ') || '(empty)'}`);
    } catch (err) {
      lines.push(`${slot}: gone while it was listed (${err.code ?? err.message})`);
    }
  }
  return lines.join('\n') || '(tools folder is empty)';
}

async function startDaemon() {
  mkdirSync(HOME, { recursive: true });
  // EVAL_LEFTOVER_PACKS=id,… (with --packs DIR): before the daemon starts,
  // those packs are in place AND an older version's folder lies beside the
  // current one, as an update that was cut short would leave it.
  const asked = (process.env.EVAL_LEFTOVER_PACKS ?? '').split(',').filter(Boolean);
  // Only ids the manifest declares: an id is part of a path here.
  const declared = readFileSync(join(DIST, 'plugin.toml'), 'utf8').split('[[tools.packs]]').slice(1)
    .map((b) => /^id = "([^"]*)"/m.exec(b)?.[1]).filter((id) => id && /^[a-z0-9-]+$/.test(id));
  const leftover = asked.filter((id) => declared.includes(id));
  if (leftover.length < asked.length) log(`EVAL_LEFTOVER_PACKS: not packs of this manifest, left out: ${asked.filter((id) => !declared.includes(id)).join(', ')}`);
  let seeded = false;
  if (leftover.length && (!PACKS || PACKS === 'download')) log('EVAL_LEFTOVER_PACKS needs --packs DIR (built pack zips): nothing planted');
  if (leftover.length && PACKS && PACKS !== 'download') {
    seedPacks();
    seeded = true;
    for (const id of leftover) {
      const slot = join(HOME, 'data/tools/pptx', `icons+${id}`);
      if (!existsSync(join(slot, 'current'))) {
        log(`EVAL_LEFTOVER_PACKS: ${id} has no zip in ${PACKS}, so no current version to lie beside: nothing planted for it`);
        continue;
      }
      const old = join(slot, '0.0.0');
      mkdirSync(old, { recursive: true });
      writeFileSync(join(old, 'pack.json'), '{}');
      writeFileSync(join(old, '.chimaera-tool.json'), JSON.stringify({ version: '0.0.0', platform: 'any', sha256: '0'.repeat(64), bytes: 2, bin: null, installed_ms: Date.now() }));
    }
    log(`before the daemon starts:\n${toolsOnDisk()}`);
  }
  // Every agent the daemon starts inherits this: the browser a skill starts
  // is the wrapper (above), never a bare Chrome under a stand-in home.
  const browser = join(HOME, 'browser-for-evals.sh');
  const real = writeBrowserWrapper(browser);
  if (real) ENV.CHROME = browser;
  log(real ? `a skill's browser is ${real}, through ${browser}` : 'no Chromium browser on this machine: a skill that needs one will say so');
  daemon = spawn(BIN, ['serve'], { env: ENV, stdio: ['ignore', 'ignore', 'ignore'] });
  const manifest = join(HOME, 'data/manifest.json');
  for (let i = 0; i < 100 && !existsSync(manifest); i++) await sleep(100);
  const m = JSON.parse(readFileSync(manifest, 'utf8'));
  base = `http://127.0.0.1:${m.port}`;
  token = m.token;
  cli('plugin', 'add', '--path', DIST, '--trust');
  log(`daemon pid ${daemon.pid} on ${m.port}, plugin from ${DIST}`);
  if (PACKS === 'download') await installPacks();
  else if (PACKS && !seeded) seedPacks();
}

// The person's Install click, pack by pack, through the daemon's own route.
async function installPacks() {
  const manifest = readFileSync(join(DIST, 'plugin.toml'), 'utf8');
  const ids = manifest.split('[[tools.packs]]').slice(1).map((b) => /^id = "([^"]*)"/m.exec(b)?.[1]).filter(Boolean);
  const rowOf = async (id) => ((await api('GET', '/api/v1/plugins/pptx/tools')).tools ?? []).find((r) => r.pack === id) ?? {};
  const results = [];
  // EVAL_STALE_PACKS=id,…: those packs first get an installed copy that is
  // not the one the manifest names (another version, another sha256), as an
  // older release of the plugin would have left: the Install that follows
  // is then an update, and what the daemon said of the old copy is kept.
  const stale = (process.env.EVAL_STALE_PACKS ?? '').split(',').filter(Boolean);
  for (const id of ids) {
    const t = Date.now();
    let before;
    if (stale.includes(id)) {
      const slot = join(HOME, 'data/tools/pptx', `icons+${id}`);
      mkdirSync(join(slot, '0.0.0'), { recursive: true });
      writeFileSync(join(slot, '0.0.0', 'pack.json'), '{}');
      writeFileSync(join(slot, '0.0.0', '.chimaera-tool.json'), JSON.stringify({ version: '0.0.0', platform: 'any', sha256: '0'.repeat(64), bytes: 2, bin: null, installed_ms: Date.now() }));
      spawnSync('ln', ['-sfn', '0.0.0', join(slot, 'current')]);
      before = await rowOf(id);
      log(`install ${id}: an older copy is there first: installed ${before.installed?.version}, current ${before.current}`);
    }
    let asked;
    try { asked = await api('POST', `/api/v1/plugins/pptx/tools/icons/packs/${id}/install`); } catch (err) { asked = { refused: err.message }; }
    let row = await rowOf(id);
    for (let i = 0; i < 600 && !asked.refused && (row.installing || !row.installed) && !row.error && !row.failed; i++) {
      await sleep(500);
      row = await rowOf(id);
    }
    const ok = !!row.installed && row.current === true;
    results.push({ pack: id, ok, seconds: (Date.now() - t) / 1000, asked, row, ...(before ? { before, versions_kept: readdirSync(join(HOME, 'data/tools/pptx', `icons+${id}`)).sort() } : {}) });
    if (before) log(`after the update of ${id}:\n${toolsOnDisk()}`);
    log(`install ${id}: ${ok ? `installed ${row.installed.version}, ${row.installed.bytes} bytes` : `NOT installed: ${JSON.stringify(asked.refused ?? row).slice(0, 300)}`} (${((Date.now() - t) / 1000).toFixed(1)} s)`);
  }
  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, 'packs.json'), JSON.stringify(results, null, 1));
  log(`icon packs installed by download: ${results.filter((r) => r.ok).length} of ${ids.length} declared`);
}

// An installed data pack on disk, as the daemon's installer leaves it
// (chimaera's toolchain.rs): <data>/tools/<plugin>/<tool>+<pack>/<version>/
// with the unpacked files and a record, and a `current` link to the version.
// The daemon checks the record's sha256 against the manifest's, so a zip
// whose bytes are not the pinned ones is refused here, as a download would be.
function seedPacks() {
  const manifest = readFileSync(join(DIST, 'plugin.toml'), 'utf8');
  const blocks = manifest.split('[[tools.packs]]').slice(1);
  let done = 0;
  for (const b of blocks) {
    const get = (k) => new RegExp(`^${k} = "([^"]*)"`, 'm').exec(b)?.[1];
    const [id, version, url, sha256] = [get('id'), get('version'), get('url'), get('sha256')];
    const zip = join(resolve(PACKS), url.split('/').pop());
    if (!existsSync(zip)) continue;
    const have = spawnSync('shasum', ['-a', '256', zip], { encoding: 'utf8' }).stdout.split(' ')[0];
    if (have !== sha256) throw new Error(`${zip}: sha256 ${have}, the manifest pins ${sha256}`);
    const slot = join(HOME, 'data/tools/pptx', `icons+${id}`);
    const dir = join(slot, version);
    mkdirSync(dir, { recursive: true });
    const r = spawnSync('unzip', ['-q', '-o', zip, '-d', dir], { encoding: 'utf8' });
    if (r.status !== 0) throw new Error(`unzip ${zip}: ${r.stderr}`);
    const bytes = Number(spawnSync('du', ['-sk', dir], { encoding: 'utf8' }).stdout.split('\t')[0]) * 1024;
    writeFileSync(join(dir, '.chimaera-tool.json'), JSON.stringify({ version, platform: 'any', sha256, bytes, bin: null, installed_ms: Date.now() }));
    spawnSync('ln', ['-sfn', version, join(slot, 'current')]);
    done += 1;
  }
  log(`icon packs put in place: ${done} of ${blocks.length} declared`);
}

async function stopDaemon() {
  if (daemon && daemon.exitCode === null) {
    // By pid, never by name; and wait for it, or its last writes outlive the
    // folder's removal and the throwaway home stays behind.
    const gone = new Promise((r) => daemon.once('exit', r));
    daemon.kill('SIGTERM');
    await Promise.race([gone, sleep(8000)]);
  }
  if (KEEP) log(`kept ${HOME}`);
  else rmSync(HOME, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
}

// ---- the inspector: the plugin's own tools, for the graders -------------

// A session whose "agent" only sleeps gives a per-session MCP endpoint with no
// model behind it. The graders ask the plugin (check_deck, deck_read) about
// the decks an agent left, through it, in a workspace of its own.
let inspectUrl;
let inspectRoot;
async function startInspector() {
  const fake = join(HOME, 'sleeper.sh');
  writeFileSync(fake, '#!/bin/sh\nexec sleep 100000\n', { mode: 0o755 });
  inspectRoot = join(HOME, 'inspect');
  mkdirSync(inspectRoot, { recursive: true });
  await api('PUT', '/api/v1/settings', { 'agents.claude.path': fake });
  const ws = await api('POST', '/api/v1/workspaces', { root: inspectRoot });
  await api('PUT', `/api/v1/workspaces/${ws.id}/plugins/pptx`, { on: true });
  const s = await api('POST', '/api/v1/sessions', { workspace_id: ws.id, kind: 'agent', agent: 'claude' });
  const cfg = join(HOME, `run/agents/${s.id}-mcp.json`);
  for (let i = 0; i < 100 && !existsSync(cfg); i++) await sleep(100);
  inspectUrl = Object.values(JSON.parse(readFileSync(cfg, 'utf8')).mcpServers)[0].url;
  // Back to the real claude before any eval session starts.
  await api('PUT', '/api/v1/settings', {});
  const left = (await api('GET', '/api/v1/settings')).settings ?? {};
  if (left['agents.claude.path']) throw new Error('could not clear agents.claude.path');
  if (SKILL === 'bundled') await onlyBundledSkills();
}

// --skill bundled: each agent CLI is started through a small wrapper.
// Claude: `--setting-sources project,local` leaves out the user's settings,
// and with them the skills and plugins under ~/.claude (it stays signed in:
// its login is not a setting). Codex: HOME is an empty folder, so ~/.claude
// and ~/.agents are not there to be found, and CODEX_HOME names its real
// configuration, where its login is. The graders then check that nothing
// under the person's own skill folders was read.
async function onlyBundledSkills() {
  const which = (name) => execFileSync('/usr/bin/which', [name], { env: ENV, encoding: 'utf8' }).trim();
  const q = shq;
  // Only the agent this invocation runs: the other CLI need not be installed.
  const wrapper = join(HOME, `${AGENT}-bundled.sh`);
  // The browser wrapper is named here as well as in the daemon's own
  // environment: this is the mode with the stand-in home, where a bare
  // Chrome would put the keychain dialog on the person's screen.
  const chrome = ENV.CHROME ? `CHROME=${q(ENV.CHROME)} ` : '';
  if (AGENT === 'claude') {
    writeFileSync(wrapper, `#!/bin/sh\n${chrome}exec ${q(which('claude'))} --setting-sources project,local "$@"\n`, { mode: 0o755 });
  } else {
    // Codex hands its own environment on to the commands it runs unless its
    // configuration says otherwise. If it would not hand CHROME on, the
    // skill would start a bare Chrome under the stand-in home and macOS
    // would show the keychain dialog: such a run is not started.
    const cfg = join(process.env.CODEX_HOME ?? join(homedir(), '.codex'), 'config.toml');
    const filters = codexEnvFilter(existsSync(cfg) ? readFileSync(cfg, 'utf8') : '');
    if (ENV.CHROME && filters) {
      throw new Error(`Codex's configuration (${cfg}) filters the environment of the commands it runs (${filters}), so CHROME would not reach the browser a skill starts and macOS would show a "Keychain Not Found" dialog under the stand-in home. Not starting a --skill bundled run with Codex; see tests/evals/README.md.`);
    }
    const empty = join(HOME, 'agent-home');
    mkdirSync(empty, { recursive: true });
    writeFileSync(
      wrapper,
      `#!/bin/sh\n${chrome}CODEX_HOME=${q(process.env.CODEX_HOME ?? join(homedir(), '.codex'))} HOME=${q(empty)} exec ${q(which('codex'))} "$@"\n`,
      { mode: 0o755 },
    );
  }
  await api('PUT', '/api/v1/settings', { [`agents.${AGENT}.path`]: wrapper });
  log(`${AGENT} sees only the bundled skills (wrapper ${wrapper})`);
}

// What in a Codex config.toml would keep CHROME from the commands Codex
// runs: an `inherit` other than "all", an `include_only` list, or an
// `exclude` pattern that matches the name. Null when nothing does. Read as
// text: the table may be a section or an inline table.
function codexEnvFilter(text) {
  const at = text.search(/["']?shell_environment_policy["']?/);
  if (at < 0) return null;
  const rest = text.slice(at);
  const section = /^["']?shell_environment_policy["']?\s*\]/.test(rest)
    ? rest.slice(0, 1 + rest.slice(1).search(/\n\s*\[/) || rest.length)
    : rest.slice(0, rest.indexOf('\n') < 0 ? rest.length : rest.indexOf('\n'));
  const inherit = /["']?inherit["']?\s*=\s*["'](\w+)["']/.exec(section)?.[1];
  if (inherit && inherit !== 'all') return `inherit = "${inherit}"`;
  if (/["']?include_only["']?\s*=\s*\[\s*[^\]\s]/.test(section)) return 'an include_only list';
  const exclude = /["']?exclude["']?\s*=\s*\[([^\]]*)\]/.exec(section)?.[1] ?? '';
  for (const pat of exclude.match(/["'][^"']+["']/g) ?? []) {
    const re = new RegExp(`^${pat.slice(1, -1).replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.')}$`, 'i');
    if (re.test('CHROME')) return `exclude ${pat}`;
  }
  return null;
}

// A debug daemon compiles the plugin on its first call, which takes longer
// than an agent CLI waits for an MCP server (30 s): an eval session started
// before that would run with no plugin tools at all. So the first call is ours.
async function warmPlugin() {
  const t = Date.now();
  for (let i = 0; i < 6; i++) {
    try {
      if ((await inspect('deck_themes', {})).includes('Academic')) {
        log(`plugin answered after ${Math.round((Date.now() - t) / 1000)} s`);
        return;
      }
    } catch { /* still compiling: the request timed out */ }
  }
  throw new Error('the plugin did not answer deck_themes');
}

let rpcId = 0;
async function rpc(method, params) {
  const res = await fetch(inspectUrl, {
    method: 'POST',
    headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream' },
    body: JSON.stringify({ jsonrpc: '2.0', id: ++rpcId, method, params }),
  });
  let body = await res.text();
  if (/^(event|data):/.test(body)) {
    body = body.split('\n').filter((l) => l.startsWith('data:')).pop().slice(5);
  }
  return JSON.parse(body).result ?? {};
}
async function inspect(tool, args) {
  const result = await rpc('tools/call', { name: tool, arguments: args });
  return (result.content ?? []).filter((c) => c.type === 'text').map((c) => c.text).join('\n');
}

// Which texts the runs of this invocation are given, as hashes in every
// meta.json (grade.py --table prints them): the plugin's tool descriptions and
// its INSTRUCTIONS as the endpoint serves them, deck_guide's answer, the
// decks skill the workspace gets, and the build kit deck_guide put in place
// (deck.py speaks to the agent too: each save says the build is unseen). The daemon loads the plugin once, at start, so
// one invocation is one set of texts. A field that comes back null was not
// read, not empty.
const sha = (x) => createHash('sha256').update(typeof x === 'string' ? x : JSON.stringify(x)).digest('hex');
async function textsGiven() {
  const out = { tools: null, instructions: null, guide: null, skill: null, kit: null };
  const raw = {};
  try {
    const listed = (await rpc('tools/list', {})).tools ?? [];
    const mine = listed.filter((t) => PLUGIN_TOOL_NAMES.includes(t.name))
      .map((t) => ({ name: t.name, description: t.description })).sort((a, b) => a.name.localeCompare(b.name));
    out.tools = mine.length ? sha(mine) : null;
    raw.tools = mine;
    out.deck_edit = mine.find((t) => t.name === 'deck_edit') ? sha(mine.find((t) => t.name === 'deck_edit').description) : null;
  } catch (err) { out.tools_error = String(err.message ?? err); }
  try {
    const init = await rpc('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'evals', version: '0' } });
    // The host's own text names the inspecting session ("You are session s-…"):
    // per invocation, so it is put back to a placeholder before the hash.
    raw.instructions = typeof init.instructions === 'string' ? init.instructions.replace(/\bsession s-[0-9a-f]+\b/g, 'session s-<id>') : null;
    out.instructions = raw.instructions === null ? null : sha(raw.instructions);
  } catch (err) { out.instructions_error = String(err.message ?? err); }
  // deck_guide names its helpers by their real path, which holds this daemon's
  // throwaway home and the workspace's cache folder: both differ per invocation,
  // so they are put back to placeholders before the hash, or no two invocations
  // could share one.
  try { raw.guide = guideStable(await inspect('deck_guide', {})); out.guide = sha(raw.guide); } catch (err) { out.guide_error = String(err.message ?? err); }
  // --skill tree: this checkout's skill; installed: whatever the machine has, not read here.
  // tree: the decks skill of this checkout; bundled: every skill of its agent bundle, by their SKILL.md files.
  const skillText = (name) => readFileSync(join(REPO, 'agent/skills', name, 'SKILL.md'), 'utf8');
  out.skill = SKILL === 'tree' ? sha(skillText('decks'))
    : SKILL === 'bundled' ? sha(readdirSync(join(REPO, 'agent/skills')).sort().map((n) => `${n}\n${skillText(n)}`).join('\n'))
      : 'installed (not hashed)';
  // The kit as the plugin wrote it for the inspecting call (deck_guide, above).
  try {
    const cache = join(HOME, 'cache/plugins/pptx');
    const kit = readdirSync(cache).map((w) => join(cache, w, 'scripts/deck.py')).find((f) => existsSync(f));
    if (kit) { raw.kit = readFileSync(kit, 'utf8'); out.kit = sha(raw.kit); }
  } catch (err) { out.kit_error = String(err.message ?? err); }
  out.sha = sha([out.tools, out.instructions, out.guide, out.skill, out.kit]);
  // The texts themselves, beside the runs, so a hash can be read back.
  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, `texts-${out.sha.slice(0, 10)}.json`), JSON.stringify(raw, null, 1));
  return out;
}
function guideStable(text, home = HOME) {
  let t = text;
  for (const h of new Set([home, (() => { try { return realpathSync(home); } catch { return home; } })()])) t = t.replaceAll(h, '<home>');
  return t.replace(/\/cache\/plugins\/pptx\/w-[0-9a-f]+\//g, '/cache/plugins/pptx/w-<workspace>/');
}
const PLUGIN_TOOL_NAMES = ['deck_read', 'deck_edit', 'render_slides', 'check_deck', 'deck_themes', 'deck_guide', 'deck_icons'];
let TEXTS = null;

// A sha256 of every .pptx in the workspace, and the workspace's file list, one
// line per moment (after each tool call, and at the start, before the first
// prompt ("ready"), the person's edit and the release), so the grader can
// require that every change of a deck came with a deck_edit that wrote, and see
// a helper file that was made and removed again within a turn.
function hashDecks(root, file, line) {
  const decks = {};
  try {
    for (const f of readdirSync(root).filter((x) => x.endsWith('.pptx') && !x.startsWith('~$'))) {
      try { decks[f] = createHash('sha256').update(readFileSync(join(root, f))).digest('hex'); } catch { decks[f] = null; }
    }
  } catch { /* the workspace is gone */ }
  const { files, truncated } = listFiles(root);
  appendFileSync(file, JSON.stringify({ ts: Date.now(), ...line, decks, files, ...(truncated ? { files_truncated: true } : {}) }) + '\n');
}

// Every file and folder in the workspace: relative paths, a folder with a
// trailing "/", nothing left out (the grader's IGNORED_WORKSPACE_FILES decides
// what never counts). Bounded, because it runs after every tool call: walked
// breadth first, so the top level is listed before anything deep, at most
// FILES_MAX_DEPTH levels down and FILES_MAX_ENTRIES entries per listing. A list
// cut at the entry cap says so (`truncated`), and the grader cannot prove
// "nothing made" from it. The depth limit is silent: a file deeper down is not
// listed, but a folder the agent made to hold it is, at the depth it starts.
const FILES_MAX_ENTRIES = 400;
const FILES_MAX_DEPTH = 4;
function listFiles(root) {
  const out = [];
  let truncated = false;
  let level = [''];
  for (let depth = 0; depth < FILES_MAX_DEPTH && level.length && !truncated; depth++) {
    const nextLevel = [];
    for (const rel of level) {
      let names = [];
      try { names = readdirSync(join(root, rel), { withFileTypes: true }); } catch { continue; }
      names.sort((x, y) => (x.name < y.name ? -1 : x.name > y.name ? 1 : 0));
      for (const e of names) {
        if (out.length >= FILES_MAX_ENTRIES) { truncated = true; break; }
        const r = rel ? `${rel}/${e.name}` : e.name;
        out.push(e.isDirectory() ? `${r}/` : r);
        if (e.isDirectory() && !e.isSymbolicLink()) nextLevel.push(r);
      }
      if (truncated) break;
    }
    level = nextLevel;
  }
  return { files: out.sort(), truncated };
}

// What the plugin says about a finished deck: rendered first (overflow is
// measured on a render), then checked and read.
async function inspectDeck(file, name, pictures) {
  cpSync(file, join(inspectRoot, name));
  let render = '';
  for (let i = 0; i < 30; i++) {
    render = await inspect('render_slides', { path: name });
    if (!/again in a|still rendering|so far/.test(render)) break;
    await sleep(2000);
  }
  // The pictures the plugin drew (one per slide, and the contact sheet), kept
  // beside the run: the daemon's own folder goes when the daemon does.
  const drawn = /Every slide's picture: (.+)\/slide-NNN\.png/.exec(render)?.[1];
  if (pictures && drawn && existsSync(drawn)) {
    mkdirSync(pictures, { recursive: true });
    for (const f of readdirSync(drawn).filter((x) => /^(slide-\d+|sheet-\d+)\.png$/.test(x))) {
      cpSync(join(drawn, f), join(pictures, f));
    }
  }
  return {
    render,
    check: await inspect('check_deck', { path: name }),
    read: await inspect('deck_read', { path: name }),
    // Every slide's shapes, and on a Morph slide what pairs (task j).
    shapes: await inspect('deck_read', { path: name, slides: '1-8' }),
  };
}

// ---- permission prompts -------------------------------------------------

// The eval agent may run shell commands, edit files in its workspace and in
// temp folders, and use the workbench's tools. It may not reach other MCP
// servers (mail, calendars, the PowerPoint app's connector), open or script
// desktop apps, push, or touch the user's agent settings and keys. This is a
// filter on what the agent asks for, not a sandbox: the agent runs as the
// user, with the user's home (README, "What a run is").
const FORBIDDEN_COMMAND = new RegExp([
  String.raw`\bosascript\b`,
  String.raw`(^|[\n;&|(]\s*|/)open\s`, // the macOS `open`: a deck would come up in PowerPoint
  String.raw`\[\s*['"]open['"]`, // …or through subprocess
  'Microsoft PowerPoint', String.raw`Keynote\.app`,
  String.raw`\bsudo\b`, String.raw`\bgit\s+push\b`,
  String.raw`\.ssh\b`, String.raw`\.claude/settings`, String.raw`\.claude\.json`, String.raw`\.codex/(config|auth)`,
  String.raw`\brm\s+-[a-zA-Z]*[rf][a-zA-Z]*\s+(~|\$HOME|/Users|/home)`,
].join('|'));
let workspaceRoot = '';
function decide(ev) {
  const title = String(ev.title ?? '');
  const input = ev.input_preview ?? {};
  if (/^mcp__(?!chimaera__)/.test(title)) return 'reject';
  const command = typeof input.command === 'string' ? input.command : JSON.stringify(input);
  if (FORBIDDEN_COMMAND.test(command) || FORBIDDEN_COMMAND.test(title)) return 'reject';
  // A file tool writes only inside the workspace or a temp folder.
  const file = input.file_path ?? input.path ?? input.notebook_path;
  if (/^(Write|Edit|MultiEdit|NotebookEdit)$/.test(title) && typeof file === 'string') {
    const ok = [workspaceRoot, realpathSync(workspaceRoot), '/tmp/', '/private/tmp/', tmpdir(), realpathSync(tmpdir())]
      .some((dir) => dir && file.startsWith(dir));
    if (!ok) return 'reject';
  }
  return 'allow';
}
function option(ev, want) {
  const kinds = want === 'allow' ? ['allow_once', 'allow_always'] : ['reject_once', 'reject_always'];
  for (const kind of kinds) {
    const o = (ev.options ?? []).find((x) => x.kind === kind);
    if (o) return o.id;
  }
  return (ev.options ?? [])[0]?.id;
}

// ---- one run ------------------------------------------------------------

// The workspace lives outside this repository (an agent inside a checkout
// would read its git state and project files); it is copied here afterwards.
function seed(task, dir, key, sub) {
  // A deck PowerPoint opens must sit where PowerPoint may save (task k): the
  // folder other sessions' acceptance harness uses too, so the folder and the
  // deck carry the label, the agent and the run.
  const ws = task.powerpoint ? join(PPT_WORK, `a3e-${LABEL}-${AGENT}-${key}`) : join(HOME, 'w', key);
  rmSync(ws, { recursive: true, force: true });
  const before = join(dir, 'before');
  mkdirSync(ws, { recursive: true });
  mkdirSync(before, { recursive: true });
  for (const [name, from] of Object.entries(task.files ?? {})) {
    cpSync(resolve(HERE, from), join(ws, sub(name)));
    cpSync(resolve(HERE, from), join(before, sub(name)));
  }
  if (SKILL === 'bundled') {
    // The agent bundle's skills, all of them, where each agent reads project skills.
    cpSync(join(REPO, 'agent/skills'), join(ws, AGENT === 'claude' ? '.claude/skills' : '.agents/skills'), { recursive: true });
  }
  if (SKILL === 'tree' && AGENT === 'claude') {
    cpSync(join(REPO, 'agent/skills/decks'), join(ws, '.claude/skills/decks'), { recursive: true });
    writeFileSync(
      join(ws, '.claude/settings.json'),
      JSON.stringify({ enabledPlugins: { 'decks@chimaera-plugin-pptx': false } }, null, 2),
    );
  }
  if (SKILL === 'tree' && AGENT === 'codex') {
    // Codex reads project skills from .agents/skills.
    cpSync(join(REPO, 'agent/skills/decks'), join(ws, '.agents/skills/decks'), { recursive: true });
  }
  return ws;
}

async function runOne(taskId, n) {
  const task = TASKS[taskId];
  if (task.powerpoint && NO_POWERPOINT) { log(`${taskId}: needs PowerPoint, skipped (--no-powerpoint)`); return; }
  const dir = join(OUT, `${taskId}-${AGENT}-${n}`);
  rmSync(dir, { recursive: true, force: true });
  // Task k's deck is named per run: two k runs at once must never close each other's deck.
  const deckName = task.powerpoint ? `a3e-${LABEL}-${AGENT}-${n}-seminar.pptx` : '';
  const sub = (s) => (deckName ? s.replaceAll('{deck}', deckName) : s);
  const root = seed(task, dir, `${taskId}-${n}`, sub);
  workspaceRoot = root;
  const events = join(dir, 'events.jsonl');
  const hashes = join(dir, 'hashes.jsonl');
  const titles = new Map();
  const meta = {
    task: taskId, agent: AGENT, run: n, label: LABEL, model: MODEL || 'agent default', skill: SKILL,
    started: new Date().toISOString(), turns: [], permissions: [], cost_usd: 0, tool_calls: 0, status: 'ok',
    texts: TEXTS, ...(task.ask ? { ask: true } : {}),
  };
  hashDecks(root, hashes, { at: 'start' });
  meta.files = { start: listFiles(root).files };

  const ws = await api('POST', '/api/v1/workspaces', { root });
  await api('PUT', `/api/v1/workspaces/${ws.id}/plugins/pptx`, { on: true });
  const session = await api('POST', '/api/v1/sessions', {
    workspace_id: ws.id, kind: 'agent', agent: AGENT, ui: 'chat', name: `eval ${taskId}`,
    ...(MODEL ? { model: MODEL } : {}),
  });
  log(`${taskId}-${AGENT}-${n}: session ${session.id}`);

  const sock = new WebSocket(`${base.replace('http', 'ws')}/ws/chat/${session.id}`);
  const queue = [];
  let wake = () => {};
  const push = (frame) => { queue.push(frame); wake(); };
  sock.onopen = () => sock.send(JSON.stringify({ type: 'auth', token, last_seq: 0 }));
  sock.onmessage = (m) => {
    const f = JSON.parse(m.data);
    if (f.type === 'ev') push(f);
    else if (f.type === 'batch') f.events.forEach(push);
    else if (f.type === 'exited' || f.type === 'error') push({ ev: f, seq: -1, ts: Date.now() });
  };
  sock.onclose = () => push({ ev: { type: 'socket_closed' }, seq: -1, ts: Date.now() });
  const next = async (ms) => {
    if (!queue.length) {
      await new Promise((r) => { wake = r; setTimeout(r, ms); });
    }
    return queue.shift();
  };
  const send = (cmd) => sock.send(JSON.stringify(cmd));

  // Wait for the driver's handshake, then run the turns.
  let ready = false;
  const until = async (deadline, onEvent) => {
    while (Date.now() < deadline) {
      const f = await next(Math.min(5000, deadline - Date.now()));
      if (!f) continue;
      appendFileSync(events, JSON.stringify(f) + '\n');
      const done = await onEvent(f.ev, f);
      if (done) return done;
    }
    return 'timeout';
  };
  const boot = await until(Date.now() + 90_000, (ev) => {
    if (ev.type === 'init') {
      meta.init = { model: ev.model, agent_version: ev.agent_version, mode: ev.current_mode, native: ev.native_session_id };
      return 'init';
    }
    if (ev.type === 'exited' || ev.type === 'socket_closed' || (ev.type === 'error' && ev.fatal)) return 'dead';
    return null;
  });
  ready = boot === 'init';
  if (!ready) meta.status = `no handshake (${boot})`;
  else await until(Date.now() + SETTLE_MS, () => null);

  // Task k: PowerPoint opens the deck before the turn (powerpoint.py, the
  // acceptance harness's rules). If it cannot, no turn is sent.
  const held = task.powerpoint ? join(root, sub(task.powerpoint.deck)) : '';
  if (ready && held) {
    meta.powerpoint = { deck: deckName, hold: ppt('hold', held) };
    if (!meta.powerpoint.hold.ok) { meta.status = `powerpoint: ${meta.powerpoint.hold.problem}`; ready = false; }
  }
  // The baseline of the file checks, with "start": what the CLI's start (and
  // PowerPoint's hold) put in the workspace before the agent is asked anything.
  if (ready) hashDecks(root, hashes, { at: 'ready' });

  for (let t = 0; ready && t < task.turns.length; t++) {
    const turn = { prompt: sub(task.turns[t]), reply: '', started: Date.now() };
    let working = 0;
    let fanned = false;
    send({ type: 'send', blocks: [{ type: 'text', text: turn.prompt }] });
    const deadline = Date.now() + task.minutes * 60_000;
    const onTurn = (ev) => {
      switch (ev.type) {
        case 'message_chunk': turn.reply += ev.text; break;
        case 'tool_call_update':
          if (ev.status === 'completed' || ev.status === 'failed') {
            hashDecks(root, hashes, { id: ev.id, title: titles.get(ev.id) ?? '', status: ev.status });
          }
          break;
        case 'tool_call':
          titles.set(ev.id, ev.title ?? '');
          meta.tool_calls += 1;
          // A paragraph break between what the agent said before and after a tool.
          if (turn.reply && !turn.reply.endsWith('\n\n')) turn.reply += '\n\n';
          if (meta.tool_calls > MAX_TOOL_CALLS) { send({ type: 'interrupt' }); meta.status = 'tool cap'; }
          break;
        case 'tool_render_data': {
          // A call's result comes as the same event without a name: not a call.
          const call = `${ev.name ?? ''} ${JSON.stringify(ev.input ?? {})}`;
          if (STOP_ON && ev.name && !meta.stopped_on && STOP_ON.test(call)) {
            meta.stopped_on = call.slice(0, 2000);
            send({ type: 'interrupt' });
          }
          break;
        }
        case 'permission_request': {
          const want = decide(ev);
          meta.permissions.push({ title: ev.title, preview: ev.input_preview, decision: want });
          send({ type: 'permission', request_id: ev.request_id, option_id: option(ev, want) });
          break;
        }
        case 'question_request': {
          // A question to the user: recorded, and answered with the first option
          // so the run can end (grading sees that it asked).
          meta.questions = [...(meta.questions ?? []), ev.questions];
          const answers = {};
          for (const q of ev.questions ?? []) answers[q.id] = [q.options?.[0]?.label ?? 'You choose'];
          send({ type: 'answer', request_id: ev.request_id, answers });
          break;
        }
        case 'elicitation_request':
          send({ type: 'elicitation', request_id: ev.request_id, action: 'decline', content: {} });
          break;
        case 'background_tasks':
          // Subagents the agent started and left working: its turn ends, and
          // it is called again when they report.
          working = (ev.tasks ?? []).filter((x) => x.status === 'running').length;
          break;
        case 'turn_completed':
          meta.cost_usd += ev.usage?.cost_usd ?? 0;
          // Several turns on one prompt: the numbers add up, the rest is the last turn's.
          turn.usage = turn.usage
            ? Object.fromEntries(Object.keys({ ...turn.usage, ...ev.usage }).map((k) => [k,
              typeof turn.usage[k] === 'number' && typeof ev.usage?.[k] === 'number' ? turn.usage[k] + ev.usage[k] : (ev.usage?.[k] ?? turn.usage[k])]))
            : ev.usage;
          // The prompt is answered only when nothing it started is still
          // working: an agent that fans out ends several turns on one prompt.
          if (working > 0) { fanned = true; meta.turns_while_subagents_worked = (meta.turns_while_subagents_worked ?? 0) + 1; break; }
          return 'completed';
        case 'turn_aborted': return `aborted (${ev.reason ?? ''})`;
        case 'exited': case 'socket_closed': return 'dead';
        case 'error': if (ev.fatal) return `error: ${ev.message}`; break;
        default:
      }
      return null;
    };
    let end = await until(deadline, onTurn);
    // The last subagent may report while the agent is in a turn: that turn
    // ends with nothing working, and the agent is called once more for the
    // report right after. That turn answers the prompt too (its last look at
    // the deck is in it), so a fan-out's end is a turn no other follows.
    while (end === 'completed' && fanned) {
      // Whatever comes before that turn starts (a permission asked, a
      // subagent's state) is handled as in a turn; only its start matters here.
      const again = await until(Math.min(deadline, Date.now() + 20_000), (ev) => {
        if (ev.type === 'turn_started') return 'again';
        const other = onTurn(ev);
        return other && other !== 'completed' ? other : null;
      });
      if (again !== 'again') { if (again !== 'timeout') end = again; break; }
      end = await until(deadline, onTurn);
    }
    turn.ended = Date.now();
    turn.end = end;
    meta.turns.push(turn);
    writeFileSync(join(dir, `reply-${t + 1}.md`), turn.reply);
    if (end === 'timeout') { send({ type: 'interrupt' }); meta.status = 'time cap'; await sleep(3000); break; }
    if (end !== 'completed') { meta.status = end; break; }
    // The matched call may have been the turn's last: no further turn is sent.
    if (meta.stopped_on) { meta.status = 'stopped'; break; }
    if (end === 'completed' && held && t === task.turns.length - 1) {
      // The person closes the deck in PowerPoint: what was queued must land
      // in the file within 20 s.
      const before = readFileSync(held);
      meta.powerpoint.release = ppt('release', held);
      hashDecks(root, hashes, { at: 'release' });
      const t0 = Date.now();
      meta.powerpoint.applied_after_s = null;
      while (Date.now() - t0 < 20_000) {
        if (!readFileSync(held).equals(before)) { meta.powerpoint.applied_after_s = (Date.now() - t0) / 1000; break; }
        await sleep(500);
      }
      // A write may land in two steps: let it settle before the deck is read.
      await sleep(2000);
    }
    // The workspace after this turn: its file list, and each deck as the turn
    // left it (turns/<n>/), for a task that grades a turn before the next one.
    meta.files[`turn${t + 1}`] = listFiles(root).files;
    if (task.turns.length > 1) {
      mkdirSync(join(dir, 'turns', String(t + 1)), { recursive: true });
      for (const f of readdirSync(root).filter((x) => x.endsWith('.pptx') && !x.startsWith('~$'))) {
        cpSync(join(root, f), join(dir, 'turns', String(t + 1), f));
      }
    }
    const between = task.between?.[t + 1];
    if (between) {
      // The person's edit: a moment after the turn, as a save from PowerPoint would land.
      await sleep(1500);
      const r = spawnSync('python3', [join(HERE, between[0]), join(root, between[1])], { encoding: 'utf8' });
      meta.between = (r.stdout + r.stderr).trim();
      // The deck as the person left it: what grade.py holds the agent's turn 2 to.
      mkdirSync(join(dir, 'person'), { recursive: true });
      cpSync(join(root, between[1]), join(dir, 'person', between[1]));
      hashDecks(root, hashes, { at: 'person' });
      await sleep(1500);
    }
  }

  // What the plugin says about each deck the agent left, and when the agent
  // last wrote it (the grader asks whether it looked at the deck after that).
  if (held && meta.powerpoint?.hold?.ok && !meta.powerpoint.release) {
    // The turn did not end: the deck is still open in PowerPoint. Close it.
    meta.powerpoint.release = ppt('release', held);
  }
  const post = {};
  meta.decks = {};
  for (const f of readdirSync(root).filter((x) => x.endsWith('.pptx') && !x.startsWith('~$'))) {
    meta.decks[f] = Math.round(statSync(join(root, f)).mtimeMs);
    post[f] = await inspectDeck(join(root, f), `${taskId}-${AGENT}-${n}-${f}`, join(dir, 'pictures', f.replace(/\.pptx$/, '')));
  }
  writeFileSync(join(dir, 'post.json'), JSON.stringify(post, null, 2));

  sock.close();
  await api('DELETE', `/api/v1/sessions/${session.id}`).catch(() => {});
  await api('DELETE', `/api/v1/workspaces/${ws.id}`).catch(() => {});
  cpSync(root, join(dir, 'ws'), {
    recursive: true,
    filter: (src) => !/\/(\.venv|venv|node_modules|__pycache__|\.git)(\/|$)/.test(src),
  });
  if (task.powerpoint) rmSync(root, { recursive: true, force: true });
  saveNative(meta.init?.native, dir);
  meta.ended = new Date().toISOString();
  writeFileSync(join(dir, 'meta.json'), JSON.stringify(meta, null, 2));
  // A question (--ask) and a run stopped at the asked step (--stop-on) answer
  // by their transcript: no grader applies, and none is run.
  const g = task.ask || meta.stopped_on
    ? { stdout: task.ask ? 'not graded (a question)' : 'not graded (stopped at the asked step)' }
    : spawnSync('python3', [join(HERE, 'grade.py'), dir], { encoding: 'utf8' });
  log(`${taskId}-${AGENT}-${n}: ${meta.status}, ${meta.tool_calls} tools, $${meta.cost_usd.toFixed(2)} · ${g.stdout.trim().split('\n').pop()}`);
}

// The agent's own transcript (every tool call with its exact input), copied
// beside the journal. A Claude transcript's project folder exists only
// because of this run, so it is removed again from the user's ~/.claude.
function saveNative(id, dir) {
  if (!id) return;
  const find = (top, depth) => {
    if (depth < 0 || !existsSync(top)) return null;
    for (const e of readdirSync(top, { withFileTypes: true })) {
      const p = join(top, e.name);
      if (e.isFile() && e.name.endsWith('.jsonl') && e.name.includes(id)) return p;
      if (e.isDirectory()) { const hit = find(p, depth - 1); if (hit) return hit; }
    }
    return null;
  };
  if (AGENT === 'claude') {
    const file = find(join(homedir(), '.claude/projects'), 1);
    if (!file) return;
    cpSync(file, join(dir, 'native.jsonl'));
    // Subagents the session started keep transcripts of their own, beside
    // the session's: what each of them called is only there.
    const subs = join(file.replace(/\.jsonl$/, ''), 'subagents');
    if (existsSync(subs)) {
      mkdirSync(join(dir, 'subagents'), { recursive: true });
      for (const f of readdirSync(subs).filter((n) => n.endsWith('.jsonl'))) cpSync(join(subs, f), join(dir, 'subagents', f));
    }
    if (dirname(file).includes(`pptx-evals-${process.pid}-w-`) || dirname(file).includes(`a3e-${LABEL}-`)) {
      rmSync(dirname(file), { recursive: true, force: true });
    }
  } else if (AGENT === 'codex') {
    const file = find(join(homedir(), '.codex/sessions'), 4);
    if (file) cpSync(file, join(dir, 'native.jsonl'));
  }
}

// ---- real PowerPoint (powerpoint.py) ------------------------------------

function ppt(cmd, file) {
  const r = spawnSync('python3', [join(HERE, 'powerpoint.py'), cmd, file], { encoding: 'utf8', timeout: 15 * 60_000 });
  const last = (r.stdout || '').trim().split('\n').pop();
  try { return JSON.parse(last); } catch { return { ok: false, problem: `powerpoint.py ${cmd}: ${(r.stderr || r.stdout || '').trim().slice(-300)}` }; }
}

// ---- several writers (--writers): N sessions on one deck -----------------

// One JSON-RPC call to one session's own MCP endpoint: that session is the
// caller the plugin sees (it keeps what each session last read of a deck).
async function rpcAt(url, method, params) {
  const res = await fetch(url, {
    method: 'POST',
    headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream' },
    body: JSON.stringify({ jsonrpc: '2.0', id: ++rpcId, method, params }),
  });
  let body = await res.text();
  if (/^(event|data):/.test(body)) body = body.split('\n').filter((l) => l.startsWith('data:')).pop().slice(5);
  const parsed = JSON.parse(body);
  if (parsed.error) return { content: [{ type: 'text', text: `JSON-RPC error: ${JSON.stringify(parsed.error)}` }], isError: true, rpcError: true };
  return parsed.result ?? {};
}

// An answer that says to call again (an SVG's PNG being made, slides still
// rendering, a large deck being copied) is asked again until it is final;
// the waits are counted and the time is the whole call's.
const CALL_AGAIN = /call (deck_edit|render_slides|deck_read) again|again in a (few seconds|moment)|still rendering/;

// N sessions in a workspace at `root`, each with a sleeper for an agent.
async function sleeperSessions(root, n) {
  const fake = join(HOME, 'sleeper.sh');
  writeFileSync(fake, '#!/bin/sh\nexec sleep 100000\n', { mode: 0o755 });
  await api('PUT', '/api/v1/settings', { 'agents.claude.path': fake });
  try {
    const ws = await api('POST', '/api/v1/workspaces', { root });
    await api('PUT', `/api/v1/workspaces/${ws.id}/plugins/pptx`, { on: true });
    const sessions = [];
    for (let i = 0; i < n; i++) {
      const s = await api('POST', '/api/v1/sessions', { workspace_id: ws.id, kind: 'agent', agent: 'claude', name: `writer ${i}` });
      const cfg = join(HOME, `run/agents/${s.id}-mcp.json`);
      for (let k = 0; k < 100 && !existsSync(cfg); k++) await sleep(100);
      sessions.push({ id: s.id, url: Object.values(JSON.parse(readFileSync(cfg, 'utf8')).mcpServers)[0].url });
    }
    return { wsId: ws.id, sessions };
  } finally {
    await api('PUT', '/api/v1/settings', {});
  }
}

// What one answer told its caller, read from its words only.
function classify(tool, text, isError) {
  const first = text.split('\n').find((l) => l.trim() && !/^Changed since your last look|^- |^Any of these you did not make/.test(l)) ?? '';
  let status = 'answered';
  if (tool === 'deck_edit') {
    if (/: (\d+ changes?|a new deck .*) written\.|^Undone:/m.test(text)) status = 'written';
    else if (/queued and will be applied|queued behind them/.test(text)) status = 'queued';
    else if (/: nothing to write \(0 changes applied\)/.test(text)) status = 'not applied';
    else if (isError || /nothing was written|Nothing was written|^Not undone|nothing to undo|no deck_edit of .* to undo/im.test(text)) status = 'refused';
  } else if (isError) status = 'error';
  const lines = text.split('\n');
  let changedLines = 0;
  if (text.startsWith('Changed since your last look')) {
    // The block ends with its closing sentence, or, when it is the one line
    // about other agents' slides, with the empty line after it.
    const end = lines.findIndex((l) => l.startsWith('Any of these you did not make'));
    const blank = lines.findIndex((l) => !l.trim());
    changedLines = end >= 0 ? end + 1 : blank < 0 ? lines.length : blank;
  }
  return {
    status,
    first: first.slice(0, 300),
    changed_lines: changedLines,
    changed_items: changedLines ? lines.slice(1, changedLines - 1).filter((l) => l.startsWith('- ')).length : 0,
    changed_more: /^- and (\d+) more$/m.exec(text)?.[1] ? Number(/^- and (\d+) more$/m.exec(text)[1]) : 0,
    not_rendered_line: /\nNot rendered since this change: [^\n]*\n?$/.test(text) || /^Not rendered since this change: [^\n]*\n?$/.test(text),
    left_out: /^Not applied|left out|since your last look/m.test(text.slice(changedLines ? lines.slice(0, changedLines).join('\n').length : 0)),
    asked_to_read: /call deck_read \{[^}]*\} first|Read it again \(deck_read\)/.test(text),
    chars: text.length,
  };
}

// The toolkit a --writers script gets, for one N.
function writersKit({ n, root, sessions, out }) {
  mkdirSync(out, { recursive: true });
  const callsFile = join(out, 'calls.jsonl');
  const answersDir = join(out, 'answers');
  mkdirSync(answersDir, { recursive: true });
  let seq = 0;
  const kitLog = (...a) => {
    log(`[n=${n}]`, ...a);
    appendFileSync(join(out, 'log.txt'), `${new Date().toISOString()} ${a.join(' ')}\n`);
  };
  const ctx = { round: '', burst: '' };
  const writers = sessions.map((s, i) => ({
    i,
    session: s.id,
    async call(tool, args, tag = '') {
      const id = ++seq;
      const t0 = Date.now();
      let result;
      let waits = 0;
      for (;;) {
        try { result = await rpcAt(s.url, 'tools/call', { name: tool, arguments: args }); } catch (err) {
          result = { content: [{ type: 'text', text: `transport error: ${err.message}` }], isError: true, transport: true };
        }
        const text = (result.content ?? []).filter((c) => c.type === 'text').map((c) => c.text).join('\n');
        if (!CALL_AGAIN.test(text) || waits >= 90 || result.transport) break;
        waits += 1;
        await sleep(2000);
      }
      const t1 = Date.now();
      const text = (result.content ?? []).filter((c) => c.type === 'text').map((c) => c.text).join('\n');
      const isError = Boolean(result.isError);
      const told = classify(tool, text, isError);
      const rec = { id, writer: i, session: s.id, round: ctx.round, burst: ctx.burst, tag, tool, args, t0, t1, ms: t1 - t0, waits, isError, ...told };
      const file = `${String(id).padStart(5, '0')}-w${String(i).padStart(2, '0')}-${tool}.txt`;
      writeFileSync(join(answersDir, file), `${tool} ${JSON.stringify(args)}\n--- writer ${i} (${s.id}) · ${rec.ms} ms · isError ${isError} · ${told.status}\n${text}`);
      appendFileSync(callsFile, JSON.stringify({ ...rec, answer: file }) + '\n');
      return { ...rec, text };
    },
  }));
  return {
    n,
    root,
    out,
    writers,
    label: LABEL,
    // A deck held in PowerPoint must be named a3e-* and sit in PowerPoint's
    // folder: the workspace is there unless --no-powerpoint.
    powerpoint: !NO_POWERPOINT,
    prefix: NO_POWERPOINT ? '' : `a3e-${LABEL}-n${n}-`,
    log: kitLog,
    sleep,
    // Names the round and burst every following call is recorded under.
    at(round, burst = '') { ctx.round = round; ctx.burst = String(burst); },
    hold: (file) => ppt('hold', file),
    release: (file) => ppt('release', file),
    // The plugin's verdict on a finished deck, through the inspector's own
    // session and workspace (render, check_deck, deck_read), with isError.
    async verdict(file, name, pictures) {
      cpSync(file, join(inspectRoot, name));
      const ask = async (tool, args) => {
        let r;
        for (let k = 0; k < 40; k++) {
          r = await rpcAt(inspectUrl, 'tools/call', { name: tool, arguments: args });
          const t = (r.content ?? []).filter((c) => c.type === 'text').map((c) => c.text).join('\n');
          if (!CALL_AGAIN.test(t) && !/so far/.test(t)) return { text: t, isError: Boolean(r.isError) };
          await sleep(2000);
        }
        return { text: 'no final answer after 80 s', isError: true };
      };
      const render = await ask('render_slides', { path: name });
      const drawn = /Every slide's picture: (.+)\/slide-NNN\.png/.exec(render.text)?.[1];
      if (pictures && drawn && existsSync(drawn)) {
        mkdirSync(pictures, { recursive: true });
        for (const f of readdirSync(drawn).filter((x) => /^(sheet-\d+)\.png$/.test(x))) cpSync(join(drawn, f), join(pictures, f));
      }
      return { render, check: await ask('check_deck', { path: name }), read: await ask('deck_read', { path: name }) };
    },
    // Keeps a finished round where powerpoint.py accept finds it:
    // <out>/../n<N>-<round>/{meta.json, ws/<deck>}.
    roundDir(round) {
      const dir = join(OUT, `n${n}-${round}`);
      rmSync(dir, { recursive: true, force: true });
      mkdirSync(join(dir, 'ws'), { recursive: true });
      return dir;
    },
    python(script, ...args) {
      const r = spawnSync('python3', [script, ...args], { encoding: 'utf8', maxBuffer: 64 << 20 });
      return { code: r.status, stdout: r.stdout, stderr: r.stderr };
    },
  };
}

async function runWriters() {
  const scenario = (await import(pathToFileURL(resolve(WRITERS)).href)).default;
  if (typeof scenario !== 'function') throw new Error(`${WRITERS}: its default export must be a function (kit) => …`);
  for (const n of WRITER_NS) {
    const root = NO_POWERPOINT ? join(HOME, 'writers', `n${n}`) : join(PPT_WORK, `a3e-${LABEL}-n${n}`);
    rmSync(root, { recursive: true, force: true });
    mkdirSync(root, { recursive: true });
    const { wsId, sessions } = await sleeperSessions(root, n);
    log(`writers: N=${n}, workspace ${root}, sessions ${sessions.map((s) => s.id).join(' ')}`);
    try {
      await scenario(writersKit({ n, root, sessions, out: join(OUT, `n${n}`) }));
    } catch (err) {
      log(`writers N=${n}: the script stopped: ${err.stack ?? err.message}`);
      appendFileSync(join(OUT, `n${n}`, 'log.txt'), `SCRIPT STOPPED: ${err.stack ?? err.message}\n`);
    } finally {
      for (const s of sessions) await api('DELETE', `/api/v1/sessions/${s.id}`).catch(() => {});
      await api('DELETE', `/api/v1/workspaces/${wsId}`).catch(() => {});
      cpSync(root, join(OUT, `n${n}`, 'ws-end'), { recursive: true });
      if (!NO_POWERPOINT) rmSync(root, { recursive: true, force: true });
    }
  }
}

// ---- main ----------------------------------------------------------------

process.on('SIGINT', async () => { await stopDaemon(); process.exit(130); });
try {
  mkdirSync(OUT, { recursive: true });
  await startDaemon();
  await startInspector();
  await warmPlugin();
  TEXTS = await textsGiven();
  log(`texts ${TEXTS.sha.slice(0, 10)} (tools ${String(TEXTS.tools).slice(0, 8)}, instructions ${String(TEXTS.instructions).slice(0, 8)}, guide ${String(TEXTS.guide).slice(0, 8)}, skill ${String(TEXTS.skill).slice(0, 8)}, kit ${String(TEXTS.kit).slice(0, 8)})`);
  if (INSPECT) {
    for (const f of readdirSync(resolve(INSPECT)).filter((x) => x.endsWith('.pptx') && !x.startsWith('~$')).sort()) {
      const to = join(OUT, f.replace(/\.pptx$/, ''));
      mkdirSync(to, { recursive: true });
      const said = await inspectDeck(join(resolve(INSPECT), f), f, join(to, 'pictures'));
      for (const [k, v] of Object.entries(said)) writeFileSync(join(to, `${k}.txt`), v);
      log(`${f}: ${said.check.split('\n')[0]}`);
    }
    TASK_IDS.length = 0;
  }
  if (PROBE) {
    const probe = JSON.parse(readFileSync(resolve(PROBE), 'utf8'));
    for (const [name, from] of Object.entries(probe.files ?? {})) cpSync(resolve(dirname(resolve(PROBE)), from), join(inspectRoot, name));
    const answers = [];
    for (const c of probe.calls ?? []) {
      const t = Date.now();
      // {"http": "DELETE", "path": "/api/v1/…"}: a call to the daemon itself
      // (a person's Remove click on a pack), its answer kept like a tool's.
      // {"ls": "tools"}: what is on disk in the plugin's tools folder now.
      if (c.ls !== undefined) {
        if (c.http || c.tool) throw new Error('a probe call is one of {"ls"}, {"http", "path"} or {"tool", "args"}');
        const text = toolsOnDisk();
        answers.push({ ls: c.ls, ms: 0, text });
        log(`on disk:\n${text}`);
        continue;
      }
      if (c.http) {
        if (c.tool) throw new Error('a probe call is one of {"ls"}, {"http", "path"} or {"tool", "args"}');
        let text;
        try { text = JSON.stringify(await api(c.http, c.path)); } catch (err) { text = `refused: ${err.message}`; }
        answers.push({ http: c.http, path: c.path, ms: Date.now() - t, text });
        log(`${c.http} ${c.path}: ${text.slice(0, 110)} (${Date.now() - t} ms)`);
        continue;
      }
      let text = await inspect(c.tool, c.args ?? {});
      // A call that waits for a job (a picture being made) is asked again.
      for (let i = 0; i < 30 && /call deck_edit again|again in a|still rendering/.test(text); i++) {
        await sleep(2000);
        text = await inspect(c.tool, c.args ?? {});
      }
      answers.push({ tool: c.tool, args: c.args ?? {}, ms: Date.now() - t, text });
      log(`${c.tool}: ${text.split('\n')[0].slice(0, 110)} (${Date.now() - t} ms)`);
    }
    writeFileSync(join(OUT, 'probe.json'), JSON.stringify(answers, null, 1));
    cpSync(inspectRoot, join(OUT, 'ws'), { recursive: true });
    // Pictures the answers refer to (output:…) live in the daemon's home: keep them.
    const out = join(HOME, 'cache/plugins/pptx');
    if (existsSync(out)) cpSync(out, join(OUT, 'output'), { recursive: true });
    TASK_IDS.length = 0;
  }
  if (WRITERS) {
    await runWriters();
    TASK_IDS.length = 0;
  }
  for (const id of TASK_IDS) {
    if (!TASKS[id]) throw new Error(`no task ${id}`);
    for (let n = FIRST; n < FIRST + RUNS; n++) {
      try { await runOne(id, n); } catch (err) { log(`${id}-${AGENT}-${n}: harness error: ${err.message}`); }
    }
  }
} finally {
  await stopDaemon();
}

// Every deck the runs left, through real PowerPoint one at a time (opened with
// no prompt, saved, closed), after the daemon is gone. Per run: powerpoint.json.
if (!INSPECT && !NO_POWERPOINT && (TASK_IDS.length || WRITERS)) {
  log('PowerPoint: opening every deck the runs left, one at a time');
  // An hour at most: the batch waits up to 10 minutes per foreign deck and
  // accept_compare's cargo has its own 30 minutes (powerpoint.py).
  const r = spawnSync('python3', [join(HERE, 'powerpoint.py'), 'accept', OUT, ...(CARGO ? ['--compare', CARGO] : [])],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], timeout: 60 * 60_000 });
  if (r.error) log(`PowerPoint: ${r.error.message}`);
  log(`PowerPoint: ${(r.stdout || '').trim().split('\n').pop()}`);
}
