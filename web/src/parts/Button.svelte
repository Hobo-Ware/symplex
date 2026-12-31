<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  let {
    icon,
    label,
    text = true,
    tone = 'plain',
    size = 'm',
    on = false,
    fill = false,
    href,
    busy = false,
    type = 'button',
    onclick,
    children,
    ...rest
  }: {
    icon?: string;
    label: string;
    text?: boolean;
    tone?: 'plain' | 'main' | 'danger' | 'bare';
    size?: 's' | 'm' | 'l';
    on?: boolean;
    fill?: boolean;
    href?: string;
    busy?: boolean;
    type?: 'button' | 'submit';
    onclick?: (event: MouseEvent) => void;
    children?: Snippet;
    [more: string]: unknown;
  } = $props();

  const iconSize = $derived({ s: 16, m: 18, l: 22 }[size]);
</script>

<svelte:element
  this={href ? 'a' : 'button'}
  role={href ? undefined : 'button'}
  {href}
  type={href ? undefined : type}
  class={['button', tone, size, { on, round: !text, busy }]}
  aria-label={text ? undefined : label}
  aria-busy={busy}
  title={text ? undefined : label}
  onclick={busy ? undefined : onclick}
  {...rest}
>
  {#if icon}<Icon name={icon} size={iconSize} {fill} />{/if}
  {#if text}<span>{label}</span>{/if}
  {@render children?.()}
</svelte:element>

<style>
  .button {
    --height: var(--control);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 0.5rem;
    max-width: 100%;
    height: var(--height);
    padding: 0 1rem;
    border-radius: 99rem;
    font-size: var(--text-m);
    font-weight: 520;
    white-space: nowrap;
    box-shadow: inset 0 0 0 1px var(--line-strong);
    background: transparent;
    transition:
      background var(--quick),
      box-shadow var(--quick),
      color var(--quick),
      scale var(--quick) var(--ease);
  }

  .s {
    --height: 2rem;
    padding: 0 0.75rem;
    font-size: var(--text-s);
  }

  .l {
    --height: 3rem;
    padding: 0 1.5rem;
    font-size: var(--text-l);
  }

  .round {
    width: var(--height);
    padding: 0;
  }

  .main {
    color: var(--accent);
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  .danger {
    color: var(--danger);
    box-shadow: inset 0 0 0 1px color-mix(in oklch, var(--danger) 60%, transparent);
  }

  .bare {
    box-shadow: none;
    color: var(--soft);
  }

  .on {
    color: var(--accent);
    background: var(--wash-strong);
  }

  .busy {
    opacity: 0.55;
    cursor: progress;
  }

  @media (hover: hover) {
    .button:hover {
      background: var(--wash-strong);
      color: var(--text);
      box-shadow: inset 0 0 0 1px var(--text);
    }

    .main:hover {
      color: var(--accent);
      background: color-mix(in oklch, var(--accent) 14%, transparent);
      box-shadow: inset 0 0 0 1.5px var(--accent);
    }

    .danger:hover {
      color: var(--danger);
      box-shadow: inset 0 0 0 1px var(--danger);
    }

    .bare:hover {
      box-shadow: none;
    }
  }

  .button:active {
    scale: 0.96;
  }
</style>
