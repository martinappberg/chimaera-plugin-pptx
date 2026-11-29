#!/usr/bin/env python3
"""Decks of converted SVGs in real PowerPoint for Mac: export, edit, and time it.

Standard library only.

    powerpoint_check.py open <deck.pptx> ...       per deck: open, count its slides, close (no repair prompt = it opens)
    powerpoint_check.py export <deck.pptx> ...     per deck: open, save as PDF beside the deck, close
    powerpoint_check.py edit <deck.pptx> --slide N --part NAME [--group NAME] [--out saved.pptx]
                                                   open; on slide N ungroup the figure's top group, give the
                                                   shape called NAME a red fill and an Appear effect, save in
                                                   place, close; print what the saved file holds as JSON
    powerpoint_check.py timing <deck.pptx> --slide N
                                                   open; time selecting every shape on the slide, moving the top
                                                   group, adding effects, ungrouping every group, recolouring and
                                                   moving every shape, saving the copy in the work folder;
                                                   print the seconds as JSON

Every deck is copied into the work folder under the name `svgr-<name>.pptx` and opened from there; only files named
`svgr-*` in that folder are this script's, and each is removed when it is done.

The rules it keeps (several sessions script the same PowerPoint):
- Before every scripted step it lists the open presentation names; while any is not `svgr-*` it waits (every 20 s, at
  most 10 minutes), then stops. A listing that fails is "not safe": it stops.
- It opens with `open -g -a "Microsoft PowerPoint" <file>` (LaunchServices hands PowerPoint access to the file; a path
  sent by AppleScript made it ask "Grant File Access"), one deck at a time, counts the deck as open only when
  PowerPoint lists it and its `~$` owner file is there, opens once more if it is not listed after half the wait, and
  closes only what it opened, by name, `saving no`.
- It never quits PowerPoint, never starts a slide show and never clicks, dismisses or answers a dialog.
- One run at a time: a lock file in the work folder stops a second run, which would take this run's `svgr-*` decks
  for its own.
- A deck that is not listed 45 s after the open, any window PowerPoint shows that is not one of its presentations (a
  repair prompt, "Grant File Access"), an AppleScript call that runs out of time: reported, left as it is, and the run
  stops. That deck FAILED and a person must look.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
import zipfile
from pathlib import Path

PREFIX = "svgr-"
# A folder PowerPoint has already saved and exported in, so it asks for no access.
DEFAULT_WORK = Path.home() / "dev/chimaera-pptx-harness/powerpoint-film/ppt"
WORK = Path(os.environ.get("SVGR_WORK", str(DEFAULT_WORK)))
OSA_WALL = int(os.environ.get("SVGR_OSA_WALL", "320"))   # seconds around every osascript (AppleScript's own limit is 300)
OPEN_WAIT = 45
START_WINDOWS = {"Open new and recent files"}
FOREIGN_POLL = 20
FOREIGN_MAX = 600


class Stop(Exception):
    """A problem that ends the run; the deck in hand failed."""


class Stuck(Stop):
    """PowerPoint shows a window that is not ours to answer, or gave no answer in time: nothing more is sent to it, and
    the deck in hand is left exactly as it is for a person."""


def log(msg):
    print("[%s] %s" % (time.strftime("%H:%M:%S"), msg), file=sys.stderr, flush=True)


def osa(lines, args=None):
    """Run AppleScript (argv passed as `on run argv`) under a wall-clock limit."""
    cmd = ["osascript"]
    for line in ["on run argv", "with timeout of 300 seconds", *lines, "end timeout", "end run"]:
        cmd += ["-e", line]
    cmd += args or []
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=OSA_WALL)
    except subprocess.TimeoutExpired as e:
        raise Stuck("osascript gave no answer within %d s: %r" % (OSA_WALL, lines)) from e
    if r.returncode != 0:
        raise Stop("osascript failed (%d): %s for %r" % (r.returncode, r.stderr.strip(), lines))
    return r.stdout.strip()


def running():
    return subprocess.run(["pgrep", "-x", "Microsoft PowerPoint"], capture_output=True, timeout=10).returncode == 0


def open_names():
    """The open presentations' names; raises Stop when listing fails."""
    if not running():
        return []
    text = osa(['tell application "Microsoft PowerPoint"', "set nms to name of every presentation", "end tell",
                'if nms is missing value then return ""', "set AppleScript's text item delimiters to linefeed",
                "return nms as text"])
    return [n for n in text.split("\n") if n]


