# Combined Library UI (`src/ui/library/`)

Approved combined Library components for Carbon Desktop's Tauri 2 + Svelte 5 workspace, using Flowbite Svelte v2 (`Button`, `Input`), Bits UI (`DropdownMenu`, `ContextMenu`), and app-owned layout/tokens.

## Exports

Import from `src/ui/library` (`./ui/library`):

| Export | Purpose |
| --- | --- |
| `CombinedLibrary` | Full split Library workspace: mode switcher, searchable rail, bounded keyboard/pointer splitter, static hero banner, `Overview`/`Content`/`Settings` tabs, Destinations section, Instance summary card, and single navigation history. |
| `LibraryRail` | Resizable left rail (`Worlds` / `Instances`, Flowbite `Input` search, compact return card, grouped entries with Bits UI `ContextMenu`, single `role="status"` region). |
| `LibraryHero` | Full-width static scenery hero with neutral fallback, confirmed-only `Continue playing` eyebrow, authoritative Flowbite `Button` action, Bits UI overflow menu, and manual static scenery menu (no autoplay or video). |
| `LibraryContextCard` | Right-hand Instance readiness and property card backed strictly by real `PersonalProfile` / `SetupReport` / `GameFilesReceipt` data. |
| `LibraryIcon` | 16×16 stroke SVG icon set (no external icon package required). |
| Pure helpers (`types.ts`) | `clampRailWidth`, `deriveReadinessSummary`, `filterProfiles`, `filterWorlds`, `groupRailItems`, `packAwaitingSupport`, `profileSource`, `setupKey`, `formatByteSize`, `createLibraryHistory`, and breakpoint constants. |

## Responsive layout & keyboard contract

Responsive layout thresholds

- **Rail width**: starts at `254 px`, clamped to `190–290 px`.
  - Pointer drag via pointer capture on `[role="separator"]`.
  - Keyboard resize on splitter: `ArrowLeft` / `ArrowRight` (±8 px, ±20 px with `Shift`), `Home` (190 px), `End` (290 px), `Enter` / `Space` (254 px default).
- **Compact list/detail (`@media (max-width: 760px)`)**:
  - Hides the splitter and toggles between rail (`100%` width + `.compact-return` card) and detail pane (`← Library` Back button).
  - Selecting an item focuses the detail heading; Back or `Escape` restores focus to `[aria-current="true"]` or search.
- **Stacked detail (`@container (max-width: 730px)` on `<main>`)**:
  - Stacks `LibraryContextCard` beneath the primary detail column, switches its `<dl>` to 2 columns, and hides the text label on the scenery button.
- **Narrow detail (`@container (max-width: 460px)` on `<main>`)**:
  - Moves scenery trigger to top-right, full-width caption, single-column `<dl>`, stronger scrim.
- **Tight rail (`@container (max-width: 215px)` on `<aside>`)**:
  - Hides mode-switch icons and `Ctrl F` keycap hint.
- **Navigation & shortcuts**:
  - Search `Enter` selects the first matching item; `Escape` clears search (or exits compact detail / pops history).
  - `Alt+Left` pops the single in-component navigation history.
  - Tabs (`Overview`, `Content`, `Settings`) support `ArrowLeft`, `ArrowRight`, `Home`, and `End`.
  - Honors `prefers-reduced-motion: reduce` and `forced-colors: active`.

## Integrating with `src/App.svelte`

Props align directly with `src/personal.ts` (`PersonalProfile`, `ProfileMode`, `SetupReport`, `GameFilesPlan`, `GameFilesReceipt`, `GameFilesProgress`) and existing `src/App.svelte` state/callbacks:

