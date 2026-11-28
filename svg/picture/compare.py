"""Compare an app's rendering of a probe deck with resvg's own render of each probe.

python svg/picture/compare.py FRAMES_DIR MANIFEST OUT_DIR [--deck marked|probes] [--title TEXT]

FRAMES_DIR holds per-slide images from any app at any resolution: PDF pages from pdftoppm, or movie frames from
ffmpeg (one per slide, or many: see below). MANIFEST is svgpic-manifest.json from make_probe_decks.py.

Each image is identified by the slide-number code in its bottom-left corner, not by its name or timestamp, so a
movie can be dumped at a few frames per second and slides may last any time: of all frames carrying slide n, the
middle one is used. Frames without a readable code (black, mid-fade) are skipped. Uniform black borders
(letterboxing) are trimmed first.

Writes OUT_DIR/report.md (probe, feature, drawn as, diff, verdict), OUT_DIR/side/NN-name.png (resvg | app | diff)
and OUT_DIR/overview.png.
"""

from __future__ import annotations

import argparse
import io
import json
import os
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from svg_picture import render_png  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
LEVEL = 48         # a pixel "differs" when a channel differs by more than this after the blur
SHIFT = 3          # px searched each way: page rasters and movie scaling land a pixel or two off
MATCH, CLOSE = 0.01, 0.05


def load(path: str) -> Image.Image:
    im = Image.open(path).convert("RGB")
    a = np.asarray(im).astype(np.int16)
    lum = a.mean(axis=2)
    rows = np.where(lum.mean(axis=1) > 8)[0]
    cols = np.where(lum.mean(axis=0) > 8)[0]
    if len(rows) and len(cols):
        im = im.crop((cols[0], rows[0], cols[-1] + 1, rows[-1] + 1))
    return im


def decode(im: Image.Image, code: dict) -> int | None:
    """Slide number from the guard + bits + guard rows, or None when the code is absent or ambiguous."""
    g = np.asarray(im.convert("L")).astype(float)
    H, W = g.shape
    n_cells = code["bits"] + 2

    def cell(col, row):
        x0 = (code["x_frac"] + (col + 0.25) * code["cell_w_frac"]) * W
        y0 = (code["y_frac"] + (row + 0.25) * code["cell_h_frac"]) * H
        x1 = x0 + 0.5 * code["cell_w_frac"] * W
        y1 = y0 + 0.5 * code["cell_h_frac"] * H
        patch = g[int(y0):max(int(y1), int(y0) + 1), int(x0):max(int(x1), int(x0) + 1)]
        return patch.mean() if patch.size else 128.0

    top = [cell(i, 0) for i in range(n_cells)]
    bot = [cell(i, 1) for i in range(n_cells)]
    if max(top[0], top[-1], bot[0], bot[-1]) > 90:
        return None
    n = 0
    for i in range(1, n_cells - 1):
        t, b = top[i], bot[i]
        if t < 90 and b > 165:
            n |= 1 << (i - 1)
        elif not (t > 165 and b < 90):
            return None
    return n or None


