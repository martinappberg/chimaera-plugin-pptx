"""By hand: the frames packs `cargo test frames` writes to target/frames-check
open with Python's zipfile (testzip) and convert with LibreOffice to exactly
one page per frame. Usage: python3 tests/frames_check.py [deck ...]"""
import os, subprocess, sys, tempfile, time, zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
DIR = os.path.join(HERE, "..", "target", "frames-check")
decks = sys.argv[1:] or ["entrances", "paragraphs", "triggers", "paths", "objects", "autofit"]
work = os.environ.get("FRAMES_CHECK_DIR") or tempfile.mkdtemp(prefix="frames-check-")
os.makedirs(work, exist_ok=True)
for name in decks:
    pack = os.path.join(DIR, f"{name}.pptx")
    want = int(open(os.path.join(DIR, f"{name}.count")).read())
    bad = zipfile.ZipFile(pack).testzip()
    t = time.time()
    r = subprocess.run(["soffice", "--headless", "--norestore", "--nologo", "--nodefault", "--nolockcheck",
                        f"-env:UserInstallation=file://{work}/lo-profile", "--convert-to", "pdf", "--outdir", work, pack],
                       capture_output=True, text=True)
    dt = time.time() - t
    pdf = os.path.join(work, f"{name}.pdf")
    pages = None
    if os.path.exists(pdf):
        info = subprocess.run(["pdfinfo", pdf], capture_output=True, text=True).stdout
        pages = int(next(l.split()[-1] for l in info.splitlines() if l.startswith("Pages:")))
    ok = bad is None and pages == want
    print(f"{name}: testzip {'ok' if bad is None else 'BAD ' + bad} · {os.path.getsize(pack)} bytes · "
          f"{pages} pages for {want} frames · {dt:.2f} s · {'ok' if ok else 'FAIL'}")
print("PDFs in", work)
