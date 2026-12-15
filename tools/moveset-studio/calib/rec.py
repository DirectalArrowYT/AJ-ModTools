"""Per-frame recorder for the training-stage calibration (runs on the box,
next to a headless game with ajhook; uses the deployed AJBot read-only).

    python3 rec.py <scenario> [out.jsonl]

Each frame: both active fighters' root location/rotation (memory read of
USceneComponent::RelativeLocation/Rotation) plus the AJBot sampler fields
of their Lua states. Writes numbers only.
"""
import json, os, struct, subprocess, sys, time
sys.path[:0] = ['/mnt/ssd/AJBot/server', '/mnt/ssd/AJBot']
from ajbot.hook import Hook
from ajbot import sampler, pad as P
from ajbot.lockstep import Link

REL = 0x128   # USceneComponent::RelativeLocation (3 doubles), Rotation and Scale3D follow
ROOT = 0x1a0  # AActor::RootComponent (found by scanning a fighter actor for its root pointer)
# projectiles: a UE4SS hook logs each new ProjectileBase actor's address (the game spawns them, no pool);
# rec reads their roots from memory every frame while lockstep holds the game. D: is /mnt/ssd in the sandbox.
PRJLOG = '/mnt/ssd/tmp/simcal/prj.log'
PRJHOOK = r'''
if not _G.__simcal_prj then
  _G.__simcal_prj = true
  NotifyOnNewObject("/Script/BattleModule.ProjectileBase", function(o)
    local f = io.open("D:\\tmp\\simcal\\prj.log", "a")
    if f then f:write(string.format("0x%x %s\n", o:GetAddress(), o:GetClass():GetFName():ToString())) f:close() end
  end)
end
return "hooked"'''

PROBE = r'''
for _, a in ipairs(FindAllOf("Actor") or {}) do
  local nm = a:GetFullName():match("[^.]+$") or ""
  local r = nm:match("^Pl%d%d%a+_%d+$") and a.RootComponent
  if r and r:IsValid() then
    local l = r.RelativeLocation
    out(string.format("%s 0x%x %.1f %.1f %.1f", nm, r:GetAddress(), l.X, l.Y, l.Z))
  end
end'''


def roots():
    env = dict(os.environ, AJ_GAME_DIR=os.environ.get('AJ_GAME_DIR', '/mnt/ssd/Games/AJ-build-24120091'))
    o = subprocess.run([sys.executable, '/mnt/ssd/AJBot/server/ueprobe.py', PROBE], env=env,
                       capture_output=True, text=True, timeout=120).stdout
    act = []
    for ln in o.splitlines():
        t = ln.split()
        if len(t) == 5 and t[1].startswith('0x') and float(t[4]) < 1000:
            act.append((t[0], int(t[1], 16), float(t[3])))
    return act


def newmatch(h):
    """Bakugo x3 vs Bakugo x3 on the gym, manual control, a long round timer."""
    import nextmatch as nm, endless
    nm.TIMER = 5940
    teams, stage = nm.start([2, 2, 2], [2, 2, 2], stage='St809', manual=True)
    time.sleep(5)
    t0 = time.time()
    while not (endless.where() == 'stage' and endless.in_battle()) and time.time() - t0 < 150:
        time.sleep(2)
    changed, missing = nm.set_manual_all(teams)
    if changed:
        nm.start(teams[0], teams[1], stage=stage, manual=True)
        time.sleep(5)
        t0 = time.time()
        while not (endless.where() == 'stage' and endless.in_battle()) and time.time() - t0 < 150:
            time.sleep(2)
    # wait out the intro: until P1 reads Idle
    link = Link(h)
    sampler.install(h, every_pumps=1)
    for _ in range(1200):
        link.step(1)
        if any(r.get('act') == 'Idle' and r.get('active') == 1 and r.get('enemy') == 0
               for r in sampler.snapshot(h).values()):
            break
    link.release()


def probe(src):
    env = dict(os.environ, AJ_GAME_DIR=os.environ.get('AJ_GAME_DIR', '/mnt/ssd/Games/AJ-build-24120091'))
    return subprocess.run([sys.executable, '/mnt/ssd/AJBot/server/ueprobe.py', src], env=env,
                          capture_output=True, text=True, timeout=120).stdout


def readprj(h, actor):
    """A projectile actor's root location, rotation and scale (9 doubles), or None while it has no root."""
    try:
        r = struct.unpack('<Q', bytes.fromhex(h._send('D', f'0x{actor + ROOT:x} 8')))[0]
        if r < 0x10000:
            return None
        return struct.unpack('<9d', bytes.fromhex(h._send('D', f'0x{r + REL:x} 72')))
    except Exception:
        return None


