"""Writes svg/tests/choose_vectors.json: reports and what svg/choose.py decides for each.

    python svg/tests/make_choose_vectors.py

The Rust port of the rule (crates/svgshape/src/choose.rs) is held to the same file, so the harness and the plugin
give one answer. test_choose.py fails when the file no longer matches choose.py.
"""
import json
from pathlib import Path

from svg.choose import SHAPE_CAP, SMALL_APPROX, choose

SMALL = sorted(SMALL_APPROX)[0]
CASES = [
    ({"stats": {"shapes": 11, "groups": 1}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 1}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 66, "text boxes": 29, "pictures": 1, "groups": 12}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 1, "text boxes": 1, "pictures": 2}}, "shapes", SHAPE_CAP),
    ({"stats": {"text boxes": 3}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 200}, "warn": {"mask dropped": 1, "clip-path dropped (text in a clip path)": 276}}, "shapes",
     SHAPE_CAP),
    ({"stats": {"shapes": 5}, "warn": {"a": 1, "b": 1, "c": 1, "d": 1, "e": 1}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 5}, "warn": {"b": 2, "a": 2, "c": 7}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 5}, "warn": {"gone": 0}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 5}, "approx": {"some future shortcut": 1}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 5}, "approx": {"pattern fill: solid fallback": 2, SMALL: 4}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 5}, "approx": {SMALL: 1}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 5}, "approx": {SMALL: 2}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 5}, "warn": {"mask dropped": 1}, "approx": {"blur filter -> soft edge": 1}}, "shapes",
     SHAPE_CAP),
    ({"stats": {}}, "shapes", SHAPE_CAP),
    ({"stats": {"groups": 3}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": SHAPE_CAP}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": SHAPE_CAP + 1}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 1523, "text boxes": 24}}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 30}}, "shapes", 20),
    ({"stats": {"shapes": 1234567}}, "shapes", 1000000),
    ({"stats": {"shapes": 3}, "error": "not readable XML (unexpected end)\nsecond line"}, "shapes", SHAPE_CAP),
    ({"stats": {}, "error": "x" * 200}, "shapes", SHAPE_CAP),
    # Where Python cuts a line or strips and Rust's lines() and trim() would not.
    ({"stats": {"shapes": 3}, "error": "first\rsecond"}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 3}, "error": "a\x0bb\x0cc"}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 3}, "error": "\x1f\x1c sep\x1dmore\x1e"}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 3}, "error": "next line\x85after"}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 3}, "error": "line\u2028sep\u2029para"}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 3}, "error": " \t\n "}, "shapes", SHAPE_CAP),
    # An empty message is no error in Python: the rule goes on.
    ({"stats": {"shapes": 3}, "error": ""}, "shapes", SHAPE_CAP),
    ({"stats": {"shapes": 3}}, "picture", SHAPE_CAP),
    ({"stats": {"shapes": 3}, "warn": {"mask dropped": 1}}, "picture", SHAPE_CAP),
]


def vectors():
    out = []
    for report, prefer, cap in CASES:
        full = {"stats": report.get("stats", {}), "warn": report.get("warn", {}), "approx": report.get("approx", {})}
        if "error" in report:
            full["error"] = report["error"]
        c = choose(full, prefer=prefer, cap=cap)
        out.append({"report": full, "prefer": prefer, "cap": cap,
                    "expect": {"mode": c.mode, "reason": c.reason, "objects": c.objects, "lost": list(c.lost)}})
    return {"v": 1, "about": "What svg/choose.py decides for each report; crates/svgshape's choose must agree exactly.",
            "cases": out}


def text():
    return json.dumps(vectors(), indent=1, ensure_ascii=False, sort_keys=True) + "\n"


if __name__ == "__main__":
    Path(__file__).with_name("choose_vectors.json").write_text(text(), encoding="utf-8")
