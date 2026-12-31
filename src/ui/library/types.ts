// SPDX-License-Identifier: MPL-2.0
import type { Snippet } from 'svelte'
import type {
  GameFilesPlan,
  GameFilesProgress,
  GameFilesReceipt,
  PersonalProfile,
  ProfileMode,
  SetupReport
} from '../../personal'

export type LibraryMode = 'Worlds' | 'Instances'
export type LibraryTab = 'Overview' | 'Content' | 'Settings'
export type LibraryDestinationTab = 'Worlds' | 'Servers'
export type LibraryTheme = 'light' | 'dark'
export type LibraryRouteIntent = 'home' | 'library'

export type LibrarySetupAction = 'check' | 'choose' | 'install' | 'client'
export type LibraryGameAction = 'plan' | 'games' | 'verify'
export type LibraryWorkAction =
  | LibrarySetupAction
  | LibraryGameAction
  | 'sandbox'
  | 'launchReview'

export interface LibraryActiveWork {
  key: string
  profileId: string
  action: LibraryWorkAction
  name: string
}

export interface LibraryJavaProgress {
  profileId: string
  receivedBytes: number
  totalBytes: number
}

export type LibraryAccountStatus =
  | 'unsupported'
  | 'unavailable'
  | 'signIn'
  | 'available'
  | 'verified'

/**
 * Optional world read-model entry supplied when the world-library bridge is available.
 * Never synthesized in the UI layer.
 */
export interface LibraryWorldItem {
  id: string
  name: string
  profileId: string
  /** Exact save folder name under game/saves (never a filesystem path). */
  directory?: string | null
  /** Human-readable backing instance source (Local, Imported, Server-bound, Managed). */
  backingLabel?: string | null
  /** True when set as the instance's saved preferred target. Never implies a confirmed visit. */
  preferredTarget?: boolean
  /** Save scan notice for the backing instance, when present. */
  issue?: string | null
  /** True when direct world launch is unavailable. */
  launchUnavailable?: boolean
  gameMode?: string | null
  lastPlayedLabel?: string | null
  /**
   * True only when backed by a confirmed world-entry observation (#426).
   * Never inferred from a process start.
   */
  confirmedLastVisit?: boolean
  /** True only when a qualified offline drawable map exists; false/omitted suppresses map controls. */
  hasMap?: boolean
  iconSrc?: string | null
  pinned?: boolean
  recent?: boolean
}

/**
 * Optional saved multiplayer server read-model entry scoped to a backing instance.
 */
export interface LibraryServerItem {
  id: string
  name: string
  profileId: string
  address?: string | null
  preferredTarget?: boolean
  lastPlayedLabel?: string | null
  confirmedLastVisit?: boolean
  iconSrc?: string | null
}

/**
 * Session-only confirmed visit summary for an instance.
 * Never invents map availability or visit history.
 */
export interface LibraryVisitStatus {
  confirmed: boolean
  displayName?: string
  dimension?: string
  destinationKind?: 'localWorld' | 'multiplayer'
  statusMessage: string
  imageAvailable?: boolean
}

/**
 * Optional measured instance telemetry supplied by the host.
 * Fields omitted here are not rendered or fabricated.
 */
export interface LibraryInstanceMetrics {
  playTimeLabel?: string | null
  diskUsageLabel?: string | null
  iconSrc?: string | null
  pinned?: boolean
  recent?: boolean
}

/**
 * Static scenery still option supplied by the host (no video, no autoplay).
 */
export interface LibrarySceneryOption {
  id: string
  name: string
  imageSrc?: string | null
  credit?: string | null
}

/**
 * Optional action descriptor for overflow / context menus.
 * Unavailable actions remain visible when `unavailableReason` is provided.
 */
export interface LibraryMenuAction {
  id: string
  label: string
  icon?: LibraryIconName
  disabled?: boolean
  unavailableReason?: string
  onSelect?: () => void
}

export interface LibraryNavEntry {
  mode: LibraryMode
  selectedId: string | null
  targetId: string | null
  tab: LibraryTab
  detailOpen: boolean
}

export interface LibraryReadinessSummary {
  tone: 'ready' | 'working' | 'attention' | 'pending'
  statusLabel: string
  primaryActionLabel: string
  primaryHint: string
  primaryDisabled: boolean
}

