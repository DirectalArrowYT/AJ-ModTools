#!/usr/bin/env python3
"""ajdev: a dev loop for All's Justice fighter moves in your own UE 5.4 editor project.

  ajdev.py fetch PlNN [--moves GLOB] [--costume NNN]   export a fighter's montages, clips and mesh from your game
  ajdev.py stage StNNN                                  rebuild a game stage as an editor level (preview only)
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
import re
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


def list_fighters():
    """every PlNN in the paks that has montages"""
    out, _ = fmcli('ls', 'HeroGame/Content/Character/Player/**')
    rx = re.compile(r'Character/Player/(Pl\d+)/Animation/AM_')
    return sorted({m.group(1) for m in map(rx.search, out.splitlines()) if m}, key=lambda x: int(x[2:]))


def cmd_fetch(a):
    fighters = list_fighters() if a.all else a.fighters
    if not fighters:
        sys.exit('ajdev: name a fighter (Pl01 ...) or pass --all')
    if len(fighters) > 1:
        log('fetching %d fighters: %s' % (len(fighters), ' '.join(fighters)))
    bad = []
    for pl in fighters:
        try:
            fetch_one(pl, a.moves, a.costume)
        except SystemExit as e:   # one fighter failing shouldn't stop the batch
            if len(fighters) == 1:
                raise
            log('%s FAILED: %s' % (pl, e))
            bad.append(pl)
    if len(fighters) > 1:
        log('done: %d ok, %d failed %s' % (len(fighters) - len(bad), len(bad), ' '.join(bad)))


def fetch_one(pl, moves, costume):
    w = work() / pl
    js, ex = w / 'json', w / 'export'
    anim = 'HeroGame/Content/Character/Player/%s/Animation' % pl
    log(pl, 'montage json', anim + '/' + moves)
    _, t = fmcli('json', '%s/%s.uasset' % (anim, moves), '-o', str(js))
    log(t)
    mons, seqs, other, skipped = [], set(), {}, []
    for f in sorted((js / anim).glob('AM_*.json')):
        d = json.load(open(f))
        m = next((e for e in d if e['Type'] == 'AnimMontage'), None)
        if not m:
            continue
        segs = [sg for st in m['Properties'].get('SlotAnimTracks', []) for sg in st['AnimTrack']['AnimSegments']]
        if any(not sg.get('AnimReference') for sg in segs):
            skipped.append(f.stem)   # has an empty segment: rebuilt as an empty span, listed for info only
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
    log('%d montages, %d clips, %d other refs, %d with an empty segment (kept as empty spans): %s' %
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
    mesh_asset, mf = fetch_mesh(pl, costume, ex)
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
    look = fetch_look(mesh_asset, js, ex) if mf.exists() else None
    man = {'fighter': pl, 'skeleton': skel, 'skeleton_guid_game': game_guid, 'look': look,
           'skeleton_mesh': {'file': str(sf), 'dest': smesh.rsplit('/', 1)[0], 'name': smesh.rsplit('/', 1)[1]}
           if sf and sf.exists() else None,
           'mesh': {'file': str(mf), 'dest': mesh_asset.rsplit('/', 1)[0], 'name': mesh_asset.rsplit('/', 1)[1]}
           if mf.exists() else None,
           'anims': anims, 'montages': mons,
           'refs': [{'cls': c, 'path': p} for p, c in sorted(other.items())]}
    (w / 'manifest.json').write_text(json.dumps(man, indent=1))
    log('wrote', w / 'manifest.json')
    fetch_overlay(pl)


DUMMY_MESH = 64 * 1024   # some fighters ship 1-material placeholder meshes (a few KB) under the default costume


def fetch_mesh(pl, costume, ex):
    """the fighter's mesh for `costume`; when that one is a cooked placeholder, the first costume with a real mesh"""
    def one(cost):
        a = '/Game/Character/Player/%s/Model/%s_%s/Mesh/SK_%s_%s' % (pl, pl, cost, pl.lower(), cost)
        _, t = fmcli('export', game_path(a) + '.uasset', '-o', str(ex), '--mesh', 'ueformat', '--no-json', check=False)
        f = ex / (game_path(a) + '.uemodel')
        return a, f, (f.stat().st_size if f.exists() else 0), t
    a, f, n, t = one(costume)
    log('mesh', t)
    if n >= DUMMY_MESH:
        return a, f
    out, _ = fmcli('ls', 'HeroGame/Content/Character/Player/%s/Model/*/Mesh/SK_%s_*' % (pl, pl.lower()), check=False)
    costs = sorted({m.group(1) for m in re.finditer(r'/SK_%s_(\d+)\.uasset' % pl.lower(), out or '')} - {costume},
                   key=lambda c: (int(c), c))
    for c in costs:
        a2, f2, n2, _ = one(c)
        if n2 >= DUMMY_MESH:
            log('mesh: costume %s is a placeholder (%d bytes); using costume %s' % (costume, n, c))
            return a2, f2
    log('WARNING mesh: no costume of %s has a real mesh; keeping %s' % (pl, costume))
    return a, f


