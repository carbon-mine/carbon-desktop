<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { onDestroy, tick, untrack } from 'svelte'
  import { Dialog } from './controls'

  type ServerJoinReadinessDto =
    | 'noServer'
    | 'unqualifiedPack'
    | 'protectedLaunchUnavailable'

  interface ServerBindingDto {
    profileId: string
    serverAddress: string | null
    packSummary: string | null
    readiness: ServerJoinReadinessDto
    readinessMessage: string
  }

  interface ServerBindingMutationDto {
    binding: ServerBindingDto
    changed: boolean
    message: string
  }

  interface ServerAddressCopyDto {
    address: string
  }

  const UUID_V4_RE =
    /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i
  const ASCII_ADDRESS_RE = /^[\x21-\x7e]{1,260}$/

  const COMMANDS = {
    read: 'read_server_binding',
    save: 'save_server_binding',
    copy: 'copy_server_address'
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

  let binding = $state<ServerBindingDto | null>(null)
  let loading = $state(false)
  let saving = $state(false)
  let copying = $state(false)
  let editorOpen = $state(false)
  let draftAddress = $state('')
  let draftExpectedAddress = $state<string | null>(null)
  let statusMessage = $state('')
  let errorMessage = $state('')
  let editorError = $state('')
  let triggerEl = $state<HTMLButtonElement | null>(null)
  let inputEl = $state<HTMLInputElement | null>(null)

  let requestSeq = 0
  let activeSaveTicket = 0
  let activeCopyTicket = 0
  let observedProfileId = ''
  let closingFromSave = false

  let busy = $derived(saving || copying)
  let controlsLocked = $derived(disabled || busy)
  let hasServer = $derived(binding !== null && binding.serverAddress !== null)
  let editButtonLabel = $derived(hasServer ? 'Edit server address' : 'Set server address')

  function isRecord(value: unknown): value is Record<string, unknown> {
    return value !== null && typeof value === 'object' && !Array.isArray(value)
  }

  function isUuidV4(value: unknown): value is string {
    return typeof value === 'string' && UUID_V4_RE.test(value)
  }

  function isNormalizedAddress(value: unknown): value is string {
    return typeof value === 'string' && ASCII_ADDRESS_RE.test(value)
  }

  function isReadiness(value: unknown): value is ServerJoinReadinessDto {
    return (
      value === 'noServer' ||
      value === 'unqualifiedPack' ||
      value === 'protectedLaunchUnavailable'
    )
  }

  function isServerBindingDto(
    value: unknown,
    expectedProfileId: string
  ): value is ServerBindingDto {
    if (!isRecord(value) || value.profileId !== expectedProfileId) return false
    const addressValid = value.serverAddress === null || isNormalizedAddress(value.serverAddress)
    const packValid =
      value.serverAddress === null
        ? value.packSummary === null
        : typeof value.packSummary === 'string' && value.packSummary.length > 0
    return (
      addressValid &&
      packValid &&
      isReadiness(value.readiness) &&
      typeof value.readinessMessage === 'string' &&
      value.readinessMessage.length > 0
    )
  }

  function isMutationDto(
    value: unknown,
    expectedProfileId: string
  ): value is ServerBindingMutationDto {
    return (
      isRecord(value) &&
      typeof value.changed === 'boolean' &&
      typeof value.message === 'string' &&
      isServerBindingDto(value.binding, expectedProfileId)
    )
  }

  function isCopyDto(value: unknown): value is ServerAddressCopyDto {
    return isRecord(value) && isNormalizedAddress(value.address)
  }

  function errorText(reason: unknown, fallback: string): string {
    return typeof reason === 'string' && reason.trim().length > 0 ? reason : fallback
  }

  async function restoreTriggerFocus() {
    await tick()
    if (triggerEl && !triggerEl.disabled) {
      triggerEl.focus()
    }
  }

  async function loadBinding(targetProfileId = profileId, preserveError = false) {
    if (!isUuidV4(targetProfileId)) {
      binding = null
      loading = false
      if (!preserveError) {
        errorMessage = 'Invalid profile identity. Reload the profile library.'
      }
      return
    }
    const ticket = ++requestSeq
    loading = true
    if (!preserveError) {
      errorMessage = ''
    }
    try {
      const result = await invoke<unknown>(COMMANDS.read, { profileId: targetProfileId })
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      if (!isServerBindingDto(result, targetProfileId)) {
        if (!preserveError) {
          errorMessage = 'Could not read the server binding. Reload this instance and try again.'
        }
        return
      }
      binding = result
    } catch (reason) {
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      if (!preserveError) {
        errorMessage = errorText(
          reason,
          'Could not read the server binding. Reload this instance and try again.'
        )
      }
    } finally {
      if (ticket === requestSeq && targetProfileId === profileId) {
        loading = false
      }
    }
  }

  async function openEditor() {
    if (controlsLocked || !binding || !isUuidV4(profileId)) return
    draftExpectedAddress = binding.serverAddress
    draftAddress = binding.serverAddress ?? ''
    editorError = ''
    statusMessage = ''
    errorMessage = ''
    editorOpen = true
    await tick()
    inputEl?.focus()
    inputEl?.select()
  }

  async function handleEditorOpenChange(nextOpen: boolean) {
    if (!nextOpen && saving) {
      editorOpen = true
      return
    }
    editorOpen = nextOpen
    if (!nextOpen) {
      const saved = closingFromSave
      closingFromSave = false
      editorError = ''
      draftAddress = ''
      draftExpectedAddress = null
      if (!saved) {
        await loadBinding(profileId)
      }
      await restoreTriggerFocus()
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

  async function submitServerAddress(event: SubmitEvent) {
    event.preventDefault()
    if (controlsLocked || !editorOpen || !isUuidV4(profileId)) return
    const targetProfileId = profileId
    const expectedAddress = draftExpectedAddress
    const submittedAddress = draftAddress
    const ticket = ++requestSeq
    activeSaveTicket = ticket
    saving = true
    editorError = ''
    statusMessage = ''
    try {
      const result = await invoke<unknown>(COMMANDS.save, {
        profileId: targetProfileId,
        expectedAddress,
        address: submittedAddress
      })
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      if (!isMutationDto(result, targetProfileId)) {
        editorError = 'Could not confirm the saved server address. Reload this instance and try again.'
        return
      }
      binding = result.binding
      statusMessage = result.message
      errorMessage = ''
      if (result.changed) {
        onChanged()
      }
      closingFromSave = true
      saving = false
      await handleEditorOpenChange(false)
    } catch (reason) {
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      // Keep the draft text and original expectedAddress intact so retrying
      // never silently rebases onto a change made in another window.
      editorError = errorText(
        reason,
        'Could not save the server address. Reload this instance and try again.'
      )
    } finally {
      if (ticket === activeSaveTicket) {
        saving = false
      }
    }
  }

  async function copyServerAddress() {
    if (controlsLocked || editorOpen || !binding?.serverAddress || !isUuidV4(profileId)) return
    const targetProfileId = profileId
    const expectedAddress = binding.serverAddress
    const ticket = ++requestSeq
    activeCopyTicket = ticket
    copying = true
    errorMessage = ''
    statusMessage = ''
    try {
      const verified = await invoke<unknown>(COMMANDS.copy, {
        profileId: targetProfileId,
        expectedAddress
      })
      if (ticket !== requestSeq || targetProfileId !== profileId) return
      if (!isCopyDto(verified)) {
        errorMessage = 'The server address changed. Review the updated address before copying.'
        await loadBinding(targetProfileId, true)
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
      errorMessage = errorText(
        reason,
        'The server address changed. Review the updated address before copying.'
      )
      await loadBinding(targetProfileId, true)
    } finally {
      if (ticket === activeCopyTicket) {
        copying = false
      }
    }
  }

  $effect(() => {
    const nextProfileId = profileId
    untrack(() => {
      if (observedProfileId === nextProfileId) return
      observedProfileId = nextProfileId
      requestSeq += 1
      closingFromSave = false
      editorOpen = false
      draftAddress = ''
      draftExpectedAddress = null
      editorError = ''
      binding = null
      statusMessage = ''
      errorMessage = ''
      saving = false
      copying = false
      void loadBinding(nextProfileId)
    })
  })

  onDestroy(() => {
    requestSeq += 1
  })
</script>

<section class="server-binding" aria-label="Multiplayer">
  <h3>Multiplayer</h3>

  {#if loading && !binding}
    <p class="server-binding-muted" role="status">Reading server binding…</p>
  {:else if binding}
    {#if binding.serverAddress !== null}
      <p class="server-binding-address">
        Server address: <bdi>{binding.serverAddress}</bdi>
      </p>
      {#if binding.packSummary}
        <p class="server-binding-muted">{binding.packSummary}</p>
      {/if}
    {/if}

    <p class="server-binding-muted">{binding.readinessMessage}</p>

    {#if binding.serverAddress !== null}
      <p class="server-binding-muted">
        Copy the address and paste it in Multiplayer in a compatible Minecraft installation.
      </p>
    {/if}

    <div class="server-binding-actions">
      {#if binding.serverAddress !== null}
        <button
          type="button"
          class="server-binding-btn"
          disabled={controlsLocked || editorOpen}
          onclick={() => void copyServerAddress()}
        >
          Copy server address
        </button>
      {/if}
      <button
        type="button"
        class="server-binding-btn"
        aria-haspopup="dialog"
        aria-expanded={editorOpen}
        disabled={controlsLocked || editorOpen}
        bind:this={triggerEl}
        onclick={() => void openEditor()}
      >
        {editButtonLabel}
      </button>
    </div>
  {/if}

  {#if statusMessage}
    <p class="server-binding-status" role="status">{statusMessage}</p>
  {/if}

  {#if errorMessage}
    <p class="server-binding-error" role="alert">{errorMessage}</p>
  {/if}
</section>

<Dialog.Root bind:open={editorOpen} onOpenChange={(next) => void handleEditorOpenChange(next)}>
  <Dialog.Portal>
    <Dialog.Overlay class="server-binding-scrim" />
    <Dialog.Content
      class="server-binding-dialog"
      onEscapeKeydown={handleEscapeKeydown}
      onInteractOutside={handleInteractOutside}
    >
      <form class="server-binding-form" onsubmit={(event) => void submitServerAddress(event)}>
        <Dialog.Title class="server-binding-title">Edit server address</Dialog.Title>
        <Dialog.Description class="server-binding-desc">
          Bind one server address to this instance. Join server is unavailable in this build.
        </Dialog.Description>

        <label class="server-binding-field">
          <span>Server address</span>
          <input
            type="text"
            placeholder="Hostname or IP address"
            autocomplete="off"
            spellcheck="false"
            disabled={controlsLocked}
            bind:value={draftAddress}
            bind:this={inputEl}
          />
        </label>

        <p class="server-binding-muted">
          Example: play.example.org:25565. Clear the field to remove the binding.
        </p>

        {#if editorError}
          <p class="server-binding-error" role="alert">{editorError}</p>
        {/if}

        <div class="server-binding-footer">
          <Dialog.Close type="button" class="server-binding-btn" disabled={saving}>
            Cancel
          </Dialog.Close>
          <button type="submit" class="server-binding-btn primary" disabled={controlsLocked}>
            {saving ? 'Saving…' : 'Save changes'}
          </button>
        </div>
      </form>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  .server-binding {
    display: flex;
    flex-direction: column;
    gap: 0.5rem;
    padding: 1rem 1.25rem;
    border-block-start: 1px solid var(--desktop-line, #3a4046);
  }

  .server-binding h3 {
    margin: 0;
    font-size: 0.95rem;
    font-weight: 600;
    color: var(--foreground, #f3f5f7);
  }

  .server-binding-address {
    margin: 0;
    font-size: 0.9rem;
    color: var(--foreground, #f3f5f7);
    overflow-wrap: anywhere;
  }

  .server-binding-muted,
  .server-binding-status {
    margin: 0;
    font-size: 0.85rem;
    color: var(--desktop-muted, #a9b2ba);
    overflow-wrap: anywhere;
  }

  .server-binding-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    padding-block-start: 0.15rem;
  }

  .server-binding-error {
    margin: 0;
    padding: 0.45rem 0.65rem;
    border-inline-start: 3px solid var(--foreground, #f3f5f7);
    background: var(--desktop-layer, #1e2226);
    color: var(--foreground, #f3f5f7);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }

  :global(.server-binding-scrim) {
    position: fixed;
    inset: 0;
    z-index: 60;
    background: rgb(10 14 20 / 0.58);
  }

  :global(.server-binding-dialog) {
    position: fixed;
    inset-block-start: 50%;
    inset-inline-start: 50%;
    z-index: 61;
    transform: translate(-50%, -50%);
    inline-size: min(30rem, calc(100vw - 1.5rem));
    max-block-size: calc(100dvh - 1.5rem);
    overflow: auto;
    padding: 1rem 1.25rem;
    border: 1px solid var(--desktop-line, #3a4046);
    border-radius: var(--desktop-radius-surface, 10px);
    background: var(--desktop-surface, #171a1e);
    color: var(--foreground, #f3f5f7);
    box-shadow: 0 18px 48px rgb(0 0 0 / 0.42);
  }

  .server-binding-form {
    display: flex;
    flex-direction: column;
    gap: 0.75rem;
  }

  :global(.server-binding-title) {
    margin: 0;
    font-size: 1.05rem;
    font-weight: 650;
    line-height: 1.25;
  }

  :global(.server-binding-desc) {
    margin: 0;
    font-size: 0.85rem;
    color: var(--desktop-muted, #a9b2ba);
  }

  .server-binding-field {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
    font-size: 0.85rem;
  }

  .server-binding-field input {
    inline-size: 100%;
    min-block-size: 2rem;
    padding: 0.35rem 0.6rem;
    border: 1px solid var(--desktop-control-line, #3a4046);
    border-radius: var(--desktop-radius-control, 7px);
    background: var(--desktop-layer, #1e2226);
    color: var(--foreground, #f3f5f7);
    font: inherit;
  }

  .server-binding-field input:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .server-binding-field input:focus-visible {
    outline: 2px solid var(--desktop-focus, #84eaba);
    outline-offset: 2px;
  }

  .server-binding-footer {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0.5rem;
    padding-block-start: 0.25rem;
  }

  :global(.server-binding-btn) {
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

  :global(.server-binding-btn:hover:enabled) {
    background: var(--desktop-hover, #2a3036);
  }

  :global(.server-binding-btn.primary) {
    border-color: var(--desktop-action, #99efbf);
    background: var(--desktop-action, #99efbf);
    color: var(--desktop-action-ink, #102919);
    font-weight: 600;
  }

  :global(.server-binding-btn.primary:hover:enabled) {
    background: var(--desktop-action-hover, #b7ffd6);
  }

  :global(.server-binding-btn:disabled) {
    opacity: 0.55;
    cursor: default;
  }

  :global(.server-binding-btn:focus-visible) {
    outline: 2px solid var(--desktop-focus, #84eaba);
    outline-offset: 2px;
  }

  @media (forced-colors: active) {
    :global(.server-binding-dialog),
    :global(.server-binding-btn),
    .server-binding-field input {
      border-color: ButtonText;
    }

    :global(.server-binding-btn.primary) {
      border-color: Highlight;
    }

    :global(.server-binding-btn:focus-visible),
    .server-binding-field input:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
