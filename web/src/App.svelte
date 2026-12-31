<script lang="ts">
  import { untrack } from 'svelte';
  import { listen } from './lib/live.svelte';
  import { route } from './lib/router.svelte';
  import { session, start } from './lib/session.svelte';
  import Glow from './parts/Glow.svelte';
  import Notice from './parts/Notice.svelte';
  import Panels from './parts/Panels.svelte';
  import Side from './parts/Side.svelte';
  import Toasts from './parts/Toasts.svelte';
  import Activity from './pages/Activity.svelte';
  import Detail from './pages/Detail.svelte';
  import Home from './pages/Home.svelte';
  import Libraries from './pages/Libraries.svelte';
  import Library from './pages/Library.svelte';
  import List from './pages/List.svelte';
  import Lists from './pages/Lists.svelte';
  import Person from './pages/Person.svelte';
  import Photo from './pages/Photo.svelte';
  import Search from './pages/Search.svelte';
  import Settings from './pages/Settings.svelte';
  import SignIn from './pages/SignIn.svelte';
  import MusicBar from './player/MusicBar.svelte';
  import Watch from './player/Watch.svelte';

  const parts = $derived(route.path.split('/').filter(Boolean));

  start();

  $effect(() => {
    if (session.stage === 'ready') return untrack(listen);
  });
</script>

<Glow />
{#if session.stage === 'offline'}
  <main class="alone"><Notice icon="wifi-off" title="SymPlex is not answering" text="Check that the server is running, then try again." action="Try again" run={start} /></main>
{:else if session.stage === 'sign-in'}
  <SignIn />
{:else if session.stage === 'ready'}
  <Side />
  <main>
    {#key route.opened}
      {#if !parts.length}<Home />
      {:else if parts[0] === 'library' && parts[1]}<Library id={parts[1]} />
      {:else if parts[0] === 'item' && parts[1]}<Detail id={parts[1]} />
      {:else if parts[0] === 'settings'}<Settings group={parts[1]} />
      {:else if parts[0] === 'activity'}<Activity />
      {:else if parts[0] === 'search'}<Search />
      {:else if parts[0] === 'libraries'}<Libraries />
      {:else if parts[0] === 'playlists'}<Lists />
      {:else if (parts[0] === 'playlist' || parts[0] === 'collection') && parts[1]}<List id={parts[1]} kind={parts[0]} />
      {:else if parts[0] === 'person' && parts[1]}<Person id={parts[1]} />
      {:else if parts[0] === 'watch' && parts[1]}<Watch id={parts[1]} />
      {:else if parts[0] === 'photo' && parts[1]}<Photo id={parts[1]} />
      {:else}<Notice icon="search" title="This page does not exist" action="Go home" href="/web/" />{/if}
    {/key}
  </main>
  <MusicBar />
  <Panels />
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
