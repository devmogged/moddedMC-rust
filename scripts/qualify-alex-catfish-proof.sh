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
import subprocess, sys
paths = {
    "mods/alexs-mobs/src/catfish.rs",
    "mods/alexs-mobs/tools/catfish-prey.md",
    "tests/fixtures/alexs-mobs-catfish-avoid-carriers/pack.mcmeta",
    "tests/fixtures/alexs-mobs-catfish-avoid-carriers/data/alexsmobs/tags/entity_type/catfish_ignore_eating.json",
}
cases = ("prey-type", "mounted-prey", "prey-sight", "small-prey-control")
paths.update(f"tests/scenarios/alexs-mobs-catfish-{case}.txt" for case in cases)
changed = set(subprocess.check_output(["git", "diff", "--no-renames", "--name-only", *sys.argv[1:]], text=True).splitlines())
if changed != paths:
    raise SystemExit(f"unexpected candidate scope: {sorted(changed ^ paths)}")
PROOF_FILES
work=$(mktemp -d "${RUNNER_TEMP:?}/alex-catfish.XXXXXX")
git worktree add --quiet --detach "$work/base" "$base"
trap 'git worktree remove "$work/base"' EXIT

python3 - "$work" <<'BEFORE'
from pathlib import Path
import sys
dest = Path(sys.argv[1])
source = Path("tests/scenarios/alexs-mobs-catfish-prey-type.txt").read_text()
marker = 'await-cmd 7 ^Test passed && execute unless entity @e[type=alexsmobs:banana_slug,name=Banjo]'
if source.count(marker) != 1: raise SystemExit("unexpected prey-type source fixture")
(dest / "before-prey-type.txt").write_text(source[:source.index(marker)] + '# Stock checks the ignored pig-shaped carrier first. Confirm that exact registered slug still exists after the normal feed window.\nawait-cmd 7 ^Test passed && execute if entity @e[type=alexsmobs:banana_slug,name=Banjo] if entity @e[type=minecraft:pig,name=Piglet] if entity @e[type=alexsmobs:cockroach,name=Protected]\nawait-cmd 6 following entity data: \\[I; 283, 489, 552, 1201\\] && data get entity @e[type=alexsmobs:banana_slug,name=Banjo,limit=1] UUID\nbot quit\nstop\n')
source = Path("tests/scenarios/alexs-mobs-catfish-mounted-prey.txt").read_text()
marker = 'await-cmd 8 ^Test passed && execute as @e[tag=Seat] on vehicle if entity @s[type=alexsmobs:banana_slug,tag=Tethered]\ncmd tick sprint 600t'
if source.count(marker) != 1: raise SystemExit("unexpected mounted-prey source fixture")
(dest / "before-mounted-prey.txt").write_text(source[:source.index(marker)] + 'await-cmd 8 ^Test passed && execute as @e[tag=Seat] on vehicle if entity @s[type=alexsmobs:banana_slug,tag=Tethered]\nawait-cmd 5 following entity data: \\[I; 283, 489, 552, 1201\\] && data get entity @e[type=alexsmobs:banana_slug,tag=Tethered,limit=1] UUID\ncmd tick sprint 600t\nawait 80 commands\\.tick\\.sprint\\.report\n# The baseline can swallow the ridden actor; positively witness the surviving passenger and continued fish.\nawait-cmd 8 ^Test passed && execute if entity @e[tag=Seat,type=minecraft:armor_stand] if entity @e[type=alexsmobs:catfish] unless entity @e[tag=Tethered,type=alexsmobs:banana_slug]\nbot quit\nstop\n')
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

port=31293
failed=0
for side in base head; do
  cases=(prey-type mounted-prey)
  if [[ "$side" == head ]]; then cases+=(prey-sight small-prey-control); fi
  for case in "${cases[@]}"; do
    if [[ "$side" == base ]]; then fixture="$work/before-$case.txt"; else fixture="$root/tests/scenarios/alexs-mobs-catfish-$case.txt"; fi
    run="run/ci-catfish-$side-$case"
    if [[ -e "$root/$run" || -L "$root/$run" ]]; then echo "occupied: $run" >&2; exit 1; fi
    pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$fixture" -RunDir "$run" -Port "$port" -Seed 23410 \
      -ViewDistance 4 -DefaultSimulationDistance 4 -Compression -RequiredMmcCount 1 -NoCache -FailFast -Keep \
      -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods-$side" || failed=1
    staged="$root/$run/mods/alexs-mobs.mmc"
    receipt="$root/$run/scenario.log"
    if [[ -f "$staged" && -f "$receipt" ]] && cmp -s "$work/mods-$side/alexs-mobs.mmc" "$staged"; then
      sha256sum "$staged" "$receipt"
    else
      echo "Missing log or wrong staged package: $side $case" >&2; failed=1
    fi
    port=$((port + 2))
  done
done
exit "$failed"
