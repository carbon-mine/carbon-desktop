# Desktop usability review and repeat release regressions

Docs-only protocol and log structure for `CDESK-69`. This document defines how
Carbon Desktop records comparable owner walkthroughs across first play,
migration, update and recovery, and how standalone and managed qualification is
re-run when shared paths change. It is a usability and release-regression
record. It is not a feature design, not a release publication, and not a
substitute for the hardware, provider or signing gates in
[Release promotion gates](release-gates.md).

Reconciled against `origin/main` at `03bef540` with `CDESK-69` comment `13199`.
Sibling review inputs:
[Owner review](owner-review.md),
[GPUI parity matrix](gpui-parity.md),
[Release promotion gates](release-gates.md).

## Status vocabulary

Every walkthrough, regression or matrix cell uses one of these exact statuses:

| Status | Meaning |
| --- | --- |
| `Pending (Not Run)` | Required but not yet executed. No evidence exists. This is the default for every entry created by this slice. |
| `Passed` | Executed on a named build and host with evidence attached; all required steps and checks passed. |
| `Failed` | Executed and at least one required step or check failed. A follow-up ticket and reproduction notes are required. |
| `Partial` | Executed with some required steps passed and some missing, blocked or unverified. |
| `Blocked` | Cannot run because a prerequisite (build, hardware, provider, entitlement) is unavailable. |
| `Not applicable` | Explicitly out of scope for the recorded journey or platform claim. |

Unrun walkthroughs and regressions are recorded as `Pending (Not Run)`, never as
blank cells, implied passes, or omitted rows.

## Source anchors

Anchors cited by `CDESK-69` comment `13199` and reused by this protocol:

| Anchor | Why it matters |
| --- | --- |
| `docs/ci.md:34` | Baseline review: final diff, player-facing UI review, disposable library at wide and narrow sizes, layout hierarchy, spacing, typography, active and focus states, native dialogs, keyboard navigation, error recovery, light and dark, with build and surfaces recorded. |
| `docs/ci.md:36` | PR CI must never imply production gameplay qualification; hosted or virtual runs never replace physical hardware or provider gates. |
| `docs/gpui.md:93-106` | Existing evidence and remaining unverified areas that this review must not silently claim. |
| `docs/gpui-accessibility.md:28-34` | Open accessibility qualifications; Narrator, Orca speech and High Contrast remain separate qualifications. |
| `docs/discovery/README.md:41-53` | "Observed" applies only after running the cited release. |
| `docs/retention.md:22-45` | Preservation guarantees and explicit deletion modes that migration and recovery walks must not cross. |
| `design-system/README.md` | Visual and interaction conventions to review against. |
| `docs/owner-review.md` | Prior owner walkthrough wording and feedback baseline. |
| `docs/gpui-parity.md` | Flow-by-flow parity status and evidence rules; UI renders alone are never sufficient evidence. |

## Usability review protocol

A review pass is a dated, reproducible record. It is not a claim of
qualification by itself. Run it only with disposable fixtures and synthetic
inputs; never with personal libraries, credentials, saves or identifying
screenshots.

1. **Record build identity.** Commit SHA, branch, build command, artifact or
   executable hash, and the Rust/toolchain versions used. A review without an
   exact tested SHA is invalid.
2. **Choose the disposable library.** Use the seeded disposable library or a
   synthetic fixture. Confirm no personal data is present. Record the fixture
   revision.
3. **Select the journey.** One of First play, Migration, Update or Recovery
   (see acceptance matrix). Do not combine journeys in one record without
   naming each.
4. **Exercise at two sizes.** Wide and narrow window sizes, including the
   narrow library/detail return path.
5. **Exercise appearances.** Supported light and dark appearances where the
   change affects rendering.
6. **Exercise DPI.** `100%`, `125%`, `150%` and `200%` where the platform
   supports it.
7. **Keyboard-only pass.** Complete the journey without a pointer. Verify focus
   is visible, moves predictably, and is restored after dialogs, pickers and
   editors close.
8. **Error recovery pass.** Trigger or observe at least one recoverable error
   or empty state. Verify the message is actionable and state is preserved.
9. **Inspect native dialogs.** File pickers, message boxes and OS dialogs used
   by the journey; verify ownership, modality and return focus.
10. **Record surfaces actually inspected.** List every screen, panel, dialog and
    control touched. Anything not inspected is unverified, not passed.
11. **Record unverified items.** Hardware, provider, accessibility speech,
    high contrast, Wayland, installer and gameplay items that were not exercised
    must be named, not implied.
12. **Attach synthetic evidence only.** Screenshots, logs, UIA/AT-SPI dumps and
    script outputs from disposable runs. No personal data or identifying
    captures.
