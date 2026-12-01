# Friends and Xbox social integration deferral

**Status:** Deferred. Owner decision recorded in [CDESK-88](https://carbonpanel.atlassian.net/browse/CDESK-88) description and comment `13183` (2026-12-01).

This document records the explicit deferral of Friends and Xbox social integration for Carbon Desktop. It is a boundary and decision record, not an implementation plan.

## Scope

- Record and enforce the deferral decision for Friends and Xbox social integration.
- Keep Player Lookup and My Profile read-only and independent from any Friends, presence, or Xbox social graph feature.
- Define the approval, privacy, consent, and qualification gates required before any future social scope is considered.

## Non-goals

- No Friends UI, friend graph, presence, activity, or Xbox social surfaces.
- No Xbox social API calls, Microsoft Graph/Xbox social endpoint integration, or background social polling.
- No OAuth scope expansion for social data, no token reuse for social endpoints, and no social-data storage or caching.
- No social or presence data in logs, telemetry, diagnostics, or exports.
- No changes to account sign-in, entitlement verification, play authorization, or Jira workflow state as part of this record.

## Current boundaries

Verified against `origin/main` `16d802c0`:

- `crates/account/src/lib.rs` - the account crate exposes sign-in, verification, and play-blocker oriented fixtures/APIs; it does not expose friends, presence, or social graph APIs.
- `crates/account/src/client.rs` - stores only the per-install public Microsoft client ID configuration; it has no extra social scopes or social-data storage.
- `docs/account.md` - documents Microsoft consumer account verification, desktop account service boundaries, and separation from play authorization, dev simulation, and the native dialog scope.
- `docs/discovery/account-authentication-routes.md` - covers sign-in and entitlement routes/constraints; it does not approve or define a social integration route.
- CDESK-88 description and comment `13183` - owner deferred Friends and Xbox social integration; future scope requires separate approval, privacy and consent review, and live qualification of each service.

## Required gates before any future social scope

Any future Friends/Xbox social integration remains blocked until all required gates are satisfied and explicitly approved:

1. **Separate product approval** - owner/product decision to revisit the deferral, with scoped user stories, explicit non-goals, and rollout boundaries.
2. **Privacy and legal review** - data minimization, retention, deletion/export behavior, abuse/privacy risk assessment, and any applicable jurisdictional review.
3. **Consent UX** - clear, separate user consent before accessing or displaying social data; no implied consent from sign-in or play authorization; easy revocation and visibility into stored data.
4. **Least-privilege authorization** - separate scopes and token handling for social features; no token reuse beyond the approved purpose; credential isolation consistent with existing account boundaries.
5. **Per-service live qualification** - qualify each external service independently (Microsoft identity, Xbox, and any social endpoint) with approved registrations, entitled test accounts where required, failure handling, and rate-limit behavior.
6. **Security review** - threat model for social graph/presence data, logging/telemetry redaction, background fetch/polling limits, dependency risk, and rollback plan.
7. **Accessibility and UX review** - any future surface must meet desktop accessibility expectations and preserve Player Lookup/My Profile independence.

## Verification

- This change is documentation-only. It adds no Rust, Cargo, UI, workflow, or account behavior changes.
- The recorded deferral is consistent with the current code and documentation anchors listed above, which cover sign-in/entitlement boundaries only and contain no Friends/Xbox social implementation.
