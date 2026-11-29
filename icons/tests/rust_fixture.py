"""The fixture pack unpacked for the Rust port's tests (crates/icons/tests/data/fixture).

    python3 -m icons.tests.rust_fixture          # rewrite the committed copy
    python3 -m icons.tests.rust_fixture --check  # exit 1 when it differs from the builder's output

The Rust crate cannot run the Python builder, so it reads a committed copy of
the fixture pack; test_rust_fixture fails when that copy drifts from what the
builder makes today.
"""

from __future__ import annotations

import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
DEST = ROOT / "crates" / "icons" / "tests" / "data" / "fixture"


def built_files() -> dict[str, bytes]:
    """Every file of the fixture pack, by its path inside the pack."""
    from icons.tests import helpers

    with zipfile.ZipFile(helpers.fixture_pack()) as zf:
        return {name: zf.read(name) for name in sorted(zf.namelist()) if not name.endswith("/")}


def committed_files(dest: Path = DEST) -> dict[str, bytes]:
    if not dest.is_dir():
        return {}
    return {p.relative_to(dest).as_posix(): p.read_bytes() for p in sorted(dest.rglob("*")) if p.is_file()}


def differences(dest: Path = DEST) -> list[str]:
    """What differs between the committed copy and the builder's output (empty when the same)."""
    want = built_files()
    have = committed_files(dest)
    out = [f"missing: {n}" for n in sorted(set(want) - set(have))]
    out += [f"extra: {n}" for n in sorted(set(have) - set(want))]
    out += [f"changed: {n}" for n in sorted(set(want) & set(have)) if want[n] != have[n]]
    return out


def write(dest: Path = DEST) -> None:
    want = built_files()
    for name in committed_files(dest):
        if name not in want:
            (dest / name).unlink()
    for name, data in want.items():
        path = dest / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def main(argv: list[str]) -> int:
    if argv == ["--check"]:
        diff = differences()
        for line in diff:
            print(line)
        return 1 if diff else 0
    if argv:
        print(__doc__)
        return 2
    write()
    print(f"wrote {len(built_files())} files to {DEST.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.path.insert(0, str(ROOT))
    sys.exit(main(sys.argv[1:]))
