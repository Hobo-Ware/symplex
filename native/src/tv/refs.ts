import { type Ref, useMemo, useRef } from 'react';

const give = <T,>(ref: Ref<T> | undefined, value: T | null) => {
  if (typeof ref === 'function') ref(value);
  else if (ref) ref.current = value;
};

export function useNode<T>(ref: Ref<T> | undefined, arrive?: (node: T) => void | (() => void)) {
  const node = useRef<T | null>(null);
  const leave = useRef<void | (() => void)>(undefined);
  const set = useMemo(
    () => (next: T | null) => {
      leave.current?.();
      leave.current = next ? arrive?.(next) : undefined;
      node.current = next;
      give(ref, next);
    },
    [ref],
  );
  return [node, set] as const;
}
