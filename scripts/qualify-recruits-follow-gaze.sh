#!/usr/bin/env bash
# One exact stock host/bot and two ordinarily built Recruits packages, isolated worlds.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT FEET-MMC EYES-MMC" >&2; exit 2; }
host=$(realpath "$1"); bot=$(realpath "$2"); feet=$(realpath "$3"); eyes=$(realpath "$4")
[[ -x "$host" && -x "$bot" && -s "$feet" && -s "$eyes" ]]
if cmp -s "$feet" "$eyes"; then echo "expected distinct old/new package bytes" >&2; exit 1; fi
mkdir -p run
work=$(mktemp -d run/recruit-follow-gaze.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/feet" "$work/eyes"
cp -- "$feet" "$work/feet/recruits.mmc"
cp -- "$eyes" "$work/eyes/recruits.mmc"
# The geometry, all 16 observations and movement gates are identical. Only
# the final asserted polarity differs (old feet must not have looked up).
scenario=tests/scenarios/recruits-follow-owner-eyes.txt
python3 - "$scenario" "$work/feet.txt" <<'PY'
from pathlib import Path
import sys

source = Path(sys.argv[1]).read_text(encoding="utf-8")
candidate = "await-cmd 10 ^Test passed && execute if entity @e[tag=follow_guard,tag=looked_up]"
baseline = "await-cmd 10 ^Test passed && execute unless entity @e[tag=follow_guard,tag=looked_up]"
if source.count(candidate) != 1 or baseline in source:
    raise ValueError("unexpected Follow polarity fixture")
Path(sys.argv[2]).write_text(source.replace(candidate, baseline), encoding="utf-8")
PY
sha256sum "$host" "$bot" "$work/feet/recruits.mmc" "$work/eyes/recruits.mmc"
port=31820
for variant in feet eyes; do
    scene="$scenario"
    if [[ "$variant" == feet ]]; then scene="$work/feet.txt"; fi
    world="$work/world-$variant"
    [[ ! -e "$world" ]]
    echo "Starting exact direct Follow $variant case"
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$(realpath "$scene")" \
        -RunDir "$world" -Port "$port" -Seed 1799152104185914547 -ViewDistance 4 -DefaultSimulationDistance 4 \
        -RequiredMmcCount 1 -NoCache -FailFast -Keep -Exe "$host" -BotExe "$bot" \
        -ModsDirectory "$(realpath "$work/$variant")" | tee "$work/$variant.transcript"; then
        if [[ -s "$world/scenario.log" ]]; then tail -120 "$world/scenario.log" | cut -c1-600; fi
        exit 1
    fi
    cmp -- "$work/$variant/recruits.mmc" "$world/mods/recruits.mmc"
    python3 scripts/recruits_follow_gaze.py "$variant" "$work/$variant.transcript"
    sha256sum "$world/scenario.log" "$work/$variant.transcript"
    echo "Passed exact Follow $variant geometry, consecutive-tick angle discriminator and progress"
    port=$((port+3))
done
