# Effect preview accuracy (2026-12-19, branch studio-fx-accuracy)

What makes Studio's effect preview differ from the game, and from one platform to the other. What's fixed, what's
approximated, and what can't be matched without the game's renderer. DESIGN.md 9e-9j hold the background.

## Linux vs Windows

**Cause (fixed): Linux drew every effect material with the stand-in.**
- The game's material shaders are Oodle-compressed.
- `matshader::oodle_path` looked next to fmcli for these names only: `oodle-data-shared.dll`, `liboo2corelinux64.so(.9)`.
- The Linux fmcli build ships `liboodle-data-shared.so`, so the lookup found nothing.
- Without `MS_OODLE`, which the desktop launcher env doesn't set, every material fell back to the stand-in:
  - the main texture as opacity
  - flat particle colour
  - e.g. Pl02's hand bombs drew as a flat red blob
- On Windows the DLL is found, so the game's own shaders run.

**Fix:**
- Studio now also looks for `liboodle-data-shared.so` and `oodle-data-shared.so`, both next to fmcli and next to Studio.
- The library loads once on every platform. Before, Linux loaded and unloaded it per shader.
- stderr prints `oodle: <path>` (or `not found`) at start.
- The Effects panel shows a red line when materials fell back for want of Oodle.
- Checked: jab 4 of Pl02 (NS_ef_Pl02_hand_bomb_002). Before, all 6 materials were stand-ins. After, all 6 run their own shader.

**GPU backend (checked, no change):**
- wgpu enumerates Vulkan before DX12, and its adapter sort is stable, so a Windows GPU with a Vulkan driver also runs Vulkan.
- Both platforms then compile the same WGSL to SPIR-V.
- On DX12, wgpu would compile naga's HLSL with FXC (no dxcompiler.dll ships). FXC is the likely cause of an earlier Windows-only white sheet, a material that failed to build there.
- stderr now prints `gpu: <adapter> (<backend>, <driver>)` at start, so a Windows run shows which path it took.

**Texture decode (checked, no change):**
- CUE4Parse decodes BC7 with AssetRipper's decoder on Linux and Detex on Windows.
- Both are correct BC7 decoders, and the PNG writer honours each decoder's channel order.
- Not checked byte for byte.

## Gaps to the game, fixed here

1. **Niagara mesh shaders lost MPC_Global (parameter collection).**
   - The Niagara path put its per-draw NiagaraMeshVF buffer at a fixed cb slot 2.
   - The common effect masters don't read NiagaraMeshVF: MI_ef_C1_common_tr, C0_common_tr, M_ef_explosion_tr.
   - Their slot 2 is MPC_Global (58 rows: effect colour filters, Fx lighting). It read zeros and got overwritten per draw.
   - 12 of the 15 sample materials did this ("parameter collection 47CE07D9…: no slot").
   - Now the NiagaraMeshVF slot is found by its layout hash, 0x04300656, the way the Cascade path finds its buffers.
   - Visible change on the hand bomb: nearly none, since its default MPC values multiply to 1. Effects whose material reads other MPC_Global values now get them.
2. **Sprite sheets on Niagara mesh renderers.**
   - 33 mesh renderers in the 12 cached Niagara systems have a SubImageSize (mostly 4×4).
   - Studio drew the whole sheet on the mesh: e.g. the hand bomb's flare showed all 16 frames as a ring of small flames.
   - Now these come from the renderer:
     - SubImageSize / bSubImageBlend
     - the particle's SubImageIndex: a mesh-only emitter reads the mesh renderer's binding
   - Niagara mesh shaders built with USE_PARTICLE_SUBUVS (TEXCOORD1+2, no TEXCOORD0) get SubUV0AndTexCoord0 and SubUV1AndLerp. That's the same layout as Cascade's mesh particle factory.
   - Materials that read plain UVs keep the whole UV range, as in UE.
   - Niagara sprites on a sub-UV material now get frame B and the blend too. Before, they got frame A only.
3. **Mesh vertex colours.**
   - The mesh shaders' COLOR0 is the mesh's vertex colour. Studio always fed 1.
   - The uemodel export carries the colours (VERTEXCOLORS), and they're now read. Meshes without them read white, like UE's null colour buffer.
   - The slash arcs (SM_ef_locus_001/003, SM_ef_fin_003) fade their alpha along the arc through it. Both slash masters read COLOR0.
   - Likely the reason DESIGN 9g saw the rings "draw nearly whole".
   - GPU pipelines build; not yet seen in a screenshot.

