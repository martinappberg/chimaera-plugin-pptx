// Several writers on ONE deck: the rounds (tests/writers/README.md).
//
//   CHIMAERA_BIN=… node tests/evals/run.mjs --writers tests/writers/rounds.mjs --n 2,6,12 --label writers
//
// run.mjs calls the default export once per N with a toolkit (writersKit in
// run.mjs): N writers, each a session of its own whose agent only sleeps, so
// every call is a separate caller of the plugin and nothing is billed. Each
// round makes its own synthetic deck with deck_edit (create from a theme, a
// shared title slide, two slides per writer), every writer reads it, and then
// all writers call at the same moment (Promise.all), each only on its own
// slides. Every write carries a unique marker text or name, so check.py can
// tell from the file whether each change answered as written is there exactly
// once and each change answered as refused is not.
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const CHECK = join(HERE, 'check.py');
// A writer that is refused does what the refusal says (deck_read, then the
// same call again), up to this many tries in all.
const MAX_TRIES = 10;
const BURSTS = { r0: 4, r1: 8, r2: 3, r3: 2, r4: 3, r5: 2, r6: 3, r8: 3, r9: 3, ra: 3, rt: 2, rf: 2 };
// The daemon admits at most 30 package writes a minute per plugin and
// workspace (chimaera's plugins/package.rs, WRITES_PER_MINUTE), counted per
// attempt. Bursts are paced so that one burst fits in what is left of the
// minute: otherwise the limit, not the writers' race, decides what lands.
// Round r0 is the one burst series that is NOT paced, to measure the limit.
const WRITES_PER_MINUTE = 30;
const RATE = /too many package writes/;

const pad = (x) => String(x).padStart(2, '0');
// [W03-R1-B02] or [W03-R1-B02-T]: unique per writer, round, burst and kind.
const mark = (i, r, b, kind = '') => `[W${pad(i)}-R${r}-B${pad(b)}${kind ? `-${kind}` : ''}]`;
const inches = (tenths) => tenths / 10;
const sha = (f) => createHash('sha256').update(readFileSync(f)).digest('hex');

