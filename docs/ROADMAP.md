# GridFlow — Hoja de ruta

Vista rápida del avance. El diseño completo está en [`specs/2026-12-16-gridflow-design.md`](superpowers/specs/2026-12-16-gridflow-design.md) (§14 Fases) y cada fase tiene su plan en [`superpowers/plans/`](superpowers/plans/).

**Leyenda:** ✅ terminada · 🔄 en curso · 📝 plan por escribir

```mermaid
flowchart LR
    F1["1 · Fundaciones<br/>✅"]:::done --> F2["2 · Compra-venta<br/>✅"]:::done
    F2 --> F3["3 · Reportes<br/>✅"]:::done
    F3 --> F4["4 · App de escritorio<br/>📝"]:::todo
    F4 --> F5["5 · Producción<br/>📝"]:::todo
    F5 --> F6["6 · Distribución<br/>📝"]:::todo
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
| 4 | **App de escritorio** | Slint, modo local (API incrustada) y remoto, todas las pantallas, ayuda contextual, español/inglés | — | 📝 |
| 5 | **Producción** | Materias primas, recetas, órdenes de producción, mermas, unidades de medida | — | 📝 |
| 6 | **Distribución** | Instaladores (Windows, macOS, Linux), Docker, documentación de despliegue, README | — | 📝 |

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

## Decisiones pendientes del dueño

| Tema | Por qué importa | Cuándo decidir |
|------|-----------------|----------------|
| ~~Límite de intentos de login~~ | **Decidido (2A):** por IP y por usuario, con bloqueo temporal y respuesta 429 | Se implementa antes del modo servidor (Fase 6) |
| Documentación `/docs` sin internet | Hoy la pantalla de `/docs` descarga su código de un CDN; en la app de escritorio sin internet no cargaría | Fase 4 |
| ~~Checks obligatorios en `develop`~~ | **Decidido:** `lint` y `test-linux` obligatorios; Windows y macOS corren sin bloquear; el dueño puede saltar la regla (fallback Docker) | Activo desde 2026-12-17 |
| Cuenta bot para los agentes | Hoy los agentes usan tu cuenta de GitHub | Opcional |
| ~~Régimen fiscal~~ | **Decidido:** selector en la configuración con presets (RESICO PF, Actividad Empresarial, persona moral general) y opción "sin régimen" | Se implementa en la Fase 3 (T10 y T14) |
| ~~Plan de la Fase 3 (Reportes)~~ y decisiones D1–D7 | **Aprobadas el 2026-12-18:** D1-A (salidas con fecha atrasada solo de capas con fecha ≤ la de la salida), D2-B (aviso de tipo de cambio contra el último registrado, 10 %), D3-A (con ISR estimado, la utilidad neta usa solo el estimado), D4-A (la BD suma, Rust arma el reporte), D5-A (fuente Inter), D6-A (logo dentro de la BD), D7-A (siempre calcular al pedir) | Aplicadas en la Fase 3. D7-A medido en T25 y en la revisión final (compilación release, SQLite / PostgreSQL). Con los índices de la migración 0010, con ~1 año de una tienda (2,000 líneas de compra y 20,000 de venta) el reporte de inventario tarda 0.10 s / 0.04 s y el paquete PDF anual 0.45 s / 0.26 s; con 4 veces ese volumen (8,000 y 80,000 líneas), 0.63 s / 0.44 s y 1.6 s / 0.9 s: el paquete en SQLite ya se acerca a los 2 s. Sin esos índices, el inventario tardaba 2.8 s / 5.7 s con 1 año y 215 s / 130 s con 4 |
| ~~Release v0.2.0~~ | Primera versión en `main` (fases 1 y 2) | ✅ 2026-12-18 |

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
