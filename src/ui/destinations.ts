// SPDX-License-Identifier: MPL-2.0
import { invoke } from '@tauri-apps/api/core'
import type {
  LibraryMode,
  LibraryServerItem,
  LibraryVisitStatus,
  LibraryWorldItem
} from './library'

export const DESTINATION_COMMANDS = {
  isComparisonReview: 'is_comparison_review',
  setLibraryMode: 'set_library_mode',
  readLibraryMode: 'read_library_mode',
  readWorldLibrary: 'read_world_library',
  readInstanceTargets: 'read_instance_targets',
  readWorldPreview: 'read_world_preview'
} as const

export const NO_VERIFIED_VISIT_MESSAGE =
  'No verified world visit recorded for this instance.'

export type BackendLibraryMode = 'worlds' | 'instances'
export type WorldBacking = 'local' | 'imported' | 'serverBound' | 'managed'
export type WorldLaunch = 'unavailable'
export type MapCoverage = 'complete' | 'partial'

export interface LibraryModeReadDto {
  mode: BackendLibraryMode
  issue: string | null
}

export interface WorldIdDto {
  instance: string
  directory: string
}

export interface LibraryWorldDto {
  key: string
  id: WorldIdDto
  displayName: string
  backing: WorldBacking
  instanceName: string
  version: string
  loader: string | null
  selected: boolean
  issue: string | null
  launch: WorldLaunch
}

export interface WorldIssueDto {
  instanceId: string
  instanceName: string
  message: string
}

export interface WorldLibraryDto {
  worlds: LibraryWorldDto[]
  issues: WorldIssueDto[]
  recommendedKey: string | null
}

export type TargetKeyDto =
  | { kind: 'world'; id: string }
  | { kind: 'server'; id: string }

export interface LocalWorldDto {
  worldKey: string
  directory: string
  name: string
  key: TargetKeyDto
}

export interface SavedDestinationDto {
  id: string
  name: string
  address: string
}

export interface MissingWorldLabelDto {
  directory: string
  label: string
}

export interface InstanceTargetsDto {
  profileId: string
  revision: string | null
  worlds: LocalWorldDto[]
  destinations: SavedDestinationDto[]
  selected: TargetKeyDto | null
  worldIssue: string | null
  missingLabels: MissingWorldLabelDto[]
}

export type WorldDestinationDto =
  | { kind: 'localWorld'; directory: string }
  | { kind: 'multiplayer'; address: string }

export interface EntryKeyDto {
  instance: string
  sequence: number
  destination: WorldDestinationDto
  dimension: string
}

export type WorldMapDto =
  | { state: 'noCapture' }
  | { state: 'preparing' }
  | { state: 'unsupported' }
  | { state: 'unreadable' }
  | { state: 'drawable'; coverage: MapCoverage; imageAvailable: boolean }

export interface WorldVisitDto {
  key: EntryKeyDto
  displayName: string
  map: WorldMapDto
  statusMessage: string
}

export interface WorldPreviewDto {
  profileId: string
  visit: WorldVisitDto | null
  statusMessage: string
}

const UUID_V4_RE =
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

function isNullableString(value: unknown): value is string | null {
  return value === null || typeof value === 'string'
}

function isUuidV4(value: unknown): value is string {
  return typeof value === 'string' && UUID_V4_RE.test(value)
}

function isBackendLibraryMode(value: unknown): value is BackendLibraryMode {
  return value === 'worlds' || value === 'instances'
}

function isWorldBacking(value: unknown): value is WorldBacking {
  return (
    value === 'local' ||
    value === 'imported' ||
    value === 'serverBound' ||
    value === 'managed'
  )
}

function isWorldIdDto(value: unknown): value is WorldIdDto {
  return (
    isRecord(value) &&
    isUuidV4(value.instance) &&
    typeof value.directory === 'string' &&
    value.directory.length > 0
  )
}

function isLibraryWorldDto(value: unknown): value is LibraryWorldDto {
  return (
    isRecord(value) &&
    isWorldIdDto(value.id) &&
    typeof value.key === 'string' &&
    value.key === `${value.id.instance}:${value.id.directory}` &&
    typeof value.displayName === 'string' &&
    isWorldBacking(value.backing) &&
    typeof value.instanceName === 'string' &&
    typeof value.version === 'string' &&
    isNullableString(value.loader) &&
    typeof value.selected === 'boolean' &&
    isNullableString(value.issue) &&
    value.launch === 'unavailable'
  )
}

function isWorldIssueDto(value: unknown): value is WorldIssueDto {
  return (
    isRecord(value) &&
    isUuidV4(value.instanceId) &&
    typeof value.instanceName === 'string' &&
    typeof value.message === 'string'
  )
}

