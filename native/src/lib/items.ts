import type { Item } from '@web/lib/types';
import { router } from 'expo-router';
import { PixelRatio } from 'react-native';
import { toast } from '../parts/Toasts';
import { nameOf } from './facts';
import { glimpse } from './glimpse';
import { get, link, patchEverywhere, send } from './server';

const WIDTHS = [160, 240, 320, 480, 640, 960, 1280, 1920, 2560];

const LARGE = 480;
const LETTERING = Math.min(3, PixelRatio.get());

export function picture(url: string | undefined, width: number, height: number) {
  if (!url) return undefined;
  const wanted = width * Math.min(width > LARGE ? 2 : 3, PixelRatio.get());
  const w = WIDTHS.find((n) => n >= wanted) ?? WIDTHS.at(-1)!;
  return link('/photo/:/transcode', { width: w, height: Math.round((w * height) / width), minSize: 1, upscale: 1, format: 'jpeg', quality: 85, url });
}

/** A title's own lettering. It keeps its clear background and is never drawn larger than it is. */
export const lettering = (url: string, width: number, height: number) => link('/photo/:/transcode', { width: Math.round(width * LETTERING), height: Math.round(height * LETTERING), minSize: 0, upscale: 0, format: 'webp', url });

export function open(item: Item) {
  if (item.type === 'collection' || item.type === 'playlist') {
    const path = item.type === 'collection' ? `/library/collections/${item.ratingKey}/children` : `/playlists/${item.ratingKey}/items`;
    router.push({ pathname: '/browse', params: { path, title: item.title } });
  } else if (item.type === 'season' && item.parentRatingKey) router.push({ pathname: '/item/[id]', params: { id: item.parentRatingKey, season: item.ratingKey } });
  else if (item.type === 'clip') void play(item);
  else {
    glimpse(item);
    router.push({ pathname: '/item/[id]', params: { id: item.ratingKey } });
  }
}

async function firstToWatch(item: Item) {
  const found = (await get(`/library/metadata/${item.ratingKey}`, { includeOnDeck: 1 })).Metadata?.[0];
  if (found?.OnDeck?.Metadata) return found.OnDeck.Metadata;
  const leaves = (await get(`/library/metadata/${item.ratingKey}/allLeaves`)).Metadata ?? [];
  return leaves.find((leaf) => !leaf.viewCount && leaf.parentIndex !== 0) ?? leaves[0];
}

export async function play(item: Item, options: { fromStart?: boolean } = {}) {
  try {
    const target = item.type === 'show' || item.type === 'season' ? await firstToWatch(item) : item;
    if (!target) return toast('There is nothing to play here yet');
    router.push({ pathname: '/watch/[id]', params: { id: target.ratingKey, ...(options.fromStart ? { from: '0' } : {}) } });
  } catch (error) {
    toast((error as Error).message);
  }
}

export async function setWatched(item: Item, watched: boolean) {
  const leaves = item.leafCount === undefined ? {} : { viewedLeafCount: watched ? Number(item.leafCount) : 0 };
  patchEverywhere([item.ratingKey], { viewCount: watched ? Math.max(1, item.viewCount ?? 0) : undefined, viewOffset: undefined, ...leaves });
  try {
    await send('PUT', watched ? '/:/scrobble' : '/:/unscrobble', { key: item.ratingKey, identifier: 'com.plexapp.plugins.library' });
    toast(watched ? `Marked ${item.title} as watched` : `Marked ${item.title} as unwatched`);
  } catch (error) {
    patchEverywhere([item.ratingKey], { viewCount: item.viewCount, viewOffset: item.viewOffset, viewedLeafCount: item.viewedLeafCount });
    toast((error as Error).message);
  }
}

export async function leaveContinueWatching(item: Item) {
  try {
    await send('PUT', '/actions/removeFromContinueWatching', { ratingKey: item.ratingKey });
    toast(`Removed ${nameOf(item)} from Continue watching`);
  } catch (error) {
    toast((error as Error).message);
  }
}
