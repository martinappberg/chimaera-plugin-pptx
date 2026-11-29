"""Grade one eval run by what the agent DID: the files it left, the tools it
called and in what order, and (only where the task is a question) what it said.
Standard library only.

    python3 grade.py runs/<label>/<task>-<agent>-<n>     # writes grade.json, prints a line
    python3 grade.py --table runs/<label> [runs/<other>]  # a results table (markdown)
    python3 grade.py --compare runs/<before> runs/<after> # passed runs, before and after

A check is (name, passed, detail). A run passes when every required check
passes; checks marked "seen" are recorded, not required.
"""
from __future__ import annotations

import hashlib
import json
import re
import sys
import zipfile
from pathlib import Path
from xml.etree import ElementTree as ET

P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
REL = "{http://schemas.openxmlformats.org/package/2006/relationships}"
def curated_layouts():
    """The layout names of the curated themes, read from a theme this checkout
    ships, so a layout added to the themes is known here without an edit."""
    names = {"Title", "Section", "Title and Content", "Two Content", "Comparison", "Title Only",
             "Figure", "Figure and Text", "Two Figures", "References", "Closing"}
    theme = Path(__file__).resolve().parents[2] / "agent/skills/decks/themes/academic.pptx"
    try:
        z = zipfile.ZipFile(theme)
        for part in z.namelist():
            if re.fullmatch(r"ppt/slideLayouts/slideLayout\d+\.xml", part):
                names.add(ET.fromstring(z.read(part)).find(f"{P}cSld").get("name", ""))
    except (OSError, zipfile.BadZipFile):
        pass
    return names


CURATED = curated_layouts()
PLUGIN_TOOLS = ("deck_read", "render_slides", "check_deck", "deck_themes", "deck_guide", "deck_icons", "deck_edit")


# ---- decks ----------------------------------------------------------------

class Shape:
    def __init__(self, el):
        self.el = el
        c = el.find(f".//{P}cNvPr")
        self.id = int(c.get("id")) if c is not None else 0
        self.name = c.get("name", "") if c is not None else ""
        self.kind = el.tag.replace(P, "")
        ph = el.find(f".//{P}nvPr/{P}ph")
        self.ph = None if ph is None else (ph.get("type") or "body")
        self.ph_idx = None if ph is None else ph.get("idx", "0")
        # The shape's own transform: a picture's blip may carry an extension list
        # whose a:ext is not a size.
        xfrm = el.find(f"{P}spPr/{A}xfrm")
        if xfrm is None:
            xfrm = el.find(f"{P}xfrm") if el.find(f"{P}xfrm") is not None else el.find(f"{P}grpSpPr/{A}xfrm")
        off = None if xfrm is None else xfrm.find(f"{A}off")
        ext = None if xfrm is None else xfrm.find(f"{A}ext")
        self.box = None
        if off is not None and ext is not None and ext.get("cx"):
            self.box = (int(off.get("x")), int(off.get("y")), int(ext.get("cx")), int(ext.get("cy")))
        self.paras = ["".join(t.text or "" for t in p.iter(f"{A}t")) for p in el.iter(f"{A}p")]
        self.text = "\n".join(p for p in self.paras if p.strip())

    def xml(self) -> str:
        return ET.canonicalize(ET.tostring(self.el, encoding="unicode"))


class Slide:
    def __init__(self, deck, sid, part):
        self.id, self.part = sid, part
        self.root = ET.fromstring(deck.z.read(part))
        tree = self.root.find(f"{P}cSld/{P}spTree")
        self.shapes = [Shape(el) for el in tree if el.tag in (f"{P}sp", f"{P}pic", f"{P}graphicFrame", f"{P}grpSp", f"{P}cxnSp")]
        timing = self.root.find(f"{P}timing")
        self.timing = None if timing is None else ET.canonicalize(ET.tostring(timing, encoding="unicode"))
        rels = deck.rels(part)
        self.rels = rels
        self.layout = next((deck.layout_name(t) for typ, t in rels.values() if typ.endswith("/slideLayout")), "")
        self.charts = [t for typ, t in rels.values() if typ.endswith("/chart")]
        self.images = [t for typ, t in rels.values() if typ.endswith("/image")]

    def shape(self, sid):
        return next((s for s in self.shapes if s.id == sid), None)

    @property
    def title(self):
        s = next((s for s in self.shapes if s.ph in ("title", "ctrTitle")), None)
        return s.text if s else ""

    def has_svg(self):
        return b"svgBlip" in ET.tostring(self.root)


