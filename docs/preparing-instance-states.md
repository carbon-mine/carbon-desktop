# Preparing instance states (CDESK-118)

Status: **docs-only UX/state contract**. The runtime, UI and queue behavior described here is **planned/unshipped** as of `origin/main` (`2d80d7abff754028d9fd82e687d232867e5215e0`). No Rust, GPUI, Cargo or accessibility-tree change is claimed by this document. Verification cells that have not been executed are marked **Pending (Not Run)**.

## 1. Ownership boundary

- **CDESK-28** owns *which* artifacts are resolved and verified (client, Mojang libraries, assets, natives, logging metadata; hash/size verification; cold, warm and interrupted preparation).
- **CDESK-118** owns *when* preparation runs and *what the user sees*: the create/import trigger, the request queue and its drain, removal of the manual first-run call-to-actions, the blocked-offline/retry/failed state machine, stale-result discard, and the tests/docs for that UX.
- Neither ticket re-implements `crates/vanilla`'s existing `prepare` / `prepare_reviewed_instance` / `prepare_with` entry points or lock discipline. CDESK-118 relates to CDESK-28, CDESK-25 and CDESK-31, and blocks CDESK-24.

## 2. Verification basis

All code anchors below were checked with `git show origin/main:<path>` against `origin/main` = `2d80d7abff754028d9fd82e687d232867e5215e0`. No Cargo build/test/clippy was run for this docs slice.

Files read for this contract:

- `crates/setup/src/lib.rs`
- `crates/gpui-launcher/src/main.rs`
- `crates/gpui-launcher/src/popup.rs`
- `crates/gpui-launcher/src/view.rs`
- `crates/gpui-launcher/src/data.rs`
- `crates/vanilla/src/lib.rs`
- `crates/vanilla/src/game/mod.rs`
- `crates/vanilla/src/game/view.rs`
- `crates/vanilla/src/game/transfer.rs`
- `crates/vanilla/src/tests.rs`
- `docs/gpui.md`
- `docs/vanilla.md`
- `docs/ci.md`

## 3. Current behavior on origin/main (verified anchors)

