<script lang="ts">
  import { get, identity, send, setToken } from '../lib/api';
  import { ago } from '../lib/format';
  import { setPageGlow } from '../lib/look.svelte';
  import { go, href } from '../lib/router.svelte';
  import { loadSections, sectionIcon, session, start } from '../lib/session.svelte';
  import { isUseful } from '../lib/settings';
  import { setTheme, theme, type Theme } from '../lib/theme';
  import { report, toast } from '../lib/toast.svelte';
  import type { Section, Setting } from '../lib/types';
  import Button from '../parts/Button.svelte';
  import ConnectTv from '../parts/ConnectTv.svelte';
  import Dialog from '../parts/Dialog.svelte';
  import Icon from '../parts/Icon.svelte';
  import Menu from '../parts/Menu.svelte';
  import Notice from '../parts/Notice.svelte';
  import Outside from '../parts/Outside.svelte';
  import SettingRow from '../parts/SettingRow.svelte';
  import Trakt from '../parts/Trakt.svelte';
  import TvSettings from '../parts/tv/TvSettings.svelte';
  import Switch from '../parts/Switch.svelte';
  import LibraryForm from '../parts/panels/LibraryForm.svelte';
  import Users from '../parts/Users.svelte';

  let { group }: { group?: string } = $props();

  type Page = { id: string; label: string; icon: string; groups?: string[]; admin?: boolean };
  const PAGES: Page[] = [
    { id: 'you', label: 'You', icon: 'user' },
    { id: 'connect', label: 'Connect a TV', icon: 'tv' },
    { id: 'general', label: 'General', icon: 'server', groups: ['general'], admin: true },
    { id: 'libraries', label: 'Libraries', icon: 'library', groups: ['library'], admin: true },
    { id: 'users', label: 'People', icon: 'users', admin: true },
    { id: 'playback', label: 'Playback', icon: 'gauge', groups: ['transcoder', 'extras'], admin: true },
    { id: 'tv', label: 'Live TV', icon: 'radio-tower', admin: true },
    { id: 'network', label: 'Network', icon: 'network', groups: ['network', 'dlna'], admin: true },
    { id: 'upkeep', label: 'Upkeep', icon: 'wrench', groups: ['butler'], admin: true },
    { id: 'services', label: 'Services', icon: 'link', groups: ['symplex'], admin: true },
  ];
  const TITLES: Record<string, string> = { transcoder: 'Conversion', extras: 'Before the film', dlna: 'Older TVs (DLNA)', network: 'Connections' };

  const pages = $derived(PAGES.filter((p) => !p.admin || session.me?.admin));
  const page = $derived(pages.find((p) => p.id === group));
  const shownPage = $derived(page ?? pages[0]!);

  let settings = $state<Setting[] | null>(null);
  let failure = $state('');
  let advanced = $state(localStorage.getItem('advanced') === '1');
  let look = $state<Theme>(theme());
  let editing = $state<Section | 'new' | null>(null);
  let removing = $state<Section | null>(null);

  setPageGlow(undefined);

  async function load() {
    failure = '';
    try {
      settings = (await get('/:/prefs')).Setting ?? [];
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  $effect(() => {
    if (session.me?.admin) void load();
  });

  const parts = $derived(
    (shownPage.groups ?? [])
      .map((name) => ({ name, all: (settings ?? []).filter((s) => s.group === name && !s.hidden && isUseful(s.id)) }))
      .map(({ name, all }) => ({ name, list: all.filter((s) => advanced || !s.advanced), more: all.some((s) => s.advanced) }))
      .filter((part) => part.list.length || part.more),
  );
  const hasMore = $derived(parts.some((part) => part.more));

  async function save(id: string, value: string) {
    const setting = settings?.find((s) => s.id === id);
    if (!setting) return;
    const old = setting.value;
    setting.value = value;
    if ('saved' in setting) setting.saved = value !== '';
    try {
      await send('PUT', '/:/prefs', { [id]: value });
      if (id === 'FriendlyName') session.name = value || session.name;
    } catch (error) {
      setting.value = old;
      report(error);
    }
  }

  async function scan(section: Section) {
    try {
      await send('POST', `/library/sections/${section.key}/refresh`);
      toast(`Looking for new files in ${section.title}`);
    } catch (error) {
      report(error);
    }
  }

  async function emptyTrash(section: Section) {
    try {
      await send('PUT', `/library/sections/${section.key}/emptyTrash`);
      toast(`Removed missing titles from ${section.title}`);
    } catch (error) {
      report(error);
    }
  }

  async function remove(section: Section) {
    try {
      await send('DELETE', `/library/sections/${section.key}`);
      await loadSections();
      toast(`Removed ${section.title}. Your files are untouched.`);
      removing = null;
    } catch (error) {
      report(error);
    }
  }

  async function runUpkeep() {
    try {
      await send('POST', '/butler');
      toast('Upkeep started');
    } catch (error) {
      report(error);
    }
  }

  async function signOut() {
    await send('POST', '/symplex/sign-out').catch(() => {});
    setToken('');
    go('/');
    void start();
  }
</script>

<svelte:head><title>Settings · {session.name}</title></svelte:head>

<div class={{ settings: true, inside: !!page }}>
  <nav aria-label="Settings">
    <h1>Settings</h1>
    {#each pages as entry (entry.id)}
      <a href={href(`/settings/${entry.id}`)} class={{ here: entry === shownPage }} aria-current={entry === shownPage ? 'page' : undefined}><Icon name={entry.icon} />{entry.label}<span class="next"><Icon name="chevron-right" size={18} /></span></a>
    {/each}
    {#if session.me?.admin}<a class="phone" href={href('/activity')}><Icon name="activity" />Activity<span class="next"><Icon name="chevron-right" size={18} /></span></a>{/if}
  </nav>

  <div class="page">
    <header>
      <a class="up" href={href('/settings')} aria-label="All settings"><Icon name="arrow-left" /></a>
      <h2>{shownPage.label}</h2>
      {#if hasMore}
        <label class="more">Show advanced<Switch on={advanced} label="Show advanced" change={(value) => { advanced = value; localStorage.setItem('advanced', value ? '1' : '0'); }} /></label>
      {/if}
    </header>

    {#if shownPage.id === 'you'}
      <section>
        <div class="line">
          <div><b>Look</b><p>Follow your system, or pick one.</p></div>
          <div class="choice" role="radiogroup" aria-label="Look">
            {#each [['auto', 'System', 'monitor'], ['light', 'Light', 'sun'], ['dark', 'Dark', 'moon']] as const as [value, label, icon] (value)}
              <button role="radio" aria-checked={look === value} class={{ on: look === value }} onclick={() => { look = value; setTheme(value); }}><Icon name={icon} size={16} />{label}</button>
            {/each}
          </div>
        </div>
        <div class="line">
          <div><b>{session.me?.name}</b><p>{session.me?.admin ? 'Owner of this server' : 'Signed in on this device'}</p></div>
          {#if identity.token}<Button icon="log-out" label="Sign out" onclick={signOut} />{/if}
        </div>
        <Trakt />
        <div class="line"><div><b>{session.name}</b><p class="numbers">SymPlex, server version {session.version}</p></div></div>
      </section>
    {:else if shownPage.id === 'connect'}
      <ConnectTv />
    {:else if shownPage.id === 'users'}
      <Users />
    {:else if shownPage.id === 'tv'}
      <TvSettings />
    {:else}
      {#if shownPage.id === 'libraries'}
        <section>
          {#each session.sections as section (section.key)}
            <div class="line library">
              <Icon name={sectionIcon(section.type)} size={24} />
              <div class="grow"><b>{section.title}</b><p class="clip" title={section.Location.map((l) => l.path).join('\n')}>{section.Location.map((l) => l.path).join(', ')}</p></div>
              <span class="when">{section.refreshing ? 'Scanning now' : section.scannedAt ? `Scanned ${ago(section.scannedAt)}` : ''}</span>
              <Menu
                entries={[
                  { label: 'Edit', icon: 'pencil', run: () => (editing = section) },
                  { label: 'Look for new files', icon: 'refresh-cw', run: () => scan(section) },
                  { label: 'Remove missing titles', icon: 'eye-off', run: () => emptyTrash(section) },
                  'line',
                  { label: 'Remove library', icon: 'trash-2', danger: true, run: () => (removing = section) },
                ]}
              >
                {#snippet trigger({ open })}<Button icon="ellipsis" label={`More for ${section.title}`} text={false} tone="bare" onclick={open} />{/snippet}
              </Menu>
            </div>
          {/each}
          <div class="add"><Button icon="plus" label="Add a library" tone="main" onclick={() => (editing = 'new')} /></div>
        </section>
      {/if}
      {#if failure}
        <Notice icon="circle-alert" title="Settings did not load" text={failure} action="Try again" run={load} />
      {:else if settings === null}
        {#each { length: 5 } as _}<div class="bone"></div>{/each}
      {:else}
        {#if shownPage.id === 'network'}<Outside {settings} {save} />{/if}
        {#each parts as part (part.name)}
          <section>
            {#if parts.length > 1 || shownPage.id === 'libraries'}<h3>{part.name === 'library' ? 'Scanning and history' : (TITLES[part.name] ?? shownPage.label)}</h3>{/if}
            {#each part.list as setting (setting.id)}<SettingRow {setting} {save} />{/each}
          </section>
        {/each}
        {#if shownPage.id === 'upkeep'}<div class="add"><Button icon="play" label="Run upkeep now" onclick={runUpkeep} /></div>{/if}
      {/if}
    {/if}
  </div>
</div>

{#if editing}<LibraryForm section={editing === 'new' ? undefined : editing} close={() => (editing = null)} />{/if}
{#if removing}
  <Dialog title={`Remove ${removing.title}?`} close={() => (removing = null)}>
    <p>Watch history, ratings and edits of this library are removed. Your files stay on disk.</p>
    {#snippet footer()}<Button label="Keep" onclick={() => (removing = null)} /><Button icon="trash-2" label="Remove library" tone="danger" onclick={() => remove(removing!)} />{/snippet}
  </Dialog>
{/if}

<style>
  .settings {
    display: grid;
    grid-template-columns: 13.5rem minmax(0, 46rem);
    gap: clamp(1.5rem, 4vw, 4rem);
    padding: 1.75rem var(--gutter);
  }

  h1 {
    font-size: var(--text-2xl);
    margin-bottom: 1.25rem;
  }

  nav {
    position: sticky;
    top: 1.75rem;
    align-self: start;
    display: grid;
    gap: 2px;
  }

  nav a {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    height: 2.625rem;
    padding: 0 0.75rem;
    margin: 0 -0.75rem;
    border-radius: var(--round-m);
    font-weight: 520;
    color: var(--soft);
  }

  nav a:hover {
    background: var(--wash);
    color: var(--text);
  }

  @media (min-width: 861px) {
    nav .phone {
      display: none;
    }
  }

  nav .here {
    color: var(--accent);
    background: var(--wash-strong);
  }

  .next,
  .up {
    display: none;
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.75rem;
    min-height: 3rem;
    margin-bottom: 0.5rem;
  }

  h2 {
    flex: 1;
  }

  h3 {
    margin-bottom: 0.25rem;
    font-size: var(--text-l);
  }

  .more {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    font-size: var(--text-s);
    color: var(--soft);
  }

  section + section {
    margin-top: 2.5rem;
  }

  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 1.25rem;
    min-height: 4rem;
    padding: 0.875rem 0;
  }

  .line + .line {
    border-top: 1px solid var(--line);
  }

  .library {
    flex-wrap: nowrap;
  }

  .library > :global(svg) {
    color: var(--faint);
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  b {
    font-weight: 560;
  }

  .line p,
  .when {
    font-size: var(--text-s);
    color: var(--faint);
  }

  .when {
    white-space: nowrap;
  }

  .add {
    margin-top: 1.25rem;
  }

  .choice {
    display: flex;
    flex-wrap: wrap;
    gap: 0.25rem;
  }

  .choice button {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    height: 2.25rem;
    padding: 0 0.875rem;
    border-radius: 99rem;
    color: var(--soft);
    font-weight: 540;
  }

  .choice button:hover {
    background: var(--wash);
  }

  .choice .on {
    color: var(--accent);
    background: var(--wash-strong);
  }

  .bone {
    height: 3.5rem;
    margin-top: 0.75rem;
  }

  @media (max-width: 860px) {
    .settings {
      display: block;
    }

    .settings:not(.inside) .page,
    .inside nav {
      display: none;
    }

    nav a {
      height: 3.5rem;
      font-size: var(--text-l);
    }

    nav .here {
      color: var(--soft);
      background: none;
    }

    .next {
      display: block;
      margin-left: auto;
      color: var(--faint);
    }

    .up {
      display: grid;
      place-items: center;
      width: 2.5rem;
      height: 2.5rem;
      margin-left: -0.625rem;
    }

    .when {
      display: none;
    }
  }
</style>
