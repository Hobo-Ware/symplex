<script lang="ts">
  import { applyChange, changes, menuFor, pageOf, play } from '../lib/actions.svelte';
  import { get, send } from '../lib/api';
  import { count, episodeCode, runtime } from '../lib/format';
  import { imageOf, posterOf, setPageGlow, stillOf } from '../lib/look.svelte';
  import { href } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import { report } from '../lib/toast.svelte';
  import type { Item } from '../lib/types';
  import { playMusic } from '../player/music.svelte';
  import Button from '../parts/Button.svelte';
  import Card from '../parts/Card.svelte';
  import Icon from '../parts/Icon.svelte';
  import Menu from '../parts/Menu.svelte';
  import Notice from '../parts/Notice.svelte';
  import Picture from '../parts/Picture.svelte';
  import Scene from '../parts/Scene.svelte';
  import Tracks from '../parts/Tracks.svelte';

  let { id, kind }: { id: string; kind: 'playlist' | 'collection' } = $props();

  let list = $state<Item | null>(null);
  let items = $state<Item[] | null>(null);
  let failure = $state('');
  let dragged = $state<number | null>(null);
  let over = $state<number | null>(null);

  const base = $derived(kind === 'playlist' ? `/playlists/${id}` : `/library/collections/${id}`);
  const inner = $derived(`${base}/${kind === 'playlist' ? 'items' : 'children'}`);
  const total = $derived((items ?? []).reduce((sum, item) => sum + (item.duration ?? 0), 0));
  const cover = $derived(list?.thumb ?? list?.composite ?? (items?.[0] && posterOf(items[0])));

  async function load() {
    failure = '';
    try {
      const [head, body] = await Promise.all([get(base), get(inner)]);
      list = head.Metadata?.[0] ?? null;
      items = body.Metadata ?? [];
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  load();
  $effect(() => setPageGlow(list?.UltraBlurColors ?? items?.[0]?.UltraBlurColors));
  $effect(() => {
    if (changes.count) applyChange(items ?? [], changes.last);
  });

  async function remove(item: Item) {
    try {
      await send('DELETE', `${inner}/${kind === 'playlist' ? item.playlistItemID : item.ratingKey}`);
      items = (items ?? []).filter((entry) => entry !== item);
    } catch (error) {
      report(error);
    }
  }

  async function move(from: number, to: number) {
    if (!items || from === to) return;
    const before = [...items];
    const [taken] = items.splice(from, 1);
    items.splice(to, 0, taken!);
    try {
      await send('PUT', `${inner}/${taken!.playlistItemID}/move`, { after: to ? items[to - 1]!.playlistItemID : undefined });
    } catch (error) {
      items = before;
      report(error);
    }
  }
</script>

<svelte:head><title>{list?.title ?? 'List'} · {session.name}</title></svelte:head>

{#if failure}
  <Notice icon="circle-alert" title="This list did not load" text={failure} action="Try again" run={load} />
{:else}
  <header>
    <Scene url={list?.art ?? (items?.[0] && stillOf(items[0]))} quiet />
    <div class="cover" style:aspect-ratio={kind === 'collection' ? '2 / 3' : '1'}><Picture url={cover} width={320} height={kind === 'collection' ? 480 : 320} icon="layers" eager /></div>
    <div class="copy">
      <p class="caps">{kind === 'collection' ? 'Collection' : list?.smart ? 'Smart list' : 'List'}</p>
      <h1>{list?.title ?? '\u00a0'}</h1>
      <p class="numbers facts">{items ? [count(items.length, 'item'), runtime(total)].filter(Boolean).join(' · ') : '\u00a0'}</p>
      {#if list?.summary}<p class="summary">{list.summary}</p>{/if}
      <div class="buttons">
        {#if items?.length}
          <Button icon="play" label="Play" tone="main" size="l" fill onclick={() => (list?.playlistType === 'audio' ? playMusic(list) : play(items!.find((i) => !i.viewCount) ?? items![0]!, { list: kind === 'playlist' ? id : undefined }))} />
          {#if list?.playlistType === 'audio'}<Button icon="shuffle" label="Shuffle" size="l" onclick={() => playMusic(list!, true)} />{/if}
        {/if}
        {#if list}
          <Menu entries={() => menuFor(list!).filter((entry) => entry !== 'line' && 'label' in entry && ['Edit', 'Delete'].includes(entry.label))} align="start">
            {#snippet trigger({ open })}<Button icon="ellipsis" label="More" text={false} size="l" onclick={open} />{/snippet}
          </Menu>
        {/if}
      </div>
    </div>
  </header>

  {#if items?.length === 0}
    <Notice icon="list-video" title="This list is empty" text="Open the menu of any title and choose Add to a list." action="Browse your libraries" href="/web/libraries" />
  {:else if kind === 'collection'}
    <div class="grid">{#each items ?? [] as item (item.ratingKey)}<Card {item} />{/each}</div>
  {:else if list?.playlistType === 'audio'}
    <div class="inset"><Tracks tracks={items ?? []} artist /></div>
  {:else}
    <ol class="inset">
      {#each items ?? [] as item, at (item.playlistItemID ?? item.ratingKey)}
        <li
          class={{ over: over === at && dragged !== at }}
          draggable={!list?.smart}
          ondragstart={() => (dragged = at)}
          ondragover={(event) => {
            event.preventDefault();
            over = at;
          }}
          ondragend={() => (dragged = over = null)}
          ondrop={() => {
            if (dragged !== null) move(dragged, at);
            dragged = over = null;
          }}
        >
          {#if !list?.smart}<span class="grip" title="Drag to reorder"><Icon name="grip-vertical" size={18} /></span>{/if}
          <button class="still" aria-label={`Play ${item.title}`} onclick={() => play(item, { list: kind === 'playlist' ? id : undefined })}><Picture url={imageOf(item, 'snapshot') ?? stillOf(item)} width={160} height={90} /></button>
          <a href={href(pageOf(item))}><b class="clip">{item.grandparentTitle ?? item.title}</b><small class="clip numbers">{[item.type === 'episode' ? `${episodeCode(item)} · ${item.title}` : item.year, runtime(item.duration)].filter(Boolean).join(' · ')}</small></a>
          {#if !list?.smart}
            <Button icon="arrow-left" label="Move up" text={false} tone="bare" size="s" class="up" onclick={() => at > 0 && move(at, at - 1)} />
            <Button icon="x" label="Remove from this list" text={false} tone="bare" size="s" onclick={() => remove(item)} />
          {/if}
        </li>
      {/each}
    </ol>
  {/if}
{/if}

<style>
  header {
    position: relative;
    display: flex;
    align-items: end;
    gap: clamp(1.25rem, 3vw, 2.5rem);
    padding: 4rem var(--gutter) 2.25rem;
  }

  .cover {
    position: relative;
    width: clamp(8rem, 16vw, 14rem);
    flex: none;
    border-radius: var(--round-l);
    box-shadow: var(--shade-high);
  }

  .copy {
    min-width: 0;
    max-width: 40rem;
  }

  h1 {
    margin-top: 0.375rem;
    font-size: var(--text-2xl);
  }

  .facts {
    margin-top: 0.5rem;
    color: var(--soft);
  }

  .summary {
    margin-top: 0.75rem;
  }

  .buttons {
    display: flex;
    gap: 0.625rem;
    min-height: 3rem;
    margin-top: 1.25rem;
  }

  .inset {
    padding: 0 var(--gutter);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(10.25rem, 28vw), 1fr));
    gap: 1.25rem;
    padding: 0 var(--gutter);
  }

  li {
    display: flex;
    align-items: center;
    gap: 1rem;
    padding: 0.5rem;
    margin: 0 -0.5rem;
    border-radius: var(--round-l);
  }

  li:hover {
    background: var(--wash);
  }

  .over {
    box-shadow: 0 -2px 0 var(--accent);
  }

  .grip {
    color: var(--faint);
    cursor: grab;
  }

  .still {
    position: relative;
    width: 8rem;
    aspect-ratio: 16 / 9;
    border-radius: var(--round-s);
    flex: none;
  }

  a {
    flex: 1;
    min-width: 0;
    display: grid;
  }

  b {
    font-weight: 560;
  }

  small {
    color: var(--faint);
    font-size: var(--text-s);
  }

  li :global(.up svg) {
    rotate: 90deg;
  }

  @media (max-width: 640px) {
    .grip {
      display: none;
    }

    .still {
      width: 6rem;
    }

    li {
      gap: 0.625rem;
    }
  }
</style>
