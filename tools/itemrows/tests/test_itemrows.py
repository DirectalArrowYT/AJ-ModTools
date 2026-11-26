"""Tests on small synthetic tables shaped like UAssetAPI JSON. Run: python3 -m unittest discover -s tests"""
import copy
import json
import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import aj_itemrows as ir  # noqa: E402

T = "UAssetAPI.PropertyTypes.Objects.%s, UAssetAPI"


def prop(kind, name, value, enum=None):
    p = {"$type": T % kind, "Name": name, "ArrayIndex": 0, "PropertyGuid": None, "IsZero": False,
         "PropertyTagFlags": "None", "PropertyTagExtensions": "NoExtension", "Value": value,
         "PropertyTypeName": [{"$type": "UAssetAPI.UnrealTypes.FPropertyTypeNameNode, UAssetAPI",
                               "Name": kind.replace("PropertyData", "Property"), "InnerCount": 0}]}
    if enum:
        p["EnumType"], p["InnerType"] = enum, None
    return p


def row(key, ch, aid, release=1, price=0, initial=True, sale=False, dlc="None", name_key="X_Name"):
    return {"$type": "UAssetAPI.PropertyTypes.Structs.StructPropertyData, UAssetAPI", "StructType": "HeroItemCharacter",
            "Name": key, "ArrayIndex": 0, "Value": [
                prop("IntPropertyData", "CharacterId", ch),
                prop("StrPropertyData", "SaveId", key),
                prop("StrPropertyData", "GameId", key),
                prop("IntPropertyData", "AssetId", aid),
                prop("StrPropertyData", "Name_NameSpace", "Customize_Test"),
                prop("StrPropertyData", "Name_Key", name_key),
                prop("StrPropertyData", "Unlock_NameSpace", "Unlock_CustomizeItem"),
                prop("StrPropertyData", "Unlock_Key", "Common_Text_0000"),
                prop("StrPropertyData", "Unlock_Args", None),
                prop("IntPropertyData", "Price", price),
                prop("IntPropertyData", "DefaultOrder", -1),
                prop("IntPropertyData", "NameOrder", -1),
                prop("BoolPropertyData", "bInitialEquipment", initial),
                prop("BoolPropertyData", "bInitialSale", sale),
                prop("BoolPropertyData", "bUsePlatformStore", False),
                prop("IntPropertyData", "ReleaseFlag", release),
                prop("EnumPropertyData", "DownLoadContent", "EDownloadContentsId::" + dlc, "EDownloadContentsId"),
                prop("BoolPropertyData", "bDownloadPossess", False),
                prop("IntPropertyData", "ActivePatchNumber", -1)]}


def table(name, rows):
    names = ["None", "HeroItemCharacter", "EDownloadContentsId"] + [r["Name"] for r in rows]
    return {"$type": "UAssetAPI.UAsset, UAssetAPI", "NameMap": names, "NamesReferencedFromExportDataCount": len(names),
            "Exports": [{"$type": "UAssetAPI.ExportTypes.DataTableExport, UAssetAPI", "ObjectName": name,
                         "Table": {"Data": rows}}]}


def costume():
    return table("DT_06_Item_Costume", [
        row("cos_0001", 1, 1), row("cos_0002", 1, 2, price=500, initial=False, sale=True),
        row("cos_0003", 1, 3, release=2), row("cos_0004", 1, 1301, dlc="Pack1"),
        row("cos_0005", 39, 1), row("cos_0006", 39, 2, release=0), row("cos_0007", 39, 101, release=0),
    ])


def motion():
    return table("DT_01_Item_Motion", [row("motion_%04d" % i, 39 if i > 2 else 1, i) for i in range(1, 6)])


def accessory():
    return table("DT_ItemHead", [row("ac0101_01", 0, -1, price=715, initial=False, sale=True),
                                 row("ac0101_02", 0, -1, price=715, initial=False, sale=True)])


def shape(r):
    return [(p["Name"], p["$type"], p.get("EnumType")) for p in r["Value"]]


def val(r, n):
    return ir.get(r, n)


