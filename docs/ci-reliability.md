# Desktop CI reliability ledger

## Launcher retirement

The Tauri default passed the [PR matrix](https://github.com/carbon-mine/carbon-desktop/actions/runs/52906196723), [merge queue](https://github.com/carbon-mine/carbon-desktop/actions/runs/52912820913) and [main](https://github.com/carbon-mine/carbon-desktop/actions/runs/52918065143). Run 52903898735 was superseded by review fixes. After owner approval we removed the fallback launcher jobs, its contrast witnesses and the legacy scenery benchmark. The six native jobs still build Tauri, run offline smoke tests, test the workspace and lint the service simulation. Windows UI Automation, Linux x64 AT-SPI and README capture now exercise Tauri. The repair criterion checks preservation of invalid Home preferences in the current launcher.


This document is the durable operational record for [Desktop CI](ci.md): run
reliability, cancellations, flake triage, dependency updates and the no-cache
decision. It exists so a monthly review can be done from the repository rather
than from chat or Jira archaeology.

It covers the six-target `Desktop CI` workflow and its required **Desktop CI
Gate**. It does not cover release promotion, native gameplay, physical-hardware
qualification or distribution signing; those remain in
[Release promotion gates](release-gates.md) and the
[distribution qualification](distribution-qualification.md) record.

Evidence boundary: rows R-001 to R-010 are hosted-runner observations read on
7-8 December 2026 against `262dee5`; later rows name their own date, run and
revision. A hosted run is build/test/lint evidence only. It is not a hardware
qualification, a release approval, or a claim that a flaky failure has a known
root cause.

## Result vocabulary

| Result | Meaning |
| --- | --- |
| `Pass` | All six platform jobs and **Desktop CI Gate** completed successfully for the named revision. |
| `Fail` | At least one platform job or the gate failed for the named revision. |
| `Cancelled` | A job ended `cancelled` without a failing test result. The cause is recorded separately as designed or unexplained. |
| `Abandoned` | The matrix result was `abandoned` because a required job was cancelled; the gate failed on `Desktop CI matrix result: abandoned`. |
| `Skipped (expected)` | A workflow or job was intentionally filtered out by its event conditions. Not a failure. |

A designed cancellation (superseded push, merge-queue removal) is recorded but
does not count as a flake. An unexplained cancellation stays open until a cause
or a capacity hypothesis with evidence is recorded.

## Failure classes

| Class | Use when |
| --- | --- |
| `Source regression` | The failure follows the change and reproduces on the same revision without environment variation. |
| `Test flake` | A test failed once and passed on a same-revision rerun with no source change, or the failure moved between unrelated revisions. The cause is not proven. |
| `Environment/network` | A pre-project or toolchain step failed on DNS, download, runner image or service availability. |
| `Runner/capacity` | Queue saturation, long queue time, runner loss or an unexplained job cancellation. |
| `Configuration` | Event filters, concurrency, permissions or workflow wiring behaved as designed, including expected skips. |
| `Dependency/pin` | An Action, JDK, Rust toolchain or runner-image update changed behavior. |
| `Unknown` | Evidence is insufficient to choose another class. Keep it open. |

## Ledger

One row per run or event that changes operational understanding. Routine green
pull-request runs are summarized in the monthly snapshot instead of listed
individually. Every failed, cancelled, retried or skipped run that was triaged
gets a row.

| ID | Date (UTC) | Run | Revision | Target | Result | Class |
| --- | --- | --- | --- | --- | --- | --- |
| R-001 | 2026-11-28 | [46166411945](https://github.com/carbon-mine/carbon-desktop/actions/runs/46166411945) | `b5c53cf` | Windows x64 | `Fail`, then `Pass` on same-SHA rerun | Test flake |
| R-002 | 2026-11-30 | [46394838941](https://github.com/carbon-mine/carbon-desktop/actions/runs/46394838941) | `2ad042a` | macOS Intel | `Fail` at Rust install; run `Cancelled` | Environment/network |
| R-003 | 2026-11-30 | [46523784475](https://github.com/carbon-mine/carbon-desktop/actions/runs/46523784475) | `e7a03d5` | macOS Apple Silicon | `Cancelled`; gate `Fail` (`abandoned`); rerun `Pass` | Runner/capacity, unexplained |
| R-004 | 2026-12-01 | [46545952905](https://github.com/carbon-mine/carbon-desktop/actions/runs/46545952905) | `16d802c` | All six | `Pass` | Runner/capacity |
| R-005 | 2026-12-01 | [46622360560](https://github.com/carbon-mine/carbon-desktop/actions/runs/46622360560) | `973161e` (merge group) | Windows x64 | `Fail`; retry merge group `Pass` | Test flake, unqualified |
| R-006 | 2026-12-01 | [46692009455](https://github.com/carbon-mine/carbon-desktop/actions/runs/46692009455) | `13ce9a0` | macOS Apple Silicon | `Cancelled` on attempts 1 and 2; attempt 3 `Pass` | Runner/capacity, unexplained |
| R-007 | 2026-12-01 | [46546011004](https://github.com/carbon-mine/carbon-desktop/actions/runs/46546011004) | `16d802c` | README screenshots | `Skipped (expected)` | Configuration |
| R-008 | 2026-12-04 | [47297283364](https://github.com/carbon-mine/carbon-desktop/actions/runs/47297283364) | `49761b5` | Windows x64 | `Pass` (merge group and main push) | Test flake |
| R-009 | 2026-12-04 | [47301390445](https://github.com/carbon-mine/carbon-desktop/actions/runs/47301390445) | `84074f4` (merge group) | Windows x64 | `Fail`; gate `Fail`; requeue `Pass` | Test flake |
| R-010 | 2026-12-04 | [47320091986](https://github.com/carbon-mine/carbon-desktop/actions/runs/47320091986) | `7da95d9` | Windows x64 | `Pass` (merge group and main push) | Test flake |
| R-011 | 2026-12-12 | [48960677022](https://github.com/carbon-mine/carbon-desktop/actions/runs/48960677022) | `c5307f8` | Linux x64 | `Fail`, then `Pass` on same-SHA rerun | Test flake |
| R-012 | 2026-12-12 | [49007390853](https://github.com/carbon-mine/carbon-desktop/actions/runs/49007390853) | `cb841f3` | Windows x64 | `Fail`, then `Pass` on same-SHA rerun | Test flake |
| R-013 | 2026-12-18 | [50341786676](https://github.com/carbon-mine/carbon-desktop/actions/runs/50341786676) | `7c8669c` (merge group, PR #399) | macOS Apple Silicon | `Cancelled` with no runner acquired; gate `Fail` (`abandoned`) | Runner/capacity |
| R-014 | 2026-12-18 | [50346464892](https://github.com/carbon-mine/carbon-desktop/actions/runs/50346464892) | `a2808ba` (merge group, PR #397) | macOS Apple Silicon | `Cancelled` with no runner acquired; gate `Fail` (`abandoned`) | Runner/capacity |

Queue means run creation to job start. Duration means job start to job
completion as reported by the Actions API. Durations include checkout, toolchain
installation, dependency fetch, build, tests and lint; they are not pure compile
times.

### R-001 - Windows x64 scenery decode ready timeout

- Date: 2026-11-28 16:40-17:03 UTC. Run 46166411945, attempt 1 failed; attempt 2
  passed. Revision `b5c53cf` (setup-java pin bump, one workflow line).
- Queue / duration: Windows x64 job started 27s after run creation and failed
  after 6m22s. Attempt 1 concluded at 16:54:49; attempt 2 concluded successfully
  at 17:03:41.
- First failing step: `Test the locked Rust workspace`.
- Recorded log:
  ```text
  test scenery::motion::tests::decodes_packaged_movies_in_process_at_the_encoded_size ... FAILED
  called `Result::unwrap()` on an `Err` value: "Scenery decode worker did not start within fifteen seconds"
  test result: FAILED. 14 passed; 1 failed; 4 ignored
  ```
- Other evidence: the other five platform jobs and the merge-group run for the
  same tree passed. The commit does not touch launcher code.
- Action taken: reran failed jobs on the same SHA; attempt 2 passed all six jobs
  and **Desktop CI Gate**. No assertion, timeout or protection change.
- Follow-up: the fifteen-second bound this failure hit was removed on
  2026-12-04 by R-008, which replaced it with a three-second `READY_BUDGET`; the
  recorded error string no longer exists at `262dee5`. Any future ready-signal
  change still needs measured latency on hosted Windows runners, exact-head
  provenance and an isolated lane. Do not relax the decode assertions.

### R-002 - macOS Intel rustup DNS failure

- Date: 2026-11-30 09:53-10:10 UTC. Run 46394838941, revision `2ad042a`.
- Queue / duration: macOS Intel job started 20s after run creation and failed
  after 1m51s at the pre-project install step.
- First failing step: `Install the Rust toolchain`.
- Recorded log:
  ```text
  error: could not download file from 'https://static.rust-lang.org/dist/channel-rust-1.99.1.toml.sha256'
  ... dns error: failed to lookup address information: nodename nor servname provided, or not known
  ```
- Other evidence: the same pre-project failure blocked another pull request.
  The run ended `cancelled` overall; the Windows ARM64 job was also cancelled
  after 16m23s. This row does not assign a cause to that second cancellation.
- Action taken: added a three-attempt retry with 15s/30s backoff around the
  pinned `rustup toolchain install` only. The pinned toolchain, profile,
  components and all subsequent host/version checks are unchanged. Delivered in
  PR #74 as `e281acb`. A persistent failure still fails the job.
- Follow-up: none open for the retry. Keep future retries scoped to the
  environmental step; never retry the build, tests or lint.

### R-003 - macOS Apple Silicon cancelled on a main push

- Date: 2026-11-30 22:07-22:33 UTC. Run 46523784475, revision `e7a03d5`
  (PR #76, unused pure layout-contract module in Rust).
- Queue / duration: the job started 1s after run creation and was cancelled
  after 15m00s with an empty step list. **Desktop CI Gate** then failed with
  `Desktop CI matrix result: abandoned`. Attempt 2 passed; the macOS Apple
  Silicon job took 8m56s and the run completed at 22:33:41.
- First failing step: none reported. A cancelled job with no steps leaves no
  failing step to identify.
- Other evidence: the other five jobs passed. Jira records that no newer run
  existed in the `desktop-ci-refs/heads/main` concurrency group, so this does
  not look like the designed `cancel-in-progress` path. The same tree had
  passed its merge-group and pull-request runs.
- Action taken: reran the failed jobs; attempt 2 passed. No matrix or workflow
  change.
- Follow-up: capture runner name/group, labels, queue time and GitHub's
  cancellation reason if it recurs. See [macOS Apple Silicon cancellation
  triage](#macos-apple-silicon-cancellation-triage).

### R-004 - runner saturation without a flake

- Date: 2026-12-01 00:31-01:05 UTC. Run 46545952905, revision `16d802c`.
- Queue / duration: all six platform jobs started within 5m01s of run creation.
  Observed job durations: Linux x64 5m40s; Linux ARM64 8m27s; Windows x64
  11m46s; Windows ARM64 15m56s; macOS Apple Silicon 7m48s; macOS Intel 22m35s.
  The gate started at 01:05:41, 33m54s after run creation and 9m44s after the
  last platform job finished.
- First failing step: none. All six jobs and the gate passed.
- Other evidence: 12 hosted runs were queued at 00:57 UTC across 13 open pull
  request branches plus `main`. macOS Intel took 22m35s here against 15m54s on
  pull-request run 46546581905 minutes earlier, consistent with runner
  contention rather than a code or toolchain change. No test or toolchain flake
  was attributed in this window.
- Action taken: none; recorded as a capacity observation. The queue backlog was
  capacity-bound, not failure-bound.
- Follow-up: use this run as the first uncached duration snapshot, not as a
  reproducible baseline. Repeat when the queue is not saturated before drawing
  conclusions about runner capacity.

### R-005 - Windows x64 packaged-movie decode failure in a merge group

- Date: 2026-12-01 10:01-10:48 UTC. Merge-group run 46622360560, revision
  `973161e`; retry merge-group run 46625948303, revision `a486759`. The
  merge-group SHA `973161e` no longer resolves in this repository, so the run
  URL is the durable handle; `a486759` still resolves.
- Queue / duration: Windows x64 job started 3s after run creation and failed
  after 6m36s. The first run concluded at 10:20:34. The retry's Windows x64 job
  took 11m17s and the retry concluded successfully at 10:48:47.
- First failing step: `Test the locked Rust workspace`.
- Recorded error (at that revision): `Scenery decode worker timed out or
  disconnected`. The string is gone after R-008.
- Other evidence: the other five targets passed and **Desktop CI Gate** failed.
  The pull request was documentation-only by its own record; the merge-group
  revision cannot be re-inspected, so that claim rests on the run record rather
  than the local tree. The failed and retry merge-group commits differ; the
  retry is therefore a new synthetic merge-group revision, not a same-SHA
  reproduction.
- Action taken: the protected merge-group run was retried and passed. No
  assertion, timeout or protection change.
- Follow-up: treat this as an unqualified flake, not a proven root cause. It
  shares the decode-worker subsystem with R-001 and R-009. The fifteen-second
  ready timeout that existed here has since been replaced by a three-second
  `READY_BUDGET` with 25 ms polling (R-008), and the real-decoder tests are now
  serialized (R-010). A future timeout or bound change still needs the observed
  latency distribution, a recorded margin, exact-head provenance and an
  isolated Windows lane. Do not drop the six-target gate or mark gameplay
  qualification from a green retry.

### R-006 - macOS Apple Silicon cancelled on two attempts

- Date: 2026-12-01 16:30-22:03 UTC. Run 46692009455, revision `13ce9a0`
  (PR #146, documentation).
- Queue / duration:
  - Attempt 1: job started 1s after run creation and was cancelled after 18m42s.
  - Attempt 2: job started at 18:27:45 and was cancelled after 1h52m03s.
  - Attempt 3: job started at 21:52:39 and passed in 10m13s; the gate passed at
    22:03:00.
- First failing step: none reported on the cancelled attempts.
- Other evidence: each attempt had five passing platform jobs and only the
  macOS Apple Silicon job cancelled. The revision is documentation-only. The
  final attempt proves the tree was buildable on the same runner image label.
- Action taken: reran the cancelled job twice; the third attempt passed. No
  matrix or workflow change.
- Follow-up: triage with R-003. The 18m42s and 1h52m03s cancelled lifetimes,
  followed by a 10m13s success, are consistent with a runner/queue problem, but
  that is a hypothesis, not a root cause.

### R-007 - README screenshots workflow skipped by design

- Date: 2026-12-01 00:32 UTC. Run 46546011004 (`workflow_run`, revision
  `16d802c`) was `skipped`; the workflow's capture job requires a successful
  `workflow_run` from a `push` on `main`. This event came from a merge-group run
  on `gh-readonly-queue/...`, so the filters correctly skipped both jobs.
- First failing step: none.
- Action taken: none. Recorded so a skipped deployment is not mistaken for a
  failed or missing screenshot pipeline.
- Follow-up: none.

### R-008 - decode ready budget bounded to three seconds

- Date: 2026-12-04 08:24-08:52 UTC. Merge-group run 47297283364 and main push
  run 47299982785, revision `49761b5` (PR #222, CDESK-66).
- Queue / duration: the Windows x64 job started 3s after merge-group run
  creation and took 12m05s; on the main push it started 2s after creation and
  took 9m30s. Both runs passed all six jobs and **Desktop CI Gate**.
- First failing step: none on this revision. This is a mitigation row for the
  decode-worker flake in R-001 and R-005.
- Change: the Windows Media Foundation worker no longer waits up to fifteen
  seconds for reader startup. It uses `READY_BUDGET: Duration =
  Duration::from_secs(3)` with 25 ms polling
  (`crates/gpui-launcher/src/scenery/motion.rs:195-196`), returns
  `FrameError::TimedOut`, and bounds transient retries.
- Other evidence: the change also releases decoder resources when Home playback
  is suspended. Its verification was hosted Windows only; the PR leaves FPS,
  first visible motion and physical Linux/macOS evidence open.
- Action taken: merged after the protected merge-group run. No assertion was
  relaxed; the ready wait became shorter and explicit.
- Follow-up: the three-second budget is a bound, not a measured latency margin.
  A future change still needs the observed distribution, exact-head provenance
  and an isolated Windows lane.

### R-009 - three-second ready timeout in a merge group

- Date: 2026-12-04 08:52-09:07 UTC. Merge-group run 47301390445, revision
  `84074f4` (PR #223 merge group on top of `49761b5`).
- Queue / duration: the Windows x64 job started 2s after run creation and
  failed after 6m09s; the gate failed at 09:07:46.
- First failing step: `Test the locked Rust workspace`.
- Recorded log:
  ```text
  test scenery::motion::tests::decodes_packaged_movies_in_process_at_the_encoded_size ... FAILED
  called `Result::unwrap()` on an `Err` value: TimedOut
  test result: FAILED. 28 passed; 1 failed; 4 ignored
  ```
- Other evidence: the other five targets passed while the gate failed on the
  matrix result. The candidate was requeued; merge-group run 47304676585 on
  revision `0ad4b79` passed, with Windows x64 taking 11m44s.
- Action taken: requeued the candidate. R-010 then serialized the real-decoder
  tests.
- Follow-up: this is the first observed failure against the three-second
  budget. Decoder-test contention is the remediation hypothesis, not a proven
  cause. Do not shorten the budget or widen an assertion on this evidence.

### R-010 - real Media Foundation decoder tests serialized

- Date: 2026-12-04 10:53-11:10 UTC. Merge-group run 47320091986 and main push
  run 47322738098, revision `7da95d9` (PR #227, CDESK-74).
- Queue / duration: the Windows x64 job started 2s after run creation and took
  11m35s on the merge group and 11m08s on the main push. Both runs passed all
  six jobs and **Desktop CI Gate**.
- First failing step: none on this revision. This is a mitigation row for
  R-009.
- Change: a test-only `decode_guard()` mutex serializes the four tests that
  start the real Media Foundation decoder
  (`crates/gpui-launcher/src/scenery/motion.rs`). Production deadlines, the
  worker cap and every fixture assertion are unchanged; the guard is compiled
  under `cfg(test)` only.
- Other evidence: the PR cites merge-group run 47301390445 (R-009) as the
  observed reader startup timeout. Hosted verification was still pending in the
  PR body and is recorded here from the runs above.
- Action taken: merged after the protected merge-group run.
- Follow-up: none open. If a real-decoder timeout recurs, capture whether the
  test held the guard before changing any deadline.

### R-011 - Linux private-view lock witness race after drop

- Date: 2026-12-12 10:00-11:40 UTC. Main push run 48960677022, revision
  `c5307f8` (PR #323, CDESK-32), attempt 1 failed and attempt 2 passed.
- Queue / duration: the Linux x64 job started 31s after run creation and failed
  after 4m43s; the gate failed at 10:19:14. Attempt 2's Linux x64 job passed
  after 8m38s and the run concluded successfully at 11:40:39.
- First failing step: `Test the locked Rust workspace`.
- Recorded log:
  ```text
  ---- game::tests::exclusive_view_lock_refusal_leaves_player_files_and_tree_untouched stdout ----
  thread 'game::tests::exclusive_view_lock_refusal_leaves_player_files_and_tree_untouched' (17493) panicked at crates/vanilla/src/game/tests.rs:2560:33:
  err=Private game files are in use., phase=private-view-shared-after-drop lock=would-block: the lock is held by another handle
  test result: FAILED. 128 passed; 1 failed; 6 ignored; 0 measured; 0 filtered out; finished in 0.41s
  error: test failed, to rerun pass `-p carbon-vanilla --lib`
  ```
- Other evidence: Windows x64 passed on attempt 1 and the failed Linux job
  passed on a same-SHA rerun. PR #344 ("test(vanilla): release the private view
  probe before relocking (CDESK-68)", merged 2026-12-12 as `d24d47c`) records
  the same `private-view-shared-after-drop` signature. Its diagnosis is that a
  forked child inherits the flock descriptor, so dropping the parent's handle
  closes only one descriptor and the lock still reports `would-block`. The fix
  is test-only: release the lock explicitly on Linux before closing, plus a
  deterministic regression test.
- Action taken: reran the failed Linux job on the same SHA. No assertion,
  timeout, cache, required check or protection change.
- Follow-up: the inherited-descriptor mechanism is addressed, but one green
  rerun does not prove elimination. If it recurs, capture whether the forked
  child still holds a descriptor at `phase=private-view-shared-after-drop`.

### R-012 - Windows UIA InvokePattern not ready after the icon picker

- Date: 2026-12-12 18:01-18:54 UTC. Main push run 49007390853, revision
  `cb841f3` (PR #306, CDESK-129), attempt 1 failed and attempt 2 passed.
- Queue / duration: the Windows x64 job started 3s after run creation and
  failed after 6m45s; the gate failed at 18:25:11. Attempt 2's Windows x64 job
  passed after 12m55s and the run concluded successfully at 18:54:28.
- First failing step: `Verify the native accessibility tree`.
- Recorded log:
  ```text
  Exception calling "GetCurrentPattern" with "1" argument(s): "Unsupported Pattern."
  ##[error]Process completed with exit code 1.
  ```
- Other evidence: the same signature occurred on main push run 48999434563 at
  `207c3e9` (Windows x64 job 150712367302, 16:50:55). That run concluded
  `cancelled` after its macOS Intel job was cancelled, so this row claims no
  same-SHA rerun for it; the cancellation remains in the macOS triage below. In
  run 49007390853 the failed Windows job passed on a same-SHA rerun. PR #348
  ("Wait for enabled InvokePattern before invoking App settings (CDESK-62)",
  merged 2026-12-12 as `9b6d728`) records the call site
  `Invoke-Control (Wait-Value { Named-Control $main 'App settings' } ...)`: the
  wait required only element existence, not `IsEnabled` or `InvokePattern`, and
  a popup owner's actions are republished a frame after the popup closes. The
  fix polls the exact capability, invokes once and adds
  `scripts/test-uia-invokable-wait.ps1`, which is not in the required gate.
  Hosted Windows proof at fix head `0dd3a42`: run 49012707995, Windows x64 job
  150755550970 including this step; gate job 150763316330 passed.
- Action taken: reran the failed Windows job on the same SHA. No assertion,
  timeout, workflow, cache, required check or protection change.
- Follow-up: one green run after the fix is a single sample of an intermittent
  failure. The deterministic helper test is not wired into the required gate; a
  residual race remains because the invoke re-queries the pattern after the
  wait. Do not relax the UIA assertions on this evidence.

## Monthly measurement snapshot

The snapshot is a point-in-time record, not a service-level objective. Update it
during the monthly review; mark an unmeasured field `Pending` rather than
inferring it.

| Measurement | Definition | Latest recorded value | Status |
| --- | --- | --- | --- |
| Uncached job duration | Job start to completion on a run with no Actions cache. Includes checkout, toolchain install, dependency fetch, build, tests and lint. | 2026-12-08 five-run median (47965492345, 47969918869, 47975897212, 47985606652, 47989747413; workflow blob `ec6b572`): Linux x64 6m48s; Linux ARM64 9m29s; Windows x64 11m32s; Windows ARM64 16m36s; macOS Apple Silicon 9m31s; macOS Intel 13m31s. | Five uncached runs per target; meets the no-cache sample count |
| Queue time | Run creation to job start, and last platform completion to gate start. | Same five runs: platform queue median 0:24-0:31, maximum 13:40 (macOS Apple Silicon, 47965492345); gate wait median 2s, maximum 3s; gate duration 2-5s. | Observed |
| Disk use | Peak workspace and toolchain disk per target, measured on the runner. | Not measured. | `Pending` |
| Flake rate | Same-SHA failures that pass on one rerun, divided by completed platform jobs in the review window. Designed cancellations are excluded from the denominator. | The window 2026-11-28 to 2026-12-02 contains two decode-worker failures (R-001, R-005) and one rustup DNS failure (R-002). The denominator has not been computed. | `Pending`; formula defined below |
| Unexplained cancellations | Job cancellations not explained by a superseding push or merge-queue removal. | Three macOS Apple Silicon cancellations across R-003 and R-006. | Open triage |
| Reproducibility | `Cargo.lock` digest, pinned toolchain, runner image and build command compared across two runs. | Five 2026-12-08 runs share workflow blob `ec6b572` and one actual runner image version per target; `Cargo.lock` has three blobs across them (`51b3092` x3, `6b8abae`, `2552bf0`). No same-revision hash comparison has been recorded. | Partial |

Flake-rate formula for the monthly review:

```text
flake rate = same-SHA failures that passed on one rerun
           / completed platform jobs in the window (designed cancellations excluded)
```

Record the numerator and denominator in the review row. Do not call a failure a
flake before the same-revision rerun result is known. A merge-group retry on a
new synthetic revision is not a same-SHA rerun and cannot by itself classify a
failure.

### 2026-12-08 uncached five-run baseline

Five successful first-attempt `push` runs on `main` on 2026-12-08 (01:47-05:08
UTC) give five observations for every platform target and for **Desktop CI
Gate**:

| Run | Created (UTC) | Revision | `Cargo.lock` | Last platform | Longest platform queue | Gate wait | Gate duration | Creation to gate completion |
| --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: |
| [47965492345](https://github.com/carbon-mine/carbon-desktop/actions/runs/47965492345) | 01:47:21 | `531115a` | `51b3092` | macOS Intel | 13:40 | 0:02 | 0:02 | 22:27 |
| [47969918869](https://github.com/carbon-mine/carbon-desktop/actions/runs/47969918869) | 02:19:53 | `80e01bd` | `51b3092` | macOS Intel | 0:11 | 0:02 | 0:04 | 12:18 |
| [47975897212](https://github.com/carbon-mine/carbon-desktop/actions/runs/47975897212) | 03:04:31 | `831ed6e` | `51b3092` | Windows ARM64 | 0:33 | 0:02 | 0:03 | 18:30 |
| [47985606652](https://github.com/carbon-mine/carbon-desktop/actions/runs/47985606652) | 04:19:00 | `9698b5f` | `2552bf0` | macOS Intel | 0:05 | 0:02 | 0:04 | 18:19 |
| [47989747413](https://github.com/carbon-mine/carbon-desktop/actions/runs/47989747413) | 04:51:35 | `07345b6` | `6b8abae` | Windows ARM64 | 0:31 | 0:03 | 0:05 | 17:12 |

Conditions: all five used workflow blob `ec6b572`, and the workflow has no
`actions/cache` step; preinstalled runner tools and Cargo reuse within one job
are still part of the measurement. Each target used one actual runner image
version (Linux x64 `20261129.29.1`, Linux ARM64 `20261129.199.1`, Windows x64
`20261129.326.1`, Windows ARM64 `20261127.230.1`, macOS Intel `20260824.0482.1`,
macOS Apple Silicon `20261130.0572.1`; the gate ran on `20261129.29.1`). Three
runs share `Cargo.lock` `51b3092`; `6b8abae` and `2552bf0` are later additions.
All five revisions are ancestors of `main`. This is an operating baseline with
one long queue event, not a controlled same-revision experiment.

Medians over the five runs (min-max in brackets):

| Target | Queue median [min-max] | Job median [min-max] | setup | build | test | lint | other |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| Linux x64 | 0:24 [0:02-0:30] | 6:48 [6:43-7:03] | 0:51 | 2:49 | 1:10 | 1:34 | 0:24 |
| Linux ARM64 | 0:27 [0:05-0:33] | 9:29 [6:06-10:25] | 0:48 | 4:04 | 2:11 | 2:11 | 0:12 |
| Windows x64 | 0:24 [0:02-0:30] | 11:32 [8:56-13:00] | 0:22 | 5:02 | 2:56 | 2:35 | 0:35 |
| Windows ARM64 | 0:24 [0:02-0:30] | 16:36 [9:55-17:55] | 0:19 | 6:43 | 4:23 | 4:26 | 0:41 |
| macOS Intel | 0:31 [0:03-8:52] | 13:31 [12:09-18:09] | 0:17 | 6:45 | 2:42 | 3:06 | 0:15 |
| macOS Apple Silicon | 0:29 [0:02-13:40] | 9:31 [7:20-9:53] | 0:10 | 3:59 | 2:44 | 1:59 | 0:21 |

Medians do not add across columns; the per-job residual is 0-5 s. `setup` covers
OS packages, the Rust toolchain, the Windows fixture JDK and Xcode selection.
`build` is the initial GPUI launcher build. `test` and `lint` are the three test
and three lint commands. `other` covers checkout, job setup and teardown,
workflow and design-seed checks, formatting, native smoke and accessibility
steps, the staging self-test, scenery decode timing and evidence upload. Buckets
are elapsed costs of the named commands, not pure compile or test time; the
step timestamps cannot separate dependency fetch, compilation and test
execution.

Gate and phase split: the gate cannot start before the last platform finishes.
Gate wait was 2 s in four runs and 3 s in 47989747413 (median 2 s); gate duration
was 2-5 s (median 4 s), of which the decision step itself took 0-2 s. The gate's
run-creation-to-start time (734-1345 s) is the matrix span plus that wait, not a
gate queue measurement. Creation to gate completion was 12:18-22:27, dominated
by the slowest platform.

Censored queue evidence: queue is run creation to job start, so it includes
workflow scheduling and stops at the observed start. Two limits apply. The gate
job cannot start before the matrix finishes, so its queue observation is
right-censored by that dependency: only the 2-3 s tail is attributable to the
gate, and any longer gate wait would appear only as a longer tail. The sample is
also truncated to successful first-attempt `push` runs; runs cancelled while
queued (for example the R-003 and R-006 macOS Apple Silicon cancellations) are
not in it, so the medians describe queue behavior conditional on success, not
the full queue distribution. The one long queue event is included: in
47965492345 macOS Apple Silicon waited 13:40 and macOS Intel 8:52, and Intel was
the critical path. Do not merge separate queue-stall observations into these
medians.

Reproduce (read-only; GitHub GET requests only):

```powershell
$runs = '47965492345','47969918869','47975897212','47985606652','47989747413'
$rows = foreach ($r in $runs) {
  $run = gh api "repos/carbon-mine/carbon-desktop/actions/runs/$r" | ConvertFrom-Json
  gh api "repos/carbon-mine/carbon-desktop/actions/runs/$r/jobs?per_page=100" | ConvertFrom-Json |
    Select-Object -ExpandProperty jobs |
    Where-Object { $_.name -like 'Build and test*' } |
    ForEach-Object {
      [pscustomobject]@{
        target = $_.name
        queue_s = ([datetime]$_.started_at - [datetime]$run.created_at).TotalSeconds
        duration_s = ([datetime]$_.completed_at - [datetime]$_.started_at).TotalSeconds
      }
    }
}
$rows | Group-Object target | ForEach-Object {
  '{0}: queue median {1:N0}s, duration median {2:N0}s' -f $_.Name,
    ($_.Group.queue_s | Sort-Object)[2], ($_.Group.duration_s | Sort-Object)[2]
}
```

The `Image:` and `Version:` pair in each job's Runner Image header gives the
runner image version, for example
`gh run view 47975897212 --log | Select-String 'Image:|Version: 2026'`.

## Flake policy

This policy applies to every failed, cancelled, timed-out or retried Desktop CI
job. It is referenced from [Desktop CI](ci.md).

1. **Capture the exact failure before rerunning.** Record the run and job URL,
   revision, target, attempt, queue time, duration, first failing step and the
   exact log excerpt (test name, assertion and error). Do not replace the log
   with a summary such as "flaky test".
2. **Rerun once on the same revision.** Use `gh run rerun --failed` on the same
   run and SHA. A rerun is evidence only if the source, workflow and toolchain
   are unchanged. A merge-group retry is a new run on a merge-group revision;
   record both revisions and treat the result as a new observation.
3. **One blind retry is the limit.** If the same job fails again, stop retrying
   and treat it as reproducible until proven otherwise. Isolate the failing
   step, open an issue with an owner, and fix or quarantine it.
4. **Quarantine only with a record.** A quarantined check needs an issue, a
   named owner, an expiry or review date, the reason, and the replacement
   coverage. It must appear in this ledger. Silently skipping, deleting or
   weakening a check is not quarantine.
5. **No silent whole-gate retry.** Do not retry the whole matrix to hide one
   target's failure, and do not merge with a red, cancelled or missing required
   check. **Desktop CI Gate** must always reflect the actual job results. Do not
   widen branch protection or permissions to absorb a flake.
6. **Never relax an assertion to absorb a flake.** Retry only the environmental
   step that failed, following the rustup-install precedent in R-002. A timeout
   or bound change needs the observed latency distribution, a recorded margin,
   exact-head provenance and an isolated lane where the failure occurs.
7. **Keep exceptions visible.** Every exception, rerun, quarantine and
   dependency-driven retry gets a ledger row. If a failure is later explained,
   update the row rather than deleting it.

Roles: the pull-request author or the person who notices the failure captures
the evidence and performs the single rerun. The CI owner approves quarantine,
any change to retry scope, and any workflow or matrix change. No CI owner is
named yet; the dependency/provenance review owner is still a placeholder in
[Release promotion gates](release-gates.md). Until one is named, treat workflow
and protection changes as requiring explicit repository-owner review.

### Known expected cancellations

These do not need individual flake rows unless they become frequent enough to
affect delivery:

- A newer push to the same pull request cancels the older run through
  `cancel-in-progress` (true for every event except `merge_group`).
- A newer main push supersedes the older main run.
- A merge-queue candidate removed from the queue ends as cancelled or fails its
  merge-group run; check the merge-group run before requeuing.

The 2026-12-01 saturation note recorded four superseded pushes on
`codex/cdesk27-destinations-docs` and one main push for `36a8bb9` in this class.
They are designed behavior, not test failures.

## macOS Apple Silicon cancellation triage

Open item for CDESK-76. Do not change the matrix, timeout, retry scope or
concurrency until the cause is known.

Recorded facts:

- R-003: main push `e7a03d5`, run 46523784475. One 15m00s cancellation with an
  empty step list; gate failed as `abandoned`; the same tree passed its
  merge-group and pull-request runs; no newer run existed in the concurrency
  group.
- R-006: pull request `13ce9a0`, run 46692009455. Cancellations at 18m42s and
  1h52m03s, then success in 10m13s on the third attempt. Five other targets
  passed on every attempt.

Ruled out or made unlikely:

- A source regression: R-003's revision added an unused pure layout-contract
  module (`crates/gpui-launcher/src/layout.rs`, 139 lines of inert arithmetic
  that compiles but is never called from the view), and R-006's revision was
  documentation-only; the same trees passed on other attempts.
- The designed `cancel-in-progress` path for R-003: no newer run existed in the
  group.

Not established:

- Whether the job was lost, evicted, cancelled by the runner service or blocked
  by capacity.
- The runner name/group and GitHub's cancellation reason. R-003 reported no
  steps at all, so the usual failed-step evidence is unavailable.

Next evidence to capture if it recurs:

- `runner_name`, `runner_group_name`, `labels`, job `started_at`/`completed_at`
  and attempt number from the jobs API.
- The exact Actions UI cancellation message and whether a newer run existed in
  the same concurrency group.
- Whether the cancelled job had begun any step, and the queue time before it
  started.
- Whether a retry on the same runner image label succeeds in a normal duration.

R-013/R-014 (2026-12-18, macOS Apple Silicon): merge-group runs 50341786676
(`7c8669c`, PR #399) and 50346464892 (`a2808ba`, PR #397) were cancelled after
15m01s and 17m35s with zero steps, empty `runner_name`/`runner_group_name`,
label `macos-15` and gate `abandoned`. GitHub annotated both jobs
`The job was not acquired by Runner of type hosted even after multiple attempts`
and `Due to capacity constraints, jobs targeting macOS arm64 runners may
experience longer queue times.` Later merge-queue runs are new revisions, not
same-SHA reruns: 50350236186 and 50351362666 passed macOS Apple Silicon in
10m27s and 8m27s, while 50349234052 was cancelled after 25m15s with no runner.
Both rows are classified Runner/capacity and carry no product or test signal;
no same-revision rerun exists to compare.

Acceptance for this item is either a root cause or a written capacity hypothesis
with the evidence above. A green retry is not a root cause.

## Dependency review checklist

Applies to every change to `.github/workflows/**`, every GitHub Action SHA bump,
the Windows fixture JDK archive/version/checksum, the Rust toolchain pin and any
runner-image change. Dependabot opens weekly grouped `github-actions` updates;
there is no auto-merge configuration, and each update still needs this review.

| Check | Required evidence |
| --- | --- |
| Pin form | The Action is pinned to a full 40-character commit SHA with a version comment. No branch, tag or floating major version. |
| Provenance | The upstream release tag resolves to the pinned SHA; the release was published from that commit; record the tag, SHA and upstream release URL. |
| Upstream diff | Review the old-to-new diff: renamed or removed inputs, permission changes, runner requirements, Node/runtime changes and behavior changes. State which inputs this repository uses. |
| Least privilege | The workflow keeps the narrowest `permissions:` block that works. A new write scope, `pull_request_target`, secret access in a pull-request job or `persist-credentials: true` needs explicit justification and review. |
| Blast radius | Search every workflow for the dependency. Record all references and any version skew, or remove the skew. State which jobs change. |
| JDK archive | For a JDK update, record the vendor, version, architecture, download URL and SHA-256. Download the archive and verify the checksum locally; confirm the architecture check still matches the runner. |
| Rust toolchain | Update every `RUSTUP_TOOLCHAIN` reference together, keep the target-specific pin consistent, and confirm the host/target verification still runs after installation. Record the release notes or reason for the bump. |
| Runner image | Record the label, OS, architecture and availability. A matrix or runner-label change is a CI-owner decision, not a routine dependency bump. |
| Verification | Run the full six-target exact-head workflow and **Desktop CI Gate**, then the protected merge-group run. After merge, observe the main push run. Record the run URLs in the pull request and this ledger. |
| Soak | Do not stack dependency changes in one pull request. Let the pin complete one full successful cycle, including the post-merge main run, before the next dependency change. Revert rather than layering a fix on an unverified pin. |
| Review and record | Independent review is required; workflow changes never auto-merge. Record the old and new pins, provenance links, diff scope, verification runs and reviewer decision. Address actionable review findings before requeueing. |

Adoption rule: a new pin is adopted only after one successful six-target
exact-head run, one successful merge-group run and one observed post-merge main
run. If any of those fail, do not treat the pin as adopted; triage it through the
[flake policy](#flake-policy) or revert it.

### Recorded precedent

The setup-java bump is the worked example:

- `actions/setup-java` 6.2.0 (`77dd5b2`) to 6.3.0 (`d1374f8`), PR #2, head
  `4c9fc06`, merged as `b5c53cf`.
- Upstream `refs/tags/v6.3.0` resolved to the pinned SHA. The upstream diff did
  not rename the inputs used here (`distribution: temurin`,
  `java-version: 21.0.13.1+2`, `architecture: x64`,
  `overwrite-settings: false`), change permissions or change runner
  requirements. Only one `setup-java` reference existed, so no skew was
  introduced.
- Exact-head Desktop CI and **Desktop CI Gate** passed on attempt 2 after the
  R-001 decode flake; the protected merge group 46165151736 passed. CodeRabbit
  skipped the PR; independent read-only review returned PASS with no blocking
  findings.
- This bump is also the source of R-001. The flake was unrelated to the pin and
  did not justify relaxing the gate.

## No-cache decision

Current state at `262dee5`: `desktop-ci.yml` has no `actions/cache` step. Every
job installs the pinned Rust toolchain and fetches dependencies. The workflow
verifies that `Cargo.lock` and the `design-system` tree did not change. The
docs-site workflow uses an npm cache; that is a separate workflow and does not
justify a Desktop CI cache.

Decision: keep Desktop CI uncached until a measured baseline exists. The
baseline needs at least five uncached runs per target on the pinned runner
images, with queue context recorded, so a cache proposal can show a measured
delta rather than an assumed one.

A future cache proposal must include:

- the measured uncached duration distribution and the proposed saving;
- the exact paths, key, restore/save timing and expected hit rate;
- invalidation rules tied to `Cargo.lock`, the Rust toolchain and the runner
  image;
- a security review covering fork pull requests, cache poisoning, read-only
  tokens and untrusted workspace contents;
- proof that no player data, credentials, account state or local machine paths
  can enter the cache;
- a rollback plan and a comparison run with the cache disabled.

If caching is introduced, scope it to immutable toolchain and package data such
as the cargo registry and git checkout, never to the workspace `target/`
directory. Never cache player, credential or account paths. Do not enable a
cache to make a red gate look green.

## Monthly review procedure

Run this on the first review after each calendar month, or after any run of
unexplained cancellations.

1. List the month's Desktop CI runs and their jobs. Add every failed, cancelled,
   timed-out or retried run that is not already in the ledger.
2. Classify each event with the failure classes above. If the evidence is
   insufficient, leave it `Unknown` and name the missing evidence.
3. Recompute the flake rate using the formula. Record the numerator,
   denominator and window; do not report a rate without both.
4. Review open quarantines against their issue, owner and expiry. Close or
   escalate them.
5. Recheck the no-cache decision against the accumulated uncached baseline.
6. Review dependency updates and confirm each used the checklist; check for
   version skew and stale pins.
7. Update the [monthly measurement snapshot](#monthly-measurement-snapshot) and
   close or refresh every follow-up. Do not delete resolved rows.

Data sources are the Actions runs and jobs API and the run pages linked in the
ledger. The original run is the evidence; this document is the index to it.

## Tauri development switch, 31 December 2026

PR #436 adds a locked frontend build and native Tauri checks alongside the six GPUI jobs. The default Cargo build must produce the launcher consumed by each smoke check. The GPUI build stays explicit. The aggregate gate still requires all platforms.

The initial run 52889256735 failed at startup. The workflow now uses a checksum-verified Bun archive. Runs 52889512649, 52890430290 and 52893462803 were cancelled and 52893002639 failed. Only [run 52894633246](https://github.com/carbon-mine/carbon-desktop/actions/runs/52894633246) establishes a green comparison on ab04fd49. The default change requires fresh PR and merge queue checks.
