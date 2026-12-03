<!-- SPDX-License-Identifier: MPL-2.0 -->

# CurseForge access and ingestion contract

Status: **unshipped contract**. Docs-only slice for CDESK-39 and CDESK-40. No Rust, Cargo, provider request, archive-import implementation, download resolution, or native runtime behavior is shipped by this document.

Read this together with [CurseForge manifest archive import contract](../import-curseforge.md), [Pack dependencies and catalog updates](../pack-dependencies.md), [Launcher discovery and first-build handoff](README.md), [Release promotion gates](../release-gates.md), and [Desktop CI](../ci.md).

No live CurseForge API call, download, or provider traffic has been performed for this contract. Every live CurseForge cell below is `Pending (Not Run)` and externally gated.

## Scope

- **CDESK-39 — CurseForge provider access / key-management boundary.** Establish authorized CurseForge API use, including service access approval, API key handling, approved hosts/endpoints, rate-limit and outage reporting, terms and attribution obligations, and the author-controlled project distribution toggle. Search and install of a permitted mod or modpack is gated on approved provider access.
- **CDESK-40 — modpack/file ingestion contract.** Define how CurseForge mods, modpacks, and file entries enter Carbon Desktop as typed resolution and review items: third-party distribution flags, fallback/manual download prompts, hash verification, attribution, immutable pins, provenance changes, and unavailable-state reporting. This consumes the resolution vocabulary in `docs/pack-dependencies.md` and the offline archive boundary in `docs/import-curseforge.md`; it does not replace either.

## Non-goals

- No API client implementation, provider authentication, or live provider traffic.
- No API key, credential, private library, or personal data in the repository or CI.
- No unofficial scraping, third-party mirror, or cached-URL guessing.
- No download resolution, extraction, loader installation, Java provisioning, launch, or gameplay claim.
- No bypass or override of an author's distribution setting.
- No persisted schema change to `ImportedPack`, `profiles.json`, or the library schema.
- No Forge/NeoForge/Fabric/Quilt loader installation or processor execution.
- No managed-registry, server-join, or release-promotion claim.

## External gate

CDESK-39 is externally gated on approved CurseForge provider access. The two halves below must not be conflated, matching the split already recorded in `docs/import-curseforge.md` and `docs/discovery/README.md`.

| Half | Status | What it covers | What it must not do |
| --- | --- | --- | --- |
| Offline archive contract | Parallel now, unshipped | Parse and validate a local CurseForge manifest archive; enumerate manifest file entries as unresolved requirements; copy only allowed override content into a new instance through the existing journaled import path; report unresolved counts and omissions before mutation. | No provider request, no API key use, no terms decision, no unofficial scraping, no third-party mirror, no cached URL guessing, no download resolution. |
| Provider resolution and restricted download handling | Gated by CDESK-39 | Resolve `projectID`/`fileID` entries through approved CurseForge access, verify returned digests/sizes, distinguish restricted/missing/not-distributable/provider-failure outcomes, and support any approved manual user-assisted path for author-disallowed files. | Must not start before Desktop has approved service access and fixture/distribution permissions. Must not present an unavailable provider as a generic failure. |

The discovery baseline already records this gate: CurseForge catalog/download qualification is blocked until Desktop has approved service access and fixture permissions, and author-controlled distribution may make files unavailable (`docs/discovery/README.md` L96). CurseForge manifest is also named as a per-source mapping that requires its own permissions and mapping review (`docs/discovery/README.md` L97). Before import/export, Carbon should list mapped files, omissions, private data, and terms (`docs/discovery/README.md` L34).

## CurseForge provider access and key-management boundary (CDESK-39)

### Approved service access

- CurseForge is a separate third-party service with its own API terms and project distribution controls. Desktop must obtain approved service access and fixture/distribution permissions before any live use. Approval is not implied by the existence of a public API or by this document.
- Project/file availability is author-controlled through the CurseForge project distribution toggle. If an author disables third-party distribution, the project and its files are not available through the third-party API. Carbon must treat that as a typed unavailable state, not as a generic "not found" and not as a retryable transport failure.
- Default existing projects allow distribution, but new projects require an explicit choice. Carbon must not assume distribution is allowed for any project without checking the current provider response.
- Live access, search, download, and restriction handling remain `Pending (Not Run)` and externally gated until approval and redacted evidence are recorded.

### API key management

