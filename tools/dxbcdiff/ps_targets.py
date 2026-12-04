import sys
from collections import Counter
from ex2 import shaders
from dxbc import chunks, sig
for f in sys.argv[1:]:
    ss = shaders(f); c = Counter(); ins = Counter()
    for fr, b in ss:
        if fr != 3: continue
        _, ch = chunks(b)
        o = [l.split()[1] for l in sig(ch['OSGN'], 'O')] if 'OSGN' in ch else ['?']
        i = [l.split()[1] for l in sig(ch['ISGN'], 'I')] if 'ISGN' in ch else []
        c[' '.join(o) + ('  [PARTICLE in]' if any('PARTICLE' in x for x in i) else '')] += 1
    print(f.split('/')[-1], len(ss), 'shaders,', sum(c.values()), 'PS')
    for k, v in c.most_common(): print('   ', v, k)