- `fn busy()` is `task.is_some() || picker_open` at `crates/gpui-launcher/src/main.rs:715`.
- `fn start_work` is `crates/gpui-launcher/src/main.rs:1261`; it refuses when `busy || self.popup.is_some()` at `crates/gpui-launcher/src/main.rs:1278`.
- The create popup's `fn commit` is `crates/gpui-launcher/src/popup.rs:499`; it builds `ProfileAction::Create` at `crates/gpui-launcher/src/popup.rs:569`, calls `carbon_profiles::change_if_current` at `crates/gpui-launcher/src/popup.rs:580`, then `launcher.set_profiles` at `crates/gpui-launcher/src/popup.rs:591` and `window.remove_window()` at `crates/gpui-launcher/src/popup.rs:593`. It has no preparation hook.
- `launcher.popup` is cleared in two release paths: the popup entity's `cx.on_release` at `crates/gpui-launcher/src/popup.rs:373` (specifically `launcher.popup = None` at `crates/gpui-launcher/src/popup.rs:382`) and the Linux File/View menu window's `on_release` at `crates/gpui-launcher/src/shell/linux.rs:92` (specifically `launcher.popup = None` at `crates/gpui-launcher/src/shell/linux.rs:97`). The drain must run after whichever release path clears `launcher.popup`.
- `fn pack_imported` is `crates/gpui-launcher/src/main.rs:2091`; it sets "Pack imported. Review the instance's remaining requirements." with no prepare trigger.
- `fn pack_has_requirements` is `crates/gpui-launcher/src/main.rs:2149` and is `loader.is_some() || pending_files > 0`.
- The instance Overview state chain lives in `fn personal_detail` at `crates/gpui-launcher/src/view.rs:1277`.
- `struct Setup` is `crates/gpui-launcher/src/main.rs:120`; its `version: String` field is `crates/gpui-launcher/src/main.rs:121`, written at `crates/gpui-launcher/src/main.rs:1154` and `crates/gpui-launcher/src/main.rs:1309`, and is compared at `crates/gpui-launcher/src/main.rs:1140` as a skip-inspection guard (`setup.version == profile.version.id()`), though it is not yet used as a preparation stale guard.
- `Outcome::Review` handling is `crates/gpui-launcher/src/main.rs:1447`; `Outcome::Files` handling is `crates/gpui-launcher/src/main.rs:1454`.
- Vanilla entry points: `prepare` at `crates/vanilla/src/lib.rs:176`, `prepare_with` at `crates/vanilla/src/lib.rs:180`, offline-miss error at `crates/vanilla/src/lib.rs:193`, stale-version rejection at `crates/vanilla/src/lib.rs:220`.
- Pack gating during version resolution is `crates/vanilla/src/lib.rs:152` through `crates/vanilla/src/lib.rs:164`.
- `has_game_install` is `crates/vanilla/src/game/mod.rs:141`; `prepare_reviewed_instance` is `crates/vanilla/src/game/mod.rs:252`; the store lock is taken at `crates/vanilla/src/game/mod.rs:315`; receipt publication is `crates/vanilla/src/game/mod.rs:343`.
- `supports_layout` is `crates/vanilla/src/game/view.rs:546`; `has_instance_view` is `crates/vanilla/src/game/view.rs:557`; `materialize` is `crates/vanilla/src/game/view.rs:592`.
- Reusable verified-object transfer is `crates/vanilla/src/game/transfer.rs:155`.
- `data::review` is `crates/gpui-launcher/src/data.rs:137`; `data::prepare` is `crates/gpui-launcher/src/data.rs:146`; it reuses `carbon_setup::prepare_managed_java` at `crates/gpui-launcher/src/data.rs:162` and reports cancellation at `crates/gpui-launcher/src/data.rs:176`.
- `prepare_managed_java` is `crates/setup/src/lib.rs:158`.
- Fetch-closure test precedent is `crates/vanilla/src/tests.rs:35`; live Mojang check is `crates/vanilla/src/tests.rs:197`.

## 4. Blocking technical finding (current code)

`start_work` cannot be called from `popup.rs`: it refuses while `self.popup.is_some()` (`crates/gpui-launcher/src/main.rs:1278`), and `commit` runs before `on_release` clears `launcher.popup` (`crates/gpui-launcher/src/popup.rs:373` through `crates/gpui-launcher/src/popup.rs:396`). An auto-prepare enqueued inside the popup would be silently dropped.

Planned resolution (AP-3, **unshipped**): arm `pending_prepare` while the popup is open, then drain it after `launcher.popup = None` in whichever release path clears it (`popup.rs:382` or `shell/linux.rs:97`).

## 5. Target UX state model (planned/unshipped)

All rows below are **planned/unshipped**. Derive state from the inputs the current `personal_detail` block already reads (`setup`, `install_activity`, `pack_blocked`); do not add a second state model.

| State | Title | Description | Primary action | Notes |
| --- | --- | --- | --- | --- |
| Transient first frame | `Preparing instance` | First frame before task state is available | None | No focus stealing on auto-start |
| Task running | `Preparing instance` | Live phase/meter from `Activity` | `Cancel preparation` | Reuses existing cancel/progress rendering |
| Blocked offline | `Preparation blocked offline` | Specific missing prerequisite | `Retry preparation` | Classified `BlockedReason`, never stringly |
| Other error | `Preparation needs attention` | Failure text | `Retry preparation` | No automatic retry loop |
| Settled | `Game files ready` | Play/account hint | `Verify game files` | Steady-state integrity check remains explicit |
| Pack-blocked | `Modpack requirements` | Pack summary | Existing requirements flow | Unchanged by this ticket |

Removed first-run call-to-actions (must be **absent from the accessibility tree**, not merely hidden):

