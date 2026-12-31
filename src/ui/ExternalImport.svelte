<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { onDestroy, tick } from 'svelte'
  import { Dialog } from './controls'

  type ExternalImportDecision = 'mapped' | 'omitted' | 'refused'

  type ExternalImportOption =
    | { kind: 'world'; index: number }
    | { kind: 'screenshots' }
    | { kind: 'serverAddress' }

  interface ExternalImportWorldOptionDto {
    index: number
    label: string
    selected: boolean
  }

  interface ExternalImportRowDto {
    id: string
    label: string
    decision: ExternalImportDecision
    decisionLabel: string
    value: string
    reason: string
    accessibility: string
  }

  interface ExternalImportPreviewDto {
    sessionId: string
    planRevision: number
    displayName: string
    shapeLabel: string
    version: string
    summary: string
    mapped: number
    omitted: number
    refused: number
    publishable: boolean
    scopeText: string
    blockedText: string | null
    worlds: ExternalImportWorldOptionDto[]
    screenshotsCount: number
    includeScreenshots: boolean
    serverAddress: string | null
    includeServerAddress: boolean
    rows: ExternalImportRowDto[]
  }

  interface ExternalImportResultDto {
    profileId: string
    displayName: string
    version: string
    libraryRefreshOk: boolean
    libraryRefreshError: string | null
    message: string
  }

  const UUID_V4_RE =
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i
  const RELOAD_REQUIRED_MESSAGE = 'Instance imported. Reload the library to resume editing.'

  const COMMANDS = {
    preview: 'preview_external_import',
    toggle: 'toggle_external_import_option',
    confirm: 'confirm_external_import',
    cancel: 'cancel_external_import'
  } as const

  let {
    disabled,
    onChanged
  }: {
    disabled: boolean
    onChanged: (refreshOk:boolean) => Promise<boolean>
  } = $props()

  let open = $state(false)
  let pickerOpen = $state(false)
  let toggling = $state(false)
  let importing = $state(false)
  let preview = $state<ExternalImportPreviewDto | null>(null)
  let triggerError = $state('')
  let dialogError = $state('')
  let statusMessage = $state('')
  let triggerEl = $state<HTMLButtonElement | null>(null)

  let requestSeq = 0
  let activePickerTicket = 0
  let activeToggleTicket = 0
  let activeImportTicket = 0

  let busy = $derived(pickerOpen || toggling || importing)
  let controlsLocked = $derived(disabled || busy)

  onDestroy(() => {
    requestSeq += 1
    if (preview && !importing) {
      void cancelRemoteSession(preview.sessionId)
    }
  })

  function isRecord(value: unknown): value is Record<string, unknown> {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
  }

  function isUuidV4(value: unknown): value is string {
    return typeof value === 'string' && UUID_V4_RE.test(value)
  }

  function isSafeNonNegativeInt(value: unknown): value is number {
    return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0
  }

  function isDecision(value: unknown): value is ExternalImportDecision {
    return value === 'mapped' || value === 'omitted' || value === 'refused'
  }

  function isWorldOptionDto(value: unknown): value is ExternalImportWorldOptionDto {
    return (
      isRecord(value) &&
      isSafeNonNegativeInt(value.index) &&
      typeof value.label === 'string' &&
      typeof value.selected === 'boolean'
    )
  }

  function isRowDto(value: unknown): value is ExternalImportRowDto {
    return (
      isRecord(value) &&
      typeof value.id === 'string' &&
      typeof value.label === 'string' &&
      isDecision(value.decision) &&
      typeof value.decisionLabel === 'string' &&
      typeof value.value === 'string' &&
      typeof value.reason === 'string' &&
      typeof value.accessibility === 'string'
    )
  }

  function isPreviewDto(value: unknown): value is ExternalImportPreviewDto {
    return (
      isRecord(value) &&
      isUuidV4(value.sessionId) &&
      isSafeNonNegativeInt(value.planRevision) &&
      typeof value.displayName === 'string' &&
      typeof value.shapeLabel === 'string' &&
      typeof value.version === 'string' &&
      typeof value.summary === 'string' &&
      isSafeNonNegativeInt(value.mapped) &&
      isSafeNonNegativeInt(value.omitted) &&
      isSafeNonNegativeInt(value.refused) &&
      typeof value.publishable === 'boolean' &&
      typeof value.scopeText === 'string' &&
      (value.blockedText === null || typeof value.blockedText === 'string') &&
      Array.isArray(value.worlds) &&
      value.worlds.every(isWorldOptionDto) &&
      isSafeNonNegativeInt(value.screenshotsCount) &&
      typeof value.includeScreenshots === 'boolean' &&
      (value.serverAddress === null || typeof value.serverAddress === 'string') &&
      typeof value.includeServerAddress === 'boolean' &&
      Array.isArray(value.rows) &&
      value.rows.every(isRowDto)
    )
  }

  function isResultDto(value: unknown): value is ExternalImportResultDto {
    return (
      isRecord(value) &&
      isUuidV4(value.profileId) &&
      typeof value.displayName === 'string' &&
      typeof value.version === 'string' &&
      typeof value.libraryRefreshOk === 'boolean' &&
      (value.libraryRefreshError === null || typeof value.libraryRefreshError === 'string') &&
      typeof value.message === 'string'
    )
  }

  function errorText(reason: unknown, fallback: string): string {
    return typeof reason === 'string' && reason.trim().length > 0 ? reason.trim() : fallback
  }

  async function cancelRemoteSession(sessionId: string) {
    if (!isUuidV4(sessionId)) return
    try {
      await invoke(COMMANDS.cancel, { sessionId })
    } catch {
      // Sessions are single-use and server-guarded.
    }
  }

  async function restoreTriggerFocus() {
    await tick()
    if (triggerEl && !triggerEl.disabled) {
      triggerEl.focus()
    }
  }

  async function startPreview() {
    if (controlsLocked || open) return
    const ticket = ++requestSeq
    activePickerTicket = ticket
    pickerOpen = true
    triggerError = ''
    dialogError = ''
    statusMessage = ''
    try {
      const result = await invoke<unknown>(COMMANDS.preview)
      if (result === null) return
      if (!isPreviewDto(result)) {
        if (ticket === requestSeq) {
          triggerError = 'Could not read the instance preview. Select the folder again.'
        }
        return
      }
      if (ticket !== requestSeq) {
        await cancelRemoteSession(result.sessionId)
        return
      }
      preview = result
      open = true
    } catch (reason) {
      if (ticket !== requestSeq) return
      triggerError = errorText(
        reason,
        'Could not inspect the selected instance folder. Choose a Prism or MultiMC instance.'
      )
    } finally {
      if (ticket === activePickerTicket) {
        pickerOpen = false
        if (!open && ticket === requestSeq) await restoreTriggerFocus()
      }
    }
  }

  function handleOptionChange(
    event: Event & { currentTarget: EventTarget & HTMLInputElement },
    option: ExternalImportOption,
    currentSelected: boolean
  ) {
    const input = event.currentTarget
    const desired = input.checked
    // Keep the DOM aligned with the authoritative plan until Rust confirms the change.
    input.checked = currentSelected
    void toggleOption(option, desired)
  }

  async function toggleOption(option: ExternalImportOption, selected: boolean) {
    if (controlsLocked || !preview) return
    const sessionId = preview.sessionId
    const planRevision = preview.planRevision
    const ticket = ++requestSeq
    activeToggleTicket = ticket
    toggling = true
    dialogError = ''
    try {
      const result = await invoke<unknown>(COMMANDS.toggle, {
        sessionId,
        planRevision,
        option,
        selected
      })
      if (ticket !== requestSeq || preview?.sessionId !== sessionId) return
      if (!isPreviewDto(result) || result.sessionId !== sessionId) {
        dialogError = 'Could not update the import plan. Cancel and select the folder again.'
        return
      }
      preview = result
    } catch (reason) {
      if (ticket !== requestSeq || preview?.sessionId !== sessionId) return
      dialogError = errorText(
        reason,
        'Could not update the import plan. Review the current options and try again.'
      )
    } finally {
      if (ticket === activeToggleTicket) {
        toggling = false
      }
    }
  }

  async function confirmImport() {
    if (controlsLocked || !preview || !preview.publishable) return
    const sessionId = preview.sessionId
    const planRevision = preview.planRevision
    const ticket = ++requestSeq
    activeImportTicket = ticket
    importing = true
    dialogError = ''
    try {
      const result = await invoke<unknown>(COMMANDS.confirm, {
        sessionId,
        planRevision
      })
      if (ticket !== requestSeq || preview?.sessionId !== sessionId) return
      if (!isResultDto(result)) {
        preview = null
        open = false
        triggerError = 'Could not confirm the instance import. Reload the library before trying again.'
        await onChanged(false)
        return
      }
      preview = null
      open = false
      let refreshed = false
      try {
        refreshed = (await onChanged(result.libraryRefreshOk)) === true
      } catch {
        refreshed = false
      }
      if (ticket !== requestSeq) return
      if (!result.libraryRefreshOk) {
        const reloadMessage =
          result.message.trim().length > 0 ? result.message.trim() : RELOAD_REQUIRED_MESSAGE
        const refreshDetail =
          result.libraryRefreshError && result.libraryRefreshError.trim().length > 0
            ? result.libraryRefreshError.trim()
            : ''
        statusMessage = ''
        triggerError = refreshDetail ? `${reloadMessage} ${refreshDetail}` : reloadMessage
      } else if (!refreshed) {
        statusMessage = ''
        triggerError = RELOAD_REQUIRED_MESSAGE
      } else {
        triggerError = ''
        statusMessage = result.message
      }
      if (ticket === activeImportTicket) {
        importing = false
      }
      await restoreTriggerFocus()
    } catch (reason) {
      if (ticket !== requestSeq || preview?.sessionId !== sessionId) return
      const detail = errorText(reason, 'Try reviewing the instance again.')
      dialogError = `Could not import this instance. ${detail}`
    } finally {
      if (ticket === activeImportTicket) {
        importing = false
      }
    }
  }

  async function closeAndCancel() {
    if (importing) return
    const current = preview
    requestSeq += 1
    preview = null
    dialogError = ''
    open = false
    if (current) {
      await cancelRemoteSession(current.sessionId)
    }
    await restoreTriggerFocus()
  }

  function handleOpenChange(nextOpen: boolean) {
    if (!nextOpen) {
      if (importing) {
        open = true
        return
      }
      void closeAndCancel()
      return
    }
    open = true
  }

  function handleEscapeKeydown(event: KeyboardEvent) {
    if (importing) {
      event.preventDefault()
    }
  }

  function handleInteractOutside(event: PointerEvent) {
    if (importing) {
      event.preventDefault()
    }
  }

  function screenshotsLabel(count: number): string {
    const unit = count === 1 ? 'file' : 'files'
    return `Include screenshots (${count} ${unit})`
  }
