"""UE 5.4 editor script: build accessory meshes for AJ, and optionally give skeletal ones a physics asset (sway).

Run headless (see ../ue_run.sh):
  UnrealEditor-Cmd HeroGame.uproject -run=pythonscript -script=ue_build_accessory.py -unattended -nullrhi -nosplash -stdout

Environment:
  ACC_SRC       export root that holds HeroGame/Content/Character/Accessory/<id>/Model/...   required for "build"
  ACC_IDS       comma list of accessory folders, e.g. Ac0101,Ac0202                          required
  ACC_STEPS     comma list: build, phys (default: build)
  ACC_SKEL      1 = also build skeletal (SK_) accessories. Default 0: they are skipped.
  ACC_PHYS_RM   1 = the "phys" step removes the physics assets again instead of making them
  ACC_LOG       short log file (default: <ACC_SRC>/accessory_build.log, or ./accessory_build.log)
  UEF_SKELETON  leave it unset here: skeletal accessories come with their own skeleton.

Expected export layout (one folder per colour variant VV; _00 holds the mesh; optional l/r halves):
  <id>/Model/<id>_00[l|r]/Mesh/SM_*.uemodel  or  SK_*.uemodel
  <id>/Model/<id>_VV[l|r]/Mat/MII_*.json     material JSON per variant (_OLM files are skipped)
  <id>/Model/<id>_VV[l|r]/Tex/T_*.png        textures the material JSON points at

"build" makes, per variant VV (01..):
  /Game/Character/Accessory/<id>/Model/<id>_VV/Mesh/SM_acNNNN_VV   the _00 mesh with that variant's materials
  plus SM_acNNNN_00 (with the 01 materials) at the _00 path.
  Material slots get the variant's MIIs in sorted file-name order. That matched AJ's own accessory meshes.
  A right half with no Mat folder uses the left half's materials of the same variant.
  Parents (MI_pl_Default and friends) are stand-ins; AJ ships the real ones. Pack only Character/Accessory/<id>.

"phys" makes a physics asset (default bodies + constraints) next to every skeletal mesh of the listed ids
and sets it on the mesh. Only useful if your runtime code simulates the bodies (see research/accessories.md).
It only helps when the generated asset has a body on the root bone with the hanging parts constrained to it.
"""
import glob
import os
import sys
import traceback

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import unreal  # noqa: E402
import ajue_common as C  # noqa: E402

E = os.environ
SRC = E.get('ACC_SRC', '').rstrip('/')
CONTENT = SRC + '/HeroGame/Content'
IDS = [x for x in E.get('ACC_IDS', '').split(',') if x]
STEPS = set(E.get('ACC_STEPS', 'build').split(','))
SKEL = E.get('ACC_SKEL') == '1'
log = C.Log(E.get('ACC_LOG') or (SRC or '.') + '/accessory_build.log')

# FModel's material-data JSON has no parent; the common opaque parent is assumed for it.
DEFAULT_PARENT = 'HeroGame/Content/Character/Player/Common/Mat/Material_Instances/MI_pl_Default.0'


def mic(jf):
    props, own = C.read_material_json(jf, DEFAULT_PARENT)
    if own is None:   # material-data JSON (or no Package): use the file's path under the export root
        own = C.gpath('HeroGame/' + jf.split('/HeroGame/', 1)[1].rsplit('.json', 1)[0] + '.0')
    return C.build_mic(props, own, CONTENT, None, log)


def variant_mats(folder):
    files = sorted(glob.glob(folder + '/Mat/M[Il][Il]_*.json'), key=lambda s: os.path.basename(s).lower())
    return [mic(f) for f in files if not f.endswith('_OLM.json')]


def static_mesh(src, dest, mats):
    d, n = dest.rsplit('/', 1)
    if C.eal.does_asset_exist(dest):
        C.eal.delete_asset(dest)
    r = C.import_file(src, d, n)
    sm = unreal.load_asset(dest)
    if not isinstance(sm, unreal.StaticMesh):
        log('  FAILED mesh', dest, r)
        return
    slots = sm.get_editor_property('static_materials')
    for i in range(min(len(slots), len(mats))):
        sm.set_material(i, mats[i])
    if len(slots) != len(mats):
        log('  slot count', n, len(slots), 'mats', len(mats))
    bs = sm.get_editor_property('body_setup')
    if bs:
        bs.set_editor_property('collision_trace_flag', unreal.CollisionTraceFlag.CTF_USE_SIMPLE_AS_COMPLEX)
    C.eal.save_loaded_asset(sm)
    log('  mesh', dest, len(slots), 'slots')


