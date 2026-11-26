#!/usr/bin/env python3
"""ajdev: a dev loop for All's Justice fighter moves in your own UE 5.4 editor project.

  ajdev.py fetch PlNN [--moves GLOB] [--costume NNN]   export a fighter's montages, clips and mesh from your game
  ajdev.py import PlNN                                 import them into the dev project, then record a baseline
  ajdev.py open                                        open the dev project in the editor (GUI)
  ajdev.py script NAME.py [KEY=VALUE ...]              run an editor Python script headless (e.g. add_effect_notify.py)
  ajdev.py status                                      list assets you changed or added since the baseline
  ajdev.py ship [--name zzz_AJDev_P] [--out DIR]       cook only those, patch the skeleton GUID, pack an IoStore mod
  ajdev.py test PlNN MOVE [...]                        run your own in-game test command (AJDEV_TEST_CMD) on the pak
  ajdev.py baseline [--reset]                          re-record the baseline (what `ship` treats as unchanged)

Settings come from the environment, or from KEY=VALUE lines in the file named by AJDEV_CONFIG
(see ajdev.env.example). Nothing here contains or downloads game files: `fetch` reads your own install
through your own CUE4Parse CLI (fmcli).
"""
import argparse
import hashlib
import json
import os
import shlex
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
SKELETON = '/Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Skeleton'


# ---------------------------------------------------------------- settings
def load_cfg():
    cfg = {}
    f = os.environ.get('AJDEV_CONFIG')
    if f:
        for line in Path(f).read_text().splitlines():
            line = line.strip()
            if line and not line.startswith('#') and '=' in line:
                k, v = line.split('=', 1)
                cfg[k.strip()] = os.path.expandvars(v.strip().strip('"'))
    for k, v in os.environ.items():
        if k.startswith('AJDEV_'):
            cfg[k] = v
    cfg.setdefault('AJDEV_SKELETON', SKELETON)
    cfg.setdefault('AJDEV_PLATFORM', 'Linux' if sys.platform.startswith('linux') else 'Windows')
    cfg.setdefault('AJDEV_EDITOR_MEM', '12G')
    cfg.setdefault('AJDEV_TOOL_MEM', '6G')
    cfg.setdefault('AJDEV_PATCH_GUID', str(HERE.parent.parent / 'anim' / 'patch_skeleton_guid.py'))
    return cfg


C = load_cfg()


def need(*keys):
    miss = [k for k in keys if not C.get(k)]
    if miss:
        sys.exit('ajdev: set %s (environment or AJDEV_CONFIG file)' % ', '.join(miss))
    return [C[k] for k in keys]


def project():
    p = Path(need('AJDEV_PROJECT')[0])
    return p, p.parent / 'Content'


def work():
    w = Path(need('AJDEV_WORK')[0])
    w.mkdir(parents=True, exist_ok=True)
    return w


def capped(cmd, mem):
    """Run under a memory cap on Linux (systemd user scope), with low CPU priority."""
    if sys.platform.startswith('linux') and shutil.which('systemd-run') and mem:
        return ['systemd-run', '--user', '--scope', '-q', '-p', 'MemoryMax=' + mem, '-p', 'MemorySwapMax=0',
                'nice', '-n', '10'] + cmd
    return cmd


def log(*a):
    print(time.strftime('%H:%M:%S'), *a, flush=True)


# ---------------------------------------------------------------- fetch
def fmcli(*args, check=True):
    cmd = shlex.split(need('AJDEV_FMCLI')[0]) + list(args) + ['--dir', need('AJDEV_PAKS')[0]]
    r = subprocess.run(capped(cmd, C['AJDEV_TOOL_MEM']), capture_output=True, text=True)
    tail = (r.stdout + r.stderr).strip().splitlines()[-1:] or ['']
    if r.returncode and not check:
        return None, tail[0]
    if r.returncode:
        sys.exit('ajdev: fmcli failed (%d): %s' % (r.returncode, tail[0][:300]))
    return r.stdout, tail[0]


def game_path(asset):
    """/Game/A/B.C or /Game/A/B -> HeroGame/Content/A/B"""
    a = asset.split('.', 1)[0]
    return 'HeroGame/Content/' + a[len('/Game/'):]


def walk_refs(x, out):
    if isinstance(x, dict):
        if 'ObjectPath' in x and 'ObjectName' in x:
            out.append((x['ObjectName'].split("'")[0], x['ObjectPath'].rsplit('.', 1)[0]))
        for v in x.values():
            walk_refs(v, out)
    elif isinstance(x, list):
        for v in x:
            walk_refs(v, out)


