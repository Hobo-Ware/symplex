import { useLayoutEffect, useRef, useState } from 'react';
import { useNode } from './refs';
import { shifts } from './shifts';
import { type Props as ViewProps, View } from './View';

export type Timing = { duration: number; easing: string };
type Animation<T> = Timing & { animation: true; to: T; repeats?: { reverse: boolean } };

const IN_OUT = 'cubic-bezier(0.455, 0.03, 0.515, 0.955)';

export const Easing = { bezier: (x1: number, y1: number, x2: number, y2: number) => `cubic-bezier(${x1}, ${y1}, ${x2}, ${y2})` };

export const withTiming = <T,>(to: T, { duration = 300, easing = IN_OUT }: Partial<Timing> = {}) => ({ animation: true, to, duration, easing }) as Animation<T> as T;

export const withRepeat = <T,>(of: T, _times: number, reverse = false) => ({ ...(of as Animation<T>), repeats: { reverse } }) as T;

let reading: Set<SharedValue<unknown>> | null = null;
let before = false;

export class SharedValue<T = number> {
  private now: T;
  private from: T;
  private since = 0;
  timing?: Animation<T>;
  readonly watchers = new Set<(value: SharedValue<unknown>) => void>();

  constructor(first: T) {
    this.now = this.from = first;
  }

  get value() {
    reading?.add(this as SharedValue<unknown>);
    return before && this.left() ? this.from : this.now;
  }

  set value(next: T) {
    this.set(next);
  }

  get() {
    return this.value;
  }

  set(next: T) {
    const timing = (next as Animation<T> | null)?.animation ? (next as Animation<T>) : undefined;
    const to = timing ? timing.to : next;
    if (to === this.now && !timing?.repeats) return;
    this.from = this.now;
    this.now = to;
    this.timing = timing;
    this.since = performance.now();
    for (const run of this.watchers) run(this as SharedValue<unknown>);
  }

  left() {
    return this.timing ? Math.max(0, this.timing.duration - (performance.now() - this.since)) : 0;
  }
}

type Css = Record<string, string>;
type Moving = { css: Css; transitions: Css; fresh: boolean; settles?: ReturnType<typeof setTimeout> };

const SETTLES = 1000;

