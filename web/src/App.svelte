<script lang="ts">
  import { route } from './lib/router.svelte';
  import { session, start } from './lib/session.svelte';
  import Glow from './parts/Glow.svelte';
  import Notice from './parts/Notice.svelte';
  import Side from './parts/Side.svelte';
  import Toasts from './parts/Toasts.svelte';
  import Detail from './pages/Detail.svelte';
  import Home from './pages/Home.svelte';
  import Library from './pages/Library.svelte';

  const parts = $derived(route.path.split('/').filter(Boolean));

  start();
</script>

<Glow />
{#if session.stage === 'offline'}
  <main class="alone"><Notice icon="wifi-off" title="SymPlex is not answering" text="Check that the server is running, then try again." action="Try again" run={start} /></main>
{:else if session.stage === 'ready'}
  <Side />
  <main>
    {#key route.visit}
      {#if !parts.length}<Home />
      {:else if parts[0] === 'library' && parts[1]}<Library id={parts[1]} />
      {:else if parts[0] === 'item' && parts[1]}<Detail id={parts[1]} />
      {:else}<Notice icon="search" title="This page does not exist" action="Go home" href="/web/" />{/if}
    {/key}
  </main>
{/if}
<Toasts />

<style>
  main {
    min-height: 100dvh;
    margin-left: var(--side);
    padding-bottom: calc(var(--tab-bar) + var(--player-bar) + 3rem);
  }

  .alone {
    margin: 0;
    display: grid;
    align-content: center;
  }
</style>
