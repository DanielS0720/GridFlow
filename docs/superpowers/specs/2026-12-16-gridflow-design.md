# GridFlow — Documento de diseño

- **Fecha:** 2026-12-16
- **Estado:** aprobado por el dueño (2026-12-16)
- **Repo:** `DanielS0720/GridFlow` (público)

> Convención: lo marcado **[Decisión del dueño]** lo eligió el dueño del proyecto en la sesión de diseño. Lo marcado **[Propuesta]** es una decisión técnica tomada por el diseñador, sujeta a revisión.

---

## 1. Propósito

GridFlow es un sistema open source para que un negocio pequeño registre **ventas, compras, gastos, inventario y producción**, y obtenga **reportes financieros con estilo corporativo** (al nivel de un reporte trimestral de Nvidia), con **diagramas Sankey** del estado de resultados como pieza central.

Tiene dos propósitos simultáneos, ambos de primer nivel:

1. **Uso real:** el dueño lo usará en su propio negocio de compra-venta de hardware (proveedores que cotizan en USD). Su hermana lo usará en una pastelería (producción con recetas y mermas). Un contador podrá consultarlo en el futuro.
2. **Portafolio:** el repo público debe demostrar arquitectura limpia en Rust, una API documentada, una app nativa ligera y reportes visualmente destacados.

No es un producto SaaS ni se monetizará.

## 2. Metas

- Registrar ventas, compras, gastos, inventario y producción con rigor contable (NIF mexicanas como referencia, sin atarse a México).
- Generar reportes PDF corporativos y diagramas Sankey idénticos en la app y en el PDF.
- Que cada usuario decida dónde viven sus datos: en su PC, en un VPS o en una base de datos en la nube.
- App de escritorio **nativa y de bajo consumo de memoria**.
- API que cualquiera puede instalar y consultar, documentada con OpenAPI.
- Funcionar en Windows, macOS (Apple Silicon e Intel) y Linux (prioridad Ubuntu y Arch).
- Explicar dentro de la app cada concepto contable en lenguaje simple.

## 3. No-metas

- No es un SaaS multi-negocio: una instalación = un negocio.
- No emite ni timbra CFDI (queda a futuro).
- No calcula el ISR exacto por régimen fiscal (queda a futuro).
- No hace costeo industrial (mano de obra y gastos indirectos repartidos en el producto; queda a futuro).
- No soporta idiomas aparte de español e inglés.
- No firma los instaladores.

## 4. Anti-metas (fracasos aunque "funcione")

- **Una app que consume memoria como Electron o un webview.** Es la razón de usar Rust.
- **Reportes ya entregados que cambian solos** después de una corrección.
- **Centavos "fantasma"** por errores de redondeo.
- Un Sankey que se ve distinto en la app y en el PDF.
- Números que engañan: márgenes falsos por registrar inventario como gasto o un ISR estimado sin marcarlo como estimación.

## 5. Arquitectura

### 5.1 Cómo llega la app a los datos [Decisión del dueño: opción A]

La app de escritorio **siempre habla con la API** por HTTP. La API es la única dueña de las reglas de negocio.

```
Modo local:    App (Slint) ──HTTP 127.0.0.1──► API incrustada (Axum, mismo proceso) ──► SQLite (archivo)
Modo remoto:   App (Slint) ──HTTPS──────────► API en VPS/nube (Axum)               ──► PostgreSQL
```

- **Modo local:** la app arranca la API dentro de su propio proceso, en un hilo o runtime de Tokio en segundo plano, escuchando **solo en `127.0.0.1`** en un puerto libre. Al cerrar la app, la apaga.
- **Modo remoto:** la app se conecta a la URL de una API desplegada por el usuario.
- La app no toca la base de datos directamente nunca.

**Alternativas descartadas:** (B) la app conectada directo a la BD, que exige credenciales de BD en el cliente y duplica reglas; (C) un modo mixto, con dos caminos que mantener.

### 5.2 Estructura del repo [Decisión del dueño: un solo repo]

Workspace de Cargo [Propuesta para los nombres]:

```
GridFlow/
├── crates/
│   ├── core/        # dominio: tipos, reglas contables, PEPS, costo identificado,
│   │                # cálculo del estado de resultados, geometría del Sankey
│   ├── api/         # Axum: rutas REST, auth, OpenAPI, persistencia (SQLx), PDF (Typst)
│   └── desktop/     # Slint: interfaz; incrusta `api` para modo local
├── docs/
├── templates/       # plantillas Typst de reportes
└── .github/workflows/
```

- `core` **no depende** de base de datos, HTTP ni UI. Es lógica pura y fácil de probar.
- `desktop` depende de `api` (para incrustarla) y de `core` (para tipos y geometría del Sankey).

### 5.3 Stack técnico

| Pieza | Elección | Origen | Alternativas descartadas y motivo |
|---|---|---|---|
| Lenguaje | Rust | Dueño | Go: el recolector de basura usa más memoria; sus GUIs son peores |
| UI de escritorio | **Slint** (1.x) | Dueño | Tauri y Dioxus (webview: memoria; Tauri además no es Rust); iced (API inestable antes de la 1.0); egui (estética "herramienta") |
| Framework API | **Axum** | Dueño | Actix (otro estilo, ventaja de velocidad irrelevante aquí); Rocket (mantenimiento irregular) |
| Estilo API | **REST + OpenAPI** | Dueño | — |
| Base de datos | **SQLite y PostgreSQL**, el usuario elige | Dueño | Solo SQLite (no sirve en nubes administradas); solo PostgreSQL (rompe el modo local "abrir y listo") |
| Acceso a BD | **SQLx** | Propuesta | Habla con ambos motores y es async sobre Tokio |
| PDF | **Typst** incrustado como librería | Dueño | printpdf/genpdf (diseño a mano, inmantenible); Chrome headless (memoria) |
| Hash de contraseñas | **Argon2id** | Propuesta | — |
| Sesiones | **Tokens opacos guardados en BD** | Dueño | JWT (no se puede revocar antes de que expire) |
| Aritmética decimal | **rust_decimal** para cálculos intermedios | Propuesta | Flotantes (inexactos) |
| Generación de OpenAPI | **utoipa** + Swagger UI o Scalar | Propuesta | — |

## 6. Usuarios y acceso [Decisión del dueño: opción B]

- Inicio de sesión con usuario y contraseña, en modo local y en modo remoto.
- Roles:
  - **Dueño:** todo, incluida la gestión de usuarios, la configuración y el cierre de periodos.
  - **Lector:** solo consulta reportes y registros (pensado para el contador).
  - **Capturista:** registra operaciones, sin configuración ni cierres. [Propuesta: el costo de agregarlo es bajo]
- El primer usuario se crea en la configuración inicial y es dueño.
- Sesiones: token aleatorio y opaco que la BD guarda como hash, con expiración y **revocación inmediata** (cerrar sesión, quitar un usuario, ver y cerrar las sesiones activas).
- La app guarda el token en el almacén seguro del sistema operativo: Windows Credential Manager, macOS Keychain o Linux Secret Service. **Respaldo:** si no hay Secret Service (Arch mínimo), un archivo cifrado. [Reemplazado: §18 punto 23]
- En modo remoto se exige HTTPS. Se documenta el despliegue detrás de un proxy inverso con TLS (Caddy, por ejemplo). [Propuesta]
- Una instalación = un negocio. La hermana tendrá **su propia instalación** (con su propia API y BD), aunque comparta VPS.

## 7. Modelo contable

### 7.1 Dinero [Propuesta aceptada por el dueño]

- Todo monto se guarda como **entero en la unidad mínima** de su moneda (centavos para MXN y USD).
- Los tipos de cambio se guardan como entero con **6 decimales implícitos**.
- Los cálculos con división (costo promedio de una receta, prorrateos) usan `rust_decimal` y una **regla de redondeo fija y documentada** (redondeo a la mitad hacia arriba, aplicado por línea). [Propuesta para la regla exacta]
- Nunca se usan flotantes para dinero, ni en la BD ni en el código.

