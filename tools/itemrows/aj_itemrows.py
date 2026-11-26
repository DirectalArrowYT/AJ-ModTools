#!/usr/bin/env python3
"""Customize-item DataTable rows for All's Justice (UE 5.4): costumes, poses, banner poses, voices, accessories.

Works on your own UAssetAPI JSON export of the tables (UAssetGUI "Save As" .json, or any UAssetAPI tojson tool).
Writes the edited JSON for the same tool to turn back into .uasset/.uexp.

  aj_itemrows.py list  TABLE.json [--char N]
  aj_itemrows.py rows  --spec SPEC.json [--spec ...] --registry KEYS.json --out DIR TABLE.json [TABLE.json ...]
                       [--thumbs DIR --thumbs-out DIR]
  aj_itemrows.py fit   --db DB_ROOT --from N --to M --out OUT_DB_ROOT [--group 000] [--dblist dblist.txt]

See README.md for the spec format and the rules it follows.
"""
import argparse
import copy
import json
import os
import shutil
import sys

DEFAULT_UNLOCK_KEY = "Common_Text_0090"
MOTION_THUMB = "T_ui_com_thumb_Motion_%04d"


class SpecError(Exception):
    pass


# ---------------------------------------------------------------- table access

def load_table_obj(j, path="table"):
    """(json, table name, row list) of a UAssetAPI JSON DataTable."""
    exp = [e for e in j.get("Exports", []) if isinstance(e, dict) and "Table" in e]
    if not exp:
        raise SpecError("%s: no DataTable export (Exports[].Table) found" % path)
    name = exp[0].get("ObjectName") or os.path.splitext(os.path.basename(path))[0]
    return j, name, exp[0]["Table"]["Data"]


def load_table(path):
    with open(path, encoding="utf-8-sig") as f:
        return load_table_obj(json.load(f), path)


def fields(row):
    return {p["Name"]: p for p in row["Value"]}


def get(row, name):
    for p in row["Value"]:
        if p["Name"] == name:
            return p.get("Value")
    raise SpecError("row %s has no field %s" % (row["Name"], name))


def put(row, name, value):
    for p in row["Value"]:
        if p["Name"] == name:
            if p["$type"].split(",")[0].endswith("EnumPropertyData") and isinstance(value, str) and "::" not in value:
                value = "%s::%s" % (p.get("EnumType") or "", value)
            p["Value"] = value
            return
    raise SpecError("row %s has no field %s (set only fields the template has)" % (row["Name"], name))


def has(row, name):
    return any(p["Name"] == name for p in row["Value"])


def key_num(k):
    tail = k.rsplit("_", 1)[-1]
    return int(tail) if tail.isdigit() else None


def key_prefix(k):
    return k.rsplit("_", 1)[0]


def is_dlc(row):
    if not has(row, "DownLoadContent"):
        return False
    v = get(row, "DownLoadContent") or ""
    return not str(v).endswith("None")


def add_name(j, n):
    if n not in j["NameMap"]:
        j["NameMap"].append(n)


# ---------------------------------------------------------------- the generator

