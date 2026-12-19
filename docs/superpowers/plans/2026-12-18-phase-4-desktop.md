# GridFlow Phase 4 — Desktop App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native Slint desktop app, in Spanish and English, through which a small business does everything Phases 1–3 built: it picks local mode (its own SQLite file, with the API running inside the app on `127.0.0.1`) or remote mode (a server URL over HTTPS), signs in, records every operation except production, sees a dashboard with this month's KPIs and an interactive Sankey, views and downloads every report, manages its settings and users, and reads a plain-language explanation of every accounting concept. The Phase 3 follow-ups (M3, M4, I3, `/docs` offline) are closed first.

**Architecture:** The app never touches the database (§5.1). A new crate `gridflow-client` is a typed async HTTP client over the API's own request/response types (D2). A new crate `gridflow-desktop` holds the Slint UI (`ui/*.slint`, compiled by `slint-build` with bundled translations, D4), thin Rust controllers that turn form text into API requests and API answers into view data, the embedded API for local mode (`gridflow_api::serve` on `127.0.0.1:0` in a background Tokio runtime), the OS secret store for the session token (D3) and the preferences file that remembers the mode. The Sankey is laid out by `gridflow_core::sankey::layout` inside the app at the widget's size and drawn with Slint `Path` elements; hover uses `SankeyGeometry::hit` (§8.3). Label placement and small-category grouping move into core (I3, D7) so the app, the SVG/PNG and the PDF draw the same picture (§4).

**Tech Stack:** As Phase 3 (Rust 2024, Tokio, Axum 0.8, SQLx 0.9, utoipa 6). New: `slint` / `slint-build` **1.19.1** (GPL-3.0 OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0; used under the royalty-free desktop licence, which requires the "Made with Slint" credit, §11, §13), `i-slint-backend-testing` **=1.19.1** (dev only), `keyring` **4.2.0** (MIT OR Apache-2.0; default `v1` stores: Windows Credential Manager, macOS Keychain, Secret Service over pure-Rust `zbus`), `directories` **6.0.0** (MIT OR Apache-2.0), `rfd` **0.18** (MIT; `xdg-portal` only, no GTK), `utoipa-swagger-ui` **10.0.2** with `vendored` (MIT OR Apache-2.0; Swagger UI itself is Apache-2.0) replacing `utoipa-scalar` (D8), and `reqwest` 0.13.5 (already in the workspace; the client adds its `query` feature). Check every version with `npx ctx7@latest` (Slint: `/websites/slint_dev`; keyring: `/open-source-cooperative/keyring-rs/v4.2.0`) and crates.io before adding it.

**Spec:** `docs/superpowers/specs/2026-12-16-gridflow-design.md` (Spanish; cited as §N), especially §4, §5, §6, §7.1, §7.3, §8.3, §8.4, §9, §11, §12.1, §13, §14 item 4, §17, §18.

**Carried over from the Phase 3 final review:**
- **M3:** `Cache-Control: no-store` on every JSON report and on `GET /business-profile/logo` (Task 2).
- **M4:** a concurrency limit for PNG/PDF rendering (Task 2).
- **I3:** Sankey labels that collide, and no outer margin; fixed in core geometry so app, PNG and PDF match (Task 4, with D7 in Task 3).
- ROADMAP "Documentación `/docs` sin internet" (Task 5, D8).

## Decisiones del dueño (pendientes de aprobación)

El loop **no ejecuta este plan** hasta que apruebes (o cambies) estas nueve decisiones. El plan ya asume la opción recomendada en cada una y marca las tareas afectadas con "(D#)". La Tarea 1 anota tus respuestas en el §18 del diseño.

### D1 · Renderer de Slint: el motor que pinta la pantalla (Tareas 12 y 29)

El *renderer* es la pieza que convierte la interfaz en píxeles. Algunos usan la tarjeta de video (OpenGL) y otros solo el procesador.
*Ejemplo:* en tu PC con tarjeta de video, el Sankey se dibuja con la GPU. En una laptop vieja o una máquina virtual sin OpenGL, la app debe abrir de todas formas.

- **A. FemtoVG (OpenGL) y, si falla, el renderer por software.**
  - ✅ Ligero en disco y en memoria; compila rápido; sin descargas al compilar.
  - ✅ Si no hay OpenGL, la app cambia sola al modo software (y hay una opción "modo de compatibilidad gráfica" en la configuración).
  - ❌ El texto a veces se ve un poco menos nítido que con Skia.
- **B. Skia** (el motor de Chrome).
  - ✅ La mejor calidad de texto y curvas.
  - ❌ Pesado en disco; la compilación es lenta y descarga binarios de Skia al compilar (rompe la compilación sin internet y alarga el CI).
- **C. Solo software.**
  - ✅ Funciona en cualquier PC.
  - ❌ Más lento con ventanas grandes; sin aceleración.

**Recomendación: A.** Es el equilibrio que pide §4 (app ligera). La Tarea 29 mide la memoria en reposo y el tiempo de dibujo del tablero, y compara las curvas del Sankey en pantalla contra el PNG de la API; si la calidad no alcanza, te lo reporto antes de cerrar la fase. Detalle verificado: las *features* por defecto de Slint (`backend-default`) pueden intentar compilar el backend de Qt en Linux, así que el plan las apaga y elige a mano `backend-winit` + `renderer-femtovg` + `renderer-software`.

### D2 · Cómo habla la app con la API (Tareas 7–10)

La app manda y recibe JSON. Hay que decidir quién escribe ese código y cómo se mantiene igual a la API.
*Ejemplo:* si mañana la venta agrega un campo, ¿quién se entera: el compilador o el usuario con un error raro?

- **A. La app llama a `reqwest` directamente** con los tipos de la API.
  - ✅ Menos piezas.
  - ❌ Las llamadas HTTP quedan regadas en las pantallas; difícil de probar sin abrir ventanas.
- **B. Un crate nuevo `crates/client`**: un cliente async con un método por endpoint, que reutiliza los tipos de la API.
  - ✅ Si la API cambia un tipo, el cliente no compila: el error aparece al construir, no en uso.
  - ✅ Se prueba solo, contra la API real en memoria, sin interfaz.
  - ✅ Reutilizable (por ejemplo, para scripts o una futura herramienta de migración).
  - ❌ Hoy los tipos de la API van en un solo sentido (las respuestas solo se escriben y las peticiones solo se leen). La Tarea 7 les agrega el otro sentido, sin cambiar el JSON.
- **C. Un cliente generado desde OpenAPI.**
  - ✅ Automático.
  - ❌ Agrega un generador y código que nadie lee; los tipos generados duplican los de la API y pueden desfasarse.

**Recomendación: B.** El cliente depende de `gridflow-api` para los tipos; no pesa de más porque la app ya incluye la API completa para el modo local.

### D3 · Dónde se guarda la sesión si la PC no tiene almacén seguro (Tarea 15)

El diseño (§6) guarda el token de sesión en el almacén seguro del sistema (Windows Credential Manager, Llavero de macOS, Secret Service en Linux) y propone, como respaldo para un Arch mínimo sin Secret Service, "un archivo cifrado". El problema: para cifrar hace falta una llave, y si la llave vive en el mismo disco, quien copie la carpeta se lleva la llave y el archivo. Es seguridad aparente.
*Ejemplo:* tu hermana instala GridFlow en un Arch sin escritorio completo. ¿Debe la app recordar su sesión?

- **A. Archivo cifrado, como dice el diseño.**
  - ✅ Recuerda la sesión.
  - ❌ La llave queda junto al archivo: protege lo mismo que un archivo simple, pero da una falsa sensación de seguridad y agrega código de cifrado que mantener.
- **B. No guardar la sesión: iniciar sesión en cada arranque** (solo en esas PCs; en Windows, macOS y Linux con GNOME o KDE se usa el almacén seguro).
  - ✅ No queda ningún token en disco. Nada que robar.
  - ✅ Cero código de cifrado.
  - ❌ Hay que escribir la contraseña cada vez que se abre la app en esa PC. La app lo avisa una vez.
- **C. Archivo simple con permisos 0600** (solo tu usuario lo lee), como hacen `gh` o `ssh`.
  - ✅ Recuerda la sesión; honesto sobre lo que protege.
  - ❌ Cualquier programa que corra con tu usuario, o quien copie el disco, puede leer el token (válido hasta 30 días, aunque se puede revocar).

**Recomendación: B.** Es la única que no deja un secreto legible en disco. El costo (escribir la contraseña al abrir) solo lo paga quien no tiene almacén seguro. Esto cambia la propuesta del §6, por eso necesita tu aprobación.

### D4 · Traducción de la app (Tareas 12, 17 y 18)

- **A. `@tr()` de Slint con archivos gettext `.po` incluidos en el programa** y cambio de idioma en caliente (`select_bundled_translation`).
  - ✅ Los textos viven junto a la pantalla; Slint ya sabe traducirlos y cambiar de idioma sin reiniciar.
  - ✅ El formato `.po` lo editan herramientas comunes (Poedit).
  - ❌ Los textos que arma Rust (mensajes de error) se piden a un "global" de Slint para que también se traduzcan; el plan ya lo prevé.
  - Detalle verificado: el idioma "por defecto" de Slint es el de los textos fuente, así que el código lleva los textos en inglés y el español vive en `lang/es/LC_MESSAGES/gridflow-desktop.po`. Una prueba revisa que **cada** texto tenga traducción.
- **B. Textos desde Rust (Fluent).**
  - ✅ Un solo sistema para todo.
  - ❌ Cada texto de pantalla se vuelve una propiedad que Rust llena a mano: mucho código repetido y fácil de olvidar.

**Recomendación: A.**

### D5 · Pruebas de la interfaz (Tareas 16, 17, 20, 25 y 30)

- **A. Pruebas sin ventana** con el backend de pruebas de Slint (`i-slint-backend-testing`), que maneja los flujos clave contra la API incrustada sobre SQLite, más pruebas unitarias de la lógica de cada pantalla.
  - ✅ Prueban lo que el usuario hace (llenar, pulsar, ver el resultado) y corren en CI sin pantalla.
  - ❌ Ese crate es "interno" de Slint: su API puede cambiar entre versiones. Se fija la versión exacta (`=1.19.1`).
- **B. Solo la lógica de las pantallas.**
  - ✅ Rápido y estable.
  - ❌ No detecta un botón mal conectado.
- **C. Comparar capturas de pantalla.**
  - ❌ Frágil: cambia con la fuente, el renderer y el sistema.

**Recomendación: A, con pocos flujos** (unos diez en total) para que todo el CI siga bajo 15 minutos.

### D6 · Cómo se escriben los montos (Tareas 11 y 20–28)

*Ejemplo:* ¿"1,234.50" son mil doscientos treinta y cuatro pesos con cincuenta, o uno con veintitrés?

- **A. Siempre "." para decimales y "," para miles, en ambos idiomas** (la convención de México y EE. UU.). Lo escrito se convierte a centavos enteros, nunca a flotante.
  - ✅ Un solo formato; coincide con los reportes PDF (Fase 3) y con lo que se usa en México.
  - ✅ Un monto como "1.234,56" (formato europeo) se rechaza con un mensaje, en vez de entenderse mal.
  - ❌ Un usuario europeo tendría que adaptarse (no es el público de GridFlow).
- **B. Un separador por idioma.**
  - ❌ En español de México también se usa ".": cambiarlo confundiría justo a los usuarios reales.

**Recomendación: A.**

### D7 · Sankey con muchas categorías y etiquetas encimadas (Tareas 3 y 4)

Con 15 subcategorías de gasto, el Sankey se llena de franjas delgadas y sus etiquetas se enciman (hallazgo I3 de la revisión de la Fase 3).
*Ejemplo:* la ferretería tiene "Papelería" con $300 en un mes de $100,000 de ventas: es una franja de un píxel con una etiqueta que tapa a la de junto.

