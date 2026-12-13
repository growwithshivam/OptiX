#!/usr/bin/env bash
# Generate a local .env with random dev secrets (idempotent: keeps an existing .env).
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -f .env ]]; then
  echo ".env already exists; leaving it untouched"
  exit 0
fi
rnd() { head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n'; }
pg=$(rnd)
sed -e "s|^POSTGRES_PASSWORD=.*|POSTGRES_PASSWORD=$pg|" \
    -e "s|^DATABASE_URL=.*|DATABASE_URL=postgres://contentos:$pg@localhost:55432/contentos|" \
    -e "s|^INTERNAL_WORKER_TOKEN=.*|INTERNAL_WORKER_TOKEN=$(rnd)|" \
    -e "s|^SESSION_SECRET=.*|SESSION_SECRET=$(rnd)|" \
    -e "s|^DEV_API_TOKEN=.*|DEV_API_TOKEN=dev-$(rnd)|" \
    -e "s|^S3_SECRET_KEY=.*|S3_SECRET_KEY=$(rnd)|" \
    .env.example > .env
chmod 600 .env
echo "wrote .env (dev API token is DEV_API_TOKEN inside it)"
