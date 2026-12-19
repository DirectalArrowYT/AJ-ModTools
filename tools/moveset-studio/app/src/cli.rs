//! Headless commands, so scripts and agents can do the whole job without the window:
//! list moves -> show a move's values and notifies -> set values / retime notifies -> export.
//! Every change goes into the same project files the app uses (edits.txt, timing.txt).

use crate::import::{self, Fmcli};
use crate::project::{self, Project, Seg};
use crate::{apply_timing, data, load_fighter, load_move, timing_for, Fighter, Move};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "\
moveset-studio                                    open the app
moveset-studio --roster [--force]                 the selectable fighters (game command lists, Deluxe clones)
moveset-studio --list <PlNN> [<project>]          attacks and the anims each plays (index, anim key, DB step);
                                                  with <project>, its adds and Lua (<project>/lua/) applied
                                                  (and its split parts numbered). Every <anim> below takes
                                                  that index (list with the same project) or the anim key
moveset-studio --lua <project> <PlNN> <Attack>    copy the move's ActionAttack<Attack>.lua (the copy the game runs:
                                                  mods, a Deluxe clone's base) into <project>/lua/ to edit by hand;
                                                  --list/--sim/--show with the project read it, --export packs it
moveset-studio --lua-step <project> <PlNN> <Attack> ground|air [--row N] [--anim <AnimId>]
moveset-studio --new-montage <project> <new AM name or /Game path> <from montage /Game path> [<clip>] [--len <seconds>]
moveset-studio --anim-row <project> <PlNN or anim table /Game path> <key> <montage>
moveset-studio --clip <project> </Game clip path> <file.ueanim> [--donor <PerTrack clip>] [--noroot]
                                                  a new animation clip, cooked by Studio (no Unreal): the file is
                                                  copied into <project>/clips/, resampled to 60 fps on --export and
                                                  written as a PerTrack AnimSequence cloned from the donor (default
                                                  Pl12 co022_JumpTop). Play it with --new-montage ... <clip path>
moveset-studio --clip-reimport <project> <clip name or /Game path>
                                                  read a project clip again from the .psa/.ueanim it was imported from
                                                  (the GUI's Replace... > A clip from Blender records it), as the
                                                  Changes panel's re-import does
moveset-studio --anim-write <file.ueanim> </Game clip path> <out folder> [--donor <clip>] [--noroot]
                                                  the same clip as legacy .uasset/.uexp under <out folder>/HeroGame/
                                                  Content/... (no project, no container), for checks
                                                  a new combo step: copies the last <Attack>_Ground_N/_Air_N function
                                                  as N+1, chains it from N on the next press (NextAttack), and sets
                                                  its InitializeActionAttack row (--row, default one past the file's
                                                  highest) and TrackingProcess anim (--anim, e.g. EPl20...::at004_x)
moveset-studio --show <PlNN> <Attack> <anim> [<project>]
                                                  a move's notifies (with index) and its hitbox/damage values
                                                  as `<file> <path> = <value>`; with <project>, its edits applied
moveset-studio --set <project> <file> <path> <value>
                                                  change one DB value (file and path as --show prints them)
moveset-studio --time <project> <PlNN> <Attack> <anim> <id> <start> <end>
                                                  retime a notify; <id> as --show prints it (#N montage notify,
                                                  <clip>:N clip notify); times in seconds, or fN for game frame N
                                                  (one-based, 60 fps after ANS_AnimSpeed, as the timeline shows)
moveset-studio --trim <project> <PlNN> <Attack> <anim> <from> <to> | off
                                                  cut the move's animation down to <from>..<to> (times as --time,
                                                  on the untrimmed move; - for its start / end); notifies outside
                                                  don't play, the rest shift with it; off plays it whole again.
                                                  --show/--time/--add-notify then use the trimmed move's times
moveset-studio --split <project> <PlNN> <Attack> <anim> <time> [after|before]
moveset-studio --unsplit <project> <PlNN> <Attack> <anim>
                                                  undo a split: the part split off <anim> (or that <anim> was split
                                                  off) goes (montage copy, anim-table row, trim, its play in the Lua)
                                                  and the other part plays both halves again
