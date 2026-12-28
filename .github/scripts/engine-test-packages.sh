#!/usr/bin/env bash
# Run from the engine workspace. Discovery errors must not become an empty test list.
set -euo pipefail

if ! metadata=$(cargo metadata --no-deps --format-version 1); then
  echo "Unable to discover engine workspace packages (cargo metadata)." >&2
  exit 1
fi
# Emit exactly one string, including the genuine empty array case. Reject a
# missing or malformed metadata document instead of reporting no test packages.
if ! records=$(jq -ers '
  if length != 1 or (.[0].packages | type) != "array" then
    error("expected one engine package metadata array")
  else .[0].packages end
  | map(
      if ((.name | type) != "string" or (.manifest_path | type) != "string") then
        error("invalid engine package metadata")
      elif (.name | test("^[A-Za-z0-9_-]+$") | not) or
           (.manifest_path | length) == 0 or (.manifest_path | test("[\\t\\r\\n]")) or
           (.manifest_path | contains("\u0000")) then
        error("invalid engine package name or manifest path")
      else "\(.name)\t\(.manifest_path)" end
    )
  | join("\n")
' <<< "$metadata"); then
  echo "Unable to decode engine workspace package metadata (jq)." >&2
  exit 1
fi

test_pkgs=()
if [[ -n "$records" ]]; then
  while IFS=$'\t' read -r name manifest; do
    if [[ "$manifest" != /* || ! -f "$manifest" || -L "$manifest" ]]; then
      echo "Invalid or unavailable manifest for engine package $name." >&2
      exit 1
    fi
    dir=$(dirname -- "$manifest")
    # Do not use grep -q: it can hide a later read error once a match is found.
    # Exit 1 means no matching test attribute; any other failure is not absence.
    if grep -rE -- '#\[([a-zA-Z0-9_]+::)?test\]' "$dir" >/dev/null; then
      test_pkgs+=("$name")
    else
      status=$?
      if (( status != 1 )); then
        echo "Unable to inspect engine tests for package $name (grep exit $status)." >&2
        exit "$status"
      fi
    fi
  done <<< "$records"
fi

if (( ${#test_pkgs[@]} > 0 )); then
  printf 'Selected engine test packages: %s\n' "${test_pkgs[*]}"
  args=()
  for pkg in "${test_pkgs[@]}"; do
    args+=(-p "$pkg")
  done
  cargo test "${args[@]}" --lib --bins --tests
else
  echo "No engine unit/integration tests present; skipping cargo test."
fi
