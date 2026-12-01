# Authenticated multiplayer join

Carbon Desktop does not yet qualify an ordinary authenticated multiplayer join. A saved server binding, a copied address, a launcher process start, or a JVM process observed under WSL does not complete CDESK-26. This document defines the readiness and evidence contract for that future join path.

## Current state

- A server-bound instance stores one optional normalized Minecraft Java destination. Parsing and storage perform no DNS lookup, no server probe, and no account check ([server-bound-instances.md](server-bound-instances.md), [crates/profiles/src/server.rs](../crates/profiles/src/server.rs)).
- The local readiness model is narrow: `NoServer`, `UnqualifiedPack`, and `ProtectedLaunchUnavailable` describe only the local binding and pack state. They do not authorize an online-mode join ([crates/profiles/src/server.rs](../crates/profiles/src/server.rs)).
- `LaunchMode::OnlineMultiplayer` exists in the vanilla launch model, but the planner is not invoked with it and no join evidence is recorded. The Multiplayer panel keeps **Join server** unavailable and preserves **Copy server address** as the manual fallback ([server-bound-instances.md](server-bound-instances.md)).

## Join phases

Qualification evidence must distinguish three phases for each attempt. The phases are ordered and must not be inferred from one another.

| Phase | Meaning | Not sufficient |
| --- | --- | --- |
| `ProcessStarted` | The protected launcher started the intended client process for the bound instance and account revision. | A JVM process, WSL process, or launcher UI state alone. |
| `ConnectionAttempted` | The client made an explicit connection attempt to the normalized bound destination through the approved network boundary. | Process start, DNS resolution by itself, or a copied address. |
| `JoinConfirmed` | Independent evidence confirms the authenticated player reached the target server or world. | Process start, connection attempt, log text alone, or a local UI assumption. |

A failed attempt records a typed failure after the last observed phase. Unknown phase order, unreadable evidence, duplicate phase updates, or missing confirmation must fail closed. Evidence must never fabricate `JoinConfirmed`.

## Evidence record

A join-evidence record is app-owned and redacted. It should identify the attempt without storing credentials, bearer tokens, reusable session material, or raw private server secrets.

Minimum fields:

- Instance identifier and normalized server address.
- Installed/activation digest and account revision used for admission.
- Ordered phase timestamps from a trusted source available to the app.
- Final outcome: confirmed, failed with typed kind, or incomplete/blocked before start.
- Redacted failure detail sufficient for diagnosis, such as unreachable, refused, DNS/validation failure, mismatched pack, entitlement or permission block, runner unavailable, or user-cancelled.

Evidence storage must preserve concurrent writes safely, report corrupt or oversized records, and keep unrelated instance data intact.

## Admission and readiness gates

Before recording `ProcessStarted`, the runner must re-read and validate the current state under the relevant locks:

- The bound host and port still match the normalized saved address.
- The active account is selected, verified, entitled for Java online play, and permitted for multiplayer.
- The installed local pack matches the qualified server-bound client configuration; an unqualified or mismatched pack blocks the attempt.
- The protected native runner, supervision, and adapter path required for ordinary launch are available.
- The network boundary is the provider-scoped online boundary required for the attempt. An offline-denied or unverified boundary must not be reused.

Readiness surfaces must be typed and specific. A generic unavailable state is not enough when the blocker is known: registration required (CDESK-14), native sign-in or credential storage unavailable (CDESK-15), account selection/entitlement/multiplayer permission, unqualified pack, protected runner unavailable, or protected launch unavailable.

## External qualification gates

CDESK-26 remains open until real evidence is captured. The minimum qualification is:

- **Approved app registration and native sign-in**: CDESK-14 approved Microsoft application registration and CDESK-15 native sign-in and credential storage.
- **Protected launch path**: production protected launch, native runner/supervision/adapter dependencies, and CDESK-27 account reference and entitlement checks required by the approved join path.
- **Authorized server**: a real authorized online-mode server with a matching pinned local client pack. The base case uses a local pack and no Carbon registry.
- **Native hosts**: separate native Windows and native Linux runs. WSL or JVM process start alone does not qualify.
- **Evidence quality**: record client and loader versions, game start, connection attempt, and observed in-game/server confirmation separately. Include disconnect, relaunch/rejoin, and unavailable-destination recovery.
- **Failure coverage**: exercise a stopped or unreachable server, invalid DNS or refused connection, incompatible/mismatched mod set, and an unqualified Quick Play combination with manual fallback where applicable. Preserve instance data throughout.

## Non-goals

This contract does not authorize Quick Play or direct-connect qualification by itself, LAN/invitations/Realms/service-specific routes, server pack synchronization, automatic reconnect, credential persistence in evidence, or any change to the CDESK-80 server-binding contract.
