<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { DropdownMenu } from 'bits-ui'
  import { Button } from '../controls'
  import LibraryIcon from './LibraryIcon.svelte'
  import {
    DEFAULT_UNAVAILABLE_REASONS,
    profileSource,
    type LibraryHeroProps,
    type LibraryIconName
  } from './types'

  let {
    profile,
    world = null,
    server = null,
    resolvedTheme = 'dark',
    readiness,
    sceneryImageSrc = null,
    sceneryName = null,
    sceneryOptions,
    selectedSceneryId = null,
    sceneryUnavailableReason = DEFAULT_UNAVAILABLE_REASONS.sceneryPicker,
    pinned = false,
    pinUnavailableReason = DEFAULT_UNAVAILABLE_REASONS.pinning,
    disabled = false,
    primaryDisabled: primaryDisabledProp,
    overflowActions = [],
    onPrimaryAction,
    onTogglePin,
    onSelectScenery,
    onOpenCredits,
    onEditProfile,
    onOpenGameFolder,
    heroActions
  }: LibraryHeroProps = $props()

  let headingEl = $state<HTMLHeadingElement | undefined>(undefined)
  let actionsTriggerEl = $state<HTMLElement | null>(null)
  let failedScenerySrc = $state<string | null>(null)

  let showBackdrop = $derived(
    !!sceneryImageSrc && failedScenerySrc !== sceneryImageSrc
  )
  let targetTitle = $derived(server?.name ?? world?.name ?? profile.name)
  let confirmedContinue = $derived(
    !!(world?.confirmedLastVisit || server?.confirmedLastVisit)
  )

  let eyebrow = $derived.by((): { icon: LibraryIconName; label: string } => {
    if (confirmedContinue) return { icon: 'history', label: 'Continue playing' }
    if (server) return { icon: 'server', label: 'Saved server' }
    if (world) return { icon: 'globe', label: 'Local world' }
    return { icon: 'box', label: 'Instance' }
  })

  let metaPrimary = $derived(
    server || world ? profile.name : profileSource(profile)
  )
  let metaDetail = $derived.by(() => {
    if (world) {
      const parts: string[] = []
      if (world.backingLabel) parts.push(world.backingLabel)
      if (world.directory && world.directory !== world.name) {
        parts.push(`Folder: ${world.directory}`)
      }
      if (world.gameMode) parts.push(world.gameMode)
      parts.push(`Minecraft ${profile.version}`)
      return parts.join(' · ')
    }
    if (server?.address) {
      return `${server.address} · Minecraft ${profile.version}`
    }
    return `Minecraft ${profile.version}`
  })

  let scenerySelectable = $derived(
    !!(sceneryOptions && sceneryOptions.length > 0 && onSelectScenery)
  )
  let activeSceneryLabel = $derived.by(() => {
    if (sceneryName) return sceneryName
    const match = sceneryOptions?.find((option) => option.id === selectedSceneryId)
    if (match) return match.name
    return showBackdrop ? 'Scenery' : 'Neutral backdrop'
  })

  let primaryDisabled = $derived(
    (primaryDisabledProp ?? disabled) || readiness.primaryDisabled || !onPrimaryAction
  )

  let hintId = $derived(`lib-hero-hint-${profile.id}`)

  export function focusHeading() {
    headingEl?.focus()
  }

  export function getHeading(): HTMLHeadingElement | undefined {
    return headingEl
  }
</script>