export default async function rounds(kit) {
  const N = kit.n;
  const W = kit.writers;
  const all = [];
  const only = (process.env.WRITERS_ROUNDS ?? '').split(',').filter(Boolean);
  const want = (r) => !only.length || only.includes(r);
  // Every deck_edit that may reach a package write, by time (two for an
  // answer "keeps changing": the plugin tried twice).
  const writeTimes = [];
  const noteWrite = (c) => {
    if (RATE.test(c.text)) return;
    writeTimes.push(c.t1);
    if (/the file keeps changing/.test(c.text)) writeTimes.push(c.t1);
  };
  const recent = () => writeTimes.filter((t) => Date.now() - t < 61_000).length;
  // Waits until k more writes fit in the minute; returns the ms waited.
  async function pace(k) {
    const t0 = Date.now();
    while (recent() + k > WRITES_PER_MINUTE - 2) await kit.sleep(500);
    return Date.now() - t0;
  }

  // ---- per round: a deck, the writes and what they were told ----------------

  async function newDeck(round) {
    const path = `${kit.prefix}${round}.pptx`;
    await pace(1);
    kit.at(round, 'create');
    const ops = [{ op: 'create', theme: 'academic' }, { op: 'add_slide', layout: 'Title', title: 'Several writers', body: `${N} sessions, one deck` }];
    for (let i = 0; i < N; i++) {
      ops.push({ op: 'add_slide', layout: 'Title and Content', title: `Writer ${i} A`, body: ['one', 'two', 'three'] });
      ops.push({ op: 'add_slide', layout: 'Title and Content', title: `Writer ${i} B`, body: ['four', 'five', 'six'] });
    }
    const r = await W[0].call('deck_edit', { path, ops });
    noteWrite(r);
    if (r.status !== 'written') throw new Error(`${round}: the deck was not made: ${r.first}`);
    const ids = [...r.text.matchAll(/slide (\d+) added/g)].map((m) => Number(m[1]));
    if (ids.length !== 1 + 2 * N) throw new Error(`${round}: ${ids.length} slide ids in the answer`);
    const own = W.map((_, i) => ({ A: ids[1 + 2 * i], B: ids[2 + 2 * i], paras: 3 }));
    // Every writer reads it first, as an agent must (all at once: reads race too).
    kit.at(round, 'read');
    await Promise.all(W.map((w) => w.call('deck_read', { path })));
    const R = { round, path, file: join(kit.root, path), own, title: ids[0], writes: [], bursts: [], notes: [], extra: {} };
    R.exp = { text_once: [], text_absent: [], text_any: [], name_once: [], name_absent: [], name_any: [], checks: [] };
    return R;
  }

  // One write, retried the way the refusal says. Returns what landed.
  async function write(R, w, ops, info) {
    const calls = [];
    let reasons = [];
    for (let t = 1; t <= MAX_TRIES; t++) {
      const c = await w.call('deck_edit', { path: R.path, ops }, info.tag ?? '');
      calls.push(c);
      noteWrite(c);
      if (c.status === 'written' || c.status === 'queued') break;
      if (RATE.test(c.text)) {
        // "try again shortly": once the minute has room again (5 s at least).
        reasons.push('rate limit');
        await kit.sleep(5000);
        await pace(1);
        continue;
      }
      if (/jobs waiting; try again when one has run/.test(c.text)) {
        // The host's job queue is full (an SVG's PNG): "try again when one has run".
        reasons.push('job queue full');
        await kit.sleep(3000);
        continue;
      }
      const keeps = /the file keeps changing/.test(c.text);
      if (keeps || c.asked_to_read) {
        reasons.push(keeps ? 'keeps changing' : 'asked to read first');
        await w.call('deck_read', { path: R.path }, 'after a refusal');
        continue;
      }
      break;
    }
    const last = calls[calls.length - 1];
    const rec = {
      writer: w.i, ...info, status: last.status, tries: calls.length, reasons,
      refusals: calls.filter((c) => c.status === 'refused').map((c) => c.first),
      left_out: calls.some((c) => c.left_out),
      calls,
      text: last.text,
    };
    R.writes.push(rec);
    return rec;
  }

  // All writers at the same moment; fn(w, i) returns a write record or null.
  async function burst(R, b, fn, { paced = true } = {}) {
    const paced_ms = paced ? await pace(W.length) : 0;
    kit.at(R.round, b);
    const t0 = Date.now();
    const recs = (await Promise.all(W.map((w, i) => fn(w, i)))).filter(Boolean);
    const firsts = recs.map((r) => r.calls[0]).filter(Boolean);
    const b0 = Math.min(...firsts.map((c) => c.t0));
    const b1 = Math.max(...firsts.map((c) => c.t1));
    R.bursts.push({
      burst: b,
      paced_ms,
      writers: recs.length,
      wall_ms: Date.now() - t0,
      first_wall_ms: b1 - b0,
      first_sum_ms: firsts.reduce((s, c) => s + c.ms, 0),
      first_max_ms: Math.max(...firsts.map((c) => c.ms)),
      first_spread_ms: Math.max(...firsts.map((c) => c.t0)) - b0,
    });
    return recs;
  }

  // Which markers a write's outcome puts where in the expectations.
  function account(R, rec, texts = [], names = []) {
    const landed = rec.status === 'written' || rec.status === 'queued';
    if (landed && rec.left_out) R.notes.push(`writer ${rec.writer} burst ${rec.burst}: written with an operation left out: ${rec.text.split('\n').slice(0, 6).join(' | ')}`);
    const bucket = landed && !rec.left_out ? 'once' : landed ? 'any' : 'absent';
    R.exp[`text_${bucket}`].push(...texts);
    R.exp[`name_${bucket}`].push(...names);
    return landed && !rec.left_out;
  }

  function counts(R) {
    const r = kit.python(CHECK, R.file, '-');
    try { return JSON.parse(r.stdout).marker_counts ?? {}; } catch { return { error: r.stderr }; }
  }

  async function finish(R) {
    const dir = kit.roundDir(R.round);
    copyFileSync(R.file, join(dir, 'ws', R.path));
    writeFileSync(join(dir, 'expect.json'), JSON.stringify(R.exp, null, 1));
    const c = kit.python(CHECK, join(dir, 'ws', R.path), join(dir, 'expect.json'));
    let check;
    try { check = JSON.parse(c.stdout); } catch { check = { ok: false, structure: [`check.py: ${c.stderr.slice(-500)}`], expect: [] }; }
    writeFileSync(join(dir, 'check.json'), JSON.stringify(check, null, 1));
    const v = await kit.verdict(join(dir, 'ws', R.path), `n${N}-${R.path}`, join(dir, 'pictures'));
    writeFileSync(join(dir, 'plugin.json'), JSON.stringify(v, null, 1));
    const plugin = {
      check_deck_error: v.check.isError, check_deck_first: v.check.text.split('\n')[0],
      deck_read_error: v.read.isError, deck_read_first: v.read.text.split('\n')[0],
      render_error: v.render.isError, render_first: v.render.text.split('\n')[0],
    };
    const writes = R.writes.map(({ calls, text, ...w }) => ({ ...w, ms: calls.map((x) => x.ms), changed_lines: calls.map((x) => x.changed_lines), not_rendered_line: calls.map((x) => x.not_rendered_line) }));
    const summary = { n: N, round: R.round, deck: R.path, bursts: R.bursts, writes, notes: R.notes, extra: R.extra, check, plugin };
    writeFileSync(join(dir, 'meta.json'), JSON.stringify({ round: R.round, n: N, label: kit.label, writers: true }, null, 1));
    writeFileSync(join(dir, 'round.json'), JSON.stringify(summary, null, 1));
    all.push(summary);
    kit.log(`${R.round}: ${R.writes.length} writes, ${R.writes.filter((w) => w.status === 'written').length} written, ${R.writes.filter((w) => w.status === 'queued').length} queued, ${R.writes.filter((w) => w.status === 'refused').length} refused; check ${check.ok ? 'ok' : `FAILED: ${[...check.structure, ...check.expect].slice(0, 4).join(' / ')}`}; plugin check_deck ${plugin.check_deck_error ? 'ERROR' : 'ok'}, deck_read ${plugin.deck_read_error ? 'ERROR' : 'ok'}`);
  }

  // The R1 kind of write: append a marked paragraph to A's body and set it in
  // bold at a size; move B's body; retitle B. `ops` is what the call sends.
  function r1Ops(R, i, round, b, { box = true, title = true } = {}) {
    const o = R.own[i];
    const m = mark(i, round, b);
    const t = mark(i, round, b, 'T');
    const ops = [
      { op: 'set_text', shape: `${o.A}/3`, para: o.paras + 1, insert: true, text: m },
      { op: 'format_text', shape: `${o.A}/3`, paras: o.paras + 1, bold: true, size: 14 + (b % 6) },
    ];
    if (box) ops.push({ op: 'set_box', shape: `${o.B}/3`, x: inches(5 + b) });
    if (title) ops.push({ op: 'set_text', shape: `${o.B}/2`, text: t });
    return { ops, m, t };
  }
  async function r1Write(R, w, round, b, opts = {}) {
    const i = w.i;
    const o = R.own[i];
    const { ops, m, t } = r1Ops(R, i, round, b, opts);
    const rec = await write(R, w, ops, { burst: b, kind: 'append+format+box+title', markers: [m, t] });
    const ok = account(R, rec, [m]);
    if (ok) {
      o.paras += 1;
      (o.order ??= []).push(m);
      R.exp.checks.push({ kind: 'para_format', marker: m, size: 14 + (b % 6) });
      if (opts.box !== false) o.lastX = (5 + b) * 91440;
      if (opts.title !== false) { if (o.lastT) R.exp.text_any.push(o.lastT); o.lastT = t; }
    } else if (opts.title !== false) {
      R.exp[rec.status === 'refused' ? 'text_absent' : 'text_any'].push(t);
    }
    return rec;
  }
  function r1Checks(R, writers = W.map((w) => w.i)) {
    for (const i of writers) {
      const o = R.own[i];
      if (o.order?.length) R.exp.checks.push({ kind: 'order', slide: o.A, shape: 3, markers: o.order });
      if (o.lastT) { R.exp.text_once.push(o.lastT); R.exp.checks.push({ kind: 'title', slide: o.B, text: o.lastT }); }
      if (o.lastX !== undefined) R.exp.checks.push({ kind: 'box_x', slide: o.B, shape: 3, emu: o.lastX });
    }
  }

  // ---- 0: the R1 writes, burst after burst with no pacing: the rate limit ----
  if (want('r0')) {
    const R = await newDeck('r0');
    for (let b = 1; b <= BURSTS.r0; b++) await burst(R, b, (w) => r1Write(R, w, 0, b), { paced: false });
    r1Checks(R);
    await finish(R);
  }

  // ---- 1: set_text / format_text / set_box on existing slides ----------------
  if (want('r1')) {
    const R = await newDeck('r1');
    for (let b = 1; b <= BURSTS.r1; b++) await burst(R, b, (w) => r1Write(R, w, 1, b));
    r1Checks(R);
    await finish(R);
  }

  // ---- 2: add_slide after its own anchor, and @1 in the same call ------------
  if (want('r2')) {
    const R = await newDeck('r2');
    const added = W.map(() => []);
    for (let b = 1; b <= BURSTS.r2; b++) {
      await burst(R, b, async (w) => {
        const i = w.i;
        const m = mark(i, 2, b);
        const t = mark(i, 2, b, 'T');
        const rec = await write(R, w, [
          { op: 'add_slide', layout: 'Title and Content', after: R.own[i].A, title: t },
          { op: 'set_text', shape: '@1/3', text: m },
        ], { burst: b, kind: 'add_slide+@1', markers: [m, t] });
        if (account(R, rec, [m, t])) {
          const id = Number(/slide (\d+) added/.exec(rec.text)?.[1]);
          rec.new_slide = id;
          if (id) { added[i].unshift(id); R.exp.checks.push({ kind: 'slide_has', slide: id, marker: m }); }
          else R.notes.push(`writer ${i} burst ${b}: written, but the answer names no new slide id`);
        }
        return rec;
      });
    }
    // Each add_slide went right after the writer's anchor: newest first.
    W.forEach((w, i) => { if (added[i].length) R.exp.checks.push({ kind: 'slides_in_order', slides: [R.own[i].A, ...added[i]] }); });
    await finish(R);
  }

  // ---- 3: add_picture of an SVG (a PNG job, the call waits) and as shapes ----
  if (want('r3')) {
    const R = await newDeck('r3');
    for (let b = 1; b <= BURSTS.r3; b++) {
      await burst(R, b, async (w) => {
        const i = w.i;
        const p = mark(i, 3, b, 'P');
        const g = mark(i, 3, b, 'G');
        const label = mark(i, 3, b, 'L');
        // Different bytes per writer and burst: each needs its own PNG job.
        const hue = (i * 37 + b * 11) % 360;
        const pic = `w${pad(i)}-b${pad(b)}-plot.svg`;
        const drawing = `w${pad(i)}-b${pad(b)}-parts.svg`;
        writeFileSync(join(kit.root, pic), `<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300" viewBox="0 0 400 300"><rect width="400" height="300" fill="white"/><circle cx="${100 + i * 7}" cy="${150 + b * 9}" r="80" fill="hsl(${hue},60%,45%)"/><text x="200" y="40" font-size="24">${p}</text></svg>\n`);
        writeFileSync(join(kit.root, drawing), `<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200" viewBox="0 0 400 200"><g id="box-a"><rect x="10" y="40" width="150" height="80" fill="hsl(${hue},50%,60%)"/></g><g id="box-b"><rect x="230" y="40" width="150" height="80" fill="#ddd" stroke="#333"/></g><text x="20" y="170" font-size="20" fill="#000">${label}</text></svg>\n`);
        const rec = await write(R, w, [
          { op: 'add_picture', slide: R.own[i].A, file: pic, box: { x: 7, y: 2, w: 4, h: 3 }, name: p },
          { op: 'add_picture', slide: R.own[i].B, file: drawing, as: 'shapes', box: { x: 7, y: 2, w: 5, h: 2.5 }, name: g },
        ], { burst: b, kind: 'add_picture svg + as shapes', markers: [p, g, label] });
        rec.waits = rec.calls.map((c) => c.waits);
        if (account(R, rec, [label], [p, g, label])) R.exp.checks.push({ kind: 'svg_picture', name: p, svg: join(kit.root, pic) });
        return rec;
      });
    }
    await finish(R);
  }

  // ---- 4: add_effect / set_timeline on its own slides -------------------------
  if (want('r4')) {
    const R = await newDeck('r4');
    const effects = W.map(() => 0);
    const lastTimeline = W.map(() => 0);
    for (let b = 1; b <= BURSTS.r4; b++) {
      await burst(R, b, async (w) => {
        const i = w.i;
        const k = b;
        const timeline = Array.from({ length: k }, (_, j) => `${j + 1} click: fade-in #3 ¶${j + 1}`).join('\n');
        const rec = await write(R, w, [
          { op: 'add_effect', slide: R.own[i].A, effect: 'click: fade-in #3 0.5s' },
          { op: 'set_timeline', slide: R.own[i].B, timeline },
        ], { burst: b, kind: 'add_effect+set_timeline' });
        if (account(R, rec)) { effects[i] += 1; lastTimeline[i] = k; }
        return rec;
      });
    }
    W.forEach((w, i) => {
      R.exp.checks.push({ kind: 'clicks', slide: R.own[i].A, n: effects[i], why: 'one per add_effect answered as written' });
      R.exp.checks.push({ kind: 'clicks', slide: R.own[i].B, n: lastTimeline[i], why: 'the last set_timeline answered as written' });
    });
    await finish(R);
  }

  // ---- 5: duplicate_slide of its own slide ------------------------------------
  if (want('r5')) {
    const R = await newDeck('r5');
    const copies = W.map(() => []);
    for (let b = 1; b <= BURSTS.r5; b++) {
      await burst(R, b, async (w) => {
        const i = w.i;
        const m = mark(i, 5, b, 'D');
        const rec = await write(R, w, [
          { op: 'duplicate_slide', slide: R.own[i].B, keep_animation: false },
          { op: 'set_text', shape: '@1/2', text: m },
        ], { burst: b, kind: 'duplicate_slide+@1', markers: [m] });
        if (account(R, rec, [m])) {
          const id = Number(/slide (\d+) added/.exec(rec.text)?.[1]);
          rec.new_slide = id;
          if (id) { copies[i].unshift(id); R.exp.checks.push({ kind: 'slide_has', slide: id, marker: m }); }
        }
        return rec;
      });
    }
    W.forEach((w, i) => {
      R.exp.checks.push({ kind: 'title', slide: R.own[i].B, text: `Writer ${i} B` });
      if (copies[i].length) R.exp.checks.push({ kind: 'slides_in_order', slides: [R.own[i].B, ...copies[i]] });
    });
    await finish(R);
  }

  // ---- 6: one writer deletes or moves its own slide while the others write ----
  if (want('r6')) {
    const R = await newDeck('r6');
    const moves = [
      { op: 'delete_slide', slide: R.own[0].B },
      { op: 'move_slide', slide: R.own[0].A, after: 'end' },
      { op: 'move_slide', slide: R.own[0].A, after: 'start' },
    ];
    let deleted = false;
    let pos = null;
    for (let b = 1; b <= BURSTS.r6; b++) {
      await burst(R, b, async (w) => {
        if (w.i !== 0) return r1Write(R, w, 6, b, { box: false, title: false });
        const op = moves[(b - 1) % moves.length];
        const rec = await write(R, w, [op], { burst: b, kind: op.op });
        if (account(R, rec)) {
          if (op.op === 'delete_slide') deleted = true;
          else pos = op.after === 'start' ? 1 : -1;
        }
        return rec;
      });
    }
    if (deleted) R.exp.checks.push({ kind: 'slide_absent', slide: R.own[0].B });
    if (pos !== null) R.exp.checks.push({ kind: 'slide_position', slide: R.own[0].A, pos });
    r1Checks(R, W.slice(1).map((w) => w.i));
    await finish(R);
  }

  // ---- 7: undo by one writer after others wrote --------------------------------
  if (want('r7')) {
    const R = await newDeck('r7');
    const w0 = W[0];
    const others = W.slice(1);
    const undos = [];
    // One append by one writer, counted in R.exp later from the deck itself.
    const appended = [];
    // The name of writer 0's own last edit, as its answer's Undo line gave
    // it: an agent takes an edit back by sending that line (a build that
    // names no edit gets `undo: true` alone, as it expects).
    let mine = null;
    const append = async (w, b, tag) => {
      // The paragraphs there now: an undo may have taken one of this
      // writer's away, so the count is read from the file, not remembered.
      const have = counts(R);
      R.own[w.i].paras = 3 + Object.keys(have).filter((m) => m.startsWith(`[W${pad(w.i)}-R7-`)).length;
      const rec = await write(R, w, r1Ops(R, w.i, 7, b, { box: false, title: false }).ops, { burst: b, kind: `append (${tag})`, markers: [mark(w.i, 7, b)] });
      if (w === w0 && rec.status === 'written') mine = /"undo": true, "edit": "([0-9a-f]{8,})"/.exec(rec.text)?.[1] ?? null;
      if (rec.status === 'written' && !rec.left_out) appended.push({ m: mark(w.i, 7, b), writer: w.i, b });
      else if (rec.status === 'written') { R.exp.text_any.push(mark(w.i, 7, b)); R.notes.push(`r7 writer ${w.i} burst ${b}: written with an operation left out: ${rec.text.split('\n').filter((l) => /^  \d|^Not applied/.test(l)).join(' | ')}`); }
      else R.exp.text_absent.push(mark(w.i, 7, b));
      return rec;
    };
    // An undo refused with "Read the deck first … then undo" is followed the
    // way it says (deck_read, undo again), and that outcome recorded too.
    const undo = async (case_, b) => {
      const u = await undoOnce(case_, b);
      if (u.status === 'refused' && /Read the deck first/.test(u.first)) {
        await w0.call('deck_read', { path: R.path }, 'as the undo refusal says');
        u.after_reading = await undoOnce(`${case_}, then read and undone again`, b);
      }
      return u;
    };
    const undoOnce = async (case_, b) => {
      kit.at('r7', `${b}-undo`);
      const before = counts(R);
      const shaBefore = sha(R.file);
      await pace(1);
      const c = await w0.call('deck_edit', { path: R.path, undo: true, ...(mine ? { edit: mine } : {}) }, `undo ${case_}`);
      noteWrite(c);
      const after = counts(R);
      const vanished = Object.keys(before).filter((m) => !after[m]);
      const appeared = Object.keys(after).filter((m) => !before[m]);
      const u = {
        case: case_, status: c.status, first: c.first, ms: c.ms, file_changed: sha(R.file) !== shaBefore,
        vanished, appeared, vanished_writers: [...new Set(vanished.map((m) => Number(m.slice(2, 4))))],
      };
      undos.push(u);
      kit.log(`r7 ${case_}: undo by writer 0 → ${c.status}: ${c.first}; markers gone: ${vanished.join(' ') || 'none'}`);
      for (const m of vanished) { const a = appended.find((x) => x.m === m); if (a) a.undone = true; }
      return u;
    };
    // a: W0 writes, W1 writes, W0 undoes (the deck's last edit is W1's).
    kit.at('r7', 1);
    await append(w0, 1, 'a: writer 0 first');
    await append(others[0], 1, 'a: then writer 1');
    await undo('a: writer 0 undoes after writer 1 wrote', 1);
    // b: W0 writes, then every other writer at once, then W0 undoes.
    kit.at('r7', 2);
    await append(w0, 2, 'b: writer 0 first');
    await burst(R, 2, (w) => (w.i === 0 ? null : append(w, 2, 'b: the others at once')));
    await undo('b: writer 0 undoes after all the others wrote', 2);
    // c: W0 writes, then its undo races the others' writes.
    kit.at('r7', 3);
    await append(w0, 3, 'c: writer 0 first');
    kit.at('r7', '3-race');
    const race = await Promise.all([undo('c: writer 0 undoes while the others write', 3), ...others.map((w) => append(w, 3, 'c: racing the undo'))]);
    void race;
    // d: only W1 writes, then W0 (whose own last edit is long gone) undoes.
    kit.at('r7', 4);
    await append(others[0], 4, 'd: writer 1 alone');
    await undo('d: writer 0 undoes; the last edit is writer 1\'s', 4);
    // e: W0 writes, nobody else, W0 undoes: the case undo is made for.
    kit.at('r7', 5);
    await append(w0, 5, 'e: writer 0 alone');
    await undo('e: writer 0 undoes its own last edit', 5);
    for (const a of appended) R.exp[a.undone ? 'text_absent' : 'text_once'].push(a.m);
    R.extra.undos = undos;
    await finish(R);
  }

  // ---- 8: render_slides and deck_read by one session amid the others' writes --
  if (want('r8')) {
    const R = await newDeck('r8');
    const looks = [];
    for (let b = 1; b <= BURSTS.r8; b++) {
      await burst(R, b, async (w) => {
        if (w.i !== 0) return r1Write(R, w, 8, b);
        const tools = b === 1 ? ['render_slides'] : b === 2 ? ['deck_read'] : ['render_slides', 'deck_read', 'check_deck'];
        for (const tool of tools) {
          const c = await w.call(tool, { path: R.path }, 'amid the writes');
          looks.push({ burst: b, tool, isError: c.isError, ms: c.ms, waits: c.waits, first: c.first, changed_lines: c.changed_lines, chars: c.chars });
        }
        return null;
      });
    }
    r1Checks(R, W.slice(1).map((w) => w.i));
    R.extra.looks = looks;
    await finish(R);
  }

  // ---- a: renders at once, during writes --------------------------------------
  // Each writer changes its slides and at once asks for a render of them, by
  // id, while the others do the same or write: how long a render takes, how
  // often it answers "call again", whether any fails, and whether the
  // pictures are of the file with the writer's own change in it.
  if (want('ra')) {
    const R = await newDeck('ra');
    const renders = [];
    const render = async (w, b, tag, args) => {
      const o = R.own[w.i];
      const c = await w.call('render_slides', args ?? { path: R.path, slides: `id:${o.A},id:${o.B}` }, tag);
      const rec = {
        burst: b, writer: w.i, tag, ms: c.ms, waits: c.waits, isError: c.isError, first: c.first,
        pictures: (c.text.match(/!\[slides? \d+/g) ?? []).length, chars: c.chars,
        // The slides it shows at full size, as places in the deck ("Slide 4:").
        shown: (c.text.match(/^Slide (\d+):$/gm) ?? []).map((x) => Number(x.slice(6, -1))),
        said_changed: /changed while|drawn again|as it was/.test(c.text),
      };
      renders.push(rec);
      return rec;
    };
    // Whether this session's last render was of the file as it is now: with
    // nobody else writing, check_deck says "The file changed since you last
    // rendered it" exactly when it was not.
    const stale = async (w) => /The file changed since you last rendered it/.test((await w.call('check_deck', { path: R.path }, 'was the render of this file?')).text);
    // 0: a render of an older version is under way when a writer changes its
    // slide and asks for one. Writer 0 asks first (not awaited); writer 1
    // writes, then asks; nobody writes after that.
    kit.at('ra', 0);
    const first = render(W[0], 0, 'a render under way (whole deck)', { path: R.path });
    await new Promise((r) => setTimeout(r, 400));
    await r1Write(R, W[1], 10, 0);
    const mine = await render(W[1], 0, 'asked right after its own write, another render under way');
    mine.stale = await stale(W[1]);
    await first;
    kit.log(`ra 0: a render asked right after a write, with an older render under way: ${mine.ms} ms, ${mine.waits} "call again", ${mine.pictures} pictures, of the file ${mine.stale ? 'BEFORE its write (stale)' : 'with its write'}`);
    // 1 to 3: every writer writes; 4, then 8, then all of them render their
    // own slides at once, right after their write.
    for (let b = 1; b <= BURSTS.ra; b++) {
      const k = b === 1 ? 4 : b === 2 ? 8 : W.length;
      await burst(R, b, async (w) => {
        const rec = await r1Write(R, w, 10, b);
        if (w.i < k) await render(w, b, `own slides, ${Math.min(k, W.length)} at once, right after a write`);
        return rec;
      });
    }
    // Quiet again: each writer in turn writes, renders, and the render must be of that file.
    for (const w of W.slice(0, 4)) {
      kit.at('ra', 9);
      await r1Write(R, w, 10, 9);
      const rec = await render(w, 9, 'alone, right after its own write');
      rec.stale = await stale(w);
    }
    // All at once, the whole deck, nobody writing.
    kit.at('ra', 10);
    await Promise.all(W.map((w) => render(w, 10, 'whole deck, all at once, no writes', { path: R.path })));
    r1Checks(R);
    R.extra.renders = renders;
    const sum = (tag) => {
      const l = renders.filter((x) => tag(x));
      const ms = l.map((x) => x.ms).sort((a, b) => a - b);
      return { calls: l.length, failed: l.filter((x) => x.isError).length, no_pictures: l.filter((x) => !x.pictures).length,
        again_max: Math.max(0, ...l.map((x) => x.waits)), ms_median: ms[Math.floor(ms.length / 2)] ?? 0, ms_max: ms[ms.length - 1] ?? 0,
        stale: l.filter((x) => x.stale === true).length, checked_for_stale: l.filter((x) => x.stale !== undefined).length };
    };
    R.extra.render_summary = { during_writes: sum((x) => x.burst >= 1 && x.burst <= BURSTS.ra), alone: sum((x) => x.burst === 9), all_at_once: sum((x) => x.burst === 10), under_way: sum((x) => x.burst === 0 && x.writer === 1) };
    kit.log(`ra renders: ${JSON.stringify(R.extra.render_summary)}`);
    await finish(R);
  }

  // ---- t: strict turns, as agents run today -----------------------------------
  // Sessions take turns, none overlapping: one reads its slides, writes them,
  // renders one by id, and only then the next. How long is each answer, how
  // much of it is about the others, and is anything refused?
  if (want('rt')) {
    const R = await newDeck('rt');
    const turns = [];
    const cut = (c) => ({ chars: c.chars, changed_lines: c.changed_lines, ms: c.ms, waits: c.waits, isError: c.isError, first: c.first });
    for (let b = 1; b <= BURSTS.rt; b++) {
      for (const w of W) {
        await pace(1);
        kit.at('rt', `${b}-${w.i}`);
        const o = R.own[w.i];
        const read = await w.call('deck_read', { path: R.path, slides: `id:${o.A},id:${o.B}` }, 'its turn: its slides');
        const rec = await r1Write(R, w, 11, b);
        const render = await w.call('render_slides', { path: R.path, slides: `id:${o.A}` }, 'its turn: its slide');
        turns.push({
          burst: b, writer: w.i, status: rec.status, tries: rec.tries, reasons: rec.reasons,
          read: cut(read), edit: cut(rec.calls[rec.calls.length - 1]), render: cut(render),
          render_pictures: (render.text.match(/!\[slides? \d+/g) ?? []).length,
          // What the answers say about the others' work.
          others_line: /by other agents working on this deck/.test(read.text + rec.text + render.text),
        });
      }
    }
    r1Checks(R);
    const stat = (l) => { const v = l.slice().sort((x, y) => x - y); return { median: v[Math.floor(v.length / 2)] ?? 0, max: v[v.length - 1] ?? 0 }; };
    R.extra.turns = turns;
    R.extra.turn_summary = {
      turns: turns.length,
      refused_first: turns.filter((t) => t.tries > 1).length,
      not_written: turns.filter((t) => t.status !== 'written').length,
      read_errors: turns.filter((t) => t.read.isError).length,
      render_errors: turns.filter((t) => t.render.isError || !t.render_pictures).length,
      render_again: turns.filter((t) => t.render.waits).length,
      chars: { read: stat(turns.map((t) => t.read.chars)), edit: stat(turns.map((t) => t.edit.chars)), render: stat(turns.map((t) => t.render.chars)) },
      changed_lines: { read: stat(turns.map((t) => t.read.changed_lines)), edit: stat(turns.map((t) => t.edit.changed_lines)), render: stat(turns.map((t) => t.render.changed_lines)) },
      ms: { read: stat(turns.map((t) => t.read.ms)), edit: stat(turns.map((t) => t.edit.ms)), render: stat(turns.map((t) => t.render.ms)) },
    };
    kit.log(`rt turns: ${JSON.stringify(R.extra.turn_summary)}`);
    await finish(R);
  }

  // ---- f: the fan-out by slide ids, and the end check ---------------------------
  // The way the guide says to fan out: the leading session made every slide
  // (newDeck: writer 0, alone) and each other session got the ids of its two.
  // They fill them at once, by id; in the second burst each also adds one
  // slide after its own and fills it in the same call. Then the leading
  // session runs the end check the guide names: deck_read's overview against
  // the plan, check_deck, and the contact sheet.
  if (want('rf')) {
    const R = await newDeck('rf');
    const added = W.map(() => null);
    const fillers = W.slice(1);
    for (let b = 1; b <= BURSTS.rf; b++) {
      await burst(R, b, async (w) => {
        if (w.i === 0) return null;
        if (b < BURSTS.rf) return r1Write(R, w, 12, b);
        const i = w.i;
        const { ops, m, t } = r1Ops(R, i, 12, b);
        const s = mark(i, 12, b, 'S');
        const sm = mark(i, 12, b, 'N');
        const n = ops.length;
        ops.push({ op: 'add_slide', layout: 'Title and Content', after: R.own[i].A, title: s });
        ops.push({ op: 'set_text', shape: `@${n + 1}/3`, text: sm });
        const rec = await write(R, w, ops, { burst: b, kind: 'fill + one more slide after its own', markers: [m, t, s, sm] });
        if (account(R, rec, [m, s, sm])) {
          const o = R.own[i];
          o.paras += 1;
          (o.order ??= []).push(m);
          o.lastX = (5 + b) * 91440;
          if (o.lastT) R.exp.text_any.push(o.lastT);
          o.lastT = t;
          added[i] = Number(/slide (\d+) added/.exec(rec.text)?.[1]) || null;
          if (added[i]) R.exp.checks.push({ kind: 'slide_has', slide: added[i], marker: sm });
        } else R.exp[rec.status === 'refused' ? 'text_absent' : 'text_any'].push(t);
        return rec;
      });
    }
    r1Checks(R, fillers.map((w) => w.i));
    // The plan as the leading session knows it: the ids it handed out, in the
    // talk's order, and the slide each filler reported adding after its first.
    const plan = [R.title];
    W.forEach((w, i) => { plan.push(R.own[i].A); if (added[i]) plan.push(added[i]); plan.push(R.own[i].B); });
    kit.at('rf', 'end-check');
    const lead = W[0];
    const t0 = Date.now();
    const read = await lead.call('deck_read', { path: R.path }, 'end check: the overview');
    const check = await lead.call('check_deck', { path: R.path }, 'end check');
    const sheet = await lead.call('render_slides', { path: R.path }, 'end check: the contact sheet');
    const rows = [...read.text.matchAll(/^slide (\d+) · position (\d+) · "([^"]*)"/gm)].map((m) => ({ id: Number(m[1]), pos: Number(m[2]), title: m[3] }));
    const titles = Object.fromEntries(rows.map((r) => [r.id, r.title]));
    const untitled = fillers.filter((w) => titles[R.own[w.i].B] !== R.own[w.i].lastT).map((w) => w.i);
    R.extra.end_check = {
      ms: Date.now() - t0,
      overview: { chars: read.chars, changed_lines: read.changed_lines, isError: read.isError, slides: rows.length },
      planned: plan.length,
      order_as_planned: JSON.stringify(rows.map((r) => r.id)) === JSON.stringify(plan),
      titles_as_reported: untitled.length === 0,
      others_line: /by other agents working on this deck/.test(read.text),
      check_deck: { chars: check.chars, isError: check.isError, first: check.first, nothing_to_fix: /Nothing to fix/.test(check.text) },
      contact_sheet: { chars: sheet.chars, isError: sheet.isError, waits: sheet.waits, ms: sheet.ms, first: sheet.first },
    };
    R.exp.checks.push({ kind: 'slides_in_order', slides: plan });
    kit.log(`rf end check: ${JSON.stringify(R.extra.end_check)}`);
    await finish(R);
  }

  // ---- 9: the same writes while real PowerPoint holds the deck ----------------
  if (want('r9')) {
    if (!kit.powerpoint) {
      kit.log('r9: skipped (--no-powerpoint)');
      all.push({ n: N, round: 'r9', skipped: '--no-powerpoint' });
    } else {
      const R = await newDeck('r9');
      const held = kit.hold(R.file);
      R.extra.hold = held;
      if (!held.ok) {
        kit.log(`r9: PowerPoint did not hold the deck: ${held.problem}; round skipped`);
        all.push({ n: N, round: 'r9', skipped: `PowerPoint: ${held.problem}` });
      } else {
        const shaHeld = sha(R.file);
        const queuedOrder = W.map(() => []);
        for (let b = 1; b <= BURSTS.r9; b++) {
          await burst(R, b, async (w) => {
            const i = w.i;
            const { ops, m } = r1Ops(R, i, 9, b, { box: true, title: false });
            const s = mark(i, 9, b, 'S');
            if (b === BURSTS.r9) ops.push({ op: 'add_slide', layout: 'Title and Content', after: R.own[i].A, title: s });
            let rec = await write(R, w, ops, { burst: b, kind: 'held: append+format+box (+add_slide)', markers: [m, s] });
            // Its own earlier append is only queued, so the file still has
            // fewer paragraphs: a writer does what the refusal says and sends
            // the append at the paragraph it names ("¶4 appends after the last").
            const named = /insert at ¶1 to ¶(\d+) \(¶\d+(, or "para": "end",)? appends after the last\)/.exec(rec.text);
            if (rec.status === 'refused' && named) {
              R.writes.pop();
              // "end" where the refusal offers it: after the last paragraph
              // as the deck is when the queue is applied, in the order
              // sent, with the look given in the same operation (a
              // paragraph number would be the queued ones' too). An older
              // build names only the number: an insert there lands before
              // the writer's own queued appends.
              const end = Boolean(named[2]);
              R.notes.push(`writer ${i} burst ${b}: its append at ¶${R.own[i].paras + 1} (after its own queued ones) was refused: "${rec.first}"; sent again at ${end ? '"end"' : `¶${named[1]}`} as the refusal says`);
              const look = ops.find((o) => o.op === 'format_text' && o.shape === `${R.own[i].A}/3`) ?? {};
              const again = end
                ? ops.filter((o) => !(o.op === 'format_text' && o.shape === `${R.own[i].A}/3`))
                  .map((o) => (o.op === 'set_text' && o.shape === `${R.own[i].A}/3` ? { ...o, para: 'end', bold: look.bold, size: look.size } : o))
                : ops.map((o) => (o.shape === `${R.own[i].A}/3` ? { ...o, ...(o.op === 'set_text' ? { para: Number(named[1]) } : { paras: Number(named[1]) }) } : o));
              const first = rec;
              rec = await write(R, w, again, { burst: b, kind: 'held: append at the paragraph the refusal named', markers: [m, s] });
              rec.calls.unshift(...first.calls);
              rec.tries += first.tries;
              rec.reasons.unshift('append refused: the file has fewer paragraphs than the queue makes');
            }
            if (account(R, rec, b === BURSTS.r9 ? [m, s] : [m])) {
              R.own[i].paras += 1;
              queuedOrder[i].push(m);
              R.exp.checks.push({ kind: 'para_format', marker: m, size: 14 + (b % 6) });
              R.own[i].lastX = (5 + b) * 91440;
            }
            return rec;
          });
        }
        // A look while held: reads still answer.
        kit.at('r9', 'held-read');
        const look = await W[N - 1].call('deck_read', { path: R.path }, 'while held');
        R.extra.read_while_held = { isError: look.isError, first: look.first };
        R.extra.file_unchanged_while_held = sha(R.file) === shaHeld;
        const tRelease = Date.now();
        const released = kit.release(R.file);
        R.extra.release = released;
        R.extra.release_took_ms = Date.now() - tRelease;
        // The queue applies by itself once PowerPoint lets go: wait for the
        // file to change from what PowerPoint held and then hold still for 3 s
        // (90 s at most). 0 means: it had changed when the release returned.
        const t0 = Date.now();
        let last = shaHeld;
        let changedAt = null;
        let stillSince = Date.now();
        while (Date.now() - t0 < 90_000) {
          await kit.sleep(500);
          const now = sha(R.file);
          if (now !== last) { last = now; stillSince = Date.now(); changedAt ??= (changedAt === null && Date.now() - t0 <= 600 ? 0 : Date.now() - t0); }
          if (changedAt !== null && Date.now() - stillSince > 3000) break;
        }
        R.extra.applied_after_ms = changedAt;
        // What each writer is told next.
        kit.at('r9', 'after-release');
        R.extra.after_release = [];
        for (const w of W) {
          const c = await w.call('deck_read', { path: R.path }, 'after the release');
          R.extra.after_release.push({ writer: w.i, isError: c.isError, first: c.first, applied_said: /queued changes were applied|could be applied|were applied after them/.test(c.text), lines: c.text.split('\n').slice(0, 4) });
        }
        W.forEach((w, i) => {
          if (queuedOrder[i].length) R.exp.checks.push({ kind: 'order', slide: R.own[i].A, shape: 3, markers: queuedOrder[i] });
          if (R.own[i].lastX !== undefined) R.exp.checks.push({ kind: 'box_x', slide: R.own[i].B, shape: 3, emu: R.own[i].lastX });
        });
        await finish(R);
      }
    }
  }

  mkdirSync(kit.out, { recursive: true });
  writeFileSync(join(kit.out, 'rounds.json'), JSON.stringify(all, null, 1));
}
