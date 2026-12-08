# Release promotion gates

This document defines how Carbon Desktop separates development CI, merge protection, and release promotion. It describes the gate; it does not enact publication. Release publication remains a separate owner decision.

## Current release hold

Release promotion is **on hold** at every commit. No build is approved for publication, and no version is release-ready until the evidence record below is complete, verified, and separately approved.

| Field | State |
| --- | --- |
| Hold | Held — no release approved |
| Hold owner | Atharv Naphade (`OW-REL`), assigned 2026-12-07 |
| Applies to | Every target, installer, archive, and distribution channel |
| Evidence required to clear | A `docs/release-evidence/<version>.md` record that passes `scripts/check-release-evidence.py`, plus the separate owner approval recorded in that file |
| Approval required to clear | The release owner named in the owner register below, with any gate-specific independent reviewer the gate requires |
| What does not clear the hold | A green **Desktop CI Gate** run, a protected merge, a version bump, a draft pull request, or an inferred release date |

A green required CI run is build, test, and lint evidence. It is not release qualification and does not clear this hold.

## Gate tiers

| Tier | When it applies | Required outcome | Named owner |
| --- | --- | --- | --- |
| PR gate | Pull requests targeting `main` and merge-group runs | **Desktop CI Gate** is green. This is the required aggregate check over the six native platform jobs in [Desktop CI](ci.md). | Pull request author and reviewers |
| Merge gate | Protected merge into `main` | Reviewed pull request enters the `main` merge queue after its individual platform checks pass. GitHub reruns the same workflow on the merge candidate and squash-merges only when required candidates pass. | Reviewers and repository maintainers |
| Release promotion gate | Any decision to publish a distributable or claim a release-ready build | Manual, owner-approved promotion after the release-evidence record passes its checker. This gate is separate from PR CI and merge protection. | Atharv Naphade (`OW-REL`), release owner |

## Named owner register

These are assigned owner fields, not placeholders. Each role names one accountable person and records whether an independent reviewer or credential holder is assigned. Naming an owner does not clear a gate: the gate is cleared only by its evidence. The repository currently has one accountable maintainer, so the same person holds each role; a gate that requires independent review or a separate credential holder stays blocked until that reviewer is recorded here.

Reassignment requires editing this table and recording the change, date, and scope on CDESK-77. The [release-evidence record](release-evidence/_template.md) must repeat these names, and the checker rejects missing, blank, or placeholder owners.

| ID | Role | Named owner | Scope | Assigned | Independent reviewer or credential holder |
| --- | --- | --- | --- | --- | --- |
| `OW-REL` | Release owner | Atharv Naphade | Promotion decision, release hold, evidence-record completeness, approval record | 2026-12-07 | Not assigned — separate approval still required |
| `OW-LEGAL` | Legal/asset review owner | Atharv Naphade | Bundled design assets, third-party notices, license compatibility | 2026-12-07 | Not assigned — independent review still required |
| `OW-ENG` | Engineering/dependency review owner | Atharv Naphade | `Cargo.lock`, dependency changes, build inputs, artifact provenance | 2026-12-07 | Not assigned |
| `OW-SIGN` | Signing/notarization owner | Atharv Naphade | Authenticode, Linux package provenance, macOS notarization | 2026-12-07 | Not assigned — signing credentials not recorded |
| `OW-WIN` | Windows qualification owner | Atharv Naphade | Physical Windows x64 and ARM64 qualification runs | 2026-12-07 | Not assigned |
| `OW-LINUX` | Linux qualification owner | Atharv Naphade | Physical Linux x64 and ARM64 qualification runs | 2026-12-07 | Not assigned |
| `OW-MAC` | macOS qualification owner | Atharv Naphade | Physical macOS Intel and Apple Silicon qualification runs | 2026-12-07 | Not assigned |
| `OW-PROV` | Provider/account qualification owner | Atharv Naphade | Entitled provider and account-flow verification | 2026-12-07 | Not assigned |

## Required release evidence

A release promotion record must identify the exact tested commit SHA and include evidence for every applicable item below. Missing evidence blocks promotion. The record format, required sections, and field rules are defined by [`docs/release-evidence/_template.md`](release-evidence/_template.md) and enforced by [`scripts/check-release-evidence.py`](../scripts/check-release-evidence.py).

