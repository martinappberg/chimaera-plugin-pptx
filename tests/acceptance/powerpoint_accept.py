#!/usr/bin/env python3
"""Open, save and close written decks in PowerPoint for Mac, one at a time.

Standard library only. Usage (tests/acceptance/README.md has the whole loop):

    powerpoint_accept.py prepare <dir>                copy <dir>/a3-*.pptx into the work folder
    powerpoint_accept.py run <dir> [--only GLOB] [--limit N]
                                                      per deck: open, save in place, close,
                                                      copy back as <name>-saved.pptx
    powerpoint_accept.py parts <dir>                  per pair, which zip parts PowerPoint
                                                      rewrote: <name>.parts.json

The rules it keeps (several sessions script the same PowerPoint):
- Before every scripted step it lists the open presentation names; while any
  is not `a3-*` it waits (every 20 s, at most 10 minutes), then stops. A
  listing that fails is "not safe": it stops.
- It opens with `open -g -a "Microsoft PowerPoint" <file>` (LaunchServices
  hands PowerPoint access to the file; a path sent by AppleScript made it ask
  "Grant File Access"), one deck at a time, counts the deck as open only when
  PowerPoint lists it and its `~$` owner file is there, opens once more if it
  is not listed after half the wait, and closes only what it opened, by name,
  `saving no`.
  It never quits PowerPoint, never starts a slide show and never clicks,
  dismisses or answers a dialog.
- A deck that is not listed 45 s after the open, any window PowerPoint shows
  that is not one of its presentations (a repair prompt, "Grant File Access"),
  an AppleScript call that runs out of time: recorded, left as it is, and the
  run stops. That deck FAILED acceptance and a person must look.

PowerPoint saves only a presentation it counts as changed, so `run` sets one
shape's name to itself before `save` (nothing the reader sees changes).
"""

from __future__ import annotations

import argparse
import fnmatch
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
import zipfile
from pathlib import Path

PREFIX = "a3-"
# PowerPoint's own container would need no folder permission, but this Mac
# refuses a terminal process there ("Operation not permitted"). This folder is
# one PowerPoint has already saved decks in place in; only a3-* files in it
# are this harness's, and each is removed once copied back out.
DEFAULT_WORK = Path.home() / "dev/chimaera-pptx-harness/powerpoint-film/ppt"
WORK = Path(os.environ.get("A3_WORK", str(DEFAULT_WORK)))

OSA_WALL = 200  # seconds, around every osascript (AppleScript's own limit is 180): a save took over 60 s with the Mac at load 60
OPEN_WAIT = 45
# PowerPoint's own start window (shown when it runs with no presentation, for
# example after a person cancelled a prompt): not a dialog about a deck.
START_WINDOWS = {"Open new and recent files"}
FOREIGN_POLL = 20
FOREIGN_MAX = 600


class Stop(Exception):
    """A problem that ends the run; the deck in hand failed acceptance."""


def osa(lines: list[str], args: list[str] | None = None) -> str:
    """Run AppleScript (argv passed as `on run argv`) under a wall-clock limit."""
    cmd = ["osascript"]
    for line in ["on run argv", "with timeout of 180 seconds", *lines, "end timeout", "end run"]:
        cmd += ["-e", line]
    cmd += args or []
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=OSA_WALL)
    except subprocess.TimeoutExpired as e:
        raise Stop(f"osascript gave no answer within {OSA_WALL} s: {lines!r}") from e
    if r.returncode != 0:
        raise Stop(f"osascript failed ({r.returncode}): {r.stderr.strip()} for {lines!r}")
    return r.stdout.strip()


def running() -> bool:
    r = subprocess.run(["pgrep", "-x", "Microsoft PowerPoint"], capture_output=True, timeout=10)
    return r.returncode == 0


def open_names() -> list[str]:
    """The open presentations' names; raises Stop when listing fails."""
    if not running():
        return []
    text = osa(
        [
            'tell application "Microsoft PowerPoint"',
            "set nms to name of every presentation",
            "end tell",
            'if nms is missing value then return ""',
            "set AppleScript's text item delimiters to linefeed",
            "return nms as text",
        ]
    )
    return [n for n in text.split("\n") if n]


