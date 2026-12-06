using System; using System.IO; using UAssetAPI; using UAssetAPI.UnrealTypes;
// uatool tojson in.uasset out.json | fromjson in.json out.uasset
var mode = args[0];
if (mode == "tojson") { var a = new UAsset(args[1], EngineVersion.VER_UE5_4); File.WriteAllText(args[2], a.SerializeJson(true)); }
else if (mode == "fromjson") { var a = UAsset.DeserializeJson(File.ReadAllText(args[1])); a.Write(args[2]); }
else if (mode == "roundtrip") { var a = new UAsset(args[1], EngineVersion.VER_UE5_4); a.Write(args[2]); }
Console.WriteLine("ok");
