# Desktop window conventions

This document defines the desktop window and styled child-window conventions for the
Carbon Desktop GPUI edition. It is a documentation-only contract: it records how
the launcher classifies windows, how each platform is expected to own and restore
them, and which claims are still unverified. It does not change Rust, Cargo, UI,
CI, or any other document.

Base commit: `03bef540` (`origin/main`). Tracking issue: `CDESK-61`.
Related evidence: `CDESK-61` comment `12669` (partial Windows record) and
comment `13201` (reconciled plan). Companion docs:
[GPUI edition](gpui.md), [GPUI shell](gpui-shell.md),
[GPUI accessibility](gpui-accessibility.md), [release gates](release-gates.md).

## Scope and evidence rules

- **In scope:** main launcher window, owned child popups, modal/alert windows,
  native file portals/pickers, HWND owner disable/restore, focus and AccessKit
  constraints, and per-platform boundaries.
- **Out of scope:** new launcher business logic, a second frontend, Wayland or
  macOS child-window claims without native evidence, release publication, and
  changes to `crates/`, `design-system/`, `.github/`, or other `docs/*.md`.
- **Evidence rule:** UI rendering alone is never sufficient. A row is `verified`
  only when it names dated native evidence, an automated test, or a checked
  script. Otherwise it is `partial`, `to run`, or `explicit gap`.

## Window classes

| Class | Purpose | Creation path | Owner relationship |
| --- | --- | --- | --- |
| Main window | Fixed-size launcher shell; movable, minimizable, restorable; not resizable, maximized or fullscreened. | GPUI top-level window plus native fixed-size policy. | Owns all child windows. |
| Owned child popup | Instance/profile/import/settings/targets/home/scenery/account/folder forms and command menus. | GPUI top-level window parented to the main window where the platform supports it. | Main window is the owner; popup release restores the owner. |
| Modal/alert | Protected-session close guard and notice dialogs. | Same owned child path with alert semantics and a guard action. | Main window is the owner; close is gated by `allow_close`. |
| Native file portal | OS file or folder chooser used for Java home, pack import, icons and other local files. | Windows/macOS: `rfd::AsyncFileDialog` parented to the window. Linux: GPUI `prompt_for_paths` / GTK portal. | Chooser is owned by the invoking window; `picker_open` blocks launcher close and commands. |

## Windows (Win32)

| Window class | Creation and owner | Modality and owner disable/restore | Frame, border and theme | Focus and accessibility | Evidence |
| --- | --- | --- | --- | --- | --- |
| Main window | GPUI HWND with `is_resizable: false`; `configure_fixed_window` installs a Win32 subclass that rejects `SC_SIZE` and `SC_MAXIMIZE`; DWM caption/text color and immersive dark mode via `apply_frame`; per-monitor work area from `MONITORINFO.rcWork`. | Not applicable (owner). Move, minimize and restore remain normal. Placement persists only for windowed bounds. | Caption color follows System/Light/Dark; High Contrast uses system colors; redraw after attribute change. | Exposed through AccessKit UI Automation; controls report label, enabled, selected, focus and bounds. | Verified: fixed frame rejected `SC_SIZE`/`SC_MAXIMIZE`, caption double-click and F11; move/minimize/restore worked (`12669`). |
| Owned child popup | GPUI window created with `show: false` and `focus: false`; `attach` sets `GWLP_HWNDPARENT` to the main HWND, verifies `GetWindow(..., GW_OWNER)`, then `EnableWindow(parent, 0)`. `set_app_icon` applies the embedded icon. | Owner is disabled until popup release; `enable(parent)` re-enables it; parent is activated and previous focus is restored. Failure to attach removes the popup and reports an error. | `apply_frame` applies the same DWM caption/text and dark-mode attributes to the popup HWND. | Popup exposes its own semantic tree; owner accessibility actions are disabled while the modal popup is active and restored on close. | Verified for every reachable popup kind by `-AssertOwnerModality` (`CDESK-61` S4 fix): Escape, documented dismiss and title-bar close, with focus returning to the opener. |
| Modal/alert (CloseGuard) | Same owned-popup path; `allow_close` opens `Kind::CloseGuard` when a protected sample is running. | Main window stays disabled while the alert is open; Enter/OK path and stop action are explicit. | Same Carbon-styled frame and alert role. | Notice uses `Role::Alert`; focus stays in the dialog. | Verified on Windows: alert opened during protected sample; Enter dismissed; Add one + Save and close persisted count 2; Ctrl+W then closed (`gpui-shell.md`). |
| Native file portal | `rfd::AsyncFileDialog` parented through `parent_file_dialog`, which supplies an `Owner` implementing `HasWindowHandle` and an empty Windows display handle. | `picker_open` blocks `allow_close`, shell commands and menu commands until the chooser returns. | Native Win32 chooser; not Carbon-themed. | Platform-owned control; outside the app semantic tree. | Verified: GTK portal chooser on X11; Windows chooser path is code-inspected only. |

