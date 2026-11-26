# Costumes, meshes and materials in All's Justice

Research notes from building the AJ Deluxe Edition mod. They assume you know FModel, retoc and basic UE 5
asset types. AJ is built on UE 5.4. Paths below are game paths under `HeroGame/Content/` (written `/Game/...`).

Status labels matter here. "Tested" means we saw it work in game. "Built" means it compiles and packs but nobody
has checked it in game yet.

## 1. How AJ picks a costume

The costume string is `co_plNN_GGCC`:
- `NN` is the character id (`pl01` = Deku, `pl02` = Bakugo, `pl39` = Shigaraki...).
- `GGCC` is the costume row's `AssetId` from `DT_06_Item_Costume` (see `datatables.md`). `GG` is the group
  (the outfit), `CC` is the colour.

What the game loads for that string (found in `HeroGame.log`):
- **One full-body mesh per group:** `/Game/Character/Player/PlNN/Model/PlNN_GG00/Mesh/SK_plNN_GG00`.
  Deku's `SK_pl01_000` is all of him, head included. There is no separate head mesh.
- If that mesh is missing, the game quietly falls back to `SK_pl01_000` (Deku). No error on screen.
- `PA_PlNN` is not used for costume loading.
- Group `00` is read as group 1 in some places (mesh `_100`). The base outfit of most fighters is AssetId
  `1..10`, but to wear mesh `_000` plus the materials in `PlNN_0CC`, the row needs AssetId `9CC` (`901..910`).
  We hit this when adding a new fighter (Pl15) and solved it by giving his rows `9CC` ids.
- Some groups ship a "stub" mesh: about 37 KB, one `lambert1` slot, no body. Rows that point at these show a card
  and an empty model. Check the mesh before you enable a hidden row.

### Colours come from the material slot name

This is the most useful thing to know before you build a costume mesh.

- A slot whose name ends in `_CV` is a colour-variant slot. For colour `CC`, the game rewrites the slot name and
  loads the material from that colour's folder. Example: slot `MII_Pl01300_body_GPA_TM_CV` in colour `302` loads
  `/Game/Character/Player/Pl01/Model/Pl01_302/Mat/MII_Pl01302_body_GPA_TM`.
- It also loads the outline material next to it: the same name plus `_OLM`.
- So **every colour folder must hold the full set of `_CV` material instances**, with the same names apart from
  the colour digits.
- A slot without `_CV` keeps the material the mesh was saved with (plus its `_OLM`). You can point such a slot at
  any existing AJ material. We used this to give a ported body AJ's own head materials
  (`Pl01_000/Mat/MII_Pl01000_face_GPA_TM`, `_eye_GPD`, `_eyeshadow`, `_hair`), so the head shades exactly like
  vanilla.
- The rewrite swaps the `Pl<id>100`-style part of the name. For a cloned character id this never matches, so a
  clone needs a native hook (or its own materials) to get colours. We handled that in our clone hook.

### Hide flags in slot names

`_hideA`, `_hideB`, `_ShideA`, `_ShideB`, `_ShideE`... in a slot name are flags the game reads to hide or show a
section (arm-break states, Rising-only parts, customize "arrange" variants). Keep the original names when you
port a mesh. If you graft a section from another character and want it always on, drop the suffix.

Example: Rising Deku (Pl203) has blue eye-flame sections named `..._EFeye_ShideE`. On Pl203 only one customize
arrange shows them. On our OFA clones we removed `_ShideE` and they always draw.

## 2. Mesh and skeleton setup

- **All AJ fighters share one skeleton:** `SK_pl00_001_Skeleton` (in the Pl00 folder). A new body only has to
  be skinned to that skeleton. Bone names must stay exactly the same.
- Face animation is bone-driven, not morph targets. If you import a mesh with shape keys, you have to turn the
  expressions into face-bone weights and poses (we did this for a custom fighter; it was a lot of work).
- A new costume mesh in our project used:
  - AJ's skeleton (the UEFormat importer needs the skeleton path up front; we passed it as `UEF_SKELETON`,
    otherwise a dialog opens and the headless editor crashes);
  - AJ's existing physics asset for that fighter (e.g. `.../Pl01_001/Mesh/SK_pl01_001_PhysicsAsset`) and shadow
    asset;
  - the post-process anim BP `ABP_Pl00_Ex`.