### 7.2 Monedas y tipo de cambio [Decisión del dueño]

- Cada instalación tiene una **moneda principal** (MXN para el dueño), configurable. Todos los reportes salen en esa moneda.
- Cada operación puede registrarse en **otra moneda**. Se guardan el monto original, la moneda, el tipo de cambio usado y el equivalente en moneda principal, **fijado al registrar** (no se recalcula si el tipo de cambio cambia después).
- **Fuente automática del tipo de cambio:** Banxico, tipo de cambio FIX vía la API del SIE, con clave de acceso gratuita que configura el usuario.
- La fuente es **configurable o desactivable** por instalación. Si está desactivada, el tipo de cambio se captura a mano.
- [Propuesta] El valor sugerido siempre es editable antes de confirmar la operación.
- [Propuesta] Se usa el FIX publicado para la fecha de la operación; si es inhábil, el último publicado. Diseñar la fuente como una interfaz (trait) para que se puedan agregar otras.

### 7.3 Impuestos [Decisión del dueño]

- **IVA desglosado en cada línea:** subtotal + impuesto = total, con tasas configurables (16 %, 8 %, 0 %, exento; editables por instalación para otros países).
- El IVA **no es costo ni ingreso**: no aparece como flujo del Sankey. Hay un reporte aparte de **IVA cobrado vs. IVA pagado** (saldo a pagar o a favor).
- **El IVA se reconoce por flujo de efectivo** (LIVA: se causa al cobrar o pagar efectivamente). Una venta a crédito genera IVA *trasladado pendiente*, que pasa a *trasladado efectivamente cobrado* en proporción a cada cobro. Lo mismo para el IVA acreditable de las compras con cada pago. El reporte de IVA de un periodo usa los cobros y pagos de ese periodo.
- **ISR:**
  - Los pagos reales se registran como gasto de nivel *Impuestos → ISR*.
  - **ISR estimado:** tasa configurable (sobre ingresos o sobre utilidad de operación). Aparece en los reportes como flujo **"ISR estimado"**, marcado claramente como estimación. **Desactivado por defecto** hasta que el usuario configura una tasa.
  - [Propuesta] En un periodo con ISR pagado y estimado, el reporte muestra ambos sin sumarlos dos veces. Regla: la estimación cubre el periodo actual y los pagos se muestran en el periodo en que ocurrieron; la presentación exacta se define en la plantilla.

### 7.4 Niveles y categorías (lo que alimenta el Sankey) [Decisión del dueño]

**Niveles fijos** (definidos por GridFlow, siguen el estado de resultados):

1. Ingresos
2. Costo de ventas (incluye la línea visible **Mermas**) [Propuesta: mermas como sub-nodo visible del costo de ventas]
3. Gastos de operación (incluye la línea fija **Depreciación**, ver 7.9)
4. Otros ingresos / otros gastos (incluye las líneas fijas **Utilidad/Pérdida cambiaria**, ver 7.8)
5. Impuestos (ISR)

**Subcategorías libres:** el usuario las crea y cada una cuelga de un nivel fijo. La instalación inicial trae un juego de ejemplo editable.

Flujo del Sankey:
```
Subcategorías de ingreso → Ingresos → { Costo de ventas → [Mermas, …], Utilidad bruta }
Utilidad bruta → { Gastos de operación → [subcategorías], Utilidad de operación }
Utilidad de operación ± Otros → { Impuestos (ISR / ISR estimado), Utilidad neta }
```
Si el resultado es pérdida, el Sankey lo representa sin romperse (rojo). [Propuesta: el diseño visual de pérdidas se define en la implementación]

### 7.5 Inventario [Decisión del dueño: inventario completo, perpetuo]

Base normativa: NIF C-4 y LISR art. 41 y 76-XIV. El costo se reconoce **al vender** (costo de lo vendido), no al comprar.

- **Tipos de producto:**
  - **Mercancía de reventa:** se compra y se vende tal cual.
  - **Materia prima:** se compra y se consume en producción.
  - **Producto terminado:** se produce y se vende.
  - **Servicio:** sin inventario.
- **Método de costeo:**
  - **PEPS** por defecto: cada entrada crea una *capa* (cantidad, costo unitario en moneda principal) y las salidas consumen primero las capas más antiguas.
  - **Costo identificado** para los productos marcados **"con número de serie"**: cada pieza tiene su serie y costo, y la venta exige indicar la serie vendida.
  - **Aviso por umbral:** si el costo unitario de un producto supera un monto configurable (por defecto $50,000 MXN, referencia LISR art. 41 3er párrafo, **pendiente de verificar con un contador**), GridFlow sugiere marcarlo "con número de serie". Es desactivable.
- **No hay costo promedio.** El dueño eligió PEPS + identificado.
- No se permiten existencias negativas. [Propuesta: una venta sin existencia suficiente se rechaza]

### 7.6 Producción [Decisión del dueño: opción B]

- **Recetas:** un producto terminado tiene una receta (lista de materias primas y cantidades, con unidad de medida) que produce N unidades. [Decisión del dueño: Fase 5, los insumos también pueden ser productos terminados, §18 punto 42]
- **Orden de producción:** "produje N unidades de X". Consume materias primas vía PEPS y crea una capa de producto terminado cuyo costo unitario = costo de materias primas consumidas / N.
- **Mermas:** registrar "se desecharon N unidades" de cualquier producto con inventario. Saca el inventario vía PEPS y lo registra como costo en la línea **Mermas**.
- [Decisión del dueño: Fase 5, §18 punto 38] Unidades de medida con conversión simple (kg ↔ g, L ↔ mL, pieza). La materia prima se compra en una unidad (bulto de 25 kg) y la receta usa otra (500 g).
- Fuera de alcance: mano de obra, gastos indirectos, producción en proceso.

### 7.7 Corrección de errores y cierre de periodo [Decisión del dueño: opción B]

- Los registros confirmados **no se editan ni se borran**. Una corrección = **cancelación** (GridFlow genera el movimiento contrario, ligado al original) + un registro nuevo. La app ofrece "Corregir", que hace ambas cosas con el formulario prellenado.
- **Cierre de periodo:** el dueño cierra un mes. Ninguna operación puede afectar un periodo cerrado; las cancelaciones de operaciones de periodos cerrados se registran en el periodo abierto actual.
- Cancelar una entrada de inventario cuyas capas ya se consumieron. [Propuesta] **Se rechaza** si la capa ya se consumió parcial o totalmente; el usuario debe registrar un ajuste de inventario en el periodo actual. Esto evita recalcular PEPS en cascada.
- [Propuesta] **Ajustes de inventario** (conteo físico vs. sistema) como operación propia, que va a Mermas o a Otros según su tipo.

**Devoluciones y descuentos** [Propuesta, revisada tras la revisión del diseño]: son operaciones propias, no cancelaciones.
- **Devolución de cliente** (total o parcial): reduce el ingreso y el IVA correspondientes. La mercancía regresa al inventario **a su costo original**: se recrea la capa PEPS con el costo con que salió, en la fecha de la devolución. En productos con número de serie, regresa **esa misma pieza**. Se permite contra ventas de periodos cerrados, y su efecto cae en el periodo actual.
- **Devolución a proveedor** (total o parcial): reduce el inventario de la capa de esa compra (o de la pieza con serie) y el IVA acreditable. Si esa capa ya se consumió, se rechaza y se usa un ajuste.
- **Descuento / nota de crédito** (de ventas o de compras), sin movimiento de inventario: reduce el ingreso o el costo y su IVA. Un descuento de compra sobre mercancía ya vendida va a costo de ventas; si la mercancía sigue en existencia, ajusta la capa. [Propuesta: el constructor puede simplificar enviándolo siempre a costo de ventas si la capa ya está parcialmente consumida]
- Si la operación original está pendiente de cobro o pago, la devolución o el descuento reducen ese saldo pendiente (ver 7.8).

