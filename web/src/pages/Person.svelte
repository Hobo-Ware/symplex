<script lang="ts">
  import { get } from '../lib/api';
  import { count, initials } from '../lib/format';
  import { setPageGlow } from '../lib/look.svelte';
  import { route } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import type { Item } from '../lib/types';
  import Card from '../parts/Card.svelte';
  import Notice from '../parts/Notice.svelte';
  import Picture from '../parts/Picture.svelte';

  let { id }: { id: string } = $props();

  let thumb = $state<string>();
  let name = $state(route.query.get('name') ?? '');
  let works = $state<Item[] | null>(null);
  let failure = $state('');

  async function load() {
    failure = '';
    try {
      const person = (await get(`/library/people/${id}`)).Directory?.[0];
      name = person?.tag ?? name;
      thumb = person?.thumb;
      const video = session.sections.filter((s) => s.type === 'movie' || s.type === 'show');
      const answers = await Promise.all(video.flatMap((s) => ['actor', 'director', 'writer'].map((role) => get(`/library/sections/${s.key}/all`, { [role]: id }).catch(() => null))));
      const found = new Map(answers.flatMap((answer) => answer?.Metadata ?? []).map((item) => [item.ratingKey, item]));
      works = [...found.values()].sort((a, b) => (b.year ?? 0) - (a.year ?? 0));
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  load();
  $effect(() => setPageGlow(works?.[0]?.UltraBlurColors, 0.7));
</script>

<svelte:head><title>{name} · {session.name}</title></svelte:head>

{#if failure}
  <Notice icon="wifi-off" title="This page did not load" text={failure} action="Try again" run={load} />
{:else}
  <header>
    <span class="face"><Picture url={thumb} width={200} height={200} words={initials(name)} eager /></span>
    <div>
      <h1>{name || '\u00a0'}</h1>
      <p class="numbers">{works ? `${count(works.length, 'title')} in your libraries` : '\u00a0'}</p>
    </div>
  </header>
  <div class="grid">
    {#if works}
      {#each works as item (item.ratingKey)}<Card {item} />{/each}
    {:else}
      {#each { length: 6 } as _}<div class="bone"></div>{/each}
    {/if}
  </div>
{/if}

<style>
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 1.75rem;
    padding: 3rem var(--gutter) 2rem;
  }

  .face {
    position: relative;
    width: clamp(6rem, 12vw, 9.5rem);
    aspect-ratio: 1;
    flex: none;
    border-radius: 50%;
    box-shadow: var(--shade-high);
  }

  h1 {
    overflow-wrap: anywhere;
    font-size: var(--text-2xl);
  }

  p {
    margin-top: 0.375rem;
    color: var(--soft);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(10.25rem, 28vw), 1fr));
    gap: 1.25rem;
    padding: 0 var(--gutter);
  }

  .bone {
    aspect-ratio: 2 / 3;
  }
</style>
