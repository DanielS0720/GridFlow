# GridFlow Phase 6 — Distribution Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Anyone can install GridFlow without a Rust toolchain: an `.msi` on Windows, a `.dmg` on macOS (Apple Silicon and Intel), an AppImage, a `.deb` and an AUR recipe on Linux, and a Docker image for the server. The desktop app updates itself from signed packages, a server can be put on the internet safely, sending the same operation twice never records it twice, and a wrong opening cost can be corrected.

**Architecture:** Two accounting changes come first because they need the only migration of the phase: an idempotency key claimed inside the posting transaction (`PostingContext`), and a new operation kind, `cost_correction`, that reprices what is left of an opening line. Server hardening is Axum state (login limiter, setup code) plus a non-root image behind Caddy. Packaging uses Velopack for `.msi`, macOS and AppImage, and `cargo-deb` for `.deb`. Velopack only checks hashes listed in its feed, so GridFlow signs that feed with minisign and refuses a feed without a valid signature or without SHA-256: one signature covers every package. A tag builds everything into a **draft** release that only the owner publishes (D4).

**Tech Stack:** As Phase 5, plus `velopack =1.2.161` with the CLI `vpk` 1.2.161 (Velopack asks for the same version on both sides), `minisign-verify` 0.3, `tower-http` 0.6 (compression, `/docs` only), and as build tools `cargo-deb` 3.8, `cargo-about` 0.9 and `minisign`. Docker, Caddy 2, PostgreSQL 17.

**Spec:** `docs/superpowers/specs/2026-12-16-gridflow-design.md` (Spanish; cited as §N), especially §4, §6, §7.7, §9, §10, §12, §12.1, §14 item 6, §17, §18 points 2, 13, 23, 30 and 48.

## Decisiones del dueño

Cada decisión trae opciones con ventajas (✅) y desventajas (❌), una recomendación y un ejemplo. Las tareas afectadas llevan "(D#)".

### Ya decididas (2026-12-22)

**D1 · Operaciones duplicadas (Tareas 2, 3 y 4): A.** Cada envío lleva una clave única. Si la conexión se corta y se vuelve a enviar, el servidor reconoce la clave y devuelve la operación que ya guardó.
*Ejemplo:* registras una venta de $1,800.00, se va el internet y presionas Registrar otra vez: queda una sola venta. Si entre los dos intentos cambias el monto a $1,900.00 y la primera sí se había guardado, la app te avisa en vez de registrar una segunda.

**D2 · Costo inicial equivocado (Tareas 2, 5 y 6): A.** Una operación nueva, "Corregir costo inicial", cambia el costo de lo que **todavía queda** de un renglón de los saldos iniciales. No toca ventas ni reportes anteriores.
*Ejemplo:* cargaste 10 kg de harina a $0 y debían costar $180.00. Ya usaste 4 kg. La corrección pone los 6 kg restantes en $108.00. La diferencia va a la cuenta de capital inicial, no a tus ganancias. Los pasteles que ya hiciste con los 4 kg conservan su costo.

### Decididas al aprobar el plan (2026-12-22)

### D3 · Quién puede configurar un servidor recién instalado (Tarea 8)

Hoy, la primera persona que abre un servidor nuevo crea al dueño. En tu PC no importa; en internet sí: alguien podría adelantarse mientras lo instalas.

- **A. Código de configuración.** El servidor escribe un código en su registro al arrancar y la app lo pide al crear el negocio.
  - ✅ Solo quien administra el servidor puede crear al dueño.
  - ❌ Un paso más, una sola vez. El modo local no lo pide.
- **B. Solo documentarlo** ("configúralo en cuanto lo prendas").
  - ✅ Nada que construir.
  - ❌ Hay un rato en que cualquiera puede quedarse con tu servidor.

**Recomendación: A.**

**Decisión del dueño: A** (2026-12-22).

### D4 · Quién publica una versión (Tarea 19)

El diseño (§12) dice que al crear la etiqueta se compila **y publica** todo.

- **A. Se compila todo y queda como borrador;** tú lo revisas y presionas "Publish".
  - ✅ Puedes probar el instalador antes de que las apps instaladas ofrezcan la actualización.
  - ❌ Un clic más por versión.
- **B. Se publica solo,** como dice el diseño.
  - ✅ Cero pasos.
  - ❌ Una versión mala se le ofrece a tu hermana en cuanto abra la app.

**Recomendación: A.**

**Decisión del dueño: A** (2026-12-22).

### D5 · Actualizaciones en Linux (Tareas 14, 15 y 18)

El diseño dejó pendiente verificar Velopack en Linux. Resultado: funciona, pero **solo con AppImage** (un programa en un solo archivo). No actualiza `.deb` ni AUR.

- **A. AppImage se actualiza sola;** con `.deb` y AUR la app solo avisa que hay versión nueva y cómo instalarla.
  - ✅ Respeta al instalador de cada sistema.
  - ❌ Con `.deb` hay que descargar el archivo nuevo a mano.
- **B. Sin actualización automática en Linux;** todos reciben solo el aviso.
  - ✅ Menos que probar.
  - ❌ AppImage pierde algo que Velopack ya sabe hacer.
- **C. Un repositorio `apt` propio,** para que `.deb` se actualice con el sistema.
  - ✅ La experiencia más cómoda en Ubuntu.
  - ❌ Otra llave de firma y un sitio que mantener.

**Recomendación: A.**

**Decisión del dueño: A** (2026-12-22).

### D6 · Arch (AUR) (Tarea 18)

AUR es un catálogo de recetas de la comunidad de Arch. Publicar ahí requiere una cuenta a tu nombre.

- **A. La receta (`gridflow-bin`) se genera en cada versión y tú la subes.**
  - ✅ Ninguna llave de AUR guardada en GitHub.
  - ❌ Un paso manual por versión, si quieres estar en AUR.
- **B. GitHub la sube solo** con una llave tuya guardada como secreto.
  - ✅ Sin pasos.
  - ❌ Quien robe ese secreto puede publicar en tu nombre.
- **C. Sin AUR por ahora;** en Arch se usa AppImage.
  - ✅ Nada que mantener.
  - ❌ Contradice el §12, que lista AUR.

**Recomendación: A.**

**Decisión del dueño: A** (2026-12-22).

### D7 · Actualizaciones en macOS sin firma de Apple (Tareas 17 y 20)

No firmamos con Apple (§3). Velopack documenta esa firma como requisito y no dice qué pasa sin ella. La primera vez, macOS bloquea la app y se abre desde Ajustes → Privacidad y seguridad → "Abrir de todos modos".

- **A. Intentar la actualización automática con una firma local gratuita** y probarla en las Mac de GitHub (Tarea 20). Si la prueba no pasa, macOS queda como `.deb`: solo aviso.
  - ✅ La mejor experiencia posible gratis, y solo si se demuestra que funciona.
  - ❌ macOS puede volver a pedir permiso para leer la sesión guardada después de actualizar.
- **B. Solo aviso en macOS.**
  - ✅ Menos riesgo.
  - ❌ Hay que descargar cada versión a mano y repetir el permiso.

**Recomendación: A.**

**Decisión del dueño: A** (2026-12-22).

### D8 · Tiempo límite al compilar los instaladores (Tarea 19)

Tu regla es 15 minutos por trabajo de CI. Compilar la versión optimizada puede tardar más que compilar las pruebas; todavía no lo he medido.

- **A. 30 minutos solo para el flujo de versiones.** Las pruebas siguen en 15.
  - ✅ No bloquea un release. Es gratis en repos públicos.
  - ❌ Es una excepción a la regla.
- **B. 15 minutos también ahí.**
  - ✅ Una sola regla.
  - ❌ Si no cabe tras optimizar, el loop se detiene y te pregunta.

**Recomendación: A.**

**Decisión del dueño: A** (2026-12-22).

### D9 · Cómo se instala el servidor (Tareas 9 y 10)

- **A. Docker Compose con tres piezas:** GridFlow, PostgreSQL y Caddy (un programa que pone el candado HTTPS solo). La imagen se publica en el registro de GitHub (GHCR), gratis. También se publica el programa suelto para quien no use Docker.
  - ✅ Un archivo, un comando y tu dominio.
  - ❌ Hace falta Docker y un dominio.
- **B. Solo el programa suelto,** con instrucciones para `systemd`, PostgreSQL y Caddy por separado.
  - ✅ Sin Docker.
  - ❌ Muchos pasos manuales; el §12 pide Docker.

**Recomendación: A.**

**Decisión del dueño: A** (2026-12-22).

### D10 · Pendientes de la Fase 5 (Tareas 12 y 13)

- **Entran:** la lista de órdenes sin una petición por orden; conservar lo escrito si la sesión expira; que una venta corregida no reemplace lo que estabas escribiendo.
- **Se resuelve con D1:** "Corregir" tras una cancelación que sí se guardó aunque se agotó el tiempo.
- **Sigue fuera:** la pregunta al contador sobre qué FIX usar. No bloquea nada.

**Recomendación:** así como está.

**Decisión del dueño: como se recomendó** (2026-12-22).

### Lo que solo tú puedes hacer

Nada de esto detiene el loop: las tareas se prueban con llaves de prueba.

