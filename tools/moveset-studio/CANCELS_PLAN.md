# Plan: "Cancels into:" checklist per move part (Quick panel)

Status: a plan only. Nothing is built yet, and merging waits for the user.
The user's words: "there isnt a easy way to handle cancels ... I think the best way to handle cancels would be
"Cancels into:" / dash (tick box, ticked) / quirk 1 (untick) / quirk 2 (untick) / etc".

## Where cancels live today
- **The montage:** an `ANS_AttackCancelFlag` window. Its `CancelParam[]` entries each hold:
  - `Command` (ECommandId: Dash, Melee, Unique1, ExUnique2, PlusUltra1, …);
  - or `UseCustomAttackCommand` (EUseAttackId) when that isn't None;
  - and a `CancelPattern`.

  In Pl02's montages only `DefaultCancel` (76) and `HitCancel` (42) occur. `roster::cancel_targets` reads all of this, and the Quick panel lists it read-only under each window.
- **The Lua:** the `action.Set{Hit,NotBlocked,Default}{,Customize}AttackCancel("<flag or command>", on)` calls. Two examples from Pl02 `ActionAttackExMelee.lua`:
  - ground: `SetDefaultCustomizeAttackCancel("Melee", true)` inside the loop, once a hit landed unblocked after a section change;
  - air: `SetHitAttackCancel("CF_Unique1", false)` before the part and `true` after it.

  The sim records these as `lua_cancels` (sim.rs ~1445), but Quick doesn't show them.
- **Play and Combo** already allow both kinds (`play::cancel_ok`), so anything this panel writes is checked there with no extra work.

## UI: one block per part, under the part's Timing
```
Cancels into:                          when          window
[x] Dash                               on hit   v    f24-f40   (montage)
[ ] Quirk 1 · <its name>
[ ] Quirk 2 · <its name>
[x] Jab (Melee)                        always        whole part (Lua: SetDefaultCustomizeAttackCancel, after a hit)
[ ] Jump   [ ] Guard   ...
```
- **The rows:**
  - Dash and Jump first;
  - then every attack the fighter has, by its Studio name (`roster::into_label`), in move-list order: Melee, Unique1-4, the Ex versions, Unguardable, PlusUltra;
  - then any other ECommandId the fighter's own montages use.

  A row is ticked when a window of this part's montage, or a Lua call in this part's function, opens a cancel into it.
- **When:** each tick takes one of these:
  - **on hit**: the game's HitCancel, which the sim's cancel_ok counts as landed or blocked;
  - **on hit, not blocked**: NotBlockedCancel;
  - **always**: DefaultCancel.

  "On block" alone is shown only if the exe's ECancelPattern has a value for it (see the questions below). Pl02 uses none.
- **Window:**
  - The default is the part's existing cancel window.
  - If there's none, it is the part's recovery: from the end of its last hit window to its AN_AnimEnd (or to the montage end if it has none).
  - Each tick then shows its frames, and a drag on the timeline's Cancel lane edits them, as today.
- **Lua-set rows:** these say "(Lua: <call>, <condition>)".
  - When the call is a plain on/off around the part (the air example), the tick and the condition can be edited.
  - When it sits in game logic (the ground example's hit check), the row is read-only, with "edit in Lua" on hover.

## What a tick writes
1. **Tick, on a part with a cancel window:** add a `CancelParam` entry (`Command=<cmd>`, `CancelPattern=<when>`) to that window.
   - This uses the existing notify-edit path (`CancelParam[N].Command=…`, where one past the end appends; see cli.rs `--notify`).
   - The project records it like any notify value edit, so revert, undo and Changes work as they do now.
2. **Tick, on a part with no window:** add an `ANS_AttackCancelFlag` over the default window.
   - The donor is the existing pick: this fighter's own window first, then the plainest (main.rs ~6790).
   - Its CancelParam becomes the one entry.
3. **Change the condition:** set `CancelPattern` on that entry.
4. **Untick a montage cancel:** drop the entry.
   - If it was the window's only entry, remove the window instead (the existing notify remove).
   - Dropping one list entry is new: today an edit can append to CancelParam but not remove from it. That needs one new op on notify props, `drop CancelParam[N]`, written into montages and shown in Changes. It is the only new edit kind.
5. **Lua cancels (step 2 below):**
   - Ticking "for the whole part" writes `action.Set<When>CustomizeAttackCancel("<Cmd>", true)` right after the part's PlayAnimation or TrackingProcess, and `false` after its wait loop. That is the air example's shape, with the Customize form taking command names.
   - Unticking an editable Lua row flips the call's `true` to `false`, or removes Studio's own pair.
   - Edits go into the project's Lua copy (as splits do now), which export already ships in the loose pak.
6. **Two places at once:** when one target is opened both by a window and by the Lua, unticking clears both, and the row says so before it writes.

## Steps
1. **Montage half:**
   - the checklist, with Lua rows read-only;
   - tick, condition, and window default;
   - the new `drop CancelParam[N]` op;
   - Changes lines such as "Ex Melee 0: cancels into Dash on hit (f24-f40)".
2. **Lua half:** editable plain on/off calls, and Studio's own whole-part pairs. A peer explicitly allowed doing the montage half first.
3. Later: the per-step overview table (an existing request) gets a "cancels" cell from the same data.

## Tests
- Unit tests:
  - the target list for Pl02 (rows, order, labels);
  - tick, untick and condition on a window JSON, including the round trip of the drop op;
  - the default window from the hit windows and AN_AnimEnd;
  - finding a Lua cancel per part function, and the plain-vs-logic test;
  - the Lua pair write and its undo.
- E2e:
  - on Pl02 Ex Melee (ground), in a temp project, tick Dash on hit;
  - export, read back the montage: one more CancelParam entry, Command=Dash, Pattern=HitCancel;
  - Combo tab: Ex Melee into a dash press inside the window cancels, and outside it doesn't.
- In game: one tick per condition, by the user. Studio can't run the game here.

## Questions
1. Does ECancelPattern have an on-block-only value? `roster::cancel_targets` guesses `GuardCancel`/`BlockedCancel`, but neither occurs in Pl02's data. Read the enum from the exe (Ghidra on the box) before offering "on block".
2. Does `NotBlockedCancel` exist as a montage pattern, or only as the Lua `SetNotBlocked*` call? This is also a read from the exe.
3. Should Jump, Guard and Step be on the list? Pl02's montages use Dash, but Jump and Guard as ECommandId cancels aren't seen there.