## Linux (X11)

| Window class | Creation and owner | Modality and owner disable/restore | Frame, border and theme | Focus and accessibility | Evidence |
| --- | --- | --- | --- | --- | --- |
| Main window | GPUI window with app id `dev.carbonmine.gpui`; `fixed_platform::configure` finds the toplevel by `_NET_WM_PID` and `WM_CLASS`, then writes ICCCM `WM_NORMAL_HINTS` with equal min/max sizes. `keep_main_windowed` observes bounds and corrects fullscreen, maximize and resize drift. | Not applicable (owner). X11 window-manager policy applies. | Server decorations from GPUI/X11; Carbon tokens inside the client. | Exposed through AccessKit AT-SPI; controls report role, name, focus, actions and state. | Verified under WSL2 Xvfb/Openbox: fixed behavior observed indirectly; native Linux hardware remains open. |
| Owned child popup | `linux::open` creates `WindowKind::Floating` with `WindowDecorations::Server`, centered bounds, non-resizable/minimizable, app id set; parent handle captured; on release activates parent and restores the previous focus handle. Popups use the same Floating path. | GPUI creates an X11 transient for the active parent for floating windows; owner disable is compositor/WM policy, not an explicit `EnableWindow` equivalent. Focus restore is explicit in code. | Server-side decorations; themed Carbon surface inside. | Popup has its own semantic tree; owner actions remain available unless a modal grab exists. | Verified: X11 transient hint identified the main window for a 315x248 View menu and a 480x417 New instance window (`gpui-shell.md`). |
| Modal/alert (CloseGuard) | Same Floating path; notice uses `Role::Alert`; close guard keeps the sample open unless stop is requested. | Parent activation and focus restore on release. | Same server-decorated themed surface. | Alert role and focus in dialog. | Partial: close-guard behavior verified on Windows only; Linux path code-inspected. |
| Native file portal | GPUI `prompt_for_paths` (`PathPromptOptions`), which surfaces the GTK/xdg-desktop-portal chooser with the active window identifier. | `picker_open` guards launcher close and commands until selection returns. | Native GTK/portal chooser; not Carbon-themed. | Platform-owned control; transient hint verified on X11. | Verified: real GTK portal chooser measured 1096x843 and identified the launcher as transient parent; document-portal FUSE mount unavailable in WSL (`gpui-shell.md`). |

## Linux (Wayland)

| Window class | Creation and owner | Modality and owner disable/restore | Frame, border and theme | Focus and accessibility | Evidence |
| --- | --- | --- | --- | --- | --- |
| Main window | `fixed_platform::configure` returns early when `WAYLAND_DISPLAY` or `XDG_SESSION_TYPE=wayland` is present; no fixed-size hints are written. `work_area::for_display` returns `None` on Wayland. | Compositor policy; Carbon does not disable resize/maximize/fullscreen on Wayland. | Compositor decorations; Carbon tokens inside the client. | AccessKit Unix path may apply, but no Wayland-native evidence. | Explicit gap: Wayland desktop unavailable for verification. |
| Owned child popup | GPUI Floating window; the pinned GPUI implementation asks the compositor for a parented toplevel. | Parenting is compositor-dependent; no explicit owner disable equivalent. | Compositor decorations; themed surface inside. | Not independently verified. | Explicit gap: independent Wayland walkthrough still required. |
| Modal/alert | Same Floating path. | Same as above. | Same as above. | Not independently verified. | Explicit gap. |
| Native file portal | GPUI path prompt / portal, expected to use the portal backend under Wayland. | `picker_open` guards remain. | Native portal chooser. | Not independently verified. | Explicit gap: no Wayland chooser evidence. |

## macOS (AppKit)

| Window class | Creation and owner | Modality and owner disable/restore | Frame, border and theme | Focus and accessibility | Evidence |
| --- | --- | --- | --- | --- | --- |
| Main window | `fixed_platform::configure` sets `NSWindowCollectionBehavior::FullScreenNone` and disables the zoom (`NSWindowButton::ZoomButton`) button; `work_area::for_display` uses `NSScreen.visibleFrame` with a Y-axis flip. | Not applicable (owner). Move, minimize and restore remain normal; maximize/fullscreen entry is suppressed. | Native AppKit caption controls; Carbon tokens inside the client. | AccessKit macOS is not part of the currently documented provider set; screen-reader qualification open. | Code-inspected only; physical macOS hardware gated. |
| Owned child popup | GPUI top-level window; `attach` is a no-op on non-Windows, so there is no HWND-style owner disable. Parenting/child behavior is GPUI/AppKit policy. | Owner disable/restore is not explicitly implemented on macOS; focus restore behavior needs native evidence. | Native AppKit decorations; themed surface inside. | Not independently verified. | Hardware gated. |
| Modal/alert | Same GPUI top-level path. | Same as above. | Same as above. | Not independently verified. | Hardware gated. |
| Native file portal | `rfd::AsyncFileDialog` parented via `dialog.set_parent(window)` on non-Windows. | `picker_open` guards remain. | Native AppKit chooser. | Platform-owned control. | Code-inspected only; physical macOS hardware gated. |

