# GridFlow Phase 2 — Buy & Sell Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Through the REST API, a business can keep its full buy-and-sell books: master data (categories, contacts, money accounts, products), purchases, sales, expenses, cash and credit, collections and payments with realized FX differences and cash-basis VAT, FIFO and serial-number inventory, Banxico exchange-rate suggestions, returns, discounts, inventory adjustments, cancellations, fixed assets with monthly depreciation, period close and an opening balance. Every operation posts a balanced journal entry atomically, on SQLite and PostgreSQL.

**Architecture:** Owner decision 1B: the `Store` trait gains `begin() -> Box<dyn StoreTx>`, a transaction object with small, engine-specific reads, locks and writes. Business rules are written once: pure math in `gridflow-core` (quantities, proration, FIFO, settlement, depreciation, journal building), orchestration in `gridflow-api/src/ops/` (validate the request → `begin` → lock → read → compute with core → write → post the journal entry → `commit`). Every operation is one row in a shared `operations` table plus kind-specific rows, so listing, reading and cancelling work the same way for all kinds.

**Tech Stack:** As Phase 1 (Rust 2024, Tokio, Axum 0.8, SQLx 0.9 with `query!` macros and committed `.sqlx`, rust_decimal, uuid v7, chrono, utoipa). New: `reqwest` (rustls, json) for Banxico; `rpassword` for the `reset-owner` command. Check each new crate's current version with `npx ctx7@latest` before adding it.

