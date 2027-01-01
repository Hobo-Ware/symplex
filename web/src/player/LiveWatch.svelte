<script lang="ts">
  import type Hls from 'hls.js';
  import { onMount } from 'svelte';
  import { fade, fly } from 'svelte/transition';
  import { send, tellServer, withToken } from '../lib/api';
  import { picture } from '../lib/look.svelte';
  import { back, go, route } from '../lib/router.svelte';
  import { session as server } from '../lib/session.svelte';
  import { byChannel, type Channel, HOUR, isOn, loadChannels, loadGrid, loadPlans, nameOf, partOf, planFor, type Programme, seconds, share, showingOf, timeOf } from '../lib/tv.svelte';
  import Button from '../parts/Button.svelte';
  import Icon from '../parts/Icon.svelte';
  import ChannelLogo from '../parts/tv/ChannelLogo.svelte';
  import ProgrammeSheet from '../parts/tv/ProgrammeSheet.svelte';
  import { pauseMusic } from './music.svelte';

  let { start: first }: { start: string } = $props();

  const LIVE_WITHIN = 10;
  const SURF_PAUSE = 350;
  const TYPE_PAUSE = 1400;

  let video: HTMLVideoElement | undefined = $state();
  let shell: HTMLElement | undefined = $state();
  let channels = $state.raw<Channel[]>([]);
  let list = $state.raw<Programme[]>([]);
  let current = $state('');
  let failure = $state('');
  let paused = $state(true);
  let waiting = $state(true);
  let began = $state(false);
  let awake = $state(true);
  let full = $state(false);
  let muted = $state(false);
  let volume = $state(Number(localStorage.getItem('volume') ?? 1));
  let now = $state(seconds());
  let time = $state(0);
  let range = $state({ from: 0, to: 0 });
  let typed = $state('');
  let listing = $state(false);
  let about = $state<Programme | null>(null);
  let aim = $state<number | null>(null);
  let dragging = $state(false);

  let hls: Hls | null = null;
  let held: { id: string } | null = null;
  let turn = 0;
  let line: Promise<unknown> = Promise.resolve();
  let retried = 0;
  let gone = false;
  let tabbed = false;
  let sleep: ReturnType<typeof setTimeout> | undefined;
  let surfing: ReturnType<typeof setTimeout> | undefined;
  let typing: ReturnType<typeof setTimeout> | undefined;

  const rows = $derived(byChannel(list));
  const channel = $derived(channels.find((c) => c.id === current));
  const behind = $derived(began ? Math.max(0, range.to - time) : 0);
  const live = $derived(behind < LIVE_WITHIN);
  const watching = $derived(live ? now : now - behind);
  const programme = $derived((rows.get(current) ?? []).find((p) => isOn(p, watching)));
  const following = $derived((rows.get(current) ?? []).find((p) => showingOf(p).beginsAt > watching));
  const window = $derived(programme ? { from: showingOf(programme).beginsAt, to: showingOf(programme).endsAt } : { from: now - HOUR / 2, to: now });
  const kept = $derived(Math.max(window.from, now - (range.to - range.from)));
  const shown = $derived(awake || paused || !!failure || !!typed || listing);
  const portion = (at: number) => Math.min(1, Math.max(0, (at - window.from) / (window.to - window.from))) * 100;
  const onNow = (id: string) => (rows.get(id) ?? []).find((p) => isOn(p, now));

  function tell(state: 'playing' | 'paused' | 'stopped', id = held?.id, final = false) {
    if (!id) return Promise.resolve(undefined);
    return tellServer({ ratingKey: id, key: `/livetv/sessions/${id}`, state, time: Math.round(time * 1000) }, final).then((reason) => {
      if (reason && id === held?.id) end(reason);
      return reason;
    });
  }

  function end(reason: string) {
    turn++;
    hls?.destroy();
    hls = null;
    held = null;
    video?.pause();
    failure = reason;
  }

  function readRange() {
    if (!video?.seekable.length) return;
    range = { from: video.seekable.start(0), to: hls?.liveSyncPosition ?? video.seekable.end(video.seekable.length - 1) };
    if (!dragging) time = video.currentTime;
  }

  function tune(id: string) {
    const mine = ++turn;
    hls?.destroy();
    hls = null;
    failure = '';
    waiting = true;
    began = false;
    range = { from: 0, to: 0 };
    current = id;
    go(`/watch/live/${encodeURIComponent(id)}`, { replace: true, keepScroll: true });
    line = line.then(() => (mine === turn && !gone ? connect(id, mine) : undefined));
  }

  async function connect(id: string, mine: number) {
    const target = channels.find((c) => c.id === id);
    if (!target) {
      failure = 'This channel is not on the server any more.';
      return;
    }
    held = null;
    try {
      const reply = await send('POST', `/livetv/dvrs/${target.dvr}/channels/${encodeURIComponent(id)}/tune`);
      const tuned = reply?.Metadata?.[0];
      const source = tuned?.Media?.[0]?.Part[0]?.key;
      if (!tuned || !source) throw new Error('This channel could not be tuned.');
      held = { id: tuned.ratingKey };
      if (gone) return void tell('stopped', held.id, true);
      if (mine === turn) await play(withToken(source), mine);
    } catch (error) {
      if (mine === turn) failure = (error as Error).message;
    }
  }

  async function play(source: string, mine: number) {
    const { default: Player } = await import('hls.js');
    if (mine !== turn || gone || !video) return;
    if (Player.isSupported()) {
      const player = new Player({ liveDurationInfinity: true, backBufferLength: 90, maxBufferLength: 30, manifestLoadingTimeOut: 30_000, fragLoadingTimeOut: 30_000 });
      hls = player;
      let healed = false;
      player.on(Player.Events.ERROR, (_, problem) => {
        if (!problem.fatal || player !== hls) return;
        if (problem.type === Player.ErrorTypes.MEDIA_ERROR && !healed) {
          healed = true;
          player.recoverMediaError();
        } else lost();
      });
      player.loadSource(source);
      player.attachMedia(video);
    } else video.src = source;
    video.volume = volume;
    await video.play().catch(() => (paused = true));
  }

  async function lost() {
    const mine = turn;
    if ((await tell(paused ? 'paused' : 'playing')) || mine !== turn) return;
    if (Date.now() - retried > 60_000) {
      retried = Date.now();
      tune(current);
    } else {
      hls?.destroy();
      hls = null;
      failure = 'The broadcast stopped. The signal may be weak, or a recording may need the tuner.';
    }
  }

  function surf(by: number) {
    if (!channels.length) return;
    const at = channels.findIndex((c) => c.id === current);
    select(channels[(at + by + channels.length) % channels.length]!.id, SURF_PAUSE);
  }

  function select(id: string, delay = 0) {
    if (id === current && !failure) return;
    current = id;
    waiting = true;
    failure = '';
    video?.pause();
    clearTimeout(surfing);
    surfing = setTimeout(() => tune(id), delay);
    wake();
  }

  function type(key: string) {
    typed = (typed + key).slice(0, 6);
    clearTimeout(typing);
    typing = setTimeout(() => {
      const found = channels.find((c) => c.vcn === typed) ?? channels.find((c) => c.vcn.split('.')[0] === typed);
      typed = '';
      if (found) select(found.id);
    }, TYPE_PAUSE);
  }

  function wake() {
    awake = true;
    clearTimeout(sleep);
    sleep = setTimeout(() => !dragging && (awake = false), 3200);
  }

  function toggle() {
    if (!video) return;
    if (video.paused) void video.play();
    else video.pause();
    wake();
  }

  function seek(to: number) {
    if (!video || !began) return;
    video.currentTime = time = Math.min(range.to, Math.max(range.from + 2, to));
    wake();
  }

  function toLive() {
    seek(range.to);
    if (video?.paused) void video.play();
  }

  const wallAt = (event: PointerEvent) => {
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    return window.from + Math.min(1, Math.max(0, (event.clientX - box.left) / box.width)) * (window.to - window.from);
  };

  function setVolume(value: number) {
    volume = Math.min(1, Math.max(0, value));
    muted = false;
    localStorage.setItem('volume', String(volume));
  }

  function toggleFull() {
    if (document.fullscreenElement) void document.exitFullscreen();
    else if (shell?.requestFullscreen) void shell.requestFullscreen();
    else (video as unknown as { webkitEnterFullscreen?: () => void })?.webkitEnterFullscreen?.();
  }

  function keys(event: KeyboardEvent) {
    if (event.key === 'Tab') tabbed = true;
    if (event.metaKey || event.ctrlKey || event.altKey || about) return;
    const target = event.target as HTMLElement;
    const onControl = tabbed && target.closest?.('button, a, input');
    if (listing && (event.key === 'ArrowUp' || event.key === 'ArrowDown')) {
      const entries = [...(shell?.querySelectorAll<HTMLElement>('.list button') ?? [])];
      entries[entries.indexOf(document.activeElement as HTMLElement) + (event.key === 'ArrowUp' ? -1 : 1)]?.focus();
      return event.preventDefault();
    }
    if (event.key === ' ' && onControl) return;
    const run: Record<string, () => void> = {
      ' ': toggle,
      k: toggle,
      ArrowLeft: () => seek(time - 10),
      ArrowRight: () => seek(time + 10),
      ArrowUp: () => surf(1),
      ArrowDown: () => surf(-1),
      PageUp: () => surf(1),
      PageDown: () => surf(-1),
      '+': () => setVolume(volume + 0.05),
      '-': () => setVolume(volume - 0.05),
      m: () => (muted = !muted),
      f: toggleFull,
      l: toLive,
      g: () => openList(),
      Escape: () => {
        if (listing) listing = false;
        else if (!document.fullscreenElement) back('/live');
      },
    };
    if (/^[0-9.]$/.test(event.key)) type(event.key);
    else if (!run[event.key]) return;
    else run[event.key]!();
    event.preventDefault();
    wake();
  }

  function openList() {
    listing = !listing;
    if (listing) requestAnimationFrame(() => {
      const here = shell?.querySelector<HTMLElement>('.list .here');
      here?.scrollIntoView({ block: 'center' });
      here?.focus({ preventScroll: true });
    });
  }

  let lastTap = 0;
  let tapTimer: ReturnType<typeof setTimeout> | undefined;

  function tap(event: PointerEvent) {
    if (event.button) return;
    if (listing) {
      listing = false;
      return;
    }
    if (event.pointerType === 'mouse') {
      if (Date.now() - lastTap < 280) {
        clearTimeout(tapTimer);
        toggleFull();
      } else tapTimer = setTimeout(toggle, 180);
      lastTap = Date.now();
    } else if (shown && !paused) awake = false;
    else wake();
  }

  async function loadList() {
    now = seconds();
    list = await loadGrid(now - HOUR, now + 4 * HOUR).catch(() => list);
  }

  onMount(() => {
    pauseMusic();
    wake();
    current = first;
    loadChannels().then(
      (found) => {
        channels = found;
        if (!gone) tune(first);
      },
      (error: Error) => (failure = error.message),
    );
    void loadList();
    void loadPlans().catch(() => {});
    const clock = setInterval(() => {
      now = seconds();
      readRange();
    }, 1000);
    const beat = setInterval(() => tell(paused ? 'paused' : 'playing'), 10_000);
    const fresh = setInterval(loadList, 20 * 60_000);
    const leaving = () => tell('stopped', held?.id, true);
    addEventListener('pagehide', leaving);
    return () => {
      gone = true;
      for (const timer of [clock, beat, fresh]) clearInterval(timer);
      for (const timer of [sleep, surfing, typing, tapTimer]) clearTimeout(timer);
      removeEventListener('pagehide', leaving);
      if (document.fullscreenElement && !route.path.startsWith('/watch/')) void document.exitFullscreen();
      leaving();
      hls?.destroy();
    };
  });

  $effect(() => {
    if (video) {
      video.volume = volume;
      video.muted = muted;
    }
  });

  $effect(() => {
    if (!('mediaSession' in navigator) || !channel) return;
    const cover = picture(programme?.thumb, 640, 360);
    navigator.mediaSession.metadata = new MediaMetadata({ title: programme ? nameOf(programme) : channel.title, artist: channel.title, artwork: cover ? [{ src: cover, sizes: '640x360' }] : [] });
    navigator.mediaSession.setActionHandler('nexttrack', () => surf(1));
    navigator.mediaSession.setActionHandler('previoustrack', () => surf(-1));
  });

  $effect(() => {
    if (!('wakeLock' in navigator) || paused) return;
    const lock = navigator.wakeLock.request('screen').catch(() => null);
    return () => void lock.then((held) => held?.release());
  });