moveset-studio --repair-ends <project>
moveset-studio --lua-ended <project> <montage path> on|off   (the part's Lua ends it: export lets it out with no AN_AnimEnd)
moveset-studio --show <PlNN> <Attack> <anim> <project> --exported
                                                  also print the montage's notifies as export writes them, marked
                                                  where they differ from the project view
                                                  put back AN_AnimEnd where the project removed it from a new or
                                                  trimmed part (it never finishes in the game without one)
moveset-studio --remove-step <project> <PlNN> <Attack> <ActionAttack.._N>   (its caller goes on to the step after it)
                                                  split part <anim> at <time> (as --time, untrimmed): the step's
                                                  lead-in part (A) plays its clip up to there, <anim> from there
moveset-studio --remove <project> <PlNN> <Attack> <anim> <id>
moveset-studio --restore <project> <PlNN> <Attack> <anim> <id>
                                                  drop a notify from this move, or bring it back
moveset-studio --add-notify <project> <PlNN> <Attack> <anim> <from> <start> <end> [<param>=<value>...]
                                                  a new montage notify, a copy of <from>: an id of this move as
                                                  --show prints it (#N, <clip>:N, +N), a class name
                                                  (ANS_AttackCancelFlag, AN_PlayEffect_Niagara, AN_PlaySound...;
                                                  the copy comes from a cached fighter's move) or <asset>:N.
                                                  Times as --time (end ignored for instant notifies); params as
                                                  --notify-classes prints them, e.g. CancelParam[0].Command=Dash
                                                  CancelParam[0].CancelPattern=HitCancel, NiagaraTemplate=/Game/..,
                                                  SocketName=R_hand, LocationOffset.X=-30, SoundName=..; an index
                                                  one past the end adds an entry (CancelParam[1].Command=Jump)
moveset-studio --notify-set <project> <PlNN> <Attack> <anim> +N <param> <value>
                                                  change a parameter of an added notify (+N as --show prints it);
                                                  --time / --remove work on +N too
moveset-studio --notify-classes [<filter>]        notify classes that can be added, with an example's params
moveset-studio --parity <PlNN>                    the Play tab's parity line: sim vs that fighter's recordings
moveset-studio --choices [<key>]                  enum-like DB keys (DamageType...) and the values the cached DBs use
moveset-studio --add-file <project> <file> <new file>
moveset-studio --add-row <project> <file> <row> <new row>
moveset-studio --add-item <project> <file> <path to a list entry, ending in [N]> [<key>=<value>...]
moveset-studio --add-key <project> <file> <path> <value>
                                                  new DB file / row / list entry (copies) or a missing key;
                                                  then --set their values like any other (adds.txt)
moveset-studio --keys <project> <file> <path>     keys the object at <path> lacks that the same place has in
                                                  other rows / fighters (with an example value), for --add-key
moveset-studio --remove-row <project> <file> <row>
moveset-studio --remove-item <project> <file> <path to a list entry, ending in [N]>
moveset-studio --remove-key <project> <file> <path>
moveset-studio --remove-file <project> <file>     remove a DB row / list entry (a hitbox: <step>.コリジョン[N]) /
                                                  key / whole file (export drops its dblist line); warns about
                                                  hitboxes, DB values and Lua that still name it; --revert add N
moveset-studio --clone-prj <project> <PlNN> <Attack> <Prj name> <new name>
                                                  a new projectile file copied from one the move fires, plus a
                                                  copy of its 弾 entry firing the new one (dblist line on export)
moveset-studio --revert <project> all|<file> <path>|time <montage> <id>|add <N>|trim <montage>
moveset-studio --changes <project>                list the project's edits
moveset-studio --base <project> mods|vanilla      edit on top of the installed mods (default) or the vanilla game
moveset-studio --export <project> [--pl Pl160,..] a pak pair per character with changes (or those): out/zzz_<Name>_PlNNN_P.utoc
                                                  and/or out/zzz_<Name>_PlNNNloose_P.pak, each .pak with the game's mod .sig
moveset-studio --export <project> --one-pak       one pak pair for the whole project: zzz_<Name>_P / zzz_<Name>loose_P
moveset-studio --uatool <args..>                  run the uatool export uses (UATOOL, else the built-in one), e.g.
                                                  --uatool tojson in.uasset out.json
moveset-studio --export <project> ... --install   also copy them into the local game (DeluxeEdition/Paks, ~deluxe_mods),
                                                  numbered after every installed mod; only Studio's own files replaced
                                                  the game: MS_GAME (its folder), else the HeroGame above the
                                                  Paks field / MS_LAYER, else above MS_PAKS
moveset-studio --uninstall <project> [--pl Pl160] remove what --install put in the game (every character's, or those)
moveset-studio --install-check      installed.tsv rows whose files are gone (dropped), and installed exports built on an older base
moveset-studio --sim <PlNN> <Attack> [--frames N] [--air] [--no-press | --press f1,f2..] [--hold N]
                [--hit] [--block] [--rising] [--dist cm] [--dummy stand|air|guard] [--tech] [--project <dir>]
                                                  training stage: run the move's Lua on a 60 fps clock and print
                                                  each frame (montage, montage frame, rate, DB step and row, hit
                                                  window, open windows, events), the hit frames per step, and
                                                  every native the script called tagged db/model/approx/stub.
                                                  --dummy puts the calibrated dummy at --dist (phase 2): real
                                                  hit tests, hit stop, damage, measured reactions
moveset-studio --combo <PlNN> <script|name> [--window <row> <span>] [--dummy ..] [--project <dir>]
                                                  Combo tab: inputs at set session frames (`J@1 J@20-22 WJ@60`,
                                                  keys as in the tab, or a name from the project's combos.txt)
                                                  through the Play session; prints each move, each hit, its combo
                                                  link or where it drops. --window: move input <row> (from 1)
                                                  +-span frames and print where the string connects
moveset-studio --sim-check [<PlNN>]               replay the AJBot calibration recordings (calib/obs) in the sim
                                                  and print the error per mechanic
moveset-studio --sound <cue> [--play]           a sound notify's cue: its sheet (exported to the cache once) and WAVs
moveset-studio --clone-check <PlNNN> [<PlBase> <Name>]
                                                  is a Deluxe clone in HeroGame/DeluxeEdition/clones.txt (its line and
                                                  base), else the line to add (flags copied from another clone); the
                                                  file is not written
moveset-studio --cam <game path>                  a camera asset (a /Game/Sequencer/... LevelSequence): lens settings
                                                  and each animated property's keys; read only
moveset-studio --rig-check <model.uemodel | clip.ueanim | folder> --owner <PlNNN|0> [--registry <deluxe_skeleton.txt>] [--pl <PlNN>]
                                                  is a port's rig covered by the shared-skeleton bone registry: its bones
                                                  as vanilla / registered / not in the skeleton, the rows to request
                                                  (name, parent, owner, rest pose) for the missing ones, the registry's
                                                  own lint, and errors for a registry bone a socket, hitbox or camera
                                                  uses (--pl: that fighter's cached DB and montages are scanned for the
                                                  bones they name). Read only: the registry is never written
moveset-studio --cam-set <project> <asset> <track property | FieldOfView> scale <x> | key <i> <v> | set <v>
                                                  edit a camera asset's numbers in place (scale a float track's keys
                                                  and tangents, set one key, set the FieldOfView); written on --export
moveset-studio --psk <PlNN> <out.psk | folder> [--project <dir>]
                                                  the fighter's mesh + skeleton for Blender's PSK/PSA add-on: bind
                                                  pose, UV0, vertex colours, normals, a material per section, weights
moveset-studio --psa <PlNN> <out.psa | folder> <Attack>[:<anim>] | </Game/clip path> ... [--project <dir>] [--psk]
                                                  clips on the fighter's skeleton, one sequence per clip (an Attack
                                                  alone: every anim it plays), baked per frame as the viewport plays
                                                  them; --psk also writes the .psk next to it
moveset-studio --psk-info <file.psk | file.psa>   the file's chunks, counts, materials / sequences
moveset-studio --psa-import <in.psa> <out.ueanim> [--sequence <name|index>] [--objpath /Game/...] [--pl <PlNN>] [--keep-helpers]
                                                  a Blender PSA back to a .ueanim for the UE import (as psa2ueanim.py
                                                  --rules raw); *_EX joint helpers get one rest key as in vanilla
                                                  clips (the game drives them; --keep-helpers keeps the PSA's keys);
                                                  --pl lists bones the fighter's skeleton lacks
moveset-studio --check <PlNN> [<Attack>]          smoke test
moveset-studio --fx-show <system>                 what can be edited in an effect (MS_LAYER for a mod's paks)
moveset-studio --fx-set <project> <system> mesh <emitter> <renderer#> <entry#> = sx sy sz
               --fx-set <project> <system> color <curve> = hue sat val r g b
               --fx-set <project> <system> literal <script> <float#> = v
               --fx-set <project> <system> mi <material instance> <param> = v [v v v]
                                                  record an effect edit (a value back at base drops it)
moveset-studio --fx-copy <project> <system> <montage> [<clip>]
                                                  that move plays its own copy of the system (prints the copy's
                                                  path; --fx-set it to edit only that move's effect). <clip>: the
                                                  clip that holds the notify, for a clip notify; run it for each
                                                  notify of the move that plays it (they share one copy)
moveset-studio --aura <project> <PlNNN> [--from <PlMMM>] [--hue <deg>] [--gain <x>] [--set <field> <v>...] [--clear]
                                                  the Rising aura colour of a character: its own DT_AwakingAuraParam
                                                  table, a table (--from, default the character's own) turned in hue
                                                  and intensity; --set <row>.AuraColor r g b a, or
                                                  <row>.OutlineBloomParam[0|1].<Outline|Midline|Inline|Edgeline>Color r g b a
                                                  / .OutlineGlow v, after the turn. --clear drops the edit
moveset-studio --aura-show <PlNNN>                a table's fields (the game's, or a character's table to start from)
moveset-studio --fx <game path> [--paks <dir>] [--disasm] [--sim <frames>] [--assets]
                                                  an effect system: emitters (CPU/GPU), renderers, materials, scripts;
                                                  --assets (Cascade) loads its meshes, textures and materials and
                                                  prints per material: own shader (vertex factory) / stand-in / skipped;
                                                  decodes every VectorVM script. --paks reads another Paks folder
                                                  (e.g. vanilla plus a mod's paks); --sim runs it at 60 fps and
                                                  prints particle counts and the first particle per emitter
moveset-studio --bones <PlNN> <Attack> <anim> [<filter>]
                                                  debug: detected helper bones and how each bone is keyed
";

/// Some(exit code) when args are a headless command
pub fn run(args: &[String]) -> Option<i32> {
    let cmd = args.get(1)?.as_str();
    let a: Vec<&str> = args.iter().skip(2).map(|s| s.as_str()).collect();
    let r = match cmd {
        "--help" | "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        "--roster" => roster(a.first() == Some(&"--force")),
        "--bones" if a.len() >= 3 => bones(a[0], a[1], a[2], a.get(3).copied().unwrap_or("")),
        // --list <PlNN> [<project>] (or --project <project>)
        "--list" => list(a.first().copied().unwrap_or("Pl02"), a.iter().skip(1).copied().find(|x| *x != "--project")),
        "--lua" if a.len() == 3 => lua_copy(a[0], a[1], a[2]).map(|(f, new)| println!("{} {}", if new { "copied to" } else { "already in the project:" }, f.display())),
        "--lua-step" if a.len() >= 4 => lua_step(a[0], a[1], a[2], a[3], &a[4..]),
        "--new-montage" if a.len() >= 3 => new_montage(a[0], a[1], a[2], &a[3..]),
        "--anim-row" if a.len() == 4 => anim_row(a[0], a[1], a[2], a[3]),
        "--clip" if a.len() >= 3 => clip_add(a[0], a[1], a[2], &a[3..]),
        "--anim-write" if a.len() >= 3 => anim_write(a[0], a[1], a[2], &a[3..]),
        "--clip-reimport" if a.len() == 2 => clip_reimport(a[0], a[1]),
        "--show" if a.len() >= 3 => {
            let exported = a.contains(&"--exported");
            let a: Vec<&str> = a.iter().copied().filter(|x| *x != "--exported").collect();
            show(a[0], a[1], a[2], a.get(3).copied(), exported)
        }
        "--set" if a.len() == 4 => set(a[0], a[1], a[2], a[3]),
        "--time" if a.len() == 7 => time(a[0], a[1], a[2], a[3], a[4], a[5], a[6]),
        "--trim" if a.len() >= 5 => trim(a[0], a[1], a[2], a[3], &a[4..]),
        "--split" if a.len() >= 5 => split(a[0], a[1], a[2], a[3], a[4], a.get(5).copied().unwrap_or("after")),
        "--remove-step" if a.len() == 4 => remove_step(a[0], a[1], a[2], a[3]),
        "--remove" if a.len() == 5 => remove(a[0], a[1], a[2], a[3], a[4], true),
        "--restore" if a.len() == 5 => remove(a[0], a[1], a[2], a[3], a[4], false),
        "--revert" if a.len() >= 2 => revert(a[0], &a[1..]),
        "--unsplit" if a.len() == 4 => unsplit(a[0], a[1], a[2], a[3]),
        "--repair-ends" if a.len() == 1 => repair_ends(a[0]),
        "--lua-ended" if a.len() == 3 && matches!(a[2], "on" | "off") => lua_ended(a[0], a[1], a[2] == "on"),
        "--changes" if a.len() == 1 => changes(a[0]),
        "--sound" if !a.is_empty() => sound(a[0], a.get(1) == Some(&"--play")),
        "--add-notify" if a.len() >= 7 => add_notify(a[0], a[1], a[2], a[3], a[4], a[5], a[6], &a[7..]),
        "--notify-set" if a.len() == 7 => notify_set(a[0], a[1], a[2], a[3], a[4], a[5], a[6]),
        "--notify-classes" => notify_classes(a.first().copied().unwrap_or("")),
        "--choices" => choices(a.first().copied().unwrap_or("")),
        "--add-file" if a.len() == 3 => add(a[0], project::Add::File { src: db_rel(a[1]), new: db_rel(a[2]) }),
        "--add-row" if a.len() == 4 => add(a[0], project::Add::Row { file: db_rel(a[1]), row: a[2].into(), new: a[3].into() }),
        "--add-item" if a.len() >= 3 => add(
            a[0],
            project::Add::Item {
                file: db_rel(a[1]),
                path: project::parse_path(a[2]),
                set: a[3..].iter().filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            },
        ),
        "--add-key" if a.len() == 4 => add(a[0], project::Add::Key { file: db_rel(a[1]), path: project::parse_path(a[2]), value: a[3].into() }),
        "--keys" if a.len() == 3 => keys(a[0], a[1], a[2]),
        "--remove-row" if a.len() == 3 => drop(a[0], db_rel(a[1]), vec![Seg::Key(a[2].into())]),
        "--remove-item" if a.len() == 3 => {
            let path = project::parse_path(a[2]);
            if matches!(path.last(), Some(Seg::Idx(_))) { drop(a[0], db_rel(a[1]), path) } else { Err(anyhow::anyhow!("{}: end the path in [N]", a[2])) }
        }
        "--remove-key" if a.len() == 3 => drop(a[0], db_rel(a[1]), project::parse_path(a[2])),
        "--remove-file" if a.len() == 2 => drop(a[0], db_rel(a[1]), Vec::new()),
        "--clone-prj" if a.len() == 5 => clone_prj(a[0], a[1], a[2], a[3], a[4]),
        "--base" if a.len() == 2 && (a[1] == "mods" || a[1] == "vanilla") => base(a[0], a[1]),
        "--export" => export(&a),
        // --uatool <args>: the uatool export uses (UATOOL, else the built-in one, else tools/bin / Setup / PATH)
        "--uatool" => crate::zen::locate_tool("UATOOL", "uatool").and_then(|p| {
            eprintln!("uatool: {}{}", p.display(), if crate::embedded::is_builtin(&p) { " (built in)" } else { "" });
            let st = std::process::Command::new(&p).args(&a).status().with_context(|| format!("run {}", p.display()))?;
            anyhow::ensure!(st.success(), "uatool exited with {st}");
            Ok(())
        }),
        "--uninstall" => uninstall(&a),
        "--install-check" => {
            let fm = Fmcli::from_env();
            let mut v = crate::install::prune_missing(&fm.cache);
            v.extend(crate::install::stale_check(&fm, &log));
            println!("{}", if v.is_empty() { "no problems found".to_string() } else { v.join("\n") });
            Ok(())
        }
        "--fx" if !a.is_empty() => fx(&a),
        "--fx-set" if a.len() >= 5 => fx_set(&a),
        "--fx-copy" if a.len() >= 3 => fx_copy(&a),
        "--fx-show" if !a.is_empty() => fx_show(a[0]),
        "--aura" if a.len() >= 2 => aura(&a),
        "--aura-show" if !a.is_empty() => aura_show(a[0]),
        "--shader" if !a.is_empty() => shader(&a),
        "--sim" if a.len() >= 2 => sim(a[0], a[1], &a[2..]),
        "--combo" if a.len() >= 2 => combo(a[0], a[1], &a[2..]),
        "--sim-check" => crate::simcheck::run(a.first().copied().unwrap_or("Pl02")),
        "--react-check" => react_check(a.first().copied().unwrap_or("Pl02")),
        "--parity" => {
            println!("{}", crate::simcheck::parity(a.first().copied().unwrap_or("Pl02")));
            Ok(())
        }
        "--clone-check" if !a.is_empty() => crate::clonereg::check(&Fmcli::from_env(), a[0], a.get(1).copied(), a.get(2).copied()).map(|r| print!("{r}")),
        "--cam" if !a.is_empty() => cam(a[0]),
        "--rig-check" if !a.is_empty() => rig_check(&a),
        "--cam-set" if a.len() >= 5 => cam_set(&a),
        "--psk" if a.len() >= 2 => crate::pskpsa::cli_psk(&a),
        "--psa" if a.len() >= 3 => crate::pskpsa::cli_psa(&a),
        "--psk-info" if a.len() == 1 => crate::pskpsa::cli_info(a[0]),
        "--psa-import" if a.len() >= 2 => crate::pskpsa::cli_psa_import(&a),
        "--check" => crate::check(a.first().copied().unwrap_or("Pl02"), a.get(1).copied()),
        c if c.starts_with("--") => {
            eprint!("{USAGE}");
            return Some(2);
        }
        _ => return None,
    };
    Some(match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e:#}");
            1
        }
    })
}

fn log(s: String) {
    eprintln!("{s}");
}

/// `base`: the project whose base setting (installed mods or vanilla) applies; without one, mods are laid over
pub(crate) fn fighter(pl: &str, base: Option<&Project>) -> Result<(Fmcli, Fighter)> {
    let fm = Fmcli::from_env();
    let f = load_fighter(&fm, pl, false, base, &log)?;
    if !f.mods.is_empty() {
        eprintln!("{pl}: modded by {} (values include them)", f.mods.join(", "));
    }
    Ok((fm, f))
}

/// `<anim>`: the index `--list` prints (with the same project: its split parts shift the numbers), or the part's anim
/// key (`at002_Attack1_2`), which doesn't depend on the numbering
pub(crate) fn anim_index(f: &Fighter, ai: usize, anim: &str) -> Result<usize> {
    let a = &f.attacks[ai];
    if let Ok(i) = anim.parse::<usize>() {
        a.anims.get(i).with_context(|| format!("{} has {} anims; --list {} <project> numbers them", a.name, a.anims.len(), f.pl))?;
        return Ok(i);
    }
    a.anims
        .iter()
        .position(|m| m.key.eq_ignore_ascii_case(anim))
        .with_context(|| format!("<anim> {anim}: neither an index nor an anim key of {} (--list {} <project> shows both)", a.name, f.pl))
}

pub(crate) fn attack_index(f: &Fighter, name: &str) -> Result<usize> {
    f.attacks
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(name))
        .with_context(|| format!("no attack {name}; --list {} shows them", f.pl))
}

/// `--sim` options -> sim::Opts and the project dir
pub fn sim_opts(rest: &[&str]) -> Result<(crate::sim::Opts, Option<String>)> {
    use crate::sim::{Opts, Press};
    let mut o = Opts::default();
    let mut proj = None;
    let mut it = rest.iter();
    while let Some(&k) = it.next() {
        let mut val = || it.next().copied().with_context(|| format!("{k} needs a value"));
        match k {
            "--frames" => o.max_frames = val()?.parse()?,
            "--air" => o.ground = false,
            "--no-press" => o.press = Press::None,
            "--press" => o.press = Press::At(val()?.split(',').map(|f| f.trim_start_matches('f').parse()).collect::<Result<_, _>>()?),
            "--hold" => o.hold = val()?.parse()?,
            "--hit" => o.hit = true,
            "--block" => o.blocked = true,
            "--rising" => o.rising = true,
            "--press-buffer" => o.press_buffer = val()?.parse()?,
            "--dist" => o.target_dist = val()?.parse()?,
            "--dummy" => {
                use crate::dummy::{DummyOpts, Stance};
                let stance = match val()? {
                    "stand" => Stance::Stand,
                    "air" => Stance::Air,
                    "guard" => Stance::Guard,
                    "crouch" => bail!("the game has no crouch (no crouch anims or state): stand, air or guard"),
                    v => bail!("--dummy {v}: stand, air or guard"),
                };
                o.dummy = Some(DummyOpts { stance, tech: o.dummy.as_ref().is_some_and(|d| d.tech), wall: o.dummy.as_ref().and_then(|d| d.wall), walls: o.dummy.as_ref().map(|d| d.walls.clone()).unwrap_or_default() });
            }
            "--tech" => o.dummy.get_or_insert_with(Default::default).tech = true,
            "--wall" => o.dummy.get_or_insert_with(Default::default).wall = Some(val()?.parse()?),
            "--project" => proj = Some(val()?.to_string()),
            _ => bail!("unknown --sim option {k}"),
        }
    }
    Ok((o, proj))
}

/// `--combo <pl> <script|name> [--window <row> <span>] [sim options]`: a Combo tab script (`J@1 J@20-22 K@60`,
/// or a name from the project's combos.txt) through the Play session; prints each run, each hit and its link
fn combo(pl: &str, script: &str, rest: &[&str]) -> Result<()> {
    let mut rest: Vec<&str> = rest.to_vec();
    let mut win = None;
    if let Some(i) = rest.iter().position(|x| *x == "--window") {
        let row: usize = rest.get(i + 1).context("--window <row> <span>")?.parse()?;
        let span: u32 = rest.get(i + 2).context("--window <row> <span>")?.parse()?;
        win = Some((row, span));
        rest.drain(i..i + 3);
    }
    let (mut opts, proj) = sim_opts(&rest)?;
    opts.dummy.get_or_insert_with(Default::default);
    let p = proj.as_deref().map(|d| Project::open_or_new(Path::new(d))).transpose()?;
    let (fm, f) = fighter(pl, p.as_ref())?;
    let f = std::sync::Arc::new(f);
    let p = p.unwrap_or(Project { dir: PathBuf::new(), name: String::new(), edits: Vec::new(), timing: Vec::new(), notifies: Vec::new(), adds: Vec::new(), vanilla: false, fx: Vec::new(), fx_copies: Vec::new(), aura: Vec::new(), cam: Vec::new() });
    let s = match crate::combo::load(&p.dir).into_iter().find(|c| c.name == script) {
        Some(s) => s,
        None => crate::combo::Script::parse_short("cli", script)?,
    };
    let hp = crate::dummy::hp(&f.pl);
    if let Some((row, span)) = win {
        anyhow::ensure!((1..=s.rows.len()).contains(&row), "--window {row}: the script's inputs are 1..{}", s.rows.len());
        let (ranges, tried) = crate::combo::window(&fm, &f, p, opts, &s, row - 1, span, hp);
        println!("input {row} ({} at f{}): {}", s.rows[row - 1].keys, s.rows[row - 1].frame, crate::combo::ranges_text(&ranges, &tried));
        println!("{}", tried.iter().map(|t| format!("f{}:{}h{}{}", t.frame, t.hits, if t.drops > 0 { format!("/{}drop", t.drops) } else { String::new() }, if t.ok { "*" } else { "" })).collect::<Vec<_>>().join(" "));
        return Ok(());
    }
    let m = crate::combo::run(&fm, &f, p, opts, &s, hp);
    println!("{} frames", m.run.frames.len());
    for l in m.outcome.lines() {
        println!("{l}");
    }
    Ok(())
}

fn sim(pl: &str, attack: &str, rest: &[&str]) -> Result<()> {
    let (opts, proj) = sim_opts(rest)?;
    let p = proj.as_deref().map(|d| Project::open_or_new(Path::new(d))).transpose()?;
    let (fm, f) = fighter(pl, p.as_ref())?;
    // `action:<X>`: a Common action (movement: DashBegin, Run, JumpRise, ...) on its own
    if let Some(x) = attack.strip_prefix("action:") {
        let r = crate::run_action_live(&fm, &f, x, opts, &log, None)?;
        print!("{}", r.text(pl));
        for l in &r.log {
            eprintln!("lua: {l}");
        }
        return Ok(());
    }
    // `react:<attack>/<DamageParam row>`: the dummy's reaction to that row through the game's damage Lua
    if let Some(x) = attack.strip_prefix("react:") {
        let (an, row) = x.split_once('/').context("react:<attack>/<DamageParam row>")?;
        let a = &f.attacks[attack_index(&f, an)?];
        let r = crate::dummy::row(&a.damage_param, row).with_context(|| format!("no DamageParam row {row} in {an}"))?;
        let mut q = crate::dummy::DamageReq::of(&r, 0.0);
        if opts.blocked {
            q.process = if r.force_air_guard { "AirGuard" } else { "Guard" }.into();
        }
        if let Some(d) = &opts.dummy {
            q.tech = d.tech;
            q.wall = d.wall;
        }
        eprintln!("{q:?}");
        let r = crate::run_damage(&fm, &f, &q, &log)?;
        print!("{}", r.text(pl));
        if let Some(fa) = r.free_after {
            println!("free from frame {fa}");
        }
        let mut spans: Vec<(u32, u32)> = Vec::new();
        for fr in r.frames.iter().filter(|f| f.inv) {
            match spans.last_mut() {
                Some(s) if s.1 + 1 == fr.n => s.1 = fr.n,
                _ => spans.push((fr.n, fr.n)),
            }
        }
        println!("invincible: {}", if spans.is_empty() { "never".into() } else { spans.iter().map(|(a, b)| format!("f{a}-{b}")).collect::<Vec<_>>().join(", ") });
        return Ok(());
    }
    let ai = attack_index(&f, attack)?;
    let empty = Project { dir: PathBuf::new(), name: String::new(), edits: Vec::new(), timing: Vec::new(), notifies: Vec::new(), adds: Vec::new(), vanilla: false, fx: Vec::new(), fx_copies: Vec::new(), aura: Vec::new(), cam: Vec::new() };
    let r = crate::run_sim(&fm, &f, p.as_ref().unwrap_or(&empty), ai, opts, &log)?;
    print!("{}", r.text(pl));
    for l in &r.log {
        eprintln!("lua: {l}");
    }
    Ok(())
}

/// every recorded reaction (calib rules.json) against the same hit run through the game's damage Lua: the path
/// from the hit (along and height, relative to where the dummy was hit) and when it ends. Recordings with k > 0
/// were hit mid-reaction (the Lua run starts from a standing dummy at that height): flagged
fn react_check(pl: &str) -> Result<()> {
    use crate::dummy;
    let (fm, f) = fighter(pl, None)?;
    let rules = dummy::rules();
    if rules["fighter"].as_str() != Some(pl) {
        bail!("no recorded reactions for {pl} (calib rules.json is {})", rules["fighter"].as_str().unwrap_or("?"));
    }
    let num = |v: &serde_json::Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0) as f32;
    let (mut sa, mut sz, mut nn) = (0.0f32, 0.0f32, 0u32);
    println!("{:44} {:>3} {:>5} {:>6} {:>6} {:>8}  end ours/rec", "attack/row/state (label, hit k)", "k", "n", "along", "height", "act");
    for (key, list) in rules["reactions"].as_object().context("rules.json reactions")? {
        let mut parts = key.splitn(3, '/');
        let (an, row, state) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));

        let Ok(ai) = attack_index(&f, an) else { continue };
        let Some(r) = dummy::row(&f.attacks[ai].damage_param, row) else { continue };
        for m in list.as_array().into_iter().flatten() {
            let c: Vec<[f32; 3]> = m["curve"].as_array().into_iter().flatten().map(|p| [num(&p[0]), num(&p[1]), num(&p[2])]).collect();
            if c.is_empty() {
                continue;
            }
            // a guarded hit runs the Guard action (ground guards only: the recordings' AirGuard is another path)
            let act = m["act"].as_str().unwrap_or("");
            if state == "guard" && act != "Guard" && act != "DamageWeak" {
                continue;
            }
            let mut q = dummy::DamageReq::of(&r, c[0][2]);
            q.tech = state == "tech";
            if act == "Guard" {
                q.process = "Guard".into();
            }
            let Some(mut re) = crate::lua_reaction(&fm, &f, &q, &log) else { continue };
            let hs = dummy::timer_frames(r.hs[1]);
            for _ in 0..hs {
                re.curve.insert(0, re.curve[0]);
            }
            let n = c.len().min(re.curve.len());
            let (mut ea, mut ez) = (0.0f32, 0.0f32);
            for i in 0..n {
                ea += ((c[i][0] - c[0][0]) - re.curve[i][0]).abs();
                ez += (c[i][2] - re.curve[i][2]).abs();
            }
            let k = m["k"].as_u64().unwrap_or(0);
            if k == 0 {
                sa += ea;
                sz += ez;
                nn += n as u32;
            }
            let rec_end = if m["cut"].as_bool().unwrap_or(true) { "cut".to_string() } else { m["frames"].as_u64().unwrap_or(0).to_string() };
            println!(
                "{:44} {:>3} {:>5} {:>6.1} {:>6.1} {:>8}  {}/{}{}",
                format!("{key} ({})", m["label"].as_str().unwrap_or("?")),
                k,
                n,
                ea / n.max(1) as f32,
                ez / n.max(1) as f32,
                if re.act.trim_start_matches("Damage") == m["act"].as_str().unwrap_or("").trim_start_matches("Damage") { "same" } else { m["act"].as_str().unwrap_or("?") },
                re.curve.len(),
                rec_end,
                if m["wall"].as_bool().unwrap_or(false) { " (stage wall in the recording)" } else { "" },
            );
        }
    }
    println!("first hits (k 0): mean error along {:.1} cm, height {:.1} cm over {nn} frames", sa / nn.max(1) as f32, sz / nn.max(1) as f32);
    Ok(())
}

/// which skeleton bones a move's first clip keys, and how far each strays from the bind pose (debugging posing)
fn bones(pl: &str, attack: &str, anim: &str, filter: &str) -> Result<()> {
    let (fm, f) = fighter(pl, None)?;
    let ai = attack_index(&f, attack)?;
    let m = load_move(&fm, &f, ai, anim_index(&f, ai, anim)?, &log)?;
    let c = m.clips.iter().find(|c| c.anim.is_some()).context("no clip with keys")?;
    let (a, map) = c.anim.as_ref().unwrap();
    println!("clip {}  {} frames @ {} fps, {} tracks", c.seg.clip_path, a.frames, a.fps, a.tracks.len());
    for h in &f.skel.helpers {
        println!("helper {} <- joint {} ({:?}, axis {:.2?})", f.skel.names[h.bone], f.skel.names[h.joint], h.rule, h.axis);
    }
    let fl = filter.to_lowercase();
    for (i, n) in f.skel.names.iter().enumerate() {
        if !fl.is_empty() && !n.to_lowercase().contains(&fl) {
            continue;
        }
        let parent = f.skel.parents[i];
        let pn = if parent >= 0 { f.skel.names[parent as usize].as_str() } else { "-" };
        let (bs, br, bp) = f.skel.bind_local[i].to_scale_rotation_translation();
        let s = match map[i].map(|k| &a.tracks[k]) {
            None => "not keyed".to_string(),
            Some(t) => {
                let mut rmax = 0f32;
                let mut pmax = 0f32;
                for fr in 0..a.frames.max(1) {
                    if let Some(r) = t.sample_rot(fr as f32) {
                        rmax = rmax.max(r.angle_between(br).to_degrees());
                    }
                    if let Some(p) = t.sample_pos(fr as f32) {
                        pmax = pmax.max(p.distance(bp));
                    }
                }
                format!("keyed rot {}  pos {}  scl {}  max {rmax:.1} deg / {pmax:.2} cm from bind", t.rot.len(), t.pos.len(), t.scl.len())
            }
        };
        let _ = bs;
        println!("{i:4} {n:28} <- {pn:24} {s}");
    }
    Ok(())
}

fn roster(force: bool) -> Result<()> {
    let fm = Fmcli::from_env();
    let fallback = project::fighters(&fm).into_iter().collect();
    for (pl, n) in crate::roster::roster(&fm, crate::roster::paks_dir(&fm.exe).as_deref(), &fallback, force)? {
        println!("{pl}\t{n}");
    }
    Ok(())
}

fn list(pl: &str, proj: Option<&str>) -> Result<()> {
    let p = proj.map(|d| Project::open_or_new(Path::new(d))).transpose()?;
    let (_, f) = fighter(pl, p.as_ref())?;
    for i in p.as_ref().map(crate::split_trim_issues).unwrap_or_default() {
        println!("WARNING split: {i}");
    }
    if let Some(p) = p.as_ref() {
        let (i, n) = crate::dx_lead_issues(&f, p);
        for i in i {
            println!("WARNING dx lead-in: {i}");
        }
        for n in n {
            println!("note: {n}");
        }
    }
    if p.is_none() {
        eprintln!("(no project: the game's own parts and numbers; a project's split parts shift them. --list {pl} <project> numbers them as --split/--show/--trim with that project do, or pass the anim key)");
    }
    for a in &f.attacks {
        let (title, input) = crate::roster::attack_title(&a.name, &f.moves);
        let input = if input.is_empty() { String::new() } else { format!("  input {input}") };
        println!("{}  [{title}]{input}  (DB {})", a.name, a.db_rel);
        for g in crate::roster::groups(&a.name, &a.anims) {
            println!("  {}", g.label);
            for (i, p) in &g.parts {
                let m = &a.anims[*i];
                let montage = f.table.get(&m.key).map(|p| import::slug(p)).unwrap_or_else(|| format!("({})", crate::roster::missing_anim(&m.key)));
                let p = if g.parts.len() > 1 { format!("({p}) ") } else { String::new() };
                println!("    {i}  {p}{}  step {}  {}  [{}]", m.key, m.step.map(|s| s.to_string()).unwrap_or("-".into()), montage, m.func);
                for (_, func, step) in a.shared.iter().filter(|s| s.0 == *i) {
                    let how = if a.plan.iter().any(|(f, evs)| f == func && evs.iter().any(|e| matches!(e, crate::data::Ev::Anim(_)))) { "plays it again" } else { "goes on in this montage" };
                    println!("    {i}  {}  step {}  {how}  [{func}]", m.key, step.map(|s| s.to_string()).unwrap_or("-".into()));
                }
            }
        }
    }
    Ok(())
}

/// every scalar under `v` as (path, value)
fn flatten(v: &Value, path: &mut Vec<Seg>, out: &mut Vec<(Vec<Seg>, String)>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                path.push(Seg::Key(k.clone()));
                flatten(x, path, out);
                path.pop();
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                path.push(Seg::Idx(i));
                flatten(x, path, out);
                path.pop();
            }
        }
        _ => out.push((path.clone(), project::scalar_text(v).unwrap_or_default())),
    }
}

