<script lang="ts">
  import { get } from '../lib/api';
  import { initials } from '../lib/format';
  import { setPageGlow } from '../lib/look.svelte';
  import { href, route, setQuery } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import type { Directory, Hub, Item } from '../lib/types';
  import Card from '../parts/Card.svelte';
  import Icon from '../parts/Icon.svelte';
  import Notice from '../parts/Notice.svelte';
  import Picture from '../parts/Picture.svelte';
  import Row from '../parts/Row.svelte';

  const RECENT = 'recent-searches';
  const NAMES: Record<string, string> = { movie: 'Films', show: 'Shows', episode: 'Episodes', artist: 'Artists', album: 'Albums', track: 'Songs', photo: 'Photos', photoalbum: 'Photo albums', clip: 'Clips', collection: 'Collections', playlist: 'Lists', actor: 'Actors', director: 'Directors', genre: 'Genres', tag: 'Tags' };

  const PIECES = new Set(['episode', 'track', 'photo', 'clip']);

  let text = $state(route.query.get('q') ?? '');
  let hubs = $state<Hub[] | null>(null);
  let failure = $state('');
  let recent = $state<string[]>(JSON.parse(localStorage.getItem(RECENT) ?? '[]'));
  let attempt = $state(0);

  $effect(() => setPageGlow(hubs?.find((h) => h.Metadata?.length)?.Metadata?.[0]?.UltraBlurColors, 0.7));

  $effect(() => {
    const wanted = text.trim();
    attempt;
    if (!wanted) {
      hubs = null;
      failure = '';
      if (route.query.get('q')) setQuery({ q: null });
      return;
    }
    const stop = new AbortController();
    const timer = setTimeout(async () => {
      try {
        const found = await get('/hubs/search', { query: wanted, limit: 24, includeCollections: 1 }, stop.signal);
        hubs = (found.Hub ?? []).filter((hub) => hub.Metadata?.length || hub.Directory?.length).sort((a, b) => Number(PIECES.has(a.type)) - Number(PIECES.has(b.type)));
        failure = '';
        setQuery({ q: wanted });
      } catch (error) {
        if (!stop.signal.aborted) failure = (error as Error).message;
      }
    }, 110);
    return () => {
      clearTimeout(timer);
      stop.abort();
    };
  });

  function remember() {
    const wanted = text.trim();
    if (wanted.length < 2 || !hubs?.length) return;
    recent = [wanted, ...recent.filter((r) => r.toLowerCase() !== wanted.toLowerCase())].slice(0, 8);
    localStorage.setItem(RECENT, JSON.stringify(recent));
  }

  function forgetRecent() {
    recent = [];
    localStorage.removeItem(RECENT);
  }

  const lookOf = (hub: Hub) => (['episode', 'clip'].includes(hub.type) ? 'still' : ['artist', 'album', 'track', 'photo', 'photoalbum', 'playlist'].includes(hub.type) ? 'square' : 'poster');
  const peopleHub = (hub: Hub) => ['actor', 'director'].includes(hub.type);
  const linkOf = (hub: Hub, entry: Directory) =>
    peopleHub(hub) ? `/person/${entry.id}?name=${encodeURIComponent(entry.tag ?? '')}` : `/library/${entry.librarySectionID}?${hub.type}=${entry.id}&names=${encodeURIComponent(`${hub.type}=${entry.id}~${entry.tag}`)}`;
  const unique = (entries: Directory[]) => [...new Map(entries.map((e) => [`${e.tag}`, e])).values()];
  const onlyItems = (hub: Hub) => [...new Map((hub.Metadata ?? []).map((item) => [item.ratingKey, item])).values()] as Item[];

  function intoResults(event: KeyboardEvent) {
    if (event.key !== 'ArrowDown') return;
    const first = document.querySelector<HTMLElement>('.results .strip a, .results .tags a, .results .tags button');
    if (!first) return;
    event.preventDefault();
    first.focus();
  }
</script>

<svelte:head><title>Search · {session.name}</title></svelte:head>

