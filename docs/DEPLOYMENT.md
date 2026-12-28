# GridFlow on a server

Leer en español: [es/DESPLIEGUE.md](es/DESPLIEGUE.md)

This guide puts GridFlow on a server of yours, so that several computers work on the same books. Docker runs three programs: **Caddy**, which receives the visits and handles HTTPS, the **GridFlow API**, and **PostgreSQL**, which keeps the data. Without Docker, see [The program without Docker](#the-program-without-docker).

- [Install](#install)
- [Back up](#back-up)
- [Update](#update)
- [Restore a backup](#restore-a-backup)
- [Move a local business to the server](#move-a-local-business-to-the-server)
- [Forgot the owner's password](#forgot-the-owners-password)
- [If something fails](#if-something-fails)
- [The program without Docker](#the-program-without-docker)

## Install

You need:

- A Linux server with a public IPv4 address, such as a small VPS with 1 GB of memory, Intel/AMD or ARM. The commands below are for Debian and Ubuntu.
- A domain, or a subdomain such as `gridflow.example.com`. Change that name for yours in every command.

The commands run as `root`, on the server: sign in to it by SSH and type `sudo -i` first.

**1. Point the domain at the server.** Where you bought the domain, create a DNS record of type `A` with the server's IPv4 address. Do not create an `AAAA` record: this installation answers on IPv4 only. It can take a few minutes; it is ready when this shows your server's address:

```sh
getent ahostsv4 gridflow.example.com
```

**2. Open ports 80 and 443** in your provider's firewall. Leave 80 open: it is used to get the HTTPS certificate. No other port of GridFlow has to be open.

**3. Install Docker** (version 25 or newer), if the server does not have it:

```sh
curl -fsSL https://get.docker.com | sh
```

**4. Download the three files.** `VERSION` is the one you want from the [releases](https://github.com/DanielS0720/GridFlow/releases), without the `v`:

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

Every `docker compose` command of this guide runs in that folder: when you come back another day, start with `sudo -i` and `cd /opt/gridflow`.

**5. Write the settings** in `.env`: your domain, the version, and a random password for the database. You do not need to remember that password; it stays in the file, and running this again does not change it.

```sh
sed -i "s/^GRIDFLOW_DOMAIN=.*/GRIDFLOW_DOMAIN=gridflow.example.com/" .env
sed -i "s/^GRIDFLOW_VERSION=.*/GRIDFLOW_VERSION=$VERSION/" .env
sed -i '/^POSTGRES_PASSWORD=$/d' .env
grep -q '^POSTGRES_PASSWORD=' .env || printf 'POSTGRES_PASSWORD=%s\n' "$(openssl rand -hex 24)" >> .env
```

`GRIDFLOW_BANXICO_TOKEN` is optional: with a [free Banxico token](API.md#exchange-rate-suggestions-banxico), GridFlow suggests the exchange rate of the dollar.

**6. Start it:**

```sh
docker compose up -d --wait
```

It ends when everything works. From then on it also starts by itself when the server restarts. Check it from any computer; the answer has `"status":"ok"`:

```sh
curl https://gridflow.example.com/api/v1/health
```

If this server is for a business you already keep in the app, stop here and go to [Move a local business to the server](#move-a-local-business-to-the-server).

**7. Find the setup code.** Until there is a business, the server writes a code in its log each time it starts, and only whoever has it can create the business:

```sh
docker compose logs api
```

It is the `XXXX-XXXX-XXXX` after `setup code:`. If there are several, the last one is the good one.

**8. Connect the app.** Open GridFlow on your computer, choose **On a server**, type `https://gridflow.example.com` and press **Connect**. Type the setup code, the name of the business, and the user and password of its owner. You are in. The other users are created in **Users**, and on each other computer it is enough to choose **On a server** and sign in.

## Back up

The **Make a backup…** button of the app works only when the data is in a SQLite file. Here it is in PostgreSQL, which makes the backup file itself. GridFlow can stay in use meanwhile:

```sh
umask 077
BACKUP=gridflow-$(date +%F-%H%M%S).dump
docker compose exec -T postgres pg_dump -U gridflow -Fc gridflow < /dev/null > "$BACKUP" &&
docker compose exec -T postgres pg_restore -f /dev/null < "$BACKUP" &&
echo "Good backup: $BACKUP"
```

The second command reads the whole file, from beginning to end. **The backup is good only if the last line says `Good backup`.** Without that line, for example because the disk is full, do not count on that file. To check a file again later:

```sh
docker compose exec -T postgres pg_restore -f /dev/null < gridflow-2027-01-31-183000.dump && echo "Good backup"
```

The file holds every record, with user names and password hashes. **Keep a copy outside the server**; for example, run this on your computer:

```sh
scp root@gridflow.example.com:/opt/gridflow/gridflow-2027-01-31-183000.dump .
```

To make one every night at 3:00, create the file `/etc/cron.d/gridflow` with this line. It gives the file its final name, `nightly-…dump`, only if it is good, and only then deletes the nightly ones older than 30 days. The ones you make by hand are not deleted.

```
0 3 * * * root cd /opt/gridflow && umask 077 && docker compose exec -T postgres pg_dump -U gridflow -Fc gridflow > nightly.tmp && docker compose exec -T postgres pg_restore -f /dev/null < nightly.tmp && mv nightly.tmp nightly-$(date +\%F-\%H\%M\%S).dump && find /opt/gridflow -maxdepth 1 -name 'nightly-*.dump' -mtime +30 -delete
```

Look from time to time at the date of the last one, with `ls -l /opt/gridflow/nightly-*.dump`: if the backup fails, nobody tells you.

## Update

**1. Make a backup first**, always, as in [Back up](#back-up), and go on only if it says `Good backup`. A new version can change the database, and the old version cannot open it afterwards: the backup is the only way back.

**2. Write the new version** in `.env`, download it and start it:

```sh
VERSION=0.3.1
sed -i "s/^GRIDFLOW_VERSION=.*/GRIDFLOW_VERSION=$VERSION/" .env
docker compose pull
docker compose up -d --wait
```

If the notes of the release say that `docker-compose.yml` or `Caddyfile` changed, download those two again, as in step 4 of [Install](#install), before `docker compose pull`, and at the end run `docker compose restart caddy`: `up` does not notice a new `Caddyfile`. Never download `.env` again: it has your password.

`docker compose pull` also brings the fixes of Caddy and PostgreSQL, so it is worth running these last two commands every month, even without a new GridFlow. Update the app on the computers too: before version 1.0, the first two numbers of the app and the server must be the same (0.3 with 0.3).

**To go back to the version before**, write its number in `.env` with the `sed` above and [restore the backup](#restore-a-backup) you made before updating. What was recorded after that backup is not in it. If the restore fails and you stay with the books of now, write the new version in `.env` again before you start the server.

## Restore a backup

This puts the books of a backup in the place of the ones the server has now. The ones of now are not deleted: they are set aside under another name, and you can go back to them. It also works on a new server: do steps 1 to 6 of [Install](#install) first, with the version that made the backup or a newer one, and copy the file to `/opt/gridflow`. The disk needs room for both copies.

**1. Write the name of your backup:**

```sh
BACKUP=gridflow-2027-01-31-183000.dump
```

**2. Restore it.** Each command runs only if the one before went well. The backup is read into a new database first, and the two change places in one step, at the end:

```sh
STAMP=$(date +%Y%m%d_%H%M%S)
test -s "$BACKUP" &&
docker compose exec -T postgres createdb -U gridflow "restored_$STAMP" < /dev/null &&
docker compose exec -T postgres pg_restore -U gridflow -d "restored_$STAMP" --single-transaction < "$BACKUP" &&
docker compose stop api &&
docker compose exec -T postgres psql -U gridflow -d postgres -c "ALTER DATABASE gridflow RENAME TO before_$STAMP; ALTER DATABASE restored_$STAMP RENAME TO gridflow" < /dev/null &&
echo "Restored. The books from before are in before_$STAMP" &&
docker compose up -d --wait
```

**If you do not see the line `Restored`, nothing changed:** the server still has the books of now. Read the error, make sure that the server is running with the command below, and start again from step 1.

```sh
docker compose up -d --wait
```

**3. Check the books.** Sign in with the app, with the password of the day of the backup. If something is wrong, or the server does not start, go back.

### Go back to the books from before

Use the name that the line `Restored` showed. This lists the books set aside; the number is the date and time of the restore, by the server's clock:

```sh
docker compose exec -T postgres psql -U gridflow -d postgres -Atc "SELECT datname FROM pg_database WHERE datname ~ '^(before|restored|undone)_' ORDER BY datname" < /dev/null
```

Write the one you want, and then change it for the current one, which is set aside too:

```sh
BEFORE=before_20270131_183000
```

```sh
STAMP=$(date +%Y%m%d_%H%M%S)
docker compose stop api &&
docker compose exec -T postgres psql -U gridflow -d postgres -c "ALTER DATABASE gridflow RENAME TO undone_$STAMP; ALTER DATABASE $BEFORE RENAME TO gridflow" < /dev/null &&
echo "Back to $BEFORE. What was restored is in undone_$STAMP" &&
docker compose up -d --wait
```

If you do not see the line `Back to`, nothing changed: check the name, run `docker compose up -d --wait` and try again.

### Free the space (optional)

The books set aside take up disk space and do no harm. Delete them only after checking the books in the app, and with a [good backup](#back-up) of the current ones. **This cannot be undone.** Delete one by one, by its full name from the list above, and never `gridflow`, which is the one in use. A `restored_…` is what a restore that did not finish left behind:

```sh
docker compose exec -T postgres dropdb -U gridflow before_20270131_183000 < /dev/null
```

## Move a local business to the server

This copies a business you keep in the app, in local mode, to the server. The file on your computer is not changed. The app and the server must be the same version, and the server must have no business yet: do steps 1 to 6 of [Install](#install) and no more.

**1. On the server,** stop the API, so that nobody uses the database during the copy, and read the password of the database:

```sh
cd /opt/gridflow
docker compose stop api
grep POSTGRES_PASSWORD .env
```

**2. On your computer,** open a terminal (PowerShell on Windows) and leave this running. The database is not on the internet: this SSH tunnel is the way to it, and as long as it is open, port 5433 of your computer is the server's database.

```sh
ssh -N -L 5433:10.231.57.3:5432 root@gridflow.example.com
```

It shows nothing when it works. If you sign in to the server with another user, use that one instead of `root`.

**3. In the app,** sign in as an owner and go to **Settings → Backup and sessions → Move to a server (PostgreSQL)**. Type this address, with the password of step 1 instead of `PASSWORD`, and press **Move to the server**:

```
postgres://gridflow:PASSWORD@127.0.0.1:5433/gridflow
```

On Linux you can do the same with the [program](#the-program-without-docker) instead, with the app closed. `read` asks for the password without showing it:

```sh
read -rs PASSWORD
GRIDFLOW_TARGET_DATABASE_URL="postgres://gridflow:$PASSWORD@127.0.0.1:5433/gridflow" \
  gridflow-api migrate-to-postgres --sqlite ~/.local/share/gridflow/gridflow.db
```

**4. On the server,** start the API again:

```sh
docker compose up -d --wait
```

**5. In the app,** press **Switch to server mode** and type `https://gridflow.example.com`. Everyone signs in with the same user and password as before. No setup code is needed, because the server already has a business. Close the tunnel with Ctrl-C.

From here on, record only on the server: what you add to the file on your computer does not get there.

## Forgot the owner's password

Another owner can set a new password for you in the app, in **Users**. If no owner can sign in, run this on the server, with the user name of the owner instead of `daniel`:

```sh
docker compose exec api gridflow-api reset-owner daniel
```

It asks for the new password twice, without showing it (10 to 128 characters), and closes all of that user's sessions.

## If something fails

| What happens | What to do |
|---|---|
| `docker compose` says `write your domain in .env` or `write a password in .env` | That value is empty in `.env` (step 5 of [Install](#install)). |
| `docker compose up` ends with an error | `docker compose ps` shows which program is not `healthy`, and `docker compose logs api` why. |
| The app says that the certificate is not valid, or the browser does not open the address | `docker compose logs caddy`. Almost always the domain does not point to the server yet, there is an `AAAA` record, or port 80 or 443 is closed. Fix it and run `docker compose restart caddy`. |
| The app says there were too many attempts | Wait 15 minutes, or run `docker compose restart api`, which clears the count. |
| `port is already allocated` or `address already in use` | Another program of the server, such as Apache or nginx, uses port 80 or 443. |
| `Pool overlaps with other one` | Another network of the server uses `10.231.57.0/24`. Change `10.231.57` to another range everywhere in `docker-compose.yml`, and in the tunnel of [the move](#move-a-local-business-to-the-server). |
| The password of the database was changed in `.env` and the API does not start | The database keeps the password of its first start. Write the old one again. |

`docker compose down` stops everything and keeps the data. **`docker compose down -v` deletes the data.**

## The program without Docker

Each release also has the server as a single program for Linux: `gridflow-api-<version>-linux-x64.tar.gz` (Intel/AMD) and `gridflow-api-<version>-linux-arm64.tar.gz`. It needs Ubuntu 22.04, Debian 12 or newer. Here it runs as a `systemd` service that keeps the data in a SQLite file. The commands run as `root` (`sudo -i`).

**1. Install the program** and create the user that runs it:

```sh
VERSION=0.3.0
curl -fLO "https://github.com/DanielS0720/GridFlow/releases/download/v$VERSION/gridflow-api-$VERSION-linux-x64.tar.gz"
tar -xzf "gridflow-api-$VERSION-linux-x64.tar.gz"
install -m 755 gridflow-api /usr/local/bin/gridflow-api
useradd --system --home-dir /var/lib/gridflow --shell /usr/sbin/nologin gridflow
```

**2. Write the settings** in `/etc/gridflow/gridflow-api.env`:

```sh
install -d -m 755 /etc/gridflow
(umask 077; cat > /etc/gridflow/gridflow-api.env) <<'END'
GRIDFLOW_DATABASE_URL=sqlite:///var/lib/gridflow/gridflow.db
GRIDFLOW_BIND=127.0.0.1:8080
GRIDFLOW_TRUSTED_PROXIES=127.0.0.1
END
```

The other variables are in [the API page](API.md#run-the-api-locally). To use a PostgreSQL server of yours, put its address in `GRIDFLOW_DATABASE_URL` instead: `postgres://user:password@host/database`.

**3. Create the service** `/etc/systemd/system/gridflow-api.service`:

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

**4. HTTPS.** The app only accepts `https://` for another computer. Install Caddy and give it your domain, which must point to the server as in steps 1 and 2 of [Install](#install). The `caddy` package exists from Ubuntu 24.04 and Debian 12 on; on Ubuntu 22.04, first add [Caddy's own repository](https://caddyserver.com/docs/install#debian-ubuntu-raspbian):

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

**5. Find the setup code** and connect the app, as in step 8 of [Install](#install):

```sh
journalctl -u gridflow-api
```

**Back up.** With a SQLite file, an owner makes the backup from the app, in **Settings → Backup and sessions → Make a backup…**. With PostgreSQL, use `pg_dump`.

The app's backups are made one at a time, and each can take as long as it needs while it keeps advancing, at about 5 KB per second or more. If the computer that asked for one takes nothing for 5 minutes, for example because it went to sleep, the server ends that download, so that it does not hold up the others: make the backup again. A copy that was half done when the server stopped is deleted when it starts again, if at least a minute has passed.

**Restore** a backup of the SQLite file. The files of now are not deleted: they go to a new folder. Write the name of your backup, and then restore it; each command runs only if the one before went well:

```sh
BACKUP=gridflow-backup-2027-01-31.db
```

```sh
BEFORE=/var/lib/gridflow/before-$(date +%Y%m%d-%H%M%S)
head -c 15 "$BACKUP" | grep -q 'SQLite format 3' &&
systemctl stop gridflow-api &&
install -o gridflow -g gridflow -m 600 "$BACKUP" /var/lib/gridflow/restored.db &&
mkdir "$BEFORE" &&
echo "The books from before go to $BEFORE" &&
find /var/lib/gridflow -maxdepth 1 -name 'gridflow.db*' -exec mv -t "$BEFORE" {} + &&
mv /var/lib/gridflow/restored.db /var/lib/gridflow/gridflow.db &&
systemctl start gridflow-api &&
echo "Restored"
```

Sign in with the app and check the books. If it does not end with `Restored`:

- Without the line `The books from before go to`, nothing changed. Check the name of the backup, run `systemctl start gridflow-api` and try again.
- With that line, go back, as follows. Do the same if the books are not the ones you expected, or the server does not answer.

**Go back to the books from before,** with the folder that the restore showed (`ls -d /var/lib/gridflow/before-*` lists them all). What was restored is set aside too:

```sh
BEFORE=/var/lib/gridflow/before-20270131-183000
```

```sh
UNDONE=/var/lib/gridflow/undone-$(date +%Y%m%d-%H%M%S)
test -s "$BEFORE/gridflow.db" &&
systemctl stop gridflow-api &&
mkdir "$UNDONE" &&
find /var/lib/gridflow -maxdepth 1 -name 'gridflow.db*' -exec mv -t "$UNDONE" {} + &&
mv "$BEFORE"/gridflow.db* /var/lib/gridflow/ &&
systemctl start gridflow-api &&
echo "Back to $BEFORE. What was restored is in $UNDONE"
```

If it does nothing, that folder has no books, and the current ones are still in place: run `systemctl start gridflow-api`. The folders `before-…` and `undone-…` are only copies set aside. You can delete them to free space, but only after checking the books in the app and making a backup.

**Update:** make a backup, download and unpack the new version and install the program as in step 1 (without `useradd`), and run `systemctl restart gridflow-api`.

**Forgot the owner's password.** This reads the same settings as the service, and asks for the new password:

```sh
(set -a; . /etc/gridflow/gridflow-api.env; exec runuser -u gridflow -- gridflow-api reset-owner daniel)
```
