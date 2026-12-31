# Packaging qualification matrix

> Historical record. The GPUI launcher, playback assets and associated review tools were retired after [585d54ae](https://github.com/carbon-mine/carbon-desktop/tree/585d54aec305c4884335397a062d98531d87892c). Paths and commands below refer to that revision. Use the [current runbook](https://github.com/carbon-mine/carbon-desktop/blob/main/docs/implementation.md) for Tauri.


This historical inventory covers GPUI before the switch. For the current Tauri development package and its limitations see the [runbook](implementation.md).

This document records what the repository can prove about the seven CDESK-64 packaging checks for the shipping GPUI artifact on Windows x64/ARM64 and Linux x64/ARM64. It is an evidence inventory, not a release approval and not a plan. No build, install, upgrade or uninstall was run to produce it, and every status below cites a repository line that was read verbatim.

Status vocabulary:

- *verified by file X* — a repository file records an observed result.
- *documented only* — contract, gate or plan text with no recorded run.
- *missing* — nothing exists to qualify.

No packaging cell below reaches *verified by file*. The only recorded results name git-ignored artifacts absent from this checkout (`docs/handoff.md:113-116`; `.gitignore:1`, `.gitignore:5`) and a WSL2 render that hosted or virtual evidence never upgrades into hardware qualification (`docs/wsl-window.md:3`; `docs/release-gates.md:24`, `:43`).

## Check matrix

| Check | Windows x64 | Windows ARM64 | Linux x64 | Linux ARM64 |
| --- | --- | --- | --- | --- |
| Install | *Documented only.* Installer target `nsis` is declared for the retired shell only (`src-tauri/tauri.conf.json:26-36`); the historical installer version is 0.0.0 (`docs/handoff.md:114`) and the executable also runs unpackaged (`docs/implementation.md:25`). No signed installer is published and clean-machine launch is open (`docs-site/src/content/docs/getting-started/install.mdx:10`, `:38`). | *Missing.* The same single bundle declaration names no ARM64 target (`src-tauri/tauri.conf.json:26-36`); CI builds and tests the binary on six platform legs (`.github/workflows/desktop-ci.yml:25-40`), which is not a package. | *Documented only.* `deb` is declared for the retired shell (`src-tauri/tauri.conf.json:26-36`) and bundled unsigned (`scripts/linux-package.sh:41`); native install, rendering, picker and gameplay are still owed (`docs/linux-build.md:111`). | *Missing.* No ARM64 package path exists (`src-tauri/tauri.conf.json:26-36`); the CI leg builds the binary only (`.github/workflows/desktop-ci.yml:25-40`). |
| Upgrade | *Documented only.* Upgrade preservation is a contract (`docs/retention.md:26`); evidence is assigned to CDESK-31/CDESK-48 (`docs/retention.md:44`); packaged relaunch is still a discovery row (`docs/discovery/README.md:100`). | *Missing.* No ARM64 package exists to upgrade (`src-tauri/tauri.conf.json:26-36`). | *Documented only.* The retention contract is platform-generic (`docs/retention.md:26`, `:44`); no package-level upgrade run is recorded. | *Missing.* No ARM64 package exists to upgrade (`src-tauri/tauri.conf.json:26-36`). |
| Signing | *Documented only.* Owner-gated: unsigned development builds are not release artifacts (`docs/release-gates.md:23`) and the distribution signing gate applies to anything published outside local development (`docs/release-gates.md:36`). No signing configuration exists. | *Missing.* No package and no signing path (`docs/release-gates.md:36`; `src-tauri/tauri.conf.json:26-36`). | *Documented only.* Same gate (`docs/release-gates.md:23`, `:36`); the only bundling script passes `--no-sign` (`scripts/linux-package.sh:41`) and the published executable is unsigned (`docs-site/src/content/docs/getting-started/install.mdx:38`). | *Missing.* No package and no signing path (`docs/release-gates.md:36`; `src-tauri/tauri.conf.json:26-36`). |
| Updater recovery | *Missing.* No updater component or channel exists (`docs/adr/0004-user-documentation-site.md:9`, `:48`); `ClientUpdateRequired` is a catalog 410 response, not self-update (`crates/catalog/src/search_response.rs:145`). | *Missing.* No updater component for any target (`docs/adr/0004-user-documentation-site.md:9`). | *Missing.* No updater component or channel (`docs/adr/0004-user-documentation-site.md:9`, `:48`). | *Missing.* No updater component for any target (`docs/adr/0004-user-documentation-site.md:9`). |
| Uninstall | *Documented only.* Uninstall removes only what the platform installer defines and must not be described as deleting player data (`docs/retention.md:27`); no full-removal flow exists today (`docs/retention.md:42`). | *Missing.* No ARM64 installer or uninstaller exists (`src-tauri/tauri.conf.json:26-36`). | *Documented only.* Same contract (`docs/retention.md:27`); native installer retention is explicitly unqualified (`docs/storage-repair.md:102`). | *Missing.* No ARM64 installer or uninstaller exists (`src-tauri/tauri.conf.json:26-36`). |
| Dependency and asset notices | *Documented only.* Bundled Home views carry licences and attribution requirements (`design-system/landscapes/NOTICE.md:5`, `:21`); the JDK comes from Eclipse Adoptium releases with its own notices (`docs/runtime.md:31`); asset and licence review is a release-evidence row (`docs/release-gates.md:21`). | *Missing.* No package and no ARM64 notice manifest (`src-tauri/tauri.conf.json:26-36`). | *Documented only.* Deb `depends` exists only for the retired shell (`src-tauri/tauri.linux.conf.json:6`); package inspection verified the deb contents but not distribution notices (`docs/linux-build.md:102`); launcher-reuse terms remain an owner gate (`docs/roundtrip-mrpack.md:198`). | *Missing.* No package and no ARM64 dependency metadata (`src-tauri/tauri.linux.conf.json:6`). |
| Maintenance of shipped helpers | *Documented only.* No bundle resources or external binaries are declared (`src-tauri/tauri.conf.json:26-36`); the Java helper is compiled by the developer script with the installed JDK rather than shipped (`docs/implementation.md:36`). | *Missing.* No ARM64 package or shipped helper set (`src-tauri/tauri.conf.json:26-36`). | *Documented only.* WebKit, portal and sandbox helpers are system-provided and were observed only under WSL (`docs/wsl-window.md:11`, `:15`); no package ships or maintains them. | *Missing.* No ARM64 package or shipped helper set (`src-tauri/tauri.conf.json:26-36`). |

## Owner-gated rows

These rows cannot be advanced by repository text, CI, WSL or Xvfb. They require the named owner in the manual gate registry of [Release promotion gates](release-gates.md).

| Row | Gate reference |
| --- | --- |
| Signing and provenance | Distribution signing gate (`docs/release-gates.md:36`); signing evidence row (`docs/release-gates.md:23`). |
| Native install and uninstall on physical hardware | Windows, Linux and macOS native hardware qualification gates (`docs/release-gates.md:32-34`); manual hardware and provider evidence row (`docs/release-gates.md:24`). |
| Package-level dependency and asset notice review | Asset and licence review row (`docs/release-gates.md:21`); dependency and provenance review row (`docs/release-gates.md:22`). |
| Provider and account claims | Provider/account gate (`docs/release-gates.md:35`). |

## Top gap: no qualified GPUI distribution package

GPUI was the only active frontend (`AGENTS.md:3`, `docs/implementation.md:3`), and CI builds, tests and lints that artifact on six platform legs (`.github/workflows/desktop-ci.yml:25-40`). The Tauri bundles and `scripts/linux-package.sh` now build the current development launcher. The historical GPUI inventory below predates that switch. The [disposable GPUI amd64 assembler](distribution-qualification.md#disposable-linux-amd64-assembler) covers unsigned archive inspection only. Installation, upgrade, removal and notice qualification remain open for the shipping package.

## Must not be claimed

- Publication or release of any distributable. Release promotion is a separate owner approval, and merge to `main` is not release promotion (`docs/release-gates.md:11`, `:44`).
- Signing, notarization or provenance qualification. Unsigned development builds are not release artifacts (`docs/release-gates.md:23`).
- An owner-gated manual gate credited to CI, WSL or Xvfb. Hosted and virtual runs never replace physical hardware or provider qualification (`docs/release-gates.md:24`, `:43`).
- A stable or nightly release channel. The public channel vocabulary is exactly **Current** (`docs/adr/0004-user-documentation-site.md:9`).
- Production gameplay qualification from CI. A green hosted run is build, test and lint evidence only (`docs/release-gates.md:42`; `docs/performance-protocol.md:22`).
- That uninstall deletes player data. That holds only where implemented, disclosed and natively verified per platform (`docs/retention.md:27`).
- That recorded package hashes are independently verified here. They name git-ignored artifacts absent from this checkout (`docs/handoff.md:113-116`; `docs/linux-build.md:99-100`; `.gitignore:1`, `.gitignore:5`).

## Related documents

- [Release promotion gates](release-gates.md) for the gate tiers, evidence rows, manual gate registry and prohibitions.
- [Data retention contract](retention.md) for upgrade, uninstall and reinstall guarantees.
- [Linux development package](linux-build.md) for the historical Tauri package record.
- [Build, run and review](implementation.md) for the retired-shell build notes.
- [Launcher discovery](discovery/README.md) for the native checks still due.
- [WSL2 offscreen window check](wsl-window.md) for the non-qualifying Linux render.
- [Managed JDK and runtime contract](runtime.md) for notice-tree preservation and supported platforms.
- [GPUI native distribution qualification](distribution-qualification.md) for the wider qualification slices and pending records.
