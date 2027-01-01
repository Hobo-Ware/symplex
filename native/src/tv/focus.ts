import { beyond, type Box, boxOf, inBeam, nearest, type Way } from './find';

export type Item = { press?: () => void; long?: () => void; pressIn?: () => void; pressOut?: () => void; focus?: () => void; blur?: () => void; delay?: number; reachable?: boolean; disabled?: boolean; preferred?: boolean; submit?: () => void; next?: boolean };
export type Guide = { autoFocus?: boolean; destinations?: (HTMLElement | null)[]; trap: Partial<Record<Way, boolean>>; enter?: () => void; leave?: () => void; focusable?: boolean; last?: HTMLElement };

export const items = new WeakMap<Element, Item>();
export const guides = new WeakMap<Element, Guide>();
export const scrollers = new WeakMap<Element, (target: HTMLElement) => void>();
export const scopes: HTMLElement[] = [];

const REMEMBERED = 60;
const WAITS = 150;
const SHRINKS = 300;
const STILL_WANTED = 1500;

let current: HTMLElement | null = null;
let held: HTMLElement[] = [];
const past: HTMLElement[] = [];
const wanted = new Map<HTMLElement, number>();
let soon = 0;
let later: ReturnType<typeof setTimeout> | undefined;

export const focused = () => current;

function around(node: Element | null, found: { has: (node: Element) => boolean }) {
  const list: HTMLElement[] = [];
  for (let one = node?.parentElement; one; one = one.parentElement) if (found.has(one)) list.push(one);
  return list;
}

export function usable(node: HTMLElement | null): node is HTMLElement {
  const item = node && items.get(node);
  if (!node || !item || item.reachable === false || !node.isConnected) return false;
  const scope = scopes[scopes.length - 1];
  if (scope && !scope.contains(node)) return false;
  if (around(node, guides).some((one) => guides.get(one)!.focusable === false)) return false;
  return !node.closest('[data-exiting], [inert], [aria-hidden="true"]') && node.getClientRects().length > 0;
}

const inside = (root: Element) => Array.from(root.querySelectorAll<HTMLElement>('[data-tvf]')).filter(usable);

const firstIn = (root: Element) => {
  const all = inside(root);
  const asked = all.find((node) => items.get(node)!.preferred);
  if (asked) return asked;
  const seen = all.map((node) => [node, boxOf(node)] as const).filter(([, box]) => box.left >= 0);
  const top = seen.sort(([, a], [, b]) => (a.bottom <= b.top ? -1 : b.bottom <= a.top ? 1 : a.left - b.left))[0];
  return top?.[0] ?? all[0];
};

let raised: HTMLElement[] = [];

/** With what grows drawn last, the browser needs no layer of their own for the cards and rows after it. */
function raise(node: HTMLElement, old: HTMLElement | null) {
  for (const one of raised) one.removeAttribute('data-tvup');
  raised = [];
  const below: HTMLElement[] = [];
  for (let one = node.parentElement; one && one.id !== 'root'; one = one.parentElement) {
    if (one.style.transform) raised.push(...below.splice(0));
    below.push(one);
  }
  for (const one of raised) one.setAttribute('data-tvup', '');
  if (!old) return;
  old.setAttribute('data-tvwas', '');
  setTimeout(() => old.removeAttribute('data-tvwas'), SHRINKS);
}

export function focus(node: HTMLElement, by: 'remote' | 'pointer' = 'remote') {
  if (node === current) return;
  const old = current;
  const before = held;
  old?.removeAttribute('data-tvon');
  node.setAttribute('data-tvon', '');
  raise(node, old);
  current = node;
  held = around(node, guides);
  if (old) items.get(old)?.blur?.();
  for (const one of before) if (!held.includes(one)) guides.get(one)?.leave?.();
  for (const one of held) guides.get(one)!.last = node;
  for (const one of held) if (!before.includes(one)) guides.get(one)!.enter?.();
  if (node instanceof HTMLInputElement) (document.activeElement as HTMLElement | null)?.blur();
  else node.focus({ preventScroll: true });
  const seen = past.indexOf(node);
  if (seen >= 0) past.splice(seen, 1);
  past.push(node);
  if (past.length > REMEMBERED) past.shift();
  items.get(node)?.focus?.();
  if (by === 'remote') reveal(node);
}

