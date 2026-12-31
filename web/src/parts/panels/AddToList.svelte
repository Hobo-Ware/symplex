<script lang="ts">
  import { announce } from '../../lib/actions.svelte';
  import { get, send, uriOf } from '../../lib/api';
  import { count } from '../../lib/format';
  import { session } from '../../lib/session.svelte';
  import { report, toast } from '../../lib/toast.svelte';
  import type { Item } from '../../lib/types';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import Icon from '../Icon.svelte';

  let { item, close }: { item: Item; close: () => void } = $props();

  const kind = $derived(['artist', 'album', 'track'].includes(item.type) ? 'audio' : item.type === 'photo' ? 'photo' : 'video');
  const collectable = $derived(session.me?.admin && ['movie', 'show', 'artist', 'album'].includes(item.type));
  let lists = $state<Item[] | null>(null);
  let collections = $state<Item[]>([]);
  let name = $state('');
  let into = $state<'list' | 'collection'>('list');
  let busy = $state(false);

  $effect(() => {
    get('/playlists', { playlistType: kind }).then((found) => (lists = (found.Metadata ?? []).filter((l) => !l.smart))).catch(report);
    if (collectable && item.librarySectionID) get(`/library/sections/${item.librarySectionID}/collections`).then((found) => (collections = (found.Metadata ?? []).filter((c) => !c.smart))).catch(() => {});
  });

  async function run(work: () => Promise<unknown>, title: string) {
    busy = true;
    try {
      await work();
      toast(`Added ${item.title} to ${title}`);
      announce({ ids: new Set(), patch: {} });
      close();
    } catch (error) {
      report(error);
    } finally {
      busy = false;
    }
  }

  const uri = $derived(uriOf(item, session.machine));
  const shown = $derived(into === 'list' ? lists : collections);

  function add(target: Item) {
    void run(() => send('PUT', into === 'list' ? `/playlists/${target.ratingKey}/items` : `/library/collections/${target.ratingKey}/items`, { uri }), target.title);
  }

  function create(event: SubmitEvent) {
    event.preventDefault();
    const title = name.trim() || (into === 'list' ? 'My list' : 'My collection');
    const type = { movie: 1, show: 2, artist: 8, album: 9 }[item.type as 'movie'] ?? 1;
    void run(() => (into === 'list' ? send('POST', '/playlists', { type: kind, title, smart: '0', uri }) : send('POST', '/library/collections', { type, title, smart: '0', sectionId: item.librarySectionID, uri })), title);
  }
</script>

<Dialog title={`Add ${item.title}`} {close}>
  {#if collectable}
    <div class="kinds" role="group" aria-label="Add to">
      <button class={{ on: into === 'list' }} aria-pressed={into === 'list'} onclick={() => (into = 'list')}>Your lists</button>
      <button class={{ on: into === 'collection' }} aria-pressed={into === 'collection'} onclick={() => (into = 'collection')}>Library collections</button>
    </div>
  {/if}
  <form onsubmit={create}>
    <input placeholder={into === 'list' ? 'Name a new list' : 'Name a new collection'} aria-label="Name" bind:value={name} maxlength="120" />
    <Button icon="plus" label="Create" type="submit" tone="main" {busy} />
  </form>
  <div class="lists">
    {#each shown ?? [] as list (list.ratingKey)}
      <button onclick={() => add(list)}><Icon name={into === 'list' ? 'list-video' : 'layers'} /><span class="clip">{list.title}</span><small class="numbers">{count(into === 'list' ? list.leafCount : list.childCount, 'item')}</small></button>
    {/each}
  </div>
</Dialog>

<style>
  .kinds {
    display: flex;
    gap: 0.25rem;
    margin: 0 0 1rem -0.5rem;
  }

  .kinds button {
    height: 2.25rem;
    padding: 0 0.875rem;
    border-radius: 99rem;
    color: var(--soft);
    font-weight: 540;
  }

  .kinds .on {
    background: var(--wash-strong);
    color: var(--accent);
  }

  form {
    display: flex;
    align-items: center;
    gap: 0.625rem;
  }

  input {
    flex: 1;
    min-width: 0;
    height: 2.75rem;
    padding: 0 1rem;
    border: 0;
    outline: 0;
    border-radius: 99rem;
    background: var(--wash);
    box-shadow: inset 0 0 0 1px var(--line);
  }

  input:focus {
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  .lists {
    min-height: 9rem;
    margin: 0.875rem -0.75rem 0;
  }

  .lists button {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 0.875rem;
    height: 3rem;
    padding: 0 0.75rem;
    border-radius: var(--round-m);
    font-weight: 520;
  }

  .lists button:hover {
    background: var(--wash);
  }

  .lists span {
    flex: 1;
    text-align: start;
  }

  small,
  .lists :global(svg) {
    color: var(--faint);
  }
</style>
