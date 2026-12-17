# GridFlow Phase 1 — Foundations Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Cargo workspace with the accounting core (money, currencies, exchange rates, VAT lines, double-entry journal), a storage contract with SQLite and PostgreSQL implementations proven by one shared test suite, and an Axum API with first-run setup, login sessions, user/role management and OpenAPI docs, all green in CI.

**Architecture:** `gridflow-core` is pure domain logic (no I/O). `gridflow-store` defines the async `Store` trait, its row types and a reusable contract test suite; `gridflow-store-sqlite` and `gridflow-store-postgres` implement it with SQLx compile-time-checked queries (one engine per crate, because SQLx macros check against one database per crate). `gridflow-api` is an Axum app that receives an `Arc<dyn Store>` chosen from the database URL scheme.

**Tech Stack:** Rust (edition 2024, stable), Tokio, Axum 0.8, SQLx 0.8 (sqlite / postgres, migrate, uuid, chrono, runtime-tokio, tls-rustls), rust_decimal, uuid (v7), chrono, argon2, sha2, rand, base64, utoipa 5 + utoipa-scalar, thiserror 2, async-trait, serde, tracing. Before adding each dependency, check its current version with `npx ctx7@latest` and use the newest release compatible with the versions above.

**Spec:** `docs/superpowers/specs/2026-12-16-gridflow-design.md` (written in Spanish; sections cited as §N).

## Global Constraints

- All code, identifiers, comments, commit messages, API docs and API error messages in **English** (§10, §13).
- Money is **never** a float: amounts are `i64` in the currency's minor unit; exchange rates are `i64` with **6 implied decimals**; intermediate math uses `rust_decimal` (§7.1).
- Rounding rule everywhere: half away from zero (`RoundingStrategy::MidpointAwayFromZero`), applied per line (§7.1).
- IDs are **UUID v7** (`Uuid::now_v7()`).
- `gridflow-core` must not depend on SQLx, Axum, Tokio or any I/O crate.
- Passwords hashed with **Argon2id**; session tokens are opaque random values whose **SHA-256 hash** is stored, never the raw token (§6).
- Roles: `owner`, `bookkeeper` (capturista), `viewer` (lector) (§6).
- One installation = one business (§3).
- API routes under `/api/v1`; OpenAPI UI at `/docs`; errors as JSON `{"code": "...", "message": "..."}` (§10).
- Default bind address `127.0.0.1:8080` (§5.1: local mode listens only on loopback).
- License: dual MIT + Apache-2.0 on every crate (`license = "MIT OR Apache-2.0"`) (§13).
- Every store behaviour is tested by the shared contract suite against **both** SQLite and PostgreSQL (§9).
- **Branching (§17):** each task is done on `feature/p1-tNN-<slug>` branched from `develop`, merged back by PR. Never commit to `main`. The commit steps below happen on the feature branch. Merge to `develop` only when CI (or the local Docker CI, see Task 13) is green and a reviewer agent approved.
- **Agent loop (§17):** follow `AGENTS.md`. Stop and ask the owner instead of guessing on any architecture decision not settled in the spec or this plan.
- **E2E/integration tests (§17):** no comments in E2E test files; the full test run must stay under 15 minutes.

## Review Focus

1. **Login with unknown username vs. wrong password** → identical `401 invalid_credentials` response, and the unknown-user path still runs an Argon2 verification (against a fixed dummy hash) so timing does not reveal which usernames exist. Test in Task 11.
2. **Deactivating a user or changing their role** → all of that user's sessions are revoked at once; their old token gets `401` on the next request. Test in Task 12.
3. **`POST /api/v1/setup` called again (or twice concurrently)** → only the first succeeds; later calls get `409 already_initialized`, and there is never more than one setup-created owner. Enforced in the store with a transaction, tested in the contract suite (Task 6) and the API (Task 10).
4. **Removing the last active owner** (demote or deactivate) → rejected with `409 last_owner`, so the business can never lock itself out. Test in Task 12.
5. **Usernames differing only by case or surrounding spaces** (`Daniel`, ` daniel `) → treated as the same user: trimmed and lower-cased before storing and on login. Test in Task 6 (contract) and Task 11.

---

## File Structure

```
Cargo.toml                      # workspace, shared deps, lints
rust-toolchain.toml             # channel = "stable"
LICENSE-MIT, LICENSE-APACHE
README.md, README.es.md         # minimal: what it is, how to build/test
.github/workflows/ci.yml
crates/core/                    # package gridflow-core
  src/lib.rs
  src/currency.rs               # Currency, known ISO list, minor units
  src/money.rs                  # Money, checked arithmetic
  src/rounding.rs               # round_to_minor()
  src/fx.rs                     # ExchangeRate, convert()
  src/tax.rs                    # TaxTreatment, TaxLine
  src/ledger.rs                 # SystemAccount, AccountRef, JournalEntry, reverse()
crates/store/                   # package gridflow-store
  src/lib.rs                    # Store trait, row types, StoreError
  src/contract.rs               # pub async fn run_all(store) (feature "contract")
crates/store-sqlite/            # package gridflow-store-sqlite
  migrations/0001_init.sql
  src/lib.rs                    # SqliteStore
  tests/contract.rs
  .sqlx/                        # offline query data (committed)
crates/store-postgres/          # package gridflow-store-postgres
  migrations/0001_init.sql
  src/lib.rs                    # PgStore
  tests/contract.rs
  .sqlx/
crates/api/                     # package gridflow-api (lib + bin "gridflow-api")
  src/lib.rs                    # build_router(), serve()
  src/main.rs
  src/config.rs                 # Config::from_env(), open_store()
  src/error.rs                  # ApiError -> JSON
  src/openapi.rs
  src/auth/password.rs          # hash_password(), verify_password()
  src/auth/token.rs             # new_token(), hash_token()
  src/auth/extract.rs           # AuthUser extractor, require_role()
  src/routes/{health,setup,auth,users}.rs
  tests/{setup,auth,users}.rs   # HTTP tests against SqliteStore in a temp file
```

