# GridFlow — Hoja de ruta

Vista rápida del avance. El diseño completo está en [`specs/2026-12-16-gridflow-design.md`](superpowers/specs/2026-12-16-gridflow-design.md) (§14 Fases) y cada fase tiene su plan en [`superpowers/plans/`](superpowers/plans/).

**Leyenda:** ✅ terminada · 🔄 en curso · 📝 plan por escribir o por aprobar · ⬜ tarea pendiente

```mermaid
flowchart LR
    F1["1 · Fundaciones<br/>✅"]:::done --> F2["2 · Compra-venta<br/>✅"]:::done
    F2 --> F3["3 · Reportes<br/>✅"]:::done
    F3 --> F4["4 · App de escritorio<br/>✅"]:::done
    F4 --> F5["5 · Producción<br/>✅"]:::done
    F5 --> F6["6 · Distribución<br/>✅"]:::done
    classDef done fill:#1f883d,color:#fff,stroke:#1f883d
    classDef doing fill:#bf8700,color:#fff,stroke:#bf8700
    classDef todo fill:#6e7781,color:#fff,stroke:#6e7781
```

## Fases

| # | Fase | Qué incluye | Plan | Estado |
|---|------|-------------|------|--------|
| 1 | **Fundaciones** | Dinero, monedas, tipo de cambio, IVA, libro de partida doble, almacenamiento SQLite + PostgreSQL, API con configuración inicial, login y usuarios, CI | [phase-1-foundations](superpowers/plans/2026-12-16-phase-1-foundations.md) | ✅ 13/13 tareas |
| 2 | **Compra-venta** | Productos, compras, ventas, gastos, contado y crédito, cobros y pagos, cuentas de dinero, PEPS + costo identificado, tipo de cambio Banxico y diferencia cambiaria, devoluciones y descuentos, cancelaciones, cierre de periodo, apertura, activos fijos con depreciación | [phase-2-buy-sell](superpowers/plans/2026-12-17-phase-2-buy-sell.md) | ✅ 23/23 tareas |
| 3 | **Reportes** | Estado de resultados, Sankey, PDF con Typst, marca del negocio, comparativos, reporte de IVA, régimen fiscal con ISR estimado, y los pendientes de la Fase 2 (fechas de salidas de inventario, avisos, series reutilizables, paginación) | [phase-3-reports](superpowers/plans/2026-12-17-phase-3-reports.md) | ✅ 25/25 tareas |
| 4 | **App de escritorio** | Slint, modo local (API incrustada) y remoto, todas las pantallas, ayuda contextual, español/inglés, respaldo, sesiones de todos los usuarios para el dueño, mudanza de SQLite a PostgreSQL, y los pendientes de la Fase 3 (reportes sin caché, límite de renders, etiquetas del Sankey, `/docs` sin internet) | [phase-4-desktop](superpowers/plans/2026-12-18-phase-4-desktop.md) | ✅ 34/34 tareas |
| 5 | **Producción** | Materias primas, recetas, órdenes de producción, mermas, unidades de medida, y los pendientes de la Fase 4 (línea exacta en errores de existencia, código `before_source_date`, capacidades en `/health`, fechas de cuentas pendientes, ancho de etiquetas del Sankey, ayudante de reinicio, CI) | [phase-5-production](superpowers/plans/2026-12-21-phase-5-production.md) | ✅ 19/19 tareas; revisión final hecha |
| 6 | **Distribución** | Instaladores (Windows, macOS, Linux), Docker, documentación de despliegue, README, y los pendientes de la Fase 4 que pasaron aquí (D11, §18 punto 48): límite de intentos de login, código `tls` en los errores de conexión, rotación del log, límite de respaldos simultáneos y `lock_timeout` de la mudanza, dependencias de los paquetes de Linux, avisos de licencias de terceros y Swagger comprimido. **La siguiente versión debe ser 0.3.0:** la Fase 5 cambia el esquema de la base de datos y la API, y el código ya dice 0.3.0 desde la Tarea 21 (las versiones las publica el dueño: [RELEASING.md](RELEASING.md)) | [phase-6-distribution](superpowers/plans/2026-12-22-phase-6-distribution.md) | ✅ 21/21 tareas; revisión final hecha |

Cada plan se escribe cuando la fase anterior ya está en `develop`, y el loop no lo ejecuta hasta que el dueño lo aprueba.

## Fase 1 — detalle

