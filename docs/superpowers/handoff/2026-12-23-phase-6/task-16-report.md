# Task 16 report: third-party notices and the Windows installer

Status: DONE_WITH_CONCERNS. The .msi was built here but never installed: install, run and uninstall wait for the CI job.

## The danger that was found
Velopack 1.2.161's MSI deletes `%LocalAppData%\<title>` when it uninstalls, besides the install folder: `RustAppId` in `MsiTemplate.hbs` is the title (not the id), and `CleanupDeferred` (`src/wix-dll/src/lib.rs`) removes that folder. With the natural `--packTitle GridFlow`, uninstalling would delete the user's books. So the title is `GridFlow App` (Start menu, desktop shortcut and installed apps show that name; the brief gave no title). `test-windows.ps1` reads both names in the .msi before installing. RED: a .msi packed here with title `GridFlow` gives "uninstalling would delete the books: RustAppId is 'GridFlow'".

## What was built
- `scripts/notices.sh <file>`: `cargo-about` 0.9.3 over the whole workspace for the five package targets, without network lookups. It adds the NOTICE, COPYRIGHT, AUTHORS and third-party files of each crate, which cargo-about ignores (typst-assets' covers its fonts and ICC profiles). It fails on a licence outside `packaging/about.toml`, on a crate without text, and when a version written by hand in `about.hbs` is not the one in Cargo.lock.
- Generated for each package, not committed: it depends on all of Cargo.lock. The lint job generates it too (36 s here; not measured on GitHub). 1.24 MB.
- Slint clarifications in `about.toml` carry a wrong licence name on purpose: cargo-about 0.9.3 has an inverted condition for `LicenseRef-` texts. When upstream fixes it the script stops, and those lines go.
- `scripts/packaging-tools.sh`: `cargo_about` and `vpk` for the scripts that source it (Tasks 17 and 18), fixed version and SHA-256, kept in target/. vpk runs from its NuGet package with the .NET runtime, no SDK. On an Intel Mac cargo-about is compiled, because it has no download (not tried).
- `packaging/build-windows.sh <version> <folder>`: refuses a version other than Cargo.toml's and a folder that is not empty. The C library is linked in (`+crt-static`) and checked: a new Windows lacks Visual C++'s. No deltas, no portable, Setup.exe left out. Works without GRIDFLOW_UPDATE_KEY_FILE by construction; only the build with a key was run.
- `packaging/throwaway-key.sh <file>`: public half of an Ed25519 minisign key; the private half is never written.
- `packaging/test-windows.ps1`; `.github/workflows/packages.yml` (30 min, contents: read, no secrets, no cache, path filter; Cargo.lock left out on purpose).
- About: "Third-party licences" opens the file like the log folder. Without the file there is no button. It looks beside the program, in `../Resources` (macOS) and in `../share/doc/gridflow` (.deb, AUR): Tasks 17 and 18 must put it there, named `THIRD_PARTY_NOTICES.html`.
- Docker image: `/licenses/THIRD_PARTY_NOTICES.html`, checked in `deploy-smoke.sh`. The server's archives (Task 19) need it too.

## Licences
- Slint: royalty-free licence 2.0 (spec sections 11 and 13, README). It asks for `AboutSlint` in an About reachable from the main menu, or the badge on the web page. About has it. Met for a desktop app.
- MPL-2.0: one crate, option-ext 0.2.0, with a link to its source; also DOMPurify inside Swagger UI (Apache or MPL), linked.
- Inter: OFL text included. Swagger UI: Apache-2.0, plus the licence file of its bundle, which the Rust crate leaves out (taken from swagger-ui-dist 5.32.6).
- Only linked, without text: hypher's patterns, two-face's syntaxes, and the crates inside Velopack's updater (its Cargo.lock). 15 MIT crates ship no licence file: general text plus their authors or repository.

## Evidence
- About test: RED (3 passed, 1 failed) before the wiring, then 4 passed. The test that finds the file was written with the code.
- Guards: without CI, exit 2. With CI and a folder with files (a copy of the script pointed at a scratch folder): refused, for both GridFlow and GridFlowApp. NOTE: this computer has no %LocalAppData%\GridFlow, so with CI set the real script would NOT refuse here.
- Parts of the test run here on the release program and the .msi, without installing: the .msi names and flags, the self-check, and a real start with GRIDFLOW_DATA_DIR in the scratchpad (log written, second start refused with exit 1, clean close with exit 0, no user name or path in the log). Not covered here: install, shortcut, launcher, registry, uninstall.
- In that test the log has one line, the second start's: a normal start logs nothing.
- `deploy-smoke.sh`: passed, 7 min 21 s.
- actionlint clean on packages.yml (desktop-os.yml has three older SC2086 notes); shellcheck clean on the scripts touched; PowerShell 5.1 parser: 0 errors (pwsh is not installed here).
- fmt and workspace clippy clean. Full suite with PostgreSQL: 1730 passed 0 failed 1 ignored, 13 min 18 s including compilation with one job.

## Sizes and times
| | Before | After |
|---|---|---|
| Server image on disk | 163 MB (Task 10) | 142 MB, with the notices |
| gridflow.exe | not measured (one release build allowed) | 118.9 MB |
| .msi / update package | - | 41.3 MB / 46.6 MB |

Windows build here with one job: 28 min 38 s in all. The CI has more cores, but its time against the 30-minute limit is unknown.

## Concerns
1. Owner question: is the visible name "GridFlow App" on Windows fine? "GridFlow" needs editing the .msi after vpk makes it.
2. Plan Steps 2 to 4 stay unticked until the CI job passes. The RED run of the job was not possible without pushing.
3. The first CI run is the first real installation; the job needs a desktop session to open windows.
4. target/ takes 504 GB of the owner's disk (102 GB free at the start). Not touched.

## Fix round 1 (on 123a63a)

**New, for the owner: a GPL-only part is in the program.** hypher 0.1.8 embeds the Slovak hyphenation patterns, which their file offers only under GPL-2.0 or later (`patterns/hyph-sk.tex`), although hypher's README says that it has only permissive ones. `sk.bin` is in the release `gridflow.exe` (its bytes were found there), and the server's image is built from the same crate. This does not fit MIT/Apache distribution, nor Slint's royalty-free licence. `cargo about` cannot see it: hypher declares MIT OR Apache-2.0. The notices now say it, with the GPL-2 text and the source link; that is honest, not a solution. typst-layout asks for hypher's default features, so no setting of ours removes it. Options: (A, recommended) replace hypher through `[patch.crates-io]` with a copy without Slovak; (B) ask upstream and wait; (C) accept it. To decide before the first release. Not legal advice.

1. **Texts included**, from fixed commits, committed in `packaging/licenses/` and only read at build time:
   - `velopack-crates.txt`: `cargo about` over Velopack's own Cargo.lock at 1.2.161, for the installer's library, the updater and the launcher, on every system. It has no MPL or GPL crate. Apache-2.0 crates point to the one copy of that text. zstd's BSD licence is in.
   - `hypher.txt`: the licence comment of the 48 pattern files; the `tries` of the crate are the ones of that tag, byte for byte. Hungarian (MPL 1.1, GPL or LGPL) is under "Source code", and so is Slovak.
   - `two-face.txt`: the syntaxes only. Its themes are not in the program (bytes not found).
   - `packaging/licenses/update.sh` writes them again, by hand, when a version changes; `notices.sh` already stops when that happens.
   - Left out: hayagriva's citation styles are named with a link to CC BY-SA 3.0, without each style's authors. For Tasks 17 and 18: the AppImage runtime and the musl C library inside Velopack's Linux updater are not in the notices.
2. **typst-assets:** `cargo tree` shows it with no features on every target, and the bytes of none of its 17 text fonts are in `gridflow.exe`; the 14 Foxit ones are. A paragraph before "Further notices" says so.
3. **Installer test:** needs `CI` and `GITHUB_ACTIONS` equal to `true`. Tried with a copy cut off right after the refusals: none, only CI, only GITHUB_ACTIONS and GITHUB_ACTIONS=1 are refused (exit 2); both pass. A machine with both set and no GridFlow would still install.
4. **Path filter:** LICENSE-MIT, LICENSE-APACHE and `files.rs` added.

Checks: `notices.sh` (45 s, 1.71 MB, no path of this computer), actionlint on packages.yml, shellcheck, the PowerShell parser and fmt are clean. The Docker build context was checked to have the new files; the image was not built again. No Rust code changed, so the suite was not run. Plan steps 2 to 4 stay unticked.

## Fix round 2 (on 969b8de): the Windows runner has no `unzip`

Runner: windows-2025-vs2026, image 20261213.340.1, Git for Windows 2.56.1.windows.2. The file list of PortableGit 2.56.1.2 confirms it: no `unzip`, but all the other commands the scripts use are there. (Git 2.54.0 on this computer still has it.)

1. **Unpacking** (`unpack_zip`, after the SHA-256 check): `System32\tar.exe` on Windows (part of the system), `/usr/bin/tar` on macOS (bsdtar, in the image's list), `unzip` on Linux (in the ubuntu-24.04 list). Tried here on Windows with an `unzip` that always fails: the 456 files are the same as the ones `unzip` gives. macOS and Linux were not run.
2. **Tools first:** `build-windows.sh` starts `vpk` before the notices and the build. With a missing `dotnet` it stops in 0.2 s, exit 127.
3. **What reading found:**
   - The test ran with PowerShell 7, which is not on this computer. It now runs with Windows PowerShell 5.1, with the command line tried here.
   - The registry key has a colon in its name (`MSI:GridFlowApp`). It is read through .NET, not with a PowerShell path.
   - The runner's TEMP may be a short path (`RUNNER~1`): `vpk` gets the long form.
   - Fine as they are: .NET 8, 9 and 10 runtimes are in the image; `vpk` carries its own WiX and is told not to look for updates; the key, notices, version, build and C library steps already passed on the runner.
4. **`crate_notices`:** its output goes to a variable first, in `notices.sh` and `update.sh`. With a `find` that fails, `notices.sh` ends with 1 and writes no file.

Checks: the whole `build-windows.sh` ran here with a fresh download of vpk and a stand-in only for `cargo build` (the existing program, 1 min 46 s): .msi 41.3 MB, update package 46.7 MB. On that .msi and program, without installing: the names and flags, the self-check, the real start and close, and the registry reader. The notices are byte for byte the ones of round 1. actionlint on packages.yml, shellcheck, the PowerShell parser, fmt and the refusals are clean.

Not proven until the job runs: the installation, launcher, shortcut, registry entry and removal, and that the runner's session shows windows (the test waits for one to close it; if there is none it fails after 60 s with "the window is not there").
Runner times so far: cargo build 13 min 47 s, whole Build step 15 min 49 s. Plan steps 2 to 4 stay unticked.

## Fix round 3 (on fc71c89): the app aborted when it closed

**Cause: a bug of the app, only on Windows.** An answer that reaches the UI after the window closed is never run: it stays in the queue of the event loop, which Slint keeps in a thread-local of the main thread. Here it was the answer of the update check. The closure has a `Controller`, and so an `Arc<Bridge>` with the Tokio runtime. When `main` returned, that was the last one. Windows ends the other threads of a process before it drops the thread-locals of the main one, so the runtime was dropped there, tried to join its dead threads, and panicked inside a thread-local's drop: abort, 0xC0000409.

**Evidence.**
- Release program in an installation layout in the scratchpad (GRIDFLOW_DATA_DIR there too), real window closed at different moments: exit -1073740791 in about 1 of 10 closes at 300 ms, 1 of 12 at 500 ms. Without that layout there is no update check, and it never happened (36 closes). That is why earlier local runs passed.
- stderr: `library/std/src/thread/lifecycle.rs:230: threads should not terminate unexpectedly`.
- Debug build with a local server that drops the update request some ms after the close: 21 of 40 aborted (8 of 8 at 5 ms). Its stack, from the bottom: Slint's context, winit's `EventLoop`, `discard_all_messages`, the closure of `look_for_updates`, `Controller`, `Arc<Bridge>`, `Runtime`, `BlockingPool::shutdown`, `JoinHandle::join`, panic.
- I did not see the runner's own stack. The code, the step and the timing match.

**The books.** The abort comes after `main` ended, so after `shutdown` stopped the local server and waited for its requests. The 8 databases of the 8 aborted runs: `integrity_check` ok, all 13 migrations, no WAL left. What could be lost: `main` no longer waited for blocking work such as saving a PDF or a backup. Those are written to a temporary file and then renamed, so the chosen file is never half written, but it could be missing.

**Fix.** `Bridge::end` ends the runtime while every thread is alive, whoever still has a clone; `Controller::finish` calls it after `shutdown`, and `main` calls `finish`. It is the same wait as before in the normal case, only certain. The path of an update is as before: it does not wait. This does not change how the app shuts down, so I did not stop for a decision.

- Test `a_late_answer_does_not_break_the_end_of_the_program` (a child process): RED with exit 3221226505 and the same panic, then GREEN. It can only fail on Windows; the `test-desktop-os` job runs it there.
- The same experiment after the fix: 0 of 60 aborted, and 0 of 32 with the real address at 0, 100, 500 and 1000 ms. This was the debug build; no release program with the fix was built.

**The installer test.**
- When something fails it prints the app's log and what Windows recorded of gridflow crashes. Tried here with a failed assertion.
- `Close-App` waits for the window titled "GridFlow". Before, for some ms at the start, .NET took winit's internal window for the main one, and closing that one leaves the app without its event loop (it hangs). No user can close it. The assertion on the exit code is the same; no sleep and no retry.

Checks: fmt and clippy clean; full suite with PostgreSQL 1731 passed, 0 failed, 1 ignored (13 min 11 s with the compilation); actionlint and the PowerShell parser clean. Nothing was installed.

Concern: the Build step took 15 min 49 s and then 20 min 12 s on the runner, of the job's 30. Plan steps 2 to 4 stay unticked.

## Fix round 4 (on ea36a4f): tests that fail when the clock turns

**`bookkeeper_sees_own_sessions_in_my_account`.** With a wait until the next minute added for the experiment, the old test always fails, and it shows more than the CI log: the row of the *other* session changes too, because the test itself reads with that session between the two lists. So:
- that read (`from_first`) now comes before the first list, and the other session's row is compared whole;
- in the row of the current session every field is compared except `last_seen_at`, which must not go back (the text sorts by time; only the hour that repeats when a time zone leaves summer time would break it).
With the same forced minute change the new test passes. The wait is not in the commit.

**Same pattern, also fixed.** These read the clock twice and fail if midnight falls between. Not shown failing: the program reads the real clock and there is no cheap way to move it.
- `controllers/settings.rs`, `banxico_token_restarts_the_embedded_api`: one `today()` for the request and the comparison.
- `ui/sale.rs`: the form's date is read before posting. Afterwards the form is a new one, with the date of that moment.
- `ui/operations.rs` (cancel date, date of the corrected sale), `controller/retry_tests.rs` (date of the cost correction), client `endpoints.rs` (names of the two backups): the date is the one at the start of the test or the one at the comparison.

**Looked at and left.**
- `ui/dashboard.rs`: sells today and expects it in the dashboard of the month. It fails only if a *month* ends in the second between; a fix needs a clock that the app does not have.
- `controllers/settings.rs` (`last_month`, `future_month_close...`) and api `periods.rs`: still right if the month changes in between.
- `controllers/operations.rs`: one reading of the day, passed to the code and compared.
- `ui/opening_cost.rs`: the date comes from the form and goes back to it.
- api `auth.rs`: the expiry is compared with the time before and after, plus 2 s. `sessions_admin.rs` and the client's session tests compare ids, order and counts, not times.
- `controllers/production.rs`: compares the stored time with itself.
- `maintenance`, `opening_cost`, `reports` (desktop controllers) and the api's reports, backup, migrate, scenario and wire tests: fixed dates.

Checks: fmt and workspace clippy clean. Desktop lib 181 passed (1 ignored), `controllers` 148, `ui` 59; client `endpoints` 20; 0 failed. Windows only; the full suite was not run.
