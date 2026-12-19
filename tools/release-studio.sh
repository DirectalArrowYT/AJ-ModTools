#!/usr/bin/env bash
# Build Moveset Studio's release exe(s) and publish them as a GitHub release.
#
#   tools/release-studio.sh --dry-run                  build + package + checks, upload nothing
#   tools/release-studio.sh [--tag v0.1.0] [--commit <sha>] [--repo owner/name] [--no-windows] [--no-uatool] [--dry-run]
#
# What it packages
#   - Linux x86_64: moveset-studio-<tag>-linux-x86_64.tar.gz  (the exe, README.txt, licenses/)
#   - Windows x86_64: moveset-studio-<tag>-windows-x86_64.zip (cross-built with x86_64-pc-windows-gnu + mingw-w64,
#     skipped with a note when that toolchain is missing; --no-windows skips it)
#   - SHA256SUMS
#   Each exe carries uatool built in (tools/moveset-studio/uatool on UAssetAPI: a self-contained single file with
#   the .NET runtime inside, so no .NET install is needed; app/build.rs embeds it via MS_EMBED_UATOOL, and Studio
#   unpacks it to its cache on first use, src/embedded.rs). licenses/ holds the notices of what that bundles:
#   UAssetAPI (MIT, with its NOTICE.md), Newtonsoft.Json (MIT), ZstdSharp (MIT), the .NET runtime (MIT, with its
#   THIRD-PARTY-NOTICES). Needs the .NET 10 SDK and the network (UAssetAPI at build.sh's UA_REV, cloned once into
#   the work folder; runtime packs from NuGet). Without dotnet a real run refuses; --no-uatool builds without it.
#   It builds from `git archive <commit>` of tools/moveset-studio, so what ships is exactly that commit.
#   fmcli, retoc and the Oodle library are NOT packaged: Setup downloads them from their own releases
#   (tools/moveset-studio/app/setup-sources.txt).
#
# What it refuses (a real run: every one is fatal; --dry-run prints each as "WOULD REFUSE" and goes on)
#   - the commit's history (every commit message and patch in its ancestry) mentions a private clone id 
#     or a visitor name (the words file): it is not the public squashed history. Box main's history is not.
#   - a remote called `github` exists and the commit is not reachable from its main
#   - the packaged files contain game files (pak/utoc/ucas/uasset/uexp/font/sig/arc) or any of those names/ids
#   - the tag exists on the repo already, gh is missing or not logged in
# It never reads or writes credentials: publishing calls `gh` as the user's already-authenticated tool.
set -u

repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$repo_root" || exit 1

tag="" commit="" repo="DirectalArrowYT/AJ-ModTools" dry=0 win=1 ua=1
while [ $# -gt 0 ]; do
  case "$1" in
    --tag) tag=$2; shift 2 ;;
    --commit) commit=$2; shift 2 ;;
    --repo) repo=$2; shift 2 ;;
    --dry-run) dry=1; shift ;;
    --no-windows) win=0; shift ;;
    --no-uatool) ua=0; shift ;;
    -h|--help) sed -n '2,28p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

ver=$(sed -n 's/^version *= *"\(.*\)"/\1/p' tools/moveset-studio/app/Cargo.toml | head -1)
[ -n "$tag" ] || tag="v$ver"
commit=$(git rev-parse --verify "${commit:-HEAD}^{commit}") || { echo "no such commit" >&2; exit 2; }
short=$(git rev-parse --short "$commit")

# private words (one extended regex per line): the clone ids and visitor names that must not ship. They live
# outside the repo on purpose, in $AJ_PRIVATE_WORDS or ~/.config/ajmodtools/private-words.txt; without that file
# the script cannot run its checks and refuses.
words_file=${AJ_PRIVATE_WORDS:-$HOME/.config/ajmodtools/private-words.txt}
[ -s "$words_file" ] || { echo "no private-words file ($words_file): create it, one regex per line" >&2; exit 2; }
private=$(paste -sd'|' "$words_file")

