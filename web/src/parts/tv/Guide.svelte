<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import { go } from '../../lib/router.svelte';
  import { report } from '../../lib/toast.svelte';
  import { byChannel, type Channel, dayOf, HOUR, idOf, isOn, loadGrid, nameOf, partOf, picked, planFor, type Programme, seconds, share, showingOf, timeOf } from '../../lib/tv.svelte';
  import Icon from '../Icon.svelte';
  import Button from '../Button.svelte';
  import ChannelLogo from './ChannelLogo.svelte';

  let { channels }: { channels: Channel[] } = $props();

  const HALF = HOUR / 2;
  const CHUNK = 4 * HOUR;
  const DAYS = 7;
  const SPARE_ROWS = 4;

  const start = Math.floor(seconds() / HALF) * HALF - HALF;
  const end = start + DAYS * 24 * HOUR;

  let box: HTMLElement | undefined = $state();
  let left = $state(0);
  let top = $state(0);
  let width = $state(1200);
  let height = $state(700);
  let now = $state(seconds());
  let root = $state(16);
  let active = $state('');
  const chunks = new SvelteMap<number, Programme[]>();
  const asked = new Set<number>();

  const small = $derived(width < 640);
  const perHour = $derived((small ? 13 : 20) * root);
  const row = $derived((small ? 4 : 4.5) * root);
  const side = $derived((small ? 4.75 : 12.5) * root);
  const xOf = (at: number) => ((at - start) / HOUR) * perHour;
  const timeAt = (x: number) => start + (x / perHour) * HOUR;

  const from = $derived(timeAt(left));
  const to = $derived(timeAt(left + width - side));
  const firstRow = $derived(Math.max(0, Math.floor(top / row) - SPARE_ROWS));
  const lastRow = $derived(Math.min(channels.length, Math.ceil((top + height) / row) + SPARE_ROWS));
  const rows = $derived(channels.slice(firstRow, lastRow).map((channel, n) => ({ channel, at: firstRow + n })));
  const chunkOf = (at: number) => Math.floor((at - start) / CHUNK);
  const wanted = $derived(`${Math.max(0, chunkOf(from))} ${Math.min(chunkOf(end - 1), chunkOf(to + HALF))}`);
  const grid = $derived.by(() => {
    const all = new Map<string, Programme>();
    for (const list of chunks.values()) for (const p of list) all.set(idOf(p), p);
    return byChannel([...all.values()]);
  });
  const halves = $derived.by(() => {
    const first = Math.floor(from / HALF) * HALF - HALF;
    return Array.from({ length: Math.ceil((to - first) / HALF) + 2 }, (_, n) => first + n * HALF).filter((at) => at >= start && at < end);
  });
  const days = Array.from({ length: DAYS }, (_, n) => {
    const day = new Date(start * 1000);
    day.setDate(day.getDate() + n);
    day.setHours(n ? 6 : 0, 0, 0, 0);
    return { label: dayOf(day.getTime() / 1000), at: n ? day.getTime() / 1000 : now };
  });
  const middle = $derived(from + HOUR / 4);
  const dayShown = $derived(dayOf(middle));

  function shownOf(channel: string) {
    return (grid.get(channel) ?? []).filter((p) => showingOf(p).endsAt > from - HALF && showingOf(p).beginsAt < to + HALF);
  }

  async function load(n: number) {
    if (asked.has(n)) return;
    asked.add(n);
    try {
      chunks.set(n, await loadGrid(start + n * CHUNK, start + (n + 1) * CHUNK));
    } catch (error) {
      asked.delete(n);
      report(error);
    }
  }

  $effect(() => {
    const [first, last] = wanted.split(' ').map(Number) as [number, number];
    const timer = setTimeout(() => {
      for (let n = first; n <= last; n++) void load(n);
    }, asked.size ? 120 : 0);
    return () => clearTimeout(timer);
  });

  const isLoaded = (at: number) => chunks.has(chunkOf(at));

  function jump(at: number, smooth = true) {
    box?.scrollTo({ left: xOf(Math.floor(at / HALF) * HALF), behavior: smooth && !matchMedia('(prefers-reduced-motion: reduce)').matches ? 'smooth' : 'instant' });
  }

  const overlap = (p: Programme, a: number, b: number) => Math.min(showingOf(p).endsAt, b) - Math.max(showingOf(p).beginsAt, a);

  async function focus(p: Programme | undefined, at: number) {
    if (!p || !box) return;
    active = idOf(p);
    const x = xOf(showingOf(p).beginsAt);
    const y = at * row;
    const head = 2.5 * root;
    if (x < box.scrollLeft || x > box.scrollLeft + width - side - 80) box.scrollLeft = Math.max(0, x - 24);
    if (y < box.scrollTop) box.scrollTop = y;
    else if (y + row + head > box.scrollTop + height) box.scrollTop = y + row + head - height;
    await tick();
    requestAnimationFrame(() => box?.querySelector<HTMLElement>(`[data-id="${CSS.escape(active)}"]`)?.focus({ preventScroll: true }));
  }

  function keys(event: KeyboardEvent, p: Programme, at: number) {
    const list = grid.get(channels[at]!.id) ?? [];
    const n = list.indexOf(p);
    const near = (to: number) => {
      const others = grid.get(channels[to]?.id ?? '') ?? [];
      const [a, b] = [Math.max(from, showingOf(p).beginsAt), showingOf(p).endsAt];
      return others.toSorted((x, y) => overlap(y, a, b) - overlap(x, a, b))[0];
    };
    const moves: Record<string, () => void> = {
      ArrowRight: () => focus(list[n + 1], at),
      ArrowLeft: () => focus(list[n - 1], at),
      ArrowDown: () => focus(near(at + 1), at + 1),
      ArrowUp: () => focus(near(at - 1), at - 1),
    };
    const move = moves[event.key];
    if (!move) return;
    event.preventDefault();
    move();
  }

  onMount(() => {
    root = parseFloat(getComputedStyle(document.documentElement).fontSize);
    const size = new ResizeObserver(() => {
      if (!box) return;
      width = box.clientWidth;
      height = box.clientHeight;
    });
    size.observe(box!);
    const clock = setInterval(() => (now = seconds()), 15_000);
    return () => {
      size.disconnect();
      clearInterval(clock);
    };
  });
