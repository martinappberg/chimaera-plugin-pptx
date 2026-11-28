"""Prove a deck's fonts survive a host that does not have them.

    .venv/bin/python themes/font_proof.py OUT_DIR deck.pptx [deck.pptx ...]
        [--replace "Arial=Liberation Sans" --replace "Times New Roman=Liberation Serif"]

The plugin's pictures come from LibreOffice, often on a Linux host with neither
Arial nor Times New Roman. There LibreOffice draws them with Liberation Sans and
Liberation Serif, which it ships. This renders each deck twice with the same
LibreOffice: once as the host has it, and once with LibreOffice's own font
replacement table forcing the stand-ins (as if the fonts were missing), then
compares every word's place on every page. The same words on the same lines at
the same places means a picture made without the fonts shows what PowerPoint
shows.

Needs LibreOffice and poppler (pdftotext, pdffonts). Prints, per deck: the fonts
each render embedded, the words compared, how many moved by more than 0.5 pt,
and the largest move.
"""

from __future__ import annotations

import re
import shutil
import subprocess
import sys
from pathlib import Path

SOFFICE = shutil.which("soffice") or "/Applications/LibreOffice.app/Contents/MacOS/soffice"
DEFAULT = ["Arial=Liberation Sans", "Times New Roman=Liberation Serif"]

XCU_HEAD = ('<?xml version="1.0" encoding="UTF-8"?>\n<oor:items xmlns:oor="http://openoffice.org/2001/registry" '
            'xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">\n'
            '<item oor:path="/org.openoffice.Office.Common/Font/Substitution"><prop oor:name="Replacement" '
            'oor:op="fuse"><value>true</value></prop></item>\n')
XCU_PAIR = ('<item oor:path="/org.openoffice.Office.Common/Font/Substitution/FontPairs"><node oor:name="_{n}" '
            'oor:op="replace"><prop oor:name="ReplaceFont" oor:op="fuse"><value>{a}</value></prop>'
            '<prop oor:name="SubstituteFont" oor:op="fuse"><value>{b}</value></prop><prop oor:name="Always" '
            'oor:op="fuse"><value>true</value></prop><prop oor:name="OnScreenOnly" oor:op="fuse"><value>false'
            '</value></prop></node></item>\n')


def render(decks, out: Path, pairs):
    """Every deck to PDF with a fresh LibreOffice profile; pairs: [(font, stand-in)] forced through
    LibreOffice's replacement table."""
    out.mkdir(parents=True, exist_ok=True)
    profile = out / "lo-profile"
    shutil.rmtree(profile, ignore_errors=True)
    if pairs:
        (profile / "user").mkdir(parents=True)
        (profile / "user" / "registrymodifications.xcu").write_text(
            XCU_HEAD + "".join(XCU_PAIR.format(n=n, a=a, b=b) for n, (a, b) in enumerate(pairs)) + "</oor:items>\n")
    subprocess.run([SOFFICE, "--headless", f"-env:UserInstallation=file://{profile}", "--convert-to", "pdf",
                    "--outdir", str(out), *map(str, decks)], check=True, capture_output=True, timeout=900)
    return [out / (Path(d).stem + ".pdf") for d in decks]


def fonts(pdf: Path):
    rows = subprocess.run(["pdffonts", str(pdf)], check=True, capture_output=True, text=True).stdout.splitlines()[2:]
    return sorted({re.sub(r"^[A-Z]{6}\+", "", r.split()[0]) for r in rows if r.split()})


def words(pdf: Path):
    """[(page, word, x, y)] in reading order, from pdftotext's word boxes."""
    xml = subprocess.run(["pdftotext", "-bbox", str(pdf), "-"], check=True, capture_output=True, text=True).stdout
    out, page = [], 0
    for line in xml.splitlines():
        if "<page " in line:
            page += 1
        m = re.search(r'<word xMin="([\d.]+)" yMin="([\d.]+)" xMax="[\d.]+" yMax="[\d.]+">(.*)</word>', line)
        if m:
            out.append((page, m.group(3), float(m.group(1)), float(m.group(2))))
    return out


def main(argv):
    pairs = []
    while "--replace" in argv:
        i = argv.index("--replace")
        pairs.append(argv[i + 1])
        del argv[i:i + 2]
    pairs = [tuple(p.split("=", 1)) for p in (pairs or DEFAULT)]
    out, decks = Path(argv[0]).resolve(), argv[1:]
    real = render(decks, out / "as-is", [])
    alt = render(decks, out / "replaced", pairs)
    worst_all = 0.0
    for deck, a, b in zip(decks, real, alt):
        wa, wb = words(a), words(b)
        same_text = [w[:2] for w in wa] == [w[:2] for w in wb]
        moved = [(max(abs(x[2] - y[2]), abs(x[3] - y[3])), x) for x, y in zip(wa, wb)] if same_text else []
        far = [m for m in moved if m[0] > 0.5]
        worst = max((m[0] for m in moved), default=float("nan"))
        worst_all = max(worst_all, worst if moved else float("inf"))
        print(f"{Path(deck).name}: as is {', '.join(fonts(a))} | replaced {', '.join(fonts(b))} | "
              f"{len(wa)} words | " + (f"{len(far)} moved over 0.5 pt, largest move {worst:.2f} pt"
                                       if same_text else "the words fall on different lines or pages"))
        for dist, w in sorted(far, reverse=True)[:5]:
            print(f"    page {w[0]}: {w[1]!r} moved {dist:.1f} pt")
    print("same lines everywhere" if worst_all <= 0.5 else f"largest move {worst_all:.2f} pt")
    return 0 if worst_all <= 0.5 else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