- Each Developer is issued a unique, non-transferable API key. The key may not be shared with any third party and may be disclosed only to authorized recipients under corresponding confidentiality obligations.
- The API key must never be committed to the repository, embedded in client binaries in a recoverable form, placed in CI configuration, or printed in logs, diagnostics, crash reports, or support bundles.
- Long-lived credentials belong in the trusted broker and OS credential store, following the same broker discipline as other provider credentials. If no usable credential store exists on a platform, persistence is blocked and reported rather than weakened.
- Key rotation, revocation, expiry, and removal must be supported through the broker path. A terminated or revoked key must be deleted or destroyed in all copies, including authorized recipients.
- Quota or paid-tier escalation, if required by Overwolf, is an owner decision and is not assumed by this contract.

### Approved hosts, endpoints, and redirects

- CurseForge requests must use an approved host/endpoint set recorded by the provider owner. The approved-host pattern and redirect-preservation behavior already used for provider requests must be reused; approved hosts must not be widened without explicit approval and review.
- Redirects must not be followed to hosts outside the approved set. A redirect to an unapproved host is a refusal, not a convenience.
- No proxy, VPN, or geographic concealment may be used to access the API. Carbon must not implement or document such access.
- All requests must use the Carbon-identifying client identity required by the provider terms and must not impersonate another client or launcher.

### Rate limits and provider-state reporting

- Quota, 429, 410, timeout, and provider-error states must be surfaced as distinct provider-state reasons. They must not be collapsed into "not found", "unavailable", or a generic network failure.
- Retry behavior, if any, must be bounded, explicit, and recorded. It must not mask a restriction or removal as a transient failure.
- Provider outages must leave the current accepted state intact. No partial mutation, pin change, or catalog update may occur because of an incomplete provider response.

### Terms, caching, and attribution obligations

- The API terms include restrictions on copying, sublicensing, adapting, modifying, reverse engineering, circumventing security mechanisms, and competing use of the platform, API, or SDK. Carbon must not build a competing CurseForge client or redistribute CurseForge platform material.
- The terms include a restriction on saving or caching data obtained through the API or SDK. Carbon must not treat cached CurseForge-derived metadata as durable authority unless that use is explicitly reviewed and permitted. Any permitted cache must be bounded, re-verified, and invalidated according to provider terms.
- Attribution and notices must be preserved. Project and file attribution, author names, links, and license notices supplied by the provider must not be stripped, rewritten, or hidden.
- CurseForge project distribution settings must be respected. If distribution is disabled, Carbon must not attempt to obtain the project or file through another path, mirror, or cached URL.
- Downloads made through a third-party service do not count toward the author's total downloads or reward program earnings. Carbon must not imply otherwise to users or authors.
- Intellectual property and license compatibility must be reviewed before any redistribution or bundling. Carbon redistributes nothing by default.

## Modpack/file ingestion contract (CDESK-40)

### Relationship to existing contracts

- `docs/pack-dependencies.md` defines the typed resolution and catalog-update vocabulary. CurseForge ingestion must reuse that vocabulary (`Required`, `Optional`, `Conflict`, `Unavailable`, `CatalogUpdate`, gap reasons, pin guards) rather than create a parallel one.
- `docs/import-curseforge.md` defines the offline archive boundary, path safety, write scope, unresolved requirements, persistence, and recovery rules. Provider resolution is the gated half of that split and must not weaken the offline half.
- `crates/pack`, `crates/profiles`, and `crates/store` safety baselines remain authoritative for path validation, archive bounds, write scope, journaled import, review-before-apply, optimistic concurrency, and recovery.

### Third-party distribution flags

- Distribution status is a first-class ingestion state, not a footnote. A file or project that is not distributable through the API must be reported as `Unavailable` with a distinct typed reason.
- Expected unavailable reason codes include, at minimum:
  - `DistributionRestricted` — author or project disabled third-party distribution through the CurseForge project distribution toggle.
  - `LicenseRestricted` — license or terms prohibit the requested use or redistribution.
  - `GeographicRestricted` — provider-reported regional restriction.
  - `ProviderPolicyRestricted` — provider policy, quota, or access-tier restriction.
  - `NotFound` — project or file does not exist.
  - `Withdrawn` — previously available project/file or pinned version is no longer available.
  - `ProviderError`, `ProviderTimeout`, `RateLimited`, `Removed` — provider-side or transport failure, distinct from restriction and not-found.
