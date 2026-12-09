# Registry subscription and release contract (draft, local/fixture)

Status: **contract draft for CDESK-54 Slice 1 (docs only)**. This document defines a synthetic, local, fixture-only registry/release contract note. It is not an implementation, not a live external registry subscription, and not signed-registry interoperability. Every item that depends on the CDESK-53 versioned sync contract is blocked until that handoff arrives.

Labels used throughout this document:

- `local` - applies to the application-owned, inert, deterministic fixture model already present in Carbon Desktop.
- `fixture` - synthetic data generated for review and refusal-path testing only.
- `contract-draft` - proposed shape for review; not normative and not implemented.
- `blocked-on-CDESK-53` - requires the independent versioned sync contract and test registry.
- `Pending (Not Run)` - a qualification cell that has not been executed.

Base verified against `origin/main` `08a24de5cf7fa79ec79a01cfc9133b575edfdacd`; every line anchor below was re-checked at that commit. The planning comment for this slice is CDESK-54 comment `13187`. The CDESK-53 signed contract is **not available** in this checkout or in the inspected inputs, so this document never claims signed-registry interop.

Related contracts: [Release promotion gates](release-gates.md), [Data retention contract](retention.md), [Local fixture storage](storage.md), [Discovery authority and handoff](discovery/README.md), [Home glass and scenery integration notes](handoff.md).

## Non-goals and the CDESK-53 gate

Out of scope for this slice and blocked or owned elsewhere:

- No live external registry subscription, production key bootstrap or rotation, or real publisher-signed ingestion.
- No entitlement inference from registry identity or publisher trust. A registry identity must never grant Minecraft entitlement.
- No claim that `crates/store` fixture behaviour is signed-registry interoperability. The local fixture supplies no signature or protocol acceptance.
- No path, URL, command, executable or command argument may be derived from a registry payload.
- No staging, download or activation from a selection. Selection is passive review only.
- External signed integration is blocked by CDESK-53 (versioned sync contract and independent test registry), which is the authority gate for this work.

## Verified anchors

The following anchors were checked against `origin/main` `08a24de5cf7fa79ec79a01cfc9133b575edfdacd`. They are the only repository facts this draft relies on.

| Anchor | Verified fact used by this draft |
| --- | --- |
| `docs/discovery/README.md:110-121` | No authoritative versioned Desktop sync contract or independent producer fixtures exists yet; local manifests are labelled only until the handoff arrives. |
| `docs/storage.md:3-5` | The storage slice is inert, application-owned data with no registry, provider, account or game process. |
| `docs/storage.md:62-80` | The loopback HTTP fixture is app-owned and allowlisted; no selectable URL or catalog; signed registry interoperability needs separate qualification. |
| `crates/store/src/lib.rs:50-62` | `Generation`/`Phase` model for local A/B state. |
| `crates/store/src/lib.rs:374-407` | Staging prepares the changed generation while the active one keeps serving. |
| `crates/profiles/src/storage.rs:350-376` | Atomic publish pattern for app-owned metadata indexes. |
| `crates/pack/src/lib.rs:365-401` | A reviewed SHA-256 must match before an import publishes an instance. |
| `docs/release-gates.md:1-45` | Release promotion is a separate manual gate; PR CI never publishes or implies production qualification. |
| `docs/retention.md:1-62` | Player data, shared caches and profiles are preserved by default; deletion modes are explicit and scoped. |

## Synthetic registry/release schema (contract-draft, local only)

The schema below is a **synthetic, fixture-only** shape for review. Field names are proposed; none is wired to a real registry. `contractVersion` is deliberately `null` because the CDESK-53 handoff that defines it is unavailable. No trust material is invented.

