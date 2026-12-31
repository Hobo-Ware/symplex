<script lang="ts">
  import { glow } from '../lib/look.svelte';
</script>

<div
  class="glow"
  style:--glow-1="#{glow.colors.topLeft}"
  style:--glow-2="#{glow.colors.topRight}"
  style:--glow-3="#{glow.colors.bottomRight}"
  style:--glow-4="#{glow.colors.bottomLeft}"
  style:--strength={glow.strength}
  aria-hidden="true"
></div>

<style>
  .glow {
    --a: light-dark(oklch(from var(--glow-1) 0.87 min(c, 0.06) h), oklch(from var(--glow-1) clamp(0.2, l, 0.4) min(c, 0.1) h));
    --b: light-dark(oklch(from var(--glow-2) 0.88 min(c, 0.06) h), oklch(from var(--glow-2) clamp(0.2, l, 0.38) min(c, 0.1) h));
    --c: light-dark(oklch(from var(--glow-3) 0.9 min(c, 0.05) h), oklch(from var(--glow-3) clamp(0.18, l, 0.32) min(c, 0.09) h));
    --d: light-dark(oklch(from var(--glow-4) 0.89 min(c, 0.05) h), oklch(from var(--glow-4) clamp(0.18, l, 0.34) min(c, 0.09) h));
    position: fixed;
    inset: 0;
    z-index: -1;
    pointer-events: none;
    background:
      radial-gradient(ellipse 85% 75% at 0% 0%, var(--a), transparent 72%),
      radial-gradient(ellipse 85% 75% at 100% 0%, var(--b), transparent 72%),
      radial-gradient(ellipse 80% 65% at 100% 100%, var(--c), transparent 70%),
      radial-gradient(ellipse 80% 65% at 0% 100%, var(--d), transparent 70%), var(--bg);
    opacity: calc(var(--strength) * 0.72);
    transition:
      --glow-1 1.1s var(--ease),
      --glow-2 1.1s var(--ease),
      --glow-3 1.1s var(--ease),
      --glow-4 1.1s var(--ease),
      opacity 1.1s var(--ease);
  }

  .glow::after {
    content: '';
    position: absolute;
    inset: 0;
    opacity: 0.05;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='160' height='160'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='.9' numOctaves='2'/%3E%3CfeColorMatrix values='0 0 0 0 .5 0 0 0 0 .5 0 0 0 0 .5 0 0 0 1 0'/%3E%3C/filter%3E%3Crect width='160' height='160' filter='url(%23n)'/%3E%3C/svg%3E");
  }
</style>