TEX_PARAMS = ('ColorTexture', 'BaseColor', 'TexBC', '0_BaseColor')   # fighters, then stage materials


def mat_params(js, path, depth=0):
    """(ColorTexture path, ShadowColor) of a material instance, following its parents a few steps"""
    j = js / (game_path(path) + '.json')
    if not j.exists():
        if fmcli('json', game_path(path) + '.uasset', '-o', str(js), check=False)[0] is None:
            return None, None
    e = next((x for x in load_json(j) if x.get('Type', '').startswith('MaterialInstance')), None)
    if not e:
        return None, None
    pr = e.get('Properties', {})
    tex = next((t.get('ParameterValue', {}).get('ObjectPath', '').rsplit('.', 1)[0]
                for t in pr.get('TextureParameterValues', [])
                if t['ParameterInfo']['Name'] in TEX_PARAMS and t.get('ParameterValue')), None)
    sh = next((t.get('ParameterValue') for t in pr.get('VectorParameterValues', [])
               if t['ParameterInfo']['Name'] == 'ShadowColor'), None)
    parent = (pr.get('Parent') or {}).get('ObjectPath', '').rsplit('.', 1)[0]
    if (not tex or not sh) and parent.startswith('/Game/') and depth < 3:
        ptex, psh = mat_params(js, parent, depth + 1)
        tex, sh = tex or ptex, sh or psh
    return tex, sh


def load_json(p):
    try:
        return json.load(open(p, encoding='utf-8-sig'))
    except (OSError, ValueError):
        return []


def fetch_look(mesh_asset, js, ex):
    """the mesh's material slots -> each slot's base color texture (exported as PNG) and shadow tint. import makes
    simple preview materials from these, so the fighter isn't grey in the editor. Preview only: never shipped."""
    fmcli('json', game_path(mesh_asset) + '.uasset', '-o', str(js), check=False)
    e = next((x for x in load_json(js / (game_path(mesh_asset) + '.json')) if x.get('Type') == 'SkeletalMesh'), None)
    if not e:
        log('look: no mesh json; the preview stays grey')
        return None
    slots = [((m.get('Material') or {}).get('ObjectPath') or '').rsplit('.', 1)[0] for m in e.get('SkeletalMaterials', [])]
    names = [m.get('MaterialSlotName') or '' for m in e.get('SkeletalMaterials', [])]
    cv_slots(mesh_asset, slots, names)
    mats, texs = fetch_materials(slots, js, ex)
    log('look: %d slots, %d materials, %d with a texture' % (len(slots), len(mats),
                                                            sum(1 for m in mats if m['color_texture'])))
    return {'slots': slots, 'slot_names': names, 'materials': mats, 'textures': texs}


