"""UE 5.4 editor script: build one new costume group for an AJ fighter (one body mesh + every colour's materials).

Run headless (see ../ue_run.sh):
  UnrealEditor-Cmd HeroGame.uproject -run=pythonscript -script=ue_build_costume.py -unattended -nullrhi -nosplash -stdout

Environment:
  COST_SPEC     costume spec JSON (see ../examples/costume_spec.example.json)        required
  COST_SRC      export root that holds HeroGame/Content/... (material JSON + texture PNG)  required
  COST_MESH     the body .uemodel, slots already named as in the spec (../uemodel_sections.py)  required
  COST_LOG      short log file (default: <COST_SRC>/costume_build.log)
  UEF_SKELETON  /Game path of AJ's shared skeleton. Needs the patched UEFormat importer (see the README).

What it makes, for character PL, group G and colours 01..NN:
  /Game/Character/Player/<PL>/Model/<PL>_<G>00/Mesh/SK_pl<nn>_<G>00          the mesh (AJ loads one mesh per group)
  /Game/Character/Player/<PL>/Model/<PL>_<G><CC>/Mat/MII_<PL><G><CC>_<base>  (+ _OLM) for every _CV slot

AJ picks a colour's material by the slot name. Slot MII_<PL><G>00_<base>_CV in colour CC loads
<PL>_<G><CC>/Mat/MII_<PL><G><CC>_<base>, so every colour folder needs the full set.
Slots with "aj" in the spec keep a material AJ already ships (a stand-in is made at that path).
Parents, physics and shadow assets and the post-process anim BP are stand-ins too. Pack only the group's folders.
"""
import json
import os
import sys
import traceback

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import unreal  # noqa: E402
import ajue_common as C  # noqa: E402

E = os.environ
SPEC_PATH = E['COST_SPEC']
SRC = E['COST_SRC'].rstrip('/')
CONTENT = SRC + '/HeroGame/Content'
log = C.Log(E.get('COST_LOG') or SRC + '/costume_build.log')

DEFAULT_SHADOW = '/Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Shadow'
DEFAULT_POST_ABP = '/Game/Character/Player/Pl00/Blueprint/ABP_Pl00_Ex'
DEFAULT_PARENT = 'HeroGame/Content/Character/Player/Common/Mat/Material_Instances/MI_pl_Default.0'


def main():
    spec = json.load(open(SPEC_PATH))
    pl = spec['char']                       # 'Pl01'
    nn = pl[2:].lower()                     # '01'
    grp = int(spec['group'])                # 3
    colours = int(spec['colours'])          # 10
    model = f'/Game/Character/Player/{pl}/Model'
    src_root = spec.get('src_root', f'Character/Player/{pl}/Model')   # where the spec's "src" paths start, under Content
    remap = spec.get('tex_remap', {})
    outline = spec.get('outline_suffix', '_OLM')
    sections = spec['sections']

    # 1. materials for every colour
    cv = [x for x in sections if 'src' in x]
    for x in cv:
        if not x['slot'].endswith('_CV'):
            raise ValueError('a slot with "src" must end in _CV: ' + x['slot'])
    for c in range(1, colours + 1):
        cc = f'{c:02d}'
        folder = f'{model}/{pl}_{grp}{cc}'
        made = 0
        for x in cv:
            base = x['slot'].split('_', 2)[2][:-3]      # MII_Pl01300_body_CV -> body
            for ol in ('', outline):
                jf = f'{CONTENT}/{src_root}/' + x['src'].format(CC=cc) + ol + '.json'
                if ol and not os.path.exists(jf):
                    log('  no outline json', jf)
                    continue
                props, _ = C.read_material_json(jf, DEFAULT_PARENT)
                C.build_mic(props, f'{folder}/Mat/MII_{pl}{grp}{cc}_{base}{ol}', CONTENT, remap, log,
                            unreal.TextureGroup.TEXTUREGROUP_CHARACTER)
                made += 1
        log('colour', cc, folder, 'mics', made)

    # 2. the group mesh
    g0 = f'{grp}00'
    mdir = f'{model}/{pl}_{g0}/Mesh'
    mname = f'SK_pl{nn}_{g0}'
    dest = f'{mdir}/{mname}'
    if C.eal.does_asset_exist(dest):
        C.eal.delete_asset(dest)
    r = C.import_file(E['COST_MESH'], mdir, mname)
    sk = unreal.load_asset(dest)
    if not isinstance(sk, unreal.SkeletalMesh):
        raise RuntimeError(f'mesh import failed {r}')
    aj = {x['slot']: x['aj'] for x in sections if 'aj' in x}
    known = {x['slot'] for x in sections}
    mats = []
    for s in sk.get_editor_property('materials'):
        slot = str(s.material_slot_name)
        if slot not in known:
            log('  slot not in spec', slot)
        # _CV slots stay empty: AJ fills them per colour. "aj" slots point at AJ's own material.
        mi = C.standin(aj[slot], unreal.MaterialInstanceConstant, unreal.MaterialInstanceConstantFactoryNew()) if slot in aj else None
        mats.append(unreal.SkeletalMaterial(material_interface=mi, material_slot_name=slot))
    sk.set_editor_property('materials', mats)
    sk.set_editor_property('physics_asset', C.standin(spec['physics'], unreal.PhysicsAsset))
    sk.set_editor_property('shadow_physics_asset', C.standin(spec.get('shadow_physics', DEFAULT_SHADOW), unreal.PhysicsAsset))
    abp = spec.get('post_process_anim_bp', DEFAULT_POST_ABP)
    if abp:
        sk.set_editor_property('post_process_anim_blueprint', C.standin_anim_bp(abp, sk.get_editor_property('skeleton')))
    C.eal.save_loaded_asset(sk)
    log('mesh', dest, 'skeleton', sk.get_editor_property('skeleton').get_path_name(),
        'slots', [str(s.material_slot_name) for s in sk.get_editor_property('materials')])
    unreal.EditorLoadingAndSavingUtils.save_dirty_packages(True, True)


try:
    main()
except Exception:
    log('FAIL', traceback.format_exc()[-2000:])
log('DONE')