def windows():
    """PowerPoint's window names, read through System Events (read-only)."""
    if not running():
        return []
    text = osa(["set nms to {}", 'tell application "System Events"',
                'repeat with w in (every window of process "Microsoft PowerPoint")', "set n to name of w",
                'if n is missing value or n is "" then set n to "(untitled)"', "try",
                'if subrole of w is "AXDialog" then set n to "(dialog) " & n', "end try", "set end of nms to n",
                "end repeat", "end tell", "set AppleScript's text item delimiters to linefeed", "return nms as text"])
    return [n.strip() or "(untitled)" for n in text.split("\n") if n]


def stranger_windows(names):
    """Windows that are not an open presentation: a dialog, a prompt."""
    stems = {n[:-5] if n.endswith(".pptx") else n for n in names}
    out = []
    for w in windows():
        stem = w[:-5] if w.endswith(".pptx") else w
        if stem not in stems and w not in names and w not in START_WINDOWS:
            out.append(w)
    return out


def safe():
    """Wait until every open presentation is ours; the names, or Stop."""
    waited = 0
    while True:
        names = open_names()
        foreign = [n for n in names if not n.startswith(PREFIX)]
        if not foreign:
            return names
        if waited >= FOREIGN_MAX:
            raise Stop("other sessions' presentations still open after %d s: %s" % (FOREIGN_MAX, foreign))
        log("waiting: other presentations open %s" % foreign)
        time.sleep(FOREIGN_POLL)
        waited += FOREIGN_POLL


def work_name(deck):
    stem = Path(deck).stem
    return (stem if stem.startswith(PREFIX) else PREFIX + stem) + ".pptx"


def open_deck(deck):
    """Copy the deck into the work folder and open it there; (name, seconds to open)."""
    if not WORK.is_dir():
        raise Stop("work folder %s is missing (set SVGR_WORK)" % WORK)
    # Not running: opening the deck starts it (nothing else is launched), and a cold start takes longer.
    cold = not running()
    name = work_name(deck)
    work = WORK / name
    owner = WORK / ("~$" + name)
    if owner.exists():
        raise Stop("an owner file %s exists: the deck is open somewhere" % owner.name)
    names = safe()
    if name in names:
        raise Stop("%s is already open" % name)
    strange = stranger_windows(names)
    if strange:
        raise Stop("PowerPoint shows windows that are no presentation: %s" % strange)
    shutil.copyfile(deck, work)

    def is_open():
        return name in open_names() and owner.exists()

    def launch():
        r = subprocess.run(["open", "-g", "-a", "Microsoft PowerPoint", str(work)], capture_output=True, text=True,
                           timeout=120)
        if r.returncode != 0:
            raise Stop("open failed (%d): %s" % (r.returncode, r.stderr.strip()))

    log("open %s" % name)
    start = time.time()
    launch()
    retried = False
    while not is_open():
        waited = time.time() - start
        strange = stranger_windows(open_names())
        if strange:
            raise Stop("while opening %s PowerPoint shows %s: a prompt; not answered" % (name, strange))
        if waited > (OPEN_WAIT * 3 if cold else OPEN_WAIT):
            raise Stop("%s not open %d s after the open (retried: %s); windows: %s"
                       % (name, OPEN_WAIT, retried, windows()))
        if waited > (OPEN_WAIT * 3 if cold else OPEN_WAIT) / 2 and not retried and name not in open_names():
            log("%s not listed after %d s: opening once more" % (name, waited))
            launch()
            retried = True
        time.sleep(0.5)
    return name, round(time.time() - start, 2)


def check_no_prompt(name, what):
    strange = stranger_windows(open_names())
    if strange:
        raise Stuck("after %s of %s PowerPoint shows %s: not answered" % (what, name, strange))


def close_deck(name):
    safe()
    osa(['tell application "Microsoft PowerPoint"', "close presentation (item 1 of argv) saving no", "end tell"],
        [name])
    for _ in range(40):
        if name not in open_names():
            break
        time.sleep(0.5)
    else:
        raise Stop("%s is still listed after close" % name)
    log("closed %s" % name)


def close_after(name):
    """In a `finally`: close the deck, unless its work ended Stuck. Then it is left open as it is and nothing more is
    sent to PowerPoint (a close would be a command sent past a prompt). True when the deck is closed."""
    if isinstance(sys.exc_info()[1], Stuck):
        log("%s is left as it is: a person must look" % name)
        return False
    if name in open_names():
        close_deck(name)
    return True


def remove_work(name):
    for p in (WORK / name, WORK / (Path(name).stem + ".pdf")):
        if p.exists() and p.name.startswith(PREFIX):
            p.unlink()


def cmd_open(decks):
    results = []
    for deck in decks:
        deck = Path(deck).resolve()
        name, secs = open_deck(deck)
        try:
            check_no_prompt(name, "open")
            safe()
            n = osa(['tell application "Microsoft PowerPoint"',
                     "return count of slides of presentation (item 1 of argv)", "end tell"], [name])
            check_no_prompt(name, "count")
            results.append({"deck": deck.name, "seconds_to_open": secs, "slides": int(n)})
        finally:
            if close_after(name):
                remove_work(name)
    print(json.dumps(results, indent=1))


