<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  let { profileId }: { profileId: string } = $props()
  type Summary = { rows: { label: string; bytes: number }[]; listed: number; incomplete: boolean }
  let data = $state<Summary | null>(null)
  let unavailable = $state(false)

  $effect(() => {
    let current = true
    data = null
    unavailable = false
    void invoke<Summary>('read_screenshot_summary', { profileId })
      .then(value => { if (current) data = value })
      .catch(() => { if (current) unavailable = true })
    return () => { current = false }
  })
</script>
<section aria-label="Screenshots">
  <h3>Screenshots</h3>
  {#if unavailable}
    <p>Screenshot metadata is unavailable for this instance.</p>
  {:else if !data}
    <p>Reading screenshot metadata…</p>
  {:else if !data.rows.length}
    <p>{data.incomplete ? 'No screenshots could be listed safely.' : 'No screenshots yet.'}</p>
  {:else}
    <ul>
      {#each data.rows as row}
        <li><bdi>{row.label}</bdi><span>{row.bytes.toLocaleString()} bytes</span></li>
      {/each}
    </ul>
    {#if data.listed > data.rows.length}<p>Showing {data.rows.length} of {data.listed} screenshots.</p>{/if}
    {#if data.incomplete}<p>This list may be incomplete.</p>{/if}
  {/if}
</section>
<style>
  section { margin-block: 1rem; font-size: .875rem }
  ul { padding: 0; list-style: none }
  li { display: flex; justify-content: space-between; gap: 1rem; padding: .3rem 0 }
  bdi { overflow-wrap: anywhere }
  span { white-space: nowrap; font-variant-numeric: tabular-nums }
</style>
