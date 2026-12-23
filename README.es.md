# GridFlow

GridFlow es una herramienta de contabilidad empresarial de código abierto que cubre ventas, compras, gastos, inventario, producción y activos fijos, con reportes de estilo corporativo. Está en construcción: la app de escritorio y la API REST ya cubren la compra-venta, cobros y pagos, inventario, producción, activos fijos y los reportes (ver abajo); faltan los instaladores. Ejecuta las pruebas con `cargo test --workspace`.

Read in English: [README.md](README.md)

## App de escritorio

```sh
cargo run -p gridflow-desktop --release
```

La app está en español y en inglés (en el primer arranque usa el idioma del sistema; se cambia cuando quieras desde el encabezado) y necesita una ventana de al menos 1280 × 720. En el primer arranque pregunta dónde están los libros:

- **En esta computadora (modo local).** La app arranca su propia copia de la API dentro del mismo programa, escuchando solo en `127.0.0.1`, sobre un archivo SQLite; no hay que instalar ni dejar corriendo nada más. Configuras el negocio (nombre, moneda principal como MXN, idioma de las categorías iniciales) y su primer dueño, y desde ahí todo (ventas, compras, gastos, cobros y pagos, ajustes de inventario, recetas y producción, activos fijos, el tablero con su diagrama de Sankey, los reportes y sus PDF) se hace desde la app, sin terminal. "Buscar…" abre otro archivo de base de datos.
- **En un servidor (modo remoto).** Escribe la dirección de un `gridflow-api` en marcha. Debe usar `https://`, salvo que sea `localhost`, `127.0.0.1` o `::1`. Si el servidor no responde, o tiene una versión de GridFlow que no puede trabajar con esta app, se muestra un mensaje que lo dice y no se cambia nada. Un servidor nuevo pide su [código de configuración](#ejecutar-la-api-en-local) antes de crear el negocio.

**Dónde se guardan los archivos.** La base local (`gridflow.db`) y las preferencias (`prefs.json`) viven en las carpetas estándar del sistema: `%LOCALAPPDATA%\GridFlow\data\` y `%LOCALAPPDATA%\GridFlow\config\` en Windows, `~/.local/share/gridflow/` y `~/.config/gridflow/` en Linux, y `~/Library/Application Support/GridFlow/` en macOS. Define `GRIDFLOW_DATA_DIR` para guardar ambas en una carpeta que elijas (una memoria USB, por ejemplo). La ventana **Acerca de** muestra las carpetas exactas. Solo una copia de la app puede usar una carpeta de datos a la vez.

**Sesiones.** La app guarda tu sesión en el almacén seguro del sistema (Administrador de credenciales de Windows, Llavero de macOS o Secret Service de Linux), así que sigues dentro entre arranques hasta que cierres sesión o la sesión venza. En una computadora sin almacén seguro (por ejemplo, un Linux mínimo sin Secret Service) la sesión **no se guarda**: inicias sesión cada vez que abres la app, y la app lo avisa una vez. Nunca se escribe en un archivo simple ni "cifrado" junto a la app.

**Usuarios, contraseñas y sesiones.** Solo un dueño cambia contraseñas, incluida la suya, en **Usuarios**; un capturista o un lector que necesite una contraseña nueva se la pide a un dueño. Todos los roles tienen en el encabezado el panel **Mi cuenta**, con sus propias sesiones (verlas y cerrarlas) y las preferencias de la app. Un dueño además ve y cierra las sesiones de todos los usuarios, y hace respaldos, en **Configuración → Respaldo y sesiones**. Si ningún dueño puede iniciar sesión, consulta [Olvidé la contraseña del dueño](#olvidé-la-contraseña-del-dueño).

**Cómo dibuja.** La app dibuja con el procesador (el renderer por software de Slint) por defecto, lo que mantiene baja su memoria: unos 46 MB en Windows y 60 MB en Linux en reposo con el tablero abierto. **Mi cuenta → Aceleración por GPU (tarjeta de video)** cambia a FemtoVG sobre OpenGL desde el siguiente arranque; usa más memoria y puede ayudar en pantallas muy grandes o si el desplazamiento se siente lento. Si OpenGL falla, la app vuelve sola al renderer por software. `GRIDFLOW_RENDERER=software` o `GRIDFLOW_RENDERER=femtovg` manda sobre la preferencia.

**Paquetes de Linux.** Para compilar la app en Debian o Ubuntu hacen falta `pkg-config` y `libfontconfig1-dev` (`scripts/linux-deps.sh` los instala). Al ejecutarse, la app carga las bibliotecas de pantalla (X11 o Wayland, xkbcommon, y OpenGL solo con la aceleración por GPU) que cualquier escritorio ya tiene, y un Secret Service (GNOME Keyring o KWallet) para recordar la sesión.

La app está **hecha con Slint** ("Made with Slint"): consulta la ventana **Acerca de** y [Licencias de terceros](#licencias-de-terceros).

## Producción

Para un negocio que hace lo que vende, como una pastelería. En la app de escritorio es la pantalla **Producción**, con dos pestañas: **Órdenes** y **Recetas**.

**Productos y unidades.** Los ingredientes son productos de tipo *materia prima* y lo que haces es un *producto terminado*. GridFlow convierte entre `kg` y `g` y entre `L` y `mL`; `pza` es una pieza. Cualquier otra unidad que escribas también funciona, pero solo consigo misma, y nunca se convierte peso en volumen. Se compra en la unidad del producto (25 kg a 18.00 el kg, no "un bulto") y la receta puede usar la otra (500 g). Las cantidades tienen 3 decimales y una conversión que no cabe exacta se rechaza, nunca se redondea: 2.5 g de levadura son 0.0025 kg, así que lleva en `g` o `mL` los ingredientes que se usan por pizcas. Los precios de compra son centavos enteros por unidad, así que lleva en `kg` o `L` un ingrediente barato a granel, como la harina.

**Recetas.** Un producto terminado puede tener una receta: sus ingredientes (materias primas, u otros productos terminados, como un betún que haces tú) y cuántas unidades rinden. Puedes cambiarla cuando quieras; las órdenes pasadas conservan lo que usaron.

**Órdenes de producción.** "Hice 10 pasteles el 5 de enero." La app llena los ingredientes con la receta, ajustada a lo que hiciste (esas cantidades se redondean a 3 decimales de la unidad en que se lleva cada ingrediente; lo que nunca se redondea es la conversión de unidades), y tú los corriges con lo que de verdad usaste. La orden saca los ingredientes del inventario a su costo PEPS y agrega los pasteles exactamente a la suma de esos costos: si los ingredientes costaron 497.00, los 10 pasteles valen 497.00. La utilidad no cambia hasta que los pasteles se venden o se desechan. Una orden se rechaza, sin registrar nada, si falta un ingrediente en esa fecha (el mensaje dice cuál), si su mes está cerrado o si sus ingredientes no tienen costo.

**Mermas.** La norma mexicana NIF C-4 separa dos tipos. La merma *normal*, lo poco que siempre se pierde (la harina que se cae, la masa que se queda en el tazón), es parte del costo de lo que hiciste: escribe en la orden lo que de verdad usaste y no hace falta nada más. La merma *anormal*, un accidente (una charola quemada, un pastel que se cae, leche que se echa a perder), es una pérdida del mes y no debe hacer que los pasteles buenos parezcan más caros: déjala fuera de la orden y regístrala con **Registrar merma** en la misma pantalla, un ajuste de inventario de tipo merma. Su costo aparece en la línea **Mermas** del estado de resultados y en el diagrama de Sankey.

**Cancelar y corregir.** Una orden se puede cancelar desde **Operaciones** mientras todo lo que produjo siga en el inventario: los ingredientes regresan al costo con el que salieron. **Corregir** la cancela y abre la orden ya llena para registrarla de nuevo. Cuando un pastel de esa orden ya se vendió, se desechó o se usó en otra orden, la cancelación se rechaza y el inventario se corrige con un ajuste. Si el mes de la orden está cerrado, la cancelación se registra en el periodo abierto y los reportes del mes cerrado no cambian.

**Qué no cubre.** El costo de un producto terminado son solo sus ingredientes: la mano de obra y los gastos indirectos (gas, luz, renta) no se le suman y se registran como gastos. No hay producción en proceso (la orden se registra cuando el producto ya está hecho), ni subproductos o varios productos en una misma orden, y los productos con número de serie no se pueden producir ni usar como ingrediente.

## Ejecutar la API en local

```sh
cargo run -p gridflow-api
```

Después abre <http://127.0.0.1:8080/docs> para ver la documentación interactiva de la API (Swagger UI, incluida en el programa, así que funciona sin internet). Por defecto la API guarda sus datos en `gridflow.db` (SQLite) dentro del directorio actual; define `GRIDFLOW_DATABASE_URL` con una URL `postgres://` para usar PostgreSQL y `GRIDFLOW_BIND` para cambiar la dirección.

**Código de configuración.** Mientras la base de datos no tenga un negocio, el servidor escribe en su registro (aquí, la terminal) un código (`XXXX-XXXX-XXXX`) cada vez que arranca. Quien crea el negocio debe escribirlo: la app lo pide y `POST /api/v1/setup` lo recibe como `setup_code`. Así, un extraño que encuentre el servidor antes que tú no puede quedarse como dueño. Cada arranque genera un código nuevo. Lo mejor es dejar `GRIDFLOW_SETUP_CODE` vacío, para que el servidor genere el código. Si lo defines tú, usa uno al azar (por ejemplo, lo que escribe `openssl rand -hex 16`), de 12 a 64 dígitos y letras (sin la U), al menos 5 de ellos distintos; con uno más débil, un servidor sin negocio no arranca. El código se registra como advertencia, así que un `RUST_LOG` que oculte las advertencias (como `error`) también lo oculta: en ese caso, la salida es definir la variable. Los códigos equivocados cuentan en el límite de intentos fallidos por dirección, más abajo. El modo local de la app nunca pide código, y tampoco un servidor cuya base de datos ya tiene un negocio.

`gridflow-api healthcheck` dice si el servidor de esta máquina funciona (código de salida 0 o 1), para el `HEALTHCHECK` de Docker y similares. Ctrl-C o SIGTERM (`docker stop`, systemd) detiene el servidor de forma limpia: las peticiones en curso tienen 6 segundos para terminar, y todo el apagado tarda 8 como máximo.

Tras 5 inicios de sesión fallidos en 15 minutos del mismo usuario desde la misma dirección (20 desde una dirección, 50 de un usuario), el servidor responde `429` durante 15 minutos; reiniciarlo borra la cuenta. Detrás de un proxy inverso, define `GRIDFLOW_TRUSTED_PROXIES` con la dirección del proxy (por ejemplo `172.28.0.2`; varias se separan con comas). También acepta un rango, pero entonces el servidor le cree a cualquier máquina de ese rango. Sin eso, todos los clientes parecen venir del proxy y comparten su límite. Pon solo proxies tuyos: el servidor cree el `X-Forwarded-For` que envían.

## Qué puede hacer la API hoy (Fase 5)

Con la API REST bajo `/api/v1`, un negocio puede llevar sus libros de compra-venta y registrar lo que produce. Cada operación registra un asiento contable balanceado en una sola transacción, en SQLite y PostgreSQL, y después nunca se edita ni se borra: un error se corrige con una cancelación más una operación nueva. El dinero es un entero en unidades menores (`150000` es 1,500.00), las cantidades son cadenas decimales con hasta 3 decimales (`"12.5"`) y cada endpoint está documentado, con ejemplos, en `/docs`. Para leer basta con haber iniciado sesión; para registrar hace falta ser dueño o auxiliar contable (rol `bookkeeper`); la configuración, el cierre de periodo y el cambio de contraseñas requieren ser dueño.

| Grupo | Endpoints |
|---|---|
| Negocio y usuarios | `POST /setup`, `/auth/login`, `/auth/logout`, `/auth/me`, `/auth/sessions`, `/users`, `PUT /users/{id}/password`, `/settings` |
| Catálogos | `/categories`, `/contacts`, `/money-accounts` (con saldos), `/products` (con existencias; `/products/{id}/serials` para las unidades con número de serie) |
| Compra y venta | `POST /purchases`, `/sales`, `/expenses`, `/customer-returns`, `/supplier-returns`, `/sale-discounts`, `/purchase-discounts`, `/inventory-adjustments` |
| Producción | `GET /recipes`; `GET`, `PUT` y `DELETE /products/{id}/recipe`; `POST /production-orders` (ver [Producción](#producción)) |
| Contado y crédito | `POST /collections`, `/payments` (parciales, varios documentos a la vez, con la diferencia cambiaria), `/transfers`, `/owner-contributions`, `/owner-withdrawals`; `GET /open-items` (cuentas por cobrar y por pagar) |
| Activos fijos | `GET` y `POST /fixed-assets`, `POST /fixed-assets/{id}/disposal` |
| Libros y periodos | `POST /opening` (saldos de apertura), `GET /operations` (por páginas con `limit` y `cursor`), `GET /operations/{id}` (líneas, cobros y pagos, movimientos de dinero y asiento), `POST /operations/{id}/cancel`, `POST /periods/close` (registra la depreciación mensual y después rechaza todo lo fechado en los meses cerrados) |
| Tipo de cambio | `GET /exchange-rates/suggested` (FIX de Banxico para USD; requiere un token, ver [Sugerencia de tipo de cambio](#sugerencia-de-tipo-de-cambio-banxico)) |
| Reportes | `GET /reports/...` en JSON, PDF, Sankey en SVG y PNG, y el paquete completo en un solo PDF (ver [Reportes](#reportes)); `/business-profile` y `/business-profile/logo` para los datos del negocio, los colores de marca y el logo que imprimen |

El inventario se valúa PEPS, o por unidad identificada en los productos con número de serie. Los documentos en moneda extranjera toman el `rate` que envías, y un cobro o pago a otro tipo de cambio registra la ganancia o pérdida cambiaria. El IVA queda pendiente hasta que se cobra o se paga. Si ningún dueño puede iniciar sesión, consulta [Olvidé la contraseña del dueño](#olvidé-la-contraseña-del-dueño).

La prueba del escenario de la ferretería (`crates/api/tests/scenario_hardware_store.rs`) recorre un mes de un negocio así por la API HTTP, en ambos motores, y comprueba que el libro coincida con las cuentas por cobrar, las cuentas por pagar, el inventario y los saldos de dinero. La prueba del escenario de un trimestre (`crates/api/tests/scenario_quarter_reports.rs`) recorre un trimestre, cierra enero, cancela en febrero una venta de enero, y comprueba que cada reporte coincida con el libro al centavo y que los reportes del mes cerrado no cambien. La prueba del escenario de la pastelería (`crates/api/tests/scenario_pastry.rs`) recorre un mes de producción, desde comprar la harina hasta vender y desechar pasteles, y comprueba cada costo al centavo.

Todavía no existen los instaladores (Fase 6). Aún no hay límite de intentos de inicio de sesión (está planeado antes del modo servidor), así que mantén la API en una red de confianza.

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

**SQLite.** Un dueño puede descargar una copia completa de la base de datos cuando quiera: el botón **Configuración → Respaldo y sesiones → Hacer un respaldo…** de la app de escritorio pregunta dónde guardarla, y la API entrega el mismo archivo en `GET /api/v1/backup` (`?lang=es|en` elige el idioma del nombre del archivo, que por omisión es el idioma de los reportes). La copia se llama `gridflow-respaldo-AAAA-MM-DD.db` / `gridflow-backup-AAAA-MM-DD.db`, es una sola foto consistente aunque otros usuarios sigan registrando operaciones, y GridFlow la abre tal cual: para restaurarla, detén el servidor y apunta `GRIDFLOW_DATABASE_URL` al archivo (o cópialo sobre el anterior). Solo los dueños pueden descargarla (los demás reciben `403 forbidden`), porque contiene todos los registros, incluidos los nombres de usuario y los hashes de las contraseñas: guárdala en un lugar seguro. El servidor la escribe en una carpeta temporal privada, la envía y la borra en seguida; nunca se guarda en caché. Se hace un respaldo a la vez: un segundo espera hasta 10 segundos y luego recibe `503 server_busy`.

```sh
curl -fH "Authorization: Bearer $TOKEN" -o gridflow-respaldo.db http://127.0.0.1:8080/api/v1/backup
```

**PostgreSQL.** Un servidor que guarda sus datos en PostgreSQL responde `409 backup_not_supported`: respáldalo con las herramientas de PostgreSQL, por ejemplo `pg_dump -Fc -d "$GRIDFLOW_DATABASE_URL" -f gridflow.dump`, y restáuralo en una base vacía con `pg_restore -d <url> gridflow.dump`.

## Pasar de local a un servidor

Para poner GridFlow en un servidor con Docker y HTTPS, paso a paso y con esta mudanza incluida, lee la [guía del servidor](docs/es/DESPLIEGUE.md).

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

## CI local (Docker)

```sh
docker compose -f docker-compose.ci.yml run --rm ci
```

Esto ejecuta las comprobaciones de Linux de GitHub Actions contra un contenedor PostgreSQL 17 desechable, y solo necesita Docker: formato, clippy y toda la suite de pruebas (`scripts/ci.sh`, que aquí ejecuta `all`; en GitHub el job `lint` ejecuta `scripts/ci.sh lint` y el job `test-linux`, `scripts/ci.sh test`), más la verificación de que los datos de consultas `.sqlx/` versionados estén al día (`scripts/sqlx-check.sh`, parte del job `lint`). No cubre las pruebas de Windows ni macOS (`test-desktop-os`). Úsalo cuando GitHub Actions no esté disponible. Fuera de este contenedor, las pruebas de PostgreSQL (`GRIDFLOW_TEST_PG_URL`) necesitan un usuario que pueda crear bases de datos y roles (`CREATEDB` y `CREATEROLE`; un superusuario como el usuario `gridflow` de Docker tiene ambos): `migrate.rs` entra a su destino con un rol desechable. Al terminar, `docker compose -f docker-compose.ci.yml down` detiene la base de datos; agrega `-v` para borrar también los volúmenes de caché (compilación, dependencias, sqlx-cli y la toolchain de Rust, que se vuelve a instalar en la siguiente ejecución, así que también es la forma de obtener un Rust stable más nuevo).

Licenciado bajo [MIT](LICENSE-MIT) o [Apache-2.0](LICENSE-APACHE), a tu elección.

## Licencias de terceros

Cada paquete, y la imagen del servidor en `/licenses`, trae la lista completa con el texto de cada licencia: `THIRD_PARTY_NOTICES.html`, que se abre en **Acerca de → Licencias de terceros**. La genera `scripts/notices.sh`. Las partes con condiciones propias:

- **Inter** (fuente de los reportes y del diagrama Sankey), versión 4.1, © The Inter Project Authors, <https://github.com/rsms/inter>. Con licencia [SIL Open Font License 1.1](assets/fonts/OFL.txt). Los archivos incluidos, su origen y sus sumas de verificación están en [assets/fonts/README.md](assets/fonts/README.md).
- **Swagger UI** (la documentación interactiva de la API en `/docs`, incluida dentro del programa para que funcione sin internet), versión 5.32.6, © 2020-2021 SmartBear Software Inc., <https://github.com/swagger-api/swagger-ui>. Con licencia [Apache License 2.0](LICENSE-APACHE). La empaquetan los crates `utoipa-swagger-ui` (MIT OR Apache-2.0).
- **Slint** (la biblioteca que dibuja la app de escritorio), versión 1.19.1, © SixtyFPS GmbH, <https://slint.dev>. Slint se ofrece bajo GPL-3.0, la Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0 o una licencia comercial; GridFlow la usa bajo la **licencia libre de regalías**, cuya condición es el reconocimiento: la ventana **Acerca de** de la app muestra el widget `AboutSlint` ("Made with Slint") de Slint. Esa licencia no cubre sistemas embebidos. El código propio de GridFlow sigue siendo MIT OR Apache-2.0.