function isTargetKeyDto(value: unknown): value is TargetKeyDto {
  if (!isRecord(value)) return false
  if (value.kind === 'world') {
    return typeof value.id === 'string' && value.id.length > 0
  }
  if (value.kind === 'server') {
    return isUuidV4(value.id)
  }
  return false
}

function isSavedDestinationDto(value: unknown): value is SavedDestinationDto {
  return (
    isRecord(value) &&
    isUuidV4(value.id) &&
    typeof value.name === 'string' &&
    value.name.trim().length > 0 &&
    typeof value.address === 'string' &&
    value.address.length > 0 &&
    value.address.length <= 260
  )
}

function isLocalWorldDto(value: unknown, profileId: string): value is LocalWorldDto {
  return (
    isRecord(value) &&
    typeof value.directory === 'string' &&
    value.directory.length > 0 &&
    typeof value.name === 'string' &&
    isTargetKeyDto(value.key) &&
    value.key.kind === 'world' &&
    value.key.id === value.directory &&
    typeof value.worldKey === 'string' &&
    value.worldKey === `${profileId}:${value.directory}`
  )
}

function isMissingWorldLabelDto(value: unknown): value is MissingWorldLabelDto {
  return (
    isRecord(value) &&
    typeof value.directory === 'string' &&
    value.directory.length > 0 &&
    typeof value.label === 'string' &&
    value.label.trim().length > 0
  )
}

function isWorldDestinationDto(value: unknown): value is WorldDestinationDto {
  if (!isRecord(value)) return false
  if (value.kind === 'localWorld') {
    return typeof value.directory === 'string' && value.directory.length > 0
  }
  if (value.kind === 'multiplayer') {
    return (
      typeof value.address === 'string' &&
      value.address.length > 0 &&
      value.address.length <= 260
    )
  }
  return false
}

function isWorldMapDto(value: unknown): value is WorldMapDto {
  if (!isRecord(value)) return false
  if (
    value.state === 'noCapture' ||
    value.state === 'preparing' ||
    value.state === 'unsupported' ||
    value.state === 'unreadable'
  ) {
    return true
  }
  return (
    value.state === 'drawable' &&
    (value.coverage === 'complete' || value.coverage === 'partial') &&
    typeof value.imageAvailable === 'boolean'
  )
}

function isWorldVisitDto(value: unknown, profileId: string): value is WorldVisitDto {
  return (
    isRecord(value) &&
    isRecord(value.key) &&
    isUuidV4(value.key.instance) &&
    value.key.instance === profileId &&
    typeof value.key.sequence === 'number' &&
    Number.isSafeInteger(value.key.sequence) &&
    value.key.sequence >= 0 &&
    isWorldDestinationDto(value.key.destination) &&
    typeof value.key.dimension === 'string' &&
    typeof value.displayName === 'string' &&
    isWorldMapDto(value.map) &&
    typeof value.statusMessage === 'string'
  )
}

export function isLibraryModeReadDto(value: unknown): value is LibraryModeReadDto {
  return (
    isRecord(value) &&
    isBackendLibraryMode(value.mode) &&
    isNullableString(value.issue)
  )
}

export function isWorldLibraryDto(value: unknown): value is WorldLibraryDto {
  return (
    isRecord(value) &&
    Array.isArray(value.worlds) &&
    value.worlds.every(isLibraryWorldDto) &&
    Array.isArray(value.issues) &&
    value.issues.every(isWorldIssueDto) &&
    isNullableString(value.recommendedKey)
  )
}

export function isInstanceTargetsDto(
  value: unknown,
  expectedProfileId?: string
): value is InstanceTargetsDto {
  if (!isRecord(value) || !isUuidV4(value.profileId)) return false
  if (expectedProfileId !== undefined && value.profileId !== expectedProfileId) {
    return false
  }
  const profileId = value.profileId
  return (
    (value.revision === null || isUuidV4(value.revision)) &&
    Array.isArray(value.worlds) &&
    value.worlds.every((world) => isLocalWorldDto(world, profileId)) &&
    Array.isArray(value.destinations) &&
    value.destinations.every(isSavedDestinationDto) &&
    (value.selected === null || isTargetKeyDto(value.selected)) &&
    isNullableString(value.worldIssue) &&
    Array.isArray(value.missingLabels) &&
    value.missingLabels.every(isMissingWorldLabelDto)
  )
}

export function isWorldPreviewDto(
  value: unknown,
  expectedProfileId?: string
): value is WorldPreviewDto {
  if (!isRecord(value) || !isUuidV4(value.profileId)) return false
  if (expectedProfileId !== undefined && value.profileId !== expectedProfileId) {
    return false
  }
  return (
    (value.visit === null || isWorldVisitDto(value.visit, value.profileId)) &&
    typeof value.statusMessage === 'string'
  )
}

