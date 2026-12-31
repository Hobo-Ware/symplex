<script lang="ts">
  import { fly } from 'svelte/transition';
  import { clock } from '../lib/format';
  import { posterOf } from '../lib/look.svelte';
  import { href, route } from '../lib/router.svelte';
  import { small } from '../lib/theme';
  import Dialog from '../parts/Dialog.svelte';
  import Icon from '../parts/Icon.svelte';
  import Picture from '../parts/Picture.svelte';
  import { cycleRepeat, jump, music, seek, setVolume, step, stopMusic, toggleMusic, toggleShuffle } from './music.svelte';

  let showQueue = $state(false);
  let whole = $state(false);
  let panel: HTMLElement | undefined = $state();

  $effect(() => {
    route.opened;
    showQueue = whole = false;
  });

  function outside(event: PointerEvent) {
    if (showQueue && !(event.target as Element).closest('.queue-button') && !panel?.contains(event.target as Node)) showQueue = false;
  }

  function openWhole(event: MouseEvent) {
    if (!small.current) return;
    event.preventDefault();
    whole = true;
  }

  const now = $derived(music.queue[music.at]);
  const portion = $derived(music.duration ? Math.min(1, music.time / music.duration) : 0);

  $effect(() => {
    document.documentElement.style.setProperty('--player-bar', now ? '5rem' : '0rem');
    return () => document.documentElement.style.setProperty('--player-bar', '0rem');
  });

  function typing(target: EventTarget | null) {
    return target instanceof HTMLElement && !!target.closest('input, textarea, select, button, a, dialog, [role=menu]');
  }
</script>

<svelte:window
  onkeydown={(event) => {
    if (now && event.key === ' ' && !typing(event.target)) {
      event.preventDefault();
      toggleMusic();
    }
    if (event.key === 'Escape' && showQueue) showQueue = false;
  }}
  onpointerdown={outside}
/>

