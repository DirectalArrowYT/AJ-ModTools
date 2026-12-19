# Moveset Studio without Unreal Engine (research, 2026-12-19)

**Status (2026-12-19):** step 1 is built. `app/src/animseq.rs` writes new clips (montages.txt `clip`, CLI `--clip`,
`--anim-write`), export checks them, and the viewport previews them. Checked: unit tests, and fmcli decodes the
exported clips to the source pose (the checks in section 5). Not yet played in game.

Question: can Studio stop needing UE 5.4, including for the "bake" step (DESIGN.md sections 2 and 3)?

Short answer:
- **Animation clips: yes.** The cook isn't needed. AJ's runtime already plays clips stored with UE's classic
  `PerTrackCompression` codec. We can write that codec ourselves. A proof (`spike/no_unreal/seqwrite.py`) wrote a
  new cooked AnimSequence with no editor. It packed through retoc, and CUE4Parse decodes it to the source pose at
  float precision. It has **not been played in game yet**.
- **New effect systems: partly.** Copying, retiming, recolouring and rescaling vanilla systems already works without
  UE (fxexport.rs). Truly new Niagara systems need UE's Niagara compiler. Keep UE for those.
- **Meshes and materials: keep UE.** The exceptions are material instances over existing masters (already
  written through UAssetAPI) and, later, new textures. New master materials need UE's shader compiler. Skeletal
  meshes are a large cooked format.

Everything else (DB, Lua, montages, montage notifies, effect copies and edits, MIs) already exports through
pakbuild, UAssetAPI (`uatool`) and retoc.

---

## (a) Animation clips

### 1. What the cook produces

A cooked AJ `AnimSequence` (legacy form after `retoc to-legacy`, read with `uatool tojson`) has two parts.

**Tagged properties:** `BoneCompressionSettings`, `CurveCompressionSettings`, `VariableFrameStrippingSettings`,
`RetargetSource`, `bEnableRootMotion`, `TargetFrameRate` / `PlatformTargetFrameRate` (60/1 on every clip
checked), `Notifies`, `SequenceLength`, `Skeleton`. UAssetAPI already round-trips these. Studio's clip copies
(`zen.rs`, `clip_copy_path`) rely on it today.

**Native tail** (UAssetAPI `Extras`, parsed by `spike/no_unreal/animtail.py`):

| Field | Notes |
|---|---|
| `SkeletonGuid` (16 bytes) | Same on every clip checked. Cloning a vanilla clip keeps the game's GUID, so **`patch_skeleton_guid.py` is not needed** |
| `FStripDataFlags` (2 bytes) | `05 00` |
| `bSerializeCompressedData` (int32) | 1 |
| `CompressedRawDataSize` (int32) | Stats only |
| `CompressedTrackToSkeletonMapTable` | int32 bone index per track, into `SK_pl00_001_Skeleton` (2,536 bones) |
| Curve names | Always 0 here. No clip checked has curves |
| Byte stream | int32 size, int32 bulk flag (0), then the bytes |
| `BoneCodecDDCHandle` (FString) | Picks a codec inside the clip's `BoneCompressionSettings` asset, e.g. `AnimCompress_PerTrackCompression_0` |
| Curve codec path (FString) | Then int32 curve byte count (0) |
| Codec header (classic codecs) | `CompressedNumberOfFrames`; key format and 3 per-component formats (`2,6,6,6` = per-track, formats per track); byte-stream size; track-offset count; scale-offset count; scale `StripSize` (1 with scale tracks, 2 without) |
| Trailing int32 | 1 |

CUE4Parse skips the trailing int32 as the old `bUseRawDataOnly`. We copy it from the donor.

The byte stream holds three views back to back:
- `TrackOffsets`: 2 per track, translation and rotation;
- `ScaleOffsets`: 1 per track, or none;
- the key data.

Each track's data starts with a 4-byte header: format in bits 28-31, component mask in bits 24-27 (bit 3 = has a
time table), key count in the low 24 bits. The keys follow, padded to 4 bytes. Offset -1 means zero / identity / one.

### 2. What the game uses: a census of 86 vanilla clips

The sample: Pl01 pu, Pl02 at, Pl03 at, Pl05 sp, Pl10 fa, Pl12 co (`spike/no_unreal/census.py`).

| Bone codec | Clips |
|---|---|
| `AnimCompress_PerTrackCompression_0/2/3/5` (classic UE) | 64 |
| `AnimBoneCompressionCodec_ACL_0` (ACL plugin; stream tag `0xac11ac11`, tracks version 10 = ACL 2.1) | 17 |
| `AnimCompress_RemoveLinearKeys_0` (classic key-lerp) | 5 |

