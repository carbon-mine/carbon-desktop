<script lang="ts">
  import { onMount } from 'svelte'
  import type { ProfileMode } from '../personal'

  type Draft = { revision: string; name: string; version: string; numbers: string[] }
  type Prompt = Draft & { title: string; accept: string; versions: string[]; lockedVersion: boolean }
  let { prompt, mode, finish, validation, saving }: { validation: string; saving: boolean; prompt: Prompt; mode: ProfileMode; finish: (value: Draft | null) => void } = $props()
  let dialog: HTMLDialogElement
  let nameField: HTMLInputElement
  const MAX_NAME_SCALARS = 80
  const fields = [
    ['Maximum memory (MiB)', 512, 16384],
    ['Window width (px)', 320, 7680],
    ['Window height (px)', 240, 4320]
  ] as const
  onMount(() => {
    dialog.showModal()
    nameField.select()
    validateName()
    window.addEventListener('keydown', keydown, true)
    return () => {
      window.removeEventListener('keydown', keydown, true)
      dialog.close()
    }
  })
  function validateName() {
    const count = Array.from(nameField.value.trim()).length
    nameField.setCustomValidity(
      count > MAX_NAME_SCALARS ? 'Use a profile name of 1 to 80 characters.' : ''
    )
  }
  function cancel(event: Event) {
    event.preventDefault()
    if (!saving) finish(null)
  }
  function keydown(event: KeyboardEvent) {
    if (!dialog?.open || event.key !== 'Escape' || event.isComposing) return
    event.stopPropagation()
    if (event.defaultPrevented) return
    cancel(event)
  }
  function submit(event: SubmitEvent) {
    event.preventDefault()
    if (saving) return
    validateName()
    if (!nameField.reportValidity()) return
    const data = new FormData(event.currentTarget as HTMLFormElement)
    finish({
      revision: prompt.revision,
      name: nameField.value.trim(),
      version: String(data.get('version') ?? prompt.version),
      numbers: prompt.numbers.map((n, i) => String(data.get('n' + i) ?? n))
    })
  }
</script>

<dialog bind:this={dialog} aria-labelledby="instance-form-title" oncancel={cancel}>
  <form onsubmit={submit}>
    <h2 id="instance-form-title">{prompt.title}</h2>
    <label>Instance name
      <input bind:this={nameField} required pattern=".*\S.*" value={prompt.name} oninput={validateName} />
    </label>
    {#if mode !== 'clone'}
      <label>Minecraft version
        <select name="version" disabled={prompt.lockedVersion}>
          {#each prompt.versions as version}
            <option selected={version === prompt.version}>{version}</option>
          {/each}
        </select>
      </label>
      {#each fields as [label, min, max], i}
        <label>{label}
          <input type="number" name={'n' + i} {min} {max} required value={prompt.numbers[i]} />
        </label>
      {/each}
    {/if}
    {#if validation}<p role="alert">{validation}</p>{/if}
    <footer>
      <button disabled={saving} type="button" onclick={() => finish(null)}>Cancel</button>
      <button disabled={saving} type="submit">{prompt.accept}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(28rem, calc(100vw - 2rem));
    max-height: calc(100dvh - 2rem);
    padding: 1.4rem;
    border: 1px solid var(--desktop-line);
    border-radius: 1rem;
    background: var(--desktop-surface);
    color: var(--foreground);
  }
  dialog::backdrop { background: rgb(0 0 0 / 45%) }
  form, label { display: grid; gap: 1rem; min-width: 0 }
  label { gap: .3rem }
  h2 { font-size: 1.25rem }
  input, select, button {
    min-width: 0;
    padding: .55rem .7rem;
    font: inherit;
    color: inherit;
    background: var(--desktop-frame);
    border: 1px solid var(--desktop-control-line);
    border-radius: var(--desktop-radius-control);
  }
  footer { display: flex; flex-wrap: wrap; justify-content: end; gap: .5rem }
  button[type=submit] { color: var(--desktop-action-ink); background: var(--desktop-action) }
</style>
