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
expected = ["mods/alexs-mobs/src/skelewag.rs","mods/alexs-mobs/tools/skelewag-species-policies.md","tests/scenarios/alexs-mobs-skelewag-kill-experience.txt","tests/scenarios/alexs-mobs-skelewag-daylight.txt","tests/scenarios/alexs-mobs-skelewag-flow-immunity.txt"]
changed=subprocess.check_output(["git","diff","--no-renames","--name-only",*sys.argv[1:]],text=True).splitlines()
if sorted(expected)!=sorted(changed): raise ValueError("candidate changed outside the five reviewed files")
PROOF_FILES
work=$(mktemp -d "${RUNNER_TEMP:?}/alex-skelewag.XXXXXX")
git worktree add --quiet --detach "$work/base" "$base"
trap 'git worktree remove "$work/base"' EXIT

python3 - "$work" <<'BEFORE'
from pathlib import Path
import sys
dest=Path(sys.argv[1])
paths={"xp":"tests/scenarios/alexs-mobs-skelewag-kill-experience.txt","light":"tests/scenarios/alexs-mobs-skelewag-daylight.txt","flow":"tests/scenarios/alexs-mobs-skelewag-flow-immunity.txt"}
def source(case): return Path(paths[case]).read_text()
def base(case,data): (dest/f"before-{case}.txt").write_text(data)
ordinary = source("xp")
split = "# Guaranteed equipment drops do not add XP."
if ordinary.count(split) != 1: raise ValueError("unexpected XP fixture")
ordinary = ordinary.split(split)[0]
for old, new in [("tester has 1 experience level","tester has 0 experience level"),("tester has 3 experience point","tester has 5 experience point")]:
    if ordinary.count(old)!=2: raise ValueError("unexpected isolated bare Skelewag controls")
    ordinary=ordinary.replace(old,new)
base("xp", ordinary+"reject-log (?i)panicked|trapped|failed to register|\\[bot\\] error\nbot quit\nstop\n")
ordinary=source("light")
split = "await-cmd 8 SkelewagSun has the following entity data: (0|-[0-9]+)s$"
if ordinary.count(split) != 1: raise ValueError("unexpected first daylight control")
base("light", ordinary.split(split)[0] + r"""await-cmd 15 SkelewagSun has the following entity data: [1-9][0-9]*s$ && data get entity @e[tag=SunFish,limit=1] Fire
await-cmd 15 SkelewagSun has the following entity data: (1[0-9]|[1-9])(\.0)?f$ && data get entity @e[tag=SunFish,limit=1] Health
await-cmd 8 SkelewagShade has the following entity data: 20(\.0)?f$ && data get entity @e[tag=ShadeFish,limit=1] Health
reject-log (?i)panicked|trapped|failed to register
stop
""")
ordinary=source("flow")
old=r"following entity data: 1028\.5d$ && data get entity @e[tag=CurrentFish,limit=1] Pos[0]"
new=r"following entity data: (?:103[0-5]|1029)\.[0-9]+d$ && data get entity @e[tag=CurrentFish,limit=1] Pos[0]"
if ordinary.count(old)!=1: raise ValueError("unexpected current control")
base("flow", ordinary.replace(old,new))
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

port=31333
failed=0
declare -A cases=([xp]=kill-experience [light]=daylight [flow]=flow-immunity)
for side in base head; do
  for case in xp light flow; do
    if [[ "$side" == base ]]; then fixture="$work/before-$case.txt"; else fixture="$root/tests/scenarios/alexs-mobs-skelewag-${cases[$case]}.txt"; fi
    run="run/ci-skelewag-$side-$case"
    if [[ -e "$root/$run" || -L "$root/$run" ]]; then echo "occupied: $run" >&2; exit 1; fi
    pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$fixture" -RunDir "$run" -Port "$port" -Seed 23410 \
      -ViewDistance 4 -DefaultSimulationDistance 4 -Compression -RequiredMmcCount 1 -NoCache -FailFast -Keep \
      -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods-$side" 2>&1 | tee "$work/$side-$case.out" || failed=1
    staged="$root/$run/mods/alexs-mobs.mmc"
    receipt="$root/$run/scenario.log"
    if [[ -f "$staged" && -f "$receipt" ]] && cmp -s "$work/mods-$side/alexs-mobs.mmc" "$staged"; then
      sha256sum "$staged" "$receipt"
      if [[ "$side-$case" == head-xp && $failed -ne 0 ]]; then
        # The scenario file contains only this isolated test. Report bounded packet/actor evidence.
        grep -E '\[bot\] (error:|did: attack |expect entity ok|expect pos ok)|Xp(Guarantee|Bonus)Fish|following entity data:.*(arrow|stick|f$)' "$receipt" | tail -45 || true
      fi
    else
      echo "Missing log or wrong staged package: $side $case" >&2; failed=1
    fi
    port=$((port + 2))
  done
done
# The carrier itself is a control, not a presumed positive. Compare its actual
# direction in matched channels; report both measurements rather than requiring
# bitwise identity across independently simulated worlds.
python3 - "$work" <<'CARRIER' || failed=1
from pathlib import Path
import re,sys
states=[]
for side in ("base","head"):
    data=(Path(sys.argv[1])/(side+"-flow.out")).read_text()
    matches=re.findall(r"(?m)^[ \t]*ok: CarrierWater has the following entity data: ((?:102[6-9]|103[0-5])(?:\.[0-9]+)?)d[ \t]*\r?$",data)
    if len(matches)!=1: raise ValueError(f"{side}: missing isolated native Drowned flow position")
    x=float(matches[0])
    if x==1028.5: direction="still"
    elif x>=1029: direction="east"
    else: raise ValueError(f"{side}: unclear carrier movement: {x}")
    print(f"{side} vanilla Drowned moved from x=1028.5 to x={x}: {direction}")
    states.append(direction)
if states[0]!=states[1]: raise ValueError("ordinary Drowned flow outcome changed")
CARRIER
exit "$failed"
