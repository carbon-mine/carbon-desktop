# Data retention contract

This document defines the production data classes Carbon Desktop stores on disk, the preservation guarantees that apply during upgrades, uninstalls and reinstalls, and the explicit deletion modes planned for instance removal. It is a contract for implementation and review. Where behavior is not implemented or not natively verified, this document states that boundary instead of claiming it.

Fixture-library behavior is documented separately in [Local fixture storage](storage.md). Personal profile metadata is documented in [Personal vanilla profiles](profiles.md).

## Data-class inventory

The paths below are described relative to the app-owned library/data root unless noted otherwise. The exact OS location of that root depends on the packaged desktop build and platform. This contract describes classes of data, not user-specific paths.

| Data class | Representative paths | Owner / contents | Default retention expectation |
| --- | --- | --- | --- |
| Personal indexes and sidecars | `personal/profiles.json`, `personal/profiles.lock`, `personal/java.json`, `personal/library-mode.json`, `personal/folders.json`, `personal/instance-targets.json`, related `.tmp`/recovery sidecars under `personal/` | App-owned profile metadata, Java selection, library presentation mode, folders, saved destinations/labels, and writer lock/recovery state. | Preserved by default across normal app upgrades and reinstalls when the same app-owned data root remains present. Not deleted implicitly by version changes. |
| Instance player data | `instances-v1/<profile-id>/game/` | Player-owned or player-created data for that instance: saves, settings, logs created by gameplay, screenshots, resource packs, shader packs, servers/config files and other files written under the game working directory. | Preserved by default. This is the primary class protected by upgrade, uninstall and reinstall recovery. It may only be deleted by an explicit user-confirmed deletion mode that states instance data deletion. |
| Instance app-owned content view | `instances-v1/<profile-id>/content/`, `instances-v1/<profile-id>/content/.carbon-view.json` | Replaceable app-owned prepared game content for a profile: verified client/libraries/assets/natives layout bound to a profile/version/platform. | Replaceable and rebuildable from verified sources/caches when available. It may be retained across upgrade/reinstall for convenience, but it is not player-authored data. Explicit full removal may delete it; keep-player-data removal modes should retain `game/` and may retain or rebuild `content/` depending on the implemented mode. |
| Instance content lease | `instances-v1/<profile-id>/view.lock` | Cooperative OS file lock used to serialize content publication and defer replacement while a content reader/launch lease is active. | Not player data. It may remain as an ordinary file artifact, but process exit releases OS locks. Retention/removal flows must treat an active lease as a stop condition, not as data to delete through. |
| Shared game file objects and receipts | `game-files-v1/objects/`, `game-files-v1/active/`, `game-files-v1/generations/` | Verified immutable game payload objects and app-owned receipts/generation records shared across profiles. | Preserved by default. Shared objects may be referenced by more than one instance; deleting one instance must not delete shared objects that may still be referenced. Conservative retention is required until reference ownership is proven. |
| Vanilla metadata cache | `vanilla-metadata-v1/` | Verified version JSON, asset indexes, and related metadata cache objects/pins used for preparation and offline checks. | Replaceable app-owned cache. Preserved by default across upgrades/reinstalls when present; safe to rebuild by preparing online when policy and connectivity allow. Explicit full removal may delete it. |
| Logs and temporary/staging files | App logs, diagnostic exports explicitly created by the user, `.tmp`/staging directories, interrupted publish scratch files, pack-import staging, clone/export staging, download staging | Operational data and recovery artifacts. Some staging files indicate interrupted operations and must be handled conservatively. | Temporary/staging files are not player data and may be cleaned up by the specific recovery flow that owns them, but cleanup must be conservative and crash-safe. Logs may be retained for diagnostics unless the user explicitly chooses removal; diagnostic exports are user-created files and should be treated as user-chosen outputs. |
| Credentials and account boundaries | OS credential store/keyring entries, session/account broker state, tokens, secrets, private keys | Sensitive account material. Long-lived credentials belong in OS-backed or otherwise protected storage, not in profile JSON or export artifacts. | Never implicitly copied into player-data exports or deletion reports. Upgrade/reinstall behavior depends on the credential storage boundary: OS keyring entries may survive app reinstall when the same OS user/profile retains them, but this is a boundary to document and verify per platform, not an assumption for player-data recovery. Any full-removal mode that claims credential deletion must be explicitly scoped and natively verified. |

## Default preservation guarantees

The following guarantees are the default contract for production data:

- **Upgrade:** Installing a new version over an existing installation preserves the app-owned data root by default. Existing personal indexes, sidecars, instance player data, and shared caches remain readable unless a documented migration changes their format. Format migrations must be explicit, versioned, and failure-safe.
- **Uninstall:** An OS uninstall removes application binaries/package registration as defined by that platform's installer. It must not be described as deleting player data unless that behavior is separately implemented, explicitly disclosed, and natively verified. Player data and personal indexes should remain in the app-owned data root by default.
- **Reinstall:** Reinstalling or launching a newer build against an existing data root must recover existing personal indexes and instance player data when files are intact. The app must not silently reinitialize an existing library/index as if it were first launch.
- **Malformed data:** Malformed, missing, unsupported, or partially written metadata is preserved. The app reports an actionable error and asks for an explicit recovery action or a known-good backup restored with the app closed. It does not silently overwrite, delete, or replace the damaged data.
- **Shared cache conservatism:** Shared immutable objects in `game-files-v1` and replaceable metadata in `vanilla-metadata-v1` are not player data, but they are not casually deleted during instance removal. A removal flow must be conservative when object ownership is ambiguous.