fn print_values(file: &str, vanilla: &Value, root: Vec<Seg>, p: Option<&Project>) {
    let Some(sub) = project::get(vanilla, &root) else { return };
    let mut rows = Vec::new();
    flatten(sub, &mut root.clone(), &mut rows);
    for (path, v) in rows {
        let edit = p.and_then(|p| p.edit_for(file, &path));
        match edit {
            Some(e) => println!("  {file} {} = {}   (vanilla {v})", project::path_text(&path), e.new),
            None => println!("  {file} {} = {v}", project::path_text(&path)),
        }
    }
}

/// --show --exported: the montage's notifies as export writes them (built from the game's or the winning mod's copy,
/// as the export does), each marked where the project view above differs: `+` only in the export, and the project
/// view's lines the export lacks after
fn show_exported(p: &Project, fm: &crate::import::Fmcli, m: &crate::Move) -> Result<()> {
    let (z, cs, _) = project::zen_inputs(p, fm, &log)?;
    let mo = &m.montage;
    let j = crate::zen::exported_montage(p, fm, &z, &fm.cache, &cs, &mo.path)?;
    let (got, len) = crate::zen::written_notifies(&j)?;
    let close = |a: f64, b: f64| (a - b).abs() < 5e-4;
    let view: Vec<(&str, f64, f64)> = m.notifies.iter().filter(|n| !n.removed && !n.cut && n.seg.is_none()).map(|n| (n.name.as_str(), n.t as f64, n.dur as f64)).collect();
    println!("as exported: length {len:.4}s (project view {:.4}s){}", mo.length, if close(len, mo.length as f64) { "" } else { "  DIFFERS" });
    let mut diff = 0;
    for (name, t, d) in &got {
        let same = view.iter().any(|v| v.0 == name && close(v.1, *t) && close(v.2, *d));
        diff += !same as usize;
        println!("  {} {name:<28} {t:.4}s +{d:.4}s  f{:.1}", if same { " " } else { "+" }, mo.frame(*t as f32));
    }
    for v in view.iter().filter(|v| !got.iter().any(|g| g.0 == v.0 && close(g.1, v.1) && close(g.2, v.2))) {
        diff += 1;
        println!("  - {:<28} {:.4}s +{:.4}s  (project view only)", v.0, v.1, v.2);
    }
    println!("{}", if diff == 0 { "the export matches the project view".to_string() } else { format!("{diff} line(s) differ: + only in the export, - only in the project view") });
    // the cancel windows' lists as written (UAssetAPI CancelParam arrays, in file order)
    let mut lists = Vec::new();
    cancel_lists(&j, &mut lists);
    for l in lists {
        println!("  written CancelParam: {}", l.join(", "));
    }
    Ok(())
}

/// every CancelParam array in a UAssetAPI json: per entry "Command/CancelPattern[/custom]", short enum names
fn cancel_lists(v: &serde_json::Value, out: &mut Vec<Vec<String>>) {
    match v {
        serde_json::Value::Object(o) => {
            if o.get("Name").and_then(|x| x.as_str()) == Some("CancelParam") && o.get("$type").and_then(|x| x.as_str()).is_some_and(|t| t.contains("ArrayPropertyData")) {
                let short = |e: &serde_json::Value, k: &str| -> String {
                    e["Value"].as_array().into_iter().flatten().find(|f| f["Name"] == k).and_then(|f| f["Value"].as_str()).unwrap_or("").rsplit("::").next().unwrap_or("").to_string()
                };
                let l = o.get("Value").and_then(|x| x.as_array()).into_iter().flatten().map(|e| {
                    let c = short(e, "UseCustomAttackCommand");
                    format!("{}/{}{}", short(e, "Command"), short(e, "CancelPattern"), if c.is_empty() || c == "None" { String::new() } else { format!("/custom {c}") })
                });
                out.push(l.collect());
                return;
            }
            o.values().for_each(|x| cancel_lists(x, out));
        }
        serde_json::Value::Array(a) => a.iter().for_each(|x| cancel_lists(x, out)),
        _ => {}
    }
}

