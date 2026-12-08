# Packaging qualification matrix

This document records what the repository can prove about the seven CDESK-64 packaging checks for the shipping GPUI artifact on Windows x64/ARM64 and Linux x64/ARM64. It is an evidence inventory, not a release approval and not a plan. No build, install, upgrade or uninstall was run to produce it; every status below comes from a cited repository file.

Status vocabulary:

- *verified by file X* — a repository file records an observed result.
- *documented only* — contract, gate or plan text with no recorded run.
- *missing* — nothing exists to qualify.

No packaging cell below reaches *verified by file*. The only recorded results are package hashes for git-ignored artifacts absent from this checkout (`docs/handoff.md:113-116`, `docs/linux-build.md:97-100`) and a WSL2 render that the cited document excludes from native qualification (`docs/wsl-window.md:21`).

## Check matrix

| Check | Windows x64 | Windows ARM64 | Linux x64 | Linux ARM64 |
| --- | --- | --- | --- | --- |
| Install | *Documented only.* Unsigned development NSIS at version 0.0.0 (`docs/implementation.md:7`), run without installing (`docs/implementation.md:25`); no published installer, clean-machine launch open (`docs-site/src/content/docs/getting-started/install.mdx:10`, `:38`). | *Missing.* No ARM64 package path is recorded; the only bundle config targets the retired shell (`src-tauri/tauri.conf.json:26-36`), and CI builds the binary only (`.github/workflows/desktop-ci.yml:20`, `:213`). | *Documented only.* Unsigned deb (`scripts/linux-package.sh:41`); WSL2/Xvfb render only, non-qualifying (`docs/wsl-window.md:3`, `:21`); native install still owed (`docs/linux-build.md:111`). | *Missing.* Same absent package path (`src-tauri/tauri.conf.json:26-36`); CI builds the binary only (`.github/workflows/desktop-ci.yml:20`, `:213`). |
| Upgrade | *Documented only.* Upgrade preservation is a contract (`docs/retention.md:26`); evidence is assigned to CDESK-31/CDESK-48 (`docs/retention.md:44`); disposable upgrade runs remain due (`docs/discovery/README.md:100`). | *Missing.* No ARM64 package exists to upgrade (`src-tauri/tauri.conf.json:26-36`). | *Documented only.* The contract is platform-generic (`docs/retention.md:26`, `:44`); no package-level upgrade run is recorded. | *Missing.* No ARM64 package exists to upgrade (`src-tauri/tauri.conf.json:26-36`). |
| Signing | *Documented only.* Owner-gated; unsigned builds are not release artifacts (`docs/release-gates.md:55`), owner `OW-SIGN` (`docs/release-gates.md:39`); no signing configuration exists. | *Missing.* No package or signing path (`docs/release-gates.md:55`; `src-tauri/tauri.conf.json:26-36`). | *Documented only.* Same gate and owner (`docs/release-gates.md:55`, `:91`); the only bundling script passes `--no-sign` (`scripts/linux-package.sh:41`). | *Missing.* No package or signing path (`docs/release-gates.md:55`; `src-tauri/tauri.conf.json:26-36`). |
| Updater recovery | *Missing.* No updater section in `src-tauri/tauri.conf.json:26-36`; `ClientUpdateRequired` is a catalog 410 response (`crates/catalog/src/search_response.rs:145`), not self-update; channels are deferred (`docs/adr/0004-user-documentation-site.md:9`, `:48`). | *Missing.* No updater component or channel for any target (`docs/adr/0004-user-documentation-site.md:9`). | *Missing.* No updater component exists (`docs/adr/0004-user-documentation-site.md:9`, `:48`). | *Missing.* No updater component or channel for any target (`docs/adr/0004-user-documentation-site.md:9`). |
| Uninstall | *Documented only.* Contract (`docs/retention.md:27`); no removal UI or full-removal flow today (`docs/retention.md:42`); platform-honesty boundary (`docs/retention.md:62`); no custom NSIS uninstaller in `src-tauri/`. | *Missing.* No ARM64 installer or uninstaller exists (`src-tauri/tauri.conf.json:26-36`). | *Documented only.* Same contract (`docs/retention.md:27`, `:62`); installer retention is explicitly not qualified (`docs/storage-repair.md:102`); no package maintenance script is verified. | *Missing.* No ARM64 installer or uninstaller exists (`src-tauri/tauri.conf.json:26-36`). |
| Dependency and asset notices | *Documented only.* Notice sources exist (`design-system/landscapes/NOTICE.md:5-21`, `docs/runtime.md:31`); strict notice-copy tests exist (`docs/runtime.md:107`); bundled asset/license review is owner-gated (`docs/release-gates.md:53`). | *Missing.* No package and no ARM64 notice manifest (`src-tauri/tauri.conf.json:26-36`). | *Documented only.* Deb `depends` exists only for the retired shell (`src-tauri/tauri.linux.conf.json:6`); observed GLIBC/GTK/WebKit needs (`docs/linux-build.md:102`); package-level review owner-gated (`docs/release-gates.md:53`); launcher-reuse terms unreviewed (`docs/roundtrip-mrpack.md:198`). | *Missing.* No package and no ARM64 dependency metadata (`src-tauri/tauri.linux.conf.json:6`). |
| Maintenance of shipped helpers | *Documented only.* Helper build version and package availability are named open native checks (`docs/discovery/README.md:121`); the Java fixture helper is compiled at runtime, not shipped (`docs/implementation.md:36`). | *Missing.* No ARM64 package or shipped helper set (`docs/discovery/README.md:121`). | *Documented only.* WebKit and portal helpers are system-provided, observed only under WSL (`docs/wsl-window.md:11-15`); package availability remains an open check (`docs/discovery/README.md:121`). | *Missing.* No ARM64 package or shipped helper set (`docs/discovery/README.md:121`). |

