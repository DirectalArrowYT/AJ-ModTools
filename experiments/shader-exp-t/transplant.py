# Put AJ's M_SolidColor sprite VS+PS into our N cook. AJ's PS emissive (lerp of 2 Material-UB vectors) is patched to a
# literal (4,0,4) so it doesn't depend on our material's UB contents.
import struct, sys, shutil, os
sys.path.insert(0, '/mnt/ssd/tmp/shaderdiff')
from oodle import dec
def entries(d):
    p = 0; out = []
    while p < len(d)-9:
        L = struct.unpack_from('<i', d, p)[0]
        if 16 < L < 2000000 and p+4+L+5 <= len(d):
            U = struct.unpack_from('<i', d, p+4+L)[0]; fr = d[p+8+L]
            if L <= U < 4000000 and fr <= 6:
                src = d[p+4:p+4+L]; raw = src if L == U else dec(src, U)
                if raw and 0 <= raw.find(b'DXBC') < 4096:
                    out.append(dict(pos=p, L=L, fr=fr, raw=raw)); p += 9+L; continue
        p += 1
    return out
def dxbc_of(raw):
    i = raw.find(b'DXBC'); return i, raw[i:i+struct.unpack_from('<I', raw, i+24)[0]]
def find(ents, binpath):
    want = dxbc_of(open(binpath, 'rb').read())[1]
    m = [e for e in ents if dxbc_of(e['raw'])[1] == want]
    assert len(m) == 1, (binpath, len(m)); return m[0]
def patch_ps(dx):
    dx = bytearray(dx); n = struct.unpack_from('<I', dx, 28)[0]
    for k in range(n):
        o = struct.unpack_from('<I', dx, 32+4*k)[0]
        if dx[o:o+4] in (b'SHEX', b'SHDR'): sh = o + 8; break
    t = sh + 8; seen = 0; ins = []
    end = sh + 4*struct.unpack_from('<I', dx, sh+4)[0]
    while t < end and len(ins) < 3:
        tok = struct.unpack_from('<I', dx, t)[0]; op = tok & 0x7ff; ln = (tok >> 24) & 0x7f
        if op == 0x35: ln = struct.unpack_from('<I', dx, t+4)[0]  # customdata
        if op in (0, 56): ins.append((t, ln, op))  # add, mul
        elif ins: raise SystemExit('unexpected op %d' % op)
        t += 4*ln
    assert [i[2] for i in ins] == [0, 56, 0], ins
    t0, ln0, _ = ins[0]; dst = dx[t0+4:t0+12]
    mov = struct.pack('<I', 54 | (8 << 24)) + dst + struct.pack('<I', 0x00004002) + struct.pack('<4f', 4, 0, 4, 0)
    NOP = struct.pack('<I', 58 | (1 << 24))
    span = sum(l for _, l, _ in ins); new = mov + NOP*(span - 8)
    dx[t0:t0+4*span] = new
    return bytes(dx)
N = '/mnt/ssd/tmp/uebake/shader_expN/all/ModTest/Shader/M_ShaderTest_N_SpriteLiteral'
AJ = '/mnt/ssd/tmp/shaderdiff/ajraw/HeroGame/Content/Stage/FluidNinjaLive/Core/Materials/M_SolidColor.uasset'
mode = sys.argv[1]  # vsps | ps | vs
outdir = sys.argv[2]
a = open(N+'.uasset','rb').read(); e = open(N+'.uexp','rb').read()
ne = entries(e); ae = entries(open(AJ,'rb').read())
nvs = find(ne, '/mnt/ssd/tmp/shaderdiff/nshaders/s0_f0.bin'); nps = find(ne, '/mnt/ssd/tmp/shaderdiff/nshaders/s2_f3.bin')
avs = find(ae, '/mnt/ssd/tmp/shaderdiff/ajshaders/s4_f0.bin'); aps = find(ae, '/mnt/ssd/tmp/shaderdiff/ajshaders/s3_f3.bin')
i, dx = dxbc_of(aps['raw']); aps_raw = aps['raw'][:i] + patch_ps(dx) + aps['raw'][i+len(dx):]
repl = {}
if 'vs' in mode: repl[nvs['pos']] = avs['raw']
if 'ps' in mode: repl[nps['pos']] = aps_raw
out = bytearray(); p = 0
for ent in ne:
    out += e[p:ent['pos']]
    if ent['pos'] in repl:
        r = repl[ent['pos']]; out += struct.pack('<i', len(r)) + r + struct.pack('<i', len(r)) + bytes([ent['fr']])
    else: out += e[ent['pos']:ent['pos']+9+ent['L']]
    p = ent['pos'] + 9 + ent['L']
out += e[p:]; delta = len(out) - len(e)
a = bytearray(a)
for off, old in ((2401, len(e)-4), (386, len(a)+len(e)-4)):
    assert struct.unpack_from('<q', a, off)[0] == old, off
    struct.pack_into('<q', a, off, old + delta)
d = outdir + '/ModTest/Shader'; os.makedirs(d, exist_ok=True)
open(d+'/M_ShaderTest_N_SpriteLiteral.uasset','wb').write(a); open(d+'/M_ShaderTest_N_SpriteLiteral.uexp','wb').write(out)
for x in ('uasset','uexp'): shutil.copy(f'/mnt/ssd/tmp/uebake/shader_expN/all/ModTest/Shader/PS_ShaderTest_N.{x}', d)
print(mode, 'delta', delta, 'nvs', nvs['pos'], 'nps', nps['pos'])
