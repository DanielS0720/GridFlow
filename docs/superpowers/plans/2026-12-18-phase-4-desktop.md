# GridFlow Phase 4 — Desktop App Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native Slint desktop app, in Spanish and English, through which a small business does everything Phases 1–3 built: it picks local mode (its own SQLite file, with the API running inside the app on `127.0.0.1`) or remote mode (a server URL over HTTPS), signs in, records every operation except production, sees a dashboard with this month's KPIs and an interactive Sankey, views and downloads every report, manages its settings and users, backs up its data and can move from local mode to a PostgreSQL server, and reads a plain-language explanation of every accounting concept. The Phase 3 follow-ups (M3, M4, I3, `/docs` offline) are closed first.

**Architecture:** The app never touches the database (§5.1). A new crate `gridflow-client` is a typed async HTTP client over the API's own request/response types (D2). A new crate `gridflow-desktop` holds the Slint UI (`ui/*.slint`, compiled by `slint-build` with bundled translations, D4), thin Rust controllers that turn form text into API requests and API answers into view data, the embedded API for local mode (`gridflow_api::serve` on `127.0.0.1:0` in a background Tokio runtime), the OS secret store for the session token (D3) and the preferences file that remembers the mode. The Sankey is laid out by `gridflow_core::sankey::layout` inside the app at the widget's size and drawn with Slint `Path` elements; hover uses `SankeyGeometry::hit` (§8.3). Label placement and small-category grouping move into core (I3, D7) so the app, the SVG/PNG and the PDF draw the same picture (§4).

**Tech Stack:** As Phase 3 (Rust 2024, Tokio, Axum 0.8, SQLx 0.9, utoipa 6). New: `slint` / `slint-build` **1.19.1** (GPL-3.0 OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0; used under the royalty-free desktop licence, which requires the "Made with Slint" credit, §11, §13), `i-slint-backend-testing` **=1.19.1** (dev only), `keyring` **4.2.0** (MIT OR Apache-2.0; default `v1` stores: Windows Credential Manager, macOS Keychain, Secret Service over pure-Rust `zbus`), `directories` **6.0.0** (MIT OR Apache-2.0), `rfd` **0.18** (MIT; `xdg-portal` only, no GTK), `utoipa-swagger-ui` **10.0.2** with `vendored` (MIT OR Apache-2.0; Swagger UI itself is Apache-2.0) replacing `utoipa-scalar` (D8), and `reqwest` 0.13.5 (already in the workspace; the client adds its `query` feature). Check every version with `npx ctx7@latest` (Slint: `/websites/slint_dev`; keyring: `/open-source-cooperative/keyring-rs/v4.2.0`) and crates.io before adding it.

**Spec:** `docs/superpowers/specs/2026-12-16-gridflow-design.md` (Spanish; cited as §N), especially §4, §5, §6, §7.1, §7.3, §8.3, §8.4, §9, §11, §12.1, §13, §14 item 4, §17, §18.

**Carried over from the Phase 3 final review:**
- **M3:** `Cache-Control: no-store` on every JSON report and on `GET /business-profile/logo` (Task 2).
- **M4:** a concurrency limit for PNG/PDF rendering (Task 2).
- **I3:** Sankey labels that collide, and no outer margin; fixed in core geometry so app, PNG and PDF match (Task 4, with D7 in Task 3).
- ROADMAP "Documentación `/docs` sin internet" (Task 5, D8).

## Decisiones del dueño (aprobadas el 2026-12-18)

El dueño aprobó el plan el 2026-12-18: eligió la opción recomendada en las nueve decisiones (D6 y D9 con un comentario suyo), no vetó ninguna decisión del agente y respondió las preguntas abiertas (ver "Respuestas del dueño"). Las tareas afectadas llevan "(D#)". La Tarea 1 anota todo en el §18 del diseño.

### D1 · Renderer de Slint: el motor que pinta la pantalla (Tareas 15 y 33)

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

**Recomendación: A.** Es el equilibrio que pide §4 (app ligera). La Tarea 33 mide la memoria en reposo y el tiempo de dibujo del tablero, y compara las curvas del Sankey en pantalla contra el PNG de la API; si la calidad no alcanza, te lo reporto antes de cerrar la fase. Detalle verificado: las *features* por defecto de Slint (`backend-default`) pueden intentar compilar el backend de Qt en Linux, así que el plan las apaga y elige a mano `backend-winit` + `renderer-femtovg` + `renderer-software`.

**Decisión del dueño: A** (FemtoVG y, si falla, software).

**Cambio del dueño 2026-12-19 (D9-A, tras la Tarea 33):** el renderer por software es el predeterminado en todos los sistemas y FemtoVG pasa a ser opcional ("Aceleración por GPU (tarjeta de video)" en Mi cuenta, apagada por defecto; si falla, sigue el cambio automático a software). Motivo medido: con FemtoVG la app pasaba de 150 MB (167 MB en el primer arranque en Windows, 184 MB en Linux con llvmpipe); con software usa 46 MB (Windows) y 60 MB (Linux) con las mismas curvas. Ver §18 punto 37 del diseño.

### D2 · Cómo habla la app con la API (Tareas 7 y 11–13)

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

**Decisión del dueño: B** (crate `gridflow-client`).

### D3 · Dónde se guarda la sesión si la PC no tiene almacén seguro (Tarea 18)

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

**Decisión del dueño: B** (sin almacén seguro, la sesión no se guarda; reemplaza el "archivo cifrado" del §6).

### D4 · Traducción de la app (Tareas 15, 20 y 21)

- **A. `@tr()` de Slint con archivos gettext `.po` incluidos en el programa** y cambio de idioma en caliente (`select_bundled_translation`).
  - ✅ Los textos viven junto a la pantalla; Slint ya sabe traducirlos y cambiar de idioma sin reiniciar.
  - ✅ El formato `.po` lo editan herramientas comunes (Poedit).
  - ❌ Los textos que arma Rust (mensajes de error) se piden a un "global" de Slint para que también se traduzcan; el plan ya lo prevé.
  - Detalle verificado: el idioma "por defecto" de Slint es el de los textos fuente, así que el código lleva los textos en inglés y el español vive en `lang/es/LC_MESSAGES/gridflow-desktop.po`. Una prueba revisa que **cada** texto tenga traducción.
- **B. Textos desde Rust (Fluent).**
  - ✅ Un solo sistema para todo.
  - ❌ Cada texto de pantalla se vuelve una propiedad que Rust llena a mano: mucho código repetido y fácil de olvidar.

**Recomendación: A.**

**Decisión del dueño: A.**

### D5 · Pruebas de la interfaz (Tareas 19, 20, 23, 28 y 34)

- **A. Pruebas sin ventana** con el backend de pruebas de Slint (`i-slint-backend-testing`), que maneja los flujos clave contra la API incrustada sobre SQLite, más pruebas unitarias de la lógica de cada pantalla.
  - ✅ Prueban lo que el usuario hace (llenar, pulsar, ver el resultado) y corren en CI sin pantalla.
  - ❌ Ese crate es "interno" de Slint: su API puede cambiar entre versiones. Se fija la versión exacta (`=1.19.1`).
- **B. Solo la lógica de las pantallas.**
  - ✅ Rápido y estable.
  - ❌ No detecta un botón mal conectado.
- **C. Comparar capturas de pantalla.**
  - ❌ Frágil: cambia con la fuente, el renderer y el sistema.

**Recomendación: A, con pocos flujos** (unos diez en total) para que todo el CI siga bajo 15 minutos.

**Decisión del dueño: A.**

### D6 · Cómo se escriben los montos (Tareas 14 y 23–31)

*Ejemplo:* ¿"1,234.50" son mil doscientos treinta y cuatro pesos con cincuenta, o uno con veintitrés?

- **A. Siempre "." para decimales y "," para miles, en ambos idiomas** (la convención de México y EE. UU.). Lo escrito se convierte a centavos enteros, nunca a flotante.
  - ✅ Un solo formato; coincide con los reportes PDF (Fase 3) y con lo que se usa en México.
  - ✅ Un monto como "1.234,56" (formato europeo) se rechaza con un mensaje, en vez de entenderse mal.
  - ❌ Un usuario europeo tendría que adaptarse (no es el público de GridFlow).
- **B. Un separador por idioma.**
  - ❌ En español de México también se usa ".": cambiarlo confundiría justo a los usuarios reales.

**Recomendación: A.**

**Decisión del dueño: A**, en ambos idiomas. Comentario del dueño: quien quiera otro formato puede hacer su propio *fork*.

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

**Decisión del dueño: C**, con exactamente las reglas propuestas (3 %, máximo 8 nodos, "Otros" con al menos 2, Mermas y Depreciación nunca se agrupan).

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

**Decisión del dueño: B** (Swagger UI incluido en el programa).

### D9 · Meta de memoria de la app (Tarea 33)

"Memoria" aquí es la RAM que el sistema le asigna a la app (RSS), medida con el tablero abierto y en reposo.

- **A. ≤ 100 MB.**
  - ❌ Muy justa: la app incluye la API, SQLite y el motor de PDF.
- **B. ≤ 150 MB.**
  - ✅ Holgada para todo lo que lleva, y todavía muy por debajo de una app Electron (300–500 MB).
- **C. Sin meta, solo medir.**
  - ❌ Sin meta no hay forma de decir "esto está mal".

**Recomendación: B**, medida en Windows y en Linux. Generar un PDF sube la memoria un momento; la meta se mide en reposo.

**Decisión del dueño: B** (≤ 150 MB en reposo). Comentario del dueño: optimizar lo más posible para intentar quedar por debajo; 150 MB sigue siendo el límite para detenerse y reportar (Tarea 33).

**Resultado y decisión del dueño 2026-12-19 (D9-A):** la Tarea 33 se detuvo porque FemtoVG pasaba de 150 MB; el dueño eligió dibujar con el procesador por defecto (ver D1). Memoria en reposo con el predeterminado: 46 MB en Windows y 60 MB en Linux.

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

Las 1–12 no las vetaste. Las 13–17 son nuevas: salen de tus respuestas sobre respaldo, mudanza y sesiones, y también puedes vetarlas:

13. **El respaldo es solo para el dueño y solo para SQLite.** La API da el archivo completo de la base local, copiado con `VACUUM INTO` de SQLite (una foto consistente aunque alguien esté registrando una venta en ese momento; es el mismo mecanismo del respaldo automático antes de migrar, en lugar de la "API de respaldo en línea" que menciona el §9). En PostgreSQL la API responde que se use `pg_dump`, la herramienta estándar de PostgreSQL, y el README explica cómo (Tarea 8).
14. **La mudanza a PostgreSQL es un comando de terminal y también un botón en la app (modo local).** El comando es `gridflow-api migrate-to-postgres`; el botón llama a la misma función de la API. Esto respeta el §5.1 ("la app nunca toca la base"): quien lee el SQLite y escribe en PostgreSQL es el código de la API, que en modo local ya corre dentro de la app; la pantalla solo pide la dirección y muestra el avance (Tareas 10 y 32).
15. **La mudanza no copia las sesiones:** después de mudarse, cada usuario vuelve a iniciar sesión (con su misma contraseña). Así ningún token viejo sirve en el servidor nuevo.
16. **La mudanza nunca modifica el archivo SQLite:** lo abre en solo lectura, saca antes un respaldo junto a él, y solo acepta una base PostgreSQL vacía de GridFlow. Si el SQLite viene de una versión anterior, primero hay que abrirlo una vez con esta versión de GridFlow (la app o la API lo actualizan con su respaldo automático); la herramienta no lo actualiza por su cuenta.
17. **La dirección de PostgreSQL lleva contraseña:** el comando la acepta en `--postgres`, pero el README recomienda la variable `GRIDFLOW_TARGET_DATABASE_URL`, porque otros usuarios de la máquina pueden ver los argumentos de un programa en ejecución. Nunca se imprime la contraseña. En la app, la dirección no se guarda en ningún archivo.

La 18 salió de la revisión del plan, después de tu aprobación; también puedes vetarla (§18 del diseño, punto 36):

18. **Panel "Mi cuenta" en el encabezado, para todos los roles.** El capturista y el lector no tienen Configuración, pero sí deben poder ver y cerrar sus propias sesiones y cambiar las preferencias de la app (idioma, modo de compatibilidad gráfica, cambiar de modo). El panel también dice "solo un dueño cambia contraseñas" (Q3). Las herramientas solo del dueño (respaldo, todas las sesiones, mudanza a un servidor, usuarios) se quedan en Configuración (Tareas 20, 31 y 32).

### Respuestas del dueño (2026-12-18)

- **Q1 · Botón de respaldo en la app** (§9): **en esta fase** (Tareas 8, 12 y 32).
- **Q2 · Herramienta de migración SQLite → PostgreSQL** (§9): **en esta fase si es factible**; si la copia no puede ser exacta, pasa a la Fase 5 (punto de paro en la Tarea 10).
- **Q3 · Cambiar la contraseña propia** siendo capturista o lector: **no**. Solo el dueño cambia contraseñas; se queda como está, no se construye nada.
- **Q4 · Ver y cerrar sesiones de otros usuarios:** **sí**, el dueño ve y cierra las sesiones de todos (Tareas 9, 12 y 32). Capturista y lector siguen viendo y cerrando solo las suyas.
- **Tamaño mínimo de ventana:** 1280 × 720, aceptado.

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
- **Threads:** Slint runs on the main thread. One Tokio multi-thread runtime (2 workers) serves HTTP calls and the embedded API. Results return with `slint::invoke_from_event_loop`. The UI never blocks on I/O; every call shows a busy state and has a timeout (connect 5 s, request 30 s, PDF/PNG 120 s, backup download 600 s).
- **Secrets:** the session token and the Banxico token live only in the OS secret store, or in memory (D3-B). They never go to the preferences file or the logs.
- **Backup and migration are exact:** the backup is an online SQLite copy (`VACUUM INTO`, one read transaction), so it is a consistent snapshot even while other requests write. The SQLite → PostgreSQL migration opens the source read-only, never changes it, copies everything but sessions in one PostgreSQL transaction (all or nothing) and proves the copy: equal row counts, every row read back equal to the source, and the nine JSON reports equal on both engines for every year with data. A value that would change on the way (a type with no exact counterpart) stops the migration with an error; it is never rounded or guessed.
- **Tests:** E2E/UI test files carry no comments and never sleep for a fixed time (poll with a timeout). UI tests live in one test target (`crates/desktop/tests/ui.rs` + `tests/ui/*.rs`) to limit link time. The whole `cargo test --workspace` stays under 15 minutes in CI (target 10).

## Review Focus