**Saldos iniciales** [Propuesta]: operación **"Apertura"** para negocios existentes, fechada el día anterior al primer periodo de uso. Carga:
- inventario existente (capas con costo, piezas con número de serie);
- saldos de cuentas de dinero;
- cuentas por cobrar y por pagar pendientes (con su IVA pendiente);
- activos fijos ya existentes (con depreciación acumulada).

La apertura **no aparece** en el estado de resultados ni en el reporte de IVA. Es única, y antes de usarse cualquier otra operación puede rehacerse; después queda sujeta a las reglas de cancelación.

### 7.8 Crédito, cobros, pagos y cuentas de dinero [Decisión del dueño: opción B]

- **Cuentas de dinero:** el usuario crea las suyas (caja, banco, tarjeta…), cada una en una moneda. GridFlow muestra el saldo de cada una.
- Ventas y compras pueden ser **de contado** (se indica la cuenta de dinero y queda pagada) o **a crédito** (queda pendiente, con fecha de vencimiento opcional).
- **Cobros y pagos**, parciales o totales, se aplican a una o varias operaciones pendientes y se hacen desde o hacia una cuenta de dinero.
- Los gastos también pueden quedar pendientes de pago (por ejemplo, un recibo de luz).
- **Transferencias** entre cuentas de dinero y **aportaciones y retiros del dueño**: no afectan el estado de resultados.
- **Diferencia cambiaria:** si una operación en moneda extranjera se cobra o paga con un tipo de cambio distinto al registrado, la diferencia se calcula automáticamente y va a *Otros ingresos/gastos → Utilidad/Pérdida cambiaria*. [Propuesta: solo diferencia *realizada* al cobrar o pagar. La revaluación de saldos al cierre queda a futuro]
- **Reportes nuevos:** cuentas por cobrar (quién me debe, antigüedad), cuentas por pagar (a quién le debo, vencimientos) y saldos y movimientos de cuentas de dinero.
- **Partida doble interna:** cada operación genera automáticamente asientos balanceados (cargo = abono) sobre un **catálogo de cuentas interno fijo** que define GridFlow: inventario, clientes, proveedores, IVA trasladado/acreditable pendiente y efectivo, bancos, activos fijos, depreciación acumulada, capital, y una cuenta por cada nivel del estado de resultados. El usuario **no ve ni captura asientos**: el libro es la fuente de verdad de los reportes. Garantiza un cuadre verificable (suma de cargos = suma de abonos) y permite agregar el balance general a futuro sin cambiar el modelo. Las cancelaciones generan el asiento inverso.

### 7.9 Activos fijos [Decisión del dueño: opción B]

- **Alta de activo:** nombre, categoría (equipo de cómputo, mobiliario, maquinaria, vehículo, otro), costo (con IVA acreditable desglosado y moneda), fecha de inicio de uso y **tasa de depreciación anual** o vida útil. Es una compra, así que puede ser de contado o a crédito.
- **Tasas sugeridas por categoría**, editables, tomadas de LISR art. 34 como referencia (por ejemplo, equipo de cómputo 30 %, mobiliario 10 %). [Propuesta: el constructor verifica los valores vigentes]
- **Depreciación en línea recta, mensual.** Se genera automáticamente para cada mes de uso y aparece en *Gastos de operación → Depreciación*. [Propuesta: empieza el mes siguiente al inicio de uso. Se calcula al consultar o cerrar un periodo]
- **Baja de activo** (venta o desecho): registra el valor pendiente de depreciar y, si se vende, la utilidad o pérdida en *Otros ingresos/gastos*.
- Reporte: lista de activos con costo, depreciación acumulada y valor en libros.

## 8. Reportes

### 8.1 Periodos [Decisión del dueño]

- Mensual, trimestral, anual y rango personalizado.
- **Comparativos automáticos:** vs. periodo anterior y vs. mismo periodo del año anterior.
- **Inicio de año fiscal configurable** (enero por defecto).

### 8.2 Reportes del MVP [Propuesta]

1. **Estado de resultados** con Sankey, KPIs (ingresos, utilidad bruta y margen, utilidad de operación y margen, utilidad neta y margen) y comparativos.
2. **Desglose de gastos** por nivel y subcategoría.
3. **Ventas** por subcategoría y producto.
4. **Inventario:** existencias y valuación a la fecha; mermas del periodo.
5. **IVA:** cobrado vs. pagado, por flujo de efectivo.
6. **Cuentas por cobrar y por pagar**, con antigüedad y vencimientos.
7. **Cuentas de dinero:** saldos y movimientos.
8. **Activos fijos:** costo, depreciación acumulada y valor en libros.

### 8.3 Generación [Decisión del dueño: la API genera los reportes]

- La API entrega cada reporte en tres formas: **JSON** (datos), **SVG/PNG** (Sankey) y **PDF** (reporte completo).
- El PDF se compone con **Typst** desde plantillas en `templates/`, en el idioma elegido.
- La **geometría del Sankey** (nodos, anchos, curvas como comandos de trazo SVG) se calcula **una sola vez en `core`**:
  - la API la usa para generar el SVG, el PNG y el PDF;
  - la app la dibuja con el elemento `Path` de Slint, que acepta comandos SVG. Hover e interacción con detección de clics calculada en Rust.
- Estilo: corporativo, sobrio, tipografía limpia, mucho espacio en blanco, KPIs grandes con variación porcentual (▲/▼), al estilo de un reporte de resultados de una empresa pública.

### 8.4 Identidad del negocio [Decisión del dueño]

- Configurable por instalación: **logo** (PNG, JPG o SVG subido por el usuario), **nombre y datos del negocio**, y **colores de marca** (principal, secundario, acento).
- Los colores de marca se aplican a encabezados, títulos y acentos.
- [Propuesta] **Los colores con significado son fijos:** verde = utilidad, rojo = costo o pérdida.
- El logo y la marca de GridFlow los diseña el dueño más adelante. Mientras tanto, se usa texto.

## 9. Persistencia [Decisión del dueño: SQLite + PostgreSQL]

- **Local:** SQLite, archivo en el directorio de datos del usuario según el sistema operativo. Lo crea automáticamente la app. [Propuesta]
- **Remoto:** PostgreSQL en la ubicación que el usuario configure (VPS, Supabase, Neon, RDS, …).
- **Migraciones:** versionadas con SQLx, una carpeta por motor. El esquema se mantiene equivalente en ambos.
- **Pruebas:** la suite de integración corre contra **ambos motores** en CI.
- **Herramienta de migración** SQLite → PostgreSQL (comando o acción en la app) para mudarse de local a servidor. [Decisión del dueño: Fase 4, §18 punto 32]
- **Respaldos:** [Decisión del dueño: Fase 4, §18 punto 31] botón de respaldo en la app y endpoint de exportación (archivo completo). Para SQLite se usa la API de respaldo en línea (véase §18 punto 30, decisión 13: `VACUUM INTO`); para PostgreSQL se documenta `pg_dump`.

## 10. API

- REST, con prefijo de versión `/api/v1`. [Propuesta]
- Documentación OpenAPI generada desde el código y servida en `/docs`, con interfaz para probarla desde el navegador. **Toda la documentación de la API está en inglés** (descripciones, ejemplos y mensajes de error) [Decisión del dueño], para un alcance mayor.
- Errores en formato uniforme (JSON con código y mensaje). [Propuesta]
- Desplegable como **binario único** o **imagen Docker**. Configuración por archivo y/o variables de entorno: URL de BD, puerto, clave de Banxico. [Propuesta]

## 11. App de escritorio

- **Slint**, interfaz nativa sin webview.
- Al arrancar se elige el modo: **local** (crea o abre la BD SQLite) o **conectar a servidor** (URL). Se recuerda la elección.
- Pantallas mínimas [Propuesta]: inicio de sesión, tablero (KPIs + Sankey del mes), ventas, compras, gastos, cobros y pagos, cuentas de dinero, productos e inventario, activos fijos, producción y mermas, apertura, reportes (ver, descargar PDF/PNG), configuración (negocio, marca, moneda, impuestos, tipo de cambio, ISR estimado, cierre de periodos, usuarios, idioma).
- **Ayuda contextual:** cada concepto (PEPS, costo identificado, merma, utilidad bruta, ISR estimado, cierre de periodo, …) tiene un "¿Qué es esto y cómo afecta mis números?" con un ejemplo, en ambos idiomas.
- El crédito "Hecho con Slint" se muestra en la ventana "Acerca de" (requisito de la licencia gratuita de Slint).

