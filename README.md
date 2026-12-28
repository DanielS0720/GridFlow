# GridFlow

Leer en español: [README.es.md](README.es.md)

GridFlow is an open-source accounting program for a small business: sales, purchases, expenses, inventory, production and fixed assets, with corporate-style reports in PDF and a Sankey diagram that shows where the money went. It works on one computer, without internet or an account, or on a server of yours that several people share. It is in Spanish and English.

![The dashboard of GridFlow with the figures of the month and its Sankey diagram, for an invented hardware store](docs/images/dashboard-en.png)

*The data in the picture is invented.*

## Download

From the [latest release](https://github.com/DanielS0720/GridFlow/releases/latest). In the names, `<version>` is a number such as `0.3.0`.

| System | File |
|---|---|
| Windows 10 or 11 (Intel or AMD, 64 bits) | `GridFlow-<version>-win-x64.msi` |
| Mac with Apple Silicon (M1 or later), macOS 11 or later | `GridFlow-<version>-macos-arm64.dmg` |
| Mac with an Intel processor, macOS 11 or later | `GridFlow-<version>-macos-x64.dmg` |
| Ubuntu 22.04, Debian 12 or later (Intel or AMD) | `gridflow_<version>_amd64.deb` |
| Any other recent Linux (Intel or AMD) | `GridFlow-<version>-linux-x64.AppImage` |
| Arch Linux | the recipe `gridflow-bin`; see the [guide](docs/INSTALLING.md#arch-linux) |

GridFlow is not signed by Microsoft or Apple, so Windows and macOS warn you the first time. The [installing guide](docs/INSTALLING.md) shows how to go on, how to check the file you downloaded, how to update and where your data is.

## On a server

With Docker on a Linux server and a domain that points to it, this starts GridFlow with HTTPS and PostgreSQL. Change `gridflow.example.com` for your domain, and run it as `root`:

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

The settings and a random password for the database stay in `.env`, which only `root` can read. Running this again keeps that file as it is. The last command shows the setup code that the app asks for when you create the business. The [server guide](docs/DEPLOYMENT.md) explains each step, and also backups, updates, and the server without Docker.

## Guides

- [Installing GridFlow](docs/INSTALLING.md): each system, the first start, updating, removing.
- [GridFlow on a server](docs/DEPLOYMENT.md): installing, backups, updates.
- [The API](docs/API.md): its settings, what it can do, the reports, the tax regime.
- [Releasing a version](docs/RELEASING.md): for the owner of the project.
- [Changelog](CHANGELOG.md).

## The desktop app

On the first start it asks where the books are. It needs a window of at least 1280 × 720.

- **On this computer (local mode).** The app starts its own copy of the API inside the same program, listening only on `127.0.0.1`, over a SQLite file; nothing else needs to be installed or running. You set up the business (name, base currency such as MXN, the language of the starting categories) and its first owner, and from then on everything (sales, purchases, expenses, collections and payments, inventory adjustments, recipes and production, fixed assets, the dashboard with its Sankey diagram, the reports and their PDFs) is done from the app, without a terminal. "Browse…" opens another database file instead.
- **On a server (remote mode).** Type the address of a running `gridflow-api`. It must use `https://` unless it is `localhost`, `127.0.0.1` or `::1`. A server that cannot be reached, or that runs a version of GridFlow that cannot work with this app, is shown with a message saying so, and nothing is changed. A new server asks for its [setup code](docs/API.md#run-the-api-locally) before it creates the business.

**Where the files live.** In the system's standard folders, which the **About** window shows: see [Your data](docs/INSTALLING.md#your-data). Set `GRIDFLOW_DATA_DIR` to keep everything in one folder of your choice (a USB stick, for example). Only one copy of the app can use a data folder at a time.

**Sessions.** The app keeps your session in the system's secure store (Windows Credential Manager, the macOS Keychain or the Linux Secret Service), so you stay signed in between starts until you sign out or the session expires. On a computer without a secure store (a minimal Linux without a Secret Service, for example) the session is **not saved**: you sign in every time you open the app, and it tells you so once. It is never written to a plain or "encrypted" file next to the app.

**Users, passwords and sessions.** Only an owner changes passwords, their own included, in **Users**; a bookkeeper or a viewer who needs a new password asks an owner. Every role has a **My account** panel in the header with its own sessions (see and close them) and the app's preferences. An owner also sees and closes every user's sessions, and makes backups, in **Settings → Backup and sessions**. If no owner can sign in any more, see [Forgot the owner password](#forgot-the-owner-password).

**Drawing.** The app draws with the processor (Slint's software renderer) by default, which keeps its memory low: about 46 MB on Windows and 60 MB on Linux when idle with the dashboard open. **My account → GPU acceleration (graphics card)** switches to FemtoVG over OpenGL from the next start; it uses more memory, and can help on very large screens or if scrolling feels slow. If OpenGL fails, the app falls back to the software renderer by itself. `GRIDFLOW_RENDERER=software` or `GRIDFLOW_RENDERER=femtovg` overrides the preference.

## Production

For a business that makes what it sells, such as a pastry shop. In the desktop app it is the **Production** screen, with two tabs, **Orders** and **Recipes**.

**Products and units.** Ingredients are products of the kind *raw material* and what you make is a *finished good*. GridFlow converts between `kg` and `g` and between `L` and `mL`; `pza` is a piece. Any other unit you write works too, but only with itself, and weight is never converted to volume. You buy in the product's own unit (25 kg at 18.00 per kg, not "one sack") and the recipe can use the other one (500 g). Quantities have 3 decimals and a conversion that does not fit exactly is refused, never rounded: 2.5 g of yeast is 0.0025 kg, so keep ingredients used by the pinch in `g` or `mL`. Purchase prices are whole cents per unit, so keep a cheap bulk ingredient such as flour in `kg` or `L`.

**Recipes.** A finished good can have one recipe: its ingredients (raw materials, or other finished goods such as an icing you make yourself) and how many units they make. You can change it at any time; past orders keep what they used.

**Production orders.** "I made 10 cakes on January 5." The app fills in the ingredients from the recipe, scaled to what you made (scaled amounts are rounded to 3 decimals of the unit each ingredient is kept in; only unit conversions are never rounded), and you correct them to what you really used. The order takes the ingredients out of stock at their FIFO cost and adds the cakes at exactly the sum of those costs: if the ingredients cost 497.00, the 10 cakes are worth 497.00. Profit does not change until the cakes are sold or thrown away. An order is refused, with nothing recorded, if an ingredient is short on that date (the message says which one), if its month is closed, or if its ingredients have no cost.

**Waste (mermas).** The Mexican standard NIF C-4 separates two kinds. *Normal* waste, the little that is always lost (flour that spills, batter left in the bowl), is part of the cost of what you made: write what you really used in the order and nothing else is needed. *Abnormal* waste, an accident (a burnt tray, a cake that falls, milk that goes bad), is a loss of the month and must not make the good cakes look more expensive: leave it out of the order and record it with **Record shrinkage** on the same screen, an inventory adjustment of the shrinkage kind. Its cost shows in the **Shrinkage** line ("Mermas" in Spanish) of the income statement and in the Sankey diagram.

**Cancelling and correcting.** An order can be cancelled from **Operations** while everything it made is still in stock: the ingredients go back at the cost they left with. **Correct** cancels it and opens the order filled in to record it again. Once a cake of that order has been sold, thrown away or used in another order, the cancellation is refused and the stock is fixed with an inventory adjustment. If the order's month is closed, the cancellation is recorded in the open period and the closed month's reports do not change.

**Not covered.** The cost of a finished good is only its ingredients: labour and overhead (gas, electricity, rent) are not added to it and are recorded as expenses. There is no work in process (an order is recorded once the goods are made), no by-products or several products from one order, and serial-tracked products can be neither made nor used.

## Backups

An owner makes one from the app, with **Settings → Backup and sessions → Make a backup…**, as long as the data is in a SQLite file, as it always is in local mode. A server with PostgreSQL is backed up with `pg_dump`: see [Back up](docs/DEPLOYMENT.md#back-up) in the server guide, and [Backups](docs/API.md#backups) for the details of both.

## Moving from local to a server

A business that started on one computer can move to a server with all its records, from **Settings → Backup and sessions → Move to a server (PostgreSQL)**. The [server guide](docs/DEPLOYMENT.md#move-a-local-business-to-the-server) goes step by step, from starting the server to connecting the app to it, and [this section](docs/API.md#moving-from-local-to-a-server) tells what exactly is copied and checked.

## Forgot the owner password

An owner who can sign in sets a new password for anybody in **Users**. If no owner can, the program of the server does it, with the command `gridflow-api reset-owner <username>`: see the [server guide](docs/DEPLOYMENT.md#forgot-the-owners-password), or the [installing guide](docs/INSTALLING.md#nobody-can-sign-in) for the app in local mode.

## Building from the source

It needs Rust, installed with [rustup](https://rustup.rs). `cargo run -p gridflow-desktop --release` starts the app, `cargo run -p gridflow-api` the server alone, and `cargo test --workspace` runs the tests. A build of your own never looks for updates.

On Debian or Ubuntu the app also needs `pkg-config` and `libfontconfig1-dev` (`scripts/linux-deps.sh` installs them). At run time it loads the display libraries (X11 or Wayland, xkbcommon, and OpenGL only with GPU acceleration) that any desktop already has.

### Local CI (Docker)

```sh
docker compose -f docker-compose.ci.yml run --rm ci
```

This runs the Linux checks of GitHub Actions against a throwaway PostgreSQL 17 container, and needs only Docker: format check, clippy and the full test suite (`scripts/ci.sh`, which runs `all` here; on GitHub the `lint` job runs `scripts/ci.sh lint` and the `test-linux` job `scripts/ci.sh test`), plus the freshness check of the committed `.sqlx/` query data (`scripts/sqlx-check.sh`, part of the `lint` job). It does not cover the Windows and macOS legs (`test-desktop-os`). Use it when GitHub Actions is unavailable. Outside this container, the PostgreSQL tests (`GRIDFLOW_TEST_PG_URL`) need a user that may create databases and roles (`CREATEDB` and `CREATEROLE`; a superuser such as the Docker `gridflow` user has both): `migrate.rs` signs in to its target as a throwaway role. When you are done, `docker compose -f docker-compose.ci.yml down` stops the database; add `-v` to also drop the cached volumes (build output, dependencies, sqlx-cli and the Rust toolchain, which is installed again on the next run, so that is also how you pick up a newer stable Rust).

## Licence

GridFlow is licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. The app is **Made with Slint**: see the **About** window and the next section.

## Third-party licences

Every package, and the server's image in `/licenses`, has the full list with the text of each licence: `THIRD_PARTY_NOTICES.html`, which **About → Third-party licences** opens. `scripts/notices.sh` makes it. The parts with their own terms:

- **Inter** (font used in the reports and the Sankey diagram), version 4.1, © The Inter Project Authors, <https://github.com/rsms/inter>. Licensed under the [SIL Open Font License 1.1](assets/fonts/OFL.txt). The bundled files, their source and checksums are listed in [assets/fonts/README.md](assets/fonts/README.md).
- **Swagger UI** (the interactive API documentation at `/docs`, compiled into the program so it works without internet), version 5.32.6, © 2020-2021 SmartBear Software Inc., <https://github.com/swagger-api/swagger-ui>. Licensed under the [Apache License 2.0](LICENSE-APACHE). It is packaged by the `utoipa-swagger-ui` crates (MIT OR Apache-2.0).
- **Slint** (the toolkit that draws the desktop app), version 1.19.1, © SixtyFPS GmbH, <https://slint.dev>. Slint is offered under GPL-3.0, the Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0, or a commercial licence; GridFlow uses it under the **royalty-free licence**, whose condition is the attribution: the app's **About** window shows Slint's `AboutSlint` ("Made with Slint") widget. The licence does not cover embedded systems. GridFlow's own code stays MIT OR Apache-2.0.
- **libfuse** (inside the AppImage runtime, the small program at the start of the AppImage; no other package has it), version 3.15.0, <https://github.com/libfuse/libfuse>. Licensed under the GNU LGPL 2.1; the notices have its text and the links to its source, which is also attached to every release.