- The UI and resolution result must never present one cause as another. In particular, `DistributionRestricted` must not be rendered as `NotFound`, `ProviderError`, or a generic unavailable state.
- A restricted or non-distributable entry must not be silently skipped, remapped to latest, or replaced by a similarly named file.

### Fallback and manual download prompts

- Automatic download is unavailable whenever a file is restricted, missing, withdrawn, or otherwise not verifiable through approved access. In that case Carbon may offer a user-assisted manual import path only if that path is explicitly approved.
- A manual prompt must:
  - state the typed reason automatic download is unavailable;
  - identify the exact project and file identifiers and, when known, the expected digest and size;
  - direct the user to obtain the file through an approved, legitimate channel rather than an unofficial mirror;
  - require an explicit user action to select a local file;
  - verify the selected file's digest and size before acceptance;
  - preserve review-before-apply, so the user-provided file remains a candidate until the reviewed resolution is applied;
  - refuse a file whose digest or size does not match the expected value, or whose identity cannot be established;
  - never silently substitute a different version or "closest" match.
- A manual path must not guess, construct, or reuse cached download URLs. It must not scrape project pages or use third-party mirrors.
- If a manual path is not approved for a given restriction, the entry remains unavailable and the resolution cannot be applied for that entry.

### Hash verification

- Every file accepted through CurseForge access must be verified against the digest and length reported by that approved access before it is considered installed, reused, or counted as resolved.
- A mismatch in digest or length is a hard failure. The file must not be activated, must not reduce pending work, and must not be shared as an immutable byte.
- Offline CurseForge manifest entries carry no hashes or download URLs. They remain unresolved until approved provider resolution supplies and verifies a digest. `pending_files` may represent the unresolved count only while it stays consistent with journal and import validation; an over-large manifest or import must be refused, not clamped.
- Archived source documents are untrusted. Resolution and verification derive from re-parsed, re-verified input, not from a previously accepted index or cached metadata.
- Shared immutable mod bytes may be reused only when keyed by a strong content digest and length, with provenance and update authority kept separate. A restricted or unverified file must never enter the shared byte pool.
- Verification evidence must be redacted and must not include API keys, account identifiers, signed URL parameters, or personal data.

### Attribution

- Project and file attribution, author identity, source links, license information, and notices supplied by the provider must be preserved and displayed where the corresponding content is shown or installed.
- Carbon must not strip, alter, or obscure attribution to make restricted content appear unrestricted.
- Carbon must not represent third-party downloads as CurseForge author downloads or reward-program activity.
- Any display of CurseForge-derived metadata must respect the provider terms on caching and saving data, including the no-cache restriction where applicable.

### Catalog update review

- Catalog updates involving CurseForge content must use the `CatalogUpdate` review shape: `added`, `removed`, `retained`, `repinned`, `provenanceChanged`, `gaps`.
- A pinned entry that is missing or withdrawn becomes a typed gap (`PinnedVersionMissing` or an equivalent specific unavailable reason). It must not be remapped to latest, floating, or "closest" content.
- Provenance changes are review items, not silent refreshes. A change in source host, provider identity, signature/provenance metadata, or trust signal moves the entry into `provenanceChanged` or `gaps`.
- Catalog metadata sidecars must keep digest and byte-count verification before cached data is trusted. Corrupt or relabelled records are ignored and the previous catalog remains active.
- Pending file counts must not be decremented on cached provider metadata alone. Only verified publication may reduce declared pending work.

### Safety and write scope

- Every path in a resolution must pass the existing pack path validator and registrar before it can be listed as installable. Traversal, device names, trailing dot or space, backslashes, and case aliases are rejected, never normalized into acceptance.
- Writes remain limited to game-owned content directories allowed by the pack contract: `config`, `mods`, `resourcepacks`, `shaderpacks`, `defaultconfigs`, `kubejs`.
- Personal worlds, saves, options, logs, screenshots, account state, launcher metadata, and launch configuration remain outside archive write scope.
- Imports create a new Carbon instance/profile content area and must not write into an existing instance's player-owned data except through the explicitly designed, journaled import publication flow.
- Interrupted apply or recovery must preserve complete previous or complete new state, never a half-published instance.

## Live qualification matrix

All live CurseForge API and download cells are `Pending (Not Run)` and externally gated. Offline synthetic coverage, where it exists, is recorded separately and does not advance a live cell.