---

### Task 1: Workspace scaffold, licenses and CI skeleton

**Prerequisites (one-time, on the developer machine, done by the user):** install Rust via rustup (`winget install Rustlang.Rustup` on Windows, then `rustup default stable`); `cargo install sqlx-cli --no-default-features --features sqlite,postgres,rustls`; Docker running (for the PostgreSQL tests).

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `.gitattributes` (`* text=auto eol=lf`), `LICENSE-MIT`, `LICENSE-APACHE`, `README.md`, `README.es.md`, `AGENTS.md`, `CLAUDE.md` (one line: `@AGENTS.md`), `.github/workflows/ci.yml`, `crates/core/Cargo.toml`, `crates/core/src/lib.rs`

`AGENTS.md` content (English, concise). Rules for any agent working the loop:
1. Read the spec and the current phase plan in `docs/superpowers/plans/`.
2. Next task = the first task with unchecked steps.
3. Branch `feature/<phase>-t<NN>-<slug>` from an up-to-date `develop`.
4. TDD exactly as the task's steps say; tick the checkboxes in the plan as part of the task's PR.
5. Verify with `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`. If GitHub Actions is unavailable, use `docker compose -f docker-compose.ci.yml run --rm ci` instead.
6. Open a PR to `develop`, get an independent reviewer agent's approval, and merge only when CI/local CI is green and the review is approved.
7. Never push to or merge into `main`, never tag releases: those need the owner.
8. Stop and ask the owner when: an architecture decision is not settled in the spec or plan; the same failure persists after 3 fix attempts; a phase is complete.
9. Conventional commits in English; E2E test files have no comments; the test suite must stay under 15 minutes.
10. Money is never a float (spec §7.1).
11. Working with the owner: talk to the owner in **Spanish**. **Every software-architecture decision belongs to the owner:** present 2–3 options with trade-offs (✅/❌) and a recommendation, explain any concept they may not know, and research (e.g. NIF/LISR accounting rules) before domain decisions. Low-level/security best practices may be decided by the agent but must be stated so the owner can veto them.
12. CI quota: the owner will not pay for extra GitHub Actions quota; when Actions is unavailable, the local Docker CI is the merge gate (rule 5).
13. Plans are written one phase at a time, after the previous phase is merged, and need the owner's approval before the loop runs them.

**Interfaces:**
- Produces: workspace with member `crates/core`; `[workspace.package]` sets `edition = "2024"`, `license = "MIT OR Apache-2.0"`, `repository = "https://github.com/DanielS0720/GridFlow"`; `[workspace.lints.rust] unsafe_code = "forbid"`; `[workspace.dependencies]` is where every later task adds shared deps.

- [ ] **Step 1:** Create the files. `lib.rs` contains only `#![doc = "GridFlow accounting core."]` and one test `fn workspace_builds() {}`. README files: three sentences (what GridFlow is, status "under construction", `cargo test --workspace`). CI workflow: on push/PR, ubuntu job running `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (PostgreSQL service and OS matrix come in Task 13).
- [ ] **Step 2:** Run `cargo test --workspace`. Expected: `1 passed`.
- [ ] **Step 3:** Run `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`. Expected: no output, exit 0.
- [ ] **Step 4:** Commit `chore: scaffold cargo workspace, licenses and CI`.

---

### Task 2: Currency, Money and rounding

**Files:**
- Create: `crates/core/src/currency.rs`, `crates/core/src/money.rs`, `crates/core/src/rounding.rs`
- Modify: `crates/core/src/lib.rs` (modules + re-exports), `crates/core/Cargo.toml` (deps: `rust_decimal`, `thiserror`, `serde` with derive)

**Interfaces:**
- Produces:
  - `pub struct Currency` (Copy, Eq, Hash, Serialize/Deserialize as the 3-letter code). `Currency::parse(code: &str) -> Result<Currency, CoreError>` (case-insensitive, validated against a built-in list: MXN, USD, EUR, CAD, GBP, JPY, COP, ARS, CLP, PEN, BRL with their ISO 4217 minor units; JPY and CLP = 0, others = 2). `fn code(&self) -> &'static str`, `fn minor_units(&self) -> u32`.
  - `pub struct Money { pub minor: i64, pub currency: Currency }` with `Money::new(minor, currency)`, `checked_add(self, other) -> Result<Money, CoreError>`, `checked_sub`, `checked_neg`, `is_zero()`.
  - `pub enum CoreError { UnknownCurrency(String), CurrencyMismatch { left: Currency, right: Currency }, Overflow, … }` (thiserror; later tasks add variants).
  - `pub fn round_to_minor(value: Decimal, minor_units: u32) -> Result<i64, CoreError>`: rounds a decimal amount *already expressed in minor units* to an integer using MidpointAwayFromZero; `Overflow` if it does not fit in `i64`.