```json
{
  "schema": "carbon-registry-release",
  "schemaVersion": "0",
  "contractVersion": null,
  "registry": {
    "id": "local-fixture-registry",
    "label": "local/fixture only",
    "authority": "none - no external authority is asserted"
  },
  "publisher": {
    "id": "synthetic-publisher",
    "displayName": "Synthetic Publisher (fixture)",
    "trustState": "fixture-local-reviewed"
  },
  "release": {
    "id": "synthetic-release",
    "version": "0.0.0-fixture",
    "channel": "fixture",
    "scope": ["desktop-local-review"],
    "audience": "local-reviewer",
    "platforms": ["windows-x64", "linux-x64", "macos-arm64"],
    "compatibility": {
      "minDesktopVersion": "0.0.0",
      "maxDesktopVersion": null
    },
    "expiry": {
      "publishedAt": null,
      "expiresAt": null,
      "freshnessWindowSeconds": null
    },
    "content": {
      "manifestDigest": "sha256:fixture-only-not-a-real-digest",
      "changedFiles": [],
      "sharedFiles": [],
      "contentDigests": []
    }
  },
  "trust": {
    "signatureStatus": "fixture-unsigned",
    "keyId": null,
    "trustMaterialRef": null,
    "verificationResult": "not-applicable-local"
  },
  "diagnostics": []
}
```

In `release.compatibility`, `minDesktopVersion` is an inclusive lower bound and a non-null `maxDesktopVersion` is an inclusive upper bound, so a Desktop version equal to either bound is inside the range. A `null` `maxDesktopVersion` means there is no upper bound, not an unknown value. The fixture's `0.0.0..null` therefore admits every Desktop version at or above `0.0.0`; a platform mismatch is reported separately (see `PLATFORM_UNSUPPORTED` below) and is not a Desktop-version failure.

Schema rules (contract-draft):

1. `registry`, `publisher`, `release`, `compatibility`, `expiry`, and `content` are data only. They are never converted into a filesystem path, URL, executable, command argument, or entitlement.
2. `trust.signatureStatus` for any local fixture is `fixture-unsigned`. A local fixture is never presented as signed.
3. `trust.trustMaterialRef` is `null` unless and until the CDESK-53 handoff supplies trust material. No trust material is invented locally.
4. `contractVersion` is `null` until CDESK-53 supplies an immutable contract version.
5. `release.scope` and `release.audience` are authorization data for passive review only. A scope or audience mismatch is an authorization failure, not a staging trigger.
6. `content.manifestDigest` and `content.contentDigests` are compared as opaque strings using the existing reviewed-digest pattern (`crates/pack/src/lib.rs:365-401`); the fixture supplies no real digest authority.
7. `diagnostics` is an append-only list of diagnostic codes from the taxonomy below. It never contains secrets, tokens, absolute user paths, or host names.

## Trust states (local/passive only)

Trust states describe how a synthetic publisher/release is treated during passive review. No state in this list grants production trust.

| State | Meaning | Review permitted | Selection result |
| --- | --- | --- | --- |
| `untrusted` | Default state for any unseen or unrecognized metadata. | Yes, redacted metadata only. | `refused` while unrecognized. |
| `fixture-local-reviewed` | Synthetic metadata explicitly labelled as local/fixture and reviewed for schema only. | Yes. | `reviewable` when scope, audience and compatibility pass. Never treated as signed or production-trusted. |
| `rejected` | Failed a validation rule that results in rejection (schema, version, channel, digest, signature, malformed payload, symlink/special file, path-derived input, or entitlement inference). Scope/audience mismatches are authorization failures and expiry/freshness use their own states, exactly as the diagnostic table maps them. | Yes; the redacted diagnostic is always shown. | `refused` before it is actionable. |
| `expired` | `expiry.expiresAt` is in the past relative to the review time. | Yes. | `refused`. |
| `stale` | `expiry.freshnessWindowSeconds` exceeded without refresh. | Yes. | `refused`. |
| `revoked` | Reserved for CDESK-53 revocation semantics. | Reserved; not exercisable locally. | `refused`. |
| `withdrawn` | Reserved for CDESK-53 intentional withdrawal semantics. | Reserved; not exercisable locally. | `refused`. |

Explicitly absent: there is no `trusted-production`, `signed`, or `entitled` state in this draft. A registry identity or publisher trust state must never be converted into a Minecraft entitlement.

## Passive review and selection rules

- **Review** renders labelled, redacted metadata for any trust state, including `untrusted` and `rejected`.
- **Selection** is the separate request to choose a release for a later install. It is also passive: it must not stage, download, activate, mutate the filesystem, or change the active generation.
- A selection result is exactly one of: `reviewable`, `refused`, or `incompatible`.
  - `reviewable` - the trust state's selection column permits it and every authorization check (scope, audience) passes.
  - `incompatible` - the release is otherwise acceptable for review, but its platform or Desktop-version range does not match this build, so selection cannot apply here.
  - `refused` - a validation, authorization, safety or trust rule failed; the redacted diagnostic is reported instead of failing silently.