## Explicit deletion modes

Deletion choices must be explicit, scoped, and confirmed by the user before any destructive action. The first implemented slice should prefer the least destructive action and must not present a silent or ambiguous "remove everything" shortcut.

| Mode | Intended scope | Player data (`instances-v1/<id>/game`) | App-owned content/cache | Status |
| --- | --- | --- | --- | --- |
| Keep files / remove instance registration | Remove the selected profile/library registration and related app-owned instance bookkeeping while preserving player data on disk. | Retained. | Shared caches retained; instance-local replaceable content may be retained or cleaned only when ownership is unambiguous and the mode says so. | Planned. Depends on CDESK-31 removal/archive primitives and a retained-files report. |
| Delete instance data | Remove the selected instance's player data after explicit confirmation. | Deleted for the selected instance only. | Shared `game-files-v1`/`vanilla-metadata-v1` objects retained unless a separate, proven-safe cleanup path exists. Other instances are unaffected. | Planned. Requires CDESK-31 lifecycle semantics, active-lease refusal, and exact scope reporting. |
| Full launcher data removal | Remove launcher-managed data classes covered by the selected removal scope. | Deleted only when the user explicitly selects a mode whose scope includes player data. | Launcher-managed caches/indexes/content removed according to the documented scope. OS credential-store deletion is separate and only included when explicitly implemented and disclosed. | Planned / platform-specific. Do not claim this mode exists until implemented, scoped, and natively verified per target. |

**Implemented today (as of this contract slice):** Carbon Desktop has no production instance removal/archive/export UI and no full-removal flow. The profiles crate does not automatically back up data or delete profiles. Users can inspect/open instance folders, but deletion is not an app-managed lifecycle operation.

**Planned (CDESK-31 and follow-ups):** CDESK-31 defines archive/remove lifecycle primitives and journaled removal semantics. CDESK-48 extends those primitives with retention modes, retained-files reporting, and upgrade/uninstall/reinstall recovery evidence. Any implementation must align with CDESK-31 rather than creating a parallel deletion path.

## Corrupt-index preservation rules

Indexes, sidecars, receipts, and metadata files are app-owned state. When they are damaged or unreadable, preservation is more important than availability:

- **Preserve bytes:** Do not delete, truncate, rename over, or silently rewrite a malformed or unsupported index/sidecar.
- **Fail closed:** Reads and writes that depend on the damaged state must fail with an actionable error. The error should identify the affected data class or file role without exposing secrets or unrelated private paths.
- **No silent reinitialization:** A missing index beside existing profiles, caches, backups, or instance data is treated as an inconsistency, not a first launch. The app must not create a fresh empty index in that case.
- **Recovery path:** Recovery is an explicit user action, such as restoring a known-good backup of the complete data directory with the app closed, or a separately implemented repair tool that preserves the original damaged file.
- **Partial-write safety:** Interrupted writes must leave either the old complete file or the new complete file in place. Temporary/staging files may be ignored or cleaned up only by the owning recovery path, and only when doing so cannot destroy the last good state.

## Safety boundaries for deletion and recovery

- **Active lease/run refusal:** Never delete or move instance player data or replaceable content while a content lease or running game/process tree may still be using it. Fail closed when the state cannot be ruled out.
- **No symlink/reparse traversal:** Retention scans, retained-files reports, and deletion walks must use `symlink_metadata`/ordinary-file checks and refuse to follow symlinks, junctions, Windows reparse points, or special files.
- **Conservative shared ownership:** Shared immutable caches are removed only when ownership is unambiguous. Otherwise keep them and report them as retained.
- **Redaction:** Reports and UI summaries list data classes, app-owned roots, and selected instance identifiers/names as needed for user understanding. They must not include credentials, tokens, keyring secrets, or unrelated user-owned paths.
- **Platform honesty:** Windows, Linux, and macOS installers/uninstallers and credential stores have different behavior. A claim about uninstall or credential removal is only valid for the platform/build where it was implemented and natively verified.

## Verification coverage for the preservation guarantees

The upgrade, reinstall, and malformed-data guarantees are covered at unit level in `crates/profiles/src/recovery_tests.rs` (CDESK-48 slice 3) against disposable synthetic library roots. The tests prove an upgrade reread on the same root preserves the personal library files, the seeded save, and the seeded resource pack byte for byte — the app-owned data those tests assert on, not every app-owned byte (import staging still writes its own completion markers by design) — that a reinstall over an existing root reopens the library without reinitialising it, that a missing index beside existing data is reported without reinitialising, the existing bytes preserved verbatim, that a corrupt index is preserved verbatim, reported with an actionable error, not repaired, and that links inside an instance tree are skipped without being followed. OS uninstall behavior is not covered here; it requires packaged-build and native per-platform verification in the acceptance matrix. Deletion modes remain planned behind CDESK-31.