| Tarea | Qué hace | PR | Estado |
|-------|----------|----|--------|
| T1 | Workspace, licencias, CI básico | [#3](https://github.com/DanielS0720/GridFlow/pull/3) | ✅ |
| T2 | Moneda, dinero, redondeo | [#4](https://github.com/DanielS0720/GridFlow/pull/4) | ✅ |
| T3 | Tipo de cambio y conversión | [#5](https://github.com/DanielS0720/GridFlow/pull/5) | ✅ |
| T4 | IVA por línea | [#6](https://github.com/DanielS0720/GridFlow/pull/6) | ✅ |
| T5 | Libro de partida doble y reversos | [#7](https://github.com/DanielS0720/GridFlow/pull/7), [#8](https://github.com/DanielS0720/GridFlow/pull/8) | ✅ |
| T6 | Contrato de almacenamiento + pruebas compartidas | [#9](https://github.com/DanielS0720/GridFlow/pull/9) | ✅ |
| T7 | Almacenamiento SQLite | [#10](https://github.com/DanielS0720/GridFlow/pull/10) | ✅ |
| T8 | Almacenamiento PostgreSQL | [#11](https://github.com/DanielS0720/GridFlow/pull/11) | ✅ |
| T9 | Esqueleto de la API, errores, `/health`, `/docs` | [#12](https://github.com/DanielS0720/GridFlow/pull/12) | ✅ |
| T10 | Configuración inicial (primer dueño) | [#13](https://github.com/DanielS0720/GridFlow/pull/13) | ✅ |
| T11 | Login, sesiones, autenticación | [#14](https://github.com/DanielS0720/GridFlow/pull/14) | ✅ |
| T12 | Gestión de usuarios y roles | [#15](https://github.com/DanielS0720/GridFlow/pull/15) | ✅ |
| T13 | CI completo (Linux/Windows/macOS) + CI local en Docker | [#17](https://github.com/DanielS0720/GridFlow/pull/17) | ✅ |

## Fase 2 — detalle

| Tarea | Qué hace | PR | Estado |
|-------|----------|----|--------|
| T1 | Cantidades, prorrateo, niveles de categoría | [#20](https://github.com/DanielS0720/GridFlow/pull/20) | ✅ |
| T2 | Capas PEPS y cálculo de cobros/pagos | [#21](https://github.com/DanielS0720/GridFlow/pull/21) | ✅ |
| T3 | Constructor de asientos y depreciación | [#22](https://github.com/DanielS0720/GridFlow/pull/22) | ✅ |
| T4 | Esquema de la Fase 2 + respaldo SQLite antes de migrar | [#23](https://github.com/DanielS0720/GridFlow/pull/23) | ✅ |
| T5 | Objeto de transacción (decisión 1B) | [#24](https://github.com/DanielS0720/GridFlow/pull/24) | ✅ |
| T6 | Catálogos: categorías, contactos, cuentas de dinero, productos; configuración | [#25](https://github.com/DanielS0720/GridFlow/pull/25) | ✅ |
| T7 | Operaciones, saldos pendientes y movimientos de dinero (almacenamiento) | [#26](https://github.com/DanielS0720/GridFlow/pull/26) | ✅ |
| T8 | Inventario en el almacenamiento (capas, números de serie) | [#27](https://github.com/DanielS0720/GridFlow/pull/27) | ✅ |
| T9 | Contexto de registro + compras | [#28](https://github.com/DanielS0720/GridFlow/pull/28) | ✅ |
| T10 | Ventas (PEPS y número de serie) | [#29](https://github.com/DanielS0720/GridFlow/pull/29) | ✅ |
| T11 | Gastos | [#30](https://github.com/DanielS0720/GridFlow/pull/30) | ✅ |
| T12 | Cobros y pagos con diferencia cambiaria | [#31](https://github.com/DanielS0720/GridFlow/pull/31) | ✅ |
| T13 | Transferencias y aportaciones/retiros del dueño | [#32](https://github.com/DanielS0720/GridFlow/pull/32) | ✅ |
| T14 | Tipo de cambio sugerido de Banxico (FIX) | [#33](https://github.com/DanielS0720/GridFlow/pull/33) | ✅ |
| T15 | Ajustes de inventario | [#34](https://github.com/DanielS0720/GridFlow/pull/34) | ✅ |
| T16 | Devoluciones de clientes y a proveedores | [#35](https://github.com/DanielS0720/GridFlow/pull/35) | ✅ |
| T17 | Descuentos de venta y de compra | [#36](https://github.com/DanielS0720/GridFlow/pull/36) | ✅ |
| T18 | Cancelaciones | [#37](https://github.com/DanielS0720/GridFlow/pull/37) | ✅ |
| T19 | Activos fijos, depreciación y baja | [#38](https://github.com/DanielS0720/GridFlow/pull/38) | ✅ |
| T20 | Cierre de periodo | [#39](https://github.com/DanielS0720/GridFlow/pull/39) | ✅ |
| T21 | Saldos de apertura | [#40](https://github.com/DanielS0720/GridFlow/pull/40) | ✅ |
| T22 | Recuperar contraseña del dueño (decisión 3C) | [#41](https://github.com/DanielS0720/GridFlow/pull/41) | ✅ |
| T23 | Escenario completo de la ferretería + documentación | [#42](https://github.com/DanielS0720/GridFlow/pull/42) | ✅ |

## Fase 3 — detalle

| Tarea | Qué hace | PR | Estado |
|-------|----------|----|--------|
| T1 | Decisiones del dueño y hoja de ruta de la Fase 3 | [#48](https://github.com/DanielS0720/GridFlow/pull/48) | ✅ |
| T2 | Avisos generales y saldos negativos en cuentas de dinero | [#49](https://github.com/DanielS0720/GridFlow/pull/49) | ✅ |
| T3 | Reglas de fechas: cobros, pagos, devoluciones y descuentos | [#50](https://github.com/DanielS0720/GridFlow/pull/50) | ✅ |
| T4 | Las salidas de inventario solo toman existencia de su fecha (D1-A) | [#51](https://github.com/DanielS0720/GridFlow/pull/51) | ✅ |
| T5 | Aviso de tipo de cambio sospechoso en cobros, pagos y transferencias (D2-B) | [#52](https://github.com/DanielS0720/GridFlow/pull/52) | ✅ |
| T6 | Códigos y nombres de producto sin distinguir mayúsculas | [#53](https://github.com/DanielS0720/GridFlow/pull/53) | ✅ |
| T7 | Números de serie reutilizables tras devolución a proveedor o baja | [#54](https://github.com/DanielS0720/GridFlow/pull/54) | ✅ |
| T8 | Paginación de la lista de operaciones | [#55](https://github.com/DanielS0720/GridFlow/pull/55) | ✅ |
| T9 | Periodos, comparativos y depreciación proyectada | [#56](https://github.com/DanielS0720/GridFlow/pull/56) | ✅ |
| T10 | Regímenes fiscales y estimado de ISR (D3-A) | [#57](https://github.com/DanielS0720/GridFlow/pull/57) | ✅ |
| T11 | Estado de resultados | [#58](https://github.com/DanielS0720/GridFlow/pull/58) | ✅ |
| T12 | Modelo del Sankey a partir del estado de resultados | [#59](https://github.com/DanielS0720/GridFlow/pull/59) | ✅ |
| T13 | Geometría del Sankey y detección de clics | [#60](https://github.com/DanielS0720/GridFlow/pull/60) | ✅ |
| T14 | Configuración de reportes: año fiscal, régimen fiscal e idioma | [#61](https://github.com/DanielS0720/GridFlow/pull/61) | ✅ |
| T15 | Identidad del negocio: perfil, colores y logo (D6-A) | [#62](https://github.com/DanielS0720/GridFlow/pull/62) | ✅ |
| T16 | Lecturas de reportes I: foto de solo lectura, totales del libro, líneas, ingresos en efectivo (D4-A) | [#63](https://github.com/DanielS0720/GridFlow/pull/63) | ✅ |
| T17 | Lecturas de reportes II: saldos a una fecha | [#64](https://github.com/DanielS0720/GridFlow/pull/64) | ✅ |
| T18 | Consulta de reportes, textos en español/inglés y endpoint del estado de resultados | [#65](https://github.com/DanielS0720/GridFlow/pull/65) | ✅ |
| T19 | Reportes de gastos, ventas e IVA | [#66](https://github.com/DanielS0720/GridFlow/pull/66) | ✅ |
| T20 | Reportes de inventario, por cobrar/por pagar, cuentas de dinero y activos fijos | [#67](https://github.com/DanielS0720/GridFlow/pull/67) | ✅ |
| T21 | Fuentes incluidas, Inter (D5-A), y SVG del Sankey | [#68](https://github.com/DanielS0720/GridFlow/pull/68) | ✅ |
| T22 | Endpoints del Sankey en SVG y PNG | [#69](https://github.com/DanielS0720/GridFlow/pull/69) | ✅ |
| T23 | Motor de PDF con Typst y PDF del estado de resultados | [#70](https://github.com/DanielS0720/GridFlow/pull/70) | ✅ |
| T24 | PDF de los otros siete reportes y el paquete completo | [#72](https://github.com/DanielS0720/GridFlow/pull/72) | ✅ |
| T25 | Escenario de un trimestre, documentación y tiempos | [#73](https://github.com/DanielS0720/GridFlow/pull/73) | ✅ |

## Fase 4 — detalle

| Tarea | Qué hace | PR | Estado |
|-------|----------|----|--------|
| T1 | Decisiones del dueño y hoja de ruta de la Fase 4 | [#76](https://github.com/DanielS0720/GridFlow/pull/76) | ✅ |
| T2 | Reportes JSON y logo sin caché, y límite de renders pesados de PNG y PDF (M3, M4) | [#77](https://github.com/DanielS0720/GridFlow/pull/77) | ✅ |
| T3 | Sankey: agrupar las categorías pequeñas en "Otros" (D7-C) | [#78](https://github.com/DanielS0720/GridFlow/pull/78) | ✅ |
| T4 | Sankey: margen exterior y etiquetas que no se encimen, calculados en `core` (I3) | [#79](https://github.com/DanielS0720/GridFlow/pull/79) | ✅ |
| T5 | `/docs` funciona sin internet, con Swagger UI incluido (D8-B) | [#80](https://github.com/DanielS0720/GridFlow/pull/80) | ✅ |
| T6 | Tasas de IVA de la instalación como campo de la configuración | [#81](https://github.com/DanielS0720/GridFlow/pull/81) | ✅ |
| T7 | Los tipos de la API se pueden escribir y leer en ambos sentidos (D2-B) | [#82](https://github.com/DanielS0720/GridFlow/pull/82) | ✅ |
| T8 | Respaldo de la base SQLite que descarga el dueño (Q1) | [#83](https://github.com/DanielS0720/GridFlow/pull/83) | ✅ |
| T9 | El dueño ve y cierra las sesiones de todos los usuarios (Q4) | [#84](https://github.com/DanielS0720/GridFlow/pull/84) | ✅ |
| T10 | Herramienta de mudanza de SQLite a PostgreSQL, con punto de paro si la copia no es exacta (Q2) | [#85](https://github.com/DanielS0720/GridFlow/pull/85) | ✅ |
| T11 | Cliente de la API: errores, regla de la URL, versiones e inicio de sesión | [#86](https://github.com/DanielS0720/GridFlow/pull/86) | ✅ |
| T12 | Cliente de la API: catálogos, operaciones, configuración, usuarios, sesiones y respaldo | [#87](https://github.com/DanielS0720/GridFlow/pull/87) | ✅ |
| T13 | Cliente de la API: reportes y descargas | [#88](https://github.com/DanielS0720/GridFlow/pull/88) | ✅ |
| T14 | Montos: de texto a centavos enteros y de vuelta, en `core` (D6-A) | [#89](https://github.com/DanielS0720/GridFlow/pull/89) | ✅ |
| T15 | Esqueleto de la app: motor de dibujo, fuentes, "Acerca de", traducciones y CI de Linux (D1-A, D4-A) | [#90](https://github.com/DanielS0720/GridFlow/pull/90) | ✅ |
| T16 | Carpetas de datos, una sola app abierta y preferencias | [#91](https://github.com/DanielS0720/GridFlow/pull/91) | ✅ |
| T17 | API incrustada para el modo local | [#92](https://github.com/DanielS0720/GridFlow/pull/92) | ✅ |
| T18 | Almacén seguro de la sesión; sin almacén, no se guarda (D3-B) | [#93](https://github.com/DanielS0720/GridFlow/pull/93) | ✅ |
| T19 | Arranque: modo, versión, configuración inicial, inicio y cierre de sesión (D5-A) | [#94](https://github.com/DanielS0720/GridFlow/pull/94) | ✅ |
| T20 | Estructura de la app: menú por rol, idioma en caliente, errores y fin de sesión | [#95](https://github.com/DanielS0720/GridFlow/pull/95) | ✅ |
| T21 | Ayuda contextual en español e inglés | [#96](https://github.com/DanielS0720/GridFlow/pull/96) | ✅ |
| T22 | Catálogos: productos, categorías, contactos y cuentas de dinero | [#97](https://github.com/DanielS0720/GridFlow/pull/97) | ✅ |
| T23 | Ventas y compras | [#98](https://github.com/DanielS0720/GridFlow/pull/98) | ✅ |
| T24 | Gastos, devoluciones y descuentos | [#99](https://github.com/DanielS0720/GridFlow/pull/99) | ✅ |
| T25 | Cobros, pagos, transferencias y movimientos del dueño | [#100](https://github.com/DanielS0720/GridFlow/pull/100) | ✅ |
| T26 | Ajustes de inventario, activos fijos y apertura | [#101](https://github.com/DanielS0720/GridFlow/pull/101) | ✅ |
| T27 | Operaciones: lista, detalle, cancelar y "Corregir" | [#102](https://github.com/DanielS0720/GridFlow/pull/102) | ✅ |
| T28 | Tablero: KPIs y Sankey del mes con detalle al pasar el mouse | [#103](https://github.com/DanielS0720/GridFlow/pull/103) | ✅ |
| T29 | Reportes: ver y descargar | [#104](https://github.com/DanielS0720/GridFlow/pull/104) | ✅ |
| T30 | Configuración I: negocio, marca, logo, moneda, impuestos, régimen y tipo de cambio | [#105](https://github.com/DanielS0720/GridFlow/pull/105) | ✅ |
| T31 | Configuración II: cierre de periodo, usuarios, contraseña del dueño y el panel "Mi cuenta" (sesiones propias y preferencias de la app, para todos los roles) | [#106](https://github.com/DanielS0720/GridFlow/pull/106) | ✅ |
| T32 | Respaldo, sesiones y mudanza a un servidor desde la app (Q1, Q2, Q4) | [#107](https://github.com/DanielS0720/GridFlow/pull/107) | ✅ |
| T33 | Medir memoria, tiempo de dibujo y calidad de las curvas (D1-A, D9-B) | [#108](https://github.com/DanielS0720/GridFlow/pull/108) | ✅ |
| T34 | Escenario completo, tiempos, documentación y hoja de ruta | [#109](https://github.com/DanielS0720/GridFlow/pull/109) | ✅ |

### Memoria y dibujo de la app (T33, D1-A y D9-B)

Memoria en reposo (RSS) con el tablero abierto, una base de un año de una ferretería (`seed_demo`), compilación *release*, 30 s de muestreo; "antes" es el código de la T32 y "después" el de la T33. En Linux se mide en la imagen del CI con Xvfb, donde OpenGL es Mesa llvmpipe (OpenGL por software, sin tarjeta de video).

| Sistema y renderer | Antes | Después | Meta D9 (≤ 150 MB) |
|--------------------|-------|---------|--------------------|
| Windows, FemtoVG (NVIDIA), arranques normales | 107 MB | 105 MB | ✅ |
| Windows, FemtoVG, primer arranque de un ejecutable nuevo (el driver compila sus shaders) | 170 MB | 167 MB | ❌ |
| Windows, software | 47 MB | 46 MB | ✅ |
| Linux (Xvfb, llvmpipe), FemtoVG | 187 MB | 184 MB | ❌ |
| Linux (Xvfb), software | 60 MB | 60 MB | ✅ |
| **Predeterminado desde D9-A: software** (Windows / Linux) | — | **46 MB / 60 MB** | ✅ |

Ahorro aplicado: el modo local usa 2 conexiones a SQLite con 512 KiB de caché cada una (antes 10 y 2 MB): unos 1–2 MB. Probado y descartado: quitar Inter Medium (0 MB), `mimalloc` (+9 a +36 MB). Las curvas del Sankey en pantalla coinciden con el PNG de la API (FemtoVG y software); solo cambia el suavizado de algunas letras y bordes de 1 px. El tablero tarda unos 120 ms del clic al primer cuadro con el Sankey y 100 ms en redibujarse tras cambiar el tamaño (casi todo es la espera de 100 ms). FemtoVG pasaba de 150 MB en Linux con llvmpipe y en el primer arranque en Windows, así que **el dueño decidió (D9-A, 2026-12-19) que el renderer por software sea el predeterminado**; FemtoVG queda como opción en Mi cuenta.

## Fase 5 — detalle

| Tarea | Qué hace | PR | Estado |
|-------|----------|----|--------|
| T1 | Decisiones del dueño (D1–D11) y hoja de ruta de la Fase 5 | [#112](https://github.com/DanielS0720/GridFlow/pull/112) | ✅ |
| T2 | Línea exacta en los errores de existencia y serie (`details.line`) y código `before_source_date` | [#113](https://github.com/DanielS0720/GridFlow/pull/113) | ✅ |
| T3 | Capacidades en `/health` (respaldo solo en SQLite) y fecha del documento en las cuentas pendientes | [#114](https://github.com/DanielS0720/GridFlow/pull/114) | ✅ |
| T4 | Sankey: ocultar etiquetas largas que cruzan la siguiente columna, calculado en `core` (M9) | [#115](https://github.com/DanielS0720/GridFlow/pull/115) | ✅ |
| T5 | App: un solo ayudante para reiniciar la API incrustada (M7) y correcciones que sobreviven al cambiar de tipo de documento | [#116](https://github.com/DanielS0720/GridFlow/pull/116) | ✅ |
| T6 | CI de Windows/macOS también con cambios de la API y del almacenamiento; limpieza de pruebas (M14) | [#117](https://github.com/DanielS0720/GridFlow/pull/117) | ✅ |
| T7 | Unidades de medida (kg ↔ g, L ↔ mL, pza) y escalado de recetas en `core` (D1, D3) | [#118](https://github.com/DanielS0720/GridFlow/pull/118) | ✅ |
| T8 | Migración 0012: tipo de operación "producción", recetas y papel de cada línea | [#119](https://github.com/DanielS0720/GridFlow/pull/119) | ✅ |
| T9 | Almacenamiento de recetas | [#120](https://github.com/DanielS0720/GridFlow/pull/120) | ✅ |
| T10 | API de recetas (D4, D5) | [#121](https://github.com/DanielS0720/GridFlow/pull/121) | ✅ |
| T11 | Órdenes de producción: PEPS, capa del producto terminado a su costo exacto (D6, D7, D9, D10) | [#122](https://github.com/DanielS0720/GridFlow/pull/122) | ✅ |
| T12 | Cancelar una orden de producción y verla en la lista de operaciones (D8) | [#123](https://github.com/DanielS0720/GridFlow/pull/123) | ✅ |
| T13 | Reporte de inventario con unidades, tipos y subtotales | [#124](https://github.com/DanielS0720/GridFlow/pull/124) | ✅ |
| T14 | Cliente de la API: recetas, producción y esquema 12 | [#125](https://github.com/DanielS0720/GridFlow/pull/125) | ✅ |
| T15 | Ayuda de producción y unidades estándar en el formulario de productos | [#126](https://github.com/DanielS0720/GridFlow/pull/126) | ✅ |
| T16 | Pantalla Producción I: recetas | [#127](https://github.com/DanielS0720/GridFlow/pull/127) | ✅ |
| T17 | Pantalla Producción II: órdenes de producción | [#128](https://github.com/DanielS0720/GridFlow/pull/128) | ✅ |
| T18 | Operaciones: producción en la lista, detalle, cancelar y "Corregir" | [#129](https://github.com/DanielS0720/GridFlow/pull/129) | ✅ |
| T19 | Escenario completo de la pastelería, tiempos y documentación | [#130](https://github.com/DanielS0720/GridFlow/pull/130) | ✅ |

**Corrección de la revisión final:** lo que regresa al inventario por una cancelación registrada en una fecha posterior (por ejemplo, de una operación de un mes cerrado) ya no se puede usar en operaciones con fecha anterior a esa cancelación; antes, un mes podía quedar con existencia negativa. Por lo mismo, cancelar una compra (o cualquier entrada de mercancía) ahora puede rechazarse si, en la fecha de la cancelación, parte de lo que entró seguía fuera y regresó después: hay que usar una fecha posterior. PR [#131](https://github.com/DanielS0720/GridFlow/pull/131).

**Revisión final de la Fase 5:** hecha sobre toda la fase, sin hallazgos críticos. El único importante se corrigió en el PR #131 y los menores en una sola ronda de correcciones, el PR [#132](https://github.com/DanielS0720/GridFlow/pull/132); el detalle está en las notas "As built" al final del [plan](superpowers/plans/2026-12-21-phase-5-production.md).

**Pendientes menores que pasan a la Fase 6:**

- La lista de órdenes de producción hace una petición por cada orden (hasta 20 la primera vez). En local no se nota; con un servidor lejano, sí. Se arregla si la lista ya trae lo que hizo cada orden.
- Si se agota el tiempo de espera de una cancelación que el servidor sí registró, "Corregir" no abre el formulario ya lleno.
- Si la sesión expira, se pierde lo que estaba escrito en los formularios.
- Al corregir una venta, el formulario corregido reemplaza lo que ya estaba escrito en el formulario de ventas.

## Fase 6 — detalle

| Tarea | Qué hace | PR | Estado |
|-------|----------|----|--------|
| T1 | Decisiones del dueño (D1–D10) y hoja de ruta de la Fase 6 | [#134](https://github.com/DanielS0720/GridFlow/pull/134) | ✅ |
| T2 | Migración 0013: claves de idempotencia y corrección de costo (D1, D2) | [#135](https://github.com/DanielS0720/GridFlow/pull/135) | ✅ |
| T3 | API: registrar dos veces lo mismo devuelve la operación ya guardada (D1) | [#136](https://github.com/DanielS0720/GridFlow/pull/136) | ✅ |
| T4 | App: reintentar sin duplicar (D1) | [#137](https://github.com/DanielS0720/GridFlow/pull/137) | ✅ |
| T5 | API: corregir el costo inicial de lo que queda (D2) | [#138](https://github.com/DanielS0720/GridFlow/pull/138) | ✅ |
| T6 | App: pantalla para corregir el costo inicial (D2) | [#139](https://github.com/DanielS0720/GridFlow/pull/139) | ✅ |
| T7 | Límite de intentos de login por usuario y dirección | [#140](https://github.com/DanielS0720/GridFlow/pull/140) | ✅ |
| T8 | Código de configuración en servidores nuevos (D3) | [#141](https://github.com/DanielS0720/GridFlow/pull/141) | ✅ |
| T9 | Endurecer el servidor: apagado limpio, `healthcheck`, un respaldo a la vez, código `tls` | [#142](https://github.com/DanielS0720/GridFlow/pull/142) | ✅ |
| T10 | Imagen Docker, Compose con HTTPS y guía de despliegue (D9) | [#143](https://github.com/DanielS0720/GridFlow/pull/143) | ✅ |
| T11 | Rotación del registro, icono y autoprueba de la app | [#144](https://github.com/DanielS0720/GridFlow/pull/144) | ✅ |
| T12 | Lista de órdenes de producción en una sola petición (D10) | [#145](https://github.com/DanielS0720/GridFlow/pull/145) | ✅ |
| T13 | Formularios que sobreviven a una sesión expirada y a una corrección (D10) | [#146](https://github.com/DanielS0720/GridFlow/pull/146) | ✅ |
| T14 | Actualizaciones firmadas: lista de paquetes y reglas (D5, D7) | [#147](https://github.com/DanielS0720/GridFlow/pull/147) | ✅ |
| T15 | Actualizar desde la app | [#148](https://github.com/DanielS0720/GridFlow/pull/148) | ✅ |
| T16 | Avisos de terceros e instalador de Windows (`.msi`) | [#149](https://github.com/DanielS0720/GridFlow/pull/149) | ✅ |
| T17 | Imagen de disco para macOS (`.dmg`) (D7) | [#150](https://github.com/DanielS0720/GridFlow/pull/150) | ✅ |
| — | Motor de PDF sin los patrones de eslovaco, que son GPL (§18 punto 63) | [#152](https://github.com/DanielS0720/GridFlow/pull/152) | ✅ |
| T18 | Paquetes de Linux: AppImage, `.deb` y AUR (D5, D6) | [#153](https://github.com/DanielS0720/GridFlow/pull/153) | ✅ |
| T19 | Flujo de versiones: compila, firma y deja un borrador, con el código de libfuse (D4, D8, §18 punto 64) | [#154](https://github.com/DanielS0720/GridFlow/pull/154) | ✅ |
| T20 | Actualización de punta a punta en cada sistema | [#155](https://github.com/DanielS0720/GridFlow/pull/155) | ✅ |
| T21 | Documentación, versión 0.3.0 y hoja de ruta | [#156](https://github.com/DanielS0720/GridFlow/pull/156) | ✅ |

**Revisión final de la Fase 6:** hecha sobre toda la fase por dos revisores, uno para los libros y otro para la distribución, sin hallazgos críticos en lo ya integrado. Las correcciones van en dos PR: [#157](https://github.com/DanielS0720/GridFlow/pull/157) (preguntar antes de cerrar, notas cortas por versión, cambio de la llave de actualizaciones) y [#158](https://github.com/DanielS0720/GridFlow/pull/158) (descuentos de compra y salidas con fecha atrasada, respaldos detenidos). Las decisiones del dueño están en §18 puntos 65 a 68.

**Pendientes que quedan para después de la 0.3.0:**

- "Olvidé mi contraseña" en la pantalla de inicio de sesión del modo local (§18 punto 68).
- Conservar también los formularios de catálogos (productos, contactos, cuentas, categorías) cuando la sesión expira.
- Probar en una Mac de una persona: los avisos de la primera instalación, la actualización, y salir con Cmd+Q con algo escrito.
- El instalador de Windows tarda entre 16 y 26 minutos en compilarse, con un límite de 30.
- Mudanza a PostgreSQL (revisión final de la Fase 4): si la copia termina bien pero el servidor local no vuelve a arrancar, la app no dice que los datos ya se copiaron ni dónde quedó el respaldo; solo queda en el registro. Muy raro.
- Detalles visuales de la Fase 4: la barra de progreso de esa mudanza muestra los nombres internos de las tablas, y las ventanas para guardar o abrir archivos no quedan ligadas a la ventana de la app.

## Decisiones pendientes del dueño

| Tema | Por qué importa | Cuándo decidir |
|------|-----------------|----------------|
| ~~Plan de la Fase 5 (Producción)~~ y decisiones D1–D11 | **Aprobadas el 2026-12-21 (§18 puntos 38 a 49), todas como se recomendaron:** D1-A (kg ↔ g, L ↔ mL, pza con conversión), D2-A (se compra en la unidad del producto), D3-A (3 decimales; una conversión no exacta se rechaza), D4-A (una receta editable por producto terminado; las órdenes guardan lo que consumieron), D5-A (insumos: materias primas y productos terminados), D6-A (la orden consume lo realmente usado: la merma normal es costo, NIF C-4), D7-A (sin existencia se rechaza), D8-A (cancelar solo si los pasteles siguen completos), D9-A (merma anormal con el ajuste de merma que ya existe), D10-A (sin productos con número de serie en producción), D11 (qué pendientes de la Fase 4 entran, cuáles pasan a la Fase 6 y cuáles no se hacen). También 15 decisiones del agente que aún puedes vetar | Se aplican en la Fase 5 |
| ~~Memoria de la app con FemtoVG (D9, T33)~~ | **Decidido 2026-12-19 (D9-A):** la app dibuja con el procesador (renderer por software) por defecto en todos los sistemas: 46 MB en Windows y 60 MB en Linux en reposo con el tablero abierto. FemtoVG queda como opción "Aceleración por GPU (tarjeta de video)" en Mi cuenta (105–184 MB) | Hecho en la Fase 4 (T33) |
| ~~Límite de intentos de login~~ | **Decidido (2A):** por IP y por usuario, con bloqueo temporal y respuesta 429 | Se implementa antes del modo servidor (Fase 6) |
| ~~Documentación `/docs` sin internet~~ | **Decidido (D8-B):** Swagger UI con sus archivos incluidos en el programa, en lugar de Scalar con su CDN; cambia el aspecto de `/docs` | Hecho en la Fase 4 (T5) |
| ~~Checks obligatorios en `develop`~~ | **Decidido:** `lint` y `test-linux` obligatorios; Windows y macOS corren sin bloquear; el dueño puede saltar la regla (fallback Docker) | Activo desde 2026-12-17 |
| CI más rápido de Windows y macOS (revisión final de la Fase 4) | **Decisión del agente; el dueño puede vetarla.** El job de Windows nunca terminó sus pruebas en 15 minutos. Sin subir ningún `timeout-minutes`: Windows y macOS pasan a su propio workflow (`desktop-os.yml`) y prueban solo los crates que cambian según el sistema (`gridflow-desktop`, `gridflow-client`, `gridflow-store-sqlite`, `gridflow-core`); Linux sigue probando todo el workspace con los dos motores. Compilar y correr las pruebas son pasos separados con su propio límite (10 + 3 min), y el caché se guarda aunque fallen, para que la siguiente corrida empiece caliente. Todas las compilaciones del CI (GitHub y Docker) usan `debug = line-tables-only` y no compilan los ejemplos en `cargo test`. En un PR, Windows y macOS corren solo si cambian esos crates, `Cargo.toml`, `Cargo.lock` o los workflows (ahorran cuota: Windows cuenta doble y macOS diez veces); cada push a `develop` los corre siempre. No se usa `rust-lld` en Windows porque no se pudo comprobar en los runners de GitHub | Aplicado en la revisión final de la Fase 4 |
| ~~Clave de idempotencia al registrar~~ | **Decidido 2026-12-22 (opción A):** cada envío lleva una clave única y el servidor nunca registra dos veces la misma | Fase 6 (D1, Tareas 2 a 4) |
| ~~Corregir los saldos iniciales cuando ya hay operaciones~~ | **Decidido 2026-12-22 (opción A):** un ajuste de costo de lo que queda del inventario inicial, sin tocar ventas ni reportes anteriores | Fase 6 (D2, Tareas 2, 5 y 6) |
| ~~Plan de la Fase 6 (Distribución)~~ y decisiones D1–D10 | **Aprobadas el 2026-12-22 (§18 puntos 50 a 60), todas como se recomendaron:** D3-A (código para configurar un servidor nuevo), D4-A (cada versión queda en borrador y el dueño la publica), D5-A (AppImage se actualiza sola; `.deb` y AUR avisan), D6-A (el dueño sube la receta de AUR), D7-A (intentar la actualización en macOS; si no pasa la prueba, solo aviso), D8-A (30 minutos solo para compilar versiones), D9-A (Docker Compose con Caddy y PostgreSQL), D10 (entran los tres pendientes de la Fase 5). También 13 decisiones del agente, que están en el [plan](superpowers/plans/2026-12-22-phase-6-distribution.md): el dueño no vetó ninguna al aprobarlo (§18 punto 60) | En curso en la Fase 6 |
| Pregunta para un contador: qué FIX usar | El CFF art. 20 usa el FIX publicado el día anterior; GridFlow sugiere el del día (§7.2). No se cambia nada hasta tener la respuesta (§18 punto 48). El tipo de cambio siempre se puede escribir a mano | Cuando puedas consultarlo |
| Cuenta bot para los agentes | Hoy los agentes usan tu cuenta de GitHub | Opcional |
| ~~Régimen fiscal~~ | **Decidido:** selector en la configuración con presets (RESICO PF, Actividad Empresarial, persona moral general) y opción "sin régimen" | Se implementa en la Fase 3 (T10 y T14) |
| ~~Plan de la Fase 3 (Reportes)~~ y decisiones D1–D7 | **Aprobadas el 2026-12-18:** D1-A (salidas con fecha atrasada solo de capas con fecha ≤ la de la salida), D2-B (aviso de tipo de cambio contra el último registrado, 10 %), D3-A (con ISR estimado, la utilidad neta usa solo el estimado), D4-A (la BD suma, Rust arma el reporte), D5-A (fuente Inter), D6-A (logo dentro de la BD), D7-A (siempre calcular al pedir) | Aplicadas en la Fase 3. D7-A medido en T25 y en la revisión final (compilación release, SQLite / PostgreSQL). Con los índices de la migración 0010, con ~1 año de una tienda (2,000 líneas de compra y 20,000 de venta) el reporte de inventario tarda 0.10 s / 0.04 s y el paquete PDF anual 0.45 s / 0.26 s; con 4 veces ese volumen (8,000 y 80,000 líneas), 0.63 s / 0.44 s y 1.6 s / 0.9 s: el paquete en SQLite ya se acerca a los 2 s. Sin esos índices, el inventario tardaba 2.8 s / 5.7 s con 1 año y 215 s / 130 s con 4 |
| ~~Plan de la Fase 4 (App de escritorio)~~ y decisiones D1–D9 | **Aprobadas el 2026-12-18 (§18 puntos 21 a 35):** D1-A (FemtoVG y, si falla, modo por software; cambiado el 2026-12-19 por D9-A: el procesador dibuja por defecto y FemtoVG es opcional, §18 punto 37), D2-B (crate `gridflow-client`), D3-B (sin almacén seguro, la sesión no se guarda; reemplaza el "archivo cifrado" del §6), D4-A (traducción con `@tr()` y archivos `.po`), D5-A (pruebas sin ventana), D6-A (montos con "." y ","; otro formato, en un fork), D7-C (agrupar en "Otros" y acomodar etiquetas: 3 %, máximo 8 nodos), D8-B (Swagger UI incluido), D9-B (≤ 150 MB en reposo, optimizando lo más posible). También: respaldo y mudanza a PostgreSQL en la Fase 4 (la mudanza pasa a la Fase 5 si la copia no puede ser exacta, T10), solo el dueño cambia contraseñas y ve y cierra todas las sesiones, ventana mínima de 1280 × 720 | Se aplican en la Fase 4; D9 se mide en T33. Detalle en el §18 del diseño. El punto 36 (panel "Mi cuenta" para todos los roles) es una propuesta del agente que el dueño aún puede vetar |
| ~~Release v0.2.0~~ | Primera versión en `main` (fases 1 y 2) | ✅ 2026-12-18 |

## A futuro, ya decidido

| Tema | Qué es | Cuándo |
|------|--------|--------|
| "Olvidé mi contraseña" en el modo local | Una opción en la pantalla de inicio de sesión para poner una contraseña nueva sin otro programa (§18 punto 68) | Tarea propia después de la 0.3.0 |

## Cómo funciona el loop

```mermaid
flowchart LR
    A[Siguiente tarea<br/>del plan] --> B[Rama<br/>feature/pN-tNN]
    B --> C[Implementa<br/>con TDD]
    C --> D[PR a develop]
    D --> E{Revisor<br/>independiente}
    E -- cambios --> C
    E -- aprobado --> F{CI verde}
    F -- no --> C
    F -- sí --> G[Merge a develop]
    G --> A
```

Reglas completas en [`AGENTS.md`](../AGENTS.md). Este archivo se actualiza al terminar cada tarea o fase.
