import type { Item, Media } from './types';

const WORDS = 'en-GB';

export function runtime(ms?: number) {
  if (!ms) return '';
  const minutes = Math.max(1, Math.round(ms / 60000));
  const hours = Math.floor(minutes / 60);
  if (!hours) return `${minutes} min`;
  return minutes % 60 ? `${hours} h ${minutes % 60} min` : `${hours} h`;
}

export function clock(ms: number) {
  const total = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = String(total % 60).padStart(2, '0');
  return hours ? `${hours}:${String(minutes).padStart(2, '0')}:${seconds}` : `${minutes}:${seconds}`;
}

export function timeLeft(item: Item) {
  if (!item.duration || !item.viewOffset) return '';
  return `${runtime(item.duration - item.viewOffset)} left`;
}

export function endsAt(ms: number) {
  return new Date(Date.now() + ms).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
}

export function longDate(day?: string) {
  if (!day) return '';
  return new Date(`${day}T12:00:00`).toLocaleDateString(WORDS, { day: 'numeric', month: 'long', year: 'numeric' });
}

export function shortDate(day?: string) {
  if (!day) return '';
  return new Date(`${day}T12:00:00`).toLocaleDateString(WORDS, { day: 'numeric', month: 'short', year: 'numeric' });
}

export function ago(seconds?: number) {
  if (!seconds) return '';
  const gap = Date.now() / 1000 - seconds;
  const units: [Intl.RelativeTimeFormatUnit, number][] = [['year', 31536000], ['month', 2592000], ['week', 604800], ['day', 86400], ['hour', 3600], ['minute', 60]];
  const words = new Intl.RelativeTimeFormat(WORDS, { numeric: 'auto' });
  for (const [unit, size] of units) if (gap >= size) return words.format(-Math.floor(gap / size), unit);
  return 'just now';
}

export function bytes(size: number) {
  if (size < 1024) return `${size} B`;
  const power = Math.min(4, Math.floor(Math.log(size) / Math.log(1024)));
  return `${(size / 1024 ** power).toFixed(power > 2 ? 1 : 0)} ${['B', 'KB', 'MB', 'GB', 'TB'][power]}`;
}

export function bitrate(kbps?: number) {
  if (!kbps) return '';
  return kbps >= 1000 ? `${(kbps / 1000).toFixed(kbps >= 10000 ? 0 : 1)} Mbps` : `${kbps} kbps`;
}

export function count(n: number | string | undefined, one: string, many = `${one}s`) {
  const value = Number(n ?? 0);
  return `${value.toLocaleString()} ${value === 1 ? one : many}`;
}

export function episodeCode(item: Item) {
  if (item.index === undefined) return '';
  return item.parentIndex === undefined ? `Episode ${item.index}` : `S${item.parentIndex} E${item.index}`;
}

export function resolution(media?: Media) {
  const value = media?.videoResolution;
  if (!value) return '';
  if (/^\d+$/.test(value)) return `${value}p`;
  return value.toUpperCase();
}

export function channels(n?: number) {
  if (!n) return '';
  return { 1: 'Mono', 2: 'Stereo', 6: '5.1', 7: '6.1', 8: '7.1' }[n] ?? `${n} channels`;
}

export function initials(name: string) {
  const words = name.split(/\s+/).filter((word) => /^\p{L}/u.test(word));
  return [words[0], words.length > 1 ? words.at(-1) : undefined].map((word) => (word ? [...word][0]!.toUpperCase() : '')).join('');
}
