# Animation tools for All's Justice

Tools to put new animations into *MY HERO ACADEMIA: All's Justice* (AJ, Unreal Engine 5.4). They cover two jobs:

- **A.** Take an animation you made in Blender and turn it into a cooked AJ AnimSequence.
- **B.** Retarget *MY HERO ULTRA RUMBLE* (UR) animations, such as emotes, onto AJ fighter skeletons.

The scripts are Python 3.8 or newer and use only the standard library. They do not need numpy. Two scripts run
inside other programs: `ue/import_anims.py` runs in the UE editor, and `blender/bake_ue_scale.py` runs in Blender.

No game files are included. You export what you need from your own copy of the games.

See [What was tested](#what-was-tested) before you rely on a script.

## Contents

| File | What it does |
| --- | --- |
| `uefmt.py` | Shared code: quaternion math, `.ueanim` read/write, PSA and `.uemodel` readers, skeleton JSON reader. Also `uefmt.py info FILE`. |
| `psa2ueanim.py` | PSA (or a `bake_ue_scale.py` JSON) to `.ueanim`. |
| `ur_retarget.py` | Retargets a UR clip onto an AJ skeleton. |
| `ur_face_timeline.py` | Reads the face notifies out of UR sequence JSON. |
| `bake_face.py` | Bakes AJ face clips into a body clip, from that timeline. |
| `make_loop.py` | Makes a breathing loop, or a 2-frame hold, from a clip's last frame. |
| `fixtwist.py` | Spreads forearm roll over elbow, wrist helper and hand, so the forearm doesn't candy-wrap. |
| `patch_skeleton_guid.py` | Swaps your stand-in skeleton's GUID for AJ's in cooked files. Can also find both GUIDs. |
| `ue/import_anims.py` | UE editor script: imports a list of `.ueanim` files on AJ's skeleton. |
| `ue/ue_build.sh` | Runs the editor headless to import, or to cook. |
| `blender/bake_ue_scale.py` | Blender script: bakes an action by UE's scale rules, for clips with scaled bones. |
| `tests/test_synthetic.py` | Tests every script above on made-up skeletons and clips. |

Every script prints its usage with `--help`.

## Setup

You need these public tools.

- **FModel** ([fmodel.app](https://fmodel.app)). It exports game assets. Set your AES key in FModel yourself.
  In the export settings, pick **UEFormat** for meshes and animations if you want `.uemodel`/`.ueanim`, or
  **ActorX** if you want `.psk`/`.psa`. Use *Save Properties* (JSON) for skeletons and sequences.
- **Blender 4.5 or newer** with the PSK/PSA add-on. We use the fork at
  [github.com/DirectalArrowYT/io_scene_psk_psa](https://github.com/DirectalArrowYT/io_scene_psk_psa). Its
  *Fix Bone Tails* option keeps the PSK bone orientations, and `bake_ue_scale.py` reads them back.
  The upstream add-on also exports PSA. Only `bake_ue_scale.py` needs the fork.
- **Unreal Engine 5.4** with a project named **HeroGame**, so `/Game` matches the game's `HeroGame/Content`.
  The [ue-pipeline](../ue-pipeline/) kit describes this stub project.
- The **UEFormat** plugin ([github.com/h4lfheart/UEFormat](https://github.com/h4lfheart/UEFormat)) in that
  project. It imports `.ueanim` and `.uemodel`.
- **retoc** ([github.com/trumank/retoc](https://github.com/trumank/retoc)). It packs cooked files into IoStore.
- A **signature bypass** for the game, so it loads your paks. See [packing.md](../../research/packing.md).

### The stand-in skeleton

Your clips must be on AJ's shared fighter skeleton, `SK_pl00_001_Skeleton`. You make a copy of it in your project:

1. Export `SK_pl00_001` as a `.uemodel` with FModel.
2. Import it into `/Game/Character/Player/Pl00/Model/Pl00_001/Mesh`. This makes
   `/Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Skeleton`.
3. Never pack these stand-in assets. The game has the real ones.

Your copy gets a new GUID. `patch_skeleton_guid.py` fixes that after the cook.

### Optional: headless import patch for UEFormat

The UEFormat importer opens an options dialog for each animation. A headless editor crashes on that dialog. We
patched `UEFAnimFactory::FactoryCreateFile` in `Source/UEFormat/Private/Factories/UEFAnimFactory.cpp`. If the
environment variable `UEF_SKELETON` is set, it uses that skeleton and skips the dialog. Put this right after
`Data.Read()`, and turn the existing `if (SettingsImporter->bInitialized == false)` into the `else if`:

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
    // ... the plugin's dialog code, unchanged ...
}
```

We also skip tracks for bones the skeleton doesn't have, in the loop over tracks:

```cpp
FName BoneName = Track.TrackName.c_str();
if (Skeleton && Skeleton->GetReferenceSkeleton().FindBoneIndex(BoneName) == INDEX_NONE)
{
    UE_LOG(LogTemp, Warning, TEXT("UEF anim %s: bone %s not in skeleton, skipped"), *Name.ToString(), *BoneName.ToString());
    continue;
}
```

Your plugin version may differ. Fit the code to it. Without the patch, import the `.ueanim` files from the
editor UI (drag them into the Content Browser and pick `SK_pl00_001_Skeleton`). Then skip `ue_build.sh import`.

## Pipeline A: Blender to a cooked AnimSequence

1. **Get a starting rig.** Export a fighter mesh (`.psk`) and a clip (`.psa`) with FModel. Import them into
   Blender with the PSK/PSA add-on. Keep the bone names. AJ fighters share `SK_pl00_001_Skeleton`.
2. **Animate.** Make your action at 30 fps. Most AJ clips are 30 fps.
3. **Export.** Export the action as a PSA from Blender.
   If your clip scales bones, use `bake_ue_scale.py` instead (see [below](#blenderbake_ue_scalepy)).
4. **Convert.** Turn the PSA into a `.ueanim`:
   ```
   python3 psa2ueanim.py my_clip.psa my_clip.ueanim --objpath /Game/Character/Player/Pl01/Animation/cp/cp003_MyPose
   ```
   Add `--metres` if your Blender scene is in metres. Check the result with `python3 uefmt.py info my_clip.ueanim`.
5. **Optional fixes.**
   - `fixtwist.py` if the forearm twists badly in game.
   - `make_loop.py` if you need a looping hold of the last pose.
6. **Write a manifest.** A JSON list, one entry per clip:
   ```json
   [{"file": "/abs/path/my_clip.ueanim", "dest": "/Game/Character/Player/Pl01/Animation/cp",
     "name": "cp003_MyPose", "root_motion": false}]
   ```
7. **Import.** Set `UE_EDITOR_CMD` and `UE_PROJECT`, then run `ue/ue_build.sh import manifest.json`.
   It prints one `ok` or `FAIL` line per clip.
8. **Cook.** `ue/ue_build.sh cook /Game/Character/Player/Pl01/Animation/cp`. The default platform is `Windows`.
   Set `UE_PLATFORM` to change it. Cooked files land in `Saved/Cooked/<platform>/HeroGame/Content`.
9. **Patch the skeleton GUID.** Copy the cooked output to a work folder first. Then:
   ```
   python3 patch_skeleton_guid.py patch work/HeroGame/Content --from EDITOR_GUID --to GAME_GUID
   ```
   See [Finding the GUIDs](#finding-the-guids).
10. **Keep only your files.** Delete the stand-in skeleton and mesh folders, and anything else that isn't yours.
11. **Pack.** `retoc to-zen --version UE5_4 work/ zzz_MyMod_P.utoc`. Add a `.sig` with the same base name
    (copy any of the game's). See [packing.md](../../research/packing.md).
12. **Install.** Put the files in `HeroGame/Content/Paks/~mods/`. The signature bypass must be installed.

### Using your clip in game

The simple way: give your clip the **same path and name as a vanilla AnimSequence**, with the same length and
frame rate. The game's montages then play your clip. You don't need new montages or data rows.

New moves or new poses need montages and data rows. See [Manual steps](#manual-steps).

### Finding the GUIDs

`patch_skeleton_guid.py find` lists 16-byte runs that are in every file you give it. It skips text and
low-entropy runs.

- **EDITOR_GUID**: give it 3 to 5 of your own cooked clips (`.uexp`), made on the stand-in skeleton.
- **GAME_GUID**: give it 3 to 5 vanilla AJ clips from different fighters. Turn them into legacy files first with
  `retoc to-legacy`.

```
python3 patch_skeleton_guid.py find mine/a.uexp mine/b.uexp mine/c.uexp
```

On our own cooked clips this printed one candidate. To get AJ's own `SK_pl00_001_Skeleton` GUID, run `find` on a
few of the game's own fighter animations exported from your copy (FModel can save their raw `.uasset`/`.uexp`).
A game update could change it, so check again after a patch.

`patch` takes raw bytes or FModel's dashed FGuid form. It says which byte order it found. Use `--dry-run` first.
It fails if the `--from` GUID is in no file.

## Pipeline B: UR animations onto AJ fighters

### What to export

With FModel, from UR:
- the clip as `.psa` (ActorX), for example `HerovsGame/Content/Character/ChNNN/Animation/em/emNNN_EmotionActNNN`;
- the UR skeleton as JSON (*Save Properties*). We used `SK_Ch000_Default_00_Skeleton`;
- the clip's sequence JSON, for the face notifies.

From AJ:
- `SK_pl00_001_Skeleton` as JSON;
- the fighter's face clips as `.ueanim`, from `HeroGame/Content/Character/Player/PlNN/Animation/fa`;
- the fighter's idle as `.psa`, `Animation/co/co000_Idle`, or the fighter's mesh as `.uemodel`. This gives the
  fighter's own bone lengths.

### UR and AJ character ids

UR `ChNNN` is AJ `PlNN` (same number), except:

| AJ | UR |
| --- | --- |
| Pl39 | Ch015 |
| Pl56 | Ch105 |
| Pl58 | Ch109 |
| Pl60 | Ch103 |
| Pl213 | Ch111 |
| Pl221 | Ch104 |
| Pl224 | Ch114 |

Check that the UR character exists before you start.

### Steps

1. **Retarget the body.**
   ```
   python3 ur_retarget.py em001_EmotionAct001.psa ur_em001.ueanim \
       --ur-skeleton SK_Ch000_Default_00_Skeleton.json --aj-skeleton SK_pl00_001_Skeleton.json \
       --lengths co000_Idle.psa --objpath /Game/Character/Player/Pl01/Animation/cp/cp003_CustomPoseStart1
   ```
2. **Read the face timeline.**
   ```
   python3 ur_face_timeline.py faces.json em001_EmotionAct001.json
   ```
   Entries are keyed by file name without the extension.
3. **Bake the faces in.**
   ```
   python3 bake_face.py ur_em001.ueanim ur_em001_face.ueanim --skeleton SK_pl00_001_Skeleton.json \
       --fa-dir fa/ --timeline faces.json --key em001_EmotionAct001
   ```
4. **Make the loop and the end.**
   ```
   python3 make_loop.py ur_em001_face.ueanim loop.ueanim --skeleton SK_pl00_001_Skeleton.json
   python3 make_loop.py ur_em001_face.ueanim end.ueanim --hold
   ```
5. **Import, cook, patch and pack** as in Pipeline A, steps 6 to 12.

### How the retarget works

- Bones are matched by name, ignoring case. `--bone-map` adds pairs as JSON: `{"AJ_bone": "UR_bone"}`.
- Each bone's world rotation change from its rest pose is copied:
  `W_aj(t) = W_ur(t) * inverse(Wrest_ur) * Wrest_aj`.
- `jointroot` and `COG` take UR's movement, scaled by the ratio of the two `jointroot` heights.
- Root motion is dropped unless you add `--root-motion`.
- Face bones are left at rest unless you add `--keep-face`. AJ faces come from `bake_face.py` instead.
- `AC_L_neckguard`, `AC_R_neckguard` and `AC_B_neckguard` follow the neck's rotation (`--neckguard-follow`,
  default 1.0).
- `--lengths` uses the fighter's own bone lengths for every bone except `root`, `jointroot` and `COG`. It also adds
  rest tracks for AJ bones UR doesn't have. Without it, the shared skeleton's lengths are used.

An example `--bone-map` file, for a UR rig that names a bone differently:

```json
{"L_wrist_EX": "L_forearm_twist", "R_wrist_EX": "R_forearm_twist"}
```

These names are only an example. Look at both skeleton JSON files to see what doesn't match.

### Face notifies

UR sequences have `ANS_FacialAnimation` notifies, such as `FaceAct002`. `bake_face.py` maps each one to the
fighter's clip with the same suffix, such as `fa001_FaceAct002`. If the fighter has no such clip, it tries the next
lower `FaceAct`, then swaps `DmgWeak` and `DmgStrong`, then swaps `Attack` and `AttackPre`. The last face holds to
the end of the clip unless you pass `--no-hold`. You can write your own timeline with `--spec` instead.

## Manual steps

Some steps used private tools. Do them by hand in the UE editor.

- **Montages.** New moves and custom poses play AnimMontages. Make one per clip in the editor (right-click the
  AnimSequence, *Create AnimMontage*). Copy the slot and sections from a vanilla montage of the same kind. Custom
  pose number `k` uses three montages: `AM_cp{3k}_CustomPoseStart{k}`, `AM_cp{3k+1}_CustomPoseLoop{k}` and
  `AM_cp{3k+2}_CustomPoseEnd{k}`.
- **Data rows.** A new pose needs Customize item rows. See [datatables.md](../../research/datatables.md) and
  [characters.md](../../research/characters.md).
- **Cameras.** Some custom poses have their own camera. We could not set one without native code. It is not
  covered here.

## Script usage

### psa2ueanim.py

```
psa2ueanim.py INPUT OUTPUT [--objpath /Game/...] [--sequence NAME] [--metres] [--no-scale]
                           [--rules raw|mesh] [--model MESH.uemodel] [--skeleton SKEL.json]
```

- INPUT is a `.psa`, or a JSON from `bake_ue_scale.py`.
- `--sequence` picks a sequence when the PSA has more than one.
- `--metres` multiplies positions by 100.
- `--no-scale` drops the scale tracks.
- `--rules mesh` is for a clip exported against a fighter mesh whose rest differs from the skeleton's. It uses the
  skeleton's translation retargeting modes (`--skeleton`, plus `--model` for the mesh rest):
  - *Skeleton*: the position becomes the skeleton rest;
  - *AnimationScaled*: the position is divided by mesh length over skeleton length;
  - *Animation*: the difference between the two rests is subtracted.
- `--rules raw` (the default) leaves positions alone.

### ur_retarget.py

```
ur_retarget.py INPUT OUTPUT --ur-skeleton UR.json --aj-skeleton AJ.json [--lengths FILE]
               [--objpath /Game/...] [--sequence NAME] [--bone-map MAP.json]
               [--keep-face] [--root-motion] [--neckguard-follow 1.0]
```

INPUT is a UR `.psa` or `.ueanim`. `--lengths` takes a fighter `.psa` (frame 0 is used), a `.uemodel` or a skeleton
JSON. See [How the retarget works](#how-the-retarget-works).

### ur_face_timeline.py

```
ur_face_timeline.py OUT.json SEQUENCE.json [SEQUENCE.json ...]
```

It writes `{key: {"len": seconds, "faces": [[id, start, duration, blend_in, blend_out], ...]}}`.

### bake_face.py

```
bake_face.py INPUT OUTPUT --skeleton AJ.json --fa-dir FA_DIR (--timeline T.json --key KEY | --spec SPEC.json)
             [--base FA_CLIP] [--no-hold]
```

`--fa-dir` is the folder of the fighter's `fa*.ueanim` clips. `--base` is the face used where no notify is active.

### make_loop.py

```
make_loop.py INPUT OUTPUT --skeleton AJ.json [--seconds 2.4] [--amount 1.0] [--fps 30] [--objpath /Game/...]
make_loop.py INPUT OUTPUT --hold
```

The breathing loop needs the bones `waist`, `chest`, `neck`, `head`, `L/R_collar` and `L/R_leg`. The loop starts and
ends on the input's last pose. `--hold` writes 2 frames of that pose.

### fixtwist.py

```
fixtwist.py INPUT OUTPUT [--share 0.35] [--start L,R] [--no-gauntlet] [--print]
```

- The elbow gets `--share` of the forearm roll, and the hand gets the rest.
- `*_wrist_EX` gets half the hand's roll.
- The hand's final orientation does not change.
- `AC_*_grenade` turns with the fist unless you pass `--no-gauntlet`.
- For an intro and its loop, pass the intro's end roll (from `--print`) to the loop with `--start`.

### patch_skeleton_guid.py

```
patch_skeleton_guid.py patch COOKED_DIR --from EDITOR_GUID --to GAME_GUID [--min N] [--dry-run]
patch_skeleton_guid.py find FILE [FILE ...] [--not FILE ...]
```

See [Finding the GUIDs](#finding-the-guids).

### ue/ue_build.sh and ue/import_anims.py

```
ue_build.sh import MANIFEST.json
ue_build.sh cook /Game/Dir [/Game/Dir ...]
```

Environment variables:

| Variable | Meaning |
| --- | --- |
| `UE_EDITOR_CMD` | Path to `UnrealEditor-Cmd` (or `UnrealEditor-Cmd.exe` from Git Bash). |
| `UE_PROJECT` | Your `.uproject`. |
| `UEF_SKELETON` | Skeleton for the import. The default is the stand-in `SK_pl00_001_Skeleton` path. |
| `UE_PLATFORM` | Cook platform. The default is `Windows`. |

Logs go next to the `.uproject`: `import_anims.log`, `editor_import.log` and `cook.log`. You can also run
`import_anims.py` yourself with `-run=pythonscript`. Its docstring lists the variables it reads.

### blender/bake_ue_scale.py

```
blender -b scene.blend --python bake_ue_scale.py -- --out OUT.json [--armature NAME] [--action NAME]
                                                   [--start F] [--end F] [--fps FPS]
```

Then run `psa2ueanim.py OUT.json OUT.ueanim`.

Use it only when your clip scales bones. Blender and UE handle a scaled parent differently. In Blender, a parent's
scale shears its children. In UE, a child's rotation ignores the parent's scale. So the same keys look different.
This script reads each bone's pose in Blender and rebuilds the keys by UE's rules:
`t = inverse(R_parent) (P - P_parent) / S_parent`, `r = inverse(R_parent) R`, `s = S / S_parent`.
UE then shows each bone where Blender shows it. Only shear inside one bone is lost.

It uses the fork's bone orientations if the add-on is installed. Otherwise it uses Blender's and prints a warning.
It skips the fork's control-rig bones.

## Notes on the formats

- PSA is UE space with Y mirrored. Positions are `(x, -y, z)`. Rotations are `(qx, -qy, qz, qw)`, and the root
  bone's rotation is also conjugated. This matches FModel's own `.ueanim` export.
- `.ueanim` files are written as UEFormat version 10, uncompressed. GZIP-compressed files can always be read.
  ZSTD-compressed files can be read only if the Python module `zstandard` is installed.
- The UEFormat importer holds each key until the next one. It does not blend between keys. A track with no position
  keys gets (0, 0, 0). The scripts warn when they write such a track.

## What was tested

These checks were run on this machine. `tests/test_synthetic.py` builds made-up AJ-like and UR-like skeletons,
PSA files and `.uemodel` files, and runs every script on them. Run it with
`python3 tests/test_synthetic.py SCRATCH_DIR`. It passed with no failures.

- Every script passes a syntax check and `--help`. (`bake_ue_scale.py` only passes the syntax check: it needs
  Blender.)
- `psa2ueanim.py`: forward kinematics of the output matches the PSA's own pose to 0.00001 cm.
- `ur_retarget.py`: world rotation changes match the source exactly, and `--lengths` gives the fighter's lengths.
- `psa2ueanim.py --rules mesh` maps the mesh rest back to the skeleton rest.
- We also compared the outputs with the private scripts these were cleaned up from, on the same made-up inputs.
  `psa2ueanim.py`, `ur_retarget.py` (with `--keep-face`, and with `--lengths`), `bake_face.py`, `make_loop.py` and
  `fixtwist.py` gave the same numbers (largest difference 0).
- `patch_skeleton_guid.py find` gave exactly one candidate on 5 of our own cooked clips, and it was the right GUID.
  `patch` was tested on synthetic files.

The private scripts were used to make animations that play in game. We cooked those with
`-targetplatform=Linux`, and those files worked. Your output should be the same, since the numbers match.

## What was not tested

- These cleaned-up scripts were **not** run through the UE editor, a cook or the game.
- `ue/import_anims.py` and `ue/ue_build.sh` were not run. The originals did the same steps.
- Cooking with `UE_PLATFORM=Windows` was not tested. We only cooked for Linux.
- `blender/bake_ue_scale.py` was not run: Blender was not installed on the test machine.
- Two of the original retarget scripts needed numpy, which wasn't available, so they weren't compared.
- `.ueanim` files with ZSTD compression were not tested.

## Not included

- Moves and edits made for one Deluxe Edition fighter, such as arm edits and custom move clips.
- A mesh tool for moving UR meshes onto AJ skeletons. It was specific to one fighter.
- Our private Blender add-on, montage builder and asset JSON tool. Montages are a [manual step](#manual-steps).
- Custom pose cameras. They need native code.
- Test-harness scripts.

## License

MIT. See [LICENSE](LICENSE). No script contains GPL code. `blender/bake_ue_scale.py` calls the PSK/PSA add-on's
functions at run time if the add-on is installed. It does not copy the add-on's code. The add-on is under its own
license.