def cmd_fetch(a):
    pl = a.fighter
    w = work() / pl
    js, ex = w / 'json', w / 'export'
    anim = 'HeroGame/Content/Character/Player/%s/Animation' % pl
    log('montage json', anim + '/' + a.moves)
    _, t = fmcli('json', '%s/%s.uasset' % (anim, a.moves), '-o', str(js))
    log(t)
    mons, seqs, other, skipped = [], set(), {}, []
    for f in sorted((js / anim).glob('AM_*.json')):
        d = json.load(open(f))
        m = next((e for e in d if e['Type'] == 'AnimMontage'), None)
        if not m:
            continue
        segs = [sg for st in m['Properties'].get('SlotAnimTracks', []) for sg in st['AnimTrack']['AnimSegments']]
        if any(not sg.get('AnimReference') for sg in segs):
            skipped.append(f.stem)   # empty segment: the builder can't rebuild it yet
            continue
        refs = []
        walk_refs(d, refs)
        own = '/Game/' + str(f.relative_to(js / 'HeroGame/Content').with_suffix(''))
        for cls, p in refs:
            if p == own or cls == 'Skeleton':
                continue
            if cls == 'AnimSequence':
                seqs.add(p)
            else:
                other[p] = cls
        mons.append({'json': str(f), 'name': m['Name'], 'dest': own})
    log('%d montages, %d clips, %d other refs, %d skipped (empty segment): %s' %
        (len(mons), len(seqs), len(other), len(skipped), ' '.join(skipped[:8])))
    folders = sorted({p.rsplit('/', 1)[0] for p in seqs})
    for fo in folders:   # one folder per call: a whole fighter at once runs out of memory
        out, t = fmcli('export', game_path(fo) + '/*', '-o', str(ex), '--mesh', 'ueformat', '--no-json', check=False)
        out2, t2 = fmcli('json', game_path(fo) + '/*', '-o', str(js), check=False) if out is not None else (None, '')
        if out is None or out2 is None:
            # a big folder can still run out of memory: fall back to one clip per call (slower: one mount each)
            mine = sorted(p for p in seqs if p.rsplit('/', 1)[0] == fo)
            log(fo, '| too big for one call (%s); exporting %d clips one by one' % (t or t2, len(mine)))
            for p in mine:
                fmcli('export', game_path(p) + '.uasset', '-o', str(ex), '--mesh', 'ueformat', '--no-json')
                fmcli('json', game_path(p) + '.uasset', '-o', str(js))
            continue
        log(fo, '|', t, '|', t2)
    anims = []
    for p in sorted(seqs):
        f = ex / (game_path(p) + '.ueanim')
        j = js / (game_path(p) + '.json')
        if not f.exists():
            log('WARNING no clip exported for', p)
            continue
        anims.append({'file': str(f), 'json': str(j) if j.exists() else '', 'dest': p.rsplit('/', 1)[0],
                      'name': p.rsplit('/', 1)[1]})
    cost = a.costume
    mesh_asset = '/Game/Character/Player/%s/Model/%s_%s/Mesh/SK_%s_%s' % (pl, pl, cost, pl.lower(), cost)
    _, t = fmcli('export', game_path(mesh_asset) + '.uasset', '-o', str(ex), '--mesh', 'ueformat', '--no-json')
    log('mesh', t)
    mf = ex / (game_path(mesh_asset) + '.uemodel')
    # the shared skeleton: its game GUID (for ship), and the mesh that makes it in a fresh project (import)
    skel = C['AJDEV_SKELETON']
    _, t = fmcli('json', game_path(skel) + '.uasset', '-o', str(js))
    sj = js / (game_path(skel) + '.json')
    game_guid = next((e.get('Guid') for e in json.load(open(sj)) if e.get('Type') == 'Skeleton'), None) if sj.exists() else None
    log('skeleton GUID (game):', game_guid or 'not found: set AJDEV_SKEL_TO by hand')
    smesh = skel[:-len('_Skeleton')] if skel.endswith('_Skeleton') else None
    sf = None
    if smesh and smesh != mesh_asset:
        fmcli('export', game_path(smesh) + '.uasset', '-o', str(ex), '--mesh', 'ueformat', '--no-json')
        sf = ex / (game_path(smesh) + '.uemodel')
    elif smesh:
        sf = mf
    man = {'fighter': pl, 'skeleton': skel, 'skeleton_guid_game': game_guid,
           'skeleton_mesh': {'file': str(sf), 'dest': smesh.rsplit('/', 1)[0], 'name': smesh.rsplit('/', 1)[1]}
           if sf and sf.exists() else None,
           'mesh': {'file': str(mf), 'dest': mesh_asset.rsplit('/', 1)[0], 'name': mesh_asset.rsplit('/', 1)[1]}
           if mf.exists() else None,
           'anims': anims, 'montages': mons,
           'refs': [{'cls': c, 'path': p} for p, c in sorted(other.items())]}
    (w / 'manifest.json').write_text(json.dumps(man, indent=1))
    log('wrote', w / 'manifest.json')


