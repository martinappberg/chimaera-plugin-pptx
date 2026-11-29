#!/usr/bin/env python3
"""The schematic-figure skill in the agent bundle: an unmodified copy of the pinned upstream.

    python third_party/sync_schematic_figure.py           copy it into agent/skills/schematic-figure/
    python third_party/sync_schematic_figure.py --check   exit 1 unless the bundled copy is that copy (CI)

Upstream is the submodule `third_party/schematic-figure` (lgwrightlab/schematic-figure, MIT, Jinchen Zhao and Logan Wright), pinned to one commit.
The bundled folder is its `.claude/skills/schematic-figure/` byte for byte, plus two files this script writes:
`LICENSE` (upstream's, from the repository root, which the skill folder itself does not carry) and `SOURCE` (where
the copy is from and at which commit). The fonts' licence (GUST Font License) is already inside the folder, at
`foundation/fonts/`.

Never edit the bundled copy: a change we need goes upstream as a pull request, and arrives here by moving the pin
and running this script. `--check` fails on any file that differs, is missing or is extra, and on a SOURCE that
names another commit than the one the repository pins.

Standard library only.
"""
from __future__ import annotations

import filecmp
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SUBMODULE = ROOT / "third_party" / "schematic-figure"
UPSTREAM = SUBMODULE / ".claude" / "skills" / "schematic-figure"
BUNDLED = ROOT / "agent" / "skills" / "schematic-figure"
OURS = ("LICENSE", "SOURCE")
REPO = "https://github.com/lgwrightlab/schematic-figure"


def pinned() -> str:
    """The commit the repository pins the submodule to (its gitlink), not whatever happens to be checked out."""
    out = subprocess.run(["git", "-C", str(ROOT), "ls-tree", "HEAD", "third_party/schematic-figure"],
                         capture_output=True, text=True, check=True).stdout.split()
    if len(out) < 3 or out[1] != "commit":
        sys.exit("third_party/schematic-figure is not a pinned submodule here")
    return out[2]


def checked_out() -> str:
    return subprocess.run(["git", "-C", str(SUBMODULE), "rev-parse", "HEAD"],
                          capture_output=True, text=True, check=True).stdout.strip()


def source_text(commit: str) -> str:
    return (
        "schematic-figure, a skill by Jinchen Zhao and Logan Wright (LGW Lab, Yale University), MIT: see LICENSE. The\n"
        "fonts in foundation/fonts are under the GUST Font License: see foundation/fonts/LICENSE.txt.\n"
        "\n"
        "Source: %s\n"
        "Commit: %s\n"
        "Path:   .claude/skills/schematic-figure/\n"
        "\n"
        "This folder is that path byte for byte, plus LICENSE (upstream's, from its repository root) and this file.\n"
        "It is copied by third_party/sync_schematic_figure.py of chimaera-plugin-pptx and never edited here: changes\n"
        "go upstream.\n" % (REPO, commit)
    )


def files(root: Path) -> dict[str, Path]:
    return {p.relative_to(root).as_posix(): p for p in sorted(root.rglob("*")) if p.is_file() or p.is_symlink()}


def executable(p: Path) -> bool:
    return bool(p.stat().st_mode & 0o111)


def upstream_files() -> dict[str, Path]:
    """The files the pinned commit tracks under the skill folder: never what happens to lie in the working tree
    beside them (a render's output, an editor's backup)."""
    if not UPSTREAM.is_dir():
        sys.exit("the submodule is not checked out: git submodule update --init third_party/schematic-figure")
    rel = UPSTREAM.relative_to(SUBMODULE).as_posix()
    listed = subprocess.run(["git", "-C", str(SUBMODULE), "ls-files", "-z", "--", rel],
                            capture_output=True, text=True, check=True).stdout.split("\0")
    got = {n[len(rel) + 1:]: SUBMODULE / n for n in sorted(listed) if n}
    for name, p in got.items():
        if not p.exists():
            sys.exit("the submodule's working tree lacks %s: git -C third_party/schematic-figure checkout ." % name)
    for name, p in got.items():
        if p.is_symlink():
            sys.exit("upstream has a link at %s: not copied, look at it first" % name)
        if name in OURS:
            sys.exit("upstream now has its own %s in the skill folder: this script must stop writing one" % name)
    return got


def check() -> int:
    commit = pinned()
    if checked_out() != commit:
        print("the submodule is checked out at %s, the repository pins %s: git submodule update" % (checked_out(), commit))
        return 1
    want, have = upstream_files(), files(BUNDLED) if BUNDLED.is_dir() else {}
    wrong = []
    for name, src in want.items():
        if name not in have:
            wrong.append("missing: %s" % name)
        elif not filecmp.cmp(src, have[name], shallow=False):
            wrong.append("differs from upstream: %s" % name)
        elif executable(src) != executable(have[name]):
            wrong.append("executable bit differs from upstream: %s" % name)
    wrong += ["not in upstream: %s" % n for n in have if n not in want and n not in OURS]
    licence = BUNDLED / "LICENSE"
    if not licence.is_file() or licence.read_bytes() != (SUBMODULE / "LICENSE").read_bytes():
        wrong.append("LICENSE is not upstream's")
    source = BUNDLED / "SOURCE"
    if not source.is_file() or source.read_text() != source_text(commit):
        wrong.append("SOURCE does not name the pinned commit %s" % commit)
    for line in wrong:
        print(line)
    if wrong:
        print("agent/skills/schematic-figure is not the pinned upstream: run third_party/sync_schematic_figure.py "
              "(never edit the copy)")
        return 1
    print("agent/skills/schematic-figure is upstream at %s: %d files" % (commit[:12], len(want)))
    return 0


def sync() -> int:
    commit = pinned()
    if checked_out() != commit:
        sys.exit("the submodule is checked out at %s, the repository pins %s: git submodule update first"
                 % (checked_out(), commit))
    want = upstream_files()
    if BUNDLED.exists():
        shutil.rmtree(BUNDLED)
    for name, src in want.items():
        dst = BUNDLED / name
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dst)
        dst.chmod(0o755 if executable(src) else 0o644)
    shutil.copyfile(SUBMODULE / "LICENSE", BUNDLED / "LICENSE")
    (BUNDLED / "SOURCE").write_text(source_text(commit))
    size = sum(p.stat().st_size for p in files(BUNDLED).values())
    print("copied %d files (%.1f MB) from %s at %s" % (len(want), size / 1e6, REPO, commit[:12]))
    return 0


if __name__ == "__main__":
    if sys.argv[1:] not in ([], ["--check"]):
        sys.exit(__doc__)
    sys.exit(check() if sys.argv[1:] else sync())
