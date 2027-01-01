<script lang="ts" module>
  type Look = { tone: 'dark' | 'light'; fit?: string };

  const looks = new Map<string, Look>();
  const SAMPLE = 64;
  const SEEN = 40;

  /** Stations draw logos for one background only and often leave wide empty margins, so the tile takes the shade the logo stands out on and zooms in to it. */
  function study(image: HTMLImageElement): Look {
    const canvas = document.createElement('canvas');
    canvas.width = canvas.height = SAMPLE;
    const paper = canvas.getContext('2d', { willReadFrequently: true });
    if (!paper) return { tone: 'dark' };
    paper.drawImage(image, 0, 0, SAMPLE, SAMPLE);
    const { data } = paper.getImageData(0, 0, SAMPLE, SAMPLE);
    let light = 0;
    let weight = 0;
    const box = { left: SAMPLE, right: 0, top: SAMPLE, bottom: 0 };
    for (let n = 0; n < data.length; n += 4) {
      const solid = data[n + 3]! / 255;
      light += solid * (0.2126 * data[n]! + 0.7152 * data[n + 1]! + 0.0722 * data[n + 2]!);
      weight += solid;
      if (data[n + 3]! < SEEN) continue;
      const x = (n / 4) % SAMPLE;
      const y = Math.floor(n / 4 / SAMPLE);
      box.left = Math.min(box.left, x);
      box.right = Math.max(box.right, x + 1);
      box.top = Math.min(box.top, y);
      box.bottom = Math.max(box.bottom, y + 1);
    }
    return { tone: weight && light / weight < 70 ? 'light' : 'dark', fit: fitOf(image, box) };
  }

  function fitOf(image: HTMLImageElement, box: { left: number; right: number; top: number; bottom: number }) {
    if (box.right <= box.left) return;
    const [wide, high] = [image.clientWidth, image.clientHeight];
    const drawn = Math.min(wide / image.naturalWidth, high / image.naturalHeight);
    const [w, h] = [(image.naturalWidth * drawn) / SAMPLE, (image.naturalHeight * drawn) / SAMPLE];
    const scale = Math.min(6, wide / ((box.right - box.left) * w), high / ((box.bottom - box.top) * h));
    if (scale < 1.08) return;
    const x = ((box.left + box.right) / 2 - SAMPLE / 2) * w;
    const y = ((box.top + box.bottom) / 2 - SAMPLE / 2) * h;
    return `scale(${scale}) translate(${-x}px, ${-y}px)`;
  }
</script>

<script lang="ts">
  import { picture } from '../../lib/look.svelte';

  let { url, name, width = 64, height = 40 }: { url?: string; name: string; width?: number; height?: number } = $props();

  const source = $derived(url ? picture(url, width * 3, height * 3)?.replace('minSize=1&upscale=1', 'minSize=0&upscale=0') : undefined);
  let failed = $state<string>();
  let read = $state(0);
  const seen = $derived(read >= 0 && source ? looks.get(source) : undefined);

  function look(image: HTMLImageElement) {
    if (!source || looks.has(source)) return;
    looks.set(source, study(image));
    read++;
  }
</script>

<span class={['logo', seen?.tone ?? 'dark']} style:width="{width / 16}rem" style:height="{height / 16}rem">
  {#if source && failed !== source}
    <img src={source} style:transform={seen?.fit} alt="" loading="lazy" decoding="async" draggable="false" onload={(event) => look(event.currentTarget as HTMLImageElement)} onerror={() => (failed = source)} />
  {:else}<b>{name}</b>{/if}
</span>

<style>
  .logo {
    flex: none;
    display: grid;
    place-items: center;
    padding: 0.3125rem;
    border-radius: var(--round-s);
    background: oklch(0.27 0.012 230);
    color: white;
    overflow: hidden;
  }

  .light {
    background: oklch(0.95 0.004 230);
    color: oklch(0.2 0.01 230);
  }

  img {
    width: 100%;
    height: 100%;
    min-height: 0;
    object-fit: contain;
  }

  b {
    font: 620 0.6875rem/1.1 var(--font-title);
    text-align: center;
    text-wrap: balance;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
</style>