- [ ] **Step 1: Write failing tests** in each module's `#[cfg(test)]`:

```rust
#[test] fn parses_codes_case_insensitively() { assert_eq!(Currency::parse("mxn").unwrap().code(), "MXN"); }
#[test] fn rejects_unknown_codes() { assert!(matches!(Currency::parse("XXX"), Err(CoreError::UnknownCurrency(_)))); }
#[test] fn knows_minor_units() { assert_eq!(Currency::parse("JPY").unwrap().minor_units(), 0); assert_eq!(Currency::parse("USD").unwrap().minor_units(), 2); }
#[test] fn adds_same_currency() { let m = mxn(10) .checked_add(mxn(20)).unwrap(); assert_eq!(m.minor, 30); }
#[test] fn rejects_mixed_currency() { assert!(matches!(mxn(1).checked_add(usd(1)), Err(CoreError::CurrencyMismatch{..}))); }
#[test] fn overflow_is_an_error_not_a_panic() { assert!(matches!(mxn(i64::MAX).checked_add(mxn(1)), Err(CoreError::Overflow))); }
#[test] fn rounds_half_away_from_zero() {
    assert_eq!(round_to_minor(dec!(267.5), 2).unwrap(), 268);
    assert_eq!(round_to_minor(dec!(-267.5), 2).unwrap(), -268);
    assert_eq!(round_to_minor(dec!(267.49), 2).unwrap(), 267);
}
#[test] fn serializes_as_code() { assert_eq!(serde_json::to_string(&Currency::parse("MXN").unwrap()).unwrap(), "\"MXN\""); }
```
(`mxn(n)`/`usd(n)` are test helpers; `dec!` from `rust_decimal_macros`, `serde_json` as dev-deps.)

- [ ] **Step 2:** `cargo test -p gridflow-core`. Expected: compile failure (types missing).
- [ ] **Step 3:** Implement the interfaces above.
- [ ] **Step 4:** `cargo test -p gridflow-core`. Expected: all pass.
- [ ] **Step 5:** Commit `feat(core): currency, money and rounding`.

---

### Task 3: Exchange rates and conversion

**Files:**
- Create: `crates/core/src/fx.rs`
- Modify: `crates/core/src/lib.rs`

**Interfaces:**
- Consumes: `Currency`, `Money`, `round_to_minor`, `CoreError` (Task 2).
- Produces:
  - `pub struct ExchangeRate { pub micro: i64 }`: units of *target* currency per 1 unit of *source* currency, scaled by 1_000_000 (17.8542 → `17_854_200`). `ExchangeRate::from_micro(i64) -> Result<Self, CoreError>` (rejects `<= 0` with `CoreError::InvalidRate`); `ExchangeRate::parse(&str) -> Result<Self, CoreError>` (accepts up to 6 decimals, rejects more).
  - `pub fn convert(amount: Money, rate: ExchangeRate, target: Currency) -> Result<Money, CoreError>`: `target_minor = amount.minor × rate / 10^6 × 10^(target.minor_units − source.minor_units)`, computed in `Decimal`, rounded once with `round_to_minor`. Converting to the same currency requires `rate.micro == 1_000_000`, otherwise `InvalidRate`.

- [ ] **Step 1: Write failing tests:**

```rust
#[test] fn converts_usd_to_mxn() { // USD 500.00 at 17.85 -> MXN 8,925.00
    let r = ExchangeRate::parse("17.85").unwrap();
    assert_eq!(convert(usd(50_000), r, MXN).unwrap(), Money::new(892_500, MXN)); }
#[test] fn rounds_once_half_away_from_zero() { // USD 0.01 at 17.854250 = 0.178542.. MXN -> 18 centavos
    assert_eq!(convert(usd(1), ExchangeRate::from_micro(17_854_250).unwrap(), MXN).unwrap().minor, 18); }
#[test] fn handles_zero_decimal_currencies() { // JPY 1000 at 0.12 MXN -> MXN 120.00
    assert_eq!(convert(jpy(1000), ExchangeRate::parse("0.12").unwrap(), MXN).unwrap().minor, 12_000); }
#[test] fn rejects_non_positive_rate() { assert!(ExchangeRate::from_micro(0).is_err()); }
#[test] fn rejects_more_than_six_decimals() { assert!(ExchangeRate::parse("17.1234567").is_err()); }
#[test] fn negative_amounts_convert_symmetrically() {
    let r = ExchangeRate::parse("17.85").unwrap();
    assert_eq!(convert(usd(-50_000), r, MXN).unwrap().minor, -892_500); }
```

- [ ] **Step 2:** Run `cargo test -p gridflow-core fx`. Expected: FAIL (missing module).
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again. Expected: PASS.
- [ ] **Step 5:** Commit `feat(core): exchange rates and currency conversion`.

---

### Task 4: VAT lines

**Files:**
- Create: `crates/core/src/tax.rs`
- Modify: `crates/core/src/lib.rs`

**Interfaces:**
- Consumes: `Money`, `round_to_minor`, `CoreError`.
- Produces:
  - `pub enum TaxTreatment { Rate { basis_points: u32 }, Exempt }`. 16 % = `Rate { basis_points: 1600 }`, 0 % = `Rate { basis_points: 0 }`. Zero-rated and exempt both produce zero tax but must stay distinguishable (Mexican VAT reports them separately).
  - `pub struct TaxLine { pub subtotal: Money, pub tax: Money, pub total: Money, pub treatment: TaxTreatment }`.
  - `TaxLine::from_subtotal(subtotal: Money, t: TaxTreatment) -> Result<TaxLine, CoreError>`: `tax = round(subtotal × bp / 10_000)`, `total = subtotal + tax`.
  - `TaxLine::from_total(total: Money, t: TaxTreatment) -> Result<TaxLine, CoreError>`: `subtotal = round(total × 10_000 / (10_000 + bp))`, `tax = total − subtotal` (so the parts always add up exactly).