export async function isComparisonReview(): Promise<boolean> {
  const result = await invoke<unknown>(DESTINATION_COMMANDS.isComparisonReview)
  if (typeof result !== 'boolean') {
    throw 'Could not read the startup library view.'
  }
  return result
}

export async function readLibraryMode(): Promise<LibraryModeReadDto> {
  const result = await invoke<unknown>(DESTINATION_COMMANDS.readLibraryMode)
  if (!isLibraryModeReadDto(result)) {
    throw 'Could not read your library view preference. Reopen Carbon Desktop and try again.'
  }
  return result
}

export async function setLibraryMode(
  mode: BackendLibraryMode
): Promise<BackendLibraryMode> {
  if (!isBackendLibraryMode(mode)) {
    throw 'Could not save your library view preference. Try again.'
  }
  const result = await invoke<unknown>(DESTINATION_COMMANDS.setLibraryMode, {
    mode
  })
  if (!isBackendLibraryMode(result)) {
    throw 'Could not save your library view preference. Try again.'
  }
  return result
}

export async function readWorldLibrary(): Promise<WorldLibraryDto> {
  const result = await invoke<unknown>(DESTINATION_COMMANDS.readWorldLibrary)
  if (!isWorldLibraryDto(result)) {
    throw 'Could not read your local worlds. Reload the library and try again.'
  }
  return result
}

export async function readInstanceTargets(
  profileId: string
): Promise<InstanceTargetsDto> {
  if (!isUuidV4(profileId)) {
    throw 'This instance could not be found. Reload the library and try again.'
  }
  const result = await invoke<unknown>(DESTINATION_COMMANDS.readInstanceTargets, {
    profileId
  })
  if (!isInstanceTargetsDto(result, profileId)) {
    throw 'Could not read saved worlds and servers for this instance. Refresh and try again.'
  }
  return result
}

export async function readWorldPreview(profileId: string): Promise<WorldPreviewDto> {
  if (!isUuidV4(profileId)) {
    throw 'This instance could not be found. Reload the library and try again.'
  }
  const result = await invoke<unknown>(DESTINATION_COMMANDS.readWorldPreview, {
    profileId
  })
  if (!isWorldPreviewDto(result, profileId)) {
    throw 'Could not read visit status for this instance. Refresh and try again.'
  }
  return result
}

export function toLibraryMode(mode: BackendLibraryMode): LibraryMode {
  return mode === 'worlds' ? 'Worlds' : 'Instances'
}

export function toBackendLibraryMode(mode: LibraryMode): BackendLibraryMode {
  return mode === 'Worlds' ? 'worlds' : 'instances'
}

export function formatWorldBackingLabel(backing: WorldBacking): string {
  switch (backing) {
    case 'local':
      return 'Local'
    case 'imported':
      return 'Imported'
    case 'serverBound':
      return 'Server-bound'
    case 'managed':
      return 'Managed'
  }
}

export function formatLibraryModeIssue(mode: LibraryMode, issue: string): string {
  return `${issue} Using ${mode} for this session. Your instances and saves are unchanged.`
}

export function formatWorldDimensionLabel(dimension: string): string {
  switch (dimension) {
    case 'minecraft:overworld':
      return 'Overworld'
    case 'minecraft:the_nether':
      return 'The Nether'
    case 'minecraft:the_end':
      return 'The End'
    default:
      return dimension
  }
}

export function formatWorldLibraryIssues(library: WorldLibraryDto): string | null {
  const count = library.issues.length
  if (count === 0) return null
  return `Could not finish scanning saves for ${count} ${count === 1 ? 'instance' : 'instances'}. Readable worlds are still shown and your other saves were left untouched.`
}

export function formatWorldPreviewStatus(
  preview: WorldPreviewDto | null | undefined
): string {
  return preview?.statusMessage ?? NO_VERIFIED_VISIT_MESSAGE
}

export function formatConfirmedVisitSummary(
  preview: WorldPreviewDto | null | undefined
): LibraryVisitStatus | null {
  if (!preview) return null
  const visit = preview.visit
  if (!visit) {
    return {
      confirmed: false,
      statusMessage: preview.statusMessage || NO_VERIFIED_VISIT_MESSAGE
    }
  }
  const imageAvailable =
    visit.map.state === 'drawable' && visit.map.imageAvailable
  let statusMessage = visit.statusMessage
  if (visit.map.state === 'drawable' && !visit.map.imageAvailable) {
    statusMessage = statusMessage
      ? `${statusMessage} · Map image is not available in this window yet.`
      : 'Map image is not available in this window yet.'
  }
  return {
    confirmed: true,
    displayName: visit.displayName,
    dimension: formatWorldDimensionLabel(visit.key.dimension),
    destinationKind: visit.key.destination.kind,
    statusMessage,
    imageAvailable
  }
}

