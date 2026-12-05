# Library organization evaluation

- **Issue**: [CDESK-33](https://jira.carbonmod.gg/browse/CDESK-33) — Organize and return to a large library
- **Status**: Decision record only. This document does **not** implement search, sort, last-result behavior, icons, clone controls or any unshipped UI control.
- **Inputs**: CDESK-33 comment `13151` (implementation plan, planning only), [library folders](library-folders.md), [personal vanilla profiles](profiles.md), and [launcher discovery](discovery/README.md).
- **Baseline**: assessed against `origin/main` at `6facc33` (`CDESK-25: add the typed Minecraft version catalog (#77)`), re-checked from the CDESK-33 planning baseline (`e281acb5`) after anchor drift. Library folders are shipped as app-owned writable metadata (`personal/folders.json`, revision-guarded writes); world projection is shipped as read-only/app-owned metadata. Neither mutates underlying profile, world or save data.

## Boundary

This record evaluates options for owner decisions named by CDESK-33. It is intentionally narrow:

- **No speculative UX.** Do not treat any option below as an approved layout, control, icon, dialog or command.
- **No implementation claim.** Search/sort/last-result behavior, icons, additional clone controls, grouping models beyond folders, persistence formats and accessibility behavior described here are unshipped unless separately implemented, tested and documented.
- **No schema or storage change.** Folder storage remains owned by `personal/folders.json` as documented in [library folders](library-folders.md). Library mode remains owned by `personal/library-mode.json` as documented in [personal vanilla profiles](profiles.md).
- **No data fabrication.** Sort and search options must be backed by existing trustworthy data or explicitly deferred until that data exists and is deliberately persisted.

## Current baseline

| Area | Current contract | Implication for CDESK-33 |
| --- | --- | --- |
| Library modes | Worlds is the default presentation; Instances preserves the instance-first list. Mode is app-owned presentation preference and must not mutate profile, target, world, save or ownership data. | Organization behavior must be defined per mode and preserve mode-switch safety. |
| Folders | Scoped named folders exist for Instances and Worlds in `personal/folders.json`. Folders are app-owned metadata; create/rename/reorder/file/unfile/remove/prune-missing are revision guarded. A member is in at most one folder per mode. Missing/unknown references remain recoverable. | "Named groups" are partly satisfied by shipped folders. Further grouping work should start from this model, not replace it. |
| Search | GPUI currently has search/query filtering in the launcher; CDESK-33 requires qualifying search across empty/populated libraries during jobs. | Search behavior needs an explicit contract; defaults must not assume unimplemented fields. |
| Sort | No qualified sort contract is shipped as part of CDESK-33. | Sort keys must be deterministic and limited to trustworthy existing data. |
| Last result | No qualified last-result/return contract is shipped as part of CDESK-33. | Selection, scroll anchor, query, sort and collapse state need explicit restoration rules during jobs and refreshes. |
| Clone / lifecycle | Profile clone exists as an independent profile identity operation; instance lifecycle and selective clone controls are separate concerns (`CDESK-31`, `CDESK-32`). | Additional clone controls require owner evaluation and must not be smuggled into search/sort work. |

## Evaluation: named groups beyond existing folders

Folders already provide named, scoped, ordered groups with one-membership-per-mode semantics. The evaluation below covers options **beyond** that baseline.

| Option | Description | Tradeoffs | Accessibility / UIA / fixed-window layout implications | Recommendation |
| --- | --- | --- | --- | --- |
| Keep folders as the only named-group model | Continue with scoped folders; improve search/sort/last-result around them. | Lowest complexity and storage risk; preserves existing revision-guarded contract. Does not support multi-membership, smart rules or nested organization. | Reuses established disclosure-heading keyboard model (`Enter/Space`, arrows, `Home/End`, `F2`, `Ctrl+Up/Down`) and existing recovery rows. Minimal additional fixed-window chrome. | **Recommended baseline.** Treat folders as the shipped named-group primitive for CDESK-33. |
| Tags / labels with multi-membership | Allow an item to carry multiple user-defined tags, independent of folders. | Flexible organization, but adds new storage schema, migration/repair rules, dedupe/case rules, filter semantics and higher UI density. Risks confusing overlap with folders. | Requires accessible tag list semantics, clear add/remove controls, keyboard tag editing, and screen-reader announcements for applied filters. Tag chips can crowd the fixed 1368-wide client / 808 logical layout launcher window and narrow rail. | **Defer.** Evaluate only after folder/search/sort behavior is qualified and owner confirms the need outweighs complexity. |
| Smart / saved groups | Groups defined by rules (for example version or loader) rather than explicit membership. | Powerful for large libraries, but only safe for rules backed by stable data. Can become opaque when rules reference missing/unknown data. | Needs readable rule summaries, focusable rule editors, and clear announcements when membership changes due to refresh. Rule editors are difficult to fit in fixed-window layouts without a dedicated owned surface. | **Defer.** If reconsidered, limit initial rule sources to trustworthy existing fields and make membership explanation visible. |
| Nested folders | Allow folders inside folders. | Adds hierarchy navigation and move semantics. Increases complexity for reorder, keyboard traversal, search-in-collapsed-parent behavior, and missing/unknown recovery placement. | Tree semantics require careful UIA tree/treeitem exposure, arrow-key behavior, focus restoration, and indentation that can compress the fixed-width rail. | **Not recommended.** Current one-level scoped folders fit the fixed library rail better. |

## Evaluation: custom instance/folder icons

A curated per-instance icon catalog and picker are already shipped. `crates/profiles/src/icons.rs` defines the 16-entry built-in catalog backed by `design-system/instance-icons/*.png`; `Profile.icon_id` persists the selected catalog key in profile metadata. The GPUI launcher exposes the picker through `popup::Kind::Icon(Profile)` (`crates/gpui-launcher/src/popup.rs:46,48`) / `crates/gpui-launcher/src/popup/icon.rs`, and the selected icon renders in library rows and the home view. Clone already copies `icon_id` (`crates/profiles/src/lib.rs` clone path), and `ProfileAction::Edit` preserves `icon_id` when unrelated fields are edited.

Any icon expansion remains presentation metadata and must not affect profile identity, world identity, launch behavior or save data. The open owner decisions are what is missing or not yet qualified, not whether a curated instance icon system exists.

| Option | Description | Tradeoffs | Accessibility / UIA / fixed-window layout implications | Recommendation |
| --- | --- | --- | --- | --- |
| Keep shipped curated instance catalog as baseline | Retain the existing 16-entry built-in instance icon catalog and picker; no new icon sources. | Lowest risk: storage, rendering, tests and migration behavior already exist. No additional personalization beyond the shipped catalog. | Existing picker uses focusable radio-button choices and a preview; UIA/AT-SPI naming, decorative-vs-labelled semantics, and the shipped 24 px rail icon sizing (`crates/gpui-launcher/src/view.rs:3127,3137`) should be qualified before any expansion. | **Recommended default.** No expansion beyond the shipped curated instance catalog in CDESK-33. |
| Folder icons | Add curated icon keys for folder headings, separate from instance icons. | Improves visual grouping, but requires folder metadata/schema decision, migration/default behavior, and clear interaction with existing folder rename/reorder controls. | Folder headings already have keyboard semantics; icon additions must preserve accessible heading names, contrast, and avoid extra fixed-width rail crowding. | **Defer.** Evaluate only with an owner-approved folder-metadata contract; do not reuse arbitrary instance semantics implicitly. |
| User-supplied image | User picks an image file for an instance/folder icon. | High personalization, but adds file validation, decode, caching, size limits, path/redaction concerns, backup/export behavior and failure recovery. | Needs alt/accessible naming, focus-visible replacement controls, and fallback when image missing. Thumbnails consume rail space; fixed-window layout needs strict size caps and no reflow-inducing variable dimensions. | **Not recommended for first icon expansion.** File ingestion and privacy/recovery costs are disproportionate. |
| Emoji / text glyph | Store a Unicode glyph as optional label prefix. | Small storage cost, but rendering/font fallback varies across Windows/Linux; glyph meaning can be ambiguous. | Screen readers may announce glyphs poorly or inconsistently; requires explicit accessible label separate from decorative glyph. Glyph width/alignment can disturb fixed-width rail columns. | **Defer.** Prefer curated catalog keys over arbitrary Unicode if icons are pursued. |

## Evaluation: additional clone controls

Clone currently creates an independent profile identity. CDESK-33 asks for owner evaluation only; any change to clone behavior is implementation work, primarily related to `CDESK-32` (selective clone) and constrained by `CDESK-31` (instance lifecycle).

| Option | Description | Tradeoffs | Accessibility / UIA / fixed-window layout implications | Recommendation |
| --- | --- | --- | --- | --- |
| Keep current basic clone | Clone creates a separate vanilla profile identity with existing defaults; no extra selection UI. | Simple and predictable; limited control for large libraries. | Minimal dialog complexity; current confirmation patterns remain keyboard/screen-reader reachable in owned windows. | **Keep as baseline until owner selects CDESK-32 scope.** |
| Selective data clone | Owner chooses which data classes copy (for example saves, settings, resource packs, screenshots) with clear defaults. | Better control, but requires precise data classification, independent-copy verification, and careful handling of links/special files. Interacts with instance lifecycle and storage ownership. | Checklist/dialog needs explicit labels, defaults, descriptions, keyboard navigation, and focus management in an owned window. Fixed-window layout must avoid long scrolling forms; progressive disclosure may be needed. | **Primary candidate for CDESK-32 evaluation.** Define data classes and default selection before UI. |
| Clone into folder / group target | Optional destination folder selection during clone. | Useful for large-library organization, but couples clone flow to folder revision state and missing/unknown rules. | Folder picker must be accessible, announce scope, and handle stale-revision refresh without losing form state. Adds one more control to clone flow; keep it optional and compact. | **Defer pending folder UX stability.** If added, it should file the new instance after successful clone, not mutate source membership. |
| Clone with icon/preset metadata | Copy or assign icon/group/preset metadata as part of clone. Clone already copies `icon_id` today (`crates/profiles/src/lib.rs` clone path preserves copied profile fields and sets a fresh identity/name). | Convenience for organization, but risks implying save/content duplication semantics. Folder/group/icon-expansion decisions remain separate. | Every copied metadata choice needs plain-language labels and non-visual confirmation. Avoid icon-only presets in fixed layouts. | **Defer to CDESK-32 metadata-selection scope.** The remaining decision is which metadata classes to expose or copy deliberately, not whether icon metadata exists. |

## Recommended defaults

These defaults answer the open owner questions carried by CDESK-33 comment `13151` and should be treated as planning defaults, not shipped behavior:

| Decision | Recommended default | Rationale | Follow-up required before implementation |
| --- | --- | --- | --- |
| Sort persistence | **Session-only** sort mode | Avoids new persisted schema, migration and cross-window stale-state concerns. Keeps first implementation reversible while CDESK-33 qualifies behavior during jobs. | If owner wants persistence, store as explicit app-owned preference with versioned schema, stale-write handling and clear reset behavior. |
| Search matching baseline | **Name-only** baseline (profile name; world directory/display name in Worlds mode, as applicable) | Matches currently trustworthy visible identity data and avoids surprising matches on noisy or partially unavailable fields. Deterministic and cheap for large libraries. | Any expansion (version, loader, Java/runtime labels) requires field-availability rules, accessibility labels for match context, and tests proving no private-path leakage. |
| Grouping model | **Folders remain the only named-group model** for this evaluation cycle | CDESK-110 already ships scoped folders with recovery and revision semantics. | Revisit tags/smart groups only with owner demand and a dedicated schema/UX proposal. |
| Icons | **No expansion beyond the shipped curated instance catalog in CDESK-33** | A curated per-instance icon catalog/picker already ships; expanding to folder icons, user-supplied images or new metadata semantics adds scope beyond CDESK-33. | Qualify existing picker UIA/AT-SPI naming and decorative-vs-labelled behavior; evaluate folder icons or user-supplied images only as separate owner-approved slices. |
| Clone controls | **No additional clone controls implemented from this record** | Clone-control expansion belongs to `CDESK-32` and must respect `CDESK-31` lifecycle boundaries. | Owner selects CDESK-32 data classes/defaults; implementation lands in dedicated slice(s). |

## Acceptance boundary for future implementation

A future implementation slice that claims CDESK-33 organization behavior should provide:

1. An explicit search/sort/last-result contract aligned with CDESK-60 layout/command priority.
2. Deterministic ordering keys backed by existing trustworthy data, with no fabricated timestamps.
3. Job-safe restoration tests for empty and populated libraries, including disappeared selections.
4. Keyboard-only and UIA/AT-SPI evidence for search, sort, headings, result counts and focus restoration.
5. No writes to profile/folder/library-mode/world data from search/sort/restore interactions unless a separately approved persistence decision is implemented.
6. Synthetic fixtures only; no real saves, secrets, tokens or private paths in tests, logs or screenshots.