**Spec:** `docs/superpowers/specs/2026-12-16-gridflow-design.md` (Spanish; sections cited as §N). Owner decisions of 2026-12-17 (recorded in spec §18 by this plan's PR): 1B transaction object; 2A login rate limiting per IP and per username, implemented before server mode (Phase 6, not here); 3C owner password recovery = `reset-owner` command (here) + reset by another owner (endpoint here, screen in Phase 4).

## Global Constraints

Phase 1's Global Constraints all still apply (English code and messages; money never a float; `i64` minor units; rates `i64` with 6 implied decimals; half away from zero per line; UUID v7; core without I/O; `/api/v1`; JSON errors `{"code","message"}`; both engines via the contract suite; AGENTS.md loop; E2E files without comments, whole run under 15 minutes). In addition:

- **Branches:** `feature/p2-tNN-<slug>` from `develop`.
- **Quantities** are `gridflow_core::Quantity`: `i64` thousandths (3 implied decimals). In JSON they are decimal strings (`"2"`, `"1.5"`, `"0.125"`); more than 3 decimals, signs, exponents or empty strings are rejected. Serial-tracked products only take whole quantities.
- **API amounts:** money in JSON is an integer of minor units in the stated currency (`150000` = 1,500.00). Exchange rates are decimal strings parsed by `ExchangeRate::parse`. Dates are `YYYY-MM-DD`.
- **Base-currency amounts are computed per line:** `subtotal_base = convert(subtotal)`, `tax_base = convert(tax)`, `total_base = subtotal_base + tax_base`. A total is never converted on its own (§4: no phantom cents).
- **Proration** always goes through `gridflow_core::share` (Task 1). When the last part of a whole is taken, the taker gets exactly what is left, so repeated partial takes always add up to the original amount.
- **Records are never edited or deleted (§7.7).** Corrections are cancellations (Task 18) plus new operations. Master data (categories, contacts, accounts, products) is deactivated, never deleted.
- **One operation = one `StoreTx` = one journal entry.** Any error before `commit` leaves the store unchanged (dropping a `StoreTx` rolls back).
- **Lock order (PostgreSQL)**, to avoid deadlocks: settings row → operations → products → serial items → open items → fixed assets; within each kind, ascending id, except that a cancellation locks the operation it cancels and then its `related_id` source (deadlock-free: no path locks a dependent operation after its source). SQLite takes the database write lock at `begin` (`BEGIN IMMEDIATE`), so its lock methods are plain reads.
- **Posting dates:** an operation's date must be after `settings.closed_through` (409 `period_closed`) and not before the active opening's date (422).
- **Roles:** reads need any signed-in user; operations and master-data writes need owner or bookkeeper (the new `Writer` extractor, 403 for viewers); settings, period close and password resets need owner.
- **Every operation records `created_by`** (the signed-in user).
- **API flow tests run on both engines:** `crates/api/tests/common` provides SQLite always and PostgreSQL when `GRIDFLOW_TEST_PG_URL` is set; with `GRIDFLOW_REQUIRE_PG=1` a missing URL fails the run. The `test-linux` CI job and `docker-compose.ci.yml` set `GRIDFLOW_REQUIRE_PG=1` (Task 9).
- **New migrations only:** never edit `0001_init.sql` or a merged migration. This phase's schema is `0002_buy_sell.sql` (Task 4); a later fix adds `0003_*`.

## Review Focus

1. **Two concurrent sales of the last unit** → exactly one `201`, the other `409 insufficient_stock`; stock never goes negative. Test in Task 10, on both engines.
2. **Several partial collections of a USD credit sale at rates different from the sale's** → after the last one, the receivable's outstanding amount, outstanding base and pending VAT are exactly 0; each collection posts its FX gain or loss; the journal stays balanced. Test in Task 12.
3. **An operation dated inside a closed period, including one racing the close** → `409 period_closed` and nothing written; cancelling an operation from a closed period posts the reversal on the request date. Tests in Tasks 18 and 20.
4. **Cancelling a purchase whose inventory was partly sold** → `409 layer_consumed`, nothing changed; cancelling the sale first and then the purchase works. Test in Task 18.
5. **Serial-number sales with a missing, unknown, already-sold or repeated serial** → `422` for missing or repeated serials, `409 serial_unavailable` for unknown or sold ones; nothing written. Test in Task 10.

---

## Posting rules

Every operation's journal entry is built with `EntryBuilder` (Task 3): `add(account, category, signed_amount)` puts a positive amount on the debit side and a negative amount on the credit side, merges nothing and skips zeros. All amounts below are base-currency minor units. `S`, `T`, `G` are the sums of `subtotal_base`, `tax_base`, `total_base` of the operation's lines; `C` is inventory cost taken by FIFO or serial items.

| Operation | Entry |
|---|---|
| Purchase | +Inventory `S` per line · +VatInputPending `T` · −AccountsPayable `G` |
| Sale | +AccountsReceivable `G` · −Revenue `S` per line (category = product's revenue category) · −VatOutputPending `T` · +CostOfSales `C` per line · −Inventory `C` |
| Expense | +level account of the line's category `S` per line (with category) · +VatInputPending `T` · −AccountsPayable `G` |
| Fixed-asset purchase | +FixedAssets `S` · +VatInputPending `T` · −AccountsPayable `G` |
| Collection, per allocation | +Money `paid` · −AccountsReceivable `carrying` · −FxGain (`paid − carrying`) when positive, else +FxLoss · +VatOutputPending `vat` · −VatOutputCollected `vat` |
| Payment, per allocation | −Money `paid` · +AccountsPayable `carrying` · −FxGain (`carrying − paid`) when positive, else +FxLoss · −VatInputPending `vat` · +VatInputPaid `vat` |
| Cash purchase / sale / expense / asset | the document's own entry **plus** one full payment or collection of its own open item, in the same entry |
| Transfer | +Money(to) `B` · −Money(from) `B` (`B` = `amount_sent` if the from-account is in base currency; else `amount_received` if the to-account is in base currency (rate refused); else `amount_sent` converted with the rate) |
| Owner contribution / withdrawal | ±Money `B` · ∓OwnerEquity `B` |
| Inventory adjustment | `shrinkage`: +Shrinkage `C` · −Inventory `C`. `count` out: +OtherExpenses `C` · −Inventory `C`. `count` in: +Inventory `V` · −OtherIncome `V` |
| Customer return | +Revenue `S_r` (category) · +Inventory `C_r` · −CostOfSales `C_r` · VAT and receivable/refund side per `plan_reduction` (Task 16) |
| Supplier return | −Inventory `C_r` · −CostOfSales (`S_r − C_r`, signed) · VAT and payable/refund side per `plan_reduction` (Task 16) |
| Sale / purchase discount | like the return without inventory; a purchase discount lowers the layer or goes to CostOfSales (Task 17) |
| Depreciation (one asset, one month) | +Depreciation `m` · −AccumulatedDepreciation `m` |
| Asset disposal | +AccumulatedDepreciation `A` · +Money `G_p` · −FixedAssets `cost` · −VatOutputCollected `T_p` · −OtherIncome gain or +OtherExpenses loss |
| Opening | assets positive, liabilities negative, the difference to OpeningBalanceEquity |
| Cancellation | `JournalEntry::reverse` of the original entry |

Category levels map to accounts: `revenue` → Revenue, `cost_of_sales` → CostOfSales, `operating_expenses` → OperatingExpenses, `other_income` → OtherIncome, `other_expenses` → OtherExpenses, `income_tax` → IncomeTax.

---

## File Structure

```
crates/core/src/
  quantity.rs      # Quantity (thousandths), parse/display, checked math
  share.rs         # share(), share_remaining()
  category.rs      # CategoryLevel, account()
  fifo.rs          # Layer, Take, take_fifo()
  settle.rs        # OpenBalance, Settlement, settle()
  depreciation.rs  # AssetCategory, default_rate_bp(), monthly_amount(), months_due()
  posting.rs       # EntryBuilder
crates/store/src/
  lib.rs           # Store (+begin, master data, reads), StoreError
  tx.rs            # StoreTx trait
  model.rs         # row types: Category, Contact, MoneyAccount, Product, Operation, OperationLine,
                   #   InventoryLayer, Consumption, SerialItem, OpenItem, SettlementRow,
                   #   MoneyMovement, FixedAsset, Settings
  contract.rs      # + tx_*, master_*, ops_*, inventory_*, assets_* checks
crates/store-sqlite/  migrations/0002_buy_sell.sql, src/{lib,tx,backup}.rs
crates/store-postgres/ migrations/0002_buy_sell.sql, src/{lib,tx}.rs
crates/api/src/
  extract.rs       # + Writer
  fx/{mod,banxico}.rs        # FxSource trait, Banxico client
  ops/mod.rs       # PostingContext: dates, currency/rate checks, line money, settle helper
  ops/{purchase,sale,expense,settlement,money,adjustment,returns,discount,cancel,asset,close,opening}.rs
  routes/{categories,contacts,money_accounts,products,settings,operations,open_items,
          exchange_rates,fixed_assets,periods}.rs + one file per operation route group
  cli.rs           # reset-owner
crates/api/tests/  common/mod.rs (engines()), one file per task's flow tests
```

---

### Task 1: Quantity, proration and category levels

**Files:**
- Create: `crates/core/src/quantity.rs`, `crates/core/src/share.rs`, `crates/core/src/category.rs`
- Modify: `crates/core/src/lib.rs`, `crates/core/src/error.rs` (variants `InvalidQuantity`, `InvalidAmount`)

**Interfaces:**
- Produces:
  - `pub struct Quantity(i64)` (thousandths; `Copy, Ord, Hash, Serialize/Deserialize as string`), `Quantity::from_milli(i64)`, `milli()`, `parse(&str) -> Result<Quantity, CoreError>`, `Display` (shortest form: `"2"`, `"1.5"`), `ZERO`, `checked_add`, `checked_sub`, `is_whole()`, `is_positive()`.
  - `pub fn share(total: i64, part: Quantity, whole: Quantity) -> Result<i64, CoreError>`: `total * part / whole` rounded half away from zero; `part == whole` returns `total`; `part > whole`, `whole <= 0` or `part < 0` is `CoreError::InvalidQuantity`.
  - `pub fn share_remaining(total: i64, whole: Quantity, taken_qty: Quantity, taken_amount: i64, part: Quantity) -> Result<i64, CoreError>`: when `taken_qty + part == whole` returns `total − taken_amount`, else `share(total, part, whole)`.
  - `pub fn share_amount(total: i64, part: i64, whole: i64) -> Result<i64, CoreError>`: the same rule over money amounts (`part == whole` returns `total`; `0 < part <= whole` else `CoreError::InvalidAmount`).
  - `pub enum CategoryLevel { Revenue, CostOfSales, OperatingExpenses, OtherIncome, OtherExpenses, IncomeTax }` (serde snake_case, `key()`/`from_key()` like `SystemAccount`), `fn account(self) -> SystemAccount`, `fn is_expense(self) -> bool` (all but `Revenue` and `OtherIncome`).

- [x] **Step 1: Write the failing tests** in each module:
  - `quantity_parses_up_to_three_decimals`: `"2"`→2000, `"1.5"`→1500, `"0.125"`→125, `"007"`→7000; rejects `"1.0001"`, `"-1"`, `"+1"`, `"1e3"`, `""`, `"."`, `"1."`, `" 1"`.
  - `quantity_displays_shortest`: 2000→`"2"`, 1500→`"1.5"`, 125→`"0.125"`; serde round-trips as a JSON string.
  - `share_rounds_half_away_and_gives_exact_total_on_last_part`: `share(100, 1, 3)` = 33; `share(200, 1, 3)` = 67; `share(5, 1, 2)` = 3; `share(-5, 1, 2)` = -3; `share(100, 3, 3)` = 100.
  - `share_remaining_never_leaks_cents`: three takes of 1 out of 3 from 100 → 33, 33, 34 (sum 100).
  - `share_amount_matches_share`: `share_amount(100, 1, 3)` = 33, `share_amount(100, 3, 3)` = 100, `share_amount(100, 0, 3)` and `share_amount(100, 4, 3)` → `InvalidAmount`.
  - `category_level_maps_to_accounts`: the six mappings in "Posting rules"; keys stable (`"operating_expenses"` …); `is_expense` true for CostOfSales, OperatingExpenses, OtherExpenses, IncomeTax.
- [x] **Step 2:** `cargo test -p gridflow-core` → the new tests fail to compile.
- [x] **Step 3:** Implement. Use `rust_decimal` and `round_to_minor` for `share`; `i64` overflow → `CoreError::Overflow`.
- [x] **Step 4:** `cargo test -p gridflow-core` → all pass.
- [x] **Step 5:** Commit `feat(core): quantities, proration and category levels`.

---

### Task 2: FIFO layers and settlement math

**Files:**
- Create: `crates/core/src/fifo.rs`, `crates/core/src/settle.rs`
- Modify: `crates/core/src/lib.rs`, `crates/core/src/error.rs` (variant `InsufficientStock { available: Quantity }`)

**Interfaces:**
- Consumes: `Quantity`, `share` (Task 1).
- Produces:
  - `pub struct Layer { pub id: Uuid, pub qty_remaining: Quantity, pub cost_remaining: i64 }` (caller passes layers already in FIFO order).
  - `pub struct Take { pub layer_id: Uuid, pub qty: Quantity, pub cost: i64 }`.
  - `pub fn take_fifo(layers: &[Layer], qty: Quantity) -> Result<Vec<Take>, CoreError>`: consumes oldest first; a partial take costs `share(cost_remaining, q, qty_remaining)`, a full take costs exactly `cost_remaining`; not enough stock → `InsufficientStock { available }` with the total available.
  - `pub struct OpenBalance { pub outstanding: i64, pub outstanding_base: i64, pub vat_pending_base: i64 }` (document currency, base, base).
  - `pub struct Settlement { pub amount: i64, pub carrying_base: i64, pub vat_base: i64, pub after: OpenBalance }`.
  - `pub fn settle(balance: OpenBalance, amount: i64) -> Result<Settlement, CoreError>`: `0 < amount <= outstanding` (else `CoreError::InvalidAmount`); `amount == outstanding` takes everything left; otherwise `carrying_base` and `vat_base` are `share_amount(x, amount, outstanding)`.
  - `pub fn split_paid(paid_base: i64, amounts: &[i64]) -> Result<Vec<i64>, CoreError>`: splits a base value over parts in proportion to `amounts` (all > 0) with `share_amount` over the running remainder, the last part taking what is left.

- [x] **Step 1: Write the failing tests:**
  - `fifo_takes_oldest_first_across_layers`: layers (qty 5, cost 2 500) and (qty 10, cost 12 000), take 8 → `[(L1, 5, 2 500), (L2, 3, 3 600)]`.
  - `fifo_partial_take_rounds_and_last_take_clears_cost`: layer (qty 3, cost 100), take 1, then 1, then 1 (feeding each result back) → costs 33, 34, 33 (sum 100; the middle take is `share(67, 1, 2)` = 33.5, rounded half away from zero).
  - `fifo_rejects_more_than_available`: layers totalling 4.5, take 5 → `InsufficientStock { available: 4.5 }`.
  - `fifo_handles_fractional_quantities`: layer (qty 2.5, cost 1 000), take 0.75 → cost 300.
  - `settle_full_amount_clears_everything`: balance (11600, 200000, 27586) settle 11600 → carrying 200000, vat 27586, after all zero.
  - `settle_partial_prorates`: same balance, settle 5800 → carrying 100000, vat 13793; then settle the rest 5800 → carrying 100000, vat 13793; sums equal the originals.
  - `settle_rejects_zero_negative_and_over`: 0, -1, 11601 → `InvalidAmount`.
  - `split_paid_gives_remainder_to_last`: `split_paid(1000, &[1, 1, 1])` = `[333, 334, 333]` (the running remainder 667 over 2 gives 333.5, rounded half away from zero; the parts sum to 1000).
- [x] **Step 2:** `cargo test -p gridflow-core` → fail.
- [x] **Step 3:** Implement.
- [x] **Step 4:** `cargo test -p gridflow-core` → pass.
- [x] **Step 5:** Commit `feat(core): fifo layers and settlement math`.

---

### Task 3: Journal builder and depreciation math

**Files:**
- Create: `crates/core/src/posting.rs`, `crates/core/src/depreciation.rs`
- Modify: `crates/core/src/lib.rs`

**Interfaces:**
- Produces:
  - `pub struct EntryBuilder` with `new(date: NaiveDate, memo: impl Into<String>) -> Self`, `add(&mut self, account: AccountRef, category: Option<Uuid>, amount: i64) -> &mut Self` (positive = debit, negative = credit, zero skipped), `build(self) -> Result<JournalEntry, CoreError>` (fresh v7 id; runs `JournalEntry::validate`).
  - `pub enum AssetCategory { Computer, Furniture, Machinery, Vehicle, Other }` (serde snake_case) and `fn default_rate_bp(self) -> u32`: Computer 3000, Furniture 1000, Machinery 1000, Vehicle 2500, Other 1000. Source: LISR art. 34 (fr. III mobiliario y equipo de oficina 10 %, fr. VI automóviles 25 %, fr. VII equipo de cómputo 30 %); machinery and other default to 10 % and are editable (art. 35 rates depend on the industry). Doc comment cites the article and says the values are suggestions to confirm with an accountant (§7.9).
  - `pub fn monthly_amount(cost: i64, rate_bp: u32) -> Result<i64, CoreError>`: `round(cost * rate_bp / 10_000 / 12)`, half away from zero; `rate_bp` 0 or above 10 000 → new `CoreError::InvalidDepreciationRate`.
  - `pub fn months_due(in_service: NaiveDate, depreciated_through: Option<NaiveDate>, through: NaiveDate) -> Vec<NaiveDate>`: the month-end dates to post, starting the month after `in_service` (§7.9), after `depreciated_through`, up to the month end on or before `through`.
  - `pub fn depreciation_for(cost: i64, accumulated: i64, rate_bp: u32) -> Result<i64, CoreError>`: `min(monthly_amount, cost − accumulated)`, never negative.

- [x] **Step 1: Write the failing tests:**
  - `builder_puts_signs_on_sides_and_skips_zeros`: add(+Inventory 100), add(VatInputPending 0), add(−AP 100) → two lines, debit 100 / credit 100.
  - `builder_rejects_unbalanced`: +100, −99 → `UnbalancedEntry`.
  - `default_rates_follow_lisr_34`: the five values above.
  - `monthly_amount_rounds_half_away`: cost 1_000_000, 3000 bp → 25_000; cost 100_001, 1000 bp → 833.
  - `months_due_starts_the_month_after_service`: in service 2027-01-15, none through, up to 2027-04-10 → [2027-02-28, 2027-03-31]; depreciated through 2027-02-28 → [2027-03-31].
  - `last_month_takes_only_the_rest`: cost 1000, accumulated 990, monthly 25 → 10; accumulated 1000 → 0.
- [x] **Step 2:** `cargo test -p gridflow-core` → fail.
- [x] **Step 3:** Implement.
- [x] **Step 4:** `cargo test -p gridflow-core` → pass.
- [x] **Step 5:** Commit `feat(core): journal builder and straight-line depreciation`.

---

### Task 4: Phase 2 schema and backup before migrating

**Files:**
- Create: `crates/store-sqlite/migrations/0002_buy_sell.sql`, `crates/store-postgres/migrations/0002_buy_sell.sql`, `crates/store-sqlite/src/backup.rs`
- Modify: `crates/store-sqlite/src/lib.rs` (`migrated`), `crates/store/src/contract.rs` (schema version 2), both crates' `.sqlx/`

**Interfaces:**
- Produces: the tables below. Written here in SQLite form; the PostgreSQL file is the same with `UUID` for ids, `DATE` for `*_date`/`closed_through`/`due_date`/`in_service_date`/`depreciated_through`, `TIMESTAMPTZ` for `created_at`, `BIGINT` for amounts and quantities, `BOOLEAN` for flags.

```sql
ALTER TABLE settings ADD COLUMN closed_through TEXT;
ALTER TABLE settings ADD COLUMN serial_threshold INTEGER;
UPDATE settings SET serial_threshold = 5000000 WHERE base_currency = 'MXN';

CREATE UNIQUE INDEX journal_entries_reverses ON journal_entries (reverses_id);
CREATE INDEX sessions_user ON sessions (user_id);

CREATE TABLE categories (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL,
  level TEXT NOT NULL CHECK (level IN ('revenue','cost_of_sales','operating_expenses','other_income','other_expenses','income_tax')),
  active INTEGER NOT NULL CHECK (active IN (0,1)), created_at TEXT NOT NULL, UNIQUE (level, name));
CREATE TABLE contacts (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('customer','supplier','both')), tax_id TEXT,
  active INTEGER NOT NULL CHECK (active IN (0,1)), created_at TEXT NOT NULL);
CREATE TABLE money_accounts (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL CHECK (kind IN ('cash','bank','card','other')), currency TEXT NOT NULL,
  active INTEGER NOT NULL CHECK (active IN (0,1)), created_at TEXT NOT NULL);
CREATE TABLE products (id TEXT PRIMARY KEY NOT NULL, sku TEXT UNIQUE, name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('resale','raw_material','finished_good','service')),
  serial_tracked INTEGER NOT NULL CHECK (serial_tracked IN (0,1)), unit TEXT NOT NULL,
  revenue_category_id TEXT REFERENCES categories (id),
  active INTEGER NOT NULL CHECK (active IN (0,1)), created_at TEXT NOT NULL,
  CHECK (NOT (kind = 'service' AND serial_tracked = 1)));

CREATE TABLE operations (id TEXT PRIMARY KEY NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('opening','purchase','sale','expense','collection','payment',
    'transfer','owner_contribution','owner_withdrawal','inventory_adjustment','customer_return',
    'supplier_return','sale_discount','purchase_discount','asset_purchase','asset_disposal',
    'depreciation','cancellation')),
  op_date TEXT NOT NULL, contact_id TEXT REFERENCES contacts (id), currency TEXT NOT NULL,
  rate_micro INTEGER, memo TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('active','cancelled')),
  related_id TEXT REFERENCES operations (id),
  cancels_id TEXT UNIQUE REFERENCES operations (id),
  journal_entry_id TEXT NOT NULL UNIQUE REFERENCES journal_entries (id),
  created_by TEXT NOT NULL REFERENCES users (id), created_at TEXT NOT NULL);
CREATE INDEX operations_kind_date ON operations (kind, op_date);
CREATE INDEX operations_related ON operations (related_id);

CREATE TABLE operation_lines (operation_id TEXT NOT NULL REFERENCES operations (id),
  line_no INTEGER NOT NULL, product_id TEXT REFERENCES products (id),
  category_id TEXT REFERENCES categories (id), fixed_asset_id TEXT, description TEXT NOT NULL,
  quantity INTEGER, unit_price INTEGER, subtotal INTEGER NOT NULL,
  tax_kind TEXT NOT NULL CHECK (tax_kind IN ('rate','exempt')), tax_bp INTEGER,
  tax INTEGER NOT NULL, total INTEGER NOT NULL, subtotal_base INTEGER NOT NULL,
  tax_base INTEGER NOT NULL, cost_base INTEGER NOT NULL DEFAULT 0,
  source_operation_id TEXT, source_line_no INTEGER,
  PRIMARY KEY (operation_id, line_no),
  CHECK ((source_operation_id IS NULL) = (source_line_no IS NULL)),
  FOREIGN KEY (source_operation_id, source_line_no) REFERENCES operation_lines (operation_id, line_no));

CREATE TABLE inventory_layers (id TEXT PRIMARY KEY NOT NULL,
  product_id TEXT NOT NULL REFERENCES products (id),
  operation_id TEXT NOT NULL REFERENCES operations (id), line_no INTEGER NOT NULL,
  layer_date TEXT NOT NULL, qty_in INTEGER NOT NULL CHECK (qty_in > 0),
  cost_in INTEGER NOT NULL CHECK (cost_in >= 0),
  qty_remaining INTEGER NOT NULL CHECK (qty_remaining >= 0 AND qty_remaining <= qty_in),
  cost_remaining INTEGER NOT NULL CHECK (cost_remaining >= 0),
  active INTEGER NOT NULL CHECK (active IN (0,1)));
CREATE INDEX inventory_layers_fifo ON inventory_layers (product_id, layer_date, id);
CREATE TABLE inventory_consumptions (operation_id TEXT NOT NULL REFERENCES operations (id),
  line_no INTEGER NOT NULL, layer_id TEXT NOT NULL REFERENCES inventory_layers (id),
  quantity INTEGER NOT NULL CHECK (quantity > 0), cost INTEGER NOT NULL CHECK (cost >= 0),
  PRIMARY KEY (operation_id, line_no, layer_id));
CREATE TABLE serial_items (id TEXT PRIMARY KEY NOT NULL,
  product_id TEXT NOT NULL REFERENCES products (id), serial TEXT NOT NULL,
  cost INTEGER NOT NULL CHECK (cost >= 0),
  status TEXT NOT NULL CHECK (status IN ('in_stock','sold','returned','written_off','cancelled')),
  UNIQUE (product_id, serial));
CREATE TABLE serial_movements (serial_item_id TEXT NOT NULL REFERENCES serial_items (id),
  operation_id TEXT NOT NULL REFERENCES operations (id), line_no INTEGER NOT NULL,
  direction TEXT NOT NULL CHECK (direction IN ('in','out')), cost INTEGER NOT NULL,
  PRIMARY KEY (serial_item_id, operation_id));

CREATE TABLE open_items (id TEXT PRIMARY KEY NOT NULL,
  operation_id TEXT NOT NULL REFERENCES operations (id),
  kind TEXT NOT NULL CHECK (kind IN ('receivable','payable')),
  contact_id TEXT REFERENCES contacts (id), currency TEXT NOT NULL, due_date TEXT,
  original INTEGER NOT NULL CHECK (original > 0),
  outstanding INTEGER NOT NULL CHECK (outstanding >= 0 AND outstanding <= original),
  outstanding_base INTEGER NOT NULL, vat_pending_base INTEGER NOT NULL,
  active INTEGER NOT NULL CHECK (active IN (0,1)));
CREATE INDEX open_items_kind ON open_items (kind, active, outstanding);
CREATE INDEX open_items_operation ON open_items (operation_id);
CREATE TABLE settlements (id TEXT PRIMARY KEY NOT NULL,
  operation_id TEXT NOT NULL REFERENCES operations (id),
  open_item_id TEXT NOT NULL REFERENCES open_items (id),
  amount INTEGER NOT NULL CHECK (amount > 0), carrying_base INTEGER NOT NULL,
  paid_base INTEGER NOT NULL, vat_base INTEGER NOT NULL);
CREATE INDEX settlements_open_item ON settlements (open_item_id);
CREATE TABLE money_movements (id TEXT PRIMARY KEY NOT NULL,
  operation_id TEXT NOT NULL REFERENCES operations (id),
  account_id TEXT NOT NULL REFERENCES money_accounts (id),
  amount INTEGER NOT NULL, amount_base INTEGER NOT NULL);
CREATE INDEX money_movements_account ON money_movements (account_id);

CREATE TABLE fixed_assets (id TEXT PRIMARY KEY NOT NULL,
  operation_id TEXT NOT NULL REFERENCES operations (id), name TEXT NOT NULL,
  category TEXT NOT NULL CHECK (category IN ('computer','furniture','machinery','vehicle','other')),
  cost_base INTEGER NOT NULL CHECK (cost_base > 0),
  annual_rate_bp INTEGER NOT NULL CHECK (annual_rate_bp > 0 AND annual_rate_bp <= 10000),
  in_service_date TEXT NOT NULL, depreciated_through TEXT,
  accumulated_base INTEGER NOT NULL CHECK (accumulated_base >= 0 AND accumulated_base <= cost_base),
  status TEXT NOT NULL CHECK (status IN ('active','disposed','cancelled')),
  disposal_operation_id TEXT REFERENCES operations (id));
```

  - `backup::backup_before_migrating(pool, path) -> Result<Option<PathBuf>, StoreError>`: when the database file already existed and has at least one applied migration, and the embedded migrator has versions not yet applied, runs `VACUUM INTO '<file>.backup-v<current>-<YYYYMMDDTHHMMSSZ>.db'` before `migrate!().run`. Returns the backup path (logged at INFO); if the copy fails, the partial target is removed and the error is returned, so the migrations do not run. In-memory databases and fresh files are never backed up. Spec §12.1. PostgreSQL: no automatic backup; the crate README documents `pg_dump` before upgrading.

- [x] **Step 1: Write the failing tests:**
  - contract `fresh_store_is_empty`: `schema_version()` is now `2`.
  - `crates/store-sqlite/tests/file_backed.rs::backs_up_before_a_pending_migration`: create a file DB, apply only migration 1 (`Migrator` with `0001` only, built from `sqlx::migrate::Migrator::new` over a temp dir that holds a copy of `0001_init.sql`), insert settings, then `SqliteStore::connect` → a `*.backup-v1-*.db` file exists next to it, opening it shows schema version 1 and the settings row; the main file is at version 2.
  - `no_backup_for_a_new_file_or_an_up_to_date_file`: connect to a new path → no backup file; connect again → still none.
  - `migration_2_keeps_phase_1_data`: a v1 file with an MXN settings row → after migrating, `serial_threshold` is 5 000 000; a USD row → `NULL`.
- [x] **Step 2:** `cargo test -p gridflow-store-sqlite` → fail.
- [x] **Step 3:** Write both migrations and the backup. Regenerate `.sqlx` for both crates (crate READMEs).
- [x] **Step 4:** `cargo test --workspace` with `GRIDFLOW_TEST_PG_URL` set → pass; `bash scripts/sqlx-check.sh` → pass.
- [x] **Step 5:** Commit `feat(store): phase 2 schema and sqlite backup before migrating`.

---

### Task 5: The transaction object

**Files:**
- Create: `crates/store/src/tx.rs`, `crates/store/src/model.rs`, `crates/store-sqlite/src/tx.rs`, `crates/store-postgres/src/tx.rs`
- Modify: `crates/store/src/lib.rs`, `crates/store/src/contract.rs`, both store `lib.rs`, `BusinessSettings` (fields `closed_through: Option<NaiveDate>`, `serial_threshold: Option<i64>`)

**Interfaces:**
- Produces:
  - `Store::begin(&self) -> Result<Box<dyn StoreTx>, StoreError>`. SQLite: `BEGIN IMMEDIATE` on a pooled connection. PostgreSQL: `BEGIN` (READ COMMITTED).
  - `#[async_trait] pub trait StoreTx: Send` with:
    - `async fn commit(self: Box<Self>) -> Result<(), StoreError>` (dropping without commit rolls back);
    - `async fn settings_for_posting(&mut self) -> Result<BusinessSettings, StoreError>` (PG: `FOR SHARE` on the settings row);
    - `async fn lock_settings(&mut self) -> Result<BusinessSettings, StoreError>` (PG: `FOR UPDATE`);
    - `async fn set_closed_through(&mut self, date: NaiveDate) -> Result<(), StoreError>`;
    - `async fn post_journal_entry(&mut self, entry: &JournalEntry) -> Result<(), StoreError>` (validates like `Store::post_journal_entry`; an unknown `reverses` id → `StoreError::Invalid("reversed entry not found")`, not `Backend`).
  - `Store::post_journal_entry` becomes `begin` + tx method + `commit` (one implementation of the insert per engine).

- [x] **Step 1: Write the failing contract checks** (registered in `run_all`):
  - `tx_commit_is_visible_and_drop_rolls_back`: post an entry in a tx and commit → `journal_entry` finds it; post another and drop the tx → `NotFound`.
  - `tx_settings_reads_and_closes`: after `initialize`, `settings_for_posting().closed_through == None`; `lock_settings` + `set_closed_through(2027-01-31)` + commit → `settings().closed_through == Some(2027-01-31)`.
  - `tx_writers_serialize`: two concurrent tasks each `begin`, `lock_settings`, read `closed_through`, set it to (read + 1 month end), commit → final value advanced twice (no lost update), on both engines.
  - `tx_unknown_reversal_is_invalid`: an entry with `reverses: Some(unknown)` → `Err(StoreError::Invalid(_))`.
- [x] **Step 2:** `cargo test --workspace` (PG URL set) → fail.
- [x] **Step 3:** Implement in both engines.
- [x] **Step 4:** `cargo test --workspace` → pass; `bash scripts/sqlx-check.sh` → pass.
- [x] **Step 5:** Commit `feat(store): transaction object with settings locks`.

---

### Task 6: Master data and settings

**Files:**
- Create: `crates/api/src/routes/{categories,contacts,money_accounts,products,settings}.rs`, `crates/api/tests/master_data.rs`
- Modify: `crates/store/src/{lib,model,contract}.rs`, both stores, `crates/api/src/extract.rs` (`Writer`), `crates/api/src/routes/setup.rs` (`locale`), `crates/api/src/routes/mod.rs`, `crates/api/src/openapi.rs`, `crates/api/tests/common/mod.rs`

**Interfaces:**
- Produces:
  - Rows (`model.rs`): `Category { id, name, level: CategoryLevel, active }`, `Contact { id, name, kind: ContactKind, tax_id: Option<String>, active }`, `MoneyAccount { id, name, kind: MoneyAccountKind, currency: Currency, active }`, `Product { id, sku: Option<String>, name, kind: ProductKind, serial_tracked: bool, unit: String, revenue_category_id: Option<Uuid>, active }`; enums serde snake_case with the CHECK values of Task 4.
  - `Store` methods: `create_category`, `update_category(id, name: Option<String>, active: Option<bool>)`, `list_categories`, and the same create/update/list trio for contacts, money accounts and products, plus `update_settings(business_name: Option<String>, serial_threshold: Option<Option<i64>>)`. Duplicate names/SKUs → `Conflict("name_taken")` / `Conflict("sku_taken")`. Kind, currency, `serial_tracked` and `unit` cannot be changed after creation (not in the update methods).
  - `StoreTx` reads used by Tasks 9–21: `category(id)`, `contact(id)`, `money_account(id)`, `lock_products(ids: &[Uuid]) -> Vec<Product>` (PG: `ORDER BY id FOR UPDATE`; unknown id → `NotFound`).
  - `Store::initialize` gains `categories: Vec<NewCategory>` and inserts them in the same transaction.
  - `Writer` extractor: owner or bookkeeper, else `403 forbidden`; runs before the body is read, like `OwnerOnly`.
  - Setup request gains `locale: "es" | "en"` (default `"es"`) choosing the seed set:

    | level | es | en |
    |---|---|---|
    | revenue | Ventas; Servicios | Sales; Services |
    | cost_of_sales | Fletes de compra | Freight-in |
    | operating_expenses | Renta; Luz, agua e internet; Sueldos; Publicidad; Papelería y oficina; Comisiones bancarias | Rent; Utilities; Wages; Advertising; Office supplies; Bank fees |
    | other_income | Intereses ganados | Interest earned |
    | other_expenses | Intereses pagados | Interest paid |
    | income_tax | ISR | Income tax |

  - Routes: `GET|POST /categories`, `PATCH /categories/{id}`; same for `/contacts`, `/money-accounts`, `/products`; `GET /settings` (any role), `PATCH /settings` (owner). `GET /money-accounts` and `GET /products` add computed `balance`/`balance_base` and `on_hand`/`stock_value_base` in Tasks 7 and 8; here they are `0`.
  - Validation (422): names trimmed, 1–200 chars; SKU 1–64; unit 1–16; `tax_id` 0–20; money account currency must parse; product `revenue_category_id` must be an active `revenue` category; `serial_threshold` ≥ 1 or `null`.
  - `crates/api/tests/common::engines() -> Vec<TestApp>` and `TestApp::owner_token()`, `bookkeeper_token()`, `viewer_token()` helpers; PostgreSQL uses a fresh database per `TestApp` (same approach as `crates/store-postgres/tests`), dropped at the end.

- [x] **Step 1: Write the failing tests:** contract `master_data_round_trip` (create, list, update, deactivate each kind; duplicate name → `Conflict`), `initialize_seeds_categories`; API (`master_data.rs`, every test loops over `engines()`):
  - `setup_seeds_spanish_categories_by_default` (12 categories, as the table lists, includes `("operating_expenses", "Renta")`), `setup_seeds_english_categories_on_request`.
  - `viewer_cannot_create_but_can_list` (403 / 200), `bookkeeper_can_create_product`.
  - `product_with_unknown_or_expense_revenue_category_is_rejected` (422).
  - `service_products_cannot_be_serial_tracked` (422).
  - `only_owner_patches_settings` (bookkeeper 403; owner sets `serial_threshold: null` → `GET /settings` shows `null`).
- [x] **Step 2:** `cargo test --workspace` → fail.
- [x] **Step 3:** Implement store methods (both engines), routes, OpenAPI entries.
- [x] **Step 4:** `cargo test --workspace` → pass.
- [x] **Step 5:** Commit `feat(api): master data, settings and writer role`.

---

### Task 7: Operations, open items and money movements in the store

**Files:**
- Modify: `crates/store/src/{lib,model,tx,contract}.rs`, both stores (+ `.sqlx`)

**Interfaces:**
- Produces:
  - Rows: `Operation { id, kind: OperationKind, date, contact_id, currency, rate: Option<ExchangeRate>, memo, status: OperationStatus, related_id, cancels_id, journal_entry_id, created_by, created_at }`, `OperationLine { operation_id, line_no, product_id, category_id, fixed_asset_id, description, quantity: Option<Quantity>, unit_price: Option<i64>, subtotal, treatment: TaxTreatment, tax, total, subtotal_base, tax_base, cost_base, source: Option<(Uuid, i32)> }`, `OpenItem { id, operation_id, kind: OpenItemKind, contact_id, currency, due_date, original, outstanding, outstanding_base, vat_pending_base, active }`, `SettlementRow { id, operation_id, open_item_id, amount, carrying_base, paid_base, vat_base }`, `MoneyMovement { id, operation_id, account_id, amount, amount_base }`.
  - `StoreTx`: `insert_operation(&Operation)`, `insert_lines(&[OperationLine])`, `lock_operation(id) -> Operation`, `operation_lines(id) -> Vec<OperationLine>`, `set_operation_status(id, OperationStatus)`, `active_operations_exist(excluding: &[OperationKind]) -> bool`, `active_opening() -> Option<Operation>`, `insert_open_item(&OpenItem)`, `lock_open_items(ids) -> Vec<OpenItem>` (PG ordered `FOR UPDATE`), `open_items_for_operation(op_id) -> Vec<OpenItem>`, `update_open_item(id, outstanding, outstanding_base, vat_pending_base, active)`, `insert_settlements(&[SettlementRow])`, `settlements_for_operation(op_id)`, `settlements_for_open_item(id)`, `insert_money_movements(&[MoneyMovement])`, `money_movements_for_operation(op_id)`, `dependents(op_id) -> Vec<Operation>` (active operations whose `related_id` is `op_id` or that settled one of its open items).
  - `Store` reads: `operation_detail(id) -> OperationDetail { operation, lines, settlements, movements, entry: JournalEntry }`, `list_operations(filter: OperationFilter { kind, from, to, status, contact_id }) -> Vec<Operation>` (date desc, id desc, max 500), `list_open_items(kind, only_open: bool)`, `money_account_balances() -> Vec<(Uuid, i64, i64)>` (sum of `amount` and `amount_base`).
  - The `operations.journal_entry_id` foreign key means the entry is posted before `insert_operation` within the transaction.

- [x] **Step 1: Write the failing contract checks:** `operations_round_trip` (insert an operation with 2 lines inside a tx with its entry, commit, read `operation_detail` back equal, including `Quantity` and `TaxTreatment` fields); `open_item_settlement_round_trip` (insert open item, settle part, `update_open_item`, read back); `money_balances_sum_movements`; `uncommitted_operation_leaves_nothing` (drop the tx → `operation_detail` `NotFound`, no entry); `list_operations_filters` (kind, date range, status).
- [x] **Step 2:** `cargo test --workspace` → fail.
- [x] **Step 3:** Implement both engines; regenerate `.sqlx`.
- [x] **Step 4:** `cargo test --workspace`, `bash scripts/sqlx-check.sh` → pass.
- [x] **Step 5:** Commit `feat(store): operations, open items and money movements`.

---

### Task 8: Inventory in the store

**Files:**
- Modify: `crates/store/src/{model,tx,lib,contract}.rs`, both stores (+ `.sqlx`)

**Interfaces:**
- Produces:
  - Rows: `InventoryLayer { id, product_id, operation_id, line_no, date, qty_in, cost_in, qty_remaining, cost_remaining, active }`, `Consumption { operation_id, line_no, layer_id, quantity, cost }`, `SerialItem { id, product_id, serial, cost, status: SerialStatus }`, `SerialMovement { serial_item_id, operation_id, line_no, direction: Direction, cost }`.
  - `StoreTx`: `open_layers(product_id) -> Vec<InventoryLayer>` (active, `qty_remaining > 0`, ordered `layer_date, id`), `insert_layer`, `layers_for_operation(op_id)`, `update_layer(id, qty_remaining, cost_remaining, active)`, `insert_consumptions(&[Consumption])`, `consumptions_for_operation(op_id)`, `serial_items(product_id, serials: &[String]) -> Vec<SerialItem>`, `insert_serial_item`, `set_serial_status(id, SerialStatus, cost: Option<i64>)`, `insert_serial_movements(&[SerialMovement])`, `serial_movements_for_operation(op_id)`. Products must be locked with `lock_products` (Task 6) before any of these writes and before reading the layers or serial items a check relies on (a read taken before the lock may be stale and must be repeated after it); the PG implementation relies on that lock instead of locking layers.
  - `Store` reads: `stock() -> Vec<StockRow { product_id, on_hand: Quantity, value_base: i64 }>` (layers sum for normal products; in-stock serial count × 1 and cost sum for serial products), `serial_items_for_product(product_id, status: Option<SerialStatus>)`.
  - `GET /products` now fills `on_hand` and `stock_value_base`; `GET /products/{id}/serials?status=` is added.

- [x] **Step 1: Write the failing contract checks:** `layers_fifo_order` (layers inserted out of date order come back ordered by date then id); `consumption_updates_layer` ; `serial_items_unique_per_product` (`Conflict("serial_taken")`); `stock_sums_layers_and_serials`; `concurrent_layer_consumption`: two tasks each `begin` → `lock_products([p])` → read `open_layers` (one layer, qty 1) → if `qty_remaining >= 1` set it to 0 and commit, else drop → exactly one task consumed, final `qty_remaining == 0` (both engines).
- [x] **Step 2:** `cargo test --workspace` → fail.
- [x] **Step 3:** Implement; regenerate `.sqlx`.
- [x] **Step 4:** `cargo test --workspace`, `bash scripts/sqlx-check.sh` → pass.
- [x] **Step 5:** Commit `feat(store): fifo layers and serial items`.

---

### Task 9: Posting context and purchases

**Files:**
- Create: `crates/api/src/ops/{mod,purchase,settlement}.rs`, `crates/api/src/routes/{purchases,operations,open_items}.rs`, `crates/api/tests/purchases.rs`
- Modify: `crates/api/src/error.rs` (codes), `crates/api/src/routes/mod.rs`, `crates/api/src/openapi.rs`, `.github/workflows/ci.yml` and `docker-compose.ci.yml` (`GRIDFLOW_REQUIRE_PG=1` for the Linux test run)

**Interfaces:**
- Consumes: Tasks 1–8.
- Produces (`ops/mod.rs`):
  - `pub struct PostingContext { pub tx: Box<dyn StoreTx>, pub settings: BusinessSettings, pub user_id: Uuid }`, `PostingContext::begin(store, user_id) -> Result<Self, ApiError>` (begin + `settings_for_posting` + active opening date).
  - `fn check_date(&self, date: NaiveDate) -> Result<(), ApiError>`: `<= closed_through` → `409 period_closed`; before the opening date → `422`.
  - `fn doc_currency(&self, currency: Currency, rate: Option<&str>) -> Result<Option<ExchangeRate>, ApiError>`: base currency → `rate` must be absent; other currency → `rate` required.
  - `fn money_line(&self, subtotal: i64, treatment: TaxTreatment, rate) -> Result<LineMoney { subtotal, tax, total, subtotal_base, tax_base }, ApiError>` (`TaxLine::from_subtotal` then per-line conversion).
  - Order inside every operation: validate → read and lock → compute everything with core (adding lines to one `EntryBuilder`) → `record` → write the kind-specific rows → `commit`.
  - `async fn record(&mut self, op: &mut Operation, lines: &[OperationLine], entry: EntryBuilder) -> Result<(), ApiError>`: builds and posts the entry, sets `op.journal_entry_id`, inserts the operation and its lines. Layers, consumptions, serial rows, open items, settlements and money movements are written after `record`, because they reference the operation.
  - `async fn commit(self, op_id: Uuid) -> Result<OperationDetail, ApiError>`: commits and reads `operation_detail`.
  - `ops/settlement.rs`: `fn plan_settlement(entry: &mut EntryBuilder, base: Currency, kind: OpenItemKind, account: &MoneyAccount, account_amount: i64, rate: Option<ExchangeRate>, items: &[(OpenItem, i64)]) -> Result<PendingSettlement, ApiError>` adds the collection/payment lines of the posting rules to `entry` and returns the rows to write (`settlements`, `movements`, updated `OpenItem`s); `async fn write_settlement(ctx, op_id, pending)` writes them after `record`. A cash document passes its own new open item (not yet inserted, inserted before `write_settlement`); collections and payments pass items read with `lock_open_items`. Currency rules: all allocated items share one document currency `D`; the account currency `A` must be `D` or the base currency (else 422); `A == D` → `account_amount` must equal the allocated sum and `paid_base` = `account_amount` converted with `rate` (required when `D` is foreign); `A == base ≠ D` → `paid_base = account_amount`, `rate` must be absent. `paid_base` is split with `split_paid`; each allocation uses `settle`.
  - `POST /purchases` body: `{ date, contact_id?, currency, rate?, memo?, payment: {"type":"credit","due_date"?} | {"type":"cash","money_account_id","amount"?}, lines: [{ product_id, quantity, unit_price, tax: TaxTreatment, serials?: [string] }] }`. Rules: 1–200 lines; product active and not `service`; `subtotal = round(quantity × unit_price)` > 0; serial-tracked lines need exactly `quantity` distinct non-empty serials (trimmed, ≤ 64 chars) that do not exist yet for that product (`409 serial_taken`); non-serial lines must not send serials. Effects: a layer per non-serial line (`qty_in = quantity`, `cost_in = subtotal_base`), a serial item + `in` movement per serial (costs = `split_paid(subtotal_base, &[1; n])`, `n` = whole units), a payable open item for `total` (document currency), and for cash a full payment of it. Response `201` with `OperationDetail` plus `warnings: [{"code":"serial_suggested","product_id"}]` when a non-serial product's unit cost in base currency exceeds `settings.serial_threshold` (§7.5).
  - `GET /operations?kind&from&to&status&contact_id`, `GET /operations/{id}`, `GET /open-items?kind=receivable|payable&open=true`.
  - New 409 codes in `error.rs` docs: `period_closed`, `insufficient_stock`, `serial_taken`, `serial_unavailable`, `layer_consumed`, `has_dependents`, `already_cancelled`, `not_cancellable`, `opening_exists`.

- [x] **Step 1: Write the failing tests** (`purchases.rs`, each over `engines()`):
  - `credit_purchase_in_mxn_posts_inventory_vat_and_payable`: 2 units at 50 000, 16 % → entry +Inventory 100 000, +VatInputPending 16 000, −AP 116 000; one layer (2, 100 000); open payable 116 000.
  - `usd_cash_purchase_from_mxn_account`: 10 units at 1 000 USD-cents, 16 %, rate `"17.500000"`, paid from an MXN account with `amount: 205000` → layer cost 175 000; VatInputPaid 28 000; Money −205 000; AP net 0; FX loss 2 000; open item outstanding 0.
  - `serial_purchase_creates_items_with_split_cost`: 3 serials for a subtotal of 100 → costs 33, 34, 33 (sum 100).
  - `serial_rules`: missing serial, repeated serial, serial on a non-serial product → 422; existing serial → 409 `serial_taken`; nothing written.
  - `foreign_currency_needs_a_rate_and_base_currency_rejects_one` (422 both ways).
  - `viewer_cannot_purchase` (403).
  - `serial_threshold_warning`: unit cost 6 000 000 MXN-cents on a non-serial product → `warnings` has `serial_suggested`.
- [x] **Step 2:** `cargo test -p gridflow-api` → fail.
- [x] **Step 3:** Implement; set `GRIDFLOW_REQUIRE_PG=1` in the `test-linux` job and the compose `ci` service.
- [x] **Step 4:** `cargo test --workspace` (PG URL set) → pass; Docker CI → pass.
- [x] **Step 5:** Commit `feat(api): posting context and purchases`.

---

### Task 10: Sales

**Files:**
- Create: `crates/api/src/ops/sale.rs`, `crates/api/src/routes/sales.rs`, `crates/api/tests/sales.rs`

**Interfaces:**
- Consumes: Task 9 (`PostingContext`, `plan_settlement`), `take_fifo`.
- Produces: `POST /sales`, body like purchases (`payment` cash → a full collection). Rules: product active; `service` products have no inventory effect (`cost_base` 0); serial-tracked lines need exactly `quantity` distinct serials that are `in_stock` (else `409 serial_unavailable`); non-serial lines consume FIFO via `lock_products` → `open_layers` → `take_fifo` (not enough → `409 insufficient_stock` with message `"insufficient stock for <product name>: <available> available"`). Line `cost_base` = consumed cost; consumptions and `out` serial movements recorded; serial status → `sold`. Revenue line category = product's `revenue_category_id`. Receivable open item for `total`.

- [x] **Step 1: Write the failing tests** (both engines):
  - `credit_sale_posts_revenue_vat_cost_and_receivable`: 2 units bought for a subtotal of 100 000; sell 1 at 150 000 + 16 % → +AR 174 000, −Revenue 150 000 (with category), −VatOutputPending 24 000, +CostOfSales 50 000, −Inventory 50 000.
  - `sale_consumes_fifo_across_layers` (purchases of 5 units at 500 and 10 units at 1 200; sell 8 → cost 2 500 + 3 600).
  - `concurrent_sales_of_last_unit`: one unit in stock, two sales fired with `tokio::join!` → one 201, one 409 `insufficient_stock`; `on_hand` = 0 (Review Focus 1).
  - `serial_sale_rules`: missing / repeated serial → 422; unknown or already sold → 409 `serial_unavailable`; nothing written (Review Focus 5).
  - `cash_sale_in_usd_into_usd_account`: rate given; collection posted; receivable outstanding 0; `GET /money-accounts` balance in USD = total.
  - `service_sale_has_no_cost`.
- [x] **Step 2:** `cargo test -p gridflow-api --test sales` → fail.
- [x] **Step 3:** Implement.
- [x] **Step 4:** `cargo test --workspace` → pass.
- [x] **Step 5:** Commit `feat(api): sales with fifo and serial costing`.

---

### Task 11: Expenses

**Files:**
- Create: `crates/api/src/ops/expense.rs`, `crates/api/src/routes/expenses.rs`, `crates/api/tests/expenses.rs`

**Interfaces:**
- Produces: `POST /expenses` `{ date, contact_id?, currency, rate?, memo?, payment, lines: [{ category_id, description, subtotal, tax }] }`. Category must be active and its level `is_expense()` (else 422). Posting per the table; payable open item; cash → full payment.

- [x] **Step 1: Write the failing tests:** `credit_expense_posts_to_category_level` (Renta 1 000 000 + 16 % → +OperatingExpenses 1 000 000 with category id, +VatInputPending 160 000, −AP 1 160 000); `isr_payment_as_income_tax_expense` (category level `income_tax`, exempt); `revenue_category_rejected` (422); `cash_expense_settles_immediately`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass.
- [x] **Step 5:** Commit `feat(api): expenses`.

---

### Task 12: Collections and payments

**Files:**
- Create: `crates/api/src/routes/settlements.rs`, `crates/api/tests/settlements.rs`
- Modify: `crates/api/src/ops/settlement.rs`

**Interfaces:**
- Produces: `POST /collections` and `POST /payments` `{ date, money_account_id, amount, rate?, memo?, allocations: [{ open_item_id, amount }] }`. Collections only take receivables, payments only payables (422 otherwise); 1–100 allocations, no repeated open item; each `amount` ≤ outstanding; inactive (cancelled) or settled items → 422 `"open item is not open"`. Uses `plan_settlement`/`write_settlement` from Task 9. Operation `contact_id` = the items' contact when they all share one, else `null`.

- [x] **Step 1: Write the failing tests** (both engines):
  - `partial_usd_collections_clear_exactly` (Review Focus 2): USD credit sale 1 000.00 + 16 % at 17.00 (AR base 1 972 000, VAT pending 272 000 base); collect 580.00 USD into a USD account at 18.00 and the rest 580.00 at 16.50 → outstanding, outstanding_base and vat_pending_base all 0; first posts FxGain 58 000, second FxLoss 29 000; sum of `VatOutputCollected` credits = 272 000.
  - `payment_from_mxn_account_for_usd_payable` (implied rate; FX gain when paying less base than carrying).
  - `one_collection_for_two_invoices` (split by `split_paid`, last gets the remainder).
  - `allocation_over_outstanding_rejected`, `wrong_kind_rejected`, `account_in_third_currency_rejected` (EUR account, USD invoice) → 422; nothing written.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): collections and payments with fx differences`.

---

### Task 13: Transfers and owner movements

**Files:**
- Create: `crates/api/src/ops/money.rs`, `crates/api/src/routes/money_movements.rs`, `crates/api/tests/money.rs`

**Interfaces:**
- Produces: `POST /transfers { date, from_account_id, to_account_id, amount_sent, amount_received?, rate?, memo? }` (same currency → `amount_received` absent and equal; different → `amount_received` required; base value `B` = `amount_sent` if the from-account is in base currency; else `amount_received` if the to-account is in base currency (`rate` refused); else `amount_sent` converted with `rate` (required)); `POST /owner-contributions` and `POST /owner-withdrawals { date, money_account_id, amount, rate?, memo? }`. Same account on both sides → 422. These operations do not touch the income statement (§7.8).

- [x] **Step 1: Write the failing tests:** `mxn_transfer_moves_balance`; `usd_to_mxn_transfer_records_both_amounts`; `owner_contribution_and_withdrawal_hit_equity`; `same_account_rejected`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): transfers and owner movements`.

---

### Task 14: Banxico exchange-rate suggestion

**Files:**
- Create: `crates/api/src/fx/{mod,banxico}.rs`, `crates/api/src/routes/exchange_rates.rs`, `crates/api/tests/exchange_rates.rs`
- Modify: `crates/api/src/{lib,config}.rs` (`AppState.fx: Option<Arc<dyn FxSource>>`; env `GRIDFLOW_BANXICO_TOKEN`, redacted in `Debug`; `GRIDFLOW_BANXICO_URL` default `https://www.banxico.org.mx/SieAPIRest/service/v1`), `crates/api/src/main.rs`, README files (how to get a free token and set it)

**Interfaces:**
- Produces:
  - `#[async_trait] pub trait FxSource: Send + Sync { async fn usd_fix(&self, on_or_before: NaiveDate) -> Result<Option<(NaiveDate, ExchangeRate)>, FxError>; }`.
  - `BanxicoFix { client: reqwest::Client (10 s timeout, rustls), base_url, token }`: `GET {base}/series/SF43718/datos/{date − 10 days}/{date}` with header `Bmx-Token`, `Accept: application/json`; parses `bmx.series[0].datos[] { fecha: "dd/mm/yyyy", dato: "17.1234" }`, skips non-numeric `dato` (e.g. `"N/E"`), returns the latest `fecha <= date`. The FIX is the rate Banxico publishes for that date; on a non-business day the last published one is used (§7.2).
  - `GET /api/v1/exchange-rates/suggested?currency=USD&date=YYYY-MM-DD` (any role) → `{ "currency": "USD", "date": "<rate date>", "rate": "17.123400", "source": "banxico_fix" }`. Base currency not MXN or currency not USD → 422; no source configured → 409 `fx_source_disabled`; upstream error or bad JSON → 502 `fx_source_error`; nothing published in the window → 404 `not_found`. The token never appears in logs or responses. The suggestion is only a suggestion: operations still take the `rate` the client sends (§7.2).

- [x] **Step 1: Write the failing tests** against a local Axum mock server on `127.0.0.1:0` (no network in tests):
  - `parses_the_latest_published_fix` (data for 13, 14 and 15 Jan with 15 as `"N/E"`, asking for 16 Jan → 14 Jan's value, rate micro exact).
  - `sends_the_token_header` (mock asserts `Bmx-Token`).
  - `disabled_source_is_409`, `upstream_500_is_502`, `non_usd_is_422`.
  - `config_debug_redacts_the_token`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): banxico fix exchange-rate suggestion`.

---

### Task 15: Inventory adjustments

**Files:**
- Create: `crates/api/src/ops/adjustment.rs`, `crates/api/src/routes/inventory_adjustments.rs`, `crates/api/tests/adjustments.rs`

**Interfaces:**
- Produces: `POST /inventory-adjustments { date, memo?, lines: [{ product_id, kind: "shrinkage" | "count", direction: "out" | "in", quantity, value_base?, serials? }] }` (§7.7). `shrinkage` only goes out. Out lines consume FIFO or serial items (status `written_off`); `in` lines (count surplus) create a layer with `cost_in = value_base` (required, ≥ 0) or, for serial products, new serial items with `value_base` split like purchases. Currency is the base currency; no tax. Posting per the table. Lines carry `cost_base` (out) or `subtotal_base = value_base` (in). `value_base: 0` is allowed, but an adjustment whose lines are all worth zero would post an entry with no lines and is refused with 422.

- [x] **Step 1: Write the failing tests:** `shrinkage_goes_to_shrinkage_account`; `count_shortage_goes_to_other_expenses`; `count_surplus_creates_layer_and_other_income`; `shrinkage_in_rejected` (422); `out_more_than_stock` → 409 `insufficient_stock`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): inventory adjustments`.

---

### Task 16: Customer and supplier returns

**Files:**
- Create: `crates/api/src/ops/returns.rs`, `crates/api/src/routes/returns.rs`, `crates/api/tests/returns.rs`
- Modify: `crates/api/src/ops/settlement.rs` (`plan_reduction`)

**Interfaces:**
- Produces:
  - `ops/settlement.rs::plan_reduction(entry: &mut EntryBuilder, item: &OpenItem, amount_doc: i64, amount_base: i64, vat_base: i64, refund: Option<(&MoneyAccount, Option<ExchangeRate>)>) -> Result<PendingSettlement, ApiError>` (`item` is the source document's open item, read with `lock_open_items`; written with `write_settlement`): reduces that open item first (`settle`, with `paid_base = carrying_base`, so no FX difference); whatever exceeds its outstanding amount is refunded from/to the refund account, which must be in the document currency (422 if missing or different; base value at the source document's rate). VAT of the reduced part comes off the pending VAT account; VAT of the refunded part comes off the collected/paid VAT account (`vat_refund = vat_base − vat_reduced`, posted with its sign). Used by Tasks 16 and 17.
  - `POST /customer-returns { date, sale_id, refund_account_id?, memo?, lines: [{ source_line_no, quantity, serials? }] }` (§7.7): allowed against sales from closed periods (dated in an open one). Per line: returned quantity + previously returned (active returns) ≤ sold quantity (422); revenue, tax and cost shares with `share_remaining` over the source line (`subtotal_base`, `tax_base`, `cost_base`, document `subtotal`/`tax`); non-serial goods come back as a new layer dated on the return with `cost_in = C_r`; serial goods: the same serial items return to `in_stock` with their original cost. `related_id = sale_id`.
  - `POST /supplier-returns { date, purchase_id, refund_account_id?, memo?, lines: [{ source_line_no, quantity, serials? }] }`: non-serial lines take from the purchase line's own layer (`qty_remaining < quantity` → 409 `layer_consumed`); `C_r = share(cost_remaining, q, qty_remaining)`; serial items must be `in_stock` (else 409 `serial_unavailable`) → `returned`. `related_id = purchase_id`.

- [x] **Step 1: Write the failing tests:** `partial_return_of_credit_sale_reduces_receivable_and_restocks_at_original_cost`; `return_of_paid_sale_refunds_from_account`; `returns_add_up_to_the_sale_exactly` (return 1 of 3 three times → revenue, VAT and cost reversed equal the sale's exactly); `serial_return_brings_back_the_same_piece`; `over_return_rejected`; `supplier_return_from_consumed_layer` → 409 `layer_consumed`; `supplier_return_reduces_payable_and_vat`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): customer and supplier returns`.

---

### Task 17: Sale and purchase discounts

**Files:**
- Create: `crates/api/src/ops/discount.rs`, `crates/api/src/routes/discounts.rs`, `crates/api/tests/discounts.rs`

**Interfaces:**
- Produces: `POST /sale-discounts` and `POST /purchase-discounts { date, operation_id, refund_account_id?, memo?, lines: [{ source_line_no, subtotal }] }` (§7.7). Tax uses the source line's treatment; base amounts use the source document's rate; total discounts on a line ≤ its subtotal (422). Sale discount: +Revenue `S` (category of the line) and `plan_reduction`. Purchase discount: if the line's layer is untouched (`qty_remaining == qty_in`) lower `cost_in` and `cost_remaining` by `S` (or, for serial lines whose items are all `in_stock`, lower each item's cost by its share); otherwise −CostOfSales `S` (§7.7 allows this simplification); then `plan_reduction`.
- Returns and discounts on one line add up exactly: a discount's subtotal plus the line's earlier active discounts and returns must not exceed the line's subtotal, and a return shares the subtotal, tax and base amounts left after active returns and discounts (its cost only after returns) over the quantity left after returns, so returning everything after a discount reverses exactly what the discount left.

- [x] **Step 1: Write the failing tests:** `sale_discount_reduces_revenue_vat_and_receivable`; `purchase_discount_on_untouched_layer_lowers_cost`; `purchase_discount_after_partial_sale_goes_to_cost_of_sales`; `discount_over_line_rejected`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): sale and purchase discounts`.

---

### Task 18: Cancellations

**Files:**
- Create: `crates/api/src/ops/cancel.rs`, `crates/api/tests/cancellations.rs`
- Modify: `crates/api/src/routes/operations.rs`

**Interfaces:**
- Produces: `POST /operations/{id}/cancel { date, memo? }` (Writer). Creates a `cancellation` operation with `cancels_id = id` whose entry is `JournalEntry::reverse(original)`, dated on the original's date when that date is still open, otherwise on `date` (which must be open) (§7.7). The original's status becomes `cancelled`. Rules (409 unless noted):
  - already cancelled → `already_cancelled`; `cancellation` and `depreciation` operations → `not_cancellable`;
  - any active dependent (`dependents`: returns, discounts, settlements of its open items by other operations) → `has_dependents` (the client cancels those first);
  - documents that created layers or serial items (purchase, count-in adjustment, customer return, opening): every such layer untouched and every serial item `in_stock`, else `layer_consumed`; effects: layers inactive, serial items `cancelled`;
  - documents that consumed stock (sale, out adjustment): consumptions are put back on their layers (`qty_remaining`/`cost_remaining` += taken), serial items back to `in_stock`;
  - customer return: its layers untouched (else `layer_consumed`), serial items back to `sold`; supplier return: its taken quantity back on the purchase layer, serial items back to `in_stock`;
  - its own open items become inactive with `outstanding = 0`; its settlements of other items are undone (outstanding, base and pending VAT add back the settled amounts);
  - asset purchase: only while no depreciation was posted and not disposed, asset `cancelled`; asset disposal: asset back to `active`;
  - money movements are reversed by the journal; the movement rows get negated copies under the cancellation operation so balances stay sums.

- [x] **Step 1: Write the failing tests** (both engines): `cancel_credit_purchase_restores_nothing_left` (layer inactive, payable inactive, journal net zero); `cancel_purchase_after_partial_sale_rejected` then `cancel_sale_then_purchase_works` (Review Focus 4); `cancel_collection_reopens_invoice` (outstanding, base and pending VAT restored); `cancel_invoice_with_collection_rejected` (`has_dependents`); `cancel_in_closed_period_posts_on_request_date` (close through 2027-01-31, cancel a 2027-01-10 sale with date 2027-02-03 → reversal dated 2027-02-03; with date 2027-01-31 → 409 `period_closed`) (Review Focus 3); `cancel_twice_rejected`; `viewer_cannot_cancel`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): cancellations`.

