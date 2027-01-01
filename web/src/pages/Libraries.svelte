<script lang="ts">
  import { href } from '../lib/router.svelte';
  import { sectionIcon, session } from '../lib/session.svelte';
  import { setPageGlow } from '../lib/look.svelte';
  import Icon from '../parts/Icon.svelte';
  import Notice from '../parts/Notice.svelte';
  import Picture from '../parts/Picture.svelte';

  setPageGlow(undefined);
</script>

<svelte:head><title>Libraries · {session.name}</title></svelte:head>

<h1>Libraries</h1>
{#if session.sections.length || session.tv.length}
  <ul>
    {#if session.tv.length}
      <li><a href={href('/live')}><span class="cover"><Icon name="radio-tower" size={40} /></span><b class="clip"><Icon name="radio-tower" size={18} />Live TV</b></a></li>
    {/if}
    {#each session.sections as section (section.key)}
      <li>
        <a href={href(`/library/${section.key}`)}>
          <span class="cover"><Picture url={section.composite} width={320} height={320} icon={sectionIcon(section.type)} /></span>
          <b class="clip"><Icon name={sectionIcon(section.type)} size={18} />{section.title}</b>
        </a>
      </li>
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
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 9.5rem), 1fr));
    gap: 1.5rem 1rem;
    max-width: 76rem;
    padding: 0 var(--gutter);
  }

  a {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.625rem;
  }

  .cover {
    position: relative;
    display: grid;
    place-items: center;
    aspect-ratio: 1;
    border-radius: var(--round-l);
    background: var(--wash);
    box-shadow: var(--shade);
    color: var(--faint);
    overflow: hidden;
    transition: scale var(--calm) var(--ease);
  }

  a:hover .cover {
    scale: 1.02;
  }

  b {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    font-weight: 560;
  }

  b :global(svg) {
    flex: none;
    color: var(--faint);
  }
</style>
