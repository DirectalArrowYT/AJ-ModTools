# Stages in All's Justice

What we learned porting eight MY HERO ONE'S JUSTICE 2 (OJ2) stages into AJ, and building three new "sky" stages from
AJ's own maps. The stage build pipeline (the scripts that turn OJ2 level data into an AJ map) is not public yet.
These notes cover the game side: what a stage needs, what went wrong, and how we fixed it.

See `packing.md` for containers and `native-hooks.md` for how the ASI patches the game.

## What ships

| Id | Key | Stage |
|---|---|---|
| 25 | `103` | OJ2 St103 bar (villain hideout) |
| 26 | `501` | OJ2 St501 arena (stadium) |
| 27 | `502` | OJ2 St502 factory (Provisional License Exam) |
| 28 | `602` | OJ2 St602 house |
| 29 | `107` | OJ2 St107 labyrinth |
| 30 | `106` | OJ2 St106 agency |
| 31 | `601` | OJ2 St601 U.A. High School |
| 32 | `108` | OJ2 St108 Overhaul's arena |
| 33 | `720` | Gunga Skies: the destroyed Gunga villa 50 m below an invisible floor |
| 34 | `721` | City Skies: Kijimi City (St808) 100 m below |
| 35 | `722` | Beach Skies: the beach (St701) 30 m below |

Vanilla `EStageId` runs from 0 (`Undef`) to 24 (`Max`); there are 23 real stage entries. Our ids start at 25.

Files:

- `zzz_OJ2Stages_P` (IoStore, about 450 MB): the ported levels and their assets.
- `zzz_StageExpand_P` (IoStore): stage-select data, names and art, rebuilt from the game's own files. It covers the
  ports and 11 AJ maps that versus mode doesn't normally use.
- The ASI part (built into `ajdeluxe.asi`; it was a separate `oj2stages.asi` in the beta).

## Registering a stage

A level in a pak is not enough. The game only knows stages through `EStageId` and a native map. Both are patched at
runtime (details in `native-hooks.md`):

1. Add `EStageId` enumerators (for example `EStageId::OJ2_St103_Bar = 25`) by replacing the enum's static
   constructor parameters before UObject init. The new names then work in DataTables, so stage-select rows can use
   them.
2. Add `id -> key` pairs to the native `TMap<EStageId, FString>`. The key gives the level path:
   `804_d` → `/Game/Stage/St804/St804_d`.
3. The select screen picks a stage's art by the first three characters of the key. A variant such as `704_d`
   (Gunga villa, destroyed) therefore shows its base map's art. Giving it its own art would need another ASI
   change.

Stage names in the select screen come from text data in the select pak. One of our releases showed every stage as
"xx NO NAME xx" until the name data was fixed. Check the names on screen after every select-pak rebuild.

## Porting OJ2 levels

The ported maps are dynamic-lit static-mesh levels. OJ2's gameplay actors (wall sides, hide areas, background
swaps) don't come across as-is, so several OJ2 behaviours had to be rebuilt. Problems in the order we hit them:

### Load crash: name map

One release crashed while loading St502: `Bad name index 896/658` in the stage's weather actor. The package's
name map had 658 names, but the package used name index 896. The next build had the full 914 names and loaded
fine.
After any tool edits a map package, check that the name map count covers every name index the package uses.

### Collision

- 19 props that should block fighters had no collision (St502, St601, St106, St108). Check every large prop in a
  CPU match. Fighters walk through anything that is missing collision.
- Decorative props that block fighters cause softlocks. Desks and cabinets on St106 trapped fighters. Make small
  decorative props non-blocking, as AJ does.
- Fighters could get stuck "hovering" in freefall on top of breakable props (St103, St602). After the fix, every
  stage gets a CPU match with a check for fighters stuck in the air.
- **Camera blockers.** The hideout camera could leave the room. We moved the camera blockers inside the walls and made
  them two-sided. Then walk into every wall and corner by hand to test.

### Camera and walls

AJ's own stages fade walls on the camera's side. `ABgObject` pieces carry side flags (`bXPlus`, `bXMinus`,
`bYPlus`, `bYMinus`, `bZPlus` for the ceiling) and a `DitheringCurveFloat`. OJ2 does the same with its own flags and
`BgHideArea` actors. Our ports are plain static meshes with no flags, so the camera often sat behind a wall.

Our fix is at runtime:

- A tool reads OJ2's level data and lists each flagged wall or ceiling piece by placed location and side.
- About 2 s into the match, the ASI matches that list against the components of the stage's `St..._Geo` sublevel.
- About 20 times a second, it hides each side the camera looks away from: looking toward −X hides the X+ walls,
  looking steeply down hides the ceiling.
- Hide with `SetHiddenInGame` and `bCastHiddenShadow` on, so shadows and lighting stay the same.
  `SetRenderInMainPass(false)` does **not** work: the piece still writes depth and blacks out the room behind it.
- Floors are never hidden.

This is visual only, so it also runs online. Props in the middle of a room can still get between the camera and the
fighters, as they do in OJ2.

### Materials: the dotted look

Floors and walls near the camera showed a screen-door dot pattern. Cause: AJ's stage material instances all set
`FadeStart = FadeEnd = 0` (no camera dither), except `_dith` variants used on props that can block the camera. Our
material instances inherited the master material's default fade.