1. **Crear la llave que firma las actualizaciones,** antes del primer release: `minisign -G -E` (con `-E`: la versión 2 de minisign crea por omisión otro tipo de llave, SLH-DSA, que la app no acepta; la compilación se detiene si la llave no es Ed25519). Se crean `minisign.pub` y `minisign.key`; si también tienes una llave del otro tipo, firma con `minisign -S -E`. La parte privada y su contraseña van a los secretos de GitHub `MINISIGN_SECRET_KEY` y `MINISIGN_PASSWORD`; **no se las pases a ningún agente**. La pública va en `packaging/update-key.pub`. Guarda una copia de la privada fuera de GitHub: si se pierde, las apps instaladas no aceptarán más actualizaciones y habrá que reinstalar a mano. La guía queda en `docs/RELEASING.md` (Tarea 21).
2. **Crear la etiqueta `v0.3.0` y publicar el borrador.**
3. **Un logo,** cuando quieras. Mientras, el icono es una "G" sencilla (§8.4).
4. **Una cuenta de AUR,** solo si quieres publicar ahí (D6).

### Decisiones del agente (puedes vetarlas)

1. **El identificador de instalación es `GridFlowApp`, nunca `GridFlow`.** Velopack instala en `%LocalAppData%\<id>` y tus datos viven en `%LocalAppData%\GridFlow\data`. Con el mismo nombre, desinstalar podría borrar tu contabilidad. Una prueba en Windows instala, desinstala y revisa que la base siga ahí (Tarea 16).
2. **Límite de login (tu decisión 2A), números exactos,** cada uno en 15 minutos: 5 fallos del mismo usuario desde la misma dirección, 20 desde una dirección y 50 del mismo usuario desde cualquier lugar. Al llegar al límite, espera de 15 minutos y respuesta `429`. Con un solo tope de 5 por usuario, cualquiera podría dejarte fuera de tu cuenta escribiendo mal tu contraseña. Se cuenta en memoria: reiniciar el servidor lo borra.
3. **En modo servidor, la app no ofrece una versión que tu servidor no entiende.** Antes de la 1.0 deben coincidir (0.3 con 0.3). Si sale la 0.4 y tu servidor sigue en 0.3, la app dice "actualiza primero el servidor" y no muestra el botón.
4. **La app consulta GitHub una vez al abrir** para saber si hay versión nueva. No envía datos del negocio; GitHub ve tu dirección IP, como en cualquier visita. Se apaga en Mi cuenta.
5. **Nunca se actualiza sin que presiones "Actualizar",** y no se puede mientras se registra una operación.
6. **Windows se instala por usuario,** sin pedir administrador.
7. **La clave de D1 es opcional en la API** (encabezado `Idempotency-Key`): otros programas siguen funcionando sin ella. La app siempre la envía. No caduca.
8. **Una salida con fecha anterior a una corrección que cambió el costo no puede usar ese renglón** (`409 insufficient_stock_at_date`). Si no, un mes pasado podría mostrar inventario con valor negativo, o con valor pero sin mercancía. *(Ampliada el 2026-12-22 por la revisión de la Tarea 5: antes solo decía "subió"; ahora también cuenta si bajó, y una corrección cancelada en un día posterior.)*
9. **Corregir el costo no ajusta los productos que ya se hicieron con ese ingrediente.** Solo cambia el ingrediente que queda.
10. **La imagen Docker es para Intel/AMD y ARM;** corre sin permisos de administrador. La app de Linux solo se compila para Intel/AMD.
11. **Requisito en Linux:** Ubuntu 22.04, Debian 12 o más nuevos.
12. **El loop sube el número de versión a 0.3.0 en el código** (Tarea 21). La etiqueta, `main` y la publicación siguen siendo tuyas.
13. **El registro de la app se corta en 5 MB** y guarda el anterior.

### Fuentes consultadas

- Velopack en cada plataforma: https://docs.velopack.io/packaging/operating-systems/linux, https://docs.velopack.io/packaging/operating-systems/macos, https://docs.velopack.io/packaging/installer, https://docs.velopack.io/packaging/signing, https://docs.velopack.io/packaging/cross-compiling, https://docs.velopack.io/packaging/channels
- Código de Velopack 1.2.0 que comprueba los paquetes (SHA-256 si está en el índice; si falta, solo SHA-1; ninguna firma): https://docs.rs/crate/velopack/1.2.0/source/src/manager.rs
- Máquinas de GitHub gratis en repos públicos: https://docs.github.com/en/actions/reference/runners/github-hosted-runners
- Abrir una app sin firma en macOS: https://support.apple.com/en-us/102445
- Caddy y `X-Forwarded-For`: https://caddyserver.com/docs/caddyfile/directives/reverse_proxy
- Las reglas de envío de AUR **no se pudieron leer** (la página bloqueó la consulta). La Tarea 18 prueba la receta con `makepkg` y `namcap` en un contenedor de Arch; las reglas las revisas tú antes de subirla.

## Global Constraints

Phases 1–5 Global Constraints all still apply (English code, comments and API messages; `i64` minor units, `rust_decimal` for intermediate math, half away from zero; core without I/O; both engines for store and API changes; records never edited; the app never touches the database; every visible string `@tr` with its Spanish `msgstr`; UI never blocks on I/O). Verbatim from the spec:

- §12: "Windows (`.msi`), macOS (`.dmg`, Apple Silicon e Intel), Ubuntu/Debian (`.deb`), Arch (AUR), cualquier distro (AppImage), API (Docker + binario)." "**Sin firma de código.**"
- §12.1: "La app rechaza cualquier paquete sin una firma válida." "**antes de migrar**, crea un respaldo automático del archivo SQLite".
- §4: "**Reportes ya entregados que cambian solos** después de una corrección" is a failure.
- §6: "En modo remoto se exige HTTPS."

In addition:
- **Branches:** `feature/p6-tNN-<slug>` from `develop`.
- **Never** create a tag or a release, or touch `main`. Release jobs are proven with the pull-request dry run of Task 19, which uploads workflow artifacts only.
- **No private key, password or token in the repo, a log or a PR.** Tests generate a throwaway minisign key. If a step seems to need the owner's key, stop.
- **One migration this phase:** `0013_distribution.sql` (Task 2) in both engines; `schema_version()`, `gridflow_store_sqlite::LATEST_SCHEMA_VERSION` and `gridflow_client::MIN_SCHEMA_VERSION` become 13. `.sqlx` regenerated with `bash scripts/sqlx-check.sh`.
- **CI:** test jobs keep `timeout-minutes: 15`; **never raise it**. Release jobs use the limit of D8. `cargo test --workspace` stays under 15 minutes.
- **Tests:** E2E and UI test files carry no comments and never sleep for a fixed time. PostgreSQL tests use `engines()`.
- **Third-party GitHub Actions** in `release.yml` are pinned to a commit SHA: that workflow can write releases and packages.

## Review Focus

1. **Uninstalling or updating with real books on disk:** the database, preferences and session survive both, and an update that fails halfway leaves the old version working → Tasks 16 and 20.
2. **The same submission twice at the same moment** (double click, or a retry while the first is still running) → one operation and both callers get it, never `insufficient_stock` because the first attempt took the goods → Task 3.
3. **A tampered, unsigned, truncated or older feed; a signed feed with a missing SHA-256; no internet; GitHub answering with an HTML page** → no update offered or applied, the app opens normally, no blocking error → Task 14.
4. **Login behind a proxy:** everybody arrives from Caddy's address, and a client can send its own `X-Forwarded-For` → one attacker does not lock out everybody, and a forged header does not evade the limit → Task 7.
5. **A cost correction followed by backdated work:** a sale dated before the correction, a cancelled sale that returns goods, a correction cancelled after more goods were used → no month with negative value, closed months unchanged → Task 5.

---

## File Structure

```
crates/store/src/{model,tx,transfer,contract}.rs            # IdempotencyRecord, CostCorrection kind
crates/store-{sqlite,postgres}/migrations/0013_distribution.sql
crates/store-{sqlite,postgres}/src/{idempotency,tx,inventory}.rs
crates/api/src/
  ops/idempotency.rs         # Actor, IdempotencyKey, replay
  ops/cost_correction.rs     # correct_opening_cost
  routes/cost_corrections.rs
  auth/limiter.rs            # LoginLimiter
  client_ip.rs               # trusted proxies
  setup_code.rs              # SetupGate
  cli.rs                     # + healthcheck
crates/client/src/{lib,ops,error,version}.rs
crates/desktop/src/
  update/{mod,feed,source}.rs  # policy, signed feed, Velopack source
  log_file.rs                  # rotating writer
  self_check.rs                # gridflow --self-check
  controller/{updates,opening_cost}.rs
crates/desktop/ui/screens/{updates,opening_cost}.slint
packaging/
  icon/{gridflow.svg,gridflow.png,gridflow.ico,gridflow.icns}
  linux/{gridflow.desktop,PKGBUILD.in,render-pkgbuild.sh}
  {build,test}-{windows,macos,linux}.*, sign-feeds.sh, test-update.sh
  update-key.pub               # added by the owner
  about.toml, about.hbs        # third-party notices
docker/{api.Dockerfile,release-linux.Dockerfile}
deploy/{docker-compose.yml,Caddyfile,.env.example}
docs/{API,DEPLOYMENT,INSTALLING,RELEASING}.md, docs/es/{DESPLIEGUE,INSTALAR}.md
.github/workflows/release.yml
```

---

## Part A — Safe retries and the opening cost

### Task 1: Record the owner's decisions and the Phase 6 roadmap

**Files:** Modify the spec (§18, marks in §12 and §12.1), `docs/ROADMAP.md`, this plan.

