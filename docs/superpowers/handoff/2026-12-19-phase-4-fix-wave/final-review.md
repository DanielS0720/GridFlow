# Phase 4 final whole-branch review

- Range: `853f288..889bf33` (branch `feature/p4-final-review`, identical to `develop`), 127 commits, 216 files, +63 001 / −1 863.
- Reviewer: independent final reviewer, read-only. Method: superpowers `requesting-code-review/code-reviewer.md`.
- Passes: (1) plan, spec §7/§8.4/§9/§11/§16–§18, ledger and preflight; (2) the shared controller core (`controller/mod.rs`) and every path that stops or restarts the embedded API (`settings.rs`, `maintenance.rs`, `my_account.rs`, `main.rs`, `lib.rs`); (3) a sweep of every controller for role gates, `busy`/`restarting` guards, secret handling, money parsing and rate suggestions; (4) the i18n test and the `.po` file; (5) CI workflow, Docker CI and the GitHub run logs of the last develop runs (`50566023629`, `50570098347`). The 3.1 MB diff was not read whole. The code was read by area.
- I did not run the test suite. The CI evidence comes from the GitHub run logs.

## Verdict

**FIX WAVE NEEDED.** No Critical findings. One Important finding (the Windows CI leg has never finished a test run in Phase 4). Fourteen Minor findings, seven of them tagged MUST-FIX-NOW because they are cheap and touch secrets, typed data, a misleading UI text, a flaky test or the docs the owner reads. The code itself is in good shape. The cross-feature machinery is more consistent than a 34-task phase usually gets.

## Strengths

- **One write lock, used everywhere.** Every write action (posts, saves, user changes, session closes, backup, move, switch, change of mode, refresh, sign-in, sign-out) checks `app.get_busy()` before it starts and sets it. Loads never set it. Results from an older shell leave it alone ("whatever replaced the session owns it now", `mod.rs:569`). I looked for two writes that could overlap through navigation and found none.
- **Stale-answer protection is uniform.** A connect `generation` and a `shell_generation` cover the whole app, and each screen has its own `generation`. Every callback I read checks `is_current(shell)` and its screen counter before it touches the window.
- **The embedded API's lifecycle holds up under shutdown.** Every restart (`save_token`, `move_from_tab`, `switch_from_tab`, `change_mode_from_panel`) pushes its handle into `connecting`. `shutdown` sets `closing`, waits for those handles, then stops whatever backend is left (`mod.rs:796-816`). `store_backend`, `keep_switch` and `hand_back` stop a server that arrives after `closing`. No server outlives the data-folder lock.
- **Secrets are handled well.**
  - `SetupForm`, `UserForm`, `PasswordResetForm`, `MoveForm`, `BanxicoConfig`, `ApiClient` and `MemoryStore` all have Debug impls that redact secrets.
  - `SecretError` uses keyring's `Display`, never its `Debug` (`secrets.rs:36-41`).
  - Token fields are emptied the moment they are read (`settings.rs:1371`, `maintenance.rs:694`).
  - Prefs keep only the normalised remote URL (`mod.rs:245-249`).
  - `reqwest` never follows redirects (`client/src/lib.rs:84`).
  - Every `SessionEnded` path deletes the stored token only if it is still the token that was used (`resolve_error`, `forget_session`).
- **Role gates are applied in three layers.**
  - The menu comes from `screens_for(role)`.
  - Every write action checks `can_write`/`can_administer` again in the controller (sweep: assets ×3, catalogs ×3, documents ×3, settlements, operations ×2, settings ×5, users via `may_act` ×5, maintenance ×4).
  - The API remains the authority.
  - Settings and the maintenance tab load only for `can_administer(session.user.role)`, read from the session, not from the window.
- **Money stays in integers in the app.**
  - No `f32`/`f64` appears on any money path (`f32` appears only for pixels and the progress bar).
  - Amounts go through `gridflow_core::parse_amount` and rates through `ExchangeRate::parse`.
  - The app does no money arithmetic. Totals come from the API.
  - `RateGuard` is used by documents, settlements and fixed assets, and every rate edit calls `typed()`.
- **i18n is complete.**
  - The `.po` file has 0 fuzzy and 0 empty entries.
  - The `po_translates_every_tr_string` test covers every `@tr`.
  - The only literal UI strings are "GridFlow" and two URL placeholders.
  - Rust builds no user-visible English text (it sends codes, and `Messages` translates them).
- **D9-A is implemented cleanly.** `renderer_choice` puts the environment variable first, then the preference, then software by default. The default is tested (`lib.rs:177-186`). The relaunch-on-no-OpenGL path runs only in FemtoVG mode.