<div class="top" role="search">
  <label>
    <Icon name="search" size={24} />
    <span class="away">Search your libraries</span>
    <input type="search" placeholder="Films, shows, people, music" bind:value={text} onchange={remember} onkeydown={intoResults} autocomplete="off" autocapitalize="off" spellcheck="false" {@attach (node) => node.focus({ preventScroll: true })} />
    {#if text}<button aria-label="Clear" title="Clear" onclick={() => (text = '')}><Icon name="x" /></button>{/if}
  </label>
</div>

<div class="results" onclickcapture={remember} role="presentation">
  {#if failure}
    <Notice icon="wifi-off" title="Search did not work" text={failure} action="Try again" run={() => attempt++} />
  {:else if hubs?.length}
    {#each hubs as hub (hub.hubIdentifier)}
      {#if hub.Metadata?.length}
        {const look = $derived(lookOf(hub))}
        <Row title={NAMES[hub.type] ?? hub.title} {look}>{#each onlyItems(hub) as item (item.ratingKey)}<Card {item} {look} />{/each}</Row>
      {:else if peopleHub(hub)}
        <Row title={NAMES[hub.type] ?? hub.title} look="face">
          {#each unique(hub.Directory ?? []) as person (person.tag)}
            <a class="person" href={href(linkOf(hub, person))} title={person.tag}><span><Picture url={person.thumb} width={120} height={120} words={initials(person.tag ?? '')} /></span><b class="clip">{person.tag}</b></a>
          {/each}
        </Row>
      {:else}
        <section>
          <h2>{NAMES[hub.type] ?? hub.title}</h2>
          <div class="tags">{#each hub.Directory ?? [] as tag (`${tag.id}-${tag.librarySectionID}`)}<a href={href(linkOf(hub, tag))}>{tag.tag}<small>{tag.librarySectionTitle}</small></a>{/each}</div>
        </section>
      {/if}
    {/each}
  {:else if hubs && text.trim()}
    <Notice icon="search" title={`Nothing found for “${text.trim()}”`} text="Try fewer letters, or the original title." />
  {:else if recent.length}
    <section>
      <h2>Recent searches</h2>
      <div class="tags">{#each recent as entry (entry)}<button onclick={() => (text = entry)}><Icon name="history" size={16} />{entry}</button>{/each}<button class="clear" onclick={forgetRecent}>Clear</button></div>
    </section>
  {:else}
    <Notice icon="search" title="Find anything you own" text="Start typing. Results appear with the first letter." />
  {/if}
</div>

<style>
  .top {
    position: sticky;
    top: 0;
    z-index: 10;
    padding: 1.75rem var(--gutter) 1rem;
  }

  label {
    display: flex;
    align-items: center;
    gap: 1rem;
    height: 3.75rem;
    padding: 0 0.75rem 0 1.375rem;
    border-radius: 99rem;
    background: var(--float);
    backdrop-filter: blur(28px) saturate(1.5);
    box-shadow: var(--shade);
    color: var(--faint);
  }

  label:focus-within {
    box-shadow:
      var(--shade),
      0 0 0 1.5px var(--line-strong);
  }

  input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    outline: 0;
    background: none;
    font: 540 1.25rem var(--font-title);
    color: var(--text);
  }

  input::placeholder {
    color: var(--faint);
    font-weight: 440;
  }

  input::-webkit-search-cancel-button {
    display: none;
  }

  label button {
    width: 2.5rem;
    height: 2.5rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
  }

  label button:hover {
    background: var(--wash-strong);
    color: var(--text);
  }

  .results {
    display: grid;
    gap: 2rem;
    padding-top: 1rem;
    min-width: 0;
  }

  section {
    padding: 0 var(--gutter);
  }

  section h2 {
    margin-bottom: 1rem;
  }

  .tags {
    display: flex;
    flex-wrap: wrap;
    gap: 0.625rem;
  }

  .tags a,
  .tags button {
    display: inline-flex;
    align-items: center;
    gap: 0.625rem;
    height: var(--control);
    padding: 0 1rem;
    border-radius: 99rem;
    background: var(--wash);
    font-weight: 520;
  }

  .tags a:hover,
  .tags button:hover {
    background: var(--wash-strong);
  }

  .tags .clear {
    background: none;
    color: var(--faint);
  }

  small {
    color: var(--faint);
    font-weight: 400;
  }

  .person {
    min-width: 0;
    text-align: center;
    font-size: var(--text-s);
  }

  .person span {
    position: relative;
    display: block;
    aspect-ratio: 1;
    border-radius: 50%;
    box-shadow: var(--shade);
    margin-bottom: 0.625rem;
  }

  .person b {
    display: block;
    font-weight: 540;
  }
</style>
