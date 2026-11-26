# UE cook pipeline for All's Justice

Build new assets for *MY HERO ACADEMIA: All's Justice* (AJ) in your own Unreal Engine 5.4 project, cook them,
and pack them into an IoStore container the game loads.

This kit has:
- a guide to setting up the stub project (this file);
- `ue_run.sh`: runs the editor headless, for a Python script or a cook;
- `pack_cooked.sh`: copies your cooked folders out and packs them with retoc;
- editor scripts that build a costume group and accessory meshes;
- `uemodel_sections.py`: renames or drops material sections in a `.uemodel` before import;
- an example costume spec and config templates.

No game files are included. You export what you need from your own copy of the game.

**Status.** The editor scripts are cleaned-up, general versions of the scripts we used for AJ Deluxe Edition.
The cleaned versions were checked for Python syntax but **not re-run in the editor**. We also ran them once
against a fake `unreal` module and a small made-up export, to check which asset paths they create. That says
nothing about the real editor API. The shell scripts and `uemodel_sections.py` were tested without the editor
(a fake editor and retoc, a synthetic `.uemodel`). What we know
from the original scripts:
- Accessories: built, cooked and seen in game (static, left/right pairs, skeletal, and sway with a physics asset).
- Costume groups: built and cooked. Not yet tested in game.

Animation import (`.ueanim`, montages, the skeleton GUID) is in [../anim/](../anim/). This kit doesn't repeat it.

To edit a fighter's existing moves (load a fighter, preview a montage, add effects, ship and test), see
[devloop/](devloop/README.md): a dev project with the game's classes generated from a UE4SS dump.

## Files

| File | What it is |
|---|---|
| `ue_run.sh` | Headless editor launcher. Python script or cook. Optional timeout and memory cap. |
| `pack_cooked.sh` | Stages chosen cooked folders and runs `retoc to-zen`. |
| `uemodel_sections.py` | Lists, renames and drops material sections of an uncompressed `.uemodel`. |
| `scripts/ue_build_costume.py` | Editor script: one costume group (mesh + materials for every colour). |
| `scripts/ue_build_accessory.py` | Editor script: accessory meshes per colour variant, plus physics assets for sway. |
| `scripts/ajue_common.py` | Shared helpers for the two editor scripts. Keep it in the same folder. |
| `examples/costume_spec.example.json` | Example spec for `ue_build_costume.py`. |
| `config-templates/` | `HeroGame.uproject` and the `Config/` files, with only what we set. |
| `tests/` | `python3 -m unittest discover -s tests` (no editor needed). |

## 1. The stub project

The project only exists to make cooked packages with the right paths. It holds your new assets and empty
stand-ins for game assets they point at. It never holds a copy of the game.

### Engine

- **Unreal Engine 5.4.** AJ is UE 5.4. We used a stock 5.4.0 build (Linux). Cooked packages from another engine
  version won't load.
- The scripts here only use engine classes. Our projects also had C++ modules for other work. You shouldn't need
  any for costumes and accessories, but we have not tried a project without them.

### Project name and layout

Name the project **HeroGame**, like the game:

```
HeroGame/
  HeroGame.uproject        (from config-templates/)
  Config/                  (from config-templates/Config/)
  Content/                 (= /Game, filled by the scripts)
  Plugins/UEFormat/
```

The name matters because the cook writes `Saved/Cooked/<platform>/HeroGame/Content/...`, and the game mounts its
content as `HeroGame/Content`. A package in your container must sit at the same path the game would look for.

### Plugins

| Plugin | Why | Where |
|---|---|---|
| UEFormat | Imports `.uemodel` meshes and `.ueanim` animations (the format FModel and CUE4Parse-based exporters write). | https://github.com/h4lfheart/UEFormat (editor plugin, put it in `Plugins/UEFormat`) |
| PythonScriptPlugin | Runs the editor scripts. | ships with the engine |
| EditorScriptingUtilities | `EditorAssetLibrary` and friends, used by the scripts. | ships with the engine |

