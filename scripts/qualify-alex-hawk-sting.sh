#!/usr/bin/env bash
# Temporary hosted proof: the test/final branches contain only gameplay, fixtures and documentation.
set -euo pipefail
base=${1:?immutable baseline}
head=${2:?immutable candidate}
host=${3:?exact pack-dev executable}
bot=${4:?exact headless client}
[[ "$base" =~ ^[0-9a-f]{40}$ && "$head" =~ ^[0-9a-f]{40}$ && -x "$host" && -x "$bot" ]]
root=$(pwd -P)
test "$(git rev-parse HEAD)" = "$head"
test "$(git rev-parse "$head^")" = "$base"
test "$(git rev-parse "$base:engine")" = "$(git rev-parse "$head:engine")"
test "$(git rev-parse "$base:api")" = "$(git rev-parse "$head:api")"
test "$(git rev-parse "$head:engine/pumpkin")" = "$(git -C engine/pumpkin rev-parse HEAD)"
git diff --check "$base" "$head"
python3 - "$base" "$head" <<'PROOF_FILES'
import subprocess,sys
expected = ["mods/alexs-mobs/src/mob_type.rs","mods/alexs-mobs/src/murmur.rs","mods/alexs-mobs/src/pack5.rs","mods/alexs-mobs/tools/hawk-sting-creature-type.md","tests/fixtures/scenario-steps/alexs-mobs-hawk-sting-arena.txt","tests/fixtures/scenario-steps/alexs-mobs-hawk-sting-retaliation.txt","tests/scenarios/alexs-mobs-hawk-sting-cod.txt","tests/scenarios/alexs-mobs-hawk-sting-lobster.txt","tests/scenarios/alexs-mobs-sting-creature-type.txt"]
changed=subprocess.check_output(["git","diff","--no-renames","--name-only",*sys.argv[1:]],text=True).splitlines()
if sorted(expected)!=sorted(changed): raise ValueError("candidate changed outside the nine reviewed paths")
PROOF_FILES
work=$(mktemp -d "${RUNNER_TEMP:?}/alex-hawk.XXXXXX")
git worktree add --quiet --detach "$work/base" "$base"
trap 'git worktree remove "$work/base"' EXIT

python3 - "$work" <<'BEFORE'
import sys
from pathlib import Path
dest = Path(sys.argv[1])
root = Path('tests/scenarios')
names = {'cod':'alexs-mobs-hawk-sting-cod.txt','lobster':'alexs-mobs-hawk-sting-lobster.txt','expiry':'alexs-mobs-sting-creature-type.txt'}
for case, filename in names.items():
    updated = (root / filename).read_text()
    if case == 'lobster':
        needle = 'duration: 23[5-9][0-9], id: "alexsmobs:debilitating_sting"'
        if updated.count(needle) != 1: raise ValueError("ambiguous Hawk duration")
        updated = updated.replace(needle,needle.replace('23[5-9]', '5[5-9]'))
    if case == 'expiry':
        swaps = [
            ('await-cmd 8 following entity data: 20f$ && data get entity @e[tag=Crustacean,limit=1] Health','await-cmd 8 following entity data: 1[0-9]f$ && data get entity @e[tag=Crustacean,limit=1] Health'),
            ('await-cmd 8 ^Test passed && execute unless entity @e[tag=Crustacean]','await-cmd 8 ^Test passed && execute if entity @e[tag=Crustacean]'),
        ]
        for prev, new in swaps:
            if updated.count(prev)!=1: raise ValueError("ambiguous effect control")
            updated=updated.replace(prev,new)
    (dest/f"before-{case}.txt").write_text(updated)
BEFORE
for side in base head; do
  checkout="$root"
  [[ "$side" == base ]] && checkout="$work/base"
  # Separate build targets: a shared incremental fingerprint must not make
  # two different source revisions appear to be the same native library.
  (cd "$checkout" && CARGO_TARGET_DIR="$work/target-$side" pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate alexs-mobs -OutDir "$work/mods-$side")
  git -C "$checkout" diff --exit-code -- Cargo.lock engine/Cargo.lock
done
sha256sum "$host" "$bot" "$work"/mods-{base,head}/alexs-mobs.mmc
# Compare native member bytes, not ZIP timestamps.
python3 - "$work" <<'PY'
from pathlib import Path
import hashlib, sys, zipfile
root = Path(sys.argv[1])
sums = []
for side in ("base", "head"):
    with zipfile.ZipFile(root / ("mods-" + side) / "alexs-mobs.mmc") as archive:
        digest = hashlib.sha256(archive.read("linux-x86_64.so")).hexdigest()
    print(f"{side} native: {digest}")
    sums.append(digest)
if sums[0] == sums[1]:
    raise SystemExit("the before and after packages contain identical native libraries")
PY

port=31471
failed=0
declare -A names=([cod]=alexs-mobs-hawk-sting-cod [lobster]=alexs-mobs-hawk-sting-lobster [expiry]=alexs-mobs-sting-creature-type)
for side in base head; do
  for case in cod lobster expiry; do
    if [[ "$side" == base ]]; then fixture="$work/before-$case.txt"; else fixture="$root/tests/scenarios/${names[$case]}.txt"; fi
    run="run/ci-alex-hawk-$side-$case"
    if [[ -e "$root/$run" || -L "$root/$run" ]]; then echo "occupied: $run" >&2; exit 1; fi
    pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$fixture" -RunDir "$run" -Port "$port" -Seed 23410 \
      -ViewDistance 4 -DefaultSimulationDistance 4 -Compression -RequiredMmcCount 1 -NoCache -FailFast -Keep \
      -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods-$side" 2>&1 | tee "$work/$side-$case.out" || failed=1
    staged="$root/$run/mods/alexs-mobs.mmc"
    receipt="$root/$run/scenario.log"
    if [[ -f "$staged" && -f "$receipt" ]] && cmp -s "$work/mods-$side/alexs-mobs.mmc" "$staged"; then sha256sum "$staged" "$receipt"; else echo "missing or incorrect $side-$case receipt" >&2; failed=1; fi
    port=$((port+2))
  done
done
exit "$failed"
