<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import Icon from './Icon.svelte';

  let {
    label,
    value = $bindable(''),
    kind = 'text',
    locked = $bindable(undefined),
    hint,
    placeholder,
    autocomplete,
    rows = 5,
    ...rest
  }: { label: string; value?: string; kind?: 'text' | 'long' | 'number' | 'date' | 'password'; locked?: boolean; hint?: string; placeholder?: string; autocomplete?: HTMLInputAttributes['autocomplete']; rows?: number; [more: string]: unknown } = $props();

  const id = $props.id();
  const touched = () => {
    if (locked !== undefined) locked = true;
  };
</script>

<div class="field">
  <div class="head">
    <label for={id}>{label}</label>
    {#if locked !== undefined}
      <button type="button" class={{ on: locked }} aria-pressed={locked} title={locked ? 'Kept as is when details refresh. Click to unlock.' : 'Updated when details refresh. Click to lock.'} aria-label={locked ? `Unlock ${label}` : `Lock ${label}`} onclick={() => (locked = !locked)}><Icon name={locked ? 'lock' : 'lock-open'} size={14} /></button>
    {/if}
  </div>
  {#if kind === 'long'}
    <textarea {id} bind:value {rows} {placeholder} oninput={touched} {...rest}></textarea>
  {:else}
    <input {id} type={kind} bind:value {placeholder} {autocomplete} oninput={touched} {...rest} />
  {/if}
  {#if hint}<p>{hint}</p>{/if}
</div>

<style>
  .field {
    display: grid;
    gap: 0.375rem;
    min-width: 0;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 1.5rem;
  }

  label {
    font-size: var(--text-s);
    font-weight: 560;
    color: var(--soft);
  }

  .head button {
    width: 1.75rem;
    height: 1.5rem;
    display: grid;
    place-items: center;
    color: var(--faint);
    border-radius: var(--round-s);
  }

  .head button:hover {
    background: var(--wash-strong);
    color: var(--text);
  }

  .head .on {
    color: var(--accent);
  }

  input,
  textarea {
    width: 100%;
    min-height: 2.75rem;
    padding: 0.5rem 0.875rem;
    border: 0;
    border-radius: var(--round-m);
    outline: 0;
    background: var(--wash);
    box-shadow: inset 0 0 0 1px var(--line);
    transition: box-shadow var(--quick);
  }

  textarea {
    resize: vertical;
    line-height: 1.5;
  }

  input:hover,
  textarea:hover {
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }

  input:focus,
  textarea:focus {
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  p {
    font-size: var(--text-s);
    color: var(--faint);
  }
</style>