- **A. Agrupar las categorías pequeñas en "Otros".**
  - ✅ Un Sankey legible.
  - ❌ Con pocas categorías grandes, las etiquetas aún pueden encimarse.
- **B. No agrupar; solo mover u ocultar las etiquetas que chocan.**
  - ✅ Se ve cada categoría.
  - ❌ Con 15 franjas el diagrama sigue siendo ilegible.
- **C. Ambas.**
  - ✅ Legible siempre.
  - ❌ Algo más de código en `core`.

**Recomendación: C**, con estos números: dentro de cada sección (ingresos, costo de ventas, gastos de operación), una categoría con **menos del 3 % de los ingresos** del periodo va a "Otros", y si aun así quedan **más de 8** nodos, se dejan las 7 mayores más "Otros". "Otros" solo se crea si junta **al menos 2** categorías. Mermas y Depreciación nunca se agrupan. Al pasar el mouse sobre "Otros", la app muestra cada categoría que contiene, y las tablas de los reportes siguen listando **todas** las categorías. Las etiquetas se acomodan para no encimarse; la que no cabe cerca de su nodo se oculta en el dibujo (se ve al pasar el mouse y en la tabla).

### D8 · `/docs` sin internet (Tarea 5)

Hoy la página `/docs` (la documentación interactiva de la API) descarga su código de un CDN. Sin internet, en modo local, no carga.

- **A. Incluir los archivos de Scalar en el programa.**
  - ✅ Se queda la interfaz actual. Licencia MIT.
  - ❌ Hay que copiar a mano un archivo de 4.9 MB al repo y actualizarlo a mano. Scalar además pide sus fuentes a `fonts.scalar.com` (se puede apagar).
- **B. Swagger UI con sus archivos incluidos** (`utoipa-swagger-ui` con la *feature* `vendored`).
  - ✅ Verificado en el código de su `build.rs`: con `vendored` toma Swagger UI de un crate publicado y **no descarga nada al compilar** (sin `vendored` sí lo descarga de GitHub, lo que rompería la compilación sin internet).
  - ✅ Se actualiza con `cargo`, como cualquier dependencia. Licencias MIT/Apache-2.0.
  - ❌ Cambia el aspecto de `/docs`. Swagger UI consulta por defecto un validador en internet; el plan lo apaga (`validatorUrl: none`).
- **C. Dejar el CDN y documentarlo.**
  - ❌ `/docs` no funciona sin internet.

**Recomendación: B.** Es la única verificada que funciona sin internet y sin pasos manuales.

### D9 · Meta de memoria de la app (Tarea 29)

"Memoria" aquí es la RAM que el sistema le asigna a la app (RSS), medida con el tablero abierto y en reposo.

- **A. ≤ 100 MB.**
  - ❌ Muy justa: la app incluye la API, SQLite y el motor de PDF.
- **B. ≤ 150 MB.**
  - ✅ Holgada para todo lo que lleva, y todavía muy por debajo de una app Electron (300–500 MB).
- **C. Sin meta, solo medir.**
  - ❌ Sin meta no hay forma de decir "esto está mal".

**Recomendación: B**, medida en Windows y en Linux. Generar un PDF sube la memoria un momento; la meta se mide en reposo.

### Decisiones del agente (puedes vetarlas)

Son prácticas de seguridad o de bajo nivel que el plan ya aplica:

1. **Modo remoto solo por HTTPS**, salvo `localhost`, `127.0.0.1` y `::1` (pruebas en tu PC). Una URL sin `https://` lo recibe automáticamente.
2. **Límite de reportes pesados (M4):** la API genera a la vez como máximo la mitad de los núcleos del procesador en PNG/PDF (mínimo 1, máximo 4). Las demás peticiones **esperan hasta 10 s**; si no se libera un turno, responden `503 server_busy` con `Retry-After: 5`, y la app dice "El servidor está ocupado generando otros reportes; intenta de nuevo en unos segundos". Así un servidor pequeño no se queda sin memoria.
3. **`Cache-Control: no-store`** en todos los reportes JSON y en el logo (M3): ningún proxy ni disco guarda cifras del negocio.
4. **La API local escucha solo en `127.0.0.1`**, en un puerto libre que elige el sistema; nadie en la red puede conectarse, y se apaga al cerrar la app.
5. **Una sola app abierta por carpeta de datos** (archivo de bloqueo). Si abres GridFlow dos veces, la segunda avisa y se cierra.
6. **Regla de versiones app ↔ API** (§12.1): en `0.x`, app y API deben tener el mismo `0.MENOR`; desde `1.0`, el mismo MAYOR y la API al menos el MENOR de la app; y la base de datos al menos en el esquema 11. Si no, la app dice cuál actualizar.
7. **Ventanas de abrir/guardar archivo** con `rfd` (nativas en Windows y macOS; en Linux por el portal del escritorio, sin GTK).
8. **El token de Banxico en modo local** se guarda en el almacén seguro, como la sesión (con D3-B, en una PC sin almacén se pide en cada arranque).
9. **Tasas de IVA de la instalación** (§7.3: 16 %, 8 %, 0 %, editables) como un campo de la configuración (migración 0011). "Exento" siempre está disponible.
10. **Idioma al primer arranque:** el del sistema (español si empieza con `es` o si no se puede saber, como suele pasar en Windows; inglés si es otro). Se cambia en la configuración.
11. **Fechas** se escriben como AAAA-MM-DD o se eligen en un calendario.
12. **Dónde viven los archivos:** la base de datos local y las preferencias en las carpetas estándar del sistema (`directories`), mostradas en "Acerca de". `GRIDFLOW_DATA_DIR` permite otra carpeta (pruebas, USB).

### Preguntas abiertas (no bloquean el plan)

- **Botón de respaldo en la app** (§9, propuesta): ¿en esta fase o en la 6? Hoy la API respalda el SQLite antes de migrar.
- **Herramienta de migración SQLite → PostgreSQL** (§9): ¿en qué fase?
- **Cambiar la contraseña propia** siendo capturista o lector: la API no lo permite hoy (solo un dueño cambia contraseñas). ¿Lo agregamos?
- **Ver y cerrar sesiones de otros usuarios:** hoy cada quien ve las suyas; desactivar a un usuario cierra todas las suyas. ¿Basta?
- **Tamaño mínimo de ventana:** propongo 1280 × 720.

## Global Constraints

Phases 1–3 Global Constraints all still apply (English code, comments, identifiers and API messages; money never a float: `i64` minor units, rates with 6 implied decimals, percentages as basis points, `rust_decimal` for intermediate math, half away from zero; core without I/O; `/api/v1`; JSON errors `{"code","message"}`; both engines for store/API changes; new migrations only; records never edited; the AGENTS.md loop). In addition:

- **Branches:** `feature/p4-tNN-<slug>` from `develop`.
- **One migration this phase:** `0011_vat_rates.sql` (Task 6), same number in both engines; `schema_version()` becomes 11, and `gridflow_client::MIN_SCHEMA_VERSION = 11`.
- **The app never touches the database** (§5.1). Local mode: the API runs in-process, listening **only on `127.0.0.1`**, port chosen by the OS (`:0`). Remote mode: `https://` required except for loopback hosts.
- **Money in the app:** text is parsed into `i64` minor units by `gridflow_core::amount_text` (D6-A). `f32` appears only for pixels.
- **Slint:** `slint = { version = "1.19.1", default-features = false, features = ["std", "compat-1-2", "backend-winit", "renderer-femtovg", "renderer-software", "accessibility"] }`, `slint-build = "1.19.1"`. No Qt, no Skia (D1-A). The desktop crate declares **no Cargo features** (CI runs clippy with `--all-features`).
- **Text:** every visible string in `.slint` is `@tr("English source")`; Spanish lives in `crates/desktop/lang/es/LC_MESSAGES/gridflow-desktop.po` (D4-A). Strings Rust needs (error and warning messages, help) come from the Slint global `Messages`, so they are translated too. User data (names, memos) is never translated. API error `message`s stay English; the app shows `Messages.error-text(code)` and falls back to the API message for an unknown code.
- **Fonts and colours:** Inter is imported from `assets/fonts/` and is the window's `default-font-family`; fixed meaning colours as in Phase 3 (profit `#2E7D32`, cost or loss `#C62828`, neutral `#546E7A`); brand colours from the business profile only for the header and accents (§8.4).
- **Roles (§6):** viewer → no write actions shown; bookkeeper → no settings, close or users; owner → all. The API stays the authority: a `403` shows `Messages.error-text("forbidden")`.
- **Accessibility and tests:** every button, input and list has an `accessible-label` (the UI tests find elements by it).
- **Threads:** Slint runs on the main thread. One Tokio multi-thread runtime (2 workers) serves HTTP calls and the embedded API. Results return with `slint::invoke_from_event_loop`. The UI never blocks on I/O; every call shows a busy state and has a timeout (connect 5 s, request 30 s, PDF/PNG 120 s).
- **Secrets:** the session token and the Banxico token live only in the OS secret store, or in memory (D3-B). They never go to the preferences file or the logs.
- **Tests:** E2E/UI test files carry no comments and never sleep for a fixed time (poll with a timeout). UI tests live in one test target (`crates/desktop/tests/ui.rs` + `tests/ui/*.rs`) to limit link time. The whole `cargo test --workspace` stays under 15 minutes in CI (target 10).

## Review Focus

1. **A remote server that is unreachable, slow, plain HTTP, or not GridFlow** (wrong URL, a web page, a TLS error) → a clear message within the timeout, the app stays responsive and lets the user fix the URL; a plain `http://` non-loopback URL is refused before any request. Tests in Tasks 8 and 16.
2. **A session that ends while the app is open** (expired, revoked from another session, the user deactivated, or the owner resetting their own password) → the next call returns the user to the login screen with a message, the mode is kept, and the stale token is deleted from the secret store. Tests in Tasks 8, 17 and 28.
3. **Amounts typed the way people really type them:** `" 1234 "`, `"$1,234.5"`, `"1.234,56"`, `"1,23"`, `"-5"` where negatives are not allowed, three decimals for MXN, zero decimals for JPY, 20 digits → each accepted exactly or refused with a field message; no float anywhere. Tests in Task 11.
4. **Local data in odd places or states:** a data folder with spaces and accents (`C:\Users\José Pérez\…`), a read-only folder, a second copy of the app on the same folder, a database written by a newer GridFlow → a readable error or a working app, never a corrupted file. Tests in Tasks 13 and 14.
5. **Crowded or hostile content on screen:** 15 expense categories, 200-character names, emoji, a loss month, an empty month → the Sankey groups small categories, visible labels never overlap and stay inside the canvas, and hover still names every grouped category. Tests in Tasks 3, 4 and 25.

---

## File Structure

```
crates/core/src/
  amount_text.rs         # parse_amount, format_amount, parse_percent_bp, AmountError (D6)
  sankey/model.rs        # + grouping into "Otros" (D7): GroupingOptions, SankeyGroup
  sankey/layout.rs       # + margin, LabelBox, label placement (I3)
crates/api/src/
  reports/limit.rs       # RenderLimiter (M4)
  routes/reports.rs      # no-store on JSON (M3), limiter, grouped-node labels
  routes/business_profile.rs  # no-store on the logo (M3)
  openapi.rs             # Swagger UI vendored at /docs (D8)
  routes/*.rs, ops/*.rs  # wire types gain the other serde direction (D2)
crates/store*/           # 0011_vat_rates.sql, BusinessSettings.vat_rates_bp; SqliteStore::open_file
crates/client/           # gridflow-client (D2)
  src/{lib,error,url,version,auth,catalog,admin,ops,reports}.rs
  tests/{common/mod.rs,auth.rs,endpoints.rs,reports.rs}
crates/desktop/          # gridflow-desktop, binary `gridflow`
  build.rs               # slint-build with bundled translations
  ui/app.slint           # AppWindow: screen switcher
  ui/theme.slint, ui/messages.slint (global Messages), ui/help.slint
  ui/widgets/{money_field,date_field,data_table,toast,help_button,sankey}.slint
  ui/screens/{mode,setup,login,incompatible,shell,dashboard,catalogs,documents,settlements,assets,operations,reports,settings,users,about}.slint
  lang/es/LC_MESSAGES/gridflow-desktop.po
  src/main.rs, src/lib.rs
  src/paths.rs           # AppPaths, InstanceLock
  src/prefs.rs           # Prefs, Mode
  src/secrets.rs         # SecretStore, KeyringStore, MemoryStore (D3)
  src/embedded.rs        # EmbeddedApi
  src/bridge.rs          # Runtime handle, spawn_ui
  src/files.rs           # FilePicker, RfdPicker, FakePicker
  src/sankey_view.rs     # SankeyScene from the income-statement JSON
  src/controller/{mod,startup,catalogs,documents,settlements,assets,operations,dashboard,reports,settings,users}.rs
  tests/ui.rs + tests/ui/{common,startup,shell,sale,dashboard,scenario}.rs
  tests/controllers.rs + tests/controllers/*.rs
docker/ci.Dockerfile     # rust image + the Linux packages Slint needs
scripts/linux-deps.sh    # the apt packages, shared by GitHub CI and the Docker image
scripts/measure-desktop.{sh,ps1}  # RSS sampling (D9)
```

