# Library folders

Folders organize the native library into named groups. They apply separately to **Instances** and **Worlds**. A folder is app-owned metadata: filing, renaming, moving or removing one never renames a world directory, moves a save, copies world data or changes launch preferences.

The Rust service and the native presentation both ship. The Library rail groups Instances and Worlds by their own scope. A library with no `personal/folders.json` stays a flat list and no folder is created automatically.

## Storage contract

The Rust profiles service owns `personal/folders.json` beside `profiles.json`:

```json
{
  "version": 1,
  "revision": "5b1c0e0e-0f1c-4a4e-9e20-70d0e2b1f8a6",
  "folders": [
    {
      "id": "8a2f6e70-7a5c-4f92-a3b5-5d6b1f2c9c11",
      "label": "Survival",
      "scope": "worlds",
      "members": [
        { "kind": "world", "instance": "b79dbad7-d038-46ce-b5a4-000000000000", "directory": "Home" }
      ]
    }
  ]
}
```

- A folder has a stable random UUID, a label, one scope and ordered members. Array order is display order.
- `instances` folders hold `{"kind":"instance","id":...}`. `worlds` folders hold `{"kind":"world","instance":...,"directory":...}`. A member kind is invalid in the other scope.
- A world member uses the shared world identity from [instance launch targets](instance-launch-targets.md): the backing instance UUID plus the exact save directory. It is never a display name, a full path or copied save data.
- Reads and writes use the existing `profiles.lock` and the same scratch-file, flush and rename publication used by `profiles.json`. A missing file means "no folders"; the file is created on the first change.
- The file is bounded to 4 MiB, 128 folders per scope and 4096 members per folder.

## Operations

| Operation | Effect |
| --- | --- |
| Create | Add an empty folder in one scope. Labels are unique within a scope, compared case-insensitively. The same label may exist in both scopes. |
| Rename | Change the label only. Folders and their members keep their IDs. |
| Reorder | Move a folder within its own scope. The other scope's order is untouched. |
| File / move | Put items in one folder. An item leaves its previous folder, so it is in at most one folder per mode. Filing requires the item to resolve now. |
| Unfile | Return items to the ungrouped list. Nothing is deleted. |
| Remove | Delete the folder record. Members become ungrouped and remain available. |
| Prune missing | Remove only references that a complete check confirmed missing. This is explicit and revision guarded. |

Every change takes the revision the window observed. A stale write fails with "Folders changed in another window" and the caller refreshes before retrying. Reads leave the revision unchanged.

## Missing references

Reads resolve every member without mutating the file:

- **Resolved**: the instance exists; or the backing instance exists and a complete save scan observed an ordinary save directory with an ordinary `level.dat` at the exact directory name.
- **Missing**: the instance no longer exists, or a complete save scan has no entry with that name.
- **Unknown**: the save scan could not inspect every entry, or an entry with that name exists but is linked, special, incomplete or over the scan limit. Absence is not proven, so it cannot be pruned.

Missing and unknown references stay in the folder. The UI can show a recovery row with **Remove from folder**; unknown references disable that action until a complete refresh. A folder removal always works and never deletes the referenced item.

## Empty and duplicate states

- With no folders, the library keeps its existing flat list. **New folder** is the only addition.
- A folder with no members remains and says it is empty.
- The ungrouped section is always available, including when every item is filed.
- Duplicate labels in one scope are refused without writing the file, compared case-insensitively by Unicode lowercase. Labels are trimmed and may not contain control or bidirectional formatting characters; the original spelling is kept for display.
- Search is global: matching items appear even when their folder is collapsed.

## Native presentation and keyboard

The Library rail groups the current mode's existing rows. Instances folders group `profiles` entries; Worlds folders group the projected worlds by the shared composite identity. Folders keep their stored order, a folder with no members still renders and says it is empty, and the **Ungrouped** section always renders last, including when every item is filed. A corrupt file keeps the flat list usable and shows the service's preserve message instead of offering a write.

Search stays global: a query lists every matching row even inside a collapsed folder, and a collapsed folder holding a match opens for that result without discarding the collapsed choice. Recovery rows return when the query is cleared.