def windows() -> list[str]:
    """PowerPoint's window names, read through System Events (read-only)."""
    if not running():
        return []
    text = osa(
        [
            "set nms to {}",
            'tell application "System Events"',
            'repeat with w in (every window of process "Microsoft PowerPoint")',
            "set n to name of w",
            'if n is missing value or n is "" then set n to "(untitled)"',
            # A dialog (a repair prompt has no name at all) is never a deck's
            # window, whatever it is called.
            'try',
            'if subrole of w is "AXDialog" then set n to "(dialog) " & n',
            'end try',
            "set end of nms to n",
            "end repeat",
            "end tell",
            "set AppleScript's text item delimiters to linefeed",
            "return nms as text",
        ]
    )
    # An untitled window is a dialog, or PowerPoint's stuck state: never ours.
    # Names are trimmed: the repair prompt's name was whitespace only, and
    # run 2 took it for no window at all and went on to a save that did
    # nothing.
    return [n.strip() or "(untitled)" for n in text.split("\n") if n]


def stranger_windows(names: list[str]) -> list[str]:
    """Windows that are not an open presentation: a dialog, a prompt."""
    stems = {n.removesuffix(".pptx") for n in names}
    return [
        w
        for w in windows()
        if w.removesuffix(".pptx") not in stems and w not in names and w not in START_WINDOWS
    ]


def safe(log) -> list[str]:
    """Wait until every open presentation is ours; the names, or Stop."""
    waited = 0
    while True:
        names = open_names()  # a failed listing raises Stop: not safe
        foreign = [n for n in names if not n.startswith(PREFIX)]
        if not foreign:
            return names
        if waited >= FOREIGN_MAX:
            raise Stop(f"other sessions' presentations still open after {FOREIGN_MAX} s: {foreign}")
        log(f"waiting: other presentations open {foreign}")
        time.sleep(FOREIGN_POLL)
        waited += FOREIGN_POLL