Fix in the builder:

- Lit material instances get `FadeStart/FadeEnd = 0`.
- Small movable props get a `_dith` copy that keeps the fade, so they turn see-through when they block the camera,
  as AJ's own props do.
- Untextured fake blob-shadow meshes are hidden.

### Other visual fixes

- **Foliage:** leaves and bushes need a masked (cutout) material. We also used OJ2's own leaf colours.
- **Light beams:** on St601 they showed as solid white slabs. We swapped them to AJ's see-through light-beam
  material.
- **Exposure:** St106 and St108 looked washed out. We lowered exposure and used darker, cooler lighting closer to
  OJ2's look.
- **Arena barrier:** the open stages (St501, St502, St601, St602) use see-through arena walls like the training gym's.

### Breakable props

- Breakable props are `ABgMov` actors. AJ's own setup works for ported props: we saw them shatter on every stage
  that has them.
- St501's 400 arena floor tiles use AJ's breakable floor-tile setup. A slammed fighter cracks a tile into OJ2's
  debris mesh with smoke, and it stays broken for the match. The ground under the tiles still holds the fighters.
  St501's outer ground tiles and edge pieces are not breakable yet.
- A "Stage Hazards: Off" rule clears every break cause in each prop's `FMovDestructParam` (`ABgMov +0x11F0`) and
  its damage flags in `FMovDamageParam` (`+0x1298`). The game fills these at BeginPlay, so the ASI applies the change
  a few seconds into the match and rescans later for props spawned after that. Online keeps hazards on, because
  breaking changes gameplay.

## Lighting and time of day

The ported stages are dynamic-lit. Four of them have a `StylizedWeatherActor` (St501, St502, St601, St602). Calling its
`SetHourAndWeatherType(int32 Hour, EWeatherType WeatherType)` through `ProcessEvent` (parameters: Hour at offset 0,
WeatherType at 4; 0 = clear) changes the time of day. The actor fades to the new hour over about 20 s by itself. A
full day/night cycle during a match is just calling it again as the clock moves. We saw no stalls.

- **Floodlights:** St501 has stadium spot lights built into the level, hidden. The ASI shows them from 19:00 to 05:59.
  They had to be toned down to half brightness, or the arena floor blew out.
- **Vanilla AJ stages** have baked lighting. The weather actor changes nothing on screen there, even with its lights
  zeroed. For those we tint the stage instead: the ASI writes `ColorGain` and `ColorSaturation` into the stage's own
  unbound post-process component (`PostProcessComponent_Common` on `BP_PostProcessVolumeActor`). In this build's
  `FPostProcessSettings`, byte 0 holds `bOverride_ColorSaturation` (0x08) and `bOverride_ColorGain` (0x40). The volume
  is unbound, so intros and cinematics get the same tint. The HUD is drawn after post-process and is not affected.
- All of this is lighting only, so each player can pick their own time of day online.

## Cinematics on ported and custom stages

- AJ's own Plus Ultra cinematics hide the stage with spawnables inside the level sequence: a backdrop mesh and
  post-process volumes. OJ2 swapped the background in code instead, so its ported cameras have no spawnables, and the
  stage shows behind them. We hide the stage's static meshes while one of those cameras plays (about 500 meshes on
  St103) and show them again afterwards.
- A cinematic Plus Ultra snaps the attacker to a fixed world position near the origin and plays there. On a stage
  whose arena is far from the origin (Hosu Back Alley sits around y = −162,000 cm), the cinematic plays in the void
  or above the roofs. Our fix moves the snapped fighters back to the hit spot right after the snap. At the end, it
  puts back any fighter the clip carried more than 2.5 m away or 1 m up.
- The team cinematic is anchored at the map centre. On St501 that put the caller at height 0, under the floor. We
  lift the caller to the partners' height.
- On roofed stages, some cinematic shots look up into the roof. OJ2 swaps in a sky there (`OnBgChange`); AJ has no
  equivalent. Not solved.

**Our advice (not tested further):** build new arenas around the world origin. Cinematic Plus Ultras assume the
fight happens near it.

## Sky stages (built from AJ's own maps)

The three sky stages reuse vanilla content:

- The fight floor is the training gym's single flat floor plane, invisible, with the gym's see-through barrier walls
  marking the edges.
- The scenery is another AJ map placed 30-100 m below.
- The first version used the Gunga map's own ground collision. We replaced it with the gym floor. On the floor
  plane, landing, knockdowns, wall splats and Plus Ultras all play normally.

## Online

All eight ported stages played LAN 3v3 matches with every frame identical on both sides. Both players need the same
stage files. A different map build (like the broken St502 above) shows up as a crash or a desync before the fight.

## Test checklist for a new stage

- CPU vs CPU match, start to finish, on screen.
- Walk into every wall and corner. The camera must stay inside, and walls in front must fade or hide.
- Knock fighters into every large prop: does it block, break, or trap?
- Watch for fighters stuck in the air after landing on props.
- A Plus Ultra cinematic and a team cinematic: is the stage hidden, and do the fighters land back on the floor?
- Stage select: name, art, and the right level loading for the id.
- If it is meant for online: a LAN match with a state comparison.
