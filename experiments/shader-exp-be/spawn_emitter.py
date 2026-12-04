"""Spawn a Cascade ParticleSystem in front of the battle camera (GameplayStatics.SpawnEmitterAtLocation via uecall)."""
import math, struct, sys
sys.path[:0] = ["/mnt/ssd/AJBot/server", "/mnt/ssd/AJBot"]
import uewidget as W, uecall as U
from ueprobe import probe
ZOFF = float(sys.argv[4]) if len(sys.argv) > 4 else -100
PS = sys.argv[1]; DIST = float(sys.argv[2]) if len(sys.argv) > 2 else 400; SCALE = float(sys.argv[3]) if len(sys.argv) > 3 else 3
ps = W.load(PS); print("ps", hex(ps), flush=True)
info = probe('''for _, pc in ipairs(FindAllOf("PlayerController") or {}) do local cm = pc.PlayerCameraManager
  if cm and cm:IsValid() then out("cm", string.format("0x%x", cm:GetAddress())) end end return "ok"''', timeout=30)
for cm in [int(l.split()[1], 16) for l in info.splitlines() if l.startswith("cm")]:
    loc = struct.unpack_from("<3d", U.call(cm, "/Script/Engine.PlayerCameraManager:GetCameraLocation"), 0)
    rot = struct.unpack_from("<3d", U.call(cm, "/Script/Engine.PlayerCameraManager:GetCameraRotation"), 0)
    if any(abs(v) > 1 for v in loc): break
p, y = math.radians(rot[0]), math.radians(rot[1])
pos = (loc[0] + DIST*math.cos(p)*math.cos(y), loc[1] + DIST*math.cos(p)*math.sin(y), loc[2] + DIST*math.sin(p) + ZOFF)
parms = struct.pack("<QQ", U.find_first("PlayerController"), ps) + struct.pack("<3d", *pos) + struct.pack("<3d", 0, 0, 0) + struct.pack("<3d", SCALE, SCALE, SCALE) + bytes([1, 0, 1]) + b"\0"*5 + b"\0"*8
c = struct.unpack_from("<Q", U.call(U.cdo("/Script/Engine.GameplayStatics"), "/Script/Engine.GameplayStatics:SpawnEmitterAtLocation", parms), 96)[0]
print("psc", hex(c))