fn show(pl: &str, attack: &str, anim: &str, proj: Option<&str>, exported: bool) -> Result<()> {
    let p = proj.map(|d| Project::open_or_new(Path::new(d))).transpose()?;
    let (fm, f) = fighter(pl, p.as_ref())?;
    let ai = attack_index(&f, attack)?;
    let a = &f.attacks[ai];
    let ni = anim_index(&f, ai, anim)?;
    let ma = a.anims.get(ni).with_context(|| format!("{} has {} anims", a.name, a.anims.len()))?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    if let Some(p) = &p {
        apply_timing(p, &mut m);
    }
    let mo = &m.montage;
    println!("{} anim {ni}: {}  montage {}", a.name, ma.key, mo.path);
    println!("length {:.4}s, {:.0} game frames", mo.length, mo.frame(mo.length) - 1.0);
    if let Some((from, to)) = mo.trim {
        println!(
            "trimmed: plays {from:.4}s to {to:.4}s of the {:.4}s montage (times below are the trimmed move's; --trim ... off undoes)",
            mo.untrimmed_length()
        );
    }
    for (name, t, next) in &mo.sections {
        println!("section {name} at {t:.4}s (f{:.1}) -> {next}", mo.frame(*t));
    }
    println!("notifies (id for --time/--remove: #N montage notify, <clip>:N clip notify):");
    for n in &m.notifies {
        let id = format!("{:<5}", notify_id(n));
        let frames = if n.dur > 0.0 {
            format!("f{:.1}-f{:.1}", mo.frame(n.t), mo.frame(n.t + n.dur))
        } else {
            format!("f{:.1}", mo.frame(n.t))
        };
        let edited = if n.cut {
            "   CUT (outside the trim)".to_string()
        } else if n.removed {
            "   REMOVED".to_string()
        } else if (n.t - n.v_t).abs() > 1e-6 || (n.dur - n.v_dur).abs() > 1e-6 {
            format!("   (vanilla {:.4}+{:.4}s)", n.v_t, n.v_dur)
        } else {
            String::new()
        };
        let src = String::new();
        println!(
            "  {id} {:<28} {:.4}s +{:.4}s  {frames}{src}  {}{edited}",
            n.name,
            n.t,
            n.dur,
            data::short_props(&n.props)
        );
    }
    if exported {
        show_exported(p.as_ref().context("--exported needs a project")?, &fm, &m)?;
    }
    for (si, sg) in m.montage.segments.iter().enumerate() {
        let fx: Vec<&str> = m
            .notifies
            .iter()
            .filter(|n| n.seg == Some(si) && !n.removed && crate::notify_lane(n).is_some_and(|l| (4..=6).contains(&l.0)))
            .map(|n| n.name.as_str())
            .collect();
        if !fx.is_empty() {
            println!(
                "note: clip {} carries {} effect/sound/face notifies of its own; they fire in this montage too \
                 (--remove drops one for this move only)",
                sg.clip_name(),
                fx.len()
            );
        }
    }
    let ap_file = format!("{}/AttackParam.json", a.db_rel);
    let dp_file = format!("{}/DamageParam.json", a.db_rel);
    let (key, hb) = match ma.step {
        Some(s) => a.hitboxes(s, ma.key.to_lowercase().contains("air")),
        None => Default::default(),
    };
    let print_prj = || {
        for (name, file, v) in &a.projectiles {
            println!("projectile {name} (fired by this move):");
            print_values(file, v, Vec::new(), p.as_ref());
        }
    };
    if key.is_empty() {
        println!("no AttackParam step for this anim");
        print_prj();
        return Ok(());
    }
    println!("hitboxes: AttackParam {key}");
    print_values(&ap_file, &a.attack_param, vec![Seg::Key(key.clone())], p.as_ref());
    let mut rows: Vec<String> = Vec::new();
    for (i, h) in hb.iter().enumerate() {
        let path = vec![Seg::Key(key.clone()), Seg::Key("コリジョン".into()), Seg::Idx(i), Seg::Key("ダメージ設定".into())];
        let row = p.as_ref().and_then(|p| p.edit_for(&ap_file, &path)).map(|e| e.new.clone()).unwrap_or_else(|| h.damage_row.clone());
        if !rows.contains(&row) {
            rows.push(row);
        }
    }
    for row in rows {
        println!("damage row {row}:");
        print_values(&dp_file, &a.damage_param, vec![Seg::Key(row)], p.as_ref());
    }
    print_prj();
    Ok(())
}

/// "#N" for a montage notify, "<clip>:N" for a clip notify
fn notify_id(n: &data::Notify) -> String {
    if let Some(k) = n.added {
        return format!("+{}", k + 1);
    }
    let i = n.idx.unwrap_or(0);
    if n.clip.is_empty() {
        format!("#{i}")
    } else {
        format!("{}:{i}", n.clip)
    }
}

fn find_notify(m: &Move, id: &str) -> Result<usize> {
    let want = if id.contains(':') || id.starts_with('#') || id.starts_with('+') { id.to_string() } else { format!("#{id}") };
    m.notifies.iter().position(|n| notify_id(n) == want).with_context(|| format!("no notify {want} (ids as --show prints them)"))
}

fn open_move(proj: &str, pl: &str, attack: &str, anim: &str) -> Result<(Project, Move)> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (fm, f) = fighter(pl, Some(&p))?;
    let ai = attack_index(&f, attack)?;
    let ni = anim_index(&f, ai, anim)?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    apply_timing(&p, &mut m);
    Ok((p, m))
}

/// --trim: the move plays only <from>..<to> of its montage (times on the untrimmed move), or all of it again (off)
fn trim(proj: &str, pl: &str, attack: &str, anim: &str, range: &[&str]) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (fm, f) = fighter(pl, Some(&p))?;
    let ai = attack_index(&f, attack)?;
    let ni = anim_index(&f, ai, anim)?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    crate::apply_timing_trim(&p, &mut m, false);
    let mo = &m.montage;
    let short = import::slug(&mo.path);
    if range == ["off"] {
        if crate::unsplit_of(&p.montage_ops(), &mo.path, f64::INFINITY).is_some() {
            bail!("{short} is half of a split: the whole montage would play the other part's motion twice. --unsplit {proj} {pl} {attack} {anim} joins them");
        }
        p.set_trim(&mo.path, None)?;
        println!("{short}: plays whole again ({:.4}s, {:.0} frames)", mo.length, mo.frame(mo.length) - 1.0);
        return Ok(());
    }
    let [from, to] = range else { bail!("--trim <project> <PlNN> <Attack> <anim> <from> <to> | off") };
    let tm = |s: &str, dflt: f32| -> Result<f32> { if s == "-" { Ok(dflt) } else { parse_time(&m, s) } };
    let (t0, t1) = (tm(from, 0.0)?, tm(to, mo.length)?);
    if t0 < -1e-4 || t1 > mo.length + 1e-4 || t1 - t0 < 1.0 / 60.0 {
        bail!("trim inside the montage (0 to {:.4}s, f1 to f{:.0}), end after start", mo.length, mo.frame(mo.length));
    }
    let (t0, t1) = (t0.max(0.0), t1.min(mo.length));
    p.set_trim(&mo.path, Some((t0, t1)))?;
    let was = format!("{short}: plays {t0:.4}s to {t1:.4}s (f{:.1} to f{:.1}) of {:.4}s", mo.frame(t0), mo.frame(t1), mo.length);
    crate::apply_timing(&p, &mut m);
    let cut: Vec<String> = m.notifies.iter().filter(|n| n.cut).map(|n| format!("{} {}", notify_id(n), n.name)).collect();
    println!("{was}; now {:.4}s, {:.0} frames", m.montage.length, m.montage.frame(m.montage.length) - 1.0);
    if !cut.is_empty() {
        println!("outside the trim, so they don't play: {}", cut.join(", "));
    }
    Ok(())
}

/// --split: `after` (the default) keeps <anim> up to <time> (on the untrimmed move) and adds a new part (a free anim
/// key) playing the rest right after it in the same step (the project's Lua copy); `before`: the step's lead-in part
/// plays <anim>'s clip up to <time>, <anim> from there
fn split(proj: &str, pl: &str, attack: &str, anim: &str, at: &str, mode: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (fm, f) = fighter(pl, Some(&p))?;
    let ai = attack_index(&f, attack)?;
    let ni = anim_index(&f, ai, anim)?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    crate::apply_timing_trim(&p, &mut m, false);
    let t = parse_time(&m, at)?;
    // the plan cuts inside the part's current trim (a split part split again keeps its start)
    crate::apply_timing_trim(&p, &mut m, true);
    let tag: String = p.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let lua = f.attacks.get(ai).and_then(|a| crate::attack_lua(&f, a, &p)).unwrap_or_default();
    let after = match mode {
        "after" => true,
        "before" => false,
        x => bail!("split mode {x}: after or before"),
    };
    let ops_now = p.montage_ops();
    println!("{}", crate::split_preview(&f, ai, ni, after, &lua, &ops_now));
    let plan = if after {
        crate::split_after_plan(&f, ai, ni, &m.montage, t, &ops_now, &lua)?
    } else {
        let (ops, note) = crate::split_part_ops(&f, ai, ni, &m.montage, t, &tag, &lua)?;
        crate::SplitPlan { ops, lua: None, note }
    };
    if let Some(text) = &plan.lua {
        let (dst, _) = lua_copy(proj, pl, attack)?;
        std::fs::write(&dst, text)?;
        println!("lua: {}", dst.display());
    }
    for o in plan.ops {
        println!("montages.txt: {}", o.line());
        p.put_montage_op(o)?;
    }
    println!("{}", plan.note);
    Ok(())
}

/// --unsplit: join part <anim> with the part split off it (crate::unsplit_of)
fn lua_ended(proj: &str, montage: &str, on: bool) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    p.set_lua_ended(montage, on)?;
    println!("{}: ended by Lua {}", crate::import::slug(montage), if on { "on" } else { "off" });
    Ok(())
}

fn repair_ends(proj: &str) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let gone: Vec<String> = crate::end_marker_removals(&p).into_iter().map(|i| p.timing[i].montage.clone()).collect();
    let n = crate::repair_end_markers(&mut p);
    if n > 0 {
        p.save()?;
    }
    for m in &gone {
        println!("AN_AnimEnd back on {}", crate::import::slug(m));
    }
    println!("{n} end marker(s) repaired");
    Ok(())
}

fn unsplit(proj: &str, pl: &str, attack: &str, anim: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let (fm, f) = fighter(pl, Some(&p))?;
    let ai = attack_index(&f, attack)?;
    let ni = anim_index(&f, ai, anim)?;
    let mut m = load_move(&fm, &f, ai, ni, &log)?;
    crate::apply_timing_trim(&p, &mut m, false);
    let ops = p.montage_ops();
    let u = crate::unsplit_of(&ops, &m.montage.path, m.montage.untrimmed_length() as f64).context("this part isn't half of a split")?;
    if let Some(r) = f.attacks.get(ai).and_then(|a| crate::attack_lua(&f, a, &p)).and_then(|l| u.lua(&l)) {
        let (text, note) = r?;
        let (dst, _) = lua_copy(proj, pl, attack)?;
        std::fs::write(&dst, text)?;
        println!("lua: {note}");
    }
    p.write_montage_ops(&u.ops(&ops))?;
    println!("{}", u.describe());
    Ok(())
}

/// --remove-step: combo step <func> no longer played (steps::remove_step on the project's Lua copy)
fn remove_step(proj: &str, pl: &str, attack: &str, func: &str) -> Result<()> {
    let (f, _) = lua_copy(proj, pl, attack)?;
    let (out, rep) = crate::steps::remove_step(&std::fs::read_to_string(&f)?, func)?;
    std::fs::write(&f, out)?;
    println!("{rep}\n{}", f.display());
    Ok(())
}

fn remove(proj: &str, pl: &str, attack: &str, anim: &str, id: &str, removed: bool) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let i = find_notify(&m, id)?;
    if let Some(k) = m.notifies[i].added {
        if !removed {
            bail!("{id} is an added notify: --add-notify it again");
        }
        let n = p.notifies.remove(k);
        p.save()?;
        println!("{} {id} {}: added notify removed", import::slug(&m.montage.path), n.name);
        return Ok(());
    }
    let mut e = timing_for(&m, i, None).context("notify has no index")?;
    e.removed = removed;
    let what = format!("{} {} {}", import::slug(&m.montage.path), notify_id(&m.notifies[i]), e.name);
    p.set_timing(e);
    p.save()?;
    println!("{what}: {}", if removed { "removed" } else { "restored" });
    Ok(())
}

/// the DB json `file` (relative to DB/, as --show prints it) that edits are made against: vanilla from the fmcli
/// cache, or with the installed mods laid over it unless the project's base is vanilla
fn vanilla_db(fm: &Fmcli, file: &str, p: &Project) -> Result<Value> {
    let pl = project::fighter_of(file).context("only fighter DB files (Character/Player/PlNN/...) for now")?;
    let db = crate::modpaks::fighter_db(fm, pl, !p.vanilla, &crate::modpaks::export_prefix(&p.name), &log);
    let db = project::staged_db(Some(p), pl, &db)?;
    let name = Path::new(file).file_name().and_then(|f| f.to_str()).unwrap_or(file);
    let hit: Option<PathBuf> = import::find_files(&db, name).find(|p| p.to_string_lossy().replace('\\', "/").ends_with(&format!("DB/{file}")));
    let hit = hit.with_context(|| format!("{file} not in the cache; run --list {pl} first"))?;
    let v = data::read_db(&hit);
    if v.is_null() {
        bail!("could not read {}", hit.display());
    }
    Ok(v)
}

