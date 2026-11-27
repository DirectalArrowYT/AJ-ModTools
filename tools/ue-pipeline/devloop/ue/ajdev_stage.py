"""UE 5.4 editor Python, run by `ajdev.py stage`: rebuild a game stage as an editor level for previews.

Reads AJDEV_MANIFEST (written by `ajdev.py stage`) and writes AJDEV_RESULT, one line per item, then DONE:
  mesh PATH | level PATH N | placeholder PATH | FAIL ...
Meshes, textures and preview materials go to the game's paths, tagged as placeholders (never shipped). The level
itself goes to /Game/AJDev/Stages/<stage>, never a game path: it is a look-alike to preview moves in, not the
game's level (no gameplay actors, blueprints, decals or post process).
"""
import json
import os
import sys
import traceback

import unreal

sys.path.insert(0, os.environ.get('AJDEV_UE_DIR') or os.path.dirname(os.path.abspath(__file__)))
from ajdev_ue import EAL, exists, import_file, mark, is_marked, preview_mics  # noqa: E402

MAN = json.load(open(os.environ['AJDEV_MANIFEST']))
RES = os.environ['AJDEV_RESULT']
os.environ.pop('UEF_SKELETON', None)   # stage meshes are static meshes
out = []


def log(s):
    out.append(s)
    with open(RES, 'w') as f:
        f.write('\n'.join(out) + '\n')


def xform(loc, quat, scale=(1, 1, 1)):
    q = unreal.Quat(quat[0], quat[1], quat[2], quat[3])
    return unreal.Transform(unreal.Vector(*loc), q.rotator(), unreal.Vector(*scale))


try:
    res, mics = preview_mics(MAN)
    for l in res:
        log(l)

    meshes = {}
    for m in MAN['meshes']:
        p = m['path']
        d, n = p.rsplit('/', 1)
        if exists(p) and not is_marked(p):
            meshes[p] = unreal.load_asset(p)   # a real mesh of yours: use it as it is
            continue
        sm = unreal.load_asset(p) if exists(p) else import_file(m['file'], d, n)
        if not isinstance(sm, unreal.StaticMesh):
            log('FAIL mesh %s (see editor log)' % p)
            continue
        names = m.get('slot_names') or []
        by_name = {(names[i] or '').lower(): s for i, s in enumerate(m.get('slots') or []) if i < len(names)}
        for i, s in enumerate(sm.get_editor_property('static_materials')):
            sn = str(s.get_editor_property('material_slot_name')).lower()
            mp = by_name.get(sn) or (m['slots'][i] if i < len(m.get('slots') or []) else None)
            if mp in mics:
                sm.set_material(i, mics[mp])
        mark(sm)
        meshes[p] = sm
        log('mesh %s' % p)
        log('placeholder %s' % p)

    les = unreal.get_editor_subsystem(unreal.LevelEditorSubsystem)
    eas = unreal.get_editor_subsystem(unreal.EditorActorSubsystem)
    level = MAN['level']
    if exists(level):
        EAL.delete_asset(level)
    les.new_level(level)
    n = 0
    for pl in MAN['placements']:
        sm = meshes.get(pl['mesh'])
        if not sm:
            continue
        a = eas.spawn_actor_from_class(unreal.StaticMeshActor, unreal.Vector(*pl['loc']))
        a.set_actor_label('%s.%s' % (pl['owner'], pl['name']) if pl.get('owner') else pl['name'])
        a.set_actor_transform(xform(pl['loc'], pl['quat'], pl['scale']), False, False)
        if pl.get('folder'):
            a.set_folder_path(pl['folder'])
        c = a.static_mesh_component
        c.set_static_mesh(sm)
        for i, o in enumerate(pl.get('materials') or []):
            if o and o in mics:
                c.set_material(i, mics[o])
        if pl.get('hidden'):
            a.set_actor_hidden_in_game(True)
            a.set_is_temporarily_hidden_in_editor(True)
        n += 1
    nl = 0
    for l in MAN.get('lights', []):
        cls = {'SpotLightComponent': unreal.SpotLight, 'PointLightComponent': unreal.PointLight,
               'DirectionalLightComponent': unreal.DirectionalLight, 'RectLightComponent': unreal.RectLight}.get(l['type'])
        if not cls or (l.get('intensity') is not None and l['intensity'] <= 0):
            continue
        a = eas.spawn_actor_from_class(cls, unreal.Vector(*l['loc']))
        a.set_actor_label('L.' + (l.get('owner') or l['name']))
        a.set_actor_transform(xform(l['loc'], l['quat']), False, False)
        a.set_folder_path('Lights')
        c = a.get_component_by_class(unreal.LightComponent)
        c.set_mobility(unreal.ComponentMobility.MOVABLE)   # no light build for a preview level
        if l.get('intensity') is not None:
            c.set_intensity(l['intensity'])
        if l.get('color'):
            co = l['color']
            c.set_light_color(unreal.LinearColor(co['R'] / 255.0, co['G'] / 255.0, co['B'] / 255.0, 1), True)
        if l.get('radius') and hasattr(c, 'set_attenuation_radius'):
            c.set_attenuation_radius(l['radius'])
        nl += 1
    # the game lights most stages from a sky/weather blueprint that isn't rebuilt here: add what is missing of a
    # plain sun, sky light and atmosphere. Lighting is dynamic only (no light build needed for a preview).
    ws = unreal.EditorLevelLibrary.get_editor_world().get_world_settings()
    ws.set_editor_property('force_no_precomputed_lighting', True)
    types = {l['type'] for l in MAN.get('lights', [])}
    sun = None
    if 'DirectionalLightComponent' not in types:
        sun = eas.spawn_actor_from_class(unreal.DirectionalLight, unreal.Vector(0, 0, 1000))
        sun.set_actor_label('AJDev_PreviewSun')
        sun.set_actor_rotation(unreal.Rotator(roll=0, pitch=-50, yaw=30), False)
        sun.set_folder_path('AJDevPreview')
        sun.get_component_by_class(unreal.LightComponent).set_mobility(unreal.ComponentMobility.MOVABLE)
    for x in eas.get_all_level_actors():
        if isinstance(x, unreal.DirectionalLight):
            x.get_component_by_class(unreal.DirectionalLightComponent).set_editor_property('atmosphere_sun_light', True)
    sky = eas.spawn_actor_from_class(unreal.SkyLight, unreal.Vector(0, 0, 1200))
    sky.set_actor_label('AJDev_PreviewSky')
    sky.set_folder_path('AJDevPreview')
    sc = sky.get_component_by_class(unreal.SkyLightComponent)
    sc.set_mobility(unreal.ComponentMobility.MOVABLE)
    sc.set_editor_property('real_time_capture', True)
    sc.set_editor_property('lower_hemisphere_is_black', False)
    atm = eas.spawn_actor_from_class(unreal.SkyAtmosphere, unreal.Vector(0, 0, 0))
    atm.set_actor_label('AJDev_PreviewAtmosphere')
    atm.set_folder_path('AJDevPreview')
    les.save_current_level()
    log('level %s %d placements, %d lights' % (level, n, nl))
except BaseException:
    log('FAIL ' + traceback.format_exc()[-1500:])
log('DONE')