- When more than one row matches, the single result follows this precedence: `refused` over `incompatible` over `reviewable`. A record whose trust annotation is `TRUST_MATERIAL_MISSING` but whose platform or Desktop version does not match this build is therefore `incompatible`; `TRUST_MATERIAL_MISSING` records the fixture trust annotation only and never upgrades a compatibility failure.
- The active generation, phase and save revision remain unchanged by any review or selection action (`crates/store/src/lib.rs:50-62`, `crates/store/src/lib.rs:374-407`).
- Refusal happens before selection becomes actionable for bad signature, bad hash, expired, stale, wrong audience/scope, malformed payload, or symlink/reparse/special-file input.
- Any later install path keeps generation A healthy before generation B activation and preserves saves and settings per `docs/retention.md`.

## Diagnostic taxonomy (contract-draft)

Diagnostics are actionable, redacted and stable. They identify the failed rule and the affected data class or field role without exposing secrets, tokens, absolute paths or unrelated user data.

| Code | Trigger | Selection result | Trust state after the diagnostic |
| --- | --- | --- | --- |
| `REGISTRY_SCHEMA_UNKNOWN` | `schema` not recognized. | `refused` | `rejected` |
| `REGISTRY_VERSION_UNSUPPORTED` | `schemaVersion` or `contractVersion` unsupported or `null` where required. | `refused` | `rejected` |
| `PUBLISHER_UNKNOWN` | Publisher not present in the reviewed local set. | `refused` | `untrusted` |
| `CHANNEL_UNKNOWN` | `release.channel` not in the reviewed channel set. | `refused` | `rejected` |
| `SCOPE_MISMATCH` | Requested scope not in `release.scope`. | `refused` | unchanged (authorization failure) |
| `AUDIENCE_MISMATCH` | Reviewer audience not equal to `release.audience`. | `refused` | unchanged (authorization failure) |
| `COMPATIBILITY_FAILED` | Desktop version outside `compatibility.minDesktopVersion`..`compatibility.maxDesktopVersion` (both bounds inclusive when present; a `null` `maxDesktopVersion` is unbounded). | `incompatible` | unchanged |
| `PLATFORM_UNSUPPORTED` | `release.platforms` does not include this build's platform. | `incompatible` | unchanged |
| `EXPIRED` | `expiry.expiresAt` in the past. | `refused` | `expired` |
| `STALE` | Freshness window exceeded. | `refused` | `stale` |
| `BAD_HASH` | Reviewed digest mismatch (`content.manifestDigest` or a `content.contentDigests` entry). | `refused` | `rejected` |
| `BAD_SIGNATURE` | Reserved for CDESK-53 signature verification. Not exercisable locally; synthetic refusal path only. | `refused` | `rejected` |
| `MALFORMED_PAYLOAD` | JSON/field shape invalid or unknown fields. | `refused` | `rejected` |
| `SYMLINK_OR_SPECIAL_FILE` | Payload or referenced file is a symlink, junction, reparse point or special file. | `refused` | `rejected` |
| `PATH_OR_COMMAND_DERIVED` | A path, URL or command was derived from payload data. | `refused` | `rejected` (safety violation) |
| `ENTITLEMENT_INFERENCE_ATTEMPTED` | Registry or publisher identity used to infer Minecraft entitlement. | `refused` | `rejected` |
| `TRUST_MATERIAL_MISSING` | `trust.trustMaterialRef` is `null` (expected until CDESK-53). | `reviewable` (fixture-only) | `fixture-local-reviewed`; no production trust claim |

Every row is still reviewable in redacted form; a `refused` or `incompatible` selection reports the diagnostic rather than hiding the release.

## CDESK-53 mapping table

The table maps the handoff requested by `docs/discovery/README.md:110-121` to the local status of this draft. CDESK-53 is not available, so every external item remains blocked.

