<script lang="ts">
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  let { icon, title, text, action, run, href }: { icon: string; title: string; text?: string; action?: string; run?: () => void; href?: string } = $props();
</script>

<div class="notice">
  <Icon name={icon} size={36} />
  <h2>{title}</h2>
  {#if text}<p>{text}</p>{/if}
  {#if action}<Button label={action} tone="main" onclick={run} {href} />{/if}
</div>

<style>
  .notice {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    overflow-wrap: anywhere;
    justify-items: center;
    align-content: center;
    gap: 0.75rem;
    min-height: 22rem;
    padding: 2rem var(--gutter);
    text-align: center;
  }

  .notice > :global(svg) {
    color: var(--faint);
  }

  p {
    max-width: 28rem;
    text-wrap: balance;
    margin-bottom: 0.5rem;
    color: var(--soft);
  }
</style>
