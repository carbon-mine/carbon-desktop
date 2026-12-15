# Personal vanilla profiles

Create a named profile, select a pinned Minecraft version, set the maximum Java memory and the intended game window size, and reopen the library to edit those preferences. Cloning appends an independent copy with a new name and ID. Edits preserve the selected profile's ID and position. Two names may match. These operations author launch preferences. Installation, game execution, the live account and real worlds have separate acceptance gates.

## Profile contract

The native core exposes `carbon_profiles::list(root)` and `carbon_profiles::change(root, action)`. Each returns the complete ordered list after success. The shell chooses the app-owned library root. On a disposable run it supplies its temporary library root. The fixed choices are 26.3, 1.21.1, 1.20.4, 1.20.1 and snapshot 24w14a. These values select a version for a future installation. The selected version and preferences are retained across restarts.

| Field | Accepted input |
| --- | --- |
| `name` | 1–80 Unicode scalar values after trimming whitespace at the ends. Control characters, explicit bidirectional marks/overrides/isolates and Unicode line separators are refused. Names are display text. |
| `id` | An app-generated version 4 UUID. Edit and clone identify the existing profile by ID. Create omits it. |
| `version` | One of the five exact version strings above. |
| `memoryMiB` | Integer from 512 to 16,384 inclusive. |
| `windowWidth`, `windowHeight` | Integer width from 320 to 7,680 and height from 240 to 4,320 inclusive. |

```json
{"kind":"create","name":"My survival world","version":"26.3","memoryMiB":2048,"windowWidth":1280,"windowHeight":720}
```

An edit uses the same fields and the returned ID, with `"kind":"edit"`. A clone takes only `kind`, `id` and the new `name`. The result includes the generated ID and settings, without the action tag. The native API rejects unknown fields. It accepts no filesystem paths, JVM arguments or command strings.

## Library mode and world projection

The native library has two presentation modes. **Worlds** is the default;
**Instances** preserves the instance-first list. The mode is an app-owned
preference in `personal/library-mode.json` and is read with
`carbon_profiles::library_mode(root)` and written with
`carbon_profiles::set_library_mode(root, mode)`. A missing file means Worlds.
Malformed or unsupported data is reported and preserved on reads rather than
silently replaced; an explicit Settings mode choice is the repair action.
Switching modes must not change a profile, target preference, world label, save,
ownership record or entitlement decision.

`carbon_profiles::world_library(root)` projects worlds from the existing save
directories of every saved profile. A projected world has:

- a stable `WorldId { instance, directory }`, where `instance` is the profile
  UUID and `directory` is the exact direct child of `game/saves`;
- a display name from the existing launcher label or the directory name;
- its backing `Local`, `Imported`, `ServerBound` or reserved `Managed` source;
- the backing profile's Minecraft version and optional loader;
- the backing instance's passive selected-target flag;
- an optional scan issue and an explicit `WorldLaunch::Unavailable` state.

The scan reuses the instance-target inventory: direct ordinary directories with
an ordinary `level.dat`, no links or Windows reparse points, bounded entry counts
and no `level.dat` parsing. Duplicate display names stay distinct. A copied save
folder gets a new `WorldId`; a label change does not. Server-bound profiles are
projected for inspection only and retain their existing restricted target and
join behavior. Imported profiles are labeled as imported; their saves remain
inside the imported profile.

The projection is read-only and does not create, copy, delete or launch a world.
Those operations remain blocked until protected launch, confirmed world entry
and a transactional world-operation service are independently qualified. No
managed-world overlay is written by this slice.

## Top-level content inventory

`carbon_profiles::content_inventory(root, id)` reads one known personal
profile's existing `instances-v1/<profile UUID>/game` directory and returns the
top-level `resourcepacks` and `shaderpacks` folders. It requires an initialized
profile library and never creates a root, profile, game folder or lock file.

Each category reports one state: `listed` with bounded display entries, `empty`,
`missing` or `unavailable`. An entry is an ordinary directory, a regular `.zip`
file or another regular file. A missing game root is `missing`; a linked,
reparse-point or unreadable path is refused or reported unavailable without
being followed. The scan does not open archives, parse pack metadata, read file
contents or write inventory state. It does not inspect worlds, datapacks,
configuration, mods or any folder outside the two named categories.

At most 256 displayable entries are returned per category. `omitted` reports
that more displayable entries were observed than are returned.
`scan_limited` separately reports that the folder scan stopped at its
observation limit, so the folder may hold entries that were never observed.
The flags stay separate because a stopped scan can return every entry it
observed. Display labels are direct entry names bounded to 120 characters,
with path separators, control characters and directional formatting marks
omitted. Results contain no directory path.

`skipped` counts entries that were observed but are not reported because their
name or kind is unsupported: non-UTF8 names, links, reparse points, special
files, and names the display bound cannot represent. `is_complete()` is true only
for a `missing`, `empty` or fully listed folder with nothing omitted,
scan-limited or skipped. A non-zero `skipped` means absence from `entries`
proves nothing.

