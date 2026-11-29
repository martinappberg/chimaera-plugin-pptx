// How a cool night delays flowering: the same pathway on a warm and on a cool night.
// Drawn for a slide and for PowerPoint shapes: every thing a talk might reveal or move is a named
// group, fills are flat, text is at slide sizes.
import * as D from '../engine/bio.js';

export const figure = { width: 300, height: 124, name: 'flc-mechanism', format: 'slide' };

const INK = '#1f2933', GREY = '#8a94a0', PALE = '#c9d0d8';
const WARM = { band: '#fdf3e3', accent: '#b85600', level: 0.78 };
const COOL = { band: '#e9f2fb', accent: '#1a5f9c', level: 0.3 };
const FLC = '#0f8a63', FLC_DARK = '#0a5f45', FT = '#a83f7f', LEAF = '#4f9d4a', LEAF_DARK = '#356f33', SOIL = '#8a6a4a';

export default function draw(F, L) {
  const root = F.root;
  row(F, L, root, { name: 'warm-night', y: 12, tone: WARM, title: 'Warm night', temp: '22 °C', flc: 2, ft: true });
  row(F, L, root, { name: 'cool-night', y: 180, tone: COOL, title: 'Cool night', temp: '12 °C', flc: 6, ft: false });
}

function row(F, L, root, o) {
  const g = L.group(root, { part: o.name });
  const y = o.y, cy = y + 76;
  L.rect(g, 8, y, 834, 152, { fill: o.tone.band, stroke: 'none', r: 14, part: 'band' });

  // 1. the night: a moon, a thermometer, the temperature
  const night = L.group(g, { part: 'night' });
  moon(L, night, 56, cy - 22, 21);
  thermometer(L, night, 112, cy - 24, o.tone);
  L.text(night, 84, cy + 34, o.title, { anchor: 'middle', size: 18, weight: 'bold', color: o.tone.accent });
  L.text(night, 84, cy + 56, o.temp, { anchor: 'middle', size: 16, color: INK });

  flow(L, g, 166, cy);

  // 2. the FLC gene and how much of it is read
  const dnaY = cy + 26;
  const flc = L.group(g, { part: 'flc-gene' });
  L.line(flc, [196, dnaY], [616, dnaY], { stroke: GREY, width: 3, cap: 'round', part: 'dna' });
  L.rect(flc, 232, dnaY - 15, 96, 30, { fill: FLC, stroke: 'none', r: 5 });
  L.text(flc, 280, dnaY + 6, '*FLC*', { anchor: 'middle', size: 17, weight: 'bold', color: '#ffffff' });
  promoter(L, flc, 226, dnaY, FLC_DARK);
  const tr = L.group(g, { part: 'flc-transcripts' });
  transcripts(L, tr, 280, dnaY - 34, o.flc);
  L.text(tr, 280, y + 26, o.flc > 3 ? '*FLC* high' : '*FLC* low', { anchor: 'middle', size: 16, weight: 'bold', color: FLC_DARK });

  // 3. FLC holds FT back
  const hold = L.group(g, { part: 'flc-blocks-ft' });
  D.curveArrow(hold, [[336, dnaY - 20], [396, dnaY - 74], [452, dnaY - 9]], {
    end: 'bar', bar: 18, width: o.ft ? 2 : 4.5, color: o.ft ? PALE : FLC_DARK, dash: o.ft ? '5 5' : undefined,
  });
  const ft = L.group(g, { part: 'ft-gene' });
  L.rect(ft, 484, dnaY - 15, 84, 30, { fill: o.ft ? FT : '#ecd5e3', stroke: o.ft ? 'none' : FT, width: 1.5, r: 5, dash: o.ft ? undefined : '4 3' });
  L.text(ft, 526, dnaY + 6, '*FT*', { anchor: 'middle', size: 17, weight: 'bold', color: o.ft ? '#ffffff' : FT });
  if (o.ft) promoter(L, ft, 478, dnaY, FT);
  L.text(ft, 526, y + 26, o.ft ? '*FT* on' : '*FT* off', { anchor: 'middle', size: 16, weight: 'bold', color: o.ft ? FT : '#566270' });
  if (o.ft) transcripts(L, ft, 538, dnaY - 36, 3, FT);

  flow(L, g, 630, cy);

  // 4. the plant on the same day
  const plant = L.group(g, { part: 'plant' });
  arabidopsis(L, plant, 700, cy + 50, o.ft);
  L.text(plant, 786, cy - 16, 'Day 24', { anchor: 'middle', size: 16, color: INK });
  L.text(plant, 786, cy + 6, o.ft ? 'in flower' : 'still a rosette', { anchor: 'middle', size: 16, weight: 'bold', color: o.ft ? LEAF_DARK : INK });
  if (!o.ft) L.text(plant, 786, cy + 27, '+11 days', { anchor: 'middle', size: 15, weight: 'bold', color: COOL.accent });
}

// A plain arrow between two stages of a row.
function flow(L, g, x, y) {
  L.arrow(g, [x, y], [x + 26, y], { stroke: GREY, width: 2.2, head: 8, part: 'then' });
}