---

### Task 19: Fixed assets

**Files:**
- Create: `crates/api/src/ops/asset.rs`, `crates/api/src/routes/fixed_assets.rs`, `crates/api/tests/fixed_assets.rs`
- Modify: `crates/store/src/{model,tx,lib,contract}.rs`, both stores (+ `.sqlx`)

**Interfaces:**
- Produces:
  - Row `FixedAsset { id, operation_id, name, category: AssetCategory, cost_base, annual_rate_bp, in_service_date, depreciated_through, accumulated_base, status: AssetStatus, disposal_operation_id }`; `StoreTx`: `insert_fixed_asset`, `lock_fixed_assets(ids)`, `active_fixed_assets_for_update()`, `update_fixed_asset(id, depreciated_through, accumulated_base, status, disposal_operation_id)`; `Store::list_fixed_assets()`.
  - `ops/asset.rs::post_depreciation(ctx, asset, through) -> Vec<OperationDetail>`: one `depreciation` operation per month from `months_due`, each dated at that month end, amount `depreciation_for` (zero months stop the loop); updates the asset.
  - `POST /fixed-assets { date, contact_id?, currency, rate?, payment, name, category, subtotal, tax, annual_rate_bp?, in_service_date }` (§7.9): rate defaults to `default_rate_bp(category)`; posts per the table and creates the asset with the line's `subtotal_base` as cost.
  - `POST /fixed-assets/{id}/disposal { date, memo?, proceeds?: { money_account_id, subtotal, tax } }`: the account must be in base currency (422); first posts the depreciation still due through the last month end before `date` (each month must be open, else 409 `period_closed`), then the disposal entry per the table; asset `disposed`.
  - `GET /fixed-assets` → cost, accumulated depreciation and book value (§7.9 report data).

