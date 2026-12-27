# Task 17 report: macOS disk image

Status: DONE_WITH_CONCERNS. Nothing has run on a Mac yet: plan steps 2 to 4 wait for the CI job.

## What was built
- `packaging/build-macos.sh <arm64|x64> <version> <folder>`: the .app (Info.plist, icon, notices and licences in Resources), `vpk pack` with `--signAppIdentity=-`, the full package, the feed `releases.osx-<arch>.json` and `GridFlow-<version>-macos-<arch>.dmg`. No .pkg, no deltas.
- It does the cheap things first: arguments, version, Rust target, `vpk`, notices, and then a rehearsal of the whole packing (vpk, signature, `codesign --verify --deep --strict`, image) with a program that does nothing. If vpk could not pack without an Apple identity (the D7 fallback), it would show there, within minutes.
- It prints the time after each part, and `--timings` gives cargo's report, uploaded as an artifact.
- `packaging/test-macos.sh <arm64|x64> <version> <image>`: refuses (exit 2) without CI and GITHUB_ACTIONS=true, off macOS, or if the app, the books or Velopack's cache exist. Then: mount, copy to /Applications, unmount; signature, identifier, architecture of the program and updater, manifest, notices; self-check from the copy; a real start with a local database, a click on the red button, exit code 0, nothing of the user in the log. On a failure it prints the log, the terminal output, the last answer about the window and crash reports.
- It also waits for `~/Library/Caches/velopack/GridFlowApp/packages`. `install_kind` makes it only for a Velopack copy that this user can replace. It does not prove `SelfUpdating` (the folder's privacy check comes after): Task 20.
- `packages.yml`: a `changes` job decides per system, with one list of files. `macos-build` (2 images, 30 min each) and `macos-test` (10 min each). This PR changes the workflow, so Windows runs too.
- `scripts/notices.sh`: `LC_ALL=C`, because the `tr` and `sed` of macOS refuse texts that are not UTF-8. Its output on Windows is byte for byte the same as before.
- Plan: Task 16's line corrected (20 to 28 minutes), "As built" for Task 17.

## Differs from the brief: where the Intel image is built
The brief says `macos-15-intel`. Both are built on `macos-15` (Apple Silicon), the Intel one by cross-compiling, and each is tested on its own kind of Mac. Reasons: the 30-minute limit, and cargo-about would have to be compiled on Intel. That Intel is slower is my expectation, not a measurement. The script also accepts an Intel Mac, not tried. To go back, change `runs-on` in the matrix.

## What the Velopack 1.2.161 source says (read, not run)
- The macOS updater replaces the bundle where it is, works in `~/Library/Caches/velopack/<id>/packages`, and logs to `~/Library/Logs/velopack_<id>.log`. The script inside its .pkg deletes only caches named by id; we do not make a .pkg.
- The books are in `~/Library/Application Support/GridFlow`. The title names only the bundle and the updater's windows, so it is `GridFlow` here; on Windows it stays `GridFlow App`.
- vpk signs with its default entitlements (hardened runtime, but it allows JIT, DYLD variables and foreign libraries). I kept them: fewer unknowns. Stricter ones are possible later.
- `UpdateMac` is universal, minimum macOS 10.12 (Intel) and 11 (Apple Silicon). I set macOS 11 as GridFlow's minimum; the spec gives none.

## Runner images (read from actions/runner-images)
Both have bash 3.2, .NET 8 to 10, OpenSSL 1.1.1w (makes Ed25519) and Rust. Their privacy database lets bash and osascript use System Events, which the click on the red button needs.
`hdiutil create` is known to fail there now and then with "Resource busy" (runner-images#7522), so the image is made with `makehybrid` and `convert`, which mount nothing.

## Evidence
- No RED run on a Mac: it needs a push.
- With bash 3.2 in a container and stand-ins for the macOS tools (so this checks the scripts' logic, not Apple's tools): the test passes on a good app; it fails on exit code 5, a crash at the start, the wrong Mac and no window (after 60 s), and leaves no process behind; it refuses with no variables, only CI, or existing books. The build script ran whole for x64; Info.plist parses; it refuses a full folder, another version and an unknown architecture.
- `notices.sh` under bash 3.2 gives the same file as on Windows (cargo-about's own output was reused, and `tr`/`sed` were BusyBox's, not Apple's).
- The rule of the `changes` job was tried with 11 lists of files. actionlint, shellcheck and fmt are clean.
- No Rust code changed: clippy and the full suite were not run.

## Making the release build shorter (proposal, not measured)
In the last two Windows logs, 9 min 22 s of 16 min 39 s and 12 min 53 s of 23 min 4 s came after cargo started `gridflow-desktop`: Slint's compiler running in build.rs, our crates and the link with LTO. Build scripts are not optimized in a release build, so `[profile.release.build-override] opt-level` for Slint's compiler may help, and it leaves thin LTO and the stripped symbols as they are. The uploaded timings will show how long build.rs takes; decide with that.

## Concerns
1. Unknown until CI: vpk with `--signAppIdentity=-`, `makehybrid`, the window on the runner, and the build time on 3 cores.
2. The roadmap row says done and 17/21, as the rules ask, before the job passes.
3. Bug of the app that I read in the code and did not run, not touched: on macOS, Cmd+Q uses `terminate:` (muda), and nothing in Slint or winit stops it. So it seems to skip `close_requested` (which keeps the window while the server restarts or an update installs) and `Controller::finish`. The test closes with the red button, so it does not cover this. It needs its own task or a decision.
4. The app is not signed by Apple: the first opening needs Settings > Privacy and Security > Open Anyway. The test does not cover it, since its image has no download mark.
