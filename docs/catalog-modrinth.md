# Modrinth catalog contract: search, review and compatible install

`CDESK-38` defines a search-and-install contract for Modrinth mods and mod packs. This document records that contract for review. It is **not** a statement that a Modrinth client ships: at `16d802c0` there is no Modrinth catalog client and no catalog UI. The only pack path is the native file picker's **Import pack** command, backed by `carbon_pack::review_file` and `carbon_pack::import_reviewed`. Every search, acquisition and install behaviour below is staged in slices 38-S0 through 38-S5, listed at the end.

Related contracts: [Personal profiles](profiles.md), [Prepare vanilla game files](vanilla.md), [Desktop CI](ci.md). The contract source is the `CDESK-38` implementation plan (comment `13171`, 1 December 2026), which extends the 30 November sequencing study. All line anchors here were re-verified at `16d802c0`; anchors from earlier commits may have moved.

## Status at `16d802c0`

| Capability | What exists today |
| --- | --- |
| Catalog browse / `GET /search` | Not shipped. No provider client, no catalog panel, no `Kind` variant for search. |
| Exact-version re-fetch | Not shipped. A search hit has never been an install authority. |
| Listing client files | `pending_files` is counted from the pack index but never fetched (`crates/pack/src/lib.rs:286-311`). |
| Download host restriction | Any HTTPS URL with a host and no credentials is accepted (`crates/pack/src/lib.rs:238-246`). The reviewed allowlist does not exist yet. |
| Pack review and import | The read-only review and the reviewed import are already separated, with a changed-file refusal (`crates/pack/src/lib.rs:361-375`). |
| Playing an imported pack | Refused by prepare, launch, setup review and server join until CDESK-34 qualifies the loader. |

The shell entry points stay read-only during search: `review_pack` (`crates/gpui-launcher/src/main.rs:1906-1927`), the `Kind` enum (`crates/gpui-launcher/src/popup.rs:46-58`), the import action (`crates/gpui-launcher/src/popup.rs:602-656`), the **Import pack** command (`crates/gpui-launcher/src/view.rs:1765-1768`), and the cancellable activity plumbing (`crates/gpui-launcher/src/data.rs:82-87`, `crates/gpui-launcher/src/main.rs:924-928`). No panel writes to disk; the Rust core supplies typed state.

## Two-phase authority

1. **Project search is discovery only.** Facet search over `GET /search` returns rows carrying the provider's stable project and version IDs, typed provenance and a compatibility reason. A row, a cached copy, a slug or a username is never authority to write.
2. **A filtered project version list narrows the choice.** After the user selects a project, the client fetches `GET /project/{id}/version` filtered by the target loader and Minecraft game version. The returned version records are display and selection input only; they are not install authority until the user makes an explicit choice and the exact record is re-fetched.
3. **The exact version record is the write authority.** After an explicit user choice, the selected version is re-fetched as a single `GET /version/{id}` record and re-checked against the target instance before any write. Its game version and loaders must match the target. A disagreement rejects the install even when the search row or filtered version list matched.
4. **Stable IDs only.** Store the provider's 8-character IDs, never slugs or usernames. The exact version record is re-fetched for the install; it is not reused from the search page or filtered version list.
5. **Offline is a state, not a fallback.** A cache hit reports `Cache` and remains display only. A miss returns an explicit "prepare online once" error rather than installing from stale claims. Reuse the existing provenance vocabulary: `CatalogSource` (`network`, `cache`, `fixture`), `GapReason` and `VersionCatalog` with `knownGaps` and `fetchedAt` (`crates/vanilla/src/catalog.rs:48-55`, `:69-83`, `:96-106`). A fixture entry is never installable metadata.

## Search request contract

- Facets: `categories` for the loader, `versions` for the Minecraft version, `project_type` for the content type.
- Paginate at 100 rows per page. A page of 101 is a named typed rejection, not a silent truncation.
- Content types in search scope are mods, mod packs, resource packs, shaders and datapacks. CDESK-126 owns provider/type extension and the Modrinth filters for the widened kinds.
- CurseForge is out of scope (CDESK-39 and CDESK-43).

## Host allowlist and request budget