export interface LibraryDetailContext {
  mode: LibraryMode
  profile: PersonalProfile
  world: LibraryWorldItem | null
  server: LibraryServerItem | null
  tab: LibraryTab
  setupReport: SetupReport | undefined
  gamePlan: GameFilesPlan | undefined
  gameReceipt: GameFilesReceipt | undefined
  setupError: string
  setupWork: LibraryActiveWork | null
  isWorkingOnProfile: boolean
  readiness: LibraryReadinessSummary
  disabled: boolean
  setTab: (tab: LibraryTab) => void
}

export type LibraryIconName =
  | 'globe'
  | 'box'
  | 'search'
  | 'pin'
  | 'history'
  | 'library'
  | 'plus'
  | 'play'
  | 'ellipsis'
  | 'chevron-down'
  | 'chevron-right'
  | 'arrow-left'
  | 'settings'
  | 'image'
  | 'server'
  | 'folder'
  | 'copy'
  | 'edit'
  | 'refresh'
  | 'clock'
  | 'drive'
  | 'layers'
  | 'gamepad'
  | 'info'
  | 'x'
  | 'alert'
  | 'check'
  | 'import'

export const RAIL_DEFAULT_PX = 254
export const RAIL_MIN_PX = 190
export const RAIL_MAX_PX = 290
export const COMPACT_BREAKPOINT_PX = 760
export const DETAIL_STACK_BREAKPOINT_PX = 730
export const DETAIL_NARROW_BREAKPOINT_PX = 460
export const RAIL_TIGHT_BREAKPOINT_PX = 215

export const LIBRARY_TABS: readonly LibraryTab[] = ['Overview', 'Content', 'Settings'] as const
export const DESTINATION_TABS: readonly LibraryDestinationTab[] = ['Worlds', 'Servers'] as const

export const WORKING_ACTION_LABELS: Record<LibraryWorkAction, string> = {
  check: 'Checking Minecraft and Java requirements…',
  choose: 'Checking the selected Java runtime…',
  install: 'Preparing managed JDK…',
  client: 'Verifying the selected Minecraft client JAR…',
  plan: 'Reviewing the game download…',
  games: 'Preparing game files…',
  verify: 'Verifying game files…',
  sandbox: 'Running the sandbox test…',
  launchReview: 'Verifying installed game files and managed Java…'
}

export const DEFAULT_UNAVAILABLE_REASONS = {
  worlds:
    'Worlds view is unavailable right now. Switch to Instances to manage your installations.',
  destinations:
    'Saved worlds and servers are unavailable for this instance right now.',
  pinning: 'Pinning is not available yet.',
  sceneryPicker: 'Scenery choices are unavailable right now.',
  importedClone: 'Imported packs cannot be cloned directly. Re-import the pack to create an independent copy.',
  packPending: 'This pack needs additional loader or file support before it can be prepared.'
} as const

export function clampRailWidth(width: number): number {
  if (!Number.isFinite(width)) return RAIL_DEFAULT_PX
  return Math.max(RAIL_MIN_PX, Math.min(RAIL_MAX_PX, Math.round(width)))
}

export function packAwaitingSupport(profile: PersonalProfile): boolean {
  return !!(profile.importedPack?.loader || profile.importedPack?.pendingFiles)
}

export function profileSource(profile: PersonalProfile): string {
  return profile.importedPack ? profile.importedPack.loader || 'Imported pack' : 'Vanilla'
}

export function setupKey(profile: PersonalProfile): string {
  return `${profile.id}/${profile.version}`
}

export function formatInstanceSubtitle(profile: PersonalProfile): string {
  return `${profileSource(profile)} · ${profile.version}`
}

export function formatWorldSubtitle(
  world: LibraryWorldItem,
  backingProfile: PersonalProfile | undefined
): string {
  if (!backingProfile) return 'Missing backing instance'
  return `${backingProfile.name} · ${backingProfile.version}`
}

export function formatByteSize(bytes: number): string {
  const formatter = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 })
  if (bytes < 1024 ** 2) {
    return `${formatter.format(bytes / 1024)} KiB`
  }
  return `${formatter.format(bytes / 1024 ** 2)} MiB`
}

