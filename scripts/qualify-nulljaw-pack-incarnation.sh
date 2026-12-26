#!/usr/bin/env bash
# Exact same stock host and bot, two normally packaged Saints builds, one fresh world each.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT OLD-MMC NEW-MMC" >&2; exit 2; }
host=$(realpath "$1"); bot=$(realpath "$2"); old=$(realpath "$3"); new=$(realpath "$4")
[[ -x "$host" && -x "$bot" && -s "$old" && -s "$new" ]]
if cmp -s "$old" "$new"; then echo "expected different source package bytes" >&2; exit 1; fi
mkdir -p run
work=$(mktemp -d run/nulljaw-pack-incarnation.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/old" "$work/new"
cp -- "$old" "$work/old/saints-dragons.mmc"
cp -- "$new" "$work/new/saints-dragons.mmc"
scenario=tests/scenarios/saints-dragons-nulljaw-pack-incarnation.txt
python3 - "$scenario" "$work/old.txt" <<'PY'
from pathlib import Path
import sys

source = Path(sys.argv[1]).read_text(encoding="utf-8")
left = "await-cmd 20 ^Test passed(?:\\. Count: 1)?$ && execute if entity @e[tag=pack_follower,x=1008,y=219,z=1024,dx=20,dy=14,dz=15]"
right = "await-cmd 20 ^Test passed(?:\\. Count: 1)?$ && execute if entity @e[tag=pack_follower,x=1036,y=219,z=1024,dx=21,dy=14,dz=15]"
if source.count(left) != 2 or source.count(right) != 1:
    raise ValueError("unexpected Nulljaw selection fixture polarity")
Path(sys.argv[2]).write_text(source.replace(right, left), encoding="utf-8")
PY
sha256sum "$host" "$bot" "$work/old/saints-dragons.mmc" "$work/new/saints-dragons.mmc"
port=31920
for variant in old new; do
    scene="$scenario"
    if [[ "$variant" == old ]]; then scene="$work/old.txt"; fi
    world="$work/world-$variant"
    [[ ! -e "$world" ]]
    echo "Starting exact Nulljaw pack incarnation $variant case"
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$(realpath "$scene")" \
        -RunDir "$world" -Port "$port" -Seed 1799152104185914547 -ViewDistance 4 -DefaultSimulationDistance 4 \
        -RequiredMmcCount 1 -NoCache -FailFast -Keep -Exe "$host" -BotExe "$bot" \
        -ModsDirectory "$(realpath "$work/$variant")" | tee "$work/$variant.transcript"; then
        if [[ -s "$world/scenario.log" ]]; then tail -160 "$world/scenario.log" | cut -c1-600; fi
        exit 1
    fi
    cmp -- "$work/$variant/saints-dragons.mmc" "$world/mods/saints-dragons.mmc"
    sha256sum "$world/scenario.log" "$work/$variant.transcript"
    echo "Passed exact same-process pack incarnation $variant case"
    port=$((port+3))
done
