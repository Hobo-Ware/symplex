import { clock, episodeCode, resolution, runtime } from '@web/lib/format';
import type { Hub, Item } from '@web/lib/types';

export const logoOf = (item: Item) => item.Image?.find((image) => image.type === 'clearLogo')?.url;
export const artOf = (item: Item) => item.art ?? item.grandparentArt;
export const nameOf = (item: Item) => item.grandparentTitle ?? item.title;

export function posterOf(item: Item) {
  if (item.type === 'episode') return item.grandparentThumb ?? item.parentThumb ?? item.thumb;
  return item.thumb ?? item.composite ?? item.parentThumb ?? item.grandparentThumb;
}

export function stillOf(item: Item) {
  if (item.type === 'episode' || item.type === 'clip') return item.thumb ?? item.art ?? item.grandparentArt;
  return item.art ?? item.thumb;
}

export function isWatched(item: Item) {
  if (item.leafCount !== undefined && item.viewedLeafCount !== undefined) return Number(item.leafCount) > 0 && item.viewedLeafCount >= Number(item.leafCount);
  return Boolean(item.viewCount);
}

export const progressOf = (item: Item) => (item.viewOffset && item.duration ? Math.min(1, item.viewOffset / item.duration) : 0);

export function unwatchedIn(item: Item) {
  if (item.type !== 'show' && item.type !== 'season') return 0;
  return Math.max(0, Number(item.leafCount ?? 0) - (item.viewedLeafCount ?? 0));
}

export function factsOf(item: Item) {
  const seasons = item.type === 'show' && item.childCount ? `${item.childCount} ${Number(item.childCount) === 1 ? 'season' : 'seasons'}` : '';
  return [item.type === 'episode' ? episodeCode(item) : '', item.year, item.contentRating, seasons || (item.type === 'show' ? '' : runtime(item.duration)), resolution(item.Media?.[0])].filter(Boolean).map(String);
}

/** The two lines under a card. */
export function captionOf(item: Item): [string, string] {
  if (item.type === 'episode') return [item.grandparentTitle ?? item.title, [episodeCode(item), item.grandparentTitle ? item.title : ''].filter(Boolean).join(' · ')];
  if (item.type === 'season') return [item.parentTitle ?? item.title, item.title];
  if (item.type === 'clip') return [item.title, item.duration ? clock(item.duration) : ''];
  if (item.type === 'collection' || item.type === 'playlist') return [item.title, item.childCount ? `${item.childCount} titles` : item.leafCount ? `${item.leafCount} titles` : ''];
  return [item.title, item.year ? String(item.year) : ''];
}

export const VIDEO_KINDS = ['movie', 'show', 'season', 'episode', 'clip', 'collection', 'playlist'];
export const showable = (item: Item) => VIDEO_KINDS.includes(item.type) && item.playlistType !== 'audio' && item.playlistType !== 'photo';

export function videoHubs(hubs: Hub[] | undefined): Hub[] {
  return (hubs ?? []).filter((hub) => hub.hubIdentifier !== 'home.ondeck').map((hub) => ({ ...hub, Metadata: hub.Metadata?.filter(showable) })).filter((hub) => hub.Metadata?.length);
}

/** The titles worth a large picture: what is being watched first, then something new from every library in turn. */
export function spotlight(hubs: Hub[], limit = 6): Item[] {
  const upNext = hubs.find((hub) => hub.hubIdentifier === 'home.continue');
  const fresh = hubs.filter((hub) => hub !== upNext).map((hub) => (hub.Metadata ?? []).filter((item) => artOf(item) && item.summary));
  const mixed = Array.from({ length: limit }, (_, at) => fresh.map((list) => list[at])).flat();
  const seen = new Set<string>();
  return [...(upNext?.Metadata ?? []).slice(0, 3), ...mixed].filter((item): item is Item => !!item && !!artOf(item) && !seen.has(item.ratingKey) && !!seen.add(item.ratingKey)).slice(0, limit);
}
