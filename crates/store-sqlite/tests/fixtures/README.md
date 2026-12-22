# Upgrade fixtures

Databases written by the last build of an older schema, for the tests that upgrade them to the current one:

- `schema_11.sql`: a dump of the whole SQLite file, `_sqlx_migrations` included. It holds the quarter scenario of `crates/api/tests/common/scenario.rs`, plus a sale cancelled in April and a return by serial number.
- `schema_11_reports.json`: the nine JSON reports for 2027 that build gave for that database.
- `schema_12.sql`: the same kind of dump from the last schema-12 build. The quarter scenario, plus (in April) a return by serial number, a purchase discount on a unit with a serial number, a cancelled sale, a recipe, and two production orders, one of them cancelled.
- `schema_12_reports.json`: the nine JSON reports for 2027 that build gave for that database.

They are read by `crates/store-sqlite/tests/file_backed.rs` (rows and schema) and `crates/api/tests/migrate.rs` (reports).

## Rules

- The schema-11 files were generated with the code at commit `9dcb982`, the schema-12 ones at `1adb9e0`.
- Never regenerate a dump from newer code. Its value is that old code wrote it: newer code cannot write a file of an older schema, and a regenerated one would only prove that the new code agrees with itself.
- When a report gains a field, add only that new field to both `*_reports.json` files. Never change a value that is already there: if one differs, the upgrade or the report changed the owner's numbers, and that is what the test is for.
- A test that needs other rows changes them with SQL after loading the dump, as `vary_schema_11_rows` in `file_backed.rs` does.
