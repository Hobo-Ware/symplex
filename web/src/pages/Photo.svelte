<script lang="ts">
  import { isPhotoAlbum } from '../lib/actions.svelte';
  import { get, item as loadItem, withToken } from '../lib/api';
  import { bytes, longDate } from '../lib/format';
  import { picture, setPageGlow } from '../lib/look.svelte';
  import { back, go } from '../lib/router.svelte';
  import type { Item } from '../lib/types';
  import Button from '../parts/Button.svelte';
  import Icon from '../parts/Icon.svelte';

  let { id }: { id: string } = $props();

  let item = $state<Item | null>(null);
  let around = $state<Item[]>([]);
  let facts = $state(false);
  let failure = $state('');
  const at = $derived(around.findIndex((p) => p.ratingKey === id));
  const file = $derived(item?.Media?.[0]?.Part[0]);

  $effect(() => {
    const wanted = id;
    loadItem(wanted)
      .then(async (found) => {
        if (wanted !== id) return;
        if (isPhotoAlbum(found)) return go(`/album/${found.ratingKey}`, { replace: true });
        item = found;
        setPageGlow(found.UltraBlurColors);
        if (!around.some((p) => p.ratingKey === wanted) && found.parentRatingKey) around = (await get(`/library/metadata/${found.parentRatingKey}/children`)).Metadata?.filter((p) => !isPhotoAlbum(p)) ?? [];
      })
      .catch((error) => (failure = error.message));
  });

  $effect(() => {
    for (const near of [around[at - 1], around[at + 1]]) if (near) new Image().src = picture(near.thumb, 1920, 1280)!;
  });

  function turn(direction: number) {
    const next = around[at + direction];
    if (next) go(`/photo/${next.ratingKey}`, { replace: true, keepScroll: true });
  }

  const leave = () => back(item?.parentRatingKey ? `/album/${item.parentRatingKey}` : '/');

  let startX = 0;
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === 'ArrowRight') turn(1);
    else if (event.key === 'ArrowLeft') turn(-1);
    else if (event.key === 'Escape') leave();
    else if (event.key === 'i') facts = !facts;
  }}
/>

<div class="stage" role="presentation" onpointerdown={(event) => (startX = event.clientX)} onpointerup={(event) => Math.abs(event.clientX - startX) > 60 && turn(event.clientX < startX ? 1 : -1)}>
  {#if failure}<p>{failure}</p>{/if}
  {#if item}{#key item.ratingKey}<img src={picture(item.thumb, 1920, 1280)?.replace('minSize=1&', '').replace('upscale=1&', '')} alt={item.title} draggable="false" />{/key}{/if}
  <div class="bar">
    <Button icon="arrow-left" label="Back" text={false} tone="bare" onclick={leave} />
    <span class="clip">{item?.title ?? ''}</span>
    {#if at >= 0}<span class="numbers count">{at + 1} of {around.length}</span>{/if}
    <span class="space"></span>
    <Button icon="info" label="Photo details" text={false} tone="bare" on={facts} onclick={() => (facts = !facts)} />
    {#if file}<Button icon="download" label="Download" text={false} tone="bare" href={withToken(file.key, { download: 1 })} download />{/if}
  </div>
  {#if at > 0}<button class="turn before" aria-label="Previous photo" onclick={() => turn(-1)}><Icon name="chevron-left" size={28} /></button>{/if}
  {#if at >= 0 && at < around.length - 1}<button class="turn after" aria-label="Next photo" onclick={() => turn(1)}><Icon name="chevron-right" size={28} /></button>{/if}
  {#if facts && item}
    <aside>
      <h2>{item.title}</h2>
      <p>{longDate(item.originallyAvailableAt)}</p>
      <p>{item.parentTitle}</p>
      {#if item.Media?.[0]}<p class="numbers">{item.Media[0].width} × {item.Media[0].height}{file?.size ? `, ${bytes(file.size)}` : ''}</p>{/if}
      <p class="path">{file?.file}</p>
    </aside>
  {/if}
</div>

<style>
  .stage {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: grid;
    place-items: center;
    color-scheme: dark;
    color: var(--text);
    background: oklch(0.13 0.006 230 / 0.94);
    backdrop-filter: blur(40px);
    touch-action: pan-y;
  }

  img {
    max-width: 100vw;
    max-height: 100dvh;
    animation: appear 220ms ease-out;
  }

  .bar {
    position: absolute;
    inset: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 0.75rem;
    padding: 0.75rem 1rem 2.5rem;
    background: linear-gradient(oklch(0.1 0.006 230 / 0.7), transparent);
    font-weight: 540;
  }

  .count {
    color: var(--soft);
    white-space: nowrap;
  }

  .space {
    flex: 1;
  }

  .turn {
    position: absolute;
    top: 50%;
    width: 3.25rem;
    height: 3.25rem;
    margin-top: -1.625rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--float);
  }

  .turn:hover {
    background: var(--raise);
  }

  .before {
    left: 1rem;
  }

  .after {
    right: 1rem;
  }

  aside {
    position: absolute;
    right: 1rem;
    top: 4.5rem;
    width: min(20rem, calc(100vw - 2rem));
    display: grid;
    gap: 0.375rem;
    padding: 1.25rem;
    border-radius: var(--round-l);
    background: var(--float);
    backdrop-filter: blur(24px);
  }

  .path {
    font-size: var(--text-s);
    color: var(--faint);
    overflow-wrap: anywhere;
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
