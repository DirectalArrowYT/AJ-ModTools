"""Diff stock UE 5.4.0 uniform-buffer layouts against AJ's (both from in-process dumps).
Usage: ubdiff.py stock_ub.tsv aj_ub.tsv > diff.md"""
import csv, sys
from collections import OrderedDict
def load(p):
    s = OrderedDict()
    for r in csv.DictReader(open(p), delimiter="\t"):
        d = s.setdefault(r["struct"], {"size": int(r["struct_size"]), "m": OrderedDict()})
        d["m"].setdefault(r["member"], r)
    return s
st, aj = load(sys.argv[1]), load(sys.argv[2])
same, changed = [], []
print("# Uniform-buffer layout diff: stock UE 5.4.0 vs AJ (hero3 5.4.4)\n")
print(f"Stock structs: {len(st)}. AJ structs: {len(aj)}. Only in AJ: {len(set(aj)-set(st))}. Only in stock: {len(set(st)-set(aj))}.\n")
for name in sorted(set(st) & set(aj)):
    a, b = st[name], aj[name]
    new = [m for m in b["m"] if m not in a["m"]]
    gone = [m for m in a["m"] if m not in b["m"]]
    moved = [(m, int(a["m"][m]["offset"]), int(b["m"][m]["offset"])) for m in a["m"] if m in b["m"] and a["m"][m]["offset"] != b["m"][m]["offset"]]
    if a["size"] == b["size"] and not (new or gone or moved):
        same.append(name); continue
    changed.append(name)
    print(f"## {name}  (stock {a['size']} → AJ {b['size']})\n")
    if new: print("- New in AJ: " + ", ".join(f"`{m}`@{b['m'][m]['offset']}" for m in new))
    if gone: print("- Missing in AJ: " + ", ".join(f"`{m}`" for m in gone))
    if moved:
        first = moved[0]
        print(f"- {len(moved)} members moved; first: `{first[0]}` {first[1]}→{first[2]}")
        safe = [m for m in a["m"] if m in b["m"] and a["m"][m]["offset"] == b["m"][m]["offset"]]
        print(f"- {len(safe)} members keep their offset (stock-compiled shaders may read these safely)")
    print()
print(f"## Unchanged ({len(same)})\n\n" + ", ".join(f"`{n}`" for n in same) + "\n")
print(f"## Only in AJ ({len(set(aj)-set(st))})\n\n" + ", ".join(f"`{n}`" for n in sorted(set(aj)-set(st))) + "\n")
print(f"## Only in stock 5.4.0 ({len(set(st)-set(aj))})\n\n" + ", ".join(f"`{n}`" for n in sorted(set(st)-set(aj))) + "\n")
