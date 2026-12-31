<script lang="ts" module>
  type Ink = 'light' | 'dark' | 'colour';
  const known = new Map<string, Ink>();

  function readInk(image: HTMLImageElement): Ink {
    const canvas = document.createElement('canvas');
    canvas.width = 48;
    canvas.height = 24;
    const pen = canvas.getContext('2d', { willReadFrequently: true });
    if (!pen) return 'colour';
    pen.drawImage(image, 0, 0, 48, 24);
    const { data } = pen.getImageData(0, 0, 48, 24);
    let weight = 0;
    let light = 0;
    let vivid = 0;
    for (let at = 0; at < data.length; at += 4) {
      const [r = 0, g = 0, b = 0, a = 0] = data.subarray(at, at + 4);
      if (a < 90) continue;
      weight++;
      light += (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
      vivid += (Math.max(r, g, b) - Math.min(r, g, b)) / 255;
    }
    if (!weight || vivid / weight > 0.3) return 'colour';
    if (light / weight > 0.62) return 'light';
    return light / weight < 0.3 ? 'dark' : 'colour';
  }
</script>

<script lang="ts">
  import { picture } from '../lib/look.svelte';

  let { url, title }: { url?: string; title: string } = $props();

  const source = $derived(picture(url, 480, 160)?.replace('format=webp', 'format=png'));
  let ink = $state<Ink>();
  let failed = $state(false);

  function loaded(image: HTMLImageElement) {
    const finish = () => {
      const found = known.get(image.src) ?? readInk(image);
      known.set(image.src, found);
      ink = found;
    };
    if (image.complete && image.naturalWidth) finish();
    else image.addEventListener('load', finish, { once: true });
  }
</script>

<div class="logo">
  {#if source && !failed}
    <h1 class="away">{title}</h1>
    <img {@attach loaded} class={ink ?? 'hidden'} src={source} alt="" draggable="false" onerror={() => (failed = true)} />
  {:else}
    <h1>{title}</h1>
  {/if}
</div>

<style>
  .logo {
    position: relative;
    display: flex;
    align-items: flex-end;
    height: 8.5rem;
    max-width: 25rem;
  }

  img {
    width: 100%;
    height: 100%;
    object-fit: contain;
    object-position: left bottom;
    transition: opacity 240ms;
  }

  .hidden {
    opacity: 0;
  }

  h1:not(.away) {
    font-size: clamp(2.25rem, 1.4rem + 3vw, 3.75rem);
    line-height: 1;
    letter-spacing: -0.035em;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    padding-bottom: 0.08em;
  }

  .dark {
    filter: brightness(0) invert(0.96);
  }

  @media (prefers-color-scheme: light) {
    :global(:root:not([data-theme='dark'])) .light {
      filter: brightness(0) opacity(0.86);
    }

    :global(:root:not([data-theme='dark'])) .dark {
      filter: none;
    }
  }

  :global(:root[data-theme='light']) .light {
    filter: brightness(0) opacity(0.86);
  }

  :global(:root[data-theme='light']) .dark {
    filter: none;
  }

  @media (max-width: 860px) {
    .logo {
      height: 6rem;
      max-width: 17rem;
    }
  }
</style>
