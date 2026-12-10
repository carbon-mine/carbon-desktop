<!-- SPDX-License-Identifier: MPL-2.0 -->

# Instance transaction lock-order qualification

A lifecycle operation can hold every required lock and still leave an
unfinished transaction when its process exits. The replacement owner needs
both observations: it can acquire the locks, and it can identify the remaining
journal and stage. An available lock alone cannot establish that copying or
publication completed.

## What the fixture exercises

The [integration test](../crates/lifecycle/tests/transaction_order.rs) uses
the production shared and exclusive guards for `personal/lifecycle.lock`.
Child processes also hold real nonblocking OS file locks on private fixture
files standing in for two instance leases, a selected view, a run fence and
the profile index. Each attempt opens independent handles. The parent waits
for each holder to signal that it reached the intended state before
contending, releasing it or terminating it.

The fixture order is outer library guard, all requested instances in ascending
canonical UUID order, view, run fence, then index. When a lower slot is busy,
each acquired inner handle is released in reverse order before releasing the
library guard. The fixture can take either a shared or an exclusive outer
guard. These alternatives expose the effect of the library-wide lock on
unrelated instances.

| Forced condition | Observed result |
| --- | --- |
| Independent holder occupies A, B, view, run fence or index in turn | Acquisition identifies the busy slot. The next owner can reacquire the earlier slots. The journal remains absent and private save, shared object and profile canaries retain their bytes. |
| Both A and B occupied; caller asks for B then A or A then B | Both attempts report A first. |
| Run fixture holds shared outer guard and A | An exclusive outer request for B stops at the library lock. Shared outer plus B succeeds. Shared outer requesting both stops at A. |
| Reader sees intent one under the index lock and releases it | Another process takes the outer/instance/index locks in order and writes intent two. The first reader gets busy while that writer holds the locks and reads intent two after retry. |
| Parent terminates the child before its journal write | All guards become available. The journal and stage are absent. |
| Parent terminates the child after the journal sync | All guards become available. The planned intent survives and the stage remains absent. |
| Parent terminates the child after syncing the first stage block | All guards become available. The intention and partial bytes survive. The existing profile and shared/sibling canaries remain intact. |

## Linux guard release

Repeated WSL2 ext4 runs exposed a false busy result when the test immediately
reacquired the outer lifecycle guard after failure at a lower slot.
A controlled trial compiled the original guard from `008cad9`. A child retained
the same open file description across exec solely for this trial. Before the
parent dropped its guard, an independent acquisition was busy in both builds.
With the original close-only guard, it remained busy after the parent dropped
its guard and became available when the child exited. With explicit unlock at
guard scope exit on Linux, it became available while the child still held its
descriptor. An ordinary fork can briefly retain an open description before
close-on-exec takes effect. The controlled trial reproduces that mechanism
without relying on the duration of that interval.

The Unix regression duplicates the open description to hold that condition
deterministically, then checks exclusive and shared owner release. A separate
shared owner continues to exclude writers until its own guard drops. Unix
guards explicitly unlock only in the process that acquired them. Apple's
documented `flock` sharing across fork and duplicate descriptors has the same
relevant lifetime. The synthetic lower slots also release explicitly at scope
exit. Downstream services must qualify the corresponding real guards. [Rust
file lock contract](https://doc.rust-lang.org/std/fs/struct.File.html#method.try_lock)
and [Apple flock manual](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/flock.2.html).
The Linux game-preparation guard uses the same scope-release approach in
[PR #319](https://github.com/carbon-mine/carbon-desktop/pull/319).

## Conditions and integration boundary

Use `cargo test --locked -p carbon-lifecycle` to run the original lock tests,
the Unix guard regression, and four process scenarios. A fifth integration
test entry is the child executable's fixture entry point. Run
`cargo clippy --locked -p carbon-lifecycle --all-targets -- -D warnings`
for the same package.

The local runs used native Windows x64 build 26300, NTFS and Rust 1.99.1,
and Ubuntu x86_64 under WSL2 kernel 6.6.87.2 with ext4 temporary storage and
Rust 1.96.0. The final four-scenario test binary passed 50 consecutive runs
on Windows and 600 on WSL ext4 with the default parallel test harness. Each
process and data file belonged to a disposable root. The terminated holder
had no descendant retaining its descriptors. Forced exit skips Rust
destructors: a surviving inherited reference can still keep a lock busy, in
which case recovery must remain fenced. Power loss remains unqualified.

Keep the global guard as a conservative gate until every activity that can
access a selected instance participates in the combined protocol. Per-instance
leases beneath a shared global guard could then allow unrelated work.
Production callers still need to integrate real run and view leases, release
the profile lock before retrying recovery, revalidate the selected IDs and
intent, and account for concurrent world writers. The fixture opens no
`session.lock` and makes no claim about JVM interoperability. [World-writer
study](https://github.com/carbon-mine/carbon-desktop/pull/324)

Before enabling save copies, obtain the compatible writer guards for all
selected worlds through their pinned source directory handles and hold them
across the source read. Keep any brief index acquisition ordered after the
required admission guards. Qualify source, destination and stale-run
recovery with the actual service composition. The separate [reservation
primitive](https://github.com/carbon-mine/carbon-desktop/pull/325) recognizes
an interrupted destination. The owning clone or backup transaction must still
verify its completion marker or manifest before publication or cleanup.