</script>

<svelte:window onkeydown={keys} onpointerdowncapture={() => (tabbed = false)} />
<svelte:document onfullscreenchange={() => (full = !!document.fullscreenElement)} />
<svelte:head><title>{channel?.title ?? 'Live TV'} · {server.name}</title></svelte:head>

<div class={{ player: true, resting: !shown }} bind:this={shell} role="region" aria-label="Live TV player" onpointermove={(event) => event.pointerType === 'mouse' && wake()}>
  <!-- svelte-ignore a11y_media_has_caption -->
  <video
    bind:this={video}
    playsinline
    class={{ hidden: !began }}
    onpointerup={tap}
    ontimeupdate={readRange}
    onplay={() => (paused = false)}
    onpause={() => {
      paused = true;
      if (began) tell('paused');
    }}
    onwaiting={() => (waiting = true)}
    onplaying={() => {
      waiting = false;
      began = true;
      readRange();
      tell('playing');
    }}
    onerror={() => !hls && video?.src && lost()}
  ></video>

  {#if !began && !failure && channel}
    <div class="tuning" out:fade={{ duration: 200 }}>
      <ChannelLogo url={channel.thumb} name={channel.title} width={144} height={90} />
    </div>
  {/if}
  {#if waiting && !failure}<div class={{ spinner: true, low: !began }} role="status" transition:fade={{ delay: 300, duration: 200 }}><span class="away">Tuning</span></div>{/if}
  {#if typed}<div class="typed numbers" aria-live="polite">{typed}</div>{/if}

  {#if failure}
    <div class="failure" role="alert">
      <Icon name="triangle-alert" size={36} />
      <h2>{channel?.title ?? 'This channel'} is not playing</h2>
      <p>{failure}</p>
      <div><Button icon="refresh-cw" label="Try again" tone="main" onclick={() => tune(current)} /><Button icon="list" label="Other channels" onclick={openList} /></div>
    </div>
  {/if}

  <div class="top" inert={!shown}>
    <Button icon="arrow-left" label="Back" text={false} tone="bare" size="l" onclick={() => back('/live')} />
    {#if channel}
      <ChannelLogo url={channel.thumb} name={channel.title} />
      <div class="titles"><b class="clip">{channel.title}</b><span class="numbers">{channel.vcn}</span></div>
    {/if}
  </div>

  {#if listing}
    <aside class="list" transition:fly={{ x: 40, duration: 260 }}>
      <h2>Channels</h2>
      <ul>
        {#each channels as entry (entry.id)}
          {const p = $derived(onNow(entry.id))}
          <li>
            <button class={{ here: entry.id === current }} aria-current={entry.id === current} onclick={() => { listing = false; select(entry.id); }}>
              <ChannelLogo url={entry.thumb} name={entry.title} />
              <span class="text"><b class="clip">{p ? nameOf(p) : entry.title}</b><span class="clip numbers">{entry.vcn} {entry.title}</span>{#if p}<i class="bar"><i style:width="{share(p, now) * 100}%"></i></i>{/if}</span>
            </button>
          </li>
        {/each}
      </ul>
    </aside>
  {/if}

  <div class="controls" inert={!shown || listing}>
    <div class="now">
      <div class="names">
        <h1 class="clip">{#if programme && planFor(programme)}<i class="dot" title="Recording"></i>{/if}{programme ? nameOf(programme) : (channel?.title ?? '\u00a0')}</h1>
        <p class="clip numbers">{programme ? [partOf(programme), `${timeOf(window.from)} to ${timeOf(window.to)}`].filter(Boolean).join(' · ') : 'No guide for this channel'}</p>
      </div>
      {#if following}<p class="after numbers"><span>Next, {timeOf(showingOf(following).beginsAt)}</span><b class="clip">{nameOf(following)}</b></p>{/if}
    </div>
    <div
      class={{ track: true, dragging }}
      role="slider"
      tabindex="0"
      aria-label="Position"
      aria-valuemin={Math.round(kept)}
      aria-valuemax={Math.round(now)}
      aria-valuenow={Math.round(watching)}
      aria-valuetext={live ? 'Live' : `${Math.round(behind / 60)} minutes behind live`}
      onpointermove={(event) => {
        aim = wallAt(event);
        if (dragging) time = Math.min(range.to, Math.max(range.from, range.to - (now - aim)));
      }}
      onpointerleave={() => !dragging && (aim = null)}
      onpointerdown={(event) => {
        event.currentTarget.setPointerCapture(event.pointerId);
        dragging = true;
        aim = wallAt(event);
      }}
      onpointerup={(event) => {
        dragging = false;
        seek(range.to - (now - wallAt(event)));
        if (event.pointerType !== 'mouse') aim = null;
      }}
      onpointercancel={() => (dragging = false)}
    >
      <div class="rail">
        <i class="loaded" style:left="{portion(kept)}%" style:width="{portion(now) - portion(kept)}%"></i>
        <i class="played" style:width="{portion(watching)}%"></i>
      </div>
      <i class="knob" style:left="{portion(watching)}%"></i>
      {#if aim !== null}<span class="aim numbers" style:left="{portion(Math.min(now, Math.max(kept, aim)))}%">{timeOf(Math.min(now, Math.max(kept, aim)))}</span>{/if}
    </div>
    <div class="keys">
      <Button icon={paused ? 'play' : 'pause'} label={paused ? 'Play' : 'Pause'} text={false} tone="bare" size="l" fill onclick={toggle} />
      <Button icon="rotate-ccw" label="Back 10 seconds" text={false} tone="bare" onclick={() => seek(time - 10)} />
      <Button icon="chevron-down" label="Channel down" text={false} tone="bare" onclick={() => surf(-1)} />
      <Button icon="chevron-up" label="Channel up" text={false} tone="bare" onclick={() => surf(1)} />
      <div class="volume">
        <Button icon={muted || !volume ? 'volume-x' : volume < 0.5 ? 'volume-1' : 'volume-2'} label={muted ? 'Unmute' : 'Mute'} text={false} tone="bare" onclick={() => (muted = !muted)} />
        <input type="range" min="0" max="1" step="0.02" aria-label="Volume" value={muted ? 0 : volume} style:--portion="{(muted ? 0 : volume) * 100}%" oninput={(event) => setVolume(event.currentTarget.valueAsNumber)} />
      </div>
      <button class={{ live: true, on: live && !paused }} disabled={!began} title="Go to live" onclick={toLive}><i></i>{live ? 'Live' : `${behind < 60 ? `${Math.round(behind)} s` : `${Math.round(behind / 60)} min`} behind`}</button>
      <span class="space"></span>
      {#if programme}<Button icon={server.me?.admin ? 'circle' : 'info'} label={server.me?.admin ? 'Record or read about this' : 'About this programme'} text={false} tone="bare" onclick={() => (about = programme)} />{/if}
      <Button icon="list" label="Channels" text={false} tone="bare" onclick={openList} />
      {#if document.pictureInPictureEnabled}<Button icon="picture-in-picture-2" label="Small window" text={false} tone="bare" onclick={() => (document.pictureInPictureElement ? document.exitPictureInPicture() : video?.requestPictureInPicture())} />{/if}
      <Button icon={full ? 'minimize' : 'maximize'} label={full ? 'Leave full screen' : 'Full screen'} text={false} tone="bare" onclick={toggleFull} />
    </div>
  </div>
  {#if about}<ProgrammeSheet programme={about} watching close={() => (about = null)} />{/if}
</div>

<style>
  .player {
    position: fixed;
    inset: 0;
    z-index: 60;
    overflow: hidden;
    color-scheme: dark;
    color: var(--text);
    background: black;
    user-select: none;
    -webkit-user-select: none;
  }

  .resting {
    cursor: none;
  }

  video {
    width: 100%;
    height: 100%;
    object-fit: contain;
    transition: opacity 240ms;
  }

  .hidden {
    opacity: 0;
  }

  .tuning {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    padding-bottom: 3rem;
    pointer-events: none;
  }

  .spinner {
    position: absolute;
    inset: 0;
    margin: auto;
    width: 3.5rem;
    height: 3.5rem;
    border-radius: 50%;
    border: 3px solid oklch(1 0 0 / 0.2);
    border-top-color: white;
    animation: turn 900ms linear infinite;
    pointer-events: none;
  }

  .low {
    top: 12rem;
    width: 1.75rem;
    height: 1.75rem;
  }

  .typed {
    position: absolute;
    top: calc(1.25rem + env(safe-area-inset-top));
    right: 1.75rem;
    font: 640 3rem/1 var(--font-title);
    text-shadow: 0 2px 12px oklch(0 0 0 / 0.7);
  }

  .top,
  .controls {
    position: absolute;
    inset: 0 0 auto;
    transition:
      opacity 260ms,
      translate 360ms var(--ease);
    pointer-events: none;
  }

  .top {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    padding: calc(0.875rem + env(safe-area-inset-top)) 1.25rem 4rem;
    background: linear-gradient(oklch(0.08 0.005 230 / 0.75), transparent);
  }

  .top > :global(*),
  .controls > * {
    pointer-events: auto;
  }

  .titles {
    display: grid;
    min-width: 0;
  }

  .titles b {
    font: 640 1.125rem/1.3 var(--font-title);
  }

  .titles span {
    font-size: var(--text-s);
    color: var(--soft);
  }

  .controls {
    inset: auto 0 0;
    padding: 6rem clamp(1rem, 2.5vw, 2.25rem) calc(1rem + env(safe-area-inset-bottom));
    background: linear-gradient(transparent, oklch(0.08 0.005 230 / 0.88));
  }

  .resting .top {
    opacity: 0;
    translate: 0 -10px;
  }

  .resting .controls {
    opacity: 0;
    translate: 0 10px;
  }

  .now {
    display: flex;
    align-items: end;
    justify-content: space-between;
    gap: 2rem;
    margin-bottom: 0.75rem;
  }

  .names {
    min-width: 0;
  }

  h1 {
    font-size: clamp(1.375rem, 1rem + 1.4vw, 2.125rem);
  }

  .now p {
    color: var(--soft);
  }

  .after {
    display: grid;
    flex: 0 1 18rem;
    min-width: 0;
    justify-items: end;
    font-size: var(--text-s);
  }

  .after b {
    max-width: 100%;
    font-weight: 540;
    color: var(--text);
  }

  .dot {
    display: inline-block;
    width: 0.75rem;
    height: 0.75rem;
    margin-right: 0.625rem;
    border-radius: 50%;
    background: var(--danger);
    vertical-align: 0.125rem;
  }

  .track {
    position: relative;
    height: 1.5rem;
    display: grid;
    align-items: center;
    cursor: pointer;
    touch-action: none;
  }

  .rail {
    position: relative;
    height: 4px;
    border-radius: 4px;
    overflow: hidden;
    background: oklch(1 0 0 / 0.2);
    transition: height var(--quick) var(--ease);
  }

  .track:hover .rail,
  .dragging .rail {
    height: 7px;
  }

  .rail i {
    position: absolute;
    inset: 0 auto 0 0;
  }

  .loaded {
    background: oklch(1 0 0 / 0.36);
  }

  .played {
    background: var(--accent);
  }

  .knob {
    position: absolute;
    width: 0.9375rem;
    height: 0.9375rem;
    margin-left: -0.46875rem;
    border-radius: 50%;
    background: white;
    box-shadow: 0 1px 6px oklch(0 0 0 / 0.5);
    scale: 0;
    transition: scale var(--quick) var(--ease);
  }

  .track:hover .knob,
  .track:focus-visible .knob,
  .dragging .knob {
    scale: 1;
  }

  .aim {
    position: absolute;
    bottom: 1.75rem;
    translate: -50% 0;
    padding: 0.25rem 0.625rem;
    border-radius: var(--round-m);
    background: var(--float);
    font-size: var(--text-s);
    font-weight: 600;
    white-space: nowrap;
    pointer-events: none;
  }

  .keys {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    margin: 0.25rem -0.625rem 0;
  }

  .keys :global(.button),
  .top :global(.button) {
    color: var(--text);
  }

  .live {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    height: 2.75rem;
    padding: 0 0.75rem;
    border-radius: var(--round-m);
    font-size: var(--text-s);
    font-weight: 560;
    white-space: nowrap;
  }

  .live:hover {
    background: var(--wash);
  }

  .live i {
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 50%;
    background: var(--faint);
  }

  .live.on i {
    background: var(--danger);
  }

  .space {
    flex: 1;
  }

  .volume {
    display: flex;
    align-items: center;
  }

  .volume input {
    appearance: none;
    width: 0;
    height: 1.5rem;
    margin: 0;
    opacity: 0;
    background: linear-gradient(to right, white var(--portion), oklch(1 0 0 / 0.3) var(--portion)) center / 100% 3px no-repeat;
    transition:
      width 240ms var(--ease),
      opacity var(--quick);
  }

  .volume:hover input,
  .volume:focus-within input {
    width: 5.5rem;
    margin-right: 0.5rem;
    opacity: 1;
  }

  .volume input::-webkit-slider-thumb {
    appearance: none;
    width: 0.75rem;
    height: 0.75rem;
    border-radius: 50%;
    background: white;
  }

  .failure {
    position: absolute;
    inset: 0;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 0.75rem;
    padding: 2rem;
    text-align: center;
    background: oklch(0.1 0.006 230 / 0.86);
  }

  .failure p {
    max-width: 30rem;
    color: var(--soft);
    text-wrap: balance;
  }

  .failure div {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.625rem;
    margin-top: 0.75rem;
  }

  .list {
    position: absolute;
    inset: 0 0 0 auto;
    z-index: 2;
    display: flex;
    flex-direction: column;
    width: min(24rem, 100vw);
    padding: calc(1.25rem + env(safe-area-inset-top)) 0 0;
    background: var(--float);
    backdrop-filter: blur(28px) saturate(1.4);
    box-shadow: var(--shade-high);
  }

  .list h2 {
    padding: 0 1.25rem 0.75rem;
    font-size: var(--text-l);
  }

  .list ul {
    flex: 1;
    overflow-y: auto;
    padding: 0 0.5rem calc(1rem + env(safe-area-inset-bottom));
    scrollbar-width: thin;
  }

  .list button {
    display: flex;
    align-items: center;
    gap: 0.875rem;
    width: 100%;
    min-height: 4.25rem;
    padding: 0.5rem 0.75rem;
    border-radius: var(--round-m);
    text-align: left;
  }

  .list button:hover,
  .list button:focus-visible {
    background: var(--wash);
    outline: 0;
  }

  .text {
    flex: 1;
    display: grid;
    min-width: 0;
  }

  .text b {
    font-weight: 560;
  }

  .here b {
    color: var(--accent);
  }

  .text span {
    font-size: var(--text-s);
    color: var(--soft);
  }

  .bar {
    height: 2px;
    margin-top: 0.375rem;
    border-radius: 2px;
    background: var(--wash-strong);
    overflow: hidden;
  }

  .bar i {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  @keyframes turn {
    to {
      rotate: 360deg;
    }
  }

  @media (max-width: 700px) {
    .volume,
    .after,
    .keys :global(.button[aria-label='Small window']) {
      display: none;
    }
  }
</style>