- [ ] **Step 1: Write failing tests:**

```rust
#[test] fn sixteen_percent_from_subtotal() { let l = TaxLine::from_subtotal(mxn(100_000), IVA16).unwrap();
    assert_eq!((l.tax.minor, l.total.minor), (16_000, 116_000)); }
#[test] fn sixteen_percent_from_total() { let l = TaxLine::from_total(mxn(116_000), IVA16).unwrap();
    assert_eq!((l.subtotal.minor, l.tax.minor), (100_000, 16_000)); }
#[test] fn parts_always_sum_to_total() { for t in [1, 7, 99, 116_001, 333_333] {
    let l = TaxLine::from_total(mxn(t), IVA16).unwrap(); assert_eq!(l.subtotal.minor + l.tax.minor, t); } }
#[test] fn exempt_and_zero_rate_have_no_tax_but_differ() {
    let a = TaxLine::from_subtotal(mxn(500), TaxTreatment::Exempt).unwrap();
    let b = TaxLine::from_subtotal(mxn(500), TaxTreatment::Rate { basis_points: 0 }).unwrap();
    assert_eq!((a.tax.minor, b.tax.minor), (0, 0)); assert_ne!(a.treatment, b.treatment); }
#[test] fn eight_percent_border_rate() { assert_eq!(TaxLine::from_subtotal(mxn(12_345), IVA8).unwrap().tax.minor, 988); } // 987.6 -> 988
```

- [ ] **Step 2:** Run `cargo test -p gridflow-core tax`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again. Expected: PASS.
- [ ] **Step 5:** Commit `feat(core): VAT line computation`.

---

### Task 5: Double-entry journal

**Files:**
- Create: `crates/core/src/ledger.rs`
- Modify: `crates/core/src/lib.rs`, `crates/core/Cargo.toml` (`uuid` with `v7`, `serde`; `chrono` with `serde`, default-features off + `std`)

**Interfaces:**
- Consumes: `CoreError`.
- Produces:
  - `pub enum SystemAccount` (fixed internal chart, §7.8), with `fn key(&self) -> &'static str` (stable snake_case string, used as the DB value) and `SystemAccount::from_key(&str) -> Option<Self>`. Variants: `Inventory, AccountsReceivable, AccountsPayable, VatOutputPending, VatOutputCollected, VatInputPending, VatInputPaid, FixedAssets, AccumulatedDepreciation, OwnerEquity, OpeningBalanceEquity, Revenue, CostOfSales, Shrinkage, OperatingExpenses, Depreciation, OtherIncome, OtherExpenses, FxGain, FxLoss, IncomeTax`.
  - `pub enum AccountRef { System(SystemAccount), Money(Uuid) }`. Money accounts (cash, bank) are user-created in phase 2; only the reference shape is fixed now.
  - `pub struct JournalLine { pub account: AccountRef, pub debit: i64, pub credit: i64, pub category_id: Option<Uuid> }`. Amounts are in the installation's base currency, minor units.
  - `pub struct JournalEntry { pub id: Uuid, pub date: NaiveDate, pub memo: String, pub reverses: Option<Uuid>, pub lines: Vec<JournalLine> }`.
  - `JournalEntry::new(date, memo, lines) -> Result<JournalEntry, CoreError>` assigns `Uuid::now_v7()` and validates: at least 2 lines; each line has exactly one of debit/credit > 0 and the other 0, no negatives; sums fit in `i64`; total debit == total credit. New `CoreError` variants: `UnbalancedEntry { debit: i64, credit: i64 }`, `InvalidLine(usize)`, `TooFewLines`.
  - `JournalEntry::reversal(&self, date: NaiveDate) -> JournalEntry`: new id, `reverses = Some(self.id)`, debit and credit swapped on every line, memo `"Reversal of {id}"`.

- [ ] **Step 1: Write failing tests:**

```rust
#[test] fn accepts_balanced_entry() { assert!(JournalEntry::new(d(), "sale".into(), vec![dr(CASH, 116_000), cr(REV, 100_000), cr(VAT_OUT, 16_000)]).is_ok()); }
#[test] fn rejects_unbalanced_entry() { assert!(matches!(JournalEntry::new(d(), "".into(), vec![dr(CASH, 100), cr(REV, 99)]), Err(CoreError::UnbalancedEntry{debit:100, credit:99}))); }
#[test] fn rejects_line_with_both_sides() { /* debit 5 and credit 5 on one line -> InvalidLine(0) */ }
#[test] fn rejects_zero_and_negative_lines() { /* debit 0 credit 0 -> InvalidLine; debit -5 -> InvalidLine */ }
#[test] fn rejects_single_line() { /* -> TooFewLines */ }
#[test] fn reversal_swaps_sides_and_links() { let e = sample(); let r = e.reversal(d());
    assert_eq!(r.reverses, Some(e.id)); assert_ne!(r.id, e.id);
    assert_eq!(r.lines[0].credit, e.lines[0].debit); }
#[test] fn account_keys_round_trip() { for a in SystemAccount::ALL { assert_eq!(SystemAccount::from_key(a.key()), Some(*a)); } }
```
(`SystemAccount::ALL: &[SystemAccount]` is part of the interface.)

