<!-- SPDX-License-Identifier: MPL-2.0 -->

# Original voxel art and local appearance packs

Status: draft PR-A format and policy specification for `CDESK-94` (comment `12514` hold context). This document defines the proposed contract only. It does not adopt an art pack, change licenses, add a hosted service, or approve production UI changes.

## Purpose

Carbon Desktop needs a clear, reviewable contract for original voxel art and portable local appearance packs before any loader or visual adoption work lands. The contract must preserve Carbon identity, keep personalization local and offline, treat packs as untrusted data, and make third-party attribution and replaceability explicit.

This spec covers discovery and format policy for future work. It is not an implementation. PR-B/PR-C work described in CDESK-94 comment 13186 remains behind owner approval gates.

## Scope

PR-A defines:

- A versioned, data-only, offline appearance pack format.
- Pack slots for built-in and local visual customization.
- Manifest fields, schema constraints, size limits, and validation rules.
- Provenance, license, attribution, and replaceability requirements.
- Safe fallback behavior when a pack is missing, invalid, disabled, or unavailable.
- Accessibility, legibility, and reduced-motion constraints for any future visual study or loader.

## Non-goals

- No art pack adoption and no default visual change.
- No license change for Carbon Desktop source or bundled assets.
- No hosted pack service, account/entitlement dependency, mod-source dependency, or network fetch for personalization.
- No executable pack code, scripts, shaders-as-code, plugins, or arbitrary file hooks.
- No production UI merge before owner approval.
- No third-party backdrop shortlist, candidate backdrop artwork, or related asset selection/implementation. This scope is explicitly on hold by owner direction recorded in CDESK-94 comment 12514.

## Verified anchors

The current repository state at `origin/main` `16d802c0` provides these relevant anchors:

| Area | Anchor | Why it matters |
| --- | --- | --- |
| Scenery/artwork pipeline | `crates/gpui-launcher/src/artwork.rs`, `crates/gpui-launcher/src/scenery.rs`, `crates/gpui-launcher/src/scenery/motion.rs`, `crates/gpui-launcher/src/scenery/package.rs`, `crates/gpui-launcher/src/scenery/review_video.rs` | Existing Home scenery, motion, package discovery, and review tooling establish current artwork packaging and fallback behavior. |
| Icon/catalog handling | `crates/gpui-launcher/src/icons.rs`, `crates/profiles/src/icons.rs` | Built-in instance icon IDs, labels, PNG assets, and fallback selection define the current stable icon slot contract. |
| Theme tokens/palette | `crates/gpui-launcher/src/theme.rs` | Appearance changes must preserve shell/settings legibility, focus visibility, and Carbon visual identity. |
| Home shelf/pins/recents | `crates/gpui-launcher/src/home.rs` | Pinned shortcuts and recents are candidate presentation surfaces, but their behavior and accessibility state remain product-owned. |
| Design/qualification docs | `docs/design/README.md`, `docs/design/gpui-workspace.md`, `docs/discovery/scenery-frame-pacing.md` | Existing design review and scenery performance constraints inform any future appearance work. |
| Built-in asset provenance | `design-system/landscapes/manifest.json`, `design-system/landscapes/NOTICE.md`, `design-system/instance-icons/` | Current bundled assets already carry explicit attribution/licensing metadata and stable IDs. |

CDESK-94 comment 13186 recorded earlier planning anchors at `6facc33`; paths above were rechecked against `16d802c0` for this PR-A spec.

## Design principles

1. **Data only.** A pack contains metadata and static assets. No executable code, no scripts, no macros, no dynamic loaders.
2. **Local and offline.** Import/export uses local files selected by the user or paths managed by Carbon Desktop. No network fetch is required or allowed during pack validation or application.
3. **Untrusted by default.** Every pack is validated before it is shown or applied. Invalid packs fail closed and fall back to built-in Carbon assets.
4. **Replaceable and forkable.** Users can remove or replace a pack without affecting personal libraries, credentials, saves, or game data. Forks must preserve attribution and license notices.
5. **Carbon identity preserved.** Packs may customize approved slots; they must not replace app identity, legal notices, security state, or accessibility-critical shell semantics.
6. **Legibility before decoration.** Shell text, controls, settings, status, focus, and review dialogs remain readable in light, dark, compact, reduced-motion, and high-contrast conditions.

## Pack model

An appearance pack is a local directory or archive whose normalized contents match a versioned manifest and only the files declared by that manifest.

### Delivery forms

| Form | Status | Notes |
| --- | --- | --- |
| Directory | Proposed | Useful for local development/review; same validation rules as archive import. |
| `.zip` archive | Proposed | Preferred portable exchange format. Extraction must be streaming, bounded, and path-safe. |
| Executable/plugin bundle | Forbidden | No scripts, binaries, native libraries, WASM, or external process hooks. |

