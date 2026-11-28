// Run by make_vectors.py: the viewer's colour functions on the input table.
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const input = JSON.parse(readFileSync(process.argv[2], "utf8"));
const C = await import(pathToFileURL(input.ts).href);

const dv = new DataView(new ArrayBuffer(8));
const bits = (x) => {
  dv.setFloat64(0, x);
  return dv.getBigUint64(0).toString(16).padStart(16, "0");
};
const rgba = (c) => (c === null ? null : [bits(c.r), bits(c.g), bits(c.b), bits(c.a)]);
const clr = (type, attrs = {}, mods = []) => ({
  type,
  attrs: Object.fromEntries(Object.entries(attrs).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))),
  mods: mods.map(([name, val]) => ({ name, val })),
});
const palette = (p) => ({ scheme: new Map(Object.entries(p.scheme)), map: new Map(Object.entries(p.map)) });
const pals = input.palettes.map(palette);

const MODS = {
  lumMod: ["0", "20000", "50000", "60000", "75000", "100000", "150000"],
  lumOff: ["-25000", "0", "25000", "40000", "60000"],
  tint: ["0", "15000", "37000", "50000", "100000"],
  shade: ["0", "20000", "50000", "95000", "100000"],
  satMod: ["0", "105000", "130000", "300000", "350000"],
  satOff: ["-50000", "50000"],
  hueMod: ["50000", "200000"],
  hueOff: ["0", "5400000", "-1200000", "21600000"],
  alpha: ["0", "38000", "100000", "150000"],
  alphaMod: ["50000", "-10"],
  alphaOff: ["-20000", "20000"],
  gamma: ["100000"],
};
const COMBOS = [
  [["tint", "100000"], ["shade", "100000"], ["satMod", "130000"]],
  [["tint", "50000"], ["shade", "100000"], ["satMod", "350000"]],
  [["tint", "50000"], ["satMod", "300000"]],
  [["tint", "37000"], ["satMod", "300000"]],
  [["tint", "15000"], ["satMod", "350000"]],
  [["shade", "95000"], ["satMod", "105000"]],
  [["lumMod", "75000"]],
  [["lumMod", "60000"], ["lumOff", "40000"]],
  [["lumMod", "50000"], ["alpha", "50000"]],
  [["lumMod", "abc"], ["lumOff", "1.5"], ["satMod", null], ["lumMod", "12345678901"]],
];
const SWEPT = ["dk1", "lt1", "accent1", "accent2", "accent6", "bg1", "tx2", "phClr"];
const SLOTS = ["dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6", "hlink", "folHlink", "bg1", "tx1", "bg2", "tx2", "phClr", "nope"];

const out = { source: `web-ui/src/lib/previews/pptxColor.ts at chimaera ${input.commit}`, rounding: "none: every component is compared as the same IEEE double (bits)", palettes: input.palettes, resolve: [], by: [], held: [], css: [], hsl: [], count: 0 };

