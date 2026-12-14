"""UE 5.4 editor Python, run by `ajdev.py import`: bring one fighter's moves into the dev project.

Reads AJDEV_MANIFEST (written by `ajdev.py fetch`) and writes AJDEV_RESULT, one line per item, then DONE:
  mesh PATH | anim PATH | montage PATH ... | placeholder PATH | lossy PATH N | FAIL ... | missing ...
Needs the patched UEFormat plugin (UEF_SKELETON) and the AJDevTools module (MontageBuilder).

Order: fighter mesh -> clips (+ their own notifies) -> stand-ins for any other asset the montages point at
(effects, curves...) -> montages. Stand-ins are empty assets at the game's path so references resolve; they are
listed as `placeholder` and `ajdev.py ship` refuses to pack them.
"""
import json
import os
import sys
import traceback

import unreal

sys.path.insert(0, os.environ.get('AJDEV_UE_DIR') or os.path.dirname(os.path.abspath(__file__)))
from ajdev_ue import tools, EAL, exists, import_file, mark, is_marked, preview_mics  # noqa: E402
import ajdev_skeleton_sync  # noqa: E402

MAN = json.load(open(os.environ['AJDEV_MANIFEST']))
RES = os.environ['AJDEV_RESULT']
SKEL = MAN['skeleton']
out = []


def log(s):
    out.append(s)
    with open(RES, 'w') as f:
        f.write('\n'.join(out) + '\n')


# stand-in factories by class name; anything else is reported as `missing` (the notify that uses it is dropped)
FACTORIES = {
    'ParticleSystem': lambda: unreal.ParticleSystemFactoryNew(),
    'CurveFloat': lambda: unreal.CurveFloatFactory(),
    'CurveVector': lambda: unreal.CurveVectorFactory(),
    'CurveLinearColor': lambda: unreal.CurveLinearColorFactory(),
}
for _k, _n in (('NiagaraSystem', 'NiagaraSystemFactoryNew'), ('SoundWave', None)):
    if _n and hasattr(unreal, _n):
        FACTORIES[_k] = (lambda n=_n: getattr(unreal, n)())


def stand_in(cls, path):
    if exists(path):
        return 'made' if is_marked(path) else 'have'
    mk = FACTORIES.get(cls)
    if not mk:
        return None
    d, n = path.rsplit('/', 1)
    a = tools.create_asset(n, d, None, mk())
    if not a:
        return None
    mark(a)
    return 'made'


def apply_look(look, mesh_path):
    """the look's preview materials (see ajdev_ue.preview_mics), set on the mesh's slots"""
    res, mics = preview_mics(look)
    mesh = unreal.load_asset(mesh_path) if exists(mesh_path) else None
    if not mesh:
        return res + ['look: no mesh at %s' % mesh_path]
    mats = list(mesh.get_editor_property('materials'))
    slots, names = look.get('slots', []), look.get('slot_names', [])
    by_name = {}
    for i, p in enumerate(slots):
        for k in (names[i] if i < len(names) else '', p.rsplit('/', 1)[-1]):
            if k:
                by_name[k.lower()] = p
    done = 0
    for i, sm_ in enumerate(mats):
        nm = str(sm_.get_editor_property('material_slot_name')).lower()
        p = by_name.get(nm) or (slots[i] if len(mats) == len(slots) else None)
        if p in mics:
            sm_.set_editor_property('material_interface', mics[p])
            done += 1
    mesh.set_editor_property('materials', mats)
    EAL.save_loaded_asset(mesh, only_if_is_dirty=False)
    res.append('look %s: %d of %d slots textured' % (mesh_path, done, len(mats)))
    return res


