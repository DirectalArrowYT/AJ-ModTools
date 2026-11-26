"""UE 5.4 editor Python: tag assets as stand-ins (AJDevPlaceholder=1) so `ajdev.py ship` refuses to pack them.

  AJDEV_PATHS   space-separated /Game/... paths (AJDEV_UNMARK=1 removes the tag instead)
  AJDEV_RESULT  result file

Use it for a game asset you re-created by hand only so references resolve (not for a real replacement you want in game).
Run with: ajdev.py script mark_placeholder.py AJDEV_PATHS="/Game/A /Game/B", then `ajdev.py import PlNN` or
`ajdev.py baseline` picks the tag up on the next import.
"""
import os

import unreal

EAL = unreal.EditorAssetLibrary
out = []
for p in os.environ.get('AJDEV_PATHS', '').split():
    a = unreal.load_asset(p)
    if not a:
        out.append('missing %s' % p)
        continue
    if os.environ.get('AJDEV_UNMARK') == '1':
        EAL.remove_metadata_tag(a, 'AJDevPlaceholder')
    else:
        EAL.set_metadata_tag(a, 'AJDevPlaceholder', '1')
    EAL.save_loaded_asset(a, only_if_is_dirty=False)
    out.append('%s %s' % ('unmarked' if os.environ.get('AJDEV_UNMARK') == '1' else 'placeholder', p))
with open(os.environ.get('AJDEV_RESULT', 'mark_placeholder.txt'), 'w') as f:
    f.write('\n'.join(out) + '\nDONE\n')
