import type { Colors, Item } from './types';
import { withToken } from './api';

const RESTING: Colors = { topLeft: '1c3336', topRight: '1b2733', bottomRight: '141c22', bottomLeft: '1a2c2e' };

export const glow = $state<{ colors: Colors; strength: number }>({ colors: RESTING, strength: 0.7 });

let page: Colors = RESTING;
let pageStrength = 0.7;
let timer: ReturnType<typeof setTimeout> | undefined;

export function setPageGlow(colors: Colors | undefined, strength = 1) {
  page = colors ?? RESTING;
  pageStrength = colors ? strength : 0.7 * strength;
  clearTimeout(timer);
  glow.colors = page;
  glow.strength = pageStrength;
}

export function hoverGlow(item: Item | null) {
  clearTimeout(timer);
  timer = setTimeout(
    () => {
      glow.colors = item?.UltraBlurColors ?? page;
      glow.strength = item?.UltraBlurColors ? 1 : pageStrength;
    },
    item ? 220 : 500,
  );
}

const SIZES = [160, 240, 320, 480, 640, 960, 1280, 1920, 2560];

export function picture(url: string | undefined, width: number, height: number) {
  if (!url) return undefined;
  const ratio = Math.min(2, Math.max(1, window.devicePixelRatio || 1));
  const wanted = width * ratio;
  const w = SIZES.find((s) => s >= wanted) ?? 2560;
  return withToken('/photo/:/transcode', { width: w, height: Math.round((w * height) / width), minSize: 1, upscale: 1, format: 'webp', url });
}

export function imageOf(item: Item, type: string) {
  return item.Image?.find((i) => i.type === type)?.url;
}

export function posterOf(item: Item) {
  if (item.type === 'episode') return item.grandparentThumb ?? item.parentThumb ?? item.thumb;
  return item.thumb ?? item.composite ?? item.parentThumb ?? item.grandparentThumb;
}

export function stillOf(item: Item) {
  if (item.type === 'episode' || item.type === 'clip') return item.thumb ?? item.art ?? item.grandparentArt;
  return item.art ?? item.thumb;
}
