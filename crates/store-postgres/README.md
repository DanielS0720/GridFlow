# gridflow-store-postgres

PostgreSQL implementation of the GridFlow `Store` trait, built on sqlx with compile-time checked queries.

## Local database

From the repository root:

```sh
docker compose -f docker-compose.dev.yml up -d --wait
```

This starts PostgreSQL 17 on `127.0.0.1:5432` (user, password and database `gridflow`). Create the development database once; the `.env` file in this crate points the query macros and `sqlx` at it:

```sh
cd crates/store-postgres
sqlx database create
sqlx migrate run
```

## Running the tests

The contract test needs a server where it may create databases. It makes one throwaway database named `gridflow_test_<uuid>` per check and drops them all at the end:

```sh
GRIDFLOW_TEST_PG_URL=postgres://gridflow:gridflow@127.0.0.1:5432/postgres cargo test -p gridflow-store-postgres
```

The API tests (`cargo test -p gridflow-api`) read the same variable: every API flow test runs on SQLite and, when the variable is set, again on a throwaway PostgreSQL database per test app. With `GRIDFLOW_REQUIRE_PG=1` they fail instead of skipping PostgreSQL when it is unset.

Use `127.0.0.1` rather than `localhost` in these URLs. On Windows `localhost` tries `::1` first, and the closed port there costs about two seconds per connection.

Without `GRIDFLOW_TEST_PG_URL` the test prints `skipping: GRIDFLOW_TEST_PG_URL not set` and passes, except when `CI=true`, where it fails so CI can never skip it silently.

## Changing SQL queries

Builds use the committed `.sqlx/` query data by default (`SQLX_OFFLINE=true` from the repo's `.cargo/config.toml`), so no database is needed to build. After editing a query or a migration, check it against a real database and regenerate the data. Run this inside `crates/store-postgres` with the compose database up (Git Bash shown):

```sh
sqlx database create
sqlx migrate run
SQLX_OFFLINE=false cargo build -p gridflow-store-postgres
cargo sqlx prepare
```

Commit the updated `.sqlx/` files together with the change.

## Concurrency

`initialize` takes `LOCK TABLE users IN SHARE ROW EXCLUSIVE MODE` before it checks for users, so of two concurrent calls the second waits and then sees the first one's user. `update_user` locks the target and every active owner with one `SELECT ... ORDER BY id FOR NO KEY UPDATE`, so concurrent changes queue in the same order (no deadlocks) and the last-owner count is taken over rows nobody else can change. Both run at READ COMMITTED regardless of the server default.

`Store::begin` returns a `StoreTx` that also runs at READ COMMITTED. Its lock methods take row locks in one global order (settings row, operations, products, open items, fixed assets; ascending id within each kind) so concurrent operations queue instead of deadlocking. `lock_products` is one `SELECT ... WHERE id = ANY($1) ORDER BY id FOR UPDATE`, so a batch of products is always locked in id order. `settings_for_posting` holds the settings row `FOR SHARE` and `lock_settings` holds it `FOR UPDATE`, so a period close waits for postings in flight and postings that start after it see the new `closed_through`.

`put_recipe` and `delete_recipe` also run at READ COMMITTED. They lock the products they name with one `SELECT ... ORDER BY id FOR KEY SHARE` and then the recipe row, before touching its lines. Two writes of one recipe queue on that row; a recipe write and a transaction that holds `lock_products` on any of the same products wait for each other.

## Upgrading

The server applies pending migrations when it connects, and PostgreSQL has no automatic backup (SQLite does). Before upgrading an existing database to a new GridFlow version, take a dump:

```sh
pg_dump --format=custom --file=gridflow-before-upgrade.dump "$DATABASE_URL"
```

Restore it with `pg_restore --clean --dbname "$DATABASE_URL" gridflow-before-upgrade.dump` if the upgrade has to be rolled back.
