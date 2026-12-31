<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import markDark from '../../../design-system/inherited/brand/mark-dark.svg'
  import markLight from '../../../design-system/inherited/brand/mark-light.svg'
  import ShellIcon from './ShellIcon.svelte'
  import TitlebarMenu from './TitlebarMenu.svelte'
  import WindowControls from './WindowControls.svelte'
  import {
    isInteractiveTarget,
    resolveAccountLabel,
    shouldStartWindowDrag,
    type TitlebarProps
  } from './types'

  let {
    title = 'Carbon Desktop',
    brandMarkSrc,
    platform = 'windows',
    chromeMode = 'custom',
    menuVariant = 'menu',
    menuLabel = 'Menu',
    theme = 'system',
    resolvedTheme = 'dark',
    newActionLabel = 'New instance',
    accountStatus = null,
    accountLabel,
    availability = {},
    windowState = {},
    menuOpen = $bindable(false),
    activeMenu = $bindable(''),
    onMenuOpenChange,
    onActiveMenuChange,
    onNewProfile,
    onImportPack,
    onFocusSearch,
    onShowActivity,
    onThemeChange,
    onAccountOpen,
    onCloseWindow,
    onCommand,
    onMinimize,
    onToggleMaximize,
    onClose,
    onStartDrag,
    onDragDoubleClick,
    onSystemMenu,
    leading,
    actions
  }: TitlebarProps = $props()

  let customChrome = $derived(chromeMode === 'custom')
  let showMacInset = $derived(customChrome && platform === 'macos')
  let macInsetPx = $derived(Math.max(0, windowState.trafficLightInsetPx ?? 76))
  let windowFocused = $derived(windowState.focused ?? true)
  let windowMaximized = $derived(windowState.maximized ?? false)
  let canMinimize = $derived(windowState.canMinimize ?? true)
  let canMaximize = $derived(windowState.canMaximize ?? false)
  let canClose = $derived(windowState.canClose ?? true)

  let markSource = $derived(brandMarkSrc ?? (resolvedTheme === 'light' ? markDark : markLight))
  let effectiveAccountLabel = $derived(accountLabel ?? resolveAccountLabel(accountStatus))
  let allDisabled = $derived(!!availability.allDisabled)
  let newDisabled = $derived(allDisabled || !!availability.newProfileDisabled)
  let accountUnsupported = $derived(accountStatus === 'unsupported')
  let accountBlocked = $derived(
    accountUnsupported || allDisabled || !!availability.accountDisabled || !!availability.accountBusy
  )

  function handleCloseAction() {
    if (onClose) {
      onClose()
      return
    }
    onCloseWindow?.()
  }

  function handleMenuCloseAction() {
    if (onCloseWindow) {
      onCloseWindow()
      return
    }
    onClose?.()
  }

  function handlePointerDown(event: PointerEvent) {
    if (!customChrome || !shouldStartWindowDrag(event)) return
    onStartDrag?.(event)
  }

  function handleDoubleClick(event: MouseEvent) {
    if (!customChrome || isInteractiveTarget(event.target)) return
    if (onDragDoubleClick) {
      onDragDoubleClick(event)
      return
    }
    if (canMaximize && !windowState.maximizeDisabled && !allDisabled) {
      onToggleMaximize?.()
    }
  }

  function handleContextMenu(event: MouseEvent) {
    if (!customChrome || !onSystemMenu || isInteractiveTarget(event.target)) return
    onSystemMenu(event)
  }
</script>

<div
  class="carbon-shell-titlebar-host"
  data-shell-theme={resolvedTheme}
  data-chrome-mode={chromeMode}
  data-shell-platform={platform}
  data-window-focused={windowFocused ? 'true' : 'false'}
