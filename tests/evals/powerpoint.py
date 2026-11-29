#!/usr/bin/env python3
"""Real PowerPoint for the agent evals, with the acceptance harness's rules
(`tests/acceptance/powerpoint_accept.py`, imported, not copied), for decks
named `a3e-*.pptx`. Standard library only; macOS with PowerPoint for Mac.

    powerpoint.py hold <file.pptx>        task k: PowerPoint opens the deck before the turn
    powerpoint.py release <file.pptx>     ... and closes it, by name, saving no; ok only when
                                          this close happened (listed before, gone after, owner
                                          file gone, no dialog after it)
    powerpoint.py accept <runs/LABEL> [--compare CARGO]
                                          every deck the runs left, one at a time: opened with
                                          no prompt, saved, closed; per run `powerpoint.json`

The rules, as the acceptance harness keeps them (several sessions script the
same PowerPoint): the open presentation names are listed before every step and
nothing is done while a name that is not `a3e-*` is open (it waits 20 s at a
time, 10 minutes at most); decks are opened with `open -g -a "Microsoft
PowerPoint" <file>` and count as open only when PowerPoint lists the name and
the `~$` owner file is beside it; any window that is not a presentation (a
repair prompt, "Grant File Access") is a stop: nothing is clicked, dismissed or
answered, and a person must look; only our own deck is closed, by name, saving
no; PowerPoint is never quit; AppleScript calls have 180 s.

Every line of output is JSON: {"ok": bool, ...}. A stop exits 1.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "acceptance"))
import powerpoint_accept as pa  # noqa: E402

PREFIX = "a3e-"
pa.PREFIX = PREFIX  # the harness's waits and listings now treat only a3e-* as ours


def say(**kw) -> None:
    print(json.dumps(kw, ensure_ascii=False), flush=True)


def log(msg: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", file=sys.stderr, flush=True)


def hold(path: Path) -> int:
    """Open one a3e- deck in PowerPoint and leave it open (task k)."""
    name = path.name
    if not name.startswith(PREFIX):
        say(ok=False, problem=f"{name} is not an {PREFIX}* deck")
        return 1
    owner = path.parent / f"~${name}"
    try:
        if owner.exists():
            raise pa.Stop(f"an owner file {owner.name} exists: the deck is open somewhere")
        names = pa.safe(log)
        if name in names:
            raise pa.Stop(f"{name} is already open")
        strange = pa.stranger_windows(names)
        if strange:
            raise pa.Stop(f"PowerPoint shows windows that are no presentation: {strange}")
        start = time.time()

        def launch() -> None:
            r = subprocess.run(["open", "-g", "-a", "Microsoft PowerPoint", str(path)],
                               capture_output=True, text=True, timeout=pa.OSA_WALL)
            if r.returncode != 0:
                raise pa.Stop(f"open failed ({r.returncode}): {r.stderr.strip()}")

        launch()
        retried = False
        while not (name in pa.open_names() and owner.exists()):
            waited = time.time() - start
            strange = pa.stranger_windows(pa.open_names())
            if strange:
                raise pa.Stop(f"while opening {name} PowerPoint shows {strange}: a prompt; not answered")
            if waited > pa.OPEN_WAIT:
                raise pa.Stop(f"{name} not open {pa.OPEN_WAIT} s after the open (retried: {retried})")
            if waited > pa.OPEN_WAIT / 2 and not retried and name not in pa.open_names():
                launch()
                retried = True
            time.sleep(1)
        seconds = round(time.time() - start, 1)
        time.sleep(2)  # a repair prompt comes up just after the window
        strange = pa.stranger_windows(pa.safe(log))
        if strange:
            raise pa.Stop(f"after opening {name} PowerPoint shows {strange}: a prompt; not answered")
        say(ok=True, opened=True, seconds_to_open=seconds)
        return 0
    except pa.Stop as e:
        say(ok=False, problem=str(e))
        return 1


def release(path: Path) -> int:
    """Close our own deck by name, saving no; never quit PowerPoint."""
    name = path.name
    if not name.startswith(PREFIX):
        say(ok=False, problem=f"{name} is not an {PREFIX}* deck")
        return 1
    try:
        names = pa.safe(log)
        if name not in names:
            # Something else closed it (or it never opened): this harness's close
            # did not happen, and the run that relies on it is invalid, not passed.
            say(ok=False, closed=False, listed_before=False, problem=f"{name} was not open: this harness closed nothing")
            return 1
        strange = pa.stranger_windows(names)
        if strange:
            raise pa.Stop(f"PowerPoint shows {strange}: a prompt; not answered, {name} left open")
        owner = path.parent / f"~${name}"
        pa.osa(['tell application "Microsoft PowerPoint" to close presentation (item 1 of argv) saving no'], [name])
        for _ in range(40):
            if name not in pa.open_names() and not owner.exists():
                break
            time.sleep(0.5)
        closed = name not in pa.open_names()
        time.sleep(1)  # a dialog the close raised comes up just after
        dialog = pa.stranger_windows(pa.open_names())
        ok = closed and not owner.exists() and not dialog
        say(ok=ok, closed=closed, listed_before=True, owner_left=owner.exists(), dialog=dialog or None,
            **({} if ok else {"problem": f"after the close: {'still open' if not closed else ''} "
                                        f"{'owner file left' if owner.exists() else ''} {dialog or ''}".strip()}))
        return 0 if ok else 1
    except pa.Stop as e:
        say(ok=False, problem=str(e))
        return 1


def accept(runs: Path, cargo: str | None) -> int:
    """Every deck the runs under `runs` left (ws/*.pptx), copied as
    a3e-<label>-<run>-<deck>.pptx into runs/<label>/_powerpoint/<time>/, through the
    acceptance harness one at a time. Runs that have a powerpoint.json
    already are skipped. With --compare, the plugin's reader compares each
    deck with PowerPoint's save (accept_compare)."""
    batch = runs / "_powerpoint" / time.strftime("%Y%m%d-%H%M%S")
    batch.mkdir(parents=True)
    todo: dict[str, tuple[Path, str]] = {}
    for run in sorted(p for p in runs.iterdir() if p.is_dir() and (p / "meta.json").exists()):
        if (run / "powerpoint.json").exists():
            continue
        for deck in sorted((run / "ws").glob("*.pptx")):
            if deck.name.startswith("~$"):
                continue
            stem = deck.stem.removeprefix(PREFIX)
            name = f"{PREFIX}{runs.name}-{run.name}-{stem}.pptx"
            shutil.copyfile(deck, batch / name)
            todo[name] = (run, deck.name)
    if not todo:
        say(ok=True, decks=0)
        return 0
    pa.prepare(batch, None, None)
    code = pa.run(batch, None, None)
    records = {r["deck"]: r for r in json.loads((batch / "acceptance.json").read_text())}
    if cargo and code == 0:
        env = dict(os.environ, A3_COMPARE=str(batch))
        try:
            r = subprocess.run([cargo, "test", "accept_compare", "--", "--ignored", "--nocapture"],
                               cwd=HERE.parents[1], env=env, capture_output=True, text=True, timeout=30 * 60)
            log(r.stdout[-2000:] + r.stderr[-1000:])
        except subprocess.TimeoutExpired:
            log("accept_compare: no answer in 30 minutes; the decks are recorded without a comparison")
    per_run: dict[Path, list] = {}
    for name, (run, deck) in todo.items():
        rec = dict(records.get(name) or {"deck": name, "opened": False, "problem": "not reached (the batch stopped)"})
        rec["file"] = deck
        cmp_ = batch / f"{Path(name).stem}.compare.json"
        if cmp_.exists():
            c = json.loads(cmp_.read_text())
            rec["compared_same"] = c.get("same")
            rec["differences"] = c.get("differences", [])[:10]
        per_run.setdefault(run, []).append(rec)
    for run, recs in per_run.items():
        # A run whose deck the batch never reached keeps no record: the next accept tries it again.
        if all(r.get("problem") != "not reached (the batch stopped)" for r in recs):
            (run / "powerpoint.json").write_text(json.dumps(recs, indent=1, ensure_ascii=False) + "\n")
    # The work folder keeps nothing of ours: the harness removes each deck it finished.
    left = [p.name for p in pa.WORK.glob(f"{PREFIX}*.pptx")]
    say(ok=code == 0, decks=len(todo), left_in_work_folder=left)
    return code


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__)
        return 2
    cmd, arg = sys.argv[1], Path(sys.argv[2]).resolve()
    if cmd == "hold":
        return hold(arg)
    if cmd == "release":
        return release(arg)
    if cmd == "accept":
        cargo = sys.argv[sys.argv.index("--compare") + 1] if "--compare" in sys.argv else None
        return accept(arg, cargo)
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
