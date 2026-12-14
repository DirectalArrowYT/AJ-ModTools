# ajdev: edit a fighter's moves in Unreal and test them in game

A dev loop for *MY HERO ACADEMIA: All's Justice* (AJ) in your own UE 5.4 editor:

1. **fetch** a fighter's montages, clips and body mesh from your own install;
2. **import** them into a dev project whose C++ classes mirror the game's (generated from a UE4SS header dump);
3. **open** a move in the montage editor, scrub or play it, and add effects (Cascade or Niagara) or other notifies.
   The game's effect notifies show their effect in the preview;
4. **ship**: cook only what you changed, fix the skeleton GUID, and pack an IoStore mod;
5. **test** it in game with your own launch script.

No game files are included or downloaded. Everything comes from your own copy of the game.

**Status (Nov 2026).** Tested on Linux with UE 5.4, Deku (Pl01):
- a fresh project built only from `project_template/` and `gen_stubs.py` compiles (5 game modules);
- fetch and import work in that fresh project: the shared skeleton is made, and all 376 of Deku's montages rebuild
  with every notify (none lose a field);
- a scripted `AN_PlayEffect` added to a move cooks and packs, with the skeleton GUID detected and patched
  automatically. The cooked montage keeps the game's own notifies;
- the effect preview fires in the montage editor;
- in a match, the shipped pak plays: the move works as before and the added effect shows at its new time.

Also tested (Nov 27): Bakugo (Pl02): 330 montages import, his default costume's placeholder mesh is swapped for
costume 100, all 13 material slots get their textures, and his moves preview on his own mesh with the gameplay
overlay. The St809 stage rebuilds as an editor level (73 meshes placed, 37 of 48 materials textured).

Not tested yet: Windows, and fighters other than Deku and Bakugo (they use the same code).

## What you need

| What | Notes |
|---|---|
| Unreal Engine 5.4 | Stock 5.4. A Linux or Windows editor build. |
| UEFormat plugin, with the `UEF_SKELETON` change | See [../README.md](../README.md#the-uef_skeleton-change-to-ueformat). |
| A CUE4Parse CLI that can `json` and `export` (UEFormat meshes and anims) | `AJDEV_FMCLI`. Give it your game's AES key yourself; ajdev never handles keys. |
| retoc | https://github.com/trumank/retoc |
| A UE4SS `CXXHeaderDump` of the game | Run the game once with UE4SS and use its "dump CXX headers" keybind. Keep the `CXXHeaderDump` folder. |
| Python 3.9+ | Only the standard library. |
| `../../anim/patch_skeleton_guid.py` | Used by `ship`. Already in this repo. |

## 1. Make the dev project

```bash
# the project shell
mkdir -p HeroGame/Source HeroGame/Plugins
cp devloop/project_template/HeroGame.uproject HeroGame/
cp -r devloop/project_template/Source/. HeroGame/Source/
cp -r config-templates/Config HeroGame/
cp -r /path/to/your/UEFormat HeroGame/Plugins/

# the game's C++ classes as stubs (SystemModule, CommonModule, UIModule, OutgameModule, BattleModule)
python3 devloop/gen_stubs.py /path/to/CXXHeaderDump HeroGame/Source --engine /path/to/UE_5.4/Engine --report stubs_report.md
```

Then build the editor target once (`HeroGameEditor`, Development), for example on Linux:

```bash
/path/to/UE_5.4/Engine/Build/BatchFiles/Linux/Build.sh HeroGameEditor Linux Development -Project=$PWD/HeroGame/HeroGame.uproject -WaitMutex
```

On Windows, right-click the `.uproject`, generate project files, and build `HeroGameEditor` in Visual Studio.
With our dump, a clean build took about 2 minutes on 8 parallel jobs, under a 14 GB memory cap.

### What the stubs are

`gen_stubs.py` turns each game class, struct and enum in the dump into a reflected C++ declaration with the same
name, module, parent and properties. There is no game logic. That is enough for two things:
- the editor can load and save the game's own notify and montage classes, so a rebuilt montage keeps every notify;
- a cooked package names the right `/Script/Module.Class`, so the game loads it with its own code.

Every property is `UPROPERTY(EditAnywhere)`, so you can edit it in the details panel.

Simplifications (all listed in `--report`):
- types that aren't in a stock 5.4 engine (AJ's engine is modified) are left out. An object pointer to one becomes
  a `UObject` pointer;
