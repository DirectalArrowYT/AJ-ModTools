#!/usr/bin/env python3
"""Phase 0 spike: count what AJ's effects use, to size Moveset Studio's effect renderer.

For every Niagara (NS_*) and Cascade (P_*/PS_*) system under the given Content folders, export JSON with
fmcli one folder at a time (deleted after reading) and count: CPU vs GPU emitters, renderer types, data
interfaces and the VM external functions the bytecode calls, Cascade module types, materials.

usage: fx_census.py --list ls.txt [--fmcli PATH] [--work DIR] [--memmax 6G] [--prefix HeroGame/Content/Effect/]
  ls.txt = output of `fmcli aj ls` (every path in the game). Writes census.json in --work and prints a summary.
"""
import argparse, collections, json, os, re, shutil, subprocess, sys
from pathlib import Path

C = collections.Counter


def fmcli(a, *args):
    cmd = [a.fmcli, a.game, *args]
    if a.memmax and shutil.which('systemd-run'):
        cmd = ['systemd-run', '--user', '--scope', '-q', '-p', 'MemoryMax=' + a.memmax] + cmd
    return subprocess.run(cmd, capture_output=True, text=True).returncode


def first_json(path):
    s = Path(path).read_text(encoding='utf-8-sig', errors='replace')
    try: return json.JSONDecoder().raw_decode(s)[0]
    except json.JSONDecodeError: return None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--list', required=True); ap.add_argument('--fmcli', default=os.environ.get('FMCLI', 'fmcli'))
    ap.add_argument('--game', default='aj'); ap.add_argument('--work', default='fx_census'); ap.add_argument('--memmax', default='6G')
    ap.add_argument('--prefix', default='HeroGame/Content/Effect/')
    a = ap.parse_args(); work = Path(a.work); work.mkdir(parents=True, exist_ok=True)
    rx = re.compile(r'/(NS|P|PS)_[^/]*\.uasset$')
    dirs = sorted({p.rsplit('/', 1)[0] for p in open(a.list).read().split() if p.startswith(a.prefix) and rx.search(p)})
    k = dict(systems=C(), emitters=C(), renderers=C(), dis=C(), extfn=C(), cascade_modules=C(), cascade_types=C(),
             materials=set(), bytecode_bytes=0, scripts=C(), failed=[], gpu_systems=C())
    for i, d in enumerate(dirs):
        out = work / 'batch'; shutil.rmtree(out, ignore_errors=True)
        for pat in ('NS_*', 'P_*', 'PS_*'):
            fmcli(a, 'json', f'{d}/{pat}', '-o', str(out))
        for f in out.rglob('*.json'):
            j = first_json(f)
            if not isinstance(j, list): k['failed'].append(str(f.relative_to(out))); continue
            types = [e.get('Type') for e in j]
            if 'NiagaraSystem' in types: k['systems']['niagara'] += 1
            elif 'ParticleSystem' in types: k['systems']['cascade'] += 1
            else: continue
            gpu = False
            for e in j:
                t = e.get('Type', ''); p = e.get('Properties', {}) or {}
                if 'RendererProperties' in t: k['renderers'][t] += 1
                if t.startswith('ParticleModule'): k['cascade_modules'][t] += 1
                if t.startswith('ParticleEmitter') or t.startswith('ParticleSpriteEmitter') or t.startswith('ParticleLODLevel'): k['cascade_types'][t] += 1
                if t == 'NiagaraScript':
                    k['scripts'][p.get('Usage', '?').split('::')[-1]] += 1
                    vm = p.get('CachedScriptVM', {}) or {}
                    bc = (vm.get('ByteCode') or {}).get('Data') or []
                    k['bytecode_bytes'] += len(bc)
                    for di in vm.get('DataInterfaceInfo', []) or []:
                        m = re.search(r"Class'(\w+)'", json.dumps(di.get('Type', di)))
                        k['dis'][m.group(1) if m else '?'] += 1
                    for fn in vm.get('CalledVMExternalFunctions', []) or []:
                        k['extfn'][fn.get('Name', '?')] += 1
                s = json.dumps(p)
                for m in re.finditer(r'"SimTarget": "ENiagaraSimTarget::(\w+)"', s):
                    k['emitters'][m.group(1)] += 1; gpu |= m.group(1) != 'CPUSim'
                for m in re.finditer(r"MaterialInstanceConstant'([^']+)'|Material'([^']+)'", s):
                    k['materials'].add(m.group(1) or m.group(2))
            if gpu: k['gpu_systems'][d.split('/')[3] if d.count('/') > 2 else d] += 1
        print(f'[{i + 1}/{len(dirs)}] {d}: {dict(k["systems"])} emitters {dict(k["emitters"])}', file=sys.stderr, flush=True)
        shutil.rmtree(out, ignore_errors=True)
    k['materials'] = len(k['materials'])
    res = {x: (dict(v.most_common()) if isinstance(v, C) else v) for x, v in k.items()}
    (work / 'census.json').write_text(json.dumps(res, indent=1, ensure_ascii=False))
    for x, v in res.items():
        if isinstance(v, dict): v = dict(list(v.items())[:25])
        print(f'{x}: {v}')


if __name__ == '__main__':
    main()
