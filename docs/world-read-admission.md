# Read admission for a pinned world

`carbon_lifecycle::world_writer::WorldReadGuard::try_acquire(&Dir)` takes a
nonblocking shared lock on the existing `session.lock` in an already pinned
ordinary save directory. Keep the returned guard through the source read and
call `verify` before using the result. The service uses no player-supplied child
path, reads no marker bytes, and performs no file creation, content writes, or
timestamp setters.

The caller validates and pins the world directory and its hierarchy. It must
hold the outer lifecycle guard, sorted per-instance leases, and applicable
view/run reservations before acquiring world guards. Any later profile/index
lock follows the owning transaction's reviewed order. Acquire all required
world guards before reading a multi-world source. Confirm that the selected
world is still the one intended by the transaction before publishing anything.
The [existing lease and recovery contract](world-backup-lease.md) and
[interoperability study](https://github.com/carbon-mine/carbon-desktop/pull/324)
cover the separate writer and journal requirements.

## Results

- **Busy** means a conflicting lock was observed. The caller waits for the
  world to close before starting a fresh operation.
- **Unavailable** includes a missing or unverified marker, links, a changed
  name or identity, an I/O refusal, and unknown native errors. The caller
  preserves the original and discards any pending copy result.
- **Unsupported** includes unqualified platforms, storage, and kernels
  without the required lock or mount information. There is no fallback to
  the lifecycle crate's application-wide lock.

A shared guard conflicts with a cooperating writer's exclusive lock on
the same marker. It permits other shared readers. The name is rechecked
against the held regular file, including device, file ID and link count.
That check detects some replacements and cannot make a hostile namespace
stable. Writers that ignore the marker can still change the world, and
run recovery and crash-safe publication are separate prerequisites.

## Platform scope

Windows obtains filesystem and volume identity from the open marker handle
and admits fixed local NTFS only. It takes the native Rust shared lock and
keeps a read handle that allows read/write sharing while disallowing delete
sharing. The Windows x64 witness used local NTFS with last-access updates
disabled on that host. Other access-time policies and network storage
remain unqualified. [Windows volume identification](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getfinalpathnamebyhandlew) · [Windows locking](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-lockfileex)

Linux matches the mount IDs of the pinned directory and marker with the
mount namespace, then admits ext4 only. It opens the marker without
following it, with nonblocking and no-atime flags. It uses a shared
`F_OFD_SETLK` record lock from the beginning through end of file. Access
that cannot honor the no-atime flag is refused. A status recheck performs
metadata queries and does not read the marker. Linux evidence comes from
WSL2 Ubuntu on ext4. A tmpfs refusal was also exercised. A native Linux
host, other filesystems, and mixed-host filesystem sharing remain open.
[Linux file status](https://man7.org/linux/man-pages/man2/statx.2.html) ·
[Linux record locking](https://man7.org/linux/man-pages/man2/fcntl_locking.2.html)

## Synthetic qualification

Run `cargo test --locked -p carbon-lifecycle`. For supported-volume evidence,
set `CARBON_WORLD_WRITER_REQUIRE_SUPPORTED=1` so an unqualified temporary
filesystem fails the positive controls. The run exercises missing markers,
hard links, native lock contention, multiple readers, read-only rechecks,
timestamps and bytes. Linux covers symlinks, replaced identities and tmpfs.
Windows covers refusal to rename the held marker.

To exercise an independent JVM, compile the synthetic
`WorldLockFixture` with the [interoperability probe](https://github.com/carbon-mine/carbon-desktop/pull/324/files)
using its `--compile-java` option. Point `CARBON_WORLD_WRITER_TEST_JAVA`
at a trusted local JDK or JRE and
`CARBON_WORLD_WRITER_TEST_CLASSES` at that generated class directory.
Then run `cargo test --locked -p carbon-lifecycle --test world_writer -- --ignored`.
The observed Windows x64 and WSL2 runs refused between Java and the service
in both directions and admitted the existing marker after the holder exited.
All paths under test came from fresh temporary storage. Backup, restore and
Clone with saves have no launcher entry point from this change.
