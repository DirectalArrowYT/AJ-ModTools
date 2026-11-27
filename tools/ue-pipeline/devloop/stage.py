"""Flatten a cooked AJ level (CUE4Parse JSON of a .umap) into world-space mesh placements for the editor.

A stage level holds actors; most of the visible geometry sits in blueprint actors (BP_st809_gym_floor_C ...), whose
components are serialized in the level with a `Template` pointing at the blueprint's own component. A component's
property is read from the level first and from that template second. Transforms are chained through AttachParent.

    flatten(exports, load_pkg) -> {"meshes": [{name, mesh, materials, loc, quat, scale, hidden, owner, owner_class}],
                                   "lights": [...], "skipped": {...}}

mesh and material paths are /Game paths. `load_pkg('/Game/X/BP_y')` returns that package's exports (or None); the
caller fetches them. Instanced components (ISM/HISM) give one placement per instance.
"""
import math
import re

MESH_TYPES = ('StaticMeshComponent', 'InstancedStaticMeshComponent', 'HierarchicalInstancedStaticMeshComponent')
LIGHT_TYPES = ('PointLightComponent', 'SpotLightComponent', 'DirectionalLightComponent', 'RectLightComponent')
ID = ((0.0, 0.0, 0.0), (0.0, 0.0, 0.0, 1.0), (1.0, 1.0, 1.0))


def inner(objname):
    """"StaticMeshComponent'St809:PersistentLevel.Actor.Comp'" -> 'PersistentLevel.Actor.Comp'"""
    m = re.match(r"[^']*'(.*)'", objname or '')
    s = m.group(1) if m else (objname or '')
    return s.split(':')[-1]


def game_path(ref):
    """{"ObjectPath": "HeroGame/Content/Stage/X/SM_y.0"} or "/Game/Stage/X/SM_y.SM_y" -> "/Game/Stage/X/SM_y" """
    p = ref.get('ObjectPath') if isinstance(ref, dict) else ref
    if not p:
        return None
    p = re.sub(r'\.[^./]*$', '', p)
    if p.startswith('HeroGame/Content/'):
        p = '/Game/' + p[len('HeroGame/Content/'):]
    return p if p.startswith('/') else None


def q_from_rot(r):
    """UE FRotator (degrees) -> quaternion (x, y, z, w)"""
    p, y, ro = (math.radians(r.get('Pitch', 0)), math.radians(r.get('Yaw', 0)), math.radians(r.get('Roll', 0)))
    sp, cp = math.sin(p / 2), math.cos(p / 2)
    sy, cy = math.sin(y / 2), math.cos(y / 2)
    sr, cr = math.sin(ro / 2), math.cos(ro / 2)
    return (cr * sp * sy - sr * cp * cy, -cr * sp * cy - sr * cp * sy, cr * cp * sy - sr * sp * cy, cr * cp * cy + sr * sp * sy)


def qmul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz)


def qrot(q, v):
    x, y, z, w = q
    vx, vy, vz = v
    tx, ty, tz = 2 * (y * vz - z * vy), 2 * (z * vx - x * vz), 2 * (x * vy - y * vx)
    return (vx + w * tx + (y * tz - z * ty), vy + w * ty + (z * tx - x * tz), vz + w * tz + (x * ty - y * tx))


def compose(parent, child):
    """the child transform (relative to parent) in the parent's space, like UE's child * parent"""
    pl, pq, ps = parent
    cl, cq, cs = child
    r = qrot(pq, (cl[0] * ps[0], cl[1] * ps[1], cl[2] * ps[2]))
    return ((r[0] + pl[0], r[1] + pl[1], r[2] + pl[2]), qmul(pq, cq), (cs[0] * ps[0], cs[1] * ps[1], cs[2] * ps[2]))


def v3(d, dflt):
    return (d.get('X', dflt), d.get('Y', dflt), d.get('Z', dflt)) if d else (dflt, dflt, dflt)


def flatten(exports, load_pkg):
    by_inner = {}
    for x in exports:
        o = x.get('Outer')
        oin = inner(o['ObjectName']) if o else ''
        by_inner[(oin + '.' + x['Name']) if oin else x['Name']] = x

    tcache = {}

    def template_props(x):
        t = x.get('Template')
        if not t:
            return {}
        key = (t.get('ObjectPath'), t.get('ObjectName'))
        if key not in tcache:
            exps = load_pkg(game_path(t)) or []
            want = inner(t.get('ObjectName')).split('.')[-1]
            tcache[key] = next((e.get('Properties', {}) for e in exps if e.get('Name') == want), {})
        return tcache[key]

    def prop(x, k, default=None):
        p = x.get('Properties', {})
        return p[k] if k in p else template_props(x).get(k, default)

    def rel(x):
        return (v3(prop(x, 'RelativeLocation'), 0.0), q_from_rot(prop(x, 'RelativeRotation') or {}),
                v3(prop(x, 'RelativeScale3D'), 1.0))

    def world(x, depth=0):
        t = rel(x)
        ap = x.get('Properties', {}).get('AttachParent')
        par = by_inner.get(inner(ap['ObjectName'])) if ap else None
        return compose(world(par, depth + 1), t) if par is not None and depth < 32 else t

    def owner_of(x):
        o = x.get('Outer')
        return by_inner.get(inner(o['ObjectName'])) if o else None

    def hidden(x):
        if prop(x, 'bHiddenInGame') is True or prop(x, 'bVisible') is False:
            return True
        a = owner_of(x)
        return bool(a and a.get('Properties', {}).get('bHidden'))

    meshes, lights, skipped = [], [], {}
    for x in exports:
        t = x.get('Type', '')
        if t in MESH_TYPES:
            mesh = game_path(prop(x, 'StaticMesh') or {})
            if not mesh:
                skipped['no mesh'] = skipped.get('no mesh', 0) + 1
                continue
            own = owner_of(x)
            base = {'name': x['Name'], 'mesh': mesh, 'hidden': hidden(x),
                    'materials': [game_path(m) if m else None for m in (prop(x, 'OverrideMaterials') or [])],
                    'owner': own['Name'] if own else None, 'owner_class': own['Type'] if own else None}
            w = world(x)
            if t == 'StaticMeshComponent':
                meshes.append(dict(base, loc=w[0], quat=w[1], scale=w[2]))
            else:
                for i, inst in enumerate(x.get('PerInstanceSMData') or []):
                    td = inst['TransformData']
                    r = td['Rotation']
                    c = compose(w, (v3(td['Translation'], 0.0), (r['X'], r['Y'], r['Z'], r['W']), v3(td['Scale3D'], 1.0)))
                    meshes.append(dict(base, name='%s_%d' % (x['Name'], i), loc=c[0], quat=c[1], scale=c[2]))
        elif t in LIGHT_TYPES:
            w = world(x)
            lights.append({'name': x['Name'], 'type': t, 'loc': w[0], 'quat': w[1],
                           'intensity': prop(x, 'Intensity'), 'color': prop(x, 'LightColor'),
                           'radius': prop(x, 'AttenuationRadius'), 'owner': (owner_of(x) or {}).get('Name')})
    return {'meshes': meshes, 'lights': lights, 'skipped': skipped}


def sublevels(exports):
    """/Game paths of the streaming sublevels a persistent level names"""
    out = []
    for x in exports:
        if x.get('Type', '').startswith('LevelStreaming'):
            p = (x.get('Properties', {}).get('WorldAsset') or {}).get('AssetPathName')
            if p:
                out.append(p.split('.')[0])
    return out
