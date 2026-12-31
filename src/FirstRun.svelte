<script lang="ts">
  import { onMount } from 'svelte'
  import { invoke } from '@tauri-apps/api/core'
  import App from './App.svelte'

  type Preview = { state: 'preview'; profiles: number; files: number; available: number; required: number; warnings: number; stale: number; excluded: number; sufficient: boolean }
  type Result = Preview | {state:"interrupted";message:string} | {state:"working";id:string;cancellable:boolean} | { state: 'ready' | 'choice' }
  type Command = 'open_library' | 'review_library_copy' | 'confirm_library_copy' | 'start_fresh_library'
  let result = $state<Result | null>(null)
  let pending = $state<Command | null>(null)
  let error = $state('')
  let fresh = $state(false)
  let requestId = ""
  let stopping = $state(false)
  const mib = (bytes: number) => Math.ceil(bytes / 1048576).toLocaleString()

  $effect(() => {
    if (result?.state !== 'working' || pending) return
    const timer = setTimeout(() => void run('open_library'), 750)
    return () => clearTimeout(timer)
  })

  async function run(cmd: Command) {
    if (pending) return
    pending = cmd
    error = ''
    fresh = false
    try {
      requestId = result?.state === 'working' ? result.id : crypto.randomUUID()
      result = await invoke<Result>(cmd, { requestId })
      if (result.state === 'interrupted') {
        error = result.message
        result = {state:'choice'}
      }
    } catch (reason) {
      error = typeof reason === 'string' ? reason : 'Could not open the library. Please retry.'
      if (cmd !== 'open_library') result = { state: 'choice' }
    } finally {
      pending = null
      if (result?.state !== 'working') stopping = false
    }
  }
  async function cancel() {
    stopping = true
    try { await invoke('cancel_library_copy', { requestId: result?.state === 'working' ? result.id : requestId }) }
    catch { stopping = false; error = 'Could not request cancellation.' }
  }
  onMount(() => { void run('open_library') })
</script>

{#if result?.state === 'ready'}
  <App />
{:else}
  <main class="migration">
    <section>
      <small>Carbon Desktop</small>
      {#if result?.state === 'working'}
        <h1>Library operation in progress</h1>
        <progress aria-label="Library operation"></progress>
        {#if result.cancellable}<button disabled={stopping} onclick={cancel}>{stopping ? 'Cancelling?' : 'Cancel'}</button>{/if}
      {:else if pending}
        <h1>{pending === 'confirm_library_copy' ? 'Copying and verifying your library' : 'Checking your library'}</h1>
        <progress aria-label="Library operation"></progress>
        {#if pending === 'review_library_copy' || pending === 'confirm_library_copy'}
          <p>Keep the previous launcher and Minecraft closed until this finishes.</p>
          <button disabled={stopping} onclick={cancel}>{stopping ? 'Cancelling…' : 'Cancel'}</button>
        {/if}
      {:else if fresh}
        <h1>Start with an empty library?</h1>
        <p>Your original library stays in place. Carbon cannot automatically merge the two libraries later.</p>
        <button onclick={() => fresh = false}>Back</button>
        <button onclick={() => run('start_fresh_library')}>Create empty library</button>
      {:else if result?.state === 'preview'}
        <h1>Copy your library?</h1>
        <p>{result.profiles} profiles · {result.files.toLocaleString()} files · {mib(result.required)} MiB required</p>
        <p>{Math.floor(result.available / 1048576).toLocaleString()} MiB available · {result.excluded} entries excluded · {result.warnings} warnings</p>
        <p>Carbon will keep the original. Later changes will not sync between copies. Credentials stay behind and you will need to sign in again.</p>
        {#if result.stale}<p>{result.stale} interrupted copies remain untouched. Keep the original library until recovery is verified.</p>{/if}
        {#if result.warnings}<p>Some files may be skipped. Check your profiles and prepare any missing game files before playing.</p>{/if}
        {#if !result.sufficient}<p>Free space on this drive before copying.</p>{/if}
        <button onclick={() => result = {state:'choice'}}>Back</button>
        <button disabled={!result.sufficient} onclick={() => run('confirm_library_copy')}>Copy library</button>
      {:else if result?.state === 'choice'}
        <h1>Bring your library to Carbon Desktop</h1>
        <p>Close the previous launcher and Minecraft before reviewing a one-time copy. Close this window to decide later.</p>
        <button onclick={() => run('review_library_copy')}>Review copy</button>
        <button onclick={() => fresh = true}>Start fresh…</button>
      {:else if error}
        <h1>Library unavailable</h1>
        <button onclick={() => run('open_library')}>Retry</button>
      {/if}
      {#if error}<p role="alert">{error}</p>{/if}
    </section>
  </main>
{/if}

<style>
  .migration { display:grid; min-height:100dvh; place-items:center; padding:24px; background:#151719; color:#f4f5f6; font:15px/1.5 "IBM Plex Sans", sans-serif }
  section { max-width:530px; margin:auto }
  small { color:#94edc5; font-weight:600 }
  h1 { font-size:26px; line-height:1.2 }
  p { color:#c5c9cd }
  button { background:#98f2c9; color:#121619; padding:10px 16px; margin:4px; border-radius:6px; font-weight:600 }
  button + button { background:#34383c; color:white }
  progress { width:100%; accent-color:#98f2c9 }
</style>
