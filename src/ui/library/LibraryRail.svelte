<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { Input } from 'flowbite-svelte'
  import { ContextMenu } from '../controls'
  import FolderManager from './FolderManager.svelte'
  import { memberKey, readFolders, worldMember, type FolderSnapshot, type Member, type Scope } from './folders'
  import LibraryIcon from './LibraryIcon.svelte'
  import {
    DEFAULT_UNAVAILABLE_REASONS,
    filterProfiles,
    filterWorlds,
    formatInstanceSubtitle,
    formatWorldSubtitle,
    groupRailItems,
    type LibraryMode,
    type LibraryRailProps,
    type LibraryWorldItem
  } from './types'
  import type { PersonalProfile } from '../../personal'

  let {
    mode,
    resolvedTheme = 'dark',
    profiles,
    worlds,
    selectedProfileId,
    selectedWorldId = null,
    query,
    loading = false,
    ready = true,
    disabled = false,
    failureMessage = '',
    sceneryImageSrc = null,
    instanceMetrics = {},
    worldsUnavailableReason = DEFAULT_UNAVAILABLE_REASONS.worlds,
    worldsLoading = false,
    worldsFailure = '',
    worldsScanNotice = '',
    modeIssueNotice = '',
    onModeChange,
    onRepairLibraryMode,
    onReloadWorlds,
    onQueryChange,
    onSelectProfile,
    onSelectWorld,
    onCreateProfile,
    onImportPack,
    onEditProfile,
    onOpenGameFolder,
    onTogglePin,
    onReload,
    railFooter
  }: LibraryRailProps = $props()

  let searchInput = $state<HTMLInputElement | undefined>(undefined)
  let navEl = $state<HTMLElement | undefined>(undefined)
  let failedScenerySrc = $state<string | null>(null)

  let profilesById = $derived(new Map(profiles.map((profile) => [profile.id, profile])))
  let worldsSupported = $derived(worlds !== undefined)
  let trimmedFilter = $derived(query.trim())
  let isFiltering = $derived(trimmedFilter.length > 0)

  let matchingProfiles = $derived(filterProfiles(profiles, query))
  let matchingWorlds = $derived(
    worlds !== undefined ? filterWorlds(worlds, profilesById, query) : []
  )

  let folders = $state<FolderSnapshot | null>(null)
  let folderError = $state(false)
  let generation = 0
  let collapsed = $state<Record<string, boolean>>({})
  let scope = $derived<Scope>(mode === 'Worlds' ? 'worlds' : 'instances')
  let scoped = $derived(folders?.folders.filter(folder => folder.scope === scope) ?? [])
  let items = $derived<{ member: Member; label: string }[]>(mode === 'Instances'
    ? profiles.map(p => ({ member: { kind: 'instance' as const, id: p.id }, label: p.name }))
    : (worlds ?? []).flatMap(world => {
        const member = worldMember(world)
        return member ? [{ member, label: world.name + ' / ' + (profilesById.get(world.profileId)?.name ?? world.profileId) }] : []
      }))

  function acceptFolders(value: FolderSnapshot) {
    generation++
    folders = value
    folderError = false
  }
  async function reloadFolders() {
    const request = ++generation
    try {
      const value = await readFolders()
      if (generation === request) acceptFolders(value)
    } catch {
      if (generation === request) {
        folders = null
        folderError = true
      }
    }
  }
  $effect(() => {
    if (ready && !loading && !worldsLoading) {
      // A rebuilt inventory can resolve a previously missing reference.
      void profiles
      void worlds
      void reloadFolders()
    }
    return () => { generation++ }
  })

  function grouped<T>(entries: T[], identify: (entry: T) => string | undefined) {
    const byKey = new Map(entries.map(entry => [identify(entry), entry]))
    const groups = scoped.map(folder => {
      const members: T[] = []
      for (const { member } of folder.members) {
        const key = memberKey(member)
        const entry = byKey.get(key)
        if (entry !== undefined) {
          members.push(entry)
          byKey.delete(key)
        }
      }
      return { id: folder.id, label: folder.label, icon: 'folder' as const, items: members }
    })
    const remaining = entries.filter(entry => byKey.has(identify(entry)))
    if (remaining.length) groups.push({ id: 'ungrouped', label: 'Ungrouped', icon: 'folder', items: remaining })
    return groups
  }

  function folderKey(event: KeyboardEvent, id: string) {
    const headings = Array.from(navEl?.querySelectorAll<HTMLButtonElement>('.folder-toggle') ?? [])
    const index = headings.indexOf(event.currentTarget as HTMLButtonElement)
    switch (event.key) {
      case 'ArrowLeft': collapsed[id] = true; break
      case 'ArrowRight': collapsed[id] = false; break
      case 'Home': headings[0]?.focus(); break
      case 'End': headings.at(-1)?.focus(); break
      case 'ArrowUp': headings[index - 1]?.focus(); break
      case 'ArrowDown': headings[index + 1]?.focus(); break
      default: return
    }
    event.preventDefault()
    event.stopPropagation()
  }

  let profileGroups = $derived(
    !isFiltering && scoped.length ? grouped(matchingProfiles, p => p.id) : groupRailItems(matchingProfiles, {
      mode: 'Instances',
      isFiltering,
      isPinned: (item) => !!instanceMetrics[item.id]?.pinned,
      isRecent: (item) => !!instanceMetrics[item.id]?.recent
    })
  )

  let worldGroups = $derived(
    !isFiltering && scoped.length ? grouped(matchingWorlds, world => {
      const member = worldMember(world)
      return member ? memberKey(member) : undefined
    }) : groupRailItems(matchingWorlds, {
      mode: 'Worlds',
      isFiltering,
      isPinned: (item) => !!item.pinned,
      isRecent: (item) => !!item.recent
    })
  )

  let activeProfile = $derived(
    profiles.find((profile) => profile.id === selectedProfileId) ?? null
  )
  let activeWorld = $derived(
    worlds?.find((world) => world.id === selectedWorldId) ?? null
  )

  let compactReturn = $derived.by(() => {
    if (isFiltering) return null
    if (mode === 'Worlds') {
      if (!worldsSupported || !activeWorld) return null
      const backing = profilesById.get(activeWorld.profileId)
      return {
        eyebrow: activeWorld.confirmedLastVisit ? 'Continue playing' : 'Selected world',
        title: activeWorld.name,
        subtitle: formatWorldSubtitle(activeWorld, backing),
        onSelect: () => onSelectWorld?.(activeWorld.id)
      }
    }
    if (activeProfile) {
      return {
        eyebrow: 'Selected instance',
        title: activeProfile.name,
        subtitle: formatInstanceSubtitle(activeProfile),
        onSelect: () => onSelectProfile(activeProfile.id)
      }
    }
    return null
  })

  let showCompactScenery = $derived(
    !!sceneryImageSrc && failedScenerySrc !== sceneryImageSrc
  )

  let statusState = $derived.by(() => {
    if (loading && profiles.length === 0) {
      return { kind: 'loading' as const, text: 'Opening library…' }
    }
    if (failureMessage && profiles.length === 0) {
      return { kind: 'error' as const, text: failureMessage }
    }
    if (mode === 'Worlds') {
      if (worldsLoading && !worldsSupported) {
        return { kind: 'loading' as const, text: 'Scanning local worlds…' }
      }
      if (worldsFailure && !worldsSupported) {
        return { kind: 'worlds-error' as const, text: worldsFailure }
      }
      if (!worldsSupported) {
        return { kind: 'worlds-unavailable' as const, text: worldsUnavailableReason }
      }
      if (isFiltering && matchingWorlds.length === 0) {
        return { kind: 'no-match' as const, text: 'No matching worlds' }
      }
      if ((worlds?.length ?? 0) === 0) {
        return { kind: 'empty' as const, text: 'No local worlds yet' }
      }
      return null
    }
    if (isFiltering && matchingProfiles.length === 0) {
      return { kind: 'no-match' as const, text: 'No matching instances' }
    }
    if (ready && profiles.length === 0) {
      return { kind: 'empty' as const, text: 'No local instances' }
    }
    return null
  })

  function handleSearchKeydown(event: KeyboardEvent) {
    if (event.key === 'Enter') {
      if (mode === 'Worlds' && worldsSupported && matchingWorlds.length > 0) {
        event.preventDefault()
        onSelectWorld?.(matchingWorlds[0].id)
      } else if (mode === 'Instances' && matchingProfiles.length > 0) {
        event.preventDefault()
        onSelectProfile(matchingProfiles[0].id)
      }
    } else if (event.key === 'Escape' && query) {
      event.preventDefault()
      event.stopPropagation()
      onQueryChange('')
      searchInput?.focus()
    }
  }

  function clearSearch() {
    onQueryChange('')
    searchInput?.focus()
  }

  function switchTab(next: LibraryMode) {
    if (next === mode) return
    onModeChange(next)
  }

  function itemBackingProfile(world: LibraryWorldItem): PersonalProfile | undefined {
    return profilesById.get(world.profileId)
  }

  export function focusSearch(selectText = false) {
    searchInput?.focus()
    if (selectText) searchInput?.select()
  }

  export function focusActiveEntry() {
    const active = navEl?.querySelector<HTMLElement>('[aria-current="true"]')
    const group = active?.closest('ul')
    if (group?.hidden) {
      group.previousElementSibling?.querySelector('button')?.focus()
      return
    }
    if (active) {
      active.focus()
      return
    }
    searchInput?.focus()
  }

  export function getScrollTop(): number {
    return navEl?.scrollTop ?? 0
  }

  export function setScrollTop(value: number) {
    if (navEl) navEl.scrollTop = value
  }
