"""By hand: hidden text leaves no pixel, whatever styles it inherits.

`cargo test frames` writes target/frames-check/style.pptx (per case: the frame
with the paragraph hidden, then with it shown) and style-control.pptx (per
case: the slide with that paragraph removed). LibreOffice converts both;
pdftoppm rasterizes them; the hidden frame must equal the control pixel for
pixel, and the shown frame must not.

Emphasis that holds: the same test writes emph-<deck>.pptx (frames with a
held grow, turn, group grow, transparency, fill colour on a style fill, a
gradient and a picture fill, line colour, font colour on a box and by
paragraph, darken on a gradient, transparency on a picture) and
emph-<deck>-control.pptx (each slide written by hand with that final
geometry and colours). Each frame must equal its control within TOLERANCE:
every pixel's channels within 2 of 255 (rasterizer rounding), at most
0.05% of pixels beyond. Usage: python3 tests/style_check.py"""
import os, subprocess, sys, tempfile, zlib, struct

TOLERANCE = (2, 0.0005)

HERE = os.path.dirname(os.path.abspath(__file__))
DIR = os.path.join(HERE, "..", "target", "frames-check")
CASES = ["master body style (outline, shadow, highlight, underline)", "shape list style (outline, shadow, highlight, double underline)",
         "hyperlink run", "fields (empty run, self-closing slide number, date)"]
work = os.path.abspath(os.environ.get("FRAMES_CHECK_DIR") or tempfile.mkdtemp(prefix="style-check-"))
os.makedirs(work, exist_ok=True)


def convert(name):
    subprocess.run(["soffice", "--headless", "--norestore", "--nologo", "--nodefault", "--nolockcheck",
                    f"-env:UserInstallation=file://{work}/lo-profile", "--convert-to", "pdf", "--outdir", work,
                    os.path.join(DIR, name + ".pptx")], capture_output=True)
    subprocess.run(["pdftoppm", "-r", "60", "-png", os.path.join(work, name + ".pdf"), os.path.join(work, name)])


def pixels(path):
    d = open(path, "rb").read(); i = 8; idat = b""; w = h = ct = 0
    while i < len(d):
        n = struct.unpack(">I", d[i:i + 4])[0]; t = d[i + 4:i + 8]; c = d[i + 8:i + 8 + n]
        if t == b"IHDR": w, h, _, ct = struct.unpack(">IIBB", c[:10])
        if t == b"IDAT": idat += c
        i += 12 + n
    return w, h, zlib.decompress(idat)  # filtered rows: equal bytes ⇔ equal pixels for same encoder


def page(name, k, total):
    width = len(str(total))
    return os.path.join(work, f"{name}-{str(k).zfill(width)}.png")


convert("style"); convert("style-control")
n = len(CASES)
ok = True
for i, case in enumerate(CASES):
    hidden = page("style", 2 * i + 1, 2 * n); shown = page("style", 2 * i + 2, 2 * n); control = page("style-control", i + 1, n)
    same = pixels(hidden) == pixels(control)
    differs = pixels(shown) != pixels(control)
    ok &= same and differs
    print(f"{case}: hidden == control {'yes' if same else 'NO'}; shown != control {'yes' if differs else 'NO'}")


def rgb_rows(path):
    """Unfiltered RGB rows of a pdftoppm PNG (8-bit RGB, any PNG filter)."""
    w, h, raw = pixels(path)
    bpp, stride, rows, prev, i = 3, w * 3, [], bytearray(w * 3), 0
    for _ in range(h):
        f = raw[i]; line = bytearray(raw[i + 1:i + 1 + stride]); i += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = prev[x]; c = prev[x - bpp] if x >= bpp else 0
            if f == 1: line[x] = (line[x] + a) & 255
            elif f == 2: line[x] = (line[x] + b) & 255
            elif f == 3: line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                p = a + b - c; pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line); prev = line
    return w, h, rows


