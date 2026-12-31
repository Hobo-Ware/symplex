<script lang="ts">
  let { on, label, change }: { on: boolean; label: string; change: (value: boolean) => void } = $props();
</script>

<button type="button" role="switch" aria-checked={on} aria-label={label} class={{ on }} onclick={() => change(!on)}><i></i></button>

<style>
  button {
    position: relative;
    flex: none;
    width: 2.75rem;
    height: 1.625rem;
    border-radius: 99rem;
    box-shadow: inset 0 0 0 1.5px var(--line-strong);
    transition:
      box-shadow var(--quick),
      background var(--quick);
  }

  button::after {
    content: '';
    position: absolute;
    inset: -0.625rem -0.25rem;
  }

  i {
    position: absolute;
    top: 0.3125rem;
    left: 0.3125rem;
    width: 1rem;
    height: 1rem;
    border-radius: 50%;
    background: var(--faint);
    transition:
      translate 260ms var(--ease),
      background var(--quick);
  }

  button:hover i {
    background: var(--text);
  }

  .on {
    box-shadow: inset 0 0 0 1.5px var(--accent);
    background: color-mix(in oklch, var(--accent) 12%, transparent);
  }

  .on i,
  .on:hover i {
    translate: 1.125rem 0;
    background: var(--accent);
  }
</style>
