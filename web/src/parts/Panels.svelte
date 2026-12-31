<script lang="ts">
  import { panel } from '../lib/actions.svelte';
  import AddToList from './panels/AddToList.svelte';
  import DeleteItem from './panels/DeleteItem.svelte';
  import EditItem from './panels/EditItem.svelte';
  import FileFacts from './panels/FileFacts.svelte';
  import FixMatch from './panels/FixMatch.svelte';

  const close = () => (panel.open = null);
</script>

{#if panel.open}
  {const item = $derived(panel.open.item)}
  {#if panel.open.kind === 'add'}<AddToList {item} {close} />
  {:else if panel.open.kind === 'edit'}<EditItem {item} {close} />
  {:else if panel.open.kind === 'files'}<FileFacts {item} {close} />
  {:else if panel.open.kind === 'delete'}<DeleteItem {item} {close} />
  {:else if panel.open.kind === 'match'}<FixMatch {item} {close} />{/if}
{/if}
