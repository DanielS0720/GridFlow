# GridFlow Phase 3 — Reports Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** First, close the Phase 2 follow-ups the owner decided on 2026-12-17, so that reports sit on correct data. Then, through the REST API, a business gets the eight MVP reports of spec §8.2 for any month, fiscal quarter, fiscal year or custom range, with automatic comparatives, as JSON, as an income-statement Sankey in SVG and PNG, and as corporate PDFs in Spanish or English carrying its own logo, data and brand colours. The business also picks a tax regime that drives a clearly labelled ISR estimate.

**Architecture:** Every number comes from the internal ledger (§7.8) and from the operation rows Phase 2 already writes. Owner decision D4-A (approved 2026-12-18): each engine sums in SQL only what is easy to keep the same in both (`GROUP BY` account and category over a date range, row reads for detail), inside one read-only snapshot transaction. Pure Rust in `gridflow-core` builds the statements: periods, comparatives, KPIs, the ISR estimate, the Sankey model and the Sankey geometry, computed once (§8.3). `gridflow-api/src/reports/` puts it together. It writes the Sankey SVG text, rasterises it to PNG with `resvg`, and compiles PDFs with the `typst` library from templates in `templates/`. The PDF embeds the same SVG, so the app, the PNG and the PDF show the same Sankey. Templates read their data only from a JSON file, never from strings pasted into Typst source.

**Tech Stack:** As Phase 2 (Rust 2024, Tokio, Axum 0.8, SQLx 0.9 `query!` with committed `.sqlx`, rust_decimal, utoipa). New in `gridflow-api`: `typst` 0.15 + `typst-pdf` 0.15 (Apache-2.0; the spec already decided Typst embedded as a library, §5.3), `resvg` **0.47** (Apache-2.0 OR MIT; pinned to the `usvg` 0.47 that Typst 0.15 already pulls in, so the tree has one copy; it brings `tiny-skia`, BSD-3-Clause), and `image` 0.25 (MIT OR Apache-2.0, already in the tree through Typst) to read image headers. Fonts: Inter (SIL OFL 1.1, owner decision D5-A, approved 2026-12-18), shipped as files with their licence. Check every version with `npx ctx7@latest` and crates.io before adding it. No network access at runtime: no Typst packages, no system fonts.

**Spec:** `docs/superpowers/specs/2026-12-16-gridflow-design.md` (Spanish; cited as §N), especially §7.3, §7.4, §7.5, §7.8, §7.9, §8, §13, §14 item 3, §16, §17, §18.

