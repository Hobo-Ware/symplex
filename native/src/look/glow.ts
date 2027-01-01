import type { Colors } from '@web/lib/types';
import { palette } from './palette';

type Rgb = [number, number, number];

const RESTING: Colors = { topLeft: '1c3336', topRight: '1b2733', bottomRight: '141c22', bottomLeft: '1a2c2e' };

const rgb = (hex: string): Rgb => {
  const n = Number.parseInt(hex.replace('#', ''), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
};
const css = (c: Rgb, alpha = 1) => `rgba(${c.map(Math.round).join(', ')}, ${alpha})`;
const mix = (a: Rgb, b: Rgb, part: number) => a.map((v, at) => v + (b[at]! - v) * part) as Rgb;
const light = (c: Rgb) => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];

/** Keeps the hue of a colour and brings its brightness into a range that text stays readable on. */
function settle(c: Rgb, low: number, high: number): Rgb {
  const now = Math.max(1, light(c));
  const wanted = Math.min(high, Math.max(low, now));
  if (wanted <= now) return c.map((v) => (v * wanted) / now) as Rgb;
  return mix(c, [255, 255, 255], (wanted - now) / (255 - now));
}

export type Glow = { base: string; clear: string; fade: (alpha: number) => string; spots: string };

/** One calm page colour taken from the artwork, and four soft lights around it. */
export function glowOf(colors: Colors | undefined): Glow {
  const from = Object.values({ ...RESTING, ...colors }).map(rgb) as [Rgb, Rgb, Rgb, Rgb];
  const middle = from.reduce((sum, c) => sum.map((v, at) => v + c[at]! / 4) as Rgb, [0, 0, 0] as Rgb);
  const ground = rgb(palette.bg);
  const base = mix(ground, settle(middle, 14, 44), 0.34);
  const [topLeft, topRight, bottomRight, bottomLeft] = from.map((c) => settle(c, 26, 78));
  const spot = (c: Rgb, x: number, y: number, alpha: number) => `radial-gradient(ellipse 78% 74% at ${x}% ${y}%, ${css(c, alpha)} 0%, ${css(c, alpha * 0.45)} 38%, ${css(c, 0)} 74%)`;
  const strength = 0.5;
  return {
    base: css(base),
    clear: css(base, 0),
    fade: (alpha) => css(base, alpha),
    spots: [spot(topLeft!, 0, 0, strength), spot(topRight!, 100, 0, strength * 0.8), spot(bottomRight!, 100, 100, strength * 0.9), spot(bottomLeft!, 0, 100, strength)].join(', '),
  };
}

/** A fade that starts and ends softly, so that no line shows where it begins. */
export function softly(direction: string, glow: Glow, from: number, to: number, strongest = 1) {
  const steps = [0, 0.08, 0.22, 0.42, 0.64, 0.83, 0.95, 1];
  const ease = (t: number) => t * t * (3 - 2 * t);
  return `linear-gradient(${direction}, ${steps.map((t) => `${glow.fade(Number(((1 - ease(t)) * strongest).toFixed(3)))} ${(from + (to - from) * t).toFixed(1)}%`).join(', ')})`;
}