1. **A remote server that is unreachable, slow, plain HTTP, or not GridFlow** (wrong URL, a web page, a TLS error) → a clear message within the timeout, the app stays responsive and lets the user fix the URL; a plain `http://` non-loopback URL is refused before any request. Tests in Tasks 11 and 19.
2. **A session that ends while the app is open** (expired, revoked from another session, the user deactivated, or the owner resetting their own password) → the next call returns the user to the login screen with a message, the mode is kept, and the stale token is deleted from the secret store. Tests in Tasks 11, 20, 31 and 32.
3. **Amounts typed the way people really type them:** `" 1234 "`, `"$1,234.5"`, `"1.234,56"`, `"1,23"`, `"-5"` where negatives are not allowed, three decimals for MXN, zero decimals for JPY, 20 digits → each accepted exactly or refused with a field message; no float anywhere. Tests in Task 14.
4. **Local data in odd places or states:** a data folder with spaces and accents (`C:\Users\José Pérez\…`), a read-only folder, a second copy of the app on the same folder, a database written by a newer GridFlow → a readable error or a working app, never a corrupted file. Tests in Tasks 16 and 17.
5. **Crowded or hostile content on screen:** 15 expense categories, 200-character names, emoji, a loss month, an empty month → the Sankey groups small categories, visible labels never overlap and stay inside the canvas, and hover still names every grouped category. Tests in Tasks 3, 4 and 28.
6. **Backup and migration never lose or bend data:** a backup taken while sales are being posted opens, passes `PRAGMA integrity_check` and has a balanced journal; a migrated database gives byte-equal report JSON on both engines; a non-empty target, an outdated source, or a value with no exact PostgreSQL counterpart is refused before anything is committed, and the SQLite file is byte-identical afterwards. Only owners can download a backup or see and close other users' sessions; a non-owner learns nothing about other sessions (`403` on the owner routes, `404` on another user's session id). Tests in Tasks 8, 9, 10 and 32.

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
  routes/backup.rs       # GET /backup, owner only, SQLite online copy (§9)
  routes/sessions.rs     # GET /sessions, DELETE /sessions/{id}, owner only (Q4)
  migrate.rs             # sqlite_to_postgres, MigrationSummary, MigrateError (Q2)
  routes/reports/bundle.rs  # the nine JSON reports as values, for the migration check
  cli.rs                 # + migrate-to-postgres
crates/store/src/transfer.rs     # TABLES (copy order), Cell, TableRows (Q2)
crates/store-sqlite/src/transfer.rs  # read-only open, table reads
crates/store-postgres/src/transfer.rs  # emptiness check, batched inserts, read-back
crates/store*/           # 0011_vat_rates.sql, BusinessSettings.vat_rates_bp; SqliteStore::open_file;
                         # Store::backup_to, list_all_sessions, revoke_any_session
crates/client/           # gridflow-client (D2)
  src/{lib,error,url,version,auth,catalog,admin,ops,reports}.rs
  tests/{common/mod.rs,auth.rs,endpoints.rs,reports.rs}
