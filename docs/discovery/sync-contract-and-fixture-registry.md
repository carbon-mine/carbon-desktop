# Sync contract and fixture-registry requirements (CDESK-53)

Status: discovery requirement. Reviewed 2 December 2026. Owner lane: CDESK-53
(C1/C2 sync workstream), with dependent qualification in CDESK-55 and CDESK-81.

## Purpose

This note collects the acceptance criteria and required fields for the
authoritative versioned Desktop client sync contract and the independent test
fixture registry that the sync workstream owner must hand off. It is a
documentation-only artifact. It does not implement verification, install,
registry or sync code, and it does not claim receipt or verification of any
external artifact.

## Scope and non-goals

**In scope.** Defining, in normative terms, what the sync owner must deliver
before any consumer story (CDESK-55 managed A/B updates, CDESK-81 authenticated
server joins) can leave its blocked state: contract version and source identity,
schema and protocol profile, canonicalisation rules, trust bootstrap and
rotation, signature verification, freshness/expiry, revocation, rollback and
downgrade protection, normative client error cases, publisher/registry/auth
scopes, signed A/B fixtures with negative cases, and an independent fixture
registry with reproducible hosting.

**Non-goals.** Implementing verification, install, update, registry or sync
code; promoting a labelled local manifest to a published protocol identity;
storing or logging credentials; any status, assignee, link or parent change on
CDESK-53; any Cargo, rustc or test run. A local manifest experiment supplies no
published protocol identity and remains limited to the shared install/cache/
journal path.

## Explicit boundary

Obtaining the sync owner's signed contract fixtures remains externally gated.
The sync workstream owns the versioned release and trust contract (see
`docs/adr/0001-desktop-boundaries.md`). Until that handoff arrives, Carbon
Desktop keeps registry identity and game identity separate, keeps runner policy
local, and uses labelled controlled local manifests to exercise the shared
install/cache/journal path only.

App-owned local fixtures exercise storage without provider credentials,
registry, or game files. They are deterministic, inert and synthetic; they carry
no publisher or registry trust and no entitlement. They must never be presented
as a published protocol identity, and they must not be used to claim live
registry, entitlement or authenticated-join coverage.

## Versioned sync contract acceptance criteria

The sync owner must deliver an immutable source link and a versioned contract
document. Acceptance requires all of the following to be recorded with
provenance (immutable source link, contract version, schema/profile identifier,
fixture hashes, named reviewer):

1. **Contract version and source identity.** A monotonic contract version, an
   immutable source link or content address, a schema identifier and a protocol
   profile identifier. Consumers must reject an unknown or unsupported contract
   version with a normative error rather than guessing.
2. **Canonicalisation.** A single, unambiguous canonical encoding for every
   signed object (contract metadata, release manifest, trust metadata, registry
   responses). Rules must specify byte-level encoding, field ordering, numeric
   and string normalisation, timestamp representation, digest algorithm and
   length, and handling of unknown or extra fields (reject vs. ignore). Two
   independent implementations must be able to reproduce the identical bytes
   from the same logical input.
3. **Trust bootstrap and rotation.** How a fresh client obtains its initial trust
   anchors; how anchors rotate; overlap/transition windows; how a client
   distinguishes an authorised rotation from an attack; and what state must be
   persisted across restarts. Rotation must not silently downgrade trust.
4. **Signature verification.** Algorithm, key types, signature encoding, which
   fields are covered, detached vs. embedded signatures, and the exact
   verification procedure including canonicalisation before verification. Must
   define failure behaviour for bad signature, bad hash, wrong key, wrong scope
   and unsupported algorithm.
5. **Freshness and expiry.** Expiry timestamps, clock-skew tolerance, maximum
   age, and how a client treats stale metadata. Must distinguish "expired but
   previously valid" from "never valid" and define whether stale data may be
   used in a degraded/offline mode (default: no).
6. **Revocation.** Revocation lists or equivalent, their freshness requirements,
   how revocation is checked relative to signature verification, and behaviour
   when revocation data is unavailable (fail closed).
7. **Rollback and downgrade protection.** Monotonic version/sequence rules;
   prevention of installing or activating an older release over a newer one;
   explicit safe rollback path (if any) and its preconditions; handling of
   interrupted rollback; and how personal overrides and outdated saves are
   treated. A newer-world downgrade must be refused unless an approved safe
   copy/restore is chosen.
8. **Normative client error cases.** A closed set of error codes/names with
   precise trigger conditions and required client behaviour for at least:
   expired metadata, bad hash, bad signature, stale metadata, revoked metadata,
   wrong scope/audience, unsupported schema/version, key rotation, incompatible
   schema, denied isolation, override conflict, and withdrawal.
9. **Scopes.** Publisher, registry and auth scopes; separation of registry
   identity from game identity; which operations require which scope; and how a
   client proves scope without conflating it with entitlement.

## Signed fixture requirements (A and B)