def compare(a, b):
    wa, ha, ra = rgb_rows(a); wb, hb, rb = rgb_rows(b)
    if (wa, ha) != (wb, hb):
        return None
    worst, off = 0, 0
    for x, y in zip(ra, rb):
        for k in range(0, len(x), 3):
            d = max(abs(x[k] - y[k]), abs(x[k + 1] - y[k + 1]), abs(x[k + 2] - y[k + 2]))
            worst = max(worst, d)
            off += d > TOLERANCE[0]
    return worst, off / (wa * ha)


cases = [l.split("\t") for l in open(os.path.join(DIR, "emph-cases.tsv")).read().splitlines() if l]
for deck in dict.fromkeys(d for d, _ in cases):
    names = [c for d, c in cases if d == deck]
    convert(f"emph-{deck}"); convert(f"emph-{deck}-control")
    for i, what in enumerate(names):
        a = page(f"emph-{deck}", i + 1, len(names)); b = page(f"emph-{deck}-control", i + 1, len(names))
        r = compare(a, b)
        good = r is not None and r[1] <= TOLERANCE[1]
        ok &= good
        print(f"{deck} · {what}: " + ("size differs" if r is None else f"largest channel difference {r[0]}, {r[1] * 100:.3f}% of pixels beyond {TOLERANCE[0]}") + (" · ok" if good else " · FAIL"))

# Against PowerPoint's own film (tests/fixtures/film): mean colour of a 9×9
# patch at each point (1920×1080 pixels), within FILM_TOLERANCE per channel
# (the film is lossy and runs about 3 levels low).
FILM_TOLERANCE = 8
FILM = [("film-emphasis-3-6", "emphasis-slide3-after-click6.png", [
    ("Darken", 300, 450), ("Lighten", 900, 450), ("Desaturate", 1500, 450), ("Complementary", 300, 850),
    ("DarkenGradient", 1100, 850), ("Transparency top", 1700, 610), ("Transparency middle", 1700, 750),
    ("Transparency bottom", 1700, 895), ("past Transparency's lower edge", 1500, 912, 25), ("background", 1500, 1000), ("Transparency's text (white)", 1290, 752)])]


def png_rgb(path):
    w, h, rows = rgb_rows(path)
    return w, h, rows


def mean(rows, x, y, r=4):
    px = [(rows[j][3 * i], rows[j][3 * i + 1], rows[j][3 * i + 2]) for j in range(y - r, y + r + 1) for i in range(x - r, x + r + 1)]
    return tuple(round(sum(p[k] for p in px) / len(px)) for k in range(3))


for pack, film, points in FILM:
    convert_at = os.path.join(DIR, pack + ".pptx")
    subprocess.run(["soffice", "--headless", "--norestore", "--nologo", "--nodefault", "--nolockcheck",
                    f"-env:UserInstallation=file://{work}/lo-profile", "--convert-to", "pdf", "--outdir", work, convert_at], capture_output=True)
    subprocess.run(["pdftoppm", "-png", "-singlefile", "-scale-to-x", "1920", "-scale-to-y", "1080", os.path.join(work, pack + ".pdf"),
                    os.path.join(work, pack)])
    _, _, ours = png_rgb(os.path.join(work, pack + ".png"))
    _, _, theirs = png_rgb(os.path.join(HERE, "fixtures", "film", film))
    for name, x, y, *known in points:
        a, b = mean(ours, x, y), mean(theirs, x, y)
        d = max(abs(p - q) for p, q in zip(a, b))
        # A point with a stated bound is a difference the plugin knows and
        # tells the agent: a transparent shape is drawn without its shadow,
        # whose faded edge PowerPoint shows.
        bound = known[0] if known else FILM_TOLERANCE
        good = d <= bound
        ok &= good
        print(f"film {pack} · {name}: ours {a}, PowerPoint's {b}, difference {d}"
              + (f" (known, said in the answer; bound {bound})" if known else "") + (" · ok" if good else " · FAIL"))
print("pictures in", work, "->", "ok" if ok else "FAIL")
sys.exit(0 if ok else 1)
