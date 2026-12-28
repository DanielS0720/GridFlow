# GridFlow Phase 5 — Production Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A small producer (the owner's sister's pastry shop) records recipes in convenient units (500 g of flour for a stock kept in kg), records production orders ("I made 10 vanilla cakes") that consume raw materials FIFO and create a finished-good layer at their exact cost, writes off waste of any stocked product to the visible **Mermas** line, cancels and corrects production like any other operation, and does all of it from a new "Producción" screen in Spanish and English with contextual help. The Phase 4 carry-overs the owner keeps are closed first.

**Architecture:** Units of measure and recipe scaling are pure functions in `gridflow-core` (`unit.rs`, `production.rs`) over the existing `Quantity` (thousandths of a unit, never a float). Recipes are master data in two new tables (`recipes`, `recipe_lines`), read and written through `Store` like products. A production order is a new operation kind, `production`, posted through the existing `PostingContext` and `StockOut`/`add_stock` helpers: its input lines take FIFO cost (owner decision D1-A of Phase 3: only layers dated on or before the order), its output line adds one layer worth exactly the sum, and its entry debits and credits `Inventory` (no income-statement effect until the cakes are sold or written off). Cancellation reuses the generic rule of `ops/cancel.rs`. Waste ("mermas") stays the Phase 2 shrinkage adjustment (`SystemAccount::Shrinkage`, already a fixed Sankey node that never folds). The desktop gets one `Producción` screen (recipes + orders) built on the Phase 4 controller patterns.