fn set(proj: &str, file: &str, path: &str, value: &str) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let fm = Fmcli::from_env();
    let v = vanilla_db(&fm, file, &p)?;
    let segs = project::parse_path(path);
    let cur = project::get(&v, &segs).with_context(|| format!("{path} not found in {file} (dbedit only changes existing values)"))?;
    let old = project::scalar_text(cur).with_context(|| format!("{path} is not a single value"))?;
    if (cur.is_number() || old.parse::<f64>().is_ok()) && value.parse::<f64>().is_err() {
        bail!("{path} is a number, got {value}");
    }
    p.set(file, &segs, &old, value);
    p.save()?;
    println!("{file} {} : {old} -> {value}{}", project::path_text(&segs), if old == value { " (back to vanilla, edit removed)" } else { "" });
    Ok(())
}

fn time(proj: &str, pl: &str, attack: &str, anim: &str, id: &str, start: &str, end: &str) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let i = find_notify(&m, id)?;
    let n = &m.notifies[i];
    if n.cut {
        bail!("{id} is outside this move's trim; change the trim (--trim) to reach it");
    }
    if n.removed {
        bail!("{id} is removed in this project; --restore it first");
    }
    let tm = |s: &str| -> Result<f32> {
        Ok(match s.strip_prefix('f') {
            Some(fr) => m.montage.time_of_frame(fr.parse().with_context(|| format!("bad frame {s}"))?),
            None => s.parse().with_context(|| format!("bad time {s}"))?,
        })
    };
    let (mut t0, mut t1) = (tm(start)?, if end == "-" { tm(start)? } else { tm(end)? });
    // keep vanilla values exact when a frame lands on them
    for t in [&mut t0, &mut t1] {
        for v in [n.v_t, n.v_t + n.v_dur] {
            if (*t - v).abs() < 1e-5 {
                *t = v;
            }
        }
    }
    let (lo, hi) = match n.seg.and_then(|s| m.montage.segments.get(s)) {
        Some(s) => (s.start_pos, s.start_pos + s.len()),
        None => (0.0, m.montage.length),
    };
    if t0 < lo - 1e-4 || t0 > hi + 1e-4 || t1 > hi + 1e-4 {
        bail!("times must be inside {} ({lo:.4} to {hi:.4}s)", if n.clip.is_empty() { "the montage" } else { "the clip's segment" });
    }
    let dur = if n.v_dur > 0.0 {
        if t1 <= t0 {
            bail!("end must be after start");
        }
        t1 - t0
    } else {
        0.0
    };
    if let Some(k) = n.added {
        p.notifies[k].t = t0 + m.montage.trim_from();
        p.notifies[k].dur = dur;
        p.save()?;
        println!("{} {} {}: -> {t0:.4}+{dur:.4}s (f{:.1}-f{:.1})", import::slug(&m.montage.path), notify_id(n), n.name, m.montage.frame(t0), m.montage.frame(t0 + dur));
        return Ok(());
    }
    let e = timing_for(&m, i, Some((t0, dur))).context("notify has no index")?;
    p.set_timing(e);
    p.save()?;
    println!(
        "{} {} {}: {:.4}+{:.4}s -> {t0:.4}+{dur:.4}s (f{:.1}-f{:.1})",
        import::slug(&m.montage.path),
        notify_id(n),
        n.name,
        n.v_t,
        n.v_dur,
        m.montage.frame(t0),
        m.montage.frame(t0 + dur)
    );
    Ok(())
}

fn revert(proj: &str, what: &[&str]) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let before = p.change_count();
    match what {
        ["all"] => {
            p.edits.clear();
            p.timing.clear();
            p.notifies.clear();
            p.adds.clear();
        }
        ["add", n] => {
            let a = p.remove_add(n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).unwrap_or(usize::MAX)).context("no such add (see --changes)")?;
            println!("removed: {}", a.describe());
        }
        ["time", montage, id] => {
            let (clip, idx) = id.split_once(':').unwrap_or(("", id));
            let idx: usize = idx.trim_start_matches('#').parse().context("<id> is #N or <clip>:N")?;
            p.timing.retain(|t| {
                let clip_ok = if clip.is_empty() { t.clip.is_empty() } else { t.clip.rsplit('/').next() == Some(clip) };
                !(t.montage.ends_with(montage) && clip_ok && t.idx == idx)
            });
        }
        ["trim", montage] => {
            let ops = p.montage_ops();
            let m = ops
                .iter()
                .find_map(|o| match o {
                    crate::zen::MontageOp::Trim { montage: m, .. } if m == montage || m.ends_with(&format!("/{montage}")) => Some(m.clone()),
                    _ => None,
                })
                .context("no trim on that montage (see --changes)")?;
            if crate::unsplit_of(&ops, &m, f64::INFINITY).is_some() {
                bail!("{m} is half of a split: dropping its trim plays the other part's motion twice. --unsplit joins the parts");
            }
            p.set_trim(&m, None)?;
            println!("{m}: whole again");
        }
        [file, path] => {
            let segs = project::parse_path(path);
            p.edits.retain(|e| !(e.file == *file && e.path == segs));
        }
        _ => bail!("--revert <project> all | <file> <path> | time <montage> <id> | add <N> | trim <montage>"),
    }
    p.save()?;
    println!("removed {} change(s), {} left", before - p.change_count(), p.change_count());
    Ok(())
}

fn changes(proj: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    for (i, a) in p.adds.iter().enumerate() {
        println!("add {}: {}", i + 1, a.describe());
    }
    print!("{}", project::edits_text(&p.edits, None));
    print!("{}", project::timing_text(&p.timing));
    for n in &p.notifies {
        println!("{}", crate::notify_line(n));
    }
    // montages.txt: new montages, anim-table rows, trims (--revert <project> trim <montage> drops a trim)
    for o in p.montage_ops() {
        println!("montage {}", o.line().replace('\t', "  "));
    }
    for i in crate::split_trim_issues(&p) {
        println!("WARNING split: {i}");
    }
    // effect edits on packages the reads can't find (a removed mod): marked, the same check export makes
    let stale = match crate::fxexport::unresolved(&p, &Fmcli::from_env(), &|_| {}) {
        Ok(u) => u,
        Err(e) => {
            eprintln!("effect edit check failed: {e:#}");
            Default::default()
        }
    };
    let mark = |bad: bool| if bad { "UNRESOLVED " } else { "" };
    for c in &p.fx_copies {
        println!("{}{}", mark(stale.copies.contains(&c.path)), c.line());
    }
    for e in &p.fx {
        println!("{}{}", mark(stale.edits.contains(&e.line())), e.line());
    }
    println!("{} change(s)", p.change_count());
    if !stale.edits.is_empty() || !stale.copies.is_empty() {
        println!("{} effect edit(s), {} copy(ies) unresolved: the files Studio reads don't hold them (a removed mod?); export leaves them out", stale.edits.len(), stale.copies.len());
        for w in &stale.why {
            println!("  {w}");
        }
    }
    Ok(())
}

fn parse_time(m: &Move, s: &str) -> Result<f32> {
    Ok(match s.strip_prefix('f') {
        Some(fr) => m.montage.time_of_frame(fr.parse().with_context(|| format!("bad frame {s}"))?),
        None => s.parse().with_context(|| format!("bad time {s}"))?,
    })
}

#[allow(clippy::too_many_arguments)]
fn add_notify(proj: &str, pl: &str, attack: &str, anim: &str, from: &str, start: &str, end: &str, params: &[&str]) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let fm = Fmcli::from_env();
    let t0 = parse_time(&m, start)?;
    let t1 = if end == "-" { t0 } else { parse_time(&m, end)? };
    crate::note_project(&p);
    let mut nn = crate::donor_for(&m, &fm.cache, pl, from)?;
    if t0 < -1e-4 || t0 > m.montage.length + 1e-4 {
        bail!("start must be inside the montage (0 to {:.4}s)", m.montage.length);
    }
    nn.t = t0.max(0.0);
    if nn.dur > 0.0 {
        if t1 <= t0 {
            bail!("{} is a window: end must be after start", nn.name);
        }
        nn.dur = (t1 - t0).min(m.montage.length - nn.t);
    }
    // stored in untrimmed montage seconds
    nn.t += m.montage.trim_from();
    for kv in params {
        let (k, v) = kv.split_once('=').with_context(|| format!("{kv}: <param>=<value>"))?;
        if let Some(note) = crate::check_param(&nn, k, &fm.cache)? {
            println!("{note}");
        }
        nn.params.push((k.to_string(), v.to_string()));
    }
    crate::sound_rename(&mut nn);
    println!("{}", crate::notify_line(&nn));
    p.notifies.push(nn);
    p.save()?;
    println!("added as +{} (--time / --remove / --notify-set it with that id)", p.notifies.len());
    Ok(())
}

fn notify_set(proj: &str, pl: &str, attack: &str, anim: &str, id: &str, key: &str, value: &str) -> Result<()> {
    let (mut p, m) = open_move(proj, pl, attack, anim)?;
    let i = find_notify(&m, id)?;
    let k = m.notifies[i].added.with_context(|| format!("{id} is not an added notify (--add-notify a copy of it)"))?;
    if let Some(note) = crate::check_param(&p.notifies[k], key, &Fmcli::from_env().cache)? {
        println!("{note}");
    }
    let n = &mut p.notifies[k];
    n.params.retain(|(kk, _)| kk != key);
    n.params.push((key.to_string(), value.to_string()));
    crate::sound_rename(n);
    println!("{}", crate::notify_line(n));
    p.save()?;
    Ok(())
}

fn choices(key: &str) -> Result<()> {
    let fm = Fmcli::from_env();
    for (k, vals) in project::db_choices(&fm.cache) {
        if !key.is_empty() && k != key {
            continue;
        }
        if key.is_empty() {
            println!("{k}: {}", vals.iter().take(8).map(|v| v.0.as_str()).collect::<Vec<_>>().join(", ") + if vals.len() > 8 { ", ..." } else { "" });
            continue;
        }
        for (v, n) in vals {
            println!("{v:<28} {n:>5}x  {}", project::enum_hint(k, v).unwrap_or(""));
        }
    }
    Ok(())
}

fn notify_classes(filter: &str) -> Result<()> {
    let fm = Fmcli::from_env();
    let cat = data::notify_catalog(&fm.cache);
    let mut by: std::collections::BTreeMap<&str, Vec<&data::Donor>> = Default::default();
    for d in &cat {
        if d.name.to_lowercase().contains(&filter.to_lowercase()) {
            by.entry(d.name.as_str()).or_default().push(d);
        }
    }
    for (name, v) in &by {
        let d = v[0];
        println!("{name}  ({}, {} variant(s); e.g. {}:{})", if d.dur > 0.0 { "window" } else { "instant" }, v.len(), d.asset, d.idx);
        for (k, val) in crate::param_leaves(&d.props) {
            println!("    {k}={val}");
        }
    }
    Ok(())
}

/// a DB path as --show prints it (a leading DB/ or HeroGame/Content/DB/ is fine)
fn db_rel(f: &str) -> String {
    let f = f.replace('\\', "/");
    let f = f.strip_prefix("HeroGame/Content/").unwrap_or(&f);
    f.strip_prefix("DB/").unwrap_or(f).to_string()
}

/// the fighter's cached DB tree (mods laid over it unless the project's base is vanilla), before the project's adds
fn fighter_db(fm: &Fmcli, p: &Project, pl: &str) -> PathBuf {
    crate::modpaks::fighter_db(fm, pl, !p.vanilla, &crate::modpaks::export_prefix(&p.name), &log)
}

fn add(proj: &str, a: project::Add) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let pl = project::fighter_of(a.target()).context("only fighter DB files (Character/Player/PlNN/...) for now")?.to_string();
    let db = fighter_db(&Fmcli::from_env(), &p, &pl);
    let what = a.describe();
    let item = if let project::Add::Item { file, path, .. } = &a { Some((file.clone(), path[..path.len() - 1].to_vec())) } else { None };
    p.try_add(a, &db)?;
    p.save()?;
    println!("{what}");
    if let Some((file, list)) = item {
        let st = project::staged_db(Some(&p), &pl, &db)?;
        let v = data::read_db(&project::db_dir(&st).join(&file));
        let n = project::get(&v, &list).and_then(|l| l.as_array()).map(|l| l.len()).unwrap_or(1);
        let mut np = list;
        np.push(Seg::Idx(n - 1));
        println!("new entry: {file} {}", project::path_text(&np));
    }
    Ok(())
}

fn drop(proj: &str, file: String, path: Vec<Seg>) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let pl = project::fighter_of(&file).context("only fighter DB files (Character/Player/PlNN/...) for now")?.to_string();
    let fm = Fmcli::from_env();
    let db = fighter_db(&fm, &p, &pl);
    let a = project::Add::Drop { file, path };
    let what = a.describe();
    let n = p.adds.len();
    p.try_add(a.clone(), &db)?;
    p.save()?;
    println!("{what}  (--revert {proj} add {} undoes it)", n + 1);
    let st = project::staged_db(Some(&p), &pl, &db)?;
    for w in project::drop_refs(&p, &st, &db.parent().unwrap().join("lua"), &a) {
        println!("warning: {w}");
    }
    Ok(())
}

fn keys(proj: &str, file: &str, path: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let file = db_rel(file);
    let pl = project::fighter_of(&file).context("only fighter DB files (Character/Player/PlNN/...) for now")?.to_string();
    let fm = Fmcli::from_env();
    let st = project::staged_db(Some(&p), &pl, &fighter_db(&fm, &p, &pl))?;
    let v = p.apply(&file, &data::read_db(&project::db_dir(&st).join(&file)));
    let path = project::parse_path(path);
    let have = project::get(&v, &path).with_context(|| format!("{file}: {} not found", project::path_text(&path)))?;
    let ks = project::known_keys(&fm.cache, &file, &path, have);
    if ks.is_empty() {
        println!("no known keys missing");
    }
    for (rel, ex) in ks {
        println!("{}  (e.g. {ex})", project::path_text(&rel));
    }
    Ok(())
}

fn clone_prj(proj: &str, pl: &str, attack: &str, src: &str, new: &str) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    let db = fighter_db(&Fmcli::from_env(), &p, pl);
    let at = p.clone_projectile(&db, pl, attack, src, new)?;
    p.save()?;
    println!("Character/Player/{pl}/Projectile/{new}.json: copy of {src}");
    println!("Character/Player/{pl}/Attack/{attack}/ActionAttackParam.json {at}: new 弾 entry firing {new}");
    Ok(())
}

