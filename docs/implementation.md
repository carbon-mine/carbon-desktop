# Build, run and review

## Default launcher and rollback

Install dependencies with `bun install --frozen-lockfile --ignore-scripts`. Use `bun run desktop:review` for temporary profiles or `bun run desktop` for normal use. For live frontend changes use `bun run tauri dev`. Cargo builds the Tauri launcher by default. Use `--workspace` for full tests and linting. Windows NSIS shortcuts launch `carbon-desktop.exe`. The Linux package script builds the same Rust package.

The app uses `dev.carbonmine.desktop` and a new app-local `library-v1`. Confirm a copy only after closing GPUI. Reauthenticate separately. To roll back, close the game and launcher, back up both libraries and preserve any newer saves separately before opening the original library with `bun run desktop:gpui`. Changes do not sync back. Never overwrite the original with the new root. The frozen GPUI reference is `c7956b3644db2d8a30ef3295bd22fb5848c1dbe4`.

The owner accepted the following gaps for the development switch after green CI. Live play, physical screen reader and DPI checks, real library recovery and upgrades across releases remain open. Windows debug samples used roughly 85 to 104 MiB more private memory with Tauri. GPUI retirement and release publication require separate decisions.

## Native review matrix

Build the webview before Rust. On a clean checkout with a built launcher, start with `--comparison-review --verify-webview` to wait for a seeded instance to render and then exit. For interactive review use `--comparison-review` alone. The separate `--migration-review` path creates an app-owned temporary source and an empty destination parent with session-only accounts. It accepts no path argument. Neither path qualifies real data or authentication.

On Windows, run `scripts/windows-tauri-review.ps1` in separate PowerShell sessions with `-Executable target/debug/carbon-desktop.exe` and one of `-Journey Library`, `-Journey Copy` or `-Journey Fresh`. Only ephemeral hosted Windows x64 runners exercise the NSIS install lifecycle. The higher installer version wraps the same binary and tests installer behavior, not compatibility with a different launcher release.

On Linux, `python3 scripts/linux-tauri-atspi.py target/debug/carbon-desktop` checks the accessible Library in a private virtual desktop. On Wayland the compositor chooses the window position. On macOS the instance editor presents a modal in the webview. Rust supplies the form, checks its revision and validates the change. Account controls and device codes remain in AppKit, using the existing account service and the workspace's locked objc2 versions. No account operation is added to the renderer.

## Evidence limits

The first public comparison passed all three offline Windows journeys on both architectures. The embedded Linux and macOS checks observe a seeded list, not interactive gameplay. The Linux x64 and ARM64 jobs passed on 3a5f36cc. The Apple Silicon run exposed a lock-test synchronization error. A subsequent change waits for the child marker through the Rust test banner. Check current Actions results before claiming qualification.

## Local migration baseline

The migration freezes public main at c7956b3644db2d8a30ef3295bd22fb5848c1dbe4. Keep the local migration/gpui-reference branch intact. Use separate output directories from the checkout root.

```powershell
bun install --frozen-lockfile --ignore-scripts
bun run build --outDir target/migration/dist-base
cargo build --locked -p carbon-desktop-gpui --target-dir target/migration/gpui-base
git diff --exit-code -- Cargo.lock bun.lock design-system
```

For the Windows Tauri smoke test, run these commands from a clean checkout after installing the frozen frontend dependencies.

```powershell
bun run build
cargo build --locked -p carbon-desktop
./scripts/windows-tauri-review.ps1 target/debug/carbon-desktop.exe
```

The test uses --comparison-review and disposable seeded profiles. It verifies selection, native dialog cancellation and clean exit. It does not qualify login, installation, play or a packaged installer. Use the committed lock with Tauri 2.12.5 and tauri-build 2.7.4. These match the JavaScript API minor version and the build dependency in the runtime release lock. The earlier 2.11.6 source check missed an API mismatch that the packaging CLI rejected.

Record native evidence separately from web builds. Keep development fixtures offline and temporary. A working Vite bundle establishes no bridge or gameplay coverage.

See the [GPUI fallback runbook](gpui.md), [CI commands](ci.md) and [release gates](release-gates.md). The Windows installer below is for development only.

## Windows Tauri development host

