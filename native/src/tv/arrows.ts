import { focus, scrollers, usable } from './focus';
import { shifts } from './shifts';

type Side = 'left' | 'right';

const SIZE = 84;
const RESTS = 120;
const MOVES = 420;
/** Widths on a 1920 page: the closed side rail, where cards start, and how near an end counts. */
const RAIL = 140;
const STARTS = 212;
const NEAR = 240;

let paging = false;
let waits: ReturnType<typeof setTimeout> | undefined;
let at = { x: 0, y: 0 };
const made: Partial<Record<Side, HTMLElement>> = {};

export const isPaging = () => paging;

const scale = () => window.innerWidth / 1920;

function button(side: Side) {
  const found = made[side];
  if (found) return found;
  const node = document.createElement('div');
  node.setAttribute('data-tvarrow', side);
  const size = Math.round(SIZE * scale());
  node.style.cssText = `position:fixed;z-index:8;display:none;align-items:center;justify-content:center;width:${size}px;height:${size}px;box-sizing:border-box;border:3px solid rgba(240,244,244,0.8);border-radius:50%;box-shadow:0 0 18px rgba(0,0,0,0.7),inset 0 0 14px rgba(0,0,0,0.55)`;
  node.innerHTML = `<svg width="${size / 2}" height="${size / 2}" viewBox="0 0 24 24" fill="none" stroke="#f0f4f4" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" style="filter:drop-shadow(0 0 3px #000)"><path d="${side === 'left' ? 'M15 18l-6-6 6-6' : 'M9 18l6-6-6-6'}"/></svg>`;
  return (made[side] = document.body.appendChild(node));
}

const faint = (node: HTMLElement) => {
  let opacity = 1;
  for (let one: HTMLElement | null = node; one && one !== document.body; one = one.parentElement) opacity *= Number(getComputedStyle(one).opacity);
  return opacity < 0.5;
};

function trackOf(card: HTMLElement) {
  for (let one = card.parentElement; one; one = one.parentElement)
    if ((shifts.has(one) || (one.parentElement && scrollers.has(one.parentElement))) && getComputedStyle(one).flexDirection.startsWith('row')) return one;
  return null;
}

function rowAt(y: number) {
  for (const card of document.querySelectorAll<HTMLElement>('[data-tvf]')) {
    const box = card.getBoundingClientRect();
    if (y < box.top || y > box.bottom || box.right <= 0 || box.left >= window.innerWidth || !usable(card) || faint(card)) continue;
    const track = trackOf(card);
    if (track) return { track, box };
  }
  return null;
}

function next(track: HTMLElement, side: Side) {
  const cards = Array.from(track.querySelectorAll<HTMLElement>('[data-tvf]')).filter(usable);
  const edge = STARTS * scale() - 8;
  const boxes = cards.map((card) => card.getBoundingClientRect());
  const first = boxes.findIndex((box) => box.left >= edge);
  const whole = boxes.filter((box) => box.left >= edge && box.right <= window.innerWidth).length;
  if (first < 0) return undefined;
  if (side === 'left') return first > 0 ? cards[Math.max(0, first - Math.max(1, whole))] : undefined;
  const beyond = first + whole;
  if (beyond >= cards.length) return undefined;
  return cards[scrollers.has(track.parentElement!) ? Math.min(cards.length - 1, beyond + whole - 1) : beyond];
}

const sideAt = (x: number): Side | null => (x > window.innerWidth - NEAR * scale() ? 'right' : x > RAIL * scale() && x < (STARTS + NEAR / 2) * scale() ? 'left' : null);

function draw() {
  const side = sideAt(at.x);
  const row = side ? rowAt(at.y) : null;
  for (const one of ['left', 'right'] as const) {
    const wanted = one === side && row && next(row.track, one);
    if (!wanted) {
      if (made[one]) made[one]!.style.display = 'none';
      continue;
    }
    const node = button(one);
    node.style.display = 'flex';
    const size = node.offsetWidth;
    node.style.top = `${Math.round(row!.box.top + (row!.box.height - size) / 2)}px`;
    node.style.left = `${Math.round(one === 'left' ? RAIL * scale() : window.innerWidth - size - 24 * scale())}px`;
  }
}

export function hideArrows() {
  clearTimeout(waits);
  for (const node of Object.values(made)) node.style.display = 'none';
}

export function restAt(x: number, y: number) {
  at = { x, y };
  clearTimeout(waits);
  if (!sideAt(x)) return hideArrows();
  waits = setTimeout(draw, RESTS);
}

export function turn(side: Side) {
  const row = rowAt(at.y);
  const card = row && next(row.track, side);
  if (!card) return;
  paging = true;
  focus(card);
  paging = false;
  clearTimeout(waits);
  waits = setTimeout(draw, MOVES);
}
