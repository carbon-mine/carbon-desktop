<!-- SPDX-License-Identifier: MPL-2.0 -->

# Detecting active Minecraft world writers

This is a research and qualification record for CDESK-32 and CDESK-47 at Carbon Desktop `008cad9c`. It covers the lock used by the pinned vanilla clients and interoperability between independent processes. The probe runs only an original synthetic Java fixture and native test code. It does not launch Minecraft or read an existing save.

## Mojang implementation

I retrieved each selected entry from the [Mojang version manifest](https://piston-meta.mojang.com/mc/game/version_manifest_v2.json), verified the version JSON against the manifest SHA-1, and checked client byte length and SHA-1 against that JSON. I also checked the mapping length and SHA-1 for the four obfuscated versions. The Temurin 25 toolchain's `javap -p -c -constants` inspected `DirectoryLock` and `LevelStorageSource$LevelStorageAccess` in the verified files. Version 26.3 already contains named classes. The binaries, mappings and disassembly stay out of the repository. [Mojang's discussion of unobfuscated Java jars](https://www.minecraft.net/en-us/article/removing-obfuscation-in-java-edition)

| Version | Declared Java | Verified client SHA-1 | Exact Mojang metadata |
| --- | --- | --- | --- |
| 1.20.1 | 17 | `0c3ec587af28e5a785c0b4a7b8a30f9a8f78f838` | [1.20.1](https://piston-meta.mojang.com/v1/packages/2a5ae2aba40fb5eaba6f00148809474a619b0b57/1.20.1.json) |
| 1.20.4 | 17 | `fd19469fed4a4b4c15b2d5133985f0e3e7816a8a` | [1.20.4](https://piston-meta.mojang.com/v1/packages/44965237b28bbd60dee3ce58742973fdb475be57/1.20.4.json) |
| 1.21.1 | 21 | `30c73b1c5da787909b2f73340419fdf13b9def88` | [1.21.1](https://piston-meta.mojang.com/v1/packages/4ff15ed09cdf54e6fc68fed9f24ac0b6a5cad437/1.21.1.json) |
| 24w14a | 21 | `d563d2e57a0347e112be17c6bc1b437ad27b67fa` | [24w14a](https://piston-meta.mojang.com/v1/packages/53d250e601f0d9aa264d6c4e9f8b37494bce0856/24w14a.json) |
| 26.3 | 25 | `e877b6a07acd633fb3bb475002175cec036e7b87` | [26.3](https://piston-meta.mojang.com/v1/packages/d435b2abfa93b5c4170d29db9c1b1b07d82d4e51/26.3.json) |

This table records an unscripted manual inspection; the inspection date was not recorded. The five package URLs were captured by 10 December 2026, the date of the commit that introduced this record; the exact retrieval dates were not recorded.

All five exhibited the same relevant calls. World access opens `session.lock` directly inside the chosen world directory with create and write access. It writes and forces a marker before taking an exclusive whole-file `tryLock()`. An overlapping lock prevents obtaining the world access object. The successful access retains the lock until close. The lock check used for observing existing worlds opens without create and, in known 1.20.x code, takes a shared lock on the first byte of the file; that shared range lock conflicts with the exclusive whole-file admission lock. In the five inspected versions its missing-file path returns unlocked and its access-denied path returns locked. That check releases any lock it obtains before returning, so it cannot reserve a world for a later copy. [Java FileChannel lock contract](https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/nio/channels/FileChannel.html#tryLock())

The existence or contents of `session.lock` are insufficient to decide whether a writer is active. The marker write precedes acquisition and the file can remain after a process exits. Use an operating-system lock result on the same file identity. A failed JVM admission can still have attempted to write the marker. [Java FileLock platform contract](https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/nio/channels/FileLock.html)

## Independent process results

| Check | Native Windows x64, NTFS | WSL2 Ubuntu, ext4 |
| --- | --- | --- |
| Java holder against a second JVM | Busy | Busy |
| Java holder against Rust `File::try_lock` | Busy | Rust acquired despite Java holding the lock |
| Rust standard holder against Java | Busy | Java acquired despite Rust holding its standard lock |
| Java holder against POSIX process record lock | Outside this platform | Busy |
| Java holder against Linux OFD record lock | Outside this platform | Busy |
| Process record holder against Java after a distinct descriptor to the file closed in the holder | Outside this platform | Java acquired |
| OFD holder against Java after a distinct descriptor to the file closed in the holder | Outside this platform | Java remained busy |
| Independent write to synthetic `level.dat` while Java holds the lock | Succeeded | Succeeded |
| Forced exit of the fixture writer | Marker remained and both probes could acquire | Marker remained and both probes could acquire |

Windows 11 Pro build 26300 used Rust 1.99.1 and Temurin 25. The launcher-managed runtime pin is 25.0.5.1+2 (`crates/runtime/src/artifact.rs:85`); the probe build actually exercised was not recorded. WSL2 kernel `6.6.87.2-microsoft-standard-WSL2` used Rust 1.96.0, Temurin 17.0.21.1+2 and an ext4 temporary directory; OpenJDK 17.0.2 was the WSL runtime for the interop run, not the `javap` inspector. A valid idle file could be acquired from both languages. The native probe classified the missing file and a directory at that path as unavailable and did not create a missing marker. The WSL control also refused a symbolic link. Windows junctions, ACL denials, busy file opens, macOS, native Linux, network filesystems and Windows/WSL use of the same mounted save were outside this run.

The matrix came from two probe invocations, one per JDK, because the probe accepts a single `--java`/`--javac` pair per run (`scripts/probe-world-writer-locks.py:254`). The Windows 11 invocation with Temurin 25 produced the Windows NTFS column: the Java-holder rows against a second JVM, against Rust `File::try_lock` and against the Rust standard lock, plus the independent-write and forced-exit rows. The WSL2 invocation with OpenJDK 17.0.2 produced the whole ext4 column, including the four POSIX and OFD record-lock rows that are outside the Windows platform. No Java 21 runtime was exercised even though 1.21.1 and 24w14a declare Java 21.

The Windows result is consistent with the JVM and Rust using `LockFileEx`. On Linux OpenJDK uses a POSIX record lock but Rust's standard file lock uses `flock`. On local Linux filesystems these mechanisms can be independent. Linux `F_OFD_SETLK` conflicts with a JVM process record lock while binding the Carbon side to its open file description. A traditional process lock can be released by closing a different descriptor for the same file in that process, as the control demonstrated. [Windows OpenJDK source](https://github.com/openjdk/jdk/blob/jdk-25%2B36/src/java.base/windows/native/libnio/ch/FileDispatcherImpl.c) · [Unix OpenJDK 17 source](https://github.com/openjdk/jdk17u/blob/master/src/java.base/unix/native/libnio/ch/FileDispatcherImpl.c) · [Unix OpenJDK 25 source](https://github.com/openjdk/jdk/blob/jdk-25%2B36/src/java.base/unix/native/libnio/ch/UnixFileDispatcherImpl.c) · [Rust file locks](https://doc.rust-lang.org/std/fs/struct.File.html#method.try_lock) · [Linux flock](https://man7.org/linux/man-pages/man2/flock.2.html) · [Linux record locks](https://man7.org/linux/man-pages/man2/fcntl_locking.2.html)

## Implications for clone and backup

- Use the Carbon lifecycle/run reservation for cooperating Carbon operations. It covers a different resource from `session.lock`. The installed-view lease protects prepared content. [World backup lease contract](../world-backup-lease.md) · [Instance clone contract](../selective-clone.md)
- Treat a compatible held world lock as evidence about vanilla and other writers that acquire an overlapping lock on the same file object. The Windows candidate is an exclusive nonblocking `LockFileEx` operation on the opened marker. The Linux candidate is an exclusive nonblocking whole-file `F_OFD_SETLK` operation. On Linux, unsupported OFD locking is an unavailable result. The Carbon lifecycle crate's standard `flock` guard is separate from that world probe.
- Resolve the source and lock relative to a pinned ordinary directory. A real service needs no-follow opens and identity checks for the held file and save directory. Hold successful locks through the source read. For an operation spanning multiple worlds, check the bounded set and hold the required locks together. A successful check followed by release leaves an admission race.
- A recognizable world with an absent, linked or unreadable lock, unknown save layout, or unsupported filesystem stays unavailable. A compatible lock conflict stays busy. Report a safe reason, preserve the source and publish no copied record on either outcome. Keep `session.lock` out of the copy. The test harness checks its own synthetic paths and is independent of the production no-follow and recovery implementation.
- Uncooperative editors, mod code using other locking schemes, cloud sync, manual writes, or save and lock replacement can still change data. The external lock is advisory for this decision even on Windows, where the protection applies to the locked byte range of the marker. An acquired world lock does not establish a consistent snapshot or certify that a process drain completed. Save-copy and restore acceptance still needs the reviewed run-admission and recovery contract, platform-specific no-follow evidence, and native game tests with disposable worlds. [Microsoft LockFileEx](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-lockfileex) · [Java FileLock](https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/nio/channels/FileLock.html)

## Reproduce

The [standalone probe](../../scripts/probe-world-writer-locks.py) creates an ephemeral working directory. It compiles its own fixture and Rust probe, plus a small C control on Linux. It takes no source-save path. Run with Python, Rust 1.89+, Java 17+ and its compiler, and a C compiler on Linux.

```powershell
python scripts/probe-world-writer-locks.py --java C:/path/to/jdk/bin/java.exe --javac C:/path/to/jdk/bin/javac.exe
```

```sh
TMPDIR=/tmp python3 scripts/probe-world-writer-locks.py --java /path/to/jdk/bin/java --javac /path/to/jdk/bin/javac
```

For a WSL JRE without a compiler, `--compile-java <fixture-class-dir>` on a trusted JDK emits the original test class targeting Java 17. Supply only that class with `--class-dir <fixture-class-dir>` to the WSL invocation. The WSL evidence used the checksum-verified [Temurin Linux x64 JRE 17.0.21.1+2](https://github.com/adoptium/temurin17-binaries/releases/tag/jdk-17.0.21.1%2B2) and kept the generated test files on ext4.