---

## Part A — Decisions and API follow-ups

### Task 1: Record the owner's decisions and the Phase 4 roadmap

**Files:**
- Modify: `docs/superpowers/specs/2026-12-16-gridflow-design.md` (§18), `docs/ROADMAP.md`
- Create: `docs/superpowers/plans/2026-12-18-phase-4-desktop.md` (this plan, if not already on `develop`)

**Interfaces:** none (docs).

- [ ] **Step 1:** Append to spec §18 a block headed `**2026-12-18, al aprobar el plan de la Fase 4** [Decisión del dueño]:`, numbered from 21, one item per answered D1–D9 (choice + one line on what was discarded and why), one item for the agent decisions the owner did not veto (list them by number), and the owner's answers to the open questions, if any. D3's item states that it replaces the "archivo cifrado" fallback of §6.
- [ ] **Step 2:** ROADMAP: Phase 4 row → plan link, 🔄, `0/30 tareas`. Add a "Fase 4 — detalle" table (T1–T30, one Spanish line each). In "Decisiones pendientes del dueño", mark the `/docs` row as decided (D8) and add the D1–D9 status row.
- [ ] **Step 3:** Commit `docs: record owner decisions and plan phase 4`.

---

### Task 2: No-store report answers and a render limit (M3, M4)

**Files:**
- Create: `crates/api/src/reports/limit.rs`
- Modify: `crates/api/src/reports/mod.rs`, `crates/api/src/lib.rs` (`AppState.render`), `crates/api/src/main.rs`, `crates/api/src/error.rs` (`Busy`), `crates/api/src/routes/reports.rs`, `crates/api/src/routes/reports/pdfs.rs`, `crates/api/src/routes/business_profile.rs`, `crates/api/Cargo.toml` (tokio `time` in normal deps), `crates/api/tests/common/mod.rs`
- Test: unit tests in `limit.rs`; `crates/api/tests/reports_limits.rs`

**Interfaces:**
- Produces:
  - `#[derive(Clone)] pub struct RenderLimiter { permits: Arc<Semaphore>, wait: Duration }` with `pub fn new(permits: usize, wait: Duration) -> RenderLimiter`, `impl Default` (permits `available_parallelism / 2` clamped to 1..=4, wait 10 s), `pub async fn run<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> Result<T, ApiError>` (waits at most `wait` for a permit, then `spawn_blocking` holding it; the permit travels into the blocking task as in `auth/password.rs`), and `pub fn try_hold(&self) -> Option<OwnedSemaphorePermit>` (tests).
  - `AppState { store, fx, clock, render: RenderLimiter }`. Every PNG and PDF handler renders through `state.render.run`. SVG is plain text and is not limited.
  - `pub use reports::limit::RenderLimiter;` in `lib.rs`.
  - `ApiError::Busy` → `503`, code `server_busy`, message `"the server is busy rendering other reports; try again shortly"`, header `Retry-After: 5`.
  - `Cache-Control: no-store` on the nine JSON report handlers (`income_statement`, `expenses`, `sales`, `vat`, `inventory`, `receivables`, `payables`, `money_accounts`, `fixed_assets`) and on `get_logo`. OpenAPI descriptions say so.
  - `common::spawn_app_with_limiter(limiter: RenderLimiter) -> TestApp`.

- [ ] **Step 1: Write the failing tests:** unit `run_waits_then_reports_busy` (permits 1, wait 50 ms, a held permit → `Err(Busy)`; after dropping it → `Ok`), `default_permits_are_between_1_and_4`; API (SQLite) `json_reports_are_no_store` (each of the nine JSON paths → header `no-store`), `logo_is_no_store`, `png_and_pdf_answer_503_when_busy` (limiter (1, 0 ms), a held permit: `sankey.png` and `package/pdf` → 503, `server_busy`, `Retry-After: 5`; `sankey.svg` → 200), `busy_error_maps_to_503` in `error.rs`.
- [ ] **Step 2:** `cargo test -p gridflow-api` → the new tests fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test --workspace` (PG URL set) → pass.
- [ ] **Step 5:** Commit `feat(api): no-store report answers and a render concurrency limit`.

---

### Task 3: Sankey: group small categories into "Otros" (D7)

**Files:**
- Modify: `crates/core/src/sankey/{model,mod,fixtures}.rs`, `crates/core/src/sankey/layout.rs` (tests' model literals), `crates/api/src/reports/i18n.rs` (labels), `crates/api/src/reports/mod.rs` (`node_label`), `crates/api/src/routes/reports.rs` (`SankeyModelDto.groups`)
- Test: unit tests in `model.rs`; `crates/api/tests/reports_sankey.rs`

**Interfaces:**
- Consumes: `IncomeStatement` (Phase 3 T11), `from_statement` (Phase 3 T12).
- Produces:
  - New `SankeyNodeId` variants `OtherRevenueCategories`, `OtherCostCategories`, `OtherOpexCategories`, keys `"revenue_category:others"`, `"cost_category:others"`, `"opex_category:others"` (round-trip through `key`/`from_key`; kind and column of their section).
  - `pub struct GroupingOptions { pub min_share_bp: u32, pub max_per_section: usize, pub min_members: usize }`, `Default` = `{ 300, 8, 2 }`.
  - `pub struct SankeyGroup { pub node: usize, pub members: Vec<(SankeyNodeId, i64)> }`; `SankeyModel` gains `pub groups: Vec<SankeyGroup>` (members by descending value).
  - `pub fn from_statement_grouped(s: &IncomeStatement, options: &GroupingOptions) -> Result<SankeyModel, CoreError>`; `from_statement(s)` = `from_statement_grouped(s, &GroupingOptions::default())`. Rule, per section with category children (revenue, cost of sales, operating expenses): a category line is a candidate when `amount × 10 000 < min_share_bp × revenue_total` (revenue_total ≤ 0 → the section total); if the remaining nodes still exceed `max_per_section`, the smallest are added until `max_per_section − 1` remain; candidates are folded only if there are at least `min_members`. Fixed lines (Shrinkage, Depreciation) never fold and do not count toward `max_per_section`. Links and values stay consistent (`validate()` passes).
  - Labels: `Label::OtherCategories` → es `"Otros ({n})"`, en `"Others ({n})"` with the member count.
  - `SankeyModelDto` gains `groups: Vec<SankeyGroupDto { node: usize, members: Vec<SankeyGroupMemberDto { id: String, label: String, value: i64 }> }>` (an added field; existing clients unaffected).

- [ ] **Step 1: Write the failing tests:** `small_categories_fold_into_others` (revenue 100 000; opex categories 40 000, 20 000, 2 000, 1 000, 500 → nodes 40 000, 20 000, Otros 3 500 with 3 members); `a_single_small_category_stays_itself`; `at_most_eight_nodes_per_section` (15 opex categories of 5 000 each, revenue 1 000 000 → 7 + Otros, Depreciation still separate); `fixed_lines_never_fold`; `grouped_model_validates_and_keeps_totals` (each section's node values sum to the section total); `other_keys_round_trip`; `zero_revenue_uses_the_section_total`; API `sankey_json_lists_group_members` (an income statement with 12 small expense categories → one `opex_category:others` node, `groups[0].members` holds the 12 names in es and en).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass (re-bless `tests/golden/sankey_reference.svg` only if the reference model changes, and say so in the PR).
- [ ] **Step 5:** Commit `feat(core): group small sankey categories into others`.

---

### Task 4: Sankey: outer margin and non-overlapping labels in core (I3)

**Files:**
- Modify: `crates/core/src/sankey/{layout,mod,fixtures}.rs`, `crates/api/src/reports/svg.rs`, `crates/api/tests/golden/sankey_reference.svg` (re-blessed)
- Test: unit tests in `layout.rs`, `svg.rs`

**Interfaces:**
- Consumes: `layout`, `SankeyGeometry` (Phase 3 T13), Task 3.
- Produces:
  - `LayoutOptions` gains `pub margin: i64` (all four sides), `pub label_height: i64` (the two-line label block), `pub label_gap: i64` (node to label); `Default` = margin 1 600, label height 2 800, label gap 600 (the old `LABEL_GAP`). Nodes and bands are laid out inside the canvas minus the margin; width, height, node width and gap keep their meaning. Options with `margin < 0`, `label_height <= 0`, or a margin that leaves no room are `InvalidAmount`.
  - `pub enum LabelAnchor { Start, End }`; `pub struct LabelBox { pub node: usize, pub x: i64, pub y: i64, pub anchor: LabelAnchor, pub visible: bool }` (`y` is the centre of the label block). `SankeyGeometry` gains `pub labels: Vec<LabelBox>` (one per node, in node order).
  - Placement, per column: the side is `End` (left of the node) in the last column and `Start` (right) elsewhere; `x` is the node edge ∓ `label_gap`. Labels are sorted by node centre and pushed down so that consecutive centres are ≥ `label_height` apart, then pulled up from the bottom so every block lies inside `[0, height]`. A label whose final centre is more than `label_height / 2` outside its node's `[y, y + h]` is `visible: false`.
  - `svg.rs` draws only visible labels, at `LabelBox` (name baseline `y − 100`, amount baseline `y + 1 200`, as before relative to the centre).
- Existing tests that build `LayoutOptions` literally add `margin: 0` and the label fields so their expected numbers do not change.

- [ ] **Step 1: Write the failing tests:** `margin_insets_nodes` (default options: the first column's top node starts at y ≥ 1 600 and x = 1 600); `visible_labels_never_overlap` (for the Task 3 crowded model and the Phase 3 reference model: any two visible labels in the same column are ≥ `label_height` apart); `labels_stay_inside_the_canvas`; `a_tiny_node_between_big_ones_hides_its_label`; `label_sides_follow_the_column`; `same_input_same_labels`; svg `hidden_labels_are_not_drawn`; svg `svg_matches_golden` (re-blessed with `GRIDFLOW_BLESS=1`, the diff reviewed in the PR).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass.
- [ ] **Step 5:** Commit `feat(core): sankey margin and label placement shared by every renderer`.

---

### Task 5: `/docs` works offline (D8)

**Files:**
- Modify: workspace `Cargo.toml` (`utoipa-swagger-ui = { version = "10.0.2", default-features = false, features = ["axum", "vendored"] }`, drop `utoipa-scalar`), `crates/api/Cargo.toml`, `crates/api/src/openapi.rs`, `crates/api/tests/health.rs`, `README.md`, `README.es.md` (third-party notices: Swagger UI, Apache-2.0)
- Test: `crates/api/tests/health.rs`

**Interfaces:**
- Produces: `docs_router(document)` serves `SwaggerUi::new("/docs").url(OPENAPI_PATH, document).config(Config::new([OPENAPI_PATH]).validator_url("none"))`; the hand-written `OPENAPI_PATH` route is removed (Swagger UI serves it). `GET /docs` redirects to `/docs/`.

- [ ] **Step 1: Write the failing tests:** `docs_page_needs_no_internet` (GET `/docs/` → 200 HTML; no `http://` or `https://` in any `src`/`href`; each referenced script and stylesheet → 200); `swagger_validator_is_off` (the initializer script contains `"validatorUrl":"none"`); the existing `openapi.json` test still passes.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass; build once with the network off (`CARGO_NET_OFFLINE=true cargo build -p gridflow-api` after a fetch) and note it in the PR.
- [ ] **Step 5:** Commit `feat(api): serve /docs with bundled swagger ui`.

