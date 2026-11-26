#!/usr/bin/env python3
"""Shared helpers for the AJ animation tools: quaternions, UEFormat .ueanim / .uemodel, PSA, skeleton JSON.

Pure Python (no numpy). Optional: `zstandard` to read ZSTD-compressed .ueanim/.uemodel files.

Run it on its own to print a summary of a file:
  uefmt.py info FILE.ueanim|FILE.psa|FILE.uemodel|SKELETON.json
"""
import gzip
import io
import json
import math
import struct
import sys

# ----------------------------------------------------------------------------- quaternions (x, y, z, w)


def qmul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz)


def qinv(a):
    """inverse of a unit quaternion"""
    return (-a[0], -a[1], -a[2], a[3])


def qnorm(a):
    n = math.sqrt(sum(x * x for x in a)) or 1.0
    return tuple(x / n for x in a)


def qrot(q, v):
    return qmul(qmul(q, (v[0], v[1], v[2], 0.0)), qinv(q))[:3]


def qdot(a, b):
    return sum(x * y for x, y in zip(a, b))


def slerp(a, b, t):
    d = qdot(a, b)
    if d < 0:
        b = tuple(-x for x in b)
        d = -d
    if d > 0.9995:
        return qnorm(tuple(x + (y - x) * t for x, y in zip(a, b)))
    th = math.acos(min(1.0, d))
    s = math.sin(th)
    return tuple((math.sin((1 - t) * th) * x + math.sin(t * th) * y) / s for x, y in zip(a, b))


def lerp(a, b, t):
    return tuple(x + (y - x) * t for x, y in zip(a, b))


def axis_angle(axis, deg):
    n = math.sqrt(sum(x * x for x in axis)) or 1.0
    s = math.sin(math.radians(deg) / 2)
    return (axis[0] / n * s, axis[1] / n * s, axis[2] / n * s, math.cos(math.radians(deg) / 2))


def qangle(a, b):
    """angle in degrees between two rotations"""
    return math.degrees(2 * math.acos(min(1.0, abs(qdot(qnorm(a), qnorm(b))))))


def sample(keys, f, is_rot):
    """value at frame f from [(frame, value)] keys, interpolated; None when there are no keys"""
    if not keys:
        return None
    if f <= keys[0][0]:
        return tuple(keys[0][1])
    for (fa, va), (fb, vb) in zip(keys, keys[1:]):
        if fa <= f <= fb:
            t = (f - fa) / (fb - fa) if fb > fa else 0.0
            return slerp(va, vb, t) if is_rot else lerp(va, vb, t)
    return tuple(keys[-1][1])


# ----------------------------------------------------------------------------- binary reader


class _R:
    def __init__(self, b):
        self.b = b
        self.o = 0

    def take(self, n):
        v = self.b[self.o:self.o + n]
        if len(v) != n:
            raise ValueError('unexpected end of data')
        self.o += n
        return v

    def i(self):
        return struct.unpack('<i', self.take(4))[0]

    def f(self):
        return struct.unpack('<f', self.take(4))[0]

    def u8(self):
        return self.take(1)[0]

    def fs(self):
        return self.take(self.i()).decode('utf-8', 'replace')

    def vec(self, n):
        return struct.unpack('<%df' % n, self.take(4 * n))


def _fs(s):
    b = s.encode()
    return struct.pack('<i', len(b)) + b


def _ueformat_body(path):
    """-> (ident, version, name, objpath, decompressed body bytes)"""
    r = _R(open(path, 'rb').read())
    if r.take(8) != b'UEFORMAT':
        raise ValueError('%s: not a UEFormat file' % path)
    ident = r.fs()
    ver = r.u8()
    name = r.fs()
    objpath = r.fs() if ver >= 10 else ''
    if r.u8():
        ctype = r.fs()
        usize = r.i()
        csize = r.i()
        data = r.take(csize)
        if ctype == 'ZSTD':
            try:
                import zstandard
            except ImportError:
                raise SystemExit('%s is ZSTD-compressed: pip install zstandard, or export it uncompressed' % path)
            data = zstandard.ZstdDecompressor().decompress(data, max_output_size=usize)
        elif ctype == 'GZIP':
            data = gzip.decompress(data)
        else:
            raise ValueError('unknown compression %s' % ctype)
    else:
        data = r.b[r.o:]
    return ident, ver, name, objpath, data


