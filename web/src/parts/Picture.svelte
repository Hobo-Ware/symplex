<script lang="ts">
  import { picture } from '../lib/look.svelte';
  import Icon from './Icon.svelte';

  let { url, width, height, alt = '', icon = 'film', eager = false, contain = false, words, backdrop }: { url?: string; width: number; height: number; alt?: string; icon?: string; eager?: boolean; contain?: boolean; words?: string; backdrop?: string } = $props();

  const source = $derived(picture(url, width, height));
  let loaded = $state<string>();
  let failed = $state<string>();
  const behind = $derived(picture(backdrop, width, height));

  function already(node: HTMLImageElement) {
    if (node.complete && node.naturalWidth) loaded = node.getAttribute('src') ?? undefined;
  }
</script>

<span class={{ frame: true, dim: (!source || failed === source) && !!behind }}>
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
    {#if behind && behind !== source}<img class="behind" src={behind} alt="" loading="lazy" decoding="async" draggable="false" onerror={(event) => (event.currentTarget as HTMLElement).remove()} />{/if}
    <span class={{ empty: true, over: !!behind }}>{#if words}<b class={{ short: words.length < 4 }}>{words}</b>{:else}<Icon name={icon} size={Math.min(40, width / 4)} />{/if}</span>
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
    container-type: size;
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

  .dim {
    background: oklch(0.2 0.01 230);
  }

  .behind {
    opacity: 0.4;
    filter: saturate(0.7);
  }

  .over {
    color: white;
    text-shadow: 0 1px 12px oklch(0 0 0 / 0.6);
  }

  b {
    max-width: 88cqi;
    font: 620 clamp(0.75rem, 11cqi, 1.5rem) / 1.15 var(--font-title);
    text-align: center;
    text-wrap: balance;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .short {
    font-size: clamp(1rem, 34cqmin, 4rem);
    letter-spacing: -0.01em;
  }
</style>
