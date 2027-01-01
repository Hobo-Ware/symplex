import type { LayoutChangeEvent } from 'react-native';

type Watched = { tell: (event: LayoutChangeEvent) => unknown; last?: string };

const watched = new Map<HTMLElement, Watched>();

function check() {
  for (const [node, one] of watched) {
    if (!node.getClientRects().length) continue;
    const layout = { x: node.offsetLeft, y: node.offsetTop, width: node.offsetWidth, height: node.offsetHeight };
    const now = `${layout.x} ${layout.y} ${layout.width} ${layout.height}`;
    if (now === one.last) continue;
    one.last = now;
    one.tell({ nativeEvent: { layout } } as LayoutChangeEvent);
  }
}

const sizes = new ResizeObserver(check);

export function watchLayout(node: HTMLElement, tell: Watched['tell']) {
  watched.set(node, { tell });
  sizes.observe(node);
  return () => {
    watched.delete(node);
    sizes.unobserve(node);
  };
}
