# GridFlow

GridFlow is an open-source business accounting tool covering sales, purchases, expenses, inventory, production and fixed assets, with corporate-style reports. It is under construction: the desktop app and the REST API cover buying and selling, cash and credit, inventory, production, fixed assets and the reports (see below); installers are still to come. Run the test suite with `cargo test --workspace`.

Leer en español: [README.es.md](README.es.md)

## Desktop app

```sh
cargo run -p gridflow-desktop --release
```

The app is in Spanish and English (the system's language on the first start; switch it any time from the header) and needs a window of at least 1280 × 720. On the first start it asks where the books are:

- **On this computer (local mode).** The app starts its own copy of the API inside the same program, listening only on `127.0.0.1`, over a SQLite file; nothing else needs to be installed or running. You set up the business (name, base currency such as MXN, the language of the starting categories) and its first owner, and from then on everything (sales, purchases, expenses, collections and payments, inventory adjustments, recipes and production, fixed assets, the dashboard with its Sankey diagram, the reports and their PDFs) is done from the app, without a terminal. "Browse…" opens another database file instead.
- **On a server (remote mode).** Type the address of a running `gridflow-api`. It must use `https://` unless it is `localhost`, `127.0.0.1` or `::1`. A server that cannot be reached, or that runs a version of GridFlow that cannot work with this app, is shown with a message saying so, and nothing is changed. A new server asks for its [setup code](#run-the-api-locally) before it creates the business.

**Where the files live.** The local database (`gridflow.db`) and the preferences (`prefs.json`) are kept in the system's standard folders: `%LOCALAPPDATA%\GridFlow\data\` and `%LOCALAPPDATA%\GridFlow\config\` on Windows, `~/.local/share/gridflow/` and `~/.config/gridflow/` on Linux, and `~/Library/Application Support/GridFlow/` on macOS. Set `GRIDFLOW_DATA_DIR` to keep both in one folder of your choice (a USB stick, for example). The **About** window shows the exact folders. Only one copy of the app can use a data folder at a time.

**Sessions.** The app keeps your session in the system's secure store (Windows Credential Manager, the macOS Keychain or the Linux Secret Service), so you stay signed in between starts until you sign out or the session expires. On a computer without a secure store (a minimal Linux without a Secret Service, for example) the session is **not saved**: you sign in every time you open the app, and it tells you so once. It is never written to a plain or "encrypted" file next to the app.

**Users, passwords and sessions.** Only an owner changes passwords, their own included, in **Users**; a bookkeeper or a viewer who needs a new password asks an owner. Every role has a **My account** panel in the header with its own sessions (see and close them) and the app's preferences. An owner also sees and closes every user's sessions, and makes backups, in **Settings → Backup and sessions**. If no owner can sign in any more, see [Forgot the owner password](#forgot-the-owner-password).

**Drawing.** The app draws with the processor (Slint's software renderer) by default, which keeps its memory low: about 46 MB on Windows and 60 MB on Linux when idle with the dashboard open. **My account → GPU acceleration (graphics card)** switches to FemtoVG over OpenGL from the next start; it uses more memory, and can help on very large screens or if scrolling feels slow. If OpenGL fails, the app falls back to the software renderer by itself. `GRIDFLOW_RENDERER=software` or `GRIDFLOW_RENDERER=femtovg` overrides the preference.

**Linux packages.** Building the app on Debian or Ubuntu needs `pkg-config` and `libfontconfig1-dev` (`scripts/linux-deps.sh` installs them). At run time the app loads the display libraries (X11 or Wayland, xkbcommon, and OpenGL only with GPU acceleration) that any desktop already has, and a Secret Service (GNOME Keyring or KWallet) to remember the session.

The app is **Made with Slint**: see the **About** window and [Third-party licences](#third-party-licences).

## Production

For a business that makes what it sells, such as a pastry shop. In the desktop app it is the **Production** screen, with two tabs, **Orders** and **Recipes**.

**Products and units.** Ingredients are products of the kind *raw material* and what you make is a *finished good*. GridFlow converts between `kg` and `g` and between `L` and `mL`; `pza` is a piece. Any other unit you write works too, but only with itself, and weight is never converted to volume. You buy in the product's own unit (25 kg at 18.00 per kg, not "one sack") and the recipe can use the other one (500 g). Quantities have 3 decimals and a conversion that does not fit exactly is refused, never rounded: 2.5 g of yeast is 0.0025 kg, so keep ingredients used by the pinch in `g` or `mL`. Purchase prices are whole cents per unit, so keep a cheap bulk ingredient such as flour in `kg` or `L`.

**Recipes.** A finished good can have one recipe: its ingredients (raw materials, or other finished goods such as an icing you make yourself) and how many units they make. You can change it at any time; past orders keep what they used.

**Production orders.** "I made 10 cakes on January 5." The app fills in the ingredients from the recipe, scaled to what you made (scaled amounts are rounded to 3 decimals of the unit each ingredient is kept in; only unit conversions are never rounded), and you correct them to what you really used. The order takes the ingredients out of stock at their FIFO cost and adds the cakes at exactly the sum of those costs: if the ingredients cost 497.00, the 10 cakes are worth 497.00. Profit does not change until the cakes are sold or thrown away. An order is refused, with nothing recorded, if an ingredient is short on that date (the message says which one), if its month is closed, or if its ingredients have no cost.

**Waste (mermas).** The Mexican standard NIF C-4 separates two kinds. *Normal* waste, the little that is always lost (flour that spills, batter left in the bowl), is part of the cost of what you made: write what you really used in the order and nothing else is needed. *Abnormal* waste, an accident (a burnt tray, a cake that falls, milk that goes bad), is a loss of the month and must not make the good cakes look more expensive: leave it out of the order and record it with **Record shrinkage** on the same screen, an inventory adjustment of the shrinkage kind. Its cost shows in the **Shrinkage** line ("Mermas" in Spanish) of the income statement and in the Sankey diagram.

**Cancelling and correcting.** An order can be cancelled from **Operations** while everything it made is still in stock: the ingredients go back at the cost they left with. **Correct** cancels it and opens the order filled in to record it again. Once a cake of that order has been sold, thrown away or used in another order, the cancellation is refused and the stock is fixed with an inventory adjustment. If the order's month is closed, the cancellation is recorded in the open period and the closed month's reports do not change.

**Not covered.** The cost of a finished good is only its ingredients: labour and overhead (gas, electricity, rent) are not added to it and are recorded as expenses. There is no work in process (an order is recorded once the goods are made), no by-products or several products from one order, and serial-tracked products can be neither made nor used.

## Run the API locally

```sh
cargo run -p gridflow-api
```

Then open <http://127.0.0.1:8080/docs> for the interactive API documentation (Swagger UI, built into the program, so it works without internet). By default the API stores its data in `gridflow.db` (SQLite) in the current directory; set `GRIDFLOW_DATABASE_URL` to a `postgres://` URL to use PostgreSQL and `GRIDFLOW_BIND` to change the address.

**Setup code.** While the database has no business, the server writes a setup code (`XXXX-XXXX-XXXX`) in its log (here, the terminal) each time it starts. Whoever creates the business must type it: the app asks for it, and `POST /api/v1/setup` takes it as `setup_code`. So a stranger who finds the server first cannot become its owner. Each start makes a new code. It is best to leave `GRIDFLOW_SETUP_CODE` empty, so that the server makes the code. To set it yourself, use a random one (for example, what `openssl rand -hex 16` prints), of 12 to 64 digits and letters (no U), at least 5 of them different; with a weaker one a server without a business does not start. The code is logged as a warning, so a `RUST_LOG` that hides warnings (such as `error`) hides it too: setting the variable is then the way out. Wrong codes count in the limit of failed attempts of each address, below. The app's local mode never asks for a code, and neither does a server whose database already has a business.

`gridflow-api healthcheck` tells whether the server on this machine works (exit code 0 or 1), for Docker's `HEALTHCHECK` and the like. Ctrl-C or SIGTERM (`docker stop`, systemd) stops the server cleanly: the requests in progress have 6 seconds to end, and the whole stop takes 8 at most.

After 5 failed sign-ins in 15 minutes for one user from one address (20 from one address, 50 for one user), the server answers `429` for 15 minutes; a restart clears the count. Behind a reverse proxy, set `GRIDFLOW_TRUSTED_PROXIES` to the proxy's address (for example `172.28.0.2`; several are separated by commas). It also takes a range, but then every machine in it is believed. Without it every client seems to come from the proxy and shares its limit. List only proxies you run: the server believes the `X-Forwarded-For` they send.

## What the API can do now (Phase 5)

Through the REST API under `/api/v1`, a business can keep its buy-and-sell books and record what it makes. Every operation posts a balanced journal entry in one transaction, on SQLite and PostgreSQL, and is never edited or deleted afterwards: a mistake is fixed with a cancellation plus a new operation. Money is an integer in minor units (`150000` is 1,500.00), quantities are decimal strings with up to 3 decimals (`"12.5"`), and every endpoint is documented, with examples, at `/docs`. Reads need any signed-in user; recording needs an owner or a bookkeeper; settings, closing a period and password resets need an owner.

| Group | Endpoints |
|---|---|
| Business and users | `POST /setup`, `/auth/login`, `/auth/logout`, `/auth/me`, `/auth/sessions`, `/users`, `PUT /users/{id}/password`, `/settings` |
| Master data | `/categories`, `/contacts`, `/money-accounts` (with balances), `/products` (with stock; `/products/{id}/serials` for serial-numbered units) |
| Buying and selling | `POST /purchases`, `/sales`, `/expenses`, `/customer-returns`, `/supplier-returns`, `/sale-discounts`, `/purchase-discounts`, `/inventory-adjustments` |
| Production | `GET /recipes`; `GET`, `PUT` and `DELETE /products/{id}/recipe`; `POST /production-orders` (see [Production](#production)) |
| Cash and credit | `POST /collections`, `/payments` (partial, several documents at once, with the exchange difference), `/transfers`, `/owner-contributions`, `/owner-withdrawals`; `GET /open-items` (receivables and payables) |
| Fixed assets | `GET` and `POST /fixed-assets`, `POST /fixed-assets/{id}/disposal` |
| Books and periods | `POST /opening` (opening balances), `POST /opening/cost-corrections` (the right cost of what is left of them; owners only), `GET /operations` (paged with `limit` and `cursor`), `GET /operations/{id}` (lines, settlements, money movements and journal entry, and what is left of the goods of the active opening), `POST /operations/{id}/cancel`, `POST /periods/close` (posts monthly depreciation, then refuses anything dated in the closed months) |
| Exchange rates | `GET /exchange-rates/suggested` (Banxico FIX for USD; needs a token, see [Exchange-rate suggestions](#exchange-rate-suggestions-banxico)) |
| Reports | `GET /reports/...` as JSON, PDF, Sankey SVG and PNG, and the whole package as one PDF (see [Reports](#reports)); `/business-profile` and `/business-profile/logo` for the business details, brand colours and logo they print |

Inventory is valued FIFO, or by the specific unit for serial-numbered products. Foreign-currency documents take the `rate` you send, and a collection or payment at another rate posts the exchange gain or loss. VAT stays pending until it is collected or paid. If no owner can sign in, see [Forgot the owner password](#forgot-the-owner-password).

The hardware-store scenario test (`crates/api/tests/scenario_hardware_store.rs`) runs a month of such a business through the HTTP API on both engines and checks that the ledger agrees with the receivables, payables, inventory and money balances. The quarter scenario test (`crates/api/tests/scenario_quarter_reports.rs`) runs a quarter, closes January, cancels a January sale in February, and checks that every report agrees with the ledger to the cent and that the closed month's reports do not change. The pastry-shop scenario test (`crates/api/tests/scenario_pastry.rs`) runs a month of production, from buying the flour to selling and throwing away cakes, and checks every cost to the cent.

Not available yet: installers (Phase 6). There is no login-attempt limit yet (planned before server mode), so keep the API on a trusted network.

## Reports

Any signed-in user can read the eight reports of the design, as JSON and as PDF:

| Report | JSON | PDF |
|---|---|---|
| Income statement, with KPIs, comparatives and the Sankey model | `GET /reports/income-statement` | `/reports/income-statement/pdf` |
| Expense breakdown by level and category | `GET /reports/expenses` | `/reports/expenses/pdf` |
| Sales by category and product | `GET /reports/sales` | `/reports/sales/pdf` |
| Inventory on hand with its unit and value, subtotals by kind of product, shrinkage of the period | `GET /reports/inventory` | `/reports/inventory/pdf` |
| VAT collected and paid (cash basis), month by month | `GET /reports/vat` | `/reports/vat/pdf` |
| Receivables and payables, by age and due date | `GET /reports/receivables`, `/reports/payables` | `/reports/receivables/pdf`, `/reports/payables/pdf` |
| Money accounts: balances and movements | `GET /reports/money-accounts` | `/reports/money-accounts/pdf` |
| Fixed assets: cost, accumulated depreciation and book value | `GET /reports/fixed-assets` | `/reports/fixed-assets/pdf` |

The income statement's Sankey diagram is also a picture: `GET /reports/income-statement/sankey.svg` and `/reports/income-statement/sankey.png` (`width`, `height`, and `scale` for the PNG). `GET /reports/package/pdf` puts every report in one PDF, after a cover with the business's logo.

Every report takes the same query: `period=month&year=2027&month=3`, `period=quarter&year=2027&quarter=1` (fiscal quarters), `period=year&year=2027` (the fiscal year starting that year) or `period=custom&from=…&to=…` (up to five years); `compare=none|previous|last_year|both` (both by default) adds the previous period and the same period a year earlier; `lang=es|en` picks the language (the settings' `report_language` by default). The point-in-time reports (inventory, receivables, payables, money accounts, fixed assets) also take `as_of`, and otherwise read their balances at the period's end, or today when the period ends later. The fiscal year starts in January unless `fiscal_year_start_month` in `/settings` says otherwise.

Reports are computed from the ledger on every request and never cached. An operation cancelled in a later month counts on its own date and back on the cancellation's date, so the report of a closed month never changes. PDFs are typeset with Typst from `templates/`, in the business's brand colours; green always means profit and red cost or loss.

### Tax regime and the ISR estimate

`tax_regime` in `PATCH /settings` picks how the income statement estimates the income tax (ISR):

| `regime` | Estimate |
|---|---|
| `none` (default, "sin régimen", for a business not registered with the SAT) | No estimate; the net profit subtracts the ISR recorded as an expense |
| `resico_pf` | RESICO for individuals: each month's monthly-table rate applied to the income actually collected that month, without VAT (needs MXN as the base currency) |
| `actividad_empresarial` | `rate_bp` (required) on the operating profit |
| `persona_moral_general` | `rate_bp` (30 % when left out) on the operating profit |
| `custom` | `rate_bp` and `basis` (`income` or `operating_profit`), both required |

**The ISR estimate is only an estimate** for the owner's information: it is clearly labelled, never posted to the ledger, and not a tax calculation to file. With an estimate, the net profit of the report subtracts the estimate, and the ISR recorded in the period is shown apart as information, with a note on why the report's net profit can differ from the ledger's.

## Backups

**SQLite.** An owner can download a complete copy of the database at any time: the desktop app's **Settings → Backup and sessions → Make a backup…** button asks where to save it, and the API serves the same file at `GET /api/v1/backup` (`?lang=es|en` picks the language of the file name, which defaults to the report language). The copy is named `gridflow-respaldo-YYYY-MM-DD.db` / `gridflow-backup-YYYY-MM-DD.db`, is one consistent snapshot even while other users keep recording operations, and opens in GridFlow as it is: to restore it, stop the server and point `GRIDFLOW_DATABASE_URL` at the file (or copy it over the old one). Only owners can download it (others get `403 forbidden`), because it holds every record, user names and password hashes included: keep it somewhere safe. The server writes it to a private temporary directory, streams it and deletes it right away; it is never cached. One backup is made at a time: a second one waits up to 10 seconds and then gets `503 server_busy`.

```sh
curl -fH "Authorization: Bearer $TOKEN" -o gridflow-backup.db http://127.0.0.1:8080/api/v1/backup
```

**PostgreSQL.** A server that keeps its data in PostgreSQL answers `409 backup_not_supported`: back it up with PostgreSQL's own tools, for example `pg_dump -Fc -d "$GRIDFLOW_DATABASE_URL" -f gridflow.dump`, and restore it into an empty database with `pg_restore -d <url> gridflow.dump`.

## Moving from local to a server

To put GridFlow on a server with Docker and HTTPS, step by step and with this move included, see the [server guide](docs/DEPLOYMENT.md).

A business that started in a SQLite file (the desktop app, or the API with the default `GRIDFLOW_DATABASE_URL`) can move to a PostgreSQL server. In the app, in local mode, an owner uses **Settings → Backup and sessions → Move to a server (PostgreSQL)**: type the address of an empty PostgreSQL database and press **Move to the server**; the app shows each step and runs the same code as the command (the address is not kept). Or run one command on the machine that holds the file:

```sh
GRIDFLOW_TARGET_DATABASE_URL=postgres://gridflow:secret@db.example/gridflow \
  gridflow-api migrate-to-postgres --sqlite gridflow.db
```

(`cargo run -p gridflow-api -- migrate-to-postgres ...` from a checkout.) `--postgres <URL>` names the target too, but the environment variable keeps its password out of the process list and the shell history. What it does:

- The SQLite file is only read, never changed, so it stays the one to use if anything goes wrong. Stop the server or close the app first, so nothing is recorded in the file after the copy. It must be at this version's schema: if the command says it is outdated, open it once with this version of GridFlow (the app or `gridflow-api`), which upgrades it after a backup, and run the command again.
- The target must be a new, empty database or an empty GridFlow one; a database with any data is refused before anything is written to it. The command creates the GridFlow schema there. If another program keeps a table of it locked for more than 10 seconds, the command stops and says so.
- A backup of the SQLite file is written next to it first: `gridflow.db.backup-before-postgres-<YYYYMMDDTHHMMSSZ>.db`.
- Every record is copied in one PostgreSQL transaction, with no value converted in a way that could change it (amounts stay exact integers). A value that cannot be stored exactly stops the copy and nothing is committed.
- The copy is then read back and compared row by row, and the nine JSON reports of every fiscal year with entries are compared between the two databases. The summary lists the rows copied per table.
- Sessions are not copied: every user signs in again, with the same password.

Then point the server's `GRIDFLOW_DATABASE_URL` at the PostgreSQL database. It has a business already, so the server asks for no setup code. Passwords in URLs are never printed.

## Forgot the owner password

If no owner can sign in any more, run this on the machine that holds the database, with the same `GRIDFLOW_DATABASE_URL` as the server (the default `sqlite://gridflow.db` is relative to the current directory):

```sh
cargo run -p gridflow-api -- reset-owner <username>
```

With an installed binary the command is `gridflow-api reset-owner <username>`. It asks for the new password twice, without showing it, and only for the username of an existing owner. The password follows the API rules (10 to 128 characters). The owner becomes active again if they were inactive, and every session of theirs is closed. The password is never an argument of the command, because other users of the machine could read it in the process list. In a script, pipe it in: `printf '%s\n' "$NEW_PASSWORD" | gridflow-api reset-owner <username>` reads the first line of standard input instead of asking.

The command opens the database of `GRIDFLOW_DATABASE_URL` like the server does, so pending migrations are applied first (a SQLite file is copied to a backup before that), but it never creates a database: a SQLite file that does not exist is reported as `database not found at <url>` and left uncreated, and a database where the business is not set up yet names its URL too, so check `GRIDFLOW_DATABASE_URL` before running the first-run setup. Passwords in the URL are hidden in these messages. An owner who can still sign in does not need it: in the app's **Users** screen, or with `PUT /api/v1/users/{id}/password`, an owner sets a new password for any user, owners included. Only owners change passwords, their own included; the other roles ask an owner.

## Exchange-rate suggestions (Banxico)

`GET /api/v1/exchange-rates/suggested?currency=USD&date=YYYY-MM-DD` suggests the USD exchange rate for a day: the FIX that Banxico (the Bank of Mexico) published for it, or the last one published before it when the day is not a business day. It only works when the business's base currency is MXN and only for USD. The suggestion is optional: operations always take the `rate` you send, so you can enter it by hand.

To turn it on you need a free Banxico SIE API token:

1. Request one at <https://www.banxico.org.mx/SieAPIRest/service/v1/token> (the page asks you to type a security code, then gives you the token).
2. Set it in the environment of the API: `GRIDFLOW_BANXICO_TOKEN=<your token>`.
3. Optionally set `GRIDFLOW_BANXICO_URL` to use another server (it defaults to `https://www.banxico.org.mx/SieAPIRest/service/v1`).

Without a token the endpoint answers `409 fx_source_disabled`; if Banxico cannot be reached or answers with an error it answers `502 fx_source_error`. The token is never written to the logs or returned by the API.

## Local CI (Docker)

```sh
docker compose -f docker-compose.ci.yml run --rm ci
```

This runs the Linux checks of GitHub Actions against a throwaway PostgreSQL 17 container, and needs only Docker: format check, clippy and the full test suite (`scripts/ci.sh`, which runs `all` here; on GitHub the `lint` job runs `scripts/ci.sh lint` and the `test-linux` job `scripts/ci.sh test`), plus the freshness check of the committed `.sqlx/` query data (`scripts/sqlx-check.sh`, part of the `lint` job). It does not cover the Windows and macOS legs (`test-desktop-os`). Use it when GitHub Actions is unavailable. Outside this container, the PostgreSQL tests (`GRIDFLOW_TEST_PG_URL`) need a user that may create databases and roles (`CREATEDB` and `CREATEROLE`; a superuser such as the Docker `gridflow` user has both): `migrate.rs` signs in to its target as a throwaway role. When you are done, `docker compose -f docker-compose.ci.yml down` stops the database; add `-v` to also drop the cached volumes (build output, dependencies, sqlx-cli and the Rust toolchain, which is installed again on the next run, so that is also how you pick up a newer stable Rust).

Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

## Third-party licences

Every package, and the server's image in `/licenses`, has the full list with the text of each licence: `THIRD_PARTY_NOTICES.html`, which **About → Third-party licences** opens. `scripts/notices.sh` makes it. The parts with their own terms:

- **Inter** (font used in the reports and the Sankey diagram), version 4.1, © The Inter Project Authors, <https://github.com/rsms/inter>. Licensed under the [SIL Open Font License 1.1](assets/fonts/OFL.txt). The bundled files, their source and checksums are listed in [assets/fonts/README.md](assets/fonts/README.md).
- **Swagger UI** (the interactive API documentation at `/docs`, compiled into the program so it works without internet), version 5.32.6, © 2020-2021 SmartBear Software Inc., <https://github.com/swagger-api/swagger-ui>. Licensed under the [Apache License 2.0](LICENSE-APACHE). It is packaged by the `utoipa-swagger-ui` crates (MIT OR Apache-2.0).
- **Slint** (the toolkit that draws the desktop app), version 1.19.1, © SixtyFPS GmbH, <https://slint.dev>. Slint is offered under GPL-3.0, the Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0, or a commercial licence; GridFlow uses it under the **royalty-free licence**, whose condition is the attribution: the app's **About** window shows Slint's `AboutSlint` ("Made with Slint") widget. The licence does not cover embedded systems. GridFlow's own code stays MIT OR Apache-2.0.
- **libfuse** (inside the AppImage runtime, the small program at the start of the AppImage; no other package has it), version 3.15.0, <https://github.com/libfuse/libfuse>. Licensed under the GNU LGPL 2.1; the notices have its text and the links to its source.
