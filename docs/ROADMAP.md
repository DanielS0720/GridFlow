# GridFlow — Hoja de ruta

Vista rápida del avance. El diseño completo está en [`specs/2026-12-16-gridflow-design.md`](superpowers/specs/2026-12-16-gridflow-design.md) (§14 Fases) y cada fase tiene su plan en [`superpowers/plans/`](superpowers/plans/).

**Leyenda:** ✅ terminada · 🔄 en curso · 📝 plan por escribir

```mermaid
flowchart LR
    F1["1 · Fundaciones<br/>✅"]:::done --> F2["2 · Compra-venta<br/>✅"]:::done
    F2 --> F3["3 · Reportes<br/>📝"]:::todo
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
| 3 | **Reportes** | Estado de resultados, Sankey, PDF con Typst, marca del negocio, comparativos, reporte de IVA | — | 📝 |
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

## Decisiones pendientes del dueño

| Tema | Por qué importa | Cuándo decidir |
|------|-----------------|----------------|
| ~~Límite de intentos de login~~ | **Decidido (2A):** por IP y por usuario, con bloqueo temporal y respuesta 429 | Se implementa antes del modo servidor (Fase 6) |
| Documentación `/docs` sin internet | Hoy la pantalla de `/docs` descarga su código de un CDN; en la app de escritorio sin internet no cargaría | Fase 4 |
| ~~Checks obligatorios en `develop`~~ | **Decidido:** `lint` y `test-linux` obligatorios; Windows y macOS corren sin bloquear; el dueño puede saltar la regla (fallback Docker) | Activo desde 2026-12-17 |
| Cuenta bot para los agentes | Hoy los agentes usan tu cuenta de GitHub | Opcional |
| ~~Régimen fiscal~~ | **Decidido:** selector en la configuración con presets (RESICO PF, Actividad Empresarial, persona moral general) y opción "sin régimen" | Se implementa en la Fase 3 |
| Plan de la Fase 3 (Reportes) | El loop se detiene al terminar una fase: el plan se escribe con la Fase 2 ya en `develop` y hay que aprobarlo | En preparación |
| Release v0.2.0 | Primera versión en `main` (fases 1 y 2) | El dueño une el PR `develop → main` |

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