# ----------------------------------------------------------------------------- .ueanim
# An anim is a dict:
#   name, path, frames, fps, refpose, addtype, reftype, refframe,
#   tracks: [{name, pos: [(frame, (x, y, z))], rot: [(frame, (x, y, z, w))], scl: [(frame, (x, y, z))]}],
#   curves: [{name, keys: [(frame, value)]}], extra: [(attribute name, raw bytes)] (kept as is)
# Values are in UE space (cm, UE quaternions), bone-local.


def new_anim(name, frames, fps, tracks, path='', curves=None):
    return {'ident': 'UEANIM', 'ver': 10, 'name': name, 'path': path, 'frames': frames, 'fps': fps,
            'refpose': '', 'addtype': 0, 'reftype': 0, 'refframe': 0, 'tracks': tracks,
            'curves': curves or [], 'extra': []}


def read_ueanim(path):
    ident, ver, name, objpath, data = _ueformat_body(path)
    if ident != 'UEANIM':
        raise ValueError('%s: %s, not UEANIM' % (path, ident))
    a = new_anim(name, 0, 30.0, [], objpath)
    a['ident'] = ident
    a['ver'] = ver
    r = _R(data)
    for _ in range(r.i()):
        an = r.fs()
        p = _R(r.take(r.i()))
        if an == 'METADATA':
            a['frames'] = p.i()
            a['fps'] = p.f()
            a['refpose'] = p.fs()
            a['addtype'] = p.u8()
            a['reftype'] = p.u8()
            a['refframe'] = p.i()
        elif an == 'TRACKS':
            for _ in range(p.i()):
                t = {'name': p.fs()}
                t['pos'] = [(p.i(), p.vec(3)) for _ in range(p.i())]
                t['rot'] = [(p.i(), p.vec(4)) for _ in range(p.i())]
                t['scl'] = [(p.i(), p.vec(3)) for _ in range(p.i())]
                a['tracks'].append(t)
        elif an == 'CURVES':
            for _ in range(p.i()):
                c = {'name': p.fs()}
                c['keys'] = [(p.i(), p.f()) for _ in range(p.i())]
                a['curves'].append(c)
        else:
            a['extra'].append((an, p.b))
    return a


def check_anim(a):
    """problems the UEFormat importer would turn into wrong poses. It fills the frames between keys with the
    previous key (no interpolation), and a track with no position keys gets (0, 0, 0)."""
    out = []
    for t in a['tracks']:
        if not t['pos']:
            out.append('%s: no position keys (the importer uses 0, 0, 0)' % t['name'])
        for k in ('pos', 'rot', 'scl'):
            fr = [f for f, _ in t[k]]
            if fr != sorted(fr):
                out.append('%s: %s keys out of order' % (t['name'], k))
            if fr and (fr[0] < 0 or fr[-1] >= a['frames']):
                out.append('%s: %s key outside 0..%d' % (t['name'], k, a['frames'] - 1))
    return out