crates/desktop/          # gridflow-desktop, binary `gridflow`
  build.rs               # slint-build with bundled translations
  ui/app.slint           # AppWindow: screen switcher
  ui/theme.slint, ui/messages.slint (global Messages), ui/help.slint
  ui/widgets/{money_field,date_field,data_table,toast,help_button,sankey}.slint
  ui/screens/{mode,setup,login,incompatible,shell,dashboard,catalogs,documents,settlements,assets,operations,reports,settings,users,my_account,maintenance,about}.slint
  lang/es/LC_MESSAGES/gridflow-desktop.po
  src/main.rs, src/lib.rs
  src/paths.rs           # AppPaths, InstanceLock
  src/prefs.rs           # Prefs, Mode
  src/secrets.rs         # SecretStore, KeyringStore, MemoryStore (D3)
  src/embedded.rs        # EmbeddedApi
  src/bridge.rs          # Runtime handle, spawn_ui
  src/files.rs           # FilePicker, RfdPicker, FakePicker
  src/help.rs            # HelpTopic, ALL, key (§11)
  src/sankey_view.rs     # SankeyScene from the income-statement JSON
  src/controller/{mod,startup,catalogs,documents,settlements,assets,operations,dashboard,reports,settings,users,my_account,maintenance}.rs
  tests/ui.rs + tests/ui/{common,about,i18n,startup,shell,sale,dashboard,scenario}.rs
                         # about.rs: the Slint credit; i18n.rs: runtime language and help texts (testing backend)
  tests/i18n.rs          # plain .po scan only: every @tr msgid has a Spanish msgstr
  tests/controllers.rs + tests/controllers/*.rs
                         # incl. pg.rs: PostgreSQL test database helper
  examples/seed_demo.rs  # a year of demo data for the memory measurement (D9)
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

- [x] **Step 1:** Append to spec §18 a block headed `**2026-12-18, al aprobar el plan de la Fase 4** [Decisión del dueño]:`, numbered from 21, in Spanish:
  - one item per D1–D9 with the owner's choice and one line on what was discarded and why: D1-A, D2-B, D3-B, D4-A, D5-A, D6-A (with the owner's remark that another format belongs in a fork), D7-C with its exact numbers, D8-B, D9-B (≤ 150 MB idle, with the owner's instruction to optimise as far as possible below it);
  - D3's item states that it **replaces** the "archivo cifrado" fallback of §6 (without a secure store the session is not kept);
  - one item for the agent decisions the owner did not veto, listed by number (1–17, minus any of 13–17 the owner vetoes before this task runs), naming the new ones in a few words: 13 backup owner-only and SQLite-only (`pg_dump` for PostgreSQL), 14 migration as a command and an app action that calls the API's code (consistent with §5.1), 15 sessions not migrated, 16 source never modified and must already be on the current schema, 17 the PostgreSQL URL preferably from `GRIDFLOW_TARGET_DATABASE_URL`;
  - the answers to the open questions: Q1 the backup button and export endpoint are built in Phase 4; Q2 the SQLite → PostgreSQL tool is built in Phase 4 if the copy can be exact, otherwise in Phase 5; Q3 only the owner changes passwords (capturista and lector cannot change their own; nothing is built); Q4 the owner sees and closes every user's sessions; the minimum window size is 1280 × 720;
  - in §9, the two `[Propuesta]` marks of "Herramienta de migración" and "Respaldos" become `[Decisión del dueño: Fase 4, §18 punto N]` with the item number of Q1/Q2. In §6, the "archivo cifrado" sentence gets `[Reemplazado: §18 punto N]` with D3's item number (the text stays, the mark points to the decision).
- [x] **Step 2:** ROADMAP: Phase 4 row → plan link, 🔄, `0/34 tareas`. Add a "Fase 4 — detalle" table (T1–T34, one Spanish line each). In "Decisiones pendientes del dueño", mark the `/docs` row as decided (D8), add the D1–D9 status row as approved, and mark the backup and migration rows (if present) as decided for Phase 4.
- [x] **Step 3:** Commit `docs: record owner decisions and plan phase 4`.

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

- [x] **Step 1: Write the failing tests:** unit `run_waits_then_reports_busy` (permits 1, wait 50 ms, a held permit → `Err(Busy)`; after dropping it → `Ok`), `default_permits_are_between_1_and_4`; API (SQLite) `json_reports_are_no_store` (each of the nine JSON paths → header `no-store`), `logo_is_no_store`, `png_and_pdf_answer_503_when_busy` (limiter (1, 0 ms), a held permit: `sankey.png` and `package/pdf` → 503, `server_busy`, `Retry-After: 5`; `sankey.svg` → 200), `busy_error_maps_to_503` in `error.rs`.
- [x] **Step 2:** `cargo test -p gridflow-api` → the new tests fail.
- [x] **Step 3:** Implement.
- [x] **Step 4:** `cargo test --workspace` (PG URL set) → pass.
- [x] **Step 5:** Commit `feat(api): no-store report answers and a render concurrency limit`.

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

- [x] **Step 1: Write the failing tests:** `small_categories_fold_into_others` (revenue 100 000; opex categories 40 000, 20 000, 2 000, 1 000, 500 → nodes 40 000, 20 000, Otros 3 500 with 3 members); `a_single_small_category_stays_itself`; `at_most_eight_nodes_per_section` (15 opex categories of 5 000 each, revenue 1 000 000 → 7 + Otros, Depreciation still separate); `fixed_lines_never_fold`; `grouped_model_validates_and_keeps_totals` (each section's node values sum to the section total); `other_keys_round_trip`; `zero_revenue_uses_the_section_total`; API `sankey_json_lists_group_members` (an income statement with 12 small expense categories → one `opex_category:others` node, `groups[0].members` holds the 12 names in es and en).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass (re-bless `tests/golden/sankey_reference.svg` only if the reference model changes, and say so in the PR).
- [x] **Step 5:** Commit `feat(core): group small sankey categories into others`.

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

- [x] **Step 1: Write the failing tests:** `margin_insets_nodes` (default options: the first column's top node starts at y ≥ 1 600 and x = 1 600); `visible_labels_never_overlap` (for the Task 3 crowded model and the Phase 3 reference model: any two visible labels in the same column are ≥ `label_height` apart); `labels_stay_inside_the_canvas`; `a_tiny_node_between_big_ones_hides_its_label`; `label_sides_follow_the_column`; `same_input_same_labels`; svg `hidden_labels_are_not_drawn`; svg `svg_matches_golden` (re-blessed with `GRIDFLOW_BLESS=1`, the diff reviewed in the PR).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass.
- [x] **Step 5:** Commit `feat(core): sankey margin and label placement shared by every renderer`.

---

### Task 5: `/docs` works offline (D8)

**Files:**
- Modify: workspace `Cargo.toml` (`utoipa-swagger-ui = { version = "10.0.2", default-features = false, features = ["axum", "vendored"] }`, drop `utoipa-scalar`), `crates/api/Cargo.toml`, `crates/api/src/openapi.rs`, `crates/api/tests/health.rs`, `README.md`, `README.es.md` (third-party notices: Swagger UI, Apache-2.0)
- Test: `crates/api/tests/health.rs`

**Interfaces:**
- Produces: `docs_router(document)` serves `SwaggerUi::new("/docs").url(OPENAPI_PATH, document).config(Config::new([OPENAPI_PATH]).validator_url("none"))`; the hand-written `OPENAPI_PATH` route is removed (Swagger UI serves it). `GET /docs` redirects to `/docs/`.

- [x] **Step 1: Write the failing tests:** `docs_page_needs_no_internet` (GET `/docs/` → 200 HTML; no `http://` or `https://` in any `src`/`href`; each referenced script and stylesheet → 200); `swagger_validator_is_off` (the initializer script contains `"validatorUrl":"none"`); the existing `openapi.json` test still passes.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass; build once with the network off (`CARGO_NET_OFFLINE=true cargo build -p gridflow-api` after a fetch) and note it in the PR.
- [x] **Step 5:** Commit `feat(api): serve /docs with bundled swagger ui`.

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

- [x] **Step 1: Write the failing tests:** contract `settings_vat_rates_round_trip`, schema version 11; API `default_vat_rates_are_16_8_0`; `owner_sets_vat_rates` (`[800, 1600]` → GET returns `[800, 1600]`); `vat_rates_validation_422` (empty, 9 values, a duplicate, 10 001); `bookkeeper_cannot_change_vat_rates_403`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass; `bash scripts/sqlx-check.sh`.
- [x] **Step 5:** Commit `feat(api): vat rate presets in the settings`.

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

- [x] **Step 1: Write the failing tests** (SQLite): `serialized_requests_are_accepted` (a `SaleRequest`, `PurchaseRequest`, `SettlementRequest` and `UpdateSettingsRequest` built as Rust values, serialised and posted → 201/200); `settings_patch_null_clears_and_absent_keeps` (`serial_threshold: Some(None)` → cleared; `None` → kept); `responses_deserialize_into_their_types` (GET health, me, settings, business profile, products, operations, open items, and the nine JSON reports, plus a posted sale: each body deserialises into its type and re-serialises to an equal `serde_json::Value`).
- [x] **Step 2:** fail (does not compile). **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass; the OpenAPI document is byte-identical to `develop`'s (diff `GET /api/v1/openapi.json` before and after; note it in the PR).
- [x] **Step 5:** Commit `refactor(api): wire types serialize and deserialize both ways`.

---

### Task 8: Backup export (§9, Q1)

**Files:**
- Create: `crates/api/src/routes/backup.rs`, `crates/api/tests/backup.rs`
- Modify: `crates/store/src/lib.rs` (`Store::backup_to`, `StoreError::Unsupported`), `crates/store/src/contract.rs`, `crates/store-sqlite/src/{lib,backup}.rs`, `crates/store-postgres/src/lib.rs`, `crates/api/src/error.rs` (`BackupNotSupported`), `crates/api/src/routes/mod.rs`, `crates/api/src/openapi.rs` (tag `backup`: "A full copy of a SQLite database, for owners only"), `crates/api/Cargo.toml` (`tokio-util` `io` for `ReaderStream`, `tempfile` in normal deps, if missing), `README.md`, `README.es.md` (backups: the button, the endpoint, and `pg_dump -Fc` for PostgreSQL)
- Test: `crates/api/tests/backup.rs`; contract; unit tests in `backup.rs`

**Interfaces:**
- Consumes: the pre-migration backup of `crates/store-sqlite/src/backup.rs` (its `VACUUM INTO` code is factored out and reused, not copied); `OwnerOnly`; `ReportQuery.lang`'s `Lang` and the settings' `report_language` for the file name.
- Produces:
  - `gridflow_store_sqlite::backup::vacuum_into(pool: &SqlitePool, target: &Path) -> Result<(), StoreError>`: refuses a target that exists, runs `VACUUM INTO ?`, removes a partial file on failure. `backup_before_migrating` calls it (its behaviour and tests are unchanged).
  - `StoreError::Unsupported(&'static str)` (`"unsupported: {0}"`).
  - `Store::backup_to(&self, target: &Path) -> Result<(), StoreError>`: SQLite → `vacuum_into` (a consistent snapshot even while other connections write; works for `in_memory` too); PostgreSQL → `Err(StoreError::Unsupported("backup"))`.
  - `GET /api/v1/backup?lang=es|en` (`routes::backup::download_backup`, tag `backup`, owner only through `OwnerOnly`, so a bookkeeper or viewer gets `403 forbidden` first). Creates a `tempfile::TempDir`, calls `backup_to(<dir>/backup.db)`, and streams the file (`tokio_util::io::ReaderStream`, never read whole into memory); the temp dir is removed when the body ends or the client goes away. Headers: `Content-Type: application/octet-stream`, `Content-Disposition: attachment; filename="gridflow-respaldo-YYYY-MM-DD.db"` (es) / `"gridflow-backup-YYYY-MM-DD.db"` (en), language from `lang` else the settings' `report_language` (as the PDF names), date = `state.clock` today; `Cache-Control: no-store`.
  - `pub fn backup_file_name(lang: Lang, date: NaiveDate) -> String` in `routes::backup`, re-exported as `gridflow_api::backup_file_name` (the app uses it to suggest the name in the save dialog).
  - `ApiError::BackupNotSupported` → `409`, code `backup_not_supported`, message `"this server keeps its data in PostgreSQL; back it up with pg_dump (see the README)"`. OpenAPI lists 200 (`application/octet-stream`), 401, 403, 409 (`not_initialized`, `backup_not_supported`), 422, 500.

- [x] **Step 1: Write the failing tests:** unit `vacuum_into_refuses_an_existing_target` and `vacuum_into_copies_a_file_database`; contract `backup_to_copies_or_is_unsupported` (SQLite: the copy opens and holds the settings; PostgreSQL: `Unsupported("backup")`); API (`engines()`) `owner_downloads_backup` (SQLite: after a sale, the body starts with `SQLite format 3\0`, written to a temp file and opened with `SqliteStore::connect_existing` it lists the sale; headers as above, `es` name by default and `en` with `lang=en`; PostgreSQL: `409 backup_not_supported`); `backup_is_owner_only` (bookkeeper and viewer → 403; no token → 401); `backup_while_writing_is_consistent` (SQLite file store: 20 sales posted concurrently with 3 backup downloads; each downloaded file passes `PRAGMA integrity_check` = `ok`, its journal is balanced (sum of debits = sum of credits) and every operation in it has its journal entry); `backup_leaves_no_temp_files` (the temp dir is gone after the response is read).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` (PG URL set) → pass.
- [x] **Step 5:** Commit `feat(api): owner backup download for sqlite`.

---

### Task 9: Owner sees and closes every session (Q4)

**Files:**
- Create: `crates/api/src/routes/sessions.rs`, `crates/api/tests/sessions_admin.rs`
- Modify: `crates/store/src/{lib,contract}.rs`, `crates/store-sqlite/src/lib.rs`, `crates/store-postgres/src/lib.rs` (+ `.sqlx` of both), `crates/api/src/routes/mod.rs`, `crates/api/src/openapi.rs` (tag `sessions`: "Every user's active sessions, for owners only")

**Interfaces:**
- Consumes: `OwnerOnly`, `AuthUser.session_id`; `Store::{list_sessions, revoke_session}` (unchanged).
- Produces:
  - `Store::list_all_sessions(&self, now: DateTime<Utc>) -> Result<Vec<(Session, User)>, StoreError>`: every session that is neither revoked nor expired at `now`, with its user, ordered by `last_seen_at` descending then `id`.
  - `Store::revoke_any_session(&self, session_id: Uuid) -> Result<(), StoreError>`: revokes the session whoever owns it; an unknown id → `NotFound`; an already revoked one succeeds (as `revoke_session`).
  - `GET /api/v1/sessions` (owner only) → `AllSessionsResponse { sessions: Vec<UserSessionDto> }`, `UserSessionDto { id: Uuid, user_id: Uuid, username: String, display_name: String, role: Role, created_at, expires_at, last_seen_at, user_agent: Option<String>, current: bool }` (`current` = the caller's own session); `Cache-Control: no-store`. Both types `Serialize + Deserialize` (Task 7 rule).
  - `DELETE /api/v1/sessions/{id}` (owner only) → `204`; unknown → `404 not_found`. An owner may close their own current session this way (the next call is `401`).
  - Unchanged and re-tested: `GET /auth/sessions` and `DELETE /auth/sessions/{id}` stay "own sessions only" for every role; another user's session id there → `404 not_found` (no leak). A bookkeeper or viewer on `/sessions` → `403 forbidden` before the path is read.
  - No change to `Role`, password rules or `PUT /users/{id}/password`: only owners change passwords (Q3).

- [x] **Step 1: Write the failing tests:** contract `list_all_sessions_spans_users` (two users, three sessions, one revoked, one expired → the live ones with their users) and `revoke_any_session_rules` (another user's session → revoked; unknown → `NotFound`; twice → ok); API (`engines()`) `owner_lists_every_session` (owner, bookkeeper and viewer logged in → three rows with usernames and roles, the owner's `current: true`, header `no-store`); `owner_closes_another_users_session` (the bookkeeper's token → `401` afterwards, the bookkeeper's other session still works); `owner_closing_own_current_session_logs_out`; `non_owner_cannot_use_owner_session_routes` (bookkeeper and viewer: `GET /sessions` and `DELETE /sessions/{id}` → 403); `non_owner_cannot_revoke_another_users_session` (bookkeeper `DELETE /auth/sessions/{owner session id}` → 404, the owner's session still works); `unknown_session_is_404`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` (PG URL set) → pass; `bash scripts/sqlx-check.sh`.
- [x] **Step 5:** Commit `feat(api): owners list and revoke every session`.

---

### Task 10: SQLite → PostgreSQL migration tool (§9, Q2)

> **STOP POINT.** If the copy cannot be made exact (a column whose SQLite value has no exact PostgreSQL counterpart, a schema difference between the engines, a self-reference that cannot be ordered, or report JSON that differs after the copy for a reason that is not a bug in this task), stop and report to the owner with the table, column and example value. The tool then moves to Phase 5: this task's branch is not merged, Task 32 drops its migration part, and the ROADMAP says so.

**Files:**
- Create: `crates/store/src/transfer.rs`, `crates/store-sqlite/src/transfer.rs`, `crates/store-postgres/src/transfer.rs`, `crates/api/src/migrate.rs`, `crates/api/src/routes/reports/bundle.rs`, `crates/api/tests/migrate.rs`
- Modify: `crates/store/src/lib.rs`, `crates/store-sqlite/src/lib.rs` (`open_read_only`), `crates/store-postgres/src/lib.rs`, `crates/api/src/{lib,cli,main}.rs`, `crates/api/src/routes/reports.rs` (the `bundle` child module), `README.md`, `README.es.md` (moving from local to a server)
- Test: `crates/api/tests/migrate.rs`; unit tests in `cli.rs`, `transfer.rs` of each store

**Interfaces:**
- Consumes: `backup::vacuum_into` (Task 8); `PgStore::connect` (runs the migrations); `config::redact_url_password`; the report builders behind the nine JSON handlers; `tests/scenario_quarter_reports.rs` helpers (moved into `tests/common/scenario.rs` if needed, unchanged).
- Produces:
  - `gridflow_store::transfer`: `pub const TABLES: &[&str]` — every GridFlow table except `sessions` and `_sqlx_migrations`, in foreign-key order: `settings, users, business_profile, business_logo, categories, contacts, money_accounts, products, journal_entries, journal_lines, operations, operation_lines, inventory_layers, inventory_consumptions, serial_items, serial_movements, open_items, settlements, money_movements, fixed_assets, cost_adjustments` (the test below is the authority on the order); `pub enum Cell { Null, Integer(i64), Real(f64), Text(String), Blob(Vec<u8>) }` (SQLite's storage classes; `Real` exists only to be refused); `pub struct TableRows { pub table: &'static str, pub columns: Vec<String>, pub rows: Vec<Vec<Cell>> }`.
  - `SqliteStore::open_read_only(path: &Path) -> Result<SqliteStore, StoreError>`: `SqliteConnectOptions::new().filename(path).read_only(true)`, foreign keys on, no `create_if_missing`, **no** migrations and **no** pre-migration backup; a missing file → `NotFound`. `gridflow_store_sqlite::transfer::read_all(store: &SqliteStore) -> Result<Vec<TableRows>, StoreError>`: one read transaction for every table (a consistent snapshot even if the server is running), rows in `rowid` order (insertion order, so a row's references to its own table point to rows already read), columns by name.
  - `gridflow_store_postgres::transfer`: `pub enum TargetState { Fresh, EmptyGridFlow, NotEmpty }` and `pub async fn probe(url: &str) -> Result<TargetState, StoreError>` (a plain connection that runs no migration: no `_sqlx_migrations` table → `Fresh`; GridFlow tables present but no row in any `TABLES` table nor in `sessions` → `EmptyGridFlow`; else `NotEmpty`); `pub async fn column_types(store: &PgStore, table: &str) -> Result<Vec<(String, String)>, StoreError>` (from `information_schema.columns`); `pub async fn copy_all(store: &PgStore, tables: &[TableRows], progress: &(dyn Fn(&'static str, usize) + Send + Sync)) -> Result<(), StoreError>`: one transaction; each cell converted by the target column type with no rounding — `uuid` ← `Text` parsed as a UUID, `timestamp with time zone` ← `Text` in the SQLite store's fixed format, `date` ← `Text` `YYYY-MM-DD`, `boolean` ← `Integer` 0/1, `bigint`/`integer` ← `Integer` (range-checked), `text` ← `Text`, `bytea` ← `Blob`, any column ← `Null` when nullable; any other pair (a `Real`, text in an integer column, an out-of-range integer) → `StoreError::Invalid("cannot copy <table>.<column> exactly: <found>")` and nothing is committed; batched multi-row `INSERT`s (at most 60 000 bind parameters each); after the inserts, every sequence of the schema is set past its column's maximum (`setval`; GridFlow has none today because every id is a UUID, and the step asserts that); `pub async fn read_all(store: &PgStore) -> Result<Vec<TableRows>, StoreError>` (read-back in the SQLite representation: UUIDs hyphenated lowercase, timestamps in the SQLite format, booleans 0/1), ordered by primary key, for the comparison.
  - `routes::reports::bundle::json_reports(state: &AppState, query: ReportQuery) -> Result<BTreeMap<&'static str, serde_json::Value>, ApiError>`: the nine JSON reports (`income_statement`, `expenses`, `sales`, `vat`, `inventory`, `receivables`, `payables`, `money_accounts`, `fixed_assets`) built by the same code the handlers use (`Prepared::new` + one snapshot per report), serialised to values. No route.
  - `gridflow_api::migrate`:
    - `pub struct MigrationSummary { pub source: PathBuf, pub source_backup: PathBuf, pub target: String /* URL, password redacted */, pub schema_version: i64, pub tables: Vec<(String, u64)>, pub sessions_skipped: u64, pub years_checked: Vec<i32> }` with `impl Display` (the printed summary, English).
    - `pub enum MigrateProgress { BackingUp, PreparingTarget, Copying { table: &'static str, rows: usize, done_tables: usize, total_tables: usize }, Verifying, Done }`.
    - `pub enum MigrateError { SourceMissing, SourceNotInitialized, SourceSchema { found: i64, expected: i64 }, NotPostgres, TargetNotEmpty, Inexact(String), Mismatch(String), Source(String), Target(String), Backup(String) }` with `code(&self) -> &'static str` (`source_missing`, `source_not_initialized`, `source_schema`, `not_postgres`, `target_not_empty`, `inexact`, `mismatch`, …) and `Display` messages in English that never contain the URL's password. `SourceSchema` says: "open this database once with this version of GridFlow (the app or gridflow-api), which upgrades it after a backup, then run the migration again".
    - `pub async fn sqlite_to_postgres(sqlite_path: &Path, pg_url: &str, progress: &(dyn Fn(MigrateProgress) + Send + Sync)) -> Result<MigrationSummary, MigrateError>`. Order: (1) `pg_url` must start with `postgres:`/`postgresql:` → else `NotPostgres`; (2) open the source read-only; it must be initialized and its `schema_version()` must equal the binary's latest migration (`gridflow_store_sqlite::LATEST_SCHEMA_VERSION`, a new `pub const` checked against the migrator by a unit test) → else `SourceSchema` (the source is never migrated by this tool); (3) back the source up with `vacuum_into` to `<file>.backup-before-postgres-<YYYYMMDDTHHMMSSZ>.db` next to it; (4) `probe(pg_url)`: `NotEmpty` → `TargetNotEmpty` before anything is written to the target; then `PgStore::connect(pg_url)` (creates or completes the schema); check that both engines have the same column names per table → else `Inexact`; (5) `read_all` from SQLite, `copy_all` to PostgreSQL (sessions are counted, not copied); (6) verify: row counts per table equal; PostgreSQL `read_all` equals the SQLite rows table by table (sorted by primary key) → else `Mismatch`; then, with two `AppState`s (one per store, `FixedClock` = today), `json_reports` with `period=year`, `compare=none`, `lang=es` for every fiscal year from the first to the last journal entry date are equal as `serde_json::Value` → else `Mismatch("<report> <year>")`. A `Mismatch` after the commit leaves the data in PostgreSQL: the message says the target must be emptied before trying again and the SQLite file is still the one to use.
  - CLI: `gridflow-api migrate-to-postgres --sqlite <FILE> [--postgres <URL>]`; without `--postgres`, the URL comes from `GRIDFLOW_TARGET_DATABASE_URL` (agent decision 17); neither → usage error. `Command::MigrateToPostgres { sqlite: PathBuf, postgres: Option<String> }`; `UsageError::{MissingSqlite, MissingTarget}`. It prints the progress to stderr and the `MigrationSummary` to stdout, and says sessions were not copied ("every user signs in again with the same password"). `USAGE` documents it.

- [x] **Step 1: Write the failing tests:** unit `tables_follow_foreign_keys` (PostgreSQL, gated like the other PG tests: every foreign key of the migrated schema points to a table earlier in `TABLES` or to its own table, and `TABLES` plus `sessions` is exactly the set of GridFlow tables in both engines); `cells_convert_exactly` (each supported pair; `Real`, `"12a"` into `bigint`, `i64::MAX` into `integer` → `Invalid`); `latest_schema_version_matches_the_migrator`; cli `parse_migrate_args` (flags in either order, missing `--sqlite`, unknown flag, env fallback). API (`crates/api/tests/migrate.rs`; the PostgreSQL ones skip like `engines()` without `GRIDFLOW_TEST_PG_URL` and fail with `GRIDFLOW_REQUIRE_PG=1`): `migrated_reports_are_identical` (the quarter scenario of `scenario_quarter_reports.rs` on a SQLite file plus a logo and a closed period → migrate into a fresh database → the summary counts equal per table, `sessions_skipped` > 0, and an API over the PostgreSQL database answers the nine JSON reports for the scenario's periods with bodies equal to the SQLite API's; the owner logs in there with the same password); `source_file_is_untouched` (SHA-256 of the SQLite file and its `-wal` before and after are equal; the `backup-before-postgres` file exists and opens); `target_not_empty_is_refused` (a migrated target with one user → `TargetNotEmpty`; its rows and `_sqlx_migrations` are unchanged); `outdated_source_is_refused` (a SQLite file migrated only to 10 → `SourceSchema { found: 10, expected: 11 }`, file unchanged); `inexact_value_rolls_back` (a SQLite file with a text value forced into an integer column via a raw connection → `Inexact`, `probe` still answers `EmptyGridFlow`); `not_postgres_is_refused`; `password_never_printed` (the summary and every error `Display` of a run with `postgres://u:secret@…` do not contain `secret`).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` (PG URL set) → pass. Run the CLI once by hand against the Docker PostgreSQL with the Task 33 demo database if it exists, else the scenario file, and paste the summary (password redacted) in the PR.
- [x] **Step 5:** Commit `feat(api): sqlite to postgresql migration tool`.

---

## Part B — The client crate (D2)

### Task 11: Client core: errors, URL rule, version check, auth

**Files:**
- Create: `crates/client/Cargo.toml`, `crates/client/src/{lib,error,url,version,auth}.rs`, `crates/client/tests/common/mod.rs`, `crates/client/tests/auth.rs`
- Modify: workspace `Cargo.toml` (member), `reqwest` features in the client (`json`, `query`, `rustls-no-provider`)

**Interfaces:**
- Consumes: Task 7 types; `gridflow_api::{build_router, serve, AppState}` (dev, for tests).
- Produces:
  - `pub fn parse_server_url(text: &str) -> Result<Url, ClientError>`: trims; no scheme → `https://`; `https` any host; `http` only for `localhost`, `127.0.0.1`, `::1` (else `InsecureUrl`); other schemes, a query or a fragment → `InvalidUrl`; the path is normalised to `/`.
  - `#[derive(Clone)] pub struct ApiClient` (a `reqwest::Client` with connect timeout 5 s and request timeout 30 s, the base URL, and the token in an `Arc<RwLock<Option<String>>>`); `ApiClient::new(base: Url) -> Result<ApiClient, ClientError>` (installs the ring rustls provider as `fx/banxico.rs` does); `set_token(&self, token: Option<String>)`; `token(&self) -> Option<String>`.
  - `pub enum ClientError { Api { status: u16, code: String, message: String }, Unauthenticated, Busy { retry_after: Option<u64> }, Timeout, Network(String), InsecureUrl, InvalidUrl(String), Decode(String), File(String) }` with `code(&self) -> &str` (`"unauthenticated"`, `"server_busy"`, `"timeout"`, `"network"`, `"file"`, …). `File` is a file on this computer that could not be written, such as a backup being saved. A `401` is `Unauthenticated`, except on `POST /auth/login`, where it stays `Api { code: "invalid_credentials" }`; a non-JSON or non-GridFlow body is `Decode`.
  - `pub const MIN_SCHEMA_VERSION: i64 = 11;` `pub enum Compatibility { Compatible, UpdateServer { server: String, app: String }, UpdateApp { server: String, app: String } }`; `pub fn check_compatibility(app_version: &str, health: &HealthResponse) -> Compatibility` (agent decision 6: `0.x` → same minor; `≥ 1` → same major and server minor ≥ app minor; schema below the minimum → `UpdateServer`).
  - `auth.rs`: `health() -> HealthResponse`, `setup(&SetupRequest) -> SetupResponse`, `login(username, password) -> LoginResponse` (stores the token), `logout()` (clears it even when the server answers 401), `me() -> MeResponse`, `sessions() -> SessionsResponse`, `revoke_session(id: Uuid)`.
  - `tests/common::spawn_api() -> TestServer { url: Url, _dir: TempDir }` (SQLite file in a temp dir, `127.0.0.1:0`).

- [x] **Step 1: Write the failing tests:** unit `server_url_rules` (`"gridflow.example.com"` → `https://gridflow.example.com/`; `"http://example.com"` → `InsecureUrl`; `"http://localhost:8080"`, `"http://127.0.0.1"`, `"http://[::1]:9"` → ok; `"ftp://x"` → `InvalidUrl`); `compatibility_rules` (app 0.3.0 vs server 0.3.4 → Compatible; 0.2.9 → UpdateServer; 0.4.0 → UpdateApp; schema 10 → UpdateServer; app 1.2.0 vs 1.5.0 → Compatible; vs 1.1.0 → UpdateServer; vs 2.0.0 → UpdateApp); integration `health_reports_this_workspace_version_as_compatible`; `setup_login_me_logout`; `wrong_password_is_invalid_credentials` (login's 401 → `Api { status: 401, code: "invalid_credentials" }`; every other 401 → `Unauthenticated`); `revoked_token_is_unauthenticated`; `unreachable_server_fails_fast` (a closed port → `Network` in under 6 s); `a_web_page_is_not_gridflow` (an axum stub answering HTML on `/api/v1/health` → `Decode`).
- [x] **Step 2:** `cargo test -p gridflow-client` → fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(client): typed api client core, url rule and version check`.

---

### Task 12: Client: catalogs, operations, settings and users

**Files:**
- Create: `crates/client/src/{catalog,admin,ops}.rs`, `crates/client/tests/endpoints.rs`

**Interfaces:**
- Consumes: Task 11; Tasks 8 and 9 (backup and session routes).
- Produces (`impl ApiClient`, one method per route, the API's own request and response types):
  - `catalog.rs`: `categories()`, `create_category(&CreateCategoryRequest)`, `update_category(Uuid, &UpdateCategoryRequest)`; the same three for contacts and money accounts; `products()`, `create_product`, `update_product`, `serials(Uuid, &SerialsQuery) -> SerialsResponse`.
  - `admin.rs`: `settings() -> SettingsDto`, `update_settings(&UpdateSettingsRequest) -> SettingsDto`, `business_profile() -> BusinessProfileDto`, `update_business_profile(&UpdateBusinessProfileRequest)`, `logo() -> Option<LogoFile { media_type: String, bytes: Vec<u8> }>` (404 → `None`), `put_logo(media_type: &str, bytes: Vec<u8>)`, `delete_logo()`, `users()`, `create_user`, `update_user(Uuid, &UpdateUserRequest)`, `set_password(Uuid, &SetPasswordRequest)`, `close_period(&ClosePeriodRequest) -> ClosePeriodResponse`.
  - `admin.rs`, owner tools (Tasks 8 and 9): `all_sessions() -> AllSessionsResponse` (`GET /sessions`), `revoke_any_session(id: Uuid) -> Result<(), ClientError>` (`DELETE /sessions/{id}`), and `backup(lang: Option<Lang>, dest: &Path) -> Result<BackupSaved, ClientError>` with `pub struct BackupSaved { pub file_name: String, pub bytes: u64 }`: streams the body to `<dest>.part` chunk by chunk (never the whole file in memory), renames it to `dest` when complete and removes the `.part` on any error; timeout 600 s; `409 backup_not_supported` stays `Api { status: 409, code: "backup_not_supported", .. }` so the app can show the `pg_dump` text.
  - `ops.rs` (each posting returns `PostedOperationResponse`): `purchase`, `sale`, `customer_return`, `supplier_return`, `sale_discount`, `purchase_discount`, `expense`, `inventory_adjustment`, `fixed_asset(&AssetPurchaseRequest)`, `collection(&SettlementRequest)`, `payment`, `transfer`, `owner_contribution`, `owner_withdrawal`, `opening`, `cancel_operation(Uuid, &CancelRequest)`; plus `fixed_assets() -> FixedAssetsResponse`, `dispose_fixed_asset(Uuid, &DisposalRequest) -> DisposalResponse`, `operations(&OperationsQuery) -> OperationsResponse`, `operation(Uuid) -> OperationResponse`, `open_items(&OpenItemsQuery) -> OpenItemsResponse`, `suggested_rate(&SuggestedRateQuery) -> SuggestedRateResponse`.

- [x] **Step 1: Write the failing tests** (one shared server per test, SQLite): `catalog_round_trip` (create and update one of each; list shows them); `credit_sale_then_collection` (product, purchase, credit sale, `open_items(receivable, open)` has it, collection clears it); `cancel_and_list_operations_pages` (`limit` 2 over 5 operations walks `next_cursor` to the end); `settings_and_logo` (PATCH `vat_rates_bp`; PNG logo put, get, delete → `None`); `users_and_password_reset` (create a bookkeeper, reset their password, old token → `Unauthenticated`); `owner_lists_and_closes_any_session` (owner and bookkeeper logged in; `all_sessions` has both; `revoke_any_session` on the bookkeeper's → their client gets `Unauthenticated`); `bookkeeper_gets_forbidden_on_owner_tools` (`all_sessions`, `revoke_any_session`, `backup` → `Api { status: 403, code: "forbidden" }`, no file written); `backup_streams_to_a_file` (the saved file starts with `SQLite format 3\0`, `file_name` is `gridflow-respaldo-<today>.db`, no `.part` left); `conflict_codes_reach_the_caller` (sale without stock → `Api { status: 409, code: "insufficient_stock" }`).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(client): catalog, operation, settings and user endpoints`.

---

### Task 13: Client: reports and downloads

**Files:**
- Create: `crates/client/src/reports.rs`, `crates/client/tests/reports.rs`
- Modify: `crates/client/src/lib.rs` (modules, exports, the `ApiClient::new` timeout note), `crates/client/src/admin.rs`; create `crates/client/src/disposition.rs` (`attachment_name`, moved from `admin.rs`, now keeping only the file-name component so a hostile `Content-Disposition` cannot name a path); `crates/client/tests/common/mod.rs` (`spawn_api_with`, `owner`, `req`), `crates/client/tests/endpoints.rs`

**Interfaces:**
- Consumes: Task 11; report types of `routes/reports.rs`; `ReportQuery`.
- Produces:
  - `tests/common::spawn_api_with(limiter: RenderLimiter) -> TestServer` (Task 11's helper with a chosen limiter).
  - JSON: `income_statement(&ReportQuery) -> IncomeStatementReport`, `expenses_report -> ExpensesReport`, `sales_report -> SalesReport`, `vat_report -> VatReport`, `inventory_report -> InventoryReport`, `receivables_report` / `payables_report -> OpenItemsReport`, `money_accounts_report -> MoneyAccountsReport`, `fixed_assets_report -> FixedAssetsReport`.
  - `pub enum ReportFile { IncomeStatement, Expenses, Sales, Inventory, Vat, Receivables, Payables, MoneyAccounts, FixedAssets, Package }` with `pdf_path(self) -> &'static str`.
  - `pub struct Download { pub file_name: String, pub media_type: String, pub bytes: Vec<u8> }`; `download_pdf(ReportFile, &ReportQuery) -> Download` and `sankey_png(&ReportQuery, scale: u32) -> Download` (timeout 120 s; `file_name` from `Content-Disposition`, else `"<report>.pdf"`/`"sankey.png"`); `503` → `Busy { retry_after }`.

- [x] **Step 1: Write the failing tests:** `every_json_report_decodes` (a month with a sale, an expense and a receivable; the nine calls succeed; revenue equals the sale subtotal); `pdf_download_has_name_and_magic` (es → `estado-de-resultados-YYYY-MM.pdf`, bytes start with `%PDF`); `png_download` (PNG signature); `busy_maps_to_retry_after` (server built with a held `RenderLimiter` → `Busy { retry_after: Some(5) }`).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(client): report json and file downloads`.

---

## Part C — Desktop foundations

### Task 14: Amount text in core (D6)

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

- [x] **Step 1: Write the failing tests:** `parses_what_people_type` (MXN: `" 1234 "` → 123 400; `"$1,234.5"` → 123 450; `"0.05"` → 5; `"1,234,567.89"` → 123 456 789; JPY `"1,235"` → 1 235); `refuses_ambiguous_text` (`"1.234,56"`, `"1,23"`, `"12,34.5"`, `"1..2"`, `"abc"`, `"1 234"` → `InvalidFormat`; `""` → `Empty`; MXN `"1.234"` → `TooManyDecimals { max: 2 }`; JPY `"1.5"` → `TooManyDecimals { max: 0 }`); `sign_rules` (`"-5"` with `Positive` → `Negative`; `"0"` with `Positive` → `Zero`; `"-5"` with `Any` → −500); `huge_amounts_are_refused` (20 digits → `TooLarge`); `format_round_trips` (for a list of values, `parse_amount(format_amount(v))` = v); `percents`.
- [x] **Step 2:** `cargo test -p gridflow-core` → fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(core): parse and format typed amounts and percents`.

---

### Task 15: Desktop crate skeleton, renderer, fonts, About, translations and Linux CI (D1, D4)

**Files:**
- Create: `crates/desktop/{Cargo.toml,build.rs}`, `crates/desktop/src/{main,lib}.rs`, `crates/desktop/ui/{app,theme,messages}.slint`, `crates/desktop/ui/screens/about.slint`, `crates/desktop/lang/es/LC_MESSAGES/gridflow-desktop.po`, `crates/desktop/tests/{ui.rs,ui/common.rs,ui/about.rs,ui/i18n.rs}`, `crates/desktop/tests/i18n.rs` (plain `.po` scan only), `scripts/linux-deps.sh`, `docker/ci.Dockerfile`
- Modify: workspace `Cargo.toml` (member), `.github/workflows/ci.yml` (`lint` and `test-linux` run `bash scripts/linux-deps.sh` first), `docker-compose.ci.yml` (`build: docker/ci.Dockerfile` instead of `image:`), `README.md`, `README.es.md` (Slint licence and credit)

**Interfaces:**
- Produces:
  - Package `gridflow-desktop`, binary `gridflow`; `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`.
  - `build.rs`: `slint_build::compile_with_config("ui/app.slint", CompilerConfiguration::new().with_bundled_translations("lang"))`.
  - `ui/theme.slint`: `import "../../../assets/fonts/Inter-Regular.ttf"` (and the other three weights); `export global Theme` with the fixed colours, spacing and `brand-primary/secondary/accent` (in-out, set from the business profile).
  - `ui/messages.slint`: `export global Messages { pure public function error-text(code: string, fallback: string) -> string; pure public function warning-text(code: string, fallback: string) -> string; }` (starts with the codes `network`, `timeout`, `server_busy`, `unauthenticated`, `forbidden`, `file`; later tasks add theirs).
  - `ui/app.slint`: `AppWindow` with `min-width: 1280px; min-height: 720px` (the minimum window size the owner accepted).
  - `ui/screens/about.slint`: `AboutWindow` with the app name, version, the data and preferences folders, the licences line, and `AboutSlint {}` (§11).
  - `pub fn renderer_choice(software_pref: bool, env: Option<&str>) -> RendererChoice` (`enum RendererChoice { FemtoVgThenSoftware, Software }`; env `GRIDFLOW_RENDERER=software` or the pref → `Software`) and `pub fn select_backend(choice: RendererChoice) -> Result<(), slint::PlatformError>` (`BackendSelector::new().backend_name("winit")` with renderer `femtovg`; on error, `software`).
  - `pub fn set_language(code: &str)` → `slint::select_bundled_translation` (`"es"` or `""` for English).
  - `tests/ui/common.rs`: `init()` (`i_slint_backend_testing::init_integration_test_with_system_time()` once per thread), `run_until(cond: impl Fn() -> bool, timeout: Duration)` (a 10 ms `slint::Timer` polls `cond` and calls `slint::quit_event_loop`; panics on timeout), `button(app, label) -> ElementHandle`, `click(app, label)`, `type_into(app, label, text)`, `text_of(app, label) -> String`.
  - `scripts/linux-deps.sh`: `apt-get install -y --no-install-recommends` of the packages the build needs. Start from Slint's documented list (`pkg-config libfontconfig1-dev libxkbcommon-dev`); build `gridflow-desktop` in a clean `rust:1.100.1-bookworm` container and keep exactly what the build asks for, one comment per package.

- [x] **Step 1: Write the failing tests:** `tests/ui/about.rs::about_shows_made_with_slint` (testing backend: `AboutWindow` has an element of type `AboutSlint` and the version text equals `env!("CARGO_PKG_VERSION")`); `renderer_choice_rules`; `tests/i18n.rs::po_translates_every_tr_string` (scan `ui/**/*.slint` for `@tr("…")` msgids, including `{}` placeholders and escaped quotes; every msgid has a non-empty `msgstr` in the es `.po` with the same placeholders); `tests/ui/i18n.rs::spanish_is_selected_at_runtime` (testing backend: after `set_language("es")`, `Messages.error-text("network", "")` is the Spanish text; after `set_language("en")`, the English one).
- [x] **Step 2:** `cargo test -p gridflow-desktop` → fail. **Step 3:** implement.
- [x] **Step 4:** `cargo test -p gridflow-desktop` → pass; `bash scripts/ci.sh lint` → pass; Docker CI → exit 0.
- [x] **Step 5: Measure the CI impact.** Record in the PR: the cold and warm `cargo build -p gridflow-desktop` times, the `test-linux` and `lint` job times before (last `develop` run) and after, and the Docker CI warm time. If warm `test-linux` exceeds 12 minutes, stop and report to the owner before merging.
- [x] **Step 6:** Commit `feat(desktop): slint app skeleton, about window and linux ci packages`.

---

### Task 16: Paths, single instance and preferences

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

- [x] **Step 1: Write the failing tests:** `prefs_round_trip`; `corrupt_prefs_are_set_aside` (`"{not json"` → defaults, `prefs.json.bad` exists); `a_second_lock_fails` (`AlreadyRunning` while the first is held; succeeds after drop); `data_dir_with_spaces_and_accents` (`AppPaths::at(tmp.join("José Pérez/datos"))` → ensure, lock, save and load work); `read_only_dir_is_reported` (Unix only, `#[cfg(unix)]`: mode 0o500 → `NotWritable`); `secret_keys_differ_by_mode`; `initial_language_rules`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): app paths, single instance lock and preferences`.

---

### Task 17: Embedded API for local mode

**Files:**
- Create: `crates/desktop/src/embedded.rs`, `crates/desktop/tests/controllers.rs`, `crates/desktop/tests/controllers/embedded.rs`
- Modify: `crates/store-sqlite/src/lib.rs` (`open_file`), `crates/api/src/config.rs` (`open_sqlite_file`)

**Interfaces:**
- Consumes: `gridflow_api::{AppState, serve, RenderLimiter}`, `SystemClock`, `BanxicoFix`; Task 16 paths.
- Produces:
  - `SqliteStore::open_file(path: &Path) -> Result<SqliteStore, StoreError>`: `SqliteConnectOptions::new().filename(path).create_if_missing(true)` with the same pragmas, pre-migration backup and migrations as `connect` (no URL text, so spaces and accents in the path are safe). `gridflow_api::open_sqlite_file(path) -> Result<Arc<dyn Store>, StoreError>`.
  - `pub struct EmbeddedApi { addr: SocketAddr, shutdown: Option<oneshot::Sender<()>>, task: JoinHandle<io::Result<()>> }`; `pub struct BanxicoConfig { pub token: String, pub url: String }` (`url` defaults to `gridflow_api::fx::DEFAULT_BANXICO_URL`); `EmbeddedApi::start(database: &Path, banxico: Option<BanxicoConfig>) -> Result<EmbeddedApi, EmbedError>` binds `127.0.0.1:0` (never another address), builds `AppState` with `SystemClock` and `RenderLimiter::default()`; `base_url(&self) -> Url`; `stop(self) -> Result<(), EmbedError>` (graceful, waits at most 5 s).
  - `pub enum EmbedError { Database(String), DatabaseTooNew, Bind(String), Stopped(String) }`; a migration-history mismatch from a newer GridFlow maps to `DatabaseTooNew`.

- [x] **Step 1: Write the failing tests:** `embedded_api_answers_health_on_loopback` (`base_url` host is `127.0.0.1`; `ApiClient::health` → `initialized: false`); `database_path_with_spaces_and_accents`; `stop_releases_the_port_and_file` (after `stop`, the port refuses connections and the DB file can be renamed); `newer_database_is_refused` (a DB with an extra row in `_sqlx_migrations`, version 99 → `DatabaseTooNew`, the file is unchanged byte for byte); `two_starts_on_two_files_get_two_ports`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test -p gridflow-desktop -p gridflow-store-sqlite` → pass.
- [x] **Step 5:** Commit `feat(desktop): embedded api for local mode`.

---

### Task 18: Secret store with the D3-B fallback

**Files:**
- Create: `crates/desktop/src/secrets.rs`
- Modify: `crates/desktop/Cargo.toml` (`keyring = "4.2"`, default features)
- Test: unit tests in `secrets.rs`

**Interfaces:**
- Produces:
  - `pub trait SecretStore: Send + Sync { fn get(&self, key: &str) -> Result<Option<String>, SecretError>; fn set(&self, key: &str, value: &str) -> Result<(), SecretError>; fn delete(&self, key: &str) -> Result<(), SecretError>; fn persistent(&self) -> bool; }`.
  - `KeyringStore` (service `"GridFlow"`, account = key; check the 4.2 API in `/open-source-cooperative/keyring-rs/v4.2.0`); `MemoryStore` (a `Mutex<HashMap>`; `persistent() == false`); `pub fn open_secret_store() -> Box<dyn SecretStore>`: probes the keyring once (set, get and delete of `"probe"`); on any failure it returns a `MemoryStore` and logs one warning (D3-B: nothing is written to disk).
  - Keys: `Mode::secret_key()` for sessions; `"banxico-token"` for the Banxico token (agent decision 8).

- [x] **Step 1: Write the failing tests:** `memory_store_round_trip_and_delete`; `fallback_when_the_keyring_fails` (an injected failing backend → `persistent() == false`, values survive in memory); `missing_key_is_none`; `keyring_round_trip` marked `#[ignore]` (runs by hand on Windows, macOS and a Linux desktop; the PR states where it was run).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): os secret store with in-memory fallback`.

---

### Task 19: Startup flow: mode, version check, setup, login, logout (D5)

**Files:**
- Create: `crates/desktop/src/{bridge,controller/mod,controller/startup}.rs`, `crates/desktop/ui/screens/{mode,setup,login,incompatible}.slint`, `crates/desktop/tests/controllers/startup.rs`, `crates/desktop/tests/ui/startup.rs`
- Modify: `crates/desktop/src/main.rs`, `ui/app.slint`, `ui/messages.slint`, the es `.po`

**Interfaces:**
- Consumes: Tasks 11, 16, 17, 18.
- Produces:
  - `bridge.rs`: `pub struct Bridge { rt: tokio::runtime::Runtime }` (multi-thread, 2 workers); `pub fn spawn_ui<T: Send + 'static>(&self, work: impl Future<Output = T> + Send + 'static, done: impl FnOnce(T) + Send + 'static)` (runs `work` on Tokio and `done` through `slint::invoke_from_event_loop`).
  - `pub enum Backend { Local(EmbeddedApi), Remote }`; `pub struct Session { pub client: ApiClient, pub user: UserDto, pub settings: SettingsDto, pub profile: BusinessProfileDto }`.
  - `pub enum StartupState { ChooseMode, Unreachable { message_code: String }, Incompatible(Compatibility), Setup, Login { notice: Option<LoginNotice> }, Ready(Session) }`; `pub enum LoginNotice { NoSecureStore, SessionEnded, PasswordChanged }`.
  - `pub async fn connect(mode: &Mode, secrets: &dyn SecretStore, banxico: Option<BanxicoConfig>) -> (Option<Backend>, ApiClient, StartupState)`: starts the embedded API or parses the remote URL; calls `health`; checks compatibility (local mode is always the same version); `initialized: false` → `Setup`; a stored token that `me()` accepts → `Ready`; else `Login`.
  - `pub async fn setup(client: &ApiClient, form: &SetupForm) -> Result<Session, FormErrors>`, `pub async fn login(client, secrets, mode, username, password) -> Result<Session, ClientError>` (stores the token when `persistent()`), `pub async fn logout(session, secrets, mode)`.
  - `SetupForm { business_name, base_currency, locale, username, display_name, password, password_again }` (strings from the UI); `FormErrors(BTreeMap<&'static str, String>)` keyed by field name with an error code the UI translates.
  - Screens: mode picker (local: default DB or "abrir otra base"; remote: URL), setup, login (shows `LoginNotice`), incompatible ("actualiza la app" / "actualiza el servidor", with both versions). The chosen mode is saved to `Prefs` only after the first successful health check.

- [x] **Step 1: Write the failing tests:** controllers `first_local_start_needs_setup`; `setup_then_login_then_ready`; `remembered_token_skips_login` (`MemoryStore` holds a valid token → `Ready`); `revoked_token_goes_to_login_with_session_ended`; `incompatible_remote_server` (an axum stub whose `/api/v1/health` reports `9.0.0` → `Incompatible(UpdateApp)`); `unreachable_remote_server` (→ `Unreachable { "network" }` within 6 s); `setup_form_errors` (password mismatch, short password, empty business name → field codes, no request sent); UI (testing backend, embedded API in a temp dir) `ui/startup.rs::local_first_run_setup_login_logout` (choose local, fill setup, land on the shell with the business name visible, log out → login screen).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): startup flow with mode picker, setup and login`.

---

### Task 20: Shell: navigation by role, runtime language, errors and session end

**Files:**
- Create: `crates/desktop/ui/screens/shell.slint`, `crates/desktop/ui/widgets/{toast,data_table,money_field,date_field}.slint`, `crates/desktop/tests/ui/shell.rs`
- Modify: `crates/desktop/src/controller/mod.rs`, `ui/app.slint`, `ui/messages.slint`, the es `.po`

**Interfaces:**
- Consumes: Task 19 (`Session`, `Bridge`), Task 14 (`parse_amount`).
- Produces:
  - `pub enum Screen { Dashboard, Sales, Purchases, Expenses, Settlements, MoneyAccounts, Products, Contacts, Categories, FixedAssets, Adjustments, Opening, Operations, Reports, Settings, Users }`; `pub fn screens_for(role: Role) -> Vec<Screen>` (viewer: Dashboard, Operations, Reports, and read-only lists; bookkeeper: all but Opening, Settings and Users, since the API keeps the opening owner-only; owner: all).
  - `pub fn can_write(role: Role) -> bool`, `pub fn can_administer(role: Role) -> bool`.
  - `pub fn handle_error(error: &ClientError) -> UiError` (`enum UiError { SessionEnded, Message { code: String, fallback: String } }`); every controller result goes through it; `SessionEnded` deletes the stored token and switches to the login screen with `LoginNotice::SessionEnded`.
  - `MoneyField` widget: a `LineEdit` with `in property <string> currency`, `in property <int> minor-units`, `callback edited(string)`, and an error line; parsing happens in Rust (`parse_amount`), never in Slint.
  - `DateField`: a `LineEdit` (`AAAA-MM-DD`) with Slint's `DatePickerPopup`.
  - Header: business name and logo, brand colour (§8.4), user and role, language switch (es/en, saved to `Prefs`, applied with `set_language`), "Mi cuenta" (every role; agent decision 18), "Acerca de", "Cerrar sesión".
  - "Mi cuenta" entry point: a header button that raises `callback open-my-account()` and toggles `AppWindow.my-account-open` (`in-out property <bool>`, forwarded to the shell). `ui/screens/shell.slint` declares the side panel slot, titled "Mi cuenta" and shown while `my-account-open` is true. The slot is empty until Task 31 puts `MyAccountPanel` in it (own sessions, app preferences, the password note).

- [x] **Step 1: Write the failing tests:** controllers `screens_by_role` (viewer has no Sales; bookkeeper has no Settings and no Opening; owner has all 16); `unauthenticated_becomes_session_ended` (and the stored token is deleted from the `MemoryStore`); UI `ui/shell.rs::viewer_sees_no_write_actions` (no "Nueva venta"/"New sale" button for a viewer); `ui/shell.rs::every_role_has_my_account_entry` (an owner, a bookkeeper and a viewer each have a "Mi cuenta"/"My account" header button, and pressing it opens the panel slot); `ui/shell.rs::switch_language_at_runtime` (nav labels change from English to Spanish and back without restarting; the choice is in `Prefs`); `ui/shell.rs::expired_session_returns_to_login` (revoke the token through another client, trigger a refresh → login screen with the session-ended notice).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): app shell, role navigation and runtime language switch`.

---

### Task 21: Contextual help in Spanish and English (§11, D4)

**Files:**
- Create: `crates/desktop/ui/help.slint`, `crates/desktop/ui/widgets/help_button.slint`, `crates/desktop/src/help.rs`
- Modify: the es `.po`
- Test: `crates/desktop/tests/ui/i18n.rs` (testing backend), `crates/desktop/tests/i18n.rs` (plain)

**Interfaces:**
- Produces:
  - `pub enum HelpTopic { Fifo, SpecificIdentification, SerialThreshold, Shrinkage, InventoryAdjustment, GrossProfit, OperatingProfit, NetProfit, Margin, EstimatedIsr, TaxRegime, CashBasisVat, Receivables, Payables, ExchangeDifference, FixRate, FixedAsset, Depreciation, Opening, CancelAndCorrect, PeriodClose, Comparatives, ReadingTheSankey, Roles }` with `ALL` and `key() -> &'static str` (`"fifo"`, …).
  - `help.slint`: `export global Help { pure public function title(key: string) -> string; pure public function body(key: string) -> string; }` (every text `@tr`). Each body answers "¿Qué es esto y cómo afecta mis números?" with a worked example with numbers (§11). The `EstimatedIsr` body says it is an estimate, not the tax owed (§4).
  - `HelpButton { in property <string> topic; }` opens a side panel; each screen places it next to the concept (Tasks 22–31 use these keys).

- [x] **Step 1: Write the failing tests:** `tests/ui/i18n.rs::every_help_topic_has_both_languages` (testing backend: for each `HelpTopic::ALL`, title and body non-empty in en and es, bodies differ between languages, each body contains a digit); `tests/i18n.rs::help_keys_are_unique` (plain).
- [x] **Step 2:** fail. **Step 3:** write the texts. **Step 4:** pass, plus `po_translates_every_tr_string`.
- [x] **Step 5:** Commit `feat(desktop): contextual help for every accounting concept`.

---

## Part D — Screens

Each screen task: a controller with plain Rust view data and form types, its `.slint` screen using the Task 20 widgets, `HelpButton`s for its concepts, `Messages` texts for its error codes, and controller tests against the embedded API (`tests/controllers/<screen>.rs`). Only Tasks 23 and 28 add UI tests.

### Task 22: Catalogs: products, categories, contacts, money accounts

**Files:**
- Create: `crates/desktop/src/controller/catalogs.rs`, `crates/desktop/ui/screens/catalogs.slint`, `crates/desktop/tests/controllers/catalogs.rs`

**Interfaces:**
- Consumes: Task 12 catalog methods.
- Produces: `ProductForm { sku, name, kind, unit, serial_tracked, revenue_category_id, cost_category_id }` → `to_create(&self) -> Result<CreateProductRequest, FormErrors>` and `to_update(&self, current: &ProductDto) -> Result<UpdateProductRequest, FormErrors>` (only changed fields); `CategoryForm`, `ContactForm`, `MoneyAccountForm` likewise; `ProductRow { id, sku, name, kind_label_key, on_hand, serial_tracked, active }`; `list_serials(client, product_id) -> Vec<SerialRow>`. The serial-threshold suggestion (`serial_suggested` warning) shows with `HelpTopic::SerialThreshold`. Money accounts list shows `balance` and `balance_base`.
- As built: `ProductForm` has no `cost_category_id` (dropped per pre-flight ruling F24: the API has no such field) and every form carries `active` (edit only); the signature is `list_serials(client: &ApiClient, product_id: Uuid, base: Currency) -> Result<Vec<SerialRow>, ClientError>` (the base currency formats the cost; errors go through `handle_error`).

- [x] **Step 1: Write the failing tests:** `create_and_edit_each_catalog`; `duplicate_sku_shows_sku_taken` (case-insensitive, `FormErrors["sku"] = "sku_taken"`); `update_sends_only_changed_fields`; `inactive_items_are_listed_apart`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): catalog screens`.

---

### Task 23: Sales and purchases

**Files:**
- Create: `crates/desktop/src/controller/documents.rs`, `crates/desktop/ui/screens/documents.slint`, `crates/desktop/tests/controllers/documents.rs`, `crates/desktop/tests/ui/sale.rs`

**Interfaces:**
- Consumes: Tasks 12, 14; `SettingsDto.vat_rates_bp` (Task 6).
- Produces:
  - `pub struct DocumentForm { pub kind: DocumentKind, pub date: String, pub contact_id: Option<Uuid>, pub currency: String, pub rate: String, pub memo: String, pub payment: PaymentForm, pub lines: Vec<LineForm> }`, `enum DocumentKind { Sale, Purchase }`, `LineForm { product_id: Option<Uuid>, quantity: String, unit_price: String, tax: TaxChoice, serials: Vec<String> }`, `enum TaxChoice { Rate(u32), Exempt }`, `enum PaymentForm { Credit { due_date: String }, Cash { money_account_id: Option<Uuid>, amount: String } }`.
  - `DocumentForm::to_sale(&self, base: Currency) -> Result<SaleRequest, FormErrors>` / `to_purchase(..) -> Result<PurchaseRequest, FormErrors>` (amounts via `parse_amount` in the document currency; rate via `ExchangeRate::parse`, required only for a foreign currency; errors keyed `"lines[2].unit_price"`); `totals(&self) -> Result<DocumentTotals { subtotal, tax, total }, FormErrors>` for the live preview, computed with `gridflow_core::tax::TaxLine` per line, the same rule as the API.
  - `suggest_rate(client, currency, date) -> Option<String>` (`409 fx_source_disabled` → `None`, the field stays editable, §7.2).
  - After posting, warnings (`negative_balance`, `rate_deviation`, `serial_suggested`) show as toasts with `Messages.warning-text`.
- As built: `FormErrors` keys are `String`s (`"lines[2].unit_price"`, `"payment.money_account_id"`); `post_document(client, &DocumentForm, base: Currency, products: &[ProductDto]) -> Result<PostedDocument { operation_id, totals, warnings }, PostError>` adds the serial rules (`DocumentForm::check_products`) and puts an API `409`/`422` on the line it names; `warning_notes(warnings, products, accounts) -> Vec<WarningNote { code, detail, help_topic }>`; the screens list their latest 20 documents with `recent_documents` and `operation_rows` (for Task 27 to reuse). Sales and purchases never raise `rate_deviation` (only settlements and transfers do, Task 25), so its toast is tested through `warning_notes`.
- [x] **Step 1: Write the failing tests:** controllers `cash_sale_posts_exact_cents` (2 × "1,500.00" at 16 % → subtotal 300 000, tax 48 000, total 348 000, equal to the API's operation totals); `usd_purchase_needs_a_rate`; `serial_product_needs_one_serial_per_unit`; `insufficient_stock_shows_the_api_message` (`insufficient_stock` → line error); `rate_deviation_warning_is_shown`; `exempt_line_has_no_tax`; UI `ui/sale.rs::record_cash_sale_and_see_it_listed` (type 2 × "1,500.00" at 16 %, the preview total reads `3,480.00`, post, the sale appears in the operations list).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): sale and purchase screens`.

