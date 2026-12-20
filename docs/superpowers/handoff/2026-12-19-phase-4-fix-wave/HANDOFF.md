# Phase 4 fix wave: handoff (2026-12-19)

Work paused by the owner at the end of the week. This folder carries everything needed to finish Phase 4 on another machine. The originals lived in the git-ignored `.superpowers/sdd/2026-12-18-phase-4-desktop/` workspace.

## Where Phase 4 stands

- Tasks 1–34 are merged to `develop` (last: PR #109, merge 889bf33).
- The final whole-branch review is done: `final-review.md` (0 Critical, 1 Important, 16 Minor; triage table and CI proposals inside).
- The single fix wave is done on this branch (`feature/p4-final-review`): built and tested on Windows and in the Docker CI (Linux), not yet reviewed or run on GitHub.
- Phase 4 is ✅ in `docs/ROADMAP.md` on this branch; it reaches `develop` when the branch merges.

## Files here

| File | What it is |
|---|---|
| `final-review.md` | Final whole-branch review: phase-done checklist, findings, triage (MUST-FIX-NOW / CAN-WAIT / DROP), CI proposals P1–P6 |
| `ledger.md` | SDD ledger: per-task status, rulings, owner decisions, deferred minors, carries |
| `preflight.md` | Pre-flight conflict scan and rulings F1–F36 |

## Fix-wave items: status (2026-12-20)

The fix wave is finished on this branch. The WIP commit was checked item by item, then replaced by clean commits (`ci:`, `fix(desktop):`, `docs:`). Full details, test evidence and the vetoable decisions are in the controller's report (`.superpowers/sdd/2026-12-18-phase-4-desktop/fix-wave-report.md`, git-ignored). No PR is open yet, and no re-review has run.

| Item | Scope | Status |
|---|---|---|
| I1 | Windows `test-desktop-os` never finishes (P1–P6; never raise `timeout-minutes`) | Done. WIP kept, then fixed: the OS legs moved to `.github/workflows/desktop-os.yml` (P1 crates only, P2 build 10 min + run 3 min within the job's 15, `cache-on-failure`, P6 path filter now also has `Cargo.toml` and `ci.yml`). P3 `line-tables-only` in `ci.yml`, `desktop-os.yml` and `docker-compose.ci.yml`. P4 in `scripts/ci.sh` (no examples; doctests separate). P5 `rust-lld` **dropped**: it could not be verified on GitHub runners. Not yet run on GitHub |
| M1 | Keep window shown while restart / move / switch runs | Done. WIP kept (close button and `quit` hold the window, toast `wait_to_close`, window closes when the restart ends). Test fixed (it needs a tall window to reach the token field) |
| M2 | Clear PG URL and Banxico token from Slint properties on leave / early returns | Done. WIP kept; test fixed as for M1 |
| M3 | Unposted correction overwritten by the next staged one | Done. WIP kept: a new correction is blocked while one is pending, with a notice and "Go to the corrected form" |
| M4 | Misleading "note the serials down" text in Corregir | Done. WIP wording redone: it said no screen lists serials, but Products → "Serial numbers" does |
| M5 | Scenario hover waits for the tooltip title to change | Done. WIP kept (title cleared before each hover, then waited for) |
| M12 | Docs wording and Phase 4 ✅ | Done: spec items 21 and 37, ROADMAP (D1-A note, CI row, mimalloc +9 to +36 MB, Phase 4 ✅), README Windows `data\` and `config\` (checked against `directories` 6.0), plan T34 "As built", `store-sqlite` pool doc |
| M13 | Opening wizard: suggested rate must never overwrite a typed one (§7.2) | Done: `rate-typed` flag on the money and open-item lines; WIP test kept |
| Extra | `measure-desktop.sh` empty VmRSS; `.ps1` `ValidateRange(1,3600)`; backup footer "saving" after the path; move test hashes SQLite | Done (the footer part was already in the WIP) |

Everything else in the triage table is CAN-WAIT (Phase 5 candidates) or DROP.

## Owner decisions recorded this week

- D9-A: software renderer by default, FemtoVG opt-in ("Aceleración por GPU"). Spec §18 item 37.
- Q3: only owners change passwords, their own included. Confirmed 2026-12-19.

## How to resume

1. Set up the machine per `AGENTS.md` (rustup stable, sqlx-cli, Docker, `gh` auth). Start PostgreSQL for tests.
2. `git fetch && git switch feature/p4-final-review`.
3. Rebase on `develop` if it moved.
4. Run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (with `GRIDFLOW_REQUIRE_PG=1` and `GRIDFLOW_TEST_PG_URL`) and `docker compose -f docker-compose.ci.yml run --rm ci`.
5. Open a PR to `develop`, and check that the Windows and macOS legs finish under 15 minutes.
6. Get one scoped independent re-review of the fix range, then merge.
7. Report Phase 4 complete to the owner. Include the rulings in `ledger.md` and `preflight.md`, the vetoable decisions, and the Phase 5 candidates from `final-review.md`. Then delete this handoff folder.
