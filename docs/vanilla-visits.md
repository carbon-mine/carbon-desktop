<!-- SPDX-License-Identifier: MPL-2.0 -->
# Vanilla world play, save and reopen visits

This document defines the vanilla world play, save and reopen visits/witness contract for Carbon Desktop. It records the evidence phases, gating dependencies and platform requirements for claiming a real vanilla world visit. The contract is documentation only in this slice; no runtime, UI, Cargo or launch behavior ships here.

## Scope

The contract covers a disposable vanilla world opened through the qualified protected launch path, a player-visible save, a reopen of that same world, and the witness evidence required before Carbon Desktop may record the visit as confirmed. It does not cover modded play, imported packs, Realms, server join evidence, backup/restore workflows, decorative map previews or any unqualified gameplay claim.

## Contract phases

A vanilla visit claim requires two ordered evidence phases. A later phase must not be reported if an earlier phase is missing or ambiguous.

### Verified launch

The verified launch phase establishes that the intended vanilla instance reached a real, observed game session through the qualified path:

- the selected profile, prepared game files, runtime and account/play authorization inputs are the ones admitted for the run;
- the protected session boundary is owned and observable through the session supervisor contract;
- the observer records process/session identity and launch correlation needed to bind later world evidence to that exact run;
- launch, window appearance or Java start alone are not sufficient; the phase requires evidence that the target world was actually entered.

### Confirmed save and reopen

The confirmed save and reopen phase establishes that player-authored world state survived a real cycle:

- after verified world entry, the player or test harness performs an in-world save action that produces observable world-state change;
- the session exits or the world is closed through a path whose outcome is witnessed, not inferred from a missing process alone;
- a subsequent launch reopens the same world identity and confirms the saved state is present;
- the witness records the save marker, reopen marker and correlation to the same intended profile/world target before the visit is recorded as confirmed.

## Witness contract

Visit evidence is witness data, not launcher intent. The witness contract separates user intent, launch attempt and confirmed world visit:

- selecting a local save, opening Targets, requesting Play, starting Java, or connecting to a server does not create a confirmed visit;
- a confirmed visit is recorded only after a qualified observer supplies correlated verified-launch and confirmed-save/reopen evidence;
- witness records must be attributable to an exact instance/profile, world identity, run/session identity and observation sequence;
- stale, partial or out-of-order callbacks must not mutate the current visit record;
- missing or unreadable evidence preserves the last known confirmed state and reports the gap; it must not synthesize a visit.

This contract aligns with the existing world-preview boundary in [Library world previews](library-world-preview.md): the Library can project saves and targets, but confirmed visits require qualified observation.

## Gates

The visits/witness contract is gated by the following tickets. All gates must be satisfied before a vanilla world play, save and reopen visit may be presented as shipped evidence.

| Gate | Contract requirement |
| --- | --- |
| `CDESK-14` | Real play approval/authorization evidence. A visit cannot be claimed from synthetic or unqualified authorization paths; the production play authorization boundary in [Play authorization](play-authorization.md) must be satisfied for the relevant mode. |
| `CDESK-15` | Production account sign-in and entitlement flow. Verified launch evidence must be tied to the qualified account/session path, not a development-only or unqualified stand-in. |
| `CDESK-19` | Vanilla visits gate for the qualified world-play evidence path required by this contract. The verified launch and confirmed save/reopen phases must have their CDESK-19 acceptance evidence before a visit is treated as complete. |
| `CDESK-22` | Shared session supervisor and process-tree ownership/drain. Visit witnesses depend on observable run ownership, stop/drain outcomes and no orphaned or ambiguous process tree, as bounded by [Protected sample run reservation](session-reservation.md) and [Linux process tree fixture](linux-supervision.md). |
| `CDESK-23` | Qualified typed launch-plan producer prerequisite. The launch path depends on the chosen and qualified launch adapter that produces the typed Minecraft launch plan; it is an upstream input to the runner and supervisor gates, not an end-to-end save/reopen witness gate. |
| `CDESK-24` | End-to-end vanilla play, save and reopen witness closure. Confirmed save/reopen evidence must satisfy the CDESK-24 acceptance boundary, alongside the qualified world-play evidence required by `CDESK-19`, before the visit claim is closed. |

## Platform requirement

Native Windows and native Linux evidence are both required. WSL2, Linux build artifacts, unit tests or synthetic fixtures may support development, but they do not replace native gameplay qualification on either required desktop platform. A visit claim is not portable across platforms until each platform has its own verified launch and confirmed save/reopen witness evidence.

## Status and boundaries

This contract is **unshipped**. Carbon Desktop does not currently claim qualified vanilla world play, save and reopen visit evidence.

Current boundaries:

- [Library world previews](library-world-preview.md) records that a qualified world-entry observer, private persistent visit records, native gameplay confirmation and offline reading of real map data remain outstanding.
- [Play authorization](play-authorization.md) records that live offline single-player and online multiplayer are unavailable in the current checkpoint and that production play decisions are not issued.
- [Protected sample run reservation](session-reservation.md) provides protected-sample reservation and run observation boundaries; it is not a production game runner or gameplay witness.
- [Instance launch targets](instance-launch-targets.md) keeps target selection separate from visits: choosing a save or destination records no visit.
- The [product handoff](handoff.md) keeps real standalone world open/save/reopen, backup/restore and ordinary online-mode server join behind remaining qualification gates.

Until the required gates are closed and native Windows and Linux witness evidence is captured, user-facing copy, telemetry or UI state must not describe vanilla world play or save/reopen as confirmed by Carbon Desktop.
