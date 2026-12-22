# Upgrade fixtures

A database written by the last schema-11 build, for the tests that upgrade it to the current schema:

- `schema_11.sql`: a dump of the whole SQLite file, `_sqlx_migrations` included. It holds the quarter scenario of `crates/api/tests/common/scenario.rs`, plus a sale cancelled in April and a return by serial number.
- `schema_11_reports.json`: the nine JSON reports for 2027 that build gave for that database.

They are read by `crates/store-sqlite/tests/file_backed.rs` (rows and schema) and `crates/api/tests/migrate.rs` (reports).

## Rules

- Both files were generated with the code at commit `9dcb982`.
- Never regenerate `schema_11.sql` from newer code. Its value is that old code wrote it: newer code cannot write a schema-11 file, and a regenerated one would only prove that the new code agrees with itself.
- When a report gains a field, add only that new field to `schema_11_reports.json`. Never change a value that is already there: if one differs, the upgrade or the report changed the owner's numbers, and that is what the test is for.
- A test that needs other rows changes them with SQL after loading the dump, as `vary_schema_11_rows` in `file_backed.rs` does.