{#snippet queue()}
  <ol>
    {#each music.queue as track, at (`${track.ratingKey}-${at}`)}
      <li><button class={{ on: at === music.at }} onclick={() => jump(at)}><span class="clip">{track.title}</span><small class="clip">{track.grandparentTitle}</small><small class="numbers">{clock(track.duration ?? 0)}</small></button></li>
    {/each}
  </ol>
{/snippet}

{#snippet mode(kind: 'shuffle' | 'repeat')}
  {#if kind === 'shuffle'}
    <button class={['wide', { on: music.shuffled }]} aria-pressed={music.shuffled} aria-label="Shuffle" title="Shuffle" onclick={toggleShuffle}><Icon name="shuffle" size={18} /></button>
  {:else}
    <button class={['wide', { on: music.repeat !== 'off' }]} aria-label={`Repeat: ${music.repeat}`} title={{ off: 'Repeat is off', all: 'Repeating all', one: 'Repeating this song' }[music.repeat]} onclick={cycleRepeat}><Icon name={music.repeat === 'one' ? 'repeat-1' : 'repeat'} size={18} /></button>
  {/if}
{/snippet}

{#if now}
  <div class="bar" role="region" aria-label="Music player" transition:fly={{ y: 80, duration: 320 }}>
    <label class="seek"><span class="away">Position</span><input type="range" min="0" max={music.duration || 1} step="1" value={music.time} style:--portion="{portion * 100}%" oninput={(event) => seek(event.currentTarget.valueAsNumber)} aria-valuetext={`${clock(music.time * 1000)} of ${clock(music.duration * 1000)}`} /></label>
    <a class="now" href={href(`/item/${now.parentRatingKey ?? now.ratingKey}`)} onclick={openWhole}>
      <span class="cover"><Picture url={posterOf(now)} width={56} height={56} icon="music" /></span>
      <span class="words"><b class="clip">{now.title}</b><small class="clip">{now.originalTitle ?? now.grandparentTitle}</small></span>
    </a>
    <div class="keys">
      {@render mode('shuffle')}
      <button class="wide" aria-label="Previous" title="Previous" onclick={() => step(-1)}><Icon name="skip-back" fill /></button>
      <button class="play" aria-label={music.playing ? 'Pause' : 'Play'} title={music.playing ? 'Pause' : 'Play'} onclick={toggleMusic}><Icon name={music.playing ? 'pause' : 'play'} size={22} fill /></button>
      <button aria-label="Next" title="Next" onclick={() => step(1)}><Icon name="skip-forward" fill /></button>
      {@render mode('repeat')}
    </div>
    <div class="extra">
      <span class="numbers time">{clock(music.time * 1000)} / {clock(music.duration * 1000)}</span>
      <button class={['queue-button', { on: showQueue }]} aria-pressed={showQueue} aria-label="Up next" title="Up next" onclick={() => (showQueue = !showQueue)}><Icon name="list-music" /></button>
      <button aria-label={music.volume ? 'Mute' : 'Unmute'} title={music.volume ? 'Mute' : 'Unmute'} onclick={() => setVolume(music.volume ? 0 : 1)}><Icon name={music.volume ? 'volume-2' : 'volume-x'} /></button>
      <label class="volume"><span class="away">Volume</span><input type="range" min="0" max="1" step="0.02" value={music.volume} style:--portion="{music.volume * 100}%" oninput={(event) => setVolume(event.currentTarget.valueAsNumber)} /></label>
      <button aria-label="Close player" title="Close player" onclick={stopMusic}><Icon name="x" /></button>
    </div>
  </div>
  {#if showQueue}
    <aside bind:this={panel} transition:fly={{ y: 24, duration: 240 }} aria-label="Up next">
      <h2>Up next</h2>
      {@render queue()}
    </aside>
  {/if}
  {#if whole}
    <Dialog title="Playing" close={() => (whole = false)}>
      <div class="whole">
        <a class="big" href={href(`/item/${now.parentRatingKey ?? now.ratingKey}`)} aria-label={`Open ${now.parentTitle ?? now.title}`}><Picture url={posterOf(now)} width={320} height={320} icon="music" eager /></a>
        <div class="words"><b class="clip">{now.title}</b><small class="clip">{[now.originalTitle ?? now.grandparentTitle, now.parentTitle].filter(Boolean).join(' · ')}</small></div>
        <input type="range" aria-label="Position" min="0" max={music.duration || 1} step="1" value={music.time} style:--portion="{portion * 100}%" oninput={(event) => seek(event.currentTarget.valueAsNumber)} />
        <div class="times numbers"><span>{clock(music.time * 1000)}</span><span>{clock(music.duration * 1000)}</span></div>
        <div class="keys">
          {@render mode('shuffle')}
          <button aria-label="Previous" onclick={() => step(-1)}><Icon name="skip-back" size={26} fill /></button>
          <button class="play" aria-label={music.playing ? 'Pause' : 'Play'} onclick={toggleMusic}><Icon name={music.playing ? 'pause' : 'play'} size={30} fill /></button>
          <button aria-label="Next" onclick={() => step(1)}><Icon name="skip-forward" size={26} fill /></button>
          {@render mode('repeat')}
        </div>
        {#if music.queue.length > 1}<h2>Up next</h2>{@render queue()}{/if}
      </div>
    </Dialog>
  {/if}
{/if}

<style>
  .bar {
    position: fixed;
    inset: auto 0 var(--tab-bar) 0;
    z-index: 28;
    height: 5rem;
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    gap: 1rem;
    padding: 0 1.25rem;
    background: var(--float);
    backdrop-filter: blur(32px) saturate(1.6);
  }

  .seek {
    position: absolute;
    inset: -0.5rem 0 auto;
    height: 1rem;
  }

  input[type='range'] {
    appearance: none;
    display: block;
    width: 100%;
    height: 1rem;
    margin: 0;
    background: linear-gradient(to right, var(--accent) var(--portion), var(--line-strong) var(--portion)) center / 100% 3px no-repeat;
    cursor: pointer;
  }

  input[type='range']::-webkit-slider-thumb {
    appearance: none;
    width: 0.875rem;
    height: 0.875rem;
    border-radius: 50%;
    background: var(--text);
    scale: 0;
    transition: scale var(--quick);
  }

  input[type='range']:hover::-webkit-slider-thumb,
  input[type='range']:focus-visible::-webkit-slider-thumb {
    scale: 1;
  }

  input[type='range']::-moz-range-thumb {
    width: 0.875rem;
    height: 0.875rem;
    border: 0;
    border-radius: 50%;
    background: var(--text);
  }

  .now {
    display: flex;
    align-items: center;
    gap: 0.875rem;
    min-width: 0;
  }

  .cover {
    position: relative;
    width: 3.25rem;
    aspect-ratio: 1;
    flex: none;
    border-radius: var(--round-s);
  }

  .words {
    display: grid;
    min-width: 0;
  }

  b {
    font-weight: 560;
  }

  small {
    font-size: var(--text-s);
    color: var(--faint);
  }

  .keys,
  .extra {
    display: flex;
    align-items: center;
    gap: 0.25rem;
  }

  .extra {
    justify-content: flex-end;
  }

  .bar button {
    width: 2.5rem;
    height: 2.5rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--soft);
  }

  .bar button:hover {
    color: var(--text);
    background: var(--wash-strong);
  }

  .bar .play {
    width: 3rem;
    height: 3rem;
    color: var(--text);
    box-shadow: inset 0 0 0 1.5px var(--text);
  }

  .bar .on {
    color: var(--accent);
  }

  .time {
    margin-right: 0.5rem;
    font-size: var(--text-s);
    color: var(--faint);
  }

  .volume {
    width: 5.5rem;
  }

  aside {
    position: fixed;
    z-index: 27;
    right: 1rem;
    bottom: calc(var(--tab-bar) + var(--player-bar) + 1rem);
    width: min(24rem, calc(100vw - 2rem));
    max-height: min(32rem, 62dvh);
    display: flex;
    flex-direction: column;
    padding: 1.25rem 0.75rem 0.75rem;
    border-radius: var(--round-l);
    background: var(--float);
    backdrop-filter: blur(32px) saturate(1.5);
    box-shadow: var(--shade-high);
  }

  aside h2 {
    padding: 0 0.75rem 0.75rem;
  }

  ol {
    overflow-y: auto;
  }

  li button {
    width: 100%;
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 0 1rem;
    padding: 0.5rem 0.75rem;
    border-radius: var(--round-m);
    text-align: start;
  }

  li button:hover {
    background: var(--wash);
  }

  li button :nth-child(3) {
    grid-area: 1 / 2 / 3;
    align-self: center;
  }

  li .on {
    color: var(--accent);
  }

  .whole {
    display: grid;
    gap: 0.75rem;
  }

  .big {
    position: relative;
    width: min(100%, 38dvh);
    justify-self: center;
    aspect-ratio: 1;
    border-radius: var(--round-l);
    box-shadow: var(--shade-high);
  }

  .whole .words {
    margin-top: 0.75rem;
    text-align: center;
  }

  .whole .words b {
    font: 640 1.25rem/1.3 var(--font-title);
  }

  .whole input {
    height: 2.75rem;
    margin-bottom: -1rem;
  }

  .times {
    display: flex;
    justify-content: space-between;
    font-size: var(--text-s);
    color: var(--faint);
  }

  .whole .keys {
    justify-content: space-between;
  }

  .whole .keys button {
    width: 3.25rem;
    height: 3.25rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--text);
  }

  .whole .keys .play {
    width: 4.25rem;
    height: 4.25rem;
    box-shadow: inset 0 0 0 1.5px var(--text);
  }

  .whole .keys .on {
    color: var(--accent);
  }

  .whole ol {
    margin: 0 -0.75rem;
  }

  @media (max-width: 860px) {
    .bar {
      grid-template-columns: 1fr auto auto;
      gap: 0.25rem;
      padding: 0 0.75rem;
    }

    .bar .wide,
    .time,
    .volume,
    .extra button:nth-of-type(2) {
      display: none !important;
    }
  }
</style>
