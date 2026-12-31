<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { onMount } from 'svelte'
  import { invoke } from '@tauri-apps/api/core'
  import { listen } from '@tauri-apps/api/event'

  interface Status {
    profileId: string | null
    active: boolean
    stopRequested: boolean
    pendingSampleStop: boolean
    exitBlockedMessage: string | null
    statusMessage: string | null
  }
  let status = $state<Status | null>(null)
  let pending = $state(false)
  let error = $state('')
  let notice = $state('')
  let revision = 0

  // Treat event payloads as notifications only. An old snapshot must not
  // re-enable the stop action after the process boundary has drained.
  async function refresh() {
    const request = ++revision
    try {
      const current = await invoke<Status>('sandbox_session_status')
      if (revision === request) status = current
    } catch {
      if (revision === request) status = null
    }
  }

  onMount(() => {
    let disposed = false
    const subscriptions = ['session-run-update', 'session-close-blocked'].map(name => listen(name, () => {
      if (!disposed) void refresh()
    }))
    void Promise.all(subscriptions).then(() => {
      if (!disposed) void refresh()
    }).catch(() => {})
    return () => {
      disposed = true
      revision++
      for (const subscription of subscriptions) void subscription.then(off => off()).catch(() => {})
    }
  })

  async function stop() {
    const profileId = status?.profileId
    if (!profileId || !status?.active || pending) return
    pending = true
    error = ''
    notice = ''
    try {
      const result = await invoke<{status: string, message: string}>('stop_sandbox_session', { profileId })
      if (result.status === 'failed' || result.status === 'unavailable') error = result.message
      if (result.status === 'waiting') notice = result.message
    } catch {
      error = 'Could not stop the sample. Retry or close its window.'
    } finally {
      await refresh()
      pending = false
    }
  }
</script>

{#if status?.exitBlockedMessage}
  <span role="alert">{status.exitBlockedMessage}</span>
{/if}
{#if status?.active && status.profileId}
  <span role="status">{status.statusMessage ?? 'Protected sample running'}</span>
  <button class="quiet-button" onclick={stop} disabled={pending || status.stopRequested || status.pendingSampleStop}>
    {pending || status.stopRequested || status.pendingSampleStop ? 'Stopping…' : 'Stop sample'}
  </button>
  {#if notice}<span role="status">{notice}</span>{/if}
  {#if error}<span role="alert">{error}</span>{/if}
{/if}
