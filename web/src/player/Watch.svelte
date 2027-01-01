<script lang="ts">
  import type Hls from 'hls.js';
  import { onMount } from 'svelte';
  import { fade, fly } from 'svelte/transition';
  import { address, get, headers, identity, item as loadItem, send, tellServer, withToken } from '../lib/api';
  import { bitrate, channels, clock, endsAt, episodeCode, resolution } from '../lib/format';
  import { picture, stillOf } from '../lib/look.svelte';
  import { back, go, route } from '../lib/router.svelte';
  import { session as server } from '../lib/session.svelte';
  import { report } from '../lib/toast.svelte';
  import type { Item, Stream } from '../lib/types';
  import Card from '../parts/Card.svelte';
  import Button from '../parts/Button.svelte';
  import Icon from '../parts/Icon.svelte';
  import Menu, { type Entry } from '../parts/Menu.svelte';
  import Picture from '../parts/Picture.svelte';
  import Scene from '../parts/Scene.svelte';
  import { pauseMusic } from './music.svelte';
  import { canPlayDirectly, isPicture, QUALITIES, streamAddress, type Quality } from './source';
  import { cuesAt, parseCues, type Cue } from './subtitles';

  let { id }: { id: string } = $props();

  const newSession = () => Math.random().toString(36).slice(2, 12) + Date.now().toString(36);
  let session = newSession();

  let video: HTMLVideoElement | undefined = $state();
  let shell: HTMLElement | undefined = $state();
  let item = $state<Item | null>(null);
  let queue = $state<Item[]>([]);
  let mediaIndex = $state(0);
  let quality = $state<Quality>(QUALITIES.find((q) => q.label === localStorage.getItem('quality')) ?? null);
  let mode = $state<'direct' | 'stream'>('direct');
  let failure = $state('');
  let halted = $state(false);

  let time = $state(0);
  let duration = $state(0);
  let buffered = $state(0);
  let paused = $state(true);
  let waiting = $state(true);
  let volume = $state(Number(localStorage.getItem('volume') ?? 1));
  let muted = $state(false);
  let speed = $state(1);
  let full = $state(false);
  let awake = $state(true);
  let aim = $state<{ x: number; time: number } | null>(null);
  let dragging = $state(false);
  let nudge = $state<{ side: 'back' | 'forward'; key: number } | null>(null);
  let info = $state(false);
  let stayed = $state(false);
  let cues = $state.raw<Cue[]>([]);
  let shift = $state(0);
  let textSize = $state(Number(localStorage.getItem('subtitle-size') ?? 1));

  let hls: Hls | null = null;
  let sleep: ReturnType<typeof setTimeout> | undefined;
  let lastReport = 0;
  let retried = false;
  let changing = false;
  let started = $state(false);
  let finished = $state(false);
  let help = $state(false);
  let alike = $state<Item[]>([]);
  let tabbed = false;

  const media = $derived(item?.Media?.[mediaIndex]);
  const part = $derived(media?.Part[0]);
  const audioTracks = $derived(part?.Stream?.filter((s) => s.streamType === 2) ?? []);
  const subtitleTracks = $derived(part?.Stream?.filter((s) => s.streamType === 3) ?? []);
  const audio = $derived(audioTracks.find((s) => s.selected) ?? audioTracks[0]);
  const subtitle = $derived(subtitleTracks.find((s) => s.selected));
  const at = $derived(queue.findIndex((entry) => entry.ratingKey === id));
  const next = $derived(at >= 0 ? queue[at + 1] : undefined);
  const previous = $derived(at > 0 ? queue[at - 1] : undefined);
  let ratio = $state(16 / 9);
  const lines = $derived(cuesAt(cues, time - shift));
  const chapters = $derived((item?.Chapter ?? []).filter((c) => c.startTimeOffset > 0));
  const chapterNow = $derived((item?.Chapter ?? []).findLast((c) => c.startTimeOffset <= (aim?.time ?? time) * 1000));
  const marker = $derived(item?.Marker?.find((m) => time * 1000 >= m.startTimeOffset && time * 1000 < m.endTimeOffset - 1000));
  const credits = $derived(item?.Marker?.find((m) => m.type === 'credits' && m.final !== false));
  const endingAt = $derived(credits ? credits.startTimeOffset / 1000 : duration > 300 ? duration - 25 : duration - 8);
  const ending = $derived(!!next && !stayed && duration > 30 && time >= endingAt);
  const shown = $derived(!finished && (awake || paused || !!failure || info));
  const PAST_THE_END = 12;
  const portion = (seconds: number) => (duration ? Math.min(1, Math.max(0, seconds / duration)) * 100 : 0);

  function tell(state: 'playing' | 'paused' | 'stopped' | 'buffering', final = false) {
    if (!item || changing || halted) return;
    lastReport = Date.now();
    const about = session;
    void tellServer({ ratingKey: item.ratingKey, key: item.key, state, time: Math.round(time * 1000), duration: Math.round((duration || (item.duration ?? 0) / 1000) * 1000), 'X-Plex-Session-Identifier': session, 'X-Plex-Product': 'SymPlex Web', 'X-Plex-Platform': identity.browser, 'X-Plex-Device-Name': `SymPlex Web (${identity.browser})` }, final).then((reason) => reason && about === session && halt(reason));
  }

  function halt(reason: string) {
    close();
    halted = true;
    video?.pause();
    session = newSession();
    failure = reason;
  }

  function close() {
    hls?.destroy();
    hls = null;
    if (mode === 'stream') void fetch(withToken('/video/:/transcode/universal/stop', { session }), { headers: headers(), keepalive: true }).catch(() => {});
  }

  async function open(from: number, stream = false) {
    if (!video || !item || !media) return;
    close();
    failure = '';
    halted = false;
    waiting = true;
    mode = !stream && !quality && !isPicture(subtitle) && canPlayDirectly(media, audio) ? 'direct' : 'stream';
    duration = (media.duration ?? item.duration ?? 0) / 1000;
    time = from;
    if (mode === 'direct') {
      video.src = withToken(part!.key);
      video.currentTime = from;
    } else {
      const source = streamAddress(item, { session, mediaIndex, quality, subtitle, offset: from });
      const { default: Player } = await import('hls.js');
      if (Player.isSupported()) {
        hls = new Player({ startPosition: from, maxBufferLength: 40, maxMaxBufferLength: 90, backBufferLength: 60, manifestLoadingTimeOut: 30_000, fragLoadingTimeOut: 60_000, xhrSetup: (xhr) => xhr.setRequestHeader('X-Plex-Client-Identifier', identity.client) });
        hls.on(Player.Events.ERROR, (_, problem) => {
          if (!problem.fatal) return;
          if (duration > 60 && duration - time < PAST_THE_END) return finish();
          if (problem.type === Player.ErrorTypes.MEDIA_ERROR && !retried) {
            retried = true;
            hls?.recoverMediaError();
          } else failure = 'The server could not convert this file for your browser.';
        });
        hls.loadSource(source);
        hls.attachMedia(video);
      } else {
        video.src = source;
        video.currentTime = from;
      }
    }
    video.playbackRate = speed;
    video.volume = volume;
    await video.play().catch((error: DOMException) => {
      if (error.name === 'NotAllowedError') paused = true;
    });
  }

  function finish() {
    hls?.stopLoad();
    if (next && !stayed) return void change(next);
    tell('stopped');
    if (item?.type !== 'movie' || document.pictureInPictureElement) return back('/');
    finished = true;
    video?.pause();
  }

  async function loadAlike(found: Item) {
    if (found.type !== 'movie') return;
    const hubs = (await get(`/library/metadata/${found.ratingKey}/related`, { count: 12 }).catch(() => null))?.Hub ?? [];
    alike = [...new Map(hubs.flatMap((hub) => hub.Metadata ?? []).map((entry) => [entry.ratingKey, entry])).values()].filter((entry) => ['movie', 'show'].includes(entry.type) && !entry.viewCount && entry.ratingKey !== found.ratingKey).slice(0, 6);
  }

  function again() {
    finished = false;
    void open(0, mode === 'stream');
  }

  function onerror() {
    if (mode === 'direct') void open(time, true);
    else if (!hls) failure = 'This file did not play.';
  }

  async function start() {
    failure = '';
    try {
      const found = await loadItem(id, { includeChapters: 1, includeMarkers: 1 });
      item = found;
      changing = false;
      const asked = route.query.get('from');
      await open((asked !== null ? Number(asked) : (found.viewOffset ?? 0)) / 1000);
      started = true;
      void loadQueue(found);
      void loadAlike(found);
      void loadSubtitles();
      describe(found);
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  async function loadQueue(found: Item) {
    const list = route.query.get('list');
    if (list) queue = (await get(`/playlists/${list}/items`)).Metadata ?? [];
    else if (found.type === 'episode' && found.grandparentRatingKey) queue = (await get(`/library/metadata/${found.grandparentRatingKey}/allLeaves`)).Metadata ?? [];
  }

  async function loadSubtitles() {
    cues = [];
    if (!subtitle || isPicture(subtitle)) return;
    const wanted = subtitle.id;
    try {
      const answer = await fetch(withToken(`/library/streams/${wanted}`, { format: 'vtt', encoding: 'utf-8' }));
      if (!answer.ok) throw new Error('These subtitles did not load');
      const parsed = parseCues(await answer.text());
      if (subtitle?.id === wanted) cues = parsed;
    } catch (error) {
      report(error);
    }
  }

  function describe(found: Item) {
    if (!('mediaSession' in navigator)) return;
    const cover = picture(stillOf(found), 640, 360);
    navigator.mediaSession.metadata = new MediaMetadata({ title: found.title, artist: found.grandparentTitle ?? server.name, artwork: cover ? [{ src: cover, sizes: '640x360' }] : [] });
    navigator.mediaSession.setActionHandler('seekbackward', () => jump(-10));
    navigator.mediaSession.setActionHandler('seekforward', () => jump(10));
    navigator.mediaSession.setActionHandler('nexttrack', () => next && change(next));
  }

  function wake() {
    awake = true;
    clearTimeout(sleep);
    sleep = setTimeout(() => {
      if (!document.querySelector('[role=menu]:popover-open') && !dragging) awake = false;
    }, 2600);
  }

  function toggle() {
    if (!video) return;
    if (video.paused) void video.play();
    else video.pause();
    wake();
  }

  function seek(seconds: number) {
    if (!video) return;
    const target = Math.min(Math.max(0, seconds), Math.max(0, duration - 0.5));
    time = target;
    video.currentTime = target;
    if (target < endingAt) stayed = false;
    tell(paused ? 'paused' : 'playing');
  }

  function jump(by: number) {
    seek(time + by);
    nudge = { side: by < 0 ? 'back' : 'forward', key: Date.now() };
    wake();
  }

  async function change(target: Item) {
    if (changing) return;
    const list = route.query.get('list');
    tell('stopped', true);
    changing = waiting = true;
    close();
    video?.pause();
    cues = [];
    mediaIndex = shift = time = duration = 0;
    stayed = retried = false;
    go(`/watch/${target.ratingKey}${list ? `?list=${list}` : ''}`, { replace: true, keepScroll: true });
    await start();
  }

  async function pick(kind: 'audioStreamID' | 'subtitleStreamID', stream: Stream | null) {
    if (!part) return;
    const burned = isPicture(subtitle);
    try {
      await send('PUT', `/library/parts/${part.id}`, { [kind]: stream?.id ?? '0', allParts: 1 });
      for (const entry of part.Stream ?? []) if (entry.streamType === (kind === 'audioStreamID' ? 2 : 3)) entry.selected = entry.id === stream?.id;
      if (kind === 'audioStreamID' || burned || isPicture(stream ?? undefined)) await open(time, kind === 'audioStreamID' && mode === 'stream');
      if (kind === 'subtitleStreamID') await loadSubtitles();
    } catch (error) {
      report(error);
    }
  }

  function setQuality(value: Quality) {
    quality = value;
    if (value) localStorage.setItem('quality', value.label);
    else localStorage.removeItem('quality');
    void open(time);
  }

  function setVolume(value: number) {
    volume = Math.min(1, Math.max(0, value));
    muted = false;
    if (video) {
      video.volume = volume;
      video.muted = false;
    }
    localStorage.setItem('volume', String(volume));
  }

  function setSpeed(value: number) {
    speed = value;
    if (video) video.playbackRate = value;
  }

  function toggleFull() {
    if (document.fullscreenElement) void document.exitFullscreen();
    else if (shell?.requestFullscreen) void shell.requestFullscreen();
    else (video as unknown as { webkitEnterFullscreen?: () => void })?.webkitEnterFullscreen?.();
  }

  const heightOf = $derived(media?.height ?? 0);
  const allowed = $derived(QUALITIES.filter((q) => Number(q.resolution.split('x')[1]) <= Math.max(heightOf, 240) && q.kbps < Math.max(media?.bitrate ?? 1e9, 400)));

  const settings = $derived.by<Entry[]>(() => [
    { heading: 'Quality' },
    { label: 'Original', note: [resolution(media), bitrate(media?.bitrate)].filter(Boolean).join(', '), on: !quality, run: () => setQuality(null) },
    ...allowed.map((q) => ({ label: q.label, note: q.note, on: quality?.label === q.label, run: () => setQuality(q) })),
    { heading: 'Speed' },
    ...[0.75, 1, 1.25, 1.5, 2].map((s) => ({ label: s === 1 ? 'Normal' : `${s}×`, on: speed === s, run: () => setSpeed(s) })),
    'line',
    { label: info ? 'Hide playback details' : 'Playback details', icon: 'info', run: () => (info = !info) },
    ...(matchMedia('(hover: hover)').matches ? [{ label: 'Keyboard shortcuts', icon: 'keyboard', run: () => (help = true) }] : []),
  ]);

  const chapterEntries = $derived<Entry[]>((item?.Chapter ?? []).map((c, n) => ({ label: c.tag || `Chapter ${n + 1}`, note: clock(c.startTimeOffset), on: time * 1000 >= c.startTimeOffset && time * 1000 < (item!.Chapter![n + 1]?.startTimeOffset ?? Infinity), run: () => seek(c.startTimeOffset / 1000) })));

  const SHORTCUTS = [['Space', 'Play or pause'], ['← →', 'Back or forward 10 seconds'], ['↑ ↓', 'Volume'], ['0 to 9', 'Jump to a tenth of the video'], ['F', 'Full screen'], ['M', 'Mute'], ['C', 'Subtitles on or off'], ['S', 'Skip the intro or credits'], ['N', 'Next episode'], ['< >', 'Slower or faster'], ['I', 'Playback details'], ['Esc', 'Leave']];

  const languages = $derived.by<Entry[]>(() => [
    ...(audioTracks.length ? [{ heading: 'Audio' }, ...audioTracks.map((s) => ({ label: s.displayTitle, note: s.title, on: s === audio, run: () => pick('audioStreamID', s) }))] : []),
    { heading: 'Subtitles' },
    { label: 'Off', on: !subtitle, run: () => pick('subtitleStreamID', null) },
    ...subtitleTracks.map((s) => ({ label: s.displayTitle, note: s.title, on: s === subtitle, run: () => pick('subtitleStreamID', s) })),
    ...(cues.length
      ? [
          { heading: 'Subtitle look' },
          { label: 'Larger text', icon: 'plus', run: () => resize(0.15) },
          { label: 'Smaller text', icon: 'chevron-down', run: () => resize(-0.15) },
          { label: 'Show later', note: shift ? `${shift > 0 ? '+' : ''}${shift.toFixed(1)} s now` : undefined, icon: 'clock', run: () => (shift += 0.5) },
          { label: 'Show earlier', icon: 'history', run: () => (shift -= 0.5) },
        ]
      : []),
  ]);

  function resize(by: number) {
    textSize = Math.min(2, Math.max(0.6, textSize + by));
    localStorage.setItem('subtitle-size', String(textSize));
  }

  const SPEEDS = [0.75, 1, 1.25, 1.5, 2];

  function keys(event: KeyboardEvent) {
    if (event.key === 'Tab') tabbed = true;
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    if ((event.target as HTMLElement).closest?.('[role=menu]')) return;
    if (finished) {
      if (event.key === 'Escape') back('/');
      return;
    }
    const onControl = tabbed && (event.target as HTMLElement).closest?.('button, a, input');
    const run: Record<string, () => void> = {
      ' ': () => {
        if (onControl) return;
        (document.activeElement as HTMLElement | null)?.blur();
        toggle();
      },
      k: toggle,
      ArrowLeft: () => jump(-10),
      ArrowRight: () => jump(10),
      j: () => jump(-10),
      l: () => jump(10),
      ArrowUp: () => setVolume(volume + 0.05),
      ArrowDown: () => setVolume(volume - 0.05),
      m: () => {
        muted = !muted;
        if (video) video.muted = muted;
      },
      f: toggleFull,
      i: () => (info = !info),
      c: () => pick('subtitleStreamID', subtitle ? null : (subtitleTracks[0] ?? null)),
      n: () => next && change(next),
      s: () => marker && seek(marker.endTimeOffset / 1000),
      '>': () => setSpeed(SPEEDS[Math.min(SPEEDS.length - 1, SPEEDS.indexOf(speed) + 1)] ?? 1),
      '<': () => setSpeed(SPEEDS[Math.max(0, SPEEDS.indexOf(speed) - 1)] ?? 1),
      '?': () => (help = !help),
      Escape: () => {
        if (help) help = false;
        else if (!document.fullscreenElement) back('/');
      },
    };
    const digit = /^[0-9]$/.test(event.key);
    if (digit) seek((duration * Number(event.key)) / 10);
    else if (!run[event.key]) return;
    else run[event.key]!();
    if (event.key !== ' ' || !onControl) event.preventDefault();
    wake();
  }

  let lastTap = 0;
  let tapTimer: ReturnType<typeof setTimeout> | undefined;

  function tap(event: PointerEvent) {
    if (event.button) return;
    if (event.pointerType === 'mouse') {
      if (Date.now() - lastTap < 280) {
        clearTimeout(tapTimer);
        toggleFull();
      } else tapTimer = setTimeout(toggle, 180);
    } else if (Date.now() - lastTap < 300) {
      const side = event.clientX / innerWidth;
      if (side < 0.36) jump(-10);
      else if (side > 0.64) jump(10);
      else toggle();
    } else if (shown && !paused) awake = false;
    else wake();
    lastTap = Date.now();
  }

  function aimAt(event: PointerEvent) {
    const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const share = Math.min(1, Math.max(0, (event.clientX - box.left) / box.width));
    aim = { x: share * box.width, time: share * duration };
  }

  const previewOf = $derived(part?.indexes ? (seconds: number) => address(withToken(`/library/parts/${part.id}/indexes/sd/${Math.floor(seconds / 2) * 2000}`)) : undefined);

  onMount(() => {
    pauseMusic();
    void start();
    wake();
    const beat = setInterval(() => {
      if (started && Date.now() - lastReport > 9500) tell(paused ? 'paused' : 'playing');
    }, 1000);
    const leaving = () => tell('stopped', true);
    addEventListener('pagehide', leaving);
    return () => {
      clearInterval(beat);
      clearTimeout(sleep);
      removeEventListener('pagehide', leaving);
      if (document.fullscreenElement && !route.path.startsWith('/watch/')) void document.exitFullscreen();
      tell('stopped', true);
      close();
    };
  });

  $effect(() => {
    if (!('wakeLock' in navigator) || paused) return;
    const lock = navigator.wakeLock.request('screen').catch(() => null);
    return () => void lock.then((held) => held?.release());
  });
</script>

<svelte:window onkeydown={keys} onpointerdowncapture={() => (tabbed = false)} />
<svelte:document onfullscreenchange={() => (full = !!document.fullscreenElement)} />
<svelte:head><title>{item?.title ?? 'Playing'} · {server.name}</title></svelte:head>

<div class={{ player: true, resting: !shown }} bind:this={shell} role="region" aria-label="Video player" onpointermove={(event) => event.pointerType === 'mouse' && wake()}>
  <!-- svelte-ignore a11y_media_has_caption -->
  <video
    bind:this={video}
    playsinline
    onresize={() => {
      if (video?.videoHeight) ratio = video.videoWidth / video.videoHeight;
    }}
    poster={started ? undefined : picture(item?.art, 1280, 720)}
    onpointerup={tap}
    ontimeupdate={() => {
      if (!dragging && video && !video.seeking) time = video.currentTime;
    }}
    onprogress={() => {
      const ranges = video?.buffered;
      if (ranges) for (let n = 0; n < ranges.length; n++) if (ranges.start(n) <= time + 1 && ranges.end(n) >= time) buffered = ranges.end(n);
    }}
    onplay={() => {
      paused = false;
      tell('playing');
    }}
    onpause={() => {
      paused = true;
      if (!video?.ended) tell('paused');
    }}
    onwaiting={() => (waiting = true)}
    onplaying={() => (waiting = false)}
    oncanplay={() => (waiting = false)}
    onended={finish}
    {onerror}
  ></video>

  {#if lines.length}<div class={{ lines: true, raised: shown }} style:--size={textSize} style:--ratio={ratio} aria-live="off">{#each lines as line}<span>{line}</span>{/each}</div>{/if}

  {#if waiting && !failure && !finished}<div class="spinner" role="status" transition:fade={{ delay: 300, duration: 200 }}><span class="away">Loading</span></div>{/if}
  {#key nudge?.key}{#if nudge}<div class="nudge {nudge.side}" aria-hidden="true"><Icon name={nudge.side === 'back' ? 'rotate-ccw' : 'rotate-cw'} size={34} /><b>10</b></div>{/if}{/key}

  {#if finished}
    <div class="done" transition:fade={{ duration: 400 }}>
      <Scene url={item?.art} quiet />
      <div class="done-top">
        <p class="caps">You finished</p>
        <h2>{item?.title}</h2>
        <div class="choices"><Button icon="arrow-left" label="Done" tone="main" onclick={() => back('/')} /><Button icon="rotate-ccw" label="Watch again" onclick={again} /></div>
      </div>
      {#if alike.length}
        <h3>What to watch next</h3>
        <div class="alike">{#each alike as entry (entry.ratingKey)}<Card item={entry} eager />{/each}</div>
      {/if}
    </div>
  {/if}

  {#if help}
    <aside class="help" transition:fade={{ duration: 160 }}>
      <h2>Keyboard shortcuts</h2>
      <dl>{#each SHORTCUTS as [key, does] (key)}<dt><kbd>{key}</kbd></dt><dd>{does}</dd>{/each}</dl>
      <Button label="Close" size="s" onclick={() => (help = false)} />
    </aside>
  {/if}

  {#if !failure && !finished && started}
    <div class={{ centre: true, waiting }} inert={!shown}>
      <Button icon="rotate-ccw" label="Back 10 seconds" text={false} tone="bare" size="l" onclick={() => jump(-10)} />
      <Button icon={paused ? 'play' : 'pause'} label={paused ? 'Play' : 'Pause'} text={false} tone="bare" size="l" fill onclick={toggle} />
      <Button icon="rotate-cw" label="Forward 10 seconds" text={false} tone="bare" size="l" onclick={() => jump(10)} />
    </div>
  {/if}

  {#if failure}
    <div class="failure" role="alert">
      <Icon name="triangle-alert" size={36} />
      <h2>{halted ? 'Playback was stopped' : 'This did not play'}</h2>
      <p>{failure}</p>
      <div><Button icon="refresh-cw" label="Try again" tone="main" onclick={() => (item ? open(time, !halted) : start())} /><Button icon="arrow-left" label="Go back" onclick={() => back('/')} /></div>
    </div>
  {/if}

  <div class="top" inert={!shown}>
    <Button icon="arrow-left" label="Back" text={false} tone="bare" size="l" onclick={() => back('/')} />
    <div class="titles">
      <b class="clip">{item?.grandparentTitle ?? item?.title ?? '\u00a0'}</b>
      <span class="clip numbers">{item?.type === 'episode' ? `${episodeCode(item)} · ${item.title}` : (item?.year ?? '\u00a0')}</span>
    </div>
  </div>

  {#if info && item}
    <aside class="numbers" transition:fade={{ duration: 160 }}>
      <h2>Playback details</h2>
      <dl>
        <dt>Method</dt><dd>{mode === 'direct' ? 'Original file, no conversion' : quality ? `Converted to ${quality.label}` : ['h264', 'hevc', 'av1', 'vp9'].includes(media?.videoCodec ?? '') ? 'Repacked for this browser' : 'Converted for this browser'}</dd>
        <dt>Picture</dt><dd>{video?.videoWidth} × {video?.videoHeight}</dd>
        <dt>File</dt><dd>{[media?.videoCodec?.toUpperCase(), resolution(media), bitrate(media?.bitrate)].filter(Boolean).join(', ')}</dd>
        <dt>Sound</dt><dd>{[audio?.codec?.toUpperCase(), channels(audio?.channels)].filter(Boolean).join(', ')}</dd>
        <dt>Loaded ahead</dt><dd>{Math.max(0, Math.round(buffered - time))} s</dd>
        <dt>Lost frames</dt><dd>{time >= 0 ? (video?.getVideoPlaybackQuality?.().droppedVideoFrames ?? 0) : 0}</dd>
      </dl>
    </aside>
  {/if}

  {#if marker && !ending && !finished}
    <div class="skip" transition:fly={{ y: 10, duration: 220 }}><Button icon="skip-forward" size="l" label={{ intro: 'Skip intro', credits: 'Skip credits', commercial: 'Skip ads' }[marker.type]} onclick={() => seek(marker!.endTimeOffset / 1000)} /></div>
  {/if}

  {#if ending && next}
    <div class="next" transition:fly={{ y: 20, duration: 320 }}>
      <button class="shot" aria-label={`Play ${next.title}`} onclick={() => change(next!)}><Picture url={stillOf(next)} width={320} height={180} /></button>
      <div>
        <span class="caps">Up next</span>
        <b class="clip">{next.title}</b>
        <span class="numbers code">{episodeCode(next)}</span>
        <div class="choices"><Button icon="play" label="Play now" tone="main" fill onclick={() => change(next!)} /><Button label="Keep watching" onclick={() => (stayed = true)} /></div>
      </div>
    </div>
  {/if}

  <div class="controls" inert={!shown}>
    <div
      class={{ track: true, dragging }}
      role="slider"
      tabindex="0"
      aria-label="Position"
      aria-valuemin="0"
      aria-valuemax={Math.round(duration)}
      aria-valuenow={Math.round(time)}
      aria-valuetext={`${clock(time * 1000)} of ${clock(duration * 1000)}`}
      onpointermove={(event) => {
        aimAt(event);
        if (dragging && aim) time = aim.time;
      }}
      onpointerleave={() => !dragging && (aim = null)}
      onpointerdown={(event) => {
        event.currentTarget.setPointerCapture(event.pointerId);
        dragging = true;
        aimAt(event);
        if (aim) time = aim.time;
      }}
      onpointerup={(event) => {
        aimAt(event);
        dragging = false;
        if (aim) seek(aim.time);
        if (event.pointerType !== 'mouse') aim = null;
      }}
      onpointercancel={() => (dragging = false)}
    >
      <div class="rail">
        <i class="loaded" style:width="{portion(buffered)}%"></i>
        <i class="played" style:width="{portion(time)}%"></i>
        {#each item?.Marker ?? [] as mark (mark.id)}<i class="mark" style:left="{portion(mark.startTimeOffset / 1000)}%" style:width="{portion((mark.endTimeOffset - mark.startTimeOffset) / 1000)}%"></i>{/each}
        {#each chapters as chapter (chapter.startTimeOffset)}<i class="cut" style:left="{portion(chapter.startTimeOffset / 1000)}%"></i>{/each}
      </div>
      <i class="knob" style:left="{portion(time)}%"></i>
      {#if aim}
        <div class="aim" style:--x="{aim.x}px" style:--half={previewOf ? '7.5rem' : '2.25rem'}>
          {#if previewOf}<img src={previewOf(aim.time)} alt="" />{/if}
          <span class="numbers">{clock(aim.time * 1000)}</span>
          {#if chapterNow?.tag}<small class="clip">{chapterNow.tag}</small>{/if}
        </div>
      {/if}
    </div>
    <div class="keys">
      <Button icon={paused ? 'play' : 'pause'} label={paused ? 'Play' : 'Pause'} text={false} tone="bare" size="l" fill onclick={toggle} />
      <Button icon="rotate-ccw" label="Back 10 seconds" text={false} tone="bare" onclick={() => jump(-10)} />
      <Button icon="rotate-cw" label="Forward 10 seconds" text={false} tone="bare" onclick={() => jump(10)} />
      {#if previous}<Button icon="skip-back" label={`Previous: ${previous.title}`} text={false} tone="bare" fill onclick={() => change(previous!)} />{/if}
      {#if next}<Button icon="skip-forward" label={`Next: ${next.title}`} text={false} tone="bare" fill onclick={() => change(next!)} />{/if}
      <div class="volume">
        <Button icon={muted || !volume ? 'volume-x' : volume < 0.5 ? 'volume-1' : 'volume-2'} label={muted ? 'Unmute' : 'Mute'} text={false} tone="bare" onclick={() => { muted = !muted; if (video) video.muted = muted; }} />
        <input type="range" min="0" max="1" step="0.02" aria-label="Volume" value={muted ? 0 : volume} style:--portion="{(muted ? 0 : volume) * 100}%" oninput={(event) => setVolume(event.currentTarget.valueAsNumber)} />
      </div>
      <span class="clock numbers">{clock(time * 1000)} / {clock(duration * 1000)}<span class="end">Ends {endsAt(((duration - time) * 1000) / speed)}</span></span>
      <span class="space"></span>
      {#if chapterEntries.length > 1}<Menu entries={() => chapterEntries}>{#snippet trigger({ open })}<Button icon="list" label="Chapters" text={false} tone="bare" onclick={open} />{/snippet}</Menu>{/if}
      <Menu entries={() => languages}>{#snippet trigger({ open })}<Button icon="captions" label="Audio and subtitles" text={false} tone="bare" on={!!subtitle} onclick={open} />{/snippet}</Menu>
      <Menu entries={() => settings}>{#snippet trigger({ open })}<Button icon="settings" label="Quality and speed" text={false} tone="bare" on={!!quality || speed !== 1} onclick={open} />{/snippet}</Menu>
      {#if document.pictureInPictureEnabled}<Button icon="picture-in-picture-2" label="Small window" text={false} tone="bare" onclick={() => (document.pictureInPictureElement ? document.exitPictureInPicture() : video?.requestPictureInPicture())} />{/if}
      <Button icon={full ? 'minimize' : 'maximize'} label={full ? 'Leave full screen' : 'Full screen'} text={false} tone="bare" onclick={toggleFull} />
    </div>
  </div>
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
  }

  .top,
  .controls {
    position: absolute;
    inset: 0 0 auto;
    transition:
      opacity 260ms,
      translate 360ms var(--ease);
  }

  .top {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    padding: calc(0.875rem + env(safe-area-inset-top)) 1.25rem 4rem;
    background: linear-gradient(oklch(0.08 0.005 230 / 0.75), transparent);
    pointer-events: none;
  }

  .top > :global(*) {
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
    color: var(--soft);
    font-size: var(--text-s);
  }

  .controls {
    inset: auto 0 0;
    padding: 5rem clamp(1rem, 2.5vw, 2.25rem) calc(1rem + env(safe-area-inset-bottom));
    background: linear-gradient(transparent, oklch(0.08 0.005 230 / 0.82));
    pointer-events: none;
  }

  .controls > * {
    pointer-events: auto;
  }

  .resting .top {
    opacity: 0;
    translate: 0 -10px;
  }

  .resting .controls {
    opacity: 0;
    translate: 0 10px;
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
    background: oklch(1 0 0 / 0.24);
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
    background: oklch(1 0 0 / 0.26);
  }

  .played {
    background: var(--accent);
  }

  .rail .mark {
    background: oklch(1 0 0 / 0.28);
  }

  .rail .cut {
    width: 2px;
    background: oklch(0.1 0.005 230 / 0.85);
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
    left: clamp(var(--half), var(--x), calc(100% - var(--half)));
    bottom: 1.75rem;
    translate: -50% 0;
    display: grid;
    justify-items: center;
    gap: 0.25rem;
    padding: 0.375rem 0.5rem;
    max-width: 16rem;
    border-radius: var(--round-m);
    background: var(--float);
    font-weight: 600;
    font-size: var(--text-s);
    pointer-events: none;
  }

  .aim img {
    width: 14rem;
    aspect-ratio: 16 / 9;
    object-fit: cover;
    border-radius: var(--round-s);
  }

  .aim small {
    max-width: 14rem;
    font-weight: 440;
    color: var(--soft);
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

  .keys :global(.button.on) {
    color: var(--accent);
    background: none;
  }

  .space {
    flex: 1;
  }

  .clock {
    margin-left: 0.5rem;
    font-size: var(--text-s);
    font-weight: 520;
    white-space: nowrap;
  }

  .end {
    margin-left: 1rem;
    color: var(--faint);
    font-weight: 440;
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

  .lines {
    position: absolute;
    inset: auto 5% 5.5%;
    display: grid;
    justify-items: center;
    text-align: center;
    pointer-events: none;
    font-size: calc(clamp(1.125rem, 0.7rem + 1.7vw, 2.75rem) * var(--size));
    font-weight: 560;
    line-height: 1.32;
    color: white;
    text-shadow:
      0 0 3px black,
      0 0 6px oklch(0 0 0 / 0.8),
      0 2px 10px oklch(0 0 0 / 0.7);
    transition: translate 300ms var(--ease);
  }

  .raised {
    translate: 0 -5.5rem;
  }

  @media (orientation: portrait) {
    .lines {
      inset: calc(50% + 50vw / var(--ratio) + 0.75rem) 5% auto;
      translate: none;
    }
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

  .nudge {
    position: absolute;
    top: 50%;
    left: 22%;
    translate: -50% -50%;
    display: grid;
    justify-items: center;
    filter: drop-shadow(0 1px 8px oklch(0 0 0 / 0.7));
    animation: flash 620ms ease-out forwards;
    pointer-events: none;
  }

  .forward {
    left: 78%;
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
    color: var(--soft);
  }

  .failure div {
    display: flex;
    gap: 0.625rem;
    margin-top: 0.75rem;
  }

  .done {
    position: absolute;
    inset: 0;
    z-index: 2;
    isolation: isolate;
    overflow-y: auto;
    display: grid;
    align-content: end;
    gap: 1.25rem;
    padding: 3rem clamp(1.25rem, 5vw, 5rem) clamp(1.5rem, 5vh, 3.5rem);
    background: oklch(0.14 0.008 230);
  }

  .done h2 {
    margin: 0.375rem 0 1.25rem;
    font-size: clamp(2rem, 1.4rem + 2.4vw, 3.5rem);
  }

  .done h3 {
    margin-top: 1.5rem;
    font-size: var(--text-xl);
  }

  .alike {
    display: grid;
    grid-template-columns: repeat(6, minmax(0, 11.5rem));
    gap: 1.25rem;
  }

  .help {
    inset: 0;
    margin: auto;
    width: max-content;
    max-width: calc(100vw - 2rem);
    height: max-content;
    z-index: 3;
  }

  .help dl {
    margin-bottom: 1rem;
    gap: 0.5rem 1.5rem;
    align-items: center;
  }

  kbd {
    padding: 0.125rem 0.5rem;
    border-radius: var(--round-s);
    background: var(--wash-strong);
    font: 560 var(--text-s) var(--font);
    color: var(--text);
  }

  .centre {
    display: none;
  }

  @media (hover: none) {
    .centre {
      position: absolute;
      inset: 0;
      margin: auto;
      width: max-content;
      height: max-content;
      display: flex;
      align-items: center;
      gap: 1.75rem;
      transition: opacity 260ms;
    }

    .centre :global(.button) {
      width: 3.5rem;
      height: 3.5rem;
      color: white;
      background: oklch(0.14 0.008 230 / 0.5);
      backdrop-filter: blur(12px);
    }

    .centre :global(.button:nth-child(2)) {
      width: 4.75rem;
      height: 4.75rem;
    }

    .centre.waiting :global(.button:nth-child(2)) {
      visibility: hidden;
    }

    .resting .centre {
      opacity: 0;
    }

    .keys > :global(.button:nth-child(-n + 3)) {
      display: none;
    }
  }

  .skip {
    position: absolute;
    right: clamp(1rem, 2.5vw, 2.25rem);
    bottom: 8.5rem;
  }

  .skip :global(.button) {
    background: oklch(0.14 0.008 230 / 0.7);
    backdrop-filter: blur(16px);
  }

  .next {
    position: absolute;
    right: clamp(1rem, 2.5vw, 2.25rem);
    bottom: 8.5rem;
    display: grid;
    grid-template-columns: 13rem auto;
    gap: 1.125rem;
    padding: 0.875rem 1.25rem 0.875rem 0.875rem;
    max-width: calc(100vw - 2rem);
    border-radius: var(--round-l);
    background: var(--float);
    backdrop-filter: blur(28px) saturate(1.4);
    box-shadow: var(--shade-high);
  }

  .next > div {
    display: grid;
    align-content: center;
    min-width: 0;
    max-width: 19rem;
  }

  .shot {
    position: relative;
    aspect-ratio: 16 / 9;
    border-radius: var(--round-m);
  }

  .code {
    font-size: var(--text-s);
    color: var(--faint);
  }

  .choices {
    display: flex;
    gap: 0.5rem;
    margin-top: 0.75rem;
  }

  aside {
    position: absolute;
    top: 5rem;
    left: 1.5rem;
    padding: 1.125rem 1.375rem;
    border-radius: var(--round-l);
    background: var(--float);
    backdrop-filter: blur(24px);
  }

  aside h2 {
    font-size: var(--text-l);
    margin-bottom: 0.625rem;
  }

  dl {
    display: grid;
    grid-template-columns: auto auto;
    gap: 0.25rem 1.5rem;
    font-size: var(--text-s);
  }

  dt {
    color: var(--faint);
  }

  @keyframes turn {
    to {
      rotate: 360deg;
    }
  }

  @keyframes flash {
    30% {
      opacity: 1;
      scale: 1.1;
    }
    to {
      opacity: 0;
    }
  }

  @media (max-width: 700px) {
    .end,
    .volume,
    .keys :global(.button[aria-label='Small window']) {
      display: none;
    }

    .alike {
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 0.75rem;
    }

    .next {
      grid-template-columns: 1fr;
      left: 1rem;
    }

    .next .shot {
      display: none;
    }
  }
</style>
