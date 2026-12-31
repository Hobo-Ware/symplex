<script lang="ts">
  import { untrack } from 'svelte';
  import { applyChange, changes } from '../lib/actions.svelte';
  import { get, send } from '../lib/api';
  import { count } from '../lib/format';
  import { newsCount, touchesSection } from '../lib/live.svelte';
  import { setPageGlow } from '../lib/look.svelte';
  import { PagedList } from '../lib/pages.svelte';
  import { route, setQuery } from '../lib/router.svelte';
  import { loadSections, session } from '../lib/session.svelte';
  import { report, toast } from '../lib/toast.svelte';
  import type { FieldFilter } from '../lib/types';
  import Button from '../parts/Button.svelte';
  import Card from '../parts/Card.svelte';
  import Filters from '../parts/Filters.svelte';
  import Grid from '../parts/Grid.svelte';
  import Icon from '../parts/Icon.svelte';
  import Menu, { type Entry } from '../parts/Menu.svelte';
  import Notice from '../parts/Notice.svelte';

  let { id }: { id: string } = $props();

  const TYPES: Record<string, { key: string; label: string; one: string }[]> = {
    movie: [{ key: '1', label: 'Films', one: 'film' }, { key: '18', label: 'Collections', one: 'collection' }],
    show: [{ key: '2', label: 'Shows', one: 'show' }, { key: '4', label: 'Episodes', one: 'episode' }, { key: '18', label: 'Collections', one: 'collection' }],
    artist: [{ key: '8', label: 'Artists', one: 'artist' }, { key: '9', label: 'Albums', one: 'album' }, { key: '18', label: 'Collections', one: 'collection' }],
    photo: [{ key: '14', label: 'Albums', one: 'album' }, { key: '13', label: 'Photos', one: 'photo' }],
  };

  const section = $derived(session.sections.find((s) => s.key === id));
  const types = $derived(TYPES[section?.type ?? 'movie']!);
  const type = $derived(types.find((t) => t.key === route.query.get('type')) ?? types[0]!);
  const own = new Set(['type', 'sort', 'names']);
  const active = $derived([...route.query].filter(([key]) => !own.has(key)));
  const names = $derived(new Map((route.query.get('names') ?? '').split('|').filter(Boolean).map((pair) => [pair.slice(0, pair.indexOf('~')), pair.slice(pair.indexOf('~') + 1)])));

  let list = $state.raw<PagedList | null>(null);
  let filtering = $state(false);
  let letters = $state<{ title: string; size: number; from: number }[]>([]);
  let scrollTo = $state.raw<(index: number) => void>(() => {});

  const listKey = $derived(JSON.stringify([id, type.key, route.query.get('sort'), active]));

  $effect(() => {
    const [section, type, sort, filters] = JSON.parse(listKey) as [string, string, string | null, [string, string][]];
    const byTitle = type !== '18' && !filters.length && (!sort || sort === 'titleSort');
    const path = type === '18' ? `/library/sections/${section}/collections` : `/library/sections/${section}/all`;
    const next = new PagedList(path, { ...(type === '18' ? {} : { type }), ...(sort ? { sort } : {}), ...Object.fromEntries(filters) });
    list = next;
    void next.load(0);
    letters = [];
    if (byTitle) void loadLetters(section, type);
    return () => next.stop();
  });

  $effect(() => {
    if (!newsCount()) return;
    untrack(() => {
      if (!touchesSection(id)) return;
      list?.refresh();
      if (letters.length) void loadLetters(id, type.key);
    });
  });

  async function loadLetters(section: string, type: string) {
    const found = (await get(`/library/sections/${section}/firstCharacter`, { type }).catch(() => null))?.Directory ?? [];
    let from = 0;
    letters = found.map((letter) => {
      const entry = { title: letter.title, size: letter.size ?? 0, from };
      from += entry.size;
      return entry;
    });
  }

  $effect(() => setPageGlow(list?.at(0)?.UltraBlurColors, 0.55));

  $effect(() => {
    if (changes.count) for (const page of Object.values(list?.pages ?? {})) applyChange(page, changes.last);
  });

  const typeMeta = $derived(list?.meta?.Type?.find((t) => t.active) ?? list?.meta?.Type?.[0]);
  const filters = $derived<FieldFilter[]>(typeMeta?.Filter ?? []);
  const sorts = $derived(typeMeta?.Sort ?? []);
  const sortNow = $derived(route.query.get('sort') ?? 'titleSort');
  const sortField = $derived(sortNow.split(':')[0]);
  const sortTitle = $derived(sorts.find((s) => s.key === sortField)?.title ?? 'Title');

  function orderOf(key: string, descending: boolean) {
    const [up, down] = /title|sort$/i.test(key) ? ['A to Z', 'Z to A'] : /At$|year|date/i.test(key) ? ['Oldest first', 'Newest first'] : ['Low to high', 'High to low'];
    return descending ? down : up;
  }

  const sortEntries = (): Entry[] =>
    sorts.map((sort) => {
      const on = sort.key === sortField;
      const descending = on ? !sortNow.endsWith(':desc') : sort.defaultDirection === 'desc';
      return {
        label: sort.title,
        on,
        note: on ? orderOf(sort.key, sortNow.endsWith(':desc')) : undefined,
        run: () => setQuery({ sort: descending ? `${sort.key}:desc` : sort.key }),
      };
    });

  function describe(key: string, value: string) {
    const filter = filters.find((f) => f.filter === key);
    if (filter?.filterType === 'boolean') return filter.title;
    return `${filter?.title ?? key}: ${names.get(`${key}=${value}`) ?? value}`;
  }

  function setFilter(key: string, value: string | null, name?: string) {
    const kept = [...names].filter(([pair]) => !pair.startsWith(`${key}=`));
    if (value && name) kept.push([`${key}=${value}`, name]);
    setQuery({ [key]: value, names: kept.map((pair) => pair.join('~')).join('|') || null });
  }

  const look = $derived((type.key === '4' ? 'still' : ['8', '9', '13', '14'].includes(type.key) ? 'square' : 'poster') as 'still' | 'square' | 'poster');
  const ratio = $derived({ still: 16 / 9, square: 1, poster: 2 / 3 }[look]);
  const column = $derived({ still: 270, square: 176, poster: 164 }[look]);

  async function scan() {
    try {
      await send('POST', `/library/sections/${id}/refresh`);
      toast(`Looking for new files in ${section?.title}`);
      await loadSections();
    } catch (error) {
      report(error);
    }
  }
