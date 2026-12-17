# gridflow-store-sqlite

SQLite implementation of the GridFlow `Store` trait, built on sqlx with compile-time checked queries.

## Changing SQL queries

Builds use the committed `.sqlx/` query data by default (`SQLX_OFFLINE=true` from the repo's `.cargo/config.toml`), so no database is needed to build or test. After editing a query or a migration, check it against a real database and regenerate the data. Run this inside `crates/store-sqlite` (Git Bash shown):

```sh
sqlx database create --database-url sqlite://dev.db
sqlx migrate run --database-url sqlite://dev.db
SQLX_OFFLINE=false cargo build -p gridflow-store-sqlite
cargo sqlx prepare --database-url "sqlite:$(pwd -W)/dev.db"
```

`dev.db` is gitignored. `prepare` needs an absolute `--database-url` because the CLI connects from this directory while rustc runs from the workspace root. The `.env` file holds the workspace-root-relative URL that the query macros use when `SQLX_OFFLINE=false`. Commit the updated `.sqlx/` files together with the change.
