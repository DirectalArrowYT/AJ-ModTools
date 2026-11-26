#!/usr/bin/env python3
"""Self-test on synthetic data (no game files): builds small AJ-like and UR-like skeletons and clips, runs every
script on them and checks the results.

  test_synthetic.py SCRATCH_DIR
"""
import json
import math
import os
import random
import struct
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLS = os.path.dirname(HERE)
sys.path.insert(0, TOOLS)
import uefmt  # noqa: E402
from uefmt import qmul, qinv, qnorm, qrot, axis_angle, qangle  # noqa: E402

random.seed(7)
FAILS = []


def check(cond, what):
    print(('ok    ' if cond else 'FAIL  ') + what)
    if not cond:
        FAILS.append(what)


def run(*args):
    r = subprocess.run([sys.executable] + [str(a) for a in args], capture_output=True, text=True)
    if r.returncode != 0:
        print(r.stdout[-1500:], r.stderr[-1500:])
        raise SystemExit('command failed: %s' % ' '.join(map(str, args)))
    return r.stdout


# ----------------------------------------------------------------------------- synthetic skeletons
# (name, parent, translation): an AJ-style rig. Root holds the -90 X axis swap, every bone below has identity rest.
AJ = [('root', None, (0, 0, 0)), ('jointroot', 'root', (0, 95, 0)), ('COG', 'jointroot', (0, 0, 0)),
      ('waist', 'COG', (0, 10, 0)), ('chest', 'waist', (0, 20, 0)), ('neck', 'chest', (0, 18, 0)),
      ('head', 'neck', (0, 8, 0)), ('face', 'head', (0, 5, 3)), ('L_eye', 'face', (3, 2, 4)),
      ('R_eye', 'face', (-3, 2, 4)), ('jaw', 'face', (0, -3, 3)),
      ('AC_L_neckguard', 'chest', (6, 16, 0)), ('AC_R_neckguard', 'chest', (-6, 16, 0)),
      ('AC_B_neckguard', 'chest', (0, 16, -5))]
for s, x in (('L', 1), ('R', -1)):
    AJ += [('%s_collar' % s, 'chest', (x * 4, 15, 0)), ('%s_arm' % s, '%s_collar' % s, (x * 12, 0, 0)),
           ('%s_elbow' % s, '%s_arm' % s, (x * 26, 0, 0)), ('%s_wrist_EX' % s, '%s_elbow' % s, (x * 12, 0, 0)),
           ('%s_hand' % s, '%s_elbow' % s, (x * 24, 0, 0)), ('AC_%s_grenade' % s, '%s_elbow' % s, (x * 18, 0, 0)),
           ('%s_leg' % s, 'COG', (x * 9, -5, 0)), ('%s_knee' % s, '%s_leg' % s, (0, -42, 0)),
           ('%s_ankle' % s, '%s_knee' % s, (0, -40, 0))]
MODES = {'root': 'Animation', 'jointroot': 'AnimationScaled', 'COG': 'AnimationScaled', 'face': 'Animation',
         'L_eye': 'Animation', 'R_eye': 'Animation', 'jaw': 'Animation'}
ROOT_ROT = axis_angle((1, 0, 0), -90)


def skeleton_json(bones, rots, path):
    names = [b[0] for b in bones]
    info = [{'Name': n, 'ParentIndex': names.index(p) if p else -1} for n, p, _ in bones]
    pose = [{'Rotation': dict(zip('XYZW', r)), 'Translation': dict(zip('XYZ', t)),
             'Scale3D': {'X': 1, 'Y': 1, 'Z': 1}} for (_, _, t), r in zip(bones, rots)]
    tree = [{'TranslationRetargetingMode': 'EBoneTranslationRetargetingMode::' + MODES.get(n, 'Skeleton')}
            for n, _, _ in bones]
    json.dump([{'Type': 'Skeleton', 'Name': os.path.basename(path)[:-5], 'Properties': {'BoneTree': tree},
                'ReferenceSkeleton': {'FinalRefBoneInfo': info, 'FinalRefBonePose': pose}}], open(path, 'w'))


