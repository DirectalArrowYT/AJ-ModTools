#!/bin/bash
export AJ_INSTANCE=18 AJ_GAME_DIR="/mnt/ssd/tmp/inst/18/game/MY HERO ACADEMIA All's Justice"
G="$AJ_GAME_DIR/HeroGame"; P="$G/DeluxeEdition/Paks"; T=/mnt/ssd/tmp/shaderdiff/transplant; PY=/mnt/ssd/AJBot/venv/bin/python; E=/mnt/ssd/tmp/shaderdump/exp
for t in "$@"; do
  b=zzz_ShaderExp${t}_P
  cp /mnt/ssd/tmp/uebake/shader_expR/out/$b.utoc /mnt/ssd/tmp/uebake/shader_expR/out/$b.ucas /mnt/ssd/tmp/uebake/shader_expR/out/$b.pak "$P/"; cp "$G/Content/Paks/HeroGame-Windows.sig" "$P/$b.sig"
  cd /mnt/ssd/tmp/inst; python3 ajtest.py --kill >/dev/null 2>&1
  timeout 600 python3 ajtest.py --launch --render --hold 8 "39:co_pl39_0101,2:co_pl02_0001,18:co_pl18_0801" "6:co_pl06_0001,13:co_pl13_0050,4:co_pl04_1201" >/dev/null 2>&1
  echo "launched $t"; sleep 20; cd /mnt/ssd/tmp/inst; python3 ajtest.py --shot exp${t}_pre | tail -1
  cd /mnt/ssd/AJBot/server; OUT=$($PY -P $E/spawn_fx.py /Game/ModTest/Shader/PS_ShaderTest_${t}.PS_ShaderTest_${t} 400 1 0 2>&1); echo "$t $(echo "$OUT" | tail -1)"
  cd /mnt/ssd/tmp/inst; sleep 2; python3 ajtest.py --shot exp${t}_1 | tail -1; sleep 3; python3 ajtest.py --shot exp${t}_2 | tail -1
  PSC=$(echo "$OUT" | awk '/^psc/{print $2}'); cd /mnt/ssd/AJBot/server; [ -n "$PSC" ] && $PY -P $E/hide_psc.py $PSC; cd /mnt/ssd/tmp/inst; sleep 2; python3 ajtest.py --shot exp${t}_off | tail -1
  grep -iE "fatal|crash|pipeline|PSO" "$G/Saved/Logs/HeroGame.log" 2>/dev/null | tail -5
  python3 ajtest.py --kill >/dev/null 2>&1
  rm -f "$P/$b.utoc" "$P/$b.ucas" "$P/$b.pak" "$P/$b.sig"
  echo "RESULT $t done"
done