**Owner decisions of 2026-12-17, after Phase 2** (Task 1 records them in spec §18):
- **Q1:** a stock-out dated D (sale, out adjustment, supplier return) is refused when the product had no stock on D. Implemented with D1-A (Task 4).
- **Q2:** a collection or payment dated before its document is refused (`422`) (Task 3).
- **Q3:** a cross-currency settlement whose implied rate is implausible succeeds **with a warning** (Task 5; the reference rate and threshold are D2).
- **Q4:** product codes (SKU) **and names** are unique without regard to upper/lower case (Task 6).
- **Q5:** an operation that leaves a money account below zero succeeds with a warning (overdrafts exist) (Task 2).
- **Kept as they are:** the inventory-adjustment rules, VAT on credit returns with mixed rates, cancelling an asset disposal after a close, the accepted 1-cent rounding difference, zero-value lines, the opening, collecting a settled or cancelled invoice (Q14) and a fully collected invoice (Q15).
- **Period close only over finished months** (Q11): confirmed; already implemented in Phase 2 Task 20 (`through` ≤ the server's UTC date, 422 otherwise). No change.
- **Login rate limiting** stays in Phase 6.
- **Q13:** serial numbers of units returned to the supplier or written off can be reused (Task 7).
- **Tax regime:** a selector with presets plus "sin régimen" for someone not registered with the SAT (Tasks 10 and 14).
- **Branch protection on `develop`:** `lint` and `test-linux` required; the owner can bypass (already active).
- **Release v0.2.0:** prepared by the agent, merged into `main` by the owner, tagged by the agent (outside this plan).
- From the Phase 2 final review: `GET /operations` no longer truncates silently at 500 (Task 8).

## Decisiones del dueño (aprobadas el 2026-12-18)

El dueño aprobó el 2026-12-18 la recomendación de las siete: D1-A, D2-B (10 %), D3-A, D4-A, D5-A (Inter), D6-A, D7-A. Las tareas afectadas lo indican con "(D#)". También quedan aceptados el código 409 para `insufficient_stock_at_date` / `serial_unavailable_at_date` y el rechazo de devoluciones y descuentos con fecha anterior a su documento de origen (Tarea 3).

### D1 · Ventas con fecha atrasada: ¿de qué compras sale la mercancía? (Q1 · Tarea 4)

Ya decidiste rechazar una salida si "a esa fecha no había existencia". Falta definir qué cuenta como existencia, porque las ventas ya registradas "apartaron" capas PEPS concretas.
*Ejemplo:* compras 5 laptops el 1 de enero y 5 el 10 de enero. El 20 de enero vendes 5 (PEPS toma las del día 1). Hoy capturas, con fecha 5 de enero, una venta de 3 que olvidaste.

- **A. Solo capas con fecha ≤ D que sigan disponibles.** La venta del día 5 solo puede tomar de compras con fecha del 5 o anterior que no se hayan usado. En el ejemplo se **rechaza**, porque las del día 1 ya las tomó la venta del 20.
  - ✅ Nunca cambia el costo de ventas ya registrado: los reportes entregados no cambian solos (§4).
  - ✅ Garantiza que ninguna salida posterior quede "en negativo" (lo demuestra una prueba).
  - ✅ Sencillo; mismas reglas en ambas bases de datos.
  - ❌ Es conservador: rechaza casos que en la bodega sí eran posibles. Solución: registrar la venta con la fecha de hoy o hacer un ajuste.
- **B. Recalcular PEPS en cascada.** Se acepta la venta del 5 y se reasignan las capas de las ventas posteriores.
  - ✅ Acepta todo lo físicamente posible.
  - ❌ Cambia el costo de ventas de operaciones ya registradas, incluso en periodos cerrados. Contradice §4 y §7.7 (por eso la Fase 2 rechaza cancelar capas consumidas).
  - ❌ Mucho más complejo y lento.
- **C. Revisar solo la cantidad (saldo corrido) y tomar el costo de cualquier capa.**
  - ✅ Acepta más casos que A.
  - ❌ Una venta del día 5 podría llevar el costo de una compra del día 10: rompe PEPS.

**Decisión (aprobada): A.** Es la única que respeta "los reportes ya entregados no cambian". Error nuevo: `409 insufficient_stock_at_date` (y `409 serial_unavailable_at_date` para piezas con serie). Uso 409 y no 422 para que sea igual a `insufficient_stock`, que ya existe; puedes vetarlo.

### D2 · Tipo de cambio "sospechoso" en cobros y pagos: ¿contra qué comparar y con qué margen? (Q3 · Tarea 5)

*Ejemplo:* pagas una factura de 1,000 USD desde tu cuenta en pesos y escribes 1,700 en lugar de 17,000. GridFlow lo registra, pero debe avisarte.

- **A. Contra el tipo de cambio de la factura.**
  - ✅ Siempre existe.
  - ❌ Si la factura tiene meses, el dólar pudo moverse de verdad y saldrían avisos falsos.
- **B. Contra el último tipo de cambio registrado en GridFlow para esa moneda con fecha ≤ la del pago** (si no hay, el de la factura).
  - ✅ Cercano al mercado del día.
  - ✅ Sin internet.
  - ❌ Si el último tipo registrado era un error, compara contra un error.
- **C. Contra el FIX de Banxico del día.**
  - ✅ Es la referencia oficial.
  - ❌ Necesita internet al registrar y la clave de Banxico. Sin ella no hay aviso.

**Umbral:** 5 % (más avisos, algunos falsos), **10 %** (detecta errores de captura como un cero de más o de menos, con pocos avisos falsos) o 20 %.
**Decisión (aprobada): B con 10 %, fijo en el código** (sin pantalla de configuración). Aplica también a transferencias entre cuentas de distinta moneda. El aviso es `rate_deviation`.

### D3 · ISR pagado y "ISR estimado" en el mismo periodo (Tareas 10–11)

El diseño pide mostrar ambos "sin sumarlos dos veces" (§7.3). *Ejemplo:* en abril pagas el ISR de marzo (5,000) y el estimado de abril es 6,000.

- **A. Con estimación activa, la utilidad neta usa solo el estimado.** El ISR pagado se muestra aparte, como dato informativo ("ISR pagado en el periodo: 5,000").
  - ✅ No hay doble conteo, ni siquiera entre meses (el pago de abril es de marzo).
  - ❌ La utilidad neta del reporte difiere de la del libro interno. Se explica con una nota.
- **B. Completar hasta el estimado.** Se resta `máx(estimado, pagado)`.
  - ✅ Nunca resta menos de lo pagado.
  - ❌ Mezcla meses: un pago de marzo "tapa" el estimado de abril.
- **C. Restar ambos.**
  - ❌ Es justo el doble conteo que el diseño prohíbe.

**Decisión (aprobada): A.** Sin régimen o sin estimación, la utilidad neta resta el ISR registrado como gasto.

### D4 · ¿Dónde se hacen las sumas de los reportes? (Tareas 16–17)

- **A. La base de datos suma por cuenta y categoría (`GROUP BY`) y Rust arma los reportes.**
  - ✅ Transfiere poco (cientos de filas, no miles).
  - ✅ La lógica contable se escribe una sola vez en Rust (como la decisión 1B).
  - ✅ El SQL es simple e igual en SQLite y PostgreSQL.
  - ❌ Algunas lecturas de detalle (inventario a una fecha) necesitan SQL más elaborado.
- **B. Leer todas las líneas del libro y sumar en Rust.**
  - ✅ Cero SQL nuevo.
  - ❌ Un año de un negocio activo son decenas de miles de filas por reporte. Es lento con PostgreSQL remoto.
- **C. Cada reporte completo en SQL, uno por motor.**
  - ✅ Lo más rápido.
  - ❌ Duplica reglas contables en dos dialectos de SQL. Es justo lo que descartó la decisión 1B.

**Decisión (aprobada): A**, y todas las lecturas de un reporte dentro de una misma "foto" de solo lectura, para que no se mezclen datos de antes y después de una venta que entra a la mitad.

### D5 · Tipografía de los reportes (Tareas 21–23)

Para que el Sankey se vea idéntico en el PDF, el PNG y la app, la fuente debe viajar dentro del programa. Una fuente que cambia según la computadora cambia el diseño.

- **A. Inter (licencia SIL OFL 1.1)**, sans-serif corporativa, con acentos y ñ.
  - ✅ Look "reporte de empresa pública".
  - ✅ La misma fuente servirá en la app Slint (Fase 4).
  - ❌ Unos 1.2 MB más (4 grosores).
  - ❌ Su licencia OFL es distinta de MIT/Apache: permite incluirla en cualquier software, pero hay que agregar el archivo de licencia.
- **B. Solo las fuentes que trae Typst** (Libertinus Serif, New Computer Modern).
  - ✅ No suma licencias.
  - ❌ Es una serif "de tesis", no corporativa.
- **C. Las fuentes del sistema.**
  - ❌ Cada PC se ve distinto. Rompe "el Sankey idéntico" (§4).

**Decisión (aprobada): A (Inter).**

### D6 · Logo: dónde se guarda, límites y seguridad (Tarea 15)

- **A. Dentro de la base de datos** (una tabla con el archivo).
  - ✅ Viaja con el respaldo y con la migración a PostgreSQL.
  - ✅ Funciona igual en modo local y en servidor.
  - ❌ La BD crece unos KB.
- **B. Como archivo en disco junto a la API.**
  - ✅ Simple en modo local.
  - ❌ En servidor/Docker hay que montar un volumen; `pg_dump` no lo respalda y se pierde al mudarse.

**Límites propuestos:** 1 MB y 4096 × 4096 px como máximo. PNG/JPG verificados por su contenido real, no por el nombre.
**Seguridad del SVG:** un SVG puede traer código (scripts) o enlaces a archivos de tu PC. GridFlow lo "limpia" al subirlo: lo vuelve a escribir solo con formas, sin scripts ni referencias externas, y guarda la versión limpia.
**Decisión (aprobada): A con esos límites.**

### D7 · ¿Guardar reportes ya calculados (caché)? (Tareas 18–24)

- **A. Calcular siempre al pedirlo.**
  - ✅ Nunca muestra datos viejos.
  - ✅ Sin código extra.
  - ✅ Un periodo cerrado no cambia, porque nada puede registrarse en él.
  - ❌ Cada PDF tarda en generarse (estimado: menos de 1 s).
- **B. Caché por periodo, invalidado al registrar.**
  - ✅ PDFs repetidos instantáneos.
  - ❌ Más código y el riesgo de servir un reporte desactualizado.

**Decisión (aprobada): A.** Se mide en la Tarea 25. Si algún reporte pasa de 2 s, se replantea.

## Global Constraints

Phases 1–2 Global Constraints all still apply (English code and messages; money never a float: `i64` minor units, rates with 6 implied decimals, percentages and tax rates as basis points `bp`, `rust_decimal` for intermediate math, half away from zero; UUID v7; core without I/O; `/api/v1`; JSON errors `{"code","message"}`; both engines via the contract suite and `common::engines()`; Lock order; New migrations only; Records never edited; AGENTS.md loop). In addition:

- **Branches:** `feature/p3-tNN-<slug>` from `develop`.
- **Migrations this phase:** `0005_product_keys.sql` (Task 6), `0006_serial_reuse_live.sql` (Task 7), `0007_report_settings.sql` (Task 14), `0008_report_reads.sql` (Task 16), the same number in both engines. The contract `schema_version()` check moves with each.
- **Reports are read-only and on demand (D7-A).** Any signed-in user (owner, bookkeeper, viewer) can read every report. Settings and business identity writes are owner-only (`OwnerOnly`).
- **Ledger first (§7.8):** the income statement, expense breakdown and VAT report come from journal-line totals. Detail reports (sales, inventory, open items, money, assets) come from operation rows and must **reconcile with the ledger to the cent**, and a test pins each reconciliation.
- **Cancellations in reports:** an operation's effect is "in force" on date `D` when `op_date ≤ D` and it has no cancellation dated `≤ D` (view `operation_spans`, Task 16). Flow reports count a cancelled operation positively on its own date and negatively on its cancellation's date, which is exactly what the ledger does (§7.7: a closed period's report never changes).
- **Unposted depreciation (§7.9 "se calcula al consultar"):** for active assets, reports add the month-end depreciation not yet posted for months inside the range (`projected_depreciation`, Task 9). The income statement flags it with the note `unposted_depreciation`.
- **ISR estimate** is never posted to the ledger, is always labelled "ISR estimado / Estimated income tax", and is off for regime `none` (default, §7.3 "desactivado por defecto"). Exact ISR per regime stays out of scope (§3, §15).
- **Money in JSON:** integers in base-currency minor units. Percentages and margins are `*_bp` integers (`2500` = 25.00 %) or `null` when undefined (division by zero). Changes have a `trend`: `up` | `down` | `flat`.
- **Languages:** `lang=es|en`, defaulting to `settings.report_language`. Fixed labels come from `reports/i18n.rs`. User-entered names (categories, products, contacts, business) are never translated.
- **Fixed colours (§8.4):** profit `#2E7D32` (green), cost or loss `#C62828` (red), revenue and neutral `#546E7A`. Brand colours (`#RRGGBB`) are used only for headers, titles and accents.
- **Injection safety:** SVG text is XML-escaped. Typst templates receive every value through `json("data.json")` and never through string-built Typst source. Uploaded SVG logos are sanitised (D6).
- **Determinism:** the Sankey geometry is integer centi-pixels (`i64`, 1/100 px). SVG numbers are printed with exactly 2 decimals. Fonts are bundled, never system fonts, so identical input gives byte-identical SVG.
- **Clock:** "today" comes from `AppState.clock: Arc<dyn Clock>` (`SystemClock` = the server's UTC date, as Phase 2's period close; tests may use `FixedClock`). No code calls `Local::now()` directly for business dates.
- **Timing budget:** the whole `cargo test --workspace` (both engines) stays under 15 minutes in CI (target 10). Typst-heavy tests render each template once per language on SQLite only. The scenario renders the package PDF once per engine. Dev/test profiles build `typst*`, `krilla`, `resvg`, `tiny-skia` and `usvg` with `opt-level = 2` (Task 23).

## Review Focus

1. **A backdated stock-out that would steal stock already used by a later sale** → `409 insufficient_stock_at_date`, nothing written, and the later sale's cost unchanged. An invariant test proves that the running stock never goes negative at any date. Tests in Task 4.
2. **Reports that span a cancellation across periods** (a January sale cancelled in February after closing January) → January's report is unchanged; February shows the reversal. Sales by product equals P&L revenue; the inventory, receivables, payables and money reports equal their ledger balances to the cent at the report date. Tests in Tasks 16, 17, 19, 20 and 25.
3. **A loss-making or empty period** (costs above revenue, zero revenue, no data at all) → the Sankey has no negative or zero-width bands, no division by zero, a red "Pérdida neta" node equal to the net loss, and an empty period renders a "no data" Sankey and PDF instead of failing. Tests in Tasks 12, 13, 22 and 23.
4. **Hostile or odd identity text:** names with `<`, `&`, `"`, Typst markup (`#`, `$`, `[`), emoji, 200-character names, an SVG logo with `<script>`, `onload` or an external `href` → everything is escaped or sanitised, and the PDF and SVG still render. Tests in Tasks 15, 22 and 23.
5. **Period edges:** a fiscal year starting in April, 29 February, a custom range across years, entries dated exactly on `from`/`to` (counted once), a range longer than allowed → correct ranges or a `422`. Tests in Tasks 9 and 18.

---

## Report catalogue (spec §8.2)

| # | Report | Endpoint (`GET`, under `/api/v1/reports`) | Source | Comparatives |
|---|--------|-------------------------------------------|--------|--------------|
| 1 | Income statement + KPIs + Sankey | `/income-statement`, `/income-statement/sankey.svg`, `/income-statement/sankey.png` | `account_totals` + projected depreciation + ISR | previous, last year |
| 2 | Expense breakdown | `/expenses` | `account_totals` by level and category | previous, last year |
| 3 | Sales by category and product | `/sales` | `report_lines` (sale, customer_return, sale_discount) | previous, last year |
| 4 | Inventory at date + shrinkage of the period | `/inventory` | `stock_at` + `report_lines` (inventory_adjustment) + Shrinkage total | value at previous period end |
| 5 | VAT, cash basis | `/vat` | `account_totals` of the 4 VAT accounts, by month | previous, last year |
| 6 | Receivables / payables with ageing | `/receivables`, `/payables` | `open_items_at` | — |
| 7 | Money accounts: balances and movements | `/money-accounts` | `money_balances_at` + `money_movements_in` | — |
| 8 | Fixed assets | `/fixed-assets` | `fixed_assets_at` + projected depreciation | — |
| — | PDF of any report, and all eight together | `/{report}/pdf`, `/package/pdf` | the JSON of each report | as above |

Common query (`ReportQuery`, Task 18): `period=month|quarter|year|custom`, `year`, `month`, `quarter`, `from`, `to`, `compare=none|previous|last_year|both` (default `both`), `lang=es|en`. Point-in-time reports (4, 6, 7, 8) use `as_of` (default: the period's end, or today when no period is given). A period that ends after today is cut at today for point-in-time values only.

---

## File Structure

```
crates/core/src/
  report/mod.rs          # re-exports
  report/period.rs       # FiscalCalendar, PeriodSpec, DateRange, change_bp, margin_bp, Trend
  report/statement.rs    # AccountTotal, LineKey, StatementLine, Section, IncomeStatement
  report/isr.rs          # TaxRegime, IsrBasis, IsrConfig, IsrEstimate, RESICO table
  sankey/mod.rs          # re-exports
  sankey/model.rs        # SankeyNodeId, SankeyNodeKind, SankeyNode, SankeyLink, SankeyModel, from_statement
  sankey/layout.rs       # LayoutOptions, SankeyGeometry, NodeBox, LinkBand, layout()
  sankey/hit.rs          # HitTarget, SankeyGeometry::hit
  depreciation.rs        # + projected_depreciation
crates/store/src/
  report.rs              # ReportReader trait + row types (ReportLine, OpenItemAt, MoneyMovementRow, FixedAssetAt)
  model.rs               # + BusinessProfile, Logo, AdjustmentKind, product keys, settings fields
  lib.rs / tx.rs / contract.rs
crates/store-{sqlite,postgres}/
  migrations/0005_product_keys.sql … 0008_report_reads.sql
  src/report.rs          # ReportReader impl (read-only snapshot)
  src/keys.rs            # backfill_product_keys
crates/api/src/
  clock.rs               # Clock, SystemClock, FixedClock (Task 18)
  ops/warning.rs         # Warning (moved from purchase.rs, generalised)
  ops/fx_check.rs        # rate plausibility (Q3)
  reports/mod.rs         # assemble(): store snapshot → core statements → DTOs
  reports/query.rs       # ReportQuery parsing/validation → PeriodSpec/as_of/compare/lang
  reports/i18n.rs        # Lang, Label, text()
  reports/format.rs      # money/percent/date formatting per Lang
  reports/build/{income,expenses,sales,inventory,vat,open_items,money,assets}.rs
  reports/svg.rs         # Sankey SVG writer
  reports/png.rs         # resvg rasteriser
  reports/fonts.rs       # bundled font bytes
  reports/pdf.rs         # ReportWorld (typst::World), render_pdf()
  routes/reports.rs      # report endpoints + DTOs
  routes/business_profile.rs  # profile + logo endpoints
templates/               # base.typ + one .typ per report + package.typ (spec §5.2)
assets/fonts/            # Inter-{Regular,Medium,SemiBold,Bold}.ttf + OFL.txt (D5)
crates/api/tests/        # reports_*.rs, business_profile.rs, scenario_quarter_reports.rs
```

---

## Part A — Phase 2 follow-ups

### Task 1: Record the owner's decisions and the Phase 3 roadmap

**Files:**
- Modify: `docs/superpowers/specs/2026-12-16-gridflow-design.md` (§18), `docs/ROADMAP.md`
- Create: `docs/superpowers/plans/2026-12-17-phase-3-reports.md` (this plan, if not already on `develop`)

**Interfaces:** none (docs).

- [x] **Step 1:** Append to spec §18 a block headed `**2026-12-17, al terminar la Fase 2** [Decisión del dueño]:`, numbered from 4. It holds one item each for Q1 (rule + D1 answer), Q2, Q3 (+ D2 answer), Q4 (codes and names), Q5, Q13, the tax regime (presets `none`, `resico_pf`, `actividad_empresarial`, `persona_moral_general`, `custom`; exact ISR still out of scope), close only over finished months (confirmed, already in Phase 2), the "se queda así" list (inventory adjustments, VAT on credit returns with mixed rates, cancelling a disposal after close, the accepted 1-cent rounding, zero-value lines, Q14, Q15), login rate limiting in Phase 6, branch protection (`lint` + `test-linux`, owner bypass), operations pagination, and one item per answered D3–D7.
- [x] **Step 2:** ROADMAP: Phase 3 row → plan link, 🔄, `0/25 tareas`. Add a "Fase 3 — detalle" table (T1–T25, one Spanish line each). In "Decisiones pendientes del dueño", strike the regime row as implemented in Phase 3 and replace the plan row with the D1–D7 status.
- [x] **Step 3:** Commit `docs: record owner decisions after phase 2 and plan phase 3`.

---

### Task 2: General warnings and negative money balances (Q5)

**Files:**
- Create: `crates/api/src/ops/warning.rs`
- Modify: `crates/api/src/ops/{mod,purchase,money,settlement,expense,asset,returns,discount,sale}.rs`, every route returning `PostedOperationResponse`, `crates/store/src/{tx,contract}.rs`, both stores' `tx.rs` (+ `.sqlx`)
- Test: `crates/api/tests/money.rs`, `crates/api/tests/settlements.rs`

**Interfaces:**
- Produces:
  - `pub struct Warning { pub code: String, pub message: String, pub product_id: Option<Uuid>, pub money_account_id: Option<Uuid> }` (None fields skipped in JSON). Codes: `serial_suggested` (existing; `product_id` set), `negative_balance` (`money_account_id` set), `rate_deviation` (Task 5). This is an API shape change (`product_id` becomes optional and `message` is added), noted in the PR.
  - `StoreTx::money_account_balance(&mut self, id: Uuid) -> Result<(i64, i64), StoreError>`: sum of `amount`, `amount_base` of the account's movements, including rows this transaction wrote.
  - `PostingContext::write_money_movements(&mut self, rows: &[MoneyMovement]) -> Result<(), ApiError>`: the only way ops write movements. It remembers the accounts that received a negative row.
  - `PostingContext::finish(self, op_id: Uuid) -> Result<(OperationDetail, Vec<Warning>), ApiError>`: before `commit`, a `negative_balance` warning for each remembered account whose balance is `< 0`, with the message `"money account <name> is at <amount> <currency>"`. `commit` stays as a thin wrapper.

- [x] **Step 1: Write the failing tests:** contract `money_account_balance_sees_own_writes`; API (both engines) `withdrawal_below_zero_warns` (account at 100.00, withdraw 150.00 → 201, one warning `negative_balance` with that account id, balance −5000); `transfer_below_zero_warns_only_for_the_source`; `cash_expense_below_zero_warns`; `payment_within_balance_has_no_warning`; `serial_suggested_warning_keeps_product_id` (existing shape plus `message`).
- [x] **Step 2:** `cargo test --workspace` → the new tests fail.
- [x] **Step 3:** Implement. Move `Warning` out of `purchase.rs`; route every movement write through `write_money_movements`.
- [x] **Step 4:** `cargo test --workspace` (PG URL set) → pass; `bash scripts/sqlx-check.sh` → pass.
- [x] **Step 5:** Commit `feat(api): warn when an operation leaves a money account below zero`.

---

### Task 3: Date rules: settlements, returns and discounts (Q2)

**Files:**
- Modify: `crates/api/src/ops/{settlement,returns,discount}.rs`, `crates/store/src/tx.rs` + both stores
- Test: `crates/api/tests/{settlements,returns,discounts}.rs`

**Interfaces:**
- Produces:
  - `StoreTx::operation_dates(&mut self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError>`.
  - Rules (all `422 validation_error`): a collection or payment dated before the date of the document of any open item it settles (`"date must not be before the date of the document it settles"`); a customer or supplier return, or a sale or purchase discount, dated before its source document. This extends Q2 to the same mistake; the owner accepted it on 2026-12-18.

- [x] **Step 1: Write the failing tests:** `collection_before_invoice_rejected` (sale 2027-02-10, collection 2027-02-09 → 422; on 2027-02-10 → 201); `payment_before_purchase_rejected`; `return_before_sale_rejected`; `discount_before_purchase_rejected`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass (both engines).
- [x] **Step 5:** Commit `feat(api): date rules for settlements, returns and discounts`.

---

### Task 4: Stock-outs only take stock that existed on their date (Q1, D1-A)

**Files:**
- Modify: `crates/store/src/tx.rs` (+ contract), both stores' `inventory.rs` (+ `.sqlx`), `crates/api/src/ops/stock.rs`, `crates/api/src/ops/adjustment.rs`, `crates/api/src/ops/returns.rs`, `crates/api/src/error.rs`
- Test: `crates/api/tests/{sales,adjustments,returns}.rs`, `crates/api/tests/stock_dates.rs`

**Interfaces:**
- Produces:
  - `StoreTx::open_layers(&mut self, product_id: Uuid, through: NaiveDate) -> Result<Vec<InventoryLayer>, StoreError>`: only layers with `layer_date <= through` (signature change; every caller passes the operation date).
  - `StoreTx::serial_stock_dates(&mut self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError>`: for each item, the date of the operation of its latest `in` movement.
  - `ApiError::InsufficientStockAtDate { product: String, date: NaiveDate, available: Quantity }` → `409 insufficient_stock_at_date`, message `"insufficient stock for <product> on <date>: <available> available"`. It is raised when the FIFO take at the date fails but the product's total open stock would cover it. Otherwise the existing `insufficient_stock` applies. A serial item whose latest `in` date is after the operation date → `409 serial_unavailable_at_date`.
  - The invariant this keeps (doc comment on `StockTake::take`): every consumption takes only from layers dated on or before it, so the running stock is never negative on any date.

- [x] **Step 1: Write the failing tests** (both engines):
  - `backdated_sale_before_purchase_rejected`: purchase 5 on 2027-01-10, sale of 1 dated 2027-01-05 → 409 `insufficient_stock_at_date`; dated 2027-01-10 → 201.
  - `backdated_sale_cannot_take_stock_used_later` (the D1 example): buy 5 on 01-01 and 5 on 01-10, sell 5 on 01-20, then sell 3 dated 01-05 → 409; the 01-20 sale's consumptions and cost are unchanged.
  - `backdated_sale_takes_only_older_layers`: buy 5 at 100 on 01-01, buy 5 at 200 on 01-10, sell 2 dated 01-05 → cost 200 (2 × 100).
  - `running_stock_never_negative`: a deterministic sequence of 30 purchases, sales and adjustments on random-but-seeded dates (fixed seed list in the test). For every date, Σ layers dated ≤ d minus Σ consumptions whose operation is dated ≤ d is ≥ 0.
  - `serial_sold_before_it_arrived_rejected` → 409 `serial_unavailable_at_date`.
  - `out_adjustment_before_stock_rejected`; `supplier_return_dated_before_purchase_rejected` (422, from Task 3's rule).
  - `error_maps_to_409_with_date` in `error.rs`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): stock-outs only take stock that existed on their date`.

---

### Task 5: Rate plausibility warning for cross-currency settlements and transfers (Q3, D2-B)

**Files:**
- Create: `crates/api/src/ops/fx_check.rs`
- Modify: `crates/api/src/ops/{settlement,money}.rs`, `crates/store/src/tx.rs` (+ contract), both stores (+ `.sqlx`)
- Test: `crates/api/tests/settlements.rs`, `crates/api/tests/money.rs`

**Interfaces:**
- Consumes: `Warning` (Task 2).
- Produces:
  - `pub const RATE_WARNING_BP: i64 = 1000;` (D2: 10 %).
  - `StoreTx::latest_rate(&mut self, currency: Currency, on_or_before: NaiveDate) -> Result<Option<ExchangeRate>, StoreError>`: `rate_micro` of the newest active operation in `currency` with a rate, by date then id.
  - `pub fn implied_rate(base_amount: i64, base: Currency, foreign_amount: i64, foreign: Currency) -> Result<ExchangeRate, ApiError>` (minor units of both currencies respected; `rust_decimal`; half away from zero to 6 decimals).
  - `pub fn deviation_bp(rate: ExchangeRate, reference: ExchangeRate) -> i64` = `round(|rate − reference| × 10 000 / reference)`.
  - `pub async fn rate_warning(ctx: &mut PostingContext, currency: Currency, date: NaiveDate, rate: ExchangeRate, fallback: Option<ExchangeRate>) -> Result<Option<Warning>, ApiError>`: reference = `latest_rate(currency, date)`, else `fallback` (the document's rate), else none. Warns when `deviation_bp > RATE_WARNING_BP`, with code `rate_deviation` and the message `"the rate 1.700000 differs 90.00% from the last recorded rate 17.000000"`.
  - Used by: a base-currency account paying or collecting foreign items (implied rate from `account_amount / Σ allocated amounts`); a foreign account with an explicit `rate`; a transfer between accounts of different currencies.

- [x] **Step 1: Write the failing tests:** unit `implied_rate_respects_minor_units` (17 000.00 MXN for 1 000.00 USD → `17.000000`); `deviation_bp_examples` ((18, 17) → 588; (1.7, 17) → 9000; (17, 17) → 0). API `typo_rate_payment_warns` (USD purchase at 17, MXN payment of 1 700.00 for 1 000.00 USD → 201 with `rate_deviation`); `normal_payment_has_no_warning` (payment at 17.50 → none); `reference_is_latest_recorded_rate` (invoice at 17, a later USD purchase at 20, payment at 19.8 → no warning); `cross_currency_transfer_warns`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass (both engines).
- [x] **Step 5:** Commit `feat(api): warn on implausible exchange rates in settlements and transfers`.

---

### Task 6: Case-insensitive product codes and names (Q4)

**Files:**
- Create: `crates/store-sqlite/migrations/0005_product_keys.sql`, `crates/store-postgres/migrations/0005_product_keys.sql`, `crates/store-sqlite/src/keys.rs`, `crates/store-postgres/src/keys.rs`
- Modify: `crates/store/src/{model,lib,contract}.rs`, both stores' `lib.rs` (`create_product`, `update_product`, `connect`) (+ `.sqlx`), `crates/api/src/routes/products.rs` (docs)
- Test: contract; `crates/store-sqlite/tests/file_backed.rs`; `crates/api/tests/master_data.rs`

**Interfaces:**
- Produces:
  - `pub fn product_key(text: &str) -> String` in `gridflow-store`: trim, then Unicode `to_lowercase()` (so `"ÁRBOL"` = `"árbol"`; accents stay distinct: `"cafe"` ≠ `"café"`).
  - Migration: `ALTER TABLE products ADD COLUMN sku_key TEXT; ADD COLUMN name_key TEXT; CREATE UNIQUE INDEX products_sku_ci_unique ON products (sku_key); CREATE UNIQUE INDEX products_name_ci_unique ON products (name_key);` (NULLs never collide). The keys are computed in Rust, because SQLite's `lower()` only folds ASCII.
  - `backfill_product_keys(pool)`: runs in `connect` after migrating, in one transaction, over products with NULL keys in id order. On a collision it renames the newer product: name → `"<name> (2)"`, `"(3)"`…, SKU → `"<sku>-2"`…, and logs a WARN naming the product id (agent decision, vetoable: never fail to start, never merge products).
  - Writes set both keys. Conflicts: `sku_taken`, `name_taken` (409).

- [x] **Step 1: Write the failing tests:** contract `product_sku_and_name_are_case_insensitive` (`"ABC-1"` then `"abc-1"` → `sku_taken`; name `"Cable USB"` then `"cable usb "` → `name_taken`; `"Árbol"` vs `"árbol"` → `name_taken`); file-backed `backfill_renames_existing_duplicates` (a v4 file with products `"Cable"` and `"CABLE"` → after connect: `"Cable"`, `"CABLE (2)"`; keys filled); API `create_product_with_other_case_sku_409`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass; `bash scripts/sqlx-check.sh`.
- [x] **Step 5:** Commit `feat(store): case-insensitive product codes and names`.

---

### Task 7: Serial numbers free again after a supplier return or a write-off (Q13)

**Files:**
- Create: `crates/store-sqlite/migrations/0006_serial_reuse_live.sql`, `crates/store-postgres/migrations/0006_serial_reuse_live.sql`
- Modify: `crates/store/src/tx.rs` (doc of `serial_items`), both stores' `inventory.rs` (+ `.sqlx`), `crates/api/src/ops/cancel.rs`
- Test: contract; `crates/api/tests/{purchases,cancellations}.rs`

**Interfaces:**
- Produces:
  - Migration: `DROP INDEX serial_items_live; CREATE UNIQUE INDEX serial_items_live ON serial_items (product_id, serial) WHERE status IN ('in_stock','sold');`. `sold` stays reserved because a customer return brings that same unit back to `in_stock` (§7.7).
  - `StoreTx::serial_items(product_id, serials)`: for each serial, the live item (`in_stock` or `sold`) if there is one, else the newest by id.
  - Cancelling a supplier return or a write-off adjustment that would bring an item back to `in_stock` while another live item has its serial → `409 serial_taken`, nothing written.

- [x] **Step 1: Write the failing tests:** contract `returned_and_written_off_serials_are_free`; API `serial_reused_after_supplier_return` (buy SN1, return it to the supplier, buy SN1 again → 201, two items, one `returned`, one `in_stock`); `serial_reused_after_write_off`; `sold_serial_still_blocks` (409 `serial_taken`); `cancel_supplier_return_when_serial_reused` → 409 `serial_taken`; `sale_picks_the_live_item`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(store): reuse serial numbers of returned or written-off units`.

---

### Task 8: Operations list pagination

**Files:**
- Modify: `crates/store/src/{model,lib,contract}.rs`, both stores' `operations.rs` (+ `.sqlx`), `crates/api/src/routes/operations.rs`
- Test: contract; `crates/api/tests/cancellations.rs` or a new `crates/api/tests/operations_list.rs`

**Interfaces:**
- Produces:
  - `OperationFilter` gains `after: Option<(NaiveDate, Uuid)>` (exclusive, in the list order: date desc, id desc) and `limit: u32` (1..=500, default 500).
  - `Store::list_operations` returns at most `limit` rows. The API asks for `limit + 1` to detect more.
  - `GET /operations?limit=&cursor=` → `{ operations, next_cursor: string | null }`. The cursor is opaque text `"<YYYY-MM-DD>_<uuid>"` (a malformed one → 422). `limit` outside 1..=500 → 422.

- [x] **Step 1: Write the failing tests:** contract `list_operations_pages_without_gaps_or_repeats` (7 operations on 3 dates, pages of 3 → 3+3+1, union equals the full list, same order); API `operations_next_cursor_walks_all_pages` (limit 2 over 5 operations → 3 pages, last `next_cursor: null`); `bad_cursor_422`; `limit_501_422`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): paginate the operations list`.

---

## Part B — Report math in `gridflow-core`

### Task 9: Periods, comparatives and projected depreciation

**Files:**
- Create: `crates/core/src/report/mod.rs`, `crates/core/src/report/period.rs`
- Modify: `crates/core/src/lib.rs`, `crates/core/src/depreciation.rs`, `crates/core/src/error.rs` (`InvalidPeriod`)

**Interfaces:**
- Produces:
  - `pub struct DateRange { pub from: NaiveDate, pub to: NaiveDate }` (inclusive; `new` rejects `from > to`); `days() -> i64`; `months() -> Vec<DateRange>` (calendar-month pieces, clipped).
  - `pub enum PeriodSpec { Month { year: i32, month: u32 }, Quarter { year: i32, quarter: u32 }, Year { year: i32 }, Custom(DateRange) }`. A fiscal year is named by the calendar year it **starts** in.
  - `pub struct FiscalCalendar { pub start_month: u32 }` (1..=12, `InvalidPeriod` otherwise) with `resolve(&self, &PeriodSpec) -> Result<DateRange, CoreError>`, `previous(&self, &PeriodSpec) -> PeriodSpec`, `same_period_last_year(&self, &PeriodSpec) -> PeriodSpec`.
  - `pub enum Trend { Up, Down, Flat }`; `pub fn change_bp(current: i64, previous: i64) -> Option<i64>` = `round((current − previous) × 10 000 / |previous|)`, `None` when `previous == 0`; `pub fn trend(current, previous) -> Trend`; `pub fn margin_bp(amount: i64, revenue: i64) -> Option<i64>` (`None` when `revenue <= 0`).
  - `pub fn projected_depreciation(cost: i64, accumulated: i64, rate_bp: u32, in_service: NaiveDate, depreciated_through: Option<NaiveDate>, range: DateRange) -> Result<Vec<(NaiveDate, i64)>, CoreError>`: walks `months_due(in_service, depreciated_through, range.to)` with `depreciation_for`, carrying the running accumulation, and keeps the month ends inside `range`.

- [x] **Step 1: Write the failing tests:**
  - `calendar_year_quarters`: start 1, Q1 2027 → 2027-01-01..2027-03-31; Year 2027 → 2027-01-01..2027-12-31.
  - `fiscal_year_starting_april`: start 4, Q1 2027 → 2027-04-01..2027-06-30; Q4 2027 → 2028-01-01..2028-03-31; Year 2027 → 2027-04-01..2028-03-31.
  - `previous_periods`: Month 2027-01 → Month 2026-12; Quarter 2027 Q1 → Quarter 2026 Q4; Custom 2027-03-10..2027-03-19 → 2027-02-28..2027-03-09 (same 10 days).
  - `same_period_last_year_clamps_feb_29`: Custom 2028-02-29..2028-03-01 → 2027-02-28..2027-03-01; Month 2028-02 → Month 2027-02.
  - `invalid_specs`: month 13, quarter 5, start month 0, `from > to` → `InvalidPeriod`.
  - `change_and_margin`: `change_bp(1000, 800)` = 2500; `(800, 1000)` = −2000; `(−50, −100)` = 5000; `(5, 0)` = None; `margin_bp(250, 1000)` = 2500; `(1, 3)` = 3333; `(2, 3)` = 6667; `(5, 0)` = None; `trend(5, 5)` = Flat.
  - `projected_depreciation_inside_range`: cost 2 000 000, 3000 bp, in service 2027-01-10, none posted, range 2027-03-01..2027-04-30 → [(2027-03-31, 50 000), (2027-04-30, 50 000)]; with `depreciated_through` 2027-03-31 → [(2027-04-30, 50 000)]; the last month only takes what is left.
- [x] **Step 2:** `cargo test -p gridflow-core` → fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(core): report periods, comparatives and projected depreciation`.

---

### Task 10: Tax regimes and the ISR estimate (D3-A)

**Files:**
- Create: `crates/core/src/report/isr.rs`

**Interfaces:**
- Consumes: `DateRange` (Task 9).
- Produces:
  - `pub enum TaxRegime { None, ResicoPf, ActividadEmpresarial, PersonaMoralGeneral, Custom }` (serde `none`, `resico_pf`, `actividad_empresarial`, `persona_moral_general`, `custom`; `key()`/`from_key()`).
  - `pub enum IsrBasis { Income, OperatingProfit }` (serde snake_case).
  - `pub struct IsrConfig { pub regime: TaxRegime, pub rate_bp: Option<u32>, pub basis: Option<IsrBasis> }` and `fn validate(&self, base: Currency) -> Result<IsrConfig, CoreError>` (new variant `InvalidTaxRegime(&'static str)`). It returns the normalised config:
    - `none`: rate and basis must be absent.
    - `resico_pf`: base currency must be MXN; rate and basis must be absent.
    - `actividad_empresarial`: rate required (1..=10 000); basis absent or `operating_profit` (`income` rejected); normalised to `Some(OperatingProfit)`, so `validate` is idempotent.
    - `persona_moral_general`: rate defaults to 3000; any explicit rate 1..=10 000; basis absent or `operating_profit`; normalised to `Some(OperatingProfit)`.
    - `custom`: rate and basis both required.
  - `pub const RESICO_PF_BRACKETS: [(i64, u32); 5] = [(2_500_000, 100), (5_000_000, 110), (8_333_333, 150), (20_833_333, 200), (350_000_000, 250)];` (monthly income in centavos "hasta", rate bp, applied to the **whole** amount). Doc comment: LISR art. 113-E, *pending verification against the official text before release*.
  - `pub fn resico_month(income: i64) -> (i64, bool)`: (tax, `exceeds_limit`). Income ≤ 0 → (0, false). Above 350 000 000, 2.50 % and `true`.
  - `pub struct IsrEstimate { pub regime: TaxRegime, pub basis_amount: i64, pub rate_bp: Option<u32>, pub amount: i64, pub exceeds_resico_limit: bool }`.
  - `pub fn estimate_isr(config: &IsrConfig, revenue: i64, operating_profit: i64, cash_income_by_month: &[(DateRange, i64)]) -> Option<IsrEstimate>`. `none` → `None`. `resico_pf` → Σ `resico_month` over the months given. The others → `round(max(0, basis) × rate_bp / 10 000)`, with basis = revenue (`Income`) or operating profit.

- [x] **Step 1: Write the failing tests:** `regime_validation` (each rule above; `resico_pf` with USD base → error; `persona_moral_general` default rate 3000); `resico_brackets_are_inclusive` (2 500 000 → 25 000; 2 500 001 → 27 500; 6 000 000 → 90 000; 0 → 0; 400 000 000 → (10 000 000, true)); `resico_quarter_sums_months` ([2 000 000, 6 000 000, 2 500 000] → 135 000); `custom_on_operating_profit` (op profit 370 000, 3000 bp → 111 000); `operating_loss_estimates_zero`; `none_is_off`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(core): tax regimes and isr estimate`.

---

### Task 11: The income statement

**Files:**
- Create: `crates/core/src/report/statement.rs`

**Interfaces:**
- Consumes: `IsrEstimate` (Task 10), `margin_bp` (Task 9).
- Produces:
  - `pub struct AccountTotal { pub account: AccountRef, pub category_id: Option<Uuid>, pub debit: i64, pub credit: i64 }` (what the store returns, Task 16).
  - `pub enum LineKey { Category(Uuid), Uncategorized, Shrinkage, Depreciation, FxGain, FxLoss, OtherUncategorized }` (serde as strings `"category:<uuid>"`, `"uncategorized"`, …, `"other_uncategorized"`). `OtherUncategorized` is OtherIncome/OtherExpenses without a category: asset disposals and inventory count adjustments both post there (Phase 2) and the ledger cannot tell them apart. Labels (Task 18): es "Otros sin categoría", en "Other, uncategorized".
  - `pub struct StatementLine { pub key: LineKey, pub amount: i64 }`, `pub struct Section { pub lines: Vec<StatementLine>, pub total: i64 }` (lines by descending amount, then key).
  - `pub struct IncomeStatement { pub range: DateRange, pub revenue: Section, pub cost_of_sales: Section, pub gross_profit: i64, pub operating_expenses: Section, pub operating_profit: i64, pub other_income: Section, pub other_expenses: Section, pub profit_before_tax: i64, pub income_tax_recorded: Section, pub isr_estimate: Option<IsrEstimate>, pub net_profit: i64, pub unposted_depreciation: i64 }` with `gross_margin_bp()`, `operating_margin_bp()`, `net_margin_bp()`.
  - `IncomeStatement::build(range: DateRange, totals: &[AccountTotal], unposted_depreciation: i64) -> Result<IncomeStatement, CoreError>`. Mapping:
    - Revenue → revenue (credit − debit).
    - CostOfSales → cost of sales by category; Shrinkage → line `Shrinkage` (§7.4).
    - OperatingExpenses by category; Depreciation + `unposted_depreciation` → line `Depreciation`.
    - OtherIncome by category (none → `OtherUncategorized`); FxGain → `FxGain`.
    - OtherExpenses by category (none → `OtherUncategorized`); FxLoss → `FxLoss`.
    - IncomeTax → `income_tax_recorded`.
    - Expenses are debit − credit. Balance-sheet and money accounts are ignored. A negative debit, credit or `unposted_depreciation` is `InvalidAmount`; overflow is `Overflow`.
  - `pub fn apply_isr(&mut self, estimate: Option<IsrEstimate>) -> Result<(), CoreError>` (`Overflow`; the statement is untouched on error): D3-A. With an estimate, `net_profit = profit_before_tax − estimate.amount` and `income_tax_recorded` stays informative. Without one, `net_profit = profit_before_tax − income_tax_recorded.total`.

- [x] **Step 1: Write the failing tests:** `builds_the_reference_statement`: the totals are Revenue credit 700 000 (cat A) + 300 000 (cat B), CostOfSales 400 000, Shrinkage 20 000, OperatingExpenses Rent 150 000, Depreciation 50 000, unposted 10 000, FxGain 5 000, FxLoss 2 000, OtherExpenses (no category) 3 000, IncomeTax 30 000. Expected: gross 580 000, operating 370 000, before tax 370 000, net 340 000, margins 5800 / 3700 / 3400 bp. `estimate_replaces_recorded_isr`: the same totals plus the custom 30 % estimate → net 259 000, `income_tax_recorded.total` 30 000. `reversals_net_out`: a revenue debit in the period (a cancellation) lowers revenue. `zero_revenue_margins_are_none`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(core): income statement from ledger totals`.

---

### Task 12: Sankey model from the income statement

**Files:**
- Create: `crates/core/src/sankey/mod.rs`, `crates/core/src/sankey/model.rs`

**Interfaces:**
- Consumes: `IncomeStatement` (Task 11).
- Produces:
  - `pub enum SankeyNodeId { RevenueCategory(Option<Uuid>), Revenue, OtherIncome, NetLoss, CostOfSales, GrossProfit, CostCategory(Option<Uuid>), Shrinkage, OperatingExpenses, OperatingProfit, OpexCategory(Option<Uuid>), Depreciation, ProfitBeforeTax, OtherExpenses, IncomeTax, EstimatedIncomeTax, NetProfit }` (stable string keys, e.g. `"revenue_category:<uuid>"`, `"revenue_category:none"`).
  - `pub enum SankeyNodeKind { Revenue, Cost, Profit, Loss, Tax }` (colour: Revenue → neutral, Cost/Tax/Loss → red, Profit → green).
  - `pub struct SankeyNode { pub id: SankeyNodeId, pub kind: SankeyNodeKind, pub column: u8, pub value: i64 }`, `pub struct SankeyLink { pub source: usize, pub target: usize, pub value: i64 }`, `pub struct SankeyModel { pub nodes: Vec<SankeyNode>, pub links: Vec<SankeyLink> }` with `validate() -> Result<(), CoreError>`: unique node ids, every value > 0, link indices in range, `source.column < target.column`, and a node's inflow and outflow (when it has them) both equal its value, so inflow = outflow for every node that has both (`InvalidAmount`; `Overflow` on sums).
  - `SankeyNodeId::{key, from_key, kind, column}`; the module is `gridflow_core::sankey` (`pub mod sankey`).
  - `pub fn from_statement(s: &IncomeStatement) -> Result<SankeyModel, CoreError>`. Columns follow §7.4 (nodes are ordered by column, then in this order; category nodes in statement line order):
    - 0: revenue categories.
    - 1: Ingresos, Otros ingresos, Pérdida neta.
    - 2: Costo de ventas, Utilidad bruta.
    - 3: cost categories + Mermas, Gastos de operación, Utilidad de operación.
    - 4: operating-expense categories + Depreciación, Otros gastos, Utilidad antes de impuestos.
    - 5: ISR / ISR estimado, Utilidad neta.

    Funding stages in order (each stage's outflows in descending value; ties keep the listed order):
    - A: Ingresos → {CoS, Utilidad bruta}.
    - B: Utilidad bruta → {Opex, Utilidad de operación}.
    - C1: Utilidad de operación + Otros ingresos (what is left of it) → {Otros gastos, Utilidad antes de impuestos}.
    - C2: Utilidad antes de impuestos → {ISR or ISR estimado (D3-A: the estimate when `isr_estimate` is `Some`, else the recorded ISR), Utilidad neta}.

    Every node carries its statement amount (a label never shows two numbers on one page; Utilidad antes de impuestos is `profit_before_tax`). When a stage's inflow is short, the shortfall is funded first by Otros ingresos (whatever it has left), then by Pérdida neta. Zero-value nodes and links are omitted. Pérdida neta's value equals `max(0, −net_profit)`. Other income, other expenses and ISR have no category nodes (`OtherUncategorized` lines are part of the Otros totals).

    Category nodes are all or nothing per section: a negative (net-reversed) line, an unmappable key, or lines that do not add up to the total drop that section's children and only its total is drawn. A negative section total (revenue, CoS, opex, other income, other expenses, applied ISR) or a statement whose totals do not add up is `InvalidAmount`.

- [x] **Step 1: Write the failing tests:** `profitable_statement_flows` (the Task 11 reference statement: node values Revenue 1 000 000, CoS 420 000, GrossProfit 580 000, Opex 210 000, OperatingProfit 370 000, PBT 370 000, OtherExpenses 5 000, IncomeTax 30 000, NetProfit 340 000; `validate()` ok); `loss_node_equals_net_loss` (revenue 100 000, CoS 50 000, opex 150 000, other income 30 000, other expenses 10 000 → NetLoss 80 000, OtherIncome funds 30 000 of opex, no NetProfit node); `gross_loss` (CoS above revenue → NetLoss funds CoS; no GrossProfit node); `empty_statement_is_empty_model`; `every_link_flows_left_to_right`; plus `estimate_replaces_the_recorded_tax_node`, `net_loss_funds_a_tax_larger_than_the_profit_before_tax`, `other_income_covers_an_operating_loss`, `a_negative_category_line_drops_that_breakdown_only`, `a_negative_section_total_is_invalid`, `an_inconsistent_statement_is_invalid`, `same_input_same_model`, `node_ids_have_stable_keys`, `kinds_follow_the_meaning_of_the_node`, `validate_rejects_broken_models`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(core): sankey model of the income statement`.

---

### Task 13: Sankey geometry and hit-testing

**Files:**
- Create: `crates/core/src/sankey/layout.rs`, `crates/core/src/sankey/hit.rs`, and `crates/core/src/sankey/fixtures.rs` (test-only models and options shared by both test modules).
- Modify: `crates/core/src/sankey/mod.rs` (exports).

**Interfaces:**
- Consumes: `SankeyModel` (Task 12).
- Produces:
  - `pub struct LayoutOptions { pub width: i64, pub height: i64, pub node_width: i64, pub node_gap: i64 }` (centi-px; `Default` = 120 000 × 60 000, node 1 800, gap 1 600).
  - `pub struct NodeBox { pub node: usize, pub x: i64, pub y: i64, pub w: i64, pub h: i64 }`.
  - `pub struct LinkBand { pub link: usize, pub x0: i64, pub y0_top: i64, pub y0_bottom: i64, pub x1: i64, pub y1_top: i64, pub y1_bottom: i64, pub path: String }`.
  - `pub struct SankeyGeometry { pub width: i64, pub height: i64, pub nodes: Vec<NodeBox>, pub links: Vec<LinkBand> }`.
  - `pub fn layout(model: &SankeyModel, options: &LayoutOptions) -> Result<SankeyGeometry, CoreError>`:
    - Column `c` of `n` columns starts at `x = c × (width − node_width) / (n − 1)`, half away from zero (one column → x 0). `n` is the highest column index present in the model plus one, not the count of non-empty columns: an empty column keeps its slot.
    - One scale `k = min over columns of (height − gap × (count − 1)) / Σ values` (as a ratio, applied with `i128`, half away from zero).
    - Node height `value × k`; each column is stacked in model order and centred vertically.
    - Band offsets are cumulative (`round(cum × k)`), so bands tile their node exactly. At the source, bands are ordered by target y; at the target, by source y.
    - `path` = `"M {x0} {y0t} C {xm} {y0t}, {xm} {y1t}, {x1} {y1t} L {x1} {y1b} C {xm} {y1b}, {xm} {y0b}, {x0} {y0b} Z"`, with `xm = (x0 + x1) / 2` (half away from zero when the sum is odd) and every number in px with exactly 2 decimals, formatted from the integers (`-5` centi-px is `-0.05`).
    - An empty model gives an empty geometry. The model goes through `validate()`; options that cannot be drawn (width, height or node width ≤ 0, gap < 0, a height used up by the gaps of a column, or a width below `node_width × n`) are `CoreError::InvalidAmount`; sizes too large for `i128` are `Overflow`.
  - `pub enum HitTarget { Node(usize), Link(usize) }`; `impl SankeyGeometry { pub fn hit(&self, x: i64, y: i64) -> Option<HitTarget> }`: nodes first; otherwise the last-drawn link whose band contains the point. Uses the Bézier at `x` solved by bisection (40 steps, `f64` allowed: this is geometry, not money).

- [x] **Step 1: Write the failing tests:**
  - `two_nodes_one_link`: A(100) → B(100), options 100 000 × 50 000, node 2 000, gap 1 000. Expect A (0, 0, 2 000, 50 000), B (98 000, 0, 2 000, 50 000), and path `"M 20.00 0.00 C 500.00 0.00, 500.00 0.00, 980.00 0.00 L 980.00 500.00 C 500.00 500.00, 500.00 500.00, 20.00 500.00 Z"`.
  - `split_scales_by_the_fullest_column`: A(100) → B(60), A → C(40), same options. Expect k = 490 per unit; A (0, 500, 2 000, 49 000); B (98 000, 0, 2 000, 29 400); C (98 000, 30 400, 2 000, 19 600); the A-side bands 500..29 900 and 29 900..49 500.
  - `bands_tile_nodes_without_gaps` over the Task 12 reference model.
  - `hit_finds_nodes_and_links`: the centre of B → `Node(1)`; (50 000, 15 000) in the split → `Link(0)`; a gap between bands → `None`.
  - `same_input_same_geometry` (the Task 12 reference statement built twice gives equal geometry).
  - `empty_model`.
  - Plus `default_options_are_1200_by_600_px`, `columns_are_stacked_in_model_order_with_the_gap_and_centred`, `the_fullest_column_sets_the_scale_for_all`, `bands_follow_cumulative_rounding`, `source_bands_follow_the_target_order`, `target_bands_follow_the_source_order`, `an_empty_column_keeps_its_slot`, `a_single_column_sits_at_x_zero`, `x_and_the_curve_midpoint_round_half_away_from_zero`, `px_has_two_decimals_and_a_sign`, `huge_values_do_not_overflow`, `invalid_options_are_rejected`, `a_broken_model_is_rejected`; and for hit-testing, `nodes_include_their_top_left_edge_and_exclude_the_bottom_right`, `links_end_where_the_node_starts`, `the_last_drawn_link_wins_where_bands_overlap`, `outside_the_picture_nothing_is_hit`, `an_empty_picture_has_nothing_to_hit`, `every_node_and_link_of_the_reference_picture_can_be_hit`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(core): sankey geometry and hit-testing`.

---

## Part C — Settings, identity and store reads

### Task 14: Report settings: fiscal year, tax regime, report language

**Files:**
- Create: `crates/store-sqlite/migrations/0007_report_settings.sql`, `crates/store-postgres/migrations/0007_report_settings.sql`
- Modify: `crates/store/src/{model,lib,contract}.rs`, both stores (+ `.sqlx`), `crates/api/src/routes/settings.rs`
- Test: contract; `crates/api/tests/report_settings.rs`

**Interfaces:**
- Consumes: `IsrConfig::validate` (Task 10).
- Produces:
  - Migration (SQLite form): `ALTER TABLE settings ADD COLUMN fiscal_year_start_month INTEGER NOT NULL DEFAULT 1 CHECK (fiscal_year_start_month BETWEEN 1 AND 12); … tax_regime TEXT NOT NULL DEFAULT 'none' CHECK (tax_regime IN ('none','resico_pf','actividad_empresarial','persona_moral_general','custom')); … isr_rate_bp INTEGER CHECK (isr_rate_bp BETWEEN 1 AND 10000); … isr_basis TEXT CHECK (isr_basis IN ('income','operating_profit')); … report_language TEXT NOT NULL DEFAULT 'es' CHECK (report_language IN ('es','en'));`. The same file creates the two identity tables of Task 15: `business_profile (id INTEGER PRIMARY KEY CHECK (id = 1), legal_name TEXT, tax_id TEXT, address TEXT, phone TEXT, email TEXT, website TEXT, brand_primary TEXT NOT NULL, brand_secondary TEXT NOT NULL, brand_accent TEXT NOT NULL)`, seeded with `#1F2937`, `#4B5563`, `#1565C0`, and `business_logo (id INTEGER PRIMARY KEY CHECK (id = 1), media_type TEXT NOT NULL CHECK (media_type IN ('image/png','image/jpeg','image/svg+xml')), bytes BLOB NOT NULL, sha256 BLOB NOT NULL, updated_at TEXT NOT NULL)` (PostgreSQL: `BYTEA`, `TIMESTAMPTZ`). A fresh `initialize` inserts the profile row too.
  - `BusinessSettings` gains `fiscal_year_start_month: u32`, `isr: IsrConfig`, `report_language: String`. `Store::update_settings` takes the new optional fields.
  - `PATCH /settings` accepts `fiscal_year_start_month`, `tax_regime: { regime, rate_bp?, basis? }` (validated with `IsrConfig::validate(base)`, 422 with its message), and `report_language`. `GET /settings` returns them.

- [x] **Step 1: Write the failing tests:** contract `settings_report_fields_round_trip`, `fresh_store_is_empty` → schema version 7; API `defaults_are_january_none_spanish`; `set_resico_on_mxn_business`; `resico_on_usd_business_422`; `actividad_empresarial_without_rate_422`; `persona_moral_defaults_to_30_percent`; `custom_needs_rate_and_basis`; `fiscal_start_13_422`; `bookkeeper_cannot_change_regime_403`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass; `bash scripts/sqlx-check.sh`.
- [x] **Step 5:** Commit `feat(api): fiscal year, tax regime and report language settings`.

---

### Task 15: Business identity: profile, brand colours and logo (D6-A)

**Files:**
- Create: `crates/api/src/routes/business_profile.rs`, `crates/api/src/logo.rs`
- Modify: `crates/store/src/{model,lib,contract}.rs`, both stores (+ `.sqlx`), `crates/api/src/routes/mod.rs`, `crates/api/Cargo.toml` (`resvg`/`usvg` 0.47, `image` 0.25 with only `png` and `jpeg` features, `sha2` already present)
- Test: contract; `crates/api/tests/business_profile.rs`

**Interfaces:**
- Produces:
  - Rows `BusinessProfile { legal_name, tax_id, address, phone, email, website: Option<String>, brand_primary, brand_secondary, brand_accent: String }` and `Logo { media_type: String, bytes: Vec<u8>, sha256: [u8; 32], updated_at }`. `Store::business_profile()`, `update_business_profile(..)`, `logo() -> Option<Logo>`, `set_logo(Option<Logo>)`.
  - `GET /business-profile` (any user) → the profile plus `business_name` from settings and `has_logo`. `PUT /business-profile` (owner): each text ≤ 200 characters after trimming (address ≤ 500); colours `^#[0-9A-Fa-f]{6}$` normalised to upper case; 422 otherwise.
  - `PUT /business-profile/logo` (owner): raw body; `Content-Type` `image/png`, `image/jpeg` or `image/svg+xml`; body ≤ 1 MiB (`413 payload_too_large` via `DefaultBodyLimit`).
  - `logo::sanitize(media_type, bytes) -> Result<Vec<u8>, ApiError>`:
    - PNG/JPG: the magic bytes must match the type, and dimensions come from the header via `image::ImageReader::into_dimensions` (≤ 4096 × 4096). The bytes are stored unchanged.
    - SVG: parsed with `usvg::Tree::from_data` using an `ImageHrefResolver` that refuses everything except embedded `data:image/png|jpeg` and an empty font database; size ≤ 4096; re-serialised with `usvg::Tree::to_string(&WriteOptions::default())`. The output contains no scripts, event handlers or external references.
  - `GET /business-profile/logo` (any user) → bytes with its `Content-Type`, `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'`; 404 when none. `DELETE /business-profile/logo` (owner) → 204.

- [x] **Step 1: Write the failing tests:** contract `profile_and_logo_round_trip`; API `owner_sets_profile_and_colours`; `bad_colour_422`; `png_logo_round_trip` (a 2 × 2 PNG built in the test); `png_bytes_with_svg_type_422`; `svg_script_and_handlers_removed` (`<svg onload=…><script>…</script><rect …/></svg>` → stored bytes contain neither `script` nor `onload`, but contain a path); `svg_external_href_not_loaded` (`<image href="file:///etc/passwd">` → stored SVG has no `file:`); `oversize_logo_413`; `huge_dimensions_422` (a PNG header claiming 10 000 × 10 000); `viewer_cannot_upload_403`; `logo_served_with_nosniff_and_csp`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): business profile, brand colours and logo upload`.

---

### Task 16: Report reads I: snapshot, ledger totals, flow lines, cash income (D4-A)

**Files:**
- Create: `crates/store/src/report.rs`, both stores' `src/report.rs`, `crates/store-sqlite/migrations/0008_report_reads.sql`, `crates/store-postgres/migrations/0008_report_reads.sql`
- Modify: `crates/store/src/{lib,model,contract}.rs`, `crates/api/src/ops/adjustment.rs` (writes `adjustment_kind`), both stores' operation-line writes (+ `.sqlx`)
- Test: contract (`reports_*` checks)

**Interfaces:**
- Consumes: `AccountTotal`, `DateRange` (core).
- Produces:
  - Migration:
    - `CREATE VIEW operation_spans AS SELECT o.id, o.op_date AS effective_from, c.op_date AS effective_until FROM operations o LEFT JOIN operations c ON c.cancels_id = o.id;`
    - `CREATE INDEX journal_entries_date ON journal_entries (entry_date); CREATE INDEX operations_date ON operations (op_date);`
    - `ALTER TABLE operation_lines ADD COLUMN adjustment_kind TEXT CHECK (adjustment_kind IN ('shrinkage','count'));`
    - Backfill of `adjustment_kind` for existing `inventory_adjustment` lines: `shrinkage` when the operation's journal entry touches Shrinkage and not OtherExpenses/OtherIncome; `count` in the opposite case; NULL ("unclassified") when it touches both.
  - `Store::read_snapshot(&self) -> Result<Box<dyn ReportReader>, StoreError>`. SQLite: a deferred `BEGIN` on a pooled connection (a WAL snapshot from the first read). PostgreSQL: `BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY`. Dropping it rolls back.
  - `#[async_trait] pub trait ReportReader: Send` with:
    - `account_totals(&mut self, range: DateRange) -> Result<Vec<AccountTotal>, StoreError>`: `GROUP BY account_kind, account_key, category_id` over entries with `entry_date` in range.
    - `account_balance(&mut self, account: &AccountRef, up_to: NaiveDate) -> Result<i64, StoreError>`.
    - `report_lines(&mut self, range: DateRange, kinds: &[OperationKind]) -> Result<Vec<ReportLine>, StoreError>`: lines of operations of `kinds` with `op_date` in range (`sign = 1`, `date = op_date`), plus the lines of such operations whose `effective_until` is in range (`sign = −1`, `date = effective_until`). `ReportLine { date, operation_id, kind, sign: i8, line: OperationLine, adjustment_kind: Option<AdjustmentKind> }`.
    - `cash_income(&mut self, range: DateRange) -> Result<Vec<(NaiveDate, i64)>, StoreError>`: per operation date (with the same ±sign rule), `paid_base − vat_base` of settlements of `receivable` open items made by `collection` or `sale` operations, minus, for `customer_return` and `sale_discount` operations, (money paid out in base) − (their VatOutputCollected debit). This is RESICO's "ingresos efectivamente cobrados sin IVA".

- [x] **Step 1: Write the failing contract checks** (both engines, with data written through `StoreTx` like the existing contract): `reports_account_totals_by_category_and_range` (entries on 2027-01-31 and 2027-02-01; January's range sees only the first; boundaries inclusive); `reports_lines_count_cancellations_on_their_date` (a sale on 01-10 cancelled on 02-03: January → +line; February → −line; January–February → both); `reports_cancel_same_day_nets_zero`; `reports_cash_income_excludes_vat_and_refunds`; `reports_snapshot_ignores_later_writes` (open a snapshot and read once, then a write through `begin()` commits (WAL readers do not block the writer), and the same read on the snapshot still gives the old value, on both engines); `adjustment_kind_written_and_backfilled`; schema version 8.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass; `bash scripts/sqlx-check.sh`.
- [x] **Step 5:** Commit `feat(store): report snapshot, ledger totals and flow lines`.

---

### Task 17: Report reads II: point-in-time balances

**Files:**
- Modify: `crates/store/src/{report,contract}.rs`, both stores' `src/report.rs` (+ `.sqlx`)
- Test: contract

**Interfaces:**
- Produces, on `ReportReader` (a "**in force at D**" effect: `effective_from <= D AND (effective_until IS NULL OR effective_until > D)`):
  - `stock_at(&mut self, date: NaiveDate) -> Result<Vec<StockRow>, StoreError>`:
    - Non-serial products: Σ `qty_in` of layers whose operation is in force, minus Σ consumptions in force.
    - Value: the layer's original cost (`cost_in` now + Σ its `cost_adjustments` in force now), minus adjustments in force at D, minus consumption costs in force.
    - Serial products: an item counts when its in-movements in force minus its out-movements in force = 1. Its value is its movement-in cost adjusted the same way.
  - `open_items_at(&mut self, kind: OpenItemKind, date: NaiveDate) -> Result<Vec<OpenItemAt>, StoreError>`: items whose operation is in force at D. `outstanding` = `original` − Σ settlement `amount` in force at D. `outstanding_base` = the base value the item was created with (`open_items.original_base`, migration 0009) − Σ `carrying_base` in force at D; `vat_pending_base` likewise from `original_vat_pending_base` and `vat_base`. (The first version derived the original base from the current values, which a later cancellation of the item's own operation zeroes; migration 0009 stores it and backfills it.) Only items with `outstanding > 0`. `OpenItemAt { item: OpenItem, document_date: NaiveDate, contact_name: Option<String> }`.
  - `money_balances_at(&mut self, date) -> Result<Vec<(Uuid, i64, i64)>, StoreError>` (movements of operations dated ≤ D; cancellations already wrote negated copies).
  - `money_flows_in(&mut self, range: DateRange) -> Result<Vec<(Uuid, i64, i64)>, StoreError>`: per money account (every account, oldest first, as `money_balances_at`), `(account id, inflow, outflow)` in the account's currency over the movements of operations dated in the range: positive `amount`s are inflows, negative ones outflows, both returned positive. A cancellation's negated copy counts on the cancellation's date (a cancelled receipt is an outflow then), so `money_balances_at(day before) + inflows − outflows = money_balances_at(range end)`. Task 20 uses `money_balances_at` for opening/closing (and `closing_base`), `money_flows_in` for inflows/outflows, and `money_movements_in` only for the displayed list and its truncated flag.
  - `money_movements_in(&mut self, range, limit: u32) -> Result<(Vec<MoneyMovementRow>, bool), StoreError>`, with `MoneyMovementRow { date, operation_id, kind, memo, account_id, amount, amount_base }` by date and id, and `true` when truncated.
  - `fixed_assets_at(&mut self, date) -> Result<Vec<FixedAssetAt>, StoreError>`: assets whose purchase or opening operation is in force at D. `accumulated_at` = `accumulated_base` − Σ depreciation lines of operations dated > D. `disposed_on` = the disposal date if it is in force at D. `FixedAssetAt { asset: FixedAsset, acquired_on: NaiveDate, accumulated_at: i64, depreciated_through_at: Option<NaiveDate>, disposed_on: Option<NaiveDate> }`. `depreciated_through_at` is the month end `accumulated_at` reaches (the last depreciation on or before D, else an opening's loaded month end, else `None`), so `(accumulated_at, depreciated_through_at)` and `(asset.accumulated_base, asset.depreciated_through)` are both valid inputs to `projected_depreciation`.

- [x] **Step 1: Write the failing contract checks:** `reports_stock_at_matches_inventory_ledger` (purchases, a FIFO sale, a purchase discount, a supplier return, a cancelled sale; for each of 5 dates, Σ `value_base` = `account_balance(Inventory, d)`); `reports_open_items_at_match_receivables_and_payables` (partial collections in two months, one collection cancelled; Σ receivable `outstanding_base` at each month end = AR balance; payables = −AP balance); `reports_money_balances_at`; `reports_movements_truncate`; `reports_fixed_assets_at` (depreciation posted by a close, disposal after it; before the disposal the asset is listed active with the right accumulation).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(store): point-in-time report reads`.

---

## Part D — Report endpoints (JSON)

### Task 18: Report query, i18n and the income statement endpoint

**Files:**
- Create: `crates/api/src/clock.rs`, `crates/api/src/reports/{mod,query,i18n,format}.rs`, `crates/api/src/reports/build/income.rs`, `crates/api/src/routes/reports.rs`
- Modify: `crates/api/src/routes/mod.rs`, `crates/api/src/openapi.rs` (tag `reports`), `crates/api/src/lib.rs` (`AppState.clock`), `crates/api/src/routes/periods.rs` (use the clock instead of `Utc::now()`; the Phase 2 rule `through` ≤ today is unchanged), `crates/api/tests/common/mod.rs`
- Test: `crates/api/tests/reports_income.rs`

**Interfaces:**
- Consumes: Tasks 9–12, 14, 16, 17 (`read_snapshot`, `account_totals`, `cash_income`, and `fixed_assets_at` from the same snapshot for the projection: `projected_depreciation` takes `accumulated_at` with `depreciated_through_at`, the depreciation posted up to that month end).
- Produces:
  - `pub trait Clock: Send + Sync { fn today(&self) -> NaiveDate; }`, `SystemClock` (today in the server's UTC date, the same source Phase 2's period close uses), `FixedClock(pub NaiveDate)`; `common::spawn_app` keeps the system clock (Phase 2 close tests use past dates), `spawn_app_at(today)` for report tests that need a fixed today.
  - `reports::query::ReportQuery` (serde, `IntoParams`) → `ResolvedQuery { spec: PeriodSpec, range: DateRange, compare: Compare, lang: Lang, as_of: NaiveDate }`. 422 for a missing or extra field per period kind, for a custom range over 5 years, and for `from > to`.
  - `reports::i18n`: `pub enum Lang { Es, En }`; `pub enum Label { … }` (one variant per fixed text: node names of Task 12 such as "Ingresos/Revenue", "Costo de ventas/Cost of sales", "Mermas/Shrinkage", "Utilidad bruta/Gross profit", "Depreciación/Depreciation", "Pérdida neta/Net loss", "ISR estimado/Estimated income tax", "Sin categoría/Uncategorized", "Otros sin categoría/Other, uncategorized"; report titles; column headers; notes); `pub fn text(lang: Lang, label: Label) -> &'static str`. A test iterates `Label::ALL` and requires non-empty, distinct-per-language text for both (Spec §16: the i18n library is the builder's choice; a static table, no new dependency).
  - `reports::format`: `money(amount: i64, currency: Currency, lang: Lang) -> String` (`$1,234.56`, `-$1,234.56`; same separators in es-MX and en), `percent_bp(bp: i64) -> String` (`25.0%`), `date(d: NaiveDate, lang) -> String` (`31 de marzo de 2027` / `March 31, 2027`), `range(r, lang)`.
  - `reports::build::income::income_statement(reader: &mut dyn ReportReader, settings: &BusinessSettings, range: DateRange) -> Result<IncomeStatement, ApiError>` (totals + projected depreciation of active assets + `cash_income` by month when RESICO + `apply_isr`).
  - `GET /reports/income-statement` → `IncomeStatementReport { period: PeriodDto { from, to, label }, currency, lang, statement, kpis: Vec<KpiDto>, previous: Option<ComparisonDto>, last_year: Option<ComparisonDto>, sankey: SankeyModelDto, notes: Vec<String> }`. `KpiDto { key: "revenue"|"gross_profit"|"operating_profit"|"net_profit", label, amount, margin_bp, previous: Option<ChangeDto>, last_year: Option<ChangeDto> }`, `ChangeDto { amount, change_bp, trend }`. Category lines carry the category name. Notes: `isr_estimate` (with regime), `unposted_depreciation`, `isr_recorded_informative` (D3-A).

- [ ] **Step 1: Write the failing tests** (both engines): `income_statement_for_a_month` (sales in two categories, a return, an expense, shrinkage, an FX payment; exact totals and KPIs); `quarter_compares_previous_and_last_year` (change_bp and trend values); `fiscal_year_starting_april_uses_fiscal_quarters`; `unposted_depreciation_is_included_and_noted`; `resico_estimate_by_month`; `custom_regime_net_uses_estimate` (D3-A); `cancelled_closed_period_sale_lands_in_later_month` (Review Focus 2); `report_query_errors` (month without year, quarter 5, custom over 5 years, `from > to` → 422); `english_labels`; `viewer_can_read_reports`; i18n unit `every_label_has_both_languages`; format unit `money_formats` (−123456 MXN es → `-$1,234.56`), `dates_in_both_languages`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(api): income statement report with comparatives and kpis`.

---

### Task 19: Expense, sales and VAT reports

**Files:**
- Create: `crates/api/src/reports/build/{expenses,sales,vat}.rs`
- Modify: `crates/api/src/routes/reports.rs`
- Test: `crates/api/tests/reports_flows.rs`

**Interfaces:**
- Consumes: Task 18 (`ResolvedQuery`, `income_statement`, i18n, comparatives).
- Produces:
  - `GET /reports/expenses` → per level (`cost_of_sales`, `operating_expenses`, `other_expenses`, `income_tax`) and line (category or fixed line): `amount`, `share_bp` of total expenses, `previous`/`last_year` changes. It is built from the same `IncomeStatement` so the two can never disagree.
  - `GET /reports/sales` → `by_category` and `by_product` rows `{ id, name, quantity, revenue, cost, gross_profit, margin_bp }` from `report_lines([sale, customer_return, sale_discount])`. revenue = Σ sign × `subtotal_base`; cost = Σ sign × `cost_base` (sales add, returns subtract; discounts carry no cost). The product comes from the line or its source line; lines without a product → "Sin producto". Totals and comparatives.
  - `GET /reports/vat` → for the range and per calendar month: `output_collected` (credit − debit of VatOutputCollected), `input_paid` (debit − credit of VatInputPaid), `net` (= output − input; `> 0` payable, `< 0` in favour, labelled), and at the range end `output_pending` (−balance of VatOutputPending), `input_pending` (balance of VatInputPending). Comparatives on `net`.

- [ ] **Step 1: Write the failing tests** (both engines): `sales_report_equals_income_statement_revenue` (Review Focus 2: with a return, a discount and a cancelled sale); `sales_by_product_quantities_net_of_returns`; `expenses_shares_add_to_10000_bp` (rounded shares; the largest line absorbs the remainder); `vat_cash_basis_by_month` (credit sale of 116 000 incl. VAT in January, half collected in February: January output 0, February output 8 000; a cash purchase with 1 600 VAT in February → net 6 400 payable); `vat_pending_at_period_end`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(api): expense, sales and vat reports`.

---

### Task 20: Inventory, receivables/payables, money accounts and fixed-asset reports

**Files:**
- Create: `crates/api/src/reports/build/{inventory,open_items,money,assets}.rs`
- Modify: `crates/api/src/routes/reports.rs`
- Test: `crates/api/tests/reports_balances.rs`

**Interfaces:**
- Consumes: Task 17 reads, Task 9 `projected_depreciation`.
- Produces:
  - `GET /reports/inventory` → `as_of`, rows `{ product_id, name, sku, on_hand, value, unit_cost }` (`unit_cost = round(value × 1000 / on_hand_milli)`, display only), `total_value`, `previous_total_value` (at the previous period's end), and the period's `shrinkage` (Shrinkage total + per product from `adjustment_kind = shrinkage` lines; unclassified lines listed apart).
  - `GET /reports/receivables` and `/reports/payables` → `as_of`, rows `{ open_item_id, operation_id, document_date, contact, currency, outstanding, outstanding_base, due_date, days_overdue, bucket }`. Buckets: `not_due`, `d1_30`, `d31_60`, `d61_90`, `over_90`, `no_due_date`, by `as_of − due_date`. Totals per bucket and per contact.
  - `GET /reports/money-accounts` → per account `{ id, name, currency, opening, inflows, outflows, closing, closing_base, movements, movements_truncated }` for the range (`limit` 1000 movements per report).
  - `GET /reports/fixed-assets` → `as_of`, rows `{ id, name, category, acquired_on, cost, accumulated, book_value, depreciation_in_period, status }`. Accumulation adds the projected unposted months ≤ `as_of` for assets not disposed by then.

- [ ] **Step 1: Write the failing tests** (both engines): `inventory_value_equals_ledger_at_as_of` (Review Focus 2); `inventory_shrinkage_of_period`; `receivables_ageing_buckets` (due dates 10, 40, 70 and 100 days before `as_of`, one not yet due, one without due date); `receivables_total_equals_ledger_at_month_end` (after a partial collection in the next month); `payables_total_equals_minus_ledger`; `money_report_opening_plus_flows_equals_closing`; `fixed_assets_report_projects_unposted_months`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(api): inventory, receivables, payables, money and fixed-asset reports`.

---

## Part E — Rendering

### Task 21: Bundled fonts and the Sankey SVG (D5-A)

**Files:**
- Create: `assets/fonts/Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-SemiBold.ttf`, `Inter-Bold.ttf`, `assets/fonts/OFL.txt`, `assets/fonts/README.md` (source URL, version, licence), `crates/api/src/reports/fonts.rs`, `crates/api/src/reports/svg.rs`
- Modify: `README.md` / `README.es.md` (third-party licences section)
- Test: `crates/api/src/reports/svg.rs` unit tests, `crates/api/tests/golden/sankey_reference.svg`

**Interfaces:**
- Consumes: `layout`, `SankeyModel` (core), i18n, format.
- Produces:
  - `reports::fonts::FONTS: [&[u8]; 4]` (`include_bytes!` from `assets/fonts/`, static Inter 4.x TTFs from the official release, verified by SHA-256 in `assets/fonts/README.md`). `FONT_FAMILY = "Inter"`.
  - `pub struct SankeyStyle { pub brand: BrandColours, pub lang: Lang, pub currency: Currency }`.
  - `pub fn sankey_svg(model: &SankeyModel, names: &dyn Fn(&SankeyNodeId) -> String, style: &SankeyStyle, options: &LayoutOptions) -> Result<String, ApiError>`:
    - `viewBox` = options in px; links first (fill = source kind colour at 35 % opacity), then node rects (fixed meaning colours), then labels (name + formatted amount, `font-family="Inter"`).
    - Labels are left of the node in the last column and right of it elsewhere. Text over 40 characters is cut with `…`.
    - All text is XML-escaped. An empty model renders a centred "Sin datos para este periodo / No data for this period".

- [ ] **Step 1: Write the failing tests:** `svg_matches_golden` (the Task 12 reference model; byte-equal to `tests/golden/sankey_reference.svg`; `GRIDFLOW_BLESS=1` rewrites it); `names_are_xml_escaped` (category `<b>"A&B"</b>` → `&lt;b&gt;&quot;A&amp;B&quot;&lt;/b&gt;`, no raw `<b>`); `long_names_are_cut`; `empty_model_says_no_data` (both languages); `loss_node_is_red`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(api): bundled fonts and sankey svg`.

---

### Task 22: Sankey SVG and PNG endpoints

**Files:**
- Create: `crates/api/src/reports/png.rs`
- Modify: `crates/api/src/routes/reports.rs`, `crates/api/Cargo.toml` (`resvg = "0.47"`)
- Test: `crates/api/tests/reports_sankey.rs`

**Interfaces:**
- Consumes: Task 21, Task 18.
- Produces:
  - `pub fn svg_to_png(svg: &str, scale: u32) -> Result<Vec<u8>, ApiError>`: `usvg::Options` with a `fontdb` holding **only** `FONTS` (no system fonts) and no resources directory; `resvg::render` into a `tiny_skia::Pixmap` of `width × scale` by `height × scale`; PNG encode.
  - `GET /reports/income-statement/sankey.svg?<ReportQuery>&width=&height=` (px; width 400–4000, default 1200; height 300–3000, default 600; else 422) → `image/svg+xml`.
  - `GET /reports/income-statement/sankey.png?…&scale=` (1–3, default 2) → `image/png`.

- [ ] **Step 1: Write the failing tests:** `sankey_svg_endpoint` (content type, starts with `<svg`, contains a node name); `sankey_png_endpoint` (PNG signature; IHDR width 2400 and height 1200 at the defaults); `png_profit_pixel_is_green` (decode with `image`, sample the centre of the NetProfit node box from the geometry, colour within ±8 of `#2E7D32`); `loss_period_renders` (Review Focus 3); `bad_size_422`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(api): sankey svg and png endpoints`.

---

### Task 23: Typst PDF engine and the income-statement PDF

**Files:**
- Create: `crates/api/src/reports/pdf.rs`, `templates/base.typ`, `templates/income_statement.typ`
- Modify: `crates/api/Cargo.toml` (`typst = "0.15"`, `typst-pdf = "0.15"`), workspace `Cargo.toml` (`[profile.dev.package.<name>] opt-level = 2` for `typst`, `typst-library`, `typst-layout`, `typst-pdf`, `krilla`, `usvg`, `resvg`, `tiny-skia`), `crates/api/src/routes/reports.rs`
- Test: unit tests in `pdf.rs`, `crates/api/tests/reports_pdf.rs`

**Interfaces:**
- Consumes: Tasks 18, 21, 15 (profile + logo).
- Produces:
  - `pub struct ReportWorld` implementing `typst::World` (the agent's own small implementation, no `typst-as-lib`): `main` = the template source, a `Library` with default features, `FontBook` from `FONTS` only, `file()` serving exactly `data.json`, `sankey.svg` and `logo.<ext>` (anything else → `FileError::NotFound`; no packages, no disk), and `today()` = the report's generation date.
  - Templates are embedded with `include_str!("../../../../templates/<name>.typ")`. `base.typ` exposes `#let report(data, body)`: an A4 page; a header with the logo (if any), business name, legal name and RFC, and the report title and period; brand colour for titles and rules; footer "Generado por GridFlow · página X de Y" / "Generated by GridFlow · page X of Y"; the KPI block (big number, margin, ▲/▼ with change %; green when better, red when worse); table helpers.
  - `pub fn render_pdf(template: Template, data: &serde_json::Value, sankey_svg: Option<&str>, logo: Option<&Logo>) -> Result<Vec<u8>, ApiError>`: `typst::compile::<PagedDocument>` then `typst_pdf::pdf`. Compile errors are logged and returned as `500 internal_error`. `pub fn document_text(...) -> Result<String, ApiError>` (for tests: concatenated text of all frames).
  - `GET /reports/income-statement/pdf?<ReportQuery>` → `application/pdf`, `Content-Disposition: attachment; filename="estado-de-resultados-2027-03.pdf"` (English: `income-statement-2027-03.pdf`). It holds KPIs with comparatives, the Sankey, the statement table, and the notes (ISR estimate clearly marked, §4).

- [ ] **Step 1: Write the failing tests** (SQLite only, Global Constraints timing): `pdf_starts_with_magic`; `pdf_text_has_title_business_and_kpis` (es: "Estado de resultados", the business name, "ISR estimado" when a regime is set; en: "Income statement"); `hostile_names_render_literally` (business `#set page(width: 1pt)` and category `$x$ [y]` → the document text contains them verbatim and the page is A4; Review Focus 4); `svg_logo_and_png_logo_render`; `empty_period_pdf_renders` (Review Focus 3); `world_refuses_other_files`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass. Note the warm and cold build time of `gridflow-api` in the PR.
- [ ] **Step 5:** Commit `feat(api): typst pdf engine and income statement pdf`.

---

### Task 24: PDFs for the other seven reports and the package

**Files:**
- Create: `templates/{expenses,sales,inventory,vat,open_items,money_accounts,fixed_assets,package}.typ`
- Modify: `crates/api/src/reports/pdf.rs` (`Template` variants), `crates/api/src/routes/reports.rs`
- Test: `crates/api/tests/reports_pdf.rs`

**Interfaces:**
- Consumes: Tasks 19, 20, 23.
- Produces:
  - `pub enum Template { IncomeStatement, Expenses, Sales, Inventory, Vat, Receivables, Payables, MoneyAccounts, FixedAssets, Package }`; `open_items.typ` serves both receivables and payables.
  - `GET /reports/{expenses|sales|inventory|vat|receivables|payables|money-accounts|fixed-assets}/pdf?…` with Spanish/English file names.
  - `GET /reports/package/pdf?…`: one PDF with a cover (logo, business, period), then the eight reports in §8.2 order, each starting on a new page. The data is the same JSON the endpoints return.

- [ ] **Step 1: Write the failing tests** (SQLite): `each_report_pdf_renders_in_both_languages` (one shared dataset; 9 templates × 2 languages; each text contains its title); `package_has_all_sections_in_order`; `long_tables_break_across_pages` (60 products → more than one page, header repeated).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(api): pdf for every report and the report package`.

---

### Task 25: Quarter scenario, docs and timing

**Files:**
- Create: `crates/api/tests/scenario_quarter_reports.rs`
- Modify: `README.md`, `README.es.md` (reports, regimes, fonts licence), `docs/ROADMAP.md` (Phase 3 ✅ when merged)

**Interfaces:**
- Consumes: everything above.

- [ ] **Step 1: Write the scenario test** (both engines, no comments). It runs these steps:
  1. Setup with an MXN base, regime `resico_pf` and fiscal start 1.
  2. Opening with stock, a bank balance and a receivable.
  3. A USD credit purchase, paid in February with a typo rate → `rate_deviation` warning.
  4. Sales in January–March in two categories, one with a serial laptop.
  5. A backdated sale → `insufficient_stock_at_date`.
  6. A customer return and a shrinkage adjustment.
  7. An expense paid in cash that overdraws the bank → `negative_balance`.
  8. A fixed asset.
  9. Close January.
  10. Cancel a January sale in February.

  Then assert, for Q1 and for March:
  - the income statement equals the ledger totals, and sales equal revenue;
  - inventory, receivables, payables and money balances equal their ledger accounts at March 31;
  - the January report read before and after the cancellation is identical;
  - the VAT report values;
  - the RESICO estimate equals Σ of the monthly brackets;
  - the Sankey SVG and PNG render;
  - the package PDF renders in Spanish and English.
- [ ] **Step 2:** `cargo test --workspace` (PG URL set) → pass.
- [ ] **Step 3:** Docker CI `docker compose -f docker-compose.ci.yml run --rm ci` → exit 0. Note in the PR the warm run time (must stay under 15 minutes, target 10) and the time of one package PDF in a release build (D7: if over 2 s, report it to the owner).
- [ ] **Step 4:** Update the READMEs (report endpoints, regimes and "the ISR estimate is an estimate", Inter OFL notice) and the ROADMAP.
- [ ] **Step 5:** Commit `test(api): quarter report scenario and phase 3 docs`.

---

## Phase 3 done when

- Tasks 1–25 are merged to `develop` with green CI (`lint`, `test-linux`; Windows and macOS non-blocking) or the local Docker CI as the documented fallback.
- The owner has answered D1–D7, and spec §18 records them.
- The eight §8.2 reports are reachable as JSON and PDF (Spanish and English), the income statement also as Sankey SVG and PNG, all documented in `/docs`, and covered by tests on both engines.
- Every detail report reconciles with the ledger to the cent in the scenario test, and a closed period's report does not change after later corrections.
- The whole test run stays under 15 minutes.