## Phase 4 done-when checklist

| # | Bullet | Status | Evidence |
|---|--------|--------|----------|
| 1 | Tasks 1–34 merged to `develop`, with green `lint` and `test-linux` (Windows and macOS non-blocking) | **Met** | ROADMAP T1–T34 ✅ with PRs #76–#109. Plan: 0 unchecked steps. Run `50566023629` (T33 merge): lint ✅ 2m10s, test-linux ✅ 9m31s, macOS ✅ 7m55s, Windows cancelled at 15m. Run `50570098347` (#109) was still running at review time. |
| 2 | D1–D9 and the open questions recorded in spec §18 | **Met** | §18 items 21–37: D1 → 21 (+37), D2 → 22, D3 → 23, D4 → 24, D5 → 25, D6 → 26, D7 → 27, D8 → 28, D9 → 29 (+37), agent decisions → 30, Q1 → 31, Q2 → 32, Q3 → 33, Q4 → 34, window → 35, "Mi cuenta" → 36. Wording minors in M12. |
| 3 | Owner backs up from the app and the API; owner sees and closes every session; every role manages its own sessions in "Mi cuenta"; non-owners can do neither | **Met** | `maintenance.rs:593` (`backup_from_tab`, gated by `can_administer`), client `admin.rs` (600 s), `api/src/routes/backup.rs`, `maintenance.rs:474/530`, `my_account.rs:240/300`. Tests: `controllers/maintenance.rs`, `controllers/my_account.rs`, `api/tests/sessions_admin.rs`, scenario step 9. |
| 4 | Local database moved to empty PostgreSQL by command or app, identical reports | **Met** (stop point not hit) | `store-postgres/src/transfer.rs`, `api/src/migrate.rs`, `api/tests/migrate.rs` (`source_file_is_untouched`, SHA-256), app: `maintenance.rs:230` / `move_from_tab`. |
| 5 | Local: first start to sale, dashboard Sankey and PDF without a terminal. Remote over HTTPS with clear incompatible/unreachable messages | **Met** | Scenario `tests/ui/scenario.rs` steps 1–10. `controllers/startup.rs:202/226` (incompatible, unreachable). `client/tests/auth.rs:118/131`. TLS failures show the generic network message plus the error chain (M16). |
| 6 | Every §11 screen except production, in es and en; every §11 concept has help; "Made with Slint" in About | **Met** | 16 screens (`Screen::ALL`). Help topics include fifo, specific_identification, shrinkage, gross_profit, estimated_isr, period_close and 18 more (`help.rs:67-90`). `about.slint:58` `AboutSlint`. |
| 7 | App Sankey paths equal the API SVG; visible labels never overlap; idle memory meets D9 | **Met** (with M9 caveat) | `controllers/dashboard.rs:247` `scene_paths_equal_the_api_svg`, `:460` `crowded_month_labels_do_not_overlap`. D9-A: 46 MB (Windows) / 60 MB (Linux). Overlap is guaranteed vertically; horizontal width is not checked in core (M9, deferred T4 M2). |
| 8 | `/docs` offline; JSON reports and logo `no-store`; heavy renders limited | **Met** | T5 (vendored Swagger UI); `api/tests/reports_limits.rs:27/49`; `RenderLimiter` (T2). |
| 9 | Whole test run under 15 minutes | **Met for the gate, not met for Windows** | test-linux 9m31s (build 4m54s, tests ~3m15s). Docker CI under 15 (T34 report). Windows `test-desktop-os` is cancelled at 15 min on every develop run, before any test runs (I1). |

### D1–D9 and Q1–Q4

| Decision | Status | Evidence |
|----------|--------|----------|
| D1-A, amended by D9-A | Met | `Cargo.toml` features as planned. `lib.rs:31-60` (software default, FemtoVG opt-in with fallback). `main.rs:38-49` relaunch. |
| D2-B | Met | `crates/client`. Types reused from `gridflow-api`. `wire_round_trip.rs`. |
| D3-B | Met | `secrets.rs` `select_secret_store` falls back to `MemoryStore`. Notice once per start (`mod.rs:384-395`). |
| D4-A | Met | `@tr` + `.po`, `tests/i18n.rs`, `set_language`. |
| D5-A | Met | `i-slint-backend-testing = "=1.19.1"`, one `ui` test target. |
| D6-A | Met | `core/src/amount_text.rs`, `parse_money`. "$ 5" refused (deferred). |
| D7-C | Met | core `sankey/model.rs`, `layout.rs`. |
| D8-B | Met | T5. |
| D9-B → D9-A | Met | Spec §18 item 37. ROADMAP T33 table. |
| Q1 backup | Met | Row 3 above. |
| Q2 migration | Met | Row 4 above. |
| Q3 only owners change passwords | Met | `users.rs:1-9`, `may_act`. Note shown to every role (`MyAccountView.show_password_note`). Owner confirmed 2026-12-19. |
| Q4 owner sees all sessions | Met | Row 3 above. |
| Window 1280 × 720 | Met | `app.slint:41-42`. |

