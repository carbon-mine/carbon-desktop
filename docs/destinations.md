# Saved destinations and Quick Play

This document defines the saved multiplayer destination contract for ordinary instances, the boundary for planned favorites and recents, and the Quick Play capability that stays off by default. It extends [instance launch targets](instance-launch-targets.md) and [server-bound instances](server-bound-instances.md). It separates destinations that exist today from behavior that is planned and not implemented.

Only the saved-destination record, its editor and its review surface exist in this checkout. Favorites, recents and Quick Play argument planning are planned and described here as a contract. Direct join is not implemented.

## Saved destinations today

An ordinary instance can keep independent launcher destinations. Each entry holds a stable UUID, a launcher-only name and a validated address. Names are trimmed and limited to 80 characters without control characters, and the destination list is bounded by a 4 MiB per-instance preference file rather than a destination count. Editing resolves the entry by UUID, so two entries with the same name and address remain distinct. Removing an entry that is the current selection clears the selection in the same transaction. The model, actions and limits are in [`crates/profiles/src/targets.rs`](../crates/profiles/src/targets.rs).

Destinations are part of that instance's launch-target preferences in `personal/targets-<id>.json`. The file also holds the selection and custom save labels, carries a revision, and is written through the shared profile lock and the atomic publish path. Adding a favorite or a recent entry to this file is not allowed: the record uses `deny_unknown_fields`, so an older build sharing the library would fail to read the whole file instead of ignoring a new field. Favorites and recents therefore belong in a separate sidecar described below.

A dedicated server-bound instance never uses this list. It keeps one address with the instance and hides the general chooser; the loader rejects the shared operations with a dedicated message. Binding an ordinary instance leaves its destinations stored, so they return if the binding is removed.

Opening the chooser, selecting a destination, editing it, removing it or copying its address are review actions only. They start no process, send no server request, look up no DNS name and record no visit. The only transformation applied to an address is normalization.

## Importing a vanilla `servers.dat` (opt-in)

The Home switcher offers **Import servers…** for the selected ordinary instance. It opens a file picker (filtered to `.dat` on Windows and macOS; the Linux portal picker has no extension filter, so the content checks below are the real gate), reads the chosen vanilla `servers.dat` and offers each entry as a saved destination with a fresh stable UUID, the entry name as the label and the entry address normalized by the same parser. Nothing is imported automatically and no Minecraft installation is scanned or modified.

The file is untrusted local input and is read by a bounded reader in [`crates/profiles/src/servers_dat.rs`](../crates/profiles/src/servers_dat.rs): the gzip container is checked by hand against an 8 MiB source cap and then inflated by `flate2` with the 8 MiB decompressed cap enforced while reading, and the NBT tree is decoded by hand with at most 4096 entries, a 64-byte name cap, a 255-byte address cap and a small nesting limit. Truncation, trailing bytes, unknown tags, a wrong list element type, bad UTF-8 in a field the import reads and oversized compression are all refused with a typed message. Icons are skipped by length and never decoded.

The import is refuse-entire. If the merged list would exceed the import's 64-entry bound, if any address fails validation, or if the file fails to parse, the whole import is refused with a message naming the cause (the merged-limit refusal also reports present, incoming and limit counts), and `targets-<id>.json` is left byte-identical. Entries whose normalized address already exists for that instance are skipped and reported, not treated as an error. Changes are published once through the existing single-row compare-and-swap under the profile lock, so every existing row, label and selection survives untouched. A bound instance never shows the action.

## Address normalization

An address is parsed once and stored in normalized text. A DNS name is lowercased, an IPv4 address is canonicalized, and an IPv6 address is kept inside brackets with an optional port. A port must be 1 to 65535. Input is limited to 260 ASCII characters. Numeric-only host labels are refused rather than guessed as an address. The parser never resolves a name and never contacts the destination. The exact stored text is what the launcher displays and copies, and it is not evidence that the destination exists, is online or accepts this client. The parser is in [`crates/profiles/src/server.rs`](../crates/profiles/src/server.rs).

