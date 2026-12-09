<!-- SPDX-License-Identifier: MPL-2.0 -->

# Mojang legacy version policy — owner decision record (CDESK-28)

**Status:** open. The owner choice between a typed legacy-native refusal and modern-layout
extraction has **not** been signed off in this record. This is a docs-only change: no Rust,
Cargo, `home.rs`, UI, other document or Jira state was changed, no build or test was run, and no
request was made to any Mojang host. This record makes **no live Mojang network qualification
claim**.

**Provenance anchor:** current `origin/main` at review is
`c175562eea5617bfcbb05390b2b1e7a2b6bbb9d8` (CDESK-119, #202). Every `path:line` citation below was
read back against historical anchor `2d80d7abff754028d9fd82e687d232867e5215e0` with
`git show 2d80d7abff754028d9fd82e687d232867e5215e0:<path>`; `git diff --name-only 2d80d7ab... c175562 -- <cited files>`
reported no changes to the cited source or doc files. Citations describe code and previously
written documents at that anchor; they are not new observations of Mojang services and do not claim
current-main behavior beyond the unchanged-file check above.

CDESK-28 covers which client, library, asset, native and logging artifacts are resolved from
official manifests, how size and digest verification works, and cold, warm and interrupted
preparation. The implementation plan on that ticket reserves the legacy-native choice for an
owner decision before any extraction code is written.

## 1. The decision to be made

| Option | What it means | Change surface | Status in this record |
| --- | --- | --- | --- |
| **A — typed, tested refusal (current shipped behavior)** | Keep refusal of legacy layouts. Report a typed, per-version outcome naming the version, the unsupported layout and the next action, instead of a generic string. Extract no archives. | Tests and a typed outcome at the existing layout gate; no change to the store lock, cache publication, receipt semantics or approved hosts. | Recommended for this slice; owner sign-off still required. |
| **B — modern-layout extraction only** | Add extraction of host-selected native archives for plans whose metadata uses the supported modern classifier layout; classifier-only legacy native metadata remains a separate open G2 support/refusal decision pending owner policy. | Changes the private-view contract (`crates/vanilla/src/game/view.rs:546-554`, `crates/vanilla/src/game/view.rs:592-610`) and the private native directory described in `docs/vanilla.md:149`. Must not change the store lock or receipt semantics. | Not approved. Requires a separate code slice, owner sign-off and its own qualification. |

**Recommendation:** take Option A for CDESK-28. It can be delivered as a typed, tested outcome
without touching the transfer, lock or receipt paths (`crates/vanilla/src/game/mod.rs:307-344`),
introducing no new host or executable handling. Option B should remain a distinct scope: it needs
an exact definition of which classifier layout is "modern", a bounded extraction path for
reviewed archives only, a revised private-view contract and a new verification matrix.

**Explicitly outside both options as scoped here:** preparing `oldBeta`, `oldAlpha` or `unknown`
versions; adding a version id to the supported list (`crates/profiles/src/lib.rs:37-67`); adding a
download host; loader or modded-pack preparation (`crates/vanilla/src/lib.rs:157-163`); and any
gameplay, entitlement or launch claim. Classifier-only legacy native metadata support/refusal is an
open G2 owner decision; no extraction or refusal implementation is selected by this record until the
discrimination test and owner policy are recorded.

## 2. Verified current behavior (code, not qualification)

- The planner builds the client URL from the pinned SHA-1 (`crates/vanilla/src/game/plan.rs:292-299`),
  requires libraries on `https://libraries.minecraft.net/<path>`
  (`crates/vanilla/src/game/plan.rs:261-268`), gates the asset index on the approved metadata path
  (`crates/vanilla/src/game/plan.rs:300-311`), takes the `client` logging configuration
  (`crates/vanilla/src/game/plan.rs:342-362`) and derives asset object URLs from the index digest
  (`crates/vanilla/src/game/plan.rs:383-423`).
- A virtual or `map_to_resources` asset index is refused with a legacy-layout error
  (`crates/vanilla/src/game/plan.rs:383-397`); `docs/vanilla.md:80` states the same boundary.
- Native selection is driven by the modern `natives` map with the `${arch}` substitution; a mapped
  classifier absent from `downloads.classifiers` is refused with the missing-classifier message
  (`crates/vanilla/src/game/plan.rs:363-379`, `crates/vanilla/src/game/tests.rs:524-542`). Successfully
  mapped archives go to `native_archives`, not the classpath
  (`crates/vanilla/src/game/plan.rs:270-277`).
- Private activation refuses any plan with a non-empty `native_archives` list with the legacy
  native extraction message (`crates/vanilla/src/game/view.rs:546-554`). The gate is applied in the
  leased view helper (`crates/vanilla/src/game/view.rs:252`), the reviewed combined prepare path
  (`crates/vanilla/src/game/mod.rs:252-264`) and private materialisation
  (`crates/vanilla/src/game/view.rs:598-610`). A fixture asserts the refusal and that no
  `instances-v1` tree is created (`crates/vanilla/src/game/tests.rs:858-871`).
- The shared-cache prepare entry points call `run_plan` directly and do **not** apply the layout
  gate (`crates/vanilla/src/game/mod.rs:228-248`). The typed outcome therefore belongs at review
  and private activation time; this placement needs an explicit owner statement.
- Transfer is HTTPS-only with redirects refused (`crates/vanilla/src/game/transfer.rs:15-24`),
  streams at most `size + 1` bytes and checks length plus SHA-1
  (`crates/vanilla/src/game/transfer.rs:61-93`), re-verifies cached bytes before reuse
  (`crates/vanilla/src/game/transfer.rs:102-113`) and discards a leftover partial object before
  re-download (`crates/vanilla/src/game/transfer.rs:125-131`). The store lock covers transfer,
  generation manifest and receipt publication (`crates/vanilla/src/game/mod.rs:307-344`). Links and
  special files are refused (`crates/vanilla/src/cache.rs:9-18`,
  `crates/vanilla/src/cache.rs:42-51`).
- Synthetic per-version plan expectations and negative cases exist for all five offered ids
  (`crates/vanilla/src/game/tests.rs:360-553`). These are fixture results only. The opt-in public
  plan test is ignored by default and checks metadata and asset-index planning, not payload
  preparation (`crates/vanilla/src/game/tests.rs:573-596`).

## 3. Audit findings that the decision must resolve

1. **Classifier-only legacy native metadata handling is unresolved and remains an open option.**
   Native selection only reads `lib.natives` (`crates/vanilla/src/game/plan.rs:370-378`); a library
   that declares only `downloads.classifiers` contributes no `native_archives` entry and therefore
   does not reach the private-view refusal (`crates/vanilla/src/game/view.rs:550-552`). The
   missing-classifier message fires only when a `natives` entry names a classifier that is absent.
   The ticket planning text describes classifier-only libraries as failing with that message; the
   verified code does not. The owner decision must state whether such metadata is explicitly refused
   with a typed outcome or supported by a bounded extraction path; neither option is implemented or
   selected in this record. **Discrimination test (classifier-only native metadata):** add a synthetic
   fixture where a library has host-selected `downloads.classifiers` entries but no `natives` key,
   then assert the selected policy outcome explicitly: either a typed refusal naming the classifier-
   only legacy layout, or a typed selected-native/archive result. The test must also assert that the
   library is not silently treated as an ordinary classpath-only library. The fixture helper named
   `with_legacy_natives(false)` removes the `natives` map and is used by the ARM64 platform test
   (`crates/vanilla/src/game/tests.rs:34-58`, `crates/vanilla/src/game/tests.rs:274-280`), so it does
   not establish classifier-only refusal.
2. **Document and code describe different native layouts.** `docs/vanilla.md:149` describes an
   empty private `content/natives/` directory, and `docs/vanilla.md:156` says modern LWJGL native
   JARs belong to the ordinary classpath, while `docs/vanilla.md:167` reports that all five offered
   plans passed private layout validation. The code at
   `crates/vanilla/src/game/plan.rs:370-377` and
   `crates/vanilla/src/game/view.rs:550-552` refuses any plan with host-selected native archives.
   This record does not reconcile them; Option B must name the exact layout it would extract.
3. **Release type is still derived from a hard-coded id.** `crates/vanilla/src/lib.rs:167-173`
   returns `snapshot` only for `24w14a` and `release` otherwise, and the pin check at
   `crates/vanilla/src/lib.rs:80-82` rejects a mismatch. The catalog already has a typed
   `VersionKind` with `preparation_supported` limited to release and snapshot
   (`crates/vanilla/src/catalog.rs:20-45`). Carrying the manifest type through the pin is a
   separate slice, not an effect of either layout option.
4. **Per-version outcomes are not stated.** The supported ids are fixed at
   `crates/profiles/src/lib.rs:37-67`; a version can be selectable yet have no documented
   statement of whether its layout can complete private preparation. Cross-version cold, warm and
   interrupted preparation cases are not covered by the synthetic tests
   (`crates/vanilla/src/game/tests.rs:360-553`); the fixture storage-reuse harness is test-only.

## 4. Remaining version and host qualification gaps

| ID | Gap | Evidence | Status | Next action |
| --- | --- | --- | --- | --- |
| G1 | Legacy-native policy has no owner choice; the shipped behavior is a string refusal, not a typed per-version outcome. | `crates/vanilla/src/game/view.rs:546-554`; `crates/vanilla/src/game/tests.rs:858-871` | Open — awaiting owner decision | Owner selects A or B; A is the recommended scope. |
| G2 | Classifier-only legacy native metadata is neither explicitly refused nor extracted; ticket text and code disagree. Support/refusal remains an open owner option, not implemented or selected here. | `crates/vanilla/src/game/plan.rs:363-379`; `crates/vanilla/src/game/tests.rs:274-280` | Open | Run the classifier-only native metadata discrimination test (synthetic classifiers without `natives`); record owner choice as typed refusal or bounded support path. |
| G3 | Native layout gate sits at private activation, not at shared-cache acquisition. | `crates/vanilla/src/game/mod.rs:228-248`, `crates/vanilla/src/game/mod.rs:252-264`; `crates/vanilla/src/game/view.rs:252`, `crates/vanilla/src/game/view.rs:605` | Open | State where the typed outcome is reported. |
| G4 | Release/snapshot type is derived from a hard-coded id rather than the manifest. | `crates/vanilla/src/lib.rs:80-82`, `crates/vanilla/src/lib.rs:167-173`; `crates/vanilla/src/catalog.rs:20-45` | Open | Separate CDESK-28 slice; keep `OldBeta`, `OldAlpha` and `Unknown` refused. |
| G5 | No per-version cold, warm and interrupted preparation matrix; existing cross-version tests are synthetic. | `crates/vanilla/src/game/tests.rs:360-553`, `crates/vanilla/src/game/tests.rs:573-596` | Open | Add named tests; never report a fixture as a prepared version. |
| G6 | Live four-host Mojang qualification for artifact preparation. | `docs/vanilla.md:73-78`; `crates/vanilla/src/provider.rs:7-13` | **Pending (Not Run)** | Needs network access, named reviewer and explicit live label; outside CI. |
| G7 | Platform coverage is narrower than the CI matrix; ARM64 and macOS private views are not qualified, and native Linux desktop and gameplay remain separate. | `crates/vanilla/src/game/plan.rs:120-127`; `crates/vanilla/src/game/view.rs:547-548`; `docs/ci.md:7-14`, `docs/ci.md:36`; `docs/vanilla.md:174` | Open | Record per-host evidence; do not substitute WSL or CI for native qualification. |
| G8 | Version catalog selection does not change preparation, and this ticket adds no version ids. | `docs/vanilla.md:3`, `docs/vanilla.md:24-28`; `crates/profiles/src/lib.rs:37-67` | Open — separately owned | CDESK-25 and the owner own new ids. |
| G9 | Instance launch targets are independent of preparation and confer no version qualification. | `docs/instance-launch-targets.md:3`, `docs/instance-launch-targets.md:7` | Not applicable | Keep target updates out of version evidence. |

### Live 4-host Mojang qualification — Pending (Not Run)

The ticket's live-qualification slice names these four hosts. None was contacted for this record,
and no digest, byte count, resolved file count, duration or reuse outcome is asserted here.

| Host | Artifact class in the approved plan | Qualification status |
| --- | --- | --- |
| `piston-meta.mojang.com` | Version listing and version JSON | Pending (Not Run) |
| `libraries.minecraft.net` | Libraries and native classifiers | Pending (Not Run) |
| `piston-data.mojang.com` | Client JAR and logging configuration | Pending (Not Run) |
| `resources.download.minecraft.net` | Asset objects | Pending (Not Run) |

`launchermeta.mojang.com` is an additional approved metadata mirror for the same exact resource
path (`crates/vanilla/src/provider.rs:7-13`; `docs/vanilla.md:14`) and is not a new host. Approval of
these hosts is a source constraint, not evidence of a run.

Earlier, separately labelled observations are already written in `docs/vanilla.md:100-133` and
`docs/vanilla.md:167-174`; this record neither repeats them as new results nor extends them to
unobserved versions, hosts or gameplay. A future live qualification must name its commit, date,
reviewer and exact per-version results, and must be labelled live rather than fixture evidence.

## 5. Boundaries and handoff

- Approved sources stay exactly as written: the two metadata hosts and the exact `/v1/packages/`
  path (`crates/vanilla/src/provider.rs:7-13`), the exact client, library, index and asset URLs in
  `crates/vanilla/src/game/plan.rs:261-311` and `crates/vanilla/src/game/plan.rs:383-423`, and the
  table in `docs/vanilla.md:73-78`.
  A new host needs an owner decision and a pinned-path check.
- A failed or cancelled preparation never publishes a partial generation manifest or activation
  receipt (`crates/vanilla/src/game/mod.rs:307-344`). Private replacement recovery keeps the last
  complete tree and leaves the player's `game/` directory untouched
  (`crates/vanilla/src/game/view.rs:517-531`; `docs/vanilla.md:154`).
- `Desktop CI Gate` is the single branch protection check (`docs/ci.md:3`) and hosted CI never
  replaces physical hardware or provider qualification gates (`docs/ci.md:36`). This doc-only
  change satisfies no gameplay, entitlement or live-provider gate.
- Handoff: owner records A or B here with a date; if A, a later code slice adds the typed outcome
  and per-version tests; if B, a separate approved design defines the modern extraction surface,
  the private-view contract change and a new live plan. Until then the typed refusal remains the
  deliverable and no legacy extraction code is written.