4. **Depth fade (soft particles).**
   - The common masters sample SceneTextures.SceneDepthTexture (translucent-pass resource 40) and convert it with View.InvDeviceZToWorldZTransform. It used to read "far", so effects never softened.
   - The viewport now draws the opaque scene first (floor, fighter). It converts that depth to UE device Z (NEAR / view depth, R16Float) and binds it there, then draws effects in their own pass.
   - Shot of Pl02 jab 4: the explosion fades into the floor, and the fighter shows through where the smoke overlaps it.
   - The floor is Studio's checker, not the stage, so floor contact matches the stage only roughly.
5. **Particle sort and renderer order.**
   - Each emitter's particles are sorted at draw time by its SortMode, from the view:
     - Niagara: ViewDepth / ViewDistance
     - Cascade: ViewProjDepth / DistanceToView / Age_OldestFirst / Age_NewestFirst
   - Custom sorts stay in simulation order.
   - Niagara renderers draw in SortOrderHint order (low first) instead of emitter order. That's 43 of the cached renderers. Per-particle sort modes are rare: 9 of about 430 emitters.
   - Unit-tested; not compared in a screenshot.

## Still approximated (ours)

- **Vertex shaders:** the game's VS isn't translated. None of the 251 cached effect materials uses customized UVs. World-position offset and custom UVs are ignored, and so is anything else a material computes per vertex.
- **Depth:** the scene depth is Studio's floor and fighter, not the stage.
- **No scene colour or fog.** Refraction/distortion materials are skipped; the panel lists them.
- **Dynamic parameters:** sets 1-3 (COLOR3-5) read zero. No cached Niagara effect writes them. Cascade particle velocity and sprite rotation inputs read zero.
- **Draw order between effects:** different effects draw in notify order, with no per-component distance sort.
- **Effects from outside the montage** aren't drawn: the Unblockable rings and tint, whatever Lua or battle code spawns, and projectile hit effects.
- **Mesh renderers:** only a renderer's first mesh draws (no MeshIndex). Every cached mesh renderer has one mesh. Particle camera-facing and axis-lock modes on meshes are not applied.
- **Culling:** pipelines draw both faces. Every sampled effect material is two-sided, so this rarely matters. A one-sided one draws its back faces too.
- **Not drawn:** ribbons, beams and trails (Niagara ribbon renderer, Cascade beam/trail type data). They're listed as not drawn. They need the beam/trail vertex factory's own shader. Only 2 cached emitters use one, Pl02's lever kosei02 ribbons.
- **Niagara:** GPU emitters only get what their properties give (DESIGN 5).
- **Cascade:** GPU emitters run on the CPU from their modules. Vector fields, orbit, collision and events aren't simulated.
- **Random streams** are ours (UE seeds per component).
- **Textures:** HDR textures (FloatRGBA / BC6H) reach Studio as 8-bit PNGs, clamped at 1.
- **Engine textures and buffers:** stand-ins (fog volume clear, scene depth far). Primitive data puts the effect at the world origin.
- **Post-process:** AJ's character-only passes (character bloom filter, outline bloom, character grading LUT) are absent, and so are stage grading LUTs other than training.

## Can't match without the game's renderer

- Exact sort order between effects and translucency passes.
- Per-pixel equality: the scene behind is Studio's floor, not the stage. Without stage depth, soft particles and depth-faded edges can only be faked.
- GPU Niagara emitters exactly: their compute shader isn't translated.
- TSR/TAA smoothing. Thin effects look crisper in Studio.

## In-game reference captures

The way to measure what's left is an in-game shot of the same move and frame. The shared mod API session is building a dev-only `ajdevtools.asi` with the client `ajcore/py/ajmatch.py`, box only at first. One spec boots straight into a match:
- fighters, costumes, stage
- free mode, 1v1, HUD off
- camera pose, move, freeze frame

It writes in-process screenshots. Studio's autoshot of the same move can then be compared with them.

### Matching shots (built)

