<script lang="ts">
  import { announce } from '../../lib/actions.svelte';
  import { send } from '../../lib/api';
  import { back, route } from '../../lib/router.svelte';
  import { toast } from '../../lib/toast.svelte';
  import type { Item } from '../../lib/types';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';

  let { item, close }: { item: Item; close: () => void } = $props();

  const isList = $derived(item.type === 'playlist' || item.type === 'collection');
  const files = $derived((item.Media ?? []).flatMap((m) => m.Part.map((p) => p.file)).filter(Boolean));
  let busy = $state(false);
  let failure = $state('');

  async function remove() {
    busy = true;
    failure = '';
    const path = item.type === 'playlist' ? `/playlists/${item.ratingKey}` : item.type === 'collection' ? `/library/collections/${item.ratingKey}` : `/library/metadata/${item.ratingKey}`;
    try {
      await send('DELETE', path);
      announce({ ids: new Set([item.ratingKey]), patch: {}, gone: true });
      toast(`Deleted ${item.title}`);
      close();
      if (route.path.endsWith(`/${item.ratingKey}`)) back('/');
    } catch (error) {
      failure = `${(error as Error).message}. ${isList ? '' : 'Check that deleting media is allowed in Settings, Libraries.'}`;
    } finally {
      busy = false;
    }
  }
</script>

<Dialog title={`Delete ${item.title}?`} {close}>
  {#if isList}
    <p>The list goes away. The titles in it stay in your libraries.</p>
  {:else}
    <p>This also deletes the files from your disk. It cannot be undone.</p>
    {#if files.length}<ul>{#each files.slice(0, 6) as file}<li>{file}</li>{/each}{#if files.length > 6}<li>and {files.length - 6} more</li>{/if}</ul>{/if}
  {/if}
  {#if failure}<p class="bad" role="alert">{failure}</p>{/if}
  {#snippet footer()}
    <Button label="Keep" onclick={close} />
    <Button icon="trash-2" label={isList ? 'Delete list' : 'Delete files'} tone="danger" {busy} onclick={remove} />
  {/snippet}
</Dialog>

<style>
  p {
    color: var(--soft);
  }

  ul {
    margin-top: 1rem;
    display: grid;
    gap: 0.375rem;
    font-size: var(--text-s);
    overflow-wrap: anywhere;
  }

  .bad {
    margin-top: 1rem;
    color: var(--danger);
  }
</style>
