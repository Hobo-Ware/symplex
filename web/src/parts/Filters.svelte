<script lang="ts">
  import { get } from '../lib/api';
  import type { Directory, FieldFilter } from '../lib/types';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';

  let { filters, active, type, setFilter, close }: { filters: FieldFilter[]; active: [string, string][]; type: { key: string }; setFilter: (key: string, value: string | null, name?: string) => void; close: () => void } = $props();

  const ORDER = ['unwatched', 'unplayed', 'inProgress', 'hdr', 'dovi', 'hdr10plus', 'atmos'];
  const place = (f: FieldFilter) => (ORDER.indexOf(f.filter) + 1 || 99);
  const switches = $derived(filters.filter((f) => f.filterType === 'boolean').sort((a, b) => place(a) - place(b)));
  const fields = $derived(filters.filter((f) => f.filterType !== 'boolean'));
  const values = $derived(new Map(active));

  let chosen = $state('');
  let choices = $state<Directory[] | null>(null);
  let failure = $state('');
  let find = $state('');
  const field = $derived(fields.find((f) => f.filter === chosen) ?? fields[0]);
  const shown = $derived((choices ?? []).filter((c) => c.title.toLowerCase().includes(find.trim().toLowerCase())).slice(0, 300));

  $effect(() => {
    if (!field) return;
    const stop = new AbortController();
    choices = null;
    failure = '';
    find = '';
    get(field.key, { type: type.key }, stop.signal)
      .then((found) => (choices = found.Directory ?? []))
      .catch((error) => {
        if (!stop.signal.aborted) failure = error.message;
      });
    return () => stop.abort();
  });

  const picked = $derived(new Set((values.get(field?.filter ?? '') ?? '').split(',').filter(Boolean)));

  function toggle(choice: Directory) {
    if (!field) return;
    const next = new Set(picked);
    const key = decodeURIComponent(choice.key);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    const titles = [...next].map((k) => choices?.find((c) => decodeURIComponent(c.key) === k)?.title ?? k);
    setFilter(field.filter, [...next].join(',') || null, titles.join(' or '));
  }
</script>

<Dialog title="Filter" {close} wide>
  {#if switches.length}
    <div class="switches">
      {#each switches as entry (entry.filter)}
        <button class={{ on: values.has(entry.filter) }} aria-pressed={values.has(entry.filter)} onclick={() => setFilter(entry.filter, values.has(entry.filter) ? null : '1')}>{entry.filter === 'dovi' ? 'Dolby Vision' : entry.title}</button>
      {/each}
    </div>
  {/if}
  <div class="panes">
    <div class="fields" role="tablist" aria-label="Filter by">
      {#each fields as entry (entry.filter)}
        <button role="tab" aria-selected={entry === field} class={{ on: entry === field }} onclick={() => (chosen = entry.filter)}>
          <span class="clip">{entry.title}</span>
          {#if values.has(entry.filter)}<i aria-label="In use"></i>{/if}
        </button>
      {/each}
    </div>
    <div class="values">
      <label class="find"><Icon name="search" size={16} /><span class="away">Find</span><input type="search" placeholder={`Find in ${field?.title.toLowerCase() ?? ''}`} bind:value={find} /></label>
      <div class="list">
        {#if failure}
          <p>{failure}</p>
        {:else if choices === null}
          {#each { length: 8 } as _}<div class="bone"></div>{/each}
        {:else}
          {#each shown as choice (choice.key)}
            {const on = $derived(picked.has(decodeURIComponent(choice.key)))}
            <button role="checkbox" aria-checked={on} class={{ on }} onclick={() => toggle(choice)}><Icon name={on ? 'circle-check' : 'circle'} size={18} /><span class="clip">{choice.title}</span></button>
          {:else}
            <p>{find ? 'Nothing found' : 'No choices in this library'}</p>
          {/each}
        {/if}
      </div>
    </div>
  </div>
</Dialog>

<style>
  .switches {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    margin-bottom: 1.25rem;
  }

  .switches button {
    height: 2.25rem;
    padding: 0 0.875rem;
    border-radius: 99rem;
    font-size: var(--text-s);
    font-weight: 540;
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }

  .switches button:hover {
    background: var(--wash);
  }

  .switches .on {
    color: var(--accent);
    background: var(--wash-strong);
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .panes {
    display: grid;
    grid-template-columns: 12.5rem 1fr;
    gap: 1.5rem;
    height: min(27rem, 58dvh);
  }

  .fields,
  .list {
    overflow-y: auto;
    display: grid;
    align-content: start;
    gap: 2px;
  }

  .fields button,
  .list button {
    display: flex;
    align-items: center;
    gap: 0.625rem;
    min-height: 2.375rem;
    padding: 0 0.75rem;
    border-radius: var(--round-m);
    text-align: start;
    color: var(--soft);
    min-width: 0;
  }

  .fields button {
    justify-content: space-between;
    font-weight: 520;
  }

  .fields button:hover,
  .list button:hover {
    background: var(--wash);
  }

  .fields .on {
    background: var(--wash-strong);
    color: var(--text);
  }

  .list .on {
    color: var(--accent);
  }

  i {
    width: 0.4375rem;
    height: 0.4375rem;
    border-radius: 50%;
    background: var(--accent);
  }

  .values {
    display: grid;
    grid-template-rows: auto 1fr;
    gap: 0.625rem;
    min-width: 0;
    min-height: 0;
  }

  .list {
    grid-template-columns: repeat(auto-fill, minmax(min(12rem, 100%), 1fr));
  }

  .list .bone {
    height: 2.375rem;
  }

  .find {
    display: flex;
    align-items: center;
    gap: 0.625rem;
    height: 2.5rem;
    padding: 0 0.875rem;
    border-radius: 99rem;
    background: var(--wash);
    color: var(--faint);
  }

  .find:focus-within {
    box-shadow: 0 0 0 1.5px var(--accent);
  }

  input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: none;
    color: var(--text);
  }

  @media (max-width: 640px) {
    .panes {
      grid-template-columns: 1fr;
      grid-template-rows: auto 1fr;
      gap: 0.75rem;
    }

    .fields {
      grid-auto-flow: column;
      grid-auto-columns: max-content;
      overflow-x: auto;
      scrollbar-width: none;
    }

    .list {
      grid-template-columns: 1fr 1fr;
    }
  }
</style>
