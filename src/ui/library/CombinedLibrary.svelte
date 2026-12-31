<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { tick } from 'svelte'
  import { Button } from '../controls'
  import LibraryContextCard from './LibraryContextCard.svelte'
  import LibraryHero from './LibraryHero.svelte'
  import LibraryIcon from './LibraryIcon.svelte'
  import InstanceContent from "../InstanceContent.svelte"
  import ServerBinding from "../ServerBinding.svelte"
  import ValidationSummary from "../ValidationSummary.svelte"
  import LibraryRail from './LibraryRail.svelte'
  import {
    COMPACT_BREAKPOINT_PX,
    DEFAULT_UNAVAILABLE_REASONS,
    DESTINATION_TABS,
    LIBRARY_TABS,
    RAIL_DEFAULT_PX,
    RAIL_MAX_PX,
    RAIL_MIN_PX,
    WORKING_ACTION_LABELS,
    clampRailWidth,
    createLibraryHistory,
    deriveReadinessSummary,
    formatByteSize,
    packAwaitingSupport,
    profileSource,
    setupKey,
    type CombinedLibraryProps,
    type LibraryDestinationTab,
    type LibraryDetailContext,
    type LibraryMode,
    type LibraryNavEntry,
    type LibraryRouteIntent,
    type LibraryTab
  } from './types'

  let {
    profiles,
    selectedProfileId = $bindable<string | null>(null),
    mode = $bindable<LibraryMode>('Worlds'),
    worlds,
    selectedWorldId = $bindable<string | null>(null),
    recommendedWorldId = null,
    instanceWorlds,
    servers,
    worldsLoading = false,
    worldsFailure = '',
    worldsScanNotice = '',
    destinationsLoading = false,
    destinationsError = '',
    destinationsWorldIssue = '',
    visitStatus = null,
    visitLoading = false,
    visitError = '',
    activeTab = $bindable<LibraryTab>('Overview'),
    detailOpen = $bindable(false),
    query = $bindable(''),
    resolvedTheme = 'dark',
    railWidth = $bindable(RAIL_DEFAULT_PX),
    setupReports = {},
    setupErrors = {},
    filePlans = {},
    fileReceipts = {},
    fileNeedsReview = {},
    setupWork = null,
    javaProgress = null,
    fileProgress = null,
    loading = false,
    ready = true,
    disabled = false,
    primaryActionDisabled,
    failureMessage = '',
    accountRequirement = '',
    sceneryImageSrc = null,
    sceneryName = null,
    sceneryOptions,
    selectedSceneryId = null,
    instanceMetrics = {},
    worldsUnavailableReason = DEFAULT_UNAVAILABLE_REASONS.worlds,
    destinationsUnavailableReason = DEFAULT_UNAVAILABLE_REASONS.destinations,
    sceneryUnavailableReason = DEFAULT_UNAVAILABLE_REASONS.sceneryPicker,
    pinUnavailableReason = DEFAULT_UNAVAILABLE_REASONS.pinning,
    modeIssueNotice = '',
    overflowActions = [],
    onModeChange,
    onRepairLibraryMode,
    onReloadWorlds,
    onReloadDestinations,
    onSelectProfile,
    onSelectWorld,
    onTabChange,
    onDetailOpenChange,
    onQueryChange,
    onRailWidthChange,
    onPrimaryAction,
    onCreateProfile,
    onEditProfile,
    onImportPack,
    onOpenGameFolder,
    onReload,
    onTogglePin,
    onSelectScenery,
    onOpenCredits,
    onBack,
    detailActions,
    settingsPanel,
    heroActions: heroActionsSlot,
    contextExtra: contextExtraSlot,
    notices,
    railFooter
  }: CombinedLibraryProps = $props()

  let workspaceEl = $state<HTMLDivElement | undefined>(undefined)
  let mainEl = $state<HTMLElement | undefined>(undefined)
  let railRef = $state<ReturnType<typeof LibraryRail> | undefined>(undefined)
  let heroRef = $state<ReturnType<typeof LibraryHero> | undefined>(undefined)

  let destinationTab = $state<LibraryDestinationTab>('Worlds')
  let selectedTargetId = $state<string | null>(null)
  let modeQueries = $state<Record<LibraryMode, string>>({ Worlds: '', Instances: '' })
  const modeScroll: Record<LibraryMode, number> = { Worlds: 0, Instances: 0 }
  const history = createLibraryHistory()
  let historyDepth = $state(0)

  let clampedRail = $derived(clampRailWidth(railWidth))
  let profilesById = $derived(new Map(profiles.map((item) => [item.id, item])))

  let activeWorld = $derived(
    mode === 'Worlds' && worlds
      ? (worlds.find((item) => item.id === selectedWorldId) ?? null)
      : null
  )

  let activeProfile = $derived.by(() => {
    if (mode === 'Worlds') {
      if (!activeWorld) return null
      return profilesById.get(activeWorld.profileId) ?? null
    }
    return profiles.find((item) => item.id === selectedProfileId) ?? null
  })

  let scopedInstanceWorlds = $derived.by(() => {
    if (!activeProfile) return []
    if (instanceWorlds !== undefined) {
      return instanceWorlds.filter((item) => item.profileId === activeProfile.id)
    }
    if (worlds !== undefined) {
      return worlds.filter((item) => item.profileId === activeProfile.id)
    }
    return []
  })
  let instanceServers = $derived(
    activeProfile && servers
      ? servers.filter((item) => item.profileId === activeProfile.id)
      : []
  )
  let destinationsAvailable = $derived(
    instanceWorlds !== undefined ||
      worlds !== undefined ||
      servers !== undefined ||
      destinationsLoading ||
      !!destinationsError
  )

  let selectedDestinationWorld = $derived(
    scopedInstanceWorlds.find((item) => item.id === selectedTargetId) ?? activeWorld
  )
  let selectedDestinationServer = $derived(
    instanceServers.find((item) => item.id === selectedTargetId) ?? null
  )

  let currentKey = $derived(activeProfile ? setupKey(activeProfile) : '')
  let currentSetupReport = $derived(currentKey ? setupReports[currentKey] : undefined)
  let currentSetupError = $derived(currentKey ? (setupErrors[currentKey] ?? '') : '')
  let currentGamePlan = $derived(
    activeProfile &&
      currentSetupReport &&
      filePlans[currentKey]?.metadataSha1 === currentSetupReport.metadataSha1
      ? filePlans[currentKey]
      : undefined
  )
  let currentClientVerified = $derived(currentSetupReport?.clientFile.status === 'verified')
  let currentGameReceipt = $derived(
    activeProfile &&
      currentSetupReport?.gameFilesPrepared &&
      currentClientVerified &&
      fileReceipts[currentKey]?.metadataSha1 === currentSetupReport.metadataSha1
      ? fileReceipts[currentKey]
      : undefined
  )
  let currentNeedsReview = $derived(currentKey ? !!fileNeedsReview[currentKey] : false)
  let isWorkingOnProfile = $derived(!!currentKey && setupWork?.key === currentKey)

  let readiness = $derived(
    activeProfile
      ? deriveReadinessSummary({
          profile: activeProfile,
          setupReport: currentSetupReport,
          gameReceipt: currentGameReceipt,
          setupWork,
          setupError: currentSetupError,
          needsReview: currentNeedsReview,
          disabled: primaryActionDisabled ?? disabled,
          isWorldTarget: !!selectedDestinationWorld && !selectedDestinationServer,
          isServerTarget: !!selectedDestinationServer
        })
      : null
  )

  let activePinned = $derived.by(() => {
    if (selectedDestinationWorld) return !!selectedDestinationWorld.pinned
    if (activeProfile) return !!instanceMetrics[activeProfile.id]?.pinned
    return false
  })

  let detailContext = $derived<LibraryDetailContext | null>(
    activeProfile && readiness
      ? {
          mode,
          profile: activeProfile,
          world: selectedDestinationServer ? null : selectedDestinationWorld,
          server: selectedDestinationServer,
          tab: activeTab,
          setupReport: currentSetupReport,
          gamePlan: currentGamePlan,
          gameReceipt: currentGameReceipt,
          setupError: currentSetupError,
          setupWork,
          isWorkingOnProfile,
          readiness,
          disabled,
          setTab: changeTab
        }
      : null
  )

  let resolvedScenerySrc = $derived.by(() => {
    if (sceneryImageSrc !== undefined && sceneryImageSrc !== null) return sceneryImageSrc
    if (selectedSceneryId && sceneryOptions) {
      return sceneryOptions.find((opt) => opt.id === selectedSceneryId)?.imageSrc ?? null
    }
    return null
  })

  function isCompactViewport(): boolean {
    return typeof window !== 'undefined' &&
      window.matchMedia(`(max-width: ${COMPACT_BREAKPOINT_PX / 16}rem)`).matches
  }

  function snapshotNav(): LibraryNavEntry {
    return {
      mode,
      selectedId: mode === 'Worlds' ? selectedWorldId : selectedProfileId,
      targetId: selectedTargetId,
      tab: activeTab,
      detailOpen
    }
  }

  function recordHistory() {
    history.push(snapshotNav())
    historyDepth = history.length
  }

  function updateRailWidth(next: number) {
    const clamped = clampRailWidth(next)
    if (clamped === railWidth) return
    railWidth = clamped
    onRailWidthChange?.(clamped)
  }

  function handleSplitterKeydown(event: KeyboardEvent) {
    const step = event.shiftKey ? 20 : 8
    if (event.key === 'ArrowLeft') {
      event.preventDefault()
      updateRailWidth(clampedRail - step)
    } else if (event.key === 'ArrowRight') {
      event.preventDefault()
      updateRailWidth(clampedRail + step)
    } else if (event.key === 'Home') {
      event.preventDefault()
      updateRailWidth(RAIL_MIN_PX)
    } else if (event.key === 'End') {
      event.preventDefault()
      updateRailWidth(RAIL_MAX_PX)
    } else if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault()
      updateRailWidth(RAIL_DEFAULT_PX)
    }
  }

  function handleSplitterPointerDown(event: PointerEvent) {
    if (event.button !== 0) return
    const target = event.currentTarget as HTMLElement
    target.setPointerCapture(event.pointerId)
  }

  function handleSplitterPointerMove(event: PointerEvent) {
    const target = event.currentTarget as HTMLElement
    if (!target.hasPointerCapture(event.pointerId)) return
    const originLeft = workspaceEl?.getBoundingClientRect().left ?? 0
    updateRailWidth(event.clientX - originLeft)
  }

  function setDetailOpen(open: boolean) {
    detailOpen = open
    onDetailOpenChange?.(open)
  }

  function handleQueryChange(next: string) {
    query = next
    modeQueries[mode] = next
    onQueryChange?.(next)
  }

  async function handleModeChange(next: LibraryMode) {
    if (next === mode) return
    recordHistory()
    modeScroll[mode] = railRef?.getScrollTop() ?? 0
    modeQueries[mode] = query
    mode = next
    selectedTargetId = null
    destinationTab = 'Worlds'
    query = modeQueries[next] ?? ''
    onQueryChange?.(query)
    onModeChange?.(next)
    await tick()
    railRef?.setScrollTop(modeScroll[next] ?? 0)
  }

  async function handleSelectProfile(profileId: string) {
    if (selectedProfileId !== profileId || !detailOpen) {
      recordHistory()
    }
    if (selectedProfileId !== profileId && activeTab !== 'Overview') {
      activeTab = 'Overview'
      onTabChange?.('Overview')
    }
    selectedProfileId = profileId
    selectedTargetId = null
    destinationTab = 'Worlds'
    setDetailOpen(true)
    onSelectProfile?.(profileId)
    await tick()
    mainEl?.scrollTo({ top: 0 })
    if (isCompactViewport()) {
      heroRef?.focusHeading()
    }
  }

  async function handleSelectWorld(worldId: string) {
    const world = worlds?.find((item) => item.id === worldId)
    recordHistory()
    selectedWorldId = worldId
    if (world) {
      if (selectedProfileId !== world.profileId && activeTab !== 'Overview') {
        activeTab = 'Overview'
        onTabChange?.('Overview')
      }
      selectedProfileId = world.profileId
      onSelectProfile?.(world.profileId)
    }
    selectedTargetId = worldId
    destinationTab = 'Worlds'
    setDetailOpen(true)
    onSelectWorld?.(worldId)
    await tick()
    mainEl?.scrollTo({ top: 0 })
    if (isCompactViewport()) {
      heroRef?.focusHeading()
    }
  }

  function changeTab(tab: LibraryTab) {
    if (tab === activeTab) return
    recordHistory()
    activeTab = tab
    onTabChange?.(tab)
    mainEl?.scrollTo({ top: 0 })
  }

  async function handleTabKeydown(event: KeyboardEvent, current: LibraryTab) {
    const index = LIBRARY_TABS.indexOf(current)
    const next = {
      ArrowLeft: LIBRARY_TABS[(index - 1 + LIBRARY_TABS.length) % LIBRARY_TABS.length],
      ArrowRight: LIBRARY_TABS[(index + 1) % LIBRARY_TABS.length],
      Home: LIBRARY_TABS[0],
      End: LIBRARY_TABS[LIBRARY_TABS.length - 1]
    }[event.key]
    if (!next) return
    event.preventDefault()
    changeTab(next)
    await tick()
    document.getElementById('lib-tab-' + next)?.focus()
  }

  async function handleContextSettingsToggle() {
    if (activeTab === 'Settings') {
      changeTab('Overview')
      return
    }
    if (mode === 'Worlds' && activeProfile) {
      await handleModeChange('Instances')
      selectedProfileId = activeProfile.id
      onSelectProfile?.(activeProfile.id)
    }
    changeTab('Settings')
  }

  function handleWindowKeydown(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing) return
    if (event.altKey && event.key === 'ArrowLeft') {
      if (history.length > 0) {
        event.preventDefault()
        void goBack()
      }
      return
    }
    if (event.key === 'Escape') {
      if (isCompactViewport() && detailOpen) {
        event.preventDefault()
        void backToList()
      } else if (query) {
        event.preventDefault()
        handleQueryChange('')
        railRef?.focusSearch(false)
      } else if (history.length > 0) {
        event.preventDefault()
        void goBack()
      }
    }
  }

  export async function focusSearch(selectText = false) {
    if (isCompactViewport() && detailOpen) {
      setDetailOpen(false)
    }
    await tick()
    railRef?.focusSearch(selectText)
  }

  export async function focusDetailHeading() {
    await tick()
    mainEl?.scrollTo({ top: 0 })
    heroRef?.focusHeading()
  }

  export function getDetailHeading(): HTMLHeadingElement | undefined {
    return heroRef?.getHeading()
  }

  export async function backToList() {
    setDetailOpen(false)
    onBack?.()
    await tick()
    railRef?.focusActiveEntry()
  }

  export async function goBack(): Promise<boolean> {
    const previous = history.pop()
    historyDepth = history.length
    if (!previous) return false

    if (previous.mode !== mode) {
      modeScroll[mode] = railRef?.getScrollTop() ?? 0
      modeQueries[mode] = query
      mode = previous.mode
      query = modeQueries[previous.mode] ?? ''
      onQueryChange?.(query)
      onModeChange?.(previous.mode)
    }
    if (previous.mode === 'Worlds') {
      selectedWorldId = previous.selectedId
      if (previous.selectedId) onSelectWorld?.(previous.selectedId)
    } else {
      selectedProfileId = previous.selectedId
      if (previous.selectedId) onSelectProfile?.(previous.selectedId)
    }
    selectedTargetId = previous.targetId
    if (previous.tab !== activeTab) {
      activeTab = previous.tab
      onTabChange?.(previous.tab)
    }
    setDetailOpen(previous.detailOpen)
    await tick()
    railRef?.setScrollTop(modeScroll[mode] ?? 0)
    if (isCompactViewport() && !previous.detailOpen) {
      railRef?.focusActiveEntry()
    }
    return true
  }

  export async function navigateToIntent(intent: LibraryRouteIntent) {
    if (intent === 'home') {
      if (activeProfile) {
        setDetailOpen(true)
        if (activeTab !== 'Overview') changeTab('Overview')
        await focusDetailHeading()
      }
      return
    }
    setDetailOpen(false)
    await tick()
    railRef?.focusActiveEntry()
  }

  export async function openSettings() {
    await handleContextSettingsToggle()
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div
  class="carbon-library"
  class:detail-open={detailOpen}
  data-library-theme={resolvedTheme}
  style:--lib-rail={`${clampedRail}px`}
>
  {#if notices}
    <div class="lib-notices">
      {@render notices()}
    </div>
  {/if}

  <div class="lib-workspace" bind:this={workspaceEl}>
    <LibraryRail
      bind:this={railRef}
      {mode}
      {resolvedTheme}
      {profiles}
      {worlds}
      {selectedProfileId}
      {selectedWorldId}
      {query}
      {loading}
      {ready}
      {disabled}
      {failureMessage}
      sceneryImageSrc={resolvedScenerySrc}
      {instanceMetrics}
      {worldsUnavailableReason}
      {worldsLoading}
      {worldsFailure}
      {worldsScanNotice}
      {modeIssueNotice}
      onModeChange={handleModeChange}
      {onRepairLibraryMode}
      {onReloadWorlds}
      onQueryChange={handleQueryChange}
      onSelectProfile={handleSelectProfile}
      onSelectWorld={handleSelectWorld}
      {onCreateProfile}
      {onImportPack}
      {onEditProfile}
      {onOpenGameFolder}
      {onTogglePin}
      {onReload}
      {railFooter}
    />

    <!-- Bounded ARIA splitter supporting pointer capture and keyboard Arrow/Home/End/Enter resize. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <div
      class="lib-split"
      role="separator"
      aria-label="Library width"
      aria-orientation="vertical"
      aria-valuenow={clampedRail}
      aria-valuemin={RAIL_MIN_PX}
      aria-valuemax={RAIL_MAX_PX}
      tabindex="0"
      onpointerdown={handleSplitterPointerDown}
      onpointermove={handleSplitterPointerMove}
      onkeydown={handleSplitterKeydown}
    ></div>

    <main
      class="lib-main"
      aria-label={mode === 'Worlds' ? 'World workspace' : 'Instance workspace'}
      bind:this={mainEl}
    >
      <div class="lib-nav-bar">
        <button type="button" class="lib-back-btn" onclick={backToList}>
          <LibraryIcon name="arrow-left" size={16} />
          <span>Library</span>
        </button>

        {#if historyDepth > 0}
          <button
            type="button"
            class="lib-history-btn"
            aria-label="Go back"
            title="Go back (Alt+Left)"
            onclick={() => void goBack()}
          >
            <LibraryIcon name="arrow-left" size={15} />
            <span>Back</span>
          </button>
        {/if}
      </div>

      {#if activeProfile && readiness && detailContext}
        <LibraryHero
          bind:this={heroRef}
          profile={activeProfile}
          world={selectedDestinationServer ? null : selectedDestinationWorld}
          server={selectedDestinationServer}
          {resolvedTheme}
          {readiness}
          sceneryImageSrc={resolvedScenerySrc}
          {sceneryName}
          {sceneryOptions}
          {selectedSceneryId}
          {sceneryUnavailableReason}
          pinned={activePinned}
          {pinUnavailableReason}
          {disabled}
          primaryDisabled={primaryActionDisabled}
          {overflowActions}
          onPrimaryAction={onPrimaryAction
            ? (opener) => onPrimaryAction(activeProfile, opener)
            : undefined}
          onTogglePin={onTogglePin
            ? () => {
                if (selectedDestinationWorld) {
                  onTogglePin('world', selectedDestinationWorld.id)
                } else {
                  onTogglePin('profile', activeProfile.id)
                }
              }
            : undefined}
          {onSelectScenery}
          {onOpenCredits}
          {onEditProfile}
          {onOpenGameFolder}
          heroActions={heroActionsSlot ? renderHeroActions : undefined}
        />

        {#snippet renderHeroActions()}
          {#if heroActionsSlot && detailContext}
            {@render heroActionsSlot(detailContext)}
          {/if}
        {/snippet}

        <div class="lib-below">
          <section class="lib-collection" aria-label="Instance details">
            <div class="lib-tabs" role="tablist" aria-label="Instance sections">
              {#each LIBRARY_TABS as tab}
                <button
                  type="button"
                  id={'lib-tab-' + tab}
                  role="tab"
                  class="lib-tab-btn"
                  aria-selected={activeTab === tab}
                  aria-controls={'lib-panel-' + tab}
                  tabindex={activeTab === tab ? 0 : -1}
                  onclick={() => changeTab(tab)}
                  onkeydown={(event) => void handleTabKeydown(event, tab)}
                >
                  {tab}
                </button>
              {/each}
            </div>

            {#each LIBRARY_TABS as panel}
              <div
                id={'lib-panel-' + panel}
                role="tabpanel"
                class="lib-tabpanel"
                aria-labelledby={'lib-tab-' + panel}
                tabindex="0"
                hidden={activeTab !== panel}
              >
                {#if activeTab === panel}
                  {#if panel === 'Overview'}
                    {#if detailActions}
                      <div class="lib-detail-slot">
                        {@render detailActions(detailContext)}
                      </div>
                    {:else}
                      <section class="lib-readiness-card" aria-label="Instance status">
                        <h3>{readiness.statusLabel}</h3>
                        {#if packAwaitingSupport(activeProfile)}
                          <p>
                            {activeProfile.importedPack?.name ?? activeProfile.name} requires
                            additional pack content before it can play.
                          </p>
                        {:else if isWorkingOnProfile && setupWork}
                          <p>{WORKING_ACTION_LABELS[setupWork.action]}</p>
                          {#if javaProgress && javaProgress.totalBytes > 0}
                            <progress
                              class="lib-progress"
                              value={javaProgress.receivedBytes}
                              max={javaProgress.totalBytes}
                              aria-label="Managed Java download"
                            ></progress>
                            <p class="lib-mono">
                              {formatByteSize(javaProgress.receivedBytes)} / {formatByteSize(
                                javaProgress.totalBytes
                              )}
                            </p>
                          {:else if fileProgress && fileProgress.totalFiles > 0}
                            <progress
                              class="lib-progress"
                              value={fileProgress.completedFiles}
                              max={fileProgress.totalFiles}
                              aria-label="Minecraft game files"
                            ></progress>
                            <p class="lib-mono">
                              {fileProgress.completedFiles} / {fileProgress.totalFiles} files · {formatByteSize(
                                fileProgress.verifiedBytes
                              )} / {formatByteSize(fileProgress.totalBytes)}
                            </p>
                          {/if}
                        {:else if currentGamePlan}
                          <p>
                            Install review ready: {currentGamePlan.libraryFiles} libraries and {currentGamePlan.assetObjects}
                            assets ({formatByteSize(currentGamePlan.totalBytes)}).
                          </p>
                        {:else if currentGameReceipt}
                          <p>
                            {currentGameReceipt.uniqueFiles} files verified · {formatByteSize(
                              currentGameReceipt.totalBytes
                            )}.
                          </p>
                        {:else}
                          <p>{readiness.primaryHint}.</p>
                        {/if}
                        {#if currentSetupError}
                          <p class="lib-inline-error" role="alert">{currentSetupError}</p>
                        {/if}
                        {#if accountRequirement}
                          <p class="lib-muted">{accountRequirement}</p>
                        {/if}
                      </section>
                    {/if}

                    {#if mode === 'Worlds' && activeWorld && (activeWorld.issue || activeWorld.preferredTarget)}
                      <div class="lib-world-notes">
                        {#if activeWorld.preferredTarget}
                          <p class="lib-muted">Saved preferred target for {activeProfile.name}.</p>
                        {/if}
                        {#if activeWorld.issue}
                          <p class="lib-inline-error">{activeWorld.issue}</p>
                        {/if}
                      </div>
                    {/if}

                    {#if visitLoading || visitError || visitStatus}
                      <section class="lib-visit-status" aria-label="Visit status">
                        {#if visitLoading && !visitStatus}
                          <p class="lib-muted">Checking visit status…</p>
                        {:else if visitError}
                          <p class="lib-muted">{visitError}</p>
                        {:else if visitStatus?.confirmed}
                          <div class="lib-visit-head">
                            <strong>Last confirmed visit</strong>
                            {#if visitStatus.dimension}
                              <span class="lib-visit-dim">{visitStatus.dimension}</span>
                            {/if}
                          </div>
                          {#if visitStatus.displayName}
                            <p class="lib-visit-target">{visitStatus.displayName}</p>
                          {/if}
                          {#if visitStatus.statusMessage}
                            <p class="lib-muted">{visitStatus.statusMessage}</p>
                          {/if}
                        {:else if visitStatus}
                          <p class="lib-muted">{visitStatus.statusMessage}</p>
                        {/if}
                      </section>
                    {/if}

                    <section class="lib-destinations" aria-label={`Destinations in ${activeProfile.name}`}>
                      <h2 class="lib-section-title">In {activeProfile.name}</h2>

                      {#if destinationsLoading && scopedInstanceWorlds.length === 0 && instanceServers.length === 0 && !destinationsError}
                        <p class="lib-dest-empty">Checking saved worlds and servers…</p>
                      {:else if destinationsError}
                        <div class="lib-unavailable-note">
                          <p>{destinationsError}</p>
                          {#if onReloadDestinations && !destinationsError.includes('saved server address')}
                            <Button
                              class="lib-inline-btn"
                              disabled={destinationsLoading}
                              onclick={onReloadDestinations}
                            >
                              <LibraryIcon name="refresh" size={14} />
                              <span>Retry</span>
                            </Button>
                          {/if}
                        </div>
                      {:else if destinationsAvailable}
                        <div class="lib-subtabs" role="group" aria-label="Destination type">
                          {#each DESTINATION_TABS as subtab}
                            {@const count =
                              subtab === 'Worlds' ? scopedInstanceWorlds.length : instanceServers.length}
                            <button
                              type="button"
                              class="lib-subtab-btn"
                              aria-pressed={destinationTab === subtab}
                              onclick={() => {
                                if (destinationTab !== subtab) selectedTargetId = null
                                destinationTab = subtab
                              }}
                            >
                              <span>{subtab}</span>
                              <span class="lib-subtab-count">{count}</span>
                            </button>
                          {/each}
                        </div>

                        {#if destinationTab === 'Worlds'}
                          {#if destinationsWorldIssue}
                            <p class="lib-dest-warning">{destinationsWorldIssue}</p>
                          {/if}
                          {#each scopedInstanceWorlds as item (item.id)}
                            {@const worldSubtitle = [
                              item.directory && item.directory !== item.name
                                ? `Folder: ${item.directory}`
                                : item.gameMode ?? 'Saved world',
                              item.preferredTarget ? 'Preferred' : null
                            ]
                              .filter(Boolean)
                              .join(' · ')}
                            <div
                              class="lib-dest-row"
                              class:chosen={selectedDestinationWorld?.id === item.id &&
                                !selectedDestinationServer}
                            >
                              <button
                                type="button"
                                class="lib-dest-body"
                                aria-current={selectedDestinationWorld?.id === item.id &&
                                !selectedDestinationServer
                                  ? 'true'
                                  : undefined}
                                onclick={() => {
                                  if (mode === 'Worlds') {
                                    void handleSelectWorld(item.id)
                                  } else {
                                    selectedTargetId =
                                      selectedTargetId === item.id ? null : item.id
                                  }
                                }}
                              >
                                {#if item.iconSrc}
                                  <img
                                    class="lib-dest-sprite"
                                    src={item.iconSrc}
                                    alt=""
                                    draggable="false"
                                  />
                                {:else}
                                  <span class="lib-dest-mark" aria-hidden="true">
                                    <LibraryIcon name="globe" size={16} />
                                  </span>
                                {/if}
                                <span class="lib-dest-copy">
                                  <b>{item.name}</b>
                                  <small>{worldSubtitle}</small>
                                </span>
                                {#if item.confirmedLastVisit}
                                  <small class="lib-dest-last">Confirmed visit</small>
                                {:else if item.lastPlayedLabel}
                                  <small class="lib-dest-last">{item.lastPlayedLabel}</small>
                                {/if}
                              </button>
                            </div>
                          {:else}
                            <div class="lib-dest-empty">No saved worlds in this instance.</div>
                          {/each}
                        {:else}
                          {#each instanceServers as item (item.id)}
                            {@const serverSubtitle = [
                              item.address ?? 'Saved server',
                              item.preferredTarget ? 'Preferred' : null
                            ]
                              .filter(Boolean)
                              .join(' · ')}
                            <div
                              class="lib-dest-row"
                              class:chosen={selectedDestinationServer?.id === item.id}
                            >
                              <button
                                type="button"
                                class="lib-dest-body"
                                aria-current={selectedDestinationServer?.id === item.id
                                  ? 'true'
                                  : undefined}
                                onclick={() => {
                                  selectedTargetId =
                                    selectedTargetId === item.id ? null : item.id
                                }}
                              >
                                {#if item.iconSrc}
                                  <img
                                    class="lib-dest-sprite"
                                    src={item.iconSrc}
                                    alt=""
                                    draggable="false"
                                  />
                                {:else}
                                  <span class="lib-dest-mark" aria-hidden="true">
                                    <LibraryIcon name="server" size={16} />
                                  </span>
                                {/if}
                                <span class="lib-dest-copy">
                                  <b>{item.name}</b>
                                  <small>{serverSubtitle}</small>
                                </span>
                                {#if item.confirmedLastVisit}
                                  <small class="lib-dest-last">Confirmed visit</small>
                                {:else if item.lastPlayedLabel}
                                  <small class="lib-dest-last">{item.lastPlayedLabel}</small>
                                {/if}
                              </button>
                            </div>
                          {:else}
                            <div class="lib-dest-empty">No saved servers in this instance.</div>
                          {/each}
                        {/if}
                      {:else}
                        <p class="lib-unavailable-note">
                          {destinationsUnavailableReason}
                        </p>
                      {/if}
                    </section>
                  {:else if panel === 'Content'}
                    <InstanceContent profileId={activeProfile.id} {disabled} />
                  {:else if settingsPanel}
                    <div class="lib-detail-slot">
                      {@render settingsPanel(detailContext)}
                    </div>
                  {:else}
                    <section class="lib-settings-fallback" aria-label="Instance settings">
                      <div class="lib-settings-head">
                        <h3>Instance settings</h3>
                        <Button
                          class="lib-inline-btn"
                          disabled={disabled || !onEditProfile}
                          title={!onEditProfile ? 'Editing is unavailable right now.' : undefined}
                          onclick={(event: MouseEvent) =>
                            onEditProfile?.(
                              'edit',
                              activeProfile,
                              event.currentTarget as HTMLElement
                            )}
                        >
                          <LibraryIcon name="edit" size={14} />
                          <span>Edit profile</span>
                        </Button>
                      </div>

                      <dl class="lib-prop-list">
                        <div>
                          <dt>Minecraft version</dt>
                          <dd>{activeProfile.version}</dd>
                        </div>
                        <div>
                          <dt>Source</dt>
                          <dd>{profileSource(activeProfile)}</dd>
                        </div>
                        <div>
                          <dt>Maximum memory</dt>
                          <dd>{activeProfile.memoryMiB} MiB</dd>
                        </div>
                        <div>
                          <dt>Starting window</dt>
                          <dd>{activeProfile.windowWidth} × {activeProfile.windowHeight}</dd>
                        </div>
                      </dl>

                      <ServerBinding profileId={activeProfile.id} {disabled} onChanged={() => onReload?.()} />
                      {#if currentSetupReport?.validation}
                        <ValidationSummary report={currentSetupReport.validation} />
                      {/if}
                      <div class="lib-settings-actions">
                        <Button
                          class="lib-inline-btn"
                          disabled={disabled || !onOpenGameFolder}
                          title={!onOpenGameFolder
                            ? 'Opening the game folder is unavailable right now.'
                            : undefined}
                          onclick={() => onOpenGameFolder?.(activeProfile)}
                        >
                          <LibraryIcon name="folder" size={14} />
                          <span>Open game folder</span>
                        </Button>

                        {#if activeProfile.importedPack}
                          <Button
                            class="lib-inline-btn"
                            disabled={disabled || !onImportPack}
                            onclick={(event: MouseEvent) =>
                              onImportPack?.(event.currentTarget as HTMLElement)}
                          >
                            <LibraryIcon name="import" size={14} />
                            <span>Import pack…</span>
                          </Button>
                        {:else}
                          <Button
                            class="lib-inline-btn"
                            disabled={disabled || !onEditProfile}
                            onclick={(event: MouseEvent) =>
                              onEditProfile?.(
                                'clone',
                                activeProfile,
                                event.currentTarget as HTMLElement
                              )}
                          >
                            <LibraryIcon name="copy" size={14} />
                            <span>Clone profile</span>
                          </Button>
                        {/if}
                      </div>

                      {#if activeProfile.importedPack}
                        <p class="lib-muted">
                          {DEFAULT_UNAVAILABLE_REASONS.importedClone}
                        </p>
                      {/if}
                    </section>
                  {/if}
                {/if}
              </div>
            {/each}
          </section>

          <LibraryContextCard
            profile={activeProfile}
            setupReport={currentSetupReport}
            gameReceipt={currentGameReceipt}
            {readiness}
            metrics={instanceMetrics[activeProfile.id]}
            {activeTab}
            disabled={false}
            onOpenSettings={() => void handleContextSettingsToggle()}
            contextExtra={contextExtraSlot ? renderContextExtra : undefined}
          />

          {#snippet renderContextExtra()}
            {#if contextExtraSlot && detailContext}
              {@render contextExtraSlot(detailContext)}
            {/if}
          {/snippet}
        </div>
      {:else if loading}
        <div class="lib-empty-main">
          <p>Opening the library…</p>
        </div>
      {:else if failureMessage}
        <div class="lib-empty-main" role="alert">
          <h2>Personal profiles need attention</h2>
          <p>{failureMessage}</p>
          {#if onReload}
            <Button
              class="lib-inline-btn"
              disabled={loading}
              onclick={onReload}
            >
              Reload personal profiles
            </Button>
          {/if}
        </div>
      {:else if mode === 'Worlds' && worldsLoading && worlds === undefined}
        <div class="lib-empty-main">
          <h2>Scanning local worlds…</h2>
          <p>Carbon is checking your instance save folders without opening or changing any worlds.</p>
        </div>
      {:else if mode === 'Worlds' && worldsFailure && worlds === undefined}
        <div class="lib-empty-main">
          <h2>Could not load local worlds</h2>
          <p>{worldsFailure}</p>
          <div class="lib-empty-cta">
            {#if onReloadWorlds}
              <Button
                class="lib-inline-btn"
                disabled={worldsLoading}
                onclick={onReloadWorlds}
              >
                <LibraryIcon name="refresh" size={15} />
                <span>Reload worlds</span>
              </Button>
            {/if}
            <Button
              class="lib-inline-btn"
              onclick={() => void handleModeChange('Instances')}
            >
              <LibraryIcon name="box" size={15} />
              <span>Open Instances</span>
            </Button>
          </div>
        </div>
      {:else if mode === 'Worlds' && worlds === undefined}
        <div class="lib-empty-main">
          <h2>Worlds view unavailable</h2>
          <p>{worldsUnavailableReason}</p>
          <Button
            class="lib-inline-btn"
            onclick={() => void handleModeChange('Instances')}
          >
            <LibraryIcon name="box" size={15} />
            <span>Open Instances</span>
          </Button>
        </div>
      {:else if mode === 'Worlds' && selectedWorldId !== null && !activeWorld}
        <div class="lib-empty-main">
          <h2>Selected world unavailable</h2>
          <p>This world is no longer available in your library. Choose another world from the sidebar or reload.</p>
          <div class="lib-empty-cta">
            {#if onReloadWorlds}
              <Button
                class="lib-inline-btn"
                disabled={worldsLoading}
                onclick={onReloadWorlds}
              >
                <LibraryIcon name="refresh" size={15} />
                <span>Reload worlds</span>
              </Button>
            {/if}
            <Button
              class="lib-inline-btn"
              onclick={() => void handleModeChange('Instances')}
            >
              <LibraryIcon name="box" size={15} />
              <span>Open Instances</span>
            </Button>
          </div>
        </div>
      {:else if mode === 'Worlds' && worlds !== undefined && worlds.length === 0}
        <section class="lib-empty-main" aria-label="No local worlds">
          <h2>No local worlds yet</h2>
          <p>Worlds appear here once an instance has a saved world folder. Create or open an instance to set up Minecraft first.</p>
          {#if worldsScanNotice}
            <p class="lib-inline-error">{worldsScanNotice}</p>
          {/if}
          <div class="lib-empty-cta">
            {#if onCreateProfile}
              <Button
                class="lib-primary-empty-btn"
                disabled={disabled}
                onclick={(event: MouseEvent) => onCreateProfile?.(event.currentTarget as HTMLElement)}
              >
                <LibraryIcon name="plus" size={15} />
                <span>New instance</span>
              </Button>
            {/if}
            <Button
              class="lib-inline-btn"
              onclick={() => void handleModeChange('Instances')}
            >
              <LibraryIcon name="box" size={15} />
              <span>Open Instances</span>
            </Button>
          </div>
        </section>
      {:else if mode === 'Worlds' && worlds !== undefined && worlds.length > 0}
        <div class="lib-empty-main">
          <h2>Choose a world</h2>
          <p>Select a world from the sidebar to inspect its backing instance and readiness.</p>
          {#if worldsScanNotice}
            <p class="lib-inline-error">{worldsScanNotice}</p>
          {/if}
          <div class="lib-empty-cta">
            {#if recommendedWorldId}
              <Button
                class="lib-primary-empty-btn"
                onclick={() => void handleSelectWorld(recommendedWorldId)}
              >
                <LibraryIcon name="globe" size={15} />
                <span>Open recommended world</span>
              </Button>
            {/if}
            <Button
              class="lib-inline-btn"
              onclick={() => void handleModeChange('Instances')}
            >
              <LibraryIcon name="box" size={15} />
              <span>Open Instances</span>
            </Button>
          </div>
        </div>
      {:else if ready && profiles.length === 0}
        <section class="lib-empty-main" aria-label="Empty library">
          <h2>Set up your first instance</h2>
          <p>Choose a Minecraft Java version or import a local pack.</p>
          <div class="lib-empty-cta">
            <Button
              class="lib-primary-empty-btn"
              disabled={disabled || !onCreateProfile}
              title={!onCreateProfile ? 'Creating an instance is unavailable right now.' : undefined}
              onclick={(event: MouseEvent) => onCreateProfile?.(event.currentTarget as HTMLElement)}
            >
              <LibraryIcon name="plus" size={15} />
              <span>New instance</span>
            </Button>
            <Button
              class="lib-inline-btn"
              disabled={disabled || !onImportPack}
              title={!onImportPack ? 'Importing a pack is unavailable right now.' : undefined}
              onclick={(event: MouseEvent) => onImportPack?.(event.currentTarget as HTMLElement)}
            >
              <LibraryIcon name="import" size={15} />
              <span>Import pack…</span>
            </Button>
          </div>
        </section>
      {:else if ready}
        <div class="lib-empty-main">
          <h2>Select an item from the library</h2>
          <p>Choose an instance or world from the sidebar to review readiness and settings.</p>
        </div>
      {/if}
    </main>
  </div>
</div>

<style>
  .carbon-library {
    --lib-bg: #121416;
    --lib-panel: #191b1e;
    --lib-line: #303338;
    --lib-ink: #f4f5f6;
    --lib-dim: #a4a9b0;
    --lib-soft: #c5c9ce;
    --lib-hover: #24272b;
    --lib-pressed: #32363c;
    --lib-green: #84eaba;
    --lib-mark: #21352f;
    --lib-image-line: #ffffff1a;
    --lib-warn: #f5b971;
    --lib-font: var(--desktop-ui-font, 'Segoe UI Variable', 'Segoe UI', system-ui, sans-serif);
    --lib-mono-font: var(--desktop-code-font, ui-monospace, 'Cascadia Mono', Consolas, monospace);
    color-scheme: dark;
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--lib-bg);
    color: var(--lib-ink);
    font: 1rem/1.4 var(--lib-font);
  }

  .carbon-library[data-library-theme='light'] {
    color-scheme: light;
    --lib-bg: #ffffff;
    --lib-panel: #f5f6f7;
    --lib-line: #dcdfe3;
    --lib-ink: #212325;
    --lib-dim: #595f66;
    --lib-soft: #44484e;
    --lib-hover: #e9ebee;
    --lib-pressed: #ffffff;
    --lib-green: #096949;
    --lib-mark: #d9efe7;
    --lib-image-line: #0000001a;
    --lib-warn: #8a4b08;
  }

  .lib-notices {
    flex: none;
  }

  .lib-workspace {
    flex: 1 1 0;
    min-height: 0;
    display: flex;
  }

  .lib-split {
    width: 9px;
    margin: 0 -4px;
    position: relative;
    z-index: 2;
    cursor: col-resize;
    touch-action: none;
    flex: none;
  }

  .lib-split::before {
    content: '';
    display: block;
    width: 1px;
    height: 100%;
    margin: auto;
    background: var(--lib-line);
    transition: background-color 120ms, width 120ms;
  }

  .lib-split:hover::before,
  .lib-split:active::before,
  .lib-split:focus-visible::before {
    background: var(--lib-green);
    width: 2px;
  }

  .lib-split:focus-visible {
    outline: none;
  }

  .lib-main {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    padding: clamp(16px, 2vw, 32px);
    container-type: inline-size;
    scrollbar-width: thin;
    scrollbar-color: var(--lib-line) transparent;
    box-sizing: border-box;
  }

  .lib-nav-bar {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .lib-back-btn,
  .lib-history-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 5px 8px;
    margin-bottom: 12px;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--lib-soft);
    font: 550 0.9286rem/1 var(--lib-font);
    cursor: pointer;
    transition: background-color 120ms, color 120ms;
  }

  .lib-back-btn {
    display: none;
  }

  .lib-back-btn:hover,
  .lib-history-btn:hover {
    background: var(--lib-hover);
    color: var(--lib-ink);
  }

  .lib-back-btn:focus-visible,
  .lib-history-btn:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 1px;
  }

  .lib-below {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(235px, 28%);
    gap: clamp(22px, 3cqw, 48px);
    margin-top: 28px;
  }

  .lib-collection {
    min-width: 0;
  }

  .lib-tabs {
    display: flex;
    flex-wrap: wrap;
    gap: 0 24px;
    border-bottom: 1px solid var(--lib-line);
  }

  .lib-tab-btn {
    position: relative;
    padding: 10px 0;
    margin-bottom: -1px;
    border: 0;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    background: transparent;
    color: var(--lib-dim);
    font: 600 0.9643rem/1.2 var(--lib-font);
    cursor: pointer;
    transition: color 120ms, border-color 120ms;
  }

  .lib-tab-btn:hover {
    color: var(--lib-ink);
  }

  .lib-tab-btn[aria-selected='true'] {
    color: var(--lib-ink);
    border-bottom-color: var(--lib-green);
  }

  .lib-tab-btn:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 2px;
  }

  .lib-tabpanel {
    padding-top: 18px;
  }

  .lib-tabpanel[hidden] {
    display: none;
  }

  .lib-tabpanel:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 4px;
    border-radius: 6px;
  }

  .lib-detail-slot {
    min-width: 0;
  }

  .lib-readiness-card {
    padding: 14px 16px;
    border: 1px solid var(--lib-line);
    border-radius: 10px;
    background: var(--lib-panel);
  }

  .lib-readiness-card h3 {
    margin: 0 0 6px;
    font-size: 1.0714rem;
    font-weight: 650;
  }

  .lib-readiness-card p {
    margin: 4px 0 0;
    font-size: 0.9286rem;
    color: var(--lib-soft);
    overflow-wrap: anywhere;
  }

  .lib-progress {
    display: block;
    width: 100%;
    max-width: 320px;
    height: 6px;
    margin: 10px 0 4px;
    accent-color: var(--lib-green);
  }

  .lib-mono {
    font: 0.8571rem/1.4 var(--lib-mono-font);
    color: var(--lib-dim);
  }

  .lib-inline-error {
    color: var(--lib-warn);
    font-weight: 550;
  }

  .lib-muted {
    color: var(--lib-dim);
    font-size: 0.8929rem;
  }

  .lib-world-notes {
    margin-top: 12px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .lib-world-notes p {
    margin: 0;
  }

  .lib-visit-status {
    margin-top: 16px;
    padding: 10px 14px;
    border-radius: 9px;
    border: 1px solid var(--lib-line);
    background: var(--lib-panel);
  }

  .lib-visit-status p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .lib-visit-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
    margin-bottom: 3px;
    font-size: 0.8929rem;
  }

  .lib-visit-dim {
    color: var(--lib-dim);
    font-size: 0.8571rem;
  }

  .lib-visit-target {
    font-size: 0.9643rem;
    font-weight: 600;
    color: var(--lib-ink);
    margin-bottom: 2px;
  }

  .lib-dest-warning {
    margin: 10px 0 6px;
    padding: 8px 10px;
    border-radius: 7px;
    border: 1px solid var(--lib-line);
    background: var(--lib-panel);
    color: var(--lib-warn);
    font-size: 0.8929rem;
    line-height: 1.4;
  }

  .lib-unavailable-note p {
    margin: 0;
  }

  .lib-unavailable-note :global(.lib-inline-btn) {
    margin-top: 10px;
  }

  .lib-destinations {
    margin-top: 26px;
  }

  .lib-section-title {
    margin: 0;
    font-size: 1.3571rem;
    letter-spacing: -0.45px;
    font-weight: 650;
    overflow-wrap: anywhere;
  }

  .lib-subtabs {
    display: flex;
    flex-wrap: wrap;
    gap: 0 24px;
    border-bottom: 1px solid var(--lib-line);
    margin-top: 9px;
  }

  .lib-subtab-btn {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 11px 0;
    margin-bottom: -1px;
    border: 0;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    background: transparent;
    color: var(--lib-dim);
    font: 600 0.9286rem/1 var(--lib-font);
    cursor: pointer;
    transition: color 120ms, border-color 120ms;
  }

  .lib-subtab-btn:hover {
    color: var(--lib-ink);
  }

  .lib-subtab-btn[aria-pressed='true'] {
    color: var(--lib-ink);
    border-bottom-color: var(--lib-green);
  }

  .lib-subtab-btn:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: 2px;
  }

  .lib-subtab-count {
    font-size: 0.7857rem;
    line-height: 1.6364;
    padding: 0 6px;
    background: var(--lib-hover);
    border-radius: 6px;
  }

  .lib-subtab-btn[aria-pressed='true'] .lib-subtab-count {
    color: var(--lib-green);
    background: var(--lib-mark);
  }

  .lib-dest-row {
    display: flex;
    align-items: center;
    border-bottom: 1px solid var(--lib-line);
    gap: 12px;
    padding: 0 5px;
  }

  .lib-dest-row:hover,
  .lib-dest-row:focus-within {
    background: var(--lib-panel);
  }

  .lib-dest-body {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    width: 100%;
    min-height: 4.4286rem;
    padding-block: 0.3571rem;
    gap: 12px;
    min-width: 0;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--lib-ink);
    text-align: left;
    cursor: pointer;
  }

  .lib-dest-body:focus-visible {
    outline: 2px solid var(--lib-green);
    outline-offset: -2px;
  }

  .lib-dest-sprite {
    width: 34px;
    height: 34px;
    image-rendering: pixelated;
    flex: none;
    border-radius: 6px;
  }

  .lib-dest-mark {
    width: 34px;
    height: 34px;
    flex: none;
    border-radius: 7px;
    border: 1px solid var(--lib-line);
    background: var(--lib-panel);
    color: var(--lib-soft);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .lib-dest-copy {
    min-width: 0;
    flex: 1 1 auto;
  }

  .lib-dest-copy b,
  .lib-dest-copy small {
    display: block;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .lib-dest-copy b {
    font-size: 1rem;
    font-weight: 600;
  }

  .lib-dest-copy small,
  .lib-dest-last {
    font-size: 0.8571rem;
    color: var(--lib-dim);
    flex: none;
  }

  .lib-dest-row.chosen .lib-dest-copy b {
    color: var(--lib-green);
  }

  .lib-dest-empty,
  .lib-unavailable-note {
    margin: 12px 0 0;
    padding: 16px 12px;
    border-radius: 8px;
    border: 1px dashed var(--lib-line);
    color: var(--lib-dim);
    font-size: 0.9286rem;
    line-height: 1.45;
  }

  .lib-settings-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 12px;
  }

  .lib-settings-head h3 {
    margin: 0;
    font-size: 1.1429rem;
    font-weight: 650;
  }

  .lib-prop-list {
    margin: 0 0 16px;
  }

  .lib-prop-list > div {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 0;
    border-bottom: 1px solid var(--lib-line);
    font-size: 0.9286rem;
  }

  .lib-prop-list dt {
    color: var(--lib-dim);
  }

  .lib-prop-list dd {
    margin: 0;
    color: var(--lib-ink);
    overflow-wrap: anywhere;
  }

  .lib-settings-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 10px;
  }

  .carbon-library :global(.lib-inline-btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    min-height: 2.4286rem;
    padding: 0.3571rem 0.8571rem;
    border-radius: 7px;
    border: 1px solid var(--lib-line);
    background: var(--lib-hover);
    color: var(--lib-ink);
    font: 550 0.9286rem/1 var(--lib-font);
    cursor: pointer;
    transition: background-color 120ms, border-color 120ms;
  }

  .carbon-library :global(.lib-inline-btn:hover:not(:disabled)) {
    background: var(--lib-pressed);
    border-color: var(--lib-dim);
  }

  .carbon-library :global(.lib-inline-btn:disabled) {
    opacity: 0.55;
    cursor: default;
  }

  .carbon-library :global(.lib-inline-btn:focus-visible) {
    outline: 2px solid var(--lib-green);
    outline-offset: 2px;
  }

  .carbon-library :global(.lib-primary-empty-btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    min-height: 2.5714rem;
    padding: 0.3571rem 1rem;
    border-radius: 7px;
    border: 0;
    background: var(--lib-green);
    color: #102919;
    font: 650 0.9286rem/1 var(--lib-font);
    cursor: pointer;
  }

  .carbon-library[data-library-theme='light'] :global(.lib-primary-empty-btn) {
    color: #ffffff;
  }

  .carbon-library :global(.lib-primary-empty-btn:disabled) {
    opacity: 0.55;
    cursor: default;
  }

  .carbon-library :global(.lib-primary-empty-btn:focus-visible) {
    outline: 2px solid var(--lib-green);
    outline-offset: 2px;
  }

  .lib-empty-main {
    max-width: 460px;
    margin: clamp(24px, 7vh, 72px) auto;
    padding: 24px;
    border: 1px solid var(--lib-line);
    border-radius: 12px;
    background: var(--lib-panel);
  }

  .lib-empty-main h2 {
    margin: 0 0 8px;
    font-size: 1.4286rem;
    font-weight: 650;
  }

  .lib-empty-main p {
    margin: 0 0 16px;
    color: var(--lib-soft);
    font-size: 0.9643rem;
    line-height: 1.5;
  }

  .lib-empty-cta {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  /* Shared portaled Bits UI menu styling matching the approved study. */
  :global(.lib-popup) {
    --pop-panel: #191b1e;
    --pop-line: #303338;
    --pop-ink: #f4f5f6;
    --pop-dim: #a4a9b0;
    --pop-hover: #24272b;
    --pop-green: #84eaba;
    color-scheme: dark;
    z-index: 40;
    min-width: 184px;
    max-width: min(280px, calc(100vw - 16px));
    padding: 5px;
    border: 1px solid var(--pop-line);
    border-radius: 12px;
    background: var(--pop-panel);
    color: var(--pop-ink);
    box-shadow: 0 14px 50px #0004;
    font: 0.9286rem/1.35 var(--desktop-ui-font, 'Segoe UI Variable', 'Segoe UI', system-ui, sans-serif);
    outline: none;
  }

  :global(.lib-popup[data-library-theme='light']) {
    color-scheme: light;
    --pop-panel: #f5f6f7;
    --pop-line: #dcdfe3;
    --pop-ink: #212325;
    --pop-dim: #595f66;
    --pop-hover: #e9ebee;
    --pop-green: #096949;
  }

  :global(.lib-popup-heading) {
    padding: 6px 10px 4px;
    font-size: 0.7857rem;
    font-weight: 600;
    color: var(--pop-dim);
    user-select: none;
  }

  :global(.lib-popup-item) {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 8px 10px;
    border-radius: 7px;
    color: var(--pop-ink);
    font-size: 0.9286rem;
    cursor: pointer;
    user-select: none;
    outline: none;
    transition: background-color 100ms;
  }

  :global(.lib-popup-item[data-highlighted]) {
    background: var(--pop-hover);
  }

  :global(.lib-popup-item[data-disabled]) {
    opacity: 0.55;
    cursor: default;
  }

  :global(.lib-popup-copy) {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1 1 auto;
    overflow-wrap: anywhere;
  }

  :global(.lib-popup-copy small) {
    font-size: 0.8214rem;
    line-height: 1.3;
    color: var(--pop-dim);
  }

  :global(.lib-popup-check) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 15px;
    height: 15px;
    flex: none;
    color: var(--pop-green);
  }

  :global(.lib-popup-sep) {
    height: 1px;
    margin: 5px 6px;
    background: var(--pop-line);
  }

  @container (max-width: 52.143rem) {
    .lib-below {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @container (max-width: 32.8572rem) {
    .lib-dest-last {
      font-size: 0.7857rem;
    }
  }

  @media (max-width: 47.5rem) {
    .lib-split,
    .carbon-library:not(.detail-open) .lib-main,
    .carbon-library.detail-open :global(.lib-rail) {
      display: none;
    }

    .lib-back-btn {
      display: inline-flex;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .lib-split::before,
    .lib-back-btn,
    .lib-history-btn,
    .lib-tab-btn,
    .lib-subtab-btn,
    .carbon-library :global(.lib-inline-btn),
    :global(.lib-popup-item) {
      transition: none;
    }
  }

  @media (forced-colors: active) {
    .lib-split::before {
      background: CanvasText;
    }
    .lib-split:focus-visible::before {
      background: Highlight;
    }
    .lib-tab-btn[aria-selected='true'],
    .lib-subtab-btn[aria-pressed='true'] {
      border-bottom-color: Highlight;
    }
    :global(.lib-popup) {
      border-color: CanvasText;
      box-shadow: none;
    }
    :global(.lib-popup-item[data-highlighted]) {
      background: Highlight;
      color: HighlightText;
    }
  }
</style>
