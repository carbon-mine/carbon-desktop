<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { onDestroy } from 'svelte'
  import { Dialog } from './controls'

  const states = { readable: 'Readable', partial: 'Partial results', unavailable: 'Unavailable', notPrepared: 'Not prepared' }
  type Counts = Record<string, number | boolean>
  type Summary = { state: keyof typeof states; generations: Counts; receipts: Counts; objects: Counts }
  let report = $state<Summary | null>(null)
  let current = $state('')
  let message = $state('')
  let stopping = $state(false)

  async function scan() {
    if (current) return
    const requestId = crypto.randomUUID()
    current = requestId
    report = null
    message = ''
    stopping = false
    try {
      const summary = await invoke<Summary | null>('scan_game_store', { requestId })
      if (current !== requestId) return
      report = summary
      if (!summary) message = 'Scan cancelled.'
    } catch {
      if (current === requestId) message = 'Storage scan unavailable. Wait for other instance operations to finish and retry.'
    } finally {
      if (current === requestId) current = ''
    }
  }

  async function cancel() {
    if (!current || stopping) return
    const requestId = current
    stopping = true
    try { await invoke('cancel_store_scan', { requestId }) }
    catch {
      if (current === requestId) {
        stopping = false
        message = 'Could not cancel the scan. Retry or wait for it to finish.'
      }
    }
  }
  function close() {
    void cancel()
    current = ''
    report = null
  }
  onDestroy(close)
</script>

<Dialog.Root onOpenChange={(open) => open ? void scan() : close()}>
  <Dialog.Trigger class="quiet-button">Scan game storage</Dialog.Trigger>
  <Dialog.Portal>
    <Dialog.Overlay class="scene-scrim" />
    <Dialog.Content class="scene-credits">
      <Dialog.Title>Game file storage</Dialog.Title>
      <Dialog.Description>Read-only inventory of shared game files. Presence does not verify file contents.</Dialog.Description>
      {#if current}
        <p role="status">Scanning game storage…</p>
        <button disabled={stopping} onclick={cancel}>{stopping ? 'Cancelling…' : 'Cancel scan'}</button>
      {/if}
      {#if message}<p role="status">{message}</p>{/if}
      {#if report}
        <p role="status">{states[report.state]}</p>
        {#each ['generations', 'receipts', 'objects'] as const as section}
          <h3>{section}</h3>
          <dl>
            {#each Object.entries(report[section]) as [key, value]}
              <dt>{key.replace(/([A-Z])/g, ' $1').toLowerCase()}</dt>
              <dd>{typeof value === 'boolean' ? (value ? 'Yes' : 'No') : value.toLocaleString()}</dd>
            {/each}
          </dl>
        {/each}
      {/if}
      {#if !current}<button onclick={scan}>Scan again</button>{/if}
      <Dialog.Close>Close</Dialog.Close>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  h3, dt { text-transform: capitalize }
  dl { display: grid; grid-template-columns: 1fr auto; gap: .25rem; font-size: .875rem }
  dd { text-align: right; font-variant-numeric: tabular-nums }
</style>
