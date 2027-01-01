import { shifts } from './shifts';

export type Way = 'up' | 'down' | 'left' | 'right';
export type Box = { left: number; top: number; right: number; bottom: number };

export function boxOf(node: HTMLElement): Box {
  let x = 0;
  let y = 0;
  for (let one = node as HTMLElement | null; one; one = one.offsetParent as HTMLElement | null) {
    x += one.offsetLeft;
    y += one.offsetTop;
  }
  for (let one = node.parentElement; one; one = one.parentElement) {
    const shift = shifts.get(one);
    if (shift) {
      x += shift.x;
      y += shift.y;
    }
  }
  return { left: x, top: y, right: x + node.offsetWidth, bottom: y + node.offsetHeight };
}

const across = (way: Way) => way === 'left' || way === 'right';

const ahead = (way: Way, from: Box, to: Box) =>
  way === 'left' ? (from.right > to.right || from.left >= to.right) && from.left > to.left
  : way === 'right' ? (from.left < to.left || from.right <= to.left) && from.right < to.right
  : way === 'up' ? (from.bottom > to.bottom || from.top >= to.bottom) && from.top > to.top
  : (from.top < to.top || from.bottom <= to.top) && from.bottom < to.bottom;

export const beyond = (way: Way, from: Box, to: Box) =>
  way === 'left' ? from.left >= to.right : way === 'right' ? from.right <= to.left : way === 'up' ? from.top >= to.bottom : from.bottom <= to.top;

export const inBeam = (way: Way, from: Box, to: Box) => (across(way) ? to.bottom > from.top && to.top < from.bottom : to.right > from.left && to.left < from.right);

const gapTo = (way: Way, from: Box, to: Box) =>
  Math.max(0, way === 'left' ? from.left - to.right : way === 'right' ? to.left - from.right : way === 'up' ? from.top - to.bottom : to.top - from.bottom);

const farEdge = (way: Way, from: Box, to: Box) =>
  Math.max(1, way === 'left' ? from.left - to.left : way === 'right' ? to.right - from.right : way === 'up' ? from.top - to.top : to.bottom - from.bottom);

const aside = (way: Way, from: Box, to: Box) =>
  Math.abs(across(way) ? from.top + from.bottom - to.top - to.bottom : from.left + from.right - to.left - to.right) / 2;

const beats = (way: Way, from: Box, one: Box, other: Box) =>
  !inBeam(way, from, other) && inBeam(way, from, one) && (!beyond(way, from, other) || across(way) || gapTo(way, from, one) < farEdge(way, from, other));

const cost = (way: Way, from: Box, to: Box) => 13 * gapTo(way, from, to) ** 2 + aside(way, from, to) ** 2;

/** The rules of Android's own focus search: straight neighbours win, then the nearest. */
export function nearest<T>(way: Way, from: Box, among: [T, Box][]) {
  let best: [T, Box] | undefined;
  for (const one of among) {
    if (!ahead(way, from, one[1])) continue;
    if (!best || beats(way, from, one[1], best[1]) || (!beats(way, from, best[1], one[1]) && cost(way, from, one[1]) < cost(way, from, best[1]))) best = one;
  }
  return best?.[0];
}
