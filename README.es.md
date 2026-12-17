# GridFlow

GridFlow es una herramienta de contabilidad empresarial de código abierto que cubre ventas, compras, gastos, inventario, producción y activos fijos, con reportes de estilo corporativo. Está en construcción y todavía no está lista para usarse. Ejecuta las pruebas con `cargo test --workspace`.

Read in English: [README.md](README.md)

## Ejecutar la API en local

```sh
cargo run -p gridflow-api
```

Después abre <http://127.0.0.1:8080/docs> para ver la documentación interactiva de la API. Por defecto la API guarda sus datos en `gridflow.db` (SQLite) dentro del directorio actual; define `GRIDFLOW_DATABASE_URL` con una URL `postgres://` para usar PostgreSQL y `GRIDFLOW_BIND` para cambiar la dirección.

## Olvidé la contraseña del dueño

Si ningún dueño puede iniciar sesión, ejecuta esto en la máquina que guarda la base de datos, con la misma `GRIDFLOW_DATABASE_URL` que usa el servidor (el valor por defecto `sqlite://gridflow.db` es relativo al directorio actual):

```sh
cargo run -p gridflow-api -- reset-owner <usuario>
```

Con un binario instalado el comando es `gridflow-api reset-owner <usuario>`. Pide la contraseña nueva dos veces, sin mostrarla, y solo acepta el usuario de un dueño que exista. La contraseña sigue las reglas de la API (de 10 a 128 caracteres). El dueño vuelve a estar activo si estaba inactivo y se cierran todas sus sesiones. La contraseña nunca es un argumento del comando, porque otros usuarios de la máquina podrían leerla en la lista de procesos. En un script, envíala por la entrada estándar: `printf '%s\n' "$NUEVA_CONTRASENA" | gridflow-api reset-owner <usuario>` lee la primera línea de la entrada estándar en lugar de preguntarla.

El comando abre la base de datos como lo hace el servidor, así que primero aplica las migraciones pendientes (un archivo SQLite se copia a un respaldo antes). Un dueño que todavía puede iniciar sesión no lo necesita: `PUT /api/v1/users/{id}/password` pone una contraseña nueva a cualquier usuario, dueños incluidos.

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

Esto ejecuta las comprobaciones de Linux de GitHub Actions contra un contenedor PostgreSQL 17 desechable, y solo necesita Docker: formato, clippy y toda la suite de pruebas (`scripts/ci.sh`, el job `test-linux`), más la verificación de que los datos de consultas `.sqlx/` versionados estén al día (`scripts/sqlx-check.sh`, parte del job `lint`). No cubre las pruebas de Windows ni macOS (`test-desktop-os`). Úsalo cuando GitHub Actions no esté disponible. Al terminar, `docker compose -f docker-compose.ci.yml down` detiene la base de datos; agrega `-v` para borrar también los volúmenes de caché (compilación, dependencias, sqlx-cli y la toolchain de Rust, que se vuelve a instalar en la siguiente ejecución, así que también es la forma de obtener un Rust stable más nuevo).

Licenciado bajo [MIT](LICENSE-MIT) o [Apache-2.0](LICENSE-APACHE), a tu elección.
