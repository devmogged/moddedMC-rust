#!/usr/bin/env bash
# Run only in fresh fixture-owned Minecraft worlds with an exact matched host.
set -euo pipefail
[[ $# == 3 || $# == 4 ]] || { echo "usage: $0 PACK-DEV BOT FIXTURE-MMC [both|stationary|mounted]" >&2; exit 2; }
case "${4:-both}" in
    both) cases=(stationary mounted) ;;
    stationary|mounted) cases=("$4") ;;
    *) echo "invalid fixture case" >&2; exit 2 ;;
esac
host=$(realpath "$1"); bot=$(realpath "$2"); fixture=$(realpath "$3")
[[ -x "$host" && -x "$bot" && -s "$fixture" ]]
mkdir -p run
work=$(mktemp -d run/qa-machine-fireworks.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/mods"
cp -- "$fixture" "$work/mods/abi_machine_fireworks.mmc"
inputs=$(realpath "$work/mods")
python3 scripts/check_machine_firework_receipt.py --self-test
sha256sum "$host" "$bot" "$work/mods/abi_machine_fireworks.mmc"
port=31682
for kind in "${cases[@]}"; do
    world="$work/$kind"
    [[ ! -e "$world" ]]
    echo "Starting exact Minecraft $kind paid rocket recovery"
    if ! pwsh -NoProfile -File scripts/scenario.ps1 \
        -Scenario "tests/scenarios/host-machine-fireworks-$kind.txt" \
        -RunDir "$world" -Port "$port" -Seed 2057 -ViewDistance 4 -DefaultSimulationDistance 4 \
        -Compression -RequiredMmcCount 1 -NoCache -FailFast -Keep \
        -Exe "$host" -BotExe "$bot" -ModsDirectory "$inputs" | tee "$work/$kind.transcript"; then
        if [[ -s "$world/scenario.log" ]]; then
            tail -100 "$world/scenario.log" | cut -c1-800
        fi
        exit 1
    fi
    cmp "$work/mods/abi_machine_fireworks.mmc" "$world/mods/abi_machine_fireworks.mmc"
    python3 scripts/check_machine_firework_receipt.py "$work/$kind.transcript"
    sha256sum "$world/scenario.log" "$work/$kind.transcript"
    port=$((port+3))
done
