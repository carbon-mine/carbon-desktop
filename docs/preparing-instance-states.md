# Preparing an instance (CDESK-118)

**Proposal only.** Today, creating a profile or importing a pack saves it without starting an installation. Automatic preparation, startup recovery and the retry states below are **not shipped**. This document does not authorize changing the approved combined Library or replacing the download review.

CDESK-118 describes **when** preparation starts and **what the player sees**. CDESK-28 owns **which files** are required and how they are verified. Keep [profile authoring](profiles.md) independent of installation. Reuse [vanilla preparation](vanilla.md), [managed Java](runtime.md) and their locks through named Tauri operations. Pack metadata grants no download or launch authority. See the [desktop boundaries](adr/0001-desktop-boundaries.md).

## Current Tauri and Svelte behavior

Source baseline: `f657f9ab` on `main`.

- **Create.** [Svelte `editProfile`](../src/App.svelte) calls [`edit_profile_dialog`](../src-tauri/src/dialogs/mod.rs). Rust commits with `change_if_current` and returns the profiles and `selectedId`. A prompt or validation response is not a save. Create, edit and clone share this path.
- **Import.** [`import_pack`](../src-tauri/src/main.rs) reserves the picker, reviews the local `.mrpack`, asks for confirmation and calls `import_reviewed`. On success, `importPack` refreshes the Library and selects the returned ID. The Library uses [`packAwaitingSupport`](../src/ui/library/types.ts) to show **Pack preparation pending** for a loader or outstanding files. [Rust `selected`](../crates/vanilla/src/lib.rs) independently refuses vanilla preparation in either case.
- **Selection.** `readCachedSetup` requests `inspect_vanilla_profile` offline, once per `setupKey` (profile ID and Minecraft version). It skips blocked packs and leaves a cache miss for manual setup. The [setup report](../crates/setup/src/lib.rs) distinguishes a matching game cache receipt (`gameFilesCached`) from a matching private view (`gameFilesPrepared`). Neither an inspection nor Svelte's in-memory `fileReceipts` is the durable record. These checks are not a full rehash.
- **Manual preparation.** The [combined Library](../src/ui/library/CombinedLibrary.svelte) renders the `detailActions` snippet from `App.svelte` in Overview. In `runGameSetup`, **Review install** calls `plan_game_files`. **Install instance** runs `install_profile_java` if needed and supported, then `prepare_game_files` with the reviewed metadata digest. **Prepare from cache** and **Verify game files** request offline game preparation, not a Java download. [Rust](../crates/vanilla/src/game/mod.rs) checks the pin and layout, verifies objects and publishes a cache receipt before [materializing the private view](../crates/vanilla/src/game/view.rs).
- **Admission.** `editProfile` and `importPack` keep `busy` set through selection. Calling `beginWork` there would return early because `personalDisabled` is true. Independently, [Tauri `SetupJobs`](../src-tauri/src/setup.rs) admits one reserved job at a time, not a queue. The picker, Java and game jobs use separate reservations; inspection and planning do not reserve that slot. `cancel_java_install` and `cancel_game_files` target the matching profile and job kind.
- **Results.** `runGameSetup` checks the returned profile ID, version and `metadataSha1` against the captured inputs. `refreshPreparedProfile` inspects again offline. The `java-progress` and `game-files-progress` listeners filter by profile and action, not by attempt. These commands return error strings, not classified offline outcomes.

## Proposed triggers and exactly-once dispatch (unshipped)

| Event | Automatic request |
| --- | --- |
| Successful personal create | Arm once for the saved ID and version, only in create mode. |
| Confirmed `.mrpack` import | After refresh confirms the imported profile, arm once only if `loader.is_none()` and `pending_files == 0`. Otherwise keep the pack requirements visible, even online. |
| Edit, clone, preview, dismissal, failed save/import or ordinary selection | None. Never replay a create or import to retry preparation. |
| Startup after interruption | Consider only the selected profile after asynchronous inspection completes. Apply the same pack gate. Skip a matching receipt with a completed private view. A metadata report alone must not suppress recovery. If only the cache receipt exists, resume the missing private view rather than assume readiness. |

1. Keep one pending request and one explicit retry slot. Key requests by `(profile ID, version)`. Coalesce duplicate signals, including selection and startup callbacks racing a save. Do not overwrite pending work or start parallel preparations.
2. Wait for the editor or picker to close, `busy` to clear, the Library to be current and the job slot to be free. Drain at most one request per release. If still busy, retain it for the next release, without polling, sleeps or timers. Recheck eligibility before admission.
3. Admit **exactly one automatic attempt per eligible key per session**. Record admission separately from cached reads, reports and receipts. Rerenders, repeated inspection, reselection and job completion cannot trigger another attempt. On a later startup, resume incomplete work once for the selected profile only. The startup policy and representation of the one-shot guard still need owner review.

## Proposed player states (unshipped)

| State | What the player sees and can do |
| --- | --- |
| Queued or running | **Preparing instance** from the first frame. Show real phase and progress when available. Include managed Java when required. Offer **Cancel preparation** during work. |
| Blocked offline | **Preparation blocked offline**. Identify missing or damaged metadata, objects or Java. Offer **Retry preparation**. |
| Failed or cancelled | **Preparation needs attention** with the reason, or **Preparation cancelled**. Offer **Retry preparation** without undoing the saved profile or import. |
| Pack blocked or unsupported | Keep **Pack preparation pending** for unresolved requirements. Explain unsupported layouts separately. Do not imply private installation support on macOS or ARM64. |
| Settled | **Game files ready** with explicit **Verify game files**. Keep **Review installed launch inputs** limited to eligible non-imported profiles. Account, Java and protected launch requirements remain separate. |

**Offline and retry.** Classify failures in Rust, not by matching message text. With all prerequisites verified locally, finish the private view without network access. On an offline miss, make no network request, create no installation files and leave the prior installation intact. Never silently switch online. Only a player retry arms a fresh attempt through the same admission checks; repeated clicks coalesce. Neither a failure nor reconnecting schedules a retry.

**Cancellation and stale work.** Cancel cooperatively, stop before the next phase and wait for the worker to release its reservation. Preserve verified objects, the previous generation and private player data. Recheck the live ID and version before dispatch and before accepting results; also match the attempt and metadata digest once known. Drop obsolete progress, errors and receipts after cancellation, removal, version change or supersession. Never apply a result to the newly selected instance. A matching already-prepared result needs no reinstall.

**Accessibility.** Keep the Overview and readiness summary consistent. Announce phases with `role="status"`, failures with `role="alert"` and use labelled progress and keyboard-operable buttons. Automatic work must not move focus. In the proposed first-run flow, remove **Review install**, **Install instance**, **Download game files** and **Prepare from cache** from the accessibility tree, not just visually. Retain explicit verification after preparation.

## Acceptance checks for a future implementation (not run)

- Count admissions with synthetic create/import results, cancelled dialogs, both pack blockers, busy releases, duplicate callbacks, delayed startup inspection and repeated selection. Check zero attempts for excluded cases and completed instances, one per eligible key and one more only on explicit retry.
- Exercise warm, cold and damaged offline inputs with network access forbidden. Assert classified reasons and unchanged prior content. Interrupt during Java and game transfer, reopen, and check reuse. Change the version or pin mid-flight and deliver late results after cancellation or removal.
- Follow the [build and native review runbook](implementation.md) and [CI checks](ci.md). Inspect keyboard focus, announcements, progress and absent first-run actions in the native accessibility tree. Neither source review nor a frontend build qualifies native behavior or gameplay.
