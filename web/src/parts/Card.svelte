<script lang="ts">
  import { isContainer, isPhotoAlbum, isWatched, menuFor, pageOf, play, progressOf } from '../lib/actions.svelte';
  import { count, episodeCode, shortDate, timeLeft } from '../lib/format';
  import { hoverGlow, posterOf, stillOf } from '../lib/look.svelte';
  import { href } from '../lib/router.svelte';
  import { small } from '../lib/theme';
  import type { Item } from '../lib/types';
  import Icon from './Icon.svelte';
  import Menu from './Menu.svelte';
  import Picture from './Picture.svelte';

  let { item, look = 'poster', continueWatching = false, eager = false, note }: { item: Item; look?: 'poster' | 'still' | 'square'; continueWatching?: boolean; eager?: boolean; note?: string } = $props();

  const size = $derived({ poster: [180, 270], still: [320, 180], square: [200, 200] }[look] as [number, number]);
  const image = $derived(look === 'still' ? stillOf(item) : posterOf(item));
  const progress = $derived(progressOf(item));
  const watched = $derived(isWatched(item));
  const left = $derived(item.leafCount !== undefined && item.viewedLeafCount !== undefined && ['show', 'season'].includes(item.type) ? Number(item.leafCount) - item.viewedLeafCount : 0);
  const playable = $derived(!['photo', 'collection'].includes(item.type));
  const icon = $derived({ movie: 'film', show: 'tv', season: 'tv', episode: 'tv', artist: 'mic-vocal', album: 'disc-3', track: 'music', photo: isPhotoAlbum(item) ? 'folder' : 'image', clip: 'clapperboard', collection: 'layers', playlist: 'list-video' }[item.type]);

  const title = $derived(item.type === 'episode' ? (item.grandparentTitle ?? item.title) : item.type === 'season' ? (item.parentTitle ?? item.title) : item.title);
  const line = $derived.by(() => {
    if (note) return note;
    switch (item.type) {
      case 'episode':
        return `${episodeCode(item)} · ${item.title}`;
      case 'season':
        return item.title;
      case 'show':
        return [item.year, item.childCount && !small.current ? count(item.childCount, 'season') : ''].filter(Boolean).join(' · ');
      case 'album':
        return [item.parentTitle, item.year].filter(Boolean).join(' · ');
      case 'track':
        return item.grandparentTitle ?? '';
      case 'collection':
        return count(item.childCount, 'title');
      case 'playlist':
        return count(item.leafCount, 'item');
      case 'photo':
        return isPhotoAlbum(item) ? 'Album' : shortDate(item.originallyAvailableAt);
      default:
        return [item.year, item.editionTitle].filter(Boolean).join(' · ');
    }
  });
</script>

