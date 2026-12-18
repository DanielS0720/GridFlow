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
- La app guarda el token en el almacén seguro del sistema operativo: Windows Credential Manager, macOS Keychain o Linux Secret Service. **Respaldo:** si no hay Secret Service (Arch mínimo), un archivo cifrado. [Propuesta]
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

- **Recetas:** un producto terminado tiene una receta (lista de materias primas y cantidades, con unidad de medida) que produce N unidades.
- **Orden de producción:** "produje N unidades de X". Consume materias primas vía PEPS y crea una capa de producto terminado cuyo costo unitario = costo de materias primas consumidas / N.
- **Mermas:** registrar "se desecharon N unidades" de cualquier producto con inventario. Saca el inventario vía PEPS y lo registra como costo en la línea **Mermas**.
- [Propuesta] Unidades de medida con conversión simple (kg ↔ g, L ↔ mL, pieza). La materia prima se compra en una unidad (bulto de 25 kg) y la receta usa otra (500 g).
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
- **Herramienta de migración** SQLite → PostgreSQL (comando o acción en la app) para mudarse de local a servidor. [Propuesta]
- **Respaldos:** [Propuesta] botón de respaldo en la app y endpoint de exportación (archivo completo). Para SQLite se usa la API de respaldo en línea; para PostgreSQL se documenta `pg_dump`.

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
- **GitHub Actions** compila y publica los instaladores automáticamente en *Releases* al crear una etiqueta de versión.
- **Sin firma de código.** El README explica cómo abrir la app ante los avisos de Windows SmartScreen y macOS Gatekeeper.

### 12.1 Actualizaciones [Decisión del dueño: opción B]

- **Actualización automática con Velopack.** Al abrir, la app consulta GitHub Releases. Si hay una versión nueva, muestra las notas del cambio y ofrece "Actualizar": descarga (solo lo que cambió), instala y reinicia.
- **Firma propia de las actualizaciones (minisign, gratuita):** la llave privada vive en un secreto de GitHub Actions y la llave pública va dentro de la app. La app rechaza cualquier paquete sin una firma válida. No sustituye la firma de código de Microsoft o Apple.
- **Pendiente de verificar al planear la fase de distribución:** el comportamiento de Velopack en Linux. Si no sirve, en Linux se actualiza por AUR, `.deb` o AppImage.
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
