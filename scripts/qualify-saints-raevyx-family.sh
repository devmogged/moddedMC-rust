#!/usr/bin/env bash
# Actual stock normal native family handoff, three normal boots; no natural odds claim.
set -euo pipefail
[[ $# == 3 ]] || { echo "usage: HOST BOT SAINTS-MMC" >&2; exit 2; }
host=$(realpath "$1"); bot=$(realpath "$2"); package=$(realpath "$3")
[[ -x "$host" && -x "$bot" && -s "$package" ]]
root=$(pwd -P)
mkdir -p run
work=$(mktemp -d run/saints-raevyx-family.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
case_dir="$root/$work"
world_rel="$work/world"
world="$root/$world_rel"
scene="$root/tests/scenarios/saints-dragons-raevyx-pending-family.txt"
mkdir -p "$case_dir/mods"
cp -- "$package" "$case_dir/mods/saints-dragons.mmc"
test ! -e "$world"
sha256sum "$host" "$bot" "$package" "$scene"
if ! (
    cd "$case_dir"
    MODDEDMC_PACKAGED_ASSETS_ONLY=1 pwsh -NoProfile -File "$root/scripts/scenario.ps1" \
        -Scenario "$scene" -RunDir "$world_rel" -Port 31979 -Seed 1799152104185914547 \
        -ViewDistance 4 -DefaultSimulationDistance 4 -RequiredMmcCount 1 \
        -NoCache -PackagedAssetsOnly -FailFast -Keep \
        -Exe "$host" -BotExe "$bot" -ModsDirectory "$case_dir/mods"
) | tee "$case_dir/transcript"; then
    if [[ -s "$world/scenario.log" ]]; then tail -120 "$world/scenario.log" | cut -c1-600; fi
    exit 1
fi
cmp -- "$case_dir/mods/saints-dragons.mmc" "$world/mods/saints-dragons.mmc"
python3 "$root/scripts/saints_family_handoff_receipt.py" "$case_dir/transcript" "$world/scenario.log" "$package"
sha256sum "$world/scenario.log" "$case_dir/transcript"
