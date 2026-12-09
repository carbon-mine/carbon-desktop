# Vanilla manifest pinning and offline launch contract

This document defines how Carbon Desktop pins a Minecraft Java version's public
metadata, verifies its version JSON, asset index and game-file SHA-1 digests, and
establishes the boundary between a cached verified install and a qualified
offline launch. It is a docs-only contract. It changes no Rust code, lockfile,
profile, or other document.

The verification commands and observed results below are taken from
[`docs/vanilla.md`](../vanilla.md). Anything not explicitly recorded there as
run remains `Pending (Not Run)`.

## Scope

In scope:

- Pinning a saved profile's Minecraft version and its version JSON digest.
- Verifying the version JSON's internal id, release type, Java major and declared
  sizes against the pin.
- Verifying the asset-index digest and size.
- Verifying every game object, including native archives, by exact length and
  SHA-1.
- Cached offline verification and the limits of what an offline cache proves.
- Distinguishing unit/synthetic-fixture evidence from live Mojang downloads and
  from native gameplay qualification.

Out of scope:

- Account entitlement, Microsoft/Xbox sign-in and multiplayer permission.
- Java runtime selection, compatibility and protected launch.
- Native gameplay, input, audio, renderer or world-save qualification.
- Mod/loader content and Carbon registry releases.

## Version manifest pinning

`carbon_vanilla::prepare(root, profile_id, offline)` reads the selected version
from the saved profile and validates the local pin before any network use.

- The pin stores the version id, release type, expected HTTPS source and digest.
- The original JSON bytes are rehashed and the internal id/type plus typed Java
  and size fields are validated.
- A verified cache hit is returned in either online or offline mode.
- An offline miss or damaged object returns an instruction to prepare online.

On an online miss:

1. Fetch the public listing and require exactly one matching entry with the
   expected release or snapshot type.
2. The per-version URL must identify that exact version and SHA-1.
3. Fetch only that JSON and check the original bytes against the listing's
   SHA-1 before publication.
4. Atomically publish the verified object, then its version pin.

Metadata transport rules:

- TLS validation is required.
- The only allowed HTTPS hosts are `piston-meta.mojang.com` and
  `launchermeta.mojang.com`.
- The listing path is fixed; the version path takes the form
  `/v1/packages/<sha1>/<version>.json`.
- A redirect may switch between the two approved hosts while retaining the
  approved path.
- At most two redirects per request; a complete resource request is bounded to
  15 seconds; an individual connect attempt is bounded to 5 seconds.
- The listing JSON is capped at 2 MiB and the version JSON at 1 MiB.

## Asset-index verification

The version metadata declares an asset index with an id, size and SHA-1.

- `game_file_plan(root, profile_id, offline)` fetches and verifies the asset
  index as needed.
- The index is limited to 8 MiB.
- The index digest and size are checked exactly.
- Asset objects are fetched from `resources.download.minecraft.net`, with the path
  derived from each asset's digest in the index.
- The index's asset names and distinct object counts are reported by the plan.

## Native and library SHA verification

The plan applies Mojang's ordered OS and architecture rules and preserves
classpath order.

- Client JAR and declared client logging configuration come from
  `piston-data.mojang.com`, by exact object digest and filename.
- Libraries and declared native classifiers come from
  `libraries.minecraft.net`, by the exact reviewed library path.
- Asset objects come from `resources.download.minecraft.net`, by digest-derived
  path.
- Every object is verified by exact length and SHA-1 before publication.
- Native archives are ordinary verified objects on the classpath for supported
  modern LWJGL native JARs.
- If metadata requires the older extraction-classifier flow, preparation reports
  the layout as unsupported before beginning combined preparation.
- The managed `content/natives/` directory stays empty; a later protected runner
  supplies its own permitted writable native scratch.

## Cached offline launch boundaries

Offline verification trusts the previously accepted pin in the app-owned cache.

- Offline verification detects damaged bytes and inconsistent identities.
- There is no independent signature or freshness claim for an offline pin.
- The offline path reads every required object during a successful verification
  and opens no network client.
- A failure identifies the object to repair online.
- `has_game_install` checks for a matching receipt and file map.
- An explicit offline check establishes current byte integrity.
- `has_instance_view(root, profile_id)` checks for a matching cache receipt, a
  private content receipt and the small private version JSON. Full file
  integrity requires explicit verification.

What an offline cache does **not** prove:

- It does not prove account entitlement, a compatible Java runtime, or a
  protected runner.
- It does not prove native gameplay, window, input, audio or renderer behaviour.
- It does not prove a live Mojang download succeeded beyond the bytes already
  cached.
- WSL or JVM process start alone does not qualify a launch.

## Evidence classes