## HWND owner disable and restore (Windows)

The Windows convention is the only platform where Carbon explicitly disables the
owner window while a child popup is open.

1. `popup::open` captures `parent_hwnd = native_handle(window)` before creating
   the child.
2. The child window is created hidden and unfocused so the owner is not left
   interactive before attachment.
3. `attach(parent, child)`:
   - requires both handles;
   - calls `SetWindowLongPtrW(child, GWLP_HWNDPARENT, parent)`;
   - verifies `GetWindow(child, GW_OWNER) == parent`, otherwise fails;
   - calls `EnableWindow(parent, 0)`.
4. On success, `native_owner = Some(parent)` is stored in the popup.
5. On popup release, `enable(native_owner)` calls `EnableWindow(parent, 1)`,
   then the parent is activated and the saved focus handle is restored.
6. If attachment fails, the child is removed and the launcher reports
   "Could not open an owned native window."

This satisfies the close-guard and modality expectations on Windows, but the same
explicit disable/restore is not implemented on Linux, Wayland, or macOS.

## Owner modality checklist (Windows)

`scripts/check-gpui-uia.ps1 -AssertOwnerModality` turns the Windows conventions
above into a repeatable check. It reads the `popup::Kind` declaration from
`crates/gpui-launcher/src/popup.rs`, maps every variant onto a table row, and
walks the disposable review library through each reachable popup:

- **Static coverage:** every declared `Kind` variant needs a row and every row
  needs a still-declared variant, so adding or renaming a kind without updating
  the checklist fails. Two rows are documented as unreachable from the
  disposable flow (ImportPack, CloseGuard) and are reported as skips;
  `-RequireEveryKind` turns a skip into a failure. `Server` is reached on the
  instance Settings tab through the `Set server address` action that every
  unbound profile renders.
- **Structure while open:** the popup has its own HWND, distinct from the
  launcher HWND; `GW_OWNER` is the launcher HWND; the popup HWND is enabled; the
  launcher HWND fails `IsWindowEnabled`; the routed owner UIA control that opened
  the popup reports `IsEnabled=false`; and exactly one visible window other than
  the launcher exists, titled as the row documents.
- **Routes:** each row is opened three times, once per route. Before invoking,
  the opener control is focused and must report `HasKeyboardFocus`. `escape`
  focuses a labelled popup control and posts `VK_ESCAPE` into the popup HWND,
  `dismiss` invokes the documented footer control, and `wm-close` posts
  `WM_CLOSE`. Every route must close the popup on its own: there is no silent
  fallback to a different mechanism.
- **Release:** after every route the popup HWND must be destroyed, no window may
  keep carrying its title, the launcher HWND must be enabled again, the launcher
  UIA root must report enabled, the routed owner control must report
  `IsEnabled=true`, and keyboard focus must be back on that opener.
- **Staged dismissal:** dialogs that stage their cancel (Folders opened from
  "New folder" first leaves the create stage and only then closes) are retried up
  to three times on the requested route; a row fails if its route never closes
  the popup.
- **Parent close:** with App settings open, `WM_CLOSE` is posted to the launcher;
  the launcher must keep running and keep the popup; the popup is then dismissed
  and the launcher must be enabled again with focus on the opener.
- **Evidence:** the run writes `owner-modality.json` and `owner-modality.md`
  beside the other UIA trees in the evidence directory.

Two behaviours need care when reading the report:

- **AccessKit mirrors the projection, not `EnableWindow`.** `accesskit_windows`
  derives `UIA_IsEnabled` from the AccessKit node's `is_disabled` flag
  (`accesskit_windows-0.35.2/src/node.rs:534`). While a popup is open the
  launcher projection marks every routed control disabled
  (`crates/gpui-launcher/src/accessibility.rs`), so the opener reports
  `IsEnabled=false` even though the `Role::Window` root never sets that flag and
  still reports `IsEnabled=true`. The checklist asserts the routed control both
  while open and after close, and also asserts the root stays enabled.
- **Keyboard focus is asserted by default; foreground needs a desktop.** The
  opener is focused before invocation, and every route must restore keyboard
  focus to it. A session without an interactive desktop keeps
  `GetForegroundWindow()` empty, so foreground is recorded per route but only
  asserted with `-RequireInteractiveDismiss`.