</script>

<aside class="lib-rail" aria-label="Library navigation">
  <div class="rail-switch" role="group" aria-label="Library mode">
    {#each ['Worlds', 'Instances'] as const as tab}
      <button
        type="button"
        class="switch-btn"
        aria-pressed={mode === tab}
        onclick={() => switchTab(tab)}
      >
        <LibraryIcon name={tab === 'Worlds' ? 'globe' : 'box'} size={15} />
        <span>{tab}</span>
      </button>
    {/each}
  </div>

  {#if modeIssueNotice}
    <div class="mode-notice">
      <LibraryIcon name="alert" size={14} />
      <div class="mode-notice-copy">
        <p>{modeIssueNotice}</p>
        {#if onRepairLibraryMode}
          <button
            type="button"
            class="mode-repair-btn"
            {disabled}
            onclick={() => onRepairLibraryMode(mode)}
          >
            Save {mode} as default
          </button>
        {/if}
      </div>
    </div>
  {/if}

  {#if mode === 'Worlds' && worldsSupported && worldsScanNotice}
    <div class="mode-notice">
      <LibraryIcon name="alert" size={14} />
      <div class="mode-notice-copy">
        <p>{worldsScanNotice}</p>
      </div>
    </div>
  {/if}

  <div class="folder-tools">
  <div class="rail-search">
    <span class="search-leading" aria-hidden="true">
      <LibraryIcon name="search" size={15} />
    </span>
    <Input
      bind:elementRef={searchInput}
      value={query}
      type="search"
      autocomplete="off"
      spellcheck={false}
      aria-label={mode === 'Worlds' ? 'Search worlds' : 'Search instances'}
      placeholder={mode === 'Worlds' ? 'Search worlds' : 'Search instances'}
      class="lib-search-input"
      oninput={(event: Event) =>
        onQueryChange((event.currentTarget as HTMLInputElement | null)?.value ?? '')}
      onkeydown={handleSearchKeydown}
    />
    {#if query}
      <button
        type="button"
        class="search-clear"
        aria-label="Clear search"
        title="Clear search"
        onclick={clearSearch}
      >
        <LibraryIcon name="x" size={14} />
      </button>
    {:else}
      <kbd class="search-kbd" aria-hidden="true">Ctrl F</kbd>
    {/if}
  </div>

    <FolderManager {scope} snapshot={folders} {items} {disabled} onChanged={acceptFolders} onReload={reloadFolders} />
  </div>
  {#if folderError}<button class="folder-retry" onclick={reloadFolders}>Folders unavailable. Retry</button>{/if}

  {#if compactReturn}
    <button
      type="button"
      class="compact-return"
      onclick={compactReturn.onSelect}
    >
      {#if showCompactScenery && sceneryImageSrc}
        <img
          class="compact-return-bg"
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
      <span class="compact-return-scrim" aria-hidden="true"></span>
      <span class="compact-return-copy">
        <small>{compactReturn.eyebrow}</small>
        <b>{compactReturn.title}</b>
        <span class="compact-return-sub">{compactReturn.subtitle}</span>
      </span>
      <span class="compact-return-chevron" aria-hidden="true">
        <LibraryIcon name="chevron-right" size={17} />
      </span>
    </button>
  {/if}

  <nav class="rail-list" aria-label="Library" bind:this={navEl}>
    {#if mode === 'Instances'}
      {#each profileGroups as group (group.id)}
        {@const groupHeadingId = `rail-group-instances-${group.id}`}
        <h3 id={groupHeadingId} class="rail-group-heading">
          {#if group.icon === 'folder'}
            <button class="folder-toggle" aria-expanded={!collapsed[group.id]}
              aria-controls={groupHeadingId + '-items'}
              onkeydown={(event) => folderKey(event, group.id)}
              onclick={() => collapsed[group.id] = !collapsed[group.id]}>
              <span aria-hidden="true">{collapsed[group.id] ? '\u25b8' : '\u25be'}</span>
              <LibraryIcon name="folder" size={14} />
              <span class="folder-label">{group.label}</span>
              <span aria-hidden="true">{group.items.length}</span>
            </button>
          {:else}
            <LibraryIcon name={group.icon} size={14} />
            <span>{group.label}</span>
          {/if}
        </h3>
        <ul id={groupHeadingId + '-items'} hidden={!!collapsed[group.id]} class="rail-group-list" aria-labelledby={groupHeadingId}>
        {#each group.items as profile (profile.id)}
          {@const metrics = instanceMetrics[profile.id]}
          {@const subtitle = formatInstanceSubtitle(profile)}
          <li class="rail-group-item">
          <ContextMenu.Root>
            <ContextMenu.Trigger class="rail-ctx-trigger">
              <button
                type="button"
                id={'instance-' + profile.id}
                class="rail-entry"
                aria-current={selectedProfileId === profile.id ? 'true' : undefined}
                title={`${profile.name} · ${subtitle}`}
                onclick={() => onSelectProfile(profile.id)}
              >
                {#if metrics?.iconSrc}
                  <img class="rail-sprite" src={metrics.iconSrc} alt="" draggable="false" />
                {:else}
                  <span class="rail-mark" aria-hidden="true">
                    <LibraryIcon name={profile.importedPack ? 'import' : 'box'} size={15} />
                  </span>
                {/if}
                <span class="rail-entry-text">
                  <b>{profile.name}</b>
                  <small>{subtitle}</small>
                </span>
              </button>
            </ContextMenu.Trigger>
            <ContextMenu.Portal>
              <ContextMenu.Content
                class="lib-popup"
                data-library-theme={resolvedTheme}
                collisionPadding={8}
              >
                <ContextMenu.Item
                  class="lib-popup-item"
                  disabled={!onTogglePin || disabled}
                  onSelect={() => onTogglePin?.('profile', profile.id)}
                >
                  <LibraryIcon name="pin" size={15} filled={!!metrics?.pinned} />
                  <span class="lib-popup-copy">
                    <span>{metrics?.pinned ? 'Unpin' : 'Pin'} {profile.name}</span>
                    {#if !onTogglePin}
                      <small>{DEFAULT_UNAVAILABLE_REASONS.pinning}</small>
                    {/if}
                  </span>
                </ContextMenu.Item>
                <ContextMenu.Item
                  class="lib-popup-item"
                  disabled={!onEditProfile || disabled}
                  onSelect={() => onEditProfile?.('edit', profile, document.getElementById('instance-' + profile.id))}
                >
                  <LibraryIcon name="edit" size={15} />
                  <span class="lib-popup-copy">
                    <span>Edit profile…</span>
                    {#if !onEditProfile}
                      <small>Editing is unavailable right now.</small>
                    {/if}
                  </span>
                </ContextMenu.Item>
                <ContextMenu.Item
                  class="lib-popup-item"
                  disabled={!onEditProfile || disabled || !!profile.importedPack}
                  onSelect={() => onEditProfile?.('clone', profile, document.getElementById('instance-' + profile.id))}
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
                </ContextMenu.Item>
                <ContextMenu.Item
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
                </ContextMenu.Item>
              </ContextMenu.Content>
            </ContextMenu.Portal>
          </ContextMenu.Root>
          </li>
        {/each}
        </ul>
      {/each}
    {:else if worldsSupported}
      {#each worldGroups as group (group.id)}
        {@const groupHeadingId = `rail-group-worlds-${group.id}`}
        <h3 id={groupHeadingId} class="rail-group-heading">
          {#if group.icon === 'folder'}
            <button class="folder-toggle" aria-expanded={!collapsed[group.id]}
              aria-controls={groupHeadingId + '-items'}
              onkeydown={(event) => folderKey(event, group.id)}
              onclick={() => collapsed[group.id] = !collapsed[group.id]}>
              <span aria-hidden="true">{collapsed[group.id] ? '\u25b8' : '\u25be'}</span>
              <LibraryIcon name="folder" size={14} />
              <span class="folder-label">{group.label}</span>
              <span aria-hidden="true">{group.items.length}</span>
            </button>
          {:else}
            <LibraryIcon name={group.icon} size={14} />
            <span>{group.label}</span>
          {/if}
        </h3>
        <ul id={groupHeadingId + '-items'} hidden={!!collapsed[group.id]} class="rail-group-list" aria-labelledby={groupHeadingId}>
        {#each group.items as world (world.id)}
          {@const backing = itemBackingProfile(world)}
          {@const subtitle = formatWorldSubtitle(world, backing)}
          <li class="rail-group-item">
          <ContextMenu.Root>
            <ContextMenu.Trigger class="rail-ctx-trigger">
              <button
                type="button"
                id={'world-' + world.id}
                class="rail-entry"
                aria-current={selectedWorldId === world.id ? 'true' : undefined}
                title={`${world.name} · ${subtitle}`}
                onclick={() => onSelectWorld?.(world.id)}
              >
                {#if world.iconSrc}
                  <img class="rail-sprite" src={world.iconSrc} alt="" draggable="false" />
                {:else}
                  <span class="rail-mark" aria-hidden="true">
                    <LibraryIcon name="globe" size={15} />
                  </span>
                {/if}
                <span class="rail-entry-text">
                  <b>{world.name}</b>
                  <small>{subtitle}</small>
                </span>
              </button>
            </ContextMenu.Trigger>
            <ContextMenu.Portal>
              <ContextMenu.Content
                class="lib-popup"
                data-library-theme={resolvedTheme}
                collisionPadding={8}
              >
                <ContextMenu.Item
                  class="lib-popup-item"
                  disabled={!onTogglePin || disabled}
                  onSelect={() => onTogglePin?.('world', world.id)}
                >
                  <LibraryIcon name="pin" size={15} filled={!!world.pinned} />
                  <span class="lib-popup-copy">
                    <span>{world.pinned ? 'Unpin' : 'Pin'} {world.name}</span>
                    {#if !onTogglePin}
                      <small>{DEFAULT_UNAVAILABLE_REASONS.pinning}</small>
                    {/if}
                  </span>
                </ContextMenu.Item>
                {#if backing}
                  <ContextMenu.Item
                    class="lib-popup-item"
                    disabled={disabled}
                    onSelect={() => {
                      onModeChange('Instances')
                      onSelectProfile(backing.id)
                    }}
                  >
                    <LibraryIcon name="box" size={15} />
                    <span class="lib-popup-copy">
                      <span>Open {backing.name}</span>
                    </span>
                  </ContextMenu.Item>
                  <ContextMenu.Item
                    class="lib-popup-item"
                    disabled={!onOpenGameFolder || disabled}
                    onSelect={() => onOpenGameFolder?.(backing)}
                  >
                    <LibraryIcon name="folder" size={15} />
                    <span class="lib-popup-copy">
                      <span>Open game folder</span>
                      {#if !onOpenGameFolder}
                        <small>Opening the game folder is unavailable right now.</small>
                      {/if}
                    </span>
                  </ContextMenu.Item>
                {/if}
              </ContextMenu.Content>
            </ContextMenu.Portal>
          </ContextMenu.Root>
          </li>
        {/each}
        </ul>
      {/each}
    {/if}

    {#if statusState}
      <div class="rail-empty" role="status" aria-live="polite">
        <p>{statusState.text}</p>
        {#if statusState.kind === 'no-match'}
          <button type="button" class="rail-inline-action" onclick={clearSearch}>
            Clear search
          </button>
        {:else if statusState.kind === 'worlds-error'}
          <div class="rail-empty-actions">
            {#if onReloadWorlds}
              <button
                type="button"
                class="rail-inline-action"
                disabled={worldsLoading}
                onclick={onReloadWorlds}
              >
                Reload worlds
              </button>
            {/if}
            <button
              type="button"
              class="rail-inline-action"
              onclick={() => onModeChange('Instances')}
            >
              Open Instances
            </button>
          </div>
        {:else if statusState.kind === 'worlds-unavailable'}
          <button
            type="button"
            class="rail-inline-action"
            onclick={() => onModeChange('Instances')}
          >
            Open Instances
          </button>
        {:else if statusState.kind === 'error' && onReload}
          <button
            type="button"
            class="rail-inline-action"
            disabled={loading}
            onclick={onReload}
          >
            Reload library
          </button>
        {:else if statusState.kind === 'empty' && mode === 'Worlds'}
          <div class="rail-empty-actions">
            {#if onCreateProfile}
              <button
                type="button"
                class="rail-inline-action"
                disabled={disabled}
                onclick={(event) => onCreateProfile(event.currentTarget)}
              >
                New instance
              </button>
            {/if}
            <button
              type="button"
              class="rail-inline-action"
              onclick={() => onModeChange('Instances')}
            >
              Open Instances
            </button>
          </div>
        {:else if statusState.kind === 'empty' && mode === 'Instances'}
          <div class="rail-empty-actions">
            {#if onCreateProfile}
              <button
                type="button"
                class="rail-inline-action"
                disabled={disabled}
                onclick={(event) => onCreateProfile(event.currentTarget)}
              >
                New instance
              </button>
            {/if}
            {#if onImportPack}
              <button
                type="button"
                class="rail-inline-action"
                disabled={disabled}
                onclick={(event) => onImportPack(event.currentTarget)}
              >
                Import pack…
              </button>
            {/if}
          </div>
        {/if}
      </div>
    {/if}
  </nav>

  {#if railFooter}
    <div class="rail-footer">
      {@render railFooter()}
    </div>
  {/if}
</aside>

<style>
  .lib-rail {
    width: var(--lib-rail, 254px);
    flex: none;
    padding: 18px 12px 0;
    background: var(--lib-panel);
    color: var(--lib-ink);
    display: flex;
    flex-direction: column;
    min-height: 0;
    min-width: 0;
    container-type: inline-size;
    box-sizing: border-box;
  }

  .rail-switch {
    display: flex;
    flex: none;
    gap: 2px;
    padding: 3px;
    background: var(--lib-bg);
    border: 1px solid var(--lib-line);
    border-radius: 10px;
  }

  .switch-btn {
    flex: 1 1 0;
    min-width: 0;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-height: 2.1429rem;
    padding: 0.2143rem 0.4286rem;
    border: 0;
    border-radius: 7px;
    background: transparent;
    font: 550 0.9286rem/1 var(--lib-font);
    color: var(--lib-dim);
    cursor: pointer;
    transition: background-color 120ms, color 120ms, scale 120ms;
  }

  .switch-btn:hover:not(:disabled) {
    background-color: var(--lib-hover);
    color: var(--lib-ink);
  }

  .switch-btn:active:not(:disabled) {
    scale: 0.96;
  }

  .switch-btn[aria-pressed='true'] {
    background: var(--lib-pressed);
    color: var(--lib-ink);
    box-shadow: 0 1px 4px rgb(0 0 0 / 0.14);
  }

  .switch-btn:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 1px;
  }

  .mode-notice {
    display: flex;
    align-items: flex-start;
    gap: 7px;
    margin: 10px 0 0;
    padding: 7px 9px;
    border-radius: 7px;
    border: 1px solid var(--lib-line);
    background: var(--lib-bg);
    color: var(--lib-soft);
    font-size: 0.8571rem;
    line-height: 1.35;
  }

  .mode-notice-copy {
    min-width: 0;
    flex: 1 1 auto;
  }

  .mode-notice-copy p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .mode-repair-btn {
    margin-top: 6px;
    padding: 3px 8px;
    border: 1px solid var(--lib-line);
    border-radius: 5px;
    background: var(--lib-hover);
    color: var(--lib-green);
    font: 600 0.8214rem/1.3 var(--lib-font);
    cursor: pointer;
    transition: background-color 120ms, border-color 120ms;
  }

  .mode-repair-btn:hover:not(:disabled) {
    background: var(--lib-pressed);
    border-color: var(--lib-dim);
  }

  .mode-repair-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .mode-repair-btn:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 1px;
  }

  .folder-tools { display: flex; gap: 6px; align-items: center; margin-top: 12px }
  .folder-tools .rail-search { min-width: 0; flex: 1 }
  .folder-toggle, .folder-retry { display: flex; align-items: center; gap: 6px; width: 100%; color: inherit; font: inherit; background: transparent; border: 0; padding: 4px 0; cursor: pointer }
  .folder-label { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; flex: 1; text-align: left }
  .folder-toggle:hover { color: var(--lib-text) }
  .folder-retry { font-size: 0.8571rem }
  .rail-search {
    position: relative;
    display: flex;
    align-items: center;
    color: var(--lib-dim);
    flex: none;
  }

  .search-leading {
    position: absolute;
    left: 0.7143rem;
    z-index: 1;
    display: inline-flex;
    align-items: center;
    pointer-events: none;
  }

  .rail-search :global(.lib-search-input) {
    width: 100%;
    min-height: 2.5714rem;
    height: auto;
    padding: 0.4286rem 3.2857rem 0.4286rem 2.2857rem;
    background: var(--lib-bg);
    border: 1px solid var(--lib-line);
    border-radius: 7px;
    font: 0.9286rem/1.4 var(--lib-font);
    color: var(--lib-ink);
    box-shadow: none;
    outline: none;
    box-sizing: border-box;
  }

  .rail-search :global(.lib-search-input::placeholder) {
    color: var(--lib-dim);
  }

  .rail-search :global(.lib-search-input::-webkit-search-cancel-button) {
    -webkit-appearance: none;
    appearance: none;
  }

  .rail-search :global(.lib-search-input:focus-visible) {
    outline: 2px solid var(--lib-green);
    outline-offset: 1px;
    border-color: var(--lib-green);
  }

  .search-clear {
    position: absolute;
    right: 2px;
    width: 2.1429rem;
    height: 2.1429rem;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--lib-soft);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition: background-color 120ms, color 120ms;
  }

  .search-clear:hover {
    background: var(--lib-hover);
    color: var(--lib-ink);
  }

  .search-clear:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 1px;
  }

  .search-kbd {
    position: absolute;
    right: 9px;
    font: 0.7857rem/1.3 var(--lib-font);
    color: var(--lib-dim);
    border: 1px solid var(--lib-line);
    padding: 0 4px 1px;
    border-radius: 4px;
    pointer-events: none;
  }

  .compact-return {
    display: none;
    position: relative;
    isolation: isolate;
    overflow: hidden;
    flex: none;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 14px;
    padding: 15px 18px;
    border: 1px solid var(--lib-image-line);
    border-radius: 10px;
    background: linear-gradient(135deg, #242b32 0%, #171b20 60%, #121519 100%);
    color: #ffffff;
    text-align: left;
    cursor: pointer;
  }

  .compact-return:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 2px;
  }

  .compact-return-bg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
    object-position: center;
    z-index: -2;
    pointer-events: none;
  }

  .compact-return-scrim {
    position: absolute;
    inset: 0;
    background: linear-gradient(90deg, #101416ef, #10141699 58%, #10141633);
    z-index: -1;
    pointer-events: none;
  }

  .compact-return-copy {
    min-width: 0;
    flex: 1 1 auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .compact-return-copy small {
    font-size: 0.8571rem;
    color: #f4f5f6;
  }

  .compact-return-copy b {
    font-size: 1.4286rem;
    line-height: 1.2;
    font-weight: 650;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .compact-return-sub {
    font-size: 0.9286rem;
    color: #e4e7ea;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .compact-return-chevron {
    flex: none;
    display: inline-flex;
    align-items: center;
  }

  .rail-list {
    margin: 4px -12px 0;
    padding: 0 12px 14px;
    overflow: auto;
    min-height: 0;
    flex: 1 1 auto;
    scrollbar-width: thin;
    scrollbar-color: var(--lib-line) transparent;
  }

  .rail-group-heading {
    display: flex;
    align-items: center;
    gap: 7px;
    margin: 18px 8px 7px;
    font-size: 0.8571rem;
    font-weight: 600;
    color: var(--lib-dim);
  }

  .rail-group-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .rail-group-item {
    list-style: none;
  }

  .rail-list :global(.rail-ctx-trigger) {
    display: block;
    width: 100%;
  }

  .rail-entry {
    position: relative;
    display: flex;
    align-items: center;
    justify-content: flex-start;
    width: 100%;
    min-width: 0;
    gap: 11px;
    padding: 8px 10px;
    margin: 2px 0;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--lib-ink);
    text-align: left;
    cursor: pointer;
    transition: background-color 120ms, color 120ms;
  }

  .rail-entry:hover:not(:disabled) {
    background-color: var(--lib-hover);
  }

  .rail-entry[aria-current='true'] {
    background: var(--lib-mark);
  }

  .rail-entry[aria-current='true']::before {
    content: '';
    position: absolute;
    left: 0;
    border-radius: 4px;
    height: 23px;
    width: 3px;
    background: var(--lib-green);
  }

  .rail-entry:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: -2px;
  }

  .rail-sprite {
    width: 30px;
    height: 30px;
    image-rendering: pixelated;
    flex: none;
    border-radius: 6px;
  }

  .rail-mark {
    width: 30px;
    height: 30px;
    flex: none;
    border-radius: 7px;
    border: 1px solid var(--lib-line);
    background: var(--lib-bg);
    color: var(--lib-soft);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .rail-entry[aria-current='true'] .rail-mark {
    border-color: transparent;
    color: var(--lib-green);
  }

  .rail-entry-text {
    min-width: 0;
    flex: 1 1 auto;
  }

  .rail-entry-text b,
  .rail-entry-text small {
    display: block;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .rail-entry-text b {
    font-weight: 600;
    font-size: 1rem;
    line-height: 1.3;
  }

  .rail-entry-text small {
    font-size: 0.8571rem;
    color: var(--lib-dim);
    margin-top: 1px;
  }

  .rail-empty {
    padding: 26px 8px;
    text-align: center;
    color: var(--lib-dim);
    font-size: 0.9286rem;
    line-height: 1.45;
  }

  .rail-empty p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .rail-empty-actions {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    margin-top: 8px;
  }

  .rail-inline-action {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    margin: 10px auto 0;
    padding: 5px 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--lib-green);
    font: 600 0.9286rem/1.3 var(--lib-font);
    cursor: pointer;
    transition: background-color 120ms;
  }

  .rail-empty-actions .rail-inline-action {
    margin: 0;
  }

  .rail-inline-action:hover:not(:disabled) {
    background: var(--lib-hover);
  }

  .rail-inline-action:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .rail-inline-action:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 1px;
  }

  .rail-footer {
    flex: none;
    margin: 0 -12px;
    padding: 8px 12px;
    border-top: 1px solid var(--lib-line);
  }

  @container (max-width: 15.3572rem) {
    .switch-btn :global(.lib-icon),
    .search-kbd {
      display: none;
    }

    .rail-search :global(.lib-search-input) {
      padding-right: 2rem;
    }
  }

  @media (max-width: 47.5rem) {
    .lib-rail {
      width: 100%;
    }

    .compact-return {
      display: flex;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .switch-btn,
    .search-clear,
    .rail-entry,
    .rail-inline-action {
      transition: none;
    }
    .switch-btn:active:not(:disabled) {
      scale: 1;
    }
  }

  @media (forced-colors: active) {
    .rail-switch,
    .rail-mark,
    .compact-return {
      border-color: CanvasText;
    }
    .rail-entry[aria-current='true'] {
      outline: 1px solid Highlight;
    }
    .rail-entry[aria-current='true']::before {
      background: Highlight;
    }
    .switch-btn:focus-visible,
    .rail-entry:focus-visible,
    .search-clear:focus-visible,
    .rail-inline-action:focus-visible,
    .compact-return:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
