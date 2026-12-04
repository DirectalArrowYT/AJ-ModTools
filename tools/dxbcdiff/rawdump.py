import struct, sys, os
from oodle import dec
def raws(path):
    d = open(path, 'rb').read(); out=[]; p=0
    while p < len(d)-9:
        L = struct.unpack_from('<i', d, p)[0]
        if 16 < L < 2000000 and p+4+L+5 <= len(d):
            U = struct.unpack_from('<i', d, p+4+L)[0]; fr = d[p+8+L]
            if L <= U < 4000000 and fr <= 6:
                src=d[p+4:p+4+L]; raw = src if L==U else dec(src,U)
                if raw and 0 <= raw.find(b'DXBC') < 4096:
                    out.append((fr, raw)); p += 9+L; continue
        p+=1
    return out
if __name__ == '__main__':
    for k,(fr,raw) in enumerate(raws(sys.argv[1])):
        i = raw.find(b'DXBC'); sz = struct.unpack_from('<I', raw, i+24)[0]
        tail = raw[i+sz:]
        print(k, fr, 'pre', i, raw[:min(i,48)].hex(), '| tail', len(tail), tail[:80].hex())
