# Sync contract intake checklist (CDESK-53)

This document is the intake checklist for the versioned sync contract that the sync
workstream owner supplies to Carbon Desktop. It turns the prose request in
[Launcher discovery and first-build handoff](discovery/README.md#c1c2-managed-contract)
into rows the owner can fill in and reviewers can sign off one at a time.

It is a **request and acceptance checklist**, not a received contract. No row is
received, reviewed or represented by a fixture today. The signed A/B manifests, trust
anchors, revocation feed and reference registry remain an external gate; Desktop does
not invent or substitute for them. The client-side authority boundary that will consume
these artifacts is recorded in
[ADR 0005](adr/0005-sync-trust-boundary.md).

## How to use this checklist

1. The sync owner names an immutable source (commit SHA or equivalent) in **SC-01** and
   supplies the artifacts against it.
2. The Desktop reviewer records `Received` with the source location, then `Reviewed`
   with the reviewer and date. A row is reviewed only when the artifact matches the
   accepted format and stays within the Desktop bound.
3. Synthetic fixtures derived from the reviewed artifact are added under
   `fixtures/` (or the crate that owns them) and the row records `Fixture added` with the
   path. Fixtures contain no real publisher key material and are labelled synthetic.
4. A row that cannot be supplied is marked `Deferred` with a named reason and a date.
   Deferral does not silently pass the gate.

Status vocabulary: `Not received`, `Received`, `Reviewed`, `Fixture added`, `Deferred`,
`Refused`. A whole row is complete only when every artifact it names is reviewed and has
a fixture. `Deferred` keeps the gate open unless the sync owner records the row as not
applicable for the contract version.

**Maximum sizes are Desktop acceptance caps proposed for negotiation, not agreed terms.**
They protect the parser and the UI from unbounded input. The contract may specify
smaller limits. A larger artifact is refused with a typed error, never truncated. The
caps align with the planned envelope bounds in the CDESK-54 design: 1 MiB per envelope,
4096 files, 512 bytes per path.

Common accepted encoding: UTF-8 without a byte-order mark. JSON is RFC 8259 JSON. Hex
digests are lowercase SHA-256 unless a row says otherwise. No artifact contains
credentials, bearer tokens, client secrets or personal data; publisher authentication,
if required, travels through the separately authorized channel named in **SC-25**.

## A. Contract identity and change control

| ID | Artifact | Accepted format | Desktop maximum | Signature / authority field | Received | Reviewed | Fixture added |
| --- | --- | --- | --- | --- | --- | --- | --- |
| SC-01 | Immutable source link and contract version, including the exact commit or release identity | Immutable URL or repository path plus full 40-hex commit SHA in a text record | 16 KiB | None. Identity is the immutable reference itself; a moving branch is refused | No | No | No |
| SC-02 | Changelog and version-compatibility policy, including what counts as a breaking contract change and how clients pin a version | Markdown or plain text at the immutable source | 256 KiB | None. May be signed by the repository tag, but the client does not consume the tag signature | No | No | No |
| SC-03 | Schema and protocol profile: document schema version, protocol version, content types, required and optional fields, and the unknown-field policy | JSON Schema or an equivalent normative schema document plus prose | 256 KiB | None. Version fields are inside signed bodies; the schema document itself is not a trust input | No | No | No |
| SC-04 | Canonicalisation rules: exact byte form signed, number and whitespace rules, field ordering, encoding and Unicode normalisation | Normative prose plus at least one canonical-bytes test vector | 64 KiB | Hash of the produced canonical bytes; the signature input is exactly these bytes | No | No | No |
| SC-05 | Normative client error and refusal taxonomy: stable names, meanings and the expected recovery action for each | JSON or Markdown table of stable identifiers | 64 KiB | None. Refusal names are client-facing contract terms, not signed content | No | No | No |
| SC-06 | Named sync-owner review contact and an escalation path for contract defects | Text record with a role name and authorized contact channel; no personal secrets | 4 KiB | None | No | No | No |

## B. Signed releases and content identity

| ID | Artifact | Accepted format | Desktop maximum | Signature / authority field | Received | Reviewed | Fixture added |
| --- | --- | --- | --- | --- | --- | --- | --- |
| SC-07 | Signed release A as a complete envelope, including publisher, key ID, channel, scope, validity window, monotonic sequence, release ID and file list | UTF-8 JSON envelope plus the signature supplied as an opaque field or detached file | 1 MiB envelope; signature 16 KiB | `publisher` + `key_id` + opaque `signature`; algorithm is named by **SC-16** and is not inferred from a file extension | No | No | No |
| SC-08 | Signed release B as a complete envelope, same shape as release A, exercising changed and shared files | Same as **SC-07** | 1 MiB envelope; signature 16 KiB | Same as **SC-07** | No | No | No |
| SC-09 | Exact file manifest for each release: safe relative path, exact size, SHA-256 identity, executable intent and shared/release-private classification | JSON array inside the signed envelope | 4096 files; path 512 bytes; manifest 1 MiB | Covered transitively by the envelope signature; per-file SHA-256 is content identity, not a second signature | No | No | No |
| SC-10 | Explicit shared-versus-changed file sets between A and B, with expected reuse counts | JSON or Markdown table keyed by path and digest | 512 KiB | None beyond **SC-07**/**SC-08**; the sets are derived from, and must match, the signed manifests | No | No | No |
| SC-11 | Audience, platform and scope variants: which audiences, OS/architectures, channels and optional feature scopes each release targets | JSON object or table with stable scope identifiers | 256 KiB; 32 variants | Each variant independently signed; `scope`, `audience` and `channel` are fields inside the signed body | No | No | No |
| SC-12 | Compatibility schema: supported game versions, loader family and version range, Java/runtime range and required client capability | JSON object with inclusive/exclusive range expressions | 64 KiB | Inside the signed envelope; the client evaluates it locally against installed state | No | No | No |
| SC-13 | Grant or entitlement-to-content mapping, if the contract authorizes content separately from release signatures | JSON object keyed by scope and release identifier | 256 KiB | Signed by an anchor; a grant never grants Minecraft play authority | No | No | No |
| SC-14 | Conflict expectations: which seeded versus player-owned changes are compatible, conflicting or unsupported, and the expected report rows | JSON or Markdown table keyed by path class and conflict kind | 256 KiB | Inside or referenced by the signed release; expected rows are contract data, not client policy | No | No | No |
| SC-15 | Retention, withdrawal and rollback rules for applied releases, including what may never be deleted | Normative prose plus a state table | 256 KiB | None. This is policy the client implements; withdrawal records that trigger it are signed under **SC-23** | No | No | No |

## C. Trust bootstrap and keys

| ID | Artifact | Accepted format | Desktop maximum | Signature / authority field | Received | Reviewed | Fixture added |
| --- | --- | --- | --- | --- | --- | --- | --- |
| SC-16 | Signature algorithm and verification profile: algorithm name, parameters, key encoding, signature encoding and any pre-hash | Normative text plus worked test vectors | 64 KiB | The named algorithm and its exact parameters; the client refuses an unnamed or mismatched algorithm | No | No | No |
| SC-17 | Production trust anchors and key IDs, including which publisher and scope each anchor authorizes | JSON array or a signed anchor bundle | 64 KiB; 16 anchors | Anchor key ID and fingerprint, delivered out of band. An anchor is not trusted because a feed asserts it | No | No | No |
| SC-18 | Trust bootstrap and first-use procedure: how a fresh install obtains the initial anchors and how it detects a substituted bootstrap | Normative prose plus expected first-use states | 64 KiB | Bootstrap identity must chain to an anchor or to an approved out-of-band input | No | No | No |
| SC-19 | Key-rotation procedure: rotation record shape, signing authority, overlap window and old-key retirement | JSON example plus normative prose | 64 KiB; 16 rotation records | Rotation record signed by the outgoing anchor, or a contract-defined threshold; a self-asserted rotation is refused | No | No | No |
| SC-20 | Test-only trust material: synthetic anchors, keys and signatures for local fixtures, clearly marked non-production | JSON plus fixture signature files | 64 KiB | Synthetic key IDs prefixed as test-only; never accepted by a production build | No | No | No |

## D. Freshness, rollback and revocation

| ID | Artifact | Accepted format | Desktop maximum | Signature / authority field | Received | Reviewed | Fixture added |
| --- | --- | --- | --- | --- | --- | --- | --- |
| SC-21 | Validity window and clock-skew rules: `not_before`, `expires`, accepted skew and behaviour when the clock is unknown or moved | JSON fields plus normative prose | 32 KiB | Values live in the signed envelope; the client applies the local skew policy | No | No | No |
| SC-22 | Anti-rollback and sequence rules: monotonic sequence scope, persistence expectations and what a replay of an older release must do | Normative prose plus expected states | 32 KiB | `sequence` inside the signed envelope; the client persists the highest accepted value per publisher/scope | No | No | No |
| SC-23 | Revocation and withdrawal feed semantics: record shape, effective time, reason codes, refresh cadence and offline behaviour | JSON feed plus normative prose | 4 MiB; 65 536 records | Feed signed by an anchor; each record carries `release_id`, `key_id`, `reason`, `issued_at` and the affected scope | No | No | No |
| SC-24 | Stale, offline and unreachable-feed behaviour, including whether cached verification may be reused and for how long | Normative state table | 32 KiB | None. The client's default is fail-closed for new activations and keep-installed for existing content | No | No | No |

## E. Reference registry and transport

| ID | Artifact | Accepted format | Desktop maximum | Signature / authority field | Received | Reviewed | Fixture added |
| --- | --- | --- | --- | --- | --- | --- | --- |
| SC-25 | Exact independent fixture registry version or immutable reference, plus a reproducible hosting command | Text record with immutable image/tag digest and a script or command that starts the fixture locally | 64 KiB record; fixture service metadata 1 MiB | If publisher authentication is required, the authorized read-only channel is named here. No credential is committed | No | No | No |
| SC-26 | Endpoint and response semantics: fixed origin, allowed paths, methods, status codes, redirect policy, content types and error bodies | Normative table plus example responses | 64 KiB | Transport metadata is unsigned; response bytes must exactly match the signed manifest or they are refused | No | No | No |
| SC-27 | Caching and `Retry-After` rules, including cache keys, validators, offline reuse and maximum wait the client honours | Normative prose plus expected headers | 32 KiB | None | No | No | No |
| SC-28 | Maintainer publish instruction for the reference registry, sufficient to publish two immutable releases without Desktop code changes | Step list plus the tool or command identity | 128 KiB | Publisher identity is proven by the release signature; the publish command carries no reusable secret in the repository | No | No | No |
| SC-29 | Matching online-mode server inputs for C2: server pack ID, version binding, server software/build and connection expectations | Text record; server properties with secrets removed | 64 KiB | None in this record. Server admission is a separate authority from registry verification | No | No | No |

## F. Expected outcomes and acceptance

| ID | Artifact | Accepted format | Desktop maximum | Signature / authority field | Received | Reviewed | Fixture added |
| --- | --- | --- | --- | --- | --- | --- | --- |
| SC-30 | Expected verification, install, update, denial and recovery results for both consumers, including the observable state at each step | Markdown table keyed by scenario and expected state | 256 KiB | None. These are acceptance expectations; the client's typed states must map to them explicitly | No | No | No |
| SC-31 | Negative variants: tampered signature, bad hash, expired, not-yet-valid, stale sequence, revoked, withdrawn, wrong scope, wrong publisher, incompatible schema, duplicate path and unsafe path | One synthetic fixture per variant plus expected refusal | 1 MiB per envelope; 16 variants | Variants are signed with test-only material from **SC-20** except where the case is intentionally unsigned | No | No | No |
| SC-32 | Interruption and recovery expectations: interrupt before staging, during staging, before activation and during activation; rollback or server-admission refusal | State table plus expected persisted state | 128 KiB | None | No | No | No |
| SC-33 | Personal-override and outdated-save handling: compatible overrides preserved, incompatible changes reported before mutation, blocked rollback behaviour | State table keyed by conflict kind | 128 KiB | None. Conflict decisions remain local; the contract supplies expectations only | No | No | No |
| SC-34 | Fixture hashes, reproduction instructions and a named review owner for the fixture set | Text record with SHA-256 values and exact commands | 128 KiB | Fixture hashes identify reviewed input; they do not confer trust on a production build | No | No | No |

## Gate completion

CDESK-53's external gate is complete when every applicable row in **SC-01** through
**SC-34** is reviewed with a labelled fixture. A row the contract explicitly marks
not-applicable for this contract version is recorded as such by the sync owner. Any
other deferral keeps the gate open; the Desktop-side checklist being filled in is not a
substitute for the signed artifacts.

The Desktop side may merge this checklist and
[ADR 0005](adr/0005-sync-trust-boundary.md) before any row is received; doing so does not
claim registry support, signed releases, verification or native subscription.

The following remain out of scope for this checklist because they depend on other gates:

- Microsoft account registration and Minecraft entitlement, which stay in the account
  service ([play authorization](play-authorization.md)).
- Protected native execution, which stays with the local runner (CDESK-27).
- A real authorized server join, which needs CDESK-26 and CDESK-27.
- Publishing scope and any Panel-assisted subscription decision (CDESK-58).

## Related documents

- [ADR 0005: sync trust boundary](adr/0005-sync-trust-boundary.md)
- [Launcher discovery and C1/C2 contract request](discovery/README.md#c1c2-managed-contract)
- [Desktop boundaries](adr/0001-desktop-boundaries.md)
- [Local fixture storage](storage.md)
- [A/B update qualification matrix](ab-update-qualification-matrix.md)
- [Release promotion gates](release-gates.md)
