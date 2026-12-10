#!/usr/bin/env bash
# Downloads prebuilt Linux pack-dev and moddedmc-bot for a revision instead of building the engine.
#   scripts/vm-binaries.sh <rev> <out-dir>      # exit 1 when no prebuilt binaries match <rev>
# CI (perf-gate.yml, "Publish Linux binaries") uploads them for every main commit that changes the
# engine or api inputs. A revision matches the newest such commit in its history when the build
# inputs are unchanged since then, so mod-only commits reuse it.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
rev=${1:?revision}; out=${2:?output directory}
inputs=(engine api Cargo.toml rust-toolchain.toml)
[[ $(git rev-parse --is-shallow-repository) == true ]] && git fetch -q --filter=blob:none --unshallow origin
commit=$(git log -1 --format=%H "$rev" -- "${inputs[@]}")
[[ -n $commit ]] || exit 1
url="https://github.com/devmogged/moddedMC-rust/releases/download/linux-binaries/linux-x86_64-$commit.tar.gz"
mkdir -p "$out"
if ! curl -fsSL --retry 3 "$url" | tar -xz -C "$out"; then
  echo "no prebuilt binaries for ${commit:0:10} (the build inputs $rev uses)" >&2
  exit 1
fi
echo "prebuilt binaries for ${commit:0:10} in $out"