>
  <!-- Window-frame pointer gestures live on the banner; keyboard users operate WindowControls, TitlebarMenu, and OS window shortcuts. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header
    class="carbon-shell-titlebar"
    class:custom={customChrome}
    class:native={!customChrome}
    class:unfocused={!windowFocused}
    data-tauri-drag-region={customChrome ? '' : undefined}
    onpointerdown={handlePointerDown}
    ondblclick={handleDoubleClick}
    oncontextmenu={handleContextMenu}
  >
    {#if showMacInset}
      <div
        class="mac-traffic-inset"
        style:width={`${macInsetPx}px`}
        data-tauri-drag-region=""
        aria-hidden="true"
      ></div>
    {/if}

    <div
      class="brand"
      data-tauri-drag-region={customChrome ? '' : undefined}
    >
      <img class="brand-mark" src={markSource} alt="" draggable="false" />
      <span class="brand-title">{title}</span>
    </div>

    <div class="menu-slot" data-no-drag="">
      <TitlebarMenu
        variant={menuVariant}
        {platform}
        {theme}
        {resolvedTheme}
        {availability}
        {menuLabel}
        bind:open={menuOpen}
        bind:activeMenu={activeMenu}
        onOpenChange={onMenuOpenChange}
        {onActiveMenuChange}
        {onNewProfile}
        {onImportPack}
        {onFocusSearch}
        {onShowActivity}
        {onThemeChange}
        onCloseWindow={handleMenuCloseAction}
        {onCommand}
      />
    </div>

    {#if leading}
      <div class="leading-slot" data-no-drag="">
        {@render leading()}
      </div>
    {/if}

    <div
      class="drag-spacer"
      data-tauri-drag-region={customChrome ? '' : undefined}
      aria-hidden="true"
    ></div>

    <div class="global-actions" data-no-drag="">
      {#if actions}
        {@render actions()}
      {/if}

      <button
        type="button"
        class="action-btn new-btn"
        aria-label={newActionLabel}
        title={newActionLabel}
        disabled={newDisabled}
        onclick={(event) => onNewProfile?.(event.currentTarget)}
        data-no-drag=""
      >
        <ShellIcon name="plus" size={15} />
        <span class="action-label">{newActionLabel}</span>
      </button>

      <span class="action-divider" aria-hidden="true"></span>

      <button
        type="button"
        class="action-btn account-btn"
        aria-haspopup="dialog"
        aria-label={effectiveAccountLabel}
        title={effectiveAccountLabel}
        disabled={accountUnsupported || allDisabled || !!availability.accountDisabled}
        aria-disabled={accountBlocked ? 'true' : undefined}
        onclick={(event) => {
          if (accountBlocked) return
          onAccountOpen?.(event.currentTarget)
        }}
        data-no-drag=""
      >
        <ShellIcon name="account" size={15} />
        <span class="action-label">{effectiveAccountLabel}</span>
      </button>
    </div>

    <WindowControls
      {platform}
      {chromeMode}
      focused={windowFocused}
      maximized={windowMaximized}
      {canMinimize}
      {canMaximize}
      {canClose}
      disabled={allDisabled}
      minimizeDisabled={windowState.minimizeDisabled}
      maximizeDisabled={windowState.maximizeDisabled}
      closeDisabled={windowState.closeDisabled || availability.closeDisabled}
      {onMinimize}
      {onToggleMaximize}
      onClose={handleCloseAction}
    />
  </header>
</div>

<style>
  .carbon-shell-titlebar-host {
    --shell-bg: #121416;
    --shell-surface: #191b1e;
    --shell-line: #303338;
    --shell-ink: #f4f5f6;
    --shell-dim: #a4a9b0;
    --shell-soft: #c5c9ce;
    --shell-hover: #24272b;
    --shell-pressed: #32363c;
    --shell-accent: #84eaba;
    --shell-mark: #21352f;
    --shell-font: var(--desktop-ui-font, "Segoe UI Variable", "Segoe UI", system-ui, sans-serif);
    color-scheme: dark;
    width: 100%;
    flex: none;
    container-type: inline-size;
  }

  .carbon-shell-titlebar-host[data-shell-theme='light'] {
    --shell-bg: #ffffff;
    --shell-surface: #f5f6f7;
    --shell-line: #dcdfe3;
    --shell-ink: #212325;
    --shell-dim: #595f66;
    --shell-soft: #44484e;
    --shell-hover: #e9ebee;
    --shell-pressed: #ffffff;
    --shell-accent: #096949;
    --shell-mark: #d9efe7;
    color-scheme: light;
  }

  .carbon-shell-titlebar {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 44px;
    min-height: 44px;
    padding-inline-start: 14px;
    padding-inline-end: 0;
    background: var(--shell-surface);
    color: var(--shell-ink);
    border-bottom: 1px solid var(--shell-line);
    font: 1rem/1.35 var(--shell-font);
    user-select: none;
    box-sizing: border-box;
  }

  .carbon-shell-titlebar.native {
    height: 52px;
    min-height: 52px;
    padding-inline: 16px;
  }

  .carbon-shell-titlebar[data-tauri-drag-region] {
    -webkit-app-region: drag;
  }

  .carbon-shell-titlebar :global([data-no-drag]) {
    -webkit-app-region: no-drag;
  }

  .mac-traffic-inset {
    align-self: stretch;
    flex: none;
  }

  .brand {
    display: inline-flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
    flex: none;
    padding-inline-end: 2px;
    transition: opacity 120ms;
  }

  .unfocused .brand {
    opacity: 0.72;
  }

  .brand-mark {
    width: 19px;
    height: auto;
    flex: none;
    pointer-events: none;
  }

  .brand-title {
    font-size: 1.036rem;
    font-weight: 650;
    letter-spacing: -0.3px;
    white-space: nowrap;
    pointer-events: none;
  }

  .menu-slot,
  .leading-slot {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex: none;
  }

  .drag-spacer {
    flex: 1 1 32px;
    min-width: 32px;
    align-self: stretch;
  }

  .global-actions {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex: none;
    padding-inline-end: 6px;
  }

  .carbon-shell-titlebar.native .global-actions {
    padding-inline-end: 0;
  }

  .action-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    height: 30px;
    padding: 0 11px;
    border-radius: 7px;
    border: 1px solid var(--shell-line);
    background: var(--shell-hover);
    color: var(--shell-ink);
    font: 550 0.929rem/1 var(--shell-font);
    letter-spacing: 0;
    white-space: nowrap;
    cursor: pointer;
    flex: none;
    transition: background-color 120ms, border-color 120ms, color 120ms, scale 120ms;
  }

  .account-btn {
    background: transparent;
  }

  .action-btn:hover:not(:disabled):not([aria-disabled='true']) {
    background: var(--shell-pressed);
    border-color: var(--shell-dim);
  }

  .action-btn:active:not(:disabled):not([aria-disabled='true']) {
    scale: 0.97;
  }

  .action-btn:disabled,
  .action-btn[aria-disabled='true'] {
    opacity: 0.55;
    cursor: default;
  }

  .action-btn:focus-visible {
    outline: 2px solid var(--shell-accent);
    outline-offset: 1px;
  }

  .action-divider {
    width: 1px;
    height: 20px;
    background: var(--shell-line);
    flex: none;
  }

  @container (max-width: 55.715rem) {
    .action-label,
    .action-divider {
      display: none;
    }

    .action-btn {
      width: 32px;
      padding: 0;
    }

    .global-actions {
      gap: 6px;
    }
  }

  @container (max-width: 34.286rem) {
    .carbon-shell-titlebar {
      padding-inline-start: 10px;
      gap: 6px;
    }

    .brand-title {
      display: none;
    }

    .drag-spacer {
      min-width: 20px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .brand,
    .action-btn {
      transition: none;
    }
    .action-btn:active:not(:disabled):not([aria-disabled='true']) {
      scale: 1;
    }
  }

  @media (forced-colors: active) {
    .carbon-shell-titlebar {
      border-bottom-color: CanvasText;
    }
    .action-btn {
      border-color: ButtonText;
    }
    .action-btn:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
