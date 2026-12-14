#!/usr/bin/env bash
# Copy your own cooked folders out of the cook output and pack them into one IoStore container with retoc.
#
#   pack_cooked.sh -c COOKED -o OUT.utoc [-r RETOC] [-s ANY.sig] [-w WORKDIR] DIR...
#
#   -c COOKED   cook output for one platform, e.g. <project>/Saved/Cooked/Linux (holds HeroGame/Content/...)
#   -o OUT      the container to write, e.g. out/zzz_MyMod_P.utoc (.ucas and .pak are written next to it)
#   -r RETOC    retoc binary (default: retoc on PATH)               [RETOC]
#   -s SIG      copy this .sig next to the output as <name>.sig (any AJ .sig works with a sig bypass)
#   -w WORKDIR  staging folder (default: a temp folder next to OUT, deleted after)
#   DIR         folders to pack, as /Game/... or relative to Content. Repeat. Pack only folders you made.
#
# Stand-ins (parents, skeletons, physics assets, anim BPs) live in other folders, so they stay out.
# The container is written once from the cook. Don't convert it back and forth (see research/packing.md).
set -euo pipefail

die() { echo "pack_cooked: $*" >&2; exit 2; }
COOKED=""; OUT=""; RETOC=${RETOC:-retoc}; SIG=""; WORK=""
while getopts "c:o:r:s:w:h" o; do
  case $o in
    c) COOKED=$OPTARG ;; o) OUT=$OPTARG ;; r) RETOC=$OPTARG ;; s) SIG=$OPTARG ;; w) WORK=$OPTARG ;;
    *) sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
  esac
done
shift $((OPTIND - 1))
[[ -n $COOKED && -d $COOKED/HeroGame/Content ]] || die "-c must point at a folder with HeroGame/Content (got '$COOKED')"
[[ -n $OUT && $OUT == *.utoc ]] || die "-o must end in .utoc"
[[ $(basename "$OUT" .utoc) == *_P ]] || echo "pack_cooked: warning: name does not end in _P; it may not load over the game" >&2
command -v "$RETOC" >/dev/null || die "retoc not found: $RETOC"
(($#)) || die "give at least one folder to pack"

mkdir -p "$(dirname "$OUT")"
TMP=""
if [[ -z $WORK ]]; then TMP=$(mktemp -d "$(dirname "$OUT")/.pack_cooked.XXXXXX"); WORK=$TMP; trap 'rm -rf "$TMP"' EXIT; fi
STAGE=$WORK/legacy
rm -rf "$STAGE"; mkdir -p "$STAGE/HeroGame/Content"

for d in "$@"; do
  d=${d#/Game/}; d=${d#/}; d=${d%/}
  src=$COOKED/HeroGame/Content/$d
  [[ -d $src ]] || die "not in the cook output: $src (was it cooked?)"
  mkdir -p "$STAGE/HeroGame/Content/$d"
  cp -a "$src/." "$STAGE/HeroGame/Content/$d/"
  echo "pack_cooked: $d ($(find "$src" -type f | wc -l) files)"
done
# sidecar JSON from tools must not go into the container
find "$STAGE" -name '*.json' -delete
# the shared skeleton ships only in zzz_DeluxeSkeleton_9_P, built from the bone registry (DeluxeEdition/skeleton);
# a cooked stand-in copy would override the game's skeleton for every character
skel=$(find "$STAGE" -iname 'SK_pl00_001_Skeleton.*' | head -1)
[[ -z $skel ]] || die "refusing to pack the shared skeleton (${skel#$STAGE/}): new bones go through the bone registry"

"$RETOC" to-zen --version UE5_4 "$STAGE" "$OUT"
if [[ -n $SIG ]]; then cp "$SIG" "${OUT%.utoc}.sig"; fi
ls -la "${OUT%.utoc}".*
