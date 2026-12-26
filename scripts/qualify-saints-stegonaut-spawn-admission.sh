#!/usr/bin/env bash
# One current stock package, three fresh seed/geometry-matched config admission arms.
set -euo pipefail
[[ $# == 3 ]] || { echo "usage: HOST BOT SAINTS-MMC" >&2; exit 2; }
host=$(realpath "$1"); bot=$(realpath "$2"); package=$(realpath "$3")
[[ -x "$host" && -x "$bot" && -s "$package" ]]
root=$(pwd -P)
mkdir -p run
work=$(mktemp -d run/saints-stegonaut-admission.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
sha256sum "$host" "$bot" "$package"
for arm in high zero disabled; do
    case_dir="$root/$work/$arm"
    world_rel="$work/$arm/world"
    world="$root/$world_rel"
    scene="$root/tests/scenarios/saints-dragons-stegonaut-spawn-admission-$arm.txt"
    config="$root/tests/fixtures/saints-stegonaut-spawn-admission/$arm.toml"
    [[ "$arm" != high ]] || config="$root/tests/fixtures/saints-spawner-edge/spawning.toml"
    mkdir -p "$case_dir/mods"
    cp -- "$package" "$case_dir/mods/saints-dragons.mmc"
    test ! -e "$world"
    echo "qualify actual $arm"
    sha256sum "$scene" "$config" "$package"
    if ! (
        cd "$case_dir"
        MODDEDMC_PACKAGED_ASSETS_ONLY=1 pwsh -NoProfile -File "$root/scripts/scenario.ps1" \
            -Scenario "$scene" -RunDir "$world_rel" -Port 31979 -Seed 7526 \
            -ViewDistance 4 -DefaultSimulationDistance 4 -RequiredMmcCount 1 \
            -NoCache -PackagedAssetsOnly -FailFast -Keep \
            -Exe "$host" -BotExe "$bot" -ModsDirectory "$case_dir/mods"
    ) | tee "$case_dir/transcript"; then
        if [[ -s "$world/scenario.log" ]]; then tail -120 "$world/scenario.log" | cut -c1-600; fi
        exit 1
    fi
    cmp -- "$package" "$world/mods/saints-dragons.mmc"
    cmp -- "$config" "$world/config/saints-dragons/server/spawning.toml"
    sha256sum "$world/scenario.log" "$case_dir/transcript" "$world/config/saints-dragons/server/spawning.toml"
done
python3 "$root/scripts/saints_stegonaut_admission_receipt.py" "$package" \
    "$root/$work/high" "$root/$work/zero" "$root/$work/disabled"