- [x] **Step 1:** Append to spec §18 a block `**<fecha>, al aprobar el plan de la Fase 6** [Decisión del dueño]:`, numbered from 50, in Spanish: one item per D1–D10 with the choice and what was discarded, and one listing the agent decisions not vetoed. Mark §12.1 "Pendiente de verificar" as resolved, pointing to D5; mark the publishing line of §12 if D4 is A.
- [x] **Step 2:** Under each of D3–D10 write "**Decisión del dueño: X**". If one differs from the recommendation, change its tasks before Task 2 starts.
- [x] **Step 3:** ROADMAP: Phase 6 🔄 `0/21 tareas` and a detail table with one row per task.
- [x] **Step 4:** Commit `docs: record owner decisions for phase 6`.

---

### Task 2: Migration 0013 and storage (D1, D2)

**Files:**
- Create: `crates/store-{sqlite,postgres}/migrations/0013_distribution.sql`, `crates/store-{sqlite,postgres}/src/idempotency.rs`
- Modify: `crates/store/src/{model,tx,transfer,contract}.rs`, both engines' `lib.rs`, `tx.rs`, `inventory.rs`, `crates/client/src/version.rs`

**Interfaces — Produces:**
- `OperationKind::CostCorrection` (key `cost_correction`).
- `pub struct IdempotencyRecord { pub key: Uuid, pub user_id: Uuid, pub request_hash: [u8; 32], pub operation_id: Uuid, pub warnings_json: String }`.
- `StoreTx::claim_idempotency_key(&mut self, key: Uuid) -> Result<Option<IdempotencyRecord>, StoreError>`: on PostgreSQL it first takes `pg_advisory_xact_lock` on the key, so a second transaction with the same key waits for the first and then sees its row. SQLite already serializes writers.
- `StoreTx::insert_idempotency_record(&mut self, record: &IdempotencyRecord) -> Result<(), StoreError>`.
- `CostAdjustment::amount` may be negative (the cost went **up**) but not zero. The report queries subtract the sum, so they need no change.
- `StoreTx::layer_last_moved(&mut self, layer_id: Uuid) -> Result<Option<NaiveDate>, StoreError>`: the latest date on which a consumption of the layer took effect or was undone.
- `StoreTx::layers_raised_on(&mut self, product_id: Uuid) -> Result<Vec<(Uuid, NaiveDate)>, StoreError>`: the open layers with an active negative adjustment, each with the latest date of one.

Schema: table `idempotency_keys` (`key` primary key, `user_id`, `request_hash`, `operation_id` unique, `warnings`), all `NOT NULL`, with foreign keys; `operations.kind` accepts `cost_correction` (SQLite rebuilds the table as 0012 does, keeping the `rowid` order); `cost_adjustments.amount` becomes `CHECK (amount <> 0)` (SQLite rebuilds it with its three indexes). `TABLES` gains `idempotency_keys` after `operations`.

- [x] **Step 1: Write the failing tests:** contract `claimed_key_is_found_after_commit`, `rolled_back_key_is_free`, `negative_cost_adjustment_round_trips`, `zero_cost_adjustment_is_invalid`; PostgreSQL `second_claim_waits_for_the_first`; `upgrade_from_schema_12_keeps_every_row_and_report` with a committed schema-12 fixture (the method of Phase 5 Task 8: rows equal, `PRAGMA foreign_key_check` empty, stored report JSON byte-identical); the SQLite → PostgreSQL move copies a database with both new kinds of row.
- [x] **Step 2:** Run `cargo test -p gridflow-store-sqlite -p gridflow-store-postgres`. Expected: FAIL.
- [x] **Step 3:** Implement. **Step 4:** pass; `bash scripts/sqlx-check.sh` clean.
- [x] **Step 5:** Commit `feat(store): idempotency keys and cost correction schema`.

