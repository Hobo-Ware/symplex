<script lang="ts">
  import { get, send } from '../lib/api';
  import { ago, bitrate, clock, count, episodeCode } from '../lib/format';
  import { posterOf, setPageGlow } from '../lib/look.svelte';
  import { pageOf } from '../lib/actions.svelte';
  import { href } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import { report, toast } from '../lib/toast.svelte';
  import type { Item } from '../lib/types';
  import Button from '../parts/Button.svelte';
  import Icon from '../parts/Icon.svelte';
  import Picture from '../parts/Picture.svelte';

  type Work = { uuid: string; type: string; title: string; subtitle?: string; progress: number; cancellable: boolean };
  type Past = Item & { viewedAt: number; accountID: number; historyKey: string };
  type Load = { at: number; hostCpuUtilization: number; processCpuUtilization: number; hostMemoryUtilization: number; processMemoryUtilization: number };

  let playing = $state<Item[] | null>(null);
  let work = $state<Work[]>([]);
  let past = $state<Past[] | null>(null);
  let load = $state<Load[]>([]);
  let accounts = $state<Map<number, string>>(new Map());
  let failure = $state('');

  const heard = new Map<string, { offset?: number; at: number }>();

  function placeOf(item: Item) {
    const offset = item.viewOffset ?? 0;
    const since = item.Player?.state === 'playing' ? Date.now() - (heard.get(item.Session?.id ?? '')?.at ?? Date.now()) : 0;
    return Math.min(item.duration ?? offset, offset + Math.min(since, 11_000));
  }

  setPageGlow(undefined);

  async function refresh() {
    try {
      const [now, doing] = await Promise.all([get('/status/sessions'), get('/activities')]);
      playing = now.Metadata ?? [];
      for (const item of playing) {
        const known = heard.get(item.Session?.id ?? '');
        if (known?.offset !== item.viewOffset) heard.set(item.Session?.id ?? '', { offset: item.viewOffset, at: Date.now() });
      }
      work = (doing.Activity as Work[] | undefined) ?? [];
      failure = '';
    } catch (error) {
      failure = (error as Error).message;
    }
    load = ((await get('/statistics/resources', { timespan: 6 }).catch(() => null))?.StatisticsResources as Load[] | undefined) ?? load;
  }

  async function refreshPast() {
    const [seen, people] = await Promise.all([get('/status/sessions/history/all', { sort: 'viewedAt:desc', 'X-Plex-Container-Start': 0, 'X-Plex-Container-Size': 30 }).catch(() => null), get('/accounts').catch(() => null)]);
    past = (seen?.Metadata as Past[] | undefined) ?? [];
    accounts = new Map(((people?.Account as { id: number; name: string }[] | undefined) ?? []).map((a) => [a.id, a.name]));
  }

  $effect(() => {
    void refresh();
    void refreshPast();
    const timer = setInterval(() => !document.hidden && refresh(), 2500);
    return () => clearInterval(timer);
  });

  async function stop(item: Item) {
    try {
      await send('POST', '/status/sessions/terminate', { sessionId: item.Session?.id, reason: 'Stopped by the owner of this server' });
      toast(`Stopped ${item.title}`);
      await refresh();
    } catch (error) {
      report(error);
    }
  }

  async function cancel(entry: Work) {
    await send('DELETE', `/activities/${entry.uuid}`).catch(report);
    await refresh();
  }

  function methodOf(item: Item) {
    const conversion = item.TranscodeSession;
    if (!conversion) return 'Original file';
    if (conversion.videoDecision === 'transcode') return `Converting the picture${conversion.transcodeHwEncoding ? ' with the graphics chip' : ''}`;
    return conversion.audioDecision === 'transcode' ? 'Converting the sound' : 'Repacking';
  }

  const channelOf = (item: Item) => (item.live ? item.Media?.[0]?.channelTitle : undefined);

  const latest = $derived(load.at(-1));
  const line = (key: keyof Load) => {
    const recent = load.slice(-60);
    return recent.map((entry, at) => `${at ? 'L' : 'M'}${((at / Math.max(1, recent.length - 1)) * 100).toFixed(2)} ${(30 - Math.min(100, entry[key]) * 0.28).toFixed(2)}`).join('');
  };
  const meters = [
    { label: 'Processor', total: 'hostCpuUtilization', own: 'processCpuUtilization', icon: 'cpu' },
    { label: 'Memory', total: 'hostMemoryUtilization', own: 'processMemoryUtilization', icon: 'hard-drive' },
  ] as const;