`carbon_profiles::review_additional_content_install` is the shared read-only
review for a resource pack, shader pack or world datapack from a catalog match.
It compares one validated catalog file name with an existing inventory: an
exact name, ASCII-case alias or directory/archive pack identity is a conflict;
an incomplete or unavailable listing is a review, never a ready result; and a
datapack target is an exact `WorldId`, never a label or caller-resolved path.
The review creates no folder, writes no file, enables or disables nothing, and
launches nothing. `Ready` is a point-in-time eligibility statement, not install
authority and not a support claim.

## Validation

`carbon_profiles::validation::validate(profile)` performs pure static checks over one saved profile snapshot: the version-4 identity and normalized name rules, the inclusive memory and window bounds, and imported-pack and server-binding constraints. `carbon_setup::validate_settings(root, id, required_java_major)` adds passive runtime observation: the selected Java source, resolved version, Java major and declared architecture, ordinary-file readability of the selected Java home, the Carbon-managed runtime state, and the version-to-Java requirement. `SetupReport.validation` carries the same result on every explicit `report`, `inspect` and `select_java_home` review.

The result has one `ValidationState`: `valid`, `invalid`, `blocked` or `cannotValidate`. It also carries a display projection of the effective version, memory, window, launch mode and Java source, plus one `SettingIssue` per problem with its severity, field, effective value, selected value, reason and remediation. Issue text and the display projection never include absolute paths, account identifiers or tokens; the Java home appears only as the selected-location label.

Validation is read-only. It acquires no install lease, publishes no edit, does not repair an invalid override, does not silently fall back to managed Java, and does not make an imported-pack or server-bound profile launchable. It never executes Java and never calls `prepare_managed_java`; the managed runtime is observed with the existing passive metadata inspection. If the runtime store, selected home or saved choice cannot be observed, the state is `cannotValidate`, never `valid`. Linked directories, reparse points and special files are refused without being followed. JVM arguments are not validated because the profile contract carries none.

## Persistence and recovery

The personal index lives under `personal/profiles.json` inside the library root. Names and IDs stay inside this versioned JSON document. A separate lock file serializes cooperating app processes, including first use. The index is limited to 4 MiB. The writer stages and syncs the replacement in the same directory, then renames it into place. Unix also syncs the directory. An interrupted scratch file is ignored by readers and replaced on the next write. A persistent initialization marker distinguishes a first launch from a missing index.

Invalid, missing or unsupported metadata stops writes. Keep the original personal directory and restore a known backup of the complete directory with the app closed. The crate does not automatically back up data or delete profiles. Production retention, reinstall recovery, and explicit deletion-mode boundaries are defined in [Data retention contract](retention.md). It never creates a game directory, copies worlds or modifies the fixture store. Future materialization belongs to the shared installation core. The trust boundary is an application-owned root with cooperative writers. The profile library checks its directories and files for links and Windows reparse points.

The profile and lifecycle services share first-use initialization. On a fresh
library, whichever opens first publishes the empty version-1 profile index
under `profiles.lock`. Lifecycle admission releases that writer lock before
acquiring `lifecycle.lock`. The profile service validates the index before
marking initialization complete. An existing lifecycle lock beside a missing
index is insufficient evidence to reconstruct profiles. An interrupted profile
write stays with the profile service for recovery.

If an action's result is lost, reload the list before retrying. Every accepted create or clone adds a distinct profile.

The Setup screen stores a chosen Java home or managed-runtime preference in a separate `personal/java.json` index keyed by profile UUID. The same writer lock protects both indexes. Existing profile files open without migration. A clone copies its Java choice before its new profile ID becomes visible. Changing the clone's choice leaves the original independent. A write based on an older game version is rejected. The folder picker and Rust core own local paths. The window receives the source label and checked version. See [vanilla preparation](vanilla.md).

## Verification

Run `cargo test --locked -p carbon-profiles` at the repository root. The suite checks the exact JSON contract, Unicode names and invalid bounds, creation order and stable IDs, clone independence, reopen, corrupted or missing metadata, a partial scratch file, a blocked write and four concurrent first-use processes. Unix adds a linked-directory refusal check. Run `cargo clippy --locked -p carbon-profiles --all-targets -- -D warnings` for Rust lint.

Run `cargo test --locked -p carbon-setup` for the synthetic validation matrix: inclusive static bounds, per-field out-of-range issues, a selected Java major mismatch, a wrong declared architecture, an unreadable selected home, managed Java absent versus prepared, an unobservable runtime store, a linked Java home on Unix, imported-pack and server-binding constraints, and read-only storage behavior. These checks use inert release metadata and never execute Java.

The tests use disposable libraries. Native Windows NTFS and WSL2 Linux temporary storage exercise the respective filesystem implementations. Neither environment supplies evidence of booting a selected Minecraft version, and these process-level checks do not simulate a host power loss.