problems=()
refuse() { problems+=("$1"); echo "REFUSE: $1" >&2; }

echo "release: $tag from $short for $repo$([ $dry = 1 ] && echo ' (dry run)')"

# 1. the commit's history is the public one
if git log -p "$commit" 2>/dev/null | grep -qiE "$private"; then
  refuse "history of $short mentions private clone ids or names: not the public squashed history"
fi
if git remote | grep -qx github; then
  if ! git merge-base --is-ancestor "$commit" github/main 2>/dev/null; then
    refuse "$short is not reachable from github/main"
  fi
fi

# 2. a clean source tree for what is built (git archive builds the commit, so only warn)
if [ -n "$(git status --short tools/moveset-studio)" ]; then
  echo "note: tools/moveset-studio has uncommitted changes; they are NOT in the build (it uses $short)" >&2
fi

work=${RELEASE_TMP:-/mnt/OneForAll/tmp/studio-release}
src=$work/src dist=$work/dist
rm -rf "$src" "$dist"; mkdir -p "$src" "$dist" || exit 1
git archive "$commit" tools/moveset-studio | tar -x -C "$src" || exit 1
app=$src/tools/moveset-studio/app
export CARGO_TARGET_DIR=$work/target   # kept between runs so a second build is quick
jobs=-j4

# uatool first (each Studio exe embeds its platform's): self-contained single files (the .NET runtime inside,
# compressed; invariant globalization, so no libicu)
ua_bins=()
if [ $ua = 1 ]; then
  if command -v dotnet >/dev/null; then
    ua_src=$src/tools/moveset-studio/uatool
    ua_rev=$(sed -n 's/^UA_REV=//p' "$ua_src/build.sh")
    ua_api=$work/UAssetAPI   # kept between runs, like the cargo target
    if [ ! -d "$ua_api/.git" ]; then
      git clone -q https://github.com/atenfyr/UAssetAPI "$ua_api" || { echo "cloning UAssetAPI failed" >&2; exit 1; }
    fi
    git -C "$ua_api" cat-file -e "$ua_rev^{commit}" 2>/dev/null || git -C "$ua_api" fetch -q origin
    git -C "$ua_api" checkout -q --detach "$ua_rev" || { echo "UAssetAPI has no $ua_rev" >&2; exit 1; }
    ln -s "$ua_api" "$ua_src/UAssetAPI"
    for rid in linux-x64 win-x64; do
      echo "== building uatool ($rid, self-contained)"
      rm -rf "$work/uatool-$rid"
      if ( cd "$ua_src" && dotnet publish uatool.csproj -c Release -r $rid --self-contained true -nologo \
             -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true \
             -p:InvariantGlobalization=true -p:DebugType=none -p:GenerateDocumentationFile=false -o "$work/uatool-$rid" ); then
        ua_bins+=("$rid")
      else
        refuse "the uatool $rid build failed"
      fi
    done
  else
    refuse "no dotnet (.NET 10 SDK): uatool can't be built (--no-uatool builds Studio without it)"
  fi
fi
has_ua() { case " ${ua_bins[*]} " in *" $1 "*) return 0 ;; esac; return 1; }
ua_linux="" ua_win=""
has_ua linux-x64 && ua_linux=$work/uatool-linux-x64/uatool
has_ua win-x64 && ua_win=$work/uatool-win-x64/uatool.exe

echo "== building Linux$([ -n "$ua_linux" ] && echo ' (uatool built in)')"
( cd "$app" && MS_EMBED_UATOOL=$ua_linux cargo build --release $jobs ) || { echo "linux build failed" >&2; exit 1; }
linux_bin=$CARGO_TARGET_DIR/release/moveset-studio

