# Moveset Studio: hand-off (2026-12-16)

Branch `studio-live`, pushed to `box` (head 5f50602). Not on GitHub (origin was last pushed at 258e458). Nothing
below has been loaded in the game yet. Build: `cargo build --release` in `app/` (16 warnings, all old);
`cargo test --release`: 15 pass. The user restarts the app to get a new build.

## Done this session

**Play tab (sim, `play.rs`, `sim.rs`)**, rules read from the exe (Ghidra notes in `calib/HIT_RULES.md`):
- Movement inputs follow the exe's input dispatcher 0x1457b7e20: Guard > Dodge > Dash > Jump > Run > RunEnd.
- Each action's default open shifts come from its class (vtable +0x2f8 reset, then +0x300 per class); `default_open`
  in `play.rs`. An attack interrupts movement only where Attack is open.
- Air actions: guard -> AirGuard, dash -> AirChaseBegin, jump -> AirJumpBegin. Counts per airtime come from
  ActionParam `空中ジャンプ.回数` / `ダッシュ.空中.回数` (which key feeds the exe's max is ours).
- Dodge: a right-stick flick (keys Left/Right arrow, script O/P), in the flick's direction.
- Fast fall: jump double-tapped in the air (15-frame window, ours). Both inputs come from the user, not the exe.
- A run that ends in the air falls (JumpFall, ours).

**Timeline (`main.rs` `fn timeline`, `notifyui.rs`)**:
- Lanes are always shown, each with a + that adds at the playhead. Rarer lanes appear when used, or through More.
- Bar labels, a right-click menu, Ctrl+wheel zoom and Shift+wheel pan.
- Effect picker: the game's NS_ and P_ systems via `fmcli ls`, listed in the background. Sound picker: the
  SoundNames the cached fighters' moves use.
- Notify editor: bone dropdowns, number drags, ticks, and Pick... buttons.
- Edit values on a game notify swaps in an editable copy (`edit_copy`).

**Effects (`cascade.rs`, a subagent's work, merged)**: Cascade systems simulated and drawn, and sprites for
Niagara too; see DESIGN.md 9i for what is approximated. Master materials' default textures now resolve
(`matshader.rs`).

**Making moves**:
- Replace... on a step: another clip (a new montage copying the current one, its timeline kept) or another
  montage. Uses `montages.txt` `new` + `row`.
- The app and `--list/--show/--sim` now load the project's new montages and rows (`Fighter.new_montages`, refit in
  `load_montage`).
- `steps +/-` (`steps.rs`): new combo step. It copies the last step in the project's Lua, sets the row to the end of
  ActionAttackParam's list, and copies the AttackParam hitboxes. It can use an anim key no move names. If the last
  step's montage has no ANS_ShiftChangeAnimation window, it adds one (45%-85%, ours). Cut last step removes the
  call to it.
- `copy in...` (`movecopy.rs`): replaces a slot with any fighter's move. The Lua is renamed (ActionAttackX,
  EAttackId, DB path strings), the source's anim keys are mapped onto the slot's keys plus free keys with table rows
  to the source's montages, and the DB files and projectiles are put in place by a new `put` add (contents under
  `<project>/imports/`).
- Every fighter's montages use `SK_pl00_001_Skeleton`, so cross-fighter animations play.

**Quick panel**: frame data at a glance (one press, standing and guarding dummy, rerun on each save). The Changes
list has a "this move" / "all" toggle, montages.txt lines with revert, and "revert this move".

**Fixes**:
- `lua_new_step` found the wrong closing `end` (Bakugo's are indented).
- Another fighter's montage or clip was read from this fighter's cache (same names); `import::owner`.
- Anim table rows to `..._0` montages broke uatool (`zen::add_name`).

## Guesses to keep flagged

- **Free anim keys** (`free_anim_keys`): table keys that no move's Lua plan names and that aren't named after a
  move. The game may still play one natively.
- **AirChase**: its branch flag `0x145807620` is unknown; we take "Attack open".
- **Fitted sim constants**: as before, in `HIT_RULES.md`.

## Testing headless

Always set `MS_PROJECT` to a temp folder: the default is the user's real project (46+ changes).

- `MS_AUTOSHOT="Attack:anim:seconds:out.png"` plus `MS_AUTOSHOT_OFFSCREEN=1`. It sometimes exits without a file:
  retry up to 3 times.
- The autoshot waits for the frame data, the picker list and effects.
- Hooks for the new features:
  - `MS_AUTOSHOT_ADD=<class>` (as a lane's +) and `MS_AUTOSHOT_PICK=<search>`
  - `MS_AUTOSHOT_STEP=Attack:Ground|Air[:key|-]`
  - `MS_AUTOSHOT_COPY=SrcPl:SrcAttack:SlotAttack`
  - `MS_AUTOSHOT_CLIP=<file.psa|.ueanim>[|use]` (Replace... > A clip from Blender, Use pressed)
- Play tab: `MS_AUTOSHOT_PLAY="D@10-40,U@60-62,I@..,O@..,P@.."` and `MS_AUTOSHOT_PLAY_END=<f>`; stderr `play:` lines.
- Env: `FMCLI=D:\AJTools\fmcli\fmcli.exe`, `MS_CACHE=D:\AJTools\moveset-cache`, and
  `MS_LAYER=<game>\HeroGame\Content\Paks`.

## Open (also in FEATURE_REQUESTS.md)

- Copy single steps between moves; a brand-new move slot.
- Sound preview, and the game's full sound list.
- Effects: beams, ribbons and trails; HDR colour; in-game comparison.
- Play: dodge gauge and penalty, the double-tap window, the reaction picker's situations, AirGuard lift, anim picks.
- An in-game test of an export containing copied moves, added steps or replaced animations.
