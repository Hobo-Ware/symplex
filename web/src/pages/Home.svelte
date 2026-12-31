<script lang="ts">
  import { untrack } from 'svelte';
  import { applyChange, changes, play } from '../lib/actions.svelte';
  import { get, remembered } from '../lib/api';
  import { imageOf, setPageGlow } from '../lib/look.svelte';
  import { episodeCode, resolution, runtime, timeLeft } from '../lib/format';
  import { newsCount } from '../lib/live.svelte';
  import { href } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import type { Hub, Item } from '../lib/types';
  import { pageOf } from '../lib/actions.svelte';
  import Button from '../parts/Button.svelte';
  import Card from '../parts/Card.svelte';
  import Logo from '../parts/Logo.svelte';
  import Notice from '../parts/Notice.svelte';
  import Picture from '../parts/Picture.svelte';
  import Row from '../parts/Row.svelte';
  import Scene from '../parts/Scene.svelte';

  const REQUEST = { count: 24, includeMeta: 0 };
  const saved = remembered('/hubs/promoted', REQUEST);
  let hubs = $state<Hub[] | null>(saved?.Hub ?? null);
  let failure = $state('');
  let chosen = $state(0);

  const rows = $derived((hubs ?? []).filter((hub) => hub.Metadata?.length && !['home.ondeck'].includes(hub.hubIdentifier)));
  const upNext = $derived(rows.find((hub) => hub.hubIdentifier === 'home.continue'));
  const spotlight = $derived.by(() => {
    const seen = new Set<string>();
    const watching = (upNext?.Metadata ?? []).slice(0, 3);
    const fresh = rows.filter((hub) => ['movie', 'mixed', 'show'].includes(hub.type) && hub !== upNext).map((hub) => (hub.Metadata ?? []).filter((item) => item.art && item.summary));
    const mixed = Array.from({ length: 6 }, (_, at) => fresh.map((list) => list[at])).flat();
    return [...watching, ...mixed].filter((item): item is Item => !!item && !seen.has(item.ratingKey) && !!seen.add(item.ratingKey)).slice(0, 6);
  });
  const lead = $derived(spotlight[Math.min(chosen, spotlight.length - 1)]);

  async function load() {
    failure = '';
    try {
      const found = (await get('/hubs/promoted', REQUEST)).Hub ?? [];
      const showing = lead?.ratingKey;
      hubs = found;
      chosen = Math.max(0, spotlight.findIndex((item) => item.ratingKey === showing));
    } catch (error) {
      if (!hubs) failure = (error as Error).message;
    }
  }

  load();

  $effect(() => {
    if (newsCount()) untrack(load);
  });

  $effect(() => setPageGlow(lead?.UltraBlurColors));

  $effect(() => {
    if (!changes.count) return;
    for (const hub of hubs ?? []) applyChange(hub.Metadata, changes.last);
    if (changes.last?.gone) load();
  });

  function lookOf(hub: Hub) {
    if (hub.hubIdentifier === 'home.continue') return 'still';
    const type = hub.Metadata?.[0]?.type;
    return type && ['album', 'artist', 'track', 'photo', 'playlist'].includes(type) ? 'square' : 'poster';
  }

  function moreOf(hub: Hub) {
    const section = /\.(\d+)$/.exec(hub.hubIdentifier)?.[1];
    if (section) return `/library/${section}?sort=addedAt:desc`;
    return hub.hubIdentifier === 'home.playlists' ? '/playlists' : undefined;
  }

  const factsOf = (item: Item) =>
    [item.type === 'episode' ? episodeCode(item) : '', item.year, item.contentRating, item.type === 'show' ? '' : runtime(item.duration), resolution(item.Media?.[0])].filter(Boolean) as string[];
</script>

<svelte:head><title>{session.name}</title></svelte:head>