## Owner-gated rows

These rows cannot be advanced by repository text, CI, WSL or Xvfb. They require the named owner and the gate named in [Release promotion gates](release-gates.md).

| Row | Gate reference |
| --- | --- |
| Signing and provenance | `OW-SIGN` (`docs/release-gates.md:39`); distribution signing gate (`docs/release-gates.md:91`). |
| Native install and uninstall on physical hardware | `OW-WIN` and `OW-LINUX` (`docs/release-gates.md:40-41`); manual hardware qualification rows (`docs/release-gates.md:87-88`). |
| Package-level dependency and asset notice review | `OW-LEGAL` (`docs/release-gates.md:37`); asset and license review (`docs/release-gates.md:53`). |
| Provider and account claims | `OW-PROV` (`docs/release-gates.md:43`); provider/account gate (`docs/release-gates.md:90`). |

## Top gap: no GPUI packaging path

Every bundle and installer configuration in the tree belongs to the retired Svelte/Tauri shell: `src-tauri/tauri.conf.json:26-36` declares `nsis` and `deb` for version 0.0.0, `src-tauri/tauri.linux.conf.json:6` carries the retired deb dependencies, and `scripts/linux-package.sh:41` invokes the Tauri bundler with `--no-sign`. The shell is retired (`docs/implementation.md:3`), and CI builds and tests only the GPUI artifact (`.github/workflows/desktop-ci.yml:213-214`). No GPUI bundle metadata exists, so the "selected packages" for CDESK-64 have no packaging path and install, upgrade, uninstall and notice qualification have no package to qualify.

## Must not be claimed

- Publication or release of any distributable. Release promotion is a separate owner approval (`docs/release-gates.md:7`, `:26`, `:99`).
- Signing, notarization or provenance qualification. Unsigned builds are not release artifacts (`docs/release-gates.md:55`).
- An owner-gated manual gate credited to CI, WSL or Xvfb. Hosted and virtual runs never replace physical hardware or provider qualification (`docs/release-gates.md:98`; `docs/wsl-window.md:21`).
- A stable or nightly release channel. Both are deferred until a qualified channel exists (`docs/adr/0004-user-documentation-site.md:9`, `:48`).
- Production gameplay qualification from CI. A green CI run is build, test and lint evidence only (`docs/release-gates.md:97`; `docs/performance-protocol.md:22`).
- That uninstall deletes player data. That is valid only where implemented, disclosed and natively verified per platform (`docs/retention.md:27`, `:62`).
- That recorded package hashes are independently verified here. They name git-ignored artifacts absent from this checkout (`docs/handoff.md:113-116`; `docs/linux-build.md:97-100`).

## Related documents

- [Release promotion gates](release-gates.md) for the owner register, signing gate and prohibitions.
- [Data retention contract](retention.md) for upgrade, uninstall and reinstall guarantees.
- [Linux development package](linux-build.md) for the historical Tauri package record.
- [Build, run and review](implementation.md) for the retired-shell build notes.
- [Launcher discovery](discovery/README.md) for the native checks still due.
- [WSL2 offscreen window check](wsl-window.md) for the non-qualifying Linux render.
- [Managed JDK and runtime contract](runtime.md) for notice-tree preservation and supported platforms.
- [GPUI native distribution qualification](distribution-qualification.md) for the wider qualification slices and pending records.