---

### Task 6: VAT rate presets setting (§7.3)

**Files:**
- Create: `crates/store-sqlite/migrations/0011_vat_rates.sql`, `crates/store-postgres/migrations/0011_vat_rates.sql`
- Modify: `crates/store/src/{model,lib,contract}.rs`, both stores (+ `.sqlx`), `crates/api/src/routes/settings.rs`
- Test: contract; `crates/api/tests/report_settings.rs`

**Interfaces:**
- Produces:
  - Migration: `ALTER TABLE settings ADD COLUMN vat_rates_bp TEXT NOT NULL DEFAULT '1600,800,0';` (comma list, parsed in Rust; same text in both engines).
  - `BusinessSettings.vat_rates_bp: Vec<u32>`; `Store::update_settings` takes `vat_rates_bp: Option<Vec<u32>>`.
  - `SettingsDto.vat_rates_bp: Vec<u32>` (the first is the default for new lines); `UpdateSettingsRequest.vat_rates_bp: Option<Vec<u32>>`: 1 to 8 distinct values, each 0..=10 000, else `422` (`"vat_rates_bp must hold 1 to 8 distinct rates between 0 and 10000"`). "Exempt" is not a rate; the app always offers it.

- [ ] **Step 1: Write the failing tests:** contract `settings_vat_rates_round_trip`, schema version 11; API `default_vat_rates_are_16_8_0`; `owner_sets_vat_rates` (`[800, 1600]` → GET returns `[800, 1600]`); `vat_rates_validation_422` (empty, 9 values, a duplicate, 10 001); `bookkeeper_cannot_change_vat_rates_403`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass; `bash scripts/sqlx-check.sh`.
- [ ] **Step 5:** Commit `feat(api): vat rate presets in the settings`.

---

### Task 7: Wire types in both directions (D2)

**Files:**
- Modify: `crates/api/src/dto.rs`, `crates/api/src/routes/*.rs` (request, response and query types), `crates/api/src/ops/{mod,purchase,sale,returns,discount,expense,adjustment,asset,settlement,money,opening,cancel,warning}.rs`, `crates/api/src/reports/{query,i18n}.rs`
- Test: `crates/api/tests/wire_round_trip.rs`

**Interfaces:**
- Produces:
  - Every request body and query type (`SetupRequest`, `LoginRequest`, `CreateUserRequest`, `UpdateUserRequest`, `SetPasswordRequest`, `UpdateSettingsRequest`, `TaxRegimeDto`, `UpdateBusinessProfileRequest`, `Create/Update{Category,Contact,MoneyAccount,Product}Request`, `PurchaseRequest`, `SaleRequest`, `CustomerReturnRequest`, `SupplierReturnRequest`, `DiscountRequest`, `ExpenseRequest`, `AdjustmentRequest`, `AssetPurchaseRequest`, `DisposalRequest`, `SettlementRequest`, `TransferRequest`, `OwnerMovementRequest`, `OpeningRequest`, `CancelRequest`, `ClosePeriodRequest`, their nested line types and `PaymentTerms`, `ReportQuery`, `OperationsQuery`, `OpenItemsQuery`, `SerialsQuery`, `SuggestedRateQuery`) also derives `Serialize` (+ `Clone`, `Debug` where missing). Optional fields use `skip_serializing_if = "Option::is_none"`, so "absent" stays absent and a PATCH `Some(None)` serialises as `null`.
  - Every response type (`HealthResponse`, `SetupResponse`, `LoginResponse`, `MeResponse`, `SessionsResponse`, `UserDto`, `UsersResponse`, …, `PostedOperationResponse`, `Warning`, `OperationDetailDto`, `OperationsResponse`, every report type of `routes/reports.rs`) also derives `Deserialize` (no `deny_unknown_fields` on responses). `&'static str` fields become `String`; the JSON does not change.
  - Name clashes stay as they are (`routes::money_accounts::MoneyAccountDto` vs `routes::reports::MoneyAccountDto`, `routes::operations::MoneyMovementDto` vs `routes::reports::MoneyMovementDto`); the client imports them by path.

- [ ] **Step 1: Write the failing tests** (SQLite): `serialized_requests_are_accepted` (a `SaleRequest`, `PurchaseRequest`, `SettlementRequest` and `UpdateSettingsRequest` built as Rust values, serialised and posted → 201/200); `settings_patch_null_clears_and_absent_keeps` (`serial_threshold: Some(None)` → cleared; `None` → kept); `responses_deserialize_into_their_types` (GET health, me, settings, business profile, products, operations, open items, and the nine JSON reports, plus a posted sale: each body deserialises into its type and re-serialises to an equal `serde_json::Value`).
- [ ] **Step 2:** fail (does not compile). **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass; the OpenAPI document is byte-identical to `develop`'s (diff `GET /api/v1/openapi.json` before and after; note it in the PR).
- [ ] **Step 5:** Commit `refactor(api): wire types serialize and deserialize both ways`.

---

## Part B — The client crate (D2)

### Task 8: Client core: errors, URL rule, version check, auth

**Files:**
- Create: `crates/client/Cargo.toml`, `crates/client/src/{lib,error,url,version,auth}.rs`, `crates/client/tests/common/mod.rs`, `crates/client/tests/auth.rs`
- Modify: workspace `Cargo.toml` (member), `reqwest` features in the client (`json`, `query`, `rustls-no-provider`)

**Interfaces:**
- Consumes: Task 7 types; `gridflow_api::{build_router, serve, AppState}` (dev, for tests).
- Produces:
  - `pub fn parse_server_url(text: &str) -> Result<Url, ClientError>`: trims; no scheme → `https://`; `https` any host; `http` only for `localhost`, `127.0.0.1`, `::1` (else `InsecureUrl`); other schemes, a query or a fragment → `InvalidUrl`; the path is normalised to `/`.
  - `#[derive(Clone)] pub struct ApiClient` (a `reqwest::Client` with connect timeout 5 s and request timeout 30 s, the base URL, and the token in an `Arc<RwLock<Option<String>>>`); `ApiClient::new(base: Url) -> Result<ApiClient, ClientError>` (installs the ring rustls provider as `fx/banxico.rs` does); `set_token(&self, token: Option<String>)`; `token(&self) -> Option<String>`.
  - `pub enum ClientError { Api { status: u16, code: String, message: String }, Unauthenticated, Busy { retry_after: Option<u64> }, Timeout, Network(String), InsecureUrl, InvalidUrl(String), Decode(String) }` with `code(&self) -> &str` (`"unauthenticated"`, `"server_busy"`, `"timeout"`, `"network"`, …). A `401` is `Unauthenticated`, except on `POST /auth/login`, where it stays `Api { code: "invalid_credentials" }`; a non-JSON or non-GridFlow body is `Decode`.
  - `pub const MIN_SCHEMA_VERSION: i64 = 11;` `pub enum Compatibility { Compatible, UpdateServer { server: String, app: String }, UpdateApp { server: String, app: String } }`; `pub fn check_compatibility(app_version: &str, health: &HealthResponse) -> Compatibility` (agent decision 6: `0.x` → same minor; `≥ 1` → same major and server minor ≥ app minor; schema below the minimum → `UpdateServer`).
  - `auth.rs`: `health() -> HealthResponse`, `setup(&SetupRequest) -> SetupResponse`, `login(username, password) -> LoginResponse` (stores the token), `logout()` (clears it even when the server answers 401), `me() -> MeResponse`, `sessions() -> SessionsResponse`, `revoke_session(id: Uuid)`.
  - `tests/common::spawn_api() -> TestServer { url: Url, _dir: TempDir }` (SQLite file in a temp dir, `127.0.0.1:0`).