## 12. Plataformas y distribución [Decisión del dueño]

- Windows (`.msi`), macOS (`.dmg`, Apple Silicon e Intel), Ubuntu/Debian (`.deb`), Arch (AUR), cualquier distro (AppImage), API (Docker + binario).
- **GitHub Actions** compila los instaladores automáticamente al crear una etiqueta de versión y los deja en *Releases* como **borrador**; solo el dueño lo publica (cambiado el 2026-12-22, §18 punto 53).
- **Sin firma de código.** El README explica cómo abrir la app ante los avisos de Windows SmartScreen y macOS Gatekeeper.

### 12.1 Actualizaciones [Decisión del dueño: opción B]

- **Actualización automática con Velopack.** Al abrir, la app consulta GitHub Releases. Si hay una versión nueva, muestra las notas del cambio en el idioma de la app (§18 punto 67) y ofrece "Actualizar": descarga el paquete completo, instala y reinicia (§18 punto 61).
- **Firma propia de las actualizaciones (minisign, gratuita):** la llave privada vive en un secreto de GitHub Actions y la llave pública va dentro de la app. La app rechaza cualquier paquete sin una firma válida. La llave es Ed25519 (§18 punto 62). No sustituye la firma de código de Microsoft o Apple.
- **Verificado al planear la fase de distribución (2026-12-22):** en Linux, Velopack funciona solo con AppImage. La AppImage se actualiza sola; con `.deb` y AUR la app solo avisa que hay versión nueva (§18 punto 54).
- **Datos:** la API aplica las migraciones al arrancar y, **antes de migrar**, crea un respaldo automático del archivo SQLite (para PostgreSQL, el procedimiento de respaldo se documenta).
- **Compatibilidad app ↔ servidor:** `GET /api/v1/health` informa la versión de la API y la versión de esquema. En modo remoto, si la app y la API son incompatibles, la app indica cuál de las dos hay que actualizar. El servidor se actualiza con `docker pull` + reinicio (documentado).
- Cada instalación (por ejemplo, la de la hermana) se actualiza de forma independiente.

## 17. Flujo de trabajo del repositorio [Decisión del dueño]

- **Ramas:**
  - `feature/<tarea>` sale de `develop` y vuelve por pull request.
  - `develop` integra el trabajo.
  - **Release:** pull request `develop → main`, etiqueta `vX.Y.Z` (que dispara los instaladores) y después merge `main → develop`.
  - `hotfix/<x>` sale de `main` y vuelve a `main` y a `develop`. [Propuesta]
- **Loop de agentes:** los planes se escriben para que los agentes iteren solos tarea por tarea, siguiendo las reglas en `AGENTS.md` en la raíz del repo.
  - **Autonomía (opción B):** un agente implementa la tarea en su rama, abre un PR a `develop`, y otro agente lo revisa. Si **CI pasa y el revisor aprueba, el PR se integra solo a `develop`**.
  - **`main` y los releases siempre requieren la aprobación del dueño.**
  - El loop **se detiene y avisa** si falla algo que no puede resolver, si una tarea requiere una decisión de arquitectura (son del dueño) o si termina una fase.
- **CI sin costo:** GitHub Actions (gratis para repos públicos en runners estándar). Si la cuota no está disponible, la misma suite corre en local con `docker compose -f docker-compose.ci.yml run --rm ci`, y ese resultado sirve como requisito para integrar a `develop`. En ese modo solo se prueba Linux; las pruebas de Windows y macOS quedan pendientes hasta que haya cuota o hasta el release.
- **Pruebas E2E:**
  - archivos **sin comentarios** y optimizados;
  - la suite completa debe durar **15 minutos como máximo** (objetivo 10): paralelismo, datos de prueba compartidos donde sea seguro y nada de esperas fijas;
  - CI falla si la suite excede el límite.

## 13. Idioma y licencia [Decisión del dueño]

- Interfaz, ayuda y reportes en **español e inglés**. Ningún otro idioma.
- Código, comentarios y nombres en el repo **en inglés**. README en inglés con versión en español. [Propuesta]
- Licencia **MIT + Apache 2.0** (doble licencia, estándar en Rust). Slint se usa bajo su licencia gratuita para escritorio, que requiere el crédito.

## 14. Fases [Propuesta aceptada: comercio primero]

1. **Fundaciones:** workspace, `core` con tipos de dinero, moneda, impuestos y libro de partida doble interno; API con auth y usuarios; esquema en ambos motores; CI.
2. **Compra-venta:** productos, compras, ventas, gastos, contado y crédito, cobros y pagos, cuentas de dinero, PEPS + costo identificado, tipo de cambio Banxico y diferencia cambiaria, devoluciones y descuentos, cancelaciones, cierre de periodo, apertura, activos fijos con depreciación.
3. **Reportes:** estado de resultados, geometría del Sankey, PDF con Typst, marca del negocio, comparativos, IVA.
4. **App de escritorio:** Slint, modo local con API incrustada, modo remoto, todas las pantallas, ayuda contextual, i18n.
5. **Producción:** materias primas, recetas, órdenes de producción, mermas, unidades de medida.
6. **Distribución:** instaladores para todas las plataformas, Docker, documentación de despliegue, README.

El modelo de datos contempla producción desde la fase 1 para no rehacer nada después.

## 15. A futuro (fuera de este diseño)

- Facturación electrónica: guardar el folio fiscal (UUID) y adjuntar el XML/PDF del CFDI.
- Cálculo exacto de ISR por régimen fiscal.
- Costeo industrial (mano de obra y gastos indirectos).
- Firma de código de los instaladores.
- Balance general y libro mayor visibles (el libro interno ya los permite).
- Revaluación cambiaria de saldos pendientes al cierre de periodo.

## 16. Queda a criterio del constructor

- Esquema exacto de tablas, nombres de endpoints y estructura de módulos dentro de cada crate.
- Diseño visual detallado de pantallas y plantillas PDF, dentro del estilo descrito.
- Librería de i18n para textos fuera de Slint (API y PDF).
- Estrategia exacta de pruebas, más allá de "integración contra ambos motores y pruebas unitarias del dominio en `core`".

## 18. Decisiones posteriores a la aprobación

**2026-12-17, al terminar la Fase 1** [Decisión del dueño]:

1. **Transacciones (opción 1B):** el almacenamiento ofrece un objeto de transacción (`Store::begin()` → `StoreTx`, con métodos pequeños y `commit`). Las reglas de negocio (PEPS, IVA, cobros, asientos) se escriben una sola vez en Rust; cada motor de BD solo implementa lecturas, bloqueos y escrituras pequeñas. Descartadas: una función por operación (lógica duplicada en SQL para cada motor) y concurrencia optimista con reintentos (excesiva para pocos usuarios).
2. **Límite de intentos de login (opción 2A):** por IP y por usuario (por ejemplo, 5 fallos → 15 minutos de espera, respuesta 429). Se implementa antes de usar el modo servidor (Fase 6); en modo local la API solo escucha en `127.0.0.1`.
3. **Recuperar la contraseña del dueño (opción 3C):** comando `gridflow-api reset-owner <usuario>` en la terminal del servidor o de la PC (Fase 2) y restablecimiento por otro dueño desde la app (endpoint en la Fase 2, pantalla en la Fase 4).

**2026-12-17, al terminar la Fase 2** [Decisión del dueño]. Las respuestas a las preguntas Q1–Q15 son del 2026-12-17; las de las decisiones de arquitectura D1–D7 del plan de la Fase 3 son del 2026-12-18 y llevan su fecha dentro del punto:

4. **Salidas de inventario con fecha atrasada (Q1; D1-A, 2026-12-18):** una salida (venta, ajuste de salida, devolución a proveedor) con fecha D se rechaza si a esa fecha no había existencia. Solo cuentan las capas PEPS con fecha ≤ D que sigan disponibles; nunca se reasignan capas ni cambia el costo de ventas ya registrado (coherente con §4 y §7.7). Errores `409 insufficient_stock_at_date` y `409 serial_unavailable_at_date` (409, igual que `insufficient_stock`; aceptado el 2026-12-18). Descartadas: recalcular PEPS en cascada (cambia costos de periodos ya entregados o cerrados) y revisar solo la cantidad (una venta del día 5 podría llevar el costo de una compra del día 10, lo que rompe PEPS).
5. **Cobros y pagos con fecha anterior a su documento (Q2):** se rechazan con `422`. El 2026-12-18 el dueño aceptó extender la misma regla a devoluciones (de clientes y a proveedores) y a descuentos de venta y de compra con fecha anterior a su documento de origen.
6. **Tipo de cambio sospechoso (Q3; D2-B, 2026-12-18):** un cobro, pago o transferencia entre monedas distintas cuyo tipo de cambio implícito se aleja de la referencia se registra **con aviso** (`rate_deviation`), no se rechaza. Referencia: el último tipo de cambio registrado en GridFlow para esa moneda con fecha ≤ la de la operación; si no hay, el de la factura. Umbral: 10 %, fijo en el código (sin pantalla de configuración). Aplica también a transferencias entre cuentas de distinta moneda. Descartadas: comparar solo contra la factura (avisos falsos si el dólar se movió desde que se emitió) y contra el FIX de Banxico (necesita internet y clave al registrar).
7. **Códigos y nombres de producto (Q4):** el código (SKU) **y** el nombre son únicos sin distinguir mayúsculas de minúsculas.
8. **Saldo negativo en cuentas de dinero (Q5):** una operación que deja una cuenta de dinero por debajo de cero se registra con aviso (`negative_balance`); los sobregiros existen.
9. **Números de serie reutilizables (Q13):** los números de serie de piezas devueltas al proveedor o dadas de baja por ajuste pueden volver a usarse. Los de piezas vendidas siguen reservados, porque la devolución de un cliente trae esa misma pieza (§7.7).
10. **Régimen fiscal (§7.3):** selector en la configuración con presets `none` ("sin régimen", para quien no está inscrito ante el SAT; es el valor por defecto), `resico_pf`, `actividad_empresarial`, `persona_moral_general` y `custom`. Se implementa en la Fase 3 como "ISR estimado" claramente etiquetado, nunca asentado en el libro. El cálculo exacto del ISR por régimen sigue fuera de alcance (§3, §15).
11. **Cierre de periodo solo sobre meses terminados (Q11):** confirmado. Ya está implementado desde la Fase 2 (la fecha `through` debe ser ≤ la fecha UTC del servidor; si no, `422`). Sin cambios.
12. **Se queda así:** las reglas de ajustes de inventario, el IVA en devoluciones a crédito con tasas mixtas, cancelar la baja de un activo después de un cierre, la diferencia aceptada de 1 centavo por redondeo, las líneas con valor cero, la apertura, cobrar una factura ya liquidada o cancelada (Q14) y cobrar una factura ya cobrada por completo (Q15).
13. **Límite de intentos de login:** sigue en la Fase 6 (ver punto 2).
14. **Protección de `develop`:** los checks `lint` y `test-linux` son obligatorios; Windows y macOS corren sin bloquear; el dueño puede saltar la regla (respaldo: CI local en Docker). Activo desde el 2026-12-17.
15. **Paginación de `GET /operations`:** la lista ya no se corta en silencio en 500; se pagina con `limit` y un cursor.
16. **ISR pagado frente a ISR estimado (D3-A, 2026-12-18):** con la estimación activa, la utilidad neta usa solo el ISR estimado; el ISR pagado en el periodo se muestra aparte como dato informativo, con una nota que explica por qué la utilidad neta del reporte puede diferir de la del libro. Sin régimen o sin estimación, la utilidad neta resta el ISR registrado como gasto. Descartadas: completar hasta el estimado (mezcla meses) y restar ambos (doble conteo, que §7.3 prohíbe).
17. **Dónde se hacen las sumas de los reportes (D4-A, 2026-12-18):** la base de datos suma por cuenta y categoría (`GROUP BY`) y Rust arma los reportes, con todas las lecturas de un reporte dentro de una misma foto de solo lectura. La lógica contable se escribe una sola vez (como la decisión 1B). Descartadas: leer todas las líneas del libro y sumar en Rust (lento con PostgreSQL remoto) y un reporte completo en SQL por motor (duplica reglas contables).
18. **Tipografía de los reportes (D5-A, 2026-12-18):** Inter (licencia SIL OFL 1.1), incluida en el programa junto con su archivo de licencia, para que el Sankey se vea idéntico en el PDF, el PNG y la app (§4). Descartadas: las fuentes que trae Typst (serif "de tesis") y las del sistema (cada PC se vería distinto).
19. **Logo del negocio (D6-A, 2026-12-18):** se guarda dentro de la base de datos, para que viaje con el respaldo y la migración a PostgreSQL y funcione igual en modo local y en servidor. Límites: 1 MB y 4096 × 4096 px; PNG y JPG se verifican por su contenido real, no por el nombre. Un SVG se limpia al subirlo (se reescribe solo con formas, sin scripts ni referencias externas) y se guarda la versión limpia. Descartado: archivo en disco junto a la API (hay que montar un volumen y `pg_dump` no lo respalda).
20. **Reportes siempre calculados al pedirlos (D7-A, 2026-12-18):** sin caché; nunca se muestran datos viejos y un periodo cerrado no cambia. Se mide en la Tarea 25 de la Fase 3; si algún reporte tarda más de 2 s, se replantea.

**2026-12-18, al aprobar el plan de la Fase 4** [Decisión del dueño]:

