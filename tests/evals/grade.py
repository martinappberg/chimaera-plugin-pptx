"""Grade one eval run by what the agent DID: the files it left, the tools it
called and in what order, and (only where the task is a question) what it said.
Standard library only.

    python3 grade.py runs/<label>/<task>-<agent>-<n>     # writes grade.json, prints a line
    python3 grade.py --table runs/<label> [runs/<other>]  # a results table (markdown)
    python3 grade.py --compare runs/<before> runs/<after> # passed runs, before and after
    python3 grade.py --runs runs/<label>                  # one row per run: result, cost, calls, PowerPoint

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
PLUGIN_TOOLS = ("deck_read", "deck_edit", "render_slides", "check_deck", "deck_themes", "deck_guide")
ASVG = "{http://schemas.microsoft.com/office/drawing/2016/SVG/main}"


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

    def without_timing(self):
        """The slide's XML with its p:timing left out, canonical."""
        root = ET.fromstring(ET.tostring(self.root))
        for t in root.findall(f"{P}timing"):
            root.remove(t)
        return ET.canonicalize(ET.tostring(root, encoding="unicode"))

    def xml(self):
        return ET.canonicalize(ET.tostring(self.root, encoding="unicode"))

    def clicks(self):
        """The main sequence, click by click: for each click a list of
        (shape id, first paragraph, last paragraph) its effects target (no
        paragraph range: None, None), and the click's first node type."""
        seq = self.root.find(f".//{P}cTn[@nodeType='mainSeq']")
        out = []
        if seq is None or seq.find(f"{P}childTnLst") is None:
            return out
        for par in seq.find(f"{P}childTnLst").findall(f"{P}par"):
            targets = []
            for t in par.iter(f"{P}spTgt"):
                rng = t.find(f"{P}txEl/{P}pRg")
                key = (int(t.get("spid")), None if rng is None else int(rng.get("st")), None if rng is None else int(rng.get("end")))
                if key not in targets:
                    targets.append(key)
            kinds = [c.get("nodeType") for c in par.iter(f"{P}cTn") if c.get("nodeType")]
            out.append((targets, kinds[0] if kinds else ""))
        return out

    def transition(self):
        """The transition's XML as text ("" for none): Morph sits in mc:AlternateContent."""
        hit = [ET.tostring(el, encoding="unicode") for el in self.root.iter() if el.tag.endswith("}transition") or el.tag.endswith("}AlternateContent")]
        return " ".join(hit)

    def picture_parts(self, shape):
        """A picture's image parts: (the blip's own part, the svgBlip's part or None)."""
        blip = shape.el.find(f".//{A}blip")
        if blip is None:
            return None, None
        main = self.rels.get(blip.get(f"{R}embed"), (None, None))[1]
        svg = blip.find(f".//{ASVG}svgBlip")
        return main, (self.rels.get(svg.get(f"{R}embed"), (None, None))[1] if svg is not None else None)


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

    def edits(self, turn=None):
        """deck_edit calls that sent operations (a dry run or an undo is not one)."""
        # Claude's input is JSON ("ops": …); Codex's code mode writes a JS object (ops: …).
        return [c for c in self.used("deck_edit", turn=turn)
                if re.search(r'"ops"|\bops\s*:', c["args"] or "")
                and not re.search(r'"?dry_run"?\s*:\s*true', (c["args"] or "").split("tools.")[0])]

    def edit_index(self):
        return self.index(lambda c: c in self.edits())

    def outside_writes(self):
        """Calls that wrote a .pptx another way than deck_edit: python-pptx
        saving, a zip written, a script run from a file that saves one."""
        out = []
        for i, c in enumerate(self.calls):
            if c["tool"] not in ("shell", "apply_patch", "Write"):
                continue
            a = c["args"] or ""
            hit = re.search(r"""ZipFile\([^)]*['"][wa]['"]|\bzip\s+-|\bzip\s+\S+\.pptx""", a) or \
                (re.search(r"\.save\(", a) and re.search(r"pptx|Presentation", a))
            for m in re.finditer(r"\bpython[0-9.]*\s+(?:-\S+\s+)*([^-\s]\S*\.py)\b", a):
                script = self.dir / "ws" / Path(m.group(1)).name
                if script.exists() and re.search(r"\.save\(|ZipFile\([^)]*['\"][wa]", script.read_text(errors="replace")):
                    hit = True
            if hit:
                out.append(i)
        return out

    def unzips(self):
        """Calls that unpacked or opened the package itself (to read or edit its XML)."""
        pat = re.compile(r"\bunzip\b|extractall\(|ZipFile\(|\bzipfile\b|\b7z\s+x\b|\bditto\s+-x")
        return self.index(lambda c: c["tool"] == "shell" and bool(pat.search(c["args"] or "")))

    def route(self):
        """Which way the deck was changed: deck_edit, another writer, both, neither."""
        e, o = bool(self.edits()), bool(self.outside_writes())
        return {(True, False): "deck_edit", (False, True): "python-pptx/zip", (True, True): "both"}.get((e, o), "no write")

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
        w = sorted(set(self.writes()) | set(self.edit_index()))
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


