"""Spawn a StaticMeshActor showing SM_ShaderTest in front of the battle camera (native uecall)."""
import math, struct, sys
sys.path[:0] = ["/mnt/ssd/AJBot/server", "/mnt/ssd/AJBot"]
import uewidget as W, uecall as U, nextmatch as nm
from ueprobe import probe
MESH = sys.argv[1] if len(sys.argv) > 1 else "/Game/ModTest/Shader/SM_ShaderTest.SM_ShaderTest"
DIST = float(sys.argv[2]) if len(sys.argv) > 2 else 450
YOFF = float(sys.argv[3]) if len(sys.argv) > 3 else 0
mesh = W.load(MESH)
info = probe(r'''
local cls = StaticFindObject("/Script/Engine.StaticMeshActor")
cls:ForEachProperty(function(p) if p:GetFName():ToString() == "StaticMeshComponent" then out("smc", p:GetOffset_Internal()) end end)
for _, pc in ipairs(FindAllOf("PlayerController") or {}) do local cm = pc.PlayerCameraManager
  if cm and cm:IsValid() then out("cm", string.format("0x%x", cm:GetAddress())) end end
return "ok"''', timeout=30)
smc_off = int([l for l in info.splitlines() if l.startswith("smc")][0].split()[1])
cms = [int(l.split()[1], 16) for l in info.splitlines() if l.startswith("cm")]
best = None
for cm in cms:
    loc = struct.unpack_from("<3d", U.call(cm, "/Script/Engine.PlayerCameraManager:GetCameraLocation"), 0)
    rot = struct.unpack_from("<3d", U.call(cm, "/Script/Engine.PlayerCameraManager:GetCameraRotation"), 0)
    print("cam", hex(cm), loc, rot)
    if best is None and any(abs(v) > 1 for v in loc):
        best = (loc, rot)
loc, rot = best
pitch, yaw = math.radians(rot[0]), math.radians(rot[1] + YOFF)
p = (loc[0] + DIST*math.cos(pitch)*math.cos(yaw), loc[1] + DIST*math.cos(pitch)*math.sin(yaw), loc[2] + DIST*math.sin(pitch))
y2 = math.radians(rot[1] + 35) / 2
xf = struct.pack("<4d", 0, 0, math.sin(y2), math.cos(y2)) + struct.pack("<4d", *p, 0) + struct.pack("<4d", 1.2, 1.2, 1.2, 0)
gs = U.cdo("/Script/Engine.GameplayStatics")
ctx = U.find_first("PlayerController")
cls = U.find("/Script/Engine.StaticMeshActor")
parms = struct.pack("<QQ", ctx, cls) + xf + bytes([1]) + b"\0"*7 + struct.pack("<Q", 0) + bytes([0]) + b"\0"*7 + struct.pack("<Q", 0)
a = struct.unpack_from("<Q", U.call(gs, "/Script/Engine.GameplayStatics:BeginDeferredActorSpawnFromClass", parms), 136)[0]
print("actor", hex(a))
U.call(gs, "/Script/Engine.GameplayStatics:FinishSpawningActor", struct.pack("<Q", a) + b"\0"*8 + xf + bytes([0]) + b"\0"*7 + struct.pack("<Q", 0))
c = struct.unpack("<Q", nm.rd(a + smc_off, 8))[0]
print("smc", hex(c))
U.call(c, "/Script/Engine.SceneComponent:SetMobility", bytes([2]))
print("setmesh", U.call(c, "/Script/Engine.StaticMeshComponent:SetStaticMesh", struct.pack("<Q", mesh) + b"\0"*8)[8])
