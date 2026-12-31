<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { DropdownMenu, Menubar } from 'bits-ui'
  import ShellIcon from './ShellIcon.svelte'
  import {
    SHELL_APPEARANCE_OPTIONS,
    formatShortcut,
    isThemePreference,
    type ShellMenuCommand,
    type ThemePreference,
    type TitlebarMenuProps
  } from './types'

  let {
    variant = 'menu',
    platform = 'windows',
    theme = 'system',
    resolvedTheme = 'dark',
    availability = {},
    disabled = false,
    menuLabel = 'Menu',
    open = $bindable(false),
    activeMenu = $bindable(''),
    onOpenChange,
    onActiveMenuChange,
    onNewProfile,
    onImportPack,
    onFocusSearch,
    onShowActivity,
    onThemeChange,
    onCloseWindow,
    onCommand
  }: TitlebarMenuProps = $props()

  let compactTrigger = $state<HTMLElement | null>(null)
  let fileTrigger = $state<HTMLElement | null>(null)

  let allBlocked = $derived(disabled || !!availability.allDisabled)
  let newDisabled = $derived(allBlocked || !!availability.newProfileDisabled)
  let importDisabled = $derived(allBlocked || !!availability.importPackDisabled)
  let searchDisabled = $derived(allBlocked || !!availability.focusSearchDisabled)
  let activityDisabled = $derived(allBlocked || !!availability.showActivityDisabled)
  let themeDisabled = $derived(allBlocked || !!availability.themeDisabled)
  let closeDisabled = $derived(allBlocked || !!availability.closeDisabled)

  let activeAppearanceLabel = $derived(
    SHELL_APPEARANCE_OPTIONS.find((option) => option.value === theme)?.label ?? 'Use system setting'
  )

  function handleOpenChange(next: boolean) {
    open = next
    onOpenChange?.(next)
  }

  function handleActiveMenuChange(next: string) {
    activeMenu = next
    onActiveMenuChange?.(next)
  }

  function triggerOpener(source: 'compact' | 'file'): HTMLElement | null {
    return source === 'file' ? fileTrigger : compactTrigger
  }

  function runCommand(command: ShellMenuCommand, source: 'compact' | 'file' = 'compact') {
    const opener = triggerOpener(source)
    if (command === 'new-profile') {
      if (newDisabled) return
      onNewProfile?.(opener)
    } else if (command === 'import-pack') {
      if (importDisabled) return
      onImportPack?.(opener)
    } else if (command === 'focus-search') {
      if (searchDisabled) return
      onFocusSearch?.()
    } else if (command === 'show-activity') {
      if (activityDisabled) return
      onShowActivity?.()
    } else if (command === 'close-window') {
      if (closeDisabled) return
      onCloseWindow?.()
    }
    onCommand?.(command)
  }

  function handleThemeSelect(value: string) {
    if (themeDisabled || !isThemePreference(value)) return
    const next: ThemePreference = value
    onThemeChange?.(next)
    onCommand?.(`theme-${next}`)
  }
</script>