export function filterProfiles(
  profiles: readonly PersonalProfile[],
  rawQuery: string
): PersonalProfile[] {
  const needle = rawQuery.trim().toLowerCase()
  if (!needle) return [...profiles]
  return profiles.filter((profile) =>
    `${profile.name} ${profileSource(profile)} ${profile.version}`.toLowerCase().includes(needle)
  )
}

export function filterWorlds(
  worlds: readonly LibraryWorldItem[],
  profilesById: ReadonlyMap<string, PersonalProfile>,
  rawQuery: string
): LibraryWorldItem[] {
  const needle = rawQuery.trim().toLowerCase()
  if (!needle) return [...worlds]
  return worlds.filter((world) => {
    const backing = profilesById.get(world.profileId)
    const haystack = [
      world.name,
      world.directory ?? '',
      world.backingLabel ?? '',
      backing?.name ?? '',
      backing ? profileSource(backing) : '',
      backing?.version ?? '',
      world.gameMode ?? ''
    ]
      .join(' ')
      .toLowerCase()
    return haystack.includes(needle)
  })
}

export interface LibraryRailGroup<T> {
  id: 'results' | 'pinned' | 'recent' | 'all'
  label: string
  icon: LibraryIconName
  items: T[]
}

export function groupRailItems<T>(
  items: readonly T[],
  options: {
    mode: LibraryMode
    isFiltering: boolean
    isPinned: (item: T) => boolean
    isRecent: (item: T) => boolean
  }
): LibraryRailGroup<T>[] {
  if (options.isFiltering) {
    return items.length
      ? [{ id: 'results', label: 'Results', icon: 'search', items: [...items] }]
      : []
  }

  const pinned: T[] = []
  const recent: T[] = []
  const rest: T[] = []

  for (const item of items) {
    if (options.isPinned(item)) pinned.push(item)
    else if (options.isRecent(item)) recent.push(item)
    else rest.push(item)
  }

  const groups: LibraryRailGroup<T>[] = []
  if (pinned.length) groups.push({ id: 'pinned', label: 'Pinned', icon: 'pin', items: pinned })
  if (recent.length) groups.push({ id: 'recent', label: 'Recent', icon: 'history', items: recent })
  if (rest.length) {
    groups.push({
      id: 'all',
      label: options.mode === 'Worlds' ? 'All worlds' : 'All instances',
      icon: 'library',
      items: rest
    })
  }
  return groups
}