- a class whose parent is left out is reparented to the nearest ancestor we do have;
- interfaces are skipped;
- enums with no 0 entry get a hidden `_StubZero = 0`, because UHT needs one.

**The one caveat that matters.** The dump has no default values, so every stub property defaults to 0, false or
empty. The cook leaves out a property whose value equals the class default, and the game then uses *its* default.
So if you set a property to 0 or false, and the game's default isn't 0 or false, the game will not see your value.
Use a near value (0.001) or check in game.

`stub_extras/` holds extra code pasted into chosen classes. Right now that is the effect preview for
`AN_PlayEffectBase`, `ANS_PlayEffectBase` and their `_Niagara` versions, and readable notify-track labels for the
hit, camera, sound, speed and move notifies. It only runs in editor preview worlds and is
never cooked. Pass `--extras ""` to leave it out, or add your own: `<Module>/<Class>.h` for lines in the class body,
`<Module>/*.cpp` for code.

`project_template/Source/AJDevTools` is a small editor module: `MontageBuilder`, which rebuilds a montage from a
CUE4Parse JSON dump, a skeleton GUID helper, and the gameplay overlay. It needs no game module.

## 2. Configure

Copy `ajdev.env.example`, fill in your paths, and export `AJDEV_CONFIG=/path/to/your.env`. You can also set any
key in the environment.

## 3. The loop

```bash
python3 ajdev.py fetch Pl01                 # all of Deku's montages (or --moves 'AM_sa0*'; several: fetch Pl01 Pl02)
python3 ajdev.py import Pl01                # into the project, then record a baseline
python3 ajdev.py open                       # GUI editor: open Character/Player/Pl01/Animation/AM_...
python3 ajdev.py status                     # what you changed since the baseline
python3 ajdev.py ship                       # -> AJDEV_WORK/pak/zzz_AJDev_P.utoc/.ucas/.pak/.sig
```