<section class="lib-hero" class:has-scenery={showBackdrop} aria-label="Selected destination">
  {#if showBackdrop && sceneryImageSrc}
    <img
      class="hero-scenery"
      src={sceneryImageSrc}
      alt=""
      aria-hidden="true"
      draggable="false"
      decoding="async"
      onerror={() => {
        failedScenerySrc = sceneryImageSrc
      }}
    />
  {/if}
  <div class="hero-scrim" aria-hidden="true"></div>

  <div class="hero-caption">
    <div class="hero-eyebrow">
      <LibraryIcon name={eyebrow.icon} size={16} />
      <span>{eyebrow.label}</span>
    </div>

    <h1 class="hero-title" tabindex="-1" bind:this={headingEl}>
      {targetTitle}
    </h1>

    <div class="hero-meta">
      <span>{metaPrimary}</span>
      <i aria-hidden="true"></i>
      <span>{metaDetail}</span>
    </div>

    <div class="hero-commands">
      <Button
        class="lib-hero-play"
        disabled={primaryDisabled}
        aria-describedby={hintId}
        onclick={(event: MouseEvent) => onPrimaryAction?.(event.currentTarget as HTMLElement)}
      >
        <LibraryIcon
          name={readiness.primaryActionLabel === 'Preparing…' ? 'refresh' : 'play'}
          size={16}
          filled={readiness.primaryActionLabel !== 'Preparing…'}
        />
        <span>{readiness.primaryActionLabel}</span>
      </Button>

      {#if heroActions}
        {@render heroActions()}
      {/if}

      {#if !server}
        <button
          type="button"
          class="hero-glass-btn"
          aria-label={onTogglePin
            ? pinned
              ? `Unpin ${targetTitle}`
              : `Pin ${targetTitle}`
            : `Pin unavailable: ${pinUnavailableReason}`}
          title={onTogglePin
            ? pinned
              ? 'Unpin'
              : 'Pin'
            : pinUnavailableReason}
          aria-pressed={onTogglePin ? pinned : undefined}
          disabled={!onTogglePin || disabled}
          onclick={() => onTogglePin?.()}
        >
          <LibraryIcon name="pin" size={17} filled={pinned} />
        </button>
      {/if}

      <DropdownMenu.Root>
        <DropdownMenu.Trigger
          bind:ref={actionsTriggerEl}
          aria-label={`Actions for ${targetTitle}`}
          class="hero-glass-btn"
        >
          <LibraryIcon name="ellipsis" size={17} />
        </DropdownMenu.Trigger>
        <DropdownMenu.Portal>
          <DropdownMenu.Content
            class="lib-popup"
            data-library-theme={resolvedTheme}
            align="start"
            sideOffset={6}
            collisionPadding={8}
          >
            <DropdownMenu.Item
              class="lib-popup-item"
              disabled={!onEditProfile || disabled}
              onSelect={() => onEditProfile?.('edit', profile, actionsTriggerEl)}
            >
              <LibraryIcon name="edit" size={15} />
              <span class="lib-popup-copy">
                <span>Edit profile…</span>
                {#if !onEditProfile}
                  <small>Editing is unavailable right now.</small>
                {/if}
              </span>
            </DropdownMenu.Item>

            <DropdownMenu.Item
              class="lib-popup-item"
              disabled={!onEditProfile || disabled || !!profile.importedPack}
              onSelect={() => onEditProfile?.('clone', profile, actionsTriggerEl)}
            >
              <LibraryIcon name="copy" size={15} />
              <span class="lib-popup-copy">
                <span>Clone profile…</span>
                {#if profile.importedPack}
                  <small>{DEFAULT_UNAVAILABLE_REASONS.importedClone}</small>
                {:else if !onEditProfile}
                  <small>Cloning is unavailable right now.</small>
                {/if}
              </span>
            </DropdownMenu.Item>

            <DropdownMenu.Item
              class="lib-popup-item"
              disabled={!onOpenGameFolder || disabled}
              onSelect={() => onOpenGameFolder?.(profile)}
            >
              <LibraryIcon name="folder" size={15} />
              <span class="lib-popup-copy">
                <span>Open game folder</span>
                {#if !onOpenGameFolder}
                  <small>Opening the game folder is unavailable right now.</small>
                {/if}
              </span>
            </DropdownMenu.Item>

            {#if overflowActions.length > 0}
              <DropdownMenu.Separator class="lib-popup-sep" />
              {#each overflowActions as action (action.id)}
                <DropdownMenu.Item
                  class="lib-popup-item"
                  disabled={disabled || !!action.disabled || !!action.unavailableReason || !action.onSelect}
                  onSelect={() => action.onSelect?.()}
                >
                  {#if action.icon}
                    <LibraryIcon name={action.icon} size={15} />
                  {/if}
                  <span class="lib-popup-copy">
                    <span>{action.label}</span>
                    {#if action.unavailableReason}
                      <small>{action.unavailableReason}</small>
                    {/if}
                  </span>
                </DropdownMenu.Item>
              {/each}
            {/if}
          </DropdownMenu.Content>
        </DropdownMenu.Portal>
      </DropdownMenu.Root>
    </div>

    <p id={hintId} class="hero-readiness-hint">
      {readiness.primaryHint}
    </p>
  </div>

  {#if scenerySelectable && sceneryOptions}
    <DropdownMenu.Root>
      <DropdownMenu.Trigger
        class="hero-scene-btn"
        aria-label={`Choose scenery (${activeSceneryLabel})`}
        title={`Choose scenery (${activeSceneryLabel})`}
      >
        <LibraryIcon name="image" size={14} />
        <span class="hero-scene-label">{activeSceneryLabel}</span>
        <LibraryIcon name="chevron-down" size={14} />
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          class="lib-popup lib-scenery-menu"
          data-library-theme={resolvedTheme}
          align="end"
          sideOffset={6}
          collisionPadding={8}
        >
          <DropdownMenu.Group>
            <DropdownMenu.GroupHeading class="lib-popup-heading">
              Scenery
            </DropdownMenu.GroupHeading>
            <DropdownMenu.Item
              class="lib-popup-item"
              onSelect={() => onSelectScenery?.(null)}
            >
              <span class="lib-popup-check" aria-hidden="true">
                {#if !selectedSceneryId}
                  <LibraryIcon name="check" size={14} />
                {/if}
              </span>
              <span class="lib-popup-copy">
                <span>Neutral backdrop</span>
              </span>
            </DropdownMenu.Item>
            {#each sceneryOptions as option (option.id)}
              <DropdownMenu.Item
                class="lib-popup-item"
                onSelect={() => onSelectScenery?.(option.id)}
              >
                <span class="lib-popup-check" aria-hidden="true">
                  {#if selectedSceneryId === option.id}
                    <LibraryIcon name="check" size={14} />
                  {/if}
                </span>
                <span class="lib-popup-copy">
                  <span>{option.name}</span>
                  {#if option.credit}
                    <small>{option.credit}</small>
                  {/if}
                </span>
              </DropdownMenu.Item>
            {/each}
          </DropdownMenu.Group>

          {#if onOpenCredits}
            <DropdownMenu.Separator class="lib-popup-sep" />
            <DropdownMenu.Item class="lib-popup-item" onSelect={onOpenCredits}>
              <LibraryIcon name="info" size={14} />
              <span class="lib-popup-copy">
                <span>Artwork credits</span>
              </span>
            </DropdownMenu.Item>
          {/if}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  {:else}
    <button
      type="button"
      class="hero-scene-btn"
      disabled
      title={sceneryUnavailableReason}
      aria-label={`Scenery unavailable: ${sceneryUnavailableReason}`}
    >
      <LibraryIcon name="image" size={14} />
      <span class="hero-scene-label">{activeSceneryLabel}</span>
    </button>
  {/if}
</section>

<style>
  .lib-hero {
    position: relative;
    isolation: isolate;
    display: flex;
    align-items: center;
    min-height: clamp(232px, 34vh, 346px);
    background: linear-gradient(135deg, #242b32 0%, #171c22 58%, #121519 100%);
    border-radius: 14px;
    outline: 1px solid var(--lib-image-line);
    outline-offset: -1px;
    overflow: hidden;
    color: #ffffff;
  }

  .hero-scenery {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    object-position: 50% 22%;
    z-index: -2;
    pointer-events: none;
    user-select: none;
  }

  .hero-scrim {
    position: absolute;
    inset: 0;
    z-index: -1;
    pointer-events: none;
    background:
      linear-gradient(90deg, #0a0e14e8, #0a0e1499 33%, transparent 72%),
      linear-gradient(0deg, #100f1644, transparent 55%);
  }

  .hero-caption {
    padding: 28px clamp(22px, 3.2cqw, 50px);
    max-width: 87%;
    min-width: 0;
  }

  .hero-eyebrow {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 0.9286rem;
    font-weight: 500;
    color: #f5f5f5;
  }

  .hero-title {
    font-size: clamp(2.4286rem, 4.6cqw, 4.1429rem);
    line-height: 1.1;
    letter-spacing: -0.045em;
    font-weight: 700;
    margin: 9px 0 8px;
    color: #ffffff;
    overflow-wrap: anywhere;
  }

  .hero-title:focus {
    outline: 0;
  }

  .hero-title:focus-visible {
    outline: 2px solid #84eaba;
    outline-offset: 4px;
    border-radius: 6px;
  }

  .hero-meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    font-size: 1rem;
    color: #f3f3f5;
    overflow-wrap: anywhere;
  }

  .hero-meta i {
    display: block;
    width: 3px;
    height: 3px;
    border-radius: 50%;
    background: currentColor;
    flex: none;
  }

  .hero-commands {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 24px;
  }

  .hero-commands :global(.lib-hero-play) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    min-height: 2.8571rem;
    min-width: 8.5714rem;
    padding: 0.3571rem 1.2857rem;
    border: 0;
    border-radius: 8px;
    background: #99efbf;
    color: #102919;
    font: 700 1.0714rem/1 var(--lib-font);
    cursor: pointer;
    transition: background-color 120ms, scale 120ms;
  }

  .hero-commands :global(.lib-hero-play:hover:not(:disabled)) {
    background: #b7ffd6;
  }

  .hero-commands :global(.lib-hero-play:active:not(:disabled)) {
    scale: 0.96;
  }

  .hero-commands :global(.lib-hero-play:disabled) {
    opacity: 0.58;
    cursor: default;
  }

  .hero-commands :global(.lib-hero-play:focus-visible) {
    outline: 2px solid #ffffff;
    outline-offset: 2px;
  }

  .hero-commands :global(.hero-glass-btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 2.8571rem;
    width: 2.8571rem;
    padding: 0;
    border-radius: 8px;
    background: #17191d99;
    border: 1px solid #ffffff36;
    color: #ffffff;
    backdrop-filter: blur(12px);
    cursor: pointer;
    flex: none;
    transition: background-color 120ms, color 120ms, scale 120ms;
  }

  .hero-commands :global(.hero-glass-btn:hover:not(:disabled)) {
    background: #ffffff38;
  }

  .hero-commands :global(.hero-glass-btn:active:not(:disabled)) {
    scale: 0.96;
  }

  .hero-commands :global(.hero-glass-btn[aria-pressed='true']) {
    color: #99efbf;
  }

  .hero-commands :global(.hero-glass-btn:disabled) {
    opacity: 0.48;
    cursor: default;
  }

  .hero-commands :global(.hero-glass-btn:focus-visible) {
    outline: 2px solid #84eaba;
    outline-offset: 2px;
  }

  .hero-readiness-hint {
    margin: 10px 0 0;
    font-size: 0.8929rem;
    color: #e2e6ea;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  .lib-hero :global(.hero-scene-btn) {
    position: absolute;
    bottom: 14px;
    right: 14px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    padding: 7px 10px;
    border: 1px solid #ffffff26;
    border-radius: 7px;
    background: #101416b8;
    color: #ffffff;
    backdrop-filter: blur(10px);
    font: 500 0.8571rem/1 var(--lib-font);
    cursor: pointer;
    transition: background-color 120ms, scale 120ms;
  }

  .lib-hero :global(.hero-scene-btn:hover:not(:disabled)) {
    background: #101416ef;
  }

  .lib-hero :global(.hero-scene-btn:active:not(:disabled)) {
    scale: 0.96;
  }

  .lib-hero :global(.hero-scene-btn:disabled) {
    opacity: 0.72;
    cursor: default;
  }

  .lib-hero :global(.hero-scene-btn:focus-visible) {
    outline: 2px solid #84eaba;
    outline-offset: 2px;
  }

  @container (max-width: 52.143rem) {
    .hero-scene-label {
      display: none;
    }
  }

  @container (max-width: 32.8572rem) {
    .lib-hero :global(.hero-scene-btn) {
      top: 12px;
      bottom: auto;
      right: 10px;
    }

    .hero-caption {
      max-width: 100%;
      padding: 22px 16px;
    }

    .hero-meta {
      font-size: 0.8571rem;
      gap: 6px;
    }

    .hero-scrim {
      background: linear-gradient(90deg, #0a0e14d9, #0a0e1444);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .hero-commands :global(.lib-hero-play),
    .hero-commands :global(.hero-glass-btn),
    .lib-hero :global(.hero-scene-btn) {
      transition: none;
    }
    .hero-commands :global(.lib-hero-play:active:not(:disabled)),
    .hero-commands :global(.hero-glass-btn:active:not(:disabled)),
    .lib-hero :global(.hero-scene-btn:active:not(:disabled)) {
      scale: 1;
    }
  }

  @media (forced-colors: active) {
    .lib-hero {
      outline-color: CanvasText;
    }
    .hero-commands :global(.lib-hero-play),
    .hero-commands :global(.hero-glass-btn),
    .lib-hero :global(.hero-scene-btn) {
      border: 1px solid ButtonText;
    }
    .hero-commands :global(.lib-hero-play:focus-visible),
    .hero-commands :global(.hero-glass-btn:focus-visible),
    .lib-hero :global(.hero-scene-btn:focus-visible) {
      outline-color: Highlight;
    }
  }
</style>
