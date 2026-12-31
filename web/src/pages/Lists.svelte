<script lang="ts">
  import { changes } from '../lib/actions.svelte';
  import { get } from '../lib/api';
  import { setPageGlow } from '../lib/look.svelte';
  import { session } from '../lib/session.svelte';
  import type { Item } from '../lib/types';
  import Card from '../parts/Card.svelte';
  import Notice from '../parts/Notice.svelte';

  let lists = $state<Item[] | null>(null);
  let failure = $state('');

  async function load() {
    failure = '';
    try {
      lists = (await get('/playlists')).Metadata ?? [];
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  $effect(() => {
    changes.count;
    load();
  });

  $effect(() => setPageGlow(lists?.[0]?.UltraBlurColors, 0.6));
</script>

<svelte:head><title>Lists · {session.name}</title></svelte:head>

<h1>Lists</h1>
{#if failure}
  <Notice icon="wifi-off" title="Your lists did not load" text={failure} action="Try again" run={load} />
{:else if lists?.length === 0}
  <Notice icon="list-video" title="Start your first list" text="Open the menu of any film, episode or song and choose Add to a list." action="Browse your libraries" href="/web/libraries" />
{:else}
  <div class="grid">
    {#if lists}{#each lists as item (item.ratingKey)}<Card {item} look="square" />{/each}{:else}{#each { length: 6 } as _}<div class="bone"></div>{/each}{/if}
  </div>
{/if}

<style>
  h1 {
    padding: 1.75rem var(--gutter) 1.5rem;
    font-size: var(--text-2xl);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(11rem, 42vw), 1fr));
    gap: 1.25rem;
    padding: 0 var(--gutter);
  }

  .bone {
    aspect-ratio: 1;
  }
</style>
