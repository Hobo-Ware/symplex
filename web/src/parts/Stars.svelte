<script lang="ts">
  import { rate } from '../lib/actions.svelte';
  import type { Item } from '../lib/types';
  import Icon from './Icon.svelte';

  let { item }: { item: Item } = $props();

  let aimed = $state(0);
  const stars = $derived((item.userRating ?? 0) / 2);
  const shown = $derived(aimed || stars);
  const stop = $derived(Math.max(1, Math.ceil(stars)));

  function arrows(event: KeyboardEvent, n: number) {
    const target = { ArrowRight: n + 1, ArrowUp: n + 1, ArrowLeft: n - 1, ArrowDown: n - 1, Home: 1, End: 5 }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    const buttons = (event.currentTarget as HTMLElement).parentElement!.children;
    (buttons[Math.min(5, Math.max(1, target)) - 1] as HTMLElement).focus();
  }
</script>

<div class="stars" role="group" aria-label={stars ? `Your rating: ${stars} of 5` : 'Rate this'} onpointerleave={() => (aimed = 0)}>
  {#each [1, 2, 3, 4, 5] as n (n)}
    <button
      class={{ on: shown >= n, half: shown === n - 0.5 }}
      tabindex={n === stop ? 0 : -1}
      onkeydown={(event) => arrows(event, n)}
      aria-label={`${n} of 5`}
      title={stars === n ? 'Remove your rating' : `Rate ${n} of 5`}
      onpointerenter={(event) => event.pointerType === 'mouse' && (aimed = n)}
      onclick={() => {
        aimed = 0;
        rate(item, stars === n ? null : n);
      }}
    >
      <Icon name="star" size={22} fill={shown >= n} />
    </button>
  {/each}
</div>

<style>
  .stars {
    min-width: 0;
    display: flex;
  }

  button {
    flex: 0 1 1.875rem;
    min-width: 0;
    height: 2.75rem;
    display: grid;
    place-items: center;
    color: var(--faint);
    transition:
      color var(--quick),
      scale var(--quick) var(--ease);
  }

  button:active {
    scale: 0.85;
  }

  .on,
  .half {
    color: var(--gold);
  }
</style>
