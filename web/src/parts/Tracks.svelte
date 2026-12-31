<script lang="ts">
  import { menuFor } from '../lib/actions.svelte';
  import { clock } from '../lib/format';
  import type { Item } from '../lib/types';
  import { music, playTracks, toggleMusic } from '../player/music.svelte';
  import Icon from './Icon.svelte';
  import Menu from './Menu.svelte';

  let { tracks, artist = false }: { tracks: Item[]; artist?: boolean } = $props();

  const discs = $derived(new Set(tracks.map((t) => t.parentIndex)).size > 1);
  const now = $derived(music.queue[music.at]?.ratingKey);
</script>

<ol>
  {#each tracks as track, at (track.ratingKey + at)}
    {#if discs && !artist && track.parentIndex !== tracks[at - 1]?.parentIndex}<li class="caps disc">Disc {track.parentIndex}</li>{/if}
    <li class={{ row: true, on: now === track.ratingKey }}>
      <button class="main" onclick={() => (now === track.ratingKey ? toggleMusic() : playTracks(tracks, at))} aria-label={`Play ${track.title}`}>
        <span class="index numbers">{#if now === track.ratingKey}<Icon name={music.playing ? 'pause' : 'play'} size={16} fill />{:else}<b>{track.index ?? at + 1}</b><i><Icon name="play" size={16} fill /></i>{/if}</span>
        <span class="words"><span class="clip">{track.title}</span>{#if artist || (track.originalTitle && track.originalTitle !== track.grandparentTitle)}<small class="clip">{artist ? track.parentTitle : track.originalTitle}</small>{/if}</span>
        <span class="time numbers">{clock(track.duration ?? 0)}</span>
      </button>
      <Menu entries={() => menuFor(track)}>
        {#snippet trigger({ open })}<button class="more" aria-label={`More for ${track.title}`} title="More" onclick={open}><Icon name="ellipsis-vertical" size={18} /></button>{/snippet}
      </Menu>
    </li>
  {/each}
</ol>

<style>
  .disc {
    padding: 1.25rem 0.75rem 0.5rem;
  }

  .row {
    display: flex;
    align-items: center;
    border-radius: var(--round-m);
    transition: background var(--quick);
  }

  .row:hover {
    background: var(--wash);
  }

  .on {
    color: var(--accent);
  }

  .main {
    flex: 1;
    min-width: 0;
    min-height: 3.25rem;
    display: grid;
    grid-template-columns: 2.5rem 1fr auto;
    align-items: center;
    gap: 0.5rem;
    padding: 0 0.5rem 0 0.25rem;
    text-align: start;
  }

  .index {
    display: grid;
    place-items: center;
    color: var(--faint);
  }

  .on .index {
    color: inherit;
  }

  .index b {
    font-weight: 450;
  }

  .index i {
    display: none;
  }

  @media (hover: hover) {
    .row:hover .index b {
      display: none;
    }

    .row:hover .index i {
      display: block;
      color: var(--text);
    }
  }

  .words {
    min-width: 0;
    display: grid;
    font-weight: 520;
  }

  small {
    font-size: var(--text-s);
    font-weight: 400;
    color: var(--faint);
  }

  .time {
    color: var(--faint);
    font-size: var(--text-s);
  }

  .more {
    width: 2.25rem;
    height: 2.25rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--faint);
  }

  .more:hover {
    background: var(--wash-strong);
    color: var(--text);
  }
</style>
