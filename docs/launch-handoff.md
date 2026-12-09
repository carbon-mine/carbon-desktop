# Prepared launch handoff

Contract for CDESK-23 S23-2a, written against `origin/main` at `07345b6`; the
current text was re-verified against `origin/main` at `9c42114` (2026-12-09);
several statements below were already stale at that commit and were corrected
on 9 December 2026.
Status: **Proposed; implementation landed ahead of ratification**. This
document defines the value that will cross from planning to execution through
the merged launch composer. S23-2b landed that value in #277: the composer now
constructs the handoff inside admission and consumes it there
(`crates/play/src/lib.rs:298-311`), and `LaunchCommand::into_spec` is the
consume API (`crates/play/src/lib.rs:384-419`). The realized spec is dropped
at the seam (`crates/play/src/lib.rs:311`), and the native runner consumes
`java_major` and the per-run scratch path
(`crates/session/src/reservation.rs:686-690`); it still consumes no grant
set. The earlier draft's owned `PreparedLaunch` is retired; the contract value
is `LaunchCommand`, realized and consumed inside admission. The decision and
its rationale are in [ADR 0007](adr/0007-prepared-launch-handoff.md). Final
ratification is the S23-3 record at the end of this document; owner
ratification of ADR 0007 is still pending.

## Scope

In scope: the composer seam, the ownership and lifetime of the handoff value,
its field set, the requested/authorized grant split, the refusal mapping,
redaction rules and verification gates.

Out of scope: argument policy and JVM tuning beyond the token rules in the
Arguments section, including the policy for native-loading flags;
the Linux and macOS runners; egress enforcement (S23-4); per-version launch
profiles; entitlement purchase; crash reporting; and the one recorded real
launch, which stays a CDESK-22 acceptance item. A synthetic fixture and a fake
JVM are sufficient for every gate below.

## The merged seam

`carbon-play` is the composer. It is the only crate that knows the account,
vanilla, runtime and session vocabularies at once
(`crates/play/src/lib.rs:1-10`). The public entry point is
`PlaySession::begin`; no GPUI surface calls it yet.

```text
PlaySession::begin
  └─ carbon-play Composer::begin
       Environment::lease             verified view + RuntimeLease
       Environment::grant_available   refuse before preparation without reviewed evidence
       SessionBackend::prepare        Reservation: protected-state claim, no process
       Environment::installation      Installation from lease, private saves and network
       Accounts::prepare_launch       LaunchDecision for one Installation
       accounts.with_launch_authority(decision, Some(&installation), || {
           PlannedLaunch<'a>::recheck account reference, activation, view, runtime
           reservation.start(LaunchRequest::new(runtime_major, requested_grants, scratch))
       })
```

Who produces what:

- **GPUI** presents the Play action and displays the typed refusal. It never
  holds a decision, a grant, a secret or a command.
- **`carbon-play`** leases the verified view and runtime, claims the reservation
  through `SessionBackend::prepare`, requests the typed decision, and realizes
  the launch command. It never mints account evidence and never constructs an
  offline egress claim (`crates/play/src/lib.rs:1-10`).
- **`carbon-vanilla`** produces a borrowed `LaunchPlan<'a>` from the leased view
  and runtime. It has no execution or authorization API
  (`crates/vanilla/src/game/launch.rs:121-132`).
- **`carbon-account`** is the only launch authority. `prepare_launch` issues a
  single-use, process-local `LaunchDecision` bound to one `Installation`.
  `with_launch_authority` runs the final bounded admission under the account
  state lock; the runner must already hold the exact protected installation
  lease, and blocking work, downloads, reentrant account calls and IPC stay
  outside the callback (`crates/account/src/desktop.rs:600-622`).
- **`carbon-session`** owns `Reservation::prepare` and
  `Reservation::start(self, request: LaunchRequest)`. Its request deliberately
  carries no executable or command
  (`crates/session/src/reservation.rs:498-501`), and its grant roots and
  per-run scratch path are carried fields
  (`crates/session/src/reservation.rs:503-507`).