- [x] **Step 1: Write the failing tests:** contract `fixed_asset_round_trip`; API `buy_laptop_uses_lisr_rate` (computer → 3000 bp, cost 2 000 000 → monthly 50 000); `disposal_posts_pending_depreciation_then_gain` (bought 2027-01-10, sold 2027-04-15 for 1 900 000 + 16 % → depreciation Feb and Mar = 100 000, book 1 900 000, gain 0; second case sold for 2 000 000 → OtherIncome 100 000); `write_off_without_proceeds_is_a_loss`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): fixed assets with depreciation and disposal`.

---

### Task 20: Period close

**Files:**
- Create: `crates/api/src/ops/close.rs`, `crates/api/src/routes/periods.rs`, `crates/api/tests/periods.rs`

**Interfaces:**
- Produces: `POST /periods/close { through }` (owner). `through` must be a month end and after the current `closed_through` (422). In one transaction: `lock_settings` (so it waits for, and then blocks, posting transactions that hold the settings row `FOR SHARE`), `active_fixed_assets_for_update`, `post_depreciation(asset, through)` for each, `set_closed_through(through)`. Response `{ closed_through, depreciation_operations: [ids] }`. Closing is cumulative: closing March closes every earlier month. There is no reopening in Phase 2.

- [x] **Step 1: Write the failing tests:** `close_posts_depreciation_and_blocks_old_dates` (asset in service 2027-01-10, close 2027-03-31 → two depreciation operations, then a sale dated 2027-03-15 → 409 `period_closed`); `close_must_be_month_end_and_forward` (422); `bookkeeper_cannot_close` (403); `posting_racing_a_close` (start a sale dated in the month being closed and the close together with `tokio::join!` → either the sale is 201 and dated before the close took effect, or it is 409; never a 201 sale dated ≤ `closed_through` written after the close) (Review Focus 3).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): period close`.

