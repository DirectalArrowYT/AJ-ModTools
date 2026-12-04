import sys, glob, os
from dxbc import chunks, sig
for d in sys.argv[1:]:
    fs = sorted(glob.glob(d + '/*.bin'))
    print('==', os.path.basename(d), len(fs), 'shaders')
    for f in fs:
        b, c = chunks(open(f, 'rb').read())
        i = [l.split()[1] for l in sig(c['ISGN'], 'I')]; o = [l.split()[1] for l in sig(c['OSGN'], 'O')]
        print('  ', os.path.basename(f), 'in', ','.join(i), '| out', ','.join(o))