- [ ] **Step 1: Write the failing tests:** unit `server_url_rules` (`"gridflow.example.com"` → `https://gridflow.example.com/`; `"http://example.com"` → `InsecureUrl`; `"http://localhost:8080"`, `"http://127.0.0.1"`, `"http://[::1]:9"` → ok; `"ftp://x"` → `InvalidUrl`); `compatibility_rules` (app 0.3.0 vs server 0.3.4 → Compatible; 0.2.9 → UpdateServer; 0.4.0 → UpdateApp; schema 10 → UpdateServer; app 1.2.0 vs 1.5.0 → Compatible; vs 1.1.0 → UpdateServer; vs 2.0.0 → UpdateApp); integration `health_reports_this_workspace_version_as_compatible`; `setup_login_me_logout`; `wrong_password_is_invalid_credentials` (login's 401 → `Api { status: 401, code: "invalid_credentials" }`; every other 401 → `Unauthenticated`); `revoked_token_is_unauthenticated`; `unreachable_server_fails_fast` (a closed port → `Network` in under 6 s); `a_web_page_is_not_gridflow` (an axum stub answering HTML on `/api/v1/health` → `Decode`).
- [ ] **Step 2:** `cargo test -p gridflow-client` → fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(client): typed api client core, url rule and version check`.

---

### Task 9: Client: catalogs, operations, settings and users

**Files:**
- Create: `crates/client/src/{catalog,admin,ops}.rs`, `crates/client/tests/endpoints.rs`

**Interfaces:**
- Consumes: Task 8.
- Produces (`impl ApiClient`, one method per route, the API's own request and response types):
  - `catalog.rs`: `categories()`, `create_category(&CreateCategoryRequest)`, `update_category(Uuid, &UpdateCategoryRequest)`; the same three for contacts and money accounts; `products()`, `create_product`, `update_product`, `serials(Uuid, &SerialsQuery) -> SerialsResponse`.
  - `admin.rs`: `settings() -> SettingsDto`, `update_settings(&UpdateSettingsRequest) -> SettingsDto`, `business_profile() -> BusinessProfileDto`, `update_business_profile(&UpdateBusinessProfileRequest)`, `logo() -> Option<LogoFile { media_type: String, bytes: Vec<u8> }>` (404 → `None`), `put_logo(media_type: &str, bytes: Vec<u8>)`, `delete_logo()`, `users()`, `create_user`, `update_user(Uuid, &UpdateUserRequest)`, `set_password(Uuid, &SetPasswordRequest)`, `close_period(&ClosePeriodRequest) -> ClosePeriodResponse`.
  - `ops.rs` (each posting returns `PostedOperationResponse`): `purchase`, `sale`, `customer_return`, `supplier_return`, `sale_discount`, `purchase_discount`, `expense`, `inventory_adjustment`, `fixed_asset(&AssetPurchaseRequest)`, `collection(&SettlementRequest)`, `payment`, `transfer`, `owner_contribution`, `owner_withdrawal`, `opening`, `cancel_operation(Uuid, &CancelRequest)`; plus `fixed_assets() -> FixedAssetsResponse`, `dispose_fixed_asset(Uuid, &DisposalRequest) -> DisposalResponse`, `operations(&OperationsQuery) -> OperationsResponse`, `operation(Uuid) -> OperationResponse`, `open_items(&OpenItemsQuery) -> OpenItemsResponse`, `suggested_rate(&SuggestedRateQuery) -> SuggestedRateResponse`.

- [ ] **Step 1: Write the failing tests** (one shared server per test, SQLite): `catalog_round_trip` (create and update one of each; list shows them); `credit_sale_then_collection` (product, purchase, credit sale, `open_items(receivable, open)` has it, collection clears it); `cancel_and_list_operations_pages` (`limit` 2 over 5 operations walks `next_cursor` to the end); `settings_and_logo` (PATCH `vat_rates_bp`; PNG logo put, get, delete → `None`); `users_and_password_reset` (create a bookkeeper, reset their password, old token → `Unauthenticated`); `conflict_codes_reach_the_caller` (sale without stock → `Api { status: 409, code: "insufficient_stock" }`).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(client): catalog, operation, settings and user endpoints`.

---

### Task 10: Client: reports and downloads

**Files:**
- Create: `crates/client/src/reports.rs`, `crates/client/tests/reports.rs`

**Interfaces:**
- Consumes: Task 8; report types of `routes/reports.rs`; `ReportQuery`.
- Produces:
  - `tests/common::spawn_api_with(limiter: RenderLimiter) -> TestServer` (Task 8's helper with a chosen limiter).
  - JSON: `income_statement(&ReportQuery) -> IncomeStatementReport`, `expenses_report -> ExpensesReport`, `sales_report -> SalesReport`, `vat_report -> VatReport`, `inventory_report -> InventoryReport`, `receivables_report` / `payables_report -> OpenItemsReport`, `money_accounts_report -> MoneyAccountsReport`, `fixed_assets_report -> FixedAssetsReport`.
  - `pub enum ReportFile { IncomeStatement, Expenses, Sales, Inventory, Vat, Receivables, Payables, MoneyAccounts, FixedAssets, Package }` with `pdf_path(self) -> &'static str`.
  - `pub struct Download { pub file_name: String, pub media_type: String, pub bytes: Vec<u8> }`; `download_pdf(ReportFile, &ReportQuery) -> Download` and `sankey_png(&ReportQuery, scale: u32) -> Download` (timeout 120 s; `file_name` from `Content-Disposition`, else `"<report>.pdf"`/`"sankey.png"`); `503` → `Busy { retry_after }`.

- [ ] **Step 1: Write the failing tests:** `every_json_report_decodes` (a month with a sale, an expense and a receivable; the nine calls succeed; revenue equals the sale subtotal); `pdf_download_has_name_and_magic` (es → `estado-de-resultados-YYYY-MM.pdf`, bytes start with `%PDF`); `png_download` (PNG signature); `busy_maps_to_retry_after` (server built with a held `RenderLimiter` → `Busy { retry_after: Some(5) }`).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(client): report json and file downloads`.

---

## Part C — Desktop foundations

### Task 11: Amount text in core (D6)

**Files:**
- Create: `crates/core/src/amount_text.rs`
- Modify: `crates/core/src/lib.rs`

**Interfaces:**
- Produces:
  - `pub enum Sign { Positive, NonNegative, Any }`.
  - `pub enum AmountError { Empty, InvalidFormat, TooManyDecimals { max: u32 }, Negative, Zero, TooLarge }` (`Display` in English; the app shows its own text per variant).
  - `pub fn parse_amount(text: &str, currency: Currency, sign: Sign) -> Result<i64, AmountError>`: trims; optional `-` then optional `$`; digits with optional `,` thousands groups (exactly three digits per group after the first); optional `.` and at most `currency.minor_units()` decimals; integer arithmetic only (`checked_*`).
  - `pub fn format_amount(minor: i64, currency: Currency) -> String` (`-1,234.56`; JPY `1,235`; no currency sign).
  - `pub fn parse_percent_bp(text: &str) -> Result<u32, AmountError>` (`"16"` → 1600, `"16.5"` → 1650, at most 2 decimals, ≤ 100) and `pub fn format_percent_bp(bp: u32) -> String` (`1600` → `"16"`, `1650` → `"16.5"`).

- [ ] **Step 1: Write the failing tests:** `parses_what_people_type` (MXN: `" 1234 "` → 123 400; `"$1,234.5"` → 123 450; `"0.05"` → 5; `"1,234,567.89"` → 123 456 789; JPY `"1,235"` → 1 235); `refuses_ambiguous_text` (`"1.234,56"`, `"1,23"`, `"12,34.5"`, `"1..2"`, `"abc"`, `"1 234"` → `InvalidFormat`; `""` → `Empty`; MXN `"1.234"` → `TooManyDecimals { max: 2 }`; JPY `"1.5"` → `TooManyDecimals { max: 0 }`); `sign_rules` (`"-5"` with `Positive` → `Negative`; `"0"` with `Positive` → `Zero`; `"-5"` with `Any` → −500); `huge_amounts_are_refused` (20 digits → `TooLarge`); `format_round_trips` (for a list of values, `parse_amount(format_amount(v))` = v); `percents`.
- [ ] **Step 2:** `cargo test -p gridflow-core` → fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(core): parse and format typed amounts and percents`.

---

### Task 12: Desktop crate skeleton, renderer, fonts, About, translations and Linux CI (D1, D4)

**Files:**
- Create: `crates/desktop/{Cargo.toml,build.rs}`, `crates/desktop/src/{main,lib}.rs`, `crates/desktop/ui/{app,theme,messages}.slint`, `crates/desktop/ui/screens/about.slint`, `crates/desktop/lang/es/LC_MESSAGES/gridflow-desktop.po`, `crates/desktop/tests/{ui.rs,ui/common.rs,ui/about.rs}`, `crates/desktop/tests/i18n.rs`, `scripts/linux-deps.sh`, `docker/ci.Dockerfile`
- Modify: workspace `Cargo.toml` (member), `.github/workflows/ci.yml` (`lint` and `test-linux` run `bash scripts/linux-deps.sh` first), `docker-compose.ci.yml` (`build: docker/ci.Dockerfile` instead of `image:`), `README.md`, `README.es.md` (Slint licence and credit)

**Interfaces:**
- Produces:
  - Package `gridflow-desktop`, binary `gridflow`; `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`.
  - `build.rs`: `slint_build::compile_with_config("ui/app.slint", CompilerConfiguration::new().with_bundled_translations("lang"))`.
  - `ui/theme.slint`: `import "../../../assets/fonts/Inter-Regular.ttf"` (and the other three weights); `export global Theme` with the fixed colours, spacing and `brand-primary/secondary/accent` (in-out, set from the business profile).
  - `ui/messages.slint`: `export global Messages { pure public function error-text(code: string, fallback: string) -> string; pure public function warning-text(code: string, fallback: string) -> string; }` (starts with the codes `network`, `timeout`, `server_busy`, `unauthenticated`, `forbidden`; later tasks add theirs).
  - `ui/screens/about.slint`: `AboutWindow` with the app name, version, the data and preferences folders, the licences line, and `AboutSlint {}` (§11).
  - `pub fn renderer_choice(software_pref: bool, env: Option<&str>) -> RendererChoice` (`enum RendererChoice { FemtoVgThenSoftware, Software }`; env `GRIDFLOW_RENDERER=software` or the pref → `Software`) and `pub fn select_backend(choice: RendererChoice) -> Result<(), slint::PlatformError>` (`BackendSelector::new().backend_name("winit")` with renderer `femtovg`; on error, `software`).
  - `pub fn set_language(code: &str)` → `slint::select_bundled_translation` (`"es"` or `""` for English).
  - `tests/ui/common.rs`: `init()` (`i_slint_backend_testing::init_integration_test_with_system_time()` once per thread), `run_until(cond: impl Fn() -> bool, timeout: Duration)` (a 10 ms `slint::Timer` polls `cond` and calls `slint::quit_event_loop`; panics on timeout), `button(app, label) -> ElementHandle`, `click(app, label)`, `type_into(app, label, text)`, `text_of(app, label) -> String`.
  - `scripts/linux-deps.sh`: `apt-get install -y --no-install-recommends` of the packages the build needs. Start from Slint's documented list (`pkg-config libfontconfig1-dev libxkbcommon-dev`); build `gridflow-desktop` in a clean `rust:1.100.1-bookworm` container and keep exactly what the build asks for, one comment per package.

- [ ] **Step 1: Write the failing tests:** `tests/ui/about.rs::about_shows_made_with_slint` (testing backend: `AboutWindow` has an element of type `AboutSlint` and the version text equals `env!("CARGO_PKG_VERSION")`); `renderer_choice_rules`; `tests/i18n.rs::po_translates_every_tr_string` (scan `ui/**/*.slint` for `@tr("…")` msgids, including `{}` placeholders and escaped quotes; every msgid has a non-empty `msgstr` in the es `.po` with the same placeholders); `tests/i18n.rs::spanish_is_selected_at_runtime` (testing backend: after `set_language("es")`, `Messages.error-text("network", "")` is the Spanish text; after `set_language("en")`, the English one).
- [ ] **Step 2:** `cargo test -p gridflow-desktop` → fail. **Step 3:** implement.
- [ ] **Step 4:** `cargo test -p gridflow-desktop` → pass; `bash scripts/ci.sh lint` → pass; Docker CI → exit 0.
- [ ] **Step 5: Measure the CI impact.** Record in the PR: the cold and warm `cargo build -p gridflow-desktop` times, the `test-linux` and `lint` job times before (last `develop` run) and after, and the Docker CI warm time. If warm `test-linux` exceeds 12 minutes, stop and report to the owner before merging.
- [ ] **Step 6:** Commit `feat(desktop): slint app skeleton, about window and linux ci packages`.

---

### Task 13: Paths, single instance and preferences

**Files:**
- Create: `crates/desktop/src/{paths,prefs}.rs`
- Modify: `crates/desktop/Cargo.toml` (`directories = "6.0"`)
- Test: unit tests in both files

**Interfaces:**
- Produces:
  - `pub struct AppPaths { pub config_dir: PathBuf, pub data_dir: PathBuf }`; `AppPaths::from_os() -> Result<AppPaths, PathsError>` (`GRIDFLOW_DATA_DIR` if set, used for both; else `ProjectDirs::from("", "", "GridFlow")`); `AppPaths::at(dir: &Path) -> AppPaths` (tests); `default_database(&self) -> PathBuf` (`<data_dir>/gridflow.db`); `ensure(&self) -> Result<(), PathsError>` (creates both dirs; a non-writable one → `PathsError::NotWritable(PathBuf)`).
  - `pub struct InstanceLock(File)`; `AppPaths::lock(&self) -> Result<InstanceLock, PathsError>` (`std::fs::File::try_lock` on `<data_dir>/gridflow.lock`; held → `PathsError::AlreadyRunning`).
  - `#[derive(Serialize, Deserialize)] pub struct Prefs { pub version: u32, pub mode: Option<Mode>, pub language: Option<String>, pub software_renderer: bool, pub last_username: Option<String> }`; `#[serde(tag = "type", rename_all = "snake_case")] pub enum Mode { Local { database: PathBuf }, Remote { url: String } }`; `Mode::secret_key(&self) -> String` (`"session:local:<canonical path>"` / `"session:remote:<origin>"`).
  - `Prefs::load(paths: &AppPaths) -> Prefs` (missing → default; unreadable or invalid JSON → the file is renamed `prefs.json.bad` and defaults are returned); `Prefs::save(&self, paths: &AppPaths) -> Result<(), PathsError>` (write `prefs.json.tmp`, then rename). No secrets in `Prefs`.
  - `pub fn os_locale() -> Option<String>` (the first set of `LC_ALL`, `LC_MESSAGES`, `LANG`; usually `None` on Windows) and `pub fn initial_language(os_locale: Option<&str>) -> &'static str` (`es*` → `"es"`; another value → `"en"`; `None` → `"es"`; agent decision 10).

- [ ] **Step 1: Write the failing tests:** `prefs_round_trip`; `corrupt_prefs_are_set_aside` (`"{not json"` → defaults, `prefs.json.bad` exists); `a_second_lock_fails` (`AlreadyRunning` while the first is held; succeeds after drop); `data_dir_with_spaces_and_accents` (`AppPaths::at(tmp.join("José Pérez/datos"))` → ensure, lock, save and load work); `read_only_dir_is_reported` (Unix only, `#[cfg(unix)]`: mode 0o500 → `NotWritable`); `secret_keys_differ_by_mode`; `initial_language_rules`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): app paths, single instance lock and preferences`.

---

### Task 14: Embedded API for local mode

**Files:**
- Create: `crates/desktop/src/embedded.rs`, `crates/desktop/tests/controllers.rs`, `crates/desktop/tests/controllers/embedded.rs`
- Modify: `crates/store-sqlite/src/lib.rs` (`open_file`), `crates/api/src/config.rs` (`open_sqlite_file`)

**Interfaces:**
- Consumes: `gridflow_api::{AppState, serve, RenderLimiter}`, `SystemClock`, `BanxicoFix`; Task 13 paths.
- Produces:
  - `SqliteStore::open_file(path: &Path) -> Result<SqliteStore, StoreError>`: `SqliteConnectOptions::new().filename(path).create_if_missing(true)` with the same pragmas, pre-migration backup and migrations as `connect` (no URL text, so spaces and accents in the path are safe). `gridflow_api::open_sqlite_file(path) -> Result<Arc<dyn Store>, StoreError>`.
  - `pub struct EmbeddedApi { addr: SocketAddr, shutdown: Option<oneshot::Sender<()>>, task: JoinHandle<io::Result<()>> }`; `pub struct BanxicoConfig { pub token: String, pub url: String }` (`url` defaults to `gridflow_api::fx::DEFAULT_BANXICO_URL`); `EmbeddedApi::start(database: &Path, banxico: Option<BanxicoConfig>) -> Result<EmbeddedApi, EmbedError>` binds `127.0.0.1:0` (never another address), builds `AppState` with `SystemClock` and `RenderLimiter::default()`; `base_url(&self) -> Url`; `stop(self) -> Result<(), EmbedError>` (graceful, waits at most 5 s).
  - `pub enum EmbedError { Database(String), DatabaseTooNew, Bind(String), Stopped(String) }`; a migration-history mismatch from a newer GridFlow maps to `DatabaseTooNew`.

- [ ] **Step 1: Write the failing tests:** `embedded_api_answers_health_on_loopback` (`base_url` host is `127.0.0.1`; `ApiClient::health` → `initialized: false`); `database_path_with_spaces_and_accents`; `stop_releases_the_port_and_file` (after `stop`, the port refuses connections and the DB file can be renamed); `newer_database_is_refused` (a DB with an extra row in `_sqlx_migrations`, version 99 → `DatabaseTooNew`, the file is unchanged byte for byte); `two_starts_on_two_files_get_two_ports`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test -p gridflow-desktop -p gridflow-store-sqlite` → pass.
- [ ] **Step 5:** Commit `feat(desktop): embedded api for local mode`.

---

### Task 15: Secret store with the D3-B fallback

**Files:**
- Create: `crates/desktop/src/secrets.rs`
- Modify: `crates/desktop/Cargo.toml` (`keyring = "4.2"`, default features)
- Test: unit tests in `secrets.rs`

**Interfaces:**
- Produces:
  - `pub trait SecretStore: Send + Sync { fn get(&self, key: &str) -> Result<Option<String>, SecretError>; fn set(&self, key: &str, value: &str) -> Result<(), SecretError>; fn delete(&self, key: &str) -> Result<(), SecretError>; fn persistent(&self) -> bool; }`.
  - `KeyringStore` (service `"GridFlow"`, account = key; check the 4.2 API in `/open-source-cooperative/keyring-rs/v4.2.0`); `MemoryStore` (a `Mutex<HashMap>`; `persistent() == false`); `pub fn open_secret_store() -> Box<dyn SecretStore>`: probes the keyring once (set, get and delete of `"probe"`); on any failure it returns a `MemoryStore` and logs one warning (D3-B: nothing is written to disk).
  - Keys: `Mode::secret_key()` for sessions; `"banxico-token"` for the Banxico token (agent decision 8).

- [ ] **Step 1: Write the failing tests:** `memory_store_round_trip_and_delete`; `fallback_when_the_keyring_fails` (an injected failing backend → `persistent() == false`, values survive in memory); `missing_key_is_none`; `keyring_round_trip` marked `#[ignore]` (runs by hand on Windows, macOS and a Linux desktop; the PR states where it was run).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): os secret store with in-memory fallback`.

---

### Task 16: Startup flow: mode, version check, setup, login, logout (D5)

**Files:**
- Create: `crates/desktop/src/{bridge,controller/mod,controller/startup}.rs`, `crates/desktop/ui/screens/{mode,setup,login,incompatible}.slint`, `crates/desktop/tests/controllers/startup.rs`, `crates/desktop/tests/ui/startup.rs`
- Modify: `crates/desktop/src/main.rs`, `ui/app.slint`, `ui/messages.slint`, the es `.po`

**Interfaces:**
- Consumes: Tasks 8, 13, 14, 15.
- Produces:
  - `bridge.rs`: `pub struct Bridge { rt: tokio::runtime::Runtime }` (multi-thread, 2 workers); `pub fn spawn_ui<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static, done: impl FnOnce(T) + Send + 'static)` (runs `work` on Tokio and `done` through `slint::invoke_from_event_loop`).
  - `pub enum Backend { Local(EmbeddedApi), Remote }`; `pub struct Session { pub client: ApiClient, pub user: UserDto, pub settings: SettingsDto, pub profile: BusinessProfileDto }`.
  - `pub enum StartupState { ChooseMode, Unreachable { message_code: String }, Incompatible(Compatibility), Setup, Login { notice: Option<LoginNotice> }, Ready(Session) }`; `pub enum LoginNotice { NoSecureStore, SessionEnded, PasswordChanged }`.
  - `pub async fn connect(mode: &Mode, secrets: &dyn SecretStore, banxico: Option<BanxicoConfig>) -> (Option<Backend>, ApiClient, StartupState)`: starts the embedded API or parses the remote URL; calls `health`; checks compatibility (local mode is always the same version); `initialized: false` → `Setup`; a stored token that `me()` accepts → `Ready`; else `Login`.
  - `pub async fn setup(client: &ApiClient, form: &SetupForm) -> Result<Session, FormErrors>`, `pub async fn login(client, secrets, mode, username, password) -> Result<Session, ClientError>` (stores the token when `persistent()`), `pub async fn logout(session, secrets, mode)`.
  - `SetupForm { business_name, base_currency, locale, username, display_name, password, password_again }` (strings from the UI); `FormErrors(BTreeMap<&'static str, String>)` keyed by field name with an error code the UI translates.
  - Screens: mode picker (local: default DB or "abrir otra base"; remote: URL), setup, login (shows `LoginNotice`), incompatible ("actualiza la app" / "actualiza el servidor", with both versions). The chosen mode is saved to `Prefs` only after the first successful health check.

