// Several writers on the LARGE synthetic deck (the failing run's size profile): each session
// writes its own slide at the same moment, reads and renders; the file is checked afterwards.
import { copyFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const LARGE = process.env.LARGE_DECK;
const CHECK = process.env.WRITERS_CHECK;
const pad = (x) => String(x).padStart(2, '0');

export default async function scenario(kit) {
  const W = kit.writers;
  const path = `${kit.prefix}large.pptx`;
  const file = join(kit.root, path);
  copyFileSync(LARGE, file);
  const reads = await Promise.all(W.map((w) => w.call('deck_read', { path }, 'first read, all at once')));
  const rows = [...reads[0].text.matchAll(/^slide (\d+) · position (\d+) · "([^"]*)"/gm)].map((m) => ({ id: Number(m[1]), pos: Number(m[2]) }));
  kit.log(`large deck: ${rows.length} slides in the overview; first reads ${reads.map((c) => `${c.ms} ms${c.isError ? ' ERROR ' + c.first : ''}`).join(', ')}`);
  if (!rows.length) throw new Error(reads[0].first);
  // Writer i owns the slide at position 2 + 2i; writer 0 also owns the 1 MiB slide (the middle one).
  const own = W.map((w) => rows[1 + 2 * w.i].id);
  const big = rows[Math.floor(rows.length / 2)].id;
  const exp = { text_once: [], text_absent: [], text_any: [], name_once: [], name_absent: [], name_any: [], checks: [] };
  const calls = [];
  const note = (w, b, kind, c, marker) => {
    calls.push({ writer: w.i, burst: b, kind, status: c.status, ms: c.ms, isError: c.isError, first: c.first, waits: c.waits, chars: c.chars, changed_lines: c.changed_lines });
    if (marker) exp[c.status === 'written' ? 'text_once' : 'text_absent'].push(marker);
  };
  const edit = async (w, b, kind, ops, marker) => {
    let c;
    for (let t = 0; t < 6; t++) {
      c = await w.call('deck_edit', { path, ops }, kind);
      if (c.status === 'written') break;
      if (/too many package writes|package bytes/.test(c.text)) { await kit.sleep(6000); continue; }
      if (/keeps changing/.test(c.text) || c.asked_to_read) { await w.call('deck_read', { path }, 'after a refusal'); continue; }
      break;
    }
    note(w, b, kind, c, marker);
    return c;
  };
  // The body has three paragraphs; an append is an insert after the last (this build has no "end").
  const paras = {};
  const next = (id) => (paras[id] ??= 3) + 1;
  for (let b = 1; b <= 3; b++) {
    kit.at('large', b);
    await Promise.all(W.map(async (w) => {
      const m = `[W${pad(w.i)}-R20-B${pad(b)}]`;
      const c = await edit(w, b, 'append to its slide', [{ op: 'set_text', shape: `${own[w.i]}/3`, para: next(own[w.i]), insert: true, text: m }], m);
      if (c.status === 'written') paras[own[w.i]] += 1;
      if (w.i === 0) {
        const mb = `[W00-R20-B${pad(b)}-BIG]`;
        const cb = await edit(w, b, 'rename on the 1 MiB slide + append', [{ op: "rename", shape: `${big}/3`, to: `Body ${b}` }, { op: 'set_text', shape: `${big}/3`, para: next(big), insert: true, text: mb }], mb);
        if (cb.status === 'written') paras[big] += 1;
      }
      if (b === 2) note(w, b, 'deck_read its slide', await w.call('deck_read', { path, slides: `id:${own[w.i]}` }, 'amid the writes'));
      if (b === 3 && w.i < 4) note(w, b, 'render its slide', await w.call('render_slides', { path, slides: `id:${own[w.i]}` }, 'amid the writes'));
    }));
  }
  kit.at('large', 'end');
  const check = await W[0].call('check_deck', { path }, 'end');
  note(W[0], 9, 'check_deck', check);
  const dir = kit.roundDir('large');
  writeFileSync(join(dir, 'expect.json'), JSON.stringify(exp, null, 1));
  const r = kit.python(CHECK, file, join(dir, 'expect.json'));
  let verdict; try { verdict = JSON.parse(r.stdout); } catch { verdict = { ok: false, structure: [r.stderr.slice(-400)], expect: [] }; }
  const by = (k) => calls.filter((c) => c.kind.startsWith(k));
  const ms = (l) => { const v = l.map((c) => c.ms).sort((a, b) => a - b); return `median ${v[Math.floor(v.length / 2)] ?? 0} ms, slowest ${v[v.length - 1] ?? 0} ms`; };
  const errs = calls.filter((c) => c.isError);
  kit.log(`large deck, ${W.length} writers: ${by('append').length + by('rename').length} edits (${calls.filter((c) => c.status === 'written').length} written), ${ms([...by('append'), ...by('rename')])}; reads ${ms(by('deck_read'))}; renders ${ms(by('render'))}; check_deck ${check.ms} ms "${check.first}"`);
  kit.log(`errors: ${errs.length}${errs.slice(0, 6).map((c) => `\n    w${c.writer} b${c.burst} ${c.kind}: ${c.first}`).join('')}`);
  kit.log(`file check: ${verdict.ok ? 'ok' : 'FAILED ' + [...(verdict.structure ?? []), ...(verdict.expect ?? [])].slice(0, 5).join(' / ')}`);
  return [{ n: kit.n, round: 'large', calls, check: verdict }];
}