win_bin=""
if [ $win = 1 ]; then
  if command -v x86_64-w64-mingw32-gcc >/dev/null && rustup target list --installed 2>/dev/null | grep -qx x86_64-pc-windows-gnu; then
    echo "== building Windows (x86_64-pc-windows-gnu)$([ -n "$ua_win" ] && echo ', uatool built in')"
    if ( cd "$app" && MS_EMBED_UATOOL=$ua_win cargo build --release $jobs --target x86_64-pc-windows-gnu ); then
      win_bin=$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release/moveset-studio.exe
    else
      echo "note: the Windows build failed; releasing Linux only" >&2
    fi
  else
    echo "note: no Windows toolchain (x86_64-w64-mingw32-gcc + rustup target x86_64-pc-windows-gnu); Linux only" >&2
  fi
fi

# 3. package
readme=$dist/README.txt
cat >"$readme" <<EOF
Moveset Studio $tag (commit $short)

A moveset viewer/editor for MY HERO ACADEMIA: All's Justice. This download is just the program. It reads the
game you own: set MS_GAME to the folder that holds HeroGame (or use the Paks field in the app), and put fmcli
(the FModel CLI exporter, FMCLI=...) and retoc where Studio's README says, or use Settings > Setup. uatool is built in.
No game files are included.
EOF
# licenses/: the notices of what the built-in uatool bundles (MIT / BSD / Apache-2.0 all ask for them to ship)
lic=$dist/licenses
mkdir -p "$lic"
if [ ${#ua_bins[@]} -gt 0 ]; then
  {
    echo "This Moveset Studio carries uatool built in (tools/moveset-studio/uatool, commit $short). uatool is built"
    echo "on UAssetAPI ($ua_rev) and runs on the .NET runtime, both bundled in it. Their licences:"
    echo "  UAssetAPI-LICENSE.txt, UAssetAPI-NOTICE.md (third-party code UAssetAPI uses), Newtonsoft.Json-LICENSE.md,"
    echo "  ZstdSharp-LICENSE.txt, dotnet-runtime-LICENSE.txt, dotnet-runtime-THIRD-PARTY-NOTICES-<platform>.txt"
  } >"$lic/README.txt"
  nuget=$(dotnet nuget locals global-packages -l | sed 's/^global-packages: *//')
  # the runtime pack and Newtonsoft.Json versions the uatool build restored (the same SDK for both platforms)
  assets_json=$src/tools/moveset-studio/uatool/obj/project.assets.json
  rt_ver=$(python3 -I -c "import json,sys,re;d=json.load(open(sys.argv[1]));print(next(re.sub(r'[\[\] ]','',x['version']).split(',')[0] for f in d['project']['frameworks'].values() for x in f.get('downloadDependencies',[]) if x['name'].startswith('Microsoft.NETCore.App.Runtime.')))" "$assets_json")
  nj_ver=$(python3 -I -c "import json,sys;d=json.load(open(sys.argv[1]));print(next(k.split('/')[1] for k in d['libraries'] if k.startswith('Newtonsoft.Json/')))" "$assets_json")
  cp "$ua_api/LICENSE" "$lic/UAssetAPI-LICENSE.txt" &&
    cp "$ua_api/NOTICE.md" "$lic/UAssetAPI-NOTICE.md" &&
    cp "$nuget/newtonsoft.json/$nj_ver/LICENSE.md" "$lic/Newtonsoft.Json-LICENSE.md" &&
    cp "$src/tools/moveset-studio/uatool/licenses/ZstdSharp-LICENSE.txt" "$lic/ZstdSharp-LICENSE.txt" &&
    cp "$nuget/microsoft.netcore.app.runtime.linux-x64/$rt_ver/LICENSE.TXT" "$lic/dotnet-runtime-LICENSE.txt" ||
    refuse "a licence notice for the built-in uatool is missing"
  for rid in "${ua_bins[@]}"; do
    cp "$nuget/microsoft.netcore.app.runtime.$rid/$rt_ver/THIRD-PARTY-NOTICES.TXT" "$lic/dotnet-runtime-THIRD-PARTY-NOTICES-$rid.txt" ||
      refuse "the .NET runtime's THIRD-PARTY-NOTICES for $rid is missing"
  done
fi
pk=()
cp "$linux_bin" "$dist/moveset-studio" && chmod +x "$dist/moveset-studio"
tar -C "$dist" -czf "$dist/moveset-studio-$tag-linux-x86_64.tar.gz" moveset-studio README.txt licenses && pk+=("moveset-studio-$tag-linux-x86_64.tar.gz")
if [ -n "$win_bin" ]; then
  cp "$win_bin" "$dist/moveset-studio.exe"
  ( cd "$dist" && python3 -c "import sys,zipfile,os;z=zipfile.ZipFile(sys.argv[1],'w',zipfile.ZIP_DEFLATED);[z.write(f) for f in sys.argv[2:]];[z.write(os.path.join('licenses',n)) for n in sorted(os.listdir('licenses'))];z.close()" "moveset-studio-$tag-windows-x86_64.zip" moveset-studio.exe README.txt ) && pk+=("moveset-studio-$tag-windows-x86_64.zip")
fi

# 4. scan what ships: the file list, and the contents of every file (also inside the archives)
for f in "${pk[@]}"; do
  case "$f" in
    *.zip) listing=$(python3 -c "import sys,zipfile;print('\n'.join(zipfile.ZipFile(sys.argv[1]).namelist()))" "$dist/$f") ;;
    *) listing=$(tar -tzf "$dist/$f") ;;
  esac
  if echo "$listing" | grep -qiE '\.(pak|utoc|ucas|uasset|uexp|umap|ubulk|ttf|otf|sig|arc|bnk|nus3bank)$'; then
    refuse "$f contains a game-file type"
  fi
