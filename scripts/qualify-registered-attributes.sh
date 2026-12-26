#!/usr/bin/env bash
# Run on an isolated Linux test workspace with the stock Minecraft server JAR.
# Pass the matching host, bot and directory containing the two normally built .mmc files.
set -euo pipefail
if [[ $# != 3 ]]; then
    echo "usage: bash scripts/qualify-registered-attributes.sh HOST BOT PACKAGE-DIRECTORY" >&2
    exit 2
fi
host=$(realpath "$1")
bot=$(realpath "$2")
packages=$(realpath "$3")
test -x "$host" && test -x "$bot"
mkdir -p run
tmp=$(mktemp -d run/registered-attribute-check.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
port=30610
for scenario in recruits-cold-attribute-restore recruits-durable-attributes-restore recruits-earned-attributes-restore saints-cold-attribute-restore; do
    case "$scenario" in saints-*) mod=saints-dragons;; *) mod=recruits;; esac
    mkdir "$tmp/$scenario-mods"
    cp -- "$packages/$mod.mmc" "$tmp/$scenario-mods/"
    log="$tmp/$scenario.log"
    pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "tests/scenarios/$scenario.txt" \
        -RunDir "$tmp/$scenario-world" -Port "$port" -Seed 1799152104185914547 \
        -RequiredMmcCount 1 -NoCache -FailFast -Exe "$host" -BotExe "$bot" \
        -ModsDirectory "$(realpath "$tmp/$scenario-mods")" | tee "$log"
    if [[ "$scenario" == recruits-durable-attributes-restore || "$scenario" == recruits-earned-attributes-restore ]]; then
        python3 - "$log" <<'PY'
import re
import sys
from pathlib import Path

record = re.compile(r"^  ok: .*entity data: \[I;\s*((?:-?\d+,\s*){3}-?\d+)\]")
observed = [
    tuple(int(word) for word in match[1].split(","))
    for line in Path(sys.argv[1]).read_text().splitlines()
    if (match := record.search(line))
]
if len(observed) != 2 or observed[0] != observed[1] or not any(observed[0]):
    raise SystemExit(f"Expected the same non-nil hired actor before and after restart: {observed}")
print("Same hired actor before and after restart:", observed[0])
PY
    fi
    port=$((port + 3))
done
