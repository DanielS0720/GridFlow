# SDD ledger — plan: docs/superpowers/plans/2026-12-18-phase-4-desktop.md

Plan approved by owner 2026-12-18 (PR #75 merged 853f288). Loop: per-task branch feature/p4-tNN-<slug>, PR to develop, independent reviewer comment, merge when CI green.
Q3 interpreted as: only owner changes passwords (owner phrasing ambiguous; told owner).

## Preflight
Table + findings: preflight.md (68 rows, F1–F36, no F27/F35). All proposed rulings ACCEPTED as written there (Ruling: accept preflight rulings F1–F36 — spec-aligned, mostly test/file-list fixes — cost if wrong: small rework).
Owner-vetoable additions to report: F8 (VACUUM INTO instead of online backup API, recorded in §18 by T1), F23 ("Mi cuenta" panel for every role). F34 Q3 confirmation asked of owner.
Carry rulings to tasks: T1←F8,F23,F33; T2←F5; T3←F1,F2,F3; T4←F4,F5; T8←F6,F7,F8; T10←F9,F10,F11,F12,F13; T11←F14; T12←F36; T13←F15; T15←F16,F17,F18; T16←F18,F19; T17←F13,F20; T18←F21; T19←F29; T20←F22,F23; T21←F16; T22←F22,F24; T25←F25; T27←F26; T29←F28; T30←F14,F29; T31←F23,F29,F34; T32←F14,F23,F30,F31; T34←F13,F32.

Task 1: complete (commits 853f288..62d3d77, PR #76, review clean after 1 minor round)
Parked for T31: change_mode must stop embedded API (take &mut Option<Backend> or caller stops it; assert port refuses); MyAccountView.language falls back to initial_language.
Task 2: complete (commits ccac25d..7ad0bb1, PR #77, review clean; minor parked: RenderLimiter::new(0,_) accepted — only tests/default construct it)
Ruling T3: crowded Sankey now folds into Otros instead of 'too many categories' message — intended by D7-C — cost if wrong: restore message path (kept as safety net).
Task 3: complete (commits 14db680..965c5d7, PR #78, review clean; minors carried to T4: exact-3% boundary test, cap-only fold test, safety-net comment on TooManyCategories branch)
Task 4: minor (deferred): M2 label width not checked in core (long labels may run into next column) — follow-up
Ruling T4: totals (Ingresos, Costo de ventas, Utilidad bruta, Gastos de operación, Utilidad de operación, Utilidad antes de impuestos, ISR, Utilidad neta) labels get priority over category labels when hiding — readable income statement — cost if wrong: owner may veto, swap priority back.
Task 4: fix round 1/5 (5 addressed, 0 open — hiding rule, totals priority, nearest-node rule, report list, margin hit test; commits edc5fbb..db15f03)
Task 4: complete (commits 98b4778..db15f03, PR #79, review clean after 1 round). Owner-vetoable: Mermas/Depreciación count as breakdown lines; larger value keeps label among categories.
Task 5: complete (commits 76f6836..4f1dd22, PR #80, review clean)
Task 5: minor (deferred): docs test checks only 200 not content-type; src needle matches data-src; Swagger dist 4.2 MB (gzip option for T33)
Task 6: complete (commits 77e443d..d06d5f2, PR #81, review clean)
Task 6: minor (deferred): posting reads/parses vat_rates_bp, hand-edited bad value blocks posting; sqlite test uses format! for UPDATE
Task 7: fix round 1/5 (3 addressed, 0 open — secret redaction in Debug, due_date skip, currency doc; commits 9060a74..6df6273)
Task 7: complete (commits 5947bf3..6df6273, PR #82, review clean)
Task 7: minor (deferred): round-trip test leaves some nested response lists empty (fixed-asset rows, shrinkage rows, report money movements, warnings) — T10/T13 scenario may cover
Task 8: complete (commits c3d1909..6c1c660, PR #83, review clean)
Task 8: minor (deferred, carry to T17 embedded API): backup temp-dir retry uses spawn_blocking → may delay runtime shutdown up to 60 s; use detached std::thread. Also: no cap on concurrent backups (owner-only); consistency test doesn't prove overlap.
Task 9: complete (commits 8b2acdb..5347d42, PR #84, review clean)
Task 9: minor (deferred): list_all_sessions doesn't filter inactive users; local delete helper could move to tests/common
Task 10: review CHANGES REQUESTED (Important: PR body manual summary — fixed by controller via gh pr edit). Fix round 1 dispatched for security/correctness minors (URL redaction with @ in query, emptiness check inside tx, post-commit error message, schema type-map test, CLI `--` values, role cleanup guard).
Task 10: minor (deferred): duplicated scenario builder tests/common/scenario.rs vs scenario_quarter_reports.rs (follow-up: reuse common builder); count_sessions/backup outside read_all snapshot; TDD red step skipped.
Task 10: fix round 1/5 (7 addressed, 0 open; commits 1abc7be..bd67525)
Task 10: complete (commits e2b2649..bd67525, PR #85, review clean). Stop point NOT hit — migration in Phase 4.
Task 10: minor (deferred): no lock_timeout in copy_all; TargetNotEmpty wording after schema created.
Task 11: complete (commits d057898..6134be4, PR #86, review clean)
Task 11: minors carried to T12: doc that ApiClient::new/set_base_url need parse_server_url or loopback URL; URL tests for localhost.evil.com, 127.0.0.1.nip.io (InsecureUrl), HTTP://LOCALHOST:8080 ok. Deferred: version unreadable app → debug_assert; logout race clears newer token.
Ruling T12: ClientError::File(String) code 'file' added for local write failures — no fitting variant — later tasks (T20 error messages) must map 'file'.
Task 12: complete (commits ff7ed61..2af4019, PR #87, review clean)
Task 12: minors carried to T13: plan code lists add File/file (~line 530, ~612, backup task ~936); ApiClient::new doc "30 s except backup"; attachment_name keep file-name component only. Deferred: no test for 600 s override; 17 client methods untested directly (verified by hand; desktop controller tests will exercise); forbidden test doesn't assert owner session survives.
Task 13: complete (commits 93309be..cf38cb8, PR #88, review clean)
Task 13: minor (deferred; carry Windows-reserved filename sanitize + all-10-PDF download test to T29 reports screen): only 3/10 PDFs downloaded in tests; hand-built query test; no sankey lang test; weak payables assert; filename= case-sensitive; bytes().to_vec() double copy (D9).
Task 14: fix round 1/5 (4 addressed — decimal-comma 1000x refused, trailing zeros, %, unicode tests; commits 85d7079..ec50204)
Task 14: complete (commits 94e9a55..ec50204, PR #89, review clean). Minor deferred: "$ 5" refused.
Task 15: implementer DONE 5b4abed. Carry: T20 shell must add top-level menu entry to About (Slint licence). T33: debug empty window FemtoVG 144 MB vs software 37 MB (Windows) — watch D9.
Rulings T15 (vetoable): implicit per-component tr context off; slint debug info in debug builds only; desktop crate unsafe_code=deny (generated code); UI tests on one slint-ui thread; .dockerignore added.
Task 15: fix round 1/5 (9 addressed — relaunch only if no frame, exit code, po scanner, linux-deps, dockerignore, licence name; #1 CI times added by controller; commits cf270dd..b3760f7)
Task 15: complete (commits ce868fc..b3760f7, PR #90, review clean). CI: lint 1m45s, test-linux 7m45s (develop 6m25s) — under 12 min stop line.
Task 16 carry to T19: take AppPaths::lock() in the window process (not relaunch parent); show Io lock error (network FS). Vetoable: local (non-roaming) dirs on Windows.
Task 16: review APPROVED; quick fix round dispatched (0o700 dirs, lenient Mode, tmp cleanup, absolute() error, test guard).
Task 16: minor (deferred/carry): T19 must save Remote.url normalised by parse_server_url and show lock Io error (maybe warn+continue); Win/macOS GUI has no LANG → decision 10 means es (consider sys-locale later); option-ext MPL-2.0 → third-party notices (Phase 6); write-probe leftover files; local key case on macOS.
Task 16: fix round 1/5 (5 addressed; commits 188840b..dbacfdb)
Task 16: complete (commits 46e66ae..dbacfdb, PR #91, review clean)
Ruling T17: Store::close() trait method (default no-op) accepted — keeps §5.1 (desktop doesn't depend on store-sqlite) — cost if wrong: small trait churn. Server connect also refuses database_too_new (safe).
Task 17: fix round 1/5 (4 addressed — Inspect connection for version check, pool close, docs, warn; commits 780176b..ce77d8b)
Task 17: complete (commits 5c13179..ce77d8b, PR #92, review clean). Minor deferred: doc that crash-left WAL may be checkpointed before refusal.
Task 18 carry to T19: open_secret_store() off UI thread (locked keyring may prompt); failed set after login → signed in for this run only.
Task 18: fix round 1/5 (4 addressed; commits 0fd4765..1d7db9c)
Task 18: complete (commits 8dc7b1c..1d7db9c, PR #93, review clean)
Task 18 carry to T19: install tracing log sink (release has windows_subsystem=windows) + once-per-start UI notice for D3-B (spec §18 pt 23).
Task 19 carry to T29: add Browse (rfd) button for 'abrir otra base'. Vetoable: setup signs owner in; incompatible server not saved to prefs.
Ruling T19: secret store calls in startup.rs use block_in_place (borrowed &dyn store per brief signatures) instead of spawn_blocking — keeps brief interfaces; low-level, agent-decidable — cost if wrong: panic if ever called on a current_thread runtime.
Task 19: fix round 1/5 (I1 + 6 minors addressed; commits 1c6f0f5..8a1d346)
Task 19: complete (commits 5be949a..8a1d346, PR #94, review clean)
Task 20 vetoable: About only in signed-in header; viewer sees Fixed assets read-only; header Refresh button; Spanish labels (Dueño/Capturista/Lector, Tablero, Cobros y pagos...).
Ruling T20: Opening screen owner-only (can_administer), matching the merged API (routes/opening.rs OwnerOnly); brief's 'bookkeeper all but Settings/Users' conflicts; spec silent — a screen that always fails is worse — cost if wrong: owner wants bookkeeper to load openings → change API + UI. Told owner (vetoable).
Task 20: fix round 1/5 (2 Important + 5 minor addressed; commits f7a65a0..5b41bec)
Task 20: complete (commits 55bd10f..5b41bec, PR #95, review clean)
Owner note (T21 M10): CFF art. 20 uses the DOF FIX rate published the day before for tax purposes; spec §7.2 should be checked with an accountant. Reported to owner.
Task 21: fix round 1/5 (I1 + 9 minor addressed; commits 05ced10..56c22b9)
Task 21: complete (commits b47152a..56c22b9, PR #96, review clean)
Task 22 carry to T23: show serial_suggested warning toast via Messages.warning-text on purchase post.
Task 22: fix round 1/5 (I1 + 8 minor addressed; commits 04a81e1..193b1c8)
Task 22: complete (commits e10daec..193b1c8, PR #97, review clean)
Task 23: complete (commits 525441b..caf7295, PR #98, review clean; minors carried)
Task 23 carry to T24 (fix in T24 branch, documents.rs/shell.slint): cash amount parsed in selected account's currency (M2); refusal after leaving screen shown as toast, not dropped (M3); stack warning+error toasts in one bottom layout, not covering Post (M4); test stale-suggestion guard with BanxicoConfig stub url (M5); serial_suggested names product from detail (M7).
Owner question (deferred): API 409 serial_taken/serial_unavailable/insufficient_stock lack structured details (line index); desktop matches by message text. Propose adding `details` in a later phase.
Owner question (deferred, with T23 one): return-before-source-date matched by English message prefix; propose dedicated API code (e.g. before_source_date) in a later phase.
Task 24: fix round 1/5 (I1 + 5 minor addressed; commits c3a746b..c2b49a6)
Task 24: complete (commits bb840ed..c2b49a6, PR #99, review clean)
Rule for later screens (T25-T32): primary actions in a sticky footer outside ScrollView, UI-tested at 1280x720; install_with_banxico_url never wired to env/prefs (token exfiltration).
Ruling T25: open-item document dates read at most 2 pages of operations; older ones show '—' (F25 fallback) — cost if wrong: missing dates on very old open items; fix later with an API field document_date on OpenItemDto (owner question).
Task 25: fix round 1/5 (I1 + 8 minor addressed; commits 292e05c..7a0dfb4)
Task 25: complete (commits a9332e5..7a0dfb4, PR #100, review clean)
Task 26: fix round 1/5 (I1 + 7 minor addressed; commits 3beefd7..bedac2e)
Task 26: complete (commits a474e85..bedac2e, PR #101, review clean)
Task 27: fix round 1/5 (Important + minors addressed; commits 8eb39cd..66f803a)
Task 27: complete (commits 5e5ae46..66f803a, PR #102, review clean)
Task 27 deferred minors (final-review fix wave): reword serial "note down" text (operations.slint:569, detail doesn't show serials); keep staged corrections across SessionEnded for same user; don't load next staged form over an unposted correction; optional sign-out warning when staged forms exist.
Task 28: complete (commits bab2419..d01a233, PR #103, review clean; minors deferred)
Task 28 deferred minors (carry to T29 reports, same Sankey widget): label block height from label_height (2px overlap, baseline), drop unused cost arms in better(); UI test for language switch reload; watch UI test time (25.8s Linux; share embedded API if near 1 min).
Ruling T29: report language first option = business setting (no lang sent); Español/English explicit — reviewer minor; cost if wrong: owner wants app language default.
Carry to Phase 6 packaging: Linux desktop package must depend on libdbus-1-3 and xdg-desktop-portal (or zenity) for rfd dialogs.
Task 29: fix round 1/5 (Important + minors addressed; commits 9ae36e4..d1ea5c5)
Task 29: complete (commits adf9e40..d1ea5c5, PR #104, review clean)
Task 29 deferred: parent save dialog to window via rfd AsyncFileDialog on UI thread (cosmetic; final-review wave or later).
Task 30 carry to T31/T32: retry path when embedded API restart and fallback both fail (no API until reopen).
Task 30: fix round 1/5 (Important + 5 minor addressed; commits 5eaeda7..92dc519)
Task 30: complete (commits 673904c..92dc519, PR #105, review clean)
Task 31: fix round 1/5 (Important + 5 minor addressed; commits 2c1dfba..c13228f)
Task 31: complete (commits f10fc45..c13228f, PR #106, review clean). Q3 owner confirmation still pending (built per approved plan: only owners change passwords).
Task 32: complete (commits 366adc5..1f85c7d, PR #107, review clean; 6 minors deferred to final fix wave: keep window shown while restarting/moving (also T30); post-copy double-restart failure notice saying data is in PG + backup path; clear pg-url on leave/early returns; translate table names (optional); "saving" only after path picked; assert SQLite file untouched in move test). Remote backup_not_supported needs API capability flag -> Phase 5 candidate.
Task 33: STOP (D9) — idle FemtoVG 184 MB Linux llvmpipe / 167 MB Windows first launch / 105 MB Windows normal; software 46–60 MB. Owner asked to decide D9 (A software default / B accept / C llvmpipe fallback). PR opened as draft; no merge until owner decides.
Task 33: owner decided D9-A (software default, FemtoVG opt-in) 2026-12-19; implemented 754f7b0.
Owner confirmed Q3/F34 2026-12-19: only owners change passwords (as built in T31). Resolved.
Task 33: complete (commits 7ee7c82..754f7b0, PR #108, review clean; 8 minors deferred to final fix wave: ROADMAP D1-A row note D9-A; spec item 29 "[Reemplazado en parte: punto 37]"; item 37 Spanish-only heading; mimalloc +9 a +36 MB; measure-desktop.sh empty VmRSS check; .ps1 ValidateRange(1,3600); record CI time delta of 2 examples; store-sqlite pool doc comment 30 s acquire timeout).
Task 34 carry to final wave: GitHub test-desktop-os (windows-latest) cancelled at 15 min on last 5 develop runs; cache save skipped -> always cold. Optimize (owner rule: no timeout raise): save cache even on cancel/failure, trim build, etc.
Task 34: complete (commits 3bf4cd5..703767d, PR #109, review clean; 5 minors deferred to final fix wave: plan As-built note T34 (step 8 cancel+repost, F32 seq); ROADMAP owner-decision row for Windows CI leg; README Windows paths \data\ \config\ subfolders; macOS time in PR/report; scenario tooltip wait on title change).
Fix wave: STOPPED by owner end of week 2026-12-19; WIP committed locally on feature/p4-final-review (not pushed, untested). Resume: re-dispatch fix wave from final-review.md, verify WIP first.