The reservation is prepared by `SessionBackend::prepare` and belongs to the
admission scope. Merged code claims it immediately before the closure and moves
it in (`crates/play/src/lib.rs:725-732, 766-772`); `start` is legal only inside
that closure, releases the prepared claim and re-acquires it through the
existing admission path (`crates/session/src/reservation.rs:662-703`), and no
claim outlives the admission that authorizes it. Moving
`prepare` itself inside the closure also satisfies the contract but is not
required, because it would hold the account lock across filesystem work. No
host-owned value carries the claim.

`LaunchRequest` is the admissible shape, not the realized command: it carries
`java_major`, the requested grant roots and the per-run scratch path
(`crates/session/src/reservation.rs:503-506`). `LaunchCommand` is the contract
value defined below. It is realized inside admission from the rechecked plan
and consumed there; it is never carried out of the composer. S23-2b wired the
adapter in #277: admission realizes the `LaunchCommand`, consumes it through
`into_spec`, and hands only the `LaunchRequest` across the seam
(`crates/play/src/lib.rs:298-311, 384-419`). The native host still refuses
before preparation, because no reviewed activation, private-save or egress
producer exists in this slice: `Environment::grant_available` runs before
`SessionBackend::prepare` (`crates/play/src/lib.rs:725-732`), and both it and
`Environment::installation` fail closed with `PlayBlocker::IsolationRequired`
through `unreviewed_installation` (`crates/play/src/lib.rs:681-701`,
`crates/account/src/play.rs:256-258, 267-269`). The fixed fixture run
reached through `carbon-session` remains the only process-starting path.

## Lifetime and consumption

`PlannedLaunch<'a>` borrows its leases on purpose, like `LaunchPlan<'a>`, so the
composer cannot recheck against released inputs
(`crates/play/src/lib.rs:255-266`). The recheck happens inside
`with_launch_authority`, immediately before `reservation.start`, under the
account lock and the per-instance run serialization. A stale plan is dropped
there without spawning anything.

The contract therefore does not hand an owned snapshot to another thread or
crate. It defines one consume API:

```rust
// crates/play — illustrative shape, not existing code
impl LaunchCommand {
    /// The only way to read the launch. The command cannot be reused.
    pub fn into_parts(
        self,
    ) -> (
        LeasedExecutable,
        Vec<LaunchToken>,
        LeasedDirectory,
        LaunchEnvironment,
        RequestedGrants,
        LaunchBinding,
    );
}
```

There are no owned accessors, no `Clone`, no `Serialize` and no public
constructor. `into_parts` consumes the command at the gate; the recheck has
already run in the same admission closure, and the runner rechecks the live
lease, paths and grants again before spawn. If an implementation needs a
convenience form for a fake JVM, it adds `into_command` for tests only, inside
the crate.

## Value contract

```rust
// crates/play — illustrative shape, not existing code
pub struct LaunchCommand {
    executable: LeasedExecutable,
    argv: Vec<LaunchToken>,
    working_directory: LeasedDirectory,
    environment: LaunchEnvironment,
    requested_grants: RequestedGrants,
    binding: LaunchBinding,
}

pub struct LaunchToken {
    value: TokenValue,
    class: TokenClass,
}

pub enum TokenValue {
    Text(OsString),
    Path(LeasedPath),
    Secret(LaunchSecret),
}

pub enum TokenClass { Plain, Path, Secret }

/// A slot, never a value. There is no plaintext constructor and no variant
/// that can hold a resolved credential.
pub struct LaunchSecret {
    slot: IdentitySlot,
}

pub struct LaunchBinding {
    instance: Uuid,
    version: String,
    activation: [u8; 32],
    mode: LaunchMode,
    policy: [u8; 32],
    /// Non-secret revision counter; the registration id is bound separately.
    account_revision: u64,
    installation: [u8; 32],
    runtime_major: u16,
    runtime_sha256: [u8; 32],
}
```

