import { useEffect, useRef } from 'react';
import { sheetOpen } from '../parts/Sheet';
import { usable } from '../tv/focus';

const onControl = (x: number, y: number) => document.elementsFromPoint(x, y).some((element) => usable(element.closest<HTMLElement>('[data-tvf]')));

/** What a pointer does to a film: it stirs the controls, and a press on the bare picture is its own. Answers where along the line the last press was. */
export function useMouse(left: number, width: number, moved: () => void, picture: () => void) {
  const latest = useRef({ left, width, moved, picture });
  latest.current = { left, width, moved, picture };
  const share = useRef<number | null>(null);
  useEffect(() => {
    let last = '';
    let bare = false;
    const on = {
      mousemove(event: MouseEvent) {
        const now = `${event.screenX} ${event.screenY}`;
        if (now === last) return;
        last = now;
        latest.current.moved();
      },
      mousedown(event: MouseEvent) {
        share.current = event.button ? null : Math.min(1, Math.max(0, (event.clientX - latest.current.left) / latest.current.width));
        bare = !event.button && !sheetOpen() && !onControl(event.clientX, event.clientY);
      },
      // The press itself has been handled by now, so a remote's OK later finds no place left over.
      mouseup() {
        if (bare) latest.current.picture();
        bare = false;
        share.current = null;
      },
    };
    for (const [name, run] of Object.entries(on)) document.addEventListener(name, run as EventListener, true);
    return () => {
      for (const [name, run] of Object.entries(on)) document.removeEventListener(name, run as EventListener, true);
    };
  }, []);
  return () => share.current;
}