| Check | Anchor | Status |
| --- | --- | --- |
| Approved CurseForge service access and fixture/distribution permissions | `docs/import-curseforge.md` L18; `docs/discovery/README.md` L96 | Pending (Not Run) — externally gated |
| API key issuance, storage, rotation, and removal | API terms L2.2; `docs/account.md` broker discipline | Pending (Not Run) — externally gated |
| Approved host/endpoint set and redirect handling | `crates/vanilla/src/provider.rs` L7, L91 | Pending (Not Run) — externally gated |
| No proxy/VPN or identity concealment | API terms L3.1(e) | Pending (Not Run) — externally gated |
| Terms and no-cache compliance review | API terms L3.1 | Pending (Not Run) — externally gated |
| Attribution display review | Project distribution article | Pending (Not Run) — externally gated |
| Permitted mod search through approved access | CDESK-39 scope | Pending (Not Run) — externally gated |
| Permitted modpack search through approved access | CDESK-39 scope | Pending (Not Run) — externally gated |
| Permitted file download with digest and size verification | CDESK-39/CDESK-40 hash verification | Pending (Not Run) — externally gated |
| Restricted/author-disabled file handling as typed unavailable | Project distribution article; CDESK-40 distribution flags | Pending (Not Run) — externally gated |
| Geographic or provider-policy restriction handling | CDESK-40 unavailable reasons | Pending (Not Run) — externally gated |
| 429/410/provider-error handling as provider-state reasons | `docs/discovery/README.md` L33, L66 | Pending (Not Run) — externally gated |
| Rate-limit behavior and retry bounds | API terms L2.3 | Pending (Not Run) — externally gated |
| Approved manual user-assisted import for restricted files | `docs/import-curseforge.md` L18, L88-L91 | Pending (Not Run) — externally gated |
| Catalog update review with live provider data | `docs/pack-dependencies.md` catalog update contract | Pending (Not Run) — externally gated |
| Missing/withdrawn pinned entry as typed gap | `docs/pack-dependencies.md` missing-pin guard | Pending (Not Run) — externally gated |
| Provenance-change review with live provider data | `docs/pack-dependencies.md` provenance-change guard | Pending (Not Run) — externally gated |
| Archive safety and personal-path refusals for CurseForge archives | `docs/import-curseforge.md` archive safety | Pending (Not Run) — externally gated (offline synthetic fixtures may exercise the parser without provider traffic) |
| Redacted evidence capture with tested SHA | `docs/release-gates.md` provider/account gate | Pending (Not Run) — externally gated |

No live cell is claimed as passed by this document. A green CI run, hosted test, or offline synthetic fixture does not convert any live cell to passed.

## Evidence requirements

Any future implementation slice must record, at minimum:

- exact tested commit SHA and branch context;
- provider access approval provenance and fixture permissions;
- redacted evidence only, with no API keys, credentials, personal libraries, or game downloads;
- tested platform and build details;
- observed result for each live cell moved from `Pending (Not Run)` to passed or failed;
- unresolved limitations and any cells that remain gated.

Promotion of any claim that depends on these cells requires the provider/account gate in `docs/release-gates.md` and the separate owner-approved release promotion gate.

## Acceptance criteria for this docs slice

- Only `docs/discovery/curseforge-ingestion-contract.md` is added.
- No Rust, lockfile, `home.rs`, or other document is modified.
- No Cargo command is run.
- `git status --short` shows only `docs/discovery/curseforge-ingestion-contract.md`.

## Related anchors

- `docs/import-curseforge.md` L3, L9, L11-L18, L28-L35, L56-L72, L82-L91
- `docs/pack-dependencies.md` (resolution entries, conflict/unavailable reasons, catalog update, guards, safety)
- `docs/discovery/README.md` L33-L34, L66, L96-L97
- `docs/release-gates.md` L35 (provider/account gate)
- `docs/ci.md` L36 (no private inputs in CI)
- `crates/pack/src/lib.rs` L13-L15, L57-L82, L331-L359, L361-L433, L547-L565
- `crates/vanilla/src/provider.rs` L7, L91
- `crates/vanilla/src/catalog.rs` L69-L128, L177-L184
- `crates/profiles/src/lib.rs` L71-L75, L156-L181
- `crates/profiles/src/storage.rs` L184-L324