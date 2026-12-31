<script lang="ts">
  import { untrack, type Snippet } from 'svelte';
  import { href, stripMemory } from '../lib/router.svelte';
  import Icon from './Icon.svelte';

  let { title, more, look = 'poster', children }: { title: string; more?: string; look?: 'poster' | 'still' | 'square' | 'face'; children: Snippet } = $props();

  let strip: HTMLElement | undefined = $state();
  let atStart = $state(true);
  let atEnd = $state(true);
  const memory = stripMemory(untrack(() => title));
  let wanted = memory.left;

  function measure() {
    if (!strip) return;
    if (wanted && strip.scrollWidth - strip.clientWidth >= wanted) {
      strip.scrollLeft = wanted;
      wanted = 0;
    }
    atStart = strip.scrollLeft < 8;
    atEnd = strip.scrollLeft + strip.clientWidth > strip.scrollWidth - 8;
  }

  function watch(node: HTMLElement) {
    const observer = new ResizeObserver(measure);
    observer.observe(node);
    const contents = new MutationObserver(measure);
    contents.observe(node, { childList: true });
    return () => {
      observer.disconnect();
      contents.disconnect();
    };
  }

  function scrolled() {
    if (!strip) return;
    measure();
    if (!wanted) memory.keep(strip.scrollLeft);
  }

  function arrows(event: KeyboardEvent) {
    const by = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    const card = [...(strip?.children ?? [])].find((child) => child.contains(document.activeElement));
    const next = by && (by > 0 ? card?.nextElementSibling : card?.previousElementSibling);
    if (!next) return;
    event.preventDefault();
    const target = next.matches('a, button') ? next : next.querySelector('a, button');
    (target as HTMLElement | null)?.focus();
  }

  function move(direction: number) {
    strip?.scrollBy({ left: direction * strip.clientWidth * 0.85, behavior: 'smooth' });
  }
</script>

<section class={look}>
  <header>
    <h2>
      {#if more}<a href={href(more)}>{title}<Icon name="chevron-right" size={20} /></a>{:else}{title}{/if}
    </h2>
    <div class={['arrows', { needed: !atStart || !atEnd }]}>
      <button aria-label={`Earlier in ${title}`} title="Back" class={{ spent: atStart }} onclick={() => move(-1)}><Icon name="chevron-left" /></button>
      <button aria-label={`Later in ${title}`} title="Forward" class={{ spent: atEnd }} onclick={() => move(1)}><Icon name="chevron-right" /></button>
    </div>
  </header>
  <div class={['strip', { 'fade-start': !atStart, 'fade-end': !atEnd }]} bind:this={strip} {@attach watch} onscroll={scrolled} onkeydown={arrows} role="presentation">{@render children()}</div>
</section>

<style>
  section {
    --card: clamp(7.75rem, 5.5rem + 6.2vw, 11.5rem);
    min-width: 0;
  }

  .still {
    --card: clamp(14rem, 9rem + 12vw, 20rem);
  }

  .square {
    --card: clamp(8.5rem, 6rem + 6.4vw, 12rem);
  }

  .face {
    --card: clamp(5.5rem, 4rem + 3.6vw, 7.5rem);
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    min-height: 2.5rem;
    padding: 0 var(--gutter);
    margin-bottom: 0.625rem;
  }

  h2 a {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
  }

  h2 :global(svg) {
    color: var(--faint);
    translate: 0 1px;
    transition: translate var(--quick) var(--ease);
  }

  h2 a:hover :global(svg) {
    translate: 4px 1px;
    color: var(--text);
  }

  .arrows {
    display: none;
    gap: 0.25rem;
  }

  .arrows button {
    width: 2.25rem;
    height: 2.25rem;
    display: grid;
    place-items: center;
    border-radius: 50%;
    color: var(--soft);
    transition:
      opacity var(--quick),
      background var(--quick);
  }

  .arrows button:hover {
    background: var(--wash-strong);
    color: var(--text);
  }

  .arrows .spent {
    opacity: 0.28;
  }

  @media (hover: hover) {
    .arrows.needed {
      display: flex;
    }
  }

  .strip {
    --from: 0px;
    --to: 0px;
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: var(--card);
    gap: clamp(0.75rem, 0.5rem + 0.7vw, 1.25rem);
    overflow-x: auto;
    overscroll-behavior-x: contain;
    scroll-snap-type: x proximity;
    scroll-padding-inline: var(--gutter);
    padding: 0.5rem var(--gutter) 0.75rem;
    margin-block: -0.5rem 0;
    scrollbar-width: none;
    mask-image: linear-gradient(to right, transparent, black var(--from), black calc(100% - var(--to)), transparent);
  }

  .fade-start {
    --from: calc(var(--gutter) * 0.9);
  }

  .fade-end {
    --to: calc(var(--gutter) * 0.9);
  }

  .strip > :global(*) {
    scroll-snap-align: start;
  }
</style>