The sync owner must deliver signed A and B plus audience/platform variants, with
exact manifests, SHA-256 identity and known changed and shared file sets. Each
fixture pack must include:

- **Release identity.** Contract version, release version/sequence, audience and
  platform variants, and immutable source reference.
- **Manifest.** Exact file list with path, size, SHA-256 digest, and role
  (shared, changed, added, removed). Manifest itself must be covered by the
  signature via the canonical encoding above.
- **Trust material (test-only).** Test trust anchors and any rotation material,
  clearly labelled as test-only and never usable in production.
- **Negative cases.** Expired, bad hash, bad signature, stale, revoked,
  wrong-scope/unsupported, key rotation and intentional withdrawal variants,
  each with the expected refusal result and the triggering field.
- **Expected consumer results.** For both consumers: verification, install,
  update, denial and recovery results covering interruption before and during
  activation, rollback, server admission refusal, optional variants, compatible
  personal overrides and outdated-save handling. Include reproduction
  instructions, fixture hashes and a named review owner.
- **Grants and conflict expectations.** What managed scope a release may touch;
  how compatible overrides are preserved; how conflicts are surfaced before
  mutation.

## Independent fixture-registry requirements

The sync owner must deliver an exact independent fixture registry version or
immutable reference plus:

- **Version or immutable reference.** Pinned registry version, commit or content
  address; no floating "latest".
- **Reproducible hosting command.** A single command or documented procedure
  that brings up the registry locally, with expected startup output and port/
  endpoint.
- **Endpoint and response semantics.** Read-only use by default; request/response
  shapes; pagination; caching and freshness headers; error responses; and
  whether credentials are required (if so, delivered through an authorised
  channel only, never in logs or fixtures).
- **Maintainer-side publish instruction.** How signed releases are published to
  the registry, and the matching online-mode server inputs required for C2.
- **Read-only guarantees.** The registry must not require write access for
  consumer verification tests; mutation endpoints (if any) must be separately
  scoped and documented.

## Acceptance matrix

Nothing is executed in this pass; all external inputs are pending.

| Check | Required evidence | Status |
| --- | --- | --- |
| Contract version, immutable source link, errors and scopes recorded | Owner handoff | Pending (Not Run) |
| Signed A/B, variants and negative cases with SHA-256 identity | Fixture pack | Pending (Not Run) |
| Independent registry, hosting command, read-only semantics | Registry handoff | Pending (Not Run) |
| Both-consumer expected results, reproduction and named reviewer | Handoff record | Pending (Not Run) |
| Local fixtures labelled with no published protocol identity | Local manifest review | Pending (Not Run) |
| Canonicalisation reproducibility by two implementations | Owner handoff | Pending (Not Run) |
| Trust bootstrap/rotation and revocation behaviour | Owner handoff | Pending (Not Run) |
| Rollback/downgrade protection and outdated-save handling | Owner handoff | Pending (Not Run) |

## App-owned local fixtures (storage exercise only)

Until the handoff arrives, use labelled controlled local manifests to exercise
the shared install/cache/journal path. Requirements for these local fixtures:

- **Labelling.** Every local manifest must be clearly labelled as a local
  experiment with no published protocol identity. It must not be treated as a
  signed release, trust anchor or registry response.
- **Scope.** Limited to the shared install/cache/journal path: staging,
  activation, interruption, recovery, reuse and rollback of locally generated
  payloads. No verification of publisher identity.
- **No credentials.** No provider credentials, tokens or secrets in fixtures,
  logs or evidence. Secrets, if ever needed, enter only through an authorised
  channel and are never recorded.
- **No registry.** No network registry is required; a counting loopback or
  equivalent deterministic harness is acceptable for storage-only runs.
- **No game files.** Fixtures are opaque synthetic payloads; they stay out of
  any executable game path and never include Minecraft binaries, assets or
  saves.
- **Determinism.** Use the documented reproducible payload recipe (ten distinct
  10 MiB payloads per content label, SHA-256 blocks of ASCII
  `carbon-store/v1/<label>/<decimal-counter>` truncated to length) so
  independent runs produce identical digests.
- **Evidence discipline.** Record fixture revision, build commit and dirty
  state, commands, expected and observed outcomes, OS/build, filesystem method
  and whether the run was controlled or live. Keep credentials and player data
  outside evidence.

## Dependent consumers

CDESK-55 (managed A/B update qualification matrix) and CDESK-81 (authenticated
server joins) remain blocked by this issue. They may be refreshed with received
evidence only after slices 2-5 of the handoff land. Until then, their
qualification matrices remain pending and must not claim receipt or verification.

## Evidence discipline

Record what was actually run and inspected, and what remains unverified. Do not
claim receipt or verification of an external artifact before it is observed.
Where a provider or contract is absent, the corresponding operation stays
blocked. WSL file checks are filesystem evidence only and do not substitute for
native gameplay or authenticated-join evidence.
