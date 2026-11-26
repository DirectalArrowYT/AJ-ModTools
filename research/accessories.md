# Accessories in All's Justice

Research notes from the AJ Deluxe Edition mod. For modders who know FModel, retoc and UE basics.

Short version: AJ still ships One's Justice 2's accessory **data** (which bone each accessory goes on, and a fit
table per costume), but it never spawns accessory meshes and has no accessory menu. We brought the system back
with a native plugin (an `.asi` loaded by an ASI loader) plus a pak of meshes ported from OJ2.

## 1. What is left in AJ

### JsonDB: `DB/Character/Accessory/`

- `AccessoryCategory.json`: one entry per sub-category (`goggles`, `hat`, `headband`, `headphones`...). The key
  field is `アタッチボーン名` (attach bone name), e.g. `head`.
- `Accessory/AcNNNN.json`: one per accessory. `アセット` (assets) is a list of parts. Each part has
  `メッシュ` (mesh path) and `サブカテゴリ` (sub-category). Left/right pairs have two parts (`_l` / `_r`).
  `Ac999x` entries have no mesh; they are placeholders.
- `Costume/PlNN/PlNN_V00.json`: the **fit table** for one character's costume group. One entry per sub-category,
  with `座標` (location X/Y/Z), `回転` (rotation Pitch/Yaw/Roll), `スケール` (scale X/Y/Z) and an optional
  `専用骨` (a bone override for this costume).

Mesh paths look like `/Game/Character/Accessory/Ac0203/Model/Ac0203_00/Mesh/SM_ac0203_00`. The `_00` is the colour
variant; real variants are `01..10`. Most accessories are static meshes (`SM_`), about 25 are skeletal (`SK_`).

### DataTables: `/Game/DB/Item/DT_ItemHead`, `DT_ItemFace`, `DT_ItemNeck`, `DT_ItemBody`, `DT_ItemArm`, `DT_ItemLeg`

Item rows with `SaveId` `acNNNN_VV` and a name reference (`Name_NameSpace` + `Name_Key`). The English text is in
OJ2's `ST_accessory_*` string tables, not in AJ. We used these only to get display names.

### What is missing