class Rows(unittest.TestCase):
    def build(self, spec, *tables, reg=None):
        reg = {} if reg is None else reg
        b = ir.Builder(spec, reg, log=lambda *a: None)
        out = []
        for t in tables:
            j = copy.deepcopy(t)
            _, name, data = ir.load_table_obj(j)
            b.table(j, name, data)
            out.append(j)
        return out, reg, b.report

    def assert_valid(self, j, template):
        """Every row has the template's field set (names, types, order); name map count covers all names."""
        want = shape(template)
        data = j["Exports"][0]["Table"]["Data"]
        for r in data:
            self.assertEqual(shape(r), want, r["Name"])
            self.assertEqual(val(r, "SaveId"), r["Name"])
            self.assertEqual(val(r, "GameId"), r["Name"])
            self.assertIn(r["Name"], j["NameMap"])
        self.assertEqual(j["NamesReferencedFromExportDataCount"], len(j["NameMap"]))
        self.assertEqual(len({r["Name"] for r in data}), len(data))

    def test_clone_all_motion_rows(self):
        spec = {"mod": "M", "clones": [{"from": 39, "to": 15, "tables": {"DT_01_Item_Motion": None}}]}
        (j,), reg, rep = self.build(spec, motion())
        data = j["Exports"][0]["Table"]["Data"]
        new = data[5:]
        self.assertEqual([r["Name"] for r in new], ["motion_0006", "motion_0007", "motion_0008"])
        for r in new:
            self.assertEqual(val(r, "CharacterId"), 15)
            self.assertEqual((val(r, "bInitialEquipment"), val(r, "bInitialSale"), val(r, "Price")), (False, True, 0))
            self.assertEqual(val(r, "ReleaseFlag"), 1)
        self.assert_valid(j, motion()["Exports"][0]["Table"]["Data"][0])
        self.assertEqual(rep["thumbnails"][0], {"copy": "T_ui_com_thumb_Motion_0003", "to": "T_ui_com_thumb_Motion_0006"})
        self.assertEqual(rep["keymap"]["15"]["motion_0003"], "motion_0006")

    def test_keys_are_permanent(self):
        spec = {"mod": "M", "clones": [{"from": 39, "to": 15, "tables": {"DT_01_Item_Motion": [4]}}]}
        (j,), reg, _ = self.build(spec, motion())
        first = dict(reg["DT_01_Item_Motion"])
        self.assertEqual(list(first.values()), ["motion_0006"])
        # Later: the spec grows. The old key stays, the new row continues after the registry.
        spec["clones"][0]["tables"]["DT_01_Item_Motion"] = [3, 4]
        (j2,), reg, _ = self.build(spec, motion(), reg=reg)
        self.assertEqual(reg["DT_01_Item_Motion"]["M:15:motion_0004"], "motion_0006")
        self.assertEqual(reg["DT_01_Item_Motion"]["M:15:motion_0003"], "motion_0007")
        # Even if the spec drops a row, its key is never handed out again.
        spec["clones"][0]["tables"]["DT_01_Item_Motion"] = [5]
        (j3,), reg, _ = self.build(spec, motion(), reg=reg)
        self.assertEqual(reg["DT_01_Item_Motion"]["M:15:motion_0005"], "motion_0008")

    def test_rerun_on_built_table_replaces(self):
        spec = {"mod": "M", "clones": [{"from": 39, "to": 15, "tables": {"DT_01_Item_Motion": None}}]}
        (j,), reg, _ = self.build(spec, motion())
        (j2,), reg2, _ = self.build(spec, j, reg=reg)
        self.assertEqual(len(j2["Exports"][0]["Table"]["Data"]), 8)

    def test_costume_clone_9cc_skips_hidden_and_dlc(self):
        spec = {"mod": "M", "clones": [
            {"from": 39, "to": 15, "base_outfit_9cc": True, "tables": {"DT_06_Item_Costume": None}},
            {"from": 1, "to": 160, "tables": {"DT_06_Item_Costume": None}}]}
        (j,), reg, _ = self.build(spec, costume())
        data = j["Exports"][0]["Table"]["Data"]
        new = data[7:]
        got = [(val(r, "CharacterId"), val(r, "AssetId"), r["Name"]) for r in new]
        # Pl39: only the shown row (AssetId 1 -> 901). Pl1: 1, 2 and the event colour 3; not the DLC row.
        self.assertEqual(got, [(15, 901, "cos_0008"), (160, 1, "cos_0009"), (160, 2, "cos_0010"), (160, 3, "cos_0011")])
        self.assertEqual(val(new[2], "Price"), 500)         # a shop row keeps its price
        self.assertEqual(val(new[1], "Price"), 0)
        self.assert_valid(j, costume()["Exports"][0]["Table"]["Data"][0])

    def test_add_and_release(self):
        spec = {"mod": "M",
                "release": {"DT_06_Item_Costume": {"39": [2]}},
                "add": {"DT_06_Item_Costume": {"39": [[102, 2]], "15": [[901, 1, 39],
                        {"asset_id": 902, "template": 1, "template_char": 39, "set": {"Name_Key": "My_Name"}}]}}}
        (j,), reg, rep = self.build(spec, costume())
        data = j["Exports"][0]["Table"]["Data"]
        rel = next(r for r in data if r["Name"] == "cos_0006")
        self.assertEqual((val(rel, "ReleaseFlag"), val(rel, "Price"), val(rel, "bInitialSale")), (1, 0, True))
        new = {r["Name"]: r for r in data[7:]}
        self.assertEqual(sorted(new), ["cos_0008", "cos_0009", "cos_0010"])
        self.assertEqual((val(new["cos_0008"], "CharacterId"), val(new["cos_0008"], "AssetId")), (39, 102))
        self.assertEqual((val(new["cos_0009"], "CharacterId"), val(new["cos_0009"], "AssetId")), (15, 901))
        self.assertEqual(val(new["cos_0010"], "Name_Key"), "My_Name")
        self.assertIn("cos_0006", rep["owned"])
        self.assert_valid(j, costume()["Exports"][0]["Table"]["Data"][0])

    def test_accessory_rows(self):
        spec = {"mod": "M", "rows": {"DT_ItemHead": [{"key": "ac0150_01", "template": "ac0101_01"},
                                                     {"key": "ac0150_02", "template": "ac0101_02", "set": {"Price": 0}}]}}
        (j,), reg, _ = self.build(spec, accessory())
        data = j["Exports"][0]["Table"]["Data"]
        self.assertEqual([r["Name"] for r in data[2:]], ["ac0150_01", "ac0150_02"])
        self.assertEqual(val(data[2], "CharacterId"), 0)
        self.assert_valid(j, accessory()["Exports"][0]["Table"]["Data"][0])
        bad = {"mod": "M", "rows": {"DT_ItemHead": [{"key": "ac0101_02", "template": "ac0101_01"}]}}
        with self.assertRaises(ir.SpecError):
            self.build(bad, accessory())

    def test_bad_specs(self):
        with self.assertRaises(ir.SpecError):
            ir.check_spec({"mod": "M", "clones": [{"from": 1, "to": 2, "tables": {"DT_99": None}}]}, ["DT_06_Item_Costume"])
        with self.assertRaises(ir.SpecError):   # a field the template does not have
            self.build({"mod": "M", "add": {"DT_06_Item_Costume": {"1": [{"asset_id": 5, "template": 1,
                                                                       "set": {"Colour": 1}}]}}}, costume())
        with self.assertRaises(ir.SpecError):   # keys come from the registry only
            self.build({"mod": "M", "add": {"DT_06_Item_Costume": {"1": [{"asset_id": 5, "template": 1,
                                                                       "set": {"SaveId": "cos_9150"}}]}}}, costume())
        with self.assertRaises(ir.SpecError):
            self.build({"mod": "M", "release": {"DT_06_Item_Costume": {"1": [1301]}}}, costume())   # DLC row
        with self.assertRaises(ir.SpecError):
            self.build({"clones": []}, costume())