Each heading is a disclosure control with the accessible name `<label> folder, <Worlds|Instances>`; the ungrouped heading is announced as `Ungrouped folder, <mode>`.

| Key | Effect |
| --- | --- |
| Enter or Space | Toggle the section |
| Left | Collapse and keep focus on the heading |
| Right | Expand |
| Home / End | Move focus to the first or last heading |
| F2 | Rename this folder |
| Ctrl+Up / Ctrl+Down | Move this folder one position within its scope |

The `⋯` heading control opens the folder manager with that folder selected, and **New folder** above the list creates one in the current mode. The manager reuses the existing owned popup window and offers rename, reorder, one filing picker, unfile, folder removal and **Remove missing references**. Filing lists only items that resolve now, and filing an item moves it out of its previous folder. Focus is never moved into a hidden member, and there is no second navigation stack or focus trap.

Every write reports the revision the window observed. A stale revision shows "Folders changed in another window. Refresh the library and try again." verbatim and refreshes the snapshot before the next attempt; the launcher never guesses a revision.

A **Missing** reference paints a recovery row with **Remove from folder**. That action removes only the stored reference and never the referenced profile, world directory or save. **Unknown** paints the same row disabled with a "Refresh to check" hint. The manager's explicit prune sends only references that a complete scan confirmed missing, at the observed revision.

## Manual verification checklist

The 30 November native run on Windows x64 covered items 1-6 below in both modes
with synthetic worlds/instances: flat start, create/file, collapse and expand,
global search through a collapsed folder, and folder removal. Appearance,
screen-reader speech, the two-window stale retry and the Missing/Unknown rows
remain manual checks; their evidence is tracked on CDESK-110 rather than claimed
here.

Windows x64, synthetic data root only:

1. Start with no `personal/folders.json`: the rail is flat and Ungrouped is the only heading.
2. **New folder** in each mode; the same label in the other mode succeeds and a duplicate in one mode shows the service message.
3. File two instances with identical display names and one world. Each row appears under its folder and is not repeated in Ungrouped.
4. Collapse a folder and search for an item inside it: the row appears. Clear the search: the folder returns to its collapsed state.
5. With a heading focused, try Enter, Space, Left, Right, Home, End, F2 and Ctrl+Up/Ctrl+Down. Focus stays on a heading or moves to the first or last heading.
6. Rename, reorder, file, unfile and remove a folder. Only `personal/folders.json` changes; `profiles.json`, instance directories and `game/saves` stay byte-identical.
7. Rename a world save directory outside Carbon and reload: the member becomes Missing with **Remove from folder**. Force an incomplete save scan: the member becomes Unknown and its remove control is disabled.
8. Open two windows, change a folder in one, then rename in the other. The second shows the stale message, refreshes and succeeds on retry.
9. Repeat in light and dark appearance with the Windows screen reader: headings announce `<label> folder, <mode>`, and Ungrouped announces that it is ungrouped.

## Safety and verification

Folder operations accept only IDs, labels and typed references. They do not accept paths, contents or commands. The world reference is validated as one directory name without separators, `.` or `..`. Physical world directories are only inspected, never renamed, created, moved or removed.

Run the focused suite:

```text
cargo test --locked -p carbon-profiles
```

It covers the empty state, duplicate instance names, scoped typing, move/unfile, folder removal, byte-preserved profiles and saves, missing instances, renamed and restored world directories, partial scans, stale revisions, corrupt/oversized/unsupported files, wrong scopes, duplicate labels and a 100-instance library with 1000 world references.

The rail helpers have their own synthetic unit tests:

```text
cargo test --locked -p carbon-desktop-gpui
```

They cover the empty state, duplicate display names, scope separation, collapsed versus searched sections, missing and unknown recovery rows, an empty folder, filing ownership and one-step reorder bounds. The folder presentation is additive: an existing flat library keeps its rows and no folder is created without an explicit command.

## Related evaluation

For owner decisions on organization options beyond shipped folders, including named groups, custom instance/folder icons, additional clone controls and recommended search/sort defaults, see [library organization evaluation](library-organization-evaluation.md). That record is decision-only and does not implement unshipped UI controls.