def cv_slots(mesh_asset, slots, names):
    """slots named MII_<Pl><costume>_<part>_CV are empty in the cooked mesh: the game sets them from the chosen color
    variant at run time. Fill them from the first variant that has the part (Pl02_100 -> Pl02_101/Mat/MII_Pl02101_body)."""
    m = re.match(r'/Game/Character/Player/(Pl\d+)/Model/\1_(\d+)/', mesh_asset)
    want = [i for i, (p, n) in enumerate(zip(slots, names)) if not p and n.endswith('_CV')]
    if not m or not want:
        return
    pl, cost = m.groups()
    out, _ = fmcli('ls', 'HeroGame/Content/Character/Player/%s/Model/*/Mat/MII_*' % pl, check=False)
    have = {x.rsplit('/', 1)[1][:-len('.uasset')]: x for x in (out or '').split() if x.endswith('.uasset')}
    n = 0
    for i in want:
        part = names[i][:-len('_CV')].split('_', 2)[-1]          # MII_Pl02100_body_CV -> body
        for v in range(int(cost) + 1, int(cost) + 10):
            k = 'MII_%s%0*d_%s' % (pl, len(cost), v, part)
            if k in have:
                slots[i] = '/Game/' + have[k][len('HeroGame/Content/'):-len('.uasset')]
                n += 1
                break
    log('look: %d of %d color-variant slots filled from the first variant' % (n, len(want)))


def fetch_materials(paths, js, ex):
    """material instance paths -> ([{path, color_texture, shadow}], [{file, dest, name}]): each one's base color
    texture (exported as PNG) and shadow tint, for the editor's preview materials"""
    folders = sorted({p.rsplit('/', 1)[0] for p in paths if p})
    for fo in folders:   # one call per folder is much faster than one per material
        fmcli('json', game_path(fo) + '/*', '-o', str(js), check=False)
    mats = {}
    for p in sorted(set(filter(None, paths))):
        tex, sh = mat_params(js, p)
        mats[p] = {'path': p, 'color_texture': tex, 'shadow': [sh.get(c, 1.0) for c in 'RGB'] if sh else None}
    texs = []
    for t in sorted({m['color_texture'] for m in mats.values() if m['color_texture']}):
        f = ex / (game_path(t) + '.png')
        if not f.exists():
            fmcli('export', game_path(t) + '.uasset', '-o', str(ex), '--tex', 'png', '--no-json', check=False)
        if f.exists():
            texs.append({'file': str(f), 'dest': t.rsplit('/', 1)[0], 'name': t.rsplit('/', 1)[1]})
    have = {'%s/%s' % (t['dest'], t['name']) for t in texs}
    for m in mats.values():
        if m['color_texture'] not in have:
            m['color_texture'] = None
    return list(mats.values()), texs


def fetch_overlay(pl):
    """the fighter's DB JSON (hitboxes, capsule, projectiles) -> work/PlNN/overlay.json for the editor overlay"""
    import overlay
    w = work() / pl
    db = 'HeroGame/Content/DB/Character/Player/%s' % pl
    out, t = fmcli('raw', db + '/**', '-o', str(w / 'db'), check=False)
    if out is None:
        log('overlay: no DB data (%s); the preview will show no hitboxes' % t)
        return
    anim = w / 'json' / ('HeroGame/Content/Character/Player/%s/Animation' % pl)
    ov = overlay.build(pl, w / 'db' / db, [(f.stem, f) for f in sorted(anim.glob('AM_*.json'))])
    (w / 'overlay.json').write_text(json.dumps(ov, indent=1, ensure_ascii=False))
    log('overlay: %d attacks, %d montages mapped, capsule %s' % (len(ov['attacks']), len(ov['montages']), ov['capsule']))


# ---------------------------------------------------------------- editor runs
def run_editor(script, env, logname):
    eng = need('AJDEV_ENGINE')[0]
    proj, _ = project()
    lg = work() / logname
    e = dict(os.environ, UEF_SKELETON=C['AJDEV_SKELETON'], AJDEV_UE_DIR=str(HERE / 'ue'), **env)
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


