#!/usr/bin/env bash
# Temporary before/after acceptance. The final source tree contains only the cold scenario.
set -euo pipefail
old=da61e1b653a66a08eeb397ccb588185e4fcf1c26
parent=60c1855d146bb82f95e7d0fb19d0b5b5d5ee5e5f
current=a2cf48433b6893ace51379c14384d5649054cc35
host=${1:?exact host}
bot=${2:?exact bot}
root=$(pwd -P)
test -x "$host" && test -x "$bot"
test "$(git rev-parse HEAD)" = "$current"
test "$(git rev-parse "$current^")" = "$parent"
test "$(git diff --name-only "$parent" "$current")" = tests/scenarios/sophisticated-storage-void-cold-policy.txt
test "$(git rev-parse "$parent:engine")" = "$(git rev-parse "$current:engine")"
test "$(git rev-parse "$current:engine/pumpkin")" = "$(git -C engine/pumpkin rev-parse HEAD)"
work=$(mktemp -d "${RUNNER_TEMP:?}/storage-void-cold.XXXXXX")
git worktree add --quiet --detach "$work/old" "$old"
trap 'git worktree remove "$work/old"' EXIT
test "$(git -C "$work/old" rev-parse HEAD)" = "$old"

python3 - "$work" <<'EXPECT'
from pathlib import Path
import sys
source = Path("tests/scenarios/sophisticated-storage-void-cold-policy.txt").read_text()
cases = [
    ('bot expect slot 39 minecraft:lime_dye 1', 'bot expect slot 39 minecraft:chest 1', 2),
    ('if data block 1025 100 1025 Items[{Slot:0b,id:"minecraft:emerald",count:2}]', 'if data block 1025 100 1025 Items[{Slot:0b,id:"minecraft:emerald",count:1}]', 1),
    ('unless data block 1025 100 1025 Items[{id:"minecraft:dirt"}]', 'if data block 1025 100 1025 Items[{Slot:1b,id:"minecraft:dirt",count:1}]', 1),
]
for before,after,count in cases:
    assert source.count(before)==count, (before, source.count(before))
    source=source.replace(before, after)
(Path(sys.argv[1])/'historical.txt').write_text(source)
EXPECT

for side in old current; do
  checkout="$root"
  [[ "$side" == old ]] && checkout="$work/old"
  (cd "$checkout" && CARGO_TARGET_DIR="$work/target-$side" pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate sophisticated-storage -OutDir "$work/mods-$side")
  git -C "$checkout" diff --exit-code -- Cargo.lock engine/Cargo.lock
  test -f "$work/mods-$side/sophisticated-storage.mmc"
done
sha256sum "$host" "$bot" "$work"/mods-{old,current}/sophisticated-storage.mmc
python3 - "$work" <<'NATIVE'
import hashlib, json, sys, zipfile
from pathlib import Path
root=Path(sys.argv[1])
natives=[]
for side in ("old","current"):
    folder=root/f"mods-{side}"
    assert [p.name for p in folder.glob("*.mmc")]==["sophisticated-storage.mmc"]
    with zipfile.ZipFile(folder/"sophisticated-storage.mmc") as archive:
        for member in ("mod.json","linux-x86_64.so"):
            assert archive.namelist().count(member)==1
        meta=json.loads(archive.read("mod.json"))
        assert meta["id"]=="sophisticated-storage" and meta["abi"]==1
        digest=hashlib.sha256(archive.read("linux-x86_64.so")).hexdigest()
        natives.append(digest)
        print(f"{side} verified ABI 1 native: {digest}")
assert len(set(natives))==2, "old and fixed package unexpectedly contain the same native"
NATIVE

failed=0
port=31961
for side in old current; do
  fixture="$root/tests/scenarios/sophisticated-storage-void-cold-policy.txt"
  [[ "$side" == old ]] && fixture="$work/historical.txt"
  run="run/ci-storage-void-cold-$side"
  if [[ -e "$root/$run" || -L "$root/$run" ]]; then echo "occupied: $run" >&2; exit 1; fi
  pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$fixture" -RunDir "$run" -Port "$port" -Seed 2896 \
    -ViewDistance 4 -DefaultSimulationDistance 4 -Compression -RequiredMmcCount 1 -NoCache -FailFast -Keep \
    -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods-$side" 2>&1 | tee "$work/$side.out" || failed=1
  staged="$root/$run/mods/sophisticated-storage.mmc"
  receipt="$root/$run/scenario.log"
  if [[ -f "$receipt" && -f "$staged" ]] && cmp -s "$work/mods-$side/sophisticated-storage.mmc" "$staged"; then
    sha256sum "$staged" "$receipt"
  else
    echo "$side staged package or receipt did not match" >&2
    failed=1
  fi
  port=$((port+2))
done
exit "$failed"
