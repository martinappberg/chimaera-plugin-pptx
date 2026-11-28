"""By hand: hidden text leaves no pixel, whatever styles it inherits.

`cargo test frames` writes target/frames-check/style.pptx (per case: the frame
with the paragraph hidden, then with it shown) and style-control.pptx (per
case: the slide with that paragraph removed). LibreOffice converts both;
pdftoppm rasterizes them; the hidden frame must equal the control pixel for
pixel, and the shown frame must not. Usage: python3 tests/style_check.py"""
import os, subprocess, sys, tempfile, zlib, struct

HERE = os.path.dirname(os.path.abspath(__file__))
DIR = os.path.join(HERE, "..", "target", "frames-check")
CASES = ["master body style (outline, shadow, highlight, underline)", "shape list style (outline, shadow, highlight, double underline)",
         "hyperlink run", "fields (empty run, self-closing slide number, date)"]
work = os.environ.get("FRAMES_CHECK_DIR") or tempfile.mkdtemp(prefix="style-check-")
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
print("pictures in", work, "->", "ok" if ok else "FAIL")
sys.exit(0 if ok else 1)
