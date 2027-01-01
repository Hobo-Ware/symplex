import { expect, test } from 'bun:test';
import type { Hub, Item, Media, Stream } from '@web/lib/types';
import { tidyAddress, withQuery } from '../src/lib/address';
import { captionOf, isWatched, progressOf, showable, spotlight, unwatchedIn, videoHubs } from '../src/lib/facts';
import { isPicture, playsAsIs } from '../src/player/plays';

const item = (ratingKey: string, more: Partial<Item> = {}) => ({ ratingKey, key: '', guid: '', type: 'movie', title: ratingKey, art: '/art', summary: 'A story', ...more }) as Item;
const hub = (hubIdentifier: string, ...Metadata: Item[]) => ({ hubIdentifier, key: '', title: '', type: 'mixed', size: Metadata.length, more: false, Metadata }) as Hub;
const stream = (streamType: 1 | 2 | 3, codec: string, more: Partial<Stream> = {}) => ({ id: Math.random(), streamType, codec, displayTitle: codec, ...more }) as Stream;
const file = (container: string, ...Stream: Stream[]) => ({ id: 1, container, Part: [{ id: 1, key: '/file', file: '', size: 1, Stream }] }) as Media;

test('a typed address becomes one that can be reached', () => {
  expect(tidyAddress(' 192.168.1.20 ')).toBe('http://192.168.1.20:32400');
  expect(tidyAddress('192.168.1.20:8080/')).toBe('http://192.168.1.20:8080');
  expect(tidyAddress('http://nas.local')).toBe('http://nas.local:32400');
  expect(tidyAddress('https://films.example.com')).toBe('https://films.example.com');
  expect(tidyAddress('[fe80::1]')).toBe('http://[fe80::1]:32400');
  expect(tidyAddress('  ')).toBe('');
});

test('queries leave out what was not given', () => {
  expect(withQuery('/a', { one: 1, no: undefined, off: false, yes: true, empty: '', words: 'a b&c' })).toBe('/a?one=1&yes=1&words=a%20b%26c');
  expect(withQuery('/a?x=1', { y: 0 })).toBe('/a?x=1&y=0');
  expect(withQuery('/a')).toBe('/a');
});

test('the large pictures start with what is being watched and never repeat', () => {
  const found = spotlight([hub('home.continue', item('a'), item('b'), item('c'), item('d')), hub('new.1', item('a'), item('e'), item('f')), hub('new.2', item('g'), item('no art', { art: undefined }), item('h'))]);
  expect(found.map((entry) => entry.ratingKey)).toEqual(['a', 'b', 'c', 'g', 'e', 'h']);
  expect(spotlight([])).toEqual([]);
});

test('home shows films and shows, and drops rows that end up empty', () => {
  const hubs = videoHubs([hub('home.ondeck', item('x')), hub('music', item('m', { type: 'album' })), hub('films', item('f'), item('p', { type: 'photo' }))]);
  expect(hubs.map((entry) => [entry.hubIdentifier, entry.Metadata?.length])).toEqual([['films', 1]]);
  expect(showable(item('l', { type: 'playlist', playlistType: 'audio' }))).toBe(false);
});

test('progress and watched marks', () => {
  expect(isWatched(item('s', { type: 'show', leafCount: 10, viewedLeafCount: 10 }))).toBe(true);
  expect(isWatched(item('s', { type: 'show', leafCount: 0, viewedLeafCount: 0 }))).toBe(false);
  expect(unwatchedIn(item('s', { type: 'show', leafCount: 10, viewedLeafCount: 4 }))).toBe(6);
  expect(unwatchedIn(item('f'))).toBe(0);
  expect(progressOf(item('f', { duration: 100, viewOffset: 250 }))).toBe(1);
});

test('an episode is named after its show', () => {
  expect(captionOf(item('e', { type: 'episode', title: 'Pilot', grandparentTitle: 'Show', parentIndex: 1, index: 2 }))).toEqual(['Show', 'S1 E2 · Pilot']);
});

test('what each maker plays without help', () => {
  const h264 = stream(1, 'h264', { bitDepth: 8 });
  const aac = stream(2, 'aac');
  expect(playsAsIs(file('mp4', h264, aac), aac, 'apple')).toBe(true);
  expect(playsAsIs(file('mkv', h264, aac), aac, 'apple')).toBe(false);
  expect(playsAsIs(file('mkv', h264, aac), aac, 'android')).toBe(true);
  expect(playsAsIs(file('mp4', stream(1, 'h264', { bitDepth: 10 }), aac), aac, 'android')).toBe(false);
  expect(playsAsIs(file('mp4', h264, stream(2, 'dts')), stream(2, 'dts'), 'android')).toBe(false);
  const second = stream(2, 'aac');
  expect(playsAsIs(file('mp4', h264, aac, second), second, 'apple')).toBe(false);
  expect(playsAsIs({ ...file('mp4', h264), Part: [] }, undefined, 'apple')).toBe(false);
  expect(isPicture(stream(3, 'pgs'))).toBe(true);
  expect(isPicture(stream(3, 'srt'))).toBe(false);
});