Future implementation may support one or both delivery forms, but both must resolve to the same validated logical model.

## Manifest

The pack manifest is `appearance-pack.json` at the pack root. It is UTF-8 JSON, versioned, and strict: unknown fields are rejected in PR-B validation unless a later schema version explicitly allows them.

### Proposed schema v1

```json
{
  "schema_version": 1,
  "id": "com.example.carbon.appearance.sample",
  "name": "Sample Pack",
  "version": "1.0.0",
  "description": "Original voxel art icons and an optional Home backdrop.",
  "authors": [
    {
      "name": "Example Artist",
      "role": "artist",
      "url": "https://example.invalid/artist"
    }
  ],
  "license": {
    "spdx": "CC-BY-4.0",
    "notice_file": "LICENSE.txt"
  },
  "attribution": [
    {
      "id": "icons-home",
      "asset": "icons/instance/*.png",
      "source": "Original artwork by Example Artist",
      "license": "CC-BY-4.0",
      "required_notice": "Credit Example Artist in redistributed packs."
    },
    {
      "id": "backdrop-home",
      "asset": "backdrops/home/*",
      "source": "Original artwork by Example Artist",
      "license": "CC-BY-4.0",
      "required_notice": "Credit Example Artist in redistributed packs."
    }
  ],
  "attribution_scope": "asset-scoped",
  "slots": {
    "instance_icons": {
      "format": "carbon-instance-icon-set-v1",
      "entries": [
        {
          "id": "meadow-block",
          "label": "Meadow block",
          "file": "icons/instance/meadow-block.png"
        }
      ]
    },
    "home_backdrop": {
      "format": "carbon-home-backdrop-v1",
      "poster": "backdrops/home/poster.jpg",
      "motion": "backdrops/home/motion.mp4",
      "frames": 240,
      "fps": 10,
      "playback": "loop",
      "attribution_id": "backdrop-home"
    }
  },
  "capabilities": {
    "offline_only": true,
    "data_only": true
  }
}
```

### Top-level fields

| Field | Type | Required | Rule |
| --- | --- | --- | --- |
| `schema_version` | integer | yes | `1` for this spec. Unknown versions fail closed unless explicitly supported. |
| `id` | string | yes | Stable pack identifier. Reverse-domain or UUID-like ASCII identifier; max 128 chars; `[A-Za-z0-9._-]` only. |
| `name` | string | yes | User-visible display name. Plain text, max 80 chars, no control characters. |
| `version` | string | yes | Pack content version. SemVer-like string recommended; max 64 chars. |
| `description` | string | no | Plain text summary, max 280 chars. |
| `authors` | array | yes | At least one author/creator entry. |
| `license` | object | yes | SPDX identifier when available, plus included notice file. |
| `attribution` | array | yes | Per-asset or per-group attribution records. May be empty only when `attribution_scope` is `"self-authored"`. |
| `attribution_scope` | string | conditional | Required as `"self-authored"` when `attribution` is empty and every declared asset is original and covered by the top-level license/author fields. Otherwise omit it or set `"asset-scoped"`. |
| `slots` | object | yes | Declared appearance slots. Unknown slot names are rejected in v1. |
| `capabilities` | object | yes | Must declare `offline_only: true` and `data_only: true`. |

### Author and license fields

| Field | Rule |
| --- | --- |
| `authors[].name` | Required plain text name. |
| `authors[].role` | Optional short role such as `artist`, `designer`, `editor`, `packager`. |
| `authors[].url` | Optional HTTPS URL for provenance display only; never fetched during validation. |
| `license.spdx` | Required SPDX expression or `LicenseRef-*` for reviewed custom terms. |
| `license.notice_file` | Required local file in pack containing license/notice text. |
| `attribution[].id` | Optional stable identifier referenced by slot `attribution_id` fields. |
| `attribution[].asset` | Pack-relative glob or slot reference covered by the record. |
| `attribution[].source` | Human-readable source/provenance statement. |
| `attribution[].license` | License for that asset/group. |
| `attribution[].required_notice` | Any required credit/notice text. |

## Slots

v1 keeps slots small and reviewable. A pack may provide one or more slots. Missing slots fall back to built-in Carbon assets.

| Slot | Purpose | v1 status | Fallback |
| --- | --- | --- | --- |
| `instance_icons` | Icon set for instance/library visuals. | Proposed | Built-in icon catalog in `crates/profiles/src/icons.rs` / `design-system/instance-icons/`. |
| `home_backdrop` | Optional Home background/poster/motion set. | Proposed, owner-gated | Built-in scenery/Home artwork; no backdrop replacement by default. |
| `ui_accent` | Limited semantic accent overrides. | Deferred | Built-in theme tokens. Not allowed in v1 because of contrast/identity risk. |
| `sounds` | UI sound themes. | Deferred | No sound pack support. |