- `MS_AUTOSHOT_GAMECAM="yaw,pitch,dist,height,fov"` places Studio's camera exactly as `ajmatch --play-cam YAW,PITCH,DIST,HEIGHT --fov F` does:
  - relative to P1, following the fighter
  - P1 is 92.11 cm above its feet (measured capsule centre)
  - the fighter faces +Y in mesh space
  - FOV is horizontal, so crop Studio's viewport to 16:9 for a side-by-side
- `MS_AUTOSHOT_HITBOXES=0` hides the hitbox spheres.
- First check, Pl02 jab 1→2 at burst frame 22 (at001 ≈ 0.083 s), pose 180,-5,900,20, FOV 30:
  - The fighter's size, pose and angle match the game still.
  - The jab trail (P_ef_Pl02_attackguardbreak_trail: ring mesh + uvscrollparam material driven by ParameterDynamic) looks about 2 frames behind in Studio, and yellower and brighter than the game's deep orange-red.
  - A burst of frames has been requested to tell timing from colour.

### Calibration 1: Pl02 jab 1→2 on St809, 14 frames (f17-f30)

The match API's burst: frame = game frames since at000 started, at001 starting at f17.

- **Camera:** Studio's game camera lines up frame for frame (fighter size, pose, angle).
- **Timing:** the jab trail matches within one frame. The best-overlapping Studio time equals the game's.
- **Blend-in:** Studio starts jab 2 cold. The game blends from jab 1's last pose for the first frames; that's animation, not effects.
- **Finish (fixed):**
  - The stills are on St809, whose finish differs from the training map's: bloom 4/4 instead of 7/7, and a colour-grading LUT (LUT_st_809_time10 at intensity 0.35).
  - `MS_STAGE=St809` now applies that stage's bloom and LUT. The LUT is UE's 16×256 strip, blended in display space as CombineLUTs does.
  - With it, Studio's warm-pixel count drops from 11.4k to 9.9k against the game's 8.4k, and the halo and hue come close.
  - The table `render::STAGE_FINISHES` holds the stage values; more stages can be read from their BP_PostProcessVolumeActor the same way.
- **Still off:**
  - The trail's core is brighter and yellower in Studio (top-10% pixels ≈ (253,243,159) vs (254,213,130)).
  - The game's arc is thin dashed streaks; Studio's is a thicker band.
  - The material is MI_ef_Pl02_uvscrollparam_002/004 driven by ParameterDynamic. Likely causes: the scroll phase if it runs on View game time, or exposure (Studio: 2).
  - Not fitted from one effect. A second set (Pl02 Unblockable, sheet-flipbook explosion) has been asked for.
- `MS_BLOOM="i,s"` / `"0"` overrides the bloom for tests.

### Calibration 2: Pl02 Unblockable on St809, f10-f60

The input was Guard + Attack. at040 hands over to at041 at f18.

- **Fixed: effects now age in game time.**
  - at041 runs under ANS_AnimSpeed: ×1.7 to 0.49 s, ×1.5 from 0.63 s.
  - Studio aged effects in montage time, so under ×1.5 the fire arc (P_ef_Pl02_attackguardbreak_trail) burned out early: half gone at f52, where the game's is still full.
  - Effects now advance by game frames through Montage::frame, and their sockets pose at the montage time reached after that much game time.
  - The arc now lasts as long as in game.
- **Possible one-frame bias:** early frames (f46) look about a frame behind. That fits UE ticking a new particle system once on its spawn frame; not confirmed.
- **Missing: effects the game spawns outside the montage.** Studio draws only the montage's and its clips' effect notifies. In game, the move also shows:
  - red rings around Bakugo (f10-f25) and red slash streaks (f31-f34)
  - the red Unblockable tint on his whole body
  Their source isn't found yet: attack Lua, battle code or the attack data. The projectile's explosion never shows in game either, since nothing is hit.
- **Jab 2 start pose:** for jab 2's first frames, the game blends from jab 1's last pose and Studio starts jab 2 cold.

## How to check

- `moveset-studio --fx <system> --assets` prints each material's line: own shader, stand-in, or skipped.
- `moveset-studio --shader <material> --material` prints the cb contents. A `parameter collection …: no slot` note means a collection is missing.
- `MS_GPU_CHECK=1 moveset-studio --shader <material> --vf niagara|mesh|sprite --material` builds the pipeline.
- GUI shot: `MS_AUTOSHOT="Melee:4:0.30:out.png" moveset-studio Pl02` shows jab 4's hand bombs.
