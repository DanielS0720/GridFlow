# Changelog

All notable changes to GridFlow are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [0.3.0] - Unreleased

GridFlow is now a desktop app with reports and production, with installers for
Windows, macOS and Linux and a guide to run its server.

### Upgrade notes

- **The app and the server must both be 0.3.** Before 1.0, the first two
  numbers must match. Update the server first, and then the apps.
- **The database moves to schema 13** the first time that 0.3.0 opens it, and
  0.2.0 cannot open it afterwards. A SQLite file is copied by itself before
  that. **With PostgreSQL nothing is copied: make a backup with `pg_dump`
  before you update the server** (see `docs/DEPLOYMENT.md`).
- A new server without a business asks for the setup code that it writes in its
  log. A server that already has a business does not.
- Behind a proxy, set `GRIDFLOW_TRUSTED_PROXIES`, or every user shares one
  limit of failed sign-ins.
- For programs that use the API: dates are checked more strictly (goods cannot
  leave before they came in, nor a settlement come before its document), and
  the list of operations comes in pages.

### Added

- **Phase 3 — Reports:** income statement with comparatives, expenses, sales,
  VAT, inventory, receivables, payables, money accounts and fixed assets, as
  JSON and PDF, and all of them in one PDF package; a Sankey diagram of the
  income statement as SVG and PNG; the logo and colours of the business; the
  fiscal year, Mexican tax regimes and an estimate of the income tax (ISR);
  reports in Spanish and English.
- **Phase 4 — Desktop app:** a native app in Spanish and English, with the
  books on the computer or on a server; a dashboard with an interactive Sankey;
  screens for everything the API does, with help for each accounting concept;
  backups of a SQLite file; the list of open sessions, which can be closed; and
  moving a local business to PostgreSQL, also with
  `gridflow-api migrate-to-postgres`.
- **Phase 5 — Production:** recipes and production orders that turn raw
  materials into finished goods at their real cost, with normal and abnormal
  waste; conversion between kg and g and between L and mL.
- **Phase 6 — Distribution:**
  - Installers: `.msi` for Windows, `.dmg` for Macs with Apple Silicon and
    Intel, `.deb` and AppImage for Linux, and a recipe for the AUR. They are not
    signed by Microsoft or Apple: `docs/INSTALLING.md` tells how to open them.
  - The app tells about new versions, and on Windows, macOS and AppImage it
    updates itself. It accepts only updates with the signature of the project.
  - The server as a Docker image and as a program for Linux (x64 and ARM), with
    a Compose file that adds HTTPS and PostgreSQL, and a guide.
  - Sending an operation twice records it once (`Idempotency-Key`), so the app
    can try again after a lost connection.
  - The cost of what is left of the opening inventory can be corrected without
    changing earlier sales or reports.
  - Closing the app asks first if something typed is not recorded, also with
    Cmd+Q, the Dock and the end of the session on a Mac.
  - Each version has short notes in Spanish and English, which the app shows
    before updating.
  - `gridflow-api healthcheck`, and a clean stop on `docker stop`.

### Changed

- `/docs` shows Swagger UI, which comes inside the program and needs no
  internet.
- Forms keep what was typed when the session expires or another operation is
  corrected.
- The log of the app is cut at 5 MB, and one older file is kept. It names the
  automatic backup without its folder.
- A backup download that the other side stops reading for 5 minutes ends, so
  that it does not hold up other backups. A slow one that keeps advancing, at about
  5 KB per second or more, finishes.
- Codes and names of products do not tell upper from lower case, and the serial
  number of a returned or written-off unit can be used again.

### Fixed

- A sale or another exit dated before a purchase discount, but recorded after
  it, took the discounted cost, and the days in between showed value without
  goods. It now takes other goods or is refused. Books that already have such a
  sale are not changed: cancel it and record it again.

### Security

- Copies of the database that a backup left half done, when the server was
  stopped, are deleted when it starts again.
- Failed sign-ins are limited by address and by user (`429`).
- A stranger cannot create the business on a new server without its setup code.

## [0.2.0] - 2026-12-17

First release. The REST API and both storage engines are usable; the desktop
app and reports arrive in later phases.

### Added

- **Phase 1 — Foundations:** money in integer minor units, currencies and
  exchange rates, VAT, an internal double-entry ledger, SQLite and PostgreSQL
  stores with migrations and a pre-migration SQLite backup, the Axum API with
  first-run setup, login, sessions, users and roles, OpenAPI docs, and CI
  (GitHub Actions plus a local Docker fallback).
- **Phase 2 — Buy and sell:** categories, contacts, money accounts and
  products; purchases, sales and expenses on cash or credit; collections and
  payments with foreign-exchange differences; transfers and owner
  contributions/withdrawals; suggested Banxico exchange rates; FIFO and
  specific-identification (serial) inventory with adjustments; customer and
  supplier returns and discounts; cancellation of any operation; fixed assets
  with monthly depreciation and disposal; opening balances; monthly period
  close; owner password recovery (`gridflow-api reset-owner`) and password
  reset by an owner.
