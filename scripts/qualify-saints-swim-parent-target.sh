#!/usr/bin/env bash
# Exact one-stock-host before/after wild juvenile nearest-adult swim target comparison.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT BEFORE-MMC AFTER-MMC" >&2; exit 2; }
host=$(realpath "$1"); bot=$(realpath "$2"); before=$(realpath "$3"); after=$(realpath "$4")
[[ -x "$host" && -x "$bot" && -s "$before" && -s "$after" ]]
if cmp -s "$before" "$after"; then echo "expected distinct native packages" >&2; exit 1; fi
root=$(pwd -P)
mkdir -p run
work=$(mktemp -d run/saints-swim-parent-target.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
scene="$root/tests/scenarios/saints-dragons-wild-juvenile-swim-parent.txt"
sha256sum "$host" "$bot" "$before" "$after" "$scene"
port=31973
for variant in before after; do
    package="$before"
    if [[ "$variant" == after ]]; then package="$after"; fi
    case_rel="$work/$variant"
    case_dir="$root/$case_rel"
    world_rel="$case_rel/world"
    world="$root/$world_rel"
    mkdir -p "$case_dir/mods"
    cp -- "$package" "$case_dir/mods/saints-dragons.mmc"
    test ! -e "$world"
    echo "Starting exact noncombat wild juvenile nearest-adult swim target $variant"
    if ! (
        cd "$case_dir"
        MODDEDMC_BOT_CAPTURE=1 pwsh -NoProfile -File "$root/scripts/scenario.ps1" \
            -Scenario "$scene" -RunDir "$world_rel" -Port "$port" -Seed 1799152104185914547 \
            -ViewDistance 4 -DefaultSimulationDistance 4 -RequiredMmcCount 1 -NoCache -FailFast -Keep \
            -Exe "$host" -BotExe "$bot" -ModsDirectory "$case_dir/mods"
    ) | tee "$case_dir/transcript"; then
        if [[ -s "$world/scenario.log" ]]; then tail -120 "$world/scenario.log" | cut -c1-600; fi
        exit 1
    fi
    cmp -- "$case_dir/mods/saints-dragons.mmc" "$world/mods/saints-dragons.mmc"
    capture="$case_dir/bot-tester.packets"
    test -s "$capture"
    python3 "$root/scripts/saints_swim_parent_receipt.py" "$variant" "$capture"
    sha256sum "$capture" "$world/scenario.log" "$case_dir/transcript"
    port=$((port+3))
done
