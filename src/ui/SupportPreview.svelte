<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { onDestroy } from 'svelte'
  import { Dialog } from './controls'

  type Preview = { reviewId: string; eventCount: number; totalBytes: number; text: string }
  const messages = {
    cancelled: 'Save cancelled.',
    saved: 'Support ZIP saved.',
    stale: 'Diagnostics changed. Close and reopen the preview before saving.',
    exists: 'That file already exists. Choose a new filename.',
    invalidDestination: 'Choose a new .zip file in a local folder.',
    syncFailed: 'The ZIP was written, but the folder could not be synced.',
    failed: 'Could not complete the save. Check the destination and try again.'
  }
  type SaveOutcome = keyof typeof messages
  let preview = $state<Preview | null>(null)
  let loading = $state(false)
  let failed = $state(false)
  let saving = $state(false)
  let outcome = $state<SaveOutcome | null>(null)
  let request = 0

  function discard(data: Preview | null) {
    if (data) void invoke('discard_support_preview', { reviewId: data.reviewId }).catch(() => {})
  }

  async function update(open: boolean) {
    const ticket = ++request
    discard(preview)
    preview = null
    failed = false
    loading = open
    saving = false
    outcome = null
    if (!open) return
    try {
      const data = await invoke<Preview | null>('support_preview')
      if (ticket === request) preview = data
      else discard(data)
    } catch {
      if (ticket === request) failed = true
    } finally {
      if (ticket === request) loading = false
    }
  }
  onDestroy(() => { void update(false) })

  async function save() {
    if (!preview || saving || outcome === 'stale') return
    const ticket = request
    saving = true
    outcome = null
    try {
      const result = await invoke<SaveOutcome>('save_support_bundle', { reviewId: preview.reviewId })
      if (ticket === request) outcome = result
    } catch {
      if (ticket === request) outcome = 'failed'
    } finally {
      if (ticket === request) saving = false
    }
  }
</script>
<Dialog.Root onOpenChange={update}>
  <Dialog.Trigger class="quiet-button">Support bundle preview</Dialog.Trigger>
  <Dialog.Portal>
    <Dialog.Overlay class="scene-scrim" />
    <Dialog.Content class="scene-credits"
      onEscapeKeydown={(event) => { if (saving) event.preventDefault() }}
      onInteractOutside={(event) => { if (saving) event.preventDefault() }}>
      <Dialog.Title>Support bundle preview</Dialog.Title>
      <Dialog.Description>Review redacted diagnostics from this session before saving a new ZIP. Nothing is sent.</Dialog.Description>
      {#if loading}
        <p role="status">Preparing preview…</p>
      {:else if failed}
        <p role="alert">Carbon could not prepare the preview.</p>
      {:else if preview}
        <p>{preview.eventCount} events · {preview.totalBytes} bytes</p>
        <pre>{preview.text}</pre>
        {#if saving}
          <p role="status">Saving support ZIP…</p>
        {:else if outcome}
          <p role={outcome === 'saved' || outcome === 'cancelled' ? 'status' : 'alert'}>{messages[outcome]}</p>
        {/if}
        <button disabled={saving || outcome === 'stale'} onclick={save}>Save support ZIP…</button>
      {:else}
        <p>No diagnostic events to show.</p>
      {/if}
      <Dialog.Close disabled={saving}>Close</Dialog.Close>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  pre { white-space: pre-wrap; overflow-wrap: anywhere; font-size: 12px }
</style>
