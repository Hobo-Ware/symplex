<script lang="ts">
  import { fly } from 'svelte/transition';
  import { dismiss, toasts } from '../lib/toast.svelte';
  import Button from './Button.svelte';
</script>

<div class="toasts" role="status" aria-live="polite">
  {#each toasts as t (t.id)}
    <div class={['toast', { bad: t.tone === 'bad' }]} transition:fly={{ y: 16, duration: 260 }}>
      <span>{t.text}</span>
      {#if t.undo}
        <Button
          size="s"
          label="Undo"
          onclick={() => {
            t.undo?.();
            dismiss(t.id);
          }}
        />
      {/if}
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    z-index: 90;
    left: calc(var(--side) + (100vw - var(--side)) / 2);
    translate: -50% 0;
    bottom: calc(var(--tab-bar) + var(--player-bar) + 1.25rem);
    display: grid;
    gap: 0.5rem;
    justify-items: center;
    width: max-content;
    max-width: calc(100vw - 2rem);
    pointer-events: none;
  }

  .toast {
    pointer-events: auto;
    display: flex;
    align-items: center;
    gap: 1rem;
    min-height: 3rem;
    padding: 0.5rem 1.125rem;
    border-radius: 99rem;
    background: var(--float);
    backdrop-filter: blur(24px) saturate(1.4);
    box-shadow: var(--shade-high);
    font-weight: 500;
  }

  .bad {
    color: var(--danger);
  }
</style>