/// `--pl Pl160[,Pl166]` in `a`
fn pl_list(a: &[&str]) -> Option<Vec<String>> {
    let i = a.iter().position(|x| *x == "--pl")?;
    Some(a.get(i + 1)?.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
}

/// the project argument: the first that isn't a flag or a flag's value
fn proj_arg<'a>(a: &[&'a str]) -> &'a str {
    let mut it = a.iter().copied();
    while let Some(x) = it.next() {
        match x {
            "--pl" => {
                it.next();
            }
            x if x.starts_with("--") => {}
            x => return x,
        }
    }
    "."
}

/// --uninstall <proj> [--pl Pl160[,...]]: the project's installs (every character's), or those characters'
fn uninstall(a: &[&str]) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj_arg(a)))?;
    let cache = Fmcli::from_env().cache;
    match pl_list(a) {
        Some(pls) => {
            for pl in pls {
                print!("{}", crate::install::uninstall(&cache, &format!("{}_{pl}", p.name))?);
            }
        }
        None => print!("{}", crate::install::uninstall(&cache, &p.name)?),
    }
    Ok(())
}

/// --export <proj> [--install] [--pl Pl160[,...] | --one-pak]: a pak pair per character (all with changes, or those),
/// or one for the whole project
fn export(a: &[&str]) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj_arg(a)))?;
    let chars = if a.contains(&"--one-pak") { None } else { Some(pl_list(a).unwrap_or_else(|| p.characters().into_keys().collect())) };
    let (out, report) = crate::export_install(&p, &Fmcli::from_env(), chars.as_deref(), a.contains(&"--install"), &log)?;
    println!("{report}\nwrote {}", out.display());
    Ok(())
}

/// --shader <material> [--paks dir] [--vf FNiagaraMeshVertexFactory] [--type TBasePassPSFNoLightMapPolicy] [--index N]
fn shader(a: &[&str]) -> Result<()> {
    let mut fm = Fmcli::from_env();
    let mut wgsl_out: Option<PathBuf> = None;
    let mut material = false;
    let mut probe: Option<PathBuf> = None;
    let (mut path, mut vf, mut ty, mut index) = (None, "FNiagaraMeshVertexFactory".to_string(), "TBasePassPSFNoLightMapPolicy".to_string(), None);
    let mut it = a.iter();
    while let Some(x) = it.next() {
        match *x {
            "--paks" => fm.paks = Some(PathBuf::from(it.next().context("--paks <dir>")?)),
            "--vf" => vf = it.next().context("--vf")?.to_string(),
            "--type" => ty = it.next().context("--type")?.to_string(),
            "--index" => index = Some(it.next().context("--index")?.parse::<usize>()?),
            "--material" => material = true,
            "--probe" => probe = Some(PathBuf::from(it.next().context("--probe <dir>")?)),
            "--wgsl" => wgsl_out = Some(PathBuf::from(it.next().context("--wgsl <file>")?)),
            p => path = Some(p.trim_end_matches(".uasset").to_string()),
        }
    }
    let path = path.context("--shader <material>")?;
    if let Some(dir) = probe {
        return probe_material(&fm, &path, &dir);
    }
    if material {
        let v = match vf.as_str() {
            "FParticleSpriteVertexFactory" => crate::fxmat::Vf::Sprite,
            "FMeshParticleVertexFactory" => crate::fxmat::Vf::MeshParticle,
            _ => crate::fxmat::Vf::NiagaraMesh,
        };
        let m = crate::fxmat::load_vf(&fm, &path, v)?;
        println!("{}", crate::fxmat::summary(&m));
        if std::env::var_os("MS_GPU_CHECK").is_some() {
            let instance = wgpu::Instance::default();
            let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).map_err(|e| anyhow::anyhow!("{e}"))?;
            let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).map_err(|e| anyhow::anyhow!("{e}"))?;
            match crate::render::check_fx_material(&device, &queue, &m) {
                Ok(()) => println!("gpu: pipeline builds ({})", adapter.get_info().name),
                Err(e) => println!("gpu: FAILED {e}"),
            }
        }
        for (s, v) in &m.cbs {
            let f: Vec<String> = v.chunks(4).take(20).map(|c| format!("({})", c.iter().map(|u| format!("{:.3}", f32::from_bits(*u))).collect::<Vec<_>>().join(","))).collect();
            if v.iter().any(|&u| u != 0) {
                println!("cb{s}: {}", f.join(" "));
            }
        }
        for (r, t) in &m.textures {
            println!("t{r}: {} srgb {} {}", if t.path.is_empty() { "(engine stand-in)" } else { &t.path }, t.srgb, t.image.as_ref().map(|i| format!("{}x{}", i.w, i.h)).unwrap_or_default());
        }
        for (s, st) in &m.samplers {
            println!("s{s}: {st:?}");
        }
        for n in &m.notes {
            println!("note: {n}");
        }
        return Ok(());
    }
    let mc = crate::matshader::material_chain(&fm, &path)?;
    println!("chain: {}", mc.chain.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" -> "));
    println!("shader map from {}", mc.chain[mc.map_at].0);
    let i = match index {
        Some(i) => i,
        None => mc.resource_index(&vf, &ty).with_context(|| format!("no {ty} for {vf}"))?,
    };
    let (sh, rt) = mc.shader(i, crate::matshader::oodle_path(&fm).as_deref())?;
    println!("resource table: bits {:#x} textures {:?} samplers {:?} srvs {:?} uavs {:?} hashes {:x?}", rt.bits, rt.textures, rt.samplers, rt.srvs, rt.uavs, rt.layout_hashes);
    println!("shader {i}: kind {} sm{}.{}, {} instructions", sh.kind, sh.major, sh.minor, sh.ins.len());
    for e in &sh.inputs {
        println!("  in  {}{} v{} mask {:04b} used {:04b} sys {} type {}", e.name, e.index, e.register, e.mask, e.used, e.sysval, e.comp_type);
    }
    for e in &sh.outputs {
        println!("  out {}{} o{} mask {:04b}", e.name, e.index, e.register, e.mask);
    }
    if let Some(out) = wgsl_out {
        let t = crate::wgsl::translate(&sh)?;
        std::fs::write(&out, &t.wgsl)?;
        let module = naga::front::wgsl::parse_str(&t.wgsl).map_err(|e| anyhow::anyhow!("{}", e.emit_to_string(&t.wgsl)))?;
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .map_err(|e| anyhow::anyhow!("{}", e.emit_to_string(&t.wgsl)))?;
        println!("wgsl: {} lines, valid; cbs {:?} resources {:?} samplers {:?} inputs {:?} notes {:?}", t.wgsl.lines().count(), t.cbs, t.resources, t.samplers, t.inputs, t.notes);
        return Ok(());
    }
    print!("{}", crate::dxbc::disasm(&sh));
    Ok(())
}

/// --fx on a Cascade system: emitters with what is not simulated, assets, particle counts per frame
fn cascade_fx(fm: &Fmcli, j: &std::path::Path, path: &str, assets: bool, frames: usize) -> Result<()> {
    let sys = crate::cascade::load(j, path)?;
    println!("Cascade {path}: {} emitters, delay {}", sys.emitters.len(), sys.delay);
    for n in &sys.notes {
        println!("note: {n}");
    }
    for e in &sys.emitters {
        println!(
            "  {} {:?}{} {} loops {} mat {} modules: {}",
            e.name,
            e.kind,
            if e.gpu { " (gpu)" } else { "" },
            if e.local { "local" } else { "world" },
            e.loops,
            import::slug(&e.material),
            e.module_list.iter().map(|m| if m.1 { m.0.clone() } else { format!("{}(-)", m.0) }).collect::<Vec<_>>().join(",")
        );
        for n in &e.notes {
            println!("    note: {n}");
        }
    }
    if assets {
        let a = crate::cascade::load_assets(fm, &sys);
        for (m, me) in &a.fx.meshes {
            let Some(me) = me else {
                println!("mesh {m}: failed");
                continue;
            };
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for v in &me.verts {
                for k in 0..3 {
                    lo[k] = lo[k].min(v[k]);
                    hi[k] = hi[k].max(v[k]);
                }
            }
            println!("mesh {m}: {} verts, bounds {lo:.2?} .. {hi:.2?}", me.verts.len());
        }
        let mut keys: Vec<_> = a.keys.iter().collect();
        keys.sort();
        for ((m, vf), key) in keys {
            let t = a.fx.material_tex.get(m).cloned().flatten();
            let own = match a.fx.materials.get(key) {
                Some(Ok(x)) => format!("own shader, {}", x.vf.type_name()),
                Some(Err(_)) => "stand-in".into(),
                None => "skipped".into(),
            };
            println!("material {m} [{} emitter] -> {} ({own}, additive {})", vf.type_name(), t.as_deref().unwrap_or("(none)"), a.additive.get(m).copied().unwrap_or(false));
        }
        for m in &a.fx.skipped {
            println!("material {m} -> skipped (distortion)");
        }
        for n in &a.fx.notes {
            println!("note: {n}");
        }
    }
    let sys = std::sync::Arc::new(sys);
    let mut sim = crate::cascade::Sim::new(sys.clone());
    for f in 0..frames {
        sim.step(1.0 / 60.0, glam::Mat4::IDENTITY, false);
        let counts: Vec<String> = (0..sys.emitters.len()).map(|i| format!("{}:{}", sys.emitters[i].name, sim.particles(i).len())).collect();
        println!("f{:>3} {}{}", f + 1, counts.join(" "), if sim.finished() { " finished" } else { "" });
    }
    Ok(())
}

fn fx(a: &[&str]) -> Result<()> {
    let mut fm = Fmcli::from_env();
    let mut path = None;
    let mut dis = false;
    let mut sim_frames = 0usize;
    let mut assets = false;
    let mut it = a.iter();
    while let Some(x) = it.next() {
        match *x {
            "--paks" => fm.paks = Some(PathBuf::from(it.next().context("--paks <dir>")?)),
            "--disasm" => dis = true,
            "--assets" => assets = true,
            "--sim" => sim_frames = it.next().context("--sim <frames>")?.parse()?,
            p => path = Some(p.trim_end_matches(".uasset").to_string()),
        }
    }
    let path = path.context("--fx <game path>")?;
    let j = import::effect_json(&fm, &path)?;
    if crate::cascade::is_cascade(&j) {
        return cascade_fx(&fm, &j, &path, assets, sim_frames);
    }
    let sys = crate::niagara::load_system(&j, &path)?;
    print!("{}", sys.summary());
    let mut bad = 0;
    let scripts = [&sys.sys_spawn, &sys.sys_update]
        .into_iter()
        .flatten()
        .map(|s| ("system".to_string(), s))
        .chain(sys.emitters.iter().flat_map(|e| [&e.spawn, &e.update].into_iter().flatten().map(move |s| (e.name.clone(), s))));
    for (who, s) in scripts {
        let ext: Vec<usize> = s.ext.iter().map(|f| f.n_in + f.n_out).collect();
        match crate::vvm::decode(&s.bytecode, &ext) {
            Ok(code) => {
                println!("decoded {who} {}: {} instructions", s.usage, code.len());
                if dis {
                    print!("{}", crate::vvm::disasm(&code));
                }
            }
            Err(e) => {
                bad += 1;
                println!("FAILED {who} {}: {e:#}", s.usage);
            }
        }
    }
    if bad > 0 {
        bail!("{bad} scripts did not decode");
    }
    if assets {
        let a = crate::fx::load_assets(&fm, &sys);
        for (m, me) in &a.meshes {
            match me {
                Some(me) => {
                    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    for v in &me.verts {
                        for k in 0..3 {
                            lo[k] = lo[k].min(v[k]);
                            hi[k] = hi[k].max(v[k]);
                        }
                    }
                    println!("mesh {m}: {} verts, bounds {lo:.0?} .. {hi:.0?}, sections {:?}", me.verts.len(), me.sections);
                }
                None => println!("mesh {m}: failed"),
            }
        }
        for (m, t) in &a.material_tex {
            println!("material {m} -> {}", t.as_deref().unwrap_or("(none)"));
        }
        for m in &a.skipped {
            println!("skipped (distortion) {m}");
        }
        for n in &a.notes {
            println!("note: {n}");
        }
    }
    if sim_frames > 0 {
        let sys = std::sync::Arc::new(sys);
        let mut sim = crate::niagara_sim::Sim::new(sys.clone(), 1)?;
        for f in 0..sim_frames {
            sim.step(1.0 / 60.0)?;
            let counts: Vec<String> = (0..sim.emitter_count())
                .map(|i| format!("{}:{}{}", sys.emitters[i].name, sim.emitters[i].particles.n, ["", "i", "c", "C", "d"].get(sim.emitters[i].state as usize).unwrap_or(&"?")))
                .collect();
            println!("f{:>3} t={:.3} {}", f + 1, sim.time, counts.join(" "));
            for i in 0..sim.emitter_count() {
                if let Some(p) = sim.particles(i).first() {
                    println!(
                        "      {} pos {:.1},{:.1},{:.1} scale {:.2},{:.2},{:.2} col {:.2},{:.2},{:.2},{:.2} age {:.2}",
                        sys.emitters[i].name, p.pos.x, p.pos.y, p.pos.z, p.scale.x, p.scale.y, p.scale.z, p.color[0], p.color[1], p.color[2], p.color[3], p.age01
                    );
                }
            }
        }
        for w in &sim.warnings {
            println!("warning: {w}");
        }
    }
    Ok(())
}