class Builder:
    def __init__(self, spec, registry, log=print):
        self.spec, self.reg, self.log = spec, registry, log
        self.mod = spec.get("mod")
        if not self.mod or ":" in self.mod:
            raise SpecError('the spec needs a "mod" name without ":"')
        self.unlock_key = spec.get("unlock_key", DEFAULT_UNLOCK_KEY)
        self.report = {"mod": self.mod, "tables": {}, "keymap": {}, "owned": [], "thumbnails": []}

    # A row the player can take for free from the shop. Not initial equipment: the game grants those only when a
    # save is created, so on an existing save the card would show a cart and "Starting Item" and the cursor sticks.
    def make_free(self, row, price=None):
        if has(row, "ReleaseFlag"):
            put(row, "ReleaseFlag", 1)
        if has(row, "Price"):
            put(row, "Price", 0 if price is None else price)
        if has(row, "bInitialEquipment"):
            put(row, "bInitialEquipment", False)
        if has(row, "bInitialSale"):
            put(row, "bInitialSale", True)
        if self.unlock_key is not None and has(row, "Unlock_Key"):
            put(row, "Unlock_Key", self.unlock_key)

    def apply_set(self, row, sets):
        for k, v in (sets or {}).items():
            if k in ("SaveId", "GameId"):
                raise SpecError("SaveId/GameId come from the key registry; don't set them by hand")
            put(row, k, v)

    def table(self, j, tname, data):
        spec = self.spec
        treg = self.reg.setdefault(tname, {})
        nums = [key_num(r["Name"]) for r in data] + [key_num(k) for k in treg.values()]
        nums = [n for n in nums if n is not None]
        state = {"next": max(nums) + 1 if nums else 1}
        original = list(data)
        shown = {id(r) for r in original if not has(r, "ReleaseFlag") or get(r, "ReleaseFlag") != 0}
        by_name = {r["Name"]: r for r in data}
        out_rows = self.report["tables"].setdefault(tname, [])
        price = spec.get("price")

        def alloc(rid, template_key):
            if rid in treg:
                return treg[rid]
            k = "%s_%04d" % (key_prefix(template_key), state["next"])
            state["next"] += 1
            treg[rid] = k
            return k

        def emit(row, key, info):
            row["Name"] = key
            if has(row, "SaveId"):
                put(row, "SaveId", key)
            if has(row, "GameId"):
                put(row, "GameId", key)
            for n in (key, key_prefix(key)):
                add_name(j, n)
            if self.unlock_key:
                add_name(j, self.unlock_key)
            if key in by_name:      # a re-run on a table that already has our rows: replace in place
                i = data.index(by_name[key])
                data[i] = row
                self.log("%s: %s replaced (already in the table)" % (tname, key))
            else:
                data.append(row)
            by_name[key] = row
            info = dict(info, key=key)
            out_rows.append(info)
            self.report["owned"].append(key)
            if tname.endswith("Item_Motion") and info.get("source"):
                a, b = key_num(info["source"]), key_num(key)
                if a is not None and b is not None:
                    self.report["thumbnails"].append({"copy": MOTION_THUMB % a, "to": MOTION_THUMB % b})

        def find(ch, aid):
            hits = [r for r in original if get(r, "CharacterId") == ch and get(r, "AssetId") == aid]
            if not hits:
                raise SpecError("%s: no row with CharacterId %s and AssetId %s" % (tname, ch, aid))
            if len(hits) > 1:
                self.log("%s: %d rows for CharacterId %s AssetId %s; using %s" % (tname, len(hits), ch, aid,
                                                                                  hits[0]["Name"]))
            return hits[0]

        # 1. release hidden vanilla rows (keys stay as they are)
        for ch, ids in spec.get("release", {}).get(tname, {}).items():
            for aid in ids:
                r = find(int(ch), aid)
                if is_dlc(r):
                    raise SpecError("%s: %s is a DLC row; not touched" % (tname, r["Name"]))
                self.make_free(r, price)
                out_rows.append({"kind": "release", "key": r["Name"], "CharacterId": int(ch), "AssetId": aid})
                self.report["owned"].append(r["Name"])

        # 2. new rows from a template row: [new AssetId, template AssetId(, template CharacterId)]
        for ch, pairs in spec.get("add", {}).get(tname, {}).items():
            for item in pairs:
                sets = None
                if isinstance(item, dict):
                    aid, tid, tch, sets = item["asset_id"], item["template"], item.get("template_char"), item.get("set")
                else:
                    aid, tid, tch = item[0], item[1], (item[2] if len(item) > 2 else None)
                r0 = find(int(tch if tch is not None else ch), tid)
                key = alloc("%s:%s:a%s" % (self.mod, ch, aid), r0["Name"])
                r = copy.deepcopy(r0)
                put(r, "AssetId", aid)
                put(r, "CharacterId", int(ch))
                self.make_free(r, price)
                self.apply_set(r, sets)
                emit(r, key, {"kind": "add", "template": r0["Name"], "source": r0["Name"],
                              "CharacterId": int(ch), "AssetId": aid})

        # 3. rows with a key you choose (accessories: acNNNN_VV), copied from a template key
        for item in spec.get("rows", {}).get(tname, []):
            key, tkey = item["key"], item["template"]
            if tkey not in by_name:
                raise SpecError("%s: template row %s not found" % (tname, tkey))
            rid = "%s:key:%s" % (self.mod, key)
            if key in by_name and treg.get(rid) != key:
                raise SpecError("%s: %s already exists and is not one of this mod's keys. Keys are permanent: "
                                "pick a new one" % (tname, key))
            treg[rid] = key
            r = copy.deepcopy(by_name[tkey])
            self.make_free(r, price)
            self.apply_set(r, item.get("set"))
            emit(r, key, {"kind": "row", "template": tkey, "source": tkey})

        # 4. clones: copy another fighter's rows to a new or cloned fighter
        for c in spec.get("clones", []):
            if tname not in c.get("tables", {}):
                continue
            keep = c["tables"][tname]
            pool = data if c.get("include_added") else [r for r in original if id(r) in shown]
            src = [r for r in pool if get(r, "CharacterId") == c["from"]
                   and (not has(r, "ReleaseFlag") or get(r, "ReleaseFlag") != 0)
                   and (c.get("include_dlc") or not is_dlc(r))
                   and (keep is None or get(r, "AssetId") in keep)]
            if keep is not None:
                missing = set(keep) - {get(r, "AssetId") for r in src}
                if missing:
                    self.log("%s: fighter %s has no shown row for AssetId %s; skipped" % (tname, c["from"],
                                                                                         sorted(missing)))
            for r0 in list(src):
                if get(r0, "CharacterId") == c["to"]:
                    continue
                key = alloc("%s:%s:%s" % (self.mod, c["to"], r0["Name"]), r0["Name"])
                r = copy.deepcopy(r0)
                put(r, "CharacterId", c["to"])
                aid = get(r, "AssetId")
                if c.get("base_outfit_9cc") and tname.endswith("Item_Costume") and 0 < aid < 100:
                    aid += 900
                    put(r, "AssetId", aid)
                self.make_free(r, price if price is not None else (None if get(r0, "bInitialEquipment")
                                                                   or not get(r0, "bInitialSale")
                                                                   else get(r0, "Price")))
                self.apply_set(r, c.get("set"))
                emit(r, key, {"kind": "clone", "source": r0["Name"], "CharacterId": c["to"], "AssetId": aid})
                self.report["keymap"].setdefault(str(c["to"]), {})[r0["Name"]] = key

        if out_rows:
            j["NamesReferencedFromExportDataCount"] = len(j["NameMap"])
        return len(out_rows)