<article class={look} onpointerenter={() => hoverGlow(item)} onpointerleave={() => hoverGlow(null)}>
  <div class="art">
    <a href={href(pageOf(item))} aria-label={`${title}${line ? `, ${line}` : ''}`} draggable="false">
      <Picture url={image} width={size[0]} height={size[1]} {icon} {eager} words={look === 'poster' ? title : look === 'still' && item.type === 'episode' ? episodeCode(item) : undefined} backdrop={look === 'still' ? (item.art ?? item.grandparentArt) : undefined} />
    </a>
    {#if playable}
      <button class="play" aria-label={`Play ${title}`} title={continueWatching && progress ? timeLeft(item) : 'Play'} onclick={() => play(item)}><Icon name="play" size={22} fill /></button>
    {/if}
    {#if progress}
      <span class="progress" role="progressbar" aria-label="Watched so far" aria-valuenow={Math.round(progress * 100)}><i style:width="{progress * 100}%"></i></span>
    {:else if watched && !isContainer(item)}
      <span class="mark" title="Watched"><Icon name="check" size={14} /></span>
    {:else if watched}
      <span class="mark" title="All watched"><Icon name="check" size={14} /></span>
    {:else if left > 0 && item.viewedLeafCount}
      <span class="mark numbers" title={count(left, 'episode') + ' left'}>{left}</span>
    {/if}
  </div>
  <div class="words">
    <a href={href(pageOf(item))} tabindex="-1" {title}><span class="clip name">{title}</span><span class="clip line numbers">{line || '\u00a0'}</span></a>
    <Menu entries={() => menuFor(item, { continueWatching })}>
      {#snippet trigger({ open })}
        <button class="more" aria-label={`More for ${title}`} title="More" onclick={open}><Icon name="ellipsis-vertical" size={18} /></button>
      {/snippet}
    </Menu>
  </div>
</article>

<style>
  article {
    min-width: 0;
    --ratio: 2 / 3;
  }

  .still {
    --ratio: 16 / 9;
  }

  .square {
    --ratio: 1;
  }

  .art {
    position: relative;
    aspect-ratio: var(--ratio);
    border-radius: var(--round-m);
    box-shadow: var(--shade);
    transition:
      translate var(--calm) var(--ease),
      box-shadow var(--calm) var(--ease);
  }

  .art > a {
    position: absolute;
    inset: 0;
    border-radius: inherit;
  }

  .art::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: inherit;
    pointer-events: none;
    box-shadow: inset 0 0 0 1px oklch(1 0 0 / 0.07);
  }

  .play {
    position: absolute;
    left: 0.625rem;
    bottom: 0.625rem;
    width: 2.75rem;
    height: 2.75rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: white;
    background: oklch(0.16 0.01 230 / 0.6);
    backdrop-filter: blur(14px) saturate(1.5);
    box-shadow: inset 0 0 0 1.5px oklch(1 0 0 / 0.75);
    opacity: 0;
    scale: 0.86;
    transition:
      opacity var(--quick),
      scale 240ms var(--ease),
      background var(--quick);
  }

  .play :global(svg) {
    translate: 1px 0;
  }

  .play:hover {
    background: oklch(0.16 0.01 230 / 0.85);
  }

  .play:active {
    scale: 0.92;
  }

  .play:focus-visible {
    opacity: 1;
    scale: 1;
    border-radius: 50%;
  }

  .mark {
    position: absolute;
    top: 0.5rem;
    right: 0.5rem;
    min-width: 1.5rem;
    height: 1.5rem;
    padding: 0 0.375rem;
    display: grid;
    place-items: center;
    border-radius: 99rem;
    font-size: var(--text-xs);
    font-weight: 600;
    color: white;
    background: oklch(0.16 0.01 230 / 0.66);
    backdrop-filter: blur(10px);
  }

  .progress {
    position: absolute;
    inset: auto 0.625rem 0.5rem;
    height: 3px;
    border-radius: 2px;
    overflow: hidden;
    background: oklch(1 0 0 / 0.34);
    transition: opacity var(--quick);
  }

  .progress i {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: oklch(0.87 0.105 178);
  }

  .words {
    display: flex;
    align-items: start;
    gap: 0.25rem;
    padding: 0.625rem 0 0 0.125rem;
  }

  .words > a {
    flex: 1;
    min-width: 0;
  }

  .name,
  .line {
    display: block;
    line-height: 1.4;
  }

  .name {
    font-weight: 560;
    font-size: var(--text-m);
  }

  .line {
    color: var(--faint);
    font-size: var(--text-s);
  }

  .more {
    position: relative;
    width: 1.75rem;
    height: 1.75rem;
    margin-right: -0.375rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--faint);
    transition:
      opacity var(--quick),
      background var(--quick);
  }

  .more:hover {
    background: var(--wash-strong);
    color: var(--text);
  }

  @media (hover: hover) {
    .more {
      opacity: 0;
    }

    article:hover .more,
    .more:focus-visible,
    article:focus-within .more {
      opacity: 1;
    }

    article:hover .art {
      translate: 0 -4px;
      box-shadow: var(--shade-high);
    }

    article:hover .play {
      opacity: 1;
      scale: 1;
    }

    article:hover .play:active {
      scale: 0.92;
    }

    article:hover .play ~ .progress {
      opacity: 0;
    }
  }

  @media (hover: none) {
    .play {
      display: none;
    }

    .more::after {
      content: '';
      position: absolute;
      inset: -0.5rem;
    }
  }
</style>
