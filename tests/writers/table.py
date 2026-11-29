#!/usr/bin/env python3
"""The tables of a several-writers run (tests/writers/README.md).

    table.py tests/evals/runs/<label>        markdown on stdout

Per N and round: calls, what deck_edit answered (written, queued, refused by
the refusal's first line), how many tries a writer needed when it was
refused, burst times, and the integrity checks. Then the numbers for the
"keeps changing" refusal, the size of the "Changed since your last look"
block on write answers, and whether the daemon runs calls at the same time.
Standard library only.
"""
from __future__ import annotations

import json
import re
import statistics
import sys
from collections import Counter, defaultdict
from pathlib import Path


def norm(first: str) -> str:
    t = re.sub(r"a3e-[\w.-]+?\.pptx|r\d\.pptx", "<deck>", first)
    t = re.sub(r"\d+", "N", t)
    return t[:110]


def pct(xs, q):
    if not xs:
        return 0
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(round(q * (len(xs) - 1))))]


def main() -> int:
    runs = Path(sys.argv[1])
    ns = sorted((p for p in runs.glob("n*") if p.is_dir() and re.fullmatch(r"n\d+", p.name)), key=lambda p: int(p.name[1:]))
    out = []
    agg = {}
    for nd in ns:
        n = int(nd.name[1:])
        calls = [json.loads(l) for l in (nd / "calls.jsonl").read_text().splitlines()] if (nd / "calls.jsonl").exists() else []
        rounds = json.loads((nd / "rounds.json").read_text()) if (nd / "rounds.json").exists() else []
        out.append(f"\n### N = {n}\n")
        out.append("| round | calls | deck_edit | written | queued | refused (by first line) | writes refused at least once: tries until it landed | never landed | burst wall ms (median, max) | integrity (file) | plugin check_deck / deck_read |")
        out.append("|---|---|---|---|---|---|---|---|---|---|---|")
        for r in rounds:
            name = r["round"]
            if r.get("skipped"):
                out.append(f"| {name} | skipped: {r['skipped']} |||||||||| ")
                continue
            rc = [c for c in calls if c["round"] == name]
            edits = [c for c in rc if c["tool"] == "deck_edit"]
            st = Counter(c["status"] for c in edits)
            refused = Counter(("not applied: " if c["status"] == "not applied" else "") + norm(c["first"] if c["status"] == "refused" else next((l for l in c.get("lines", []) if l), c["first"])) for c in edits if c["status"] in ("refused", "not applied"))
            ref_s = "<br>".join(f"{v}× {k}" for k, v in refused.most_common()) or "0"
            writes = r["writes"]
            hit = [w for w in writes if w["tries"] > 1 or w["status"] == "refused"]
            tries = Counter(w["tries"] for w in hit if w["status"] in ("written", "queued"))
            never = [w for w in writes if w["status"] not in ("written", "queued")]
            tries_s = ", ".join(f"{k} tries: {v}" for k, v in sorted(tries.items())) or "–"
            walls = [b["first_wall_ms"] for b in r["bursts"]]
            wall_s = f"{int(statistics.median(walls))}, {max(walls)}" if walls else "–"
            ch = r["check"]
            probs = ch.get("structure", []) + ch.get("expect", [])
            integ = "pass" if ch.get("ok") else f"FAIL ({len(probs)}): " + "; ".join(probs[:3]) + (" …" if len(probs) > 3 else "")
            pl = r["plugin"]
            plug = f"{'ERROR' if pl['check_deck_error'] else 'ok'} / {'ERROR' if pl['deck_read_error'] else 'ok'}"
            out.append(f"| {name} | {len(rc)} | {len(edits)} | {st['written']} | {st['queued']} | {ref_s} | {tries_s} | {len(never)} | {wall_s} | {integ} | {plug} |")
        # (a) keeps changing, (b) the change block, concurrency.
        paced = [c for c in calls if c["tool"] == "deck_edit" and c["round"] not in ("r0",) and c["burst"] not in ("create",)]
        keeps = [c for c in paced if "the file keeps changing" in c["first"]]
        rate = [c for c in calls if c["tool"] == "deck_edit" and "too many package writes" in c["first"]]
        asked = [c for c in calls if c["tool"] == "deck_edit" and c.get("asked_to_read") and "keeps changing" not in c["first"]]
        all_writes = [w for r in rounds if not r.get("skipped") for w in r["writes"]]
        kc_writes = [w for w in all_writes if "keeps changing" in w["reasons"]]
        kc_tries = Counter(w["tries"] for w in kc_writes if w["status"] in ("written", "queued"))
        landed_answers = [c for c in calls if c["tool"] == "deck_edit" and c["status"] in ("written", "queued")]
        blocks = [c["changed_lines"] for c in landed_answers]
        with_block = [b for b in blocks if b]
        cut = [c for c in landed_answers if c.get("changed_more")]
        nr = [c for c in calls if c["tool"] == "deck_edit" and c["status"] == "written"]
        nr_yes = sum(1 for c in nr if c["not_rendered_line"])
        bursts = [b for r in rounds if not r.get("skipped") for b in r["bursts"] if b["writers"] > 1]
        # Sum of the writers' first-call times over the burst's wall time:
        # about N when the daemon runs the calls at the same time, about
        # (N + 1) / 2 when it runs them one after another (each waits for those
        # before it), whatever one call costs.
        ratio = [b["first_sum_ms"] / b["first_wall_ms"] for b in bursts if b["first_wall_ms"]]
        gaps = []
        for r in rounds:
            if r.get("skipped"):
                continue
            for b in r["bursts"]:
                ends = sorted(c["t1"] for c in calls if c["round"] == r["round"] and c["burst"] == str(b["burst"]) and c["tool"] == "deck_edit" and c.get("tag", "") == "")
                gaps += [y - x for x, y in zip(ends, ends[1:])]
        agg[n] = dict(
            deck_edit_calls_paced=len(paced), keeps_changing=len(keeps),
            keeps_changing_rate=round(len(keeps) / len(paced), 3) if paced else 0,
            writes_hit_by_keeps=len(kc_writes), tries_until_landed=dict(sorted(kc_tries.items())),
            never_landed_after_keeps=sum(1 for w in kc_writes if w["status"] not in ("written", "queued")),
            rate_limited_answers=len(rate), asked_to_read_without_keeps=len(asked),
            landed_answers=len(landed_answers), answers_with_change_block=len(with_block),
            change_block_lines_median=statistics.median(with_block) if with_block else 0,
            change_block_lines_p90=pct(with_block, 0.9), change_block_lines_max=max(with_block, default=0),
            change_block_cut_answers=len(cut), answer_chars_max=max((c["chars"] for c in landed_answers), default=0),
            written_with_not_rendered_line=f"{nr_yes} of {len(nr)}",
            bursts=len(bursts), sum_over_wall_median=round(statistics.median(ratio), 2) if ratio else None,
            sum_over_wall_if_serial=round((n + 1) / 2, 2), sum_over_wall_if_concurrent=n,
            end_to_end_gap_ms_median=statistics.median(gaps) if gaps else None,
            end_to_end_gap_ms_zero_or_one=sum(1 for g in gaps if g <= 1), end_to_end_gaps=len(gaps),
        )
    out.append("\n### Across rounds\n")
    keys = list(next(iter(agg.values())).keys()) if agg else []
    out.append("| | " + " | ".join(f"N = {n}" for n in agg) + " |")
    out.append("|---|" + "---|" * len(agg))
    for k in keys:
        out.append(f"| {k} | " + " | ".join(str(agg[n][k]) for n in agg) + " |")
    print("\n".join(out))
    (runs / "table.json").write_text(json.dumps(agg, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