**Tech Stack:** As Phase 4 (Rust 2024, Tokio, Axum 0.8, SQLx 0.9, utoipa 6, Slint 1.19.1 with the software renderer by default, `i-slint-backend-testing =1.19.1`). No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-16-gridflow-design.md` (Spanish; cited as §N), especially §4, §7.1, §7.4, §7.5, §7.6, §7.7, §8.2, §11, §14 item 5, §15, §17, §18.

**Carried over from the Phase 4 final review** (`docs/superpowers/handoff/2026-12-19-phase-4-fix-wave/final-review.md`, removed after Phase 6; still in git history at `d07d8b7`), subject to D11:
- Structured `details.line` on stock and serial `409`s, and a `before_source_date` code (Task 2).
- `/health` `capabilities` and `document_date` on open items (Task 3).
- Sankey label width checked in core (M9, Task 4).
- One shared "restart the embedded API" helper (M7) and an unposted corrected form that survives switching the document kind (Task 5).
- The `Desktop OS` workflow path filter also covers `crates/api/**` and `crates/store*/**`; `slint` pinned like the testing backend; shared UI-test helpers (M14) (Task 6).

## Decisiones del dueño (aprobadas el 2026-12-21)

Cada decisión trae opciones con ventajas (✅) y desventajas (❌), una recomendación y un ejemplo de la pastelería. Las tareas afectadas llevan "(D#)". Las respuestas están en el §18 del diseño (puntos 38 a 49).

**Lo que ya existe y no hay que decidir** (revisado en el código):
- Las cantidades **ya** aceptan decimales sin flotantes desde la Fase 2: `Quantity` guarda milésimas en un entero (`1.5` se guarda como `1500`). Las cantidades existentes no cambian.
- Las **mermas** ya existen: el ajuste de inventario de tipo "merma" saca cualquier producto con inventario vía PEPS y lo manda a la línea **Mermas** del costo de ventas, que el Sankey nunca agrupa (§7.6 tercer punto, §18 punto 27).
- Los tipos de producto `raw_material` (materia prima) y `finished_good` (producto terminado) existen desde la Fase 2. Lo que **no** existe: el tipo de operación "producción" (la base de datos solo acepta los 18 tipos de la Fase 2, así que la migración 0012 tiene que reconstruir la tabla `operations` en SQLite; ver Tarea 8) ni las recetas.

### D1 · Unidades de medida (Tareas 7, 10, 11, 16, 17)

Hoy cada producto tiene una unidad de texto libre que no cambia nunca ("pza", "m", "kg"). La receta necesita poder decir "500 g" aunque la harina se lleve en kg.
*Ejemplo:* tu hermana compra harina por kilo ("25 kg a $18.00 el kg") y la receta de pastel dice "500 g de harina". GridFlow debe convertir 500 g en 0.5 kg para sacarlos del inventario.

- **A. Un juego fijo de unidades con conversión: kg ↔ g, L ↔ mL, y pieza.** GridFlow reconoce `kg`, `g`, `L`, `mL` y `pza` (y sinónimos como "kilo", "gramos", "litro", "pieza"). Una línea de receta o de producción puede usar otra unidad de la misma familia que la del producto; las demás unidades de texto libre ("charola", "m") siguen funcionando, pero solo con su misma unidad.
  - ✅ Cubre el ejemplo del diseño (§7.6: "kg ↔ g, L ↔ mL, pieza"); los factores son exactos (1000) y viven en `core`.
  - ✅ No cambia ningún producto existente.
  - ❌ No convierte entre peso y volumen (1 L de leche ≠ 1 kg) ni unidades propias ("taza", "cucharada").
- **B. Unidades definidas por el usuario**, con su factor ("1 taza = 240 mL").
  - ✅ Flexible.
  - ❌ Una tabla y una pantalla más; un factor mal escrito cambia costos sin que se note.
- **C. Sin conversión:** la receta usa siempre la unidad del producto.
  - ✅ Nada que construir.
  - ❌ La receta diría "0.5 kg de harina" y "0.25 L de leche": incómodo y contrario al §7.6.

**Recomendación: A.** Es exactamente lo que propone el §7.6 y no toca datos existentes. Si eliges B: se agregan una tabla `units` y una pantalla en Catálogos (Tareas 7, 8, 16). Si eliges C: la Tarea 7 se reduce a comparar el texto de la unidad.

**Decisión del dueño: A (tal como se recomendó).**

### D2 · La "presentación de compra" (el bulto de 25 kg) (Tareas 7, 16)

El diseño dice "la materia prima se compra en una unidad (bulto de 25 kg) y la receta usa otra (500 g)". Hoy una compra se registra en la unidad del producto con un precio entero en centavos por unidad.
*Ejemplo:* el bulto de harina cuesta $450. ¿Se captura "1 bulto a $450" o "25 kg a $18.00"?

- **A. Se compra en la unidad del producto** (25 kg a $18.00). El bulto es solo cuántos kg trae.
  - ✅ Cero cambios en compras, devoluciones y descuentos (todas usan cantidad × precio por unidad del producto).
  - ❌ Hay que hacer la división al capturar ($450 ÷ 25 = $18.00).
- **B. Presentaciones por producto** ("bulto = 25 kg") que la pantalla de compras convierte antes de enviar.
  - ✅ Se captura como dice la factura.
  - ❌ Columnas nuevas en productos, más pantalla en Catálogos y en Compras; si $450 no se divide exacto entre 25 kg, el precio por kg no cabe en centavos enteros.

**Recomendación: A** en esta fase. La conversión que de verdad importa (receta en g, inventario en kg) la resuelve D1. Si eliges B: Tarea 16 gana el campo "presentación de compra" y la pantalla de compras un selector de presentación.

**Decisión del dueño: A (tal como se recomendó).**

### D3 · Decimales de las cantidades (Tareas 7, 10, 11)

`Quantity` guarda 3 decimales. Convertir de g a kg divide entre 1000, así que algunas cantidades no caben.
*Ejemplo:* la harina se lleva en kg. "500 g" son 0.500 kg (cabe). "2.5 g de levadura" son 0.0025 kg (no cabe en 3 decimales). Si la levadura se lleva en g, "2.5 g" cabe sin problema.

- **A. Se quedan 3 decimales; una conversión que no sea exacta se rechaza** con un mensaje que sugiere llevar ese producto en g o mL.
  - ✅ Nunca se redondea en silencio (§4: sin centavos fantasma).
  - ✅ Cero migración de datos.
  - ❌ Los ingredientes que se usan en pizcas deben llevarse en g o mL. La ayuda lo explica.
- **B. Subir a 6 decimales.**
  - ✅ "2.5 g" cabe aunque el producto esté en kg.
  - ❌ Hay que multiplicar por 1000 todas las cantidades guardadas en las dos bases (líneas, capas, consumos): una migración grande y riesgosa por un caso raro.
- **C. Redondear la conversión a 3 decimales.**
  - ❌ 2.5 g se volvería 0.003 kg (3 g): el costo de la receta deja de cuadrar con lo que se escribió.

**Recomendación: A.** Si eliges B: se agrega una migración de cantidades y el formato de texto de `Quantity` admite 6 decimales (Tarea 8 crece mucho; el plan se reescribe en esa parte).

**Decisión del dueño: A (tal como se recomendó).**

### D4 · La receta: rendimiento, cambios y órdenes viejas (Tareas 9, 10, 16)

*Ejemplo:* la receta de pastel de vainilla rinde 2 pasteles. En marzo tu hermana cambia la mantequilla de 250 g a 300 g. ¿Qué pasa con los pasteles que hizo en febrero?

- **A. Una receta por producto terminado, editable; cada orden de producción guarda lo que consumió.** La receta es una plantilla: rinde N unidades del producto (se aceptan decimales, por ejemplo 2.5 kg de betún). Al cambiarla, las órdenes viejas no cambian porque llevan sus propias líneas.
  - ✅ Simple; el historial queda intacto (§4: reportes que no cambian solos).
  - ❌ No hay "historial de versiones" de la receta (sí queda la fecha y quién la cambió por última vez).
- **B. Recetas con versiones** (cada cambio crea una versión nueva y la orden apunta a la versión).
  - ✅ Se puede ver cómo era la receta en febrero.
  - ❌ Más tablas y pantallas, sin cambiar ningún número.
- **C. Sin recetas guardadas:** cada orden se captura a mano.
  - ❌ Contradice §7.6.

**Recomendación: A.** Si eliges B: Tarea 8 agrega `recipe_versions`, Tarea 10 crea una versión en cada `PUT` y Tarea 11 guarda el id de la versión en la orden.

**Decisión del dueño: A (tal como se recomendó).**

### D5 · Qué productos pueden tener receta y cuáles se consumen (Tareas 10, 11)

*Ejemplo:* tu hermana hace betún (un producto terminado que no vende solo) y lo usa en varios pasteles. Las cajas para pastel las compra y se van con el pastel.

- **A. Tiene receta solo un producto terminado; se consumen materias primas y productos terminados** (preparaciones intermedias como el betún). No se consumen servicios ni mercancía de reventa.
  - ✅ Cubre el betún; las cajas se dan de alta como materia prima.
  - ❌ Amplía un poco el §7.6, que habla de "lista de materias primas": necesita tu visto bueno.
- **B. Solo materias primas**, como dice el §7.6 al pie de la letra.
  - ✅ Más simple de explicar.
  - ❌ El betún tendría que ser materia prima "comprada" a sí misma: no se puede producir.
- **C. Cualquier producto con inventario** (incluida la reventa).
  - ❌ Una tienda podría "producir" con mercancía de reventa y confundir los reportes de ventas por tipo.

**Recomendación: A.** Si eliges B: la regla de las Tareas 10 y 11 acepta solo `raw_material`.

**Decisión del dueño: A (tal como se recomendó).**

### D6 · Qué consume una orden y cómo se calcula su costo (Tareas 7, 11, 17)

*Ejemplo:* la receta pide 1 kg de harina para 4 pasteles, pero hoy se usaron 1.1 kg porque se cayó un poco al cernir.

- **A. La orden consume lo que de verdad se usó.** La pantalla llena las cantidades con la receta escalada (1 kg) y se pueden corregir (1.1 kg); muestra la diferencia contra la receta. El costo de la capa nueva = costo PEPS de todo lo consumido; el costo por pieza = ese total ÷ piezas buenas. La capa guarda el **total**, no un precio unitario redondeado, así que no sobra ningún centavo: cuando se venden 2 de 4 pasteles, PEPS reparte el total como ya lo hace con las compras.
  - ✅ Es la merma **normal** de la NIF C-4: el desperdicio esperado forma parte del costo de producción (C-4 44.1.1: "todos los costos de compra y producción… para darles su ubicación y condición actuales").
  - ✅ Sin centavos fantasma.
  - ❌ Si se tira media tanda por un accidente, hay que registrarlo aparte como merma (D9).
- **B. La orden consume exactamente la receta;** cualquier diferencia se registra aparte como merma.
  - ✅ El costo por pieza siempre es el "estándar".
  - ❌ La merma normal terminaría como gasto, en contra de la NIF C-4, y la hermana tendría que capturar dos cosas cada vez.

**Recomendación: A.** Si eliges B: Tarea 11 ignora cantidades distintas a la receta escalada y Tarea 17 no permite editarlas.

**Decisión del dueño: A (tal como se recomendó).**

### D7 · Falta materia prima (Tarea 11)

*Ejemplo:* quedan 0.8 kg de harina y la orden pide 1 kg.

- **A. Se rechaza** con `409 insufficient_stock` y la línea exacta (Tarea 2), igual que una venta sin existencia (§7.5: "No se permiten existencias negativas").
  - ✅ Coherente con todo lo demás; PEPS nunca se recalcula.
  - ❌ Si se olvidó registrar la compra, hay que registrarla primero (con su fecha real).
- **B. Permitir existencia negativa.**
  - ❌ Rompe §7.5 y la regla D1-A de la Fase 3; el costo quedaría indefinido.

**Recomendación: A.**

**Decisión del dueño: A (tal como se recomendó).**

### D8 · Cancelar o corregir una orden (Tareas 12, 18)

*Ejemplo:* se capturaron 10 pasteles y eran 8. Caso 1: todavía no se vende ninguno. Caso 2: ya se vendieron 3.

- **A. La regla general de la Fase 2 (§7.7):** se puede cancelar mientras los pasteles producidos sigan completos en inventario; la cancelación regresa la harina y demás a sus capas. Si ya se vendió o se dio de baja alguno, se rechaza (`409 layer_consumed`) y se corrige con un ajuste de inventario. "Corregir" = cancelar + la orden prellenada para capturarla bien. En un periodo cerrado, la cancelación cae en el periodo abierto (como hoy).
  - ✅ Nada nuevo que explicar; nunca se recalculan costos de ventas ya registradas.
  - ❌ En el caso 2 hay que hacer un ajuste.
- **B. Cancelación en cascada** (deshacer también las ventas).
  - ❌ Cambia reportes ya entregados (§4).

**Recomendación: A.**

**Decisión del dueño: A (tal como se recomendó).**

### D9 · Mermas: normales, anormales y dónde se ven (Tareas 11, 13, 15, 17)

La NIF C-4 (párrafo 44.3.10 a) pide que los **importes anormales de desperdicio** no entren al costo de producción, sino directo a resultados. La merma normal sí es parte del costo (D6).
*Ejemplos:* (1) sobran 30 g de masa en el tazón cada vez: merma normal, ya está en el costo de la orden. (2) Se quemó una charola completa: merma anormal. (3) Un pastel ya terminado se cae: merma de producto terminado. (4) Se echa a perder 0.5 L de leche: merma de materia prima.

- **A. Merma normal dentro de la orden (D6); todo lo anormal con el ajuste de "merma" que ya existe**, que sirve igual para materia prima y para producto terminado y va a la línea **Mermas**. La pantalla de Producción tiene un botón "Registrar merma" que abre ese ajuste. El reporte de inventario ya lista las mermas por producto, así que se ve si fue harina o pasteles.
  - ✅ Cumple la NIF C-4 sin una operación nueva; los reportes y el Sankey ya muestran Mermas.
  - ❌ Para la charola quemada son dos capturas: la orden (con las piezas que sí salieron) y la merma.
- **B. Líneas de "merma anormal" dentro de la orden,** que van a Mermas en la misma operación.
  - ✅ Una sola captura.
  - ❌ El reporte de mermas tendría que leer dos tipos de operación y cancelar una orden mezclaría dos efectos.
- **C. Tolerancia automática** (por ejemplo, más de 5 % sobre la receta = anormal).
  - ❌ Un porcentaje fijo no sirve igual para la harina que para el betún; decide por la usuaria.

**Recomendación: A.** La merma de materia prima y la de producto terminado se registran igual (salen del inventario a su costo PEPS y van a Mermas); la diferencia solo se ve en qué producto aparece. Nota fiscal para tu contador (no la implementa GridFlow): para deducir mercancía destruida la LISR art. 27 fr. XX pide un aviso previo al SAT (RLISR art. 107).

**Decisión del dueño: A (tal como se recomendó).**

### D10 · Productos con número de serie en producción (Tarea 11)

*Ejemplo (tu ferretería):* armar una PC con piezas que tienen número de serie.

- **A. No se permiten en esta fase** (`422`): ni como insumo ni como producto terminado.
  - ✅ Sin cambios en los estados de las piezas con serie.
  - ❌ Armar PCs con piezas seriadas queda para después.
- **B. Permitirlos:** el insumo se nombra por serie y la pieza producida recibe una serie nueva.
  - ❌ Hace falta un estado nuevo "consumida en producción" (otra reconstrucción de tabla en SQLite) y más pantalla.

**Recomendación: A** para la pastelería. Si eliges B: Tarea 8 agrega el estado `consumed` a `serial_items` y Tareas 11, 12 y 17 aceptan series.

**Decisión del dueño: A (tal como se recomendó).**

### D11 · Pendientes de la Fase 4 (Tareas 2–6)

- **Incluir en la Fase 5** (pequeños y útiles para Producción): línea exacta en los errores de existencia (`details.line`), código `before_source_date`, `capabilities` en `/health` (la app oculta el botón de respaldo en un servidor PostgreSQL), `document_date` en las cuentas pendientes, ancho de etiquetas del Sankey en `core` (M9), un solo ayudante para reiniciar la API incrustada (M7), no perder una corrección sin registrar al cambiar de tipo de documento, filtro de rutas del CI de Windows/macOS y limpieza de pruebas (M14).
- **Pasan a la Fase 6 (distribución y servidor):** código `tls` para certificados (M16), rotación del log (M11), límite de respaldos simultáneos y `lock_timeout` de la mudanza, dependencias de paquetes de Linux, avisos de terceros (MPL-2.0), Swagger comprimido, límite de intentos de login (ya decidido, §18 punto 2).
- **Se quedan como están (no se hacen):** "$ 5" con espacio, descargas que no bloquean un reinicio (M6), recarga tras un cambio rechazado (M8), preferencias guardadas en el hilo de la interfaz (M10), token de Banxico por carpeta (M15), pulido de pruebas menores. Se retoman si alguien se queja.
- **Pregunta para un contador (no se toca el §7.2):** el CFF art. 20 usa el FIX publicado el día anterior.

**Recomendación:** así como está. Si quieres mover algo de lista, dime cuál y ajusto las Tareas 2–6.

**Decisión del dueño: como se recomendó.**

### Decisiones del agente (puedes vetarlas)

1. **"Producción" es un tipo de operación nuevo (`production`).** En SQLite la regla de tipos permitidos no se puede cambiar sin reconstruir la tabla `operations`; la migración 0012 la reconstruye con el mismo patrón ya probado en la 0004 (copiar, borrar, recrear, regresar las filas, con llaves foráneas diferidas). No cambia ningún dato.
2. **Una orden produce un solo producto.** Coproductos y subproductos (NIF C-4 44.3.7–44.3.8) quedan fuera, como la mano de obra, los gastos indirectos y la producción en proceso (§15).
3. **Las cantidades de una orden son opcionales en la API:** si no se mandan, la API escala la receta (redondeo a la mitad alejándose del cero, a milésimas de la unidad del insumo; si algo queda en cero se rechaza). La app siempre manda las cantidades reales (D6).
4. **Sin repetidos:** un insumo aparece una vez por receta y por orden, y el producto terminado no puede ser su propio insumo.
5. **Una orden sin costo se rechaza (`422`):** si todos los insumos valen $0 no hay asiento que registrar (un asiento necesita dos líneas), igual que un ajuste sin valor.
6. **La producción no toca el estado de resultados:** el asiento mueve el valor de Inventario a Inventario. El costo llega a Costo de ventas al vender el pastel y a Mermas al darlo de baja (§7.5: el costo se reconoce al vender).
7. **Recetas = datos maestros:** dueño y capturista las editan, el lector las ve. Una receta no se puede guardar con insumos inactivos; borrarla no toca órdenes pasadas.
8. **Cierre de periodo:** sin reglas nuevas. Una orden en un periodo cerrado se rechaza (`409 period_closed`) y su cancelación cae en el periodo abierto, como cualquier operación (§7.7).
9. **Reconocimiento de unidades:** sin distinguir mayúsculas y sin espacios alrededor: `kg` (kgs, kilo, kilos, kilogramo, kilogramos), `g` (gr, grs, gramo, gramos), `L` (l, lt, lts, litro, litros), `mL` (ml, mls, mililitro, mililitros), `pza` (pz, pzas, pieza, piezas) (ampliada en la revisión final: kgs, grs, lts, mls y pzas). La app sugiere esas cinco al crear un producto y recomienda g/mL para lo que se usa en pizcas (D3).
10. **Reporte de inventario:** cada renglón muestra su unidad y su tipo, con subtotales por tipo (materias primas, productos terminados, reventa) en el JSON, el PDF y la app.
11. **Una pantalla "Producción"** con dos pestañas (Órdenes y Recetas); las mermas siguen en "Ajustes de inventario", con un acceso desde Producción.
12. **`before_source_date` es `422`** (§18 punto 5) y sustituye a `validation_error` en esos casos: los clientes que comparaban el texto del mensaje deben usar el código.
13. **`details.line`** es el índice (desde 0) de la línea de la petición que falló; solo aparece en los errores de existencia, de serie y de unidades de línea. Los demás errores no cambian.
14. **`/health` dice `capabilities: ["backup"]` solo en SQLite.**
15. **Etiquetas largas del Sankey:** si cruzan la siguiente columna se ocultan (se ven al pasar el mouse y en la tabla), como ya decidiste en D7-C de la Fase 4 para las que no caben.

### Fuentes consultadas

- NIF C-4 *Inventarios* (CINIF), párrafos 44.1.1, 44.3.1–44.3.10 (44.3.10 a: desperdicio anormal a resultados), 44.3.7–44.3.8 (coproductos y subproductos): https://www.ift.org.mx/sites/default/files/contenidogeneral/marco-normativo/9nifc-41.pdf
- NIF C-4 (referencia de vLex): https://vlex.com.mx/vid/nif-c-4-inventarios-857891264
- Costeo de recetas, rendimiento y porción estándar (LibreTexts, "Costo de recetas y menús"): https://espanol.libretexts.org/Bookshelves/Vocacional/Produccion_de_alimentos_servicio_y_artes_culinarias/Introducci%C3%B3n_a_la_Producci%C3%B3n_y_Servicio_de_Alimentos_(Egan)/02%3A_Men%C3%BAs_y_Recetas/2.04%3A_Costo_de_recetas_y_men%C3%BAs
- Pruebas de rendimiento en cocina (LibreTexts): https://espanol.libretexts.org/Bookshelves/Vocacional/Produccion_de_alimentos_servicio_y_artes_culinarias/Gesti%C3%B3n_B%C3%A1sica_de_Cocina_y_Servicio_de_Alimentos_(Campus_BC)/03%3A_Costos_de_alimentos/3.02%3A_Pruebas_de_rendimiento
- Errores al costear recetas en cafeterías (Mercado Pago México): https://www.mercadopago.com.mx/blog/errores-costos-recetas-cafeterias
- Merma medida por etapa en producción de pasteles (tesis, Zamorano): https://bdigital.zamorano.edu/server/api/core/bitstreams/c230aae1-8d6a-4f22-a263-4e5a277544e6/content
- Destrucción de mercancías y deducción (LISR art. 27 fr. XX, RLISR art. 107), IDC: https://idconline.mx/fiscal-contable/2025/06/23/efectos-de-no-avisar-sobre-la-destruccion-de-mercancias y https://mley.mx/Reg_LISR/articulo/107/

## Global Constraints

Phases 1–4 Global Constraints all still apply (English code, comments, identifiers and API messages; `i64` minor units, rates with 6 implied decimals, percentages as basis points, `rust_decimal` for intermediate math, half away from zero; core without I/O; `/api/v1`; JSON errors `{"code","message"}`; both engines for store/API changes; new migrations only; records never edited; the app never touches the database; every visible string `@tr` with its Spanish `msgstr`; UI never blocks on I/O). Verbatim from the spec:

- §7.1: "Todo monto se guarda como **entero en la unidad mínima** de su moneda (centavos para MXN y USD)." "Los cálculos con división (costo promedio de una receta, prorrateos) usan `rust_decimal` y una **regla de redondeo fija y documentada**" — the code's rule is half away from zero (AGENTS.md). "Nunca se usan flotantes para dinero, ni en la BD ni en el código."
- §7.5: "El costo se reconoce **al vender** (costo de lo vendido), no al comprar." "**No hay costo promedio.**" "No se permiten existencias negativas."
- §7.6: "Consume materias primas vía PEPS y crea una capa de producto terminado cuyo costo unitario = costo de materias primas consumidas / N." "Fuera de alcance: mano de obra, gastos indirectos, producción en proceso."
- §7.7: "Los registros confirmados **no se editan ni se borran**." "Ninguna operación puede afectar un periodo cerrado; las cancelaciones de operaciones de periodos cerrados se registran en el periodo abierto actual."
- §4: "**Reportes ya entregados que cambian solos** después de una corrección." and "**Centavos \"fantasma\"** por errores de redondeo." are failures.
- §17: "archivos **sin comentarios** y optimizados; la suite completa debe durar **15 minutos como máximo** (objetivo 10)…; CI falla si la suite excede el límite."

In addition:
- **Branches:** `feature/p5-tNN-<slug>` from `develop`.
- **One migration this phase:** `0012_production.sql` (Task 8), same number in both engines; `schema_version()` and `gridflow_store_sqlite::LATEST_SCHEMA_VERSION` become 12, and `gridflow_client::MIN_SCHEMA_VERSION = 12` (Task 14). `.sqlx` regenerated with `bash scripts/sqlx-check.sh` in every task that adds a PostgreSQL query.
- **Quantities:** `gridflow_core::Quantity` (thousandths) everywhere; a unit conversion that is not exact in thousandths is refused, never rounded (D3-A); only recipe scaling rounds (agent decision 3).
- **CI:** jobs keep `timeout-minutes: 15`; **never raise a timeout**. `cargo test --workspace` stays under 15 minutes (target 10). New UI tests go in the existing `tests/ui.rs` target. The `Desktop OS` workflow tests only `-p gridflow-desktop -p gridflow-client -p gridflow-store-sqlite -p gridflow-core`; its PR path filter covers those crates plus `crates/api/**` and `crates/store*/**` after Task 6.
- **Tests:** E2E and UI test files carry no comments and never sleep for a fixed time. PostgreSQL tests use `engines()` (skip without `GRIDFLOW_TEST_PG_URL`, fail with `GRIDFLOW_REQUIRE_PG=1`).

## Review Focus

1. **Recipe and order units that do not fit:** "2.5 g" into a product kept in kg, "500 g" of a product kept in `pza`, a free-text unit ("charola") against another text, "0.0004" scaled to zero → `422` naming the line (`details.line`), never a rounded quantity. Tests in Tasks 7, 10 and 11.
2. **Dates around production:** an order dated before the flour's purchase, a sale of cakes dated before the order that made them, an order in a closed period → `409 insufficient_stock_at_date` for the first two and `409 period_closed` for the third; nothing written. Tests in Task 11.
3. **Undoing production after its effects spread:** cancelling an order after one cake was sold or written off (`409 layer_consumed`), cancelling the flour purchase an order already used (`409 layer_consumed`), cancelling an order of a closed month (posts in the open period and the closed month's reports do not change). Tests in Task 12.
4. **Two orders racing for the same flour** (two clients, one layer that covers only one) → exactly one succeeds, the other is `409 insufficient_stock`, stock never negative. Test in Task 11.
5. **Upgrading a real Phase 4 database to 0012:** the SQLite `operations` rebuild keeps every row, every foreign key (`PRAGMA foreign_key_check` empty) and every report byte-identical; the SQLite → PostgreSQL move still copies exactly with the two new tables. Tests in Task 8.

---

## File Structure

```
crates/core/src/
  unit.rs                # Unit, Dimension, convert_quantity (D1, D3)
  production.rs          # scale_quantity (recipe scaling)
  error.rs               # + IncompatibleUnits, InexactConversion
  sankey/layout.rs       # + label widths (M9)