def readloc(h, root):
    b = bytes.fromhex(h._send('D', f'0x{root + REL:x} 48'))
    return struct.unpack('<6d', b)   # x y z pitch yaw roll


class Rec:
    def __init__(self, h, link, pads, act, out):
        self.h, self.link, self.pads, self.act, self.out = h, link, pads, act, out
        self.f = 0
        self.label = ''
        self.bad = 0
        self.prj = None   # [(actor, class, spawn frame)] once the projectile hook is on
        self.prjpos = 0

    def pick(self):
        """Keep the two actors whose ground distance matches the Lua target distance."""
        self.link.release()
        cands = roots()
        self.link = Link(self.h)
        for p in self.pads:
            p.link = self.link
        self.link.pads = self.pads
        self.link.step(1)
        d = sampler.snapshot(self.h)
        d = next((r.get('dist') for r in d.values() if r.get('active') == 1 and r.get('enemy') == 0 and r.get('age', 99) <= 2), None)
        best = None
        for i in range(len(cands)):
            for j in range(i + 1, len(cands)):
                a, b = readloc(self.h, cands[i][1]), readloc(self.h, cands[j][1])
                g = ((a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2) ** 0.5
                e = abs(g - d) if d is not None else 0
                if best is None or e < best[0]:
                    best = (e, [cands[i], cands[j]])
        self.act = best[1] if best else []
        print('actors', self.act, 'err', best and round(best[0], 1), flush=True)
        self.bad = 0

    def mark(self, label):
        if self.bad > 3:
            self.pick()
        self.label = label
        self.out.write(json.dumps({'mark': label, 'f': self.f + 1}) + '\n')
        print(label, flush=True)

    def step(self, n=1, tag=''):
        rows = []
        for _ in range(n):
            self.link.step(1)
            self.f += 1
            snap = sampler.snapshot(self.h)
            row = {'f': self.f, 'tag': tag, 'sc': self.label}
            for i, (nm, root, _) in enumerate(self.act):
                row[f'p{i}'] = [round(v, 3) for v in readloc(self.h, root)]
            for slot, r in snap.items():
                if r.get('active') == 1 and r.get('age', 99) <= 2:
                    k = 's1' if r.get('enemy') == 1 else 's0'
                    row[k] = {x: r[x] for x in r if isinstance(r[x], (int, float)) or x in ('act', 'mont', 'cmd', 'atk', 'anim')}
            if self.prj is not None:
                self.poll_prj(row)
            d = row.get('s0', {}).get('dist')
            if d is not None and len(self.act) == 2:
                a, b = row['p0'], row['p1']
                g = ((a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2) ** 0.5
                if abs(g - d) > 40:
                    self.bad += 1
            self.out.write(json.dumps(row) + '\n')
            rows.append(row)
        return rows


    def poll_prj(self, row):
        try:
            with open(PRJLOG) as f:
                f.seek(self.prjpos)
                for ln in f:
                    t = ln.split()
                    if len(t) == 2:
                        self.prj.append((int(t[0], 16), t[1], self.f))
                self.prjpos = f.tell()
        except FileNotFoundError:
            pass
        out = []
        for k, (a, cls, f0) in enumerate(self.prj):
            # the game pools projectile actors: a free one is parked at z -20000 and reused later
            v = readprj(self.h, a)
            if v is not None and v[2] > -10000:
                out.append([k, cls, f0] + [round(x, 2) for x in v])
        if out:
            row['prj'] = out


def main():
    scen = sys.argv[1]
    outp = sys.argv[2] if len(sys.argv) > 2 and not sys.argv[2].startswith('--') else f'/mnt/ssd/tmp/simcal/{scen}.jsonl'
    h = Hook(timeout=10)
    if '--new' in sys.argv:
        newmatch(h)
    sampler.install(h, every_pumps=1)
    link = Link(h)
    pads = [link.pad(0), link.pad(1)]
    import scenarios
    with open(outp, 'w') as out:
        r = Rec(h, link, pads, [], out)
        if '--prj' in sys.argv:
            link.release()
            print('prj hook', probe(PRJHOOK).strip(), flush=True)
            r.link = Link(h)
            # every actor the hook logged this game session: pooled ones come back without a new log line
            r.prj = []
        r.pick()
        try:
            getattr(scenarios, scen)(r, pads, P)
        finally:
            for p in pads: p.clear()
            r.link.step(1)
            r.link.release()
    print('wrote', outp)


if __name__ == '__main__':
    main()
