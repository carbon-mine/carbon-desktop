# 0001 · Desktop owns the library and execution boundary

Accepted for the first development build, 26 November 2026. The player must be able to author a personal profile while the registry and identity provider are unavailable. Installers and mod code can run native code. Giving them launcher permissions would grant access to other instances and reusable credentials.

## Migration decision - 31 December 2026

The migration revises the previous frontend choice. Svelte presents actions in the combined Library. Tauri exposes named operations and Rust retains authority over identity, files and execution. Compare against public main c7956b3. The owner accepted a development switch after green CI with the exceptions in the [runbook](../implementation.md). After the six-platform cutover passed on main, the owner approved removal of the GPUI frontend and playback dependencies. Keep the old library reader and source-preserving copy tests. The final dual-launcher commit is `585d54ae`.

## Library identity and recovery, 31 December 2026

The owner selected application identifier `dev.carbonmine.desktop` and a fresh `library-v1` below the platform app-local directory. Keep earlier GPUI and review roots separate. Before opening services, offer a one-time, confirmed copy into an absent destination. A cancelled decision leaves both libraries untouched. Retain the original for rollback and compare newer saves and settings before reverting. Exclude all credentials and account registries. The account service derives vault keys from the client ID and canonical root. Require reauthentication for the new root.

The copy engine needs independent safety review and per-platform evidence before activation. Test using synthetic directories only. Separate the Windows custom caption from the Library layout and preserve OS decorations as a fallback. Scenery uses only credited local stills from the approved capture catalogue.

## Decision

Keep one app-selected local library root. Personal authoring stores only player-selected metadata under `personal/`. The fixture installer keeps manifests, immutable bytes, private data and backups in their own regions. The webview can request named actions and receive display records. Only the trusted native shell selects the data root and opens the system file picker. User-selected pack metadata carries no authority to download or launch anything. An arbitrary display name never becomes a filesystem path. Managed instance content is described by a bounded `content-index.json` beside `instances-v1/<id>/`; it records only exact filenames, sizes and SHA-1/SHA-512 digests, and is written last after atomic renames so bytes are preserved on every refusal.

A small in-house Rust adapter exercises the storage and policy seams. PortableMC and XMCL remain candidates for version and loader resolution once their setup execution can be routed through the same qualified boundary. The experiments run a fixed benign program under Windows AppContainer and a fixed filesystem probe under Linux bubblewrap. The user-facing app refuses game execution at this checkpoint. The account fixture has no credential storage or network connection. The managed fixture models two local generations, and carries no publisher or registry trust.

An immutable cache address is the expected digest. Independent player roots and a protected backup survive generation changes. The split Library layout exposes the selected profile and persistent Activity. The owner chose this design after comparing three spatial alternatives. Native window chrome and a Desktop-owned copy of the Panel foundations work independently of any online Carbon service.

## Consequences and verification

The app can create, edit and clone profiles, preview pack metadata, and demonstrate interrupted updates without touching existing Minecraft installations. A complete launch still needs verified game and runtime inputs, isolated setup and play, and an approved account broker. An authenticated join additionally needs approved network routing. The preview does not materialize game files into a writable runtime view. The sync workstream owns the versioned release and trust contract.

Revisit the launch adapter after an entitled standalone run and the shared filesystem view after native game access tests. See [storage](../storage.md), [account policy](../account.md), [profile authoring](../profiles.md), [critical review](../critical-review.md), [design](../design/README.md) and [the product plan](../../../carbonpanel/docs/research/carbon-desktop-requirements-and-development-plan.md).
