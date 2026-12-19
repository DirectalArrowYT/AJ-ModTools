#!/usr/bin/env python3
"""Build and read legacy .pak files (pak v11) for My Hero Academia: All's Justice loose files (Lua, DB JSON).

  pakbuild.py build SRC OUT.pak [--mount M] [--dblist VANILLA_DBLIST] [--dblist-add FILE]... [--dblist-ship] [--sig-from FILE] [--crlf]
  pakbuild.py list X.pak
  pakbuild.py extract X.pak OUT_DIR

SRC holds files at their game path: SRC/HeroGame/Content/Script/..., SRC/HeroGame/Content/DB/...
The pak is written uncompressed and unencrypted. No AES key is needed or used.
Python 3.8+, standard library only.
"""
import argparse, hashlib, os, struct, sys

MAGIC, VERSION = 0x5A6F12E1, 11
FOOTER = 16 + 1 + 4 + 4 + 8 + 8 + 20 + 5 * 32  # key guid, encrypted flag, magic, version, index off/size, hash, methods
SEED = 0x0BFC4EFC  # path hash seed; any value works, the reader takes it from the index
ROOT = '../../../'
DEFAULT_MOUNT = ROOT + 'HeroGame/Content/'
TEXT_EXT = ('.lua', '.json', '.txt')


def die(msg):
    sys.exit('pakbuild: error: ' + msg)


# ---------- low level ----------