- `Review installation` / `Retry installation` / `Install instance` (`crates/gpui-launcher/src/view.rs:1400`, `crates/gpui-launcher/src/view.rs:1411`, `crates/gpui-launcher/src/view.rs:1413`)
- `Game files are cached` / `Prepare from cache` (`crates/gpui-launcher/src/view.rs:1444`, `crates/gpui-launcher/src/view.rs:1449`)
- `Prepare this instance` / `Review repair` / `Review install` (`crates/gpui-launcher/src/view.rs:1461`, `crates/gpui-launcher/src/view.rs:1472`, `crates/gpui-launcher/src/view.rs:1474`)

Retained steady-state controls:

- `Game files ready` / `Verify game files` (`crates/gpui-launcher/src/view.rs:1423`, `crates/gpui-launcher/src/view.rs:1435`)
- `Review installed launch inputs` (`crates/gpui-launcher/src/view.rs:1568`) for settled instances only
- Hint at `crates/gpui-launcher/src/view.rs:1584` becomes conditional on settled state

## 6. Triggers and queue (planned/unshipped)

Planned queue semantics: capacity one armed request plus one retry slot; drain at most once per release/frame; never while `busy()`; no timers, sleeps or polling loops.

| Trigger | Arm condition | Auto-prepare? |
| --- | --- | --- |
| Profile create | `set_profiles` for create only | Yes |
| `.mrpack` import | `imported_pack.loader.is_none() && imported_pack.pending_files == 0` | Yes only when eligible |
| Startup/resume | Selected profile only; eligibility is receipt-based and one-shot (see ordering rule below) | Yes, once |
| Edit | Preference change, not creation | No |
| Clone | CDESK-32 decision | No (planned) |

Startup eligibility and ordering (planned/unshipped; proposed design, owner decision pending on the exact one-shot flag):

- Evaluation happens **after** the asynchronous inspection callback resolves and inserts `Setup` (`receipt: None`) for the selected profile (see `choose_personal`, `crates/gpui-launcher/src/main.rs:1112` and `:1153`). It is not evaluated synchronously before inspection completes.
- Eligibility is **receipt-based, not Setup-based**: a selected profile is eligible when it has no receipt (`setup.receipt.is_none()`), **including a `Setup` that contains an `inspection` but no receipt**. A `Setup` that carries a receipt is never re-armed. A `Setup` field alone is not a durable receipt; only `receipt` counts.
- **One-shot**: the startup trigger arms at most once per selected `(profile_id, version)` via an arm key (or equivalent boolean), so an interrupted preparation re-arms exactly once and does not loop on repeated frames or re-selection.
- **Guarded**: never arm while `busy()`, while pack requirements exist (`pack_has_requirements`), when the profile/version changed, when a request is already armed, or when a receipt exists. Duplicate enqueue is prevented by the single task slot plus the `(profile_id, version)` key comparison (never by timing).

Assumption (owner decision): the one-shot arm key is a separate flag/map keyed on `(profile_id, version)`, not the presence of `Setup`, because `Setup` is recreated by inspection and must not be treated as a durable receipt.

Eligible import post-import message becomes "Pack imported. Preparing the instance." Ineligible imports keep "Pack imported. Review the instance's remaining requirements." and remain pack-blocked.

Drain rules:

1. Drop the request if the profile vanished.
2. Drop the request if its version changed.
3. Otherwise call `start_work(Some(profile), None, "Preparing instance", true, cx, …)` producing `Outcome::Prepared`.
4. Never drain while `busy()`.

## 7. Offline refusal triggers (planned/unshipped)

Classification is an enum (`BlockedReason`), and tests assert the variant, not copy.

Planned variants:

- `OnlineRequired`
- `ManagedJavaRequired`
- `PrerequisitesMissing { metadata, objects, java }`
- `UnsupportedLayout`
- `PackRequirements`
- `VersionChanged`

Behavior:

- Offline-with-cache: prepare with no network; may yield `MaterializedOffline`.
- Offline-without-prerequisites: return `Blocked(PrerequisitesMissing)` and create no files.
- Pack with loader or pending files: `Blocked(PackRequirements)` even online.
- Version changed mid-flight: `Blocked(VersionChanged)`; previous generation preserved.
- macOS/ARM64 private views: `UnsupportedLayout` with an explicit message; no silent failure and no simulated success.
- Managed JDK download stays in the same automatic step when needed.