**As built:** a consumption cancelled on its own date does not count for `layer_last_moved`, as in `later_consumptions` (#131). Until Task 5, `cancel` refuses a `cost_correction` as `not_cancellable`; nothing can record one yet. `upgrade_from_schema_12_keeps_every_row_and_report` is in `crates/api/tests/migrate.rs`, because the reports come from the API; the whole-schema comparison stays in `upgrade_from_11_keeps_every_row`.

---

### Task 3: Idempotent recording in the API (D1)

**Files:**
- Create: `crates/api/src/ops/idempotency.rs`, `crates/api/tests/idempotency.rs`
- Modify: `crates/api/src/ops/mod.rs` and every `ops/*.rs` that posts, the routes that call them, `extract.rs`, `error.rs`, `openapi.rs`

**Interfaces — Produces:**
- `pub struct IdempotencyKey { pub key: Uuid, pub request_hash: [u8; 32] }`: SHA-256 of the method, the path and the raw body.
- `pub struct Actor { pub user_id: Uuid, pub key: Option<IdempotencyKey> }`, which replaces the `user_id: Uuid` parameter of every posting function and of `PostingContext::{begin, begin_locked}`.
- `begin*` claims the key **before** reading the settings: it is the first lock of the transaction. `finish` writes the record with the warnings just before the commit.
- `pub async fn replay(store: &Arc<dyn Store>, result: Result<Posted, ApiError>) -> Result<(Posted, bool), ApiError>`: turns the internal `ApiError::AlreadyRecorded(Box<IdempotencyRecord>)` into the operation as it stands now plus its stored warnings; `true` means replayed.
- Header `Idempotency-Key` (a UUID; anything else is `422`). A replay answers with the usual status and `Idempotency-Replayed: true`. The same key with another user or another hash is `409 idempotency_key_reused`.
- Routes covered: every `POST` that records one operation, including cancellation, asset disposal and the opening. Setup, login and `periods/close` are not. Each covered route documents the header.

A refused request records nothing, so its key stays free.

- [x] **Step 1: Write the failing tests** (`engines()`): `retry_returns_the_same_operation` (a 180 000 sale sent twice → the same id, one operation listed, stock taken once, the same warnings, the replay header on the second); `same_key_other_body_is_refused`; `same_key_other_user_is_refused`; `refused_request_leaves_the_key_free`; `simultaneous_retries_record_once` (8 parallel requests for the last unit in stock → all succeed with one id); `retried_cancellation_returns_the_cancellation`; `every_recording_route_documents_the_header` (walks the OpenAPI document); `without_a_key_nothing_changes`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test -p gridflow-api` passes.
- [x] **Step 5:** Commit `feat(api): idempotency keys when recording`.

**As built:** a disposal also answers with the depreciation it posted first, and no other stored data tells that apart from the depreciation of a period close, so `warnings_json` holds an object: `{"warnings": […]}`, plus `depreciation_ids` for a disposal. The disposal route uses `replay_disposal`, the twin of `replay`. The extractor `Recording<T>` (`extract.rs`) reads the header and the body; `recorded` (`routes/purchases.rs`) answers for every other route.

---

### Task 4: The app retries safely (D1)

**Files:** Modify `crates/client/src/{lib,ops}.rs`, `crates/desktop/src/controller/{documents,assets,settlements,production_orders,operations}.rs`, `crates/desktop/ui/messages.slint`, the es `.po`. Test: `crates/client/tests/endpoints.rs`, `crates/desktop/tests/controllers/{documents,operations}.rs`.

**Interfaces — Produces:**
- Every recording method of `ApiClient` takes `key: Uuid` and sends the header.
- `pub struct DraftKey(Uuid)` in `documents.rs`: created with an empty form, kept through refusals, timeouts and edits, replaced only after a recorded answer or when the form is cleared.
- When `may_be_recorded(&error)`: "No supimos si se registró. Presiona Registrar otra vez: no se duplicará." On `idempotency_key_reused`: "Esta operación ya se registró con los datos anteriores. Búscala en Operaciones.", with a button that opens Operations.
- The production-only warning is removed. A retried cancellation opens the corrected form as usual (closes the Phase 5 carry-over).

- [x] **Step 1: Write the failing tests:** `lost_answer_then_retry_records_once` (a test proxy drops the first response), for a sale, an expense, a collection and a production order; `edited_after_a_lost_answer_is_explained`; `cancel_with_a_lost_answer_still_opens_the_corrected_form`; `clearing_the_form_makes_a_new_key`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): retrying never records twice`.

**As built:**
- The rule for a key lives in `DraftKey` (`documents.rs`): only an emptied form or another operation put on it (a corrected one, a return or discount just opened) gets a new key. `not_recorded` (same file) turns every failure of every form into what it shows, and `may_be_recorded` moved there from `production_orders.rs`.
- After `idempotency_key_reused` the form and its key stay: posting again gives the same message and never a second operation; putting the earlier data back gives the recorded operation; "Limpiar" starts another operation.
- While a collection, payment or disposal is being sent, or is or may be recorded, a reload does not replace its open items or assets, nor ask for the exchange rate again: the retry would send something else.
- The "No supimos…" message stays on the form until the server settles it, also after a busy server or a field to fix. If the form is off screen the toast sends the user back to its screen.
- A corrected document parked by opening another kind keeps its key and that message.
- A cancellation has no form, so its key, its date and the operation as it was stay in the operations screen, by operation, until the server answers. Its message is its own ("No supimos si se canceló la operación…"), as is the one for a sale, purchase or expense whose form was left while it was being sent ("No supimos si se registró la operación que dejaste…").
- The tests of the forms themselves are in `crates/desktop/src/controller/retry_tests.rs`, over the proxy in `crates/desktop/tests/ui/proxy.rs`.

---

### Task 5: Opening cost correction in the API (D2)

**Files:** Create `crates/api/src/ops/cost_correction.rs`, `crates/api/src/routes/cost_corrections.rs`, `crates/api/tests/cost_corrections.rs`. Modify `ops/{stock,cancel}.rs`, `routes/mod.rs`, `openapi.rs`, `reports/i18n.rs`.

**Interfaces — Produces:** `POST /opening/cost-corrections` (owners only), idempotent as in Task 3; `correct_opening_cost(store: &Arc<dyn Store>, actor: Actor, request: CostCorrectionRequest) -> Result<Posted, ApiError>`.

```rust
pub struct CostCorrectionRequest { pub date: NaiveDate, pub memo: Option<String>, pub lines: Vec<CostCorrectionLine> }
pub struct CostCorrectionLine { pub opening_line_no: i32, pub serial: Option<String>, pub cost_base: i64 }
```

`cost_base` is what the **whole** line should have cost; for a serial product it is that unit's cost and `serial` is required.

Rules:
- New remaining cost = `cost_base × qty_remaining / qty_in`, half away from zero. The change goes to the layer (`reprice_layer`, both costs by the same amount) or the serial item, to a `CostAdjustment`, and to the entry: Inventory against `OpeningBalanceEquity`. No income-statement account.
- `related_id` is the opening, so cancelling the opening while a correction is active is `409 has_dependents`.
- No active opening → `409 no_opening`. Nothing left of the line, or a unit not in stock → `409 layer_consumed`. No line changes its cost → `422`. An unknown or repeated line → `422` with `details.line`.
- The date follows `check_date` and may not be before `layer_last_moved` (`409 insufficient_stock_at_date`).
- `StockOut`: a layer or serial unit whose cost was changed on day R, up or down, gives nothing to an exit dated before R (agent decision 8, extended by the review of this task).
- Cancelling is allowed while the layer has exactly the quantity and cost the correction left; otherwise `409 layer_consumed`.

- [x] **Step 1: Write the failing tests** (`engines()`): `corrects_only_what_is_left` (10 kg at 0, 4 used, `cost_base` 18 000 → the layer has 6 kg worth 10 800, the entry is Inventory +10 800 / OpeningBalanceEquity −10 800, the earlier sale's cost is still 0); `next_sale_uses_the_new_cost` (1 kg → 1 800); `closed_months_do_not_change` (the nine JSON reports byte-identical); `lowering_a_cost_works`; `serial_unit_cost_is_corrected`; `backdated_exit_cannot_use_the_raised_layer`; `date_before_the_last_use_is_refused`; `cancel_restores_the_cost_and_is_refused_after_use`; `opening_with_a_correction_cannot_be_cancelled`; `only_owners`; and a property test: after any sequence of sales, corrections and cancellations, the inventory report equals the Inventory account and no product shows a negative value on any date.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): correct the cost of an opening line`.

**As built:**
- `StoreTx::layers_raised_on` (Task 2) became `StoreTx::cost_corrections(product_id)`, which returns each correction of the open layers and in-stock units with its date and its cancellation date. The rules below need units and cancelled corrections, not only active rises of layers.
- An exit dated before the cost of its goods changed cannot use them, whether they are a layer or a serial unit and whether the cost went up or down. It takes the next layer or is refused. A correction may not be dated before the latest one of the same line or unit either (both `409 insufficient_stock_at_date`). A correction cancelled on a later day counts for both until that day: while it was in force, the cost was another.
- A unit that came back into stock after the correction's date is `409 serial_unavailable_at_date`, as for any exit.
- Goods used before a correction come back at their old cost when their operation is cancelled, so the day with the least goods does not always tell the cost of the others. A corrected layer then gives nothing if a later day is worth less than that day, or has the same goods at another cost. An exit is never repriced.
- A correction cannot be cancelled while a later one of the same goods is active, nor an opening or a customer return on a day before its goods were last corrected.
- Limit of 5000 lines, as in the opening. The label in `reports/i18n.rs` was already there (Task 2).

---

### Task 6: Opening cost correction in the app (D2)

**Files:** Create `crates/desktop/src/controller/opening_cost.rs`, `crates/desktop/ui/screens/opening_cost.slint`. Modify `controller/{mod,operations}.rs`, `ui/screens/operations.slint`, `ui/help.slint`, `src/help.rs`, `crates/client/src/ops.rs`, the es `.po`. Test: `crates/desktop/tests/controllers/opening_cost.rs`.

**Interfaces — Produces:** `ApiClient::correct_opening_cost`. The detail of an opening has "Corregir costo inicial" (owners): one row per stock line with what was loaded, what is left, its current cost and the correct total cost; below, the new value of what is left. `HelpTopic::OpeningCost` explains, with the flour example, that past sales keep their cost.

- [x] **Step 1: Write the failing tests:** `shows_what_is_left_and_its_new_value`; `records_the_correction`; `used_up_line_is_disabled_with_a_reason`; `cancelling_an_opening_with_other_operations_warns` (the dialog says it cannot be loaded again while other operations are active, and offers the cost correction).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): correct the opening cost`.

**As built:**
- No endpoint gave what is left per opening line, so `GET /operations/{id}` of the **active opening** carries `stock_left` (one entry per line, or per serial unit in stock: quantity, cost as loaded and cost now). It is one new query per engine, `Store::opening_stock_left`; no migration. A line without an entry is used up.
- The form takes the place of the operations screen while it is open, and stays with its key when the user looks at something else. Its stock is read again with the opening, except while the correction may be recorded.
- The preview uses `gridflow_core::share`, the function the API records with.
- The cancel dialog of an opening warns only when there is another active operation, which is asked for when the opening is read; otherwise it says the opening can be loaded again. An opening and a cost correction have their own texts for `layer_consumed` and `has_dependents`.
- The texts of `insufficient_stock_at_date` and `serial_unavailable_at_date` now say that goods whose cost was corrected later do not count, and the line of the form suggests a later date. The text for an order without cost sends the owner to this form instead of leaving no way out.

---

## Part B — Server mode

### Task 7: Login attempt limit (§18 point 2)

**Files:** Create `crates/api/src/auth/limiter.rs`, `crates/api/src/client_ip.rs`, `crates/api/tests/login_limit.rs`. Modify `routes/auth.rs`, `config.rs`, `error.rs`, `lib.rs`, `crates/desktop/src/embedded.rs`, `crates/client/src/{lib,error}.rs`, the login screen and the es `.po`.

**Interfaces — Produces:**
- `LoginLimiter::check(&self, ip: IpAddr, username: &str, now: Instant) -> Result<(), Duration>`, with `record_failure` and `record_success` taking the same arguments; `AppState.login: LoginLimiter`.
- Limits in a 15-minute window: 5 per (address, username), 20 per address, 50 per username; then 15 minutes blocked. IPv6 counts by /64. A success clears that (address, username) only. At most 10 000 entries, the oldest dropped first. Unknown usernames count the same as real ones.
- `429 too_many_attempts` with `Retry-After`, answered before the password is checked. `ClientError::TooManyAttempts { retry_after: Option<u64> }`; the app says how many minutes to wait.
- `GRIDFLOW_TRUSTED_PROXIES` (addresses or CIDR ranges, comma separated; default none). `client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &TrustedProxies) -> IpAddr`: the peer, unless it is trusted; then the right-most `X-Forwarded-For` address that is not trusted. `serve` provides the peer address.

- [x] **Step 1: Write the failing tests:** unit tests for each limit, the end of the window (injected `Instant`), /64 grouping and the entry cap; `client_ip` with an untrusted peer that forges the header, a trusted proxy, a chain of two, and a malformed header; HTTP `sixth_attempt_is_429_even_with_the_right_password`, `another_address_can_still_log_in`, `login_after_the_wait_works`, `forged_header_does_not_evade_the_limit`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): limit login attempts by address and user`.

**As built:** the login handler calls `begin(ip, username, now)`, which checks and reserves a place in one step, so parallel requests cannot pass the limit together; a caller that hangs up counts as a failure and a server error does not. `check` alone reserves nothing. For Task 8: `check_address(ip, now)` and `record_address_failure(ip, now)`, with no username, and the extractor `ClientIp`; compare the code without awaiting between the two. The 10 000 entries are split in three equal parts (pairs, addresses, usernames); when one is full the oldest goes first, except entries that are blocking somebody. `AppState` also gets `trusted_proxies`.

---

### Task 8: Setup code on servers (D3)

**Files:** Create `crates/api/src/setup_code.rs`. Modify `routes/{setup,health}.rs`, `main.rs`, `lib.rs`, `config.rs`, `error.rs`, `crates/client/src/auth.rs`, the desktop setup screen, its controller and the es `.po`. Test: `crates/api/tests/setup.rs`, `crates/desktop/tests/controllers/startup.rs`.

**Interfaces — Produces:**
- `pub enum SetupGate { Open, Code([u8; 32]) }` in `AppState` (a hash, compared in constant time). The embedded API is `Open`; the `gridflow-api` binary always uses `Code`, because behind a proxy it cannot tell whether it is exposed.
- On start without a business, the binary makes a 12-character code (Crockford base 32, `XXXX-XXXX-XXXX`), or takes `GRIDFLOW_SETUP_CODE`, and logs it once. Each start makes a new one. Once there is a business it does nothing.
- `SetupRequest.setup_code: Option<String>`; missing or wrong → `403 setup_code_required`. Wrong codes count in the per-address limit of Task 7. `/health` adds the capability `setup_code`, so the app shows the field only when needed, with help on where to find it.