13. **File the record.** Use the evidence record template and append to the log
    (see log structure). A failed or partial record still feeds the next pass.

## Evidence record template

Copy this block for each run. Leave fields as `Pending (Not Run)` only when the
run has not happened; once a run starts, fill every field or mark it
`Blocked`/`Partial`.

```markdown
### Evidence record

- Record ID: `UR-YYYYMMDD-NN`
- Date (UTC):
- Reviewer / host:
- Journey / check:
- Build: commit SHA, branch, build command, artifact or executable hash
- Platform: OS, architecture, desktop/compositor, Java/game versions if used
- Display: sizes, DPI, appearance(s)
- Surfaces inspected:
- Steps executed:
- Keyboard/focus observations:
- Error recovery observations:
- Result: `Pending (Not Run)` | `Passed` | `Failed` | `Partial` | `Blocked` | `Not applicable`
- Evidence (synthetic only): captures, logs, script outputs, artifact paths
- Unverified:
- Follow-up ticket:
```

## Acceptance matrix

From `CDESK-69` comment `13199`. Each journey must be recorded separately for
standalone and managed qualification where applicable. All entries are
`Pending (Not Run)` in this slice.

| Journey | Must cover | Status |
| --- | --- | --- |
| First play | Create or select a profile, review readiness states, first failure messages | `Pending (Not Run)` |
| Migration | Existing profile and saved settings survive an update | `Pending (Not Run)` |
| Update | Interrupted update, retry and rollback as a user experiences them | `Pending (Not Run)` |
| Recovery | Repair and restore paths, with player data preserved | `Pending (Not Run)` |

### Cross-cutting requirements

| Requirement | Status |
| --- | --- |
| Keyboard-only completion of every journey | `Pending (Not Run)` |
| Focus visible and restored after dialogs, pickers and editors | `Pending (Not Run)` |
| Error recovery with preserved state | `Pending (Not Run)` |
| Light and dark appearances | `Pending (Not Run)` |
| DPI `100%`, `125%`, `150%`, `200%` | `Pending (Not Run)` |
| Native dialogs owned and returning focus | `Pending (Not Run)` |
| Wide and narrow window sizes | `Pending (Not Run)` |

## Standalone and managed qualification

- **Standalone matrix:** review using a locally available or offline-prepared
  Java/game setup, without managed download. Exercises profile creation,
  review, readiness and recovery on an already-prepared host.
- **Managed matrix:** review using managed JDK and game-file preparation,
  including download, verification, cache reuse and failure/retry paths.

A shared-path change resets both matrices for the affected journeys to
`Pending (Not Run)` until they are re-run. A green hosted or virtual run is
build, test and lint evidence only; it never replaces either matrix.

## Trigger rule: shared paths that force a re-run

The trigger condition is the operative part of `CDESK-69`: a shared-path
change, not a calendar, decides when the matrices are repeated. If a pull
request touches any path in the table below, the named matrices are reset to
`Pending (Not Run)` and must be re-run before the affected release claim is
made. Record the triggering PR and SHA in the log.

| Changed shared path | Matrices reset | Owning placeholder |
| --- | --- | --- |
| `crates/profiles/**` | First play, Migration, Recovery (standalone + managed) | profiles owner |
| `crates/pack/**` | First play, Migration, Update (standalone + managed) | pack owner |
| `crates/setup/**` | Review/Prepare, Update, managed matrix | setup owner |
| `crates/vanilla/**` | Review/Prepare, managed matrix | vanilla owner |
| `crates/runtime/**` | Review/Prepare, Update, managed matrix | runtime owner |
| `crates/store/**` | Review/Prepare, Recovery, managed matrix | store owner |
| `crates/account/**` | First play, account flows, managed matrix | account owner |
| `crates/session/**` | Launch/Sample, Recovery, managed matrix | session owner |
| `crates/gpui-launcher/**` | All journeys and cross-cutting | GPUI owner |
| `design-system/**` | All visual cross-cutting checks | design owner |
| `scripts/check-gpui-uia.ps1`, `scripts/check-gpui-atspi.py` | Automation smoke only; never a substitute for the manual checklist | CI owner |
| `Cargo.lock` or dependency manifests | All matrices | engineering owner |
| `docs/gpui.md`, `docs/gpui-parity.md`, `docs/gpui-accessibility.md` | Evidence claims and parity status | docs owner |

Paths not listed above do not by themselves reset the matrices, but a PR that
changes player-facing behavior still requires the UI and interaction review in
`docs/ci.md:34`.

## Automation aids

Reuse the existing scripts for repeatable smoke. Keep the manual checklist
authoritative for usability; automation is supporting evidence only.

