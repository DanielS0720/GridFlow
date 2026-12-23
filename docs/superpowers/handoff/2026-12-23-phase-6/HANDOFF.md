# Phase 6: handoff (2026-12-23)

The owner stops using the computer where the loop ran. This folder has what was only there: the notes of the git-ignored `.superpowers/sdd/2026-12-22-phase-6-distribution/` workspace and the loop's scripts. All the code was already on GitHub.

## Where Phase 6 stands

- Tasks 1 to 16 of 21 are merged to `develop` (last: PR #149, merge e480f91). Linux, Windows and macOS are green there.
- **Task 17 (macOS disk images) is open in PR #150**, branch `feature/p6-t17-macos-image`, head 2cc9181. The review is APPROVED with 3 minors.
- Tasks 18 to 21, the final whole-branch review and its fix wave are not started.
- The roadmap row of Task 17 already says ✅, as the rules ask, but the task is not merged.

### Task 17: what is left

1. CI, run 51453227930, when this was written:
   - `macos-build (arm64)` passed in 14m51s. Velopack packs with a local signature, so decision D7's fallback is not needed for packing.
   - `macos-build (x64)` never got a machine from GitHub and was cancelled after 15 minutes. It is not a failure of the code: rerun it (`gh run rerun <run> --failed`). `macos-test (x64)` failed only because that image did not exist.
   - `macos-test (arm64)` and `windows` had not finished.
2. Both `macos-build` and both `macos-test` jobs must be green before the merge. The repository only requires `lint` and `test-linux`, so do not use `--auto`.
3. In the next commit of the branch: check the minimum macOS (`vtool -show-build`) and the linked libraries (`otool -L`) in `test-macos.sh`; use `git -c core.quotePath=false diff` in the `changes` job; tick plan steps 2 to 4 with the measured times.

## Owner decisions

Decided on 2026-12-23:
- 1A: updates always download the full signed package. 2A: the update key is Ed25519. Both are in the spec.
- **Ask before closing the app when something typed is not saved, and only then.** Not built, and not in the spec or the plan yet. Today no way of closing asks. Build it together with the Cmd+Q fix below, and add it to spec section 18.

Not answered yet; ask again:
1. **Blocks the first release.** `hypher` 0.1.8, which the PDF engine uses, contains Slovak hyphenation patterns that are only GPL-2.0 or later. A (recommended): a patched copy without Slovak. B: ask its authors and wait. C: accept it.
2. The name that Windows shows. A (recommended, in use): `GridFlow App`. B: `GridFlow`, which means editing the `.msi` after it is made. With the title `GridFlow`, Velopack's uninstaller would delete the user's books.
3. Whether to delete `docs/superpowers/handoff/2026-12-19-phase-4-fix-wave/`.
4. The accountant's answer on which FIX exchange rate to use.

## Must be done before the phase closes

- **macOS:** Cmd+Q, Quit in the Dock and logging out end the app without `close_requested` and `Controller::finish`. Confirmed in the code, not run. The PR #150 review has the cause and a possible fix.
- **Purchase discounts** may leave a past date wrong when they are dated after backdated exits. Read in the code, not reproduced: verify it, and tell the owner if it is real.
- The rest of `deferred.md`, in the single fix wave after the final review.
- **Time:** the Windows package job took 20 to 28 of its 30 minutes. It follows the speed of GitHub's machines. The limit is never raised: Task 19 must shorten the build (proposal in `task-17-report.md`).

## Tell the owner in the final report

- Rulings R12, R15, R16, R19, R20, R21 and R22 in `ledger.md`, and the policy for jobs that get no machine (R9).
- Everything marked TELL OWNER, OWNER or FINAL REPORT in `ledger.md`.
- The steps that only the owner does: create the update key (`minisign -G -E`) and keep the private half out of the repository, any chat and any agent; add the secrets; merge `develop` to `main`; tag `v0.3.0`; publish; make the GHCR package public after the first push; the logo; the AUR account.

## Files here

| File | What it is |
|---|---|
| `ledger.md` | Status per task, rulings R5 to R22, notes for later tasks |
| `preflight.md` | Conflict scan and rulings R1 to R4 |
| `deferred.md` | Minor findings for the final fix wave |
| `implementer-rules.md`, `reviewer-rules.md` | What each subagent reads first |
| `task-16-report.md`, `task-17-report.md` | Packaging facts that Tasks 18 to 20 need |
| `scripts/` | The loop's helpers: open a PR, wait for CI, merge and start the next task |

`<repo>` and `<scratch>` stand for folders of the old computer. Set them again before using the scripts. `pr6.sh` and `merge-next6.sh` do not run until then, and they also call scripts of the Superpowers plugin 7.0.2 (`subagent-driven-development`): install it, or correct its path. The session link in the scripts and the rules belongs to the old session: use the new one's. Agents named in the ledger no longer exist, so start new ones. Run only one CI watcher per pull request.

## How to resume

1. Set up the computer as `AGENTS.md` says (rustup, sqlx-cli, Docker, `gh` signed in), and start a PostgreSQL for the tests.
2. `git clone` and stay on `develop`. If this folder is not there, PR #151 is not merged yet: merge it, or switch to `docs/p6-handoff`.
3. Copy the notes to `.superpowers/sdd/2026-12-22-phase-6-distribution/` (`ledger.md` becomes `progress.md`) **before** changing branch: the Task 17 branch does not have this folder. Then `git switch feature/p6-t17-macos-image`.
4. Finish Task 17 as above, then go on with Task 18.
5. Never run `packaging/test-windows.ps1` or `packaging/test-macos.sh` on a person's computer.
6. Delete this folder when Phase 6 closes.

A message that starts it: "Read AGENTS.md and docs/superpowers/handoff/2026-12-23-phase-6/HANDOFF.md, then continue the Phase 6 loop."
