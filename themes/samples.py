"""Sample decks: one slide per layout, a short coherent story per theme.

Built with the skill's own deck.py, so the samples also exercise the helper.
"""

from __future__ import annotations

from pptx.dml.color import RGBColor
from pptx.enum.dml import MSO_THEME_COLOR
from pptx.enum.shapes import MSO_SHAPE
from pptx.enum.text import MSO_ANCHOR
from pptx.util import Inches, Pt

from deck import add, add_chart, open_theme
from specs import CW, M, THEMES

PCT = '0"%"'


def steps(slide, key, items, y=2.55):
    """A simple timeline on a Title Only slide: theme colours, theme fonts."""
    spec = THEMES[key]
    n = len(items)
    col = CW / n
    rule = slide.shapes.add_shape(MSO_SHAPE.RECTANGLE, Inches(M), Inches(y + 0.82), Inches(CW), Pt(1))
    rule.fill.solid()
    rule.fill.fore_color.rgb = RGBColor.from_string(spec["rule"])
    rule.line.fill.background()
    for i, (when, what, detail) in enumerate(items):
        x = M + i * col
        dot = slide.shapes.add_shape(MSO_SHAPE.OVAL, Inches(x), Inches(y + 0.82 - 0.09), Inches(0.18), Inches(0.18))
        dot.fill.solid()
        dot.fill.fore_color.theme_color = MSO_THEME_COLOR.ACCENT_1
        dot.line.fill.background()
        for top, h, text, size, bold, colour in (
            (y, 0.5, when, 16, True, MSO_THEME_COLOR.ACCENT_1),
            (y + 1.2, 0.9, what, 22, True, MSO_THEME_COLOR.TEXT_1),
            (y + 2.0, 1.4, detail, 18, False, MSO_THEME_COLOR.TEXT_2),
        ):
            tb = slide.shapes.add_textbox(Inches(x), Inches(top), Inches(col - 0.4), Inches(h))
            tf = tb.text_frame
            tf.word_wrap = True
            tf.margin_left = tf.margin_right = tf.margin_top = tf.margin_bottom = 0
            tf.vertical_anchor = MSO_ANCHOR.BOTTOM if top == y else MSO_ANCHOR.TOP
            run = tf.paragraphs[0].add_run()
            run.text = text
            run.font.size, run.font.bold = Pt(size), bold
            run.font.color.theme_color = colour


def caption(slide, idx, label, text):
    """'Figure 1.' in bold, then the caption: Lab's numbered captions."""
    for ph in slide.placeholders:
        if ph.placeholder_format.idx == idx:
            p = ph.text_frame.paragraphs[0]
            p.text = ""
            r = p.add_run()
            r.text, r.font.bold = label + " ", True
            p.add_run().text = text


def clarity(prs):
    add(prs, "Title", title="Checkout, simplified",
        p1="Q3 results and a proposal for Q4  ·  Payments team  ·  4 November 2026")
    add(prs, "Section", title="What changed in Q3", p1="Part 1")
    add(prs, "Title and Content", title="The redesign lifted checkout conversion by four points", p1=[
        "Median time to pay fell from 94 to 51 seconds",
        "Drop-off at the address step halved once autofill shipped",
        "Payment-error tickets fell 38% quarter on quarter",
        ("Mobile gained most: +6.1 points, against +2.2 on desktop", 1)])
    add(prs, "Two Content", title="Two constraints now cap further gains",
        p1=["Three payment providers", ("Each needs its own retry and fraud logic", 1),
            ("Provider outages touched 1 in 40 checkouts in August", 1)],
        p2=["A legacy tax service", ("Adds 900 ms to every price quote", 1),
            ("Blocks launch in two new markets", 1)])
    add(prs, "Comparison", title="One provider costs less and fails less",
        p1="Keep three providers",
        p2=["€2.1M a year in fees and upkeep", "Three integrations to test on every release",
            "Failover exists but is rarely exercised"],
        p3="Move to one provider",
        p4=["€0.7M a year after the volume discount", "One integration, one fraud model",
            "99.99% uptime in contract, tested monthly"])
    s = add(prs, "Title Only", title="The migration takes four steps over two quarters")
    steps(s, "clarity", [("Nov", "Sign", "Contract and sandbox access"),
                         ("Dec", "Shadow", "Mirror 5% of traffic, compare outcomes"),
                         ("Jan – Feb", "Ramp", "Market by market, smallest first"),
                         ("Mar", "Retire", "Switch off the old providers")])
    add(prs, "Statement", title="Move all checkout traffic to a single provider by March.",
        p1="Recommendation to the steering group")
    add(prs, "Big Number", title="€1.4M",
        p1="saved every year with one provider contract, net of the one-off migration cost")
    s = add(prs, "Figure", title="Conversion climbed every month after the June launch",
            p2="Checkout conversion by device, January to September 2026. The redesign shipped on 3 June.")
    months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep"]
    ch = add_chart(s, 1, "line", months, {
        "Mobile": [38.2, 38.0, 38.6, 38.4, 38.9, 41.5, 43.0, 44.1, 44.5],
        "Desktop": [52.1, 52.4, 51.9, 52.3, 52.6, 53.4, 54.0, 54.3, 54.5]}, number_format=PCT)
    ch.value_axis.minimum_scale, ch.value_axis.maximum_scale = 30, 60
    s = add(prs, "Figure and Notes", title="Mobile drop-off fell at every step",
            p2=["Address autofill removed the largest drop", "Wallet payments cut card-entry errors",
                "The review step barely moved: next to fix"])
    add_chart(s, 1, "column", ["Cart", "Address", "Payment", "Review"],
              {"Before": [18, 24, 15, 6], "After": [14, 11, 9, 5]}, number_format=PCT, labels=True)
    add(prs, "Closing", title="Decision needed by 20 November",
        p1="Approve the single-provider migration\nOwner: Payments team  ·  Questions: #payments-q4")


