#!/bin/zsh
# AJ-layout cooks (exp AJ): one launch per key; install pak+sig, spawn, shots, crash check, kill, uninstall.
# Stops after A if A doesn't draw (the View patch broke something basic).
export AJ_INSTANCE=18 AJ_GAME_DIR="/mnt/ssd/tmp/inst/18/game/MY HERO ACADEMIA All's Justice"
G="$AJ_GAME_DIR/HeroGame"; P="$G/DeluxeEdition/Paks"; O=/mnt/ssd/tmp/uebake/shader_expAJ/out; S=/mnt/ssd/tmp/shaderdiff/expAJ_run
L="/mnt/ssd/Games/aj-offline-prefix-18/pfx/drive_c/users/steamuser/AppData/Local/BANDAI NAMCO Entertainment/MY HERO ACADEMIA Alls Justice/Saved/Logs/HeroGame.log"
D="$G/Binaries/Win64/ajdirect-18.log"
PY=/mnt/ssd/AJBot/venv/bin/python; X=/mnt/ssd/tmp/shaderdump/exp
for t in "$@"; do
  set -- ${=t}; k=$1; kind=$2; a=/Game/ModTest/Shader/$3.$3; b=zzz_ShaderExpAJ_${k}_P
  cp $O/$b.utoc $O/$b.ucas $O/$b.pak "$P/"; cp "$G/Content/Paks/HeroGame-Windows.sig" "$P/$b.sig"
  cd /mnt/ssd/tmp/inst; python3 ajtest.py --kill >/dev/null 2>&1
  timeout 600 python3 ajtest.py --launch --render --hold 8 "39:co_pl39_0101,2:co_pl02_0001,18:co_pl18_0801" "6:co_pl06_0001,13:co_pl13_0050,4:co_pl04_1201" >/dev/null 2>&1
  nd=$(grep -c "EXCEPTION 0xc0000005" "$D" 2>/dev/null)
  sleep 20; python3 ajtest.py --shot aj${k}_pre 2>&1 | tail -1
  cd /mnt/ssd/AJBot/server
  if [[ $kind == fx ]]; then timeout 120 $PY -P $X/spawn_fx.py $a 400 1 0 2>&1 | tail -1; else timeout 120 $PY -P $X/spawn_b.py $a 450 -12 2>&1 | tail -1; fi
  sleep 3; cd /mnt/ssd/tmp/inst; python3 ajtest.py --shot aj${k}_1 2>&1 | tail -1
  sleep 3; python3 ajtest.py --shot aj${k}_2 2>&1 | tail -1
  if grep -q "Critical error" "$L"; then
    echo "RESULT $k CRASH: $(grep 'EXCEPTION 0xc0000005' "$D" | tail -n +$((nd+1)) | head -1 | grep -o 'in AJGAME.exe+0x[0-9a-f]*\|in [A-Za-z0-9_.]*+0x[0-9a-f]*' | head -1)"
  else echo "RESULT $k alive"; fi
  python3 ajtest.py --kill >/dev/null 2>&1
  rm -f "$P/$b.utoc" "$P/$b.ucas" "$P/$b.pak" "$P/$b.sig"
  magick montage /mnt/ssd/tmp/inst/18/out/aj${k}_{pre,1,2}.png -tile 3x -geometry 640x360+2+2 $S/aj${k}.jpg 2>/dev/null
done
cd /mnt/ssd/tmp/inst; python3 ajtest.py --kill --stop-display >/dev/null 2>&1; echo DONE
