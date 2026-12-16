#!/usr/bin/env bash
# Interleaved A/B benchmark of HEAD against a base revision, on this machine (Linux).
#   scripts/perf-ab.sh <base-rev> <scenario> [pairs=3] [mod crates...]
#   scripts/perf-ab.sh origin/main tests/bench/p1-create-factory-304.txt 3 create
# When HEAD changes only mods, both sides share one server binary, downloaded prebuilt when CI has
# it (scripts/vm-binaries.sh), and only the mods are built: about a minute. When the engine or api
# changed, both sides build here with the same settings, in this checkout and one target dir.
# Then base and head run alternately through scripts/perf.ps1 and perf-gate.mjs compares them.
# Commit your work first. Run scripts/vm-setup.sh once first.
# PERF_AB_BASE_ENGINE=<mmc-engine revision> runs the base side with its engine/pumpkin moved to that
# revision, so an engine change is compared with the engine it started from, not main's older pin.
# PERF_AB_KEEP=1 keeps each run's world and packed mods; by default only logs and summaries stay.
# PERF_AB_BASE_ENGINE=fork-point picks where HEAD's engine pin left mmc-engine's moddedmc branch.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
[[ -f cache/vm-env.sh ]] && source cache/vm-env.sh
base_rev=${1:?base revision}; scenario=${2:?scenario}; pairs=${3:-3}; shift $(( $# < 3 ? $# : 3 ))
mods=("$@")
if [[ -n $(git status --porcelain --untracked-files=no) ]]; then
  echo "commit or stash your changes first: perf-ab.sh checks out the base revision" >&2; exit 1
fi
inputs=(engine api Cargo.toml rust-toolchain.toml)
if [[ -n ${PERF_AB_BASE_ENGINE:-} ]]; then
  engine=engine/pumpkin
  git submodule update -q --init --depth 1 "$engine"
  if [[ $PERF_AB_BASE_ENGINE == fork-point ]]; then
    pin=$(git rev-parse "HEAD:$engine")
    git -C "$engine" fetch -q --depth 500 origin moddedmc "$pin"
    engine_rev=$(git -C "$engine" merge-base FETCH_HEAD "$pin") \
      || { echo "HEAD's engine pin is not within 500 commits of mmc-engine moddedmc; pass a revision" >&2; exit 1; }
  else
    git -C "$engine" fetch -q --depth 1 origin "$PERF_AB_BASE_ENGINE"
    engine_rev=$(git -C "$engine" rev-parse FETCH_HEAD)
  fi
  # A fixed date and author keep the commit id stable, so PERF_AB_BIN_CACHE reuses its build.
  index=$(mktemp -u)
  GIT_INDEX_FILE=$index git read-tree "$base_rev"
  GIT_INDEX_FILE=$index git update-index --cacheinfo "160000,$engine_rev,$engine"
  tree=$(GIT_INDEX_FILE=$index git write-tree); rm -f "$index"
  base_label=$base_rev when=$(git log -1 --format=%cI "$base_rev")
  base_rev=$(GIT_AUTHOR_NAME=perf-ab GIT_AUTHOR_EMAIL=perf-ab@localhost GIT_AUTHOR_DATE=$when \
    GIT_COMMITTER_NAME=perf-ab GIT_COMMITTER_EMAIL=perf-ab@localhost GIT_COMMITTER_DATE=$when \
    git commit-tree "$tree" -p "$base_rev" -m "perf-ab base with engine $engine_rev")
  echo "base: $base_label with engine/pumpkin at ${engine_rev:0:10} ($PERF_AB_BASE_ENGINE)"
fi
head_ref=$(git symbolic-ref -q --short HEAD || git rev-parse HEAD)
base_commit=$(git rev-parse --short "$base_rev"); head_commit=$(git rev-parse --short HEAD)
out="$root/cache/perf-ab/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$out/base/mods" "$out/head/mods"
packer="$out/pack-mod.ps1"
cp scripts/pack-mod.ps1 "$packer"  # HEAD's packer also packs older revisions on Linux.

build_server() {  # <dir>
  git submodule update -q --init --recursive --depth 1
  # PERF_AB_BIN_CACHE keeps built servers by the last commit that touched a build input, so a run
  # against the same base revision as an earlier one skips rebuilding it.
  local key cached
  key=$(git log -1 --format=%H HEAD -- "${inputs[@]}")
  cached=${PERF_AB_BIN_CACHE:+$PERF_AB_BIN_CACHE/$key}
  mkdir -p "$1"
  if [[ -n $cached && -x $cached/pack-dev && -x $cached/moddedmc-bot ]]; then
    echo "server for ${key:0:10} from $PERF_AB_BIN_CACHE"
    cp "$cached/pack-dev" "$cached/moddedmc-bot" "$1/"
    return
  fi
  cargo build --manifest-path engine/Cargo.toml --profile pack -p pack-dev -p moddedmc-bot
  local target=${CARGO_TARGET_DIR:-engine/target}
  cp "$target/pack/pack-dev" "$target/pack/moddedmc-bot" "$1/"
  if [[ -n $cached ]]; then
    mkdir -p "$cached" && cp "$1/pack-dev" "$1/moddedmc-bot" "$cached/"
    # Keep the newest 8 builds (about 2 GB).
    ls -1dt "$PERF_AB_BIN_CACHE"/*/ | tail -n +9 | xargs -r rm -rf
  fi
}
pack_mods() {  # <side>
  for crate in "${mods[@]}"; do
    cp "$packer" scripts/pack-mod.ps1
    pwsh -NoProfile -File scripts/pack-mod.ps1 -Crate "$crate" -OutDir "$out/$1/mods"
    git checkout -q -- scripts/pack-mod.ps1
  done
}

trap 'git checkout -q "$head_ref" && git submodule update -q --init --recursive --depth 1' EXIT
if git diff --quiet "$base_rev" HEAD -- "${inputs[@]}"; then
  echo "only mods changed: one server binary for both sides"
  scripts/vm-binaries.sh "$base_rev" "$out/server" || build_server "$out/server"
  base_bin=$out/server; head_bin=$out/server
  pack_mods head  # head first: a change that doesn't build fails before the base side costs anything
  git -c advice.detachedHead=false checkout -q "$base_rev"; pack_mods base
  git checkout -q "$head_ref"
else
  echo "engine or api changed: building both sides here"
  build_server "$out/head/bin"; pack_mods head  # head first, as above
  git -c advice.detachedHead=false checkout -q "$base_rev"; build_server "$out/base/bin"; pack_mods base
  git checkout -q "$head_ref"
  base_bin=$out/base/bin; head_bin=$out/head/bin
fi

run() {  # <side> <bin> <commit> <port>
  local args=(-Scenario "$scenario" -Port "$4" -Server "$2/pack-dev" -ServerCommit "$3"
              -BotExe "$2/moddedmc-bot" -Companion)
  ((${#mods[@]})) && args+=(-ModsDirectory "$out/$1/mods")
  if [[ -n ${PERF_AB_KEEP:-} ]]; then args+=(-Keep); fi
  pwsh -NoProfile -File scripts/perf.ps1 "${args[@]}" | tail -n1
}
bases=(); heads=(); port=26161
for ((i = 0; i < pairs; i++)); do
  bases+=("$(run base "$base_bin" "$base_commit" $port)")
  heads+=("$(run head "$head_bin" "$head_commit" $((port + 2)))")
  port=$((port + 4))
done
node scripts/perf-gate.mjs --base "${bases[@]}" --head "${heads[@]}" --report-only --partial --summary-out "$out/summary.md"
cat "$out/summary.md"
echo "summaries: ${bases[*]} ${heads[*]}"
# The packed mods are rebuilt on every run; keep them only when asked.
[[ -n ${PERF_AB_KEEP:-} ]] || rm -rf "$out/base/mods" "$out/head/mods" "$packer"