## Favorites and recents sidecar (planned)

Favorites and recents are planned in a new per-instance sidecar, `personal/destinations-<id>.json`, with an explicit format version 1 and a revision. The file is separate from `targets-<id>.json` for compatibility and for failure isolation.

| Field | Contents | Rules |
| --- | --- | --- |
| `format` | Sidecar format version. | Must be exactly `1`. An unknown version is reported, never migrated in place. |
| `revision` | UUID for conflict detection. | Must be a random UUID. A stale write is refused and the caller refreshes. |
| `favorites` | Destination UUIDs marked as favorites. | Unique, each must resolve to a saved destination at read time. An unknown UUID is dropped from presentation, not deleted from the file. |
| `recent` | Bounded list of destination UUIDs, most recent first. | Deduplicated on use, capped, and ordered by the last recorded attempt. |

Only an executed launch attempt may move a destination into recents or advance its last confirmed phase. The phase recorded from CDESK-26 evidence distinguishes a started game process, an attempted connection and an independently verified join; those are never collapsed into "joined". A review action cannot advance any of them, so a destination that has never been attempted is shown as "never confirmed" even when it is selected or copied.

The sidecar is advisory. When it is absent, the launcher shows no favorites and no recents and does not create the file until the user acts. If it is unreadable, oversized, carries an unknown format version or contains a malformed record, the launcher presents no favorites and no recents, reports the limitation, and leaves the file untouched for recovery. A sidecar failure must never rewrite, block or fail a `targets-<id>.json` read or write. Writes use the same lock and atomic publish path as the target preferences, and a corrupt sidecar is preserved rather than replaced with an empty file.

Removing a destination also removes its favorite entry, its recent entry and its selection, matching the behavior the target preferences already apply within their own transaction. Two instances keep independent favorites and recents, and a bound instance never exposes the general destinations surface.

The sidecar is not implemented in this checkout. No favorites or recents are written today.

## Quick Play capability (default off)

Mojang's launch contract can pass a destination directly with `--quickPlayMultiplayer` and a save directory with `--quickPlaySingleplayer`, gated by the manifest's conditional feature rules. Carbon's planner deliberately reports every Quick Play feature as disabled: `has_quick_plays_support`, `is_quick_play_singleplayer`, `is_quick_play_multiplayer` and `is_quick_play_realms`. A conditional group that requires any of them is not selected, and an unknown feature token is a typed denial rather than a silent default. The game-argument table likewise rejects `${quickPlaySingleplayer}` and `${quickPlayMultiplayer}`, so a manifest carrying them fails as an unsupported argument instead of producing a partial vector. The relevant planner code is in [`arguments.rs`](../crates/vanilla/src/game/launch/arguments.rs), and the absence test is in [`tests.rs`](../crates/vanilla/src/game/launch/tests.rs).

Planned work makes the capability an explicit planner input rather than a constant:

1. Model the four Quick Play features as capability inputs, all false by default, and keep the absence test green.
2. Accept typed Quick Play game arguments only when the corresponding capability is enabled.
3. Normalize a multiplayer target through the same address parser used for saved destinations, and accept a single-player target only as an exact safe save-directory identifier that is neither absolute nor traversing.
4. Keep `is_quick_play_realms` false even for a future reviewed manifest. Realms remains out of scope.

The capability must not be inferred from manifest data alone. A future Mojang manifest change would otherwise silently add arguments to every plan. Enabling it requires a reviewed, corpus-qualified manifest entry and an exact supported game and loader combination; the corpus check pins the manifest hash and refuses unreviewed input. See [`corpus.rs`](../crates/vanilla/src/game/launch/corpus.rs) and [launcher modes and worlds](discovery/library-modes-worlds.md).

Argument selection must stay platform-separated. The existing OS and feature rules resolve for the actual platform before a typed Quick Play pair is appended, and the version's own metadata must supply the save-directory or address value. A Quick Play pair is never synthesized from a launcher preference.

With the capability off, every planned argument vector stays byte-identical to today's output. Enabled capability is planned and tested only; this slice executes nothing.

