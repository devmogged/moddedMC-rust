#!/usr/bin/env bash
# Only the three isolated test players have explicit client locale settings.
set -euo pipefail
: "${MATCHED_BOT:?provide the exact paired headless Java protocol bot}"
case "${2:-}" in
  # The release supplies es_es titles and prose, which would mask the missing-field controls.
  cote) export MODDEDMC_BOT_LOCALE=es_419 ;;
  cedar) export MODDEDMC_BOT_LOCALE=en_us ;;
  pine) export MODDEDMC_BOT_LOCALE=fr_ca ;;
  *) exit 2 ;;
esac
exec "$MATCHED_BOT" "$@"
