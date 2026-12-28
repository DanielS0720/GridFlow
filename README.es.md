# GridFlow

Read in English: [README.md](README.md)

GridFlow es un programa de contabilidad de código abierto para un negocio pequeño: ventas, compras, gastos, inventario, producción y activos fijos, con reportes de estilo corporativo en PDF y un diagrama de Sankey que muestra a dónde se fue el dinero. Funciona en una sola computadora, sin internet ni cuenta, o en un servidor tuyo que comparten varias personas. Está en español y en inglés.

![El tablero de GridFlow con las cifras del mes y su diagrama de Sankey, de una ferretería inventada](docs/images/dashboard-es.png)

*Los datos de la imagen son inventados.*

## Descargar

Desde la [versión más reciente](https://github.com/DanielS0720/GridFlow/releases/latest). En los nombres, `<versión>` es un número como `0.3.0`.

| Sistema | Archivo |
|---|---|
| Windows 10 u 11 (Intel o AMD, 64 bits) | `GridFlow-<versión>-win-x64.msi` |
| Mac con Apple Silicon (M1 o posterior), macOS 11 o posterior | `GridFlow-<versión>-macos-arm64.dmg` |
| Mac con procesador Intel, macOS 11 o posterior | `GridFlow-<versión>-macos-x64.dmg` |
| Ubuntu 22.04, Debian 12 o posteriores (Intel o AMD) | `gridflow_<versión>_amd64.deb` |
| Cualquier otro Linux reciente (Intel o AMD) | `GridFlow-<versión>-linux-x64.AppImage` |
| Arch Linux | la receta `gridflow-bin`; consulta la [guía](docs/es/INSTALAR.md#arch-linux) |

GridFlow no está firmado por Microsoft ni por Apple, así que Windows y macOS te avisan la primera vez. La [guía de instalación](docs/es/INSTALAR.md) muestra cómo seguir, cómo revisar el archivo que descargaste, cómo actualizar y dónde están tus datos.

## En un servidor

Con Docker en un servidor Linux y un dominio que apunte a él, esto arranca GridFlow con HTTPS y PostgreSQL. Cambia `gridflow.example.com` por tu dominio, y ejecútalo como `root`:

```sh
mkdir -p /opt/gridflow && cd /opt/gridflow
VERSION=0.3.0
URL=https://raw.githubusercontent.com/DanielS0720/GridFlow/v$VERSION/deploy
curl -fLO "$URL/docker-compose.yml"
curl -fLO "$URL/Caddyfile"
test -e .env || (umask 077 && PASSWORD=$(openssl rand -hex 24) &&
  printf '%s\n' GRIDFLOW_DOMAIN=gridflow.example.com "GRIDFLOW_VERSION=$VERSION" "POSTGRES_PASSWORD=$PASSWORD" > .env)
docker compose up -d --wait
docker compose logs api
```

La configuración y una contraseña al azar para la base de datos quedan en `.env`, que solo `root` puede leer. Si ejecutas esto otra vez, ese archivo se queda como está. El último comando muestra el código de configuración que la app pide al crear el negocio. La [guía del servidor](docs/es/DESPLIEGUE.md) explica cada paso, y también los respaldos, las actualizaciones y el servidor sin Docker.

## Guías

- [Instalar GridFlow](docs/es/INSTALAR.md): cada sistema, el primer arranque, actualizar, quitar.
- [GridFlow en un servidor](docs/es/DESPLIEGUE.md): instalar, respaldos, actualizaciones.
- [La API](docs/es/API.md): su configuración, qué puede hacer, los reportes, el régimen fiscal.
- [Publicar una versión](docs/RELEASING.md): para el dueño del proyecto, en inglés.
- [Cambios de cada versión](CHANGELOG.md), en inglés.

## La app de escritorio

En el primer arranque pregunta dónde están los libros. Necesita una ventana de al menos 1280 × 720.

- **En esta computadora (modo local).** La app arranca su propia copia de la API dentro del mismo programa, escuchando solo en `127.0.0.1`, sobre un archivo SQLite; no hay que instalar ni dejar corriendo nada más. Configuras el negocio (nombre, moneda principal como MXN, idioma de las categorías iniciales) y su primer dueño, y desde ahí todo (ventas, compras, gastos, cobros y pagos, ajustes de inventario, recetas y producción, activos fijos, el tablero con su diagrama de Sankey, los reportes y sus PDF) se hace desde la app, sin terminal. "Buscar…" abre otro archivo de base de datos.
- **En un servidor (modo remoto).** Escribe la dirección de un `gridflow-api` en marcha. Debe usar `https://`, salvo que sea `localhost`, `127.0.0.1` o `::1`. Si el servidor no responde, o tiene una versión de GridFlow que no puede trabajar con esta app, se muestra un mensaje que lo dice y no se cambia nada. Un servidor nuevo pide su [código de configuración](docs/es/API.md#ejecutar-la-api-en-local) antes de crear el negocio.

**Dónde se guardan los archivos.** En las carpetas estándar del sistema, que muestra la ventana **Acerca de**: consulta [Tus datos](docs/es/INSTALAR.md#tus-datos). Define `GRIDFLOW_DATA_DIR` para guardar todo en una carpeta que elijas (una memoria USB, por ejemplo). Solo una copia de la app puede usar una carpeta de datos a la vez.

**Sesiones.** La app guarda tu sesión en el almacén seguro del sistema (Administrador de credenciales de Windows, Llavero de macOS o Secret Service de Linux), así que sigues dentro entre arranques hasta que cierres sesión o la sesión venza. En una computadora sin almacén seguro (por ejemplo, un Linux mínimo sin Secret Service) la sesión **no se guarda**: inicias sesión cada vez que abres la app, y la app lo avisa una vez. Nunca se escribe en un archivo simple ni "cifrado" junto a la app.

**Usuarios, contraseñas y sesiones.** Solo un dueño cambia contraseñas, incluida la suya, en **Usuarios**; un capturista o un lector que necesite una contraseña nueva se la pide a un dueño. Todos los roles tienen en el encabezado el panel **Mi cuenta**, con sus propias sesiones (verlas y cerrarlas) y las preferencias de la app. Un dueño además ve y cierra las sesiones de todos los usuarios, y hace respaldos, en **Configuración → Respaldo y sesiones**. Si ningún dueño puede iniciar sesión, consulta [Olvidé la contraseña del dueño](#olvidé-la-contraseña-del-dueño).

**Cómo dibuja.** La app dibuja con el procesador (el renderer por software de Slint) por defecto, lo que mantiene baja su memoria: unos 46 MB en Windows y 60 MB en Linux en reposo con el tablero abierto. **Mi cuenta → Aceleración por GPU (tarjeta de video)** cambia a FemtoVG sobre OpenGL desde el siguiente arranque; usa más memoria y puede ayudar en pantallas muy grandes o si el desplazamiento se siente lento. Si OpenGL falla, la app vuelve sola al renderer por software. `GRIDFLOW_RENDERER=software` o `GRIDFLOW_RENDERER=femtovg` manda sobre la preferencia.

## Producción

Para un negocio que hace lo que vende, como una pastelería. En la app de escritorio es la pantalla **Producción**, con dos pestañas: **Órdenes** y **Recetas**.

**Productos y unidades.** Los ingredientes son productos de tipo *materia prima* y lo que haces es un *producto terminado*. GridFlow convierte entre `kg` y `g` y entre `L` y `mL`; `pza` es una pieza. Cualquier otra unidad que escribas también funciona, pero solo consigo misma, y nunca se convierte peso en volumen. Se compra en la unidad del producto (25 kg a 18.00 el kg, no "un bulto") y la receta puede usar la otra (500 g). Las cantidades tienen 3 decimales y una conversión que no cabe exacta se rechaza, nunca se redondea: 2.5 g de levadura son 0.0025 kg, así que lleva en `g` o `mL` los ingredientes que se usan por pizcas. Los precios de compra son centavos enteros por unidad, así que lleva en `kg` o `L` un ingrediente barato a granel, como la harina.

**Recetas.** Un producto terminado puede tener una receta: sus ingredientes (materias primas, u otros productos terminados, como un betún que haces tú) y cuántas unidades rinden. Puedes cambiarla cuando quieras; las órdenes pasadas conservan lo que usaron.

**Órdenes de producción.** "Hice 10 pasteles el 5 de enero." La app llena los ingredientes con la receta, ajustada a lo que hiciste (esas cantidades se redondean a 3 decimales de la unidad en que se lleva cada ingrediente; lo que nunca se redondea es la conversión de unidades), y tú los corriges con lo que de verdad usaste. La orden saca los ingredientes del inventario a su costo PEPS y agrega los pasteles exactamente a la suma de esos costos: si los ingredientes costaron 497.00, los 10 pasteles valen 497.00. La utilidad no cambia hasta que los pasteles se venden o se desechan. Una orden se rechaza, sin registrar nada, si falta un ingrediente en esa fecha (el mensaje dice cuál), si su mes está cerrado o si sus ingredientes no tienen costo.

**Mermas.** La norma mexicana NIF C-4 separa dos tipos. La merma *normal*, lo poco que siempre se pierde (la harina que se cae, la masa que se queda en el tazón), es parte del costo de lo que hiciste: escribe en la orden lo que de verdad usaste y no hace falta nada más. La merma *anormal*, un accidente (una charola quemada, un pastel que se cae, leche que se echa a perder), es una pérdida del mes y no debe hacer que los pasteles buenos parezcan más caros: déjala fuera de la orden y regístrala con **Registrar merma** en la misma pantalla, un ajuste de inventario de tipo merma. Su costo aparece en la línea **Mermas** del estado de resultados y en el diagrama de Sankey.

**Cancelar y corregir.** Una orden se puede cancelar desde **Operaciones** mientras todo lo que produjo siga en el inventario: los ingredientes regresan al costo con el que salieron. **Corregir** la cancela y abre la orden ya llena para registrarla de nuevo. Cuando un pastel de esa orden ya se vendió, se desechó o se usó en otra orden, la cancelación se rechaza y el inventario se corrige con un ajuste. Si el mes de la orden está cerrado, la cancelación se registra en el periodo abierto y los reportes del mes cerrado no cambian.

**Qué no cubre.** El costo de un producto terminado son solo sus ingredientes: la mano de obra y los gastos indirectos (gas, luz, renta) no se le suman y se registran como gastos. No hay producción en proceso (la orden se registra cuando el producto ya está hecho), ni subproductos o varios productos en una misma orden, y los productos con número de serie no se pueden producir ni usar como ingrediente.

## Respaldos

Un dueño lo hace desde la app, con **Configuración → Respaldo y sesiones → Hacer un respaldo…**, siempre que los datos estén en un archivo SQLite, como pasa siempre en modo local. Un servidor con PostgreSQL se respalda con `pg_dump`: consulta [Respaldar](docs/es/DESPLIEGUE.md#respaldar) en la guía del servidor, y [Respaldos](docs/es/API.md#respaldos) para los detalles de los dos.

## Pasar de local a un servidor

Un negocio que empezó en una computadora puede mudarse a un servidor con todos sus registros, desde **Configuración → Respaldo y sesiones → Mudar a servidor (PostgreSQL)**. La [guía del servidor](docs/es/DESPLIEGUE.md#mudar-un-negocio-local-al-servidor) va paso a paso, desde arrancar el servidor hasta conectar la app a él, y [esta sección](docs/es/API.md#pasar-de-local-a-un-servidor) dice qué se copia y qué se comprueba exactamente.

## Olvidé la contraseña del dueño

Un dueño que puede iniciar sesión le pone una contraseña nueva a cualquiera en **Usuarios**. Si ninguno puede, lo hace el programa del servidor, con el comando `gridflow-api reset-owner <usuario>`: consulta la [guía del servidor](docs/es/DESPLIEGUE.md#olvidé-la-contraseña-del-dueño), o la [guía de instalación](docs/es/INSTALAR.md#nadie-puede-iniciar-sesión) para la app en modo local.

## Compilar el código fuente

Necesita Rust, instalado con [rustup](https://rustup.rs). `cargo run -p gridflow-desktop --release` abre la app, `cargo run -p gridflow-api` arranca solo el servidor y `cargo test --workspace` ejecuta las pruebas. Una copia que compilas tú nunca busca actualizaciones.

En Debian o Ubuntu, la app también necesita `pkg-config` y `libfontconfig1-dev` (`scripts/linux-deps.sh` los instala). Al ejecutarse carga las bibliotecas de pantalla (X11 o Wayland, xkbcommon, y OpenGL solo con la aceleración por GPU) que cualquier escritorio ya tiene.

### CI local (Docker)

```sh
docker compose -f docker-compose.ci.yml run --rm ci
```

Esto ejecuta las comprobaciones de Linux de GitHub Actions contra un contenedor PostgreSQL 17 desechable, y solo necesita Docker: formato, clippy y toda la suite de pruebas (`scripts/ci.sh`, que aquí ejecuta `all`; en GitHub el job `lint` ejecuta `scripts/ci.sh lint` y el job `test-linux`, `scripts/ci.sh test`), más la verificación de que los datos de consultas `.sqlx/` versionados estén al día (`scripts/sqlx-check.sh`, parte del job `lint`). No cubre las pruebas de Windows ni macOS (`test-desktop-os`). Úsalo cuando GitHub Actions no esté disponible. Fuera de este contenedor, las pruebas de PostgreSQL (`GRIDFLOW_TEST_PG_URL`) necesitan un usuario que pueda crear bases de datos y roles (`CREATEDB` y `CREATEROLE`; un superusuario como el usuario `gridflow` de Docker tiene ambos): `migrate.rs` entra a su destino con un rol desechable. Al terminar, `docker compose -f docker-compose.ci.yml down` detiene la base de datos; agrega `-v` para borrar también los volúmenes de caché (compilación, dependencias, sqlx-cli y la toolchain de Rust, que se vuelve a instalar en la siguiente ejecución, así que también es la forma de obtener un Rust stable más nuevo).

## Licencia

GridFlow se ofrece bajo [MIT](LICENSE-MIT) o [Apache-2.0](LICENSE-APACHE), a tu elección. La app está **hecha con Slint** ("Made with Slint"): consulta la ventana **Acerca de** y la sección siguiente.

## Licencias de terceros

Cada paquete, y la imagen del servidor en `/licenses`, trae la lista completa con el texto de cada licencia: `THIRD_PARTY_NOTICES.html`, que se abre en **Acerca de → Licencias de terceros**. La genera `scripts/notices.sh`. Las partes con condiciones propias:

- **Inter** (fuente de los reportes y del diagrama Sankey), versión 4.1, © The Inter Project Authors, <https://github.com/rsms/inter>. Con licencia [SIL Open Font License 1.1](assets/fonts/OFL.txt). Los archivos incluidos, su origen y sus sumas de verificación están en [assets/fonts/README.md](assets/fonts/README.md).
- **Swagger UI** (la documentación interactiva de la API en `/docs`, incluida dentro del programa para que funcione sin internet), versión 5.32.6, © 2020-2021 SmartBear Software Inc., <https://github.com/swagger-api/swagger-ui>. Con licencia [Apache License 2.0](LICENSE-APACHE). La empaquetan los crates `utoipa-swagger-ui` (MIT OR Apache-2.0).
- **Slint** (la biblioteca que dibuja la app de escritorio), versión 1.19.1, © SixtyFPS GmbH, <https://slint.dev>. Slint se ofrece bajo GPL-3.0, la Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0 o una licencia comercial; GridFlow la usa bajo la **licencia libre de regalías**, cuya condición es el reconocimiento: la ventana **Acerca de** de la app muestra el widget `AboutSlint` ("Made with Slint") de Slint. Esa licencia no cubre sistemas embebidos. El código propio de GridFlow sigue siendo MIT OR Apache-2.0.
- **libfuse** (dentro del programa que abre la AppImage, el pequeño programa del principio del archivo; ningún otro paquete lo tiene), versión 3.15.0, <https://github.com/libfuse/libfuse>. Con licencia GNU LGPL 2.1; los avisos traen su texto y los enlaces a su código fuente, que además va adjunto en cada versión.