- In the editor project these AJ assets are stand-ins at the same path. Only the costume's own folders are cooked
  and packed. At runtime the cooked mesh points at the real AJ assets.
- Our clone meshes have no sockets and still worked. We did not test what depends on sockets.

### Outlines (vertex colour)

AJ draws its toon outline as a second shell pushed out along the normal. The width comes from vertex colour 0:

| Channel | Meaning |
|---|---|
| R | Outline width. 127 is full width. 64-80 on cheeks and jaw. 0 = no outline (eyes). |
| G | 0 |
| B | Face-region flag (255 on most of the face) |
| A | 255 |

Pitfalls:
- A mesh with no vertex colours gets white, R = 255. That is twice AJ's widest outline. Thick outlines on an
  imported mesh almost always mean missing vertex colours.
- Ripped AJ meshes store the sRGB-encoded byte. The cooked value is linear: a file value of 187 is 127 in the
  game. Convert when you export, or the width is wrong.
- Outlines tear where a vertex is split with two different normals (UV seams, neck seam). Average the normals of
  vertices that share a position (we used "within 80 degrees") before export.
- Don't use Blender's Merge by Distance on a ripped face. It welds lips and eyelids. Weld only vertices that also
  share weights, shape-key offsets and roughly the same normal.

### Alpha-cut parts

OJ2 hid hair cards and eye cut-outs with texture alpha (alpha-tested materials). AJ's character materials are not
alpha-tested, so those parts draw as solid cards. We dropped every triangle whose UV centre sits under alpha 128
at conversion time. OJ2's soft `eyeshadow` overlay (faded by vertex alpha) draws as a dark band in AJ, so we
dropped it.

## 3. Material instances and parameters

Naming:
- `MII_PlNNGCC_<part>` = a character material instance (e.g. `MII_Pl01302_body_GPA_TM`).
- `..._OLM` = its outline material.
- Common parents live under `/Game/Character/Player/Common/Mat/...`, e.g. `MI_pl_Default`, `MI_pl_Default_A`,
  `MI_pl_Default_EMD`, `MI_pl_Translucent`. Some fighters have their own parent (Rising Deku:
  `MI_pl_Default_EMD_pl203`).
- Suffixes like `_GPA`, `_GPB`, `_GPD`, `_GPF` and `_TM` appear on most slots. We kept them as-is and did not work
  out what each one means.

Parameters we touched or saw:
- `ColorTexture`: the main colour (diffuse) texture.
- `ColorOverwriteTexture`: a second colour texture. On OJ2 Bakugo's face, `faceB_D` (with the eye mask painted in)
  is `ColorTexture` and `faceA_D` (no mask) is `ColorOverwriteTexture`.
- Toon shading scalars/vectors on the base parents: `ShadowColor`, `ToonRimLightColor`, `RimColorScale`,
  `RimThreshould` (sic), `RimThreshouldY`, `CellShadingLutV`, `ToonLightArea`, `CascadeShadowFactor`,
  `AmeComiShadowFrequency`, `Transparency`, `RefractionDepthBias`.
- `EmissiveMaskScale*`: driven by the game in Rising on `MI_pl_Default_EMD_pl203`. That is how Rising Deku's
  Full Cowl lines appear. A material that uses this parent gets the lines for free when the character is in
  Rising.
- `EM_ColorEdit`, `EM_GradientColor`: the glow colour on Rising Deku's eye-fire materials. Their textures are near
  grey, so this parameter is the colour. We turned the blue flame orange by changing only these.

Many character MIs have **no tint parameter**. The colour is in the texture. For a recolour you either edit the
texture or switch to a parent that has a tint.

### Three ways we made material instances

1. **In the editor (UE 5.4 project).** Export the source MI with its properties (FModel/CUE4Parse property JSON),
   create a `MaterialInstanceConstant` with the same parent path and parameters, cook. The parent does not need to
   be real in the project: we made stub parents at the same `/Game/...` path with matching parameter names. The
   cooked MI references the path, and AJ's real parent is used at runtime. Don't pack the stubs.