def sha(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def decks_of(d: Path, only: str | None, limit: int | None) -> list[Path]:
    all_ = sorted(
        p
        for p in d.glob(f"{PREFIX}*.pptx")
        if not p.stem.endswith("-saved") and not p.name.startswith("~$")
    )
    if only:
        all_ = [p for p in all_ if fnmatch.fnmatch(p.name, only)]
    return all_[:limit] if limit else all_


def prepare(d: Path, only: str | None, limit: int | None) -> None:
    if not WORK.is_dir():
        sys.exit(f"work folder {WORK} is missing (set A3_WORK)")
    for p in decks_of(d, only, limit):
        shutil.copyfile(p, WORK / p.name)
        print(f"{p.name} -> {WORK / p.name}")


def present(name: str) -> bool:
    return name in open_names()


def run(d: Path, only: str | None, limit: int | None) -> int:
    out = d / "acceptance.json"
    results = json.loads(out.read_text()) if out.exists() else []
    t0 = time.time()

    def log(msg: str) -> None:
        print(f"[{time.strftime('%H:%M:%S')}] {msg}", flush=True)

    def keep(rec: dict) -> None:
        nonlocal results
        results = [r for r in results if r["deck"] != rec["deck"]] + [rec]
        out.write_text(json.dumps(results, indent=2) + "\n")

    for src in decks_of(d, only, limit):
        name = src.name
        work = WORK / name
        rec = {
            "deck": name,
            "opened": False,
            "seconds_to_open": None,
            "saved": False,
            "closed": False,
            "problem": None,
            "at": time.strftime("%Y-%m-%dT%H:%M:%S"),
        }
        keep(rec)
        try:
            if not work.exists() or sha(work) != sha(src):
                raise Stop(f"{work} is missing or not a copy of {src}: run `prepare` first")
            if (WORK / f"~${name}").exists():
                raise Stop(f"an owner file ~${name} exists: the deck is open somewhere")
            names = safe(log)
            if name in names:
                raise Stop(f"{name} is already open")
            if stranger_windows(names):
                raise Stop(f"PowerPoint shows windows that are no presentation: {stranger_windows(names)}")
            before = sha(work)
            log(f"open {name}")
            start = time.time()
            # Through LaunchServices: it hands PowerPoint access to the file
            # itself. A path sent by AppleScript does not, and PowerPoint then
            # asks ("Grant File Access") and blocks every session. `-g` keeps
            # it off the screen. The command can silently do nothing on this
            # Mac, so the deck counts as open only when PowerPoint lists it
            # AND its owner file is beside it; one retry, then a problem.
            def is_open() -> bool:
                return present(name) and (WORK / f"~${name}").exists()

            def launch() -> None:
                r = subprocess.run(
                    ["open", "-g", "-a", "Microsoft PowerPoint", str(work)],
                    capture_output=True,
                    text=True,
                    timeout=OSA_WALL,
                )
                if r.returncode != 0:
                    raise Stop(f"open failed ({r.returncode}): {r.stderr.strip()}")

            launch()
            retried = False
            while not is_open():
                waited = time.time() - start
                strange = stranger_windows(open_names())
                if strange:
                    raise Stop(f"while opening {name} PowerPoint shows {strange}: a prompt; not answered")
                if waited > OPEN_WAIT:
                    raise Stop(f"{name} not open {OPEN_WAIT} s after the open (retried: {retried}); windows: {windows()}")
                if waited > OPEN_WAIT / 2 and not retried and not present(name):
                    log(f"{name} not listed after {int(waited)} s: opening once more")
                    launch()
                    retried = True
                time.sleep(1)
            rec["opened"] = True
            rec["seconds_to_open"] = round(time.time() - start, 1)
            keep(rec)
            time.sleep(2)  # a repair prompt comes up just after the window
            strange = stranger_windows(safe(log))
            if strange:
                raise Stop(f"after opening {name} PowerPoint shows {strange}: a prompt; not answered")
            log(f"opened in {rec['seconds_to_open']} s; mark changed and save")
            safe(log)
            touched = osa(
                [
                    'tell application "Microsoft PowerPoint"',
                    "set p to presentation (item 1 of argv)",
                    "repeat with i from 1 to count of slides of p",
                    "set s to slide i of p",
                    "if (count of shapes of s) > 0 then",
                    "set nm to name of shape 1 of s",
                    "set name of shape 1 of s to nm",
                    'return "slide " & i',
                    "end if",
                    "end repeat",
                    'return "none"',
                    "end tell",
                ],
                [name],
            )
            safe(log)
            osa(['tell application "Microsoft PowerPoint" to save presentation (item 1 of argv)'], [name], )
            # The save returns before the file lands on a slow disk.
            for _ in range(20):
                if sha(work) != before:
                    break
                time.sleep(0.5)
            rec["saved"] = sha(work) != before
            rec["touched"] = touched
            keep(rec)
            if not rec["saved"]:
                raise Stop(f"save returned but {work} did not change (touched: {touched})")
            strange = stranger_windows(safe(log))
            if strange:
                raise Stop(f"after saving {name} PowerPoint shows {strange}: not answered")
            log(f"saved; close {name}")
            safe(log)
            osa(['tell application "Microsoft PowerPoint" to close presentation (item 1 of argv) saving no'], [name])
            for _ in range(20):
                if not present(name):
                    break
                time.sleep(0.5)
            rec["closed"] = not present(name)
            keep(rec)
            if not rec["closed"]:
                raise Stop(f"{name} still listed after close")
            for _ in range(20):
                if not (WORK / f"~${name}").exists():
                    break
                time.sleep(0.5)
            saved = d / f"{src.stem}-saved.pptx"
            shutil.copyfile(work, saved)
            work.unlink()
            log(f"{name}: accepted by PowerPoint -> {saved.name}")
        except Stop as e:
            rec["problem"] = str(e)
            keep(rec)
            log(f"STOP: {e}")
            log("nothing was clicked or answered; that deck failed acceptance and a person must look")
            return 1
    log(f"done in {round(time.time() - t0)} s")
    return 0


def parts(d: Path) -> None:
    """Per pair: which zip parts a save rewrote, by name."""
    for p in decks_of(d, None, None):
        saved = d / f"{p.stem}-saved.pptx"
        if not saved.exists():
            continue
        with zipfile.ZipFile(p) as a, zipfile.ZipFile(saved) as b:
            na, nb = a.namelist(), b.namelist()
            sa, sb = set(na), set(nb)
            same, differ = [], []
            for n in sorted(sa & sb):
                (same if a.read(n) == b.read(n) else differ).append(n)
            rep = {
                "deck": p.name,
                "identical": same,
                "rewritten": differ,
                "only_written": sorted(sa - sb),
                "only_saved": sorted(sb - sa),
                "order_same": [n for n in na if n in sb] == [n for n in nb if n in sa],
            }
        (d / f"{p.stem}.parts.json").write_text(json.dumps(rep, indent=2) + "\n")
        print(
            f"{p.name}: {len(same)} identical, {len(differ)} rewritten, "
            f"{len(rep['only_written'])} dropped, {len(rep['only_saved'])} added"
        )


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cmd", choices=["prepare", "run", "parts"])
    ap.add_argument("dir", type=Path)
    ap.add_argument("--only", help="a glob on deck file names, e.g. 'a3-slides-*'")
    ap.add_argument("--limit", type=int)
    a = ap.parse_args()
    d = a.dir.resolve()
    if not d.is_dir():
        sys.exit(f"{d} is not a folder")
    if a.cmd == "prepare":
        prepare(d, a.only, a.limit)
        return 0
    if a.cmd == "parts":
        parts(d)
        return 0
    return run(d, a.only, a.limit)


if __name__ == "__main__":
    sys.exit(main())
