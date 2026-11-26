#!/usr/bin/env python3
"""Read UR's face timeline (ANS_FacialAnimation notifies) from the property JSON of UR AnimSequences.

  ur_face_timeline.py OUT.json SEQ.json [SEQ.json ...]

SEQ.json: FModel's "Save Properties" (or any CUE4Parse JSON export) of a UR AnimSequence, e.g. an emote
`em000_EmotionAct000`. OUT.json maps each file's stem to
  {"len": SequenceLength, "faces": [[UR face id, start s, duration s, blend in s, blend out s], ...]}
sorted by start. A notify with no face id is UR's default face and is skipped (the base face shows there).
bake_face.py reads OUT.json.
"""
import json
import os
import re
import sys


def timeline(path):
    d = json.load(open(path, encoding='utf-8-sig'))
    objs = {o.get('Name'): o for o in d}
    seq = [o for o in d if o.get('Type') == 'AnimSequence']
    if not seq:
        return None
    P = seq[0].get('Properties', {})
    faces = []
    for x in P.get('Notifies', []):
        if x.get('NotifyName') != 'ANS_FacialAnimation':
            continue
        ref = (x.get('NotifyStateClass') or {}).get('ObjectName', '')
        pr = objs.get(ref.split(':')[-1].rstrip("'"), {}).get('Properties', {})
        m = re.search(r'EAnimationId::(\w+)', str(pr.get('_id', '')))
        if not m or m.group(1) == 'None':
            continue
        faces.append([m.group(1), x.get('LinkValue', 0.0), x.get('Duration', 0.0),
                      pr.get('_blendInTime', 0.1), pr.get('_blendOutTime', 0.1)])
    faces.sort(key=lambda a: a[1])
    return {'len': P.get('SequenceLength'), 'faces': faces}


def main():
    if len(sys.argv) < 3 or sys.argv[1] in ('-h', '--help'):
        print(__doc__.strip())
        sys.exit(0 if len(sys.argv) > 1 else 1)
    out = {}
    for f in sys.argv[2:]:
        t = timeline(f)
        if t is None:
            print('skip (no AnimSequence):', f)
            continue
        out[os.path.splitext(os.path.basename(f))[0]] = t
        print('%s: %d faces' % (os.path.basename(f), len(t['faces'])))
    json.dump(out, open(sys.argv[1], 'w'), indent=1)
    print('wrote', sys.argv[1], len(out), 'sequences')


if __name__ == '__main__':
    main()