crates/store/src/
  model.rs               # OperationKind::Production, ProductionRole, Recipe, RecipeLine, NewRecipe
  lib.rs, tx.rs          # recipe CRUD, StoreTx::recipe, supports_backup, list_open_items date
  transfer.rs            # TABLES + recipes, recipe_lines
  contract.rs            # contract tests
crates/store-sqlite/, crates/store-postgres/
  migrations/0012_production.sql
  src/{lib,tx,operations,recipes,transfer}.rs (+ .sqlx)
crates/api/src/
  error.rs               # details.line (AtLine), BeforeSourceDate
  ops/production.rs      # post_production
  ops/{sale,purchase,adjustment,returns,discount,settlement,stock,cancel}.rs
  routes/{recipes,production,health,open_items,operations,reports}.rs, routes/mod.rs, openapi.rs
  reports/build/inventory.rs, reports/pdf templates (inventory)
crates/client/src/{catalog,ops,error,version}.rs
crates/desktop/
  src/controller/production.rs, ui/screens/production.slint
  src/controller/{mod,catalogs,documents,operations,settlements,maintenance,settings,my_account,reports}.rs
  src/help.rs, ui/help.slint, ui/messages.slint, lang/es/LC_MESSAGES/gridflow-desktop.po
  tests/controllers/production.rs, tests/ui/production.rs
crates/api/tests/{production,recipes,scenario_pastry}.rs
.github/workflows/desktop-os.yml
```

---

## Part A — Decisions and Phase 4 carry-overs

### Task 1: Record the owner's decisions and the Phase 5 roadmap

**Files:**
- Modify: `docs/superpowers/specs/2026-12-16-gridflow-design.md` (§18; §7.6 marks), `docs/ROADMAP.md`, this plan ("Decisiones del dueño (pendientes)" → "(aprobadas el <fecha>)")

**Interfaces:** none (docs).

- [x] **Step 1:** Append to spec §18 a block headed `**<fecha>, al aprobar el plan de la Fase 5** [Decisión del dueño]:`, numbered from 38, in Spanish: one item per D1–D11 with the owner's choice and one line on what was discarded and why; one item listing the agent decisions 1–15 the owner did not veto. In §7.6, the `[Propuesta]` mark of "Unidades de medida" becomes `[Decisión del dueño: Fase 5, §18 punto N]`.
- [x] **Step 2:** In this plan, write each D's "Decisión del dueño: X" line under its recommendation; if a D differs from the recommendation, apply the one-line change noted in that D to the affected tasks before Task 2 starts.
- [x] **Step 3:** ROADMAP: Phase 5 row → plan link, 🔄, `0/19 tareas`; "Decisiones pendientes del dueño": the Phase 5 row becomes decided.
- [x] **Step 4:** Commit `docs: record owner decisions for phase 5`.

---

### Task 2: Line details on stock errors and a `before_source_date` code

**Files:**
- Modify: `crates/api/src/error.rs`, `crates/api/src/ops/{sale,purchase,adjustment,returns,discount,settlement,opening}.rs`, every route's OpenAPI `responses` that list `insufficient_stock` or the before-date `422`, `crates/client/src/error.rs`, `crates/desktop/src/controller/documents.rs` (`refusal`), `crates/desktop/src/controller/{assets,settlements}.rs` (their `line_of` callers), `crates/desktop/ui/messages.slint`, the es `.po`
- Test: unit tests in `error.rs`; `crates/api/tests/{sales,adjustments,returns,discounts,settlements}.rs`; `crates/client/tests/endpoints.rs`; `crates/desktop/tests/controllers/documents.rs`

**Interfaces:**
- Produces:
  - `ErrorBody` gains `#[serde(skip_serializing_if = "Option::is_none", default)] pub details: Option<ErrorDetails>`; `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)] pub struct ErrorDetails { pub line: usize }` (0-based index of the request's `lines`/`inputs`).
  - `ApiError::AtLine { line: usize, error: Box<ApiError> }` (status, code and message of `error`, plus `details.line`) and `impl ApiError { pub fn at_line(self, line: usize) -> ApiError }` (an `AtLine` is not wrapped twice). Every per-line stock or serial failure is wrapped where the line index is known: `StockOut::take` callers, `serial_taken` checks, and `check_serials` in sales, purchases, adjustments, supplier returns and the opening's stock lines.
  - `ApiError::BeforeSourceDate(&'static str)` → `422`, code `before_source_date`, the same English messages as today (`"date must not be before the date of the sale"`, …, `"date must not be before the date of the document it settles"`). Used by returns, discounts and settlements.
  - `ClientError::Api` gains `details: Option<ErrorDetails>` (re-exported from `gridflow_api`). Existing destructures add `..`.
  - Desktop `refusal`: the line comes from `details.line` when present (the message match stays as a fallback for an older server); `before_source_date` lands on the date field with `Messages.error-text("before_source_date")`; the `BEFORE_SOURCE` message prefix is removed.

- [x] **Step 1: Write the failing tests:** unit `at_line_adds_details` (`InsufficientStock` at line 1 → 409, `insufficient_stock`, body `details.line == 1`); `at_line_does_not_nest`; `before_source_date_is_422`; `errors_without_line_have_no_details_key` (the JSON of `NotFound` has exactly `code` and `message`). API (`engines()`): `second_sale_line_short_names_line_1` (two lines, the second asks 5 of 3 on hand → `details.line == 1`); `adjustment_serial_unavailable_names_its_line`; `return_before_sale_is_before_source_date`; `payment_before_invoice_is_before_source_date`. Client `details_reach_the_caller`. Desktop `stock_error_lands_on_the_line_from_details` and `before_source_date_lands_on_the_date`.
- [x] **Step 2:** `cargo test -p gridflow-api -p gridflow-client -p gridflow-desktop` → the new tests fail.
- [x] **Step 3:** Implement.
- [x] **Step 4:** `cargo test --workspace` (PG URL set) → pass; existing tests that asserted `validation_error` for a before-date refusal now assert `before_source_date` (list them in the PR).
- [x] **Step 5:** Commit `feat(api): line details on stock errors and a before_source_date code`.

