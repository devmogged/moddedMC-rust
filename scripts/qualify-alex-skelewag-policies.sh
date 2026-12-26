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
git fetch --quiet --no-tags --depth=1 origin 'a507a7aedf5d045c76ecb9619696f78f338f0ace'
# The other five worlds already passed on these exact binaries. Refuse a different native/host/bot rather than replay them.
test "$(git rev-parse "$head:mods/alexs-mobs/src")" = "$(git rev-parse 'a507a7aedf5d045c76ecb9619696f78f338f0ace:mods/alexs-mobs/src')"
git diff --exit-code 'a507a7aedf5d045c76ecb9619696f78f338f0ace' "$head" -- . ':(exclude)tests/scenarios/alexs-mobs-skelewag-kill-experience.txt'
(cd "$root" && CARGO_TARGET_DIR="$work/target-head" pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate alexs-mobs -OutDir "$work/mods-head")
git diff --exit-code -- Cargo.lock engine/Cargo.lock
printf '%s  %s\n' '84705dad0d4df2fa7f6ee20602e772b348b43a03f4e56d2707cd80bb58247dfe' "$host" '0b687fc6e1bbfd5a69eb8a5e3776fe2be47dbb0e58603ad37830cdb55803aadf' "$bot" | sha256sum --check
python3 - "$work/mods-head/alexs-mobs.mmc" <<'NATIVE'
import hashlib, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as package:
    if package.namelist().count('linux-x86_64.so') != 1: raise ValueError("not one native Linux member")
    actual = hashlib.sha256(package.read('linux-x86_64.so')).hexdigest()
expected = '59704333e139a246db7f1af4af77a93596e9189bf29c21e4e7206e9912be1ddb'
if actual != expected: raise ValueError(f"not the original two runs' candidate native library: {actual}")
print(f"Exact previously measured native library: {actual}")
NATIVE
run=run/ci-skelewag-xp-actual-rider
if [[ -e "$root/$run" || -L "$root/$run" ]]; then echo "occupied: $run" >&2; exit 1; fi
failed=0
pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/alexs-mobs-skelewag-kill-experience.txt -RunDir "$run" -Port 31333 -Seed 23410 \
  -ViewDistance 4 -DefaultSimulationDistance 4 -Compression -RequiredMmcCount 1 -NoCache -FailFast -Keep \
  -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods-head" 2>&1 | tee "$work/xp.out" || failed=1
cmp "$work/mods-head/alexs-mobs.mmc" "$root/$run/mods/alexs-mobs.mmc"
sha256sum "$work/mods-head/alexs-mobs.mmc" "$root/$run/scenario.log"
if ((failed)); then grep -E '\[bot\] (error:|did: attack |expect entity ok|expect pos ok)|Xp(Guarantee|Bonus)(Fish|Rider)|following entity data:.*(arrow|stick|f$)' "$root/$run/scenario.log" | tail -45 || true; exit 1; fi
python3 - "$work/xp.out" <<'RECEIPTS'
from pathlib import Path
import re,sys
lines=Path(sys.argv[1]).read_text().splitlines()
def hits(p): return [m.group(1) for x in lines if (m:=re.search(p,x))]
anchors=hits(r"^\s*ok: \[bot\] did: attack minecraft:drowned ([0-9.]+) 186 1031\.5\s*$")
if anchors!=["1031.5","1027.5","1034.5","1037.5"]: raise ValueError(f'not four distinct real attacks: {anchors}')
counts=hits(r"^\s*ok: \[bot\] expect entity ok minecraft:drowned .*\(([12]) visible\)\s*$")
if counts!=["1","1","2","1","1"]: raise ValueError(f'no two-to-one client observation: {counts}')
print('Actual attack anchors:',anchors,'; visible carrier counts:',counts)
RECEIPTS
