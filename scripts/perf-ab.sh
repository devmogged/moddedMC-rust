#!/usr/bin/env bash
# Interleaved A/B benchmark of the working tree against a base revision, on this machine (Linux).
#   scripts/perf-ab.sh <base-rev> <scenario> [pairs=3] [mod crates...]
#   scripts/perf-ab.sh origin/main tests/bench/p1-create-factory-304.txt 3 create
# Builds both sides with --profile pack, packs the listed mods for each side, alternates base and
# head runs through scripts/perf.ps1, and prints the perf-gate.mjs comparison of the medians.
# Run scripts/vm-setup.sh once first.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
[[ -f cache/vm-env.sh ]] && source cache/vm-env.sh
base_rev=${1:?base revision}; scenario=${2:?scenario}; pairs=${3:-3}; shift $(( $# < 3 ? $# : 3 ))
mods=("$@")
out="$root/cache/perf-ab/$(date +%Y%m%d-%H%M%S)"
base_tree="$root/cache/perf-ab-base"
mkdir -p "$out/base/bin" "$out/head/bin" "$out/base/mods" "$out/head/mods"

build_side() {  # <tree> <side>
  local tree=$1 side=$2
  (cd "$tree" && CARGO_TARGET_DIR="$root/cache/target-$side" \
    cargo build --manifest-path engine/Cargo.toml --profile pack -p pack-dev -p moddedmc-bot)
  cp "$root/cache/target-$side/pack/pack-dev" "$root/cache/target-$side/pack/moddedmc-bot" "$out/$side/bin/"
  for crate in "${mods[@]}"; do
    # The working tree's packer runs against either tree, so old revisions pack on Linux too.
    [[ $tree == "$root" ]] || cp "$root/scripts/pack-mod.ps1" "$tree/scripts/pack-mod.ps1"
    (cd "$tree" && CARGO_TARGET_DIR="$root/cache/target-$side" pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate "$crate" -OutDir "$out/$side/mods")
  done
  [[ $tree == "$root" ]] || git -C "$tree" checkout -q -- scripts/pack-mod.ps1
}

rm -rf "$base_tree"; git worktree prune
git worktree add -q --detach "$base_tree" "$base_rev"
git -C "$base_tree" submodule update -q --init --recursive
build_side "$base_tree" base
build_side "$root" head
base_commit=$(git rev-parse --short "$base_rev"); head_commit=$(git rev-parse --short HEAD)

run() {  # <side> <commit> <port>
  local args=(-Scenario "$scenario" -Port "$3" -Server "$out/$1/bin/pack-dev" -ServerCommit "$2"
              -BotExe "$out/$1/bin/moddedmc-bot" -Companion)
  ((${#mods[@]})) && args+=(-ModsDirectory "$out/$1/mods")
  pwsh -NoProfile -File scripts/perf.ps1 "${args[@]}" | tail -n1
}
bases=(); heads=(); port=26161
for ((i = 0; i < pairs; i++)); do
  bases+=("$(run base "$base_commit" $port)")
  heads+=("$(run head "$head_commit" $((port + 2)))")
  port=$((port + 4))
done
node scripts/perf-gate.mjs --base "${bases[@]}" --head "${heads[@]}" --report-only --summary-out "$out/summary.md"
cat "$out/summary.md"
git worktree remove --force "$base_tree"
echo "summaries: ${bases[*]} ${heads[*]}"
