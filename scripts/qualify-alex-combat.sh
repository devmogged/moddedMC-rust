#!/usr/bin/env bash
# Run this from the repo root with a host and bot built from the same checkout.
# Every scenario makes its own world. No original mod source or art is required.
set -euo pipefail
host=$(realpath "${1:?pass the matching pack-dev executable}")
bot=$(realpath "${2:?pass the matching moddedmc-bot executable}")
[[ -x "$host" && -x "$bot" ]]
mkdir -p run
dir=$(mktemp -d "$PWD/run/alex-combat-batch.XXXXXXXX")
port=${ALEX_COMBAT_PORT:-30771}
[[ "$port" =~ ^[0-9]{1,5}$ ]] || { echo "Invalid ALEX_COMBAT_PORT" >&2; exit 2; }
port=$((10#$port))
(( port > 1023 && port < 65515 )) || { echo "ALEX_COMBAT_PORT outside usable range" >&2; exit 2; }
pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate alexs-mobs -OutDir "$dir/mods"
sha256sum "$host" "$bot" "$dir/mods/alexs-mobs.mmc"
run_case() {
  local case=$1 count=$2
  pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "tests/scenarios/alexs-mobs-$case.txt" \
    -RunDir "run/$(basename "$dir")/$case" -Port "$port" -Seed 23410 -ViewDistance 4 \
    -DefaultSimulationDistance 4 -Compression -RequiredMmcCount "$count" -NoCache -FailFast \
    -Exe "$host" -BotExe "$bot" -ModsDirectory "$dir/mods"
  port=$((port + 2))
}
for case in moose-wolf-carrier {moose,bison}-retaliation-carrier bison-{charge-speed,charge-restart,charged-strike}; do
  run_case "$case" 1
done
pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate alexscaves -OutDir "$dir/mods"
sha256sum "$dir/mods/alexscaves.mmc"
for case in enderiophage-{foreign-carrier,foreign-feeding}; do run_case "$case" 2; done