---

### Task 24: Expenses, returns and discounts

**Files:**
- Modify: `crates/desktop/src/controller/documents.rs`, `crates/desktop/ui/screens/documents.slint`
- Test: `crates/desktop/tests/controllers/documents.rs`

**Interfaces:**
- Consumes: Task 23 forms.
- Produces: `ExpenseForm` → `ExpenseRequest` (category per line, cash or credit; ISR paid goes to the `IncomeTax` category, with `HelpTopic::EstimatedIsr` explaining the difference); `ReturnForm { source_operation_id, lines: Vec<ReturnLineForm { source_line_id, quantity, serials }> }` → `CustomerReturnRequest` / `SupplierReturnRequest`, prefilled from `OperationDetailDto` of the source (only its product lines, with the quantity still returnable); `DiscountForm` → `DiscountRequest`.
- As built: the expense screen reuses the document screen (`DocumentKind::Expense`; the categories offered are `expense_categories`, and an ISR note with `HelpTopic::EstimatedIsr` stands above the lines); `post_expense(client, &ExpenseForm, base, accounts)`. A return or a discount starts from a highlighted row of "Latest sales/purchases" and takes the place of the document form (`Credits` global). `ReturnLineForm` uses `source_line_no: i32` (the API's key, there is no line id) and also carries `description`, `serial_tracked`, `sold` and `returnable`; the returned quantities come from the source's active returns (`returned_quantities`: operations of the return kind whose `related_id` is the source), as the API does not expose them. `prefill_return(client, id, products, date)`, `prefill_discount(client, id, date)`, `post_return(client, &ReturnForm)`, `post_discount(client, &DiscountForm)`; a refusal carries its help topic under `form_help` (`error_help`). `DocumentForm::to_sale`/`to_purchase` and `post_document` also take the money accounts, so a cash amount is read in its account's currency. Carried from the Task 23 review: a refusal arriving after the screen was left is a toast; the warnings and the error toast stack in one bottom layout of the shell; the stale suggested-rate guard is `RateGuard` (tested against a local Banxico stub); the `serial_suggested` toast names the product.
- [x] **Step 1: Write the failing tests:** `expense_on_credit_creates_a_payable`; `customer_return_prefills_from_the_sale`; `return_dated_before_the_sale_is_refused` (`422` message shown on the date field); `purchase_discount_posts`; `layer_consumed_supplier_return_explains_adjustment` (`409 layer_consumed` → message pointing to inventory adjustments).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): expense, return and discount screens`.

---

### Task 25: Collections, payments, transfers and owner movements

**Files:**
- Create: `crates/desktop/src/controller/settlements.rs`, `crates/desktop/ui/screens/settlements.slint`, `crates/desktop/tests/controllers/settlements.rs`

**Interfaces:**
- Consumes: Task 12 (`open_items`, `collection`, `payment`, `transfer`, `owner_contribution`, `owner_withdrawal`).
- Produces: `SettlementForm { kind: OpenItemKind, date, money_account_id, account_amount, rate, allocations: Vec<AllocationForm { open_item_id, amount }> }` → `SettlementRequest`; `open_item_rows(client, kind) -> Vec<OpenItemRow { id, document_date, contact, currency, outstanding, due_date }>`; "pay in full" fills each allocation with its outstanding; `TransferForm`, `OwnerMovementForm`. `HelpTopic::{Receivables, Payables, ExchangeDifference, CashBasisVat}` beside the form.
- As built: `SettlementForm` also carries `memo`, and `to_request(base, accounts, rows)` reads each allocation in its item's currency and only applies the API's own rules (an account in the items' currency moves exactly the allocated sum, blank meaning that sum, and takes a rate when foreign; a base-currency account paying foreign items needs the base amount and takes no rate; no client-side conversion check, as the API has none). `open_item_rows` joins `contacts()` by id and takes the document dates from the active operations listed a page of 500 at a time until all are found (the API filters by one kind only, and payables come from several). `OwnerMovementForm { direction: OwnerDirection, date, money_account_id, amount, rate, memo }`; `post_settlement`, `post_transfer`, `post_owner_movement` return `PostedDocument`/`PostError` like Task 24, and the `422` of a date before the settled document lands on the date by matching the API's message (no dedicated code yet). One screen (`Settlements` global) picks the movement from a drop-down; its Post action sits in a sticky footer, checked at 1280 × 720 by `ui/settlements.rs`. `rate_deviation` and `negative_balance` (also after an owner withdrawal) show as toasts.
- [x] **Step 1: Write the failing tests:** `collect_two_invoices_partially`; `usd_payment_from_mxn_account_shows_rate_deviation_on_typo`; `payment_before_invoice_date_422_on_date`; `transfer_between_currencies`; `owner_withdrawal_below_zero_warns`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): collections, payments and money movement screens`.

