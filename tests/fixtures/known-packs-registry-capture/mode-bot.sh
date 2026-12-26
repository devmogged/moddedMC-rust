#!/usr/bin/env bash
# Exact existing stock protocol bot, one private loopback scenario and explicit answer per name.
set -euo pipefail
: "${MATCHED_BOT:?exact owner-cache stock protocol bot required}"
: "${REGISTRY_PROBE_PORT:?one private loopback port required}"
[[ "$#" == 2 && "$REGISTRY_PROBE_PORT" =~ ^[1-9][0-9]{3,4}$ ]]
(( REGISTRY_PROBE_PORT >= 1024 && REGISTRY_PROBE_PORT <= 65535 ))
[[ "$1" == "127.0.0.1:$REGISTRY_PROBE_PORT" && "$MATCHED_BOT" = /* && -f "$MATCHED_BOT" && ! -L "$MATCHED_BOT" && -x "$MATCHED_BOT" ]]
case "$2" in
  ka_e1|ka_e2|kb_e1|kb_e2|kc_e1) export MODDEDMC_BOT_REGISTRY_CAPTURE=empty ;;
  ka_c1|ka_c2|kb_c1|kb_c2|kc_c1) export MODDEDMC_BOT_REGISTRY_CAPTURE=advertised-core ;;
  *) exit 2 ;;
esac
export MODDEDMC_BOT_CAPTURE=1 MODDEDMC_BOT_COMPANION=0
unset HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy MODDEDMC_BOT_COMPANION_FLAGS
export NO_PROXY=127.0.0.1 no_proxy=127.0.0.1
exec "$MATCHED_BOT" "$@"
