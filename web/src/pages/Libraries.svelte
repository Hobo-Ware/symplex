<script lang="ts">
  import { href } from '../lib/router.svelte';
  import { sectionIcon, session } from '../lib/session.svelte';
  import { setPageGlow } from '../lib/look.svelte';
  import Icon from '../parts/Icon.svelte';
  import Notice from '../parts/Notice.svelte';

  setPageGlow(undefined);
</script>

<svelte:head><title>Libraries · {session.name}</title></svelte:head>

<h1>Libraries</h1>
{#if session.sections.length || session.tv.length}
  <ul>
    {#if session.tv.length}<li><a href={href('/live')}><Icon name="radio-tower" size={24} /><span class="clip">Live TV</span><Icon name="chevron-right" /></a></li>{/if}
    {#each session.sections as section (section.key)}
      <li><a href={href(`/library/${section.key}`)}><Icon name={sectionIcon(section.type)} size={24} /><span class="clip">{section.title}</span><Icon name="chevron-right" /></a></li>
    {/each}
  </ul>
{:else}
  <Notice icon="library" title="Add your first library" text="Point SymPlex at a folder with films, shows, music or photos." action="Add a library" href={href('/settings/libraries')} />
{/if}

<style>
  h1 {
    padding: 1.75rem var(--gutter) 1.25rem;
    font-size: var(--text-2xl);
  }

  ul {
    padding: 0 var(--gutter);
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.25rem;
  }

  a {
    display: flex;
    align-items: center;
    gap: 1rem;
    height: 3.75rem;
    padding: 0 1rem;
    margin: 0 -1rem;
    border-radius: var(--round-l);
    font-size: var(--text-l);
    font-weight: 540;
  }

  a:hover {
    background: var(--wash);
  }

  span {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  a :global(svg) {
    color: var(--faint);
  }
</style>
