<script lang="ts">
  import { untrack } from 'svelte';
  import { applyChange, changes, isWatched, menuFor, pageOf, play, progressOf, toggleWatched } from '../lib/actions.svelte';
  import { get, item as loadItem, send } from '../lib/api';
  import { clock, count, episodeCode, initials, longDate, resolution, runtime, timeLeft } from '../lib/format';
  import { newsCount, touchesItem } from '../lib/live.svelte';
  import { imageOf, posterOf, setPageGlow } from '../lib/look.svelte';
  import { back, go, href, route, setQuery } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import { report } from '../lib/toast.svelte';
  import type { Hub, Item, Stream, Tag } from '../lib/types';
  import { playMusic } from '../player/music.svelte';
  import Button from '../parts/Button.svelte';
  import Card from '../parts/Card.svelte';
  import Episode from '../parts/Episode.svelte';
  import Facts from '../parts/Facts.svelte';
  import Icon from '../parts/Icon.svelte';
  import Logo from '../parts/Logo.svelte';
  import Menu, { type Entry } from '../parts/Menu.svelte';
  import Notice from '../parts/Notice.svelte';
  import Picture from '../parts/Picture.svelte';
  import Row from '../parts/Row.svelte';
  import Scene from '../parts/Scene.svelte';
  import Stars from '../parts/Stars.svelte';
  import Tracks from '../parts/Tracks.svelte';

  let { id }: { id: string } = $props();

  let item = $state<Item | null>(null);
  let failure = $state('');
  let gone = $state(false);
  let seasons = $state<Item[] | null>(null);
  let episodes = $state<Item[] | null>(null);
  let albums = $state<Item[] | null>(null);
  let tracks = $state<Item[] | null>(null);
  let related = $state<Hub[]>([]);
  let extras = $state<Item[]>([]);
  let version = $state(0);
  let wholeSummary = $state(false);

  const isMusic = $derived(item?.type === 'artist' || item?.type === 'album');
  const next = $derived(item?.OnDeck?.Metadata);
  const media = $derived(item?.Media?.[version] ?? item?.Media?.[0]);
  const part = $derived(media?.Part[0]);
  const audio = $derived(part?.Stream?.filter((s) => s.streamType === 2) ?? []);
  const subtitles = $derived(part?.Stream?.filter((s) => s.streamType === 3) ?? []);
  const seasonKey = $derived(route.query.get('season') ?? (next?.parentRatingKey as string | undefined) ?? (seasons?.find((s) => s.index !== 0) ?? seasons?.[0])?.ratingKey);

  const people = $derived.by(() => {
    if (!item) return [];
    const crew = [...(item.Director ?? []).map((t) => ({ ...t, role: 'Director' })), ...(item.Writer ?? []).map((t) => ({ ...t, role: 'Writer' }))];
    const seen = new Set<string>();
    return [...(item.Role ?? []), ...crew].filter((t) => !seen.has(t.tag) && seen.add(t.tag)).slice(0, 40);
  });

  async function load() {
    failure = '';
    try {
      const found = await loadItem(id, { includeExtras: 1, includeOnDeck: 1, includeChapters: 1, includeReviews: 1, checkFiles: 0 });
      if (found.type === 'season' && found.parentRatingKey) return go(`/item/${found.parentRatingKey}?season=${found.ratingKey}`, { replace: true });
      if (found.type === 'track' && found.parentRatingKey) return go(`/item/${found.parentRatingKey}`, { replace: true });
      if (found.type === 'photo') return go(pageOf(found), { replace: true });
      item = found;
      extras = found.Extras?.Metadata ?? [];
      get(`/library/metadata/${id}/related`, { count: 16 }).then((answer) => (related = answer.Hub ?? [])).catch(() => {});
      if (found.type === 'show') seasons = (await get(`/library/metadata/${id}/children`)).Metadata ?? [];
      if (found.type === 'artist') {
        const [own, all] = await Promise.all([get(`/library/metadata/${id}/children`), get(`/library/metadata/${id}/allLeaves`, { 'X-Plex-Container-Start': 0, 'X-Plex-Container-Size': 8 })]);
        albums = own.Metadata ?? [];
        tracks = (all.Metadata ?? []).slice(0, 8);
      }
      if (found.type === 'album') tracks = (await get(`/library/metadata/${id}/children`)).Metadata ?? [];
    } catch (error) {
      gone = (error as { status?: number }).status === 404;
      if (!item || gone) failure = (error as Error).message;
      else report(error);
    }
  }

  load();

  $effect(() => {
    const key = seasonKey;
    if (item?.type !== 'show' || !key) return;
    const stop = new AbortController();
    get(`/library/metadata/${key}/children`, {}, stop.signal)
      .then((answer) => (episodes = answer.Metadata ?? []))
      .catch((error) => !stop.signal.aborted && report(error));
    return () => stop.abort();
  });

  $effect(() => {
    if (!newsCount()) return;
    untrack(() => {
      const shown = [id, ...[seasons ?? [], episodes ?? [], albums ?? [], tracks ?? []].flat().map((child) => child.ratingKey)];
      if (shown.some(touchesItem)) void load();
    });
  });

  $effect(() => setPageGlow(item?.UltraBlurColors));

  $effect(() => {
    if (!changes.count || !item) return;
    const change = changes.last;
    for (const list of [[item], seasons ?? [], episodes ?? [], albums ?? [], ...related.map((hub) => hub.Metadata ?? [])]) applyChange(list, change);
    if (change?.ids.has(id) && change.patch.viewedLeafCount !== undefined) {
      const watched = change.patch.viewedLeafCount > 0;
      for (const season of seasons ?? []) season.viewedLeafCount = watched ? Number(season.leafCount) : 0;
      for (const episode of episodes ?? []) episode.viewCount = watched ? Math.max(1, episode.viewCount ?? 0) : undefined;
    }
  });

  const playLabel = $derived.by(() => {
    if (item?.viewOffset) return 'Resume';
    if (next) return `${next.viewOffset ? 'Resume' : 'Play'} ${episodeCode(next)}`;
    return 'Play';
  });

  async function choose(kind: 'audioStreamID' | 'subtitleStreamID', stream: Stream | null) {
    if (!part) return;
    try {
      await send('PUT', `/library/parts/${part.id}`, { [kind]: stream?.id ?? '0', allParts: 1 });
      for (const entry of part.Stream ?? []) if (entry.streamType === (kind === 'audioStreamID' ? 2 : 3)) entry.selected = entry.id === stream?.id;
    } catch (error) {
      report(error);
    }
  }

  const audioNow = $derived(audio.find((s) => s.selected) ?? audio[0]);
  const subtitleNow = $derived(subtitles.find((s) => s.selected));
  const audioEntries = $derived<Entry[]>(audio.map((s) => ({ label: s.displayTitle, note: s.title, on: s === audioNow, run: () => choose('audioStreamID', s) })));
  const subtitleEntries = $derived<Entry[]>([{ label: 'Off', on: !subtitleNow, run: () => choose('subtitleStreamID', null) }, ...subtitles.map((s) => ({ label: s.displayTitle, note: s.title, on: s === subtitleNow, run: () => choose('subtitleStreamID', s) }))]);
  const versionEntries = $derived<Entry[]>((item?.Media ?? []).map((m, at) => ({ label: [resolution(m), m.videoCodec?.toUpperCase()].filter(Boolean).join(' '), note: m.Part[0]?.file.split('/').pop(), on: at === version, run: () => (version = at) })));

  const plain = (text: string) => text.replace(/\s*(<a\b[^>]*>.*?<\/a>|https?:\/\/\S+)/gi, '').replace(/\s*(Read more on Last\.fm|User-contributed text is available)[\s\S]*$/i, '').trim();
  const section = $derived(item?.librarySectionID ?? '');
  const named = (kind: string, tag: Tag) => `/library/${section}?${kind}=${tag.id}&names=${encodeURIComponent(`${kind}=${tag.id}~${tag.tag}`)}`;
  const credits = $derived(
    item
      ? ([
          ['Director', 'director', item.Director],
          ['Writer', 'writer', item.Writer],
          ['Genre', 'genre', item.Genre],
          ['Style', 'style', item.Style],
          ['Mood', 'mood', item.Mood],
          ['Country', 'country', item.Country],
          ['Collection', 'collection', item.Collection],
        ] as [string, string, Tag[] | undefined][]).filter(([, , tags]) => tags?.length)
      : [],
  );