- All requests are HTTPS only. Redirects that leave the reviewed host set are refused before a request is sent to the new target. A GitHub release-asset download that redirects outside the reviewed host set is refused and tracked as unsupported until an explicit qualification record admits that host; this contract adds no host to the allowlist.
- The reviewed allowlist is the Modrinth CDN plus the GitHub and GitLab hosts documented by the mrpack format. Hosts must be enumerated explicitly and reviewed before 38-S2 ships. Use the exact-string approach in `crates/vanilla/src/provider.rs:7-13` and its redirect rule at `:15-23`. The second precedent at `crates/runtime/src/lib.rs:382-395` also rejects a non-default port and any user info in the URL.
- This closes a real gap: `crates/pack/src/lib.rs:238-246` currently validates only the `https` scheme, the presence of a host and the absence of credentials. A record whose only download host is outside the allowlist is rejected before any request is attempted.
- Every response is bounded by a declared size cap and reject non-200 statuses. Timeout, redirect and body precedents are `crates/vanilla/src/provider.rs:25-85` (15-second total budget, 5-second connect, at most two redirects, capped body, non-200 refused) and `crates/vanilla/src/game/transfer.rs:15-24` (HTTPS only, no redirects, 6-second connect, 120-second request, eight idle connections per host). A content-length mismatch is rejected before reading.

## Rate limit and retry

- The one-attempt transport performs no sleep or retry. It carries a typed `Retry-After` value across its boundary and applies no floor, ceiling or fallback of its own; the concrete transport enforces only fixed timeouts (five-second connect, 15-second total request). There is no cancellation and no remaining-request deadline. The orchestration layer described below is future work, not implemented by `SearchService`: it would own the floor, deadline bound, fallback, retry and cache policy.
- Send one Carbon-identifying User-Agent on every request.
- Modrinth documents 300 requests per minute per IP. The policy below is a future caller orchestration responsibility, not behaviour `SearchService` already applies: one attempt returns a parsed but unbounded `Retry-After` advisory under a fixed 15-second request timeout, with no cancellation and no remaining-request deadline. When that caller exists it should treat HTTP 429 and 5xx as temporary and honour `Retry-After` when present and syntactically valid, whether it is `delay-seconds` or an HTTP-date in any of the three RFC 9110 forms, but only for values the transport actually parses (`crates/catalog/src/search_transport.rs:366-380`), and must bound every advisory, numeric or dated, before use: HTTP 429 waits at least the 30-second rate-limit floor, HTTP 5xx waits at least the 60-second minimum temporary delay, and the caller must clamp both to the operation's remaining deadline (that clamp is not implemented here). The deadline clamp follows `DeviceLogin::reschedule` as a precedent, which limits an advertised delay to the device-login lifetime (`crates/account/src/device.rs:462-475`); without it a valid multi-year `delay-seconds` value or far-future HTTP-date could stall the caller. Missing or syntactically unusable `Retry-After` is `None` and falls back to that delay rather than an unbounded or zero wait. A valid `0` or an already-expired HTTP-date is not malformed: it remains a valid zero delay, not the fallback, and is then subject to the same floor and deadline as any other advisory. The classification and parsing precedent is `crates/account/src/transport.rs:150-164`, where 429 and 5xx are temporary and `Retry-After` is parsed once; malformed advertised syntax is not trusted as an immediate retry. The floor and delay-limit precedents are `crates/account/src/device.rs:11-16`. Two shipped parse limits are not promises of support. A digit-only `delay-seconds` value wider than `u64` (for example `18446744073709551616`) is all digits yet unrepresentable as seconds (`:368-369`), so it fails `u64` parsing and is not a date: the transport reports `None` and the caller falls back to the fixed delay instead of honouring that value. RFC 850 two-digit years follow `httpdate`'s fixed window (`70..=99` maps to 1970-1999, `00..=69` to 2000-2069) rather than RFC 9110's sliding 50-year window, and the weekday must agree with that fixed-window date; `Thursday, 06-Nov-70 08:49:37 GMT` would denote 2070 under RFC 9110 but resolves to a Friday in 1970 here (`:371`), so validation rejects it and the transport again reports `None`. Only RFC 850 dates inside that fixed century window with a consistent weekday are usable; do not treat every syntactically valid three-form date as parsed.
- Treat HTTP 410 as "client must be updated" and do not retry it.
- A single retry on a 5xx or transport failure follows `crates/vanilla/src/game/transfer.rs:25-59`; it is not an unbounded backoff loop.
- No live provider traffic belongs in this wave. Gate 38-G1 requires owner approval and a real authorized source record.

## Loader and Minecraft compatibility gating