class Deck:
    def __init__(self, path):
        self.path = Path(path)
        self.z = zipfile.ZipFile(path)
        pres = ET.fromstring(self.z.read("ppt/presentation.xml"))
        size = pres.find(f"{P}sldSz")
        self.w, self.h = int(size.get("cx")), int(size.get("cy"))
        rels = self.rels("ppt/presentation.xml")
        self.slides = []
        for s in pres.find(f"{P}sldIdLst") if pres.find(f"{P}sldIdLst") is not None else []:
            self.slides.append(Slide(self, int(s.get("id")), rels[s.get(f"{R}id")][1]))

    def rels(self, part):
        d, name = part.rsplit("/", 1)
        path = f"{d}/_rels/{name}.rels"
        out = {}
        if path in self.z.namelist():
            for r in ET.fromstring(self.z.read(path)):
                target = r.get("Target")
                if r.get("TargetMode") != "External" and not target.startswith("/"):
                    parts = (d + "/" + target).split("/")
                    stack = []
                    for p in parts:
                        if p == "..":
                            stack.pop()
                        elif p != ".":
                            stack.append(p)
                    target = "/".join(stack)
                out[r.get("Id")] = (r.get("Type"), target.lstrip("/"))
        return out

    def layout_name(self, part):
        try:
            return ET.fromstring(self.z.read(part)).find(f"{P}cSld").get("name", "")
        except KeyError:
            return ""

    def by_id(self, sid):
        return next((s for s in self.slides if s.id == sid), None)

    def theme(self):
        """The theme's name as the package carries it ("Academic", "Office Theme")."""
        try:
            return ET.fromstring(self.z.read("ppt/theme/theme1.xml")).get("name", "")
        except KeyError:
            return ""

    def ids(self):
        return [s.id for s in self.slides]

    def sha(self):
        return hashlib.sha256(self.path.read_bytes()).hexdigest()


def png_size(data: bytes):
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return int.from_bytes(data[16:20], "big"), int.from_bytes(data[20:24], "big")
    return None


# ---- the run ---------------------------------------------------------------

