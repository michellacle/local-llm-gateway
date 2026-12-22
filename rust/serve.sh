#!/usr/bin/env bash
# Start local-llm-gateway with production config, exposed on all interfaces.
#
# Secrets are loaded at runtime from ~/.hermes/secrets (credential-handling
# convention: never inline keys in committable config).
#
# Usage:
#   ./serve.sh                      # production: 0.0.0.0:8080, gateway-config.json
#   LOCAL_LLM_GATEWAY_PORT=9999 ./serve.sh   # override port
set -euo pipefail
cd "$(dirname "$0")"

SECRETS="$HOME/.hermes/secrets/typesafe.env"
if [ -f "$SECRETS" ]; then
  set -a
  # shellcheck disable=SC1090
  . "$SECRETS"
  set +a
fi

export LOCAL_LLM_GATEWAY_CONFIG="${LOCAL_LLM_GATEWAY_CONFIG:-gateway-config.json}"
export LOCAL_LLM_GATEWAY_HOST="${LOCAL_LLM_GATEWAY_HOST:-0.0.0.0}"
export LOCAL_LLM_GATEWAY_PORT="${LOCAL_LLM_GATEWAY_PORT:-8080}"

mkdir -p logs
exec ./target/release/local-llm-gateway