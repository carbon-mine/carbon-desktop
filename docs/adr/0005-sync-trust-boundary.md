# 0005 - Keep registry verification separate from play authority

Accepted for the pre-contract slice, 7 December 2026. The sync workstream has not
delivered a signed release, trust anchor, revocation feed or reference registry, so this
decision fixes the Desktop-side authority boundary before any of those artifacts arrive.
It does not accept a sync contract and does not claim registry support. The artifacts
still to be supplied are listed in the
[sync contract intake checklist](../sync-contract-intake.md).

## Context

Carbon Desktop can author and update local fixtures, but no registry, signature,
subscription or revocation code exists in `crates/`. The current store fixture models two
local generations and carries no publisher trust ([local fixture storage](../storage.md)).
The account service is the only source of a play decision
([play authorization](../play-authorization.md)), and the protected runner and its local
policy are still gated by CDESK-27. The discovery brief records the open C1/C2 request in
[the launcher handoff](../discovery/README.md#c1c2-managed-contract).

A future sync contract will describe signed managed releases, publisher keys, validity
windows, revocation and a reference feed. Every one of those inputs is untrusted until
parsed, bounded and verified. Selection of signed content must not become a path to
execute code, rewrite personal data, spend a credential or impersonate a Minecraft
account.

## Decision

### 1. Signed metadata authorizes managed release content only

A verified release may authorize the identity, scope and file set of content that Carbon
Desktop is allowed to stage and apply to a managed instance. It may not authorize:

- starting a process, choosing a Java binary or supplying runner arguments;
- granting, refreshing or extending a Minecraft session or entitlement;
- writing outside the managed instance root, or rewriting saves, settings, backups or
  unrelated instances;
- fetching an arbitrary URL, following a redirect to a new origin or installing a
  publisher-supplied executable outside the local runner policy;
- changing the account service's decision, the selected profile or the player's opt-in.

The `executable` flag in a manifest is a declaration that the local runner policy may
consider. It is not permission to run anything.

### 2. Registry identity and game identity stay separate

A publisher key, key ID, grant, subscription or registry account identifies content
authority only. It is never a Minecraft identity, a Microsoft account or evidence of
entitlement. A release can be correctly signed by an authorized publisher and still be
unplayable because the account service denies play, the runner is unavailable or the
installed game does not match. The reverse also holds: an entitled account does not make
an unsigned or revoked release trustworthy.

No registry field may populate an account identifier, token, UUID or play decision. The
account service remains the sole play authority, and registry verification never
upgrades a play blocker.

### 3. Runner policy stays local

The protected runner remains the only component that decides whether and how a game or
helper starts. Signed metadata cannot set sandbox flags, environment variables, working
directories, child processes, network policy or absolute paths. Paths are relative,
validated and resolved under the managed instance root. Executable intent is rechecked
against local policy at launch, after verification.

### 4. Feeds are opt-in and absence is normal

No feed is subscribed by default. A player opts in to a publisher or channel, and can
clear fetched metadata without deleting installed or staged content. Clearing a cache
must succeed offline. A missing, unreachable or stale feed leaves existing verified
content playable and blocks only a new activation; it never deletes personal data.

### 5. Manifests contain no secrets

Signed metadata is public input. It contains no credentials, bearer tokens, refresh
tokens, client secrets, signed URLs or personal data. Publisher authentication, if the
contract requires it, travels through the authorized channel named in the intake
checklist and is never embedded in a manifest, fixture or repository file. Support
bundles and logs may show the public publisher identity and key ID, never a token.

### 6. Failure is closed and typed

Every path fails closed with a typed refusal and leaves the previously active generation
intact:

- oversized envelopes, excessive file counts or overlong paths are refused, not truncated;
- unknown, duplicate, missing or conflicting fields are refused;
- absolute paths, `..`, symlinks, reparse points and case collisions are refused;
- an unknown publisher, wrong scope, wrong audience, expired or not-yet-valid window,
  stale sequence, replayed older release, revoked key, unproven rotation, withdrawn
  release or incompatible schema is refused;
- interruption before or during staging or activation converges on reopen; retry
  verifies again before activating, and a failed attempt leaves the previous generation
  playable.

### 7. Verification is a pipeline, not a boolean

The planned order is: bounded parse, trust-anchor lookup by publisher and scope,
signature verification behind an injected `Verifier`, validity window with skew,
anti-rollback against the persisted highest sequence, compatibility against installed
game and loader, revocation and withdrawal check, then a typed verified release. A
"verified" result means only that those checks passed. It does not mean entitled,
playable, joinable, current or safe to delete.

### 8. Real cryptography and anchors wait for the contract

Pre-gate work uses a deterministic test verifier and synthetic envelopes. The real
algorithm, key encoding, anchors and revocation feed arrive only from the reviewed
contract. Adding the production verifier, anchors or feed adapter is a separate,
reviewed dependency slice. No anchor or production key is committed before then, and
synthetic material is labelled test-only.

## Consequences

What can proceed without the contract: the intake checklist, the envelope model with
bounded parsing, the verifier trait and deterministic test verifier, the receipt and
state store, conflict and policy models over synthetic fixtures, the read-only panel and
its typed refusal copy.

What stays blocked: real signature verification, production anchors, revocation parsing,
a live fetch or native subscription, protected A/B execution and any server-join claim. A
verified local fixture is not a registry release and must stay labelled as local.

The client may refuse a contract artifact that would violate this boundary, even if the
artifact is otherwise well formed. Any proposed exception needs a new decision record
rather than an ADR amendment in passing.

## Verification

Before this ADR is treated as implemented, the following evidence is required. None is
claimed today.

| Claim | Evidence still needed |
| --- | --- |
| A verified release never changes play state | Test that a verified fixture cannot satisfy the account admission check, and that the release path has no account or runner authority. |
| Unknown, duplicate and unsafe fields fail closed | Parser tests for each refusal with the active generation unchanged. |
| Expiry, skew, rollback and revocation are refused | Test verifier and synthetic feed tests covering each case in the intake checklist. |
| Interruption preserves the previous generation | Store-level stage and activation interruption tests, followed by protected native runs when CDESK-27 exists. |
| No secret reaches metadata, logs or support bundles | Canary-string test across feed parsing, refusals and diagnostics export. |
| Registry identity is not treated as game identity | Panel and account tests proving a verified release cannot create, switch or authorize a Minecraft account. |

## Related documents

- [Sync contract intake checklist](../sync-contract-intake.md)
- [Desktop boundaries](0001-desktop-boundaries.md)
- [Launcher discovery and C1/C2 request](../discovery/README.md#c1c2-managed-contract)
- [Play authorization](../play-authorization.md)
- [Local fixture storage](../storage.md)
- [A/B update qualification matrix](../ab-update-qualification-matrix.md)
- [Release promotion gates](../release-gates.md)