{#if variant === 'menubar'}
  <Menubar.Root
    value={activeMenu}
    onValueChange={handleActiveMenuChange}
    loop={true}
    class="carbon-shell-menubar"
    aria-label="Application menu"
    data-no-drag=""
  >
    <Menubar.Menu value="file">
      <Menubar.Trigger
        bind:ref={fileTrigger}
        disabled={allBlocked}
        class="carbon-shell-menu-trigger"
        data-no-drag=""
      >
        <span>File</span>
      </Menubar.Trigger>
      <Menubar.Portal>
        <Menubar.Content
          class="carbon-shell-menu"
          data-shell-theme={resolvedTheme}
          align="start"
          sideOffset={6}
          collisionPadding={8}
          loop={true}
        >
          <Menubar.Item
            class="carbon-shell-menu-item"
            disabled={newDisabled}
            textValue="New vanilla instance"
            onSelect={() => runCommand('new-profile', 'file')}
          >
            <ShellIcon name="plus" size={15} />
            <span class="carbon-shell-menu-label">New vanilla instance…</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('new-profile', platform)}</kbd>
          </Menubar.Item>
          <Menubar.Item
            class="carbon-shell-menu-item"
            disabled={importDisabled}
            textValue="Import pack"
            onSelect={() => runCommand('import-pack', 'file')}
          >
            <ShellIcon name="import" size={15} />
            <span class="carbon-shell-menu-label">Import pack…</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('import-pack', platform)}</kbd>
          </Menubar.Item>
          <Menubar.Separator class="carbon-shell-menu-separator" />
          <Menubar.Item
            class="carbon-shell-menu-item"
            disabled={closeDisabled}
            textValue="Close window"
            onSelect={() => runCommand('close-window', 'file')}
          >
            <ShellIcon name="close" size={12} />
            <span class="carbon-shell-menu-label">Close window</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('close-window', platform)}</kbd>
          </Menubar.Item>
        </Menubar.Content>
      </Menubar.Portal>
    </Menubar.Menu>

    <Menubar.Menu value="view">
      <Menubar.Trigger disabled={allBlocked} class="carbon-shell-menu-trigger" data-no-drag="">
        <span>View</span>
      </Menubar.Trigger>
      <Menubar.Portal>
        <Menubar.Content
          class="carbon-shell-menu"
          data-shell-theme={resolvedTheme}
          align="start"
          sideOffset={6}
          collisionPadding={8}
          loop={true}
        >
          <Menubar.Item
            class="carbon-shell-menu-item"
            disabled={searchDisabled}
            textValue="Find instance"
            onSelect={() => runCommand('focus-search')}
          >
            <ShellIcon name="search" size={15} />
            <span class="carbon-shell-menu-label">Find instance</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('focus-search', platform)}</kbd>
          </Menubar.Item>
          <Menubar.Item
            class="carbon-shell-menu-item"
            disabled={activityDisabled}
            textValue="View activity"
            onSelect={() => runCommand('show-activity')}
          >
            <ShellIcon name="activity" size={15} />
            <span class="carbon-shell-menu-label">View activity</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('show-activity', platform)}</kbd>
          </Menubar.Item>
          <Menubar.Separator class="carbon-shell-menu-separator" />
          <Menubar.Sub>
            <Menubar.SubTrigger
              class="carbon-shell-menu-item"
              disabled={themeDisabled}
              textValue="Appearance"
            >
              <ShellIcon name="appearance" size={15} />
              <span class="carbon-shell-menu-label">Appearance</span>
              <span class="carbon-shell-menu-hint">{activeAppearanceLabel}</span>
              <ShellIcon name="chevron-right" size={14} />
            </Menubar.SubTrigger>
            <Menubar.Portal>
              <Menubar.SubContent
                class="carbon-shell-menu"
                data-shell-theme={resolvedTheme}
                sideOffset={6}
                collisionPadding={8}
                loop={true}
              >
                <Menubar.RadioGroup value={theme} onValueChange={handleThemeSelect}>
                  {#each SHELL_APPEARANCE_OPTIONS as option (option.value)}
                    <Menubar.RadioItem
                      value={option.value}
                      disabled={themeDisabled}
                      textValue={option.label}
                      class="carbon-shell-menu-item"
                    >
                      {#snippet children({ checked })}
                        <span class="carbon-shell-menu-check" aria-hidden="true">
                          {#if checked}
                            <ShellIcon name="check" size={14} />
                          {/if}
                        </span>
                        <span class="carbon-shell-menu-label">{option.label}</span>
                      {/snippet}
                    </Menubar.RadioItem>
                  {/each}
                </Menubar.RadioGroup>
              </Menubar.SubContent>
            </Menubar.Portal>
          </Menubar.Sub>
        </Menubar.Content>
      </Menubar.Portal>
    </Menubar.Menu>
  </Menubar.Root>
{:else}
  <DropdownMenu.Root {open} onOpenChange={handleOpenChange}>
    <DropdownMenu.Trigger
      bind:ref={compactTrigger}
      disabled={allBlocked}
      aria-label={menuLabel}
      class="carbon-shell-menu-trigger compact"
      data-no-drag=""
    >
      <ShellIcon name="menu" size={15} />
      <span class="carbon-shell-menu-trigger-text">{menuLabel}</span>
      <ShellIcon name="chevron-down" size={13} />
    </DropdownMenu.Trigger>
    <DropdownMenu.Portal>
      <DropdownMenu.Content
        class="carbon-shell-menu"
        data-shell-theme={resolvedTheme}
        align="start"
        sideOffset={6}
        collisionPadding={8}
        loop={true}
      >
        <DropdownMenu.Group>
          <DropdownMenu.GroupHeading class="carbon-shell-menu-heading">File</DropdownMenu.GroupHeading>
          <DropdownMenu.Item
            class="carbon-shell-menu-item"
            disabled={newDisabled}
            textValue="New vanilla instance"
            onSelect={() => runCommand('new-profile', 'compact')}
          >
            <ShellIcon name="plus" size={15} />
            <span class="carbon-shell-menu-label">New vanilla instance…</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('new-profile', platform)}</kbd>
          </DropdownMenu.Item>
          <DropdownMenu.Item
            class="carbon-shell-menu-item"
            disabled={importDisabled}
            textValue="Import pack"
            onSelect={() => runCommand('import-pack', 'compact')}
          >
            <ShellIcon name="import" size={15} />
            <span class="carbon-shell-menu-label">Import pack…</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('import-pack', platform)}</kbd>
          </DropdownMenu.Item>
        </DropdownMenu.Group>

        <DropdownMenu.Separator class="carbon-shell-menu-separator" />

        <DropdownMenu.Group>
          <DropdownMenu.GroupHeading class="carbon-shell-menu-heading">View</DropdownMenu.GroupHeading>
          <DropdownMenu.Item
            class="carbon-shell-menu-item"
            disabled={searchDisabled}
            textValue="Find instance"
            onSelect={() => runCommand('focus-search')}
          >
            <ShellIcon name="search" size={15} />
            <span class="carbon-shell-menu-label">Find instance</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('focus-search', platform)}</kbd>
          </DropdownMenu.Item>
          <DropdownMenu.Item
            class="carbon-shell-menu-item"
            disabled={activityDisabled}
            textValue="View activity"
            onSelect={() => runCommand('show-activity')}
          >
            <ShellIcon name="activity" size={15} />
            <span class="carbon-shell-menu-label">View activity</span>
            <kbd class="carbon-shell-menu-kbd">{formatShortcut('show-activity', platform)}</kbd>
          </DropdownMenu.Item>
          <DropdownMenu.Sub>
            <DropdownMenu.SubTrigger
              class="carbon-shell-menu-item"
              disabled={themeDisabled}
              textValue="Appearance"
            >
              <ShellIcon name="appearance" size={15} />
              <span class="carbon-shell-menu-label">Appearance</span>
              <span class="carbon-shell-menu-hint">{activeAppearanceLabel}</span>
              <ShellIcon name="chevron-right" size={14} />
            </DropdownMenu.SubTrigger>
            <DropdownMenu.Portal>
              <DropdownMenu.SubContent
                class="carbon-shell-menu"
                data-shell-theme={resolvedTheme}
                sideOffset={6}
                collisionPadding={8}
                loop={true}
              >
                <DropdownMenu.RadioGroup value={theme} onValueChange={handleThemeSelect}>
                  {#each SHELL_APPEARANCE_OPTIONS as option (option.value)}
                    <DropdownMenu.RadioItem
                      value={option.value}
                      disabled={themeDisabled}
                      textValue={option.label}
                      class="carbon-shell-menu-item"
                    >
                      {#snippet children({ checked })}
                        <span class="carbon-shell-menu-check" aria-hidden="true">
                          {#if checked}
                            <ShellIcon name="check" size={14} />
                          {/if}
                        </span>
                        <span class="carbon-shell-menu-label">{option.label}</span>
                      {/snippet}
                    </DropdownMenu.RadioItem>
                  {/each}
                </DropdownMenu.RadioGroup>
              </DropdownMenu.SubContent>
            </DropdownMenu.Portal>
          </DropdownMenu.Sub>
        </DropdownMenu.Group>

        <DropdownMenu.Separator class="carbon-shell-menu-separator" />

        <DropdownMenu.Item
          class="carbon-shell-menu-item"
          disabled={closeDisabled}
          textValue="Close window"
          onSelect={() => runCommand('close-window', 'compact')}
        >
          <ShellIcon name="close" size={12} />
          <span class="carbon-shell-menu-label">Close window</span>
          <kbd class="carbon-shell-menu-kbd">{formatShortcut('close-window', platform)}</kbd>
        </DropdownMenu.Item>
      </DropdownMenu.Content>
    </DropdownMenu.Portal>
  </DropdownMenu.Root>
{/if}

<style>
  :global(.carbon-shell-menubar) {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    flex: none;
  }

  :global(.carbon-shell-menu-trigger) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: 30px;
    padding: 0 9px;
    border: 1px solid transparent;
    border-radius: 7px;
    background: transparent;
    color: var(--shell-soft, #c5c9ce);
    font: 550 13px/1 var(--shell-font, "Segoe UI Variable", "Segoe UI", system-ui, sans-serif);
    letter-spacing: 0;
    cursor: pointer;
    user-select: none;
    white-space: nowrap;
    flex: none;
    transition: background-color 120ms, color 120ms, border-color 120ms;
  }

  :global(.carbon-shell-menu-trigger:hover:not(:disabled)),
  :global(.carbon-shell-menu-trigger[data-state='open']) {
    background-color: var(--shell-hover, #24272b);
    color: var(--shell-ink, #f4f5f6);
  }

  :global(.carbon-shell-menu-trigger[data-state='open']) {
    border-color: var(--shell-line, #303338);
  }

  :global(.carbon-shell-menu-trigger:disabled) {
    opacity: 0.55;
    cursor: default;
  }

  :global(.carbon-shell-menu-trigger:focus-visible) {
    outline: 2px solid var(--shell-accent, #84eaba);
    outline-offset: 1px;
  }

  /* Portaled popup inherits exact approved Library study surface tokens. */
  :global(.carbon-shell-menu) {
    --menu-panel: #191b1e;
    --menu-line: #303338;
    --menu-ink: #f4f5f6;
    --menu-dim: #a4a9b0;
    --menu-soft: #c5c9ce;
    --menu-hover: #24272b;
    --menu-accent: #84eaba;
    --menu-mark: #21352f;
    color-scheme: dark;
    z-index: 40;
    min-width: 224px;
    max-width: min(300px, calc(100vw - 16px));
    padding: 5px;
    border: 1px solid var(--menu-line);
    border-radius: 12px;
    background: var(--menu-panel);
    color: var(--menu-ink);
    box-shadow: 0 14px 50px #0004;
    font: 13px/1.35 "Segoe UI Variable", "Segoe UI", system-ui, sans-serif;
    outline: none;
  }

  :global(.carbon-shell-menu[data-shell-theme='light']) {
    --menu-panel: #f5f6f7;
    --menu-line: #dcdfe3;
    --menu-ink: #212325;
    --menu-dim: #595f66;
    --menu-soft: #44484e;
    --menu-hover: #e9ebee;
    --menu-accent: #096949;
    --menu-mark: #d9efe7;
    color-scheme: light;
  }

  :global(.carbon-shell-menu-heading) {
    padding: 6px 10px 4px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--menu-dim);
    user-select: none;
  }

  :global(.carbon-shell-menu-item) {
    display: flex;
    align-items: center;
    gap: 9px;
    min-height: 32px;
    padding: 6px 10px;
    border-radius: 7px;
    color: var(--menu-ink);
    font-size: 13px;
    cursor: pointer;
    user-select: none;
    outline: none;
    transition: background-color 100ms, color 100ms;
  }

  :global(.carbon-shell-menu-item[data-highlighted]) {
    background-color: var(--menu-hover);
  }

  :global(.carbon-shell-menu-item[data-disabled]) {
    opacity: 0.5;
    cursor: default;
    pointer-events: none;
  }

  :global(.carbon-shell-menu-item[data-state='checked']) {
    background-color: var(--menu-mark);
    color: var(--menu-ink);
  }

  :global(.carbon-shell-menu-label) {
    flex: 1 1 auto;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  :global(.carbon-shell-menu-hint) {
    font-size: 11px;
    color: var(--menu-dim);
    white-space: nowrap;
  }

  :global(.carbon-shell-menu-kbd) {
    flex: none;
    padding: 1px 5px;
    border: 1px solid var(--menu-line);
    border-radius: 4px;
    font: 11px/1.3 "Segoe UI Variable", "Segoe UI", system-ui, sans-serif;
    color: var(--menu-dim);
  }

  :global(.carbon-shell-menu-check) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 15px;
    height: 15px;
    flex: none;
    color: var(--menu-accent);
  }

  :global(.carbon-shell-menu-separator) {
    height: 1px;
    margin: 5px 6px;
    background: var(--menu-line);
  }

  @media (prefers-reduced-motion: reduce) {
    :global(.carbon-shell-menu-trigger),
    :global(.carbon-shell-menu-item) {
      transition: none;
    }
  }

  @media (forced-colors: active) {
    :global(.carbon-shell-menu-trigger) {
      border-color: ButtonBorder;
    }
    :global(.carbon-shell-menu-trigger:focus-visible) {
      outline-color: Highlight;
    }
    :global(.carbon-shell-menu) {
      border-color: CanvasText;
      box-shadow: none;
    }
    :global(.carbon-shell-menu-item[data-highlighted]) {
      background-color: Highlight;
      color: HighlightText;
    }
    :global(.carbon-shell-menu-item[data-state='checked']) {
      outline: 1px solid Highlight;
    }
  }
</style>