</script>

{#snippet songs(rows: number)}<div class="songs">{#each { length: rows } as _}<div class="bone"></div>{/each}</div>{/snippet}

<svelte:head><title>{item ? `${item.grandparentTitle ? `${item.grandparentTitle}: ` : ''}${item.title}` : 'SymPlex'} · {session.name}</title></svelte:head>

{#if failure && gone}
  <Notice icon="film" title="This is not in your libraries" text="It was removed, or its library is not shared with you." action="Go to Home" href="/web/" />
{:else if failure}
  <Notice icon="circle-alert" title="This page did not load" text={failure} action="Try again" run={load} />
{:else}
  <div class={{ lead: true, music: isMusic, theatre: !isMusic }}>
    <span class="back"><Button icon="arrow-left" label="Back" text={false} tone="bare" onclick={() => back('/')} /></span>
    {#if item}
      <Scene url={item.art ?? item.grandparentArt} quiet />
      <div class="cover" style:aspect-ratio={isMusic ? '1' : item.type === 'episode' ? '16 / 9' : '2 / 3'}>
        <Picture url={item.type === 'episode' ? item.thumb : posterOf(item)} width={360} height={item.type === 'episode' ? 203 : isMusic ? 360 : 540} icon={isMusic ? 'disc-3' : 'film'} eager />
      </div>
      <div class="copy">
        {#if item.type === 'episode'}
          <a class="above" href={href(`/item/${item.grandparentRatingKey}?season=${item.parentRatingKey}`)}><Icon name="arrow-left" size={16} />{item.grandparentTitle}</a>
          <h1>{item.title}</h1>
          <p class="code numbers">{item.parentIndex === 0 ? 'Special' : `Season ${item.parentIndex}`}, episode {item.index}</p>
        {:else if isMusic}
          {#if item.type === 'album'}<a class="above" href={href(`/item/${item.parentRatingKey}`)}><Icon name="arrow-left" size={16} />{item.parentTitle}</a>{/if}
          <h1>{item.title}</h1>
          <p class="code numbers">
            {item.type === 'album' ? [item.year, item.studio && !item.studio.startsWith('[') ? item.studio : '', tracks ? count(tracks.length, 'track') : '', tracks ? runtime(tracks.reduce((sum, t) => sum + (t.duration ?? 0), 0)) : ''].filter(Boolean).join(' · ') : [albums ? count(albums.length, 'album') : '', item.Country?.[0]?.tag].filter(Boolean).join(' · ') || '\u00a0'}
          </p>
        {:else}
          <Logo url={imageOf(item, 'clearLogo')} title={item.title} />
          {#if item.tagline || item.editionTitle}<p class="tagline">{[item.editionTitle, item.tagline].filter(Boolean).join(' · ')}</p>{/if}
        {/if}
        {#if !isMusic}
          <div class="facts"><Facts {item} {media} /></div>
        {/if}

        <div class="buttons">
          <Button icon="play" label={playLabel} tone="main" size="l" fill onclick={() => play(next ?? item!)} />
          {#if isMusic}<Button icon="shuffle" label="Shuffle" size="l" onclick={() => playMusic(item!, true)} />{/if}
          {#if item.viewOffset}<Button icon="rotate-ccw" label="Play from the start" text={false} size="l" onclick={() => play(item!, { fromStart: true })} />{/if}
          {#if !isMusic}<Button icon={isWatched(item) ? 'circle-check' : 'circle'} label={isWatched(item) ? 'Watched. Mark as unwatched' : 'Mark as watched'} text={false} size="l" on={isWatched(item)} onclick={() => toggleWatched(item!)} />{/if}
          {#if extras[0]?.subtype === 'trailer'}<Button icon="clapperboard" label="Play trailer" text={false} size="l" onclick={() => play(extras[0]!)} />{/if}
          <Menu entries={() => menuFor(item!).slice(1)} align="start">
            {#snippet trigger({ open })}<Button icon="ellipsis" label="More" text={false} size="l" onclick={open} />{/snippet}
          </Menu>
          <Stars {item} />
        </div>
        {#if item.viewOffset && item.duration}
          <p class="so-far numbers"><span class="bar"><i style:width="{progressOf(item) * 100}%"></i></span>{timeLeft(item)}</p>
        {/if}

        {#if item.summary}
          <p class={{ summary: true, whole: wholeSummary }}>{plain(item.summary)}</p>
          {#if plain(item.summary).length > 330}<button class="toggle" onclick={() => (wholeSummary = !wholeSummary)}>{wholeSummary ? 'Show less' : 'Read more'}</button>{/if}
        {/if}

        {#if part && !isMusic}
          <div class="streams">
            {#if versionEntries.length > 1}
              <Menu entries={versionEntries} align="start">{#snippet trigger({ open })}<button onclick={open}><span class="caps">Version</span><span class="clip">{versionEntries[version] && 'label' in (versionEntries[version] as object) ? (versionEntries[version] as { label: string }).label : ''}</span><Icon name="chevron-down" size={16} /></button>{/snippet}</Menu>
            {/if}
            {#if audioNow}
              <Menu entries={audioEntries} align="start">{#snippet trigger({ open })}<button onclick={open}><span class="caps">Audio</span><span class="clip">{audioNow.displayTitle}</span><Icon name="chevron-down" size={16} /></button>{/snippet}</Menu>
            {/if}
            <Menu entries={subtitleEntries} align="start">{#snippet trigger({ open })}<button onclick={open}><span class="caps">Subtitles</span><span class="clip">{subtitleNow?.displayTitle ?? (subtitles.length ? 'Off' : 'None')}</span><Icon name="chevron-down" size={16} /></button>{/snippet}</Menu>
          </div>
        {/if}
      </div>
    {:else}
      <div class="cover bone" style:aspect-ratio="2 / 3"></div>
      <div class="copy"><div class="bone" style:height="8rem" style:width="22rem"></div><div class="bone" style:height="3rem" style:width="18rem" style:margin-top="1.5rem"></div><div class="bone" style:height="7rem" style:margin-top="1.5rem"></div></div>
    {/if}
  </div>

  <div class="rest">
    {#if item?.type === 'show' && (!seasons || seasons.length)}
      <section class="seasons">
        <div class="picker" role="group" aria-label="Season">
          {#each seasons ?? [] as season (season.ratingKey)}
            <button class={{ on: season.ratingKey === seasonKey }} aria-pressed={season.ratingKey === seasonKey} onclick={() => setQuery({ season: season.ratingKey })}>
              {season.title}{#if isWatched(season)}<Icon name="check" size={14} />{/if}
            </button>
          {:else}
            {#each { length: Math.min(Number(item.childCount) || 1, 8) } as _}<span class="bone"></span>{/each}
          {/each}
        </div>
        <ol>
          {#if episodes}
            {#each episodes as episode (episode.ratingKey)}<Episode item={episode} next={episode.ratingKey === next?.ratingKey} />{/each}
          {:else}
            {#each { length: Math.min(Number(item.leafCount) || 6, 10) } as _}<li class="bone row"></li>{/each}
          {/if}
        </ol>
      </section>
    {/if}

    {#if item?.type === 'album'}<section class="inset">{#if tracks}<Tracks {tracks} />{:else}{@render songs(Number(item.leafCount) || 8)}{/if}</section>{/if}
    {#if item?.type === 'artist'}
      {#if !tracks || tracks.length}<section class="inset"><h2>Songs</h2>{#if tracks}<Tracks {tracks} artist />{:else}{@render songs(8)}{/if}</section>{/if}
      {#if !albums || albums.length}<Row title="Albums" look="square">{#each albums ?? [] as album (album.ratingKey)}<Card item={album} look="square" />{:else}{#each { length: 6 } as _}<div class="bone album"></div>{/each}{/each}</Row>{/if}
    {/if}

    {#if people.length}
      <Row title="Cast and crew" look="face">
        {#each people as person (person.tag)}
          <a class="person" href={href(`/person/${person.id}?name=${encodeURIComponent(person.tag)}`)} title={person.tag}>
            <span class="face"><Picture url={person.thumb} width={120} height={120} words={initials(person.tag)} /></span>
            <span class="clip">{person.tag}</span>
            <small class="clip">{person.role || '\u00a0'}</small>
          </a>
        {/each}
      </Row>
    {/if}

    {#if item?.Chapter?.length && item.Chapter.length > 1}
      <Row title="Chapters" look="still">
        {#each item.Chapter as chapter (chapter.id ?? chapter.index)}
          <a class="chapter" href={href(`/watch/${id}?from=${chapter.startTimeOffset}`)}>
            <span class="shot"><Picture url={chapter.thumb ?? item.art} width={320} height={180} /></span>
            <span class="clip">{chapter.tag || `Chapter ${chapter.index}`}</span><small class="numbers">{clock(chapter.startTimeOffset)}</small>
          </a>
        {/each}
      </Row>
    {/if}

    {#if extras.length}
      <Row title="Extras" look="still">{#each extras as extra (extra.ratingKey)}<Card item={extra} look="still" note={[extra.subtype?.replace(/([A-Z])/g, ' $1').toLowerCase(), extra.duration ? clock(extra.duration) : ''].filter(Boolean).join(' · ')} />{/each}</Row>
    {/if}

    {#each related.filter((hub) => hub.Metadata?.length) as hub (hub.hubIdentifier + hub.title)}
      {const look = $derived(['album', 'artist', 'track'].includes(hub.type) ? 'square' : 'poster')}
      <Row title={hub.title} {look}>{#each hub.Metadata ?? [] as entry (entry.ratingKey)}<Card item={entry} {look} />{/each}</Row>
    {/each}

    {#if item?.Review?.length}
      <section class="inset reviews">
        <h2>Reviews</h2>
        <div>{#each item.Review.slice(0, 6) as review (review.id)}<blockquote><p>{review.text}</p><footer>{review.tag}{review.source ? `, ${review.source}` : ''}</footer></blockquote>{/each}</div>
      </section>
    {/if}

    {#if item && (credits.length || (item.originallyAvailableAt && !isMusic))}
      <section class="inset">
        <h2>Details</h2>
        <dl>
          {#each credits as [label, kind, tags]}
            <div><dt class="caps">{label}</dt><dd>{#each tags ?? [] as tag, at}{at ? ', ' : ''}<a href={href(named(kind, tag))}>{tag.tag}</a>{/each}</dd></div>
          {/each}
          {#if item.originallyAvailableAt && !isMusic}<div><dt class="caps">{item.type === 'movie' ? 'Released' : 'First aired'}</dt><dd>{longDate(item.originallyAvailableAt)}</dd></div>{/if}
          {#if item.originalTitle && !isMusic}<div><dt class="caps">Original title</dt><dd>{item.originalTitle}</dd></div>{/if}
          {#if item.studio && !item.studio.startsWith('[')}<div><dt class="caps">{item.type === 'show' ? 'Network' : isMusic ? 'Label' : 'Studio'}</dt><dd>{item.studio}</dd></div>{/if}
        </dl>
      </section>
    {/if}
  </div>
{/if}

<style>
  .back {
    display: none;
  }

  .songs {
    display: grid;
    gap: 2px;
  }

  .songs .bone {
    height: calc(3.25rem - 2px);
  }

  .bone.album {
    aspect-ratio: 1;
    margin-bottom: 3.375rem;
  }

  .bone.row {
    height: calc(clamp(8.5rem, 18vw, 14.5rem) * 9 / 16 + 1.25rem);
  }

  .picker .bone {
    width: 5.5rem;
    height: var(--control);
    flex: none;
  }

  .picker :focus-visible {
    outline-offset: -2px;
    border-radius: 99rem;
  }

  .lead {
    position: relative;
    min-height: min(38rem, 74vh);
    display: grid;
    grid-template-columns: clamp(11rem, 19vw, 17.5rem) minmax(0, 40rem);
    align-items: end;
    gap: clamp(1.5rem, 3vw, 3rem);
    padding: 5rem var(--gutter) 1rem;
    margin-bottom: 2.25rem;
  }

  .music {
    min-height: 0;
    align-items: center;
    padding-top: 3.5rem;
  }

  .cover {
    position: relative;
    border-radius: var(--round-l);
    box-shadow: var(--shade-high);
    align-self: end;
  }

  .music .cover {
    align-self: center;
  }

  .copy {
    min-width: 0;
    animation: lift 520ms var(--ease) backwards;
  }

  h1 {
    font-size: clamp(2rem, 1.4rem + 2.4vw, 3.25rem);
    letter-spacing: -0.03em;
    line-height: 1.04;
  }

  .above {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    margin-bottom: 0.75rem;
    font-weight: 540;
    color: var(--soft);
  }

  .above:hover {
    color: var(--text);
  }

  .code,
  .tagline {
    margin-top: 0.625rem;
    color: var(--soft);
  }

  .tagline {
    margin-top: 1rem;
  }

  .facts {
    margin-top: 1rem;
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.625rem;
    margin-top: 1.5rem;
  }

  .so-far {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    margin-top: 1rem;
    font-size: var(--text-s);
    color: var(--soft);
  }

  .bar {
    width: 12rem;
    height: 3px;
    border-radius: 2px;
    background: var(--line-strong);
    overflow: hidden;
  }

  .bar i {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .summary {
    margin-top: 1.375rem;
    line-height: 1.6;
    display: -webkit-box;
    -webkit-line-clamp: 5;
    line-clamp: 5;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .whole {
    display: block;
  }

  .toggle {
    min-height: 2.75rem;
    font-weight: 560;
    color: var(--accent);
  }

  .toggle:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .streams {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 1.5rem;
    margin-top: 1.125rem;
  }

  .streams button {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    height: 2.25rem;
    max-width: min(20rem, 100%);
    font-weight: 520;
    color: var(--soft);
  }

  .streams button:hover {
    color: var(--text);
  }

  .rest {
    display: grid;
    gap: 2.75rem;
    min-width: 0;
  }

  .inset,
  .seasons {
    padding: 0 var(--gutter);
    min-width: 0;
  }

  .inset h2 {
    margin-bottom: 1rem;
  }

  .picker {
    display: flex;
    gap: 0.25rem;
    margin: 0 -0.875rem 1rem;
    overflow-x: auto;
    scrollbar-width: none;
  }

  .picker button {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    height: var(--control);
    padding: 0 0.875rem;
    border-radius: 99rem;
    white-space: nowrap;
    font-weight: 540;
    color: var(--soft);
  }

  .picker button:hover {
    background: var(--wash);
    color: var(--text);
  }

  .picker .on {
    background: var(--wash-strong);
    color: var(--accent);
  }

  .seasons ol {
    display: grid;
    gap: 0.375rem;
  }

  .person,
  .chapter {
    min-width: 0;
    display: grid;
    align-content: start;
    font-weight: 540;
    font-size: var(--text-s);
  }

  .person {
    text-align: center;
  }

  .face,
  .shot {
    position: relative;
    aspect-ratio: 1;
    border-radius: 50%;
    margin-bottom: 0.625rem;
    box-shadow: var(--shade);
    transition: translate var(--calm) var(--ease);
  }

  .shot {
    aspect-ratio: 16 / 9;
    border-radius: var(--round-m);
  }

  .person:hover .face,
  .chapter:hover .shot {
    translate: 0 -4px;
  }

  small {
    font-size: var(--text-xs);
    font-weight: 420;
    color: var(--faint);
  }

  .reviews > div {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(20rem, 100%), 1fr));
    gap: 1.5rem 2.5rem;
  }

  blockquote footer {
    margin-top: 0.5rem;
    font-size: var(--text-s);
    color: var(--faint);
  }

  dl {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(15rem, 100%), 1fr));
    gap: 1.25rem 2rem;
  }

  dd {
    margin-top: 0.25rem;
  }

  dd a:hover {
    color: var(--accent);
  }

  @keyframes lift {
    from {
      opacity: 0;
      translate: 0 14px;
    }
  }

  @media (max-width: 860px) {
    .back {
      display: block;
      position: absolute;
      top: calc(0.5rem + env(safe-area-inset-top));
      left: 0.5rem;
    }

    .back :global(.button) {
      width: 2.75rem;
      height: 2.75rem;
      color: var(--text);
      background: var(--float);
      backdrop-filter: blur(16px);
    }

    .buttons :global(.main) {
      flex: 1 0 100%;
    }

    .buttons :global(.stars) {
      flex: 1 1 9.375rem;
      justify-content: flex-end;
    }

    .bone.row {
      height: 5.75rem;
    }

    .lead {
      display: block;
      padding-top: 27svh;
      margin-bottom: 1.75rem;
    }

    .lead:not(.music) .cover {
      display: none;
    }

    .music {
      display: grid;
      grid-template-columns: 1fr;
      justify-items: center;
      text-align: center;
      padding-top: 2rem;
    }

    .music .cover {
      width: min(15rem, 62vw);
    }

    .music .buttons :global(.main) {
      flex: none;
    }

    .music .buttons :global(.stars) {
      justify-content: center;
    }

    .music .buttons {
      justify-content: center;
    }

    .picker {
      margin-inline: 0;
    }
  }
</style>
