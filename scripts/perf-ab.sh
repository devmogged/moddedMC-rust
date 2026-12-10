#!/usr/bin/env bash
# Interleaved A/B benchmark of HEAD against a base revision, on this machine (Linux).
#   scripts/perf-ab.sh <base-rev> <scenario> [pairs=3] [mod crates...]
#   scripts/perf-ab.sh origin/main tests/bench/p1-create-factory-304.txt 3 create
# Builds base, then HEAD, in this checkout and one target dir (only changed crates rebuild, so it
# fits a small VM), packs the listed mods for each side, alternates base and head runs through
# scripts/perf.ps1, and prints the perf-gate.mjs comparison. Commit your work first.
# Run scripts/vm-setup.sh once first.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
[[ -f cache/vm-env.sh ]] && source cache/vm-env.sh
base_rev=${1:?base revision}; scenario=${2:?scenario}; pairs=${3:-3}; shift $(( $# < 3 ? $# : 3 ))
mods=("$@")
if [[ -n $(git status --porcelain --untracked-files=no) ]]; then
  echo "commit or stash your changes first: perf-ab.sh checks out the base revision" >&2; exit 1
fi
head_ref=$(git symbolic-ref -q --short HEAD || git rev-parse HEAD)
base_commit=$(git rev-parse --short "$base_rev"); head_commit=$(git rev-parse --short HEAD)
out="$root/cache/perf-ab/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$out"
packer="$out/pack-mod.ps1"
cp scripts/pack-mod.ps1 "$packer"  # HEAD's packer also packs older revisions on Linux.

build_side() {  # <side>
  git submodule update -q --init --recursive
  cargo build --manifest-path engine/Cargo.toml --profile pack -p pack-dev -p moddedmc-bot
  local target=${CARGO_TARGET_DIR:-engine/target}
  mkdir -p "$out/$1/bin" "$out/$1/mods"
  cp "$target/pack/pack-dev" "$target/pack/moddedmc-bot" "$out/$1/bin/"
  for crate in "${mods[@]}"; do
    cp "$packer" scripts/pack-mod.ps1
    pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate "$crate" -OutDir "$out/$1/mods"
    git checkout -q -- scripts/pack-mod.ps1
  done
}
trap 'git checkout -q "$head_ref" && git submodule update -q --init --recursive' EXIT
git -c advice.detachedHead=false checkout -q "$base_rev"
build_side base
git checkout -q "$head_ref"
build_side head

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
echo "summaries: ${bases[*]} ${heads[*]}"
