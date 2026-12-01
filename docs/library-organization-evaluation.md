# Library organization evaluation

- **Issue**: [CDESK-33](https://jira.carbonmod.gg/browse/CDESK-33) — Organize and return to a large library
- **Status**: Decision record only. This document does **not** implement search, sort, last-result behavior, icons, clone controls or any unshipped UI control.
- **Inputs**: CDESK-33 comment `13151` (implementation plan, planning only), `C:\Users\Daybreak8458\AppData\Local\CarbonDesktopOpenCode\worlds-library-wave\RESEARCH.md`, [library folders](library-folders.md), [personal vanilla profiles](profiles.md), and [launcher discovery](discovery/README.md).
- **Baseline**: `origin/main` at the time of the CDESK-33 planning comment (`e281acb5`); library folders and world projection are already shipped as read-only/app-owned metadata contracts.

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
| Tags / labels with multi-membership | Allow an item to carry multiple user-defined tags, independent of folders. | Flexible organization, but adds new storage schema, migration/repair rules, dedupe/case rules, filter semantics and higher UI density. Risks confusing overlap with folders. | Requires accessible tag list semantics, clear add/remove controls, keyboard tag editing, and screen-reader announcements for applied filters. Tag chips can crowd the fixed 1368×788 logical launcher window and narrow rail. | **Defer.** Evaluate only after folder/search/sort behavior is qualified and owner confirms the need outweighs complexity. |
| Smart / saved groups | Groups defined by rules (for example version or loader) rather than explicit membership. | Powerful for large libraries, but only safe for rules backed by stable data. Can become opaque when rules reference missing/unknown data. | Needs readable rule summaries, focusable rule editors, and clear announcements when membership changes due to refresh. Rule editors are difficult to fit in fixed-window layouts without a dedicated owned surface. | **Defer.** If reconsidered, limit initial rule sources to trustworthy existing fields and make membership explanation visible. |
| Nested folders | Allow folders inside folders. | Adds hierarchy navigation and move semantics. Increases complexity for reorder, keyboard traversal, search-in-collapsed-parent behavior, and missing/unknown recovery placement. | Tree semantics require careful UIA tree/treeitem exposure, arrow-key behavior, focus restoration, and indentation that can compress the fixed-width rail. | **Not recommended.** Current one-level scoped folders fit the fixed library rail better. |

## Evaluation: custom instance/folder icons

No custom icon system is shipped. Any icon feature would be presentation metadata and must not affect profile identity, world identity, launch behavior or save data.

| Option | Description | Tradeoffs | Accessibility / UIA / fixed-window layout implications | Recommendation |
| --- | --- | --- | --- | --- |
| No custom icons | Keep text labels, existing row identity and folder headings. | No new storage, sanitization, rendering or migration surface. Less visual personalization. | Strongest baseline for screen readers: names remain the accessible label. No extra icon hit targets in the fixed rail width. | **Recommended default for now.** Do not add icons in CDESK-33. |
| Curated icon set | Owner-selected built-in icon/glyph catalog, stored as a small enum/key. | Bounded storage and rendering; no user file ingestion. Limited personalization and requires icon design/maintenance. | Icons must be decorative when adjacent label is present, or have an accessible name when standalone. Requires contrast in light/dark themes and consistent 16–20px sizing to avoid rail reflow in fixed window. | **Candidate for later owner decision.** Only with curated assets, text labels retained, and no user-supplied files. |
| User-supplied image | User picks an image file for an instance/folder. | High personalization, but adds file validation, decode, caching, size limits, path/redaction concerns, backup/export behavior and failure recovery. | Needs alt/accessible naming, focus-visible replacement controls, and fallback when image missing. Thumbnails consume rail space; fixed-window layout needs strict size caps and no reflow-inducing variable dimensions. | **Not recommended for first icon slice.** File ingestion and privacy/recovery costs are disproportionate. |
| Emoji / text glyph | Store a Unicode glyph as optional label prefix. | Small storage cost, but rendering/font fallback varies across Windows/Linux; glyph meaning can be ambiguous. | Screen readers may announce glyphs poorly or inconsistently; requires explicit accessible label separate from decorative glyph. Glyph width/alignment can disturb fixed-width rail columns. | **Defer.** Prefer curated SVG/icon keys over arbitrary Unicode if icons are pursued. |

## Evaluation: additional clone controls

Clone currently creates an independent profile identity. CDESK-33 asks for owner evaluation only; any change to clone behavior is implementation work, primarily related to `CDESK-32` (selective clone) and constrained by `CDESK-31` (instance lifecycle).

| Option | Description | Tradeoffs | Accessibility / UIA / fixed-window layout implications | Recommendation |
| --- | --- | --- | --- | --- |
| Keep current basic clone | Clone creates a separate vanilla profile identity with existing defaults; no extra selection UI. | Simple and predictable; limited control for large libraries. | Minimal dialog complexity; current confirmation patterns remain keyboard/screen-reader reachable in owned windows. | **Keep as baseline until owner selects CDESK-32 scope.** |
| Selective data clone | Owner chooses which data classes copy (for example saves, settings, resource packs, screenshots) with clear defaults. | Better control, but requires precise data classification, independent-copy verification, and careful handling of links/special files. Interacts with instance lifecycle and storage ownership. | Checklist/dialog needs explicit labels, defaults, descriptions, keyboard navigation, and focus management in an owned window. Fixed-window layout must avoid long scrolling forms; progressive disclosure may be needed. | **Primary candidate for CDESK-32 evaluation.** Define data classes and default selection before UI. |
| Clone into folder / group target | Optional destination folder selection during clone. | Useful for large-library organization, but couples clone flow to folder revision state and missing/unknown rules. | Folder picker must be accessible, announce scope, and handle stale-revision refresh without losing form state. Adds one more control to clone flow; keep it optional and compact. | **Defer pending folder UX stability.** If added, it should file the new instance after successful clone, not mutate source membership. |
| Clone with icon/preset metadata | Copy or assign icon/group/preset metadata as part of clone. | Convenience for organization, but risks implying save/content duplication semantics. Depends on icon/group decisions. | Every copied metadata choice needs plain-language labels and non-visual confirmation. Avoid icon-only presets in fixed layouts. | **Defer until icon/group decisions exist.** Metadata-only options must be clearly separated from data-copy options. |

## Recommended defaults

These defaults answer the open owner questions carried by CDESK-33 comment `13151` and should be treated as planning defaults, not shipped behavior:

| Decision | Recommended default | Rationale | Follow-up required before implementation |
| --- | --- | --- | --- |
| Sort persistence | **Session-only** sort mode | Avoids new persisted schema, migration and cross-window stale-state concerns. Keeps first implementation reversible while CDESK-33 qualifies behavior during jobs. | If owner wants persistence, store as explicit app-owned preference with versioned schema, stale-write handling and clear reset behavior. |
| Search matching baseline | **Name-only** baseline (profile name; world directory/display name in Worlds mode, as applicable) | Matches currently trustworthy visible identity data and avoids surprising matches on noisy or partially unavailable fields. Deterministic and cheap for large libraries. | Any expansion (version, loader, Java/runtime labels) requires field-availability rules, accessibility labels for match context, and tests proving no private-path leakage. |
| Grouping model | **Folders remain the only named-group model** for this evaluation cycle | CDESK-110 already ships scoped folders with recovery and revision semantics. | Revisit tags/smart groups only with owner demand and a dedicated schema/UX proposal. |
| Icons | **No custom icons** | Avoids file ingestion, rendering and accessibility debt until core organization behavior is qualified. | If revisited, start with curated icon keys and text labels retained. |
| Clone controls | **No additional clone controls implemented from this record** | Clone-control expansion belongs to `CDESK-32` and must respect `CDESK-31` lifecycle boundaries. | Owner selects CDESK-32 data classes/defaults; implementation lands in dedicated slice(s). |

## Acceptance boundary for future implementation

A future implementation slice that claims CDESK-33 organization behavior should provide:

1. An explicit search/sort/last-result contract aligned with CDESK-60 layout/command priority.
2. Deterministic ordering keys backed by existing trustworthy data, with no fabricated timestamps.
3. Job-safe restoration tests for empty and populated libraries, including disappeared selections.
4. Keyboard-only and UIA/AT-SPI evidence for search, sort, headings, result counts and focus restoration.
5. No writes to profile/folder/library-mode/world data from search/sort/restore interactions unless a separately approved persistence decision is implemented.
6. Synthetic fixtures only; no real saves, secrets, tokens or private paths in tests, logs or screenshots.
