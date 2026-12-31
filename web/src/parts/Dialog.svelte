<script lang="ts">
  import type { Snippet } from 'svelte';
  import Button from './Button.svelte';

  let { title, close, children, footer, wide = false }: { title: string; close: () => void; children: Snippet; footer?: Snippet; wide?: boolean } = $props();

  function show(node: HTMLDialogElement) {
    node.showModal();
    node.focus();
  }
</script>

<dialog
  {@attach show}
  class={{ wide }}
  aria-label={title}
  tabindex="-1"
  onclose={close}
  onclick={(event) => {
    if (event.target === event.currentTarget) event.currentTarget.close();
  }}
>
  <div class="sheet">
    <header>
      <h2>{title}</h2>
      <Button icon="x" label="Close" text={false} tone="bare" onclick={(event) => (event.currentTarget as HTMLElement).closest('dialog')?.close()} />
    </header>
    <div class="body">{@render children()}</div>
    {#if footer}<footer>{@render footer()}</footer>{/if}
  </div>
</dialog>

<style>
  dialog {
    position: fixed;
    inset: 0;
    margin: auto;
    width: min(34rem, calc(100vw - 1.5rem));
    max-height: min(46rem, calc(100dvh - 1.5rem));
    padding: 0;
    border: 0;
    border-radius: var(--round-l);
    background: var(--raise);
    color: var(--text);
    box-shadow: var(--shade-high);
    overflow: hidden;
    outline: none;
    animation: rise var(--calm) var(--ease);
  }

  .wide {
    width: min(62rem, calc(100vw - 1.5rem));
  }

  dialog::backdrop {
    background: oklch(0.1 0.01 230 / 0.6);
    backdrop-filter: blur(6px);
    animation: appear var(--quick);
  }

  .sheet {
    display: flex;
    flex-direction: column;
    max-height: inherit;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 1rem 0.875rem 0.5rem 1.5rem;
  }

  .body {
    overflow-y: auto;
    padding: 0.5rem 1.5rem 1.5rem;
  }

  footer {
    display: flex;
    justify-content: flex-end;
    gap: 0.625rem;
    padding: 0.875rem 1.5rem;
    box-shadow: 0 -1px 0 var(--line);
  }

  @media (max-width: 600px) {
    dialog,
    .wide {
      margin: auto 0 0;
      width: 100vw;
      max-width: none;
      max-height: 90dvh;
      border-radius: var(--round-l) var(--round-l) 0 0;
      padding-bottom: env(safe-area-inset-bottom);
    }
  }

  @keyframes rise {
    from {
      opacity: 0;
      translate: 0 18px;
    }
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
