<script lang="ts">
  import { setPageGlow } from '../lib/look.svelte';
  import { href } from '../lib/router.svelte';
  import { session } from '../lib/session.svelte';
  import { type Channel, loadChannels, loadPlans, picked, plans } from '../lib/tv.svelte';
  import Notice from '../parts/Notice.svelte';
  import Guide from '../parts/tv/Guide.svelte';
  import OnNow from '../parts/tv/OnNow.svelte';
  import ProgrammeSheet from '../parts/tv/ProgrammeSheet.svelte';
  import Recordings from '../parts/tv/Recordings.svelte';

  let { view }: { view?: string } = $props();

  let channels = $state<Channel[] | null>(null);
  let failure = $state('');

  picked.programme = null;

  const views = $derived([
    { path: '/live', id: undefined, label: 'On now' },
    { path: '/live/guide', id: 'guide', label: 'Guide' },
    ...(session.me?.admin ? [{ path: '/live/recordings', id: 'recordings', label: 'Recordings' }] : []),
  ]);
  const running = $derived(plans.list.filter((g) => g.status === 'inprogress').length);

  async function load() {
    failure = '';
    try {
      channels = await loadChannels();
      await loadPlans();
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  $effect(() => setPageGlow(undefined, view === 'guide' ? 0 : 1));

  void load();
</script>

<svelte:head><title>Live TV · {session.name}</title></svelte:head>

<header>
  <h1>Live TV</h1>
  {#if session.tv.length}<nav aria-label="Live TV">
    {#each views as entry (entry.path)}
      <a href={href(entry.path)} class={{ here: entry.id === view }} aria-current={entry.id === view ? 'page' : undefined}>{entry.label}{#if entry.id === 'recordings' && running}<i title={`${running} running`}></i>{/if}</a>
    {/each}
  </nav>{/if}
</header>

{#if failure}
  <Notice icon="wifi-off" title="Live TV did not load" text={failure} action="Try again" run={load} />
{:else if !session.tv.length || channels?.length === 0}
  <Notice
    icon="radio-tower"
    title={session.tv.length ? 'No channels yet' : 'Watch TV here'}
    text={session.me?.admin ? 'Connect an HDHomeRun tuner or a channel list, and a TV guide.' : 'The owner of this server has not set up Live TV yet.'}
    action={session.me?.admin ? 'Set up Live TV' : undefined}
    href={href('/settings/tv')}
  />
{:else if view === 'recordings' && session.me?.admin}<Recordings />
{:else if view === 'guide'}<Guide channels={channels ?? []} />
{:else}<OnNow {channels} />{/if}

{#if picked.programme}<ProgrammeSheet programme={picked.programme} close={() => (picked.programme = null)} />{/if}

<style>
  header {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0.5rem 2.5rem;
    padding: 1.75rem var(--gutter) 1rem;
  }

  h1 {
    font-size: var(--text-2xl);
  }

  nav {
    display: flex;
    flex-wrap: wrap;
    gap: 0 1.5rem;
  }

  nav a {
    position: relative;
    display: flex;
    align-items: center;
    height: 2.5rem;
    font-weight: 540;
    color: var(--soft);
  }

  nav a:hover {
    color: var(--text);
  }

  nav .here {
    color: var(--accent);
  }

  i {
    position: absolute;
    right: -0.75rem;
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 50%;
    background: var(--danger);
  }
</style>
