<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { onDestroy, tick, untrack } from 'svelte'
  import { Dialog } from '../controls'
  import {
    memberKey,
    updateFolders,
    type Folder,
    type FolderAction,
    type FolderSnapshot,
    type Member,
    type Scope
  } from './folders'
  import LibraryIcon from './LibraryIcon.svelte'

  interface Props {
    scope: Scope
    snapshot: FolderSnapshot | null
    disabled: boolean
    items: { member: Member; label: string }[]
    onChanged: (snapshot: FolderSnapshot) => void
    onReload: () => void
  }

  type Stage =
    | { kind: 'browse' }
    | { kind: 'name'; id: string | null; originalLabel: string }
    | { kind: 'picker'; id: string }

  type StageOpener = 'create' | 'rename' | 'picker'

  let {
    scope,
    snapshot,
    disabled,
    items,
    onChanged,
    onReload
  }: Props = $props()

  const uid = $props.id()
  const nameInputId = `${uid}-folder-name`
  const nameHelpId = `${uid}-folder-name-help`

  let open = $state(false)
  let observedScope = $state<Scope | null>(null)
  let selectedId = $state<string | null>(null)
  let stage = $state<Stage>({ kind: 'browse' })
  let draftName = $state('')
  let checkedKeys = $state<string[]>([])
  let pending = $state(false)
  let error = $state('')
  let notice = $state('')
  let disposed = false

  let dialogContentEl = $state<HTMLElement | null>(null)
  let folderListEl = $state<HTMLDivElement | null>(null)
  let membersListEl = $state<HTMLDivElement | null>(null)
  let pickerListEl = $state<HTMLDivElement | null>(null)
  let createBtnEl = $state<HTMLButtonElement | null>(null)
  let renameBtnEl = $state<HTMLButtonElement | null>(null)
  let fileBtnEl = $state<HTMLButtonElement | null>(null)
  let moveUpBtnEl = $state<HTMLButtonElement | null>(null)
  let moveDownBtnEl = $state<HTMLButtonElement | null>(null)
  let nameInputEl = $state<HTMLInputElement | null>(null)
  let pickerCancelBtnEl = $state<HTMLButtonElement | null>(null)

  let modeLabel = $derived(scope === 'worlds' ? 'Worlds' : 'Instances')
  let scopedFolders = $derived<Folder[]>(
    snapshot ? snapshot.folders.filter((folder) => folder.scope === scope) : []
  )
  let selectedFolder = $derived<Folder | null>(
    scopedFolders.find((folder) => folder.id === selectedId) ?? null
  )
  let selectedIndex = $derived(
    selectedFolder ? scopedFolders.findIndex((folder) => folder.id === selectedFolder.id) : -1
  )
  let canMoveUp = $derived(selectedIndex > 0)
  let canMoveDown = $derived(selectedIndex >= 0 && selectedIndex < scopedFolders.length - 1)
  let writeDisabled = $derived(disabled || pending || !snapshot)

  let itemsByKey = $derived(
    new Map(items.map((item) => [memberKey(item.member), item]))
  )

  let filedByKey = $derived.by(() => {
    const map = new Map<string, { id: string; label: string }>()
    for (const folder of scopedFolders) {
      for (const entry of folder.members) {
        const key = memberKey(entry.member)
        if (!map.has(key)) {
          map.set(key, { id: folder.id, label: folder.label })
        }
      }
    }
    return map
  })

  let selectedMissingMembers = $derived<Member[]>(
    selectedFolder
      ? selectedFolder.members
          .filter((entry) => entry.resolution === 'missing')
          .map((entry) => entry.member)
      : []
  )

  let pickerId = $derived(stage.kind === 'picker' ? stage.id : null)
  let pickerFolder = $derived<Folder | null>(
    stage.kind === 'picker'
      ? (scopedFolders.find((folder) => folder.id === pickerId) ?? null)
      : null
  )

  let showReloadAction = $derived(
    !snapshot ||
      isStaleRevisionError(error) ||
      error.includes('Refresh the library')
  )

  onDestroy(() => {
    disposed = true
  })

  function isStaleRevisionError(message: string): boolean {
    return message.startsWith('Folders changed in another window')
  }

  function errorText(reason: unknown): string {
    if (typeof reason === 'string' && reason.trim()) return reason
    if (reason instanceof Error && reason.message.trim()) return reason.message
    return 'Could not update library folders.'
  }

  function memberLabel(member: Member): string {
    const item = itemsByKey.get(memberKey(member))
    if (item) return item.label
    return member.kind === 'world' ? member.directory : `Instance ${member.id}`
  }

  function stageOpener(current: Stage): StageOpener | null {
    if (current.kind === 'browse') return null
    if (current.kind === 'picker') return 'picker'
    return current.id === null ? 'create' : 'rename'
  }

  function openerButton(opener: StageOpener): HTMLButtonElement | null {
    if (opener === 'create') return createBtnEl
    if (opener === 'rename') return renameBtnEl
    return fileBtnEl
  }

  function focusElementIfEnabled(element: HTMLElement | null | undefined): boolean {
    if (!element || !element.isConnected) return false
    if ('disabled' in element && (element as HTMLButtonElement).disabled) return false
    element.focus()
    return true
  }

  function focusSelectedOption(): boolean {
    if (!folderListEl || !selectedId) return false
    const buttons = Array.from(folderListEl.querySelectorAll<HTMLButtonElement>('[role="option"]'))
    const match = buttons.find((button) => button.dataset.folderId === selectedId)
    return focusElementIfEnabled(match)
  }

  function restoreBrowseFocus(opener: StageOpener | null) {
    if (opener && focusElementIfEnabled(openerButton(opener))) return
    if (focusSelectedOption()) return
    if (focusElementIfEnabled(createBtnEl)) return
    dialogContentEl?.focus()
  }

  function handleOpenChange(next: boolean) {
    open = next
    if (next) {
      observedScope = scope
      stage = { kind: 'browse' }
      draftName = ''
      checkedKeys = []
      error = ''
      notice = ''
      selectedId = scopedFolders[0]?.id ?? null
    } else {
      stage = { kind: 'browse' }
      draftName = ''
      checkedKeys = []
      error = ''
      notice = ''
    }
  }

  $effect(() => {
    if (!open) return
    const currentScope = scope
    const folders = scopedFolders
    const currentSnapshot = snapshot

    untrack(() => {
      if (observedScope !== null && observedScope !== currentScope) {
        observedScope = currentScope
        stage = { kind: 'browse' }
        draftName = ''
        checkedKeys = []
        error = ''
        notice = ''
        selectedId = folders[0]?.id ?? null
        return
      }
      observedScope = currentScope

      if (!currentSnapshot) {
        if (stage.kind !== 'browse') {
          stage = { kind: 'browse' }
          draftName = ''
          checkedKeys = []
        }
        selectedId = null
        return
      }

      if (stage.kind === 'name' && stage.id !== null) {
        const stageId = stage.id
        const current = folders.find((folder) => folder.id === stageId)
        if (!current) {
          stage = { kind: 'browse' }
          draftName = ''
        } else if (current.label !== stage.originalLabel) {
          stage = { kind: 'browse' }
          draftName = ''
          error =
            'This folder was renamed in another window. Choose Rename to edit its current name.'
        }
      } else if (stage.kind === 'picker') {
        const stageId = stage.id
        const current = folders.find((folder) => folder.id === stageId)
        if (!current) {
          stage = { kind: 'browse' }
          checkedKeys = []
        }
      }

      if (selectedId === null || !folders.some((folder) => folder.id === selectedId)) {
        selectedId = folders[0]?.id ?? null
      }
    })
  })

  async function beginCreate() {
    if (writeDisabled) return
    stage = { kind: 'name', id: null, originalLabel: '' }
    draftName = ''
    error = ''
    notice = ''
    await tick()
    nameInputEl?.focus()
  }

  async function beginRename(folder: Folder) {
    if (writeDisabled) return
    stage = { kind: 'name', id: folder.id, originalLabel: folder.label }
    draftName = folder.label
    error = ''
    notice = ''
    await tick()
    nameInputEl?.focus()
    nameInputEl?.select()
  }

  async function beginPicker(folder: Folder) {
    if (writeDisabled) return
    stage = { kind: 'picker', id: folder.id }
    checkedKeys = []
    error = ''
    notice = ''
    await tick()
    const firstCheckbox = pickerListEl?.querySelector<HTMLInputElement>(
      'input[type="checkbox"]:not(:disabled)'
    )
    if (!focusElementIfEnabled(firstCheckbox)) {
      if (!focusElementIfEnabled(pickerCancelBtnEl)) {
        dialogContentEl?.focus()
      }
    }
  }

  async function cancelStage() {
    const opener = stageOpener(stage)
    if (!opener) return
    stage = { kind: 'browse' }
    draftName = ''
    checkedKeys = []
    error = ''
    await tick()
    if (!disposed && open) {
      restoreBrowseFocus(opener)
    }
  }

  function handleEscapeKeydown(event: KeyboardEvent) {
    if (stage.kind !== 'browse') {
      event.preventDefault()
      void cancelStage()
    }
  }

  function handleFolderListKeydown(event: KeyboardEvent, index: number) {
    const count = scopedFolders.length
    if (count === 0) return
    let nextIndex = -1
    if (event.key === 'ArrowDown') nextIndex = Math.min(index + 1, count - 1)
    else if (event.key === 'ArrowUp') nextIndex = Math.max(index - 1, 0)
    else if (event.key === 'Home') nextIndex = 0
    else if (event.key === 'End') nextIndex = count - 1
    else return

    event.preventDefault()
    const nextFolder = scopedFolders[nextIndex]
    if (!nextFolder) return
    selectedId = nextFolder.id
    const buttons = folderListEl?.querySelectorAll<HTMLButtonElement>('[role="option"]')
    buttons?.[nextIndex]?.focus()
  }

  function togglePick(key: string) {
    if (checkedKeys.includes(key)) {
      checkedKeys = checkedKeys.filter((entry) => entry !== key)
    } else {
      checkedKeys = [...checkedKeys, key]
    }
  }

  async function runAction(
    action: FolderAction,
    successNotice: string,
    focusAfter?: StageOpener | 'remove' | 'member' | 'moveUp' | 'moveDown'
  ) {
    if (pending || disabled) return
    const observed = snapshot
    if (!observed) {
      error = 'Refresh the library before changing folders.'
      return
    }
    const previousScopedIds = new Set(scopedFolders.map((folder) => folder.id))
    const previousIndex = selectedIndex

    pending = true
    error = ''
    notice = ''
    try {
      const updated = await updateFolders(observed, action)
      if (action.kind === 'create') {
        const created = updated.folders.find(
          (folder) => folder.scope === scope && !previousScopedIds.has(folder.id)
        )
        if (created) selectedId = created.id
      } else if (action.kind === 'remove') {
        const remaining = updated.folders.filter((folder) => folder.scope === scope)
        const fallback =
          remaining.length > 0
            ? remaining[Math.min(Math.max(previousIndex, 0), remaining.length - 1)]
            : null
        selectedId = fallback?.id ?? null
      }
      if (!disposed) {
        stage = { kind: 'browse' }
        draftName = ''
        checkedKeys = []
        notice = successNotice
        pending = false
      }
      onChanged(updated)
      if (!disposed && open && focusAfter) {
        await tick()
        if (disposed || !open) return
        if (focusAfter === 'remove') {
          if (!focusSelectedOption() && !focusElementIfEnabled(createBtnEl)) {
            dialogContentEl?.focus()
          }
        } else if (focusAfter === 'member') {
          const nextMemberButton = membersListEl?.querySelector<HTMLButtonElement>(
            'button:not(:disabled)'
          )
          if (!focusElementIfEnabled(nextMemberButton)) {
            restoreBrowseFocus('picker')
          }
        } else if (focusAfter === 'moveUp') {
          if (
            !focusElementIfEnabled(moveUpBtnEl) &&
            !focusElementIfEnabled(moveDownBtnEl) &&
            !focusSelectedOption()
          ) {
            dialogContentEl?.focus()
          }
        } else if (focusAfter === 'moveDown') {
          if (
            !focusElementIfEnabled(moveDownBtnEl) &&
            !focusElementIfEnabled(moveUpBtnEl) &&
            !focusSelectedOption()
          ) {
            dialogContentEl?.focus()
          }
        } else if (focusAfter === 'create') {
          if (!focusSelectedOption()) restoreBrowseFocus('create')
        } else {
          restoreBrowseFocus(focusAfter)
        }
      }
    } catch (reason) {
      if (disposed) return
      const message = errorText(reason)
      error = message
      notice = ''
      // Never replay a rejected write against a newer revision; reload for an explicit retry.
      if (isStaleRevisionError(message)) {
        onReload()
      }
    } finally {
      pending = false
    }
  }

  function submitName(event: SubmitEvent) {
    event.preventDefault()
    if (stage.kind !== 'name' || writeDisabled) return
    if (stage.id === null) {
      void runAction(
        { kind: 'create', scope, label: draftName },
        'Folder created in this mode.',
        'create'
      )
    } else {
      void runAction(
        { kind: 'rename', id: stage.id, label: draftName },
        'Folder renamed. Its members keep their places.',
        'rename'
      )
    }
  }

  function submitPicker(event: SubmitEvent) {
    event.preventDefault()
    if (stage.kind !== 'picker' || !pickerFolder || writeDisabled) return
    const selectedSet = new Set(checkedKeys)
    const members = items
      .filter((item) => {
        const key = memberKey(item.member)
        return selectedSet.has(key) && filedByKey.get(key)?.id !== pickerFolder.id
      })
      .map((item) => item.member)
    void runAction(
      { kind: 'file', id: pickerFolder.id, members },
      'Selected items filed in this folder.',
      'picker'
    )
  }

  function moveSelected(delta: -1 | 1) {
    if (!selectedFolder || writeDisabled) return
    const target = selectedIndex + delta
    if (target < 0 || target >= scopedFolders.length) return
    void runAction(
      { kind: 'reorder', id: selectedFolder.id, index: target },
      'Folder order saved for this mode.',
      delta === -1 ? 'moveUp' : 'moveDown'
    )
  }

  function removeSelected() {
    if (!selectedFolder || writeDisabled) return
    void runAction(
      { kind: 'remove', id: selectedFolder.id },
      'Folder removed. Its members returned to Ungrouped.',
      'remove'
    )
  }

  function handleMemberAction(folderId: string, entry: Folder['members'][number]) {
    if (writeDisabled || entry.resolution === 'unknown') return
    if (entry.resolution === 'missing') {
      void runAction(
        { kind: 'pruneMissing', id: folderId, members: [entry.member] },
        'Missing reference removed from the folder.',
        'member'
      )
    } else {
      void runAction(
        { kind: 'unfile', id: folderId, members: [entry.member] },
        'Item returned to Ungrouped.',
        'member'
      )
    }
  }

  function pruneAllMissing() {
    if (!selectedFolder || writeDisabled || selectedMissingMembers.length === 0) return
    void runAction(
      { kind: 'pruneMissing', id: selectedFolder.id, members: selectedMissingMembers },
      'Missing references removed from the folder.',
      'member'
    )
  }

  function handleManualReload() {
    error = ''
    notice = ''
    onReload()
  }
