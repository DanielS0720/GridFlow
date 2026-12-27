# Phase 6 deferred minors (final fix wave)
- T1: roadmap row of the Phase 6 decisions could mention the 13 agent decisions (T21).
- T3-1: the 18 recording routes: 409 texts lack idempotency_key_reused; Idempotency-Replayed not declared as a response header.
- T3-2: every_recording_route_documents_the_header should check against an explicit list of non-recording POSTs (do in T5).
- T3-3: no test for an oversized body with a key (extract.rs Recording).
- T3-4: PostingContext::depreciation_ids is a disposal-only public field; pass it to a finish variant.
- T4-M3: a refused connection shows 'No supimos si se registró' and loses the connection hint.
- T5: purchase discounts may leave a past date wrong when dated after backdated exits (pre-existing, read in code, not reproduced). Verify before the phase closes.
- T6: scripts/sqlx-check.sh fails for SQLite in Git Bash because of the /c/... path (works with SQLX_CHECK_SQLITE_FILE).
- T6: doubled blank lines between the last three .po entries.

## Task 9 (PR #142)
- `crates/api/src/migrate.rs` `compare_reports`: a lock timeout after the commit shows PostgreSQL's raw text; map it to TargetInUse.
- `crates/api/src/migrate.rs` test `errors_after_the_commit_say_the_rows_stay`: add a TargetInUse case.
- `crates/api/src/routes/backup.rs` `TempArea::drop`: on Windows a stop during a long copy may leave a partial database copy in the temp folder; clear old TEMP_DIR_PREFIX directories at start-up.
- Backup stall limit (a connected client that stops reading blocks other backups): owner decision, put it in the final report.

## Task 10 (PR #143)
- Both guides, SQLite "Restore": "go back if the server does not answer" also applies after `Restored`; move it next to "Sign in with the app and check the books".

## Task 11 (PR #144)
- Accepted, no action: log size check and rename are not atomic between two processes; a self-check temp folder that cannot be deleted is only reported on stderr.

## Task 13 (PR #146)
- `crates/desktop/src/controller/mod.rs` `refresh_doubt_toast`: also call it when a form or a cancellation gets its answer, and in `assets.rs` `asset_correction_waits`; today the reminder can keep naming a form already recorded until the next navigation.
- Owner decision for the final report: keep open catalog forms (product, contact, account, category) on expiry too? Spec §18 item 59 says "conservar lo escrito"; the plan covered operations only.

## Task 14 (PR #147)
- `crates/desktop/src/update/mod.rs` `install_kind`: a copy started through a junction in a shared folder could be pointed elsewhere after the check (very unlikely); possible fix and its risks are in the PR comment.
- T21 guide: on Windows a copy outside the user's own folder only gets the notice.

## Seen in the Task 15 screenshots
- Inventory adjustments: the "?" help button beside the date is stretched (about 110x50) next to the now-labelled date field. Check the same row on every screen that puts "?" beside a DateField or a FormField (T11's label may have caused it). Fix in the Task 15 round if there is one.

## Task 15 (PR #148)
- `crates/desktop/ui/app.slint` `names-forms`: closing the panel leaves `waits`/`losses` set, so the 300 ms timer keeps running; also require `Updates.open` or the "Actualiza la app" screen, and recheck when the panel opens.
- DONE in T15: the T13 toast minor and the stretched "?" button.
- T16: packaging/about.hbs:57, include the LPPL and MPL 1.1 texts, now only linked.
- T16: controller/mod.rs test a_late_answer_does_not_break_the_end_of_the_program: give the child a time limit and kill it; check something the child prints (a filter that matches no test also exits 0).
- T16: bridge.rs comment on `end`: "abort or hang".
- T16: test-windows.ps1 catch: print the original error before reading the log.
- T16: plan line 557, build time should say 20 to 28 minutes (do it in the T17 branch).
- MUST FIX (macOS, older): Cmd+Q, Quit in the Dock and logout skip close_requested and Controller::finish (muda terminate:, winit 0.30.13 has no applicationShouldTerminate:). See the PR #150 review.
- T20: try a smaller entitlements file than Velopack's default (packaging/build-macos.sh:116).