---

### Task 26: Inventory adjustments, fixed assets and the opening

**Files:**
- Create: `crates/desktop/src/controller/assets.rs`, `crates/desktop/ui/screens/assets.slint`, `crates/desktop/tests/controllers/assets.rs`

**Interfaces:**
- Consumes: Task 12 (`inventory_adjustment`, `fixed_asset`, `fixed_assets`, `dispose_fixed_asset`, `opening`).
- Produces: `AdjustmentForm { date, kind: AdjustmentKind (shrinkage | count), direction, lines }` → `AdjustmentRequest` (shrinkage is the "merma" screen, `HelpTopic::Shrinkage`, §7.6); `AssetForm` → `AssetPurchaseRequest` (category picks the suggested annual rate shown as a percent, editable, `HelpTopic::Depreciation`); `DisposalForm` → `DisposalRequest`; `OpeningForm { date, money: Vec<…>, stock: Vec<…>, open_items: Vec<…>, assets: Vec<…> }` → `OpeningRequest` as a four-step wizard; `opening_exists` → the wizard explains it can only be redone before any other operation (§7.7).
- As built: `AdjustmentKind`/`AdjustmentDirection` are the API's own enums; the form's kind and direction apply to every line (shrinkage always goes out), `AdjustmentForm::to_request(base, products)` and `post_adjustment(client, &form, base, products) -> PostedAdjustment { operation_id, cost_base, value_base, warnings }` (the API's FIFO cost of what left, an `insufficient_stock` lands on its line). `suggested_rate(category)` formats `AssetCategory::default_rate_bp` (core, the API's default); `AssetForm` reuses the purchase header checks and `post_asset` returns `PostedDocument`. `DisposalForm { asset_id, date, memo, sold, money_account_id, price, tax }` → `(Uuid, DisposalRequest)`; `post_disposal` returns `PostedDisposal { operation_id, gain_or_loss, depreciation_months, warnings }`, the gain or loss read from the entry the API posted (`gain_or_loss`: Other income credit minus Other expenses debit). `OpeningForm` also carries `memo`; its lines are `OpeningMoneyForm`, `OpeningStockForm` (a total cost; serial units share it evenly), `OpeningItemForm { kind, … }` (receivables and payables in one list) and `OpeningAssetForm`; blank lines are skipped, errors are keyed `money[i]`, `stock[i]`, `open_items[i]`, `assets[i]`. `default_opening_date(closed_through, today)`: the last day of the previous month while no period is closed, otherwise none (the date is asked for). `post_opening` puts `opening_exists` under `form` with `form_help = opening`. Three screens in `assets.slint` (globals `Adjustments`, `FixedAssets`, `OpeningWizard`): the opening is owner-only (`can_administer`, the API's `OwnerOnly`), adjustments and asset forms follow `can_write`, a viewer sees the asset list only; every primary action, and the wizard's Back/Next/Post/Add line, sit in a sticky footer, checked at 1280 × 720 by `ui/assets.rs`.
- [x] **Step 1: Write the failing tests:** `shrinkage_takes_fifo_cost`; `asset_with_suggested_rate`; `dispose_sold_asset_shows_gain_or_loss`; `opening_with_all_four_parts`; `second_opening_shows_opening_exists`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): inventory adjustment, fixed asset and opening screens`.

---

### Task 27: Operations: list, detail, cancel and "Corregir" (§7.7)

**Files:**
- Create: `crates/desktop/src/controller/operations.rs`, `crates/desktop/ui/screens/operations.slint`, `crates/desktop/tests/controllers/operations.rs`

**Interfaces:**
- Consumes: Task 12 (`operations`, `operation`, `cancel_operation`), Tasks 23–26 forms.
- Produces: `OperationsPage { rows: Vec<OperationRow>, next_cursor: Option<String> }`; `OperationsFilter { kind: Option<OperationKind>, from: String, to: String, status: Option<OperationStatus>, contact_id: Option<Uuid> }` → `OperationsQuery`; `load_page(client, filter: &OperationsFilter, cursor: Option<String>) -> OperationsPage` (`limit` 100; "cargar más" follows `next_cursor`); `OperationDetailView` from `OperationDetailDto` (lines, settlements, money movements, journal entry shown read-only as "Asientos generados"); `cancel(client, id, date) -> PostedOperationResponse`; `correct(client, detail) -> CorrectionDraft` = cancel, then a prefilled form of the same kind (`DocumentForm::from_operation(&OperationDetailDto)`, `ExpenseForm::from_operation`, …). When the original date is in a closed period, the cancel date defaults to today and the screen says why (§7.7).
- As built: `load_page(client, &filter, cursor) -> Result<OperationsPage, PostError>` (`OperationsFilter::query` checks the dates, `to` before `from` is `date_range`; `PAGE_SIZE` = 100) names the rows' contacts; `OperationRow` gained `kind_key`. `load_operation(client, id) -> LoadedOperation { detail, closed_through, item_currencies, due_date, asset }` also reads the settings, the open items of its side (due date, settled items' currencies) and, for an asset purchase, its asset; `OperationDetailView::new(&loaded, contacts, accounts, categories, base, today)` formats lines, settlements, movements (each in its currency) and the entry (base currency, debits and credits totalled) and computes `blocked` (`already_cancelled`, `not_cancellable`), `correctable`, `period_closed` and `cancel_date` (`max(today, closed_through + 1)` when the original date is closed). `cancel(client, id, date: &str)` and `correct(client, &loaded, date, accounts) -> Correction { cancellation, draft: CorrectionDraft }`: the draft is built before cancelling (a kind with no form refuses with `not_correctable` and cancels nothing) and dated as the cancellation. Forms with `from_operation`: `DocumentForm`, `ExpenseForm`, `AssetForm`, `DisposalForm`, `SettlementForm`, `TransferForm`, `OwnerMovementForm`; openings, adjustments, returns and discounts are cancel-only (serial numbers are not in the detail and are asked again). Refusals put the API code under `form` with `form_help` (`cancel_and_correct`, `period_close`, `inventory_adjustment` for `layer_consumed` as `cancel_layer_consumed`). The screen (`Operations` global) confirms inline before cancelling or correcting, keeps its actions in a sticky footer checked at 1280 × 720 by `ui/operations.rs`, hides them from viewers, and opens the prefilled form on its own screen after a correction: the sidebar is locked while a correction runs (`correcting`), and a corrected form that cannot open yet is kept and opens the next time its screen does; options no longer offered, and a kept rate after a closed period, are named in a warning.
- [x] **Step 1: Write the failing tests:** `pages_follow_the_cursor`; `cancel_in_closed_period_uses_today`; `correct_sale_prefills_every_field` (the form round-trips to an equal `SaleRequest` except the date); `already_cancelled_is_explained`; `has_dependents_is_explained`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): operations list, cancel and correct`.

