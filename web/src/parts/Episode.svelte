<script lang="ts">
  import { isWatched, menuFor, play, progressOf, toggleWatched } from '../lib/actions.svelte';
  import { runtime, shortDate, timeLeft } from '../lib/format';
  import { href } from '../lib/router.svelte';
  import type { Item } from '../lib/types';
  import Icon from './Icon.svelte';
  import Menu from './Menu.svelte';
  import Picture from './Picture.svelte';

  let { item, next = false }: { item: Item; next?: boolean } = $props();

  const progress = $derived(progressOf(item));
  const watched = $derived(isWatched(item));
</script>

<li class={{ next }}>
  <button class="still" aria-label={`Play ${item.title}`} title="Play" onclick={() => play(item)}>
    <Picture url={item.thumb} width={260} height={146} words={String(item.index ?? '')} backdrop={item.art ?? item.grandparentArt} />
    <span class="go"><Icon name="play" size={22} fill /></span>
    {#if progress}<span class="progress"><i style:width="{progress * 100}%"></i></span>{/if}
  </button>
  <a class="words" href={href(`/item/${item.ratingKey}`)}>
    <span class="title"><b class="numbers">{item.index}</b><span class="clip">{item.title}</span></span>
    <span class="meta numbers">{[shortDate(item.originallyAvailableAt), progress ? timeLeft(item) : runtime(item.duration), next ? 'Up next' : ''].filter(Boolean).join(' · ')}</span>
    <span class="summary">{item.summary}</span>
  </a>
  <div class="tools">
    <button class={{ on: watched }} aria-pressed={watched} aria-label={watched ? 'Mark as unwatched' : 'Mark as watched'} title={watched ? 'Mark as unwatched' : 'Mark as watched'} onclick={() => toggleWatched(item)}><Icon name={watched ? 'circle-check' : 'circle'} /></button>
    <Menu entries={() => menuFor(item)}>
      {#snippet trigger({ open })}<button aria-label={`More for ${item.title}`} title="More" onclick={open}><Icon name="ellipsis-vertical" size={18} /></button>{/snippet}
    </Menu>
  </div>
</li>

<style>
  li {
    display: grid;
    grid-template-columns: clamp(8.5rem, 18vw, 14.5rem) minmax(0, 1fr) auto;
    align-items: center;
    gap: 1.25rem;
    padding: 0.625rem;
    margin: 0 -0.625rem;
    border-radius: var(--round-l);
    transition: background var(--quick);
  }

  li:hover {
    background: var(--wash);
  }

  .still {
    position: relative;
    aspect-ratio: 16 / 9;
    border-radius: var(--round-m);
    box-shadow: var(--shade);
  }

  .go {
    position: absolute;
    inset: 0;
    margin: auto;
    width: 2.75rem;
    height: 2.75rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: white;
    background: oklch(0.16 0.01 230 / 0.6);
    backdrop-filter: blur(14px);
    box-shadow: inset 0 0 0 1.5px oklch(1 0 0 / 0.75);
    opacity: 0;
    transition: opacity var(--quick);
  }

  .still:hover .go,
  .still:focus-visible .go {
    opacity: 1;
  }

  .progress {
    position: absolute;
    inset: auto 0.5rem 0.5rem;
    height: 3px;
    border-radius: 2px;
    overflow: hidden;
    background: oklch(1 0 0 / 0.34);
  }

  .progress i {
    display: block;
    height: 100%;
    background: oklch(0.87 0.105 178);
  }

  .words {
    display: grid;
    gap: 0.1875rem;
    min-width: 0;
  }

  .title {
    min-width: 0;
    display: flex;
    gap: 0.75rem;
    font-size: var(--text-l);
    font-weight: 580;
  }

  b {
    color: var(--faint);
    font-weight: 520;
  }

  .meta {
    font-size: var(--text-s);
    color: var(--faint);
  }

  .next .meta {
    color: var(--accent);
  }

  .summary {
    max-width: 52rem;
    margin-top: 0.1875rem;
    color: var(--soft);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .tools {
    display: flex;
  }

  .tools button {
    width: 2.5rem;
    height: 2.5rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--faint);
  }

  .tools button:hover {
    background: var(--wash-strong);
    color: var(--text);
  }

  .tools .on {
    color: var(--accent);
  }

  @media (max-width: 640px) {
    li {
      grid-template-columns: min(8.25rem, 38%) minmax(0, 1fr) auto;
      gap: 0.875rem;
      padding: 0.5rem 0;
      margin: 0;
    }

    .summary {
      display: none;
    }

    .title {
      font-size: var(--text-m);
      gap: 0.5rem;
    }

    .tools :global(.anchor) {
      display: none;
    }
  }
</style>
