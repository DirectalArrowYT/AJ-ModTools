"""UE 5.4 editor Python: import .ueanim files as AnimSequences on AJ's skeleton (UEFormat plugin).

Run it with ue_build.sh import, or yourself:
  UnrealEditor-Cmd PROJECT.uproject -run=pythonscript -script=/path/import_anims.py -unattended -nullrhi -nosplash
with these environment variables:
  AJ_ANIM_MANIFEST  JSON list: [{"file": "/abs/clip.ueanim", "dest": "/Game/Character/Player/Pl01/Animation/cp",
                                 "name": "cp003_MyPose", "root_motion": false}, ...]
                    ("name" defaults to the file name, "root_motion" to false)
  AJ_ANIM_LOG       where to write the result log (one line per clip, then DONE)
  UEF_SKELETON      the skeleton asset path, e.g. /Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Skeleton
                    (read by a patched UEFormat importer; see README. Without the patch, import from the editor UI.)
"""
import json
import os
import traceback

import unreal

LOG = os.environ.get('AJ_ANIM_LOG', os.path.join(os.getcwd(), 'import_anims.log'))
out = []


def log(s):
    out.append(s)
    with open(LOG, 'w') as f:
        f.write('\n'.join(out) + '\n')


try:
    tools = unreal.AssetToolsHelpers.get_asset_tools()
    items = json.load(open(os.environ['AJ_ANIM_MANIFEST']))
    for it in items:
        f = it['file']
        d = it['dest'].rstrip('/')
        name = it.get('name') or os.path.splitext(os.path.basename(f))[0]
        t = unreal.AssetImportTask()
        t.filename = f
        t.destination_path = d
        t.destination_name = name
        t.automated = True
        t.save = True
        t.replace_existing = True
        tools.import_asset_tasks([t])
        a = unreal.load_asset('%s/%s.%s' % (d, name, name))
        if a:
            a.set_editor_property('enable_root_motion', bool(it.get('root_motion', False)))
            unreal.EditorAssetLibrary.save_loaded_asset(a)
            log('ok %s/%s %.3fs skeleton=%s' % (d, name, a.get_editor_property('sequence_length'),
                                                a.get_editor_property('skeleton').get_path_name()))
        else:
            log('FAIL %s/%s (not imported; check the editor log)' % (d, name))
    unreal.EditorLoadingAndSavingUtils.save_dirty_packages(True, True)
except Exception:
    log('FAIL ' + traceback.format_exc()[-1500:])
log('DONE')
