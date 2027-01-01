import { boxOf } from './find';
import { move } from './motion';
import { shifts } from './shifts';

const GLIDES = 320;
const EASING = 'cubic-bezier(0.22, 0.8, 0.24, 1)';

export function scroller(outer: () => HTMLElement | null, inner: () => HTMLElement | null, horizontal: boolean, moved?: (at: number) => void) {
  let at = 0;
  const most = () => {
    const [frame, content] = [outer(), inner()];
    if (!frame || !content) return 0;
    return Math.max(0, horizontal ? content.scrollWidth - frame.clientWidth : content.offsetHeight - frame.clientHeight);
  };
  const to = (next: number, animated = true) => {
    const content = inner();
    if (!content) return;
    const target = Math.round(Math.min(most(), Math.max(0, next)));
    if (target === at) return;
    at = target;
    move(content, { transform: horizontal ? `translateX(${-at}px)` : `translateY(${-at}px)` }, animated ? { duration: GLIDES, easing: EASING } : undefined);
    shifts.set(content, horizontal ? { x: -at, y: 0 } : { x: 0, y: -at });
    moved?.(at);
  };
  return {
    to,
    at: () => at,
    clamp: () => to(at, false),
    reveal(target: HTMLElement) {
      const [frame, content] = [outer(), inner()];
      if (!frame || !content) return;
      const [of, within] = [boxOf(target), boxOf(content)];
      const shift = shifts.get(content) ?? { x: 0, y: 0 };
      const start = horizontal ? of.left - within.left - shift.x : of.top - within.top - shift.y;
      const length = horizontal ? of.right - of.left : of.bottom - of.top;
      const view = horizontal ? frame.clientWidth : frame.clientHeight;
      const margin = view * (horizontal ? 0.1 : 0.22);
      if (start - margin < at) to(start - margin);
      else if (start + length + margin > at + view) to(start + length + margin - view);
    },
  };
}
