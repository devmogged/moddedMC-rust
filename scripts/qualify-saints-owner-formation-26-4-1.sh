#!/usr/bin/env bash
# Exact current-profile noncombat owner formation fixture; explicit future local run only.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT SAINTS-MMC LOOPBACK-BASE-PORT" >&2; exit 2; }
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)

regular_input() {
    [[ -f "$1" && ! -L "$1" && -s "$1" ]] || {
        echo "expected a nonempty regular input" >&2
        return 1
    }
    local path
    path=$(realpath -e -- "$1")
    [[ "$path" != *$'\n'* && "$path" != *$'\r'* ]] || return 1
    printf '%s\n' "$path"
}
host=$(regular_input "$1")
bot=$(regular_input "$2")
package=$(regular_input "$3")
[[ -x "$host" && -x "$bot" && "$package" == *.mmc ]]
port="$4"
[[ "$port" =~ ^[1-9][0-9]{3,4}$ ]]
(( 10#$port >= 1024 && 10#$port <= 65533 ))

scene="$root/tests/fixtures/saints-owner-formation-26-4-1/scenario.txt"
runner="$root/scripts/scenario.ps1"
receiver="$root/scripts/saints_owner_formation_receipt_26_4_1.py"
historical="$root/scripts/saints_owner_formation_receipt.py"
packets="$root/engine/pumpkin/assets/packets.json"
game="$root/engine/pumpkin/assets/game_version.json"
for path in "$scene" "$runner" "$receiver" "$historical" "$packets" "$game"; do
    regular_input "$path" >/dev/null
done

# Keep a fresh owned run on both success and failure; never erase earlier runs.
if [[ -e "$root/run" || -L "$root/run" ]]; then
    [[ -d "$root/run" && ! -L "$root/run" ]]
else
    mkdir -- "$root/run"
fi
work=$(mktemp -d "$root/run/saints-owner-formation-26-4-1.XXXXXXXX")
trap 'printf "Retained owner-formation receipt directory: %s\n" "$work"' EXIT
world="$work/world"
mkdir -- "$work/mods"
cp -- "$package" "$work/mods/saints-dragons.mmc"
test ! -e "$world"
sha256sum -- "$host" "$bot" "$package" "$work/mods/saints-dragons.mmc" \
    "$scene" "$runner" "$receiver" "$historical" "$packets" "$game" >"$work/inputs.sha256"
python3 -B "$receiver" --packet-registry "$packets" --game-version "$game" \
    --validate-profile >"$work/profile.txt" 2>&1

set +e
(
    cd -- "$work"
    unset MODDEDMC_BOT_REGISTRY_CAPTURE MODDEDMC_ASSET_JARS
    MODDEDMC_BOT_CAPTURE=1 pwsh -NoProfile -File "$runner" \
        -Scenario "$scene" -RunDir "$world" -Port "$port" -Seed 1799152104185914547 \
        -ViewDistance 4 -DefaultSimulationDistance 4 -RequiredMmcCount 1 \
        -PackagedAssetsOnly -NoCache -FailFast -Keep \
        -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods"
) 2>&1 | tee "$work/transcript"
runner_status=( "${PIPESTATUS[@]}" )
set -e
printf 'scenario=%s tee=%s\n' "${runner_status[0]}" "${runner_status[1]}" >"$work/runner.status"
failed=0
if (( runner_status[0] != 0 || runner_status[1] != 0 )); then
    failed=1
fi
sha256sum -c "$work/inputs.sha256" >"$work/input-recheck.txt" 2>&1 || failed=1
capture="$work/bot-tester.packets"
raw="$world/scenario.log"
staged="$world/mods/saints-dragons.mmc"
: >"$work/outputs.sha256"
for path in "$capture" "$raw" "$staged" "$work/transcript" "$work/runner.status" "$work/profile.txt"; do
    if [[ -f "$path" && ! -L "$path" && -s "$path" ]]; then
        sha256sum -- "$path" >>"$work/outputs.sha256"
    else
        failed=1
    fi
done
if [[ -f "$staged" && ! -L "$staged" ]]; then
    cmp -- "$package" "$staged" || failed=1
else
    failed=1
fi
# Match the same case-sensitive native stop failures as the harness.
stop_scan=unavailable
if [[ -f "$raw" && ! -L "$raw" && -s "$raw" ]]; then
    stop_scan=0
    LC_ALL=C grep -aFq -e 'Failed to save' -e 'Failed to flush' \
        -e 'Failed to write chunk' -e 'Failed to write region' -- "$raw" || stop_scan=$?
fi
printf 'native-stop-scan=%s\n' "$stop_scan" >"$work/native-stop-scan.status"
sha256sum -- "$work/native-stop-scan.status" >>"$work/outputs.sha256"
# grep 1 means no matching failure; a match, read error, or missing log is refusal.
[[ "$stop_scan" == 1 ]] || failed=1
(( failed == 0 )) || exit 1

set +e
python3 -B "$receiver" "$capture" --packet-registry "$packets" --game-version "$game" \
    2>&1 | tee "$work/decoded.txt"
decode_status=( "${PIPESTATUS[@]}" )
set -e
sha256sum -- "$work/decoded.txt" >>"$work/outputs.sha256"
sha256sum -c "$work/inputs.sha256" >>"$work/input-recheck.txt" 2>&1
sha256sum -c "$work/outputs.sha256" >"$work/output-recheck.txt" 2>&1
(( decode_status[0] == 0 && decode_status[1] == 0 ))