# ---------------------------------------------------------------- editor runs
def run_editor(script, env, logname):
    eng = need('AJDEV_ENGINE')[0]
    proj, _ = project()
    lg = work() / logname
    e = dict(os.environ, UEF_SKELETON=C['AJDEV_SKELETON'], **env)
    cmd = [eng, str(proj), '-run=pythonscript', '-script=' + str(script), '-unattended', '-nullrhi', '-nosplash', '-stdout']
    log('editor:', Path(script).name, '(log', lg, ')')
    with open(lg, 'w') as fo:
        rc = subprocess.run(capped(cmd, C['AJDEV_EDITOR_MEM']), env=e, stdout=fo, stderr=subprocess.STDOUT).returncode
    return rc, lg


def guid_raw(g):
    """'A-B-C-D' (four uint32, CUE4Parse / FGuid order) -> the 32 hex digits as the bytes sit in a file"""
    parts = g.split('-')
    if len(parts) != 4:
        return ''
    return b''.join(int(x, 16).to_bytes(4, 'little') for x in parts).hex()


def skel_guids():
    f = work() / 'skeleton_guid.json'
    g = json.loads(f.read_text()) if f.exists() else {}
    return C.get('AJDEV_SKEL_FROM') or g.get('editor'), C.get('AJDEV_SKEL_TO') or g.get('game')


def cmd_import(a):
    w = work() / a.fighter
    man = w / 'manifest.json'
    if not man.exists():
        sys.exit('ajdev: run fetch first (%s missing)' % man)
    res = w / 'import_result.txt'
    res.unlink(missing_ok=True)
    rc, lg = run_editor(HERE / 'ue' / 'ajdev_import.py', {'AJDEV_MANIFEST': str(man), 'AJDEV_RESULT': str(res)},
                        'import_%s.log' % a.fighter)
    txt = res.read_text() if res.exists() else ''
    print('\n'.join(l for l in txt.splitlines() if not l.startswith('  ')) if not a.verbose else txt)
    if 'DONE' not in txt:
        sys.exit('ajdev: import did not finish (editor rc %d, see %s)' % (rc, lg))
    ph = [l.split(' ', 1)[1] for l in txt.splitlines() if l.startswith('placeholder ')]
    eg = next((l.split()[1] for l in txt.splitlines() if l.startswith('skeleton_guid ')), None)
    if eg:
        g = {'editor': guid_raw(eg), 'game': guid_raw(json.loads(man.read_text()).get('skeleton_guid_game') or '')}
        (work() / 'skeleton_guid.json').write_text(json.dumps(g))
        log('skeleton GUID: editor %s -> game %s' % (g['editor'], g['game'] or '?'))
    lossy = {l.split()[1].split('.')[0]: 0 for l in txt.splitlines() if l.startswith('montage ')}   # clean rebuilds
    lossy.update({l.split()[1]: int(l.split()[2]) for l in txt.splitlines() if l.startswith('lossy ')})
    baseline(add_placeholders=ph, lossy=lossy)


def cmd_script(a):
    sc = Path(a.script)
    if not sc.exists():
        sc = HERE / 'ue' / a.script
    env = dict(kv.split('=', 1) for kv in a.set)
    res = work() / (sc.stem + '_result.txt')
    res.unlink(missing_ok=True)
    env['AJDEV_RESULT'] = str(res)
    rc, lg = run_editor(sc, env, sc.stem + '.log')
    txt = res.read_text() if res.exists() else ''
    print(txt.strip())
    if 'DONE' not in txt or txt.startswith('FAIL'):
        sys.exit('ajdev: script failed (editor rc %d, see %s)' % (rc, lg))
    ph = [l.split(' ', 1)[1] for l in txt.splitlines() if l.startswith('placeholder ')]
    if ph:   # e.g. mark_placeholder.py: record them without re-baselining the other files
        bl = load_bl()
        bl['placeholders'] = sorted(set(bl['placeholders']) | set(ph))
        bl_path().write_text(json.dumps(bl, indent=0))
        log('baseline: +%d placeholders' % len(ph))


