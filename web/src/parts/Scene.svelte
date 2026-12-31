<script lang="ts">
  import Picture from './Picture.svelte';

  let { url, quiet = false }: { url?: string; quiet?: boolean } = $props();
</script>

{#if url}<div class={['scene', { quiet }]} aria-hidden="true"><Picture {url} width={1600} height={900} eager /></div>{/if}

<style>
  .scene {
    position: absolute;
    inset: 0 0 -4rem 18%;
    z-index: -1;
    mask-image: linear-gradient(to right, transparent, black 52%), linear-gradient(to top, transparent 2%, black 46%);
    mask-composite: intersect;
    animation: arrive 900ms var(--ease);
  }

  :global(:root[data-look='light']) .scene {
    bottom: 0;
  }

  .quiet {
    left: 38%;
    mask-image: linear-gradient(to right, transparent, oklch(0 0 0 / 0.28) 42%, black 92%), linear-gradient(to top, transparent 4%, black 52%);
  }

  .scene :global(.frame) {
    background: none;
  }

  .scene :global(.empty) {
    display: none;
  }

  .scene :global(img) {
    object-position: center 25%;
  }

  @keyframes arrive {
    from {
      opacity: 0;
      scale: 1.025;
    }
  }

  @media (max-width: 860px) {
    .scene,
    .quiet {
      inset: 0 0 32%;
      mask-image: linear-gradient(to top, transparent, black 62%);
    }
  }
</style>
