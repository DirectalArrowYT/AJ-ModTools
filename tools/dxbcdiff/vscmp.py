# Run two disassembled shaders (dxdis.py output) on the same random constant buffers and inputs
# and compare chosen output registers bit for bit.
# usage: vscmp.py a.asm b.asm "o3=o4,o0=o0" [runs]
import sys
from emu import Emu, rand_inputs
a = open(sys.argv[1]).read().splitlines(); b = open(sys.argv[2]).read().splitlines()
pairs = [p.split('=') for p in sys.argv[3].split(',')]
runs = int(sys.argv[4]) if len(sys.argv) > 4 else 300
for fused in (False, True):
    bad = 0
    for seed in range(runs):
        cbs, vin = rand_inputs(seed)
        oa = Emu(cbs, vin, fused).run(a); ob = Emu(cbs, vin, fused).run(b)
        bad += any((oa[x] != ob[y]).any() for x, y in pairs)
    print(f'fused={fused}: {runs - bad}/{runs} identical')