def ink(prs):
    add(prs, "Title", title="Offline first", p1="Building apps that work on the train  ·  DevDays 2026 keynote")
    add(prs, "Section", title="The network is not a given", p1="01")
    add(prs, "Title and Content", title="Most apps fail the moment the signal drops", p1=[
        "A spinner is a promise the app cannot keep",
        "People read it as “this app is broken”, not “my train is in a tunnel”",
        "Silent retries hide the problem until the battery runs out"])
    add(prs, "Two Content", title="Local-first moves where the truth lives",
        p1=["Cloud-first", ("The server owns every write", 1), ("The app waits on each request", 1)],
        p2=["Local-first", ("The device owns its data", 1), ("Sync runs in the background", 1)])
    add(prs, "Comparison", title="Every sync engine trades simplicity for control",
        p1="Last write wins", p2=["Easy to build and to reason about", "Silently drops concurrent edits"],
        p3="CRDTs", p4=["Merges every edit without conflicts", "Larger documents, harder debugging"])
    s = add(prs, "Title Only", title="Three steps to an offline-ready screen")
    steps(s, "ink", [("Step 1", "Cache reads", "Render from local data first, refresh after"),
                     ("Step 2", "Queue writes", "Persist intent locally, send when online"),
                     ("Step 3", "Merge on reconnect", "Resolve conflicts with a rule users can predict")])
    add(prs, "Statement", title="Treat the network as an optimisation, not a dependency.",
        p1="The one idea to take home")
    add(prs, "Big Number", title="73%",
        p1="of mobile sessions on our app saw at least one failed request last month")
    s = add(prs, "Figure", title="Local-first screens open ten times faster",
            p2="Time to interactive in milliseconds, 1.2 million sessions, October 2026.")
    add_chart(s, 1, "bar", ["Median", "90th percentile", "99th percentile"],
              {"Local-first": [45, 120, 610], "Cloud-first": [420, 1900, 6800]}, number_format="#,##0", labels=True)
    s = add(prs, "Figure and Notes", title="Failed requests cluster on the commute",
            p2=["Peaks at 08:00 and 18:00 follow the train timetable", "Weekends show no peaks",
                "Design for the commute, not the desk"])
    add_chart(s, 1, "column", ["06", "08", "10", "12", "14", "16", "18", "20"],
              {"Failed requests": [3.1, 9.4, 4.2, 3.0, 2.8, 4.1, 8.7, 3.6]}, number_format='0"%"')
    add(prs, "Closing", title="Make one screen work offline",
        p1="Slides and code: devdays.example/offline  ·  Questions welcome")


def folio(prs):
    add(prs, "Title", title="A year in the reading room",
        p1="Annual review 2026  ·  Northside Library community programme")
    add(prs, "Section", title="Who came, and why", p1="Chapter one")
    add(prs, "Title and Content", title="Visits grew by half, and most newcomers came back", p1=[
        "41,200 visits, up from 27,300 in 2025",
        "Six in ten first-time visitors returned within a month",
        "Evening hours drew a younger crowd than we had planned for"])
    add(prs, "Two Content", title="Two programmes carried the year",
        p1=["Homework club", ("Four evenings a week, 60 pupils on average", 1),
            ("Run by twelve volunteer tutors", 1)],
        p2=["Saturday book circle", ("Grew from one group to five", 1), ("Now reading in three languages", 1)])
    add(prs, "Comparison", title="Longer evening hours paid for themselves",
        p1="Before: closing at 17:00", p2=["85 visits a day on average", "Study rooms empty after school"],
        p3="After: closing at 20:00", p4=["140 visits a day on average", "Study rooms booked four nights a week"])
    s = add(prs, "Title Only", title="The year at a glance")
    steps(s, "folio", [("Winter", "Evening hours", "Open until 20:00 on weekdays"),
                       ("Spring", "Homework club", "Twelve volunteer tutors"),
                       ("Summer", "Book circles", "From one group to five"),
                       ("Autumn", "A new room", "Refurbished with the city grant")])
    add(prs, "Statement", title="“I came for the Wi-Fi and stayed for the book circle.”",
        p1="Visitor survey, October 2026")
    add(prs, "Big Number", title="41,200", p1="visits in 2026, the busiest year on record")
    s = add(prs, "Figure", title="Every quarter beat the one before",
            p2="Visits per quarter, 2025 and 2026, from the door counter.")
    add_chart(s, 1, "column", ["Q1", "Q2", "Q3", "Q4"],
              {"2025": [6100, 6600, 7000, 7600], "2026": [8200, 9600, 11100, 12300]}, number_format="#,##0")
    s = add(prs, "Figure and Notes", title="Evenings and Saturdays are now the busiest hours",
            p2=["Weekday evenings: a third of all visits", "Saturdays doubled with the book circles",
                "Mornings held steady"])
    add_chart(s, 1, "bar", ["Weekday mornings", "Weekday afternoons", "Weekday evenings", "Saturdays"],
              {"Share of visits": [18, 26, 33, 23]}, number_format=PCT, labels=True)
    add(prs, "Closing", title="Next year: open on Sundays",
        p1="Proposal to the library board, January 2027")


