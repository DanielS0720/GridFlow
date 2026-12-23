# GridFlow en un servidor

Read in English: [../DEPLOYMENT.md](../DEPLOYMENT.md)

Esta guía pone GridFlow en un servidor tuyo, para que varias computadoras trabajen con los mismos libros. Docker ejecuta tres programas: **Caddy**, que recibe las visitas y se encarga del HTTPS, la **API de GridFlow** y **PostgreSQL**, que guarda los datos. Si no quieres usar Docker, ve a [El programa sin Docker](#el-programa-sin-docker).

- [Instalar](#instalar)
- [Respaldar](#respaldar)
- [Actualizar](#actualizar)
- [Restaurar un respaldo](#restaurar-un-respaldo)
- [Mudar un negocio local al servidor](#mudar-un-negocio-local-al-servidor)
- [Olvidé la contraseña del dueño](#olvidé-la-contraseña-del-dueño)
- [Si algo falla](#si-algo-falla)
- [El programa sin Docker](#el-programa-sin-docker)

## Instalar

Necesitas:

- Un servidor Linux con una dirección IPv4 pública, como un VPS pequeño con 1 GB de memoria, Intel/AMD o ARM. Los comandos de abajo son para Debian y Ubuntu.
- Un dominio, o un subdominio como `gridflow.example.com`. Cambia ese nombre por el tuyo en todos los comandos.

Los comandos se ejecutan como `root`, en el servidor: entra por SSH y escribe primero `sudo -i`.

**1. Apunta el dominio al servidor.** Donde compraste el dominio, crea un registro DNS de tipo `A` con la dirección IPv4 del servidor. No crees un registro `AAAA`: esta instalación solo responde por IPv4. Puede tardar unos minutos; está listo cuando esto muestra la dirección de tu servidor:

```sh
getent ahostsv4 gridflow.example.com
```

**2. Abre los puertos 80 y 443** en el firewall de tu proveedor. Deja abierto el 80: se usa para obtener el certificado de HTTPS. Ningún otro puerto de GridFlow tiene que estar abierto.

**3. Instala Docker** (versión 25 o más nueva), si el servidor no lo tiene:

```sh
curl -fsSL https://get.docker.com | sh
```

**4. Descarga los tres archivos.** `VERSION` es la que quieres de la [lista de versiones](https://github.com/DanielS0720/GridFlow/releases), sin la `v`:

```sh
mkdir -p /opt/gridflow
cd /opt/gridflow
VERSION=0.3.0
URL=https://raw.githubusercontent.com/DanielS0720/GridFlow/v$VERSION/deploy
curl -fLO "$URL/docker-compose.yml"
curl -fLO "$URL/Caddyfile"
curl -fL -o .env "$URL/.env.example"
chmod 600 .env
```

Todos los comandos `docker compose` de esta guía se ejecutan en esa carpeta: cuando vuelvas otro día, empieza con `sudo -i` y `cd /opt/gridflow`.

**5. Escribe la configuración** en `.env`: tu dominio, la versión y una contraseña al azar para la base de datos. No necesitas recordar esa contraseña; se queda en el archivo.

```sh
sed -i "s/^GRIDFLOW_DOMAIN=.*/GRIDFLOW_DOMAIN=gridflow.example.com/" .env
sed -i "s/^GRIDFLOW_VERSION=.*/GRIDFLOW_VERSION=$VERSION/" .env
sed -i "s/^POSTGRES_PASSWORD=.*/POSTGRES_PASSWORD=$(openssl rand -hex 24)/" .env
```

`GRIDFLOW_BANXICO_TOKEN` es opcional: con un [token gratuito de Banxico](../../README.es.md#sugerencia-de-tipo-de-cambio-banxico), GridFlow sugiere el tipo de cambio del dólar.

**6. Arráncalo:**

```sh
docker compose up -d --wait
```

Termina cuando todo funciona. A partir de ahí también arranca solo cuando se reinicia el servidor. Compruébalo desde cualquier computadora; la respuesta trae `"status":"ok"`:

```sh
curl https://gridflow.example.com/api/v1/health
```

Si este servidor es para un negocio que ya llevas en la app, detente aquí y ve a [Mudar un negocio local al servidor](#mudar-un-negocio-local-al-servidor).

**7. Busca el código de configuración.** Mientras no haya un negocio, el servidor escribe un código en su registro cada vez que arranca, y solo quien lo tenga puede crear el negocio:

```sh
docker compose logs api
```

Es el `XXXX-XXXX-XXXX` que sigue a `setup code:`. Si hay varios, el bueno es el último.

**8. Conecta la app.** Abre GridFlow en tu computadora, elige **En un servidor**, escribe `https://gridflow.example.com` y presiona **Conectar**. Escribe el código de configuración, el nombre del negocio, y el usuario y la contraseña de su dueño. Ya estás dentro. Los demás usuarios se crean en **Usuarios**, y en cada otra computadora basta con elegir **En un servidor** e iniciar sesión.

## Respaldar

El botón **Hacer un respaldo…** de la app solo funciona cuando los datos están en un archivo SQLite. Aquí están en PostgreSQL, que hace él mismo el archivo de respaldo. GridFlow se puede seguir usando mientras tanto:

```sh
umask 077
docker compose exec -T postgres pg_dump -U gridflow -Fc gridflow > gridflow-$(date +%F-%H%M).dump
ls -lh *.dump
```

Revisa que el archivo no esté vacío y que se pueda leer: esto muestra la lista de lo que contiene.

```sh
docker compose exec -T postgres pg_restore --list < gridflow-2027-01-31-1830.dump
```

El archivo contiene todos los registros, con los nombres de usuario y los hashes de las contraseñas. **Guarda una copia fuera del servidor**; por ejemplo, ejecuta esto en tu computadora:

```sh
scp root@gridflow.example.com:/opt/gridflow/gridflow-2027-01-31-1830.dump .
```

Para hacer uno cada noche a las 3:00 y borrar los de más de 30 días, crea el archivo `/etc/cron.d/gridflow` con estas dos líneas:

```
0 3 * * * root cd /opt/gridflow && umask 077 && docker compose exec -T postgres pg_dump -U gridflow -Fc gridflow > gridflow-$(date +\%F-\%H\%M).dump
30 3 * * * root find /opt/gridflow -maxdepth 1 -name 'gridflow-*.dump' -mtime +30 -delete
```

## Actualizar

**1. Haz primero un respaldo**, siempre, como en [Respaldar](#respaldar), y revisa que se pueda leer. Una versión nueva puede cambiar la base de datos, y después la versión anterior ya no puede abrirla: el respaldo es la única forma de volver.

**2. Escribe la versión nueva** en `.env`, descárgala y arráncala:

```sh
VERSION=0.3.1
sed -i "s/^GRIDFLOW_VERSION=.*/GRIDFLOW_VERSION=$VERSION/" .env
docker compose pull
docker compose up -d --wait
```

Si las notas de la versión dicen que cambió `docker-compose.yml` o `Caddyfile`, descarga de nuevo esos dos, como en el paso 4 de [Instalar](#instalar), antes de `docker compose pull`. Nunca vuelvas a descargar `.env`: tiene tu contraseña.

`docker compose pull` también trae las correcciones de Caddy y PostgreSQL, así que conviene ejecutar estos dos últimos comandos cada mes, aunque no haya un GridFlow nuevo. Actualiza también la app en las computadoras: antes de la versión 1.0, los dos primeros números de la app y del servidor deben ser iguales (0.3 con 0.3).

**Para volver a la versión anterior**, escribe su número en `.env` con el `sed` de arriba y [restaura el respaldo](#restaurar-un-respaldo) que hiciste antes de actualizar. Lo que se registró después de ese respaldo se pierde.

## Restaurar un respaldo

Esto reemplaza lo que el servidor tiene ahora por lo que tiene el respaldo. También sirve en un servidor nuevo: haz primero los pasos 1 a 6 de [Instalar](#instalar), con la versión que hizo el respaldo o una más nueva, y copia el archivo a `/opt/gridflow`.

```sh
docker compose stop api
docker compose exec -T postgres psql -U gridflow -d postgres -c 'ALTER DATABASE gridflow RENAME TO gridflow_before' < /dev/null
docker compose exec -T postgres createdb -U gridflow gridflow < /dev/null
docker compose exec -T postgres pg_restore -U gridflow -d gridflow --single-transaction < gridflow-2027-01-31-1830.dump
docker compose up -d --wait
```

(`< /dev/null` evita que esos comandos se traguen las líneas pegadas después.) Los datos actuales no se borran: quedan aparte, en la base `gridflow_before`. Inicia sesión con la app, con la contraseña del día del respaldo, y revisa que todo esté ahí. Después bórrala; mientras no lo hagas, el segundo comando de otra restauración falla.

```sh
docker compose exec -T postgres dropdb -U gridflow gridflow_before < /dev/null
```

Si `pg_restore` muestra un error, no se restauró nada. Para volver a lo que había:

```sh
docker compose stop api
docker compose exec -T postgres dropdb -U gridflow gridflow < /dev/null
docker compose exec -T postgres psql -U gridflow -d postgres -c 'ALTER DATABASE gridflow_before RENAME TO gridflow' < /dev/null
docker compose up -d --wait
```

## Mudar un negocio local al servidor

Esto copia al servidor un negocio que llevas en la app, en modo local. El archivo de tu computadora no cambia. La app y el servidor deben ser de la misma versión, y el servidor no debe tener todavía un negocio: haz los pasos 1 a 6 de [Instalar](#instalar) y nada más.

**1. En el servidor,** detén la API, para que nadie use la base durante la copia, y lee la contraseña de la base de datos:

```sh
cd /opt/gridflow
docker compose stop api
grep POSTGRES_PASSWORD .env
```

**2. En tu computadora,** abre una terminal (PowerShell en Windows) y deja esto en marcha. La base de datos no está en internet: este túnel SSH es el camino hasta ella y, mientras esté abierto, el puerto 5433 de tu computadora es la base del servidor.

```sh
ssh -N -L 5433:10.231.57.3:5432 root@gridflow.example.com
```

Cuando funciona no muestra nada. Si entras al servidor con otro usuario, pon ese en lugar de `root`.

**3. En la app,** inicia sesión como dueño y ve a **Configuración → Respaldo y sesiones → Mudar a servidor (PostgreSQL)**. Escribe esta dirección, con la contraseña del paso 1 en lugar de `PASSWORD`, y presiona **Mudar al servidor**:

```
postgres://gridflow:PASSWORD@127.0.0.1:5433/gridflow
```

En Linux puedes hacer lo mismo con el [programa](#el-programa-sin-docker), con la app cerrada. `read` pide la contraseña sin mostrarla:

```sh
read -rs PASSWORD
GRIDFLOW_TARGET_DATABASE_URL="postgres://gridflow:$PASSWORD@127.0.0.1:5433/gridflow" \
  gridflow-api migrate-to-postgres --sqlite ~/.local/share/gridflow/gridflow.db
```

**4. En el servidor,** vuelve a arrancar la API:

```sh
docker compose up -d --wait
```

**5. En la app,** presiona **Cambiar a modo servidor** y escribe `https://gridflow.example.com`. Todos inician sesión con el mismo usuario y la misma contraseña de antes. No hace falta el código de configuración, porque el servidor ya tiene un negocio. Cierra el túnel con Ctrl-C.

A partir de aquí registra solo en el servidor: lo que agregues al archivo de tu computadora no llega allá.

## Olvidé la contraseña del dueño

Otro dueño puede ponerte una contraseña nueva en la app, en **Usuarios**. Si ningún dueño puede iniciar sesión, ejecuta esto en el servidor, con el usuario del dueño en lugar de `daniel`:

```sh
docker compose exec api gridflow-api reset-owner daniel
```

Pide la contraseña nueva dos veces, sin mostrarla (de 10 a 128 caracteres), y cierra todas las sesiones de ese usuario.

## Si algo falla

| Qué pasa | Qué hacer |
|---|---|
| `docker compose` dice `write your domain in .env` o `write a password in .env` | Ese valor está vacío en `.env` (paso 5 de [Instalar](#instalar)). |
| `docker compose up` termina con un error | `docker compose ps` muestra qué programa no está `healthy`, y `docker compose logs api` por qué. |
| La app dice que el certificado no es válido, o el navegador no abre la dirección | `docker compose logs caddy`. Casi siempre el dominio todavía no apunta al servidor, hay un registro `AAAA`, o está cerrado el puerto 80 o el 443. Corrígelo y ejecuta `docker compose restart caddy`. |
| La app dice que hubo demasiados intentos | Espera 15 minutos, o ejecuta `docker compose restart api`, que borra la cuenta. |
| `port is already allocated` o `address already in use` | Otro programa del servidor, como Apache o nginx, usa el puerto 80 o el 443. |
| `Pool overlaps with other one` | Otra red del servidor usa `10.231.57.0/24`. Cambia `10.231.57` por otro rango en todo `docker-compose.yml`, y en el túnel de [la mudanza](#mudar-un-negocio-local-al-servidor). |
| Se cambió la contraseña de la base en `.env` y la API no arranca | La base conserva la contraseña de su primer arranque. Vuelve a escribir la anterior. |

`docker compose down` detiene todo y conserva los datos. **`docker compose down -v` borra los datos.**

## El programa sin Docker

Cada versión trae también el servidor como un solo programa para Linux: `gridflow-api-<versión>-linux-x64.tar.gz` (Intel/AMD) y `gridflow-api-<versión>-linux-arm64.tar.gz`. Necesita Ubuntu 22.04, Debian 12 o más nuevos. Aquí funciona como un servicio de `systemd` que guarda los datos en un archivo SQLite. Los comandos se ejecutan como `root` (`sudo -i`).

**1. Instala el programa** y crea el usuario que lo ejecuta:

```sh
VERSION=0.3.0
curl -fLO "https://github.com/DanielS0720/GridFlow/releases/download/v$VERSION/gridflow-api-$VERSION-linux-x64.tar.gz"
tar -xzf "gridflow-api-$VERSION-linux-x64.tar.gz"
install -m 755 gridflow-api /usr/local/bin/gridflow-api
useradd --system --home-dir /var/lib/gridflow --shell /usr/sbin/nologin gridflow
```

**2. Escribe la configuración** en `/etc/gridflow/gridflow-api.env`:

```sh
install -d -m 755 /etc/gridflow
(umask 077; cat > /etc/gridflow/gridflow-api.env) <<'END'
GRIDFLOW_DATABASE_URL=sqlite:///var/lib/gridflow/gridflow.db
GRIDFLOW_BIND=127.0.0.1:8080
GRIDFLOW_TRUSTED_PROXIES=127.0.0.1
END
```

Las demás variables están en el [README](../../README.es.md#ejecutar-la-api-en-local). Para usar un servidor PostgreSQL tuyo, pon su dirección en `GRIDFLOW_DATABASE_URL`: `postgres://usuario:contraseña@servidor/base`.

**3. Crea el servicio** `/etc/systemd/system/gridflow-api.service`:

```sh
cat > /etc/systemd/system/gridflow-api.service <<'END'
[Unit]
Description=GridFlow API
Wants=network-online.target
After=network-online.target postgresql.service

[Service]
User=gridflow
Group=gridflow
EnvironmentFile=/etc/gridflow/gridflow-api.env
# A backup makes a copy of the whole database here first: on the disk, as /tmp can be in memory.
Environment=TMPDIR=/var/tmp
ExecStart=/usr/local/bin/gridflow-api
StateDirectory=gridflow
StateDirectoryMode=0700
WorkingDirectory=/var/lib/gridflow
Restart=on-failure
RestartSec=5
TimeoutStopSec=15
UMask=0077
NoNewPrivileges=yes
CapabilityBoundingSet=
PrivateTmp=yes
PrivateDevices=yes
ProtectSystem=strict
ProtectHome=yes

[Install]
WantedBy=multi-user.target
END
systemctl daemon-reload
systemctl enable --now gridflow-api
```

**4. HTTPS.** La app solo acepta `https://` para otra computadora. Instala Caddy y dale tu dominio, que debe apuntar al servidor como en los pasos 1 y 2 de [Instalar](#instalar):

```sh
apt-get update
apt-get install -y caddy
cat > /etc/caddy/Caddyfile <<'END'
gridflow.example.com {
	reverse_proxy 127.0.0.1:8080
}
END
systemctl restart caddy
```

**5. Busca el código de configuración** y conecta la app, como en el paso 8 de [Instalar](#instalar):

```sh
journalctl -u gridflow-api
```

**Respaldar.** Con un archivo SQLite, un dueño hace el respaldo desde la app, en **Configuración → Respaldo y sesiones → Hacer un respaldo…**. Con PostgreSQL, usa `pg_dump`.

**Restaurar** un respaldo del archivo SQLite, aquí `gridflow-backup.db`. Los archivos de la base anterior quedan aparte, en `/var/lib/gridflow/before`:

```sh
systemctl stop gridflow-api
mkdir /var/lib/gridflow/before
mv /var/lib/gridflow/gridflow.db* /var/lib/gridflow/before/
install -o gridflow -g gridflow -m 600 gridflow-backup.db /var/lib/gridflow/gridflow.db
systemctl start gridflow-api
```

**Actualizar:** haz un respaldo, descarga y descomprime la versión nueva e instala el programa como en el paso 1 (sin `useradd`), y ejecuta `systemctl restart gridflow-api`.

**Olvidé la contraseña del dueño.** Esto lee la misma configuración que el servicio, y pide la contraseña nueva:

```sh
(set -a; . /etc/gridflow/gridflow-api.env; exec runuser -u gridflow -- gridflow-api reset-owner daniel)
```