- Windows UIA smoke: `scripts/check-gpui-uia.ps1`
- Linux AT-SPI smoke: `scripts/check-gpui-atspi.py`
- Comparison review entry point: `cargo run --locked -p carbon-desktop-gpui -- --comparison-review`
- Accessibility qualifications for Narrator, Orca speech and High Contrast remain
  separate and are not closed by these scripts.

## Known repeat regressions

Repeat regressions that must be re-checked on shared-path changes. Status is
`Pending (Not Run)` until executed on a named build. Owning tickets are the
current best attribution; update them if a ticket split occurs.

| ID | Regression to repeat | Owning ticket | Last result | Notes |
| --- | --- | --- | --- | --- |
| `RR-01` | Sustained responsiveness under active download: first-key, scroll, cancel and progress updates | `CDESK-63` | `Pending (Not Run)` | Progress visuals alone are not evidence. |
| `RR-02` | Create, clone, validation failures and post-create selection/persistence | `CDESK-60` | `Pending (Not Run)` | Needs flow-by-flow evidence, not UI render alone. |
| `RR-03` | `.mrpack` review/import confirmation, retry and unsupported cases | `CDESK-42` | `Pending (Not Run)` | Remote dependency resolution remains constrained. |
| `RR-04` | Review/prepare, managed JDK and game-file verification, prepare-from-cache | `CDESK-59` | `Pending (Not Run)` | Offline and host coverage required. |
| `RR-05` | Cancellation acknowledgment and terminal state for every long-running flow | `CDESK-63` | `Pending (Not Run)` | Per-flow matrix required. |
| `RR-06` | Retry taxonomy: retryable failures, surfaced retry, no duplicate or corrupt state | `CDESK-69` | `Pending (Not Run)` | UI button presence is insufficient. |
| `RR-07` | Error-state inventory with recovery, redaction and preserved state | `CDESK-69` | `Pending (Not Run)` | Flow-by-flow enumeration required. |
| `RR-08` | Migration: existing profile and saved settings survive an update | `CDESK-48` | `Pending (Not Run)` | Must respect retention preservation guarantees. |
| `RR-09` | Interrupted update, retry and rollback as experienced by the user | `CDESK-48` | `Pending (Not Run)` | Includes rollback safety and save preservation. |
| `RR-10` | Recovery: repair and restore paths with player data preserved | `CDESK-31` | `Pending (Not Run)` | Retention deletion modes must not be crossed. |
| `RR-11` | Keyboard-only traversal, focus restoration after pickers and dialogs | `CDESK-62` | `Pending (Not Run)` | Narrator/Orca/High Contrast remain separate. |
| `RR-12` | Light and dark appearances at wide and narrow sizes | `CDESK-69` | `Pending (Not Run)` | Representative synthetic captures only. |
| `RR-13` | DPI `100%`, `125%`, `150%`, `200%` layout and focus | `CDESK-69` | `Pending (Not Run)` | Platform support varies. |
| `RR-14` | Account dev-simulation states separated from live provider qualification | `CDESK-59` | `Pending (Not Run)` | Live Microsoft/provider claims require separate evidence. |

No regression in this table has been run in this slice; all are
`Pending (Not Run)`.

## Log structure

Append one row per executed review or regression. Keep the table sorted by date.
Do not delete or rewrite prior rows; supersede them with a new row and a
cross-reference. A row is valid only when it names the tested build SHA and the
surfaces actually inspected.

| Record ID | Date (UTC) | Build SHA | Journey / check | Platform / DPI / appearance | Result | Evidence | Unverified |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `UR-TEMPLATE` | (none yet) | (none yet) | Template row | (none) | `Pending (Not Run)` | None | All |

No review has been run in this slice. The first real run replaces the template
row with a dated record and moves the template to the evidence record template
section above. Each record must name the build SHA, the surfaces inspected, and
anything left unverified, per `docs/ci.md:34`.

## Safety and privacy

- Use disposable fixtures and synthetic inputs only. No personal libraries,
  credentials, saves, settings or identifying screenshots.
- Regression sign-off feeds release promotion but does not replace a required
  manual gate.
- A green hosted or virtual run is build, test and lint evidence only.
- Usability records never claim production gameplay qualification, signed
  distribution or release readiness.
- Migration and recovery walks must preserve player data and must not cross the
  deletion boundaries in [Retention](retention.md).

## Relationship to release promotion

This log is an input to the release promotion record described in
[Release promotion gates](release-gates.md). It supplies usability evidence for
the tested commit SHA but does not satisfy hardware, provider, signing or
asset/license gates. Release publication remains a separate owner-approved
decision.