def lab(prs):
    add(prs, "Title", title="Night temperature sets flowering time",
        p1="Lab meeting  ·  Plant Development Group  ·  4 November 2026")
    add(prs, "Section", title="Cool nights delay flowering", p1="Results")
    add(prs, "Title and Content", title="Plants with 12 °C nights flowered 11 days later", p1=[
        "Same day length and day temperature in both chambers",
        "The delay held across three independent sowings",
        "No delay in the flc mutant: the repressor is required"])
    add(prs, "Two Content", title="Design: two chambers, two genotypes",
        p1=["Conditions", ("16 h days at 22 °C", 1), ("Nights at 12 °C or 22 °C", 1)],
        p2=["Lines and readouts", ("Col-0 wild type and flc-3", 1), ("Days to bolting, rosette leaf number", 1)])
    add(prs, "Comparison", title="Two models fit the timing; only one survives the mutant",
        p1="Model A: slower growth", p2=["Predicts a delay in every genotype", "Rejected: flc-3 is not delayed"],
        p3="Model B: FLC repression", p4=["Predicts no delay without FLC", "Consistent with all three sowings"])
    s = add(prs, "Title Only", title="Next experiments")
    steps(s, "lab", [("December", "Reporter imaging", "FLC::GFP in roots and shoot apex"),
                     ("January", "Night-length series", "Separate temperature from duration"),
                     ("Spring 2027", "Field trial", "Two sites, natural night temperatures")])
    add(prs, "Statement", title="Night temperature, not day temperature, sets the clock.",
        p1="Working hypothesis")
    add(prs, "Big Number", title="+11 days",
        p1="later flowering with 12 °C nights in the wild type (n = 96, p < 0.001); none in flc-3")
    s = add(prs, "Figure", title="The colder the night, the later the flowering", p2="x")
    caption(s, 2, "Figure 1.", "Days to bolting against night temperature; one point per plant, "
            "16 plants per condition.")
    temps = [10, 12, 14, 16, 18, 20, 22]
    wt = [44.5, 41.8, 39.6, 37.2, 35.0, 33.4, 31.1]
    mu = [30.9, 31.4, 30.6, 31.2, 30.8, 31.0, 30.5]
    ch = add_chart(s, 1, "scatter", None, {"Col-0": list(zip(temps, wt)), "flc-3": list(zip(temps, mu))})
    ch.category_axis.minimum_scale, ch.category_axis.maximum_scale = 8, 24
    ch.category_axis.major_unit = 2
    ch.value_axis.minimum_scale, ch.value_axis.maximum_scale = 25, 50
    for axis, text in ((ch.category_axis, "Night temperature (°C)"), (ch.value_axis, "Days to bolting")):
        axis.has_title = True
        axis.axis_title.text_frame.text = text
        font = axis.axis_title.text_frame.paragraphs[0].runs[0].font
        font.size, font.bold = Pt(14), False
    s = add(prs, "Figure and Notes", title="FLC rises within two cold nights",
            p2=["qPCR on leaf tissue, three biological replicates", "Expression plateaus after day 4",
                "The timing matches the flowering delay"])
    add_chart(s, 1, "column", ["Day 0", "Day 1", "Day 2", "Day 4", "Day 8"],
              {"12 °C nights": [1.0, 1.6, 2.8, 3.4, 3.5], "22 °C nights": [1.0, 1.1, 0.9, 1.0, 1.1]},
              number_format="0.0")
    add(prs, "Closing", title="Questions and suggestions welcome",
        p1="Data and scripts on the lab server  ·  Next update: 2 December")


def build(key, template, dest):
    prs = open_theme(template)
    globals()[key](prs)
    prs.save(str(dest))
