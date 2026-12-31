<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import ShellIcon from './ShellIcon.svelte'
  import type { WindowControlsProps } from './types'

  let {
    platform = 'windows',
    chromeMode = 'custom',
    focused = true,
    maximized = false,
    canMinimize = true,
    canMaximize = false,
    canClose = true,
    disabled = false,
    minimizeDisabled = false,
    maximizeDisabled = false,
    closeDisabled = false,
    onMinimize,
    onToggleMaximize,
    onClose
  }: WindowControlsProps = $props()

  let visible = $derived(chromeMode === 'custom' && platform !== 'macos')
  let linuxStyle = $derived(platform === 'linux')
  let maximizeLabel = $derived(maximized ? 'Restore window' : 'Maximize window')
</script>

{#if visible}
  <div
    class="shell-window-controls"
    class:linux={linuxStyle}
    class:unfocused={!focused}
    role="group"
    aria-label="Window controls"
    data-no-drag=""
  >
    {#if canMinimize}
      <button
        type="button"
        class="caption-btn"
        aria-label="Minimize window"
        title="Minimize window"
        disabled={disabled || minimizeDisabled}
        onclick={() => onMinimize?.()}
        data-no-drag=""
      >
        <ShellIcon name="minimize" size={11} />
      </button>
    {/if}

    {#if canMaximize}
      <button
        type="button"
        class="caption-btn"
        aria-label={maximizeLabel}
        title={maximizeLabel}
        aria-pressed={maximized}
        disabled={disabled || maximizeDisabled}
        onclick={() => onToggleMaximize?.()}
        data-no-drag=""
      >
        <ShellIcon name={maximized ? 'restore' : 'maximize'} size={11} />
      </button>
    {/if}

    {#if canClose}
      <button
        type="button"
        class="caption-btn close"
        aria-label="Close window"
        title="Close window"
        disabled={disabled || closeDisabled}
        onclick={() => onClose?.()}
        data-no-drag=""
      >
        <ShellIcon name="close" size={11} />
      </button>
    {/if}
  </div>
{/if}

<style>
  .shell-window-controls {
    display: inline-flex;
    align-items: stretch;
    align-self: stretch;
    flex: none;
    margin-inline-start: 4px;
  }

  .shell-window-controls.linux {
    align-items: center;
    gap: 4px;
    padding-inline-end: 8px;
  }

  .caption-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 46px;
    min-height: 100%;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--shell-soft, #c5c9ce);
    cursor: pointer;
    flex: none;
    transition: background-color 100ms, color 100ms, opacity 120ms;
  }

  .unfocused .caption-btn {
    opacity: 0.65;
  }

  .caption-btn:hover:not(:disabled) {
    background-color: var(--shell-hover, #24272b);
    color: var(--shell-ink, #f4f5f6);
    opacity: 1;
  }

  .caption-btn:active:not(:disabled) {
    background-color: var(--shell-pressed, #32363c);
  }

  .caption-btn.close:hover:not(:disabled) {
    background-color: #c42b1c;
    color: #ffffff;
    opacity: 1;
  }

  .caption-btn.close:active:not(:disabled) {
    background-color: #b02417;
    color: #ffffff;
  }

  .caption-btn:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .caption-btn:focus-visible {
    outline: 2px solid var(--shell-accent, #84eaba);
    outline-offset: -3px;
  }

  .linux .caption-btn {
    width: 30px;
    height: 30px;
    min-height: 30px;
    border-radius: 7px;
  }

  @media (prefers-reduced-motion: reduce) {
    .caption-btn {
      transition: none;
    }
  }

  @media (forced-colors: active) {
    .caption-btn {
      border: 1px solid transparent;
    }
    .caption-btn:hover:not(:disabled),
    .caption-btn.close:hover:not(:disabled) {
      background-color: Highlight;
      color: HighlightText;
      border-color: Highlight;
    }
    .caption-btn:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