2. **Cloning cooked MIs.** Take a cooked MI (`retoc to-legacy`), copy it to a new folder and replace the folder
   and name strings. Keep the string lengths the same if you patch bytes directly; otherwise go through a
   UAssetAPI JSON round trip and update the name map. Fast, and no shader work.
3. **Patching the texture only.** See the Pl15 colours below.

## 4. Porting an OJ2 costume as a new costume group

Example: Deku's gym uniform from One's Justice 2 (OJ2 Pl01 group 3) as AJ Pl01 group 3, AssetIds `301..310`.
Status: built, **not yet tested in game**.

Steps:
1. Export the OJ2 mesh and every colour folder (`.../Pl01/Model/Pl01_3NN`) with FModel or a CUE4Parse CLI:
   mesh as UEFormat, textures as PNG, material properties as JSON.
2. Rename the mesh's sections to the slot names you want (`_CV` slots for per-colour parts, plain AJ material
   names for the head). Drop sections you don't want. We wrote a small `.uemodel` section renamer/dropper for
   this.
3. In the UE 5.4 project:
   - build an MI for every slot in every colour from the OJ2 property JSON;
   - import the mesh as `Pl01_300/Mesh/SK_pl01_300` on AJ's skeleton, with AJ's physics and shadow assets;
   - remap textures that AJ already ships under another folder (e.g. OJ2's `Pl01_200/.../T_pl01_001_arm_D` is in
     AJ's `Pl01_001/Tex/`), so you don't ship a duplicate.
4. Cook only the group folders (`Pl01_300` mesh and `Pl01_301..310` colours).
5. `retoc to-zen --version UE5_4` into an IoStore pak.
6. Add the `DT_06_Item_Costume` rows (copied from the base outfit's same colour). See `datatables.md`.

There are no card thumbnails yet for these rows. Our runtime hook falls back to the base outfit's thumbnail.

## 5. Recolours without the editor: BS Shigaraki (Pl15) colours 2-10

Status: tested in Customize, all ten colours render and the cards show their own thumbnails.

AJ has OJ2's black-suit Shigaraki (Pl15) files but only one colour folder, `Pl15_001`.
- The game loads costume `9CC`'s body materials from `Pl15/Model/Pl15_0CC`.
- We cloned `Pl15_001`'s cooked MIs (body, `hand_hideA`, skin and their `_OLM`s) into `Pl15_002..010`, each
  pointing at its own `T_pl15_0CC_body_D`.
- Those MIs have no tint parameter, so the texture carries the colour.
- The texture is recoloured by region with simple HSV masks: black shirt and trousers, red shoes, gold
  belt/buckles. Skin, grey hands and shoe stripes stay. Palettes follow vanilla Shigaraki's (Pl39) colour rows.
- **Texture patch in place:** same DXT5 2048x2048 format and the same mip layout. In that asset mips 0-4 are in
  the `.ubulk` and mips 5-11 are inline in the `.uexp`. Each inline mip ends right before its `(w, h, 1)` int
  trailer, which is how we found the offsets. Same sizes means no header changes, no cook, no new shaders.
- Card thumbnails `T_ui_com_thumb_Costume_pl15_09CC` are in-game captures, BC7-encoded into a copy of a vanilla
  200x200 thumbnail.
- We never rebuilt the original Pl15 pak. A `to-legacy`/`to-zen` round trip of that pak crashed the game on load,
  so all Pl15 changes are separate patch paks.

## 6. Hand-built models (OFA Bakugo / OFA Deku)

Two clone fighters wear Rising Deku's One For All look. Short version of what worked:
- **Kitbash on one rig.** We merged AJ Bakugo's body, boots, face and neck with OJ2 Bakugo's collar, shirt back
  and sleeves. Both bodies have the same shape, so the OJ2 pieces sat on the AJ body without refitting. The seam
  is a straight plane cut, with the OJ2 patch tucked 2 mm under the AJ cloth and given the AJ normals. All OJ2
  bones existed on the AJ rig with rest heads within 0.1 mm, so we moved the OJ2 parts onto the AJ armature.
- **Cel-flatten OJ2 textures.** AJ textures are flat fills with black ink. OJ2's paint gradients, which look
  shaded next to AJ parts. We flattened each gradient fill to one colour (skin and black cloth take AJ's values)
  and kept the ink lines.
- **Grafting sections.** A section from another fighter (Full Cowl Deku's hair, Rising Deku's eye flames) can be
  grafted in when the head bones match. Pl01-based heads share the face UVs, so the graft sat as-is.
- **Hair with the eye-fire shader.** Both clones' hair uses Rising Deku's eye-fire MI (unlit, masked, scrolling
  distortion) with a two-tone hair texture. That MI has no outline MI, so the hair outline borrows Full Cowl
  Deku's (Pl41) `MII_Pl41000_hair_OLM`.
- **Tinting Niagara effects.** Most effect colour comes from Niagara user parameters (e.g. aura colour defaults).
  Some systems bake colour into a GPU shader instead; for those we swapped the material, not the parameter.
- **Packed textures in the .blend.** Ripped meshes point at the ripper's own drive paths. Pack textures into the
  blend before sharing, or the model shows blank textures elsewhere.

## 7. The Blender side

We wrote a small Blender add-on for round trips between AJ assets and Blender 4.2+ (tested up to 5.x):
- **Import mesh (.uemodel)**: armature plus skinned mesh. Bones keep the exact UE rest orientation, stored as a
  custom property. Don't re-orient bones in Edit Mode, or export will be wrong.
- **Import anim (.ueanim)** onto the selected armature. Sets scene fps and frame range. Bones that are not in
  the mesh (face and extra rig tracks of `SK_pl00_001_Skeleton`) are skipped; the game keeps its own values.
- **Export anim (.ueanim)**: bakes the evaluated pose every frame, so constraints, IK and NLA all work.
- **Import / export camera** (`*_cam.json`, from FModel's property JSON of a LevelSequence): location, rotation,
  focal length, focus distance, aperture; 36x24 sensor.
- Scene space is UE actor space (mirrored Y, metres). The character root is at the origin facing yaw 0, the same
  frame vanilla PU cameras use. A vanilla camera and the matching vanilla clip line up after import.

Measured round-trip error (vanilla to Blender to file): anim 4e-5 cm / 1e-4 deg, camera 6e-6 cm / 2e-5 deg.
After UE import and cook: 0.01 cm / 0.2 deg (UE compression). UE adds one extra end key holding the last pose.

Mesh export (Blender to `.uemodel`) follows "metres, front = -Y". Keep bone names, material slot names and the
armature as the game expects. Then import into a UE 5.4 project with the UEFormat plugin, cook, pack.

Useful mesh tips:
- Use a real body mesh as reference. Some `_000`/`_001` meshes are tiny stubs (24 vertices for Bakugo's).
  Bakugo's full body is in `_100`.
- When you cut the PU or pose clips in Blender: a hand-posed forearm tends to roll the elbow one way and the hand
  back the other way. The hand looks right, but `*_wrist_EX` (the game's half-twist helper) flips mid-clip and
  the forearm skin wraps. Split the total forearm roll between elbow and hand (we used 35% elbow) and give the
  wrist helper half the hand's roll. Rigid parts parented to the elbow (Bakugo's gauntlet bone `AC_*_grenade`)
  should follow the fist, as in AJ's own clips.

## 8. Portraits and UI art

All of these are cooked textures. The approach that worked: take a vanilla cooked texture of the same kind
(we used Bakugo's), rename it to the new id, and replace its single BC7 mip with your own image of the same size.
No editor needed.

| Where it shows | Asset | Size |
|---|---|---|
| Menu portrait | `/Game/GUI/Common/Texture/ID/Character/T_ui_com_ui_Chrimg_PlN` | 1500x1556 |
| Full-body art on character select | `/Game/GUI/Common/Texture/BannerPose/T_ui_com_BannerPose_plN_<AssetId>` (lower-case `pl`) | 1500x1556 |
| Battle HUD icon | `/Game/GUI/Ingame/Hud2/Texture/Character/PlN{Left,Right}/T_ui_HUD_icon_Main_{L,R}_PlN` | 256x256 |
| HUD icon mask | same folder, `..._mask` | 256x256 |
| Select grid icon | `/Game/GUI/Ingame/VsCharSelect/Texture/Character{1,2}P/Thumbnail/T_ui_ingame_VsCharSelect_CharaIcon_PlN` | 200x120 |
| Name on select | `/Game/GUI/Ingame/VsCharSelect/Texture/CharName/T_ui_ingame_VsCharSelect_CharaName_Pl%03d` | 96 high |
| Name on HUD | `/Game/GUI/Ingame/Hud2/Texture/name/PlN/T_ui_hud_ui_Chrname_PlN` | 40 high |

Notes:
- **Character select draws the equipped banner pose's art**, not a per-fighter image. The path uses the banner
  pose row's character id and AssetId. If your fighter's banner rows have several AssetIds, ship the art under
  each one.
- The Q/E partner slots in battle show a fixed crop of the HUD icon (rows ~90-150, centre ~118). Put the eyes on
  row 118 or the partner icon shows a forehead or chin.
- The HUD mask says what may draw outside the icon frame. We built it from the icon's alpha, cut along the
  frame's slanted bottom edges.
- The select grid icon is cut to the hexagon the vanilla icons fill.
- There is no font asset for the name art. We cut letters out of vanilla name textures (each letter's fill plus
  its outline) and spelled new names with the measured spacing. Names wider than every vanilla texture of that
  kind had to be squeezed.
- The name *text* shown in some menus (`GetCharacterNameFtext`) is separate from the name texture. We set it from
  native code; we did not find a DataTable row for it.
- BC7: if you have no BC7 tool, mode-6-only encoding is easy to write and good enough for UI art.

## 9. Taunts and custom poses (Ultra Rumble emotes)

Status: 30+ fighters have 8-9 Ultra Rumble emotes each as custom poses 2-10, each seen in real battle intros; one
also tested as a win pose.

How a custom pose is laid out. Each pose `k` has three montages in `/Game/Character/Player/PlNN/Animation`:
- `AM_cp{3k}_CustomPoseStart{k}`: the pose itself.
- `AM_cp{3k+1}_CustomPoseLoop{k}`: the hold. We used the clip's last frame plus a breathing cycle.
- `AM_cp{3k+2}_CustomPoseEnd{k}`: the exit. A copy of AJ's own End01 works.

Slots 0 and 1 (`AM_cp000..cp005`) are the fighter's existing poses; we overrode them with OJ2's intro and win
animations for some fighters. New poses start at slot 2. The Customize rows for poses live in
`DT_01_Item_Motion` (see `datatables.md`). Start and win poses share that table.

Pipeline we used:
1. Export the UR emote animations (PSA) and the AJ fighter's idle, face clips (`Animation/fa`) and End01.
2. Convert PSA to UEFormat `.ueanim`: position `(x, -y, z)`, rotation `(x, -y, z, w)`, root conjugated. This
   matched FModel's own `.ueanim` export to float precision.
3. Retarget onto the AJ skeleton using the fighter's own bone lengths.
4. Faces: UR emotes carry `ANS_FacialAnimation` notifies (face id, start, length, blend). We baked the fighter's
   own AJ face clip for each id (`FaceAct002` to `faNNN_FaceAct002`), falling back to the nearest lower one, then
   idle. The last face holds to the end.
5. Import into UE 5.4, build the montages, cook, and patch the skeleton GUID so it matches AJ's skeleton (the
   game warns about a GUID mismatch otherwise).
6. Optional: per-pose intro and win cameras (`Sequencer/Player/PlNN/PlNN_pose{k}_intro_cam` / `_win_cam`).
   Vanilla AJ has one generic intro camera; per-pose cameras need native code to load them.

Gaps: some UR characters have no clear AJ match, and a few have fewer than 9 emotes. All For One and Amajiki have
no UR face notifies, so they keep the idle face.

## 10. Checking a cooked asset

To inspect something you built, pack it to a scratch IoStore pak (`retoc to-zen --version UE5_4`), put it next to
the game's paks (or symlinks to them; the exporter needs the game's localization), and open it in FModel.