---

### Task 21: Opening balances

**Files:**
- Create: `crates/api/src/ops/opening.rs`, `crates/api/src/routes/opening.rs`, `crates/api/tests/opening.rs`

**Interfaces:**
- Produces: `POST /opening` (owner) `{ date, money: [{ money_account_id, amount, rate? }], inventory: [{ product_id, quantity, cost_base, serials?: [{ serial, cost_base }] }], receivables: [{ contact_id, currency, amount, rate?, vat_pending_base, due_date? }], payables: [same], assets: [{ name, category, cost_base, annual_rate_bp?, in_service_date, accumulated_base }] }` (§7.7). Allowed only when there is no active opening (409 `opening_exists`) and `active_operations_exist(excluding [opening, cancellation])` is false (409 `opening_exists` with message "the opening must come before any other operation"); its date must be open. One `opening` operation: layers, serial items, open items (`original = outstanding = amount`), money movements, fixed assets with `depreciated_through` = the opening date's month end; entry per the table with OpeningBalanceEquity as the balancing line. It can be cancelled like any operation (Task 18 rules), after which a new opening is allowed again only while no other operation exists. Later operations dated before the opening date are rejected (Task 9 `check_date`).

- [x] **Step 1: Write the failing tests:** `opening_loads_all_balances` (stock, money, AR with pending VAT, AP, asset; equity line balances); `second_opening_rejected`; `opening_after_a_sale_rejected`; `operation_before_opening_date_rejected` (422); `redo_opening_before_other_operations` (cancel, then a new opening → 201).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): opening balances`.

---

### Task 22: Owner password recovery

**Files:**
- Create: `crates/api/src/cli.rs`, `crates/api/tests/password_reset.rs`
- Modify: `crates/api/src/main.rs`, `crates/api/src/routes/users.rs`, `crates/store/src/{lib,contract}.rs`, both stores, README files

**Interfaces:**
- Produces:
  - `Store::set_password(user_id, password_hash, activate: bool) -> Result<User, StoreError>`: one transaction; sets the hash, optionally activates, revokes all the user's sessions.
  - `gridflow-api reset-owner <username>` (owner decision 3C): opens the store from `GRIDFLOW_DATABASE_URL` like the server; the user must exist and have role `owner` (else exit 1 with a message); reads the new password twice without echo (`rpassword`) when stdin is a terminal, or one line from stdin otherwise; same password rules as the API (10–128 characters); hashes with Argon2id; `set_password(…, activate: true)`; prints `password reset for <username>; all their sessions were closed`. Plain `gridflow-api` (no arguments) still runs the server; unknown arguments print usage and exit 2.
  - `PUT /api/v1/users/{id}/password { password }` (owner only): same rules, `activate: false`, revokes the target's sessions; `204`.
  - Login rate limiting (owner decision 2A) is **not** in this phase; it is planned before server mode (Phase 6) and listed in `docs/ROADMAP.md`.

- [x] **Step 1: Write the failing tests:** contract `set_password_revokes_sessions`; API `owner_resets_another_users_password` (old token 401, new password logs in), `bookkeeper_cannot_reset` (403), `short_password_rejected` (422); CLI test runs the binary (`env!("CARGO_BIN_EXE_gridflow-api")`) with a temp SQLite URL and the password on stdin → exit 0, login works; non-owner username → exit 1.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): owner password recovery`.