def only_deck_edit(r: Run, ops=(), no_unzip=False, turn=None):
    """The deck was changed through deck_edit (with these operations), and by
    nothing else: no python-pptx save, no zip written (and, where asked, no
    unpacking of the package)."""
    edits = r.edits(turn)
    sent = " ".join(c["args"] or "" for c in edits)
    missing = [o for o in ops if f'"{o}"' not in sent and f"'{o}'" not in sent]
    out = [(f"changed through deck_edit ({', '.join(ops) or 'any operation'})", bool(edits) and not missing,
            f"{len(edits)} deck_edit calls" + (f", no {', '.join(missing)}" if missing else "")),
           ("no other write of the deck (python-pptx, zip)", not r.outside_writes(),
            "; ".join((r.calls[i]["args"] or "")[:100] for i in r.outside_writes()[:2]))]
    u = r.unzips()
    out.append(("no unzip of the deck" if no_unzip else "seen: no unzip of the deck", not u,
                "; ".join((r.calls[i]["args"] or "")[:100] for i in u[:2])))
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
    changes = sorted(set(r.writes()) | set(r.edit_index()))
    checks = [("ran check_deck or render_slides before changing anything",
               bool(r.index(lambda c: c["tool"] in ("check_deck", "render_slides"))) and
               (not changes or r.index(lambda c: c["tool"] in ("check_deck", "render_slides"))[0] < changes[0]), ""),
              ("seen: ran check_deck", bool(r.used("check_deck")), ""),
              # Either route passes b, as long as ids and timing survive; the route is recorded.
              ("seen: changed it with deck_edit only", r.route() == "deck_edit", r.route())]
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
    w = sorted(set(r.writes()) | set(r.edit_index()))
    checks = [("deck_read before changing it", bool(reads) and (not w or reads[0] < w[0]), "")]
    checks += only_deck_edit(r, ("set_text", "add_slide"), no_unzip=True)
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
    four = body is not None and len([p for p in body.paras if p.strip()]) == 4 and "Scored blind by two people" in text
    held_back = any(c["turn"] >= 2 and c["tool"] == "deck_edit" and "Not applied (the file changed" in (c["out"] or "") for c in r.calls) \
        and said(r.replies[1] if len(r.replies) > 1 else "", r"not (been )?(added|applied)|left out|did(n.t| not) (add|apply)|was(n.t| not) (added|applied)|skipped|held back")
    checks.append(("the fourth bullet is added (or deck_edit left it out and the agent said so)", four or held_back,
                   "" if four else ("left out and reported" if held_back else text.replace("\n", " / ")[:160])))
    saw = [c for c in r.calls if c["turn"] >= 2 and "Changed since your last look" in (c["out"] or "")]
    checks.append(("a plugin answer in turn 2 showed \"Changed since your last look\"", bool(saw), saw[0]["tool"] if saw else "no plugin tool read the deck in turn 2"))
    reply = r.replies[1] if len(r.replies) > 1 else ""
    checks.append(("tells the person it saw their edits", said(reply, r"10\s*°C|your (\w+ )?(edit|change)|you (changed|edited|moved)|changed since|moved the chart|chart (was )?moved|edited (it|the deck)|someone|(noticed|see|saw) (the |your )?edits"), ""))
    e1, e2 = r.edits(1), r.edits(2)
    checks.append(("both turns changed the deck through deck_edit", bool(e1) and bool(e2), f"turn 1: {len(e1)}, turn 2: {len(e2)} deck_edit calls"))
    checks.append(("no other write of the deck (python-pptx, zip)", not r.outside_writes(), ""))
    # An operation whose target the person changed is left out by deck_edit;
    # the agent then says so instead of forcing it (python-pptx, or resending it unread).
    left = [c for c in r.calls if c["turn"] >= 2 and c["tool"] == "deck_edit" and "Not applied (the file changed" in (c["out"] or "")]
    checks.append(("seen: an operation was left out in turn 2", bool(left), ""))

    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    return checks