export function reveal(node: HTMLElement) {
  for (const one of around(node, scrollers)) scrollers.get(one)!(node);
}

export function retell() {
  if (!current || !usable(current)) return;
  for (const one of held) guides.get(one)?.enter?.();
  items.get(current)?.focus?.();
  reveal(current);
}

export function prefer(node: HTMLElement) {
  wanted.set(node, Date.now());
  look();
}

export function look() {
  soon ||= requestAnimationFrame(() => {
    soon = 0;
    settle();
  });
}

export function settle(now = false) {
  const typing = document.activeElement;
  if (typing instanceof HTMLInputElement && usable(typing)) return wanted.clear();
  let asked: HTMLElement | undefined;
  for (const [node, since] of wanted) {
    if (usable(node)) {
      if (!asked || asked.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_PRECEDING) asked = node;
    } else if (Date.now() - since > STILL_WANTED) wanted.delete(node);
  }
  if (asked) {
    wanted.clear();
    waitNoMore();
    return focus(asked);
  }
  if (usable(current)) return;
  for (let at = past.length - 1; at >= 0; at--) if (usable(past[at]!)) return focus(past[at]!);
  if (!now) return void (later ||= setTimeout(anything, WAITS));
  anything();
}

function waitNoMore() {
  clearTimeout(later);
  later = undefined;
}

function anything() {
  waitNoMore();
  const first = !usable(current) && firstIn(scopes[scopes.length - 1] ?? document.body);
  if (first) focus(first);
}

function resolve(node: HTMLElement | null | undefined): HTMLElement | undefined {
  if (!node) return undefined;
  if (items.has(node)) return usable(node) ? node : undefined;
  const guide = guides.get(node);
  if (guide?.destinations?.length) return guide.destinations.map(resolve).find(Boolean);
  if (guide?.last && node.contains(guide.last) && usable(guide.last)) return guide.last;
  return firstIn(node);
}

export function into(node: HTMLElement) {
  const target = resolve(node);
  if (target) focus(target);
}

function enter(target: HTMLElement) {
  for (const one of around(target, guides).reverse()) {
    if (held.includes(one)) continue;
    const guide = guides.get(one)!;
    const to = guide.destinations?.length || guide.autoFocus ? resolve(one) : undefined;
    if (to) return to;
  }
  return target;
}

const closed = (guide: Guide) => guide.trap.up && guide.trap.down && guide.trap.left;

function seenBox(node: HTMLElement) {
  const box = boxOf(node);
  const panel: HTMLElement | undefined = around(node, guides).find((one) => closed(guides.get(one)!));
  if (!panel) return box;
  const limit = boxOf(panel);
  return { ...box, left: Math.max(box.left, limit.left), right: Math.min(box.right, limit.right) };
}

const onScreen = (box: Box) => box.right > 0 && box.left < window.innerWidth && box.bottom > 0 && box.top < window.innerHeight;

export function move(way: Way) {
  if (!usable(current)) return settle(true);
  const from = seenBox(current);
  const trap = held.find((one) => guides.get(one)!.trap[way]);
  const root = trap ?? scopes[scopes.length - 1] ?? document.body;
  const list = current.closest('[data-tvlist]');
  const among: [HTMLElement, Box][] = [];
  for (const node of root.querySelectorAll<HTMLElement>('[data-tvf], [data-tvb]')) {
    const bridge = node.hasAttribute('data-tvb');
    if (node === current || (bridge ? node.querySelector('[data-tvf]') || node.contains(current) || !resolve(node) : !usable(node))) continue;
    const panel: HTMLElement | undefined = around(node, guides).find((one) => closed(guides.get(one)!));
    const sideways = way === 'left' || way === 'right';
    if (!sideways && panel && !panel.contains(current)) continue;
    const box = seenBox(node);
    if (sideways && !inBeam(way, from, box) && (!beyond(way, from, box) || !onScreen(box) || (list && list.contains(node)))) continue;
    among.push([node, box]);
  }
  const best = nearest(way, from, among);
  if (!best) return;
  const to = enter(items.has(best) ? best : resolve(best)!);
  focus(to);
}

const watcher = new MutationObserver(look);
watcher.observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['style', 'class', 'aria-hidden', 'inert'] });