| CDESK-53 requested handoff item | Local status in this draft |
| --- | --- |
| Immutable source link and contract version | `blocked-on-CDESK-53`; `contractVersion` is `null`. |
| Schema and protocol profile | `contract-draft` synthetic schema only; not normative. |
| Canonicalisation rules | `blocked-on-CDESK-53`; not defined locally. |
| Trust bootstrap and rotation | `blocked-on-CDESK-53`; no trust material invented locally. |
| Signature verification | Synthetic refusal taxonomy only (`BAD_SIGNATURE`); no live verification. |
| Freshness and revocation | States reserved (`expired`, `stale`, `revoked`, `withdrawn`); not exercised locally. |
| Rollback policy | Reserved; not implemented in this slice. |
| Normative client error cases | `contract-draft` taxonomy; not normative. |
| Compatibility rules and publisher/registry/auth scopes | Draft fields only (`scope`, `audience`, `compatibility`); authority pending. |
| Signed releases A and B plus audience/platform variants | Not available; no fixture claim is made. |
| Exact manifests, SHA-256 identity, changed/shared file sets | Synthetic placeholders only; no real digests. |
| Test-only trust material, grants and conflict expectations | `blocked-on-CDESK-53`; absent. |
| Expired, bad hash/signature, stale, revoked, wrong-scope/unsupported variants | Acceptance cases listed below; qualification Pending (Not Run). |
| Key rotation and intentional withdrawal cases | `blocked-on-CDESK-53`; not modelled beyond reserved states. |
| Independent fixture registry version or immutable reference | `blocked-on-CDESK-53`; no hosting command supplied. |
| Reproducible hosting command and endpoint/response semantics | `blocked-on-CDESK-53`. |
| Read-only use and credentials through an authorized channel | `blocked-on-CDESK-53`. |
| Maintainer-side publish instruction and matching online-mode server inputs | `blocked-on-CDESK-53`. |
| Expected verification, install, update, denial and recovery results | Acceptance matrix below; qualification Pending (Not Run). |
| Fixture hashes, reproduction instructions and named review owner | `blocked-on-CDESK-53`; no hashes or owner recorded. |

## Acceptance matrix

| Case | Expected | Qualification |
| --- | --- | --- |
| Valid synthetic metadata | accepted for review; selection `reviewable` only when scope, audience and compatibility pass. No filesystem mutation. | Pending (Not Run) |
| Unknown schema or version | `refused` with actionable diagnostic. | Pending (Not Run) |
| Bad signature or hash | `refused` before selection is actionable. | Pending (Not Run) |
| Expired or stale metadata | `refused`. | Pending (Not Run) |
| Wrong audience or scope | `refused` as an authorization failure. | Pending (Not Run) |
| Registry identity used as entitlement | never accepted; `refused`. | Pending (Not Run) |
| Malformed, symlink, reparse or special-file payload | `refused`. | Pending (Not Run) |
| Selection review | Active generation, phase and save revision unchanged. | Pending (Not Run) |

## Qualification record

No qualification has been run for this slice. All cells are `Pending (Not Run)`.

| Qualification item | Evidence required | Status |
| --- | --- | --- |
| Synthetic schema review | Reviewer sign-off on field shape and labels. | Pending (Not Run) |
| Refusal-path review | Evidence for each diagnostic code. | Pending (Not Run) |
| Passive selection review | Evidence that no stage/download/activate occurs. | Pending (Not Run) |
| Native hardware/provider gates | Not applicable to this docs slice; required only for runtime claims. | Pending (Not Run) |
| Desktop CI Gate | Green required aggregate check on the PR. | Pending (Not Run) |

## Safety boundaries

- Registry metadata is untrusted input. No path, URL or command may be derived from payloads.
- No trust material is invented locally; it comes from the CDESK-53 handoff.
- Any later install path keeps generation A healthy before generation B activation and preserves saves and settings per `docs/retention.md`.
- Hosted or virtual runs never replace physical hardware or provider qualification gates (`docs/release-gates.md`).
- PR CI must never publish packages or imply production gameplay qualification.

## Explicitly not claimed

- No signed-registry interop is claimed.
- No production trust, entitlement, or publisher authority is claimed.
- No implementation, runtime behaviour, or test result is claimed beyond the anchors listed above.
- No CDESK-53 artifact, hash, endpoint, or owner is claimed to exist.