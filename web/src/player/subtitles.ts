export type Cue = { start: number; end: number; lines: string[] };

const STAMP = /(?:(\d+):)?(\d{1,2}):(\d{2})[.,](\d{1,3})/;

function seconds(text: string) {
  const found = STAMP.exec(text);
  if (!found) return NaN;
  return Number(found[1] ?? 0) * 3600 + Number(found[2]) * 60 + Number(found[3]) + Number(found[4]!.padEnd(3, '0')) / 1000;
}

function plain(line: string) {
  return line
    .replace(/<[^>]*>/g, '')
    .replace(/\{\\[^}]*\}/g, '')
    .replaceAll('&lt;', '<')
    .replaceAll('&gt;', '>')
    .replaceAll('&nbsp;', '\u00a0')
    .replaceAll('&amp;', '&')
    .trim();
}

export function parseCues(text: string): Cue[] {
  const cues: Cue[] = [];
  for (const block of text.replace(/\r/g, '').replace(/^\uFEFF/, '').split(/\n{2,}/)) {
    const lines = block.split('\n');
    const at = lines.findIndex((line) => line.includes('-->'));
    if (at < 0) continue;
    const [from, to] = lines[at]!.split('-->');
    const cue = { start: seconds(from ?? ''), end: seconds(to ?? ''), lines: lines.slice(at + 1).flatMap((line) => line.split('\\N')).map(plain).filter(Boolean) };
    if (cue.lines.length && cue.end > cue.start) cues.push(cue);
  }
  return cues.sort((a, b) => a.start - b.start);
}

export function cuesAt(cues: Cue[], time: number): string[] {
  let low = 0;
  let high = cues.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (cues[middle]!.start <= time) low = middle + 1;
    else high = middle;
  }
  const lines: string[] = [];
  for (let at = Math.max(0, low - 8); at < low; at++) if (cues[at]!.end > time) lines.push(...cues[at]!.lines);
  return lines;
}
