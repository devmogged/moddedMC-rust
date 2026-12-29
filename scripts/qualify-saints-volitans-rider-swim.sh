#!/usr/bin/env bash
# One matched neutral rider-water steering proof: two package sources, two config arms each.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT OLD-MMC FIXED-MMC" >&2; exit 2; }
host=$(realpath "$1"); bot=$(realpath "$2")
old=$(realpath "$3"); fixed=$(realpath "$4")
[[ -x "$host" && -x "$bot" && -s "$old" && -s "$fixed" ]]
root=$(pwd -P)
mkdir -p run
work=$(mktemp -d run/saints-volitans-swim.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
sha256sum "$host" "$bot" "$old" "$fixed"
for side in old fixed; do
    package="$old"
    [[ "$side" != fixed ]] || package="$fixed"
    for mode in default low; do
        name="$side-$mode"
        case_dir="$root/$work/$name"
        world_rel="$work/$name/world"
        world="$root/$world_rel"
        scene="$root/tests/scenarios/saints-dragons-volitans-rider-swim-$mode.txt"
        mkdir -p "$case_dir/mods"
        cp -- "$package" "$case_dir/mods/saints-dragons.mmc"
        test ! -e "$world"
        echo "qualify actual $name"
        sha256sum "$scene" "$package"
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
        cmp -- "$package" "$world/mods/saints-dragons.mmc"
        config="$world/config/saints-dragons/server/dragon_attributes/volitans.json"
        if [[ "$mode" == low ]]; then
            cmp -- "$root/tests/fixtures/saints-dragons-volitans-rider-swim/volitans.json" "$config"
            sha256sum "$config"
        else
            test ! -e "$config"
        fi
        sha256sum "$world/scenario.log" "$case_dir/transcript"
    done
done
python3 "$root/scripts/saints_rider_swim_receipt.py" "$old" "$fixed" \
    "$root/$work/old-default" "$root/$work/old-low" "$root/$work/fixed-default" "$root/$work/fixed-low"