{#if failure}
  <Notice icon="wifi-off" title="Your home screen did not load" text={failure} action="Try again" run={load} />
{:else if hubs && !rows.length}
  <Notice
    icon="popcorn"
    title={session.sections.length ? 'Nothing here yet' : 'Add your first library'}
    text={session.sections.length ? 'New films, shows and music appear here after a scan.' : 'Point SymPlex at a folder with films, shows, music or photos.'}
    action={session.sections.length ? 'Open libraries' : 'Add a library'}
    href={href(session.sections.length ? '/libraries' : '/settings/libraries')}
  />
{:else}
  <div class="lead theatre">
    {#if lead}
      {#key lead.ratingKey}
        <Scene url={lead.art ?? lead.grandparentArt} />
        <div class="copy">
          <Logo url={imageOf(lead, 'clearLogo')} title={lead.grandparentTitle ?? lead.title} />
          <p class="facts numbers">{#each factsOf(lead) as fact}<span>{fact}</span>{/each}</p>
          <p class="summary">{lead.type === 'episode' ? `${lead.title}. ` : ''}{lead.summary ?? ''}</p>
          <div class="buttons">
            <Button icon="play" label={lead.viewOffset ? 'Resume' : 'Play'} tone="main" size="l" fill onclick={() => play(lead)} />
            <Button icon="info" label="Details" size="l" href={href(pageOf(lead))} />
            {#if lead.viewOffset}<span class="left numbers">{timeLeft(lead)}</span>{/if}
          </div>
        </div>
      {/key}
      <div class="picks" role="group" aria-label="Featured titles">
        {#each spotlight as item, at (item.ratingKey)}
          <button class={{ on: at === Math.min(chosen, spotlight.length - 1) }} aria-label={`Show ${item.grandparentTitle ?? item.title}`} aria-pressed={at === chosen} title={item.grandparentTitle ?? item.title} onclick={() => (chosen = at)}>
            <Picture url={item.art ?? item.grandparentArt} width={160} height={90} eager />
          </button>
        {/each}
      </div>
    {/if}
  </div>

  <div class="rows">
    {#if hubs}
      {#each rows as hub (hub.hubIdentifier)}
        {const look = $derived(lookOf(hub))}
        <Row title={hub.title} {look} more={moreOf(hub)}>
          {#each hub.Metadata ?? [] as item (item.ratingKey)}<Card {item} {look} continueWatching={hub.hubIdentifier === 'home.continue'} />{/each}
        </Row>
      {/each}
    {:else}
      {#each [1, 2, 3] as n (n)}
        <Row title={'\u00a0'}>{#each { length: 10 } as _}<div class="bone waiting"></div>{/each}</Row>
      {/each}
    {/if}
  </div>
{/if}

<style>
  .lead {
    position: relative;
    height: clamp(27rem, 62vh, 40rem);
    color: var(--text);
    display: flex;
    align-items: flex-end;
    padding: 0 var(--gutter) 2.5rem;
    margin-bottom: 1rem;
  }

  .copy {
    width: min(33rem, 100%);
    animation: lift 620ms var(--ease) backwards;
  }

  .facts {
    margin-top: 1rem;
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem 1.125rem;
    font-weight: 540;
    color: var(--soft);
  }

  .summary {
    height: 4.5em;
    margin: 0.625rem 0 1.375rem;
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    color: var(--soft);
  }

  .buttons {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.75rem;
  }

  .left {
    color: var(--soft);
    padding-left: 0.25rem;
  }

  .picks {
    position: absolute;
    right: var(--gutter);
    bottom: 2.5rem;
    display: flex;
    gap: 0.625rem;
  }

  .picks button {
    position: relative;
    width: 6.25rem;
    aspect-ratio: 16 / 9;
    border-radius: var(--round-s);
    opacity: 0.62;
    box-shadow: var(--shade);
    transition:
      opacity var(--quick),
      translate 240ms var(--ease),
      outline-color var(--quick);
    outline: 2px solid transparent;
    outline-offset: 2px;
  }

  .picks button:hover {
    opacity: 1;
    translate: 0 -3px;
  }

  .picks .on {
    opacity: 1;
    outline-color: var(--text);
  }

  .picks button:focus-visible {
    outline-color: var(--accent);
  }

  .rows {
    display: grid;
    gap: 2rem;
    min-width: 0;
  }

  .waiting {
    aspect-ratio: 2 / 3;
    margin-bottom: 3.375rem;
  }

  @keyframes lift {
    from {
      opacity: 0;
      translate: 0 14px;
    }
  }

  @media (max-width: 1240px) {
    .picks {
      display: none;
    }
  }

  @media (max-width: 860px) {
    .lead {
      height: min(38rem, 78svh);
      padding-bottom: 1rem;
    }
  }
</style>
