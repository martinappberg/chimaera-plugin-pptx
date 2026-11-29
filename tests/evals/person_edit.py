"""A person's edit to a deck between two agent turns, as a save from PowerPoint
would leave it: a bullet's text changed on slide 2 (12 °C → 10 °C, the new
value set in bold) and the chart moved on slide 3. Standard library only.

    python3 person_edit.py seminar.pptx

The bold run is there so that an agent that retypes the paragraph (a whole-shape
set_text) shows in the file even when the text comes out the same: the person's
formatting is gone. grade.py imports `edit_bytes` to derive the person's state
for runs recorded before the harness kept a copy of it (`person/`); those runs
were made with the plain edit (`bold=False`).
"""
import io
import os
import re
import sys
import zipfile

TEXT_OLD = "Cool nights (12 °C) against warm nights (22 °C)"
TEXT_NEW = "Cool nights (10 °C) against warm nights (22 °C)"
# The changed value, and the text around it, for the bold run.
HEAD, VALUE, TAIL = "Cool nights (", "10 °C", ") against warm nights (22 °C)"
# The chart moves right and down by these EMU (0.4 in, 0.25 in).
DX, DY = 365760, 228600

RUN = re.compile(r"<a:r>(<a:rPr\b[^>]*?/>|<a:rPr\b[^>]*?>.*?</a:rPr>)?<a:t>" + re.escape(TEXT_OLD) + r"</a:t></a:r>", re.S)


def _bold(rpr: str) -> str:
    """The run properties with b="1" (a fresh <a:rPr b="1"/> when there were none)."""
    if not rpr:
        return '<a:rPr b="1"/>'
    head = re.match(r"<a:rPr\b[^>]*?(/?)>", rpr)
    tag = head.group(0)
    if re.search(r'\sb="[^"]*"', tag):
        new = re.sub(r'\sb="[^"]*"', ' b="1"', tag, count=1)
    else:
        new = tag[:-2] + ' b="1"/>' if tag.endswith("/>") else tag[:-1] + ' b="1">'
    return new + rpr[len(tag):]


def edit_part(name: str, data: bytes, bold: bool = True):
    """One package part as the person leaves it, and what was done (or None)."""
    if name == "ppt/slides/slide2.xml":
        text = data.decode("utf-8")
        m = RUN.search(text) if bold else None
        if m:
            rpr = m.group(1) or ""
            runs = (f"<a:r>{rpr}<a:t>{HEAD}</a:t></a:r>"
                    f"<a:r>{_bold(rpr)}<a:t>{VALUE}</a:t></a:r>"
                    f"<a:r>{rpr}<a:t>{TAIL}</a:t></a:r>")
            return (text[: m.start()] + runs + text[m.end():]).encode("utf-8"), "slide 2: a bullet now says 10 °C (bold)"
        if TEXT_OLD in text:
            note = "slide 2: a bullet now says 10 °C" + (" (not bold: the run was not as expected)" if bold else "")
            return text.replace(TEXT_OLD, TEXT_NEW).encode("utf-8"), note
    if name == "ppt/slides/slide3.xml":
        text = data.decode("utf-8")
        m = re.search(r'(<p:graphicFrame>.*?<p:xfrm[^>]*>\s*<a:off x=")(\d+)(" y=")(\d+)(")', text, re.S)
        if m:
            x, y = int(m.group(2)) + DX, int(m.group(4)) + DY
            text = text[: m.start()] + f"{m.group(1)}{x}{m.group(3)}{y}{m.group(5)}" + text[m.end():]
            return text.encode("utf-8"), f"slide 3: the chart moved to {x},{y}"
    return data, None


def edit_bytes(deck: bytes, bold: bool = True):
    """The whole package as the person leaves it, and the notes of what was done."""
    done = []
    out = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(deck)) as src, zipfile.ZipFile(out, "w") as dst:
        for item in src.infolist():
            data, note = edit_part(item.filename, src.read(item.filename), bold)
            if note:
                done.append(note)
            dst.writestr(item, data, compress_type=item.compress_type)
    return out.getvalue(), done


def edit(path: str) -> None:
    with open(path, "rb") as f:
        data, done = edit_bytes(f.read())
    tmp = path + ".person"
    with open(tmp, "wb") as f:
        f.write(data)
    os.replace(tmp, path)
    print("; ".join(done) or "nothing changed (the slides were not as expected)")


if __name__ == "__main__":
    edit(sys.argv[1])
