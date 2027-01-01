import type { Item } from '@web/lib/types';
import { router } from 'expo-router';
import { captionOf, isWatched } from '../lib/facts';
import { leaveContinueWatching, open, play, setWatched } from '../lib/items';
import { tv } from '../look/sizes';
import { type Entry, openSheet } from './Sheet';

const WATCHABLE = ['movie', 'show', 'season', 'episode'];

export function openMenu(item: Item, { continueWatching }: { continueWatching?: boolean } = {}) {
  const [title, note] = captionOf(item);
  const entries: Entry[] = [];
  if (WATCHABLE.includes(item.type)) {
    entries.push({ label: item.viewOffset ? 'Resume' : 'Play', icon: 'play', run: () => play(item) });
    if (item.viewOffset) entries.push({ label: 'Play from the start', icon: 'rewind', run: () => play(item, { fromStart: true }) });
    entries.push(isWatched(item) ? { label: 'Mark as unwatched', icon: 'circle', run: () => setWatched(item, false) } : { label: 'Mark as watched', icon: 'check', run: () => setWatched(item, true) });
  }
  if (item.type === 'episode' && item.grandparentRatingKey) entries.push({ label: 'Go to the show', icon: 'tv', run: () => router.push({ pathname: '/item/[id]', params: { id: item.grandparentRatingKey! } }) });
  else entries.push({ label: 'Details', icon: 'info', run: () => open(item) });
  if (continueWatching) entries.push({ label: 'Remove from Continue watching', icon: tv ? 'less' : 'remove', run: () => leaveContinueWatching(item) });
  openSheet({ title, note, entries });
}
