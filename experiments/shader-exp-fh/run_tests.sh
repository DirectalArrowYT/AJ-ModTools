#!/bin/zsh
# one launch per test: spawn, two shots, crash check, kill
export AJ_INSTANCE=18 AJ_GAME_DIR="/mnt/ssd/tmp/inst/18/game/MY HERO ACADEMIA All's Justice"
L="/mnt/ssd/Games/aj-offline-prefix-18/pfx/drive_c/users/steamuser/AppData/Local/BANDAI NAMCO Entertainment/MY HERO ACADEMIA Alls Justice/Saved/Logs/HeroGame.log"
D="$AJ_GAME_DIR/HeroGame/Binaries/Win64/ajdirect-18.log"
PY=/mnt/ssd/AJBot/venv/bin/python; X=/mnt/ssd/tmp/shaderdump/exp
for t in "F fx PS_ShaderTest_F" "G mesh SM_ShaderTest_G" "H1 mesh SM_ShaderTest_H1" "H2 mesh SM_ShaderTest_H2"; do
  set -- ${=t}; k=$1; kind=$2; a=/Game/ModTest/Shader/$3.$3
  cd /mnt/ssd/tmp/inst; python3 ajtest.py --kill >/dev/null 2>&1
  timeout 600 python3 ajtest.py --launch --render --hold 8 "39:co_pl39_0101,2:co_pl02_0001,18:co_pl18_0801" "6:co_pl06_0001,13:co_pl13_0050,4:co_pl04_1201" >/dev/null 2>&1
  nd=$(grep -c "EXCEPTION 0xc0000005" "$D")
  sleep 8
  cd /mnt/ssd/AJBot/server
  if [[ $kind == fx ]]; then timeout 120 $PY -P $X/spawn_fx.py $a 2>&1 | tail -1; else timeout 120 $PY -P $X/spawn_b.py $a 450 -12 2>&1 | tail -1; fi
  sleep 4; cd /mnt/ssd/tmp/inst; python3 ajtest.py --shot exp${k} 2>&1 | tail -1
  sleep 4; python3 ajtest.py --shot exp${k}b 2>&1 | tail -1
  if grep -q "Critical error" "$L"; then
    echo "RESULT $k CRASH: $(grep 'EXCEPTION 0xc0000005' "$D" | tail -n +$((nd+1)) | head -1 | grep -o 'in AJGAME.exe+0x[0-9a-f]*\|in [A-Za-z0-9_.]*+0x[0-9a-f]*' | head -1)"
  else echo "RESULT $k alive"; fi
done
cd /mnt/ssd/tmp/inst; python3 ajtest.py --kill >/dev/null 2>&1; echo DONE
