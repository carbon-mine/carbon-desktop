<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { Dialog } from './controls'

  type Preview = { eventCount: number; totalBytes: number; text: string }
  let preview = $state<Preview | null>(null)
  let loading = $state(false)
  let failed = $state(false)
  let request = 0
  async function update(open: boolean) {
    const ticket = ++request
    preview = null
    failed = false
    loading = open
    if (!open) return
    try {
      const data = await invoke<Preview | null>('support_preview')
      if (ticket === request) preview = data
    } catch {
      if (ticket === request) failed = true
    } finally {
      if (ticket === request) loading = false
    }
  }
</script>
<Dialog.Root onOpenChange={update}>
  <Dialog.Trigger class="quiet-button">Support bundle preview</Dialog.Trigger>
  <Dialog.Portal>
    <Dialog.Overlay class="scene-scrim" />
    <Dialog.Content class="scene-credits">
      <Dialog.Title>Support bundle preview</Dialog.Title>
      <Dialog.Description>Read-only diagnostic events from this session. Nothing is sent or saved.</Dialog.Description>
      {#if loading}
        <p role="status">Preparing preview…</p>
      {:else if failed}
        <p role="alert">Carbon could not prepare the preview.</p>
      {:else if preview}
        <p>{preview.eventCount} events · {preview.totalBytes} bytes</p>
        <pre>{preview.text}</pre>
      {:else}
        <p>No diagnostic events to show.</p>
      {/if}
      <Dialog.Close>Close</Dialog.Close>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  pre { white-space: pre-wrap; overflow-wrap: anywhere; font-size: 12px }
</style>