def check_spec(spec, table_names):
    known = set(table_names)
    used = set()
    for sect in ("release", "add", "rows"):
        used |= set(spec.get(sect, {}))
    for c in spec.get("clones", []):
        if "from" not in c or "to" not in c or "tables" not in c:
            raise SpecError('every clone needs "from", "to" and "tables"')
        used |= set(c["tables"])
    missing = used - known
    if missing:
        raise SpecError("the spec uses tables you did not pass: %s" % ", ".join(sorted(missing)))


def copy_thumbs(thumbs, src_dir, out_dir, log):
    """Motion thumbnails are keyed by the motion number; copy the source's and patch the name (same length)."""
    os.makedirs(out_dir, exist_ok=True)
    done = 0
    for t in thumbs:
        a, b = t["copy"], t["to"]
        root = out_dir if os.path.exists(os.path.join(out_dir, a + ".uasset")) else src_dir
        if not os.path.exists(os.path.join(root, a + ".uasset")):
            log("thumbnail %s not found in %s; %s not made" % (a, src_dir, b))
            continue
        for ext in (".uasset", ".uexp"):
            p = os.path.join(root, a + ext)
            if os.path.exists(p):
                with open(p, "rb") as f:
                    data = f.read().replace(a.encode(), b.encode())
                with open(os.path.join(out_dir, b + ext), "wb") as f:
                    f.write(data)
        done += 1
    return done


def cmd_rows(args):
    specs = []
    for sp in args.spec:
        with open(sp, encoding="utf-8") as f:
            specs.append(json.load(f))
    mods = [s.get("mod") for s in specs]
    if len(set(mods)) != len(mods):
        raise SpecError("two specs use the same mod name")
    reg = {}
    if os.path.exists(args.registry):
        with open(args.registry, encoding="utf-8") as f:
            reg = json.load(f)
    tables = [load_table(p) + (p,) for p in args.tables]
    outs = []
    for j, name, data, path in tables:
        out = os.path.join(args.out, os.path.basename(path))
        if os.path.abspath(out) == os.path.abspath(path):
            raise SpecError("--out would overwrite the input %s" % path)
        outs.append(out)
    for spec in specs:
        check_spec(spec, [t[1] for t in tables])
    builders = [Builder(spec, reg) for spec in specs]
    os.makedirs(args.out, exist_ok=True)
    for (j, name, data, path), out in zip(tables, outs):
        n = sum(b.table(j, name, data) for b in builders)   # specs in the order given, into one copy of the table
        with open(out, "w", encoding="utf-8") as f:
            json.dump(j, f, indent=2, ensure_ascii=False)
        print("%s: %d rows -> %s" % (name, n, out))
    with open(args.registry, "w", encoding="utf-8") as f:
        json.dump(reg, f, indent=1, sort_keys=True)
    reports = [b.report for b in builders]
    rep = os.path.join(args.out, "itemrows_report.json")
    with open(rep, "w", encoding="utf-8") as f:
        json.dump(reports[0] if len(reports) == 1 else reports, f, indent=1)
    print("registry: %s\nreport: %s" % (args.registry, rep))
    thumbs = [t for r in reports for t in r["thumbnails"]]
    if thumbs:
        if args.thumbs:
            n = copy_thumbs(thumbs, args.thumbs, args.thumbs_out or os.path.join(args.out, "thumbnails"), print)
            print("motion thumbnails made: %d" % n)
        else:
            print("%d new motion keys need a thumbnail (listed in the report; --thumbs copies them)" % len(thumbs))