- The target game version comes from the closed `VanillaVersion` set (`crates/profiles/src/lib.rs:36-67`); an unsupported version is rejected before preview (`crates/pack/src/lib.rs:275-282`). Do not widen `VanillaVersion` and do not change the persisted `ImportedPack` shape (`crates/profiles/src/lib.rs:69-75`).
- Recognised loader dependency keys are `forge`, `neoforge`, `fabric-loader` and `quilt-loader`. An unrecognised key or a second loader rejects the pack before preview (`crates/pack/src/lib.rs:286-300`) because the format explicitly allows new dependency IDs to appear. Fail closed.
- The exact version record must match both the game version and the loader of the target instance. Loader installation and loader metadata are CDESK-34 work, not this story.
- **"Add a mod"** writes into a CDESK-34-qualified instance. **"Create a separate pack instance"** acquires every `pending_files` entry through the same verified-acquisition seam and publishes through the existing journal. Both halves wait on CDESK-34.
- Until the CDESK-34 qualification record exists, an imported pack stays refused by every path in the refusal set: `crates/vanilla/src/lib.rs:152-165` (selection for prepare), `crates/vanilla/src/game/launch.rs:211-219` and `:256-263` (launch review and audited inputs), `crates/setup/src/lib.rs:53-55` (launch-input review), and `crates/profiles/src/server.rs:185-198` (server join). The shell repeats the predicate at `crates/gpui-launcher/src/main.rs:2149-2154`.

## Reviewed SHA-256 import boundary

- `review_file(path)` is read-only and returns a `PackReview` with a UUID `importId`, name, `gameVersion`, `sha256`, description, loader, `pendingFiles` and `overrides` (`crates/pack/src/lib.rs:39-48`, `:361-363`).
- `import_reviewed(root, source, expected_sha256, import_id)` re-opens and re-inspects the source and refuses when the recomputed archive SHA-256 differs from the reviewed digest (`crates/pack/src/lib.rs:365-375`). This archive-level SHA-256 check confirms that the archive matches the bytes previously reviewed. Per-file acquisition hashes are checked separately.
- Per-file descriptors require a declared size, a 40-hex `sha1` and a 128-hex `sha512` before anything is accepted (`crates/pack/src/lib.rs:233-237`, `:268-273`). The planned acquisition seam must verify the declared size plus SHA-1 and SHA-512 over staged bytes with a one-byte overflow abort, stage in the destination directory, sync, then publish. The existing vanilla SHA-1 transfer is a pattern for staged-byte verification and publish, not proof of dual-hash support (`crates/vanilla/src/game/transfer.rs:61-93`, `:120-153`).
- Input bounds: 16 MiB archive, 256 KiB index, 4096 entries and the fixed `modrinth.index.json` name (`crates/pack/src/lib.rs:13-16`); 64 MiB unpacked client overrides (`:185-198`); 1 TiB declared payload (`:268-273`). The single-file open refuses links and reparse points and enforces the size cap (`:92-137`). Archive-level checks refuse duplicate names, non-zero offsets, overlapping entries, encrypted entries and unsupported unix modes (`:139-198`).
- The write scope stays the six game-owned directories at `crates/pack/src/lib.rs:331-342`. Reuse the path validator (`:57-82`) and the file/directory/case-alias collision registrar (`:344-359`); do not write a second path check. Overrides are copied only into the staged `game/` directory with sync (`:393-424`). No JAR is opened as executable code and no installer or processor is run.
- Publication order is journal before content: the import record is validated at `crates/profiles/src/storage.rs:184-204`, the staged content is published and recovered at `:206-261`, and `recover_import` preserves ambiguous state at `:263-324`. A bad hash, a truncated body or an over-long body discards the stage and leaves the previous generation and `game/` untouched. `pending_files` only falls when a file is verified and published; the journal keeps it at or below 4096.

## Synthetic offline test matrix

Every case uses inert fixtures and injected responses. No socket is opened and no account is used.