21. **Motor que dibuja la pantalla (D1-A):** FemtoVG (OpenGL) y, si no hay OpenGL o falla, el modo por software; la configuración tendrá una opción de "modo de compatibilidad gráfica". [Reemplazado en parte: punto 37] Descartadas: Skia (la mejor calidad de texto, pero pesa en disco, compila lento y descarga binarios al compilar, lo que rompe la compilación sin internet) y solo software (más lento con ventanas grandes y sin aceleración). La Tarea 33 mide memoria, tiempo de dibujo y compara las curvas del Sankey en pantalla contra el PNG de la API; si la calidad no alcanza, se reporta al dueño antes de cerrar la fase.
22. **Cómo habla la app con la API (D2-B):** un crate nuevo, `gridflow-client`: un cliente async con un método por endpoint que reutiliza los tipos de la API, de modo que si la API cambia un tipo, el cliente deja de compilar y el error aparece al construir, no en uso. Se prueba sin interfaz contra la API real en memoria. Descartadas: llamar a `reqwest` desde las pantallas (llamadas regadas y difíciles de probar sin ventanas) y generar el cliente desde OpenAPI (agrega un generador y código duplicado que puede desfasarse de la API).
23. **Dónde se guarda la sesión si la PC no tiene almacén seguro (D3-B), reemplaza el §6:** el token de sesión vive solo en el almacén seguro del sistema (Windows Credential Manager, Llavero de macOS o Secret Service de Linux). En una PC sin almacén seguro (por ejemplo, un Arch mínimo) la sesión **no se guarda**: se inicia sesión en cada arranque, y la app lo avisa una vez. Esto **reemplaza** el "archivo cifrado" de respaldo que proponía el §6 (el texto del §6 se queda, con su marca). Descartadas: el archivo cifrado (la llave quedaría en el mismo disco, junto al archivo: protege lo mismo que un archivo simple, da una falsa sensación de seguridad y agrega código de cifrado que mantener) y un archivo simple con permisos 0600 (cualquier programa del mismo usuario, o quien copie el disco, puede leer el token, válido hasta 30 días).
24. **Traducción de la app (D4-A):** `@tr()` de Slint con archivos gettext `.po` incluidos en el programa y cambio de idioma sin reiniciar. Los textos fuente van en inglés y el español vive en `lang/es/LC_MESSAGES/gridflow-desktop.po`; una prueba revisa que cada texto tenga traducción. Los textos que arma Rust (errores, avisos, ayuda) se piden a un "global" de Slint para que también se traduzcan. Descartado: Fluent desde Rust (cada texto de pantalla sería una propiedad que Rust llena a mano: mucho código repetido y fácil de olvidar).
25. **Pruebas de la interfaz (D5-A):** pruebas sin ventana con el backend de pruebas de Slint (`i-slint-backend-testing`, con su versión exacta fijada porque es un crate interno), unos diez flujos clave contra la API incrustada sobre SQLite, más pruebas unitarias de la lógica de cada pantalla; todo el CI sigue bajo 15 minutos. Descartadas: probar solo la lógica (no detecta un botón mal conectado) y comparar capturas de pantalla (frágil: cambian con la fuente, el renderer y el sistema).
26. **Cómo se escriben los montos (D6-A):** siempre "." para decimales y "," para miles, en español y en inglés; lo escrito se convierte a centavos enteros, nunca a flotante, y un monto como "1.234,56" (formato europeo) se rechaza con un mensaje en vez de entenderse mal. Comentario del dueño: quien quiera otro formato puede hacer su propio *fork*. Descartado: un separador por idioma (en español de México también se usa ".", así que cambiarlo confundiría justo a los usuarios reales).
27. **Sankey con muchas categorías (D7-C):** se agrupan las categorías pequeñas y se acomodan las etiquetas. Reglas exactas: dentro de cada sección (ingresos, costo de ventas, gastos de operación), una categoría con **menos del 3 %** de los ingresos del periodo va a "Otros"; si aun así quedan **más de 8** nodos, se dejan las 7 mayores más "Otros"; "Otros" solo se crea si junta **al menos 2** categorías; Mermas y Depreciación nunca se agrupan. Al pasar el mouse sobre "Otros" se muestra cada categoría que contiene, y las tablas de los reportes siguen listando todas. Las etiquetas se acomodan para no encimarse y la que no cabe cerca de su nodo se oculta en el dibujo (se ve al pasar el mouse y en la tabla). Esto vive en `core`, para que la app, el SVG/PNG y el PDF dibujen lo mismo (§4), y cierra el hallazgo I3 de la revisión de la Fase 3. Descartadas: solo agrupar (con pocas categorías grandes las etiquetas aún pueden encimarse) y solo mover u ocultar etiquetas (con 15 franjas el diagrama sigue ilegible).
28. **`/docs` sin internet (D8-B):** Swagger UI con sus archivos incluidos en el programa (`utoipa-swagger-ui` con la *feature* `vendored`), en lugar de Scalar con su CDN. No descarga nada al compilar y se actualiza con `cargo`; cambia el aspecto de `/docs` y se apaga el validador en internet de Swagger UI. Descartadas: incluir los archivos de Scalar a mano (un archivo de 4.9 MB que se copia y se actualiza a mano) y dejar el CDN documentado (`/docs` no funcionaría sin internet).
29. **Meta de memoria (D9-B):** la app usa como máximo **150 MB** de RAM (RSS) en reposo con el tablero abierto, medida en Windows y en Linux (Tarea 33). [Medida y resuelta: punto 37] Instrucción del dueño: optimizar lo más posible para intentar quedar por debajo; 150 MB sigue siendo el límite para detenerse y reportar. Descartadas: 100 MB (muy justa, porque la app incluye la API, SQLite y el motor de PDF) y no fijar meta (sin meta no hay forma de decir "esto está mal").
30. **Decisiones del agente (1–17):** las 1–12 el dueño no las vetó; las 13–17, surgidas de las respuestas Q1–Q4 (puntos 31 a 34), siguen siendo vetables. (1) modo remoto solo por HTTPS, salvo `localhost`, `127.0.0.1` y `::1`; (2) límite de reportes pesados (PNG y PDF a la vez: la mitad de los núcleos, de 1 a 4; las demás esperan hasta 10 s y luego responden `503 server_busy`); (3) `Cache-Control: no-store` en los reportes JSON y en el logo; (4) la API local escucha solo en `127.0.0.1`, en un puerto libre; (5) una sola app abierta por carpeta de datos; (6) regla de versiones app ↔ API (§12.1); (7) ventanas de abrir y guardar archivo con `rfd`; (8) el token de Banxico en modo local va en el almacén seguro, como la sesión; (9) las tasas de IVA de la instalación (16 %, 8 %, 0 %) son un campo editable de la configuración; (10) el idioma del primer arranque es el del sistema; (11) las fechas se escriben AAAA-MM-DD o se eligen en un calendario; (12) la base local y las preferencias viven en las carpetas estándar del sistema, con `GRIDFLOW_DATA_DIR` como alternativa. Las nuevas, vetables, derivadas de las respuestas de los puntos 31 a 34: (13) el respaldo es solo para el dueño y solo para SQLite (en PostgreSQL la API responde que se use `pg_dump`); se hace con `VACUUM INTO` de SQLite, una foto consistente del archivo y el mismo mecanismo que ya usa el respaldo automático antes de migrar, en lugar de la "API de respaldo en línea" que menciona el §9 (el dueño puede vetar este detalle); (14) la mudanza a PostgreSQL es un comando de terminal y también una acción en la app en modo local, que llama al mismo código de la API (coherente con §5.1: la app nunca toca la base); (15) la mudanza no copia las sesiones: todos vuelven a iniciar sesión con su misma contraseña; (16) la mudanza nunca modifica el archivo SQLite (lo abre en solo lectura y saca antes un respaldo junto a él), solo acepta un destino PostgreSQL vacío y el SQLite ya debe estar en el esquema actual (la herramienta no lo actualiza); (17) la dirección de PostgreSQL lleva contraseña, así que se prefiere la variable `GRIDFLOW_TARGET_DATABASE_URL` al argumento `--postgres`, nunca se imprime la contraseña y la app no guarda la dirección.
31. **Botón de respaldo (Q1):** el botón de respaldo en la app y el endpoint de exportación (`GET /api/v1/backup`, solo dueño) se construyen **en la Fase 4**. Para PostgreSQL se documenta `pg_dump` (§9, decisión 13 del punto 30).
32. **Herramienta de mudanza de SQLite a PostgreSQL (Q2):** se construye **en la Fase 4 si la copia puede ser exacta**; si no (un valor sin equivalente exacto, una diferencia de esquema entre motores, o reportes que no salen iguales después de copiar), el plan se detiene en la Tarea 10, se reporta al dueño y la herramienta pasa a la Fase 5. Nunca se redondea ni se adivina un valor: la copia se prueba con filas iguales y reportes JSON iguales en ambos motores.
33. **Cambiar la contraseña propia (Q3):** solo el dueño cambia contraseñas; el capturista y el lector **no** pueden cambiar la suya. Se queda como está: no se construye ninguna función nueva; solo la nota del punto 36.
34. **Sesiones de otros usuarios (Q4):** el dueño ve y cierra las sesiones de **todos** los usuarios (§6: "ver y cerrar las sesiones activas"). El capturista y el lector siguen viendo y cerrando solo las suyas; para ellos, la sesión de otro usuario no existe (`404`), y las rutas del dueño responden `403`.
35. **Tamaño mínimo de ventana:** 1280 × 720.
36. **Panel "Mi cuenta" para todos los roles [Decisión del agente; el dueño puede vetarla]:** un panel "Mi cuenta" en el encabezado, disponible para el dueño, el capturista y el lector, con sus propias sesiones (ver y cerrar), las preferencias de la app y la nota "solo un dueño cambia contraseñas" (punto 33). Así el capturista y el lector, que no tienen acceso a Configuración, también pueden cerrar sus sesiones. Las herramientas solo del dueño (respaldo, todas las sesiones, mudanza a un servidor, usuarios) se quedan en Configuración.
37. **Dibujo por procesador por defecto; FemtoVG opcional (D9-A):** Decisión del dueño 2026-12-19. La Tarea 33 midió la memoria en reposo con el tablero abierto (compilación *release*, un año de datos): con FemtoVG, 105 MB en Windows en arranques normales, pero 167 MB en el primer arranque tras instalar o actualizar (el driver de OpenGL compila sus shaders) y 184 MB en Linux con OpenGL por software (llvmpipe); casi todo es memoria del driver, no de GridFlow. Con el renderer por software: 46 MB en Windows y 60 MB en Linux, las mismas curvas del Sankey que el PNG de la API y el mismo tiempo de tablero (unos 110 ms). Por eso el software es el predeterminado en todos los sistemas, y "Mi cuenta" tiene la opción "Aceleración por GPU (tarjeta de video)", apagada por defecto y aplicada en el siguiente arranque (usa más memoria; puede ayudar en pantallas muy grandes o si el desplazamiento se siente lento). Con la opción encendida, si OpenGL falla, la app sigue cambiando sola al modo por software. `GRIDFLOW_RENDERER=femtovg|software` sigue mandando sobre la preferencia. Reemplaza la parte "FemtoVG por defecto" del punto 21; la meta de 150 MB del punto 29 se cumple con el predeterminado.

