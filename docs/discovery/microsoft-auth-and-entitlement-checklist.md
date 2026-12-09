<!-- SPDX-License-Identifier: MPL-2.0 -->

# Microsoft auth and entitlement qualification checklist (CDESK-14)

**Status:** Discovery checklist only. [CDESK-14](https://carbonpanel.atlassian.net/browse/CDESK-14) is `To Do` and labelled `external-input`; its description asks for Carbon's approved public client reference and Minecraft service access, then owner verification of the official browser flow with an entitled test profile. This document neither supplies those inputs nor changes that status. It is a checklist for the owner-qualified work.

Anchors were read against this checkout (`origin/main` `a0187f08f45a2173eb649ed628ec28f49d9e85ab`) on 2 December 2026. The live issue was read the same day, including comments `13005` (interim opt-in path) and `13428` (draft implementation plan and acceptance matrix). Code anchors are pointers for a future owner run, not a claim that this PR compiled or executed them.

## Scope and non-goals

Scope:

- Record what the owner must supply to qualify Carbon's own Microsoft consumer application registration and its Minecraft Game Service Access.
- Set out the exact Microsoft → Xbox → XSTS → Minecraft entitlement chain that an entitled test profile must exercise in the official browser flow.
- Set out the OS credential-store qualification checks for Windows Credential Manager, Linux Secret Service, and macOS Keychain.
- Keep locally reproducible synthetic coverage visibly separate from live, externally gated evidence.

Non-goals:

- No registration, provider approval, or entitlement is claimed or created here. No private application secret, token, device code, or personal account data is recorded.
- No live Microsoft/Xbox/Minecraft request, browser flow, OS-vault mutation, game launch, or release promotion is performed.
- No reuse of another application's registration or client ID, no unofficial mirror or scraping of provider responses, and no agent-supplied approval.
- The interim per-install public-client-ID opt-in (CDESK-15 / PR #59, issue comment `13005`) does **not** satisfy CDESK-14. It is operator attestation, not proof of Carbon's registration or Mojang approval.
- No Rust source, lockfile, or other document is changed; no Jira transition, assignment, or comment is made by this PR.

## Evidence vocabulary

Every check below uses one of two statuses. They are not interchangeable:

| Status | Meaning | What it can support |
| --- | --- | --- |
| **Dev-simulation / tempdir unit coverage** (existing, not re-run in this docs-only PR) | Deterministic in-process provider, scripted HTTP responses, fake clock, locally constructed requests, synthetic persona fixtures, or an ignored native smoke test against a temporary app root and a synthetic credential. The documented commands are in [Accounts and entitlements](../account.md) and [Developer account simulation](../dev-account-simulation.md). | UI state, worker lifecycle, typed error handling, namespace isolation, and regression protection. It proves no provider policy, approval, entitlement, real vault, or real browser behavior. |
| **Pending (Not Run) — externally owner-gated** | Requires Carbon's approved registration and Game Service Access, an entitled test profile, an interactive system-browser flow, and/or a real OS credential store on a real desktop session. Recorded only after the named owner runs it and supplies redacted evidence. | Live sign-in and OS-vault qualification claims, and the provider/account manual gate in [Release promotion gates](../release-gates.md). |

No Cargo command was run while authoring this document. "Existing" means the coverage is described in the repository docs and located in the cited tests; it is not fresh evidence from this PR.

## A. Carbon Microsoft application registration

The production path accepts a compile-time `CARBON_MICROSOFT_CLIENT_ID`; a valid compiled ID always wins. Without one, an operator may opt in per install to a public ID they attest they control and that Minecraft approved for the deployment. The confirmation is user-supplied: Carbon Desktop cannot verify ownership or approval, and a successful Microsoft OAuth step does not establish Minecraft service access. Only the public ID is stored, in `account-client.json` under the account root; it is application configuration, not a secret. [Accounts and entitlements](../account.md) (`docs/account.md:32-36`), `crates/account/src/desktop.rs:685-697` (`configured_client` / `resolve_client`), `crates/account/src/client.rs:10`.

| Check | Required evidence / input | Status | Owner |
| --- | --- | --- | --- |
| Carbon-owned public client reference supplied and recorded | Approval source, exact public client reference, audience (personal Microsoft accounts), public-client flows enabled, approved redirect/flow mechanism, exact scopes (`XboxLive.signin offline_access`), and the tested commit SHA. Redacted; no secret. | **Pending (Not Run) — externally owner-gated** | Registration/provider owner |
| Compiled-ID precedence path exercised with the approved ID | Build with the approved `CARBON_MICROSOFT_CLIENT_ID`, then confirm it overrides a stored opt-in ID and that restart behavior matches `docs/account.md:34`. | **Pending (Not Run) — externally owner-gated**; precedence logic has existing unit coverage (`desktop.rs:484-534`, `desktop_tests.rs`) | Desktop/core owner after input arrives |
| Operator opt-in path kept out of CDESK-14 evidence | Record that any per-install ID used for testing is explicitly labelled interim and is not Carbon's registration (comment `13005`). | Existing code path; **not CDESK-14 evidence** | Registration/provider owner |
| No credential material in the repository or CI | Public ID only; no client secret, token, device code, or personal data in evidence, fixtures, or CI inputs. [CI](../ci.md) (`docs/ci.md:36`) | **Dev-simulation / tempdir unit coverage** for redaction-by-construction (synthetic fixtures); live evidence still **Pending (Not Run)** | All owners |

## B. Minecraft Game Service Access

Mojang manually reviews and allowlists third-party integrations with the Java game-service APIs. A new or transferred Microsoft public client does not by itself grant that access; the OAuth grant and the game-service contract are separate decisions. The owner must confirm the current official application form and approval requirements rather than relying on an indexed article or a generic help page. [Account authentication routes](account-authentication-routes.md), [Accounts and entitlements](../account.md) (`docs/account.md:20-22`).

| Check | Required evidence / input | Status | Owner |
| --- | --- | --- | --- |
| Game Service Access approval for this deployment recorded | Approval source and date, exact scope of game-service access, and the deployment it covers. No approval claimed by the agent. | **Pending (Not Run) — externally owner-gated** | Provider/Mojang liaison |
| Approved client ID known to be accepted for Minecraft sign-in from this deployment | Owner-confirmed mapping between the client reference in Section A and the game-service approval. A UUID's format or a successful OAuth step is not sufficient. | **Pending (Not Run) — externally owner-gated** | Provider/Mojang liaison |
| Access recorded in the release evidence set | Provider/account gate entry with tested SHA and redacted evidence in the release record. [Release promotion gates](../release-gates.md) (manual gate registry, provider/account row). | **Pending (Not Run) — externally owner-gated** | Release/provider owner |

## C. Xbox / Minecraft entitlement chain

The core uses the Microsoft consumers device authorization flow with `XboxLive.signin offline_access`. It displays the short user code and opens only the validated Microsoft device-login page on explicit request; password and consent happen in the system browser. After authorization the chain is: Microsoft access token → Xbox User token → XSTS token for the Minecraft relying party (using the single-user hash from the XSTS reply) → Minecraft access token → Java entitlement list and profile from Minecraft Services. Both a recognized `game_minecraft` / `product_minecraft` item and a valid Java profile are required before the UUID and name are published. A failed entitlement check leaves sign-in unverified. [Accounts and entitlements](../account.md) (`docs/account.md:20-28`), `crates/account/src/device.rs:151-205,253-306,369-385`.

Operational constraints for the live run: the blocking client runs on a worker; `poll` is called when the returned delay elapses; the advertised minimum interval, `slow_down`, throttling delays, bounded backoff and monotonic expiry are observed; cancellation works before/after requests and between exchanges; provider URLs are fixed, HTTPS uses platform certificate verification, redirects are refused, responses are size-limited, and error text is fixed application copy. [Accounts and entitlements](../account.md) (`docs/account.md:24`), [OAuth device authorization grant](https://www.rfc-editor.org/rfc/rfc8628).

| Check | Required evidence / input | Status | Owner |
| --- | --- | --- | --- |
| Device challenge and browser consent on entitled profile | Owner-run official interactive browser flow; record typed outcomes and redacted captures, not codes, tokens, or account names. | **Pending (Not Run) — externally owner-gated** | Provider qualification owner |
| Xbox User and XSTS exchanges with relying party and user hash | Live replies from the approved registration through the worker path; observe each typed step and bounded timing/cancellation behavior. | **Pending (Not Run) — externally owner-gated** (scripted transport and fake-clock regressions exist in `device_tests.rs`) | Provider qualification owner |
| Minecraft Services Java entitlement and profile acceptance | Live entitled profile yields a recognized `game_minecraft` / `product_minecraft` item and a valid Java profile; denial leaves sign-in unverified. | **Pending (Not Run) — externally owner-gated** | Provider qualification owner with entitled tester |
| Refresh, rotation, revocation, and ownership/profile recheck | Real refresh token stored in the OS credential store; rotate on refresh, retain on omission, treat HTTP 400 `invalid_grant` as `RefreshRejected`, and recheck that the requested UUID matches the account returned by Minecraft. | **Pending (Not Run) — externally owner-gated** (typed outcomes have scripted/unit coverage) | Provider qualification owner |
| No game bearer or offline grant issued | Confirm the live flow still ends at account verification, not gameplay authorization. [Play authorization](../play-authorization.md) | **Dev-simulation / tempdir unit coverage** for the denial path; live behavior **Pending (Not Run)** | Desktop/core owner |

## D. OS vault / keychain qualification

The desktop service supports up to 16 profiles. Each refresh credential gets a separate OS vault slot scoped to the app root, application ID, and Minecraft profile UUID. Windows uses Credential Manager, Linux uses an encrypted desktop Secret Service connection through the session bus, and a macOS Keychain backend is available in the crate. A different client ID has a different vault namespace and cannot read credentials saved under the previous ID; changing or clearing the public ID does not swap a live namespace until restart, and does not delete profiles, saves, metadata, or vault entries. [Accounts and entitlements](../account.md) (`docs/account.md:34,38-42`), `crates/account/src/vault.rs`.

Degraded cases must be reported honestly: a Linux session without Secret Service, a denied or locked vault, or a credential beyond the native store's limit permits interactive sign-in for the current session only; automatic verification on restart requires a successfully saved credential. Sign-out removes the vault entry before confirming success, a failed deletion is retryable, and a transient or entitlement error leaves other accounts and the targeted saved credential available for recovery.

The only native vault smoke test uses a temporary app root and an isolated synthetic credential (`cargo test --locked -p carbon-account native_vault_compare_replace_and_remove -- --ignored`, `docs/account.md:42`, `crates/account/src/vault_tests.rs:85`). The developer simulation replaces the credential backend with a plain `synthetic-credentials.json` fixture and never reads or writes Windows Credential Manager, Linux Secret Service, macOS Keychain, or any Microsoft/Xbox/Minecraft endpoint ([Developer account simulation](../dev-account-simulation.md)). These are lifecycle and isolation checks, not live vault qualification.

| Check | Required evidence / input | Status | Owner |
| --- | --- | --- | --- |
| Windows Credential Manager save, restart restore, rotate, revoke, sign-out | Real desktop session, real synthetic-free credential under an approved registration; record host, tested SHA, observed result, and limits. | **Pending (Not Run) — externally owner-gated** | Windows qualification owner |
| Linux Secret Service via encrypted session-bus connection | Real desktop session with the store available; separate record for no-Secret-Service, locked, and denied cases. WSL file checks do not qualify this gate. | **Pending (Not Run) — externally owner-gated** | Linux qualification owner |
| macOS Keychain backend | Real macOS session; save, restart restore, rotate, revoke, sign-out, and limit behavior. | **Pending (Not Run) — externally owner-gated** | macOS qualification owner |
| Client-ID vault namespace separation with a real store | Change the public ID, restart, and show old credentials are neither read nor deleted; requires approved IDs and a real vault. | **Pending (Not Run) — externally owner-gated** (namespace separation has existing tempdir/unit coverage) | Desktop/core owner |
| Degraded-store recovery | No store, denied/locked vault, oversized credential → interactive sign-in only for that session; no silent loss of other profiles. | **Pending (Not Run) — externally owner-gated**; synthetic negatives have unit coverage | Platform qualification owners |

## E. Acceptance matrix

Mirrors the draft matrix in CDESK-14 comment `13428`. Every live item stays Pending until the owner supplies evidence; a green CI run or a passing simulation does not advance these rows.

| ID | Check | Anchor | Status |
| --- | --- | --- | --- |
| A1 | Approved public client reference recorded | `docs/account.md:20,32-36`; `desktop.rs:685-697` | **Pending (Not Run) — externally owner-gated** |
| B1 | Minecraft service access confirmed for the deployment | `docs/account.md:20-22`; `account-authentication-routes.md` | **Pending (Not Run) — externally owner-gated** |
| C1 | Official browser flow completed on an entitled profile | `docs/account.md:28`; `device.rs:253-306` | **Pending (Not Run) — externally owner-gated** |
| A2 | Compiled-ID precedence verified after approval | `desktop.rs:484-534,685-697` | **Pending (Not Run) — externally owner-gated** |
| D1 | OS vault/keychain qualification on each target OS | `docs/account.md:38-42`; `vault.rs`; release gates manual hardware/provider rows | **Pending (Not Run) — externally owner-gated** |
| E1 | Provider gate evidence present in the release record | `docs/release-gates.md:15-24,35` | **Pending (Not Run) — externally owner-gated** |

## F. Evidence and safety rules

1. A public client ID is application configuration, not a secret; treat it as redacted-but-public and still keep provider credentials, tokens, device codes, refresh values, and personal player data out of the repository, fixtures, CI, and evidence captures. [CI](../ci.md) (`docs/ci.md:36`).
2. Do not treat the interim opt-in path, the in-process simulation, synthetic personas, scripted transport replies, or a tempdir native smoke test as registration approval, live sign-in, entitlement, or OS-vault evidence.
3. Record for any live run: approval source, exact public client reference, tested commit SHA, OS/host/session details, scope of entitlement, typed outcomes, and redacted captures. Record what was **not** exercised as well as what was.
4. Keep the Microsoft consumer flow in the blocking worker with validated HTTPS endpoints and bounded polling; never add a private input to CI or a release artifact.
5. Account verification and play authorization remain separate. A live sign-in result does not by itself authorize protected gameplay or release promotion. [Play authorization](../play-authorization.md), [Release promotion gates](../release-gates.md).
6. Advance this checklist only by owner decision after evidence; release publication remains a separate approval.

## G. This change

This PR adds only this checklist. It ran no Cargo command, made no provider or vault request, did not compile an approved client ID, and did not alter Jira or release state. All live rows above remain **Pending (Not Run)**.