def cmd_export(decks):
    results = []
    for deck in decks:
        deck = Path(deck).resolve()
        name, secs = open_deck(deck)
        pdf = WORK / (Path(name).stem + ".pdf")
        try:
            check_no_prompt(name, "open")
            safe()
            t0 = time.time()
            osa(['tell application "Microsoft PowerPoint"',
                 "save presentation (item 1 of argv) in (POSIX file (item 2 of argv)) as save as PDF", "end tell"],
                [name, str(pdf)])
            for _ in range(240):
                if pdf.exists() and pdf.stat().st_size > 0:
                    break
                time.sleep(0.5)
            check_no_prompt(name, "export")
            if not pdf.exists():
                raise Stop("%s: the export wrote no PDF" % name)
            out = deck.with_suffix(".pdf")
            shutil.copyfile(pdf, out)
            results.append({"deck": deck.name, "seconds_to_open": secs, "seconds_to_export": round(time.time() - t0, 2),
                            "pdf": str(out)})
        finally:
            if close_after(name):
                remove_work(name)
    print(json.dumps(results, indent=1))


NS = {"p": "http://schemas.openxmlformats.org/presentationml/2006/main",
      "a": "http://schemas.openxmlformats.org/drawingml/2006/main"}


def slide_facts(deck, slide, part):
    """What slide N of a saved deck holds: top-level object names, groups, the part's fill and the effects on it."""
    import xml.etree.ElementTree as ET
    with zipfile.ZipFile(deck) as z:
        names = sorted((n for n in z.namelist() if re.fullmatch(r"ppt/slides/slide\d+\.xml", n)),
                       key=lambda n: int(re.findall(r"\d+", n)[-1]))
        root = ET.fromstring(z.read(names[slide - 1]))
    tree = root.find("p:cSld/p:spTree", NS)
    top, groups, ids = [], 0, {}
    for el in tree:
        tag = el.tag.rsplit("}", 1)[-1]
        if tag in ("sp", "cxnSp", "pic", "grpSp"):
            c = el.find(".//p:cNvPr", NS)
            top.append((tag, c.get("name")))
    for el in tree.iter():
        tag = el.tag.rsplit("}", 1)[-1]
        if tag == "grpSp":
            groups += 1
        if tag in ("sp", "cxnSp", "pic"):
            c = el.find(".//p:cNvPr", NS)
            ids[c.get("name")] = (c.get("id"), el)
    fill = None
    targets = []
    if part in ids:
        sid, el = ids[part]
        f = el.find("p:spPr/a:solidFill/a:srgbClr", NS)
        if f is None:
            f = el.find("p:spPr/a:ln/a:solidFill/a:srgbClr", NS)
        fill = f.get("val") if f is not None else None
        for t in root.iter("{%s}spTgt" % NS["p"]):
            if t.get("spid") == sid:
                targets.append(sid)
    return {"top_level": len(top), "top_level_names": [n for _, n in top][:12], "groups": groups,
            "objects": len(ids), "part_found": part in ids,
            "part_is_line": part in ids and ids[part][1].tag.endswith("}cxnSp"), "part_fill": fill, "effects_on_part": len(targets),
            "has_timing": root.find("p:timing", NS) is not None}


def cmd_edit(deck, slide, part, out, group=None):
    deck = Path(deck).resolve()
    before = slide_facts(deck, slide, part)
    name, secs = open_deck(deck)
    try:
        check_no_prompt(name, "open")
        safe()
        got = osa(['tell application "Microsoft PowerPoint"',
                   "set pres to presentation (item 1 of argv)",
                   "set sl to slide ((item 2 of argv) as integer) of pres",
                   "set n0 to count of shapes of sl",
                   # the figure is the slide's one group: ungroup it
                   "set g to missing value",
                   "repeat with i from 1 to n0",
                   "if (shape type of shape i of sl) is shape type group then",
                   'if (item 4 of argv) is "" or (name of shape i of sl) is (item 4 of argv) then',
                   "set g to shape i of sl",
                   "exit repeat",
                   "end if",
                   "end if",
                   "end repeat",
                   'if g is missing value then error "no group on the slide"',
                   "ungroup g",
                   "set n1 to count of shapes of sl",
                   "set target to missing value",
                   "repeat with i from 1 to n1",
                   "if (name of shape i of sl) is (item 3 of argv) then",
                   "set target to shape i of sl",
                   "exit repeat",
                   "end if",
                   "end repeat",
                   'if target is missing value then error "no shape of that name after ungrouping"',
                   # a line has no fill to colour: its line takes the colour
                   "if (item 5 of argv) is \"line\" then",
                   "set fore color of line format of target to {255, 0, 0}",
                   "else",
                   "set fore color of fill format of target to {255, 0, 0}",
                   "end if",
                   "set fx to add effect (main sequence of timeline of sl) for target fx animation type appear",
                   "save pres",
                   'return (n0 as text) & " " & (n1 as text)',
                   "end tell"], [name, str(slide), part, group or "", "line" if before.get("part_is_line") else "fill"])
        check_no_prompt(name, "edit and save")
        n0, n1 = (int(x) for x in got.split())
    finally:
        close_after(name)
    saved = Path(out) if out else deck.with_name(deck.stem + "-saved.pptx")
    shutil.copyfile(WORK / name, saved)
    remove_work(name)
    after = slide_facts(saved, slide, part)
    print(json.dumps({"deck": deck.name, "seconds_to_open": secs, "shapes_before_ungroup": n0,
                      "shapes_after_ungroup": n1, "before": before, "after": after, "saved": str(saved)}, indent=1))