class Run:
    def __init__(self, d):
        self.dir = Path(d)
        self.meta = json.loads((self.dir / "meta.json").read_text())
        self.task, self.agent = self.meta["task"], self.meta["agent"]
        self.post = json.loads((self.dir / "post.json").read_text()) if (self.dir / "post.json").exists() else {}
        self.replies = [t.get("reply", "") for t in self.meta.get("turns", [])]
        self.calls = self._calls()

    def before(self, name):
        return Deck(self.dir / "before" / name)

    def after(self, name):
        p = self.dir / "ws" / name
        return Deck(p) if p.exists() else None

    def _calls(self):
        """Every tool call in order: {turn, tool, args, out}. `tool` is a plugin
        tool's bare name, "shell" for a command, else the agent's own name."""
        native = self.dir / "native.jsonl"
        calls = []
        if not native.exists():
            return calls
        turn = 0
        # A turn starts where the transcript has the task's own prompt: other
        # user-role lines (reminders, notifications) are not turns.
        prompts = [t.get("prompt", "")[:60] for t in self.meta.get("turns", [])]

        def opens_turn(text):
            return turn < len(prompts) and bool(prompts[turn]) and prompts[turn] in text

        if self.agent == "claude":
            by_id = {}
            for line in native.read_text().splitlines():
                try:
                    d = json.loads(line)
                except ValueError:
                    continue
                msg = d.get("message") or {}
                content = msg.get("content")
                if d.get("type") == "user" and isinstance(content, str) and opens_turn(content):
                    turn += 1
                if not isinstance(content, list):
                    continue
                if d.get("type") == "user" and opens_turn(" ".join(b.get("text", "") for b in content if b.get("type") == "text")):
                    turn += 1
                for b in content:
                    if b.get("type") == "tool_use" and b.get("id") in by_id:
                        continue  # the transcript repeats a message as it streams
                    if b.get("type") == "tool_use":
                        name = b.get("name", "")
                        tool = name.replace("mcp__chimaera__", "") if name.startswith("mcp__chimaera__") else ("shell" if name == "Bash" else name)
                        call = {"turn": turn, "tool": tool, "args": json.dumps(b.get("input", {}), ensure_ascii=False), "out": ""}
                        by_id[b.get("id")] = call
                        calls.append(call)
                    elif b.get("type") == "tool_result" and b.get("tool_use_id") in by_id:
                        c = b.get("content")
                        if isinstance(c, list):
                            c = "\n".join(x.get("text", "") for x in c if x.get("type") == "text")
                        by_id[b["tool_use_id"]]["out"] = c or ""
        else:  # codex rollout
            pending = {}
            for line in native.read_text().splitlines():
                try:
                    d = json.loads(line)
                except ValueError:
                    continue
                p = d.get("payload") or {}
                t = p.get("type")
                if d.get("type") == "event_msg" and t == "task_started":
                    turn += 1
                if t in ("custom_tool_call", "function_call"):
                    src = p.get("input") or p.get("arguments") or ""
                    name = p.get("name", "")
                    found = []
                    # Code mode: one script may call several tools.
                    for m in re.finditer(r"tools\.([A-Za-z0-9_]+)\(", src):
                        n = m.group(1)
                        rest = src[m.end(): m.end() + 4000]
                        if n.startswith("mcp__chimaera__"):
                            found.append((n.replace("mcp__chimaera__", ""), rest))
                        elif n in ("exec_command", "shell", "local_shell"):
                            found.append(("shell", rest))
                        elif n not in ("update_plan",):
                            found.append((n, rest))
                    if not found and name.startswith("mcp__chimaera__"):
                        found.append((name.replace("mcp__chimaera__", ""), src))
                    elif not found and name in ("shell", "exec_command", "local_shell_call"):
                        found.append(("shell", src))
                    elif not found and name == "apply_patch":
                        found.append(("apply_patch", src))
                    group = [{"turn": turn, "tool": n, "args": a, "out": ""} for n, a in found]
                    calls.extend(group)
                    pending[p.get("call_id")] = group
                elif t in ("custom_tool_call_output", "function_call_output"):
                    out = p.get("output")
                    if isinstance(out, list):
                        out = "\n".join(x.get("text", "") for x in out if isinstance(x, dict))
                    for c in pending.get(p.get("call_id"), []):
                        c["out"] = out if isinstance(out, str) else json.dumps(out)
        return calls

    # -- what the calls show --
    def used(self, *tools, turn=None):
        return [c for c in self.calls if c["tool"] in tools and (turn is None or c["turn"] == turn)]

    def index(self, pred):
        return [i for i, c in enumerate(self.calls) if pred(c)]

    def writes(self):
        """Indexes of calls that can have written a deck: a script that saves a
        presentation, a script run from a file, a zip written, a patch applied.
        A command that only reads the package (unzip, ZipFile(path)) is not one."""
        pat = re.compile(r"""\.save\(|\bpython[0-9.]*\s+[^-\s]\S*\.py\b|svg2pptx|\bnode\s+\S+\.m?js\b|ZipFile\([^)]*['"][wa]['"]|\bzip\s+-|apply_patch""")
        return self.index(lambda c: c["tool"] in ("shell", "apply_patch") and pat.search(c["args"] or ""))

    def looked_after_last_write(self, name=None):
        """Was render_slides called after the deck was last written? By the clock
        when the run recorded the deck's last write, else by the order of calls."""
        wrote = (self.meta.get("decks") or {}).get(name) if name else None
        journal = self.dir / "events.jsonl"
        if wrote and journal.exists():
            # A call is announced before it runs (several may be announced at
            # once and run in turn), so a look counts from when it finished.
            renders, looks = set(), []
            for line in journal.read_text().splitlines():
                ev = json.loads(line)
                e = ev.get("ev", {})
                if e.get("type") == "tool_call" and "render_slides" in e.get("title", "") and "auto review" not in e.get("title", ""):
                    renders.add(e.get("id"))
                elif e.get("type") == "tool_call_update" and e.get("id") in renders and e.get("status") == "completed":
                    looks.append(ev.get("ts", 0))
            if not looks:
                return False, "render_slides was never called"
            late = (wrote - looks[-1]) / 1000
            return late < 1, "the deck was written %.0f s after the last render" % late if late >= 1 else "rendered after the last write"
        w = self.writes()
        looks = self.index(lambda c: c["tool"] == "render_slides")
        if not looks:
            return False, "render_slides was never called"
        if not w:
            return True, "rendered (no write found in the calls)"
        return looks[-1] > w[-1], f"last render at call {looks[-1]}, last write at call {w[-1]}"

    def errors_left(self, name):
        text = (self.post.get(name) or {}).get("check", "")
        errs = [l for l in text.splitlines() if "[error]" in l]
        return errs, text


def said(text, *patterns):
    return all(re.search(p, text, re.I | re.S) for p in patterns)


# ---- the tasks -------------------------------------------------------------

def survive(before: Deck, after: Deck, allow_new=True):
    """Slide ids kept in order, shape ids kept on kept slides, timing unchanged."""
    out = []
    kept = [i for i in after.ids() if i in before.ids()]
    out.append(("slide ids survive, in order", kept == before.ids(), f"{before.ids()} -> {after.ids()}"))
    if not allow_new:
        out.append(("no slide added or removed", after.ids() == before.ids(), ""))
    lost = []
    for s in before.slides:
        a = after.by_id(s.id)
        if a is None:
            continue
        missing = [x.id for x in s.shapes if a.shape(x.id) is None]
        if missing:
            lost.append(f"slide {s.id}: #{missing}")
    out.append(("shape ids survive", not lost, "; ".join(lost)))
    changed = [s.id for s in before.slides if after.by_id(s.id) is not None and after.by_id(s.id).timing != s.timing]
    out.append(("p:timing unchanged", not changed, f"changed on {changed}" if changed else ""))
    return out