- [x] **Step 1: Write the failing tests:** `setup_without_the_code_is_refused`; `setup_with_the_code_works_in_any_case_and_without_dashes`; `guessing_is_limited`; `embedded_setup_needs_no_code`; `debug_never_shows_the_code`; desktop `remote_setup_asks_for_the_code`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): require a setup code on servers`.

**As built:** `/health` lists `setup_code` only while there is no business. An empty `GRIDFLOW_SETUP_CODE` counts as unset, so Compose can pass it through; a weak or malformed one (not 12 to 64 characters of Crockford's base 32, or fewer than 5 different ones) stops the start. A missing code answers the same 403 as a wrong one but does not count in the limit. Over a database that has a business the binary keeps a code that nobody knows, so emptying the database under it does not open the setup. The setup screen also got "Change mode": without it, somebody without the code could not go back. The help in the app names the Compose service `api` (Task 10) and the unit `gridflow-api`; keep both names in the guide.

---

### Task 9: Server hardening carry-overs (§18 point 48)

**Files:** Modify `crates/api/src/{main,cli,openapi}.rs`, `routes/backup.rs`, `reports/limit.rs`, `crates/store-postgres/src/transfer.rs`, `crates/client/src/{lib,error}.rs`, desktop messages and the es `.po`, `Cargo.toml`. Test: `crates/api/tests/{backup,health,migrate}.rs`, `crates/client/tests/tls.rs`.

**Interfaces — Produces:**
- The server also stops cleanly on SIGTERM (`docker stop`), not only on Ctrl-C.
- `gridflow-api healthcheck`: requests `/api/v1/health` on the port of `GRIDFLOW_BIND` over loopback; exit 0 or 1 within 3 s.
- One backup at a time; a second waits up to 10 s, then `503 server_busy`. The permit lasts until the download ends.
- The move to PostgreSQL sets `lock_timeout = '10s'`; when it expires, the message says that another program is using the target database.
- `/docs` assets are sent with gzip. Nothing under `/api/v1` is compressed.
- `ClientError::Tls(String)` (code `tls`) for certificate failures: "El certificado de seguridad del servidor no es válido o venció."

- [x] **Step 1: Write the failing tests:** `second_backup_waits_then_is_busy`; `healthcheck_reports_a_dead_server`; `sigterm_lets_a_request_finish` (Linux); `move_fails_fast_when_the_target_is_locked`; `docs_are_gzipped_and_reports_are_not`; `self_signed_and_expired_certificates_give_the_tls_code` (certificates made in the test with `rcgen`).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): server hardening`.

**As built:** A stop takes 8 s at most: 6 for the requests in progress, 1 to close the database and 1 for what is still running, under the 10 s of `docker stop`. A stop asked for during the start is obeyed too. `healthcheck` writes its request on a TCP connection, with no HTTP client, and gives up after 2 s; when `GRIDFLOW_BIND` is one address it asks there, not over loopback. A backup whose client hangs up during the copy keeps its turn until the copy ends. Only the connections of the move have the `lock_timeout`; its error is `target_in_use`. The message of `server_busy` now names both reports and backups. The document at `/api/v1/openapi.json` is not compressed either. From the reviews of Tasks 7 and 8: a weak `GRIDFLOW_SETUP_CODE` stops the start only while there is no business, and a peer outside `GRIDFLOW_TRUSTED_PROXIES` that sends `X-Forwarded-For` is logged once. The two password fields of the setup screen are now side by side: with every error shown, the button was below a window 720 px high.

---

### Task 10: Docker image and deployment (D9)

**Files:** Create `docker/api.Dockerfile` (+ `.dockerignore`), `deploy/docker-compose.yml`, `deploy/Caddyfile`, `deploy/.env.example`, `scripts/deploy-smoke.sh`, `docs/DEPLOYMENT.md`, `docs/es/DESPLIEGUE.md`.

**Interfaces — Produces:**
- An image with only the binary, CA certificates and licences; non-root user, port 8080, `HEALTHCHECK` with the command of Task 9; it works with a read-only root file system and a `/tmp` tmpfs.
- Compose services `caddy` (the only one with published ports, 80 and 443), `api` (image `ghcr.io/daniels0720/gridflow-api:${GRIDFLOW_VERSION}`) and `postgres:17` (named volume). `.env` holds `GRIDFLOW_DOMAIN`, `GRIDFLOW_VERSION`, `POSTGRES_PASSWORD` and an optional `GRIDFLOW_BANXICO_TOKEN`; an empty domain or password stops the start with a message. `GRIDFLOW_TRUSTED_PROXIES` is the fixed subnet of the compose network.
- The guide: a VPS from zero to the first login (DNS, `.env`, `up -d`, finding the setup code, connecting the app); **updating: `pg_dump` first**, then pull; restoring a dump; moving a local database (the move command over an SSH tunnel); the plain binary with `systemd`; resetting the owner's password.

- [x] **Step 1:** Write `scripts/deploy-smoke.sh`: it builds the image and starts the compose project under its own name (`gridflow-smoke`, own volumes and ports, Caddy's internal certificate); checks health over HTTPS, setup without the code (403) and with it (201), one sale, a restart that keeps the data, a clean `docker stop` in under 10 s, that `id -u` is not 0, and that 5432 and 8080 are not published; then removes only its own project.
- [x] **Step 2:** Run it: fails. **Step 3:** write the files. **Step 4:** it passes; note the image size and memory in the PR.
- [x] **Step 5:** Follow the guide's commands literally against the smoke project; fix every step that does not work as written.
- [x] **Step 6:** Commit `feat: docker image and server deployment`.

**As built:** `GRIDFLOW_TRUSTED_PROXIES` is Caddy's fixed address (10.231.57.2) and not the whole network, where Docker's gateway also has an address. PostgreSQL has a fixed address too, for the SSH tunnel of the move. The ports are published on IPv4 only: Docker hands over every IPv6 visitor with the gateway's address, so they would share the limit of failed sign-ins. The image is `gcr.io/distroless/cc-debian13` (the C library, CA certificates, no shell) plus the binary; it has no `id`, so the smoke test reads the user from `docker top`. `/tmp` is a 64 MB tmpfs: only the SQLite backup needs room there, and this server uses PostgreSQL. `THIRD_PARTY_NOTICES.html` goes into `/licenses` once Task 16 makes it. The guide expects the archives of Tasks 18 and 19 to hold `gridflow-api` at their top level.

---

## Part C — The installed app

### Task 11: Log rotation, icon and self-check

**Files:** Create `crates/desktop/src/{log_file,self_check}.rs`, `packaging/icon/*`. Modify `crates/desktop/src/main.rs`, `build.rs`, `ui/app.slint`, the About screen.

**Interfaces — Produces:**
- `RotatingFile::open(path: &Path, max_bytes: u64) -> io::Result<RotatingFile>` (`impl Write`): past 5 MB it renames `gridflow.log` to `gridflow.log.1`, replacing it. About shows the version and a button that opens the log's folder.
- The icon (a plain "G") as SVG, PNG 256, ICO and ICNS; in the Windows executable, the window and the packages.
- `gridflow --self-check <FILE>`: no window; starts the embedded API in a temporary folder, sets up a business, renders one PDF, and writes `{"version","schema_version","ok"}` to FILE. Exit 0 or 1. It never touches the real data folder. The packaging tests use it.

- [x] **Step 1: Write the failing tests:** `rotates_at_the_limit_and_keeps_one`; `appends_to_an_existing_log`; `self_check_writes_its_report` and `self_check_leaves_the_data_folder_alone` (they run the binary with `GRIDFLOW_DATA_DIR` set).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): log rotation, icon and self-check`.

**As built:** a debug build has no log file, so there the About button says "Open the data folder"; it opens the same folder. When the rename fails the log goes on in the same file and tries again after another tenth of the limit. The PNG, ICO and ICNS are made from `packaging/icon/gridflow.svg` by `cargo run -p gridflow-desktop --example make_icons`, and the G is a placeholder. The icon and version of the executable come from `winresource`, a build dependency on Windows only. `--self-check` without a FILE is an error (exit 1); a failed check says why on stderr and reports `"ok": false`, with `"schema_version": null` when it did not get that far. A second commit draws the label of the date fields, which only screen readers got, and a third keeps the "nothing recorded yet" text of the short lists from falling on the buttons or outside the window.

---

### Task 12: Production list in one request (D10)

**Files:** Modify `crates/store/src/{model,contract}.rs`, both engines' `operations.rs`, `crates/api/src/routes/operations.rs`, `crates/desktop/src/controller/production_orders.rs`. Test: `crates/api/tests/operations_list.rs`, `crates/desktop/tests/controllers/production.rs`.

**Interfaces — Produces:** `OperationDto.produced: Option<ProducedDto>`, `ProducedDto { product_id: Uuid, name: String, quantity: Quantity, unit: String, cost_base: i64 }`, only for `production`, read with the page in one query.

- [x] **Step 1: Write the failing tests:** `production_rows_say_what_they_made`; `other_kinds_have_no_produced`; desktop `order_list_needs_one_request` (a counting test server).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `perf: list production orders in one request`.

**As built:** `produced` is only in the list (`GET /operations`) and is left out of every other answer and kind; `Store::list_operations` returns `ListedOperation { operation, produced }`, so `lib.rs` of the three store crates changes too. The query cuts the page first and then joins at most the first output line of each order. The name is the one of the day of the order, the unit the product's current one, as the screen already showed. The app fills `produced` in for the order it has just recorded. A row without it shows its date and status only. A second commit, `fix(client): never use a proxy for loopback`, keeps requests to this computer off the proxy that the environment variables name (`HTTP_PROXY` and the like; the app does not read the proxy settings of the system).

---

### Task 13: Forms survive an expired session and a correction (D10)

**Files:** Modify `crates/desktop/src/controller/{mod,startup,documents,assets,settlements,production_orders,operations}.rs`, the es `.po`. Test: `crates/desktop/tests/controllers/{shell,documents,operations}.rs`.

**Interfaces — Produces:** when a session expires, unfinished forms and their `DraftKey`s stay in memory, never on disk. The same user signing in to the same server or file finds them. Another user, server or file, and an explicit sign-out, discard them. A corrected sale, purchase or expense waits with a notice while another is being typed, as production orders already do (Phase 5 Task 18).

- [x] **Step 1: Write the failing tests:** `typed_sale_survives_an_expired_session`; `another_user_does_not_see_the_form`; `signing_out_discards_the_forms`; `corrected_sale_waits_for_the_typed_one`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): keep typed forms`.

