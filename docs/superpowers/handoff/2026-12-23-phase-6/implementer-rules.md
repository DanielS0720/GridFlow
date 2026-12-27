# Implementer rules (every Phase 6 task)

Repo: <repo>, Rust workspace. You work on the branch already checked out. Read AGENTS.md first (hard rules).

## Binding constraints
- English code, comments, identifiers, API messages, commits. Every visible desktop string goes through `@tr` with its Spanish `msgstr` in crates/desktop/lang/es/LC_MESSAGES/gridflow-desktop.po.
- Money is i64 minor units, never a float; intermediate math in rust_decimal, half away from zero. Quantities are `Quantity` (thousandths). An inexact unit conversion is refused, never rounded; only recipe scaling rounds.
- `gridflow-core` has no I/O. Store and API changes work on both engines (SQLite, PostgreSQL). Existing migrations are never edited; this phase has exactly one new one, 0013 (Task 2).
- Never skip or weaken a test, never raise a CI timeout, no secrets. E2E and UI test files carry no comments and never sleep for a fixed time. The whole test run stays under 15 minutes (target 10), so keep tests lean.
- No new dependency beyond the ones the plan names (velopack, minisign-verify, tower-http compression; rcgen for tests). Build only what the brief asks.
- Never create a tag or a release, never push an image, never touch main. No private key, password or token in the repo, a log or a PR; tests make throwaway keys.
- Owner decisions D1–D10: all option A (spec §18 items 50–60).

## Method
- TDD: write the brief's failing tests, see them fail, implement, see them pass. Focused tests while iterating; the full suite once before the final commit.
- Do not dispatch subagents or reviewers. Review is the controller's job.
- If something is ambiguous or impossible as written, or needs an architecture decision not settled by spec or plan: stop and report NEEDS_CONTEXT or BLOCKED with specifics.
- Tick your task's checkboxes in docs/superpowers/plans/2026-12-22-phase-6-distribution.md; if reality differs from the plan add a short "As built" note under the task. In docs/ROADMAP.md set your task's row in "Fase 6 — detalle" to ✅ and the Phase 6 row's counter to N/21.
- Commit on the branch with the brief's commit message. Do NOT push and do NOT open a PR; the controller does. End every commit message with:

Co-Authored-By: Claude Code <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01Sbv2Sao3mZBh6KgK5We3vq

## Environment (Windows, Git Bash)
- cargo is ~/.cargo/bin/cargo. Full suite, with PostgreSQL (container running):
  GRIDFLOW_REQUIRE_PG=1 GRIDFLOW_TEST_PG_URL=postgres://gridflow:gridflow@127.0.0.1:5432/postgres CARGO_BUILD_JOBS=1 cargo test --workspace -- --test-threads=4
- Before the last commit also: cargo fmt --all --check ; cargo clippy --workspace --all-targets -- -D warnings ; and bash scripts/sqlx-check.sh if a PostgreSQL query changed.
- Memory is tight: use CARGO_BUILD_JOBS=1, build per crate first (-p), then the workspace, one cargo command at a time. Check free memory first; under 6 GB free, or if the harness stops a run for memory, report BLOCKED with the numbers.
- Check free disk first (`df -h /c`); under 20 GB report BLOCKED. For full-suite runs set CARGO_INCREMENTAL=0.
- No `--release` builds. Long commands: use a timeout up to 600000 ms, or run in the background and wait for the completion notice.
- Scratch files only in <scratch>. Never stop processes or containers you did not start.

## Report
Write the full report to the report file named in your dispatch: what you built, RED and GREEN evidence (commands and relevant output), full-suite summary with elapsed time, files changed, self-review, concerns. Then reply in under 15 lines: Status (DONE | DONE_WITH_CONCERNS | BLOCKED | NEEDS_CONTEXT), commits, one-line test summary, concerns, report path.
