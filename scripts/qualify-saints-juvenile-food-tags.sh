#!/usr/bin/env bash
# Isolated paired proof using one exact existing stock host and normal old/new Saints packages.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT BEFORE-MMC AFTER-MMC" >&2; exit 2; }
host=$(realpath "$1"); bot=$(realpath "$2"); before=$(realpath "$3"); after=$(realpath "$4")
[[ -x "$host" && -x "$bot" && -s "$before" && -s "$after" ]]
if cmp -s "$before" "$after"; then echo "expected distinct old/new package bytes" >&2; exit 1; fi
mkdir -p run
work=$(mktemp -d run/saints-juvenile-tags.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/before" "$work/after"
cp -- "$before" "$work/before/saints-dragons.mmc"
cp -- "$after" "$work/after/saints-dragons.mmc"
scenario=tests/scenarios/saints-dragons-juvenile-food-tags.txt
# Same effective tag witnesses, interaction, ordered server receipt and controls.
# The old bypass spends the excluded item; only the 18 post-payment expectations differ.
python3 - "$scenario" "$work/before.txt" <<'PY'
from pathlib import Path
import sys

source = Path(sys.argv[1]).read_text(encoding="utf-8")
ok = r"^Test passed(?:\. Count: 1)?$"
retained = f'await-cmd 15 {ok} && execute if data entity tester Inventory[{{Slot:0b,id:"saintsdragons:hearty_dragon_meal",count:1}}]'
spent = f"await-cmd 15 {ok} && execute unless data entity tester Inventory[{{Slot:0b}}]"
for species in ("atroxiia", "cindervane", "ignivorus", "raevyx", "varasuchus", "volitans"):
    marker = r"await 15 ^\[bot\] chat: sd_food_order_fence_excluded_" + species + "$"
    selector = f"@e[tag=food_excluded_{species},limit=1]"
    growth = f' && data get entity {selector} data."saintsdragons:growth".remaining'
    hunger = f' && data get entity {selector} data."saintsdragons:hunger".Hunger'
    before_growth, before_hunger = (15200, 60) if species == "atroxiia" else (17600, 50)
    fixed = "\n".join((marker, retained,
                       "await-cmd 15 has the following entity data: 20000$" + growth,
                       "await-cmd 15 has the following entity data: 40$" + hunger))
    old = "\n".join((marker, spent,
                     f"await-cmd 15 has the following entity data: {before_growth}$" + growth,
                     f"await-cmd 15 has the following entity data: {before_hunger}$" + hunger))
    if source.count(fixed) != 1 or old in source:
        raise ValueError("unexpected juvenile food tag fixture")
    source = source.replace(fixed, old)
Path(sys.argv[2]).write_text(source, encoding="utf-8")
PY
sha256sum "$host" "$bot" "$work/before/saints-dragons.mmc" "$work/after/saints-dragons.mmc"
port=31921
for variant in before after; do
    scene="$scenario"
    if [[ "$variant" == before ]]; then scene="$work/before.txt"; fi
    world="$work/world-$variant"
    [[ ! -e "$world" ]]
    echo "Starting exact juvenile food tag $variant case"
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$(realpath "$scene")" \
        -RunDir "$world" -Port "$port" -Seed 1799152104185914547 -ViewDistance 4 -DefaultSimulationDistance 4 \
        -RequiredMmcCount 1 -NoCache -FailFast -Keep -Exe "$host" -BotExe "$bot" \
        -ModsDirectory "$(realpath "$work/$variant")" | tee "$work/$variant.transcript"; then
        if [[ -s "$world/scenario.log" ]]; then tail -120 "$world/scenario.log" | cut -c1-600; fi
        exit 1
    fi
    cmp -- "$work/$variant/saints-dragons.mmc" "$world/mods/saints-dragons.mmc"
    sha256sum "$world/scenario.log" "$work/$variant.transcript"
    echo "Passed exact juvenile food tag $variant effective membership, custody, growth, hunger and cold restoration"
    port=$((port+3))
done
