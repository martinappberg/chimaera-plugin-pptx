"""Two realistic decks to judge a theme by: a research talk and a project update.

    .venv/bin/python themes/samples.py OUT_DIR [theme ...]   # <theme>-talk.pptx, <theme>-update.pptx

All content is synthetic. Each deck is built the way an agent would build it:
from named layouts, by placeholder idx, with deck.py's helpers. A theme without
one of the newer layouts (a theme from before they existed, or someone's own
template) gets the nearest older layout instead, so the same script shows a
before and an after.
"""

from __future__ import annotations

import inspect
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPTS = HERE.parent / "agent" / "skills" / "decks" / "scripts"


def research_talk(deck, theme, out: Path, picture: Path) -> Path:
    """Twelve slides: claim titles, figures, a comparison, a table, references."""
    add, add_chart, add_picture, add_table = deck.add, deck.add_chart, deck.add_picture, deck.add_table
    prs = deck.open_theme(theme, footer="A. Researcher  ·  Plant Biology Meeting 2026")
    have = {l.name for l in prs.slide_layouts}.__contains__
    # Axis titles where the helper has them (it did not before the new layouts).
    titled = "x_title" in inspect.signature(add_chart).parameters

    def axes(x=None, y=None):
        return {"x_title": x, "y_title": y} if titled else {}

    add(prs, "Title", title="Night temperature sets flowering time in Arabidopsis",
        p1=["A. Researcher, B. Colleague, C. Principal Investigator",
            "Department of Plant Biology  ·  Plant Biology Meeting 2026"])
    add(prs, "Title and Content", title="Warm springs bring flowering forward, and we do not know how",
        p1=["Flowering has moved 2.3 days earlier per decade since 1980",
            "Day length has not changed, so temperature must be read somewhere",
            "Most work varies the day; plants do much of their growing at night",
            ("We held days constant and changed only the night", 1)])
    if have("Statement"):
        add(prs, "Statement", title="Does a plant measure the temperature of its nights?",
            p1="The question this talk answers")
    else:
        add(prs, "Section", title="Does a plant measure the temperature of its nights?", p1="The question")
    s = add(prs, "Figure", title="The colder the night, the later the flowering",
            p2="Figure 1. Days to bolting against night temperature; each point is the mean of 16 plants.")
    add_chart(s, 1, "scatter", None, {
        "Col-0": [(10, 44.5), (12, 42.1), (14, 39.8), (16, 37.4), (18, 35.0), (20, 33.1), (22, 31.2)],
        "flc-3": [(10, 31.0), (12, 31.4), (14, 30.8), (16, 31.2), (18, 30.9), (20, 31.1), (22, 30.6)]},
        **axes("Night temperature (°C)", "Days to bolting"))
    if have("Figure and Takeaways"):
        s = add(prs, "Figure and Takeaways", title="FLC expression rises within two cold nights",
                p2="Figure 2. FLC transcript relative to day 0; qPCR, three biological replicates.",
                p3=["Up 2.8-fold by day 2", "Plateau after day 4", "Flat in warm nights"])
    else:
        s = add(prs, "Figure and Text", title="FLC expression rises within two cold nights",
                p2=["Up 2.8-fold by day 2", "Plateau after day 4", "Flat in warm nights"])
    add_chart(s, 1, "column", ["Day 0", "Day 1", "Day 2", "Day 4", "Day 8"],
              {"12 °C nights": [1.0, 1.6, 2.8, 3.4, 3.5], "22 °C nights": [1.0, 1.1, 0.9, 1.0, 1.1]},
              **axes(y="FLC, fold change"))
    s = add(prs, "Two Figures", title="Leaf number and bolting time tell the same story",
            p2="Figure 3. Rosette leaves at bolting.", p4="Figure 4. Days to bolting.")
    add_chart(s, 1, "column", ["Col-0", "flc-3"], {"22 °C": [12.1, 11.8], "12 °C": [16.4, 12.0]},
              **axes(y="Leaves"))
    add_chart(s, 3, "column", ["Col-0", "flc-3"], {"22 °C": [31.2, 30.6], "12 °C": [42.1, 31.4]},
              **axes(y="Days"))
    add(prs, "Comparison", title="Two models fit the timing; only one fits the mutant",
        p1="Model A: slower growth",
        p2=["Cold nights slow every process", "Predicts a delay in every genotype", "Rejected: flc-3 is not delayed"],
        p3="Model B: FLC repression",
        p4=["Cold nights raise FLC, which blocks flowering", "Predicts no delay without FLC",
            "Holds in all three sowings"])
    rows = [["Condition", "Day / night", "Genotypes", "Plants"],
            ["Warm nights", "22 °C / 22 °C", "Col-0, flc-3", "96"],
            ["Cool nights", "22 °C / 12 °C", "Col-0, flc-3", "96"],
            ["Night series", "22 °C / 10–22 °C", "Col-0, flc-3", "112"],
            ["Shift experiment", "12 °C → 22 °C at day 4", "Col-0", "64"]]
    if have("Table"):
        s = add(prs, "Table", title="Every chamber ran the same days and different nights",
                p2="All chambers: 16 h light at 120 µmol m⁻² s⁻¹, 65% humidity.")
        add_table(s, rows, widths=[2, 2.4, 2, 1], idx=1)
    else:
        s = add(prs, "Title Only", title="Every chamber ran the same days and different nights")
        add_table(s, rows, widths=[2, 2.4, 2, 1])
    if have("Picture"):
        s = add(prs, "Picture", title="FLC reporter lights up in the leaf veins after two cold nights",
                p2="pFLC::GFP, rosette leaf 6, day 2 at 12 °C nights. Scale bar 100 µm.")
        add_picture(s, 1, picture, fit="cover")
    else:
        s = add(prs, "Figure", title="FLC reporter lights up in the leaf veins after two cold nights",
                p2="pFLC::GFP, rosette leaf 6, day 2 at 12 °C nights. Scale bar 100 µm.")
        add_picture(s, 1, picture)
    if have("Big Number"):
        add(prs, "Big Number", title="Ten degrees of night cooling cost eleven days",
            p1="11 days", p2="later flowering at 12 °C nights than at 22 °C, in three independent sowings")
    else:
        add(prs, "Title and Content", title="Ten degrees of night cooling cost eleven days",
            p1=["11 days later flowering at 12 °C nights than at 22 °C", "Seen in three independent sowings"])
    add(prs, "References", title="References", p1=[
        "Michaels SD, Amasino RM. FLOWERING LOCUS C encodes a novel MADS domain protein that acts as a "
        "repressor of flowering. Plant Cell. 1999;11:949–956.",
        "Balasubramanian S, et al. Potent induction of Arabidopsis thaliana flowering by elevated growth "
        "temperature. PLoS Genet. 2006;2:e106.",
        "Kumar SV, et al. Transcription factor PIF4 controls the thermosensory activation of flowering. "
        "Nature. 2012;484:242–245."])
    add(prs, "Closing", title="Nights, not days, set the date",
        p1=["Thanks to the growth-chamber team", "Funded by the Plant Science Foundation",
            "a.researcher@example.org"])
    dest = out / f"{Path(str(theme)).stem}-talk.pptx"
    prs.save(str(dest))
    return dest