- The meshes, materials and textures. AJ ships almost none (we found AJ's own `Ac0124` helmet and an `Ac0222`).
  We exported all of OJ2's accessories and rebuilt them for UE 5.4.
- Any code that spawns them in battle or in Customize.
- A Customize category for them.
- Fit tables for fighters added after OJ2 (60 AJ fighters: Monoma, Nana, Mirko, alternate forms, mobs...).

## 2. Axes: OJ2 fit data vs AJ bones

The fit values do not line up with AJ's bone axes as stored. On AJ's head and chest bones, X is lateral, Y is down
and Z is forward. The OJ2 fit data is Z up, Y forward. What worked for us:

```
location = (x, z, -y)
rotation = (pitch, yaw, roll - 90)
scale    = unchanged
```

We only checked this visually on the **head bone**. Arm and leg bones probably need a different conversion; we
have not worked that out. Treat arm/leg fits as unverified.

## 3. Fighters with no fit table

All AJ fighters share one skeleton (`SK_pl00_001_Skeleton`), and fits are relative to a bone. So a fighter with no
table can borrow another fighter's `_000` fit and the accessory still attaches. We picked a donor per fighter:
the base character for variants (Rising Deku uses Deku), else the closest build. Borrowed fits can need nudging
on unusual heads. Donor tables never replace a real one.

## 4. Porting the meshes

Per accessory and colour variant:
1. Export the OJ2 accessory folder with FModel or a CUE4Parse CLI: the `_00` mesh as UEFormat, per-variant
   material JSON and textures as PNG. Also export the card icons
   (`/Game/GUI/Common/Thumbnail/Texture/<Slot>/T_ui_com_thumb_acNNNN_VV`, 1410 of them).
2. In a UE 5.4 project (editor Python, headless):
   - import the textures to `/Game/Character/Accessory/AcNNNN/Model/AcNNNN_VV/Tex`;
   - create a `MaterialInstanceConstant` for each `MII_*` (skip `_OLM`) with the same parent path as OJ2.
     AJ ships the real parents (`MI_pl_Default`, `MI_pl_Default_A`, `MI_pl_Translucent`). In the project we made
     stub parents at those paths with the same parameter names, and did not pack them;
   - make `SM_acNNNN_VV` = the `_00` mesh with that variant's materials. Slot order follows sorted material name,
     which matched AJ's own `Ac0222` / `Ac0124` layout;
   - skeletal accessories are imported with their own skeleton.
3. Cook `Character/Accessory` and the thumbnail folders, then `retoc to-zen --version UE5_4`.

The full set (143 accessories, all variants, thumbnails) is about 435 MB.

Known data gaps in OJ2's export: `ac0223` has no colour `01`, and `ac0509` only has its left half. Default to the
first variant that exists, and list an accessory if at least one part loads.

Left/right pairs (33 of them, `AcNNNN_VVl` / `_VVr`): the right half uses the left half's materials.

## 5. Attaching at runtime

There is no Blueprint hook for this, so we did it from native code by calling UFunctions through
`UObject::ProcessEvent`. Once a second, on the game thread:

1. Find every character's `CharacterMesh0` and read its skeletal mesh name, e.g. `SK_pl01_000`. That gives the
   character (`pl01`) and the fit table (`pl01_000`; we used the first digit of the group: `SK_plNN_G..` to
   `plNN_G00`).
2. For each selected accessory part:
   - `KismetSystemLibrary::LoadAsset_Blocking` on the mesh path with `VV` replaced by the colour;
   - `Actor::AddComponentByClass(StaticMeshComponent or SkeletalMeshComponent, bManualAttachment=true,
     identity, bDeferredFinish=true)`;
   - `SetStaticMesh` (or `SetSkeletalMeshAsset`);
   - `Actor::FinishAddComponent`;
   - `SceneComponent::K2_AttachToComponent(CharacterMesh0, bone, SnapToTarget x3, no weld)`;
   - `K2_SetRelativeLocationAndRotation` and `SetRelativeScale3D` with the converted fit.
3. When the costume or the selection changes, destroy the old components (`K2_DestroyComponent`) and attach again.

Pitfalls we hit:
- **Wait before attaching.** Adding a component to a character that just appeared (lobby load, match load)
  crashed the game. Wait until the character has been seen for a few ticks and its object flags show it is no
  longer loading.
- **Meshes get freed between matches.** Re-check that cached mesh pointers are still alive before use. Without
  this the game crashed on the next match load.
- **Don't block-load a missing asset at match start.** A blocking load flushes async loading. Remember paths that
  failed and skip them next time.
- **UI textures you load yourself can be garbage-collected** while still on screen (cards drew white). We added
  them to the GC root set while the grid was open and removed them on close.
- When the game hides a fighter during an intro shot (camera fade), the accessories stay visible. Not fixed.

## 6. Physics (swaying parts)

Static meshes stay rigid. For hanging parts (scarves, tails, hair, charms, leash, bag, eye-mask ties) we used the
skeletal versions and gave them physics:

1. **Physics asset in the editor.** For each skeletal accessory, `SkeletalMeshEditorSubsystem.create_physics_asset`
   with default bodies and constraints, saved next to the mesh, and set as the mesh's `physics_asset`. Cook with
   the mesh.
2. **Simulate at runtime**, after attaching:
   - `PrimitiveComponent::SetCollisionResponseToAllChannels(ECR_Ignore)`;
   - `PrimitiveComponent::SetCollisionEnabled(PhysicsOnly)`;
   - `SkeletalMeshComponent::SetAllBodiesBelowSimulatePhysics(<root bone>, true, bIncludeSelf=false)`.
     The root bone stays kinematic and attached to the character; everything below it swings.

Which meshes work this way: only those whose generated asset has a body on the root bone with the dangling parts
constrained to it.
- If the root gets no body, the loose bodies fall off the character.
- If the asset has only a root body, nothing moves.
So check each generated physics asset. Of the 25 skeletal accessories, 9 gave a good result with the default
generator. The rest (headphones, hats, wings...) stay in bind pose, which looks fine for rigid parts.

Tested: Deku and Bakugo wearing all 9 swaying accessories, 1-minute matches with tag-ins. No crash, the bones stayed
within about 80 units of the accessory, and scarves, tail and bag hang and swing.

Collision with the character body is off (every channel ignored), so long parts can clip through the body.

## 7. The menu

The game has no accessory category, so we:
- added a 9th category box to `WBP_CharacterCustomize_CategoryList` by editing its UAssetAPI JSON (a spacer
  replaced by a new element, with the needed names inserted into the name map below
  `NamesReferencedFromExportDataCount`);
- drove that box from native code, reusing the native `WBP_CharacterCustomize_ItemList` cards (focus animations,
  card text, check marks) and reading the pad ourselves;
- made a title graphic from letters of AJ's own category titles, since OJ2 has none.

One widget pitfall: closing a native item list plays its `ani_Out`, which leaves the list's root panel at opacity 0
and 100 px to the left. If you reuse that list, reset its opacity and translation when you open it.

Choices are stored per install in a small JSON file, per character, as `acNNNN_VV`:

```json
{"pl01": ["ac0203_01"], "pl03": ["ac0211_01", "ac0112_03"]}
```

## 8. Limits

- **Offline only.** Other players don't see your accessories online. The choice is local, not in the save or the
  match data.
- Applies to every copy of that character in the match (both sides).
- Arm and leg fits are not verified (see section 2).
- Info box text on the menu is not done.
- Fighters with borrowed fits may need hand tuning.

## 9. Fighter props from Lua (bonus)

The same attach code can show a static mesh prop on a fighter from a Lua move script: the script passes the mesh
path, bone and fit, and the native side attaches or removes it. For Niagara effects AJ's Lua API has
`ParkourEffect.CreateAttachEffect`. It worked for one effect on a knee bone, but in another case (called from a
fighter's `Initial.lua`) the component was never attached and sat at the world origin. We did not find out why.
