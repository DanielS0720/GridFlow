#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

sqlx_cli_version=0.9.1
pg_url=${SQLX_CHECK_PG_URL:-postgres://gridflow:gridflow@127.0.0.1:5432/gridflow_dev}
sqlite_file=${SQLX_CHECK_SQLITE_FILE:-$PWD/crates/store-sqlite/dev.db}

if [[ "$(sqlx --version 2>/dev/null || true)" != "sqlx-cli $sqlx_cli_version" ]] || ! command -v cargo-sqlx >/dev/null; then
  cargo install --locked sqlx-cli --version "$sqlx_cli_version" --no-default-features --features sqlite,postgres,rustls
fi

export SQLX_OFFLINE=false

(
  cd crates/store-postgres
  export DATABASE_URL=$pg_url
  sqlx database create
  sqlx migrate run
  cargo sqlx prepare --check
)

(
  cd crates/store-sqlite
  sqlx database create --database-url "sqlite:$sqlite_file"
  sqlx migrate run --database-url "sqlite:$sqlite_file"
  cargo sqlx prepare --check --database-url "sqlite:$sqlite_file"
)
