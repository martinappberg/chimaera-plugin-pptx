"""Native shapes or an SVG picture: the rule, as a pure function of a converter report.

    from svg.choose import choose
    c = choose({"stats": {"shapes": 37, "text boxes": 5}, "warn": {}, "approx": {}})
    c.mode     # "shapes" or "picture"
    c.reason   # one line an agent reads

A report is what the converter's `build_slide` returns for one SVG, as three mappings of name to count:
`stats` (what it made: 'shapes', 'text boxes', 'pictures', 'groups', ...), `warn` (what it dropped) and
`approx` (what it approximated). `svg/measure.py` writes the same three under the same keys.

Native shapes are chosen only when nothing visible is lost and the figure stays editable:
  1. the converter dropped nothing (`warn` is empty),
  2. none of its approximations is one that changes the look (`is_visible`),
  3. it made something, and no more objects than `SHAPE_CAP`.
Otherwise the SVG is kept as a picture (`asvg:svgBlip` beside a PNG fallback), which is exact.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from typing import Mapping

# Objects on one slide past which PowerPoint is slow to select, move and animate, and an agent's shape list
# stops being readable. Measured on the test set (docs/svg-to-shapes.md): icons make 2 to 40 objects, flat
# schematics 60 to 300, plots 60 to 250 unless they draw every point (a 1,500 point scatter is 1,500 shapes).
SHAPE_CAP = 400

# Approximations that change what a person sees. Every other `approx` key is a small one (a corner radius,
# opacity pushed from a group to its children, a dash offset) and does not stop native shapes. The first group
# is the pinned upstream converter's wording, the second what third_party/schematic-figure-patches adds.
VISIBLE_APPROX = frozenset({
    "gradientTransform ignored",
    "pattern fill: solid fallback",
    "tspan dx ignored",
    "multi-line text with different x: first x used",
    "sheared or mirrored text drawn unsheared",
    "textPath -> straight text along the chord",
    "text halo (paint-order stroke) dropped",
    "marker -> triangle line end",      # every marker as one fixed arrowhead: a T-bar or a dot reads as an arrow

    "radial gradient: elliptical, drawn as a circle of the same area",
    "radial gradient: focal point away from the centre, drawn from the focus",
    "radial gradient: centre outside the shape, moved to its edge",
    "radial gradient: focal radius ignored",
    "paint-order stroke on a shape: stroke drawn over the fill",
    "text: gradient fill drawn in its middle colour",
    "text: gradient stroke drawn in solid colour",
    "text: chunks on one baseline at different x drawn as lines",
    "text: textLength ignored (natural width used)",
    "text: overline dropped",
})
# Keys that carry a value after a fixed start ("text: dominant-baseline hanging ignored").
VISIBLE_APPROX_PREFIXES = ("text: dominant-baseline ", "text: per-glyph ")


def is_visible(key: str) -> bool:
    """Whether one of the converter's approximations changes what a person sees."""
    return key in VISIBLE_APPROX or key.startswith(VISIBLE_APPROX_PREFIXES)


# Counted towards the cap: each is one object a person selects in PowerPoint.
_OBJECT_KEYS = ("shapes", "text boxes", "pictures")


@dataclass(frozen=True)
class Choice:
    mode: str                      # "shapes" | "picture"
    reason: str                    # one line, for the agent
    objects: int = 0               # shapes + text boxes + pictures the converter made
    lost: tuple[str, ...] = field(default_factory=tuple)   # what stopped native shapes, most frequent first


def _counts(report: Mapping, key: str) -> dict[str, int]:
    """A report's counter as plain positive ints; a missing or malformed one counts as empty."""
    raw = report.get(key) if isinstance(report, Mapping) else None
    if not isinstance(raw, Mapping):
        return {}
    out = {}
    for name, n in raw.items():
        if isinstance(n, bool) or not isinstance(n, (int, float)):
            continue
        if n > 0:
            out[str(name)] = int(n)
    return out


def _listed(items: dict[str, int], limit: int = 3) -> tuple[str, tuple[str, ...]]:
    """'a x3, b, and 2 more': most frequent first, then by name so the line is stable."""
    order = sorted(items.items(), key=lambda kv: (-kv[1], kv[0]))
    names = tuple("%s x%d" % (k, v) if v > 1 else k for k, v in order)
    shown = ", ".join(names[:limit])
    if len(names) > limit:
        shown += ", and %d more" % (len(names) - limit)
    return shown, names


def _n(count: int, noun: str) -> str:
    plural = noun if count == 1 else noun + ("es" if noun.endswith("x") else "s")
    return "{:,} {}".format(count, plural)


def choose(report: Mapping, *, prefer: str = "shapes", cap: int = SHAPE_CAP) -> Choice:
    """Decide how one SVG goes onto a slide.

    `prefer="picture"` is the caller asking for a picture (plots default to it): the answer is a picture and
    says so. `prefer="shapes"` asks for native shapes and gets them only when the rule above holds; asking
    never forces a lossy conversion.
    """
    if prefer not in ("shapes", "picture"):
        raise ValueError("prefer is 'shapes' or 'picture', not %r" % (prefer,))
    if cap < 1:
        raise ValueError("cap must be at least 1")
    stats, warn, approx = (_counts(report, k) for k in ("stats", "warn", "approx"))
    objects = sum(stats.get(k, 0) for k in _OBJECT_KEYS)

    if prefer == "picture":
        return Choice("picture", "picture: asked for (exact look, vector in PowerPoint, PNG fallback elsewhere)",
                      objects)
    if warn:
        shown, names = _listed(warn)
        return Choice("picture", "picture: native shapes would drop %s" % shown, objects, names)
    visible = {k: v for k, v in approx.items() if is_visible(k)}
    if visible:
        shown, names = _listed(visible)
        return Choice("picture", "picture: native shapes would draw it differently (%s)" % shown, objects, names)
    if objects == 0:
        return Choice("picture", "picture: the converter found nothing it can draw as shapes", 0,
                      ("nothing drawn",))
    if objects > cap:
        return Choice("picture",
                      "picture: {:,} objects is over the {:,} a slide stays easy to edit with".format(objects, cap),
                      objects, ("over the cap",))
    parts = [_n(stats.get("shapes", 0), "shape")]
    if stats.get("text boxes"):
        parts.append(_n(stats["text boxes"], "live text box"))
    if stats.get("pictures"):
        parts.append(_n(stats["pictures"], "picture"))
    minor = sum(approx.values())
    tail = "nothing dropped" if not minor else "nothing dropped, %s" % _n(minor, "small approximation")
    return Choice("shapes", "shapes: %s, %s" % (", ".join(parts), tail), objects)
