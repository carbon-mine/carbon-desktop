# Support diagnostics and redacted export contract

This document is the docs/contract slice for [CDESK-52](https://carbonpanel.atlassian.net/browse/CDESK-52). It records the planned support-diagnostics contract grounded in Jira CDESK-52 comments `13035` and `13150` and the `origin/main` `6facc33` codebase anchors. It is a contract only: no diagnostics ring, live view, or export writer is implemented by this slice.

## Scope

The CDESK-52 contract covers:

- A trusted diagnostics event model with a bounded in-memory ring.
- Producer adapters that translate existing redacted account, download, JVM, loader, isolation, and storage signals into diagnostics events.
- A live diagnostics view that drains small batches on a UI timer.
- An opt-in redacted support export with preview before write and explicit confirmation.

Out of scope for this contract:

- Upload, sharing, issue creation, or telemetry. Any upload flow requires separate consent and a separate ticket.
- Raw game stdout/stderr capture. Game-process output is a separate trust decision.
- Persistent log files by default. The default is a session-only ring; a rotating file sink needs owner approval for retention and location.
- Changes to `RunPhase`/`RunOutcome` wire meaning; adapters map existing state, they do not redefine it.
- Saves, packs, binaries, keyring material, headers, environment dumps, or command lines in any diagnostics event or export bundle.

## Phase taxonomy

The diagnostics phase taxonomy is:

| Phase | Meaning | Existing anchors (`origin/main` 6facc33) |
| --- | --- | --- |
| `Account` | Authentication, entitlement, device, vault, or account-readiness blockers. | `crates/account/src/desktop.rs:551` reports fixed/redacted unavailable-play reasons; account tests assert redacted errors and no token/secret leakage (`crates/account/src/device_tests.rs:345`, `crates/account/src/desktop_tests.rs:78`). |
| `Download` | Game file, asset, library, or managed-download progress/failure. | `crates/gpui-launcher/src/data.rs:83` defines `Activity` and transfer progress updates (`:102`); vanilla/runtime download surfaces emit progress through shared crates. |
| `Jvm` | Managed or selected Java readiness, validation, preparation, and compatibility. | `crates/setup/src/lib.rs:96` builds setup reports with managed Java/runtime/client state; `crates/setup/src/lib.rs:121` inspects setup; Java preparation flows through `crates/setup/src/lib.rs:143`. |
| `Loader` | Loader/pack metadata or pending loader/files requirements. | Profile/pack metadata and pending loader/file surfaces are producer inputs; loader-specific failures map to this phase when they are distinct from download or setup. |
| `Isolation` | Protected run lifecycle, stop/drain, boundary, and terminal outcome. | `crates/session/src/lib.rs:103` defines `RunPhase`; `:128` defines `RunEnd`; `:168` defines `RunOutcome`; `:226`, `:250`, `:262`, `:279` expose active/inspect/subscribe/outcome/stop APIs. GPUI maps phases at `crates/gpui-launcher/src/main.rs:366` and terminal outcomes at `:378`. |
| `Storage` | Local storage, reservation, persistence, or export-destination safety checks. | Session reservation and pending-run records are redacted storage boundaries (`docs/session-reservation.md:1`, `:17`); export writers must also enforce destination safety. |
| `Unknown` | A redacted failure that cannot be mapped safely to a more specific phase. | Used only when taxonomy mapping is incomplete; it must not carry raw diagnostic detail. |

The isolation phase adapter maps existing session state; it does not replace `RunPhase` or `RunOutcome`. Those session types remain the source of truth for protected-run lifecycle meaning.

## Event model and bounded ring

The planned diagnostics model is:

```text
DiagnosticPhase::{Account, Download, Jvm, Loader, Isolation, Storage, Unknown}

DiagnosticEvent {
  ts_ms,
  phase,
  level,
  code,
  message_redacted,
  fields_redacted,
  run_id?,
  instance_id?,
}
```

The ring buffer is session-only and bounded by both entry count and byte count. When a bound is reached, it drops oldest entries and records a visible drop counter. Oversized messages are truncated with an explicit marker; they are never dropped silently. The UI and export manifest report drop/truncation metadata.

Producers emit sanitized events through a narrow callback/channel. Adapters sanitize at the boundary before data reaches the ring, UI, or export. GPUI drains small batches on a UI timer; no file I/O runs on the UI thread and no lock is held across rendering.

## Redaction posture

Redaction is deny-by-default. Diagnostics events, previews, and exports must never contain:

- Tokens, bearer/authorization headers, cookies, credentials, or private key material.
- Account names, emails, raw account IDs, raw run IDs, or raw instance IDs.
- Server addresses.
- Absolute Windows or Unix paths, environment values, command lines, or vault/session private internals.
- Save data, pack contents, binaries, or raw provider/vault/session internals.

Identifiers are omitted from the export by default. If a run needs linking inside one export, the exporter may include a per-export correlation token; that token must be documented in the manifest/redaction summary and must not be a raw account, run, or instance ID.

The redactor runs at the producer boundary and again during export. Preview text uses the same redacted event window as the final write.

## Export contract

Support export is explicit and opt-in. There is no background export and no upload flow.

### Zip layout

The export is a single user-chosen `.zip` containing:

| File | Purpose |
| --- | --- |
| `manifest.json` | Schema id, app/build metadata, selected window metadata, phase summary, bounds, drop/truncation counts, and redaction summary metadata. |
| `events.jsonl` | The selected redacted diagnostics events, one JSON object per line. |
| `redaction.md` | Human-readable summary of what was masked/omitted and why, including identifier handling and any per-export correlation token policy. |

### Preview, confirm, and write

- The user explicitly requests export.
- The UI shows a preview before write: contents, redaction summary, size/count, and destination.
- The user chooses the destination through a native save dialog. The destination is never a hidden app directory.
- Preview equals write: the bundle is generated from one captured window. If new events arrive or the selection changes, confirmation is invalidated and a re-preview is required.
- The writer writes to a same-directory temp file and renames into place. Cancel writes nothing and leaves no temp or partial archive behind.
- Export refuses symlink/reparse-point destinations.
- Bundle size and event count are bounded; truncation is explicit in `manifest.json` and visible in preview.

### Persistence and upload

- Session-only ring by default.
- No default file sink.
- No upload, share, or automatic issue attachment in this contract.

## Mandatory canary regression set

Any implementation that touches diagnostics collection, redaction, preview, or export must include a table-driven regression suite covering:

- **Canary redaction:** fixtures containing `Authorization: Bearer <fake>`, fake emails, UUID-like account/run/instance IDs, Windows and Unix absolute paths, a server address, an environment assignment, and a fake private key block. Assert none survive in events, preview text, `events.jsonl`, or `redaction.md`.
- **Ring bounds:** fill past entry and byte caps; assert ordering, drop-counter accuracy, and no panic on oversize messages.
- **Phase mapping:** account, download, JVM, loader, isolation, and storage failures map to stable phase codes/severities; unmapped failures become `Unknown` without raw detail.
- **Preview/write equality:** the written bundle entry set equals the previewed set for the same captured window; changing the window invalidates confirmation.
- **Truncation:** over-limit windows produce explicit truncation markers and bounded file size.
- **Destination safety:** symlink/reparse-point destinations are refused; cancel leaves no temp or partial archive.
- **UI safety:** live panel renders redacted events only; filters work; drop count is visible; accessibility labels contain no raw path, token, account, or server string; keyboard-only operation works.
- **Regression gate:** the canary/redaction suite runs on every PR that touches diagnostics or export.

## Verified anchors

The following anchors were inspected against `origin/main` `6facc33` for this contract slice:

- `crates/session/src/lib.rs:103` `RunPhase`
- `crates/session/src/lib.rs:128` `RunEnd`
- `crates/session/src/lib.rs:168` `RunOutcome`
- `crates/session/src/lib.rs:226` `active_runs`
- `crates/session/src/lib.rs:250` `subscribe`
- `crates/session/src/lib.rs:262` `outcome`
- `crates/session/src/lib.rs:279` `stop`
- `crates/setup/src/lib.rs:96` `report`
- `crates/setup/src/lib.rs:121` `inspect`
- `crates/setup/src/lib.rs:143` `prepare_managed_java`
- `crates/gpui-launcher/src/data.rs:83` `Activity`
- `crates/gpui-launcher/src/main.rs:366` `phase_label`
- `crates/gpui-launcher/src/main.rs:378` `end_label`
- `crates/gpui-launcher/src/view.rs:2334` `setup_diagnostics`
- `docs/session-reservation.md:1` protected sample reservation / redacted boundary context
- `docs/gpui.md:55` GPUI task/diagnostics surface description