### `instance_icons` slot

The icon slot is the safest first candidate because Carbon already has a stable built-in icon catalog and fallback behavior.

Rules:

- Format: `carbon-instance-icon-set-v1`.
- Files must be local PNGs declared in the manifest.
- Each entry has stable `id`, plain-text `label`, and `file`.
- v1 should not override built-in icon IDs silently. Custom IDs must be namespaced by pack ID or use a pack-local ID that is mapped explicitly in app-managed pack enablement metadata; profile metadata must not be rewritten implicitly.
- Recommended image constraints: square PNG, 16x16 source intent or approved larger source downscaled by build/review tooling, transparent background allowed, no animation/APNG in v1.
- Max entries in v1: 64.
- Max file size per icon: 256 KiB.
- Max decoded pixel budget per icon: 256x256. Files above this are rejected before full decode when possible.

Compatibility note: existing built-in icon IDs in `design-system/instance-icons/` remain stable. A future loader may allow a pack to provide replacements only through an explicit, reviewed alias/mapping model; it must never rewrite profile metadata implicitly.

### `home_backdrop` slot

Home backdrop packs are higher risk than icons because of motion, contrast, file size, and provenance. They require owner approval before any production adoption.

Rules:

- Format: `carbon-home-backdrop-v1`.
- Static poster is required if slot is present.
- Motion is optional; when present, it must be data-only video or pre-rendered frame package approved by a future schema revision.
- v1 proposal: `poster` JPEG/PNG, optional `motion` MP4, optional `frames`/`fps` metadata for review tooling. Final codec/container allowlist is fixed at implementation time and must be stricter than "accept anything".
- `fps` range: 1-30. `frames` range: 1-3600.
- Playback: `loop` or `once`; default `loop` only for motion designed for seamless looping.
- `attribution_id` is optional and, when present, must match an `attribution[].id` record covering the slot's declared files.
- Reduced-motion users get poster/still presentation. No animated fallback when motion is unavailable.
- Backdrops must preserve text/button/focus legibility over the Home shelf and command regions. Packs cannot disable overlays, blur, or contrast guards.

## Validation and security

Pack loading must fail closed. Validation happens before any asset is exposed to UI.

### Structural validation

- Reject missing manifest, malformed JSON, unsupported schema version, or unknown required fields.
- Reject unknown top-level fields and unknown slot names in v1.
- Reject duplicate slot entries/IDs.
- Reject empty packs: at least one valid slot must be present.
- Reject manifests larger than 1 MiB.

### Path and archive safety

- All file references are pack-relative and must resolve inside the pack root after normalization.
- Reject absolute paths, drive letters, UNC paths, `..`, symlinks, device names, NUL bytes, and control characters.
- Archive extraction must enforce entry count, total uncompressed size, per-file size, and compression ratio limits.
- Reject zip-slip/path traversal and duplicate archive entries.
- Never execute or mmap untrusted content as code.

### Content validation

- Validate file type by magic bytes, not extension only.
- Enforce pixel dimensions, decoded pixel budget, frame count, duration, and FPS limits before allocating large buffers.
- Reject animated formats where static assets are required.
- Reject unsupported codecs/containers.
- Reject files not declared by manifest; optionally warn in dev tooling, but import must not copy undeclared files into active pack storage.
- Hash validated files for integrity metadata in local install records.

### Resource limits

The implementation PR must set explicit limits. Recommended initial ceilings:

| Limit | Value |
| --- | ---: |
| Manifest size | 1 MiB |
| Total files in pack | 512 |
| Total uncompressed size | 64 MiB |
| Single static image | 256 KiB |
| Single motion/poster bundle asset | 16 MiB |
| Icon dimensions | 256x256 max |
| Home poster dimensions | 3840x2160 max |
| Motion duration | 60 s max |

Limits may be tightened after measurement; raising them requires a security/performance review.

## Provenance, license, and attribution

Every pack must be reviewable as content, not just as files.

- The manifest must identify authors, license, and attribution.
- A license notice file must be included in the pack.
- Third-party assets require explicit, reviewed license compatibility and required notices.
- Carbon Desktop must display pack name, version, authors, and license/attribution summary before enabling it.
- Removing a pack must remove its active use, but cached attribution records may be retained in diagnostics/export logs only when necessary and non-sensitive.
- Built-in Carbon assets remain the default and are not replaced by merely importing a pack.

### Third-party backdrop shortlist hold