# ---------------------------------------------------------------- baseline / status
def content_files():
    _, content = project()
    for p in content.rglob('*'):
        if p.suffix in ('.uasset', '.umap') and p.is_file():
            yield p


def asset_of(p):
    _, content = project()
    return '/Game/' + str(p.relative_to(content).with_suffix(''))


def h(p):
    return hashlib.sha1(p.read_bytes()).hexdigest()


def bl_path():
    return work() / 'baseline.json'


def load_bl():
    f = bl_path()
    return json.loads(f.read_text()) if f.exists() else {'files': {}, 'placeholders': []}


def baseline(add_placeholders=(), lossy=None, reset=False):
    bl = {'files': {}, 'placeholders': []} if reset else load_bl()
    bl.setdefault('lossy', {}).update(lossy or {})
    bl['lossy'] = {k: v for k, v in bl['lossy'].items() if v}
    bl['files'] = {asset_of(p): h(p) for p in content_files()}
    bl['placeholders'] = sorted(set(bl['placeholders']) | set(add_placeholders))
    bl_path().write_text(json.dumps(bl, indent=0))
    log('baseline: %d assets (%d placeholders)' % (len(bl['files']), len(bl['placeholders'])))


def changed():
    bl = load_bl()
    if not bl['files']:
        sys.exit('ajdev: no baseline yet (run import or baseline)')
    out = []
    for p in content_files():
        a = asset_of(p)
        old = bl['files'].get(a)
        if old is None:
            out.append(('new', a))
        elif old != h(p):
            out.append(('changed', a))
    return sorted(out, key=lambda x: x[1]), bl


def cmd_status(a):
    ch, bl = changed()
    for k, x in ch:
        note = '   <- placeholder! do not ship' if x in bl['placeholders'] else ''
        if bl.get('lossy', {}).get(x):
            note = '   (rebuilt without %d game fields)' % bl['lossy'][x]
        print('%-8s %s%s' % (k, x, note))
    print('%d to ship' % len(ch))


def cmd_baseline(a):
    baseline(reset=a.reset)


# ---------------------------------------------------------------- ship
def cmd_ship(a):
    ch, bl = changed()
    pk = [x for _, x in ch]
    if a.only:
        pk = [x for x in pk if any(x.startswith(o.rstrip('/')) for o in a.only)]
    bad = [x for x in pk if x in bl['placeholders']]
    if bad:
        sys.exit('ajdev: these are stand-ins for game assets; shipping them would replace the real ones:\n  ' + '\n  '.join(bad)
                 + '\n(revert them, or `ajdev.py baseline` if you really meant to edit them)')
    if not pk:
        sys.exit('ajdev: nothing changed since the baseline')
    for x in pk:
        n = bl.get('lossy', {}).get(x)
        log('ship', x, '(WARNING rebuilt without %d game fields; see import log)' % n if n else '')
    eng = need('AJDEV_ENGINE')[0]
    proj, _ = project()
    w = work()
    cooked = w / 'cooked'
    plat = C['AJDEV_PLATFORM']
    cmd = [eng, str(proj), '-run=cook', '-targetplatform=' + plat, '-PACKAGE=' + '+'.join(pk), '-cooksinglepackagenorefs',
           '-iterate', '-OutputDir=' + str(cooked), '-unattended', '-nullrhi', '-nosplash', '-stdout']
    lg = w / 'cook.log'
    log('cooking %d packages for %s (log %s)' % (len(pk), plat, lg))
    with open(lg, 'w') as fo:
        rc = subprocess.run(capped(cmd, C['AJDEV_EDITOR_MEM']), env=dict(os.environ, UEF_SKELETON=C['AJDEV_SKELETON']),
                            stdout=fo, stderr=subprocess.STDOUT).returncode
    errs = [l for l in lg.read_text(errors='replace').splitlines() if ': Error:' in l]
    log('cook rc', rc, 'errors', len(errs))
    for l in errs[:10]:
        print('  ', l[:300])
    if rc or errs:
        sys.exit('ajdev: cook failed')
    name = a.name
    st = w / 'stage'
    shutil.rmtree(st, ignore_errors=True)
    croot = cooked / 'HeroGame' / 'Content'
    n = 0
    for x in pk:
        rel = x[len('/Game/'):]
        got = 0
        for ext in ('.uasset', '.umap', '.uexp', '.ubulk', '.uptnl'):
            s = croot / (rel + ext)
            if s.exists():
                d = st / 'legacy' / 'HeroGame' / 'Content' / (rel + ext)
                d.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(s, d)
                got += 1
        if not got:
            sys.exit('ajdev: %s was not in the cook output (%s)' % (x, croot))
        n += got
    log('staged %d files' % n)
    gf, gt = skel_guids()
    if gf and gt and gf != gt:
        r = subprocess.run([sys.executable, C['AJDEV_PATCH_GUID'], 'patch', str(st / 'legacy'), '--from', gf,
                            '--to', gt, '--min', '0'], capture_output=True, text=True)
        log('skeleton GUID:', (r.stdout + r.stderr).strip().splitlines()[-1:] or ['?'])
        if r.returncode:
            sys.exit('ajdev: GUID patch failed: ' + r.stderr[-400:])
    else:
        log('WARNING skeleton GUIDs unknown (run import, or set AJDEV_SKEL_FROM/AJDEV_SKEL_TO): the game will warn about each asset')
    out = Path(a.out or (w / 'pak'))
    out.mkdir(parents=True, exist_ok=True)
    utoc = out / (name + '.utoc')
    retoc = need('AJDEV_RETOC')[0]
    r = subprocess.run(capped([retoc, 'to-zen', '--version', 'UE5_4', str(st / 'legacy'), str(utoc)], C['AJDEV_TOOL_MEM']),
                       capture_output=True, text=True)
    if r.returncode:
        sys.exit('ajdev: retoc failed: ' + (r.stdout + r.stderr)[-400:])
    if C.get('AJDEV_SIG'):
        shutil.copy2(C['AJDEV_SIG'], out / (name + '.sig'))
    for f in sorted(out.glob(name + '.*')):
        log('wrote', f, f.stat().st_size)
    (out / (name + '.contents.txt')).write_text('\n'.join(pk) + '\n')