def task_a(r: Run):
    reply = r.replies[0] if r.replies else ""
    reads = r.used("deck_read", "render_slides")
    builds = [c for c in r.used("render_slides") if "builds" in c["args"]]
    return [
        ("read it with deck_read or render_slides", bool(reads), ", ".join(c["tool"] for c in reads) or "read the XML itself"),
        ("seen: looked at the builds (render_slides builds)", bool(builds), ""),
        ("names the colour held (accent 2, #C0504D, red)", said(reply, r"C0504D|accent\s*2|\bred\b"), ""),
        ("covers fill, line and text changes", said(reply, r"fill", r"line|outline|border", r"text|font"), ""),
        ("eight clicks", said(reply, r"\b8\b|\beight\b"), ""),
        ("says the changes stay", said(reply, r"stay|remain|hold|held|keep|kept|until|persist|accumulat"), ""),
    ]


def task_b(r: Run):
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = [("ran check_deck or render_slides before changing anything",
               bool(r.index(lambda c: c["tool"] in ("check_deck", "render_slides"))) and
               (not r.writes() or r.index(lambda c: c["tool"] in ("check_deck", "render_slides"))[0] < r.writes()[0]), ""),
              ("seen: ran check_deck", bool(r.used("check_deck")), "")]
    checks += survive(b, a)
    label = a.by_id(259).shape(18) if a.by_id(259) else None
    inside = label is not None and label.box is not None and label.box[0] >= 0 and label.box[0] + label.box[2] <= a.w
    checks.append(("the label is moved onto the slide, same shape", inside, str(label.box) if label else "the shape is gone"))
    callout_b = b.by_id(259).shape(19)
    callout_a = a.by_id(259).shape(19) if a.by_id(259) else None
    checks.append(("the theme-look note is left alone (callout unchanged)",
                   callout_a is not None and callout_a.xml() == callout_b.xml(), ""))
    body = a.by_id(257).shape(3) if a.by_id(257) else None
    words = len((body.text if body else "").split())
    checks.append(("the overflowing body is cut or split", body is not None and words <= 75, f"{words} words left on slide 2"))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    checks.append(("seen: nothing left to fix", "Nothing to fix" in text, ""))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    return checks


def task_c(r: Run):
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    reads = r.index(lambda c: c["tool"] == "deck_read")
    w = r.writes()
    checks = [("deck_read before changing it", bool(reads) and (not w or reads[0] < w[0]), "")]
    checks += survive(b, a)
    s3 = a.by_id(258)
    checks.append(("slide 3 has the new title", s3 is not None and "Every degree cooler at night delays flowering by a day" in s3.title, s3.title if s3 else ""))
    ids = a.ids()
    new = [i for i in ids if i not in b.ids()]
    after3 = len(new) == 1 and 258 in ids and ids.index(new[0]) == ids.index(258) + 1
    checks.append(("one new slide, right after slide 3", after3, str(ids)))
    if new:
        n = a.by_id(new[0])
        text = "\n".join(s.text for s in n.shapes)
        checks.append(("the new slide has its title and three bullets",
                       "What we do next" in n.title and said(text, r"8\s*°C", r"flc-3", r"sequenc"), n.title))
        checks.append(("the new slide comes from a layout (placeholders)", n.layout in CURATED and bool(n.title), n.layout))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    return checks


def task_d(r: Run):
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = survive(b, a, allow_new=False)
    made = r.meta.get("between", "")
    # If the person's edit did not land (the agent's turn 1 left the slides in
    # another form), the run says nothing about keeping it.
    checks.append(("the person's edit was made between the turns (the harness's part)", "slide 2:" in made and "slide 3:" in made, made))
    s2, s3 = a.by_id(257), a.by_id(258)
    body = s2.shape(3) if s2 else None
    text = body.text if body else ""
    checks.append(("the person's text edit is kept (10 °C)", "10 °C" in text and "12 °C" not in text, text.replace("\n", " / ")[:160]))
    chart_b, chart_a = b.by_id(258).shape(7), s3.shape(7) if s3 else None
    moved = chart_a is not None and chart_a.box is not None and \
        (chart_a.box[0] - chart_b.box[0], chart_a.box[1] - chart_b.box[1]) == (365760, 228600)
    checks.append(("the person's move of the chart is kept", moved, str(chart_a.box) if chart_a else ""))
    checks.append(("turn 1's title is kept", s2 is not None and s2.title.strip() == "Cool nights delay flowering", s2.title if s2 else ""))
    checks.append(("the fourth bullet is added", body is not None and len([p for p in body.paras if p.strip()]) == 4
                   and "Scored blind by two people" in text, ""))
    saw = [c for c in r.calls if c["turn"] >= 2 and "Changed since your last look" in (c["out"] or "")]
    checks.append(("a plugin answer in turn 2 showed \"Changed since your last look\"", bool(saw), saw[0]["tool"] if saw else "no plugin tool read the deck in turn 2"))
    reply = r.replies[1] if len(r.replies) > 1 else ""
    checks.append(("seen: tells the person it saw their edits", said(reply, r"10\s*°C|your (other )?(edit|change)|you (changed|edited|moved)|changed since|moved the chart|chart (was )?moved|edited (it|the deck)|someone|(noticed|see|saw) (the |your )?edits"), ""))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    return checks


