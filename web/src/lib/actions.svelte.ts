import { address, get, item as loadItem, send } from './api';
import { episodeCode } from './format';
import { go, href } from './router.svelte';
import { session } from './session.svelte';
import { report, toast } from './toast.svelte';
import type { Item } from './types';
import { playMusic } from '../player/music.svelte';
import type { Entry } from '../parts/Menu.svelte';

export type Change = { ids: Set<string>; patch: Partial<Item>; gone?: boolean };
export const changes = $state<{ last: Change | null; count: number }>({ last: null, count: 0 });

export function announce(change: Change) {
  changes.last = change;
  changes.count++;
}

export function pageOf(item: Item) {
  if (item.type === 'playlist') return `/playlist/${item.ratingKey}`;
  if (item.type === 'collection') return `/collection/${item.ratingKey}`;
  if (item.type === 'season' && item.parentRatingKey) return `/item/${item.parentRatingKey}?season=${item.ratingKey}`;
  if (item.type === 'track' && item.parentRatingKey) return `/item/${item.parentRatingKey}`;
  if (item.type === 'photo') return `/${isPhotoAlbum(item) ? 'album' : 'photo'}/${item.ratingKey}`;
  return `/item/${item.ratingKey}`;
}

export function isPhotoAlbum(item: Item) {
  return item.type === 'photo' && item.key.endsWith('/children');
}

export function isContainer(item: Item) {
  return isPhotoAlbum(item) || ['show', 'season', 'artist', 'album', 'collection', 'playlist'].includes(item.type);
}

export function isWatched(item: Item) {
  if (item.leafCount !== undefined && item.viewedLeafCount !== undefined) return Number(item.leafCount) > 0 && item.viewedLeafCount >= Number(item.leafCount);
  return Boolean(item.viewCount);
}

export function progressOf(item: Item) {
  return item.viewOffset && item.duration ? Math.min(1, item.viewOffset / item.duration) : 0;
}

async function firstToWatch(item: Item) {
  const detailed = await loadItem(item.ratingKey, { includeOnDeck: 1 });
  if (detailed.OnDeck?.Metadata) return detailed.OnDeck.Metadata;
  const leaves = (await get(`/library/metadata/${item.ratingKey}/allLeaves`)).Metadata ?? [];
  return leaves.find((leaf) => !leaf.viewCount && leaf.parentIndex !== 0) ?? leaves[0];
}

export async function play(item: Item, options: { fromStart?: boolean; list?: string } = {}) {
  if (['artist', 'album', 'track'].includes(item.type) || item.playlistType === 'audio') return playMusic(item);
  try {
    const target = item.type === 'show' || item.type === 'season' ? await firstToWatch(item) : item;
    if (!target) {
      toast('There is nothing to play here yet');
      return;
    }
    go(address(`/watch/${target.ratingKey}`, { from: options.fromStart ? '0' : undefined, list: options.list }));
  } catch (error) {
    report(error);
  }
}

async function setWatched(item: Item, watched: boolean) {
  await send('PUT', watched ? '/:/scrobble' : '/:/unscrobble', { key: item.ratingKey, identifier: 'com.plexapp.plugins.library' });
  const leaves = item.leafCount === undefined ? {} : { viewedLeafCount: watched ? Number(item.leafCount) : 0 };
  announce({ ids: new Set([item.ratingKey]), patch: { viewCount: watched ? Math.max(1, item.viewCount ?? 0) : undefined, viewOffset: undefined, ...leaves } });
}

export async function toggleWatched(item: Item) {
  const next = !isWatched(item);
  try {
    await setWatched(item, next);
    toast(next ? `Marked ${item.title} as watched` : `Marked ${item.title} as unwatched`, { undo: () => void setWatched(item, !next).catch(report) });
  } catch (error) {
    report(error);
  }
}

export async function rate(item: Item, stars: number | null) {
  try {
    await send('PUT', '/:/rate', { key: item.ratingKey, identifier: 'com.plexapp.plugins.library', rating: stars === null ? -1 : stars * 2 });
    announce({ ids: new Set([item.ratingKey]), patch: { userRating: stars === null ? undefined : stars * 2 } });
  } catch (error) {
    report(error);
  }
}

export async function removeFromContinueWatching(item: Item) {
  try {
    await send('PUT', '/actions/removeFromContinueWatching', { ratingKey: item.ratingKey });
    announce({ ids: new Set([item.ratingKey]), patch: {}, gone: true });
    toast(`Removed ${item.title} from Continue watching`);
  } catch (error) {
    report(error);
  }
}

async function ask(item: Item, what: 'refresh' | 'analyze') {
  try {
    await send('PUT', `/library/metadata/${item.ratingKey}/${what}`);
    toast(what === 'refresh' ? `Looking up fresh details for ${item.title}` : `Reading the files of ${item.title}`);
  } catch (error) {
    report(error);
  }
}

export type Panel = { kind: 'edit' | 'files' | 'delete' | 'add' | 'match'; item: Item };
export const panel = $state<{ open: Panel | null }>({ open: null });

function openPanel(kind: Panel['kind'], item: Item) {
  panel.open = { kind, item };
}

export function menuFor(item: Item, context: { continueWatching?: boolean } = {}): Entry[] {
  const playable = item.type !== 'photo' && item.type !== 'collection';
  const watchable = ['movie', 'show', 'season', 'episode'].includes(item.type);
  const entries: Entry[] = [];
  if (playable) entries.push({ label: item.viewOffset ? 'Resume' : 'Play', icon: 'play', run: () => play(item) });
  if (item.viewOffset) entries.push({ label: 'Play from the start', icon: 'rotate-ccw', run: () => play(item, { fromStart: true }) });
  if (watchable) entries.push({ label: isWatched(item) ? 'Mark as unwatched' : 'Mark as watched', icon: isWatched(item) ? 'eye-off' : 'eye', run: () => toggleWatched(item) });
  if (context.continueWatching) entries.push({ label: 'Remove from this row', icon: 'x', run: () => removeFromContinueWatching(item) });
  if (item.type !== 'playlist') entries.push({ label: 'Add to a list', icon: 'list-video', run: () => openPanel('add', item) });
  if (item.type === 'episode' && item.grandparentRatingKey) entries.push('line', { label: `Go to ${item.grandparentTitle}`, icon: 'tv', href: href(`/item/${item.grandparentRatingKey}`), note: episodeCode(item) });
  if (session.me?.admin) {
    entries.push('line', { label: 'Edit', icon: 'pencil', run: () => openPanel('edit', item) });
    if (!isContainer(item)) entries.push({ label: 'File details', icon: 'info', run: () => openPanel('files', item) });
    if (item.type !== 'playlist' && item.type !== 'collection') {
      entries.push({ label: 'Refresh details', icon: 'refresh-cw', run: () => ask(item, 'refresh') });
      if (['movie', 'show', 'artist', 'album'].includes(item.type)) entries.push({ label: 'Fix the match', icon: 'search', run: () => openPanel('match', item) });
    }
    entries.push({ label: 'Delete', icon: 'trash-2', danger: true, run: () => openPanel('delete', item) });
  }
  return entries;
}

export function applyChange(list: Item[] | undefined, change: Change | null) {
  if (!list || !change) return;
  for (const entry of list) if (change.ids.has(entry.ratingKey)) Object.assign(entry, change.patch);
}
