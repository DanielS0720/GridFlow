# The GridFlow API

Leer en español: [es/API.md](es/API.md)

`gridflow-api` is the server of GridFlow: a REST API over SQLite or PostgreSQL. The desktop app in local mode has it inside, so this page is for whoever runs a server, writes a program that talks to it, or works on GridFlow. To put it on the internet, with HTTPS, follow the [server guide](DEPLOYMENT.md).

- [Run the API locally](#run-the-api-locally)
- [What the API can do](#what-the-api-can-do)
- [Reports](#reports)
- [Backups](#backups)
- [Moving from local to a server](#moving-from-local-to-a-server)
- [Forgot the owner password](#forgot-the-owner-password)
- [Exchange-rate suggestions (Banxico)](#exchange-rate-suggestions-banxico)

## Run the API locally

```sh
cargo run -p gridflow-api
```

Then open <http://127.0.0.1:8080/docs> for the interactive API documentation (Swagger UI, built into the program, so it works without internet). By default the API stores its data in `gridflow.db` (SQLite) in the current directory; set `GRIDFLOW_DATABASE_URL` to a `postgres://` URL to use PostgreSQL and `GRIDFLOW_BIND` to change the address.

**Setup code.** While the database has no business, the server writes a setup code (`XXXX-XXXX-XXXX`) in its log (here, the terminal) each time it starts. Whoever creates the business must type it: the app asks for it, and `POST /api/v1/setup` takes it as `setup_code`. So a stranger who finds the server first cannot become its owner. Each start makes a new code. It is best to leave `GRIDFLOW_SETUP_CODE` empty, so that the server makes the code. To set it yourself, use a random one (for example, what `openssl rand -hex 16` prints), of 12 to 64 digits and letters (no U), at least 5 of them different; with a weaker one a server without a business does not start. The code is logged as a warning, so a `RUST_LOG` that hides warnings (such as `error`) hides it too: setting the variable is then the way out. Wrong codes count in the limit of failed attempts of each address, below. The app's local mode never asks for a code, and neither does a server whose database already has a business.

`gridflow-api healthcheck` tells whether the server on this machine works (exit code 0 or 1), for Docker's `HEALTHCHECK` and the like. Ctrl-C or SIGTERM (`docker stop`, systemd) stops the server cleanly: the requests in progress have 6 seconds to end, and the whole stop takes 8 at most.

After 5 failed sign-ins in 15 minutes for one user from one address (20 from one address, 50 for one user), the server answers `429` for 15 minutes; a restart clears the count. Behind a reverse proxy, set `GRIDFLOW_TRUSTED_PROXIES` to the proxy's address (for example `172.28.0.2`; several are separated by commas). It also takes a range, but then every machine in it is believed. Without it every client seems to come from the proxy and shares its limit. List only proxies you run: the server believes the `X-Forwarded-For` they send.

## What the API can do

Through the REST API under `/api/v1`, a business can keep its buy-and-sell books and record what it makes. Every operation posts a balanced journal entry in one transaction, on SQLite and PostgreSQL, and is never edited or deleted afterwards: a mistake is fixed with a cancellation plus a new operation. Money is an integer in minor units (`150000` is 1,500.00), quantities are decimal strings with up to 3 decimals (`"12.5"`), and every endpoint is documented, with examples, at `/docs`. Reads need any signed-in user; recording needs an owner or a bookkeeper; settings, closing a period and password resets need an owner.

| Group | Endpoints |
|---|---|
| Business and users | `POST /setup`, `/auth/login`, `/auth/logout`, `/auth/me`, `/auth/sessions`, `/users`, `PUT /users/{id}/password`, `/settings`; `GET /sessions` and `DELETE /sessions/{id}` (those of every user; owners only) |
| Master data | `/categories`, `/contacts`, `/money-accounts` (with balances), `/products` (with stock; `/products/{id}/serials` for serial-numbered units) |
| Buying and selling | `POST /purchases`, `/sales`, `/expenses`, `/customer-returns`, `/supplier-returns`, `/sale-discounts`, `/purchase-discounts`, `/inventory-adjustments` |
| Production | `GET /recipes`; `GET`, `PUT` and `DELETE /products/{id}/recipe`; `POST /production-orders` (see [Production](../README.md#production)) |
| Cash and credit | `POST /collections`, `/payments` (partial, several documents at once, with the exchange difference), `/transfers`, `/owner-contributions`, `/owner-withdrawals`; `GET /open-items` (receivables and payables) |
| Fixed assets | `GET` and `POST /fixed-assets`, `POST /fixed-assets/{id}/disposal` |
| Books and periods | `POST /opening` (opening balances), `POST /opening/cost-corrections` (the right cost of what is left of them; owners only), `GET /operations` (paged with `limit` and `cursor`), `GET /operations/{id}` (lines, settlements, money movements and journal entry, and what is left of the goods of the active opening), `POST /operations/{id}/cancel`, `POST /periods/close` (posts monthly depreciation, then refuses anything dated in the closed months) |
| Exchange rates | `GET /exchange-rates/suggested` (Banxico FIX for USD; needs a token, see [Exchange-rate suggestions](#exchange-rate-suggestions-banxico)) |
| Server | `GET /health` (its version, its schema and whether there is a business), `GET /backup` (see [Backups](#backups)) |
| Reports | `GET /reports/...` as JSON, PDF, Sankey SVG and PNG, and the whole package as one PDF (see [Reports](#reports)); `/business-profile` and `/business-profile/logo` for the business details, brand colours and logo they print |

**Sending the same thing twice.** Every `POST` that records one operation, cancellations included, takes an optional header `Idempotency-Key` with a UUID that the client makes. If no answer arrives, send the same request again with the same key: the server answers with the operation that it already recorded, and `Idempotency-Replayed: true`, and never records a second one. The same key with other data, or from another user, gets `409 idempotency_key_reused`. A refused request records nothing, so its key can be used again. The app always sends the header.

Inventory is valued FIFO, or by the specific unit for serial-numbered products. A purchase discount lowers the cost of goods that are all still in stock, from its date on, and otherwise the cost of sales. Goods whose cost a discount changed cannot leave with an earlier date: the sale takes others, or gets `409 insufficient_stock_at_date`. Foreign-currency documents take the `rate` you send, and a collection or payment at another rate posts the exchange gain or loss. VAT stays pending until it is collected or paid. If no owner can sign in, see [Forgot the owner password](#forgot-the-owner-password).

The hardware-store scenario test (`crates/api/tests/scenario_hardware_store.rs`) runs a month of such a business through the HTTP API on both engines and checks that the ledger agrees with the receivables, payables, inventory and money balances. The quarter scenario test (`crates/api/tests/scenario_quarter_reports.rs`) runs a quarter, closes January, cancels a January sale in February, and checks that every report agrees with the ledger to the cent and that the closed month's reports do not change. The pastry-shop scenario test (`crates/api/tests/scenario_pastry.rs`) runs a month of production, from buying the flour to selling and throwing away cakes, and checks every cost to the cent.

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

**SQLite.** An owner can download a complete copy of the database at any time: the desktop app's **Settings → Backup and sessions → Make a backup…** button asks where to save it, and the API serves the same file at `GET /api/v1/backup` (`?lang=es|en` picks the language of the file name, which defaults to the report language). The copy is named `gridflow-respaldo-YYYY-MM-DD.db` / `gridflow-backup-YYYY-MM-DD.db`, is one consistent snapshot even while other users keep recording operations, and opens in GridFlow as it is: to restore it, stop the server and point `GRIDFLOW_DATABASE_URL` at the file (or copy it over the old one). Only owners can download it (others get `403 forbidden`), because it holds every record, user names and password hashes included: keep it somewhere safe. The server writes it to a private temporary directory, streams it and deletes it right away; it is never cached. One backup is made at a time: a second one waits up to 10 seconds and then gets `503 server_busy`. A download may take as long as it needs while it keeps advancing, at about 5 KB per second or more. If the client takes nothing for 5 minutes, the server gives it up and the next backup can start; the client gets less than `Content-Length` and a closed connection when it reads again.

```sh
curl -fH "Authorization: Bearer $TOKEN" -o gridflow-backup.db http://127.0.0.1:8080/api/v1/backup
```

**PostgreSQL.** A server that keeps its data in PostgreSQL answers `409 backup_not_supported`: back it up with PostgreSQL's own tools, for example `pg_dump -Fc -d "$GRIDFLOW_DATABASE_URL" -f gridflow.dump`, and restore it into an empty database with `pg_restore -d <url> gridflow.dump`.

## Moving from local to a server

To put GridFlow on a server with Docker and HTTPS, step by step and with this move included, see the [server guide](DEPLOYMENT.md).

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
