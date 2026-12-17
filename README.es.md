# GridFlow

GridFlow es una herramienta de contabilidad empresarial de código abierto que cubre ventas, compras, gastos, inventario, producción y activos fijos, con reportes de estilo corporativo. Está en construcción y todavía no está lista para usarse. Ejecuta las pruebas con `cargo test --workspace`.

Read in English: [README.md](README.md)

## Ejecutar la API en local

```sh
cargo run -p gridflow-api
```

Después abre <http://127.0.0.1:8080/docs> para ver la documentación interactiva de la API. Por defecto la API guarda sus datos en `gridflow.db` (SQLite) dentro del directorio actual; define `GRIDFLOW_DATABASE_URL` con una URL `postgres://` para usar PostgreSQL y `GRIDFLOW_BIND` para cambiar la dirección.

## CI local (Docker)

```sh
docker compose -f docker-compose.ci.yml run --rm ci
```

Esto ejecuta las comprobaciones de Linux de GitHub Actions contra un contenedor PostgreSQL 17 desechable, y solo necesita Docker: formato, clippy y toda la suite de pruebas (`scripts/ci.sh`, el job `test-linux`), más la verificación de que los datos de consultas `.sqlx/` versionados estén al día (`scripts/sqlx-check.sh`, parte del job `lint`). No cubre las pruebas de Windows ni macOS (`test-desktop-os`). Úsalo cuando GitHub Actions no esté disponible. Al terminar, `docker compose -f docker-compose.ci.yml down` detiene la base de datos; agrega `-v` para borrar también los volúmenes de caché (compilación, dependencias, sqlx-cli y la toolchain de Rust, que se vuelve a instalar en la siguiente ejecución, así que también es la forma de obtener un Rust stable más nuevo).

Licenciado bajo [MIT](LICENSE-MIT) o [Apache-2.0](LICENSE-APACHE), a tu elección.