def cmd_list(args):
    j, name, data = load_table(args.table)
    print("%s: %d rows" % (name, len(data)))
    for r in data:
        f = fields(r)
        ch = f.get("CharacterId", {}).get("Value")
        if args.char is not None and ch != args.char:
            continue
        print("%-16s char %-4s asset %-5s release %-2s price %-5s initial %-5s %s" % (
            r["Name"], ch, f.get("AssetId", {}).get("Value"), f.get("ReleaseFlag", {}).get("Value"),
            f.get("Price", {}).get("Value"), f.get("bInitialEquipment", {}).get("Value"),
            "DLC" if is_dlc(r) else ""))


def cmd_fit(args):
    """Copy a donor fighter's accessory fit table (JsonDB) for a fighter that has none. Bytes are copied as they
    are (the files are UTF-16 with BOM and CRLF)."""
    rel = "Character/Accessory/Costume/Pl%02d/Pl%02d_%s.json"
    src = os.path.join(args.db, rel % (args.frm, args.frm, args.group))
    dst_rel = rel % (args.to, args.to, args.group)
    dst = os.path.join(args.out, dst_rel)
    if not os.path.exists(src):
        sys.exit("not found: %s" % src)
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copyfile(src, dst)
    print(dst)
    if args.dblist:
        with open(args.dblist, "rb") as f:
            raw = f.read()
        nl = b"\r\n" if b"\r\n" in raw else b"\n"
        lines = raw.split(nl)
        if dst_rel.encode() in (ln.strip() for ln in lines):
            print("dblist already lists %s" % dst_rel)
        else:
            out = os.path.join(args.out, "dblist.txt")
            body = raw if raw.endswith(nl) or not raw else raw + nl
            with open(out, "wb") as f:
                f.write(body + dst_rel.encode() + nl)
            print("%s: added %s" % (out, dst_rel))
    else:
        print("add this line to DB/dblist.txt (JsonDB ignores unlisted files): %s" % dst_rel)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("list", help="list a table's rows (to write a spec)")
    s.add_argument("table")
    s.add_argument("--char", type=int)
    s = sub.add_parser("rows", help="generate rows from a spec")
    s.add_argument("tables", nargs="+", help="UAssetAPI JSON exports of the tables to edit")
    s.add_argument("--spec", required=True, action="append",
                   help="spec JSON; repeat to build several mods' rows into one copy of each table")
    s.add_argument("--registry", required=True, help="key registry JSON; created if missing. Keep it forever.")
    s.add_argument("--out", required=True, help="folder for the edited JSON and the report")
    s.add_argument("--thumbs", help="folder with legacy T_ui_com_thumb_Motion_NNNN .uasset/.uexp to copy from")
    s.add_argument("--thumbs-out", help="where to write new motion thumbnails (default: OUT/thumbnails)")
    s = sub.add_parser("fit", help="copy a donor's accessory fit table to a fighter that has none")
    s.add_argument("--db", required=True, help="extracted HeroGame/Content/DB folder")
    s.add_argument("--from", dest="frm", type=int, required=True, help="donor fighter id")
    s.add_argument("--to", type=int, required=True, help="fighter id that gets the copy")
    s.add_argument("--group", default="000", help="costume group file, default 000")
    s.add_argument("--out", required=True, help="output DB folder (mirrors DB/)")
    s.add_argument("--dblist", help="DB/dblist.txt to copy into --out with the new line added")
    args = ap.parse_args(argv)
    try:
        {"list": cmd_list, "rows": cmd_rows, "fit": cmd_fit}[args.cmd](args)
    except SpecError as e:
        sys.exit("error: %s" % e)


if __name__ == "__main__":
    main()