**2026-12-21, al aprobar el plan de la Fase 5** [Decisión del dueño]:

38. **Unidades de medida (D1-A):** un juego fijo con conversión exacta: kg ↔ g, L ↔ mL y pieza. Las demás unidades de texto libre siguen funcionando, pero solo contra sí mismas. Se descartaron las unidades definidas por el usuario (un factor mal escrito cambia costos sin que se note) y no convertir (la receta tendría que decir "0.5 kg", contra el §7.6).
39. **Presentación de compra (D2-A):** se compra en la unidad del producto (25 kg a $18.00); el bulto es solo cuántos kg trae. Se descartaron las presentaciones por producto: más columnas y pantallas, y un precio por kg que a veces no cabe en centavos enteros. Nota del agente (explicada al dueño en la conversación del 2026-12-21, antes de su respuesta): el precio de compra se guarda en centavos enteros por unidad, así que un producto cuyo precio por g o mL no es un número entero de centavos (harina a $0.018 el g) se lleva en kg o L.
40. **Decimales de las cantidades (D3-A):** se quedan 3 decimales y una conversión que no sea exacta se rechaza, con un mensaje que sugiere llevar ese producto en g o mL. Se descartaron subir a 6 decimales (migrar todas las cantidades guardadas por un caso raro) y redondear la conversión (el costo dejaría de cuadrar con lo escrito).
41. **Recetas (D4-A):** una receta editable por producto terminado, que rinde N unidades; cada orden guarda lo que consumió, así que cambiar la receta no cambia órdenes viejas. Se descartaron las recetas con versiones (más tablas sin cambiar ningún número) y no guardar recetas (contra el §7.6).
42. **Qué tiene receta y qué se consume (D5-A):** solo un producto terminado tiene receta; se consumen materias primas y productos terminados (preparaciones intermedias como el betún), no servicios ni mercancía de reventa. Amplía el §7.6, que hablaba solo de materias primas. Se descartaron solo materias primas (el betún no se podría producir) y cualquier producto con inventario (mezclaría la mercancía de reventa).
43. **Consumo y costo de una orden (D6-A):** la orden consume lo que de verdad se usó; la pantalla lo prellena con la receta escalada y se puede corregir. La capa nueva vale exactamente la suma del costo PEPS consumido (se guarda el total, sin redondeo). La merma normal queda dentro del costo (NIF C-4, 44.1.1). Se descartó consumir siempre la receta exacta: mandaría la merma normal a gastos.
44. **Falta materia prima (D7-A):** la orden se rechaza con `409 insufficient_stock` y la línea exacta (§7.5). Se descartó permitir existencias negativas: el costo quedaría indefinido.
45. **Cancelar o corregir una orden (D8-A):** la regla general del §7.7: se puede mientras el producto de la orden siga completo en inventario; si ya se vendió o se dio de baja algo, `409 layer_consumed` y se corrige con un ajuste. "Corregir" cancela y abre la orden prellenada; en un periodo cerrado, la cancelación cae en el periodo abierto. Se descartó la cancelación en cascada: cambiaría reportes ya entregados (§4).
46. **Mermas (D9-A):** la normal va dentro de la orden; la anormal (materia prima o producto terminado) se registra con el ajuste de "merma" que ya existe y va a la línea **Mermas** (NIF C-4, 44.3.10 a). Se descartaron las líneas de merma dentro de la orden (mezclan dos efectos al cancelar) y una tolerancia automática (un porcentaje fijo no sirve igual para todo).
47. **Productos con número de serie en producción (D10-A):** no se permiten en esta fase (`422`), ni como insumo ni como producto terminado. Se descartó aceptarlos ahora: hace falta un estado nuevo de las piezas y más pantalla.
48. **Pendientes de la Fase 4 (D11):** entran a la Fase 5 la línea exacta en los errores de existencia, el código `before_source_date`, `capabilities` en `/health`, la fecha del documento en las cuentas pendientes, el ancho de etiquetas del Sankey, un solo ayudante para reiniciar la API incrustada, conservar una corrección sin registrar al cambiar de tipo de documento, el filtro de rutas del CI y la limpieza de pruebas. Pasan a la Fase 6: el código `tls`, la rotación del log, el límite de respaldos simultáneos y el `lock_timeout` de la mudanza, las dependencias de paquetes de Linux, los avisos de terceros, Swagger comprimido y el límite de intentos de login (punto 2). No se hacen: "$ 5" con espacio, descargas que no bloquean un reinicio, recarga tras un cambio rechazado, preferencias guardadas en el hilo de la interfaz, token de Banxico por carpeta y pulido de pruebas menores. Queda una pregunta para un contador, sin tocar el §7.2: el CFF art. 20 usa el FIX publicado el día anterior.
49. **Decisiones del agente en la Fase 5 [el dueño puede vetarlas; no vetó ninguna al aprobar el plan]:** las 15 de la sección "Decisiones del agente" del [plan de la Fase 5](../plans/2026-12-21-phase-5-production.md). Las principales: la producción es un tipo de operación nuevo (`production`) y la migración 0012 reconstruye la tabla `operations` en SQLite sin cambiar datos; una orden produce un solo producto; la producción no toca el estado de resultados; una orden cuyos insumos no tienen costo se rechaza (`422`); y `before_source_date` (`422`) sustituye a `validation_error` cuando la fecha es anterior a la del documento de origen.

**2026-12-22, al aprobar el plan de la Fase 6** [Decisión del dueño]:

