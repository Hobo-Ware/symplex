import { hideArrows, isPaging, restAt, turn } from './arrows';
import { focus, focused, items, move, retell, usable } from './focus';
import { pressDown, pressUp } from './remote';

const ROLLS = 160;

let pointing = false;
let x = -1;
let y = -1;
let rolled = 0;

export const isPointing = () => pointing;
export const rowStays = () => pointing && !isPaging();

const arrow = (event: Event) => (event.target as Element).closest('[data-tvarrow]')?.getAttribute('data-tvarrow') as 'left' | 'right' | undefined;

const paints = (element: Element) => {
  const { backgroundColor, backgroundImage } = getComputedStyle(element);
  return element.tagName === 'IMG' || backgroundImage !== 'none' || !/^rgba\(.*, 0\)$/.test(backgroundColor);
};

/** What the cursor is on. As with a touch on a phone, an empty box over a thing does not hide it. */
const within = (node: Element, x: number, y: number) => {
  for (let one = node.parentElement; one && one !== document.body; one = one.parentElement) {
    if (one.style.transform) continue;
    const box = one.getBoundingClientRect();
    if (x < box.left || x > box.right || y < box.top || y > box.bottom) return false;
  }
  return true;
};

const under = ({ clientX, clientY }: MouseEvent) => {
  for (const element of document.elementsFromPoint(clientX, clientY)) {
    const node = element.closest<HTMLElement>('[data-tvf]');
    if (node && within(node, clientX, clientY)) return usable(node) ? node : null;
    if (!node && paints(element)) return null;
  }
  return null;
};

const style = document.head.appendChild(document.createElement('style'));
style.textContent = 'html.tvkeys,html.tvkeys *{cursor:none!important}';
document.documentElement.classList.add('tvkeys');

export function pointerLeaves() {
  document.documentElement.classList.add('tvkeys');
  hideArrows();
  if (!pointing) return;
  pointing = false;
  retell();
}

function point(event: MouseEvent) {
  if (event.screenX === x && event.screenY === y) return;
  x = event.screenX;
  y = event.screenY;
  pointing = true;
  document.documentElement.classList.remove('tvkeys');
  restAt(event.clientX, event.clientY);
  if (arrow(event)) return;
  const node = under(event);
  if (node && node !== focused() && !(document.activeElement instanceof HTMLInputElement)) focus(node, 'pointer');
}

document.addEventListener('mousemove', point, true);
document.addEventListener('mousedown', (event) => {
  const side = arrow(event);
  if (side) {
    event.preventDefault();
    if (!event.button) turn(side);
    return;
  }
  const node = under(event);
  if (!node || event.button) return;
  if (!(node instanceof HTMLInputElement)) event.preventDefault();
  pointing = true;
  focus(node, 'pointer');
  pressDown(node);
}, true);
document.addEventListener('mouseup', (event) => pressUp(under(event)), true);
document.addEventListener('wheel', (event) => {
  event.preventDefault();
  if (!event.deltaY || performance.now() - rolled < ROLLS) return;
  rolled = performance.now();
  pointing = false;
  hideArrows();
  move(event.deltaY > 0 ? 'down' : 'up');
}, { capture: true, passive: false });
document.addEventListener('contextmenu', (event) => {
  event.preventDefault();
  const node = under(event);
  if (node) items.get(node)?.long?.();
}, true);
/** LG hides its cursor by itself after a while, or when an arrow is used. */
document.addEventListener('cursorStateChange', (event) => (event as CustomEvent<{ visibility: boolean }>).detail?.visibility === false && pointerLeaves());
