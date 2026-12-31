<script lang="ts" module>
  export type Entry = { label: string; icon?: string; run?: () => void; href?: string; danger?: boolean; on?: boolean; note?: string } | 'line' | { heading: string };
  let serial = 0;
</script>

<script lang="ts">
  import { tick, type Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  let { entries, trigger, align = 'end' }: { entries: Entry[] | (() => Entry[]); trigger: Snippet<[{ open: () => void; id: string }]>; align?: 'start' | 'end' } = $props();

  const id = `menu-${++serial}`;
  let panel: HTMLElement | undefined = $state();
  let anchor: HTMLElement | undefined = $state();
  let shown = $state(false);
  const list = $derived(shown ? (typeof entries === 'function' ? entries() : entries) : []);

  async function open() {
    if (!anchor) return;
    shown = true;
    await tick();
    if (!panel) return;
    panel.showPopover();
    const from = (anchor.firstElementChild ?? anchor).getBoundingClientRect();
    const size = panel.getBoundingClientRect();
    const edge = 8;
    const left = align === 'end' ? from.right - size.width : from.left;
    const below = from.bottom + 6 + size.height < innerHeight - edge || from.top < size.height;
    panel.style.left = `${Math.min(Math.max(edge, left), innerWidth - size.width - edge)}px`;
    panel.style.top = `${Math.max(edge, below ? Math.min(from.bottom + 6, innerHeight - size.height - edge) : from.top - size.height - 6)}px`;
    panel.querySelector<HTMLElement>('[role^=menuitem]')?.focus({ preventScroll: true });
  }

  function keys(event: KeyboardEvent) {
    const items = [...(panel?.querySelectorAll<HTMLElement>('[role^=menuitem]') ?? [])];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const target = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: items.length - 1 }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    event.stopPropagation();
    items[(target + items.length) % items.length]?.focus();
  }
</script>

<span class="anchor" bind:this={anchor}>{@render trigger({ open, id })}</span>

{#if shown}
  <div
    {id}
    class="menu"
    popover="auto"
    role="menu"
    tabindex="-1"
    bind:this={panel}
    onkeydown={keys}
    ontoggle={(event) => {
      if (event.newState === 'closed') {
        shown = false;
        (anchor?.firstElementChild as HTMLElement | null)?.focus?.({ preventScroll: true });
      }
    }}
  >
    <div class="scroller">
    {#each list as entry}
      {#if entry === 'line'}
        <hr />
      {:else if 'heading' in entry}
        <p class="caps">{entry.heading}</p>
      {:else}
        <svelte:element
          this={entry.href ? 'a' : 'button'}
          href={entry.href}
          role={entry.on === undefined ? 'menuitem' : 'menuitemradio'}
          aria-checked={entry.on}
          tabindex="-1"
          class={{ danger: entry.danger, on: entry.on }}
          onclick={() => {
            panel?.hidePopover();
            entry.run?.();
          }}
        >
          {#if entry.icon}<Icon name={entry.icon} size={18} />{/if}
          <span class="words"><span>{entry.label}</span>{#if entry.note}<small>{entry.note}</small>{/if}</span>
          {#if entry.on}<Icon name="check" size={16} />{/if}
        </svelte:element>
      {/if}
    {/each}
    </div>
  </div>
{/if}

<style>
  .anchor {
    max-width: 100%;
    min-width: 0;
    display: inline-flex;
  }

  .menu {
    position: fixed;
    inset: auto;
    margin: 0;
    min-width: 13rem;
    max-width: min(22rem, calc(100vw - 1rem));
    overflow: hidden;
    border: 0;
    border-radius: var(--round-l);
    background: var(--float);
    backdrop-filter: blur(28px) saturate(1.5);
    box-shadow: var(--shade-high);
    color: var(--text);
    opacity: 0;
    translate: 0 -4px;
    transition:
      opacity var(--quick),
      translate var(--quick) var(--ease);
  }

  .scroller {
    max-height: min(32rem, calc(100dvh - 1rem));
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 0.375rem;
    scrollbar-width: thin;
  }

  @supports (animation-timeline: scroll()) {
    .scroller {
      mask-image: linear-gradient(to bottom, transparent, black var(--above), black calc(100% - var(--below)), transparent);
      animation: edges linear both;
      animation-timeline: scroll(self);
    }
  }

  @property --above { syntax: '<length>'; inherits: false; initial-value: 0px; }
  @property --below { syntax: '<length>'; inherits: false; initial-value: 0px; }

  @keyframes edges {
    0% { --above: 0px; --below: 2.5rem; }
    10% { --above: 2.5rem; --below: 2.5rem; }
    90% { --above: 2.5rem; --below: 2.5rem; }
    100% { --above: 2.5rem; --below: 0px; }
  }

  .menu:popover-open {
    opacity: 1;
    translate: 0 0;
  }

  @starting-style {
    .menu:popover-open {
      opacity: 0;
      translate: 0 -4px;
    }
  }

  a,
  button {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    width: 100%;
    min-height: 2.5rem;
    padding: 0.375rem 0.75rem;
    border-radius: var(--round-m);
    text-align: start;
    font-size: var(--text-m);
  }

  .words {
    flex: 1;
    min-width: 0;
    display: grid;
  }

  small {
    color: var(--faint);
    font-size: var(--text-s);
  }

  a:hover,
  button:hover,
  a:focus-visible,
  button:focus-visible {
    background: var(--wash-strong);
    outline: none;
  }

  .danger {
    color: var(--danger);
  }

  .on {
    color: var(--accent);
  }

  hr {
    border: 0;
    height: 1px;
    margin: 0.375rem 0.75rem;
    background: var(--line);
  }

  p {
    padding: 0.625rem 0.75rem 0.25rem;
  }
</style>
