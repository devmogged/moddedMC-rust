#!/usr/bin/env bash
# Prepares a fresh Linux machine (a cloud agent VM or CI box) to build, run and benchmark the server.
# Sized for small VMs (2 cores, 8 GB RAM, ~8 GB free disk): one target dir under cache/, no
# incremental cache, two build jobs. A pack build of pack-dev and the bot fits in that budget.
#   scripts/vm-setup.sh            # tools, submodules, the 26.3 server jar
#   scripts/vm-setup.sh --build    # also puts pack-dev and moddedmc-bot in cache/bin: CI's prebuilt
#                                  # binaries when they match HEAD (seconds), else a local build
#   scripts/vm-setup.sh --recover PLAN --cache /absolute/owned/path [--prepare|--build]
#                       # exact checkpoint recovery; no gameplay or publication
# Then: source cache/vm-env.sh (legacy) or the verified recovery receipt's env path
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
if [[ ${1:-} == --recover ]]; then
  shift
  command -v python3 >/dev/null 2>&1 || { echo "Recovery requires Python 3 with safe tar support." >&2; exit 1; }
  exec python3 "$root/scripts/vm-recovery.py" "$@"
fi
MC_VERSION=26.3  # Keep in sync with pumpkin-data/build.rs.
PWSH_VERSION=7.4.6

need() { command -v "$1" >/dev/null 2>&1; }
apt_install() {
  if need apt-get; then
    local sudo=""; [[ $(id -u) -ne 0 ]] && sudo=sudo
    $sudo apt-get update -qq && $sudo apt-get install -y -qq "$@"
  else
    echo "missing: $* (no apt-get; install them yourself)" >&2; exit 1
  fi
}

for tool in curl jq git unzip; do need "$tool" || apt_install "$tool"; done
need cc || apt_install build-essential
need node || apt_install nodejs
need perf || apt_install linux-perf || apt_install linux-tools-generic || true  # Debian, Ubuntu
if ! need cargo; then
  curl -fsSL https://sh.rustup.rs | sh -s -- -y --default-toolchain none --profile minimal
  # shellcheck disable=SC1091
  source "$HOME/.cargo/env"
fi
if ! need pwsh; then
  arch=$(uname -m); [[ $arch == aarch64 ]] && arch=arm64 || arch=x64
  dir="$HOME/.local/powershell"
  mkdir -p "$dir" "$HOME/.local/bin"
  curl -fsSL "https://github.com/PowerShell/PowerShell/releases/download/v$PWSH_VERSION/powershell-$PWSH_VERSION-linux-$arch.tar.gz" | tar -xz -C "$dir"
  chmod +x "$dir/pwsh"
  ln -sf "$dir/pwsh" "$HOME/.local/bin/pwsh"
  export PATH="$HOME/.local/bin:$PATH"
fi

git submodule update --init --recursive --depth 1

jar="$root/cache/mc-$MC_VERSION/server.jar"
if [[ ! -f "$jar" ]]; then
  (
    mkdir -p "$(dirname "$jar")"
    manifest=$(curl -fsSL --retry 3 https://piston-meta.mojang.com/mc/game/version_manifest_v2.json)
    version_url=$(jq -er --arg v "$MC_VERSION" '.versions[] | select(.id == $v) | .url' <<< "$manifest")
    metadata=$(curl -fsSL --retry 3 "$version_url")
    server_url=$(jq -er '.downloads.server.url' <<< "$metadata")
    server_sha1=$(jq -er '.downloads.server.sha1' <<< "$metadata")
    # Never leave a partial or unverified file at the reusable cache path.
    staged=$(mktemp "$jar.download.XXXXXX")
    trap 'rm -f -- "$staged"' EXIT
    curl -fsSL --retry 3 "$server_url" -o "$staged"
    printf '%s  %s\n' "$server_sha1" "$staged" | sha1sum --check --quiet
    mv -T -- "$staged" "$jar"
  )
fi

cat > cache/vm-env.sh <<EOF
export PATH="\$HOME/.local/bin:\$HOME/.cargo/bin:\$PATH"
export PUMPKIN_MINECRAFT_SERVER_JAR="$jar"
export CARGO_TARGET_DIR="$root/cache/target"
export CARGO_INCREMENTAL=0
export CARGO_PROFILE_PACK_INCREMENTAL=false
export CARGO_BUILD_JOBS=\${CARGO_BUILD_JOBS:-2}
EOF
# shellcheck disable=SC1091
source cache/vm-env.sh

if [[ ${1:-} == --build ]]; then
  if ! scripts/vm-binaries.sh HEAD cache/bin; then
    cargo build --manifest-path engine/Cargo.toml --profile pack -p pack-dev -p moddedmc-bot
    mkdir -p cache/bin
    cp "$CARGO_TARGET_DIR/pack/pack-dev" "$CARGO_TARGET_DIR/pack/moddedmc-bot" cache/bin/
  fi
fi
echo "ready: source cache/vm-env.sh"