---

### Task 28: Dashboard: KPIs and the month's Sankey with hover (§8.3)

**Files:**
- Create: `crates/desktop/src/sankey_view.rs`, `crates/desktop/src/controller/dashboard.rs`, `crates/desktop/ui/screens/dashboard.slint`, `crates/desktop/ui/widgets/sankey.slint`, `crates/desktop/tests/controllers/dashboard.rs`, `crates/desktop/tests/ui/dashboard.rs`

**Interfaces:**
- Consumes: `IncomeStatementReport` (Task 13), `layout`, `SankeyGeometry::hit`, `LabelBox` (Tasks 3–4), `format_amount`.
- Produces:
  - `pub struct SankeyScene { pub width: f32, pub height: f32, pub bands: Vec<BandItem { path: String, color: Color, opacity: f32 }>, pub nodes: Vec<NodeItem { x, y, w, h: f32, color: Color }>, pub labels: Vec<LabelItem { x, y: f32, end_anchor: bool, name: String, amount: String, visible: bool }> }`; `SankeyScene::build(report: &IncomeStatementReport, width_px: u32, height_px: u32) -> Result<SankeyScene, ViewError>`: rebuilds a `SankeyModel` from `report.sankey` (`SankeyNodeId::from_key`, kind, column, value; `groups`), runs `layout` with `LayoutOptions { width: w × 100, height: h × 100, ..Default }`, converts centi-px to px. It must use the same `LayoutOptions` the SVG endpoint uses for that size. Colours are the fixed meaning colours (§8.4); names longer than 40 characters are cut with `…` as in the SVG.
  - `SankeyScene::hover(&self, x_px: f32, y_px: f32) -> Option<Tooltip { title: String, amount: String, share_of_revenue: Option<String>, members: Vec<(String, String)> }>` through `geometry.hit((x × 100) as i64, (y × 100) as i64)`; a grouped node lists its members (D7).
  - `sankey.slint`: `SankeyView { in property <[BandItem]> bands; … callback hover(length, length); callback resized(length, length); }`: one `Path` per band with `commands`, `fill`, and `viewbox-x: 0; viewbox-y: 0; viewbox-width/height` = the scene size, so path units are pixels; `Rectangle`s for nodes; `Text`s for visible labels; a `TouchArea` reports `moved` and size changes (the scene is rebuilt on resize, debounced 100 ms by a `slint::Timer`).
  - `dashboard(client, today) -> DashboardView { kpis: Vec<KpiView { label, amount, margin, change, trend }>, scene_report: IncomeStatementReport, notes: Vec<String> }` for `period=month` of today with `compare=previous`. An empty or loss month renders (Review Focus 5). KPI cards use ▲/▼ with green when better and red when worse; `HelpButton`s for gross, operating and net profit, margin and the Sankey.
