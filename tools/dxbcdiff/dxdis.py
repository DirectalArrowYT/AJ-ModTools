import struct, sys
from dxbc import chunks
N = "add and break breakc call callc case continue continuec cut default deriv_rtx deriv_rty discard div dp2 dp3 dp4 else emit emitthencut endif endloop endswitch eq exp frc ftoi ftou ge iadd if ieq ige ilt imad imax imin imul ine ineg ishl ishr itof label ld ld_ms log loop lt mad min max customdata mov movc mul ne nop not or resinfo ret retc round_ne round_ni round_pi round_z rsq sample sample_c sample_c_lz sample_l sample_d sample_b sqrt switch sincos udiv ult uge umul umad umax umin ushr utof xor dcl_resource dcl_constantbuffer dcl_sampler dcl_index_range dcl_gs_out_topo dcl_gs_in_prim dcl_max_out dcl_input dcl_input_sgv dcl_input_siv dcl_input_ps dcl_input_ps_sgv dcl_input_ps_siv dcl_output dcl_output_sgv dcl_output_siv dcl_temps dcl_indexable_temp dcl_global_flags r0 lod gather4 samplepos sampleinfo r1 hs_decls hs_cp hs_fork hs_join emit_stream cut_stream emitcut_stream interface_call bufinfo drtx_c drtx_f drty_c drty_f gather4_c gather4_po gather4_po_c rcp f32tof16 f16tof32 uaddc usubb countbits firstbit_hi firstbit_lo firstbit_shi ubfe ibfe bfi bfrev swapc".split()
EXTRA = {161:'dcl_resource_raw',162:'dcl_resource_structured',165:'ld_raw',167:'ld_structured',157:'dcl_uav_raw',158:'dcl_uav_structured',156:'dcl_uav_typed',163:'ld_uav_typed',164:'store_uav_typed',166:'store_raw',168:'store_structured'}
OT = {0:'r',1:'v',2:'o',3:'x',4:'l',5:'d',6:'s',7:'t',8:'cb',9:'icb',10:'label',11:'vPrim',12:'oDepth',13:'null',30:'u',32:'vThreadID',33:'vThreadGroupID',34:'vThreadIDInGroup',35:'vCoverage',36:'vTGIdx'}
C = 'xyzw'
def operand(d, i):
    t = d[i]; i += 1
    nc = t & 3; sel = (t >> 2) & 3; comp = (t >> 4) & 0xff; ty = (t >> 12) & 0xff; dim = (t >> 20) & 3
    mods = ''
    if t >> 31:
        ext = d[i]; i += 1
        if ext & 0x3f == 1: mods = ['', '-', '|', '-|'][(ext >> 6) & 3]
    if ty == 4:
        n = 1 if nc == 1 else 4
        vals = d[i:i+n]; i += n
        def f(v):
            fl = struct.unpack('<f', struct.pack('<I', v))[0]
            return str(v) if v < 0x10000 else ('%g' % fl)
        return 'l(' + ','.join(f(v) for v in vals) + ')', i
    idx = []
    for k in range(dim):
        rep = (t >> (22 + 3*k)) & 7
        if rep == 0: s = str(d[i]); i += 1
        elif rep == 1: s = str(d[i]); i += 2
        elif rep == 2: s, i = operand(d, i)
        elif rep == 3: base = d[i]; i += 1; r, i = operand(d, i); s = f'{r}+{base}'
        else: s = '?'; i += 3
        idx.append(s)
    name = OT.get(ty, f'T{ty}')
    if name in ('r','v','o','t','s','u','x','l') and len(idx) == 1: s = name + idx[0]
    elif idx: s = name + idx[0] + ''.join(f'[{x}]' for x in idx[1:])
    else: s = name
    if nc == 2:
        if sel == 0: s += '.' + ''.join(C[k] for k in range(4) if comp & (1 << k)) if comp != 0xf else ''
        elif sel == 1: s += '.' + ''.join(C[(comp >> (2*k)) & 3] for k in range(4))
        else: s += '.' + C[comp & 3]
    return mods + s + ('|' if mods.endswith('|') else ''), i
def dis(sh):
    d = struct.unpack(f'<{len(sh)//4}I', sh)
    i = 2; out = []
    while i < len(d):
        t = d[i]; op = t & 0x7ff; ln = (t >> 24) & 0x7f
        if op == 53: ln = d[i+1]; out.append(f'customdata ({ln} dwords)'); i += ln; continue
        name = N[op] if op < len(N) else EXTRA.get(op, f'op{op}')
        if t & (1 << 13) and op < 88: name += '_sat'
        j = i + 1
        while d[j-1] >> 31 and j < i + ln and op not in (89,): j += 1  # extended opcode tokens
        if op == 89 and t >> 31: j += 1
        ops = []
        if op == 104: ops = [str(d[j])]
        elif op == 106: ops = [hex(t >> 11 & 0x1fff)]
        elif op in (89, 88, 90, 95, 96, 97, 98, 99, 100, 101, 102, 103, 161, 162):
            try:
                s, k = operand(d, j); ops = [s] + [str(x) for x in d[k:i+ln]]
            except Exception: ops = ['?']
        else:
            k = j
            try:
                while k < i + ln: s, k = operand(d, k); ops.append(s)
            except Exception: ops.append('?')
        out.append(name + ' ' + ', '.join(ops))
        i += max(ln, 1)
    return out
if __name__ == '__main__':
    b, c = chunks(open(sys.argv[1], 'rb').read())
    print('\n'.join(dis(c.get('SHEX') or c.get('SHDR'))))