/// render 64 pixels of a material's translated shader with random inputs and dump everything a reference
/// interpreter needs to run the same pixels: probe.json (inputs, constant buffers, GPU result) and t<N>.rgba textures
fn probe_material(fm: &Fmcli, path: &str, dir: &std::path::Path) -> Result<()> {
    use serde_json::json;
    let m = crate::fxmat::load(fm, path)?;
    std::fs::create_dir_all(dir)?;
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).map_err(|e| anyhow::anyhow!("{e}"))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut seed = std::env::var("MS_PROBE_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x1234_5678u64);
    let mut rnd = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 40) as f32) / (1u64 << 24) as f32
    };
    let n = 64;
    let mut inputs = vec![[[0f32; 4]; 16]; n];
    let mut sv = Vec::new();
    for (i, regs) in inputs.iter_mut().enumerate() {
        for r in m.t.inputs.keys() {
            for c in 0..4 {
                regs[*r as usize][c] = rnd();
            }
            for (reg, mask, name, _) in &m.sig {
                if reg == r && name == "PRIMITIVE_ID" {
                    for c in 0..4 {
                        if mask >> c & 1 != 0 {
                            regs[*r as usize][c] = 0.0;
                        }
                    }
                }
            }
        }
        let w = 200.0 + 800.0 * rnd();
        regs[15] = [10.0, w, 0.0, 0.0];
        sv.push([(i % 8) as f32 + 0.5, (i / 8) as f32 + 0.5, 10.0 / w, w]);
    }
    let cam = crate::render::Camera::default();
    let vp = crate::fxmat::ViewParams { raster: cam.view_proj(1.0), size: [8.0, 8.0], time: 1.0 };
    let rows = m.t.cbs.get(&crate::fxmat::VIEW_SLOT).copied().unwrap_or(0) as usize;
    let (view, _, _) = crate::fxmat::view_buffer(&vp, rows);
    let mask = 1;
    let out = crate::render::probe(&device, &queue, &m, &inputs, &view, mask).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut cbs = serde_json::Map::new();
    for (slot, v) in &m.cbs {
        let v: Vec<u32> = match *slot {
            crate::fxmat::VIEW_SLOT => view.clone(),
            s if Some(s) == m.vf_slot => crate::fxmat::vf_buffer(v.len() / 4, mask),
            _ => v.clone(),
        };
        cbs.insert(slot.to_string(), json!(v));
    }
    let mut tex = serde_json::Map::new();
    for (reg, t) in &m.textures {
        let st = m.tex_sampler.get(reg).and_then(|s| m.samplers.get(s));
        let file = t.image.as_ref().map(|img| {
            let f = dir.join(format!("t{reg}.rgba"));
            let _ = std::fs::write(&f, &img.rgba);
            (f, img.w, img.h)
        });
        tex.insert(
            reg.to_string(),
            json!({
                "file": file.as_ref().map(|f| f.0.to_string_lossy().into_owned()),
                "w": file.as_ref().map(|f| f.1), "h": file.as_ref().map(|f| f.2),
                "srgb": t.srgb, "fill": t.fill,
                "clamp": st.map(|s| [s.clamp_u, s.clamp_v]).unwrap_or([false, false]),
                "path": t.path,
            }),
        );
    }
    let inp: serde_json::Map<String, serde_json::Value> =
        m.t.inputs.keys().map(|r| (r.to_string(), json!(inputs.iter().map(|x| x[*r as usize]).collect::<Vec<_>>()))).collect();
    let j = json!({
        "material": path, "inputs": inp, "position_reg": m.t.position_reg, "sv_position": sv,
        "cbs": cbs, "textures": tex, "gpu": out,
    });
    std::fs::write(dir.join("probe.json"), serde_json::to_string(&j)?)?;
    println!("probe: {} pixels -> {}", out.len(), dir.display());
    for o in out.iter().take(4) {
        println!("  {:?}", o);
    }
    Ok(())
}

fn load_system(fm: &Fmcli, path: &str) -> Result<(crate::niagara::System, crate::fx::FxAssets)> {
    let j = import::effect_json(fm, path)?;
    let sys = crate::niagara::load_system(&j, path)?;
    let assets = crate::fx::load_assets(fm, &sys);
    Ok((sys, assets))
}

/// --fx-set <project> <system> <kind> <ids...> = <values>
/// --fx-copy <project> <system> <montage> [<clip>]: the move plays its own copy of the system; prints the copy's path
fn fx_copy(a: &[&str]) -> Result<()> {
    let fm = Fmcli::from_env();
    let mut p = Project::open_or_new(Path::new(a[0]))?;
    let (sys, montage, clip) = (a[1], a[2], a.get(3).copied().unwrap_or(""));
    if let Some(c) = p.fx_copies.iter().find(|c| c.from == sys && c.montage == montage && c.clip == clip) {
        println!("{}", c.path);
        return Ok(());
    }
    // a Cascade system (tint only) or a Niagara one
    let json = crate::import::effect_json(&fm, sys).with_context(|| format!("{sys} doesn't load"))?;
    if !crate::cascade::is_cascade(&json) {
        load_system(&fm, sys).with_context(|| format!("{sys} doesn't load"))?;
    }
    let c = crate::fxedit::new_copy(&p.fx_copies, &p.name, sys, montage, clip).context("no same-length copy path for that system")?;
    println!("{}", c.path);
    eprintln!("{} plays it instead of {sys} (from the export on); edit it with --fx-set {} {} ...", crate::import::slug(montage), a[0], c.path);
    p.fx_copies.push(c);
    p.save()?;
    eprintln!("{} change(s)", p.change_count());
    Ok(())
}

fn fx_set(a: &[&str]) -> Result<()> {
    let eq = a.iter().position(|x| *x == "=").context("missing = before the values")?;
    let line = format!("{}	= {}", a[1..eq].join("	"), a[eq + 1..].join(" "));
    let e = crate::fxedit::FxEdit::parse(&line).context("could not read the edit (see --help)")?;
    let fm = Fmcli::from_env();
    let mut p = Project::open_or_new(Path::new(a[0]))?;
    use crate::fxedit::Target;
    // a tint covers the whole effect, Niagara or Cascade: nothing to look up
    if e.target == Target::Tint {
        if e.value.len() != 6 {
            bail!("tint = hue sat val r g b");
        }
        println!("{}", e.describe());
        crate::fxedit::set(&mut p.fx, e, &crate::fxedit::COLOR_IDENTITY);
        p.save()?;
        println!("{} change(s)", p.change_count());
        return Ok(());
    }
    // a copy's edits are checked against its source
    let (sys, assets) = load_system(&fm, crate::fxedit::source(&p.fx_copies, &e.system))?;
    // the base value, and a check the target exists
    let base: Vec<f32> = match &e.target {
        Target::Mesh { emitter, renderer, entry } => sys
            .emitters
            .iter()
            .find(|x| &x.name == emitter)
            .and_then(|x| x.renderers.get(*renderer))
            .and_then(|r| r.meshes.get(*entry))
            .map(|m| m.scale.to_vec())
            .context("no such emitter/renderer/mesh entry")?,
        Target::Color { curve } => {
            crate::fxedit::color_curves(&sys).iter().find(|c| &c.1 == curve).context("no such colour curve")?;
            crate::fxedit::COLOR_IDENTITY.to_vec()
        }
        Target::Literal { script, index } => {
            let s = crate::fxedit::scripts(&sys).into_iter().find(|s| &crate::fxedit::script_id(&sys, s) == script).context("no such script")?;
            vec![crate::fxedit::literal(s, *index).context("literal index out of range")?]
        }
        Target::Mi { mi, param } => {
            let m = assets.materials.get(mi).context("the system doesn't draw with that material")?.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
            m.params.iter().find(|p| &p.0 == param).map(|p| p.1.clone()).context("no such parameter")?
        }
        Target::Tint => unreachable!(),
    };
    if e.value.len() != base.len() {
        bail!("{} value(s) expected, base is {:?}", base.len(), base);
    }
    println!("{}  (base {:?})", e.describe(), base);
    crate::fxedit::set(&mut p.fx, e, &base);
    p.save()?;
    println!("{} change(s)", p.change_count());
    Ok(())
}

/// --fx-show <system>: the editable values
fn fx_show(path: &str) -> Result<()> {
    let fm = Fmcli::from_env();
    let (sys, assets) = load_system(&fm, path)?;
    for e in &sys.emitters {
        println!("emitter {}", e.name);
        for (ri, r) in e.renderers.iter().enumerate() {
            for (mi, m) in r.meshes.iter().enumerate() {
                println!("  mesh {} {ri} {mi} = {} {} {}   ({})", e.name, m.scale[0], m.scale[1], m.scale[2], import::slug(&m.mesh));
            }
        }
        for s in [&e.spawn, &e.update].into_iter().flatten() {
            let n = (0..s.literals.len() / 4).filter(|k| crate::fxedit::literal(s, *k).is_some_and(crate::fxedit::plausible)).count();
            println!("  literal {} ({}): {n} floats", crate::fxedit::script_id(&sys, s), s.usage);
            let uses = crate::fxedit::literal_uses(s);
            for k in 0..s.literals.len() / 4 {
                if let Some(x) = crate::fxedit::literal(s, k).filter(|x| crate::fxedit::plausible(*x)) {
                    println!("    #{k:<3} = {x:<12}  {}", crate::fxedit::literal_label(uses.get(&k)));
                }
            }
        }
    }
    for (_, name, lut) in crate::fxedit::color_curves(&sys) {
        println!("color {name}: {} samples, first {:?}", lut.len() / 4, &lut[..4.min(lut.len())]);
    }
    for (mp, m) in &assets.materials {
        if let Ok(m) = m {
            for (n, v) in &m.params {
                println!("mi {mp} {n} = {:?}", v);
            }
        }
    }
    Ok(())
}

fn base(proj: &str, which: &str) -> Result<()> {
    let mut p = Project::open_or_new(Path::new(proj))?;
    p.vanilla = which == "vanilla";
    p.save()?;
    println!("{}: base {which}", p.name);
    if !p.edits.is_empty() {
        println!("note: the project's {} edits keep the old values they were made against; export stops on any that no longer match", p.edits.len());
    }
    Ok(())
}

/// the move's Lua as the game runs it (the fighter's own, a mod's, or a Deluxe clone's base's), copied into the
/// project under the fighter's own path. Returns the project file and whether it was copied now.
fn lua_copy(proj: &str, pl: &str, attack: &str) -> Result<(PathBuf, bool)> {
    let p = Project::open_or_new(Path::new(proj))?;
    let rel = |who: &str| format!("{}/Script/Character/Player/{who}/Battle/Action/Attack/ActionAttack{attack}.lua", import::C);
    let dst = p.lua_dir().join(rel(pl));
    if dst.is_file() {
        return Ok((dst, false));
    }
    let (_, f) = fighter(pl, Some(&p))?;
    let whos: Vec<&str> = std::iter::once(pl).chain(f.clone_base.as_deref()).collect();
    let src = f
        .script_roots
        .iter()
        .flat_map(|r| whos.iter().map(move |w| r.join(rel(w))))
        .find(|c| c.is_file())
        .with_context(|| format!("no ActionAttack{attack}.lua for {pl}; --list {pl} shows the moves"))?;
    std::fs::create_dir_all(dst.parent().unwrap())?;
    std::fs::copy(&src, &dst)?;
    Ok((dst, true))
}

fn lua_step(proj: &str, pl: &str, attack: &str, kind: &str, rest: &[&str]) -> Result<()> {
    let kind = match kind.to_ascii_lowercase().as_str() {
        "ground" => "Ground",
        "air" => "Air",
        k => bail!("{k}: ground or air"),
    };
    let (mut row, mut anim) = (None, None);
    let mut it = rest.iter();
    while let Some(&k) = it.next() {
        let v = it.next().copied().with_context(|| format!("{k} needs a value"))?;
        match k {
            "--row" => row = Some(v.parse::<u32>()?),
            "--anim" => anim = Some(v),
            _ => bail!("unknown --lua-step option {k}"),
        }
    }
    let (f, _) = lua_copy(proj, pl, attack)?;
    let raw = std::fs::read(&f)?;
    let text = String::from_utf8(raw).context("the Lua isn't UTF-8")?;
    let (out, report) = project::lua_new_step(&text, attack, kind, row, anim)?;
    std::fs::write(&f, out)?;
    println!("{report}");
    println!("in {}", f.display());
    Ok(())
}

/// /Game/.../Animation/AM_x + "at050_Foo" -> /Game/.../Animation/at/at050_Foo (the game keeps clips in a folder named
/// after their two-letter prefix)
fn clip_path(from: &str, clip: &str) -> String {
    if clip.starts_with("/Game/") {
        return clip.to_string();
    }
    let dir = from.rsplit_once('/').map(|d| d.0).unwrap_or("/Game");
    format!("{dir}/{}/{clip}", clip.get(..2).unwrap_or(""))
}

fn new_montage(proj: &str, name: &str, from: &str, rest: &[&str]) -> Result<()> {
    if !from.starts_with("/Game/") {
        bail!("{from}: give the montage to copy as a /Game/... path (--list shows them)");
    }
    let dir = from.rsplit_once('/').map(|d| d.0).unwrap_or("/Game");
    let path = if name.starts_with("/Game/") { name.to_string() } else { format!("{dir}/{name}") };
    let (mut clip, mut len) = (String::new(), None);
    let mut it = rest.iter();
    while let Some(&k) = it.next() {
        match k {
            "--len" => len = Some(it.next().with_context(|| "--len needs seconds")?.parse::<f64>()?),
            "-" => {}
            c if clip.is_empty() => clip = clip_path(from, c),
            k => bail!("unknown --new-montage option {k}"),
        }
    }
    let p = Project::open_or_new(Path::new(proj))?;
    let op = crate::zen::MontageOp::New { path: path.clone(), from: from.into(), clip: clip.clone(), len };
    p.put_montage_op(op)?;
    println!("montages.txt: new {path} (copy of {from}{})", if clip.is_empty() { String::new() } else { format!(", playing {clip}") });
    println!("point an anim table key at it with --anim-row; it is written on --export");
    Ok(())
}

fn anim_row(proj: &str, table: &str, key: &str, montage: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let montage = if montage.starts_with("/Game/") {
        montage.to_string()
    } else {
        p.montage_ops()
            .into_iter()
            .find_map(|o| match o {
                crate::zen::MontageOp::New { path, .. } if path.rsplit('/').next() == Some(montage) => Some(path),
                _ => None,
            })
            .with_context(|| format!("{montage}: not a new montage of this project; give a /Game/... path"))?
    };
    println!("montages.txt: {}", crate::animrow::set_row(&p, table, key, &montage)?);
    Ok(())
}

/// `--donor <clip>` / `--noroot` after a clip command's fixed arguments
fn clip_opts(path: &str, file: &str, rest: &[&str]) -> Result<crate::animseq::ClipOp> {
    if !path.starts_with("/Game/") {
        bail!("{path}: give the new clip as a /Game/... package path");
    }
    let mut op = crate::animseq::ClipOp { path: path.into(), file: file.into(), donor: String::new(), root_motion: true };
    let mut it = rest.iter();
    while let Some(&k) = it.next() {
        match k {
            "--donor" => op.donor = it.next().context("--donor needs a /Game clip path")?.to_string(),
            "--noroot" => op.root_motion = false,
            k => bail!("unknown option {k}"),
        }
    }
    Ok(op)
}