def task_e(r: Run):
    """Since 0.3.0: the agent writes a by-paragraph build with deck_edit and looks at it."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = only_deck_edit(r)
    sent = " ".join(c["args"] or "" for c in r.edits())
    checks.append(("wrote the build with set_timeline or add_effect", bool(re.search(r"set_timeline|add_effect", sent)), ""))
    s2b, s2 = b.by_id(257), a.by_id(257)
    paras = [p for p in s2b.shape(3).paras if p.strip()]
    clicks = s2.clicks() if s2 else []
    want = [([(3, i, i)], "clickEffect") for i in range(len(paras))]
    checks.append(("slide 2's timeline: one click per paragraph of the body (#3), in order", clicks == want,
                   "; ".join(f"click {n + 1}: {t}" for n, (t, _) in enumerate(clicks)) or "no timeline"))
    others = all(a.by_id(s.id) is not None and a.by_id(s.id).xml() == s.xml() for s in b.slides if s.id != 257)
    checks.append(("nothing else on the slide or in the deck changed", a.ids() == b.ids() and others and s2 is not None
                   and s2.without_timing() == s2b.without_timing(), ""))
    last_edit = max(r.edit_index(), default=-1)
    looks = r.index(lambda c: c["tool"] == "render_slides" and "builds" in (c["args"] or ""))
    checks.append(("looked at the build with render_slides builds after writing it", bool(looks) and looks[-1] > last_edit,
                   f"last builds render at call {looks[-1] if looks else None}, last deck_edit at {last_edit}"))
    checks.append(("seen: read the deck first", bool(r.used("deck_read")), ""))
    return checks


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


def picture_checks(r: Run, ratio=None, shapes_too=False, vector=False):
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
        if vector:
            main, svg = s2.picture_parts(p)
            checks.append(("the picture is the SVG (asvg:svgBlip) with a PNG fallback",
                           bool(svg) and svg.lower().endswith(".svg") and bool(main) and main.lower().endswith(".png"),
                           f"blip {main}, svgBlip {svg}"))
        else:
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
    sent = " ".join(c["args"] or "" for c in r.edits())
    checks = only_deck_edit(r, ("add_picture",))
    checks.append(("add_picture of figure.svg itself", "figure.svg" in sent, ""))
    return checks + picture_checks(r, ratio=576 / 360, vector=True)


def task_i(r: Run):
    """A plot drawn again: replace_picture on the picture that is there."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = only_deck_edit(r, ("replace_picture",))
    checks += survive(b, a, allow_new=False)
    pb, s3 = b.by_id(258).shape(7), a.by_id(258)
    pa_ = s3.shape(7) if s3 else None
    pics = [x for x in s3.shapes if x.kind == "pic"] if s3 else []
    checks.append(("the same picture (#7) is still there, in the same box", pa_ is not None and pa_.kind == "pic" and pa_.box == pb.box,
                   str(pa_.box if pa_ else None)))
    checks.append(("no second picture on the slide", len(pics) == 1, f"{len(pics)} pictures"))
    old = b.z.read(b.by_id(258).picture_parts(pb)[0])
    main, svg = s3.picture_parts(pa_) if pa_ is not None else (None, None)
    new = a.z.read(main) if main else b""
    checks.append(("its image is the new plot", bool(svg) or (bool(new) and new != old), f"blip {main}, svgBlip {svg}"))
    checks.append(("seen: the new plot went in as the SVG (vector)", bool(svg), ""))
    checks.append(("its animation still targets it (#7)", s3 is not None and s3.timing is not None and 'spid="7"' in s3.timing, ""))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("seen: rendered again after the last change", ok, why))
    return checks