- [x] **Step 1: Write the failing tests:** `scene_paths_equal_the_api_svg` (same month, 1200 × 600: the scene's band paths, in order, equal the `d` attributes of `GET /reports/income-statement/sankey.svg?…&width=1200&height=600`, §4); `hover_names_node_and_band`; `hover_on_others_lists_members`; `loss_month_has_a_red_net_loss_node`; `empty_month_has_no_bands_and_a_message`; `crowded_month_labels_do_not_overlap` (the visible labels respect `label_height`); `long_names_are_cut` (a 200-character category with emoji → a 40-character label ending in `…`); UI `ui/dashboard.rs::dashboard_shows_kpis_and_hover_tooltip` (after a sale, the revenue KPI shows the amount; a synthetic pointer move over the NetProfit node shows its tooltip).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): dashboard with kpis and interactive sankey`.

---

### Task 29: Reports: view and download

**Files:**
- Create: `crates/desktop/src/{files,controller/reports}.rs`, `crates/desktop/ui/screens/reports.slint`, `crates/desktop/tests/controllers/reports.rs`
- Modify: `crates/desktop/Cargo.toml` (`rfd = { version = "0.18", default-features = false, features = ["xdg-portal"] }`)

**Interfaces:**
- Consumes: Task 13, Task 28 (`SankeyScene` for the income statement tab).
- Produces:
  - `pub trait FilePicker: Send + Sync { fn save(&self, suggested_name: &str) -> Option<PathBuf>; fn open_image(&self) -> Option<PathBuf>; }`, `RfdPicker` (native dialogs; agent decision 7), `FakePicker` (tests: returns a preset path).
  - `PeriodForm { kind: PeriodKind, year, month, quarter, from, to, compare: Compare, lang: Option<Lang>, as_of }` → `to_query(&self) -> Result<ReportQuery, FormErrors>` (the same rules as the API, so errors show before the request).
  - `ReportView` per report (tables of rows with formatted amounts; comparatives with change and trend; the API's notes as translated text; every category listed, also those grouped in the Sankey, D7).
  - `download(client, picker, file: ReportFile, query) -> Result<Option<PathBuf>, UiError>` and `download_sankey_png(..)`: writes the bytes to the picked path (`None` when cancelled); `server_busy` shows the retry message (agent decision 2).
- [x] **Step 1: Write the failing tests:** `period_form_rules` (quarter 5, month without year, custom over 5 years → field errors; no request sent); `each_report_view_builds` (the nine reports for a seeded month); `pdf_saved_where_the_user_chose` (`FakePicker` → the file starts with `%PDF`); `cancelled_save_writes_nothing`; `busy_server_shows_retry`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): report screens with pdf and png download`.

---

### Task 30: Settings I: business, brand, logo, currency, taxes, regime and exchange rate

**Files:**
- Create: `crates/desktop/src/controller/settings.rs`, `crates/desktop/ui/screens/settings.slint`, `crates/desktop/tests/controllers/settings.rs`

**Interfaces:**
- Consumes: Tasks 6, 12, 18, 29 (`FilePicker::open_image`), 17 (`EmbeddedApi`).
- Produces:
  - `BusinessForm` → `UpdateBusinessProfileRequest` + `UpdateSettingsRequest { business_name }`; colours as `#RRGGBB` with a live preview of the header (§8.4); the logo picked from disk (PNG, JPG, SVG; > 1 MiB refused before upload) → `put_logo`; "quitar logo" → `delete_logo`.
  - Base currency shown read-only with the reason ("no se puede cambiar"); `serial_threshold` as an amount (`HelpTopic::SerialThreshold`).
  - `TaxesForm { vat_rates: Vec<String> }` → `vat_rates_bp` via `parse_percent_bp` (`HelpTopic::CashBasisVat`).
  - `RegimeForm { regime, rate, basis }` → `TaxRegimeDto` (presets of §18 item 10; `HelpTopic::{TaxRegime, EstimatedIsr}`), plus `fiscal_year_start_month` and `report_language`.
  - Exchange rate: local mode → a Banxico token field saved with `SecretStore::set("banxico-token")`; saving restarts the embedded API (`EmbeddedApi::stop` then `start` with a `BanxicoConfig`; the client's base URL is updated) and a "probar" button calls `suggested_rate(USD, today)`. Remote mode → read-only text "lo configura el servidor" with the result of the same probe (`fx_source_disabled` → "desactivado").
- [x] **Step 1: Write the failing tests:** `profile_and_colours_round_trip`; `bad_colour_is_a_field_error`; `oversize_logo_refused_before_upload`; `vat_rates_from_percent_text` (`["16", "8", "0"]` → `[1600, 800, 0]`; `"16.555"` → field error); `resico_on_usd_business_shows_the_api_message`; `banxico_token_restarts_the_embedded_api` (a `BanxicoConfig` whose `url` is a local axum stub of the SIE series: after saving, the API runs on a new port and `suggested_rate(USD, today)` returns the stub's rate instead of `fx_source_disabled`).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): business, tax and exchange-rate settings`.

---

### Task 31: Settings II: period close, users, owner password reset (§18 item 3), "Mi cuenta" panel

**Files:**
- Create: `crates/desktop/src/controller/users.rs`, `crates/desktop/ui/screens/users.slint`, `crates/desktop/tests/controllers/users.rs`, `crates/desktop/src/controller/my_account.rs`, `crates/desktop/ui/screens/my_account.slint`, `crates/desktop/tests/controllers/my_account.rs`
- Modify: `crates/desktop/src/controller/settings.rs`, `crates/desktop/ui/screens/settings.slint`, `crates/desktop/ui/screens/shell.slint` (the "Mi cuenta" slot declared there by Task 20, bound to `AppWindow.my-account-open`, gets `MyAccountPanel`), `ui/messages.slint`, the es `.po`

**Interfaces:**
- Consumes: Task 11 (`sessions`, `revoke_session`), Task 12 (`close_period`, `users`, `create_user`, `update_user`, `set_password`), Task 16 (`Prefs`, `Mode`, `AppPaths`), Task 18 (`SecretStore`), Task 19 (`Session`, `StartupState`, `LoginNotice`, `logout`), Task 20 (the "Mi cuenta" header button and the panel slot in `shell.slint`, `screens_for`, `can_administer`, `handle_error`).
- Produces:
  - `ClosePeriodForm { through: String }` → `ClosePeriodRequest`; the screen shows `closed_through`, explains with `HelpTopic::PeriodClose` that the close cannot be undone, and asks for confirmation by typing the month name.
  - `UserForm` → `CreateUserRequest` (password twice, 10–128 characters); role and active toggles → `UpdateUserRequest`; `last_owner` explained.
  - `PasswordResetForm { user_id, password, password_again }` → `SetPasswordRequest` (the owner-password-reset screen of §18 item 3: an owner sets a new password for any user, another owner included). Resetting one's own password ends the session → login with `LoginNotice::PasswordChanged`. The screen also says that when no owner can sign in, `gridflow-api reset-owner <usuario>` is run on the server or the PC (§18 item 3). Only owners change passwords (Q3): a bookkeeper or viewer has no password option anywhere in the app, their own included; the "Mi cuenta" panel tells them to ask an owner.
  - "Mi cuenta" panel (agent decision 18; every role; opened from the Task 20 header button, in the slot of `shell.slint` shown while `AppWindow.my-account-open`): `MyAccountPanel` in `ui/screens/my_account.slint`, driven by `controller/my_account.rs`.
    - View: `pub struct MyAccountView { pub sessions: Vec<SessionRow>, pub language: String, pub software_renderer: bool, pub show_password_note: bool /* true for every role */, pub show_users_link: bool /* owners only: points to the users screen */ }`; `MyAccountView::new(role: Role, sessions: Vec<SessionRow>, prefs: &Prefs) -> MyAccountView`; `load_my_account(session: &Session, prefs: &Prefs) -> Result<MyAccountView, UiError>` (calls `load_own_sessions`). The view has no password action for any role.
    - Own sessions: `pub struct SessionRow { pub id: Uuid, pub user: Option<String> /* "Display name (username)"; set only in the owner's all-sessions view of Task 32 */, pub role: Option<Role>, pub created_at: String, pub last_seen_at: String, pub expires_at: String, pub user_agent: String, pub current: bool }`; `load_own_sessions(session: &Session) -> Result<Vec<SessionRow>, UiError>` (`sessions`; `user` and `role` are `None`); `close_own_session(session: &Session, row: &SessionRow) -> Result<(), UiError>` (`revoke_session`; closing the current session goes to the login screen with `LoginNotice::SessionEnded`). The list refreshes after each close. Owners see their own sessions here too; every user's sessions are in Task 32's Configuración tab.
    - App preferences: language (the same setter as the Task 20 header switch), "modo de compatibilidad gráfica" (`Prefs.software_renderer`, applied at next start, D1), and "cambiar de modo" (back to the mode picker; logs out first): `pub async fn change_mode(current: Session, prefs: &mut Prefs, paths: &AppPaths, secrets: &dyn SecretStore) -> Result<StartupState, UiError>` (`logout` of Task 19 deletes the stored token, `prefs.mode = None` is saved, returns `StartupState::ChooseMode`).
    - The password note, `@tr("Only an owner changes passwords; ask an owner if you need yours changed")`, shown to every role (es: "Solo un dueño cambia contraseñas; pídele a un dueño que cambie la tuya"). Owners also get a pointer to the users screen.
- [x] **Step 1: Write the failing tests:** `close_period_needs_confirmation`; `future_month_close_shows_the_api_message`; `create_user_and_change_role`; `last_owner_is_explained`; `owner_resets_another_owners_password` (the other owner's old token → `Unauthenticated`); `resetting_own_password_returns_to_login`; `non_owner_has_no_password_option` (`screens_for` a bookkeeper and a viewer has no `Screen::Users`; their `MyAccountView` has `show_password_note` true and `show_users_link` false; an owner's has `show_users_link` true); `bookkeeper_sees_own_sessions_in_my_account` (a bookkeeper signed in twice and an owner signed in: `load_own_sessions` returns exactly the bookkeeper's two sessions, `user` is `None`, `current` marks the one in use, and the owner's session is not listed); `closing_own_current_session_from_my_account_returns_to_login` (`SessionEnded`, the stored token is deleted); `change_mode_logs_out_and_clears_the_mode` (the token is gone from the `MemoryStore`, `Prefs.mode` is `None` on disk, the state is `ChooseMode`).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): period close, users, password reset and my-account panel`.

---

### Task 32: Backup, sessions and the move to a server (Q1, Q2, Q4)

**Files:**
- Create: `crates/desktop/src/controller/maintenance.rs`, `crates/desktop/ui/screens/maintenance.slint`, `crates/desktop/tests/controllers/maintenance.rs`, `crates/desktop/tests/controllers/pg.rs` (PostgreSQL test database helper)
- Modify: `crates/desktop/ui/screens/settings.slint` (the "Respaldo y sesiones" tab), `ui/messages.slint`, the es `.po`, `crates/desktop/Cargo.toml` (dev: `gridflow-store-postgres`, `sqlx` with `postgres`, for the helper)

**Interfaces:**
- Consumes: Task 12 (`all_sessions`, `revoke_any_session`, `backup`); Task 31 (`SessionRow`; the "Mi cuenta" panel already lists and closes every role's own sessions); Task 8 (`gridflow_api::backup_file_name`); Task 10 (`gridflow_api::migrate::{sqlite_to_postgres, MigrateProgress, MigrationSummary, MigrateError}`); Tasks 16 (`Prefs`, `Mode`), 17 (`EmbeddedApi`), 18 (`SecretStore`), 19 (`connect`, `Backend`, `Session`), 20 (`handle_error`), 29 (`FilePicker`).
- Produces:
  - `pub struct MaintenanceView { pub show_backup: bool, pub show_all_sessions: bool, pub show_move_to_server: bool }`; `MaintenanceView::new(role: Role, mode: &Mode) -> MaintenanceView` (backup and all sessions: owners only; move to server: owners in local mode only).
  - All sessions (owners only; the "Respaldo y sesiones" tab of Configuración): `load_all_sessions(session: &Session) -> Result<Vec<SessionRow>, UiError>` (`all_sessions`, grouped by user, own first; `user` and `role` set; `SessionRow` is Task 31's); `close_any_session(session: &Session, row: &SessionRow) -> Result<(), UiError>` (`revoke_any_session`). Closing one's own current session goes to the login screen with `LoginNotice::SessionEnded`. The list refreshes after each close. A capturista or lector has no such list: their own sessions are in "Mi cuenta" (Task 31).
  - Backup ("Respaldo", owners only): `backup(session: &Session, picker: &dyn FilePicker, lang: Lang, today: NaiveDate) -> Result<Option<PathBuf>, UiError>`: suggests `backup_file_name(lang, today)`, `None` when the dialog is cancelled, else `client.backup(Some(lang), path)` with a busy state; success shows the path and size. On a PostgreSQL server, `backup_not_supported` shows `Messages.error-text("backup_not_supported")`: "Este servidor guarda los datos en PostgreSQL; respáldalo con `pg_dump` (ver README)". A `ClientError::File` (the copy could not be written: disk full, no permission) shows `Messages.error-text("file")`: "No se pudo guardar el archivo" plus the system's reason; the `.part` file is already removed and the previous file at the path is untouched.
  - Move to a server ("Mudar a servidor (PostgreSQL)", owners in local mode only): `pub struct MoveForm { pub pg_url: String, pub understood: bool }`; the screen explains in plain words what happens (the local file is copied, not moved, and stays as it is; a backup is made next to it; the target must be an empty PostgreSQL database; sessions are not copied, so everyone signs in again with the same password; the app's local API pauses during the copy) and needs the "entiendo" box ticked. The URL field hides its text like a password field and is never saved to `Prefs` or logged (agent decision 17).
  - `pub async fn move_to_postgres(backend: &mut Backend, database: &Path, banxico: Option<BanxicoConfig>, form: &MoveForm, progress: impl Fn(MigrateProgress) + Send + Sync + 'static) -> Result<MigrationSummary, UiError>`: stops the embedded API (no writes during the copy), runs `sqlite_to_postgres(database, &form.pg_url, &progress)` on the Tokio runtime, then starts the embedded API again on the same file whatever the outcome (the client's base URL is updated, as in Task 30). Progress goes to a progress bar with the table name through `slint::invoke_from_event_loop`. Each `MigrateError::code()` has a `Messages.error-text` (`target_not_empty`, `source_schema`, `not_postgres`, `inexact`, `mismatch`, `source_missing`, `source_not_initialized`; others → the API message).
  - After success the screen shows the summary (rows per table, sessions not copied, where the backup is) and two choices. "Seguir en modo local": nothing changes; a note says that what is recorded locally from now on will not be on the server. "Cambiar a modo servidor": asks for the **server's** URL (the GridFlow API started with `GRIDFLOW_DATABASE_URL` pointing to that PostgreSQL, which the screen explains is not the PostgreSQL address, with the README link); `switch_to_remote(url: &str, prefs: &mut Prefs, paths: &AppPaths, secrets: &dyn SecretStore, current: Session) -> Result<StartupState, UiError>` checks it with `connect` (health, compatibility, initialized), logs out of the local session (its token is deleted), stops the embedded API, saves `Prefs.mode = Remote { url }` only after the check passes, and returns the login state for the server.
  - `tests/controllers/pg.rs`: `fresh_pg_database() -> Option<PgTestDatabase { url: String }>` — like the API tests: `GRIDFLOW_TEST_PG_URL` unset → `None` and the test prints that it skips, but with `GRIDFLOW_REQUIRE_PG=1` a missing URL panics; the database is dropped on `Drop`.
- [x] **Step 1: Write the failing tests:** `owner_downloads_backup` (local mode, a sale; `FakePicker` → the file starts with `SQLite format 3\0`, the suggested name is `gridflow-respaldo-<today>.db`; opened with `SqliteStore::connect_existing` it holds the sale); `cancelled_backup_writes_nothing`; `capturista_has_no_backup_button` (`MaintenanceView::new(Role::Bookkeeper, local)` and `(Role::Viewer, …)` → no backup, no all-sessions, no move; owner in remote mode → no move); `owner_closes_another_users_session` (owner and bookkeeper signed in; the owner's list names the bookkeeper; closing it → the bookkeeper's next call is `SessionEnded`); `closing_own_session_returns_to_login` (an owner closes their own current session from the all-sessions list); PostgreSQL-gated `remote_postgres_backup_shows_pg_dump_message` (an in-process `gridflow_api::serve` on a `PgStore` as the remote server → `backup_not_supported` message); PostgreSQL-gated `migrate_to_postgres_then_switch_to_remote` (local mode with a sale and a bookkeeper → `move_to_postgres` into a fresh database → summary counts > 0, the embedded API answers again; an in-process `gridflow_api::serve` on that database as the server; `switch_to_remote` with its URL → login state, `Prefs.mode` is `Remote`; the owner logs in with the same password and the sale is in `operations`); PostgreSQL-gated `move_refuses_a_non_empty_target` (`target_not_empty` message; the local API still runs and `Prefs.mode` is unchanged); `move_needs_the_understood_box` (no call made).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test -p gridflow-desktop` with and without `GRIDFLOW_TEST_PG_URL` → pass.
- [x] **Step 5:** Commit `feat(desktop): backup, session management and move to a postgresql server`.

---

## Part E — Measure and finish

### Task 33: Measure memory, rendering and curve quality (D1, D9)

**Files:**
- Create: `scripts/measure-desktop.sh`, `scripts/measure-desktop.ps1`, `crates/desktop/examples/seed_demo.rs`
- Modify: `docs/ROADMAP.md` (results row)

**Interfaces:**
- Consumes: the whole app; `gridflow-client`.
- Produces:
  - `cargo run -p gridflow-desktop --release --example seed_demo -- <dir>`: creates `<dir>/gridflow.db` through the embedded API with a year of a hardware store (50 products, 12 categories, 2 000 sales, 300 purchases, 200 expenses) and owner `demo` / a printed random password.
  - `measure-desktop.{sh,ps1} <pid>`: samples the process RSS once a second for 30 s and prints the maximum and the last value (Linux `/proc/<pid>/status` `VmRSS`; Windows `Get-Process -Id <pid>` `WorkingSet64`).
- [x] **Step 1:** Seed, start `target/release/gridflow` with `GRIDFLOW_DATA_DIR=<dir>`, log in, open the dashboard, wait for it to render, then run the script for 30 s idle. Do it on Windows and Linux, with FemtoVG and with `GRIDFLOW_RENDERER=software`. This is the "before" number.
- [x] **Step 2: Where the memory goes, and cheap reductions (D9, owner: "optimise as much as possible").** Break the idle RSS down: the app right after start with no window content, after login, after the dashboard; on Linux `/proc/<pid>/smaps_rollup` and a heap profile (`heaptrack` or `dhat` behind an example, not a Cargo feature of the crate), on Windows the private bytes of `Get-Process`. Then try each cheap reduction below on its own, measure it the same way, and keep it only if it saves memory without breaking a test or the look: (a) embed only the Inter weights the UI uses and check whether the PDF/PNG renderer's font set is loaded at start rather than at the first render (load it lazily if so); (b) drop decoded images that are not on screen (the logo is decoded once at its displayed size, not at the uploaded size); (c) renderer settings: FemtoVG glyph/texture cache sizes and the software renderer's buffer (one buffer, no extra partial-rendering copies), and whether the Sankey `Path`s are rebuilt only on data or size change; (d) the embedded API: the Tokio runtime at 2 workers, the SQLite pool's connection count and `cache_size`, and the render limiter's permits in local mode (1 is enough for one user); (e) allocator: release-mode only, try the system allocator vs. `mimalloc` and keep the smaller idle number. Record a table in the PR (change → MB saved on Windows and Linux → kept or not and why). Changes that are not cheap (a rewrite, a feature removed, a dependency swap beyond the allocator) are listed as ideas for the owner, not done.
- [x] **Step 3:** Time the dashboard from click to the first frame with the Sankey (with `GRIDFLOW_TRACE_TIMING=1` the dashboard controller prints `dashboard_ready_ms=<n>` to stderr), and the redraw after a window resize.
- [x] **Step 4:** Screenshot the dashboard Sankey at 1200 × 600 and put it next to `sankey.png` of the same month in the PR; note any visible difference in curves or text (D1).
- [x] **Step 5:** Record the before and after numbers in the ROADMAP. 150 MB idle (D9-B) is still the stop line: if idle RSS after the reductions exceeds it on either system, or the curves differ visibly, stop and report to the owner with the measurements and the breakdown of Step 2.
- [x] **Step 6:** Commit `perf(desktop): measure and reduce memory against the d9 target`.
- As built: `examples/seed_demo.rs` and `examples/measure_idle.rs` (dev-only driver: signs in and opens the dashboard through the controller, `--stage`, `--sankey-size`, `--screenshot` in debug builds); `scripts/measure-desktop.{sh,ps1}`; `GRIDFLOW_TRACE_TIMING=1` prints `dashboard_ready_ms` and `dashboard_resize_ms`. Kept reduction: the local mode's SQLite pool has 2 connections with a 512 KiB page cache (`SqliteStore::open_file`); Inter Medium removal and `mimalloc` were measured and rejected. Idle with the dashboard open: FemtoVG 105 MB on Windows (167 MB on the first launch of a new executable) and 184 MB on Linux with llvmpipe, which hit the stop line; software 46 MB (Windows) and 60 MB (Linux); curves match the API PNG on both renderers. **Owner decision D9-A (2026-12-19):** the software renderer is the default on every OS; `Prefs.software_renderer` became `Prefs.gpu_renderer` (false by default; an old `software_renderer` key is ignored), shown in Mi cuenta as "Aceleración por GPU (tarjeta de video)" and applied at the next start; `GRIDFLOW_RENDERER=femtovg|software` still overrides; FemtoVG keeps its fallback to software.

---

### Task 34: Scenario, timings, docs and roadmap

**Files:**
- Create: `crates/desktop/tests/ui/scenario.rs`
- Modify: `README.md`, `README.es.md`, `docs/ROADMAP.md`

**Interfaces:**
- Consumes: everything above.

- [x] **Step 1: Write the scenario UI test** (testing backend, embedded API on a temp dir, no comments). It runs these steps through the screens:
  1. First start in local mode, setup (MXN, Spanish), login.
  2. Create two products (one serial), a customer, a supplier and a bank account.
  3. A USD credit purchase with a typed rate; a cash sale; a credit sale; a partial collection.
  4. A shrinkage adjustment and an expense.
  5. Open the dashboard: revenue KPI equals the sales subtotal; the Sankey has a NetProfit or NetLoss node; hovering it shows its amount.
  6. Open the income statement report: totals equal the dashboard's; save the PDF with a `FakePicker` (starts with `%PDF`).
  7. Switch to English: the navigation is in English, the amounts are unchanged.
  8. Cancel the shrinkage through "Corregir" and post the corrected one.
  9. Download a backup from "Respaldo y sesiones" with a `FakePicker` (the file starts with `SQLite format 3\0`).
  10. Log out; start again with the same `MemoryStore`: lands on the shell without the login screen.
- [x] **Step 2:** `cargo test --workspace` (PG URL set) → pass.
- [x] **Step 3:** Docker CI `docker compose -f docker-compose.ci.yml run --rm ci` → exit 0. Note in the PR the warm run time (under 15 minutes, target 10), the desktop tests' share of it, and the GitHub `lint` / `test-linux` / `test-desktop-os` times.
- [x] **Step 4:** READMEs (es/en): how to run the app (`cargo run -p gridflow-desktop --release`), local vs remote mode, where files live, the Linux packages, the D3-B behaviour without a secret store, "Made with Slint", Swagger UI at `/docs`; backups (the app button and `GET /api/v1/backup` for SQLite, `pg_dump` for PostgreSQL, owners only); moving from local to a server (`gridflow-api migrate-to-postgres --sqlite <file>` with `GRIDFLOW_TARGET_DATABASE_URL`, or the app action; the target must be an empty database, the SQLite file is left as it is, everyone signs in again); only owners change passwords and see every session. Check that the Task 8 and Task 10 README sections and these agree. ROADMAP: Phase 4 ✅ when merged.
- [x] **Step 5:** Commit `test(desktop): end-to-end scenario and phase 4 docs`.
- As built: step 8 cancels the shrinkage from Operations (an inventory adjustment is cancel-only, so "Corregir" is not offered) and posts the corrected adjustment again on its own screen; the test then counts one active and one cancelled adjustment. Step 10 follows pre-flight ruling F32: the app is closed without signing out and started again with the same test secret store, whose `persistent()` is true, and lands on the shell without the login screen; then it signs out and starts again, and lands on the login screen. The final review's fix wave (`feature/p4-final-review`) later made the dashboard hover wait for the tooltip title to change.

---

## Phase 4 done when

- Tasks 1–34 are merged to `develop` with green CI (`lint`, `test-linux`; Windows and macOS non-blocking) or the local Docker CI as the documented fallback.
- The owner's answers to D1–D9 and to the open questions (backup, migration, own passwords, sessions, window size) are recorded in spec §18.
- An owner can download a SQLite backup from the app and the API, and see and close every user's session in Configuración; every role sees and closes its own sessions in the "Mi cuenta" panel; non-owners can neither download a backup nor see another user's sessions.
- A local database can be moved to an empty PostgreSQL database with the command or the app, with identical reports on both engines; or, if Task 10 hit its stop point, the owner moved the tool to Phase 5.
- In local mode a new user can go from first start to a recorded sale, the dashboard Sankey and a downloaded PDF without leaving the app or opening a terminal; in remote mode the same against an HTTPS server, with a clear message for an incompatible or unreachable one.
- Every §11 screen except production exists in Spanish and English, every concept §11 names has its help, and the "Made with Slint" credit is in "Acerca de".
- The app's Sankey paths equal the API SVG's for the same size, visible labels never overlap, and idle memory meets D9 on Windows and Linux (or the owner accepted the measured value).
- `/docs` works without internet; JSON reports and the logo are `no-store`; heavy renders are limited.
- The whole test run stays under 15 minutes.
