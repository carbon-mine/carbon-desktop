<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { onDestroy, tick, untrack } from 'svelte'
  import { Dialog } from './controls'

  interface Props {
    profileId: string
    disabled: boolean
    onIcon: (id:string,url:string)=>void
  }

  interface ProfileIconDto {
    profileId: string
    savedIconId: string | null
    unavailableChoice: boolean
    iconId: string
    label: string
    dataUrl: string
    automaticId: string
    automaticLabel: string
  }

  interface IconChoiceDto {
    id: string
    label: string
    dataUrl: string
  }

  interface IconPickerSnapshot {
    profile: ProfileIconDto
    choices: IconChoiceDto[]
  }

  const UUID_V4_RE =
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i
  const PNG_DATA_URL_RE = /^data:image\/png;base64,[A-Za-z0-9+/]+=*$/
  const MAX_PNG_DATA_URL_LEN = 90_000

  let { profileId, disabled, onIcon }: Props = $props()

  let currentIcon = $state<ProfileIconDto | null>(null)
  let failedForId = $state('')
  let open = $state(false)
  let loading = $state(false)
  let saving = $state(false)
  let error = $state('')
  let choices = $state<IconChoiceDto[]>([])
  let activeProfileId = $state('')
  let originalIconId = $state<string | null>(null)
  let selectedIconId = $state<string | null>(null)
  let automaticId = $state('')
  let automaticLabel = $state('')
  let gridEl = $state<HTMLDivElement | undefined>(undefined)

  let tileEls = $state<(HTMLButtonElement | null)[]>([])
  let loadedForId = ''
  let renderSeq = 0
  let pickerSeq = 0
  let saveSeq = 0
  let destroyed = false

  function isRecord(value: unknown): value is Record<string, unknown> {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
  }

  function isUuidV4(value: unknown): value is string {
    return typeof value === 'string' && UUID_V4_RE.test(value)
  }

  function isNonEmptyString(value: unknown): value is string {
    return typeof value === 'string' && value.length > 0
  }

  function safePngDataUrl(url: unknown): string | null {
    return typeof url === 'string' &&
      url.length <= MAX_PNG_DATA_URL_LEN &&
      PNG_DATA_URL_RE.test(url)
      ? url
      : null
  }

  function isProfileIconDto(
    value: unknown,
    expectedProfileId: string
  ): value is ProfileIconDto {
    return (
      isRecord(value) &&
      value.profileId === expectedProfileId &&
      (value.savedIconId === null || typeof value.savedIconId === 'string') &&
      typeof value.unavailableChoice === 'boolean' &&
      isNonEmptyString(value.iconId) &&
      isNonEmptyString(value.label) &&
      safePngDataUrl(value.dataUrl) !== null &&
      isNonEmptyString(value.automaticId) &&
      isNonEmptyString(value.automaticLabel)
    )
  }

  function isIconChoiceDto(value: unknown): value is IconChoiceDto {
    return (
      isRecord(value) &&
      isNonEmptyString(value.id) &&
      isNonEmptyString(value.label) &&
      safePngDataUrl(value.dataUrl) !== null
    )
  }

  function isIconPickerSnapshot(
    value: unknown,
    expectedProfileId: string
  ): value is IconPickerSnapshot {
    if (
      !isRecord(value) ||
      !isProfileIconDto(value.profile, expectedProfileId) ||
      !Array.isArray(value.choices) ||
      value.choices.length === 0
    ) {
      return false
    }
    const seen = new Set<string>()
    for (const item of value.choices) {
      if (!isIconChoiceDto(item) || seen.has(item.id)) return false
      seen.add(item.id)
    }
    return true
  }

  function errorMessage(err: unknown, fallback: string): string {
    return typeof err === 'string' && err.trim().length > 0 ? err : fallback
  }

  let selectedChoice = $derived(
    selectedIconId !== null ? (choices.find((item) => item.id === selectedIconId) ?? null) : null
  )
  let selectedUnavailable = $derived(selectedIconId !== null && selectedChoice === null)
  let automaticChoice = $derived(choices.find((item) => item.id === automaticId) ?? null)
  let preview = $derived(selectedChoice ?? automaticChoice)
  let previewLabel = $derived(preview?.label ?? automaticLabel)
  let previewUrl = $derived(safePngDataUrl(preview?.dataUrl))
  let showAutomaticNote = $derived(selectedIconId === null || selectedUnavailable)
  let automaticNote = $derived(
    selectedUnavailable ? 'Saved icon unavailable' : 'Default'
  )
  let changed = $derived(choices.length > 0 && originalIconId !== selectedIconId)
  let renderFailed = $derived(failedForId !== '' && failedForId === profileId)
  let triggerUrl = $derived(safePngDataUrl(currentIcon?.dataUrl))
  $effect(() => {
    if (currentIcon?.profileId === profileId && triggerUrl) {
      const id = profileId
      const url = triggerUrl
      untrack(() => onIcon(id, url))
    } else if (renderFailed && profileId) {
      const id = profileId
      untrack(() => onIcon(id, ''))
    }
  })
  let triggerLabel = $derived(
    currentIcon
      ? `Change icon (current: ${currentIcon.label})`
      : renderFailed
        ? 'Change icon (preview unavailable)'
        : 'Change icon'
  )
  let tabStopIndex = $derived.by(() => {
    if (choices.length === 0) return -1
    const match = preview ? choices.findIndex((item) => item.id === preview.id) : -1
    return match >= 0 ? match : 0
  })

  function resetDraft() {
    pickerSeq += 1
    saveSeq += 1
    loading = false
    saving = false
    error = ''
    choices = []
    activeProfileId = ''
    originalIconId = null
    selectedIconId = null
    automaticId = ''
    automaticLabel = ''
    tileEls = []
  }

  async function loadCurrentIcon(targetId: string) {
    const ticket = ++renderSeq
    currentIcon = null
    failedForId = ''
    if (!targetId) return
    if (!isUuidV4(targetId)) {
      failedForId = targetId
      return
    }
    try {
      const dto = await invoke<unknown>('read_profile_icon', { profileId: targetId })
      if (ticket !== renderSeq || targetId !== profileId) return
      if (!isProfileIconDto(dto, targetId)) {
        failedForId = targetId
        return
      }
      currentIcon = dto
      failedForId = ''
    } catch {
      if (ticket !== renderSeq || targetId !== profileId) return
      failedForId = targetId
    }
  }

  async function loadPicker(targetId: string) {
    const ticket = ++pickerSeq
    resetDraft()
    pickerSeq = ticket
    if (!isUuidV4(targetId)) {
      error = 'Invalid profile identity. Reload the profile library.'
      return
    }
    loading = true
    error = ''
    activeProfileId = targetId
    try {
      const snapshot = await invoke<unknown>('read_profile_icon_picker', {
        profileId: targetId
      })
      if (ticket !== pickerSeq || targetId !== profileId) return
      if (!isIconPickerSnapshot(snapshot, targetId)) {
        loading = false
        error = 'Could not load instance icons.'
        return
      }
      currentIcon = snapshot.profile
      failedForId = ''
      choices = snapshot.choices
      originalIconId = snapshot.profile.savedIconId
      selectedIconId = snapshot.profile.savedIconId
      automaticId = snapshot.profile.automaticId
      automaticLabel = snapshot.profile.automaticLabel
      loading = false
      await tick()
      if (ticket !== pickerSeq || !open || targetId !== profileId) return
      const focusIndex = choices.findIndex((item) => item.id === snapshot.profile.iconId)
      if (focusIndex >= 0) {
        tileEls[focusIndex]?.focus()
        tileEls[focusIndex]?.scrollIntoView({ block: 'nearest' })
      }
    } catch (err) {
      if (ticket !== pickerSeq || targetId !== profileId) return
      loading = false
      error = errorMessage(err, 'Could not load instance icons.')
    }
  }

  function handleOpenChange(next: boolean) {
    if (!next && saving) {
      open = true
      return
    }
    if (next) {
      if (disabled || !isUuidV4(profileId)) {
        open = false
        return
      }
      open = true
      void loadPicker(profileId)
    } else {
      open = false
      resetDraft()
    }
  }

  function handleEscapeKeydown(event: KeyboardEvent) {
    if (saving) {
      event.preventDefault()
    }
  }

  function handleInteractOutside(event: PointerEvent) {
    if (saving) {
      event.preventDefault()
    }
  }

  function selectIndex(index: number, focusTile = false) {
    const choice = choices[index]
    if (!choice || saving || disabled) return
    selectedIconId = choice.id
    if (focusTile) {
      tileEls[index]?.focus()
      tileEls[index]?.scrollIntoView({ block: 'nearest' })
    }
  }

  function columnCount(): number {
    if (!gridEl) return 1
    const raw = getComputedStyle(gridEl).gridTemplateColumns.trim()
    const count = raw ? raw.split(/\s+/).filter(Boolean).length : 1
    return Math.max(1, Math.min(count, Math.max(1, choices.length)))
  }

  function handleTileKeydown(event: KeyboardEvent, index: number) {
    const total = choices.length
    if (total === 0) return
    const columns = columnCount()
    let next: number | null = null
    switch (event.key) {
      case 'ArrowLeft':
        next = (index + total - 1) % total
        break
      case 'ArrowRight':
        next = (index + 1) % total
        break
      case 'ArrowUp':
        next =
          index < columns
            ? index + Math.floor((total - 1 - index) / columns) * columns
            : index - columns
        break
      case 'ArrowDown':
        next = index + columns < total ? index + columns : index % columns
        break
      case 'Home':
        next = 0
        break
      case 'End':
        next = total - 1
        break
      case ' ':
        next = index
        break
      default:
        return
    }
    event.preventDefault()
    event.stopPropagation()
    selectIndex(next, true)
  }

  function handleDialogKeydown(event: KeyboardEvent) {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
      if (changed && !saving && !loading && !disabled) {
        event.preventDefault()
        void save()
      }
    }
  }

  function useDefault() {
    if (saving || disabled) return
    selectedIconId = null
  }

  async function save() {
    if (!changed || saving || loading || disabled || !isUuidV4(activeProfileId)) return
    const targetId = activeProfileId
    const expectedIconId = originalIconId
    const choice = selectedIconId
    const ticket = ++saveSeq
    saving = true
    error = ''
    try {
      const saved = await invoke<unknown>('save_profile_icon', {
        profileId: targetId,
        expectedIconId,
        choice
      })
      if (!isProfileIconDto(saved, targetId)) {
        if (ticket === saveSeq && targetId === profileId) {
          saving = false
          error = 'Could not confirm the saved instance icon. Reopen the picker to verify.'
        }
        return
      }
      if (!destroyed) {
        onIcon(targetId, saved.dataUrl)
      }
      if (ticket !== saveSeq || targetId !== profileId) return
      currentIcon = saved
      failedForId = ''
      saving = false
      open = false
      resetDraft()
    } catch (err) {
      if (ticket !== saveSeq || targetId !== profileId) return
      saving = false
      error = errorMessage(err, 'Could not save the instance icon.')
    }
  }

  $effect(() => {
    const id = profileId
    if (id !== loadedForId) {
      loadedForId = id
      untrack(() => {
        open = false
        resetDraft()
        void loadCurrentIcon(id)
      })
    }
  })

  $effect(() => {
    const isDisabled = disabled
    if (isDisabled) {
      untrack(() => {
        if (open && !saving) {
          open = false
          resetDraft()
        }
      })
    }
  })

  onDestroy(() => {
    destroyed = true
    renderSeq += 1
    resetDraft()
  })