Use an x64 MSVC Rust toolchain, Visual Studio C++ build tools with Windows SDK, WebView2 Runtime, Bun and Node. Tested with Rust 1.99.1, Bun 1.4.2 and Node 26.13.1. Java is optional for the separate containment experiment. The lockfiles pin the accepted build inputs. The renderer uses Svelte 5.59.2 and Vite 8.3.8. The native build uses Tauri 2.12.5 with CLI 2.12.6. TypeScript 5.9.3 matched the development checker. The Windows bundle is an unsigned development NSIS installer at version 0.0.0.

Run from the Desktop checkout:

```powershell
bun install --frozen-lockfile
python design-system/verify_seed.py
bun run check
bun run build
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
bun run tauri build --debug --bundles nsis -- --locked
.\target\debug\carbon-desktop.exe --comparison-review
```

Close the development executable before rebuilding on Windows. The comparison command uses only temporary seeded profiles. Omit the flag to open the persistent Tauri library.

The generated Windows installer lives in `target/debug/bundle/nsis/`. The executable runs directly without installing it. For Linux build prerequisites, the isolated WSL SDK and package checks, see [the Linux runbook](linux-build.md). Recreate the package icons from the local seed with `bun run tauri icon design-system/inherited/brand/mark-light.svg --fit contain -o .artifacts/icons`. The shell uses the generated `icon.ico` and `128x128.png` as input resources.

## Native checks

```powershell
cargo run --locked -p carbon-isolation-probe
.\scripts\windows-java-fixture.ps1
wsl -e bash scripts/linux-fixture.sh
uv run --python 3.12 --no-project --with pywinauto==0.6.9 --with Pillow==13.0.0 --with psutil==7.2.2 -- python scripts/windows-walkthrough.py --prepare-java
```

The WSL command uses the default distribution and its configured user. Run the probe as an ordinary user. On another machine run `sh scripts/linux-fixture.sh` as an ordinary Linux user with bubblewrap. The probe uses a newly allocated temporary directory and removes only its own disposable input. The Windows probe creates fresh OS profiles, supplies a filtered environment, attaches the job at process creation and checks the token before resuming. It checks the fixed parent and child's private writes and cross-instance read denials. The developer script compiles a repository-owned Java helper with the installed JDK, then runs the processor class inside AppContainer. It checked scoped file reads and writes and an AWT native window peer on the review host. Source-file compilation inside this AppContainer failed to close compiler resources; execution of the precompiled fixture passed. Minecraft, real loader processors, GPU throughput, audio and input still require separate native tests.

Packaging qualification for the GPUI fallback, including which checks are owner-gated, is tracked in the [packaging qualification matrix](packaging.md).

The UI Automation walkthrough creates a separate temporary library through the normal app entry point, drives the embedded WebView and native picker, and writes captures under `.artifacts/windows-review/`. It requires an unlocked Windows desktop. Keep the keyboard available to the walkthrough during its focus check. UI Automation exposes names, roles and focus. Narrator speech and user acceptance require a separate human walkthrough.

## Pack preview

`python scripts/make-preview.py` reproduces `.artifacts/samples/forest-preview.mrpack` from an owned fixture with one descriptor and one override. In the library choose **Preview pack** and select this file. The dialog shows the pack and game versions, listed payload size and file counts. An invalid ZIP or unsupported index yields a reason, and the player can return to the library. The picker reads the selected file only. The Rust preview checks ZIP layout, names, lengths, entry types, required hashes and HTTPS descriptor syntax. It bounds the archive at 16 MiB and index at 256 KiB. It does not extract entries, request descriptor URLs or authenticate the publisher. [Modrinth's format specification](https://support.modrinth.com/en/articles/8802351-modrinth-modpack-format-mrpack)

## Cleanup and persistence

Close the review window to end the session. Disposable review roots contain only the sample data created for that run. Normal per-user data is under the OS local application data directory for `dev.carbonmine.desktop.review`, in `fixture-library-v1`. That library includes the player's authored personal profiles. Keep the entire normal library when rebuilding or moving the app. To put build outputs aside reversibly, close the affected program and rename `target`, `dist` or `.artifacts` inside this checkout. Move them back before using the recorded artifact paths. Source, fonts, worlds and personal libraries are outside these build directories.