export function deriveReadinessSummary(input: {
  profile: PersonalProfile
  setupReport?: SetupReport
  gameReceipt?: GameFilesReceipt
  setupWork?: LibraryActiveWork | null
  setupError?: string
  needsReview?: boolean
  disabled?: boolean
  isWorldTarget?: boolean
  isServerTarget?: boolean
}): LibraryReadinessSummary {
  const {
    profile,
    setupReport,
    gameReceipt,
    setupWork,
    setupError,
    needsReview,
    disabled,
    isWorldTarget,
    isServerTarget
  } = input
  const key = setupKey(profile)
  const workingHere = setupWork?.key === key
  const clientVerified = setupReport?.clientFile.status === 'verified'
  const gamePrepared = clientVerified && !!setupReport?.gameFilesPrepared && !needsReview
  const prepareFromCache =
    clientVerified && !!setupReport?.gameFilesCached && !setupReport.gameFilesPrepared && !needsReview
  const managedJdkReady = setupReport?.managedJava.status === 'ready'
  const awaitingPack = packAwaitingSupport(profile)
  const targetUnavailableSuffix = isServerTarget
    ? ' · direct server join unavailable'
    : isWorldTarget
      ? ' · direct world launch unavailable'
      : ''

  if (awaitingPack) {
    return {
      tone: 'pending',
      statusLabel: 'Pack preparation pending',
      primaryActionLabel: isServerTarget ? 'Join' : 'Play',
      primaryHint: 'Pack preparation pending',
      primaryDisabled: !!disabled
    }
  }

  if (workingHere && setupWork) {
    if (setupWork.action === 'launchReview') {
      return {
        tone: 'working',
        statusLabel: WORKING_ACTION_LABELS[setupWork.action],
        primaryActionLabel: isServerTarget ? 'Join' : 'Play',
        primaryHint: WORKING_ACTION_LABELS[setupWork.action],
        primaryDisabled: !!disabled
      }
    }
    return {
      tone: 'working',
      statusLabel: WORKING_ACTION_LABELS[setupWork.action],
      primaryActionLabel: 'Preparing…',
      primaryHint: WORKING_ACTION_LABELS[setupWork.action],
      primaryDisabled: true
    }
  }

  if (setupError) {
    return {
      tone: 'attention',
      statusLabel: 'Setup needs attention',
      primaryActionLabel: isServerTarget ? 'Join' : 'Play',
      primaryHint: 'Setup needs attention',
      primaryDisabled: !!disabled
    }
  }

  if (prepareFromCache) {
    return {
      tone: 'pending',
      statusLabel: 'Instance files required',
      primaryActionLabel: isServerTarget ? 'Join' : 'Play',
      primaryHint: `Instance files required${targetUnavailableSuffix}`,
      primaryDisabled: !!disabled
    }
  }

  if (gamePrepared || gameReceipt) {
    const readyHint = isServerTarget
      ? managedJdkReady
        ? 'Direct server join unavailable'
        : 'Java required · direct server join unavailable'
      : isWorldTarget
        ? managedJdkReady
          ? 'Direct world launch unavailable'
          : 'Java required · direct world launch unavailable'
        : managedJdkReady
          ? 'Launch unavailable'
          : 'Java required'
    return {
      tone: 'ready',
      statusLabel: 'Game files ready',
      primaryActionLabel: isServerTarget ? 'Join' : 'Play',
      primaryHint: readyHint,
      primaryDisabled: !!disabled
    }
  }

  return {
    tone: 'pending',
    statusLabel: needsReview ? 'Repair game files' : 'Installation required',
    primaryActionLabel: isServerTarget ? 'Join' : 'Play',
    primaryHint: `Installation required${targetUnavailableSuffix}`,
    primaryDisabled: !!disabled
  }
}

export interface LibraryHistoryController {
  readonly length: number
  push(entry: LibraryNavEntry): void
  pop(): LibraryNavEntry | undefined
  clear(): void
}

function sameNavEntry(a: LibraryNavEntry, b: LibraryNavEntry): boolean {
  return (
    a.mode === b.mode &&
    a.selectedId === b.selectedId &&
    a.targetId === b.targetId &&
    a.tab === b.tab &&
    a.detailOpen === b.detailOpen
  )
}

export function createLibraryHistory(limit = 50): LibraryHistoryController {
  const stack: LibraryNavEntry[] = []
  return {
    get length() {
      return stack.length
    },
    push(entry: LibraryNavEntry) {
      const top = stack[stack.length - 1]
      if (top && sameNavEntry(top, entry)) return
      stack.push({ ...entry })
      if (stack.length > limit) stack.shift()
    },
    pop(): LibraryNavEntry | undefined {
      return stack.pop()
    },
    clear() {
      stack.length = 0
    }
  }
}

export interface LibraryRailProps {
  mode: LibraryMode
  resolvedTheme?: LibraryTheme
  profiles: readonly PersonalProfile[]
  worlds?: readonly LibraryWorldItem[]
  selectedProfileId: string | null
  selectedWorldId?: string | null
  query: string
  loading?: boolean
  ready?: boolean
  disabled?: boolean
  /** Optional override for the hero primary button's disabled state (defaults to `disabled`). */
  primaryActionDisabled?: boolean
  failureMessage?: string
  /** Optional static scenery image path for the compact return card. */
  sceneryImageSrc?: string | null
  /** Optional metrics / icon / pin lookup keyed by profile ID. */
  instanceMetrics?: Readonly<Record<string, LibraryInstanceMetrics>>
  /** Explicit unavailable explanation when `worlds` is undefined. */
  worldsUnavailableReason?: string
  worldsLoading?: boolean
  worldsFailure?: string
  worldsScanNotice?: string
  /** Optional fallback notice when persisted library mode preference could not be read. */
  modeIssueNotice?: string
  onModeChange: (mode: LibraryMode) => void
  onRepairLibraryMode?: (mode: LibraryMode) => void
  onReloadWorlds?: () => void
  onQueryChange: (query: string) => void
  onSelectProfile: (profileId: string) => void
  onSelectWorld?: (worldId: string) => void
  onCreateProfile?: (opener: HTMLElement | null) => void
  onImportPack?: (opener: HTMLElement | null) => void
  onEditProfile?: (mode: ProfileMode, profile: PersonalProfile, opener: HTMLElement | null) => void
  onOpenGameFolder?: (profile: PersonalProfile) => void
  onTogglePin?: (kind: 'profile' | 'world', id: string) => void
  onReload?: () => void
  railFooter?: Snippet
}