- Facet search returns 100 rows at the page limit and refuses 101 with a named reason.
- A row matching the game version and loader yields a version ID; a mismatch is shown with an explicit reason and cannot be installed.
- A filtered project version list is display and selection input only; no install proceeds until the user makes an explicit choice and the selected version is re-fetched as `GET /version/{id}` and re-checked.
- The exact-version re-check rejects a record whose `game_versions` or `loaders` disagree with the target, even when the search row or filtered version list matched.
- A record whose only download host is outside the allowlist is rejected before any request.
- A GitHub release-asset download that redirects outside the reviewed host set is refused before the redirected request is sent, recorded as unsupported until explicit qualification, and does not widen the allowlist.
- Malformed `sha512`, malformed `sha1` or a declared size above the ceiling fails before publish.
- A truncated body and an over-long body fail with distinct typed reasons and leave the previous generation and `game/` intact.
- A changed source archive between review and import is refused (`crates/pack/src/lib.rs:373-375`).
- Two overrides differing only by case, an override with `..`, a device name, a trailing dot and a name containing a backslash are all rejected.
- A pack with an unknown loader key or two loader keys is rejected before preview.
- `pending_files` counts are exact for required, optional and client-unsupported entries and remain unchanged until each file is verified.
- A retry after a partially acquired set reuses already verified objects and re-fetches only the missing ones.
- Cancellation between chunks leaves verified content reusable and the instance unchanged.
- An imported pack instance remains refused by the whole refusal set above until CDESK-34's qualification record exists.

The eventual implementation runs under the locked workspace test and strict Clippy commands in [Desktop CI](ci.md) and must pass **Desktop CI Gate** on all six native platforms. This documentation-only change runs neither Cargo nor the native app.

## Additional content exact-version matching (`CDESK-126`)

`crates/catalog/src/additional_content.rs` adds a metadata-only match for one already-fetched exact version of a resource pack, shader pack or datapack. It reuses the exact-version parser for the provider IDs, primary file, SHA-1/SHA-512, safe file name, size and bounded input, and `assess_content_target` for the exact game version, caller-supplied shader runtime and explicit world selection. Resource packs and shader packs route to an instance; datapacks route to an explicitly selected world.

The caller supplies the kind explicitly and must bind it to a verified project before matching; the exact-version payload does not establish that binding. Unsupported kinds (`mod`, `modpack`, `plugin`) and malformed or mismatched records fail closed. Provider loader families and unfamiliar loader tags are preserved by the parser but are not consulted, so mod/modpack loader-family matching never applies to these kinds. The result is descriptor metadata and a target assessment only; it asserts no authenticated provider claim, grants no install permission and writes nothing.

## Slices, ownership and gates

| Slice | Scope | Files |
| --- | --- | --- |
| 38-S0 | Shared compatibility model, consumed by CDESK-38, CDESK-34 and CDESK-40. Ships with whichever story lands first. | `crates/compat/Cargo.toml`, `crates/compat/src/lib.rs` |
| 38-S1 | Modrinth catalog core: parse search and version bytes, build and validate facets, re-validate the exact version record, return typed results and rejections. Fetch is injected so tests never open a socket. | `crates/catalog/` (`Cargo.toml`, `src/lib.rs`, `src/search.rs`, `src/version.rs`, `src/provider.rs`, `src/cache.rs`, `src/tests.rs`, `fixtures/`) |
| 38-S2 | Parameterised host-allowlist acquisition seam: verify size and both hashes before publish. Callers unchanged in this slice. | `crates/acquire/` |
| 38-S3 | Read-only browse and review UI; renders local versus remote, provenance and qualification status. | `crates/gpui-launcher/src/catalog/mod.rs`, `catalog/panel.rs`, `popup.rs` |
| 38-S4 | Install halves, gated on CDESK-34: "add a mod" and "create a separate pack instance" through 38-S2 and the profiles journal. | `crates/catalog/src/install.rs`, `crates/pack/src/lib.rs`, `crates/gpui-launcher/src/catalog/install.rs` |
| 38-S5 | Evidence, owner-gated: 38-G1 live authorized-source record and 38-G2 native gameplay. | Evidence only |

Non-goals: loader installation or metadata (CDESK-34); gameplay claims (38-G2) and live provider traffic in this wave (38-G1); CurseForge (CDESK-39 and CDESK-43); widening `VanillaVersion` or changing the persisted `ImportedPack` shape; and any UI write to disk. Resource packs, shaders and datapacks are in search scope; CDESK-126 owns provider/type extension and the Modrinth filters, and acquisition or install support for those kinds stays out of scope here.

**Gate 38-G1 (real authorized source) and gate 38-G2 (native gameplay) are not satisfied.** The sequencing study made no live provider request, performed no download and used no account, and this documentation slice does not change that.

Sources: [Modrinth API](https://docs.modrinth.com/api/), [search projects](https://docs.modrinth.com/api/operations/searchprojects), [list project versions](https://docs.modrinth.com/api/operations/getprojectversions), [get version](https://docs.modrinth.com/api/operations/getversion), [Modrinth terms](https://modrinth.com/legal/terms), [mrpack format](https://support.modrinth.com/en/articles/8802351-modrinth-modpack-format-mrpack).
