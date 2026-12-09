# Release evidence: <version>

This is the release-evidence record for one candidate version. Copy it to `docs/release-evidence/<version>.md` and replace every `<...>` value with observed evidence. A record that keeps a placeholder, omits a section, omits a target, or uses a malformed digest fails `scripts/check-release-evidence.py`.

This record is evidence, not approval. The release hold stays in force until the record passes the checker and the named release owner records a separate approval. Do not record credentials, tokens, personal library paths, private saves, or account identifiers here.

## Record identity

| Field | Value |
| --- | --- |
| Record format | carbon-release-evidence/1 |
| Version | <version, matching the file name> |
| Tested commit | <40-character lowercase commit SHA> |
| Branch or tag context | <branch or tag and the commit it resolved to> |
| Tested artifact or build command | <locked build command and artifact identity used for this SHA> |
| Desktop CI Gate URL | <https://github.com/.../actions/runs/...> |
| Desktop CI Gate result | <pass> |
| Release hold | <held or cleared> |

## Owner register

Repeat the named owners from `docs/release-gates.md`. Use a person's name, not a role label, a team name, or a placeholder.

| Role | Named owner | Scope | Assigned | Independent reviewer |
| --- | --- | --- | --- | --- |
| Release owner | <name> | <scope> | <YYYY-MM-DD> | <name or "Not assigned — reason"> |
| Legal/asset review owner | <name> | <scope> | <YYYY-MM-DD> | <name or "Not assigned — reason"> |
| Engineering/dependency review owner | <name> | <scope> | <YYYY-MM-DD> | <name or "Not assigned — reason"> |
| Signing/notarization owner | <name> | <scope> | <YYYY-MM-DD> | <name or "Not assigned — reason"> |
| Windows qualification owner | <name> | <scope> | <YYYY-MM-DD> | <name or "Not assigned — reason"> |
| Linux qualification owner | <name> | <scope> | <YYYY-MM-DD> | <name or "Not assigned — reason"> |
| macOS qualification owner | <name> | <scope> | <YYYY-MM-DD> | <name or "Not assigned — reason"> |
| Provider/account qualification owner | <name> | <scope> | <YYYY-MM-DD> | <name or "Not assigned — reason"> |

## Build artifacts

Record every target. The artifact name must match the target executable name. `SHA-256` is the reviewed digest of the exact artifact being promoted.

| Target | Artifact | SHA-256 | Provenance |
| --- | --- | --- | --- |
| `x86_64-pc-windows-msvc` | `carbon-desktop-gpui.exe` | <64-character lowercase SHA-256> | <build record or run reference> |
| `aarch64-pc-windows-msvc` | `carbon-desktop-gpui.exe` | <64-character lowercase SHA-256> | <build record or run reference> |
| `x86_64-unknown-linux-gnu` | `carbon-desktop-gpui` | <64-character lowercase SHA-256> | <build record or run reference> |
| `aarch64-unknown-linux-gnu` | `carbon-desktop-gpui` | <64-character lowercase SHA-256> | <build record or run reference> |
| `x86_64-apple-darwin` | `carbon-desktop-gpui` | <64-character lowercase SHA-256> | <build record or run reference> |
| `aarch64-apple-darwin` | `carbon-desktop-gpui` | <64-character lowercase SHA-256> | <build record or run reference> |

## Asset and license review

| Item | Result | Evidence |
| --- | --- | --- |
| `design-system/source-lock.json` | <reviewed or not-applicable> | <review reference; for not-applicable, include "reason: ..."> |
| `design-system/landscapes/NOTICE.md` | <reviewed or not-applicable> | <review reference; for not-applicable, include "reason: ..."> |
| `third_party/` | <reviewed or not-applicable> | <review reference; for not-applicable, include "reason: ..."> |

## Dependency and provenance review

| Field | Value |
| --- | --- |
| Cargo.lock SHA-256 | <64-character lowercase SHA-256 of Cargo.lock at the tested commit> |
| Dependency review | <review reference and decision> |
| Build-input provenance | <runner image, toolchain, tag context, and build command record> |

## Signing and provenance

| Channel | Result | Evidence |
| --- | --- | --- |
| Windows Authenticode | <verified or not-applicable> | <signature/provenance reference; for not-applicable, include "reason: ..."> |
| Linux package provenance | <verified or not-applicable> | <signature/provenance reference; for not-applicable, include "reason: ..."> |
| macOS notarization | <verified or not-applicable> | <notarization reference; for not-applicable, include "reason: ..."> |

## Manual gate results

Use `pass` only for a recorded run on the required physical host or provider. Use `not-applicable` or `not-required` only with an explicit `reason: ...` in the evidence cell. The owner must match a named owner in the owner register.

| Gate | Result | Evidence | Owner |
| --- | --- | --- | --- |
| Windows native hardware qualification | <pass, not-applicable, or not-required> | <run reference; for not-applicable or not-required, include "reason: ..."> | <named owner> |
| Linux native hardware qualification | <pass, not-applicable, or not-required> | <run reference; for not-applicable or not-required, include "reason: ..."> | <named owner> |
| macOS native hardware qualification | <pass, not-applicable, or not-required> | <run reference; for not-applicable or not-required, include "reason: ..."> | <named owner> |
| Provider/account gate | <pass, not-applicable, or not-required> | <run reference; for not-applicable or not-required, include "reason: ..."> | <named owner> |
| Distribution signing gate | <pass, not-applicable, or not-required> | <run reference; for not-applicable or not-required, include "reason: ..."> | <named owner> |

## Known limitations

- <limitation, unverified platform, or explicitly "None known at this commit: reason">.

## Approval

| Field | Value |
| --- | --- |
| Decision | <approved or withheld> |
| Approver | <named release owner> |
| Date | <YYYY-MM-DD> |
| Approval record | <URL or Jira comment reference; for withheld, "release hold in force; no approval requested"> |

## Check

Run from the repository root:

```sh
python scripts/check-release-evidence.py docs/release-evidence/<version>.md
```
