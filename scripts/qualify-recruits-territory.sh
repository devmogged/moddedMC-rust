#!/usr/bin/env bash
# Exact Linux host/bot, official normal package, and matching test-only native fixture.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT PACKAGE-DIR TEST-FIXTURE-SO" >&2; exit 2; }
host=$(realpath "$1")
bot=$(realpath "$2")
packages=$(realpath "$3")
fixture=$(realpath "$4")
[[ -x "$host" && -x "$bot" && -s "$packages/recruits.mmc" && -s "$fixture" ]]
mkdir -p run target/fixtures
tmp=$(mktemp -d run/territory-case.XXXXXXXX)
# This path is solely for this test's fixed relative mods directive.
staged=target/fixtures/recruits-territory
mkdir "$staged"
trap 'rm -rf -- "$tmp" "$staged"' EXIT
cp -- "$fixture" "$staged/host_tnt_explosion_fixture.so"
mkdir "$tmp/packages"
cp -- "$packages/recruits.mmc" "$tmp/packages/"
case_run() {
    local scenario=$1 world=$2 port=$3
    local exact=()
    if [[ "$scenario" == recruits-territory-events ]]; then exact=(-RequiredMmcCount 1); fi
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "tests/scenarios/$scenario.txt" \
        -RunDir "$world" -Port "$port" -Keep -NoCache -FailFast -Seed 1799152104185914547 \
        -Exe "$host" -BotExe "$bot" -ModsDirectory "$(realpath "$tmp/packages")" "${exact[@]}"; then
        if [[ -s "$world/scenario.log" ]]; then
            tail -n 230 "$world/scenario.log" | cut -c1-700
            # Only fixture entity replies from the generated test server.
            grep -E 'has the following entity data:|normal-stop exit-code' "$world/scenario.log" | tail -n 85 | cut -c1-400 || :
        fi
        return 1
    fi
}
# Run the two independent worlds even if a separate control fails; never mask a failed gate.
failed=0
if ! case_run recruits-territory-events "$tmp/base-world" 30816; then failed=1; fi
if case_run recruits-territory-actors "$tmp/queued-world" 30820; then
    if python3 scripts/check_recruits_territory_job.py "$tmp/queued-world" Start; then
        if case_run recruits-territory-queued-restore "$tmp/queued-world" 30820; then
            if ! python3 scripts/check_recruits_territory_job.py "$tmp/queued-world" Finished; then failed=1; fi
        else
            failed=1
        fi
    else
        failed=1
    fi
else
    failed=1
fi
exit "$failed"