</script>

<svelte:head><title>{section?.title ?? 'Library'} · {session.name}</title></svelte:head>

{#if !section}
  <Notice icon="folder" title="This library does not exist" action="Go home" href="/web/" />
{:else}
  <header>
    <div class="title">
      <h1>{section.title}</h1>
      <span class="numbers">{list?.total === null || !list ? '\u00a0' : count(list.total, type.one)}</span>
    </div>
    <div class="tools">
      {#if types.length > 1}
        <div class="types" role="group" aria-label="Show">
          {#each types as entry (entry.key)}
            <button class={{ on: entry === type }} aria-pressed={entry === type} onclick={() => setQuery({ ...Object.fromEntries([...route.query.keys()].map((k) => [k, null])), type: entry === types[0] ? null : entry.key })}>{entry.label}</button>
          {/each}
        </div>
      {/if}
      <span class="space"></span>
      {#if sorts.length}
        <Menu entries={sortEntries}>
          {#snippet trigger({ open })}<Button icon="arrow-up-down" label={sortTitle} onclick={open} title="Sort by" />{/snippet}
        </Menu>
      {/if}
      {#if filters.length}<Button icon="sliders-horizontal" label="Filter" on={active.length > 0} onclick={() => (filtering = true)} />{/if}
      {#if session.me?.admin}<Button icon="refresh-cw" label="Look for new files" text={false} onclick={scan} />{/if}
    </div>
    {#if active.length}
      <div class="chips">
        {#each active as [key, value] (key)}
          <button title="Remove this filter" onclick={() => setFilter(key, null)}>{describe(key, value)}<Icon name="x" size={14} /></button>
        {/each}
      </div>
    {/if}
  </header>

  {#if list?.failure && list.total === null}
    <Notice icon="wifi-off" title="This library did not load" text={list.failure} action="Try again" run={() => list?.load(0)} />
  {:else if list?.total === 0}
    {#if active.length}
      <Notice icon="search" title="Nothing matches these filters" action="Clear filters" run={() => setQuery({ ...Object.fromEntries(active.map(([k]) => [k, null])), names: null })} />
    {:else if type.key === '18'}
      <Notice icon="layers" title="No collections yet" text="A collection keeps titles together, such as a film series. Open the menu of a title and choose Add to a list, then New collection." />
    {:else}
      <Notice icon="folder-open" title="No files found yet" text={section.Location.map((l) => l.path).join(', ')} action="Look for new files" run={scan} />
    {/if}
  {:else if list}
    {#key listKey}
      <Grid total={list.total ?? 24} at={list.at} want={list.want} {ratio} {column} row={(jump) => (scrollTo = jump)}>
        {#snippet card(item)}<Card {item} {look} />{/snippet}
      </Grid>
    {/key}
    {#if letters.length > 3 && (list.total ?? 0) > 40}
      <nav class="letters" aria-label="Jump to letter">
        {#each letters as letter (letter.title)}<button aria-label={`Jump to ${letter.title}`} onclick={() => scrollTo(letter.from)}>{letter.title}</button>{/each}
      </nav>
    {/if}
  {/if}
  {#if filtering}<Filters {filters} {active} {type} {setFilter} close={() => (filtering = false)} />{/if}
{/if}

<style>
  header {
    padding: 1.75rem var(--gutter) 1.5rem;
  }

  .title {
    display: flex;
    align-items: baseline;
    gap: 0.875rem;
    margin-bottom: 1.125rem;
  }

  h1 {
    font-size: var(--text-2xl);
  }

  .title span {
    color: var(--faint);
  }

  .tools {
    display: flex;
    align-items: center;
    gap: 0.625rem;
  }

  .space {
    flex: 1;
  }

  .types :focus-visible {
    outline-offset: -2px;
    border-radius: 99rem;
  }

  .types {
    display: flex;
    gap: 0.25rem;
    overflow-x: auto;
    scrollbar-width: none;
    margin-left: -0.875rem;
  }

  .types button {
    height: var(--control);
    padding: 0 0.875rem;
    border-radius: 99rem;
    color: var(--soft);
    font-weight: 540;
    white-space: nowrap;
    transition:
      background var(--quick),
      color var(--quick);
  }

  .types button:hover {
    color: var(--text);
    background: var(--wash);
  }

  .types .on {
    color: var(--accent);
    background: var(--wash-strong);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin-top: 0.875rem;
  }

  .chips button {
    display: inline-flex;
    align-items: center;
    gap: 0.375rem;
    height: 2rem;
    padding: 0 0.625rem 0 0.875rem;
    border-radius: 99rem;
    background: var(--wash-strong);
    font-size: var(--text-s);
    font-weight: 520;
  }

  .chips button:hover {
    background: var(--line-strong);
  }

  .letters {
    position: fixed;
    right: 0.25rem;
    top: 50%;
    translate: 0 -50%;
    z-index: 10;
    display: grid;
  }

  .letters button {
    width: 1.75rem;
    height: min(1.375rem, 2.7vh);
    font-size: 0.6875rem;
    font-weight: 600;
    color: var(--faint);
    border-radius: 99rem;
  }

  .letters button:hover {
    color: var(--text);
    background: var(--wash-strong);
  }

  @media (max-width: 860px) {
    header {
      padding-top: 1.125rem;
    }

    .tools {
      flex-wrap: wrap;
    }

    .types {
      width: 100%;
      margin-left: 0;
    }

    .space {
      display: none;
    }

    .letters {
      display: none;
    }
  }
</style>
