import { useSyncExternalStore } from 'react';

export type Store<T> = { get: () => T; set: (next: Partial<T> | ((now: T) => Partial<T>)) => void; watch: (run: () => void) => () => void };

export function store<T extends object>(first: T): Store<T> {
  let now = first;
  const watchers = new Set<() => void>();
  return {
    get: () => now,
    set(next) {
      now = { ...now, ...(typeof next === 'function' ? next(now) : next) };
      for (const run of watchers) run();
    },
    watch(run) {
      watchers.add(run);
      return () => watchers.delete(run);
    },
  };
}

export function useStore<T extends object, P>(from: Store<T>, pick: (now: T) => P): P {
  return useSyncExternalStore(from.watch, () => pick(from.get()));
}
