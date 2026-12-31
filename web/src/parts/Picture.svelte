<script lang="ts">
  import { picture } from '../lib/look.svelte';
  import Icon from './Icon.svelte';

  let { url, width, height, alt = '', icon = 'film', eager = false, contain = false }: { url?: string; width: number; height: number; alt?: string; icon?: string; eager?: boolean; contain?: boolean } = $props();

  const source = $derived(picture(url, width, height));
  let loaded = $state<string>();
  let failed = $state<string>();

  function already(node: HTMLImageElement) {
    if (node.complete && node.naturalWidth) loaded = node.getAttribute('src') ?? undefined;
  }
</script>

<span class="frame">
  {#if source && failed !== source}
    <img
      {@attach already}
      class={{ shown: loaded === source, contain }}
      src={source}
      {alt}
      loading={eager ? 'eager' : 'lazy'}
      decoding="async"
      draggable="false"
      onload={() => (loaded = source)}
      onerror={() => (failed = source)}
    />
  {:else}
    <span class="empty"><Icon name={icon} size={Math.min(40, width / 4)} /></span>
  {/if}
</span>

<style>
  .frame {
    position: absolute;
    inset: 0;
    display: block;
    overflow: hidden;
    border-radius: inherit;
    background: var(--wash);
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    opacity: 0;
    transition: opacity 260ms ease-out;
  }

  .contain {
    object-fit: contain;
  }

  .shown {
    opacity: 1;
  }

  .empty {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: var(--faint);
  }
</style>
