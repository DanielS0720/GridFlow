# Changelog

All notable changes to GridFlow are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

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