</script>

<div class="external-import-control">
  <button
    type="button"
    class="quiet-button"
    aria-haspopup="dialog"
    aria-expanded={open}
    disabled={controlsLocked || open}
    bind:this={triggerEl}
    onclick={() => void startPreview()}
  >
    {pickerOpen ? 'Choosing folder…' : 'Import instance…'}
  </button>

  {#if statusMessage}
    <p class="external-import-status" role="status">{statusMessage}</p>
  {/if}

  {#if triggerError}
    <p class="external-import-inline-error" role="alert">{triggerError}</p>
  {/if}
</div>

<Dialog.Root bind:open onOpenChange={handleOpenChange}>
  <Dialog.Portal>
    <Dialog.Overlay class="external-import-scrim" />
    <Dialog.Content
      class="external-import-dialog"
      onEscapeKeydown={handleEscapeKeydown}
      onInteractOutside={handleInteractOutside}
    >
      {#if preview}
        <div class="external-import-shell">
          <header class="external-import-head">
            <Dialog.Title class="external-import-title">Import instance</Dialog.Title>
            <Dialog.Description class="external-import-desc">
              {preview.shapeLabel} · {preview.version}
            </Dialog.Description>
          </header>

          <div class="external-import-body">
            <section class="external-import-overview" aria-label="Selected instance">
              <h3 class="external-import-source-name">{preview.displayName}</h3>
              <p class="external-import-summary">{preview.summary}</p>
              <p class="external-import-muted">{preview.scopeText}</p>
            </section>

            {#if preview.worlds.length > 0 || preview.screenshotsCount > 0 || preview.serverAddress !== null}
              <section class="external-import-section" aria-labelledby="external-import-options-heading">
                <h4 id="external-import-options-heading">Personal data</h4>
                <div class="external-import-options">
                  {#each preview.worlds as world (world.index)}
                    <label class="external-import-option" class:selected={world.selected}>
                      <input
                        type="checkbox"
                        checked={world.selected}
                        disabled={controlsLocked}
                        onchange={(event) =>
                          handleOptionChange(
                            event,
                            { kind: 'world', index: world.index },
                            world.selected
                          )}
                      />
                      <span class="external-import-option-copy">
                        <strong>Include world {world.label}</strong>
                        <small>Copy this save into the new instance.</small>
                      </span>
                    </label>
                  {/each}

                  {#if preview.screenshotsCount > 0}
                    <label
                      class="external-import-option"
                      class:selected={preview.includeScreenshots}
                    >
                      <input
                        type="checkbox"
                        checked={preview.includeScreenshots}
                        disabled={controlsLocked}
                        onchange={(event) =>
                          handleOptionChange(
                            event,
                            { kind: 'screenshots' },
                            preview?.includeScreenshots ?? false
                          )}
                      />
                      <span class="external-import-option-copy">
                        <strong>{screenshotsLabel(preview.screenshotsCount)}</strong>
                        <small>Copies the source screenshots into the new instance.</small>
                      </span>
                    </label>
                  {/if}

                  {#if preview.serverAddress !== null}
                    <label
                      class="external-import-option"
                      class:selected={preview.includeServerAddress}
                    >
                      <input
                        type="checkbox"
                        checked={preview.includeServerAddress}
                        disabled={controlsLocked}
                        onchange={(event) =>
                          handleOptionChange(
                            event,
                            { kind: 'serverAddress' },
                            preview?.includeServerAddress ?? false
                          )}
                      />
                      <span class="external-import-option-copy">
                        <strong>Include server address (<bdi>{preview.serverAddress}</bdi>)</strong>
                        <small>Binds the new instance to this saved address.</small>
                      </span>
                    </label>
                  {/if}
                </div>
              </section>
            {/if}

            <section class="external-import-section" aria-labelledby="external-import-plan-heading">
              <h4 id="external-import-plan-heading">Plan</h4>
              <ul class="external-import-plan">
                {#each preview.rows as row (row.id)}
                  <li class="external-import-row" aria-label={row.accessibility}>
                    <div class="external-import-row-head">
                      <span class="external-import-row-label">{row.label}</span>
                      <span
                        class="external-import-decision"
                        class:omitted={row.decision === 'omitted'}
                        class:refused={row.decision === 'refused'}
                      >
                        {row.decisionLabel}
                      </span>
                    </div>
                    <p class="external-import-row-value">{row.value}</p>
                    {#if row.decision !== 'mapped'}
                      <p
                        class="external-import-row-reason"
                        class:refused={row.decision === 'refused'}
                      >
                        {row.reason}
                      </p>
                    {/if}
                  </li>
                {/each}
              </ul>
            </section>

            {#if !preview.publishable && preview.blockedText}
              <p class="external-import-error" role="alert">{preview.blockedText}</p>
            {/if}
          </div>

          {#if dialogError}
            <div class="external-import-error external-import-footer-error" role="alert">
              {dialogError}
            </div>
          {/if}

          <footer class="external-import-footer">
            <button
              type="button"
              class="external-import-btn"
              disabled={importing}
              onclick={() => void closeAndCancel()}
            >
              Cancel
            </button>
            <button
              type="button"
              class="external-import-btn primary"
              disabled={controlsLocked || !preview.publishable}
              onclick={() => void confirmImport()}
            >
              {importing ? 'Importing…' : 'Import instance'}
            </button>
          </footer>
        </div>
      {/if}
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  .external-import-control {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 0.35rem;
  }

  .external-import-status,
  .external-import-inline-error {
    margin: 0;
    font-size: 0.82rem;
    overflow-wrap: anywhere;
  }

  .external-import-status {
    color: var(--desktop-muted, #525252);
  }

  .external-import-inline-error {
    padding: 0.4rem 0.6rem;
    border-inline-start: 3px solid var(--foreground, #171717);
    background: var(--desktop-layer, #f8f8f8);
    color: var(--foreground, #171717);
  }

  :global(.external-import-scrim) {
    position: fixed;
    inset: 0;
    z-index: 500;
    background: #0009;
  }

  :global(.external-import-dialog) {
    position: fixed;
    inset: 50% auto auto 50%;
    translate: -50% -50%;
    z-index: 501;
    width: min(560px, 94vw);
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

  .external-import-shell {
    display: flex;
    flex-direction: column;
    min-height: 0;
    max-height: 85vh;
  }

  .external-import-head {
    padding: 1rem 1.25rem 0.75rem;
    border-bottom: 1px solid var(--desktop-line, #d2d2d2);
    background: var(--desktop-layer, #f8f8f8);
  }

  :global(.external-import-title) {
    margin: 0;
    font-size: 1rem;
    font-weight: 600;
    line-height: 1.3;
  }

  :global(.external-import-desc) {
    margin: 0.25rem 0 0;
    font-size: 0.82rem;
    color: var(--desktop-muted, #525252);
  }

  .external-import-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    padding: 1rem 1.25rem;
    display: flex;
    flex-direction: column;
    gap: 0.9rem;
  }

  .external-import-overview,
  .external-import-section {
    display: flex;
    flex-direction: column;
    gap: 0.45rem;
  }

  .external-import-source-name {
    margin: 0;
    font-size: 1.05rem;
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .external-import-section h4 {
    margin: 0;
    font-size: 0.875rem;
    font-weight: 600;
  }

  .external-import-summary,
  .external-import-muted,
  .external-import-row-value,
  .external-import-row-reason {
    margin: 0;
    font-size: 0.82rem;
    overflow-wrap: anywhere;
  }

  .external-import-muted,
  .external-import-row-value,
  .external-import-row-reason {
    color: var(--desktop-muted, #525252);
  }

  .external-import-options {
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }

  .external-import-option {
    display: flex;
    align-items: flex-start;
    gap: 0.55rem;
    padding: 0.5rem 0.6rem;
    border: 1px solid var(--desktop-line, #d2d2d2);
    border-radius: var(--desktop-radius-control, 0.35rem);
    cursor: pointer;
  }

  .external-import-option.selected {
    background: var(--desktop-layer, #f8f8f8);
    border-color: var(--desktop-control-line, #777777);
  }

  .external-import-option:has(input:disabled) {
    opacity: 0.6;
    cursor: default;
  }

  .external-import-option input {
    margin-top: 0.15rem;
  }

  .external-import-option input:focus-visible {
    outline: 2px solid var(--desktop-focus, #0f766e);
    outline-offset: 2px;
  }

  .external-import-option-copy {
    display: flex;
    flex-direction: column;
    min-width: 0;
    gap: 0.1rem;
  }

  .external-import-option-copy strong {
    font-size: 0.85rem;
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .external-import-option-copy small {
    font-size: 0.78rem;
    color: var(--desktop-muted, #525252);
  }

  .external-import-plan {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
  }

  .external-import-row {
    display: flex;
    flex-direction: column;
    gap: 0.15rem;
    padding: 0.55rem 0;
    border-bottom: 1px solid var(--desktop-line, #d2d2d2);
  }

  .external-import-row-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 0.75rem;
  }

  .external-import-row-label {
    font-size: 0.85rem;
    font-weight: 600;
  }

  .external-import-decision {
    font-size: 0.75rem;
    font-weight: 600;
    white-space: nowrap;
  }

  .external-import-decision.omitted {
    color: var(--desktop-muted, #525252);
  }

  .external-import-decision.refused,
  .external-import-row-reason.refused {
    color: var(--desktop-warning, #9a3412);
    font-weight: 600;
  }

  .external-import-error {
    margin: 0;
    padding: 0.55rem 0.7rem;
    border-inline-start: 3px solid var(--desktop-warning, #9a3412);
    background: var(--desktop-layer, #f8f8f8);
    color: var(--foreground, #171717);
    font-size: 0.82rem;
    overflow-wrap: anywhere;
  }

  .external-import-footer-error {
    margin: 0 1.25rem 0.75rem;
  }

  .external-import-footer {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.5rem;
    padding: 0.75rem 1.25rem;
    border-top: 1px solid var(--desktop-line, #d2d2d2);
    background: var(--desktop-layer, #f8f8f8);
  }

  .external-import-btn {
    min-block-size: 2rem;
    padding: 0.35rem 0.8rem;
    border: 1px solid var(--desktop-control-line, #777777);
    border-radius: var(--desktop-radius-control, 0.35rem);
    background: var(--desktop-surface, #ffffff);
    color: var(--foreground, #171717);
    font: inherit;
    font-size: 0.85rem;
    cursor: pointer;
  }

  .external-import-btn:hover:enabled {
    background: var(--desktop-hover, #efefef);
  }

  .external-import-btn.primary {
    border-color: var(--desktop-action, #171717);
    background: var(--desktop-action, #171717);
    color: var(--desktop-action-ink, #ffffff);
    font-weight: 600;
  }

  .external-import-btn.primary:hover:enabled {
    background: var(--desktop-action-hover, #2f2f2f);
  }

  .external-import-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .external-import-btn:focus-visible {
    outline: 2px solid var(--desktop-focus, #0f766e);
    outline-offset: 2px;
  }

  @media (forced-colors: active) {
    :global(.external-import-dialog),
    .external-import-option,
    .external-import-btn {
      border-color: ButtonText;
    }

    .external-import-btn.primary {
      border-color: Highlight;
    }

    .external-import-btn:focus-visible,
    .external-import-option input:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