export interface LibraryHeroProps {
  profile: PersonalProfile
  world?: LibraryWorldItem | null
  server?: LibraryServerItem | null
  resolvedTheme?: LibraryTheme
  readiness: LibraryReadinessSummary
  /** Optional static scenery still path. Falls back to neutral surface if missing or broken. */
  sceneryImageSrc?: string | null
  sceneryName?: string | null
  sceneryOptions?: readonly LibrarySceneryOption[]
  selectedSceneryId?: string | null
  sceneryUnavailableReason?: string
  pinned?: boolean
  pinUnavailableReason?: string
  disabled?: boolean
  /** Optional override for the hero primary button's disabled state (defaults to `disabled`). */
  primaryDisabled?: boolean
  overflowActions?: readonly LibraryMenuAction[]
  onPrimaryAction?: (opener: HTMLElement | null) => void
  onTogglePin?: () => void
  onSelectScenery?: (sceneryId: string | null) => void
  onOpenCredits?: () => void
  onEditProfile?: (mode: ProfileMode, profile: PersonalProfile, opener: HTMLElement | null) => void
  onOpenGameFolder?: (profile: PersonalProfile) => void
  heroActions?: Snippet
}

export interface LibraryContextCardProps {
  profile: PersonalProfile
  setupReport?: SetupReport
  gameReceipt?: GameFilesReceipt
  readiness: LibraryReadinessSummary
  metrics?: LibraryInstanceMetrics
  activeTab: LibraryTab
  disabled?: boolean
  onOpenSettings: () => void
  contextExtra?: Snippet
}

