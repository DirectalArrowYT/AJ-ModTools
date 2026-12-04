"""Hide a component: SceneComponent.SetVisibility(false, true) via uecall. Arg: hex address."""
import sys
sys.path[:0] = ["/mnt/ssd/AJBot/server", "/mnt/ssd/AJBot"]
import uecall as U
U.call(int(sys.argv[1], 16), "/Script/Engine.SceneComponent:SetVisibility", bytes([0, 1]) + b"\0"*6); print("hidden")