def cmd_timing(deck, slide):
    deck = Path(deck).resolve()
    name, secs = open_deck(deck)
    res = {"deck": deck.name, "seconds_to_open": secs}
    try:
        check_no_prompt(name, "open")
        safe()

        def timed(key, lines):
            t0 = time.time()
            got = osa(['tell application "Microsoft PowerPoint"', "set pres to presentation (item 1 of argv)",
                       "set sl to slide ((item 2 of argv) as integer) of pres", *lines, "end tell"],
                      [name, str(slide)])
            res[key] = round(time.time() - t0, 2)
            return got

        res["top_level_shapes"] = int(timed("count_s", ["return count of shapes of sl"]))
        timed("move_group_s", ["set g to shape 1 of sl", "set left position of g to (left position of g) + 10",
                               "set top of g to (top of g) + 10"])
        timed("effect_on_group_s", ["set g to shape 1 of sl",
                                    "add effect (main sequence of timeline of sl) for g fx animation type appear"])
        # ungroup the figure and every group inside it: what a person does to edit single shapes
        res["shapes_when_flat"] = int(timed("ungroup_all_s", [
            "repeat", "set found to false",
            "repeat with i from (count of shapes of sl) to 1 by -1",
            "if (shape type of shape i of sl) is shape type group then",
            "ungroup (shape i of sl)", "set found to true", "end if", "end repeat",
            "if not found then exit repeat", "end repeat", "return count of shapes of sl"]))
        timed("recolour_every_shape_s", ["repeat with i from 1 to (count of shapes of sl)", "try",
                                         "set fore color of fill format of shape i of sl to {0, 90, 160}", "end try",
                                         "end repeat"])
        timed("move_every_shape_s", ["repeat with i from 1 to (count of shapes of sl)",
                                     "set left position of shape i of sl to (left position of shape i of sl) + 5",
                                     "end repeat"])
        timed("effect_on_each_of_20_s", ["repeat with i from 1 to 20",
                                         "add effect (main sequence of timeline of sl) for (shape i of sl) "
                                         "fx animation type appear", "end repeat"])
        timed("save_s", ["save pres"])
        check_no_prompt(name, "timing")
    finally:
        if close_after(name):
            remove_work(name)
    print(json.dumps(res, indent=1))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    o = sub.add_parser("open")
    o.add_argument("decks", nargs="+")
    e = sub.add_parser("export")
    e.add_argument("decks", nargs="+")
    d = sub.add_parser("edit")
    d.add_argument("deck")
    d.add_argument("--slide", type=int, default=1)
    d.add_argument("--part", required=True)
    d.add_argument("--out")
    d.add_argument("--group", help="the name of the group to ungroup (default: the slide's first group)")
    t = sub.add_parser("timing")
    t.add_argument("deck")
    t.add_argument("--slide", type=int, default=1)
    a = ap.parse_args(argv)
    import fcntl
    if not WORK.is_dir():
        print("STOPPED: work folder %s is missing (set SVGR_WORK)" % WORK, file=sys.stderr)
        return 3
    lock = open(WORK / ".svgr.lock", "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        print("STOPPED: another powerpoint_check.py run holds %s" % lock.name, file=sys.stderr)
        return 3
    try:
        if a.cmd == "open":
            cmd_open(a.decks)
        elif a.cmd == "export":
            cmd_export(a.decks)
        elif a.cmd == "edit":
            cmd_edit(a.deck, a.slide, a.part, a.out, a.group)
        else:
            cmd_timing(a.deck, a.slide)
    except Stop as s:
        print("STOPPED: %s" % s, file=sys.stderr)
        return 3
    return 0


if __name__ == "__main__":
    sys.exit(main())
