"""Shared test helpers: the fixture's upstream archive, made the same way on every machine."""

from __future__ import annotations

import hashlib
import json
import zipfile
from pathlib import Path

FIXTURE = Path(__file__).resolve().parent / "fixture"
RECIPE = FIXTURE / "recipe.json"


def write_stored_zip(path: Path, files: dict[str, bytes]) -> str:
    """A zip with stored (uncompressed) entries and fixed metadata; returns its sha256.

    Stored, so the bytes do not depend on the machine's zlib: the fixture
    recipe pins this archive's sha256.
    """
    with zipfile.ZipFile(path, "w") as zf:
        for name in sorted(files):
            zi = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            zi.compress_type = zipfile.ZIP_STORED
            zi.create_system = 3
            zi.external_attr = 0o100644 << 16
            zf.writestr(zi, files[name])
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fixture_files() -> dict[str, bytes]:
    root = FIXTURE / "upstream"
    return {p.relative_to(root).as_posix(): p.read_bytes() for p in sorted(root.rglob("*")) if p.is_file()}


def make_fixture_source(dest_dir: Path) -> Path:
    path = dest_dir / "fixture-icons-1.0.0.zip"
    write_stored_zip(path, fixture_files())
    return path


def fixture_recipe() -> dict:
    from icons import build_pack

    return build_pack.load_recipe(RECIPE)


_BUILT: dict = {}


def fixture_pack() -> Path:
    """The fixture pack, built once per test run into a temporary folder."""
    if "path" not in _BUILT:
        import atexit
        import shutil
        import tempfile

        from icons import build_pack

        tmp = Path(tempfile.mkdtemp(prefix="icons-fixture-"))
        atexit.register(shutil.rmtree, tmp, True)
        source = make_fixture_source(tmp)
        _BUILT["path"] = build_pack.build(fixture_recipe(), source, tmp / "out")["path"]
    return _BUILT["path"]


def fixture_index() -> dict:
    with zipfile.ZipFile(fixture_pack()) as zf:
        return json.loads(zf.read("index.json"))


def recipe_for(source: Path, base: dict | None = None) -> dict:
    """The fixture recipe re-pinned to another archive (for refusal tests)."""
    r = json.loads(json.dumps({k: v for k, v in (base or fixture_recipe()).items() if k != "_dir"}))
    r["upstream"]["sha256"] = hashlib.sha256(source.read_bytes()).hexdigest()
    r["upstream"]["size"] = source.stat().st_size
    r["_dir"] = FIXTURE
    return r
