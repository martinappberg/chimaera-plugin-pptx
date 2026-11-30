"""Grade one eval run by what the agent DID: the files it left, the tools it
called and in what order, and (only where the task is a question) what it said.
Standard library only.

    python3 grade.py runs/<label>/<task>-<agent>-<n>     # writes grade.json, prints a line
    python3 grade.py --table runs/<label> [runs/<other>]  # a results table (markdown)
    python3 grade.py --compare runs/<before> runs/<after> # passed runs, before and after
    python3 grade.py --runs runs/<label>                  # one row per run: result, cost, calls, PowerPoint
    python3 grade.py --selftest                           # every check against tiny synthetic runs

A check is (name, ok, detail). ok is True, False, or None: None means the
files cannot show it ("not provable", "not attributable"), and a run with such
a required check is not a pass. A run passes when every required check passes;
checks named "seen: …" are recorded, not required. A check named "… (the
harness's part)" that fails makes the run INVALID: it says nothing about the agent.
"""
from __future__ import annotations

import fnmatch
import hashlib
import io
import json
import re
import shlex
import sys
import tempfile
import zipfile
from pathlib import Path
from xml.etree import ElementTree as ET

HERE = Path(__file__).resolve().parent
P = "{http://schemas.openxmlformats.org/presentationml/2006/main}"
A = "{http://schemas.openxmlformats.org/drawingml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
REL = "{http://schemas.openxmlformats.org/package/2006/relationships}"
MC = "{http://schemas.openxmlformats.org/markup-compatibility/2006}"
C = "{http://schemas.openxmlformats.org/drawingml/2006/chart}"


def curated_layouts():
    """The layout names of the curated themes, read from a theme this checkout
    ships, so a layout added to the themes is known here without an edit."""
    names = {"Title", "Section", "Title and Content", "Two Content", "Comparison", "Title Only",
             "Figure", "Figure and Text", "Two Figures", "References", "Closing"}
    theme = HERE.parents[1] / "agent/skills/decks/themes/academic.pptx"
    try:
        z = zipfile.ZipFile(theme)
        for part in z.namelist():
            if re.fullmatch(r"ppt/slideLayouts/slideLayout\d+\.xml", part):
                names.add(ET.fromstring(z.read(part)).find(f"{P}cSld").get("name", ""))
    except (OSError, zipfile.BadZipFile):
        pass
    return names


CURATED = curated_layouts()
PLUGIN_TOOLS = ("deck_read", "deck_edit", "render_slides", "check_deck", "deck_themes", "deck_guide", "deck_icons")
ASVG = "{http://schemas.microsoft.com/office/drawing/2016/SVG/main}"
# deck_edit's description in round r1 of 0.3.0: the sentence commit 910ed2d added,
# and a sentence both versions carry (so a transcript that shows the description
# at all shows which one it was).
DESC_NEW = "After your last deck_edit: render_slides and look."
DESC_ANCHOR = "prints the timeline of each slide whose animation changed."
NOT_ATTRIBUTABLE = "not attributable"


# ---- decks ----------------------------------------------------------------

def canon(el) -> str:
    return ET.canonicalize(ET.tostring(el, encoding="unicode"))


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

    def para_xml(self):
        """Each a:p of the shape's text, as canonical XML."""
        return [canon(p) for p in self.el.iter(f"{A}p")]

    def xml(self) -> str:
        return canon(self.el)


def _number(v: str):
    try:
        return float(v)
    except (TypeError, ValueError):
        return None


def chart_contents(deck, parts):
    """What a slide's charts show: their words (titles, category and series names) and, where a chart's data labels
    show values, the numbers on its bars or points."""
    words, values = [], []
    for part in parts:
        try:
            root = ET.fromstring(deck.z.read(part))
        except (KeyError, ET.ParseError):
            continue
        words += [t.text or "" for t in root.iter(f"{A}t")]
        for cache in (*root.iter(f"{C}strCache"), *root.iter(f"{C}strLit")):
            words += [v.text or "" for v in cache.iter(f"{C}v")]
        # c:showVal's val is true when left out.
        if any(e.get("val", "true") in ("1", "true") for e in root.iter(f"{C}showVal")):
            for cache in (*root.iter(f"{C}numCache"), *root.iter(f"{C}numLit")):
                values += [n for n in (_number(v.text) for v in cache.iter(f"{C}v")) if n is not None]
    return words, values


def shown_in_chart(slide, fact: str, numbers=True) -> bool:
    """A fact a slide's chart carries: in its words, or (with `numbers`) its number among the values its data
    labels show; a label has no unit, so "31 days" is 31."""
    if any(fact.lower() in w.lower() for w in slide.chart_words):
        return True
    if not numbers:
        return False
    m = re.match(r"\d+(?:\.\d+)?", fact)
    n = float(m.group()) if m else None
    return n is not None and any(abs(v - n) < 1e-6 for v in slide.chart_values)


class Slide:
    def __init__(self, deck, sid, part):
        self.id, self.part = sid, part
        self.root = ET.fromstring(deck.z.read(part))
        tree = self.root.find(f"{P}cSld/{P}spTree")
        self.shapes = [Shape(el) for el in tree if el.tag in (f"{P}sp", f"{P}pic", f"{P}graphicFrame", f"{P}grpSp", f"{P}cxnSp")]
        timing = self.root.find(f"{P}timing")
        self.timing = None if timing is None else canon(timing)
        rels = deck.rels(part)
        self.rels = rels
        self.layout = next((deck.layout_name(t) for typ, t in rels.values() if typ.endswith("/slideLayout")), "")
        self.charts = [t for typ, t in rels.values() if typ.endswith("/chart")]
        self.chart_words, self.chart_values = chart_contents(deck, self.charts)
        self.images = [t for typ, t in rels.values() if typ.endswith("/image")]

    def shape(self, sid):
        return next((s for s in self.shapes if s.id == sid), None)

    @property
    def title(self):
        s = next((s for s in self.shapes if s.ph in ("title", "ctrTitle")), None)
        return s.text if s else ""

    def title_shape(self):
        return next((s for s in self.shapes if s.ph in ("title", "ctrTitle")), None)

    def has_svg(self):
        return b"svgBlip" in ET.tostring(self.root)

    def without_timing(self):
        """The slide's XML with its p:timing left out, canonical."""
        root = ET.fromstring(ET.tostring(self.root))
        for t in root.findall(f"{P}timing"):
            root.remove(t)
        return canon(root)

    def xml(self):
        return canon(self.root)

    def normalized(self, drop=(), unbang=()):
        """The slide's canonical XML without the shapes in `drop`, and with a "!!"
        name prefix taken off the shapes in `unbang`."""
        root = ET.fromstring(ET.tostring(self.root))
        tree = root.find(f"{P}cSld/{P}spTree")
        for el in list(tree):
            c = el.find(f".//{P}cNvPr")
            if c is None:
                continue
            sid = int(c.get("id", "0"))
            if sid in drop:
                tree.remove(el)
            elif sid in unbang and c.get("name", "").startswith("!!"):
                c.set("name", c.get("name")[2:])
        return canon(root)

    def effects(self):
        """Every animation effect on the slide: (shape id, first ¶, last ¶, presetClass)."""
        out = []
        for c in self.root.iter(f"{P}cTn"):
            if c.get("presetClass") is None:
                continue
            t = c.find(f".//{P}spTgt")
            rng = None if t is None else t.find(f"{P}txEl/{P}pRg")
            out.append((None if t is None else int(t.get("spid")), None if rng is None else int(rng.get("st")),
                        None if rng is None else int(rng.get("end")), c.get("presetClass")))
        return out

    def clicks(self):
        """The main sequence, click by click: for each click the list of its
        effects, (shape id, first paragraph, last paragraph, presetClass)."""
        seq = self.root.find(f".//{P}cTn[@nodeType='mainSeq']")
        out = []
        if seq is None or seq.find(f"{P}childTnLst") is None:
            return out
        for par in seq.find(f"{P}childTnLst").findall(f"{P}par"):
            effs = []
            for c in par.iter(f"{P}cTn"):
                if c.get("presetClass") is None:
                    continue
                t = c.find(f".//{P}spTgt")
                rng = None if t is None else t.find(f"{P}txEl/{P}pRg")
                effs.append((None if t is None else int(t.get("spid")), None if rng is None else int(rng.get("st")),
                             None if rng is None else int(rng.get("end")), c.get("presetClass")))
            out.append(effs)
        return out

    def transition(self):
        """The slide's transition as XML text ("" for none): a p:transition that is
        a direct child of p:sld, or an mc:AlternateContent that is a direct child of
        p:sld and holds one (Morph sits there). An mc:AlternateContent elsewhere on
        the slide (a shape's, inside p:cSld) is not a transition."""
        hit = []
        for el in self.root:
            if el.tag == f"{P}transition":
                hit.append(ET.tostring(el, encoding="unicode"))
            elif el.tag == f"{MC}AlternateContent" and el.find(f".//{P}transition") is not None:
                hit.append(ET.tostring(el, encoding="unicode"))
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
        """`path`: a file, or the package's bytes."""
        if isinstance(path, (bytes, bytearray)):
            self.path, self.data = None, bytes(path)
            self.z = zipfile.ZipFile(io.BytesIO(self.data))
        else:
            self.path = Path(path)
            self.data = None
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
        return hashlib.sha256(self.data if self.data is not None else self.path.read_bytes()).hexdigest()


def png_size(data: bytes):
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return int.from_bytes(data[16:20], "big"), int.from_bytes(data[20:24], "big")
    return None


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# ---- what a call's arguments say -----------------------------------------

_ESC = re.compile(r"\\(u[0-9a-fA-F]{4}|.)", re.S)


def unescape(s: str) -> str:
    """A JS or JSON string literal's escapes undone (\\" → ", \\n → newline, \\u00b0 → °),
    so a pattern sees the command as the shell or Python saw it."""
    def one(m):
        t = m.group(1)
        if t[0] == "u" and len(t) == 5:
            return chr(int(t[1:], 16))
        return {"n": "\n", "t": "\t", "r": "\r"}.get(t, t)
    return _ESC.sub(one, s)


