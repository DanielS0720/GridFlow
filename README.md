# GridFlow

GridFlow is an open-source business accounting tool covering sales, purchases, expenses, inventory, production and fixed assets, with corporate-style reports. It is under construction and not ready for use yet. Run the test suite with `cargo test --workspace`.

Leer en español: [README.es.md](README.es.md)

## Run the API locally

```sh
cargo run -p gridflow-api
```

Then open <http://127.0.0.1:8080/docs> for the interactive API documentation. By default the API stores its data in `gridflow.db` (SQLite) in the current directory; set `GRIDFLOW_DATABASE_URL` to a `postgres://` URL to use PostgreSQL and `GRIDFLOW_BIND` to change the address.

## Local CI (Docker)

```sh
docker compose -f docker-compose.ci.yml run --rm ci
```

This runs the same checks as GitHub Actions (`scripts/ci.sh`: format check, clippy and the full test suite) against a throwaway PostgreSQL 17 container, and needs only Docker. Use it when GitHub Actions is unavailable. When you are done, `docker compose -f docker-compose.ci.yml down` stops the database; add `-v` to also drop the cached build volumes.

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
