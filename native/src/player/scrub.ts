/** A held key crosses a film of 15 minutes in about 8 s and one of 2 hours in about 15 s, in three steps. */
export function scrubSpeed(held: number, length: number) {
  const whole = 8 + 7 * Math.min(1, Math.max(0, (length - 900) / 6300));
  const top = Math.max(120, length / (whole - 2.3));
  return held < 1.5 ? top / 4 : held < 3 ? top / 2 : top;
}