def pick_frames(frames_dir: str, code: dict) -> tuple[dict[int, str], int]:
    names = sorted(f for f in os.listdir(frames_dir) if f.lower().endswith((".png", ".jpg", ".jpeg")))
    seen: dict[int, list[str]] = {}
    unread = 0
    for f in names:
        n = decode(load(os.path.join(frames_dir, f)), code)
        if n is None:
            unread += 1
        else:
            seen.setdefault(n, []).append(f)
    return {n: fs[len(fs) // 2] for n, fs in seen.items()}, unread


def reference(svg_path: str, w: int, h: int, cache: str) -> Image.Image:
    key = os.path.join(cache, f"{os.path.basename(svg_path)}.{w}x{h}.png")
    if not os.path.exists(key):
        with open(svg_path, "rb") as f:
            png = render_png(f.read(), w)
        im = Image.open(io.BytesIO(png)).convert("RGBA")
        if im.size != (w, h):
            im = im.resize((w, h), Image.LANCZOS)
        flat = Image.new("RGBA", im.size, (255, 255, 255, 255))
        Image.alpha_composite(flat, im).convert("RGB").save(key)
    return Image.open(key).convert("RGB")


def magenta_share(crop: np.ndarray) -> float:
    """Share of the outer band that is the fallback marker's magenta (make_probe_decks.mark_png: 3% of the side)."""
    h, w, _ = crop.shape
    t = max(2, int(0.02 * min(w, h)))
    band = np.concatenate([crop[:t].reshape(-1, 3), crop[-t:].reshape(-1, 3),
                           crop[:, :t].reshape(-1, 3), crop[:, -t:].reshape(-1, 3)]).astype(int)
    m = (band[:, 0] > 170) & (band[:, 1] < 100) & (band[:, 2] > 170)
    return float(m.mean())


def diff(ref: Image.Image, app: Image.Image) -> tuple[float, float, np.ndarray]:
    a = np.asarray(ref.filter(ImageFilter.GaussianBlur(1))).astype(int)
    b = np.asarray(app.filter(ImageFilter.GaussianBlur(1))).astype(int)
    d = np.abs(a - b)
    return float((d.max(axis=2) > LEVEL).mean()), float(d.mean()), d.max(axis=2)


def compare_slide(im: Image.Image, box_frac, ref_svg: str, cache: str):
    W, H = im.size
    x, y = round(box_frac[0] * W), round(box_frac[1] * H)
    w, h = round(box_frac[2] * W), round(box_frac[3] * H)
    ref = reference(ref_svg, w, h, cache)
    best = None
    for dy in range(-SHIFT, SHIFT + 1):
        for dx in range(-SHIFT, SHIFT + 1):
            app = im.crop((x + dx, y + dy, x + dx + w, y + dy + h))
            share, mad, dmap = diff(ref, app)
            if best is None or mad < best[1]:
                best = (share, mad, dmap, app)
    share, mad, dmap, app = best
    return ref, app, share, mad, dmap, magenta_share(np.asarray(app))


def side_by_side(ref, app, dmap, title: str) -> Image.Image:
    w, h = ref.size
    k = min(1.0, 480 / w)
    sw, sh = round(w * k), round(h * k)
    heat = Image.fromarray(np.clip(255 - dmap * 3, 0, 255).astype(np.uint8)).convert("RGB")
    out = Image.new("RGB", (3 * sw + 40, sh + 30), "white")
    d = ImageDraw.Draw(out)
    for i, (im, lab) in enumerate([(ref, "resvg"), (app, "app"), (heat, "difference")]):
        out.paste(im.resize((sw, sh), Image.LANCZOS), (10 + i * (sw + 10), 25))
        d.text((10 + i * (sw + 10), 6), f"{lab}   {title}" if i == 0 else lab, fill="black")
    return out


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.strip().splitlines()[0])
    ap.add_argument("frames")
    ap.add_argument("manifest")
    ap.add_argument("out")
    ap.add_argument("--deck", choices=["marked", "probes"], default="marked",
                    help="which deck the frames show: only the marked deck can tell the fallback from the SVG")
    ap.add_argument("--title", default="")
    a = ap.parse_args(argv)
    with open(a.manifest) as f:
        man = json.load(f)
    os.makedirs(os.path.join(a.out, "side"), exist_ok=True)
    cache = os.path.join(a.out, "resvg-cache")
    os.makedirs(cache, exist_ok=True)
    chosen, unread = pick_frames(a.frames, man["code"])
    rows, sides = [], []
    for p in man["probes"]:
        n = p["slide"]
        if n not in chosen:
            rows.append(f"| {n:02d} {p['name']} | {p['feature']} | not found | | | no frame carries slide {n} |")
            continue
        im = load(os.path.join(a.frames, chosen[n]))
        ref, app, share, mad, dmap, mag = compare_slide(im, p["box_frac"], os.path.join(HERE, p["svg"]), cache)
        if mag > 0.5:
            drawn, verdict = "fallback", "fallback shown"
        else:
            drawn = "SVG" if a.deck == "marked" else "SVG or fallback"
            verdict = "matches resvg" if share < MATCH else "close to resvg" if share < CLOSE else "differs from resvg"
        if mag > 0.5 and a.deck == "probes":
            verdict += " (magenta in an honest deck: check)"
        rows.append(f"| {n:02d} {p['name']} | {p['feature']} | {drawn} | {100 * share:.2f}% / {mad:.1f} | "
                    f"{100 * mag:.0f}% | {verdict} |")
        side = side_by_side(ref, app, dmap, f"{n:02d} {p['name']}")
        side.save(os.path.join(a.out, "side", f"{n:02d}-{p['name']}.png"))
        sides.append(side)
    if sides:
        sw, sh = sides[0].size
        ov = Image.new("RGB", (2 * sw, sh * ((len(sides) + 1) // 2)), "white")
        for i, s in enumerate(sides):
            ov.paste(s, ((i % 2) * sw, (i // 2) * sh))
        ov.save(os.path.join(a.out, "overview.png"))
    head = [f"# {a.title or 'SVG picture probes'}", "",
            f"Frames: `{a.frames}` ({len(chosen)} slides identified, {unread} frames without a readable code). "
            f"Deck: {a.deck}. Diff: share of pixels differing by more than {LEVEL} levels after a 1 px blur / mean "
            f"absolute difference (0-255), against resvg's render at the same size. Magenta: share of the picture's "
            f"outer band in the fallback marker's colour.", "",
            "| probe | feature | drawn as | diff | magenta | verdict |", "|---|---|---|---|---|---|"]
    with open(os.path.join(a.out, "report.md"), "w") as f:
        f.write("\n".join(head + rows) + "\n")
    print("\n".join(head[4:] + rows))
    return 0


if __name__ == "__main__":
    sys.exit(main())
