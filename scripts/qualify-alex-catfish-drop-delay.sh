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
test "$(git rev-parse "$base:engine/pumpkin")" = "$(git rev-parse "$head:engine/pumpkin")"
test "$(git rev-parse "$head:engine/pumpkin")" = "$(git -C engine/pumpkin rev-parse HEAD)"
git diff --check "$base" "$head"
python3 - "$base" "$head" <<'SCOPED'
import subprocess,sys
expected=["api/src/abi.rs","api/src/stacks.rs","docs/MOD-ABI.md","engine/moddedmc-host/src/interfaces.rs","engine/moddedmc-host/src/stacks.rs","mods/alexs-mobs/src/catfish.rs","mods/alexs-mobs/tools/catfish-prey.md","tests/scenarios/alexs-mobs-catfish-pickup-delay.txt"]
changed=subprocess.check_output(["git","diff","--no-renames","--name-only",*sys.argv[1:]],text=True).splitlines()
if sorted(expected) != sorted(changed): raise ValueError("unexpected product files")
SCOPED
work=$(mktemp -d "${RUNNER_TEMP:?}/alex-catfish-delay.XXXXXX")
git worktree add --quiet --detach "$work/base" "$base"
trap 'git worktree remove "$work/base"' EXIT
python3 - "$work/before.txt" <<'QUAL'
import sys
from pathlib import Path
text=Path("tests/scenarios/alexs-mobs-catfish-pickup-delay.txt").read_text()
for old, new, count in [["await-cmd 5 following entity data: 30s$ && data get entity @e[type=minecraft:item,nbt={Item:{id:\"minecraft:diamond\",count:3,components:{\"minecraft:custom_data\":{test_treasure:17}}}},limit=1] PickupDelay","await-cmd 5 following entity data: 10s$ && data get entity @e[type=minecraft:item,nbt={Item:{id:\"minecraft:diamond\",count:3,components:{\"minecraft:custom_data\":{test_treasure:17}}}},limit=1] PickupDelay",2],["cmd tick step 29","cmd tick step 9",1],["await-cmd 10 ^Timeline minecraft:day is at 6029 tick\\(s\\)$ && time query daytime","await-cmd 10 ^Timeline minecraft:day is at 6009 tick\\(s\\)$ && time query daytime",1],["await-cmd 5 following entity data: 29s$ && data get entity @e[type=minecraft:item,nbt={Item:{id:\"minecraft:diamond\",count:3,components:{\"minecraft:custom_data\":{test_treasure:17}}}},limit=1] Age","await-cmd 5 following entity data: 9s$ && data get entity @e[type=minecraft:item,nbt={Item:{id:\"minecraft:diamond\",count:3,components:{\"minecraft:custom_data\":{test_treasure:17}}}},limit=1] Age",1],["await-cmd 10 ^Timeline minecraft:day is at 6030 tick\\(s\\)$ && time query daytime","await-cmd 10 ^Timeline minecraft:day is at 6010 tick\\(s\\)$ && time query daytime",1],["await-cmd 5 following entity data: 30s$ && data get entity @e[type=minecraft:item,nbt={Item:{id:\"minecraft:diamond\",count:3,components:{\"minecraft:custom_data\":{test_treasure:17}}}},limit=1] Age","await-cmd 5 following entity data: 10s$ && data get entity @e[type=minecraft:item,nbt={Item:{id:\"minecraft:diamond\",count:3,components:{\"minecraft:custom_data\":{test_treasure:17}}}},limit=1] Age",1],["await-cmd 10 ^Timeline minecraft:day is at 6032 tick\\(s\\)$ && time query daytime","await-cmd 10 ^Timeline minecraft:day is at 6012 tick\\(s\\)$ && time query daytime",1]]:
    if text.count(old) != count: raise ValueError("unexpected before timing fixture")
    text=text.replace(old,new)
Path(sys.argv[1]).write_text(text)
QUAL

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

# Exercise host refusal separately: do not retry, consume or reorder the cargo.
(cd "$root" && CARGO_TARGET_DIR="$work/target-head" cargo test --color never --locked -p alexs-mobs --lib 'catfish::tests::failed_publication_does_not_retry_spend_or_reorder_cargo' -- --exact --color never) 2>&1 | tee "$work/refusal.out"
grep -Fq 'test catfish::tests::failed_publication_does_not_retry_spend_or_reorder_cargo ... ok' "$work/refusal.out"
grep -Fq 'test result: ok. 1 passed;' "$work/refusal.out"
port=31421
failed=0
for side in base head; do
  if [[ "$side" == base ]]; then fixture="$work/before.txt"; cumulative=10; else fixture="$root/tests/scenarios/alexs-mobs-catfish-pickup-delay.txt"; cumulative=30; fi
  run="run/ci-catfish-delay-$side"
  if [[ -e "$root/$run" || -L "$root/$run" ]]; then echo "occupied: $run" >&2; exit 1; fi
  pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$fixture" -RunDir "$run" -Port "$port" -Seed 23410 \
    -ViewDistance 4 -DefaultSimulationDistance 4 -Compression -RequiredMmcCount 1 -NoCache -FailFast -Keep \
    -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods-$side" 2>&1 | tee "$work/$side.out" || failed=1
  staged="$root/$run/mods/alexs-mobs.mmc"
  receipt="$root/$run/scenario.log"
  if [[ -f "$staged" && -f "$receipt" ]] && cmp -s "$work/mods-$side/alexs-mobs.mmc" "$staged"; then sha256sum "$staged" "$receipt"; else echo "Missing receipt: $side" >&2; failed=1; fi
  python3 - "$work/$side.out" "$cumulative" <<'CLOCK' || failed=1
from pathlib import Path
import sys,re
s=Path(sys.argv[1]).read_text()
elapsed=int(sys.argv[2])
times=[int(n) for n in re.findall(r"(?m)^\s*ok: The game time is ([0-9]+) tick\(s\)\s*$",s)]
if len(times)!=3 or [t-times[0] for t in times]!=[0,elapsed-1,elapsed]: raise ValueError(f"clock evidence inconsistent: {times}")
print(f"Absolute times {times}, elapsed ticks {[t-times[0] for t in times]}")
CLOCK
  port=$((port+2))
done
exit "$failed"