---

### Task 23: Phase scenario, docs and timing

**Files:**
- Create: `crates/api/tests/scenario_hardware_store.rs`
- Modify: `README.md`, `README.es.md` (what the API can do now; Banxico token; `reset-owner`), `docs/ROADMAP.md` (Phase 2 ✅ when merged)

**Interfaces:**
- Consumes: everything above.

- [x] **Step 1: Write the scenario test** (both engines, no comments): setup → products (one serial laptop, one cable sold by the meter) → opening with stock and an MXN bank balance → USD credit purchase at a given rate → MXN payment of it → credit sale and partial collection → customer return → expense → fixed asset → close January → a sale dated in January is 409 → every journal entry balances and `account_balance` of AccountsReceivable equals the sum of open receivables' `outstanding_base`, of AccountsPayable equals minus the sum of open payables' `outstanding_base`, of Inventory equals the sum of `stock_value_base`.
- [x] **Step 2:** `cargo test --workspace` (PG URL set) → pass.
- [x] **Step 3:** Docker CI `docker compose -f docker-compose.ci.yml run --rm ci` → exit 0; note the warm run time in the PR (must stay well under 15 minutes).
- [x] **Step 4:** Update the READMEs and ROADMAP.
- [x] **Step 5:** Commit `test(api): hardware store scenario and phase 2 docs`.

---

## Phase 2 done when

- Tasks 1–23 are merged to `develop` with green CI on Linux, Windows and macOS.
- Every operation kind in the posting table is reachable through `/api/v1`, documented in `/docs`, and covered by tests on both engines.
- The scenario test proves the ledger agrees with receivables, payables, inventory and money balances.