| Class | Meaning | Claim allowed |
| --- | --- | --- |
| `unit` | Deterministic `cargo test --locked -p carbon-vanilla` with disposable roots and injected metadata | Synthetic bytes and synthetic manifests only |
| `live-mojang` | Opt-in `#[ignore]` tests that contact Mojang HTTPS | Public metadata, catalog and plans only; no payload download or gameplay |
| `native-gameplay` | Real native Windows/Linux runs | Required for qualification; not claimed by this document |

## Qualification matrix

Statuses:

- `Verified (unit/synthetic)` - covered by deterministic tests.
- `Observed (opt-in live, 26 Nov 2026)` - run manually and recorded in
  `docs/vanilla.md`; not part of CI.
- `Pending (Not Run)` - not run or not claimed.

| Capability | Unit/synthetic fixture | Live Mojang download | Native gameplay qualification |
| --- | --- | --- | --- |
| Version pin + version JSON SHA-1 | Verified (`metadata_is_shared_across_profiles_and_reverified_on_each_cached_read`, `invalid_manifest_entries_and_damaged_payload_never_publish_a_binding`) | Observed (`live_mojang_metadata_and_offline_reopen`) | Pending (Not Run) |
| Catalog parse + offline reopen | Verified (synthetic manifest fixture, including invalid entries) | Observed (`live_mojang_version_catalog_and_offline_reopen`) | Pending (Not Run) |
| Client JAR import by SHA-1 | Verified (`source_handle_and_cache_are_verified_on_import_repeat_and_repair`) | Pending (Not Run) - no client download is performed | Pending (Not Run) |
| Asset-index fetch + SHA-1 | Verified (synthetic plan fixtures) | Observed (`live_public_game_plans`) | Pending (Not Run) |
| Game file plan | Verified (synthetic platform/native fixtures) | Observed (`live_public_game_plans`) | Pending (Not Run) |
| Full official game files + offline repeat | Pending (Not Run) in CI | Observed for 26.3 on native Windows (manual) | Pending (Not Run) |
| Private view materialization + reopen | Verified (inert synthetic inputs) | Observed for 26.3 on native Windows and WSL2 (manual) | Pending (Not Run) |
| Cached offline verification | Verified (offline reopen tests) | Observed (offline reopen after live fetch) | Pending (Not Run) |
| Game execution / gameplay | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |

## Reproduction commands

```sh
cargo test --locked -p carbon-vanilla
cargo test --locked -p carbon-vanilla live_mojang_metadata_and_offline_reopen -- --ignored --nocapture
cargo test --locked -p carbon-vanilla live_mojang_version_catalog_and_offline_reopen -- --ignored --nocapture
cargo test --locked -p carbon-vanilla live_public_game_plans -- --ignored --nocapture
cargo test --locked -p carbon-vanilla live_full_official_game_files_and_offline_repeat -- --ignored --nocapture
cargo test --locked -p carbon-vanilla live_private_26_3_view_from_public_cache -- --ignored --nocapture
cargo clippy --locked -p carbon-vanilla --all-targets -- -D warnings
```

The deterministic tests use a disposable library and an injected metadata source.
The catalog tests parse a synthetic manifest fixture, including deliberately
invalid entries, and reopen a published catalog offline. The import tests use
inert locally generated bytes with a test pin. The opt-in live checks use no
account or credentials.

## Non-goals and gates

- A green hosted or virtual CI run is build, test and lint evidence only; it is
  not live Mojang download or gameplay qualification.
- WSL filesystem checks are filesystem evidence only, not native Linux desktop
  or gameplay.
- Real native Windows and native Linux runs are required before any gameplay
  claim.
- This document supplies the contract and evidence labels; it does not run any
  test or claim any new result.

## Anchor index

| Anchor | What it establishes |
| --- | --- |
| `docs/vanilla.md` | Vanilla preparation, cache, catalog, import, planning and private view contract |
| `docs/vanilla.md` `## Retrieval and verification` | Pin, SHA-1, HTTPS hosts, redirects, caps, atomic publish |
| `docs/vanilla.md` `## Cache and result` | `vanilla-metadata-v1` layout and offline trust boundary |
| `docs/vanilla.md` `## Version catalog` | Catalog cache, synthetic fixture, known gaps |
| `docs/vanilla.md` `## Import an existing vanilla client JAR` | Client JAR SHA-1 import and status |
| `docs/vanilla.md` `## Review and prepare the complete game file set` | Asset index, object SHA-1, plan limits |
| `docs/vanilla.md` `## Prepare a private profile game directory` | Private view and offline boundary |
| `crates/vanilla/src/tests.rs` | Deterministic metadata and import tests |
| `crates/vanilla/src/game/tests.rs` | Deterministic plan and private-view tests |