function moon(L, p, cx, cy, r) {
  // A crescent: the disc, less a smaller disc set to the right.
  const px = cx + 0.602 * r, py = 0.798 * r, ri = 0.8 * r;
  const d = `M${px},${cy - py} A${r},${r} 0 1 0 ${px},${cy + py} A${ri},${ri} 0 1 1 ${px},${cy - py} Z`;
  L.path(p, d, { fill: '#f1c453', stroke: '#c79a1e', width: 1.2, join: 'round', part: 'moon' });
  for (const [sx, sy, sr] of [[cx + r * 1.25, cy - r * 0.7, 2.4], [cx + r * 0.95, cy + r * 0.25, 1.7]]) L.circle(p, sx, sy, sr, { fill: '#f1c453', stroke: 'none', part: 'star' });
}

function thermometer(L, p, x, cy, tone) {
  const h = 46, w = 11, top = cy - h / 2 - 4, bulb = 10;
  const g = L.group(p, { part: 'thermometer' });
  L.rect(g, x - w / 2, top, w, h, { fill: '#ffffff', stroke: INK, width: 1.4, r: w / 2 });
  L.circle(g, x, top + h + 4, bulb, { fill: tone.accent, stroke: INK, width: 1.4 });
  const lh = (h - 8) * tone.level;
  L.rect(g, x - 2.6, top + h - lh, 5.2, lh + 4, { fill: tone.accent, stroke: 'none', r: 2.6 });
  for (let i = 1; i <= 3; i++) L.line(g, [x + w / 2 + 2, top + i * 10], [x + w / 2 + 7, top + i * 10], { stroke: INK, width: 1 });
}

// The bent arrow that marks where a gene starts being read.
function promoter(L, p, x, y, color) {
  L.polyline(p, [[x, y], [x, y - 24], [x + 16, y - 24]], { stroke: color, width: 2, fill: 'none', join: 'round', part: 'promoter' });
  L.polygon(p, [[x + 22, y - 24], [x + 14, y - 28.5], [x + 14, y - 19.5]], { fill: color, stroke: 'none', part: 'promoter-head' });
}

// n short wavy transcripts fanned above (cx, y).
function transcripts(L, p, cx, y, n, color = FLC_DARK) {
  const cols = Math.min(n, 3), rows = Math.ceil(n / 3);
  let k = 0;
  for (let r = 0; r < rows; r++) for (let c = 0; c < cols && k < n; c++, k++) {
    const x0 = cx - (cols - 1) * 17 + c * 34 - 13 + (r % 2) * 6, y0 = y - r * 13;
    const pts = [0, 1, 2, 3, 4, 5, 6].map((i) => [x0 + i * 4.4, y0 + (i % 2 ? -3.2 : 3.2) * (i === 0 || i === 6 ? 0.4 : 1)]);
    L.path(p, L.smooth(pts, false, 0.5), { stroke: color, width: 2, fill: 'none', cap: 'round', part: 'transcript' });
  }
}

// A small Arabidopsis: a rosette, and when it flowers a stem with flowers.
function arabidopsis(L, p, x, ground, flowering) {
  const g = L.group(p, { part: flowering ? 'flowering-plant' : 'rosette' });
  L.line(g, [x - 40, ground], [x + 40, ground], { stroke: SOIL, width: 3, cap: 'round', part: 'soil' });
  const leaf = (ang, len, wid, fill) => {
    const a = (ang * Math.PI) / 180, ux = Math.cos(a), uy = -Math.sin(a), nx = -uy, ny = ux;
    const at = (t, s) => [x + ux * len * t + nx * wid * s, ground - 2 + uy * len * t + ny * wid * s];
    const pts = [at(0, 0), at(0.35, 0.5), at(0.75, 0.42), at(1, 0), at(0.75, -0.42), at(0.35, -0.5)];
    L.path(g, L.smooth(pts, true, 0.5), { fill, stroke: LEAF_DARK, width: 1.2, join: 'round', part: 'leaf' });
  };
  for (const [ang, len] of [[12, 36], [168, 36], [38, 30], [142, 30], [70, 22], [110, 22]]) leaf(ang, len, len * 0.42, ang > 60 && ang < 120 ? '#6bb665' : LEAF);
  if (flowering) {
    const top = ground - 78;
    L.path(g, `M${x},${ground - 6} C${x - 4},${ground - 34} ${x + 5},${ground - 56} ${x + 1},${top}`, { stroke: LEAF_DARK, width: 2.4, fill: 'none', cap: 'round', part: 'stem' });
    L.path(g, `M${x + 1},${ground - 40} C${x + 10},${ground - 48} ${x + 15},${ground - 58} ${x + 16},${ground - 66}`, { stroke: LEAF_DARK, width: 1.8, fill: 'none', cap: 'round', part: 'branch' });
    for (const [fx, fy] of [[x + 1, top], [x - 7, top + 9], [x + 9, top + 10], [x + 16, ground - 68]]) flower(L, g, fx, fy);
  }
}

function flower(L, p, x, y) {
  const g = L.group(p, { part: 'flower' });
  for (const [dx, dy] of [[0, -4.2], [4.2, 0], [0, 4.2], [-4.2, 0]]) L.circle(g, x + dx, y + dy, 3.6, { fill: '#ffffff', stroke: '#9aa3ad', width: 0.9 });
  L.circle(g, x, y, 2.3, { fill: '#f1c453', stroke: 'none' });
}
