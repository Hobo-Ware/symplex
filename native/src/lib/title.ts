import { episodeCode } from '@web/lib/format';
import type { Item, Stream, Tag } from '@web/lib/types';
import { useState } from 'react';
import { type Entry, openSheet } from '../parts/Sheet';
import { toast } from '../parts/Toasts';
import { showable } from './facts';
import { glimpseOf } from './glimpse';
import { load, patchEverywhere, send, useAnswer } from './server';

const DETAIL = { includeExtras: 1, includeOnDeck: 1, includeChapters: 1, checkFiles: 0 };

/** Everything the page of one title shows, for every kind of screen. */
export function useTitle(id: string, asked?: string) {
  const path = `/library/metadata/${id}`;
  const answer = useAnswer(path, DETAIL);
  const whole = answer.value?.Metadata?.[0];
  const item = whole ?? glimpseOf(id);
  const isShow = item?.type === 'show';
  const seasons = useAnswer(isShow ? `${path}/children` : null).value?.Metadata;
  const related = useAnswer(whole ? `${path}/related` : null, { count: 16 }).value?.Hub;
  const [chosen, setSeason] = useState(asked);
  const next = item?.OnDeck?.Metadata;
  const season = chosen ?? next?.parentRatingKey ?? (seasons?.find((entry) => entry.index !== 0) ?? seasons?.[0])?.ratingKey;
  const episodes = useAnswer(isShow && season ? `/library/metadata/${season}/children` : null).value?.Metadata;
  return {
    item,
    whole: !!whole,
    failure: answer.failure,
    reload() {
      answer.reload();
      if (isShow) void load(`${path}/children`);
      if (season) void load(`/library/metadata/${season}/children`);
    },
    seasons,
    season,
    setSeason,
    episodes,
    next,
    people: peopleOf(item),
    extras: item?.Extras?.Metadata ?? [],
    related: (related ?? []).map((hub) => ({ ...hub, Metadata: hub.Metadata?.filter(showable) })).filter((hub) => hub.Metadata?.length),
    playLabel: item?.viewOffset ? 'Resume' : next ? `${next.viewOffset ? 'Resume' : 'Play'} ${episodeCode(next)}` : 'Play',
  };
}

export type Title = ReturnType<typeof useTitle>;

function peopleOf(item?: Item): Tag[] {
  const crew = [...(item?.Director ?? []).map((tag) => ({ ...tag, role: 'Director' })), ...(item?.Writer ?? []).map((tag) => ({ ...tag, role: 'Writer' }))];
  const seen = new Set<string>();
  return [...(item?.Role ?? []), ...crew].filter((tag) => !seen.has(tag.tag) && seen.add(tag.tag)).slice(0, 30);
}

export const streamsOf = (item: Item | undefined, kind: 2 | 3, media = 0) => item?.Media?.[media]?.Part[0]?.Stream?.filter((stream) => stream.streamType === kind) ?? [];

export async function chooseStream(item: Item, kind: 2 | 3, stream: Stream | null, media = 0) {
  const part = item.Media?.[media]?.Part[0];
  if (!part) return;
  await send('PUT', `/library/parts/${part.id}`, { [kind === 2 ? 'audioStreamID' : 'subtitleStreamID']: stream?.id ?? '0', allParts: 1 });
  const Media = item.Media!.map((entry, at) => (at === media ? { ...entry, Part: entry.Part.map((other) => ({ ...other, Stream: other.Stream?.map((each) => (each.streamType === kind ? { ...each, selected: each.id === stream?.id } : each)) })) } : entry));
  patchEverywhere([item.ratingKey], { Media });
  return { ...item, Media };
}

export function languageEntries(item: Item, pick: (kind: 2 | 3, stream: Stream | null) => void, media = 0): Entry[] {
  const audio = streamsOf(item, 2, media);
  const subtitles = streamsOf(item, 3, media);
  const heard = audio.find((stream) => stream.selected) ?? audio[0];
  const read = subtitles.find((stream) => stream.selected);
  return [
    { heading: 'Subtitles' },
    { label: 'Off', on: !read, run: () => pick(3, null) },
    ...subtitles.map((stream) => ({ label: stream.displayTitle, note: stream.title, on: stream === read, run: () => pick(3, stream) })),
    ...(audio.length ? [{ heading: 'Audio' }, ...audio.map((stream) => ({ label: stream.displayTitle, note: stream.title, on: stream === heard, run: () => pick(2, stream) }))] : []),
  ];
}

export function openLanguages(item: Item) {
  const pick = (kind: 2 | 3, stream: Stream | null) => void chooseStream(item, kind, stream).catch((error: Error) => toast(error.message));
  openSheet({ title: 'Audio and subtitles', entries: languageEntries(item, pick) });
}