| Field | Invariant |
| --- | --- |
| `executable` | Absolute; lossless on Windows; inside the runtime root the live lease covers; major and archive SHA-256 match `LaunchBinding`; no reparse point on the path |
| `argv` | Non-empty; exactly one token equal to `net.minecraft.client.main.Main`; no empty tokens; no NUL; every `Secret` token is a slot, never a value |
| `working_directory` | Absolute; equals `<instance>/game`; exists; writable under the authorized grant; not a reparse point; not the instance root |
| `environment` | Keys unique case-insensitively, ASCII identifier shape, all on the allowlist; no key inherited implicitly; no secret value type |
| `requested_grants` | Every root absolute and enumerated; no duplicates; read set covers the executable, main class, libraries and assets; write set covers `game/` and one per-run scratch; network is `Denied` unless a reviewed boundary authorizes more |
| `binding` | Digests and non-secret revisions only, including the non-secret `account_revision`; no account UUID, player name, registration id or access token |

Deliberately absent: session token, player name, player UUID, account UUID,
registration id, e-mail, refresh token, launcher version string, raw override
arguments from any UI, and any handler or closure.

`LaunchSecret` resolves at one point only: inside admission, after the recheck,
immediately before the process is built. The account service supplies the value
for that slot; the runner writes it into the `Command` and leaves no copy in
`LaunchCommand`. A token stream that still contains a slot at spawn time is a
refusal, not a placeholder.

`Path` tokens are not trusted because they were checked at build time. Each one
carries the root it was authorized under; the runner re-resolves it and
rechecks containment at every gate that can touch the filesystem. On Windows a
junction or symlink swapped after planning is otherwise invisible.

### Arguments

Tokens are built from the resolved manifest, not from text:

- `JvmArgument::Value` becomes one `Plain` or `Path` token, unchanged.
- `JvmArgument::ReadOnlyNativeSearch` becomes one `Path` token,
  `-Djava.library.path=<runtime>/<subdir>`.
- `JvmArgument::UnresolvedNativeExtraction` must be resolved by host native
  preparation into a per-run scratch root and a `Path` token. A property whose
  value is still unresolved refuses the build; it is never passed as a
  placeholder.
- `GameArgument::GameDirectory` and `GameArgument::AssetsDirectory` become
  `Path` tokens pointing at the leased directories.
- `GameArgument::Identity(slot)` becomes a `Secret` token. The builder accepts
  the slot, not a string, so no caller can pre-fill a token.

Execution calls `Command::new(executable)` and appends tokens one at a time. It
must not build a string, call a shell, use `cmd /C`, re-quote, or split on
whitespace. The guarantee is one argv element per token after the operating
system's own quoting: Windows passes UTF-16 and re-quotes elements containing
quotes or trailing backslashes under MSVC rules, so "byte-for-byte" is not a
claim this contract makes. A token such as `a & calc.exe` arrives as one
argument.

### Environment allowlist

Execution starts from `env_clear()` and sets exactly these keys. "No implicit
inheritance" is the accurate statement: the values below are still host-derived,
and Windows treats key names case-insensitively.

