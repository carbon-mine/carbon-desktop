<!-- SPDX-License-Identifier: MPL-2.0 -->

# Diagnostics bundle export and redaction contract

Status: discovery / design contract. Authored 2 December 2026 under
[CDESK-59](https://carbonpanel.atlassian.net/browse/CDESK-59) as the discovery
slice for the support-diagnostics surface. It elaborates the contract already
recorded in [Support diagnostics and redacted export contract](../support-diagnostics.md)
(CDESK-52) and the privacy boundaries in [Retention and deletion](../retention.md).
This is a contract only: no ring buffer, live view, writer, upload path or live
crash capture is implemented by this document, and no build or native run is
claimed here.

## Purpose and hard boundaries

A support bundle is a user-created, opt-in file that lets a helper reproduce the
phase a launch failed in without receiving the player's private state. The
bundle is a projection of a **session-only, bounded diagnostics ring**, not a
dump of the application, its logs, its filesystem or the game process.

The bundle must never contain:

- Saves, packs, binaries, game files or raw store objects.
- Keyring / OS credential-store contents, vault internals, session secrets or
  private keys.
- Raw environment dumps, command lines, HTTP headers or signed URLs.
- Raw game-process stdout/stderr. Game output is a separate trust decision and
  is not an input to this bundle.
- Any upload, share or automatic issue attachment. There is no network egress
  in this contract; uploading requires separate consent and a separate ticket.

Default persistence is memory only. There is no default rotating file sink; a
file sink would need owner approval for its retention and location first.

## Diagnostics event model and bounded ring inclusion

The ring ingests only sanitised `DiagnosticEvent` values. Producers translate
existing redacted account, download, JVM, loader, isolation and storage signals
into a stable phase code at the trusted boundary, before the event reaches the
ring, the live view or an export.

```text
DiagnosticPhase ::= Account | Download | Jvm | Loader | Isolation | Storage | Unknown

DiagnosticEvent {
  ts_ms,
  phase,
  level,
  code,
  message_redacted,
  fields_redacted,
  run_id?,
  instance_id?
}
```

Inclusion rules:

1. **Sanitise before enqueue.** Adapters emit already-redacted messages and
   fields. The ring never accepts a raw string from a producer, a game process
   or a file read.
2. **Bound by count and bytes.** The ring is bounded by both entry count and
   accumulated byte size. Reaching either bound drops the oldest entries and
   increments a visible drop counter; entries are never silently overwritten.
3. **Truncate explicitly.** An oversized message is truncated with an explicit
   marker and still recorded. It is not dropped whole and never grows past the
   byte bound.
4. **Report the gap.** Drop and truncation counts are surfaced in the live view
   and written into the export manifest so a reader knows the window is partial.
5. **No file I/O on the UI thread.** GPUI drains small batches on a UI timer;
   no lock is held across rendering and no log file is tailed into the ring.
6. **Unmapped becomes `Unknown`.** A failure that cannot be mapped safely to a
   known phase is recorded as `Unknown` with redacted detail only, never as raw
   diagnostic text.

The ring is session-scoped: it ends with the process and is not carried between
launches or between app instances.

## Export bundle schema

The user chooses a destination through a native save dialog. The bundle is one
`.zip` with exactly three entries:

| Entry | Required contents |
| --- | --- |
| `manifest.json` | Schema id and version; app/build metadata; selected window metadata (start/end timestamps and event count); per-phase summary; configured entry/byte bounds; drop and truncation counts; redaction summary metadata; and the identifier/correlation-token policy actually applied. |
| `events.jsonl` | The selected redacted events, one JSON object per line, using the `DiagnosticEvent` shape above. No raw lines, no file attachments, no nested archives. |
| `redaction.md` | Human-readable record of what was masked or omitted and why, including username/path handling and whether a per-export correlation token was included. |

Schema invariants:

- `manifest.json` and `redaction.md` are generated from the same captured
  window as `events.jsonl`. There is no second read of the ring during write.
- Event count and total bundle size are bounded. Any truncation is declared in
  the manifest and visible in the preview before confirmation.
- Field names are stable across versions; a schema version bump is required for
  any added, removed or retyped field.
- No entry may reference an absolute path, an OS username, an account name or a
  provider identifier, including inside metadata or JSON keys.
- Identifiers are omitted by default. If linking events inside one bundle is
  necessary, the exporter may add a fresh per-export correlation token. It must
  be declared in the manifest and `redaction.md`, and must not be a raw account,
  run, instance or provider ID.

## Redaction rules

Redaction is deny-by-default and runs **twice**: at the producer boundary and
again at export. A value must be safe after both passes. Preview text is drawn
from the same redacted window as the final write, so what the user sees is what
gets written.

| Class | Rule |
| --- | --- |
| Secrets and tokens | Mask bearer/authorization headers, cookies, passwords, refresh/session secrets, API keys, access tokens and private-key blocks. No partial or prefix form of a token is kept. |
| URLs and signed material | Strip query strings and user-info from any URL; drop signed URLs and provider callback parameters entirely rather than rewriting them. |
| Usernames and accounts | Remove account usernames, display names, emails and raw account IDs. Remove the OS username too: `C:\Users\<name>\...` and `/home/<name>/...` become an app-owned relative label such as `<app-data>/...`. Never infer identity from an environment value. |
| Run and instance IDs | Omit raw run and instance UUIDs by default; use only a declared per-export correlation token when linking is required. |
| Paths | No absolute Windows or Unix paths, no drive-letter or home-directory prefixes, no user-owned directory names. Report app-owned roots and data classes, not real locations. |
| Servers and destinations | Remove server addresses, hostnames, invite codes and destination strings. A generic reason such as `unreachable` is sufficient. |
| Process and environment | Drop command lines, environment assignments and full argument vectors. Keep only a coarse phase/level/code. |
| Player data | No save names or save contents, no pack names or contents, no screenshots, no loaded mod lists. |

A redaction rule that cannot be applied with confidence fails closed: the field
is omitted, not passed through. Redaction is the responsibility of the trusted
backend/producer, not of the GPUI view; the view only renders already-redacted
events.

## User-consent boundaries

1. Export is explicit and opt-in. There is no background export, scheduled job
   or export triggered by a crash.
2. The user sees a preview first: entry list, redaction summary, event count,
   size and destination. Confirmation writes only after that preview.
3. Destination is chosen by the user in a native save dialog, never a hidden app
   directory. Symlink and reparse-point destinations are refused.
4. **Preview equals write.** The bundle is captured from one window. If new
   events arrive or the selection changes, confirmation is invalidated and a
   re-preview is required.
5. The writer writes to a same-directory temporary file and renames it into
   place. Cancellation writes nothing and leaves no temporary or partial
   archive.
6. The bundle stays on the user's machine. No automatic upload, ticket
   creation, sharing or telemetry is part of this contract.
7. An export is a user-created output and is treated as private data. It is not
   committed to Git, attached to CI evidence, or included in a screenshot or
   test fixture.

## Verification status

The checks below are separated by what they actually exercise. A passing unit
or synthetic check is evidence of the redaction logic on controlled input; it
is **not** evidence that a native OS crash path, a real game process, or a
provider/account failure produces a safe bundle. Those rows remain explicitly
unqualified.

| Check | Input and environment | Status |
| --- | --- | --- |
| Canary redaction, table-driven | Synthetic fixtures carrying `Authorization: Bearer <fake>`, fake email/username, UUID-like account/run/instance IDs, `C:\Users\<fake>` and `/home/<fake>` paths, a fake server address, `KEY=value` environment assignments and a fake private-key block. Assert no canary survives in events, preview, `events.jsonl` or `redaction.md`. | Automated (synthetic) |
| Username and home-path redaction | Synthetic Windows and Unix home layouts with a fabricated account name and display name. Assert output uses only app-owned relative labels and contains no OS username. | Automated (synthetic) |
| Ring entry/byte bounds, ordering and drop counter | Synthetic producers filling past both caps, including an oversized message. Assert oldest-first drop, accurate counters, explicit truncation marker and no panic. | Automated (synthetic) |
| Phase mapping and `Unknown` fallback | Fabricated phase signals and one unmappable failure. Assert stable codes/severities and no raw detail in `Unknown`. | Automated (synthetic) |
| Preview/write equality and destination safety | Controlled temp directory. Assert written entry set equals previewed set for one window, changed window invalidates confirmation, symlink/reparse destination refused, cancel leaves no temp file. | Automated (synthetic) |
| Live diagnostics view safety | Synthetic event stream driven through the GPUI view. Assert redacted text only, visible drop count, no raw path/token/account in accessibility labels, keyboard-only operation. | Automated (synthetic) |
| Native Windows / Linux / macOS crash or live-launch capture | Real OS crash and real protected-run failure on each supported OS/architecture; inspect the actual emitted bundle for secrets, usernames, paths and game output. | **Pending (Not Run)** |
| Real account, provider and entitled-session failure paths | Approved entitled test profile and live provider responses; verify no callback state, token, entitlement detail or username reaches the bundle. | **Pending (Not Run)** |
| Raw game-process stdout/stderr exclusion under a real launch | Native game run; confirm game output is not captured into the ring or bundle. | **Pending (Not Run)** |
| Native save-dialog destination and cancellation behavior | Packaged build on each target OS; confirm no partial archive, no reparse-point write and no hidden destination. | **Pending (Not Run)** |

No row above may be promoted from **Pending (Not Run)** on the strength of a
synthetic test, a WSL filesystem check, a docs review or a UI render. Promotion
requires a recorded native run with the build SHA, OS/architecture and sanitised
evidence, as described in [Build, run and review](../implementation.md). Until
then, support bundles are a designed contract with synthetic redaction coverage,
not a qualified native diagnostics capability.

## References

- [Support diagnostics and redacted export contract](../support-diagnostics.md)
- [Retention and deletion](../retention.md)
- [Export contract](../export.md)
- [Build, run and review](../implementation.md)
- [Launcher discovery and first-build handoff](README.md)
