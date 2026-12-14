#!/usr/bin/env python3
"""The shared-skeleton bone registry, as the devloop uses it (outside the editor).

The registry is a folder with bones.txt + vanilla_<build>.txt + boneregistry.py (DeluxeEdition/skeleton). Point
AJDEV_SKELETON_REGISTRY at it. Without it, imports still run, but bones are not checked (a warning says so).

  skeleton_registry.py check FILE...    list the bones of .ueanim tracks / .uemodel skeletons that are neither vanilla
                                        nor registered (exit 1 if any)
  skeleton_registry.py spec OUT_DIR     write the editor files: expected_bones.tsv (every bone: index, name, parent
                                        index) and registry_bones.tsv (the bones to append: name, parent, rest)

Why: the editor merges a mesh's unknown bones into the stand-in skeleton in import order, and the UEFormat importer
drops anim tracks on bones the stand-in lacks. Both silently break the fixed indices the game's patched skeleton
(zzz_DeluxeSkeleton_9_P) uses. So every import first syncs the stand-in to vanilla + registry, and anything else is
refused before the editor starts.
"""
import importlib.util
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent / 'anim'))
import uefmt  # noqa: E402


def registry_dir():
    d = os.environ.get('AJDEV_SKELETON_REGISTRY')
    return Path(d) if d else None


def _br(d):
    spec = importlib.util.spec_from_file_location('boneregistry', str(Path(d) / 'boneregistry.py'))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def load(d=None):
    """-> (header, registry bones, vanilla [(i, name, parent)]); dies if bones.txt fails its lint."""
    d = Path(d or registry_dir())
    return _br(d).registry_or_die()


def known_names(d=None, include_retired=False):
    hdr, bones, vanilla = load(d)
    s = {n.lower() for _, n, _ in vanilla}
    s |= {b['name'].lower() for b in bones if include_retired or b['status'] != 'retired'}
    return s, hdr


def file_bones(path):
    p = str(path)
    if p.endswith('.ueanim'):
        return [t['name'] for t in uefmt.read_ueanim(p)['tracks']]
    if p.endswith('.uemodel'):
        return [b[0] for b in uefmt.read_uemodel_bones(p)]
    raise ValueError('%s: only .ueanim and .uemodel are checked' % p)


def unregistered(paths, d=None):
    """-> {path: [bone names that are neither vanilla nor live/test registry bones]} for paths with any"""
    known, _ = known_names(d)
    out = {}
    for p in paths:
        bad = [n for n in file_bones(p) if n.lower() not in known]
        if bad:
            out[str(p)] = bad
    return out


def write_spec(out_dir, d=None):
    """expected_bones.tsv: index, name, parent index for vanilla + registry (retired included: they stay in the
    skeleton). registry_bones.tsv: name, parent name, tx ty tz qx qy qz qw sx sy sz, in registry order."""
    hdr, bones, vanilla = load(d)
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    idx = {n.lower(): i for i, n, _ in vanilla}
    rows = ['%d\t%s\t%d' % (i, n, p) for i, n, p in vanilla]
    add = []
    for b in bones:
        idx[b['name'].lower()] = b['index']
        rows.append('%d\t%s\t%d' % (b['index'], b['name'], idx[b['parent'].lower()]))
        add.append('%s\t%s\t%s' % (b['name'], b['parent'], ' '.join(repr(float(x)) for x in b['t'] + b['q'] + b['s'])))
    (out_dir / 'expected_bones.tsv').write_text('\n'.join(rows) + '\n')
    (out_dir / 'registry_bones.tsv').write_text('\n'.join(add) + ('\n' if add else ''))
    return out_dir / 'expected_bones.tsv', out_dir / 'registry_bones.tsv', hdr


def main(a):
    if len(a) >= 2 and a[0] == 'check':
        if not registry_dir():
            sys.exit('set AJDEV_SKELETON_REGISTRY to the registry folder (DeluxeEdition/skeleton)')
        bad = unregistered(a[1:])
        for p, names in bad.items():
            for n in names:
                print('unregistered bone %s in %s: request it in the registry' % (n, p))
        print('%d files, %d with unregistered bones' % (len(a) - 1, len(bad)))
        return 1 if bad else 0
    if len(a) == 2 and a[0] == 'spec':
        e, r, hdr = write_spec(a[1])
        print('wrote %s and %s (registry v%s)' % (e, r, hdr['registry_version']))
        return 0
    print(__doc__)
    return 2


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
