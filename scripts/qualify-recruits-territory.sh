#!/usr/bin/env bash
# Exact Linux host/bot, official normal package, and matching test-only native fixture.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: HOST BOT PACKAGE-DIR TEST-FIXTURE-SO" >&2; exit 2; }
host=$(realpath "$1")
bot=$(realpath "$2")
packages=$(realpath "$3")
fixture=$(realpath "$4")
python3 scripts/check_recruits_territory_job.py --self-test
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
    if [[ "$scenario" == recruits-territory-events || "$scenario" == recruits-territory-natural-conversion ]]; then exact=(-RequiredMmcCount 1); fi
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "tests/scenarios/$scenario.txt" \
        -RunDir "$world" -Port "$port" -Keep -NoCache -FailFast -Seed 1799152104185914547 \
        -Exe "$host" -BotExe "$bot" -ModsDirectory "$(realpath "$tmp/packages")" "${exact[@]}" | tee "$tmp/$scenario.transcript"; then
        if [[ -s "$world/scenario.log" ]]; then
            tail -n 230 "$world/scenario.log" | cut -c1-700
            # Only fixture entity replies from the generated test server.
            grep -E 'has the following entity data:|normal-stop exit-code' "$world/scenario.log" | tail -n 85 | cut -c1-400 || :
        fi
        return 1
    fi
}
# Probe the same native marker lifetime without loading either mod or any previous world.
# Both tagged and direct UUID receipts distinguish an actor problem from a selector problem.
# Keep this even if the ordinary protected claim's independent gate fails.
failed=0
stock="$tmp/stock-world"
if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/recruits-territory-marker-lifetime.txt \
    -RunDir "$stock" -Port 30824 -Keep -NoCache -FailFast -Seed 1799152104185914547 -Exe "$host" -BotExe "$bot" | tee "$tmp/stock.transcript"; then
    if [[ -s "$stock/scenario.log" ]]; then
        grep -E 'has the following entity data:|No entity was found|normal-stop exit-code' "$stock/scenario.log" | tail -100 | cut -c1-400 || :
    fi
    failed=1
fi
# A fresh stock run must never stage an archive or shared library.
if [[ -d "$stock/mods" ]] && [[ -n "$(find "$stock/mods" -mindepth 1 -print -quit)" ]]; then
    echo "stock marker world unexpectedly contains a staged mod" >&2; failed=1
fi
# Run the two independent claimed worlds even if a separate control fails; never mask a failed gate.
if ! case_run recruits-territory-natural-conversion "$tmp/conversion-world" 30828; then failed=1; fi
if ! case_run recruits-territory-events "$tmp/base-world" 30816; then failed=1; fi
if case_run recruits-territory-actors "$tmp/queued-world" 30820; then
    if python3 scripts/check_recruits_territory_job.py "$tmp/queued-world" Start "$tmp/recruits-territory-actors.transcript"; then
        if case_run recruits-territory-queued-restore "$tmp/queued-world" 30820; then
            if ! python3 scripts/check_recruits_territory_job.py "$tmp/queued-world" Finished "$tmp/recruits-territory-actors.transcript"; then failed=1; fi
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
