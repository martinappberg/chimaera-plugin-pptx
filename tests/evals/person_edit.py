"""A person's edit to a deck between two agent turns, as a save from PowerPoint
would leave it: a bullet's text changed on slide 2 and the chart moved on
slide 3. Standard library only.

    python3 person_edit.py seminar.pptx
"""
import os
import re
import sys
import zipfile

TEXT_OLD = "Cool nights (12 °C) against warm nights (22 °C)"
TEXT_NEW = "Cool nights (10 °C) against warm nights (22 °C)"
# The chart moves right and down by these EMU (0.4 in, 0.25 in).
DX, DY = 365760, 228600


def edit(path: str) -> None:
    done = []
    tmp = path + ".person"
    with zipfile.ZipFile(path) as src, zipfile.ZipFile(tmp, "w") as dst:
        for item in src.infolist():
            data = src.read(item.filename)
            if item.filename == "ppt/slides/slide2.xml":
                text = data.decode("utf-8")
                if TEXT_OLD in text:
                    data = text.replace(TEXT_OLD, TEXT_NEW).encode("utf-8")
                    done.append("slide 2: a bullet now says 10 °C")
            if item.filename == "ppt/slides/slide3.xml":
                text = data.decode("utf-8")
                m = re.search(r'(<p:graphicFrame>.*?<p:xfrm[^>]*>\s*<a:off x=")(\d+)(" y=")(\d+)(")', text, re.S)
                if m:
                    x, y = int(m.group(2)) + DX, int(m.group(4)) + DY
                    text = text[: m.start()] + f"{m.group(1)}{x}{m.group(3)}{y}{m.group(5)}" + text[m.end():]
                    data = text.encode("utf-8")
                    done.append(f"slide 3: the chart moved to {x},{y}")
            dst.writestr(item, data, compress_type=item.compress_type)
    os.replace(tmp, path)
    print("; ".join(done) or "nothing changed (the slides were not as expected)")


if __name__ == "__main__":
    edit(sys.argv[1])
