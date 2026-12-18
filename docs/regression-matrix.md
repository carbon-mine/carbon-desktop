# Account, install, storage and supervision regression matrix

This document is the auditable map from the `CDESK-74` acceptance criteria to named
deterministic tests. It covers two accounts, revocation, setup cancellation, repair,
contention, tampered content, interrupted updates, lease recovery and supervisor
descendants.

The matrix records where coverage lives. It does not claim that a test passed. The
last verified SHA stays `Pending` until the mapped jobs have run on that exact tree
and the result has been recorded here.

## Reading the matrix

- **Criterion** is one of the nine `CDESK-74` criteria. A criterion may have more
  than one row; each row maps one test.
- **Test** is an exact repository path followed by `::test_name`. The name must be a
  test function in that file. `native:` marks a fixture that cannot run as a Cargo
  test.
- **Crate** is the package name from `crates/<directory>/Cargo.toml`.
- **CI job** is `All six` for the six `Build and test (<platform>)` jobs in
  [`desktop-ci.yml`](../.github/workflows/desktop-ci.yml), or one or more named jobs
  when the test is platform-gated. Feature-gated account tests come from the
  `Test the developer account simulation` step inside the same jobs.
- **Hardware-gated** is `No` for a hosted native runner, or `Native ... (reason)` when
  the row needs physical hardware that hosted CI cannot supply.

`python scripts/check-regression-matrix.py` fails when a mapped test name or file
disappears, when a criterion loses its last row, or when a row names an unknown job
or crate. Pass `--self-test` to exercise the checker itself.

## Matrix

| Criterion | Test | Crate | CI job | Last verified SHA | Hardware-gated |
| --- | --- | --- | --- | --- | --- |
| two-accounts | `crates/account/src/desktop_tests.rs::two_accounts_restore_switch_rotate_and_remove_independently` | carbon-account | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| two-accounts | `crates/account/src/simulation.rs::two_personas_sign_in_independently` | carbon-account | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| revocation | `crates/account/src/simulation.rs::entitlement_denial_and_revocation_keep_their_typed_errors` | carbon-account | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| revocation | `crates/account/src/device_tests.rs::refresh_rejection_is_distinct_from_service_failure_or_registration_rejection` | carbon-account | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| revocation | `crates/account/src/play_tests.rs::rollback_foreign_evidence_and_definitive_denial_leave_no_offline_fallback` | carbon-account | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| setup-cancellation | `crates/setup/src/lib.rs::cancelled_managed_java_preparation_publishes_no_runtime_or_choice` | carbon-setup | Build and test (Windows x64)<br>Build and test (Linux x64) | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| setup-cancellation | `crates/account/src/desktop_tests.rs::cancelling_add_preserves_the_previously_verified_account` | carbon-account | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| setup-cancellation | `crates/account/src/device_tests.rs::late_provider_reply_and_mid_exchange_cancellation_publish_nothing` | carbon-account | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| repair | `crates/vanilla/src/tests.rs::missing_content_is_repaired_and_unexpected_files_are_preserved` | carbon-vanilla | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| repair | `crates/runtime/src/tests.rs::presence_check_reports_repair_for_partial_generations_offline` | carbon-runtime | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| repair | `crates/store/src/tests.rs::missing_and_same_length_corruption_are_detected_and_repaired` | carbon-store | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| repair | `crates/gpui-launcher/src/home_playback.rs::corrupt_preferences_are_repaired_without_panicking` | carbon-desktop-gpui | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| contention | `crates/session/src/reservation.rs::two_hosts_contend_only_for_the_same_instance` | carbon-session | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| contention | `crates/store/src/invariants.rs::content_leases_are_shared_but_block_exclusive_activation` | carbon-store | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| contention | `crates/content/src/tests.rs::mutations_are_busy_while_the_lease_is_held` | carbon-content | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| tampered-content | `crates/content/src/tests.rs::enable_refuses_changed_size_and_digest_without_moving` | carbon-content | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| tampered-content | `crates/vanilla/src/tests.rs::invalid_manifest_entries_and_damaged_payload_never_publish_a_binding` | carbon-vanilla | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| tampered-content | `crates/runtime/src/tests.rs::pin_verification_rejects_length_digest_and_cancellation` | carbon-runtime | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| tampered-content | `crates/store/src/tests.rs::missing_and_same_length_corruption_are_detected_and_repaired` | carbon-store | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| interrupted-updates | `crates/vanilla/src/game/tests.rs::interrupted_copy_and_publish_restore_previous_view_and_user_state` | carbon-vanilla | Build and test (Windows x64)<br>Build and test (Linux x64) | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| interrupted-updates | `crates/profiles/src/tests.rs::interrupted_write_or_blocked_staging_preserves_valid_profiles` | carbon-profiles | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| interrupted-updates | `crates/store/src/invariants.rs::interrupted_backup_scratch_is_discarded_before_publish` | carbon-store | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| interrupted-updates | `crates/session/src/windows_state/tests.rs::unmarked_state_survives_an_interrupted_initial_enrollment` | carbon-session | Build and test (Windows x64) | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| lease-recovery | `crates/session/src/reservation.rs::lost_owner_without_a_live_boundary_is_recovered` | carbon-session | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| lease-recovery | `crates/session/src/windows/registry.rs::recovery_retains_live_and_unmarked_records_and_retires_a_leased_orphan` | carbon-session | Build and test (Windows x64) | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| lease-recovery | `crates/runtime/src/tests.rs::launch_lease_verifies_managed_java_without_writing_and_holds_the_lock` | carbon-runtime | All six | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| supervisor-descendants | `crates/session/src/windows/sandbox/job.rs::root_exit_is_distinct_from_job_drain` | carbon-session | Build and test (Windows x64) | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| supervisor-descendants | `crates/session/src/windows/sandbox/job.rs::a_qualified_limit_refuses_an_extra_member_and_reports_the_reason` | carbon-session | Build and test (Windows x64) | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| supervisor-descendants | `crates/session/src/windows/sandbox/runs.rs::stopping_one_run_leaves_another_live` | carbon-session | Build and test (Windows x64) | 812abca9c8040132fb442e12cdea69edd5a65ff9 | No |
| supervisor-descendants | `native:scripts/linux-supervision.py` | n/a | Native Linux host | Pending | Native Linux host (Bubblewrap user and PID namespaces; WSL2 evidence is recorded separately and does not satisfy this row) |