- [ ] **Step 1: Write the failing tests:** controllers `first_local_start_needs_setup`; `setup_then_login_then_ready`; `remembered_token_skips_login` (`MemoryStore` holds a valid token → `Ready`); `revoked_token_goes_to_login_with_session_ended`; `incompatible_remote_server` (an axum stub whose `/api/v1/health` reports `9.0.0` → `Incompatible(UpdateApp)`); `unreachable_remote_server` (→ `Unreachable { "network" }` within 6 s); `setup_form_errors` (password mismatch, short password, empty business name → field codes, no request sent); UI (testing backend, embedded API in a temp dir) `ui/startup.rs::local_first_run_setup_login_logout` (choose local, fill setup, land on the shell with the business name visible, log out → login screen).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): startup flow with mode picker, setup and login`.

---

### Task 17: Shell: navigation by role, runtime language, errors and session end

**Files:**
- Create: `crates/desktop/ui/screens/shell.slint`, `crates/desktop/ui/widgets/{toast,data_table,money_field,date_field}.slint`, `crates/desktop/tests/ui/shell.rs`
- Modify: `crates/desktop/src/controller/mod.rs`, `ui/app.slint`, `ui/messages.slint`, the es `.po`

**Interfaces:**
- Consumes: Task 16 (`Session`, `Bridge`), Task 11 (`parse_amount`).
- Produces:
  - `pub enum Screen { Dashboard, Sales, Purchases, Expenses, Settlements, MoneyAccounts, Products, Contacts, Categories, FixedAssets, Adjustments, Opening, Operations, Reports, Settings, Users }`; `pub fn screens_for(role: Role) -> Vec<Screen>` (viewer: Dashboard, Operations, Reports, and read-only lists; bookkeeper: all but Settings and Users; owner: all).
  - `pub fn can_write(role: Role) -> bool`, `pub fn can_administer(role: Role) -> bool`.
  - `pub fn handle_error(error: &ClientError) -> UiError` (`enum UiError { SessionEnded, Message { code: String, fallback: String } }`); every controller result goes through it; `SessionEnded` deletes the stored token and switches to the login screen with `LoginNotice::SessionEnded`.
  - `MoneyField` widget: a `LineEdit` with `in property <string> currency`, `in property <int> minor-units`, `callback edited(string)`, and an error line; parsing happens in Rust (`parse_amount`), never in Slint.
  - `DateField`: a `LineEdit` (`AAAA-MM-DD`) with Slint's `DatePickerPopup`.
  - Header: business name and logo, brand colour (§8.4), user and role, language switch (es/en, saved to `Prefs`, applied with `set_language`), "Acerca de", "Cerrar sesión".

- [ ] **Step 1: Write the failing tests:** controllers `screens_by_role` (viewer has no Sales; bookkeeper has no Settings; owner has all 16); `unauthenticated_becomes_session_ended` (and the stored token is deleted from the `MemoryStore`); UI `ui/shell.rs::viewer_sees_no_write_actions` (no "Nueva venta"/"New sale" button for a viewer); `ui/shell.rs::switch_language_at_runtime` (nav labels change from English to Spanish and back without restarting; the choice is in `Prefs`); `ui/shell.rs::expired_session_returns_to_login` (revoke the token through another client, trigger a refresh → login screen with the session-ended notice).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): app shell, role navigation and runtime language switch`.

---

### Task 18: Contextual help in Spanish and English (§11, D4)

**Files:**
- Create: `crates/desktop/ui/help.slint`, `crates/desktop/ui/widgets/help_button.slint`, `crates/desktop/src/help.rs`
- Modify: the es `.po`
- Test: `crates/desktop/tests/i18n.rs`

**Interfaces:**
- Produces:
  - `pub enum HelpTopic { Fifo, SpecificIdentification, SerialThreshold, Shrinkage, InventoryAdjustment, GrossProfit, OperatingProfit, NetProfit, Margin, EstimatedIsr, TaxRegime, CashBasisVat, Receivables, Payables, ExchangeDifference, FixRate, FixedAsset, Depreciation, Opening, CancelAndCorrect, PeriodClose, Comparatives, ReadingTheSankey, Roles }` with `ALL` and `key() -> &'static str` (`"fifo"`, …).
  - `help.slint`: `export global Help { pure public function title(key: string) -> string; pure public function body(key: string) -> string; }` (every text `@tr`). Each body answers "¿Qué es esto y cómo afecta mis números?" with a worked example with numbers (§11). The `EstimatedIsr` body says it is an estimate, not the tax owed (§4).
  - `HelpButton { in property <string> topic; }` opens a side panel; each screen places it next to the concept (Tasks 19–28 use these keys).

- [ ] **Step 1: Write the failing tests:** `every_help_topic_has_both_languages` (testing backend: for each `HelpTopic::ALL`, title and body non-empty in en and es, bodies differ between languages, each body contains a digit); `help_keys_are_unique`.
- [ ] **Step 2:** fail. **Step 3:** write the texts. **Step 4:** pass, plus `po_translates_every_tr_string`.
- [ ] **Step 5:** Commit `feat(desktop): contextual help for every accounting concept`.

---

## Part D — Screens

Each screen task: a controller with plain Rust view data and form types, its `.slint` screen using the Task 17 widgets, `HelpButton`s for its concepts, `Messages` texts for its error codes, and controller tests against the embedded API (`tests/controllers/<screen>.rs`). Only Tasks 20 and 25 add UI tests.

