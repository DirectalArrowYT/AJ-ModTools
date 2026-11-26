#!/usr/bin/env python3
"""PSA (from Blender's PSK/PSA add-on, FModel or UE Viewer) -> UEFormat .ueanim, ready for the UEFormat UE importer.

Space: PSA is UE space with Y mirrored. Positions become (x, -y, z). Rotations become (qx, -qy, qz, qw) for every
bone but the root, which is also conjugated. This matches FModel's own .ueanim export of the same clip.

Scale: the add-on's SCALEKEYS section (written when a bone is scaled) becomes the scale track. No SCALEKEYS -> 1.

Translations (--rules):
  raw   (default) the PSA's translations as they are. Right for an AJ clip you exported, edited and re-exported.
  mesh  undo the "mesh rest" convention: the PSA was posed on a custom mesh whose bone lengths differ from the
        shared skeleton, and its translations are that mesh's. Per bone, by the skeleton's TranslationRetargetingMode:
          Skeleton         -> the skeleton's rest (the game ignores it anyway)
          AnimationScaled  -> translation / (|mesh rest| / |skeleton rest|)
          Animation        -> translation - (mesh rest - skeleton rest)
        Needs --model (the mesh's .uemodel) and --skeleton (property JSON of the skeleton, with its BoneTree).

The input can also be the .json that blender/bake_ue_scale.py writes (same conventions as a PSA).
"""
import argparse
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import uefmt  # noqa: E402


def mesh_rules(model, skeleton):
    """lower-case bone name -> (mode, skeleton rest (UE), factor for AnimationScaled or PSA-space delta)"""
    bones = uefmt.read_uemodel_bones(model)
    S = uefmt.read_skeleton_json(skeleton)
    if not S['modes']:
        raise SystemExit('%s has no BoneTree retarget modes; export the Skeleton asset itself' % skeleton)
    sref = {n.lower(): p for n, p in zip(S['names'], S['pos'])}
    ln = lambda v: sum(x * x for x in v) ** 0.5
    out = {}
    for n, _, pos, _, _ in bones:
        m = S['modes'].get(n.lower(), 'Animation')
        sp = sref.get(n.lower(), tuple(pos))
        if m == 'AnimationScaled':
            x = ln(pos) / ln(sp) if ln(sp) > 1e-4 else 1.0
        else:
            x = (pos[0] - sp[0], -(pos[1] - sp[1]), pos[2] - sp[2])
        out[n.lower()] = (m, sp, x)
    return out


def convert(P, name, path, unit=1.0, rules=None, keep_scale=True):
    nb = len(P['names'])
    tracks = []
    nscaled = 0
    for b, n in enumerate(P['names']):
        m, srest, x = (rules or {}).get(n.lower(), ('raw', None, None))
        t = {'name': n, 'pos': [], 'rot': [], 'scl': []}
        for f in range(P['frames']):
            k = P['keys'][f * nb + b]
            p = [v * unit for v in k[0:3]]
            if m == 'Skeleton':
                ue = tuple(srest)
            else:
                if m == 'AnimationScaled':
                    p = [v / x for v in p]
                elif m != 'raw':
                    p = [v - d for v, d in zip(p, x)]
                ue = uefmt.psa_pos_to_ue(p)
            t['pos'].append((f, ue))
            t['rot'].append((f, uefmt.psa_rot_to_ue(k[3:7], b == 0)))
            s = tuple(P['scales'][f * nb + b]) if (P['scales'] and keep_scale) else (1.0, 1.0, 1.0)
            t['scl'].append((f, s))
        if any(max(abs(c - 1) for c in v) > 1e-4 for _, v in t['scl']):
            nscaled += 1
        tracks.append(t)
    return uefmt.new_anim(name, P['frames'], P['fps'], tracks, path), nscaled


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('input', help='.psa, or a .json from blender/bake_ue_scale.py')
    ap.add_argument('output', help='.ueanim to write')
    ap.add_argument('--objpath', help='UE asset path, e.g. /Game/Character/Player/Pl01/Animation/cp/cp003_MyPose '
                    '(default: the output file name, no path)')
    ap.add_argument('--sequence', help='PSA sequence name or index (default: the first)')
    ap.add_argument('--metres', action='store_true', help='the PSA was exported in metres (scale 1.0 from a metre '
                    'scene): multiply translations by 100')
    ap.add_argument('--no-scale', action='store_true', help='ignore SCALEKEYS (write scale 1)')
    ap.add_argument('--rules', choices=('raw', 'mesh'), default='raw', help='translation rules (see above)')
    ap.add_argument('--model', help='--rules mesh: the custom mesh (.uemodel) the PSA was posed on')
    ap.add_argument('--skeleton', help='--rules mesh: property JSON of the shared skeleton (SK_pl00_001_Skeleton)')
    a = ap.parse_args()

    P = uefmt.read_psa(a.input, a.sequence)
    rules = None
    if a.rules == 'mesh':
        if not (a.model and a.skeleton):
            ap.error('--rules mesh needs --model and --skeleton')
        rules = mesh_rules(a.model, a.skeleton)
    if a.objpath:
        name, path = uefmt.objpath_fields(a.objpath)
    else:
        name, path = os.path.splitext(os.path.basename(a.output))[0], ''
    A, nscaled = convert(P, name, path, 100.0 if a.metres else 1.0, rules, not a.no_scale)
    uefmt.write_ueanim(a.output, A)
    print('%s: %d frames at %.2f fps, %d bones, %d with scale keys%s' % (
        os.path.basename(a.output), P['frames'], P['fps'], len(P['names']), nscaled,
        '' if P['scales'] else ' (no SCALEKEYS in the input)'))


if __name__ == '__main__':
    main()
