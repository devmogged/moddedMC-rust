#!/usr/bin/env bash
# Only generated fixture worlds below this fresh scratch root are touched.
# The caller builds both hosts from their exact Git nodes; the two mods are unchanged.
set -euo pipefail
[[ $# == 4 ]] || { echo "usage: BASE-HOST CANDIDATE-HOST BOT PACKAGE-DIR" >&2; exit 2; }
base=$(realpath "$1"); candidate=$(realpath "$2"); bot=$(realpath "$3"); mods=$(realpath "$4")
[[ -x "$base" && -x "$candidate" && -x "$bot" && -s "$mods/create.mmc" && -s "$mods/railways.mmc" ]]
mkdir -p run
work=$(mktemp -d run/mounted-job.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
mkdir "$work/inputs" "$work/create-only" "$work/generated"
cp -- "$mods/create.mmc" "$mods/railways.mmc" "$work/inputs/"
cp -- "$mods/create.mmc" "$work/create-only/"
inputs=$(realpath "$work/inputs"); solo=$(realpath "$work/create-only")
python3 scripts/port_recovery.py tests/fixtures/railways-mounted-job.toml --out "$work/generated" --write
sha256sum "$base" "$candidate" "$bot" "$inputs/create.mmc" "$inputs/railways.mmc"
port=31640
run_case() {
    local host=$1 scenario=$2 name=$3 packages=$4 count=$5
    local world="$work/world-$name"
    [[ ! -e "$world" ]]
    printf 'Starting %s; host=%s\n' "$name" "$host"
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$(realpath "$scenario")" \
        -RunDir "$world" -Port "$port" -Keep -NoCache -FailFast -Seed 1799152104185914547 \
        -Exe "$host" -BotExe "$bot" -ModsDirectory "$packages" -RequiredMmcCount "$count" | tee "$work/$name.transcript"; then
        if [[ -s "$world/scenario.log" ]]; then tail -n 125 "$world/scenario.log" | cut -c1-600; fi
        return 1
    fi
    case "$name" in
        old-refusal) pairs=3 ;;
        unsupported-nested) pairs=7 ;;
        railways-mounted-job-reverse-normal) pairs=7 ;;
        railways-mounted-job-reverse-*) pairs=6 ;;
        railways-mounted-job-normal) pairs=5 ;;
        railways-mounted-job-*) pairs=4 ;;
        *) pairs=0 ;;
    esac
    if ((pairs)); then python3 scripts/check_mounted_mob_ids.py "$work/$name.transcript" "$pairs"; fi
    cmp -- "$world/mods/create.mmc" "$packages/create.mmc"
    if [[ "$count" == 2 ]]; then cmp -- "$world/mods/railways.mmc" "$packages/railways.mmc"; fi
    [[ -s "$world/scenario.log" ]]
    sha256sum "$world/scenario.log"
    printf 'Passed exact mounted-hand case: %s\n' "$name"
    port=$((port+3))
}
run_case "$base" tests/fixtures/railways-mounted-job-before.txt old-refusal "$inputs" 2
run_case "$candidate" tests/fixtures/railways-mounted-job-unsupported-nested.txt unsupported-nested "$inputs" 2
for mode in "" "-reverse"; do
    for boundary in normal before-transfer-commit after-transfer-commit before-transfer-retirement; do
        name="railways-mounted-job$mode-$boundary"
        run_case "$candidate" "$work/generated/$name.txt" "$name" "$inputs" 2
    done
done
run_case "$candidate" tests/scenarios/railways-conductor-remote-job.txt old-standing "$inputs" 2
run_case "$candidate" tests/scenarios/create-seat-package.txt old-seated-package "$solo" 1
