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
import traceback

import unreal

MAN = json.load(open(os.environ['AJDEV_MANIFEST']))
RES = os.environ['AJDEV_RESULT']
SKEL = MAN['skeleton']
out = []


def log(s):
    out.append(s)
    with open(RES, 'w') as f:
        f.write('\n'.join(out) + '\n')


tools = unreal.AssetToolsHelpers.get_asset_tools()
EAL = unreal.EditorAssetLibrary


def exists(path):
    return EAL.does_asset_exist(path)


def import_file(f, dest, name):
    t = unreal.AssetImportTask()
    t.filename = f
    t.destination_path = dest
    t.destination_name = name
    t.automated = True
    t.save = True
    t.replace_existing = True
    tools.import_asset_tasks([t])
    return unreal.load_asset('%s/%s.%s' % (dest, name, name))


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


TAG = 'AJDevPlaceholder'


def mark(a):
    # tag stand-ins so a later import (or a copied project) still knows they are not real game assets
    EAL.set_metadata_tag(a, TAG, '1')
    EAL.save_loaded_asset(a, only_if_is_dirty=False)


def is_marked(path):
    a = unreal.load_asset(path)
    return bool(a) and EAL.get_metadata_tag(a, TAG) == '1'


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
        if exists(mp) and is_marked(mp):
            log('placeholder %s' % mp)   # a re-import of the game's mesh: never ship it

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
    # read last: importing a mesh can add bones to the shared skeleton, and that gives it a new GUID
    g = unreal.MontageBuilder.get_skeleton_guid(SKEL) if hasattr(unreal.MontageBuilder, 'get_skeleton_guid') else ''
    if g:
        log('skeleton_guid %s' % g)
except BaseException:
    log('FAIL ' + traceback.format_exc()[-1500:])
log('DONE')
