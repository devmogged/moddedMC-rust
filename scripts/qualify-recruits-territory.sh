#!/usr/bin/env bash
# Exact Linux host/bot, official normal package, and matching test-only native fixture.
set -euo pipefail
[[ $# == 4 || $# == 5 ]] || { echo "usage: HOST BOT PACKAGE-DIR TEST-FIXTURE-SO [full|focused-cold]" >&2; exit 2; }
mode=${5:-full}
[[ "$mode" == full || "$mode" == focused-cold ]] || { echo "unknown territory matrix mode" >&2; exit 2; }
host=$(realpath "$1")
bot=$(realpath "$2")
packages=$(realpath "$3")
fixture=$(realpath "$4")
python3 scripts/check_recruits_territory_job.py --self-test
python3 scripts/check_recruits_territory_control_health.py --self-test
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
    if [[ "$scenario" == recruits-territory-events || "$scenario" == recruits-territory-natural-conversion || "$scenario" == recruits-territory-claim-cold ]]; then exact=(-RequiredMmcCount 1); fi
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
failed=0
if [[ "$mode" == full ]]; then
    # The complete matrix remains the default.
    stock="$tmp/stock-world"
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/recruits-territory-marker-lifetime.txt \
        -RunDir "$stock" -Port 30824 -Keep -NoCache -FailFast -Seed 1799152104185914547 -Exe "$host" -BotExe "$bot" | tee "$tmp/stock.transcript"; then
        if [[ -s "$stock/scenario.log" ]]; then
            grep -E 'has the following entity data:|No entity was found|normal-stop exit-code' "$stock/scenario.log" | tail -100 | cut -c1-400 || :
        fi
        failed=1
    fi
    if [[ -d "$stock/mods" ]] && [[ -n "$(find "$stock/mods" -mindepth 1 -print -quit)" ]]; then
        echo "stock marker world unexpectedly contains a staged mod" >&2; failed=1
    fi
    if ! case_run recruits-territory-natural-conversion "$tmp/conversion-world" 30828; then failed=1; fi
    claim_scenario=recruits-territory-events
    actor_scenario=recruits-territory-actors
else
    # Prior immutable stock/no-event, natural conversion and direct-player
    # gameplay receipts are separate. This invocation qualifies only the
    # missing cold disabled-event and queued recovery; it is not a full pass.
    printf 'Focused cold-claim and queued-recovery scenarios only\n'
    claim_scenario=recruits-territory-claim-cold
    actor_scenario=recruits-territory-queue-start
fi
if case_run "$claim_scenario" "$tmp/base-world" 30816; then
    if ! python3 scripts/check_recruits_territory_control_health.py "$tmp/$claim_scenario.transcript"; then failed=1; fi
else
    failed=1
fi
if case_run "$actor_scenario" "$tmp/queued-world" 30820; then
    if python3 scripts/check_recruits_territory_job.py "$tmp/queued-world" Start "$tmp/$actor_scenario.transcript"; then
        if case_run recruits-territory-queued-restore "$tmp/queued-world" 30820; then
            if ! python3 scripts/check_recruits_territory_job.py "$tmp/queued-world" Finished "$tmp/$actor_scenario.transcript"; then failed=1; fi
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