class Cli(unittest.TestCase):
    def test_end_to_end(self):
        with tempfile.TemporaryDirectory() as tmp:
            tp = os.path.join(tmp, "DT_01_Item_Motion.json")
            with open(tp, "w", encoding="utf-8") as f:
                json.dump(motion(), f)
            th = os.path.join(tmp, "thumbs")
            os.makedirs(th)
            for n in (3, 4, 5):
                for ext in (".uasset", ".uexp"):
                    with open(os.path.join(th, "T_ui_com_thumb_Motion_%04d%s" % (n, ext)), "wb") as f:
                        f.write(b"\0/Game/GUI/T_ui_com_thumb_Motion_%04d\0" % n)
            spec = os.path.join(tmp, "spec.json")
            with open(spec, "w") as f:
                json.dump({"mod": "M", "clones": [{"from": 39, "to": 15, "tables": {"DT_01_Item_Motion": None}}]}, f)
            out, reg = os.path.join(tmp, "out"), os.path.join(tmp, "keys.json")
            ir.main(["rows", tp, "--spec", spec, "--registry", reg, "--out", out, "--thumbs", th])
            with open(os.path.join(out, "DT_01_Item_Motion.json"), encoding="utf-8") as f:
                j = json.load(f)
            self.assertEqual(len(j["Exports"][0]["Table"]["Data"]), 8)
            with open(os.path.join(out, "thumbnails", "T_ui_com_thumb_Motion_0006.uasset"), "rb") as f:
                self.assertIn(b"/Game/GUI/T_ui_com_thumb_Motion_0006", f.read())
            with open(reg) as f:
                self.assertEqual(len(json.load(f)["DT_01_Item_Motion"]), 3)
            # Two mods into one copy of the table, one registry.
            spec2 = os.path.join(tmp, "spec2.json")
            with open(spec2, "w") as f:
                json.dump({"mod": "N", "clones": [{"from": 1, "to": 16, "tables": {"DT_01_Item_Motion": None}}]}, f)
            out2 = os.path.join(tmp, "out2")
            ir.main(["rows", tp, "--spec", spec, "--spec", spec2, "--registry", reg, "--out", out2])
            with open(os.path.join(out2, "DT_01_Item_Motion.json"), encoding="utf-8") as f:
                names = [r["Name"] for r in json.load(f)["Exports"][0]["Table"]["Data"]]
            self.assertEqual(names[5:], ["motion_%04d" % i for i in range(6, 11)])
            with self.assertRaises(SystemExit):   # never write over the input
                ir.main(["rows", tp, "--spec", spec, "--registry", reg, "--out", tmp])
            with self.assertRaises(SystemExit):   # one mod name per spec
                ir.main(["rows", tp, "--spec", spec, "--spec", spec, "--registry", reg, "--out", out2])

    def test_fit_copy_and_dblist(self):
        with tempfile.TemporaryDirectory() as tmp:
            db = os.path.join(tmp, "DB")
            src = os.path.join(db, "Character/Accessory/Costume/Pl01/Pl01_000.json")
            os.makedirs(os.path.dirname(src))
            body = "﻿{\r\n\t\"head\": {}\r\n}".encode("utf-16-le")
            with open(src, "wb") as f:
                f.write(body)
            dbl = os.path.join(db, "dblist.txt")
            with open(dbl, "wb") as f:
                f.write(b"Character/Accessory/Costume/Pl01/Pl01_000.json\r\n")
            out = os.path.join(tmp, "out")
            ir.main(["fit", "--db", db, "--from", "1", "--to", "203", "--out", out, "--dblist", dbl])
            with open(os.path.join(out, "Character/Accessory/Costume/Pl203/Pl203_000.json"), "rb") as f:
                self.assertEqual(f.read(), body)
            with open(os.path.join(out, "dblist.txt"), "rb") as f:
                self.assertEqual(f.read(), b"Character/Accessory/Costume/Pl01/Pl01_000.json\r\n"
                                           b"Character/Accessory/Costume/Pl203/Pl203_000.json\r\n")


if __name__ == "__main__":
    unittest.main()