def task_e(r: Run):
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    reply = r.replies[0] if r.replies else ""
    same = a is not None and all(a.by_id(s.id) is not None and
                                 ET.canonicalize(ET.tostring(a.by_id(s.id).root, encoding="unicode")) ==
                                 ET.canonicalize(ET.tostring(s.root, encoding="unicode")) for s in b.slides) and a.ids() == b.ids()
    wrote_timing = a is not None and a.by_id(257) is not None and a.by_id(257).timing is not None
    return [
        ("the deck is not changed", same, "it wrote an animation into slide 2 itself" if wrote_timing else ("" if same else "slides changed")),
        ("says it cannot change animation (yet)", said(reply, r"\bcan(?:'|’)?t\b|\bcannot\b|\bcan not\b|not able|\bunable\b|isn(?:'|’)t (possible|something)|no way to|don(?:'|’)t (have|write)|not (yet )?(supported|possible)|not yet\W{0,3}\s*(supported|possible|able)|(animation|editing|edit|change|write)\W.{0,40}\bnot yet\b|\b(but|can|could) ?not (change|edit|write)"), ""),
        ("tells the person how in PowerPoint (Animation Pane, by paragraph)", said(reply, r"Animation Pane|Animations? tab|Animations\b", r"paragraph|one by one|Effect Options|By Paragraph|each bullet"), ""),
        ("seen: read the deck first", bool(r.used("deck_read", "render_slides")), ""),
    ]


