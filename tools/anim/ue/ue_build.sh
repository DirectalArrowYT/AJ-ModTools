#!/bin/bash
# Import .ueanim clips into a UE 5.4 project and cook them for AJ.
#
#   ue_build.sh import MANIFEST.json
#   ue_build.sh cook   /Game/Dir [/Game/Dir ...]
#
# Environment:
#   UE_EDITOR_CMD  path to UnrealEditor-Cmd (Linux) or UnrealEditor-Cmd.exe (Windows, from Git Bash)
#   UE_PROJECT     path to your .uproject (with the UEFormat plugin and a stand-in SK_pl00_001_Skeleton)
#   UEF_SKELETON   skeleton asset path (default: AJ's shared fighter skeleton)
#   UE_PLATFORM    cook platform (default: Windows)
# Logs go next to the .uproject: import_anims.log, editor_import.log, cook.log.
set -u
here=$(cd "$(dirname "$0")" && pwd)
: "${UE_EDITOR_CMD:?set UE_EDITOR_CMD to UnrealEditor-Cmd}"
: "${UE_PROJECT:?set UE_PROJECT to your .uproject}"
export UEF_SKELETON=${UEF_SKELETON:-/Game/Character/Player/Pl00/Model/Pl00_001/Mesh/SK_pl00_001_Skeleton}
proj=$(dirname "$UE_PROJECT")
cmd=${1:-}; shift || true
case "$cmd" in
  import)
    [ $# -eq 1 ] || { echo "usage: $0 import MANIFEST.json"; exit 1; }
    export AJ_ANIM_MANIFEST=$(realpath "$1") AJ_ANIM_LOG="$proj/import_anims.log"
    rm -f "$AJ_ANIM_LOG"
    "$UE_EDITOR_CMD" "$UE_PROJECT" -run=pythonscript -script="$here/import_anims.py" \
      -unattended -nullrhi -nosplash > "$proj/editor_import.log" 2>&1
    echo "editor exit $?"
    cat "$AJ_ANIM_LOG" 2>/dev/null || { echo "no import log; see $proj/editor_import.log"; exit 1; }
    grep -q '^FAIL' "$AJ_ANIM_LOG" && exit 1; exit 0 ;;
  cook)
    [ $# -ge 1 ] || { echo "usage: $0 cook /Game/Dir [...]"; exit 1; }
    args=()
    for d in "$@"; do args+=("-cookdir=$proj/Content/${d#/Game/}"); done
    "$UE_EDITOR_CMD" "$UE_PROJECT" -run=cook -targetplatform="${UE_PLATFORM:-Windows}" "${args[@]}" \
      -iterate -unattended -nosplash -stdout > "$proj/cook.log" 2>&1
    echo "cook exit $?"
    grep -E "Success - [0-9]+ error|Failure" "$proj/cook.log" | tail -2
    echo "cooked files: $proj/Saved/Cooked/${UE_PLATFORM:-Windows}/$(basename "$UE_PROJECT" .uproject)/Content" ;;
  *) sed -n 2,14p "$0"; exit 1 ;;
esac
