#!/usr/bin/env bash
# Qualify the dependency-owned CEI dye path on a matched host and three native archives.
set -euo pipefail
[[ $# == 3 ]] || { echo "usage: HOST BOT MODS-DIRECTORY" >&2; exit 2; }
host=$(realpath "$1")
bot=$(realpath "$2")
mods=$(realpath "$3")
test -x "$host"
test -x "$bot"
test -d "$mods"
python3 - "$mods" <<'PY'
import json, pathlib, sys, zipfile
root = pathlib.Path(sys.argv[1])
expected = {"create", "create-dragons-plus", "create-enchantment-industry"}
assert {p.name for p in root.glob("*.mmc")} == {f"{mod}.mmc" for mod in expected}
for mod in sorted(expected):
    with zipfile.ZipFile(root / (mod + ".mmc")) as pack:
        names = pack.namelist()
        assert len(names) == len(set(names))
        assert json.loads(pack.read("mod.json"))["id"] == mod
        assert names.count("linux-x86_64.so") == 1
        assert not any(pathlib.PurePosixPath(n).suffix.lower() in
                       {".ogg", ".wav", ".mp3", ".flac", ".m4a", ".mid", ".midi"}
                       for n in names)
PY
mkdir -p run
work=$(mktemp -d run/cdp-registered-dye.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
sha256sum "$host" "$bot" "$mods"/*.mmc
port=31940
for case in cei-printer-dye-faces cei-printer-black-dye; do
    scene="tests/scenarios/$case.txt"
    world="$work/$case"
    test ! -e "$world"
    echo "Starting exact CDP registered-dye $case"
    sha256sum "$scene"
    if ! pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$(realpath "$scene")" \
        -RunDir "$world" -Port "$port" -Seed 1799152104185914547 -ViewDistance 4 -DefaultSimulationDistance 4 \
        -NoCache -FailFast -Keep -RequiredMmcCount 3 -Exe "$host" -BotExe "$bot" -ModsDirectory "$mods" \
        | tee "$work/$case.transcript"; then
        if [[ -s "$world/scenario.log" ]]; then tail -180 "$world/scenario.log" | cut -c1-800; fi
        exit 1
    fi
    for name in create create-dragons-plus create-enchantment-industry; do
        cmp -- "$mods/$name.mmc" "$world/mods/$name.mmc"
    done
    sha256sum "$world/scenario.log" "$work/$case.transcript"
    echo "Passed exact CDP registered-dye $case"
    port=$((port + 4))
done
