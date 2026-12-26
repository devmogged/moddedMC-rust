#!/usr/bin/env bash
# One exact existing stock host/bot, one normally built Recruits package; no engine or product changes.
set -euo pipefail
[[ $# == 3 ]] || { echo "usage: HOST BOT RECRUITS-MMC" >&2; exit 2; }
host=$(realpath "$1")
bot=$(realpath "$2")
package=$(realpath "$3")
[[ -x "$host" && -x "$bot" && -s "$package" ]]
mkdir -p run
work=$(mktemp -d run/recruits-admin-relocation.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/mods"
cp -- "$package" "$work/mods/recruits.mmc"
scene=tests/scenarios/recruits-admin-owner-relocation.txt
world="$work/world"
[[ ! -e "$world" ]]
sha256sum "$host" "$bot" "$scene" "$work/mods/recruits.mmc"
if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$(realpath "$scene")" \
    -RunDir "$world" -Port 31955 -Seed 1799152104185914547 -ViewDistance 4 -DefaultSimulationDistance 4 \
    -RequiredMmcCount 1 -NoCache -FailFast -Keep -Exe "$host" -BotExe "$bot" \
    -ModsDirectory "$(realpath "$work/mods")" | tee "$work/transcript"; then
    if [[ -s "$world/scenario.log" ]]; then tail -120 "$world/scenario.log" | cut -c1-900; fi
    exit 1
fi
cmp -- "$work/mods/recruits.mmc" "$world/mods/recruits.mmc"
python3 scripts/recruits_admin_relocation_ids.py "$work/transcript"
sha256sum "$world/scenario.log" "$work/transcript"
echo "Passed exact paid recruit administrative owner relocation, mount/passenger custody and cold identity."
