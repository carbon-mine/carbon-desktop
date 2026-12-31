<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import type { ShellIconName } from './types'

  interface Props {
    name: ShellIconName
    size?: number
  }

  let { name, size = 16 }: Props = $props()
  let caption = $derived(
    name === 'minimize' || name === 'maximize' || name === 'restore' || name === 'close'
  )
</script>

<svg
  class="shell-icon"
  class:caption
  width={size}
  height={size}
  viewBox={caption ? '0 0 12 12' : '0 0 16 16'}
  fill="none"
  stroke="currentColor"
  stroke-width={caption ? '1.15' : '1.65'}
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  focusable="false"
>
  {#if name === 'menu'}
    <path d="M2.5 4.25h11M2.5 8h11M2.5 11.75h11" />
  {:else if name === 'chevron-down'}
    <path d="M4.25 6.25 8 10l3.75-3.75" />
  {:else if name === 'chevron-right'}
    <path d="M6.25 4.25 10 8l-3.75 3.75" />
  {:else if name === 'plus'}
    <path d="M8 3.25v9.5M3.25 8h9.5" />
  {:else if name === 'import'}
    <path d="M8 2.5v7M5.25 6.75 8 9.5l2.75-2.75M2.75 11.5v1a1 1 0 0 0 1 1h8.5a1 1 0 0 0 1-1v-1" />
  {:else if name === 'search'}
    <circle cx="7.25" cy="7.25" r="4.5" />
    <path d="m10.75 10.75 2.75 2.75" />
  {:else if name === 'activity'}
    <path d="M1.75 8h2.5l1.75-4.25 2.5 8.5 1.75-4.25h4" />
  {:else if name === 'appearance'}
    <circle cx="8" cy="8" r="5.5" />
    <path d="M8 2.5v11" />
    <path d="M8 2.5a5.5 5.5 0 0 1 0 11Z" fill="currentColor" stroke="none" opacity="0.35" />
  {:else if name === 'check'}
    <path d="m3.5 8.25 3 3 6-6.5" />
  {:else if name === 'account'}
    <circle cx="8" cy="5.25" r="2.75" />
    <path d="M2.75 13.5a5.25 5.25 0 0 1 10.5 0" />
  {:else if name === 'minimize'}
    <path d="M2 6h8" stroke-linecap="butt" />
  {:else if name === 'maximize'}
    <rect x="2" y="2" width="8" height="8" rx="0.5" stroke-linejoin="miter" />
  {:else if name === 'restore'}
    <path d="M3.75 3.75V2.25h6v6h-1.5" stroke-linejoin="miter" />
    <rect x="2" y="3.75" width="6.25" height="6.25" rx="0.5" stroke-linejoin="miter" />
  {:else if name === 'close'}
    <path d="m2.25 2.25 7.5 7.5m0-7.5-7.5 7.5" stroke-linecap="butt" />
  {/if}
</svg>

<style>
  .shell-icon {
    display: block;
    flex: none;
    pointer-events: none;
  }
</style>
