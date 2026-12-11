#!/usr/bin/env bash
# Builds uatool (a tiny UAssetAPI JSON converter) into AJ-ModTools/tools/bin/uatool, where Moveset Studio finds it.
# Needs git and the .NET 10 SDK. UAssetAPI (MIT, github.com/atenfyr/UAssetAPI) is cloned next to this script.
set -euo pipefail
cd "$(dirname "$0")"
UA_REV=05910ba8f6d278201120e10d87adbb06dfb3a097
if [ ! -d UAssetAPI ]; then git clone https://github.com/atenfyr/UAssetAPI UAssetAPI; fi
git -C UAssetAPI checkout -q "$UA_REV"
dotnet publish uatool.csproj -c Release -o ../../bin/uatool "$@"   # Windows: -r win-x64 --self-contained
echo "built ../../bin/uatool/uatool"