## Platform and hardware notes

- The six `Build and test` jobs are native hosted runners: Windows x64, Windows
  ARM64, Linux x64, Linux ARM64, macOS Intel and macOS Apple Silicon. See
  [`docs/ci.md`](ci.md) for the runner table.
- Windows-only tests are compiled on Windows x64 because the session sandbox and
  private-state modules are gated on `windows` and `target_arch = "x86_64"`. They do
  not run on Windows ARM64.
- `cancelled_managed_java_preparation_publishes_no_runtime_or_choice` and
  `interrupted_copy_and_publish_restore_previous_view_and_user_state` are gated on
  x86_64 Windows or Linux, so macOS and ARM64 jobs do not run them.
- `scripts/linux-supervision.py` is the existing Linux process-tree fixture from
  [`docs/linux-supervision.md`](linux-supervision.md). Its WSL2 observations are not
  a physical Linux result. The native Linux host run remains open in `CDESK-74`.
- The tree has no application updater. `interrupted-updates` maps the interrupted
  publication and generation-update paths that install, profile, store and session
  code actually exposes.

## Open gaps

1. The hosted rows record `812abca9c8040132fb442e12cdea69edd5a65ff9` from
   [Desktop CI run 50248242622](https://github.com/carbon-mine/carbon-desktop/actions/runs/50248242622):
   all six `Build and test` jobs and the gate passed on that tree on 18 December 2026.
   The native Linux row in gap 2 stays `Pending`.
2. Run the native Linux supervision and descendant matrix on a physical Linux host
   and record the host, kernel, sandbox mode and observed parent/child termination.
3. Add deterministic coverage only for genuine gaps. The matrix currently maps
   existing tests; it does not add fixtures.
