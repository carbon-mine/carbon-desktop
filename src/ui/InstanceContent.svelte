<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { onDestroy, untrack } from 'svelte'
  import { isInstanceTargetsDto, type LocalWorldDto } from './destinations'

  type ContentCategory = 'resourcePacks' | 'shaderPacks' | 'dataPacks'
  type ContentFolderState = 'listed' | 'empty' | 'missing' | 'unavailable'
  type ContentEntryKind = 'directory' | 'zip' | 'file'
  type ContentRootState = 'present' | 'missing'

  interface ContentEntryDto {
    name: string
    kind: ContentEntryKind
  }

  interface ContentFolderDto {
    category: ContentCategory
    label: string
    state: ContentFolderState
    entries: ContentEntryDto[]
    omitted: boolean
    scanLimited: boolean
    skipped: number
  }

  interface ContentInventoryDto {
    gameRoot: ContentRootState
    folders: ContentFolderDto[]
  }

  interface ModRowDto {
    label: string
    status: string
  }

  interface ModsInventoryDto {
    instancePresent: boolean
    rows: ModRowDto[]
    totalCount: number
    notes: string[]
  }

  type ModsReadDto =
    | { status: 'ready'; inventory: ModsInventoryDto }
    | { status: 'error'; message: string }

  type PacksReadDto =
    | { status: 'ready'; inventory: ContentInventoryDto }
    | { status: 'error'; message: string }

  interface InstanceContentDto {
    profileId: string
    mods: ModsReadDto
    packs: PacksReadDto
  }

  type WorldPacksState =
    | { status: 'idle' }
    | { status: 'loading' }
    | { status: 'ready'; folder: ContentFolderDto }
    | { status: 'error'; message: string }

  const UUID_V4_RE =
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i

  const COMMANDS = {
    readContent: 'read_instance_content',
    readWorldDataPacks: 'read_world_data_packs',
    readTargets: 'read_instance_targets'
  } as const

  const INVALID_PROFILE_MESSAGE = 'Invalid profile identity. Reload the profile library.'
  const CONTENT_READ_ERROR =
    'Content folders could not be read. Refresh content to try again.'
  const WORLD_PACKS_ERROR =
    'Local data packs could not be read. Refresh data packs to try again.'

  let {
    profileId,
    disabled
  }: {
    profileId: string
    disabled: boolean
  } = $props()

  let content = $state<InstanceContentDto | null>(null)
  let contentLoading = $state(false)
  let contentError = $state('')

  let worlds = $state<LocalWorldDto[]>([])
  let worldsLoading = $state(false)
  let selectedWorldDirectory = $state('')
  let worldPacks = $state<WorldPacksState>({ status: 'idle' })

  let contentSeq = 0
  let worldsSeq = 0
  let worldPacksSeq = 0
  let observedProfileId = ''

  let validProfile = $derived(isUuidV4(profileId))
  let selectedWorld = $derived(
    worlds.find((world) => world.directory === selectedWorldDirectory) ?? null
  )
  let worldPacksLoading = $derived(worldPacks.status === 'loading')
  let worldSelectId = $derived(`content-world-select-${validProfile ? profileId : 'none'}`)

  function isRecord(value: unknown): value is Record<string, unknown> {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
  }

  function isUuidV4(value: unknown): value is string {
    return typeof value === 'string' && UUID_V4_RE.test(value)
  }

  function isSafeCount(value: unknown): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
  }

  function isContentCategory(value: unknown): value is ContentCategory {
    return value === 'resourcePacks' || value === 'shaderPacks' || value === 'dataPacks'
  }

  function isContentFolderState(value: unknown): value is ContentFolderState {
    return (
      value === 'listed' ||
      value === 'empty' ||
      value === 'missing' ||
      value === 'unavailable'
    )
  }

  function isContentEntryKind(value: unknown): value is ContentEntryKind {
    return value === 'directory' || value === 'zip' || value === 'file'
  }

  function isContentEntryDto(value: unknown): value is ContentEntryDto {
    return (
      isRecord(value) &&
      typeof value.name === 'string' &&
      isContentEntryKind(value.kind)
    )
  }

  function isContentFolderDto(value: unknown): value is ContentFolderDto {
    return (
      isRecord(value) &&
      isContentCategory(value.category) &&
      typeof value.label === 'string' &&
      isContentFolderState(value.state) &&
      Array.isArray(value.entries) &&
      value.entries.every(isContentEntryDto) &&
      typeof value.omitted === 'boolean' &&
      typeof value.scanLimited === 'boolean' &&
      isSafeCount(value.skipped)
    )
  }

  function isContentInventoryDto(value: unknown): value is ContentInventoryDto {
    return (
      isRecord(value) &&
      (value.gameRoot === 'present' || value.gameRoot === 'missing') &&
      Array.isArray(value.folders) &&
      value.folders.every(isContentFolderDto)
    )
  }

  function isModRowDto(value: unknown): value is ModRowDto {
    return (
      isRecord(value) &&
      typeof value.label === 'string' &&
      typeof value.status === 'string'
    )
  }

  function isModsReadDto(value: unknown): value is ModsReadDto {
    if (!isRecord(value)) return false
    if (value.status === 'error') return typeof value.message === 'string'
    return (
      value.status === 'ready' &&
      isRecord(value.inventory) &&
      typeof value.inventory.instancePresent === 'boolean' &&
      Array.isArray(value.inventory.rows) &&
      value.inventory.rows.every(isModRowDto) &&
      isSafeCount(value.inventory.totalCount) &&
      Array.isArray(value.inventory.notes) &&
      value.inventory.notes.every((note) => typeof note === 'string')
    )
  }

  function isPacksReadDto(value: unknown): value is PacksReadDto {
    if (!isRecord(value)) return false
    if (value.status === 'error') return typeof value.message === 'string'
    return value.status === 'ready' && isContentInventoryDto(value.inventory)
  }

  function isInstanceContentDto(
    value: unknown,
    expectedProfileId: string
  ): value is InstanceContentDto {
    return (
      isRecord(value) &&
      value.profileId === expectedProfileId &&
      isModsReadDto(value.mods) &&
      isPacksReadDto(value.packs)
    )
  }

  function errorText(reason: unknown, fallback: string): string {
    return typeof reason === 'string' && reason.trim().length > 0 ? reason : fallback
  }

  function folderSummary(folder: ContentFolderDto): string {
    switch (folder.state) {
      case 'missing':
        return 'Not present'
      case 'empty':
        return 'Empty'
      case 'unavailable':
        return 'Unavailable'
      case 'listed':
        if (folder.scanLimited && folder.entries.length === 0) {
          return 'Incomplete listing'
        }
        if (folder.omitted || folder.scanLimited) {
          return `${folder.entries.length}+ listed`
        }
        return `${folder.entries.length} listed`
    }
  }

  function entryKindLabel(kind: ContentEntryKind): string {
    switch (kind) {
      case 'directory':
        return 'Folder'
      case 'zip':
        return 'ZIP archive'
      case 'file':
        return 'File'
    }
  }

  function folderKey(category: ContentCategory): string {
    switch (category) {
      case 'resourcePacks':
        return 'resource-packs'
      case 'shaderPacks':
        return 'shader-packs'
      case 'dataPacks':
        return 'world-data-packs'
    }
  }

  function resetForProfile() {
    contentSeq += 1
    worldsSeq += 1
    worldPacksSeq += 1
    content = null
    contentLoading = false
    contentError = ''
    worlds = []
    worldsLoading = false
    selectedWorldDirectory = ''
    worldPacks = { status: 'idle' }
  }

  async function loadContent(targetProfileId: string) {
    if (!isUuidV4(targetProfileId)) {
      content = null
      contentLoading = false
      contentError = INVALID_PROFILE_MESSAGE
      return
    }
    const ticket = ++contentSeq
    contentLoading = true
    contentError = ''
    try {
      const result = await invoke<unknown>(COMMANDS.readContent, {
        profileId: targetProfileId
      })
      if (ticket !== contentSeq || targetProfileId !== profileId) return
      if (!isInstanceContentDto(result, targetProfileId)) {
        content = null
        contentError = CONTENT_READ_ERROR
        return
      }
      content = result
    } catch (reason) {
      if (ticket !== contentSeq || targetProfileId !== profileId) return
      content = null
      contentError = errorText(reason, CONTENT_READ_ERROR)
    } finally {
      if (ticket === contentSeq && targetProfileId === profileId) {
        contentLoading = false
      }
    }
  }

  async function loadWorlds(targetProfileId: string) {
    if (!isUuidV4(targetProfileId)) return
    const ticket = ++worldsSeq
    worldsLoading = true
    try {
      const result = await invoke<unknown>(COMMANDS.readTargets, {
        profileId: targetProfileId
      })
      if (ticket !== worldsSeq || targetProfileId !== profileId) return
      if (!isInstanceTargetsDto(result, targetProfileId)) {
        worlds = []
        selectedWorldDirectory = ''
        worldPacks = { status: 'idle' }
        return
      }
      worlds = result.worlds
      const selectedWorldId =
        result.selected?.kind === 'world' ? result.selected.id : null
      const preferred =
        selectedWorldId !== null &&
        result.worlds.some((world) => world.directory === selectedWorldId)
          ? selectedWorldId
          : (result.worlds[0]?.directory ?? '')
      if (preferred !== selectedWorldDirectory) {
        worldPacksSeq += 1
        selectedWorldDirectory = preferred
        worldPacks = { status: 'idle' }
      }
    } catch {
      // Dedicated server-bound instances refuse `read_instance_targets`; leave
      // the rest of the Content tab usable.
      if (ticket !== worldsSeq || targetProfileId !== profileId) return
      worlds = []
      selectedWorldDirectory = ''
      worldPacks = { status: 'idle' }
    } finally {
      if (ticket === worldsSeq && targetProfileId === profileId) {
        worldsLoading = false
      }
    }
  }

  async function inspectWorldPacks() {
    if (disabled || worldPacksLoading || !selectedWorld || !isUuidV4(profileId)) return
    const targetProfileId = profileId
    const targetDirectory = selectedWorld.directory
    const ticket = ++worldPacksSeq
    worldPacks = { status: 'loading' }
    try {
      const result = await invoke<unknown>(COMMANDS.readWorldDataPacks, {
        profileId: targetProfileId,
        directory: targetDirectory
      })
      if (
        ticket !== worldPacksSeq ||
        targetProfileId !== profileId ||
        targetDirectory !== selectedWorldDirectory
      ) {
        return
      }
      if (!isContentFolderDto(result)) {
        worldPacks = { status: 'error', message: WORLD_PACKS_ERROR }
        return
      }
      worldPacks = { status: 'ready', folder: result }
    } catch (reason) {
      if (
        ticket !== worldPacksSeq ||
        targetProfileId !== profileId ||
        targetDirectory !== selectedWorldDirectory
      ) {
        return
      }
      worldPacks = {
        status: 'error',
        message: errorText(reason, WORLD_PACKS_ERROR)
      }
    }
  }

  function handleWorldChange(event: Event) {
    const select = event.currentTarget as HTMLSelectElement
    const nextDirectory = select.value
    if (nextDirectory === selectedWorldDirectory) return
    worldPacksSeq += 1
    selectedWorldDirectory = nextDirectory
    worldPacks = { status: 'idle' }
  }

  function refreshContent() {
    if (disabled || contentLoading || !isUuidV4(profileId)) return
    content = null
    worldPacksSeq++
    worldPacks = { status: 'idle' }
    void loadContent(profileId)
    void loadWorlds(profileId)
  }

  $effect(() => {
    const nextProfileId = profileId
    if (nextProfileId === observedProfileId) return
    observedProfileId = nextProfileId
    untrack(() => {
      resetForProfile()
      if (isUuidV4(nextProfileId)) {
        void loadContent(nextProfileId)
        void loadWorlds(nextProfileId)
      } else if (nextProfileId) {
        contentError = INVALID_PROFILE_MESSAGE
      }
    })
  })

  onDestroy(() => {
    contentSeq += 1
    worldsSeq += 1
    worldPacksSeq += 1
  })