## Gating before direct join

Quick Play is the mechanism, not the authorization. A direct join remains blocked until all of the following are true:

- **Exact combination.** The game version, loader and installed pack are a qualified combination. An unqualified loader or a pack with pending files keeps the current denial and explanation.
- **Fresh state.** The bound host and port, the active signed-in account, the entitlement, the installed pack and the protected runner are re-read immediately before launch, not reused from when the chooser opened.
- **Account gate.** The account service supplies a fresh, single-use play decision covering entitlement, multiplayer permission and session. See [play authorization](play-authorization.md).
- **Runner gate.** CDESK-26 J5 and its protected runner gates own process start, connection and evidence. Quick Play planning must land before any join work, because enabling the capability without the runner would promise a join that cannot be verified.
- **Verification.** Evidence must record game process start, attempted connection and an independently verified in-game join as separate observations, and must include a stopped or unreachable destination, a mismatched pack and the manual fallback.
- **External dependencies.** CDESK-14, CDESK-15, CDESK-19, CDESK-20, CDESK-22 and CDESK-23, plus a real authorized server bound to the instance, gate the live half. The sidecar and planning slices do not depend on them.

Until those gates are met, the supported behavior is the manual one that exists today: **Copy server address** puts the exact stored text on the clipboard, and the user pastes it into a compatible Minecraft installation they open themselves. **Open Minecraft** is offered only after an ordinary protected launch path exists; it is not a substitute for a qualified join. The GPUI surface states what will and will not happen before the user acts. The former Svelte/Tauri shell is a historical visual reference and has no destinations interface.

## Scope decisions

The following are recorded as out of scope rather than deferred implicitly:

- Direct join execution and any automatic connection.
- LAN discovery or advertisement.
- Realms, including any Realms Quick Play argument.
- Invitations, invite links and friend or party flows.
- Service-specific routes such as proxy, transfer or provider handoff protocols.
- Server status pings or MOTD, player-count and latency display.
- Address bookmarks inside `profiles.json` or any profile field.

## Failure states

| Condition | Expected behavior |
| --- | --- |
| Sidecar unreadable or malformed | Present no favorites or recents, report the limitation, preserve the file, and keep saved destinations usable. |
| Target preferences unreadable | Fail closed with the existing launch-target message, preserve the file, and refuse destination edits until recovery. |
| Stale revision or changed selection | Refuse the write, retain the draft, and ask for a refresh. Never retarget a copied or selected address. |
| Destination removed elsewhere | Refuse the edit or copy with "no longer available" and refresh the list. |
| Incompatible or pending pack | Keep the launch denial and its local explanation; do not offer Quick Play. |
| Unqualified loader or game | Keep the manual copy path and the denial; do not fall back to an unverified launch. |
| Backend offline or unreachable destination | Review still works locally. No confirmed-join state is recorded for an attempt that did not complete. |

## Verification scope

Implemented and covered by the existing profiles tests: destination create, edit and remove by UUID, two entries with the same name, selection clearing when the selected destination is removed, revision conflicts, restart-equivalent reads, independent clone and import inventories, destination changes during an incomplete save scan, and the bound-instance refusal. Address normalization and rejection are covered separately. The import enforces a merged 64-entry cap (the `MAX_WORLD_LABELS` bound that otherwise governs world labels; manual adds are bounded only by the 4 MiB preference file) and has dedicated refuse-entire limit and dedupe tests.

The launch planner tests cover the denial of a manifest group that requires Quick Play and assert that `--quickPlayMultiplayer` is absent from the planned vector.

Planned and not yet run: the favorites and recents sidecar tests, including corrupted and unknown-version preservation with a byte-identical `targets-<id>.json`, concurrent writers, two independent instances, and removal cleanup. Also planned: capability-enabled argument planning against a synthetic manifest with the conditional group, and a malformed Quick Play token denial with no partial vector.

This documentation slice ran no Rust command and changed no code. Native Windows and native Linux review of a destinations surface, and any join verification, remain unqualified.