/**
 * True only when the session preview store holds a confirmed entry for this
 * exact backing instance UUID and exact save directory. Never inferred from
 * saved launch-target selection or process startup.
 */
export function isConfirmedWorldVisit(
  world: WorldIdDto,
  preview: WorldPreviewDto | null | undefined
): boolean {
  const visit = preview?.visit
  if (!visit) return false
  return (
    visit.key.instance === world.instance &&
    visit.key.destination.kind === 'localWorld' &&
    visit.key.destination.directory === world.directory
  )
}

/**
 * True only when the session preview store holds a confirmed entry for this
 * exact backing instance UUID and normalized server address.
 */
export function isConfirmedServerVisit(
  profileId: string,
  address: string,
  preview: WorldPreviewDto | null | undefined
): boolean {
  const visit = preview?.visit
  if (!visit) return false
  return (
    visit.key.instance === profileId &&
    visit.key.destination.kind === 'multiplayer' &&
    visit.key.destination.address === address
  )
}

export function hasDrawableWorldMap(
  world: WorldIdDto,
  preview: WorldPreviewDto | null | undefined
): boolean {
  if (!isConfirmedWorldVisit(world, preview)) return false
  const map = preview?.visit?.map
  return map?.state === 'drawable' && map.imageAvailable
}

/**
 * Preserve an existing explicit selection identity across background reloads
 * (matching GPUI `load_worlds`). Recommend a readable world only when no
 * selection is currently held.
 */
export function resolveSelectedWorldId(
  library: WorldLibraryDto,
  currentWorldId: string | null
): string | null {
  if (currentWorldId !== null) return currentWorldId
  return library.recommendedKey
}

export function isTargetSelected(
  targets: InstanceTargetsDto,
  kind: 'world' | 'server',
  id: string
): boolean {
  return targets.selected?.kind === kind && targets.selected.id === id
}

/**
 * Adapt `WorldLibraryDto` entries to `CombinedLibrary` `LibraryWorldItem[]`
 * without fabricating metadata, visits, pins, recents, or map availability.
 */
export function toCombinedWorldItems(
  library: WorldLibraryDto,
  previewsByProfile?: Readonly<Record<string, WorldPreviewDto | undefined>>
): LibraryWorldItem[] {
  return library.worlds.map((world) => {
    const preview = previewsByProfile?.[world.id.instance]
    return {
      id: world.key,
      name: world.displayName,
      profileId: world.id.instance,
      directory: world.id.directory,
      backingLabel: formatWorldBackingLabel(world.backing),
      preferredTarget: world.selected,
      issue: world.issue,
      launchUnavailable: world.launch === 'unavailable',
      confirmedLastVisit: isConfirmedWorldVisit(world.id, preview),
      hasMap: hasDrawableWorldMap(world.id, preview)
    }
  })
}

/**
 * Adapt per-profile `InstanceTargetsDto` local worlds to `CombinedLibrary`
 * `LibraryWorldItem[]` while preserving exact `worldKey` identity.
 */
export function toCombinedTargetWorlds(
  targets: InstanceTargetsDto,
  preview?: WorldPreviewDto | null
): LibraryWorldItem[] {
  return targets.worlds.map((world) => {
    const id: WorldIdDto = {
      instance: targets.profileId,
      directory: world.directory
    }
    return {
      id: world.worldKey,
      name: world.name,
      profileId: targets.profileId,
      directory: world.directory,
      preferredTarget: isTargetSelected(targets, 'world', world.directory),
      launchUnavailable: true,
      confirmedLastVisit: isConfirmedWorldVisit(id, preview),
      hasMap: hasDrawableWorldMap(id, preview)
    }
  })
}

/**
 * Adapt per-profile `InstanceTargetsDto` saved servers to `CombinedLibrary`
 * `LibraryServerItem[]` without fabricating visits or icons.
 */
export function toCombinedServerItems(
  targets: InstanceTargetsDto,
  preview?: WorldPreviewDto | null
): LibraryServerItem[] {
  return targets.destinations.map((server) => ({
    id: server.id,
    name: server.name,
    profileId: targets.profileId,
    address: server.address,
    preferredTarget: isTargetSelected(targets, 'server', server.id),
    confirmedLastVisit: isConfirmedServerVisit(
      targets.profileId,
      server.address,
      preview
    )
  }))
}
