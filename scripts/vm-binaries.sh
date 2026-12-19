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
shallow=$(git rev-parse --is-shallow-repository)
commit=$(git log -1 --format=%H "$rev" -- "${inputs[@]}")
[[ -n $commit ]] || exit 1

# Check the published digest before opening an archive. The GitHub release is
# rolling: a missing or replaced asset is a cache miss, not a usable build.
fail() { echo "no verified prebuilt binaries for $commit: $*" >&2; exit 1; }
# Bound total wall time, including HTTP retries and any optional history fetch.
run_bounded() {
  local purpose=$1 seconds=$2 status=0
  shift 2
  timeout --kill-after=5s "${seconds}s" "$@" || status=$?
  case $status in
    0) return 0 ;;
    124) fail "$purpose timed out (${seconds}s network limit)" ;;
    *) fail "$purpose failed (exit $status, ${seconds}s network limit)" ;;
  esac
}
fetch_bounded() {
  local purpose=$1 seconds=$2
  shift 2
  run_bounded "$purpose" "$seconds" curl -fsSL --connect-timeout 10 --retry 3 "$@"
}
release="https://api.github.com/repos/devmogged/moddedMC-rust/releases/tags/linux-binaries"
release_json=$(fetch_bounded 'release metadata' 45 "$release")
select_asset() {
  local metadata
  asset="linux-x86_64-$commit.tar.gz"
  url="https://github.com/devmogged/moddedMC-rust/releases/download/linux-binaries/$asset"
  metadata=$(jq -er --arg name "$asset" --arg url "$url" '
    select(.tag_name == "linux-binaries" and .draft == false and (.assets | type) == "array")
    | [.assets[] | select(.name == $name)]
    | if length == 0 then "missing"
      else select(length == 1) | .[0]
        | select(.state == "uploaded" and .browser_download_url == $url)
        | select((.size | type) == "number" and .size > 0 and (.digest | test("^sha256:[0-9a-f]{64}$")))
        | [.size, .digest[7:]] | @tsv
      end' <<< "$release_json") || fail 'missing or invalid release metadata'
  [[ "$metadata" != missing ]] || return 1
  read -r size digest <<< "$metadata"
}

# A shallow boundary may already have an official build of the same inputs.
# Ask for full history only when the candidate truly has no published asset;
# malformed or mismatched provenance is not a reason to try another candidate.
if ! select_asset; then
  [[ "$shallow" == true ]] || fail 'matching release asset not found'
  run_bounded 'shallow history fetch' 120 git fetch -q --filter=blob:none --unshallow origin
  commit=$(git log -1 --format=%H "$rev" -- "${inputs[@]}")
  [[ -n $commit ]] || exit 1
  select_asset || fail 'matching release asset not found'
fi
# Compare raw tree objects, including the engine subtree's gitlink. Ignore
# user diff/submodule settings and avoid opening any working-tree files.
published_inputs=$(git ls-tree "$commit" -- "${inputs[@]}") || fail 'could not read published build inputs'
requested_inputs=$(git ls-tree "$rev" -- "${inputs[@]}") || fail 'could not read requested build inputs'
[[ -n "$published_inputs" && "$published_inputs" == "$requested_inputs" ]] ||
  fail 'published build inputs differ from the requested revision'

[[ ! -L "$out" ]] || fail 'output directory is a symlink'
mkdir -p -- "$out"
stage=$(mktemp -d -- "$out/.vm-binaries.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
archive="$stage/archive.tgz"
fetch_bounded 'archive download' 120 --max-filesize "$size" "$url" > "$archive"
[[ $(stat -c %s -- "$archive") == "$size" ]] || fail 'size mismatch'
actual=$(sha256sum < "$archive")
[[ ${actual%% *} == "$digest" ]] || fail 'SHA-256 mismatch'

# GNU tar's numeric listing has six fields for the fixed names CI publishes.
# Reject links, directories, unexpected or repeated paths before extraction.
LC_ALL=C tar -tvzf "$archive" --numeric-owner --quoting-style=escape | awk '
  NF != 6 || $1 !~ /^-/ || $3 <= 0 || ++seen[$6] != 1 { exit 1 }
  END { if (NR != 3 || !seen["pack-dev"] || !seen["moddedmc-bot"] || !seen["commit.txt"]) exit 1 }
' || fail 'unexpected archive members'
members=(pack-dev moddedmc-bot commit.txt)
tar -xzf "$archive" --no-same-owner --no-same-permissions -C "$stage" -- "${members[@]}" || fail 'extraction failed'
cmp -s "$stage/commit.txt" <(printf '%s\n' "$commit") || fail 'wrong build revision'
[[ -x "$stage/pack-dev" && -x "$stage/moddedmc-bot" ]] || fail 'non-executable program'

# Serialize publishers, not downloads. Remove the old marker first and publish
# the new one last, so an interrupted update cannot claim a complete pair.
exec 9<"$out"
flock -x 9
for name in "${members[@]}"; do
  [[ ! -L "$out/$name" && ( ! -e "$out/$name" || -f "$out/$name" ) ]] || fail "unsafe output: $name"
done
if [[ -f "$out/commit.txt" ]]; then mv -T -- "$out/commit.txt" "$stage/prior"; fi
for name in "${members[@]}"; do mv -T -- "$stage/$name" "$out/$name"; done
echo "prebuilt binaries for $commit in $out"