def write_ueanim(path, a, warn=True):
    if warn:
        for w in check_anim(a)[:10]:
            print('warning:', w, file=sys.stderr)
    m = struct.pack('<if', a['frames'], a['fps']) + _fs(a.get('refpose', '')) + \
        bytes([a.get('addtype', 0), a.get('reftype', 0)]) + struct.pack('<i', a.get('refframe', 0))
    t = io.BytesIO()
    t.write(struct.pack('<i', len(a['tracks'])))
    for tr in a['tracks']:
        t.write(_fs(tr['name']))
        for k, n in (('pos', 3), ('rot', 4), ('scl', 3)):
            t.write(struct.pack('<i', len(tr[k])))
            for fr, v in tr[k]:
                t.write(struct.pack('<i%df' % n, int(fr), *v))
    c = io.BytesIO()
    c.write(struct.pack('<i', len(a.get('curves', []))))
    for cv in a.get('curves', []):
        c.write(_fs(cv['name']) + struct.pack('<i', len(cv['keys'])))
        for fr, v in cv['keys']:
            c.write(struct.pack('<if', int(fr), v))
    attrs = [('METADATA', m), ('TRACKS', t.getvalue()), ('CURVES', c.getvalue())] + list(a.get('extra', []))
    body = struct.pack('<i', len(attrs)) + b''.join(_fs(n) + struct.pack('<i', len(p)) + p for n, p in attrs)
    with open(path, 'wb') as f:
        f.write(b'UEFORMAT' + _fs('UEANIM') + bytes([10]) + _fs(a['name']) + _fs(a.get('path', '')) + b'\0' + body)


def objpath_fields(objpath):
    """'/Game/Dir/Name' -> (asset name, path string stored in the .ueanim)"""
    name = objpath.rstrip('/').split('/')[-1].split('.')[0]
    if objpath.startswith('/Game/'):
        p = 'HeroGame/Content/' + objpath[len('/Game/'):].split('.')[0]
        return name, p + '.' + name
    return name, objpath


# ----------------------------------------------------------------------------- .uemodel bones


def read_uemodel_bones(path):
    """UEFormat .uemodel -> [(name, parent index, pos, rot (x, y, z, w), scale)] (bone-local, UE space)"""
    ident, ver, name, objpath, data = _ueformat_body(path)
    r = _R(data)
    for _ in range(r.i()):
        an = r.fs()
        p = _R(r.take(r.i()))
        if an != 'SKELETON':
            continue
        for _ in range(p.i()):
            sn = p.fs()
            sp = _R(p.take(p.i()))
            if sn == 'BONES':
                return [(sp.fs(), sp.i(), sp.vec(3), sp.vec(4), sp.vec(3)) for _ in range(sp.i())]
    raise ValueError('%s: no SKELETON/BONES' % path)


# ----------------------------------------------------------------------------- PSA
# PSA space is UE space with Y mirrored. A PSA key stores pos (x, y, z) and a quaternion; for every bone but the first
# (the root) the quaternion is also conjugated. UE = (x, -y, z) and (qx, -qy, qz, qw) for non-root bones,
# (-qx, qy, -qz, qw) for the root.


def psa_chunks(data):
    o = 0
    out = {}
    while o + 32 <= len(data):
        cid = data[o:o + 20].split(b'\0')[0].decode('ascii', 'replace')
        _, size, count = struct.unpack_from('<3i', data, o + 20)
        o += 32
        out[cid] = (size, count, data[o:o + size * count])
        o += size * count
    return out


