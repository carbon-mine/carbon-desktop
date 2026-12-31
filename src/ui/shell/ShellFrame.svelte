<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import Titlebar from './Titlebar.svelte'
  import type { ShellFrameProps } from './types'

  let {
    children,
    menuOpen = $bindable(false),
    activeMenu = $bindable(''),
    resolvedTheme = 'dark',
    chromeMode = 'custom',
    platform = 'windows',
    ...titlebarProps
  }: ShellFrameProps = $props()
</script>

<div
  class="carbon-shell-frame"
  data-shell-theme={resolvedTheme}
  data-chrome-mode={chromeMode}
  data-shell-platform={platform}
>
  <Titlebar
    {...titlebarProps}
    {resolvedTheme}
    {chromeMode}
    {platform}
    bind:menuOpen
    bind:activeMenu
  />
  <div class="carbon-shell-body">
    {@render children()}
  </div>
</div>

<style>
  .carbon-shell-frame {
    --shell-bg: #121416;
    --shell-ink: #f4f5f6;
    height: 100dvh;
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: hidden;
    background: var(--shell-bg);
    color: var(--shell-ink);
  }

  .carbon-shell-frame[data-shell-theme='light'] {
    --shell-bg: #ffffff;
    --shell-ink: #212325;
  }

  .carbon-shell-body {
    flex: 1 1 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
</style>