def registry_env(w, man):
    """The shared-skeleton registry (AJDEV_SKELETON_REGISTRY, see skeleton_registry.py): refuse files with
    unregistered bones before the editor starts, and give the editor the files it syncs the stand-in skeleton to."""
    if not C.get('AJDEV_SKELETON_REGISTRY'):
        log('WARNING AJDEV_SKELETON_REGISTRY is not set: the stand-in skeleton is not synced and bones are not checked')
        return {}
    os.environ['AJDEV_SKELETON_REGISTRY'] = C['AJDEV_SKELETON_REGISTRY']
    import skeleton_registry as sr
    m = json.loads(man.read_text())
    files = [it['file'] for it in m.get('anims', [])] + [x['file'] for x in (m.get('mesh'), m.get('skeleton_mesh')) if x]
    bad = sr.unregistered([f for f in files if str(f).endswith(('.ueanim', '.uemodel')) and Path(f).exists()])
    if bad:
        sys.exit('ajdev: refusing the import; these bones are neither vanilla nor in the skeleton registry:\n' +
                 '\n'.join('  unregistered bone %s in %s: request it in the registry' % (n, p) for p, ns in bad.items() for n in ns))
    exp, add, hdr = sr.write_spec(w / 'skeleton_registry')
    log('skeleton registry v%s: %d files checked, stand-in sync files in %s' % (hdr['registry_version'], len(files), exp.parent))
    return {'AJDEV_SKELETON_EXPECTED': str(exp), 'AJDEV_SKELETON_ADD': str(add)}


def cmd_import(a):
    w = work() / a.fighter
    man = w / 'manifest.json'
    if not man.exists():
        sys.exit('ajdev: run fetch first (%s missing)' % man)
    res = w / 'import_result.txt'
    res.unlink(missing_ok=True)
    env = {'AJDEV_MANIFEST': str(man), 'AJDEV_RESULT': str(res)}
    env.update(registry_env(w, man))
    rc, lg = run_editor(HERE / 'ue' / 'ajdev_import.py', env, 'import_%s.log' % a.fighter)
    txt = res.read_text() if res.exists() else ''
    print('\n'.join(l for l in txt.splitlines() if not l.startswith('  ')) if not a.verbose else txt)
    if 'DONE' not in txt:
        sys.exit('ajdev: import did not finish (editor rc %d, see %s)' % (rc, lg))
    if any(l.startswith('FAIL skeleton') for l in txt.splitlines()):
        sys.exit('ajdev: the stand-in skeleton is not vanilla + registry (see the FAIL skeleton lines); fix it before '
                 'shipping anything')
    ph = [l.split(' ', 1)[1] for l in txt.splitlines() if l.startswith('placeholder ')]
    eg = next((l.split()[1] for l in txt.splitlines() if l.startswith('skeleton_guid ')), None)
    if eg:
        g = {'editor': guid_raw(eg), 'game': guid_raw(json.loads(man.read_text()).get('skeleton_guid_game') or '')}
        (work() / 'skeleton_guid.json').write_text(json.dumps(g))
        log('skeleton GUID: editor %s -> game %s' % (g['editor'], g['game'] or '?'))
    lossy = {l.split()[1].split('.')[0]: 0 for l in txt.splitlines() if l.startswith('montage ')}   # clean rebuilds
    lossy.update({l.split()[1]: int(l.split()[2]) for l in txt.splitlines() if l.startswith('lossy ')})
    baseline(add_placeholders=ph, lossy=lossy)
    install_overlay(a.fighter)


def install_overlay(pl):
    src = work() / pl / 'overlay.json'
    if not src.exists():
        return
    proj, _ = project()
    dst = proj.parent / 'Saved' / 'AJDev' / ('overlay_%s.json' % pl)
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dst)
    log('overlay data ->', dst)


