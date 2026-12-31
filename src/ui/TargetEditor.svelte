<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { onDestroy, tick, untrack } from 'svelte'
  import { Dialog } from './controls'
  import type {
    InstanceTargetsDto,
    LocalWorldDto,
    MissingWorldLabelDto,
    SavedDestinationDto,
    TargetKeyDto
  } from './destinations'

  type TargetEditorAction =
    | { kind: 'select'; key: TargetKeyDto | null }
    | { kind: 'saveDestination'; id: string | null; name: string; address: string }
    | { kind: 'removeDestination'; id: string }
    | { kind: 'labelWorld'; directory: string; label: string | null }
    | { kind: 'forgetMissingLabel'; directory: string }

  interface TargetMutationResultDto {
    targets: InstanceTargetsDto
    message: string
  }

  interface DestinationAddressDto {
    address: string
  }

  interface ServerPreviewEntryDto {
    name: string
    address: string
  }

  interface ServerImportSummaryDto {
    imported: number
    skipped: number
    listed: number
    message: string
  }

  interface ServerImportPreviewDto {
    importId: string
    profileId: string
    expectedRevision: string | null
    sha256: string
    imported: number
    skipped: number
    listed: number
    summaryMessage: string
    previewEntries: ServerPreviewEntryDto[]
    omittedPreviewCount: number
  }

  interface ServerImportCommitDto {
    targets: InstanceTargetsDto
    summary: ServerImportSummaryDto
  }

  type Draft =
    | {
        kind: 'destination'
        id: string | null
        revision: string | null
        name: string
        address: string
        opener: string
      }
    | {
        kind: 'worldLabel'
        directory: string
        revision: string | null
        label: string
        opener: string
      }

  const UUID_V4_RE =
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i

  const COMMANDS = {
    read: 'read_target_editor',
    change: 'change_instance_target',
    copy: 'copy_destination_address',
    previewImport: 'preview_servers_dat_import',
    confirmImport: 'confirm_servers_dat_import',
    cancelImport: 'cancel_servers_dat_import'
  } as const

  let {
    profileId,
    disabled,
    onChanged
  }: {
    profileId: string
    disabled: boolean
    onChanged: () => void
  } = $props()

  let open = $state(false)
  let loading = $state(false)
  let saving = $state(false)
  let pickerOpen = $state(false)
  let importing = $state(false)
  let targets = $state<InstanceTargetsDto | null>(null)
  let draft = $state<Draft | null>(null)
  let importPreview = $state<ServerImportPreviewDto | null>(null)
  let searchQuery = $state('')
  let statusMessage = $state('')
  let errorMessage = $state('')
  let dialogEl = $state<HTMLDivElement | null>(null)
  let draftInputEl = $state<HTMLInputElement | null>(null)
  let requestSeq = 0
  let activeSaveTicket = 0
  let activePickerTicket = 0
  let activeImportTicket = 0
  let observedProfileId = ''

  let busy = $derived(saving || pickerOpen || importing)
  let controlsLocked = $derived(disabled || busy)
  let searchNeedle = $derived(searchQuery.trim().toLowerCase())
  let filterActive = $derived(searchNeedle.length > 0)

  let duplicateCounts = $derived.by(() => {
    const counts = new Map<string, number>()
    if (!targets) return counts
    for (const server of targets.destinations) {
      const key = `${server.name}\0${server.address}`
      counts.set(key, (counts.get(key) ?? 0) + 1)
    }
    return counts
  })

  let filteredDestinations = $derived.by(() => {
    if (!targets) return []
    const rows: Array<{ index: number; server: SavedDestinationDto; duplicate: boolean }> = []
    for (let index = 0; index < targets.destinations.length; index += 1) {
      const server = targets.destinations[index]
      if (destinationMatches(server.name, server.address, searchNeedle)) {
        const key = `${server.name}\0${server.address}`
        rows.push({
          index,
          server,
          duplicate: (duplicateCounts.get(key) ?? 0) > 1
        })
      }
    }
    return rows
  })

  $effect(() => {
    const nextProfileId = profileId
    untrack(() => {
      if (observedProfileId === nextProfileId) return
      observedProfileId = nextProfileId
      requestSeq += 1
      const pendingImport = importPreview
      importPreview = null
      if (pendingImport) {
        void cancelRemotePreview(pendingImport.importId)
      }
      targets = null
      draft = null
      searchQuery = ''
      statusMessage = ''
      errorMessage = ''
      loading = false
      if (open && isUuidV4(nextProfileId)) {
        void loadTargets(nextProfileId)
      }
    })
  })

  onDestroy(() => {
    requestSeq += 1
    if (importPreview) {
      void cancelRemotePreview(importPreview.importId)
    }
  })

  function isRecord(value: unknown): value is Record<string, unknown> {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
  }

  function isUuidV4(value: unknown): value is string {
    return typeof value === 'string' && UUID_V4_RE.test(value)
  }

  function isNullableString(value: unknown): value is string | null {
    return value === null || typeof value === 'string'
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

  function isLocalWorldDto(value: unknown, expectedProfileId: string): value is LocalWorldDto {
    return (
      isRecord(value) &&
      typeof value.directory === 'string' &&
      value.directory.length > 0 &&
      typeof value.name === 'string' &&
      isTargetKeyDto(value.key) &&
      value.key.kind === 'world' &&
      value.key.id === value.directory &&
      typeof value.worldKey === 'string' &&
      value.worldKey === `${expectedProfileId}:${value.directory}`
    )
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

  function isMissingWorldLabelDto(value: unknown): value is MissingWorldLabelDto {
    return (
      isRecord(value) &&
      typeof value.directory === 'string' &&
      value.directory.length > 0 &&
      typeof value.label === 'string' &&
      value.label.trim().length > 0
    )
  }

  function isInstanceTargetsDto(
    value: unknown,
    expectedProfileId: string
  ): value is InstanceTargetsDto {
    return (
      isRecord(value) &&
      value.profileId === expectedProfileId &&
      (value.revision === null || isUuidV4(value.revision)) &&
      Array.isArray(value.worlds) &&
      value.worlds.every((world) => isLocalWorldDto(world, expectedProfileId)) &&
      Array.isArray(value.destinations) &&
      value.destinations.every(isSavedDestinationDto) &&
      (value.selected === null || isTargetKeyDto(value.selected)) &&
      isNullableString(value.worldIssue) &&
      Array.isArray(value.missingLabels) &&
      value.missingLabels.every(isMissingWorldLabelDto)
    )
  }

  function isTargetMutationResultDto(
    value: unknown,
    expectedProfileId: string
  ): value is TargetMutationResultDto {
    return (
      isRecord(value) &&
      typeof value.message === 'string' &&
      isInstanceTargetsDto(value.targets, expectedProfileId)
    )
  }

  function isDestinationAddressDto(value: unknown): value is DestinationAddressDto {
    return (
      isRecord(value) &&
      typeof value.address === 'string' &&
      value.address.length > 0 &&
      value.address.length <= 260
    )
  }

  function isServerPreviewEntryDto(value: unknown): value is ServerPreviewEntryDto {
    return (
      isRecord(value) &&
      typeof value.name === 'string' &&
      typeof value.address === 'string'
    )
  }

  function isServerImportSummaryDto(value: unknown): value is ServerImportSummaryDto {
    return (
      isRecord(value) &&
      typeof value.imported === 'number' &&
      Number.isSafeInteger(value.imported) &&
      value.imported >= 0 &&
      typeof value.skipped === 'number' &&
      Number.isSafeInteger(value.skipped) &&
      value.skipped >= 0 &&
      typeof value.listed === 'number' &&
      Number.isSafeInteger(value.listed) &&
      value.listed >= 0 &&
      typeof value.message === 'string'
    )
  }

  function isServerImportPreviewDto(
    value: unknown,
    expectedProfileId: string
  ): value is ServerImportPreviewDto {
    return (
      isRecord(value) &&
      isUuidV4(value.importId) &&
      value.profileId === expectedProfileId &&
      (value.expectedRevision === null || isUuidV4(value.expectedRevision)) &&
      typeof value.sha256 === 'string' &&
      /^[0-9a-f]{64}$/i.test(value.sha256) &&
      typeof value.imported === 'number' &&
      Number.isSafeInteger(value.imported) &&
      value.imported >= 0 &&
      typeof value.skipped === 'number' &&
      Number.isSafeInteger(value.skipped) &&
      value.skipped >= 0 &&
      typeof value.listed === 'number' &&
      Number.isSafeInteger(value.listed) &&
      value.listed >= 0 &&
      typeof value.summaryMessage === 'string' &&
      Array.isArray(value.previewEntries) &&
      value.previewEntries.every(isServerPreviewEntryDto) &&
      typeof value.omittedPreviewCount === 'number' &&
      Number.isSafeInteger(value.omittedPreviewCount) &&
      value.omittedPreviewCount >= 0
    )
  }

  function isServerImportCommitDto(
    value: unknown,
    expectedProfileId: string
  ): value is ServerImportCommitDto {
    return (
      isRecord(value) &&
      isInstanceTargetsDto(value.targets, expectedProfileId) &&
      isServerImportSummaryDto(value.summary)
    )
  }

  function destinationMatches(name: string, address: string, needle: string): boolean {
    if (!needle) return true
    return name.toLowerCase().includes(needle) || address.toLowerCase().includes(needle)
  }

  function errorText(reason: unknown): string {
    return typeof reason === 'string' && reason.trim().length > 0
      ? reason
      : 'Carbon Desktop could not update launch targets. Refresh and try again.'
  }

  function isSelected(key: TargetKeyDto | null): boolean {
    if (!targets) return false
    if (key === null) return targets.selected === null
    return targets.selected?.kind === key.kind && targets.selected.id === key.id
  }

  function destinationDetail(index: number, address: string, duplicate: boolean): string {
    return duplicate ? `Entry ${index + 1} · Address: ${address}` : `Address: ${address}`
  }

  async function cancelRemotePreview(importId: string) {
    if (!isUuidV4(importId)) return
    try {
      await invoke(COMMANDS.cancelImport, { importId })
    } catch {
      // Staged previews are single-use and revision-guarded on the host.
    }
  }

  async function restoreOpenerFocus(openerId: string) {
    await tick()
    if (!dialogEl) return
    const controls = dialogEl.querySelectorAll<HTMLElement>('[data-opener]')
    for (const control of controls) {
      if (control.dataset.opener === openerId && !control.matches(':disabled')) {
        control.focus()
        return
      }
    }
  }

  async function loadTargets(targetProfileId = profileId) {
    if (!isUuidV4(targetProfileId)) {
      errorMessage = 'Invalid profile identity. Reload the profile library.'
      targets = null
      loading = false
      return
    }
    const ticket = ++requestSeq
    loading = true
    statusMessage = ''
    errorMessage = ''
    try {
      const result = await invoke<unknown>(COMMANDS.read, { profileId: targetProfileId })
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      if (!isInstanceTargetsDto(result, targetProfileId)) {
        errorMessage = 'Could not read saved launch targets. Refresh and try again.'
        return
      }
      targets = result
    } catch (reason) {
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      errorMessage = errorText(reason)
    } finally {
      if (ticket === requestSeq && targetProfileId === profileId) {
        loading = false
      }
    }
  }

  async function handleOpenChange(nextOpen: boolean) {
    if (!nextOpen && busy) {
      open = true
      return
    }
    open = nextOpen
    if (nextOpen) {
      draft = null
      searchQuery = ''
      statusMessage = ''
      errorMessage = ''
      await loadTargets(profileId)
    } else {
      requestSeq += 1
      const pendingImport = importPreview
      importPreview = null
      draft = null
      if (pendingImport) {
        await cancelRemotePreview(pendingImport.importId)
      }
    }
  }

  function handleEscapeKeydown(event: KeyboardEvent) {
    if (busy) {
      event.preventDefault()
      return
    }
    if (importPreview) {
      event.preventDefault()
      void cancelImportPreview()
      return
    }
    if (draft) {
      event.preventDefault()
      void cancelEdit()
    }
  }

  function handleInteractOutside(event: PointerEvent) {
    if (busy) {
      event.preventDefault()
    }
  }

  async function openDestinationEditor(id: string | null) {
    if (controlsLocked || draft || importPreview || !targets) return
    let name = ''
    let address = ''
    if (id !== null) {
      const existing = targets.destinations.find((item) => item.id === id)
      if (!existing) return
      name = existing.name
      address = existing.address
    }
    draft = {
      kind: 'destination',
      id,
      revision: targets.revision,
      name,
      address,
      opener: id === null ? 'add-destination' : `edit-${id}`
    }
    statusMessage = ''
    errorMessage = ''
    await tick()
    draftInputEl?.focus()
  }

  async function openWorldLabelEditor(world: LocalWorldDto) {
    if (controlsLocked || draft || importPreview || !targets || targets.worldIssue) return
    draft = {
      kind: 'worldLabel',
      directory: world.directory,
      revision: targets.revision,
      label: world.name === world.directory ? '' : world.name,
      opener: `label:${world.directory}`
    }
    statusMessage = ''
    errorMessage = ''
    await tick()
    draftInputEl?.focus()
  }

  async function cancelEdit() {
    if (!draft || saving) return
    const opener = draft.opener
    draft = null
    errorMessage = ''
    await loadTargets(profileId)
    await restoreOpenerFocus(opener)
  }

  async function applyAction(
    revision: string | null,
    action: TargetEditorAction,
    isDraftSave: boolean
  ) {
    if (controlsLocked || !isUuidV4(profileId)) return
    if (draft && !isDraftSave) return
    const targetProfileId = profileId
    const ticket = ++requestSeq
    activeSaveTicket = ticket
    saving = true
    errorMessage = ''
    statusMessage = ''
    try {
      const result = await invoke<unknown>(COMMANDS.change, {
        profileId: targetProfileId,
        expectedRevision: revision,
        action
      })
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      if (!isTargetMutationResultDto(result, targetProfileId)) {
        errorMessage = 'Could not confirm the updated launch targets. Refresh and try again.'
        return
      }
      targets = result.targets
      statusMessage = result.message
      onChanged()
      if (isDraftSave && draft) {
        const opener = draft.opener
        draft = null
        await restoreOpenerFocus(opener)
      }
    } catch (reason) {
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      const message = errorText(reason)
      if (isDraftSave) {
        // Retain the draft inputs and base revision so a later save never
        // silently rebases onto a newer revision.
        errorMessage = `${message} Your draft is still here. Cancel edit to review the saved targets.`
      } else {
        errorMessage = message
        try {
          const refreshed = await invoke<unknown>(COMMANDS.read, { profileId: targetProfileId })
          if (
            ticket === requestSeq &&
            targetProfileId === profileId &&
            isInstanceTargetsDto(refreshed, targetProfileId)
          ) {
            targets = refreshed
          }
        } catch {
          // Keep the original mutation error visible.
        }
      }
    } finally {
      if (ticket === activeSaveTicket) {
        saving = false
      }
    }
  }

  async function submitDraft(event: SubmitEvent) {
    event.preventDefault()
    if (!draft || controlsLocked) return
    if (draft.kind === 'destination') {
      await applyAction(
        draft.revision,
        {
          kind: 'saveDestination',
          id: draft.id,
          name: draft.name,
          address: draft.address
        },
        true
      )
    } else {
      const trimmed = draft.label.trim()
      await applyAction(
        draft.revision,
        {
          kind: 'labelWorld',
          directory: draft.directory,
          label: trimmed.length > 0 ? draft.label : null
        },
        true
      )
    }
  }

  async function copyDestination(server: SavedDestinationDto) {
    if (controlsLocked || draft || importPreview || !isUuidV4(profileId)) return
    const targetProfileId = profileId
    const ticket = ++requestSeq
    activeSaveTicket = ticket
    saving = true
    errorMessage = ''
    statusMessage = ''
    try {
      const verified = await invoke<unknown>(COMMANDS.copy, {
        profileId: targetProfileId,
        destinationId: server.id,
        expectedAddress: server.address
      })
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      if (!isDestinationAddressDto(verified)) {
        errorMessage = 'This destination changed. Review the current address before copying.'
        return
      }
      if (!navigator.clipboard?.writeText) {
        errorMessage = 'Clipboard access is unavailable in this window.'
        return
      }
      await navigator.clipboard.writeText(verified.address)
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      statusMessage = 'Server address copy requested.'
    } catch (reason) {
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      errorMessage = errorText(reason)
      try {
        const refreshed = await invoke<unknown>(COMMANDS.read, { profileId: targetProfileId })
        if (
          ticket === requestSeq &&
          targetProfileId === profileId &&
          isInstanceTargetsDto(refreshed, targetProfileId)
        ) {
          targets = refreshed
        }
      } catch {
        // Keep the original copy verification error visible.
      }
    } finally {
      if (ticket === activeSaveTicket) {
        saving = false
      }
    }
  }

  async function startImportPreview() {
    if (controlsLocked || draft || importPreview || !targets || !isUuidV4(profileId)) return
    const targetProfileId = profileId
    const ticket = ++requestSeq
    activePickerTicket = ticket
    pickerOpen = true
    errorMessage = ''
    statusMessage = ''
    try {
      const result = await invoke<unknown>(COMMANDS.previewImport, {
        profileId: targetProfileId
      })
      if (result === null) return
      if (!isServerImportPreviewDto(result, targetProfileId)) {
        if (ticket === requestSeq && targetProfileId === profileId) {
          errorMessage = 'Could not read the import preview. Try selecting the file again.'
        }
        return
      }
      if (ticket !== requestSeq || targetProfileId !== profileId || !open) {
        await cancelRemotePreview(result.importId)
        return
      }
      importPreview = result
    } catch (reason) {
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      errorMessage = errorText(reason)
    } finally {
      if (ticket === activePickerTicket) {
        pickerOpen = false
      }
    }
  }

  async function confirmImport() {
    if (controlsLocked || !importPreview || importPreview.imported === 0 || !isUuidV4(profileId)) {
      return
    }
    const targetProfileId = profileId
    const currentPreview = importPreview
    const ticket = ++requestSeq
    activeImportTicket = ticket
    importing = true
    errorMessage = ''
    statusMessage = ''
    try {
      const result = await invoke<unknown>(COMMANDS.confirmImport, {
        profileId: targetProfileId,
        importId: currentPreview.importId,
        expectedRevision: currentPreview.expectedRevision
      })
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      if (!isServerImportCommitDto(result, targetProfileId)) {
        errorMessage = 'Could not confirm the server import. Refresh and check your saved destinations.'
        return
      }
      importPreview = null
      targets = result.targets
      statusMessage = result.summary.message
      if (result.summary.imported > 0) {
        onChanged()
      }
    } catch (reason) {
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      importPreview = null
      errorMessage = errorText(reason)
      try {
        const refreshed = await invoke<unknown>(COMMANDS.read, { profileId: targetProfileId })
        if (
          ticket === requestSeq &&
          targetProfileId === profileId &&
          isInstanceTargetsDto(refreshed, targetProfileId)
        ) {
          targets = refreshed
        }
      } catch {
        // Keep the original import error visible.
      }
    } finally {
      if (ticket === activeImportTicket) {
        importing = false
      }
    }
  }

  async function cancelImportPreview() {
    if (!importPreview || importing) return
    const pending = importPreview
    importPreview = null
    errorMessage = ''
    await cancelRemotePreview(pending.importId)
    await restoreOpenerFocus('import-servers')
  }
</script>

<Dialog.Root bind:open onOpenChange={(next) => void handleOpenChange(next)}>
  <Dialog.Trigger class="quiet-button" disabled={disabled || !isUuidV4(profileId)}>
    Targets…
  </Dialog.Trigger>
  <Dialog.Portal>
    <Dialog.Overlay class="target-editor-scrim" />
    <Dialog.Content
      class="target-editor-dialog"
      onEscapeKeydown={handleEscapeKeydown}
      onInteractOutside={handleInteractOutside}
    >
      <div class="target-editor-shell" bind:this={dialogEl}>
        <header class="target-editor-head">
          <Dialog.Title>Launch targets</Dialog.Title>
          <Dialog.Description>
            Save a world or server for this instance. Starting Minecraft with a chosen target is unavailable in this build.
          </Dialog.Description>
        </header>

        <div class="target-editor-body">
          {#if statusMessage}
            <p class="target-status" role="status">{statusMessage}</p>
          {/if}

          {#if loading && !targets}
            <p class="target-muted" role="status">Reading local saves and saved destinations…</p>
          {:else if importPreview}
            <section class="target-section" aria-label="Import saved servers preview">
              <h3>Import saved servers</h3>
              <p class="target-summary">{importPreview.summaryMessage}</p>
              <dl class="target-meta">
                <div>
                  <dt>Listed in file</dt>
                  <dd>{importPreview.listed}</dd>
                </div>
                <div>
                  <dt>Already saved (skipped)</dt>
                  <dd>{importPreview.skipped}</dd>
                </div>
                <div>
                  <dt>Ready to import</dt>
                  <dd>{importPreview.imported}</dd>
                </div>
                <div>
                  <dt>SHA-256</dt>
                  <dd class="target-mono">{importPreview.sha256}</dd>
                </div>
              </dl>

              {#if importPreview.previewEntries.length > 0}
                <ul class="target-preview-list" aria-label="Servers to import">
                  {#each importPreview.previewEntries as entry, index (`${index}:${entry.address}`)}
                    <li>
                      <strong>{entry.name}</strong>
                      <span>{entry.address}</span>
                    </li>
                  {/each}
                </ul>
                {#if importPreview.omittedPreviewCount > 0}
                  <p class="target-muted">
                    Showing first {importPreview.previewEntries.length} of {importPreview.imported} servers to import ({importPreview.omittedPreviewCount} more included on confirm).
                  </p>
                {/if}
              {/if}
            </section>
          {:else if draft}
            <form
              id="target-editor-draft-form"
              class="target-form"
              onsubmit={(event) => void submitDraft(event)}
            >
              {#if draft.kind === 'destination'}
                <label class="target-field">
                  <span>Destination name</span>
                  <input
                    bind:this={draftInputEl}
                    type="text"
                    bind:value={draft.name}
                    disabled={controlsLocked}
                    maxlength="80"
                    required
                  />
                </label>
                <label class="target-field">
                  <span>Server address</span>
                  <input
                    type="text"
                    bind:value={draft.address}
                    disabled={controlsLocked}
                    maxlength="260"
                    placeholder="play.example.org:25565"
                    required
                  />
                </label>
                <p class="target-muted">Use a hostname or IP address, with an optional port.</p>
              {:else}
                <p class="target-folder">Folder: {draft.directory}</p>
                <label class="target-field">
                  <span>World label</span>
                  <input
                    bind:this={draftInputEl}
                    type="text"
                    bind:value={draft.label}
                    disabled={controlsLocked}
                    maxlength="80"
                  />
                </label>
                <p class="target-muted">
                  Leave the label blank to show the folder name. This only changes the launcher label.
                </p>
              {/if}
            </form>
          {:else if targets}
            {@const currentRevision = targets.revision}
            <div role="radiogroup" aria-label="Preferred launch target">
              <button
                type="button"
                class="target-option"
                class:selected={isSelected(null)}
                role="radio"
                aria-checked={isSelected(null)}
                disabled={controlsLocked}
                onclick={() => void applyAction(currentRevision, { kind: 'select', key: null }, false)}
              >
                <span class="target-radio-mark" aria-hidden="true">{isSelected(null) ? '●' : '○'}</span>
                <span class="target-option-copy">
                  <strong>No specific target</strong>
                </span>
              </button>

              <section class="target-section">
                <h3>Local saves</h3>
                {#if targets.worldIssue}
                  <p class="target-warning" role="status">{targets.worldIssue}</p>
                {/if}
                {#if targets.worlds.length > 0}
                  <ul class="target-list">
                    {#each targets.worlds as world (world.worldKey)}
                      {@const selected = isSelected(world.key)}
                      <li class="target-world-row">
                        <button
                          type="button"
                          class="target-option"
                          class:selected
                          role="radio"
                          aria-checked={selected}
                          disabled={controlsLocked || !!targets.worldIssue}
                          onclick={() => void applyAction(currentRevision, { kind: 'select', key: world.key }, false)}
                        >
                          <span class="target-radio-mark" aria-hidden="true">{selected ? '●' : '○'}</span>
                          <span class="target-option-copy">
                            <strong>{world.name}</strong>
                            {#if world.name !== world.directory}
                              <small>Folder: {world.directory}</small>
                            {/if}
                          </span>
                        </button>
                        <button
                          type="button"
                          class="target-btn"
                          data-opener={`label:${world.directory}`}
                          aria-label={`Label save ${world.name}`}
                          disabled={controlsLocked || !!targets.worldIssue}
                          onclick={() => void openWorldLabelEditor(world)}
                        >
                          Label…
                        </button>
                      </li>
                    {/each}
                  </ul>
                {:else if !targets.worldIssue}
                  <p class="target-muted">No local saves found.</p>
                {/if}

                {#if targets.missingLabels.length > 0}
                  <h4>Labels for missing saves</h4>
                  <ul class="target-list">
                    {#each targets.missingLabels as missing (missing.directory)}
                      <li class="target-missing-row">
                        <div class="target-option-copy">
                          <strong>{missing.label}</strong>
                          <small>Folder: {missing.directory}</small>
                        </div>
                        <button
                          type="button"
                          class="target-btn"
                          aria-label={`Forget label ${missing.label} (${missing.directory})`}
                          disabled={controlsLocked || !!targets.worldIssue}
                          onclick={() =>
                            void applyAction(
                              currentRevision,
                              { kind: 'forgetMissingLabel', directory: missing.directory },
                              false
                            )}
                        >
                          Forget label
                        </button>
                      </li>
                    {/each}
                  </ul>
                {/if}
              </section>

              <section class="target-section">
                <label class="target-search-label">
                  <span class="sr-only">Search destinations</span>
                  <input
                    type="search"
                    class="target-search"
                    placeholder="Search destinations"
                    bind:value={searchQuery}
                    disabled={busy}
                  />
                </label>

                <h3>Saved destinations</h3>

                {#if filterActive && targets.destinations.length > 0}
                  {#if filteredDestinations.length === 0}
                    <p class="target-muted" role="status">
                      No saved destinations match '{searchQuery.trim()}'.
                    </p>
                  {/if}
                  <p class="target-muted" role="status">
                    Showing {filteredDestinations.length} of {targets.destinations.length}.
                  </p>
                {/if}

                {#if targets.destinations.length === 0}
                  <p class="target-muted">No saved destinations.</p>
                {:else}
                  <ul class="target-list">
                    {#each filteredDestinations as item (item.server.id)}
                      {@const key: TargetKeyDto = { kind: 'server', id: item.server.id }}
                      {@const selected = isSelected(key)}
                      {@const detail = destinationDetail(item.index, item.server.address, item.duplicate)}
                      <li class="target-server-row">
                        <button
                          type="button"
                          class="target-option"
                          class:selected
                          role="radio"
                          aria-checked={selected}
                          disabled={controlsLocked}
                          onclick={() => void applyAction(currentRevision, { kind: 'select', key }, false)}
                        >
                          <span class="target-radio-mark" aria-hidden="true">{selected ? '●' : '○'}</span>
                          <span class="target-option-copy">
                            <strong>{item.server.name}</strong>
                            <small>{detail}</small>
                          </span>
                        </button>
                        <div class="target-row-actions">
                          <button
                            type="button"
                            class="target-btn"
                            data-opener={`edit-${item.server.id}`}
                            aria-label={`Edit ${item.server.name}, ${detail}`}
                            disabled={controlsLocked}
                            onclick={() => void openDestinationEditor(item.server.id)}
                          >
                            Edit
                          </button>
                          <button
                            type="button"
                            class="target-btn"
                            aria-label={`Copy address for ${item.server.name}, ${detail}`}
                            disabled={controlsLocked}
                            onclick={() => void copyDestination(item.server)}
                          >
                            Copy address
                          </button>
                          <button
                            type="button"
                            class="target-btn"
                            aria-label={`Remove ${item.server.name}, ${detail}`}
                            disabled={controlsLocked}
                            onclick={() =>
                              void applyAction(
                                currentRevision,
                                { kind: 'removeDestination', id: item.server.id },
                                false
                              )}
                          >
                            Remove
                          </button>
                        </div>
                      </li>
                    {/each}
                  </ul>
                {/if}
              </section>
            </div>
          {/if}
        </div>

        {#if errorMessage}
          <div class="target-error" role="alert">{errorMessage}</div>
        {/if}

        <footer class="target-editor-footer">
          {#if importPreview}
            <button
              type="button"
              class="target-btn"
              disabled={importing}
              onclick={() => void cancelImportPreview()}
            >
              {importPreview.imported === 0 ? 'Close' : 'Cancel'}
            </button>
            {#if importPreview.imported > 0}
              <button
                type="button"
                class="target-btn primary"
                disabled={controlsLocked}
                onclick={() => void confirmImport()}
              >
                {importing ? 'Importing…' : `Import ${importPreview.imported} ${importPreview.imported === 1 ? 'server' : 'servers'}`}
              </button>
            {/if}
          {:else if draft}
            <button
              type="button"
              class="target-btn"
              disabled={saving}
              onclick={() => void cancelEdit()}
            >
              Cancel
            </button>
            <button
              type="submit"
              form="target-editor-draft-form"
              class="target-btn primary"
              disabled={controlsLocked}
            >
              {draft.kind === 'destination' ? 'Save destination' : 'Save label'}
            </button>
          {:else}
            <Dialog.Close class="target-btn" disabled={busy}>Close</Dialog.Close>
            <button
              type="button"
              class="target-btn"
              disabled={loading || busy}
              onclick={() => void loadTargets(profileId)}
            >
              Refresh
            </button>
            <button
              type="button"
              class="target-btn"
              data-opener="import-servers"
              disabled={controlsLocked || !targets}
              onclick={() => void startImportPreview()}
            >
              {pickerOpen ? 'Choosing file…' : 'Import servers…'}
            </button>
            <button
              type="button"
              class="target-btn primary"
              data-opener="add-destination"
              disabled={controlsLocked || !targets}
              onclick={() => void openDestinationEditor(null)}
            >
              Add destination
            </button>
          {/if}
        </footer>
      </div>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  :global(.target-editor-scrim) {
    position: fixed;
    inset: 0;
    background: #0009;
    z-index: 500;
  }

  :global(.target-editor-dialog) {
    position: fixed;
    inset: 50% auto auto 50%;
    translate: -50% -50%;
    z-index: 501;
    width: min(520px, 94vw);
    max-height: 85vh;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--desktop-control-line, #777777);
    border-radius: var(--desktop-radius-surface, 0.45rem);
    background: var(--desktop-surface, #ffffff);
    color: var(--foreground, #171717);
    overflow: hidden;
    font: 0.875rem/1.45 var(--desktop-ui-font, system-ui, sans-serif);
  }

  .target-editor-shell {
    display: flex;
    flex-direction: column;
    min-height: 0;
    max-height: 85vh;
  }

  .target-editor-head {
    padding: 1rem 1.25rem 0.75rem;
    border-bottom: 1px solid var(--desktop-line, #d2d2d2);
    background: var(--desktop-layer, #f8f8f8);
  }

  .target-editor-head :global(h2) {
    margin: 0;
    font-size: 1rem;
    font-weight: 600;
  }

  .target-editor-head :global(p) {
    margin: 0.3rem 0 0;
    font-size: 0.82rem;
    color: var(--desktop-muted, #525252);
  }

  .target-editor-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 1rem 1.25rem;
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }

  .target-section {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    margin-top: 0.5rem;
  }

  .target-section h3,
  .target-section h4 {
    margin: 0.25rem 0 0;
    font-size: 0.875rem;
    font-weight: 600;
  }

  .target-status,
  .target-muted,
  .target-folder,
  .target-summary {
    margin: 0;
    font-size: 0.82rem;
    color: var(--desktop-muted, #525252);
    overflow-wrap: anywhere;
  }

  .target-summary {
    color: var(--foreground, #171717);
    font-weight: 500;
  }

  .target-warning {
    margin: 0;
    padding: 0.5rem 0.65rem;
    border-inline-start: 3px solid var(--desktop-control-line, #777777);
    background: var(--desktop-layer, #f8f8f8);
    font-size: 0.82rem;
  }

  .target-error {
    flex: none;
    max-height: 30vh;
    overflow-y: auto;
    margin: 0 1.25rem 0.75rem;
    padding: 0.55rem 0.75rem;
    border-inline-start: 3px solid var(--foreground, #171717);
    background: var(--desktop-layer, #f8f8f8);
    font-size: 0.82rem;
    overflow-wrap: anywhere;
  }

  .target-list,
  .target-preview-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 0.45rem;
  }

  .target-world-row {
    display: flex;
    align-items: center;
    gap: 0.45rem;
    min-width: 0;
  }

  .target-world-row .target-option {
    flex: 1 1 auto;
  }

  .target-missing-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 0.45rem;
    padding: 0.4rem 0;
    border-bottom: 1px solid var(--desktop-line, #d2d2d2);
  }

  .target-server-row {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
    padding-bottom: 0.55rem;
    border-bottom: 1px solid var(--desktop-line, #d2d2d2);
    min-width: 0;
  }

  .target-row-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.35rem;
  }

  .target-option {
    width: 100%;
    min-width: 0;
    min-height: 2rem;
    display: flex;
    align-items: flex-start;
    gap: 0.45rem;
    padding: 0.4rem 0.65rem;
    text-align: start;
    font: inherit;
    color: var(--foreground, #171717);
    background: var(--desktop-surface, #ffffff);
    border: 1px solid var(--desktop-control-line, #777777);
    border-radius: var(--desktop-radius-control, 0.25rem);
    cursor: pointer;
  }

  .target-option:hover:enabled {
    background: var(--desktop-hover, #e6e6e6);
  }

  .target-option.selected {
    background: var(--desktop-selected, #dedede);
    border-color: var(--desktop-focus, #171717);
  }

  .target-option:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .target-radio-mark {
    flex: none;
    line-height: 1.3;
  }

  .target-option-copy {
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow-wrap: anywhere;
  }

  .target-option-copy strong {
    font-weight: 600;
  }

  .target-option-copy small {
    font-size: 0.78rem;
    color: var(--desktop-muted, #525252);
  }

  .target-form {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }

  .target-field {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    font-size: 0.85rem;
  }

  .target-field input,
  .target-search {
    width: 100%;
    min-height: 2rem;
    padding: 0.35rem 0.6rem;
    font: inherit;
    color: var(--foreground, #171717);
    background: var(--desktop-surface, #ffffff);
    border: 1px solid var(--desktop-control-line, #777777);
    border-radius: var(--desktop-radius-control, 0.25rem);
  }

  .target-search-label {
    display: block;
    margin-top: 0.25rem;
  }

  .target-meta {
    margin: 0;
    display: grid;
    gap: 0.3rem;
  }

  .target-meta > div {
    display: grid;
    grid-template-columns: minmax(7rem, 42%) minmax(0, 1fr);
    gap: 0.5rem;
    font-size: 0.82rem;
    align-items: baseline;
  }

  .target-meta dt {
    color: var(--desktop-muted, #525252);
  }

  .target-meta dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .target-mono {
    font: 0.76rem/1.35 var(--desktop-code-font, ui-monospace, Consolas, monospace);
  }

  .target-preview-list li {
    display: flex;
    flex-direction: column;
    padding: 0.35rem 0.55rem;
    border: 1px solid var(--desktop-line, #d2d2d2);
    border-radius: var(--desktop-radius-control, 0.25rem);
    background: var(--desktop-layer, #f8f8f8);
    overflow-wrap: anywhere;
  }

  .target-preview-list span {
    font-size: 0.78rem;
    color: var(--desktop-muted, #525252);
  }

  .target-editor-footer {
    flex: none;
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.45rem;
    padding: 0.75rem 1.25rem;
    border-top: 1px solid var(--desktop-line, #d2d2d2);
    background: var(--desktop-layer, #f8f8f8);
  }

  .target-editor-footer :global(button),
  .target-btn {
    min-height: 2rem;
    padding: 0.35rem 0.7rem;
    font: inherit;
    color: var(--foreground, #171717);
    background: var(--desktop-surface, #ffffff);
    border: 1px solid var(--desktop-control-line, #777777);
    border-radius: var(--desktop-radius-control, 0.25rem);
    cursor: pointer;
  }

  .target-editor-footer :global(button:hover:enabled),
  .target-btn:hover:enabled {
    background: var(--desktop-hover, #e6e6e6);
  }

  .target-btn.primary {
    background: var(--desktop-action, #353535);
    color: var(--desktop-action-ink, #ffffff);
    border-color: var(--desktop-action, #353535);
    font-weight: 600;
  }

  .target-btn.primary:hover:enabled {
    background: var(--desktop-action-hover, #191919);
  }

  .target-editor-footer :global(button:disabled),
  .target-btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }

  @media (forced-colors: active) {
    .target-option.selected,
    .target-btn.primary {
      border-color: ButtonText;
    }
  }
</style>
