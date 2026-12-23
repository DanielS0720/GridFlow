# SDD ledger — plan: docs/superpowers/plans/2026-12-22-phase-6-distribution.md
Preflight: preflight.md (rulings R1-R4). Owner approved D1-D10 = A on 2026-12-22.
Task 1: complete (cf7a3be..28da9d2, review clean, PR #134 merged). Minors noted, optional roadmap wording: carry to T21.
Task 2: implementer DONE_WITH_CONCERNS 47a3432 (BASE 1adb9e0); concerns are for Task 5.
Ruling R5 (Task 5): agent decision 8 also covers serial units: a unit whose cost was raised on day R gives nothing to an exit dated before R (409 insufficient_stock_at_date) — same reason, no negative month — cost if wrong: a refused backdated exit.
Ruling R6 (Task 5): a new correction may not be dated before the latest active correction of the same line/unit, same 409 as layer_last_moved — cost if wrong: user picks a later date.
Task 5 must lift not_cancellable for cost_correction in ops/cancel.rs.
Task 2 review: APPROVED, 2 minors. Ruling R7: no length CHECK on request_hash (typed [u8;32] is the only writer) — cost if wrong: a bad row surfaces on read. Minor 2 (concurrent claims on SQLite) covered by Task 3 simultaneous_retries_record_once on engines().
Task 3 note: a SQLite writer waiting over busy_timeout (5 s) gets a backend error, a waiting PG claim holds a pooled connection.
Task 2: complete (1adb9e0..19add1b, review clean, PR #135 merged)
Task 3: BASE 9ca1ce5, branch feature/p6-t03-idempotency-api, implementer dispatched
Task 3: implementer DONE_WITH_CONCERNS 0eb8a56. Ruling R8: warnings_json may be an object (warnings + depreciation_ids) — a disposal replay needs them; column is opaque JSON — cost if wrong: none stored yet outside dev.
Task 3 review: APPROVED, 4 minors to deferred.md (T3-2 goes to Task 5). PR #136
Task 3: complete (9ca1ce5..197c1ca, review clean, PR #136 merged)
Task 3 note: PR #136 merged while test-desktop-os (macos) was still pending (script used --required). Script fixed to wait for every check; macOS run being watched. Task 4: BASE ade39f6, implementer dispatched
PR #136 macOS result: fail
macOS CI: on PRs #135 and #136 (and #131/#132) the macOS job never got a runner (GitHub capacity annotation), so it "failed" with no steps run. #135 passed on macOS in the develop run 51165066197. #136 develop run 51172620738 being watched.
Ruling R9: a job that never got a runner is rerun up to twice; if still none, merge on the required checks (desktop-os.yml says it is not a required check) and confirm on the develop run. A job that ran and failed always blocks. Cost if wrong: a macOS bug reaches develop and is fixed forward. TELL OWNER.
develop run 51172620738 after #136: macOS and Windows passed. T3 confirmed on macOS.
Task 4: implementer DONE_WITH_CONCERNS ea6f565 (BASE ade39f6)
Ruling R10 (Task 13): switching document kind with an unanswered send must not lose the DraftKey (retyping could duplicate) — Task 13 brief gets a test for it — cost if wrong: small extra scope.
TELL OWNER: two texts added in T4 (unanswered cancellation; form left while sending).
Task 4 review: CHANGES REQUESTED (I1 reload during the send breaks the retry in settlements/disposals; I2 off-screen toast points at another form; 3 minors). Round 1: I1, I2, M1, M2 to the implementer.
Ruling R11: T4-M3 (refused connection says "No supimos") stays — true statement, retry is safe, brief text; connection hint noted in deferred.md — cost if wrong: wording.
Ruling R10 extended (Task 13): also changing the movement in Settlements, and a corrected settlement/asset purchase/disposal replacing an unanswered one.
Task 4 round 1: implementer 061c495..9db7a9c, re-review dispatched
Task 4: fix round 1/5 (4 addressed, 1 open — kept toast stays after a successful retry; commits 061c495..9db7a9c). Round 2 dispatched.
Task 4 round 2: implementer 9db7a9c..552ec8c, re-review dispatched
Task 4: fix round 2/5 (1 addressed, 0 open; commits 9db7a9c..552ec8c). Review APPROVED. Waiting for CI.
Task 4: complete (ade39f6..552ec8c, review clean, PR #137 merged)
PR #137 merged with macOS CANCELLED (no runner again): gh pr checks exits 0 on cancelled checks, so ci-wait6 did not rerun. Script rewritten to read buckets (dry-tested on #137). develop run 51191026256 being watched for T4 on macOS.
develop run 51191026256: Windows passed, macOS got no runner; rerunning in background (up to 3 tries). T4 NOT yet confirmed on macOS.
macOS rerun of 51191026256: success	GitHub Actions 1000004200
Task 5: implementer DONE_WITH_CONCERNS 97cd781 (BASE 7483abd). 5 design choices handed to the reviewer.
Deferred check: purchase discounts may have the same date gap (pre-existing, unproven) -> deferred.md, verify in the final review; tell owner if real.
Task 5 review: CHANGES REQUESTED. I1 backdated exit empties a layer whose cost was lowered later (reproduced); I2 the cap reprices an exit and leaves value without goods; I3 property test checks value-without-goods only on Dec 31; M1 doc wrap.
Ruling R12: agent decision 8 extends to ANY cost change: a layer or unit whose opening cost was corrected on day R (up or down, incl. a correction cancelled on a later day) gives nothing to an exit dated before R; next layer or 409 insufficient_stock_at_date. Never reprice an exit: refuse instead of capping. Why: spec 4/7.5/18.4, closed months must not show value without goods. Cost if wrong: more backdated exits refused. TELL OWNER (extends his approved decision 8, vetoable).
Task 5: fix round 1 dispatched (I1,I2,I3,M1)
Task 5 round 1: implementer 91e30d1..f4410f3, re-review dispatched
Task 5: fix round 1/5 (4 addressed, 0 open; commits 91e30d1..f4410f3). Review APPROVED. M2 (409 says 0 available though the report shows goods; desktop text should suggest a later date) goes to Task 6. Waiting for CI.
Task 5: complete (7483abd..f4410f3, review clean, PR #138 merged)
PR #138 merged: macOS no runner x3; confirming on develop (mac-develop.sh). Task 6: BASE cdb3558, implementer dispatched
19:33 run 51217248462 try 1: success	GitHub Actions 1000004221	cdb3558

[exited with code 0]
Task 6: implementer DONE_WITH_CONCERNS b0801ef (BASE cdb3558). API gained stock_left on GET /operations/{id}. Dark-mode bug reported (pre-existing?), controller checking.
Dark-theme bug CONFIRMED by reading: Theme has a fixed white background and std-widgets follow the OS scheme (this PC is in dark mode: AppsUseLightTheme=0). Fix = pin Palette.color-scheme to light in every window, with a test.
Ruling R13: pin light now (own small PR after Task 6, or with its fix round); a real dark theme is a feature for the owner to ask for. Cost if wrong: one line. TELL OWNER.
scripts/sqlx-check.sh fails for SQLite under Git Bash (/c/ path) -> deferred.md
Task 6 review: APPROVED, 5 minors. Ruling R14: fix the minors now (M2 can cause a wrong amount) plus the light theme (R13) in one polish round on PR #139; scoped re-review after.
Task 6 polish: b53901d..60fbae9, re-review dispatched. DateField never draws its label (reported).
DateField label CONFIRMED missing (widgets/date_field.slint passes label only to accessible-label and the popup title). Ruling R15: fix with Task 11 (desktop app task), one widget + a UI test + a look at every screen with dates. TELL OWNER.
Task 6 polish re-review: APPROVED. Waiting for CI.
Task 6: complete (cdb3558..60fbae9, review clean, PR #139 merged). PART A DONE.
Task 7: BASE 2a24bb4, implementer dispatched
Task 7: implementer DONE_WITH_CONCERNS 00c31ef (BASE 2a24bb4). For T8: check_address/record_address_failure(ip, now), ClientIp extractor, no await between them.
Task 7 review: APPROVED, 4 minors.
Ruling R16 (Task 10): Caddy gets a fixed address and GRIDFLOW_TRUSTED_PROXIES is only that address, not the whole compose subnet as the plan says; README examples use a single address — stricter, the subnet includes the Docker gateway — cost if wrong: one line of compose. TELL OWNER.
Ruling R17 (Task 9): warn once in the log when an untrusted peer sends X-Forwarded-For (proxy not configured); hash the username before taking the lock; tests that the three tables are empty after abandoned/succeeded.
Task 7 waiting for CI
Task 7: complete (2a24bb4..5c409cc, review clean, PR #140 merged)
Task 8: BASE 95a8f92, implementer dispatched
Task 8: implementer DONE f1793f5 (BASE 95a8f92). T10 must use Compose service name api and systemd unit gridflow-api (app help names them).
Task 8 review: APPROVED, 6 minors.
Ruling R18 (Task 9 takes them): malformed GRIDFLOW_SETUP_CODE refuses the start only without a business, otherwise a warning; READMEs say RUST_LOG can hide the code, recommend a random value, wrong codes count in the address limit; fix the "ten million" comment, the doc wrap; UI height test with all errors.
Task 8 waiting for CI
Task 8: complete (95a8f92..d77d54c, review clean, PR #141 merged)
Task 9: BASE e06eb23, implementer dispatched
23:07 run 51251154646 try 3: success	GitHub Actions 1000004279	e06eb23

[exited with code 0]
Task 9: implementer DONE 7a41fc2 (BASE e06eb23), agent a345174b8d2f73554. Concerns: stalled backup reader keeps the only turn; healthcheck fails when DB is down (T10: compose/Docker docs).
Task 9: PR #142, reviewer dispatched
Task 9 review: APPROVED, 4 minors (in deferred.md). Waiting for CI
Task 9: complete (e06eb23..1c6289b, review clean, PR #142 merged, CI green incl. macOS at try 3)
Task 10: BASE 444ef52, implementer dispatched
Task 10: implementer DONE 5edc877 (BASE 444ef52), agent a788d77d2e2e7dbdd.
Note T18/T19: gridflow-api must be at the top level of gridflow-api-<version>-linux-{x64,arm64}.tar.gz (the guide expects it). T16: put the third-party notices in the image too.
Note FINAL REPORT: owner must make the GHCR package public after the first push; ports published on IPv4 only (agent choice, veto possible); asked owner about deleting volume gridflow-ci_ci-target (288 GB) - UNANSWERED, do not delete without a yes.
Task 10: PR #143, reviewer dispatched
Task 10 review: CHANGES REQUESTED (3 important in the guide's restore steps, 5 minors). Fix round 1 sent to a788d77d2e2e7dbdd, base 5eeead0; reviewer a784ced5dadb50259 re-reviews
Task 10: fix round 1 done 11c8a49 (8 of 8), pushed, scoped re-review sent
Task 10 re-review: APPROVED, 1 optional minor (deferred.md). Waiting for CI
Task 10: complete (444ef52..11c8a49, 1 fix round, review clean, PR #143 merged; no desktop code, so no macOS job)
Ruling R19 (Task 11): one build-only dependency (winresource, Windows only) is allowed to put the icon and version in the executable - the plan asks for the icon in the exe and names no tool - cost if wrong: remove one build dependency. TELL OWNER.
Task 11: BASE c0ea5d7, branch feature/p6-t11-log-icon-self-check, implementer dispatched
Task 11: implementer DONE_WITH_CONCERNS c16e1eb (BASE c0ea5d7), agent afd7a01ce34022a76. Extra third commit (empty list text over buttons, data_table.slint) accepted: a visible fault, one line, with a test.
Note T16-T19: PowerShell does not wait for a release gridflow.exe started with &; use Start-Process -Wait -PassThru. Log rotation in a release build is only unit-tested: check it in the package tests.
Task 11: PR opened, reviewer dispatched
Task 11 review: APPROVED, 3 minors. Waiting for CI (PR #144)
Ruling R20 (Task 12, second commit): the client never uses a proxy for a loopback URL (127.0.0.0/8, ::1, localhost); today HTTP_PROXY makes local mode send the sign-in to the proxy in clear text (pre-existing, read by the reviewer; the self-check failure was reproduced). Remote servers keep honouring the proxy. TELL OWNER.
Task 11: complete (c0ea5d7..53a8d93, review clean, PR #144 merged)
Task 12: BASE 6161467, implementer dispatched
Disk: C: fell to 5.4 GB; deleted target/debug/incremental (242 GB, our own build cache). Between tasks check `df -h /c`; under 60 GB delete that folder again (no cargo running). Docker volume gridflow-ci_ci-target still needs the owner's yes.
Task 12: implementer DONE cd48402 (BASE 6161467), agent a514409728c8bcb1d. PR opened, reviewer dispatched
Task 12 review: APPROVED, 3 minors (taken by Task 13 as a first small commit). Waiting for CI (PR #145)
Note FINAL REPORT: the app reads proxies only from environment variables, never from the Windows/macOS settings (reqwest system-proxy is off); turning it on is an owner decision.
Task 12: complete (6161467..b4d19f7, review clean, PR #145 merged)
Task 13: BASE e9adfce, implementer dispatched
Task 13: implementer DONE e63ac42 (BASE e9adfce), agent ab94bae16e32781e6. PR opened, reviewer dispatched
Note FINAL REPORT (T13): sign-out never warns about unfinished or unanswered forms (as before) - offer the owner a warning; an open catalog form is still lost on expiry; new texts "Tu operación corregida está en espera…", "El formulario no pudo conservar {}…".
Task 13 review: APPROVED, 7 minors. Polish round before the merge (save dialog reaching another user; stale exchange rate marked as typed), sent to ab94bae16e32781e6, base 2569a63; reviewer a07764fcdcc49a778 re-reviews
Task 13: polish 08b42ba (7 of 7), pushed, scoped re-review sent
Task 13 re-review: APPROVED, 1 new minor (deferred.md). Waiting for CI (PR #146)
Task 13: complete (e9adfce..08b42ba, polish round, review clean, PR #146 merged)
Task 14: BASE c2e3e37, implementer dispatched
Task 14: implementer DONE_WITH_CONCERNS 8cf4838 (BASE c2e3e37), agent a5270de3aeddfd733. PR opened, reviewer dispatched.
OWNER DECISION PENDING (asked 2026-12-23), DO NOT MERGE T14 WITHOUT IT: full package always (A, as built) vs deltas trusting Velopack's rebuilt package (B). Spec 12.1 says "solo lo que cambió" and also "rechaza cualquier paquete sin firma válida"; both cannot hold with Velopack 1.2.161. If A: amend spec 12.1 + §18, and drop the delta line of Task 19 (plan line ~590).
Note T15: ServerFirst text is wrong when the server is NEWER than the available version. Notes T19: packId GridFlowApp, exact channel names, prehashed minisign, releases.<channel>.json.minisig, tags v<version>.
Task 14 review: CHANGES REQUESTED, 1 important (minisign 2 makes SLH-DSA keys by default; the build accepts one but updates then never work), 5 minors. Reviewer a149cbbf8db53e734. A safe delta route exists (C: check old package + deltas, patch in a private folder, compare with a signed list of file hashes) - tell the owner. Fix round 1 to a5270de3aeddfd733.
OWNER DECISION PENDING too: key algorithm Ed25519 (A, provisional, being built) vs SLH-DSA (B). Verified by me in minisign's release notes: 2.0.0 is from 2026-12-05, `-G -E` makes Ed25519. Fix round 1 sent, base f6afd43.
Task 14: fix round 1 done d4b43d3 (6 of 6), pushed, scoped re-review sent. Merge still waits for the owner's 1A/2A.
Note T15: needs a text for UpdateError::Folder. Note T20: macOS App Management may block the updater and ask for an admin password; see the report's list.
Task 14 re-review 1: CHANGES REQUESTED (group-writable ~/.cache turns updates off; 3 minors). Fix round 2 of 3 sent, base d4b43d3. macOS job must be green before the merge (new macOS code).
Task 14: fix round 2 done eb3717c (A-D), pushed, scoped re-review sent. On Windows only installs inside the user's own folder self-update; others get the notice (T16 installer default must be there; tell owner).
Task 14 re-review 2: APPROVED, 1 minor (deferred.md). CI watched without merging; merge waits for the owner's 1A/2A. After the yes: spec 12.1 + §18 amendment on the branch, then merge-next6.sh 147 15 update-screen
Task 14: CI ALL GREEN incl. macOS on eb3717c. LOOP STOPPED: waiting for the owner's 1A/2A, nothing running.
OWNER DECIDED 2026-12-23: 1A (always the full signed package) and 2A (Ed25519 key), and approved merging PR #147. Loop resumed.
Task 14: complete (c2e3e37..1a591bc, 2 fix rounds, review clean, PR #147 merged)
Task 15: BASE 540b988, implementer dispatched
macOS had no runner on 1a591bc, but passed on eb3717c (same code, only docs after); mac-develop.sh started for 540b988.
Ruling R21 (Task 15): ServerFirst only when the available version is NEWER than the server's major.minor; when the server is newer than the newest release, offer nothing - the brief's text would tell the user to update a server that is already ahead - cost if wrong: one match arm.
09:32 run 51366423271 try 1: cancelled		540b988
10:09 run 51366423271 try 2: failure	GitHub Actions 1000004406	540b988

[exited with code 0]
macOS on 540b988 try 2: NOT a code failure, cold build hit the 10 min step limit (cache evicted, 10 GB limit); rerun with the saved cache
Task 15: implementer DONE_WITH_CONCERNS 61061f0 (BASE 540b988), agent a878bd35bd2f83986. PR opened, reviewer dispatched.
Note FINAL REPORT (T15): button label "Actualizar GridFlow"; an update waits (does not ask) while an operation may be recorded; the update is also offered on the "Actualiza la app" screen.
Task 15 review: CHANGES REQUESTED (1 important: stale "record it again" text can cause a duplicate; 5 minors). Fix round 1 sent to a878bd35bd2f83986, base 3055af3, with the T13 toast minor and the stretched "?" button (both leave deferred.md if done). Reviewer a1733bff538104b22.
Note T20: a second GridFlow opened between the lock release and the process end; exit(0) in main; reopening with the real updater.
Task 15: fix round 1 done e917039 + 16dd21f (7 of 7), pushed, scoped re-review sent. The T13 toast minor and the stretched ? button are done: skip them in deferred.md
Task 15 re-review: APPROVED, 1 minor (deferred.md). Waiting for CI (PR #148)
PR #148 macOS: not a test failure. Cold builds hit the 10 min step limit and the cache was never saved (cargo/rustc keep running after the step's timeout, gtar "file changed as we read it"), so every run was cold. Fix on the T15 branch: stop them before the cache is saved. No time limit changed. First run may fail once and save; then rerun. develop needs the same once after the merge.
CI commit 25cdd51 reviewed: APPROVED (2 notes: a linker child could survive pkill; a partial cache is not re-saved under the same key). When b0ugxl0n7 says CI_OK: merge-next6.sh 148 16 windows-installer
Task 15: complete (540b988..25cdd51, 1 fix round + CI fix, review clean, PR #148 merged, macOS green at rerun: cache fix proven)
Task 16: BASE 028ce42
Task 16: implementer DONE_WITH_CONCERNS 402a67f (BASE 028ce42), agent a543a27986a136319. Opening PR; then opus reviewer.
Note OWNER/FINAL REPORT (T16): visible Windows name "GridFlow App" (Velopack's MSI deletes %LocalAppData%\<title> on uninstall; "GridFlow" would delete the books). Never run test-windows.ps1 on the owner's computer.
Task 16: PR #149, review APPROVED at 123a63a (5 minors), reviewer ae56cc1eff700e61d. Minors 1-4 go in one commit with the ticks of steps 2-4 once the windows job result is known; minor 5 (pin actions by commit) goes to T19.
Owner asked: visible Windows name A "GridFlow App" (in use) or B "GridFlow". Not blocking.
Task 16: fix round 1 done locally 969b8de (minors 1-4), NOT pushed (a push would cancel the windows job on 123a63a). Scoped re-review sent to ae56cc1eff700e61d.
OWNER QUESTION before the first release (T16): hypher 0.1.8 embeds Slovak patterns that are GPL-2.0-or-later only. A patch copy without Slovak (recommended) / B ask upstream / C accept. Owner asked; not blocking the loop, blocking the release.
Note T17/T18: AppImage runtime and musl inside Velopack's Linux updater are not in the notices.
Task 16 re-review: APPROVED at 969b8de, 2 minors (deferred.md). Left: windows job green, push 969b8de + ticks of steps 2-4 with size and time, CI, merge.
Task 16 CI on 123a63a: lint/linux/desktop win+mac green; windows job FAILED in Build after 15m49s (compile 13m47s): packaging-tools.sh:76 "unzip: command not found" in the runner's Git Bash. Fix attempt 1 sent to a543a27986a136319.
Task 16: fix round 2 fc71c89 (tar instead of unzip, tools first, PS 5.1), pushed; scoped re-review sent; CI running.
Task 16 re-review 2: APPROVED at fc71c89, no new findings. Waiting for CI (b6krkrvzk); then tick steps 2-4 with size and time (docs commit), CI, merge-next6.sh 149 17 macos-image.
Task 16 CI on fc71c89: all green but windows. Install + self-check OK on the runner; the app ended with 0xC0000409 (abort) when its window was closed ~1 s after start. Possible REAL app bug. Root cause search sent to a543a27986a136319 (new failure, attempt 1). Build step took 20m12s.
macOS on develop 028ce42: GREEN (attempt 6, 6m18s). The cancelled attempts: no runner within the wait; two watchers (bbk2vr3dz and bleslr5r7) ran at the same time, start only one next time.
Task 16: fix round 3 8150110: REAL app bug fixed (Windows: an answer arriving after the window closed kept the Tokio runtime in Slint's queue; abort 0xC0000409 at exit; books intact). Suite 1731/0/1. Pushed; scoped re-review sent; CI running. TELL OWNER.
Note T20: main now ends the runtime explicitly; check it against exit(0) on update.
Task 16 re-review 3: APPROVED at 8150110, 4 minors (deferred.md). Waiting for CI (bbgt1j0oi).
Task 16 CI on 8150110: ALL GREEN. windows job 24m43s (build 24m11s, install/run/remove 11 s, 4 files of the books identical). Docs commit pushed (ticks); merge-next6.sh 149 17 macos-image running in the background.
Note T17-T19: Windows build time on the runner 15:49, 20:12, 24:11 of 30 min: find the cause/reduce it (D8 allows 30 min only for release jobs; never raise). Look at LTO/codegen of the release profile and at the tools' part.
PR #149 at ea36a4f (docs only): windows green in 28m6s; macOS had no runner; test-linux FAILED: old flaky test bookkeeper_sees_own_sessions_in_my_account (minute change between two reads of last_seen_at). Fix sent to a543a27986a136319. After it: push, scoped re-review, merge-next6.sh 149 17 macos-image again.
Windows release compile on the runner, same dependencies: 13m47, 16m46, 20m33, 23m04. All phases slower in proportion: it is the runner's speed, not our change. Margin to 30 min is thin: T19 (or earlier if it times out) must make the build shorter (cargo --timings, cache of dependencies, LTO); never raise the limit.
Task 16: fix round 4 945b316 (clock-dependent tests), pushed; scoped re-review sent; CI running.
Task 16 re-review 4: APPROVED at 945b316. merge-next6.sh 149 17 macos-image running (only watcher).
Task 16: complete (028ce42..945b316, 4 fix rounds: licences, unzip, real app abort, clock tests; review clean, PR #149 merged e480f91)
Task 17: BASE e480f91, branch feature/p6-t17-macos-image. Implementer dispatched (opus). It cannot run macOS here: I push and relay the CI logs.
Note: link6.sh was run by mistake without arguments; its local commit ec5ac74 was undone (never pushed). The script now refuses that.
Task 17: implementer DONE_WITH_CONCERNS cfe9826, agent ad75ab2bf168e06bf.
Ruling R22: both macOS images are BUILT on macos-15 (Apple silicon) and each is TESTED on its own kind of Mac (macos-15, macos-15-intel) — 30-minute limit, no cargo-about download for Intel — cost if wrong: change runs-on in the matrix. TELL OWNER in the final report.
Note T17: probable older app bug, Cmd+Q on macOS may skip close_requested (typed-forms question) and Controller::finish. Reviewer asked to verify; then fix it here or as its own small task.
develop e480f91: CI and Desktop OS green (macOS try 1). PR #150 open, reviewer a3957b4142c41f120, CI watcher bjc7na1um.
Task 17 review: APPROVED at 2cc9181 (3 minors), reviewer a3957b4142c41f120. Minors 1 and 3 (vtool/otool check; quotePath) go in the next commit of the branch; minor 2 (smaller entitlements) goes to T20. Waiting for CI (bjc7na1um): macos-build and macos-test on both architectures must be green, the ruleset does not require them.
Cmd+Q on macOS CONFIRMED in code (not run): Quit/Dock/logout skip close_requested and Controller::finish. Committed data survives; may cut an answer of a save or a move to PostgreSQL. MUST FIX before the phase closes (final wave): a menu entry with Slint's Quit role that calls the app's quit; look for a way that also covers the Dock and logout.
Correction: the app does NOT ask about typed forms on a normal close (red button either). Owner told. FINAL REPORT: ask whether to add that question.
OWNER DECIDED 2026-12-23: A = the app asks before closing when something typed is not saved (only then). Do it together with the Cmd+Q fix. The other open questions (Slovak patterns, Windows name, Docker volume) are NOT answered.
PR #150 CI at 2cc9181 (run 51453227930): macos-build (arm64) PASSED in 14m51s, so vpk packs without an Apple identity and the D7 fallback is not needed for packing. macos-build (x64) had NO RUNNER for 15 min (not a failure of the code), so macos-test (x64) had no image. macos-test (arm64) and windows not finished yet.
LOOP PAUSED 2026-12-23: the owner stops using this computer. Everything is handed over in docs/superpowers/handoff/2026-12-23-phase-6/.