const moving = new WeakMap<HTMLElement, Moving>();
const dashed = (name: string) => name.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`);

export function move(node: HTMLElement, css: Css, timing?: Timing) {
  let state = moving.get(node);
  if (!state) {
    const made: Moving = (state = { css: {}, transitions: {}, fresh: true });
    moving.set(node, made);
    requestAnimationFrame(() => (made.fresh = false));
  }
  const changed = Object.keys(css).filter((name) => state.css[name] !== css[name]);
  if (!changed.length) return;
  if (timing && state.fresh) void getComputedStyle(node).opacity;
  for (const name of changed) {
    if (timing) state.transitions[name] = `${dashed(name)} ${Math.round(timing.duration)}ms ${timing.easing}`;
    else delete state.transitions[name];
  }
  node.style.transition = Object.values(state.transitions).join(',');
  if (css.transform?.startsWith('translate')) {
    node.style.willChange = 'transform';
    clearTimeout(state.settles);
    state.settles = setTimeout(() => (node.style.willChange = ''), (timing?.duration ?? 0) + SETTLES);
  }
  for (const name of changed) {
    node.style[name as 'opacity'] = css[name]!;
    state.css[name] = css[name]!;
  }
}

type Style = { transform?: Record<string, number | string>[] } & Record<string, unknown>;

const LIVELY = Symbol('lively');
type Lively = { [LIVELY]: () => Style };

export const useAnimatedStyle = (make: () => object) => ({ [LIVELY]: make }) as object;

export const useSharedValue = <T,>(first: T) => useState(() => new SharedValue(first))[0];

export function useDerivedValue<T>(make: () => T) {
  const value = useSharedValue<T>(undefined as T);
  const latest = useRef(make);
  latest.current = make;
  const first = useRef(true);
  if (first.current) {
    first.current = false;
    const made = make() as Animation<T> | T;
    value.set((made as Animation<T>)?.animation ? (made as Animation<T>).to : (made as T));
  }
  useLayoutEffect(() => {
    const run = () => value.set(latest.current());
    const read = (reading = new Set<SharedValue<unknown>>());
    const made = latest.current();
    reading = null;
    value.set(made);
    for (const one of read) one.watchers.add(run);
    return () => read.forEach((one) => one.watchers.delete(run));
  });
  return value;
}

function cssOf(makes: (() => Style)[], node: HTMLElement) {
  const css: Css = {};
  let x = 0;
  let y = 0;
  let moved = false;
  for (const make of makes) {
    for (const [name, value] of Object.entries(make())) {
      if (value === undefined) continue;
      if (name === 'transform') {
        css.transform = (value as NonNullable<Style['transform']>)
          .map((step) => {
            const [kind, by] = Object.entries(step)[0]!;
            if (kind === 'translateX') [x, moved] = [by as number, true];
            if (kind === 'translateY') [y, moved] = [by as number, true];
            return `${kind}(${by}${kind.startsWith('translate') && typeof by === 'number' ? 'px' : ''})`;
          })
          .join(' ');
      } else css[name] = typeof value === 'number' && name !== 'opacity' ? `${value}px` : String(value);
    }
  }
  if (moved) shifts.set(node, { x, y });
  return css;
}

type Fade = { time: number; wait: number; drop: number; duration: (ms: number) => Fade; delay: (ms: number) => Fade };

const fade = (drop: number, time = 300, wait = 0): Fade => ({ time, wait, drop, duration: (ms) => fade(drop, ms, wait), delay: (ms) => fade(drop, time, ms) });

export const FadeIn = fade(0);
export const FadeOut = fade(0);
export const FadeInDown = fade(25);
export const FadeOutDown = fade(25);

const lowered = (drop: number, base: string) => (drop ? `translateY(${drop}px) ${base}` : base);

function arrive(node: HTMLElement, { time, wait, drop }: Fade) {
  const base = node.style.transform;
  node.animate([{ opacity: 0, transform: lowered(drop, base) || 'none' }, { opacity: node.style.opacity || '1', transform: base || (drop ? 'translateY(0px)' : 'none') }], { duration: time, delay: wait, easing: IN_OUT, fill: 'backwards' });
}

function depart(node: HTMLElement, { time, wait, drop }: Fade) {
  const parent = node.parentNode;
  if (!parent || !node.getClientRects().length) return;
  const copy = node.cloneNode(true) as HTMLElement;
  copy.setAttribute('data-exiting', '');
  copy.setAttribute('data-abs', '');
  // offsetWidth is rounded to whole pixels, and a hair less than a label needs wraps it.
  Object.assign(copy.style, { position: 'absolute', left: `${node.offsetLeft}px`, top: `${node.offsetTop}px`, right: 'auto', bottom: 'auto', width: `${node.offsetWidth + 1}px`, height: `${node.offsetHeight}px`, margin: '0', pointerEvents: 'none' });
  parent.insertBefore(copy, node);
  const base = node.style.transform;
  copy.animate([{ opacity: node.style.opacity || '1', transform: base || (drop ? 'translateY(0px)' : 'none') }, { opacity: 0, transform: lowered(drop, base) || 'none' }], { duration: time, delay: wait, easing: IN_OUT, fill: 'forwards' });
  setTimeout(() => copy.remove(), time + wait);
}

type Props = Omit<ViewProps, 'style'> & { style?: unknown; entering?: Fade; exiting?: Fade };

function AnimatedView({ style, entering, exiting, ref, ...rest }: Props) {
  const all = (Array.isArray(style) ? style.flat(Infinity) : [style]) as (Lively & object)[];
  const lively = all.filter((one) => one && LIVELY in one).map((one) => one[LIVELY]);
  const still = all.filter((one) => one && !(LIVELY in one));
  const [node, set] = useNode<HTMLElement>(ref);
  const latest = useRef({ lively, exiting });
  latest.current = { lively, exiting };

  const [self] = useState(() => {
    const watched = new Set<SharedValue<unknown>>();
    let looping: object | undefined;
    const look = (old = false) => {
      before = old;
      const seen = (reading = new Set<SharedValue<unknown>>());
      const css = cssOf(latest.current.lively, node.current!);
      reading = null;
      before = false;
      for (const one of seen) {
        one.watchers.add(changed);
        watched.add(one);
      }
      return { css, seen: [...seen] };
    };
    const write = (timing?: Timing) => {
      const element = node.current;
      if (!element) return;
      const { css, seen } = look();
      const repeated = seen.find((one) => one.timing?.repeats);
      if (!repeated) return move(element, css, timing);
      if (looping === repeated.timing) return;
      looping = repeated.timing;
      const { duration, easing, repeats } = repeated.timing!;
      element.animate([look(true).css, css] as Keyframe[], { duration, easing, direction: repeats!.reverse ? 'alternate' : 'normal', iterations: Infinity });
    };
    const changed = (value: SharedValue<unknown>) => write(value.timing);
    const join = () => {
      const element = node.current!;
      const going = [...watched].find((one) => one.left() > 0 && !one.timing!.repeats);
      if (!going) return;
      moving.delete(element);
      move(element, look(true).css);
      move(element, look().css, { duration: going.left(), easing: going.timing!.easing });
    };
    return { write, join, stop: () => watched.forEach((one) => one.watchers.delete(changed)) };
  });

  useLayoutEffect(() => self.write());

  useLayoutEffect(() => {
    const element = node.current!;
    self.join();
    if (entering) arrive(element, entering);
    return () => {
      self.stop();
      if (latest.current.exiting) depart(element, latest.current.exiting);
    };
  }, []);

  return <View {...rest} ref={set} style={still as ViewProps['style']} />;
}

export function interpolate(x: number, input: number[], output: number[], _clamp?: 'clamp') {
  let at = 1;
  while (at < input.length - 1 && x > input[at]!) at++;
  const part = Math.min(1, Math.max(0, (x - input[at - 1]!) / (input[at]! - input[at - 1]!)));
  return output[at - 1]! + (output[at]! - output[at - 1]!) * part;
}

const parts = (color: string) => {
  if (!color.startsWith('#')) {
    const found = color.match(/[\d.]+/g)!.map(Number);
    return [found[0]!, found[1]!, found[2]!, found[3] ?? 1];
  }
  const hex = color.length === 4 ? color.replace(/[^#]/g, '$&$&') : color;
  return [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16)).concat(1);
};

export function interpolateColor(x: number, input: number[], output: string[]) {
  const colors = output.map(parts);
  return `rgba(${[0, 1, 2, 3].map((channel) => interpolate(x, input, colors.map((color) => color[channel]!))).join(', ')})`;
}

export default { View: AnimatedView };
