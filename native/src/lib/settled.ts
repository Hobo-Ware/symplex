import { useEffect, useState } from 'react';

/** Turns true once a page has slid in, so that what is further down never slows the slide itself. */
export function useSettled(after = 380) {
  const [settled, setSettled] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(true), after);
    return () => clearTimeout(timer);
  }, [after]);
  return settled;
}