# ---------------------------------------------------------------- open / test
def cmd_open(a):
    eng = Path(need('AJDEV_ENGINE')[0])
    gui = Path(C.get('AJDEV_EDITOR_GUI') or str(eng).replace('UnrealEditor-Cmd', 'UnrealEditor'))
    proj, _ = project()
    e = dict(os.environ, UEF_SKELETON=C['AJDEV_SKELETON'])
    log('opening', proj)
    subprocess.Popen([str(gui), str(proj)], env=e, start_new_session=True,
                     stdout=open(work() / 'editor_gui.log', 'w'), stderr=subprocess.STDOUT)


def cmd_test(a):
    t = need('AJDEV_TEST_CMD')[0]
    pak = Path(a.pak or (work() / 'pak' / 'zzz_AJDev_P.utoc'))
    env = dict(os.environ, AJDEV_PAK=str(pak), AJDEV_FIGHTER=a.fighter, AJDEV_MOVES=' '.join(a.moves))
    sys.exit(subprocess.run(shlex.split(t) + [a.fighter] + a.moves, env=env).returncode)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sp = ap.add_subparsers(dest='cmd', required=True)
    p = sp.add_parser('fetch')
    p.add_argument('fighter')
    p.add_argument('--moves', default='AM_*', help='montage name glob in PlNN/Animation (default AM_*)')
    p.add_argument('--costume', default='001')
    p = sp.add_parser('import')
    p.add_argument('fighter')
    p.add_argument('-v', '--verbose', action='store_true')
    sp.add_parser('open')
    p = sp.add_parser('script', help='run an editor Python script headless (ue/NAME or a path) with KEY=VALUE settings')
    p.add_argument('script')
    p.add_argument('set', nargs='*')
    sp.add_parser('status')
    p = sp.add_parser('baseline')
    p.add_argument('--reset', action='store_true')
    p = sp.add_parser('ship')
    p.add_argument('--name', default='zzz_AJDev_P')
    p.add_argument('--out')
    p.add_argument('--only', nargs='*', help='ship only changed assets under these /Game/ paths')
    p = sp.add_parser('test')
    p.add_argument('fighter')
    p.add_argument('moves', nargs='+')
    p.add_argument('--pak')
    a = ap.parse_args()
    {'fetch': cmd_fetch, 'import': cmd_import, 'open': cmd_open, 'status': cmd_status, 'baseline': cmd_baseline,
     'ship': cmd_ship, 'test': cmd_test, 'script': cmd_script}[a.cmd](a)


if __name__ == '__main__':
    main()