Put the four `zzz_AJDev_P.*` files in your mod folder (where your other mods' paks go) and play the move.

**fetch** exports the montage JSON, every clip the montages use (`.ueanim` and their own notifies), the fighter's
body mesh for the preview, and the shared base body. Some fighters' default costume mesh is a cooked placeholder
(a few KB, one material); fetch then takes the first costume with a real mesh and says so. It also reads the game skeleton's GUID and builds the
gameplay overlay data (see below). `fetch --all` does every fighter that has montages (about 100, roughly 300 MB
each). A failed fighter is reported and the rest go on. Some montages have a segment with no clip (the clip was left
out of the game's cook); they are rebuilt with an empty span there, as in the game, and fetch lists them.

**import** does this, in order:
1. In a fresh project, it imports the base body so UEFormat makes `SK_pl00_001_Skeleton` at the game's path.
2. It imports the fighter mesh and the clips, plus their notifies.
3. It makes empty stand-ins for anything else the montages point at (effects, curves). That way the references
   resolve.
4. It rebuilds each montage with every notify, section and slot.

It also gives the fighter's mesh its game look (below), and makes every one of its clips and montages preview on
that mesh. The skeleton is shared by all fighters, so without this the editor shows whichever fighter it finds.

Stand-ins and re-imported game meshes are tagged `AJDevPlaceholder`, and `ship` refuses to pack them. Packing a
stand-in would replace the real game asset with an empty one. The editor's skeleton GUID is saved for `ship`.

**New bones** (AJ Deluxe): the game's shared skeleton gets extra bones from the Deluxe bone registry
(`DeluxeEdition/skeleton/bones.txt`, packed as `zzz_DeluxeSkeleton_9_P`). Clips store bone indices, so the stand-in
must have exactly the same bones in the same order. Set `AJDEV_SKELETON_REGISTRY` to that folder: then `import` and
`look` refuse any `.ueanim`/`.uemodel` with a bone that is neither vanilla nor registered, append the registered
bones to the stand-in before importing (needs the current AJDevTools: rebuild the project after updating), and fail
if a mesh import adds a bone. `ship` and `pack_cooked.sh` never pack the skeleton itself. To get a new bone, ask the
registry owner to add it (`skeleton_registry.py check FILE...` lists what is missing). Without the variable, imports
run unchecked and a warning says so.

**Adding an effect** in the montage editor: right-click a notify track, then *Add Notify → AN_PlayEffect* (Cascade)
or *AN_PlayEffect_Niagara*. Set `PSTemplate` / `NiagaraTemplate`, `RelativeScale3D` (use 1,1,1, see the caveat
above), `Attached` and `SocketName`. Your effect has to live in the project, under your own folder or at a game
path you mean to replace. The same thing as a script:

```bash
python3 ajdev.py script add_effect_notify.py AJDEV_MONTAGE=/Game/Character/Player/Pl01/Animation/AM_sa000_AttackUnique1_0 \
  AJDEV_EFFECT=/Game/MyMod/P_my_effect AJDEV_TIME=0.25 AJDEV_SOCKET=hand_r
```

The game's own effects are stand-ins in the project (empty), so they preview as nothing. They still play in game,
because the cooked montage points at the game's path.

### The fighter's look

`import` (or `ajdev.py look PlNN` on its own) makes simple preview materials so the fighter isn't grey. It reads
each of the mesh's game material instances for its base color texture (`ColorTexture`) and shadow tint, imports the
texture at its game path, and makes a material instance at the game material's path whose parent is the plain lit
`/Game/AJDev/Preview/M_AJDevPreview`. All of these are tagged placeholders, so they are never shipped; your cooked
montages still point at the game's real materials. It is base color only: no toon shading, outlines or effects.
A real material you made yourself at one of those paths is used as it is.

### Stages

```bash
python3 ajdev.py stage St809                # -> /Game/AJDev/Stages/St809, then open it with File > Open Level
```

`stage` rebuilds a game stage as an editor level, so you can drop a fighter in and look at a move in place. It reads
the level and its streaming sublevels, follows each blueprint actor's components to their blueprint templates
(`stage.py`), exports every static mesh used, and places them with their world transforms (instanced meshes too).
Materials get the same base-color preview as fighters (`BaseColor`, `TexBC` or `0_BaseColor` texture), and the
stage's own lights are added, all movable (the level needs no light build). A sky light and atmosphere are added,
and a plain sun when the stage has none of its own (in the `AJDevPreview` folder); the game lights most stages from a
sky blueprint that isn't rebuilt.

It is a look-alike, not the game's level: no blueprints, decals, post process, breakables or gameplay actors.
Meshes hidden in game (collision) are left out unless you pass `--hidden`. The level lives under `/Game/AJDev/` and
is a placeholder like the meshes, so `ship` never packs it. `--level /Game/...` takes a level that isn't at
`/Game/Stage/<name>/<name>`.

### Gameplay overlay in the preview

The montage editor's preview draws what the game would do with the move, from the fighter's DB data
(`HeroGame/Content/DB/Character/Player/PlNN`, fetched into `overlay.json` and installed by `import` to
`Saved/AJDev/overlay_PlNN.json`; `ajdev.py overlay PlNN` refreshes only that):

- **body capsule** (green, with a facing arrow). It follows the root bone, so it moves with root motion;
- **hitboxes** while an `ANS_AttackMelee` is active: spheres at the DB's socket and offset. Red when the notify's
  `MeleeName` is set, orange when the attack was guessed from the montage name (the game picks it in code, so
  `AM_at002_Attack1_2` → `Melee_Ground_2`; see `overlay.py`), magenta when the socket is missing on the mesh, grey
  when there is no data;
- **action cameras** (`ANS_ActionCameraStart`): the camera frustum from its location, rotation and FOV. The frame is
  approximate;
- **sounds** (`AN_PlaySound`): a short yellow tick at the bone.

The notify track also shows readable labels: `Hit [Melee_Ground_2]`, `FX P_ef_...`, `Sound ...`, `Camera fov 60`,
`Speed x0.5`, `Move H ...`.

Console (`~` in the editor): `ajdev.Overlay 0|1|2` (off, on, on and log to the Output Log),
`ajdev.Overlay.MeshYaw` (mesh yaw inside the character, default -90), and `ajdev.PreviewAt 0.2` (pause every
preview at 0.2 s, handy for looking at a short hit window).

**ship** cooks only the changed or new packages (`-cooksinglepackagenorefs`). It swaps your skeleton's GUID for the
game's in the cooked files, packs with `retoc to-zen --version UE5_4`, and writes `contents.txt`. `--only /Game/X`
limits what it packs. It warns when an asset was rebuilt without some game fields (stub limits; see the import log).

**test** runs your own `AJDEV_TEST_CMD PlNN MOVE...`, with `AJDEV_PAK` set. Use it to install the pak into a test
copy of the game, start a match and press the buttons. We don't ship one, because launching the game depends on
your setup.

Other commands:
- `ajdev.py script NAME.py KEY=VALUE...` runs any editor Python script headless (scripts in `ue/` are found by
  name);
- `ue/mark_placeholder.py AJDEV_PATHS="..."` tags assets you re-created only so references resolve;
- `ajdev.py baseline` accepts the current state as unchanged.

## Limits

- **No gameplay in the editor.** The stubs have no game code, so Play-In-Editor doesn't run a match. You preview
  animation and effects in the montage editor; hitboxes, cameras and sounds are drawn from data (see above), not
  simulated. Which attack entry a move uses is a guess from its name unless `MeleeName` is set.
- **No new shaders from a Linux cook.** A cook on Linux only makes Linux shader formats, and the game runs D3D
  (SM6). New materials or Niagara renderers with new shaders need a Windows cook, or must use the game's existing
  materials. Effects built from the game's existing materials and textures are fine.
- **Default values** (see the caveat above).
- **Fighters other than Pl01 and Pl02** go through the same code, but we have not tested them.
- **Preview look is base color only**: no toon shading, outlines or effects; costume color slots use the first color
  variant. Stages are a look-alike without blueprints, decals or post process.

## Files

| File | What it is |
|---|---|
| `ajdev.py` | The CLI. |
| `ajdev.env.example` | Settings template. |
| `overlay.py` | Fighter DB JSON → the overlay data (hitboxes, capsule, projectiles). |
| `gen_stubs.py` | UE4SS `CXXHeaderDump` → UE 5.4 C++ stub modules. |
| `stub_extras/` | Extra class code for the stubs (editor effect preview, readable notify labels). |
| `project_template/` | `HeroGame.uproject`, the editor target, and the `AJDevTools` module. |
| `stage.py` | Level JSON → world-space mesh placements (blueprint templates, attach chains, instances). |
| `ue/ajdev_import.py` | Editor side of `import` and `look`. |
| `ue/ajdev_stage.py` | Editor side of `stage`. |
| `ue/ajdev_ue.py` | Helpers the editor scripts share (import, placeholder tags, preview materials). |
| `ue/add_effect_notify.py` | Adds an effect notify to a montage. |
| `ue/mark_placeholder.py` | Tags or untags stand-ins. |
| `../tests/test_devloop.py` | `gen_stubs.py` and helper tests on a tiny made-up dump (`python3 -m unittest discover -s tests`). |
| `../tests/test_overlay.py` | `overlay.py` tests on made-up DB JSON. |
| `../tests/test_stage.py` | `stage.py` tests on made-up level JSON. |