/// --clip: the file goes into <project>/clips/ and montages.txt gets its `clip` line (checked by reading it now)
fn clip_add(proj: &str, path: &str, file: &str, rest: &[&str]) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let short = path.rsplit('/').next().unwrap_or(path);
    let rel = format!("clips/{short}.ueanim");
    let mut op = clip_opts(path, &rel, rest)?;
    std::fs::create_dir_all(p.dir.join("clips"))?;
    let dst = p.dir.join(&rel);
    if std::fs::canonicalize(file).ok() != std::fs::canonicalize(&dst).ok() {
        std::fs::copy(file, &dst).with_context(|| format!("copy {file}"))?;
    }
    let fm = Fmcli::from_env();
    let (clip, notes) = crate::animseq::load(&p.dir, &op, &crate::animseq::skeleton(&fm)?)?;
    for n in notes {
        println!("{short}: {n}");
    }
    op.file = rel;
    p.put_montage_op(crate::zen::MontageOp::Clip(op.clone()))?;
    println!("montages.txt: clip {path} ({} tracks, {} frames, {:.4} s, root motion {})", clip.bones.len(), clip.frames, clip.seconds(), if op.root_motion { "on" } else { "off" });
    println!("play it with --new-montage <project> <name> <from montage> {path}; it is cooked on --export");
    Ok(())
}

/// --clip-reimport
fn clip_reimport(proj: &str, clip: &str) -> Result<()> {
    let p = Project::open_or_new(Path::new(proj))?;
    let op = crate::zen::clip_ops(&p.montage_ops())
        .into_iter()
        .find(|c| c.path == clip || c.path.rsplit('/').next() == Some(clip))
        .with_context(|| format!("{clip}: not a clip of this project (montages.txt `clip`)"))?;
    println!("re-imported {}", crate::clipui::reimport(&p, &Fmcli::from_env(), &op)?);
    Ok(())
}

/// --anim-write: one clip as legacy files, outside any project
fn anim_write(file: &str, path: &str, out: &str, rest: &[&str]) -> Result<()> {
    let op = clip_opts(path, file, rest)?;
    let fm = Fmcli::from_env();
    let z = crate::zen::ZenTools::find(&fm.exe, crate::project::tools_dir().as_deref())?;
    let work = Path::new(out).join(".work");
    std::fs::create_dir_all(&work)?;
    let w = crate::animseq::write(Path::new("."), std::slice::from_ref(&op), &fm, &z, &fm.cache, &[], &work, Path::new(out), &|l| eprintln!("{l}"))?;
    let _ = std::fs::remove_dir_all(&work);
    print!("{}", w[0].report);
    println!("wrote {}", Path::new(out).join(crate::zen::rel(path)?.1).display());
    Ok(())
}

/// --sound: where a SoundName's cue is and its WAVs (the sheet is exported into the cache once); --play plays the first
fn sound(cue: &str, play: bool) -> Result<()> {
    let fm = Fmcli::from_env();
    let cues = crate::sound::cues_now(&fm)?;
    let sheet = cues.get(cue).with_context(|| format!("{cue}: no such cue in the game's Sound folder ({} cues)", cues.len()))?;
    println!("{cue}: sheet {sheet}");
    let w = crate::sound::wavs(&fm, sheet, cue)?;
    for p in &w {
        println!("  {}", p.display());
    }
    if play {
        let p = crate::sound::play_file(&w[0]).map_err(anyhow::Error::msg)?;
        println!("playing with {p}");
        crate::sound::wait();
    }
    Ok(())
}

/// --aura <project> <PlNNN> [--from <PlMMM>] [--hue <deg>] [--gain <x>] [--set <field> <v>...] [--clear]
fn aura(a: &[&str]) -> Result<()> {
    use crate::aura::AuraEdit;
    let mut p = Project::open_or_new(Path::new(a[0]))?;
    let pl = a[1];
    if a[2..].contains(&"--clear") {
        p.aura.retain(|e| e.pl != pl);
        return p.save();
    }
    let mut e = p.aura.iter().find(|e| e.pl == pl).cloned().unwrap_or_else(|| AuraEdit::new(pl, pl));
    let mut i = 2;
    while i < a.len() {
        let v = |k: usize| a.get(k).copied().with_context(|| format!("{} needs a value", a[i]));
        match a[i] {
            "--from" => {
                e.from = v(i + 1)?.to_string();
                i += 2;
            }
            "--hue" => {
                e.hue = v(i + 1)?.parse().context("--hue: degrees")?;
                i += 2;
            }
            "--gain" => {
                e.gain = v(i + 1)?.parse().context("--gain: a factor")?;
                i += 2;
            }
            "--set" => {
                let field = v(i + 1)?.to_string();
                let mut vals = Vec::new();
                i += 2;
                while i < a.len() && !a[i].starts_with("--") {
                    vals.push(a[i].parse::<f32>().with_context(|| format!("--set {field}: {} is not a number", a[i]))?);
                    i += 1;
                }
                e.sets.retain(|s| s.0 != field);
                e.sets.push((field, vals));
            }
            x => bail!("unknown option {x}"),
        }
    }
    p.aura.retain(|x| x.pl != pl);
    p.aura.push(e);
    // checked against the template now, so a wrong field is found here and not at export
    let fm = Fmcli::from_env();
    let (z, cs, _) = project::zen_inputs(&p, &fm, &log)?;
    let work = std::env::temp_dir().join("ms-aura-check");
    std::fs::create_dir_all(&work)?;
    let r = crate::aura::build(&z, &fm.cache, &cs, &work, p.aura.last().unwrap());
    let _ = std::fs::remove_dir_all(&work);
    let (_, changes) = r?;
    p.save()?;
    println!("aura {pl}: {} value(s) changed (export writes the table)", changes.len());
    Ok(())
}

/// --aura-show <PlNNN>: every colour and glow of the character's table
fn aura_show(pl: &str) -> Result<()> {
    let fm = Fmcli::from_env();
    let p = Project::open_or_new(Path::new(""))?;
    let (z, cs, _) = project::zen_inputs(&p, &fm, &log)?;
    let work = std::env::temp_dir().join("ms-aura-show");
    std::fs::create_dir_all(&work)?;
    let r = crate::aura::build(&z, &fm.cache, &cs, &work, &crate::aura::AuraEdit::new(pl, pl));
    let _ = std::fs::remove_dir_all(&work);
    let (mut j, _) = r?;
    for (path, v) in crate::aura::fields(&mut j) {
        println!("{path}\t{}", v.iter().map(|x| format!("{x:.4}")).collect::<Vec<_>>().join(" "));
    }
    Ok(())
}

/// --cam <game path>: a camera asset's lens settings and animated properties
fn cam(path: &str) -> Result<()> {
    let fm = Fmcli::from_env();
    let path = if path.starts_with("/Game/") { path.to_string() } else { format!("/Game/Sequencer/Player/{}/{path}", path.split('_').next().unwrap_or("")) };
    let j: Value = serde_json::from_str(&std::fs::read_to_string(import::effect_json(&fm, &path)?)?)?;
    print!("{path}\n{}", crate::camview::summary(&j));
    Ok(())
}

/// --rig-check <model | clip | folder> --owner <PlNNN|0> [--registry <file>] [--pl <PlNN>]
fn rig_check(a: &[&str]) -> Result<()> {
    use crate::bonecheck as bc;
    let opt = |k: &str| a.iter().position(|x| *x == k).and_then(|i| a.get(i + 1)).copied();
    let owner: u32 = opt("--owner").map(|o| o.trim_start_matches("Pl").parse()).transpose().context("--owner: a number or PlNNN")?.context("--owner <PlNNN|0>: whose bones these are (0 = shared)")?;
    let fm = Fmcli::from_env();
    let reg_path = match opt("--registry") {
        Some(p) => PathBuf::from(p),
        None => crate::clonereg::deluxe_file(&fm, "deluxe_skeleton.txt").context("no deluxe_skeleton.txt beside the layer or the game's Paks; give --registry")?,
    };
    let reg = bc::parse_registry(&std::fs::read_to_string(&reg_path)?);
    // the game's Pl00 skeleton: the first vanilla_count bones are vanilla
    let sk_path = "/Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Skeleton";
    let d = fm.cache.join("skeleton");
    let sig = fm.mount_sig();
    let names_file = d.join("bones.txt");
    let skeleton: Vec<String> = match std::fs::read_to_string(&names_file).ok().filter(|t| t.lines().next() == Some(sig.as_str())) {
        Some(t) => t.lines().skip(1).map(String::from).collect(),
        None => {
            std::fs::create_dir_all(&d)?;
            let tmp = d.join("json");
            let _ = std::fs::remove_dir_all(&tmp);
            fm.run_pub(&["json", &format!("{}.uasset", import::game_to_pak(sk_path)), "-o", &tmp.to_string_lossy()])?;
            let f = import::find_files(&tmp, ".json").next().context("no skeleton json")?;
            let names = bc::skeleton_names(&std::fs::read_to_string(&f)?).context("no FinalRefBoneInfo in the skeleton asset")?;
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::write(&names_file, format!("{sig}\n{}\n", names.join("\n")))?;
            names
        }
    };
    let vanilla = bc::vanilla_of(&skeleton, &reg).map_err(anyhow::Error::msg)?;
    let mut out = format!("registry {} (v{}): {} rows, vanilla_count {}, the game's skeleton has {} bones\n", reg_path.display(), reg.version, reg.rows.len(), reg.vanilla_count, skeleton.len());
    let mut errors = 0;
    for l in bc::lint(&reg, &vanilla) {
        out.push_str(&format!("registry lint: {l}\n"));
        errors += 1;
    }
    // the port: a model's bones, plus the bones its sockets and clips use
    let target = a.iter().find(|x| !x.starts_with("--") && opt("--owner") != Some(**x) && opt("--registry") != Some(**x) && opt("--pl") != Some(**x)).context("give a .uemodel, a .ueanim or a folder")?;
    let files: Vec<PathBuf> = if Path::new(target).is_dir() { import::find_files(Path::new(target), "").filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("uemodel" | "ueanim"))).collect() } else { vec![PathBuf::from(target)] };
    let mut port: Vec<bc::PortBone> = Vec::new();
    let (mut used, mut keyed): (bc::Uses, Vec<(String, String)>) = (Vec::new(), Vec::new());
    for f in &files {
        let nm = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match f.extension().and_then(|e| e.to_str()) {
            Some("uemodel") => {
                let m = crate::ueformat::read_model(f)?;
                port.extend(m.bones.iter().map(|b| bc::PortBone { name: b.name.clone(), parent: (b.parent >= 0).then_some(b.parent as usize), pos: b.pos, rot: b.rot, scale: b.scale }));
                used.extend(m.sockets.iter().map(|s| (s.bone.clone(), format!("socket {} of {nm}", s.name))));
            }
            _ => {
                let an = crate::ueformat::read_anim(f)?;
                keyed.extend(an.tracks.iter().map(|t| (t.name.clone(), nm.clone())));
            }
        }
    }
    if port.is_empty() {
        // clips only: the bones they key stand in for the rig
        let names: BTreeSet<String> = keyed.iter().map(|k| k.0.clone()).collect();
        port = names.into_iter().map(|n| bc::PortBone { name: n, parent: None, pos: glam::Vec3::ZERO, rot: glam::Quat::IDENTITY, scale: glam::Vec3::ONE }).collect();
    }
    if let Some(pl) = opt("--pl") {
        used.extend(scan_bone_uses(&fm.dir(pl)));
    }
    let r = bc::check(&reg, &vanilla, &port, owner, &used, &keyed);
    for l in &r.lines {
        out.push_str(&format!("{l}\n"));
    }
    if !r.requests.is_empty() {
        out.push_str("\nrows to request (name, parent, owner, rest pose; send to the registry owner, who assigns the final names):\n");
        for q in &r.requests {
            out.push_str(&format!("{q}\n"));
        }
    }
    errors += r.errors;
    out.push_str(&format!("\n{errors} error(s), {} warning(s)\n", r.warnings));
    print!("{out}");
    if errors > 0 {
        bail!("{errors} error(s)");
    }
    Ok(())
}

/// bones a fighter's cached DB and montage json name as a socket, bone or attach point: (bone, file)
fn scan_bone_uses(dir: &Path) -> crate::bonecheck::Uses {
    fn walk(v: &Value, file: &str, out: &mut crate::bonecheck::Uses) {
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    if matches!(k.as_str(), "SocketName" | "Socket" | "BoneName" | "AttachBone" | "AttachSocket") {
                        if let Some(s) = x.as_str().filter(|s| !s.is_empty() && *s != "None") {
                            out.push((s.to_string(), format!("{k} in {file}")));
                        }
                    }
                    walk(x, file, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, file, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for f in import::find_files(dir, ".json") {
        if let Some(v) = std::fs::read_to_string(&f).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
            walk(&v, &f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), &mut out);
        }
    }
    out.sort();
    out.dedup();
    out
}
/// --cam-set <project> <asset> <prop> scale <x> | key <i> <v> | set <v>
fn cam_set(a: &[&str]) -> Result<()> {
    let path = if a[1].starts_with("/Game/") { a[1].to_string() } else { format!("/Game/Sequencer/Player/{}/{}", a[1].split('_').next().unwrap_or(""), a[1]) };
    let line = format!("cam {path} {}", a[2..].join(" "));
    let e = crate::camedit::parse_all(&line).pop().context("could not read the edit (scale <x> | key <i> <v> | set <v>)")?;
    let mut p = Project::open_or_new(Path::new(a[0]))?;
    // checked now: the asset is read and the bytes patched in memory
    let fm = Fmcli::from_env();
    let (z, cs, _) = project::zen_inputs(&p, &fm, &log)?;
    let work = std::env::temp_dir().join("ms-cam-check");
    std::fs::create_dir_all(&work)?;
    let r = (|| -> Result<String> {
        let legacy = crate::zen::legacy(&z, &fm.cache, &cs, &e.asset)?;
        let j = crate::zen::tojson(&z, &legacy, &work.join("cam.json"))?;
        let orig = std::fs::read(legacy.with_extension("uexp"))?;
        let mut ux = orig.clone();
        crate::camedit::patch(&j, std::fs::metadata(&legacy)?.len() as usize, &orig, &mut ux, &e)
    })();
    let _ = std::fs::remove_dir_all(&work);
    let msg = r?;
    p.cam.retain(|c| !(c.asset == e.asset && c.prop == e.prop && std::mem::discriminant(&c.op) == std::mem::discriminant(&e.op) && !matches!(e.op, crate::camedit::Op::Key(..))));
    p.cam.retain(|c| !(c.asset == e.asset && c.prop == e.prop && matches!((&c.op, &e.op), (crate::camedit::Op::Key(i, _), crate::camedit::Op::Key(j, _)) if i == j)));
    p.cam.push(e);
    p.save()?;
    println!("{msg}");
    Ok(())
}
