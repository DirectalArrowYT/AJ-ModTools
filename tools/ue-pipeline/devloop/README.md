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

Not tested yet: Windows, and fighters other than Deku.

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
`AN_PlayEffectBase`, `ANS_PlayEffectBase` and their `_Niagara` versions. It only runs in editor preview worlds and is
never cooked. Pass `--extras ""` to leave it out, or add your own: `<Module>/<Class>.h` for lines in the class body,
`<Module>/*.cpp` for code.

`project_template/Source/AJDevTools` is a small editor module: `MontageBuilder`, which rebuilds a montage from a
CUE4Parse JSON dump, and a skeleton GUID helper. It needs no game module.

## 2. Configure

Copy `ajdev.env.example`, fill in your paths, and export `AJDEV_CONFIG=/path/to/your.env`. You can also set any
key in the environment.

## 3. The loop

```bash
python3 ajdev.py fetch Pl01                 # all of Deku's montages (or --moves 'AM_sa0*')
python3 ajdev.py import Pl01                # into the project, then record a baseline
python3 ajdev.py open                       # GUI editor: open Character/Player/Pl01/Animation/AM_...
python3 ajdev.py status                     # what you changed since the baseline
python3 ajdev.py ship                       # -> AJDEV_WORK/pak/zzz_AJDev_P.utoc/.ucas/.pak/.sig
```

Put the four `zzz_AJDev_P.*` files in your mod folder (where your other mods' paks go) and play the move.

**fetch** exports the montage JSON, every clip the montages use (`.ueanim` and their own notifies), the fighter's
body mesh for the preview, and the shared base body. It also reads the game skeleton's GUID. Montages with an
empty segment are skipped for now, and fetch lists them.

**import** does this, in order:
1. In a fresh project, it imports the base body so UEFormat makes `SK_pl00_001_Skeleton` at the game's path.
2. It imports the fighter mesh and the clips, plus their notifies.
3. It makes empty stand-ins for anything else the montages point at (effects, curves). That way the references
   resolve.
4. It rebuilds each montage with every notify, section and slot.

Stand-ins and re-imported game meshes are tagged `AJDevPlaceholder`, and `ship` refuses to pack them. Packing a
stand-in would replace the real game asset with an empty one. The editor's skeleton GUID is saved for `ship`.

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
  animation and effects in the montage editor. Hitboxes, cameras and gameplay notifies only do something in game.
- **No new shaders from a Linux cook.** A cook on Linux only makes Linux shader formats, and the game runs D3D
  (SM6). New materials or Niagara renderers with new shaders need a Windows cook, or must use the game's existing
  materials. Effects built from the game's existing materials and textures are fine.
- **Default values** (see the caveat above).
- **Montages with empty segments** are skipped by fetch until `MontageBuilder` handles them.
- **Fighters other than Pl01** go through the same code, but we have not tested them.

## Files

| File | What it is |
|---|---|
| `ajdev.py` | The CLI. |
| `ajdev.env.example` | Settings template. |
| `gen_stubs.py` | UE4SS `CXXHeaderDump` → UE 5.4 C++ stub modules. |
| `stub_extras/` | Extra class code for the stubs (editor effect preview). |
| `project_template/` | `HeroGame.uproject`, the editor target, and the `AJDevTools` module. |
| `ue/ajdev_import.py` | Editor side of `import`. |
| `ue/add_effect_notify.py` | Adds an effect notify to a montage. |
| `ue/mark_placeholder.py` | Tags or untags stand-ins. |
| `../tests/test_devloop.py` | `gen_stubs.py` and helper tests on a tiny made-up dump (`python3 -m unittest discover -s tests`). |
