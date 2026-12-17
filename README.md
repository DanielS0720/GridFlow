# GridFlow

GridFlow is an open-source business accounting tool covering sales, purchases, expenses, inventory, production and fixed assets, with corporate-style reports. It is under construction and not ready for use yet. Run the test suite with `cargo test --workspace`.

Leer en español: [README.es.md](README.es.md)

## Run the API locally

```sh
cargo run -p gridflow-api
```

Then open <http://127.0.0.1:8080/docs> for the interactive API documentation. By default the API stores its data in `gridflow.db` (SQLite) in the current directory; set `GRIDFLOW_DATABASE_URL` to a `postgres://` URL to use PostgreSQL and `GRIDFLOW_BIND` to change the address.

## Exchange-rate suggestions (Banxico)

`GET /api/v1/exchange-rates/suggested?currency=USD&date=YYYY-MM-DD` suggests the USD exchange rate for a day: the FIX that Banxico (the Bank of Mexico) published for it, or the last one published before it when the day is not a business day. It only works when the business's base currency is MXN and only for USD. The suggestion is optional: operations always take the `rate` you send, so you can enter it by hand.

To turn it on you need a free Banxico SIE API token:

1. Request one at <https://www.banxico.org.mx/SieAPIRest/service/v1/token> (the page asks you to type a security code, then gives you the token).
2. Set it in the environment of the API: `GRIDFLOW_BANXICO_TOKEN=<your token>`.
3. Optionally set `GRIDFLOW_BANXICO_URL` to use another server (it defaults to `https://www.banxico.org.mx/SieAPIRest/service/v1`).

Without a token the endpoint answers `409 fx_source_disabled`; if Banxico cannot be reached or answers with an error it answers `502 fx_source_error`. The token is never written to the logs or returned by the API.

## Local CI (Docker)

```sh
docker compose -f docker-compose.ci.yml run --rm ci
```

This runs the Linux checks of GitHub Actions against a throwaway PostgreSQL 17 container, and needs only Docker: format check, clippy and the full test suite (`scripts/ci.sh`, the `test-linux` job), plus the freshness check of the committed `.sqlx/` query data (`scripts/sqlx-check.sh`, part of the `lint` job). It does not cover the Windows and macOS legs (`test-desktop-os`). Use it when GitHub Actions is unavailable. When you are done, `docker compose -f docker-compose.ci.yml down` stops the database; add `-v` to also drop the cached volumes (build output, dependencies, sqlx-cli and the Rust toolchain, which is installed again on the next run, so that is also how you pick up a newer stable Rust).

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
