<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import type { LibraryIconName } from './types'

  interface Props {
    name: LibraryIconName
    size?: number
    filled?: boolean
  }

  let { name, size = 16, filled = false }: Props = $props()
</script>

<svg
  class="lib-icon"
  width={size}
  height={size}
  viewBox="0 0 16 16"
  fill="none"
  stroke="currentColor"
  stroke-width="1.65"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
  focusable="false"
>
  {#if name === 'globe'}
    <circle cx="8" cy="8" r="5.75" />
    <ellipse cx="8" cy="8" rx="2.75" ry="5.75" />
    <path d="M2.5 8h11" />
  {:else if name === 'box'}
    <path d="M8 2.25 13.25 5.1v5.8L8 13.75 2.75 10.9V5.1L8 2.25Z" />
    <path d="M2.75 5.1 8 8l5.25-2.9M8 8v5.75" />
  {:else if name === 'search'}
    <circle cx="7.25" cy="7.25" r="4.5" />
    <path d="m10.75 10.75 2.75 2.75" />
  {:else if name === 'pin'}
    <path
      d="M9.75 2.5 13.5 6.25l-1.5 1.5-1.25-.5-2.5 2.5.5 2-1.25 1.25-2.25-2.25-2.5 2.5M5.25 10.75 3 8.5l1.25-1.25 2 .5 2.5-2.5-.5-1.25 1.5-1.5Z"
      fill={filled ? 'currentColor' : 'none'}
    />
  {:else if name === 'history'}
    <path d="M2.5 8a5.5 5.5 0 1 0 1.6-3.9L2.5 5.75" />
    <path d="M2.5 2.75v3h3M8 5v3.25l2.25 1.25" />
  {:else if name === 'library'}
    <path d="M2.75 2.75h2.75v10.5H2.75zM7.25 2.75h2.5v10.5h-2.5zM11.5 3.25l2.25-.45 1.5 10-2.25.45z" />
  {:else if name === 'plus'}
    <path d="M8 3.25v9.5M3.25 8h9.5" />
  {:else if name === 'play'}
    <path
      d="M4.75 3.1 12.6 8 4.75 12.9V3.1Z"
      fill={filled ? 'currentColor' : 'none'}
    />
  {:else if name === 'ellipsis'}
    <circle cx="3.5" cy="8" r="1" fill="currentColor" stroke="none" />
    <circle cx="8" cy="8" r="1" fill="currentColor" stroke="none" />
    <circle cx="12.5" cy="8" r="1" fill="currentColor" stroke="none" />
  {:else if name === 'chevron-down'}
    <path d="M4.25 6.25 8 10l3.75-3.75" />
  {:else if name === 'chevron-right'}
    <path d="M6.25 4.25 10 8l-3.75 3.75" />
  {:else if name === 'arrow-left'}
    <path d="M12.75 8H3.25M7.25 4 3.25 8l4 4" />
  {:else if name === 'settings'}
    <path d="M3 4.75h6.5M12.5 4.75h.5M3 11.25h1.5M7.5 11.25H13" />
    <circle cx="11" cy="4.75" r="1.5" />
    <circle cx="6" cy="11.25" r="1.5" />
  {:else if name === 'image'}
    <rect x="2.25" y="3" width="11.5" height="10" rx="1.5" />
    <circle cx="5.75" cy="6.25" r="1" fill="currentColor" stroke="none" />
    <path d="m3 11.5 3.25-3 2.5 2.25 2-1.75 2.5 2.5" />
  {:else if name === 'server'}
    <rect x="2.5" y="2.75" width="11" height="4.25" rx="1.2" />
    <rect x="2.5" y="9" width="11" height="4.25" rx="1.2" />
    <circle cx="5" cy="4.88" r="0.65" fill="currentColor" stroke="none" />
    <circle cx="5" cy="11.12" r="0.65" fill="currentColor" stroke="none" />
  {:else if name === 'folder'}
    <path d="M2.25 4.25a1.25 1.25 0 0 1 1.25-1.25h2.75l1.5 1.5h4.75a1.25 1.25 0 0 1 1.25 1.25v6a1.25 1.25 0 0 1-1.25 1.25h-9a1.25 1.25 0 0 1-1.25-1.25v-7.5Z" />
  {:else if name === 'copy'}
    <rect x="5.25" y="5.25" width="8" height="8" rx="1.25" />
    <path d="M10.75 5.25V3.75A1.25 1.25 0 0 0 9.5 2.5h-5.75A1.25 1.25 0 0 0 2.5 3.75v5.75a1.25 1.25 0 0 0 1.25 1.25h1.5" />
  {:else if name === 'edit'}
    <path d="M10.75 2.75 13.25 5.25 6 12.5 2.75 13.25 3.5 10l7.25-7.25Z" />
  {:else if name === 'refresh'}
    <path d="M13 8a5 5 0 1 1-1.35-3.45L13 6" />
    <path d="M13 2.75V6H9.75" />
  {:else if name === 'clock'}
    <circle cx="8" cy="8" r="5.5" />
    <path d="M8 4.75V8l2.25 1.5" />
  {:else if name === 'drive'}
    <path d="M2.5 9.5h11v3a1.25 1.25 0 0 1-1.25 1.25h-8.5A1.25 1.25 0 0 1 2.5 12.5v-3Z" />
    <path d="M3.75 3.25h8.5L13.5 9.5h-11l1.25-6.25Z" />
    <circle cx="10.75" cy="11.6" r="0.65" fill="currentColor" stroke="none" />
  {:else if name === 'layers'}
    <path d="M8 2.5 13.5 5.5 8 8.5 2.5 5.5 8 2.5Z" />
    <path d="M2.5 8.5 8 11.5l5.5-3M2.5 11.25 8 14.25l5.5-3" />
  {:else if name === 'gamepad'}
    <path d="M4.5 5.25h7a2.5 2.5 0 0 1 2.45 2l.45 2.5a2 2 0 0 1-3.35 1.8L9.75 10.25h-3.5l-1.3 1.3a2 2 0 0 1-3.35-1.8l.45-2.5a2.5 2.5 0 0 1 2.45-2Z" />
    <path d="M5.25 7v2.25M4.12 8.12h2.25" />
    <circle cx="10.75" cy="7.5" r="0.55" fill="currentColor" stroke="none" />
    <circle cx="12" cy="8.75" r="0.55" fill="currentColor" stroke="none" />
  {:else if name === 'info'}
    <circle cx="8" cy="8" r="5.5" />
    <path d="M8 7.25v3.5" />
    <circle cx="8" cy="5.1" r="0.65" fill="currentColor" stroke="none" />
  {:else if name === 'x'}
    <path d="m4.25 4.25 7.5 7.5m0-7.5-7.5 7.5" />
  {:else if name === 'alert'}
    <path d="M8 2.5 13.75 12.75H2.25L8 2.5Z" />
    <path d="M8 6.25v3" />
    <circle cx="8" cy="11.1" r="0.6" fill="currentColor" stroke="none" />
  {:else if name === 'check'}
    <path d="m3.5 8.25 3 3 6-6.5" />
  {:else if name === 'import'}
    <path d="M8 2.5v7M5.25 6.75 8 9.5l2.75-2.75M2.75 11.5v1a1 1 0 0 0 1 1h8.5a1 1 0 0 0 1-1v-1" />
  {/if}
</svg>

<style>
  .lib-icon {
    display: block;
    flex: none;
    pointer-events: none;
  }
</style>
