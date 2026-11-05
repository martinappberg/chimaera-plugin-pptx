"""The four theme specs and the shared layout geometry.

Every number a designer would tune lives here; build.py only turns it into OOXML.
Units: inches for geometry, points for type, hex RGB for colours. Colour names in
decor/overrides are scheme names after the master's colour map (bg1, tx1, bg2,
tx2, accent1..6), or a literal "#RRGGBB".
"""

SLIDE_W, SLIDE_H = 13.333, 7.5
M = 0.8  # left/right margin
CW = SLIDE_W - 2 * M  # content width, 11.733

# Vertical rhythm shared by every content layout.
TITLE_Y, TITLE_H = 0.55, 1.1
BODY_Y, BODY_BOTTOM = 1.95, 6.55
HEAD_RULE_Y = TITLE_Y + TITLE_H + 0.07  # Folio's rule under the title
COMP_BODY_Y = BODY_Y + 0.8  # Comparison: heading, rule, body
COMP_RULE_Y = COMP_BODY_Y - 0.17
FIG_H = 4.05  # Figure: figure box, then the caption below it
SLDNUM = (SLIDE_W - M - 1.2, 6.88, 1.2, 0.3)
GUTTER = 0.533
HALF = (CW - GUTTER) / 2  # 5.6

TITLE_BOX = (M, TITLE_Y, CW, TITLE_H)

# role -> what the placeholder is for (also written to layouts.json)
PURPOSE = {
    "cover-title": "Deck title: what this deck is about, in a few words",
    "subtitle": "Subtitle, presenter, date",
    "kicker": "Short section label, e.g. 'Part 2' or 'Results'",
    "section-title": "Section title",
    "title": "Headline that states the point, one or two lines",
    "body": "Bullets: the takeaway first, at most one level of sub-bullets",
    "heading": "Column heading, a few words",
    "statement": "One sentence the audience should remember",
    "attribution": "Source, speaker, or a short kicker",
    "number": "The number, with its unit (e.g. '41%', '2.4x', '$1.4M')",
    "label": "What the number means and where it comes from",
    "figure": "Native chart (add_chart) or a picture (add_picture); fills this box",
    "caption": "Numbered caption: 'Figure 1. What it shows; how it was measured.'",
    "notes": "Two to four short notes that explain the figure",
    "closing-title": "Closing line: the ask, the decision, or thanks",
    "closing-body": "Next steps, owner, contact",
}

PROMPT = {
    "cover-title": "Presentation title",
    "subtitle": "Subtitle  ·  presenter  ·  date",
    "kicker": "Section label",
    "section-title": "Section title",
    "title": "Headline that states the point",
    "body": ["The takeaway first", "Supporting detail"],
    "heading": "Column heading",
    "statement": "One sentence the audience should remember.",
    "attribution": "Source or speaker",
    "number": "42%",
    "label": "What the number means and where it comes from",
    "figure": "Chart or picture",
    "caption": "Figure 1. What the figure shows; how it was measured.",
    "notes": ["What to notice", "Why it matters"],
    "closing-title": "The ask, the decision, or thanks",
    "closing-body": "Next steps  ·  owner  ·  contact",
}