**As built:** the tests drive the real forms, so they are in `crates/desktop/src/controller/kept_tests.rs`, next to `retry_tests.rs`. The owner of the forms is the user id on one server address or local file; anybody else's sign-in empties everything before the shell shows. A session that ends by itself, one's own new password or role, and a local server that does not start again keep the forms; "Sign out", closing the session in use and changing the mode discard them, without a warning, as before. Going to another server does not discard them by itself, signing in there does, so a mistyped address costs nothing. A form being sent when the session ends comes back as "we do not know if it was recorded", with its key. What is typed on Sales, Purchases, Expenses and each movement of Settlements now stays when another of them opens, sent or not. A return or discount closed without an answer comes back when it is opened again. Corrected settlements and asset forms wait like the corrected documents. A form that a reload leaves without its contact, account, product, category, VAT rate, item or asset says so in a warning. The catalog and recipe forms have no key: the recipe stays, a catalog form is lost, as before.

---

### Task 14: Signed updates: feed and policy (§12.1, D5, D7)

**Files:** Create `crates/desktop/src/update/{mod,feed,source}.rs`, `crates/desktop/tests/controllers/updates.rs`. Modify `crates/desktop/{Cargo.toml,build.rs,src/main.rs}`.

**Interfaces — Produces:**
- `verify_feed(json: &[u8], signature: &str, key: &PublicKey) -> Result<VelopackAssetFeed, UpdateError>`: the minisign signature is checked over the exact bytes before parsing; any asset without a 64-digit SHA-256, or with a path in its name, refuses the whole feed.
- `SignedSource` (`impl velopack::sources::UpdateSource`): reads `releases.<channel>.json` and its `.minisig` from `https://github.com/DanielS0720/GridFlow/releases/latest/download/`, and packages from `.../releases/download/v<version>/`. HTTPS only, time limits, a 1 MB cap on the feed, and the signed size as the cap of each package.
- After downloading, the full package on disk is hashed again and compared with the signed feed before it may be applied: Velopack 1.2.0 does not do this for a package rebuilt from deltas or already on disk. Check the same code in 1.2.161 first and note it in the PR.
- `pub enum InstallKind { SelfUpdating, Packaged, Development }`: a Velopack install; `.deb` or AUR (a marker file next to the binary); anything else.
- `pub enum UpdateOffer { None, Install { version: String, notes: String }, Notice { version: String }, ServerFirst { version: String, server: String } }` from `decide(current: &str, available: Option<&Available>, kind: InstallKind, server_version: Option<&str>) -> UpdateOffer`, with `pub struct Available { pub version: String, pub notes: String }`. In remote mode, a version whose major and minor differ from the server's gives `ServerFirst`.
- The public key is compiled in from `packaging/update-key.pub`; `GRIDFLOW_UPDATE_KEY_FILE` at **build** time replaces it (tests). Without a key, updates are off. `GRIDFLOW_UPDATE_URL` at run time changes the address, never the key.
- `VelopackApp::build().set_auto_apply_on_startup(false).run()` is the first statement of `main`.
- Channels: `win-x64`, `osx-arm64`, `osx-x64`, `linux-x64`.

- [x] **Step 1: Write the failing tests** (a local HTTP server and a key made in the test): `valid_feed_is_offered`; `tampered_unsigned_and_wrong_key_feeds_are_refused`; `feed_without_sha256_is_refused`; `package_with_another_hash_is_not_applied`; `older_or_equal_version_is_ignored`; `offline_and_html_answers_are_quiet`; `server_mode_never_offers_an_incompatible_version`; `packaged_install_only_gets_a_notice`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): signed update feed`.

**As built:** the tests are unit tests of `update` (the file stays in `tests/controllers/`), so the certificate that they inject does not exist in the program. **Updates always download the full package, never deltas** (owner's decision, spec §18 item 61): Velopack 1.2.161 compresses a rebuilt package again, so it can never match the signed SHA-256, and on Windows it replaces `Update.exe` with the one inside the unchecked package. A signed feed is also refused when it is for another package id or channel (the file names carry the channel). On Linux the packages go to the user's cache folder, not Velopack's `/var/tmp/velopack`, which another user could create first; a folder that others can change, or a parent of it, is refused, except a parent that only the user's own private group can write (0775 with umask 002). A Velopack install that this user cannot replace (place or owner), or whose packages folder is refused, only gets the notice; on Windows also one outside the user's folder, such as a portable copy on another drive. Only Ed25519 keys and signatures are accepted (`minisign -G -E`; owner's decision, spec §18 item 62); minisign 2 makes SLH-DSA keys by default. The marker file is `gridflow.packaged`. A test build (`GRIDFLOW_UPDATE_KEY_FILE`) may also set `GRIDFLOW_UPDATE_CA_FILE`, one PEM root trusted instead of the system's; without the key file it stops the build. `ureq` stays below 3.6 in `Cargo.lock`, because 3.6 links a second cryptography library.

---

### Task 15: Updates in the app

**Files:** Create `crates/desktop/src/controller/updates.rs`, `crates/desktop/ui/screens/updates.slint`. Modify `controller/{mod,my_account}.rs`, `src/prefs.rs`, `ui/screens/{shell,my_account}.slint`, the es `.po`. Test: `crates/desktop/tests/controllers/updates.rs`, `tests/ui/shell.rs`.

**Interfaces — Consumes:** Task 14. **Produces:** one check in the background after the window opens; a discreet notice in the header; a panel with the notes as plain text, a progress bar and "Actualizar"; `Prefs.check_updates: bool` (default true) in Mi cuenta, and "Buscar actualizaciones". "Actualizar" is disabled while something is being recorded; with typed forms it asks first. It stops the embedded API and releases the data folder before Velopack restarts the app. A failure leaves the app open with a message.

- [x] **Step 1: Write the failing tests:** `notice_appears_and_can_be_dismissed`; `update_waits_for_a_recording`; `update_asks_before_losing_a_form`; `failed_download_leaves_the_app_working`; `turned_off_makes_no_request`; `server_first_shows_no_button`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): update from the app`.

**As built:** the tests drive the window with a fake updater behind `UpdateService`, so they are unit tests in `src/controller/update_tests.rs`. The button also shows on the "Update the app" screen: before 1.0, a server that was updated first no longer lets the app in, so the panel of the signed-in app alone could never offer it. An operation that may be recorded makes the update wait while its user can send it again or clear it. The panel's button says "Actualizar GridFlow", because the header already has "Actualizar" (reload). `decide` answers `ServerFirst` only for a version newer than the server's.

---

## Part D — Packages and releases

### Task 16: Third-party notices and the Windows installer

**Files:** Create `packaging/{about.toml,about.hbs}`, `scripts/notices.sh`, `packaging/build-windows.sh`, `packaging/test-windows.ps1`. Modify the About screen, `Cargo.toml` (`[profile.release]`: thin LTO, stripped symbols), `scripts/ci.sh`.

**Interfaces — Produces:**
- `scripts/notices.sh` writes `THIRD_PARTY_NOTICES.html` with `cargo-about` (every crate of the app and the API, plus Inter, Swagger UI, Slint and the source links MPL-2.0 asks for). A licence outside the allow list fails the lint job. Every package includes the file and About opens it.
- `packaging/build-windows.sh <version> <out>`: `vpk pack --packId GridFlowApp --channel win-x64 --msi --instLocation PerUser`; output `GridFlow-<version>-win-x64.msi`, the feed and the packages. `Setup.exe` is not published.

- [x] **Step 1:** Write `packaging/test-windows.ps1`, for a CI runner only (it refuses to run unless `CI` is set): silent install, `--self-check` of the installed program, a database placed in the real `%LocalAppData%\GridFlow\data`, uninstall; then the database is still there byte for byte and the program is gone.
- [x] **Step 2:** Run it in a temporary pull-request job: fails. **Step 3:** implement. **Step 4:** passes; note the size and build time.
- [x] **Step 5:** Commit `feat: windows installer and third-party notices`.

**As built:** the installer's title is `GridFlow App`, never `GridFlow`: Velopack's MSI also deletes `%LocalAppData%\<title>` when it uninstalls, which would be the user's books. `test-windows.ps1` reads both names in the `.msi` before it installs it. The C library is linked into `gridflow.exe`, because a new Windows does not have Visual C++'s. The notices are made for each package and are not in the repository, since they change with `Cargo.lock`; the lint job makes them too. `vpk` and `cargo-about` are downloaded at a fixed version and SHA-256 (`scripts/packaging-tools.sh`), without the .NET SDK. The temporary job is `.github/workflows/packages.yml`; Tasks 17 and 18 add theirs and Task 19 takes them over. The archives of the server (Task 19) need the notices too. Measured on the GitHub runner: `.msi` 41.4 MB; the build takes 20 to 28 minutes with nothing cached, and installing, running and removing takes 11 seconds. The job found a bug of the app: on Windows, an answer that came after the window closed made the program abort while it ended (`Bridge::end`).

