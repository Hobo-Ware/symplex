<script lang="ts">
  import { href, route } from '../lib/router.svelte';
  import { sectionIcon, session } from '../lib/session.svelte';
  import Icon from './Icon.svelte';

  const main = [
    { path: '/', label: 'Home', icon: 'house' },
    { path: '/search', label: 'Search', icon: 'search' },
    { path: '/playlists', label: 'Lists', icon: 'list-video' },
  ];

  const here = (path: string) => (path === '/' ? route.path === '/' : route.path === path || route.path.startsWith(`${path}/`));
</script>

{#snippet link(path: string, label: string, icon: string, busy = false)}
  <a href={href(path)} class={{ here: here(path) }} aria-current={here(path) ? 'page' : undefined} title={label}>
    <Icon name={icon} />
    <span class="clip">{label}</span>
    {#if busy}<span class="spin" title="Scanning"><Icon name="refresh-cw" size={14} /></span>{/if}
  </a>
{/snippet}

<nav class="side" aria-label="Main">
  <a class="brand" href={href('/')}><img src="/web/logo.svg" alt="" width="30" height="30" /><span class="name" title={session.name}>{session.name}</span></a>
  <div class="links">
    {#each main as entry}{@render link(entry.path, entry.label, entry.icon)}{/each}
    {#if session.tv.length}{@render link('/live', 'Live TV', 'radio-tower')}{/if}
    <p class="caps">Libraries</p>
    {#each session.sections as section (section.key)}{@render link(`/library/${section.key}`, section.title, sectionIcon(section.type), section.refreshing)}{/each}
  </div>
  <div class="foot">
    {#if session.me?.admin}{@render link('/activity', 'Activity', 'activity')}{/if}
    {@render link('/settings', 'Settings', 'settings')}
  </div>
</nav>

<nav class="tabs" aria-label="Main">
  {#each [...main.slice(0, 2), { path: '/libraries', label: 'Libraries', icon: 'library' }, main[2]!, { path: '/settings', label: 'Settings', icon: 'settings' }] as entry}
    {const on = $derived(here(entry.path) || (entry.path === '/libraries' && /^\/(library|item|album|person|collection|live)(\/|$)/.test(route.path)) || (entry.path === '/playlists' && route.path.startsWith('/playlist/')) || (entry.path === '/settings' && route.path === '/activity'))}
    <a href={href(entry.path)} class={{ here: on }} aria-current={on ? 'page' : undefined} aria-label={entry.label}><Icon name={entry.icon} size={24} /></a>
  {/each}
</nav>

<style>
  .side {
    position: fixed;
    inset: 0 auto 0 0;
    z-index: 20;
    width: var(--side);
    display: flex;
    flex-direction: column;
    padding: 1.25rem 0.75rem calc(var(--player-bar) + 1rem);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    padding: 0 0.625rem 1.25rem;
    font: 680 1.1875rem/1.2 var(--font-title);
    letter-spacing: -0.02em;
  }

  .name {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  .links {
    flex: 1;
    overflow-y: auto;
    scrollbar-width: none;
    display: grid;
    align-content: start;
    gap: 2px;
  }

  .foot {
    display: grid;
    gap: 2px;
    padding-top: 0.75rem;
  }

  p {
    padding: 1.25rem 0.75rem 0.375rem;
  }

  .side a:not(.brand) {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    height: 2.5rem;
    padding: 0 0.75rem;
    border-radius: var(--round-m);
    color: var(--soft);
    font-weight: 500;
    transition:
      background var(--quick),
      color var(--quick);
  }

  .side a:not(.brand):hover {
    background: var(--wash);
    color: var(--text);
  }

  .side a.here:not(.brand) {
    background: var(--wash-strong);
    color: var(--accent);
  }

  .spin {
    margin-left: auto;
    color: var(--faint);
    animation: turn 1.4s linear infinite;
  }

  .tabs {
    display: none;
  }

  @keyframes turn {
    to {
      rotate: 360deg;
    }
  }

  @media (max-width: 860px) {
    .side {
      display: none;
    }

    .tabs {
      position: fixed;
      inset: auto 0 0;
      z-index: 30;
      display: grid;
      grid-auto-flow: column;
      grid-auto-columns: 1fr;
      height: var(--tab-bar);
      padding-bottom: env(safe-area-inset-bottom);
      background: var(--float);
      backdrop-filter: blur(28px) saturate(1.6);
      box-shadow: 0 -1px 0 var(--line);
    }

    .tabs a {
      display: grid;
      place-items: center;
      color: var(--faint);
    }

    .tabs .here {
      color: var(--accent);
    }
  }
</style>
