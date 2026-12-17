# AGENTS.md

Rules for any AI agent (Claude Code, Codex, others) working on GridFlow. Read this whole file before doing anything.

## What GridFlow is

Open-source business accounting tool: sales, purchases, expenses, inventory (FIFO + specific identification), production, fixed assets, and corporate-style reports with Sankey diagrams. Rust workspace: an Axum REST API plus a native Slint desktop app. SQLite (local) or PostgreSQL (server). License: MIT OR Apache-2.0.

## Sources of truth

1. `docs/superpowers/specs/2026-12-16-gridflow-design.md`: the approved design (Spanish). It wins over everything else.
2. `docs/superpowers/plans/`: one implementation plan per phase. The current phase is the newest plan with unchecked steps.
3. This file: how to work.

If the spec and a plan disagree, stop and ask the owner.

`docs/ROADMAP.md` is a derived visual overview for the owner (phases, task status, pending owner decisions). It is not a source of truth: the plan checkboxes win. Keep it current.

## The loop

Repeat until a stop condition (below) is hit:

1. `git checkout develop && git pull`.
2. Open the current phase plan and find the **next task**: the first task with unchecked steps.
3. Create the branch `feature/p<phase>-t<NN>-<slug>` from `develop` (e.g. `feature/p1-t02-money`).
4. Do the task exactly as its steps say, test-first (TDD). Do not add features the plan does not ask for.
5. Tick the task's checkboxes in the plan file in the same branch, and mark the task done in `docs/ROADMAP.md`.
6. Verify locally:
   - `cargo fmt --all --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - Once `docker-compose.ci.yml` exists, `docker compose -f docker-compose.ci.yml run --rm ci` is the full local CI.
7. Push and open a PR to `develop` (`gh pr create --base develop`), then add the PR link to the task's row in `docs/ROADMAP.md` with a follow-up commit on the branch.
8. **Review:** an independent reviewer agent, which did not write the code, reviews the PR diff against the task and the spec. It posts its verdict as a PR comment that starts with `Review: APPROVED` or `Review: CHANGES REQUESTED`, followed by findings. Fix the findings and repeat until approved.
9. **Merge gate:** merge only when the review is approved **and** CI is green. If GitHub Actions is unavailable (quota exhausted), the local Docker CI from step 6 passing is the gate; say so in the PR. Merge with `gh pr merge --merge --delete-branch` (or `--auto` once required checks exist).
10. Go back to step 1.

## Hard rules

- **Never** push to, merge into, or open release PRs against `main`. **Never** create tags or releases. Releases are the owner's.
- **Never** commit directly to `develop`; always branch + PR.
- **Never** skip hooks, disable tests, or weaken assertions to make something pass.
- Money is **never** a float: integers in minor units, rates with 6 implied decimals, `rust_decimal` for intermediate math, rounding half away from zero (spec §7.1).
- No secrets in the repo.

## Stop and ask the owner when

- A software-architecture decision is not already settled in the spec or the plan. **Every architecture decision belongs to the owner.**
- The same failure persists after 3 fix attempts.
- The spec and the plan disagree, or a plan step is impossible as written.
- A phase is complete. The next phase plan is written only after the previous phase is merged, and the owner must approve it before the loop runs it.

## Working with the owner

- Talk to the owner in **Spanish**.
- For each decision: present 2–3 options with trade-offs (✅/❌) and a recommendation.
- Explain any concept the owner may not know, in plain words and with an example.
- Research before domain decisions (e.g. Mexican accounting rules: NIF, LISR, LIVA) and cite sources.
- Low-level and security best practices may be decided by the agent, but must be stated so the owner can veto them.

## Conventions

- Code, identifiers, comments, commit messages, API docs and API error messages: **English**.
- Conventional Commits (`feat(core): …`, `fix(api): …`, `docs: …`, `ci: …`).
- Branches: `feature/*` → `develop`. Releases: `develop` → `main` + tag `vX.Y.Z`, then merge `main` back into `develop` (owner only). Hotfixes: `hotfix/*` from `main`, merged into `main` and `develop`.
- **E2E test files contain no comments** and are kept lean. The whole test run must finish in **under 15 minutes**; CI jobs use `timeout-minutes: 15`.
- **CI costs nothing:** the owner will not pay for extra GitHub Actions quota. The local Docker CI is the fallback.

## Environment prerequisites

- Rust via rustup (stable).
- `sqlx-cli` (`cargo install sqlx-cli --no-default-features --features sqlite,postgres,rustls`).
- Docker running (PostgreSQL tests and local CI).
- `gh` authenticated to GitHub.

## Starting the loop

The owner starts it with a message like:

> Read AGENTS.md and the current phase plan, then run the loop with per-task review.