UEFormat is an editor plugin with C++ code. Build it for your 5.4 engine before the first headless run, for
example with `RunUAT BuildPlugin -Plugin=<path>/UEFormat.uplugin -Package=<out>`, then copy the result into
`Plugins/UEFormat`. A headless editor can't stop to ask about missing plugin binaries.

#### The `UEF_SKELETON` change to UEFormat

AJ's fighters all share one skeleton, `SK_pl00_001_Skeleton`. A new body mesh must use it. The stock importer
makes a new skeleton for every mesh, and asks for one in a dialog when it imports an animation. A dialog in a
headless editor crashes it.

We changed our copy of the plugin to read an environment variable, `UEF_SKELETON`. When it is set to a skeleton's
`/Game` path, the importer uses that skeleton and opens no dialog. Make the same change in your copy (upstream code
may have moved; find the functions by name).

In `UEFModelFactory::CreateSkeleton` (Private/Factories/UEFModelFactory.cpp), start with:

```cpp
// UEF_SKELETON=/Game/.../SK_x_Skeleton binds the mesh to that existing skeleton instead of making a new one
// (the mesh keeps its own ref skeleton; MergeAllBonesToBoneTree adds nothing when every bone already exists).
const FString TargetSkeleton = FPlatformMisc::GetEnvironmentVariable(TEXT("UEF_SKELETON"));
USkeleton* Existing = TargetSkeleton.IsEmpty() ? nullptr : LoadObject<USkeleton>(nullptr, *TargetSkeleton);
USkeleton* Skeleton = Existing;
if (!Skeleton)
{
    // the original code: create the "<Name>_Skeleton" package and object
}
```

and in the socket loop below it, add `if (Existing) break;` so the shared skeleton's sockets are left alone.

In the anim factory (Private/Factories/UEFAnimFactory.cpp), before the import options window:

```cpp
USkeleton* EnvSkeleton = nullptr;
{
    const FString TargetSkeleton = FPlatformMisc::GetEnvironmentVariable(TEXT("UEF_SKELETON"));
    if (!TargetSkeleton.IsEmpty())
        EnvSkeleton = LoadObject<USkeleton>(nullptr, *TargetSkeleton);
}
if (EnvSkeleton)
{
    SettingsImporter->Skeleton = EnvSkeleton;
    SettingsImporter->bInitialized = true;
    bImport = true;
    bImportAll = true;
}
else if (SettingsImporter->bInitialized == false)
{
    // the original code: open the options window
}
```

Leave `UEF_SKELETON` **unset** when you import a mesh that should get its own skeleton (skeletal accessories).
`ue_run.sh` passes your shell's environment on to the editor, so `unset UEF_SKELETON` first.

### Config

Copy `config-templates/` into the project. We set nothing in `DefaultEngine.ini` or `DefaultGame.ini`. Our
projects ran on engine defaults, and the game loaded what they cooked. The files are there so you can see that
nothing is needed. The only settings we chose are in `HeroGame.uproject`:

- `"EngineAssociation": "5.4"`: the engine version.
- `"Plugins"`: the three plugins above, enabled.

We don't use the project's packaging settings (IoStore, pak, compression). The cook runs as a commandlet and retoc
builds the container.

### Mirror the game's `/Game` paths

`/Game/...` in your project is `HeroGame/Content/...` in the game. Build every asset at the path where the game
will look for it:

- The game finds assets by path. For example, a fighter's costume group `G` loads its mesh from
  `/Game/Character/Player/PlNN/Model/PlNN_G00/Mesh/SK_plNN_G00`, and colour `CC` loads its materials from
  `PlNN_GCC/Mat/`. See [costumes-and-materials.md](../../research/costumes-and-materials.md).
- A cooked package stores its references (parent material, skeleton, physics asset, textures) as paths. At run time
  the game resolves them against its own assets. So a reference to `/Game/.../MI_pl_Default` in your project
  becomes a reference to AJ's real `MI_pl_Default`.

### Stand-ins, and pack only your own folders

Your new assets point at game assets: parent materials, the shared skeleton, physics and shadow assets, the
post-process anim Blueprint. The project needs *something* at those paths, but not the real thing:

- **Parent materials.** The scripts make a stand-in MI at the parent's path, on a stub master material in
  `/Game/ModStubs`. The stub declares the toon parameter names AJ's parents use, so the parameter values are kept.
  At run time the game uses its own parent.
- **Physics asset, shadow physics asset, post-process anim BP.** The costume script makes empty stand-ins at the
  paths in the spec.
- **The shared skeleton** (`/Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Skeleton`). The importer
  needs a real skeleton with AJ's bones. One way: export AJ's `SK_pl00_001` mesh as `.uemodel` and import it once
  into `/Game/Character/Player/Pl00/Model/Pl00_001/Mesh` with `UEF_SKELETON` unset. The importer then makes
  `SK_pl00_001_Skeleton` next to it.

**Never pack a stand-in.** It would replace the game's real asset. That is why you pack only the folders you
made (your costume group's folders, your accessory's folder), never `Pl00`, `Common`, or `ModStubs`.
`pack_cooked.sh` takes the list of folders for this reason.

A stand-in only needs to exist in the project. Its contents don't matter, because they never leave the project.

## 2. Export your inputs

Export with FModel or a CUE4Parse-based exporter:
- meshes as UEFormat (`.uemodel`), **uncompressed** if you want to edit them with `uemodel_sections.py`;
- textures as PNG;
- material instances as property JSON (FModel's "Save Properties"). The scripts also read FModel's simpler
  material-data JSON (`Textures` / `Scalars` / `Colors`), with `MI_pl_Default` as the parent.

Keep the exporter's folder layout: the scripts expect `<export root>/HeroGame/Content/...`.

## 3. Run the editor headless

```
ue_run.sh -e <UE>/Engine/Binaries/Linux/UnrealEditor-Cmd -p <proj>/HeroGame/HeroGame.uproject \
  -E KEY=VALUE ... [-t 3600] [-m 10G] [-n] [-l build.log] python scripts/<script>.py
```

This runs `UnrealEditor-Cmd <project> -run=pythonscript -script=<script> -unattended -nullrhi -nosplash -stdout`.
`-E` sets environment variables for the editor; the scripts take all their inputs that way.

Optional guards (off unless you give them):
- `-t SECONDS`: kill the editor after this long. A stuck import can sit forever with no window to click.
- `-m SIZE`: memory cap through `systemd-run --user --scope` (Linux). We capped our big imports and cooks at
  10-14 GB. With a cap, the editor is killed instead of the whole machine swapping.
- `-n`: low CPU priority.

You can set `UE_EDITOR`, `UE_PROJECT`, `UE_TIMEOUT` and `UE_MEMORY_MAX` once instead of passing them.

Each editor script also writes its own short log (the editor's log is huge). It ends with `DONE`. Look for `FAIL`
or `ERROR` lines in it.

### A costume group

The game picks a colour's materials by the mesh's slot names, so name the slots first. List them, then rename
(and drop what you don't want), in mesh order:

```
uemodel_sections.py list body.uemodel
uemodel_sections.py edit body.uemodel body_named.uemodel --drop '^unused_' \
  --names MII_Pl01300_body_CV,MII_Pl01300_boots_CV,MII_Pl01300_Rarm_hideA_CV,MII_Pl01000_face,MII_Pl01000_hair
```

Write a spec (start from `examples/costume_spec.example.json`):
- `sections`: one per slot, in mesh order. A `_CV` slot has `src`, the material JSON to build per colour (`{CC}` is
  the colour number), relative to `src_root`. A slot with `aj` keeps a material the game already ships.
- `physics`: the fighter's physics asset path. `shadow_physics` and `post_process_anim_bp` have defaults.
- `tex_remap`: a texture the game already ships in another folder. The material then points at the game's copy, and
  you don't pack a duplicate.

Then:

```
ue_run.sh -e ... -p ... -t 3600 -m 10G \
  -E COST_SRC=<export root> -E COST_SPEC=my_costume.json -E COST_MESH=body_named.uemodel \
  -E COST_LOG=costume.log -E UEF_SKELETON=/Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Skeleton \
  python scripts/ue_build_costume.py
```

It makes `PlNN_G00/Mesh/SK_plNN_G00` and `PlNN_GCC/Mat/MII_PlNNGCC_<base>` (+ `_OLM`) for every colour. Cook and
pack the folders `PlNN_G00` to `PlNN_GNN`. The DataTable rows for the new costumes are a separate step; see
[datatables.md](../../research/datatables.md).

### Accessories

```
unset UEF_SKELETON
ue_run.sh -e ... -p ... -t 7200 -m 14G \
  -E ACC_SRC=<export root> -E ACC_IDS=Ac0101,Ac0202 -E ACC_SKEL=1 -E ACC_STEPS=build,phys \
  python scripts/ue_build_accessory.py
```

- `build` makes `SM_acNNNN_VV` (or `SK_`) for each colour variant, with that variant's materials.
- `phys` gives each skeletal mesh of those ids a default physics asset. Only use it on accessories with hanging
  parts, and only if your runtime code simulates them. `ACC_PHYS_RM=1` removes them again.
- The script's docstring lists the export layout it expects.

How accessories are attached in game is in [accessories.md](../../research/accessories.md).

## 4. Cook

```
ue_run.sh -e ... -p ... -t 7200 -m 14G -l cook.log cook \
  /Game/Character/Player/Pl01/Model/Pl01_300 /Game/Character/Player/Pl01/Model/Pl01_301 ...
```

This runs `-run=cook -targetplatform=Linux -cookdir=<Content>/<folder> ... -unattended -nullrhi -nosplash -stdout`.
Add `-i` for `-iterate` (only re-cook what changed) and `-o DIR` for `-OutputDir`. Without `-o`, the output goes
to `<project>/Saved/Cooked/<platform>/HeroGame/Content/...`.

`-cookdir` limits the cook to those folders and what they reference. Referenced stand-ins can end up in the cook
output too. That is fine: you just don't pack them.

**Target platform: Linux.** Our editor runs on Linux, so we cook for Linux, and the Windows game loads the result.
It works because what we ship has no shader code of its own:
- meshes, skeletal data, animations and material-instance parameters don't depend on the platform;
- textures use the same BC formats on both desktop targets;
- our material instances only set parameters, so they use the shaders of AJ's parent material.

Anything that compiles its own shaders would carry Linux shaders the game can't use: a new `Material`, or a
material instance that overrides static switches. We never shipped one. If you need that, or you run the editor on
Windows, cook with `-P Windows`. We have not tested Windows cooks.

`ue_run.sh` prints how many `Error:` lines the log has, and the first few. Read them before you pack.

## 5. Pack to IoStore with retoc

```
pack_cooked.sh -c <proj>/Saved/Cooked/Linux -o out/zzz_MyMod_P.utoc -s <any AJ .sig> \
  /Game/Character/Player/Pl01/Model/Pl01_300 /Game/Character/Player/Pl01/Model/Pl01_301 ...
```

It copies only the folders you list into a staging tree (`HeroGame/Content/...`), deletes `.json` sidecars, and
runs:

```
retoc to-zen --version UE5_4 <staging> out/zzz_MyMod_P.utoc
```

[retoc](https://github.com/trumank/retoc) writes `.utoc`, `.ucas` and a small `.pak`. Keep all three together, with
the `.sig`. Packing your own cook needs no key. You only need `<AES key>` to read the game's containers
(`retoc -a <AES key> to-legacy ...`), and it is not in these notes.

Names, load order (`_P`, `_N_P`), where the files go, the signature bypass, and why you must not convert a working
container back and forth are all in [packing.md](../../research/packing.md). Read it before you ship.

To check what you built, open the container in FModel next to the game's paks (see section 10 of
[costumes-and-materials.md](../../research/costumes-and-materials.md)). Then test in a match, not only in a menu.

## Not included

- Thumbnail, portrait and other UI-image import. Left out on purpose.
- Our C++ editor modules and our own exporter wrapper. They are tied to our setup. The scripts here need neither.
- Animation import. See [../anim/](../anim/).
- One-off scripts for single characters (a custom fighter, a prop). The two builders cover the general cases.

## License

MIT. See [LICENSE](LICENSE).