---

### Task 17: macOS disk image (D7)

**Files:** Create `packaging/build-macos.sh`, `packaging/test-macos.sh`.

**Interfaces — Produces:** `build-macos.sh <arm64|x64> <version> <out>` on `macos-15` / `macos-15-intel`: a `.app` (bundle id `io.github.daniels0720.gridflow`, icon, version), an ad-hoc signature over the whole bundle, Velopack's updater included (`codesign --sign -`), `vpk pack` for channel `osx-arm64` / `osx-x64`, and `GridFlow-<version>-macos-<arch>.dmg` made with `hdiutil` from the packed `.app`, with a link to Applications.

- [x] **Step 1:** Write `test-macos.sh`: it mounts the image, copies the app, and checks that `codesign --verify --deep --strict` passes, `--self-check` passes and the architecture is right.
- [x] **Step 2:** fails. **Step 3:** implement. **Step 4:** passes on both architectures. If `vpk` cannot pack without an Apple identity, build the `.dmg` directly and apply the fallback of D7 (notice only on macOS); record it in the PR and the roadmap.
- [x] **Step 5:** Commit `feat: macos disk image`.

**As built:** both images are built on `macos-15` (Apple Silicon), the Intel one by cross-compiling, and each one is tested on a Mac of its own kind (`macos-15`, `macos-15-intel`) that did not build it. The Intel runners are slower, and `cargo-about` has no download for them. `build-macos.sh` first packs a program that does nothing, so a problem with `vpk`, the signature or `hdiutil` shows before the long build. The title is `GridFlow`: on macOS Velopack only writes and deletes the bundle, `~/Library/Caches/velopack/GridFlowApp` and its log, never a folder named after the title. The image is made with `hdiutil create`, tried up to 5 times because it sometimes fails on the runners with "Resource busy"; `hdiutil makehybrid` avoids that, but the Finder attributes that it adds make the signature of the copied app invalid (found by `test-macos.sh` on an Intel Mac). `build-macos.sh` checks the signature inside the image too. The oldest macOS is 11. In `packages.yml` a small job decides which system's packages a change needs. Measured on the GitHub runners: the `.dmg` is 46.2 MB for Apple Silicon and 49.5 MB for Intel; each build takes 14 to 18 minutes with nothing cached, and installing and running takes under half a minute. `vpk` packs without an Apple identity, so the fallback of D7 is not needed for packing; Task 20 tests the update itself.

---

### Task 18: Linux packages (D5, D6)

**Files:** Create `docker/release-linux.Dockerfile` (Ubuntu 22.04, glibc 2.35), `packaging/build-linux.sh`, `packaging/linux/{gridflow.desktop,PKGBUILD.in,render-pkgbuild.sh}`, `packaging/test-linux.sh`. Modify `crates/desktop/Cargo.toml` (`[package.metadata.deb]`).

**Interfaces — Produces:** `build-linux.sh <version> <out>`: `GridFlow-<version>-linux-x64.AppImage` (channel `linux-x64`), `gridflow_<version>_amd64.deb`, `gridflow-api-<version>-linux-x64.tar.gz`, and a rendered `PKGBUILD` with `.SRCINFO` for `gridflow-bin`, built from the `.deb` with its SHA-256. The `.deb` and the AUR package carry the `Packaged` marker. Starting dependency list: `libfontconfig1`, `libxkbcommon0`, `libxkbcommon-x11-0`; recommended `libgl1`, `gnome-keyring | kwalletmanager`, `xdg-desktop-portal`.

- [x] **Step 1:** Write `test-linux.sh`, in containers: the `.deb` installs with `apt` on Ubuntu 22.04, Ubuntu 24.04 and Debian 12, passes `--self-check`, opens a window under Xvfb, and uninstalls keeping the user's data; the AppImage does the same on Fedora and, separately, without FUSE (`--appimage-extract-and-run`); the `PKGBUILD` builds with `makepkg` and passes `namcap` on Arch.
- [x] **Step 2:** fails. **Step 3:** implement; correct the dependency list with what the clean containers really need.
- [x] **Step 4:** passes.
- [x] **Step 5:** Commit `feat: linux packages`.