</script>

<svelte:head><title>Activity · {session.name}</title></svelte:head>

<div class="page">
  <h1>Activity</h1>
  {#if failure}<p class="soft">{failure}. Trying again.</p>{/if}

  <section>
    <h2>Playing now</h2>
    {#if playing?.length}
      <div class="now">
        {#each playing as item (item.Session?.id ?? item.ratingKey)}
          <article>
            <a class={{ cover: true, square: item.type === 'track' }} href={href(item.live ? '/live' : pageOf(item))} aria-label={item.title}><Picture url={item.live ? item.thumb : posterOf(item)} width={110} height={item.type === 'track' ? 110 : 165} icon={item.type === 'track' ? 'music' : 'film'} /></a>
            <div class="words">
              <b class="clip">{item.type === 'track' ? item.title : (item.grandparentTitle ?? item.title)}</b>
              <span class="clip soft numbers">{item.type === 'episode' ? `${episodeCode(item)} · ${item.title}` : item.type === 'track' ? [item.originalTitle ?? item.grandparentTitle, item.parentTitle].filter(Boolean).join(' · ') : (item.year ?? '')}</span>
              <span class="clip">{item.User?.title} on {item.Player?.device ?? item.Player?.platform ?? item.Player?.title}</span>
              <span class="clip faint">{item.live ? `Live on ${channelOf(item)}` : methodOf(item)}{item.Session?.bandwidth ? `, ${bitrate(item.Session.bandwidth)}` : ''}</span>
              {#if item.live}<span class="faint">{item.Player?.state === 'paused' ? 'Paused' : 'Watching now'}</span>
              {:else}
                <span class="bar"><i style:width="{(placeOf(item) / (item.duration || 1)) * 100}%"></i></span>
                <span class="faint numbers">{item.Player?.state === 'paused' ? 'Paused at' : ''} {clock(placeOf(item))} / {clock(item.duration ?? 0)}</span>
              {/if}
            </div>
            <Button icon="x" label="Stop playback" text={false} tone="bare" size="s" onclick={() => stop(item)} />
          </article>
        {/each}
      </div>
    {:else}
      <p class="soft quiet">{playing ? 'Nobody is watching right now.' : '\u00a0'}</p>
    {/if}
  </section>

  {#if work.length}
    <section>
      <h2>Working on</h2>
      {#each work as entry (entry.uuid)}
        <div class="task">
          <div><b>{entry.title}</b><span class="soft clip">{entry.subtitle ?? ''}</span></div>
          {#if entry.progress >= 0}<span class="bar"><i style:width="{entry.progress}%"></i></span><span class="numbers">{Math.round(entry.progress)}%</span>{/if}
          {#if entry.cancellable}<Button icon="x" label="Stop this" text={false} tone="bare" size="s" onclick={() => cancel(entry)} />{/if}
        </div>
      {/each}
    </section>
  {/if}

  {#if latest}
    <section>
      <h2>This computer</h2>
      <div class="meters">
        {#each meters as meter (meter.label)}
          <div>
            <p><Icon name={meter.icon} size={18} /><b>{meter.label}</b><span class="numbers">{Math.round(latest[meter.total])}%</span><small class="numbers">SymPlex {latest[meter.own].toFixed(1)}%</small></p>
            <svg viewBox="0 0 100 32" preserveAspectRatio="none" role="img" aria-label={`${meter.label} over the last minutes`}><path class="total" d={line(meter.total)} /><path class="own" d={line(meter.own)} /></svg>
          </div>
        {/each}
      </div>
    </section>
  {/if}

  <section>
    <h2>Watched lately</h2>
    {#if past?.length}
      <ul>
        {#each past as item (item.historyKey)}
          <li>
            <a href={href(item.ratingKey ? pageOf(item) : '/activity')}><b class="clip">{item.type === 'track' ? item.title : (item.grandparentTitle ?? item.title)}</b><span class="clip soft numbers">{item.type === 'episode' ? `${episodeCode(item)} · ${item.title}` : item.type === 'track' ? (item.grandparentTitle ?? '') : (item.originallyAvailableAt?.slice(0, 4) ?? item.year ?? '')}</span></a>
            <span class="who">{accounts.get(item.accountID) || session.me?.name}</span>
            <time class="faint" datetime={new Date(item.viewedAt * 1000).toISOString()} title={new Date(item.viewedAt * 1000).toLocaleString('en-GB')}>{ago(item.viewedAt)}</time>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="soft quiet">{past ? 'Films, episodes and songs you finish show up here.' : '\u00a0'}</p>
    {/if}
  </section>
  <span class="away">{count(playing?.length ?? 0, 'person', 'people')} watching</span>
</div>

<style>
  .page {
    max-width: 70rem;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 2.5rem;
    padding: 1.75rem var(--gutter);
  }

  h1 {
    font-size: var(--text-2xl);
  }

  h2 {
    margin-bottom: 1rem;
  }

  b {
    font-weight: 560;
  }

  .soft {
    color: var(--soft);
  }

  .faint {
    color: var(--faint);
    font-size: var(--text-s);
  }

  .quiet {
    min-height: 3rem;
  }

  .now {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(23rem, 100%), 1fr));
    gap: 1.25rem 2rem;
  }

  article {
    display: grid;
    grid-template-columns: min(6rem, 26%) minmax(0, 1fr) auto;
    gap: 1.125rem;
  }

  .cover {
    position: relative;
    aspect-ratio: 2 / 3;
    border-radius: var(--round-m);
    box-shadow: var(--shade);
  }

  .square {
    aspect-ratio: 1;
    align-self: center;
  }

  .words {
    display: grid;
    align-content: center;
    gap: 0.125rem;
    min-width: 0;
  }

  .bar {
    height: 3px;
    margin: 0.5rem 0 0.25rem;
    border-radius: 2px;
    overflow: hidden;
    background: var(--line-strong);
  }

  .bar i {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 2.5s linear;
  }

  .task {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 12rem 3rem 2rem;
    align-items: center;
    gap: 1rem;
    min-height: 3rem;
  }

  .task div {
    display: grid;
  }

  .meters {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(min(18rem, 100%), 1fr));
    gap: 1.5rem 3rem;
  }

  .meters p {
    display: flex;
    align-items: center;
    gap: 0.625rem;
  }

  .meters small {
    margin-left: auto;
    color: var(--accent);
  }

  .meters svg:not(p svg) {
    width: 100%;
    height: 4.5rem;
    margin-top: 0.5rem;
  }

  path {
    fill: none;
    stroke: var(--faint);
    stroke-width: 1.5;
    vector-effect: non-scaling-stroke;
  }

  .own {
    stroke: var(--accent);
  }

  li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 8rem 8rem;
    align-items: center;
    gap: 1rem;
    min-height: 3.5rem;
  }

  li + li {
    border-top: 1px solid var(--line);
  }

  li a {
    display: grid;
  }

  li a:hover b {
    color: var(--accent);
  }

  time {
    text-align: end;
  }

  @media (max-width: 640px) {
    li {
      grid-template-columns: minmax(0, 1fr) auto;
    }

    .who {
      display: none;
    }

    .task {
      grid-template-columns: minmax(0, 1fr) 5rem 3rem;
    }
  }
</style>
