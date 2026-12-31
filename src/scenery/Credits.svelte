<!-- SPDX-License-Identifier: MPL-2.0 -->
<script lang="ts">
  import { Dialog } from '../ui/controls'
  import { sceneryOptions } from './index'

  let { open = $bindable(false) }: { open?: boolean } = $props()
</script>

<Dialog.Root bind:open>
  <Dialog.Portal>
    <Dialog.Overlay class="scene-scrim" />
    <Dialog.Content class="scene-credits">
      <Dialog.Title>Artwork credits</Dialog.Title>
      <Dialog.Description>
        These community worlds were rendered, sampled and resized for Carbon Desktop.
        Each still is shared under Creative Commons Attribution-ShareAlike 4.0.
      </Dialog.Description>
      <dl>
        {#each sceneryOptions as view (view.id)}
          <dt>{view.name}</dt>
          <dd>{view.credit}</dd>
        {/each}
      </dl>
      <p>Source · https://github.com/OvercastCommunity/CommunityMaps</p>
      <p>Licence · https://creativecommons.org/licenses/by-sa/4.0/</p>
      <Dialog.Close>Close</Dialog.Close>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>

<style>
  :global(.scene-scrim) { position: fixed; inset: 0; background: #0009; z-index: 500 }
  :global(.scene-credits) {
    position: fixed; inset: 50% auto auto 50%; translate: -50% -50%;
    z-index: 501; width: min(540px, 90vw); max-height: 85vh; overflow: auto;
    padding: 22px; border: 1px solid #8888; border-radius: 12px;
    color: CanvasText; background: Canvas; overflow-wrap: anywhere; font-size: 13px;
  }
  dt { margin-top: 12px; font-weight: 600 }
  dd { margin: 2px 0; opacity: .85 }
  :global(.scene-credits button) { border: 1px solid #8888; padding: 6px 16px; border-radius: 6px }
</style>
