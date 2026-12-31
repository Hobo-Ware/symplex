<script lang="ts">
  import { get, send } from '../../lib/api';
  import { loadSections, sectionIcon } from '../../lib/session.svelte';
  import { toast } from '../../lib/toast.svelte';
  import type { Section, Setting } from '../../lib/types';
  import Button from '../Button.svelte';
  import Dialog from '../Dialog.svelte';
  import Field from '../Field.svelte';
  import Icon from '../Icon.svelte';
  import SettingRow from '../SettingRow.svelte';

  let { section, close }: { section?: Section; close: () => void } = $props();

  const KINDS = [
    { type: 'movie', name: 'Films', agent: 'tv.plex.agents.movie', scanner: 'Plex Movie', number: 1 },
    { type: 'show', name: 'TV shows', agent: 'tv.plex.agents.series', scanner: 'Plex TV Series', number: 2 },
    { type: 'artist', name: 'Music', agent: 'tv.plex.agents.music', scanner: 'Plex Music', number: 8 },
    { type: 'photo', name: 'Photos', agent: 'com.plexapp.agents.none', scanner: 'Plex Photo Scanner', number: 13 },
  ] as const;

  // svelte-ignore state_referenced_locally
  let kind = $state.raw<(typeof KINDS)[number]>(KINDS.find((k) => k.type === section?.type) ?? KINDS[0]);
  // svelte-ignore state_referenced_locally
  let title = $state(section?.title ?? '');
  // svelte-ignore state_referenced_locally
  let folders = $state<string[]>(section?.Location.map((l) => l.path) ?? []);
  let here = $state('');
  let entries = $state<{ key: string; title: string; path: string }[]>([]);
  let browsing = $state(false);
  let options = $state<Setting[]>([]);
  let failure = $state('');
  let busy = $state(false);

  // svelte-ignore state_referenced_locally
  if (section) get(`/library/sections/${section.key}/prefs`).then((found) => (options = (found.Setting ?? []).filter((s) => !s.hidden))).catch(() => {});

  const parent = $derived(here.replace(/\/+$/, '').split('/').slice(0, -1).join('/') || '/');

  async function browse(path?: string) {
    browsing = true;
    failure = '';
    try {
      const found = await get(path ? `/services/browse/${btoa(unescape(encodeURIComponent(path)))}` : '/services/browse', { includeFiles: 0 });
      entries = (found.Path as typeof entries | undefined) ?? [];
      here = path ?? '';
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  function take(path: string) {
    if (!folders.includes(path)) folders = [...folders, path];
    browsing = false;
  }

  async function saveOption(id: string, value: string) {
    try {
      await send('PUT', `/library/sections/${section!.key}/prefs`, { [id]: value });
      const entry = options.find((o) => o.id === id);
      if (entry) entry.value = value;
    } catch (error) {
      failure = (error as Error).message;
    }
  }

  async function save() {
    if (!folders.length) {
      failure = 'Choose at least one folder first.';
      void browse();
      return;
    }
    busy = true;
    failure = '';
    const name = title.trim() || kind.name;
    const places = folders.map((folder) => `location=${encodeURIComponent(folder)}`).join('&');
    const base = { name, agent: section?.agent ?? kind.agent, scanner: section?.scanner ?? kind.scanner, language: section?.language ?? 'en-US' };
    try {
      if (section) await send('PUT', `/library/sections/${section.key}?${places}`, base);
      else await send('POST', `/library/sections?${places}`, { ...base, type: kind.type });
      await loadSections();
      toast(section ? `Saved ${name}` : `Added ${name}. Titles appear as they are found.`);
      close();
    } catch (error) {
      failure = `${(error as Error).message}. Check that the folder exists and SymPlex may read it.`;
    } finally {
      busy = false;
    }
  }
</script>

<Dialog title={section ? `Edit ${section.title}` : 'Add a library'} {close}>
  {#if !section}
    <div class="kinds" role="radiogroup" aria-label="Kind of library">
      {#each KINDS as entry (entry.type)}
        <button role="radio" aria-checked={kind === entry} class={{ on: kind === entry }} onclick={() => (kind = entry)}><Icon name={sectionIcon(entry.type)} size={26} />{entry.name}</button>
      {/each}
    </div>
  {/if}
  <Field label="Name" bind:value={title} placeholder={kind.name} />
  <div class="folders">
    <span class="label">Folders</span>
    {#each folders as folder (folder)}
      <div class="folder"><Icon name="folder" size={18} /><span>{folder}</span><Button icon="x" label={`Remove ${folder}`} text={false} tone="bare" size="s" onclick={() => (folders = folders.filter((f) => f !== folder))} /></div>
    {/each}
    {#if browsing}
      <div class="browser">
        <div class="path">
          {#if here}<Button icon="arrow-left" label="Up one folder" text={false} tone="bare" size="s" onclick={() => browse(here === '/' ? undefined : parent)} />{/if}
          <span class="clip">{here || 'Choose a place'}</span>
          {#if here}<Button icon="check" label="Use this folder" size="s" tone="main" onclick={() => take(here)} />{/if}
        </div>
        <ul>
          {#each entries as entry (entry.key)}<li><button onclick={() => browse(entry.path)}><Icon name="folder" size={18} /><span class="clip">{entry.title}</span><Icon name="chevron-right" size={16} /></button></li>{:else}<li class="none">No folders in here</li>{/each}
        </ul>
      </div>
    {:else}
      <Button icon="folder-plus" label="Choose a folder" onclick={() => browse()} />
    {/if}
  </div>
  {#if options.length}
    <details>
      <summary>More options</summary>
      {#each options as setting (setting.id)}<SettingRow {setting} save={saveOption} />{/each}
    </details>
  {/if}
  {#if failure}<p role="alert">{failure}</p>{/if}
  {#snippet footer()}
    <Button label="Cancel" onclick={close} />
    <Button icon={section ? 'check' : 'plus'} label={section ? 'Save' : 'Add library'} tone="main" {busy} onclick={save} />
  {/snippet}
</Dialog>

<style>
  .kinds {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 0.5rem;
    margin-bottom: 1.25rem;
  }

  .kinds button {
    display: grid;
    justify-items: center;
    align-content: center;
    gap: 0.5rem;
    height: 5.75rem;
    border-radius: var(--round-l);
    background: var(--wash);
    font-size: var(--text-s);
    font-weight: 540;
    color: var(--soft);
  }

  .kinds button:hover {
    background: var(--wash-strong);
  }

  .kinds .on {
    color: var(--accent);
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  .folders {
    display: grid;
    justify-items: start;
    gap: 0.5rem;
    margin-top: 1.25rem;
  }

  .label {
    font-size: var(--text-s);
    font-weight: 560;
    color: var(--soft);
  }

  .folder {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 0.75rem;
    padding: 0.375rem 0.375rem 0.375rem 0.875rem;
    border-radius: var(--round-m);
    background: var(--wash);
  }

  .folder span {
    flex: 1;
    overflow-wrap: anywhere;
  }

  .browser {
    width: 100%;
    border-radius: var(--round-m);
    background: var(--wash);
    overflow: hidden;
  }

  .path {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-height: 3rem;
    padding: 0.375rem 0.625rem 0.375rem 0.875rem;
    border-bottom: 1px solid var(--line);
    font-weight: 540;
  }

  .path span {
    flex: 1;
  }

  ul {
    height: 14rem;
    overflow-y: auto;
    padding: 0.375rem;
  }

  li button {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    width: 100%;
    height: 2.5rem;
    padding: 0 0.625rem;
    border-radius: var(--round-s);
  }

  li button:hover {
    background: var(--wash-strong);
  }

  li span {
    flex: 1;
    text-align: start;
  }

  .none {
    padding: 1rem;
    color: var(--faint);
  }

  details {
    margin-top: 1.5rem;
  }

  summary {
    font-weight: 560;
    cursor: pointer;
  }

  p {
    margin-top: 1rem;
    color: var(--danger);
  }
</style>
