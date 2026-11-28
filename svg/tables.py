"""Print the tables of docs/svg-to-shapes.md from measure.py's run folders, so the document's numbers are the runs'.

    python svg/tables.py testset --before RUN --after RUN [--powerpoint RUN ...]
    python svg/tables.py sample --after RUN [--powerpoint RUN ...]

A RUN is a folder measure.py wrote (it holds report.json). Several --powerpoint folders are read as one run: the
PowerPoint scoring is done one deck per group. "Native" and the Rule column are svg.choose.choose on each file's
converter block; nothing else decides them. Percentiles are nearest-rank.
"""
from __future__ import annotations

import argparse
import json
import math
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from svg.choose import choose, is_visible  # noqa: E402


def load(*runs: str) -> dict[str, dict]:
    out: dict[str, dict] = {}
    for run in runs:
        for f in json.loads((Path(run) / "report.json").read_text())["files"]:
            if f["id"] in out:
                raise SystemExit("%s is in two of the runs given" % f["id"])
            out[f["id"]] = f
    return out


def objects(f: dict) -> int:
    stats = f["converter"]["stats"]
    return sum(stats.get(k, 0) for k in ("shapes", "text boxes", "pictures"))


def lost(f: dict) -> tuple[int, int]:
    c = f["converter"]
    return sum(c["warn"].values()), sum(n for k, n in c["approx"].items() if is_visible(k))


def graphics(f: dict) -> float:
    return f["pixels"]["graphics_diff_pct"]


def num(x: float) -> str:
    return "%g" % x


def span(values: list[float]) -> str:
    lo, hi = min(values), max(values)
    return num(lo) if lo == hi else "%s to %s" % (num(lo), num(hi))


def count(n: int) -> str:
    return "{:,}".format(n)


def label_offset(f: dict) -> str:
    labels = (f.get("text_shift_px") or {}).get("labels") or []
    if not labels:
        return "no text"
    return "%g, %g" % (statistics.median(l["dx"] for l in labels), statistics.median(l["dy"] for l in labels))


def percentile(values: list[float], p: float) -> float:
    """Nearest-rank: the smallest value with at least p of the values at or below it."""
    ordered = sorted(values)
    return ordered[max(0, math.ceil(p * len(ordered)) - 1)]


def three(values: list[float]) -> str:
    if not values:
        return ""
    return "%.2f / %.2f / %.2f" % (statistics.median(values), percentile(values, 0.9), max(values))


def why_picture(reason: str) -> str:
    """A short class for a picture's reason, for the sample's last column."""
    if "objects is over" in reason:
        return "over the cap"
    for word, name in (("mask", "a mask that is a real fade"), ("elliptical", "an elliptical radial gradient"),
                       ("group opacity", "group opacity"), ("unknown id", "an id the converter cannot resolve"),
                       ("glow", "a glow filter"), ("text in a clip", "text used as a clip")):
        if word in reason:
            return name
    return reason.split(": ", 1)[-1][:60]


def testset(before: dict, after: dict, ppt: dict) -> None:
    head = ["File", "Objects", "Dropped, counted", "Visible approximations", "Graphics differ (%)"]
    if ppt:
        head += ["In PowerPoint, after (%)", "Label offset in PowerPoint (px: x, y)"]
    head.append("Rule")
    print("| " + " | ".join(head) + " |")
    print("|" + "---|" * len(head))
    tally = {"before": {"shapes": 0, "picture": 0}, "after": {"shapes": 0, "picture": 0}}

    def row(name: str, ids: list[str]) -> None:
        b, a = [before[i] for i in ids], [after[i] for i in ids]
        ob, oa = span([objects(f) for f in b]), span([objects(f) for f in a])
        cells = [name, ob if ob == oa else "%s → %s" % (ob, oa)]
        for k in (0, 1):
            cells.append("%d → %d" % (sum(lost(f)[k] for f in b), sum(lost(f)[k] for f in a)))
        cells.append("%s → %s" % (span([graphics(f) for f in b]), span([graphics(f) for f in a])))
        if ppt:
            p = [ppt[i] for i in ids if i in ppt]
            cells.append(span([graphics(f) for f in p]) if p else "not run")
            cells.append(label_offset(p[0]) if len(p) == 1 else "no text" if p else "not run")
        modes = [sorted({choose(f["converter"]).mode for f in fs}) for fs in (b, a)]
        cells.append("%s → %s" % ("/".join(modes[0]), "/".join(modes[1])))
        print("| " + " | ".join(cells) + " |")

    icons = [i for i in before if i.startswith("icons/")]
    if icons:
        row("icons: %d Lucide" % len(icons), icons)
    for i in before:
        tally["before"][choose(before[i]["converter"]).mode] += 1
        tally["after"][choose(after[i]["converter"]).mode] += 1
        if not i.startswith("icons/"):
            row(i[:-4] if i.endswith(".svg") else i, [i])
    print()
    for when in ("before", "after"):
        print("%s: %d as shapes, %d as pictures" % (when, tally[when]["shapes"], tally[when]["picture"]))
    for i, f in after.items():
        c = choose(f["converter"])
        if c.mode == "picture":
            print("  picture: %s: %s" % (i, c.reason))
        elif f["independent"]["dropped"]:
            print("  shapes with an independent finding: %s: %s" % (i, ", ".join(f["independent"]["dropped"])))


def sample(after: dict, ppt: dict) -> None:
    head = ["Pack", "Sampled", "Native", "LibreOffice (%)"] + (["PowerPoint (%)"] if ppt else []) + \
        ["Kept as pictures because"]
    print("| " + " | ".join(head) + " |")
    print("|" + "---|" * len(head))
    groups: dict[str, list[str]] = {}
    for i in after:
        groups.setdefault(i.split("/")[0], []).append(i)
    for g, ids in sorted(groups.items(), key=lambda kv: (-len(kv[1]), kv[0])):
        choice = {i: choose(after[i]["converter"]) for i in ids}
        native = [i for i in ids if choice[i].mode == "shapes"]
        reasons: dict[str, int] = {}
        for i in ids:
            if choice[i].mode == "picture":
                key = why_picture(choice[i].reason)
                reasons[key] = reasons.get(key, 0) + 1
        why = ", ".join("%d %s" % (n, k) for k, n in sorted(reasons.items(), key=lambda kv: (-kv[1], kv[0])))
        cells = [g, str(len(ids)), str(len(native)), three([graphics(after[i]) for i in native])]
        if ppt:
            cells.append(three([graphics(ppt[i]) for i in native if i in ppt]))
        print("| " + " | ".join(cells + [why]) + " |")
    over = sorted(objects(after[i]) for i in after if objects(after[i]) > 400)
    print()
    print("%d files; over 400 objects: %s" % (len(after), ", ".join(count(n) for n in over) or "none"))


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("table", choices=("testset", "sample"))
    ap.add_argument("--before", help="the unpatched run (testset only)")
    ap.add_argument("--after", required=True)
    ap.add_argument("--powerpoint", nargs="*", default=[], help="run folders scored from PowerPoint's PDF")
    a = ap.parse_args(argv)
    ppt = load(*a.powerpoint) if a.powerpoint else {}
    if a.table == "testset":
        if not a.before:
            ap.error("testset needs --before")
        testset(load(a.before), load(a.after), ppt)
    else:
        sample(load(a.after), ppt)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
