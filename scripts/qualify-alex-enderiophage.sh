#!/usr/bin/env bash
# Compare the unchanged base package and PR package against the same actual server and client.
# Run from a clean CI checkout at the proposed change. Temporary files live only in RUNNER_TEMP.
set -euo pipefail
base=${1:?expected immutable base commit}
host=${2:?expected pack-dev executable}
bot=${3:?expected moddedmc-bot executable}
[[ "$base" =~ ^[0-9a-f]{40}$ && -x "$host" && -x "$bot" ]]
root=$(pwd -P)
head=$(git rev-parse HEAD)
test "$(git rev-parse "$base:api")" = "$(git rev-parse "$head:api")"
test "$(git rev-parse "$base:engine")" = "$(git rev-parse "$head:engine")"
test "$(git rev-parse "$base:scripts/pack-mod.ps1")" = "$(git rev-parse "$head:scripts/pack-mod.ps1")"
# No changed workspace input, resource, packaging helper, or lockfile may
# masquerade as a difference between the two native builds.
python3 - "$base" "$head" <<'PY'
import subprocess, sys
expected = {
    ".github/workflows/ci.yml",
    "mods/alexs-mobs/src/enderiophage.rs",
    "mods/alexs-mobs/tools/enderiophage-eggs.md",
    "mods/alexs-mobs/tools/enderiophage-effect-expiry.md",
    "scripts/qualify-alex-enderiophage.sh",
    "tests/scenarios/alexs-mobs-enderiophage-spawn-eggs.txt",
    "tests/scenarios/alexs-mobs-enderiophage-effect-expiry.txt",
}
changed = set(subprocess.check_output(["git", "diff", "--no-renames", "--name-only", *sys.argv[1:]], text=True).splitlines())
if changed != expected:
    raise SystemExit(f"unexpected proof inputs: missing={sorted(expected-changed)}, extra={sorted(changed-expected)}")
PY
work=$(mktemp -d "${RUNNER_TEMP:?}/alex-enderiophage.XXXXXX")
git worktree add --quiet --detach "$work/base" "$base"
trap 'git worktree remove "$work/base"' EXIT

# The old package sets the changed fields to zero. Measure that exact behavior,
# not an arbitrary scenario failure; preserve the parent poses and every other assertion.
python3 - "$work" <<'PY'
from pathlib import Path
import sys
destination = Path(sys.argv[1])
for case in ("spawn-eggs", "effect-expiry"):
    source = Path("tests/scenarios") / f"alexs-mobs-enderiophage-{case}.txt"
    rows = source.read_text().splitlines(keepends=True)
    counts = [0, 0]
    for i, line in enumerate(rows):
        if not line.startswith("await-cmd "):
            continue
        if case == "spawn-eggs":
            for n, (tag, value) in enumerate((("EggOverworld", "49b"), ("EggNether", "50b"))):
                old = f"34b, 58b, {value}, 44b"
                if f"tag={tag},limit=1] data.moddedmc.state" in line and old in line:
                    rows[i] = line.replace(old, "34b, 58b, 48b, 44b", 1)
                    counts[n] += 1
        elif "execute if entity @e[type=alexsmobs:enderiophage," in line:
            for n, old in enumerate(("Rotation:[93f,27f]", "Rotation:[-71f,-12f]")):
                if old in line:
                    rows[i] = line.replace(old, "Rotation:[0f,0f]", 1)
                    counts[n] += 1
    expected = [2, 2] if case == "spawn-eggs" else [1, 1]
    if counts != expected:
        raise SystemExit(f"{source}: wrong baseline substitutions: {counts} (expected {expected})")
    (destination / f"before-{case}.txt").write_text("".join(rows))
PY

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

port=31073
failed=0
for side in base head; do
  for case in spawn-eggs effect-expiry; do
    fixture="$root/tests/scenarios/alexs-mobs-enderiophage-$case.txt"
    [[ "$side" == base ]] && fixture="$work/before-$case.txt"
    run="run/ci-alex-phage-$side-$case"
    if [[ -e "$root/$run" || -L "$root/$run" ]]; then
      echo "Refusing pre-existing run path: $run" >&2
      exit 1
    fi
    pwsh -NoProfile -File scripts/scenario.ps1 -Scenario "$fixture" \
      -RunDir "$run" -Port "$port" -Seed 23410 \
      -ViewDistance 4 -DefaultSimulationDistance 4 -Compression -RequiredMmcCount 1 \
      -NoCache -FailFast -Keep -Exe "$host" -BotExe "$bot" -ModsDirectory "$work/mods-$side" || failed=1
    staged="$root/$run/mods/alexs-mobs.mmc"
    if [[ -f "$staged" ]] && cmp -s "$work/mods-$side/alexs-mobs.mmc" "$staged"; then
      sha256sum "$staged"
    else
      echo "Missing or mismatched $side $case staged package" >&2
      failed=1
    fi
    port=$((port + 2))
  done
done
exit "$failed"