```svelte
<script lang="ts">
  import { CombinedLibrary } from './ui/library'

  let libraryRef = $state<ReturnType<typeof CombinedLibrary>>()
  // Existing App.svelte state: profiles, personalId, profileTab, detailOpen, query,
  // setupReports, setupErrors, filePlans, fileReceipts, fileNeedsReview,
  // setupWork, javaProgress, fileProgress, personalLoading, personalReady,
  // personalDisabled, personalFailure, dark, accountRequirement
</script>

<CombinedLibrary
  bind:this={libraryRef}
  mode="Instances"
  {profiles}
  bind:selectedProfileId={personalId}
  bind:activeTab={profileTab}
  bind:detailOpen
  bind:query
  resolvedTheme={dark ? 'dark' : 'light'}
  {setupReports}
  {setupErrors}
  {filePlans}
  {fileReceipts}
  {fileNeedsReview}
  {setupWork}
  {javaProgress}
  {fileProgress}
  loading={personalLoading}
  ready={personalReady}
  disabled={personalDisabled}
  failureMessage={personalFailure}
  {accountRequirement}
  sceneryImageSrc={selectedSceneryPath}
  onSelectProfile={(id) => void selectPersonal(id)}
  onPrimaryAction={() => void showReadiness()}
  onCreateProfile={() => createProfile()}
  onEditProfile={(editMode, _profile, opener) => void editProfile(editMode, opener)}
  onImportPack={(opener) => void importPack(opener)}
  onOpenGameFolder={(profile) => void openGameFolder(profile)}
  onReload={() => void refreshPersonal()}
>
  {#snippet detailActions(ctx)}
    <!-- Mount existing App.svelte Overview setup task, Play requirements,
         launch-input review, imported-pack details, and advanced diagnostics here. -->
  {/snippet}

  {#snippet settingsPanel(ctx)}
    <!-- Optional: override the built-in Settings view or omit to use real callbacks directly. -->
  {/snippet}
</CombinedLibrary>
```

### Imperative methods on `CombinedLibrary`

- `focusSearch(selectText?: boolean): Promise<void>` — switches out of compact detail if needed and focuses the rail search input (wire to `Ctrl+F` / `desktop-menu` `focus-search`).
- `focusDetailHeading(): Promise<void>` — scrolls detail pane to top and focuses the hero `<h1>`.
- `backToList(): Promise<void>` — closes compact detail view and restores rail focus.
- `goBack(): Promise<boolean>` — pops the single navigation history stack (`Alt+Left`).
- `navigateToIntent('home' | 'library'): Promise<void>` — routes legacy Home intent to the selected Overview and Library intent to the rail without parallel Home state.
- `openSettings(): Promise<void>` — switches to `Instances` / `Settings` without recreating state.

### Snippet slots

- `detailActions(ctx: LibraryDetailContext)` — rendered inside the `Overview` tabpanel to preserve existing `App.svelte` setup, progress, cancellation, Play readiness, and diagnostics workflows verbatim.
- `settingsPanel(ctx: LibraryDetailContext)` — optional override for the `Settings` tabpanel.
- `heroActions(ctx: LibraryDetailContext)` — optional extra controls in the hero command row.
- `contextExtra(ctx: LibraryDetailContext)` — optional content below the `Instance settings` button in `LibraryContextCard`.
- `notices()` — optional top banner alerts (account, personal profile, or pack errors).
- `railFooter()` — optional bottom rail slot (for keeping isolated `Review tools` navigation in the host shell without promoting fixtures into personal profiles).

## Scope & honest unavailability rules

- **No simulated behavior**: no timers, fake preparation progress, or mock launches exist in these components.
- **No fixture promotions**: `src/library.ts` is never imported; personal profiles and optional world/server read models remain isolated from synthetic review fixtures.
- **Static scenery only**: `sceneryImageSrc` is optional and renders a still `<img>` with an automatic `onerror` fallback to a neutral dark surface. No video tags, no autoplay, no shuffle timers, and no bundled artwork.
- **Confirmed Continue wording only**: `Continue playing` appears only when `confirmedLastVisit === true` on a real destination item; ordinary instances display `Instance` / `Selected`.
- **Missing bridge features stay unavailable with reason**:
  - When `worlds` is omitted, `Worlds` mode explains why it is unavailable and offers a button to open `Instances`.
  - When `worlds` and `servers` are omitted, the Destinations section explains that saved destinations are not yet connected.
  - When `onTogglePin` is omitted, Pin controls render disabled with an explanation.
  - When `sceneryOptions` / `onSelectScenery` are omitted, the Scenery button displays `Neutral backdrop` disabled with reason.
  - Imported packs keep `Clone profile…` disabled with an explanation matching `App.svelte`.
