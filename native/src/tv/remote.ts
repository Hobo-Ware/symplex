import { useEffect, useRef } from 'react';
import { backs } from './backhandler';
import { goBack } from './back';
import type { Way } from './find';
import { focused, items, move, settle, usable } from './focus';
import { pointerLeaves } from './pointer';

type Kind = Way | 'select' | 'playPause' | 'play' | 'pause' | 'stop' | 'longLeft' | 'longRight' | 'rewind' | 'fastForward';
export type TVEvent = { eventType: Kind; eventKeyAction?: 0 | 1 };

/** Key codes of Samsung's and LG's remotes, and of a computer keyboard. */
const KEYS: Record<number, Kind | 'back'> = {
  37: 'left', 38: 'up', 39: 'right', 40: 'down', 13: 'select',
  10009: 'back', 461: 'back', 27: 'back', 8: 'back',
  10252: 'playPause', 179: 'playPause', 32: 'playPause',
  415: 'play', 19: 'pause', 413: 'stop', 412: 'rewind', 417: 'fastForward',
};
const DONE = 65376;
const CANCEL = 65385;
const HELD = 450;
const STEP = 85;
const LONG = 420;

const listeners = new Set<(event: TVEvent) => void>();
const tell = (eventType: Kind, eventKeyAction?: 0 | 1) => listeners.forEach((run) => run({ eventType, eventKeyAction }));

export function useTVEventHandler(handle: (event: TVEvent) => void) {
  const latest = useRef(handle);
  latest.current = handle;
  useEffect(() => {
    const run = (event: TVEvent) => latest.current(event);
    listeners.add(run);
    return () => void listeners.delete(run);
  }, []);
}

export const TVEventControl = { enableTVMenuKey: () => {}, disableTVMenuKey: () => {} };

let pressed: HTMLElement | null = null;
let long: ReturnType<typeof setTimeout> | undefined;
let longDone = false;
let arrow: { way: Way; code: number; long: boolean; timer: ReturnType<typeof setTimeout> } | null = null;
let moved = 0;

export function pressDown(node: HTMLElement) {
  const item = items.get(node);
  if (!item || item.disabled) return;
  pressed = node;
  longDone = false;
  item.pressIn?.();
  clearTimeout(long);
  if (item.long)
    long = setTimeout(() => {
      longDone = true;
      item.pressOut?.();
      item.long?.();
    }, item.delay ?? LONG);
}

export function pressUp(node: HTMLElement | null) {
  const from = pressed;
  pressed = null;
  clearTimeout(long);
  if (!from) return;
  const item = items.get(from);
  if (!item || longDone) return;
  item.pressOut?.();
  if (from === node && !item.disabled) item.press?.();
}

const letGo = () => {
  if (!arrow) return;
  clearTimeout(arrow.timer);
  if (arrow.long) tell(arrow.way === 'left' ? 'longLeft' : 'longRight', 1);
  arrow = null;
};

function goes(way: Way, code: number, repeated: boolean) {
  if (!repeated || arrow?.way !== way) {
    letGo();
    tell(way);
    const timer = setTimeout(() => {
      if (way !== 'left' && way !== 'right') return;
      arrow!.long = true;
      tell(way === 'left' ? 'longLeft' : 'longRight', 0);
    }, HELD);
    arrow = { way, code, long: false, timer };
  } else if (performance.now() - moved < STEP) return;
  moved = performance.now();
  move(way);
}

function editing(event: KeyboardEvent, input: HTMLInputElement) {
  const { keyCode } = event;
  const item = items.get(input);
  const way = keyCode === 38 ? 'up' : keyCode === 40 ? 'down' : null;
  const ends = keyCode === 13 || keyCode === DONE || keyCode === CANCEL || keyCode === 10009 || keyCode === 461 || keyCode === 27;
  event.stopPropagation();
  if (!way && !ends) return;
  if (way) event.preventDefault();
  input.blur();
  if (keyCode === 13 || keyCode === DONE) {
    item?.submit?.();
    if (item?.next) move('down');
  } else if (way) move(way);
}

function down(event: KeyboardEvent) {
  pointerLeaves();
  const typing = document.activeElement;
  if (typing instanceof HTMLInputElement) return editing(event, typing);
  const key = KEYS[event.keyCode];
  if (!key) return;
  event.preventDefault();
  event.stopPropagation();
  const repeated = event.repeat || arrow?.code === event.keyCode;
  if (key === 'left' || key === 'right' || key === 'up' || key === 'down') return goes(key, event.keyCode, repeated);
  if (key === 'rewind' || key === 'fastForward') {
    if (performance.now() - moved < STEP) return;
    moved = performance.now();
    return tell(key);
  }
  if (event.repeat) return;
  if (key === 'back') return back();
  if (key !== 'select') return tell(key);
  const node = focused();
  if (usable(node)) pressDown(node);
  else settle(true);
}

function up(event: KeyboardEvent) {
  if (arrow?.code === event.keyCode) letGo();
  if (KEYS[event.keyCode] !== 'select' || !pressed) return;
  event.preventDefault();
  pressUp(focused());
  tell('select');
}

export function back() {
  for (let at = backs.length - 1; at >= 0; at--) if (backs[at]!()) return;
  goBack();
}

/** LG's keyboard can be put away with no key, which would leave the field taking the arrows. */
document.addEventListener('keyboardStateChange', (event) => {
  if (!(event as CustomEvent<{ visibility: boolean }>).detail?.visibility && document.activeElement instanceof HTMLInputElement) document.activeElement.blur();
});
window.addEventListener('keydown', down, true);
window.addEventListener('keyup', up, true);
window.addEventListener('blur', () => {
  letGo();
  clearTimeout(long);
  pressed = null;
});
