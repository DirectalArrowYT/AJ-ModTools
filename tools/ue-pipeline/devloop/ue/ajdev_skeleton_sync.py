"""UE 5.4 editor Python: keep the stand-in shared skeleton bone-for-bone equal to the game's patched skeleton.

ajdev.py import/look pass two files written by skeleton_registry.py (outside the editor):
  AJDEV_SKELETON_EXPECTED  every bone the skeleton must have, in order: index, name, parent index (vanilla + registry)
  AJDEV_SKELETON_ADD       the registry bones: name, parent name, rest (tx ty tz qx qy qz qw sx sy sz)

sync() runs before anything is imported. The stand-in must be a prefix of the expected list (same names and parents,
same order). The missing registry bones are then appended in registry order (MontageBuilder.AppendSkeletonBones),
and the result must equal the expected list exactly. after_import() runs after a mesh import and fails on any bone
the mesh merged in that is not in the list.

Needs MontageBuilder.GetSkeletonBones / AppendSkeletonBones (AJDevTools; rebuild the project after updating it).
"""
import os

import unreal


def _expected():
    p = os.environ.get('AJDEV_SKELETON_EXPECTED')
    if not p:
        return None
    rows = []
    for ln in open(p).read().splitlines():
        if ln.strip():
            i, n, par = ln.split('\t')
            rows.append((int(i), n, int(par)))
    return rows


def bones(skel):
    """-> [(index, name, parent index)] of the skeleton's raw reference skeleton"""
    r = unreal.MontageBuilder.get_skeleton_bones(skel)
    if r.startswith('ERROR'):
        raise RuntimeError(r)
    out = []
    for ln in r.splitlines():
        i, n, par = ln.split('\t')
        out.append((int(i), n, int(par)))
    return out


def _key(rows):
    return [(i, n.lower(), p) for i, n, p in rows]


def _first_diff(have, want):
    for k in range(min(len(have), len(want))):
        if have[k] != want[k]:
            return k
    return min(len(have), len(want))


def sync(skel, log):
    """Returns True if the skeleton is (now) vanilla + registry. Logs `skeleton registry ...` or `FAIL skeleton ...`."""
    want = _expected()
    if want is None:
        return True
    if not hasattr(unreal.MontageBuilder, 'append_skeleton_bones'):
        log('FAIL skeleton registry: AJDevTools is too old (no AppendSkeletonBones); rebuild the project')
        return False
    have = bones(skel)
    hk, wk = _key(have), _key(want)
    if hk == wk:
        log('skeleton registry: %s in sync (%d bones)' % (skel, len(have)))
        return True
    if len(hk) > len(wk) or hk != wk[:len(hk)]:
        k = _first_diff(hk, wk)
        log('FAIL skeleton %s differs from vanilla + registry at bone %d: have %s, want %s' % (
            skel, k, have[k] if k < len(have) else 'nothing', want[k] if k < len(want) else 'nothing'))
        if len(hk) > len(wk):
            log('FAIL skeleton has %d bones that are not registered: %s' % (
                len(hk) - len(wk), ', '.join(n for _, n, _ in have[len(want):][:20])))
        return False
    r = unreal.MontageBuilder.append_skeleton_bones(skel, os.environ['AJDEV_SKELETON_ADD'])
    if r.startswith('ERROR'):
        log('FAIL skeleton registry append: ' + r)
        return False
    have = bones(skel)
    if _key(have) != wk:
        k = _first_diff(_key(have), wk)
        log('FAIL skeleton after the registry append differs at bone %d: have %s, want %s' % (
            k, have[k] if k < len(have) else 'nothing', want[k] if k < len(want) else 'nothing'))
        return False
    log('skeleton registry: %s appended %d bones (%s), now %d' % (skel, len(want) - len(hk), r.strip(), len(have)))
    return True


def after_import(skel, what, log):
    """A mesh import can merge new bones into the skeleton: any bone outside vanilla + registry fails."""
    want = _expected()
    if want is None:
        return True
    have = bones(skel)
    if _key(have) == _key(want):
        return True
    extra = [n for _, n, _ in have[len(want):]] if _key(have[:len(want)]) == _key(want) else None
    if extra:
        for n in extra:
            log('FAIL unregistered bone %s (from %s): request it in the registry' % (n, what))
        log('FAIL skeleton %s now has %d unregistered bones: revert it (do not save or ship it)' % (skel, len(extra)))
    else:
        log('FAIL skeleton %s changed during the import of %s (bone %d)' % (skel, what, _first_diff(_key(have), _key(want))))
    return False