def skeletal_mesh(src, dest, mats):
    """UEFormat makes the mesh, its own skeleton and a physics asset next to it."""
    d, n = dest.rsplit('/', 1)
    if C.eal.does_asset_exist(dest):
        C.eal.delete_asset(dest)
    r = C.import_file(src, d, n)
    sk = unreal.load_asset(dest)
    if not isinstance(sk, unreal.SkeletalMesh):
        log('  FAILED skmesh', dest, r)
        return
    sms = list(sk.get_editor_property('materials'))
    for i, m in enumerate(sms):
        if i < len(mats):
            m.set_editor_property('material_interface', mats[i])
    sk.set_editor_property('materials', sms)
    if len(sms) != len(mats):
        log('  slot count', n, len(sms), 'mats', len(mats))
    C.eal.save_loaded_asset(sk)
    log('  skmesh', dest, len(sms), 'slots')


def build(acc):
    base = f'{CONTENT}/Character/Accessory/{acc}/Model'
    num = acc[2:]
    found = False
    for side in ('', 'l', 'r'):
        sm = glob.glob(f'{base}/{acc}_00{side}/Mesh/SM_*.uemodel')
        sk = [f for f in glob.glob(f'{base}/{acc}_00{side}/Mesh/SK_*.uemodel') if not f.endswith('_Skeleton.uemodel')]
        if not sm and not sk:
            continue
        found = True
        kind = 'SM' if sm else 'SK'
        src = (sm or sk)[0]
        if kind == 'SK' and not SKEL:
            log(acc + side, 'skeletal - skipped (set ACC_SKEL=1 to build)')
            continue
        make = static_mesh if kind == 'SM' else skeletal_mesh
        for vd in sorted(glob.glob(f'{base}/{acc}_[0-9][0-9]{side}')):
            vv = os.path.basename(vd)[len(acc) + 1:][:2]
            if vv == '00':
                continue
            mats = variant_mats(vd)
            if not mats and side == 'r':
                mats = variant_mats(f'{base}/{acc}_{vv}l')
            log(acc + side, vv, 'mics', len(mats))
            make(src, f'/Game/Character/Accessory/{acc}/Model/{acc}_{vv}{side}/Mesh/{kind}_ac{num}_{vv}{side}', mats)
            if vv == '01':
                make(src, f'/Game/Character/Accessory/{acc}/Model/{acc}_00{side}/Mesh/{kind}_ac{num}_00{side}', mats)
    if not found:
        log(acc, 'no _00 mesh - skipped')


def phys(acc, remove):
    unreal.SystemLibrary.execute_console_command(None, 'module load SkeletalMeshEditor')   # not loaded in a commandlet
    sub = unreal.get_editor_subsystem(unreal.SkeletalMeshEditorSubsystem)
    for p in C.eal.list_assets(f'/Game/Character/Accessory/{acc}/Model', recursive=True):
        p = p.split('.')[0]
        if p.endswith('_PhysicsAsset'):
            continue
        sk = unreal.load_asset(p)
        if not isinstance(sk, unreal.SkeletalMesh):
            continue
        if remove:
            if sk.get_editor_property('physics_asset'):
                sk.set_editor_property('physics_asset', None)
                C.eal.save_loaded_asset(sk)
                log('phys removed', p, C.eal.delete_asset(p + '_PhysicsAsset'))
            continue
        pa = sub.create_physics_asset(sk)   # default bodies + constraints, saved next to the mesh
        if not pa:
            log('phys FAIL', p)
            continue
        sk.set_editor_property('physics_asset', pa)
        C.eal.save_loaded_asset(sk)
        C.eal.save_loaded_asset(pa)
        log('phys OK', p)


if not IDS:
    log('FAIL', 'set ACC_IDS')
for acc in IDS:
    try:
        if 'build' in STEPS:
            if not SRC:
                raise RuntimeError('set ACC_SRC')
            build(acc)
        if 'phys' in STEPS:
            phys(acc, E.get('ACC_PHYS_RM') == '1')
    except Exception:
        log(acc, 'ERROR', traceback.format_exc()[-2000:])
log('DONE')
