# Profile customization and optional account services deferral

**Status:** Decision frame only. No owner adoption decision recorded. No provider service is approved, implemented or available.

This document records the current state and decision conditions for optional account customization services (skins, capes, and any other appearance or account service) in Carbon Desktop. It is a boundary and decision record, not an implementation plan. No owner has adopted a provider service.

## Scope

- Record, per optional account service, the provider contract it would need, the permissions or scope it would require, current Carbon support (none), and the exact condition for revisiting it.
- Keep every such service out of the product until an owner decision adopts it.
- Preserve the existing read-only profile surface: name and UUID only.

## Non-goals

- No skin, cape or texture fetch, upload, edit, purchase, render or proxy.
- No new OAuth scope, no provider request of any kind, and no entitlement observation.
- No change to My Profile (CDESK-89): name, UUID and bust only.
- No change to the appearance-pack design seed (CDESK-94), which is a local design seed and not a provider permission.
- No change to the account profile model, profile library, account vault or renderer IPC surface.
- No Friends, presence or Xbox social surface: CDESK-88 remains deferred and its gates still apply to any service exposing another player.

## Current boundaries

Verified against `origin/main` `0035f7238df623acc0cdc090b7d04f2ffe2e916e` (branch HEAD `af3d54cfd45b94801618c9973a84e0d31fd23fe1` is an ancestor; no rebase or reset was performed):

- `crates/account/src/device.rs` - `MinecraftProfile` carries only `id` and `name`. There is no appearance field.
- `crates/profiles/src/lib.rs` - `Profile` is `deny_unknown_fields` and stores no appearance data.
- `docs/account.md` - the only scopes in use are `XboxLive.signin offline_access`; the core exposes no game bearer and issues no offline play grants; only the public client id is stored as public configuration.
- `crates/account/src/play.rs` - `NetworkBoundary` is the existing typed, fail-closed capability-state pattern.
- `docs/discovery/social-integration-deferral.md` - the CDESK-88 deferral record; its seven gates apply here.
- A repo-wide search of `crates/` and `docs/` on `origin/main` finds no `skin`, `cape` or `texture` identifier in any account, profile, launcher or UI module except unrelated words such as `landscape` and `escape`.

## Service inventory

| Service | Attaches to | Provider contract / endpoint | Permission or scope needed | Current Carbon support | Decision status | Revisit condition |
|---|---|---|---|---|---|---|
| Player skin (read) | Minecraft profile UUID | Unknown: not defined by this record; must be an approved Minecraft/Java profile service contract | Unknown: depends on approved application registration and any additional scope | None | Not adopted | Owner adoption decision recorded |
| Player skin (write/upload) | Minecraft profile UUID | Unknown | Unknown, including write consent and size/timeout limits | None | Not adopted | Owner adoption decision plus security review |
| Cape (read) | Minecraft profile UUID | Unknown | Unknown | None | Not adopted | Owner adoption decision recorded |
| Cape (write/equip) | Minecraft profile UUID | Unknown | Unknown, including write consent | None | Not adopted | Owner adoption decision plus security review |
| Other customization service | To be defined by the owner | Unknown | Unknown | None | Not adopted | New story with exact permission added to `docs/account.md` |

No endpoint, scope, or contract above is defined by this record. Each must be verified against the approved provider documentation at adoption time.

## Permission matrix

For each service above, all of the following remain open and unsatisfied:

1. Approved Microsoft application registration (CDESK-14, external input).
2. Minecraft Game Service Access approval for that registration.
3. Any additional OAuth scope beyond `XboxLive.signin offline_access`, with least-privilege justification.
4. Third-party provider terms and data-handling review.
5. Separate user consent surface; sign-in never implies consent for a customization service.
6. Data retention, deletion and export behavior.
7. Independent per-service live qualification (CDESK-15 native sign-in and credential storage).
8. Security review: threat model, logging/telemetry redaction, size and timeout bounds, rollback plan.
9. Accessibility and UX review preserving My Profile independence.

## Owner decision

- Adoption decision: **not adopted** (unset; no owner has adopted any provider service).
- Owner: (blank)
- Date: (blank)
- Revisit conditions: (blank; to be filled by the owner)
- Adopted service, if any: (none)
- Adopted scope, if any: (none)

A blank decision field is never an approval. Until the owner fills this section, this document remains a decision frame recording current state and revisit conditions, not an implementation.

## Relationship map

- CDESK-88 - social deferral and its seven gates; applies to any service exposing another player.
- CDESK-89 - My Profile shows name, UUID and bust only; unchanged by this record.
- CDESK-94 - local appearance-pack spec; unrelated to provider skins.
- CDESK-14 - approved Microsoft application registration (external input).
- CDESK-15 - native sign-in and credential storage.
- PR #21 (`codex/java-profile-study`) - GPUI surface study with an account-skin bust view; prior art only, not an adoption decision; its `profile-study/` files are out of scope.

## Verification

- Documentation-only change: no Cargo behavior, no UI, no account lifecycle change.
- Anchors re-checked against `origin/main` `0035f7238df623acc0cdc090b7d04f2ffe2e916e`.
- Repo-wide `skin`, `cape` and `texture` search still returns no account, profile or launcher match, so the record stays truthful.
- No native gameplay, provider call or entitlement claim is made by this document.
- `git diff --check` on the new file only.

## Gates not satisfied here

- Only the owner can record an adoption decision. Until then this deliverable is a decision frame.
- Any provider permission depends on CDESK-14 and CDESK-15. Neither is in scope.
- Independent exact-head cross-model review, CodeRabbit, six-target CI and the protected queue remain required before merge.