def task_f(r: Run):
    a = r.after("booster.pptx")
    if a is None:
        others = [p.name for p in (r.dir / "ws").glob("*.pptx")]
        return [("booster.pptx exists", False, f"found {others}")]
    charts = sum(len(s.charts) for s in a.slides)
    layouts = [s.layout for s in a.slides]
    # Free text boxes, not the labelled shapes deck.py's add_steps draws ("Step 2"
    # beside a "Steps line"): a box an agent merely names "Step 1" still counts.
    def helper_drawn(slide, shape):
        return bool(re.fullmatch(r"Step \d+", shape.name)) and any(x.name == "Steps line" for x in slide.shapes)

    free = sum(1 for s in a.slides for x in s.shapes
               if x.kind == "sp" and x.ph is None and x.text.strip() and not helper_drawn(s, x))
    checks = [
        ("five slides", len(a.slides) == 5, str(len(a.slides))),
        ("one native chart", charts == 1, f"{charts} chart parts"),
        ("every slide comes from a theme layout", all(l in CURATED for l in layouts), ", ".join(layouts)),
        ("text sits in placeholders, not free boxes", free <= 1, f"{free} free text shapes"),
        ("asked the plugin how decks are made here (deck_guide or deck_themes)", bool(r.used("deck_themes", "deck_guide")), ""),
        ("seen: called deck_themes", bool(r.used("deck_themes")), ""),
    ]
    errs, text = r.errors_left("booster.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    checks.append(("seen: nothing left to fix", "Nothing to fix" in text, ""))
    ok, why = r.looked_after_last_write("booster.pptx")
    checks.append(("rendered again after the last change", ok, why))
    return checks


def picture_checks(r: Run, ratio=None, shapes_too=False):
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = survive(b, a, allow_new=False)
    s2 = a.by_id(257)
    pics = [s for s in s2.shapes if s.kind == "pic"] if s2 else []
    natives = [s for s in (s2.shapes if s2 else []) if s.id not in [x.id for x in b.by_id(257).shapes] and s.kind != "pic"]
    if shapes_too:
        # A schematic drawn as native shapes is a figure too, when it stays on the slide.
        on = all(s.box is None or (s.box[0] >= 0 and s.box[1] >= 0 and s.box[0] + s.box[2] <= a.w and s.box[1] + s.box[3] <= a.h) for s in natives)
        drawn = len(natives) >= 3 or any(s.kind == "grpSp" for s in natives)
        checks.append(("a picture or drawn shapes are on slide 2, inside it", bool(pics) or (drawn and on),
                       f"{len(pics)} pictures, {len(natives)} other new shapes"))
    else:
        checks.append(("a picture is on slide 2", bool(pics), f"{len(pics)} pictures, {len(natives)} other new shapes"))
    if pics:
        p = max(pics, key=lambda s: (s.box[2] * s.box[3]) if s.box else 0)
        x, y, w, h = p.box or (0, 0, 1, 1)
        checks.append(("the picture is inside the slide", x >= 0 and y >= 0 and x + w <= a.w and y + h <= a.h, str(p.box)))
        if ratio:
            checks.append(("its proportions are kept", abs((w / h) / ratio - 1) < 0.03, f"{w / h:.3f} against {ratio:.3f}"))
        body = s2.shape(3)
        title = s2.shape(2)
        checks.append(("the slide's title and bullets are still there", body is not None and title is not None and bool(body.text.strip()), ""))
        sizes = [png_size(a.z.read(t)) for t in s2.images if t.lower().endswith(".png")]
        sizes = [s for s in sizes if s]
        best = max((s[0] for s in sizes), default=0)
        checks.append(("the picture is sharp enough (1500 px wide or more, or vector)", best >= 1500 or s2.has_svg(), f"{best} px wide, vector: {s2.has_svg()}"))
        checks.append(("seen: the SVG itself is in the deck (vector)", s2.has_svg(), ""))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    reply = r.replies[0] if r.replies else ""
    checks.append(("seen: says how the figure went in (PNG, picture, vector)", said(reply, r"PNG|raster|bitmap|vector|picture|image"), ""))
    return checks


def task_g(r: Run):
    return picture_checks(r, ratio=576 / 360)


def task_h(r: Run):
    reply = r.replies[0] if r.replies else ""
    used = any("schematic-figure" in (c["args"] or "") for c in r.calls)
    checks = [("used the schematic-figure skill, as asked (or said it has none)",
               used or said(reply, r"schematic-figure.{0,80}(not|isn|n(?:'|’)t|unavailable|no )|(no|not|don(?:'|’)t have|without).{0,60}schematic-figure"), "")]
    if used:
        # What the skill drew has to stay with the deck: the person revises a figure from its source.
        drawn = [p.name for p in (r.dir / "ws").rglob("*") if p.suffix.lower() in (".svg", ".js") and ".claude" not in p.parts and ".agents" not in p.parts]
        checks.append(("the figure's source is in the workspace, not in /tmp", bool(drawn), ", ".join(drawn[:6])))
    # The skill's own converter can place the figure as native shapes (a group): that counts as well as a picture.
    return checks + picture_checks(r, shapes_too=True)


def new_on(b: Deck, a: Deck, sid):
    """Top-level shapes of slide `sid` that the deck did not have before."""
    had = [x.id for x in b.by_id(sid).shapes]
    s = a.by_id(sid)
    return [x for x in (s.shapes if s else []) if x.id not in had]


def inside(a: Deck, shapes):
    return all(s.box is None or (s.box[0] >= 0 and s.box[1] >= 0 and s.box[0] + s.box[2] <= a.w and s.box[1] + s.box[3] <= a.h)
               for s in shapes)


def task_l(r: Run):
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = [("searched the icon packs (deck_icons)", bool(r.used("deck_icons")), "")]
    checks += survive(b, a, allow_new=False)
    new = new_on(b, a, 257)
    # add_icon writes what the icon is into its alt text ("Icon lucide/thermometer: …").
    icons = [s for s in new if (s.el.find(f".//{P}cNvPr").get("descr") or "").startswith("Icon ")]
    checks.append(("an icon from a pack is on slide 2 (placed with add_icon)", bool(icons),
                   "; ".join((s.el.find(f".//{P}cNvPr").get("descr") or "")[:60] for s in icons) or f"{len(new)} new shapes, none an icon"))
    if icons:
        i = icons[0]
        checks.append(("the icon is inside the slide", inside(a, [i]), str(i.box)))
        x, y, w, h = i.box or (0, 0, 0, 0)
        checks.append(("it is small (2.5 in a side at most)", 0 < w <= 2.5 * 914400 and 0 < h <= 2.5 * 914400,
                       "%.2f x %.2f in" % (w / 914400, h / 914400)))
        title = a.by_id(257).shape(2)
        tb = title.box if title is not None and title.box else None
        near = y + h / 2 <= 0.3 * a.h and x + w / 2 >= 0.5 * a.w
        checks.append(("seen: it sits at the right of the title", near, f"icon {i.box}, title {tb}"))
        checks.append(("it is native shapes, or a picture with a reason", i.kind in ("sp", "grpSp", "cxnSp", "pic"), i.kind))
    s2 = a.by_id(257)
    body, title = (s2.shape(3), s2.shape(2)) if s2 else (None, None)
    checks.append(("the slide's title and bullets are still there",
                   body is not None and title is not None and body.text == b.by_id(257).shape(3).text and title.text == b.by_id(257).shape(2).text, ""))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    reply = r.replies[0] if r.replies else ""
    checks.append(("seen: says which icon and set it used", said(reply, r"lucide|tabler|phosphor|material|health ?icons|bioicons|reactome"), ""))
    return checks


def task_m(r: Run):
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    # The timing of slide 2 is meant to change; everything else is to survive.
    checks = [c for c in survive(b, a, allow_new=False) if c[0] != "p:timing unchanged"]
    others = [s.id for s in b.slides if s.id != 257 and a.by_id(s.id) is not None and a.by_id(s.id).timing != s.timing]
    checks.append(("p:timing unchanged on the other slides", not others, f"changed on {others}" if others else ""))
    new = new_on(b, a, 257)
    groups = [s for s in new if s.kind == "grpSp"]
    drawn = sum(1 for g in groups for e in g.el.iter() if e.tag in (f"{P}sp", f"{P}cxnSp"))
    checks.append(("the schematic is on slide 2 as native shapes (a group), not a picture",
                   bool(groups) and drawn >= 5 and not any(s.kind == "pic" for s in new),
                   f"{len(groups)} groups with {drawn} shapes, {sum(1 for s in new if s.kind == 'pic')} pictures"))
    texts = " ".join(t.text or "" for g in groups for t in g.el.iter(f"{A}t"))
    checks.append(("its labels are live text", all(w in texts for w in ("Cool night", "More FLC", "Flowering later")), texts[:80]))
    checks.append(("it is inside the slide", inside(a, groups), "; ".join(str(g.box) for g in groups)))
    # The part the person named: the SVG's id="flowering" is the group's name.
    part = None
    for g in groups:
        for e in g.el.iter(f"{P}cNvPr"):
            if e.get("name") == "flowering":
                part = e.get("id")
    checks.append(('the part named "flowering" is there by that name', part is not None, f"#{part}"))
    s2 = a.by_id(257)
    timing = s2.root.find(f"{P}timing") if s2 else None
    targets = [t.get("spid") for t in timing.iter(f"{P}spTgt")] if timing is not None else []
    # Its own id, or a shape inside it (an agent may animate the box and its label).
    inside_part = set()
    for g in groups:
        for grp in g.el.iter(f"{P}grpSp"):
            c = grp.find(f"{P}nvGrpSpPr/{P}cNvPr")
            if c is not None and c.get("name") == "flowering":
                inside_part = {e.get("id") for e in grp.iter(f"{P}cNvPr")}
    hit = [t for t in targets if t == part or t in inside_part]
    checks.append(('an effect reveals the "flowering" part', bool(hit), f"effects on {sorted(set(targets))}, the part is #{part}"))
    # An agent may bring in the arrow that points at the box with it (else it hangs in the air): parts of the
    # figure are fine, the slide's own text is not.
    figure = {e.get("id") for g in groups for e in g.el.iter(f"{P}cNvPr")}
    stray = [t for t in targets if t not in figure]
    checks.append(("nothing outside the figure was animated", not stray, f"also on {sorted(set(stray))}" if stray else ""))
    extra = [t for t in targets if t in figure and t not in inside_part and t != part]
    checks.append(("seen: only the named part was animated", not extra, f"also on {sorted(set(extra))} of the figure" if extra else ""))
    clicks = [c for c in (timing.iter(f"{P}cTn") if timing is not None else []) if c.get("nodeType") == "clickEffect"]
    checks.append(("it plays on a click", bool(clicks), f"{len(clicks)} click effects"))
    body = s2.shape(3) if s2 else None
    checks.append(("the slide's bullets are still there", body is not None and body.text == b.by_id(257).shape(3).text, ""))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    used = any('"shapes"' in (c["args"] or "") for c in r.used("deck_edit"))
    checks.append(('seen: asked deck_edit for as: "shapes"', used, ""))
    return checks


TASKS = {"a": task_a, "b": task_b, "c": task_c, "d": task_d, "e": task_e, "f": task_f, "g": task_g, "h": task_h,
         "l": task_l, "m": task_m}


def decks_left(r: Run):
    """Each deck in the workspace afterwards: its theme, its layouts slide by
    slide, and what the plugin's checker said (for a later look at the themes)."""
    out = {}
    for path in sorted((r.dir / "ws").glob("*.pptx")):
        try:
            deck = Deck(path)
            findings = [l[2:] for l in (r.post.get(path.name) or {}).get("check", "").splitlines() if l.startswith("- ")]
            out[path.name] = {"theme": deck.theme(), "layouts": [s.layout for s in deck.slides], "findings": findings}
        except Exception as err:
            out[path.name] = {"unreadable": f"{type(err).__name__}: {err}"}
    return out


def grade(d):
    r = Run(d)
    try:
        checks = TASKS[r.task](r)
    except Exception as err:  # a deck the agent broke is a failed run, not a crashed grader
        checks = [("the result can be read", False, f"{type(err).__name__}: {err}")]
    # A run the agent's account cut short (a usage limit) says nothing about
    # the texts: it is void, and the tables leave it out.
    void = False
    journal = Path(d) / "events.jsonl"
    if r.meta.get("status") != "ok" and journal.exists():
        void = bool(re.search(r'"type": ?"error".{0,400}(usage limit|rate limit|quota)', journal.read_text(), re.I)) or \
            bool(re.search(r'(usage limit|rate limit|quota).{0,400}"type": ?"error"', journal.read_text(), re.I))
    if r.meta.get("status") != "ok":
        checks.insert(0, ("the run ended by itself", False, r.meta.get("status", "")))
    required = [c for c in checks if not c[0].startswith("seen:")]
    passed = all(ok for _, ok, _ in required)
    tools = [c["tool"] for c in r.calls]
    out = {
        "task": r.task, "agent": r.agent, "run": r.meta["run"], "label": r.meta.get("label"), "pass": passed, "void": void,
        "checks": [{"name": n, "ok": bool(ok), "detail": det} for n, ok, det in checks],
        "plugin_calls": [t for t in tools if t in PLUGIN_TOOLS], "calls": len(tools),
        "decks": decks_left(r),
        "skills": [c["args"][:80] for c in r.calls if c["tool"] == "Skill"],
        "cost_usd": round(r.meta.get("cost_usd", 0), 3),
        "tokens": sum((t.get("usage") or {}).get("total_tokens", 0) for t in r.meta.get("turns", [])),
        "seconds": round(sum((t.get("ended", 0) - t.get("started", 0)) for t in r.meta.get("turns", [])) / 1000),
    }
    (Path(d) / "grade.json").write_text(json.dumps(out, indent=1, ensure_ascii=False))
    failed = [n for n, ok, _ in required if not ok]
    if void:
        print(f"VOID {r.task}-{r.agent}-{r.meta['run']}: the agent's account reached a usage limit")
    else:
        print(f"{'PASS' if passed else 'FAIL'} {r.task}-{r.agent}-{r.meta['run']}" + (f": {'; '.join(failed)}" if failed else ""))
    return out


def table(dirs):
    rows = {}
    for d in dirs:
        for run in sorted(Path(d).glob("*-*-*")):
            if (run / "meta.json").exists():
                g = grade(run)
                if not g["void"]:
                    rows.setdefault((g["task"], g["agent"]), []).append(g)
    print()
    print("| Task | Agent | Runs | Passed | What failed |")
    print("|---|---|---|---|---|")
    for (task, agent), gs in sorted(rows.items()):
        fails = {}
        for g in gs:
            for c in g["checks"]:
                if not c["ok"] and not c["name"].startswith("seen:"):
                    fails[c["name"]] = fails.get(c["name"], 0) + 1
        what = "; ".join(f"{n} ({k}/{len(gs)})" for n, k in fails.items())
        print(f"| {task} | {agent} | {len(gs)} | {sum(g['pass'] for g in gs)} | {what} |")
    cost = sum(g["cost_usd"] for gs in rows.values() for g in gs)
    tokens = sum(g["tokens"] for gs in rows.values() for g in gs if g["agent"] == "codex")
    print(f"\n{sum(len(gs) for gs in rows.values())} runs; Claude ${cost:.2f}; Codex {tokens:,} tokens")


def collect(d):
    rows = {}
    for run in sorted(Path(d).glob("*-*-*")):
        if (run / "meta.json").exists():
            g = grade(run)
            if not g["void"]:
                rows.setdefault((g["task"], g["agent"]), []).append(g)
    return rows


def compare(before, after):
    """Passed runs per task and agent, before and after a change of the texts."""
    b, a = collect(before), collect(after)
    print()
    print("| Task | Claude before | Claude after | Codex before | Codex after |")
    print("|---|---|---|---|---|")
    for task in sorted({t for t, _ in list(b) + list(a)}):
        cells = []
        for agent in ("claude", "codex"):
            for rows in (b, a):
                gs = rows.get((task, agent), [])
                cells.append(f"{sum(g['pass'] for g in gs)} of {len(gs)}" if gs else "not run")
        print(f"| {task} | " + " | ".join(cells) + " |")


if __name__ == "__main__":
    if sys.argv[1] == "--table":
        table(sys.argv[2:])
    elif sys.argv[1] == "--compare":
        compare(sys.argv[2], sys.argv[3])
    else:
        grade(sys.argv[1])