</script>

<Dialog.Root bind:open onOpenChange={handleOpenChange}>
  <Dialog.Trigger
    type="button"
    class="fm-trigger"
    aria-label="Manage folders"
    title="Manage folders"
    disabled={disabled || !snapshot}
  >
    <LibraryIcon name="folder" size={16} />
  </Dialog.Trigger>

  <Dialog.Portal>
    <Dialog.Overlay class="fm-scrim" />
    <Dialog.Content
      bind:ref={dialogContentEl}
      class="fm-dialog"
      tabindex={-1}
      onEscapeKeydown={handleEscapeKeydown}
    >
      <header class="fm-header">
        <div class="fm-header-copy">
          <Dialog.Title class="fm-title">Library folders · {modeLabel}</Dialog.Title>
          <Dialog.Description class="fm-desc">
            Folders group the library. Filing, renaming, reordering or removing one never renames a
            world directory, moves a save or changes a launch preference.
          </Dialog.Description>
        </div>
        <Dialog.Close type="button" class="fm-close-icon" aria-label="Close library folders">
          <LibraryIcon name="x" size={15} />
        </Dialog.Close>
      </header>

      <div class="fm-body">
        {#if !snapshot}
          <div class="fm-empty-box">
            <p>Folder data is unavailable right now. Reload folders before making changes.</p>
          </div>
        {:else if stage.kind === 'name'}
          <form class="fm-stage" onsubmit={submitName}>
            <label class="fm-field-label" for={nameInputId}>Folder name</label>
            <p class="fm-muted" id={nameHelpId}>
              {stage.id === null
                ? 'New folder name. Labels are unique within this mode.'
                : 'Renaming a folder keeps its members in place.'}
            </p>
            <input
              bind:this={nameInputEl}
              id={nameInputId}
              class="fm-input"
              type="text"
              autocomplete="off"
              spellcheck={false}
              placeholder="Folder name"
              aria-describedby={nameHelpId}
              disabled={writeDisabled}
              bind:value={draftName}
            />
            <div class="fm-btn-row">
              <button type="submit" class="fm-btn fm-btn-primary" disabled={writeDisabled}>
                {stage.id === null ? 'Create folder' : 'Rename folder'}
              </button>
              <button
                type="button"
                class="fm-btn"
                aria-label="Cancel folder change"
                onclick={() => void cancelStage()}
              >
                Cancel
              </button>
            </div>
          </form>
        {:else if stage.kind === 'picker' && pickerFolder}
          <form class="fm-stage" onsubmit={submitPicker}>
            <h3 class="fm-subheading">File items into “{pickerFolder.label}”</h3>
            <p class="fm-muted">
              Choose one or more items. Filing moves an item out of its previous folder. Only items
              that resolve now are listed.
            </p>

            {#if items.length === 0}
              <p class="fm-muted">No items to file in this mode.</p>
            {:else}
              <div
                class="fm-picker-list"
                role="group"
                aria-label={`Items to file into ${pickerFolder.label}`}
                bind:this={pickerListEl}
              >
                {#each items as item (memberKey(item.member))}
                  {@const key = memberKey(item.member)}
                  {@const currentFolder = filedByKey.get(key) ?? null}
                  {@const already = currentFolder?.id === pickerFolder.id}
                  {@const folderText = currentFolder ? currentFolder.label : 'Ungrouped'}
                  {@const checked = checkedKeys.includes(key)}
                  <label class="fm-pick-row" class:is-disabled={writeDisabled || already}>
                    <input
                      type="checkbox"
                      class="fm-checkbox"
                      {checked}
                      disabled={writeDisabled || already}
                      aria-label={`${item.label}, ${folderText}${already ? ', already in this folder' : ''}`}
                      onchange={() => togglePick(key)}
                    />
                    <span class="fm-pick-copy">
                      <b>{item.label}</b>
                      <small>{folderText}{already ? ' · Already in this folder' : ''}</small>
                    </span>
                  </label>
                {/each}
              </div>
            {/if}

            <div class="fm-btn-row">
              <button
                type="submit"
                class="fm-btn fm-btn-primary"
                aria-label="File selected items in this folder"
                disabled={writeDisabled}
              >
                File selected
              </button>
              <button
                bind:this={pickerCancelBtnEl}
                type="button"
                class="fm-btn"
                aria-label="Cancel filing items"
                onclick={() => void cancelStage()}
              >
                Cancel
              </button>
            </div>
          </form>
        {:else}
          <div class="fm-stage">
            <div class="fm-toolbar">
              <button
                bind:this={createBtnEl}
                type="button"
                class="fm-btn"
                disabled={writeDisabled}
                onclick={() => void beginCreate()}
              >
                <LibraryIcon name="plus" size={14} />
                <span>New folder</span>
              </button>
            </div>

            {#if scopedFolders.length === 0}
              <p class="fm-muted">No folders in {modeLabel}. Library items stay in Ungrouped.</p>
            {:else}
              <div
                class="fm-folder-list"
                role="listbox"
                aria-label={`Folders in ${modeLabel}`}
                bind:this={folderListEl}
              >
                {#each scopedFolders as folder, index (folder.id)}
                  {@const isSelected = selectedId === folder.id}
                  <button
                    type="button"
                    role="option"
                    class="fm-folder-row"
                    aria-selected={isSelected}
                    aria-label={`${folder.label} folder, ${modeLabel}`}
                    data-folder-id={folder.id}
                    disabled={writeDisabled}
                    onclick={() => {
                      selectedId = folder.id
                    }}
                    onkeydown={(event) => handleFolderListKeydown(event, index)}
                  >
                    <LibraryIcon name="folder" size={14} />
                    <span class="fm-folder-name">{folder.label}</span>
                    <span class="fm-count" aria-hidden="true">{folder.members.length}</span>
                  </button>
                {/each}
              </div>
            {/if}

            {#if selectedFolder}
              <div class="fm-btn-row" role="group" aria-label={`Actions for ${selectedFolder.label}`}>
                <button
                  bind:this={renameBtnEl}
                  type="button"
                  class="fm-btn"
                  aria-label={`Rename ${selectedFolder.label} folder`}
                  disabled={writeDisabled}
                  onclick={() => void beginRename(selectedFolder)}
                >
                  Rename
                </button>
                <button
                  bind:this={fileBtnEl}
                  type="button"
                  class="fm-btn"
                  aria-label="File items in this folder"
                  disabled={writeDisabled}
                  onclick={() => void beginPicker(selectedFolder)}
                >
                  File items…
                </button>
                <button
                  bind:this={moveUpBtnEl}
                  type="button"
                  class="fm-btn"
                  aria-label="Move folder up"
                  disabled={writeDisabled || !canMoveUp}
                  onclick={() => moveSelected(-1)}
                >
                  Move up
                </button>
                <button
                  bind:this={moveDownBtnEl}
                  type="button"
                  class="fm-btn"
                  aria-label="Move folder down"
                  disabled={writeDisabled || !canMoveDown}
                  onclick={() => moveSelected(1)}
                >
                  Move down
                </button>
                <button
                  type="button"
                  class="fm-btn"
                  aria-label={`Remove ${selectedFolder.label} folder`}
                  disabled={writeDisabled}
                  onclick={removeSelected}
                >
                  Remove folder
                </button>
              </div>

              <section class="fm-members" aria-label={`${selectedFolder.label} members`}>
                <h3 class="fm-subheading">{selectedFolder.members.length} {selectedFolder.members.length === 1 ? 'member' : 'members'}</h3>

                {#if selectedFolder.members.length === 0}
                  <p class="fm-muted">This folder is empty.</p>
                {:else}
                  <div class="fm-member-list" bind:this={membersListEl}>
                    {#each selectedFolder.members as entry (memberKey(entry.member))}
                      {@const name = memberLabel(entry.member)}
                      {@const isMissing = entry.resolution === 'missing'}
                      {@const isUnknown = entry.resolution === 'unknown'}
                      {@const actionText = isMissing ? 'Remove from folder' : 'Unfile'}
                      {@const noteText = isMissing
                        ? 'Missing'
                        : isUnknown
                          ? 'Unknown · Refresh to check'
                          : 'Available'}
                      <div class="fm-member-row" role="group" aria-label={name}>
                        <div class="fm-member-copy">
                          <span class="fm-member-name">{name}</span>
                          <span
                            class="fm-member-note"
                            class:is-warn={isMissing || isUnknown}
                          >
                            {noteText}
                          </span>
                        </div>
                        <button
                          type="button"
                          class="fm-btn fm-btn-compact"
                          aria-label={`${actionText} ${name}`}
                          disabled={writeDisabled || isUnknown}
                          onclick={() => handleMemberAction(selectedFolder.id, entry)}
                        >
                          {actionText}
                        </button>
                      </div>
                    {/each}
                  </div>
                {/if}

                {#if selectedMissingMembers.length > 0}
                  <div class="fm-prune-row">
                    <button
                      type="button"
                      class="fm-btn"
                      aria-label="Remove missing references from this folder"
                      disabled={writeDisabled}
                      onclick={pruneAllMissing}
                    >
                      Remove missing references
                    </button>
                  </div>
                {/if}
              </section>

              <p class="fm-muted">
                An item leaves its previous folder when filed. Removing a folder returns every
                member to Ungrouped and deletes nothing.
              </p>
            {/if}
          </div>
        {/if}
      </div>

      {#if error}
        <div class="fm-alert" role="alert">
          <LibraryIcon name="alert" size={15} />
          <div class="fm-alert-copy">
            <p>{error}</p>
            {#if showReloadAction}
              <button
                type="button"
                class="fm-btn fm-btn-compact"
                disabled={pending}
                onclick={handleManualReload}
              >
                <LibraryIcon name="refresh" size={13} />
                <span>Reload folders</span>
              </button>
            {/if}
          </div>
        </div>
      {/if}

      {#if notice}
        <p class="fm-status" role="status" aria-live="polite">{notice}</p>
      {/if}

      <footer class="fm-footer">
        {#if !snapshot && !error}
          <button
            type="button"
            class="fm-btn"
            disabled={pending}
            onclick={handleManualReload}
          >
            <LibraryIcon name="refresh" size={14} />
            <span>Reload folders</span>
          </button>
        {/if}
        <Dialog.Close type="button" class="fm-close-btn">Close</Dialog.Close>
      </footer>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  :global(.fm-trigger) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 2.5714rem;
    height: 2.5714rem;
    padding: 0;
    flex: none;
    border: 1px solid var(--lib-line, var(--desktop-line, #303338));
    border-radius: 7px;
    background: var(--lib-bg, var(--desktop-surface, #121416));
    color: var(--lib-soft, var(--desktop-muted, #c5c9ce));
    cursor: pointer;
    transition: background-color 120ms, color 120ms, border-color 120ms;
  }

  :global(.fm-trigger:hover:not(:disabled)) {
    background: var(--lib-hover, var(--desktop-hover, #24272b));
    color: var(--lib-ink, var(--foreground, #f4f5f6));
  }

  :global(.fm-trigger[data-state='open']) {
    background: var(--lib-mark, var(--desktop-selected, #21352f));
    color: var(--lib-green, var(--desktop-focus, #84eaba));
    border-color: var(--lib-green, var(--desktop-focus, #84eaba));
  }

  :global(.fm-trigger:disabled) {
    opacity: 0.5;
    cursor: default;
  }

  :global(.fm-trigger:focus-visible) {
    outline: 2px solid var(--lib-green, var(--desktop-focus, #84eaba));
    outline-offset: 1px;
  }

  :global(.fm-scrim) {
    position: fixed;
    inset: 0;
    z-index: 500;
    background: rgb(0 0 0 / 0.58);
  }

  :global(.fm-dialog) {
    --fm-bg: #ffffff;
    --fm-panel: #f5f6f7;
    --fm-line: #dcdfe3;
    --fm-ink: #212325;
    --fm-dim: #595f66;
    --fm-soft: #44484e;
    --fm-hover: #e9ebee;
    --fm-pressed: #ffffff;
    --fm-green: #096949;
    --fm-green-ink: #ffffff;
    --fm-green-hover: #075339;
    --fm-mark: #d9efe7;
    --fm-warn: #8a4b08;
    --fm-warn-bg: #fcf4d6;
    --fm-warn-line: #d4b04c;
    --fm-font: var(--desktop-ui-font, 'Segoe UI Variable', 'Segoe UI', system-ui, sans-serif);
    color-scheme: light;
    position: fixed;
    inset: 50% auto auto 50%;
    translate: -50% -50%;
    z-index: 501;
    width: min(520px, calc(100vw - 24px));
    max-height: min(640px, calc(100dvh - 24px));
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border: 1px solid var(--fm-line);
    border-radius: 12px;
    background: var(--fm-panel);
    color: var(--fm-ink);
    box-shadow: 0 16px 48px rgb(0 0 0 / 0.32);
    font: 0.9643rem/1.45 var(--fm-font);
    outline: none;
    box-sizing: border-box;
  }

  :global(:root[data-carbon-theme='dark'] .fm-dialog),
  :global(.dark .fm-dialog) {
    --fm-bg: #121416;
    --fm-panel: #191b1e;
    --fm-line: #303338;
    --fm-ink: #f4f5f6;
    --fm-dim: #a4a9b0;
    --fm-soft: #c5c9ce;
    --fm-hover: #24272b;
    --fm-pressed: #32363c;
    --fm-green: #84eaba;
    --fm-green-ink: #102919;
    --fm-green-hover: #b7ffd6;
    --fm-mark: #21352f;
    --fm-warn: #f5b971;
    --fm-warn-bg: #2a2117;
    --fm-warn-line: #6e4f28;
    color-scheme: dark;
  }

  .fm-header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 18px 18px 14px;
    border-bottom: 1px solid var(--fm-line);
    flex: none;
  }

  .fm-header-copy {
    min-width: 0;
    flex: 1 1 auto;
  }

  :global(.fm-title) {
    margin: 0;
    font-size: 1.1429rem;
    font-weight: 650;
    line-height: 1.3;
    color: var(--fm-ink);
    overflow-wrap: anywhere;
  }

  :global(.fm-desc) {
    margin: 5px 0 0;
    font-size: 0.8929rem;
    line-height: 1.45;
    color: var(--fm-dim);
    overflow-wrap: anywhere;
  }

  :global(.fm-close-icon) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 2.1429rem;
    height: 2.1429rem;
    padding: 0;
    flex: none;
    border: 0;
    border-radius: 7px;
    background: transparent;
    color: var(--fm-soft);
    cursor: pointer;
    transition: background-color 120ms, color 120ms;
  }

  :global(.fm-close-icon:hover) {
    background: var(--fm-hover);
    color: var(--fm-ink);
  }

  :global(.fm-close-icon:focus-visible) {
    outline: 2px solid var(--fm-green);
    outline-offset: 1px;
  }

  .fm-body {
    flex: 1 1 auto;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 16px 18px;
    scrollbar-width: thin;
    scrollbar-color: var(--fm-line) transparent;
  }

  .fm-stage {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  .fm-toolbar,
  .fm-btn-row,
  .fm-prune-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .fm-empty-box {
    padding: 12px 14px;
    border: 1px solid var(--fm-line);
    border-radius: 8px;
    background: var(--fm-bg);
    color: var(--fm-soft);
  }

  .fm-empty-box p,
  .fm-muted,
  .fm-alert-copy p,
  .fm-status {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .fm-muted {
    font-size: 0.8929rem;
    line-height: 1.45;
    color: var(--fm-dim);
  }

  .fm-field-label,
  .fm-subheading {
    margin: 0;
    font-size: 0.9643rem;
    font-weight: 650;
    color: var(--fm-ink);
    overflow-wrap: anywhere;
  }

  .fm-input {
    width: 100%;
    min-width: 0;
    min-height: 2.5714rem;
    height: auto;
    padding: 0.4286rem 0.7857rem;
    border: 1px solid var(--fm-line);
    border-radius: 7px;
    background: var(--fm-bg);
    color: var(--fm-ink);
    font: 0.9643rem/1.4 var(--fm-font);
    box-sizing: border-box;
  }

  .fm-input::placeholder {
    color: var(--fm-dim);
  }

  .fm-input:focus-visible {
    outline: 2px solid var(--fm-green);
    outline-offset: 1px;
    border-color: var(--fm-green);
  }

  .fm-input:disabled {
    opacity: 0.55;
  }

  .fm-btn,
  :global(.fm-close-btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-height: 2.2857rem;
    padding: 5px 12px;
    border: 1px solid var(--fm-line);
    border-radius: 7px;
    background: var(--fm-hover);
    color: var(--fm-ink);
    font: 550 0.9286rem/1.25 var(--fm-font);
    cursor: pointer;
    transition: background-color 120ms, border-color 120ms, color 120ms;
  }

  .fm-btn-compact {
    min-height: 2rem;
    padding: 4px 10px;
    font-size: 0.8929rem;
    flex: none;
  }

  .fm-btn:hover:not(:disabled),
  :global(.fm-close-btn:hover:not(:disabled)) {
    background: var(--fm-pressed);
    border-color: var(--fm-dim);
  }

  .fm-btn-primary {
    border-color: transparent;
    background: var(--fm-green);
    color: var(--fm-green-ink);
    font-weight: 650;
  }

  .fm-btn-primary:hover:not(:disabled) {
    border-color: transparent;
    background: var(--fm-green-hover);
  }

  .fm-btn:disabled,
  :global(.fm-close-btn:disabled) {
    opacity: 0.5;
    cursor: default;
  }

  .fm-btn:focus-visible,
  :global(.fm-close-btn:focus-visible) {
    outline: 2px solid var(--fm-green);
    outline-offset: 2px;
  }

  .fm-folder-list,
  .fm-picker-list {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 4px;
    border: 1px solid var(--fm-line);
    border-radius: 9px;
    background: var(--fm-bg);
    max-height: 210px;
    overflow-y: auto;
    scrollbar-width: thin;
    scrollbar-color: var(--fm-line) transparent;
  }

  .fm-picker-list {
    max-height: 260px;
  }

  .fm-folder-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-width: 0;
    min-height: 2.4286rem;
    padding: 6px 10px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--fm-ink);
    font: 550 0.9643rem/1.3 var(--fm-font);
    text-align: left;
    cursor: pointer;
    transition: background-color 120ms, color 120ms;
  }

  .fm-folder-row:hover:not(:disabled) {
    background: var(--fm-hover);
  }

  .fm-folder-row[aria-selected='true'] {
    background: var(--fm-mark);
    color: var(--fm-ink);
  }

  .fm-folder-row:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .fm-folder-row:focus-visible {
    outline: 2px solid var(--fm-green);
    outline-offset: -2px;
  }

  .fm-folder-name {
    min-width: 0;
    flex: 1 1 auto;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .fm-count {
    flex: none;
    font-size: 0.8571rem;
    font-variant-numeric: tabular-nums;
    color: var(--fm-dim);
  }

  .fm-pick-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 7px 9px;
    border-radius: 6px;
    cursor: pointer;
    transition: background-color 120ms;
  }

  .fm-pick-row:hover:not(.is-disabled) {
    background: var(--fm-hover);
  }

  .fm-pick-row.is-disabled {
    opacity: 0.6;
    cursor: default;
  }

  .fm-checkbox {
    margin: 2px 0 0;
    width: 15px;
    height: 15px;
    flex: none;
    accent-color: var(--fm-green);
    cursor: pointer;
  }

  .fm-checkbox:disabled {
    cursor: default;
  }

  .fm-checkbox:focus-visible {
    outline: 2px solid var(--fm-green);
    outline-offset: 2px;
  }

  .fm-pick-copy {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
    flex: 1 1 auto;
  }

  .fm-pick-copy b {
    font-size: 0.9643rem;
    font-weight: 550;
    color: var(--fm-ink);
    overflow-wrap: anywhere;
  }

  .fm-pick-copy small {
    font-size: 0.8571rem;
    color: var(--fm-dim);
    overflow-wrap: anywhere;
  }

  .fm-members {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--fm-line);
    min-width: 0;
  }

  .fm-member-list {
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--fm-line);
  }

  .fm-member-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 8px 0;
    border-bottom: 1px solid var(--fm-line);
    min-width: 0;
  }

  .fm-member-copy {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1 1 auto;
  }

  .fm-member-name {
    font-size: 0.9643rem;
    font-weight: 550;
    color: var(--fm-ink);
    overflow-wrap: anywhere;
  }

  .fm-member-note {
    font-size: 0.8571rem;
    color: var(--fm-dim);
    overflow-wrap: anywhere;
  }

  .fm-member-note.is-warn {
    color: var(--fm-warn);
  }

  .fm-alert {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 10px 18px;
    border-top: 1px solid var(--fm-warn-line);
    background: var(--fm-warn-bg);
    color: var(--fm-warn);
    font-size: 0.8929rem;
    line-height: 1.4;
    flex: none;
  }

  .fm-alert-copy {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    min-width: 0;
    flex: 1 1 auto;
  }

  .fm-status {
    padding: 8px 18px;
    border-top: 1px solid var(--fm-line);
    background: var(--fm-bg);
    color: var(--fm-soft);
    font-size: 0.8929rem;
    line-height: 1.4;
    flex: none;
  }

  .fm-footer {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 18px;
    border-top: 1px solid var(--fm-line);
    flex: none;
  }

  @media (max-width: 30rem) {
    .fm-header {
      padding: 14px 14px 12px;
    }

    .fm-body {
      padding: 12px 14px;
    }

    .fm-alert,
    .fm-status {
      padding-inline: 14px;
    }

    .fm-footer {
      padding: 10px 14px;
    }

    .fm-member-row {
      flex-direction: column;
      align-items: flex-start;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    :global(.fm-trigger),
    :global(.fm-close-icon),
    .fm-btn,
    :global(.fm-close-btn),
    .fm-folder-row,
    .fm-pick-row {
      transition: none;
    }
  }

  @media (forced-colors: active) {
    :global(.fm-trigger),
    :global(.fm-dialog),
    .fm-folder-list,
    .fm-picker-list,
    .fm-input,
    .fm-btn,
    :global(.fm-close-btn),
    .fm-alert {
      border-color: CanvasText;
      box-shadow: none;
    }

    .fm-folder-row[aria-selected='true'] {
      outline: 2px solid Highlight;
      outline-offset: -2px;
    }

    .fm-btn-primary {
      border: 1px solid ButtonText;
    }

    :global(.fm-trigger:focus-visible),
    :global(.fm-close-icon:focus-visible),
    :global(.fm-close-btn:focus-visible),
    .fm-btn:focus-visible,
    .fm-input:focus-visible,
    .fm-folder-row:focus-visible,
    .fm-checkbox:focus-visible {
      outline-color: Highlight;
    }
  }
</style>
