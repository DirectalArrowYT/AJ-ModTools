#!/usr/bin/env bash
# Run the UE 5.4 editor headless: an editor Python script, or a cook.
#
#   ue_run.sh [options] python SCRIPT.py [-- extra editor args]
#   ue_run.sh [options] cook DIR... [-- extra editor args]
#
# Options (or the env var in brackets):
#   -e PATH      UnrealEditor-Cmd (or UnrealEditor-Cmd.exe)              [UE_EDITOR]   required
#   -p PATH      the .uproject                                             [UE_PROJECT]  required
#   -E KEY=VAL   set an env var for the editor (repeat it)
#   -l FILE      write the editor's output here (default: ./ue_<mode>.log)
#   -t SECONDS   kill the editor after this long (uses `timeout`)          [UE_TIMEOUT]
#   -m SIZE      memory cap, e.g. 10G (Linux, uses `systemd-run --user`)    [UE_MEMORY_MAX]
#   -n           run at low CPU priority (nice -n 19)
#   -P PLATFORM  cook target platform (default Linux on Linux, Windows elsewhere) [UE_COOK_PLATFORM]
#   -i           cook: -iterate (only re-cook what changed)
#   -o DIR       cook: -OutputDir (default: <project>/Saved/Cooked/<platform>)
#
# Cook DIRs are folders under the project's Content. Write them as /Game/Character/Player/Pl01/Model/Pl01_300
# or Character/Player/Pl01/Model/Pl01_300. Only those folders (and what they reference) get cooked.
#
# Exit code is the editor's. The script prints the error count it finds in the log.
set -uo pipefail

die() { echo "ue_run: $*" >&2; exit 2; }
usage() { sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }

EDITOR=${UE_EDITOR:-}; PROJECT=${UE_PROJECT:-}; LOG=""; TMO=${UE_TIMEOUT:-}; MEM=${UE_MEMORY_MAX:-}
NICE=0; ITER=0; OUTDIR=""; ENVS=()
case "$(uname -s)" in Linux) PLAT=${UE_COOK_PLATFORM:-Linux} ;; *) PLAT=${UE_COOK_PLATFORM:-Windows} ;; esac

while getopts "e:p:E:l:t:m:nP:io:h" o; do
  case $o in
    e) EDITOR=$OPTARG ;; p) PROJECT=$OPTARG ;; E) ENVS+=("$OPTARG") ;; l) LOG=$OPTARG ;;
    t) TMO=$OPTARG ;; m) MEM=$OPTARG ;; n) NICE=1 ;; P) PLAT=$OPTARG ;; i) ITER=1 ;; o) OUTDIR=$OPTARG ;;
    *) usage ;;
  esac
done
shift $((OPTIND - 1))
(($#)) || usage
MODE=$1; shift

[[ -n $EDITOR && -x $EDITOR ]] || die "editor not found or not executable: '${EDITOR}' (use -e or UE_EDITOR)"
[[ -n $PROJECT && -f $PROJECT ]] || die "project not found: '${PROJECT}' (use -p or UE_PROJECT)"
PROJECT=$(cd "$(dirname "$PROJECT")" && pwd)/$(basename "$PROJECT")
CONTENT=$(dirname "$PROJECT")/Content
for kv in "${ENVS[@]}"; do [[ $kv == *=* ]] || die "-E wants KEY=VALUE, got '$kv'"; done

ARGS=()
case $MODE in
  python)
    (($#)) || die "python: give the script path"
    SCRIPT=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); shift
    [[ -f $SCRIPT ]] || die "script not found: $SCRIPT"
    ARGS=(-run=pythonscript "-script=$SCRIPT")
    ;;
  cook)
    ARGS=(-run=cook "-targetplatform=$PLAT")
    n=0
    while (($#)) && [[ $1 != -- ]]; do
      d=${1#/Game/}; d=${d#/}; d=${d%/}
      [[ -d $CONTENT/$d ]] || echo "ue_run: warning: no such folder in the project: $CONTENT/$d" >&2
      ARGS+=("-cookdir=$CONTENT/$d"); n=$((n + 1)); shift
    done
    ((n)) || die "cook: give at least one Content folder"
    ((ITER)) && ARGS+=(-iterate)
    [[ -n $OUTDIR ]] && ARGS+=("-OutputDir=$OUTDIR")
    ;;
  *) usage ;;
esac
[[ ${1:-} == -- ]] && shift
ARGS+=(-unattended -nullrhi -nosplash -stdout "$@")
LOG=${LOG:-$PWD/ue_$MODE.log}

# wrappers, innermost last: timeout -> memory cap -> nice -> env -> editor
RUN=()
[[ -n $TMO ]] && RUN+=(timeout --kill-after=60 "$TMO")
if [[ -n $MEM ]]; then
  command -v systemd-run >/dev/null || die "-m needs systemd-run (Linux with a user systemd session)"
  RUN+=(systemd-run --user --scope -q -p "MemoryMax=$MEM" -p MemorySwapMax=0)
fi
((NICE)) && RUN+=(nice -n 19)
RUN+=(env "${ENVS[@]}" "$EDITOR" "$PROJECT" "${ARGS[@]}")

echo "ue_run: $MODE -> $LOG"
"${RUN[@]}" > "$LOG" 2>&1
rc=$?
case $rc in
  124) echo "ue_run: timed out after ${TMO}s" ;;
  137) echo "ue_run: killed (memory cap or timeout)" ;;
esac
errs=$(grep -c -E '(^|[^A-Za-z])Error:' "$LOG" || true)
echo "ue_run: exit $rc, $errs 'Error:' lines in the log"
((errs)) && grep -m 5 -E '(^|[^A-Za-z])Error:' "$LOG"
exit $rc