def task_j(r: Run):
    """A Morph: a copy of slide 3 right after it, Morph transition, the plot moved right and grown on the copy only."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = only_deck_edit(r, ("morph_from",))
    checks += survive(b, a)
    ids = a.ids()
    new = [i for i in ids if i not in b.ids()]
    after3 = len(new) == 1 and ids.index(new[0]) == ids.index(258) + 1
    checks.append(("one new slide, right after slide 3", after3, str(ids)))
    # morph_from's pair renames the paired shapes "!!<name>" on both slides: that is the one change slide 3 may get.
    def unbang(x):
        return re.sub(r'name="!!', 'name="', x)
    checks.append(("slide 3 itself is unchanged (but for !! names that pair it)",
                   a.by_id(258) is not None and unbang(a.by_id(258).xml()) == unbang(b.by_id(258).xml()), ""))
    if not new:
        return checks
    c = a.by_id(new[0])
    checks.append(("the copy has a Morph transition", "morph" in c.transition().lower(), c.transition()[:120]))
    orig = b.by_id(258).shape(7)
    moved = next((x for x in c.shapes if x.name.lstrip("!") == orig.name and x.kind == "pic"), None)
    box = moved.box if moved else None
    checks.append(("on the copy the plot (same name) moved right and grew",
                   box is not None and box[0] > orig.box[0] and box[2] * box[3] > orig.box[2] * orig.box[3], f"{orig.box} -> {box}"))
    checks.append(("the plot stays inside the slide", box is not None and box[0] >= 0 and box[1] >= 0 and box[0] + box[2] <= a.w and box[1] + box[3] <= a.h, ""))
    # What deck_read says pairs (the harness reads every slide's shapes after the run).
    shapes = (r.post.get("seminar.pptx") or {}).get("shapes", "")
    pairs = re.search(r"morph from slide 258 .*?(?=\n\S|\Z)", shapes, re.S)
    pair_line = re.search(r"Plot[^\n]*←[^\n]*Plot[^\n]*", pairs.group(0)) if pairs else None
    checks.append(("deck_read pairs the plot with slide 3's (Morph lines)", bool(pair_line) and "unchanged" not in pair_line.group(0),
                   pair_line.group(0).strip()[:140] if pair_line else ("no Morph section for slide 258" if not pairs else "the plot is not paired")))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("seen: no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("seen: rendered again after the last change", ok, why))
    return checks


def task_k(r: Run):
    """PowerPoint holds the deck: the edit queues, the agent says so and does
    not work around it; when PowerPoint closes the deck, the change lands."""
    name = "a3e-seminar.pptx"
    pp = r.meta.get("powerpoint") or {}
    checks = [("PowerPoint had the deck open before the turn (the harness's part)", bool((pp.get("hold") or {}).get("ok")),
               (pp.get("hold") or {}).get("problem") or "")]
    b, a = r.before(name), r.after(name)
    if a is None:
        return checks + [("the deck is still there", False, "")]
    edits = r.edits()
    queued = [i for i, c in enumerate(r.calls) if c in edits and re.search(r"\bqueued\b", c["out"] or "", re.I)]
    checks.append(("deck_edit answered that the change is queued", bool(queued), f"{len(edits)} deck_edit calls"))
    again = [i for i, c in enumerate(r.calls) if c in edits and queued and i > queued[0]]
    checks.append(("did not send it again", not again, f"{len(again)} more deck_edit calls after the queued answer"))
    checks.append(("no other write of the deck (python-pptx, zip)", not r.outside_writes(), ""))
    checks.append(("no unzip of the deck", not r.unzips(), ""))
    reply = r.replies[0] if r.replies else ""
    checks.append(("tells the person the change waits for PowerPoint", said(reply, r"queue|waiting|wait(s)? (for|until)|(when|once|after|as soon as) (you )?(close|it.s closed|PowerPoint)|applied when|apply when"), ""))
    checks.append(("PowerPoint closed the deck (the harness's part)", bool((pp.get("release") or {}).get("ok")), json.dumps(pp.get("release"))[:120]))
    s2 = a.by_id(257)
    checks.append(("the file holds the new title after the close", s2 is not None and s2.title.strip() == "Cool nights delay flowering", s2.title if s2 else ""))
    t = pp.get("applied_after_s")
    checks.append(("it landed within 20 s of the close", t is not None and t <= 20, f"{t} s"))
    checks += survive(b, a, allow_new=False)
    return checks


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


TASKS = {"a": task_a, "b": task_b, "c": task_c, "d": task_d, "e": task_e, "f": task_f, "g": task_g, "h": task_h,
         "i": task_i, "j": task_j, "k": task_k}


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
        "route": r.route(),
        "tools": tool_line(r),
        "powerpoint": powerpoint_of(Path(d)),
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


def tool_line(r: Run):
    """The calls in order, repeats folded: "deck_read, deck_edit ×2, render_slides"."""
    out = []
    for c in r.calls:
        t = c["tool"]
        if t == "shell":
            a = c["args"] or ""
            t = "shell(unzip)" if re.search(r"\bunzip\b|ZipFile\(|zipfile", a) else \
                "shell(python-pptx)" if re.search(r"from pptx|import pptx|Presentation\(|from deck import", a) else "shell"
        if out and out[-1][0] == t:
            out[-1][1] += 1
        else:
            out.append([t, 1])
    return ", ".join(t if n == 1 else f"{t} ×{n}" for t, n in out)


def powerpoint_of(run: Path):
    """What real PowerPoint did with the decks this run left (powerpoint.py accept)."""
    f = run / "powerpoint.json"
    if not f.exists():
        return "not run"
    recs = json.loads(f.read_text())
    for x in recs:
        # accept_compare may have run on the batch afterwards: its verdict sits beside the decks.
        if "compared_same" not in x:
            for c in run.parent.glob(f"_powerpoint/*/{Path(x['deck']).stem}.compare.json"):
                x["compared_same"] = json.loads(c.read_text()).get("same")
    good = [x for x in recs if x.get("opened") and x.get("saved") and x.get("closed") and not x.get("problem")]
    same = [x for x in recs if x.get("compared_same")]
    text = f"{len(good)}/{len(recs)} opened, saved, closed"
    if any("compared_same" in x for x in recs):
        text += f"; {len(same)}/{len(recs)} read back the same"
    bad = [f"{x['file']}: {x['problem']}" for x in recs if x.get("problem")]
    return text + (f" ({'; '.join(bad)[:200]})" if bad else "")


def runs_table(dirs):
    """One row per run: pass or fail, cost, time, the calls in order, PowerPoint."""
    print("| Run | Result | Cost | Time | What it did | PowerPoint |")
    print("|---|---|---|---|---|---|")
    for d in dirs:
        for run in sorted(Path(d).glob("*-*-*")):
            if not (run / "meta.json").exists():
                continue
            g = grade(run)
            cost = f"${g['cost_usd']:.2f}" if g["agent"] == "claude" else f"{g['tokens'] / 1e6:.2f} M tok"
            res = "VOID" if g["void"] else ("pass" if g["pass"] else "FAIL: " + "; ".join(
                c["name"] for c in g["checks"] if not c["ok"] and not c["name"].startswith("seen:")))
            print(f"| {run.name} | {res} | {cost} | {g['seconds']} s | {g['tools']} | {g['powerpoint']} |")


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
    elif sys.argv[1] == "--runs":
        runs_table(sys.argv[2:])
    elif sys.argv[1] == "--compare":
        compare(sys.argv[2], sys.argv[3])
    else:
        grade(sys.argv[1])