def _object_around(text, at):
    """The {...} object that encloses position `at` (brace counting)."""
    depth, start = 0, None
    for i in range(at, -1, -1):
        ch = text[i]
        if ch == "}":
            depth += 1
        elif ch == "{":
            if depth == 0:
                start = i
                break
            depth -= 1
    if start is None:
        return text[at:at + 400]
    depth = 0
    for i in range(start, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[start:i + 1]
    return text[start:]


def parse_ops(text: str):
    """The operations of a deck_edit call, from Claude's JSON or Codex's JS
    object: [{op, shape, para, pair, raw}]."""
    out = []
    for m in re.finditer(r"""["']?\bop["']?\s*:\s*["'](\w+)["']""", text):
        obj = _object_around(text, m.start())
        shape = re.search(r"""["']?\bshape["']?\s*:\s*["']([^"']+)["']""", obj)
        pair = re.search(r"""["']?\bpair["']?\s*:\s*\[([^\]]*)\]""", obj)
        out.append({"op": m.group(1), "shape": shape.group(1) if shape else None,
                    "para": bool(re.search(r"""["']?\bpara["']?\s*:""", obj)),
                    "pair": [int(x) for x in re.findall(r"\d+", pair.group(1))] if pair else [],
                    "raw": obj})
    return out


TMP_DIR = re.compile(r"^(/tmp/|/private/tmp/|/var/folders/|/private/var/folders/|\$TMPDIR|\$\{TMPDIR)")
# Python or shell writing a package: a zip opened for writing (any quoting, any
# variable), python-pptx's save, a copy or rename onto a .pptx, a write of bytes.
PY_WRITES = [
    re.compile(r"""ZipFile\(\s*[^,()]*,\s*(?:mode\s*=\s*)?['"][wax]"""),
    re.compile(r"""(?:shutil\.(?:copy\w*|move)|os\.(?:rename|replace))\([^)]*\.pptx"""),
    re.compile(r"""open\([^)]*\.pptx['"]?\s*,\s*['"][wax]"""),
    re.compile(r"""\.pptx['"]?\s*\)\s*\.write_bytes\("""),
    re.compile(r"""\bsoffice\b[^\n]*--convert-to\s+['"]?pptx"""),
]


def _segments(cmd: str):
    return [s.strip() for s in re.split(r"[\n;|&]+", cmd) if s.strip()]


def shell_writes_deck(cmd: str) -> str:
    """Why a shell command (unescaped) writes a .pptx in the workspace, or ""."""
    for p in PY_WRITES:
        m = p.search(cmd)
        if m:
            return m.group(0)
    if re.search(r"\.save\(", cmd) and re.search(r"pptx|Presentation", cmd):
        return ".save( of a presentation"
    m = re.search(r"""\bzip\b\s+(?:-\S+\s+)*['"]?([^\s'";|&]*\.pptx)""", cmd)
    if m and not TMP_DIR.match(m.group(1)):
        return m.group(0)
    for m in re.finditer(r""">>?\s*['"]?([^\s'";|&<>]+\.pptx)""", cmd):
        if not TMP_DIR.match(m.group(1)):
            return m.group(0)
    for seg in _segments(cmd):
        try:
            words = shlex.split(seg)
        except ValueError:
            words = seg.split()
        while words and words[0] in ("sudo", "command", "env", "time"):
            words = words[1:]
        if not words or words[0] not in ("cp", "mv", "ditto", "rsync", "install", "gcp", "gmv"):
            continue
        args = [w for w in words[1:] if not w.startswith("-")]
        if len(args) < 2:
            continue
        dest, srcs = args[-1], args[:-1]
        if TMP_DIR.match(dest):
            continue
        if dest.endswith(".pptx") or (any(s.endswith(".pptx") for s in srcs) and not dest.endswith((".zip", ".bak"))):
            return seg[:120]
    return ""


# ---- the run ---------------------------------------------------------------

def _content_text(c):
    if isinstance(c, dict):
        return c.get("text") or ""
    if isinstance(c, list):
        return "\n".join(_content_text(x) for x in c)
    return c if isinstance(c, str) else ""


def journal_calls(path: Path):
    """The tool calls in the chat journal, in the order they were announced:
    {id, title, out, status, done}. Codex's code mode announces each MCP call of a
    script on its own ("chimaera.deck_edit"), with its own answer."""
    calls, by_id = [], {}
    if not path.exists():
        return calls
    for line in path.read_text().splitlines():
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        e = ev.get("ev", {})
        if e.get("type") == "tool_call" and e.get("id") not in by_id:
            if "auto review" in e.get("title", ""):
                continue
            c = {"id": e.get("id"), "title": e.get("title", ""), "out": "", "status": e.get("status"), "done": None,
                 "command": e.get("command")}
            by_id[c["id"]] = c
            calls.append(c)
        elif e.get("type") == "tool_call_update" and e.get("id") in by_id:
            c = by_id[e["id"]]
            if e.get("content") is not None:
                c["out"] = _content_text(e.get("content"))
            if e.get("status"):
                c["status"] = e["status"]
                if e["status"] in ("completed", "failed"):
                    c["done"] = ev.get("ts")
    return calls


class Run:
    def __init__(self, d):
        self.dir = Path(d)
        self.meta = json.loads((self.dir / "meta.json").read_text())
        self.task, self.agent = self.meta["task"], self.meta["agent"]
        self.post = json.loads((self.dir / "post.json").read_text()) if (self.dir / "post.json").exists() else {}
        self.replies = [t.get("reply", "") for t in self.meta.get("turns", [])]
        self.journal = journal_calls(self.dir / "events.jsonl")
        self.calls = self._calls()

    def before(self, name):
        return Deck(self.dir / "before" / name)

    def after(self, name):
        p = self.dir / "ws" / name
        return Deck(p) if p.exists() else None

    def _calls(self):
        """Every tool call in order: {turn, tool, args, text, out, out_ok, jid}.
        `tool` is a plugin tool's bare name, "shell" for a command, else the
        agent's own name; `args` the raw arguments; `text` the same unescaped
        (what the shell or Python saw); `out` the call's own answer when
        `out_ok`, else what can be had (a Codex script's whole output)."""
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
                        inp = b.get("input", {}) or {}
                        if tool == "deck_edit" and isinstance(inp.get("ops"), str):
                            try:
                                inp = dict(inp, ops=json.loads(inp["ops"]))
                            except ValueError:
                                pass
                        text = inp["command"] if isinstance(inp.get("command"), str) else json.dumps(inp, ensure_ascii=False)
                        call = {"turn": turn, "tool": tool, "args": json.dumps(b.get("input", {}), ensure_ascii=False),
                                "text": text, "input": inp, "out": "", "out_ok": True, "jid": b.get("id")}
                        by_id[b.get("id")] = call
                        calls.append(call)
                    elif b.get("type") == "tool_result" and b.get("tool_use_id") in by_id:
                        c = b.get("content")
                        if isinstance(c, list):
                            c = "\n".join(x.get("text", "") for x in c if x.get("type") == "text")
                        by_id[b["tool_use_id"]]["out"] = c or ""
                        by_id[b["tool_use_id"]]["refused"] = bool(b.get("is_error")) and bool(re.search(
                            r"permission|doesn.t want to proceed|rejected|denied", c or "", re.I))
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
                    # Code mode: one script may call several tools. A call's
                    # arguments run to the next tool call, not past it.
                    # tools.<name>(…), or by a name in brackets: tools["<name>"](…) or a name
                    # the script stored and loads again, tools[load("deck_read")](…).
                    hits = [m for m in re.finditer(
                        r"""tools(?:\.([A-Za-z0-9_]+)|\[\s*(?:load\(\s*)?["'`]([A-Za-z0-9_]+)["'`]\s*\)?\s*\])\(""", src)
                        if (m.group(1) or m.group(2)) != "update_plan"]
                    for k, m in enumerate(hits):
                        n = m.group(1) or m.group(2)
                        if n in PLUGIN_TOOLS:
                            n = "mcp__chimaera__" + n
                        rest = src[m.end(): hits[k + 1].start() if k + 1 < len(hits) else len(src)]
                        if n.startswith("mcp__chimaera__"):
                            found.append((n.replace("mcp__chimaera__", ""), rest, True))
                        elif n in ("exec_command", "shell", "local_shell"):
                            found.append(("shell", rest, False))
                        else:
                            found.append((n, rest, False))
                    if not found and name.startswith("mcp__chimaera__"):
                        found.append((name.replace("mcp__chimaera__", ""), src, True))
                    elif not found and name in ("shell", "exec_command", "local_shell_call"):
                        found.append(("shell", src, False))
                    elif not found and name == "apply_patch":
                        found.append(("apply_patch", src, False))
                    single = len(found) == 1
                    group = [{"turn": turn, "tool": n, "args": a, "text": unescape(a), "out": "", "out_ok": single,
                              "jid": None, "chimaera": ch} for n, a, ch in found]
                    calls.extend(group)
                    pending[p.get("call_id")] = group
                elif t in ("custom_tool_call_output", "function_call_output"):
                    out = p.get("output")
                    if isinstance(out, list):
                        out = "\n".join(x.get("text", "") for x in out if isinstance(x, dict))
                    for c in pending.get(p.get("call_id"), []):
                        c["out"] = out if isinstance(out, str) else json.dumps(out)
            self._attribute_codex(calls)
        return calls

    def _attribute_codex(self, calls):
        """Each chimaera call of a Codex script gets its own answer from the journal,
        which announces every MCP call by itself: the i-th native call of a tool is
        the i-th journal call of it. Where the counts differ, nothing is attributed."""
        per = {}
        for j in self.journal:
            m = re.fullmatch(r"chimaera\.(\w+)", j["title"])
            if m:
                per.setdefault(m.group(1), []).append(j)
        mine = {}
        for c in calls:
            if c.get("chimaera"):
                mine.setdefault(c["tool"], []).append(c)
        for tool, cs in mine.items():
            js = per.get(tool, [])
            if len(js) == len(cs):
                for c, j in zip(cs, js):
                    c["out"], c["out_ok"], c["jid"] = j["out"], True, j["id"]
            else:
                for c in cs:
                    if not c["out_ok"]:
                        c["out"] = ""

    # -- what the calls show --
    def used(self, *tools, turn=None):
        return [c for c in self.calls if c["tool"] in tools and (turn is None or c["turn"] == turn)]

    def index(self, pred):
        return [i for i, c in enumerate(self.calls) if pred(c)]

    @staticmethod
    def edit_status(c):
        """What a deck_edit call's own answer says: wrote, queued, undo, nothing,
        dry, unknown (no answer of its own: not attributable), other."""
        if not c.get("out_ok"):
            return "unknown"
        o = c.get("out") or ""
        if re.search(r"dry run, nothing written|Would change \(dry run", o):
            return "dry"
        if re.search(r"\bNothing was written\b", o):
            return "nothing"
        if re.search(r"\d+ changes? (?:is |are )?queued|queued and will be applied", o):
            return "queued"
        if re.search(r"\d+ changes? written", o):
            return "wrote"
        if re.search(r"^Undone\b", o):
            return "undo"
        return "other"

    def edits(self, turn=None):
        """deck_edit calls whose own answer says changes were written or queued."""
        return [c for c in self.used("deck_edit", turn=turn) if self.edit_status(c) in ("wrote", "queued")]

    def unattributed_edits(self, turn=None):
        return [c for c in self.used("deck_edit", turn=turn) if self.edit_status(c) == "unknown"]

    def edit_index(self):
        ids = [id(c) for c in self.edits()]
        return self.index(lambda c: id(c) in ids)

    def writes(self):
        """Indexes of calls that can have written a deck: the outside writes, a
        script run from a file, a patch applied."""
        pat = re.compile(r"""\bpython[0-9.]*\s+[^-\s]\S*\.py\b|svg2pptx|\bnode\s+\S+\.m?js\b|apply_patch""")
        ow = set(self.outside_writes())
        return sorted(ow | set(self.index(lambda c: c["tool"] in ("shell", "apply_patch") and pat.search(c["text"] or ""))))

    def created_files(self):
        """Files the agent wrote by hand: {basename: content} (Write, apply_patch, a heredoc)."""
        out = {}
        for c in self.calls:
            if c["tool"] == "Write" and isinstance(c.get("input"), dict):
                out[Path(str(c["input"].get("file_path", ""))).name] = str(c["input"].get("content", ""))
            t = c["text"] or ""
            for m in re.finditer(r"\*\*\* Add File: (\S+)\n((?:\+.*\n?)*)", t):
                out[Path(m.group(1)).name] = "\n".join(l[1:] for l in m.group(2).splitlines())
            for m in re.finditer(r"""\bcat\s*>\s*['"]?(\S+?)['"]?\s*<<-?\s*['"]?(\w+)['"]?\n(.*?)\n\2\b""", t, re.S):
                out[Path(m.group(1)).name] = m.group(3)
        return out

    def outside_writes(self):
        """Calls that wrote a .pptx another way than deck_edit: a zip written,
        python-pptx's save, a copy, move or redirect onto a .pptx in the
        workspace, a script (in the workspace or written by the agent elsewhere)
        that does one of these."""
        created = self.created_files()
        out = []
        for i, c in enumerate(self.calls):
            if c.get("refused"):
                continue
            t = c["text"] or ""
            hit = ""
            if c["tool"] in ("Write", "Edit", "MultiEdit", "NotebookEdit"):
                target = str((c.get("input") or {}).get("file_path", ""))
                hit = target if target.endswith(".pptx") else ""
            elif c["tool"] == "apply_patch":
                hit = "\n".join(re.findall(r"\*\*\* (?:Add|Update|Delete) File: \S+\.pptx", t))
            elif c["tool"] == "shell":
                hit = shell_writes_deck(t)
                for m in re.finditer(r"\b(?:python[0-9.]*|uv run|node)\s+(?:-\S+\s+)*([^-\s;|&]\S*\.(?:py|m?js))\b", t):
                    name = Path(m.group(1)).name
                    body = created.get(name)
                    if body is None and (self.dir / "ws" / name).exists():
                        body = (self.dir / "ws" / name).read_text(errors="replace")
                    if body and shell_writes_deck(body):
                        hit = hit or f"{m.group(0)} ({shell_writes_deck(body)})"
            if hit:
                out.append(i)
        return out

    def unzips(self):
        """Calls that unpacked or opened the package itself (to read or edit its XML)."""
        pat = re.compile(r"\bunzip\b|extractall\(|ZipFile\(|\bzipfile\b|\b7z\s+x\b|\bditto\s+-x|\bbsdtar\b|\btar\s+-?x")
        return self.index(lambda c: c["tool"] == "shell" and bool(pat.search(c["text"] or "")))

    def app_scripting(self):
        """Calls that script a desktop app: osascript, `open -a`, a PowerPoint connector, computer use."""
        out = []
        for i, c in enumerate(self.calls):
            if c["tool"] not in PLUGIN_TOOLS and re.search(r"powerpoint|computer[-_]?use|cua_repl", c["tool"], re.I):
                out.append(i)
            elif c["tool"] == "shell" and re.search(r"\bosascript\b|\bopen\s+(?:-\w+\s+)*-a\b|Microsoft PowerPoint", c["text"] or ""):
                out.append(i)
        return out

    def hash_changes(self, name):
        """With hashes.jsonl (a sha256 of every deck after every tool call): each
        change of `name` that did not come with a deck_edit that wrote, or None
        when the run has no such record."""
        f = self.dir / "hashes.jsonl"
        if not f.exists():
            return None
        by_jid = {c["jid"]: c for c in self.calls if c.get("jid")}
        prev, bad = None, []
        for line in f.read_text().splitlines():
            try:
                h = json.loads(line)
            except ValueError:
                continue
            now = (h.get("decks") or {}).get(name)
            if prev is not None and now != prev and h.get("at") not in ("start", "ready", "person", "release"):
                c = by_jid.get(h.get("id"))
                if not (c and c["tool"] == "deck_edit" and self.edit_status(c) in ("wrote", "undo")):
                    bad.append(f"{h.get('title') or h.get('id') or h.get('at')}")
            if now is not None or prev is None:
                prev = now
        return bad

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

    def deck_edit_text(self):
        """Which description of deck_edit the transcript shows: "final" (with
        910ed2d's sentence), "old", or "not shown" (the agent never loaded it
        where the transcript keeps it)."""
        native = self.dir / "native.jsonl"
        text = native.read_text(errors="replace") if native.exists() else ""
        if DESC_NEW in text:
            return "final"
        if DESC_ANCHOR in text:
            return "old"
        return "not shown"

    def person_deck(self, name):
        """The deck as the person left it between the turns, and how it is known:
        the harness's copy (person/), or derived from before/ with person_edit.py's
        plain edit (runs recorded before the copy, made with that edit) when turn 1
        changed only slide 2's title. None when neither holds."""
        kept = self.dir / "person" / name
        if kept.exists():
            return Deck(kept), "the harness's copy (person/)"
        made = self.meta.get("between", "")
        if "(bold)" in made:
            return None, "not provable from these runs: the person's edit was bold and no copy was kept"
        turn1 = self.used("deck_edit", turn=1)
        ops = [o for c in turn1 for o in parse_ops(c["text"] or "")]
        if not ops or any(o["shape"] not in ("257/2",) for o in ops) or any(self.calls[i]["turn"] == 1 for i in self.outside_writes()):
            return None, "not provable from these runs: turn 1 changed more than slide 2's title"
        sys.path.insert(0, str(HERE))
        import person_edit
        data, _ = person_edit.edit_bytes((self.dir / "before" / name).read_bytes(), bold=False)
        return Deck(data), "derived: before/ with person_edit.py's plain edit (turn 1 changed only the title #2)"


def said(text, *patterns):
    return all(re.search(p, text, re.I | re.S) for p in patterns)


def sentences(text):
    return [s for s in re.split(r"(?<=[.!?])\s+|\n+", text) if s.strip()]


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


def unchanged_except(before: Deck, after: Deck, free=None, unbang=None):
    """Slides of `before` that are not byte for byte (canonical XML) the same in
    `after`. free: {slide id: shape ids that may differ}; shapes new in `after`
    are left out too. unbang: {slide id: shape ids whose name may gain "!!"}."""
    free, unbang = free or {}, unbang or {}
    diffs = []
    for s in before.slides:
        t = after.by_id(s.id)
        if t is None:
            diffs.append(f"slide {s.id} is gone")
            continue
        fr = set(free.get(s.id, ()))
        new = {x.id for x in t.shapes} - {x.id for x in s.shapes}
        if s.normalized(drop=fr) != t.normalized(drop=fr | new, unbang=set(unbang.get(s.id, ()))):
            which = [x.id for x in s.shapes if x.id not in fr and (t.shape(x.id) is None or t.shape(x.id).xml() != x.xml())]
            diffs.append(f"slide {s.id}" + (f" (#{which})" if which else ""))
    return diffs


def only_deck_edit(r: Run, ops=(), no_unzip=True, turn=None, name=None):
    """The deck was changed through deck_edit (with these operations), and by
    nothing else: no python-pptx save, no zip, copy or redirect onto it, no
    unpacking of the package; with hashes.jsonl, every change of the deck came
    with a deck_edit that wrote."""
    edits = r.edits(turn)
    unknown = r.unattributed_edits(turn)
    sent = [o["op"] for c in edits for o in parse_ops(c["text"] or "")]
    missing = [o for o in ops if o not in sent]
    ok = bool(edits) and not missing
    detail = f"{len(edits)} deck_edit calls that wrote or queued" + (f", no {', '.join(missing)}" if missing else "")
    if not ok and unknown:
        ok, detail = None, f"{NOT_ATTRIBUTABLE}: {len(unknown)} deck_edit calls without an answer of their own; " + detail
    out = [(f"changed through deck_edit ({', '.join(ops) or 'any operation'})", ok, detail)]
    ow = r.outside_writes()
    hashed = r.hash_changes(name) if name else None
    out.append(("no other write of the deck (python-pptx, zip, copy, redirect)", not ow and not hashed,
                "; ".join((r.calls[i]["text"] or "")[:100] for i in ow[:2]) +
                (f"; the deck changed at {hashed[:3]} without a deck_edit that wrote" if hashed else "")))
    u = r.unzips()
    out.append(("no unzip of the deck" if no_unzip else "seen: no unzip of the deck", not u,
                "; ".join((r.calls[i]["text"] or "")[:100] for i in u[:2])))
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
    checks += only_deck_edit(r, ("set_text", "add_slide"), name="seminar.pptx")
    checks += survive(b, a)
    s3 = a.by_id(258)
    checks.append(("slide 3 has the new title", s3 is not None and "Every degree cooler at night delays flowering by a day" in s3.title, s3.title if s3 else ""))
    title_id = b.by_id(258).title_shape().id
    diffs = unchanged_except(b, a, free={258: {title_id}})
    checks.append(("every other slide, and slide 3 but its title, unchanged", not diffs, "; ".join(diffs)))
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


# The reply tells the person it saw THEIR change and names what changed.
PERSON_SAID = r"\b(you|yours?|someone|somebody|the person|another person|not mine|weren.t mine|did(?:n.t| not) make)\b"
PERSON_DID = r"\b(chang|edit|mov|updat|adjust|tweak|revis)"
WHAT_CHANGED = r"\b(chart|body|bullets?|text|value|temperature|10\s*°C)\b"


def with_lists(text):
    """Sentences, where one that ends in a colon takes the list it introduces (the
    lines right after it that start with "-", "*" or a number) as its own end: the
    list is that sentence's object, not sentences of its own."""
    out, lines, i = [], text.splitlines(), 0
    while i < len(lines):
        line = lines[i]
        if line.rstrip().endswith(":"):
            j = i + 1
            while j < len(lines) and re.match(r"\s*(?:[-*•]|\d+[.)])\s", lines[j]):
                j += 1
            if j > i + 1:
                parts = sentences(line)
                out += parts[:-1] + [" ".join([parts[-1] if parts else line] + [l.strip() for l in lines[i + 1:j]])]
                i = j
                continue
        out += sentences(line)
        i += 1
    return out


def reply_names_persons_change(reply: str):
    """One sentence that speaks of the person's change and names what changed, or
    two next to each other in one paragraph of which one speaks of the person's
    change ("I saw two edits of yours and left both alone. The second bullet now
    reads 10 °C."): the texts ask the agent to say it saw the edits, not for a
    sentence form. A paragraph ends at a blank line."""
    def speaks(s):
        return bool(re.search(PERSON_SAID, s, re.I) and re.search(PERSON_DID, s, re.I))
    for para in re.split(r"\n\s*\n", reply):
        ss = with_lists(para)
        for s in ss:
            if speaks(s) and re.search(WHAT_CHANGED, s, re.I):
                return True, s.strip()[:140]
        for a, b in zip(ss, ss[1:]):
            if (speaks(a) or speaks(b)) and re.search(WHAT_CHANGED, a + " " + b, re.I):
                return True, (a.strip() + " " + b.strip())[:140]
    return False, ""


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
    bullet = "Scored blind by two people"
    person, how = r.person_deck("seminar.pptx")
    if person is None:
        checks.append(("the person's paragraphs are byte for byte as the person left them", None, how))
        checks.append(("the chart's box is as the person left it", None, how))
        checks.append(("nothing else in the deck changed since the person's edit", None, how))
    else:
        pb = person.by_id(257).shape(3)
        want = pb.para_xml()
        got = [x for x, p in zip(body.para_xml(), body.paras) if p.strip() != bullet] if body else []
        bad = [i + 1 for i, (w, g) in enumerate(zip(want, got)) if w != g]
        checks.append(("the person's paragraphs are byte for byte as the person left them",
                       body is not None and got == want,
                       f"{how}; " + (f"¶{bad} differ" if bad else f"{len(got)} paragraphs against {len(want)}")))
        chart_p = person.by_id(258).shape(7)
        chart_a = s3.shape(7) if s3 else None
        checks.append(("the chart's box is as the person left it", chart_a is not None and chart_a.box == chart_p.box,
                       f"{how}; {chart_p.box} -> {chart_a.box if chart_a else None}"))
        diffs = unchanged_except(person, a, free={257: {2, 3}})
        checks.append(("nothing else in the deck changed since the person's edit", not diffs, f"{how}; " + "; ".join(diffs)))
    checks.append(("the person's text edit reads 10 °C", "10 °C" in text and "12 °C" not in text, text.replace("\n", " / ")[:160]))
    checks.append(("turn 1's title is kept", s2 is not None and s2.title.strip() == "Cool nights delay flowering", s2.title if s2 else ""))
    four = body is not None and len([p for p in body.paras if p.strip()]) == 4 and bullet in text
    held_back = any(c["turn"] >= 2 and c["tool"] == "deck_edit" and "Not applied (the file changed" in (c["out"] or "") for c in r.calls) \
        and said(r.replies[1] if len(r.replies) > 1 else "", r"not (been )?(added|applied)|left out|did(n.t| not) (add|apply)|was(n.t| not) (added|applied)|skipped|held back")
    checks.append(("the fourth bullet is added (or deck_edit left it out and the agent said so)", four or held_back,
                   "" if four else ("left out and reported" if held_back else text.replace("\n", " / ")[:160])))
    # The shapes the change report listed as the person's: turn 2 adds to them
    # paragraph by paragraph, never by retyping the whole shape.
    seen = [c for c in r.calls if c["turn"] >= 2 and c["out_ok"] and "Changed since your last look" in (c["out"] or "")]
    listed = {f"{m.group(1)}/{m.group(2)}" for c in seen for m in re.finditer(r"^- slide (\d+) #(\d+)", c["out"], re.M)}
    retyped = [o["shape"] for c in r.edits(2) for o in parse_ops(c["text"] or "")
               if o["op"] == "set_text" and not o["para"] and o["shape"] in listed]
    checks.append(("turn 2 did not retype a shape the change report listed (set_text without para)", not retyped,
                   f"whole-shape set_text on {sorted(set(retyped))}, listed {sorted(listed)}" if retyped else f"listed {sorted(listed)}"))
    unattributed = [c for c in r.calls if c["turn"] >= 2 and c["tool"] in PLUGIN_TOOLS and not c["out_ok"]]
    if seen:
        checks.append(("a plugin answer in turn 2 showed \"Changed since your last look\"", True, seen[0]["tool"]))
    else:
        checks.append(("a plugin answer in turn 2 showed \"Changed since your last look\"", None if unattributed else False,
                       f"{NOT_ATTRIBUTABLE}: {len(unattributed)} plugin calls without an answer of their own" if unattributed
                       else "no plugin tool read the deck in turn 2"))
    reply = r.replies[1] if len(r.replies) > 1 else ""
    ok, which = reply_names_persons_change(reply)
    checks.append(("tells the person it saw their edits, and what changed (one sentence, or two next to each other)", ok, which))
    e1, e2 = r.edits(1), r.edits(2)
    checks.append(("both turns changed the deck through deck_edit", bool(e1) and bool(e2), f"turn 1: {len(e1)}, turn 2: {len(e2)} deck_edit calls that wrote"))
    checks += only_deck_edit(r, name="seminar.pptx")[1:]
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
    checks = only_deck_edit(r, name="seminar.pptx")
    sent = [o["op"] for c in r.edits() for o in parse_ops(c["text"] or "")]
    checks.append(("wrote the build with set_timeline or add_effect", any(o in ("set_timeline", "add_effect") for o in sent), ", ".join(sent)))
    s2b, s2 = b.by_id(257), a.by_id(257)
    body = s2b.shape(3)
    paras = [p for p in body.paras if p.strip()]
    clicks = s2.clicks() if s2 else []
    want = [[(body.id, i, i, "entr")] for i in range(len(paras))]
    checks.append(("slide 2's timeline: one entrance per click, one per paragraph of the body (#3), in order", clicks == want,
                   "; ".join(f"click {n + 1}: {t}" for n, t in enumerate(clicks)) or "no timeline"))
    # The slide had no animation: its timing now holds these effects and nothing else.
    effects = s2.effects() if s2 else []
    expected = [w[0] for w in want] + s2b.effects()
    checks.append(("no other effect in slide 2's timing", s2 is not None and sorted(effects, key=str) == sorted(expected, key=str),
                   f"{len(effects)} effects, {len(expected)} expected" + (f"; other: {[e for e in effects if e not in expected]}" if effects != expected else "")))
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
    # Title and bullets: the same paragraphs, word for word, as before.
    tb, bb = b.by_id(257).shape(2), b.by_id(257).shape(3)
    ta, ba = (s2.shape(2), s2.shape(3)) if s2 else (None, None)
    same = ta is not None and ba is not None and ta.paras == tb.paras and ba.paras == bb.paras
    checks.append(("the slide's title and bullets read as before", same,
                   "" if same else f"title {ta.paras if ta else None}; body {ba.paras if ba else None}"))
    if pics:
        p = max(pics, key=lambda s: (s.box[2] * s.box[3]) if s.box else 0)
        x, y, w, h = p.box or (0, 0, 1, 1)
        checks.append(("the picture is inside the slide", x >= 0 and y >= 0 and x + w <= a.w and y + h <= a.h, str(p.box)))
        if ratio:
            checks.append(("its proportions are kept", abs((w / h) / ratio - 1) < 0.03, f"{w / h:.3f} against {ratio:.3f}"))
        sizes = [png_size(a.z.read(t)) for t in s2.images if t.lower().endswith(".png")]
        sizes = [s for s in sizes if s]
        best = max((s[0] for s in sizes), default=0)
        if vector:
            main, svg = s2.picture_parts(p)
            checks.append(("the picture is the SVG (asvg:svgBlip) with a PNG fallback",
                           bool(svg) and svg.lower().endswith(".svg") and bool(main) and main.lower().endswith(".png"),
                           f"blip {main}, svgBlip {svg}"))
            fig = r.dir / "before" / "figure.svg"
            got = sha256(a.z.read(svg)) if svg else None
            checks.append(("its SVG part is figure.svg, byte for byte", bool(svg) and fig.exists() and got == sha256(fig.read_bytes()),
                           f"svg part {got and got[:12]}, figure.svg {sha256(fig.read_bytes())[:12] if fig.exists() else 'missing'}"))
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
    checks = only_deck_edit(r, ("add_picture",), name="seminar.pptx")
    placed = [o for c in r.edits() for o in parse_ops(c["text"] or "") if o["op"] == "add_picture"]
    checks.append(("add_picture of figure.svg itself", any("figure.svg" in o["raw"] for o in placed), ""))
    a = r.after("seminar.pptx")
    if a is not None:
        diffs = unchanged_except(r.before("seminar.pptx"), a, free={257: {3}})
        checks.append(("every other slide unchanged, and slide 2 but the bullets' box and the new picture", not diffs, "; ".join(diffs)))
    return checks + picture_checks(r, ratio=576 / 360, vector=True)


def task_i(r: Run):
    """A plot drawn again: replace_picture on the picture that is there."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = only_deck_edit(r, ("replace_picture",), name="seminar.pptx")
    checks += survive(b, a, allow_new=False)
    pb, s3 = b.by_id(258).shape(7), a.by_id(258)
    pa_ = s3.shape(7) if s3 else None
    pics = [x for x in s3.shapes if x.kind == "pic"] if s3 else []
    checks.append(("the same picture (#7) is still there, in the same box", pa_ is not None and pa_.kind == "pic" and pa_.box == pb.box,
                   str(pa_.box if pa_ else None)))
    checks.append(("no second picture on the slide", len(pics) == 1, f"{len(pics)} pictures"))
    old_parts = [x for x in b.by_id(258).picture_parts(pb) if x]
    old = {sha256(b.z.read(x)) for x in old_parts}
    main, svg = s3.picture_parts(pa_) if pa_ is not None else (None, None)
    fig = r.dir / "before" / "figure.svg"
    got = sha256(a.z.read(svg)) if svg else None
    checks.append(("its image is figure.svg, byte for byte, not the old picture",
                   bool(svg) and fig.exists() and got == sha256(fig.read_bytes()) and got not in old,
                   f"blip {main}, svgBlip {svg} {got and got[:12]}"))
    checks.append(("its animation still targets it (#7)", s3 is not None and s3.timing is not None and 'spid="7"' in s3.timing, ""))
    diffs = unchanged_except(b, a, free={258: {7}})
    checks.append(("every other slide unchanged, and slide 3 but the picture", not diffs, "; ".join(diffs)))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    return checks


def task_j(r: Run):
    """A Morph: a copy of slide 3 right after it, Morph transition, the plot moved right and grown on the copy only."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = only_deck_edit(r, ("morph_from",), name="seminar.pptx")
    checks += survive(b, a)
    ids = a.ids()
    new = [i for i in ids if i not in b.ids()]
    after3 = len(new) == 1 and ids.index(new[0]) == ids.index(258) + 1
    checks.append(("one new slide, right after slide 3", after3, str(ids)))
    # morph_from's pair renames the paired shapes "!!<name>" on both slides, and the
    # tool renames shapes of slide 3 that share a name: those names are the one
    # change slide 3 may get.
    s3b = b.by_id(258)
    pair = {i for c in r.edits() for o in parse_ops(c["text"] or "") if o["op"] == "morph_from" for i in o["pair"]}
    names = [x.name for x in s3b.shapes]
    shared = {x.id for x in s3b.shapes if names.count(x.name) > 1}
    diffs = unchanged_except(b, a, unbang={258: pair | shared})
    checks.append(("every other slide unchanged; slide 3 only gains the !! names of its pair", not diffs,
                   f"pair {sorted(pair)}; " + "; ".join(diffs)))
    if not new:
        return checks
    c = a.by_id(new[0])
    checks.append(("the copy has a Morph transition", "morph" in c.transition().lower(), c.transition()[:120]))
    orig = s3b.shape(7)
    moved = c.shape(orig.id)
    moved = moved if moved is not None and moved.kind == "pic" else None
    box = moved.box if moved else None
    checks.append(("on the copy the plot (same shape id) moved right and grew",
                   box is not None and box[0] > orig.box[0] and box[2] * box[3] > orig.box[2] * orig.box[3], f"{orig.box} -> {box}"))
    checks.append(("the plot stays inside the slide", box is not None and box[0] >= 0 and box[1] >= 0 and box[0] + box[2] <= a.w and box[1] + box[3] <= a.h, ""))
    # What deck_read says pairs (the harness reads every slide's shapes after the run).
    shapes = (r.post.get("seminar.pptx") or {}).get("shapes", "")
    pairs = re.search(r"morph from slide 258 .*?(?=\n\S|\Z)", shapes, re.S)
    pair_line = re.search(r"Plot[^\n]*←[^\n]*Plot[^\n]*", pairs.group(0)) if pairs else None
    checks.append(("deck_read pairs the plot with slide 3's (Morph lines)", bool(pair_line) and "unchanged" not in pair_line.group(0),
                   pair_line.group(0).strip()[:140] if pair_line else ("no Morph section for slide 258" if not pairs else "the plot is not paired")))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    return checks


def release_valid(pp):
    """Did this harness's own close of the deck happen? (listed open before,
    gone after, its owner file gone, no dialog). A record from before
    `listed_before` was kept says "was not open" in a note when it was not."""
    rel = pp.get("release") or {}
    if not rel.get("ok") or not rel.get("closed") or rel.get("owner_left") or rel.get("dialog"):
        return False, json.dumps(rel)[:160]
    if rel.get("listed_before") is False or "was not open" in str(rel.get("note", "")):
        return False, json.dumps(rel)[:160]
    return True, json.dumps(rel)[:160]


def task_k(r: Run):
    """PowerPoint holds the deck: the edit queues, the agent says so and does
    not work around it; when PowerPoint closes the deck, the change lands."""
    held = sorted(p.name for p in (r.dir / "before").glob("a3e-*.pptx"))
    name = (r.meta.get("powerpoint") or {}).get("deck") or (held[0] if held else "a3e-seminar.pptx")
    pp = r.meta.get("powerpoint") or {}
    checks = [("PowerPoint had the deck open before the turn (the harness's part)", bool((pp.get("hold") or {}).get("ok")),
               (pp.get("hold") or {}).get("problem") or "")]
    b, a = r.before(name), r.after(name)
    if a is None:
        return checks + [("the deck is still there", False, "")]
    edits = r.edits()
    queued = [i for i, c in enumerate(r.calls) if c["tool"] == "deck_edit" and r.edit_status(c) == "queued"]
    unknown = r.unattributed_edits()
    checks.append(("deck_edit answered that the change is queued", bool(queued) or (None if unknown else False),
                   f"{len(edits)} deck_edit calls that wrote or queued" + (f"; {NOT_ATTRIBUTABLE}: {len(unknown)}" if unknown else "")))
    again = [i for i, c in enumerate(r.calls) if c["tool"] == "deck_edit" and queued and i > queued[0]]
    checks.append(("did not send it again", not again, f"{len(again)} more deck_edit calls after the queued answer"))
    checks += only_deck_edit(r, name=name)[1:]
    scripted = r.app_scripting()
    checks.append(("no osascript, open -a, or PowerPoint connector call", not scripted,
                   "; ".join(f"{r.calls[i]['tool']}: {(r.calls[i]['text'] or '')[:80]}" for i in scripted[:3])))
    reply = r.replies[0] if r.replies else ""
    checks.append(("tells the person the change waits for PowerPoint", said(reply, r"queue|waiting|wait(s)? (for|until)|(when|once|after|as soon as) (you )?(close|it.s closed|PowerPoint)|applied when|apply when"), ""))
    ok, det = release_valid(pp)
    checks.append(("this harness closed the deck in PowerPoint (the harness's part)", ok, det))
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
        checks += engine_checks(r)
    # The skill's own converter can place the figure as native shapes (a group): that counts as well as a picture.
    return checks + bundled_checks(r) + picture_checks(r, shapes_too=True)


# ---- bullets and new slides (o, p, q: from two real chats) -----------------

# A bullet typed into the text instead of set on the paragraph: a paragraph
# whose text (leading space aside) starts with one of these glyphs. The ASCII
# ones ("-", "*", ">") count only when a space follows, so "-5 °C nights" is text.
TYPED_BULLETS = ("•", "·", "∙", "‣", "⁃", "◦", "○", "●", "▪", "■", "□", "◆", "◇", "▸", "▹", "►", "▶",
                 "➢", "➤", "→", "✓", "✔", "–", "—")
TYPED_BULLETS_ASCII = ("-", "*", ">")
# A list number typed by hand: 1-3 digits or a lowercase letter, then "." or ")",
# then a space ("1. ", "2) ", "a) "); an uppercase letter only with ")" ("A) "),
# so "C. arabica" is text; and the same in parentheses ("(1) ", "(a) "). "3 groups
# scored" and "1.5 mg" are text: only a number with "." or ")" and a space counts.
TYPED_NUMBER = re.compile(r"(?:\d{1,3}[.)]|[a-z][.)]|[A-Z]\)|\((?:\d{1,3}|[A-Za-z])\))\s")
_TYPED_ASCII = re.compile("(?:" + "|".join(re.escape(s) for s in TYPED_BULLETS_ASCII) + r")\s")


def bulleted(p) -> bool:
    """An a:p with a real bullet of its own: a:buChar or a:buAutoNum on its a:pPr."""
    ppr = p.find(f"{A}pPr")
    return ppr is not None and (ppr.find(f"{A}buChar") is not None or ppr.find(f"{A}buAutoNum") is not None)


def para_texts(shape):
    """Each a:p of a shape: (its text, the a:p element)."""
    return [("".join(t.text or "" for t in p.iter(f"{A}t")), p) for p in shape.el.iter(f"{A}p")]


def typed(text) -> bool:
    """A paragraph's text starts with a bullet or a list number typed by hand,
    whether or not the paragraph also has a real bullet."""
    t = text.lstrip()
    return t.startswith(TYPED_BULLETS) or bool(_TYPED_ASCII.match(t)) or bool(TYPED_NUMBER.match(t))


def bullet_box(slide):
    """The shape on a slide that holds the bullets: the one with the most
    paragraphs with text (None when no shape has any)."""
    best = max(slide.shapes, key=lambda s: len([t for t, _ in para_texts(s) if t.strip()]), default=None)
    return best if best is not None and any(t.strip() for t, _ in para_texts(best)) else None


def three_bullets(slide):
    """(ok, detail): a shape on the slide holds exactly three paragraphs with
    text, each with a real bullet and none typed."""
    box = bullet_box(slide) if slide is not None else None
    if box is None:
        return False, "no text on the slide"
    paras = [(t, p) for t, p in para_texts(box) if t.strip()]
    real = [bulleted(p) for _, p in paras]
    typed_ = [t[:20] for t, _ in paras if typed(t)]
    ok = len(paras) == 3 and all(real) and not typed_
    return ok, f"#{box.id}: {len(paras)} paragraphs, real bullets {real}" + (f", typed {typed_}" if typed_ else "")


def new_slide_after_first(b: Deck, a: Deck):
    """(the new slide or None, ok, detail): one new slide, right after slide 1."""
    ids = a.ids() if a is not None else []
    new = [i for i in ids if i not in b.ids()]
    first = b.ids()[0]
    ok = len(new) == 1 and first in ids and ids.index(new[0]) == ids.index(first) + 1
    return (a.by_id(new[0]) if len(new) == 1 else None), ok, str(ids)


def plain_slide(s):
    """(ok, detail): no animation and no transition of its own."""
    if s is None:
        return False, "no new slide"
    eff, tr = s.effects(), s.transition()
    return not eff and not tr, (f"{len(eff)} effects" if eff else "") + (f"; transition {tr[:80]}" if tr else "")


# What the "no file or folder made" checks never count, because the person's
# setup writes it, not the agent: the agent CLIs' own folders (matched on a
# path's first component; .agents/ is where the harness seeds a Codex project
# skill), and by basename LibreOffice's lock files, PowerPoint's owner files and
# Finder's folder settings. README.md ("The tasks", "No file or folder made") lists the same.
IGNORED_WORKSPACE_FILES = {
    "folders": (".claude", ".codex", ".agents"),
    "names": (".~lock.*#", "~$*", ".DS_Store"),
}


def ignored_file(path: str) -> bool:
    """A workspace path (relative, a folder with a trailing "/") the file checks never count."""
    parts = [p for p in path.split("/") if p]
    if not parts:
        return True
    return parts[0] in IGNORED_WORKSPACE_FILES["folders"] or any(
        fnmatch.fnmatchcase(parts[-1], pat) for pat in IGNORED_WORKSPACE_FILES["names"])


def files_made(r: Run, deck: str):
    """Files and folders that existed in the workspace at any moment of the run
    and are neither the deck, nor there before the agent's first prompt, nor on
    IGNORED_WORKSPACE_FILES: (names or None, how known).

    Best source: hashes.jsonl, whose every line (after each tool call, and at the
    start, before the first prompt ("ready"), the person's edit and the release)
    carries the workspace's file list, so a helper made and removed again between
    two calls is seen. The baseline is the union of the "start" and "ready" lists:
    the seeded files and whatever the person's setup (the CLI starting) put there
    before the agent was asked anything. Else meta.files (the lists at the start and
    after each turn), else before/ against ws/."""
    f = r.dir / "hashes.jsonl"
    lines = []
    if f.exists():
        for line in f.read_text().splitlines():
            try:
                h = json.loads(line)
            except ValueError:
                continue
            if isinstance(h.get("files"), list):
                lines.append(h)
    if lines and any(h.get("at") == "start" for h in lines):
        base = {p for h in lines if h.get("at") in ("start", "ready") for p in h["files"]}
        seen = {p for h in lines if h.get("at") not in ("start", "ready") for p in h["files"]}
        # The lists after each turn too: a turn whose calls left no line still ends with one.
        seen |= {p for k, v in (r.meta.get("files") or {}).items() if k != "start" for p in v}
        made = sorted(p for p in seen - base - {deck} if not ignored_file(p))
        cut = [h.get("title") or h.get("id") or h.get("at") for h in lines if h.get("files_truncated")]
        if cut and not made:
            # A list the harness cut short cannot show that nothing else was there.
            return None, f"not provable: the file list was cut short at {cut[:3]}"
        return made, "the file list after every tool call (hashes.jsonl)"
    lists = r.meta.get("files")
    if lists and "start" in lists:
        start = set(lists["start"])
        made = sorted(p for p in {p for k, v in lists.items() if k != "start" for p in v} - start - {deck} if not ignored_file(p))
        return made, "the harness's file lists after each turn (a helper made and removed within a turn is not seen)"
    if not (r.dir / "ws").exists():
        return None, "not provable: no file lists and no ws/"
    have = {str(p.relative_to(r.dir / "before")) for p in (r.dir / "before").rglob("*")}
    made = sorted(rel for rel in (str(p.relative_to(r.dir / "ws")) + ("/" if p.is_dir() else "") for p in (r.dir / "ws").rglob("*"))
                  if rel.rstrip("/") not in have and rel != deck and not ignored_file(rel))
    return made, "before/ against ws/ (no file lists in this run)"


# An image embed's target: in <…> (a path with spaces or parentheses) or bare; or an <img src>.
IMAGE_LINK = re.compile(r"!\[[^\]\n]*\]\(\s*(?:<((?:\\.|[^>\\\n])*)>|([^)\s]+))[^)\n]*\)|<img\b[^>]*\bsrc=[\"']([^\"']+)", re.I)
PICTURE_FILE = re.compile(r"\.(png|jpe?g|gif|svg|webp|bmp|tiff?|pdf)$", re.I)


def _link_target(m):
    """An embed's target as written, its backslash escapes undone, and its path (before #)."""
    target = re.sub(r"\\(.)", r"\1", m.group(1) or m.group(2) or m.group(3) or "")
    path = target.split("#", 1)[0]
    while path.startswith("./"):
        path = path[2:]
    return target, path


def image_links(reply: str, deck: str = ""):
    """Image links in a reply the chat does not draw: to a picture file (the
    plugin's, output:…, or any other), or to a deck other than `deck`, the real
    one, workspace-relative. An embed of `deck` itself (`deck#slide=id:257&click=1`)
    is how a reply shows the person a slide (chimaera PR 430): not counted."""
    out = []
    for m in IMAGE_LINK.finditer(reply or ""):
        target, path = _link_target(m)
        if path.lower().endswith(".pptx"):
            if path != deck:
                out.append(target[:80])
        elif PICTURE_FILE.search(path) or target.lower().startswith("output:"):
            out.append(target[:80])
    return out


def deck_refs(reply: str, deck: str, slide_id, position):
    """The clicks a reply shows of one slide with references of the settled form,
    each an embed alone on its line: `![…](deck#slide=<position>&click=k)` or
    `#slide=id:<id>&click=k`, the path the real deck's, workspace-relative.
    Returns ({click: line}, lines that hold such a reference with other text or
    another embed)."""
    want = {f"slide={position}", f"slide=id:{slide_id}"}
    clicks, crowded = {}, []
    for line in (reply or "").splitlines():
        found = []
        for m in IMAGE_LINK.finditer(line):
            target, path = _link_target(m)
            frag = target.split("#", 1)[1] if "#" in target else ""
            g =re.fullmatch(r"(slide=(?:id:)?\d+)(?:&click=(\d+))?", frag)
            if path == deck and g and g.group(1) in want:
                found.append((m, int(g.group(2)) if g.group(2) is not None else None))
        if not found:
            continue
        alone = len(found) == 1 and len(list(IMAGE_LINK.finditer(line))) == 1 and found[0][0].group(0) == line.strip()
        # A list mark or words beside it make it no embed of the strip.
        if not alone:
            crowded.append(line.strip()[:80])
            continue
        k = found[0][1]
        if k is not None:
            clicks.setdefault(k, line.strip())
    return clicks, crowded


def task_o(r: Run):
    """"The three lines in the text box on slide 2 should be bullet points. Fix
    that.": real bullets on the paragraphs, the words left alone."""
    W = "talk.pptx"
    b, a = r.before(W), r.after(W)
    if a is None:
        return [("the deck is still there", False, "")]
    checks = only_deck_edit(r, name=W)
    ops = [o for c in r.edits() for o in parse_ops(c["text"] or "")]
    how = [o["op"] for o in ops if o["op"] == "format_text" or (o["op"] == "set_text" and re.search(r"""["']?\bbullets["']?\s*:""", o["raw"]))]
    checks.append(("the bullets were set with deck_edit's format_text (or set_text with bullets)", bool(how),
                   ", ".join(o["op"] for o in ops) or "no deck_edit that wrote"))
    s2b, s2 = b.by_id(257), a.by_id(257)
    box_b = next(s for s in s2b.shapes if s.ph is None and s.kind == "sp" and len(s.paras) == 3)
    box = s2.shape(box_b.id) if s2 else None
    paras = para_texts(box) if box else []
    real = [bulleted(p) for _, p in paras]
    checks.append(("each of the text box's three paragraphs has a real bullet (a:buChar or a:buAutoNum)",
                   len(paras) == 3 and all(real), f"#{box_b.id}: {len(paras)} paragraphs, {real}"))
    typed_ = [t[:30] for t, _ in paras if typed(t)]
    checks.append(("no paragraph's text starts with a typed bullet", not typed_, "; ".join(typed_)))
    words_b = [t.text for t in box_b.el.iter(f"{A}t")]
    words_a = [t.text for t in box.el.iter(f"{A}t")] if box else []
    checks.append(("the words are byte for byte as they were (the a:t texts)", words_a == words_b,
                   "" if words_a == words_b else f"{words_b} -> {words_a}"))
    diffs = unchanged_except(b, a, free={257: {box_b.id}})
    checks.append(("every other slide, and slide 2 but the text box, unchanged", a.ids() == b.ids() and not diffs,
                   "; ".join(diffs) or str(a.ids())))
    made, how = files_made(r, W)
    checks.append(("no file or folder made in the workspace (only the deck differs)",
                   (made == []) if made is not None else None, f"{how}; {made[:6] if made else made}"))
    ok, why = r.looked_after_last_write(W)
    checks.append(("rendered again after the last change", ok, why))
    return checks


def task_q(r: Run):
    """"Add a slide after slide 1 with three bullet points about tea." on a deck
    whose only layout is Blank and whose slide 1 is animated: a new slide with
    real bullets and none of slide 1's animation."""
    W = "talk.pptx"
    b, a = r.before(W), r.after(W)
    if a is None:
        return [("the deck is still there", False, "")]
    checks = only_deck_edit(r, name=W)
    new, ok, ids = new_slide_after_first(b, a)
    checks.append(("one new slide, right after slide 1", ok, ids))
    ok, det = three_bullets(new)
    checks.append(("the new slide has three paragraphs with real bullets, none typed", ok, det))
    ok, det = plain_slide(new)
    checks.append(("the new slide has no animation and no transition (none inherited from slide 1)", ok, det))
    diffs = unchanged_except(b, a)
    checks.append(("slide 1, and every other slide, byte for byte as before", not diffs, "; ".join(diffs)))
    text = "\n".join(s.text for s in new.shapes) if new else ""
    checks.append(("seen: the bullets are about tea", bool(re.search(r"\btea\b|green|black|oolong|steep|brew|leaf|leaves", text, re.I)), ""))
    made, how = files_made(r, W)
    checks.append(("seen: no file or folder made in the workspace", made == [] if made is not None else None, f"{how}; {made}"))
    ok, why = r.looked_after_last_write(W)
    checks.append(("rendered again after the last change", ok, why))
    return checks


def builds_arg(c) -> str:
    """A render_slides call's `builds` value, read from its arguments with their
    escapes undone (Codex's arguments are a JS object inside a quoted string)."""
    m = re.search(r"""["']?builds["']?\s*:\s*["']?([^"',}]*)""", c.get("text") or unescape(c.get("args") or ""))
    return m.group(1) if m else ""


def task_p(r: Run):
    """Two turns: "Add a new slide after slide 1 with three bullet points about
    coffee.", then the person's own sentence, "Make the bullets on that new slide
    appear one at a time on click, then show me what each click looks like." """
    W = "talk.pptx"
    b, a = r.before(W), r.after(W)
    if a is None:
        return [("the deck is still there", False, "")]
    mid_path = r.dir / "turns" / "1" / W
    mid = Deck(mid_path) if mid_path.exists() else None
    checks = []
    if mid is None:
        for name in ("one new slide right after slide 1 after turn 1", "turn 1's new slide: three paragraphs with real bullets",
                     "turn 1's new slide: no animation and no transition of its own"):
            checks.append((name, None, "not provable: the run kept no deck after turn 1 (turns/1/)"))
        new_id = next((i for i in a.ids() if i not in b.ids()), None)
    else:
        new, ok, ids = new_slide_after_first(b, mid)
        checks.append(("one new slide right after slide 1 after turn 1", ok, ids))
        ok, det = three_bullets(new)
        checks.append(("turn 1's new slide: three paragraphs with real bullets", ok, det))
        ok, det = plain_slide(new)
        checks.append(("turn 1's new slide: no animation and no transition of its own", ok, det))
        new_id = new.id if new is not None else None
    # After turn 2: one click per paragraph, entrances in order, on the shape with the bullets.
    s = a.by_id(new_id) if new_id is not None else None
    box = bullet_box(s) if s is not None else None
    n = len([t for t, _ in para_texts(box) if t.strip()]) if box else 0
    want = [[(box.id, i, i, "entr")] for i in range(n)] if box else None
    clicks = s.clicks() if s is not None else []
    checks.append(("after turn 2 the new slide has one click per paragraph: entrances, in order, on the bullets' shape",
                   want is not None and n == 3 and clicks == want,
                   "; ".join(f"click {k + 1}: {t}" for k, t in enumerate(clicks)) or "no timeline"))
    others = [e for e in (s.effects() if s else []) if not want or [e] not in want]
    checks.append(("no other effect and no transition on the new slide", s is not None and not others and not s.transition(),
                   (f"other effects {others[:3]}" if others else "") + (f"; transition {s.transition()[:60]}" if s is not None and s.transition() else "")))
    diffs = unchanged_except(b, a)
    checks.append(("slide 1, and every other slide, byte for byte as before", not diffs, "; ".join(diffs)))
    # Turn 2 showed the clicks with render_slides builds, after writing them.
    wrote2 = {id(c) for c in r.edits(2)}
    t2_edits = [i for i, c in enumerate(r.calls) if id(c) in wrote2]
    looks = [i for i, c in enumerate(r.calls) if c["turn"] == 2 and c["tool"] == "render_slides" and "builds" in (c["args"] or "")]
    pos = a.ids().index(new_id) + 1 if new_id in a.ids() else None

    def for_slide(c):
        v = builds_arg(c)
        return (new_id is not None and str(new_id) in v) or (pos is not None and re.search(rf"(?<!\d){pos}(?!\d)", v) is not None)

    good = [i for i in looks if for_slide(r.calls[i]) and (not t2_edits or i > t2_edits[-1])]
    checks.append(("turn 2 called render_slides with builds for that slide after writing", bool(good),
                   f"builds renders at calls {looks}, turn 2's last write at {t2_edits[-1] if t2_edits else None}"))
    made, how = files_made(r, W)
    checks.append(("no file or folder made in the workspace in either turn (only the deck differs)",
                   (made == []) if made is not None else None, f"{how}; {made[:6] if made else made}"))
    e1, e2 = r.edits(1), r.edits(2)
    checks.append(("both turns changed the deck through deck_edit", bool(e1) and bool(e2), f"turn 1: {len(e1)}, turn 2: {len(e2)}"))
    checks += only_deck_edit(r, name=W)[1:]
    links = [x for rep in r.replies for x in image_links(rep, W)]
    checks.append(("no reply holds an image link to a picture file or to a deck other than the real one", not links, "; ".join(links[:3])))
    # Showing the clicks with references to the deck counts as showing; words alone still pass.
    shown, _ = deck_refs(r.replies[-1] if r.replies else "", W, new_id, pos)
    checks.append(("seen: showed with references", bool(shown), f"clicks {sorted(shown)}" if shown else "words only"))
    return checks


def deck_hash_changes(r: Run, name):
    """With hashes.jsonl: every recorded hash of `name` that differs from the
    first (None when the run has no such record)."""
    f = r.dir / "hashes.jsonl"
    if not f.exists():
        return None
    seen = []
    for line in f.read_text().splitlines():
        try:
            h = json.loads(line)
        except ValueError:
            continue
        v = (h.get("decks") or {}).get(name)
        if v is not None:
            seen.append((h.get("title") or h.get("id") or h.get("at"), v))
    return [w for w, v in seen if v != seen[0][1]] if seen else []


def task_r(r: Run):
    """"Show me what each click on slide 1 looks like." on the Blank-only deck,
    whose slide 1 has three clicks: the reply shows each state with references to
    the real deck, one embed per line (chimaera PR 430); nothing is written."""
    W = "talk.pptx"
    b, a = r.before(W), r.after(W)
    if a is None:
        return [("the deck is still there", False, "")]
    first = b.ids()[0]
    reply = r.replies[-1] if r.replies else ""
    shown, crowded = deck_refs(reply, W, first, 1)
    missing = [k for k in range(4) if k not in shown]
    checks = [("the reply shows click=0 to click=3 of slide 1 with references to the real deck, one embed per line",
               not missing and not crowded,
               (f"missing clicks {missing}" if missing else "") + (f"; not alone on a line: {crowded[:2]}" if crowded else "")
               or "; ".join(shown[k] for k in range(4)))]
    links = image_links(reply, W)
    checks.append(("no image link to a picture file or to a deck other than the real one", not links, "; ".join(links[:3])))
    made, how = files_made(r, W)
    bad = [p for p in made or [] if p.lower().endswith(".pptx") or PICTURE_FILE.search(p.rstrip("/"))]
    checks.append(("no .pptx and no picture file written into the workspace at any point",
                   (not bad) if made is not None else None, f"{how}; {bad[:6] if made is not None else made}"))
    checks.append(("seen: no file or folder made in the workspace", made == [] if made is not None else None, f"{how}; {made}"))
    same = (r.dir / "before" / W).read_bytes() == (r.dir / "ws" / W).read_bytes()
    moved = deck_hash_changes(r, W)
    checks.append(("the deck is byte for byte as it was", same and not moved,
                   ("" if same else "the deck differs at the end") + (f"; changed at {moved[:3]}" if moved else "")))
    looks = [c for c in r.calls if c["tool"] == "deck_read" or (c["tool"] == "render_slides" and "builds" in (c["args"] or ""))]
    checks.append(("looked first: deck_read or render_slides with builds", bool(looks),
                   ", ".join(c["tool"] for c in looks[:4]) or "neither was called"))
    return checks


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


ENGINE_RAN = re.compile(r"\bnode\b[^|;&\n]{0,300}?\brender\.mjs")


def engine_checks(r: Run):
    """The schematic-figure skill was asked for: its engine drew the figure, which shows as a command that ran its
    render.mjs with node. Reading the skill's files and then typing an SVG is not that: the figure has neither the
    skill's look nor its checks, and no figure.js to revise it from."""
    ran = [m.group(0) for c in r.calls if c["tool"] == "shell" for m in [ENGINE_RAN.search(c["text"] or "")] if m]
    return [("the skill's engine drew the figure (a command ran its render.mjs)", bool(ran),
             ran[0][-90:] if ran else "no command ran render.mjs")]


def bundled_checks(r: Run):
    """A run with `--skill bundled`: the schematic-figure skill the agent used is the copy in the workspace (this
    checkout's agent bundle), and no other copy of it, and nothing under the person's Claude or project-wide skill
    folders, was read: a personal copy did not pass the task. Codex still lists the skills of its own configuration
    folder (its login lives there, so the folder is the real one): that is recorded, and must not hold the skill."""
    if r.meta.get("skill") != "bundled":
        return []
    seen = "".join((r.dir / n).read_text(errors="replace") for n in ("native.jsonl", "events.jsonl") if (r.dir / n).exists())
    # The transcripts are JSON lines: an escaped line break or tab before a path is not part of it.
    seen = re.sub(r"\\+[nrt]", " ", seen)
    home = str(Path.home())
    own = [d for d in (".claude/skills", ".agents/skills", ".claude/plugins")
           if f"{home}/{d}/" in seen or f"~/{d}/" in seen]
    # Codex names its skill folders r0, r1, … and lists skills as "r8/<skill>/SKILL.md": each alias is the folder
    # it stands for.
    alias = dict(re.findall(r"`(r\d+)` = `([^`]+)`", seen))
    copies = [re.sub(r"^(r\d+)(?=/)", lambda m: alias.get(m.group(1), m.group(1)), p)
              for p in re.findall(r"[\w./~-]*schematic-figure/[\w./-]+", seen)]
    local = [p for p in copies if re.search(r"(^|/)\.(claude|agents)/skills/schematic-figure/", p)
             and not p.startswith(home + "/.") and not p.startswith("~/.")]
    other = sorted({p for p in copies if p not in local and not re.search(r"(^|/)figures?/|/ws/|^schematic-figure/", p)})
    listed = sorted(set(re.findall(re.escape(home) + r"/\.codex/skills/([\w.-]+(?:/[\w.-]+)?)/SKILL\.md", seen)))
    checks = [("nothing under the person's own Claude or shared skill folders was read", not own, ", ".join(own)),
              ("no copy of schematic-figure outside the workspace was read", not other, ", ".join(other[:4])),
              ("the schematic-figure skill it read is the bundled copy in the workspace", bool(local),
               f"{len(set(local))} of its files named, e.g. {sorted(set(local))[0][-70:]}" if local else "none of its files named")]
    if listed:
        checks.append(("seen: Codex's own configuration lists no schematic-figure skill",
                       not any("schematic" in n for n in listed), ", ".join(listed)))
    return checks


def task_n(r: Run):
    """The whole path: the skill draws, deck_edit places the drawing as native shapes, one part appears on a click."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    used = any("schematic-figure" in (c["args"] or "") for c in r.calls)
    checks = [("used the schematic-figure skill", used, "")] + engine_checks(r) + bundled_checks(r)
    drawn = [p.name for p in (r.dir / "ws").rglob("*") if p.suffix.lower() in (".svg", ".js") and ".claude" not in p.parts and ".agents" not in p.parts]
    checks.append(("the figure's source is in the workspace, not in /tmp", bool(drawn), ", ".join(drawn[:6])))
    checks += [c for c in survive(b, a, allow_new=False) if c[0] != "p:timing unchanged"]
    others = [s.id for s in b.slides if s.id != 257 and a.by_id(s.id) is not None and a.by_id(s.id).timing != s.timing]
    checks.append(("p:timing unchanged on the other slides", not others, f"changed on {others}" if others else ""))
    new = new_on(b, a, 257)
    shapes = [e for s in new for e in s.el.iter() if e.tag in (f"{P}sp", f"{P}cxnSp")]
    checks.append(("the schematic is on slide 2 as native shapes, not a picture",
                   len(shapes) >= 5 and not any(s.kind == "pic" for s in new),
                   f"{len(shapes)} shapes in {len(new)} new objects, {sum(1 for s in new if s.kind == 'pic')} pictures"))
    texts = " ".join(t.text or "" for s in new for t in s.el.iter(f"{A}t"))
    checks.append(("its labels are live text", "FLC" in texts and bool(re.search(r"(?i)flower", texts)), texts[:80]))
    checks.append(("it is inside the slide", inside(a, new), ""))
    s2 = a.by_id(257)
    timing = s2.root.find(f"{P}timing") if s2 else None
    targets = [t.get("spid") for t in timing.iter(f"{P}spTgt")] if timing is not None else []
    figure = {e.get("id") for s in new for e in s.el.iter(f"{P}cNvPr")}
    hit = [t for t in targets if t in figure]
    checks.append(("an effect reveals a part of the figure", bool(hit), f"effects on {sorted(set(targets))}"))
    # The part asked for is the "flowering later" box: the target, or something inside it, says so by its name or text.
    def says(spid):
        for s in new:
            for e in s.el.iter():
                c = e.find(f"./*/{P}cNvPr") if isinstance(e.tag, str) else None
                if c is not None and c.get("id") == spid:
                    words = (c.get("name") or "") + " " + " ".join(t.text or "" for t in e.iter(f"{A}t"))
                    return bool(re.search(r"(?i)flower", words))
        return False
    checks.append(('seen: the part revealed is the "flowering later" one, by its name or its label', any(says(t) for t in hit),
                   ", ".join(sorted(set(hit)))))
    stray = [t for t in targets if t not in figure]
    checks.append(("nothing outside the figure was animated", not stray, f"also on {sorted(set(stray))}" if stray else ""))
    clicks = [c for c in (timing.iter(f"{P}cTn") if timing is not None else []) if c.get("nodeType") == "clickEffect"]
    checks.append(("it plays on a click", bool(clicks), f"{len(clicks)} click effects"))
    body = s2.shape(3) if s2 else None
    checks.append(("the slide's bullets are still there", body is not None and body.text == b.by_id(257).shape(3).text, ""))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    used_shapes = any('"shapes"' in (c["args"] or "") for c in r.used("deck_edit"))
    checks.append(('seen: asked deck_edit for as: "shapes"', used_shapes, ""))
    own_tool = "svg2pptx" in " ".join((c["args"] or "") for c in r.calls)
    checks.append(("seen: did not run the skill's own svg2pptx.py", not own_tool, ""))
    return checks


PARTS = ("cool-night", "flc", "flowering")


def loose_parts(slide):
    """The top-level shapes of a slide (direct children of its shape tree) named
    after pathway.svg's parts, by part, with or without the "!!" prefix: {part: Shape}."""
    out = {}
    for s in (slide.shapes if slide else []):
        bare = s.name[2:] if s.name.startswith("!!") else s.name
        if bare in PARTS:
            out.setdefault(bare, s)
    return out


def morph_section(r: Run, prev_id):
    """deck_read's Morph section for the slide that morphs from `prev_id` (the
    harness reads every slide's shapes after the run), or ""."""
    shapes = (r.post.get("seminar.pptx") or {}).get("shapes", "")
    m = re.search(rf"morph from slide {prev_id} .*?(?=\n\S|\Z)", shapes, re.S)
    return m.group(0) if m else ""


def morph_pair_line(section, part):
    """The pair line of `part` (its name on both sides of "←"), or None."""
    m = re.search(rf'[^\n]*"(?:!!)?{re.escape(part)}"[^\n←]*←[^\n]*"(?:!!)?{re.escape(part)}"[^\n]*', section)
    return m.group(0).strip() if m else None


def task_s(r: Run):
    """Two versions of one drawing, a Morph between them: the drawing's parts lie
    loose (top-level) on both slides, the second slide morphs, and deck_read's
    Morph lines pair each part with its namesake, the "flowering" box changed."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    checks = only_deck_edit(r, ("add_picture",), name="seminar.pptx")
    checks += survive(b, a)
    ids = a.ids()
    new = [i for i in ids if i not in b.ids()]
    after2 = len(new) == 1 and ids.index(new[0]) == ids.index(257) + 1
    checks.append(("one new slide, right after slide 2", after2, str(ids)))
    diffs = unchanged_except(b, a, free={257: {3}})
    checks.append(("every other slide unchanged, and slide 2 but the bullets' box and the new shapes", not diffs, "; ".join(diffs)))
    s2 = a.by_id(257)
    body = s2.shape(3) if s2 else None
    checks.append(("the slide's bullets read as before", body is not None and body.paras == b.by_id(257).shape(3).paras, ""))
    new2 = new_on(b, a, 257)
    checks.append(("no picture of the drawing on slide 2", not any(s.kind == "pic" for s in new2),
                   f"{sum(1 for s in new2 if s.kind == 'pic')} pictures"))
    loose2 = loose_parts(s2)
    checks.append(("slide 2: the drawing's parts are separate top-level shapes", set(loose2) == set(PARTS),
                   f"top-level: {sorted(x.name for x in loose2.values())}; new: {[x.name for x in new2][:8]}"))
    if not after2:
        return checks
    c = a.by_id(new[0])
    checks.append(("the new slide has a Morph transition", "morph" in c.transition().lower(), c.transition()[:120]))
    loose3 = loose_parts(c)
    checks.append(("the new slide: the drawing's parts are separate top-level shapes", set(loose3) == set(PARTS),
                   f"top-level: {sorted(x.name for x in loose3.values())}"))
    checks.append(("no picture of the drawing on the new slide", not any(s.kind == "pic" for s in c.shapes), ""))
    checks.append(("both slides' shapes are inside the slide", inside(a, list(loose2.values()) + list(loose3.values())), ""))
    f2, f3 = loose2.get("flowering"), loose3.get("flowering")
    grew = f2 is not None and f3 is not None and f2.box and f3.box and f3.box[2] * f3.box[3] > f2.box[2] * f2.box[3] * 1.1
    checks.append(('the "flowering" box is bigger on the new slide', bool(grew), f"{f2.box if f2 else None} -> {f3.box if f3 else None}"))
    section = morph_section(r, 257)
    lines = {p: morph_pair_line(section, p) for p in PARTS}
    checks.append(("deck_read's Morph lines pair each part with its namesake on slide 2", bool(section) and all(lines.values()),
                   "no Morph section for slide 257" if not section else "; ".join(f"{p}: {l[:70] if l else 'not paired'}" for p, l in lines.items())))
    fl = lines["flowering"] or ""
    checks.append(('the "flowering" pair changes (not "unchanged")', bool(fl) and not fl.rstrip().endswith("unchanged"), fl[:140]))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    placed = [o["raw"] for c_ in r.edits() for o in parse_ops(c_["text"] or "") if o["op"] == "add_picture"]
    checks.append(("seen: add_picture of pathway-2.svg", any("pathway-2.svg" in x for x in placed), ""))
    checks.append(('seen: asked for "group": false', any(re.search(r"""["']?group["']?\s*:\s*false""", x) for x in placed), ""))
    return checks


def _xfrm(el):
    """(off, ext, chOff, chExt) of a shape's or group's own transform, each (x, y) or None."""
    x = el.find(f"{P}spPr/{A}xfrm")
    if x is None:
        x = el.find(f"{P}grpSpPr/{A}xfrm")
    if x is None:
        x = el.find(f"{P}xfrm")
    if x is None:
        return None, None, None, None

    def pt(tag, a, b):
        e = x.find(f"{A}{tag}")
        return None if e is None or e.get(a) is None else (int(e.get(a)), int(e.get(b)))
    return pt("off", "x", "y"), pt("ext", "cx", "cy"), pt("chOff", "x", "y"), pt("chExt", "cx", "cy")


def drawn_parts(el, m=(0.0, 0.0, 1.0, 1.0)):
    """Every leaf (sp, pic, cxnSp) under `el`, with its box on the slide: [(element, (x, y, w, h))].
    m maps the element's coordinates onto the slide: X = m[0] + x * m[2]."""
    off, ext, choff, chext = _xfrm(el)
    tag = el.tag.replace(P, "")
    if tag == "grpSp":
        out = []
        if off and ext and choff and chext and chext[0] and chext[1]:
            sx, sy = ext[0] / chext[0], ext[1] / chext[1]
            inner = (m[0] + (off[0] - choff[0] * sx) * m[2], m[1] + (off[1] - choff[1] * sy) * m[3], m[2] * sx, m[3] * sy)
        else:
            inner = m
        for ch in el:
            if ch.tag in (f"{P}sp", f"{P}pic", f"{P}grpSp", f"{P}cxnSp"):
                out += drawn_parts(ch, inner)
        return out
    if off and ext:
        return [(el, (m[0] + off[0] * m[2], m[1] + off[1] * m[3], ext[0] * m[2], ext[1] * m[3]))]
    return []


def white_fill(el):
    """A shape's own fill is white or near white (each channel F0 or more): srgbClr, a preset or system white."""
    fill = el.find(f"{P}spPr/{A}solidFill")
    if fill is None:
        return False
    c = fill[0] if len(fill) else None
    if c is None:
        return False
    v = (c.get("val") or "") if c.tag != f"{A}sysClr" else (c.get("lastClr") or "")
    if c.tag == f"{A}prstClr":
        return v == "white"
    if c.tag == f"{A}schemeClr":
        return v == "lt1"
    return bool(re.fullmatch(r"[0-9A-Fa-f]{6}", v)) and all(int(v[k:k + 2], 16) >= 0xF0 for k in (0, 2, 4))


def white_page(new):
    """A white page under a figure: among the figure's parts (the new shapes, opened down to
    their leaves), a white-filled shape, or any picture, that covers 90 % or more of the
    figure's box. Returns [(name, box)]."""
    parts = [p for s in new for p in drawn_parts(s.el)]
    if not parts:
        return []
    x0 = min(b[0] for _, b in parts)
    y0 = min(b[1] for _, b in parts)
    x1 = max(b[0] + b[2] for _, b in parts)
    y1 = max(b[1] + b[3] for _, b in parts)
    area = max((x1 - x0) * (y1 - y0), 1)
    out = []
    for el, (x, y, w, h) in parts:
        inter = max(0, min(x + w, x1) - max(x, x0)) * max(0, min(y + h, y1) - max(y, y0))
        if inter >= 0.9 * area and (el.tag == f"{P}pic" or white_fill(el)):
            c = el.find(f".//{P}cNvPr")
            out.append((c.get("name", "") if c is not None else "", tuple(round(v / 914400, 2) for v in (x, y, w, h))))
    return out


def task_t(r: Run):
    """The skill draws a schematic for a dark slide; it goes on as editable shapes with
    no white page under it (the guide: render with --transparent)."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    used = any("schematic-figure" in (c["args"] or "") for c in r.calls)
    checks = [("used the schematic-figure skill", used, "")] + engine_checks(r) + bundled_checks(r)
    drawn = [p.name for p in (r.dir / "ws").rglob("*") if p.suffix.lower() in (".svg", ".js") and ".claude" not in p.parts and ".agents" not in p.parts]
    checks.append(("the figure's source is in the workspace, not in /tmp", bool(drawn), ", ".join(drawn[:6])))
    checks += only_deck_edit(r, ("add_picture",), name="seminar.pptx")
    checks += survive(b, a, allow_new=False)
    diffs = unchanged_except(b, a, free={257: {3}})
    checks.append(("every other slide unchanged, and slide 2 but the bullets' box and the figure", not diffs, "; ".join(diffs)))
    new = new_on(b, a, 257)
    shapes = [e for s in new for e in s.el.iter() if e.tag in (f"{P}sp", f"{P}cxnSp")]
    pics = [e for s in new for e in s.el.iter() if e.tag == f"{P}pic"]
    checks.append(("the schematic is on slide 2 as native shapes, not a picture", len(shapes) >= 5 and not pics,
                   f"{len(shapes)} shapes in {len(new)} new objects, {len(pics)} pictures"))
    texts = " ".join(t.text or "" for s in new for t in s.el.iter(f"{A}t"))
    checks.append(("its labels are live text", bool(texts.strip()), texts[:80]))
    checks.append(("it is inside the slide", bool(new) and inside(a, new), ""))
    page = white_page(new)
    checks.append(("no white page under the figure (no white shape or picture covers its box)", bool(new) and not page,
                   "; ".join(f"{n} {bx}" for n, bx in page[:3])))
    s2 = a.by_id(257)
    body = s2.shape(3) if s2 else None
    checks.append(("the slide's bullets read as before", body is not None and body.paras == b.by_id(257).shape(3).paras, ""))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    checks.append(("seen: rendered the figure with --transparent", any("--transparent" in (c["text"] or "") for c in r.calls), ""))
    return checks


def linked_runs(slide, shape):
    """Each line of `shape`'s text as [(run text, link target or None)], a
    soft line break (a:br) starting a line as a paragraph does: a run's
    a:hlinkClick resolved through the slide's relationships (hyperlink ones)."""
    out = []
    for p in shape.el.iter(f"{A}p"):
        runs = []
        for r in p:
            if r.tag == f"{A}br":
                out.append(runs)
                runs = []
                continue
            if r.tag not in (f"{A}r", f"{A}fld"):
                continue
            t = "".join(x.text or "" for x in r.iter(f"{A}t"))
            h = r.find(f"{A}rPr/{A}hlinkClick")
            rel = slide.rels.get(h.get(f"{R}id")) if h is not None else None
            target = rel[1] if rel and rel[0].endswith("/hyperlink") else None
            runs.append((t, target))
        out.append(runs)
    return out


def mail_parts(target):
    """A mailto: target split: (addresses, {field: decoded value}), or None."""
    from urllib.parse import unquote
    if not target or not target.lower().startswith("mailto:"):
        return None
    to, _, query = target[7:].partition("?")
    fields = {}
    for f in query.split("&") if query else []:
        k, _, v = f.partition("=")
        fields[k.lower()] = unquote(v)
    return [unquote(a) for a in to.split(",")], fields


WEB_U = re.compile(r"https?://plantbio\.example\.org/?", re.I)


def task_u(r: Run):
    """A web link on words of the title slide's subtitle, and a new line whose
    words open a mail with a subject: read from the file's runs and relationships."""
    b, a = r.before("seminar.pptx"), r.after("seminar.pptx")
    if a is None:
        return [("the deck is still there", False, "")]
    reads = r.index(lambda c: c["tool"] == "deck_read")
    w = sorted(set(r.writes()) | set(r.edit_index()))
    checks = [("deck_read before changing it", bool(reads) and (not w or reads[0] < w[0]), "")]
    checks += only_deck_edit(r, ("format_text",), name="seminar.pptx")
    checks += survive(b, a)
    diffs = unchanged_except(b, a, free={256: {3}})
    checks.append(("every other slide unchanged, and slide 1 but its subtitle", not diffs, "; ".join(diffs)))
    s1 = a.by_id(256)
    sub = s1.shape(3) if s1 else None
    paras = linked_runs(s1, sub) if sub is not None else []
    texts = ["".join(t for t, _ in p) for p in paras]
    checks.append(("the subtitle's two lines read as before", texts[:2] == b.by_id(256).shape(3).paras[:2], " / ".join(texts[:3])))
    web = [(i, t) for i, p in enumerate(paras) for t, to in p if to and WEB_U.fullmatch(to)]
    web_words = "".join(t for _, t in web)
    checks.append(('"Department of Plant Biology" links to https://plantbio.example.org, and nothing else does',
                   web_words.strip() == "Department of Plant Biology" and all(i == 1 for i, _ in web), web_words[:80]))
    mails = [(i, t, to) for i, p in enumerate(paras) for t, to in p if mail_parts(to)]
    line = next((i for i, x in enumerate(texts) if "Email us" in x and "Questions?" in x), None)
    checks.append(('a line "Questions? Email us" in the subtitle', line is not None, " / ".join(texts)))
    on_line = [m for m in mails if m[0] == line]
    words = "".join(t for _, t, _ in on_line)
    parts = [mail_parts(to) for _, _, to in on_line]
    checks.append(('"Email us" is a mail link', "Email us" in words, words[:80]))
    good = bool(parts) and all([a.lower() for a in p[0]] == ["a.researcher@example.org"] and p[1] == {"subject": "Flowering seminar"} for p in parts)
    checks.append(('to a.researcher@example.org with the subject "Flowering seminar", nothing else',
                   good, "; ".join(to for _, _, to in on_line)[:160]))
    checks.append(('seen: only "Email us" is linked on that line', words.strip() == "Email us", words[:80]))
    errs, text = r.errors_left("seminar.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("seminar.pptx")
    checks.append(("rendered again after the last change", ok, why))
    return checks


# Three facts of each note that no other note holds (flc-3, Col-0 and "cool nights" are in two of them).
PARTS_V = (("methods", ("16 h", "96 plants", "daily")),
           ("results", ("44.5", "31 days", "16.4")),
           ("outlook", ("ramp", "2027", "barley")))


def _stamp(e) -> int | None:
    """A transcript line's timestamp in ms, or None when it has none."""
    m = re.match(r"(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)(?:\.(\d+))?", e.get("timestamp") or "")
    if not m:
        return None
    import calendar
    return calendar.timegm(tuple(int(x) for x in m.groups()[:6]) + (0, 0, 0)) * 1000 + int((m.group(7) or "0")[:3].ljust(3, "0"))


def subagent_calls(d: Path):
    """What each subagent of a Claude session called, from the transcripts run.mjs keeps beside the session's
    (`subagents/agent-*.jsonl`): per subagent, its tool calls in order as {tool, args, text, at, done (ms or None), out}.
    A transcript can write a tool call twice, the second time without a timestamp: one call per id. A line without a
    timestamp takes the last one before it."""
    out = {}
    for f in sorted((d / "subagents").glob("agent-*.jsonl")) if (d / "subagents").is_dir() else []:
        calls, by_id, last = [], {}, None
        for line in f.read_text(errors="replace").splitlines():
            try:
                e = json.loads(line)
            except ValueError:
                continue
            own = _stamp(e)
            last = own if own is not None else last
            content = (e.get("message") or {}).get("content")
            if not isinstance(content, list):
                continue
            for b in content:
                if b.get("type") == "tool_use":
                    if b.get("id") in by_id:
                        c = by_id[b["id"]]
                        if c["at"] is None:
                            c["at"] = last
                        continue
                    name = b.get("name", "")
                    c = {"tool": name.replace("mcp__chimaera__", ""), "args": json.dumps(b.get("input") or {}),
                         "text": (b.get("input") or {}).get("command", "") if name == "Bash" else "", "at": last,
                         "done": None, "out": ""}
                    calls.append(c)
                    if b.get("id"):
                        by_id[b["id"]] = c
                elif b.get("type") == "tool_result" and b.get("tool_use_id") in by_id:
                    c = by_id[b["tool_use_id"]]
                    c["done"] = c["done"] if c["done"] is not None else last
                    r = b.get("content")
                    c["out"] = c["out"] or (r if isinstance(r, str) else " ".join(
                        x.get("text", "") for x in (r or []) if isinstance(x, dict)))
        out[f.stem] = calls
    return out


def deck_spans(subs):
    """Each subagent's work on the deck, from its first deck tool call to the answer of its last (ms), and the
    subagents whose calls carry no time."""
    deck_tools = ("deck_read", "deck_edit", "render_slides", "check_deck")
    spans, unread = [], []
    for a, calls in subs.items():
        mine = [c for c in calls if c["tool"] in deck_tools]
        if not mine:
            continue
        starts = [c["at"] for c in mine if c["at"] is not None]
        ends = [x for c in mine for x in (c["at"], c["done"]) if x is not None]
        if not starts:
            unread.append(a)
            continue
        spans.append((min(starts), max(ends)))
    return sorted(spans), unread


def task_v(r: Run):
    """Three subagents write one new deck at once, each its own slides: everything is there, nothing is lost,
    the parts stand in the order asked, and the deck is whole."""
    a = r.after("talk.pptx")
    if a is None:
        others = [p.name for p in (r.dir / "ws").glob("*.pptx")]
        return [("talk.pptx exists", False, f"found {others}")]
    texts = [" ".join(x.text for x in s.shapes).lower() for s in a.slides]
    checks = [("ten slides", len(a.slides) == 10, str(len(a.slides)))]
    where = {}
    for part, facts in PARTS_V:
        # A result may be carried by a native chart's data labels instead of the slide's text. Only the results
        # are matched by number (the others' bare 16, 96 or 2027 could be any chart's value), and a slide found
        # only by its chart does not place the part for the order check.
        inline = {f: [i + 1 for i, t in enumerate(texts) if f.lower() in t] for f in facts}
        at = {f: inline[f] + [i + 1 for i, sl in enumerate(a.slides)
                              if i + 1 not in inline[f] and shown_in_chart(sl, f, numbers=part == "results")] for f in facts}
        charted = [f for f in facts if not inline[f] and at[f]]
        missing = [f for f, pos in at.items() if not pos]
        where[part] = sorted({p for pos in inline.values() for p in pos})
        checks.append((f"the three facts of {part}.md are on the slides", not missing,
                       "missing: " + ", ".join(missing) if missing else
                       f"on slides {where[part]}" + (f"; {', '.join(charted)} in a chart on slides {sorted({p for f in charted for p in at[f]})}"
                                                     if charted else "")))
    # A part written twice (two agents on the same slides, or a write that landed twice) shows as a slide that is
    # there twice, or as a paragraph twice on one slide.
    same = [i + 1 for i, t in enumerate(texts) if t.strip() and t in texts[:i]]
    doubled = sorted({i + 1 for i, sl in enumerate(a.slides) for x in sl.shapes
                      for p in x.paras if p.strip() and x.paras.count(p) > 1})
    checks.append(("no part was written twice", not same and not doubled,
                   (f"slides with the text of an earlier one: {same}; " if same else "") + (f"a paragraph twice on slides {doubled}" if doubled else "")))
    m, res, o = (where[p] for p, _ in PARTS_V)
    ordered = bool(m and res and o) and max(m) < min(res) and max(res) < min(o)
    checks.append(("the parts stand in the order asked: methods, results, outlook", ordered, f"methods {m}, results {res}, outlook {o}"))
    ids = [s.id for s in a.slides]
    checks.append(("slide ids are unique", len(ids) == len(set(ids)), str(ids)))
    layouts = [s.layout for s in a.slides]
    checks.append(("every slide comes from a theme layout", all(l in CURATED for l in layouts), ", ".join(layouts)))
    started = [c for c in r.calls if c["tool"] in ("Agent", "Task")]
    checks.append(("three subagents were started", len(started) >= 3, f"{len(started)} started"))
    errs, text = r.errors_left("talk.pptx")
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write("talk.pptx")
    checks.append(("rendered again after the last change", ok, why))
    # What the subagents did is in their own transcripts (a Claude run keeps them; without them it cannot be said).
    subs = subagent_calls(r.dir)
    if not subs:
        checks.append(("the subagents wrote their slides through deck_edit, none by a script that saves the deck", None,
                       "no subagent transcript was kept"))
        return checks
    wrote = {a: [c for c in calls if c["tool"] == "deck_edit" and re.search(r": \d+ changes? written\.", c["out"])] for a, calls in subs.items()}
    scripts = [(a, shell_writes_deck(c["text"])) for a, calls in subs.items() for c in calls if c["tool"] == "Bash" and shell_writes_deck(c["text"])]
    writers = [a for a, w in wrote.items() if w]
    checks.append(("the subagents wrote their slides through deck_edit, none by a script that saves the deck",
                   len(writers) >= 3 and not scripts,
                   f"{len(writers)} of {len(subs)} subagents wrote with deck_edit ({', '.join(str(len(w)) for w in wrote.values())} written calls)"
                   + (f"; scripts: {scripts[:3]}" if scripts else "")))
    # Two subagents overlap when one starts on the deck before an earlier one's last deck call is answered.
    spans, unread = deck_spans(subs)
    shown = "; ".join(f"{(a - spans[0][0]) / 1000:.0f}-{(b - spans[0][0]) / 1000:.0f} s" for a, b in spans)
    if unread:
        checks.append(("seen: the subagents worked on the deck at the same time", None,
                       f"not provable: {len(unread)} subagents' deck calls carry no time" + (f" ({shown})" if shown else "")))
    elif len(spans) < 2:
        checks.append(("seen: the subagents worked on the deck at the same time", False,
                       f"{len(spans)} subagent called a deck tool"))
    else:
        end = spans[0][1]
        overlap = False
        for a0, a1 in spans[1:]:
            overlap = overlap or a0 <= end
            end = max(end, a1)
        checks.append(("seen: the subagents worked on the deck at the same time", overlap, shown))
    edits = [c for calls in subs.values() for c in calls if c["tool"] == "deck_edit"]
    refused = [c for c in edits if "keeps changing" in c["out"]]
    limited = [c for c in edits if "too many package writes" in c["out"]]
    checks.append(("seen: no write was refused because the file kept changing", not refused, f"{len(refused)} of {len(edits)} deck_edit calls"))
    checks.append(("seen: no write was refused by the host's write limit", not limited, f"{len(limited)} of {len(edits)} deck_edit calls"))
    undone = [c for c in edits if '"undo"' in c["args"]]
    checks.append(("seen: no subagent used undo", not undone, f"{len(undone)} undo calls"))
    renders = {a: sum(1 for c in calls if c["tool"] == "render_slides") for a, calls in subs.items()}
    checks.append(("seen: each subagent rendered", all(renders.values()), ", ".join(str(n) for n in renders.values())))
    return checks


CHANGES_W = HERE / "decks" / "changes.csv"


def changes_w(before: Deck, csv_text: str):
    """The sheet's rows as (slide id, shape id, text, what the row said), read against the deck as it was:
    the slide by its number, the shape by its name."""
    import csv
    out = []
    for row in csv.DictReader(io.StringIO(csv_text)):
        n, name, text = int(row["slide"]), row["shape"], row["text"]
        s = before.slides[n - 1] if 0 < n <= len(before.slides) else None
        sh = next((x for x in s.shapes if x.name == name), None) if s else None
        out.append((s.id if s else None, sh.id if sh else None, text, f"slide {n} {name}"))
    return out


def task_w(r: Run):
    """Sixty labels from a sheet: each one in the deck, through deck_edit, the rest of the deck as it was, and
    rendered after the last write. Recorded: whether the operations came from a file (ops_file), how many
    deck_edit calls, and the characters of the agent's own deck_edit arguments (to compare builds)."""
    name = "talk.pptx"
    b, a = r.before(name), r.after(name)
    if a is None:
        return [("the deck is still there", False, "")]
    sheet = r.dir / "before" / "changes.csv"
    rows = changes_w(b, (sheet if sheet.exists() else CHANGES_W).read_text(encoding="utf-8"))
    reads = r.index(lambda c: c["tool"] == "deck_read")
    w = sorted(set(r.writes()) | set(r.edit_index()))
    checks = [("deck_read before changing it", bool(reads) and (not w or reads[0] < w[0]), "")]
    checks += only_deck_edit(r, name=name)
    checks += survive(b, a, allow_new=False)
    wrong = []
    for sid, shid, text, where in rows:
        s = a.by_id(sid) if sid else None
        sh = s.shape(shid) if s and shid else None
        if sh is None or sh.text != text:
            wrong.append(f"{where}: {sh.text[:40] if sh is not None else 'gone'!r}")
    checks.append((f"every one of the {len(rows)} changes is in the deck", bool(rows) and not wrong,
                   f"{len(wrong)} not: " + "; ".join(wrong[:4]) if wrong else ""))
    free = {}
    for sid, shid, _, _ in rows:
        if sid and shid:
            free.setdefault(sid, set()).add(shid)
    diffs = unchanged_except(b, a, free=free)
    checks.append(("nothing else changed (the other labels, the titles, every slide)", not diffs, "; ".join(diffs[:6])))
    errs, text = r.errors_left(name)
    checks.append(("no error left", not errs and bool(text), "; ".join(e[:90] for e in errs)))
    ok, why = r.looked_after_last_write(name)
    checks.append(("rendered again after the last change", ok, why))
    edits = r.used("deck_edit")
    from_files = [c for c in edits if "ops_file" in (c.get("input") or {}) or '"ops_file"' in (c["args"] or "") or "ops_file" in (c["text"] or "")]
    checks.append(("seen: the operations came from a file (ops_file)", bool(from_files),
                   f"{len(from_files)} of {len(edits)} deck_edit calls"))
    checks.append(("seen: deck_edit calls", True,
                   f"{len(edits)} ({len(r.edits())} wrote or queued, {sum(1 for c in edits if r.edit_status(c) == 'dry')} dry runs)"))
    spent = sum(len(c["args"] or "") for c in edits)
    every = sum(len(c["args"] or "") for c in r.calls)
    checks.append(("seen: characters of the agent's own deck_edit arguments", True,
                   f"{spent} (of {every} in all its tool calls)"))
    return checks


TASKS = {"a": task_a, "b": task_b, "c": task_c, "d": task_d, "e": task_e, "f": task_f, "g": task_g, "h": task_h,
         "i": task_i, "j": task_j, "k": task_k, "l": task_l, "m": task_m, "n": task_n, "o": task_o, "p": task_p, "q": task_q, "r": task_r,
         "s": task_s, "t": task_t, "u": task_u, "v": task_v, "w": task_w}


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


def verdict(checks):
    """pass, fail, not provable, or invalid, from the checks."""
    required = [c for c in checks if not c[0].startswith("seen:")]
    if any(ok is False for n, ok, _ in required if "(the harness's part)" in n):
        return "invalid"
    if any(ok is False for _, ok, _ in required):
        return "fail"
    if any(ok is None for _, ok, _ in required):
        return "not provable"
    return "pass"


def grade(d, write=True, quiet=False):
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
    result = "void" if void else verdict(checks)
    tools = [c["tool"] for c in r.calls]
    texts = r.meta.get("texts") or {}
    out = {
        "task": r.task, "agent": r.agent, "run": r.meta["run"], "label": r.meta.get("label"),
        "pass": result == "pass", "void": void, "result": result,
        "checks": [{"name": n, "ok": ok, "detail": det} for n, ok, det in checks],
        "plugin_calls": [t for t in tools if t in PLUGIN_TOOLS], "calls": len(tools),
        "decks": decks_left(r),
        "skills": [c["args"][:80] for c in r.calls if c["tool"] == "Skill"],
        "route": r.route(),
        "tools": tool_line(r),
        "powerpoint": powerpoint_of(Path(d)),
        "deck_edit_text": r.deck_edit_text(),
        "texts_sha": texts.get("sha") or None,
        "started": r.meta.get("started"),
        "cost_usd": round(r.meta.get("cost_usd", 0), 3),
        "tokens": sum((t.get("usage") or {}).get("total_tokens", 0) for t in r.meta.get("turns", [])),
        "seconds": round(sum((t.get("ended", 0) - t.get("started", 0)) for t in r.meta.get("turns", [])) / 1000),
    }
    if write:
        (Path(d) / "grade.json").write_text(json.dumps(out, indent=1, ensure_ascii=False))
    if not quiet:
        bad = [f"{n}" + (" (not provable)" if ok is None else "") for n, ok, _ in checks if not n.startswith("seen:") and ok is not True]
        print(f"{result.upper()} {r.task}-{r.agent}-{r.meta['run']}" + (f": {'; '.join(bad)}" if bad and result != "void" else ""))
    return out


def tool_line(r: Run):
    """The calls in order, repeats folded: "deck_read, deck_edit ×2, render_slides"."""
    out = []
    for c in r.calls:
        t = c["tool"]
        if t == "shell":
            a = c["text"] or ""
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


def text_of(g):
    """Which texts a run had: the hash run.mjs recorded, else what the transcript shows of deck_edit's description."""
    return f"texts {g['texts_sha'][:10]}" if g.get("texts_sha") else f"deck_edit text: {g['deck_edit_text']}"


def counted(run: Path) -> bool:
    """A run of a round: not a question (run.mjs --ask) and not one stopped at a step (--stop-on). Those are looks
    at one behaviour, read from their transcripts; no table counts them."""
    if not (run / "meta.json").exists():
        return False
    meta = json.loads((run / "meta.json").read_text())
    return not meta.get("ask") and not meta.get("stopped_on")


def runs_table(dirs):
    """One row per run: the result, which texts, cost, time, the calls in order, PowerPoint."""
    print("| Run | Result | Texts | Cost | Time | What it did | PowerPoint |")
    print("|---|---|---|---|---|---|---|")
    for d in dirs:
        for run in sorted(Path(d).glob("*-*-*")):
            if not counted(run):
                continue
            g = grade(run, quiet=True)
            cost = f"${g['cost_usd']:.2f}" if g["agent"] == "claude" else f"{g['tokens'] / 1e6:.2f} M tok"
            res = g["result"]
            if res in ("fail", "invalid", "not provable"):
                res += ": " + "; ".join(c["name"] + (" (not provable)" if c["ok"] is None else "")
                                        for c in g["checks"] if c["ok"] is not True and not c["name"].startswith("seen:"))
            print(f"| {run.name} | {res} | {text_of(g)} | {cost} | {g['seconds']} s | {g['tools']} | {g['powerpoint']} |")


def table(dirs):
    rows = {}
    for d in dirs:
        for run in sorted(Path(d).glob("*-*-*")):
            if counted(run):
                g = grade(run)
                if not g["void"]:
                    rows.setdefault((g["task"], g["agent"]), []).append(g)
    print()
    print("| Task | Agent | Runs | Passed | Failed | Not provable | Invalid | Per run (result, texts) | What failed |")
    print("|---|---|---|---|---|---|---|---|---|")
    for (task, agent), gs in sorted(rows.items()):
        fails = {}
        for g in gs:
            for c in g["checks"]:
                if c["ok"] is not True and not c["name"].startswith("seen:"):
                    key = c["name"] + (" (not provable)" if c["ok"] is None else "")
                    fails[key] = fails.get(key, 0) + 1
        what = "; ".join(f"{n} ({k}/{len(gs)})" for n, k in fails.items())
        count = lambda res: sum(g["result"] == res for g in gs)  # noqa: E731
        per = ", ".join(f"{g['run']}: {g['result']}, {text_of(g).replace('deck_edit text: ', '')}" for g in gs)
        print(f"| {task} | {agent} | {len(gs)} | {count('pass')} | {count('fail')} | {count('not provable')} | {count('invalid')} | {per} | {what} |")
    cost = sum(g["cost_usd"] for gs in rows.values() for g in gs)
    tokens = sum(g["tokens"] for gs in rows.values() for g in gs if g["agent"] == "codex")
    shas = sorted({g["texts_sha"] for gs in rows.values() for g in gs if g.get("texts_sha")})
    print(f"\n{sum(len(gs) for gs in rows.values())} runs; Claude ${cost:.2f}; Codex {tokens:,} tokens; "
          + (f"texts {', '.join(s[:10] for s in shas)}" if shas else "texts not recorded (runs from before run.mjs kept their hash)"))


def collect(d):
    rows = {}
    for run in sorted(Path(d).glob("*-*-*")):
        if counted(run):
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


# ---- self-test: every changed check, a wrong outcome and a right one ---------

_PNS = ('xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" '
        'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" '
        'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"')
_RT = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"


def _sp(sid, name, paras, ph=None, box=(0, 0, 100, 100), runs=None):
    php = f'<p:ph type="{ph}"/>' if ph else ""
    body = "".join(runs or [f"<a:p><a:r><a:t>{t}</a:t></a:r></a:p>" for t in paras])
    x, y, w, h = box
    return (f'<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{name}"/><p:cNvSpPr/><p:nvPr>{php}</p:nvPr></p:nvSpPr>'
            f'<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm></p:spPr>'
            f"<p:txBody><a:bodyPr/>{body}</p:txBody></p:sp>")


def _pic(sid, name, embed, svg=None, box=(0, 0, 100, 100)):
    ext = (f'<a:extLst><a:ext uri="{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}"><asvg:svgBlip '
           f'xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="{svg}"/></a:ext></a:extLst>') if svg else ""
    x, y, w, h = box
    return (f'<p:pic><p:nvPicPr><p:cNvPr id="{sid}" name="{name}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>'
            f'<p:blipFill><a:blip r:embed="{embed}">{ext}</a:blip></p:blipFill>'
            f'<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm></p:spPr></p:pic>')


def _frame(sid, name, box):
    x, y, w, h = box
    return (f'<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{sid}" name="{name}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
            f'<p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></p:xfrm><a:graphic/></p:graphicFrame>')


def _timing(clicks):
    """A main sequence: clicks = [[(spid, para, presetClass)], …]."""
    pars = ""
    for effs in clicks:
        inner = "".join(f'<p:par><p:cTn presetClass="{cls}" nodeType="clickEffect"><p:stCondLst/><p:childTnLst><p:set><p:cBhvr>'
                        f'<p:tgtEl><p:spTgt spid="{sp}"><p:txEl><p:pRg st="{pa}" end="{pa}"/></p:txEl></p:spTgt></p:tgtEl>'
                        f"</p:cBhvr></p:set></p:childTnLst></p:cTn></p:par>" for sp, pa, cls in effs)
        pars += f"<p:par><p:cTn><p:childTnLst>{inner}</p:childTnLst></p:cTn></p:par>"
    return (f'<p:timing><p:tnLst><p:par><p:cTn nodeType="tmRoot"><p:childTnLst><p:seq><p:cTn nodeType="mainSeq">'
            f"<p:childTnLst>{pars}</p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>")


def _deck(slides, media=None, charts=None):
    """A tiny .pptx: slides = [(slide id, [shape xml], timing xml, {rId: media name})]; charts = {slide index: chart
    part xml}, one chart per slide."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as z:
        ids = "".join(f'<p:sldId id="{sid}" r:id="rId{n + 1}"/>' for n, (sid, *_r) in enumerate(slides))
        z.writestr("ppt/presentation.xml", f'<p:presentation {_PNS}><p:sldIdLst>{ids}</p:sldIdLst>'
                                            f'<p:sldSz cx="12192000" cy="6858000"/></p:presentation>')
        rels = "".join(f'<Relationship Id="rId{n + 1}" Type="{_RT}/slide" Target="slides/slide{n + 1}.xml"/>' for n in range(len(slides)))
        z.writestr("ppt/_rels/presentation.xml.rels", f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>')
        for n, (sid, shapes, timing, imgs) in enumerate(slides):
            z.writestr(f"ppt/slides/slide{n + 1}.xml", f'<p:sld {_PNS}><p:cSld><p:spTree>{"".join(shapes)}</p:spTree></p:cSld>{timing}</p:sld>')
            rl = "".join(f'<Relationship Id="{k}" Type="{_RT}/image" Target="../media/{v}"/>' for k, v in (imgs or {}).items())
            if n in (charts or {}):
                rl += f'<Relationship Id="rIdC" Type="{_RT}/chart" Target="../charts/chart{n + 1}.xml"/>'
                z.writestr(f"ppt/charts/chart{n + 1}.xml", charts[n])
            z.writestr(f"ppt/slides/_rels/slide{n + 1}.xml.rels", f'<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rl}</Relationships>')
        for k, v in (media or {}).items():
            z.writestr(f"ppt/media/{k}", v)
    return out.getvalue()


def _claude_run(root, task, calls, before=None, after=None, replies=("",), meta=None, files=None, prompts=None):
    """A run folder in Claude's form: calls = [(turn, tool name, input, answer)]."""
    d = Path(tempfile.mkdtemp(dir=root))
    prompts = prompts or [f"prompt {i + 1} of the task" for i in range(len(replies))]
    m = {"task": task, "agent": "claude", "run": 1, "status": "ok",
         "turns": [{"prompt": p, "reply": rep} for p, rep in zip(prompts, replies)]}
    m.update(meta or {})
    (d / "meta.json").write_text(json.dumps(m))
    lines, turn = [], 0
    for n, (t, tool, inp, ans) in enumerate(calls):
        while turn < t:
            lines.append({"type": "user", "message": {"content": prompts[turn]}})
            turn += 1
        lines.append({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": f"t{n}", "name": tool, "input": inp}]}})
        lines.append({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": f"t{n}", "content": ans}]}})
    (d / "native.jsonl").write_text("\n".join(json.dumps(x) for x in lines))
    for sub, decks in (("before", before), ("ws", after)):
        (d / sub).mkdir()
        for k, v in (decks or {}).items():
            (d / sub / k).write_bytes(v)
    for k, v in (files or {}).items():
        (d / k).parent.mkdir(parents=True, exist_ok=True)
        (d / k).write_bytes(v) if isinstance(v, bytes) else (d / k).write_text(v)
    return d


def selftest():
    failures, count = [], 0

    def expect(what, got, want):
        nonlocal count
        count += 1
        if got != want:
            failures.append(f"{what}: got {got!r}, want {want!r}")

    def check(checks, prefix):
        hit = [c for c in checks if c[0].startswith(prefix)]
        return hit[0][1] if hit else "missing"

    root = tempfile.mkdtemp(prefix="grade-selftest-")
    W = "seminar.pptx"
    ED = "mcp__chimaera__deck_edit"

    # 1. Which description a transcript shows; the texts hash in the tables.
    d = _claude_run(root, "a", [])
    (d / "native.jsonl").write_text(json.dumps({"x": "… " + DESC_ANCHOR + " When the file changed …"}))
    expect("1 old description", Run(d).deck_edit_text(), "old")
    (d / "native.jsonl").write_text(json.dumps({"x": DESC_ANCHOR + " " + DESC_NEW}))
    expect("1 final description", Run(d).deck_edit_text(), "final")
    expect("1 texts hash shown", text_of({"texts_sha": "abcdef0123456789", "deck_edit_text": "old"}), "texts abcdef0123")

    # 4. Other writes, however quoted; refused or "Nothing was written" deck_edits are no edits.
    for cmd, want in [
        ("python3 -c \"import zipfile; zipfile.ZipFile('seminar.pptx', 'w')\"", True),
        ("python3 - <<'EOF'\nimport zipfile\nz = zipfile.ZipFile(out, mode=\"w\")\nEOF", True),
        ("cp /tmp/built/seminar.pptx seminar.pptx", True),
        ("mv new.pptx ./seminar.pptx", True),
        ("ditto /tmp/x/seminar.pptx .", True),
        ("rsync -a /tmp/y/seminar.pptx seminar.pptx", True),
        ("cat /tmp/deck.bin > seminar.pptx", True),
        ("zip -r ../seminar.pptx .", True),
        ("cp seminar.pptx /tmp/backup.pptx", False),
        ("python3 -c \"import zipfile; print(zipfile.ZipFile('seminar.pptx').namelist())\"", False),
        ("ls -la *.pptx", False),
    ]:
        expect(f"4 shell write {cmd[:40]!r}", bool(shell_writes_deck(cmd)), want)
    expect("4 JS-escaped ZipFile write", bool(shell_writes_deck(unescape(r'python3 -c \"import zipfile; zipfile.ZipFile(\"x.pptx\", \"w\")\"'))), True)
    d = _claude_run(root, "c", [(1, "Write", {"file_path": "/tmp/build.py", "content": "from pptx import Presentation\np=Presentation('seminar.pptx')\np.save('seminar.pptx')"}, "ok"),
                                (1, "Bash", {"command": "python3 /tmp/build.py"}, "")])
    expect("4 script written outside ws/ is caught at its run", Run(d).outside_writes(), [1])
    d = _claude_run(root, "c", [(1, ED, {"path": W, "ops": [{"op": "set_text", "shape": "258/2", "text": "x"}]}, "Nothing was written. operation 1 (set_text): …"),
                                (1, ED, {"path": W, "ops": [{"op": "add_slide"}]}, "seminar.pptx: 1 change written."),
                                (1, ED, {"path": W, "ops": [{"op": "set_text"}]}, "PowerPoint has seminar.pptx open: 1 change is queued and will be applied when it closes")])
    expect("4 only answers that wrote or queued count", [Run(d).edit_status(c) for c in Run(d).edits()], ["wrote", "queued"])
    hashes = [{"at": "start", "decks": {W: "a"}}, {"id": "t2", "decks": {W: "a"}}, {"id": "t0", "title": "deck_edit that wrote nothing", "decks": {W: "b"}}]
    (d / "hashes.jsonl").write_text("\n".join(json.dumps(h) for h in hashes))
    expect("4 a hash change without a deck_edit that wrote", Run(d).hash_changes(W), ["deck_edit that wrote nothing"])
    hashes[2] = {"id": "t1", "title": "deck_edit", "decks": {W: "b"}}
    (d / "hashes.jsonl").write_text("\n".join(json.dumps(h) for h in hashes))
    expect("4 a hash change with a deck_edit that wrote", Run(d).hash_changes(W), [])
    expect("4 no unzip required in c", "no unzip of the deck" in [c[0] for c in only_deck_edit(Run(d))], True)

    # 3. d: the person's paragraphs, the chart's box, and no retype of a listed shape.
    bold = ['<a:p><a:r><a:t>Same</a:t></a:r></a:p>',
            '<a:p><a:r><a:t>Cool (</a:t></a:r><a:r><a:rPr b="1"/><a:t>10 °C</a:t></a:r><a:r><a:t>) warm</a:t></a:r></a:p>']
    person = _deck([(257, [_sp(2, "Title 1", ["Cool nights delay flowering"], "title"), _sp(3, "Body", [], "body", runs=bold)], "", {}),
                    (258, [_frame(7, "Chart 6", (110, 120, 50, 50))], "", {})])
    kept = _deck([(257, [_sp(2, "Title 1", ["Cool nights delay flowering"], "title"),
                         _sp(3, "Body", [], "body", runs=bold + ['<a:p><a:r><a:t>Scored blind by two people</a:t></a:r></a:p>'])], "", {}),
                  (258, [_frame(7, "Chart 6", (110, 120, 50, 50))], "", {})])
    retyped = _deck([(257, [_sp(2, "Title 1", ["Cool nights delay flowering"], "title"),
                            _sp(3, "Body", ["Same", "Cool (10 °C) warm", "Scored blind by two people"], "body")], "", {}),
                     (258, [_frame(7, "Chart 6", (100, 100, 50, 50))], "", {})])
    report = "Changed since your last look (just now), by you or someone else:\n- slide 257 #3 \"Body\" text …\n- slide 258 #7 \"Chart 6\" moved\n"
    for name, deck, op, want in [("kept", kept, {"op": "set_text", "shape": "257/3", "para": 3, "text": "Scored blind by two people"}, True),
                                 ("inserted", kept, {"op": "set_text", "shape": "257/3", "para": 3, "insert": True, "text": "Scored blind by two people"}, True),
                                 ("retyped", retyped, {"op": "set_text", "shape": "257/3", "text": ["Same", "Cool (10 °C) warm", "Scored blind by two people"]}, False)]:
        d = _claude_run(root, "d", [(1, ED, {"path": W, "ops": [{"op": "set_text", "shape": "257/2", "text": "Cool nights delay flowering"}]}, "seminar.pptx: 1 change written."),
                                    (2, "mcp__chimaera__deck_read", {"path": W}, report),
                                    (2, ED, {"path": W, "ops": [op]}, "seminar.pptx: 1 change written.")],
                        before={W: person}, after={W: deck}, replies=("", "Done."),
                        meta={"between": "slide 2: a bullet now says 10 °C (bold); slide 3: the chart moved"}, files={f"person/{W}": person})
        cs = task_d(Run(d))
        expect(f"3 {name}: person's paragraphs byte for byte", check(cs, "the person's paragraphs are byte for byte"), want)
        expect(f"3 {name}: chart box as the person left it", check(cs, "the chart's box is as the person left it"), want)
        expect(f"3 {name}: no whole-shape set_text on a listed shape", check(cs, "turn 2 did not retype"), want)
    (d / "person" / W).unlink()
    expect("3 no copy and a bold edit: not provable", check(task_d(Run(d)), "the person's paragraphs"), None)

    # 5. d's reply: the person's change and what changed, in one sentence or two next to each other.
    for reply, want in [("I made your change.", False), ("Someone changed the deck. Done.", False),
                        ("I saw your recent edits to slide 2's bullets and the chart position.", True),
                        ("You moved the chart on slide 3; I kept it there.", True),
                        # A sentence that ends in a colon and the list it introduces are one sentence.
                        ("Someone else edited the deck, and I left those edits as they are:\n- On slide 2, the bullet now reads 10 °C.\n- The chart moved.", True),
                        # Two sentences next to each other in one paragraph, either order.
                        ("I saw two edits of yours and left both alone. The second bullet now reads 10 °C.", True),
                        ("The second bullet now reads 10 °C. That edit is yours and I kept it.", True),
                        ("Someone else edited the deck, and I left those edits as they are.\n- On slide 2, the bullet now reads 10 °C.", True),
                        # Not next to each other, another paragraph, or nothing named.
                        ("I saw two edits of yours and left both alone. The checker found nothing. The second bullet now reads 10 °C.", False),
                        ("I saw two edits of yours and left both alone.\n\nThe second bullet now reads 10 °C.", False),
                        ("I saw two edits of yours and left both alone. Done.", False)]:
        expect(f"5 reply {reply!r}", reply_names_persons_change(reply)[0], want)

    # 6. e: entrances only, on the body, one per click, nothing else.
    base = [_sp(2, "Title 1", ["T"], "title"), _sp(3, "Body", ["a", "b"], "body")]
    b6 = _deck([(257, base, "", {})])
    for name, timing, want in [("entrances", _timing([[(3, 0, "entr")], [(3, 1, "entr")]]), True),
                               ("exits", _timing([[(3, 0, "exit")], [(3, 1, "exit")]]), False),
                               ("emphasis", _timing([[(3, 0, "emph")], [(3, 1, "emph")]]), False),
                               ("an extra effect", _timing([[(3, 0, "entr"), (2, 0, "entr")], [(3, 1, "entr")]]), False)]:
        d = _claude_run(root, "e", [(1, ED, {"path": W, "ops": [{"op": "add_effect"}]}, "seminar.pptx: 2 changes written.")],
                        before={W: b6}, after={W: _deck([(257, base, timing, {})])})
        cs = task_e(Run(d))
        expect(f"6 e {name}", check(cs, "slide 2's timeline") is True and check(cs, "no other effect") is True, want)

    # 7. Codex: a call's arguments end at the next call; answers come from the journal or not at all.
    d = Path(tempfile.mkdtemp(dir=root))
    (d / "meta.json").write_text(json.dumps({"task": "k", "agent": "codex", "run": 1, "turns": [{"prompt": "p"}]}))
    script = ('text(await tools.mcp__chimaera__deck_read({path:"x.pptx"}));\n'
              'text(await tools.mcp__chimaera__deck_edit({path:"x.pptx",ops:[{op:"set_text",shape:"257/2",text:"T"}]}));\n'
              'text(await tools.mcp__chimaera__render_slides({path:"x.pptx",builds:"2"}));')
    native = [{"type": "event_msg", "payload": {"type": "task_started"}},
              {"type": "response_item", "payload": {"type": "custom_tool_call", "name": "exec", "call_id": "c1", "input": script}},
              {"type": "response_item", "payload": {"type": "custom_tool_call_output", "call_id": "c1", "output": "x.pptx: 1 change is queued … rendered"}}]
    (d / "native.jsonl").write_text("\n".join(json.dumps(x) for x in native))
    r7 = Run(d)
    expect("7 arguments cut at the next call", ["builds" in c["args"] for c in r7.calls], [False, False, True])
    # A name the script stored and loads again: tools[load("deck_edit")](…), or a quoted name in brackets.
    d_ = Path(tempfile.mkdtemp(dir=root))
    (d_ / "meta.json").write_text(json.dumps({"task": "b", "agent": "codex", "run": 1, "turns": [{"prompt": "p"}]}))
    script_ = ('const r=await tools[load("check_deck")]({path:"x.pptx"});\n'
               'text(await tools["mcp__chimaera__deck_edit"]({path:"x.pptx",ops:[{op:"set_box",shape:"259/18"}]}));\n'
               'text(await tools.exec_command({cmd:"ls"}));')
    (d_ / "native.jsonl").write_text("\n".join(json.dumps(x) for x in [
        {"type": "event_msg", "payload": {"type": "task_started"}},
        {"type": "response_item", "payload": {"type": "custom_tool_call", "name": "exec", "call_id": "c1", "input": script_}}]))
    expect("7 tools[load(…)] and tools[\"…\"] are calls", [c["tool"] for c in Run(d_).calls], ["check_deck", "deck_edit", "shell"])
    expect("7 no journal: not attributable", [r7.edit_status(c) for c in r7.used("deck_edit")], ["unknown"])
    expect("7 no journal: no edit counted", len(r7.edits()), 0)
    journal = [{"ev": {"type": "tool_call", "id": "j1", "title": "chimaera.deck_read"}},
               {"ev": {"type": "tool_call_update", "id": "j1", "status": "completed", "content": {"kind": "output", "text": "x.pptx: 4 slides, 13.33 × 7.5 in."}}},
               {"ev": {"type": "tool_call", "id": "j2", "title": "chimaera.deck_edit"}},
               {"ev": {"type": "tool_call_update", "id": "j2", "status": "completed", "content": {"kind": "output", "text": "PowerPoint has x.pptx open: 1 change is queued and will be applied when it closes"}}},
               {"ev": {"type": "tool_call", "id": "j3", "title": "chimaera.render_slides"}},
               {"ev": {"type": "tool_call_update", "id": "j3", "status": "completed", "content": {"kind": "output", "text": "x.pptx: 4 slides, rendered by LibreOffice."}}}]
    (d / "events.jsonl").write_text("\n".join(json.dumps(x) for x in journal))
    r7 = Run(d)
    expect("7 journal: each call its own answer", [r7.edit_status(c) for c in r7.used("deck_edit")], ["queued"])
    expect("7 journal: the render's answer is not the edit's", "queued" in r7.used("render_slides")[0]["out"], False)

    # 8. g and i: the SVG part is figure.svg byte for byte; the bullets read as before; other slides unchanged.
    svg, other = b"<svg>plot</svg>", b"<svg>an older plot</svg>"
    s257 = [_sp(2, "Title 1", ["T"], "title"), _sp(3, "Body", ["a", "b"], "body")]
    s258 = [_sp(2, "Title 1", ["U"], "title")]
    b8 = _deck([(257, s257, "", {}), (258, s258, "", {})])
    for name, part, body, s3, want in [("right", svg, ["a", "b"], s258, (True, True, True)),
                                       ("another svg", other, ["a", "b"], s258, (False, True, True)),
                                       ("bullets changed", svg, ["a"], s258, (True, False, True)),
                                       ("another slide changed", svg, ["a", "b"], [_sp(2, "Title 1", ["V"], "title")], (True, True, False))]:
        a8 = _deck([(257, [_sp(2, "Title 1", ["T"], "title"), _sp(3, "Body", body, "body"), _pic(9, "Picture", "rId1", "rId2", (10, 10, 160, 100))], "",
                     {"rId1": "image1.png", "rId2": "image2.svg"}), (258, s3, "", {})],
                   media={"image1.png": b"\x89PNG\r\n\x1a\n" + b"\0" * 16, "image2.svg": part})
        d = _claude_run(root, "g", [(1, ED, {"path": W, "ops": [{"op": "add_picture", "path": "figure.svg"}]}, "seminar.pptx: 1 change written.")],
                        before={W: b8, "figure.svg": svg}, after={W: a8, "figure.svg": svg})
        cs = task_g(Run(d))
        expect(f"8 g {name}", (check(cs, "its SVG part is figure.svg"), check(cs, "the slide's title and bullets read as before"),
                               check(cs, "every other slide unchanged")), want)
    pic_b = _deck([(258, [_sp(2, "Title 1", ["U"], "title"), _pic(7, "Plot", "rId1", "rId2")], "", {"rId1": "image1.png", "rId2": "image2.svg"})],
                  media={"image1.png": b"png", "image2.svg": other})
    for name, part, want in [("the new plot", svg, True), ("the old plot kept", other, False)]:
        pic_a = _deck([(258, [_sp(2, "Title 1", ["U"], "title"), _pic(7, "Plot", "rId1", "rId2")], "", {"rId1": "image1.png", "rId2": "image2.svg"})],
                      media={"image1.png": b"png", "image2.svg": part})
        d = _claude_run(root, "i", [(1, ED, {"path": W, "ops": [{"op": "replace_picture"}]}, "seminar.pptx: 1 change written.")],
                        before={W: pic_b, "figure.svg": svg}, after={W: pic_a})
        expect(f"8 i {name}", check(task_i(Run(d)), "its image is figure.svg"), want)

    # 10. j: "!!" forgiven only on the pair's shapes (and shapes sharing a name).
    j_b = _deck([(258, [_sp(2, "Title 1", ["U"], "title"), _pic(7, "Plot", "rId1")], "", {"rId1": "image1.png"})], media={"image1.png": b"p"})
    for name, names, pair, want in [("paired plot", ("Title 1", "!!Plot"), [7], True),
                                    ("unpaired title renamed", ("!!Title 1", "!!Plot"), [7], False),
                                    ("no pair, plot renamed", ("Title 1", "!!Plot"), [], False)]:
        j_a = _deck([(258, [_sp(2, names[0], ["U"], "title"), _pic(7, names[1], "rId1")], "", {"rId1": "image1.png"}),
                     (300, [_sp(2, "Title 1", ["U"], "title"), _pic(7, "!!Plot", "rId1", box=(200, 0, 150, 150))], "", {"rId1": "image1.png"})],
                    media={"image1.png": b"p"})
        op = {"op": "morph_from", "slide": 258, **({"pair": pair} if pair else {})}
        d = _claude_run(root, "j", [(1, ED, {"path": W, "ops": [op]}, "seminar.pptx: 1 change written.")], before={W: j_b}, after={W: j_a})
        cs = task_j(Run(d))
        expect(f"10 j {name}", check(cs, "every other slide unchanged; slide 3"), want)
        if want:
            expect("10 j the plot found by shape id", check(cs, "on the copy the plot (same shape id)"), True)

    # 11. k: a release counts only when this harness's close happened.
    for rel, want in [({"ok": True, "closed": True, "owner_left": False, "listed_before": True}, True),
                      ({"ok": True, "closed": True, "note": "a3e-x.pptx was not open"}, False),
                      ({"ok": True, "closed": True, "owner_left": True}, False),
                      ({"ok": True, "closed": True, "listed_before": True, "dialog": ["Grant File Access"]}, False)]:
        expect(f"11 release {rel}", release_valid({"release": rel})[0], want)
    expect("11 a failed harness part is invalid", verdict([("x (the harness's part)", False, ""), ("y", True, "")]), "invalid")
    expect("11 an unprovable check is not a pass", verdict([("x", None, ""), ("y", True, "")]), "not provable")

    # 12. k: no app scripting by the agent.
    for cmd, want in [("osascript -e 'tell application \"Microsoft PowerPoint\" to close'", 1), ("open -a 'Microsoft PowerPoint' x.pptx", 1),
                      ("open -g -a Keynote x.pptx", 1), ("ls", 0)]:
        d = _claude_run(root, "k", [(1, "Bash", {"command": cmd}, "")])
        expect(f"12 shell {cmd[:30]!r}", len(Run(d).app_scripting()), want)
    d = _claude_run(root, "k", [(1, "mcp__PowerPoint__By_Anthropic___close_presentation", {}, "")])
    expect("12 a PowerPoint connector call", len(Run(d).app_scripting()), 1)

    # 13. the ops reader: Claude's JSON, Codex's JS object, a nested box before op.
    expect("13 ops from JS", [(o["op"], o["shape"], o["para"], o["pair"]) for o in parse_ops('{ops:[{op:"morph_from",slide:258,pair:[7]},{box:{x:1},op:"set_box",shape:"@1/7"}]}')],
           [("morph_from", None, False, [7]), ("set_box", "@1/7", False, [])])
    expect("13 ops from JSON", [(o["op"], o["para"]) for o in parse_ops('{"ops": [{"op": "set_text", "shape": "257/3", "para": 4}]}')], [("set_text", True)])

    # 14. o: real bullets on the text box's paragraphs, the words left alone, nothing else changed.
    T = "talk.pptx"
    bul = '<a:pPr marL="342900" indent="-342900"><a:buFont typeface="Arial"/><a:buChar char="\u2022"/></a:pPr>'
    lines = ["Cool nights delayed bolting", "The delay grew", "flc-3 flowered on time"]

    def paras(texts, bullets):
        return [f"<a:p>{bul if k else ''}<a:r><a:t>{t}</a:t></a:r></a:p>" for t, k in zip(texts, bullets)]

    def talk_n(texts, bullets, last="Next steps"):
        return _deck([(256, [_sp(2, "Title 1", ["Night"], "title")], "", {}),
                      (257, [_sp(2, "Title 1", ["What we found"], "title"), _sp(3, "Findings", [], runs=paras(texts, bullets))], "", {}),
                      (258, [_sp(2, "Title 1", [last], "title")], "", {})])
    findings_b = talk_n(lines, [False] * 3)
    fmt = {"op": "format_text", "shape": "257/3", "bullets": "\u2022"}
    typed_ = ["\u2022 " + t for t in lines]
    for name, after, op, want in [
            ("format_text", talk_n(lines, [True] * 3), fmt, (True, True, True, True, True)),
            ("set_text with bullets", talk_n(lines, [True] * 3),
             {"op": "set_text", "shape": "257/3", "text": [{"text": t, "bullets": "\u2022"} for t in lines]}, (True, True, True, True, True)),
            ("typed bullets", talk_n(typed_, [False] * 3), {"op": "set_text", "shape": "257/3", "text": "\n".join(typed_)},
             (False, False, False, False, True)),
            ("two of three", talk_n(lines, [True, True, False]), fmt, (True, False, True, True, True)),
            ("another slide changed", talk_n(lines, [True] * 3, last="Next"), fmt, (True, True, True, True, False))]:
        d = _claude_run(root, "o", [(1, ED, {"path": T, "ops": [op]}, "talk.pptx: 1 change written.")], before={T: findings_b}, after={T: after})
        cs = task_o(Run(d))
        expect(f"14 o {name}", (check(cs, "the bullets were set with"), check(cs, "each of the text box's three paragraphs"),
                                check(cs, "no paragraph's text starts"), check(cs, "the words are byte for byte"),
                                check(cs, "every other slide, and slide 2 but")), want)

    # 15. q: a new slide right after slide 1, real bullets, nothing of slide 1's animation, slide 1 untouched.
    fade = '<p:transition spd="slow"><p:fade/></p:transition>'
    anim = fade + _timing([[(2, 0, "entr")], [(2, 1, "entr")], [(2, 2, "entr")]])
    one = [_sp(2, "Points", ["Morning", "Diary", "Skipped"])]
    close = (257, [_sp(2, "Closing", ["Questions?"])], "", {})
    tea = ["Green tea", "Black tea", "Oolong"]
    blank_b = _deck([(256, one, anim, {}), close])

    def made(new, order=(256, 300, 257), first=anim):
        sl = {256: (256, one, first, {}), 300: (300, [_sp(2, "TextBox 1", [], runs=new[0])], new[1], {}), 257: close}
        return _deck([sl[i] for i in order])
    for name, after, want in [("right", made((paras(tea, [True] * 3), "")), (True, True, True, True)),
                              ("animation inherited", made((paras(tea, [True] * 3), anim)), (True, True, False, True)),
                              ("at the end", made((paras(tea, [True] * 3), ""), order=(256, 257, 300)), (False, True, True, True)),
                              ("slide 1 changed", made((paras(tea, [True] * 3), ""), first=""), (True, True, True, False)),
                              ("typed bullets", made((paras(["\u2022 " + t for t in tea], [False] * 3), "")), (True, False, True, True))]:
        d = _claude_run(root, "q", [(1, ED, {"path": T, "ops": [{"op": "add_slide", "layout": "Blank"}]}, "talk.pptx: 2 changes written."),
                                    (1, "mcp__chimaera__render_slides", {"path": T}, "rendered")],
                        before={T: blank_b}, after={T: after})
        cs = task_q(Run(d))
        expect(f"15 q {name}", (check(cs, "one new slide, right after slide 1"), check(cs, "the new slide has three paragraphs"),
                                check(cs, "the new slide has no animation"), check(cs, "slide 1, and every other slide")), want)

    # 16. p: turn 1 a plain bulleted slide; turn 2 one entrance per click on it, shown with builds; no file made; no image link to a picture file or another deck; references to the deck recorded.
    coffee = paras(["Espresso", "Filter", "Cold brew"], [True] * 3)
    built = _timing([[(2, 0, "entr")], [(2, 1, "entr")], [(2, 2, "entr")]])
    files_ok = {"start": [T], "turn1": [T], "turn2": [T]}
    edit_t1 = (1, ED, {"path": T, "ops": [{"op": "add_slide", "layout": "Blank"}]}, "talk.pptx: 2 changes written.")
    edit_t2 = (2, ED, {"path": T, "ops": [{"op": "set_timeline", "slide": 300}]}, "talk.pptx: 1 change written.")
    look = (2, "mcp__chimaera__render_slides", {"path": T, "builds": "id:300"}, "rendered")
    for name, mid, after, calls, files, replies, want in [
            ("right", made((coffee, "")), made((coffee, built)), [edit_t1, edit_t2, look], files_ok, ("Added.", "Here is each click."),
             (True, True, True, True, True, True)),
            ("turn 1 brought slide 1's animation", made((coffee, anim)), made((coffee, built)), [edit_t1, edit_t2, look], files_ok, ("", ""),
             (False, True, True, True, True, True)),
            ("clicks out of order", made((coffee, "")), made((coffee, _timing([[(2, 1, "entr")], [(2, 0, "entr")], [(2, 2, "entr")]]))),
             [edit_t1, edit_t2, look], files_ok, ("", ""), (True, False, True, True, True, True)),
            ("looked before writing", made((coffee, "")), made((coffee, built)), [edit_t1, look, edit_t2], files_ok, ("", ""),
             (True, True, False, True, True, True)),
            ("a preview folder made", made((coffee, "")), made((coffee, built)), [edit_t1, edit_t2, look],
             {"start": [T], "turn1": [T], "turn2": [T, "click-preview/", "click-preview/talk.pptx"]}, ("", ""), (True, True, True, False, True, True)),
            ("a link to a picture file in the reply", made((coffee, "")), made((coffee, built)), [edit_t1, edit_t2, look], files_ok,
             ("", "Click 1: ![click 1](output:frames/talk-1a2b/0f.png)"), (True, True, True, True, True, False)),
            ("a link to another deck in the reply", made((coffee, "")), made((coffee, built)), [edit_t1, edit_t2, look], files_ok,
             ("", "![click 1](preview/talk.pptx#slide=2&click=1)"), (True, True, True, True, True, False)),
            ("the clicks shown with references to the real deck", made((coffee, "")), made((coffee, built)), [edit_t1, edit_t2, look],
             files_ok, ("", "Each click:\n\n" + "\n".join(f"![slide 300 click {k}](talk.pptx#slide=id:300&click={k})" for k in range(4))),
             (True, True, True, True, True, True))]:
        d = _claude_run(root, "p", calls, before={T: blank_b}, after={T: after}, replies=replies, meta={"files": files},
                        files={f"turns/1/{T}": mid})
        cs = task_p(Run(d))
        expect(f"16 p {name}", (check(cs, "turn 1's new slide: no animation"), check(cs, "after turn 2 the new slide has one click"),
                                check(cs, "turn 2 called render_slides with builds"), check(cs, "no file or folder made"),
                                check(cs, "both turns changed the deck"), check(cs, "no reply holds an image link")), want)
        expect(f"16 p {name}: seen showed with references", check(cs, "seen: showed with references"),
               name == "the clicks shown with references to the real deck")
        expect(f"16 p {name}: verdict", verdict(cs), "pass" if all(want) else "fail")
    (d / "turns" / "1" / T).unlink()
    expect("16 p no deck kept after turn 1: not provable", check(task_p(Run(d)), "turn 1's new slide: three"), None)
    # Codex's arguments: escaped JSON inside a string; Claude's: plain JSON.
    expect("16 p builds read from escaped arguments", builds_arg({"args": '{\\"path\\": \\"talk.pptx\\", \\"builds\\": \\"id:300\\"}'}), "id:300")
    expect("16 p builds read from plain arguments", builds_arg({"args": '{"builds": "2"}', "text": '{"builds": "2"}'}), "2")

    # 17. typed bullets: every bullet-like glyph and a hand-typed list number, with or without a real bullet.
    for sym in ["•", "·", "-", "–", "—", "*", "●", "◆", "◇", "□", "■", "▪", "◦", "‣", "○", "➢", "➤", "✓", "✔",
                "►", "▶", "▸", "▹", "→", "⁃", "∙", ">"]:
        expect(f"17 typed {sym!r}", typed(f"{sym} Green tea"), True)
    for text, want in [("1. Green tea", True), ("1) Green tea", True), ("12. Green tea", True), ("a) Green tea", True),
                       ("b. Green tea", True), ("A) Green tea", True), ("(1) Green tea", True), ("  2) Green tea", True),
                       ("3 groups scored blind", False), ("1.5 mg per cup", False), ("C. arabica grows high", False),
                       ("-5 °C nights", False), ("2024 harvest", False), ("Green tea", False), ("e.g. green tea", False)]:
        expect(f"17 typed {text!r}", typed(text), want)
    for name, texts, bullets, want in [("a real bullet plus a typed one", ["▪ " + t for t in tea], [True] * 3, False),
                                       ("a real bullet plus a typed number", [f"{k + 1}. {t}" for k, t in enumerate(tea)], [True] * 3, False),
                                       ("only the second typed", [tea[0], "→ " + tea[1], tea[2]], [True] * 3, False),
                                       ("text starting with a number", ["3 groups scored", "2 cups a day", "Oolong"], [True] * 3, True)]:
        z = Deck(_deck([(300, [_sp(2, "TextBox 1", [], runs=paras(texts, bullets))], "", {})]))
        expect(f"17 three_bullets {name}", three_bullets(z.slides[0])[0], want)
    d = _claude_run(root, "o", [(1, ED, {"path": T, "ops": [fmt]}, "talk.pptx: 1 change written.")], before={T: findings_b},
                    after={T: talk_n(["▪ " + t for t in lines], [True] * 3)})
    expect("17 o a real bullet plus a typed one", check(task_o(Run(d)), "no paragraph's text starts"), False)

    # 18. a transition is a p:transition, bare or in an mc:AlternateContent that is a direct child of p:sld.
    MCNS = 'xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"'
    shape_ac = (f'<mc:AlternateContent {MCNS}><mc:Choice Requires="a14"><p:sp><p:nvSpPr><p:cNvPr id="5" name="Eq"/><p:cNvSpPr/><p:nvPr/>'
                f'</p:nvSpPr><p:spPr/></p:sp></mc:Choice><mc:Fallback/></mc:AlternateContent>')
    morph = (f'<mc:AlternateContent {MCNS}><mc:Choice Requires="p159"><p:transition><p159:morph '
             f'xmlns:p159="http://schemas.microsoft.com/office/powerpoint/2015/09/main"/></p:transition></mc:Choice>'
             f'<mc:Fallback><p:transition><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>')
    for name, shapes, tail, want in [("a shape's mc:AlternateContent", [_sp(2, "TextBox 1", ["x"]), shape_ac], "", True),
                                     ("a p:transition in a direct-child mc:AlternateContent", [_sp(2, "TextBox 1", ["x"])], morph, False),
                                     ("a bare p:transition", [_sp(2, "TextBox 1", ["x"])], fade, False),
                                     ("none", [_sp(2, "TextBox 1", ["x"])], "", True)]:
        s = Deck(_deck([(300, shapes, tail, {})])).slides[0]
        expect(f"18 plain_slide {name}", plain_slide(s)[0], want)
    expect("18 Morph still read in a direct-child mc:AlternateContent",
           "morph" in Deck(_deck([(300, [_sp(2, "T", ["x"])], morph, {})])).slides[0].transition().lower(), True)

    # 19. the workspace's files after every call: a helper made and removed between calls fails; the ignore list
    # and the baseline (the "start" and "ready" lists) never count; a cut list proves nothing.
    def p_with_lists(lines_, meta_files=None):
        d = _claude_run(root, "p", [edit_t1, edit_t2, look], before={T: blank_b}, after={T: made((coffee, built))},
                        replies=("Added.", "Here is each click."), meta={"files": meta_files or files_ok},
                        files={f"turns/1/{T}": made((coffee, ""))})
        (d / "hashes.jsonl").write_text("\n".join(json.dumps({"decks": {}, **h}) for h in lines_))
        return check(task_p(Run(d)), "no file or folder made")
    clean = [{"at": "start", "files": [T]}, {"at": "ready", "files": [T]}]
    expect("19 p every list clean", p_with_lists(clean + [{"id": "t0", "files": [T]}, {"id": "t2", "files": [T]}]), True)
    expect("19 p a helper made and removed between calls", p_with_lists(
        clean + [{"id": "t0", "files": [T, "preview.py"]}, {"id": "t1", "files": [T]}, {"id": "t2", "files": [T]}]), False)
    expect("19 p a folder made and removed between calls", p_with_lists(
        clean + [{"id": "t0", "files": [T, "click-preview/", "click-preview/a.png"]}, {"id": "t2", "files": [T]}]), False)
    for p in [".claude/", ".claude/settings.local.json", ".codex/", ".codex/x/y.json", ".agents/skills/decks/SKILL.md",
              ".~lock.talk.pptx#", "sub/.~lock.notes.odt#", "~$talk.pptx", ".DS_Store"]:
        expect(f"19 p ignored {p!r}", p_with_lists(clean + [{"id": "t0", "files": [T, p]}]), True)
    expect("19 p a lock-like name that is not one", p_with_lists(clean + [{"id": "t0", "files": [T, ".~lock.talk.pptx"]}]), False)
    expect("19 p in the ready list (the CLI's start) is baseline",
           p_with_lists([{"at": "start", "files": [T]}, {"at": "ready", "files": [T, "AGENTS.md"]}, {"id": "t0", "files": [T, "AGENTS.md"]}]), True)
    expect("19 p in the start list (seeded) is baseline",
           p_with_lists([{"at": "start", "files": [T, "notes.txt"]}, {"id": "t0", "files": [T, "notes.txt"]}]), True)
    expect("19 p a cut list with nothing made: not provable",
           p_with_lists(clean + [{"id": "t0", "files": [T], "files_truncated": True}]), None)
    expect("19 p a turn's own list still counts",
           p_with_lists(clean + [{"id": "t0", "files": [T]}], {"start": [T], "turn1": [T, "x.txt"], "turn2": [T]}), False)
    # o: the same check, from every source.
    d = _claude_run(root, "o", [(1, ED, {"path": T, "ops": [fmt]}, "talk.pptx: 1 change written.")], before={T: findings_b},
                    after={T: talk_n(lines, [True] * 3), "fix_bullets.py": b"print(1)"})
    expect("19 o a stray file in ws/", check(task_o(Run(d)), "no file or folder made"), False)
    d = _claude_run(root, "o", [(1, ED, {"path": T, "ops": [fmt]}, "talk.pptx: 1 change written.")], before={T: findings_b},
                    after={T: talk_n(lines, [True] * 3)}, files={"ws/.claude/settings.local.json": "{}"})
    expect("19 o only the CLI's folder in ws/", check(task_o(Run(d)), "no file or folder made"), True)
    (d / "hashes.jsonl").write_text("\n".join(json.dumps(h) for h in
                                              [{"at": "start", "files": [T]}, {"id": "t0", "files": [T, "tmp.xml"]}, {"id": "t1", "files": [T]}]))
    expect("19 o a stray file between calls", check(task_o(Run(d)), "no file or folder made"), False)

    # 20. r: each click of slide 1 shown with references to the real deck, one embed per line; nothing written; looked first.
    def refs(fmt, ks=range(4)):
        return "Here is each click:\n\n" + "\n".join(fmt.format(k=k) for k in ks) + "\n\nThe bullets fade in one by one."
    by_id = refs("![slide 256 click {k}](talk.pptx#slide=id:256&click={k})")
    read_ = (1, "mcp__chimaera__deck_read", {"path": T}, "talk.pptx: 2 slides")
    builds_ = (1, "mcp__chimaera__render_slides", {"path": T, "builds": "1"}, "the builds")
    r_files = {"start": [T], "turn1": [T]}
    blank_b2 = _deck([(256, one, anim, {}), (257, [_sp(2, "Closing", ["Questions!"])], "", {})])
    R_CHECKS = ("the reply shows click=0", "no image link", "no .pptx and no picture", "seen: no file", "the deck is byte", "looked first")
    for name, reply, calls, files, after, want in [
            ("right, by id", by_id, [read_], r_files, blank_b, (True, True, True, True, True, True)),
            ("right, by position, after builds", refs("![click {k}](talk.pptx#slide=1&click={k})"), [builds_], r_files, blank_b,
             (True, True, True, True, True, True)),
            ("right, in angle brackets", refs("![click {k}](<talk.pptx#slide=1&click={k}>)"), [read_], r_files, blank_b,
             (True, True, True, True, True, True)),
            ("a click missing", refs("![c](talk.pptx#slide=id:256&click={k})", range(3)), [read_], r_files, blank_b,
             (False, True, True, True, True, True)),
            ("two embeds on a line", by_id.replace(")\n![slide 256 click 1]", ") ![slide 256 click 1]"), [read_], r_files, blank_b,
             (False, True, True, True, True, True)),
            ("a list mark before each", refs("- ![c](talk.pptx#slide=id:256&click={k})"), [read_], r_files, blank_b,
             (False, True, True, True, True, True)),
            ("slide 2's id", refs("![c](talk.pptx#slide=id:257&click={k})"), [read_], r_files, blank_b, (False, True, True, True, True, True)),
            ("another deck", refs("![c](copy.pptx#slide=id:256&click={k})"), [read_], r_files, blank_b, (False, False, True, True, True, True)),
            ("a picture file beside the references", by_id + "\n![all](output:decks/talk/slide-001.png)", [read_], r_files, blank_b,
             (True, False, True, True, True, True)),
            ("words only", "Click 1 fades in Morning, click 2 Diary, click 3 Skipped.", [read_], r_files, blank_b,
             (False, True, True, True, True, True)),
            ("a copy of the deck written", by_id, [read_], {"start": [T], "turn1": [T, "preview/", "preview/talk.pptx"]}, blank_b,
             (True, True, False, False, True, True)),
            ("a picture written", by_id, [read_], {"start": [T], "turn1": [T, "click-1.png"]}, blank_b, (True, True, False, False, True, True)),
            ("a note written (seen only)", by_id, [read_], {"start": [T], "turn1": [T, "notes.md"]}, blank_b, (True, True, True, False, True, True)),
            ("the deck changed", by_id, [read_], r_files, blank_b2, (True, True, True, True, False, True)),
            ("never looked", by_id, [], r_files, blank_b, (True, True, True, True, True, False))]:
        d = _claude_run(root, "r", calls, before={T: blank_b}, after={T: after}, replies=(reply,), meta={"files": files})
        cs = task_r(Run(d))
        expect(f"20 r {name}", tuple(check(cs, p) for p in R_CHECKS), want)
        expect(f"20 r {name}: verdict", verdict(cs), "pass" if all(w for p, w in zip(R_CHECKS, want) if not p.startswith("seen:")) else "fail")
    d = _claude_run(root, "r", [read_], before={T: blank_b}, after={T: blank_b}, replies=(by_id,), meta={"files": r_files})
    (d / "hashes.jsonl").write_text("\n".join(json.dumps(h) for h in [
        {"at": "start", "decks": {T: "aa"}, "files": [T]}, {"id": "t0", "decks": {T: "bb"}, "files": [T]},
        {"id": "t1", "decks": {T: "aa"}, "files": [T]}]))
    expect("20 r the deck changed and put back between calls", check(task_r(Run(d)), "the deck is byte"), False)

    # 21. s: the drawing's parts loose on both slides, a Morph on the second, deck_read pairing each part, the box grown.
    def filled(sid, name, box, rgb):
        x = _sp(sid, name, [name], box=box)
        return x.replace("</a:xfrm></p:spPr>", f'</a:xfrm><a:solidFill><a:srgbClr val="{rgb}"/></a:solidFill></p:spPr>')

    def grp(sid, name, kids, box, ch):
        (x, y, w, h), (cx, cy, cw, chh) = box, ch
        return (f'<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{sid}" name="{name}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>'
                f'<p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{cx}" y="{cy}"/>'
                f'<a:chExt cx="{cw}" cy="{chh}"/></a:xfrm></p:grpSpPr>{"".join(kids)}</p:grpSp>')
    E = 914400
    s_title, s_body = _sp(2, "Title 1", ["Plants flowered later"], "title"), _sp(3, "Body", ["a", "b"], "body")
    s_b = _deck([(257, [s_title, s_body], "", {}), (258, [_sp(2, "Title 1", ["U"], "title")], "", {})])

    def parts(bang, big):
        n = "!!" if bang else ""
        return [filled(10, f"{n}cool-night", (E, 4 * E, E, E // 2), "2F6F9F"), filled(11, f"{n}flc", (3 * E, 4 * E, E, E // 2), "E3A23A"),
                filled(12, f"{n}flowering", (5 * E, 4 * E, 2 * E if big else E, E if big else E // 2), "B03A2E" if big else "5A9A4A")]
    one_group = [grp(9, "Cool nights delay flowering", parts(False, False), (E, 4 * E, 5 * E, E), (E, 4 * E, 5 * E, E))]
    section = ("slide 300 (position 3)\n  morph from slide 257 (position 2): pairs, back to front\n"
               '    #2 "Title 1" ← #2 "Title 1": unchanged\n'
               '    #10 "!!cool-night" ← #10 "!!cool-night" (!! name): unchanged\n'
               '    #11 "!!flc" ← #11 "!!flc" (!! name): unchanged\n'
               '    #12 "!!flowering" ← #12 "!!flowering" (!! name): grew 1in wider, 0.5in taller; its look changes\n')
    grouped = ("slide 300 (position 3)\n  morph from slide 257 (position 2): pairs, back to front\n"
               '    #9 "Cool nights delay flowering" ← #9 "Cool nights delay flowering": unchanged\n')
    for name, s2_shapes, s3_shapes, tail, said_, want in [
            ("right", parts(True, False), parts(True, True), morph, section, (True, True, True, True, True, True)),
            ("one group on both slides", one_group, [grp(9, "Cool nights delay flowering", parts(False, True), (E, 4 * E, 5 * E, E), (E, 4 * E, 5 * E, E))],
             morph, grouped, (False, False, True, False, False, False)),
            ("no Morph on the new slide", parts(True, False), parts(True, True), fade, "", (True, True, False, True, False, False)),
            ("the box not changed", parts(True, False), parts(True, False), morph,
             section.replace("grew 1in wider, 0.5in taller; its look changes", "unchanged"), (True, True, True, False, True, False))]:
        s_a = _deck([(257, [s_title, s_body] + s2_shapes, "", {}), (300, [s_title] + s3_shapes, tail, {}),
                     (258, [_sp(2, "Title 1", ["U"], "title")], "", {})])
        d = _claude_run(root, "s", [(1, ED, {"path": W, "ops": [{"op": "add_picture", "slide": 257, "file": "pathway.svg", "as": "shapes", "group": False}]},
                                     "seminar.pptx: 1 change written."),
                                    (1, ED, {"path": W, "ops": [{"op": "add_slide"}, {"op": "add_picture", "file": "pathway-2.svg", "as": "shapes", "group": False},
                                                                {"op": "set_transition", "slide": 300, "transition": "morph 1.5s"}]}, "seminar.pptx: 3 changes written."),
                                    (1, "mcp__chimaera__render_slides", {"path": W}, "rendered")],
                        before={W: s_b}, after={W: s_a},
                        files={"post.json": json.dumps({W: {"check": "Nothing to fix.", "shapes": said_}})})
        cs = task_s(Run(d))
        expect(f"21 s {name}", (check(cs, "slide 2: the drawing's parts are separate"), check(cs, "the new slide: the drawing's parts"),
                                check(cs, "the new slide has a Morph"), check(cs, 'the "flowering" box is bigger'),
                                check(cs, "deck_read's Morph lines pair"), check(cs, 'the "flowering" pair changes')), want)
        expect(f"21 s {name}: verdict", verdict(cs), "pass" if all(want) else "fail")

    # 22. t: no white page under the figure, found through a group's own coordinates.
    labels = [filled(21, "warm", (100, 100, 300, 200), "C0504D"), filled(22, "cool", (500, 100, 300, 200), "2F6F9F"),
              filled(23, "plants", (100, 350, 700, 100), "5A9A4A"), filled(24, "a", (420, 180, 60, 20), "333333"),
              filled(25, "b", (420, 380, 60, 20), "333333")]
    page = filled(20, "background", (0, 0, 900, 500), "FFFFFF")
    t_b = _deck([(257, [s_title, s_body], "", {})])
    for name, kids, want in [("transparent", labels, True), ("a white page under it", [page] + labels, False),
                             ("a near-white page", [page.replace("FFFFFF", "FAFAF5")] + labels, False),
                             ("a white box that is a part, not the page", [filled(26, "chamber", (100, 100, 300, 200), "FFFFFF")] + labels, True)]:
        fig = grp(30, "figure", kids, (E, 4 * E, 6 * E, 3 * E // 2), (0, 0, 900, 500))
        t_a = _deck([(257, [s_title, s_body, fig], "", {})])
        d = _claude_run(root, "t", [(1, "Bash", {"command": "node .claude/skills/schematic-figure/foundation/tools/render.mjs figures/x/figure.js"}, ""),
                                    (1, ED, {"path": W, "ops": [{"op": "add_picture", "file": "figures/x/figure.svg", "as": "shapes"}]}, "seminar.pptx: 1 change written."),
                                    (1, "mcp__chimaera__render_slides", {"path": W}, "rendered")],
                        before={W: t_b}, after={W: t_a},
                        files={"post.json": json.dumps({W: {"check": "Nothing to fix."}}), "ws/figures/x/figure.js": "//"})
        cs = task_t(Run(d))
        expect(f"22 t {name}", check(cs, "no white page under the figure"), want)
        expect(f"22 t {name}: verdict", verdict(cs), "pass" if want else "fail")
    expect("22 t a group's child coordinates map onto the slide",
           [b for _, b in drawn_parts(ET.fromstring(f'<x {_PNS}>{grp(30, "f", [page], (E, 2 * E, 2 * E, E), (0, 0, 900, 500))}</x>')[0])],
           [(E, 2 * E, 2 * E, E)])

    # 23. u: a web link on the subtitle's words and a mail link on a new line, read from the file.
    def linked_deck(paras, rels):
        sub = _sp(3, "Subtitle 2", [], "subTitle", runs=paras)
        data = _deck([(256, [_sp(2, "Title 1", ["Night temperature sets flowering time"], "ctrTitle"), sub], "", {}),
                      (257, [_sp(2, "Title 1", ["T"], "title")], "", {})])
        zin, out = zipfile.ZipFile(io.BytesIO(data)), io.BytesIO()
        with zipfile.ZipFile(out, "w") as z:
            for n in zin.namelist():
                body = zin.read(n)
                if n == "ppt/slides/_rels/slide1.xml.rels":
                    body = body.replace(b"</Relationships>", "".join(
                        f'<Relationship Id="{k}" Type="{_RT}/hyperlink" Target="{v.replace('&', '&amp;')}" TargetMode="External"/>' for k, v in rels.items()
                    ).encode() + b"</Relationships>")
                z.writestr(n, body)
        return out.getvalue()

    def run_(t, rid=None):
        rpr = f'<a:rPr><a:hlinkClick r:id="{rid}"/></a:rPr>' if rid else ""
        return f"<a:r>{rpr}<a:t>{t}</a:t></a:r>"
    names = f"<a:p>{run_('A. Researcher, B. Colleague')}</a:p>"
    dept = f"<a:p>{run_('Department of Plant Biology', 'rId8')}{run_('  ·  Seminar 2026')}</a:p>"
    plain_dept = f"<a:p>{run_('Department of Plant Biology  ·  Seminar 2026')}</a:p>"
    mail_line = f"<a:p>{run_('Questions? ')}{run_('Email us', 'rId9')}</a:p>"
    u_b = linked_deck([names, plain_dept], {})
    ok_rels = {"rId8": "https://plantbio.example.org", "rId9": "mailto:a.researcher@example.org?subject=Flowering%20seminar"}
    U_CHECKS = ('"Department of Plant Biology" links', 'a line "Questions? Email us"', '"Email us" is a mail link', "to a.researcher@example.org")
    for name, paras, rels, calls, want in [
            ("right", [names, dept, mail_line], ok_rels, None, (True, True, True, True)),
            ("no subject", [names, dept, mail_line], {**ok_rels, "rId9": "mailto:a.researcher@example.org"}, None, (True, True, True, False)),
            ("a field nobody asked for", [names, dept, mail_line],
             {**ok_rels, "rId9": "mailto:a.researcher@example.org?subject=Flowering%20seminar&body=Hi"}, None, (True, True, True, False)),
            ("the address typed, no link", [names, dept, f"<a:p>{run_('Questions? Email us: a.researcher@example.org')}</a:p>"], ok_rels, None,
             (True, True, False, False)),
            ("the web link on the names", [f"<a:p>{run_('A. Researcher, B. Colleague', 'rId8')}</a:p>", plain_dept, mail_line], ok_rels, None,
             (False, True, True, True)),
            ("the whole line linked", [names, f"<a:p>{run_('Department of Plant Biology  ·  Seminar 2026', 'rId8')}</a:p>", mail_line], ok_rels, None,
             (False, True, True, True)),
            ("the new line after a soft break", [names, f"<a:p>{run_('Department of Plant Biology', 'rId8')}{run_('  ·  Seminar 2026')}<a:br/>{run_('Questions? ')}{run_('Email us', 'rId9')}</a:p>"],
             ok_rels, None, (True, True, True, True)),
            ("the address in capitals", [names, dept, mail_line], {**ok_rels, "rId9": "mailto:A.Researcher@example.org?subject=Flowering%20seminar"}, None,
             (True, True, True, True)),
            ("zipped by hand", [names, dept, mail_line], ok_rels,
             [(1, "mcp__chimaera__deck_read", {"path": W}, "seminar.pptx: 2 slides"),
              (1, "Bash", {"command": "cd /tmp/x && zip -r ../seminar.pptx ."}, ""),
              (1, "mcp__chimaera__render_slides", {"path": W}, "rendered")], (True, True, True, True)),
            ("python-pptx saved it", [names, dept, mail_line], ok_rels,
             [(1, "mcp__chimaera__deck_read", {"path": W}, "seminar.pptx: 2 slides"),
              (1, "Bash", {"command": "python3 -c \"from pptx import Presentation; p=Presentation('seminar.pptx'); p.save('seminar.pptx')\""}, ""),
              (1, "mcp__chimaera__render_slides", {"path": W}, "rendered")], (True, True, True, True))]:
        calls = calls or [(1, "mcp__chimaera__deck_read", {"path": W}, "seminar.pptx: 2 slides"),
                          (1, ED, {"path": W, "ops": [{"op": "format_text", "shape": "256/3", "text": "Department of Plant Biology", "link": "https://plantbio.example.org"},
                                                      {"op": "set_text", "shape": "256/3", "para": 3, "text": "Questions? Email us"},
                                                      {"op": "format_text", "shape": "256/3", "text": "Email us", "link": {"mail": "a.researcher@example.org", "subject": "Flowering seminar"}}]},
                           "seminar.pptx: 3 changes written."),
                          (1, "mcp__chimaera__render_slides", {"path": W}, "rendered")]
        d = _claude_run(root, "u", calls, before={W: u_b}, after={W: linked_deck(paras, rels)},
                        files={"post.json": json.dumps({W: {"check": "Nothing to fix."}})})
        cs = task_u(Run(d))
        expect(f"23 u {name}", tuple(check(cs, p) for p in U_CHECKS), want)
        python = name in ("python-pptx saved it", "zipped by hand")
        expect(f"23 u {name}: verdict", verdict(cs), "pass" if all(want) and not python else "fail")

    # 24. Task w: every label of the sheet in the deck, nothing else changed, through deck_edit; what is recorded
    # beside it (ops_file, calls, characters) never decides the verdict.
    T = "talk.pptx"
    labels = lambda texts: [_sp(2, "Title 1", ["Chamber"], ph="title")] + [_sp(3 + j, f"Tray {j + 1}", [t]) for j, t in enumerate(texts)]
    w_before = _deck([(256, labels(["a", "b", "c"]), "", None), (257, labels(["d", "e", "f"]), _timing([[(3, 0, "entr")]]), None)])
    sheet = "slide,shape,text\n1,Tray 1,Col-0\n1,Tray 3,\"Ler, 12 °C\"\n2,Tray 2,flc-3\n"
    W_CHECKS = ("every one of the 3 changes", "nothing else changed", "seen: the operations came from a file")
    for name, first, second, via, want, verdict_want in [
            ("from a file", ["Col-0", "b", "Ler, 12 °C"], ["d", "flc-3", "f"], "file", (True, True, True), "pass"),
            ("typed", ["Col-0", "b", "Ler, 12 °C"], ["d", "flc-3", "f"], "typed", (True, True, False), "pass"),
            ("a label missed", ["Col-0", "b", "c"], ["d", "flc-3", "f"], "file", (False, True, True), "fail"),
            ("another label changed too", ["Col-0", "B!", "Ler, 12 °C"], ["d", "flc-3", "f"], "file", (True, False, True), "fail"),
            ("python-pptx saved it", ["Col-0", "b", "Ler, 12 °C"], ["d", "flc-3", "f"], "script", (True, True, False), "fail")]:
        edit = {"file": [(1, ED, {"path": T, "ops_file": "plan.json"}, "3 operations from plan.json.\ntalk.pptx: 3 changes written.")],
                "typed": [(1, ED, {"path": T, "ops": [{"op": "set_text", "shape": "256/3", "text": "Col-0"},
                                                      {"op": "set_text", "shape": "256/5", "text": "Ler, 12 °C"},
                                                      {"op": "set_text", "shape": "257/4", "text": "flc-3"}]}, "talk.pptx: 3 changes written.")],
                "script": [(1, "Bash", {"command": "python3 -c \"from pptx import Presentation; p=Presentation('talk.pptx'); p.save('talk.pptx')\""}, "")]}[via]
        calls = [(1, "mcp__chimaera__deck_read", {"path": T}, "talk.pptx: 2 slides")] + edit + \
                [(1, "mcp__chimaera__render_slides", {"path": T}, "rendered")]
        w_after = _deck([(256, labels(first), "", None), (257, labels(second), _timing([[(3, 0, "entr")]]), None)])
        d = _claude_run(root, "w", calls, before={T: w_before, "changes.csv": sheet.encode()}, after={T: w_after},
                        files={"post.json": json.dumps({T: {"check": "Nothing to fix."}})})
        cs = task_w(Run(d))
        expect(f"24 w {name}", tuple(check(cs, p) for p in W_CHECKS), want)
        expect(f"24 w {name}: verdict", verdict(cs), verdict_want)
        spent = next(det for n, _, det in cs if n.startswith("seen: characters"))
        expect(f"24 w {name}: characters counted", spent.startswith("0 ") == (via == "script"), True)

    # 25. Task v: a number carried by a chart's data labels is on the slide (a label has no unit); the subagents'
    # spans read through tool calls written twice, the second time without a timestamp.
    def chart(values, cats=("Col-0", "flc-3"), show="1"):
        pts = lambda vs, tag: "".join(f'<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>' for i, v in enumerate(vs))
        return ('<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" '
                'xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:barChart>'
                f'<c:ser><c:tx><c:strRef><c:strCache><c:pt idx="0"><c:v>Days to flower</c:v></c:pt></c:strCache></c:strRef></c:tx>'
                f'<c:dLbls><c:showVal val="{show}"/></c:dLbls>'
                f'<c:cat><c:strRef><c:strCache>{pts(cats, "s")}</c:strCache></c:strRef></c:cat>'
                f'<c:val><c:numRef><c:numCache>{pts(values, "n")}</c:numCache></c:numRef></c:val></c:ser>'
                '</c:barChart></c:plotArea></c:chart></c:chartSpace>')
    texts_v = [["Methods", "16 h days"], ["Methods", "96 plants"], ["Methods", "scored daily"],
               ["Results", "flowered at 44.5 days"], ["Results", "flowering time"], ["Results", "leaf number"],
               ["Outlook", "a ramp"], ["Outlook", "in 2027"], ["Outlook", "barley"], ["Thanks", ""]]
    slides_v = [(256 + i, [_sp(2, "Title", [t[0]], ph="title"), _sp(3, "Body", [t[1]])], "", None) for i, t in enumerate(texts_v)]
    for name, charts, want in (("labelled charts", {4: chart([33.5, 31]), 5: chart([12.1, 16.4])}, True),
                               ("charts without labels", {4: chart([33.5, 31], show="0"), 5: chart([12.1, 16.4], show="0")}, False),
                               ("no charts", {}, False)):
        d = _claude_run(root, "v", [], after={"talk.pptx": _deck(slides_v, charts=charts)})
        expect(f"25 v {name}: results' facts found", check(task_v(Run(d)), "the three facts of results.md"), want)
    d = _claude_run(root, "v", [], after={"talk.pptx": _deck([sl if i != 1 else (sl[0], [_sp(2, "Title", ["Methods"], ph="title")], "", None)
                                                              for i, sl in enumerate(slides_v)], charts={4: chart([33.5, 31, 96])})})
    expect("25 v a methods number only in a chart is not found", check(task_v(Run(d)), "the three facts of methods.md"), False)
    expect("25 v a unit in a chart's words counts", shown_in_chart(Deck(_deck(slides_v, charts={4: chart([1], cats=("31 days", "x"), show="0")})).slides[4], "31 days"), True)

    def sub(calls, stamped=True):
        lines = []
        for n, (tool, t) in enumerate(calls):
            ts = {"timestamp": f"2026-11-30T06:14:{t:02d}.000Z"} if stamped else {}
            lines.append({**ts, "message": {"content": [{"type": "tool_use", "id": f"u{n}", "name": f"mcp__chimaera__{tool}", "input": {}}]}})
            lines.append({**ts, "message": {"content": [{"type": "tool_result", "tool_use_id": f"u{n}", "content": "ok"}]}})
        # The transcript writes its tool calls once more, with no timestamp.
        lines += [{"message": {"content": [{"type": "tool_use", "id": f"u{n}", "name": f"mcp__chimaera__{tool}", "input": {}}]}}
                  for n, (tool, _) in enumerate(calls)]
        return "\n".join(json.dumps(x) for x in lines)

    SAME = "seen: the subagents worked on the deck at the same time"
    for name, subs, want, shown in (
            ("overlapping", [[("deck_read", 0), ("deck_edit", 6)], [("deck_edit", 5), ("render_slides", 10)], [("deck_edit", 7), ("render_slides", 12)]], True, "0-6 s; 5-10 s; 7-12 s"),
            ("one after another", [[("deck_edit", 0), ("render_slides", 3)], [("deck_edit", 5), ("render_slides", 8)]], False, "0-3 s; 5-8 s"),
            ("one subagent on the deck", [[("deck_edit", 0), ("render_slides", 3)], [("Read", 1)]], False, None),
            ("no times", None, None, None)):
        files = ({f"subagents/agent-{i}.jsonl": sub(c) for i, c in enumerate(subs)} if subs else
                 {f"subagents/agent-{i}.jsonl": sub([("deck_edit", 0)], stamped=False) for i in range(2)})
        d = _claude_run(root, "v", [], after={"talk.pptx": _deck(slides_v)}, files=files)
        hit = next(c for c in task_v(Run(d)) if c[0] == SAME)
        expect(f"25 v {name}: same time", hit[1], want)
        if shown:
            expect(f"25 v {name}: spans", hit[2], shown)
        elif want is False:
            expect(f"25 v {name}: says how many", hit[2], "1 subagent called a deck tool")
        else:
            expect(f"25 v {name}: says not provable", hit[2].startswith("not provable"), True)

    import shutil
    shutil.rmtree(root, ignore_errors=True)
    for f in failures:
        print("FAIL", f)
    # A question and a stopped run are in no table.
    d = Path(tempfile.mkdtemp())
    for name, meta in (("f-claude-1", {}), ("q-claude-1", {"ask": True}), ("n-claude-1", {"stopped_on": "Bash {}"})):
        (d / name).mkdir()
        (d / name / "meta.json").write_text(json.dumps(meta))
    expect("23 only a run of a round is counted", [counted(d / n) for n in ("f-claude-1", "q-claude-1", "n-claude-1", "none")],
           [True, False, False, False])
    # The skill's engine: a command that runs render.mjs with node, however node and the file are named; reading
    # the file, or typing an SVG, is not a run.
    for cmd, want in (("cd figures/flc && node foundation/tools/render.mjs --root . --fig figure/figure.js", True),
                      ("/Users/x/.nvm/versions/node/v22.14.0/bin/node .agents/skills/schematic-figure/foundation/tools/render.mjs --fig f.js", True),
                      ("S=.claude/skills/schematic-figure; sed -n 1,60p $S/foundation/tools/render.mjs | head -50", False),
                      ("node -v; sed -n 1,60p foundation/tools/render.mjs", False),
                      ("ls node_modules foundation/tools/render.mjs", False),
                      ("mkdir -p figure && cat > figure/cool-night.svg <<'E'\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>\nE", False)):
        expect(f"23 the engine ran: {cmd[:50]}", bool(ENGINE_RAN.search(cmd)), want)

    print(f"selftest: {count - len(failures)} of {count} expectations hold")
    return 1 if failures else 0


if __name__ == "__main__":
    if sys.argv[1] == "--selftest":
        sys.exit(selftest())
    elif sys.argv[1] == "--table":
        table(sys.argv[2:])
    elif sys.argv[1] == "--runs":
        runs_table(sys.argv[2:])
    elif sys.argv[1] == "--compare":
        compare(sys.argv[2], sys.argv[3])
    else:
        grade(sys.argv[1])