On the `CDESK-61` S4 fix run under Windows PowerShell 5.1, all eleven reachable
kinds (including `Server`) closed through every requested route with no fallback,
every routed owner control was disabled while open and re-enabled with focus
restored after close. Foreground stayed `False` because the session had no
interactive desktop.

## Linux conventions

- **Floating windows:** command menus and popups use `WindowKind::Floating` with
  `WindowDecorations::Server` and a stable app id.
- **Transient parent:** GPUI creates a transient for the active X11 parent for
  floating windows; X11 evidence verified the transient hint for both command
  menus and popups.
- **Portal parent:** the active window identifier is supplied to the GTK/portal
  chooser; its transient hint was verified on X11.
- **Focus restore:** `linux::open` captures `parent`, `owner`, and `restore`
  (the focused handle) and restores them on popup release.
- **Work area:** X11 uses RandR plus `_NET_WORKAREA`; Wayland returns `None`
  and lets the compositor own geometry.
- **No Wayland claim:** Wayland compositors are not covered for fixed size,
  work area, or child-window verification.

## macOS conventions

- **Fixed main window:** collection behavior excludes native fullscreen and the
  zoom button is disabled. Size hints are not written through ICCCM because that
  is an X11 mechanism.
- **Work area:** `NSScreen.visibleFrame` is converted to GPUI's top-left
  coordinates and intersected with the display rectangle.
- **Child windows:** no explicit owner disable/restore is implemented; GPUI and
  AppKit own parenting. Native evidence is still required before making a claim.
- **File chooser:** `rfd` is parented through GPUI's window handle on macOS.

## Focus and AccessKit constraints

- **Providers:** AccessKit `accesskit_windows` (Windows UI Automation) and
  `accesskit_unix` (Linux AT-SPI). macOS is not in the documented provider set.
- **Projection:** controls expose actual labels, enabled/selected state, focus,
  visible bounds and supported actions; an accessibility action invokes the same
  operation as the visual control.
- **Modal constraint:** opening a popup disables accessibility actions in its
  owner; closing restores them.
- **Provider threading:** callbacks send bounded requests to the native UI thread,
  which resolves them against current controls.
- **Platform split:** Windows uses the normal system menu provider for File/View
  menus; Linux uses the GPUI accessibility provider for floating command menus.
- **Open items:** Narrator/Orca speech, Windows High Contrast, native Wayland,
  native macOS and exact per-character geometry remain open.

## Unverified platform gaps

| Area | Windows | Linux X11 | Linux Wayland | macOS |
| --- | --- | --- | --- | --- |
| Owner disable and restore | Checked for every reachable popup kind by `-AssertOwnerModality`, including routed control disable/restore | To run | Explicit gap | To run |
| Focus restore on close | Asserted to the opener on every route by `-AssertOwnerModality` | To run | Explicit | To run |
| Caption, border and theme | Merged; re-verify under High Contrast | Compositor dependent | Explicit | To run |
| Close guard during protected task | Merged; keep covered | To run | Explicit | To run |
| Screen-reader focus announcement | Open | Open | Open | Open |

## Verified anchors

| Anchor | Location |
| --- | --- |
| `configure_main_window` | `crates/gpui-launcher/src/shell.rs:19-31` |
| `keep_main_windowed` | `crates/gpui-launcher/src/shell.rs:33-91` |
| Default size constants | `crates/gpui-launcher/src/shell.rs:184-186` |
| Usable/saved placement | `crates/gpui-launcher/src/shell.rs:243-244,315` |
| `allow_close` | `crates/gpui-launcher/src/shell.rs:322-368` |
| Win32 fixed window and DWM frame | `crates/gpui-launcher/src/shell/windows.rs` (`configure_fixed_window`, `apply_frame`, `high_contrast`) |
| Linux floating menus | `crates/gpui-launcher/src/shell/linux.rs` (`open`, `bind_keys`) |
| macOS/X11 fixed policy | `crates/gpui-launcher/src/shell/fixed_platform.rs` |
| Work areas | `crates/gpui-launcher/src/shell/work_area.rs` |
| Owned popup attach/enable | `crates/gpui-launcher/src/popup.rs` (`native_handle`, `attach`, `enable`, `set_app_icon`) |
| Owned windows statement | `docs/gpui.md:72-73` |
| Accessibility behavior | `docs/gpui-accessibility.md:9-34` |
| Shell verification record | `docs/gpui-shell.md` |

## Related work

- `CDESK-113` through `CDESK-117` own caption-bar and global-frame work across
  desktop targets; Windows caption drawing in this crate overlaps `CDESK-115`.
- The detached-map-window study in draft PR #15 is not merged and does not count
  as production evidence.
- Artifacts and native captures stay outside Git per repository policy.