| Key | Value source | Why it is allowed |
| --- | --- | --- |
| `SystemRoot`, `windir`, `SystemDrive` | host OS, absolute | JVM and native loader initialization |
| `ComSpec` | host OS, absolute | some native code locates it; never used with a shell by the runner |
| `TEMP`, `TMP` | per-run scratch | JVM and crash-handler writes stay inside the run |
| `PATH` | `<runtime>/bin` + `<SystemRoot>/System32` only | DLL and helper resolution without user directories |
| `JAVA_HOME` | runtime root | JVM self-location; absolute under the lease |
| `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `HOME` | per-run private profile dir | keeps game and JVM writes out of the real profile |
| `NUMBER_OF_PROCESSORS`, `PROCESSOR_ARCHITECTURE` | host OS | JVM sizing and platform detection |

Denied by construction and asserted in tests: `JAVA_TOOL_OPTIONS`,
`_JAVA_OPTIONS`, `JDK_JAVA_OPTIONS`, `CLASSPATH`, `MODULE_PATH`, host `PATH`,
host `JAVA_HOME`, `LD_PRELOAD`, `DYLD_*`, `MALLOC_*`, `HTTP_PROXY`,
`HTTPS_PROXY`, `NO_PROXY`, `ALL_PROXY`, and every `CARBON_*` variable. An
internal marker must never be a way to influence a child.

`ComSpec` and a `PATH` containing `System32` remain residual exposure: the child
can start system tools even though the runner never uses a shell. Removing
either is an open decision, not a current guarantee.

### Grants: requested and authorized

Two sets exist, and they are not the same value:

- **Requested roots** are declared by the composer in `LaunchRequest` and
  carried in `LaunchCommand.requested_grants`; the plan does not construct the
  request (`crates/play/src/lib.rs:304-308`). They say what the launch needs.
- **Authorized roots** are derived at admission from the `Installation` grant
  and the reservation's live private-save and network observations. They say
  what the account service and protected state actually allow.

Admission authorizes; the runner narrows. The runner intersects the requested
set with the authorized set and refuses if the result does not cover the
launch's minimum. Neither the planner nor the UI can widen the set after the
decision, and the gate recomputes the minimum rather than trusting the value.
Today `LaunchRequest` carries the requested grant roots (since #277) and,
since #280, the lease-derived per-run scratch path
(`crates/session/src/reservation.rs:503-507`); what remains a contract
requirement for S22-1 is the runner-side intersection with the authorized set,
which no runner performs yet.

| Category | Roots | Mode |
| --- | --- | --- |
| read | runtime tree (`bin`, `conf`, `lib`, `legal`) | read-only, plus execute on Java |
| read | `<instance>/content/versions/<version>/` | read-only |
| read | `<instance>/content/libraries/`, `content/assets/` | read-only |
| read/write | `<instance>/game/` | player saves, options, logs the game owns |
| read/write | `<instance>/.carbon-runs/<run>/` | per-run natives, logs, profile redirects, temp |
| none | instance root, `content/`, app config, user home, other instances | denied |

`content/natives/` stays empty by design (`docs/vanilla.md`); the runner supplies
private writable native scratch, and that scratch is per run so two runs cannot
swap a loaded DLL. Grants are enumerated roots, not globs: a recursive "allow
everything under the instance" grant is a refusal.

### Network

`NetworkBoundaryReport` has two states in merged code:
`OfflineEgressDenied` and `Unverified`
(`crates/session/src/reservation.rs:436-444`). The native session always reports
`Unverified` until S2 witnesses the platform guard, so the production composer
refuses to grant a launch (`crates/play/src/lib.rs:8-10`).

- `OfflineEgressDenied` maps to `Denied`.
- `Unverified` maps to `Denied`; an unverified boundary never launches.
- `ProviderScoped` is a future state and is not grantable until S23-4 records
  platform evidence for enforcement.

`Denied` is a declaration, not an enforcement. A Windows job object constrains
processes and handles, not sockets, and no gate in this contract proves that the
child cannot open one. JVM or game code, or a `-D` proxy setting, can still
attempt egress. Treat `Denied` as unenforced until S23-4 qualifies a mechanism;
do not cite it as network isolation.

## Safety boundaries and non-claims

What exists today, and what it does not cover:

| Mechanism | Enforced now | Not covered |
| --- | --- | --- |
| Windows job object | sample-fixture process-tree containment: one process, kill-on-last-close, observed refusals | file opens, child-spawned system tools, network |
| Protected-state lease | exclusive ownership of the sample instance state; private save directory verification | other instances, user home, app configuration |
| Grant list | declarative roots checked by Carbon before spawn | OS ACLs: the launch runner applies no AppContainer or restricted token, so its child would run as the user; the sample fixture child does run in an AppContainer plus a job object (`crates/session/src/windows/sandbox.rs:404-424`) |
| Network boundary | composer refuses `Unverified` | egress filtering; `Denied` has no OS mechanism |
| Off-Windows builds | `Reservation::prepare` refuses before touching the filesystem; Linux preflight validates Bubblewrap host facts | no macOS containment; the Linux seam is not wired to the composer |

Pack-controlled JVM arguments are the largest open gap. `JvmArgument::Value` is
passed through unchanged, so a pack can add `-agentpath:`, `-javaagent:` or
`-Xbootclasspath/a:` pointing into write-granted `game/` or per-run scratch and
load native code. Grants constrain paths, not code loading. Argument policy is
out of scope for S23, which means a reviewed pack launch must not be claimed as
safe until that policy exists. Name and decide it before adoption; do not treat
the grant list as a code-loading boundary.

## Refusal surface

The merged composer reports failures through `PlayError`
(`crates/play/src/lib.rs:21-45`). `PlayBlocker` carries no `PREPARED-*` codes;
the seam's `LaunchSpecError::code` (`crates/session/src/launch.rs:148-165`)
provides the earlier-draft labels for its eight refusals.

| Merged surface | Raised when | Earlier draft label |
| --- | --- | --- |
| `PlayError::Denied(PlayBlocker::InstallationRequired)` | failed verified view lease (`crates/play/src/lib.rs:670-671`) | `PREPARED-AUTHORITY-ABSENT` |
| `PlayError::Denied(PlayBlocker::EvidenceExpired)` | decision expired | `PREPARED-DECISION-EXPIRED` |
| `PlayError::Denied(PlayBlocker::EvidenceMismatch)` | grant or evidence bound to another account or instance | `PREPARED-BINDING-MISMATCH` |
| `PlayError::Denied(PlayBlocker::LaunchStateChanged)` | account or installed view changed after the decision | `PREPARED-BINDING-STALE` |
| `PlayError::Denied(PlayBlocker::PrivateSavesRequired)` | private saves not verified | `PREPARED-GRANT-REJECTED` |
| `PlayError::Denied(PlayBlocker::IsolationRequired)` | unreviewed installation or egress evidence; fixture host; required boundary not established | `PREPARED-AUTHORITY-ABSENT` |
| `PlayError::Denied(PlayBlocker::SimulationUnavailable)` | synthetic developer account | `PREPARED-LAUNCH-DISABLED` |
| `PlayError::Plan(PlanError::GenerationChanged)` | installed view changed between plan and admission | `PREPARED-BINDING-STALE` |
| `PlayError::Plan(PlanError::ContentChanged)` | view no longer verifies for launch | `PREPARED-WORKDIR-UNSAFE` |
| `PlayError::Plan(PlanError::RuntimeChanged)` | runtime lease changed or is unusable | `PREPARED-RUNTIME-STALE` |
| `PlayError::Runtime(_)` | verified runtime lease could not be acquired | `PREPARED-EXECUTABLE-UNSAFE` |
| `PlayError::Session(_)` | reservation prepare, cancellation or spawn failure | `PREPARED-*` has no equivalent |
| `PlayError::Spec(LaunchSpecError)` | `into_spec` rejects the realized launch (`crates/play/src/lib.rs:311`); eight variants at `crates/session/src/launch.rs:128-146` | `LaunchSpecError::code` labels (`crates/session/src/launch.rs:148-165`) |
| compile-time move | second `start` with the same command | `PREPARED-ALREADY-CONSUMED` |

The `PREPARED-*` column is a mapping for readers of the earlier draft, not a
taxonomy to log. Messages come from `PlayBlocker`'s fixed strings or from the
originating error; they never interpolate a path or an OS error. A contended
claim has no dedicated `PlayBlocker` yet; `SessionError` carries it. S22-1 must
either name it or document the reuse before a UI depends on the text.

## Redaction matrix

| Value class | Debug/Display | Internal log | UI summary | Support bundle | Refusal message | Child env |
| --- | --- | --- | --- | --- | --- | --- |
| executable path | label | label | no | no | no | n/a |
| argv `Plain`/`Path` | class only | class + option name | no | no | no | n/a |
| argv `Secret` | absent | absent | absent | absent | absent | only to child |
| working directory | label | label | no | no | no | not exposed |
| env keys | keys only | keys only | no | keys only | no | keys set |
| env values | absent | absent | absent | absent | absent | n/a |
| grants | category + count | category + count | no | counts | no | n/a |
| instance UUID | allowed | allowed | allowed | allowed | no | no |
| activation/policy digest | allowed | allowed | no | allowed | no | no |
| account revision | allowed | allowed | no | allowed | no | no |
| version | validated identifier | validated identifier | allowed | allowed | no | no |
| account UUID, email, tokens | never stored | no | no | no | no | no |

A hand-written `Debug` is checked against this matrix by a test with a synthetic
secret. The version string is pack-controlled: render it only after the planner
has validated its identifier shape, otherwise render `<version>`. `io::Error`
is converted to a category (`Unavailable`, `Denied`, `Changed`) before
formatting, because Windows error text can contain a path. The child never
receives an argument or variable that the runner did not admit through this
contract. Secret buffers are dropped after spawn; `OsString` is not zeroized, so
do not claim a memory wipe.

## Consumer and producer obligations

Consumer (`carbon-play` adapter, S23-2b, feeding the `carbon-session` seam from
S22-1):

- consume `LaunchCommand` only through `into_parts` or the equivalent
  `start`-scoped seam; expose no owned accessor;
- `env_clear()` then set the allowlist exactly once;
- spawn with an argument vector, never a shell string;
- intersect requested and authorized grants before spawn and never widen them
  at runtime;
- re-resolve every `Path` token and recheck its root at each gate;
- recheck private-save ownership and the network boundary at the gate, not
  only when the installation grant is built;
- refuse, never repair: no path rewriting, no "use a temp dir instead", no
  argument filtering;
- report the typed `PlayError` and release the claim on every failure path;
- keep `RunPhase::Starting` unreachable until the gate passes.

Producer (`carbon-play`, S23-2b):

- realize `LaunchCommand` only inside `with_launch_authority`, after the
  account decision and installation grant exist;
- only produce from a `LaunchPlan` that passed `recheck` in that same closure;
- resolve identity slots through the admission, never from UI text;
- reject empty argv, relative paths, unresolved native properties and a
  working directory other than `game/`;
- keep the plan's borrowed leases out of any escaped value and move ownership
  only into the gate;
- never log the arguments it has just built.

## Verification gates

| Gate | Fixture | Assertion | Slice |
| --- | --- | --- | --- |
| G1 runner disabled | counting fake spawner | zero spawn attempts; no run directory, job name or `RunPhase` change | S22-1 |
| G2 admission absent or stale | fake JVM | typed `Denied`/`Plan` refusal; zero attempts | S22-1 |
| G3 argv fidelity | fake JVM prints length-prefixed elements | element count and contents equal the built tokens before OS quoting, including spaces, quotes, `%VAR%`, `&`, newline and non-ASCII | S22-1 |
| G4 environment | fake JVM prints its full environment | key set equals the allowlist case-insensitively; denied keys absent | S22-1 |
| G5 write isolation | synthetic instance snapshot | only `game/` and `.carbon-runs/<run>/` change; `content/` unchanged | S22-1 |
| G6 executable lease | replace the fake `java.exe` after prepare | `RuntimeChanged` or `Runtime` refusal; zero attempts | S23-2b |
| G7 stale binding | mutate activation, account revision or policy digest | `Denied(LaunchStateChanged)`, `Denied(EvidenceMismatch)` or `Plan(GenerationChanged)`; zero attempts | S22-1 |
| G8 redaction | synthetic secret token | secret and host paths absent from logs, `Debug` and support bundle | S23-2b |
| G9 abandon | drop a reservation and its command | claim released, next prepare succeeds with a new run id | S23-2b |
| G10 native scratch | fake JVM writes next to its library path | scratch exists per run, starts empty, is removed after; `content/natives/` untouched | S23-2b |
| G11 single consumption | compile-fail test | second `into_parts`/`start` with the same value does not compile | S22-1 |
| G12 unsupported host | off-Windows x64 build | composer refuses before touching the filesystem | S22-1 |
| G13 live private-save and network facts | flip save ownership or boundary after prepare | gate refuses; zero attempts | S22-1 |
| G14 path recheck | swap a junction or symlink after the command is built | gate refuses; zero attempts | S23-2b |

Every gate uses synthetic inputs. They do not establish that
Minecraft starts, that the account service issues production decisions, that a
pack cannot load native code, or that egress is filtered; those remain CDESK-22
acceptance and S23-4 qualification items. WSL filesystem checks are not evidence
for any gate.

## Sequencing

S22-1 defines the `LaunchSpec` consumer seam in `carbon-session`. S23-2b
implements the `carbon-play` adapter that realizes and consumes `LaunchCommand`
before calling that seam. S23-3 records the adoption decision after both land.
Gates in S22-1 are not "adoption before ratification"; they are the
consumer-side tests that make ratification meaningful.

## Open questions

- Whether to remove `ComSpec` and `System32` from `PATH`, and what breaks in
  native loading if either is removed.
- The policy for pack-supplied native-loading arguments (`-agentpath:`,
  `-javaagent:`, `-Xbootclasspath/a:`); out of scope for S23, required before
  a reviewed pack launch.
- The Windows filesystem containment mechanism (AppContainer, restricted token
  or ACL) and therefore whether grants become enforcement or stay declarative.
- The Windows egress mechanism (AppContainer, WFP, or a service-owned proxy)
  and therefore whether `ProviderScoped` is ever grantable.
- Whether a contended or already-claimed instance gets a dedicated
  `PlayBlocker` instead of a generic `Session` error.

## S23-3 ratification record

Recorded 2026-12-09 against `origin/main` at `9c42114`. This record ratifies
the merged slices that implement this contract. It does not change the
decision, and it does not mark ADR 0007 Accepted: owner ratification of
[ADR 0007](adr/0007-prepared-launch-handoff.md) is still pending.

Merged slices ratified:

- #273 (S22-1) added the typed `LaunchSpec` runner seam in `carbon-session`
  (`crates/session/src/launch.rs:414-420`).
- #275 (S22-2) sealed the deferred launch-spec refusals listed below.
- #277 (S23-2b) landed the handoff adapter: the composer realizes
  `LaunchCommand` inside admission, consumes it through `into_spec`, and hands
  only the `LaunchRequest` across the seam
  (`crates/play/src/lib.rs:298-311`, `crates/play/src/lib.rs:384-419`).

Deferred refusals verified present in `crates/session/src/launch.rs`:

- empty `--clientId`/`--xuid` token values are refused
  (`crates/session/src/launch.rs:257-282`, enforced in `LaunchSpec::new` at
  `crates/session/src/launch.rs:438-440`);
- the executable must be an absolute, canonical, single-hard-link regular file
  and not a shell launcher (`crates/session/src/launch.rs:606-646`);
- a grant equal to the working directory's parent (the instance root) is
  refused structurally (`crates/session/src/launch.rs:452-460`);
- home-shaped and protected grant roots are refused, including the
  unresolved-home case (`crates/session/src/launch.rs:839-852`).

The native host's fail-closed refusal is present as well: while no reviewed
activation, private-save or egress producer exists, `grant_available` and
`installation` return `PlayBlocker::IsolationRequired` through
`unreviewed_installation` (`crates/play/src/lib.rs:681-701`,
`crates/account/src/play.rs:256-258, 267-269`).

Explicitly open, and not ratified by this record:

- native runner grant consumption: the runner consumes `java_major` and the
  per-run scratch path (`crates/session/src/reservation.rs:686-690`) and still
  consumes no grant set; the validated `LaunchSpec` is dropped at the seam
  (`crates/play/src/lib.rs:311`);
- the `into_command` call site: `LaunchSpec::into_command` is still
  test-only (`crates/session/src/launch.rs:513-514`, only call in the test
  module at `crates/session/src/launch.rs:1007`);
- native grant producers: no reviewed activation, private-save or egress
  producer exists (`crates/play/src/lib.rs:695-698`).

#280 (S22-3), merged after this record's verification commit, carries a
per-run scratch path through the same seam
(`crates/session/src/reservation.rs:686-690`); the runner consumes
`java_major` and scratch, and grant intersection remains open as above.

## References

- [ADR 0007](adr/0007-prepared-launch-handoff.md) · [ADR 0003](adr/0003-vanilla-launch-planning.md)
- [Vanilla planning](vanilla.md) · [Session reservation](session-reservation.md)
- [Play authorization](play-authorization.md) · [Runtime](runtime.md)
- [Desktop boundaries](adr/0001-desktop-boundaries.md)
- `crates/play/src/lib.rs`, `crates/account/src/play.rs`,
  `crates/vanilla/src/game/launch.rs`, `crates/session/src/reservation.rs`
