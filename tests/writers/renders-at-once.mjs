// Two (or more) sessions ask for a render of ONE deck at the same moment, each for a slide of
// its own, by position (0.3.0 takes positions only): which slides is each shown?
export default async function scenario(kit) {
  const W = kit.writers;
  const path = `${kit.prefix}collide.pptx`;
  const ops = [{ op: 'create', theme: 'academic' }, { op: 'add_slide', layout: 'Title', title: 'Renders at once' }];
  for (let i = 0; i < W.length; i++) ops.push({ op: 'add_slide', layout: 'Title and Content', title: `Writer ${i}`, body: ['one'] });
  const made = await W[0].call('deck_edit', { path, ops });
  if (made.status !== 'written') throw new Error(made.first);
  await Promise.all(W.map((w) => w.call('deck_read', { path })));
  const shown = (c) => (c.text.match(/^Slide (\d+):$/gm) ?? []).map((x) => Number(x.slice(6, -1)));
  const out = [];
  for (let round = 1; round <= 3; round++) {
    kit.at('collide', round);
    // A change first, so that a new render must be drawn (nothing ready to answer from).
    const ed = await W[0].call('deck_edit', { path, ops: [{ op: 'set_text', shape: '256/2', text: `Renders at once ${round}` }] });
    const answers = await Promise.all(W.map((w) => w.call('render_slides', { path, slides: String(w.i + 2) }, `own slide ${w.i + 2}`)));
    for (const [i, c] of answers.entries()) {
      const rec = { round, writer: i, asked: i + 2, shown: shown(c), ms: c.ms, waits: c.waits, isError: c.isError, first: c.first };
      rec.own = rec.shown.length === 1 && rec.shown[0] === rec.asked;
      out.push(rec);
    }
    kit.log(`round ${round} (edit ${ed.status}): ` + answers.map((c, i) => `w${i} asked ${i + 2} shown [${shown(c)}]${c.waits ? ` after ${c.waits} "again"` : ''}`).join('; '));
  }
  // A render under way for an older file: writer 0 asks (not awaited), writer 1 writes and asks.
  kit.at('collide', 'stale');
  await W[0].call('deck_edit', { path, ops: [{ op: 'set_text', shape: '256/2', text: 'Renders at once, changed' }] });
  const first = W[0].call('render_slides', { path }, 'whole deck, under way');
  await kit.sleep(250);
  await W[1].call('deck_edit', { path, ops: [{ op: 'set_text', shape: '258/2', text: 'Writer 1, changed' }] });
  const mine = await W[1].call('render_slides', { path, slides: '3' }, 'right after its write, a render under way');
  const check = await W[1].call('check_deck', { path }, 'was that render of this file?');
  await first;
  const stale = /The file changed since you last rendered it/.test(check.text);
  kit.log(`stale case: w1 shown [${shown(mine)}] after ${mine.waits} "again", ${mine.ms} ms; its render was of the file ${stale ? 'BEFORE its write' : 'with its write'}`);
  // Two calls of ONE session at the same moment (its subagents, or two calls of one turn).
  kit.at('collide', 'one-session');
  await W[1].call('deck_edit', { path, ops: [{ op: 'set_text', shape: '256/2', text: 'Renders at once, one session' }] });
  const pair = await Promise.all([2, 3].map((n) => W[0].call('render_slides', { path, slides: String(n) }, `one session, slide ${n}`)));
  kit.log('one session, two calls: ' + pair.map((c, i) => `asked ${i + 2} shown [${shown(c)}]${c.isError ? ' ERROR ' + c.first : ''}${c.waits ? ` after ${c.waits} "again"` : ''}${/Several render_slides calls/.test(c.text) ? ' (told: shown for all)' : ''}`).join('; '));
  // Slides AND clicks: every session's slide gets two clicks, then all ask at the same moment
  // for one click of their own slide.
  kit.at('collide', 'clicks');
  const tl = await W[0].call('deck_edit', { path, ops: W.map((w) => ({ op: 'set_timeline', slide: 257 + w.i, timeline: '1 click: fade-in #3\n2 click: fade-in #2' })) });
  const builds = [];
  for (let round = 1; round <= 2; round++) {
    await W[0].call('deck_edit', { path, ops: [{ op: 'set_text', shape: '256/2', text: `Clicks at once ${round}` }] });
    const got = await Promise.all(W.map((w) => w.call('render_slides', { path, builds: String(w.i + 2), clicks: String((w.i + round) % 3) }, `own slide ${w.i + 2}, click ${(w.i + round) % 3}`)));
    for (const [i, c] of got.entries()) {
      const want = { slide: i + 2, click: (i + round) % 3 };
      // "slide 258 (position 3): 3 states", then one picture per state asked for.
      const at = [...c.text.matchAll(/^slide \d+ \(position (\d+)\): \d+ states?/gm)].map((m) => Number(m[1]));
      const alts = [...c.text.matchAll(/!\[slide \d+ · ([^\]]*)\]/g)].map((m) => m[1]);
      const asked = want.click === 0 ? /before|click 0|start/i : new RegExp(`click ${want.click}\\b`);
      const own = at.length === 1 && at[0] === want.slide && alts.length === 1 && asked.test(alts[0]);
      builds.push({ round, writer: i, want, at, alts, own, isError: c.isError, waits: c.waits, first: c.first });
    }
  }
  const wrongBuilds = builds.filter((b) => !b.own);
  kit.log(`clicks (timeline ${tl.status}): ${builds.length} asked for one click of their own slide at once, ${wrongBuilds.length} answered with another slide or click` + wrongBuilds.map((b) => `\n    w${b.writer} wanted position ${b.want.slide} click ${b.want.click}: got position [${b.at}] "${b.alts.join('", "')}"${b.isError ? ' ERROR ' + b.first : ''}`).join(''));
  // A render while the others keep writing: is it starved?
  kit.at('collide', 'busy');
  let stop = false, writes = 0;
  const busy = W.slice(1).map(async (w) => {
    while (!stop) {
      const r = await w.call('deck_edit', { path, ops: [{ op: 'set_text', shape: `${256 + w.i + 1}/2`, text: `Writer ${w.i} ${writes}` }] });
      if (r.status === 'written') writes++;
      await kit.sleep(150);
    }
  });
  await kit.sleep(300);
  const starved = [];
  for (let k = 0; k < 3; k++) {
    const c = await W[0].call('render_slides', { path, slides: '2' }, 'while the others write');
    starved.push({ shown: shown(c), waits: c.waits, ms: c.ms, isError: c.isError, first: c.first });
  }
  stop = true;
  await Promise.all(busy);
  kit.log(`while ${W.length - 1} others wrote ${writes} times: ` + starved.map((c) => `shown [${c.shown}] after ${c.waits} "again", ${c.ms} ms${c.isError ? ' ERROR ' + c.first : ''}`).join('; '));
  const wrong = out.filter((r) => !r.own);
  kit.log(`RESULT: ${out.length} renders, ${wrong.length} shown slides other than the one asked for; stale after own write: ${stale}`);
  return [{ n: kit.n, round: 'collide', out, stale, pair: pair.map((c) => ({ shown: shown(c), waits: c.waits, isError: c.isError })), starved, writes, builds }];
}
