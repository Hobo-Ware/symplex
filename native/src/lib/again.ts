import { useEffect, useRef } from 'react';

const WAIT = 4000;

/** Tries again every few seconds for as long as something is missing, so a page heals when the server returns. */
export function useAgain(missing: boolean, run: () => void) {
  const latest = useRef(run);
  useEffect(() => {
    latest.current = run;
  });
  useEffect(() => {
    if (!missing) return;
    const timer = setInterval(() => latest.current(), WAIT);
    return () => clearInterval(timer);
  }, [missing]);
}