## 8. Retry behavior (planned/unshipped)

- A blocked state offers `Retry preparation`.
- `auto_prepare_retry` is consumed on the next frame after a `Blocked` state.
- Retry uses the same single task slot; no per-profile parallel prepares.
- Cancellation remains cooperative; verified objects remain reusable and the stage recoverable.
- Closed mid-prepare is allowed; the next launch re-arms and resumes.
- Profile creation is never rolled back by a preparation failure.

## 9. Stale-result cancellation and supersession rules (planned/unshipped)

- Duplicate enqueue is prevented by the single task slot plus a `(profile_id, version)` key comparison, never by timing.
- The version captured at arming is compared against the live profile and `receipt.version` before writing `Setup`.
- `Setup.version` is compared at `crates/gpui-launcher/src/main.rs:1140` as a skip-inspection guard (stored setup matches the selected profile's version), but it is not currently used as a preparation stale guard; the planned stale-guard design must reconcile with that existing comparison rather than introduce the first one.
- Vanilla already rejects a version change during preparation at `crates/vanilla/src/lib.rs:220`; the result is discarded and the previous generation remains reusable.
- Outcome handling: `Ready { already: false }` clears plan, sets receipt/inspection, message "Instance prepared."; `Ready { already: true }` reports "Instance is already prepared." with no state churn; `Blocked` sets `setup.error`, clears plan, offers retry, and never loops.
- Removal while preparing must fail closed; CDESK-31 owns removal, but this story must expose the running-prepare state.

## 10. Accessibility contract (planned/unshipped)

- Phase text uses `Role::Status`.
- Blocked/error uses `Role::Alert`.
- Progress uses the existing `accessibility.progress`.
- Buttons use the existing `command` helper with stateful labels `Cancel preparation`, `Retry preparation`, and `Verify game files`.
- Removed controls must be absent from the accessibility tree; asserting absence is the acceptance criterion for "manual prepare is gone."

## 11. Verification matrix

No verification has been run for this docs slice. All cells are **Pending (Not Run)**.

| Check | Command / method | Status |
| --- | --- | --- |
| Design seed | `python design-system/verify_seed.py` | Pending (Not Run) |
| Format | `cargo fmt --all -- --check` | Pending (Not Run) |
| GPUI build | `cargo build --locked -p carbon-desktop-gpui` | Pending (Not Run) |
| Workspace tests | `cargo test --locked --workspace` | Pending (Not Run) |
| Clippy | `cargo clippy --locked --workspace --all-targets -- -D warnings` | Pending (Not Run) |
| Vanilla unit tests | `cargo test --locked -p carbon-vanilla` | Pending (Not Run) |
| Live Mojang metadata check | `cargo test --locked -p carbon-vanilla live_mojang_metadata_and_offline_reopen -- --ignored --nocapture` | Pending (Not Run) |
| Accessibility tree absence of removed CTAs | Windows UIA / Linux AT-SPI harness | Pending (Not Run) |
| Offline-without-prerequisites blocked state | Fixture-injected fetch closure | Pending (Not Run) |
| Stale version discard | Fixture-injected version change | Pending (Not Run) |

## 12. Non-goals / out of scope

- No gameplay, save or runtime qualification.
- No modloader resolution or pack dependency installation (CDESK-34/35/40).
- No protected launch, account or entitlement work (CDESK-19/20/22/23, CDESK-14-17).
- No profile archive/remove lifecycle changes (CDESK-31).
- No macOS/ARM64 private-view support.
- No new download, lock or cache code; preparation reuses `prepare_reviewed_instance`, `Store::lock`, and `view.lock`.

## 13. Implementation slices (planned/unshipped)

- AP-1: `crates/vanilla` idempotent `ensure_prepared` (additive).
- AP-2: `data.rs` one operation with classified outcome.
- AP-3: `main.rs` + `popup.rs` queue.
- AP-4: `view.rs` first-run CTA replacement.
- AP-5: docs and evidence (`docs/gpui.md`, `docs/vanilla.md`, `docs/profiles.md`, `docs/gpui-accessibility.md`, accessibility scripts).