</script>

{#snippet folderSection(folder: ContentFolderDto)}
  {@const key = folderKey(folder.category)}
  <section class="content-group" aria-labelledby={`content-${key}-heading`}>
    <div class="content-group-head">
      <h4 id={`content-${key}-heading`}>{folder.label}</h4>
      <span class="content-summary">{folderSummary(folder)}</span>
    </div>

    {#if folder.state === 'missing'}
      <p class="content-status" role="status">
        {folder.category === 'dataPacks'
          ? 'This world has no data-pack folder.'
          : "This folder is not in the instance's game folder. Carbon did not create it."}
      </p>
    {:else if folder.state === 'unavailable'}
      <p class="content-status" role="status">
        This folder could not be read safely. Carbon does not follow linked folders.
      </p>
    {:else if folder.state === 'listed'}
      {#if folder.entries.length === 0}
        <p class="content-status" role="status">
          {folder.scanLimited
            ? 'No supported items were found before the scan stopped.'
            : 'No supported items.'}
        </p>
      {:else}
        <ul class="content-list">
          {#each folder.entries as entry, index (`${key}:${index}:${entry.name}`)}
            <li class="content-row">
              <span class="content-row-name"><bdi>{entry.name}</bdi></span>
              <span class="content-row-meta">{entryKindLabel(entry.kind)}</span>
            </li>
          {/each}
        </ul>
      {/if}
      {#if folder.omitted}
        <p class="content-status" role="status">
          Only the first {folder.entries.length} entries are shown.
        </p>
      {/if}
      {#if folder.scanLimited}
        <p class="content-status" role="status">
          The scan stopped at its entry limit; more entries may exist.
        </p>
      {/if}
      {#if folder.skipped > 0}
        <p class="content-status" role="status">
          Some entries were skipped because their names or types are unsupported.
        </p>
      {/if}
    {/if}
  </section>
{/snippet}

<section class="instance-content" aria-labelledby="content-heading">
  <h3 id="content-heading">Content</h3>

  {#if selectedWorld}
    <section class="content-group" aria-labelledby="world-packs-heading">
      <h4 id="world-packs-heading">Data packs for <bdi>{selectedWorld.name}</bdi></h4>

      {#if worlds.length > 1}
        <div class="content-world-picker">
          <label for={worldSelectId}>World</label>
          <select
            id={worldSelectId}
            value={selectedWorldDirectory}
            disabled={disabled || worldsLoading}
            onchange={handleWorldChange}
          >
            {#each worlds as world (world.worldKey)}
              <option value={world.directory}>{world.name}</option>
            {/each}
          </select>
        </div>
      {/if}

      <div class="content-actions">
        <button
          type="button"
          class="content-button"
          disabled={disabled || worldPacksLoading || !validProfile}
          onclick={() => void inspectWorldPacks()}
        >
          {worldPacks.status === 'idle' ? 'Inspect data packs' : 'Refresh data packs'}
        </button>
      </div>

      {#if worldPacks.status === 'loading'}
        <p class="content-status" role="status">Reading local data packs…</p>
      {:else if worldPacks.status === 'error'}
        <p class="content-error" role="alert">{worldPacks.message}</p>
      {:else if worldPacks.status === 'ready'}
        <p class="content-status" role="status">
          Minecraft manages activation for this world.
        </p>
        {@render folderSection(worldPacks.folder)}
      {/if}
    </section>
  {/if}

  <p class="content-description">
    Read-only inventory of local mods, resource packs and shader packs.
  </p>

  {#if contentError}
    <p class="content-error" role="alert">{contentError}</p>
  {:else if contentLoading || !content}
    <p class="content-status" role="status">Reading content folders…</p>
  {:else}
    <section class="content-group" aria-labelledby="content-mods-heading">
      <h4 id="content-mods-heading">Mods</h4>
      {#if content.mods.status === 'error'}
        <p class="content-status" role="status">{content.mods.message}</p>
      {:else}
        {#if content.mods.inventory.rows.length === 0}
          <p class="content-status" role="status">
            {content.mods.inventory.instancePresent
              ? 'No mods listed.'
              : 'This instance has no prepared content directory yet.'}
          </p>
        {:else}
          <ul class="content-list">
            {#each content.mods.inventory.rows as row, index (`mod:${index}:${row.label}`)}
              <li class="content-row">
                <span class="content-row-name"><bdi>{row.label}</bdi></span>
                <span class="content-row-meta">{row.status}</span>
              </li>
            {/each}
          </ul>
        {/if}
        {#each content.mods.inventory.notes as note (note)}
          <p class="content-status" role="status">{note}</p>
        {/each}
        {#if content.mods.inventory.totalCount > content.mods.inventory.rows.length}
          <p class="content-status" role="status">
            Showing {content.mods.inventory.rows.length} of {content.mods.inventory.totalCount}
            entries.
          </p>
        {/if}
      {/if}
    </section>

    {#if content.packs.status === 'error'}
      <p class="content-status" role="status">{content.packs.message}</p>
    {:else}
      {#if content.packs.inventory.gameRoot === 'missing'}
        <p class="content-status" role="status">
          This instance has no game folder yet, so there is no content to list.
        </p>
      {/if}
      {#each content.packs.inventory.folders as folder (folder.category)}
        {@render folderSection(folder)}
      {/each}
    {/if}
  {/if}

  <div class="content-actions">
    <button
      type="button"
      class="content-button"
      disabled={disabled || contentLoading || !validProfile}
      onclick={refreshContent}
    >
      Refresh content
    </button>
  </div>
</section>

<style>
  .instance-content {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
    min-inline-size: 0;
    font-size: 0.875rem;
    color: var(--foreground, #f3f5f7);
  }

  h3,
  h4,
  p {
    margin: 0;
  }

  h3 {
    font-size: 1.06rem;
    font-weight: 600;
    line-height: 1.25;
  }

  h4 {
    font-size: 0.9rem;
    font-weight: 600;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }

  .content-description,
  .content-status,
  .content-summary,
  .content-row-meta {
    color: var(--desktop-muted, #a9b2ba);
  }

  .content-description,
  .content-status {
    font-size: 0.85rem;
    max-inline-size: 70ch;
  }

  .content-error {
    padding: 0.45rem 0.65rem;
    border-inline-start: 3px solid var(--foreground, #f3f5f7);
    background: var(--desktop-layer, #1e2226);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }

  .content-group {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
    padding-block: 0.25rem;
    min-inline-size: 0;
  }

  .content-group-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 0.75rem;
    min-inline-size: 0;
  }

  .content-summary {
    flex: none;
    font-size: 0.78rem;
    white-space: nowrap;
  }

  .content-world-picker {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
    font-size: 0.85rem;
  }

  .content-world-picker select {
    min-block-size: 2rem;
    max-inline-size: 100%;
    padding: 0.25rem 0.55rem;
    border: 1px solid var(--desktop-control-line, #3a4046);
    border-radius: var(--desktop-radius-control, 7px);
    background: var(--desktop-surface, #171a1e);
    color: var(--foreground, #f3f5f7);
    font: inherit;
  }

  .content-list {
    list-style: none;
    margin: 0;
    padding: 0;
    min-inline-size: 0;
  }

  .content-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 0.75rem;
    padding-block: 0.3rem;
    border-block-start: 1px solid var(--desktop-line, #3a4046);
    min-inline-size: 0;
  }

  .content-row-name {
    flex: 1 1 auto;
    min-inline-size: 0;
    overflow-wrap: anywhere;
  }

  .content-row-meta {
    flex: none;
    font-size: 0.78rem;
    white-space: nowrap;
  }

  .content-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .content-button {
    min-block-size: 2rem;
    padding: 0.35rem 0.75rem;
    border: 1px solid var(--desktop-control-line, #3a4046);
    border-radius: var(--desktop-radius-control, 7px);
    background: var(--desktop-layer, #1e2226);
    color: var(--foreground, #f3f5f7);
    font: inherit;
    font-size: 0.85rem;
    cursor: pointer;
  }

  .content-button:hover:enabled {
    background: var(--desktop-hover, #2a3036);
  }

  .content-button:disabled {
    opacity: 0.58;
    cursor: default;
  }

  .content-button:focus-visible,
  .content-world-picker select:focus-visible {
    outline: 2px solid var(--desktop-focus, #84eaba);
    outline-offset: 2px;
  }

  @media (forced-colors: active) {
    .content-button,
    .content-world-picker select,
    .content-row {
      border-color: ButtonText;
    }

    .content-button:focus-visible,
    .content-world-picker select:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