So **ACL is not required**. Most clips, face clips included, use the classic per-track codec. The runtime decodes
all three. In the per-track clips, these formats appear on vanilla tracks:

- `Float96NoW` (plain floats; rotation w rebuilt from xyz) for translation, rotation and scale;
- `Fixed48NoW` (16-bit) for rotation;
- `IntervalFixed32NoW` for translation;
- uniform keys (one per frame, or 1 for a constant track) and some time-keyed tracks.

**The cheapest codec to write:** `PerTrackCompression_0`, every track `Float96NoW`, mask 7, uniform keys (1 key when
constant). Every piece of that layout already occurs in vanilla clips the game plays: Float96NoW translation
tracks are the most common kind, and some rotation tracks use it. So the runtime accepts it.

I did not open the exe in Ghidra. The files answer the question, and reading the decoder adds nothing unless an
in-game test fails.

**We don't need an ACL encoder.** If we wanted one later, ACL is open source (MIT) and the game's version is 2.1.
It would only make clips smaller.

### 3. Route: clone a vanilla clip, swap in our tracks

This is what `seqwrite.py` does, and what a Rust `animseq.rs` would do:

1. **Donor:** a vanilla PerTrack clip of the same fighter (or any fighter: they share the skeleton). Not additive,
   with the wanted `bEnableRootMotion`. Read it the way Studio reads clips for copies (`legacy()` + `tojson`).
2. **Source:** the `.psa`/`.ueanim` Studio already imports (ueformat.rs). Map bone names to skeleton indices from the
   skeleton JSON. Resample to 60 fps: Blender clips are 30, cooked AJ clips are all 60.
3. **Write tracks:**
   - one per bone the source carries, sorted by bone index;
   - translation and rotation always; scale only if some bone scales;
   - Float96NoW, rotations normalised and flipped to w >= 0;
   - a constant track gets 1 key.

   Bones the source lacks get no track, so they play the ref pose.

   The PoC's input was a CUE4Parse export, which lists all 2,536 bones. So the PoC dropped tracks that equal the
   skeleton rest. For a Blender clip, keep every bone the PSA has. A missing track plays the *mesh's* ref pose, and
   that differs from the skeleton rest on fighters with their own proportions.
4. **Write the native tail** with the donor's GUID, strip flags, codec handle, curve codec path and trailing int.
   Set:
   - `CompressedNumberOfFrames` = keys;
   - `SequenceLength` = (keys - 1) / 60;
   - the view counts from the new stream.

   Drop the donor's `Notifies`. Studio puts timing on montage notifies anyway. The orphaned notify exports are
   harmless; removing them is cleaner and is a follow-up.
5. **Save under the new package path:** `FolderName` plus names, as `new_montage` does. Then use `write_asset` →
   `uatool fromjson` → the same `retoc to-zen` container as the montages. A new montage
   (`montages.txt new ... <clip>`) or a montage repoint plays it.

   To replace a vanilla clip in place, use the vanilla path (same length). No montage edit is needed then.

**Size:** Float96NoW is about 2x vanilla (at000: 18.8 KB native tail → 40.4 KB). That is fine. A later pass could
quantise like UE: rotations as Fixed48NoW (x, y, z as 16-bit, scaled by 32767), translations as IntervalFixed32NoW.

### 4. Proof run (desktop, vanilla paks only, nothing run on the box)

| Case | What was done | Result |
|---|---|---|
| Re-encode | Pl02 `at000_Attack1_0` → fmcli `.ueanim` → `seqwrite.py` (donor = itself) → new path `.../at/MSNoUnreal/at000_Attack1_0` → `uatool fromjson` → `uatool tojson` + `animtail.py` parse back → `retoc to-zen` → fmcli export from that container | Parses back: 140 tracks, 24 frames. Against the original: max local position error 0.000008 cm, rotation 0.00001°, world (FK) 0.00006 cm |
| ACL clip as source | Pl03 `at004_Attack1_4` (an ACL clip, 68 frames) written as a new PerTrack clip in a Pl02 donor | Our stored keys equal the source keys. The fmcli re-export shows 0.17° on one thumb at one frame: CUE4Parse's `.ueanim` writer samples our per-track keys there halfway between frames 41 and 43. Reading our stream directly shows key 42 is exact. Compare stored keys, or allow for that in the export check |

**Not yet shown:** that the game plays it. That needs one in-game test by the user on the desktop. Never on a box
instance.

### 5. Tests that prove it without the game

All of these run headless on the desktop or the box:

1. `uatool fromjson` → `tojson` round trip. Studio's tail parser reads back the same header, track map and
   per-track headers.
2. Studio's own decoder (a Rust port of the PerTrack read, about 100 lines) decodes the written stream back to the
   input keys. This must be exact: Float96NoW stores float32 xyz, and w comes back to about 1e-7.
