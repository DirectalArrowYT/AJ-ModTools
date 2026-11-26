"""UE 5.4 editor Python: add an effect notify to a montage (the scripted version of doing it in the montage editor).

  AJDEV_MONTAGE  /Game/.../AM_sa000_AttackUnique1_0
  AJDEV_EFFECT   /Game/Effect/.../P_something (Cascade, for AN_PlayEffect) or a Niagara system (AN_PlayEffect_Niagara)
  AJDEV_TIME     seconds into the montage (default 0.2)
  AJDEV_CLASS    notify class (default AN_PlayEffect)
  AJDEV_SOCKET   bone or socket to attach to (optional)
  AJDEV_SCALE    uniform scale (default 1)
  AJDEV_RESULT   result file (one line, then DONE)

Run with ajdev.py script add_effect_notify.py, or paste into the editor's Python console after setting the values.
"""
import os
import traceback

import unreal

RES = os.environ.get('AJDEV_RESULT', 'add_effect_notify.txt')


def done(s):
    with open(RES, 'w') as f:
        f.write(s + '\nDONE\n')


try:
    mon = unreal.load_asset(os.environ['AJDEV_MONTAGE'])
    fx = unreal.load_asset(os.environ['AJDEV_EFFECT'])
    t = float(os.environ.get('AJDEV_TIME', '0.2'))
    cls_name = os.environ.get('AJDEV_CLASS', 'AN_PlayEffect')
    cls = getattr(unreal, cls_name, None)
    if not mon or not fx or not cls:
        raise SystemExit('cannot load montage %s / effect %s / class %s' % (mon, fx, cls_name))
    lib = unreal.AnimationLibrary
    track = 'AJDev'
    if track not in [str(n) for n in lib.get_animation_notify_track_names(mon)]:
        lib.add_animation_notify_track(mon, track)
    n = lib.add_animation_notify_event(mon, track, t, cls)
    # game classes: PSTemplate / NiagaraTemplate; stock AnimNotify_PlayParticleEffect / _PlayNiagaraEffect: PSTemplate / Template
    for field in ('ps_template', 'niagara_template', 'template'):
        try:
            n.set_editor_property(field, fx)
            break
        except Exception:
            continue
    else:
        raise SystemExit('%s has no effect template property' % cls_name)
    s = float(os.environ.get('AJDEV_SCALE', '1'))
    for k, v in (('relative_scale3d', unreal.Vector(s, s, s)), ('scale', unreal.Vector(s, s, s)), ('attached', True)):
        try:
            n.set_editor_property(k, v)
        except Exception:
            pass
    if os.environ.get('AJDEV_SOCKET'):
        n.set_editor_property('socket_name', os.environ['AJDEV_SOCKET'])
    unreal.EditorAssetLibrary.save_loaded_asset(mon, only_if_is_dirty=False)
    done('ok %s %s at %.3fs -> %s' % (mon.get_path_name(), cls_name, t, fx.get_path_name()))
except BaseException:
    done('FAIL ' + traceback.format_exc()[-1500:])
