#!/usr/bin/env bash

# Source this before switching revisions so a cold baseline can use its own server jar.
fetch_minecraft_server() {
  local version="$1" jar manifest version_url metadata server_url server_sha1
  jar="$GITHUB_WORKSPACE/cache/mc-$version/server.jar"
  if [[ ! -f "$jar" ]]; then
    mkdir -p "$(dirname "$jar")"
    manifest=$(curl -fsSL --retry 3 https://piston-meta.mojang.com/mc/game/version_manifest_v2.json)
    version_url=$(jq -er --arg version "$version" '.versions[] | select(.id == $version) | .url' <<< "$manifest")
    metadata=$(curl -fsSL --retry 3 "$version_url")
    server_url=$(jq -er '.downloads.server.url' <<< "$metadata")
    server_sha1=$(jq -er '.downloads.server.sha1' <<< "$metadata")
    curl -fsSL --retry 3 "$server_url" -o "$jar"
    printf '%s  %s\n' "$server_sha1" "$jar" | sha1sum --check
  fi
  export PUMPKIN_MINECRAFT_SERVER_JAR="$jar"
}
