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
git merge-base --is-ancestor "$base" "$head"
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
commands = [
    marker.splitlines()[0],
    r'await-cmd 5 following entity data: \[I; 283, 489, 552, 1201\] && data get entity @e[type=alexsmobs:banana_slug,tag=Tethered,limit=1] UUID',
    "cmd scoreboard objectives add catobs dummy",
]
tests = (
    ("Slug", "if entity @e[type=alexsmobs:banana_slug,tag=Tethered,nbt={UUID:[I;283,489,552,1201]}]"),
    ("Seat", "if entity @e[type=minecraft:armor_stand,tag=Seat]"),
    ("Mounted", "as @e[type=minecraft:armor_stand,tag=Seat] on vehicle if entity @s[type=alexsmobs:banana_slug,tag=Tethered,nbt={UUID:[I;283,489,552,1201]}]"),
)
for after in (False, True):
    if after:
        commands += ["cmd tick sprint 600t", r"await 80 commands\.tick\.sprint\.report"]
    for name, predicate in tests:
        commands += [
            f"cmd scoreboard players set {name} catobs 0",
            f"cmd execute {predicate} run scoreboard players set {name} catobs 1",
            f"await-cmd 7 ^{name} has " + ("[01]" if after else "1") + f" catobs$ && scoreboard players get {name} catobs",
        ]
commands += [r"await-cmd 8 ^Cod has the following entity data: \[B; .* && data get entity @e[type=alexsmobs:catfish,limit=1] data.moddedmc.state", "bot quit", "stop"]
(dest / "before-mounted-prey.txt").write_text(source[:source.index(marker)] + "\n".join(commands) + "\n")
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

cat > "$work/classify.py" <<'CLASSIFY'
import re, sys
from pathlib import Path

def classify(output):
    # Match receipts, never the echoed commands. Three readbacks before the
    # sprint must prove the same predicates actually executed on this host.
    def seen(name):
        values = re.findall(r"(?m)^[ \t]*ok: " + name + r" has ([01]) catobs[ \t]*\r?$", output)
        if len(values) != 2 or values[0] != "1":
            raise ValueError(f"missing initial/actual {name}: {values}")
        return values[-1] == "1"
    slug, seat, mounted = [seen(key) for key in ("Slug", "Seat", "Mounted")]
    if mounted and not (seat and slug):
        raise ValueError("impossible mount receipt")
    matches = re.findall(r"(?m)^[ \t]*ok: Cod has the following entity data: \[B; ([^\r\n]+?)\][ \t]*\r?$", output)
    if len(matches) != 1:
        raise ValueError("expected one frozen Catfish state")
    # /data get deliberately abbreviates large arrays. The tagged variant and
    # opening NBT byte are before the abbreviation; don't infer anything else.
    values = re.fullmatch(r"(-?\d+b(?:, -?\d+b)*)(?:, <\.\.\.>)?", matches[0])
    if not values:
        raise ValueError("invalid state byte sequence")
    octets = [int(x[:-1]) for x in values[1].split(", ")]
    if not all(-128 <= n <= 127 for n in octets):
        raise ValueError("state byte out of range")
    data = bytes(n & 255 for n in octets)
    prefix = b'{"size":2,"initialized":true,"from_bucket":true,"items":[],"swallowed":'
    if not data.startswith(prefix):
        raise ValueError("unexpected/short state prefix")
    suffix = data[len(prefix):]
    if slug and suffix.startswith(b'null,'):
        result = "retained the configured slug"
    elif not slug and suffix.startswith(b'{"kind":"alexsmobs:banana_slug","nbt":[10,'):
        result = "stored the configured slug species"
    else:
        raise ValueError("missing/duplicate custody, wrong food, or inconclusive evidence")
    return f"Baseline {result}; exact slug={slug}, tagged stand={seat}, still mounted={mounted}."

if __name__ == "__main__":
    print(classify(Path(sys.argv[1]).read_text()))
CLASSIFY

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
      -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods-$side" 2>&1 | tee "$work/$side-$case.out" || failed=1
    if [[ "$side/$case" == base/mounted-prey ]]; then python3 "$work/classify.py" "$work/$side-$case.out" || failed=1; fi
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