### Task 19: Catalogs: products, categories, contacts, money accounts

**Files:**
- Create: `crates/desktop/src/controller/catalogs.rs`, `crates/desktop/ui/screens/catalogs.slint`, `crates/desktop/tests/controllers/catalogs.rs`

**Interfaces:**
- Consumes: Task 9 catalog methods.
- Produces: `ProductForm { sku, name, kind, unit, serial_tracked, revenue_category_id, cost_category_id }` → `to_create(&self) -> Result<CreateProductRequest, FormErrors>` and `to_update(&self, current: &ProductDto) -> Result<UpdateProductRequest, FormErrors>` (only changed fields); `CategoryForm`, `ContactForm`, `MoneyAccountForm` likewise; `ProductRow { id, sku, name, kind_label_key, on_hand, serial_tracked, active }`; `list_serials(client, product_id) -> Vec<SerialRow>`. The serial-threshold suggestion (`serial_suggested` warning) shows with `HelpTopic::SerialThreshold`. Money accounts list shows `balance` and `balance_base`.

- [ ] **Step 1: Write the failing tests:** `create_and_edit_each_catalog`; `duplicate_sku_shows_sku_taken` (case-insensitive, `FormErrors["sku"] = "sku_taken"`); `update_sends_only_changed_fields`; `inactive_items_are_listed_apart`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): catalog screens`.

---

### Task 20: Sales and purchases

**Files:**
- Create: `crates/desktop/src/controller/documents.rs`, `crates/desktop/ui/screens/documents.slint`, `crates/desktop/tests/controllers/documents.rs`, `crates/desktop/tests/ui/sale.rs`

**Interfaces:**
- Consumes: Tasks 9, 11; `SettingsDto.vat_rates_bp` (Task 6).
- Produces:
  - `pub struct DocumentForm { pub kind: DocumentKind, pub date: String, pub contact_id: Option<Uuid>, pub currency: String, pub rate: String, pub memo: String, pub payment: PaymentForm, pub lines: Vec<LineForm> }`, `enum DocumentKind { Sale, Purchase }`, `LineForm { product_id: Option<Uuid>, quantity: String, unit_price: String, tax: TaxChoice, serials: Vec<String> }`, `enum TaxChoice { Rate(u32), Exempt }`, `enum PaymentForm { Credit { due_date: String }, Cash { money_account_id: Option<Uuid>, amount: String } }`.
  - `DocumentForm::to_sale(&self, base: Currency) -> Result<SaleRequest, FormErrors>` / `to_purchase(..) -> Result<PurchaseRequest, FormErrors>` (amounts via `parse_amount` in the document currency; rate via `ExchangeRate::parse`, required only for a foreign currency; errors keyed `"lines[2].unit_price"`); `totals(&self) -> Result<DocumentTotals { subtotal, tax, total }, FormErrors>` for the live preview, computed with `gridflow_core::tax::TaxLine` per line, the same rule as the API.
  - `suggest_rate(client, currency, date) -> Option<String>` (`409 fx_source_disabled` → `None`, the field stays editable, §7.2).
  - After posting, warnings (`negative_balance`, `rate_deviation`, `serial_suggested`) show as toasts with `Messages.warning-text`.
- [ ] **Step 1: Write the failing tests:** controllers `cash_sale_posts_exact_cents` (2 × "1,500.00" at 16 % → subtotal 300 000, tax 48 000, total 348 000, equal to the API's operation totals); `usd_purchase_needs_a_rate`; `serial_product_needs_one_serial_per_unit`; `insufficient_stock_shows_the_api_message` (`insufficient_stock` → line error); `rate_deviation_warning_is_shown`; `exempt_line_has_no_tax`; UI `ui/sale.rs::record_cash_sale_and_see_it_listed` (type 2 × "1,500.00" at 16 %, the preview total reads `3,480.00`, post, the sale appears in the operations list).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): sale and purchase screens`.

---

### Task 21: Expenses, returns and discounts

**Files:**
- Modify: `crates/desktop/src/controller/documents.rs`, `crates/desktop/ui/screens/documents.slint`
- Test: `crates/desktop/tests/controllers/documents.rs`

**Interfaces:**
- Consumes: Task 20 forms.
- Produces: `ExpenseForm` → `ExpenseRequest` (category per line, cash or credit; ISR paid goes to the `IncomeTax` category, with `HelpTopic::EstimatedIsr` explaining the difference); `ReturnForm { source_operation_id, lines: Vec<ReturnLineForm { source_line_id, quantity, serials }> }` → `CustomerReturnRequest` / `SupplierReturnRequest`, prefilled from `OperationDetailDto` of the source (only its product lines, with the quantity still returnable); `DiscountForm` → `DiscountRequest`.
- [ ] **Step 1: Write the failing tests:** `expense_on_credit_creates_a_payable`; `customer_return_prefills_from_the_sale`; `return_dated_before_the_sale_is_refused` (`422` message shown on the date field); `purchase_discount_posts`; `layer_consumed_supplier_return_explains_adjustment` (`409 layer_consumed` → message pointing to inventory adjustments).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): expense, return and discount screens`.

---

### Task 22: Collections, payments, transfers and owner movements

**Files:**
- Create: `crates/desktop/src/controller/settlements.rs`, `crates/desktop/ui/screens/settlements.slint`, `crates/desktop/tests/controllers/settlements.rs`

**Interfaces:**
- Consumes: Task 9 (`open_items`, `collection`, `payment`, `transfer`, `owner_contribution`, `owner_withdrawal`).
- Produces: `SettlementForm { kind: OpenItemKind, date, money_account_id, account_amount, rate, allocations: Vec<AllocationForm { open_item_id, amount }> }` → `SettlementRequest`; `open_item_rows(client, kind) -> Vec<OpenItemRow { id, document_date, contact, currency, outstanding, due_date }>`; "pay in full" fills each allocation with its outstanding; `TransferForm`, `OwnerMovementForm`. `HelpTopic::{Receivables, Payables, ExchangeDifference, CashBasisVat}` beside the form.
- [ ] **Step 1: Write the failing tests:** `collect_two_invoices_partially`; `usd_payment_from_mxn_account_shows_rate_deviation_on_typo`; `payment_before_invoice_date_422_on_date`; `transfer_between_currencies`; `owner_withdrawal_below_zero_warns`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): collections, payments and money movement screens`.

---

### Task 23: Inventory adjustments, fixed assets and the opening

**Files:**
- Create: `crates/desktop/src/controller/assets.rs`, `crates/desktop/ui/screens/assets.slint`, `crates/desktop/tests/controllers/assets.rs`

**Interfaces:**
- Consumes: Task 9 (`inventory_adjustment`, `fixed_asset`, `fixed_assets`, `dispose_fixed_asset`, `opening`).
- Produces: `AdjustmentForm { date, kind: AdjustmentKind (shrinkage | count), direction, lines }` → `AdjustmentRequest` (shrinkage is the "merma" screen, `HelpTopic::Shrinkage`, §7.6); `AssetForm` → `AssetPurchaseRequest` (category picks the suggested annual rate shown as a percent, editable, `HelpTopic::Depreciation`); `DisposalForm` → `DisposalRequest`; `OpeningForm { date, money: Vec<…>, stock: Vec<…>, open_items: Vec<…>, assets: Vec<…> }` → `OpeningRequest` as a four-step wizard; `opening_exists` → the wizard explains it can only be redone before any other operation (§7.7).
- [ ] **Step 1: Write the failing tests:** `shrinkage_takes_fifo_cost`; `asset_with_suggested_rate`; `dispose_sold_asset_shows_gain_or_loss`; `opening_with_all_four_parts`; `second_opening_shows_opening_exists`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): inventory adjustment, fixed asset and opening screens`.

---

### Task 24: Operations: list, detail, cancel and "Corregir" (§7.7)

**Files:**
- Create: `crates/desktop/src/controller/operations.rs`, `crates/desktop/ui/screens/operations.slint`, `crates/desktop/tests/controllers/operations.rs`

**Interfaces:**
- Consumes: Task 9 (`operations`, `operation`, `cancel_operation`), Tasks 20–23 forms.
- Produces: `OperationsPage { rows: Vec<OperationRow>, next_cursor: Option<String> }`; `OperationsFilter { kind: Option<OperationKind>, from: String, to: String, status: Option<OperationStatus>, contact_id: Option<Uuid> }` → `OperationsQuery`; `load_page(client, filter: &OperationsFilter, cursor: Option<String>) -> OperationsPage` (`limit` 100; "cargar más" follows `next_cursor`); `OperationDetailView` from `OperationDetailDto` (lines, settlements, money movements, journal entry shown read-only as "Asientos generados"); `cancel(client, id, date) -> PostedOperationResponse`; `correct(client, detail) -> CorrectionDraft` = cancel, then a prefilled form of the same kind (`DocumentForm::from_operation(&OperationDetailDto)`, `ExpenseForm::from_operation`, …). When the original date is in a closed period, the cancel date defaults to today and the screen says why (§7.7).
- [ ] **Step 1: Write the failing tests:** `pages_follow_the_cursor`; `cancel_in_closed_period_uses_today`; `correct_sale_prefills_every_field` (the form round-trips to an equal `SaleRequest` except the date); `already_cancelled_is_explained`; `has_dependents_is_explained`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): operations list, cancel and correct`.

---

### Task 25: Dashboard: KPIs and the month's Sankey with hover (§8.3)

**Files:**
- Create: `crates/desktop/src/sankey_view.rs`, `crates/desktop/src/controller/dashboard.rs`, `crates/desktop/ui/screens/dashboard.slint`, `crates/desktop/ui/widgets/sankey.slint`, `crates/desktop/tests/controllers/dashboard.rs`, `crates/desktop/tests/ui/dashboard.rs`

**Interfaces:**
- Consumes: `IncomeStatementReport` (Task 10), `layout`, `SankeyGeometry::hit`, `LabelBox` (Tasks 3–4), `format_amount`.
- Produces:
  - `pub struct SankeyScene { pub width: f32, pub height: f32, pub bands: Vec<BandItem { path: String, color: Color, opacity: f32 }>, pub nodes: Vec<NodeItem { x, y, w, h: f32, color: Color }>, pub labels: Vec<LabelItem { x, y: f32, end_anchor: bool, name: String, amount: String, visible: bool }> }`; `SankeyScene::build(report: &IncomeStatementReport, width_px: u32, height_px: u32) -> Result<SankeyScene, ViewError>`: rebuilds a `SankeyModel` from `report.sankey` (`SankeyNodeId::from_key`, kind, column, value; `groups`), runs `layout` with `LayoutOptions { width: w × 100, height: h × 100, ..Default }`, converts centi-px to px. It must use the same `LayoutOptions` the SVG endpoint uses for that size. Colours are the fixed meaning colours (§8.4); names longer than 40 characters are cut with `…` as in the SVG.
  - `SankeyScene::hover(&self, x_px: f32, y_px: f32) -> Option<Tooltip { title: String, amount: String, share_of_revenue: Option<String>, members: Vec<(String, String)> }>` through `geometry.hit((x × 100) as i64, (y × 100) as i64)`; a grouped node lists its members (D7).
  - `sankey.slint`: `SankeyView { in property <[BandItem]> bands; … callback hover(length, length); callback resized(length, length); }`: one `Path` per band with `commands`, `fill`, and `viewbox-x: 0; viewbox-y: 0; viewbox-width/height` = the scene size, so path units are pixels; `Rectangle`s for nodes; `Text`s for visible labels; a `TouchArea` reports `moved` and size changes (the scene is rebuilt on resize, debounced 100 ms by a `slint::Timer`).
  - `dashboard(client, today) -> DashboardView { kpis: Vec<KpiView { label, amount, margin, change, trend }>, scene_report: IncomeStatementReport, notes: Vec<String> }` for `period=month` of today with `compare=previous`. An empty or loss month renders (Review Focus 5). KPI cards use ▲/▼ with green when better and red when worse; `HelpButton`s for gross, operating and net profit, margin and the Sankey.