3. `retoc to-zen` → `retoc to-legacy` gives the same bytes (Studio already checks this for montages).
4. **The independent check:** fmcli (CUE4Parse) exports the clip from the built container, and the pose is compared
   with the source over all frames, local and FK, as `posecmp.py` does. Pass: world error < 0.001 cm. Rotation
   < 0.01°, apart from the export-sampling glitch above, which a stored-key check rules out.
5. A unit test in `cargo test` on a synthetic skeleton, with no game files.

Then, once, in game: replace a vanilla clip in place (same path and length) with a clearly different pose. Then a
new clip played through a new montage.

### 6. Risk and effort

- **Effort:** about 2-3 agent days for `animseq.rs`: writer, PerTrack reader for checks, 60 fps resample, bone
  map, donor pick, export wiring, the fmcli pose check, and a Bake panel that no longer needs a UE path. Add about
  1 day for UE-style quantisation (optional).
- **Main risk:** an in-game difference the files don't show. Examples:
  - the runtime trusts `CompressedRawDataSize` (we think it's stats only);
  - it rejects a track map that differs from the donor's raw track count;
  - root motion reads something more than the root track.

  Each shows up in the first in-game test, and the old UE path stays as a fallback until then.
- **Low risk:** the codec and formats themselves; every piece occurs in vanilla clips.

---

## (b) New effect systems

1. **What UE makes:** a cooked `NiagaraSystem` holds emitters with compiled scripts: VectorVM bytecode for CPU
   emitters, a compiled compute shader for GPU ones, parameter stores, and data interface bindings. Cascade
   `ParticleSystem`s are data (modules, distributions, cooked colour LUTs) plus material references.
   fxexport.rs notes that a UAssetAPI re-save of a Niagara system drops its native script data, and the effect
   then never spawns.
2. **What already works without UE:**
   - copy a vanilla system to a new path (same-length renames);
   - retime it through notifies;
   - recolour LUTs, scale meshes, change script float literals;
   - repoint material instances.

   That covers "this move uses a recoloured or rescaled version of that effect".
3. **Cheapest next step: Cascade kitbash.** Build a new Cascade system from emitters of existing ones (append the
   emitter exports and their modules into a copied system). Cascade has no compiled scripts, so this is pure asset
   surgery. It's still a larger job than the anim writer (export graph merging, LOD levels), so maybe 3-5 days.
   Check it by fmcli parse plus Studio's own Cascade preview.
4. **Keep UE for:** new Niagara systems and new Niagara modules. Writing VectorVM bytecode is feasible in
   principle (Studio has a VM interpreter). But we would also need the compiler's parameter and data-interface
   layout and, for GPU emitters, a compiled compute shader. That is not worth it.

## (c) Meshes and materials

1. **What UE makes:**
   - Materials: a master material is compiled per vertex factory into DXBC shader maps inside the asset.
   - Material instances: an MI with changed static switches gets its own shader map.
   - Textures: BC-compressed mips in bulk data.
   - Skeletal meshes: LOD render data (vertex, index and skin-weight buffers), sections, ref skeleton, morph
     targets, cloth, physics asset links.
2. **Cheapest routes:**
   - **MIs over existing masters, with no static switch changes:** already written through UAssetAPI
     (`fxexport.rs`, `material_instance`). No UE.
   - **New textures:** clone a vanilla `Texture2D` and swap in our own BC1/BC3/BC5/BC7 mips. A BC encoder crate
     does the encoding, plus bulk/`.ubulk` handling in retoc. About 2-3 days. Check: fmcli exports the texture back
     and it matches the PNG within BC error.
   - **New master materials, or static switch changes:** need UE's material translator and the shader compiler.
     **Keep UE.**
   - **Skeletal and static meshes** (costumes, accessories): a clone-and-replace-buffers writer is possible for
     simple static accessories. Skinned meshes with morphs and cloth are a big format. DESIGN.md has meshes out of
     scope. **Keep UE** (ue-pipeline).

---

## Recommended order

1. **Anim writer in Rust** (`animseq.rs`). It replaces the bake on the normal path. Keep the UE bake behind a
   setting (`MS_UE_BAKE=1`) until the in-game test passes, then mark it legacy in DESIGN.md sections 2, 3 and 7.
   This removes UE from everything a moveset needs, except new effect systems and costumes.
2. **One in-game test by the user** on the desktop: an in-place clip replacement, then a new clip with a new
   montage.
3. Optional: quantised encoding, for vanilla-sized clips.
4. Optional: new textures (for effect MI recolours with new art).
5. Later: Cascade kitbash.

**Keep UE for:** new Niagara systems, new master materials and static switch MIs, and meshes (costumes and
accessories).