## Issues

### Critical

None.

### Important

**I1. The Windows `test-desktop-os` leg has never finished a test run in Phase 4, so the desktop app has no Windows CI coverage.**
- File: `.github/workflows/ci.yml:96-108`.
- What happens: on run `50566023629`, the job restored a stale partial cache (`v0-rust-test-desktop-os-Windows_NT-x64-40524fec-…`, `full match: false`). It was still compiling `slint` at minute 7.5 and was cancelled at 15:06 before any test binary ran. `Post Run Swatinem/rust-cache` was *skipped*, so the cache is never saved and every run starts cold. The ledger (T34) reports the same on the last 5 develop runs.
- Causes:
  1. `cargo test --workspace` builds all 35 `gridflow-api` integration-test binaries, the two desktop examples and the doctests. Each one is a full MSVC link with PDB debug info.
  2. Without `cache-on-failure` and a step-level timeout, a cancelled job never writes its cache.
  3. `--exclude gridflow-store-postgres` saves nothing, because `gridflow-desktop` dev-depends on it.
- Why it matters: Windows is the owner's own platform and the first distribution target (`.msi`). Windows-only behaviour (Credential Manager, `%LOCALAPPDATA%` paths, the file lock, CRLF, rfd) runs only on developer machines. Under the owner's rule, raising the timeout is not allowed.
- Fix: the "CI optimisation proposals" section below. P1 + P2 + P3 alone should bring the leg under 10 minutes warm.

### Minor

**M1. Closing the window during a Banxico restart, a move to PostgreSQL or a switch to a server makes the app vanish while it keeps running.** *(T32 deferred; MUST-FIX-NOW)*
- Files: `main.rs:121-123`, `mod.rs:796-816`, `maintenance.rs:659-758`.
- Problem: `run()` returns when the window closes, and `shutdown()` then blocks on `connecting` (correctly). A PostgreSQL move can take minutes. During that time the process holds the data-folder lock with no window. Reopening the app says "already running", and the user may kill the process. Killing it is safe, because the PostgreSQL copy is one transaction and SQLite is read-only, but it is confusing.
- Fix: `app.window().on_close_requested(...)` returns `CloseRequestResponse::KeepWindowShown` while `app.get_restarting()` and shows a toast ("Espera a que termine…"). The `quit` callback (`mod.rs:117`) needs the same guard.

**M2. The PostgreSQL URL (with its password) and a typed but unsaved Banxico token stay in Slint properties after the user leaves Settings.** *(T32 deferred "clear pg-url on leave"; MUST-FIX-NOW)*
- Files: `settings.rs:961-964` (`leave_settings`), `maintenance.rs:441-443` (`leave_maintenance`).
- Problem: only sign-out (`reset_maintenance` `:432`, `reset_settings` `:979`) clears `Maintenance.pg_url` and `Settings.token`. Navigating away keeps them in memory and on screen when the user comes back. Agent decision 17 says the app never keeps the address.
- Fix: in `leave_maintenance`, call `tab.set_pg_url("")` (and `understood = false`). In `leave_settings`, call `screen.set_token("")`. Add one UI or controller assertion for each.

**M3. An unposted corrected form can be overwritten by the next staged correction of the same kind.** *(T27 deferred; MUST-FIX-NOW)*
- Files: `documents.rs:1994-2005`, `assets.rs:1868`, `settlements.rs:883`, `operations.rs:1428-1480`.
- Problem: the user corrects sale A, leaves its form unposted, then corrects sale B from Operations. `open_correction` navigates to Sales. `open_documents` keeps the form (same kind, `switching == false`), and the load callback calls `take_correction` and `put_document(B)` over A's form. A's draft was already removed from `staged`. A stays cancelled and its typed fixes are lost. The original still shows in Operations, so it can be retyped. The header Refresh triggers the same path.
- Fix: take a staged draft only when the form is blank (`is_blank()`, as the other forms already have) or was not edited since it was put. Otherwise leave it waiting and show the existing `correction_not_opened` toast.