- [ ] **Step 1: Write the failing tests:** `scene_paths_equal_the_api_svg` (same month, 1200 × 600: the scene's band paths, in order, equal the `d` attributes of `GET /reports/income-statement/sankey.svg?…&width=1200&height=600`, §4); `hover_names_node_and_band`; `hover_on_others_lists_members`; `loss_month_has_a_red_net_loss_node`; `empty_month_has_no_bands_and_a_message`; `crowded_month_labels_do_not_overlap` (the visible labels respect `label_height`); `long_names_are_cut` (a 200-character category with emoji → a 40-character label ending in `…`); UI `ui/dashboard.rs::dashboard_shows_kpis_and_hover_tooltip` (after a sale, the revenue KPI shows the amount; a synthetic pointer move over the NetProfit node shows its tooltip).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): dashboard with kpis and interactive sankey`.

---

### Task 26: Reports: view and download

**Files:**
- Create: `crates/desktop/src/{files,controller/reports}.rs`, `crates/desktop/ui/screens/reports.slint`, `crates/desktop/tests/controllers/reports.rs`
- Modify: `crates/desktop/Cargo.toml` (`rfd = { version = "0.18", default-features = false, features = ["xdg-portal"] }`)

**Interfaces:**
- Consumes: Task 10, Task 25 (`SankeyScene` for the income statement tab).
- Produces:
  - `pub trait FilePicker: Send + Sync { fn save(&self, suggested_name: &str) -> Option<PathBuf>; fn open_image(&self) -> Option<PathBuf>; }`, `RfdPicker` (native dialogs; agent decision 7), `FakePicker` (tests: returns a preset path).
  - `PeriodForm { kind: PeriodKind, year, month, quarter, from, to, compare: Compare, lang: Option<Lang>, as_of }` → `to_query(&self) -> Result<ReportQuery, FormErrors>` (the same rules as the API, so errors show before the request).
  - `ReportView` per report (tables of rows with formatted amounts; comparatives with change and trend; the API's notes as translated text; every category listed, also those grouped in the Sankey, D7).
  - `download(client, picker, file: ReportFile, query) -> Result<Option<PathBuf>, UiError>` and `download_sankey_png(..)`: writes the bytes to the picked path (`None` when cancelled); `server_busy` shows the retry message (agent decision 2).
- [ ] **Step 1: Write the failing tests:** `period_form_rules` (quarter 5, month without year, custom over 5 years → field errors; no request sent); `each_report_view_builds` (the nine reports for a seeded month); `pdf_saved_where_the_user_chose` (`FakePicker` → the file starts with `%PDF`); `cancelled_save_writes_nothing`; `busy_server_shows_retry`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): report screens with pdf and png download`.

---

### Task 27: Settings I: business, brand, logo, currency, taxes, regime and exchange rate

**Files:**
- Create: `crates/desktop/src/controller/settings.rs`, `crates/desktop/ui/screens/settings.slint`, `crates/desktop/tests/controllers/settings.rs`

**Interfaces:**
- Consumes: Tasks 6, 9, 15, 26 (`FilePicker::open_image`), 14 (`EmbeddedApi`).
- Produces:
  - `BusinessForm` → `UpdateBusinessProfileRequest` + `UpdateSettingsRequest { business_name }`; colours as `#RRGGBB` with a live preview of the header (§8.4); the logo picked from disk (PNG, JPG, SVG; > 1 MiB refused before upload) → `put_logo`; "quitar logo" → `delete_logo`.
  - Base currency shown read-only with the reason ("no se puede cambiar"); `serial_threshold` as an amount (`HelpTopic::SerialThreshold`).
  - `TaxesForm { vat_rates: Vec<String> }` → `vat_rates_bp` via `parse_percent_bp` (`HelpTopic::CashBasisVat`).
  - `RegimeForm { regime, rate, basis }` → `TaxRegimeDto` (presets of §18 item 10; `HelpTopic::{TaxRegime, EstimatedIsr}`), plus `fiscal_year_start_month` and `report_language`.
  - Exchange rate: local mode → a Banxico token field saved with `SecretStore::set("banxico-token")`; saving restarts the embedded API (`EmbeddedApi::stop` then `start` with a `BanxicoConfig`; the client's base URL is updated) and a "probar" button calls `suggested_rate(USD, today)`. Remote mode → read-only text "lo configura el servidor" with the result of the same probe (`fx_source_disabled` → "desactivado").
- [ ] **Step 1: Write the failing tests:** `profile_and_colours_round_trip`; `bad_colour_is_a_field_error`; `oversize_logo_refused_before_upload`; `vat_rates_from_percent_text` (`["16", "8", "0"]` → `[1600, 800, 0]`; `"16.555"` → field error); `resico_on_usd_business_shows_the_api_message`; `banxico_token_restarts_the_embedded_api` (a `BanxicoConfig` whose `url` is a local axum stub of the SIE series: after saving, the API runs on a new port and `suggested_rate(USD, today)` returns the stub's rate instead of `fx_source_disabled`).
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): business, tax and exchange-rate settings`.

---

### Task 28: Settings II: period close, users, sessions, owner password reset (§18 item 3), app preferences

**Files:**
- Create: `crates/desktop/src/controller/users.rs`, `crates/desktop/ui/screens/users.slint`, `crates/desktop/tests/controllers/users.rs`
- Modify: `crates/desktop/src/controller/settings.rs`, `crates/desktop/ui/screens/settings.slint`

**Interfaces:**
- Consumes: Task 9 (`close_period`, `users`, `create_user`, `update_user`, `set_password`, `sessions`, `revoke_session`).
- Produces:
  - `ClosePeriodForm { through: String }` → `ClosePeriodRequest`; the screen shows `closed_through`, explains with `HelpTopic::PeriodClose` that the close cannot be undone, and asks for confirmation by typing the month name.
  - `UserForm` → `CreateUserRequest` (password twice, 10–128 characters); role and active toggles → `UpdateUserRequest`; `last_owner` explained.
  - `PasswordResetForm { user_id, password, password_again }` → `SetPasswordRequest` (the owner-password-reset screen of §18 item 3: an owner sets a new password for any user, another owner included). Resetting one's own password ends the session → login with `LoginNotice::PasswordChanged`. The screen also says that when no owner can sign in, `gridflow-api reset-owner <usuario>` is run on the server or the PC (§18 item 3).
  - Sessions: the caller's sessions (current marked), "cerrar" → `revoke_session`.
  - App preferences: language (Task 17), "modo de compatibilidad gráfica" (`Prefs.software_renderer`, applied at next start, D1), and "cambiar de modo" (back to the mode picker; logs out first).
- [ ] **Step 1: Write the failing tests:** `close_period_needs_confirmation`; `future_month_close_shows_the_api_message`; `create_user_and_change_role`; `last_owner_is_explained`; `owner_resets_another_owners_password` (the other owner's old token → `Unauthenticated`); `resetting_own_password_returns_to_login`; `revoke_other_session`.
- [ ] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [ ] **Step 5:** Commit `feat(desktop): period close, users, sessions and password reset`.

---

## Part E — Measure and finish

### Task 29: Measure memory, rendering and curve quality (D1, D9)

**Files:**
- Create: `scripts/measure-desktop.sh`, `scripts/measure-desktop.ps1`, `crates/desktop/examples/seed_demo.rs`
- Modify: `docs/ROADMAP.md` (results row)

**Interfaces:**
- Consumes: the whole app; `gridflow-client`.
- Produces:
  - `cargo run -p gridflow-desktop --release --example seed_demo -- <dir>`: creates `<dir>/gridflow.db` through the embedded API with a year of a hardware store (50 products, 12 categories, 2 000 sales, 300 purchases, 200 expenses) and owner `demo` / a printed random password.
  - `measure-desktop.{sh,ps1} <pid>`: samples the process RSS once a second for 30 s and prints the maximum and the last value (Linux `/proc/<pid>/status` `VmRSS`; Windows `Get-Process -Id <pid>` `WorkingSet64`).
- [ ] **Step 1:** Seed, start `target/release/gridflow` with `GRIDFLOW_DATA_DIR=<dir>`, log in, open the dashboard, wait for it to render, then run the script for 30 s idle. Do it on Windows and Linux, with FemtoVG and with `GRIDFLOW_RENDERER=software`.
- [ ] **Step 2:** Time the dashboard from click to the first frame with the Sankey (with `GRIDFLOW_TRACE_TIMING=1` the dashboard controller prints `dashboard_ready_ms=<n>` to stderr), and the redraw after a window resize.
- [ ] **Step 3:** Screenshot the dashboard Sankey at 1200 × 600 and put it next to `sankey.png` of the same month in the PR; note any visible difference in curves or text (D1).
- [ ] **Step 4:** Record the numbers in the ROADMAP. If idle RSS exceeds 150 MB (D9-B) on either system, or the curves differ visibly, stop and report to the owner with the measurements.
- [ ] **Step 5:** Commit `perf(desktop): measure memory and rendering against the d9 target`.

---

### Task 30: Scenario, timings, docs and roadmap

**Files:**
- Create: `crates/desktop/tests/ui/scenario.rs`
- Modify: `README.md`, `README.es.md`, `docs/ROADMAP.md`

**Interfaces:**
- Consumes: everything above.

- [ ] **Step 1: Write the scenario UI test** (testing backend, embedded API on a temp dir, no comments). It runs these steps through the screens:
  1. First start in local mode, setup (MXN, Spanish), login.
  2. Create two products (one serial), a customer, a supplier and a bank account.
  3. A USD credit purchase with a typed rate; a cash sale; a credit sale; a partial collection.
  4. A shrinkage adjustment and an expense.
  5. Open the dashboard: revenue KPI equals the sales subtotal; the Sankey has a NetProfit or NetLoss node; hovering it shows its amount.
  6. Open the income statement report: totals equal the dashboard's; save the PDF with a `FakePicker` (starts with `%PDF`).
  7. Switch to English: the navigation is in English, the amounts are unchanged.
  8. Cancel the shrinkage through "Corregir" and post the corrected one.
  9. Log out; start again with the same `MemoryStore`: lands on the shell without the login screen.
- [ ] **Step 2:** `cargo test --workspace` (PG URL set) → pass.
- [ ] **Step 3:** Docker CI `docker compose -f docker-compose.ci.yml run --rm ci` → exit 0. Note in the PR the warm run time (under 15 minutes, target 10), the desktop tests' share of it, and the GitHub `lint` / `test-linux` / `test-desktop-os` times.
- [ ] **Step 4:** READMEs (es/en): how to run the app (`cargo run -p gridflow-desktop --release`), local vs remote mode, where files live, the Linux packages, the D3-B behaviour without a secret store, "Made with Slint", Swagger UI at `/docs`. ROADMAP: Phase 4 ✅ when merged.
- [ ] **Step 5:** Commit `test(desktop): end-to-end scenario and phase 4 docs`.

---

## Phase 4 done when

- Tasks 1–30 are merged to `develop` with green CI (`lint`, `test-linux`; Windows and macOS non-blocking) or the local Docker CI as the documented fallback.
- The owner has answered D1–D9, and spec §18 records them.
- In local mode a new user can go from first start to a recorded sale, the dashboard Sankey and a downloaded PDF without leaving the app or opening a terminal; in remote mode the same against an HTTPS server, with a clear message for an incompatible or unreachable one.
- Every §11 screen except production exists in Spanish and English, every concept §11 names has its help, and the "Made with Slint" credit is in "Acerca de".
- The app's Sankey paths equal the API SVG's for the same size, visible labels never overlap, and idle memory meets D9 on Windows and Linux (or the owner accepted the measured value).
- `/docs` works without internet; JSON reports and the logo are `no-store`; heavy renders are limited.
- The whole test run stays under 15 minutes.
