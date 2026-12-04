import re, struct, numpy as np, hashlib
F = np.float32
def f2u(x): return np.asarray(x, dtype=np.float32).view(np.uint32)
def u2f(x): return np.asarray(x, dtype=np.uint32).view(np.float32)
class Emu:
    def __init__(s, cbs, vin, fused):
        s.cb = cbs; s.v = vin; s.r = {}; s.o = {}; s.fused = fused
    def get(s, op):
        if op.startswith('l('):
            vals = op[2:-1].split(',')
            out = []
            for v in vals:
                out.append(int(v) if re.fullmatch(r'-?\d+', v) and abs(int(v)) < 0x10000 else f2u(F(float(v))).item())
            if len(out) == 1: out *= 4
            return np.array(out, dtype=np.uint32)
        neg = op.startswith('-'); ab = '|' in op; o = op.lstrip('-').replace('|', '')
        base, _, sw = o.partition('.')
        m = re.match(r'^cb(\d+)\[(\d+)\]$', base)
        if m: vec = s.cb[(int(m.group(1)), int(m.group(2)))]
        elif base[0] == 'r': vec = s.r.setdefault(base, np.zeros(4, np.uint32))
        elif base[0] == 'v': vec = s.v[int(base[1:])]
        elif base[0] == 'o': vec = s.o.setdefault(base, np.zeros(4, np.uint32))
        elif base[0] == 't': vec = np.zeros(4, np.uint32)
        else: raise Exception(op)
        sw = sw or 'xyzw'; sw = (sw * 4)[:4] if len(sw) == 1 else sw.ljust(4, sw[-1])
        x = np.array([vec['xyzw'.index(c)] for c in sw], dtype=np.uint32)
        if ab: x = x & np.uint32(0x7fffffff)
        if neg: x = x ^ np.uint32(0x80000000)
        return x
    def put(s, op, val, sat=False):
        base, _, m = op.partition('.')
        if base == 'null': return
        d = (s.r if base[0] == 'r' else s.o).setdefault(base, np.zeros(4, np.uint32))
        if sat: val = f2u(np.clip(u2f(val), 0, 1))
        for c in (m or 'xyzw'): d['xyzw'.index(c)] = val['xyzw'.index(c)]
    def run(s, lines):
        st = []
        skip = 0
        for ln in lines:
            ln = ln.strip()
            if not ln or ln.startswith('dcl'): continue
            name, _, rest = ln.partition(' '); ops = [o.strip() for o in rest.split(', ')] if rest.strip() else []
            if name in ('if', 'else', 'endif'):
                if name == 'if':
                    cond = s.get(ops[0])[0] != 0 if not skip else False
                    st.append((skip, cond)); skip = skip or (not cond)
                elif name == 'else':
                    ps, cond = st[-1]; skip = ps or cond
                else:
                    skip, _ = st.pop()
                continue
            if skip: continue
            if name == 'ret': break
            sat = name.endswith('_sat'); name = name.replace('_sat', '')
            S = [s.get(o) for o in ops[1:]] if name != 'sincos' else [s.get(ops[2])]
            f = [u2f(x) for x in S]
            with np.errstate(all='ignore'):
                if name == 'add': R = f2u(f[0] + f[1])
                elif name == 'mul': R = f2u(f[0] * f[1])
                elif name == 'mad':
                    R = f2u((f[0].astype(np.float64) * f[1] + f[2]).astype(F)) if s.fused else f2u((f[0] * f[1]) + f[2])
                elif name == 'div': R = f2u(f[0] / f[1])
                elif name in ('dp3', 'dp4', 'dp2'):
                    n = int(name[2]); acc = F(f[0][0] * f[1][0])
                    for k in range(1, n): acc = F(acc + F(f[0][k] * f[1][k]))
                    R = f2u(np.full(4, acc, F))
                elif name == 'rsq': R = f2u(F(1) / np.sqrt(f[0]))
                elif name == 'sqrt': R = f2u(np.sqrt(f[0]))
                elif name == 'max': R = f2u(np.maximum(f[0], f[1]))
                elif name == 'min': R = f2u(np.minimum(f[0], f[1]))
                elif name == 'lt': R = np.where(f[0] < f[1], 0xffffffff, 0).astype(np.uint32)
                elif name == 'ge': R = np.where(f[0] >= f[1], 0xffffffff, 0).astype(np.uint32)
                elif name == 'movc': R = np.where(S[0] != 0, S[1], S[2]).astype(np.uint32)
                elif name == 'mov': R = S[0]
                elif name == 'frc': R = f2u(f[0] - np.floor(f[0]))
                elif name == 'round_ne': R = f2u(np.round(f[0]))
                elif name == 'itof': R = f2u(S[0].view(np.int32).astype(F))
                elif name == 'utof': R = f2u(S[0].astype(F))
                elif name == 'ftou': R = np.nan_to_num(f[0]).clip(0, 4e9).astype(np.uint32)
                elif name == 'iadd': R = (S[0].astype(np.uint64) + S[1]).astype(np.uint32)
                elif name == 'imad': R = (S[0].astype(np.uint64) * S[1] + S[2]).astype(np.uint32)
                elif name == 'ld':
                    R = np.array([int.from_bytes(hashlib.md5(b'ld' + S[0][:1].tobytes() + bytes([k])).digest()[:2], 'little') / 65536.0 for k in range(4)], F).view(np.uint32)
                elif name == 'sincos':
                    if ops[0] != 'null': s.put(ops[0], f2u(np.sin(f[0])))
                    if ops[1] != 'null': s.put(ops[1], f2u(np.cos(f[0])))
                    continue
                else: raise Exception('op ' + name)
            s.put(ops[0], R, sat)
        return s.o
def rand_inputs(seed):
    rng = np.random.default_rng(seed)
    cbs = {}
    for c in range(8):
        for i in range(400): cbs[(c, i)] = f2u(rng.uniform(-3, 3, 4).astype(F))
    vin = {i: f2u(rng.uniform(-3, 3, 4).astype(F)) for i in range(8)}
    vin[5] = np.array([rng.integers(0, 4)] * 4, np.uint32)
    return cbs, vin