def rand_q(deg=180):
    ax = [random.uniform(-1, 1) for _ in range(3)]
    return axis_angle(ax, random.uniform(-deg, deg))


def write_psa(path, names, parents, frames, fps, keys, scales=None, seq='Take'):
    """keys: frame-major [(x, y, z, qx, qy, qz, qw)] in PSA space"""
    def chunk(cid, size, items):
        return cid.encode().ljust(20, b'\0') + struct.pack('<3i', 20100422, size, len(items)) + b''.join(items)
    bones = [n.encode().ljust(64, b'\0') + struct.pack('<3i', 0, parents.count(i), max(parents[i], 0)) +
             struct.pack('<4f3f4f', 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0) for i, n in enumerate(names)]
    info = seq.encode().ljust(64, b'\0') + b'None'.ljust(64, b'\0') + \
        struct.pack('<4i3f3i', len(names), 0, 0, 0, 1.0, frames / fps, fps, 0, 0, frames)
    assert len(info) == 168
    k = [struct.pack('<7ff', *v, 1.0 / fps) for v in keys]
    data = chunk('ANIMHEAD', 0, []) + chunk('BONENAMES', 120, bones) + chunk('ANIMINFO', 168, [info]) + \
        chunk('ANIMKEYS', 32, k)
    if scales:
        data += chunk('SCALEKEYS', 16, [struct.pack('<3ff', *s, 1.0 / fps) for s in scales])
    open(path, 'wb').write(data)


def ue_to_psa(pos, rot, is_root):
    """the other direction, written from the definition: mirror Y, then conjugate non-root rotations"""
    p = (pos[0], -pos[1], pos[2])
    q = (-rot[0], rot[1], -rot[2], rot[3])          # the same rotation seen in the Y-mirrored space
    if not is_root:
        q = (-q[0], -q[1], -q[2], q[3])
    return p + q


def fk(parents, pos, rot):
    wp, wr = [None] * len(parents), [None] * len(parents)
    for i, p in enumerate(parents):
        if p < 0:
            wp[i], wr[i] = tuple(pos[i]), tuple(rot[i])
        else:
            wr[i] = qnorm(qmul(wr[p], rot[i]))
            wp[i] = tuple(a + b for a, b in zip(wp[p], qrot(wr[p], pos[i])))
    return wp, wr


def anim_pose(A, names, rest_pos, rest_rot, f):
    T = {t['name']: t for t in A['tracks']}
    pos, rot = [], []
    for i, n in enumerate(names):
        t = T.get(n)
        pos.append(uefmt.sample(t['pos'], f, False) if t and t['pos'] else rest_pos[i])
        rot.append(uefmt.sample(t['rot'], f, True) if t and t['rot'] else rest_rot[i])
    return pos, rot