</script>

<Dialog.Root bind:open onOpenChange={handleOpenChange}>
  <Dialog.Trigger
    type="button"
    class="profile-icon-trigger"
    disabled={disabled || !isUuidV4(profileId)}
    aria-label={triggerLabel}
    title={triggerLabel}
  >
    {#if triggerUrl}
      <img class="profile-icon-img" src={triggerUrl} alt="" draggable="false" />
    {:else}
      <span class="profile-icon-fallback" aria-hidden="true"></span>
    {/if}
  </Dialog.Trigger>

  <Dialog.Portal>
    <Dialog.Overlay class="profile-icon-scrim" />
    <Dialog.Content
      class="profile-icon-dialog"
      onkeydown={handleDialogKeydown}
      onEscapeKeydown={handleEscapeKeydown}
      onInteractOutside={handleInteractOutside}
    >
      <Dialog.Title class="profile-icon-title">Choose instance icon</Dialog.Title>
      <Dialog.Description class="profile-icon-desc">
        Select a built-in icon for this instance.
      </Dialog.Description>

      {#if loading}
        <p class="profile-icon-status" role="status">Loading icons…</p>
      {:else if choices.length > 0}
        <div class="profile-icon-preview">
          <div class="profile-icon-preview-box">
            {#if previewUrl}
              <img class="profile-icon-preview-img" src={previewUrl} alt="" draggable="false" />
            {:else}
              <span class="profile-icon-fallback" aria-hidden="true"></span>
            {/if}
          </div>
          <div class="profile-icon-preview-copy">
            <strong>Preview: {previewLabel}</strong>
            {#if showAutomaticNote}
              <span>{automaticNote}</span>
            {/if}
          </div>
        </div>

        <div
          class="profile-icon-grid"
          role="radiogroup"
          aria-label="Built-in instance icons"
          bind:this={gridEl}
        >
          {#each choices as icon, index (icon.id)}
            {@const checked = selectedIconId === icon.id}
            {@const tileUrl = safePngDataUrl(icon.dataUrl)}
            <button
              type="button"
              role="radio"
              aria-checked={checked}
              tabindex={index === tabStopIndex ? 0 : -1}
              class="profile-icon-tile"
              class:selected={checked}
              disabled={saving || disabled}
              bind:this={tileEls[index]}
              onclick={() => selectIndex(index)}
              onkeydown={(event) => handleTileKeydown(event, index)}
            >
              {#if tileUrl}
                <img class="profile-icon-tile-img" src={tileUrl} alt="" draggable="false" />
              {:else}
                <span class="profile-icon-fallback" aria-hidden="true"></span>
              {/if}
              <span>{icon.label}</span>
            </button>
          {/each}
        </div>
      {/if}

      {#if error}
        <p class="profile-icon-error" role="alert">{error}</p>
      {/if}

      <div class="profile-icon-footer">
        <button
          type="button"
          class="profile-icon-btn"
          disabled={loading || saving || disabled || choices.length === 0}
          onclick={useDefault}
        >
          Use default
        </button>

        <div class="profile-icon-actions">
          <Dialog.Close type="button" class="profile-icon-btn" disabled={saving}>
            Cancel
          </Dialog.Close>
          <button
            type="button"
            class="profile-icon-btn primary"
            disabled={!changed || saving || loading || disabled || choices.length === 0}
            onclick={() => void save()}
          >
            {saving ? 'Saving…' : 'Save icon'}
          </button>
        </div>
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  :global(.profile-icon-trigger) {
    display: inline-grid;
    place-items: center;
    inline-size: 2.5rem;
    block-size: 2.5rem;
    padding: 0.25rem;
    border: 1px solid var(--desktop-control-line, #3a4046);
    border-radius: var(--desktop-radius-control, 7px);
    background: var(--desktop-layer, #1e2226);
    color: var(--foreground, #f3f5f7);
    cursor: pointer;
    flex: none;
  }

  :global(.profile-icon-trigger:hover:enabled) {
    background: var(--desktop-hover, #2a3036);
  }

  :global(.profile-icon-trigger:disabled) {
    opacity: 0.58;
    cursor: default;
  }

  :global(.profile-icon-trigger:focus-visible) {
    outline: 2px solid var(--desktop-focus, #84eaba);
    outline-offset: 2px;
  }

  .profile-icon-img {
    inline-size: 100%;
    block-size: 100%;
    object-fit: contain;
    pointer-events: none;
    user-select: none;
  }

  .profile-icon-fallback {
    display: block;
    inline-size: 1.25rem;
    block-size: 1.25rem;
    border: 1px solid currentColor;
    border-radius: 2px;
    opacity: 0.65;
  }

  :global(.profile-icon-scrim) {
    position: fixed;
    inset: 0;
    z-index: 60;
    background: rgb(10 14 20 / 0.58);
  }

  :global(.profile-icon-dialog) {
    position: fixed;
    inset-block-start: 50%;
    inset-inline-start: 50%;
    z-index: 61;
    transform: translate(-50%, -50%);
    inline-size: min(30rem, calc(100vw - 1.5rem));
    max-block-size: min(30rem, calc(100dvh - 1.5rem));
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
    padding: 1rem 1.15rem;
    overflow: auto;
    border: 1px solid var(--desktop-line, #3a4046);
    border-radius: var(--desktop-radius-surface, 10px);
    background: var(--desktop-surface, #171a1e);
    color: var(--foreground, #f3f5f7);
    box-shadow: 0 18px 48px rgb(0 0 0 / 0.42);
  }

  :global(.profile-icon-title) {
    margin: 0;
    font-size: 1.05rem;
    font-weight: 650;
    line-height: 1.25;
  }

  :global(.profile-icon-desc) {
    margin: 0;
    font-size: 0.85rem;
    color: var(--desktop-muted, #a9b2ba);
  }

  .profile-icon-status {
    margin: 0;
    font-size: 0.875rem;
    color: var(--desktop-muted, #a9b2ba);
  }

  .profile-icon-preview {
    display: flex;
    align-items: center;
    gap: 0.75rem;
  }

  .profile-icon-preview-box {
    display: grid;
    place-items: center;
    inline-size: 46px;
    block-size: 46px;
    border-radius: var(--desktop-radius-control, 7px);
    background: var(--desktop-layer, #1e2226);
    border: 1px solid var(--desktop-line, #3a4046);
    flex: none;
  }

  .profile-icon-preview-img {
    inline-size: 36px;
    block-size: 36px;
    object-fit: contain;
    pointer-events: none;
    user-select: none;
  }

  .profile-icon-preview-copy {
    display: flex;
    flex-direction: column;
    gap: 0.15rem;
    min-inline-size: 0;
    font-size: 0.9rem;
  }

  .profile-icon-preview-copy span {
    font-size: 0.8rem;
    color: var(--desktop-muted, #a9b2ba);
  }

  .profile-icon-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(101px, 1fr));
    gap: 8px;
  }

  .profile-icon-tile {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    min-block-size: 54px;
    padding: 6px 4px;
    border: 1px solid var(--desktop-line, #3a4046);
    border-radius: var(--desktop-radius-control, 7px);
    background: var(--desktop-layer, #1e2226);
    color: var(--foreground, #f3f5f7);
    font: inherit;
    font-size: 0.78rem;
    line-height: 1.2;
    text-align: center;
    cursor: pointer;
  }

  .profile-icon-tile:hover:enabled,
  .profile-icon-tile.selected {
    background: var(--desktop-selected, #26313a);
  }

  .profile-icon-tile.selected {
    border: 2px solid var(--desktop-focus, #84eaba);
    padding: 5px 3px;
  }

  .profile-icon-tile:focus-visible {
    outline: 2px solid var(--desktop-focus, #84eaba);
    outline-offset: 2px;
  }

  .profile-icon-tile:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .profile-icon-tile-img {
    inline-size: 24px;
    block-size: 24px;
    object-fit: contain;
    pointer-events: none;
    user-select: none;
  }

  .profile-icon-error {
    margin: 0;
    padding: 0.45rem 0.65rem;
    border-inline-start: 3px solid var(--foreground, #f3f5f7);
    background: var(--desktop-layer, #1e2226);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }

  .profile-icon-footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    padding-block-start: 0.25rem;
  }

  .profile-icon-actions {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }

  :global(.profile-icon-btn) {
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

  :global(.profile-icon-btn:hover:enabled) {
    background: var(--desktop-hover, #2a3036);
  }

  :global(.profile-icon-btn.primary) {
    border-color: var(--desktop-action, #99efbf);
    background: var(--desktop-action, #99efbf);
    color: var(--desktop-action-ink, #102919);
    font-weight: 600;
  }

  :global(.profile-icon-btn.primary:hover:enabled) {
    background: var(--desktop-action-hover, #b7ffd6);
  }

  :global(.profile-icon-btn:disabled) {
    opacity: 0.55;
    cursor: default;
  }

  :global(.profile-icon-btn:focus-visible) {
    outline: 2px solid var(--desktop-focus, #84eaba);
    outline-offset: 2px;
  }

  @media (forced-colors: active) {
    :global(.profile-icon-dialog),
    :global(.profile-icon-trigger),
    :global(.profile-icon-btn),
    .profile-icon-tile {
      border-color: ButtonText;
    }

    .profile-icon-tile.selected {
      border-color: Highlight;
    }

    :global(.profile-icon-trigger:focus-visible),
    :global(.profile-icon-btn:focus-visible),
    .profile-icon-tile:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
