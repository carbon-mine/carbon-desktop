# GPUI accessibility

> Historical record. The GPUI launcher, playback assets and associated review tools were retired after [585d54ae](https://github.com/carbon-mine/carbon-desktop/tree/585d54aec305c4884335397a062d98531d87892c). Paths and commands below refer to that revision. Use the [current runbook](https://github.com/carbon-mine/carbon-desktop/blob/main/docs/implementation.md) for Tauri.


Carbon Desktop exposes the GPUI launcher through Win32 UI Automation on Windows and AT-SPI on Linux. The provider follows the rendered library, workspace, active tab and Activity section. Controls report their actual labels, enabled and selected states, focus and visible bounds. An accessibility action invokes the same app operation as the visual control. Search and profile form edits use the real input entities. Opening a popup disables accessibility actions in its owner, and closing it restores them.

Platform services own their file picker controls. Windows uses the normal system menu provider for its File and View menus. Linux uses the GPUI accessibility provider for the floating command menus. A popup exposes its own semantic tree, including field values, version choices, confirmation and validation. Provider callbacks send bounded requests to the native UI thread, which resolves them against the current controls and their supported actions.

`accesskit` 0.25.2, `accesskit_windows` 0.35.2 and `accesskit_unix` 0.24.1 resolve to AccessKit source revision `f3026222559c7f5f46d8f25cb7404de68eb149f0` according to their published crate metadata. They are dual licensed under MIT or Apache 2.0. The project retains both notices. The existing async-channel dependency provides the handoff to GPUI. [AccessKit source](https://github.com/AccessKit/accesskit/tree/f3026222559c7f5f46d8f25cb7404de68eb149f0) · [MIT notice](../third_party/accesskit/LICENSE-MIT) · [Apache notice](../third_party/accesskit/LICENSE-APACHE)

## Verification

The integration scripts use a separate disposable 100-profile library and the actual launcher binary. They query the platform provider, exercise focus and search, select an instance, open its own Create window, trigger validation, enter a new name, save, and check the persisted record. They leave desktop accounts, ordinary profiles and game saves alone.

Windows uses PowerShell 7 on the native desktop.

```powershell
cargo build --locked -p carbon-desktop-gpui
./scripts/check-gpui-uia.ps1 -Executable ./target/debug/carbon-desktop-gpui.exe -EvidenceDirectory ./.artifacts/a11y-windows
```

The Windows x64 `Desktop CI` job runs the same script on every pull request, merge group and main push against the disposable comparison library, with `GPUI_DISABLE_DIRECT_COMPOSITION=1` set as in the startup smoke. The tree dumps are uploaded as a seven-day artifact only when the step fails. The Linux x64 job now runs the AT-SPI script on a hosted virtual display as well, so Linux AT-SPI is no longer a manual-only check; the local manual procedure below still applies.

The Windows smoke pass on the integrated native shell exposed 122 descendants in the initial launcher UIA tree and 11 in the separate editor. The external test observed actual search focus and value changes, filtered and selected instance 099, invoked the editor, observed a validation alert and saved one disposable profile. Exact node counts can change as the visible controls change.

The Windows script also collapses the launch targets dialog to its minimum client and repeats a rejected save there: exactly one validation alert stays pinned above the footer inside the client, the server address keeps keyboard focus and its invalid value, and the first Escape returns the editor to the list with Add destination focused before the second closes the dialog. When the alert band overflows its 35% cap the script asserts it scrolls from the keyboard: End, Home and PageDown must change its own rendered pixels (Home must restore the initial ones) while focus stays on the band. A band that fits under the cap prints as `uncapped` in the pass line instead of asserting a scroll; the pixels are hashed from the dialog's window surface, never the desktop. The folder dialog gets the same treatment: at its minimum client a rejected create keeps exactly one pinned alert above the footer, the folder name keeps keyboard focus and its invalid value, the band's keyboard scroll is asserted only when it overflows the cap, and the staged Escape still returns to the list before it closes. The Create form covers the minimum-size field case: after the dialog is collapsed the rejected height value must survive with its field focused, focusing the field must reveal it fully above the footer (reported as `already-visible` when it needed no scroll), and the form band is measured against the same 35% cap so it prints `uncapped` instead of claiming a scroll when the text naturally fits.

The Windows migration check uses the native folder picker with disposable Prism fixtures. In the preview, selecting Alpha updates the plan while Beta, screenshots and the server address stay unchecked. Clearing Alpha and cancelling restores focus to Home's Import instance action. Invalid memory and window settings disable import, and Escape returns focus to Home. Both dismissal paths leave the source, destination instances and profile index unchanged.

The publication check imports Alpha alone. It verifies the persisted profile ID and settings, the Fabric 0.15.11 requirement, and byte-for-byte copies of Alpha's `level.dat` and the fixture mod `alpha.jar`. Beta, screenshots, the server address and options.txt stay excluded. The source remains unchanged. After a restart, the same instance and imported Alpha world appear in the Library.

The Windows x64 job passed all three checks on protected main in the debug launcher. Physical-desktop screen-reader behavior, packaged builds, other platforms and gameplay require separate evidence. [Exact main Windows UI Automation log](https://github.com/carbon-mine/carbon-desktop/actions/runs/50400767698/job/155502342451#step:19:1)

On Linux x64 (`ubuntu-24.04`, target `x86_64-unknown-linux-gnu`) the hosted `Desktop CI` job installs `at-spi2-core`, the Atspi GObject introspection bindings and X11 tooling, then runs the same `check-gpui-atspi.py` script inside `xvfb-run` and `dbus-run-session` with the Openbox window manager and Mesa software rendering (lavapipe/llvmpipe). A session D-Bus activation file enables `org.a11y.Bus` on the fresh bus, and the script sets `org.a11y.Status.IsEnabled` so AccessKit publishes its tree. The script launches the actual Linux ELF against a private, disposable comparison-review library, dumps the main and Create-window AT-SPI trees (the main tree must expose at least 100 nodes), focuses search and sets/reads back `099`, filters and selects instance 099, opens the New vanilla instance form, asserts that the memory and window-size fields read back non-empty, focuses the `26.3` version choice, triggers the rejected-name validation alert, edits the name field, saves, and verifies exactly one new disposable profile was persisted. It also checks that FOCUSED state reaches the search field and the version choice, and passes `--activate-x11` so `xdotool` foregrounds the fixture windows by PID and title on the isolated display. Under `--activate-x11` the script also presses real `Tab` and `Shift+Tab` after filtering the library: it asserts the filtered instance row is not already focused (so the keyboard assertions cannot pass on programmatic focus alone), then walks the actual tab stops forward through the folder command row (`New folder`, and `Manage folders` once a folder exists) and every grouped folder heading (`<folder> folder, Instances`, `Ungrouped folder, Instances`) to the single filtered row, and walks the same stops backward with `Shift+Tab` to the search field, each with a bounded wait that reports where focus actually sits on failure. Intermediate stops are asserted to be list items named like a folder heading, so the walk cannot skip or invent a stop. The hosted fixture library seeds no folders, so the Linux leg actually exercises `New folder`, the single grouped heading and the filtered row, and the folder-grouped variants are covered by code review rather than by the virtual-display run; the keyboard leg exists only under `--activate-x11`, so the Windows UI Automation leg does not exercise keyboard traversal. The expected stop order is source-verified, not guessed: `gpui` visits tab stops in paint order through `focus_next`/`focus_prev`, and the launcher paints the search input, then its folder command row, then the grouped library whose headings are each a tab stop, so the command row and the headings are the stops between the search input and the filtered row. This stays synthetic X11 evidence and adds no physical-desktop, screen-reader or native Linux qualification claim.

The job removes its private home/runtime/temp/config/cache/data directories and evidence directory on exit and prints a sanitized, bounded tail (at most 80 lines / 128 KiB) of the session log, plus an equally bounded and sanitized tail of the application log when the step fails. Raw tree dumps and fixture logs are not uploaded or kept as artifacts, and paths and token-like strings are redacted before either tail is printed. This is synthetic virtual-display evidence for Linux x64 only, not qualification of a physical desktop or screen-reader session.

The Linux integration script requires a graphical desktop session and its AT-SPI bus, plus Python 3 with GObject introspection bindings for Atspi.

```sh
python3 scripts/check-gpui-atspi.py ./target/debug/carbon-desktop-gpui ./.artifacts/a11y-linux
```

On the shipped Linux ELF from `bf7ab16`, an unprivileged WSL2 run under Xvfb, Openbox and Mesa lavapipe exposed 125 AT-SPI nodes in the main window and 12 in the separate Create window. The client focused search, set and read back `099`, chose the matching instance, opened the form, observed rejected-name validation and focused the `26.3` option. It then edited the actual name field, saved and verified exactly one new disposable profile. The optional `--activate-x11` flag uses `xdotool` to foreground this test window by PID and title on an isolated X11 display.

Orca on the focus-fixed Linux build `0e4a458` announced the selected library row, the search field and the focused Minecraft version choice in the separate New vanilla instance window. That test used a private WSL X11 desktop. The later Linux build `bf7ab16` redraws after actions sent over the accessibility bus so the provider can report updated values even when the app was idle. A complete speech walkthrough, Narrator, native Wayland, high-contrast behavior, and exact per-character geometry for the custom editor remain open. The hosted smoke is a synthetic X11 virtual display: it does not verify Orca speech output, and no Linux ARM64 or macOS lane runs an AT-SPI check.

## Contrast

The launcher palette is fixed: `Palette::read` in `crates/gpui-launcher/src/theme.rs` derives every role from the Light or Dark preference and the window appearance. `theme.rs` tests the exact sRGB values with WCAG 2.2 relative luminance, at the 4.5:1 minimum for normal-size text (1.4.3) and the 3:1 minimum for large text and meaningful non-text controls (1.4.11):

```sh
cargo test --locked -p carbon-desktop-gpui --lib theme::tests
```

| Pair | Light | Dark |
| --- | ---: | ---: |
| Body text on the window frame | 16.16:1 | 14.81:1 |
| Body text on the surface | 18.10:1 | 13.76:1 |
| Secondary text on the surface | 7.81:1 | 8.06:1 |
| Secondary text on a layer | 7.36:1 | 7.43:1 |
| Secondary text on the selected layer | 5.81:1 | 5.52:1 |
| Primary action label, rest / hover / active | 12.27 / 17.58 / 7.81:1 | 12.57 / 15.60 / 7.61:1 |
| Launch action label, rest / hover / active | 14.23 / 11.43 / 15.98:1 | 13.76 / 15.84 / 11.10:1 |
| Disabled action label on its layer | 7.36:1 | 7.43:1 |
| Control boundary on the surface | 4.48:1 | 4.74:1 |
| Control boundary on a layer | 4.22:1 | 4.37:1 |
| Focus ring on the surface | 17.93:1 | 13.76:1 |
| Selection accent on the surface | 12.27:1 | 10.51:1 |
| Primary action face on the surface | 12.27:1 | 12.57:1 |

The tests cover body, secondary and warning text on the window, surface, layer and selected backgrounds; primary, launch and disabled action labels in every state; and the control outline, focus ring, selection accent and primary face against each adjacent surface. Transparent glass actions are excluded from those Rust tests because their composited color depends on the backdrop; `src/home.rs` asserts glass text against the brightest supported shelf, and `scripts/check-gpui-contrast.py` bounds the remaining glass pairs by compositing each translucent literal over pure black and pure white scenes, reporting the worse ratio with recorded known gaps. Desktop CI runs the witness, its source anchors and its self-test in the build job on every pull request, merge group and main push.

Two gaps are recorded rather than changed here. The structural `stroke` role (1.51:1 on the surface, 1.42:1 on a layer) is the inherited seed `--border` value and draws pane dividers; enabled compact actions also reuse it as their outline, so that outline alone is below 3:1. Raising it changes the seeded grayscale design and needs a native visual pass, so it stays a follow-up to this verification-only slice.

Windows High Contrast is not mapped to the GPUI palette. `high_contrast()` in `crates/gpui-launcher/src/shell/windows.rs` reads `SPI_GETHIGHCONTRAST` and applies the system colors only to the DWM frame and the native menu theme; GPUI content keeps the Light or Dark palette above, and the GPUI window appearance has no forced-colors variant. A real mapping needs a third palette plus wiring where the palette is selected, followed by a native Windows High Contrast capture, which this change does not include.