The separate Kytric, Hamza, and SpritePilot third-party backdrop shortlist and related asset research, selection, header mockups, and implementation remain on hold by owner direction (CDESK-94 comment 12514). No production or review PR may include candidate backdrop artwork. Resume only with explicit owner approval. This hold is distinct from original Carbon instance sprites and the general local appearance-pack format defined here.

## Fallback and replaceability

- Invalid or missing pack: ignore pack, log actionable diagnostics, keep built-in assets.
- Missing slot: use built-in slot asset.
- Missing/invalid asset in an enabled slot: disable that slot, keep other validated slots only if policy allows; otherwise disable whole pack. v1 recommendation: disable whole pack for simplicity and predictability.
- Unknown future icon/profile reference: preserve stored preference metadata, render automatic/built-in fallback until the referenced asset becomes available.
- Pack removal: revert to built-in assets on next render; no profile data loss.
- Forked packs: must change `id` or versioning strategy clearly; forks inherit attribution obligations.

## Accessibility and UX constraints

- Text contrast, focus indicators, hit targets, and keyboard navigation must not regress.
- Reduced motion disables animated backdrops and motion-only affordances.
- Light, dark, and high-contrast/system appearance modes must remain supported.
- Packs cannot hide status, warnings, or recovery actions.
- Optional chunk grid, stepped action, or voxel/diorama studies are visual review candidates only; they require populated/empty, normal/compact, dark/light, and reduced-motion comparison before adoption.

## Local import/export policy

Future implementation should use a user-selected local file or directory through the trusted native shell. Import flow:

1. User selects local pack file/directory.
2. Carbon validates manifest and assets in a sandbox/temp location.
3. Carbon shows a review screen: name, version, authors, license, attribution, slots, warnings, and size.
4. User explicitly confirms install/import.
5. Carbon stores validated pack data in an app-managed local appearance-packs data region.
6. Export creates a data-only copy of the selected pack and its notice files; no personal data is included.

No network fetch, no background auto-install, no silent replacement.

## Proposed local storage model

Implementation detail for PR-B, recorded here for schema stability:

- Store installed packs under an app-managed `appearance-packs/` data region inside the selected Carbon data root.
- Keep imported pack contents immutable after validation; enable/disable state is separate metadata.
- Keep profile/library references as pack ID + slot ID + asset ID, never raw filesystem paths to user-owned import sources.
- Export reads from the validated app-managed copy, not the original user-selected path.

## Test matrix for future implementation

### Unit/validation

- Manifest schema accepts valid v1 pack.
- Unknown schema version/fields/slots rejected.
- Missing or invalid license/attribution rejected.
- Path traversal, absolute path, symlink, zip-slip, duplicate entries rejected.
- Oversized manifest/file/archive/pixel budget rejected.
- Unsupported media type/magic bytes rejected.
- Missing slot asset or undeclared file causes safe failure.

### Integration/manual

- Import valid pack from local file, review metadata, enable, disable, remove.
- Invalid pack shows actionable error and leaves built-in assets active.
- Populated/empty and normal/compact layouts remain legible.
- Dark/light/reduced motion/high-contrast checks pass.
- Keyboard focus remains visible over all approved slots.
- Pack removal/fallback preserves profile metadata and does not touch saves.

### Security/performance

- Malformed archive corpus.
- Pixel bomb/resource exhaustion corpus.
- Large-but-valid pack near limits.
- Repeated import/remove cycles do not leak files outside managed data region.

## PR sequencing

| PR | Status | Ownership | Gate |
| --- | --- | --- | --- |
| PR-A | This spec | `docs/design/appearance-packs.md` only for this assignment; broader index/schema examples may follow in separate approved docs work | Review for format/policy correctness. |
| PR-B | Proposed | Loader/validation prototype behind dev flag; gpui-launcher/profiles as needed | Requires PR-A agreement; no default enablement. |
| PR-C | Proposed | Visual studies and owner review packet | Owner approval required before any production adoption. |

## Open decisions

- Whether v1 ships directory import, zip import, or both.
- Whether `home_backdrop` motion uses MP4, frame packs, or both; MP4 is convenient but frame packs align with existing scenery packaging.
- Whether custom icon packs can override built-in icon IDs through explicit aliases, or only add new selectable IDs.
- Exact pixel/duration limits after prototype measurements.
- Whether pack enablement is global, per-profile, or both; per-profile selection needs profile schema review.

## Acceptance criteria for PR-A

- The spec names scope, non-goals, and owner hold constraints.
- The manifest is versioned, data-only, offline, and strict.
- Validation rules cover schema, paths, archive safety, media limits, and fallback.
- Provenance/license/attribution requirements are explicit.
- Accessibility/legibility/reduced-motion constraints are explicit.
- The document clearly separates proposed format/policy from unapproved production implementation.
