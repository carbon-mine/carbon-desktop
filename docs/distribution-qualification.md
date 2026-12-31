# GPUI native Windows and Linux distribution qualification

> Historical record. The GPUI launcher, playback assets and associated review tools were retired after [585d54ae](https://github.com/carbon-mine/carbon-desktop/tree/585d54aec305c4884335397a062d98531d87892c). Paths and commands below refer to that revision. Use the [current runbook](https://github.com/carbon-mine/carbon-desktop/blob/main/docs/implementation.md) for Tauri.


This document records the CDESK-64 GPUI-only qualification plan for native Windows and Linux distribution of the Carbon Desktop GPUI launcher. It is a qualification plan and evidence matrix, not release approval. Release publication remains a separate owner decision per [Release promotion gates](release-gates.md).

## Source and base

- Jira: [CDESK-64](https://carbonpanel.atlassian.net/browse/CDESK-64), comment `13193` (Atharv Naphade, 2026-12-01T11:42:52.280+1100), read during the original planning pass.
- Public main comparison: `ba30689` (`CDESK-47: define backup lease and recovery boundaries (#228)`) is the referenced public main commit; it does not contain this qualification document. This branch is based on `03bef540`, an ancestor of `ba30689` (`ba30689` includes `03bef540`, not the reverse).
- Base reviewed by the original plan: `origin/main` `16d802c0` as recorded in comment `13193`.
- Related gates: [Release promotion gates](release-gates.md), [Desktop CI](ci.md), [Linux development package](linux-build.md), [GPUI launcher](gpui.md), [GPUI shell](gpui-shell.md).

## Scope

Qualify the selected native Windows and Linux GPUI distribution paths for install, upgrade, signing, updater recovery, uninstall, dependency and asset notices, and maintenance of shipped helpers. Updater recovery and asset notices are explicit acceptance items.

This document covers the GPUI launcher (`carbon-desktop-gpui`) only. The legacy Svelte/Tauri desktop path is historical reference material, not a current distribution target.

## Reconciliation finding: legacy Tauri packaging script and WebKit dependencies (historical)

The checked-in Linux packaging script is a legacy Tauri path. It is not evidence for GPUI distribution qualification.

| Location | Observed historical state | GPUI-owned correction |
| --- | --- | --- |
| [`scripts/linux-package.sh:13-16`](../scripts/linux-package.sh) | Fails unless `dist/index.html` exists and instructs `bun run build`. | A GPUI package must not require the legacy Svelte `dist/` frontend artifact. |
| [`scripts/linux-package.sh:30-41`](../scripts/linux-package.sh) | Fingerprints `index.html`, `vite.config.ts`, `src`, `src-tauri`, `dist`, and builds `cargo build --locked --target "$target" -p carbon-desktop`. | The GPUI binary is `carbon-desktop-gpui` ([GPUI build/run](gpui.md#build-and-run), [`crates/gpui-launcher/src/main.rs`](../crates/gpui-launcher/src/main.rs)). Fingerprint/package inputs must be the GPUI-owned crate, locked Cargo inputs, and reviewed assets/licenses. |
| [`scripts/linux-package.sh:41-46`](../scripts/linux-package.sh) | Invokes the Tauri Debian bundler (`tauri ... --bundles deb`). | A GPUI-owned packaging path should produce a reviewable Linux artifact from the built `carbon-desktop-gpui` binary without Tauri bundling or WebView packaging. |
| [`scripts/linux-package.sh:37`](../scripts/linux-package.sh), [`docs/linux-build.md`](linux-build.md) | Require/describe GTK3, WebKitGTK 4.1, JavaScriptCoreGTK and Tauri bundler dependencies for the legacy package. | Treat WebKitGTK/JavaScriptCoreGTK/Tauri bundler dependencies as historical for that script. A GPUI-owned Linux package path must record only the runtime dependencies actually required by the built GPUI artifact (per [GPUI launcher](gpui.md) and measured package metadata), not inherited WebView assumptions. |

The [disposable Linux amd64 assembler](#disposable-linux-amd64-assembler) takes an existing locked GPUI build and derives library dependencies from its ELF. It has no Tauri build step.

## Non-goals

- No release publication.
- No macOS distribution claim (tracked separately by CDESK-78).
- No implicit gameplay qualification.
- No installer implementation or hosted artifact upload.
- No new scenery picker or scenery runtime-contract change.
- No bundling of credentials, personal libraries, game downloads, or private saves in packages or qualification artifacts.

## Anchors

| Anchor | Relevance |
| --- | --- |
| [`.github/workflows/desktop-ci.yml`](../.github/workflows/desktop-ci.yml) | Six-target Desktop CI matrix; build/test only. |
| [`docs/ci.md`](ci.md) | Desktop CI Gate, runner/target table, and note that native play, OS credential stores, and interactive accessibility need separate verification. |
| [`docs/release-gates.md`](release-gates.md) | PR/merge/release gate separation; signing/provenance evidence; manual Windows/Linux hardware gates; prohibitions against PR CI publishing packages or implying production gameplay qualification. |
| [`docs/linux-build.md`](linux-build.md) | Historical Linux Tauri/WebKitGTK review-package record; unsigned development artifact; do not treat as GPUI qualification evidence. |
| [`docs/gpui.md`](gpui.md) | GPUI build/run commands, review binary naming, startup marker, and current Linux/Windows handoff evidence boundaries. |
| [`scripts/linux-package.sh`](../scripts/linux-package.sh) | Historical Tauri Linux package script; stale for GPUI and not a qualification path. |
| [`scripts/stage-gpui-review-directory.py`](../scripts/stage-gpui-review-directory.py) | Local stdlib stager/validator for the portable review-directory slice; fixed-offset native-header identification, caller-supplied digest/revision checks and path checks. |
| [`crates/gpui-launcher/src/main.rs`](../crates/gpui-launcher/src/main.rs) | GPUI launcher binary entry point (`carbon-desktop-gpui`). |
| [`crates/gpui-launcher/src/scenery/package.rs`](../crates/gpui-launcher/src/scenery/package.rs) | Existing runtime scenery package contract; optional scenery remains independent. |
| [`docs/retention.md`](retention.md) | User data retention expectations relevant to upgrade/uninstall qualification. |

## Ordered qualification slices

| Slice | Status | Notes |
| --- | --- | --- |
| 1. Distribution matrix doc | In progress (this document) | Record artifact types/naming, SHA-256/provenance capture, supported OS/arch, and unsigned-development versus release-signed boundary, referencing `docs/release-gates.md`. |
| 2. GPUI-owned Linux packaging path | In progress | Disposable amd64 assembly and archive inspection only. Hosted installation and removal remain separate. |
| 3. Windows packaging prep | Pending | Document review/install path, icon and signing placeholders, install location/uninstall expectations, and checksum/metadata capture. |
| 4. Native qualification | Gated | Clean Windows and native Linux install, upgrade, uninstall, dependency, desktop integration, and updater-recovery runs on physical hardware. |

Parallel now: slices 1-3. Gated: slice 4 and signing/provenance evidence.

## First local portable review-directory slice (record)

This is the first local portable review-directory evidence record required before wider qualification claims. No release, installer, signing, or gameplay claim is made by this record.

| Field | Required evidence | Status / value |
| --- | --- | --- |
| Slice name | First local portable review-directory slice | Planned (no slice recorded) |
| Native targets | Windows PE (`x86_64-pc-windows-msvc` or selected Windows target), Linux ELF (`x86_64-unknown-linux-gnu` or selected Linux target), macOS Mach-O target named only for artifact-format completeness; macOS distribution remains out of scope for CDESK-64. | PE/ELF required for this ticket; Mach-O named but not qualified here |
| Revision | Exact tested commit SHA / branch context | Not captured in this doc revision (record at execution time) |
| Path | Local review-directory path containing only the reviewed portable artifacts and metadata | Not captured (no CDESK-64 portable review-directory slice recorded; `gpui.md` holds separate review artifacts) |
| Digest | SHA-256 for every artifact in the slice | Not captured |
| Locked-build smoke | Locked build command/output reference for `carbon-desktop-gpui` and smoke launch marker/result for the exact artifact | Not captured |
| Synthetic wrong-target check | Attempt/use of wrong OS/arch artifact must be rejected and recorded | Pending (Not Run) |
| Synthetic wrong-hash check | Digest mismatch must be rejected and recorded (`--expect-sha256` against a deliberately wrong digest) | Pending (Not Run) |
| Synthetic unsafe-path check | Unsafe archive/path traversal or unsafe review-directory path case must be rejected and recorded | Pending (Not Run) |

Evidence rule: record only observed local results. Do not backfill digests, paths, or smoke outcomes without an execution record.

## Local review-directory stager/validator (tooling)

[`scripts/stage-gpui-review-directory.py`](../scripts/stage-gpui-review-directory.py) is stdlib-only tooling for the record above. It does not build, sign, install, publish, download, launch or update anything, and running it does not fill an evidence row until an observed result is recorded.

It copies one explicitly reviewed `carbon-desktop-gpui` executable plus named notice files into a directory it creates, then writes `review-manifest.json` with the target triple, detected native container (PE/ELF/Mach-O), detected architecture, byte count, SHA-256, caller-supplied source revision and a count of inspected flat scenery files. The manifest contains no timestamp, hostname, absolute user path or other personal data. Notice file basenames are copied into the review directory and recorded in the manifest, so use reviewed notice names that do not disclose private local paths or identities.

Reproducible usage (create the parent directory first, for example `mkdir -p .review` on Linux or `mkdir .review` on Windows; the tool refuses an existing `--output`). Use a trusted parent path you control; the tool creates only the final output directory inside that existing parent and never writes outside it. The example below assumes a native Linux x64 host where the documented locked debug build has already been produced with `cargo build --locked -p carbon-desktop-gpui -j 3` (see [GPUI build/run](gpui.md#build-and-run)), so the reviewed executable is `target/debug/carbon-desktop-gpui`. Compute `--sha256` from that exact reviewed binary and use the tested 40-character commit SHA as `--source-revision`. If the directory is staged on Windows, the staged Linux binary will not carry a POSIX execute bit; set it on the target POSIX host before use (`chmod +x carbon-desktop-gpui`) or restage on POSIX.

```sh
mkdir -p .review
python3 scripts/stage-gpui-review-directory.py \
  --binary target/debug/carbon-desktop-gpui \
  --target x86_64-unknown-linux-gnu \
  --sha256 <64-character reviewed SHA-256> \
  --source-revision <40-character tested commit SHA> \
  --notice LICENSE \
  --output .review/cdesk64-linux-x64

python3 scripts/stage-gpui-review-directory.py --validate .review/cdesk64-linux-x64 \
  --expect-target x86_64-unknown-linux-gnu \
  --expect-revision <40-character tested commit SHA> \
  --expect-sha256 <same 64-character reviewed SHA-256>

python3 scripts/stage-gpui-review-directory.py --self-test
```

- Targets: `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-apple-darwin`, `aarch64-apple-darwin`. Mach-O is recognised for artifact-format completeness; macOS distribution stays out of scope for CDESK-64. The source executable must already carry the target's canonical name (`carbon-desktop-gpui.exe` on Windows, `carbon-desktop-gpui` elsewhere).
- Digest and revision contract: `--sha256` is the caller-provided reviewed digest of the source binary. `--expect-sha256` binds `--validate` to the same external value, so validation is not only internal manifest consistency. Final stage validation also revalidates the staged directory against the reviewed target, revision and SHA-256. `--source-revision`/`--expect-revision` are operator-supplied assertions; the tool checks only their 40-lowercase-hex shape and never derives or correlates them with the binary. Compare the revision with the build record separately.
- Fail-closed checks: blank CLI values; unknown or truncated PE/ELF/Mach-O headers; 32-bit, universal, big-endian-ELF or unsupported-machine binaries; PE DLL characteristics; a format or architecture that disagrees with `--target`; a staging-time digest mismatch; non-string manifest targets, non-integer manifest versions, excess JSON nesting and other malformed manifest shapes; unsafe entry names (including Unicode formatting characters and reserved Windows device names, including superscript compatibility forms); symlinked inputs or entries; a pre-existing output directory; and an output whose parent does not exist.
- Header scope: detection reads fixed offsets in the first 8 KiB to identify the container and architecture. It is not a loader, dependency, signature or full-file check; for example ELF `ET_DYN` is accepted and PE subsystem/import characteristics are not checked beyond the reviewed executable/DLL distinction. Digest, byte count and manifest consistency are verified separately.
- Write boundary and POSIX modes: only the fresh `--output` directory is created inside an existing trusted parent path, and only the binary, named notices and manifest are written inside it. On POSIX the directory and binary are set to `0755` and notices/manifest to `0644`, so the exact staged binary has an execute bit and the directory is reviewable by another account. Windows has no POSIX execute bit. In ordinary handled failures the tool removes the directory it created; on handled interruption it removes that directory only when it is still empty/just-created. A crash, external kill or concurrent replacement can still leave a directory behind. The reviewed source file is never modified.
- Byte-count authority: the staging-time size comparison is only a copy sanity check. `--validate` performs the authoritative byte-count, digest, header, manifest-shape and (on POSIX, for ELF/Mach-O targets) execute-bit checks, reading the binary header, digest and mode from the same open file.
- Optional scenery stays separate. `--scenery-package` accepts an independent flat package directory outside the review directory and checks only its presence, independence, flat-file layout and symlink freedom. It never copies scenery and does not validate artwork, view IDs or package contents. The review directory must not contain a `scenery/` child; `--validate` rejects extra entries.
  To stage scenery independently (kept outside the review directory), run `python3 scripts/stage-scenery-package.py --source <artwork-directory> --output <external-launcher-directory>` (which writes `<external-launcher-directory>/scenery`; assumes the artwork directory already contains `<id>.mp4` and `<id>.jpg` for every catalog view). Then pass that absolute `<external-launcher-directory>/scenery` directory to both `--scenery-package` here and the launcher's `--scenery-package`. The manifest's `entries` value is only the number of flat files inspected, not a validity claim.
- `--self-test` runs the focused stdlib `unittest` suite with synthetic headers in temporary directories. It uses no Cargo, network, installer, launcher or elevation. Desktop CI runs it on the Windows x64 and Linux x64 (`ubuntu-24.04`) matrix jobs so the POSIX execute-bit checks execute on Linux; run it explicitly on other hosts when changing the tool.

A staged directory and manifest are local review inputs, not release, signing, notice-review or native-hardware qualification evidence. The manifest is unauthenticated and the revision/digest are operator-supplied inputs, so bind validation to the external reviewed digest with `--expect-sha256` and compare the revision with the build record. Record the observed stage/validate result and the synthetic reject outcomes in the table above when the run happens.

## Disposable Linux amd64 assembler

[CDESK-128](https://carbonpanel.atlassian.net/browse/CDESK-128) and [CDESK-75](https://carbonpanel.atlassian.net/browse/CDESK-75) use [assemble-gpui-smoke-deb.py](../scripts/assemble-gpui-smoke-deb.py) for local, unsigned archive inspection. Run as an unprivileged user on a disposable Debian amd64 development host such as Ubuntu 24.04. Use Python 3.11+, binutils, dpkg and dpkg-dev with the matching host library database. The [focused regression](../scripts/test-gpui-smoke-deb.sh) also needs Bash and a C compiler. It builds a tiny synthetic ELF, compares the archived executable and landscape notice, and checks refusal of a wrong digest, an occupied name and a missing shared library. It never executes or installs the fixture.

```sh
bash scripts/test-gpui-smoke-deb.sh
```

For a GPUI archive, start in a clean, trusted checkout at the reviewed revision. Use an existing `cargo build --locked -p carbon-desktop-gpui --target x86_64-unknown-linux-gnu` output. Set `REVIEWED_SHA256` and `REVIEWED_REVISION` from its independent build record (64 and 40 lowercase hex digits). The stager checks the bytes and ELF architecture. The revision is a caller assertion, so also compare it with the checkout and build receipt. Use a private, stable output directory on a Linux filesystem that supports hard links. Avoid links and `..` in its path.

```sh
(
set -eu
test "$(git rev-parse HEAD)" = "$REVIEWED_REVISION"
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
python3 scripts/assemble-gpui-smoke-deb.py \
  --binary target/x86_64-unknown-linux-gnu/debug/carbon-desktop-gpui \
  --expect-target x86_64-unknown-linux-gnu \
  --expect-revision "$REVIEWED_REVISION" --expect-sha256 "$REVIEWED_SHA256" \
  --output-dir "$out"
dpkg-deb --info "$out"/*.deb
dpkg-deb --contents "$out"/*.deb
sha256sum "$out"/*.deb
)
```

The assembler stages the named executable with the portable validator above. Its explicit `NOTICES` mapping gives unique basenames to the original license, policy, dependency and inherited asset files, including the [embedded landscape credits](../design-system/landscapes/NOTICE.md). It checks both archive inventories, root ownership, directory and executable mode 0755, document and control mode 0644, and file digests before linking the finished file into the output directory. A collision leaves the existing entry untouched. The script prints a JSON receipt with the filename, archive and executable SHA-256, target, revision and dependencies. Keep the receipt with the build record and discard the package.

- The fixed name is `carbon-desktop-gpui-smoke_0.0.0+smoke.<first 12 revision digits>_amd64.deb`. Its only payload is `/usr/bin/carbon-desktop-gpui` and `/usr/share/doc/carbon-desktop-gpui-smoke/{review-manifest.json,notices/*}`. There are no maintainer scripts, desktop integrations, external scenery or game files.
- `readelf` checks for an interpreter and shared dependencies. `dpkg-shlibdeps -O` must resolve library metadata in a fresh Debian source context. Missing tooling, unresolved libraries and empty dependency results stop assembly. This cannot qualify dynamically loaded drivers, display, portal or accessibility services, or a clean host.
- This procedure covers assembly only. Keep installation, virtual AT-SPI, data retention and removal for a separate disposable hosted run. Notice completeness, physical hardware, speech, upgrade and recovery, signing and release gates remain open. Do not upload the archive or treat the smoke identity as a preview or release version.

## Optional scenery independence

Optional scenery remains independent of distribution qualification and uses the existing runtime contract. The launcher may use bundled scenery, a separate external scenery package, or no optional scenery package; absence or rejection of optional scenery must not block GPUI launcher qualification.

- Existing runtime contract anchors: [GPUI launcher](gpui.md), [`crates/gpui-launcher/src/scenery/package.rs`](../crates/gpui-launcher/src/scenery/package.rs), [`scripts/stage-scenery-package.py`](../scripts/stage-scenery-package.py).
- The launcher can read a `scenery/` directory beside its executable or an absolute external directory passed as `--scenery-package` ([`crates/gpui-launcher/src/scenery/package.rs`](../crates/gpui-launcher/src/scenery/package.rs)).
- For a portable review directory, keep scenery outside the review directory. Stage it into an external directory with `scripts/stage-scenery-package.py --output <external-dir>` (which writes `<external-dir>/scenery`), then pass `<external-dir>/scenery` to `--scenery-package` here and to the launcher. Do not add a `scenery/` child to the review directory; validation rejects it as an unexpected entry.
- No new scenery picker.
- No hosted artifact upload.
- No scenery/runtime contract change in this ticket.

## Distribution matrix

| Dimension | Windows | Linux | Status |
| --- | --- | --- | --- |
| Target artifact | Unsigned portable review directory containing `carbon-desktop-gpui.exe` (native PE) | Unsigned portable review directory containing `carbon-desktop-gpui` (native ELF) | Pending (Not Run) |
| Architecture | x64 / ARM64 as claimed by release record | x64 / ARM64 as claimed by release record | Pending (Not Run) |
| Build provenance | Exact commit SHA, locked build command, CI run URL, artifact SHA-256 | Exact commit SHA, locked build command, CI run URL, artifact SHA-256 | Pending (Not Run) |
| Signing/provenance | Authenticode/signing, SmartScreen/reputation state, provenance record | Package signing/provenance record as required by selected channel | Pending (Not Run) |
| Runtime dependencies | Recorded explicitly from the built GPUI artifact; no unexplainable runtime dependency on clean machine | Recorded explicitly from the built GPUI artifact; no inherited WebKitGTK/JavaScriptCoreGTK/Tauri assumption; no unexplainable runtime dependency on clean machine | Pending (Not Run) |
| Asset/license notices | Bundled notices reviewed and readable | Bundled notices reviewed and readable | Pending (Not Run) |
| User data boundary | Settings/saves/profile identity preserved per `docs/retention.md` | Settings/saves/profile identity preserved per `docs/retention.md` | Pending (Not Run) |

## Install / upgrade / uninstall / clean-machine matrix

All execution cells are `Pending (Not Run)` until evidence is captured on the named physical host or approved qualification environment. Do not infer pass/fail from package presence, CI, or prior development artifacts.

| Case | Windows clean machine | Windows upgrade | Windows uninstall | Linux clean machine | Linux upgrade | Linux uninstall |
| --- | --- | --- | --- | --- | --- | --- |
| Fresh install launches | Pending (Not Run) | N/A | N/A | Pending (Not Run) | N/A | N/A |
| No unexplainable runtime dependency | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Settings preserved | N/A | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) |
| Saves preserved | N/A | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) |
| Profile identity preserved | N/A | Pending (Not Run) | N/A | N/A | Pending (Not Run) | N/A |
| Updater recovery / interrupted application | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Signature / SmartScreen / provenance state recorded | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Dependency and asset notices shipped/readable | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Shipped helper maintenance/version/update path documented | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |
| Uninstall removes shipped files; leaves user data per retention policy | N/A | N/A | Pending (Not Run) | N/A | N/A | Pending (Not Run) |
| Package contents contain no secrets/personal data/game downloads | Pending (Not Run) | Pending (Not Run) | N/A | Pending (Not Run) | Pending (Not Run) | N/A |
| Desktop integration / launcher smoke | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) | Pending (Not Run) |

## Acceptance matrix

| Case | Expected | Evidence | Status |
| --- | --- | --- | --- |
| Fresh install on clean Windows | GPUI launcher launches; no unexplainable runtime dependency. | Physical Windows host record, tested SHA, artifact hash, install log/screenshots. | Pending (Not Run) |
| Upgrade over previous version | Settings, saves, and profile identity preserved. | Before/after data inventory on same host/profile. | Pending (Not Run) |
| Updater interrupted mid-application | Recovers to a runnable state. | Controlled interruption record and recovery result. | Pending (Not Run) |
| Uninstall | Removes shipped files; leaves user data per [`docs/retention.md`](retention.md). | File/system inventory before and after uninstall. | Pending (Not Run) |
| Signature or SmartScreen state | Recorded explicitly, not inferred. | Signing/provenance record and observed OS trust UI. | Pending (Not Run) |
| Dependency and asset notices | Shipped and readable. | Package contents review and in-product/file evidence. | Pending (Not Run) |
| Shipped helper maintenance | Version and update path documented. | Release record identifying helper versions and maintenance path. | Pending (Not Run) |
| Linux review artifact run | Matches the built artifact by hash. | SHA-256 comparison and portable review-directory run log. | Pending (Not Run) |
| Package contents | No secrets, personal data, or game downloads. | Package inspection record. | Pending (Not Run) |
| Portable review-directory slice | Native PE/ELF slice recorded with revision, path, digest, locked-build smoke, and synthetic wrong target/hash/unsafe-path rejects. | Local review-directory record. | Pending (Not Run) |

## Signing, notarization, and provenance gates

These gates follow [Release promotion gates](release-gates.md). They are required before any release claim that depends on them; they are not satisfied by PR CI.

| Gate | Requirement | Evidence | Named owner | Status |
| --- | --- | --- | --- | --- |
| Tested commit / artifact identity | Exact tested commit SHA, branch/tag context, artifact/build command, and SHA-256 for every promoted artifact. | Release record with immutable artifact hashes. | Atharv Naphade (`OW-REL`) | Pending (Not Run) |
| Green required CI | Desktop CI Gate green for the tested SHA; links to relevant runs. | CI run URLs and gate result. | Atharv Naphade (`OW-REL`) | Pending (Not Run) |
| Windows signing / SmartScreen | Authenticode signature and trust state recorded for the exact promoted Windows artifact; unsigned development builds labeled unsigned. | Signing certificate/provenance record, signature verification, observed SmartScreen state. | Atharv Naphade (`OW-SIGN`) | Pending (Not Run) |
| macOS notarization | Not applicable to this CDESK-64 Windows/Linux qualification scope; required before any macOS release claim. | N/A for this ticket; separate macOS gate record when in scope. | Atharv Naphade (`OW-SIGN`) | N/A |
| Linux package provenance/signing | Channel-appropriate package signing/provenance for the exact promoted Linux artifact. | Signature/provenance verification record. | Atharv Naphade (`OW-SIGN`) | Pending (Not Run) |
| Dependency and provenance review | Dependency changes reviewed, including `Cargo.lock`; provenance for build inputs and distributable artifacts recorded. | Dependency/provenance review record. | Atharv Naphade (`OW-ENG`) | Pending (Not Run) |
| Asset and license review | Bundled design assets and third-party material reviewed, including `design-system/source-lock.json`, `design-system/landscapes/NOTICE.md`, and `third_party/` as applicable. | Legal/review record. | Atharv Naphade (`OW-LEGAL`) | Pending (Not Run) |
| Windows native hardware qualification | Physical Windows hardware run for any Windows release claim including native gameplay or hardware-dependent behavior. | Tested SHA, OS/driver/GPU details, observed result, limitations. | Atharv Naphade (`OW-WIN`) | Pending (Not Run) |
| Linux native hardware qualification | Physical Linux host run for any Linux release claim including native gameplay or hardware-dependent behavior. | Tested SHA, distro/compositor/driver details, observed result, limitations. | Atharv Naphade (`OW-LINUX`) | Pending (Not Run) |

## Safety and evidence rules

- PR CI must never publish packages, upload private inputs, or imply production gameplay qualification.
- Unsigned development builds are labeled as such and are never promoted as release artifacts.
- Hosted or virtual runs never replace physical hardware or provider qualification gates.
- Packaging scripts and qualification artifacts must not collect personal libraries, credentials, game downloads, or private saves.
- Accessibility and shell smoke are part of install qualification but are not claimed from package presence alone.
- Missing evidence blocks promotion.