50. **Operaciones duplicadas (D1-A):** cada envío lleva una clave única (`Idempotency-Key`). Si se repite el envío, el servidor devuelve la operación que ya guardó y nunca registra una segunda. La misma clave con otros datos se rechaza (`409 idempotency_key_reused`). Se descartaron solo avisar que se busque la operación antes de reintentar (depende de que la persona revise) y dejarlo como estaba.
51. **Costo inicial equivocado (D2-A):** una operación nueva, "Corregir costo inicial", cambia el costo de lo que **todavía queda** de un renglón de los saldos iniciales. La diferencia va contra el capital inicial, no contra las ganancias, y no toca ventas ni reportes anteriores (§4). Se descartaron volver a cargar los saldos iniciales tras cancelarlos (no sirve si ya se usó algo de ese inventario) y solo avisar antes de cancelarlos (el costo equivocado seguiría sin arreglo).
52. **Servidor recién instalado (D3-A):** el servidor escribe un código de configuración en su registro y la app lo pide al crear el negocio. El modo local no lo pide. Se descartó solo documentarlo: durante un rato, cualquiera podría quedarse con el servidor.
53. **Quién publica una versión (D4-A):** la etiqueta compila todo y deja un borrador; el dueño lo revisa y lo publica. Cambia el §12. Se descartó publicar solo: una versión mala se ofrecería de inmediato a las apps instaladas.
54. **Actualizaciones en Linux (D5-A):** la AppImage se actualiza sola; `.deb` y AUR solo avisan. Resuelve el pendiente del §12.1. Se descartaron solo avisar en todo Linux y un repositorio `apt` propio (otra llave y un sitio que mantener).
55. **AUR (D6-A):** la receta `gridflow-bin` se genera en cada versión y el dueño la sube. Se descartaron subirla desde GitHub (obliga a guardar ahí una llave del dueño) y no tener AUR (contra el §12).
56. **Actualizaciones en macOS sin firma de Apple (D7-A):** se intenta la actualización automática con una firma local gratuita y se prueba en las Mac de GitHub. Si la prueba no pasa, en macOS la app solo avisa. Se descartó no intentarlo.
57. **Tiempo límite al compilar instaladores (D8-A):** 30 minutos, solo en el flujo de versiones. Las pruebas siguen en 15 (§17). Se descartó aplicar 15 minutos también ahí.
58. **Instalación del servidor (D9-A):** Docker Compose con GridFlow, PostgreSQL y Caddy (HTTPS automático); la imagen se publica en GHCR. También se publica el programa suelto. Se descartó ofrecer solo el programa suelto.
59. **Pendientes de la Fase 5 (D10):** entran la lista de órdenes de producción en una sola petición, conservar lo escrito si la sesión expira y que una operación corregida no reemplace lo que se estaba escribiendo. "Corregir" tras una cancelación cuya respuesta se perdió se resuelve con D1. Sigue fuera la pregunta al contador sobre qué FIX usar.
60. **Decisiones del agente en la Fase 6 [el dueño puede vetarlas; no vetó ninguna al aprobar el plan]:** las 13 de la sección "Decisiones del agente" del [plan de la Fase 6](../plans/2026-12-22-phase-6-distribution.md). Las principales: la app se instala con el identificador `GridFlowApp`, nunca `GridFlow`, para que desinstalar no pueda borrar los datos; los límites de login son, en 15 minutos, 5 fallos por usuario y dirección, 20 por dirección y 50 por usuario, con espera de 15 minutos y `429` (punto 2); la app consulta GitHub una vez al abrir y se puede apagar; nunca se actualiza sin que el usuario presione "Actualizar"; en modo servidor no ofrece una versión que el servidor no entiende; corregir un costo no ajusta los productos ya hechos con ese ingrediente; y el loop sube la versión a 0.3.0 en el código, mientras la etiqueta, `main` y la publicación siguen siendo del dueño.

**2026-12-23, durante la Fase 6 (Tarea 14)** [Decisión del dueño]:

61. **Descarga de las actualizaciones (opción A):** siempre el paquete completo; cambia el §12.1, que decía "solo lo que cambió". Velopack 1.2.161 no comprueba el paquete que reconstruye a partir de diferencias y, en Windows, reemplaza su propio actualizador antes de que la app pueda revisarlo. Se descartaron confiar en lo que Velopack reconstruye (nadie lo compara con la firma) y comprobar cada archivo contra una lista firmada (es seguro, pero pide bastante más código y otro archivo que firmar; se puede agregar después).
62. **Tipo de llave de las actualizaciones (opción A):** Ed25519, creada con `minisign -G -E`. La compilación se detiene con cualquier otro tipo. Se descartó SLH-DSA, el tipo que minisign 2 crea por omisión: resiste computadoras cuánticas, pero es muy reciente en minisign (diciembre de 2026). Para cambiar de llave después, hay que publicar una actualización firmada con la anterior que traiga la nueva: el workflow la acepta solo en esa versión (`docs/RELEASING.md`).

**2026-12-27, durante la Fase 6** [Decisión del dueño]:

63. **Separación de palabras en eslovaco (opción A):** GridFlow no la incluye. El motor de PDF usa el crate `hypher` 0.1.8, cuyos patrones de eslovaco solo se ofrecen con la licencia GPL 2.0 o posterior, que puede imponer condiciones a los paquetes de GridFlow. `vendor/hypher` es una copia sin ese idioma; un PDF en eslovaco no separa palabras al final del renglón, y los demás idiomas no cambian. Se descartaron pedir el cambio de licencia a los autores (espera sin fecha) y aceptar la GPL. Al actualizar `typst` hay que revisar si pide otra versión de `hypher`; si entra la original, el job `lint` falla.
64. **Código fuente de libfuse (opción A):** cada versión en GitHub lleva adjuntos el código de libfuse 3.15.0 y el de `type2-runtime` en el commit 3d17002, que trae el cambio hecho a libfuse y cómo compilarlo. La AppImage lleva libfuse dentro del programa que la abre, y su licencia (LGPL 2.1) pide dar acceso a ese código. Se descartó solo enlazar a las páginas de esos proyectos: depende de que otros sitios sigan en línea.
65. **Descuentos de compra y salidas con fecha atrasada (opción A):** si un descuento de compra, o su cancelación, cambia el día R el costo de una capa o de una pieza, esa mercancía no se usa en una salida con fecha anterior a R (venta, producción, ajuste o devolución a proveedor). La salida toma otra mercancía o se rechaza con `409 insufficient_stock_at_date`, y el mensaje dice por qué y antes de qué fecha no se puede usar esa mercancía; no promete una fecha para toda la salida, que puede necesitar mercancía que llegó después. Es la misma regla que ya seguían las correcciones de costo, y nunca cambia el costo de una salida registrada (§4). Antes, una venta con fecha anterior al descuento, pero registrada después, tomaba el costo ya rebajado, y el inventario de los días intermedios mostraba 0 piezas con valor. Un descuento con fecha anterior al día en que volvió parte de la mercancía va completo a costo de ventas, igual que cuando la capa ya se consumió en parte (§7.7); y cancelar un descuento no puede llevar una fecha en que su mercancía estaba fuera. Los libros que ya tenían ese error no se reescriben: sus reportes siguen igual, y se corrigen cancelando la salida y registrándola otra vez. Se descartó dejarlo como una limitación conocida.
66. **Cerrar la app con algo escrito (opción A):** la app pregunta antes de cerrar solo si hay algo escrito sin guardar, o un formulario enviado cuya respuesta se perdió, que quizá sí se registró. La pregunta nombra los formularios dentro de la ventana y ofrece "Volver" o "Cerrar y perderlo". Es una sola regla para todas las formas de cerrar. En macOS, Cmd+Q, Salir en el Dock y cerrar la sesión no pasaban por ella: un módulo propio y pequeño (`mac_quit.rs`) agrega `applicationShouldTerminate:`, y es el único lugar nuevo con código `unsafe`. Se descartaron preguntar siempre (molesta sin motivo) y un menú Salir propio (no cubre el Dock ni el cierre de sesión). En Windows y Linux, apagar el equipo o cerrar la sesión no pregunta: lo escrito sin registrar se pierde y lo registrado queda a salvo.
67. **Notas de cada versión (opción A):** un archivo corto por versión, `packaging/notes/<versión>.md`, en español y en inglés, con 3 a 5 puntos cada uno. Va firmado con la lista de actualizaciones; la app muestra la parte de su idioma y un enlace a las notas completas en GitHub, que arma ella misma. Se descartó mostrar el `CHANGELOG.md`: está en inglés, es largo y trae marcas de Markdown.
68. **"Olvidé mi contraseña" en el modo local (opción A):** la pantalla de inicio de sesión de los libros locales tendrá esa opción, como tarea propia después de la 0.3.0. Quien use la sesión de esa computadora podría cambiar la contraseña; la pantalla debe decirlo. No agrega un riesgo nuevo, porque esa persona ya puede copiar el archivo de los libros. Se descartaron publicar `gridflow-api` para Windows y macOS solo para esto y dejarlo como está. Mientras tanto vale lo que dice la guía de instalación.

[Decisión del agente; el dueño puede vetarla] Una descarga de respaldo de la que el cliente no toma nada durante 5 minutos se corta, para no detener los respaldos de los demás; una descarga lenta que sigue avanzando, a unos 5 KB por segundo o más, termina.