def cmd_look(a):
    """preview materials for a fighter that is already imported: fetch its textures, make the materials, set them"""
    w = work() / a.fighter
    man = w / 'manifest.json'
    if not man.exists():
        sys.exit('ajdev: run fetch first (%s missing)' % man)
    m = json.loads(man.read_text())
    if not m.get('mesh'):
        sys.exit('ajdev: no fighter mesh in the manifest')
    mesh = '%s/%s' % (m['mesh']['dest'], m['mesh']['name'])
    m['look'] = fetch_look(mesh, w / 'json', w / 'export')
    man.write_text(json.dumps(m, indent=1))
    res = w / 'look_result.txt'
    res.unlink(missing_ok=True)
    env = {'AJDEV_MANIFEST': str(man), 'AJDEV_RESULT': str(res), 'AJDEV_LOOK_ONLY': '1'}
    env.update(registry_env(w, man))
    rc, lg = run_editor(HERE / 'ue' / 'ajdev_import.py', env, 'look_%s.log' % a.fighter)
    txt = res.read_text() if res.exists() else ''
    print('\n'.join(l for l in txt.splitlines() if not l.startswith(('placeholder', '  '))))
    if 'DONE' not in txt:
        sys.exit('ajdev: look did not finish (editor rc %d, see %s)' % (rc, lg))
    ph = [l.split(' ', 1)[1] for l in txt.splitlines() if l.startswith('placeholder ')]
    baseline(add_placeholders=ph, only=set(ph) | {mesh})


def cmd_stage(a):
    """a game stage -> an editor level (/Game/AJDev/Stages/<name>) with its meshes, placed, and preview materials"""
    import stage
    st = a.stage
    lvl = a.level or '/Game/Stage/%s/%s' % (st, st)
    w = work() / 'stages' / st
    js, ex = w / 'json', w / 'export'

    def load_pkg(p, ext='.uasset'):
        if not p or not p.startswith('/Game/'):
            return None
        j = js / (game_path(p) + '.json')
        if not j.exists():
            fmcli('json', game_path(p) + ext, '-o', str(js), check=False)
        return load_json(j) or None

    root = load_pkg(lvl, '.umap')
    if not root:
        sys.exit('ajdev: no level %s in the paks (try --level /Game/...)' % lvl)
    levels = [lvl] + ([] if a.no_sublevels else stage.sublevels(root))
    places, lights = [], []
    for lv in levels:
        exps = root if lv == lvl else load_pkg(lv, '.umap')
        if not exps:
            log('stage: sublevel %s not found' % lv)
            continue
        r = stage.flatten(exps, load_pkg)
        folder = lv.rsplit('/', 1)[1]
        for m in r['meshes']:
            if a.hidden or not m['hidden']:
                places.append(dict(m, folder=folder))
        lights += r['lights']
        log('stage: %s: %d meshes (%d hidden%s), %d lights%s' % (
            folder, len(r['meshes']), sum(m['hidden'] for m in r['meshes']), '' if a.hidden else ', skipped',
            len(r['lights']), ''.join(', %d %s' % (v, k) for k, v in r['skipped'].items())))
    meshes = []
    for mp in sorted({p['mesh'] for p in places}):
        f = ex / (game_path(mp) + '.uemodel')
        if not f.exists():
            fmcli('export', game_path(mp) + '.uasset', '-o', str(ex), '--mesh', 'ueformat', '--no-json', check=False)
        e = next((x for x in (load_pkg(mp) or []) if x.get('Type') == 'StaticMesh'), None)
        if not f.exists() or not e:
            log('stage: WARNING mesh %s did not export' % mp)
            continue
        sm = e.get('StaticMaterials') or e.get('Properties', {}).get('StaticMaterials') or []
        meshes.append({'path': mp, 'file': str(f),
                       'slots': [stage.game_path(m.get('MaterialInterface') or {}) for m in sm],
                       'slot_names': [m.get('MaterialSlotName') or '' for m in sm]})
    mats, texs = fetch_materials([m for x in meshes for m in x['slots']] + [m for p in places for m in p['materials']],
                                 js, ex)
    log('stage: %d placements of %d meshes, %d materials (%d with a texture)' % (
        len(places), len(meshes), len(mats), sum(1 for m in mats if m['color_texture'])))
    dest = '/Game/AJDev/Stages/' + st
    man = w / 'stage.json'
    man.write_text(json.dumps({'stage': st, 'source': lvl, 'level': dest, 'meshes': meshes, 'materials': mats,
                               'textures': texs, 'placements': places, 'lights': lights}, indent=1))
    res = w / 'stage_result.txt'
    res.unlink(missing_ok=True)
    rc, lg = run_editor(HERE / 'ue' / 'ajdev_stage.py', {'AJDEV_MANIFEST': str(man), 'AJDEV_RESULT': str(res)},
                        'stage_%s.log' % st)
    txt = res.read_text() if res.exists() else ''
    print('\n'.join(l for l in txt.splitlines() if not l.startswith(('placeholder', 'mesh '))))
    if 'DONE' not in txt or '\nlevel ' not in '\n' + txt:
        sys.exit('ajdev: stage did not finish (editor rc %d, see %s)' % (rc, lg))
    ph = [l.split(' ', 1)[1] for l in txt.splitlines() if l.startswith('placeholder ')] + [dest]
    baseline(add_placeholders=ph, only=set(ph))
    log('stage: open %s in the editor (ajdev.py open, then File > Open Level)' % dest)