def project_update(deck, theme, out: Path) -> Path:
    """Ten slides: an agenda, numbers, a timeline, a decision."""
    add, add_chart, add_table = deck.add, deck.add_chart, deck.add_table
    prs = deck.open_theme(theme, footer="Checkout programme  ·  November 2026")
    have = {l.name for l in prs.slide_layouts}.__contains__

    add(prs, "Title", title="Checkout, simplified", p1=["Q3 results and a proposal for Q4",
                                                         "Payments team  ·  4 November 2026"])
    agenda = ["What changed in Q3", "Where the gains came from", "What limits us now",
              "The proposal and its cost", "Decision needed today"]
    if have("Agenda"):
        add(prs, "Agenda", title="Today", p1=agenda)
    else:
        add(prs, "Title and Content", title="Today", p1=agenda)
    if have("Key Numbers"):
        add(prs, "Key Numbers", title="The redesign paid off within one quarter",
            p1="+4.1 pts", p2="checkout conversion, quarter on quarter",
            p3="51 s", p4="median time to pay, down from 94 s",
            p5="−38%", p6="payment-error tickets")
    else:
        add(prs, "Title and Content", title="The redesign paid off within one quarter",
            p1=["+4.1 points checkout conversion, quarter on quarter",
                "51 s median time to pay, down from 94 s", "−38% payment-error tickets"])
    s = add(prs, "Figure", title="Conversion climbed every month after the June launch",
            p2="Checkout conversion by device, January to September 2026.")
    months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep"]
    ch = add_chart(s, 1, "line", months, {
        "Mobile": [38.2, 38.0, 38.6, 38.4, 38.9, 41.5, 43.0, 44.1, 44.5],
        "Desktop": [52.1, 52.4, 51.9, 52.3, 52.6, 53.4, 54.0, 54.3, 54.5]}, number_format='0"%"')
    ch.value_axis.minimum_scale, ch.value_axis.maximum_scale = 30, 60
    streams = [("Address", "Autofill halved the drop-off at the address step."),
               ("Payment", "Wallets cut card-entry errors by a third."),
               ("Review", "Barely moved: the next step to redesign.")]
    if have("Three Columns"):
        add(prs, "Three Columns", title="Two of the three steps did the work",
            p1=streams[0][0], p2=streams[0][1], p3=streams[1][0], p4=streams[1][1],
            p5=streams[2][0], p6=streams[2][1])
    else:
        add(prs, "Title and Content", title="Two of the three steps did the work",
            p1=[x for head, text in streams for x in (head, (text, 1))])
    steps = [("November", "Sign the contract, get sandbox access"),
             ("December", "Mirror 5% of traffic and compare"),
             ("January–February", "Ramp market by market, smallest first"),
             ("March", "Switch off the old providers")]
    if have("Timeline"):
        s = add(prs, "Timeline", title="The migration takes four steps over two quarters")
        deck.add_steps(s, 1, steps)
    else:
        s = add(prs, "Title Only", title="The migration takes four steps over two quarters")
        add_table(s, [["When", "What"], *[list(x) for x in steps]], widths=[1, 2.6])
    add(prs, "Comparison", title="One provider costs less and fails less",
        p1="Keep three providers",
        p2=["€2.1M a year in fees and upkeep", "Three integrations to test", "Failover rarely exercised"],
        p3="Move to one provider",
        p4=["€0.7M a year after the volume discount", "One integration, one fraud model",
            "99.99% uptime in contract"])
    add(prs, "Closing", title="Decision needed by 20 November",
        p1=["Approve the single-provider migration", "Owner: Payments team  ·  payments@example.com"])
    if have("Appendix"):
        add(prs, "Appendix", title="Backup", p1="Cost detail and assumptions")
    else:
        add(prs, "Section", title="Backup", p1="Appendix")
    rows = [["Cost, € thousand a year", "Three providers", "One provider"],
            ["Processing fees", "1,420", "540"],
            ["Integration upkeep", "510", "120"],
            ["Fraud tooling", "170", "40"],
            ["Total", "2,100", "700"]]
    if have("Table"):
        s = add(prs, "Table", title="Where the €1.4M saving comes from",
                p2="Quotes from October 2026; volumes as in Q3.")
        add_table(s, rows, widths=[2.2, 1.2, 1.2], idx=1)
    else:
        s = add(prs, "Title Only", title="Where the €1.4M saving comes from")
        add_table(s, rows, widths=[2.2, 1.2, 1.2])
    dest = out / f"{Path(str(theme)).stem}-update.pptx"
    prs.save(str(dest))
    return dest


def main(argv):
    out = Path(argv[0])
    out.mkdir(parents=True, exist_ok=True)
    scripts = Path(argv[argv.index("--scripts") + 1]) if "--scripts" in argv else SCRIPTS
    sys.path.insert(0, str(scripts))
    import deck  # noqa: E402
    deck.SAY_SAVED = False  # samples for the repository, not a deck an agent answers about
    sys.path.insert(0, str(SCRIPTS))
    import themekit  # noqa: E402  (the stand-in picture; always the current one)
    themes = [a for a in argv[1:] if not a.startswith("--") and a != str(scripts)] or sorted(
        p.stem for p in deck.THEMES.glob("*.pptx"))
    picture = themekit.sample_picture(out / "micrograph.png")
    for theme in themes:
        print(research_talk(deck, theme, out, picture))
        print(project_update(deck, theme, out))


if __name__ == "__main__":
    main(sys.argv[1:])