def main(scratch):
    os.makedirs(scratch, exist_ok=True)
    J = lambda *p: os.path.join(scratch, *p)
    an = [b[0] for b in AJ]
    apar = [an.index(p) if p else -1 for _, p, _ in AJ]
    arot = [ROOT_ROT] + [(0.0, 0.0, 0.0, 1.0)] * (len(AJ) - 1)
    apos = [tuple(float(x) for x in t) for _, _, t in AJ]
    skeleton_json(AJ, arot, J('SK_aj_skeleton.json'))

    # --help / usage for every script
    for s in ('psa2ueanim.py', 'ur_retarget.py', 'bake_face.py', 'make_loop.py', 'fixtwist.py',
              'patch_skeleton_guid.py', 'ur_face_timeline.py'):
        out = run(os.path.join(TOOLS, s), '--help')
        check(len(out) > 200, '%s --help' % s)

    # 1. ueanim write / read round trip
    tr = [{'name': n, 'pos': [(0, apos[i]), (4, apos[i])], 'rot': [(0, arot[i])], 'scl': [(0, (1.0, 1.0, 1.0))]}
          for i, n in enumerate(an)]
    A = uefmt.new_anim('rt', 5, 30.0, tr, 'HeroGame/Content/X/rt.rt', [{'name': 'c', 'keys': [(0, 1.0), (4, 0.5)]}])
    uefmt.write_ueanim(J('rt.ueanim'), A)
    B = uefmt.read_ueanim(J('rt.ueanim'))
    same = all(abs(x - y) < 1e-6 for t, u in zip(A['tracks'], B['tracks'])
               for k in ('pos', 'rot', 'scl') for (_, v), (_, w) in zip(t[k], u[k]) for x, y in zip(v, w))
    check(same and B['frames'] == 5 and B['curves'][0]['keys'][1][1] == 0.5 and B['path'] == A['path'],
          'ueanim round trip')

    # 2. psa2ueanim: a random AJ clip in PSA space; FK of the result (UE) must be the Y-mirror of FK in PSA space
    nf = 6
    ue_keys = []
    for f in range(nf):
        frame = []
        for i in range(len(an)):
            q = arot[i] if i == 0 else rand_q(60)
            p = tuple(x + random.uniform(-2, 2) for x in apos[i])
            frame.append((p, q))
        ue_keys.append(frame)
    psa_keys = [ue_to_psa(p, q, i == 0) for frame in ue_keys for i, (p, q) in enumerate(frame)]
    scales = [(1.0, 1.0, 1.0)] * (nf * len(an))
    ia = an.index('L_arm')
    scales[3 * len(an) + ia] = (3.0, 1.5, 1.5)
    write_psa(J('clip.psa'), an, apar, nf, 30.0, psa_keys, scales)
    run(os.path.join(TOOLS, 'psa2ueanim.py'), J('clip.psa'), J('clip.ueanim'),
        '--objpath', '/Game/Character/Player/Pl01/Animation/cp/cp003_Test')
    C = uefmt.read_ueanim(J('clip.ueanim'))
    err = 0.0
    for f in range(nf):
        pos, rot = anim_pose(C, an, apos, arot, f)
        wp, _ = fk(apar, pos, rot)
        # PSA space FK: local rotation of a non-root bone is conj(stored), root as stored
        pp = [psa_keys[f * len(an) + i][0:3] for i in range(len(an))]
        pq = [tuple(psa_keys[f * len(an) + i][3:7]) for i in range(len(an))]
        pq = [q if i == 0 else qinv(q) for i, q in enumerate(pq)]
        wpp, _ = fk(apar, pp, pq)
        err = max(err, max(math.dist((a[0], -a[1], a[2]), b) for a, b in zip(wp, wpp)))
    check(err < 1e-3, 'psa2ueanim space: FK matches the mirrored PSA FK (max %.2e cm)' % err)
    check(C['name'] == 'cp003_Test' and C['path'] == 'HeroGame/Content/Character/Player/Pl01/Animation/cp/'
          'cp003_Test.cp003_Test', 'psa2ueanim object path')
    sc = [t for t in C['tracks'] if t['name'] == 'L_arm'][0]['scl'][3][1]
    check(max(abs(a - b) for a, b in zip(sc, (3.0, 1.5, 1.5))) < 1e-6, 'psa2ueanim scale keys')
    run(os.path.join(TOOLS, 'psa2ueanim.py'), J('clip.psa'), J('clip_m.ueanim'), '--metres')
    Cm = uefmt.read_ueanim(J('clip_m.ueanim'))
    check(abs(Cm['tracks'][1]['pos'][0][1][1] - 100 * C['tracks'][1]['pos'][0][1][1]) < 1e-3, 'psa2ueanim --metres')

    # 2b. --rules mesh: a mesh with longer bones; PSA posed at mesh rest -> skeleton values
    mesh_pos = [tuple(x * 1.2 for x in p) for p in apos]
    write_uemodel(J('mesh.uemodel'), an, apar, mesh_pos, arot)
    rest_keys = [ue_to_psa(mesh_pos[i], arot[i], i == 0) for i in range(len(an))]
    write_psa(J('meshrest.psa'), an, apar, 1, 30.0, rest_keys)
    run(os.path.join(TOOLS, 'psa2ueanim.py'), J('meshrest.psa'), J('meshrest.ueanim'), '--rules', 'mesh',
        '--model', J('mesh.uemodel'), '--skeleton', J('SK_aj_skeleton.json'))
    M = {t['name']: t['pos'][0][1] for t in uefmt.read_ueanim(J('meshrest.ueanim'))['tracks']}
    ok = all(math.dist(M[n], apos[i]) < 1e-3 for i, n in enumerate(an))
    check(ok, 'psa2ueanim --rules mesh: mesh rest maps back to skeleton rest for every mode')

    # 3. ur_retarget: a UR-like rig (extra 'spine', oriented rests, other lengths); world deltas must carry over
    UR = []
    for n, p, t in AJ:
        if n == 'chest':
            UR.append(('spine', 'waist', (0, 9, 0)))
            p = 'spine'
            t = (0, 9, 0)
        UR.append((n, p, tuple(x * 0.9 for x in t)))
    un = [b[0] for b in UR]
    upar = [un.index(p) if p else -1 for _, p, _ in UR]
    urot = [ROOT_ROT] + [rand_q(90) for _ in UR[1:]]
    upos = [tuple(float(x) for x in t) for _, _, t in UR]
    skeleton_json(UR, urot, J('SK_ur_skeleton.json'))
    uw_rest = uefmt.world_rot(upar, urot)
    nf = 5
    deltas = [[rand_q(70) for _ in un] for _ in range(nf)]
    for f in range(nf):
        deltas[f][0] = (0.0, 0.0, 0.0, 1.0)
    ur_tracks = {n: {'name': n, 'pos': [], 'rot': [], 'scl': [(0, (1.0, 1.0, 1.0))]} for n in un}
    hip = [(0.0, 3.0 * f, 1.0 * f) for f in range(nf)]
    for f in range(nf):
        W = [qnorm(qmul(deltas[f][i], uw_rest[i])) for i in range(len(un))]
        for i, n in enumerate(un):
            p = upar[i]
            loc = W[i] if p < 0 else qnorm(qmul(qinv(W[p]), W[i]))
            ur_tracks[n]['rot'].append((f, loc))
            d = hip[f] if n == 'jointroot' else (0, 0, 0)
            ur_tracks[n]['pos'].append((f, tuple(a + b for a, b in zip(upos[i], d))))
    uefmt.write_ueanim(J('ur_em000.ueanim'), uefmt.new_anim('ur_em000', nf, 30.0, list(ur_tracks.values())))
    psa_ur = [ue_to_psa(ur_tracks[n]['pos'][f][1], ur_tracks[n]['rot'][f][1], i == 0)
              for f in range(nf) for i, n in enumerate(un)]
    write_psa(J('ur_em000.psa'), un, upar, nf, 30.0, psa_ur)
    for src in ('ur_em000.ueanim', 'ur_em000.psa'):
        run(os.path.join(TOOLS, 'ur_retarget.py'), J(src), J('rt_' + src + '.ueanim'),
            '--ur-skeleton', J('SK_ur_skeleton.json'), '--aj-skeleton', J('SK_aj_skeleton.json'),
            '--neckguard-follow', '0')
        R = uefmt.read_ueanim(J('rt_' + src + '.ueanim'))
        aw_rest = uefmt.world_rot(apar, arot)
        face = uefmt.subtree(an, apar, 'face')
        guards = {an.index(g) for g in ('AC_L_neckguard', 'AC_R_neckguard', 'AC_B_neckguard')}
        err = 0.0
        for f in range(nf):
            pos, rot = anim_pose(R, an, apos, arot, f)
            aw = uefmt.world_rot(apar, rot)
            for i, n in enumerate(an):
                if i in face or i in guards or i == 0:
                    continue
                exp = qmul(deltas[f][un.index(n)], aw_rest[i])
                err = max(err, qangle(aw[i], exp))
        check(err < 0.01, 'ur_retarget from %s: world rotation deltas carried over (max %.4f deg)' % (src, err))
        names = {t['name'] for t in R['tracks']}
        check(not (names & {an[i] for i in face}), 'ur_retarget leaves the face subtree out')
        jr = [t for t in R['tracks'] if t['name'] == 'jointroot'][0]
        sc = abs(apos[1][1]) / abs(upos[1][1])
        expect = tuple(a + b * sc for a, b in zip(apos[1], hip[4]))
        check(math.dist(jr['pos'][4][1], expect) < 1e-3, 'ur_retarget hip travel scaled by %.3f' % sc)
    run(os.path.join(TOOLS, 'ur_retarget.py'), J('ur_em000.ueanim'), J('rt_len.ueanim'),
        '--ur-skeleton', J('SK_ur_skeleton.json'), '--aj-skeleton', J('SK_aj_skeleton.json'),
        '--lengths', J('mesh.uemodel'), '--objpath', '/Game/Character/Player/Pl01/Animation/ur/ur_em000')
    R = uefmt.read_ueanim(J('rt_len.ueanim'))
    T = {t['name']: t for t in R['tracks']}
    check(math.dist(T['L_elbow']['pos'][0][1], mesh_pos[an.index('L_elbow')]) < 1e-3 and len(T) == len(an),
          "ur_retarget --lengths: the target's bone lengths, every bone has a track")
    run(os.path.join(TOOLS, 'ur_retarget.py'), J('ur_em000.ueanim'), J('rt_ng.ueanim'),
        '--ur-skeleton', J('SK_ur_skeleton.json'), '--aj-skeleton', J('SK_aj_skeleton.json'))
    R = uefmt.read_ueanim(J('rt_ng.ueanim'))
    pos, rot = anim_pose(R, an, apos, arot, 3)
    aw = uefmt.world_rot(apar, rot)
    nk, g = an.index('neck'), an.index('AC_B_neckguard')
    dn = qmul(aw[nk], qinv(uefmt.world_rot(apar, arot)[nk]))
    dg = qmul(aw[g], qinv(uefmt.world_rot(apar, arot)[g]))
    check(qangle(dn, dg) < 0.01, 'ur_retarget neck guards follow the neck')

    # 4. ur_face_timeline + bake_face
    fa = J('fa')
    os.makedirs(fa, exist_ok=True)
    fb = [an[i] for i in sorted(uefmt.subtree(an, apar, 'face')) if an[i] != 'face']
    for stem, ang in (('fa000_FaceIdle', 0.0), ('fa007_FaceAct002', 20.0), ('fa009_FaceDmgWeak', -15.0)):
        tr = [{'name': b, 'pos': [(0, apos[an.index(b)])], 'rot': [(0, axis_angle((1, 0, 0), ang))],
               'scl': [(0, (1.0, 1.0, 1.0))]} for b in fb]
        uefmt.write_ueanim(os.path.join(fa, stem + '.ueanim'), uefmt.new_anim(stem, 2, 30.0, tr))
    seq = [{'Type': 'AnimSequence', 'Name': 'em000_EmotionAct000', 'Properties': {
        'SequenceLength': 4 / 30.0, 'Notifies': [
            {'NotifyName': 'ANS_FacialAnimation', 'LinkValue': 0.0, 'Duration': 0.05,
             'NotifyStateClass': {'ObjectName': "ANS_FacialAnimation'em000:ANS_FacialAnimation_0'"}},
            {'NotifyName': 'ANS_FacialAnimation', 'LinkValue': 0.06, 'Duration': 0.02,
             'NotifyStateClass': {'ObjectName': "ANS_FacialAnimation'em000:ANS_FacialAnimation_1'"}}]}},
        {'Type': 'ANS_FacialAnimation', 'Name': 'ANS_FacialAnimation_0',
         'Properties': {'_id': 'EAnimationId::FaceAct003', '_blendInTime': 0.0, '_blendOutTime': 0.0}},
        {'Type': 'ANS_FacialAnimation', 'Name': 'ANS_FacialAnimation_1',
         'Properties': {'_id': 'EAnimationId::FaceDmgStrong', '_blendInTime': 0.0, '_blendOutTime': 0.0}}]
    json.dump(seq, open(J('em000_EmotionAct000.json'), 'w'))
    run(os.path.join(TOOLS, 'ur_face_timeline.py'), J('timeline.json'), J('em000_EmotionAct000.json'))
    TL = json.load(open(J('timeline.json')))
    check(TL['em000_EmotionAct000']['faces'][0][0] == 'FaceAct003', 'ur_face_timeline reads the face ids')
    run(os.path.join(TOOLS, 'bake_face.py'), J('rt_ng.ueanim'), J('faced.ueanim'), '--skeleton',
        J('SK_aj_skeleton.json'), '--fa-dir', fa, '--timeline', J('timeline.json'), '--key', 'em000_EmotionAct000')
    Fc = {t['name']: t for t in uefmt.read_ueanim(J('faced.ueanim'))['tracks']}
    jaw = Fc['jaw']['rot']
    a0 = math.degrees(2 * math.atan2(jaw[0][1][0], jaw[0][1][3]))
    a3 = math.degrees(2 * math.atan2(jaw[3][1][0], jaw[3][1][3]))
    check(abs(a0 - 20) < 0.01 and abs(a3 + 15) < 0.01,
          'bake_face: FaceAct003 falls back to FaceAct002, DmgStrong to DmgWeak, the last face holds (%.1f, %.1f)'
          % (a0, a3))

    # 5. make_loop
    run(os.path.join(TOOLS, 'make_loop.py'), J('rt_ng.ueanim'), J('loop.ueanim'), '--skeleton',
        J('SK_aj_skeleton.json'), '--seconds', '1.0')
    run(os.path.join(TOOLS, 'make_loop.py'), J('rt_ng.ueanim'), J('hold.ueanim'), '--hold')
    Lp = uefmt.read_ueanim(J('loop.ueanim'))
    src = uefmt.read_ueanim(J('rt_ng.ueanim'))
    sp_, sr_ = anim_pose(src, an, apos, arot, src['frames'] - 1)
    l0p, l0r = anim_pose(Lp, an, apos, arot, 0)
    lnp, lnr = anim_pose(Lp, an, apos, arot, Lp['frames'] - 1)
    lmp, lmr = anim_pose(Lp, an, apos, arot, Lp['frames'] // 4)
    e0 = max(qangle(a, b) for a, b in zip(sr_, l0r))
    en = max(qangle(a, b) for a, b in zip(sr_, lnr))
    em = qangle(sr_[an.index('chest')], lmr[an.index('chest')])
    check(e0 < 0.01 and en < 0.01 and em > 0.1, 'make_loop: starts and ends on the end pose, breathes between')
    H = uefmt.read_ueanim(J('hold.ueanim'))
    check(H['frames'] == 2, 'make_loop --hold: 2 frames')
    check(not uefmt.check_anim(Lp) and not uefmt.check_anim(H), 'make_loop output passes check_anim')

    # 6. fixtwist: elbow rolled +150, hand -150 -> totals spread, hand orientation kept
    tr = []
    for i, n in enumerate(an):
        q = arot[i]
        if n == 'L_elbow':
            q = qmul(axis_angle((0, 0, 1), 30), axis_angle((1, 0, 0), 150))
        if n == 'L_hand':
            q = qmul(axis_angle((1, 0, 0), -150), axis_angle((0, 1, 0), 20))
        tr.append({'name': n, 'pos': [(0, apos[i])], 'rot': [(0, q), (1, q)], 'scl': [(0, (1.0, 1.0, 1.0))]})
    uefmt.write_ueanim(J('twist.ueanim'), uefmt.new_anim('twist', 2, 30.0, tr))
    out = run(os.path.join(TOOLS, 'fixtwist.py'), J('twist.ueanim'), J('twist_fixed.ueanim'), '--print')
    Tw = {t['name']: t for t in uefmt.read_ueanim(J('twist_fixed.ueanim'))['tracks']}
    T0 = {t['name']: t for t in tr}
    before = qmul(T0['L_elbow']['rot'][0][1], T0['L_hand']['rot'][0][1])
    after = qmul(Tw['L_elbow']['rot'][0][1], Tw['L_hand']['rot'][0][1])
    wx = Tw['L_wrist_EX']['rot'][0][1]
    check(qangle(before, after) < 0.01 and abs(math.degrees(2 * math.atan2(wx[0], wx[3]))) < 1.0,
          'fixtwist keeps the hand, wrist_EX near 0 for a cancelling roll (%s)' % out.strip().splitlines()[0])

    # 7. patch_skeleton_guid: synthetic cooked files
    ck = J('cooked', 'HeroGame', 'Content', 'X')
    os.makedirs(ck, exist_ok=True)
    ed = bytes(random.randrange(256) for _ in range(16))
    game = bytes(random.randrange(256) for _ in range(16))
    for k in range(3):
        filler = lambda: bytes(random.randrange(256) for _ in range(300))
        open(os.path.join(ck, 'a%d.uexp' % k), 'wb').write(filler() + ed + filler())
        open(os.path.join(ck, 'a%d.uasset' % k), 'wb').write(filler())
    out = run(os.path.join(TOOLS, 'patch_skeleton_guid.py'), 'find', *[os.path.join(ck, 'a%d.uexp' % k) for k in range(3)])
    check(ed.hex() in out and 'candidate' in out, 'patch_skeleton_guid find: the shared GUID is found')
    out = run(os.path.join(TOOLS, 'patch_skeleton_guid.py'), 'patch', J('cooked'), '--from', ed.hex(),
              '--to', game.hex(), '--min', '3')
    n = sum(open(os.path.join(ck, 'a%d.uexp' % k), 'rb').read().count(game) for k in range(3))
    check(n == 3 and 'raw bytes' in out, 'patch_skeleton_guid patch (raw byte order)')
    fg = '-'.join('%08X' % x for x in struct.unpack('<4I', game))
    out = run(os.path.join(TOOLS, 'patch_skeleton_guid.py'), 'patch', J('cooked'), '--from', fg,
              '--to', ed.hex(), '--dry-run')
    check('FGuid' in out and 'would patch 3' in out, 'patch_skeleton_guid accepts FGuid-style text')

    # 8. info
    for f in ('clip.ueanim', 'clip.psa', 'mesh.uemodel', 'SK_aj_skeleton.json'):
        out = run(os.path.join(TOOLS, 'uefmt.py'), 'info', J(f))
        check(bool(out.strip()), 'uefmt info %s' % f)

    print('\n%d failure(s)' % len(FAILS))
    sys.exit(1 if FAILS else 0)


def write_uemodel(path, names, parents, pos, rot):
    """a skeleton-only .uemodel (no LODs) for tools that read bones"""
    fs = uefmt._fs
    bones = b''.join(fs(n) + struct.pack('<i3f4f3f', p, *pp, *r, 1, 1, 1) for n, p, pp, r in zip(names, parents, pos, rot))
    battr = fs('BONES') + struct.pack('<i', len(struct.pack('<i', len(names)) + bones)) + \
        struct.pack('<i', len(names)) + bones
    skel = struct.pack('<i', 1) + battr
    body = struct.pack('<i', 1) + fs('SKELETON') + struct.pack('<i', len(skel)) + skel
    open(path, 'wb').write(b'UEFORMAT' + fs('UEMODEL') + bytes([10]) + fs('mesh') + fs('mesh') + b'\0' + body)


if __name__ == '__main__':
    if len(sys.argv) != 2 or sys.argv[1] in ('-h', '--help'):
        print(__doc__.strip())
        sys.exit(0 if len(sys.argv) == 2 else 1)
    main(sys.argv[1])