def cmd_overlay(a):
    fetch_overlay(a.fighter)
    install_overlay(a.fighter)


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


def baseline(add_placeholders=(), lossy=None, reset=False, only=None):
    """record the project as unchanged. only: refresh just these assets (keeps your own edits counted as changes)"""
    bl = {'files': {}, 'placeholders': []} if reset else load_bl()
    bl.setdefault('lossy', {}).update(lossy or {})
    bl['lossy'] = {k: v for k, v in bl['lossy'].items() if v}
    if only is None:
        bl['files'] = {asset_of(p): h(p) for p in content_files()}
    else:
        bl['files'].update({asset_of(p): h(p) for p in content_files() if asset_of(p) in only})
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
    # the shared skeleton is never shipped by a mod: one patched copy (zzz_DeluxeSkeleton_9_P) serves everyone
    sk = [x for x in pk if x.lower() == C['AJDEV_SKELETON'].lower() or x.rsplit('/', 1)[-1].lower() == 'sk_pl00_001_skeleton']
    if sk:
        sys.exit('ajdev: refusing to ship the shared skeleton (%s). Bones go through the skeleton registry; revert '
                 'the skeleton or leave it out with --only' % ', '.join(sk))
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
    p = sp.add_parser('fetch', help='export fighters\' montages, clips, mesh and overlay data from the paks')
    p.add_argument('fighters', nargs='*', help='Pl01 Pl02 ...')
    p.add_argument('--all', action='store_true', help='every fighter with montages (about 100; ~300 MB each)')
    p.add_argument('--moves', default='AM_*', help='montage name glob in PlNN/Animation (default AM_*)')
    p.add_argument('--costume', default='001')
    p = sp.add_parser('import')
    p.add_argument('fighter')
    p.add_argument('-v', '--verbose', action='store_true')
    sp.add_parser('open')
    p = sp.add_parser('look', help='preview materials (the game\'s base color textures) for an imported fighter')
    p.add_argument('fighter')
    p = sp.add_parser('stage', help='rebuild a game stage (StNNN) as an editor level to preview moves in')
    p.add_argument('stage', help='St809 ...')
    p.add_argument('--level', help='the level\'s /Game path when it isn\'t /Game/Stage/<stage>/<stage>')
    p.add_argument('--no-sublevels', action='store_true')
    p.add_argument('--hidden', action='store_true', help='also place meshes hidden in game (collision etc.)')
    p = sp.add_parser('overlay', help='refresh only the gameplay overlay data (hitboxes etc.) for a fighter')
    p.add_argument('fighter')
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
    {'fetch': cmd_fetch, 'import': cmd_import, 'open': cmd_open, 'overlay': cmd_overlay, 'look': cmd_look, 'stage': cmd_stage, 'status': cmd_status, 'baseline': cmd_baseline,
     'ship': cmd_ship, 'test': cmd_test, 'script': cmd_script}[a.cmd](a)


if __name__ == '__main__':
    main()
