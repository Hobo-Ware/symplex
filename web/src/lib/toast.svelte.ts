export type Toast = { id: number; text: string; tone: 'plain' | 'bad'; undo?: () => void };

export const toasts = $state<Toast[]>([]);
let next = 1;

export function dismiss(id: number) {
  const at = toasts.findIndex((t) => t.id === id);
  if (at >= 0) toasts.splice(at, 1);
}

export function toast(text: string, options: { tone?: Toast['tone']; undo?: () => void } = {}) {
  const id = next++;
  toasts.push({ id, text, tone: options.tone ?? 'plain', undo: options.undo });
  if (toasts.length > 3) toasts.shift();
  setTimeout(() => dismiss(id), options.undo ? 7000 : 4000);
}

export function report(error: unknown) {
  toast(error instanceof Error ? error.message : 'Something went wrong', { tone: 'bad' });
}