| Evidence | What to record | Named owner |
| --- | --- | --- |
| Tested commit | Exact commit SHA, branch or tag context, and the tested artifact or build command used for that SHA. | Atharv Naphade (`OW-REL`) |
| Green required CI | **Desktop CI Gate** passing for the tested SHA, with links to the relevant CI runs. A green PR run is not a substitute for the tested release SHA. | Atharv Naphade (`OW-REL`) |
| Asset and license review | Review record for bundled design assets and third-party material, including `design-system/source-lock.json`, `design-system/landscapes/NOTICE.md`, and `third_party/` as applicable. | Atharv Naphade (`OW-LEGAL`) |
| Dependency and provenance review | Review of dependency changes, including `Cargo.lock`, and provenance for build inputs and any distributable artifacts. | Atharv Naphade (`OW-ENG`) |
| Signing and provenance | Signing, notarization, or equivalent provenance evidence required for each target distribution channel. Unsigned development builds are not release artifacts. | Atharv Naphade (`OW-SIGN`) |
| Manual hardware/provider gates | Native hardware and provider qualification records for every platform or provider claim being made. Hosted or virtual evidence is recorded separately and never replaces physical hardware/provider qualification. | The qualification owner for each gate (`OW-WIN`, `OW-LINUX`, `OW-MAC`, `OW-PROV`) |

## Release evidence records

A candidate record lives at `docs/release-evidence/<version>.md`. Start from [`docs/release-evidence/_template.md`](release-evidence/_template.md); the template is not a candidate record and fails the checker by design. The record must include:

- the record identity, tested commit, tested build command, and **Desktop CI Gate** run URL and result;
- the named owner for each role in the owner register;
- an artifact row for each of the six targets with its SHA-256 and provenance;
- asset/license review, dependency and `Cargo.lock` review, and build-input provenance;
- signing/notarization or channel provenance for each distributable channel;
- a result for every manual gate, with an explicit reason when a gate is not applicable or not required;
- known limitations;
- the release-hold state and the approval decision with its record.

Run the checker from the repository root:

```sh
python scripts/check-release-evidence.py docs/release-evidence/<version>.md
python scripts/check-release-evidence.py --directory docs/release-evidence
python scripts/check-release-evidence.py --self-test
```

The checker validates field presence, value shape, target coverage, digest format, owner naming, gate vocabulary, and hold/approval consistency. It does not verify that a URL resolves, that an approval is genuine, that a digest matches an artifact, or that a signature is valid. A record that says `Release hold: held` is not an approval. The checker is not wired into Desktop CI in this slice; it is run by the release owner when preparing or reviewing a record.

## Manual gate registry

Manual gates are external or owner-controlled. They are optional only when the release makes no claim that depends on them; if a claim is made, the corresponding gate is required.

| Gate | When required | Evidence required | Record location | Named owner |
| --- | --- | --- | --- | --- |
| Windows native hardware qualification | Any Windows release claim that includes native gameplay or hardware-dependent behavior | Physical Windows hardware run, tested SHA, OS/driver/GPU details, observed result, and unresolved limitations | `docs/release-evidence/<version>.md` | Atharv Naphade (`OW-WIN`) |
| Linux native hardware qualification | Any Linux release claim that includes native gameplay or hardware-dependent behavior | Physical Linux host run, tested SHA, distro/compositor/driver details, observed result, and unresolved limitations | `docs/release-evidence/<version>.md` | Atharv Naphade (`OW-LINUX`) |
| macOS native hardware qualification | Any macOS release claim that includes native gameplay or hardware-dependent behavior | Physical macOS hardware run, tested SHA, OS/arch details, observed result, and unresolved limitations | `docs/release-evidence/<version>.md` | Atharv Naphade (`OW-MAC`) |
| Provider/account gate | Any claim that depends on an external provider, account flow, or entitled content | Provider-specific manual verification on an entitled test profile, with tested SHA and redacted evidence | `docs/release-evidence/<version>.md` | Atharv Naphade (`OW-PROV`) |
| Distribution signing gate | Any distributable published outside local development | Signing/notarization/provenance evidence for the exact artifact being promoted | `docs/release-evidence/<version>.md` | Atharv Naphade (`OW-SIGN`) |

## Explicit prohibitions

- PR CI must never publish packages.
- PR CI must never upload private inputs, secrets, credentials, personal libraries, or game downloads.
- PR CI must never imply production gameplay qualification. A green hosted or virtual CI run is build, test, and lint evidence only.
- Hosted or virtual runs never replace physical hardware or provider qualification gates.
- Merge into `main` is not release promotion. A separate owner approval is required before publishing any distributable.
- Historical build commands or development bundles do not define a current release promotion path.
- A release-evidence record is not an approval. Approval is a separate owner decision recorded in that file after the evidence is complete.