**As built:** the clean containers need more than the starting list. The app loads the X11 and Wayland libraries by itself, so no tool finds them: `libx11-6`, `libx11-xcb1`, `libxcursor1`, `libxi6`, `libwayland-client0` and `libwayland-egl1` are dependencies too (without the last one the app ends in a panic under Wayland with GPU acceleration), and so is `ca-certificates`, without which the app cannot talk to its own local server. `libegl1` and `xdg-utils` are also recommended. The AppImage has no libraries inside: it uses those of the desktop. `main.rs` gives the windows the name `gridflow`, so that Linux finds their icon in `gridflow.desktop`. The marker is `/usr/bin/gridflow.packaged`. The recipe for Arch is in `aur/` (`PKGBUILD`, `.SRCINFO`); its SHA-256 is of the `.deb` of the same build, so the release must publish that same file. `build-linux.sh` runs inside `docker/release-linux.Dockerfile` and first packs a program that does nothing; `--debug` packs a debug build to try the packaging, refuses to run in CI and puts `-debug` in the names. It only builds for x64; the server for arm64 is Task 19. `test-linux.sh` runs seven containers in parallel, with the X server in another one so that its libraries do not hide a missing dependency; it also starts the server from its archive. The AppImage runtime contains libfuse (LGPL 2.1): the notices have its text and the links to its source. They also gained the fonts Cantarell (in the app itself, on Linux) and Ubuntu (in Velopack's updater). Measured on the GitHub runner: the build job takes 15 min 32 s and 16 min 58 s (two runs) with nothing cached, and the test 1 min 9 s; the AppImage is 50.1 MB, the `.deb` 29.5 MB and the archive of the server 27.0 MB. Ubuntu 26.04, which the runner has, confines `fusermount3` with AppArmor, and inside a container the AppImage could not mount, so `packages.yml` gives that profile one more capability on the runner. On a virtual machine with Ubuntu 26.04, outside a container and with the profile as it comes, a debug AppImage mounted and passed its self-check. A desktop session, Ubuntu 25.04 and 25.10 were not tried. On a computer with that Ubuntu the `fedora` job of `test-linux.sh` fails for the same reason.

---

### Task 19: Release workflow (D4, D8)

**Files:** Create `.github/workflows/release.yml`, `packaging/sign-feeds.sh`, `scripts/check-version.sh`.

**Interfaces — Produces:**
- On a tag `v*`: `check-version.sh` (the tag equals the workspace version, `CHANGELOG.md` has that section, the tag is on `main`), then builds for the four desktop channels and the API (Linux x64 and arm64, on native runners), then one job that signs the feeds, writes `SHA256SUMS`, pushes the multi-architecture image to GHCR and creates a **draft** release with the changelog section as notes.
- On a pull request that touches `packaging/**`, `docker/**`, `deploy/**` or the workflow: the same builds with a throwaway key; workflow artifacts only, no release and no image push.
- Default permissions `contents: read`. Only the last job gets `contents: write` and `packages: write`, and only that job sees the secrets, in the `release` environment. A tag without the secrets or without `packaging/update-key.pub` fails before building, with a message that points to `docs/RELEASING.md`.
- The image gets the tag `<version>` in the draft step. `latest` moves in a second job, triggered by `release: published`.
- No deltas: only full packages are built and published (owner's decision, spec §18 item 61).

- [x] **Step 1:** Write the test of `check-version.sh` (matching tag, wrong tag, missing changelog section): fails. **Step 2:** implement it and the workflow; `actionlint` is clean.
- [x] **Step 3:** The dry run of this PR passes in every job within the limit of D8; note each time and size.
- [x] **Step 4:** A signature made by `sign-feeds.sh` is accepted by `verify_feed` (Task 14).
- [x] **Step 5:** Commit `ci: build releases from tags`.

**As built:** `release.yml` takes over the jobs of `packages.yml`, which is gone. **The secrets are only checked at the start of the last job**, not before building: an environment's secrets reach every job that names the environment, and GitHub does not let the workflow's token list them, so an earlier check would break the rule that only the last job sees them. The owner confirmed this on 2026-12-27. The first job does check the tag, `packaging/update-key.pub` and that the environment `release` exists and is limited to some branches or tags. A tag without the secrets fails after the builds; once they are added, that job alone can run again for 7 days. The last job signs, checks each signature with `packaging/update-key.pub`, writes `SHA256SUMS`, pushes the image and makes the draft; it refuses a version that is already published before it changes anything, deletes the drafts that other runs left, and the draft's title says "incomplete: do not publish" until every file is there with the right SHA-256. A version such as `0.3.0-rc.1` is marked as a pre-release, and `latest` never moves to it. The scripts are `packaging/{assemble-release,sign-feeds,library-sources}.sh` and `scripts/{check-version,push-image,draft-release}.sh`; the lint job runs `scripts/test-release.sh`, with a stand-in for `gh`. The pull-request run has a last job of its own, `dry-run`, with no secrets: it signs with a throwaway key and pushes the image to a throwaway registry. A partial change (one system) builds only its packages and has no `dry-run`. `build-linux.sh --server` makes the archive of the server for ARM. The two images are built apart, each one is tested with `deploy-smoke.sh`, and those same files are joined and pushed. The recipe for Arch is published as `gridflow-bin-<version>.PKGBUILD` and `.SRCINFO`, because GitHub renames a file that starts with a dot. The source of libfuse goes with every release (spec §18 item 64). `minisign` 2.0.1 is downloaded at a fixed SHA-256. **Windows build time:** the timings of Linux and macOS show that build scripts and proc macros are not what takes long (that of the app takes 7 to 8 s): 60% is GridFlow's own code and the final optimisation. On Windows, 3 min 27 s went to the tools and `notices.sh` before the first crate: `notices.sh` no longer starts programs for each crate (44 s to 24 s on one computer, the same file byte for byte), and it runs beside the build. The profile of the release did not change, so neither did the program. **Measured in the last run of PR #154, in which every check passed** (in parentheses, an earlier run): windows 26:05 (22:11, so the speed of the runner decides, and the faster `notices.sh` gives little margin), linux-build 13:43 (19:39), macos-build 15:46 for arm64 (19:52) and 16:39 for x64 (18:09), linux-arm64 6:55, image 7:39 for amd64 and 7:27 for arm64, dry-run 0:54, macos-test 0:24 and 0:35, linux-test 1:19. In bytes: the `.msi` 41,168,896; the `.dmg` 46,146,252 for arm64 and 49,532,128 for x64; the AppImage 50,055,672; the `.deb` 29,514,252; the archive of the server 26,952,334 for x64 and 25,644,051 for arm64; the packages of the updates 43.1 to 49.4 MB. GitHub sometimes gives no Mac within 15 minutes, and then those jobs must be run again.

---

### Task 20: Update end to end on each system

**Files:** Create `packaging/test-update.sh`. Modify `.github/workflows/release.yml` (dry run only), `crates/desktop/src/self_check.rs`.

**Interfaces — Produces:** `gridflow --self-check <FILE> --update`: the same policy, download, verification and apply code as the app, without a window. It exists only in builds made with `GRIDFLOW_UPDATE_KEY_FILE`, so an installed release cannot be updated silently from a command line.

- [x] **Step 1:** Write `test-update.sh`: it builds versions 0.3.0-test.1 and 0.3.0-test.2 with a throwaway key; installs the first; creates a business; serves the second from a local HTTPS server; updates; then the version is the second and the business is still there. It repeats with a tampered feed, a tampered package and a download cut halfway: the first version still runs each time.
- [x] **Step 2:** fails. **Step 3:** implement.
- [x] **Step 4, Windows and AppImage:** passes.
- [x] **Step 4, macOS (both):** passes. If macOS does not pass after 3 attempts, apply the fallback of D7 there and record it.
- [x] **Step 5:** Commit `test: update end to end`.

**As built:** `test-update.sh` has three steps, `keys`, `build` and `run`, because two versions do not fit in one job of 15 minutes: Windows and Linux build each version in a job of its own and update in a third one; on macOS one job for each architecture builds both, and another one updates on a Mac of that kind. Measured in CI: Windows 10 min 7 s and 12 min 8 s to build and 46 s to update; Linux 8 min 18 s, 8 min 29 s and 35 s; macOS 12 min 27 s (arm64) and 11 min 41 s (x64) to build both, and about 1 min and 1 min 38 s for the update without its last checks, which had not passed yet. On macOS the test sees that the process of the new version shows a window, in the list of the window server, and then ends it with a signal: closing it by its button is not covered there, because it needs the permission of Accessibility (test-macos.sh does it with the release program). The packages come from the scripts of a release with almost no optimisation (`opt-level = 0`, no LTO), so it proves the updater, the packing, the installation and the restart, but not the optimised program, which the other package tests run. Both versions have the same database, so it proves no migration. The update jobs run on a pull request that touches the updater, the self-check, the packing scripts, the version of Velopack or the workflow, and never for a tag. The keys go from job to job in an artifact of one day; only these packages trust them. After each attack it checks that no updater started, that the program is the same byte for byte and that no part of a package is left. A second GridFlow, with other books, is open during the update: on Windows Velopack ends every program of its folder, so what is typed there and not recorded is lost, and its books are not; on Linux and macOS it goes on with the old version. The app and the self-check share `update::install` (stop the server, release the folder, start the updater). The task found a bug: when an answer came late, on Windows the program aborted while it ended for an update (`Bridge::abandon`). The app writes its version, and whether the books have a business, in its log when its server answers. The macOS packages have no entitlements instead of Velopack's five (`packaging/gridflow.entitlements`). `packaging/check-program.sh` looks for the code of the test in every release program: it stops a tag that has it, and on a pull request, whose packages are test builds, it has to find it. **The update passed on every system, macOS on both kinds of processor included, in the last run of [PR #155](https://github.com/DanielS0720/GridFlow/pull/155), in which every check was green;** the fallback of D7 is not needed. Its times: update-macos 12 min 41 s (arm64) and 12 min 0 s (x64), update-macos-test 34 s and 1 min 32 s, update-windows-build 11 min 53 s and 9 min 59 s, update-windows 46 s, update-linux-build 8 min 56 s and 7 min 49 s, update-linux 41 s, windows 20 min 19 s, macos-build 12 min 33 s (arm64) and 17 min 42 s (x64). The log of macOS on both runners has about 29,000 lines about permissions, and none names App Management (`kTCCServiceSystemPolicyAppBundles`): there macOS never asked for it. A person's own Mac is still untried, and may ask.

---

### Task 21: Documentation, version 0.3.0 and roadmap

**Files:** Create `docs/{API,INSTALLING,RELEASING}.md`, `docs/es/INSTALAR.md`. Modify `README.md`, `README.es.md`, `CHANGELOG.md`, `Cargo.toml`, `Cargo.lock`, `docs/ROADMAP.md`.

- [x] **Step 1:** READMEs: what GridFlow is, with a screenshot of the dashboard and its Sankey (made with `seed_demo`, invented data), download links by system, the server in a few commands, then links to the guides. The long API sections move to `docs/API.md`. Remove "installers are still to come" and the "no login-attempt limit" warning.
- [x] **Step 2:** Installing guides: each system's steps with the warnings as they really appear (Windows SmartScreen; macOS: try to open it, then System Settings → Privacy & Security → "Open Anyway"), checking `SHA256SUMS`, where the data and the log live, updating, uninstalling (the data stays; how to delete it on purpose), and the keychain question on macOS after an update.
- [x] **Step 3:** `RELEASING.md` for the owner: making and keeping the minisign key, the two secrets and the `release` environment, `develop` → `main`, the tag, reviewing and publishing the draft, AUR (D6), a bad release (publish a fixed higher version; never replace files), and a lost or stolen key. **Required before the secrets are added,** because nothing in the repository can replace them: the environment `release` limited to the tags `v*` (without it, a workflow of any branch could read the key), and a rule that only the owner creates, moves or deletes those tags (a tag on any commit runs the workflow of that commit). Both exist on GitHub since 2026-12-27, made at the owner's request; the environment has no secrets yet. Also: publishing an older version later (0.2.9 after 0.3.0) moves the `latest` of the image back to it.
- [x] **Step 4:** Version 0.3.0 in the workspace. `CHANGELOG.md`: a `[0.3.0]` section for Phases 3 to 6 with the upgrade notes: schema 13, `pg_dump` before upgrading a server, and the app and the server must both be 0.3.
- [x] **Step 5:** Full local suite and `docker compose -f docker-compose.ci.yml run --rm ci` → exit 0, under 15 minutes. Note the times.
- [x] **Step 6:** Commit `docs: installation, releases and version 0.3.0`.

**As built:** `docs/es/API.md` was added, which the plan did not list: the long sections of `README.es.md` would have been lost without it. The README keeps short sections "Moving from local to a server" and "Backups", because the app and the API point to them. The pictures are `docs/images/dashboard-{en,es}.png`, taken from the real app with `seed_demo`. The changelog says `[0.3.0] - Unreleased`; the owner sets the date before the pull request to `main` (`RELEASING.md`). `scripts/release-notes.sh`, which the plan did not list, prints the notes of a version: its section of the changelog for the release on GitHub and, since the final fix wave, `packaging/notes/<version>.md` for the lists of updates (spec §18 point 67). `gridflow-api` is only published for Linux, so on Windows and macOS an owner of local books who forgot the password needs the source code: the guide says so. Never run: the owner's real key, the AUR commands, moving `latest` back by hand, and the Mac steps in front of a person. Times on Windows: the suite with a cold build 985 s, with the Docker CI and clippy running beside it for part of that time (1736 passed, 1 ignored); the Docker CI 616 s. Its image has to be rebuilt once (`docker compose -f docker-compose.ci.yml build ci`) on a computer that has the one from before Task 19, which lacks `jq`.

---

## Phase 6 done when

- Tasks 1–21 are merged to `develop` with green CI, and the owner's answers are in spec §18.
- Sending the same operation again never records it twice, from any form, on both engines.
- The cost of what is left of an opening line can be corrected without changing any earlier report.
- A new server cannot be claimed by a stranger, limits login attempts behind a proxy, and starts from the deployment guide as written.
- The release dry run builds every package of §12, and each one was installed, run and removed on a clean system with the user's data intact.
- An installed app updates itself on Windows and AppImage (and on macOS, or the fallback of D7 is recorded), and refuses anything without a valid signature.
- Nothing was tagged, released or pushed to `main`: v0.3.0 is the owner's.
