#!/usr/bin/env python3
"""Stamp AJ's skeleton GUID into cooked assets made in your own UE project.

Your editor project has a stand-in SK_pl00_001_Skeleton at AJ's path. It has its own random GUID, and every
AnimSequence, montage or mesh you cook on it stores that GUID. The game then warns about a skeleton GUID mismatch
for each asset. This swaps your stand-in's GUID for AJ's in the cooked (legacy, .uasset/.uexp) files, before you
pack them with retoc.

  patch_skeleton_guid.py patch COOKED_DIR --from EDITOR_GUID --to GAME_GUID [--min N] [--dry-run]
  patch_skeleton_guid.py find FILE [FILE ...] [--not FILE ...]

GUIDs: 32 hex digits as raw bytes (the order they sit in the file), or FModel/CUE4Parse style with dashes or
4 groups of 8 (A-B-C-D, each group a little-endian uint32). The tool says which byte order matched.

find: prints the 16-byte runs found in every given file (and in none of the --not files), skipping
low-entropy runs. Give it a few of your own cooked clips on the stand-in skeleton (.uexp) to find EDITOR_GUID;
give it a few vanilla AJ clips from different fighters (retoc to-legacy) to find GAME_GUID. Check the answer
with FModel before patching a release.
"""
import argparse
import os
import re
import struct
import sys


def guid_forms(s):
    """-> [(label, 16 bytes)] candidate byte strings for a GUID text"""
    h = re.sub(r'[^0-9A-Fa-f]', '', s)
    if len(h) != 32:
        raise SystemExit('GUID %r: need 32 hex digits' % s)
    raw = bytes.fromhex(h)
    le = b''.join(struct.pack('<I', int(h[i:i + 8], 16)) for i in range(0, 32, 8))
    return [('raw bytes', raw)] + ([('4 x uint32 (FGuid)', le)] if le != raw else [])


def files_under(d):
    for dp, _, fs in os.walk(d):
        for f in fs:
            if f.endswith(('.uasset', '.uexp')):
                yield os.path.join(dp, f)


def patch(a):
    src = guid_forms(a.src)
    dst = dict(guid_forms(a.dst))
    files = list(files_under(a.dir))
    counts = {lab: sum(open(f, 'rb').read().count(b) for f in files) for lab, b in src}
    hits = [lab for lab, n in counts.items() if n]
    if not hits:
        raise SystemExit('the --from GUID is in none of %d files under %s (tried %s)' % (
            len(files), a.dir, ', '.join(counts)))
    if len(hits) > 1:
        raise SystemExit('both byte orders of --from match (%s); give the raw bytes' % counts)
    lab = hits[0]
    old = dict(src)[lab]
    new = dst.get(lab, dst['raw bytes'])
    n = nf = 0
    for f in files:
        b = open(f, 'rb').read()
        k = b.count(old)
        if k:
            nf += 1
            n += k
            if not a.dry_run:
                open(f, 'wb').write(b.replace(old, new))
    print('%s %d places in %d files (byte order: %s)' % ('would patch' if a.dry_run else 'patched', n, nf, lab))
    if n < a.min:
        raise SystemExit('expected at least %d' % a.min)


def entropy_ok(w):
    return len(set(w)) >= 12 and b'\0\0\0' not in w


def find(a):
    sets = []
    for f in a.files:
        b = open(f, 'rb').read()
        sets.append({b[i:i + 16] for i in range(len(b) - 15) if entropy_ok(b[i:i + 16])})
    common = set.intersection(*sets) if sets else set()
    for f in a.exclude or []:
        b = open(f, 'rb').read()
        common = {w for w in common if w not in b}
    # one shared byte run shows up as several overlapping windows: group them, then pick the most GUID-like window
    # of each run (most distinct bytes, not text, not starting or ending in a zero byte)
    b0 = open(a.files[0], 'rb').read()
    pos = sorted({b0.find(w) for w in common})
    runs, cur = [], []
    for p in pos:
        if cur and p != cur[-1] + 1:
            runs.append(cur)
            cur = []
        cur.append(p)
    if cur:
        runs.append(cur)
    text = lambda w: sum(32 <= c < 127 for c in w) >= 10
    score = lambda w: (len(set(w)), w[0] != 0 and w[-1] != 0)
    cands = []
    for r in runs:
        ws = [b0[p:p + 16] for p in r if not text(b0[p:p + 16])]
        if ws:
            cands.append((max(ws, key=score), len(r) + 15))
    print('%d candidate(s) (%d shared runs were text)' % (len(cands), len(runs) - len(cands)))
    for w, n in cands[:20]:
        g = struct.unpack('<4I', w)
        print('raw %s   FGuid %s   (shared run of %d bytes)' % (w.hex(), '-'.join('%08X' % x for x in g), n))
    if len(cands) > 20:
        print('... more; add files from other fighters, or --not files that must not contain it')


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest='cmd', required=True)
    p = sub.add_parser('patch', help='replace the GUID in a cooked folder')
    p.add_argument('dir', help='cooked legacy content (folder with .uasset/.uexp)')
    p.add_argument('--from', dest='src', required=True, help="your stand-in skeleton's GUID")
    p.add_argument('--to', dest='dst', required=True, help="AJ's SK_pl00_001_Skeleton GUID")
    p.add_argument('--min', type=int, default=1, help='fail if fewer places are patched (default 1)')
    p.add_argument('--dry-run', action='store_true')
    q = sub.add_parser('find', help='list 16-byte runs shared by all given files')
    q.add_argument('files', nargs='+')
    q.add_argument('--not', dest='exclude', nargs='+', help='files the GUID must not be in')
    a = ap.parse_args()
    patch(a) if a.cmd == 'patch' else find(a)


if __name__ == '__main__':
    main()