</script>

<div class="bar">
  <div class="days" role="group" aria-label="Day">
    {#each days as day (day.label)}<button class={{ on: dayShown === day.label }} aria-pressed={dayShown === day.label} onclick={() => jump(day.at)}>{day.label}</button>{/each}
  </div>
  {#if from > now || to < now}<Button icon="clock" label="Now" size="s" onclick={() => jump(now)} />{/if}
</div>

<div
  class={{ box: true, small }}
  bind:this={box}
  role="region"
  aria-label="TV guide"
  style:--row="{row}px"
  style:--side="{side}px"
  onscroll={(event) => {
    left = event.currentTarget.scrollLeft;
    top = event.currentTarget.scrollTop;
  }}
>
  <div class="canvas" style:width="{side + xOf(end)}px" style:height="calc({channels.length} * var(--row) + 2.5rem)">
    <div class="times numbers">
      <span class="corner">{dayShown}</span>
      {#each halves as at (at)}<span class="time" style:left="{side + xOf(at)}px">{timeOf(at)}</span>{/each}
      <span class="pill" style:left="{side + xOf(now)}px" aria-hidden="true"></span>
    </div>
    {#each rows as { channel, at } (channel.id)}
      <div class="row" style:top="calc(2.5rem + {at} * var(--row))">
        <button class="channel" title={`Watch ${channel.title}`} aria-label={`Watch ${channel.vcn} ${channel.title}`} onclick={() => go(`/watch/live/${encodeURIComponent(channel.id)}`)}>
          <ChannelLogo url={channel.thumb} name={channel.title} />
          {#if !small}<span class="who"><b>{channel.title}</b><span class="numbers">{channel.vcn}</span></span>{/if}
          <span class="go"><Icon name="play" size={18} fill /></span>
        </button>
        {#each shownOf(channel.id) as p (idOf(p))}
          {const s = $derived(showingOf(p))}
          {const x = $derived(Math.max(0, xOf(s.beginsAt)))}
          {const wide = $derived(xOf(s.endsAt) - x)}
          <button
            class={{ cell: true, on: isOn(p, now), past: s.endsAt <= now }}
            data-id={idOf(p)}
            style:left="{side + x}px"
            style:width="{wide - 4}px"
            tabindex={active ? (active === idOf(p) ? 0 : -1) : isOn(p, now) && at === 0 ? 0 : -1}
            title={wide < 90 ? `${nameOf(p)}, ${timeOf(s.beginsAt)}` : undefined}
            aria-label={`${nameOf(p)}, ${partOf(p)}, ${timeOf(s.beginsAt)} to ${timeOf(s.endsAt)}, ${channel.title}`}
            onfocus={() => (active = idOf(p))}
            onkeydown={(event) => keys(event, p, at)}
            onclick={() => (picked.programme = p)}
          >
            {#if isOn(p, now)}<i class="done" style:width="{((now - Math.max(s.beginsAt, start)) / (s.endsAt - Math.max(s.beginsAt, start))) * 100}%"></i>{/if}
            {#if wide > 44}
              <span class="words">
                <b>{#if planFor(p)}<i class="dot" title="Recording"></i>{/if}{nameOf(p)}</b>
                {#if wide > 100}<span class="numbers">{partOf(p) || timeOf(s.beginsAt)}</span>{/if}
              </span>
            {/if}
          </button>
        {:else}
          {#if isLoaded(middle)}<span class="none" style:left="{side + left}px">Nothing in the guide for this time</span>
          {:else}<span class="bone" style:left="{side + left}px"></span>{/if}
        {/each}
      </div>
    {/each}
  </div>
</div>

<style>
  .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    height: 3rem;
    padding: 0 var(--gutter);
  }

  .days {
    display: flex;
    gap: 0.25rem;
    margin-left: -0.75rem;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .days button {
    flex: none;
    height: 2.25rem;
    padding: 0 0.75rem;
    border-radius: 99rem;
    font-size: var(--text-s);
    font-weight: 540;
    color: var(--soft);
  }

  .days button:hover {
    background: var(--wash);
    color: var(--text);
  }

  .days .on {
    color: var(--accent);
  }

  .small {
    --around: 9.75rem;
  }

  .box {
    position: relative;
    height: calc(100dvh - var(--around, 10rem) - var(--tab-bar) - var(--player-bar));
    min-height: 20rem;
    overflow: auto;
    overscroll-behavior: contain;
    scrollbar-width: thin;
    margin-left: calc(var(--gutter) - 0.5rem);
  }

  .canvas {
    position: relative;
  }

  .times {
    position: sticky;
    top: 0;
    z-index: 4;
    height: 2.5rem;
    background: var(--bg);
    font-size: var(--text-s);
    font-weight: 540;
    color: var(--soft);
  }

  .time {
    position: absolute;
    top: 0.625rem;
    padding-left: 0.625rem;
    white-space: nowrap;
  }

  .corner {
    position: sticky;
    left: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    width: var(--side);
    height: 100%;
    padding-left: 0.5rem;
    background: var(--bg);
    color: var(--text);
    overflow: hidden;
    white-space: nowrap;
  }

  .row {
    position: absolute;
    left: 0;
    right: 0;
    height: var(--row);
  }

  .channel {
    position: sticky;
    left: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    gap: 0.75rem;
    width: var(--side);
    height: 100%;
    padding: 0 0.75rem 0 0.5rem;
    text-align: left;
    background: var(--bg);
  }

  .who {
    display: grid;
    min-width: 0;
    line-height: 1.25;
  }

  .who b {
    font-weight: 560;
    font-size: var(--text-s);
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .who span {
    font-size: var(--text-xs);
    color: var(--faint);
  }

  .go {
    position: absolute;
    left: 0.5rem;
    display: grid;
    place-items: center;
    width: 4rem;
    height: 2.5rem;
    border-radius: var(--round-s);
    color: white;
    background: oklch(0.15 0.01 230 / 0.72);
    opacity: 0;
    transition: opacity var(--quick);
  }

  .channel:hover .go,
  .channel:focus-visible .go {
    opacity: 1;
  }

  .cell {
    position: absolute;
    top: 2px;
    bottom: 2px;
    display: block;
    text-align: left;
    border-radius: var(--round-s);
    background: var(--wash);
    overflow: clip;
    transition: background var(--quick);
  }

  .cell:hover,
  .on {
    background: var(--wash-strong);
  }

  .on:hover {
    background: color-mix(in oklch, var(--text) 20%, transparent);
  }

  .past {
    opacity: 0.55;
  }

  .cell:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }

  .done {
    position: absolute;
    inset: auto auto 0 0;
    height: 3px;
    background: var(--accent);
  }

  .words {
    position: sticky;
    left: var(--side);
    display: inline-grid;
    align-content: center;
    max-width: min(100%, 26rem);
    height: 100%;
    padding: 0 0.75rem;
    line-height: 1.35;
  }

  .words b,
  .words span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .words b {
    font-weight: 560;
    font-size: var(--text-m);
  }

  .words span {
    font-size: var(--text-s);
    color: var(--soft);
  }

  .small .words b {
    font-size: var(--text-s);
  }

  .small .words span {
    font-size: var(--text-xs);
  }

  .dot {
    display: inline-block;
    width: 0.5625rem;
    height: 0.5625rem;
    margin-right: 0.4375rem;
    border-radius: 50%;
    background: var(--danger);
  }

  .none,
  .bone {
    position: absolute;
    top: 2px;
    bottom: 2px;
    display: flex;
    align-items: center;
    padding: 0 0.75rem;
    font-size: var(--text-s);
    color: var(--faint);
    white-space: nowrap;
  }

  .bone {
    width: 22rem;
    border-radius: var(--round-s);
    background: var(--wash);
  }

  .pill {
    position: absolute;
    bottom: -3px;
    width: 0.625rem;
    height: 0.625rem;
    margin-left: -0.3125rem;
    border-radius: 50%;
    background: var(--accent);
  }
</style>
