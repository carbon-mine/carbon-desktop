# Release promotion gates

This document defines how Carbon Desktop separates development CI, merge protection, and release promotion. It describes the gate; it does not enact publication. Release publication remains a separate owner decision.

## Gate tiers

| Tier | When it applies | Required outcome | Owner |
| --- | --- | --- | --- |
| PR gate | Pull requests targeting `main` and merge-group runs | **Desktop CI Gate** is green. This is the required aggregate check over the six native platform jobs in [Desktop CI](ci.md). | Pull request author and reviewers |
| Merge gate | Protected merge into `main` | Reviewed pull request enters the `main` merge queue after its individual platform checks pass. GitHub reruns the same workflow on the merge candidate and squash-merges only when required candidates pass. | Reviewers and repository maintainers |
| Release promotion gate | Any decision to publish a distributable or claim a release-ready build | Manual, owner-approved promotion after the release-evidence checklist is complete. This gate is separate from PR CI and merge protection. | Release owner (placeholder: assign a named owner before first release promotion) |

## Required release evidence

A release promotion record must identify the exact tested commit SHA and include evidence for every applicable item below. Missing evidence blocks promotion.

| Evidence | What to record | Owner placeholder |
| --- | --- | --- |
| Tested commit | Exact commit SHA, branch or tag context, and the tested artifact or build command used for that SHA. | Release owner |
| Green required CI | **Desktop CI Gate** passing for the tested SHA, with links to the relevant CI runs. A green PR run is not a substitute for the tested release SHA. | Release owner |
| Asset and license review | Review record for bundled design assets and third-party material, including `design-system/source-lock.json`, `design-system/landscapes/NOTICE.md`, and `third_party/` as applicable. | Legal/review owner (placeholder) |
| Dependency and provenance review | Review of dependency changes, including `Cargo.lock`, and provenance for build inputs and any distributable artifacts. | Engineering owner (placeholder) |
| Signing and provenance | Signing, notarization, or equivalent provenance evidence required for each target distribution channel. Unsigned development builds are not release artifacts. | Release/signing owner (placeholder) |
| Manual hardware/provider gates | Native hardware and provider qualification records for every platform or provider claim being made. Hosted or virtual evidence is recorded separately and never replaces physical hardware/provider qualification. | Platform/provider owner (placeholder) |

## Manual gate registry

Manual gates are external or owner-controlled. They are optional only when the release makes no claim that depends on them; if a claim is made, the corresponding gate is required.

| Gate | When required | Evidence required | Record location | Owner placeholder |
| --- | --- | --- | --- | --- |
| Windows native hardware qualification | Any Windows release claim that includes native gameplay or hardware-dependent behavior | Physical Windows hardware run, tested SHA, OS/driver/GPU details, observed result, and unresolved limitations | Release record (placeholder) | Windows qualification owner |
| Linux native hardware qualification | Any Linux release claim that includes native gameplay or hardware-dependent behavior | Physical Linux host run, tested SHA, distro/compositor/driver details, observed result, and unresolved limitations | Release record (placeholder) | Linux qualification owner |
| macOS native hardware qualification | Any macOS release claim that includes native gameplay or hardware-dependent behavior | Physical macOS hardware run, tested SHA, OS/arch details, observed result, and unresolved limitations | Release record (placeholder) | macOS qualification owner |
| Provider/account gate | Any claim that depends on an external provider, account flow, or entitled content | Provider-specific manual verification on an entitled test profile, with tested SHA and redacted evidence | Release record (placeholder) | Provider qualification owner |
| Distribution signing gate | Any distributable published outside local development | Signing/notarization/provenance evidence for the exact artifact being promoted | Release record (placeholder) | Release/signing owner |

## Explicit prohibitions

- PR CI must never publish packages.
- PR CI must never upload private inputs, secrets, credentials, personal libraries, or game downloads.
- PR CI must never imply production gameplay qualification. A green hosted or virtual CI run is build, test, and lint evidence only.
- Hosted or virtual runs never replace physical hardware or provider qualification gates.
- Merge into `main` is not release promotion. A separate owner approval is required before publishing any distributable.
- Historical build commands or development bundles do not define a current release promotion path.