- [ ] **Step 2:** Run `cargo test -p gridflow-core ledger`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run again. Expected: PASS.
- [ ] **Step 5:** Commit `feat(core): double-entry journal entries and reversals`.

---

### Task 6: Storage contract and shared test suite

**Files:**
- Create: `crates/store/Cargo.toml`, `crates/store/src/lib.rs`, `crates/store/src/contract.rs`
- Modify: root `Cargo.toml` (member + deps `async-trait`, `chrono`, `uuid`)

**Interfaces:**
- Consumes: `gridflow_core::{Currency, JournalEntry, AccountRef}`.
- Produces (all `pub`, in `gridflow_store`):
  - `enum Role { Owner, Bookkeeper, Viewer }`, with `as_str()` returning `"owner" | "bookkeeper" | "viewer"` and `Role::parse(&str)`.
  - `struct User { id: Uuid, username: String, display_name: String, role: Role, active: bool, created_at: DateTime<Utc> }`.
  - `struct NewUser { username: String, display_name: String, password_hash: String, role: Role }`.
  - `struct Session { id: Uuid, user_id: Uuid, created_at: DateTime<Utc>, expires_at: DateTime<Utc>, last_seen_at: DateTime<Utc>, user_agent: Option<String> }`.
  - `struct BusinessSettings { business_name: String, base_currency: Currency }`.
  - `fn normalize_username(&str) -> String` (trim + lowercase). **Every** store method that takes a username applies it.
  - `enum StoreError { NotFound, Conflict(&'static str), AlreadyInitialized, LastOwner, Backend(String) }` (thiserror).
  - `#[async_trait] trait Store: Send + Sync`:
    - `async fn initialize(&self, settings: BusinessSettings, owner: NewUser) -> Result<User, StoreError>`: in **one transaction**, fails with `AlreadyInitialized` if any user exists, else writes settings and the owner.
    - `async fn is_initialized(&self) -> Result<bool, StoreError>`
    - `async fn schema_version(&self) -> Result<i64, StoreError>`: highest applied migration number (contract check: equals `1` after Phase 1's single migration).
    - `async fn settings(&self) -> Result<BusinessSettings, StoreError>`
    - `async fn create_user(&self, u: NewUser) -> Result<User, StoreError>` (`Conflict("username_taken")`)
    - `async fn user_by_id(&self, id: Uuid) -> Result<User, StoreError>`
    - `async fn credentials_by_username(&self, username: &str) -> Result<Option<(User, String)>, StoreError>` (user + password hash)
    - `async fn list_users(&self) -> Result<Vec<User>, StoreError>`
    - `async fn update_user(&self, id: Uuid, role: Option<Role>, active: Option<bool>) -> Result<User, StoreError>`: in one transaction, fails with `LastOwner` if the change would leave zero active owners, and **revokes all of that user's sessions** whenever role or active changes.
    - `async fn create_session(&self, user_id: Uuid, token_hash: [u8; 32], expires_at: DateTime<Utc>, user_agent: Option<String>) -> Result<Session, StoreError>`
    - `async fn session_by_token_hash(&self, token_hash: [u8; 32], now: DateTime<Utc>) -> Result<Option<(Session, User)>, StoreError>`: `None` if missing, revoked, expired or the user is inactive; on a hit it updates `last_seen_at = now`.
    - `async fn list_sessions(&self, user_id: Uuid, now: DateTime<Utc>) -> Result<Vec<Session>, StoreError>`: active ones only.
    - `async fn revoke_session(&self, user_id: Uuid, session_id: Uuid) -> Result<(), StoreError>` (`NotFound` if it is not that user's)
    - `async fn post_journal_entry(&self, e: &JournalEntry) -> Result<(), StoreError>`: header + lines in one transaction.
    - `async fn journal_entry(&self, id: Uuid) -> Result<JournalEntry, StoreError>`
    - `async fn account_balance(&self, account: &AccountRef, up_to: NaiveDate) -> Result<i64, StoreError>`: Σdebit − Σcredit for entries dated `<= up_to`.
  - `pub mod contract` (behind cargo feature `contract`): `pub async fn run_all<S: Store>(make: impl Fn() -> BoxFuture<'static, S>)`. Each check gets a **fresh empty store** from `make` and runs the scenarios below; a failing check panics with its name.

- [ ] **Step 1: Write the contract checks** in `contract.rs` (they are the tests; they run in Tasks 7–8):
  - `initialize_once`: second `initialize` → `AlreadyInitialized`; two concurrent `initialize` calls (`tokio::join!`) → exactly one `Ok`.
  - `usernames_are_normalized`: create `" Daniel "` → stored `"daniel"`; `create_user("DANIEL")` → `Conflict("username_taken")`; `credentials_by_username("daniel ")` finds it.
  - `last_owner_guard`: with one owner, `update_user(owner, Some(Viewer), None)` → `LastOwner`, and the same for `active: Some(false)`; with two owners, demoting one succeeds.
  - `role_change_revokes_sessions`: create a session, change the role → `session_by_token_hash` returns `None`.
  - `sessions_expire_and_revoke`: a session with `expires_at` in the past → `None`; after `revoke_session` → `None`; revoking another user's session → `NotFound`.
  - `inactive_user_sessions_invalid`: deactivate a bookkeeper → their session lookup returns `None`.
  - `journal_round_trip`: post an entry, read it back equal (same line order); `account_balance` of the debit account = +amount and of the credit account = −amount; entries dated after `up_to` excluded.
  - `journal_atomic`: posting an entry whose id already exists → `Err`, and the balances are unchanged.
- [ ] **Step 2:** Run `cargo build -p gridflow-store --features contract`. Expected: compiles (no implementation yet to run against).
- [ ] **Step 3:** Commit `feat(store): storage contract and shared test suite`.

---

### Task 7: SQLite store

**Files:**
- Create: `crates/store-sqlite/Cargo.toml`, `src/lib.rs`, `migrations/0001_init.sql`, `tests/contract.rs`, `.env` (`DATABASE_URL=sqlite://dev.db`, gitignored `dev.db`), `.sqlx/` (generated)

**Interfaces:**
- Consumes: the `Store` trait and contract (Task 6), core types.
- Produces: `pub struct SqliteStore`; `SqliteStore::connect(url: &str) -> Result<SqliteStore, StoreError>` (creates the file if missing, enables `foreign_keys` and WAL, runs embedded migrations via `sqlx::migrate!()`); `SqliteStore::in_memory() -> Result<SqliteStore, StoreError>` for tests (single connection).

Schema (same logical shape in both engines; SQLite uses `TEXT` for UUIDs and ISO dates, `INTEGER` for amounts and booleans):
`settings(id INTEGER PRIMARY KEY CHECK (id = 1), business_name, base_currency)`;
`users(id PK, username UNIQUE NOT NULL, display_name, password_hash, role CHECK IN ('owner','bookkeeper','viewer'), active, created_at)`;
`sessions(id PK, user_id FK, token_hash BLOB UNIQUE NOT NULL, created_at, expires_at, last_seen_at, revoked_at NULL, user_agent NULL)`;
`journal_entries(id PK, entry_date, memo, reverses_id NULL FK → journal_entries, created_at)`;
`journal_lines(entry_id FK, line_no, account_kind CHECK IN ('system','money'), account_key TEXT, debit INTEGER CHECK (debit >= 0), credit INTEGER CHECK (credit >= 0), category_id NULL, PRIMARY KEY (entry_id, line_no))`;
plus an index on `journal_lines(account_kind, account_key)`. `account_key` holds `SystemAccount::key()` or the money-account UUID.

- [ ] **Step 1:** Write `tests/contract.rs`: `#[tokio::test] async fn sqlite_satisfies_contract() { gridflow_store::contract::run_all(|| Box::pin(async { SqliteStore::in_memory().await.unwrap() })).await }`.
- [ ] **Step 2:** Run `cargo test -p gridflow-store-sqlite`. Expected: compile FAIL (`SqliteStore` missing).
- [ ] **Step 3:** Write the migration, `sqlx database create && sqlx migrate run` in the crate dir, implement `Store for SqliteStore` using `sqlx::query!`/`query_as!` only (no unchecked `sqlx::query`).
- [ ] **Step 4:** Run `cargo test -p gridflow-store-sqlite`. Expected: PASS (all contract checks).
- [ ] **Step 5:** Run `cargo sqlx prepare` in `crates/store-sqlite`, then `SQLX_OFFLINE=true cargo build -p gridflow-store-sqlite`. Expected: builds without a database.
- [ ] **Step 6:** Commit `feat(store-sqlite): SQLite implementation of the store contract`.

---

### Task 8: PostgreSQL store

**Files:**
- Create: `crates/store-postgres/Cargo.toml`, `src/lib.rs`, `migrations/0001_init.sql`, `tests/contract.rs`, `.env` (`DATABASE_URL=postgres://gridflow:gridflow@localhost:5432/gridflow_dev`), `.sqlx/`, `docker-compose.dev.yml` at repo root (service `postgres:17`, user/password/db `gridflow`, port 5432)

**Interfaces:**
- Produces: `pub struct PgStore`; `PgStore::connect(url: &str) -> Result<PgStore, StoreError>` (runs embedded migrations).

Schema: same tables as Task 7, with native types: `UUID`, `DATE`, `TIMESTAMPTZ`, `BIGINT`, `BOOLEAN`, `BYTEA`.

- [ ] **Step 1:** Write `tests/contract.rs`. Each check needs an empty database: the factory connects to `GRIDFLOW_TEST_PG_URL`, creates a uniquely named database (`gridflow_test_<uuid simple>`) and returns a `PgStore` on it. If `GRIDFLOW_TEST_PG_URL` is unset, print `skipping: GRIDFLOW_TEST_PG_URL not set` and return, **except** when `CI=true`, where it panics so CI can never skip silently.
- [ ] **Step 2:** `docker compose -f docker-compose.dev.yml up -d`, then `GRIDFLOW_TEST_PG_URL=postgres://gridflow:gridflow@localhost:5432/postgres cargo test -p gridflow-store-postgres`. Expected: compile FAIL.
- [ ] **Step 3:** Write the migration, run `sqlx migrate run` against the dev DB, implement `Store for PgStore` with `query!` macros.
- [ ] **Step 4:** Rerun the step 2 command. Expected: PASS.
- [ ] **Step 5:** `cargo sqlx prepare` in the crate; `SQLX_OFFLINE=true cargo build -p gridflow-store-postgres`. Expected: builds.
- [ ] **Step 6:** Commit `feat(store-postgres): PostgreSQL implementation of the store contract`.

---

### Task 9: API skeleton: config, errors, health, OpenAPI

**Files:**
- Create: `crates/api/Cargo.toml`, `src/lib.rs`, `src/main.rs`, `src/config.rs`, `src/error.rs`, `src/openapi.rs`, `src/routes/mod.rs`, `src/routes/health.rs`, `tests/common/mod.rs`, `tests/health.rs`

**Interfaces:**
- Consumes: `Store`, `SqliteStore::connect`, `PgStore::connect`.
- Produces:
  - `pub struct AppState { pub store: Arc<dyn Store> }` (Clone).
  - `pub fn build_router(state: AppState) -> axum::Router`: mounts `/api/v1/*` and `/docs`.
  - `pub async fn serve(listener: tokio::net::TcpListener, state: AppState, shutdown: impl Future<Output = ()> + Send + 'static) -> std::io::Result<()>`. Phase 4's desktop app embeds the API through this.
  - `pub struct Config { pub database_url: String, pub bind: SocketAddr }`; `Config::from_env()` reads `GRIDFLOW_DATABASE_URL` (default `sqlite://gridflow.db`) and `GRIDFLOW_BIND` (default `127.0.0.1:8080`).
  - `pub async fn open_store(url: &str) -> Result<Arc<dyn Store>, StoreError>`: `sqlite:` prefix → `SqliteStore`, `postgres:`/`postgresql:` → `PgStore`, anything else → `Backend("unsupported database url scheme")`.
  - `pub enum ApiError` + `IntoResponse` with this mapping: `Unauthorized` → 401 `invalid_credentials` / `unauthenticated`; `Forbidden` → 403 `forbidden`; `NotFound` → 404 `not_found`; `AlreadyInitialized` → 409 `already_initialized`; `LastOwner` → 409 `last_owner`; `Conflict(code)` → 409 with that code; `Validation(msg)` → 422 `validation_error`; `NotInitialized` → 409 `not_initialized`; `Backend` → 500 `internal_error` (logs the detail with `tracing::error!`, never returns it). `impl From<StoreError> for ApiError`.
  - `GET /api/v1/health` → 200 `{"status":"ok","initialized":bool,"version":"<CARGO_PKG_VERSION>","schema_version":<latest applied migration number>}` (spec §12.1: lets the app detect app/server incompatibility). Uses `Store::schema_version` (Task 6).
  - `tests/common/mod.rs`: `async fn spawn_app() -> TestApp { base_url, client }`, using `SqliteStore` on a temp file and binding to `127.0.0.1:0`.

- [ ] **Step 1: Write failing tests** (`tests/health.rs`): health returns 200 with `initialized: false` on a fresh store; `GET /docs` returns 200 HTML; `GET /api/v1/openapi.json` parses and contains path `/api/v1/health`; an unknown route under `/api/v1` returns 404 JSON with `code == "not_found"`. Unit test in `config.rs`: `open_store("mysql://x")` → error.
- [ ] **Step 2:** `cargo test -p gridflow-api`. Expected: FAIL.
- [ ] **Step 3:** Implement. Document every route with `#[utoipa::path]` (English descriptions); serve the UI with utoipa-scalar at `/docs`. `main.rs` builds `Config`, opens the store, binds, serves with Ctrl-C shutdown, and logs the bound address with `tracing`.
- [ ] **Step 4:** Rerun tests. Expected: PASS.
- [ ] **Step 5:** Commit `feat(api): skeleton with config, error mapping, health and OpenAPI docs`.

---

### Task 10: First-run setup

**Files:**
- Create: `crates/api/src/auth/mod.rs`, `src/auth/password.rs`, `src/routes/setup.rs`, `tests/setup.rs`

**Interfaces:**
- Produces:
  - `pub fn hash_password(plain: &str) -> Result<String, ApiError>` (Argon2id, default params, PHC string); `pub fn verify_password(plain: &str, phc: &str) -> bool`; `pub fn dummy_verify(plain: &str)`, which verifies against a fixed precomputed hash (for timing parity, Review Focus 1).
  - Password policy: 10–128 characters; otherwise 422.
  - `POST /api/v1/setup` with body `{ business_name, base_currency, username, display_name, password }` → 201 `{ user }`. Validates the currency with `Currency::parse` (422 on failure) and calls `Store::initialize` with role `Owner`.

- [ ] **Step 1: Write failing tests:** setup succeeds once (201), then `health.initialized == true`; a second setup → 409 `already_initialized`; two concurrent setups → exactly one 201; `base_currency: "XXX"` → 422; a 9-character password → 422; a stored hash starts with `$argon2id$`.
- [ ] **Step 2:** Run `cargo test -p gridflow-api setup`. Expected: FAIL.
- [ ] **Step 3:** Implement. Hashing runs in `tokio::task::spawn_blocking`.
- [ ] **Step 4:** Rerun. Expected: PASS.
- [ ] **Step 5:** Commit `feat(api): first-run setup endpoint`.

---

### Task 11: Login, sessions and authentication

**Files:**
- Create: `crates/api/src/auth/token.rs`, `src/auth/extract.rs`, `src/routes/auth.rs`, `tests/auth.rs`

**Interfaces:**
- Produces:
  - `pub fn new_token() -> (String, [u8; 32])`: 32 random bytes from `OsRng`; returns the token as base64url (no padding) and its SHA-256 hash. `pub fn hash_token(&str) -> Option<[u8; 32]>` (`None` if not valid base64url of 32 bytes).
  - Session lifetime: **30 days** from login (`SESSION_TTL`), absolute.
  - `pub struct AuthUser { pub user: User, pub session_id: Uuid }`: an Axum extractor that reads `Authorization: Bearer <token>`, looks it up with `session_by_token_hash(now)`, and returns 401 `unauthenticated` if it is missing or invalid.
  - `pub fn require_role(user: &AuthUser, allowed: &[Role]) -> Result<(), ApiError>` (403 otherwise).
  - Routes:
    - `POST /api/v1/auth/login` `{username, password}` → 200 `{ token, expires_at, user }`. Unknown user → `dummy_verify` + 401 `invalid_credentials`; wrong password or inactive user → 401 `invalid_credentials`. The `User-Agent` header is stored.
    - `POST /api/v1/auth/logout` → 204 (revokes the current session).
    - `GET /api/v1/auth/me` → 200 `{ user }`.
    - `GET /api/v1/auth/sessions` → 200 list (the caller's active sessions, current one flagged `current: true`).
    - `DELETE /api/v1/auth/sessions/{id}` → 204.
  - Every protected route returns 409 `not_initialized` before setup.

- [ ] **Step 1: Write failing tests:** login OK → token works on `/auth/me`; `"  DANIEL "` logs in as `daniel`; unknown user and wrong password give **byte-identical** response bodies and both 401; a garbage token → 401; after logout the token → 401; revoking session B from session A → B's token 401, A still works; `/auth/me` before setup → 409 `not_initialized`; the stored `token_hash` differs from the raw token (assert through a store lookup with `hash_token`).
- [ ] **Step 2:** Run `cargo test -p gridflow-api auth`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Rerun. Expected: PASS.
- [ ] **Step 5:** Commit `feat(api): login, sessions and bearer authentication`.

---

### Task 12: User management and roles

**Files:**
- Create: `crates/api/src/routes/users.rs`, `tests/users.rs`

**Interfaces:**
- Consumes: `AuthUser`, `require_role`, `hash_password`, the `Store` user methods.
- Produces (all owner-only, else 403):
  - `GET /api/v1/users` → list.
  - `POST /api/v1/users` `{username, display_name, password, role}` → 201 (409 `username_taken`).
  - `PATCH /api/v1/users/{id}` `{role?, active?}` → 200 (409 `last_owner`; sessions revoked by the store).
- `bookkeeper` and `viewer` can use `/auth/*` but get 403 on `/users`.

- [ ] **Step 1: Write failing tests:** the owner creates a viewer → the viewer logs in, and `GET /users` → 403; deactivating the viewer makes their existing token → 401 and their login → 401; changing the viewer to bookkeeper revokes their old token; the owner demoting themselves as sole owner → 409 `last_owner`; a duplicate username with different case → 409 `username_taken`.
- [ ] **Step 2:** Run `cargo test -p gridflow-api users`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Rerun. Expected: PASS.
- [ ] **Step 5:** Commit `feat(api): user management with roles`.

---

### Task 13: Full CI

**Files:**
- Modify: `.github/workflows/ci.yml`, `README.md`, `README.es.md` (add "run the API locally": `cargo run -p gridflow-api`, then open `http://127.0.0.1:8080/docs`)
- Create: `docker-compose.ci.yml` with services `postgres` (`postgres:17`, healthcheck) and `ci` (image `rust:<stable>-bookworm`, mounts the repo, named volumes for the cargo registry and `target/`, `depends_on` postgres healthy, sets `CI=true`, `SQLX_OFFLINE=true`, `GRIDFLOW_TEST_PG_URL`), and runs `scripts/ci.sh`. Create `scripts/ci.sh`: the exact same fmt, clippy and test commands as the `test-linux` job, so local CI and GitHub CI never drift.

**Interfaces:** none.

- [ ] **Step 1:** CI jobs:
  - `lint` (ubuntu): fmt check, `clippy -D warnings`, `SQLX_OFFLINE=true`, and `cargo sqlx prepare --check` in both store crates (fails if `.sqlx` is stale).
  - `test-linux` (ubuntu): `postgres:17` service; `GRIDFLOW_TEST_PG_URL` set; `cargo test --workspace` with `SQLX_OFFLINE=true`.
  - `test-desktop-os` (matrix `windows-latest`, `macos-latest`): `cargo test --workspace --exclude gridflow-store-postgres` with `SQLX_OFFLINE=true`.
  - Cache with `Swatinem/rust-cache`.
  - Every job has `timeout-minutes: 15` (§17 limit). `test-linux` calls `scripts/ci.sh`.
  - Triggers: pull requests to `develop` and `main`, and pushes to `develop`.
- [ ] **Step 2:** Run `docker compose -f docker-compose.ci.yml run --rm ci`. Expected: exit 0.
- [ ] **Step 3:** Push the feature branch, open the PR to `develop`, and confirm all jobs are green (`gh pr checks --watch`). Expected: all pass, each job under 15 minutes.
- [ ] **Step 4:** Commit `ci: full matrix, local Docker CI mirror and 15-minute limits`.

---

## Phase 1 done when

- `cargo test --workspace` is green locally (with Docker PostgreSQL) and in CI on Linux, Windows and macOS.
- `cargo run -p gridflow-api` → `http://127.0.0.1:8080/docs` shows the documented API; setup → login → user management works end to end.
- The next plan (Phase 2, buy/sell) is written against the interfaces above.