try:
    sm = MAN.get('skeleton_mesh')
    if not exists(SKEL) and sm:
        # fresh project: import the base body without UEF_SKELETON, so UEFormat makes <mesh>_Skeleton at the game path
        keep = os.environ.pop('UEF_SKELETON', None)
        a = import_file(sm['file'], sm['dest'], sm['name'])
        if keep:
            os.environ['UEF_SKELETON'] = keep
        if a:
            mark(a)
        if exists(SKEL):
            mark(unreal.load_asset(SKEL))
            log('skeleton %s (new; from %s)' % (SKEL, sm['name']))
        else:
            log('FAIL skeleton %s was not created by importing %s' % (SKEL, sm['name']))
    if not exists(SKEL):
        raise SystemExit('no skeleton at %s' % SKEL)
    # before every import (meshes and clips): the UEFormat importer drops tracks on bones the stand-in lacks
    if not ajdev_skeleton_sync.sync(SKEL, log):
        raise SystemExit('stand-in skeleton is not vanilla + registry')
    for p in (SKEL, '%s/%s' % (sm['dest'], sm['name']) if sm else None):
        if p and exists(p) and is_marked(p):
            log('placeholder %s' % p)
    m = MAN.get('mesh')
    if m:
        mp = '%s/%s' % (m['dest'], m['name'])
        if not exists(mp):
            a = import_file(m['file'], m['dest'], m['name'])
            log('mesh %s' % mp if a else 'FAIL mesh %s (see editor log)' % m['name'])
            if a:
                mark(a)
            if not ajdev_skeleton_sync.after_import(SKEL, mp, log):
                raise SystemExit('the mesh added unregistered bones to the skeleton')
        if exists(mp) and is_marked(mp):
            log('placeholder %s' % mp)   # a re-import of the game's mesh: never ship it

    look_only = os.environ.get('AJDEV_LOOK_ONLY') == '1'
    if MAN.get('look') and m:
        for l in apply_look(MAN['look'], '%s/%s' % (m['dest'], m['name'])):
            log(l)
    # the fighter's anims and montages preview on its own mesh (the shared skeleton would pick any fighter's)
    preview = ['%s/%s' % (it['dest'], it['name']) for it in MAN['anims']] + \
              ['%s/%s' % (mo['dest'], mo['name']) for mo in MAN['montages']]
    if look_only:
        MAN['anims'], MAN['refs'], MAN['montages'] = [], [], []

    seqmap = {}
    for it in MAN['anims']:
        p = '%s/%s' % (it['dest'], it['name'])
        a = unreal.load_asset(p) if exists(p) else import_file(it['file'], it['dest'], it['name'])
        if not a:
            log('FAIL anim %s' % p)
            continue
        seqmap[it['name']] = '%s.%s' % (p, it['name'])
        if it.get('json'):
            r = unreal.MontageBuilder.add_sequence_notifies_from_json(it['json'], p, {})
            EAL.save_loaded_asset(a)
            log('anim %s %s' % (p, r.splitlines()[0] if r else ''))
        else:
            log('anim %s' % p)

    for r in MAN['refs']:
        s = stand_in(r['cls'], r['path'])
        if s == 'made':
            log('placeholder %s' % r['path'])
        elif s is None:
            log('missing %s %s (no stand-in; notifies using it are dropped)' % (r['cls'], r['path']))

    for mo in MAN['montages']:
        r = unreal.MontageBuilder.build_montage_from_json(mo['json'], mo['name'], mo['dest'], SKEL, seqmap, {})
        lines = r.splitlines()
        if not lines or lines[0].startswith('ERROR'):
            log('FAIL montage %s %s' % (mo['dest'], lines[0] if lines else ''))
            continue
        log('montage ' + lines[0][3:])
        skipped = [l for l in lines[1:] if 'no such field' in l or 'ERROR' in l]
        if skipped:
            log('lossy %s %d' % (mo['dest'], len(skipped)))
            for l in skipped:
                log('  ' + l.strip())
    unreal.EditorLoadingAndSavingUtils.save_dirty_packages(True, True)
    if m and exists('%s/%s' % (m['dest'], m['name'])) and hasattr(unreal.MontageBuilder, 'set_preview_mesh'):
        n = 0
        for p in preview:
            if exists(p):
                r = unreal.MontageBuilder.set_preview_mesh(p, '%s/%s' % (m['dest'], m['name']))
                if r:
                    log('preview mesh %s %s' % (p, r))
                else:
                    n += 1
        log('preview mesh %s on %d assets' % (m['name'], n))
    # read last: importing a mesh can add bones to the shared skeleton, and that gives it a new GUID
    g = unreal.MontageBuilder.get_skeleton_guid(SKEL) if hasattr(unreal.MontageBuilder, 'get_skeleton_guid') else ''
    if g:
        log('skeleton_guid %s' % g)
except BaseException:
    log('FAIL ' + traceback.format_exc()[-1500:])
log('DONE')
