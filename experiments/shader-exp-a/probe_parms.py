import sys
sys.path[:0] = ["/mnt/ssd/AJBot/server", "/mnt/ssd/AJBot"]
from ueprobe import probe
fns = sys.argv[1:]
lua = "".join('''
do local f = StaticFindObject("%s"); out("fn", "%s")
f:ForEachProperty(function(p) out("  ", p:GetFName():ToString(), p:GetOffset_Internal(), p:GetClass():GetFName():ToString()) end) end
''' % (f, f) for f in fns) + 'return "ok"'
print(probe(lua, timeout=30))