# The shared layout set: name, OOXML layout type, sldNum shown, placeholders.
# Placeholder: (idx, ph_type, name, role, (x, y, w, h)).  ph_type None = object
# placeholder (chart, table or picture).  Boxes are identical in every theme.
LAYOUTS = [
    ("Title", "title", False, [
        (0, "ctrTitle", "Title", "cover-title", (M, 1.45, CW, 2.75)),
        (1, "subTitle", "Subtitle", "subtitle", (M, 4.62, 10.6, 1.1)),
    ]),
    ("Section", "secHead", False, [
        (0, "title", "Title", "section-title", (M, 3.6, CW, 2.2)),
        (1, "body", "Kicker", "kicker", (M, 2.65, 10.6, 0.55)),
    ]),
    ("Title and Content", "obj", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, "body", "Body", "body", (M, BODY_Y, CW, BODY_BOTTOM - BODY_Y)),
    ]),
    ("Two Content", "twoObj", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, "body", "Left Body", "body", (M, BODY_Y, HALF, BODY_BOTTOM - BODY_Y)),
        (2, "body", "Right Body", "body", (M + HALF + GUTTER, BODY_Y, HALF, BODY_BOTTOM - BODY_Y)),
    ]),
    ("Comparison", "twoTxTwoObj", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, "body", "Left Heading", "heading", (M, BODY_Y, HALF, 0.55)),
        (2, "body", "Left Body", "body", (M, COMP_BODY_Y, HALF, BODY_BOTTOM - COMP_BODY_Y)),
        (3, "body", "Right Heading", "heading", (M + HALF + GUTTER, BODY_Y, HALF, 0.55)),
        (4, "body", "Right Body", "body", (M + HALF + GUTTER, COMP_BODY_Y, HALF, BODY_BOTTOM - COMP_BODY_Y)),
    ]),
    ("Title Only", "titleOnly", True, [
        (0, "title", "Title", "title", TITLE_BOX),
    ]),
    ("Statement", "cust", False, [
        (0, "title", "Statement", "statement", (1.67, 0.65, 10.0, 3.35)),
        (1, "body", "Attribution", "attribution", (1.67, 4.42, 10.0, 0.8)),
    ]),
    ("Big Number", "cust", True, [
        (0, "title", "Number", "number", (M, 0.9, CW, 3.0)),
        (1, "body", "Label", "label", (M, 4.3, 8.4, 1.6)),
    ]),
    ("Figure", "cust", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, None, "Figure", "figure", (M, BODY_Y, CW, FIG_H)),
        (2, "body", "Caption", "caption", (M, BODY_Y + FIG_H + 0.13, CW, 0.5)),
    ]),
    ("Figure and Notes", "cust", True, [
        (0, "title", "Title", "title", TITLE_BOX),
        (1, None, "Figure", "figure", (M, BODY_Y, 7.1, BODY_BOTTOM - BODY_Y)),
        (2, "body", "Notes", "notes", (M + 7.1 + 0.5, BODY_Y, CW - 7.6, BODY_BOTTOM - BODY_Y)),
    ]),
    ("Closing", "cust", False, [
        (0, "title", "Title", "closing-title", (M, 1.45, CW, 2.75)),
        (1, "body", "Body", "closing-body", (M, 4.62, 10.6, 1.5)),
    ]),
]

# Small reusable decor pieces (inches).  ("rect", x, y, w, h, colour)
# A rule of height in points: ("rule", x, y, w, pt, colour).
COVER_BAR = ("rect", M, 4.4, 0.9, 0.075, "accent1")
SECTION_BAR = ("rect", M, 3.36, 0.6, 0.06, "accent1")
CLOSING_BAR = ("rect", M, 4.4, 0.9, 0.075, "accent1")
STATEMENT_BAR = ("rect", (SLIDE_W - 0.6) / 2, 4.22, 0.6, 0.05, "accent1")
NUMBER_BAR = ("rect", M, 4.08, 0.9, 0.075, "accent1")
TITLE_TICK = ("rect", M, 0.34, 0.45, 0.06, "accent1")