def fstr(s):
    """UE FString: ASCII as a positive length, anything else as UTF-16 with a negative length."""
    try:
        b = s.encode('ascii') + b'\0'
        return struct.pack('<i', len(b)) + b
    except UnicodeEncodeError:
        b = s.encode('utf-16le') + b'\0\0'
        return struct.pack('<i', -(len(b) // 2)) + b


def rstr(b, o):
    n = struct.unpack_from('<i', b, o)[0]
    o += 4
    if n < 0:
        return b[o:o - 2 * n].decode('utf-16le')[:-1], o - 2 * n
    return b[o:o + n - 1].decode('latin-1'), o + n


def fnv64(path, seed):
    h = (0xCBF29CE484222325 + seed) & 0xFFFFFFFFFFFFFFFF
    for c in path.lower().encode('utf-16le'):
        h ^= c
        h = (h * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


def entry_header(size, sha):
    # FPakEntry written in front of each file's data: offset 0, size, uncompressed size, method 0 (none),
    # SHA-1, flags 0 (not encrypted), compression block size 0.
    return struct.pack('<QQQI', 0, size, size, 0) + sha + struct.pack('<BI', 0, 0)


HEADER_SIZE = len(entry_header(0, b'\0' * 20))


def encode_entry(off, size):
    """Compact entry for the v11 index (uncompressed, unencrypted)."""
    o32, s32 = off < 2 ** 32, size < 2 ** 32
    flags = (o32 << 31) | (s32 << 30) | (s32 << 29)
    return (struct.pack('<I', flags) + struct.pack('<I' if o32 else '<Q', off)
            + struct.pack('<I' if s32 else '<Q', size))


def decode_entry(enc, e):
    """Decode a compact entry. Returns dict with offset, size, usize, method, encrypted, blocks."""
    fl = struct.unpack_from('<I', enc, e)[0]
    r = e + 4
    block_size = (fl & 0x3F) << 11
    if fl & 0x3F == 0x3F:
        block_size = struct.unpack_from('<I', enc, r)[0]
        r += 4
    def rd(is32):
        nonlocal r
        v = struct.unpack_from('<I' if is32 else '<Q', enc, r)[0]
        r += 4 if is32 else 8
        return v
    off = rd(fl >> 31 & 1)
    usize = rd(fl >> 30 & 1)
    method = fl >> 23 & 0x3F
    size = rd(fl >> 29 & 1) if method else usize
    return {'offset': off, 'size': size, 'usize': usize, 'method': method,
            'encrypted': bool(fl >> 22 & 1), 'blocks': fl >> 6 & 0xFFFF, 'block_size': block_size}


# ---------- writer ----------

def write_pak(out, entries, mount):
    """entries: sorted list of (path relative to mount, bytes)."""
    body = bytearray()
    enc = bytearray()
    recs = []
    for rel, data in entries:
        off = len(body)
        body += entry_header(len(data), hashlib.sha1(data).digest()) + data
        recs.append((rel, len(enc)))
        enc += encode_entry(off, len(data))
    idx_off = len(body)
    phi = (struct.pack('<I', len(recs))
           + b''.join(struct.pack('<QI', fnv64(r, SEED), e) for r, e in recs) + struct.pack('<I', 0))
    dirs = {'/': []}
    for rel, e in recs:
        d, f = rel.rsplit('/', 1) if '/' in rel else ('', rel)
        parts = d.split('/') if d else []
        for i in range(1, len(parts) + 1):
            dirs.setdefault('/'.join(parts[:i]) + '/', [])
        dirs[d + '/' if d else '/'].append((f, e))
    fdi = struct.pack('<I', len(dirs))
    for d in sorted(dirs):
        fdi += fstr(d) + struct.pack('<I', len(dirs[d])) + b''.join(fstr(f) + struct.pack('<I', e) for f, e in dirs[d])
    head = fstr(mount) + struct.pack('<IQ', len(recs), SEED)
    prim_size = len(head) + 2 * (4 + 8 + 8 + 20) + 4 + len(enc) + 4
    phi_off = idx_off + prim_size
    fdi_off = phi_off + len(phi)
    prim = head + struct.pack('<IQQ', 1, phi_off, len(phi)) + hashlib.sha1(phi).digest()
    prim += struct.pack('<IQQ', 1, fdi_off, len(fdi)) + hashlib.sha1(fdi).digest()
    prim += struct.pack('<I', len(enc)) + enc + struct.pack('<I', 0)  # no non-encoded entries
    assert len(prim) == prim_size
    foot = (b'\0' * 16 + b'\0' + struct.pack('<IIQQ', MAGIC, VERSION, idx_off, len(prim))
            + hashlib.sha1(prim).digest() + b'\0' * 160)
    tmp = out + '.tmp'
    with open(tmp, 'wb') as f:
        f.write(body); f.write(prim); f.write(phi); f.write(fdi); f.write(foot)
    os.replace(tmp, out)


# ---------- reader ----------

def read_pak(path):
    """Read a pak v11 index. Returns (info, files) with files = [(name, entry dict)]. Exits on errors."""
    b = open(path, 'rb').read()
    if len(b) < FOOTER:
        die(f'{path}: too small to be a pak')
    f = b[-FOOTER:]
    encrypted = f[16]
    magic, ver, io, isz = struct.unpack_from('<IIQQ', f, 17)
    if magic != MAGIC:
        die(f'{path}: not a pak v11 (bad magic {magic:#x}; other versions are not supported)')
    if ver != VERSION:
        die(f'{path}: pak version {ver}, only {VERSION} is supported')
    if encrypted:
        die(f'{path}: the index is encrypted. This tool reads unencrypted paks only')
    methods = [f[61 + 32 * i:93 + 32 * i].split(b'\0')[0].decode('ascii', 'replace') for i in range(5)]
    p = b[io:io + isz]
    problems = []
    if hashlib.sha1(p).digest() != f[41:61]:
        problems.append('primary index hash mismatch')
    mount, o = rstr(p, 0)
    n, seed = struct.unpack_from('<IQ', p, o); o += 12
    has_phi, phoff, phsz = struct.unpack_from('<IQQ', p, o); phhash = p[o + 20:o + 40]; o += 40 if has_phi else 4
    has_fdi, fdoff, fdsz = struct.unpack_from('<IQQ', p, o); fdhash = p[o + 20:o + 40]; o += 40 if has_fdi else 4
    if not has_fdi:
        die(f'{path}: no full directory index; cannot list names')
    esz = struct.unpack_from('<I', p, o)[0]; o += 4
    enc = p[o:o + esz]
    fd = b[fdoff:fdoff + fdsz]
    if hashlib.sha1(fd).digest() != fdhash:
        problems.append('directory index hash mismatch')
    nd = struct.unpack_from('<I', fd, 0)[0]; q = 4
    files = []
    for _ in range(nd):
        d, q = rstr(fd, q)
        nf = struct.unpack_from('<I', fd, q)[0]; q += 4
        for _ in range(nf):
            fn, q = rstr(fd, q)
            e = struct.unpack_from('<i', fd, q)[0]; q += 4
            if e < 0:
                problems.append(f'{fn}: non-encoded entry, not supported')
                continue
            files.append(((d if d != '/' else '') + fn, decode_entry(enc, e)))
    if len(files) != n:
        problems.append(f'index says {n} files, directory index has {len(files)}')
    hashes = set()
    if has_phi:
        ph = b[phoff:phoff + phsz]
        if hashlib.sha1(ph).digest() != phhash:
            problems.append('path hash index hash mismatch')
        k = struct.unpack_from('<I', ph, 0)[0]
        hashes = {struct.unpack_from('<Q', ph, 4 + 12 * i)[0] for i in range(k)}
    for name, e in files:
        if has_phi and fnv64(name, seed) not in hashes:
            problems.append(f'{name}: missing from path hash index')
        if not e['method'] and not e['encrypted']:
            data = b[e['offset'] + HEADER_SIZE:e['offset'] + HEADER_SIZE + e['size']]
            sha = b[e['offset'] + 24 + 4:e['offset'] + 24 + 4 + 20]
            if hashlib.sha1(data).digest() != sha:
                problems.append(f'{name}: data SHA-1 does not match its header')
            e['data'] = data
    info = {'version': ver, 'mount': mount, 'count': n, 'seed': seed, 'methods': [m for m in methods if m],
            'problems': problems}
    return info, files


# ---------- dblist ----------

def merge_dblist(vanilla, add):
    """Insert entries (paths relative to DB/) into the vanilla dblist bytes. Keeps CRLF and the trailing newline.
    Each new line goes after the last line that shares its deepest folder. Returns (bytes, added)."""
    nl = b'\r\n' if b'\r\n' in vanilla else b'\n'
    lines = vanilla.split(nl)
    tail = lines.pop() if lines and lines[-1] == b'' else None
    have = {l.decode('utf-8', 'replace').lower() for l in lines}
    added = []
    for e in add:
        e = e.strip().replace('\\', '/')
        if not e or e.lower() in have:
            continue
        eb = e.encode('utf-8')
        parts = eb.split(b'/')
        i = len(lines)
        for depth in range(len(parts) - 1, 0, -1):
            folder = b'/'.join(parts[:depth]) + b'/'
            same = [k for k, l in enumerate(lines) if l.startswith(folder)]
            if same:
                i = same[-1] + 1
                break
        lines.insert(i, eb)
        have.add(e.lower())
        added.append(e)
    if tail is not None:
        lines.append(tail)
    return nl.join(lines), added


# ---------- commands ----------

def mount_prefix(mount):
    if not mount.startswith(ROOT) or not mount.endswith('/'):
        die(f'mount point must start with {ROOT!r} and end with "/", got {mount!r}')
    return mount[len(ROOT):]  # e.g. 'HeroGame/Content/'


def cmd_build(a):
    src = a.src
    if not os.path.isdir(src):
        die(f'{src}: not a folder')
    prefix = mount_prefix(a.mount)
    base = os.path.join(src, prefix) if prefix else src
    if not os.path.isdir(base):
        die(f'{src} has no {prefix} folder. Lay files out as {prefix}Script/..., {prefix}DB/...')
    files = {}
    for root, dirs, fs in os.walk(src):
        dirs[:] = sorted(d for d in dirs if not d.startswith('.'))
        for f in sorted(fs):
            full = os.path.join(root, f)
            game = os.path.relpath(full, src).replace(os.sep, '/')
            if f.startswith('.') or f.endswith(('.tmp', '~')):
                print(f'skipped {game}')
                continue
            if not game.startswith(prefix):
                die(f'{game} is outside the mount point folder {prefix}')
            files[game[len(prefix):]] = full
    db = 'HeroGame/Content/DB/'
    if not (ROOT + db).startswith(a.mount):
        db_rel = None  # this mount cannot hold DB files
    else:
        db_rel = (ROOT + db)[len(a.mount):]  # 'DB/' for the default mount
    dbl = db_rel + 'dblist.txt' if db_rel is not None else None
    if dbl and dbl in files and a.dblist:
        die(f'{dbl} is in the source tree and --dblist was given. Remove one of them')
    data = {}
    for rel, full in files.items():
        d = open(full, 'rb').read()
        if a.crlf and rel.lower().endswith(TEXT_EXT):
            d = d.replace(b'\r\n', b'\n').replace(b'\n', b'\r\n')
        data[rel] = d
    if dbl and dbl in data:
        print(f'warning: {dbl} comes from the source tree. Only one pak\'s dblist.txt wins in game')
    if a.dblist:
        if db_rel is None:
            die('--dblist needs a mount point that holds HeroGame/Content/DB')
        van = open(a.dblist, 'rb').read()
        new = [r[len(db_rel):] for r in sorted(data) if r.startswith(db_rel) and r.lower().endswith('.json')]
        for extra in a.dblist_add or []:
            new += [l.strip() for l in open(extra, encoding='utf-8-sig')
                    if l.strip() and not l.lstrip().startswith('#')]
        merged, added = merge_dblist(van, new)
        if added or a.dblist_ship:
            data[dbl] = merged
            print(f'{len(added)} new entries in {dbl}:')
            for e in added:
                print('  + ' + e)
            if a.write_dblist:
                open(a.write_dblist, 'wb').write(merged)
        else:
            print(f'every DB file is already in the vanilla list; {dbl} not added to the pak')
    elif db_rel is not None and any(r.startswith(db_rel) and r.lower().endswith('.json') for r in data):
        print('note: no --dblist given. DB files that vanilla does not list are ignored by the game')
    if not data:
        die('no files to pack')
    name = os.path.basename(a.out)
    if not name.endswith('_P.pak'):
        print(f'warning: {name} does not end in _P.pak. Mod paks should, so they load over the game')
    os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
    entries = sorted(data.items())
    write_pak(a.out, entries, a.mount)
    sig = a.out[:-4] + '.sig' if a.out.endswith('.pak') else a.out + '.sig'
    if a.sig_from:
        open(sig, 'wb').write(open(a.sig_from, 'rb').read())
    elif not a.no_sig:
        open(sig, 'wb').close()
    print(f'{len(entries)} files -> {a.out} (mount {a.mount})')
    if a.sig_from or not a.no_sig:
        print(f'sig -> {sig}' + ('' if a.sig_from else ' (empty)'))


def cmd_list(a):
    info, files = read_pak(a.pak)
    print(f"pak v{info['version']}  mount {info['mount']}  {info['count']} files  seed {info['seed']:#x}"
          + (f"  compression {','.join(info['methods'])}" if info['methods'] else ''))
    for name, e in files:
        tag = ' compressed' if e['method'] else ''
        tag += ' encrypted' if e['encrypted'] else ''
        print(f"{e['usize']:10d}  {name}{tag}")
    for p in info['problems']:
        print('PROBLEM: ' + p)
    if info['problems']:
        sys.exit(1)
    print('ok: index hashes, path hashes and data hashes check out')


def cmd_extract(a):
    info, files = read_pak(a.pak)
    if info['problems']:
        for p in info['problems']:
            print('PROBLEM: ' + p)
        sys.exit(1)
    n = 0
    for name, e in files:
        if 'data' not in e:
            print(f'skipped {name} (compressed or encrypted)')
            continue
        dst = os.path.join(a.out, *name.split('/'))
        if os.path.relpath(dst, a.out).startswith('..'):
            die(f'unsafe path in pak: {name}')
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        open(dst, 'wb').write(e['data'])
        n += 1
    print(f'{n} files -> {a.out} (paths are relative to mount {info["mount"]})')


def main(argv=None):
    ap = argparse.ArgumentParser(prog='pakbuild', description=__doc__.split('\n')[0])
    sub = ap.add_subparsers(dest='cmd', required=True)
    b = sub.add_parser('build', help='pack a folder into a legacy .pak')
    b.add_argument('src', help='folder with HeroGame/Content/... inside')
    b.add_argument('out', help='output .pak, e.g. zzz_MyModloose_P.pak')
    b.add_argument('--mount', default=DEFAULT_MOUNT, help=f'mount point (default {DEFAULT_MOUNT})')
    b.add_argument('--dblist', metavar='FILE', help="your own vanilla DB/dblist.txt; new DB files get merged into it")
    b.add_argument('--dblist-add', metavar='FILE', action='append',
                   help='extra dblist entries, one per line, relative to DB/ (repeatable)')
    b.add_argument('--dblist-ship', action='store_true',
                   help='put the --dblist in the pak even when no line is added (it already has lines removed)')
    b.add_argument('--write-dblist', metavar='FILE', help='also save the merged dblist.txt here, to review it')
    b.add_argument('--sig-from', metavar='FILE', help='copy this .sig next to the pak (default: write an empty one)')
    b.add_argument('--no-sig', action='store_true', help='do not write a .sig')
    b.add_argument('--crlf', action='store_true', help='convert .lua/.json/.txt line endings to CRLF, like AJ\'s files')
    l = sub.add_parser('list', help='list and check a pak')
    l.add_argument('pak')
    x = sub.add_parser('extract', help='extract an uncompressed, unencrypted pak')
    x.add_argument('pak')
    x.add_argument('out')
    a = ap.parse_args(argv)
    {'build': cmd_build, 'list': cmd_list, 'extract': cmd_extract}[a.cmd](a)


if __name__ == '__main__':
    main()