done
# (the embedded uatool: its single file, and since that is compressed inside, the uncompressed dlls built from
# source too, uatool's and UAssetAPI's. The .NET runtime's own files are Microsoft's and skipped: the name of its JIT
# compiler trips a name word.)
ua_scan=()
for rid in "${ua_bins[@]}"; do
  ua_scan+=("$work/uatool-$rid"/uatool "$work/uatool-$rid"/uatool.exe "$lic/README.txt")
  while IFS= read -r f; do ua_scan+=("$f"); done < <(find "$src/tools/moveset-studio/uatool/bin/Release" -path "*/$rid/*" \( -name uatool.dll -o -name UAssetAPI.dll \) 2>/dev/null)
done
for f in "$dist/moveset-studio" "$dist/moveset-studio.exe" "$readme" "${ua_scan[@]}"; do
  [ -f "$f" ] || continue
  if grep -aqiE "$private" "$f"; then
    refuse "$(basename "$f") contains a private clone id or name"
  fi
done

( cd "$dist" && sha256sum "${pk[@]}" >SHA256SUMS )
notes=$dist/NOTES.md
{
  echo "Moveset Studio $tag, built from commit $short."
  echo
  echo "Files: ${pk[*]} (checksums in SHA256SUMS). No game files are included."
} >"$notes"

echo
echo "== would upload to $repo as $tag (target $short):"
( cd "$dist" && ls -l "${pk[@]}" SHA256SUMS && cat SHA256SUMS )

if [ ${#problems[@]} -gt 0 ]; then
  echo
  if [ $dry = 1 ]; then
    echo "DRY RUN: a real run would REFUSE for ${#problems[@]} reason(s) above."
    exit 0
  fi
  echo "refusing to publish (${#problems[@]} problem(s))" >&2
  exit 1
fi
if [ $dry = 1 ]; then
  echo "DRY RUN: all checks passed; nothing uploaded."
  exit 0
fi

# 5. publish (the user's own gh login; this script touches no credentials)
command -v gh >/dev/null || { echo "gh is not installed" >&2; exit 1; }
gh auth status >/dev/null 2>&1 || { echo "gh is not logged in (gh auth login)" >&2; exit 1; }
if gh release view "$tag" --repo "$repo" >/dev/null 2>&1; then
  echo "release $tag already exists on $repo" >&2; exit 1
fi
cd "$dist" && gh release create "$tag" "${pk[@]}" SHA256SUMS --repo "$repo" --target "$commit" --title "Moveset Studio $tag" --notes-file "$notes"
