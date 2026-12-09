<!-- SPDX-License-Identifier: MPL-2.0 -->

# Library navigation and card-layout acceptance contract

Status: docs-only acceptance contract, reviewed 2 December 2026 against the live
CDESK-92, CDESK-93 and CDESK-94 issues and the in-repo sources below. This record
states criteria for a future implementation. It does not change a UI default,
add a control, run Cargo, record a passing test or claim visual parity. Every
verification cell in this document is **Pending (Not Run)** for this slice:
automated assertions are specified for a later code PR, and owner visual-parity
and screen-reader checks are native qualification gates on a packaged build.

## Scope and authority

This contract covers the Library rail, its rows and cards, and the card/grid
surface in both **Worlds** and **Instances** presentation modes. UI owns
rendering and user intent; Rust services own commands, authoritative state and
local storage, and expose named operations to GPUI. Mode is a persisted
preference, not a migration, and world identity stays
`(instance UUID, save-directory name)` as defined in
[library modes and Carbon-managed worlds](library-modes-worlds.md). Nothing here
authorizes world creation, copy, delete, direct launch or a managed-world
overlay.

| Ticket | Live state | What it settles for this contract | Boundary |
| --- | --- | --- | --- |
| [CDESK-92](https://carbonpanel.atlassian.net/browse/CDESK-92) | Done | Flat Carbon surface at native window size: header readability, tab boundary, adjacency and dark/light hierarchy, with keyboard focus checked in both themes. The owner-selected flat header and stepped primary action are on `main` at `f718e82`. | Approval is already recorded. This contract reuses that treatment; it does not reopen the approved default or adopt any third-party backdrop (the separate backdrop request is on hold). |
| [CDESK-93](https://carbonpanel.atlassian.net/browse/CDESK-93) | In Progress | Compact raised, filled Play/Join treatment with stepped edge, visible keyboard focus and press feedback. General instances keep a separate compact target chooser; dedicated server-bound instances expose a single Join action. A last-played world tile offers separate Pin and Map controls. | Target chooser is on `main` at `6098e670`; the stepped action is on `f718e82`. The broader last-played tile remains open and depends on CDESK-84/86 evidence. Pinning or browsing never records a successful world visit. |
| [CDESK-94](https://carbonpanel.atlassian.net/browse/CDESK-94) | To Do | Original voxel art and portable local appearance packs: populated/empty at normal and compact sizes, pinned shortcuts with keyboard focus, an optional subtle chunk grid and an understated stepped action. The offline pack format and policy spec merged as `6d126a1` (PR #91). | No art pack adoption, license change, hosted service, mod source or entitlement dependency. The third-party backdrop shortlist is on hold by owner direction. Visual studies need owner approval before production adoption. |

## Keyboard model for the rail and cards

Focus and selection are separate states. Selection is the persistent identity of
the chosen profile or world and is drawn as a leading rail or active marker;
keyboard focus is the transient semantic outline. A focused row is not thereby
activated, and selecting a row does not imply launch.

| Interaction | Required acceptance behavior |
| --- | --- |
| Tab into the Library | A single tab stop enters the rail at the current selection; Tab again moves into the selected detail panel. Focus is never placed in a hidden or collapsed row, and there is no second navigation stack or focus trap. |
| Up / Down | Move focus to the previous or next visible rail row or card, skipping separators and hidden members. Selection changes only on activation, not on focus movement. |
| Home / End | Move focus to the first or last visible row or card. Where folder headings are focused, the heading keys in [library folders](../library-folders.md) apply: Enter/Space toggles, Left collapses, Right expands, Home/End seek headings, F2 renames, Ctrl+Up/Ctrl+Down reorders. |
| Page Up / Page Down | Move one viewport of rows or cards without losing the current selection; the selected row stays identifiable when it scrolls back into view. |
| Enter / Space | Activate a row or card once: select the instance or world and open its Library detail. Activation of a disappearing row moves focus into the detail or to the next valid control, never to a detached node. |
| Escape | In a narrow layout, leave the detail and return to the Library rail; in a picker or chooser, return to the invoking control. |
| Ctrl+F / search Enter | Ctrl+F focuses search; Enter selects the first filtered result. A global query lists matches inside collapsed folders and preserves the query when there are no matches. |
| Primary and secondary actions | Play/Join, Targets…, Pin and Map keep their own accessible names and keyboard reachability. A state change that removes an action moves focus to the next valid action or the instance heading, and announces the change once. |

Every focused control keeps a visible outline with clearance inside the scroll
region, in light and dark palettes and under forced colors. Focus and press
feedback follow the approved stepped treatment and respect reduced motion; the
rail does not introduce a new motion treatment without its own review. Text
labels are paired with icons, and duplicate display names expose the backing
instance and save-directory name in the accessible name rather than relying on
visual subtitles alone.

## Focus and selection stability across mode switches

1. A mode switch writes only the owned mode preference. Profile records, target
   preferences, labels and save directories stay byte-identical; a second
   process never observes a half-written preference.
2. Selection is keyed by stable identity, never by display name, row index or
   folder position: `Profile` UUID in Instances mode and
   `(instance UUID, save-directory name)` in Worlds mode. Mode changes do not
   renumber, rename or re-parent an item.
3. When the selected identity exists in the new mode, the equivalent item is
   selected: a world shows its backing instance and source, and an instance
   opens its Library detail where its worlds can be inspected. If the selected
   world is unavailable, the UI shows the empty or issue state rather than
   guessing a replacement.
4. Focus remains on a valid rail row, heading or the detail origin across the
   switch. It is never left on a row that unmounted with the old scope and is
   never moved into a hidden member. The mode change and resulting selection
   are announced once, with the mode named in the rail context.
5. Scope groups stay separate: Worlds folders group projected worlds and
   Instances folders group profiles. A collapsed choice survives a search and
   a mode round-trip; global search does not silently expand and persist a
   folder choice. Ungrouped renders last in each mode.
6. A stale folder revision reports "Folders changed in another window. Refresh
   the library and try again." and refreshes the snapshot before the next
   attempt; the launcher never guesses a revision or selection from stale data.

## Card and grid density bounds

The bounds below are acceptance targets for layout tests and owner review, not
a claim about the current build. They follow the inherited control sizes of
32, 40, 48 and 64 CSS pixels, starting at 40, and the separate selection rail
and focus outline described in the [design guide](../../design-system/README.md)
and the [GPUI workspace design](../design/gpui-workspace.md).

| Surface | Normal / wide | Compact / narrow | Bound or fallback |
| --- | --- | --- | --- |
| Rail row | One focusable row per item with a 16–20 px icon slot, leading selection rail and an independent focus outline. | Same row height and icon slot; the narrow window shows the Library or the selected instance, with Back to library and Escape support. | Minimum 40 logical px row height and hit area. No variable row height that reflows on selection or on a state change. |
| Card / grid | Multiple columns bounded by the window; card text wraps, with the primary action close to the item it applies to. | Fewer columns first, not shorter rows; a single-pane stacked layout at the narrowest tier. | Keep the 40 px minimum for the primary action. A 32 px secondary control is a compact-tier candidate only with owner review; long names truncate visually but retain the full accessible name. |
| Art and icons | 16-unit grid artwork at integer multiples; the automatic icon reflects vanilla, imported or server-bound source. | Same artwork, scaled without cropping or changing proportions. | A missing or invalid slot falls back to the built-in asset. Appearance-pack slots are size- and count-limited, data-only and offline; a pack never supplies executable code or fetches a hosted asset. |
| Status and metadata | Instance or world name, backing source subtitle and truthful readiness/launch status on the card or in the detail panel. | Subtitle may wrap but must remain readable; primary action and status stay visible. | Tag foreground/background pairs carry an explicit label; color alone never encodes state. |
| Motion | Approved 180 ms interpolation for measured task rails only; reduced motion shows the measured value immediately. | Same rule. | A mode switch does not add a new transition without its own review. |

Density is exercised with synthetic 0-, 3- and 100-item libraries at two window
sizes and in both themes. Those fixtures bound layout and search behavior; they
are not evidence about a personal library or a live game.

## Empty, loading and error state acceptance

| State | Synthetic trigger | Required outcome | Primary ticket |
| --- | --- | --- | --- |
| Empty library | No profiles and no projected worlds | Offer a first-create and import path; name the mode; do not invent a world or show a launcher-provided "Create" world action. | CDESK-92, CDESK-93 |
| Empty folder / Ungrouped | A folder with no members, or every item filed | Empty folder still renders and says it is empty; Ungrouped always renders last. | CDESK-94 |
| No matches | Query with zero results | Preserve the query, state that nothing matched, and give a way to broaden it. Focus stays in search or returns to the invoking row. | CDESK-92 |
| Loading / incomplete scan | Save scan in progress or a world folder not yet read | Show a loading or incomplete-scan state; keep worlds already found; do not prune labels or claim missing entries were deleted. | CDESK-93 |
| Partial or unreadable scan | Fixture with one unreadable save directory | Report the issue, keep the valid worlds selectable, and keep the scan out of the preference lock while presenting files to the UI. | CDESK-93 |
| Missing / unknown member | Rename a save directory outside Carbon; then force an incomplete scan | Missing shows a recovery row with **Remove from folder** that removes only the stored reference; Unknown shows the same row disabled with "Refresh to check". No save or profile is mutated. | CDESK-93, CDESK-94 |
| Corrupt or unsupported folder file | Malformed `personal/folders.json` | Keep the flat list usable and show the service's preserve message; do not offer a write. | CDESK-94 |
| Stale revision | Two windows, one changes folders, the other renames | Verbatim stale message, snapshot refresh, then success on retry; selection is not guessed from stale state. | CDESK-92 |
| Truthful unavailable / bound | Ordinary instance without qualified launch; server-bound profile | Show explicit direct-launch-unavailable status. General instances get a separate target chooser; a dedicated bound instance shows a single Join action with an accessible name and Enter behavior. | CDESK-93 |
| Empty last-played tile | No confirmed visit, or pin/browse only | Tile is hidden or honestly empty; Pin and Map never record a successful visit. The tile is not claimed complete before CDESK-84/86 evidence exists. | CDESK-93 |

## Verification split

No test was run for this docs-only slice. The two lanes below are distinct: a
passing deterministic assertion establishes state, dispatch or geometry under
synthetic fixtures; it does not establish visual parity, legibility or
screen-reader behavior in a native app. A native observation advances only the
case it actually exercised.

### A. Deterministic unit and layout criteria (candidate assertions)

These are assertions a later implementation PR should add. Their status in
this slice is **Pending (Not Run)** because this PR changes no Rust and runs no
build or test.

| ID | Automated assertion | Fixture | Status |
| --- | --- | --- | --- |
| U1 | Key dispatch maps Up/Down/Home/End/PageUp/PageDown/Enter/Space/Escape/Ctrl+F to the specified focus and selection changes; no key leaves focus on a hidden row. | Synthetic rail and card rows in both modes | Pending (Not Run) |
| U2 | Selection is keyed by stable identity across a mode round-trip; an unavailable selected world yields the empty/issue state rather than a substitute. | Synthetic profiles and projected worlds | Pending (Not Run) |
| U3 | A mode write changes only the owned preference file; profile, target, label and save bytes are unchanged; restart-equivalent reads round-trip. | Disposable app-owned root | Pending (Not Run) |
| U4 | Layout bounds hold: minimum row and primary-action height, focus clearance, column reduction before row-height reduction at compact/narrow tiers, full accessible name after visual truncation. | 0-, 3- and 100-item synthetic libraries at two sizes | Pending (Not Run) |
| U5 | State model renders empty, no-match, loading, partial/missing/unknown, corrupt and stale-revision cases with the outcomes above and no invented world. | Synthetic scan and revision fixtures | Pending (Not Run) |
| U6 | Action model distinguishes general from server-bound instances; chooser visibility, disabled states and Pin/Map non-mutation of visit records are explicit. | Synthetic instance and world state | Pending (Not Run) |
| U7 | Appearance-pack validation rejects malformed, oversize and traversal-bearing slots and falls back to built-in assets; attribution metadata parses. | Data-only synthetic packs | Pending (Not Run) |

### B. Native qualification — owner visual parity and screen reader

These are **Pending (Not Run)** gates for a packaged build. They require the
same fixture, theme, window bounds and display scale, and are recorded with
machine, steps and outcome. WSL or filesystem-only checks do not substitute for
a native session.

| ID | Owner visual-parity / screen-reader check | Status |
| --- | --- | --- |
| N1 | Compare the flat rail, header, tab boundary and adjacency with the approved CDESK-92 capture at native window size in light and dark palettes; keyboard focus remains visible in both. | Pending (Not Run) |
| N2 | Inspect compact Play/Join at rest, on press and with keyboard focus in light, dark and high contrast; confirm the bound instance exposes one Join action and long names do not crowd the card. | Pending (Not Run) |
| N3 | Keyboard-only traversal of rail, cards, folders, chooser and detail with Windows UI Automation and Linux AT-SPI: roles, names, selected state, focus restoration, one announcement per transition, no focus trap. | Pending (Not Run) |
| N4 | Owner review of populated/empty, normal/compact, dark/light and reduced-motion card layouts, pinned shortcuts with focus, optional chunk grid and terrain-crop versus voxel-diorama studies. No adoption without owner approval; no third-party backdrop artwork. | Pending (Not Run) |
| N5 | Remaining platform checks: Linux/AT-SPI session, imported and server-bound fixture sources, a partial-scan fixture, and a real restart during a concurrent mode write. | Pending (Not Run) |

## Non-goals and holds

- No production default change, no new dependency and no release publication.
- No world creation, copy, delete, direct launch, backup/restore or managed-world
  overlay; direct launch remains unavailable until separately qualified.
- No claim that the last-played tile is complete before CDESK-84/86 evidence, and
  no pin, browse or chooser action that records a world visit.
- No art pack adoption, license change, hosted personalization or third-party
  backdrop shortlist work; that shortlist remains on hold by owner direction.
- No Jira status transition and no Rust, lockfile or UI source change in this PR.

## References

- Live issues: [CDESK-92](https://carbonpanel.atlassian.net/browse/CDESK-92), [CDESK-93](https://carbonpanel.atlassian.net/browse/CDESK-93), [CDESK-94](https://carbonpanel.atlassian.net/browse/CDESK-94).
- [Library modes and Carbon-managed worlds](library-modes-worlds.md), the [launcher discovery matrix](README.md) and [library folders](../library-folders.md).
- [Carbon Desktop design guide](../../design-system/README.md), [appearance packs](../design/appearance-packs.md) and [GPUI workspace design](../design/gpui-workspace.md).
- [GPUI launcher guide](../gpui.md); contributor workflow in [AGENTS.md](../../AGENTS.md).
