import struct, sys
def cstr(b, o): return b[o:b.index(b'\0', o)].decode('latin1')
def chunks(b):
    i = b.find(b'DXBC'); b = b[i:]
    n = struct.unpack_from('<I', b, 28)[0]
    out = {}
    for k in range(n):
        o = struct.unpack_from('<I', b, 32 + 4*k)[0]
        out[b[o:o+4].decode('latin1')] = b[o+8:o+8+struct.unpack_from('<I', b, o+4)[0]]
    return b, out
TYPES = {0:'cbuffer',1:'tbuffer',2:'texture',3:'sampler',4:'uav_rw',5:'structured',6:'uav_rws',7:'byteaddr',8:'uav_rwbyte'}
def rdef(r):
    cbn, cbo, bn, bo, ver, flags = struct.unpack_from('<6I', r, 0)
    lines = []
    for k in range(bn):
        no, ty, rt, dim, ns, bp, bc, fl = struct.unpack_from('<8I', r, bo + 32*k)
        lines.append(f'bind {TYPES.get(ty,ty):9} {cstr(r,no):40} slot {bp} x{bc}')
    for k in range(cbn):
        no, vn, vo, size, fl, ty = struct.unpack_from('<6I', r, cbo + 24*k)
        lines.append(f'cbuffer {cstr(r,no)} size {size} vars {vn}')
        for v in range(vn):
            vno, so, sz, vfl = struct.unpack_from('<4I', r, vo + 40*v)
            lines.append(f'   {so:5} {sz:4} {"U" if vfl & 2 else " "} {cstr(r,vno)}')
    return lines
def sig(s, tag):
    n = struct.unpack_from('<I', s, 0)[0]; lines = []
    for k in range(n):
        no, si, sv, ct, reg = struct.unpack_from('<5I', s, 8 + 24*k); m, rw = s[8+24*k+20], s[8+24*k+21]
        lines.append(f'{tag} {cstr(s,no)}{si} sv{sv} ct{ct} v{reg} mask{m:04b} rw{rw:04b}')
    return lines
if __name__ == '__main__':
    b, c = chunks(open(sys.argv[1], 'rb').read())
    print('chunks', list(c))
    for t in ('ISGN','OSGN','ISG1','OSG1'):
        if t in c: print('\n'.join(sig(c[t], t)))
    if 'RDEF' in c: print('\n'.join(rdef(c['RDEF'])))
    if 'SHEX' in c or 'SHDR' in c:
        sh = c.get('SHEX') or c.get('SHDR'); print('code dwords', len(sh)//4)