def read_psa(path, sequence=None):
    """-> dict names, frames, fps, seq (sequence name), keys [(x, y, z, qx, qy, qz, qw)] frame-major in names order,
    scales [(sx, sy, sz)] or None. Raw PSA values (no space conversion). `sequence`: name or index, default the first.
    A .json written by blender/bake_ue_scale.py ({names, nf, rate, keys, sk}) is read the same way."""
    if path.endswith('.json'):
        j = json.load(open(path))
        return {'names': j['names'], 'frames': j['nf'], 'fps': j['rate'], 'seq': j.get('name', ''),
                'keys': [tuple(k[:7]) for k in j['keys']], 'scales': [tuple(s) for s in j['sk']] if j.get('sk') else None}
    C = psa_chunks(open(path, 'rb').read())
    for need in ('BONENAMES', 'ANIMINFO', 'ANIMKEYS'):
        if need not in C:
            raise ValueError('%s: no %s chunk, not a PSA' % (path, need))
    sz, cnt, bd = C['BONENAMES']
    names = [bd[i * sz:i * sz + 64].split(b'\0')[0].decode() for i in range(cnt)]
    asz, acnt, ad = C['ANIMINFO']
    seqs = []
    for s in range(acnt):
        rec = ad[s * asz:(s + 1) * asz]
        seqs.append({'name': rec[:64].split(b'\0')[0].decode(), 'bones': struct.unpack_from('<i', rec, 128)[0],
                     'fps': struct.unpack_from('<f', rec, 152)[0], 'first': struct.unpack_from('<i', rec, 160)[0],
                     'frames': struct.unpack_from('<i', rec, 164)[0]})
    if sequence is None:
        sq = seqs[0]
    elif isinstance(sequence, int) or str(sequence).isdigit():
        sq = seqs[int(sequence)]
    else:
        m = [s for s in seqs if s['name'] == sequence]
        if not m:
            raise SystemExit('%s: no sequence %r (has: %s)' % (path, sequence, ', '.join(s['name'] for s in seqs)))
        sq = m[0]
    nb = len(names)
    if sq['bones'] != nb:
        raise ValueError('%s: sequence has %d bones, BONENAMES has %d' % (path, sq['bones'], nb))
    ksz, kcnt, kd = C['ANIMKEYS']
    k0 = sq['first'] * nb  # keys are frame-major: frame f of the sequence, bone b -> record (first + f) * nb + b
    if (sq['first'] + sq['frames']) * nb > kcnt:
        raise ValueError('%s: ANIMKEYS has %d keys, need %d' % (path, kcnt, (sq['first'] + sq['frames']) * nb))
    keys = [struct.unpack_from('<7f', kd, (k0 + i) * ksz) for i in range(sq['frames'] * nb)]
    scales = None
    if 'SCALEKEYS' in C:
        ssz, scnt, sd = C['SCALEKEYS']
        if scnt >= (sq['first'] + sq['frames']) * nb:
            scales = [struct.unpack_from('<3f', sd, (k0 + i) * ssz) for i in range(sq['frames'] * nb)]
    return {'names': names, 'frames': sq['frames'], 'fps': sq['fps'], 'seq': sq['name'], 'keys': keys,
            'scales': scales, 'sequences': [s['name'] for s in seqs]}


def psa_pos_to_ue(p):
    return (p[0], -p[1], p[2])


def psa_rot_to_ue(q, is_root):
    qx, qy, qz, qw = q
    if is_root:
        qx, qy, qz = -qx, -qy, -qz
    return (qx, -qy, qz, qw)


def psa_to_anim(P, name, path='', unit=1.0):
    """PSA (read_psa) -> anim dict, every bone keyed every frame, UE space"""
    nb = len(P['names'])
    tracks = []
    for b, n in enumerate(P['names']):
        t = {'name': n, 'pos': [], 'rot': [], 'scl': []}
        for f in range(P['frames']):
            k = P['keys'][f * nb + b]
            t['pos'].append((f, psa_pos_to_ue([v * unit for v in k[0:3]])))
            t['rot'].append((f, psa_rot_to_ue(k[3:7], b == 0)))
            t['scl'].append((f, tuple(P['scales'][f * nb + b]) if P['scales'] else (1.0, 1.0, 1.0)))
        tracks.append(t)
    return new_anim(name, P['frames'], P['fps'], tracks, path)


# ----------------------------------------------------------------------------- skeletons
# A skeleton is a dict: names, parents (index, -1 for the root), rot, pos (bone-local rest, UE space), modes
# (TranslationRetargetingMode per bone, lower-case name -> 'Skeleton' / 'Animation' / 'AnimationScaled' / ...).


def _skel_from_bones(bones):
    return {'names': [b[0] for b in bones], 'parents': [b[1] for b in bones],
            'pos': [tuple(b[2]) for b in bones], 'rot': [tuple(b[3]) for b in bones], 'modes': {}}


