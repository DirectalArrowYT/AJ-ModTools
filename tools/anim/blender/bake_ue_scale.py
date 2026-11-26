"""Blender: bake an armature's action the way UE composes bones, for clips with scaled bones.

  blender -b scene.blend --python bake_ue_scale.py -- --out OUT.json [--armature NAME] [--action NAME]
                                                     [--start F] [--end F] [--fps FPS]

Then: psa2ueanim.py OUT.json OUT.ueanim --objpath /Game/... (add --metres if the armature is in metres).

Why: Blender and UE compose a scaled parent differently. In Blender, a parent's non-uniform scale shears its
children (an arm stretched along its length pulls a bent elbow straight). In UE, a child's rotation ignores the
parent's scale, and scales multiply per axis. So the same local keys give a different arm in each.
This reads each frame's armature-space bone matrix (with the PSK bone orientation, when the PSK/PSA add-on fork's
Fix Bone Tails was used) and rebuilds the locals by UE's rules:
  t = (R_p^-1 (P - P_p)) / S_p     r = R_p^-1 R     s = S / S_p
UE then shows each bone at the position, orientation and scale Blender shows (only shear inside a bone is lost).
Without scaled bones you don't need this: export a PSA from Blender instead.

Output: {names, nf, rate, keys [x y z qx qy qz qw dt], sk [sx sy sz]} in PSA conventions (Y-mirrored space as in
Blender, non-root rotations conjugated). Bones: the armature's bones, parents first; control-rig bones of the fork's
Animate Ready rig are left out. Constraints, IK and drivers are evaluated, since the evaluated pose is read.
"""
import argparse
import json
import sys

import bpy
from mathutils import Vector


def _fork_helpers():
    """get_pose_bone_original_matrix / is_rig_bone from the PSK/PSA add-on, whatever module name it was installed as"""
    import importlib
    for mod in list(sys.modules):
        if mod.endswith('io_scene_psk_psa.shared.helpers'):
            m = sys.modules[mod]
            break
    else:
        m = None
        for name in ('bl_ext.user_default.io_scene_psk_psa.shared.helpers', 'io_scene_psk_psa.shared.helpers'):
            try:
                m = importlib.import_module(name)
                break
            except ImportError:
                continue
    if m is None:
        print('PSK/PSA add-on not found: using Blender bone orientations', file=sys.stderr)
        return (lambda pb: pb.matrix.copy()), (lambda b: False)
    get = getattr(m, 'get_pose_bone_original_matrix', lambda pb: pb.matrix.copy())
    rig = getattr(m, 'is_rig_bone', lambda b: False)
    return get, rig


def main():
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else []
    ap = argparse.ArgumentParser(prog='bake_ue_scale.py', description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--out', required=True, help='.json to write')
    ap.add_argument('--armature', help='armature object name (default: the active object, else the only armature)')
    ap.add_argument('--action', help='action to bake (default: the armature\'s current action)')
    ap.add_argument('--start', type=int, help='first frame (default: the action\'s start)')
    ap.add_argument('--end', type=int, help='last frame (default: the action\'s end)')
    ap.add_argument('--fps', type=float, help='frame rate (default: the scene\'s)')
    a = ap.parse_args(argv)

    sc = bpy.context.scene
    if a.armature:
        arm = bpy.data.objects[a.armature]
    else:
        arms = [o for o in sc.objects if o.type == 'ARMATURE']
        act = bpy.context.view_layer.objects.active
        arm = act if act and act.type == 'ARMATURE' else (arms[0] if len(arms) == 1 else None)
        if arm is None:
            raise SystemExit('give --armature (found %s)' % [o.name for o in arms])
    if a.action:
        arm.animation_data_create()
        action = bpy.data.actions[a.action]
        arm.animation_data.action = action
        try:  # Blender 4.4+: an action has slots
            if action.slots:
                arm.animation_data.action_slot = action.slots[0]
        except AttributeError:
            pass
    action = arm.animation_data.action if arm.animation_data else None
    if action is None and (a.start is None or a.end is None):
        raise SystemExit('the armature has no action: give --action, or --start and --end')
    s0 = a.start if a.start is not None else int(action.frame_range[0])
    s1 = a.end if a.end is not None else int(action.frame_range[1])
    rate = a.fps or sc.render.fps / sc.render.fps_base

    get_matrix, is_rig = _fork_helpers()
    bones = [b for b in arm.pose.bones if not is_rig(b.bone)]
    keep = {b.name for b in bones}
    order = []

    def place(b):
        if b.name in [x.name for x in order]:
            return
        p = b.parent
        while p is not None and p.name not in keep:
            p = p.parent
        if p is not None:
            place(p)
        order.append(b)
    for b in bones:
        place(b)

    def kept_parent(b):
        p = b.parent
        while p is not None and p.name not in keep:
            p = p.parent
        return p
    names = [b.name for b in order]
    par = [names.index(kept_parent(b).name) if kept_parent(b) else -1 for b in order]
    if par.count(-1) != 1 or par[0] != -1:
        raise SystemExit('need exactly one root bone, got %s' % [names[i] for i, p in enumerate(par) if p < 0])

    keys, sk = [], []
    for f in range(s0, s1 + 1):
        sc.frame_set(f)
        W = [get_matrix(b).decompose() for b in order]
        for i, (P, R, S) in enumerate(W):
            if par[i] < 0:
                t, r, s = P, R, S
            else:
                Pp, Rp, Sp = W[par[i]]
                t = Rp.inverted() @ (P - Pp)
                t = Vector([t[k] / Sp[k] for k in range(3)])
                r = Rp.inverted() @ R
                s = Vector([S[k] / Sp[k] for k in range(3)])
            if par[i] >= 0:
                r = r.conjugated()
            keys.append([t[0], t[1], t[2], r.x, r.y, r.z, r.w, 1.0 / rate])
            sk.append([s[0], s[1], s[2]])
    nf = s1 - s0 + 1
    json.dump({'name': action.name if action else '', 'names': names, 'nf': nf, 'rate': rate,
               'keys': keys, 'sk': sk}, open(a.out, 'w'))
    print('BAKED %s: %d frames, %d bones -> %s' % (action.name if action else '', nf, len(names), a.out))


main()
