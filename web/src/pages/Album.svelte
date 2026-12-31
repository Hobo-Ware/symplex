<script lang="ts">
  import { isPhotoAlbum } from '../lib/actions.svelte';
  import { get, item as loadItem } from '../lib/api';
  import { count } from '../lib/format';
  import { setPageGlow } from '../lib/look.svelte';
  import { href } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import type { Item } from '../lib/types';
  import Card from '../parts/Card.svelte';
  import Icon from '../parts/Icon.svelte';
  import Notice from '../parts/Notice.svelte';

  let { id }: { id: string } = $props();

  let album = $state<Item | null>(null);
  let inside = $state<Item[] | null>(null);
  let failure = $state('');

  const albums = $derived((inside ?? []).filter(isPhotoAlbum));
  const photos = $derived((inside ?? []).filter((entry) => !isPhotoAlbum(entry)));
  const above = $derived(album?.parentRatingKey ? { path: `/album/${album.parentRatingKey}`, name: album.parentTitle ?? 'Album' } : { path: `/library/${album?.librarySectionID ?? ''}`, name: session.sections.find((s) => s.key === String(album?.librarySectionID))?.title ?? 'Photos' });

  async function load() {
    failure = '';
    try {
      const [found, children] = await Promise.all([loadItem(id), get(`/library/metadata/${id}/children`)]);
      album = found;
      inside = children.Metadata ?? [];
      setPageGlow(found.UltraBlurColors, 0.7);
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  load();
</script>

<svelte:head><title>{album?.title ?? 'Album'} · {session.name}</title></svelte:head>

{#if failure}
  <Notice icon="image" title="This album did not load" text={failure} action="Try again" run={load} />
{:else}
  <header>
    {#if album}<a href={href(above.path)}><Icon name="arrow-left" size={16} />{above.name}</a>{:else}<span>{'\u00a0'}</span>{/if}
    <h1>{album?.title ?? '\u00a0'}</h1>
    <p class="numbers">{inside ? [albums.length ? count(albums.length, 'album') : '', photos.length || !albums.length ? count(photos.length, 'photo') : ''].filter(Boolean).join(' · ') : '\u00a0'}</p>
  </header>
  <div class="grid">
    {#if inside}
      {#each [...albums, ...photos] as entry (entry.ratingKey)}<Card item={entry} look="square" />{/each}
    {:else}
      {#each { length: 12 } as _}<div class="bone"></div>{/each}
    {/if}
  </div>
{/if}

<style>
  header {
    padding: 1.75rem var(--gutter) 1.5rem;
  }

  header a {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    min-height: 2.25rem;
    font-weight: 540;
    color: var(--soft);
  }

  header a:hover {
    color: var(--text);
  }

  h1 {
    overflow-wrap: anywhere;
    font-size: var(--text-2xl);
  }

  p {
    margin-top: 0.375rem;
    color: var(--faint);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(11rem, 40vw), 1fr));
    gap: 1.25rem;
    padding: 0 var(--gutter);
  }

  .bone {
    aspect-ratio: 1;
  }
</style>