- As built: repeated or malformed serial numbers and a supplier return's `layer_consumed` also carry `details.line`; the line is wrapped for customer returns too (one shared function). `any_live` in `ops/stock.rs` became the per-line `check_free`. In the desktop, returns and openings leave blank lines out of the request, so `on_form_line` turns the request index into the form's, and `refusal_in` keys an opening's lines `stock[i]`; `layer_consumed` lands on the line's quantity. No `.po` change was needed: `before_source_date` in `error-text` reuses a message already translated.

---

### Task 3: `/health` capabilities and the document date of open items

**Files:**
- Modify: `crates/store/src/{lib,contract}.rs`, `crates/store-sqlite/src/lib.rs`, `crates/store-postgres/src/lib.rs` (+ `.sqlx`), `crates/api/src/routes/{health,open_items}.rs`, `crates/client/src/version.rs` (tests only), `crates/desktop/src/controller/{settlements,maintenance}.rs`, `crates/desktop/ui/screens/maintenance.slint`
- Test: contract; `crates/api/tests/{health,settlements}.rs`; `crates/desktop/tests/controllers/{settlements,maintenance}.rs`

**Interfaces:**
- Produces:
  - `Store::supports_backup(&self) -> bool` (default `false`; SQLite `true`).
  - `HealthResponse.capabilities: Vec<String>` — `["backup"]` on SQLite, `[]` on PostgreSQL (an added field; older apps ignore it).
  - `Store::list_open_items(&self, kind: OpenItemKind, only_open: bool) -> Result<Vec<(OpenItem, NaiveDate)>, StoreError>` (the date of the item's operation, same order as today).
  - `OpenItemDto.document_date: NaiveDate`.
  - Desktop: `open_item_rows` reads `document_date` and no longer pages through operations (the T25 two-page fallback and its `—` are removed). The backup tab shows the `pg_dump` text instead of the button when the connected server's `capabilities` lacks `"backup"` (read once from `health()` at sign-in; kept in the shell state).

- [x] **Step 1: Write the failing tests:** contract `open_items_carry_their_document_date`; API `health_lists_backup_only_on_sqlite` (`engines()`), `open_items_have_document_date`; desktop `open_items_show_document_dates_beyond_two_pages` (600 operations, the oldest invoice still shows its date) and `backup_button_hidden_without_capability` (a PostgreSQL embedded test server, `tests/controllers/pg.rs` helper).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` (PG URL set) → pass; `bash scripts/sqlx-check.sh`.
- [x] **Step 5:** Commit `feat(api): health capabilities and open item document dates`.

- As built: `HealthResponse.capabilities` was `Option<Vec<String>>` in Rust, so the app could tell an older server that did not send the field (`None`: the button stayed and the API's refusal explained itself) from one without backup (`[]`). Task 14 replaced it with a plain `Vec<String>`, because the minimum schema 12 leaves out those older servers. On the wire and in OpenAPI it is always a required array. The desktop keeps it in `Session.capabilities`, read by `load_session` (sign-in, and again when the user refreshes). The dates test seeds 1,000 operations after the invoice, not 600: a page held 500, so 600 fitted in the two pages of the old fallback and would not have failed.

---

### Task 4: Sankey label width in core (M9)

**Files:**
- Modify: `crates/core/src/sankey/{layout,mod}.rs`, `crates/api/src/reports/svg.rs`, `crates/desktop/src/sankey_view.rs`, `crates/api/tests/golden/sankey_reference.svg` (only if it changes)
- Test: unit tests in `layout.rs`, `svg.rs`; `crates/desktop/tests/controllers/dashboard.rs`

**Interfaces:**
- Consumes: `LayoutOptions`, `LabelBox { node, x, y, anchor, visible }`, `SankeyGeometry.labels` (Phase 4 T4).
- Produces:
  - `pub fn label_width(lines: &[&str], char_width: i64) -> i64` = the longest line's `chars().count() × char_width`.
  - `pub fn fit_label_widths(geometry: &mut SankeyGeometry, widths: &[i64], options: &LayoutOptions) -> Result<(), CoreError>` (`widths.len()` must equal the node count, else `InvalidAmount`): a visible `Start` label whose `x + width` passes the left edge of the nearest node in the next column minus `label_gap`, or an `End` label whose `x − width` passes the right edge of the previous column plus `label_gap`, becomes `visible: false`. The canvas edge counts as a column edge for the first and last columns. Totals keep the priority rule of Phase 4 (they are checked last, so a category hides before a total does).
  - `pub const LABEL_CHAR_WIDTH: i64` in `sankey` (layout units per character, shared by the SVG and the app so both hide the same labels; value measured from Inter at the label size in the PR).
  - `svg.rs` and `sankey_view.rs` call `fit_label_widths` with `label_width(&[name, amount], LABEL_CHAR_WIDTH)` right after `layout`.

- [x] **Step 1: Write the failing tests:** `long_label_crossing_the_next_column_is_hidden` (a 40-character category name at width 1200 px-equivalent → hidden; an 8-character one stays); `end_labels_check_the_previous_column`; `widths_must_match_nodes`; `fitting_never_shows_a_hidden_label`; svg `hidden_wide_labels_are_not_drawn`; desktop `app_and_svg_hide_the_same_labels` (same model, same size → same `visible` vector).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass (re-bless the golden SVG with `GRIDFLOW_BLESS=1` only if the reference model's labels change, and show the diff in the PR).
- [x] **Step 5:** Commit `feat(core): hide sankey labels that run into the next column`.
- As built: `LABEL_CHAR_WIDTH` is 620 (6.2 px; Inter averages 6.1 px over Spanish names and amounts). Each label is judged by its own width against the columns' edges, so no label's result depends on another's: the "totals last" order has nothing to decide, and `fit_label_widths` does not look at which labels are totals. The Phase 4 priority stays in `layout`; a total is hidden only when it does not fit itself. The golden SVG did not change. The tests `long_names_are_cut` (SVG) and `hostile_names_render` (API) now draw at 2400 px, because a 40-character name does not fit between two columns at 1200 px.

---

### Task 5: One embedded-API restart helper (M7) and corrected forms that survive a kind switch

**Files:**
- Modify: `crates/desktop/src/controller/{mod,settings,maintenance,my_account,documents,operations}.rs`
- Test: `crates/desktop/tests/controllers/{settings,maintenance,my_account,documents,operations}.rs`

**Interfaces:**
- Produces:
  - `Controller::with_backend<F, Fut>(&self, work: F, done: impl FnOnce(&Controller, Result<(), ClientError>) + 'static)` where `F: FnOnce(Backend, ApiClient) -> Fut`, `Fut: Future<Output = (Option<Backend>, Result<(), ClientError>)> + Send`: takes the backend out, sets `restarting` (one flag, read through `Controller::restarting(&self) -> bool`), pushes the work to `connecting`, stores the returned backend, calls `server_lost()` when no backend is running **before** any `is_current(shell)` early return, then resets `restarting`. `save_token`, `move_from_tab`, `switch_from_tab` and `change_mode_from_panel` use it; `settings.restarting` and the per-call flags are removed.
  - `open_documents` with a kind different from the one holding an unposted corrected form keeps that form: `DocumentData.parked: Option<(DocumentKind, DocumentForm)>` stores it on the switch and puts it back when its kind is opened again; `pending_correction()` keeps pointing at it meanwhile.

- [x] **Step 1: Write the failing tests:** `every_restart_sets_and_clears_one_flag` (each of the four actions: `restarting()` true while the fake start is pending, false after); `failed_restart_after_session_end_reports_server_lost` (the case of final-review M7: a late 401 during a token save whose two starts fail → `server_lost` called); `switching_kind_keeps_the_unposted_correction` (correct a sale, open Purchases, open Sales again → the corrected sale form is back with its typed edits, and Operations still shows the pending notice).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test -p gridflow-desktop` → pass, and the existing restart tests pass unchanged.
- [x] **Step 5:** Commit `refactor(desktop): one restart helper and parked corrected forms`.

As built:
- `with_backend<T, F, Fut>(&self, work: F, done: impl FnOnce(&Controller, T) + Send + 'static)` with `Fut: Future<Output = (Option<Backend>, T)> + Send + 'static`: the callers need their own results and `UiError` codes, which `Result<(), ClientError>` cannot carry. The helper keeps the returned backend and calls `server_lost()` only while the connection (`generation`) is the one the backend was taken from; otherwise it stops that backend. `restarting` is always reset. Ending the session does not move `generation`, so M7 is closed; changing the mode and a completed switch move it on purpose.
- `parked` is `Option<(DocumentKind, Draft)>`, so a corrected expense is kept too. A corrected form parked while it is being recorded is dropped once recorded.
- The restart tests are unit tests in `controller/mod.rs` (they need a `Controller` and its private helper); `switching_kind_keeps_the_unposted_correction` is in `tests/ui/operations.rs`. The suites in `tests/controllers/` never build a `Controller`.

---

### Task 6: CI path filter and test hygiene (M14)

**Files:**
- Modify: `.github/workflows/desktop-os.yml` (`paths`: add `crates/api/**`, `crates/store/**`, `crates/store-sqlite/**` (already there), `crates/store-postgres/**`), workspace `Cargo.toml` (`slint = "=1.19.1"`, `slint-build = "=1.19.1"`), `crates/desktop/tests/ui/common.rs` (`wait_until`, `rect`), the six UI files that copy them
- Test: the UI target

**Interfaces:**
- Produces: `pub fn wait_until(condition: impl FnMut() -> bool, timeout: Duration) -> bool` and `pub fn rect(…)` (the existing signatures, moved) in `ui/common.rs`.

- [x] **Step 1:** Move the helpers; delete the copies.
- [x] **Step 2:** `cargo test -p gridflow-desktop --test ui` → pass; `cargo tree -i slint` shows exactly 1.19.1.
- [x] **Step 3:** Push and confirm the PR triggers `Desktop OS` only through the new paths when a test commit touches `crates/api/` (note the run in the PR). No `timeout-minutes` changes.
- [x] **Step 4:** Commit `ci: run the os legs for api and store changes`.
- As built: `wait_until(app, test)` and `rect(element)` keep the signatures the six files already had, not the `(condition, timeout) -> bool` form above. The `slint` pins are in `crates/desktop/Cargo.toml`, the only manifest that names them. This task's PR edits `desktop-os.yml`, itself in the filter, so step 3 waited for a later PR: confirmed on PR #123, which touched only crates/api and docs: the Desktop OS workflow ran (50965934524).
- Also in this task: the "Run tests" step kept hitting its 3-minute limit on Windows with every test passing. The `ui` target now runs next to the other targets, and the Windows temporary files are on the runner's work drive. No limit changed.

---

## Part B — Core

### Task 7: Units of measure and recipe scaling (D1, D3)

**Files:**
- Create: `crates/core/src/unit.rs`, `crates/core/src/production.rs`
- Modify: `crates/core/src/{lib,error}.rs`, `crates/api/src/error.rs` (`From<CoreError>` messages and its exhaustive test)
- Test: unit tests in `unit.rs`, `production.rs`, `error.rs`

**Interfaces:**
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)] pub enum Dimension { Mass, Volume, Count }`.
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)] pub enum Unit { Kilogram, Gram, Liter, Milliliter, Piece }` with `ALL`, `parse(text: &str) -> Option<Unit>` (aliases of agent decision 9, trimmed, case-insensitive), `symbol(self) -> &'static str` (`"kg"`, `"g"`, `"L"`, `"mL"`, `"pza"`), `dimension(self) -> Dimension`, `factor(self) -> i64` (to the dimension's small unit: kg 1000, g 1, L 1000, mL 1, pza 1).
  - `pub fn convert_quantity(quantity: Quantity, from: &str, to: &str) -> Result<Quantity, CoreError>`: same text (trimmed, case-insensitive) or same `Unit` → unchanged; both known units of one dimension → `quantity × factor(from) / factor(to)`, exact in thousandths or `CoreError::InexactConversion`; otherwise `CoreError::IncompatibleUnits`. Overflow → `Overflow`.
  - `pub fn normalize_unit(text: &str) -> String`: a known unit's `symbol`, else the trimmed text.
  - `pub fn scale_quantity(per_yield: Quantity, yield_qty: Quantity, output: Quantity) -> Result<Quantity, CoreError>`: `per_yield × output / yield_qty` in thousandths with `rust_decimal`, rounded half away from zero; a non-positive argument → `InvalidQuantity`; a result of zero → `InvalidQuantity`.
  - `CoreError::{IncompatibleUnits, InexactConversion}`; API messages `"units cannot be converted"` and `"the quantity does not convert exactly; keep this product in g or mL"` (`422 validation_error`).

- [x] **Step 1: Write the failing tests:** `kilos_to_grams_and_back` (`0.5 kg → 500 g`, `1250 g → 1.25 kg`); `liters_to_milliliters` (`0.25 L ↔ 250 mL`); `aliases_parse` (`"Kilos"`, `" gr "`, `"ml"`, `"Piezas"`); `same_free_text_unit_passes` (`"charola"` → `"Charola"` unchanged); `mass_to_volume_is_incompatible`; `piece_to_gram_is_incompatible`; `inexact_conversion_is_refused` (`2.5 g → kg`); `overflow_is_reported`; `scale_recipe` (flour 0.5 kg per 2 cakes, 10 cakes → 2.5 kg; eggs 6 per 2, 5 → 15; `0.001` per 3, 1 → `0.000` → `InvalidQuantity`; 1 per 3, 1 → `0.333`; 2 per 3, 1 → `0.667`); API `core_unit_errors_are_422`.
- [x] **Step 2:** `cargo test -p gridflow-core` → fail.
- [x] **Step 3:** Implement.
- [x] **Step 4:** `cargo test -p gridflow-core -p gridflow-api` → pass.
- [x] **Step 5:** Commit `feat(core): units of measure and recipe scaling`.
- As built: `Unit` serializes in snake_case (`"kilogram"`), like the other core enums; the brief gave no wire form. Parsing and comparing share one fold (trim, Unicode `to_lowercase`), so `"CAJÓN"` equals `"cajón"` and `"kilo"` equals `"kg"`. `convert_quantity` is `i128` integer math and checks the remainder before the `i64` fit. `scale_quantity` uses `Decimal`, so operands whose product passes 7.9e28 (about 3e11 units each) report `Overflow`. Core messages: "incompatible units", "inexact unit conversion"; the API texts are the ones above.

> D1-B: add a user unit table read by the API and pass its factors to `convert_quantity`. D3-B: this task also widens `Quantity` to 6 decimals.

---

## Part C — Storage

### Task 8: Migration 0012: production kind, recipes and line roles

**Files:**
- Create: `crates/store-sqlite/migrations/0012_production.sql`, `crates/store-postgres/migrations/0012_production.sql`
- Modify: `crates/store/src/{model,transfer}.rs`, `crates/store-sqlite/src/{lib,operations}.rs`, `crates/store-postgres/src/{lib,operations}.rs` (+ `.sqlx`), every `OperationLine { … }` literal in `crates/api/src/ops/*.rs` and tests (`production_role: None`)
- Test: contract; `crates/store-sqlite/tests/file_backed.rs`; `crates/api/tests/migrate.rs`

**Interfaces:**
- Produces:
  - SQLite migration (pattern of `0004_serial_reuse.sql`, `PRAGMA defer_foreign_keys = ON`): rebuild `operations` with the same columns in the same order and `'production'` added to the `kind` CHECK; recreate `operations_kind_date`, `operations_related`, `operations_date`. PostgreSQL: `ALTER TABLE operations DROP CONSTRAINT operations_kind_check, ADD CONSTRAINT operations_kind_check CHECK (kind IN (…, 'production'))`.
  - Both: `CREATE TABLE recipes (product_id <id> PRIMARY KEY REFERENCES products (id), yield_qty <int> NOT NULL CHECK (yield_qty > 0), notes TEXT NOT NULL, updated_at <timestamp> NOT NULL, updated_by <id> NOT NULL REFERENCES users (id))`; `CREATE TABLE recipe_lines (product_id <id> NOT NULL REFERENCES recipes (product_id), line_no INTEGER NOT NULL, input_product_id <id> NOT NULL REFERENCES products (id), quantity <int> NOT NULL CHECK (quantity > 0), unit TEXT NOT NULL, PRIMARY KEY (product_id, line_no))`; `ALTER TABLE operation_lines ADD COLUMN production_role TEXT CHECK (production_role IN ('input', 'output'))`. Types as the engine's existing tables (`TEXT`/`uuid`, `INTEGER`/`bigint`, `TEXT`/`timestamptz`).
  - `OperationKind::Production => "production"`; `keyed_enum! { ProductionRole { Input => "input", Output => "output" } }`; `OperationLine.production_role: Option<ProductionRole>` (read and written by both stores).
  - `pub struct RecipeLine { pub line_no: i32, pub input_product_id: Uuid, pub quantity: Quantity, pub unit: String }`; `pub struct Recipe { pub product_id: Uuid, pub yield_qty: Quantity, pub notes: String, pub lines: Vec<RecipeLine>, pub updated_at: DateTime<Utc>, pub updated_by: Uuid }`; `pub struct NewRecipe { pub product_id: Uuid, pub yield_qty: Quantity, pub notes: String, pub lines: Vec<RecipeLine>, pub updated_by: Uuid }`.
  - `transfer::TABLES` gains `"recipes", "recipe_lines"` right after `"products"`; `LATEST_SCHEMA_VERSION = 12`.

- [x] **Step 1: Write the failing tests:** contract `schema_version_is_12`; `production_lines_keep_their_role` (insert an operation of kind `production` with an output and an input line, read back the roles); file-backed `upgrade_from_11_keeps_every_row` (a SQLite file built at 0011 with the quarter scenario of `tests/common/scenario.rs`, a cancelled sale and a return → migrate to 12 → per-table row counts equal, `PRAGMA foreign_key_check` empty, `PRAGMA integrity_check` = `ok`, the operation rows byte-equal by id, and the nine JSON reports for the scenario year equal before and after); migrate `tables_follow_foreign_keys` (still passes with the new tables) and `migrated_reports_are_identical` (still passes, now with one recipe in the source).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` (PG URL set) → pass; `bash scripts/sqlx-check.sh`.
- [x] **Step 5:** Commit `feat(store): production operations, recipes and line roles`.
- As built: the code after this task writes `production_role`, so it cannot post onto a schema-11 file. The upgrade tests start from `crates/store-sqlite/tests/fixtures/schema_11.sql`, a dump written by the last schema-11 build (quarter scenario, plus a sale cancelled in April and a return by serial number), and `schema_11_reports.json`, its nine reports for 2027. `file_backed.rs` compares every row of every table in `rowid` order and the whole `sqlite_schema`; `crates/api/tests/migrate.rs` (`upgraded_schema_11_reports_are_identical`) compares the reports. `a_failed_upgrade_from_11_changes_nothing_and_can_be_retried` is extra. The SQLite migration creates `operations_related` before copying the rows back: with the index created last, 30 000 operations took 16 s instead of 1 s. `OperationKind::Production` also needed its report label and its name in the app's operation list ("Production" / "Producción").

> D4-B: add `recipe_versions` here. D10-B: also rebuild `serial_items` with a `consumed` status.

---

### Task 9: Recipe storage

**Files:**
- Create: `crates/store-sqlite/src/recipes.rs`, `crates/store-postgres/src/recipes.rs`
- Modify: `crates/store/src/{lib,tx,contract}.rs`, both stores' `lib.rs` and `tx.rs` (+ `.sqlx`)
- Test: contract (both engines)

**Interfaces:**
- Consumes: Task 8 types.
- Produces:
  - `Store::put_recipe(&self, recipe: NewRecipe) -> Result<Recipe, StoreError>`: one transaction; replaces any recipe of the product (its lines are deleted and rewritten, `line_no` = position); `updated_at` = now. An unknown product, input product or user → `Invalid`. Kind and activity rules are the API's job.
  - `Store::recipe(&self, product_id: Uuid) -> Result<Recipe, StoreError>` (`NotFound` if none); `Store::list_recipes(&self) -> Result<Vec<Recipe>, StoreError>` (by product name, lines by `line_no`); `Store::delete_recipe(&self, product_id: Uuid) -> Result<(), StoreError>` (`NotFound` if none).
  - `StoreTx::recipe(&mut self, product_id: Uuid) -> Result<Option<Recipe>, StoreError>` (a plain read inside a posting transaction, after `lock_products`).

- [x] **Step 1: Write the failing tests:** `put_then_read_recipe` (yield `2`, lines `0.5` kg harina, `6` pza huevo → read back equal); `put_replaces_the_lines` (3 lines then 1 → 1 line, `line_no` 0); `recipe_of_unknown_product_is_invalid`; `delete_recipe_then_not_found`; `list_recipes_by_product_name`; `tx_reads_the_recipe`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` (PG URL set) → pass; `bash scripts/sqlx-check.sh`.
- [x] **Step 5:** Commit `feat(store): recipe storage`.
- As built: on PostgreSQL both recipe writes first take the products they name `FOR KEY SHARE` in ascending id order and then the recipe row, so two writes of one recipe queue, and a posting that holds `lock_products` keeps the recipe from changing until it ends (contract `concurrent_recipe_writes_never_mix`, extra, and `tx_reads_the_recipe`). `list_recipes` sorts by `name_key`, so upper/lower case does not count and both engines agree. A quantity that is not positive is `Invalid` too. A second commit, from the Task 8 review, makes `upgrade_from_11_keeps_every_row` stricter (distinct memos, `rowid` order unlike id order, one session) and documents the schema-11 fixture in `crates/store-sqlite/tests/fixtures/README.md`.

---

## Part D — API

### Task 10: Recipe routes (D4, D5)

**Files:**
- Create: `crates/api/src/routes/recipes.rs`, `crates/api/tests/recipes.rs`
- Modify: `crates/api/src/routes/mod.rs`, `crates/api/src/openapi.rs` (tag `recipes`: "What a finished good is made of, and how many units one batch yields")

**Interfaces:**
- Consumes: Tasks 7, 9; `Writer`, `AuthUser`.
- Produces:
  - `PutRecipeRequest { yield_quantity: Quantity, notes: Option<String> /* ≤ 500 */, lines: Vec<RecipeLineRequest> /* 1..=100 */ }`, `RecipeLineRequest { product_id: Uuid, quantity: Quantity, unit: Option<String> /* absent = the input's own unit */ }` (`deny_unknown_fields`, `Serialize + Deserialize`).
  - `RecipeDto { product_id, name, unit /* the output's */, yield_quantity: Quantity, notes, lines: Vec<RecipeLineDto>, updated_at, updated_by }`, `RecipeLineDto { line_no: i32, product_id: Uuid, name: String, quantity: Quantity, unit: String, stock_quantity: Quantity /* in the input's own unit */, stock_unit: String }`; `RecipeResponse { recipe: RecipeDto }`, `RecipesResponse { recipes: Vec<RecipeDto> }`.
  - `GET /api/v1/recipes` (any role), `GET /api/v1/products/{id}/recipe` (any role; `404 not_found` without one), `PUT /api/v1/products/{id}/recipe` (Writer; 200 with the saved recipe), `DELETE /api/v1/products/{id}/recipe` (Writer; 204).
  - PUT rules (`422`, with `details.line` for line rules): the product exists, is active and `finished_good`; each input is active, not a service, `raw_material` or `finished_good` (D5-A), not the product itself, not serial tracked (D10-A), not repeated; `quantity` positive; `unit` converts exactly into the input's unit (`convert_quantity`), and is stored normalized (`normalize_unit`); `yield_quantity` positive and whole when the output's unit is `pza`.

- [x] **Step 1: Write the failing tests** (`engines()`): `put_and_get_recipe` (vanilla cake yields 2: 500 g harina (kept in kg), 400 g azúcar (kg), 6 huevo (pza), 0.25 kg mantequilla (g), 250 mL leche (L) → `stock_quantity` 0.5, 0.4, 6, 250, 0.25); `put_replaces`; `recipe_needs_a_finished_good` (resale → 422); `inputs_follow_d5` (service, resale, the product itself, a repeat → 422 with `details.line`); `inexact_unit_is_422_on_its_line` (2.5 g into kg → `details.line == 0`); `incompatible_unit_is_422` (500 g of a `pza` product); `serial_input_is_422`; `viewer_reads_but_cannot_write` (GET 200, PUT 403); `delete_then_404`; `list_recipes`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(api): recipes`.

- As built: the input and output rules are in `crates/api/src/ops/recipe.rs` (`check_input_count`, `check_output`, `check_inputs`), so Task 11 calls them. A serial-tracked finished good cannot have a recipe (`422`, D10-A): no order could make it. A `PUT` for an unknown product is `422`, as the rules above say; `GET` and `DELETE` are `404`. `notes` follows the memo's rules (trimmed, no control characters, so no line breaks) and is an empty string when there are none.

> D5-B: inputs accept only `raw_material`. D1-C: `unit` must equal the input's unit.

---

### Task 11: Production orders (§7.6, D6, D7, D9, D10)

**Files:**
- Create: `crates/api/src/ops/production.rs`, `crates/api/src/routes/production.rs`, `crates/api/tests/production.rs`
- Modify: `crates/api/src/ops/mod.rs`, `crates/api/src/routes/{mod,operations}.rs` (`OperationLineDto.production_role`), `crates/api/src/openapi.rs` (tag `production`: "Turning raw materials into finished goods")

**Interfaces:**
- Consumes: Tasks 2, 7, 8, 9; `PostingContext`, `StockOut::{read, take, write}`, `add_stock`, `check_active`, `referenced`, `checked_sum`.
- Produces:
  - `ProductionRequest { date: NaiveDate, memo: Option<String>, product_id: Uuid, quantity: Quantity, inputs: Option<Vec<ProductionInput>> /* 1..=100 */ }`, `ProductionInput { product_id: Uuid, quantity: Quantity, unit: Option<String> }` (`deny_unknown_fields`, both serde directions).
  - `pub async fn produce(store: &Arc<dyn Store>, user_id: Uuid, request: ProductionRequest) -> Result<OperationDetail, ApiError>`: validate → begin → `check_date` → lock the output and every input in one `lock_products` call → `inputs` absent: read the recipe (`StoreTx::recipe`; none → `422 "this product has no recipe; send the inputs"`) and `convert_quantity` each line into the input's unit, then scale it with `scale_quantity` (this order: 500 g for 3 cakes of a product kept in kg is 0.5 kg, then 0.167 kg for one cake; scaling first would give 166.667 g, which does not convert exactly); present: convert each → check the Task 10 input rules plus the output's (active `finished_good`, not serial tracked; `quantity` positive, whole for `pza`) → `StockOut::read` at `date` → `take` each input in request order (errors `.at_line(i)`) → total = `checked_sum` of the costs; total 0 → `422 "the inputs have no cost to carry"` (agent decision 5) → operation `Production`, base currency, no contact → entry: `Inventory` debit total, then one `Inventory` credit per input with a cost → lines: line 0 output (`production_role: Output`, `quantity`, `cost_base` = total, money fields 0, `TaxTreatment::Exempt`), lines 1.. inputs (`Input`, the converted quantity, its cost) → `record` → `StockOut::write(ctx, SerialStatus::WrittenOff)` (never reached for serials, D10-A) → `add_stock(ctx, &op, 0, product_id, quantity, total, &[])` → commit.
  - `POST /api/v1/production-orders` (Writer) → `201 PostedOperationResponse` (warnings always empty). OpenAPI lists 401, 403, 409 (`period_closed`, `insufficient_stock`, `insufficient_stock_at_date`, `not_initialized`), 422, 500.
  - `OperationLineDto.production_role: Option<ProductionRole>` (`skip_serializing_if` none).

- [x] **Step 1: Write the failing tests** (`engines()`, the Task 10 recipe, purchases dated 2027-01-04, exempt, cash: harina 25 kg @ 1 800, azúcar 10 kg @ 2 600, huevo 180 pza @ 300, mantequilla 2 000 g @ 22, leche 12 L @ 2 800):
  - `order_from_recipe_costs_fifo` (2027-01-05, 10 pasteles, no `inputs` → input costs 4 500, 5 200, 9 000, 27 500, 3 500; output `cost_base` 49 700; a layer of 10 worth 49 700; entry Inventory 49 700 Dr and five Inventory Cr summing 49 700; the income statement of January is unchanged by the order);
  - `actual_quantities_absorb_normal_waste` (then 4 pasteles with harina 1.1 kg typed → harina cost 1 980, total 20 060);
  - `insufficient_flour_names_the_line` (100 pasteles → `409 insufficient_stock`, `details.line == 0`, nothing written);
  - `order_before_purchase_is_at_date` (dated 2027-01-03 → `insufficient_stock_at_date`);
  - `cake_sale_before_its_order_is_at_date` (a sale of 1 pastel dated 2027-01-04 → `insufficient_stock_at_date`);
  - `one_cake_of_a_three_cake_recipe` (500 g of a kg product for 3 cakes, order of 1 → 0.167 kg consumed);
  - `order_in_closed_period_is_refused`;
  - `no_recipe_and_no_inputs_is_422`; `output_must_be_finished_good`; `output_cannot_be_an_input`; `zero_cost_inputs_are_422` (a raw material counted in at value 0);
  - `serial_products_are_refused` (D10-A);
  - `concurrent_orders_never_oversell` (a raw material with 1 kg, two orders of 1 kg each posted at once → one 201, one 409; on-hand 0);
  - `viewer_cannot_produce`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` (PG URL set) → pass.
- [x] **Step 5:** Commit `feat(api): production orders`.

- As built: the recipe names the inputs to lock, but it is only stable once the output is locked. `produce` reads it, locks everything in one `lock_products` call and reads it again under the lock. If the recipe now names a product that was not locked, the transaction is dropped and the order starts over, up to 5 times, and then answers `422 validation_error` ("the recipe changed while the order was being recorded; try again"). `an_order_uses_one_version_of_a_recipe_that_changes` covers it. An unknown product is `422` without a line, as in sales. `details.line` is the 0-based index in `inputs` or, without them, in the recipe, while the operation's own `line_no` is one more (line 0 is the output). A recipe line that scales to less than 0.001 is `422` on its line. A second commit adds the recipe tests the Task 10 review asked for.

> D6-B: refuse `inputs` that differ from the scaled recipe. D7-B is not offered by this plan. D9-B: add `waste` lines posting to Shrinkage. D10-B: accept serials on inputs and outputs.

---

### Task 12: Cancelling production, and its place in the operation list (D8)

**Files:**
- Modify: `crates/api/src/ops/cancel.rs` (only if a test shows a gap), `crates/api/src/routes/operations.rs` (OpenAPI: `production` among the kinds)
- Test: `crates/api/tests/production.rs`, `crates/api/tests/cancellations.rs`

**Interfaces:**
- Consumes: Task 11; the generic cancellation of Phase 2 T18.
- Produces: no new route. A production cancels like any operation: its consumptions go back on their layers, its output layer must be untouched (`409 layer_consumed`) and becomes inactive, the reversal posts on the order's date while it is open and on the request's date otherwise. `GET /operations?kind=production` lists orders.

- [x] **Step 1: Write the failing tests** (`engines()`): `cancel_untouched_order_restores_stock` (after Task 11's first order, cancel → every input's on-hand and value as before the order, the output's 0, a journal that still balances); `cancel_after_a_sale_is_layer_consumed` (sell 1 cake, cancel → 409, nothing changed); `cancel_after_a_writeoff_is_layer_consumed`; `cancel_purchase_used_by_an_order_is_layer_consumed`; `cancel_order_of_closed_month_posts_in_open_period` (close January, cancel in February → reversal dated in February, January's income statement and inventory report JSON identical before and after); `list_operations_by_production_kind`.
- [x] **Step 2:** fail (or pass: then the tests are the deliverable, and the PR says the generic rule already covered production). **Step 3:** implement any gap. **Step 4:** pass.
- [x] **Step 5:** Commit `test(api): cancelling production orders`.

- As built: the six tests passed without a change to `cancel.rs`: the generic rule already covered production, so the tests are the deliverable. Each was shown to fail when the line it guards in `cancel.rs` or `stock.rs` was broken (the untouched-layer check, the restore of consumed layers, the inactive output layer, the posting date, the layer write of a take, the `kind` filter), and the file was restored. Five of them run on `engines_at(2027-02-10)` so the inventory report at 2027-01-31 means the same as the ledger. The only source change is documentation in `routes/operations.rs`: `production` among the examples of `kind`, and a sentence in the cancel route about the order's inputs and output; `the_openapi_document_describes_cancellations` checks both. A second commit, from the Task 11 review, adds `an_order_draws_from_layers_up_to_its_date` (one input from two layers with a half-cent split, dated between two purchases, inventory value conserved to the cent) and `an_order_can_use_the_goods_of_another_order` (icing made, then used in a cake: cancelling the icing first is `409 layer_consumed`, cancelling the cake first then the icing works), and names production in the doc of `ops/stock.rs` and beside the `WrittenOff` that `ops/production.rs` never stores (D10-A).

---

### Task 13: Inventory report: units, kinds and subtotals

**Files:**
- Modify: `crates/api/src/reports/build/inventory.rs`, `crates/api/src/routes/reports.rs` (`InventoryRowDto`, `InventoryReport`), `crates/api/src/reports/i18n.rs` (labels), the inventory Typst template under `templates/`, `crates/desktop/src/controller/reports.rs`, `crates/desktop/ui/screens/reports.slint`, the es `.po`
- Test: `crates/api/tests/reports_balances.rs`, `crates/api/tests/reports_pdf.rs`, `crates/desktop/tests/controllers/reports.rs`

**Interfaces:**
- Produces:
  - `InventoryRowDto` gains `kind: ProductKind` and `unit: String`.
  - `InventoryReport` gains `by_kind: Vec<InventoryKindTotalDto { kind: ProductKind, label: String, value: i64 }>` (only kinds with rows, in `ProductKind::ALL` order; labels es "Mercancía de reventa", "Materias primas", "Productos terminados", en "Resale goods", "Raw materials", "Finished goods"); `total_value` = sum of `by_kind`.
  - PDF and app: quantities print with the unit ("21.4 kg"); a subtotal row per kind.

- [x] **Step 1: Write the failing tests:** `inventory_rows_carry_kind_and_unit`; `kind_subtotals_add_up` (the Task 11 data after the first order: raw materials 152 900, finished goods 49 700, total 202 600); PDF `inventory_pdf_shows_units` (the extracted text contains `22.5 kg`, the flour left after the first order); desktop `inventory_table_shows_units_and_subtotals`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** `cargo test --workspace` → pass.
- [x] **Step 5:** Commit `feat(api): inventory report by kind with units`.

- As built: the desktop needed no source change and no `.po` entry: its report screen shows the tables of `views::inventory`, the same as the PDF. The stock table is grouped by kind, each group closed by its subtotal; `rows` in the JSON stay by name. Shrinkage and unclassified lines also gained `unit` (`null` without a product), so every quantity of the report prints with its unit. The quantity columns went from 20 mm (18 for unclassified lines) to 30 mm, and `data-table` in `templates/base.typ` sets a right-aligned cell smaller when one of its words is wider than the column, which a 16-character unit in wide letters is. The cake and its supplies of Task 11 moved to `crates/api/tests/common/bakery.rs`. `schema_11_reports.json` gained only `kind`, `unit` and `by_kind`, taken from the rows of `schema_11.sql`.

---

## Part E — Client

### Task 14: Client: recipes, production and schema 12

**Files:**
- Modify: `crates/client/src/{catalog,ops,version}.rs`, `crates/client/tests/endpoints.rs`

**Interfaces:**
- Consumes: Tasks 10 and 11 types.
- Produces (`impl ApiClient`): `recipes() -> RecipesResponse`, `recipe(product_id: Uuid) -> Option<RecipeResponse>` (`404` → `None`), `put_recipe(product_id: Uuid, &PutRecipeRequest) -> RecipeResponse`, `delete_recipe(product_id: Uuid) -> ()`, `production(&ProductionRequest) -> PostedOperationResponse`; `MIN_SCHEMA_VERSION = 12`.

- [x] **Step 1: Write the failing tests:** `recipe_round_trip` (put, get, list, delete, get → `None`); `production_posts_and_lists` (`operations(kind=production)` has it); `insufficient_stock_carries_the_line` (`Api { status: 409, code: "insufficient_stock", details: Some(ErrorDetails { line: 0 }), .. }`); `server_on_schema_11_needs_update`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(client): recipes and production orders`.
- As built: `recipe` answers `None` for any `404`, a product with no recipe or an unknown one. One test beyond the brief's, `recipes_and_production_need_a_writer_to_change` (a viewer reads recipes but gets `403 forbidden` on saving, deleting and producing). With minimum schema 12 every accepted server sends `capabilities`, so `HealthResponse.capabilities` is a plain `Vec<String>` and `Session.capabilities` and `MaintenanceView::new` follow: the "older server, keep the backup button" branch and its `None` cases are gone. The field keeps `#[serde(default)]` because a schema-11 server sends none and the app must still read that `/health` to say "update the server" instead of failing to parse it (`server_on_schema_11_needs_update` guards it: without the default it fails with `Decode`); OpenAPI still lists it as required, and the comment that explains the default is a plain `//` one so it stays out of the published description (checked in `openapi_document_lists_the_health_path`). The version unit test for an older server without the field went, since schema 11 is no longer compatible. The desktop's stub of an incompatible remote server in `incompatible_remote_server` now answers schema 12 with `capabilities`, so it still fails for its version and not for its schema.

---

## Part F — Desktop

Each screen task follows Phase 4 Part D: a controller with plain Rust forms and view data, its `.slint` using the Phase 4 widgets, `HelpButton`s for its concepts, `Messages` texts for its error codes, controller tests against the embedded API, primary actions in a sticky footer checked at 1280 × 720, `busy` and stale-load guards (`generation`), and `can_write` for every write action.

### Task 15: Help topics and units in the product form (D1, D3, D9)

**Files:**
- Modify: `crates/desktop/src/help.rs`, `crates/desktop/ui/help.slint`, `crates/desktop/src/controller/catalogs.rs`, `crates/desktop/ui/screens/catalogs.slint`, the es `.po`
- Test: `crates/desktop/tests/ui/i18n.rs`, `crates/desktop/tests/i18n.rs`, `crates/desktop/tests/controllers/catalogs.rs`

**Interfaces:**
- Produces:
  - `HelpTopic::{Recipe, ProductionOrder, UnitsOfMeasure, ProductionWaste}` with keys `"recipe"`, `"production_order"`, `"units_of_measure"`, `"production_waste"`, each body with a worked pastry example with numbers: Recipe (yields 2 cakes; 10 cakes scale it ×5); ProductionOrder (10 cakes cost $497.00 → $49.70 each; cost moves from raw materials to cakes and reaches Costo de ventas only when sold); UnitsOfMeasure (500 g → 0.5 kg; why yeast used in 2.5 g is kept in g, D3); ProductionWaste (normal waste stays in the cost, NIF C-4; a burnt tray is a merma, D9). The `Shrinkage` body gains one sentence pointing at `ProductionWaste`.
  - Product form: the unit field offers `kg`, `g`, `L`, `mL`, `pza` as choices plus free text; a raw material defaults to `kg` (spec §18 point 39: prices are whole cents per unit, so bulk goods cannot be priced per g), a finished good to `pza`; `HelpButton` `units_of_measure` beside it.

- [x] **Step 1: Write the failing tests:** `every_help_topic_has_both_languages` (the Phase 4 test, now over 28 topics); `help_keys_are_unique`; `po_translates_every_tr_string`; controllers `raw_material_defaults_to_kilograms`, `free_text_unit_still_allowed`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): production help and standard units in the product form`.
- As built: Slint has no editable drop-down, so the unit stays a text field and a row below it ("Common units:") has one button per standard unit, taken from `Unit::ALL`, and the help button. `unit_for_kind(kind, current, keep)` gives the suggestion; goods for resale and services start blank, as before. The suggestion follows the kind until the user types or picks a unit, and never changes an existing product. The unit buttons are hidden when editing, because the API does not let a unit change. The wiring is checked in the existing UI test `kind_drop_down_follows_the_rust_order`, through the real drop-down.

---

### Task 16: Producción screen I: recipes (D4, D5)

**Files:**
- Create: `crates/desktop/src/controller/production.rs`, `crates/desktop/ui/screens/production.slint`, `crates/desktop/tests/controllers/production.rs`
- Modify: `crates/desktop/src/controller/mod.rs` (`Screen::Production`, key `"production"`, after `Adjustments` in `ALL`), `crates/desktop/ui/{app,messages}.slint`, `crates/desktop/ui/screens/shell.slint` (menu entry "Producción"/"Production"), the es `.po`

**Interfaces:**
- Consumes: Task 14 methods; `parse_quantity` (documents.rs); `ProductDto`.
- Produces:
  - `pub struct RecipeForm { pub product_id: Option<Uuid>, pub yield_quantity: String, pub notes: String, pub lines: Vec<RecipeLineForm> }`, `pub struct RecipeLineForm { pub product_id: Option<Uuid>, pub quantity: String, pub unit: String }`.
  - `RecipeForm::from_dto(&RecipeDto) -> RecipeForm`; `RecipeForm::to_request(&self, products: &[ProductDto]) -> Result<(Uuid, PutRecipeRequest), FormErrors>` (keys `"product"`, `"yield_quantity"`, `"lines[i].quantity"`, `"lines[i].unit"`; unit compatibility checked locally with `convert_quantity` so the message appears before posting; blank lines skipped).
  - `pub struct RecipeRow { pub product_id: Uuid, pub name: String, pub yields: String /* "2 pza" */, pub lines: usize, pub updated_at: String }`; `recipe_rows(&RecipesResponse) -> Vec<RecipeRow>`.
  - `save_recipe(client, &RecipeForm, products) -> Result<RecipeDto, PostError>` (an API `422` with `details.line` lands on that line), `remove_recipe(client, product_id)`.
  - The product picker offers active finished goods; the input picker offers products allowed by D5-A; the unit picker offers the units of the input's dimension (`Unit::ALL` filtered) or its own free-text unit. `HelpButton` `recipe`.

- [x] **Step 1: Write the failing tests:** `create_and_edit_recipe` (the Task 10 vanilla recipe through the form, then edit mantequilla to 300 g → the list shows the new date); `incompatible_unit_flagged_before_posting` (500 g of huevo → `lines[2].unit` error, no request sent); `inexact_unit_flagged_before_posting`; `viewer_sees_recipes_read_only`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): recipes screen`.
- As built: the list and the form take turns on the screen (the form in the list's place, its actions in a sticky footer), so both fit at 1280 × 720; the orders tab of Task 17 goes in `ProductionScreen`, beside the recipes. `to_request` also gives `lines[i].product` (missing, inactive, repeated, or the product itself), `notes` and `lines`. A new recipe for a product that already has one is refused on the form (`create_recipe` asks the server first), because the `PUT` would replace it silently. A viewer opens a recipe with every field disabled. `tests/ui/production.rs` already exists, with one test for this part.

---

### Task 17: Producción screen II: production orders (D6, D7, D9)

**Files:**
- Modify: `crates/desktop/src/controller/production.rs`, `crates/desktop/ui/screens/production.slint`, the es `.po`
- Create: `crates/desktop/tests/ui/production.rs` (+ `mod production;` in `tests/ui.rs`)
- Test: `crates/desktop/tests/controllers/production.rs`

**Interfaces:**
- Consumes: Task 16 (amounts are in the base currency, so no exchange rate); `Screen::Adjustments` navigation.
- Produces:
  - `pub struct ProductionForm { pub date: String, pub product_id: Option<Uuid>, pub quantity: String, pub memo: String, pub inputs: Vec<ProductionInputForm> }`, `pub struct ProductionInputForm { pub product_id: Option<Uuid>, pub quantity: String, pub unit: String, pub planned: Option<Quantity> /* scaled recipe, in `unit` */ }`.
  - `ProductionForm::from_recipe(recipe: &RecipeDto, quantity: &str, date: &str) -> Result<ProductionForm, FormErrors>` (each line scaled with `scale_quantity` from `stock_quantity`, in the input's own unit, then shown in the recipe line's unit when that converts exactly and in the input's own unit otherwise, so the form always posts what the API would compute; `planned` set); re-scaling when the quantity changes keeps inputs the user edited.
  - `ProductionForm::variance(&self) -> Vec<Option<String>>` ("+0.1 kg" when actual differs from planned, `None` otherwise).
  - `ProductionForm::to_request(&self) -> Result<ProductionRequest, FormErrors>` (always sends `inputs`, D6-A).
  - `post_production(client, &ProductionForm) -> Result<PostedProduction, PostError>`, `pub struct PostedProduction { pub operation_id: Uuid, pub total_cost: i64, pub unit_cost: Option<i64> /* total × 1000 / quantity, half away from zero, display only */ }`; a `409` with `details.line` lands on `inputs[line].quantity`.
  - Latest 20 orders (`operations(kind=production)`) with product, quantity, total and unit cost. Buttons: "Registrar merma" opens `Screen::Adjustments` with kind shrinkage (D9-A). `HelpButton`s `production_order` and `production_waste`.

- [x] **Step 1: Write the failing tests:** controllers `order_prefills_from_recipe` (10 pasteles → harina 2.5 kg, huevo 30, mantequilla 1 250 g, planned set); `edited_input_shows_variance` (harina 2.6 → "+0.1 kg"); `posted_order_shows_unit_cost` (49 700 → unit 4 970); `short_flour_lands_on_its_line`; `merma_button_opens_shrinkage`; UI `ui/production.rs::produce_cakes_from_the_recipe` (at 1280 × 720: pick the cake, type 10, the inputs fill, post from the sticky footer, the order appears in the list with `$49.70` per unit).
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass; note the UI target's time in the PR.
- [x] **Step 5:** Commit `feat(desktop): production orders screen`.
- As built (Tasks 17 and 18): the orders are in their own module, `controller/production_orders.rs`, with their own data, `generation`, Slint global (`Orders`) and file (`ui/screens/production_orders.slint`); the products and recipes stay in `controller/production.rs`, the only copy, so a recipe just saved reaches the order form at once. The screen has two tabs, "Órdenes" (opens first) and "Recetas". Inputs show in the recipe line's unit when that is exact: 10 cakes are 2,500 g of flour, 30 eggs and 1.25 kg of butter, and 2,600 g of flour shows "+100 g". `ProductionInputForm` also has `planned_unit` (the unit of `planned`, which may not convert to one the user picks later), `chosen_unit` (the unit the user picked, in which the plan is filled in when that is exact) and `edited` (the line no longer follows the recipe): `ProductionForm::from_detail` of Task 18 must set `edited`, and `put_order` puts a form on screen. `check_products` finds what needs the catalog (inactive, inexact unit, whole pieces) before posting. `GET /operations` carries no lines, so the list asks for the details of each order it does not know yet, 4 at a time, after the form is usable: 1 + up to 20 requests on the first open, 1 on the next ones. When the server does not answer a post, the form stays, a message says the order may be recorded and the list reloads. `merma_button_opens_shrinkage` is part of the UI test, because it needs the window; `tests/ui/production.rs` already existed.

---

### Task 18: Operations: production in the list, detail, cancel and "Corregir" (D8)

**Files:**
- Modify: `crates/desktop/src/controller/operations.rs` (`CorrectionDraft::Production(ProductionForm)`, `CorrectionForm::Production`), `crates/desktop/src/controller/production.rs` (take a staged correction), `crates/desktop/ui/screens/operations.slint`, `crates/desktop/ui/messages.slint` (kind `production`, error `layer_consumed` text mentions production), the es `.po`
- Test: `crates/desktop/tests/controllers/operations.rs`

**Interfaces:**
- Consumes: Tasks 5, 12, 17.
- Produces: the operations list labels `production` ("Producción"/"Production"); the detail shows the output line and the input lines with their roles, quantities and costs; "Corregir" on a production cancels it and stages `CorrectionDraft::Production(ProductionForm::from_detail(&OperationDetailDto, products))` (inputs as recorded, in each product's unit); `layer_consumed` on a production explains that the cakes were already sold or written off and points to an inventory adjustment (`HelpTopic::CancelAndCorrect`).

- [x] **Step 1: Write the failing tests:** `production_detail_lists_inputs_and_output`; `correct_production_prefills_the_form` (cancel + the form holds 10 pasteles and the five inputs); `cancel_after_sale_explains_layer_consumed`.
- [x] **Step 2:** fail. **Step 3:** implement. **Step 4:** pass.
- [x] **Step 5:** Commit `feat(desktop): production in operations with cancel and correct`.
- As built: the list label, the kind filter and the menu entry already existed (Tasks 8 and 17). `ProductionForm::from_detail` returns `Option` (`None` for another kind) and `LoadedOperation` carries the products of the operation's lines, for their units. The refusal of a consumed order has its own code, `cancel_production_consumed`, so `cancel` now takes the operation's kind. The corrected order goes on the form once the screen has loaded the products (`place_corrected_order`), with inactive products marked on their lines. If another order is being typed, that one stays, a notice says the corrected order is waiting, and it opens when the first is recorded or cleared; a corrected sale, by contrast, still replaces what is typed on its form. While a corrected order is on the form, its inputs do not follow a new quantity, another product or a changed recipe. The tests of the form on screen are unit tests in `controller/production_orders.rs`, because the suites in `tests/controllers/` never build a `Controller`.

---

## Part G — Scenario and docs

### Task 19: Pastry scenario, timings, docs and roadmap

**Files:**
- Create: `crates/api/tests/scenario_pastry.rs`
- Modify: `README.md`, `README.es.md`, `docs/ROADMAP.md`

**Interfaces:**
- Consumes: everything above.

- [x] **Step 1: Write the scenario test** (`engines()`, no comments, fixed clock 2027-02-15, base MXN, VAT exempt):
  1. Products harina (raw, kg), azúcar (raw, kg), huevo (raw, pza), mantequilla (raw, g), leche (raw, L), pastel de vainilla (finished, pza, revenue category "Pasteles").
  2. Purchases on 2027-01-04 as in Task 11 → inventory value 202 600.
  3. The Task 10 recipe.
  4. 2027-01-05: order of 10 from the recipe → cost 49 700. 2027-01-06: order of 4 with harina 1.1 kg → cost 20 060.
  5. 2027-01-10: cash sale of 12 pasteles @ 15 000 → revenue 180 000, cost of sales 59 730 (49 700 + 10 030).
  6. 2027-01-11: shrinkage of 1 pastel (5 015) and 0.5 L leche (1 400) → Mermas 6 415.
  7. Income statement for January: revenue 180 000; cost of sales 66 145 with the Mermas line 6 415; gross profit 113 855. The Sankey JSON has a `shrinkage` node of 6 415.
  8. Inventory report at 2027-01-31: total 136 455; finished goods 5 015 (1 pza); harina 21.4 kg.
  9. Cancel the 2027-01-06 order → `409 layer_consumed`. An order of 100 → `409 insufficient_stock`, `details.line == 0`.
  10. Close January; the January reports are byte-identical after a February order and its cancellation.
- [x] **Step 2:** `cargo test --workspace` (PG URL set) → pass.
- [x] **Step 3:** Docker CI `docker compose -f docker-compose.ci.yml run --rm ci` → exit 0. Note in the PR the warm run time (under 15 minutes, target 10), the time this phase added, and the GitHub `lint` / `test-linux` / `Desktop OS` times.
- [x] **Step 4:** READMEs (es/en): recipes, production orders, units (kg/g, L/mL, pza; keep pinch-sized ingredients in g or mL), mermas normal vs abnormal (the NIF C-4 rule in one paragraph), cancelling production. ROADMAP: Phase 5 ✅ when merged, the Phase 6 carry-overs of D11 listed in "Decisiones pendientes del dueño" or the Phase 6 row.
- [x] **Step 5:** Commit `test(api): pastry scenario and phase 5 docs`.

- As built: the software gave every number above on the first run, on both engines. Extra checks: the ledger's Inventory balance equals the report's 136 455; the month is unchanged after the February order and again after its cancellation (the nine JSON reports, compared as text; the PDFs are not compared); the cake's stock ends at 1 pza worth 5 015. Docker CI: exit 0 twice, 1486 passed, 0 failed, 1 ignored (keyring); 374 s the first time and 339 s warm, 178 s of it running tests. Phase 4 ended at 191 s warm with 156 s running tests, but that run recompiled only the desktop, so the comparable figure is the test time: the phase added about 22 s. GitHub on the merge of PR #129: `lint` 143 s, `test-linux` 588 s, `Desktop OS` Windows 347 s and macOS 221 s; `test-linux` took 390 to 596 s in the last runs, depending on the runner. The phase stays 🔄 in the roadmap until the final review.

---

## Phase 5 done when

- Tasks 1–19 are merged to `develop` with green CI (`lint`, `test-linux`; `Desktop OS` non-blocking) or the local Docker CI as the documented fallback.
- The owner's answers to D1–D11 are recorded in spec §18, and the §7.6 unit mark points to them.
- A finished good has a recipe in convenient units that converts exactly into each input's stock unit, or is refused with the line named.
- A production order consumes its inputs FIFO on its own date, creates one layer worth exactly what it consumed (no rounding remainder anywhere), posts nothing to the income statement, and is refused without stock, in a closed period, without cost, or with serial-tracked products.
- A production can be cancelled while its output is untouched and corrected from Operations; otherwise `layer_consumed` with an explanation.
- Waste of raw materials and finished goods goes to the Mermas line through the shrinkage adjustment, reachable from the Producción screen; normal waste stays in the cost of the order.
- The inventory report shows units, kinds and subtotals in JSON, PDF and the app.
- The Phase 4 carry-overs of D11 are closed: line details, `before_source_date`, `/health` capabilities, open-item dates, Sankey label width, the restart helper, parked corrected forms, the CI path filter and M14.
- Every new screen and concept is in Spanish and English with its help; the pastry scenario passes on both engines; the whole test run stays under 15 minutes.

## Final review fixes (as built)

The final review found one Important defect, fixed on its own in PR #131. The minor ones and the deferred items were fixed together:

- W1: `kgs`, `grs`, `lts`, `mls` and `pzas` are aliases (extends agent decision 9).
- W2: an inventory report with a product added after the products were read reads them again once its snapshot is closed, in the JSON, the PDFs and the comparison of the move to PostgreSQL.
- W3: a test adds up `by_kind` over three kinds.
- W4: tests for `details.line` on repeated serial numbers and on customer returns.
- W5: the SQLite to PostgreSQL move is tested with one active and one cancelled production order.
- W6: the 409 texts of sales, adjustments and production orders name goods that a later cancellation brings back; the `Reserved::free` comment gives the discount case; a test takes two lines of one product while stock is reserved.
- W7: the app no longer looks for the line of an error in the API's English message; `details.line` is the only source.
- W8: an order whose inputs cost nothing gets its own text in the app, recognised by the shared constant `NO_COST_MESSAGE`; the API contract is unchanged. The text only advises what works, pinned by API tests: cancel the unused adjustment and record it again with its cost. An opening can be redone only while no other operation is active.
- W9: refusals by date show the product or serial number, the date and what to do, with the "Cancel and correct" help. `gridflow_api::error::MissingAtDate` reads them back from the message, next to the texts it reads.
- W10: the wait while the server restarts or the mode changes no longer mentions a local server.
- W11: `with_backend` work that panics or is dropped clears `restarting`, so the window can close, and the app says that the server was lost.
- W12: a test completes a switch to a server through `with_backend`.
- W13: an ingredient picked on an order that scales below 0.001 says why its quantity is empty.
- W14: fixed column widths on the lines of the order and recipe forms.
- W15: the purchase discount form says that a discount on goods already used lowers the cost of sales of its own month.
- W16: long doc comments rewrapped; `hold_close` and `app.slint` mention the mode change.
- W17: the order form's unit tests use `MemoryStore`, never the system keychain.
- W18: `desktop-os.yml` states the naming limit of `--skip ui::`.
- W19: `desktop-os.yml` prints the macOS crash reports of the desktop test binaries when "Run tests" fails.
