<script lang="ts" generics="T">
  import { untrack, type Snippet } from 'svelte';

  let {
    total,
    at,
    ratio,
    card,
    want,
    column,
    row,
  }: { total: number; at: (index: number) => T | undefined; ratio: number; card: Snippet<[T]>; want: (from: number, to: number) => void; column: number; row?: (scrollTo: (index: number) => void) => void } = $props();

  const WORDS = 58;
  let grid: HTMLElement | undefined = $state();
  let width = $state(0);
  let top = $state(0);
  let view = $state(innerHeight);

  const gap = $derived(width < 600 ? 12 : 20);
  const columns = $derived(Math.max(2, Math.floor((width + gap) / (Math.min(column, (width - gap * 2) / 3) + gap))));
  const size = $derived((width - gap * (columns - 1)) / columns);
  const step = $derived(size / ratio + WORDS + gap);
  const rows = $derived(Math.ceil(total / columns));
  const first = $derived(Math.max(0, Math.floor((top - view * 0.6) / step)));
  const last = $derived(Math.min(rows, Math.ceil((top + view * 1.6) / step)));
  const cells = $derived(Array.from({ length: Math.max(0, Math.min(total, last * columns) - first * columns) }, (_, n) => first * columns + n));

  function measure() {
    if (!grid) return;
    top = -grid.getBoundingClientRect().top;
    view = innerHeight;
  }

  $effect(() => {
    measure();
    let waiting = false;
    const onscroll = () => {
      if (waiting) return;
      waiting = true;
      requestAnimationFrame(() => {
        waiting = false;
        measure();
      });
    };
    addEventListener('scroll', onscroll, { passive: true });
    addEventListener('resize', onscroll);
    return () => {
      removeEventListener('scroll', onscroll);
      removeEventListener('resize', onscroll);
    };
  });

  $effect(() => {
    const from = first * columns;
    const to = Math.min(total, last * columns);
    if (width && to > from) untrack(() => want(from, to));
  });

  $effect(() => {
    row?.((index) => {
      if (!grid) return;
      window.scrollTo({ top: grid.getBoundingClientRect().top + scrollY + Math.floor(index / columns) * step - 150 });
    });
  });
</script>

<div class="grid" bind:this={grid} bind:clientWidth={width} style:height="{Math.max(0, rows * step - gap)}px" role="list">
  {#if width}
    {#each cells as index (index)}
      {const entry = $derived(at(index))}
      <div class="cell" role="listitem" style:width="{size}px" style:transform="translate({(index % columns) * (size + gap)}px, {Math.floor(index / columns) * step}px)">
        {#if entry}{@render card(entry)}{:else}<div class="bone" style:aspect-ratio={ratio}></div>{/if}
      </div>
    {/each}
  {/if}
</div>

<style>
  .grid {
    position: relative;
    margin: 0 var(--gutter);
  }

  .cell {
    position: absolute;
    left: 0;
    top: 0;
  }
</style>
