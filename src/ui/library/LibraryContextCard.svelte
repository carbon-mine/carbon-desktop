<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { Button } from '../controls'
  import LibraryIcon from './LibraryIcon.svelte'
  import {
    formatByteSize,
    profileSource,
    type LibraryContextCardProps
  } from './types'

  let {
    profile,
    setupReport,
    gameReceipt,
    readiness,
    metrics,
    activeTab,
    disabled = false,
    onOpenSettings,
    contextExtra
  }: LibraryContextCardProps = $props()

  let buttonLabel = $derived(
    activeTab === 'Settings' ? 'Instance overview' : 'Instance settings'
  )
</script>

<section class="lib-context" aria-label="Instance summary">
  <h2 class="context-heading">Instance</h2>

  <div class="context-status" data-tone={readiness.tone}>
    <i aria-hidden="true"></i>
    <span>{readiness.statusLabel}</span>
  </div>

  <dl class="context-list">
    <div class="context-row">
      <dt>
        <LibraryIcon name="gamepad" size={16} />
        <span>Minecraft</span>
      </dt>
      <dd>{profile.version}</dd>
    </div>

    <div class="context-row">
      <dt>
        <LibraryIcon name="layers" size={16} />
        <span>Source</span>
      </dt>
      <dd>{profileSource(profile)}</dd>
    </div>

    <div class="context-row">
      <dt>
        <LibraryIcon name="drive" size={16} />
        <span>Memory</span>
      </dt>
      <dd>{profile.memoryMiB} MiB</dd>
    </div>

    <div class="context-row">
      <dt>
        <LibraryIcon name="box" size={16} />
        <span>Window</span>
      </dt>
      <dd>{profile.windowWidth} × {profile.windowHeight}</dd>
    </div>

    {#if setupReport}
      <div class="context-row">
        <dt>
          <LibraryIcon name="info" size={16} />
          <span>Java</span>
        </dt>
        <dd>Java {setupReport.javaMajor}</dd>
      </div>
    {/if}

    {#if gameReceipt}
      <div class="context-row">
        <dt>
          <LibraryIcon name="check" size={16} />
          <span>Verified files</span>
        </dt>
        <dd>{gameReceipt.uniqueFiles} · {formatByteSize(gameReceipt.totalBytes)}</dd>
      </div>
    {/if}

    {#if metrics?.playTimeLabel}
      <div class="context-row">
        <dt>
          <LibraryIcon name="clock" size={16} />
          <span>Play time</span>
        </dt>
        <dd>{metrics.playTimeLabel}</dd>
      </div>
    {/if}

    {#if metrics?.diskUsageLabel}
      <div class="context-row">
        <dt>
          <LibraryIcon name="drive" size={16} />
          <span>Disk usage</span>
        </dt>
        <dd>{metrics.diskUsageLabel}</dd>
      </div>
    {/if}
  </dl>

  <Button
    class="lib-secondary-btn"
    {disabled}
    onclick={onOpenSettings}
  >
    <LibraryIcon name={activeTab === 'Settings' ? 'arrow-left' : 'settings'} size={16} />
    <span>{buttonLabel}</span>
  </Button>

  {#if contextExtra}
    <div class="context-extra">
      {@render contextExtra()}
    </div>
  {/if}
</section>

<style>
  .lib-context {
    align-self: start;
    border-left: 1px solid var(--lib-line);
    padding-left: clamp(22px, 3cqw, 48px);
    min-width: 0;
  }

  .context-heading {
    margin: 0;
    font-size: 1.3571rem;
    letter-spacing: -0.45px;
    font-weight: 650;
    color: var(--lib-ink);
    overflow-wrap: anywhere;
  }

  .context-status {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 14px 0 20px;
    font-size: 0.9286rem;
    color: var(--lib-green);
    overflow-wrap: anywhere;
  }

  .context-status[data-tone='pending'] {
    color: var(--lib-soft);
  }

  .context-status[data-tone='attention'] {
    color: var(--lib-warn, #f5b971);
  }

  .context-status i {
    display: block;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: currentColor;
    flex: none;
  }

  .context-list {
    margin: 0 0 21px;
    font-size: 0.9286rem;
  }

  .context-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin: 14px 0;
  }

  .context-row dt {
    display: flex;
    align-items: center;
    gap: 9px;
    color: var(--lib-dim);
    flex: none;
  }

  .context-row dd {
    margin: 0;
    color: var(--lib-ink);
    text-align: right;
    overflow-wrap: anywhere;
  }

  .lib-context :global(.lib-secondary-btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    width: 100%;
    min-height: 2.5714rem;
    padding: 0.3571rem 0.8571rem;
    border-radius: 7px;
    border: 1px solid var(--lib-line);
    background: var(--lib-hover);
    color: var(--lib-ink);
    font: 550 0.9286rem/1 var(--lib-font);
    cursor: pointer;
    transition: background-color 120ms, border-color 120ms, scale 120ms;
  }

  .lib-context :global(.lib-secondary-btn:hover:not(:disabled)) {
    background: var(--lib-pressed);
    border-color: var(--lib-dim);
  }

  .lib-context :global(.lib-secondary-btn:active:not(:disabled)) {
    scale: 0.97;
  }

  .lib-context :global(.lib-secondary-btn:disabled) {
    opacity: 0.55;
    cursor: default;
  }

  .lib-context :global(.lib-secondary-btn:focus-visible) {
    outline: 2px solid var(--lib-green);
    outline-offset: 2px;
  }

  .context-extra {
    margin-top: 14px;
  }

  @container (max-width: 52.143rem) {
    .lib-context {
      border-left: 0;
      padding-left: 0;
    }

    .context-list {
      display: grid;
      grid-template-columns: 1fr 1fr;
      column-gap: 30px;
    }

    .context-row {
      margin: 6px 0;
    }

    .context-status {
      margin-bottom: 10px;
    }
  }

  @container (max-width: 32.8572rem) {
    .context-list {
      display: block;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .lib-context :global(.lib-secondary-btn) {
      transition: none;
    }
    .lib-context :global(.lib-secondary-btn:active:not(:disabled)) {
      scale: 1;
    }
  }

  @media (forced-colors: active) {
    .lib-context {
      border-left-color: CanvasText;
    }
    .lib-context :global(.lib-secondary-btn) {
      border-color: ButtonText;
    }
    .lib-context :global(.lib-secondary-btn:focus-visible) {
      outline-color: Highlight;
    }
  }
</style>