THEMES = {
    "clarity": {
        "label": "Clarity",
        "for": "Updates, proposals",
        "look": "White, one cobalt accent, generous margins",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "111827", "lt1": "FFFFFF", "dk2": "414B5A", "lt2": "F1F4F8",
            "accents": ["1F4FD1", "D9480F", "0E8C7F", "9B3FB5", "5B6577", "C2185B"],
            "hlink": "1F4FD1", "folHlink": "7A3FB5",
        },
        "rule": "D3D9E2",
        "type": {
            "title": {"sz": 30, "b": True, "spc": -40},
            "cover-title": {"sz": 50, "b": True, "spc": -80},
            "section-title": {"sz": 46, "b": True, "spc": -60},
            "statement": {"sz": 38, "b": True, "spc": -40},
            "number": {"sz": 132, "b": True, "spc": -150},
            "closing-title": {"sz": 46, "b": True, "spc": -60},
            "body": 20, "body2": 18, "kicker_b": True,
        },
        "bullets": ("•", "–"),
        "decor": {
            "Title": [COVER_BAR],
            "Section": [("rect", M, 3.36, 0.6, 0.06, "bg1")],
            "Title and Content": [TITLE_TICK],
            "Two Content": [TITLE_TICK],
            "Comparison": [TITLE_TICK, ("rule", M, COMP_RULE_Y, HALF, 1.0, "#D3D9E2"),
                           ("rule", M + HALF + GUTTER, COMP_RULE_Y, HALF, 1.0, "#D3D9E2")],
            "Title Only": [TITLE_TICK],
            "Statement": [STATEMENT_BAR],
            "Big Number": [NUMBER_BAR],
            "Figure": [TITLE_TICK],
            "Figure and Notes": [TITLE_TICK],
            "Closing": [CLOSING_BAR],
        },
        # Section: a full cobalt slide, white type.
        "overrides": {"Section": {"bg": "accent1", "text": {"section-title": "bg1", "kicker": "bg1"}}},
    },
    "ink": {
        "label": "Ink",
        "for": "Talks, keynotes",
        "look": "Near-black, warm white type, one amber accent",
        "fonts": {"major": "Arial", "minor": "Arial"},
        "dark": True,
        # Dark theme: the master maps bg1->dk1, tx1->lt1 (as PowerPoint's dark themes do).
        "colors": {
            "dk1": "121316", "lt1": "F4EFE6", "dk2": "1D1E22", "lt2": "C9C2B6",
            "accents": ["F5A524", "5AA9F0", "7ED9B6", "E0508A", "B9A2FF", "A8A29A"],
            "hlink": "F5A524", "folHlink": "B9A2FF",
        },
        "rule": "3A3B40",
        "type": {
            "title": {"sz": 32, "b": True, "spc": -40},
            "cover-title": {"sz": 60, "b": True, "spc": -120},
            "section-title": {"sz": 54, "b": True, "spc": -100},
            "statement": {"sz": 44, "b": True, "spc": -60},
            "number": {"sz": 150, "b": True, "spc": -200},
            "closing-title": {"sz": 54, "b": True, "spc": -100},
            "body": 22, "body2": 18, "kicker_b": True,
        },
        "bullets": ("•", "–"),
        "decor": {
            "Title": [COVER_BAR],
            "Section": [SECTION_BAR],
            "Statement": [STATEMENT_BAR],
            "Big Number": [],
            "Comparison": [("rule", M, COMP_RULE_Y, HALF, 1.0, "#3A3B40"),
                           ("rule", M + HALF + GUTTER, COMP_RULE_Y, HALF, 1.0, "#3A3B40")],
            "Closing": [("rect", M, 4.4, 0.9, 0.075, "bg1")],
        },
        # Closing: a full amber slide with near-black type.
        "overrides": {
            "Closing": {"bg": "accent1", "text": {"closing-title": "bg1", "closing-body": "bg1"}},
            "Section": {"text": {"kicker": "accent1"}},
        },
    },
    "folio": {
        "label": "Folio",
        "for": "Narrative, reviews",
        "look": "Warm paper, serif headlines, thin rules",
        "fonts": {"major": "Georgia", "minor": "Arial"},
        "dark": False,
        "colors": {
            "dk1": "1F1B16", "lt1": "FAF7F0", "dk2": "4A443C", "lt2": "F0EADE",
            "accents": ["9E3A26", "2A5D8F", "B07714", "4E7D52", "7A4A86", "8A8178"],
            "hlink": "9E3A26", "folHlink": "7A4A86",
        },
        "rule": "1F1B16",
        "type": {
            "title": {"sz": 32, "spc": -20},
            "cover-title": {"sz": 54, "spc": -60},
            "section-title": {"sz": 48, "spc": -40},
            "statement": {"sz": 40, "i": True, "spc": -20},
            "number": {"sz": 140, "spc": -200},
            "closing-title": {"sz": 48, "spc": -40},
            "body": 20, "body2": 18, "kicker_b": False,
            "sldnum_font": "major", "title_anchor": "b",
        },
        "bullets": ("–", "•"),
        "decor": {
            "Title": [("rule", M, 4.43, CW, 0.75, "tx1")],
            "Section": [("rule", M, 3.38, CW, 0.75, "tx1")],
            "Title and Content": [("rule", M, HEAD_RULE_Y, CW, 0.75, "tx1")],
            "Two Content": [("rule", M, HEAD_RULE_Y, CW, 0.75, "tx1")],
            "Comparison": [("rule", M, HEAD_RULE_Y, CW, 0.75, "tx1"),
                           ("rule", M, COMP_RULE_Y, HALF, 0.5, "#B9B0A2"),
                           ("rule", M + HALF + GUTTER, COMP_RULE_Y, HALF, 0.5, "#B9B0A2")],
            "Title Only": [("rule", M, HEAD_RULE_Y, CW, 0.75, "tx1")],
            "Statement": [("rule", (SLIDE_W - 1.2) / 2, 4.22, 1.2, 0.75, "accent1")],
            "Big Number": [("rule", M, 4.1, CW, 0.75, "tx1")],
            "Figure": [("rule", M, HEAD_RULE_Y, CW, 0.75, "tx1")],
            "Figure and Notes": [("rule", M, HEAD_RULE_Y, CW, 0.75, "tx1")],
            "Closing": [("rule", M, 4.43, CW, 0.75, "tx1")],
        },
        "overrides": {"Section": {"text": {"kicker": "accent1"}}},
    },
    "lab": {
        "label": "Lab",
        "for": "Research talks, lab meetings",
        "look": "Light grey, figure-first layouts, numbered captions",
        "fonts": {"major": "Calibri", "minor": "Calibri"},
        "dark": False,
        "colors": {
            # lt1 is the light-grey page; lt2 is the white figure panel.
            "dk1": "101828", "lt1": "F3F4F6", "dk2": "3B4554", "lt2": "FFFFFF",
            "accents": ["0B6FB0", "D55E00", "0A8F6A", "A8428A", "9A7A00", "4A5260"],
            "hlink": "0B6FB0", "folHlink": "A8428A",
        },
        "rule": "D5D9E0",
        "type": {
            "title": {"sz": 32, "b": True},
            "cover-title": {"sz": 52, "b": True, "spc": -40},
            "section-title": {"sz": 48, "b": True, "spc": -20},
            "statement": {"sz": 40, "b": True},
            "number": {"sz": 140, "b": True, "spc": -100},
            "closing-title": {"sz": 48, "b": True, "spc": -20},
            "body": 22, "body2": 18, "kicker_b": True,
        },
        "bullets": ("•", "–"),
        "decor": {
            "Title": [("rect", 0, 0, 0.22, SLIDE_H, "accent1"), COVER_BAR],
            "Section": [SECTION_BAR],
            "Title and Content": [("rule", M, 6.72, CW, 0.75, "#D5D9E0")],
            "Two Content": [("rule", M, 6.72, CW, 0.75, "#D5D9E0")],
            "Comparison": [("rule", M, 6.72, CW, 0.75, "#D5D9E0"),
                           ("rule", M, COMP_RULE_Y, HALF, 1.0, "#C7CCD4"),
                           ("rule", M + HALF + GUTTER, COMP_RULE_Y, HALF, 1.0, "#C7CCD4")],
            "Title Only": [("rule", M, 6.72, CW, 0.75, "#D5D9E0")],
            "Statement": [STATEMENT_BAR],
            "Big Number": [NUMBER_BAR, ("rule", M, 6.72, CW, 0.75, "#D5D9E0")],
            # The white figure panel sits exactly under the figure placeholder.
            "Figure": [("panel", M, BODY_Y, CW, FIG_H, "bg2")],
            "Figure and Notes": [("panel", M, BODY_Y, 7.1, BODY_BOTTOM - BODY_Y, "bg2")],
            "Closing": [("rect", 0, 0, 0.22, SLIDE_H, "accent1"), CLOSING_BAR],
        },
        "overrides": {"Section": {"bg": "tx1", "text": {"section-title": "bg1", "kicker": "bg1"}}},
    },
}