export interface CombinedLibraryProps {
  /** Personal profiles from `personal_library` (`App.svelte` state). */
  profiles: readonly PersonalProfile[]
  /** Currently selected profile ID (`App.svelte` `personalId`). */
  selectedProfileId?: string | null
  /** Active top-level rail mode (`Worlds` default per migration spec, or explicit preference). */
  mode?: LibraryMode
  /** Optional real world entries when world-library bridge is available. */
  worlds?: readonly LibraryWorldItem[]
  /** Currently selected world ID when in Worlds mode. */
  selectedWorldId?: string | null
  /** Recommended readable world ID from the world library, if any. */
  recommendedWorldId?: string | null
  /** Per-instance local worlds for the active profile (from saved instance targets). */
  instanceWorlds?: readonly LibraryWorldItem[]
  /** Optional saved multiplayer server entries scoped to the active instance. */
  servers?: readonly LibraryServerItem[]
  /** Loading / error / scan issue state for the worlds list. */
  worldsLoading?: boolean
  worldsFailure?: string
  worldsScanNotice?: string
  /** Loading / error / save-scan state for the active instance's saved worlds and servers. */
  destinationsLoading?: boolean
  destinationsError?: string
  destinationsWorldIssue?: string
  /** Confirmed session visit status for the active instance. */
  visitStatus?: LibraryVisitStatus | null
  visitLoading?: boolean
  visitError?: string
  /** Active detail tab matching `App.svelte` `profileTab`. */
  activeTab?: LibraryTab
  /** Narrow-viewport detail open state matching `App.svelte` `detailOpen`. */
  detailOpen?: boolean
  /** Controlled or bindable search query matching `App.svelte` `query`. */
  query?: string
  /** Resolved appearance mode (`light` or `dark`). */
  resolvedTheme?: LibraryTheme
  /** Initial / controlled rail width in px (clamped 190–290, default 254). */
  railWidth?: number
  /** Setup reports keyed by `setupKey(profile)` (`App.svelte` `setupReports`). */
  setupReports?: Readonly<Record<string, SetupReport>>
  /** Setup error messages keyed by `setupKey(profile)` (`App.svelte` `setupErrors`). */
  setupErrors?: Readonly<Record<string, string>>
  /** Game download plans keyed by `setupKey(profile)` (`App.svelte` `filePlans`). */
  filePlans?: Readonly<Record<string, GameFilesPlan>>
  /** Game file receipts keyed by `setupKey(profile)` (`App.svelte` `fileReceipts`). */
  fileReceipts?: Readonly<Record<string, GameFilesReceipt>>
  /** Needs-review flags keyed by `setupKey(profile)` (`App.svelte` `fileNeedsReview`). */
  fileNeedsReview?: Readonly<Record<string, boolean>>
  /** Current active work task (`App.svelte` `setupWork`). */
  setupWork?: LibraryActiveWork | null
  /** Active Java download progress (`App.svelte` `javaProgress`). */
  javaProgress?: LibraryJavaProgress | null
  /** Active game-files progress (`App.svelte` `fileProgress`). */
  fileProgress?: GameFilesProgress | null
  /** Loading / readiness flags matching `App.svelte`. */
  loading?: boolean
  ready?: boolean
  disabled?: boolean
  /** Optional override for the hero primary button's disabled state (defaults to `disabled`). */
  primaryActionDisabled?: boolean
  failureMessage?: string
  accountStatus?: LibraryAccountStatus | null
  accountRequirement?: string
  /** Optional static scenery still image path (neutral fallback when omitted or invalid). */
  sceneryImageSrc?: string | null
  sceneryName?: string | null
  sceneryOptions?: readonly LibrarySceneryOption[]
  selectedSceneryId?: string | null
  /** Optional per-profile telemetry/icon/pin metadata supplied by host. */
  instanceMetrics?: Readonly<Record<string, LibraryInstanceMetrics>>
  /** Optional unavailable explanations overriding defaults. */
  worldsUnavailableReason?: string
  destinationsUnavailableReason?: string
  sceneryUnavailableReason?: string
  pinUnavailableReason?: string
  modeIssueNotice?: string
  /** Optional extra overflow menu actions for the active target. */
  overflowActions?: readonly LibraryMenuAction[]

  // Callbacks matching real App.svelte operations (never simulated internally)
  onModeChange?: (mode: LibraryMode) => void
  onRepairLibraryMode?: (mode: LibraryMode) => void
  onReloadWorlds?: () => void
  onReloadDestinations?: () => void
  onSelectProfile?: (profileId: string) => void
  onSelectWorld?: (worldId: string) => void
  onTabChange?: (tab: LibraryTab) => void
  onDetailOpenChange?: (open: boolean) => void
  onQueryChange?: (query: string) => void
  onRailWidthChange?: (width: number) => void
  onPrimaryAction?: (profile: PersonalProfile, opener: HTMLElement | null) => void
  onCreateProfile?: (opener: HTMLElement | null) => void
  onEditProfile?: (mode: ProfileMode, profile: PersonalProfile, opener: HTMLElement | null) => void
  onImportPack?: (opener: HTMLElement | null) => void
  onOpenGameFolder?: (profile: PersonalProfile) => void
  onReload?: () => void
  onTogglePin?: (kind: 'profile' | 'world', id: string) => void
  onSelectScenery?: (sceneryId: string | null) => void
  onOpenCredits?: () => void
  onBack?: () => void

  // Svelte 5 snippet slots preserving existing App.svelte detail actions & notices
  /** Slot rendered inside the Overview tabpanel for existing setup/readiness/diagnostics UI. */
  detailActions?: Snippet<[LibraryDetailContext]>
  /** Optional dedicated slot for Settings tabpanel (falls back to real profile properties + callbacks). */
  settingsPanel?: Snippet<[LibraryDetailContext]>
  /** Optional extra buttons inside the hero command row. */
  heroActions?: Snippet<[LibraryDetailContext]>
  /** Optional extra block inside the right-hand Instance context card. */
  contextExtra?: Snippet<[LibraryDetailContext]>
  /** Optional banner notices slot above the workspace split. */
  notices?: Snippet
  /** Optional rail footer slot (e.g., isolated Review tools switcher in host shell). */
  railFooter?: Snippet
}
