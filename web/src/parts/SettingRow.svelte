<script lang="ts">
  import type { Setting } from '../lib/types';
  import Switch from './Switch.svelte';

  let { setting, save }: { setting: Setting; save: (id: string, value: string) => Promise<void> } = $props();

  const id = $props.id();
  const options = $derived(
    (setting.enumValues ?? '')
      .split('|')
      .filter(Boolean)
      .map((pair) => {
        const cut = pair.indexOf(':');
        return cut < 0 ? { value: pair, name: pair } : { value: pair.slice(0, cut), name: pair.slice(cut + 1) };
      }),
  );
  const on = $derived(['true', '1'].includes(String(setting.value)));
  const isDefault = $derived(String(setting.value ?? '') === String(setting.default ?? ''));
</script>

<div class={{ row: true, wide: setting.type === 'text' && !options.length }}>
  <div class="words">
    <label for={id}>{setting.label}</label>
    {#if setting.summary}<p>{setting.summary}</p>{/if}
  </div>
  {#if setting.type === 'bool'}
    <Switch {on} label={setting.label} change={(value) => save(setting.id, value ? '1' : '0')} />
  {:else if options.length}
    <select {id} value={String(setting.value)} onchange={(event) => save(setting.id, event.currentTarget.value)}>
      {#each options as option (option.value)}<option value={option.value}>{option.name.charAt(0).toUpperCase() + option.name.slice(1)}</option>{/each}
    </select>
  {:else}
    <input {id} type={setting.saved !== undefined ? 'password' : setting.type === 'text' ? 'text' : 'number'} autocomplete="off" value={String(setting.value ?? '')} placeholder={setting.saved ? 'Saved' : isDefault ? '' : String(setting.default ?? '')} onchange={(event) => save(setting.id, event.currentTarget.value)} />
  {/if}
</div>

<style>
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem 2rem;
    min-height: 4rem;
    padding: 0.875rem 0;
  }

  .row + :global(.row) {
    border-top: 1px solid var(--line);
  }

  .words {
    min-width: 0;
    overflow-wrap: anywhere;
    max-width: 34rem;
  }

  label {
    font-weight: 540;
  }

  p {
    margin-top: 0.125rem;
    font-size: var(--text-s);
    color: var(--faint);
  }

  select,
  input {
    height: var(--control);
    padding: 0 0.875rem;
    border: 0;
    border-radius: var(--round-m);
    outline: 0;
    background: var(--wash);
    box-shadow: inset 0 0 0 1px var(--line);
  }

  select {
    appearance: none;
    max-width: 17rem;
    padding-right: 2.5rem;
    background: linear-gradient(45deg, transparent 50%, var(--faint) 50%) right 1.25rem center / 0.3125rem 0.3125rem no-repeat, linear-gradient(-45deg, transparent 50%, var(--faint) 50%) right 0.9375rem center / 0.3125rem 0.3125rem no-repeat, var(--wash);
    text-overflow: ellipsis;
    cursor: pointer;
  }

  select :global(option) {
    background: var(--raise);
  }

  input[type='number'] {
    width: 7rem;
  }

  input[type='text'],
  input[type='password'] {
    width: min(20rem, 100%);
  }

  select:hover,
  input:hover {
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }

  select:focus,
  input:focus {
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  @media (max-width: 640px) {
    .row:has(input, select) {
      flex-direction: column;
      align-items: stretch;
    }

    select,
    input[type] {
      width: 100%;
      max-width: none;
    }
  }
</style>