def read_skeleton_json(path):
    """FModel / CUE4Parse property JSON of a Skeleton (or SkeletalMesh) asset"""
    d = json.load(open(path, encoding='utf-8-sig'))
    objs = d if isinstance(d, list) else [d]
    for o in objs:
        rs = o.get('ReferenceSkeleton') or o.get('Properties', {}).get('ReferenceSkeleton') \
            or o.get('RefSkeleton')
        if not rs:
            continue
        info = rs['FinalRefBoneInfo']
        pose = rs['FinalRefBonePose']
        S = {'names': [b['Name'] for b in info], 'parents': [b['ParentIndex'] for b in info],
             'rot': [(p['Rotation']['X'], p['Rotation']['Y'], p['Rotation']['Z'], p['Rotation']['W']) for p in pose],
             'pos': [(p['Translation']['X'], p['Translation']['Y'], p['Translation']['Z']) for p in pose], 'modes': {}}
        tree = o.get('Properties', {}).get('BoneTree') or o.get('BoneTree')
        if tree and len(tree) == len(info):
            S['modes'] = {b['Name'].lower(): (t.get('TranslationRetargetingMode', '').split('::')[-1] or 'Animation')
                          for b, t in zip(info, tree)}
        return S
    raise ValueError('%s: no ReferenceSkeleton found' % path)


def read_skeleton(path):
    """skeleton from a property JSON (.json), a UEFormat mesh (.uemodel) or a PSA's first frame (.psa).
    A PSA has no hierarchy: its parents are None, so use it only for bone lengths."""
    if path.endswith('.json'):
        return read_skeleton_json(path)
    if path.endswith('.uemodel'):
        return _skel_from_bones(read_uemodel_bones(path))
    if path.endswith('.psa'):
        P = read_psa(path)
        nb = len(P['names'])
        return {'names': P['names'], 'parents': [None] * nb, 'modes': {},
                'pos': [psa_pos_to_ue(P['keys'][b][0:3]) for b in range(nb)],
                'rot': [psa_rot_to_ue(P['keys'][b][3:7], b == 0) for b in range(nb)]}
    raise SystemExit('%s: use a skeleton .json, a .uemodel or a .psa' % path)


def world_rot(parents, local):
    """bone-local rotations -> component-space rotations (parents come before children)"""
    w = [None] * len(parents)
    for i, p in enumerate(parents):
        w[i] = tuple(local[i]) if p < 0 else qnorm(qmul(w[p], local[i]))
    return w


def subtree(names, parents, top):
    """indices of `top` and every bone below it"""
    low = [n.lower() for n in names]
    if top.lower() not in low:
        return set()
    t = low.index(top.lower())
    out = set()
    for k in range(len(names)):
        j = k
        while j >= 0 and j != t:
            j = parents[j]
        if j == t:
            out.add(k)
    return out


# ----------------------------------------------------------------------------- info


def _info(path):
    if path.endswith('.ueanim'):
        a = read_ueanim(path)
        print('ueanim %s  path %r  frames %d  fps %.3f  tracks %d  curves %d  extra %s' % (
            a['name'], a['path'], a['frames'], a['fps'], len(a['tracks']), len(a['curves']), [n for n, _ in a['extra']]))
        scaled = [t['name'] for t in a['tracks'] if any(max(abs(c - 1) for c in v) > 1e-4 for _, v in t['scl'])]
        print('tracks with scale != 1: %d' % len(scaled))
        for w in check_anim(a)[:20]:
            print('warning:', w)
    elif path.endswith('.psa'):
        P = read_psa(path)
        print('psa bones %d  sequences %s  first: %r frames %d fps %.3f  scale keys %s' % (
            len(P['names']), P['sequences'], P['seq'], P['frames'], P['fps'], 'yes' if P['scales'] else 'no'))
    else:
        S = read_skeleton(path)
        print('skeleton bones %d  root %r  retarget modes %s' % (
            len(S['names']), S['names'][0], sorted(set(S['modes'].values())) or 'not in file'))


if __name__ == '__main__':
    if len(sys.argv) != 3 or sys.argv[1] != 'info' or sys.argv[2] in ('-h', '--help'):
        print(__doc__.strip())
        sys.exit(0 if len(sys.argv) > 1 and sys.argv[-1] in ('-h', '--help') else 1)
    _info(sys.argv[2])