**M4. The serial warning in "Corregir" asks the user to "note them down", but no screen shows the serials.** *(T27 deferred; MUST-FIX-NOW)*
- File: `ui/screens/operations.slint:568-570`.
- Problem: the operation detail does not list serial numbers, so the user has nowhere to note them from.
- Fix: reword, e.g. "The serial numbers are not copied to the corrected form: type them again (they are on the original purchase or sale document)". Update the `.po` entry.

**M5. The scenario test's hover check can read a stale tooltip.** *(T34 deferred; MUST-FIX-NOW, flaky pattern)*
- File: `tests/ui/scenario.rs:113-125`.
- Problem: the loop waits only for `tooltip_visible`. After the first node the tooltip is already visible, so `get_tooltip_title()` may still hold the previous node's title. That can give a false "no net node" panic, or the wrong node's amount.
- Fix: wait until the title differs from the previous title (or matches the hovered node's own name) before reading it.

**M6. Report downloads are not covered by the write lock.**
- Files: `reports.rs:982-1044` (uses its own `reports.downloading`, not `busy`), `settings.rs:1344`, `maintenance.rs:663/766`, `my_account.rs:393`.
- Problem: a Banxico restart, a move, a switch or a change of mode can start while a PDF download (up to 120 s) is in flight. The download then fails with a network error toast. No data is affected.
- Fix (CAN-WAIT): make the restart guards also check `reports.downloading`, or have downloads set `busy`.

**M7. The "restart the embedded API" choreography is copied four times, and the copies have drifted.**
- Files: `settings.rs:1340-1426`, `maintenance.rs:659-758` and `762-836`, `my_account.rs:389-448`.
- Drift:
  - `save_token` sets `settings.restarting` and `app.restarting`; `move_from_tab` and `switch_from_tab` set only `app.restarting`; `change_mode_from_panel` sets neither.
  - The Settings handlers check `self.lock().settings.restarting`, while maintenance checks `app.get_restarting()`.
  - `change_mode_from_panel` drains and awaits `connecting`; the others do not.
  - `switch_from_tab`'s callback has no `is_current` check.
  - In `save_token`, the `!running → server_lost()` branch sits *after* the `is_current(shell)` early return (`settings.rs:1401-1406`). If the session ended during the restart (a late 401) and both starts failed, nobody calls `server_lost`: the app sits on the login screen with no backend, and the next sign-in fails as a network error. That case is rare, and Change mode recovers it.
- Today `busy` covers all of these, so they behave the same. The drift is a maintenance risk for Phase 5.
- Fix (CAN-WAIT): one helper `Controller::with_backend(|backend, client| async {...})` that does take, `restarting`, push to `connecting`, `store_backend`, `server_lost` and the reset, plus one `restarting()` accessor. Move the `!running` check before the `is_current` return.

**M8. During `switch_from_tab` the session is taken out of `inner` without bumping `shell_generation`.**
- File: `maintenance.rs:769-783`.
- Problem: loads that finish during the switch are dropped (`is_current` sees no session). After a refused switch, `hand_back` restores the session, but those screens keep whatever they showed before (possibly an empty list).
- Fix (CAN-WAIT): after `hand_back`, reload the current screen (`open_*` for `current_screen`).

**M9. Sankey labels: only vertical overlap is prevented.**
- Files: `core/src/sankey/layout.rs:405-525`, `ui/widgets/sankey.slint:98-106`.
- Problem: label width is not checked in core (T4 M2). The widget gives names a 320 px block (names are at most 40 characters). At 1200 px the column pitch is about 270 px, so a long label right of column *k* can run over column *k+1*'s node and flows. Text does not overlap text, but the phase-done "never overlap" holds only vertically.
- Fix (CAN-WAIT, Phase 5 Sankey polish): pass a per-character width estimate to core and hide or elide labels that cross the next column.

**M10. Preferences are written with `fsync` on the UI thread.**
- Files: `mod.rs:343-348` (`connected`), `mod.rs:648-655` (`switch_language`), `mod.rs:667-676` (`remember_username`), `my_account.rs:362-385` (`set_gpu_renderer`); `prefs.rs:152-176`.
- Problem: the global constraint says "the UI never blocks on I/O". On a USB `GRIDFLOW_DATA_DIR` this can freeze the window for tens of milliseconds.
- Fix (CAN-WAIT): save through `bridge.spawn_ui` with the same `busy` rule.

**M11. The release log is never rotated and is not documented.**
- Files: `main.rs:22, 59-81`.
- Problem: `gridflow.log` in the data folder is appended forever, and the README does not mention it.
- Fix (CAN-WAIT, Phase 6): cap its size (rotate at, e.g., 5 MB, keep 1) and document where it is.

**M12. Docs and spec wording.** *(T33 and T34 deferred; MUST-FIX-NOW, docs only)*
- Spec §18 item 21: "[Reemplazado: punto 37]" should be "[Reemplazado en parte: punto 37]". Only the FemtoVG-by-default part was replaced.
- Item 37: the heading is in English inside a Spanish spec. Make it Spanish-only, as the other items are.
- ROADMAP: the D1-A summary row (`ROADMAP.md:173`) lacks the D9-A note. Add an owner-decision row for the Windows CI leg. Flip Phase 4 to ✅ only after this wave merges.
- The `mimalloc` delta reads "+10 a +35 MB" in the ROADMAP but "+9 a +36 MB" in the ledger. Use the measured figure.
- README (en/es) says `%LOCALAPPDATA%\GridFlow\`. With `directories`, the real folders are `…\GridFlow\data\` and `…\GridFlow\config\`.
- Plan: add an "As built" note for T34 (step 8 cancels and reposts; F32 sequence).
- The `store-sqlite` pool doc comment should state the 30 s acquire timeout (T33).

**M13. Opening wizard: its own rate-epoch logic, not `RateGuard`.**
- File: `assets.rs:3120-3210`.
- Problem: typing a rate does not bump `opening.rate_epoch`. If a user types a rate and clears it to retype, a late FIX answer can fill the empty field. `put` checks only that the field is empty. This is a narrow §7.2 edge case.
- Fix (CAN-WAIT): bump `rate_epoch` in `edit_opening_line` when the field is `rate`, or reuse `RateGuard` per currency.

**M14. Test hygiene.**
- `wait_until` is copied in 6 UI test files (`ui/assets.rs:116`, `dashboard.rs:96`, `operations.rs:179`, `sale.rs:108`, `settlements.rs:109`, `shell.rs:347`), and `rect` in 4. Move both to `ui/common.rs`.
- `slint = "1.19.1"` (caret) next to `i-slint-backend-testing = "=1.19.1"`: a `cargo update` that moves `slint` to 1.19.2 will not resolve. Pin `slint = "=1.19.1"` as well.
- Both CAN-WAIT.

**M15. The Banxico token key is global, not per data folder.**
- File: `secrets.rs:17`.
- Problem: two data folders (e.g. `GRIDFLOW_DATA_DIR` on a USB stick) share one token, unlike session tokens, which use `Mode::secret_key`.
- Fix (CAN-WAIT): key it by database path, like sessions.

**M16. A TLS failure (self-signed or expired certificate) shows the generic network message.**
- File: `client/src/lib.rs:210-235`.
- Problem: Review Focus 1 asks for a "clear message" on TLS errors. The user sees "cannot reach the server" plus the error chain as detail.
- Fix (CAN-WAIT, Phase 6 server mode): map rustls certificate errors to a `tls` code with its own text.

## Triage of deferred items and carries (ledger)

| Task | Item | Tag | Reason |
|------|------|-----|--------|
| T1 | change_mode must stop the embedded API | DROP | Done: `my_account.rs:426`. |
| T1 | MyAccountView.language falls back to initial_language | DROP | Done: `my_account.rs:82-85`. |
| T2 | `RenderLimiter::new(0,_)` accepted | DROP | Only tests and `default()` construct it. |
| T3 | exact-3 % boundary test, cap-only fold test, safety-net comment | CAN-WAIT | Test polish. Behaviour is covered by the D7 fixtures. |
| T4 | M2 label width not checked in core | CAN-WAIT | See M9. Phase 5 Sankey polish. |
| T4 | Totals labels prioritised; Mermas/Depreciación as breakdown lines | DROP | Owner-vetoable rulings, not defects. |
| T5 | docs test checks only 200; `src` needle matches `data-src`; Swagger 4.2 MB (gzip) | CAN-WAIT | Low value now. Gzip belongs to Phase 6 size work. |
| T6 | Hand-edited bad `vat_rates_bp` blocks posting | CAN-WAIT | Only reachable by editing the DB by hand. |
| T6 | SQLite test uses `format!` for UPDATE | DROP | Test-only, constant input. |
| T7 | Round-trip test leaves nested lists empty | CAN-WAIT | Covered by the client and desktop tests in practice. |
| T8 | Backup temp-dir retry on `spawn_blocking` | DROP | Done: detached `std::thread` (`routes/backup.rs:168`). |
| T8 | No cap on concurrent backups; consistency test does not prove overlap | CAN-WAIT | Owner-only. Phase 6 server hardening. |
| T9 | `list_all_sessions` keeps inactive users' rows; local delete helper | DROP | Deactivation ends sessions. Cosmetic. |
| T10 | Duplicated scenario builder (`tests/common/scenario.rs` vs `scenario_quarter_reports.rs`) | CAN-WAIT | Test hygiene. |
| T10 | count_sessions/backup outside the `read_all` snapshot; TDD red step skipped | DROP | Sessions are not copied. Process note. |
| T10 | No `lock_timeout` in `copy_all`; TargetNotEmpty wording after schema is created | CAN-WAIT | Phase 5/6 server hardening. Wording is not wrong, just vague. |
| T11 | Constructor docs; extra URL tests | DROP | Done (`client/src/lib.rs:70-80`; T12 tests). |
| T11 | Unreadable app version → `debug_assert` | DROP | Compile-time constant. |
| T11 | Logout race clears a newer token | DROP | The UI serialises sign-in and sign-out through `busy`. |
| T12 | `ClientError::File` / `file` mapped in the UI; `attachment_name` file-name only | DROP | Done (`maintenance.rs:119`, `disposition.rs`). |
| T12 | No test for the 600 s override; forbidden test does not assert that the owner's session survives | CAN-WAIT | Small test additions. |
| T12 | 17 client methods not tested directly | DROP | Exercised by the desktop controller tests. |
| T13 | Windows-reserved file-name sanitising | DROP | Done (`disposition.rs:24-60`). |
| T13 | Only 3 of 10 PDFs downloaded in tests; hand-built query test; no Sankey `lang` test; weak payables assert; `filename=` case | CAN-WAIT | API tests cover the PDFs. Test polish. |
| T13 | `bytes().to_vec()` double copy | CAN-WAIT | Transient. D9 met with margin. |
| T14 | "$ 5" (dollar, space, digit) refused | CAN-WAIT | Clear field error. Accept it if users complain. |
| T15 | About menu entry; FemtoVG 144 MB debug memory | DROP | Done; superseded by D9-A. |
| T16 | Lock in the window process; normalised `Remote.url`; lock I/O error shown | DROP | Done (`main.rs:95-110`, `mod.rs:245`, `show_fatal("paths")`). |
| T16 | Windows/macOS GUI has no `LANG`, so Spanish by default (sys-locale) | CAN-WAIT | Matches agent decision 10 for the target users. |
| T16 | option-ext MPL-2.0 notice | CAN-WAIT | Phase 6 third-party notices. |
| T16 | Write-probe leftovers; macOS local key case | CAN-WAIT | Edge cases. |
| T17 | Doc: a crash-left WAL may be checkpointed before refusal | DROP | Harmless, documented in the T17 report. |
| T18 | Store off the UI thread; failed `set` means this run only; log sink; D3-B notice | DROP | All done (`mod.rs:132-152`, `startup.rs:416`, `main.rs:59`, `mod.rs:384`). |
| T19 | Browse button | DROP | Done (`mod.rs:215`). |
| T19 | `block_in_place` ruling | DROP | Bridge is multi-thread. Only a current-thread runtime would panic. |
| T20 | Vetoable UI choices (About placement, viewer and fixed assets, labels) | DROP | Owner-vetoable, not defects. |
| T21 | M10: CFF art. 20 uses the FIX published the day before | CAN-WAIT | Domain question for the owner and an accountant. Spec §7.2 untouched. |
| T22 | `serial_suggested` toast | DROP | Done (`documents.rs` `warning_notes`). |
| T23 → T24 | M2–M7 carries | DROP | Done in T24 (PR #99). |
| T23 | API 409s without structured `details` (line index); return-before-source-date matched by message text | CAN-WAIT | **Phase 5 API candidates**: `details.line`, code `before_source_date`. |
| T25 | Open-item dates read from at most 2 pages; older show "—" | CAN-WAIT | **Phase 5 API candidate**: `document_date` on `OpenItemDto`. |
| T27 | Reword the serial "note down" text | **MUST-FIX-NOW** | Misleading instruction (M4). |
| T27 | Do not load the next staged form over an unposted correction | **MUST-FIX-NOW** | Typed data lost while the original stays cancelled (M3). |
| T27 | Keep staged corrections across `SessionEnded` for the same user; sign-out warning when forms are staged | CAN-WAIT | Rare. The original can be read from Operations. |
| T28 | Label block height from `label_height` | DROP | Done (`sankey.slint:106`, `dashboard.rs:508-512`). |
| T28 | Unused cost arms in `better()` | CAN-WAIT | Dead code only. |
| T28 | UI test for the reload on language switch; watch UI test time | CAN-WAIT | Covered by the CI proposals below. |
| T29 | Linux package depends on `libdbus-1-3` and `xdg-desktop-portal`/`zenity` | CAN-WAIT | Phase 6 packaging. |
| T29 | Parent the save dialog to the window (rfd async) | CAN-WAIT | Cosmetic. |
| T30 | Retry when the restart and the fallback both fail | DROP | Done: `server_lost` → Unreachable → Retry (`settings.rs:1504`). Residual case in M7. |
| T32 | Keep the window shown while restarting or moving (also T30) | **MUST-FIX-NOW** | Invisible process holding the lock (M1). |
| T32 | Clear the PG URL on leave and on early returns | **MUST-FIX-NOW** | Secret left in memory and on screen (M2). |
| T32 | Post-copy double-restart failure: say the data is in PostgreSQL and give the backup path | CAN-WAIT | Very rare. A retry gives `target_not_empty`; SQLite is untouched. |
| T32 | Translate table names in the progress bar | CAN-WAIT | Technical names during a one-time action. |
| T32 | Show "saving" only after the path is picked | CAN-WAIT | Cosmetic (`maintenance.rs:611` sets it before the dialog). |
| T32 | Assert in the desktop move test that SQLite is untouched | DROP | Proven at API level (`api/tests/migrate.rs:208`). The app restarts the API on the file afterwards by design. |
| T32 | Remote `backup_not_supported` needs an API capability flag | CAN-WAIT | **Phase 5 candidate**: `/health` `capabilities: ["backup"]`, so the tab can hide the button on PostgreSQL. |
| T33 | Spec item 21 "en parte"; item 37 heading; ROADMAP D1-A row; mimalloc figures | **MUST-FIX-NOW** | Docs the owner reads (M12). |
| T33 | `store-sqlite` pool doc comment (30 s acquire timeout) | **MUST-FIX-NOW** | One-line doc (M12). |
| T33 | `measure-desktop.sh` empty VmRSS check; `.ps1` `ValidateRange(1,3600)` | CAN-WAIT | Manual measuring scripts. |
| T33 | Record the CI time delta of the 2 examples | DROP | Replaced by CI proposal P4 (do not build examples in `cargo test`). |
| T34 | Windows `test-desktop-os` cancelled at 15 min; cache never saved | **MUST-FIX-NOW** | I1 + CI proposals. |
| T34 | Plan "As built" note for T34; ROADMAP row for the Windows leg; README Windows `data\`/`config\` | **MUST-FIX-NOW** | Docs (M12). |
| T34 | macOS time in PR/report | DROP | Recorded here: macOS 7m55s. |
| T34 | Scenario tooltip wait on title change | **MUST-FIX-NOW** | Flaky pattern (M5). |
| This review | M6, M7, M8, M9, M10, M11, M13, M14, M15, M16 | CAN-WAIT | See each finding. |

## CI optimisation proposals (no timeout is raised)

Measured on run `50566023629`:
- **test-linux** (warm cache): build 4m54s, tests about 3m15s, doctests about 8 s, 9m31s in all.
- **macOS**: 7m55s.
- **Windows**: cache restore 36 s, then compiling for more than 14 minutes, cancelled before any test ran, cache never saved.

**P1. Test only what differs by OS on Windows and macOS (largest win).** The API's 35 test binaries, the store contract and the core tests exercise OS-independent HTTP and SQL logic, and they already run on Linux against both engines. The OS-sensitive code is in `gridflow-desktop` (paths, lock, keyring, rfd, embedded API on loopback, UI), `gridflow-client` (TLS, sockets) and `gridflow-store-sqlite` (file I/O, WAL, `VACUUM INTO` on NTFS).
```yaml
- run: cargo test -p gridflow-desktop -p gridflow-client -p gridflow-store-sqlite -p gridflow-core --lib --bins --tests
```
This removes about 35 full links (each with a large PDB on MSVC).

**P2. Save the cache even when tests are slow or fail.** Split the step and give the *test* step its own `timeout-minutes` below the job's, so the job ends with a failure (not a cancellation) and the rust-cache post step runs:
```yaml
- uses: Swatinem/rust-cache@v2
  with:
    cache-on-failure: true
    shared-key: desktop-os
- name: Build tests
  run: cargo test --no-run -p gridflow-desktop -p gridflow-client -p gridflow-store-sqlite -p gridflow-core --lib --bins --tests
  timeout-minutes: 11
- name: Run tests
  run: cargo test -p gridflow-desktop -p gridflow-client -p gridflow-store-sqlite -p gridflow-core --lib --bins --tests
  timeout-minutes: 3
```
Even a run that times out in "Build tests" then writes a warm cache, so the next run is incremental. The job keeps `timeout-minutes: 15`.

**P3. No full debug info in CI builds (all jobs and the Docker CI).** Set `CARGO_PROFILE_DEV_DEBUG: line-tables-only` (or `0`) and `CARGO_PROFILE_TEST_DEBUG: line-tables-only` in `env:` of `ci.yml` and in `docker-compose.ci.yml`. Backtraces keep their line numbers. Link time and the `target/` cache size drop a lot, especially on Windows (PDB) and macOS (dSYM). Expect 20–40 % off build time on all legs, including test-linux.

**P4. Do not build the examples in `cargo test`.** `cargo test` compiles `examples/measure_idle.rs` and `examples/seed_demo.rs`, and each links the full app (Slint, API, Typst). In `scripts/ci.sh`, use `cargo test --workspace --lib --bins --tests`, plus `cargo test --workspace --doc` on Linux only. Keep `cargo clippy --all-targets`, which still type-checks the examples without linking them.

**P5. Faster linker on Windows.** `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER: rust-lld` in the Windows leg's `env`. It ships with the stable toolchain (`rust-lld.exe`) and links much faster than `link.exe` for large test binaries. On Linux, `-C link-arg=-fuse-ld=lld` (or mold) is optional: test-linux is within target.

**P6. Run the OS legs where they pay off.** Windows runners count double and macOS runners ten times against a private repo's Actions quota. That matters under the "CI costs nothing" rule. Run `test-desktop-os` on `push` to `develop` and on PRs that touch `crates/desktop/**`, `crates/client/**`, `crates/store-sqlite/**`, `Cargo.lock` or the workflow (`paths` filter in a separate workflow, or `if:` with `dorny/paths-filter`). The required checks (`lint`, `test-linux`) stay on every PR.

**P7. Small items.**
- Add `cache-on-failure: true` to the OS legs (lint and test-linux already have it).
- `scripts/linux-deps.sh` runs `apt-get` on every Linux job. Cache it with `awalsh128/cache-apt-pkgs-action`, or accept it (it takes seconds).
- Watch the `ui` test target: the 29.9 s and 17.5 s binaries are the slowest. If they grow, share one embedded API per test file instead of one per test.

**Flaky patterns found:** M5 (scenario tooltip). No fixed sleeps in `desktop/tests` or `client/tests`: all waits poll with a timeout (`run_until`, `WAIT`). Duplicated helpers: M14.

## Recommendations

- The fix wave contains: I1 (P1–P4 at least, P5 if Windows is still slow), M1, M2, M3, M4, M5 and M12. All are small. Only M3 needs a few lines of logic.
- Phase 5 plan candidates from this phase:
  - API `capabilities` in `/health` (backup on SQLite only);
  - structured `details` on 409 stock and serial errors;
  - a `before_source_date` error code;
  - `document_date` on open items;
  - a `tls` client error code;
  - one shared "restart the embedded API" helper (M7);
  - label width in the Sankey core (M9).
- After the wave merges and CI is green, flip Phase 4 to ✅ in the ROADMAP and stop for the owner (phase complete).

## Declined to judge

- **Dashboard vs Reports language.** The dashboard Sankey names use the UI language (`dashboard.rs:266`). The Reports screen defaults to the business's report language (T29 ruling), so the same month can show "Ventas" on one screen and "Sales" on the other. This is an intended ruling the owner can veto, not a defect.
- **Spec §7.1 vs AGENTS.md rounding.** Spec §7.1 says "redondeo a la mitad hacia arriba"; AGENTS.md and the code use half away from zero. This predates Phase 4, and the two agree for positive amounts.
- **Local API attack surface.** On a shared PC, another OS user can reach the embedded API on 127.0.0.1 and, before setup, call the setup endpoint; a port reused between a restart's stop and start could receive the token. This is agent decision 4's accepted local-only model. The login rate limit is planned for Phase 6.
- **`install_with_banxico_url` is public in the release library.** It is wired only from tests, never from env or prefs (the T24 rule is honoured). The crate may declare no Cargo features, so a `cfg` gate is not available. Accepted as is.
- **Restarting the API on the original SQLite file after a move.** The restart reopens and writes the file (WAL). Agent decision 16 is about the migration never modifying it, which the API test proves.
- **Performance of very large books (more than a year) in the desktop lists.** Pagination exists. This was not measured beyond T33's one-year dataset.
