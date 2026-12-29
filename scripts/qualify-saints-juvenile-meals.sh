#!/usr/bin/env bash
# One exact host/bot and two normal Saints packages; separate fresh worlds.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT BEFORE-MMC AFTER-MMC" >&2; exit 2; }
host=$(realpath "$1"); bot=$(realpath "$2"); before=$(realpath "$3"); after=$(realpath "$4")
[[ -x "$host" && -x "$bot" && -s "$before" && -s "$after" ]]
if cmp -s "$before" "$after"; then echo "expected distinct old/new package bytes" >&2; exit 1; fi
mkdir -p run
work=$(mktemp -d run/saints-juvenile-meals.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/before" "$work/after"
cp -- "$before" "$work/before/saints-dragons.mmc"
cp -- "$after" "$work/after/saints-dragons.mmc"
scenario=tests/scenarios/saints-dragons-juvenile-meal-order.txt
# The exact same physical interactions, actor IDs, custody and controls run
# on both packages. Only the twelve affected numeric expectations differ.
python3 - "$scenario" "$work/before.txt" <<'PY'
from pathlib import Path
import sys

source = Path(sys.argv[1]).read_text(encoding="utf-8")
for species in ("cindervane", "ignivorus", "raevyx", "stegonaut", "varasuchus", "volitans"):
    selector = f"@e[tag=meal_{species}_one,limit=1]"
    for key, field, fixed, old in (
        ("growth", "remaining", 17600, 15200),
        ("hunger", "Hunger", 50, 60),
    ):
        suffix = f'$ && data get entity {selector} data."saintsdragons:{key}".{field}'
        fixed_line = f"await-cmd 15 has the following entity data: {fixed}{suffix}"
        old_line = f"await-cmd 15 has the following entity data: {old}{suffix}"
        if source.count(fixed_line) != 1 or old_line in source:
            raise ValueError("unexpected juvenile meal polarity")
        source = source.replace(fixed_line, old_line)
Path(sys.argv[2]).write_text(source, encoding="utf-8")
PY
sha256sum "$host" "$bot" "$work/before/saints-dragons.mmc" "$work/after/saints-dragons.mmc"
port=31901
for variant in before after; do
    scene="$scenario"
    if [[ "$variant" == before ]]; then scene="$work/before.txt"; fi
    world="$work/world-$variant"
    [[ ! -e "$world" ]]
    echo "Starting exact juvenile meal $variant case"
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$(realpath "$scene")" \
        -RunDir "$world" -Port "$port" -Seed 1799152104185914547 -ViewDistance 4 -DefaultSimulationDistance 4 \
        -RequiredMmcCount 1 -NoCache -FailFast -Keep -Exe "$host" -BotExe "$bot" \
        -ModsDirectory "$(realpath "$work/$variant")" | tee "$work/$variant.transcript"; then
        if [[ -s "$world/scenario.log" ]]; then tail -120 "$world/scenario.log" | cut -c1-600; fi
        exit 1
    fi
    cmp -- "$work/$variant/saints-dragons.mmc" "$world/mods/saints-dragons.mmc"
    sha256sum "$world/scenario.log" "$work/$variant.transcript"
    echo "Passed exact juvenile meal $variant inventory, growth, hunger and independent controls"
    port=$((port+3))
done
