"""Copy upstream's converter folder out of the pinned submodule and apply the patches of this folder to the copy.

python third_party/schematic-figure-patches/apply.py <destination> [--upto N]

<destination> receives tools/ (svg2pptx_native.py, svg2pptx.py and the rest of upstream's foundation/tools) and fonts/
(the converter measures Latin Modern text with the fonts beside its folder). Then every NNNN-*.patch here is applied
in order with git apply; the first one that does not apply stops the script with exit status 1. --upto N applies only
the patches numbered up to N. The submodule itself is never changed. Standard library only (and the git program).

Prints the folder that holds the patched svg2pptx_native.py, for measure.py --converter.
"""
import os
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
UPSTREAM = HERE.parent / 'schematic-figure'
FOUNDATION = UPSTREAM / '.claude' / 'skills' / 'schematic-figure' / 'foundation'
STRIP = 5        # a/.claude/skills/schematic-figure/foundation/tools/x.py -> tools/x.py
BASE = '09d8b6e98d04b91de6e8b6632b3356b9fc237417'
MARKER = '.schematic-figure-patched'


def patches(upto=None):
    out = sorted(HERE.glob('[0-9][0-9][0-9][0-9]-*.patch'))
    return [p for p in out if upto is None or int(p.name[:4]) <= upto]


def apply(dest, upto=None):
    """Make dest/tools (patched) and dest/fonts. Returns dest/tools. Raises RuntimeError when a patch fails."""
    dest = Path(dest).resolve()
    if not (FOUNDATION / 'tools' / 'svg2pptx_native.py').exists():
        raise RuntimeError('the submodule is not checked out: git submodule update --init third_party/schematic-figure')
    # This script deletes dest/tools and dest/fonts before copying: it does so only in a folder it made itself
    # (the marker), never in the submodule, and never in a folder that already holds something else.
    if dest == UPSTREAM or UPSTREAM in dest.parents:
        raise RuntimeError('the destination is inside the pinned submodule, which is never changed')
    marker = dest / MARKER
    if dest.exists() and any(dest.iterdir()) and not marker.exists():
        raise RuntimeError('%s is not empty and was not made by this script: give a new folder' % dest)
    dest.mkdir(parents=True, exist_ok=True)
    marker.write_text('upstream %s, patched by third_party/schematic-figure-patches/apply.py\n' % BASE)
    for sub in ('tools', 'fonts'):
        if (dest / sub).exists():
            shutil.rmtree(dest / sub)
        if (FOUNDATION / sub).exists():
            shutil.copytree(FOUNDATION / sub, dest / sub, ignore=shutil.ignore_patterns('__pycache__'))
    # Outside any repository git apply patches the files under the working directory; the ceiling keeps git from
    # finding a repository that holds dest.
    env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(dest.parent))
    for p in patches(upto):
        r = subprocess.run(['git', 'apply', '-p%d' % STRIP, '--whitespace=nowarn', str(p)], cwd=dest, env=env,
                           capture_output=True, text=True)
        if r.returncode != 0:
            raise RuntimeError('%s does not apply:\n%s' % (p.name, r.stderr.strip()))
    return dest / 'tools'


def main(argv):
    args = list(argv)
    upto = None
    if '--upto' in args:
        i = args.index('--upto')
        if i + 1 >= len(args) or not args[i + 1].isdigit():
            sys.exit(__doc__)
        upto = int(args[i + 1])
        del args[i:i + 2]
    if len(args) != 1 or args[0].startswith('-'):
        sys.exit(__doc__)
    try:
        tools = apply(args[0], upto)
    except RuntimeError as e:
        print('apply.py: %s' % e, file=sys.stderr)
        return 1
    print(tools)
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
