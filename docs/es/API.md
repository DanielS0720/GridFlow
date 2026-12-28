# La API de GridFlow

Read in English: [../API.md](../API.md)

`gridflow-api` es el servidor de GridFlow: una API REST sobre SQLite o PostgreSQL. La app de escritorio en modo local ya la trae dentro, así que esta página es para quien administra un servidor, escribe un programa que habla con él o trabaja en GridFlow. Para ponerla en internet, con HTTPS, sigue la [guía del servidor](DESPLIEGUE.md).

- [Ejecutar la API en local](#ejecutar-la-api-en-local)
- [Qué puede hacer la API](#qué-puede-hacer-la-api)
- [Reportes](#reportes)
- [Respaldos](#respaldos)
- [Pasar de local a un servidor](#pasar-de-local-a-un-servidor)
- [Olvidé la contraseña del dueño](#olvidé-la-contraseña-del-dueño)
- [Sugerencia de tipo de cambio (Banxico)](#sugerencia-de-tipo-de-cambio-banxico)

## Ejecutar la API en local

```sh
cargo run -p gridflow-api
```

Después abre <http://127.0.0.1:8080/docs> para ver la documentación interactiva de la API (Swagger UI, incluida en el programa, así que funciona sin internet). Por defecto la API guarda sus datos en `gridflow.db` (SQLite) dentro del directorio actual; define `GRIDFLOW_DATABASE_URL` con una URL `postgres://` para usar PostgreSQL y `GRIDFLOW_BIND` para cambiar la dirección.

**Código de configuración.** Mientras la base de datos no tenga un negocio, el servidor escribe en su registro (aquí, la terminal) un código (`XXXX-XXXX-XXXX`) cada vez que arranca. Quien crea el negocio debe escribirlo: la app lo pide y `POST /api/v1/setup` lo recibe como `setup_code`. Así, un extraño que encuentre el servidor antes que tú no puede quedarse como dueño. Cada arranque genera un código nuevo. Lo mejor es dejar `GRIDFLOW_SETUP_CODE` vacío, para que el servidor genere el código. Si lo defines tú, usa uno al azar (por ejemplo, lo que escribe `openssl rand -hex 16`), de 12 a 64 dígitos y letras (sin la U), al menos 5 de ellos distintos; con uno más débil, un servidor sin negocio no arranca. El código se registra como advertencia, así que un `RUST_LOG` que oculte las advertencias (como `error`) también lo oculta: en ese caso, la salida es definir la variable. Los códigos equivocados cuentan en el límite de intentos fallidos por dirección, más abajo. El modo local de la app nunca pide código, y tampoco un servidor cuya base de datos ya tiene un negocio.

`gridflow-api healthcheck` dice si el servidor de esta máquina funciona (código de salida 0 o 1), para el `HEALTHCHECK` de Docker y similares. Ctrl-C o SIGTERM (`docker stop`, systemd) detiene el servidor de forma limpia: las peticiones en curso tienen 6 segundos para terminar, y todo el apagado tarda 8 como máximo.

Tras 5 inicios de sesión fallidos en 15 minutos del mismo usuario desde la misma dirección (20 desde una dirección, 50 de un usuario), el servidor responde `429` durante 15 minutos; reiniciarlo borra la cuenta. Detrás de un proxy inverso, define `GRIDFLOW_TRUSTED_PROXIES` con la dirección del proxy (por ejemplo `172.28.0.2`; varias se separan con comas). También acepta un rango, pero entonces el servidor le cree a cualquier máquina de ese rango. Sin eso, todos los clientes parecen venir del proxy y comparten su límite. Pon solo proxies tuyos: el servidor cree el `X-Forwarded-For` que envían.

## Qué puede hacer la API

Con la API REST bajo `/api/v1`, un negocio puede llevar sus libros de compra-venta y registrar lo que produce. Cada operación registra un asiento contable balanceado en una sola transacción, en SQLite y PostgreSQL, y después nunca se edita ni se borra: un error se corrige con una cancelación más una operación nueva. El dinero es un entero en unidades menores (`150000` es 1,500.00), las cantidades son cadenas decimales con hasta 3 decimales (`"12.5"`) y cada endpoint está documentado, con ejemplos, en `/docs`. Para leer basta con haber iniciado sesión; para registrar hace falta ser dueño o auxiliar contable (rol `bookkeeper`); la configuración, el cierre de periodo y el cambio de contraseñas requieren ser dueño.

| Grupo | Endpoints |
|---|---|
| Negocio y usuarios | `POST /setup`, `/auth/login`, `/auth/logout`, `/auth/me`, `/auth/sessions`, `/users`, `PUT /users/{id}/password`, `/settings`; `GET /sessions` y `DELETE /sessions/{id}` (las de todos los usuarios; solo dueños) |
| Catálogos | `/categories`, `/contacts`, `/money-accounts` (con saldos), `/products` (con existencias; `/products/{id}/serials` para las unidades con número de serie) |
| Compra y venta | `POST /purchases`, `/sales`, `/expenses`, `/customer-returns`, `/supplier-returns`, `/sale-discounts`, `/purchase-discounts`, `/inventory-adjustments` |
| Producción | `GET /recipes`; `GET`, `PUT` y `DELETE /products/{id}/recipe`; `POST /production-orders` (ver [Producción](../../README.es.md#producción)) |
| Contado y crédito | `POST /collections`, `/payments` (parciales, varios documentos a la vez, con la diferencia cambiaria), `/transfers`, `/owner-contributions`, `/owner-withdrawals`; `GET /open-items` (cuentas por cobrar y por pagar) |
| Activos fijos | `GET` y `POST /fixed-assets`, `POST /fixed-assets/{id}/disposal` |
| Libros y periodos | `POST /opening` (saldos de apertura), `POST /opening/cost-corrections` (el costo correcto de lo que queda de ellos; solo dueños), `GET /operations` (por páginas con `limit` y `cursor`), `GET /operations/{id}` (líneas, cobros y pagos, movimientos de dinero y asiento, y lo que queda de la mercancía de la apertura activa), `POST /operations/{id}/cancel`, `POST /periods/close` (registra la depreciación mensual y después rechaza todo lo fechado en los meses cerrados) |
| Tipo de cambio | `GET /exchange-rates/suggested` (FIX de Banxico para USD; requiere un token, ver [Sugerencia de tipo de cambio](#sugerencia-de-tipo-de-cambio-banxico)) |
| Servidor | `GET /health` (su versión, su esquema y si ya hay un negocio), `GET /backup` (ver [Respaldos](#respaldos)) |
| Reportes | `GET /reports/...` en JSON, PDF, Sankey en SVG y PNG, y el paquete completo en un solo PDF (ver [Reportes](#reportes)); `/business-profile` y `/business-profile/logo` para los datos del negocio, los colores de marca y el logo que imprimen |

**Enviar dos veces lo mismo.** Cada `POST` que registra una operación, incluidas las cancelaciones, acepta un encabezado opcional `Idempotency-Key` con un UUID que genera el cliente. Si no llega la respuesta, envía otra vez la misma petición con la misma clave: el servidor responde con la operación que ya registró, y `Idempotency-Replayed: true`, y nunca registra una segunda. La misma clave con otros datos, o de otro usuario, recibe `409 idempotency_key_reused`. Una petición rechazada no registra nada, así que su clave se puede volver a usar. La app siempre envía el encabezado.

El inventario se valúa PEPS, o por unidad identificada en los productos con número de serie. Un descuento de compra baja, desde su fecha, el costo de la mercancía que sigue completa en existencia; si no, baja el costo de ventas. La mercancía cuyo costo cambió un descuento no puede salir con una fecha anterior: la venta toma otra, o recibe `409 insufficient_stock_at_date`. Los documentos en moneda extranjera toman el `rate` que envías, y un cobro o pago a otro tipo de cambio registra la ganancia o pérdida cambiaria. El IVA queda pendiente hasta que se cobra o se paga. Si ningún dueño puede iniciar sesión, consulta [Olvidé la contraseña del dueño](#olvidé-la-contraseña-del-dueño).

La prueba del escenario de la ferretería (`crates/api/tests/scenario_hardware_store.rs`) recorre un mes de un negocio así por la API HTTP, en ambos motores, y comprueba que el libro coincida con las cuentas por cobrar, las cuentas por pagar, el inventario y los saldos de dinero. La prueba del escenario de un trimestre (`crates/api/tests/scenario_quarter_reports.rs`) recorre un trimestre, cierra enero, cancela en febrero una venta de enero, y comprueba que cada reporte coincida con el libro al centavo y que los reportes del mes cerrado no cambien. La prueba del escenario de la pastelería (`crates/api/tests/scenario_pastry.rs`) recorre un mes de producción, desde comprar la harina hasta vender y desechar pasteles, y comprueba cada costo al centavo.

## Reportes

Cualquier usuario con sesión iniciada puede leer los ocho reportes del diseño, en JSON y en PDF:

| Reporte | JSON | PDF |
|---|---|---|
| Estado de resultados, con KPIs, comparativos y el modelo del Sankey | `GET /reports/income-statement` | `/reports/income-statement/pdf` |
| Desglose de gastos por nivel y categoría | `GET /reports/expenses` | `/reports/expenses/pdf` |
| Ventas por categoría y producto | `GET /reports/sales` | `/reports/sales/pdf` |
| Existencias del inventario con su unidad y valor, subtotales por tipo de producto, mermas del periodo | `GET /reports/inventory` | `/reports/inventory/pdf` |
| IVA cobrado y pagado (flujo de efectivo), mes por mes | `GET /reports/vat` | `/reports/vat/pdf` |
| Cuentas por cobrar y por pagar, por antigüedad y vencimiento | `GET /reports/receivables`, `/reports/payables` | `/reports/receivables/pdf`, `/reports/payables/pdf` |
| Cuentas de dinero: saldos y movimientos | `GET /reports/money-accounts` | `/reports/money-accounts/pdf` |
| Activos fijos: costo, depreciación acumulada y valor en libros | `GET /reports/fixed-assets` | `/reports/fixed-assets/pdf` |

El diagrama Sankey del estado de resultados también se entrega como imagen: `GET /reports/income-statement/sankey.svg` y `/reports/income-statement/sankey.png` (`width`, `height`, y `scale` para el PNG). `GET /reports/package/pdf` junta todos los reportes en un solo PDF, después de una portada con el logo del negocio.

Todos los reportes aceptan la misma consulta: `period=month&year=2027&month=3`, `period=quarter&year=2027&quarter=1` (trimestres fiscales), `period=year&year=2027` (el año fiscal que empieza ese año) o `period=custom&from=…&to=…` (hasta cinco años); `compare=none|previous|last_year|both` (por defecto `both`) agrega el periodo anterior y el mismo periodo del año anterior; `lang=es|en` elige el idioma (por defecto, el `report_language` de la configuración). Los reportes a una fecha (inventario, por cobrar, por pagar, cuentas de dinero, activos fijos) aceptan también `as_of`; si no, leen los saldos al final del periodo, o a hoy cuando el periodo termina después. El año fiscal empieza en enero, salvo que `fiscal_year_start_month` en `/settings` diga otra cosa.

Los reportes se calculan desde el libro en cada petición y nunca se guardan en caché. Una operación cancelada en un mes posterior cuenta en su propia fecha y de vuelta en la fecha de la cancelación, así que el reporte de un mes cerrado nunca cambia. Los PDF se componen con Typst desde `templates/`, con los colores de marca del negocio; el verde siempre es utilidad y el rojo, costo o pérdida.

### Régimen fiscal e ISR estimado

`tax_regime` en `PATCH /settings` elige cómo estima el estado de resultados el impuesto sobre la renta (ISR):

| `regime` | Estimación |
|---|---|
| `none` (por defecto, "sin régimen", para quien no está inscrito ante el SAT) | Sin estimación; la utilidad neta resta el ISR registrado como gasto |
| `resico_pf` | RESICO de personas físicas: la tasa de la tabla mensual de cada mes sobre los ingresos efectivamente cobrados ese mes, sin IVA (requiere MXN como moneda base) |
| `actividad_empresarial` | `rate_bp` (obligatoria) sobre la utilidad de operación |
| `persona_moral_general` | `rate_bp` (30 % si se omite) sobre la utilidad de operación |
| `custom` | `rate_bp` y `basis` (`income` u `operating_profit`), ambas obligatorias |

**El ISR estimado es solo una estimación** para información del dueño: está claramente etiquetado, nunca se registra en el libro y no es un cálculo de impuestos para declarar. Con estimación, la utilidad neta del reporte resta el estimado, y el ISR registrado en el periodo se muestra aparte como dato informativo, con una nota que explica por qué la utilidad neta del reporte puede diferir de la del libro.

## Respaldos

**SQLite.** Un dueño puede descargar una copia completa de la base de datos cuando quiera: el botón **Configuración → Respaldo y sesiones → Hacer un respaldo…** de la app de escritorio pregunta dónde guardarla, y la API entrega el mismo archivo en `GET /api/v1/backup` (`?lang=es|en` elige el idioma del nombre del archivo, que por omisión es el idioma de los reportes). La copia se llama `gridflow-respaldo-AAAA-MM-DD.db` / `gridflow-backup-AAAA-MM-DD.db`, es una sola foto consistente aunque otros usuarios sigan registrando operaciones, y GridFlow la abre tal cual: para restaurarla, detén el servidor y apunta `GRIDFLOW_DATABASE_URL` al archivo (o cópialo sobre el anterior). Solo los dueños pueden descargarla (los demás reciben `403 forbidden`), porque contiene todos los registros, incluidos los nombres de usuario y los hashes de las contraseñas: guárdala en un lugar seguro. El servidor la escribe en una carpeta temporal privada, la envía y la borra en seguida; nunca se guarda en caché. Se hace un respaldo a la vez: un segundo espera hasta 10 segundos y luego recibe `503 server_busy`. Una descarga puede tardar lo que necesite mientras siga avanzando, a unos 5 KB por segundo o más. Si el cliente no recibe nada durante 5 minutos, el servidor la abandona y puede empezar el siguiente respaldo; cuando el cliente vuelve a leer, recibe menos que `Content-Length` y la conexión se cierra.

```sh
curl -fH "Authorization: Bearer $TOKEN" -o gridflow-respaldo.db http://127.0.0.1:8080/api/v1/backup
```

**PostgreSQL.** Un servidor que guarda sus datos en PostgreSQL responde `409 backup_not_supported`: respáldalo con las herramientas de PostgreSQL, por ejemplo `pg_dump -Fc -d "$GRIDFLOW_DATABASE_URL" -f gridflow.dump`, y restáuralo en una base vacía con `pg_restore -d <url> gridflow.dump`.

## Pasar de local a un servidor

Para poner GridFlow en un servidor con Docker y HTTPS, paso a paso y con esta mudanza incluida, lee la [guía del servidor](DESPLIEGUE.md).

Un negocio que empezó en un archivo SQLite (la app de escritorio, o la API con la `GRIDFLOW_DATABASE_URL` por defecto) puede pasarse a un servidor PostgreSQL. En la app, en modo local, un dueño usa **Configuración → Respaldo y sesiones → Mudar a servidor (PostgreSQL)**: escribe la dirección de una base PostgreSQL vacía y presiona **Mudar al servidor**; la app muestra cada paso y ejecuta el mismo código que el comando (la dirección no se guarda). O ejecuta un comando en la máquina que tiene el archivo:

```sh
GRIDFLOW_TARGET_DATABASE_URL=postgres://gridflow:secreto@db.ejemplo/gridflow \
  gridflow-api migrate-to-postgres --sqlite gridflow.db
```

(`cargo run -p gridflow-api -- migrate-to-postgres ...` desde el código fuente.) `--postgres <URL>` también indica el destino, pero la variable de entorno mantiene la contraseña fuera de la lista de procesos y del historial de la terminal. Lo que hace:

- El archivo SQLite solo se lee, nunca se modifica, así que sigue siendo el que vale si algo sale mal. Detén antes el servidor o cierra la app, para que no se registre nada en el archivo después de la copia. Debe estar en el esquema de esta versión: si el comando dice que está desactualizado, ábrelo una vez con esta versión de GridFlow (la app o `gridflow-api`), que lo actualiza después de respaldarlo, y vuelve a ejecutar el comando.
- El destino debe ser una base de datos nueva y vacía o una de GridFlow vacía; una base con cualquier dato se rechaza antes de escribir nada en ella. El comando crea ahí el esquema de GridFlow. Si otro programa mantiene bloqueada una de sus tablas más de 10 segundos, el comando se detiene y lo dice.
- Primero se escribe un respaldo del archivo SQLite junto a él: `gridflow.db.backup-before-postgres-<AAAAMMDDTHHMMSSZ>.db`.
- Todos los registros se copian en una sola transacción de PostgreSQL, sin ninguna conversión que pueda cambiar un valor (los montos siguen siendo enteros exactos). Un valor que no se puede guardar exactamente detiene la copia y no se guarda nada.
- Después la copia se vuelve a leer y se compara fila por fila, y se comparan entre las dos bases los nueve reportes JSON de cada ejercicio con asientos. El resumen muestra las filas copiadas por tabla.
- Las sesiones no se copian: cada usuario vuelve a iniciar sesión, con la misma contraseña.

Luego apunta la `GRIDFLOW_DATABASE_URL` del servidor a la base PostgreSQL. Ya tiene un negocio, así que el servidor no pide código de configuración. Las contraseñas de las URL nunca se muestran.

## Olvidé la contraseña del dueño

Si ningún dueño puede iniciar sesión, ejecuta esto en la máquina que guarda la base de datos, con la misma `GRIDFLOW_DATABASE_URL` que usa el servidor (el valor por defecto `sqlite://gridflow.db` es relativo al directorio actual):

```sh
cargo run -p gridflow-api -- reset-owner <usuario>
```

Con un binario instalado el comando es `gridflow-api reset-owner <usuario>`. Pide la contraseña nueva dos veces, sin mostrarla, y solo acepta el usuario de un dueño que exista. La contraseña sigue las reglas de la API (de 10 a 128 caracteres). El dueño vuelve a estar activo si estaba inactivo y se cierran todas sus sesiones. La contraseña nunca es un argumento del comando, porque otros usuarios de la máquina podrían leerla en la lista de procesos. En un script, envíala por la entrada estándar: `printf '%s\n' "$NUEVA_CONTRASENA" | gridflow-api reset-owner <usuario>` lee la primera línea de la entrada estándar en lugar de preguntarla.

El comando abre la base de datos de `GRIDFLOW_DATABASE_URL` como lo hace el servidor, así que primero aplica las migraciones pendientes (un archivo SQLite se copia a un respaldo antes), pero nunca crea una base de datos: un archivo SQLite que no existe se informa como `database not found at <url>` y no se crea, y una base de datos donde el negocio aún no está configurado también muestra su URL, así que revisa `GRIDFLOW_DATABASE_URL` antes de hacer la configuración inicial. Las contraseñas de la URL se ocultan en estos mensajes. Un dueño que todavía puede iniciar sesión no lo necesita: en la pantalla **Usuarios** de la app, o con `PUT /api/v1/users/{id}/password`, un dueño pone una contraseña nueva a cualquier usuario, dueños incluidos. Solo los dueños cambian contraseñas, incluida la suya; los demás roles se la piden a un dueño.

## Sugerencia de tipo de cambio (Banxico)

`GET /api/v1/exchange-rates/suggested?currency=USD&date=AAAA-MM-DD` sugiere el tipo de cambio del dólar para un día: el FIX que Banxico publicó para ese día, o el último publicado antes de él cuando el día es inhábil. Solo funciona si la moneda principal del negocio es MXN y solo para USD. La sugerencia es opcional: las operaciones siempre toman el `rate` que tú envías, así que puedes capturarlo a mano.

Para activarla necesitas un token gratuito de la API del SIE de Banxico:

1. Solicítalo en <https://www.banxico.org.mx/SieAPIRest/service/v1/token> (la página te pide escribir un código de seguridad y luego te entrega el token).
2. Defínelo en el entorno de la API: `GRIDFLOW_BANXICO_TOKEN=<tu token>`.
3. Opcionalmente define `GRIDFLOW_BANXICO_URL` para usar otro servidor (por defecto es `https://www.banxico.org.mx/SieAPIRest/service/v1`).

Sin token, el endpoint responde `409 fx_source_disabled`; si no se puede llegar a Banxico o este responde con un error, responde `502 fx_source_error`. El token nunca se escribe en los registros ni lo devuelve la API.