// resolve: scheme slots × modifiers
pals.forEach((p, pi) => {
  for (const s of SLOTS) {
    // Every slot bare and with the corpus's combinations; the single-
    // modifier sweep on the slots that differ in kind (dark, light, mapped,
    // accent, unresolvable).
    const cases = [[], ...COMBOS];
    if (SWEPT.includes(s)) for (const [m, vals] of Object.entries(MODS)) for (const v of vals) cases.push([[m, v]]);
    for (const mods of cases) {
      const c = clr("schemeClr", { val: s }, mods);
      out.resolve.push({ palette: pi, color: c, out: rgba(C.resolveColor(c, p)) });
    }
  }
});
// other colour types with edge values
const OTHERS = [
  clr("srgbClr", { val: "000000" }), clr("srgbClr", { val: "FFFFFF" }), clr("srgbClr", { val: "4F81BD" }),
  clr("srgbClr", { val: "ff0000" }), clr("srgbClr", { val: "12345" }), clr("srgbClr", { val: "GGGGGG" }), clr("srgbClr", {}),
  clr("srgbClr", { val: "C0504D" }, [["lumMod", "75000"], ["alpha", "50000"]]),
  clr("sysClr", { val: "window", lastClr: "FFFFFF" }), clr("sysClr", { val: "windowText" }), clr("sysClr", { val: "window" }),
  clr("sysClr", { val: "btnFace" }), clr("sysClr", { val: "btnFace", lastClr: "F0F0F0" }),
  ...["black", "white", "red", "green", "blue", "yellow", "aliceBlue"].map((v) => clr("prstClr", { val: v })),
  clr("hslClr", { hue: "0", sat: "100000", lum: "50000" }), clr("hslClr", { hue: "14400000", sat: "50000", lum: "25000" }),
  clr("hslClr", { hue: "21600000", sat: "0", lum: "100000" }), clr("hslClr", { hue: "-5400000", sat: "120000", lum: "-1" }),
  clr("hslClr", { hue: "1", sat: "1" }),
  clr("scrgbClr", { r: "0", g: "0", b: "0" }), clr("scrgbClr", { r: "100000", g: "50000", b: "313" }),
  clr("scrgbClr", { r: "21404", g: "21404", b: "21404" }), clr("scrgbClr", { r: "150000", g: "-5", b: "x" }),
  clr("hsl", { h: "0", s: "0", l: "0" }), clr("rgb", {}),
];
for (const c of OTHERS) {
  for (const mods of [[], [["lumMod", "50000"]], [["tint", "40000"]], [["shade", "40000"]], [["satMod", "200000"]], [["alphaOff", "-50000"]]]) {
    const cc = { ...c, mods: [...c.mods, ...mods.map(([name, val]) => ({ name, val }))] };
    out.resolve.push({ palette: 0, color: cc, out: rgba(C.resolveColor(cc, pals[0])) });
  }
}
// by: every corpus transform and edges, on every resolvable scheme colour
const BYS = [
  ...input.bys,
  clr("hsl", { h: "-21600000", s: "100000", l: "-100000" }), clr("hsl", { h: "10800000", s: "-100000", l: "100000" }),
  clr("hsl", { h: "60000", s: "1", l: "-1" }), clr("hsl", { h: "x", s: "5000" }), clr("hsl", {}),
  clr("rgb", { r: "50000", g: "-50000", b: "0" }), clr("rgb", { r: "100000", g: "100000", b: "100000" }),
  clr("rgb", { r: "-100000", g: "33333", b: "x" }), clr("rgb", {}), clr("srgbClr", { val: "FF0000" }),
];
pals.forEach((p, pi) => {
  for (const s of SLOTS) {
    for (const mods of [[], [["alpha", "50000"]]]) {
      const base = C.resolveColor(clr("schemeClr", { val: s }, mods), p);
      if (base === null) continue;
      for (const b of BYS) out.by.push({ in: rgba(base), by: b, out: rgba(C.applyBy(base, b)) });
    }
  }
});
for (const g of [0, 0.5, 1, 127.5, 254.4, 254.5, 255]) {
  const base = { r: g, g: 255 - g, b: g / 2, a: 1 };
  for (const b of BYS) out.by.push({ in: rgba(base), by: b, out: rgba(C.applyBy(base, b)) });
}
// held parts: to / by / both, over a drawn colour or none
pals.forEach((p, pi) => {
  const drawn = [null, C.resolveColor(clr("schemeClr", { val: "accent1" }), p), C.resolveColor(clr("schemeClr", { val: "lt1" }), p)];
  const tos = [undefined, clr("schemeClr", { val: "accent2" }), clr("srgbClr", { val: "00FF00" }, [["alpha", "40000"]]), clr("schemeClr", { val: "phClr" })];
  const byLists = [undefined, [], [BYS[0]], [BYS[0], BYS[1] ?? BYS[0]], [clr("srgbClr", { val: "000000" })]];
  for (const d of drawn) for (const to of tos) for (const by of byLists) {
    const held = {};
    if (to !== undefined) held.to = to;
    if (by !== undefined) held.by = by;
    out.held.push({ palette: pi, drawn: rgba(d), to: to ?? null, by: by ?? null, out: rgba(C.heldColor(d, held, p)) });
  }
});
// CSS
const CSS = ["#fff", "#FFF", "#4f81bd", "#4F81BD80", "#12", "#ggg", " #ABCDEF ", "rgb(1, 2, 3)", "rgba(10,20,30,0.5)",
  "rgb(300 -1 2)", "rgb(255 128 0 / 50%)", "rgba(1, 2, 3, 2)", "rgb(1.5, 2.5, 3.5)", "rgb(1..2, 3, 4)", "RGB( 4 , 5 , 6 )",
  "rgb(4,5)", "rgba(1, 2, 3, .)", "rgb(254.5, 0.5, 1)", "hsl(0, 0%, 0%)", "", "transparent"];
for (const s of CSS) {
  const c = C.parseCss(s);
  out.css.push({ in: s, out: rgba(c), back: c === null || !Number.isFinite(c.a) ? null : C.toCss(c) });
}
// RGB grid through HSL and back
for (const r of [0, 1, 51, 102, 127.5, 153, 204, 254.6, 255]) for (const g of [0, 85, 170, 255]) for (const b of [0, 33.3, 128, 255]) {
  const c = { r, g, b, a: 0.75 };
  const h = C.toHsl(c);
  out.hsl.push({ in: rgba(c), hsl: [bits(h.h), bits(h.s), bits(h.l)], back: rgba(C.fromHsl(h.h, h.s, h.l, c.a)) });
}
out.count = out.resolve.length + out.by.length + out.held.length + out.css.length + out.hsl.length;
// One vector per line: diffs stay readable.
const lines = Object.entries(out).map(([k, v]) =>
  Array.isArray(v) ? `"${k}": [\n${v.map((x) => JSON.stringify(x)).join(",\n")}\n]` : `"${k}": ${JSON.stringify(v)}`,
);
process.stdout.write(`{\n${lines.join(",\n")}\n}\n`);
